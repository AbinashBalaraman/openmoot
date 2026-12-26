use crate::engine::*;
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde_json::{json, Value};

const LEASE_MIN: i64 = 10;
const LEASE_MAX: i64 = 300;
const LEASE_DEFAULT: i64 = 60;
const MAX_CHECKPOINTS: i64 = 500;
const MAX_REVIEWS_PER_CHECKPOINT: i64 = 40;

fn txn(conn: &Connection) -> AResult<Transaction<'_>> {
    Transaction::new_unchecked(conn,TransactionBehavior::Immediate).map_err(db_err)
}
fn bound(body:&Value, field:&str, min:i64) -> AResult<i64> {
    body.get(field).and_then(Value::as_i64).filter(|n|*n>=min)
        .ok_or_else(||bad(format!("{field} must be an integer of at least {min}.")))
}
fn lease_seconds(body:&Value) -> AResult<i64> {
    match body.get("lease_seconds") {
        None=>Ok(LEASE_DEFAULT),
        Some(v)=>v.as_i64().filter(|n|(LEASE_MIN..=LEASE_MAX).contains(n))
            .ok_or_else(||bad("Lease duration must be a whole number from 10 through 300 seconds.")),
    }
}
fn exact(body:&Value,name:&str,max:usize) -> AResult<String> {
    body.get(name).and_then(Value::as_str).filter(|s|!s.trim().is_empty() && s.len()<=max)
        .map(str::to_owned).ok_or_else(||bad(format!("{name} must be non-empty UTF-8 text up to {max} bytes.")))
}
fn opt_text(body:&Value,name:&str,max:usize) -> AResult<Option<String>> {
    match body.get(name) {
        None|Some(Value::Null)=>Ok(None),
        Some(Value::String(v)) if v.len()<=max=>Ok(Some(v.clone()).filter(|s|!s.trim().is_empty())),
        _=>Err(bad(format!("{name} must be UTF-8 text up to {max} bytes."))),
    }
}
fn artifact_pair(body: &Value) -> AResult<Option<(i64,i64)>> {
    let Some(value) = body.get("artifact").filter(|v| !v.is_null()) else {return Ok(None);};
    if !value.as_object().is_some_and(|v| v.len()==2 && v.contains_key("file_id") && v.contains_key("revision")) {
        return Err(bad("Choose exactly one shared text file id and revision, or omit artifact."));
    }
    Ok(Some((bound(value,"file_id",1)?,bound(value,"revision",1)?)))
}

fn insert_artifact_metadata(record: &mut Value, row: &Row<'_>, index: usize) -> rusqlite::Result<()> {
    if let Some(id) = row.get::<_,Option<i64>>(index)? {
        record["artifact"] = json!({"file_id":id, "revision":row.get::<_,i64>(index+1)?,
                                  "name":row.get::<_,String>(index+2)?});
    }
    Ok(())
}

fn lease_key(body:&Value) -> AResult<(i64,String)> {
    let epoch=bound(body,"epoch",1)?;
    let token=body.get("lease_token").and_then(Value::as_str)
        .filter(|t|t.len()==64 && t.bytes().all(|c|c.is_ascii_hexdigit()))
        .ok_or_else(||bad("Supply the lease token returned on claim."))?;
    Ok((epoch,token.to_owned()))
}

fn active_review_replacement(db: &Connection, room: &str, task: i64, revision: i64) -> AResult<Option<Value>> {
    db.query_row(
        "SELECT g.reviewer_id,g.reviewer,g.revision,g.assigned_at,g.assigned_by
         FROM task_workflow_review_replacements g
         JOIN members m ON m.id=g.reviewer_id AND m.room_id=g.room_id AND m.kind='agent'
         WHERE g.id=(SELECT id FROM task_workflow_review_replacements
                     WHERE room_id=?1 AND task_id=?2 AND revision=?3 ORDER BY id DESC LIMIT 1)",
        params![room, task, revision],
        |r| Ok(json!({
            "reviewer_id": r.get::<_, String>(0)?, "reviewer": r.get::<_, String>(1)?,
            "revision": r.get::<_, i64>(2)?, "assigned_at": r.get::<_, String>(3)?,
            "assigned_by": r.get::<_, String>(4)?,
        })),
    ).optional().map_err(db_err)
}

fn present_member(db: &Connection, room: &str, member: &str) -> AResult<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM members WHERE room_id=?1 AND id=?2)",
        params![room, member], |r| r.get(0),
    ).map_err(db_err)
}

const GATE_COLUMNS: &str = "g.source_task_id,g.title,g.task_status,g.revision,g.review_state,g.ready,
    g.proof_epoch,g.proof_revision,g.proof_valid";

struct Gate {
    source_task_id: i64,
    title: Option<String>,
    status: String,
    revision: Option<i64>,
    review_state: String,
    ready: bool,
    proof_epoch: Option<i64>,
    proof_revision: Option<i64>,
    proof_valid: bool,
}

impl Gate {
    fn from_sql(row: &Row<'_>, start: usize) -> rusqlite::Result<Option<Self>> {
        let Some(source_task_id) = row.get(start)? else { return Ok(None); };
        Ok(Some(Self {
            source_task_id, title: row.get(start+1)?, status: row.get(start+2)?,
            revision: row.get(start+3)?, review_state: row.get(start+4)?, ready: row.get(start+5)?,
            proof_epoch: row.get(start+6)?, proof_revision: row.get(start+7)?, proof_valid: row.get(start+8)?,
        }))
    }

    fn as_json(&self) -> Value {
        json!({"task_id":self.source_task_id,"title":self.title,"task_status":self.status,
            "revision":self.revision,"review_state":self.review_state,"ready":self.ready})
    }

    fn allows_write(&self, epoch: i64) -> bool {
        self.ready && self.proof_valid && self.proof_epoch==Some(epoch)
            && self.proof_revision.is_some() && self.proof_revision==self.revision
    }
}

fn prerequisite(db: &Connection, room: &str, task: i64) -> AResult<Option<Gate>> {
    db.query_row(
        &format!("SELECT {GATE_COLUMNS} FROM task_workflow_prerequisite_states g
                  WHERE g.task_id=?1 AND g.room_id=?2"),
        params![task,room], |row| Gate::from_sql(row,0),
    ).optional().map(|row| row.flatten()).map_err(db_err)
}

fn ensure_prerequisite_proof(db: &Connection, room: &str, task: i64, epoch: i64) -> AResult<Option<Gate>> {
    let gate = prerequisite(db,room,task)?;
    if gate.as_ref().is_some_and(|g| !g.allows_write(epoch)) {
        return Err(conflict("The prerequisite proof changed after this claim. Release and claim again when it is ready."));
    }
    Ok(gate)
}

// Legacy encrypted stores may intentionally lack this additive table.
fn checkpoint_sources_installed(db: &Connection) -> AResult<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='task_workflow_checkpoint_sources')",
        [], |r| r.get(0),
    ).map_err(db_err)
}

// Project availability through the exact same-room source row. The persisted
// pointer survives source deletion, but the IDs do not appear in that view.
fn checkpoint_source_projection(db: &Connection) -> AResult<(&'static str, &'static str)> {
    if !checkpoint_sources_installed(db)? {
        return Ok((",0,NULL,NULL", ""));
    }
    Ok((",s.checkpoint_revision IS NOT NULL,src.task_id,src.revision",
        "LEFT JOIN task_workflow_checkpoint_sources s ON s.room_id=c.room_id
            AND s.task_id=c.task_id AND s.checkpoint_revision=c.revision
         LEFT JOIN task_workflow_checkpoints src ON src.room_id=s.room_id
            AND src.task_id=s.source_task_id AND src.revision=s.source_revision"))
}

fn insert_checkpoint_source(record: &mut Value, row: &Row<'_>, offset: usize) -> rusqlite::Result<()> {
    if row.get::<_,bool>(offset)? {
        let task: Option<i64> = row.get(offset+1)?;
        let revision: Option<i64> = row.get(offset+2)?;
        record["prerequisite_proof"] = match (task,revision) {
            (Some(task),Some(revision)) =>
                json!({"available":true,"source_task_id":task,"source_revision":revision}),
            _ => json!({"available":false}),
        };
    }
    Ok(())
}

fn workflow_row(db:&Connection,room:&str,actor:&str,task:i64,now:i64)->AResult<Value>{
    let role: String = db.query_row(
        "SELECT CASE WHEN EXISTS (SELECT 1 FROM human_guests WHERE member_id = members.id)
                 THEN 'guest' ELSE kind END FROM members WHERE room_id=?1 AND id=?2",
        params![room,actor], |r| r.get(0),
    ).optional().map_err(db_err)?.ok_or_else(||not_found("That member is not in this room."))?;
    let row=db.query_row(
        "SELECT t.title,t.status,w.brief,w.revision,w.enabled_by,w.enabled_at,w.reviewer_id,w.lease_epoch,
                w.lease_holder_id,w.lease_holder,w.lease_expires_ms
         FROM task_workflows w JOIN tasks t ON t.id=w.task_id AND t.room_id=w.room_id
         WHERE w.room_id=?1 AND w.task_id=?2",
        params![room,task], |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?,
            r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,Option<String>>(6)?,r.get::<_,i64>(7)?,
            r.get::<_,Option<String>>(8)?,r.get::<_,Option<String>>(9)?,r.get::<_,Option<i64>>(10)?)),
    ).optional().map_err(db_err)?.ok_or_else(||not_found("There is no enabled workflow on that room task."))?;
    let (source_columns,source_join) = checkpoint_source_projection(db)?;
    let checkpoint=db.query_row(
        &format!("SELECT c.revision,c.author_id,c.author,c.result,c.evidence,c.next_step,c.blocker,c.recorded_at,c.lease_epoch,
                a.file_id,a.file_revision,a.name{source_columns}
         FROM task_workflow_checkpoints c
         LEFT JOIN task_workflow_artifacts a ON a.room_id=c.room_id AND a.task_id=c.task_id AND a.checkpoint_revision=c.revision
         {source_join}
         WHERE c.room_id=?1 AND c.task_id=?2 AND c.revision=?3"),
        params![room,task,row.3], |r|{
            let mut record=json!({
                "revision":r.get::<_,i64>(0)?,"author_id":r.get::<_,String>(1)?,"author":r.get::<_,String>(2)?,
                "result":r.get::<_,String>(3)?,"evidence":r.get::<_,Option<String>>(4)?,
                "next":r.get::<_,String>(5)?,"blocker":r.get::<_,Option<String>>(6)?,
                "recorded_at":r.get::<_,String>(7)?,"epoch":r.get::<_,i64>(8)?
            });
            insert_artifact_metadata(&mut record,r,9)?;
            insert_checkpoint_source(&mut record,r,12)?;
            Ok(record)
        },
    ).optional().map_err(db_err)?;
    let review=db.query_row(
        "SELECT id,revision,reviewer_id,reviewer,verdict,note,recorded_at FROM task_workflow_reviews
         WHERE room_id=?1 AND task_id=?2 AND revision=?3 ORDER BY id DESC LIMIT 1",
        params![room,task,row.3], |r|Ok(json!({
            "id":r.get::<_,i64>(0)?,"revision":r.get::<_,i64>(1)?,"reviewer_id":r.get::<_,String>(2)?,
            "reviewer":r.get::<_,String>(3)?,"verdict":r.get::<_,String>(4)?,
            "note":r.get::<_,String>(5)?,"recorded_at":r.get::<_,String>(6)?
        })),
    ).optional().map_err(db_err)?;
    let gate = prerequisite(db,room,task)?;
    let mut lease=match (&row.8,row.10) {
        (Some(holder),Some(expiry)) if expiry>now && !matches!(row.1.as_str(),"done"|"cancelled") =>
            Some(json!({"epoch":row.7,"holder_id":holder,"holder":row.9,
                "expires_at":DateTime::<Utc>::from_timestamp_millis(expiry).map(iso),"mine":holder==actor})),
        _=>None,
    };
    if let (Some(lease),Some(gate)) = (&mut lease,&gate) {
        if gate.proof_epoch==Some(row.7) {
            lease["prerequisite_revision"]=json!(gate.proof_revision);
        }
    }
    let live=!matches!(row.1.as_str(),"done"|"cancelled");
    let worker=matches!(role.as_str(),"owner"|"agent");
    let author=checkpoint.as_ref().and_then(|c|c["author_id"].as_str());
    let replacement = match checkpoint.as_ref() {
        Some(_) => active_review_replacement(db, room, task, row.3)?,
        None => None,
    };
    let replacement_actor = replacement.as_ref().and_then(|r| r["reviewer_id"].as_str());
    let can_replace = if live && role == "owner" && author == Some(actor)
        && review.is_none() && replacement.is_none()
    {
        match row.6.as_deref() {
            Some(original) => !present_member(db, room, original)?,
            None => false,
        }
    } else {
        false
    };
    let capabilities=json!({
        "claim":live && worker && lease.is_none() && gate.as_ref().is_none_or(|g|g.ready),
        "write":live && worker && lease.as_ref().is_some_and(|v|v["mine"]==true)
            && gate.as_ref().is_none_or(|g|g.allows_write(row.7)),
        "review":live && author.is_some_and(|a|a!=actor) &&
            (role=="owner" || row.6.as_deref()==Some(actor) || replacement_actor==Some(actor)),
        "replace_reviewer":can_replace
    });
    let mut value=json!({"task_id":task,"title":row.0,"task_status":row.1,"brief":row.2,
        "revision":row.3,"enabled_by":row.4,"enabled_at":row.5,"reviewer_id":row.6,
        "checkpoint":checkpoint,"review":review,"review_replacement":replacement,
        "lease":lease,"lease_epoch":row.7,"capabilities":capabilities});
    if let Some(gate)=gate {
        value["prerequisite"]=gate.as_json();
    }
    Ok(value)
}

fn ensure_worker(e:&Engine,room:&str,member:&str)->AResult<Member>{
    let m=e.ensure_member(room,member)?;
    if !matches!(m.kind.as_str(),"agent"|"owner"){
        return Err(forbidden("Only the room owner or an agent can lease a workflow."));
    }
    Ok(m)
}

fn ensure_queue_reader(e: &Engine, room: &str, member: &str) -> AResult<()> {
    let actor = e.ensure_member(room, member)?;
    if !matches!(actor.kind.as_str(), "owner" | "agent") {
        return Err(forbidden("The handoff queue is visible to the room owner and agents."));
    }
    Ok(())
}

fn next_claimable_workflow(db: &Connection, room: &str, now_ms: i64) -> AResult<Option<i64>> {
    db.query_row(
        "SELECT w.task_id FROM task_workflows w JOIN tasks t ON t.id=w.task_id AND t.room_id=w.room_id
         LEFT JOIN task_workflow_prerequisite_states g ON g.task_id=w.task_id AND g.room_id=w.room_id
         WHERE w.room_id=?1 AND t.status IN ('open','taken')
           AND (w.lease_expires_ms IS NULL OR w.lease_expires_ms<=?2)
           AND (g.task_id IS NULL OR g.ready=1)
         ORDER BY t.due IS NULL,t.due,t.id LIMIT 1",
        params![room, now_ms],
        |r| r.get(0),
    )
    .optional()
    .map_err(db_err)
}

fn verify_lease(db:&Connection,room:&str,member:&str,task:i64,epoch:i64,token:&str,now:i64)->AResult<i64>{
    let row=db.query_row(
        "SELECT w.revision,w.lease_epoch,w.lease_token,w.lease_holder_id,w.lease_expires_ms,t.status
         FROM task_workflows w JOIN tasks t ON t.id=w.task_id AND t.room_id=w.room_id
         WHERE w.room_id=?1 AND w.task_id=?2",params![room,task],|r|Ok((
             r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,Option<String>>(2)?,
             r.get::<_,Option<String>>(3)?,r.get::<_,Option<i64>>(4)?,r.get::<_,String>(5)?
         )),
    ).optional().map_err(db_err)?.ok_or_else(||not_found("There is no enabled workflow on that room task."))?;
    if matches!(row.5.as_str(),"done"|"cancelled") {
        return Err(conflict("The task is closed."));
    }
    let same_token=row.2.as_deref().is_some_and(|saved| {
        saved.len()==token.len() &&
            saved.bytes().zip(token.bytes()).fold(0u8,|diff,(a,b)|diff|(a^b))==0
    });
    if row.1!=epoch || !same_token || row.3.as_deref()!=Some(member)
        || !row.4.is_some_and(|until|until>now) {
        return Err(conflict("The workflow lease is stale, expired or not held by this member."));
    }
    Ok(row.0)
}

// Explicit conversation-bridge writes must match the original immutable
// shared source inside the same transaction as the handoff mutation.
fn check_chat_bridge(db:&Connection,room:&str,task:i64,body:&Value)->AResult<bool>{
    let Some(source)=body.get("source_chat_message_id") else{return Ok(false)};
    let id=source.as_i64().filter(|id|*id>0).ok_or_else(||bad("A chat bridge source ID must be positive."))?;
    let exact:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_chat_sources s JOIN messages m
          ON m.room_id=s.room_id AND m.id=s.message_id
          WHERE s.room_id=?1 AND s.task_id=?2 AND s.message_id=?3
            AND m.conversation='room' AND m.kind='chat' AND m.deleted_at IS NULL
            AND m.poll_json IS NULL AND m.author_id IS NOT NULL)",
        params![room,task,id],|r|r.get(0)).map_err(db_err)?;
    if !exact{return Err(conflict("The linked shared message is no longer available for this chat action."))}
    Ok(true)
}
impl Engine {
    pub fn enable_workflow(&self,room:&str,member:&str,task:i64,body:&Value)->AResult<Value>{
        let brief=exact(body,"brief",8_000)?;
        let tx=txn(&self.conn)?;
        if self.ensure_member(room,member)?.kind!="owner" {
            return Err(forbidden("Only the room owner can enable a workflow on a task."));
        }
        check_chat_bridge(&tx,room,task,body)?;
        let reviewer=opt_text(body,"reviewer",160)?.map(|r| {
            self.find_member(room,r.trim())?.ok_or_else(||not_found("No such reviewer in this room."))
        }).transpose()?.map(|m|m.id);
        let status=tx.query_row("SELECT status FROM tasks WHERE room_id=?1 AND id=?2",
            params![room,task],|r|r.get::<_,String>(0)).optional().map_err(db_err)?
            .ok_or_else(||not_found("No such task in this room."))?;
        if matches!(status.as_str(),"done"|"cancelled"){
            return Err(conflict("Enable a workflow only on a live task."));
        }
        let source = body.get("prerequisite_task_id").map(|value| {
            let source = value.as_i64().filter(|id|*id>0)
                .ok_or_else(||bad("prerequisite_task_id must be a positive task ID."))?;
            if source==task {return Err(bad("A handoff cannot require itself."));}
            let source_status: String = tx.query_row(
                "SELECT task_status FROM task_workflow_prerequisite_proofs WHERE room_id=?1 AND task_id=?2",
                params![room,source], |r|r.get(0),
            ).optional().map_err(db_err)?
                .ok_or_else(||not_found("No enabled prerequisite handoff with that task ID in this room."))?;
            if source_status=="cancelled" {return Err(conflict("Choose a prerequisite that is not Cancelled."));}
            Ok(source)
        }).transpose()?;
        let now=self.now();
        let changed=tx.execute("INSERT INTO task_workflows(room_id,task_id,brief,enabled_by,enabled_at,reviewer_id)
            VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(task_id) DO NOTHING",
            params![room,task,brief,member,iso(now),reviewer]).map_err(db_err)?;
        if changed==0 {return Err(conflict("This workflow already has an immutable original brief."));}
        if let Some(source) = source {
            tx.execute(
                "INSERT INTO task_workflow_prerequisites(task_id,room_id,source_task_id) VALUES(?1,?2,?3)",
                params![task,room,source],
            ).map_err(db_err)?;
        }
        let workflow=workflow_row(&tx,room,member,task,now.timestamp_millis())?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"workflow":workflow}))
    }

    pub fn get_workflow(&self,room:&str,member:&str,task:i64)->AResult<Value>{
        self.ensure_member(room,member)?;
        let task_exists=self.conn.query_row("SELECT 1 FROM tasks WHERE room_id=?1 AND id=?2",
            params![room,task], |_|Ok(())).optional().map_err(db_err)?.is_some();
        if !task_exists {return Err(not_found("No such task in this room."));}
        let workflow=match workflow_row(&self.conn,room,member,task,self.now().timestamp_millis()) {
            Ok(v)=>Some(v), Err(e) if e.status==404=>None, Err(e)=>return Err(e),
        };
        Ok(json!({"workflow":workflow}))
    }

    pub fn list_workflows(&self,room:&str,member:&str)->AResult<Value>{
        self.ensure_member(room,member)?;
        let mut st=self.conn.prepare(
            "SELECT w.task_id FROM task_workflows w JOIN tasks t ON t.id=w.task_id AND t.room_id=w.room_id
             WHERE w.room_id=?1 ORDER BY CASE WHEN t.status IN ('done','cancelled') THEN 1 ELSE 0 END,
             t.due IS NULL,t.due,t.id LIMIT 100").map_err(db_err)?;
        let ids=st.query_map(params![room],|r|r.get(0)).map_err(db_err)?
            .collect::<rusqlite::Result<Vec<i64>>>().map_err(db_err)?;
        let now=self.now().timestamp_millis();
        let rows=ids.into_iter().map(|id|workflow_row(&self.conn,room,member,id,now)).collect::<AResult<Vec<_>>>()?;
        Ok(json!({"workflows":rows}))
    }

    /// Only current, unreviewed checkpoints this authenticated member can review.
    /// The projection is advisory: ordinary detail and review still check live state.
    pub fn review_attention(&self, room: &str, member: &str, after: Option<i64>) -> AResult<Value> {
        if after.is_some_and(|id| id < 1) {
            return Err(bad("After must be a positive task ID."));
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred).map_err(db_err)?;
        let actor = self.ensure_member(room,member)?;
        const LIMIT: usize = 20;
        let mut items = {
            let mut st = tx.prepare(
                "SELECT t.id,t.title,c.revision FROM task_workflows w
                 JOIN tasks t ON t.room_id=w.room_id AND t.id=w.task_id
                 JOIN task_workflow_checkpoints c ON c.room_id=w.room_id AND c.task_id=w.task_id AND c.revision=w.revision
                 WHERE w.room_id=?1 AND w.task_id>?4 AND t.status NOT IN ('done','cancelled')
                   AND c.author_id<>?2
                   AND (?3 OR w.reviewer_id=?2 OR EXISTS (
                        SELECT 1 FROM task_workflow_review_replacements g
                        JOIN members m ON m.id=g.reviewer_id AND m.room_id=g.room_id AND m.kind='agent'
                        WHERE g.id=(SELECT id FROM task_workflow_review_replacements
                            WHERE room_id=w.room_id AND task_id=w.task_id AND revision=w.revision ORDER BY id DESC LIMIT 1)
                        AND g.reviewer_id=?2
                   ))
                   AND NOT EXISTS (SELECT 1 FROM task_workflow_reviews r
                       WHERE r.room_id=w.room_id AND r.task_id=w.task_id AND r.revision=w.revision)
                 ORDER BY w.task_id ASC LIMIT ?5"
            ).map_err(db_err)?;
            let rows = st.query_map(params![room,member,actor.kind=="owner",after.unwrap_or(0),LIMIT+1],
                |r| Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(2)?)))
                .map_err(db_err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?
        };
        let next_after = if items.len()>LIMIT {
            items.truncate(LIMIT);
            items.last().map(|item|item.0)
        } else {None};
        let items:Vec<_> = items.into_iter().map(|(id,title,revision)| json!({
            "task_id":id,"title":title,"revision":revision
        })).collect();
        tx.commit().map_err(db_err)?;
        Ok(json!({"items":items,"next_after":next_after}))
    }

    /// Lightweight readiness hint for an already connected member. This
    /// uses the same query as the queue and atomic claim-next, not a second
    /// definition of which task is eligible.
    pub fn next_ready_handoff_id(&self, room: &str, member: &str) -> AResult<Option<i64>> {
        ensure_queue_reader(self, room, member)?;
        next_claimable_workflow(&self.conn, room, self.now().timestamp_millis())
    }

    /// A bounded, read-only view of active work. The next-task preview is
    /// advisory: claim-next rechecks the same rule in its write transaction.
    pub fn get_task_handoff_queue(&self, room: &str, member: &str) -> AResult<Value> {
        const MAX_ITEMS: usize = 100;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)
            .map_err(db_err)?;
        ensure_queue_reader(self, room, member)?;
        let now = self.now();
        let now_ms = now.timestamp_millis();
        let next_task_id = next_claimable_workflow(&tx, room, now_ms)?;
        let mut items = {
            let mut st = tx.prepare(&format!(
                "SELECT t.id,t.title,t.status,t.assignee_name,w.revision,
                        w.lease_holder,w.lease_expires_ms,COALESCE(c.blocker IS NOT NULL,0),
                        (SELECT r.verdict FROM task_workflow_reviews r
                         WHERE r.room_id=t.room_id AND r.task_id=t.id AND r.revision=w.revision
                         ORDER BY r.id DESC LIMIT 1), {GATE_COLUMNS}
                 FROM tasks t
                 LEFT JOIN task_workflows w ON w.task_id=t.id AND w.room_id=t.room_id
                 LEFT JOIN task_workflow_checkpoints c
                      ON c.task_id=t.id AND c.room_id=t.room_id AND c.revision=w.revision
                 LEFT JOIN task_workflow_prerequisite_states g ON g.task_id=t.id AND g.room_id=t.room_id
                 WHERE t.room_id=?1 AND t.status IN ('open','taken','stuck')
                 ORDER BY CASE WHEN t.id=?2 THEN 0
                               WHEN t.status='stuck' THEN 1 WHEN t.status='taken' THEN 2
                               ELSE 3 END,
                          t.updated_at DESC,t.id DESC
                 LIMIT ?3",
            )).map_err(db_err)?;
            let rows = st.query_map(params![room, next_task_id, (MAX_ITEMS + 1) as i64], |r| {
                let status: String = r.get(2)?;
                let revision: Option<i64> = r.get(4)?;
                let expires_ms: Option<i64> = r.get(6)?;
                let holder = if expires_ms.is_some_and(|ms| ms > now_ms) {
                    Some(json!({
                        "name": r.get::<_, Option<String>>(5)?,
                        "expires_at": expires_ms.and_then(DateTime::<Utc>::from_timestamp_millis).map(iso)
                    }))
                } else {
                    None
                };
                let review = match revision {
                    None => "not_enabled",
                    Some(0) => "no_checkpoint",
                    Some(_) => match r.get::<_, Option<String>>(8)?.as_deref() {
                        Some("verified") => "verified",
                        Some("needs_work") => "needs_work",
                        _ => "awaiting_review",
                    }
                };
                let gate = Gate::from_sql(r,9)?;
                let resume = match revision {
                    None => "not_enabled",
                    Some(_) if holder.is_some() => "held",
                    Some(_) if gate.as_ref().is_some_and(|g|!g.ready) => "waiting_prerequisite",
                    Some(_) if status == "stuck" => "manual_only",
                    Some(_) => "ready",
                };
                let mut item = json!({
                    "task_id": r.get::<_, i64>(0)?,
                    "title": r.get::<_, String>(1)?,
                    "task_status": status,
                    "assignee": r.get::<_, Option<String>>(3)?,
                    "workflow_enabled": revision.is_some(),
                    "holder": holder,
                    "revision": revision,
                    "review_state": review,
                    "resume_state": resume,
                    "has_blocker": r.get::<_, bool>(7)?,
                });
                if let Some(gate)=gate {
                    item["prerequisite"]=gate.as_json();
                }
                Ok(item)
            }).map_err(db_err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?
        };
        let has_more = items.len() > MAX_ITEMS;
        items.truncate(MAX_ITEMS);
        tx.commit().map_err(db_err)?;
        Ok(json!({"as_of": iso(now), "next_task_id": next_task_id, "items": items, "has_more": has_more}))
    }

    pub fn list_prerequisite_options(&self, room: &str, member: &str, query: Option<&str>) -> AResult<Value> {
        if self.ensure_member(room,member)?.kind!="owner" {
            return Err(forbidden("Only the room owner can choose a handoff prerequisite."));
        }
        if query.is_some_and(|q|q.chars().count()>120) {
            return Err(bad("Prerequisite search is limited to 120 characters."));
        }
        let query = query.filter(|q|!q.trim().is_empty());
        let id = query.and_then(|q|q.parse::<i64>().ok().filter(|n|*n>0 && n.to_string()==q));
        let mut st = self.conn.prepare(
            "SELECT task_id,title,task_status,revision,review_state,ready
             FROM task_workflow_prerequisite_proofs
             WHERE room_id=?1 AND task_status<>'cancelled'
             AND (?2 IS NULL OR task_id=?3 OR instr(lower(title),lower(?2))>0)
             ORDER BY updated_at DESC,task_id DESC LIMIT 51",
        ).map_err(db_err)?;
        let mut options = st.query_map(params![room,query,id], |r| {
            Ok(json!({"task_id":r.get::<_,i64>(0)?,"title":r.get::<_,String>(1)?,
                "task_status":r.get::<_,String>(2)?,"revision":r.get::<_,i64>(3)?,
                "review_state":r.get::<_,String>(4)?,"ready":r.get::<_,bool>(5)?}))
        }).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        let has_more = options.len()>50;
        options.truncate(50);
        Ok(json!({"options":options,"has_more":has_more}))
    }

    pub fn claim_workflow(&self,room:&str,member:&str,task:Option<i64>,body:&Value)->AResult<Value>{
        let seconds=lease_seconds(body)?;
        let tx=txn(&self.conn)?;
        let actor=ensure_worker(self,room,member)?;
        let now=self.now().timestamp_millis();
        let task=if let Some(id)=task {id} else {
            next_claimable_workflow(&tx, room, now)?
                .ok_or_else(|| not_found("No eligible workflow is ready to claim."))?
        };
        // Check membership and task scope before the atomic update. No
        // scheduler, worker start or ordinary task assignment happens here.
        workflow_row(&tx,room,member,task,now)?;
        let gate = prerequisite(&tx,room,task)?;
        if gate.as_ref().is_some_and(|g|!g.ready) {
            return Err(conflict("This handoff is waiting for its prerequisite task to be Done with the current checkpoint verified."));
        }
        let token=random_hex(32);
        let updated=tx.execute(
            "UPDATE task_workflows SET lease_epoch=lease_epoch+1,lease_token=?1,lease_holder_id=?2,
               lease_holder=?3,lease_expires_ms=?4
             WHERE room_id=?5 AND task_id=?6 AND (lease_expires_ms IS NULL OR lease_expires_ms<=?7)
             AND EXISTS (SELECT 1 FROM tasks WHERE id=?6 AND room_id=?5 AND status NOT IN ('done','cancelled'))",
            params![token,member,actor.name,now+seconds*1000,room,task,now],
        ).map_err(db_err)?;
        if updated!=1{return Err(conflict("This workflow already has a live holder or its task is closed."));}
        if let Some(gate) = gate {
            tx.execute(
                "UPDATE task_workflow_prerequisites SET proof_epoch=(SELECT lease_epoch FROM task_workflows
                   WHERE task_id=?1 AND room_id=?2),proof_revision=?3,proof_valid=1
                 WHERE task_id=?1 AND room_id=?2",
                params![task,room,gate.revision],
            ).map_err(db_err)?;
        }
        let workflow=workflow_row(&tx,room,member,task,now)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"workflow":workflow,"lease_token":token}))
    }

    /// Read the token for a previously accepted browser attempt. The caller
    /// must first match the in-process receipt while holding the engine lock.
    pub fn read_claim_attempt(&self,room:&str,member:&str,task:i64,epoch:i64)->AResult<Value>{
        let missing=||not_found("No matching live claim attempt.");
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Deferred).map_err(db_err)?;
        ensure_worker(self,room,member).map_err(|_|missing())?;
        let now=self.now().timestamp_millis();
        let token=tx.query_row(
            "SELECT w.lease_token FROM task_workflows w
             JOIN tasks t ON t.room_id=w.room_id AND t.id=w.task_id
             WHERE w.room_id=?1 AND w.task_id=?2 AND w.lease_holder_id=?3 AND w.lease_epoch=?4
               AND w.lease_expires_ms>?5 AND w.lease_token IS NOT NULL AND t.status NOT IN ('done','cancelled')",
            params![room,task,member,epoch,now], |r|r.get::<_,String>(0),
        ).optional().map_err(db_err)?.ok_or_else(missing)?;
        ensure_prerequisite_proof(&tx,room,task,epoch).map_err(|err| if err.status==409 {missing()} else {err})?;
        let workflow=workflow_row(&tx,room,member,task,now)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"workflow":workflow,"lease_token":token}))
    }

    pub fn renew_workflow(&self,room:&str,member:&str,task:i64,body:&Value)->AResult<Value>{
        let (epoch,token)=lease_key(body)?;
        let seconds=lease_seconds(body)?;
        let tx=txn(&self.conn)?;
        ensure_worker(self,room,member)?;
        let now=self.now().timestamp_millis();
        verify_lease(&tx,room,member,task,epoch,&token,now)?;
        ensure_prerequisite_proof(&tx,room,task,epoch)?;
        tx.execute("UPDATE task_workflows SET lease_expires_ms=?1 WHERE room_id=?2 AND task_id=?3",
            params![now+seconds*1000,room,task]).map_err(db_err)?;
        let workflow=workflow_row(&tx,room,member,task,now)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"workflow":workflow}))
    }

    pub fn release_workflow(&self,room:&str,member:&str,task:i64,body:&Value)->AResult<Value>{
        let (epoch,token)=lease_key(body)?;
        let tx=txn(&self.conn)?;
        ensure_worker(self,room,member)?;
        let now=self.now().timestamp_millis();
        verify_lease(&tx,room,member,task,epoch,&token,now)?;
        tx.execute("UPDATE task_workflows SET lease_token=NULL,lease_holder_id=NULL,lease_holder=NULL,lease_expires_ms=NULL
            WHERE room_id=?1 AND task_id=?2",params![room,task]).map_err(db_err)?;
        let workflow=workflow_row(&tx,room,member,task,now)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"workflow":workflow}))
    }

    pub fn write_workflow_checkpoint(&self,room:&str,member:&str,task:i64,body:&Value)->AResult<Value>{
        let (epoch,token)=lease_key(body)?;
        let expected=bound(body,"expected_revision",0)?;
        let result=exact(body,"result",4_000)?;
        let next=exact(body,"next",4_000)?;
        let evidence=opt_text(body,"evidence",4_000)?;
        let artifact=artifact_pair(body)?;
        let blocker=opt_text(body,"blocker",4_000)?;
        let tx=txn(&self.conn)?;
        let actor=ensure_worker(self,room,member)?;
        let now=self.now();
        let current=verify_lease(&tx,room,member,task,epoch,&token,now.timestamp_millis())?;
        let gate=ensure_prerequisite_proof(&tx,room,task,epoch)?;
        if current!=expected {return Err(conflict(format!("Current checkpoint revision is {current}; reread before saving.")));}
        if current>=MAX_CHECKPOINTS {return Err(conflict("This task reached its 500-checkpoint limit."));}
        let selected = if let Some((fid,rev))=artifact {
            let name: String = tx.query_row(
                "SELECT f.name FROM files f WHERE f.room_id=?1 AND f.id=?2
                 AND ((?3=1 AND f.text_content IS NOT NULL) OR EXISTS (
                   SELECT 1 FROM file_revisions v WHERE v.room_id=f.room_id AND v.file_id=f.id AND v.revision=?3))",
                params![room,fid,rev], |r|r.get(0),
            ).optional().map_err(db_err)?.ok_or_else(||not_found("No such shared text file revision in this room."))?;
            Some((fid,rev,name))
        } else {None};
        let revision=current+1;
        tx.execute("INSERT INTO task_workflow_checkpoints(room_id,task_id,revision,author_id,author,result,evidence,next_step,blocker,recorded_at,lease_epoch)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![room,task,revision,member,actor.name,result,evidence,next,blocker,iso(now),epoch]).map_err(db_err)?;
        if let Some((fid,rev,name)) = selected {
            tx.execute("INSERT INTO task_workflow_artifacts(room_id,task_id,checkpoint_revision,file_id,file_revision,name)
                VALUES(?1,?2,?3,?4,?5,?6)",params![room,task,revision,fid,rev,name]).map_err(db_err)?;
        }
        if let Some((source_task,source_revision)) = gate.and_then(|g|g.proof_revision.map(|r|(g.source_task_id,r))) {
            if checkpoint_sources_installed(&tx)? {
                tx.execute("INSERT INTO task_workflow_checkpoint_sources
                    (room_id,task_id,checkpoint_revision,source_task_id,source_revision) VALUES(?1,?2,?3,?4,?5)",
                    params![room,task,revision,source_task,source_revision]).map_err(db_err)?;
            }
        }
        tx.execute("UPDATE task_workflows SET revision=?1 WHERE room_id=?2 AND task_id=?3",params![revision,room,task]).map_err(db_err)?;
        let workflow=workflow_row(&tx,room,member,task,now.timestamp_millis())?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"workflow":workflow}))
    }

    /// Read immutable workflow checkpoints and the latest review of each
    /// exact revision. The cursor is exclusive and never changes state.
    pub fn list_workflow_history(
        &self,
        room: &str,
        member: &str,
        task: i64,
        before: Option<i64>,
        limit: Option<i64>,
    ) -> AResult<Value> {
        if before.is_some_and(|n| n < 1) {
            return Err(bad("Before must be a positive revision number."));
        }
        let limit = limit.unwrap_or(20);
        if !(1..=50).contains(&limit) {
            return Err(bad("History limit must be between 1 and 50."));
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)
            .map_err(db_err)?;
        self.ensure_member(room, member)?;
        let current_revision: i64 = tx.query_row(
            "SELECT revision FROM task_workflows WHERE room_id=?1 AND task_id=?2",
            params![room, task], |r| r.get(0),
        ).optional().map_err(db_err)?
            .ok_or_else(|| not_found("There is no enabled workflow on that room task."))?;
        let (source_columns,source_join)=checkpoint_source_projection(&tx)?;
        let mut entries = {
            let mut st = tx.prepare(
                &format!("SELECT c.revision,c.author_id,c.author,c.result,c.evidence,c.next_step,c.blocker,
                        c.recorded_at,c.lease_epoch,r.id,r.reviewer_id,r.reviewer,r.verdict,r.note,r.recorded_at,
                        a.file_id,a.file_revision,a.name{source_columns}
                 FROM task_workflow_checkpoints c
                 LEFT JOIN task_workflow_artifacts a ON a.room_id=c.room_id AND a.task_id=c.task_id AND a.checkpoint_revision=c.revision
                 {source_join}
                 LEFT JOIN task_workflow_reviews r ON r.id=(
                    SELECT rr.id FROM task_workflow_reviews rr
                    WHERE rr.task_id=c.task_id AND rr.room_id=c.room_id AND rr.revision=c.revision
                    ORDER BY rr.id DESC LIMIT 1
                 )
                 WHERE c.room_id=?1 AND c.task_id=?2 AND (?3 IS NULL OR c.revision<?3)
                 ORDER BY c.revision DESC LIMIT ?4"),
            ).map_err(db_err)?;
            let rows = st.query_map(params![room, task, before, limit + 1], |r| {
                let revision: i64 = r.get(0)?;
                let review = match r.get::<_,Option<i64>>(9)? {
                    Some(id) => Some(json!({
                        "id":id,"revision":revision,"reviewer_id":r.get::<_,String>(10)?,
                        "reviewer":r.get::<_,String>(11)?,"verdict":r.get::<_,String>(12)?,
                        "note":r.get::<_,String>(13)?,"recorded_at":r.get::<_,String>(14)?
                    })),
                    None => None,
                };
                let mut record=json!({
                    "revision":revision,"author_id":r.get::<_,String>(1)?,"author":r.get::<_,String>(2)?,
                    "result":r.get::<_,String>(3)?,"evidence":r.get::<_,Option<String>>(4)?,
                    "next":r.get::<_,String>(5)?,"blocker":r.get::<_,Option<String>>(6)?,
                    "recorded_at":r.get::<_,String>(7)?,"epoch":r.get::<_,i64>(8)?,"review":review
                });
                insert_artifact_metadata(&mut record,r,15)?;
                insert_checkpoint_source(&mut record,r,18)?;
                Ok(record)
            }).map_err(db_err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?
        };
        let next_before = if entries.len() > limit as usize {
            entries.truncate(limit as usize);
            entries.last().and_then(|row| row["revision"].as_i64())
        } else {
            None
        };
        tx.commit().map_err(db_err)?;
        Ok(json!({"task_id":task,"current_revision":current_revision,
            "entries":entries,"next_before":next_before}))
    }

    /// Restore independent review without reopening or replacing the actual checkpoint.
    pub fn replace_workflow_reviewer(&self, room: &str, member: &str, task: i64, body: &Value) -> AResult<Value> {
        let expected = bound(body, "expected_revision", 1)?;
        let replacement_id = exact(body, "reviewer_id", 160)?;
        let tx = txn(&self.conn)?;
        let actor = self.ensure_member(room, member)?;
        if actor.kind != "owner" {
            return Err(forbidden("Only the room owner can replace a departed reviewer."));
        }
        let now = self.now();
        let current = workflow_row(&tx, room, member, task, now.timestamp_millis())?;
        if current["revision"].as_i64() != Some(expected) {
            return Err(conflict("The workflow checkpoint changed; reread the current revision before assigning a reviewer."));
        }
        if current["capabilities"]["replace_reviewer"] != true {
            return Err(conflict("Replacement requires an unreviewed owner-authored checkpoint with a departed designated reviewer and no active replacement."));
        }
        let replacement = self.ensure_member(room, &replacement_id)?;
        if !matches!(replacement.kind.as_str(), "agent" | "guest") || replacement.id == actor.id {
            return Err(bad("Choose an independent agent or guest in this room by member ID."));
        }
        tx.execute(
            "INSERT INTO task_workflow_review_replacements(room_id,task_id,revision,reviewer_id,reviewer,assigned_at,assigned_by)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![room, task, expected, replacement.id, replacement.name, iso(now), actor.id],
        ).map_err(db_err)?;
        let workflow = workflow_row(&tx, room, member, task, now.timestamp_millis())?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"workflow":workflow}))
    }

    pub fn review_workflow(&self,room:&str,member:&str,task:i64,body:&Value)->AResult<Value>{
        let expected=bound(body,"expected_revision",1)?;
        let verdict=body.get("verdict").and_then(Value::as_str)
            .filter(|v|matches!(*v,"verified"|"needs_work")).ok_or_else(||bad("Review verdict must be verified or needs_work."))?;
        let note=exact(body,"note",4_000)?;
        let tx=txn(&self.conn)?;
        let actor=self.ensure_member(room,member)?;
        let now=self.now();
        let current=workflow_row(&tx,room,member,task,now.timestamp_millis())?;
        if actor.kind!="owner" && current["reviewer_id"].as_str()!=Some(member)
            && current["review_replacement"]["reviewer_id"].as_str()!=Some(member) {
            return Err(forbidden("Only the room owner or designated reviewer can review this workflow."));
        }
        if current["task_status"].as_str().is_some_and(|s|matches!(s,"done"|"cancelled")){
            return Err(conflict("The task is closed."));
        }
        if current["revision"].as_i64()!=Some(expected){
            return Err(conflict("The workflow checkpoint changed; reread the current revision before reviewing."));
        }
        if current["checkpoint"]["author_id"].as_str()==Some(member){
            return Err(forbidden("Reviewers cannot verify or reject their own checkpoint."));
        }
        if check_chat_bridge(&tx,room,task,body)? && !current["review"].is_null() {
            return Err(conflict("That linked checkpoint already has a review. Refresh the current decision."));
        }
        let count:i64=tx.query_row("SELECT COUNT(*) FROM task_workflow_reviews WHERE room_id=?1 AND task_id=?2 AND revision=?3",
            params![room,task,expected], |r|r.get(0)).map_err(db_err)?;
        if count>=MAX_REVIEWS_PER_CHECKPOINT{return Err(conflict("This checkpoint reached its 40-review limit."));}
        let review_time = iso(now);
        tx.execute("INSERT INTO task_workflow_reviews(room_id,task_id,revision,reviewer_id,reviewer,verdict,note,recorded_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![room,task,expected,member,actor.name,verdict,note,review_time]).map_err(db_err)?;
        let review_id = tx.last_insert_rowid();
        let author = current["checkpoint"]["author_id"].as_str();
        let review_notice_created = match author {
            Some(author) if verdict == "needs_work" && current["review"]["verdict"] != "needs_work" =>
                crate::coordination::insert_review_notice(&tx, room, &actor, author, review_id, &review_time)?,
            _ => false,
        };
        let workflow=workflow_row(&tx,room,member,task,now.timestamp_millis())?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"workflow":workflow,"review_notice_created":review_notice_created}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    fn task(e:&Engine,r:&Room,m:&Member,title:&str,due:&str)->i64 {
        e.create_task(&r.id,&m.id,&json!({"title":title,"due":due})).unwrap()["id"].as_i64().unwrap()
    }

    #[test]
    fn prerequisite_uses_exact_current_verified_done_proof_and_fences_a_live_lease() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None,"Prerequisite","UTC","Owner").unwrap();
        let (other, foreign) = e.create_room(None,"Other","UTC","Foreign").unwrap();
        let a = e.add_member(&r.id,"Upstream worker","agent","","","",None).unwrap();
        let b = e.add_member(&r.id,"Downstream worker","agent","","","",None).unwrap();
        let up = task(&e,&r,&owner,"Upstream % proof","2027-02-02");
        let down = task(&e,&r,&owner,"Earlier downstream","2027-02-01");
        let plain = task(&e,&r,&owner,"Unrelated","2027-02-03");
        let outside = task(&e,&other,&foreign,"Foreign","");
        let enable = |id,body| e.enable_workflow(&r.id,&owner.id,id,&body);
        assert_eq!(enable(down,json!({"brief":"Check","prerequisite_task_id":down})).unwrap_err().status,400);
        e.enable_workflow(&other.id,&foreign.id,outside,&json!({"brief":"Outside"})).unwrap();
        assert_eq!(enable(down,json!({"brief":"Check","prerequisite_task_id":outside})).unwrap_err().status,404);
        assert_eq!(enable(down,json!({"brief":"Check","prerequisite_task_id":up})).unwrap_err().status,404);
        enable(up,json!({"brief":"Supply the proof"})).unwrap();
        e.update_task(&r.id,&owner.id,up,&json!({"status":"cancelled"})).unwrap();
        assert_eq!(enable(down,json!({"brief":"Check","prerequisite_task_id":up})).unwrap_err().status,409);
        e.update_task(&r.id,&owner.id,up,&json!({"status":"open"})).unwrap();
        enable(plain,json!({"brief":"Existing ordinary path"})).unwrap();
        let authored = enable(down,json!({"brief":"Use verified proof","prerequisite_task_id":up})).unwrap();
        assert_eq!(authored["workflow"]["prerequisite"]["task_id"],up);
        assert_eq!(authored["workflow"]["capabilities"]["claim"],false);
        assert_eq!(enable(down,json!({"brief":"Try different link","prerequisite_task_id":plain})).unwrap_err().status,409);
        let queue = || e.get_task_handoff_queue(&r.id,&owner.id).unwrap();
        let row = |v:&Value,id| v["items"].as_array().unwrap().iter().find(|x|x["task_id"]==id).unwrap().clone();
        let state = |m:&Member,id| e.get_workflow(&r.id,&m.id,id).unwrap()["workflow"].clone();
        let claim = |m:&Member,id| e.claim_workflow(&r.id,&m.id,id,&json!({}));
        let status = |id,st| e.update_task(&r.id,&owner.id,id,&json!({"status":st})).unwrap();
        let save = |m:&Member,id,rev,epoch,token:&str| e.write_workflow_checkpoint(&r.id,&m.id,id,&json!({
            "expected_revision":rev,"epoch":epoch,"lease_token":token,"result":"Fixture result","next":"Check original result."
        }));
        let review = |rev| e.review_workflow(&r.id,&owner.id,up,&json!({"expected_revision":rev,
            "verdict":"verified","note":"Independently checked exact revision."})).unwrap();
        assert_eq!(queue()["next_task_id"],up);
        assert_eq!(row(&queue(),down)["resume_state"],"waiting_prerequisite");
        assert!(row(&queue(),plain).get("prerequisite").is_none());
        assert_eq!(claim(&b,Some(down)).unwrap_err().status,409);
        assert_eq!(e.list_prerequisite_options(&r.id,&b.id,None).unwrap_err().status,403);
        assert_eq!(e.list_prerequisite_options(&r.id,&owner.id,Some("% proof")).unwrap()["options"][0]["task_id"],up);
        let first=claim(&a,None).unwrap();
        assert_eq!(first["workflow"]["task_id"],up);
        save(&a,up,0,1,first["lease_token"].as_str().unwrap()).unwrap();
        review(1);
        assert_eq!(row(&queue(),down)["prerequisite"]["review_state"],"verified");
        assert_eq!(row(&queue(),down)["prerequisite"]["ready"],false);
        assert_eq!(claim(&b,Some(down)).unwrap_err().status,409);
        status(up,"done");
        assert_eq!(queue()["next_task_id"],down);
        assert_eq!(e.list_prerequisite_options(&r.id,&owner.id,Some(&up.to_string())).unwrap()["options"][0]["ready"],true);
        let lease=claim(&b,None).unwrap();
        assert_eq!(lease["workflow"]["task_id"],down);
        assert_eq!(lease["workflow"]["lease"]["prerequisite_revision"],1);
        let token=lease["lease_token"].as_str().unwrap();
        let args=json!({"epoch":1,"lease_token":token});
        assert_eq!(claim(&a,Some(down)).unwrap_err().status,409);
        assert_eq!(state(&b,down)["capabilities"]["write"],true);
        let receipt=e.read_claim_attempt(&r.id,&b.id,down,1).unwrap();
        assert_eq!(receipt["workflow"]["lease"]["epoch"],1);
        assert!(receipt["lease_token"].as_str()==Some(token));
        assert_eq!(e.read_claim_attempt(&r.id,&a.id,down,1).unwrap_err().status,404);
        assert_eq!(e.read_claim_attempt(&r.id,&b.id,down,2).unwrap_err().status,404);
        // Old stores still work with no new pointer (and never backfill it).
        e.conn.execute_batch("DROP TABLE IF EXISTS task_workflow_checkpoint_sources").unwrap();
        let legacy=save(&b,down,0,1,token).unwrap();
        assert!(legacy["workflow"]["checkpoint"].get("prerequisite_proof").is_none());
        e.conn.execute_batch(crate::db::CHECKPOINT_SOURCE_SCHEMA).unwrap();
        assert!(state(&b,down)["checkpoint"].get("prerequisite_proof").is_none());
        status(up,"open");
        assert_eq!(row(&queue(),down)["resume_state"],"held");
        assert_eq!(row(&queue(),down)["prerequisite"]["ready"],false);
        assert_eq!(state(&b,down)["capabilities"]["write"],false);
        assert_eq!(e.read_claim_attempt(&r.id,&b.id,down,1).unwrap_err().status,404);
        assert_eq!(e.renew_workflow(&r.id,&b.id,down,&args).unwrap_err().status,409);
        assert_eq!(save(&b,down,1,1,token).unwrap_err().status,409);
        status(up,"done");
        assert_eq!(state(&b,down)["prerequisite"]["ready"],true);
        assert_eq!(save(&b,down,1,1,token).unwrap_err().status,409);
        status(up,"open");
        let second=claim(&a,Some(up)).unwrap();
        save(&a,up,1,2,second["lease_token"].as_str().unwrap()).unwrap();
        status(up,"done");
        assert_eq!(state(&b,down)["prerequisite"]["revision"],2);
        assert_eq!(state(&b,down)["prerequisite"]["ready"],false);
        assert_eq!(save(&b,down,1,1,token).unwrap_err().status,409);
        e.release_workflow(&r.id,&b.id,down,&args).unwrap();
        assert_eq!(e.read_claim_attempt(&r.id,&b.id,down,1).unwrap_err().status,404);
        assert_eq!(claim(&b,Some(down)).unwrap_err().status,409);
        status(up,"open"); review(2); status(up,"done");
        let next=claim(&b,Some(down)).unwrap();
        assert_eq!(next["workflow"]["lease"]["epoch"],2);
        assert_eq!(next["workflow"]["lease"]["prerequisite_revision"],2);
        let token2=next["lease_token"].as_str().unwrap();
        let saved=save(&b,down,1,2,token2).unwrap();
        assert_eq!(saved["workflow"]["checkpoint"]["prerequisite_proof"],
            json!({"available":true,"source_task_id":up,"source_revision":2}));
        assert_eq!(save(&b,down,1,2,token2).unwrap_err().status,409);
        let source_count:i64=e.conn.query_row("SELECT COUNT(*) FROM task_workflow_checkpoint_sources",[],|row|row.get(0)).unwrap();
        assert_eq!(source_count,1);
        let history=e.list_workflow_history(&r.id,&b.id,down,None,None).unwrap();
        assert_eq!(history["entries"][0]["prerequisite_proof"],saved["workflow"]["checkpoint"]["prerequisite_proof"]);
        assert!(history["entries"][1].get("prerequisite_proof").is_none());
        status(up,"open");
        let third=claim(&a,Some(up)).unwrap();
        save(&a,up,2,3,third["lease_token"].as_str().unwrap()).unwrap();
        review(3); status(up,"done");
        let after=state(&b,down);
        assert_eq!(after["prerequisite"]["revision"],3);
        assert_eq!(after["checkpoint"]["prerequisite_proof"],saved["workflow"]["checkpoint"]["prerequisite_proof"]);
        status(up,"cancelled");
        assert_eq!(state(&b,down)["capabilities"]["write"],false);
        e.release_workflow(&r.id,&b.id,down,&json!({"epoch":2,"lease_token":token2})).unwrap();
        assert_eq!(e.list_prerequisite_options(&r.id,&owner.id,Some(&up.to_string())).unwrap()["options"],json!([]));
        assert_eq!(claim(&b,Some(down)).unwrap_err().status,409);
        e.delete_task(&r.id,&owner.id,up).unwrap();
        let missing=state(&b,down);
        assert_eq!(missing["checkpoint"]["prerequisite_proof"],json!({"available":false}));
        let history=e.list_workflow_history(&r.id,&b.id,down,None,None).unwrap();
        assert_eq!(history["entries"][0]["prerequisite_proof"],json!({"available":false}));
        assert!(history["entries"][1].get("prerequisite_proof").is_none());
        assert_eq!(missing["prerequisite"],json!({"task_id":up,"title":null,"task_status":"missing",
            "revision":null,"review_state":"missing","ready":false}));
        assert_eq!(claim(&b,Some(down)).unwrap_err().status,409);
        assert_eq!(queue()["next_task_id"],plain);
        let ordinary=claim(&b,None).unwrap();
        assert_eq!(ordinary["workflow"]["task_id"],plain);
        assert!(ordinary["workflow"].get("prerequisite").is_none());
        assert!(ordinary["workflow"]["lease"].get("prerequisite_revision").is_none());
    }

    #[test]
    fn review_attention_is_personal_current_and_bounded() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,own)=e.create_room(None,"Review","UTC","Owner").unwrap();
        let (outer,foreign)=e.create_room(None,"Other","UTC","Other owner").unwrap();
        let (guest,_)=e.add_human_guest(&r.id,&own.id,"Designated guest","").unwrap();
        let (other_guest,_)=e.add_human_guest(&r.id,&own.id,"Other guest","").unwrap();
        let worker=e.add_member(&r.id,"Worker","agent","","","",None).unwrap();
        let agent=e.add_member(&r.id,"Other agent","agent","","","",None).unwrap();
        let old=e.add_member(&r.id,"Old reviewer","agent","","","",None).unwrap();
        let save=|room:&Room,id:i64,actor:&Member,lease:&Value,expected:i64| {
            e.write_workflow_checkpoint(&room.id,&actor.id,id,&json!({
                "epoch":lease["workflow"]["lease"]["epoch"],"lease_token":lease["lease_token"],
                "expected_revision":expected,"result":"Private fixture body","next":"Next"
            })).unwrap();
        };
        let fixture=|room:&Room,owner:&Member,author:&Member,title:&str,reviewer:&Member| {
            let id=task(&e,room,owner,title,"");
            e.enable_workflow(&room.id,&owner.id,id,&json!({"brief":"Fixture brief","reviewer":reviewer.id})).unwrap();
            let lease=e.claim_workflow(&room.id,&author.id,Some(id),&json!({})).unwrap();
            save(room,id,author,&lease,0);
            (id,lease)
        };
        let ids=|actor:&Member| e.review_attention(&r.id,&actor.id,None).unwrap();
        let entry=|id:i64,title:&str,rev:i64|json!({"task_id":id,"title":title,"revision":rev});
        let (first,lease)=fixture(&r,&own,&worker,"Exact task",&guest);
        let (self_owned,_)=fixture(&r,&own,&own,"Owner authors",&guest);
        let (swap,_)=fixture(&r,&own,&own,"Replacement",&old);
        fixture(&outer,&foreign,&foreign,"Foreign fixture",&foreign);
        assert!(ids(&other_guest)["items"].as_array().unwrap().is_empty());
        assert!(ids(&agent)["items"].as_array().unwrap().is_empty());
        assert_eq!(ids(&own)["items"],json!([entry(first,"Exact task",1)]));
        assert_eq!(ids(&guest)["items"],json!([entry(first,"Exact task",1),entry(self_owned,"Owner authors",1)]));
        for (actor,id) in [(&own,first),(&guest,first),(&guest,self_owned),(&old,swap)] {
            let view=e.get_workflow(&r.id,&actor.id,id).unwrap();
            assert_eq!(view["workflow"]["capabilities"]["review"],true);
            assert!(view["workflow"]["review"].is_null());
        }
        assert_eq!(e.review_attention(&r.id,&foreign.id,None).unwrap_err().status,404);
        assert_eq!(e.review_attention(&r.id,&guest.id,Some(0)).unwrap_err().status,400);
        let review=|who:&Member,rev,verdict| {
            e.review_workflow(&r.id,&who.id,first,&json!({"expected_revision":rev,"verdict":verdict,"note":"Independent review"})).unwrap();
        };
        review(&guest,1,"verified");
        assert_eq!(ids(&guest)["items"],json!([entry(self_owned,"Owner authors",1)]));
        save(&r,first,&worker,&lease,1);
        assert_eq!(ids(&guest)["items"][0],entry(first,"Exact task",2));
        review(&own,2,"needs_work");
        assert_eq!(ids(&guest)["items"],json!([entry(self_owned,"Owner authors",1)]));
        e.remove_member(&r.id,&own.id,&old.id).unwrap();
        let replace=|who:&Member| e.replace_workflow_reviewer(&r.id,&own.id,swap,&json!({
            "reviewer_id":who.id,"expected_revision":1
        })).unwrap();
        replace(&other_guest);
        assert_eq!(ids(&other_guest)["items"],json!([entry(swap,"Replacement",1)]));
        e.remove_member(&r.id,&own.id,&other_guest.id).unwrap();
        replace(&agent);
        assert_eq!(ids(&agent)["items"],json!([entry(swap,"Replacement",1)]));
        assert_eq!(e.review_attention(&r.id,&other_guest.id,None).unwrap_err().status,404);
        e.update_task(&r.id,&own.id,swap,&json!({"status":"done"})).unwrap();
        assert!(ids(&agent)["items"].as_array().unwrap().is_empty());
        for _ in 0..21 { fixture(&r,&own,&worker,"Page",&guest); }
        let page=ids(&guest);
        assert_eq!(page["items"].as_array().unwrap().len(),20);
        let after=page["next_after"].as_i64().unwrap();
        assert_eq!(page["items"][19]["task_id"],after);
        let tail=e.review_attention(&r.id,&guest.id,Some(after)).unwrap();
        assert_eq!(tail["items"].as_array().unwrap().len(),2);
        assert!(tail["next_after"].is_null());
        assert!(tail["items"][0]["task_id"].as_i64().unwrap()>after);
    }

    #[test]
    fn replacement_review_is_explicit_independent_and_scoped_to_exact_revision() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None, "Recovery", "UTC", "Owner").unwrap();
        let (outside, outsider) = e.create_room(None, "Outside", "UTC", "Foreign").unwrap();
        let original = e.add_member(&r.id, "Original reviewer", "agent", "", "", "", None).unwrap();
        let replacement = e.add_member(&r.id, "Next agent", "agent", "", "", "", None).unwrap();
        let (guest,_) = e.add_human_guest(&r.id,&owner.id,"Guest reviewer","").unwrap();
        let id = task(&e,&r,&owner,"Exact checkpoint","");
        let brief = "  Compare exact fixture.
வணக்கம்
";
        e.enable_workflow(&r.id,&owner.id,id,&json!({"brief":brief,"reviewer":original.id})).unwrap();
        let held = e.claim_workflow(&r.id,&owner.id,Some(id),&json!({})).unwrap();
        let key = held["lease_token"].as_str().unwrap();
        let save = |n| e.write_workflow_checkpoint(&r.id,&owner.id,id,&json!({"epoch":1,"lease_token":key,
            "expected_revision":n,"result":"Fixture results","evidence":"Exact proof","next":"Test synthetic output"})).unwrap()["workflow"].clone();
        let assign = |actor: &Member, candidate: &str, revision: i64| {
            e.replace_workflow_reviewer(&r.id,&actor.id,id,&json!({"reviewer_id":candidate,"expected_revision":revision}))
        };
        let review = |actor: &Member, revision: i64| e.review_workflow(&r.id,&actor.id,id,&json!({
            "expected_revision":revision,"verdict":"verified","note":"Independently checked the exact fixture."
        }));
        save(0);
        let r1_review = review(&original,1).unwrap()["workflow"]["review"].clone();
        let r2 = save(1);
        assert_eq!(r2["capabilities"]["replace_reviewer"],false);
        assert_eq!(assign(&owner,&replacement.id,2).unwrap_err().status,409);
        e.remove_member(&r.id,&owner.id,&original.id).unwrap();
        let same_name = e.add_member(&r.id,&original.name,"agent","","","",None).unwrap();
        assert_ne!(same_name.id,original.id);
        assert_eq!(review(&same_name,2).unwrap_err().status,403);
        assert_eq!(review(&owner,2).unwrap_err().status,403);
        assert_eq!(assign(&replacement,&replacement.id,2).unwrap_err().status,403);
        assert_eq!(assign(&owner,&replacement.id,1).unwrap_err().status,409);
        assert_eq!(assign(&owner,&owner.id,2).unwrap_err().status,400);
        assert_eq!(assign(&owner,&outsider.id,2).unwrap_err().status,404);
        assert_eq!(assign(&owner,&same_name.name,2).unwrap_err().status,404);
        let assigned = assign(&owner,&guest.id,2).unwrap()["workflow"].clone();
        assert_eq!(assigned["review_replacement"]["reviewer_id"],guest.id);
        assert_eq!(assigned["review_replacement"]["revision"],2);
        assert_eq!(assigned["review_replacement"]["assigned_by"],owner.id);
        assert_eq!(assigned["reviewer_id"],original.id);
        assert_eq!(assigned["checkpoint"],r2["checkpoint"]);
        assert_eq!(assigned["brief"],brief);
        assert_eq!(assigned["lease"],r2["lease"]);
        assert!(assigned["review"].is_null());
        assert_eq!(assign(&owner,&replacement.id,2).unwrap_err().status,409);
        assert_eq!(e.get_workflow(&r.id,&guest.id,id).unwrap()["workflow"]["capabilities"]["review"],true);
        e.remove_member(&r.id,&owner.id,&guest.id).unwrap();
        assert_eq!(review(&guest,2).unwrap_err().status,404);
        assert!(e.get_workflow(&r.id,&owner.id,id).unwrap()["workflow"]["review_replacement"].is_null());
        let reassigned = assign(&owner,&replacement.id,2).unwrap();
        assert_eq!(reassigned["workflow"]["review_replacement"]["reviewer_id"],replacement.id);
        assert_eq!(e.conn.query_row("SELECT COUNT(*) FROM task_workflow_review_replacements WHERE task_id=?1 AND revision=2",
            params![id],|r|r.get::<_,i64>(0)).unwrap(),2);
        assert_eq!(review(&replacement,2).unwrap()["workflow"]["review"]["reviewer_id"],replacement.id);
        assert_eq!(assign(&owner,&same_name.id,2).unwrap_err().status,409);
        let history = e.list_workflow_history(&r.id,&owner.id,id,None,Some(2)).unwrap();
        assert_eq!(history["entries"][1]["review"],r1_review);
        let r3 = save(2);
        assert!(r3["review_replacement"].is_null() && r3["review"].is_null());
        assert_eq!(review(&replacement,3).unwrap_err().status,403);
        assert_eq!(e.get_workflow(&outside.id,&outsider.id,id).unwrap_err().status,404);
    }

    #[test]
    fn review_return_notices_target_author_and_dedupe_transitions() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None, "Review return", "UTC", "Owner").unwrap();
        let (foreign, foreign_owner) = e.create_room(None, "Other room", "UTC", "Foreign").unwrap();
        let author = e.add_member(&r.id, "Checkpoint author", "agent", "", "", "", None).unwrap();
        let reviewer = e.add_member(&r.id, "Independent reviewer", "agent", "", "", "", None).unwrap();
        let holder = e.add_member(&r.id, "Different holder", "agent", "", "", "", None).unwrap();
        let id = e.create_task(&r.id, &owner.id, &json!({"title":"Not included", "assignee":holder.name})).unwrap()["id"].as_i64().unwrap();
        e.enable_workflow(&r.id, &owner.id, id, &json!({"brief":"PRIVATE_BRIEF", "reviewer":reviewer.id})).unwrap();
        let a = e.claim_workflow(&r.id, &author.id, Some(id), &json!({})).unwrap();
        let a_token = a["lease_token"].as_str().unwrap();
        e.write_workflow_checkpoint(&r.id, &author.id, id, &json!({"epoch":1, "lease_token":a_token,
            "expected_revision":0, "result":"PRIVATE_RESULT", "evidence":"PRIVATE_EVIDENCE", "next":"PRIVATE_NEXT"})).unwrap();
        e.release_workflow(&r.id, &author.id, id, &json!({"epoch":1,"lease_token":a_token})).unwrap();
        let h = e.claim_workflow(&r.id, &holder.id, Some(id), &json!({})).unwrap();
        let inbox = |actor: &Member| e.list_inbox(&r.id, &actor.id, None, None, None).unwrap();
        let review = |actor: &Member, rev: i64, verdict: &str| e.review_workflow(&r.id, &actor.id, id,
            &json!({"expected_revision":rev, "verdict":verdict, "note":"PRIVATE_REVIEW_NOTE"}));
        assert_eq!(review(&author,1,"needs_work").unwrap_err().status,403);
        assert_eq!(review(&reviewer,2,"needs_work").unwrap_err().status,409);
        assert_eq!(inbox(&author)["items"],json!([]));
        // Fault injection in this single in-memory fixture demonstrates the
        // database will never commit a Needs Work decision with a half-written pointer.
        e.conn.execute_batch("CREATE TEMP TRIGGER injected_notice_failure
            BEFORE INSERT ON coordination_inbox_handoff_reviews
            BEGIN SELECT RAISE(ABORT,'fixture persistence unavailable'); END;").unwrap();
        assert!(review(&reviewer,1,"needs_work").is_err());
        assert!(e.get_workflow(&r.id,&author.id,id).unwrap()["workflow"]["review"].is_null());
        assert_eq!(inbox(&author)["items"],json!([]));
        e.conn.execute_batch("DROP TRIGGER injected_notice_failure;").unwrap();
        let ret = review(&reviewer,1,"needs_work").unwrap();
        assert_eq!(ret["review_notice_created"],true);
        let first = inbox(&author)["items"][0].clone();
        assert_eq!(first["type"],"heads_up");
        assert_eq!(first["recipient_id"],author.id);
        assert_eq!(first["sender_id"],reviewer.id);
        assert_eq!(first["handoff"],json!({"task_id":id,"revision":1,"review_id":ret["workflow"]["review"]["id"]}));
        assert!(!first.to_string().contains("PRIVATE_") && !first.to_string().contains(a_token));
        assert_eq!(inbox(&holder)["items"],json!([]));
        assert_eq!(inbox(&owner)["items"],json!([]));
        assert_eq!(e.list_inbox(&foreign.id,&foreign_owner.id,None,None,None).unwrap()["items"],json!([]));
        assert_eq!(e.get_briefing(&r.id,&author.id,None).unwrap()["inbox"]["items"][0],first);
        assert_eq!(review(&reviewer,1,"needs_work").unwrap()["review_notice_created"],false);
        assert_eq!(review(&reviewer,1,"verified").unwrap()["review_notice_created"],false);
        assert_eq!(inbox(&author)["items"].as_array().unwrap().len(),1);
        assert_eq!(review(&reviewer,1,"needs_work").unwrap()["review_notice_created"],true);
        assert_eq!(inbox(&author)["items"].as_array().unwrap().len(),2);
        assert_ne!(inbox(&author)["items"][0]["handoff"]["review_id"],first["handoff"]["review_id"]);
        let resolved=e.resolve_inbox_item(&r.id,&author.id,first["id"].as_i64().unwrap(),&json!({})).unwrap();
        assert_eq!(resolved["item"]["status"],"resolved");
        assert_eq!(resolved["item"]["handoff"],first["handoff"]);
        let ordinary=e.create_inbox_item(&r.id,&author.id,&json!({"to":holder.id,"type":"heads_up",
            "text":"Manual notification","handoff":{"task_id":id,"revision":1,"review_id":1}})).unwrap();
        assert!(ordinary["item"].get("handoff").is_none());
        let h_token=h["lease_token"].as_str().unwrap();
        e.write_workflow_checkpoint(&r.id,&holder.id,id,&json!({"epoch":2,"lease_token":h_token,
            "expected_revision":1,"result":"Later fixture","next":"Continue fixture"})).unwrap();
        e.remove_member(&r.id,&owner.id,&holder.id).unwrap();
        let last=review(&reviewer,2,"needs_work").unwrap();
        assert_eq!(last["review_notice_created"],false);
        assert_eq!(last["workflow"]["review"]["verdict"],"needs_work");
        assert_eq!(inbox(&reviewer)["items"].as_array().unwrap().len(),2);
        assert_eq!(e.list_inbox(&r.id,&holder.id,None,None,None).unwrap_err().status,404);
    }

    #[test]
    fn queue_keeps_review_and_resume_separate_and_never_claims() {
        let mut e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None, "Queue", "UTC", "Owner").unwrap();
        let (foreign, other) = e.create_room(None, "Outside", "UTC", "Outside owner").unwrap();
        let alpha = e.add_member(&r.id, "Alpha", "agent", "", "", "", None).unwrap();
        let beta = e.add_member(&r.id, "Beta", "agent", "", "", "", None).unwrap();
        let (guest, _) = e.add_human_guest(&r.id, &owner.id, "Guest", "").unwrap();
        let held = e.create_task(&r.id, &owner.id, &json!({
            "title":"Held","assignee":"Alpha","due":"2027-01-18","note":"PRIVATE_TASK_NOTE"
        })).unwrap()["id"].as_i64().unwrap();
        let ready = task(&e, &r, &owner, "Ready", "2027-01-19");
        let stuck = task(&e, &r, &owner, "Stuck", "2027-01-17");
        let ordinary = task(&e, &r, &owner, "Ordinary", "2027-01-16");
        let terminal = task(&e, &r, &owner, "Terminal", "2027-01-15");
        let outside_id = task(&e, &foreign, &other, "Outside task", "2027-01-01");
        for id in [held, ready, stuck, terminal] {
            e.enable_workflow(&r.id, &owner.id, id, &json!({"brief":"PRIVATE_BRIEF"})).unwrap();
        }
        e.update_task(&r.id, &owner.id, stuck, &json!({"status":"stuck"})).unwrap();
        e.update_task(&r.id, &owner.id, terminal, &json!({"status":"done"})).unwrap();
        let claim = e.claim_workflow(&r.id, &beta.id, Some(held), &json!({"lease_seconds":10})).unwrap();
        let token = claim["lease_token"].as_str().unwrap();
        let lease_end: i64 = e.conn.query_row("SELECT lease_expires_ms FROM task_workflows WHERE task_id=?1",
            params![held], |r| r.get(0)).unwrap();
        assert_eq!(next_claimable_workflow(&e.conn, &r.id, lease_end - 1).unwrap(), Some(ready));
        assert_eq!(next_claimable_workflow(&e.conn, &r.id, lease_end).unwrap(), Some(held));
        let progress = e.claim_workflow(&r.id, &alpha.id, Some(ready), &json!({})).unwrap();
        let progress_token = progress["lease_token"].as_str().unwrap();
        for rev in 0..2 {
            e.write_workflow_checkpoint(&r.id, &alpha.id, ready, &json!({
                "epoch":1,"lease_token":progress_token,"expected_revision":rev,
                "result":"PRIVATE_RESULT","evidence":"PRIVATE_EVIDENCE",
                "next":"PRIVATE_NEXT","blocker":"PRIVATE_BLOCKER"
            })).unwrap();
            if rev == 0 {
                e.review_workflow(&r.id, &owner.id, ready, &json!({
                    "expected_revision":1,"verdict":"verified","note":"PRIVATE_REVIEW_NOTE"
                })).unwrap();
            }
        }
        e.release_workflow(&r.id, &alpha.id, ready, &json!({"epoch":1,"lease_token":progress_token})).unwrap();
        let model = e.get_task_handoff_queue(&r.id, &owner.id).unwrap();
        let items = model["items"].as_array().unwrap();
        let row = |id| items.iter().find(|item| item["task_id"] == id).unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(model["next_task_id"], ready);
        assert_eq!(items[0]["task_id"], ready);
        assert_eq!(e.next_ready_handoff_id(&r.id, &alpha.id).unwrap(), Some(ready));
        assert_eq!(e.next_ready_handoff_id(&foreign.id, &other.id).unwrap(), None);
        assert_eq!(e.next_ready_handoff_id(&r.id, &guest.id).unwrap_err().status, 403);
        assert_eq!(e.next_ready_handoff_id(&r.id, &other.id).unwrap_err().status, 404);
        assert_eq!(crate::mcp::ready_wait_snapshot(&e, &r, &alpha, 0).unwrap(),
            json!({"changed": true, "next_task_id": ready}));
        assert_eq!(crate::mcp::ready_wait_snapshot(&e, &r, &alpha, ready).unwrap(),
            json!({"changed": false, "next_task_id": ready}));
        assert_eq!(row(held)["assignee"], "Alpha");
        assert_eq!(row(held)["holder"]["name"], "Beta");
        assert_eq!(row(held)["resume_state"], "held");
        assert_eq!(row(held)["review_state"], "no_checkpoint");
        assert_eq!(row(ready)["resume_state"], "ready");
        assert_eq!(row(ready)["review_state"], "awaiting_review");
        assert_eq!(row(ready)["revision"], 2);
        assert_eq!(row(ready)["has_blocker"], true);
        assert_eq!(row(stuck)["resume_state"], "manual_only");
        assert_eq!(row(ordinary)["resume_state"], "not_enabled");
        assert_eq!(row(ordinary)["revision"], Value::Null);
        assert_eq!(row(ordinary)["workflow_enabled"], false);
        let compact = model.to_string();
        assert!(!compact.contains("PRIVATE_") && !compact.contains(token) && !compact.contains(progress_token));
        assert!(!items.iter().any(|item| item["task_id"] == outside_id || item["task_id"] == terminal));
        assert_eq!(e.get_task_handoff_queue(&r.id, &guest.id).unwrap_err().status, 403);
        assert_eq!(e.get_task_handoff_queue(&r.id, &other.id).unwrap_err().status, 404);
        assert_eq!(e.get_task_handoff_queue(&foreign.id, &other.id).unwrap()["items"].as_array().unwrap().len(), 1);
        assert_eq!(e.get_task_handoff_queue(&r.id, &alpha.id).unwrap()["items"], model["items"]);
        assert!(e.get_workflow(&r.id, &owner.id, ready).unwrap()["workflow"]["lease"].is_null());
        assert_eq!(e.claim_workflow(&r.id, &owner.id, None, &json!({})).unwrap()["workflow"]["task_id"], ready);
        e.offset_ms += 11_000;
        let expired = e.get_task_handoff_queue(&r.id, &owner.id).unwrap();
        assert_eq!(expired["next_task_id"], held);
        assert_eq!(e.next_ready_handoff_id(&r.id, &alpha.id).unwrap(), Some(held));
        assert!(expired["items"][0]["holder"].is_null());
    }

    #[test]
    fn queue_cap_still_includes_the_canonical_next_task() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None, "Long queue", "UTC", "Owner").unwrap();
        let id = task(&e, &r, &owner, "Only eligible handoff", "");
        e.enable_workflow(&r.id, &owner.id, id, &json!({"brief":"Not shown"})).unwrap();
        for _ in 0..101 {
            task(&e, &r, &owner, "Ordinary new task", "");
        }
        let queue = e.get_task_handoff_queue(&r.id, &owner.id).unwrap();
        assert_eq!(queue["items"].as_array().unwrap().len(), 100);
        assert_eq!(queue["has_more"], true);
        assert_eq!(queue["next_task_id"], id);
        assert_eq!(queue["items"][0]["task_id"], id);
    }

    #[test]
    fn workflow_lease_fences_reviews_and_preserves_exact_handoff(){
        let mut e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"OpenMoot fixture","UTC","Owner").unwrap();
        let (outside,outsider)=e.create_room(None,"Other room","UTC","Other owner").unwrap();
        let a=e.add_member(&r.id,"A","agent","","","",None).unwrap();
        let b=e.add_member(&r.id,"B","agent","","","",None).unwrap();
        let (guest,_)=e.add_human_guest(&r.id,&owner.id,"Guest","").unwrap();
        let blocked_id=task(&e,&r,&owner,"Blocked work","2027-01-18");
        e.enable_workflow(&r.id,&owner.id,blocked_id,&json!({"brief":"Remains available for a deliberate claim"})).unwrap();
        e.update_task(&r.id,&owner.id,blocked_id,&json!({"status":"stuck"})).unwrap();
        let id=task(&e,&r,&owner,"Verify report","2027-01-19");
        let next_id=task(&e,&r,&owner,"Other work","2027-01-20");
        assert!(e.get_workflow(&r.id,&a.id,id).unwrap()["workflow"].is_null());
        assert_eq!(e.get_workflow(&outside.id,&outsider.id,id).unwrap_err().status,404);
        assert_eq!(e.enable_workflow(&r.id,&a.id,id,&json!({"brief":"Not owner"})).unwrap_err().status,403);
        let brief="  Keep this exact.\nவணக்கம்\n";
        e.enable_workflow(&r.id,&owner.id,id,&json!({"brief":brief,"reviewer":b.id})).unwrap();
        e.enable_workflow(&r.id,&owner.id,next_id,&json!({"brief":"Later task"})).unwrap();
        assert_eq!(e.enable_workflow(&r.id,&owner.id,id,&json!({"brief":"Different"})).unwrap_err().status,409);
        assert_eq!(e.claim_workflow(&r.id,&guest.id,None,&json!({})).unwrap_err().status,403);
        assert_eq!(e.claim_workflow(&r.id,&a.id,Some(id),&json!({"lease_seconds":301})).unwrap_err().status,400);
        let claim=e.claim_workflow(&r.id,&a.id,None,&json!({"lease_seconds":10})).unwrap();
        assert_eq!(claim["workflow"]["task_id"],id);
        let blocked=e.claim_workflow(&r.id,&owner.id,Some(blocked_id),&json!({})).unwrap();
        assert_eq!(blocked["workflow"]["task_status"],"stuck");
        assert_eq!(claim["workflow"]["lease"]["epoch"],1);
        assert_eq!(claim["workflow"]["capabilities"]["write"],true);
        assert_eq!(e.claim_workflow(&r.id,&b.id,Some(id),&json!({})).unwrap_err().status,409);
        let key=claim["lease_token"].as_str().unwrap();
        assert!(!e.get_workflow(&r.id,&a.id,id).unwrap().to_string().contains(key));
        assert_eq!(e.renew_workflow(&r.id,&b.id,id,&json!({"epoch":1,"lease_token":key})).unwrap_err().status,409);
        let first=json!({"epoch":1,"lease_token":key,"expected_revision":0,
            "result":"Verified previous checkpoint","evidence":"Example evidence digest","next":"Run the next synthetic case","blocker":"No blocker"});
        let state=e.write_workflow_checkpoint(&r.id,&a.id,id,&first).unwrap();
        assert_eq!(state["workflow"]["checkpoint"]["next"],first["next"]);
        assert_eq!(state["workflow"]["brief"],brief);
        assert_eq!(e.write_workflow_checkpoint(&r.id,&a.id,id,&first).unwrap_err().status,409);
        let review=json!({"expected_revision":1,"verdict":"verified","note":"Independently replayed fixture."});
        assert_eq!(e.review_workflow(&r.id,&a.id,id,&review).unwrap_err().status,403);
        assert_eq!(e.review_workflow(&r.id,&b.id,id,&review).unwrap()["workflow"]["review"]["reviewer_id"],b.id);
        e.offset_ms+=11_000;
        let second=e.claim_workflow(&r.id,&b.id,Some(id),&json!({})).unwrap();
        assert_eq!(second["workflow"]["lease"]["epoch"],2);
        assert_eq!(second["workflow"]["checkpoint"]["result"],first["result"]);
        assert_eq!(e.release_workflow(&r.id,&a.id,id,&json!({"epoch":1,"lease_token":key})).unwrap_err().status,409);
        let key2=second["lease_token"].as_str().unwrap();
        let renewed=e.renew_workflow(&r.id,&b.id,id,&json!({"epoch":2,"lease_token":key2,"lease_seconds":300})).unwrap();
        assert_eq!(renewed["workflow"]["lease"]["epoch"],2);
        let written=e.write_workflow_checkpoint(&r.id,&b.id,id,&json!({
            "epoch":2,"lease_token":key2,"expected_revision":1,"result":"New evidence","next":"Continue"})).unwrap();
        assert!(written["workflow"]["review"].is_null());
        assert_eq!(e.review_workflow(&r.id,&owner.id,id,&review).unwrap_err().status,409);
        assert_eq!(e.review_workflow(&r.id,&b.id,id,&json!({"expected_revision":2,"verdict":"verified","note":"Self"})).unwrap_err().status,403);
        e.update_task(&r.id,&owner.id,id,&json!({"status":"done"})).unwrap();
        assert!(e.get_workflow(&r.id,&b.id,id).unwrap()["workflow"]["lease"].is_null());
        assert_eq!(e.claim_workflow(&r.id,&b.id,Some(id),&json!({})).unwrap_err().status,409);
        e.update_task(&r.id,&owner.id,id,&json!({"status":"open"})).unwrap();
        assert_eq!(e.renew_workflow(&r.id,&b.id,id,&json!({"epoch":2,"lease_token":key2})).unwrap_err().status,409);
        let third=e.claim_workflow(&r.id,&a.id,Some(id),&json!({})).unwrap();
        let key3=third["lease_token"].as_str().unwrap();
        assert_eq!(e.release_workflow(&r.id,&a.id,id,&json!({"epoch":3,"lease_token":key3})).unwrap()["workflow"]["lease"],Value::Null);
        assert_eq!(e.list_workflows(&r.id,&owner.id).unwrap()["workflows"].as_array().unwrap().len(),3);
    }

    #[test]
    fn member_removal_releases_only_the_removed_members_leases() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Workflow rotation","UTC","Owner").unwrap();
        let a=e.add_member(&r.id,"A","agent","","","",None).unwrap();
        let b=e.add_member(&r.id,"B","agent","","","",None).unwrap();
        let first=task(&e,&r,&owner,"First","");
        let second=task(&e,&r,&owner,"Second","");
        for id in [first,second] {
            e.enable_workflow(&r.id,&owner.id,id,&json!({"brief":"Preserve task"})).unwrap();
        }
        e.claim_workflow(&r.id,&a.id,Some(first),&json!({})).unwrap();
        let held=e.claim_workflow(&r.id,&b.id,Some(second),&json!({})).unwrap();
        e.remove_member(&r.id,&owner.id,&a.id).unwrap();
        assert!(e.get_workflow(&r.id,&owner.id,first).unwrap()["workflow"]["lease"].is_null());
        assert_eq!(e.get_workflow(&r.id,&owner.id,second).unwrap()["workflow"]["lease"]["holder_id"],b.id);
        assert_eq!(e.claim_workflow(&r.id,&owner.id,Some(first),&json!({})).unwrap()["workflow"]["lease"]["epoch"],2);
        assert_eq!(e.renew_workflow(&r.id,&b.id,second,&json!({"epoch":1,"lease_token":held["lease_token"]}))
            .unwrap()["workflow"]["lease"]["epoch"],1);
    }

    #[test]
    fn checkpoint_history_pages_exact_reviews_and_survives_restart() {
        let path=std::env::temp_dir().join(format!("openmoot-workflow-history-{}.db",random_hex(8)));
        let path=path.to_string_lossy().into_owned();
        let evidence="  fixture digest <inert>\nவணக்கம்\n";
        let (room,worker,foreign_room,foreign_member,id,token)={
            let e=Engine::new(&path,0).unwrap();
            let (r,owner)=e.create_room(None,"Durable history","UTC","Owner").unwrap();
            let (foreign,other)=e.create_room(None,"Other room","UTC","Other owner").unwrap();
            let worker=e.add_member(&r.id,"Worker","agent","","","",None).unwrap();
            let id=task(&e,&r,&owner,"History check","");
            assert_eq!(e.list_workflow_history(&r.id,&worker.id,id,None,None).unwrap_err().status,404);
            e.enable_workflow(&r.id,&owner.id,id,&json!({"brief":"Retain every checkpoint"})).unwrap();
            assert_eq!(e.list_workflow_history(&r.id,&worker.id,id,None,None).unwrap()["entries"],json!([]));
            let claim=e.claim_workflow(&r.id,&worker.id,Some(id),&json!({})).unwrap();
            let token=claim["lease_token"].as_str().unwrap().to_owned();
            for expected in 0..4 {
                e.write_workflow_checkpoint(&r.id,&worker.id,id,&json!({
                    "epoch":1,"lease_token":token,"expected_revision":expected,"result":format!("Checkpoint {}",expected+1),
                    "evidence":evidence,"next":"Continue"
                })).unwrap();
                if expected==1 {
                    for (verdict,note) in [("needs_work","Initial check"),("verified","Review applies only to 2")] {
                        e.review_workflow(&r.id,&owner.id,id,&json!({
                            "expected_revision":2,"verdict":verdict,"note":note
                        })).unwrap();
                    }
                }
            }
            (r.id,worker.id,foreign.id,other.id,id,token)
        };
        {
            let e=Engine::new(&path,0).unwrap();
            let page=e.list_workflow_history(&room,&worker,id,None,Some(2)).unwrap();
            assert_eq!(page["current_revision"],4);
            assert_eq!(page["entries"][0]["revision"],4);
            assert_eq!(page["entries"][0]["review"],Value::Null);
            assert_eq!(page["entries"][1]["revision"],3);
            assert_eq!(page["next_before"],3);
            let older=e.list_workflow_history(&room,&worker,id,page["next_before"].as_i64(),Some(2)).unwrap();
            assert_eq!(older["entries"][0]["revision"],2);
            assert_eq!(older["entries"][0]["review"]["revision"],2);
            assert_eq!(older["entries"][0]["review"]["note"],"Review applies only to 2");
            assert_eq!(older["entries"][0]["review"]["verdict"],"verified");
            assert_eq!(older["entries"][0]["evidence"],evidence);
            assert_eq!(older["entries"][1]["revision"],1);
            assert_eq!(older["entries"][1]["review"],Value::Null);
            assert!(older["next_before"].is_null());
            assert!(!older.to_string().contains(&token));
            assert_eq!(e.list_workflow_history(&foreign_room,&foreign_member,id,None,None).unwrap_err().status,404);
            assert_eq!(e.list_workflow_history(&room,&foreign_member,id,None,None).unwrap_err().status,404);
            assert_eq!(e.list_workflow_history(&room,&worker,id,Some(0),None).unwrap_err().status,400);
            assert_eq!(e.list_workflow_history(&room,&worker,id,None,Some(0)).unwrap_err().status,400);
            assert_eq!(e.list_workflow_history(&room,&worker,id,None,Some(51)).unwrap_err().status,400);
            assert_eq!(e.list_workflow_history(&room,&worker,id,Some(1),None).unwrap()["entries"],json!([]));
            assert_eq!(e.get_workflow(&room,&worker,id).unwrap()["workflow"]["revision"],4);
        }
        for suffix in ["","-wal","-shm"] { let _=std::fs::remove_file(format!("{path}{suffix}")); }
    }

    #[test]
    fn separate_connections_claim_exclusively_and_resume_after_restart(){
        let path=std::env::temp_dir().join(format!("openmoot-workflow-{}.db",random_hex(8)));
        let path=path.to_string_lossy().into_owned();
        let (room,first,second,id)={
            let e=Engine::new(&path,0).unwrap();
            let (r,m)=e.create_room(None,"Concurrent fixture","UTC","Owner").unwrap();
            let first=e.add_member(&r.id,"A","agent","","","",None).unwrap();
            let second=e.add_member(&r.id,"B","agent","","","",None).unwrap();
            let id=task(&e,&r,&m,"Exclusive work","");
            e.enable_workflow(&r.id,&m.id,id,&json!({"brief":"Carry this forward"})).unwrap();
            (r.id,first.id,second.id,id)
        };
        let barrier=Arc::new(Barrier::new(2));
        let mut work=Vec::new();
        for member in [&first,&second]{
            let (path,room,member,barrier)=(path.clone(),room.clone(),member.clone(),barrier.clone());
            work.push(std::thread::spawn(move||{
                let e=Engine::new(&path,0).unwrap();
                barrier.wait();
                (member.clone(),e.claim_workflow(&room,&member,Some(id),&json!({"lease_seconds":10})))
            }));
        }
        let mut results=work.into_iter().map(|w|w.join().unwrap()).collect::<Vec<_>>();
        results.sort_by_key(|(_,r)|r.is_err());
        let (winner,claim)=&results[0];
        let claim=claim.as_ref().unwrap();
        assert_eq!(results[1].1.as_ref().unwrap_err().status,409);
        {
            let e=Engine::new(&path,0).unwrap();
            let key=claim["lease_token"].as_str().unwrap();
            e.write_workflow_checkpoint(&room,winner,id,&json!({
                "epoch":1,"lease_token":key,"expected_revision":0,
                "result":"Baseline persisted","evidence":"Digest fixture","next":"Resume when free"
            })).unwrap();
        }
        {
            let e=Engine::new(&path,11_000).unwrap();
            let next=e.claim_workflow(&room,&results[1].0,Some(id),&json!({})).unwrap();
            assert_eq!(next["workflow"]["lease"]["epoch"],2);
            assert_eq!(next["workflow"]["checkpoint"]["next"],"Resume when free");
            assert_eq!(next["workflow"]["brief"],"Carry this forward");
        }
        for suffix in ["","-wal","-shm"]{let _=std::fs::remove_file(format!("{path}{suffix}"));}
    }
}
