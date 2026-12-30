// Personal control of new direct messages, not a room moderation role.
// Two participants share a neutral send refusal if either chooses to block.
// Existing history and group visibility/notifications remain unchanged.
use crate::engine::{bad, conflict, db_err, forbidden, AResult, Engine};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use serde_json::{json,Value};

pub(crate) const REFUSAL:&str="New direct messages are unavailable in this conversation.";
const SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS personal_dm_blocks (
 room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
 conversation TEXT NOT NULL,
 viewer_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
 peer_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
 CHECK(viewer_id<>peer_id AND conversation=CASE WHEN viewer_id<peer_id THEN 'dm:'||viewer_id||'|'||peer_id ELSE 'dm:'||peer_id||'|'||viewer_id END),
 PRIMARY KEY(room_id,conversation,viewer_id)
);
CREATE TRIGGER IF NOT EXISTS personal_dm_blocks_no_new_messages
 BEFORE INSERT ON messages
 WHEN NEW.conversation LIKE 'dm:%' AND EXISTS(
  SELECT 1 FROM personal_dm_blocks b WHERE b.room_id=NEW.room_id AND b.conversation=NEW.conversation
 )
 BEGIN SELECT RAISE(ABORT,'New direct messages are unavailable in this conversation.'); END;
"#;
pub(crate) fn supported(kind:&str)->bool{matches!(kind,"owner"|"guest")&&!cfg!(feature="sqlite-sqlcipher")}
pub(crate) fn available(db:&Connection)->rusqlite::Result<bool>{
 let n:i64=db.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN ('personal_dm_blocks','personal_dm_blocks_no_new_messages')",[],|r|r.get(0))?;
 match n{0=>Ok(false),2=>Ok(true),_=>Err(rusqlite::Error::InvalidQuery)}
}
pub(crate) fn verify_schema(db:&Connection)->rusqlite::Result<bool>{
 if !available(db)?{return Ok(false)}
 let reference=Connection::open_in_memory()?;
 reference.execute_batch("CREATE TABLE messages(room_id TEXT,conversation TEXT);")?;
 reference.execute_batch(SCHEMA)?;
 let q="SELECT type,sql FROM sqlite_schema WHERE name=?1";
 for name in ["personal_dm_blocks","personal_dm_blocks_no_new_messages"]{
  let expected:(String,String)=reference.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
  let actual:(String,String)=db.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
  if actual!=expected{return Err(rusqlite::Error::InvalidQuery)}
 }
 Ok(true)
}
impl Engine{
 fn dm_block_peer(&self,room:&str,viewer:&str,conv:&str)->AResult<crate::engine::Member>{
  let actor=self.ensure_member(room,viewer)?;
  if !supported(&actor.kind){return Err(forbidden("Personal direct-message blocking is unavailable for this account or storage profile."))}
  if !conv.starts_with("dm:")||conv.len()>256||self.validate_conversation(room,viewer,conv,None)?!=conv{return Err(bad("Use an exact current direct conversation."))}
  let (a,b)=conv.strip_prefix("dm:").and_then(|s|s.split_once('|')).ok_or_else(||bad("Use an exact current direct conversation."))?;
  self.ensure_member(room,if a==viewer{b}else{a})
 }
 fn dm_block_status(&self,room:&str,viewer:&str,conv:&str,peer:&crate::engine::Member,exists:bool)->AResult<Value>{
  let blocked=exists&&self.conn.query_row("SELECT EXISTS(SELECT 1 FROM personal_dm_blocks WHERE room_id=?1 AND conversation=?2 AND viewer_id=?3 AND peer_id=?4)",params![room,conv,viewer,peer.id],|r|r.get::<_,bool>(0)).map_err(db_err)?;
  Ok(json!({"room_id":room,"viewer_id":viewer,"conversation":conv,"blocked":blocked,"peer":{"id":peer.id,"name":peer.name,"kind":peer.kind,"app":peer.app}}))
 }
 pub(crate) fn personal_dm_block(&self,room:&str,viewer:&str,conv:&str)->AResult<Value>{
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
  let peer=self.dm_block_peer(room,viewer,conv)?;
  let out=self.dm_block_status(room,viewer,conv,&peer,available(&tx).map_err(db_err)?)?;
  tx.commit().map_err(db_err)?;Ok(out)
 }
 pub(crate) fn set_personal_dm_block(&self,room:&str,viewer:&str,body:&Value)->AResult<Value>{
  let o=body.as_object().ok_or_else(||bad("Review a direct contact and choose block or unblock."))?;
  if o.len()!=3||o.keys().any(|k|!matches!(k.as_str(),"conversation"|"blocked"|"expected_peer_name")){return Err(bad("Supply only the current direct conversation, peer name and desired block state."))}
  let conv=body["conversation"].as_str().ok_or_else(||bad("Use an exact direct conversation."))?;
  let blocked=body["blocked"].as_bool().ok_or_else(||bad("blocked must be true or false."))?;
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
  let peer=self.dm_block_peer(room,viewer,conv)?;
  if body["expected_peer_name"].as_str()!=Some(peer.name.as_str()){return Err(conflict("The contact changed. Review the current contact again."))}
  let had=verify_schema(&tx).map_err(db_err)?;
  if blocked{
   if !had{tx.execute_batch(SCHEMA).map_err(db_err)?;}
   tx.execute("INSERT OR IGNORE INTO personal_dm_blocks(room_id,conversation,viewer_id,peer_id) VALUES(?1,?2,?3,?4)",params![room,conv,viewer,peer.id]).map_err(db_err)?;
  }else if had{
   tx.execute("DELETE FROM personal_dm_blocks WHERE room_id=?1 AND conversation=?2 AND viewer_id=?3 AND peer_id=?4",params![room,conv,viewer,peer.id]).map_err(db_err)?;
  }
  let out=self.dm_block_status(room,viewer,conv,&peer,had||blocked)?;
  tx.commit().map_err(db_err)?;Ok(out)
 }
 // Explicit neutral check inside current send transactions. The persistent
 // INSERT guard independently covers legacy writers and every new DM row.
 pub(crate) fn require_new_direct_message(&self,room:&str,conv:&str)->AResult<()>{
  if !conv.starts_with("dm:")||cfg!(feature="sqlite-sqlcipher"){return Ok(())}
  if available(&self.conn).map_err(db_err)?&&self.conn.query_row("SELECT EXISTS(SELECT 1 FROM personal_dm_blocks WHERE room_id=?1 AND conversation=?2)",params![room,conv],|r|r.get::<_,bool>(0)).map_err(db_err)?{return Err(conflict(REFUSAL))}
  Ok(())
 }
}

#[cfg(all(test,not(feature="sqlite-sqlcipher")))]
mod tests{
 use super::*;
 #[test]
 fn own_pair_block_trigger_neutral_and_fail_closed_partial_schema(){
  let e=Engine::new(":memory:",0).unwrap();
  let (room,owner)=e.create_room(None,"Block fixture","UTC","Owner").unwrap();
  let (peer,_)=e.add_human_guest(&room.id,&owner.id,"Peer","").unwrap();
  let (other,_)=e.add_human_guest(&room.id,&owner.id,"Other","").unwrap();
  let conv=e.validate_conversation(&room.id,&owner.id,"",Some(&peer.id)).unwrap();
  let set=|viewer:&str,who:&str,blocked:bool|e.set_personal_dm_block(&room.id,viewer,&json!({"conversation":conv,"blocked":blocked,"expected_peer_name":who}));
  assert_eq!(e.personal_dm_block(&room.id,&owner.id,&conv).unwrap()["blocked"],false);
  assert!(!available(&e.conn).unwrap());
  assert_eq!(set(&owner.id,"Peer",false).unwrap()["blocked"],false);
  assert!(!available(&e.conn).unwrap());
  assert_eq!(set(&owner.id,"Peer",true).unwrap()["blocked"],true);
  assert_eq!(e.personal_dm_block(&room.id,&peer.id,&conv).unwrap()["blocked"],false);
  assert!(e.personal_dm_block(&room.id,&other.id,&conv).is_err());
  assert!(verify_schema(&e.conn).unwrap());
  // Raw legacy insert path, independent of the current application guard.
  for id in [&owner.id,&peer.id]{
   let raw=e.conn.execute("INSERT INTO messages(room_id,conversation,author_id,author_name,text,kind,created_at) VALUES(?1,?2,?3,'Fixture','blocked','dm',?4)",params![room.id,conv,id,e.now_iso()]);
   assert!(raw.unwrap_err().to_string().contains(REFUSAL));
  }
  assert_eq!(set(&peer.id,"Owner",true).unwrap()["blocked"],true);
  assert_eq!(set(&owner.id,"Peer",false).unwrap()["blocked"],false);
  assert!(e.post_message(&room.id,&owner.id,&json!({"conversation":conv,"text":"blocked"})).is_err());
  assert_eq!(set(&peer.id,"Owner",false).unwrap()["blocked"],false);
  assert!(e.post_message(&room.id,&owner.id,&json!({"conversation":conv,"text":"allowed"})).is_ok());
  set(&owner.id,"Peer",true).unwrap();
  e.conn.execute_batch("DROP TRIGGER personal_dm_blocks_no_new_messages").unwrap();
  assert!(verify_schema(&e.conn).is_err());
  assert!(crate::db::initialize_stock_schema(&e.conn).is_err());
  assert!(e.post_message(&room.id,&owner.id,&json!({"conversation":conv,"text":"must fail closed"})).is_err());
 }
}
