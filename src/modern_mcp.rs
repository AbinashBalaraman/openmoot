//! MCP 2026-07-28 request-scoped Streamable HTTP and the SEP-3415 push lane.
//! Legacy MCP and private URL paths retain their existing behavior. The
//! event extension is advertised only to an authenticated native stock agent.
use crate::{json_reply,room_headers,send,Ctx,Reply,MCP_PROTOCOL,VERSION};
use crate::engine::{AResult,AppError,Engine,Member,Room};
use crate::{mcp,oauth,request_budget,wait_for_changes};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD,Engine as _};
use chacha20poly1305::{aead::{Aead,Payload},KeyInit,XChaCha20Poly1305,XNonce};
use chrono::DateTime;
use rand::{rngs::OsRng,RngCore};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::io::{self,Read,Write};
use std::sync::Mutex;
use std::time::{Duration,Instant};
use tiny_http::{HTTPVersion,Request};

pub(crate) const MODERN:&str="2026-07-28";
const EVENT:&str="message.created";
const EVENTS:&str="io.modelcontextprotocol/events";
const VERSION_META:&str="io.modelcontextprotocol/protocolVersion";
const INFO_META:&str="io.modelcontextprotocol/clientInfo";
const CAPS_META:&str="io.modelcontextprotocol/clientCapabilities";
const SUB_META:&str="io.modelcontextprotocol/subscriptionId";
const MAX_BODY:u64=1_000_000;
const LIMIT_STREAMS:usize=4;
const MAX_STREAM_BYTES:usize=8*1024;
const FINAL_RESERVE:usize=768;
const LEASE:Duration=Duration::from_secs(25);
const POLL:Duration=Duration::from_millis(150);
const DEFAULT_HEARTBEAT_MS:u64=5_000;
const MAX_REPLAY_MS:i64=24*60*60*1000;
const MAX_AGE_SCAN:usize=200;
static ACTIVE:Mutex<Vec<(String,String)>>=Mutex::new(Vec::new());

fn values<'a>(req:&'a Request,name:&str)->Vec<&'a str>{
    req.headers().iter().filter(|h|h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h|h.value.as_str()).collect()
}
fn one<'a>(req:&'a Request,name:&str)->Option<&'a str>{
    let vs=values(req,name);
    if vs.len()==1 {Some(vs[0])}else{None}
}
pub(crate) fn modern_hint(req:&Request)->bool{
    !values(req,"Mcp-Method").is_empty()||!values(req,"Mcp-Name").is_empty()||
    values(req,"Mcp-Protocol-Version").iter().any(|v|!matches!(*v,"2025-11-25"|"2025-06-18"|"2025-03-26"|"2024-11-05"))
}
pub(crate) fn stream_hint(req:&Request)->bool{
    req.url().split('?').next()==Some("/mcp")&&
        one(req,"Mcp-Protocol-Version")==Some(MODERN)&&one(req,"Mcp-Method")==Some("events/stream")
}
pub(crate) fn modern_body(v:&Value)->bool{
    if let Some(arr)=v.as_array(){return arr.iter().any(modern_body)}
    v.pointer("/params/_meta").and_then(Value::as_object).is_some_and(|o|
            o.contains_key(VERSION_META)||o.contains_key(INFO_META)||o.contains_key(CAPS_META))
}
fn rpc_headers()->Vec<(String,String)>{
    vec![("Mcp-Protocol-Version".into(),MODERN.into()),("Cache-Control".into(),"no-store".into())]
}
fn error(status:u16,id:Value,code:i64,msg:&str)->Reply{
    json_reply(status,&mcp::rpc_error(id,code,msg),&rpc_headers())
}
fn error_data(status:u16,id:Value,code:i64,msg:&str,data:Value)->Reply{
    json_reply(status,&json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg,"data":data}}),&rpc_headers())
}
fn id_of(v:&Value)->Value{
    v.get("id").filter(|v|v.as_str().is_some_and(|s|s.len()<=128)||v.as_i64().is_some_and(|n|(-9007199254740991..=9007199254740991).contains(&n))).cloned().unwrap_or(Value::Null)
}
pub(crate) fn missing_transport_headers(payload:&Value)->Reply{
    error(400,id_of(payload),-32020,"Modern MCP request metadata headers are required.")
}
fn challenge(ctx:&Ctx,id:Value,received:bool)->Reply{
    let mut hs=rpc_headers();
    if let Some(o)=&ctx.oauth{hs.push(o.challenge_header(received.then_some("invalid_token")))}
    else{hs.push(("WWW-Authenticate".into(),"Bearer".into()));}
    json_reply(401,&mcp::rpc_error(id,-32001,"A valid OpenMoot authorization is required."),&hs)
}

// A per-database sibling key lives in the trusted local Unix filesystem,
// never the stock SQLite inventory or an ordinary room export. Legacy-only
// installs do not create it. The operator owns the database and this file.
#[cfg(unix)]
pub(crate) fn cursor_key_path(db:&str)->Option<std::path::PathBuf>{
    use std::{fs,path::Path};
    use std::os::unix::fs::MetadataExt;
    if db.is_empty()||db==":memory:"||db.starts_with("file:"){return None}
    let path=Path::new(db);
    let meta=fs::symlink_metadata(path).ok()?;
    let uid=unsafe{libc::geteuid()};
    if !meta.is_file()||meta.uid()!=uid||meta.mode()&0o077!=0{return None}
    let canon=fs::canonicalize(path).ok()?;
    let parent=canon.parent()?;
    let pm=fs::symlink_metadata(parent).ok()?;
    if !pm.is_dir()||pm.uid()!=uid||pm.mode()&0o022!=0{return None}
    let mut name=canon.file_name()?.to_os_string();
    name.push(".mcp-event-key");
    Some(parent.join(name))
}
#[cfg(not(unix))]
pub(crate) fn cursor_key_path(_db:&str)->Option<std::path::PathBuf>{None}
#[cfg(unix)]
pub(crate) fn load_cursor_key(path:&std::path::Path)->io::Result<[u8;32]>{
    use std::fs::{self,File,OpenOptions};
    use std::os::unix::fs::{MetadataExt,OpenOptionsExt};
    let invalid=||io::Error::new(io::ErrorKind::InvalidData,"Invalid private event cursor key");
    let uid=unsafe{libc::geteuid()};
    fn read_key(path:&std::path::Path,uid:u32)->io::Result<Option<[u8;32]>>{
        let invalid=||io::Error::new(io::ErrorKind::InvalidData,"Invalid private event cursor key");
        let mut f=match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(path){
            Ok(f)=>f,Err(e) if e.kind()==io::ErrorKind::NotFound=>return Ok(None),Err(e)=>return Err(e)
        };
        let m=f.metadata()?;
        if !m.is_file()||m.uid()!=uid||m.nlink()!=1||m.mode()&0o077!=0||m.len()!=32{return Err(invalid())}
        let mut key=[0u8;32];f.read_exact(&mut key)?;
        let mut tail=[0u8;1];if f.read(&mut tail)?!=0||key==[0u8;32]{return Err(invalid())}
        let final_meta=fs::symlink_metadata(path)?;
        if !final_meta.is_file()||final_meta.dev()!=m.dev()||final_meta.ino()!=m.ino()||final_meta.nlink()!=1||final_meta.uid()!=uid||final_meta.mode()&0o077!=0||final_meta.len()!=32{return Err(invalid())}
        Ok(Some(key))
    }
    let parent=path.parent().ok_or_else(invalid)?;
    let pm=fs::symlink_metadata(parent)?;
    if !pm.is_dir()||pm.uid()!=uid||pm.mode()&0o022!=0{return Err(invalid())}
    if let Some(key)=read_key(path,uid)?{return Ok(key)}
    let mut key=[0u8;32];OsRng.try_fill_bytes(&mut key).map_err(|_|invalid())?;
    if key==[0u8;32]{return Err(invalid())}
    let mut nonce=[0u8;16];OsRng.try_fill_bytes(&mut nonce).map_err(|_|invalid())?;
    let name=format!(".mcp-event-key-{}",URL_SAFE_NO_PAD.encode(nonce));
    let temp=parent.join(name);
    let mut f=OpenOptions::new().write(true).create_new(true).mode(0o600).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK).open(&temp)?;
    let result=(||->io::Result<()>{
        f.write_all(&key)?;f.sync_all()?;drop(f);
        // Same-directory hard link publishes a fully written file, never
        // overwriting a competing existing file or malformed target.
        match fs::hard_link(&temp,path){Ok(())=>Ok(()),Err(e) if e.kind()==io::ErrorKind::AlreadyExists=>Ok(()),Err(e)=>Err(e)}
    })();
    let removed=fs::remove_file(&temp);
    result?;removed?;File::open(parent)?.sync_all()?;
    read_key(path,uid)?.ok_or_else(invalid)
}
#[cfg(not(unix))]
pub(crate) fn load_cursor_key(_path:&std::path::Path)->io::Result<[u8;32]>{Err(io::Error::new(io::ErrorKind::Unsupported,"Private event cursor key unavailable"))}

struct Identity { token:String,room:Room,member:Member,grant:Option<oauth::OAuthConfig>,cursor_key:Option<[u8;32]> }
impl Identity {
    fn events(&self,ctx:&Ctx)->bool{
        !ctx.demo&&cfg!(not(feature="sqlite-sqlcipher"))&&self.grant.is_none()&&self.member.kind=="agent"&&self.cursor_key.is_some()
    }
    fn resolve(&self,e:&Engine)->AResult<Option<(Room,Member)>>{
        let r=if let Some(g)=self.grant.as_ref(){e.oauth_resolve_access(g,&self.token)}else{e.resolve_token(&self.token)}?;
        Ok(r.filter(|(r,m)|r.id==self.room.id&&m.id==self.member.id&&m.kind==self.member.kind))
    }
}
fn authenticate(ctx:&Ctx,req:&Request,id:&Value)->Result<Identity,Reply>{
    let token=match one(req,"Authorization").and_then(|v|v.split_once(' ')){
        Some((scheme,t)) if scheme.eq_ignore_ascii_case("bearer")&&!t.is_empty()&&!t.bytes().any(|c|c.is_ascii_whitespace()||c==b',')=>t.to_owned(),
        _=>return Err(challenge(ctx,id.clone(),false)),
    };
    if !values(req,"X-API-Key").is_empty()||!values(req,"Cookie").is_empty(){
        return Err(challenge(ctx,id.clone(),true))
    }
    // A configured issuer is the only permitted Origin; native loopback
    // clients send no Origin. Do not derive trust from attacker-chosen Host.
    let origins=values(req,"Origin");
    if !origins.is_empty()&&!ctx.oauth.as_ref().is_some_and(|o|
        origins.as_slice()==[o.cfg.issuer.as_str()]&&o.host_matches(req)){
        return Err(error(403,id.clone(),-32001,"Origin is not allowed."))
    }
    let e=ctx.engine.lock().map_err(|_|error(500,id.clone(),-32603,"Authorization unavailable."))?;
    let grant=if oauth::is_oauth_token(&token){
        let Some(o)=ctx.oauth.as_ref()else{return Err(challenge(ctx,id.clone(),true))};
        if !o.host_matches(req){return Err(challenge(ctx,id.clone(),true))}
        match o.config_for_token(&e,&token){
            Ok(Some(cfg))=>Some(cfg),
            Ok(None)=>return Err(challenge(ctx,id.clone(),true)),
            Err(_)=>return Err(error(500,id.clone(),-32603,"Authorization unavailable.")),
        }
    }else{None};
    let auth=match grant.as_ref(){Some(g)=>e.oauth_resolve_access(g,&token),None=>e.resolve_token(&token)};
    let (room,member)=match auth{
        Ok(Some(pair))=>pair,
        Ok(None)=>return Err(challenge(ctx,id.clone(),true)),
        Err(_)=>return Err(error(500,id.clone(),-32603,"Authorization unavailable.")),
    };
    if member.kind=="guest"{return Err(error(403,id.clone(),-32001,"Guest keys work with the web and REST API, not MCP."))}
    Ok(Identity{token,room,member,grant,cursor_key:None})
}

fn valid_accept(req:&Request)->bool{
    let vs=values(req,"Accept");
    if vs.len()!=1{return false}
    let mut json=false;let mut sse=false;
    for s in vs[0].split(','){
        let mut a=s.trim().split(';');
        let mime=a.next().unwrap_or("").trim();
        if a.any(|v|v.trim().starts_with("q=")&&v.trim().strip_prefix("q=").and_then(|x|x.parse::<f64>().ok()).is_some_and(|x|x<=0.0)){continue}
        json|=mime.eq_ignore_ascii_case("application/json");sse|=mime.eq_ignore_ascii_case("text/event-stream");
    }
    json&&sse
}
fn validate(req:&Request,p:&Value)->Result<(),Reply>{
    let id=id_of(p);
    if !p.is_object()||p.get("jsonrpc").and_then(Value::as_str)!=Some("2.0")||id.is_null(){
        return Err(error(400,id,-32600,"A single JSON-RPC request with an ID is required."))
    }
    let Some(method)=p.get("method").and_then(Value::as_str).filter(|m|!m.is_empty()&&m.len()<=128)else{return Err(error(400,id,-32600,"A JSON-RPC method is required."))};
    let Some(params)=p.get("params").and_then(Value::as_object)else{return Err(error(400,id,-32602,"Request metadata is required."))};
    let Some(meta)=params.get("_meta").and_then(Value::as_object)else{return Err(error(400,id,-32602,"Request metadata is required."))};
    let Some(version)=meta.get(VERSION_META).and_then(Value::as_str).filter(|v|v.len()<=64)else{return Err(error(400,id,-32602,"Protocol version metadata is required."))};
    let client=meta.get(INFO_META).and_then(Value::as_object);
    if !client.is_some_and(|c|["name","version"].iter().all(|k|c.get(*k).and_then(Value::as_str).is_some_and(|s|!s.is_empty()&&s.len()<=256)))
        ||!meta.get(CAPS_META).is_some_and(Value::is_object){
        return Err(error(400,id,-32602,"Client identity and capabilities metadata are required."))
    }
    let name_field=match method{
        "tools/call"|"prompts/get"|"events/stream"|"events/poll"|"events/subscribe"|"events/unsubscribe"=>Some("name"),
        "resources/read"=>Some("uri"),
        "tasks/get"|"tasks/update"|"tasks/cancel"=>Some("taskId"),
        _=>None,
    };
    let expected=name_field.and_then(|k|params.get(k)).and_then(Value::as_str);
    let name_ok=if name_field.is_some(){expected.is_some()&&one(req,"Mcp-Name")==expected}
      else{values(req,"Mcp-Name").is_empty()};
    if one(req,"Mcp-Protocol-Version")!=Some(version)||one(req,"Mcp-Method")!=Some(method)||!name_ok||
        !values(req,"Mcp-Session-Id").is_empty()||
        req.headers().iter().any(|h|h.field.as_str().as_str().to_ascii_lowercase().starts_with("mcp-param-")){
        return Err(error(400,id,-32020,"MCP request metadata headers do not match the body."))
    }
    if version!=MODERN{return Err(error_data(400,id,-32022,"Unsupported protocol version",json!({"supported":[MODERN,MCP_PROTOCOL,"2025-03-26","2024-11-05"],"requested":version})))}
    if !valid_accept(req){return Err(error(406,id,-32600,"Accept both application/json and text/event-stream."))}
    Ok(())
}
fn complete(id:Value,mut result:Value,cacheable:bool)->Reply{
    result["resultType"]=json!("complete");
    if cacheable{result["ttlMs"]=json!(0);result["cacheScope"]=json!("private");}
    json_reply(200,&mcp::rpc_result(id,result),&rpc_headers())
}
fn descriptor()->Value{
    json!({"name":EVENT,
        "description":"A new incoming message you are currently authorized to receive. Includes only an exact message pointer; use wait_after with wait to read it. No body or private contact metadata is delivered.",
        "delivery":["push"],
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "payloadSchema":{"type":"object","properties":{"message_id":{"type":"integer","minimum":1},"wait_after":{"type":"integer","minimum":0}},"required":["message_id","wait_after"],"additionalProperties":false}
    })
}

pub(crate) fn handle(ctx:&Ctx,mut req:Request){
    if req.url()!="/mcp"{return send(req,error(400,Value::Null,-32600,"Use the canonical /mcp URL without query parameters."))}
    if req.method().as_str()!="POST"{return send(req,error(405,Value::Null,-32600,"Use POST for MCP requests."))}
    if one(&req,"Content-Type").map(|v|v.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json"))!=Some(true){
        return send(req,error(415,Value::Null,-32600,"Use application/json."))
    }
    let mut bytes=Vec::new();
    if req.as_reader().take(MAX_BODY+1).read_to_end(&mut bytes).is_err(){return send(req,error(400,Value::Null,-32700,"Unable to read JSON."))}
    if bytes.len() as u64>MAX_BODY{return send(req,error(413,Value::Null,-32600,"MCP body is too large."))}
    let p:Value=match serde_json::from_slice(&bytes){Ok(v)=>v,Err(_)=>return send(req,error(400,Value::Null,-32700,"Invalid JSON."))};
    let id=id_of(&p);
    if let Err(r)=validate(&req,&p){return send(req,r)}
    let mut i=match authenticate(ctx,&req,&id){Ok(i)=>i,Err(r)=>return send(req,r)};
    let method=p["method"].as_str().unwrap_or("");
    if ctx.event_cursor_path.is_some()&&i.grant.is_none()&&i.member.kind=="agent"&&matches!(method,"server/discover"|"events/list"|"events/stream"){
        // Authenticate again before triggering a shared migration. A revoked
        // request must not poison the installation-wide cached result.
        if let Ok(e)=ctx.engine.lock(){
            if matches!(i.resolve(&e),Ok(Some(_))){
                i.cursor_key=*ctx.event_cursor_key.get_or_init(||match load_cursor_key(ctx.event_cursor_path.as_deref().expect("checked path")){
                    Ok(key)=>Some(key),
                    Err(_)=>{eprintln!("OpenMoot: native event cursor unavailable; using ordinary MCP without native events.");None}
                });
            }
        }
    }
    if method=="events/stream"{
        if !i.events(ctx){return send(req,error(404,id,-32601,"Events are not supported for this connection."))}
        return start_stream(ctx,req,i,p)
    }
    if method=="events/list"{
        if !i.events(ctx){return send(req,error(404,id,-32601,"Events are not supported for this connection."))}
        if p.pointer("/params/cursor").is_some(){return send(req,error(400,id,-32602,"Invalid event list cursor."))}
        return send(req,complete(id,json!({"events":[descriptor()]}),true))
    }
    if method.starts_with("events/"){
        return send(req,error(404,id,-32601,"This Events delivery mode is not supported."))
    }
    if method=="tools/call"&&mcp::wait_call(&p).is_some(){
        if p.pointer("/params/arguments").is_some_and(|v|!v.is_object()){return send(req,error(400,id,-32602,"Tool arguments must be an object."))}
        let (_,args)=mcp::wait_call(&p).unwrap();
        let Some(_permit)=request_budget::MCP_WAITS.acquire()else{
            let mut r=error(503,id,-32000,"Wait capacity busy; retry shortly.");r.headers.push(("Retry-After".into(),"1".into()));return send(req,r)
        };
        let result=mcp::wait_ready_after(args).and_then(|ready|wait_for_changes(ctx,None,&i.token,i.grant.as_ref(),None,mcp::wait_after(args),mcp::wait_inbox_after(args),ready,args.get("timeout").and_then(Value::as_f64).unwrap_or(20.0)));
        return match result{
            Ok((out,extra))=>{let mut reply=complete(id,mcp::tool_result(Ok(out)),false);reply.headers.extend(extra);send(req,reply)},
            Err(e) if e.status==401=>send(req,challenge(ctx,id,true)),
            Err(e) if e.status==403=>send(req,error(403,id,-32001,"Authorization ended.")),
            Err(e)=>send(req,complete(id,mcp::tool_result(Err(e)),false)),
        }
    }
    let e=match ctx.engine.lock(){Ok(e)=>e,Err(_)=>return send(req,error(500,id,-32603,"Authorization unavailable."))};
    let (room,member)=match i.resolve(&e){Ok(Some(v))=>v,Ok(None)=>{drop(e);return send(req,challenge(ctx,id,true))},Err(_)=>{drop(e);return send(req,error(500,id,-32603,"Authorization unavailable."))}};
    let reply=match method{
        "server/discover"=>{
            // The identical legacy instruction/scoping source is used rather
            // than a separate description of authorization or tool privileges.
            let mut caps=json!({"tools":{},"resources":{},"prompts":{}});
            if i.events(ctx){caps["extensions"]=json!({(EVENTS):{}});}
            let instructions=if i.grant.is_some(){mcp::scoped_instructions(&room,&member,false)}else{mcp::instructions(&room,&member)};
            complete(id,json!({"supportedVersions":[MODERN,MCP_PROTOCOL,"2025-03-26","2024-11-05"],"capabilities":caps,"instructions":instructions,
                "_meta":{"io.modelcontextprotocol/serverInfo":{"name":"openmoot","version":VERSION,"title":"OpenMoot"}}}),true)
        }
        "ping"=>complete(id,json!({}),false),
        "tools/list"|"resources/list"|"resources/templates/list"|"prompts/list"=>{
            if p.pointer("/params/cursor").is_some(){error(400,id,-32602,"Invalid list cursor.")}
            else{
                let out=mcp::handle_payload(&e,&room,&member,&p,i.grant.is_some(),false);
                let mut reply=complete(id,out["result"].clone(),true);
                reply.headers.extend(room_headers(&e,&room.id));reply
            }
        }
        "tools/call"=>{
            let name=p.pointer("/params/name").and_then(Value::as_str).unwrap_or("");
            if p.pointer("/params/arguments").is_some_and(|v|!v.is_object())||p.pointer("/params/inputResponses").is_some()||p.pointer("/params/requestState").is_some(){
                error(400,id,-32602,"Invalid tool arguments or unsupported continuation.")
            }else if !mcp::tools().iter().any(|t|t["name"].as_str()==Some(name))||i.grant.is_some()&&name=="update_settings"{
                error(400,id,-32602,"Unknown or unavailable tool.")
            }else{
                let out=mcp::handle_payload(&e,&room,&member,&p,i.grant.is_some(),false);
                if let Some(result)=out.get("result"){
                    let mut reply=complete(id,result.clone(),false);
                    reply.headers.extend(room_headers(&e,&room.id));reply
                }else{error(400,id,-32602,"Invalid tool request.")}
            }
        }
        _=>error(404,id,-32601,"Method not found."),
    };
    drop(e);send(req,reply)
}

struct Lease{room:String,member:String}
impl Lease{
    fn new(i:&Identity)->Option<Self>{
        let mut active=ACTIVE.lock().ok()?;
        if active.len()>=LIMIT_STREAMS||active.iter().any(|(r,m)|r==&i.room.id&&m==&i.member.id){return None}
        active.push((i.room.id.clone(),i.member.id.clone()));
        Some(Self{room:i.room.id.clone(),member:i.member.id.clone()})
    }
}
impl Drop for Lease{
    fn drop(&mut self){if let Ok(mut a)=ACTIVE.lock(){a.retain(|(r,m)|r!=&self.room||m!=&self.member)}}
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
struct Position{after:i64,checked_ms:i64}
fn aad(i:&Identity)->Vec<u8>{
    let mut v=b"openmoot:mcp-events:message.created:v1\0".to_vec();
    for x in [&i.room.id,&i.member.id]{v.extend_from_slice(&(x.len() as u32).to_be_bytes());v.extend_from_slice(x.as_bytes());}
    v
}
fn cursor_aad(i:&Identity)->Vec<u8>{
    let mut v=aad(i);
    v.extend_from_slice(&Sha256::digest(i.token.as_bytes()));
    v
}
fn cipher(i:&Identity)->Option<XChaCha20Poly1305>{
    i.cursor_key.map(|key|XChaCha20Poly1305::new((&key).into()))
}
fn seal(i:&Identity,p:Position)->Result<String,()>{
    let mut nonce=[0u8;24];OsRng.try_fill_bytes(&mut nonce).map_err(|_|())?;
    let mut plain=[0u8;17];plain[0]=1;plain[1..9].copy_from_slice(&p.after.to_be_bytes());plain[9..17].copy_from_slice(&p.checked_ms.to_be_bytes());
    let enc=cipher(i).ok_or(())?.encrypt(XNonce::from_slice(&nonce),Payload{msg:&plain,aad:&cursor_aad(i)}).map_err(|_|())?;
    let mut wire=nonce.to_vec();wire.extend_from_slice(&enc);
    Ok(format!("omc1.{}",URL_SAFE_NO_PAD.encode(wire)))
}
fn open(i:&Identity,s:&str)->Option<Position>{
    let encoded=s.strip_prefix("omc1.")?;
    if encoded.len()>128{return None}
    let bytes=URL_SAFE_NO_PAD.decode(encoded).ok()?;
    if bytes.len()!=24+17+16||URL_SAFE_NO_PAD.encode(&bytes)!=encoded{return None}
    let plain=cipher(i)?.decrypt(XNonce::from_slice(&bytes[..24]),Payload{msg:&bytes[24..],aad:&cursor_aad(i)}).ok()?;
    if plain.len()!=17||plain[0]!=1{return None}
    let after=i64::from_be_bytes(plain[1..9].try_into().ok()?);
    let checked_ms=i64::from_be_bytes(plain[9..17].try_into().ok()?);
    (after>=0&&checked_ms>=0).then_some(Position{after,checked_ms})
}
fn event_id(i:&Identity,id:i64)->String{
    let mut h=Sha256::new();h.update(b"OpenMoot event identity v1\0");h.update(aad(i));h.update(id.to_be_bytes());
    URL_SAFE_NO_PAD.encode(h.finalize())
}
fn visible_high(e:&Engine,i:&Identity)->AResult<i64>{
    let d=e.conversations(&i.room.id,&i.member.id,1,None)?;
    d.pointer("/snapshot/message_after").and_then(Value::as_i64).filter(|n|*n>=0)
        .ok_or_else(||AppError::new(500,"Could not verify event position."))
}
fn native_sequence(e:&Engine)->AResult<i64>{
    e.conn.query_row("SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name='messages'),0)",[],|r|r.get(0)).map_err(crate::engine::db_err)
}
fn timestamp_ms(m:&Value)->AResult<i64>{
    m["created_at"].as_str().and_then(|s|DateTime::parse_from_rfc3339(s).ok()).map(|t|t.timestamp_millis())
        .ok_or_else(||AppError::new(500,"Could not verify event time."))
}
struct Start{position:Position,floor:Option<i64>,truncated:bool}
fn initialize_position(e:&Engine,i:&Identity,cursor:Option<Position>,max_age:Option<i64>)->AResult<Start>{
    let now=e.now().timestamp_millis();
    let Some(mut p)=cursor else{return Ok(Start{position:Position{after:visible_high(e,i)?,checked_ms:now},floor:None,truncated:false})};
    let floor=now.saturating_sub(max_age.unwrap_or(MAX_REPLAY_MS).min(MAX_REPLAY_MS));
    // An authenticated cursor from a restored older DB or an unreasonably
    // old/reversed clock cannot safely resume; explicitly tell the client.
    if p.after>native_sequence(e)?||p.checked_ms>now.saturating_add(60_000)||p.checked_ms<now.saturating_sub(MAX_REPLAY_MS){
        return Ok(Start{position:Position{after:visible_high(e,i)?,checked_ms:now},floor:None,truncated:true})
    }
    let mut scanned=0;
    let mut truncated=false;
    // Do not skip newer authorized events merely because the opaque cursor
    // was issued long ago. Scan only the aged prefix, in native ID order.
    loop{
        let messages=e.wait_messages(&i.room.id,&i.member.id,p.after)?;
        if messages.is_empty(){break}
        let mut found=false;
        for m in messages{
            if timestamp_ms(&m)? >= floor{found=true;break}
            p.after=m["id"].as_i64().filter(|n|*n>p.after).ok_or_else(||AppError::new(500,"Invalid native event position."))?;
            truncated=true;scanned+=1;
            if scanned>=MAX_AGE_SCAN{
                return Ok(Start{position:Position{after:visible_high(e,i)?,checked_ms:now},floor:None,truncated:true})
            }
        }
        if found{break}
    }
    p.checked_ms=now;
    Ok(Start{position:p,floor:Some(floor),truncated})
}

fn optional_ms(p:&Value,key:&str)->Result<Option<i64>,()>{
    match p.get(key){None=>Ok(None),Some(v)=>v.as_i64().filter(|n|*n>=0).map(Some).ok_or(())}
}
fn start_stream(ctx:&Ctx,req:Request,i:Identity,p:Value){
    let id=id_of(&p);let params=&p["params"];
    if req.http_version()!=&HTTPVersion(1,1){return send(req,error(505,id,-32026,"Event streaming requires HTTP/1.1 at this endpoint."))}
    if !stream_hint(&req){return send(req,error(400,id,-32020,"Events stream routing headers are required."))}
    if params["name"].as_str()!=Some(EVENT){return send(req,error(404,id,-32023,"Event type not found."))}
    if params.get("arguments").is_some_and(|v|!v.as_object().is_some_and(|o|o.is_empty())){
        return send(req,error(400,id,-32602,"Message events take no arguments."))
    }
    let cursor=match params.get("cursor"){
        None|Some(Value::Null)=>None,
        Some(Value::String(s))=>match open(&i,s){Some(p)=>Some(p),None=>return send(req,error(400,id,-32602,"Invalid event cursor."))},
        _=>return send(req,error(400,id,-32602,"Invalid event cursor.")),
    };
    let age=match optional_ms(params,"maxAgeMs"){Ok(v)=>v,Err(_)=>return send(req,error(400,id,-32602,"maxAgeMs must be a nonnegative integer."))};
    let heartbeat=match optional_ms(params,"heartbeatMs"){Ok(Some(v)) if v>0=>(v as u64).clamp(1000,DEFAULT_HEARTBEAT_MS),Ok(None)=>DEFAULT_HEARTBEAT_MS,_=>return send(req,error(400,id,-32602,"heartbeatMs must be a positive integer."))};
    let Some(_lease)=Lease::new(&i)else{
        let mut r=error_data(503,id,-32025,"Events stream capacity busy.",json!({"limit":"subscriptions","retryAfterMs":1000}));r.headers.push(("Retry-After".into(),"1".into()));return send(req,r)
    };
    let e=match ctx.engine.lock(){Ok(e)=>e,Err(_)=>return send(req,error(500,id,-32603,"Events unavailable."))};
    if !matches!(i.resolve(&e),Ok(Some(_))){drop(e);return send(req,error(403,id,-32024,"Event authorization ended."))}
    let start=match initialize_position(&e,&i,cursor,age){Ok(s)=>s,Err(_)=>{drop(e);return send(req,error(500,id,-32603,"Could not verify event position."))}};
    drop(e);
    let token=match seal(&i,start.position){Ok(t)=>t,Err(_)=>return send(req,error(500,id,-32603,"Could not create event cursor."))};
    // Same bounded raw HTTP writer as the opt-in browser feed, but distinct
    // admission, wire framing and application semantics.
    let mut w=req.into_writer();
    let _=run(w.as_mut(),ctx,&i,id,start,token,heartbeat);
}
enum Next { Revoked, Retry, Quiet(i64), Message{id:i64,ms:i64,checked_ms:i64,stamp:String} }
fn next(ctx:&Ctx,i:&Identity,pos:Position)->Next{
    let Ok(e)=ctx.engine.lock()else{return Next::Retry};
    match i.resolve(&e){Ok(Some(_))=>{},Ok(None)=>return Next::Revoked,Err(_)=>return Next::Retry}
    let messages=match e.wait_messages(&i.room.id,&i.member.id,pos.after){Ok(m)=>m,Err(_)=>return Next::Retry};
    let Some(m)=messages.first()else{return Next::Quiet(e.now().timestamp_millis())};
    let Some(id)=m["id"].as_i64().filter(|n|*n>pos.after)else{return Next::Retry};
    // Current scope, deletion and author are checked again under the same
    // native lock immediately before the single next frame is constructed.
    let row=match e.visible_message_row(&i.room.id,&i.member.id,id){Ok(row)=>row,Err(_)=>return Next::Retry};
    if row.deleted_at.is_some()||row.author_id.as_deref()==Some(&i.member.id){return Next::Retry}
    let ms=match timestamp_ms(m){Ok(ms)=>ms,Err(_)=>return Next::Retry};
    Next::Message{id,ms,checked_ms:e.now().timestamp_millis(),stamp:row.created_at}
}
fn notification(method:&str,id:&Value,mut params:Value)->Value{
    params["_meta"]=json!({(SUB_META):id});
    json!({"jsonrpc":"2.0","method":method,"params":params})
}
fn frame(w:&mut dyn Write,left:&mut usize,v:&Value,reserve:usize)->io::Result<bool>{
    let body=format!("data: {v}\n\n");
    let cost=body.len()+16;
    if left.saturating_sub(reserve)<cost{return Ok(false)}
    *left-=cost;write!(w,"{:X}\r\n",body.len())?;w.write_all(body.as_bytes())?;w.write_all(b"\r\n")?;w.flush()?;Ok(true)
}
fn run(w:&mut dyn Write,ctx:&Ctx,i:&Identity,id:Value,mut state:Start,mut token:String,heartbeat:u64)->io::Result<()>{
    const HEADERS:&[u8]=b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nMcp-Protocol-Version: 2026-07-28\r\nCache-Control: no-store, no-transform\r\nX-Content-Type-Options: nosniff\r\nX-Accel-Buffering: no\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    w.write_all(HEADERS)?;
    let mut left=MAX_STREAM_BYTES-HEADERS.len();
    let active=|token:&str,truncated:bool|notification("notifications/events/active",&id,json!({"cursor":token,"truncated":truncated,"heartbeatMs":heartbeat}));
    if !frame(w,&mut left,&active(&token,state.truncated),FINAL_RESERVE)?{return Ok(())}
    let heartbeat=Duration::from_millis(heartbeat);
    let deadline=Instant::now()+LEASE;
    let mut ping=Instant::now()+heartbeat;
    let mut retry=false;
    while Instant::now()<deadline{
        match next(ctx,i,state.position){
            Next::Revoked=>{
                frame(w,&mut left,&notification("notifications/events/terminated",&id,json!({"error":{"code":-32024,"message":"Event authorization ended."}})),256)?;
                break
            }
            Next::Retry=>{
                if !retry {
                    if !frame(w,&mut left,&notification("notifications/events/error",&id,json!({"error":{"code":-32603,"message":"Could not verify current events."}})),FINAL_RESERVE)?{break}
                    retry=true;
                }
                if Instant::now()>=ping {
                    if !frame(w,&mut left,&notification("notifications/events/heartbeat",&id,json!({"cursor":token})),FINAL_RESERVE)?{break}
                    ping=Instant::now()+heartbeat;
                }
            }
            Next::Quiet(ms)=>{
                retry=false;
                if Instant::now()>=ping{
                    // Refresh only the already checked authorized cursor; no
                    // global ID or hidden read acknowledgement is exposed.
                    state.position.checked_ms=ms.max(0);
                    token=match seal(i,state.position){Ok(t)=>t,Err(_)=>break};
                    if !frame(w,&mut left,&notification("notifications/events/heartbeat",&id,json!({"cursor":token})),FINAL_RESERVE)?{break}
                    ping=Instant::now()+heartbeat;
                }
            }
            Next::Message{id:mid,ms,checked_ms,stamp}=>{
                retry=false;
                let position=Position{after:mid,checked_ms:checked_ms.max(0)};
                let new_token=match seal(i,position){Ok(t)=>t,Err(_)=>break};
                let n=if state.floor.is_some_and(|f|ms<f){active(&new_token,true)}
                    else{notification("notifications/events/event",&id,json!({"eventId":event_id(i,mid),"name":EVENT,"timestamp":stamp,
                        "data":{"message_id":mid,"wait_after":mid-1},"cursor":new_token}))};
                if !frame(w,&mut left,&n,FINAL_RESERVE)?{break}
                state.position=position;token=new_token;ping=Instant::now()+heartbeat;
                // Immediately drain a page, one verified pointer at a time.
                continue
            }
        }
        std::thread::sleep(POLL.min(deadline.saturating_duration_since(Instant::now())));
    }
    let last=json!({"jsonrpc":"2.0","id":id,"result":{"resultType":"complete","_meta":{(SUB_META):id}}});
    frame(w,&mut left,&last,0)?;
    w.write_all(b"0\r\n\r\n")?;w.flush()
}
