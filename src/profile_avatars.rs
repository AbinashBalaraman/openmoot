// Stock human profile pixels, not arbitrary uploaded media or a shared file.
// Store exactly one bounded opaque RGB raster per current member. A prior
// stock writer removing the parent membership must cascade the photo.
use crate::engine::{bad, conflict, db_err, not_found, random_hex, AResult, Engine};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};

const SIDE:usize=96;
const PIXELS:usize=SIDE*SIDE*3;
const B64:usize=PIXELS/3*4;
const MAX_ROOM_PHOTOS:i64=128;
const SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS member_avatars (
  member_id TEXT PRIMARY KEY REFERENCES members(id) ON DELETE CASCADE,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  revision TEXT NOT NULL CHECK(length(revision)=32 AND revision NOT GLOB '*[^0-9a-f]*'),
  rgb BLOB NOT NULL CHECK(typeof(rgb)='blob' AND length(rgb)=27648)
);
"#;
fn available(c:&Connection)->rusqlite::Result<bool>{
    c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='member_avatars')",[],|r|r.get(0))
}
pub(crate) fn verify_schema(c:&Connection)->rusqlite::Result<bool>{
    if !available(c)?{return Ok(false)}
    let temp=Connection::open_in_memory()?;temp.execute_batch(SCHEMA)?;
    let q="SELECT type,sql FROM sqlite_schema WHERE name='member_avatars'";
    let actual:(String,String)=c.query_row(q,[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let expected:(String,String)=temp.query_row(q,[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    if actual!=expected{return Err(rusqlite::Error::InvalidQuery)}
    Ok(true)
}
pub(crate) fn supported(kind:&str)->bool{matches!(kind,"owner"|"guest")&&!cfg!(feature="sqlite-sqlcipher")}
fn revision(v:&Value)->AResult<Option<&str>>{
    if v.is_null(){return Ok(None)}
    v.as_str().filter(|s|s.len()==32&&s.bytes().all(|b|b.is_ascii_digit()||matches!(b,b'a'..=b'f'))).map(Some).ok_or_else(||bad("Expected current profile photo revision."))
}
fn pixels(v:&Value)->AResult<Option<Vec<u8>>>{
    if v.is_null(){return Ok(None)}
    let s=v.as_str().filter(|s|s.len()==B64).ok_or_else(||bad("Profile photo must be 96 × 96 RGB pixels."))?;
    let bytes=STANDARD.decode(s).map_err(|_|bad("Invalid profile photo pixels."))?;
    if bytes.len()!=PIXELS||STANDARD.encode(&bytes)!=s{return Err(bad("Invalid profile photo pixels."))}
    Ok(Some(bytes))
}
fn read(c:&Connection,room:&str,id:&str)->AResult<Option<(String,Vec<u8>)>>{
    if !available(c).map_err(db_err)?{return Ok(None)}
    c.query_row("SELECT revision,rgb FROM member_avatars WHERE room_id=? AND member_id=?",params![room,id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(db_err)
}
fn wire(room:&str,viewer:&str,subject:&str,row:Option<(String,Vec<u8>)>)->Value{
    let (version,rgb)=row.map(|(r,b)|(json!(r),json!(STANDARD.encode(b)))).unwrap_or((Value::Null,Value::Null));
    json!({"room_id":room,"viewer_id":viewer,"member_id":subject,"revision":version,"rgb_base64":rgb})
}
impl Engine {
    fn avatar_actor(&self,room:&str,id:&str)->AResult<()>{
        if !supported(&self.ensure_member(room,id)?.kind){return Err(not_found("Profile photos unavailable."))}
        Ok(())
    }
    pub(crate) fn avatar_directory(&self,room:&str,viewer:&str)->AResult<Value>{
        let tx=self.conn.unchecked_transaction().map_err(db_err)?;
        self.avatar_actor(room,viewer)?;
        let rows:Vec<Value>=if available(&self.conn).map_err(db_err)?{
            let mut q=self.conn.prepare("SELECT a.member_id,a.revision FROM member_avatars a JOIN members m ON m.id=a.member_id AND m.room_id=a.room_id LEFT JOIN human_guests h ON h.member_id=m.id WHERE a.room_id=? AND (m.kind='owner' OR h.member_id IS NOT NULL) ORDER BY a.member_id").map_err(db_err)?;
            let vals=q.query_map([room],|r|Ok(json!({"member_id":r.get::<_,String>(0)?,"revision":r.get::<_,String>(1)?}))).map_err(db_err)?;
            vals.collect::<rusqlite::Result<_>>().map_err(db_err)?
        }else{Vec::new()};
        if rows.len()>MAX_ROOM_PHOTOS as usize{return Err(conflict("Profile photos need recovery."))}
        tx.commit().map_err(db_err)?;
        Ok(json!({"room_id":room,"viewer_id":viewer,"photos":rows}))
    }
    pub(crate) fn avatar_read(&self,room:&str,viewer:&str,subject:&str)->AResult<Value>{
        let tx=self.conn.unchecked_transaction().map_err(db_err)?;
        self.avatar_actor(room,viewer)?;
        self.avatar_actor(room,subject).map_err(|_|not_found("Profile photo unavailable."))?;
        let row=read(&self.conn,room,subject)?;
        tx.commit().map_err(db_err)?;
        Ok(wire(room,viewer,subject,row))
    }
    pub(crate) fn avatar_set(&self,room:&str,viewer:&str,body:&Value)->AResult<Value>{
        let obj=body.as_object().filter(|o|o.len()==2&&o.contains_key("expected_revision")&&o.contains_key("rgb_base64")).ok_or_else(||bad("Expected revision and profile photo pixels are required."))?;
        let expected=revision(&obj["expected_revision"])?;
        let desired=pixels(&obj["rgb_base64"])?;
        let tx=rusqlite::Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.avatar_actor(room,viewer)?;
        let current=read(&self.conn,room,viewer)?;
        if current.as_ref().map(|(r,_)|r.as_str())!=expected{return Err(conflict("Profile photo changed. Check the current photo first."))}
        if desired.as_ref()==current.as_ref().map(|(_,b)|b){
            tx.commit().map_err(db_err)?;
            return Ok(wire(room,viewer,viewer,current))
        }
        let row=match desired{
            Some(rgb)=>{
                if !available(&self.conn).map_err(db_err)?{tx.execute_batch(SCHEMA).map_err(db_err)?;}
                let count:i64=tx.query_row("SELECT count(*) FROM member_avatars WHERE room_id=?",[room],|r|r.get(0)).map_err(db_err)?;
                if current.is_none()&&count>=MAX_ROOM_PHOTOS{return Err(conflict("This workspace has reached its profile photo limit."))}
                let rev=random_hex(16);
                let changed=tx.execute("INSERT INTO member_avatars(member_id,room_id,revision,rgb) VALUES(?,?,?,?) ON CONFLICT(member_id) DO UPDATE SET revision=excluded.revision,rgb=excluded.rgb WHERE member_avatars.room_id=excluded.room_id",params![viewer,room,rev,rgb]).map_err(db_err)?;
                if changed!=1{return Err(conflict("Profile photo needs recovery."))}
                Some((rev,rgb))
            },
            None=>{tx.execute("DELETE FROM member_avatars WHERE room_id=? AND member_id=?",params![room,viewer]).map_err(db_err)?;None}
        };
        tx.commit().map_err(db_err)?;
        Ok(wire(room,viewer,viewer,row))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn body(expected:Value,rgb:Option<u8>)->Value{json!({"expected_revision":expected,"rgb_base64":rgb.map(|p|STANDARD.encode(vec![p;PIXELS]))})}
    #[test]
    fn exact_raw_pixels_current_human_scope_revision_and_cascade(){
        let e=Engine::new(":memory:",0).unwrap();
        let (r,o)=e.create_room(None,"Avatar room","UTC","Owner").unwrap();
        let (other,oo)=e.create_room(None,"Other room","UTC","Other").unwrap();
        let (g,_)=e.add_human_guest(&r.id,&o.id,"Guest","").unwrap();
        let a=e.add_member(&r.id,"Agent","agent","","","",None).unwrap();
        assert_eq!(e.avatar_directory(&r.id,&g.id).unwrap()["photos"],json!([]));
        assert!(e.avatar_set(&r.id,&o.id,&body(Value::Null,None)).is_ok());
        assert!(!available(&e.conn).unwrap());
        assert!(e.avatar_set(&r.id,&a.id,&body(Value::Null,Some(3))).is_err());
        let old=e.avatar_set(&r.id,&g.id,&body(Value::Null,Some(7))).unwrap();
        assert_eq!(old["rgb_base64"],json!(STANDARD.encode(vec![7;PIXELS])));
        assert_eq!(old,e.avatar_set(&r.id,&g.id,&body(old["revision"].clone(),Some(7))).unwrap());
        assert_ne!(old["viewer_id"],e.avatar_read(&r.id,&o.id,&g.id).unwrap()["viewer_id"]);
        assert!(e.avatar_read(&other.id,&oo.id,&g.id).is_err());assert!(e.avatar_read(&r.id,&a.id,&g.id).is_err());
        assert!(e.avatar_directory(&r.id,&a.id).is_err());
        assert_eq!(e.avatar_set(&r.id,&g.id,&body(Value::Null,None)).unwrap_err().status,409);
        let fresh=e.avatar_set(&r.id,&g.id,&body(old["revision"].clone(),Some(9))).unwrap();
        assert_ne!(fresh["revision"],old["revision"]);
        assert_eq!(e.avatar_set(&r.id,&g.id,&body(old["revision"].clone(),None)).unwrap_err().status,409);
        assert!(verify_schema(&e.conn).unwrap());
        e.remove_member(&r.id,&o.id,&g.id).unwrap();assert!(e.avatar_read(&r.id,&o.id,&g.id).is_err());
        assert_eq!(e.conn.query_row("SELECT count(*) FROM member_avatars",[],|row|row.get::<_,i64>(0)).unwrap(),0);
    }
    #[test]
    fn bounded_avatar_inventory_and_explicit_remove_frees_capacity(){
        let e=Engine::new(":memory:",0).unwrap();
        let (r,o)=e.create_room(None,"Avatar capacity","UTC","Owner").unwrap();
        let first=e.avatar_set(&r.id,&o.id,&body(Value::Null,Some(1))).unwrap();
        for n in 1..MAX_ROOM_PHOTOS{
            let (g,_)=e.add_human_guest(&r.id,&o.id,&format!("Guest {n}"),"").unwrap();
            e.avatar_set(&r.id,&g.id,&body(Value::Null,Some(2))).unwrap();
        }
        let (g,_)=e.add_human_guest(&r.id,&o.id,"Extra","").unwrap();
        assert_eq!(e.avatar_set(&r.id,&g.id,&body(Value::Null,Some(3))).unwrap_err().status,409);
        e.avatar_set(&r.id,&o.id,&body(first["revision"].clone(),None)).unwrap();
        e.avatar_set(&r.id,&g.id,&body(Value::Null,Some(3))).unwrap();
        assert_eq!(e.avatar_directory(&r.id,&o.id).unwrap()["photos"].as_array().unwrap().len(),MAX_ROOM_PHOTOS as usize);
    }
    #[test]
    fn wrong_room_row_does_not_disclose_or_claim_unwritten_photo(){
        let e=Engine::new(":memory:",0).unwrap();
        let (r,o)=e.create_room(None,"Avatar room","UTC","Owner").unwrap();
        let (other,oo)=e.create_room(None,"Other room","UTC","Other").unwrap();
        let (g,_)=e.add_human_guest(&r.id,&o.id,"Guest","").unwrap();
        e.conn.execute_batch(SCHEMA).unwrap();
        // Simulate out-of-band corrupted data with individually valid FKs.
        let rev=random_hex(16);let bytes=vec![17;PIXELS];
        e.conn.execute("INSERT INTO member_avatars VALUES(?,?,?,?)",params![g.id,other.id,rev,bytes]).unwrap();
        assert_eq!(e.avatar_read(&r.id,&o.id,&g.id).unwrap()["revision"],Value::Null);
        assert!(e.avatar_read(&other.id,&oo.id,&g.id).is_err());
        assert_eq!(e.avatar_directory(&other.id,&oo.id).unwrap()["photos"],json!([]));
        assert_eq!(e.avatar_set(&r.id,&g.id,&body(Value::Null,Some(34))).unwrap_err().status,409);
        let row=read(&e.conn,&other.id,&g.id).unwrap().unwrap();
        assert_eq!(row,(rev,bytes));
    }
    #[test]
    fn malformed_optional_photo_schema_refused_before_stock_initialization(){
        let db=Connection::open_in_memory().unwrap();db.execute_batch(crate::db::SCHEMA).unwrap();
        db.execute_batch("CREATE TABLE member_avatars (member_id TEXT)").unwrap();
        assert!(crate::db::initialize_stock_schema(&db).is_err());
        assert_eq!(db.query_row("SELECT sql FROM sqlite_schema WHERE name='member_avatars'",[],|r|r.get::<_,String>(0)).unwrap(),"CREATE TABLE member_avatars (member_id TEXT)");
    }
}
