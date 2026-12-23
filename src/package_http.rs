// A private, default-off package transfer. Never hold an engine/database lock across network I/O.
use crate::{bad, err_reply, forbidden, header, json_reply, map_err, ok_json, AppError, Ctx, Engine,
    Reply, Request};
use crate::room_packages::{self, Uploads};
use serde_json::{json, Value};
use std::io::Read;
use std::sync::{atomic::{AtomicUsize, Ordering}, Arc};

const CHUNK_BYTES: usize = room_packages::CHUNK_BYTES;
const MAX_CHUNK_READERS: usize = 2;
const MAX_JSON: usize = 1024;

#[derive(Default)]
pub struct PackageHttp {
    pub uploads: Uploads,
    ingress: AtomicUsize,
    egress: AtomicUsize,
}

pub(crate) struct Ingress<'a>(&'a AtomicUsize);
impl Drop for Ingress<'_> {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
}

impl PackageHttp {
    fn reserve_egress(&self) -> Result<Ingress<'_>, AppError> {
        self.egress.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|
            (n<2).then_some(n+1))
            .map_err(|_|AppError::new(409,"Package downloads are busy. Try again shortly."))?;
        Ok(Ingress(&self.egress))
    }

    fn reserve_ingress(&self) -> Result<Ingress<'_>, AppError> {
        self.ingress.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n|
            (n < MAX_CHUNK_READERS).then_some(n + 1))
            .map_err(|_| AppError::new(409,"Package uploads are busy. Try again after the current chunk finishes."))?;
        Ok(Ingress(&self.ingress))
    }
}

#[derive(Clone, Copy)]
enum Route<'a> {
    List, Begin, Append(&'a str), Commit(&'a str), Confirm(&'a str), FindAttempt(&'a str), Cancel(&'a str), Read(i64), Delete(i64),
}
impl Route<'_> {
    fn requires_writer(&self) -> bool { !matches!(self, Self::List | Self::Read(_)) }
    fn offset(&self) -> bool { matches!(self, Self::Append(_) | Self::Read(_)) }
}

fn identifier(value: &str) -> Result<i64, AppError> {
    let id = value.parse::<i64>().ok().filter(|n| *n > 0 && n.to_string() == value);
    id.ok_or_else(||bad("Supply a positive package ID."))
}

fn auth(engine: &Engine, token: &str, code: &str, write: bool) -> Result<(String,String), AppError> {
    let (room,member) = engine.resolve_token(token)?.filter(|(room,_)|room.code == code)
        .ok_or_else(||AppError::new(401,"Send a valid member key for this private room."))?;
    if write && !matches!(member.kind.as_str(),"owner"|"agent") {
        return Err(forbidden("Only the room owner or an Agent can upload or remove packages."));
    }
    Ok((room.id,member.id))
}

fn json_object(req: &mut Request, begin: bool) -> Result<Value, AppError> {
    let raw_type = header(req,"content-type");
    let json_type = raw_type.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json");
    if begin && !json_type {
        return Err(AppError::new(415,"Send package details as application/json."));
    }
    let mut raw = Vec::new();
    req.as_reader().take((MAX_JSON+1) as u64).read_to_end(&mut raw)
        .map_err(|_|bad("Could not read package details."))?;
    if raw.len()>MAX_JSON {return Err(AppError::new(413,"Package details are too large."))}
    if !begin && raw.iter().all(u8::is_ascii_whitespace) {return Ok(json!({}))}
    if !json_type {return Err(AppError::new(415,"Send package details as application/json."))}
    serde_json::from_slice::<Value>(&raw).ok().filter(Value::is_object)
        .ok_or_else(||bad("Send a JSON object."))
}

fn multipart<'a>(c: &'a PackageHttp, req:&mut Request) -> Result<(Ingress<'a>,Vec<u8>),AppError> {
    if !header(req,"content-type").eq_ignore_ascii_case("application/octet-stream") {
        return Err(AppError::new(415,"Send an opaque package chunk as application/octet-stream."));
    }
    let n = req.body_length().ok_or_else(||AppError::new(411,"Send the exact chunk length."))?;
    if n==0 {return Err(bad("A package chunk cannot be empty."))}
    if n>CHUNK_BYTES {return Err(AppError::new(413,"A package chunk is limited to 512 KiB."))}
    let hold = c.reserve_ingress()?;
    let mut raw=Vec::with_capacity(n);
    req.as_reader().take((n + 1) as u64).read_to_end(&mut raw)
        .map_err(|_|bad("Could not read the complete package chunk."))?;
    if raw.len()!=n {return Err(bad("The package chunk was incomplete."))}
    Ok((hold,raw))
}

pub fn handle<'a>(ctx:&'a Ctx, req:&mut Request, method:&str, path:&str, query:&[(String,String)]) -> (Reply,Option<Ingress<'a>>) {
    let Some(c)=ctx.room_packages.as_ref() else {return (err_reply(404,"Room packages are unavailable.",&[]),None)};
    let action=(||->Result<(Reply,Option<Ingress<'a>>),AppError> {
        let segments:Vec<_>=path.split('/').collect();
        let route = match (method,segments.as_slice()) {
            ("GET",["","api","v1","packages"])=>Route::List,
            ("POST",["","api","v1","packages","uploads"])=>Route::Begin,
            ("PUT",["","api","v1","packages","uploads",id,"chunk"])=>Route::Append(id),
            ("POST",["","api","v1","packages","uploads",id,"commit"])=>Route::Commit(id),
            ("GET",["","api","v1","packages","uploads","by-attempt",attempt])=>Route::FindAttempt(attempt),
            ("GET",["","api","v1","packages","uploads",id,"confirmation"])=>Route::Confirm(id),
            ("DELETE",["","api","v1","packages","uploads",id])=>Route::Cancel(id),
            ("GET",["","api","v1","packages",id,"download"])=>Route::Read(identifier(id)?),
            ("DELETE",["","api","v1","packages",id])=>Route::Delete(identifier(id)?),
            _=>return Err(AppError::new(404,"Room package operation unavailable.")),
        };
        let one = |name:&str| {
            let mut values = query.iter().filter(|(key,_)| key == name).map(|(_,value)| value.as_str());
            let value=values.next();
            value.filter(|v| !v.is_empty() && values.next().is_none())
        };
        let code=one("room").filter(|v|v.len()<=128).ok_or_else(||bad("Supply the private room code once."))?;
        if query.len()!=if route.offset(){2}else{1} {return Err(bad("Unexpected package query fields."))}
        let offset=if route.offset() {
            one("offset").and_then(|v|v.parse::<i64>().ok().filter(|n|*n>=0 && n.to_string()==v))
                .ok_or_else(||bad("Supply one nonnegative package offset."))?
        } else {0};
        let authorization=header(req,"authorization");
        let mut words=authorization.split_ascii_whitespace();
        let tok=match (words.next(),words.next(),words.next()) {
            (Some(scheme),Some(token),None) if scheme.eq_ignore_ascii_case("bearer")=>token,
            _=>return Err(AppError::new(401,"Send a private room bearer key.")),
        };
        let lock = || ctx.engine.lock().map_err(|_|AppError::new(503,"Room packages are temporarily unavailable."));
        // Validate role, room and bearer before bounded network body reading.
        let original = { let e=lock()?; auth(&e,tok,code,route.requires_writer())? };
        let json_body = match route {
            Route::Begin => Some(json_object(req,true)?), Route::Commit(_) => Some(json_object(req,false)?), _=>None,
        };
        let upload=if matches!(route,Route::Append(_)) {Some(multipart(c,req)?)} else {None};
        // Rotation/removal can happen between the initial check and last byte.
        let e=lock()?;
        let (room,member)=auth(&e,tok,code,route.requires_writer())?;
        if (room.as_str(),member.as_str())!=(original.0.as_str(),original.1.as_str()) {
            return Err(AppError::new(401,"The package key no longer belongs to this room member."));
        }
        match route {
            Route::List=>Ok((ok_json(room_packages::list(&e,&room,&member)?,&[]),None)),
            Route::Begin=>{
                let b=json_body.as_ref().ok_or_else(||bad("Missing package details."))?;
                let name=b.get("name").and_then(Value::as_str).ok_or_else(||bad("Supply a plain package name."))?;
                let size=b.get("size").and_then(Value::as_i64).ok_or_else(||bad("Supply exact package size in bytes."))?;
                let attempt=b.get("attempt").map(|v|v.as_str()
                    .ok_or_else(||bad("The upload attempt must be 32 lowercase hexadecimal characters."))).transpose()?;
                if b.as_object().map(|o|o.len())!=Some(2+usize::from(attempt.is_some())) {
                    return Err(bad("Send only package name, size, and an optional upload attempt."));
                }
                Ok((json_reply(201,&c.uploads.begin_with_attempt(&e,&room,&member,name,size,attempt)?,&[]),None))
            }
            Route::Append(id)=>{
                let (_,chunk)=upload.as_ref().ok_or_else(||bad("Missing package chunk."))?;
                Ok((ok_json(c.uploads.append(&e,&room,&member,id,offset,chunk)?,&[]),None))
            }
            Route::Commit(id)=>{
                if json_body.as_ref().and_then(Value::as_object).map(|o|o.len())!=Some(0) {
                    return Err(bad("Package commit does not use a body."));
                }
                Ok((json_reply(201,&c.uploads.commit(&e,&room,&member,id)?,&[]),None))
            }
            Route::Confirm(id)=>Ok((ok_json(c.uploads.confirmation(&e,&room,&member,id)?,&[("Cache-Control".into(),"no-store".into())]),None)),
            Route::FindAttempt(attempt)=>Ok((ok_json(c.uploads.empty_reservation_by_attempt(&e,&room,&member,attempt)?,
                &[("Cache-Control".into(),"no-store".into())]),None)),
            Route::Cancel(id)=>Ok((ok_json(c.uploads.cancel(&e,&room,&member,id)?,&[]),None)),
            Route::Delete(id)=>Ok((ok_json(room_packages::delete(&e,&room,&member,id)?,&[]),None)),
            Route::Read(id)=>{
                let output_permit=c.reserve_egress()?;
                let p=room_packages::read(&e,&room,&member,id,offset)?;
                let mut headers = vec![
                    ("Content-Disposition".into(),format!("attachment; filename=\"openmoot-package-{}.bin\"",p.package.id)),
                    ("X-OpenMoot-Package-Id".into(),p.package.id.to_string()),
                    ("X-OpenMoot-Package-Offset".into(),p.offset.to_string()),
                    ("X-OpenMoot-Package-Size".into(),p.package.size.to_string()),
                ];
                if let Some(next)=p.next_offset {headers.push(("X-OpenMoot-Package-Next-Offset".into(),next.to_string()));}
                Ok((Reply{status:200,content_type:"application/octet-stream",body:p.bytes,headers},Some(output_permit)))
            }
        }
    })();
    match action { Ok(reply)=>reply, Err(error)=>(map_err(error,&[]),None) }
}

pub fn start_cleanup(ctx:&Arc<Ctx>) {
    if ctx.room_packages.is_none() {return}
    let weak=Arc::downgrade(ctx);
    std::thread::spawn(move||loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        let Some(ctx)=weak.upgrade() else {break};
        let Some(layer)=ctx.room_packages.as_ref() else {break};
        let Ok(e)=ctx.engine.try_lock() else {continue};
        let _=layer.uploads.reap(&e);
    });
}
