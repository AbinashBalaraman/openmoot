//! Single-operator local installation. Never serve a setup credential or expose
//! the native owner key through logs. A nonempty DB is an authoritative denial
//! of further setup, even if an interrupted response left a code file behind.
use crate::{Engine, Room, Reply, err_reply, json_reply};
use rand::{rngs::OsRng,RngCore};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{fs::{self,File,OpenOptions},io::{Read,Write},path::{Path,PathBuf},sync::{Mutex,atomic::{AtomicBool,Ordering}},time::{Duration,Instant,SystemTime}};
use subtle::ConstantTimeEq;
use tiny_http::Request;

const CODE:&str="setup-code";
const ROOM:&str="room-code";
const PENDING_ROOM:&str="pending-room-code";
const ATTEMPTED:&str="provision-attempted";
const RECEIPT:&str="owner-access.json";
const TTL:Duration=Duration::from_secs(24*60*60);
const ERR:&str="Self-host data must be an owned private directory with regular private files. Check its permissions and do not replace existing data.";
const RECOVER:&str="Self-host installation identity cannot be verified. No new room was created. Restore the matching persistent directory and database.";
const SETUP:&str="/api/v1/self-host/setup";

pub(crate) struct SelfHost {
    pub(crate) dir: PathBuf,
    pub(crate) expected: Option<String>,
    pending_room: Option<String>,
    attempted: AtomicBool,
    code: Option<(String,SystemTime)>,
    failures: Mutex<(Instant,u8)>,
    _lock: File,
}
fn nonce()->Result<String,String>{
    let mut b=[0u8;32];OsRng.try_fill_bytes(&mut b).map_err(|_|"Setup code generation failed.".to_string())?;
    Ok(b.iter().map(|n|format!("{n:02x}")).collect())
}
#[cfg(unix)]
fn private_file(path:&Path,write:bool,create:bool)->Result<Option<File>,String>{
    use std::os::unix::fs::{MetadataExt,OpenOptionsExt,PermissionsExt};
    let mut o=OpenOptions::new();o.read(true).write(write).create_new(create).mode(0o600).custom_flags(libc::O_NOFOLLOW|libc::O_NONBLOCK);
    let f=match o.open(path){Ok(f)=>f,Err(e) if e.kind()==std::io::ErrorKind::NotFound&&!create=>return Ok(None),Err(_)=>return Err(ERR.into())};
    let m=f.metadata().map_err(|_|ERR.to_string())?;
    if !m.is_file()||m.nlink()!=1||m.uid()!=unsafe{libc::geteuid()}||m.permissions().mode()&0o077!=0{return Err(ERR.into());}
    Ok(Some(f))
}
#[cfg(not(unix))]
fn private_file(_: &Path,_:bool,_:bool)->Result<Option<File>,String>{Err("The one-command self-host installer supports Unix containers and Linux/macOS.".into())}
fn read(dir:&Path,name:&str,max:u64)->Result<Option<(String,SystemTime)>,String>{
    let Some(f)=private_file(&dir.join(name),false,false)? else{return Ok(None)};
    let time=f.metadata().and_then(|m|m.modified()).map_err(|_|ERR.to_string())?;
    let mut s=String::new();f.take(max+1).read_to_string(&mut s).map_err(|_|ERR.to_string())?;
    if s.len()as u64>max{return Err(ERR.into());}Ok(Some((s,time)))
}
fn atomic_write(dir:&Path,name:&str,body:&[u8])->Result<(),String>{
    let temp=dir.join(format!(".setup-{}",nonce()?));
    let mut f=private_file(&temp,true,true)?.ok_or_else(||ERR.to_string())?;
    let write=(||->std::io::Result<()>{
        f.write_all(body)?;f.sync_all()?;drop(f);fs::rename(&temp,dir.join(name))?;File::open(dir)?.sync_all()
    })();
    if write.is_err(){let _=fs::remove_file(temp);return Err(ERR.into());}Ok(())
}
fn valid_room(code:&str)->bool{code.len()==13&&code.starts_with('r')&&code[1..].bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase())}
fn fresh(time:SystemTime)->bool{SystemTime::now().duration_since(time).is_ok_and(|age|age<TTL)}
fn valid_code(s:&str)->bool{s.len()==64&&s.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase())}
fn receipt_room(s:&str)->Result<String,String>{
    let r:Value=serde_json::from_str(s).map_err(|_|RECOVER.to_string())?;
    r["room_code"].as_str().filter(|x|valid_room(x)).map(str::to_owned).ok_or_else(||RECOVER.to_string())
}
impl SelfHost {
    #[cfg(unix)]
    pub(crate) fn prepare(dir:&Path,explicit_db:Option<&str>,explicit_room:Option<&str>)->Result<Self,String>{
        use std::os::unix::fs::{DirBuilderExt,MetadataExt,PermissionsExt};
        use std::os::fd::AsRawFd;
        if !dir.is_absolute()||dir.parent().is_none(){return Err(ERR.into());}
        let parent=dir.parent().unwrap();if fs::canonicalize(parent).ok().as_deref()!=Some(parent){return Err(ERR.into());}
        unsafe{libc::umask(0o077);}
        match fs::DirBuilder::new().mode(0o700).create(dir){Ok(())=>(),Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>(),Err(_)=>return Err(ERR.into())}
        let m=fs::symlink_metadata(dir).map_err(|_|ERR.to_string())?;
        if !m.is_dir()||m.uid()!=unsafe{libc::geteuid()}||m.permissions().mode()&0o077!=0||fs::canonicalize(dir).ok().as_deref()!=Some(dir){return Err(ERR.into());}
        let lock_path=dir.join("instance.lock");
        let lock=match private_file(&lock_path,true,false)?{Some(f)=>f,None=>private_file(&lock_path,true,true)?.ok_or_else(||ERR.to_string())?};
        if unsafe{libc::flock(lock.as_raw_fd(),libc::LOCK_EX|libc::LOCK_NB)}!=0{return Err("This self-host directory already has a running server. Stop it first.".into());}
        let db=dir.join("openmoot.db");
        if explicit_db.is_some_and(|s|Path::new(s)!=db){return Err("Use the database inside the exact self-host data directory.".into());}
        let marker=read(dir,ROOM,128)?.map(|(s,_)|s.trim().to_owned());
        if marker.as_deref().is_some_and(|v|!valid_room(v)){return Err(RECOVER.into());}
        let receipt=read(dir,RECEIPT,4096)?.map(|(s,_)|receipt_room(&s)).transpose()?;
        if marker.is_some()&&receipt.is_some()&&marker!=receipt{return Err(RECOVER.into());}
        let expected=marker.or(receipt);
        if explicit_room.is_some_and(|s|expected.as_deref()!=Some(s)){return Err(RECOVER.into());}
        let mut pending_room=read(dir,PENDING_ROOM,128)?.map(|(s,_)|s.trim().to_owned());
        if pending_room.as_ref().is_some_and(|p|!valid_room(p)||expected.as_ref().is_some_and(|e|e!=p)){return Err(RECOVER.into());}
        let attempted=read(dir,ATTEMPTED,128)?.map(|(s,_)|s.trim().to_owned());
        if attempted.as_ref().is_some_and(|a|pending_room.as_ref().or(expected.as_ref())!=Some(a)){return Err(RECOVER.into());}
        let prior=read(dir,CODE,128)?;
        if prior.as_ref().is_some_and(|(s,_)|!valid_code(s.trim())){return Err(ERR.into());}
        let has_db=private_file(&db,true,false)?.is_some();
        if (expected.is_some()||pending_room.is_some())&&!has_db{return Err(RECOVER.into());}
        if has_db&&expected.is_none()&&(prior.is_none()||pending_room.is_none()){return Err(RECOVER.into());}
        if expected.is_none()&&pending_room.is_none(){
            if prior.is_some(){return Err(RECOVER.into());}
            let intended=format!("r{}", &nonce()?[..12]);
            atomic_write(dir,PENDING_ROOM,format!("{intended}\n").as_bytes())?;
            pending_room=Some(intended);
        }
        // Validate existing WAL companions before SQLite opens the database.
        for n in ["openmoot.db-wal","openmoot.db-shm","openmoot.db-journal"]{let _=private_file(&dir.join(n),true,false)?;}
        // An interrupted pending install may have a genuinely empty schema or
        // its exact first committed room. Inspect read-only before SQLite's
        // additive initialization; never adopt somebody else's substituted DB.
        if has_db&&expected.is_none(){
            use rusqlite::{Connection,OpenFlags};
            let conn=Connection::open_with_flags(&db,OpenFlags::SQLITE_OPEN_READ_ONLY|OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|_|RECOVER.to_string())?;
            let mut query=conn.prepare("SELECT code, EXISTS(SELECT 1 FROM members m WHERE m.room_id=rooms.id AND m.kind='owner') FROM rooms LIMIT 2").map_err(|_|RECOVER.to_string())?;
            let rows=query.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,bool>(1)?))).map_err(|_|RECOVER.to_string())?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_|RECOVER.to_string())?;
            match rows.as_slice(){[] if attempted.is_none()=>(),[(code,true)] if pending_room.as_ref()==Some(code)=>(),_=>return Err(RECOVER.into())}
        }
        // Persist an installation-owned pre-provision code before DB initialization.
        if expected.is_none()&&attempted.is_none()&&(prior.is_none()||prior.as_ref().is_some_and(|(_,t)|!fresh(*t))){
            let value=nonce()?;atomic_write(dir,CODE,format!("{value}\n").as_bytes())?;
        }
        let code=read(dir,CODE,128)?.map(|(s,t)|(s.trim().to_owned(),t));
        Ok(Self{dir:dir.to_owned(),expected,pending_room,attempted:AtomicBool::new(attempted.is_some()),code,failures:Mutex::new((Instant::now(),0)),_lock:lock})
    }
    #[cfg(not(unix))]
    pub(crate) fn prepare(_: &Path,_:Option<&str>,_:Option<&str>)->Result<Self,String>{Err("Self-host installer supports Unix containers and Linux/macOS.".into())}
    pub(crate) fn finish_start(&mut self,e:&Engine)->Result<(),String>{
        let rooms=e.get_rooms().map_err(|_|RECOVER.to_string())?;
        match rooms.as_slice(){
            [] if self.expected.is_none()&&self.pending_room.is_some()&&self.code.is_some()&&!self.attempted.load(Ordering::Acquire)=>Ok(()),
            [room] if self.expected.as_ref().or(self.pending_room.as_ref()).is_some_and(|x|x==&room.code)=>{
                if self.expected.is_none()&&self.code.is_none(){return Err(RECOVER.into());}
                // Complete an operator-only receipt after an interrupted provision;
                // never issue a second code or reopen setup for a nonempty DB.
                if self.code.is_some()||self.pending_room.is_some()||self.attempted.load(Ordering::Acquire){self.complete(room)?;}
                self.expected=Some(room.code.clone());self.code=None;self.pending_room=None;Ok(())
            },
            _=>Err(RECOVER.into()),
        }
    }
    fn complete(&self,room:&Room)->Result<(),String>{
        if self.expected.as_ref().or(self.pending_room.as_ref()).is_none_or(|x|x!=&room.code){return Err(RECOVER.into());}
        let existing=read(&self.dir,ROOM,128)?.map(|(s,_)|s.trim().to_owned());
        if existing.as_ref().is_some_and(|s|s!=&room.code){return Err(RECOVER.into());}
        if existing.is_none(){atomic_write(&self.dir,ROOM,format!("{}\n",room.code).as_bytes())?;}
        let receipt=read(&self.dir,RECEIPT,4096)?;
        if let Some((s,_))=receipt{
            if receipt_room(&s)?!=room.code{return Err(RECOVER.into());}
        }else{
            atomic_write(&self.dir,RECEIPT,serde_json::to_string_pretty(&json!({"room_id":room.id,"room_code":room.code,"api_key":room.key})).map_err(|_|ERR.to_string())?.as_bytes())?;
        }
        for name in [CODE,PENDING_ROOM,ATTEMPTED]{
            if read(&self.dir,name,128)?.is_some(){fs::remove_file(self.dir.join(name)).map_err(|_|ERR.to_string())?;}
        }
        File::open(&self.dir).and_then(|d|d.sync_all()).map_err(|_|ERR.to_string())?;
        Ok(())
    }
    pub(crate) fn pending(&self,e:&Engine)->bool{self.code.is_some()&&!self.attempted.load(Ordering::Acquire)&&e.get_rooms().is_ok_and(|r|r.is_empty())}
    pub(crate) fn dispatch(&self,engine:&Mutex<Engine>,req:&mut Request,method:&str)->Reply{
        let headers=[("Cache-Control".into(),"no-store".into()),("Referrer-Policy".into(),"no-referrer".into())];
        let error=|s,m|err_reply(s,m,&headers);
        if !engine.lock().is_ok_and(|e|self.pending(&e)){return error(404,"Setup is not available.");}
        if method!="POST"||req.url()!=SETUP{return error(405,"Use the local setup form.");}
        if !local_origin(req){return error(403,"Open the setup page through localhost on this machine.");}
        let mut raw=Vec::new();if req.as_reader().take(4097).read_to_end(&mut raw).is_err()||raw.len()>4096{return error(400,"Invalid setup form.");}
        #[derive(Deserialize)]#[serde(deny_unknown_fields)]
        struct Form{code:String,name:String,owner:String,timezone:String}
        let Ok(form)=serde_json::from_slice::<Form>(&raw)else{return error(400,"Invalid setup form.");};
        let Some((code,time))=&self.code else{return error(404,"Setup is not available.");};
        if !fresh(*time){return error(410,"Setup code expired. Restart this installation for a fresh code.");}
        let mut failures=match self.failures.lock(){Ok(f)=>f,Err(_)=>return error(503,"Setup is unavailable.")};
        if failures.0.elapsed()>=Duration::from_secs(60){*failures=(Instant::now(),0);}
        if failures.1>=10{return error(429,"Too many setup attempts. Wait a minute.");}
        if !valid_code(&form.code)||!bool::from(form.code.as_bytes().ct_eq(code.as_bytes())){
            failures.1+=1;return error(403,"Setup code was not accepted.");
        }
        if form.name.trim().is_empty()||form.name.chars().count()>80||form.owner.trim().is_empty()||form.owner.chars().count()>40||form.timezone.len()>80||crate::schedule::parse_tz(form.timezone.trim()).is_err(){return error(400,"Enter a workspace name, your name and valid time zone.");}
        let e=match engine.lock(){Ok(e)=>e,Err(_)=>return error(503,"Setup is unavailable.")};
        if !self.pending(&e){return error(404,"Setup is not available.");}
        let Some(intended)=self.pending_room.as_deref()else{return error(404,"Setup is not available.");};
        // Durably latch a valid attempt before opening the room transaction.
        // If a primary DB copy lost the committed WAL, an empty schema alone
        // is not permission to create another owner or reset the installation.
        self.attempted.store(true,Ordering::Release);
        if atomic_write(&self.dir,ATTEMPTED,format!("{intended}\n").as_bytes()).is_err(){return error(503,"Could not safely prepare the workspace. Stop and review the private data directory.");}
        let (room,_)=match e.create_room(Some(intended),&form.name,&form.timezone,&form.owner){Ok(r)=>r,Err(_)=>return error(503,"Workspace setup did not finish. Stop the server and verify the persistent data; do not start a new room here.")};
        // DB commit makes this one-time code unusable immediately. Should writing
        // the private recovery receipt fail, restart to finish that local receipt.
        if self.complete(&room).is_err(){return error(503,"Workspace created. Restart the server to recover local owner access; do not create another installation.");}
        json_reply(201,&json!({"room_id":room.id,"room_code":room.code,"api_key":room.key}),&headers)
    }
}
fn local_origin(req:&Request)->bool{
    let values=|n:&str|req.headers().iter().filter(|h|h.field.as_str().as_str().eq_ignore_ascii_case(n)).map(|h|h.value.as_str()).collect::<Vec<_>>();
    let hosts=values("host");let origins=values("origin");let ct=values("content-type");
    if hosts.len()!=1||origins.len()!=1||ct.len()!=1||!ct[0].split(';').next().is_some_and(|x|x.trim().eq_ignore_ascii_case("application/json")){return false;}
    let host=hosts[0];
    let local=["localhost","127.0.0.1","[::1]"].iter().any(|h|{
        host==*h||host.strip_prefix(*h).and_then(|s|s.strip_prefix(':')).is_some_and(|p|p.parse::<u16>().is_ok_and(|n|n>0&&n.to_string()==p))
    });
    local&&origins[0]==format!("http://{host}")
}
