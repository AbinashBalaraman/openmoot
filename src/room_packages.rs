//! Bounded, optional package transfer core. No HTTP input or output is handled here.
//! A caller holds its ordinary Engine guard only while invoking these methods,
//! not while reading a socket, writing a response, or waiting for a browser.
use crate::engine::{bad, conflict, db_err, forbidden, not_found, AResult, AppError, Engine};
use rusqlite::{blob::ZeroBlob, params, DatabaseName, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const CHUNK_BYTES: usize = 512 * 1024;
pub const MAX_BYTES: usize = 12 * 1024 * 1024;
const ROOM_BYTES: usize = 36 * 1024 * 1024;
const ROOM_ITEMS: usize = 6;
const MAX_IN_FLIGHT: usize = 2;
const LIFE: Duration = Duration::from_secs(10 * 60);
const CONFIRMATION_LIFE: Duration = Duration::from_secs(10 * 60);
const MAX_CONFIRMATIONS: usize = 64;

pub const PACKAGE_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS room_packages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK(length(name) BETWEEN 1 AND 120),
    bytes BLOB NOT NULL,
    size INTEGER NOT NULL CHECK(size BETWEEN 1 AND 12582912 AND typeof(bytes)='blob' AND length(bytes)=size),
    author_id TEXT REFERENCES members(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_room_packages_room_id ON room_packages(room_id,id);
"#;

/// Called only by an explicitly compatible initialization or migration path.
pub fn install_schema(e: &Engine) -> AResult<()> {
    // Compare the canonical local schema, never execute SQL obtained from the room DB.
    let reference=rusqlite::Connection::open_in_memory().map_err(db_err)?;
    reference.execute_batch(PACKAGE_SCHEMA).map_err(db_err)?;
    let sql = "SELECT sql FROM sqlite_schema WHERE name=?1 AND tbl_name='room_packages' AND type=?2";
    let tx=Transaction::new_unchecked(&e.conn,TransactionBehavior::Immediate).map_err(db_err)?;
    tx.execute_batch(PACKAGE_SCHEMA).map_err(db_err)?;
    for (name,kind) in [("room_packages","table"),("idx_room_packages_room_id","index")] {
        let expected:String=reference.query_row(sql,params![name,kind],|r|r.get(0)).map_err(db_err)?;
        let actual:String=tx.query_row(sql,params![name,kind],|r|r.get(0)).map_err(db_err)?;
        if actual!=expected {return Err(conflict("The room package table or index does not match the supported local schema."))}
    }
    tx.commit().map_err(db_err)
}

#[derive(Default)]
pub struct Uploads {
    transfers: Mutex<Transfers>,
}

#[derive(Default)]
struct Transfers {
    uploads: BTreeMap<String, Staged>,
    confirmations: VecDeque<Confirmation>,
}

struct Confirmation {
    upload: String,
    room: String,
    actor: String,
    package_id: i64,
    created: Instant,
}

impl Confirmation {
    fn current(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.created) < CONFIRMATION_LIFE
    }
}

impl Transfers {
    fn prune_confirmations(&mut self, now: Instant) {
        self.confirmations.retain(|item| item.current(now));
    }

    fn record_confirmation(&mut self, receipt: Confirmation) {
        self.prune_confirmations(receipt.created);
        if self.confirmations.len() == MAX_CONFIRMATIONS {
            self.confirmations.pop_front();
        }
        self.confirmations.push_back(receipt);
    }
}

struct Staged {
    attempt: Option<String>,
    room: String,
    actor: String,
    name: String,
    size: usize,
    deadline: Instant,
    expires_at: String,
    bytes: Vec<u8>,
}

impl Staged {
    fn receipt(&self, id: &str) -> Value {
        json!({"upload":{"id":id,"size":self.size,"received":self.bytes.len(),
            "expires_at":self.expires_at,"chunk_max":CHUNK_BYTES}})
    }
}

#[derive(Clone, Debug)]
pub struct Package {
    pub id: i64,
    pub name: String,
    pub size: usize,
    pub author_id: Option<String>,
    pub created_at: String,
}

impl Package {
    fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self { id:r.get(0)?,name:r.get(1)?,size:r.get(2)?,author_id:r.get(3)?,created_at:r.get(4)? })
    }
    pub fn metadata(&self) -> Value {
        json!({"id":self.id,"name":self.name,"size":self.size,"author_id":self.author_id,"created_at":self.created_at})
    }
}

#[derive(Debug)]
pub struct PackagePage {
    pub package: Package,
    pub offset: usize,
    pub next_offset: Option<usize>,
    pub bytes: Vec<u8>,
}

fn unavailable() -> AppError { AppError::new(503,"The package transfer is temporarily unavailable.") }
fn missing() -> AppError { not_found("No package with that ID in this room.") }
fn no_upload() -> AppError { not_found("That package upload is unavailable.") }
fn too_large() -> AppError { AppError::new(413,"A package can contain at most 12 MiB.") }

fn writer(e: &Engine, room: &str, actor: &str) -> AResult<()> {
    let who=e.ensure_member(room,actor)?;
    if !matches!(who.kind.as_str(),"owner"|"agent") {
        return Err(forbidden("Only a room owner or agent can change packages."));
    }
    Ok(())
}

fn reader(e: &Engine, room: &str, actor: &str) -> AResult<()> {
    let who=e.ensure_member(room,actor)?;
    if !matches!(who.kind.as_str(),"owner"|"agent"|"guest") {
        return Err(forbidden("Only an ordinary room member can read packages."));
    }
    Ok(())
}

fn safe_name(name: &str) -> AResult<&str> {
    let trimmed=name.trim();
    if trimmed.is_empty() || trimmed.chars().count()>120 || matches!(trimmed,"."|"..")
        || trimmed.chars().any(|c|c.is_control() || matches!(c,'/'|'\\'))
    {
        return Err(bad("Use a plain package name of 1 to 120 characters with no path separators or controls."));
    }
    Ok(trimmed)
}

fn id_shape(id: &str) -> bool {
    id.len()==32 && id.bytes().all(|b|matches!(b,b'0'..=b'9'|b'a'..=b'f'))
}

fn usage(e: &Engine, room: &str) -> AResult<(usize,usize)> {
    e.conn.query_row("SELECT count(*),coalesce(sum(size),0) FROM room_packages WHERE room_id=?1",
        [room], |r| Ok((r.get(0)?,r.get(1)?))).map_err(db_err)
}

fn room_fits(items: usize, bytes: usize, adding: usize) -> AResult<()> {
    if items>=ROOM_ITEMS || bytes.checked_add(adding).is_none_or(|total|total>ROOM_BYTES) {
        return Err(conflict("The room package quota is full (6 packages or 36 MiB)."));
    }
    Ok(())
}

fn same_upload<'a>(all: &'a mut BTreeMap<String,Staged>,room: &str,actor: &str,id: &str) -> AResult<&'a mut Staged> {
    if !id_shape(id) {return Err(no_upload())}
    all.get_mut(id).filter(|v|v.room==room && v.actor==actor).ok_or_else(no_upload)
}

fn reap_at(e: &Engine, all: &mut BTreeMap<String,Staged>, now: Instant) -> AResult<usize> {
    let mut gone=Vec::new();
    for (id,p) in all.iter() {
        if now>=p.deadline || !e.get_member(&p.actor)?.is_some_and(|m|m.room_id==p.room && matches!(m.kind.as_str(),"owner"|"agent")) {
            gone.push(id.clone());
        }
    }
    let n=gone.len();
    for id in gone {all.remove(&id);}
    Ok(n)
}

impl Uploads {
    /// A server can reap on a quiet tick. A deadline is never extended by activity.
    pub fn reap(&self,e:&Engine) -> AResult<usize> {
        let mut transfers=self.transfers.lock().map_err(|_|unavailable())?;
        let now=Instant::now();
        transfers.prune_confirmations(now);
        reap_at(e,&mut transfers.uploads,now)
    }

    #[cfg(test)]
    fn begin(&self,e:&Engine,room:&str,actor:&str,name:&str,size:i64) -> AResult<Value> {
        self.begin_with_attempt(e,room,actor,name,size,None)
    }

    pub fn begin_with_attempt(&self,e:&Engine,room:&str,actor:&str,name:&str,size:i64,attempt:Option<&str>) -> AResult<Value> {
        writer(e,room,actor)?;
        if attempt.is_some_and(|id|!id_shape(id)) {
            return Err(bad("The upload attempt must be 32 lowercase hexadecimal characters."));
        }
        let name=safe_name(name)?;
        let size=usize::try_from(size).ok().filter(|s|*s>0)
            .ok_or_else(||bad("Declare the exact non-empty package size in bytes."))?;
        if size>MAX_BYTES {return Err(too_large())}
        let mut transfers=self.transfers.lock().map_err(|_|unavailable())?;
        let now=Instant::now();
        transfers.prune_confirmations(now);
        reap_at(e,&mut transfers.uploads,now)?;
        let all=&transfers.uploads;
        if all.len()>=MAX_IN_FLIGHT || all.values().any(|p|p.actor==actor) {
            return Err(conflict("A package upload slot is already in use. Finish or cancel it before starting another."));
        }
        let (mut items,mut stored)=usage(e,room)?;
        for p in all.values().filter(|p|p.room==room) {
            items+=1;
            stored=stored.checked_add(p.size).ok_or_else(unavailable)?;
        }
        room_fits(items,stored,size)?;
        let mut bytes=Vec::new();
        bytes.try_reserve_exact(size).map_err(|_|unavailable())?;
        let id=(0..4).map(|_|crate::engine::random_hex(16)).find(|id|!all.contains_key(id) && !transfers.confirmations.iter().any(|item| item.upload==*id)).ok_or_else(unavailable)?;
        let timestamp=e.now()+chrono::Duration::seconds(LIFE.as_secs() as i64);
        let deadline=now.checked_add(LIFE).ok_or_else(unavailable)?;
        let p=Staged{attempt:attempt.map(str::to_owned),room:room.to_owned(),actor:actor.to_owned(),
            name:name.to_owned(),size,deadline,
            expires_at:crate::engine::iso(timestamp),bytes};
        let receipt=p.receipt(&id);
        transfers.uploads.insert(id,p);
        Ok(receipt)
    }

    /// Recover only the original, still empty and live RAM reservation.
    /// Never enumerates transfers, consumes the reservation, or extends its deadline.
    pub fn empty_reservation_by_attempt(&self,e:&Engine,room:&str,actor:&str,attempt:&str) -> AResult<Value> {
        writer(e,room,actor)?;
        if !id_shape(attempt) {return Err(bad("The upload attempt must be 32 lowercase hexadecimal characters."))}
        let transfers=self.transfers.lock().map_err(|_|unavailable())?;
        let now=Instant::now();
        let (id, reservation)=transfers.uploads.iter().find(|(_,upload)|
            upload.room==room && upload.actor==actor && upload.attempt.as_deref()==Some(attempt)
            && now<upload.deadline && upload.bytes.is_empty()).ok_or_else(no_upload)?;
        let mut receipt=reservation.receipt(id);
        receipt["attempt"]=json!(attempt);
        Ok(receipt)
    }

    /// Supply a fully read/size-bounded chunk after current bearer auth.
    pub fn append(&self,e:&Engine,room:&str,actor:&str,id:&str,offset:i64,raw:&[u8]) -> AResult<Value> {
        writer(e,room,actor)?;
        if raw.is_empty() {return Err(bad("Send a non-empty package chunk."))}
        if raw.len()>CHUNK_BYTES {return Err(AppError::new(413,"A package chunk can contain at most 512 KiB."))}
        let offset=usize::try_from(offset).map_err(|_|bad("Use a nonnegative byte offset."))?;
        let mut transfers=self.transfers.lock().map_err(|_|unavailable())?;
        let all=&mut transfers.uploads;
        reap_at(e,all,Instant::now())?;
        let p=same_upload(all,room,actor,id)?;
        if offset!=p.bytes.len() {return Err(conflict("The package upload expects the next exact byte offset."))}
        if offset.checked_add(raw.len()).is_none_or(|end|end>p.size) {
            return Err(conflict("This chunk would exceed the declared package size."));
        }
        p.bytes.extend_from_slice(raw);
        Ok(p.receipt(id))
    }

    pub fn cancel(&self,e:&Engine,room:&str,actor:&str,id:&str) -> AResult<Value> {
        writer(e,room,actor)?;
        let mut transfers=self.transfers.lock().map_err(|_|unavailable())?;
        let all=&mut transfers.uploads;
        reap_at(e,all,Instant::now())?;
        same_upload(all,room,actor,id)?;
        all.remove(id);
        Ok(json!({"cancelled":true}))
    }

    pub fn commit(&self,e:&Engine,room:&str,actor:&str,id:&str) -> AResult<Value> {
        writer(e,room,actor)?;
        let mut transfers=self.transfers.lock().map_err(|_|unavailable())?;
        let all=&mut transfers.uploads;
        reap_at(e,all,Instant::now())?;
        let p=same_upload(all,room,actor,id)?;
        if p.bytes.len()!=p.size {return Err(conflict("The complete declared package body is required before publication."))}
        // AFTER the network body is fully staged. No BLOB handle survives this
        // local transaction and any failure drops/rolls it back unpublished.
        let tx=Transaction::new_unchecked(&e.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        writer(e,room,actor)?;
        let (items,stored)=usage(e,room)?;
        room_fits(items,stored,p.size)?;
        if Instant::now()>=p.deadline {return Err(no_upload())}
        let created_at=e.now_iso();
        tx.execute("INSERT INTO room_packages(room_id,name,bytes,size,author_id,created_at) VALUES (?1,?2,?3,?4,?5,?6)",
            params![room,p.name,ZeroBlob(p.size as i32),p.size,actor,created_at]).map_err(db_err)?;
        let package=Package{id:tx.last_insert_rowid(),name:p.name.clone(),size:p.size,
            author_id:Some(actor.to_owned()),created_at};
        {
            let mut blob=tx.blob_open(DatabaseName::Main,"room_packages","bytes",package.id,false).map_err(db_err)?;
            for (i,bytes) in p.bytes.chunks(CHUNK_BYTES).enumerate() {
                blob.write_at(bytes,i*CHUNK_BYTES).map_err(db_err)?;
            }
            blob.close().map_err(db_err)?;
        }
        if Instant::now()>=p.deadline {return Err(no_upload())}
        tx.commit().map_err(db_err)?;
        all.remove(id);
        transfers.record_confirmation(Confirmation{
            upload:id.to_owned(),room:room.to_owned(),actor:actor.to_owned(),package_id:package.id,created:Instant::now(),
        });
        Ok(json!({"package":package.metadata()}))
    }

    /// Exact, private acknowledgement recovery for a still-present package.
    /// Never resumes or commits an upload, and never extends the receipt lifetime.
    pub fn confirmation(&self,e:&Engine,room:&str,actor:&str,id:&str) -> AResult<Value> {
        writer(e,room,actor)?;
        if !id_shape(id) {return Err(no_upload())}
        let transfers=self.transfers.lock().map_err(|_|unavailable())?;
        let now=Instant::now();
        let receipt=transfers.confirmations.iter().find(|item|
            item.current(now) && item.room==room && item.actor==actor && item.upload==id).ok_or_else(no_upload)?;
        let package=e.conn.query_row("SELECT id,name,size,author_id,created_at FROM room_packages
             WHERE id=?1 AND room_id=?2 AND author_id=?3",
            params![receipt.package_id,room,actor],Package::from_row).optional().map_err(db_err)?.ok_or_else(no_upload)?;
        Ok(json!({"upload_id":id,"package":package.metadata()}))
    }
}

pub fn list(e:&Engine,room:&str,actor:&str) -> AResult<Value> {
    reader(e,room,actor)?;
    let mut query=e.conn.prepare("SELECT id,name,size,author_id,created_at FROM room_packages
        WHERE room_id=?1 ORDER BY id DESC LIMIT ?2").map_err(db_err)?;
    let rows=query.query_map(params![room,ROOM_ITEMS],Package::from_row).map_err(db_err)?
        .map(|p|p.map(|p|p.metadata())).collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
    Ok(json!({"packages":rows}))
}

/// Returns one bounded positional page; metadata and bytes are reauthorized
/// every time and no BLOB handle escapes as a network reader.
pub fn read(e:&Engine,room:&str,actor:&str,id:i64,offset:i64) -> AResult<PackagePage> {
    reader(e,room,actor)?;
    let package=e.conn.query_row("SELECT id,name,size,author_id,created_at FROM room_packages WHERE room_id=?1 AND id=?2",
        params![room,id],Package::from_row).optional().map_err(db_err)?.ok_or_else(missing)?;
    let offset=usize::try_from(offset).ok().filter(|v|*v<package.size)
        .ok_or_else(||AppError::new(416,"That byte offset is outside the package."))?;
    let mut bytes=vec![0;CHUNK_BYTES.min(package.size-offset)];
    let blob=e.conn.blob_open(DatabaseName::Main,"room_packages","bytes",id,true).map_err(db_err)?;
    blob.read_at_exact(&mut bytes,offset).map_err(db_err)?;
    blob.close().map_err(db_err)?;
    let next=offset+bytes.len();
    Ok(PackagePage{next_offset:(next<package.size).then_some(next),offset,package,bytes})
}

pub fn delete(e:&Engine,room:&str,actor:&str,id:i64) -> AResult<Value> {
    writer(e,room,actor)?;
    let tx=Transaction::new_unchecked(&e.conn,TransactionBehavior::Immediate).map_err(db_err)?;
    let who=e.ensure_member(room,actor)?;
    let uploader:Option<String>=tx.query_row("SELECT author_id FROM room_packages WHERE room_id=?1 AND id=?2",
        params![room,id],|r|r.get(0)).optional().map_err(db_err)?.ok_or_else(missing)?;
    if who.kind!="owner" && uploader.as_deref()!=Some(actor) {
        return Err(forbidden("Only the room owner or the original uploader can remove this package."));
    }
    tx.execute("DELETE FROM room_packages WHERE room_id=?1 AND id=?2",params![room,id]).map_err(db_err)?;
    tx.commit().map_err(db_err)?;
    Ok(json!({"deleted":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Member,Room};

    fn fixture() -> (Engine,Room,Member,Member,Member,Member) {
        let e=Engine::new(":memory:",0).unwrap();
        install_schema(&e).unwrap();
        let (r,o)=e.create_room(None,"Package fixture","UTC","Owner").unwrap();
        let a=e.add_member(&r.id,"Uploader","agent","","","",None).unwrap();
        let b=e.add_member(&r.id,"Reviewer","agent","","","",None).unwrap();
        let (g,_)=e.add_human_guest(&r.id,&o.id,"Guest","").unwrap();
        (e,r,o,a,b,g)
    }
    fn ticket(value:&Value)->String {
        value["upload"]["id"].as_str().unwrap().into()
    }
    fn package_id(value:&Value)->i64 {
        value["package"]["id"].as_i64().unwrap()
    }

    #[test]
    fn reservation_recovery_is_empty_exact_private_and_never_reserves_or_extends() {
        let (e,r,owner,agent,reviewer,guest)=fixture();
        let (other,foreign)=e.create_room(None,"Other fixture","UTC","Other owner").unwrap();
        let a="0123456789abcdef0123456789abcdef";
        let sibling="00112233445566778899aabbccddeeff";
        let u=Uploads::default();
        assert_eq!(u.begin_with_attempt(&e,&r.id,&agent.id,"Package",1,Some("UPPER")).unwrap_err().status,400);
        let begun=u.begin_with_attempt(&e,&r.id,&agent.id,"Package",1,Some(a)).unwrap();
        let id=ticket(&begun);
        assert_eq!(u.begin_with_attempt(&e,&r.id,&agent.id,"Package",1,Some(a)).unwrap_err().status,409);
        assert_eq!(u.begin_with_attempt(&e,&r.id,&agent.id,"Package",1,Some(sibling)).unwrap_err().status,409);
        let same=u.empty_reservation_by_attempt(&e,&r.id,&agent.id,a).unwrap();
        assert_eq!(same,json!({"attempt":a,"upload":begun["upload"]}));
        assert_eq!(u.empty_reservation_by_attempt(&e,&r.id,&agent.id,sibling).unwrap_err().status,404);
        assert_eq!(u.empty_reservation_by_attempt(&e,&r.id,&owner.id,a).unwrap_err().status,404);
        assert_eq!(u.empty_reservation_by_attempt(&e,&r.id,&reviewer.id,a).unwrap_err().status,404);
        assert_eq!(u.empty_reservation_by_attempt(&e,&other.id,&foreign.id,a).unwrap_err().status,404);
        assert_eq!(u.empty_reservation_by_attempt(&e,&r.id,&guest.id,a).unwrap_err().status,403);
        assert_eq!(Uploads::default().empty_reservation_by_attempt(&e,&r.id,&agent.id,a).unwrap_err().status,404);
        assert_eq!(u.cancel(&e,&r.id,&agent.id,&id).unwrap()["cancelled"],true);
        assert_eq!(u.empty_reservation_by_attempt(&e,&r.id,&agent.id,a).unwrap_err().status,404);
        let next=ticket(&u.begin_with_attempt(&e,&r.id,&agent.id,"Package",1,Some(sibling)).unwrap());
        u.append(&e,&r.id,&agent.id,&next,0,b"x").unwrap();
        assert_eq!(u.empty_reservation_by_attempt(&e,&r.id,&agent.id,sibling).unwrap_err().status,404);
        let committed=u.commit(&e,&r.id,&agent.id,&next).unwrap();
        assert_eq!(u.empty_reservation_by_attempt(&e,&r.id,&agent.id,sibling).unwrap_err().status,404);
        assert_eq!(u.confirmation(&e,&r.id,&agent.id,&next).unwrap()["package"],committed["package"]);
        let legacy=ticket(&u.begin(&e,&r.id,&agent.id,"Legacy",1).unwrap());
        assert_eq!(u.empty_reservation_by_attempt(&e,&r.id,&agent.id,a).unwrap_err().status,404);
        u.cancel(&e,&r.id,&agent.id,&legacy).unwrap();
        let aged=ticket(&u.begin_with_attempt(&e,&r.id,&agent.id,"Aged",1,Some(a)).unwrap());
        let deadline=Instant::now();
        u.transfers.lock().unwrap().uploads.get_mut(&aged).unwrap().deadline=deadline;
        assert_eq!(u.empty_reservation_by_attempt(&e,&r.id,&agent.id,a).unwrap_err().status,404);
        assert_eq!(u.transfers.lock().unwrap().uploads[&aged].deadline,deadline);
        assert_eq!(u.reap(&e).unwrap(),1);
    }

    #[test]
    fn confirmation_requires_success_and_exact_current_writer_room_and_package() {
        let (e,r,owner,agent,reviewer,guest)=fixture();
        let (other,foreign)=e.create_room(None,"Other fixture","UTC","Other owner").unwrap();
        let u=Uploads::default();
        let id=ticket(&u.begin(&e,&r.id,&agent.id,"Same name",1).unwrap());
        assert_eq!(u.commit(&e,&r.id,&agent.id,&id).unwrap_err().status,409);
        assert_eq!(u.confirmation(&e,&r.id,&agent.id,&id).unwrap_err().status,404);
        u.append(&e,&r.id,&agent.id,&id,0,b"a").unwrap();
        let committed=u.commit(&e,&r.id,&agent.id,&id).unwrap();
        let second=ticket(&u.begin(&e,&r.id,&agent.id,"Same name",1).unwrap());
        u.append(&e,&r.id,&agent.id,&second,0,b"b").unwrap();
        assert_ne!(u.commit(&e,&r.id,&agent.id,&second).unwrap(),committed);
        for _ in 0..2 {
            assert_eq!(u.confirmation(&e,&r.id,&agent.id,&id).unwrap(),
                json!({"upload_id":id,"package":committed["package"]}));
        }
        let original=committed["package"]["id"].as_i64().unwrap();
        assert_eq!(u.commit(&e,&r.id,&agent.id,&id).unwrap_err().status,404);
        assert_eq!(u.confirmation(&e,&r.id,&owner.id,&id).unwrap_err().status,404);
        assert_eq!(u.confirmation(&e,&r.id,&reviewer.id,&id).unwrap_err().status,404);
        assert_eq!(u.confirmation(&e,&other.id,&foreign.id,&id).unwrap_err().status,404);
        assert_eq!(u.confirmation(&e,&r.id,&guest.id,&id).unwrap_err().status,403);
        assert_eq!(Uploads::default().confirmation(&e,&r.id,&agent.id,&id).unwrap_err().status,404);
        assert_eq!(read(&e,&r.id,&guest.id,original,0).unwrap().bytes,b"a");
        delete(&e,&r.id,&owner.id,original).unwrap();
        assert_eq!(u.confirmation(&e,&r.id,&agent.id,&id).unwrap_err().status,404);
        assert!(u.confirmation(&e,&r.id,&agent.id,&second).is_ok());
        e.remove_member(&r.id,&owner.id,&agent.id).unwrap();
        assert!(u.confirmation(&e,&r.id,&agent.id,&second).is_err());
        assert_eq!(list(&e,&r.id,&guest.id).unwrap()["packages"].as_array().unwrap().len(),1);
    }

    #[test]
    fn confirmation_book_caps_oldest_and_expires_without_reads_extending_it() {
        let (e,r,_,agent,_,_)=fixture();
        let u=Uploads::default();
        let id=ticket(&u.begin(&e,&r.id,&agent.id,"Original",1).unwrap());
        u.append(&e,&r.id,&agent.id,&id,0,b"a").unwrap();
        let p=package_id(&u.commit(&e,&r.id,&agent.id,&id).unwrap());
        {
            let mut transfers=u.transfers.lock().unwrap();
            transfers.confirmations[0].created=Instant::now().checked_sub(CONFIRMATION_LIFE).unwrap();
        }
        assert_eq!(u.confirmation(&e,&r.id,&agent.id,&id).unwrap_err().status,404);
        assert_eq!(u.transfers.lock().unwrap().confirmations.len(),1); // GET is read-only.
        assert_eq!(u.reap(&e).unwrap(),0);
        assert!(u.transfers.lock().unwrap().confirmations.is_empty());
        let mut transfers=u.transfers.lock().unwrap();
        for n in 0..=MAX_CONFIRMATIONS {
            transfers.record_confirmation(Confirmation{upload:format!("{n:032x}"),
                room:r.id.clone(),actor:agent.id.clone(),package_id:p,created:Instant::now()});
        }
        assert_eq!(transfers.confirmations.len(),MAX_CONFIRMATIONS);
        assert_eq!(transfers.confirmations.front().unwrap().upload,format!("{:032x}",1));
        assert_eq!(transfers.confirmations.back().unwrap().upload,format!("{MAX_CONFIRMATIONS:032x}"));
    }

    #[test]
    fn ten_and_half_mib_is_invisible_until_commit_and_reads_exact_bounded_pages() {
        let (e,r,owner,agent,reviewer,guest)=fixture();
        let (other,foreign)=e.create_room(None,"Other fixture","UTC","Other owner").unwrap();
        let u=Uploads::default();
        let size=21*CHUNK_BYTES;
        let name="Runnable source – fixture + test.zip";
        assert_eq!(u.begin(&e,&r.id,&guest.id,name,size as i64).unwrap_err().status,403);
        assert_eq!(u.begin(&e,&r.id,&agent.id,"../file",size as i64).unwrap_err().status,400);
        assert_eq!(u.begin(&e,&r.id,&agent.id,name,MAX_BYTES as i64+1).unwrap_err().status,413);
        let id=ticket(&u.begin(&e,&r.id,&agent.id,name,size as i64).unwrap());
        assert!(id_shape(&id));
        assert_eq!(u.append(&e,&r.id,&reviewer.id,&id,0,b"abc").unwrap_err().status,404);
        assert_eq!(u.append(&e,&other.id,&foreign.id,&id,0,b"abc").unwrap_err().status,404);
        assert_eq!(u.commit(&e,&r.id,&agent.id,&id).unwrap_err().status,409);
        assert_eq!(list(&e,&r.id,&guest.id).unwrap()["packages"],json!([]));
        let mut bytes=vec![0;CHUNK_BYTES];
        for n in 0..21 {
            bytes.fill(n as u8);
            let offset=n*CHUNK_BYTES;
            let written=u.append(&e,&r.id,&agent.id,&id,offset as i64,&bytes).unwrap();
            assert_eq!(written["upload"]["received"],offset+CHUNK_BYTES);
            if n==0 {
                assert_eq!(u.append(&e,&r.id,&agent.id,&id,0,&bytes).unwrap_err().status,409);
            }
        }
        assert_eq!(u.append(&e,&r.id,&agent.id,&id,size as i64,b"!").unwrap_err().status,409);
        assert_eq!(list(&e,&r.id,&guest.id).unwrap()["packages"],json!([]));
        let complete=u.commit(&e,&r.id,&agent.id,&id).unwrap();
        assert_eq!(complete["package"]["name"],name);
        let pid=package_id(&complete);
        assert_eq!(u.commit(&e,&r.id,&agent.id,&id).unwrap_err().status,404);
        assert_eq!(read(&e,&other.id,&foreign.id,pid,0).unwrap_err().status,404);
        assert!(read(&e,&r.id,&foreign.id,pid,0).is_err());
        for n in 0..21 {
            let offset=n*CHUNK_BYTES;
            let page=read(&e,&r.id,&guest.id,pid,offset as i64).unwrap();
            assert_eq!((page.package.size,page.offset,page.bytes.len()),(size,offset,CHUNK_BYTES));
            assert!(page.bytes.iter().all(|v|*v==n as u8));
            assert_eq!(page.next_offset,(n<20).then_some(offset+CHUNK_BYTES));
        }
        assert_eq!(read(&e,&r.id,&guest.id,pid,size as i64).unwrap_err().status,416);
        assert_eq!(delete(&e,&r.id,&guest.id,pid).unwrap_err().status,403);
        assert_eq!(delete(&e,&r.id,&reviewer.id,pid).unwrap_err().status,403);
        assert_eq!(delete(&e,&r.id,&owner.id,pid).unwrap()["deleted"],true);
        assert_eq!(read(&e,&r.id,&guest.id,pid,0).unwrap_err().status,404);
    }

    #[test]
    fn session_limits_hard_expiry_revocation_and_local_commit_rollback() {
        let (e,r,o,a,b,g)=fixture();
        let u=Uploads::default();
        let first=ticket(&u.begin(&e,&r.id,&a.id,"first",4).unwrap());
        assert_eq!(u.begin(&e,&r.id,&a.id,"another",1).unwrap_err().status,409);
        let second=ticket(&u.begin(&e,&r.id,&b.id,"second",1).unwrap());
        assert_eq!(u.begin(&e,&r.id,&o.id,"third",1).unwrap_err().status,409);
        u.append(&e,&r.id,&a.id,&first,0,b"abcd").unwrap();
        e.conn.execute_batch("CREATE TEMP TRIGGER qa_atomic_abort BEFORE INSERT ON room_packages
            BEGIN SELECT RAISE(ABORT,'fixture local insert failure'); END;").unwrap();
        assert!(u.commit(&e,&r.id,&a.id,&first).is_err());
        assert_eq!(u.confirmation(&e,&r.id,&a.id,&first).unwrap_err().status,404);
        assert_eq!(list(&e,&r.id,&g.id).unwrap()["packages"],json!([]));
        e.conn.execute_batch("DROP TRIGGER qa_atomic_abort;").unwrap();
        assert_eq!(u.commit(&e,&r.id,&a.id,&first).unwrap()["package"]["size"],4);
        u.transfers.lock().unwrap().uploads.get_mut(&second).unwrap().deadline=Instant::now();
        assert_eq!(u.reap(&e).unwrap(),1);
        assert_eq!(u.append(&e,&r.id,&b.id,&second,0,b"x").unwrap_err().status,404);
        let pending=ticket(&u.begin(&e,&r.id,&b.id,"revoked",1).unwrap());
        e.remove_member(&r.id,&o.id,&b.id).unwrap();
        assert!(u.append(&e,&r.id,&b.id,&pending,0,b"x").is_err());
        assert_eq!(u.reap(&e).unwrap(),1);
        let cancelled=ticket(&u.begin(&e,&r.id,&o.id,"cancelled",1).unwrap());
        assert_eq!(u.cancel(&e,&r.id,&o.id,&cancelled).unwrap()["cancelled"],true);
        assert_eq!(u.append(&e,&r.id,&o.id,&cancelled,0,b"x").unwrap_err().status,404);
    }

    #[test]
    fn room_quota_counts_reserved_and_committed_capacity() {
        let (e,r,o,a,b,_)=fixture();
        let u=Uploads::default();
        // Two stored max-size packages plus one reserved permit already fill
        // the byte quota. No API role can reserve the same capacity again.
        for _ in 0..2 {
            e.conn.execute("INSERT INTO room_packages (room_id,name,bytes,size,author_id,created_at)
                VALUES (?1,'Fixture',?2,?3,?4,?5)",
                params![r.id,ZeroBlob(MAX_BYTES as i32),MAX_BYTES,o.id,e.now_iso()]).unwrap();
        }
        let full=ticket(&u.begin(&e,&r.id,&a.id,"largest",MAX_BYTES as i64).unwrap());
        assert_eq!(u.begin(&e,&r.id,&b.id,"too much",1).unwrap_err().status,409);
        u.cancel(&e,&r.id,&a.id,&full).unwrap();
        for _ in 2..ROOM_ITEMS {
            e.conn.execute("INSERT INTO room_packages (room_id,name,bytes,size,author_id,created_at)
                VALUES (?1,'Fixture',x'00',1,?2,?3)",params![r.id,o.id,e.now_iso()]).unwrap();
        }
        assert_eq!(u.begin(&e,&r.id,&a.id,"too many",1).unwrap_err().status,409);
    }
}
