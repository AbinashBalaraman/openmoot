//! Bounded, self-reported local notification readiness. This is not a
//! remote wake service, verified model completion, or authorization grant.
//! Current agent identity, conversation and addressed message are checked
//! before accepting each receipt/runtime pointer; the exact local process
//! acknowledgment or exit is attested by that dedicated authenticated agent.
use crate::engine::{bad, conflict, db_err, not_found, AResult, AppError, Engine, Member};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};

const FRESH_MS: i64 = 90_000;
const MAX_INSTANCES: i64 = 4;
const MAX_RECEIPTS: i64 = 64;
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS agent_notification_baselines (
 room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
 member_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
 initial_after INTEGER NOT NULL CHECK(initial_after>=0),
 source TEXT NOT NULL CHECK(source IN ('registration','credential_reissued')),
 PRIMARY KEY(room_id,member_id)
);
CREATE TABLE IF NOT EXISTS agent_notification_instances (
 room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
 member_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
 instance_id TEXT NOT NULL CHECK(length(instance_id) BETWEEN 1 AND 64),
 mode TEXT NOT NULL CHECK(mode IN ('receiver','supervisor')),
 created_ms INTEGER NOT NULL,
 check_in_ms INTEGER NOT NULL,
 receipt_ms INTEGER,
 runtime_ms INTEGER,
 runtime_outcome TEXT CHECK(runtime_outcome IN ('exited','failed','timed_out')),
 PRIMARY KEY(room_id,member_id,instance_id)
);
CREATE TABLE IF NOT EXISTS agent_notification_receipts (
 room_id TEXT NOT NULL,
 member_id TEXT NOT NULL,
 instance_id TEXT NOT NULL,
 message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 kind TEXT NOT NULL CHECK(kind IN ('direct_message','mention','group_message')),
 receipt_ms INTEGER NOT NULL,
 runtime_outcome TEXT CHECK(runtime_outcome IN ('exited','failed','timed_out')),
 PRIMARY KEY(room_id,member_id,instance_id,message_id),
 FOREIGN KEY(room_id,member_id,instance_id)
   REFERENCES agent_notification_instances(room_id,member_id,instance_id) ON DELETE CASCADE
);
"#;

pub(crate) const AVAILABLE: bool = cfg!(not(feature="sqlite-sqlcipher"));
pub(crate) fn schema_available(db:&Connection)->rusqlite::Result<bool>{
    let n:i64=db.query_row("SELECT count(*) FROM sqlite_schema WHERE name IN
        ('agent_notification_baselines','agent_notification_instances','agent_notification_receipts')",[],|r|r.get(0))?;
    match n {0=>Ok(false),3=>Ok(true),_=>Err(rusqlite::Error::InvalidQuery)}
}
pub(crate) fn verify_schema(db:&Connection)->rusqlite::Result<bool>{
    if !schema_available(db)? {return Ok(false);}
    let reference=Connection::open_in_memory()?;
    reference.execute_batch(SCHEMA)?;
    let q="SELECT type,sql FROM sqlite_schema WHERE name=?1";
    for name in ["agent_notification_baselines","agent_notification_instances","agent_notification_receipts"] {
        let expected:(String,String)=reference.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
        let actual:(String,String)=db.query_row(q,[name],|r|Ok((r.get(0)?,r.get(1)?)))?;
        if expected!=actual{return Err(rusqlite::Error::InvalidQuery);}
    }
    Ok(true)
}
fn unavailable()->AppError{not_found("Agent notification readiness is unavailable.")}
fn missing_event()->AppError{not_found("No current addressed message for this notification.")}
fn qualified()->AResult<()>{
    if AVAILABLE {Ok(())}else{Err(unavailable())}
}
fn ensure_schema(db:&Connection)->AResult<()>{
    qualified()?;
    if !verify_schema(db).map_err(db_err)? {db.execute_batch(SCHEMA).map_err(db_err)?;}
    Ok(())
}
fn fresh(now:i64,at:i64)->bool{now.checked_sub(at).is_some_and(|age|(0..=FRESH_MS).contains(&age))}
fn iso_ms(value:Option<i64>)->Value {
    value.and_then(DateTime::<Utc>::from_timestamp_millis).map(crate::engine::iso).map(Value::String).unwrap_or(Value::Null)
}
fn fields(body:&Value,allowed:&[&str])->AResult<()>{
    if !body.as_object().is_some_and(|o|o.keys().all(|k|allowed.contains(&k.as_str()))) {
        return Err(bad("Unexpected agent notification fields."));
    }
    Ok(())
}
fn instance_id(body:&Value)->AResult<&str>{
    body.get("instance_id").and_then(Value::as_str)
        .filter(|s|!s.is_empty()&&s.len()<=64&&s.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-'))
            && !["or_","om_","ghp_","github_pat_","tr_"].iter().any(|prefix|s.starts_with(prefix)))
        .ok_or_else(||bad("Use a non-secret local instance identifier (1–64 letters, digits, dot, underscore or hyphen)."))
}
fn mode(body:&Value)->AResult<&str>{
    body.get("mode").and_then(Value::as_str).filter(|s|matches!(*s,"receiver"|"supervisor"))
        .ok_or_else(||bad("Choose receiver or supervisor notification mode."))
}
struct Pointer<'a>{kind:&'a str,conversation:&'a str,event_id:&'a str,message_id:i64}
fn pointer(body:&Value)->AResult<Pointer<'_>>{
    let invalid=||bad("Use the exact notification event pointer.");
    Ok(Pointer{
        kind:body.get("kind").and_then(Value::as_str).filter(|s|matches!(*s,"direct_message"|"mention"|"group_message")).ok_or_else(invalid)?,
        conversation:body.get("conversation").and_then(Value::as_str).filter(|s|!s.is_empty()&&s.len()<=256).ok_or_else(invalid)?,
        event_id:body.get("event_id").and_then(Value::as_str).filter(|s|!s.is_empty()&&s.len()<=256).ok_or_else(invalid)?,
        message_id:body.get("message_id").and_then(Value::as_i64).filter(|id|*id>0).ok_or_else(invalid)?,
    })
}

fn word(c:char)->bool{c.is_alphanumeric()||c=='_'}
fn named_mention(body:&str,viewer:&str,roster:&[Member])->bool{
    // Match the bridge's case-insensitive longest-name boundary policy.
    // Unicode casefold exceptions are supplied below; a stable @{member-id}
    // token remains the most portable representation across Unicode versions.
    let folded=crate::agent_notification_casefold::fold(body);
    let names:Vec<(String,&str)>=roster.iter().filter_map(|m|{
        let name=crate::agent_notification_casefold::fold(m.name.trim());
        (!name.is_empty()).then_some((name,m.id.as_str()))
    }).collect();
    for (at,c) in folded.char_indices(){
        if c!='@' || folded[..at].chars().next_back().is_some_and(|p|word(p)||p=='@'){continue;}
        let tail=&folded[at+1..];
        // A valid dedicated stable token belongs only to its exact ID.
        // Do not also interpret it as a different member's literal name.
        if tail.as_bytes().get(..20).is_some_and(|x|x.starts_with(b"{m-")&&x[3..19].iter().all(u8::is_ascii_hexdigit)&&x[19]==b'}'){continue;}
        let mut longest=0usize;let mut selected=None;let mut count=0usize;
        for (name,id) in &names{
            if !tail.starts_with(name) || tail[name.len()..].chars().next().is_some_and(word){continue;}
            let n=name.chars().count();
            if n>longest{longest=n;selected=Some(*id);count=1;}
            else if n==longest{count+=1;}
        }
        if longest>0&&count==1&&selected==Some(viewer){return true;}
    }
    false
}

impl Engine {
    fn dedicated_agent(&self,room:&str,agent:&str)->AResult<Member>{
        qualified()?;
        let member=self.ensure_member(room,agent).map_err(|_|unavailable())?;
        if member.kind!="agent" || member.api_key.as_deref().is_none_or(str::is_empty){
            return Err(unavailable());
        }
        Ok(member)
    }

    /// Called only as part of the stock dedicated agent creation transaction,
    /// or the authorized key replacement transaction. Cut is an opaque
    /// absolute transport cursor, not a projection of any message; self only.
    pub(crate) fn notification_registration_in_tx(&self,room:&str,agent:&str,source:&str)->AResult<()>{
        if !AVAILABLE{return Ok(());}
        self.dedicated_agent(room,agent)?;
        ensure_schema(&self.conn)?;
        let cut:i64=self.conn.query_row("SELECT coalesce(max(id),0) FROM messages WHERE room_id=?1",[room],|r|r.get(0)).map_err(db_err)?;
        self.conn.execute("INSERT INTO agent_notification_baselines(room_id,member_id,initial_after,source)
            VALUES(?1,?2,?3,?4)
            ON CONFLICT(room_id,member_id) DO UPDATE SET initial_after=excluded.initial_after,source=excluded.source",
            params![room,agent,cut,source]).map_err(db_err)?;
        if source=="credential_reissued"{
            self.conn.execute("DELETE FROM agent_notification_instances WHERE room_id=?1 AND member_id=?2",params![room,agent]).map_err(db_err)?;
        }
        Ok(())
    }

    fn validate_notification_pointer(&self,room:&str,agent:&str,event:&Pointer<'_>)->AResult<()>{
        let r=self.get_room_by_id(room)?.ok_or_else(missing_event)?;
        if event.event_id!=format!("openmoot:{}:{}:message:{}",r.code,agent,event.message_id){return Err(missing_event());}
        let row=self.visible_message_row(room,agent,event.message_id).map_err(|_|missing_event())?;
        if row.deleted_at.is_some()||row.conversation!=event.conversation||row.author_id.as_deref().is_none_or(|id|id==agent){
            return Err(missing_event());
        }
        if row.conversation.starts_with("dm:"){
            if event.kind=="direct_message"{return Ok(());}
            return Err(missing_event());
        }
        if !(row.conversation=="room"||crate::chat_groups::is_group(&row.conversation)){
            return Err(missing_event());
        }
        // Every newly addressed group message is normal awareness under
        // the default policy, including replies, other bots, and channels.
        // Explicit quiet/mention-only mode still reports kind "mention"
        // and must prove a current literal/stable-ID mention.
        if event.kind=="group_message" {return Ok(());}
        if event.kind!="mention" {return Err(missing_event());}
        if row.kind=="attachment"{
            // The automatic filename fallback is not a mention. A distinct
            // caption can contain deliberate named or stable-ID mentions.
            let attachment=self.chat_attachment_metadata(&row,Some(agent))?.ok_or_else(missing_event)?;
            if attachment["name"].as_str().is_some_and(|name|row.text==format!("Attachment: {name}")){
                return Err(missing_event());
            }
        }
        if row.text.contains(&format!("@{{{agent}}}"))||named_mention(&row.text,agent,&self.list_members(room)?){
            Ok(())
        }else{Err(missing_event())}
    }

    fn notification_projection(&self,room:&str,agent:&str,self_view:bool)->AResult<Value>{
        let now=self.now().timestamp_millis();
        let present=schema_available(&self.conn).map_err(db_err)?;
        type Instance=(String,i64,Option<i64>,Option<i64>,Option<String>);
        let latest:Option<Instance>=if present{
            self.conn.query_row("SELECT mode,check_in_ms,receipt_ms,runtime_ms,runtime_outcome
                FROM agent_notification_instances WHERE room_id=?1 AND member_id=?2
                ORDER BY (check_in_ms BETWEEN ?3 AND ?4) DESC,check_in_ms DESC,created_ms DESC,instance_id DESC LIMIT 1",
                params![room,agent,now.saturating_sub(FRESH_MS),now],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional().map_err(db_err)?
        }else{None};
        let (state,mode,check,receipt,runtime,outcome)=match latest {
            None=>("registered",None,None,None,None,None),
            Some((mode,at,receipt,runtime,outcome))=>{
                let state=if !fresh(now,at){"stale"}
                    else if runtime.is_some(){"runtime_reported"}
                    else if receipt.is_some(){"receipt_reported"}
                    else {"receiver_ready"};
                (state,Some(mode),Some(at),receipt,runtime,outcome)
            }
        };
        let mut out=json!({"member_id":agent,"registered":true,"available":true,"state":state,
            "mode":mode,"last_check_in_at":iso_ms(check),"last_receipt_at":iso_ms(receipt),
            "last_runtime_at":iso_ms(runtime),"last_runtime_outcome":outcome,"freshness_seconds":FRESH_MS/1000});
        if self_view{
            let baseline:Option<(i64,String)>=if present{
                self.conn.query_row("SELECT initial_after,source FROM agent_notification_baselines
                    WHERE room_id=?1 AND member_id=?2",params![room,agent],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(db_err)?
            }else{None};
            let (after,source)=if let Some(row)=baseline{row}else{
                // Read-only legacy setup: the existing directory snapshot
                // already scopes the high-water mark to current visible
                // room, direct and joined-group history.
                let current=self.conversations(room,agent,1,None)?;
                let after=current["snapshot"]["message_after"].as_i64().ok_or_else(unavailable)?;
                (after,"current_authorized_snapshot".to_string())
            };
            out["initial_after"]=json!(after);
            out["initial_after_source"]=json!(source);
        }
        Ok(out)
    }

    pub fn agent_notification_status(&self,room:&str,viewer:&str,requested:Option<&str>)->AResult<Value>{
        qualified()?;
        let actor=self.ensure_member(room,viewer).map_err(|_|unavailable())?;
        let target=match actor.kind.as_str(){
            "owner"=>requested.filter(|s|!s.is_empty()).ok_or_else(||bad("Choose a current agent."))?,
            "agent" if requested.is_none_or(|s|s==viewer)=>viewer,
            _=>return Err(unavailable()),
        };
        self.dedicated_agent(room,target)?;
        Ok(json!({"status":self.notification_projection(room,target,target==viewer)?}))
    }
    pub(crate) fn agent_notification_statuses(&self,room:&str,viewer:&Member)->AResult<Value>{
        if !AVAILABLE || !matches!(viewer.kind.as_str(),"owner"|"agent"){return Ok(json!([]));}
        let mut statuses=Vec::new();
        if viewer.kind=="owner"{
            for agent in self.list_members(room)?.into_iter().filter(|m|m.kind=="agent"&&m.api_key.as_deref().is_some_and(|k|!k.is_empty())){
                statuses.push(self.notification_projection(room,&agent.id,false)?);
            }
        }else if viewer.api_key.as_deref().is_some_and(|k|!k.is_empty()){
            statuses.push(self.notification_projection(room,&viewer.id,true)?);
        }
        Ok(json!(statuses))
    }

    pub fn agent_notification_check_in(&self,room:&str,agent:&str,body:&Value)->AResult<Value>{
        fields(body,&["instance_id","mode"])?;
        let instance=instance_id(body)?;let mode=mode(body)?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.dedicated_agent(room,agent)?;
        ensure_schema(&tx)?;
        let now=self.now().timestamp_millis();
        let old:Option<(String,i64)>=tx.query_row("SELECT mode,check_in_ms FROM agent_notification_instances
            WHERE room_id=?1 AND member_id=?2 AND instance_id=?3",
            params![room,agent,instance],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(db_err)?;
        if let Some((old_mode,at))=old{
            if old_mode!=mode{return Err(conflict("Choose a new notification instance when changing mode."));}
            // A stale or clock-reversed setup must re-demonstrate an actual
            // receipt. Do not carry old proofs into a fresh recovery heartbeat.
            if !fresh(now,at){
                tx.execute("DELETE FROM agent_notification_receipts WHERE room_id=?1 AND member_id=?2 AND instance_id=?3",
                    params![room,agent,instance]).map_err(db_err)?;
                tx.execute("UPDATE agent_notification_instances SET receipt_ms=NULL,runtime_ms=NULL,runtime_outcome=NULL
                    WHERE room_id=?1 AND member_id=?2 AND instance_id=?3",params![room,agent,instance]).map_err(db_err)?;
            }
            tx.execute("UPDATE agent_notification_instances SET check_in_ms=?4 WHERE room_id=?1 AND member_id=?2 AND instance_id=?3",
                params![room,agent,instance,now]).map_err(db_err)?;
        }else{
            let count:i64=tx.query_row("SELECT count(*) FROM agent_notification_instances WHERE room_id=?1 AND member_id=?2",
                params![room,agent],|r|r.get(0)).map_err(db_err)?;
            if count>=MAX_INSTANCES{
                // Keep up to four independent live instances. Prune oldest
                // stale only; never silently invalidate another live chain.
                let removed=tx.execute("DELETE FROM agent_notification_instances WHERE room_id=?1 AND member_id=?2 AND instance_id=(
                    SELECT instance_id FROM agent_notification_instances WHERE room_id=?1 AND member_id=?2
                      AND (check_in_ms < ?3 OR check_in_ms > ?4)
                    ORDER BY check_in_ms ASC,created_ms ASC,instance_id ASC LIMIT 1)",
                    params![room,agent,now.saturating_sub(FRESH_MS),now]).map_err(db_err)?;
                if removed==0{return Err(AppError::new(429,"This agent has four recent notification instances."));}
            }
            tx.execute("INSERT INTO agent_notification_instances(room_id,member_id,instance_id,mode,created_ms,check_in_ms)
                VALUES(?1,?2,?3,?4,?5,?5)",params![room,agent,instance,mode,now]).map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(json!({"status":self.notification_projection(room,agent,false)?}))
    }

    pub fn agent_notification_receipt(&self,room:&str,agent:&str,body:&Value)->AResult<Value>{
        fields(body,&["instance_id","event_id","message_id","conversation","kind"])?;
        let instance=instance_id(body)?;let event=pointer(body)?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.dedicated_agent(room,agent)?;
        if !schema_available(&tx).map_err(db_err)?{return Err(conflict("Check in the notification instance first."));}
        let at:Option<i64>=tx.query_row("SELECT check_in_ms FROM agent_notification_instances
            WHERE room_id=?1 AND member_id=?2 AND instance_id=?3",params![room,agent,instance],|r|r.get(0)).optional().map_err(db_err)?;
        let now=self.now().timestamp_millis();
        if !at.is_some_and(|at|fresh(now,at)){return Err(conflict("Check in this notification instance again before reporting a receipt."));}
        self.validate_notification_pointer(room,agent,&event)?;
        let changed=tx.execute("INSERT OR IGNORE INTO agent_notification_receipts(room_id,member_id,instance_id,message_id,kind,receipt_ms)
            VALUES(?1,?2,?3,?4,?5,?6)",params![room,agent,instance,event.message_id,event.kind,now]).map_err(db_err)?;
        if changed==0{
            let kind:String=tx.query_row("SELECT kind FROM agent_notification_receipts
                WHERE room_id=?1 AND member_id=?2 AND instance_id=?3 AND message_id=?4",
                params![room,agent,instance,event.message_id],|r|r.get(0)).map_err(db_err)?;
            if kind!=event.kind{return Err(conflict("This notification instance already reported a different class for that event."));}
        }else{
            tx.execute("UPDATE agent_notification_instances SET receipt_ms=?4 WHERE room_id=?1 AND member_id=?2 AND instance_id=?3",
                params![room,agent,instance,now]).map_err(db_err)?;
            tx.execute("DELETE FROM agent_notification_receipts
                WHERE room_id=?1 AND member_id=?2 AND instance_id=?3 AND message_id IN (
                 SELECT message_id FROM agent_notification_receipts WHERE room_id=?1 AND member_id=?2 AND instance_id=?3
                 ORDER BY receipt_ms DESC,message_id DESC LIMIT -1 OFFSET ?4)",
                params![room,agent,instance,MAX_RECEIPTS]).map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(json!({"status":self.notification_projection(room,agent,false)?}))
    }

    pub fn agent_notification_runtime(&self,room:&str,agent:&str,body:&Value)->AResult<Value>{
        fields(body,&["instance_id","event_id","message_id","conversation","kind","outcome"])?;
        let instance=instance_id(body)?;let event=pointer(body)?;
        let outcome=body.get("outcome").and_then(Value::as_str).filter(|s|matches!(*s,"exited"|"failed"|"timed_out"))
            .ok_or_else(||bad("Choose the actual process outcome (exited, failed, or timed_out)."))?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.dedicated_agent(room,agent)?;
        if !schema_available(&tx).map_err(db_err)?{return Err(conflict("Check in an approved supervisor instance first."));}
        let old:Option<(String,Option<String>)>=tx.query_row(
            "SELECT i.mode,r.runtime_outcome FROM agent_notification_instances i JOIN agent_notification_receipts r
              ON r.room_id=i.room_id AND r.member_id=i.member_id AND r.instance_id=i.instance_id
             WHERE i.room_id=?1 AND i.member_id=?2 AND i.instance_id=?3 AND r.message_id=?4 AND r.kind=?5",
            params![room,agent,instance,event.message_id,event.kind],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(db_err)?;
        let Some((mode,prior))=old else{return Err(conflict("This supervisor instance needs its own accepted receipt of that event first."));};
        if mode!="supervisor"{return Err(conflict("Receiver-only notification setup does not report runtime exits."));}
        self.validate_notification_pointer(room,agent,&event)?;
        if prior.as_deref()!=Some(outcome){
            let now=self.now().timestamp_millis();
            // The same outcome retried is idempotent. A different outcome
            // can be an explicit operator retry of that accepted event; it
            // remains an authenticated report, not independent process proof.
            tx.execute("UPDATE agent_notification_receipts SET runtime_outcome=?5
                WHERE room_id=?1 AND member_id=?2 AND instance_id=?3 AND message_id=?4",
                params![room,agent,instance,event.message_id,outcome]).map_err(db_err)?;
            tx.execute("UPDATE agent_notification_instances SET runtime_ms=?4,runtime_outcome=?5
                WHERE room_id=?1 AND member_id=?2 AND instance_id=?3",params![room,agent,instance,now,outcome]).map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(json!({"status":self.notification_projection(room,agent,false)?}))
    }
}

#[cfg(all(test,not(feature="sqlite-sqlcipher")))]
mod tests{
    use super::*;
    use crate::engine::{Engine,Room};
    fn agent(e:&Engine,r:&Room,name:&str)->Member {e.add_member(&r.id,name,"agent","","","",None).unwrap()}
    fn check(e:&Engine,r:&Room,a:&Member,instance:&str,mode:&str)->Value{
        e.agent_notification_check_in(&r.id,&a.id,&json!({"instance_id":instance,"mode":mode})).unwrap()["status"].clone()
    }
    fn self_status(e:&Engine,r:&Room,a:&Member)->Value{e.agent_notification_status(&r.id,&a.id,None).unwrap()["status"].clone()}
    fn owner_status(e:&Engine,r:&Room,owner:&Member,a:&Member)->Value{e.agent_notification_status(&r.id,&owner.id,Some(&a.id)).unwrap()["status"].clone()}
    fn ptr(r:&Room,a:&Member,instance:&str,message:&Value,kind:&str)->Value{
        json!({"instance_id":instance,"event_id":format!("openmoot:{}:{}:message:{}",r.code,a.id,message["id"]),
            "conversation":message["conversation"],"message_id":message["id"],"kind":kind})
    }
    fn receipt(e:&Engine,r:&Room,a:&Member,p:&Value)->AResult<Value>{e.agent_notification_receipt(&r.id,&a.id,p).map(|x|x["status"].clone())}
    fn runtime(e:&Engine,r:&Room,a:&Member,p:&Value,outcome:&str)->AResult<Value>{
        let mut p=p.clone();p["outcome"]=json!(outcome);e.agent_notification_runtime(&r.id,&a.id,&p).map(|x|x["status"].clone())
    }
    #[test]
    fn registration_cut_permissions_freshness_and_runtime_attestation(){
        let mut e=Engine::new(":memory:",0).unwrap();
        let (r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        assert!(!schema_available(&e.conn).unwrap());
        let (foreign,fo)=e.create_room(None,"Other","UTC","Foreign").unwrap();
        let old=agent(&e,&r,"Old");
        let before=e.dm(&r.id,&o.id,&json!({"peer_id":old.id,"text":"Unrelated old private conversation"})).unwrap();
        let a=agent(&e,&r,"A");
        let (g,_)=e.add_human_guest(&r.id,&o.id,"Guest","").unwrap();
        let foreign_agent=agent(&e,&foreign,"Foreign agent");
        assert!(verify_schema(&e.conn).unwrap());
        let s=self_status(&e,&r,&a);assert_eq!(s["state"],"registered");
        assert_eq!(s["initial_after"],before["id"]);
        assert_eq!(s["initial_after_source"],"registration");
        assert!(owner_status(&e,&r,&o,&a).get("initial_after").is_none());
        let state=e.get_state(&r.id,&o.id,e.now()).unwrap();
        assert_eq!(state["agent_notification_statuses"].as_array().unwrap().len(),2);
        for s in state["agent_notification_statuses"].as_array().unwrap(){assert!(s.get("initial_after").is_none());}
        assert_eq!(e.get_state(&r.id,&g.id,e.now()).unwrap()["agent_notification_statuses"],json!([]));
        assert_eq!(e.get_state(&r.id,&a.id,e.now()).unwrap()["agent_notification_statuses"][0]["initial_after"],before["id"]);
        let wants=json!({"instance_id":"one","mode":"receiver"});
        assert_eq!(e.agent_notification_check_in(&r.id,&o.id,&wants).unwrap_err().status,404);
        assert_eq!(e.agent_notification_check_in(&r.id,&g.id,&wants).unwrap_err().status,404);
        assert_eq!(e.agent_notification_status(&r.id,&old.id,Some(&a.id)).unwrap_err().status,404);
        assert_eq!(e.agent_notification_status(&foreign.id,&fo.id,Some(&a.id)).unwrap_err().status,404);
        assert_eq!(e.agent_notification_status(&r.id,&o.id,Some(&foreign_agent.id)).unwrap_err().status,404);
        let incoming=e.dm(&r.id,&o.id,&json!({"peer_id":a.id,"text":"Real new DM immediately after registration"})).unwrap();
        assert!(incoming["id"].as_i64().unwrap()>s["initial_after"].as_i64().unwrap());
        let one=ptr(&r,&a,"one",&incoming,"direct_message");
        assert_eq!(receipt(&e,&r,&a,&one).unwrap_err().status,409);
        assert_eq!(check(&e,&r,&a,"one","receiver")["state"],"receiver_ready");
        assert_eq!(receipt(&e,&r,&a,&one).unwrap()["state"],"receipt_reported");
        assert_eq!(runtime(&e,&r,&a,&one,"exited").unwrap_err().status,409);
        let old_receipt=self_status(&e,&r,&a)["last_receipt_at"].clone();
        e.offset_ms+=1000;
        assert_eq!(receipt(&e,&r,&a,&one).unwrap()["last_receipt_at"],old_receipt);
        assert_eq!(e.agent_notification_check_in(&r.id,&a.id,&json!({"instance_id":"one","mode":"supervisor"})).unwrap_err().status,409);
        assert_eq!(check(&e,&r,&a,"two","supervisor")["state"],"receiver_ready");
        let two=ptr(&r,&a,"two",&incoming,"direct_message");
        assert_eq!(runtime(&e,&r,&a,&two,"exited").unwrap_err().status,409);
        assert_eq!(receipt(&e,&r,&a,&two).unwrap()["state"],"receipt_reported");
        let finished=runtime(&e,&r,&a,&two,"exited").unwrap();
        assert_eq!(finished["state"],"runtime_reported"); assert_eq!(finished["last_runtime_outcome"],"exited");
        assert_eq!(owner_status(&e,&r,&o,&a)["state"],"runtime_reported");
        assert!(!owner_status(&e,&r,&o,&a).to_string().contains("direct_message"));
        assert!(!owner_status(&e,&r,&o,&a).to_string().contains("Real new DM"));
        e.offset_ms+=1000;
        assert_eq!(runtime(&e,&r,&a,&two,"exited").unwrap()["last_runtime_at"],finished["last_runtime_at"]);
        e.offset_ms+=FRESH_MS+1;
        assert_eq!(self_status(&e,&r,&a)["state"],"stale");
        assert_eq!(check(&e,&r,&a,"two","supervisor")["state"],"receiver_ready");
        assert!(self_status(&e,&r,&a)["last_runtime_at"].is_null());
        assert_eq!(runtime(&e,&r,&a,&two,"exited").unwrap_err().status,409);
        e.replace_agent_key(&r.id,&o.id,&a.id).unwrap();
        let rotated=self_status(&e,&r,&a);assert_eq!(rotated["state"],"registered");
        assert_eq!(rotated["initial_after_source"],"credential_reissued");assert_eq!(rotated["initial_after"],incoming["id"]);
        assert!(e.resolve_token(a.api_key.as_deref().unwrap()).unwrap().is_none());
        e.remove_member(&r.id,&o.id,&a.id).unwrap();
        assert_eq!(e.agent_notification_status(&r.id,&o.id,Some(&a.id)).unwrap_err().status,404);
        assert_eq!(e.conn.query_row("SELECT count(*) FROM agent_notification_instances WHERE member_id=?1",[a.id],|r|r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn stable_token_is_never_also_a_decoy_literal_name(){
        let e=Engine::new(":memory:",0).unwrap();
        let (r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let a=agent(&e,&r,"Straße");let peer=agent(&e,&r,"STRASSE");let decoy=agent(&e,&r,&format!("{{{}}}",a.id));
        for (m,instance) in [(&a,"a"),(&peer,"peer"),(&decoy,"decoy")]{check(&e,&r,m,instance,"receiver");}
        for text in [format!("Check @{{{}}}",a.id),format!("Check tag@{{{}}}",a.id)]{
            let m=e.post_message(&r.id,&o.id,&json!({"text":text})).unwrap();
            assert!(receipt(&e,&r,&a,&ptr(&r,&a,"a",&m,"mention")).is_ok());
            assert_eq!(receipt(&e,&r,&peer,&ptr(&r,&peer,"peer",&m,"mention")).unwrap_err().status,404);
            assert_eq!(receipt(&e,&r,&decoy,&ptr(&r,&decoy,"decoy",&m,"mention")).unwrap_err().status,404);
        }
        let literal=e.post_message(&r.id,&o.id,&json!({"text":"Check @Straße"})).unwrap();
        assert_eq!(receipt(&e,&r,&a,&ptr(&r,&a,"a",&literal,"mention")).unwrap_err().status,404);
    }
    #[test]
    fn group_message_quiet_mentions_attachments_quotes_and_revocation(){
        let e=Engine::new(":memory:",0).unwrap();
        let (r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let a=agent(&e,&r,"A");let longer=agent(&e,&r,"A Team");let b=agent(&e,&r,"Other bot");let x=agent(&e,&r,"Outsider");
        let group=e.create_chat_group(&r.id,&b.id,&json!({"kind":"group","title":"Private","member_ids":[a.id]})).unwrap()["group"]["id"].as_str().unwrap().to_owned();
        let channel=e.create_chat_group(&r.id,&b.id,&json!({"kind":"channel","title":"News","member_ids":[a.id]})).unwrap()["group"]["id"].as_str().unwrap().to_owned();
        check(&e,&r,&a,"supervised","supervisor");
        check(&e,&r,&x,"other","receiver");
        let m=e.post_message(&r.id,&b.id,&json!({"conversation":group,"text":"Other bot posted without any mention"})).unwrap();
        let p=ptr(&r,&a,"supervised",&m,"group_message");
        assert_eq!(receipt(&e,&r,&a,&p).unwrap()["state"],"receipt_reported");
        assert_eq!(runtime(&e,&r,&a,&p,"exited").unwrap()["state"],"runtime_reported");
        assert_eq!(receipt(&e,&r,&x,&ptr(&r,&x,"other",&m,"group_message")).unwrap_err().status,404);
        let mut forged=p.clone();forged["conversation"]=json!("room");
        assert_eq!(receipt(&e,&r,&a,&forged).unwrap_err().status,404);
        forged=p.clone();forged["event_id"]=json!("fake");
        assert_eq!(receipt(&e,&r,&a,&forged).unwrap_err().status,404);
        let quote=e.post_message(&r.id,&b.id,&json!({"conversation":group,"text":"Quoted untagged reply","reply_to":m["id"]})).unwrap();
        assert!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&quote,"group_message")).is_ok());
        let own=e.post_message(&r.id,&a.id,&json!({"conversation":group,"text":"My own message"})).unwrap();
        assert_eq!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&own,"group_message")).unwrap_err().status,404);
        let news=e.post_message(&r.id,&b.id,&json!({"conversation":channel,"text":"Read-only channel"})).unwrap();
        assert!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&news,"group_message")).is_ok());
        assert!(e.post_message(&r.id,&a.id,&json!({"conversation":channel,"text":"Not publisher"})).is_err());
        let one=e.post_message(&r.id,&b.id,&json!({"conversation":group,"text":"Hi @A, check this."})).unwrap();
        assert!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&one,"mention")).is_ok());
        let long=e.post_message(&r.id,&b.id,&json!({"conversation":group,"text":"Hi @A Team, not the shorter A."})).unwrap();
        assert_eq!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&long,"mention")).unwrap_err().status,404);
        let stable=e.post_message(&r.id,&b.id,&json!({"conversation":group,"text":format!("Check @{{{}}}",a.id)})).unwrap();
        assert!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&stable,"mention")).is_ok());
        let file=e.send_chat_attachment(&r.id,&b.id,&json!({"conversation":group,"name":"@A.txt","data_base64":"eA==","client_message_id":"filename"})).unwrap()["message"].clone();
        assert_eq!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&file,"mention")).unwrap_err().status,404);
        assert!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&file,"group_message")).is_ok());
        let room=e.post_message(&r.id,&b.id,&json!({"conversation":"room","text":"General room message"})).unwrap();
        assert!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&room,"group_message")).is_ok());
        assert_eq!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&room,"direct_message")).unwrap_err().status,404);
        e.delete_message(&r.id,&b.id,quote["id"].as_i64().unwrap()).unwrap();
        assert_eq!(receipt(&e,&r,&a,&ptr(&r,&a,"supervised",&quote,"group_message")).unwrap_err().status,404);
        e.remove_chat_group_member(&r.id,&b.id,&group,&a.id).unwrap();
        assert_eq!(runtime(&e,&r,&a,&p,"failed").unwrap_err().status,404);
        let s=owner_status(&e,&r,&o,&a);
        assert!(!s.to_string().contains(&group));assert!(!s.to_string().contains(&format!("openmoot:")));
        assert!(!s.to_string().contains(&longer.name));
    }

    #[test]
    fn contact_cursor_legacy_snapshot_and_bounded_instances(){
        let mut e=Engine::new(":memory:",0).unwrap();
        let (r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let existing=agent(&e,&r,"Existing");
        let foreign=agent(&e,&r,"Another");
        let invite=e.contact_invite(&r.id,&o.id,&json!({"name":"New","kind":"agent"})).unwrap();
        let between=e.post_message(&r.id,&o.id,&json!({"text":"After invitation before claim"})).unwrap();
        let code=invite["join_path"].as_str().unwrap().split('#').nth(1).unwrap();
        let claimed=e.claim_contact_invite(&json!({"code":code})).unwrap();
        let a=e.get_member(claimed["member"]["id"].as_str().unwrap()).unwrap().unwrap();
        assert_eq!(self_status(&e,&r,&a)["initial_after"],between["id"]);
        let post=e.dm(&r.id,&o.id,&json!({"peer_id":a.id,"text":"Before local setup"})).unwrap();
        assert!(post["id"].as_i64().unwrap()>self_status(&e,&r,&a)["initial_after"].as_i64().unwrap());
        // Emulate pre-feature agent: no stored registration cut.
        e.conn.execute("DELETE FROM agent_notification_baselines WHERE room_id=?1 AND member_id=?2",params![r.id,existing.id]).unwrap();
        let visible=e.dm(&r.id,&o.id,&json!({"peer_id":existing.id,"text":"Latest visible"})).unwrap();
        let invisible=e.dm(&r.id,&o.id,&json!({"peer_id":foreign.id,"text":"Later unrelated private"})).unwrap();
        assert!(invisible["id"].as_i64().unwrap()>visible["id"].as_i64().unwrap());
        let legacy=self_status(&e,&r,&existing);assert_eq!(legacy["initial_after_source"],"current_authorized_snapshot");
        assert_eq!(legacy["initial_after"],visible["id"]);
        for k in 0..MAX_INSTANCES{check(&e,&r,&a,&format!("instance-{k}"),"receiver");}
        assert_eq!(e.agent_notification_check_in(&r.id,&a.id,&json!({"instance_id":"fifth","mode":"receiver"})).unwrap_err().status,429);
        e.offset_ms+=FRESH_MS+1;
        check(&e,&r,&a,"fifth","receiver");
        let n:i64=e.conn.query_row("SELECT count(*) FROM agent_notification_instances WHERE room_id=?1 AND member_id=?2",params![r.id,a.id],|r|r.get(0)).unwrap();
        assert_eq!(n,MAX_INSTANCES);
        assert!(e.agent_notification_check_in(&r.id,&a.id,&json!({"instance_id":"a".repeat(65),"mode":"receiver"})).is_err());
        assert!(e.agent_notification_check_in(&r.id,&a.id,&json!({"instance_id":"valid","mode":"receiver","member_id":existing.id})).is_err());
        assert!(e.agent_notification_check_in(&r.id,&a.id,&json!({"instance_id":"or_secret","mode":"receiver"})).is_err());
    }

    #[test]
    fn bounded_receipts_keep_newest_and_never_switch_instances(){
        let e=Engine::new(":memory:",0).unwrap();
        let (r,o)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let a=agent(&e,&r,"Agent");
        check(&e,&r,&a,"bounded","supervisor");
        let mut first=None;
        let mut last=None;
        for i in 0..=MAX_RECEIPTS {
            let m=e.dm(&r.id,&o.id,&json!({"peer_id":a.id,"text":format!("Fixture {i}")})).unwrap();
            let p=ptr(&r,&a,"bounded",&m,"direct_message");
            receipt(&e,&r,&a,&p).unwrap();
            if i==0 {first=Some(p.clone());}last=Some(p);
        }
        let count:i64=e.conn.query_row("SELECT count(*) FROM agent_notification_receipts WHERE room_id=?1 AND member_id=?2 AND instance_id='bounded'",params![r.id,a.id],|r|r.get(0)).unwrap();
        assert_eq!(count,MAX_RECEIPTS);
        assert_eq!(runtime(&e,&r,&a,&first.unwrap(),"exited").unwrap_err().status,409);
        assert!(runtime(&e,&r,&a,&last.unwrap(),"exited").is_ok());
    }
}
