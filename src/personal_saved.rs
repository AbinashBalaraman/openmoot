// Private references to current messages, never copies. Stock-only lazy
// tables. Current group membership and direct peer FK enforce revoke lifetime
// even in the supported previous stock writer; soft-delete triggers erase
// exact saved refs without modifying shared messages.
use crate::engine::{bad,db_err,forbidden,not_found,AResult,Engine};
use rusqlite::{params,Connection,OptionalExtension,Transaction,TransactionBehavior};
use serde_json::{json,Value};

const BASE_SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS personal_saved_messages (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  viewer_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  peer_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  saved_order INTEGER NOT NULL CHECK(saved_order>0),
  PRIMARY KEY(room_id,viewer_id,message_id)
);
CREATE INDEX IF NOT EXISTS idx_personal_saved_message ON personal_saved_messages(message_id);
CREATE TRIGGER IF NOT EXISTS personal_saved_on_delete AFTER UPDATE OF deleted_at ON messages
WHEN NEW.deleted_at IS NOT NULL
BEGIN
  DELETE FROM personal_saved_messages WHERE message_id=NEW.id;
END;
"#;
const GROUP_SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS personal_group_saved_messages (
  room_id TEXT NOT NULL,
  viewer_id TEXT NOT NULL,
  conversation TEXT NOT NULL,
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  saved_order INTEGER NOT NULL CHECK(saved_order>0),
  PRIMARY KEY(room_id,viewer_id,message_id),
  FOREIGN KEY(room_id,conversation,viewer_id) REFERENCES chat_group_members(room_id,conversation,member_id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_personal_group_saved_message ON personal_group_saved_messages(message_id);
CREATE TRIGGER IF NOT EXISTS personal_group_saved_on_delete AFTER UPDATE OF deleted_at ON messages
WHEN NEW.deleted_at IS NOT NULL
BEGIN
  DELETE FROM personal_group_saved_messages WHERE message_id=NEW.id;
END;
"#;
const BASE_NAMES:[&str;3]=["personal_saved_messages","idx_personal_saved_message","personal_saved_on_delete"];
const GROUP_NAMES:[&str;3]=["personal_group_saved_messages","idx_personal_group_saved_message","personal_group_saved_on_delete"];
fn available(db:&Connection)->rusqlite::Result<(bool,bool)>{
    let inventory=|names:[&str;3]|->rusqlite::Result<bool>{
        let count:i64=db.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN (?1,?2,?3)",names,|r|r.get(0))?;
        match count{0=>Ok(false),3=>Ok(true),_=>Err(rusqlite::Error::InvalidQuery)}
    };
    let flags=(inventory(BASE_NAMES)?,inventory(GROUP_NAMES)?);
    if flags.1&&(!flags.0||!crate::chat_groups::schema_available(db)?){return Err(rusqlite::Error::InvalidQuery)}
    Ok(flags)
}
pub(crate) fn verify_schema(db:&Connection)->rusqlite::Result<(bool,bool)>{
    let flags=available(db)?;
    if !flags.0{return Ok(flags)}
    let reference=Connection::open_in_memory()?;
    reference.execute_batch("CREATE TABLE messages(id INTEGER,deleted_at TEXT);")?;
    reference.execute_batch(BASE_SCHEMA)?;reference.execute_batch(GROUP_SCHEMA)?;
    let q="SELECT type,sql FROM sqlite_schema WHERE name=?1";
    for (has,names) in [(flags.0,BASE_NAMES),(flags.1,GROUP_NAMES)]{
        if !has{continue}
        for name in names {
            let expected:(String,String)=reference.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
            let actual:(String,String)=db.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
            if actual!=expected{return Err(rusqlite::Error::InvalidQuery)}
        }
    }
    if flags.1&&!crate::chat_groups::verify_schema(db)?{return Err(rusqlite::Error::InvalidQuery)}
    Ok(flags)
}
pub(crate) fn supported(kind:&str)->bool{matches!(kind,"owner"|"guest")&&!cfg!(feature="sqlite-sqlcipher")}
fn key<'a>(viewer:&'a str,conv:&'a str)->AResult<(&'static str,&'static str,&'a str)>{
    if crate::chat_groups::is_group(conv){return Ok(("personal_group_saved_messages","conversation",conv))}
    let peer=if conv=="room"{viewer}else{
        let (a,b)=conv.strip_prefix("dm:").and_then(|s|s.split_once('|')).ok_or_else(||bad("Use an exact conversation ID."))?;
        if a==viewer{b}else if b==viewer{a}else{return Err(forbidden("You can only save your own conversation messages."))}
    };
    Ok(("personal_saved_messages","peer_id",peer))
}
fn present(db:&Connection,room:&str,viewer:&str,conv:&str,id:i64,flags:(bool,bool))->AResult<bool>{
    let group=crate::chat_groups::is_group(conv);
    if !(if group{flags.1}else{flags.0}){return Ok(false)}
    let (table,column,k)=key(viewer,conv)?;
    db.query_row(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE room_id=?1 AND viewer_id=?2 AND {column}=?3 AND message_id=?4)"),params![room,viewer,k,id],|r|r.get::<_,bool>(0)).map_err(db_err)
}
const BASE_PAGE:&str="SELECT s.message_id,s.saved_order,m.conversation,m.author_name,substr(m.text,1,160) preview,m.kind message_kind,m.created_at,
 CASE WHEN s.peer_id=s.viewer_id THEN r.name ELSE p.name END title,CASE WHEN s.peer_id=s.viewer_id THEN 'room' ELSE 'dm' END kind,
 CASE WHEN s.peer_id=s.viewer_id THEN NULL ELSE s.peer_id END peer_id
 FROM personal_saved_messages s JOIN messages m ON m.id=s.message_id AND m.room_id=s.room_id AND m.deleted_at IS NULL
 JOIN members p ON p.id=s.peer_id AND p.room_id=s.room_id JOIN rooms r ON r.id=s.room_id
 WHERE s.room_id=?1 AND s.viewer_id=?2 AND m.conversation=CASE WHEN s.peer_id=s.viewer_id THEN 'room' WHEN s.peer_id<s.viewer_id THEN 'dm:'||s.peer_id||'|'||s.viewer_id ELSE 'dm:'||s.viewer_id||'|'||s.peer_id END";
const GROUP_PAGE:&str="SELECT s.message_id,s.saved_order,m.conversation,m.author_name,substr(m.text,1,160),m.kind,m.created_at,g.title,g.kind,NULL
 FROM personal_group_saved_messages s JOIN messages m ON m.id=s.message_id AND m.room_id=s.room_id AND m.conversation=s.conversation AND m.deleted_at IS NULL
 JOIN chat_group_members gm ON gm.room_id=s.room_id AND gm.conversation=s.conversation AND gm.member_id=s.viewer_id
 JOIN chat_groups g ON g.room_id=gm.room_id AND g.conversation=gm.conversation
 WHERE s.room_id=?1 AND s.viewer_id=?2";
fn parse_cursor(cursor:&str)->AResult<(i64,i64)>{
    let (a,b)=cursor.strip_prefix("v1:").and_then(|s|s.split_once(':')).ok_or_else(||bad("Invalid saved message cursor."))?;
    let n=|s:&str|s.parse::<i64>().ok().filter(|v|*v>0).ok_or_else(||bad("Invalid saved message cursor."));
    Ok((n(a)?,n(b)?))
}
impl Engine {
    pub(crate) fn annotate_personal_saved(&self,room:&str,viewer:&str,conv:&str,messages:&mut [Value])->AResult<bool>{
        let actor=self.ensure_member(room,viewer)?;let enabled=supported(&actor.kind);
        let flags=if enabled{available(&self.conn).map_err(db_err)?}else{(false,false)};
        for msg in messages{
            let id=msg["id"].as_i64().ok_or_else(||bad("Invalid authorized message."))?;
            msg["saved_by_me"]=json!(msg["deleted_at"].is_null()&&present(&self.conn,room,viewer,conv,id,flags)?);
        }
        Ok(enabled)
    }
    fn saved_current(&self,room:&str,viewer:&str,id:i64,conv:&str)->AResult<Value>{
        let actor=self.ensure_member(room,viewer)?;
        if id<=0||conv.is_empty()||conv.len()>256{return Err(bad("Use one exact message and conversation."))}
        let row=self.visible_message_row(room,viewer,id)?;
        if row.conversation!=conv||row.deleted_at.is_some(){return Err(not_found("That message is no longer available."))}
        let enabled=supported(&actor.kind);
        let flags=if enabled{available(&self.conn).map_err(db_err)?}else{(false,false)};
        Ok(json!({"room_id":room,"viewer_id":viewer,"available":enabled,"conversation":conv,"id":id,"saved":present(&self.conn,room,viewer,conv,id,flags)?}))
    }
    pub(crate) fn personal_saved(&self,room:&str,viewer:&str,id:i64,conv:&str)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        let result=self.saved_current(room,viewer,id,conv)?;tx.commit().map_err(db_err)?;Ok(result)
    }
    pub(crate) fn set_personal_saved(&self,room:&str,viewer:&str,id:i64,body:&Value)->AResult<Value>{
        let fields=body.as_object().ok_or_else(||bad("Supply conversation and saved."))?;
        if fields.len()!=2||fields.keys().any(|k|!matches!(k.as_str(),"conversation"|"saved")){return Err(bad("Supply only conversation and saved."))}
        let conv=body["conversation"].as_str().filter(|s|!s.is_empty()&&s.len()<=256).ok_or_else(||bad("Use an exact conversation ID."))?;
        let saved=body["saved"].as_bool().ok_or_else(||bad("saved must be true or false."))?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let actor=self.ensure_member(room,viewer)?;
        if !supported(&actor.kind){return Err(forbidden("Saved messages are unavailable for this account or storage profile."))}
        self.saved_current(room,viewer,id,conv)?;
        let flags=verify_schema(&tx).map_err(db_err)?;
        let exists=present(&tx,room,viewer,conv,id,flags)?;
        let group=crate::chat_groups::is_group(conv);
        let (table,column,k)=key(viewer,conv)?;
        if saved&&!exists{
            if !flags.0{tx.execute_batch(BASE_SCHEMA).map_err(db_err)?;}
            if group&&!flags.1{tx.execute_batch(GROUP_SCHEMA).map_err(db_err)?;}
            let mut largest:i64=tx.query_row("SELECT coalesce(max(saved_order),0) FROM personal_saved_messages WHERE room_id=?1 AND viewer_id=?2",params![room,viewer],|r|r.get(0)).map_err(db_err)?;
            if flags.1||group{let n:i64=tx.query_row("SELECT coalesce(max(saved_order),0) FROM personal_group_saved_messages WHERE room_id=?1 AND viewer_id=?2",params![room,viewer],|r|r.get(0)).map_err(db_err)?;largest=largest.max(n);}
            let rank=largest.checked_add(1).ok_or_else(||bad("Saved messages need recovery."))?;
            tx.execute(&format!("INSERT INTO {table}(room_id,viewer_id,{column},message_id,saved_order) VALUES(?1,?2,?3,?4,?5)"),params![room,viewer,k,id,rank]).map_err(db_err)?;
        }else if !saved&&exists{
            tx.execute(&format!("DELETE FROM {table} WHERE room_id=?1 AND viewer_id=?2 AND {column}=?3 AND message_id=?4"),params![room,viewer,k,id]).map_err(db_err)?;
        }
        let result=self.saved_current(room,viewer,id,conv)?;tx.commit().map_err(db_err)?;Ok(result)
    }
    pub(crate) fn personal_saved_page(&self,room:&str,viewer:&str,limit:i64,before:Option<&str>)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        let actor=self.ensure_member(room,viewer)?;let enabled=supported(&actor.kind);let flags=if enabled{available(&tx).map_err(db_err)?}else{(false,false)};
        let bound=before.map(parse_cursor).transpose()?;let limit=limit.clamp(1,100);
        let mut rows:Vec<(i64,i64,Value)>=if flags.0{
            let union=if flags.1{format!("{BASE_PAGE} UNION ALL {GROUP_PAGE}")}else{BASE_PAGE.to_string()};
            let mut st=tx.prepare(&format!("WITH current AS ({union}) SELECT * FROM current WHERE (?3 IS NULL OR saved_order<?3 OR (saved_order=?3 AND message_id<?4)) ORDER BY saved_order DESC,message_id DESC LIMIT ?5")).map_err(db_err)?;
            let vals=st.query_map(params![room,viewer,bound.map(|x|x.0),bound.map(|x|x.1),limit+1],|r|{
                let id:i64=r.get(0)?;let rank:i64=r.get(1)?;
                Ok((id,rank,json!({"id":id,"conversation":r.get::<_,String>(2)?,"author":r.get::<_,String>(3)?,"preview":r.get::<_,String>(4)?,"message_kind":r.get::<_,String>(5)?,"created_at":r.get::<_,String>(6)?,"title":r.get::<_,String>(7)?,"kind":r.get::<_,String>(8)?,"peer_id":r.get::<_,Option<String>>(9)?})))
            }).map_err(db_err)?;
            vals.collect::<rusqlite::Result<_>>().map_err(db_err)?
        }else{Vec::new()};
        let next=if rows.len()>limit as usize{rows.pop();rows.last().map(|(id,rank,_)|format!("v1:{rank}:{id}"))}else{None};
        let mut items:Vec<_>=rows.into_iter().map(|(_,_,r)|r).collect();
        // Only exact authorized bounded row metadata, never file bytes or
        // generated voice attachment names. No absent sidecar is activated.
        if items.iter().any(|r|r["message_kind"]=="attachment")&&crate::chat_attachments::schema_available(&tx).map_err(db_err)?{
            let voices=crate::voice_notes::schema_available(&tx).map_err(db_err)?;
            for row in &mut items{
                if row["message_kind"]!="attachment"{continue}
                let id=row["id"].as_i64().unwrap_or(0);let conv=row["conversation"].as_str().unwrap_or("");
                let name:Option<String>=tx.query_row("SELECT name FROM chat_attachments WHERE room_id=?1 AND conversation=?2 AND message_id=?3",params![room,conv,id],|r|r.get(0)).optional().map_err(db_err)?;
                if let Some(name)=name{
                    let voice=voices&&tx.query_row("SELECT EXISTS(SELECT 1 FROM chat_voice_notes WHERE message_id=?1)",[id],|r|r.get::<_,bool>(0)).map_err(db_err)?;
                    row["attachment_name"]=json!(if voice{"Voice message".to_string()}else{name});
                }
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(json!({"room_id":room,"viewer_id":viewer,"available":enabled,"items":items,"next_before":next}))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_private_references_and_lifecycle(){
        let e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Saved","UTC","Owner").unwrap();
        let (a,_)=e.add_human_guest(&room.id,&owner.id,"A","").unwrap();
        let (b,_)=e.add_human_guest(&room.id,&owner.id,"B","").unwrap();
        let agent=e.add_member(&room.id,"Agent","agent","","","",None).unwrap();
        let dm=e.validate_conversation(&room.id,&a.id,"",Some(&b.id)).unwrap();
        let room_id=e.post_message(&room.id,&owner.id,&json!({"conversation":"room","text":"shared"})).unwrap()["id"].as_i64().unwrap();
        let dm_id=e.post_message(&room.id,&b.id,&json!({"conversation":dm,"text":"private"})).unwrap()["id"].as_i64().unwrap();
        let set=|viewer:&str,conv:&str,id:i64,saved:bool|e.set_personal_saved(&room.id,viewer,id,&json!({"conversation":conv,"saved":saved}));
        assert_eq!(available(&e.conn).unwrap(),(false,false));
        assert_eq!(e.personal_saved_page(&room.id,&a.id,10,None).unwrap()["items"],json!([]));
        assert_eq!(available(&e.conn).unwrap(),(false,false));
        assert!(set(&a.id,"room",room_id,false).is_ok());assert_eq!(available(&e.conn).unwrap(),(false,false));
        assert!(set(&agent.id,"room",room_id,true).is_err());assert!(set(&owner.id,&dm,dm_id,true).is_err());assert!(set(&a.id,"room",dm_id,true).is_err());
        assert!(set(&a.id,"room",room_id,true).is_ok());assert!(set(&a.id,&dm,dm_id,true).is_ok());assert_eq!(verify_schema(&e.conn).unwrap(),(true,false));
        let list=e.personal_saved_page(&room.id,&a.id,1,None).unwrap();assert_eq!(list["items"][0]["id"],dm_id);let cursor=list["next_before"].as_str().unwrap();
        assert_eq!(e.personal_saved_page(&room.id,&a.id,1,Some(cursor)).unwrap()["items"][0]["id"],room_id);
        assert!(set(&a.id,"room",room_id,true).is_ok());assert_eq!(e.personal_saved_page(&room.id,&a.id,1,None).unwrap(),list);
        assert_eq!(e.personal_saved_page(&room.id,&b.id,10,None).unwrap()["items"],json!([]));
        let legacy=e.history(&room.id,&a.id,&dm,30,None,None,None,false,None).unwrap();
        assert!(legacy.get("personal_saved_available").is_none());assert!(legacy["messages"][0].get("saved_by_me").is_none());
        let annotated=e.history_with_saved(&room.id,&a.id,&dm,30,None,None,None,false,None,true).unwrap();
        assert_eq!(annotated["messages"][0]["saved_by_me"],true);assert_eq!(annotated["messages"][0]["pinned"],false);
        let group=e.create_chat_group(&room.id,&owner.id,&json!({"kind":"group","title":"Shared","member_ids":[a.id]})).unwrap()["group"]["id"].as_str().unwrap().to_string();
        let gm=e.post_message(&room.id,&owner.id,&json!({"conversation":group,"text":"group message"})).unwrap()["id"].as_i64().unwrap();
        assert!(set(&a.id,&group,gm,true).is_ok());assert_eq!(verify_schema(&e.conn).unwrap(),(true,true));
        e.remove_chat_group_member(&room.id,&owner.id,&group,&a.id).unwrap();e.add_chat_group_members(&room.id,&owner.id,&group,&json!({"member_ids":[a.id]})).unwrap();
        assert_eq!(e.personal_saved(&room.id,&a.id,gm,&group).unwrap()["saved"],false);
        e.delete_message(&room.id,&owner.id,room_id).unwrap();assert_eq!(e.conn.query_row("SELECT count(*) FROM personal_saved_messages WHERE message_id=?1",[room_id],|r|r.get::<_,i64>(0)).unwrap(),0);
        assert!(e.personal_saved(&room.id,&a.id,room_id,"room").is_err());e.remove_member(&room.id,&owner.id,&b.id).unwrap();
        assert_eq!(e.personal_saved_page(&room.id,&a.id,10,None).unwrap()["items"],json!([]));
    }
    #[test]
    fn malformed_optional_saved_trigger_refused(){
        let db=Connection::open_in_memory().unwrap();db.execute_batch(crate::db::SCHEMA).unwrap();db.execute_batch(BASE_SCHEMA).unwrap();
        db.execute_batch("DROP TRIGGER personal_saved_on_delete;CREATE TRIGGER personal_saved_on_delete AFTER UPDATE OF deleted_at ON messages BEGIN SELECT 1; END;").unwrap();
        assert!(crate::db::initialize_stock_schema(&db).is_err());
        assert!(db.query_row("SELECT sql FROM sqlite_schema WHERE name='personal_saved_on_delete'",[],|r|r.get::<_,String>(0)).unwrap().contains("SELECT 1"));
    }
}
