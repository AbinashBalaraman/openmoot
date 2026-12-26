//! Optional URL bearer capabilities for clients unable to use OAuth/header auth.
//! These are MCP-only, expiring, scoped to one current dedicated credential.
//! URL secrets can leak in client/proxy logs. Operator acknowledgement is mandatory.
use crate::engine::{AResult,AppError,Engine,Member,Room};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD,Engine as _};
use rand::{rngs::OsRng,RngCore};
use rusqlite::{params,OptionalExtension,Transaction,TransactionBehavior};
use serde::Deserialize;
use serde_json::{json,Value};
use sha2::{Sha256,Digest};
use std::{io::Read,path::Path};
use subtle::ConstantTimeEq;

pub(crate) const PREFIX:&str="/mcp/connect/";
const MAX_FILE:usize=8192;
const DAY:i64=86400;
const DEFAULT_DAYS:i64=7;
const MAX_DAYS:i64=30;
const MAX_ACTIVE_AGENT:i64=2;
const MAX_ACTIVE_ROOM:i64=40;
const BAD_CONFIG:&str="Invalid MCP link config: require a private file, canonical HTTPS DNS origin, exact expected room, and explicit path-secret logging-risk acknowledgement.";
const SCHEMA:&str=r#"
 CREATE TABLE IF NOT EXISTS mcp_link_capabilities (
 id TEXT PRIMARY KEY, room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
 agent_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
 digest BLOB NOT NULL UNIQUE, credential_digest BLOB NOT NULL, binding_digest BLOB NOT NULL,
 created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, revoked_at INTEGER);
 CREATE INDEX IF NOT EXISTS mcp_link_room_scope ON mcp_link_capabilities(room_id,agent_id,expires_at);
"#;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigFile {origin:String,room_id:String,accept_path_secret_logging_risk:bool}
pub(crate) struct McpLinkConfig {pub(crate) origin:String,pub(crate) room_id:String,authority:String}
fn unavailable()->AppError{AppError::new(404,"MCP link unavailable.")}
fn db_failure(_:rusqlite::Error)->AppError{AppError::new(503,"MCP link storage unavailable.")}
fn digest(x:&str)->Vec<u8>{Sha256::digest(x.as_bytes()).to_vec()}
fn equal(a:&[u8],b:&[u8])->bool{a.len()==b.len()&&bool::from(a.ct_eq(b))}
fn nonce(prefix:&str)->AResult<String>{
 let mut b=[0u8;32];OsRng.try_fill_bytes(&mut b).map_err(|_|AppError::new(503,"MCP link generation unavailable."))?;
 Ok(format!("{prefix}{}",URL_SAFE_NO_PAD.encode(b)))
}
fn valid_id(id:&str)->bool{!id.is_empty()&&id.len()<=128&&id.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_'))}
fn valid_nonce(value:&str,prefix:&str)->bool{
 let Some(s)=value.strip_prefix(prefix) else{return false};
 if s.len()!=43 || !s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'-'|b'_')){return false;}
 URL_SAFE_NO_PAD.decode(s).is_ok_and(|bytes|bytes.len()==32&&URL_SAFE_NO_PAD.encode(bytes)==s)
}
fn authority(origin:&str)->Option<&str>{
 let raw=origin.strip_prefix("https://")?;
 if raw.len()>260 || !raw.is_ascii(){return None;}
 let (host,port)=match raw.split_once(':'){
    Some((h,p))=>{let n=p.parse::<u16>().ok()?;if n==0||n==443||n.to_string()!=p{return None;}(h,Some(p))},None=>(raw,None)
 };
 let _=port;
 // Only canonical DNS names, no userinfo, escapes, ambiguous IP literals,
 // fragments, query strings, slash paths, trailing dots or case aliases.
 if host.len()>253||!host.contains('.')||host.split('.').any(|l|l.is_empty()||l.len()>63||
    !l.as_bytes()[0].is_ascii_alphanumeric()||!l.as_bytes()[l.len()-1].is_ascii_alphanumeric()||
    !l.bytes().all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||b==b'-')) {return None;}
 let last=host.rsplit('.').next()?;
 if !last.as_bytes()[0].is_ascii_lowercase() || (last.starts_with("0x")&&last[2..].bytes().all(|b|b.is_ascii_hexdigit())){return None;}
 Some(raw)
}
fn config_bytes(path:&Path)->Result<Vec<u8>,String>{
 if !path.is_absolute(){return Err(BAD_CONFIG.into());}
 let mut opts=std::fs::OpenOptions::new();opts.read(true);
 #[cfg(unix)] {use std::os::unix::fs::OpenOptionsExt;opts.custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK);}
 let file=opts.open(path).map_err(|_|BAD_CONFIG.to_string())?;
 let meta=file.metadata().map_err(|_|BAD_CONFIG.to_string())?;
 if !meta.is_file()||meta.len()>MAX_FILE as u64{return Err(BAD_CONFIG.into());}
 #[cfg(unix)] {use std::os::unix::fs::{MetadataExt,PermissionsExt};if meta.permissions().mode()&0o077!=0||meta.nlink()!=1||meta.uid()!=unsafe{libc::geteuid()}{return Err(BAD_CONFIG.into());}}
 let mut raw=Vec::new();file.take((MAX_FILE+1) as u64).read_to_end(&mut raw).map_err(|_|BAD_CONFIG.to_string())?;
 if raw.len()>MAX_FILE{return Err(BAD_CONFIG.into());}Ok(raw)
}
impl McpLinkConfig{
 pub(crate) fn load(path:&Path,e:&Engine,expected_room_code:&str)->Result<Self,String>{
    if cfg!(feature="sqlite-sqlcipher"){return Err("MCP links not qualified for this storage profile.".into());}
    let parsed:ConfigFile=serde_json::from_slice(&config_bytes(path)?).map_err(|_|BAD_CONFIG.to_string())?;
    if !parsed.accept_path_secret_logging_risk||!valid_id(&parsed.room_id){return Err(BAD_CONFIG.into());}
    let auth=authority(&parsed.origin).ok_or_else(||BAD_CONFIG.to_string())?.to_string();
    let room=e.get_room_by_id(&parsed.room_id).map_err(|_|BAD_CONFIG.to_string())?.ok_or_else(||BAD_CONFIG.to_string())?;
    if room.code!=expected_room_code{return Err(BAD_CONFIG.into());}
    e.conn.execute_batch(SCHEMA).map_err(|_|"MCP link storage initialization failed.".to_string())?;
    Ok(Self{origin:parsed.origin,room_id:parsed.room_id,authority:auth})
 }
 pub(crate) fn host_matches(&self,req:&tiny_http::Request)->bool{
    if !req.remote_addr().is_some_and(|a|a.ip().is_loopback()){return false;}
    let mut hosts=req.headers().iter().filter(|h|h.field.as_str().as_str().eq_ignore_ascii_case("Host"));
    hosts.next().is_some_and(|h|h.value.as_str()==self.authority.as_str())&&hosts.next().is_none()
 }
 fn binding(&self)->Vec<u8>{digest(&serde_json::to_string(&[&self.origin,&self.room_id]).expect("string array"))}
 fn owner(&self,e:&Engine,room:&str,actor:&str)->AResult<()>{
    if room!=self.room_id{return Err(unavailable());}
    if e.ensure_member(room,actor).map_err(|_|unavailable())?.kind!="owner"{return Err(unavailable());}Ok(())
 }
 fn dedicated(&self,e:&Engine,agent:&str)->AResult<Member>{
    let m=e.ensure_member(&self.room_id,agent).map_err(|_|unavailable())?;
    if m.kind!="agent"||m.api_key.as_deref().is_none_or(str::is_empty){return Err(unavailable());}Ok(m)
 }
 pub(crate) fn issue(&self,e:&Engine,room:&str,actor:&str,b:&Value)->AResult<Value>{
    self.owner(e,room,actor)?;
    if !b.as_object().is_some_and(|m|m.keys().all(|k|matches!(k.as_str(),"member_id"|"ttl_days"))){return Err(AppError::new(400,"Invalid MCP link request."));}
    let agent=b.get("member_id").and_then(Value::as_str).filter(|x|valid_id(x)).ok_or_else(||AppError::new(400,"Choose a dedicated agent."))?;
    let days=match b.get("ttl_days"){None=>DEFAULT_DAYS,Some(v)=>v.as_i64().filter(|x|1<=*x&&*x<=MAX_DAYS).ok_or_else(||AppError::new(400,"Choose a link expiry of 1–30 days."))?};
    let now=e.now().timestamp();let exp=now+days*DAY;
    let tx=Transaction::new_unchecked(&e.conn,TransactionBehavior::Immediate).map_err(db_failure)?;
    let member=self.dedicated(e,agent)?;
    let credential=digest(member.api_key.as_deref().ok_or_else(unavailable)?);let binding=self.binding();
    // Discard expired/revoked/obsolete credential records, not current
    // unexpired capabilities. Rotation makes old records inactive immediately.
    tx.execute("DELETE FROM mcp_link_capabilities WHERE room_id=? AND (expires_at<=? OR revoked_at IS NOT NULL OR binding_digest<>? OR (agent_id=? AND credential_digest<>?))",params![room,now,binding,agent,credential]).map_err(db_failure)?;
    // Current room capacity counts live credentials, not obsolete links
    // left by key rotation of other dedicated members.
    let remaining={
       let mut q=tx.prepare("SELECT id,agent_id,credential_digest FROM mcp_link_capabilities WHERE room_id=?").map_err(db_failure)?;
       let rows=q.query_map([room],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Vec<u8>>(2)?))).map_err(db_failure)?;
       rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_failure)?
    };
    for (id,member_id,old_digest) in remaining {
        let current=e.get_member(&member_id).map_err(|_|AppError::new(503,"MCP link storage unavailable."))?;
        if !current.is_some_and(|m|m.room_id==room&&m.kind=="agent"&&m.api_key.as_deref().is_some_and(|key|equal(&old_digest,&digest(key)))){
            tx.execute("DELETE FROM mcp_link_capabilities WHERE room_id=? AND id=?",params![room,id]).map_err(db_failure)?;
        }
    }
    let active_agent:i64=tx.query_row("SELECT count(*) FROM mcp_link_capabilities WHERE room_id=? AND agent_id=? AND revoked_at IS NULL AND expires_at>?",params![room,agent,now],|r|r.get(0)).map_err(db_failure)?;
    let active_room:i64=tx.query_row("SELECT count(*) FROM mcp_link_capabilities WHERE room_id=? AND revoked_at IS NULL AND expires_at>?",params![room,now],|r|r.get(0)).map_err(db_failure)?;
    if active_agent>=MAX_ACTIVE_AGENT||active_room>=MAX_ACTIVE_ROOM{return Err(AppError::new(409,"Revoke an existing MCP link before creating another."));}
    let id=nonce("oml_")?;let secret=nonce("omc_")?;
    tx.execute("INSERT INTO mcp_link_capabilities(id,room_id,agent_id,digest,credential_digest,binding_digest,created_at,expires_at) VALUES(?,?,?,?,?,?,?,?)",params![id,room,agent,digest(&secret),credential,binding,now,exp]).map_err(db_failure)?;
    tx.commit().map_err(db_failure)?;
    Ok(json!({"link":{"id":id,"member_id":agent,"created_at":now,"expires_at":exp,"status":"active"},"url":format!("{}{}{}",self.origin,PREFIX,secret)}))
 }
 pub(crate) fn list(&self,e:&Engine,room:&str,actor:&str)->AResult<Value>{
    self.owner(e,room,actor)?;let now=e.now().timestamp();let binding=self.binding();
    let mut stmt=e.conn.prepare("SELECT id,agent_id,credential_digest,binding_digest,created_at,expires_at,revoked_at FROM mcp_link_capabilities WHERE room_id=? ORDER BY created_at DESC,id LIMIT 256").map_err(db_failure)?;
    let rows=stmt.query_map([room],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Vec<u8>>(2)?,r.get::<_,Vec<u8>>(3)?,r.get::<_,i64>(4)?,r.get::<_,i64>(5)?,r.get::<_,Option<i64>>(6)?))).map_err(db_failure)?;
    let mut links=Vec::new();
    for row in rows{
       let(id,agent,cred,bound,created,expires,revoked)=row.map_err(db_failure)?;
       let status=if revoked.is_some(){"revoked"}else if expires<=now{"expired"}else if !equal(&bound,&binding){"configuration_changed"}else{
           match self.dedicated(e,&agent){Ok(m)if m.api_key.as_deref().is_some_and(|key|equal(&cred,&digest(key)))=>"active",_=>"credential_replaced"}
       };
       links.push(json!({"id":id,"member_id":agent,"created_at":created,"expires_at":expires,"revoked_at":revoked,"status":status}));
    }
    Ok(json!({"links":links}))
 }
 pub(crate) fn revoke(&self,e:&Engine,room:&str,actor:&str,id:&str)->AResult<Value>{
    self.owner(e,room,actor)?;if !valid_nonce(id,"oml_"){return Err(unavailable());}
    let n=e.conn.execute("UPDATE mcp_link_capabilities SET revoked_at=coalesce(revoked_at,?) WHERE room_id=? AND id=?",params![e.now().timestamp(),room,id]).map_err(db_failure)?;
    if n!=1{return Err(unavailable());}Ok(json!({"revoked":true}))
 }
 /// Exact raw request target only; the secret never reaches generic REST or
 /// stock bearer authentication. Call after validating expected Host and hop.
 pub(crate) fn resolve(&self,e:&Engine,raw_path:&str)->AResult<Option<(Room,Member)>>{
    let Some(secret)=raw_path.strip_prefix(PREFIX) else{return Ok(None)};
    if !valid_nonce(secret,"omc_"){return Ok(None);}
    let row:Option<(String,Vec<u8>,Vec<u8>)>=e.conn.query_row("SELECT agent_id,credential_digest,binding_digest FROM mcp_link_capabilities WHERE room_id=? AND digest=? AND revoked_at IS NULL AND expires_at>?",params![self.room_id,digest(secret),e.now().timestamp()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(db_failure)?;
    let Some((agent,cred,bound))=row else{return Ok(None)};
    if !equal(&bound,&self.binding()){return Ok(None);}
    let Ok(member)=self.dedicated(e,&agent) else{return Ok(None)};
    if !member.api_key.as_deref().is_some_and(|key|equal(&cred,&digest(key))){return Ok(None);}
    Ok(e.get_room_by_id(&self.room_id)?.map(|room|(room,member)))
 }
}

#[cfg(test)]
mod tests{
 use super::*;
 fn setup()->(Engine,Room,Member,Member,McpLinkConfig){
    let e=Engine::new(":memory:",0).unwrap();
    let (r,owner)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
    let agent=e.add_member(&r.id,"Fixture agent","agent","","","",None).unwrap();
    e.conn.execute_batch(SCHEMA).unwrap();
    let cfg=McpLinkConfig{origin:"https://openmoot.example.test".into(),room_id:r.id.clone(),authority:"openmoot.example.test".into()};
    (e,r,owner,agent,cfg)
 }
 fn raw_path<'a>(cfg:&McpLinkConfig,out:&'a Value)->&'a str{out["url"].as_str().unwrap().strip_prefix(&cfg.origin).unwrap()}
 #[test]
 fn mcp_links_owner_scoped_hash_only_and_rotation_revocation(){
    let(e,r,owner,agent,cfg)=setup();
    let(foreign,foreign_owner)=e.create_room(None,"Foreign","UTC","Other").unwrap();
    let newcomer=e.add_member(&foreign.id,"Other agent","agent","","","",None).unwrap();
    assert_eq!(cfg.issue(&e,&r.id,&agent.id,&json!({"member_id":agent.id})).unwrap_err().status,404);
    assert_eq!(cfg.issue(&e,&foreign.id,&foreign_owner.id,&json!({"member_id":newcomer.id})).unwrap_err().status,404);
    assert_eq!(cfg.issue(&e,&r.id,&owner.id,&json!({"member_id":newcomer.id})).unwrap_err().status,404);
    assert_eq!(cfg.issue(&e,&r.id,&owner.id,&json!({"member_id":owner.id})).unwrap_err().status,404);
    for invalid in [json!(0),json!(31),json!("7"),json!(null),json!(1.5)]{assert_eq!(cfg.issue(&e,&r.id,&owner.id,&json!({"member_id":agent.id,"ttl_days":invalid})).unwrap_err().status,400);}
    let one=cfg.issue(&e,&r.id,&owner.id,&json!({"member_id":agent.id})).unwrap();
    let two=cfg.issue(&e,&r.id,&owner.id,&json!({"member_id":agent.id,"ttl_days":30})).unwrap();
    let id=one["link"]["id"].as_str().unwrap();let p=raw_path(&cfg,&one);let p2=raw_path(&cfg,&two);
    assert_ne!(p,p2);assert_eq!(one["link"]["expires_at"].as_i64().unwrap()-one["link"]["created_at"].as_i64().unwrap(),7*DAY);
    assert_eq!(cfg.issue(&e,&r.id,&owner.id,&json!({"member_id":agent.id})).unwrap_err().status,409);
    let secret=p.strip_prefix(PREFIX).unwrap();
    let hashed:Vec<u8>=e.conn.query_row("SELECT digest FROM mcp_link_capabilities WHERE id=?",[id],|row|row.get(0)).unwrap();
    assert_eq!(hashed,digest(secret));assert_ne!(hashed,secret.as_bytes());
    assert!(e.resolve_token(secret).unwrap().is_none());
    assert!(e.resolve_token(p).unwrap().is_none());
    assert!(e.resolve_token(one["url"].as_str().unwrap()).unwrap().is_none());
    let resolved=cfg.resolve(&e,p).unwrap().unwrap();assert_eq!(resolved.0.id,r.id);assert_eq!(resolved.1.id,agent.id);
    for bad_path in [format!("{p}?x=1"),format!("{p}/"),format!("{p}#x"),p.replace("omc_","%6fmc_"),format!("{PREFIX}{}",agent.api_key.as_deref().unwrap()),format!("/other{p}")]{
        assert!(cfg.resolve(&e,&bad_path).unwrap().is_none());
    }
    let list=cfg.list(&e,&r.id,&owner.id).unwrap();
    let list_text=list.to_string();assert!(!list_text.contains(secret)&&!list_text.contains(p)&&!list_text.contains(agent.api_key.as_deref().unwrap()));
    assert_eq!(list["links"].as_array().unwrap().len(),2);
    assert_eq!(cfg.list(&e,&r.id,&agent.id).unwrap_err().status,404);
    assert_eq!(cfg.revoke(&e,&foreign.id,&foreign_owner.id,id).unwrap_err().status,404);
    let changed=McpLinkConfig{origin:"https://other.example.test".into(),room_id:r.id.clone(),authority:"other.example.test".into()};
    assert!(changed.resolve(&e,p).unwrap().is_none());
    cfg.revoke(&e,&r.id,&owner.id,id).unwrap();assert!(cfg.resolve(&e,p).unwrap().is_none());assert!(cfg.resolve(&e,p2).unwrap().is_some());
    e.replace_agent_key(&r.id,&owner.id,&agent.id).unwrap();assert!(cfg.resolve(&e,p2).unwrap().is_none());
    let three=cfg.issue(&e,&r.id,&owner.id,&json!({"member_id":agent.id})).unwrap();
    assert!(cfg.resolve(&e,raw_path(&cfg,&three)).unwrap().is_some());
    e.remove_member(&r.id,&owner.id,&agent.id).unwrap();assert!(cfg.resolve(&e,raw_path(&cfg,&three)).unwrap().is_none());
    assert!(cfg.list(&e,&r.id,&owner.id).unwrap()["links"].as_array().unwrap().is_empty());
 }
 #[test]
 fn mcp_link_expiry_and_config_parser_rejects_ambiguous_origins(){
    let(e,r,owner,agent,cfg)=setup();
    let out=cfg.issue(&e,&r.id,&owner.id,&json!({"member_id":agent.id,"ttl_days":1})).unwrap();
    e.conn.execute("UPDATE mcp_link_capabilities SET expires_at=? WHERE id=?",params![e.now().timestamp(),out["link"]["id"].as_str().unwrap()]).unwrap();
    assert!(cfg.resolve(&e,raw_path(&cfg,&out)).unwrap().is_none());
    assert_eq!(cfg.list(&e,&r.id,&owner.id).unwrap()["links"][0]["status"],"expired");
    for o in ["http://openmoot.example","https://user@openmoot.example","https://openmoot.example/","https://openmoot.example?x=1","https://OPENMOOT.example","https://openmoot.example.","https://openmoot.example:443","https://openmoot.example:0444","https://openmoot.example:0","https://openmoot.example:bad","https://127.0.0.1","https://0x7f.0x1","https://localhost","https://openmoot.example#x","https://openmoot..example"]{assert!(authority(o).is_none(),"{o}");}
    assert_eq!(authority("https://openmoot.example.test"),Some("openmoot.example.test"));
    assert_eq!(authority("https://openmoot.example.test:8443"),Some("openmoot.example.test:8443"));
    let folder=std::env::temp_dir().join(nonce("mcp-link-test-").unwrap());std::fs::create_dir(&folder).unwrap();
    struct Cleanup(std::path::PathBuf);impl Drop for Cleanup{fn drop(&mut self){let _=std::fs::remove_dir_all(&self.0);}}
    let _cleanup=Cleanup(folder.clone());let config=folder.join("config.json");
    let mut op=std::fs::OpenOptions::new();op.write(true).create_new(true);
    #[cfg(unix)]{use std::os::unix::fs::OpenOptionsExt;op.mode(0o600);}
    use std::io::Write;
    let mut f=op.open(&config).unwrap();
    let input=json!({"origin":cfg.origin,"room_id":r.id,"accept_path_secret_logging_risk":true});
    f.write_all(input.to_string().as_bytes()).unwrap();drop(f);
    assert!(McpLinkConfig::load(&config,&e,&r.code).is_ok());
    assert!(McpLinkConfig::load(&config,&e,"wrong-room").is_err());
    std::fs::write(&config,json!({"origin":cfg.origin,"room_id":r.id,"accept_path_secret_logging_risk":false}).to_string()).unwrap();
    assert!(McpLinkConfig::load(&config,&e,&r.code).is_err());
    std::fs::write(&config,json!({"origin":cfg.origin,"room_id":r.id,"accept_path_secret_logging_risk":true,"secret":"unexpected"}).to_string()).unwrap();
    assert!(McpLinkConfig::load(&config,&e,&r.code).is_err());
    #[cfg(unix)]{
        use std::os::unix::fs::{symlink,PermissionsExt};
        std::fs::write(&config,input.to_string()).unwrap();std::fs::set_permissions(&config,std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(McpLinkConfig::load(&config,&e,&r.code).is_err());
        std::fs::set_permissions(&config,std::fs::Permissions::from_mode(0o600)).unwrap();
        let link=folder.join("symlink");symlink(&config,&link).unwrap();assert!(McpLinkConfig::load(&link,&e,&r.code).is_err());
    }
 }
}
