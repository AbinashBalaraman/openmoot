// Personal unread reminder, independent of actual incoming unseen messages.
// Never writes read cursors or changes shared history. Stock-only lazy tables.
use crate::engine::{bad,db_err,forbidden,AResult,Engine};
use rusqlite::{params,Connection,Transaction,TransactionBehavior};
use serde_json::{json,Value};

const BASE_SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS personal_chat_unread (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  viewer_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  peer_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  PRIMARY KEY(room_id,viewer_id,peer_id)
);
"#;
const GROUP_SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS personal_group_unread (
  room_id TEXT NOT NULL,
  viewer_id TEXT NOT NULL,
  conversation TEXT NOT NULL,
  PRIMARY KEY(room_id,viewer_id,conversation),
  FOREIGN KEY(room_id,conversation,viewer_id) REFERENCES chat_group_members(room_id,conversation,member_id) ON DELETE CASCADE
);
"#;
pub(crate) fn available(db:&Connection)->rusqlite::Result<(bool,bool)>{
    let exists=|name:&str|db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1)",[name],|r|r.get::<_,bool>(0));
    let base=exists("personal_chat_unread")?;let group=exists("personal_group_unread")?;
    if group&&(!base||!crate::chat_groups::schema_available(db)?){return Err(rusqlite::Error::InvalidQuery)}
    Ok((base,group))
}
pub(crate) fn verify_schema(db:&Connection)->rusqlite::Result<(bool,bool)>{
    let flags=available(db)?;
    if !flags.0{return Ok(flags)}
    let reference=Connection::open_in_memory()?;
    reference.execute_batch(BASE_SCHEMA)?;reference.execute_batch(GROUP_SCHEMA)?;
    let q="SELECT type,sql FROM sqlite_schema WHERE name=?1";
    for (has,name) in [(flags.0,"personal_chat_unread"),(flags.1,"personal_group_unread")] {
        if !has{continue}
        let expected:(String,String)=reference.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let actual:(String,String)=db.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
        if actual!=expected{return Err(rusqlite::Error::InvalidQuery)}
    }
    if flags.1&&!crate::chat_groups::verify_schema(db)?{return Err(rusqlite::Error::InvalidQuery)}
    Ok(flags)
}
pub(crate) fn supported(kind:&str)->bool{matches!(kind,"owner"|"guest")&&!cfg!(feature="sqlite-sqlcipher")}
fn key<'a>(viewer:&'a str,conv:&'a str)->AResult<(&'static str,&'static str,&'a str)>{
    if crate::chat_groups::is_group(conv){return Ok(("personal_group_unread","conversation",conv))}
    let peer=if conv=="room"{viewer}else{
        let (a,b)=conv.strip_prefix("dm:").and_then(|s|s.split_once('|')).ok_or_else(||bad("Use an exact conversation ID."))?;
        if a==viewer{b}else if b==viewer{a}else{return Err(forbidden("Only your own conversations can be marked unread."))}
    };
    Ok(("personal_chat_unread","peer_id",peer))
}
pub(crate) fn present(db:&Connection,room:&str,viewer:&str,conv:&str,flags:(bool,bool))->AResult<bool>{
    let group=crate::chat_groups::is_group(conv);
    if !(if group{flags.1}else{flags.0}){return Ok(false)}
    let (table,column,k)=key(viewer,conv)?;
    db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE room_id=?1 AND viewer_id=?2 AND {column}=?3)"),params![room,viewer,k],|r|r.get::<_,bool>(0)).map_err(db_err)
}
impl Engine {
    // The room/groups projection is bounded by the existing group membership
    // cap. DM filtering is performed by the native keyset query, not by sending
    // an unbounded marked_unread-peer list to the client.
    pub(crate) fn personal_unread_projection(&self,room:&str,viewer:&str,mode:&str)->AResult<Value>{
        let actor=self.ensure_member(room,viewer)?;let enabled=supported(&actor.kind);
        let flags=if enabled{available(&self.conn).map_err(db_err)?}else{(false,false)};
        let room_marked_unread=present(&self.conn,room,viewer,"room",flags)?;
        let marked_groups:Vec<String>=if flags.1 {
            let mut q=self.conn.prepare("SELECT a.conversation FROM personal_group_unread a
              JOIN chat_group_members gm ON gm.room_id=a.room_id AND gm.conversation=a.conversation AND gm.member_id=a.viewer_id
              JOIN chat_groups g ON g.room_id=gm.room_id AND g.conversation=gm.conversation
              WHERE a.room_id=?1 AND a.viewer_id=?2 ORDER BY a.conversation").map_err(db_err)?;
            let vals=q.query_map(params![room,viewer],|r|r.get(0)).map_err(db_err)?;
            vals.collect::<rusqlite::Result<_>>().map_err(db_err)?
        }else{Vec::new()};
        Ok(json!({"room_id":room,"viewer_id":viewer,"available":enabled,"mode":mode,"room_marked_unread":room_marked_unread,"marked_group_ids":marked_groups}))
    }
    // Only the already-authorized bounded personal pin projection is annotated
    // in the new opt-in view. Earlier pin and ordinary JSON remain exact.
    pub(crate) fn annotate_personal_pin_unread(&self,room:&str,viewer:&str,pins:&mut Value)->AResult<()> {
        let actor=self.ensure_member(room,viewer)?;
        let flags=if supported(&actor.kind){available(&self.conn).map_err(db_err)?}else{(false,false)};
        if let Some(items)=pins["items"].as_array_mut(){
            for row in items{
                let conv=row["id"].as_str().ok_or_else(||bad("Invalid personal pin projection."))?;
                row["marked_unread"]=json!(present(&self.conn,room,viewer,conv,flags)?);
            }
        }
        Ok(())
    }
    fn personal_unread_current(&self,room:&str,viewer:&str,conv:&str)->AResult<Value>{
        let actor=self.ensure_member(room,viewer)?;let enabled=supported(&actor.kind);
        if conv.is_empty()||conv.len()>256||self.validate_conversation(room,viewer,conv,None)?!=conv{return Err(bad("Use an exact conversation ID."))}
        let flags=if enabled{available(&self.conn).map_err(db_err)?}else{(false,false)};
        Ok(json!({"room_id":room,"viewer_id":viewer,"available":enabled,"conversation":conv,"marked_unread":present(&self.conn,room,viewer,conv,flags)?}))
    }
    pub(crate) fn personal_chat_unread(&self,room:&str,viewer:&str,conv:&str)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        let out=self.personal_unread_current(room,viewer,conv)?;tx.commit().map_err(db_err)?;Ok(out)
    }
    pub(crate) fn set_personal_chat_unread(&self,room:&str,viewer:&str,body:&Value)->AResult<Value>{
        let fields=body.as_object().ok_or_else(||bad("Supply conversation and marked_unread."))?;
        if fields.len()!=2||fields.keys().any(|k|!matches!(k.as_str(),"conversation"|"marked_unread")){return Err(bad("Supply only conversation and marked_unread."))}
        let conv=body["conversation"].as_str().filter(|s|!s.is_empty()&&s.len()<=256).ok_or_else(||bad("Use an exact conversation ID."))?;
        let marked_unread=body["marked_unread"].as_bool().ok_or_else(||bad("marked_unread must be true or false."))?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let actor=self.ensure_member(room,viewer)?;
        if !supported(&actor.kind){return Err(forbidden("Personal unread reminders are unavailable for this account or storage profile."))}
        if self.validate_conversation(room,viewer,conv,None)?!=conv{return Err(bad("Use an exact conversation ID."))}
        let flags=verify_schema(&tx).map_err(db_err)?;
        let exists=present(&tx,room,viewer,conv,flags)?;
        let (table,column,k)=key(viewer,conv)?;
        if marked_unread&&!exists {
            if !flags.0{tx.execute_batch(BASE_SCHEMA).map_err(db_err)?;}
            if crate::chat_groups::is_group(conv)&&!flags.1{tx.execute_batch(GROUP_SCHEMA).map_err(db_err)?;}
            tx.execute(&format!("INSERT INTO {table}(room_id,viewer_id,{column}) VALUES(?1,?2,?3)"),params![room,viewer,k]).map_err(db_err)?;
        }else if !marked_unread&&exists{
            tx.execute(&format!("DELETE FROM {table} WHERE room_id=?1 AND viewer_id=?2 AND {column}=?3"),params![room,viewer,k]).map_err(db_err)?;
        }
        let out=self.personal_unread_current(room,viewer,conv)?;tx.commit().map_err(db_err)?;Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_unread_marker_filter_and_actual_cursor_independent(){
        let e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Unread","UTC","Owner").unwrap();
        let (a,_)=e.add_human_guest(&room.id,&owner.id,"A","").unwrap();
        let (b,_)=e.add_human_guest(&room.id,&owner.id,"B","").unwrap();
        let (c,_)=e.add_human_guest(&room.id,&owner.id,"C","").unwrap();
        let (d,_)=e.add_human_guest(&room.id,&owner.id,"D","").unwrap();
        let dm=|peer:&str|e.validate_conversation(&room.id,&owner.id,"",Some(peer)).unwrap();
        let (ac,bc,cc,dc)=(dm(&a.id),dm(&b.id),dm(&c.id),dm(&d.id));
        e.post_message(&room.id,&a.id,&json!({"conversation":ac,"text":"older incoming"})).unwrap();
        e.post_message(&room.id,&owner.id,&json!({"conversation":bc,"text":"newer own"})).unwrap();
        let set=|viewer:&str,conv:&str,marked_unread:bool|e.set_personal_chat_unread(&room.id,viewer,&json!({"conversation":conv,"marked_unread":marked_unread}));
        let list=|mode:&str,filter:&str,limit:i64,cursor:Option<&str>|e.conversations_personal_filtered(&room.id,&owner.id,limit,cursor,true,Some(mode),Some(filter));
        assert_eq!(available(&e.conn).unwrap(),(false,false));
        let legacy=e.conversations(&room.id,&owner.id,1,None).unwrap();
        assert_eq!(legacy["items"][0]["id"],bc);
        assert_eq!(list("active","unread",1,None).unwrap()["items"][0]["id"],ac);
        assert_eq!(available(&e.conn).unwrap(),(false,false));
        let unread=e.unread_for(&room.id,&owner.id,&ac).unwrap();
        assert!(set(&owner.id,&ac,true).is_ok());assert!(set(&owner.id,&ac,false).is_ok());
        assert_eq!(e.unread_for(&room.id,&owner.id,&ac).unwrap(),unread);
        for id in [&bc,&cc,&dc]{assert!(set(&owner.id,id,true).is_ok());}
        assert_eq!(e.conversations(&room.id,&owner.id,1,None).unwrap(),legacy);
        assert!(!e.personal_chat_unread(&room.id,&b.id,&bc).unwrap()["marked_unread"].as_bool().unwrap());
        let first=list("active","unread",1,None).unwrap();assert_eq!(first["items"][0]["id"],bc);assert_eq!(first["items"][0]["unread"],0);assert_eq!(first["items"][0]["marked_unread"],true);
        let cursor=first["next_cursor"].as_str().unwrap();assert!(list("active","all",1,Some(cursor)).is_err());
        let second=list("active","unread",1,Some(cursor)).unwrap();assert_eq!(second["items"][0]["id"],ac);assert_eq!(second["items"][0]["unread"],1);
        let cursor=second["next_cursor"].as_str().unwrap();let third=list("active","unread",1,Some(cursor)).unwrap();assert!(third["items"][0]["last_message"].is_null());
        let cursor=third["next_cursor"].as_str().unwrap();assert!(cursor.starts_with("vmu:0:"));let fourth=list("active","unread",1,Some(cursor)).unwrap();assert!(fourth["items"][0]["last_message"].is_null());assert_ne!(third["items"][0]["id"],fourth["items"][0]["id"]);
        e.set_personal_chat_archive(&room.id,&owner.id,&json!({"conversation":cc,"archived":true})).unwrap();
        assert_eq!(list("archived","unread",10,None).unwrap()["items"][0]["id"],cc);
        assert!(!list("active","unread",10,None).unwrap()["items"].as_array().unwrap().iter().any(|r|r["id"]==cc));
        let group=e.create_chat_group(&room.id,&owner.id,&json!({"kind":"group","title":"Shared","member_ids":[a.id]})).unwrap()["group"]["id"].as_str().unwrap().to_string();
        assert!(set(&a.id,&group,true).is_ok());assert_eq!(verify_schema(&e.conn).unwrap(),(true,true));e.remove_chat_group_member(&room.id,&owner.id,&group,&a.id).unwrap();assert!(set(&a.id,&group,false).is_err());e.add_chat_group_members(&room.id,&owner.id,&group,&json!({"member_ids":[a.id]})).unwrap();assert_eq!(e.personal_chat_unread(&room.id,&a.id,&group).unwrap()["marked_unread"],false);
    }
    #[test]
    fn malformed_optional_unread_inventory_refused_before_stock_initialization(){
        let db=Connection::open_in_memory().unwrap();db.execute_batch(crate::db::SCHEMA).unwrap();db.execute_batch("CREATE TABLE personal_chat_unread (room_id TEXT)").unwrap();assert!(crate::db::initialize_stock_schema(&db).is_err());assert_eq!(db.query_row("SELECT sql FROM sqlite_schema WHERE name='personal_chat_unread'",[],|r|r.get::<_,String>(0)).unwrap(),"CREATE TABLE personal_chat_unread (room_id TEXT)");
    }
}
