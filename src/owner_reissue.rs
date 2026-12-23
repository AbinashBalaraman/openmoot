//! Offline maintenance for an existing, stopped, operator-controlled database.
use crate::engine::random_hex;
use rusqlite::{params, Connection, TransactionBehavior};
#[cfg(not(feature = "sqlite-sqlcipher"))]
use rusqlite::OpenFlags;
use serde_json::{json, Value};
use std::{io::Write, path::Path};

#[cfg(not(feature = "sqlite-sqlcipher"))]
const USAGE: &str = "Usage: openmoot rotate-owner-key --db PATH --room CODE --confirm-room CODE [--json]\nStop the OpenMoot service first. Run from a private terminal; the one-time receipt contains the new owner key.";
#[cfg(feature = "sqlite-sqlcipher")]
const USAGE: &str = "Usage: openmoot rotate-owner-key --db ABSOLUTE_ENCRYPTED_DB --room CODE --confirm-room CODE --key-fd FD [--json]\nStop OpenMoot first. FD supplies the existing database passphrase only. The one-time receipt contains a new room owner credential, not a new database key.";
const NOT_DB: &str = "Select an existing ordinary OpenMoot database file; no database was created or initialized.";
const WRONG_ROOM: &str = "The requested room is not in this database. No key was changed.";
const INCONSISTENT: &str = "The selected room does not have one consistent owner credential. No key was changed.";
const FAILED: &str = "Could not complete the offline key replacement. Make sure the service is stopped and the existing database is writable.";
const RECEIPT_FAILED: &str = "The owner key changed, but the receipt could not be written. With the service stopped, run the command again in a private terminal.";

struct Options<'a> {
    db: &'a str,
    room: &'a str,
    json: bool,
    #[cfg(feature = "sqlite-sqlcipher")]
    key_fd: i32,
}

fn options(args: &[String]) -> Result<Options<'_>, &'static str> {
    let mut db = None;
    let mut room = None;
    let mut confirmation = None;
    let mut as_json = false;
    #[cfg(feature = "sqlite-sqlcipher")]
    let mut key_fd = None;
    let mut args = args.iter().map(String::as_str);
    while let Some(flag) = args.next() {
        let slot = match flag {
            "--db" => &mut db,
            "--room" => &mut room,
            "--confirm-room" => &mut confirmation,
            #[cfg(feature = "sqlite-sqlcipher")]
            "--key-fd" => &mut key_fd,
            "--json" if !as_json => { as_json = true; continue; }
            _ => return Err(USAGE),
        };
        if slot.is_some() { return Err(USAGE); }
        *slot = Some(args.next().filter(|s| !s.trim().is_empty() && !s.starts_with("--")).ok_or(USAGE)?);
    }
    let db = db.ok_or(USAGE)?;
    let room = room.ok_or(USAGE)?;
    if confirmation != Some(room) {
        return Err("The explicit room code and confirmation must match exactly. No key was changed.");
    }
    #[cfg(feature = "sqlite-sqlcipher")]
    let key_fd = key_fd.and_then(|arg| arg.parse::<i32>().ok()).filter(|fd| *fd >= 3).ok_or(USAGE)?;
    Ok(Options { db, room, json: as_json, #[cfg(feature = "sqlite-sqlcipher")] key_fd })
}

#[cfg(not(feature = "sqlite-sqlcipher"))]
fn open_existing(db: &str) -> Result<Connection, &'static str> {
    if db == ":memory:" || db.starts_with("file:") {
        return Err(NOT_DB);
    }
    let file = Path::new(db);
    let regular = std::fs::symlink_metadata(file).is_ok_and(|m| m.is_file());
    if !regular { return Err(NOT_DB); }
    Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|_| NOT_DB)
}

// Every namespace is checked independently of SQLite's per-table uniqueness.
const KEY_LOCATIONS: &str = "SELECT
    (SELECT count(*) FROM rooms WHERE key=?1) +
    (SELECT count(*) FROM members WHERE api_key=?1) +
    (SELECT count(*) FROM human_guests WHERE web_key=?1) +
    (SELECT count(*) FROM observer_access WHERE access_key=?1)";

fn reissue(conn: &mut Connection, code: &str) -> Result<Value, &'static str> {
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table'
         AND name IN ('rooms','members','tasks','human_guests','observer_access')",
        [], |r| r.get(0),
    ).map_err(|_| NOT_DB)?;
    if tables != 5 { return Err(NOT_DB); }

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_| FAILED)?;
    let mut rooms = tx.prepare("SELECT id,key FROM rooms WHERE code=?1 COLLATE BINARY LIMIT 2")
        .map_err(|_| NOT_DB)?;
    let found = rooms.query_map(params![code], |r| Ok((r.get::<_, String>(0)?,r.get::<_, String>(1)?)))
        .map_err(|_| NOT_DB)?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| NOT_DB)?;
    drop(rooms);
    let (room, old) = match found.as_slice() {
        [] => return Err(WRONG_ROOM),
        [one] => one,
        _ => return Err(INCONSISTENT),
    };
    let mut owners = tx.prepare(
        "SELECT id,api_key FROM members WHERE room_id=?1 AND kind='owner' LIMIT 2",
    ).map_err(|_| NOT_DB)?;
    let found = owners.query_map(params![room], |r| Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?)))
        .map_err(|_| NOT_DB)?.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| INCONSISTENT)?;
    drop(owners);
    let owner = match found.as_slice() {
        [(id, Some(key))] if !old.trim().is_empty() && key == old => id,
        _ => return Err(INCONSISTENT),
    };
    let count = |key: &str| -> Result<i64, &'static str> {
        tx.query_row(KEY_LOCATIONS, params![key], |r| r.get(0)).map_err(|_| NOT_DB)
    };
    if count(old)? != 2 { return Err(INCONSISTENT); }
    let mut fresh = None;
    for _ in 0..8 {
        let key = format!("or_{}", random_hex(18));
        if count(&key)? == 0 { fresh = Some(key); break; }
    }
    let fresh = fresh.ok_or(FAILED)?;
    let changes = || -> Result<i64, &'static str> {
        tx.query_row("SELECT total_changes()", [], |r| r.get(0)).map_err(|_| FAILED)
    };
    let before = changes()?;
    let updated_room = tx.execute(
        "UPDATE rooms SET key=?1 WHERE id=?2 AND key=?3",
        params![fresh,room,old],
    ).map_err(|_| FAILED)?;
    let updated_owner = tx.execute(
        "UPDATE members SET api_key=?1 WHERE room_id=?2 AND id=?3 AND kind='owner' AND api_key=?4",
        params![fresh,room,owner,old],
    ).map_err(|_| FAILED)?;
    if updated_room != 1 || updated_owner != 1 || changes()? != before + 2
        || count(old)? != 0 || count(&fresh)? != 2 {
        return Err(FAILED);
    }
    tx.commit().map_err(|_| FAILED)?;
    Ok(json!({"room":{"id":room,"code":code},"owner":{"id":owner},"owner_key":fresh}))
}

pub fn run(args: &[String]) -> Result<(), String> {
    if args.len() == 1 && matches!(args[0].as_str(), "--help" | "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let opts = options(args)?;
    #[cfg(not(feature = "sqlite-sqlcipher"))]
    let mut conn = open_existing(opts.db)?;
    #[cfg(feature = "sqlite-sqlcipher")]
    let crate::cipher_store::GuardedRoom {mut conn, lock: _lock} = {
        use crate::cipher_store::{open_guarded, take_key};
        let key = take_key(opts.key_fd)?;
        open_guarded(Path::new(opts.db), opts.room, &key, false)?
    };
    let receipt = reissue(&mut conn, opts.room)?;
    let mut stdout = std::io::stdout().lock();
    if opts.json {
        writeln!(stdout, "{receipt}").map_err(|_| RECEIPT_FAILED)?;
    } else {
        let key = receipt["owner_key"].as_str().ok_or(RECEIPT_FAILED)?;
        writeln!(stdout, "Owner key: {key}\nSave this key privately before restarting OpenMoot. Update owner clients only; other member keys are unchanged. Keep the key out of chat, URLs, and logs.").map_err(|_| RECEIPT_FAILED)?;
    }
    stdout.flush().map_err(|_| RECEIPT_FAILED.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;

    #[test]
    fn rotation_changes_both_owner_keys_preserves_ids_and_rolls_back_invalid_records() {
        let mut engine = Engine::new(":memory:", 0).unwrap();
        let (room, owner) = engine.create_room(Some("Case"), "Fixture", "UTC", "Owner").unwrap();
        let (other, _) = engine.create_room(Some("Other"), "Other", "UTC", "Other owner").unwrap();
        let agent = engine.add_member(&room.id,"Reader","agent","","","",Some("fixture-agent")).unwrap();
        let (guest, guest_key) = engine.add_human_guest(&room.id,&owner.id,"Fixture guest","").unwrap();
        let task = engine.create_task(&room.id,&owner.id,&json!({"title":"Existing fixture","assignee":"Reader"})).unwrap();
        assert_eq!(reissue(&mut engine.conn,"case").unwrap_err(),WRONG_ROOM);
        engine.conn.execute("UPDATE members SET api_key=NULL WHERE id=?1",params![owner.id]).unwrap();
        assert_eq!(reissue(&mut engine.conn,"Case").unwrap_err(),INCONSISTENT);
        engine.conn.execute("UPDATE members SET api_key=?1 WHERE id=?2",params![room.key,owner.id]).unwrap();
        engine.conn.execute_batch("CREATE TEMP TRIGGER fixture_reject_key BEFORE UPDATE OF api_key ON members BEGIN SELECT RAISE(ABORT,'fixture abort'); END;").unwrap();
        assert_eq!(reissue(&mut engine.conn,"Case").unwrap_err(),FAILED);
        assert_eq!(engine.resolve_token(&room.key).unwrap().unwrap().1.id,owner.id);
        engine.conn.execute_batch("DROP TRIGGER fixture_reject_key;").unwrap();
        let receipt = reissue(&mut engine.conn,"Case").unwrap();
        assert_eq!(receipt["room"],json!({"id":room.id,"code":"Case"}));
        assert_eq!(receipt["owner"]["id"],owner.id);
        let fresh = receipt["owner_key"].as_str().unwrap();
        assert!(fresh.starts_with("or_") && fresh.len()==39);
        assert!(engine.resolve_token(&room.key).unwrap().is_none());
        assert_eq!(engine.resolve_token(fresh).unwrap().unwrap().1.id,owner.id);
        assert_eq!(engine.get_room_by_id(&room.id).unwrap().unwrap().key,fresh);
        assert_eq!(engine.resolve_token(&other.key).unwrap().unwrap().0.id,other.id);
        assert_eq!(engine.resolve_token("fixture-agent").unwrap().unwrap().1.id,agent.id);
        assert_eq!(engine.resolve_token(&guest_key).unwrap().unwrap().1.id,guest.id);
        let owner_tasks=engine.list_tasks(&room.id,None,None,&owner.id).unwrap();
        assert_eq!(owner_tasks,vec![task.clone()]); // same identity before/after key rotation
        let reader_tasks=engine.list_tasks(&room.id,None,None,&agent.id).unwrap();
        assert_eq!(reader_tasks.len(),1);
        assert_eq!(reader_tasks[0]["id"],task["id"]);
        assert_eq!(reader_tasks[0]["capabilities"]["delete"],false);
        assert_eq!(task["capabilities"]["delete"],true);
    }
}
