use crate::engine::*;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde_json::{json, Value};

const INBOX_COLS: &str = "i.id, i.kind, i.text, i.status, i.sender_id, i.sender, i.recipient_id, i.recipient,
    i.created_at, i.resolved_at, i.resolution, r.task_id, r.revision, r.id";
const INBOX_SOURCE: &str = "coordination_inbox i
    LEFT JOIN coordination_inbox_handoff_reviews l ON l.inbox_id=i.id
    LEFT JOIN task_workflow_reviews r ON r.id=l.review_id AND r.room_id=i.room_id";
const PROGRESS_COLS: &str = "id, task_id, author_id, author, text, next_step, blocker, created_at";

const ATTENTION_REQUEST_KINDS: &str = "('approval','permission','question','help')";

fn open_received_counts(db: &Connection, room: &str, recipient: &str) -> AResult<(i64, i64)> {
    db.query_row(
        &format!("SELECT COUNT(CASE WHEN kind IN {ATTENTION_REQUEST_KINDS} THEN 1 END),
                         COUNT(CASE WHEN kind='heads_up' THEN 1 END)
                  FROM coordination_inbox
                  WHERE room_id=?1 AND recipient_id=?2 AND status='open'"),
        params![room, recipient], |r| Ok((r.get(0)?,r.get(1)?)),
    ).map_err(db_err)
}

fn inbox_json(r: &Row<'_>) -> rusqlite::Result<Value> {
    let mut value = json!({
        "id":r.get::<_,i64>(0)?, "type":r.get::<_,String>(1)?, "text":r.get::<_,String>(2)?,
        "status":r.get::<_,String>(3)?, "sender_id":r.get::<_,String>(4)?, "sender":r.get::<_,String>(5)?,
        "recipient_id":r.get::<_,String>(6)?, "recipient":r.get::<_,String>(7)?,
        "created_at":r.get::<_,String>(8)?, "resolved_at":r.get::<_,Option<String>>(9)?,
        "resolution":r.get::<_,Option<String>>(10)?
    });
    if let Some(review_id) = r.get::<_, Option<i64>>(13)? {
        value["handoff"] = json!({
            "task_id": r.get::<_, i64>(11)?, "revision": r.get::<_, i64>(12)?, "review_id": review_id,
        });
    }
    Ok(value)
}

/// Insert a generated inbox hint only inside the committed review transaction.
/// SELECT keeps membership authoritative without copying any review or task prose.
pub(crate) fn insert_review_notice(
    tx: &Transaction<'_>, room: &str, sender: &Member, author: &str, review_id: i64, now: &str,
) -> AResult<bool> {
    let changed = tx.execute(
        "INSERT INTO coordination_inbox(room_id,kind,text,sender_id,sender,recipient_id,recipient,created_at)
         SELECT ?1,'heads_up','A handoff checkpoint you wrote needs changes.',?2,?3,id,name,?4
         FROM members WHERE room_id=?1 AND id=?5",
        params![room, sender.id, sender.name, now, author],
    ).map_err(db_err)?;
    if changed == 0 {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO coordination_inbox_handoff_reviews(inbox_id,review_id) VALUES (?1,?2)",
        params![tx.last_insert_rowid(), review_id],
    ).map_err(db_err)?;
    Ok(true)
}

fn progress_json(r: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id":r.get::<_,i64>(0)?, "task_id":r.get::<_,i64>(1)?, "author_id":r.get::<_,String>(2)?,
        "author":r.get::<_,String>(3)?, "text":r.get::<_,String>(4)?, "next":r.get::<_,Option<String>>(5)?,
        "blocker":r.get::<_,Option<String>>(6)?, "created_at":r.get::<_,String>(7)?
    }))
}

fn optional_note(body: &Value, key: &str, label: &str, max: usize) -> AResult<Option<String>> {
    match body.get(key) {
        Some(v) if !v.is_null() => {
            if v.as_str().is_some_and(|s| s.trim().is_empty()) {
                return Ok(None);
            }
            Ok(Some(require_text(Some(v), label, 1, max)?))
        }
        _ => Ok(None),
    }
}

impl Engine {
    pub fn list_inbox(
        &self, room: &str, member: &str, status: Option<&str>, after: Option<i64>, limit: Option<i64>,
    ) -> AResult<Value> {
        self.ensure_member(room, member)?;
        if status.is_some_and(|s| !matches!(s, "open" | "resolved")) {
            return Err(bad("Inbox status must be open or resolved."));
        }
        let sql = format!("SELECT {INBOX_COLS} FROM {INBOX_SOURCE} WHERE i.room_id=?1
            AND (i.sender_id=?2 OR i.recipient_id=?2) AND (?3 IS NULL OR i.status=?3)
            AND i.id>?4 ORDER BY i.id {} LIMIT ?5", if after.is_some() { "ASC" } else { "DESC" });
        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
        let items = stmt.query_map(params![room, member, status, after.unwrap_or(0).max(0),
            limit.unwrap_or(30).clamp(1, 100)], inbox_json).map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        let latest = items.iter().filter_map(|r| r["id"].as_i64()).max().unwrap_or(after.unwrap_or(0).max(0));
        Ok(json!({"items":items,"latest_id":latest}))
    }

    /// Called only by the default browser REST listing, not by stream/cursor readers.
    pub fn browser_inbox(&self, room: &str, member: &str) -> AResult<Value> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)
            .map_err(db_err)?;
        let mut page = self.list_inbox(room,member,None,None,None)?;
        let (requests, heads_up) = open_received_counts(&tx,room,member)?;
        page["open_received_total"] = json!(requests + heads_up);
        tx.commit().map_err(db_err)?;
        Ok(page)
    }

    /// A private view of unresolved items received by this member, oldest first.
    pub fn inbox_attention(
        &self, room: &str, member: &str, group: Option<&str>, after: Option<i64>, limit: Option<i64>,
    ) -> AResult<Value> {
        let kinds = match group {
            Some("requests") => format!("i.kind IN {ATTENTION_REQUEST_KINDS}"),
            Some("heads_up") => "i.kind='heads_up'".to_owned(),
            _ => return Err(bad("Choose group requests or heads_up.")),
        };
        if after.is_some_and(|id|id<=0) {
            return Err(bad("after must be a positive inbox ID."));
        }
        let limit = limit.unwrap_or(12);
        if !(1..=30).contains(&limit) {
            return Err(bad("limit must be a whole number from 1 to 30."));
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Deferred)
            .map_err(db_err)?;
        self.ensure_member(room,member)?;
        let (requests, heads_up) = open_received_counts(&tx,room,member)?;
        let mut items = {
            let mut st = tx.prepare(&format!(
                "SELECT {INBOX_COLS} FROM {INBOX_SOURCE}
                 WHERE i.room_id=?1 AND i.recipient_id=?2 AND i.status='open'
                   AND i.id>?3 AND {kinds}
                 ORDER BY i.id ASC LIMIT ?4",
            )).map_err(db_err)?;
            let rows = st.query_map(params![room,member,after.unwrap_or(0),limit+1],inbox_json).map_err(db_err)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?
        };
        let next_after = if items.len() > limit as usize {
            items.pop();
            items.last().and_then(|item|item["id"].as_i64())
        } else {
            None
        };
        tx.commit().map_err(db_err)?;
        Ok(json!({"items":items,
            "counts":{"requests":requests,"heads_up":heads_up,"total":requests+heads_up},
            "next_after":next_after}))
    }

    fn inbox_item(&self, room: &str, member: &str, id: i64) -> AResult<Value> {
        self.conn.query_row(&format!("SELECT {INBOX_COLS} FROM {INBOX_SOURCE} WHERE i.room_id=?1 AND i.id=?2 AND (i.sender_id=?3 OR i.recipient_id=?3)"),
            params![room,id,member], inbox_json).optional().map_err(db_err)?
            .ok_or_else(|| not_found("No inbox item with that id."))
    }

    pub fn create_inbox_item(&self, room: &str, member: &str, body: &Value) -> AResult<Value> {
        // Bind exact current membership through insertion; do not allow a
        // removed ID to become a different person's display name in transit.
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        let sender = self.ensure_member(room, member)?;
        let kind = jtrim(body, "type");
        if !matches!(kind.as_str(), "approval" | "permission" | "question" | "heads_up" | "help") {
            return Err(bad("Use approval, permission, question, heads_up or help."));
        }
        let text = require_text(body.get("text"), "An inbox message", 1, 4000)?;
        let recipient = if let Some(value) = body.get("recipient_id") {
            if body.get("to").is_some() {
                return Err(bad("Choose recipient_id or to, not both."));
            }
            let id = value.as_str().filter(|id| !id.is_empty() && id.len() <= 128 &&
                id.trim() == *id && !id.chars().any(char::is_control))
                .ok_or_else(|| bad("recipient_id must be an exact member ID."))?;
            self.ensure_member(room, id)?
        } else if let Some(to) = jopt(body, "to") {
            self.find_member(room, &to)?.ok_or_else(|| not_found("No such room member."))?
        } else {
            self.list_members(room)?.into_iter().find(|m| m.kind == "owner")
                .ok_or_else(|| not_found("This room has no owner."))?
        };
        if sender.id == recipient.id {
            return Err(bad("Choose another member as the inbox recipient."));
        }
        if matches!(kind.as_str(), "approval" | "permission") && recipient.kind != "owner" {
            return Err(bad("Only the room owner can receive approval or permission requests."));
        }
        tx.execute(
            "INSERT INTO coordination_inbox(room_id,kind,text,sender_id,sender,recipient_id,recipient,created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![room,kind,text,sender.id,sender.name,recipient.id,recipient.name,self.now_iso()],
        ).map_err(db_err)?;
        let item = self.inbox_item(room, member, tx.last_insert_rowid())?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"item":item}))
    }

    pub fn resolve_inbox_item(&self, room: &str, member: &str, id: i64, body: &Value) -> AResult<Value> {
        self.ensure_member(room, member)?;
        let item = self.inbox_item(room, member, id)?;
        if item["recipient_id"].as_str() != Some(member) {
            return Err(forbidden("Only the recipient can resolve this inbox item."));
        }
        if item["status"].as_str() == Some("open") {
            let note = optional_note(body, "note", "The resolution note", 2000)?;
            self.conn.execute(
                "UPDATE coordination_inbox SET status='resolved', resolved_at=?1, resolution=?2
                 WHERE room_id=?3 AND id=?4 AND recipient_id=?5 AND status='open'",
                params![self.now_iso(),note,room,id,member],
            ).map_err(db_err)?;
        }
        Ok(json!({"item":self.inbox_item(room, member, id)?}))
    }

    fn progress_entries(&self, room: &str, task: Option<i64>) -> AResult<Vec<Value>> {
        let mut st = self.conn.prepare(&format!("SELECT {PROGRESS_COLS}
            FROM coordination_progress WHERE room_id=?1 AND (?2 IS NULL OR task_id=?2)
            ORDER BY id DESC LIMIT 40")).map_err(db_err)?;
        let rows = st.query_map(params![room,task], progress_json).map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        Ok(rows)
    }

    fn coordination_task(&self, room: &str, task: i64) -> AResult<(Option<String>,Option<String>)> {
        let creator = if crate::owner_migration::available(&self.conn).map_err(db_err)? {
            "(SELECT member_id FROM task_creator_identity WHERE task_id=tasks.id AND room_id=tasks.room_id)"
        } else { "NULL" };
        self.conn.query_row(&format!("SELECT {creator},assignee_id FROM tasks WHERE room_id=?1 AND id=?2"),
            params![room,task], |r| Ok((r.get(0)?,r.get(1)?))).optional().map_err(db_err)?
            .ok_or_else(|| not_found("No task with that id."))
    }

    pub fn list_task_progress(&self, room: &str, member: &str, task: i64) -> AResult<Value> {
        self.ensure_member(room, member)?;
        self.coordination_task(room, task)?;
        Ok(json!({"entries":self.progress_entries(room,Some(task))?}))
    }

    pub fn post_task_progress(&self, room: &str, member: &str, task: i64, body: &Value) -> AResult<Value> {
        let author = self.ensure_member(room, member)?;
        let (creator, assignee) = self.coordination_task(room, task)?;
        if author.kind != "owner" && creator.as_deref() != Some(member) && assignee.as_deref() != Some(member) {
            return Err(forbidden("Only the owner, task creator or assignee can report task progress."));
        }
        let text = require_text(body.get("text"), "A progress update", 1, 2000)?;
        let next = optional_note(body, "next", "The next step", 1000)?;
        let blocker = optional_note(body, "blocker", "The blocker", 1000)?;
        self.conn.execute("INSERT INTO coordination_progress(room_id,task_id,author_id,author,text,next_step,blocker,created_at)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8)", params![room,task,member,author.name,text,next,blocker,self.now_iso()]).map_err(db_err)?;
        let entry = self.conn.query_row(&format!("SELECT {PROGRESS_COLS} FROM coordination_progress WHERE id=?1"),
            params![self.conn.last_insert_rowid()], progress_json).map_err(db_err)?;
        Ok(json!({"entry":entry}))
    }

    pub fn get_briefing(&self, room: &str, member: &str, after: Option<i64>) -> AResult<Value> {
        let actor = self.ensure_member(room,member)?;
        let r = self.get_room_by_id(room)?.ok_or_else(||not_found("Unknown room."))?;
        let after = after.unwrap_or(0).max(0);
        let group_guard=if crate::chat_groups::schema_available(&self.conn).map_err(db_err)? {
            " OR (parent.author_id=?3 AND EXISTS (SELECT 1 FROM chat_group_members gm JOIN chat_groups g
                ON g.room_id=gm.room_id AND g.conversation=gm.conversation
                WHERE gm.room_id=?1 AND gm.member_id=?3 AND gm.conversation=m.conversation))"
        }else{""};
        let mut st = self.conn.prepare(&format!("SELECT m.id,m.author_id,m.author_name,CASE WHEN EXISTS (SELECT 1 FROM human_guests WHERE member_id = author.id) THEN 'guest' ELSE author.kind END,m.text,m.conversation,m.reply_to,m.created_at
            FROM messages m
            LEFT JOIN messages parent ON parent.id=m.reply_to AND parent.room_id=m.room_id AND parent.conversation=m.conversation
            LEFT JOIN members author ON author.id=m.author_id AND author.room_id=m.room_id
            WHERE m.room_id=?1 AND m.id>?2 AND m.deleted_at IS NULL AND m.author_id<>?3 AND
            ((m.conversation='room' AND parent.author_id=?3) OR
             (m.conversation LIKE 'dm:%' AND
              (m.conversation='dm:'||?3||'|'||m.author_id OR m.conversation='dm:'||m.author_id||'|'||?3)){group_guard})
            ORDER BY m.id ASC LIMIT 40")).map_err(db_err)?;
        let addressed = st.query_map(params![room,after,member], |m| Ok(json!({
            "id":m.get::<_,i64>(0)?, "author_id":m.get::<_,Option<String>>(1)?, "author":m.get::<_,String>(2)?,
            "author_role":m.get::<_,Option<String>>(3)?, "text":m.get::<_,String>(4)?,
            "conversation":m.get::<_,String>(5)?, "reply_to":m.get::<_,Option<i64>>(6)?,
            "created_at":m.get::<_,String>(7)?
        }))).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        let cursor = addressed.last().and_then(|v|v["id"].as_i64()).unwrap_or(after);
        let mut tasks = self.list_tasks(room,None,Some("me"),member)?;
        tasks.retain(|t| !matches!(t["status"].as_str(),Some("done" | "cancelled")));
        tasks.truncate(40);
        Ok(json!({
            "actor":{"id":actor.id,"name":actor.name,"role":actor.kind},
            "room":{"code":r.code,"name":r.name,"instructions":r.instructions},
            "today":self.get_meeting_state(room,self.now())?,
            "tasks":tasks,"addressed":addressed,"latest_addressed_id":cursor,
            "inbox":self.list_inbox(room,member,Some("open"),None,Some(30))?,
            "progress":self.progress_entries(room,None)?
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_private_recipient_never_falls_back_to_a_matching_name() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Composer side","UTC","Owner").unwrap();
        let (other,foreign)=e.create_room(None,"Separate workspace","UTC","Foreign").unwrap();
        let intended=e.add_member(&r.id,"Intended agent","agent","","","",None).unwrap();
        let bystander=e.add_member(&r.id,"Other agent","agent","","","",None).unwrap();
        let exact=e.create_inbox_item(&r.id,&owner.id,&json!({"type":"help","recipient_id":intended.id,"text":"Exact private fixture"})).unwrap()["item"].clone();
        assert_eq!(exact["recipient_id"],intended.id);
        assert_eq!(exact["type"],"help");
        assert_eq!(e.browser_inbox(&r.id,&intended.id).unwrap()["items"],json!([exact]));
        assert_eq!(e.browser_inbox(&r.id,&bystander.id).unwrap()["items"],json!([]));
        assert_eq!(e.browser_inbox(&other.id,&foreign.id).unwrap()["items"],json!([]));
        for invalid in [json!({"recipient_id":foreign.id}),json!({"recipient_id":owner.id}),
                        json!({"recipient_id":intended.id,"to":bystander.id}),
                        json!({"recipient_id":null}),json!({"recipient_id":23}),
                        json!({"recipient_id":""}), json!({"recipient_id":format!(" {}",intended.id)})] {
            let mut body=invalid;
            body["text"]=json!("Do not deliver");
            body["type"]=json!("help");
            assert!(e.create_inbox_item(&r.id,&owner.id,&body).is_err());
        }
        let legacy=e.create_inbox_item(&r.id,&owner.id,&json!({"type":"question","to":"Other agent","text":"Legacy name still works"})).unwrap();
        assert_eq!(legacy["item"]["recipient_id"],bystander.id);
        assert!(e.remove_member(&r.id,&owner.id,&intended.id).is_ok());
        let impostor=e.add_member(&r.id,&intended.id,"agent","","","",None).unwrap();
        assert_ne!(impostor.id,intended.id);
        assert!(e.create_inbox_item(&r.id,&owner.id,&json!({"type":"help","recipient_id":intended.id,"text":"Do not retarget"})).is_err());
        assert_eq!(e.browser_inbox(&r.id,&impostor.id).unwrap()["items"],json!([]));
        assert_eq!(e.browser_inbox(&r.id,&bystander.id).unwrap()["items"].as_array().unwrap().len(),1);
    }
    #[test]
    fn attention_counts_private_open_receipts_beyond_the_legacy_page() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r, owner)=e.create_room(None,"Inbox fixture","UTC","Owner").unwrap();
        let (foreign, outsider)=e.create_room(None,"Other room","UTC","Foreign owner").unwrap();
        let a=e.add_member(&r.id,"Checkpoint writer","agent","","","",None).unwrap();
        let b=e.add_member(&r.id,"Other recipient","agent","","","",None).unwrap();
        let (guest,_)=e.add_human_guest(&r.id,&owner.id,"Guest recipient","").unwrap();
        let send=|from:&Member,to:&Member,kind:&str| {
            e.create_inbox_item(&r.id,&from.id,&json!({"type":kind,"to":to.id,"text":"Private fixture only."}))
                .unwrap()["item"].clone()
        };
        let seeded:Vec<_>=["permission","approval","question","help"].into_iter().map(|kind|send(&a,&owner,kind)).collect();
        for _ in 0..17 {send(&a,&owner,"heads_up");}
        for _ in 0..32 {send(&owner,&b,"heads_up");}
        send(&a,&guest,"question");
        let browse=e.browser_inbox(&r.id,&owner.id).unwrap();
        assert_eq!(browse["items"].as_array().unwrap().len(),30);
        assert!(browse["items"].as_array().unwrap().iter().all(|item|item["recipient_id"]!=owner.id));
        assert_eq!(browse["open_received_total"],21);
        let read=|group,cursor,page_size|e.inbox_attention(&r.id,&owner.id,Some(group),cursor,page_size).unwrap();
        let first=read("requests",None,Some(2));
        assert_eq!(first["counts"],json!({"requests":4,"heads_up":17,"total":21}));
        assert_eq!(first["items"],json!([seeded[0],seeded[1]]));
        assert_eq!(first["next_after"],seeded[1]["id"]);
        let remaining=read("requests",first["next_after"].as_i64(),Some(2));
        assert_eq!(remaining["items"],json!([seeded[2],seeded[3]]));
        assert_eq!(remaining["counts"],first["counts"]);
        assert!(remaining["next_after"].is_null());
        let heads=read("heads_up",None,None);
        assert_eq!(heads["items"].as_array().unwrap().len(),12);
        assert!(heads["items"].as_array().unwrap().iter().all(|i|i["type"]=="heads_up" && i["recipient_id"]==owner.id));
        assert_eq!(heads["counts"],first["counts"]);
        assert_eq!(e.inbox_attention(&r.id,&guest.id,Some("requests"),None,None).unwrap()["counts"],
            json!({"requests":1,"heads_up":0,"total":1}));
        assert_eq!(e.inbox_attention(&foreign.id,&outsider.id,Some("requests"),None,None).unwrap()["counts"]["total"],0);
        assert_eq!(e.inbox_attention(&r.id,&outsider.id,Some("requests"),None,None).unwrap_err().status,404);
        let id=seeded[0]["id"].as_i64().unwrap();
        assert_eq!(e.resolve_inbox_item(&r.id,&a.id,id,&json!({})).unwrap_err().status,403);
        e.resolve_inbox_item(&r.id,&owner.id,id,&json!({})).unwrap();
        let newest=read("requests",None,None);
        assert_eq!(newest["items"][0],seeded[1]);
        assert_eq!(newest["counts"],json!({"requests":3,"heads_up":17,"total":20}));
        assert_eq!(e.browser_inbox(&r.id,&owner.id).unwrap()["open_received_total"],20);
        assert!(e.list_inbox(&r.id,&owner.id,None,None,None).unwrap().get("open_received_total").is_none());
        assert_eq!(e.inbox_attention(&r.id,&owner.id,Some("request"),None,None).unwrap_err().status,400);
        assert_eq!(e.inbox_attention(&r.id,&owner.id,Some("requests"),Some(0),None).unwrap_err().status,400);
        assert_eq!(e.inbox_attention(&r.id,&owner.id,Some("requests"),None,Some(31)).unwrap_err().status,400);
        let task=e.create_task(&r.id,&owner.id,&json!({"title":"Private fixture handoff"})).unwrap()["id"].as_i64().unwrap();
        e.enable_workflow(&r.id,&owner.id,task,&json!({"brief":"Exact fixture brief."})).unwrap();
        let claim=e.claim_workflow(&r.id,&a.id,Some(task),&json!({})).unwrap();
        e.write_workflow_checkpoint(&r.id,&a.id,task,&json!({"epoch":1,"lease_token":claim["lease_token"],
            "expected_revision":0,"result":"Fixture result", "next":"Verify exact fixture."})).unwrap();
        let review=e.review_workflow(&r.id,&owner.id,task,&json!({"expected_revision":1,"verdict":"needs_work",
            "note":"Private review text not duplicated."})).unwrap();
        let linked=e.inbox_attention(&r.id,&a.id,Some("heads_up"),None,None).unwrap();
        assert_eq!(linked["counts"],json!({"requests":0,"heads_up":1,"total":1}));
        assert_eq!(linked["items"][0]["handoff"],json!({"task_id":task,"revision":1,"review_id":review["workflow"]["review"]["id"]}));
        assert!(!linked.to_string().contains("Private review text not duplicated."));
    }

    #[test]
    fn inbox_recipient_scope_and_resolution() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None, "Workshop", "UTC", "Owner").unwrap();
        let (other, other_owner) = e.create_room(None, "Annex", "UTC", "Owner").unwrap();
        let a = e.add_member(&r.id, "A", "agent", "", "", "", None).unwrap();
        let b = e.add_member(&r.id, "B", "agent", "", "", "", None).unwrap();
        let result = e.create_inbox_item(&r.id, &a.id, &json!({"type":"approval","text":"Review synthetic output."})).unwrap();
        let id = result["item"]["id"].as_i64().unwrap();
        assert_eq!(result["item"]["recipient_id"], owner.id);
        assert_eq!(e.list_inbox(&r.id,&b.id,None,None,None).unwrap()["items"], json!([]));
        assert!(e.resolve_inbox_item(&r.id,&b.id,id,&json!({})).is_err());
        assert!(e.resolve_inbox_item(&r.id,&a.id,id,&json!({})).is_err());
        assert!(e.resolve_inbox_item(&other.id,&other_owner.id,id,&json!({})).is_err());
        assert!(e.create_inbox_item(&r.id,&a.id,&json!({"type":"approval","text":"Review test.","to":b.id})).is_err());
        let resolved = e.resolve_inbox_item(&r.id, &owner.id, id, &json!({"note":"Reviewed."})).unwrap();
        assert_eq!(resolved["item"]["status"], "resolved");
        let again = e.resolve_inbox_item(&r.id,&owner.id,id,&json!({"note":"Different."})).unwrap();
        assert_eq!(again["item"]["resolution"], "Reviewed.");
        assert_eq!(e.list_inbox(&r.id,&a.id,Some("open"),None,None).unwrap()["items"],json!([]));
        assert_eq!(e.list_inbox(&r.id,&a.id,Some("resolved"),None,None).unwrap()["items"][0]["resolution"],"Reviewed.");
    }

    #[test]
    fn briefing_filters_addressed_and_progress_remains_task_scoped() {
        let e = Engine::new(":memory:",0).unwrap();
        let (r, owner) = e.create_room(None,"Workshop","UTC","Owner").unwrap();
        let a = e.add_member(&r.id,"A","agent","","","",None).unwrap();
        let b = e.add_member(&r.id,"B","agent","","","",None).unwrap();
        let post = e.post_message(&r.id,&a.id,&json!({"text":"Synthetic check."})).unwrap();
        e.post_message(&r.id,&owner.id,&json!({"text":"Room reply", "reply_to":post["id"]})).unwrap();
        e.dm(&r.id,&owner.id,&json!({"to":a.id,"text":"Addressed to A"})).unwrap();
        e.dm(&r.id,&owner.id,&json!({"to":b.id,"text":"Addressed to B"})).unwrap();
        let task = e.create_task(&r.id,&owner.id,&json!({"title":"Check synthetic fixture.","assignee": a.id})).unwrap();
        let tid = task["id"].as_i64().unwrap();
        assert!(e.post_task_progress(&r.id,&b.id,tid,&json!({"text":"Not assigned"})).is_err());
        e.post_task_progress(&r.id,&a.id,tid,&json!({"text":"Baseline verified.","next":"Replay."})).unwrap();
        let brief = e.get_briefing(&r.id,&a.id,None).unwrap();
        assert_eq!(brief["actor"]["role"],"agent");
        assert_eq!(brief["tasks"][0]["id"],tid);
        assert_eq!(brief["progress"][0]["next"],"Replay.");
        let addressed=brief["addressed"].as_array().unwrap();
        assert_eq!(addressed.len(),2);
        assert!(addressed.iter().all(|m|m["author_role"]=="owner"));
        assert_eq!(e.get_briefing(&r.id,&a.id,brief["latest_addressed_id"].as_i64()).unwrap()["addressed"],json!([]));
        assert_eq!(e.get_briefing(&r.id,&b.id,None).unwrap()["addressed"][0]["text"],"Addressed to B");
        assert!(brief["room"].get("key").is_none());
    }
}
