//! Additive stock-only schema. Old keyed snapshots can open without these
//! tables; never initialize or reinterpret encrypted files at serve time.
use rusqlite::Connection;

pub(crate) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS task_creator_identity (
    task_id INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
    member_id TEXT NOT NULL,
    reconciled_by TEXT,
    reconciled_at TEXT,
    reconciliation_note TEXT,
    CHECK ((reconciled_by IS NULL AND reconciled_at IS NULL AND reconciliation_note IS NULL)
        OR (reconciled_by IS NOT NULL AND reconciled_at IS NOT NULL AND reconciliation_note IS NOT NULL))
);
CREATE TABLE IF NOT EXISTS private_reminders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
    member_id TEXT NOT NULL REFERENCES members(id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    send_at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    delivered_at TEXT
);
CREATE INDEX IF NOT EXISTS private_reminders_member ON private_reminders(room_id, member_id, send_at, id);
CREATE INDEX IF NOT EXISTS private_reminders_due ON private_reminders(room_id, send_at, id) WHERE delivered_at IS NULL;
CREATE TABLE IF NOT EXISTS scheduled_room_delivery (
    schedule_id INTEGER PRIMARY KEY REFERENCES scheduled(id) ON DELETE CASCADE,
    message_id INTEGER NOT NULL UNIQUE REFERENCES messages(id) ON DELETE CASCADE
);
";

pub(crate) fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    // Pre-existing label-only tasks and quarantined 'me' rows are intentionally
    // unchanged: an owner label isn't proof and prior deliveries aren't private.
    conn.execute_batch(SCHEMA)
}

pub(crate) fn available(conn: &Connection) -> rusqlite::Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN
         ('task_creator_identity','private_reminders','scheduled_room_delivery')",
        [], |r| r.get(0),
    )?;
    match count {
        0 => Ok(false),
        3 => Ok(true),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{iso, Engine};
    use chrono::{Duration, TimeZone, Utc};
    use rusqlite::params;
    use serde_json::json;

    #[test]
    fn checkin_keeps_run_and_records_when_settings_change() {
        let mut engine = Engine::new(":memory:", 0).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 21, 9, 3, 0).unwrap();
        engine.offset_ms = (now - Utc::now()).num_milliseconds();
        let (room, owner) = engine.create_room(None, "Settings fixture", "UTC", "Maya").unwrap();
        engine.update_settings(&room.id, &json!({"meetings":[]})).unwrap();
        let receipt = engine.check_in(&room.id,&owner.id,"Ready").unwrap();
        let id = receipt["run_id"].as_i64().unwrap();
        engine.conn.execute(
            "INSERT INTO meeting_updates(room_id,run_kind,run_id,author_id,author_name,body,at)
             VALUES(?1,'checkin',?2,?3,?4,'Keeping this update',?5)",
            params![room.id,id,owner.id,owner.name,iso(now)],
        ).unwrap();
        let before = engine.get_settings(&room.id).unwrap();
        engine.conn.execute_batch(
            "CREATE TEMP TRIGGER fail_plan BEFORE INSERT ON meeting_schedule
             BEGIN SELECT RAISE(ABORT,'fixture failure'); END;"
        ).unwrap();
        let changed = json!({"checkins":{"first":"09:05","on":true},"meeting_end":"owner",
            "meetings":[{"id":"later","name":"Later","opens":"11:00","closes":"11:30","days":[1]}]});
        assert!(engine.update_settings(&room.id,&changed).is_err());
        assert_eq!(engine.get_settings(&room.id).unwrap(),before);
        engine.conn.execute_batch("DROP TRIGGER fail_plan").unwrap();
        engine.update_settings(&room.id,&changed).unwrap();
        engine.tick(now + Duration::minutes(3),true).unwrap();
        let former = engine.get_checkins_state(&room.id,now+Duration::minutes(3),None).unwrap();
        assert_eq!(former["open"]["id"],id);
        assert_eq!(former["open"]["came"],json!(["Maya"]));
        assert_eq!(former["open"]["updates"][0]["body"],"Keeping this update");
        engine.tick(now+Duration::minutes(8),true).unwrap();
        let after = engine.get_checkins_state(&room.id,now+Duration::minutes(8),None).unwrap();
        assert!(after["open"].is_null());
        assert!(after["today"].as_array().unwrap().iter().any(|r|r["id"]==id && r["status"]=="done" && r["came"]==1));
    }

    #[test]
    fn reminder_transaction_rolls_back_receipt_and_message_before_retry() {
        let engine = Engine::new(":memory:", 0).unwrap();
        let (room, owner) = engine.create_room(None, "Schedule fixture", "UTC", "Maya").unwrap();
        engine.update_settings(&room.id,&json!({"meetings":[],"checkins":{"on":false}})).unwrap();
        let now = engine.now();
        let data = engine.schedule_message(&room.id,&owner.id,&json!({
            "text":"Ordinary shared reminder","remind":"room","at":iso(now+Duration::seconds(2))
        })).unwrap();
        let id = data["id"].as_i64().unwrap();
        engine.conn.execute_batch(
            "CREATE TEMP TRIGGER fail_delivery_receipt BEFORE INSERT ON scheduled_room_delivery
             BEGIN SELECT RAISE(ABORT,'fixture failure'); END;"
        ).unwrap();
        let later = now+Duration::seconds(3);
        assert!(engine.tick(later,true).is_err());
        let count = |table, condition| -> i64 {
            engine.conn.query_row(&format!("SELECT count(*) FROM {table} WHERE {condition}"),[],|r|r.get(0)).unwrap()
        };
        assert_eq!(count("messages","kind='reminder'"),0);
        assert_eq!(count("scheduled","sent_at IS NOT NULL"),0);
        engine.conn.execute_batch("DROP TRIGGER fail_delivery_receipt").unwrap();
        engine.tick(later,true).unwrap();
        engine.tick(later,true).unwrap();
        assert_eq!(count("messages","kind='reminder'"),1);
        assert_eq!(count("scheduled_room_delivery",&format!("schedule_id={id}")),1);
        assert!(available(&engine.conn).unwrap());
    }
}
