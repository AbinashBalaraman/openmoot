//! Read accepted updates from closed meetings without broadening day-state or chat.
use crate::engine::*;
use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde_json::{json, Value};

const MEETING_COLUMNS: &str = "
    m.id,m.kind,m.name,m.day,m.topic,m.ended_at,
    (SELECT COUNT(*) FROM meeting_updates u
     WHERE u.run_kind='meeting' AND u.run_id=m.id AND u.room_id=m.room_id)";
const HAS_UPDATES: &str = "EXISTS (SELECT 1 FROM meeting_updates u
    WHERE u.run_kind='meeting' AND u.run_id=m.id AND u.room_id=m.room_id)";

struct MeetingRow {
    id: i64,
    kind: String,
    name: String,
    day: String,
    topic: String,
    ended_at: Option<String>,
    update_count: i64,
}

impl MeetingRow {
    fn from_sql(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?, kind: r.get(1)?, name: r.get(2)?, day: r.get(3)?,
            topic: r.get(4)?, ended_at: r.get(5)?, update_count: r.get(6)?,
        })
    }

    fn cursor(&self) -> String {
        format!("{}:{}", self.day, self.id)
    }

    fn as_json(&self) -> Value {
        let prefix = if self.kind == "scheduled" { 'r' } else { 'a' };
        json!({
            "key": format!("{prefix}{}", self.id), "name": self.name, "day": self.day,
            "topic": self.topic, "ended_at": self.ended_at, "update_count": self.update_count,
        })
    }
}

fn positive_canonical(s: &str) -> Option<i64> {
    let n = s.parse::<i64>().ok()?;
    (n > 0 && n.to_string() == s).then_some(n)
}

fn history_cursor(cursor: &str) -> AResult<(&str, i64)> {
    let invalid = || bad("Use the next_before cursor returned by meeting history.");
    let (day, id) = cursor.split_once(':').ok_or_else(invalid)?;
    let id = positive_canonical(id).ok_or_else(invalid)?;
    let parsed = NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(|_| invalid())?;
    if day.len() != 10 || parsed.format("%Y-%m-%d").to_string() != day {
        return Err(invalid());
    }
    Ok((day, id))
}

fn limit(n: Option<i64>, default: i64, max: i64) -> AResult<i64> {
    let n = n.unwrap_or(default);
    if !(1..=max).contains(&n) {
        return Err(bad(format!("limit must be a whole number from 1 to {max}.")));
    }
    Ok(n)
}

fn read_tx(db: &Connection) -> AResult<Transaction<'_>> {
    Transaction::new_unchecked(db, TransactionBehavior::Deferred).map_err(db_err)
}

// Match the original closed-meeting history scope, never check-ins, summaries,
// open meetings, or an identically numbered run belonging to another room.
const CLOSED_UPDATE_JOIN: &str = "
    FROM meeting_updates u JOIN meeting_runs m ON m.id=u.run_id AND m.room_id=u.room_id
    WHERE u.room_id=?1 AND u.id=?2 AND u.run_kind='meeting'
      AND m.status='closed' AND m.kind IN ('adhoc','scheduled')";

pub(crate) fn validate_task_meeting_update(db: &Connection, room: &str, update: i64) -> AResult<()> {
    let found = db.query_row(
        &format!("SELECT 1 {CLOSED_UPDATE_JOIN}"),
        params![room, update], |_| Ok(()),
    ).optional().map_err(db_err)?;
    found.ok_or_else(|| not_found("No eligible closed meeting update with that source ID."))
}

impl Engine {
    pub fn read_task_meeting_source(&self, room: &str, viewer: &str, task: i64) -> AResult<Value> {
        let tx = read_tx(&self.conn)?;
        self.ensure_member(room, viewer)?;
        let unavailable = || not_found("No linked meeting update is available for that task.");
        let update: i64 = tx.query_row(
            "SELECT s.update_id FROM task_meeting_sources s JOIN tasks t
               ON t.id=s.task_id AND t.room_id=s.room_id
             WHERE s.room_id=?1 AND s.task_id=?2",
            params![room, task], |r| r.get(0),
        ).optional().map_err(db_err)?.ok_or_else(unavailable)?;
        let source = tx.query_row(
            &format!("SELECT u.id,u.author_name,u.author_id,u.body,u.at,m.id,m.kind,m.name,m.day,m.ended_at {CLOSED_UPDATE_JOIN}"),
            params![room, update], |r| {
                let kind: String = r.get(6)?;
                let run_id: i64 = r.get(5)?;
                let prefix = if kind == "scheduled" { 'r' } else { 'a' };
                Ok(json!({
                    "id":r.get::<_,i64>(0)?, "author":r.get::<_,String>(1)?,
                    "author_id":r.get::<_,Option<String>>(2)?, "body":r.get::<_,String>(3)?,
                    "at":r.get::<_,String>(4)?,
                    "meeting":{"key":format!("{prefix}{run_id}"), "name":r.get::<_,String>(7)?,
                        "day":r.get::<_,String>(8)?, "ended_at":r.get::<_,Option<String>>(9)?}
                }))
            },
        ).optional().map_err(db_err)?.ok_or_else(unavailable)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"source":source}))
    }

    pub fn list_meeting_history(
        &self, room: &str, viewer: &str, query: Option<&str>, before: Option<&str>, count: Option<i64>,
    ) -> AResult<Value> {
        let count = limit(count, 12, 30)?;
        if query.is_some_and(|q| q.chars().count() > 120) {
            return Err(bad("Meeting search is limited to 120 characters."));
        }
        let pattern = query.filter(|q| !q.trim().is_empty());
        let (day, id) = before.map(history_cursor).transpose()?.map_or((None, None), |(day, id)| (Some(day), Some(id)));
        let tx = read_tx(&self.conn)?;
        self.ensure_member(room, viewer)?;
        let mut rows = {
            let mut st = tx.prepare(&format!(
                "SELECT {MEETING_COLUMNS} FROM meeting_runs m
                 WHERE m.room_id=?1 AND m.status='closed' AND m.kind IN ('adhoc','scheduled')
                   AND {HAS_UPDATES} AND (?2 IS NULL OR (m.day,m.id)<(?2,?3))
                   AND (?4 IS NULL OR instr(lower(m.name),lower(?4))>0 OR instr(lower(m.topic),lower(?4))>0
                     OR EXISTS (SELECT 1 FROM meeting_updates u WHERE u.run_kind='meeting'
                              AND u.run_id=m.id AND u.room_id=m.room_id
                              AND instr(lower(u.body), lower(?4))>0))
                 ORDER BY m.day DESC,m.id DESC LIMIT ?5"
            )).map_err(db_err)?;
            let mapped = st.query_map(params![room, day, id, pattern, count+1], MeetingRow::from_sql).map_err(db_err)?;
            mapped.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?
        };
        let next_before = if rows.len() > count as usize {
            rows.pop();
            rows.last().map(MeetingRow::cursor)
        } else {
            None
        };
        let meetings: Vec<Value> = rows.iter().map(MeetingRow::as_json).collect();
        tx.commit().map_err(db_err)?;
        Ok(json!({"meetings":meetings,"next_before":next_before}))
    }

    pub fn read_meeting_updates(
        &self, room: &str, viewer: &str, meeting: &str, after: Option<i64>, count: Option<i64>,
    ) -> AResult<Value> {
        let count = limit(count, 20, 50)?;
        if after.is_some_and(|n| n <= 0) {
            return Err(bad("after must be a positive update ID."));
        }
        let (kind, rest) = if let Some(rest) = meeting.strip_prefix('a') {
            ("adhoc", rest)
        } else if let Some(rest) = meeting.strip_prefix('r') {
            ("scheduled", rest)
        } else {
            return Err(bad("Use the meeting key from meeting history."));
        };
        let id = positive_canonical(rest).ok_or_else(|| bad("Use the meeting key from meeting history."))?;
        let tx = read_tx(&self.conn)?;
        self.ensure_member(room, viewer)?;
        let parent = tx.query_row(&format!(
            "SELECT {MEETING_COLUMNS} FROM meeting_runs m
             WHERE m.room_id=?1 AND m.id=?2 AND m.kind=?3 AND m.status='closed' AND {HAS_UPDATES}"
        ), params![room, id, kind], MeetingRow::from_sql).optional().map_err(db_err)?
            .ok_or_else(|| not_found("No closed meeting updates found for that key in this room."))?;
        // Append order is stable even if the host clock moves between updates.
        // `after` points to the last returned ID, not the displayed timestamp.
        let mut rows = {
            let mut st = tx.prepare(
                "SELECT id,author_name,author_id,body,at FROM meeting_updates
                 WHERE run_kind='meeting' AND run_id=?1 AND room_id=?2 AND id>?3
                 ORDER BY id ASC LIMIT ?4"
            ).map_err(db_err)?;
            let mapped = st.query_map(params![id, room, after.unwrap_or(0), count+1], |r| {
                Ok((r.get::<_,i64>(0)?, json!({
                    "id":r.get::<_,i64>(0)?, "author":r.get::<_,String>(1)?,
                    "author_id":r.get::<_,Option<String>>(2)?, "body":r.get::<_,String>(3)?,
                    "at":r.get::<_,String>(4)?,
                })))
            }).map_err(db_err)?;
            mapped.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?
        };
        let next_after = if rows.len() > count as usize {
            rows.pop();
            rows.last().map(|(id, _)| *id)
        } else {
            None
        };
        let updates: Vec<Value> = rows.into_iter().map(|(_, update)| update).collect();
        tx.commit().map_err(db_err)?;
        Ok(json!({"meeting":parent.as_json(),"updates":updates,"next_after":next_after}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(e: &Engine, room: &str, day: &str, name: &str, topic: &str, kind: &str, status: &str) -> i64 {
        e.conn.execute(
            "INSERT INTO meeting_runs (room_id,day,name,topic,kind,status,opens_at,closes_at,ended_at,created_at)
             VALUES (?1,?2,?3,?4,?5,?6,'2027-01-01T00:00:00Z','2027-01-01T00:05:00Z',
                     '2027-01-01T00:05:00Z','2027-01-01T00:00:00Z')",
            params![room,day,name,topic,kind,status],
        ).unwrap();
        e.conn.last_insert_rowid()
    }

    fn post(e: &Engine, room: &str, meeting: i64, author: &Member, body: &str, time: &str, kind: &str) -> i64 {
        e.conn.execute(
            "INSERT INTO meeting_updates(room_id,run_id,run_kind,author_id,author_name,body,at)
             VALUES (?1,?2,?3,?4,?5,?6,?7)", params![room,meeting,kind,author.id,author.name,body,time],
        ).unwrap();
        e.conn.last_insert_rowid()
    }

    #[test]
    fn meeting_task_source_is_exact_scoped_immutable_and_atomic() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (room, owner) = e.create_room(None, "Fixture room", "UTC", "Owner").unwrap();
        let (outside, other) = e.create_room(None, "Outside fixture", "UTC", "Other owner").unwrap();
        let agent = e.add_member(&room.id, "Reader", "agent", "", "", "", None).unwrap();
        let (guest, _) = e.add_human_guest(&room.id, &owner.id, "Guest author", "").unwrap();
        let first = run(&e, &room.id, "2027-01-03", "Repeat", "", "adhoc", "closed");
        let second = run(&e, &room.id, "2027-01-04", "Repeat", "", "scheduled", "closed");
        let pending = run(&e, &room.id, "2027-01-04", "Open", "", "adhoc", "open");
        let outside_run = run(&e, &outside.id, "2027-01-04", "Outside", "", "adhoc", "closed");
        let content = "Fixture exact text";
        let time = "2027-01-01T00:01:00Z";
        let update = post(&e, &room.id, first, &guest, content, time, "meeting");
        let similarly_named = post(&e, &room.id, second, &owner, content, time, "meeting");
        let checkin = post(&e, &room.id, first, &owner, content, time, "checkin");
        let open = post(&e, &room.id, pending, &owner, content, time, "meeting");
        let foreign = post(&e, &outside.id, outside_run, &other, content, time, "meeting");
        let make = |author: &Member, id| e.create_task(&room.id, &author.id,
            &json!({"title":"Follow up","assignee":"Reader","source_meeting_update_id":id}));
        assert_eq!(make(&guest, update).unwrap_err().status, 403);
        assert_eq!(make(&agent, update).unwrap_err().status, 403);
        for invalid in [checkin, open, foreign] {
            assert_eq!(make(&owner, invalid).unwrap_err().status, 404);
        }
        assert_eq!(make(&owner, 0).unwrap_err().status, 400);
        for source in ["source_chat_message_id", "request_message_id"] {
            let mut body = json!({"title":"Conflicting sources","source_meeting_update_id":update});
            body[source] = json!(1);
            assert_eq!(e.create_task(&room.id,&owner.id,&body).unwrap_err().status, 400);
        }
        e.conn.execute_batch("CREATE TEMP TRIGGER reject_link BEFORE INSERT ON task_meeting_sources
                              BEGIN SELECT RAISE(ABORT,'fixture link failed'); END;").unwrap();
        assert!(make(&owner, update).is_err());
        assert!(e.list_tasks(&room.id, None, None, &owner.id).unwrap().is_empty());
        e.conn.execute_batch("DROP TRIGGER reject_link").unwrap();
        let task = make(&owner, update).unwrap();
        let id = task["id"].as_i64().unwrap();
        assert_eq!(task["source_meeting_update_id"], update);
        assert_eq!(task["assignee_id"], agent.id);
        assert_eq!(task["note"], "");
        assert_eq!(e.get_workflow(&room.id,&owner.id,id).unwrap()["workflow"], Value::Null);
        let expected = json!({"source":{"id":update,"author":guest.name,"author_id":guest.id,
            "body":content,"at":time,"meeting":{"key":format!("a{first}"),"name":"Repeat",
            "day":"2027-01-03","ended_at":"2027-01-01T00:05:00Z"}}});
        for member in [&owner, &agent, &guest] {
            assert_eq!(e.read_task_meeting_source(&room.id, &member.id, id).unwrap(), expected);
        }
        assert_eq!(e.read_task_meeting_source(&outside.id, &other.id, id).unwrap_err().status, 404);
        assert_eq!(e.update_task(&room.id, &owner.id, id,
            &json!({"source_meeting_update_id":similarly_named})).unwrap_err().status, 400);
        let plain = e.create_task(&room.id,&agent.id,&json!({"title":"Plain"})).unwrap();
        assert!(plain.get("source_meeting_update_id").is_none());
        assert_eq!(e.read_task_meeting_source(&room.id,&owner.id,plain["id"].as_i64().unwrap()).unwrap_err().status,404);
        e.conn.execute("DELETE FROM meeting_updates WHERE id=?1",params![update]).unwrap();
        assert_eq!(e.read_task_meeting_source(&room.id,&agent.id,id).unwrap_err().status,404);
        assert_eq!(e.list_tasks(&room.id,None,None,&agent.id).unwrap().iter()
            .find(|row| row["id"]==id).unwrap()["source_meeting_update_id"], update);
        e.delete_task(&room.id,&owner.id,id).unwrap();
        assert_eq!(e.conn.query_row("SELECT COUNT(*) FROM task_meeting_sources WHERE task_id=?1",
            params![id], |r|r.get::<_,i64>(0)).unwrap(), 0);
    }

    #[test]
    fn history_uses_a_room_local_day_and_run_cursor_and_literal_search() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None,"Sample room","Asia/Kolkata","Owner").unwrap();
        let (outside, other) = e.create_room(None,"Unrelated","UTC","Other owner").unwrap();
        let (guest, _) = e.add_human_guest(&r.id,&owner.id,"Guest","").unwrap();
        let same_day_first = run(&e,&r.id,"2027-01-04","Schedule count","Special TOPIC","scheduled","closed");
        let same_day_next = run(&e,&r.id,"2027-01-04","Mixed case A","Other","adhoc","closed");
        // Ingested later, but belongs to an earlier saved local day.
        let previous_day = run(&e,&r.id,"2027-01-03","Previous","Third","adhoc","closed");
        let only_checkin = run(&e,&r.id,"2027-01-05","Not a meeting update","Other","adhoc","closed");
        let still_open = run(&e,&r.id,"2027-01-05","Still taking updates","Other","adhoc","open");
        let foreign_run = run(&e,&outside.id,"2027-01-05","Other room","Secret","adhoc","closed");
        let time = "2027-01-04T00:00:00Z";
        post(&e,&r.id,same_day_first,&owner,"Literal %_ text",time,"meeting");
        post(&e,&r.id,same_day_next,&guest,"  Exact body தமிழ் 🙂 \n",time,"meeting");
        post(&e,&r.id,previous_day,&owner,"Accent É, only uppercase",time,"meeting");
        post(&e,&r.id,only_checkin,&owner,"Not a meeting update",time,"checkin");
        post(&e,&r.id,still_open,&owner,"Open is not historical",time,"meeting");
        post(&e,&outside.id,foreign_run,&other,"Foreign room fixture",time,"meeting");

        let p1 = e.list_meeting_history(&r.id,&guest.id,None,None,Some(1)).unwrap();
        assert_eq!(p1["meetings"][0]["key"],format!("a{same_day_next}"));
        assert_eq!(p1["next_before"],format!("2027-01-04:{same_day_next}"));
        assert!(p1["meetings"][0].get("updates").is_none());
        assert!(!p1.to_string().contains("Exact body"));
        let p2 = e.list_meeting_history(&r.id,&guest.id,None,p1["next_before"].as_str(),Some(1)).unwrap();
        assert_eq!(p2["meetings"][0]["key"],format!("r{same_day_first}"));
        let p3 = e.list_meeting_history(&r.id,&guest.id,None,p2["next_before"].as_str(),Some(1)).unwrap();
        assert_eq!(p3["meetings"][0]["key"],format!("a{previous_day}"));
        assert!(p3["next_before"].is_null());
        for (q, expected) in [
            ("SPECIAL topic",format!("r{same_day_first}")),
            ("mIXED cASE a",format!("a{same_day_next}")),
            ("%_",format!("r{same_day_first}")),
            ("தமிழ்",format!("a{same_day_next}")),
            ("Accent É",format!("a{previous_day}")),
        ] {
            let result = e.list_meeting_history(&r.id,&guest.id,Some(q),None,None).unwrap();
            assert_eq!(result["meetings"].as_array().unwrap().len(),1);
            assert_eq!(result["meetings"][0]["key"],expected);
        }
        assert_eq!(e.list_meeting_history(&r.id,&guest.id,Some("Accent é"),None,None).unwrap()["meetings"],json!([]));
        assert_eq!(e.list_meeting_history(&r.id,&guest.id,Some("Foreign room"),None,None).unwrap()["meetings"],json!([]));
        assert_eq!(e.list_meeting_history(&r.id,&guest.id,Some("  "),None,None).unwrap()["meetings"].as_array().unwrap().len(),3);
        assert_eq!(e.list_meeting_history(&r.id,&guest.id,Some(&"é".repeat(121)),None,None).unwrap_err().status,400);
        assert_eq!(e.list_meeting_history(&r.id,&guest.id,None,Some("2027-02-31:1"),None).unwrap_err().status,400);
        assert_eq!(e.list_meeting_history(&r.id,&guest.id,None,None,Some(31)).unwrap_err().status,400);
    }

    #[test]
    fn original_updates_page_by_append_order_even_if_host_clock_moves() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (r, owner) = e.create_room(None,"Detail","UTC","Owner").unwrap();
        let (outside, other) = e.create_room(None,"Other","UTC","Other owner").unwrap();
        let (guest, _) = e.add_human_guest(&r.id,&owner.id,"Guest","").unwrap();
        let meeting = run(&e,&r.id,"2027-01-03","Exact topic","Fixture","adhoc","closed");
        let first = "  Do not replace original text தமிழ் 🙂 \n";
        let a = post(&e,&r.id,meeting,&guest,first,"2027-01-03T00:02:00Z","meeting");
        // A same-ID check-in run is not part of the meeting.
        post(&e,&r.id,meeting,&owner,"Check-in-only update","2027-01-03T00:01:00Z","checkin");
        let b = post(&e,&r.id,meeting,&owner,"Appended after clock changed","2027-01-03T00:01:00Z","meeting");
        let key = format!("a{meeting}");
        let one = e.read_meeting_updates(&r.id,&guest.id,&key,None,Some(1)).unwrap();
        assert_eq!(one["meeting"]["update_count"],2);
        assert_eq!(one["updates"][0],json!({"id":a,"author":guest.name,"author_id":guest.id,
            "body":first,"at":"2027-01-03T00:02:00Z"}));
        assert_eq!(one["next_after"],a);
        let two = e.read_meeting_updates(&r.id,&guest.id,&key,Some(a),Some(1)).unwrap();
        assert_eq!(two["updates"][0]["id"],b);
        assert!(two["next_after"].is_null());
        assert_eq!(e.read_meeting_updates(&outside.id,&other.id,&key,None,None).unwrap_err().status,404);
        assert_eq!(e.read_meeting_updates(&r.id,&guest.id,&format!("r{meeting}"),None,None).unwrap_err().status,404);
        assert_eq!(e.read_meeting_updates(&r.id,&guest.id,&format!("c{meeting}"),None,None).unwrap_err().status,400);
        assert_eq!(e.read_meeting_updates(&r.id,&guest.id,&key,Some(0),None).unwrap_err().status,400);
        assert_eq!(e.read_meeting_updates(&r.id,&guest.id,&key,None,Some(51)).unwrap_err().status,400);
    }
}
