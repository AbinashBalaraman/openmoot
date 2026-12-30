// A deliberate, ordered batch of ordinary text copies. No source body or
// message projection is stored in the separate receipt. Stock-only lazy
// receipt schema; an old writer can read/edit/delete ordinary output messages.
use crate::engine::{bad, conflict, db_err, forbidden, not_found, AResult, Engine};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest,Sha256};

const SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS forward_batch_receipts (
 room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
 viewer_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
 request_id TEXT NOT NULL,
 source_conversation TEXT NOT NULL,
 destination TEXT NOT NULL,
 salt BLOB NOT NULL CHECK(length(salt)=16),
 body_tag BLOB NOT NULL CHECK(length(body_tag)=32),
 output_ids TEXT NOT NULL,
 PRIMARY KEY(room_id,viewer_id,request_id)
);
"#;
// Retain the minimal own intent receipt if its source or output is deleted,
// including a revoked source/destination peer. A nonce can never be reused
// to resurrect a known send. Current ACL is rechecked on every receipt read.
pub(crate) fn verify_schema(db:&Connection)->rusqlite::Result<bool>{
 let actual:Option<(String,String)>=db.query_row("SELECT type,sql FROM sqlite_schema WHERE name='forward_batch_receipts'",[],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
 let Some(actual)=actual else{return Ok(false)};
 let reference=Connection::open_in_memory()?;reference.execute_batch(SCHEMA)?;
 let expected:(String,String)=reference.query_row("SELECT type,sql FROM sqlite_schema WHERE name='forward_batch_receipts'",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
 if actual!=expected{return Err(rusqlite::Error::InvalidQuery)}Ok(true)
}
pub(crate) fn supported(kind:&str)->bool{matches!(kind,"owner"|"guest")&&!cfg!(feature="sqlite-sqlcipher")}
fn request_id(id:&str)->AResult<&str>{
 if id.is_empty()||id.len()>96||!id.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_'|b'.'|b':')){return Err(bad("Use one valid batch request ID."))}Ok(id)
}
fn conv_id(value:&Value)->AResult<&str>{
 value.as_str().filter(|s|s.len()<=256&&(*s=="room"||s.starts_with("dm:"))).ok_or_else(||bad("Choose an exact room or direct conversation."))
}
fn digest(salt:&[u8;16],body:&Value)->[u8;32]{let mut d=Sha256::new();d.update(b"openmoot-forward-batch-v1\0");d.update(salt);d.update(body.to_string().as_bytes());d.finalize().into()}
struct Receipt{source:String,dest:String,salt:[u8;16],tag:[u8;32],outputs:Vec<i64>}
fn stored(db:&Connection,room:&str,viewer:&str,id:&str)->AResult<Option<Receipt>>{
 let r:Option<(String,String,[u8;16],[u8;32],String)>=db.query_row("SELECT source_conversation,destination,salt,body_tag,output_ids FROM forward_batch_receipts WHERE room_id=?1 AND viewer_id=?2 AND request_id=?3",params![room,viewer,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional().map_err(db_err)?;
 r.map(|(source,dest,salt,tag,raw)|{
  let outputs:Vec<i64>=serde_json::from_str(&raw).map_err(|_|bad("Invalid forwarding receipt."))?;
  if !(1..=10).contains(&outputs.len())||outputs.iter().any(|id|*id<=0)||outputs.windows(2).any(|p|p[0]>=p[1]){return Err(bad("Invalid forwarding receipt."))}
  Ok(Receipt{source,dest,salt,tag,outputs})
 }).transpose()
}
impl Engine{
 fn batch_actor(&self,room:&str,viewer:&str)->AResult<crate::engine::Member>{
  let m=self.ensure_member(room,viewer)?;if !supported(&m.kind){return Err(forbidden("Batch forwarding is unavailable for this account or storage profile."))}Ok(m)
 }
 fn batch_scope(&self,room:&str,viewer:&str,conv:&str)->AResult<()> {
  if conv!="room"&&!conv.starts_with("dm:"){return Err(bad("Batch forwarding currently supports room and direct messages only."))}
  if self.validate_conversation(room,viewer,conv,None)?!=conv{return Err(bad("Choose the exact conversation."))}Ok(())
 }
 fn batch_audience_current(&self,room:&str,viewer:&str,dest:&str)->AResult<Value>{
  self.batch_scope(room,viewer,dest)?;
  let r=self.get_room_by_id(room)?.ok_or_else(||not_found("Workspace unavailable."))?;
  let mut people=if dest=="room"{self.list_members(room)?}else{
   let peer=dest.strip_prefix("dm:").and_then(|s|s.split_once('|')).map(|(a,b)|if a==viewer{b}else{a}).ok_or_else(||bad("Choose an exact recipient."))?;
   vec![self.ensure_member(room,peer)?]
  };
  people.retain(|p|p.id!=viewer);people.sort_by(|a,b|a.id.cmp(&b.id));
  let recipients:Vec<Value>=people.into_iter().map(|m|json!({"id":m.id,"name":m.name,"kind":m.kind,"app":m.app})).collect();
  if recipients.is_empty(){return Err(bad("No other recipients are available."))}
  // Public roster names and canonical IDs only. Token binds current confirmed
  // identity and room membership; no authorization is granted by the token.
  let audience=json!(["v1",dest,if dest=="room"{Some(r.name.as_str())}else{None},recipients]);
  let token=Sha256::digest(audience.to_string().as_bytes()).iter().map(|b|format!("{b:02x}")).collect::<String>();
  Ok(json!({"viewer_id":viewer,"destination":dest,"room_name":if dest=="room"{Some(r.name)}else{None},"recipients":recipients,"audience_token":token}))
 }
 pub(crate) fn forward_batch_audience(&self,room:&str,viewer:&str,dest:&str)->AResult<Value>{
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
  self.batch_actor(room,viewer)?;let out=self.batch_audience_current(room,viewer,dest)?;tx.commit().map_err(db_err)?;Ok(out)
 }
 fn batch_receipt_current(&self,room:&str,viewer:&str,id:&str,r:&Receipt)->AResult<Value>{
  // No metadata whatsoever about an old unauthorized recipient or source.
  self.batch_scope(room,viewer,&r.source)?;self.batch_scope(room,viewer,&r.dest)?;
  Ok(json!({"viewer_id":viewer,"request_id":id,"state":"committed","destination":r.dest,"output_ids":r.outputs}))
 }
 pub(crate) fn forward_batch_receipt(&self,room:&str,viewer:&str,id:&str)->AResult<Value>{
  let id=request_id(id)?;let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
  self.batch_actor(room,viewer)?;
  let r=if verify_schema(&tx).map_err(db_err)?{stored(&tx,room,viewer,id)?}else{None};
  let out=match r{Some(r) if r.outputs.len()>=2=>self.batch_receipt_current(room,viewer,id,&r)?,Some(_)=>return Err(conflict("This request is not a text batch.")),None=>json!({"viewer_id":viewer,"request_id":id,"state":"missing"})};
  tx.commit().map_err(db_err)?;Ok(out)
 }
 pub(crate) fn forward_batch(&self,room:&str,viewer:&str,body:&Value)->AResult<Value>{
  let object=body.as_object().ok_or_else(||bad("Confirm the batch and destination."))?;
  if object.len()!=5||object.keys().any(|k|!matches!(k.as_str(),"request_id"|"source_conversation"|"destination"|"audience_token"|"messages")){return Err(bad("Confirm only the selected texts and exact audience."))}
  let id=request_id(body["request_id"].as_str().ok_or_else(||bad("Use one batch request ID."))?)?;
  let source=conv_id(&body["source_conversation"])?;let dest=conv_id(&body["destination"])?;
  if source==dest{return Err(bad("These messages are already in that conversation."))}
  let token=body["audience_token"].as_str().filter(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit())).ok_or_else(||bad("Review the current audience first."))?;
  let items=body["messages"].as_array().filter(|a|(2..=10).contains(&a.len())).ok_or_else(||bad("Select 2–10 ordinary text messages."))?;
  let mut previous=0;
  for item in items{
   let o=item.as_object().filter(|o|o.len()==3&&o.keys().all(|k|matches!(k.as_str(),"id"|"text"|"edited_at"))).ok_or_else(||bad("Confirm each exact message revision."))?;
   let mid=o["id"].as_i64().filter(|mid|*mid>previous).ok_or_else(||bad("Select separate messages in their original order."))?;previous=mid;
   o["text"].as_str().filter(|s|!s.trim().is_empty()&&s.chars().count()<=8000).ok_or_else(||bad("Confirm each ordinary text message."))?;
   if !(o["edited_at"].is_null()||o["edited_at"].as_str().is_some_and(|s|!s.is_empty()&&s.len()<=64)){return Err(bad("Confirm each exact message revision."))}
  }
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
  let member=self.batch_actor(room,viewer)?;
  let available=verify_schema(&tx).map_err(db_err)?;
  // Resolve existing receipts before checking revisions: a subsequent edit or
  // deleting a forwarded message cannot make an earlier successful send new.
  if available{if let Some(r)=stored(&tx,room,viewer,id)?{
   let out=self.batch_receipt_current(room,viewer,id,&r)?;
   if r.outputs.len()<2||r.source!=source||r.dest!=dest||digest(&r.salt,body)!=r.tag{return Err(conflict("This request ID already belongs to a different batch."))}
   tx.commit().map_err(db_err)?;return Ok(out)
  }}
  self.batch_scope(room,viewer,source)?;self.batch_scope(room,viewer,dest)?;
  let audience=self.batch_audience_current(room,viewer,dest)?;
  if audience["audience_token"].as_str()!=Some(token){return Err(conflict("The audience changed. Review the current destination again."))}
  let mut texts=Vec::new();
  for item in items{
   let mid=item["id"].as_i64().unwrap();
   // Resolve only within the already-confirmed current source scope. A
   // hidden, deleted, foreign or mismatched ID has the same response.
   let exact:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE room_id=?1 AND conversation=?2 AND id=?3 AND deleted_at IS NULL)",params![room,source,mid],|r|r.get(0)).map_err(db_err)?;
   if !exact{return Err(not_found("A selected message is no longer available."))}
   let row=self.visible_message_row(room,viewer,mid)?;
   if !matches!(row.kind.as_str(),"chat"|"dm"|"forward"|"message"|"reply")||row.poll_json.is_some(){return Err(bad("Only ordinary message text can be forwarded in a batch."))}
   if item["text"].as_str()!=Some(row.text.as_str())||item["edited_at"]!=json!(row.edited_at){return Err(conflict("A selected message changed. Review the current text again."))}
   texts.push(row.text);
  }
  self.require_new_direct_message(room,dest)?;
  let now=self.now_iso();let mut outputs=Vec::new();
  if !available{tx.execute_batch(SCHEMA).map_err(db_err)?;}
  // No nested transactions, no reply/attachment/project/private Inbox or
  // implicit linked content: same ordinary delivered 'forward' as the single route.
  for text in texts{
   tx.execute("INSERT INTO messages(room_id,conversation,author_id,author_name,text,kind,created_at) VALUES(?1,?2,?3,?4,?5,'forward',?6)",params![room,dest,viewer,member.name,text,now]).map_err(db_err)?;
   outputs.push(tx.last_insert_rowid());
  }
  tx.execute("UPDATE members SET last_seen_at=?1,active_at=?1 WHERE id=?2 AND room_id=?3",params![now,viewer,room]).map_err(db_err)?;
  let salt:[u8;16]=rand::random();let tag=digest(&salt,body);
  tx.execute("INSERT INTO forward_batch_receipts(room_id,viewer_id,request_id,source_conversation,destination,salt,body_tag,output_ids) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![room,viewer,id,source,dest,salt,tag,json!(outputs).to_string()]).map_err(db_err)?;
  let out=json!({"viewer_id":viewer,"request_id":id,"state":"committed","destination":dest,"output_ids":outputs});
  tx.commit().map_err(db_err)?;Ok(out)
 }
 // File forwards share the existing immutable minimal intent receipt table;
 // cardinality one is reserved for the new route, never an old text batch.
 fn file_scopes(&self,room:&str,viewer:&str,source:&str,dest:&str)->AResult<()>{
  if !dest.starts_with("dm:")||source==dest{return Err(bad("Choose a different direct conversation."))}
  self.batch_scope(room,viewer,source)?;self.batch_scope(room,viewer,dest)
 }
 fn file_token(source:&str,id:i64,file:&Value,data:&[u8])->String{
  let hash=format!("{:x}",Sha256::digest(data));
  format!("{:x}",Sha256::digest(json!(["file-forward-v1",source,id,file,hash]).to_string().as_bytes()))
 }
 pub(crate) fn forward_file_review(&self,room:&str,viewer:&str,source:&str,dest:&str,id:i64)->AResult<Value>{
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
  self.batch_actor(room,viewer)?;self.file_scopes(room,viewer,source,dest)?;
  let (file,data)=self.forward_file_source(room,viewer,source,id)?;
  let token=Self::file_token(source,id,&file,&data);
  let audience=self.batch_audience_current(room,viewer,dest)?;
  tx.commit().map_err(db_err)?;
  Ok(json!({"viewer_id":viewer,"source_conversation":source,"file":file,"file_token":token,"audience":audience}))
 }
 pub(crate) fn forward_file_receipt(&self,room:&str,viewer:&str,id:&str)->AResult<Value>{
  let id=request_id(id)?;
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
  self.batch_actor(room,viewer)?;
  let r=if verify_schema(&tx).map_err(db_err)?{stored(&tx,room,viewer,id)?}else{None};
  let out=match r{Some(r) if r.outputs.len()==1=>self.batch_receipt_current(room,viewer,id,&r)?,
   Some(_)=>return Err(conflict("This request is not a file forward.")),
   None=>json!({"viewer_id":viewer,"request_id":id,"state":"missing"})};
  tx.commit().map_err(db_err)?;Ok(out)
 }
 pub(crate) fn forward_file(&self,room:&str,viewer:&str,body:&Value)->AResult<Value>{
  let object=body.as_object().ok_or_else(||bad("Confirm one file and direct recipient."))?;
  if object.len()!=6||object.keys().any(|k|!matches!(k.as_str(),"request_id"|"source_conversation"|"destination"|"audience_token"|"message_id"|"file_token")){return Err(bad("Confirm only the exact file and direct recipient."))}
  let id=request_id(body["request_id"].as_str().ok_or_else(||bad("Use one request ID."))?)?;
  let source=conv_id(&body["source_conversation"])?;let dest=conv_id(&body["destination"])?;
  let mid=body["message_id"].as_i64().filter(|n|*n>0).ok_or_else(||bad("Select one file message."))?;
  for field in ["audience_token","file_token"]{if !body[field].as_str().is_some_and(|s|s.len()==64&&s.bytes().all(|c|c.is_ascii_hexdigit())){return Err(bad("Review the current file and recipient first."))}}
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
  let member=self.batch_actor(room,viewer)?;
  let available=verify_schema(&tx).map_err(db_err)?;
  if available{if let Some(r)=stored(&tx,room,viewer,id)?{
   let out=self.batch_receipt_current(room,viewer,id,&r)?;
   if r.outputs.len()!=1||r.source!=source||r.dest!=dest||digest(&r.salt,body)!=r.tag{return Err(conflict("This request ID already belongs to a different forward."))}
   tx.commit().map_err(db_err)?;return Ok(out)
  }}
  self.file_scopes(room,viewer,source,dest)?;
  let audience=self.batch_audience_current(room,viewer,dest)?;
  if audience["audience_token"]!=body["audience_token"]{return Err(conflict("The audience changed. Review the current destination again."))}
  let (file,data)=self.forward_file_source(room,viewer,source,mid)?;
  if body["file_token"].as_str()!=Some(Self::file_token(source,mid,&file,&data).as_str()){return Err(conflict("The original file changed. Review it again."))}
  if !available{tx.execute_batch(SCHEMA).map_err(db_err)?;}
  self.require_new_direct_message(room,dest)?;
  let output=self.insert_forwarded_file(room,viewer,&member.name,dest,&file,&data)?;
  let outputs=vec![output];let salt:[u8;16]=rand::random();let tag=digest(&salt,body);
  tx.execute("INSERT INTO forward_batch_receipts(room_id,viewer_id,request_id,source_conversation,destination,salt,body_tag,output_ids) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![room,viewer,id,source,dest,salt,tag,json!(outputs).to_string()]).map_err(db_err)?;
  let out=json!({"viewer_id":viewer,"request_id":id,"state":"committed","destination":dest,"output_ids":outputs});
  tx.commit().map_err(db_err)?;Ok(out)
 }

}

#[cfg(all(test,not(feature="sqlite-sqlcipher")))]
mod tests{
 use super::*;
 #[test]
 fn atomic_ordered_receipts_survive_soft_delete_and_reject_changed_intent(){
  let e=Engine::new(":memory:",0).unwrap();
  let (r,owner)=e.create_room(None,"Forward tests","UTC","Owner").unwrap();
  let (peer,_)=e.add_human_guest(&r.id,&owner.id,"Source","").unwrap();
  let (dest,_)=e.add_human_guest(&r.id,&owner.id,"Destination","").unwrap();
  let source=e.validate_conversation(&r.id,&owner.id,"",Some(&peer.id)).unwrap();
  let dest=e.validate_conversation(&r.id,&owner.id,"",Some(&dest.id)).unwrap();
  let one=e.post_message(&r.id,&owner.id,&json!({"conversation":source,"text":"first"})).unwrap();
  let two=e.post_message(&r.id,&owner.id,&json!({"conversation":source,"text":"second"})).unwrap();
  let a=e.forward_batch_audience(&r.id,&owner.id,&dest).unwrap();
  let body=json!({"request_id":"fixture-batch","source_conversation":source,"destination":dest,"audience_token":a["audience_token"],"messages":[{"id":one["id"],"text":one["text"],"edited_at":one["edited_at"]},{"id":two["id"],"text":two["text"],"edited_at":two["edited_at"]}]});
  e.conn.execute_batch("CREATE TRIGGER test_forward_fail BEFORE INSERT ON messages WHEN NEW.kind='forward' AND NEW.text='second' BEGIN SELECT RAISE(ABORT,'test fault'); END;").unwrap();
  assert!(e.forward_batch(&r.id,&owner.id,&body).is_err());
  assert_eq!(e.forward_batch_receipt(&r.id,&owner.id,"fixture-batch").unwrap()["state"],"missing");
  assert!(!verify_schema(&e.conn).unwrap());
  let count=||e.conn.query_row("SELECT count(*) FROM messages WHERE conversation=?1",[&dest],|r|r.get::<_,i64>(0)).unwrap();
  assert_eq!(count(),0);e.conn.execute_batch("DROP TRIGGER test_forward_fail").unwrap();
  let out=e.forward_batch(&r.id,&owner.id,&body).unwrap();let ids=out["output_ids"].as_array().unwrap();assert_eq!(ids.len(),2);
  assert_eq!(e.get_message(ids[0].as_i64().unwrap()).unwrap().unwrap().text,"first");assert_eq!(e.get_message(ids[1].as_i64().unwrap()).unwrap().unwrap().text,"second");
  e.delete_message(&r.id,&owner.id,ids[0].as_i64().unwrap()).unwrap();e.delete_message(&r.id,&owner.id,one["id"].as_i64().unwrap()).unwrap();
  assert_eq!(e.forward_batch(&r.id,&owner.id,&body).unwrap(),out);assert_eq!(count(),2);
  let mut changed=body.clone();changed["messages"][0]["text"]=json!("changed");assert!(e.forward_batch(&r.id,&owner.id,&changed).is_err());assert_eq!(count(),2);
  assert_eq!(e.forward_batch_receipt(&r.id,&peer.id,"fixture-batch").unwrap()["state"],"missing");
 }
}
