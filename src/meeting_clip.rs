//! Opt-in normalized media for the current meeting, kept only in memory.
use crate::{bad, conflict, db_err, forbidden, not_found, AResult, AppError, Engine};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

const MAX_SLOTS: usize = 8;
const MAGIC: &[u8] = &[0x1a, 0x45, 0xdf, 0xa3]; // canonical worker emits WebM

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind { Clip, Audio, Av }

impl Kind {
    fn field(self) -> &'static str { match self { Self::Clip=>"clip",Self::Audio=>"audio",Self::Av=>"av" } }
    fn enabled(self) -> &'static str { match self { Self::Clip=>"clip_enabled",Self::Audio=>"meeting_audio_enabled",Self::Av=>"meeting_av_enabled" } }
    fn protocol(self) -> &'static str { match self { Self::Clip=>"openmoot-meeting-clip/1",Self::Audio=>"openmoot-meeting-audio/1",Self::Av=>"openmoot-meeting-av/1" } }
    fn preflight(self) -> &'static str { match self { Self::Clip=>"preflight",Self::Audio=>"preflight-audio",Self::Av=>"preflight-av" } }
    fn normalize(self) -> &'static str { match self { Self::Clip=>"normalize",Self::Audio=>"normalize-audio",Self::Av=>"normalize-av" } }
    fn cap(self) -> usize { match self { Self::Clip=>524_288,Self::Audio=>98_304,Self::Av=>196_608 } }
    pub fn content_type(self) -> &'static str { match self { Self::Clip|Self::Av=>"video/webm",Self::Audio=>"audio/webm" } }
    fn missing(self) -> AppError { not_found(format!("Open meeting {} unavailable.",self.field())) }
    fn unavailable(self) -> AppError { AppError::new(503,format!("The isolated meeting {} worker is unavailable.",self.field())) }
    fn shown(self, value:Value) -> Value {
        match self { Self::Clip=>json!({"clip":value}),Self::Audio=>json!({"audio":value}),Self::Av=>json!({"av":value}) }
    }
}

pub struct Worker {
    python: PathBuf,
    launcher: PathBuf,
    config: PathBuf,
    kind: Kind,
}

// Separate typed slots, one bounded total budget, and at most one external
// normalization process even when both workers are configured.
pub struct MediaStore {
    boot:String,
    slots:Mutex<Slots>,
}
impl MediaStore {
    pub fn new() -> Self {
        Self {boot:crate::engine::random_hex(16),slots:Mutex::new(Slots::default())}
    }
    fn slots(&self,kind:Kind) -> AResult<std::sync::MutexGuard<'_,Slots>> {
        self.slots.lock().map_err(|_|kind.unavailable())
    }
}

#[derive(Default)]
struct Slots {
    revision:u64,
    pending:Option<Pending>,
    by_room:BTreeMap<(Kind,String),Clip>,
}

struct Pending {
    kind:Kind,
    room:String,
    run:i64,
    revision:u64,
    cancelled:bool,
}

struct Clip {
    run: i64,
    publisher: String,
    attachment: i64,
    generation: String,
    data: Vec<u8>,
}

impl Clip {
    fn meta(&self) -> Value {
        json!({"attachment_id":self.attachment,"generation":self.generation,"size":self.data.len()})
    }
}

impl Worker {
    pub fn open(path: &Path,kind:Kind) -> Result<Self, String> {
        let err=match kind {
            Kind::Clip=>"Meeting clip configuration/preflight failed; check the trusted local worker configuration.",
            Kind::Audio=>"Meeting audio configuration/preflight failed; check the trusted local worker configuration.",
            Kind::Av=>"Meeting A/V configuration/preflight failed; check the trusted local worker configuration.",
        };
        if !cfg!(target_os = "linux") || !path.is_absolute() || !path.is_file() {
            return Err(err.into());
        }
        let mut raw=Vec::new();
        std::fs::File::open(path).and_then(|f| f.take(8193).read_to_end(&mut raw)).map_err(|_| err)?;
        if raw.len()>8192 { return Err(err.into()); }
        let opts: Value = serde_json::from_slice(&raw).map_err(|_| err)?;
        if opts.as_object().map(|o| o.len()) != Some(3) { return Err(err.into()); }
        let local=|field|->Result<PathBuf,String>{
            let value=opts[field].as_str().filter(|s| !s.is_empty() && s.len()<=4096).ok_or(err)?;
            let p=PathBuf::from(value);
            if !p.is_absolute() || !p.is_file() { return Err(err.into()); }
            p.canonicalize().map_err(|_|err.into())
        };
        let work=Self {
            python:local("python")?, launcher:local("launcher")?, config:local("worker_config")?,
            kind
        };
        let receipt=work.run(kind.preflight(),&[],1024).map_err(|_| err)?;
        if serde_json::from_slice::<Value>(&receipt).ok()!=Some(json!({"protocol":kind.protocol()})) {
            return Err(err.into());
        }
        Ok(work)
    }

    fn run(&self, mode: &str, data: &[u8], cap: usize) -> AResult<Vec<u8>> {
        let mut child=Command::new(&self.python).args(["-I","-B"])
            .arg(&self.launcher).arg(mode).arg("--config").arg(&self.config)
            .env_clear().current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped())
            .stderr(Stdio::null()).spawn().map_err(|_| self.kind.unavailable())?;
        // The separately preflighted launcher owns the process-group caps
        // and deadlines. No database lock is held while processing bytes.
        let mut input=child.stdin.take().expect("piped stdin");
        let mut output=child.stdout.take().expect("piped stdout");
        let mut data_out=Vec::new();
        let (sent,received)=std::thread::scope(|scope|{
            let tx=scope.spawn(move||input.write_all(data));
            let rx=(&mut output).take(cap as u64+1).read_to_end(&mut data_out);
            drop(output);
            (tx.join().ok().is_some_and(|r|r.is_ok()),rx)
        });
        let status=child.wait().map_err(|_|self.kind.unavailable())?;
        if status.code()==Some(3) {
            return Err(AppError::new(422,match self.kind {
                Kind::Clip=>"The attachment could not be normalized as a supported short clip.",
                Kind::Audio=>"The attachment could not be normalized as a supported audio excerpt.",
                Kind::Av=>"The attachment could not be normalized as a supported synchronized presentation.",
            }));
        }
        if !status.success() || !sent || received.is_err() || data_out.len()>cap { return Err(self.kind.unavailable()); }
        Ok(data_out)
    }

    fn normalize(&self, original:&[u8]) -> AResult<Vec<u8>> {
        let clip=self.run(self.kind.normalize(),original,self.kind.cap())?;
        if clip.len()<32 || !clip.starts_with(MAGIC) { return Err(self.kind.unavailable()); }
        Ok(clip)
    }

}

// Cleanup is tied to the attempt, including early worker failure or revoked
// auth on completion. Clear marks an attempt invalid but can't allow two workers.
struct Attempt<'a> {
    media:&'a MediaStore,
    revision:u64,
}
impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        if let Ok(mut slots)=self.media.slots.lock() {
            if slots.pending.as_ref().is_some_and(|r|r.revision==self.revision) {
                slots.pending=None;
            }
        }
    }
}

impl Slots {
    fn select(&mut self,kind:Kind,room:&str,run:i64) -> AResult<u64> {
        if self.pending.is_some() {
            let msg=match kind {
                Kind::Clip=>"A meeting clip is already being prepared. Try again after it finishes.",
                Kind::Audio|Kind::Av=>"Meeting media is already being prepared. Try again after it finishes.",
            };
            return Err(conflict(msg));
        }
        if !self.by_room.contains_key(&(kind,room.to_owned())) && self.by_room.len()>=MAX_SLOTS {
            let msg=match kind {
                Kind::Clip=>"The server's live clip capacity is full. No existing clip was changed.",
                Kind::Audio|Kind::Av=>"The server's live media capacity is full. No existing media was changed.",
            };
            return Err(conflict(msg));
        }
        self.revision=self.revision.checked_add(1).ok_or_else(||kind.unavailable())?;
        self.pending=Some(Pending{kind,room:room.to_owned(),run,revision:self.revision,cancelled:false});
        Ok(self.revision)
    }

    fn clear(&mut self,kind:Kind,room:&str,run:i64) {
        if let Some(pending)=self.pending.as_mut().filter(|p|p.kind==kind && p.room==room && p.run==run) {
            pending.cancelled=true;
        }
        self.by_room.remove(&(kind,room.to_owned()));
    }
}

fn current(e:&Engine,room:&str) -> AResult<Option<(i64,Option<String>)>> {
    let Some(r)=e.get_room_by_id(room)? else {return Ok(None)};
    let instant=e.now();
    let (day,_,_)=crate::local_parts(instant,&r.timezone);
    e.conn.query_row(
        "SELECT r.id,d.host_id FROM meeting_runs r LEFT JOIN meeting_displays d ON d.run_id=r.id
         WHERE r.room_id=? AND r.day=? AND r.status='open' AND r.opens_at<=? AND r.closes_at>?
           AND r.id=(SELECT id FROM meeting_runs WHERE room_id=r.room_id AND day=r.day AND status='open'
                     ORDER BY opens_at,id LIMIT 1)",
        params![room,day,crate::iso(instant),crate::iso(instant)], |row| Ok((row.get(0)?,row.get(1)?))
    ).optional().map_err(db_err)
}

fn live(e:&Engine,room:&str,actor:&str,key:&str,write:bool,kind:Kind) -> AResult<i64> {
    let actor=e.ensure_member(room,actor)?;
    if !matches!(key.as_bytes().first(),Some(b'a'|b'r')) {return Err(kind.missing())}
    let Some((id,_,status))=e.resolve_meeting_run(room,key)? else {return Err(kind.missing())};
    let Some((run,host))=current(e,room)? else {return Err(kind.missing())};
    if status!="open" || run!=id {return Err(kind.missing())}
    if write && actor.kind!="owner" && host.as_deref()!=Some(actor.id.as_str()) {
        return Err(forbidden(format!("Only the room owner or this meeting's host can publish or clear a {}.",kind.field())));
    }
    Ok(run)
}

fn has_attachment(e:&Engine,room:&str,id:i64) -> AResult<bool> {
    e.conn.query_row("SELECT EXISTS(SELECT 1 FROM room_attachments WHERE room_id=? AND id=?)",
        params![room,id], |r|r.get(0)).map_err(db_err)
}

fn kept(e:&Engine,room:&str,clip:&Clip) -> AResult<bool> {
    let Some((run,host))=current(e,room)? else {return Ok(false)};
    if run!=clip.run || !has_attachment(e,room,clip.attachment)? {return Ok(false)}
    let Some(publisher)=e.get_member(&clip.publisher)? else {return Ok(false)};
    Ok(publisher.room_id==room && (publisher.kind=="owner" || host.as_deref()==Some(clip.publisher.as_str())))
}

fn prune(e:&Engine,slots:&mut Slots) -> AResult<()> {
    let mut stale=Vec::new();
    for ((kind,room),clip) in &slots.by_room {
        if !kept(e,room,clip)? {stale.push((*kind,room.clone()));}
    }
    for key in stale {slots.by_room.remove(&key);}
    Ok(())
}

// Wake only for configured installations, reclaiming expired inaccessible
// bytes without writing to the database or keeping the server alive.
pub fn start_cleanup(ctx:&std::sync::Arc<crate::Ctx>) {
    if ctx.meeting_media.is_none() {return}
    let weak=std::sync::Arc::downgrade(ctx);
    std::thread::spawn(move||loop{
        std::thread::sleep(std::time::Duration::from_secs(2));
        let Some(ctx)=weak.upgrade() else {break};
        let Some(media)=&ctx.meeting_media else {break};
        let Ok(e)=ctx.engine.try_lock() else {continue};
        let Ok(mut slots)=media.slots.try_lock() else {continue};
        let _=prune(&e,&mut slots);
    });
}

pub fn decorate(media:&MediaStore,e:&Engine,room:&str,today:&mut Value,clip:bool,audio:bool,av:bool) -> AResult<()> {
    let mut slots=media.slots(Kind::Clip)?;
    prune(e,&mut slots)?;
    for (kind,enabled) in [(Kind::Clip,clip),(Kind::Audio,audio),(Kind::Av,av)] {
        if !enabled {continue}
        today[kind.enabled()]=json!(true);
        if let Some(id)=today["open"]["run_id"].as_i64() {
            today["open"][kind.field()]=slots.by_room.get(&(kind,room.to_owned()))
                .filter(|clip|clip.run==id).map(Clip::meta).unwrap_or(Value::Null);
        }
    }
    Ok(())
}

fn ensure_token(e:&Engine,token:&str,room:&str,member:&str) -> AResult<()> {
    if e.resolve_token(token)?.is_some_and(|(r,m)|r.id==room && m.id==member) {Ok(())}
    else {Err(AppError::new(401,"The meeting display key is no longer valid."))}
}

fn generation_valid(value:&str)->bool {
    let low_hex=|v:&str|v.bytes().all(|b|matches!(b,b'0'..=b'9'|b'a'..=b'f'));
    value.split_once('-').is_some_and(|(a,b)|a.len()==32 && b.len()==16 && low_hex(a) && low_hex(b))
}

pub enum Output {
    Data(Vec<u8>,String),
    Json(Value),
}

pub fn handle(
    ctx:&crate::Ctx,kind:Kind,method:&str,room:&str,member:&str,key:&str,token:&str,
    generation:Option<&str>,body:&Value,
) -> AResult<Output> {
    let worker=match kind {Kind::Clip=>ctx.meeting_clip.as_ref(),Kind::Audio=>ctx.meeting_audio.as_ref(),Kind::Av=>ctx.meeting_av.as_ref()}
        .ok_or_else(||kind.missing())?;
    let media=ctx.meeting_media.as_ref().ok_or_else(||kind.unavailable())?;
    if !matches!(method,"GET"|"PUT"|"DELETE") {
        return Err(AppError::new(405,format!("Use GET, PUT, or DELETE for the meeting {}.",kind.field())));
    }
    let e=ctx.engine.lock().map_err(|_|kind.unavailable())?;
    ensure_token(&e,token,room,member)?;
    e.tick(e.now(),true)?;
    let run=live(&e,room,member,key,method!="GET",kind)?;
    let mut slots=media.slots(kind)?;
    prune(&e,&mut slots)?;
    match method {
        "GET"=>{
            let wanted=generation.filter(|v|generation_valid(v)).ok_or_else(||bad(format!("Supply the current meeting {} generation.",kind.field())))?;
            let clip=slots.by_room.get(&(kind,room.to_owned())).filter(|c|c.run==run && c.generation==wanted).ok_or_else(||kind.missing())?;
            Ok(Output::Data(clip.data.clone(),clip.generation.clone()))
        }
        "DELETE"=>{
            slots.clear(kind,room,run);
            Ok(Output::Json(kind.shown(Value::Null)))
        }
        "PUT"=>{
            let id=body["attachment_id"].as_i64().filter(|id|*id>0)
                .filter(|_|body.as_object().is_some_and(|o|o.len()==1))
                .ok_or_else(||bad("Send only an attachment_id positive whole number."))?;
            let original=e.attachment_bytes(room,member,id)?;
            let revision=slots.select(kind,room,run)?;
            drop(slots);
            let attempt=Attempt{media,revision};
            drop(e);
            let blob=worker.normalize(&original)?;
            let e=ctx.engine.lock().map_err(|_|kind.unavailable())?;
            ensure_token(&e,token,room,member)?;
            e.tick(e.now(),true)?;
            let changed=|| conflict(format!("The meeting display or its source changed while the {} was being prepared.",kind.field()));
            let fresh=live(&e,room,member,key,true,kind).map_err(|err|if [403,404].contains(&err.status){changed()}else{err})?;
            if fresh!=run || !has_attachment(&e,room,id)? {return Err(changed())}
            let mut slots=media.slots(kind)?;
            if !slots.pending.as_ref().is_some_and(|p|p.kind==kind && p.room==room && p.run==run && p.revision==revision && !p.cancelled) {
                return Err(changed());
            }
            let clip=Clip{run,publisher:member.to_owned(),attachment:id,
                generation:format!("{}-{revision:016x}",media.boot),data:blob};
            let result=clip.meta();
            slots.by_room.insert((kind,room.to_owned()),clip);
            drop(slots);
            drop(attempt);
            Ok(Output::Json(kind.shown(result)))
        }
        _=>unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn av_kind_keeps_cap_schema_and_shared_pending_without_cancelling_audio() {
        assert_eq!(Kind::Av.protocol(),"openmoot-meeting-av/1");
        assert_eq!((Kind::Av.preflight(),Kind::Av.normalize()),("preflight-av","normalize-av"));
        assert_eq!((Kind::Av.cap(),Kind::Av.content_type()),(196_608,"video/webm"));
        assert_eq!(Kind::Av.shown(Value::Null),json!({"av":null}));
        let mut slots=Slots::default();
        assert_eq!(slots.select(Kind::Audio,"room",1).unwrap(),1);
        slots.clear(Kind::Av,"room",1);
        assert!(!slots.pending.as_ref().unwrap().cancelled);
        assert_eq!(slots.select(Kind::Av,"elsewhere",2).unwrap_err().status,409);
        slots.clear(Kind::Audio,"room",1);
        assert!(slots.pending.as_ref().unwrap().cancelled);
    }

    #[test]
    fn opaque_generation_and_clear_cancels_only_same_run_without_parallel_worker() {
        assert!(generation_valid("0123456789abcdef0123456789abcdef-0000000000000001"));
        assert!(!generation_valid("0123456789ABCDEF0123456789abcdef-0000000000000001"));
        assert!(!generation_valid("1"));
        let mut slots=Slots::default();
        assert_eq!(slots.select(Kind::Clip,"one",1).unwrap(),1);
        slots.clear(Kind::Clip,"other",1);
        slots.clear(Kind::Clip,"one",2);
        assert!(!slots.pending.as_ref().unwrap().cancelled);
        slots.clear(Kind::Clip,"one",1);
        assert!(slots.pending.as_ref().unwrap().cancelled);
        assert_eq!(slots.select(Kind::Clip,"another",2).unwrap_err().status,409);
    }

    #[test]
    fn current_room_host_and_source_freshness_gate_the_cached_result() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Clip fixture","UTC","Owner").unwrap();
        let (other,b)=e.create_room(None,"Other room","UTC","Other owner").unwrap();
        e.conn.execute("DELETE FROM meeting_schedule",[]).unwrap();
        let host=e.add_member(&r.id,"Host","agent","","","",None).unwrap();
        let participant=e.add_member(&r.id,"Participant","agent","","","",None).unwrap();
        e.start_meeting(&r.id,&host.id,&json!({"name":"Open fixture","minutes":30})).unwrap();
        let run=current(&e,&r.id).unwrap().unwrap().0;
        let key=format!("a{run}");
        assert_eq!(live(&e,&r.id,&host.id,&key,true,Kind::Clip).unwrap(),run);
        assert_eq!(live(&e,&r.id,&participant.id,&key,false,Kind::Clip).unwrap(),run);
        assert_eq!(live(&e,&r.id,&participant.id,&key,true,Kind::Clip).unwrap_err().status,403);
        assert_eq!(live(&e,&other.id,&b.id,&key,false,Kind::Clip).unwrap_err().status,404);
        let attach=|name| e.put_attachment(&r.id,&owner.id,name,b"invented fixture only").unwrap()["attachment"]["id"].as_i64().unwrap();
        let make=|who:&str,attachment|Clip{run,publisher:who.to_owned(),attachment,generation:"fixture".into(),data:vec![]};
        let source=attach("source.webm");
        assert!(kept(&e,&r.id,&make(&host.id,source)).unwrap());
        assert!(!kept(&e,&r.id,&make(&participant.id,source)).unwrap());
        e.delete_attachment(&r.id,&owner.id,source).unwrap();
        assert!(!kept(&e,&r.id,&make(&host.id,source)).unwrap());
        let source=attach("second.webm");
        e.remove_member(&r.id,&owner.id,&host.id).unwrap();
        assert!(!kept(&e,&r.id,&make(&host.id,source)).unwrap());
        assert!(kept(&e,&r.id,&make(&owner.id,source)).unwrap());
        e.end_meeting(&r.id,&owner.id,&json!({"meeting":key})).unwrap();
        assert!(!kept(&e,&r.id,&make(&owner.id,source)).unwrap());
    }

    #[test]
    fn audio_and_clip_participate_in_one_worker_and_keep_separate_current_slots() {
        let mut slots=Slots::default();
        let clip=|label:&str| Clip{run:1,publisher:"a".into(),attachment:1,generation:label.into(),data:vec![]};
        let video_key=(Kind::Clip,"same".into());
        let audio_key=(Kind::Audio,"same".into());
        slots.by_room.insert(video_key.clone(),clip("video"));
        slots.by_room.insert(audio_key.clone(),clip("audio"));
        assert_eq!(slots.select(Kind::Audio,"same",1).unwrap(),1);
        assert_eq!(slots.select(Kind::Clip,"elsewhere",2).unwrap_err().status,409);
        slots.clear(Kind::Clip,"same",1);
        assert!(!slots.pending.as_ref().unwrap().cancelled);
        assert!(!slots.by_room.contains_key(&video_key));
        assert_eq!(slots.by_room.get(&audio_key).unwrap().generation,"audio");
        slots.clear(Kind::Audio,"same",1);
        assert!(slots.pending.as_ref().unwrap().cancelled);
        assert!(slots.by_room.is_empty());
        assert_eq!(slots.select(Kind::Clip,"same",1).unwrap_err().status,409);
        slots.pending=None;
        assert_eq!(slots.select(Kind::Clip,"same",1).unwrap(),2);
        assert_eq!(Kind::Audio.cap(),96*1024);
        assert_eq!(Kind::Clip.cap(),512*1024);
    }

    #[test]
    fn occupied_rooms_do_not_evict_another_room() {
        let mut slots=Slots::default();
        for i in 0..MAX_SLOTS {
            slots.by_room.insert((Kind::Clip,i.to_string()),Clip{run:1,publisher:"a".into(),attachment:1,generation:"g".into(),data:vec![]});
        }
        assert_eq!(slots.select(Kind::Clip,"new",2).unwrap_err().status,409);
        assert_eq!(slots.by_room.len(),MAX_SLOTS);
        assert!(slots.select(Kind::Clip,"0",2).is_ok());
    }
}
