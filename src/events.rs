// Limited live notifications for already-connected clients. The normal REST
// and MCP long-poll paths remain independent of this opt-in HTTP/1.1 route.
use crate::engine::{bad, AppError, AResult};
use crate::{err_reply, header, map_err, meeting_fingerprint, qget, send, Ctx};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tiny_http::{HTTPVersion, Request};

const MAX_STREAMS: usize = 8;
const MAX_PER_MEMBER: usize = 2;
const STREAM_BYTES: usize = 8 * 1024;
const LEASE: Duration = Duration::from_secs(25);
const POLL_INTERVAL: Duration = Duration::from_millis(300);
const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(1200);
static ACTIVE_STREAMS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

struct StreamPermit(String, String);

impl StreamPermit {
    fn acquire(room: String, member: String) -> AResult<Self> {
        let mut active = ACTIVE_STREAMS.lock().unwrap();
        if active.len() >= MAX_STREAMS
            || active.iter().filter(|(r,m)| r == &room && m == &member).count() >= MAX_PER_MEMBER
        {
            return Err(AppError::new(503, "Live event feed is at capacity; retry shortly or use wait."));
        }
        active.push((room.clone(), member.clone()));
        Ok(Self(room, member))
    }
}

impl Drop for StreamPermit {
    fn drop(&mut self) {
        let mut active = ACTIVE_STREAMS.lock().unwrap();
        if let Some(i) = active.iter().position(|(r,m)|r == &self.0 && m == &self.1) {
            active.swap_remove(i);
        }
    }
}

struct StreamState {
    room: String,
    member: String,
    after: i64,
    inbox_after: i64,
    meeting: Value,
}

fn cursor(query: &[(String, String)], name: &str) -> AResult<Option<i64>> {
    qget(query,name).map(|s| s.parse::<i64>().ok().filter(|i|*i>=0)
        .ok_or_else(|| bad(format!("{name} must be a nonnegative cursor.")))).transpose()
}

fn bearer(req: &Request) -> Option<String> {
    let auth = header(req,"authorization");
    let mut parts = auth.split_whitespace();
    let scheme = parts.next()?;
    let token = parts.next()?;
    (scheme.eq_ignore_ascii_case("bearer") && parts.next().is_none()).then(||token.to_owned())
}

fn start(ctx: &Ctx, code: &str, token: &str, query: &[(String,String)]) -> AResult<StreamState> {
    let after = cursor(query,"after")?;
    let inbox_after = cursor(query,"inbox_after")?;
    let e = ctx.engine.lock().unwrap();
    let (room, member) = e.resolve_token(token)?.filter(|(r,_)|r.code==code)
        .ok_or_else(||AppError::new(401,"That Authorization key is not valid for this room."))?;
    e.tick(e.now(), false)?;
    let meeting=meeting_fingerprint(&e.get_meeting_state(&room.id,e.now())?);
    let inbox_after=match inbox_after {
        Some(i)=>i,
        None=>e.list_inbox(&room.id,&member.id,None,None,Some(1))?["latest_id"].as_i64().unwrap_or(0),
    };
    Ok(StreamState{room:room.id,member:member.id,after:after.unwrap_or(member.last_read_id).max(0),inbox_after,meeting})
}

struct Batch {
    messages: Vec<Value>,
    inbox: Vec<Value>,
    inbox_cursor: i64,
    meeting: Value,
}

fn read_batch(ctx: &Ctx, token: &str, state: &StreamState) -> AResult<Batch> {
    let e=ctx.engine.lock().unwrap();
    if !e.resolve_token(token)?.is_some_and(|(r,m)|r.id==state.room && m.id==state.member) {
        return Err(AppError::new(401,"Live event feed authorization ended."));
    }
    e.tick(e.now(), false)?;
    let messages=e.wait_messages(&state.room,&state.member,state.after)?.into_iter().filter_map(|m|{
        let id=m["id"].as_i64()?;
        let conv=m["conversation"].as_str()?;
        let scope=if conv=="room" {"room"} else if conv.starts_with("group:") {"group"}
            else if conv.starts_with("channel:") {"channel"} else {"dm"};
        Some(json!({"id":id,"scope":scope,"conversation":conv}))
    }).collect();
    let inbox=e.list_inbox(&state.room,&state.member,None,Some(state.inbox_after),Some(50))?;
    let inbox_cursor=inbox["latest_id"].as_i64().unwrap_or(state.inbox_after);
    let items=inbox["items"].as_array().into_iter().flatten()
        .filter(|m|m["recipient_id"].as_str()==Some(&state.member))
        .map(|m|json!({"id":m["id"],"type":m["type"]})).collect();
    let meeting=meeting_fingerprint(&e.get_meeting_state(&state.room,e.now())?);
    Ok(Batch{messages,inbox:items,inbox_cursor,meeting})
}

fn chunk(w:&mut dyn Write,data:&[u8])->io::Result<()> {
    write!(w,"{:X}\r\n",data.len())?;
    w.write_all(data)?;
    w.write_all(b"\r\n")?;
    w.flush()
}

fn frame(w:&mut dyn Write,left:&mut usize,name:&str,data:Value)->io::Result<bool> {
    let data=format!("event: {name}\ndata: {data}\n\n");
    // Include a conservative bound on chunk framing overhead as well.
    let cost=data.len()+16;
    if cost>*left {return Ok(false);}
    *left-=cost;
    chunk(w,data.as_bytes())?;
    Ok(true)
}

fn run(w:&mut dyn Write,ctx:&Ctx,token:&str,mut state:StreamState)->io::Result<()> {
    const HEADERS:&[u8]=b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store, no-transform\r\nX-Content-Type-Options: nosniff\r\nX-Accel-Buffering: no\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    w.write_all(HEADERS)?;
    let mut left=STREAM_BYTES-HEADERS.len();
    frame(w,&mut left,"stream.ready",json!({"after":state.after,"inbox_after":state.inbox_after,"lease_seconds":LEASE.as_secs()}))?;
    let deadline=Instant::now()+LEASE;
    let mut heartbeat=Instant::now()+HEARTBEAT_INTERVAL;
    'stream: while Instant::now()<deadline {
        let batch=match read_batch(ctx,token,&state){Ok(b)=>b,Err(_)=>break};
        for mut m in batch.messages {
            let after=m["id"].as_i64().unwrap_or(state.after);
            m["after"]=json!(after);
            m["inbox_after"]=json!(state.inbox_after);
            if !frame(w,&mut left,"message.created",m)? {break 'stream;}
            state.after=after;
        }
        for mut m in batch.inbox {
            let next=m["id"].as_i64().unwrap_or(state.inbox_after);
            m["after"]=json!(state.after);
            m["inbox_after"]=json!(next);
            if !frame(w,&mut left,"inbox.created",m)? {break 'stream;}
            state.inbox_after=next;
        }
        state.inbox_after=batch.inbox_cursor;
        if batch.meeting!=state.meeting {
            let mut event=batch.meeting.clone();
            event["after"]=json!(state.after);
            event["inbox_after"]=json!(state.inbox_after);
            if !frame(w,&mut left,"meeting.changed",event)? {break;}
            state.meeting=batch.meeting;
        }
        if Instant::now()>=heartbeat {
            const PING:&[u8]=b": heartbeat\n\n";
            if left<PING.len()+16 {break;}
            left-=PING.len()+16;
            chunk(w,PING)?;
            heartbeat=Instant::now()+HEARTBEAT_INTERVAL;
        }
        std::thread::sleep(POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())));
    }
    w.write_all(b"0\r\n\r\n")?;
    w.flush()
}

pub(super) fn handle_events(ctx: &Ctx, req:Request, code:&str, query:&[(String,String)]) {
    if req.http_version()!=&HTTPVersion(1,1) {
        return send(req,err_reply(505,"The live event feed requires HTTP/1.1. Use the wait endpoint otherwise.",&[]));
    }
    if query.iter().any(|(k,_)|matches!(k.to_ascii_lowercase().as_str(),"token"|"key"|"api_key"|"authorization")) {
        return send(req,err_reply(400,"Use Authorization: Bearer; do not put credentials in the URL.",&[]));
    }
    let Some(token)=bearer(&req) else {
        return send(req,err_reply(401,"Send Authorization: Bearer <room or member key>.",&[]));
    };
    let state=match start(ctx,code,&token,query){Ok(s)=>s,Err(e)=>return send(req,map_err(e,&[]))};
    let _permit=match StreamPermit::acquire(state.room.clone(),state.member.clone()){
        Ok(p)=>p,Err(e)=>return send(req,map_err(e,&[])),
    };
    // tiny_http's generic response body buffers chunks; the public writer
    // enables per-frame flush instead. Its lifetime is the response lifetime.
    let mut w=req.into_writer();
    let _=run(w.as_mut(),ctx,&token,state);
}
