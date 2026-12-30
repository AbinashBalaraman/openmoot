// Explicit metadata-only message reports to the current workspace owner.
// This is an in-app review queue, not evidence disclosure or moderation.
use crate::engine::{bad, conflict, db_err, forbidden, not_found, AResult, Engine, Member, RawMessage};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};

const SCHEMA:&str=r#"
CREATE TABLE IF NOT EXISTS message_reports (
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
 owner_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
 reporter_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
 subject_id TEXT REFERENCES members(id) ON DELETE SET NULL,
 message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 source_kind TEXT NOT NULL CHECK(source_kind IN ('room','dm','group','channel')),
 source_created_at TEXT NOT NULL,
 reason TEXT NOT NULL CHECK(reason IN ('unwanted','harassment','spam','unsafe','other')),
 created_at TEXT NOT NULL,
 reviewed_at TEXT,
 salt BLOB NOT NULL CHECK(length(salt)=16),
 body_tag BLOB NOT NULL CHECK(length(body_tag)=32),
 CHECK(owner_id<>reporter_id AND (subject_id IS NULL OR (subject_id<>owner_id AND subject_id<>reporter_id))),
 UNIQUE(room_id,reporter_id,message_id)
);
CREATE INDEX IF NOT EXISTS idx_message_reports_owner ON message_reports(room_id,owner_id,id);
CREATE INDEX IF NOT EXISTS idx_message_reports_reporter ON message_reports(room_id,reporter_id,id);
"#;
const NAMES:[&str;3]=["message_reports","idx_message_reports_owner","idx_message_reports_reporter"];
const COLS:&str="r.id,r.message_id,r.source_kind,r.source_created_at,r.reason,r.created_at,r.reviewed_at,r.reporter_id,reporter.name,r.owner_id,owner.name,r.subject_id,subject.name";
const FROM:&str="message_reports r JOIN members reporter ON reporter.id=r.reporter_id AND reporter.room_id=r.room_id JOIN members owner ON owner.id=r.owner_id AND owner.room_id=r.room_id LEFT JOIN members subject ON subject.id=r.subject_id AND subject.room_id=r.room_id";
const MAX_OPEN_PER_REPORTER:i64=20;
const MAX_OPEN_PER_ROOM:i64=200;
pub(crate) fn supported(kind:&str)->bool{matches!(kind,"owner"|"guest")&&!cfg!(feature="sqlite-sqlcipher")}
fn available(db:&Connection)->rusqlite::Result<bool>{
 let n:i64=db.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN (?1,?2,?3)",NAMES,|r|r.get(0))?;
 match n{0=>Ok(false),3=>Ok(true),_=>Err(rusqlite::Error::InvalidQuery)}
}
pub(crate) fn verify_schema(db:&Connection)->rusqlite::Result<bool>{
 if !available(db)?{return Ok(false)}
 let reference=Connection::open_in_memory()?;reference.execute_batch(SCHEMA)?;
 let q="SELECT type,sql FROM sqlite_schema WHERE name=?1";
 for name in NAMES{
  let expected:(String,String)=reference.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
  let actual:(String,String)=db.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
  if actual!=expected{return Err(rusqlite::Error::InvalidQuery)}
 }Ok(true)
}
fn report_json(r:&rusqlite::Row<'_>)->rusqlite::Result<Value>{
 let reviewed:Option<String>=r.get(6)?;
 let subject_id:Option<String>=r.get(11)?;let subject_name:Option<String>=r.get(12)?;
 Ok(json!({"id":r.get::<_,i64>(0)?,"message_id":r.get::<_,i64>(1)?,"source_kind":r.get::<_,String>(2)?,"source_created_at":r.get::<_,String>(3)?,
 "reason":r.get::<_,String>(4)?,"created_at":r.get::<_,String>(5)?,"reviewed_at":reviewed,
 "reporter":{"id":r.get::<_,String>(7)?,"name":r.get::<_,String>(8)?},
 "owner":{"id":r.get::<_,String>(9)?,"name":r.get::<_,String>(10)?},
 "subject":if let (Some(id),Some(name))=(subject_id,subject_name){json!({"id":id,"name":name})}else{Value::Null}}))
}
fn digest(salt:&[u8;16],body:&Value)->[u8;32]{
 let mut d=Sha256::new();d.update(b"openmoot-message-report-v1\0");d.update(salt);d.update(body.to_string().as_bytes());d.finalize().into()
}
fn unavailable()->crate::engine::AppError{not_found("No available message to report.")}
fn reason(v:&Value)->AResult<&str>{v.as_str().filter(|s|matches!(*s,"unwanted"|"harassment"|"spam"|"unsafe"|"other")).ok_or_else(||bad("Choose one report reason."))}
impl Engine{
 fn report_actor(&self,room:&str,viewer:&str)->AResult<Member>{
  let m=self.ensure_member(room,viewer)?;if !supported(&m.kind){return Err(forbidden("Message reports are unavailable for this account or storage profile."))}Ok(m)
 }
 fn reporting_guest(&self,room:&str,viewer:&str)->AResult<Member>{
  let m=self.report_actor(room,viewer)?;if m.kind!="guest"{return Err(forbidden("Only a human guest can submit a report to the workspace owner."))}Ok(m)
 }
 fn report_source(&self,room:&str,viewer:&str,conv:&str,id:i64)->AResult<(RawMessage,Member,Member,Member,&'static str)>{
  let reporter=self.reporting_guest(room,viewer)?;
  if id<=0||conv.is_empty()||conv.len()>256||self.validate_conversation(room,viewer,conv,None).map_err(|_|unavailable())?!=conv{return Err(unavailable())}
  let row=self.visible_message_row(room,viewer,id).map_err(|_|unavailable())?;
  if row.conversation!=conv||row.deleted_at.is_some()||!matches!(row.kind.as_str(),"chat"|"dm"|"reply"|"message"|"forward"|"attachment"){return Err(unavailable())}
  let author=row.author_id.as_deref().ok_or_else(unavailable)?;
  let subject=self.ensure_member(room,author).map_err(|_|unavailable())?;
  let owner=self.get_owner(room)?.ok_or_else(||not_found("This workspace has no owner."))?;
  if subject.id==viewer||subject.id==owner.id{return Err(bad("You cannot report yourself or the workspace owner to that owner. No independent moderation service is available here."))}
  let kind=if conv=="room"{"room"}else if conv.starts_with("dm:"){"dm"}else if conv.starts_with("group:"){"group"}else if conv.starts_with("channel:"){"channel"}else{return Err(unavailable())};
  Ok((row,reporter,subject,owner,kind))
 }
 // A comparison token over the current selected revision, not an evidence
 // payload. It is returned only to an authorized viewer and never in a case.
 fn report_revision(row:&RawMessage,reporter:&Member,subject:&Member,owner:&Member)->String{
  format!("{:x}",Sha256::digest(json!(["report-source-v1",row.id,row.conversation,row.author_id,row.text,row.kind,row.edited_at,row.created_at,row.poll_json,reporter.id,reporter.name,subject.id,subject.name,owner.id,owner.name]).to_string().as_bytes()))
 }
 fn report_own_case(&self,room:&str,viewer:&str,mid:i64)->AResult<Option<Value>>{
  if !available(&self.conn).map_err(db_err)?{return Ok(None)}
  self.conn.query_row(&format!("SELECT {COLS} FROM {FROM} WHERE r.room_id=?1 AND r.reporter_id=?2 AND r.message_id=?3"),params![room,viewer,mid],report_json).optional().map_err(db_err)
 }
 pub(crate) fn message_report_preview(&self,room:&str,viewer:&str,conv:&str,id:i64)->AResult<Value>{
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
  let (row,reporter,subject,owner,kind)=self.report_source(room,viewer,conv,id)?;
  let existing=self.report_own_case(room,viewer,id)?;
  let revision=Self::report_revision(&row,&reporter,&subject,&owner);
  let result=json!({"room_id":room,"viewer_id":viewer,"message_id":id,"conversation":conv,"source_kind":kind,"source_created_at":row.created_at,"revision":revision,
   "reporter":{"id":reporter.id,"name":reporter.name},"subject":{"id":subject.id,"name":subject.name},"owner":{"id":owner.id,"name":owner.name},"existing":existing});
  tx.commit().map_err(db_err)?;Ok(result)
 }
 pub(crate) fn message_report_receipt(&self,room:&str,viewer:&str,id:i64)->AResult<Value>{
  if id<=0{return Err(bad("Choose one message reference."))}
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
  self.reporting_guest(room,viewer)?;
  let own=self.report_own_case(room,viewer,id)?;
  let out=json!({"room_id":room,"viewer_id":viewer,"message_id":id,"state":if own.is_some(){"committed"}else{"missing"},"report":own});
  tx.commit().map_err(db_err)?;Ok(out)
 }
 pub(crate) fn submit_message_report(&self,room:&str,viewer:&str,body:&Value)->AResult<Value>{
  let o=body.as_object().ok_or_else(||bad("Review one message and choose a reason."))?;
  if o.len()!=5||o.keys().any(|k|!matches!(k.as_str(),"message_id"|"conversation"|"owner_id"|"revision"|"reason")){return Err(bad("Supply only the reviewed message, conversation, owner, revision and reason."))}
  let id=body["message_id"].as_i64().filter(|n|*n>0).ok_or_else(||bad("Choose one message reference."))?;
  let conv=body["conversation"].as_str().filter(|s|!s.is_empty()&&s.len()<=256).ok_or_else(unavailable)?;
  reason(&body["reason"])?;
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
  self.reporting_guest(room,viewer)?;
  let had=verify_schema(&tx).map_err(db_err)?;
  if had{
   let prior:Option<([u8;16],[u8;32])>=tx.query_row("SELECT salt,body_tag FROM message_reports WHERE room_id=?1 AND reporter_id=?2 AND message_id=?3",params![room,viewer,id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(db_err)?;
   if let Some((salt,tag))=prior{
    if digest(&salt,body)!=tag{return Err(conflict("You already reported this message. Open My reports to check the original case."))}
    let own=self.report_own_case(room,viewer,id)?.ok_or_else(unavailable)?;
    tx.commit().map_err(db_err)?;return Ok(json!({"room_id":room,"viewer_id":viewer,"message_id":id,"state":"committed","report":own}))
   }
  }
  let (row,reporter,subject,owner,kind)=self.report_source(room,viewer,conv,id)?;
  if body["owner_id"].as_str()!=Some(owner.id.as_str())||body["revision"].as_str()!=Some(Self::report_revision(&row,&reporter,&subject,&owner).as_str()){return Err(conflict("The message or contact changed. Review it again before reporting."))}
  if !had{tx.execute_batch(SCHEMA).map_err(db_err)?;}
  let own:i64=tx.query_row("SELECT count(*) FROM message_reports WHERE room_id=?1 AND reporter_id=?2 AND reviewed_at IS NULL",params![room,viewer],|r|r.get(0)).map_err(db_err)?;
  let all:i64=tx.query_row("SELECT count(*) FROM message_reports WHERE room_id=?1 AND owner_id=?2 AND reviewed_at IS NULL",params![room,owner.id],|r|r.get(0)).map_err(db_err)?;
  if own>=MAX_OPEN_PER_REPORTER||all>=MAX_OPEN_PER_ROOM{return Err(conflict("The open report limit is reached. The owner needs to review existing reports before more can be submitted."))}
  let salt:[u8;16]=rand::random();let tag=digest(&salt,body);
  tx.execute("INSERT INTO message_reports(room_id,owner_id,reporter_id,subject_id,message_id,source_kind,source_created_at,reason,created_at,salt,body_tag) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
   params![room,owner.id,viewer,subject.id,id,kind,row.created_at,body["reason"].as_str().unwrap(),self.now_iso(),salt,tag]).map_err(db_err)?;
  let own=self.report_own_case(room,viewer,id)?.ok_or_else(unavailable)?;
  tx.commit().map_err(db_err)?;Ok(json!({"room_id":room,"viewer_id":viewer,"message_id":id,"state":"committed","report":own}))
 }
 pub(crate) fn message_reports_page(&self,room:&str,viewer:&str,limit:i64,before:Option<i64>)->AResult<Value>{
  if !(1..=30).contains(&limit)||before.is_some_and(|id|id<=0){return Err(bad("Invalid report page."))}
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
  let actor=self.report_actor(room,viewer)?;let owner=actor.kind=="owner";let mut rows=Vec::new();
  if available(&tx).map_err(db_err)?{
   let field=if owner{"owner_id"}else{"reporter_id"};
   let mut st=tx.prepare(&format!("SELECT {COLS} FROM {FROM} WHERE r.room_id=?1 AND r.{field}=?2 AND (?3 IS NULL OR r.id<?3) ORDER BY r.id DESC LIMIT ?4")).map_err(db_err)?;
   rows=st.query_map(params![room,viewer,before,limit+1],report_json).map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
  }
  let next=if rows.len()>limit as usize{rows.pop();rows.last().and_then(|r|r["id"].as_i64())}else{None};
  tx.commit().map_err(db_err)?;Ok(json!({"room_id":room,"viewer_id":viewer,"mode":if owner{"owner"}else{"own"},"items":rows,"next_before":next}))
 }
 pub(crate) fn message_report_case(&self,room:&str,viewer:&str,id:i64)->AResult<Value>{
  if id<=0{return Err(bad("Invalid report reference."))}
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
  let actor=self.report_actor(room,viewer)?;let field=if actor.kind=="owner"{"owner_id"}else{"reporter_id"};
  if !available(&tx).map_err(db_err)?{return Err(not_found("No report with that reference."))}
  let item=tx.query_row(&format!("SELECT {COLS} FROM {FROM} WHERE r.room_id=?1 AND r.{field}=?2 AND r.id=?3"),params![room,viewer,id],report_json).optional().map_err(db_err)?.ok_or_else(||not_found("No report with that reference."))?;
  tx.commit().map_err(db_err)?;Ok(json!({"room_id":room,"viewer_id":viewer,"report":item}))
 }
 pub(crate) fn review_message_report(&self,room:&str,viewer:&str,id:i64,body:&Value)->AResult<Value>{
  if id<=0||body.as_object().is_none_or(|o|o.len()!=1||o.get("reviewed").and_then(Value::as_bool)!=Some(true)){return Err(bad("Explicitly mark one report reviewed."))}
  let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
  let actor=self.report_actor(room,viewer)?;
  if actor.kind!="owner"{return Err(forbidden("Only the workspace owner can mark reports reviewed."))}
  if !available(&tx).map_err(db_err)?{return Err(not_found("No report with that reference."))}
  let n=tx.execute("UPDATE message_reports SET reviewed_at=coalesce(reviewed_at,?1) WHERE room_id=?2 AND owner_id=?3 AND id=?4",params![self.now_iso(),room,viewer,id]).map_err(db_err)?;
  if n!=1{return Err(not_found("No report with that reference."))}
  let item=tx.query_row(&format!("SELECT {COLS} FROM {FROM} WHERE r.room_id=?1 AND r.owner_id=?2 AND r.id=?3"),params![room,viewer,id],report_json).map_err(db_err)?;
  tx.commit().map_err(db_err)?;Ok(json!({"room_id":room,"viewer_id":viewer,"report":item}))
 }
}

#[cfg(all(test,not(feature="sqlite-sqlcipher")))]
mod tests{
 use super::*;
 fn body(e:&Engine,room:&str,viewer:&str,conv:&str,id:i64)->Value{
  let preview=e.message_report_preview(room,viewer,conv,id).unwrap();
  json!({"message_id":id,"conversation":conv,"reason":"spam","owner_id":preview["owner"]["id"],"revision":preview["revision"]})
 }
 #[test]
 fn metadata_only_report_open_caps_exact_receipt_and_partial_schema(){
  let e=Engine::new(":memory:",0).unwrap();
  let (room,owner)=e.create_room(None,"Reports fixture","UTC","Owner").unwrap();
  let (subject,_)=e.add_human_guest(&room.id,&owner.id,"Subject","").unwrap();

  for n in 0..10{
   let (reporter,_)=e.add_human_guest(&room.id,&owner.id,&format!("Reporter {n}"),"").unwrap();
   let conv=e.validate_conversation(&room.id,&reporter.id,"",Some(&subject.id)).unwrap();
   for i in 0..21{
    let id=e.post_message(&room.id,&subject.id,&json!({"conversation":conv,"text":format!("Synthetic secret fixture {n}-{i}")})).unwrap()["id"].as_i64().unwrap();
    let x=body(&e,&room.id,&reporter.id,&conv,id);
    if i==20{
     assert_eq!(e.submit_message_report(&room.id,&reporter.id,&x).unwrap_err().status,409);
     assert_eq!(e.message_report_receipt(&room.id,&reporter.id,id).unwrap()["state"],"missing");
     continue
    }
    let out=e.submit_message_report(&room.id,&reporter.id,&x).unwrap();assert_eq!(out["report"]["reason"],"spam");
    assert!(!out.to_string().contains("Synthetic secret fixture"));assert_eq!(e.submit_message_report(&room.id,&reporter.id,&x).unwrap(),out);
   }
  }
  let (new,_)=e.add_human_guest(&room.id,&owner.id,"New reporter","").unwrap();
  let conv=e.validate_conversation(&room.id,&new.id,"",Some(&subject.id)).unwrap();
  let id=e.post_message(&room.id,&subject.id,&json!({"conversation":conv,"text":"Next fixture"})).unwrap()["id"].as_i64().unwrap();
  let x=body(&e,&room.id,&new.id,&conv,id);assert_eq!(e.submit_message_report(&room.id,&new.id,&x).unwrap_err().status,409);
  let page=e.message_reports_page(&room.id,&owner.id,30,None).unwrap();assert_eq!(page["items"].as_array().unwrap().len(),30);
  let first=page["items"][0]["id"].as_i64().unwrap();
  let reviewed=e.review_message_report(&room.id,&owner.id,first,&json!({"reviewed":true})).unwrap();
  assert!(reviewed["report"]["reviewed_at"].is_string());
  assert_eq!(e.review_message_report(&room.id,&owner.id,first,&json!({"reviewed":true})).unwrap(),reviewed);
  let submitted=e.submit_message_report(&room.id,&new.id,&x).unwrap();
  let reference=submitted["report"]["id"].as_i64().unwrap();
  assert!(e.message_report_case(&room.id,&owner.id,reference).is_ok());
  // A hard purge by the database owner removes the case; the normal
  // application soft delete retains the deliberately shared metadata.
  e.conn.execute("DELETE FROM messages WHERE id=?1",[id]).unwrap();
  assert_eq!(e.message_report_case(&room.id,&owner.id,reference).unwrap_err().status,404);
  assert_eq!(e.message_report_receipt(&room.id,&new.id,id).unwrap()["state"],"missing");
  assert!(verify_schema(&e.conn).unwrap());
  e.conn.execute_batch("DROP INDEX idx_message_reports_reporter").unwrap();
  assert!(verify_schema(&e.conn).is_err());assert!(crate::db::initialize_stock_schema(&e.conn).is_err());
  assert!(e.message_reports_page(&room.id,&owner.id,30,None).is_err());
 }
}
