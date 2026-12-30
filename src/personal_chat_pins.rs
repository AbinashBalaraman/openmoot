// Personal Chats ordering, separate from shared messages.pinned. Lazy stock
// storage preserves earlier inventories; encrypted profiles are not promoted.
use crate::engine::{bad, conflict, db_err, forbidden, AResult, Engine};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};

const MAX_PINS:usize=10;
const BASE_SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS personal_chat_pins (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  viewer_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  peer_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  pin_order INTEGER NOT NULL CHECK(pin_order>0),
  PRIMARY KEY(room_id,viewer_id,peer_id)
);
"#;
// A group pin is a child of the exact membership, not merely the group. A
// prior stock writer deleting that membership with foreign_keys=ON must also
// remove the pin, including a leave/rejoin. Do not create this table without
// the existing verified group schema (including its parent composite PK).
const GROUP_PIN_SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS personal_group_pins (
  room_id TEXT NOT NULL,
  viewer_id TEXT NOT NULL,
  conversation TEXT NOT NULL,
  pin_order INTEGER NOT NULL CHECK(pin_order>0),
  PRIMARY KEY(room_id,viewer_id,conversation),
  FOREIGN KEY(room_id,conversation,viewer_id) REFERENCES chat_group_members(room_id,conversation,member_id) ON DELETE CASCADE
);
"#;
fn available(db:&Connection)->rusqlite::Result<(bool,bool)>{
    let exists=|name:&str|db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1)",[name],|r|r.get::<_,bool>(0));
    let base=exists("personal_chat_pins")?;let group=exists("personal_group_pins")?;
    if group&&(!base||!crate::chat_groups::schema_available(db)?){return Err(rusqlite::Error::InvalidQuery)}
    Ok((base,group))
}
pub(crate) fn verify_schema(db:&Connection)->rusqlite::Result<(bool,bool)>{
    let flags=available(db)?;
    if !flags.0{return Ok(flags)}
    let reference=Connection::open_in_memory()?;
    reference.execute_batch(BASE_SCHEMA)?;reference.execute_batch(GROUP_PIN_SCHEMA)?;
    let q="SELECT type,sql FROM sqlite_schema WHERE name=?1";
    for (has,name) in [(flags.0,"personal_chat_pins"),(flags.1,"personal_group_pins")] {
        if !has{continue}
        let expected:(String,String)=reference.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let actual:(String,String)=db.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
        if actual!=expected{return Err(rusqlite::Error::InvalidQuery)}
    }
    if flags.1&&!crate::chat_groups::verify_schema(db)?{return Err(rusqlite::Error::InvalidQuery)}
    Ok(flags)
}
fn human(kind:&str)->bool{matches!(kind,"owner"|"guest")}

impl Engine {
    // Called inside an existing read/write transaction by ordinary directory
    // and mutation routes. The optional pinned projection is independent of
    // the legacy message-ordered page and keyset cursor, with at most ten rows.
    pub(crate) fn personal_pins_current(&self,room:&str,viewer:&str)->AResult<Value>{
        let actor=self.ensure_member(room,viewer)?;
        let enabled=human(&actor.kind)&&!cfg!(feature="sqlite-sqlcipher");
        let mut rows:Vec<(i64,Value)>=Vec::new();
        if enabled {
            let (base,group)=available(&self.conn).map_err(db_err)?;
            if base {
                let people:Vec<(i64,String,String,String)>={
                    let mut q=self.conn.prepare("SELECT p.pin_order,m.id,m.name,CASE WHEN hg.member_id IS NULL THEN m.kind ELSE 'guest' END
                      FROM personal_chat_pins p JOIN members m ON m.id=p.peer_id AND m.room_id=p.room_id
                      LEFT JOIN human_guests hg ON hg.member_id=m.id WHERE p.room_id=?1 AND p.viewer_id=?2").map_err(db_err)?;
                    let vals=q.query_map(params![room,viewer],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(db_err)?;
                    vals.collect::<rusqlite::Result<_>>().map_err(db_err)?
                };
                for (rank,peer,name,role) in people {
                    // The viewer's own ID is the private room-pin sentinel,
                    // not a self-DM. Other peers are exact current room IDs.
                    if peer==viewer {rows.push((rank,json!({"id":"room","kind":"room"})));continue}
                    let conv=if peer.as_str()<viewer{format!("dm:{peer}|{viewer}")}else{format!("dm:{viewer}|{peer}")};
                    let last=self.conn.query_row("SELECT id,author_id,substr(text,1,120),created_at FROM messages
                      WHERE room_id=?1 AND conversation=?2 AND deleted_at IS NULL ORDER BY id DESC LIMIT 1",params![room,conv],|r|Ok(json!({
                        "id":r.get::<_,i64>(0)?,"author_id":r.get::<_,Option<String>>(1)?,"preview":r.get::<_,String>(2)?,"created_at":r.get::<_,String>(3)?}))).optional().map_err(db_err)?;
                    let (unread,first)=self.unread_for(room,viewer,&conv)?;
                    rows.push((rank,json!({"id":conv,"kind":"dm","peer":{"id":peer,"name":name,"role":role},"last_message":last,"unread":unread,"first_unread_id":first})));
                }
            }
            if group {
                let mut q=self.conn.prepare("SELECT p.pin_order,g.conversation,g.kind FROM personal_group_pins p
                  JOIN chat_group_members gm ON gm.room_id=p.room_id AND gm.conversation=p.conversation AND gm.member_id=p.viewer_id
                  JOIN chat_groups g ON g.room_id=gm.room_id AND g.conversation=gm.conversation
                  WHERE p.room_id=?1 AND p.viewer_id=?2").map_err(db_err)?;
                let vals=q.query_map(params![room,viewer],|r|Ok((r.get::<_,i64>(0)?,json!({"id":r.get::<_,String>(1)?,"kind":r.get::<_,String>(2)?})))).map_err(db_err)?;
                rows.extend(vals.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?);
            }
        }
        if rows.len()>MAX_PINS{return Err(conflict("Personal chat pins need recovery."))}
        rows.sort_by(|a,b|b.0.cmp(&a.0).then_with(||a.1["id"].as_str().cmp(&b.1["id"].as_str())));
        let items:Vec<_>=rows.into_iter().map(|(_,value)|value).collect();
        Ok(json!({"room_id":room,"viewer_id":viewer,"available":enabled,"max_pins":MAX_PINS,"items":items}))
    }
    pub(crate) fn personal_chat_pins(&self,room:&str,viewer:&str)->AResult<Value>{self.personal_chat_pins_with_archive(room,viewer,false)}
    pub(crate) fn personal_chat_pins_with_archive(&self,room:&str,viewer:&str,with_archive:bool)->AResult<Value>{self.personal_chat_pins_with_preferences(room,viewer,with_archive,false)}
    pub(crate) fn personal_chat_pins_with_preferences(&self,room:&str,viewer:&str,with_archive:bool,with_unread:bool)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        let mut result=self.personal_pins_current(room,viewer)?;
        if with_archive{self.annotate_personal_pin_archives(room,viewer,&mut result)?;}
        if with_unread{self.annotate_personal_pin_unread(room,viewer,&mut result)?;}
        tx.commit().map_err(db_err)?;Ok(result)
    }
    pub(crate) fn set_personal_chat_pin(&self,room:&str,viewer:&str,body:&Value)->AResult<Value>{self.set_personal_chat_pin_with_archive(room,viewer,body,false)}
    pub(crate) fn set_personal_chat_pin_with_archive(&self,room:&str,viewer:&str,body:&Value,with_archive:bool)->AResult<Value>{self.set_personal_chat_pin_with_preferences(room,viewer,body,with_archive,false)}
    pub(crate) fn set_personal_chat_pin_with_preferences(&self,room:&str,viewer:&str,body:&Value,with_archive:bool,with_unread:bool)->AResult<Value>{
        let fields=body.as_object().ok_or_else(||bad("Supply conversation and active."))?;
        if fields.len()!=2||fields.keys().any(|k|!matches!(k.as_str(),"conversation"|"active")){return Err(bad("Supply only conversation and active."))}
        let conv=body["conversation"].as_str().filter(|s|!s.is_empty()&&s.len()<=256).ok_or_else(||bad("Use an exact conversation ID."))?;
        let active=body["active"].as_bool().ok_or_else(||bad("active must be true or false."))?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let actor=self.ensure_member(room,viewer)?;
        if !human(&actor.kind)||cfg!(feature="sqlite-sqlcipher"){return Err(forbidden("Personal chat pins are unavailable for this account or storage profile."))}
        let exact=self.validate_conversation(room,viewer,conv,None)?;
        if exact!=conv{return Err(bad("Use an exact conversation ID."))}
        let (base,group)=verify_schema(&tx).map_err(db_err)?;
        let is_group=crate::chat_groups::is_group(conv);
        let key=if conv=="room" {viewer} else if is_group {conv} else {
            let (a,b)=conv.strip_prefix("dm:").and_then(|s|s.split_once('|')).ok_or_else(||bad("Use an exact conversation ID."))?;
            if a==viewer{b}else{a}
        };
        let table=if is_group{"personal_group_pins"}else{"personal_chat_pins"};
        let column=if is_group{"conversation"}else{"peer_id"};
        let has_table=if is_group{group}else{base};
        let present=if has_table {tx.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE room_id=?1 AND viewer_id=?2 AND {column}=?3)"),params![room,viewer,key],|r|r.get::<_,bool>(0)).map_err(db_err)?}else{false};
        if active&&!present {
            let state=self.personal_pins_current(room,viewer)?;
            if state["items"].as_array().map_or(0,Vec::len)>=MAX_PINS{return Err(conflict("You can pin up to 10 chats. Unpin one first."))}
            if !base{tx.execute_batch(BASE_SCHEMA).map_err(db_err)?;}
            if is_group&&!group{tx.execute_batch(GROUP_PIN_SCHEMA).map_err(db_err)?;}
            let mut largest:i64=tx.query_row("SELECT coalesce(max(pin_order),0) FROM personal_chat_pins WHERE room_id=?1 AND viewer_id=?2",params![room,viewer],|r|r.get(0)).map_err(db_err)?;
            if group||is_group {let n:i64=tx.query_row("SELECT coalesce(max(pin_order),0) FROM personal_group_pins WHERE room_id=?1 AND viewer_id=?2",params![room,viewer],|r|r.get(0)).map_err(db_err)?;largest=largest.max(n);}
            let rank=largest.checked_add(1).ok_or_else(||conflict("Personal chat pins need recovery."))?;
            tx.execute(&format!("INSERT INTO {table}(room_id,viewer_id,{column},pin_order) VALUES(?1,?2,?3,?4)"),params![room,viewer,key,rank]).map_err(db_err)?;
        }else if !active&&present {
            tx.execute(&format!("DELETE FROM {table} WHERE room_id=?1 AND viewer_id=?2 AND {column}=?3"),params![room,viewer,key]).map_err(db_err)?;
        }
        let mut result=self.personal_pins_current(room,viewer)?;
        if with_archive{self.annotate_personal_pin_archives(room,viewer,&mut result)?;}
        if with_unread{self.annotate_personal_pin_unread(room,viewer,&mut result)?;}
        result["conversation"]=json!(conv);result["active"]=json!(active);
        tx.commit().map_err(db_err)?;Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personal_pins_lazy_exact_private_and_independent_of_legacy_page(){
        let e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Pins","UTC","Owner").unwrap();
        let (guest,_)=e.add_human_guest(&room.id,&owner.id,"Guest","").unwrap();
        let agent=e.add_member(&room.id,"Agent","agent","","","",None).unwrap();
        assert_eq!(available(&e.conn).unwrap(),(false,false));
        assert_eq!(e.personal_chat_pins(&room.id,&owner.id).unwrap()["items"],json!([]));
        assert_eq!(available(&e.conn).unwrap(),(false,false));
        let dm=e.validate_conversation(&room.id,&owner.id,"",Some(&guest.id)).unwrap();
        let set=|viewer:&str,conv:&str,active:bool|e.set_personal_chat_pin(&room.id,viewer,&json!({"conversation":conv,"active":active}));
        assert!(set(&agent.id,"room",true).is_err());
        assert!(set(&owner.id,&dm,false).is_ok());assert_eq!(available(&e.conn).unwrap(),(false,false));
        let first=set(&owner.id,&dm,true).unwrap();assert_eq!(first["items"][0]["id"],dm);assert!(first["items"][0]["last_message"].is_null());
        assert_eq!(first,set(&owner.id,&dm,true).unwrap());
        assert_eq!(available(&e.conn).unwrap(),(true,false));
        assert_eq!(e.personal_chat_pins(&room.id,&guest.id).unwrap()["items"],json!([]));
        let legacy=e.conversations(&room.id,&owner.id,1,None).unwrap();assert!(legacy.get("personal_pins").is_none());assert_eq!(legacy["items"],json!([]));
        let extended=e.conversations_with_pins(&room.id,&owner.id,1,None,true).unwrap();assert_eq!(extended["personal_pins"]["items"][0]["id"],dm);assert_eq!(extended["items"],legacy["items"]);
        assert!(set(&guest.id,"room",true).is_ok());assert_eq!(e.personal_chat_pins(&room.id,&owner.id).unwrap()["items"].as_array().unwrap().len(),1);
        let group=e.create_chat_group(&room.id,&owner.id,&json!({"kind":"group","title":"Shared","member_ids":[guest.id]})).unwrap()["group"]["id"].as_str().unwrap().to_string();
        assert!(set(&guest.id,&group,true).is_ok());assert_eq!(verify_schema(&e.conn).unwrap(),(true,true));
        e.remove_chat_group_member(&room.id,&owner.id,&group,&guest.id).unwrap();
        assert!(set(&guest.id,&group,true).is_err());
        assert_eq!(e.personal_chat_pins(&room.id,&guest.id).unwrap()["items"][0]["id"],"room");
        e.remove_member(&room.id,&owner.id,&guest.id).unwrap();
        assert_eq!(e.personal_chat_pins(&room.id,&owner.id).unwrap()["items"],json!([]));
        assert_eq!(e.conn.query_row("SELECT count(*) FROM personal_chat_pins",[],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert_eq!(e.conn.query_row("SELECT count(*) FROM personal_group_pins",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }
    #[test]
    fn malformed_optional_pin_inventory_refused_before_stock_initialization(){
        let db=Connection::open_in_memory().unwrap();db.execute_batch(crate::db::SCHEMA).unwrap();
        db.execute_batch("CREATE TABLE personal_chat_pins (room_id TEXT)").unwrap();
        assert!(crate::db::initialize_stock_schema(&db).is_err());
        assert_eq!(db.query_row("SELECT sql FROM sqlite_schema WHERE name='personal_chat_pins'",[],|r|r.get::<_,String>(0)).unwrap(),"CREATE TABLE personal_chat_pins (room_id TEXT)");
    }
}
