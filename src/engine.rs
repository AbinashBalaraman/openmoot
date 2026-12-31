// Core OpenRoom engine: SQLite persistence, timetable ticks, rooms, chat, tasks,
// requests, files, members and the composite state view.
use crate::db::initialize_stock_schema;
use crate::schedule::*;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rand::Rng;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Map, Value};

#[derive(Debug, Clone)]
pub struct AppError {
    pub status: u16,
    pub message: String,
}
impl AppError {
    pub fn new(status: u16, msg: impl Into<String>) -> Self {
        Self {
            status,
            message: msg.into(),
        }
    }
}
pub fn bad(m: impl Into<String>) -> AppError {
    AppError::new(400, m)
}
pub fn not_found(m: impl Into<String>) -> AppError {
    AppError::new(404, m)
}
pub fn conflict(m: impl Into<String>) -> AppError {
    AppError::new(409, m)
}
pub fn forbidden(m: impl Into<String>) -> AppError {
    AppError::new(403, m)
}
pub type AResult<T> = Result<T, AppError>;

pub const REACTION_EMOJI: [&str; 12] = [
    "👍", "✅", "👀", "❤️", "😂", "🎉", "🔥", "🤔", "👎", "🚀", "🙏", "💡",
];
pub const TASK_STATUSES: [&str; 5] = ["open", "taken", "done", "stuck", "cancelled"];

pub fn random_hex(bytes: usize) -> String {
    let mut rng = rand::thread_rng();
    (0..bytes)
        .map(|_| format!("{:02x}", rng.gen::<u8>()))
        .collect()
}
pub fn iso(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}
pub fn parse_iso(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
        .or_else(|| {
            chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
                .ok()
                .map(|n| n.and_utc())
        })
}

pub fn jstr(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}
pub fn jtrim(v: &Value, k: &str) -> String {
    jstr(v, k).trim().to_string()
}
pub fn jopt(v: &Value, k: &str) -> Option<String> {
    match v.get(k) {
        Some(Value::String(s)) => {
            if s.is_empty() {
                None
            } else {
                Some(s.clone())
            }
        }
        Some(Value::Null) | None => None,
        Some(other) => Some(other.to_string()),
    }
}
pub fn jid(v: &Value, k: &str) -> Option<String> {
    match v.get(k) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}
pub fn require_text(v: Option<&Value>, label: &str, min: usize, max: usize) -> AResult<String> {
    let s = match v {
        Some(Value::String(s)) => s.trim().to_string(),
        _ => String::new(),
    };
    if s.chars().count() < min {
        return Err(bad(format!("{} can't be empty.", label)));
    }
    if s.chars().count() > max {
        return Err(bad(format!(
            "{} is too long (max {} characters).",
            label, max
        )));
    }
    Ok(s)
}
fn non_empty(s: String, fallback: &str) -> String {
    if s.trim().is_empty() {
        fallback.to_string()
    } else {
        s
    }
}

#[derive(Clone, Debug)]
pub struct Room {
    pub id: String,
    pub code: String,
    pub name: String,
    pub key: String,
    pub timezone: String,
    pub group_name: String,
    pub instructions: String,
    pub meeting_end: String,
    pub notify: String,
    pub checkins_json: String,
    pub created_at: String,
}
#[derive(Clone, Debug)]
pub struct Member {
    pub id: String,
    pub room_id: String,
    pub name: String,
    pub kind: String,
    pub vendor: String,
    pub app: String,
    pub good_at: String,
    pub api_key: Option<String>,
    pub notebook: String,
    pub last_seen_at: Option<String>,
    pub active_at: Option<String>,
    pub here_now: i64,
    pub last_read_id: i64,
    #[allow(dead_code)]
    pub created_at: String,
}

// On Unix, ordinary local paths get private creation modes. Nothing here
// changes permissions on an existing file or directory. The parent path is
// assumed to be operator controlled, not a shared-directory security boundary.
#[cfg(unix)]
fn open_private_local_db(path: &std::path::Path) -> AResult<Connection> {
    use rusqlite::OpenFlags;
    use std::fs::{DirBuilder, OpenOptions};
    use std::io::ErrorKind;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        DirBuilder::new().recursive(true).mode(0o700).create(parent)
            .map_err(|e| AppError::new(500, format!("Could not create database directory: {}", e)))?;
    }
    // O_EXCL sets the mode before SQLite can write, without reopening an
    // existing file for modification or doing a post-creation chmod.
    match OpenOptions::new().write(true).create_new(true).mode(0o600).open(path) {
        Ok(file) => drop(file),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(AppError::new(500, format!("Could not create database file: {}", e))),
    }
    // If the file disappears before SQLite opens it, fail rather than letting
    // SQLite create a replacement with its wider default mode.
    let flags = OpenFlags::default() & !OpenFlags::SQLITE_OPEN_CREATE;
    Connection::open_with_flags(path, flags)
        .map_err(|e| AppError::new(500, format!("Could not open database: {}", e)))
}

fn open_legacy_db(path: &str) -> AResult<Connection> {
    if path != ":memory:" {
        if let Some(parent) = std::path::Path::new(path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    Connection::open(path)
        .map_err(|e| AppError::new(500, format!("Could not open database: {}", e)))
}

pub fn open_db(path: &str) -> AResult<Connection> {
    #[cfg(unix)]
    let conn = if !path.is_empty() && path != ":memory:" && !path.starts_with("file:") {
        open_private_local_db(std::path::Path::new(path))?
    } else {
        open_legacy_db(path)?
    };
    #[cfg(not(unix))]
    let conn = open_legacy_db(path)?;

    initialize_stock_schema(&conn)
        .map_err(|e| AppError::new(500, format!("Could not initialise database: {}", e)))?;
    Ok(conn)
}

pub struct Engine {
    pub conn: Connection,
    pub offset_ms: i64,
    pub last_tick: std::cell::Cell<Option<std::time::Instant>>,
}

impl Engine {
    pub fn new(path: &str, offset_ms: i64) -> AResult<Engine> {
        Ok(Engine {
            conn: open_db(path)?,
            offset_ms,
            last_tick: Default::default(),
        })
    }
    pub fn now(&self) -> DateTime<Utc> {
        Utc::now() + Duration::milliseconds(self.offset_ms)
    }
    pub fn now_iso(&self) -> String {
        iso(self.now())
    }

    // ---------- rooms & members ----------

    fn room_from_row(row: &rusqlite::Row) -> rusqlite::Result<Room> {
        Ok(Room {
            id: row.get(0)?,
            code: row.get(1)?,
            name: row.get(2)?,
            key: row.get(3)?,
            timezone: row.get(4)?,
            group_name: row.get(5)?,
            instructions: row.get(6)?,
            meeting_end: row.get(7)?,
            notify: row.get(8)?,
            checkins_json: row.get(9)?,
            created_at: row.get(10)?,
        })
    }
    fn member_from_row(row: &rusqlite::Row) -> rusqlite::Result<Member> {
        Ok(Member {
            id: row.get(0)?,
            room_id: row.get(1)?,
            name: row.get(2)?,
            kind: row.get(3)?,
            vendor: row.get(4)?,
            app: row.get(5)?,
            good_at: row.get(6)?,
            api_key: row.get(7)?,
            notebook: row.get(8)?,
            last_seen_at: row.get(9)?,
            active_at: row.get(10)?,
            here_now: row.get(11)?,
            last_read_id: row.get(12)?,
            created_at: row.get(13)?,
        })
    }
    const ROOM_COLS: &'static str = "id, code, name, key, timezone, group_name, instructions, meeting_end, notify, checkins_json, created_at";
    const MEMBER_COLS: &'static str = "id, room_id, name, CASE WHEN EXISTS (SELECT 1 FROM human_guests WHERE member_id = members.id) THEN 'guest' ELSE kind END, vendor, app, good_at, api_key, notebook, last_seen_at, active_at, here_now, last_read_id, created_at";

    pub fn get_rooms(&self) -> AResult<Vec<Room>> {
        let sql = format!("SELECT {} FROM rooms ORDER BY created_at", Self::ROOM_COLS);
        let mut st = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = st.query_map([], Self::room_from_row).map_err(db_err)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }
    pub fn get_room_by_id(&self, id: &str) -> AResult<Option<Room>> {
        let sql = format!("SELECT {} FROM rooms WHERE id = ?", Self::ROOM_COLS);
        self.conn
            .query_row(&sql, params![id], Self::room_from_row)
            .optional()
            .map_err(db_err)
    }
    pub fn get_room_by_code(&self, code: &str) -> AResult<Option<Room>> {
        let sql = format!("SELECT {} FROM rooms WHERE code = ?", Self::ROOM_COLS);
        self.conn
            .query_row(&sql, params![code], Self::room_from_row)
            .optional()
            .map_err(db_err)
    }
    pub fn list_members(&self, room_id: &str) -> AResult<Vec<Member>> {
        let sql = format!("SELECT {} FROM members WHERE room_id = ? ORDER BY kind = 'owner' DESC, created_at, name", Self::MEMBER_COLS);
        let mut st = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = st
            .query_map(params![room_id], Self::member_from_row)
            .map_err(db_err)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }
    pub fn get_member(&self, id: &str) -> AResult<Option<Member>> {
        let sql = format!("SELECT {} FROM members WHERE id = ?", Self::MEMBER_COLS);
        self.conn
            .query_row(&sql, params![id], Self::member_from_row)
            .optional()
            .map_err(db_err)
    }
    pub fn find_member(&self, room_id: &str, name_or_id: &str) -> AResult<Option<Member>> {
        let sql = format!(
            "SELECT {} FROM members WHERE room_id = ? AND (id = ? OR lower(name) = lower(?))",
            Self::MEMBER_COLS
        );
        self.conn
            .query_row(
                &sql,
                params![room_id, name_or_id, name_or_id],
                Self::member_from_row,
            )
            .optional()
            .map_err(db_err)
    }
    pub fn get_owner(&self, room_id: &str) -> AResult<Option<Member>> {
        let sql = format!("SELECT {} FROM members WHERE room_id = ? AND kind = 'owner' ORDER BY created_at LIMIT 1", Self::MEMBER_COLS);
        self.conn
            .query_row(&sql, params![room_id], Self::member_from_row)
            .optional()
            .map_err(db_err)
    }
    pub fn ensure_member(&self, room_id: &str, member_id: &str) -> AResult<Member> {
        let sql=format!("SELECT {} FROM members WHERE id=?1 AND room_id=?2", Self::MEMBER_COLS);
        self.conn.query_row(&sql,params![member_id,room_id],Self::member_from_row)
            .optional().map_err(db_err)?.ok_or_else(||not_found("That member is not in this room."))
    }
    pub fn resolve_token(&self, token: &str) -> AResult<Option<(Room, Member)>> {
        if token.is_empty() {
            return Ok(None);
        }
        let sql = format!(
            "SELECT {} FROM members WHERE api_key = ?",
            Self::MEMBER_COLS
        );
        if let Some(m) = self
            .conn
            .query_row(&sql, params![token], Self::member_from_row)
            .optional()
            .map_err(db_err)?
        {
            if let Some(room) = self.get_room_by_id(&m.room_id)? {
                return Ok(Some((room, m)));
            }
        }
        let guest_id: Option<String> = self.conn.query_row(
            "SELECT member_id FROM human_guests WHERE web_key = ?",
            params![token], |r| r.get(0),
        ).optional().map_err(db_err)?;
        if let Some(id) = guest_id {
            if let Some(member) = self.get_member(&id)? {
                if let Some(room) = self.get_room_by_id(&member.room_id)? {
                    return Ok(Some((room, member)));
                }
            }
        }
        let sql = format!("SELECT {} FROM rooms WHERE key = ?", Self::ROOM_COLS);
        if let Some(room) = self
            .conn
            .query_row(&sql, params![token], Self::room_from_row)
            .optional()
            .map_err(db_err)?
        {
            if let Some(owner) = self.get_owner(&room.id)? {
                return Ok(Some((room, owner)));
            }
        }
        Ok(None)
    }
    pub fn create_room(
        &self,
        code: Option<&str>,
        name: &str,
        tz: &str,
        owner_name: &str,
    ) -> AResult<(Room, Member)> {
        let name = name.trim();
        let owner_name = owner_name.trim();
        let tz = tz.trim();
        if name.is_empty() || owner_name.is_empty() {
            return Err(bad("Give the room and its owner nonempty names."));
        }
        if parse_tz(tz).is_err() {
            return Err(bad("Pick a valid IANA time zone, like Asia/Kolkata."));
        }
        let code = code.map(str::trim);
        if code.is_some_and(str::is_empty) {
            return Err(bad("Give the room a nonempty code."));
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        let now = self.now_iso();
        let id = format!("r_{}", random_hex(6));
        let room_code = code
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("r{}", random_hex(6)));
        let key = format!("or_{}", random_hex(18));
        self.conn.execute("INSERT INTO rooms (id, code, name, key, timezone, group_name, checkins_json, created_at) VALUES (?, ?, ?, ?, ?, 'Group chat', ?, ?)",
            params![id, room_code, name, key, tz, default_checkins().to_string(), now]).map_err(db_err)?;
        for (i, m) in default_meetings().iter().enumerate() {
            let days = m.get("days").cloned().unwrap_or(json!([])).to_string();
            self.conn.execute("INSERT INTO meeting_schedule (room_id, id, name, opens, closes, days_json, position) VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![id, jstr(m, "id"), jstr(m, "name"), jstr(m, "opens"), jstr(m, "closes"), days, i as i64]).map_err(db_err)?;
        }
        let owner = self.add_member(&id, owner_name, "owner", "", "", "", Some(&key))?;
        let room = self.get_room_by_id(&id)?.ok_or_else(|| not_found("Room not found."))?;
        tx.commit().map_err(db_err)?;
        Ok((room, owner))
    }
    pub fn add_member(
        &self,
        room_id: &str,
        name: &str,
        kind: &str,
        vendor: &str,
        app: &str,
        good_at: &str,
        api_key: Option<&str>,
    ) -> AResult<Member> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err(bad("Give this member a name."));
        }
        if self.find_member(room_id, clean)?.is_some() {
            return Err(conflict(format!(
                "There is already someone named {} in this room.",
                clean
            )));
        }
        let id = format!("m-{}", random_hex(8));
        let key = api_key
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("or_{}", random_hex(16)));
        let now = self.now_iso();
        // The owner insert already belongs to create_room. Dedicated agents
        // get an atomic registration transport cut even on the ordinary
        // add-member path, before any subsequent room messages can arrive.
        let tx=if kind=="agent" && crate::agent_notifications::AVAILABLE && self.conn.is_autocommit(){
            Some(Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?)
        }else{None};
        self.conn.execute("INSERT INTO members (id, room_id, name, kind, vendor, app, good_at, api_key, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![id, room_id, clean, kind, vendor, app, good_at, key, now]).map_err(db_err)?;
        if kind=="agent" {self.notification_registration_in_tx(room_id,&id,"registration")?;}
        let result=self.get_member(&id)?.ok_or_else(||not_found("Member unavailable."))?;
        if let Some(tx)=tx{tx.commit().map_err(db_err)?;}
        Ok(result)
    }

    pub fn add_human_guest(&self, room_id: &str, actor_id: &str, name: &str, good_at: &str) -> AResult<(Member, String)> {
        if self.ensure_member(room_id, actor_id)?.kind != "owner" {
            return Err(forbidden("Only the room owner can add guests."));
        }
        let name = require_text(Some(&json!(name)), "Guest name", 1, 40)?;
        if self.find_member(room_id, &name)?.is_some() {
            return Err(conflict("There is already someone with that name in this room."));
        }
        let id = format!("m-{}", random_hex(8));
        let key = format!("om_guest_{}", random_hex(24));
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        tx.execute(
            "INSERT INTO members (id,room_id,name,kind,good_at,api_key,created_at) VALUES (?,?,?,'agent',?,NULL,?)",
            params![id,room_id,name,good_at.trim().chars().take(160).collect::<String>(),self.now_iso()],
        ).map_err(db_err)?;
        tx.execute("INSERT INTO human_guests (member_id,web_key) VALUES (?,?)", params![id,key]).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        let member = self.get_member(&id)?.ok_or_else(|| not_found("Guest not found."))?;
        Ok((member, key))
    }

    // ---------- settings ----------

    pub fn get_meeting_schedule(&self, room_id: &str) -> AResult<Vec<Value>> {
        let mut st = self.conn.prepare("SELECT id, name, opens, closes, days_json FROM meeting_schedule WHERE room_id = ? ORDER BY position, id").map_err(db_err)?;
        let rows = st.query_map(params![room_id], |r| {
            let id: String = r.get(0)?; let name: String = r.get(1)?; let opens: String = r.get(2)?; let closes: String = r.get(3)?; let days: String = r.get(4)?;
            Ok(json!({"id": id, "name": name, "opens": opens, "closes": closes, "days": serde_json::from_str::<Value>(&days).unwrap_or(json!([]))}))
        }).map_err(db_err)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }
    pub fn get_checkin_config(&self, room_id: &str) -> AResult<Value> {
        let room = self.get_room_by_id(room_id)?;
        let raw: Value = room
            .and_then(|r| serde_json::from_str(&r.checkins_json).ok())
            .unwrap_or_else(|| json!({}));
        let mut merged = default_checkins();
        if let (Some(dst), Some(src)) = (merged.as_object_mut(), raw.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        Ok(validate_checkins(&merged, &default_checkins()).unwrap_or_else(|_| default_checkins()))
    }
    pub fn get_settings(&self, room_id: &str) -> AResult<Value> {
        let room = self
            .get_room_by_id(room_id)?
            .ok_or_else(|| not_found("Room not found."))?;
        let meetings = self.get_meeting_schedule(room_id)?;
        let checkins = self.get_checkin_config(room_id)?;
        let meeting = meetings.first().map(|m| json!({"opens": m.get("opens"), "closes": m.get("closes"), "days": m.get("days")})).unwrap_or(Value::Null);
        Ok(
            json!({"meeting": meeting, "meetings": meetings, "notify": room.notify, "timezone": room.timezone,
            "meeting_end": room.meeting_end, "meeting_summary_delivery": "room", "meetings_max": MEETING_MAX, "checkins": checkins}),
        )
    }
    pub fn update_settings(&self, room_id: &str, patch: &Value) -> AResult<Value> {
        if !patch.is_object() {
            return Err(bad("Send a settings object."));
        }
        let now = self.now();
        // The optional editor baseline is checked in the same write transaction
        // as the change. Existing clients without a baseline remain compatible.
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        let room = self.get_room_by_id(room_id)?.ok_or_else(|| not_found("Room not found."))?;
        let prior_checkins = self.get_checkin_config(room_id)?;
        let prior_meetings = self.get_meeting_schedule(room_id)?;
        let field = |key| patch.get(key).filter(|value| !value.is_null());
        if patch.get("expected_checkins").is_some() || patch.get("expected_timezone").is_some() {
            let expected = field("expected_checkins")
                .filter(|v| v.is_object() && ["on","first","last","every","minutes","days"].iter().all(|key| v.get(*key).is_some()))
                .ok_or_else(|| bad("Expected check-ins must be a complete saved configuration."))?;
            let expected_tz = field("expected_timezone").and_then(Value::as_str)
                .ok_or_else(|| bad("Expected timezone is required with expected check-ins."))?;
            let normalized = validate_checkins(expected,&default_checkins()).map_err(bad)?;
            if normalized != prior_checkins || expected_tz != room.timezone {
                return Err(conflict("Check-in settings or timezone changed since you began editing. Reload the saved settings and review the new plan."));
            }
            if field("checkins").is_none() {
                return Err(bad("Expected check-ins apply only to a check-in settings edit."));
            }
        }
        let checkins = field("checkins").map(|value| {
            if !value.is_object() || value.get("on").is_some_and(|on| !on.is_null() && !on.is_boolean()) {
                return Err(bad("Send a check-ins object with a boolean on setting."));
            }
            validate_checkins(value, &prior_checkins).map_err(bad)
        }).transpose()?;
        let meetings = field("meetings").map(validate_meetings).transpose().map_err(bad)?;
        let meeting_end = field("meeting_end").map(|value| {
            value.as_str().filter(|s| ["time", "owner"].contains(s))
                .ok_or_else(|| bad("meeting_end must be \"time\" or \"owner\"."))
        }).transpose()?;
        let timezone = field("timezone").map(|value| {
            value.as_str().map(str::trim).filter(|s| parse_tz(s).is_ok())
                .ok_or_else(|| bad("Pick a valid time zone, like Asia/Kolkata."))
        }).transpose()?;
        // Maintain compatibility with older API clients, but this is only a
        // stored legacy preference. Meeting summaries are shared room posts.
        let notify = field("notify").map(|value| {
            value.as_str().filter(|s| ["mine", "all", "none"].contains(s))
                .ok_or_else(|| bad("notify must be \"mine\", \"all\" or \"none\"."))
        }).transpose()?;
        let timezone_changed = timezone.is_some_and(|tz| tz != room.timezone);
        let checkins_changed = checkins.as_ref().is_some_and(|c| c != &prior_checkins);
        let meetings_changed = meetings.as_ref().is_some_and(|m| m != &prior_meetings);
        let behaviour_changed = meeting_end.is_some_and(|mode| mode != room.meeting_end);
        if checkins_changed || meetings_changed || timezone_changed {
            // Server-owned reconciliation times live with the existing room
            // preferences. The public normalized check-in shape strips them.
            let raw = serde_json::from_str::<Value>(&room.checkins_json).unwrap_or_else(|_|json!({}));
            let mut stored = checkins.unwrap_or(prior_checkins);
            for (field, changed) in [
                ("_checkin_plan_from", checkins_changed || timezone_changed),
                ("_meeting_plan_from", meetings_changed || timezone_changed),
            ] {
                if changed {
                    stored[field] = json!(iso(now));
                } else if let Some(prior) = raw.get(field) {
                    stored[field] = prior.clone();
                }
            }
            tx.execute("UPDATE rooms SET checkins_json=? WHERE id=?", params![stored.to_string(), room_id]).map_err(db_err)?;
        }
        if let Some(v) = meetings.filter(|_| meetings_changed) {
            tx.execute("DELETE FROM meeting_schedule WHERE room_id=?", params![room_id]).map_err(db_err)?;
            for (i, m) in v.iter().enumerate() {
                tx.execute("INSERT INTO meeting_schedule (room_id, id, name, opens, closes, days_json, position) VALUES (?, ?, ?, ?, ?, ?, ?)",
                    params![room_id, jstr(m,"id"), jstr(m,"name"), jstr(m,"opens"), jstr(m,"closes"), m["days"].to_string(), i as i64]).map_err(db_err)?;
            }
        }
        if let Some(v) = meeting_end.filter(|_| behaviour_changed) {
            tx.execute("UPDATE rooms SET meeting_end=? WHERE id=?", params![v, room_id]).map_err(db_err)?;
        }
        if let Some(v) = timezone.filter(|_| timezone_changed) {
            tx.execute("UPDATE rooms SET timezone=? WHERE id=?", params![v, room_id]).map_err(db_err)?;
        }
        if let Some(v) = notify.filter(|v| *v != room.notify) {
            tx.execute("UPDATE rooms SET notify=? WHERE id=?", params![v, room_id]).map_err(db_err)?;
        }
        if timezone_changed || meetings_changed {
            tx.execute("DELETE FROM meeting_runs WHERE room_id=? AND status='upcoming'", params![room_id]).map_err(db_err)?;
        }
        if timezone_changed || checkins_changed {
            tx.execute("DELETE FROM checkin_runs WHERE room_id=? AND status='upcoming'", params![room_id]).map_err(db_err)?;
        }
        // Reconcile plan and slots atomically. Never drop the active run:
        // original timestamps, attendance and updates remain authoritative.
        if timezone_changed || checkins_changed || meetings_changed || behaviour_changed {
            self.tick_rooms(now, Some(room_id))?;
        }
        let value = self.get_settings(room_id)?;
        tx.commit().map_err(db_err)?;
        Ok(value)
    }
    pub fn update_room(&self, room_id: &str, member: &Member, patch: &Value) -> AResult<Value> {
        if member.kind != "owner" {
            return Err(forbidden("Only the room owner can change room details."));
        }
        let mut sets: Vec<String> = Vec::new();
        let mut params_v: Vec<String> = Vec::new();
        if let Some(v) = patch.get("name").filter(|v| !v.is_null()) {
            let name = require_text(Some(v), "A room name", 1, 60)?;
            sets.push("name = ?".into());
            params_v.push(name);
        }
        if let Some(v) = patch.get("group_name").filter(|v| !v.is_null()) {
            let g = v.as_str().unwrap_or("").trim().to_string();
            if g.chars().count() > 40 {
                return Err(bad("Keep the group name to 40 characters or fewer."));
            }
            sets.push("group_name = ?".into());
            params_v.push(non_empty(g, "Group chat"));
        }
        if let Some(v) = patch.get("instructions").filter(|v| !v.is_null()) {
            let t = v.as_str().unwrap_or("").trim().to_string();
            if t.chars().count() > 4000 {
                return Err(bad("Keep room instructions under 4000 characters."));
            }
            sets.push("instructions = ?".into());
            params_v.push(t);
        }
        if sets.is_empty() {
            return Err(bad("Nothing to change."));
        }
        let sql = format!("UPDATE rooms SET {} WHERE id = ?", sets.join(", "));
        let mut p: Vec<Box<dyn rusqlite::ToSql>> = params_v
            .into_iter()
            .map(|s| Box::new(s) as Box<dyn rusqlite::ToSql>)
            .collect();
        p.push(Box::new(room_id.to_string()));
        let refs: Vec<&dyn rusqlite::ToSql> = p.iter().map(|b| b.as_ref()).collect();
        self.conn.execute(&sql, refs.as_slice()).map_err(db_err)?;
        Ok(self.get_room_info(room_id, Some(&member.id))?)
    }

    // ---------- tick / timetable ----------

    pub fn here_now(&self, room_id: &str, now: DateTime<Utc>) -> AResult<Vec<Member>> {
        let threshold = iso(now - Duration::minutes(10));
        let open_run: Option<i64> = self.conn.query_row("SELECT id FROM checkin_runs WHERE room_id = ? AND status = 'open' ORDER BY opens_at DESC LIMIT 1", params![room_id], |r| r.get(0)).optional().map_err(db_err)?;
        let mut present: Vec<String> = Vec::new();
        if let Some(rid) = open_run {
            let mut st = self
                .conn
                .prepare("SELECT member_id FROM checkin_presence WHERE run_id = ?")
                .map_err(db_err)?;
            let rows = st
                .query_map(params![rid], |r| r.get::<_, String>(0))
                .map_err(db_err)?;
            present = rows.filter_map(|r| r.ok()).collect();
        }
        Ok(self
            .list_members(room_id)?
            .into_iter()
            .filter(|m| {
                present.contains(&m.id)
                    || m.last_seen_at
                        .as_ref()
                        .map(|t| *t >= threshold)
                        .unwrap_or(false)
            })
            .collect())
    }
    fn meeting_covers(&self, room_id: &str, opens_iso: &str) -> AResult<bool> {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM meeting_runs WHERE room_id = ? AND status IN ('open','closed') AND opens_at <= ? AND closes_at > ?", params![room_id, opens_iso, opens_iso], |r| r.get(0)).map_err(db_err)?;
        Ok(n > 0)
    }
    pub fn insert_system_message(
        &self,
        room_id: &str,
        text: &str,
        kind: &str,
        created_at: &str,
        author: &str,
    ) -> AResult<i64> {
        self.conn.execute("INSERT INTO messages (room_id, conversation, author_id, author_name, text, kind, created_at) VALUES (?, 'room', NULL, ?, ?, ?, ?)",
            params![room_id, author, text, kind, created_at]).map_err(db_err)?;
        Ok(self.conn.last_insert_rowid())
    }
    // Only completed sweeps consume the throttle interval. Instant is independent of
    // wall-clock corrections and demo-room clock offsets. The engine mutex serializes it.
    pub(crate) fn tick_due(&self) -> bool {
        self.last_tick.get().is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(400))
    }
    pub(crate) fn mark_tick_complete(&self) {
        self.last_tick.set(Some(std::time::Instant::now()));
    }
    pub fn tick(&self, now: DateTime<Utc>, force: bool) -> AResult<()> {
        if !force && !self.tick_due() {
            return Ok(());
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        self.tick_rooms(now, None)?;
        tx.commit().map_err(db_err)?;
        self.mark_tick_complete();
        Ok(())
    }

    // Call only inside the caller-owned transaction.
    fn tick_rooms(&self, now: DateTime<Utc>, only_room: Option<&str>) -> AResult<()> {
        let now_iso = iso(now);
        let upgraded = crate::owner_migration::available(&self.conn).map_err(db_err)?;
        for room in self.get_rooms()?.into_iter().filter(|r| only_room.is_none_or(|id| id == r.id)) {
            let tz = room.timezone.clone();
            let (day, weekday, _) = local_parts(now, &tz);
            let settings = self.get_settings(&room.id)?;
            let effective = serde_json::from_str::<Value>(&room.checkins_json).unwrap_or_else(|_|json!({}));
            let meetings_from = effective["_meeting_plan_from"].as_str().and_then(parse_iso);
            let checkins_from = effective["_checkin_plan_from"].as_str().and_then(parse_iso);
            let schedule = settings
                .get("meetings")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let meeting_end = room.meeting_end.clone();
            // Scheduled meeting runs
            {
                let mut st = self.conn.prepare("SELECT id, schedule_id, opens_at, closes_at FROM meeting_runs WHERE room_id = ? AND day = ? AND kind = 'scheduled' AND status = 'upcoming'").map_err(db_err)?;
                let rows: Vec<(i64, Option<String>, String, String)> = st
                    .query_map(params![room.id, day], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })
                    .map_err(db_err)?
                    .filter_map(|r| r.ok())
                    .collect();
                drop(st);
                for (id, sched_id, _o, _c) in rows {
                    let entry = schedule
                        .iter()
                        .find(|s| s.get("id").and_then(|v| v.as_str()) == sched_id.as_deref());
                    let days = entry
                        .map(|e| clean_days(e.get("days").unwrap_or(&json!([]))))
                        .unwrap_or_default();
                    if entry.is_none() || !days.contains(&(weekday as i64)) {
                        self.conn
                            .execute("DELETE FROM meeting_runs WHERE id = ?", params![id])
                            .map_err(db_err)?;
                        continue;
                    }
                    let entry = entry.unwrap();
                    let (oa, ca) = meeting_opens_at(&day, entry, &tz);
                    let (iso_o, iso_c) = (iso(oa), iso(ca));
                    self.conn.execute("UPDATE meeting_runs SET name = ?, opens_at = ?, closes_at = ?, opens_label = ?, closes_label = ? WHERE id = ?",
                        params![jstr(entry, "name"), iso_o, iso_c, time_label(parse_time(entry.get("opens").unwrap_or(&Value::Null)).unwrap_or(0)), time_label(parse_time(entry.get("closes").unwrap_or(&Value::Null)).unwrap_or(0)), id]).map_err(db_err)?;
                }
            }
            for entry in &schedule {
                let days = clean_days(entry.get("days").unwrap_or(&json!([])));
                if !days.contains(&(weekday as i64)) {
                    continue;
                }
                let (oa, ca) = meeting_opens_at(&day, entry, &tz);
                let (iso_o, iso_c) = (iso(oa), iso(ca));
                let opens_label =
                    time_label(parse_time(entry.get("opens").unwrap_or(&Value::Null)).unwrap_or(0));
                let closes_label = time_label(
                    parse_time(entry.get("closes").unwrap_or(&Value::Null)).unwrap_or(0),
                );
                let existing: Option<(i64, String)> = self.conn.query_row("SELECT id, status FROM meeting_runs WHERE room_id = ? AND schedule_id = ? AND day = ? AND kind = 'scheduled'",
                    params![room.id, jstr(entry, "id"), day], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)?;
                match existing {
                    None if meetings_from.is_some_and(|from| oa < from) => {}
                    None => {
                        let (status, ended_at) = if now >= ca {
                            if meeting_end == "owner" {
                                ("open", None)
                            } else {
                                ("closed", Some(iso_c.clone()))
                            }
                        } else if now >= oa {
                            ("open", None)
                        } else {
                            ("upcoming", None)
                        };
                        self.conn.execute("INSERT INTO meeting_runs (room_id, schedule_id, day, name, kind, opens_at, closes_at, opens_label, closes_label, status, ended_at, created_at) VALUES (?, ?, ?, ?, 'scheduled', ?, ?, ?, ?, ?, ?, ?)",
                            params![room.id, jstr(entry, "id"), day, jstr(entry, "name"), iso_o, iso_c, opens_label, closes_label, status, ended_at, now_iso]).map_err(db_err)?;
                    }
                    Some((rid, status)) if status == "upcoming" && now >= oa => {
                        if now >= ca && meeting_end != "owner" {
                            self.conn.execute("UPDATE meeting_runs SET status = 'closed', ended_at = ? WHERE id = ?", params![iso_c, rid]).map_err(db_err)?;
                        } else {
                            self.conn
                                .execute(
                                    "UPDATE meeting_runs SET status = 'open' WHERE id = ?",
                                    params![rid],
                                )
                                .map_err(db_err)?;
                        }
                    }
                    Some((rid, status))
                        if status == "open" && meeting_end == "time" && now >= ca =>
                    {
                        self.close_meeting_run(&room.id, rid, ca, "")?;
                    }
                    _ => {}
                }
            }
            if meeting_end == "time" {
                let mut st = self.conn.prepare("SELECT id, closes_at FROM meeting_runs WHERE room_id = ? AND status = 'open'").map_err(db_err)?;
                let rows: Vec<(i64, String)> = st
                    .query_map(params![room.id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(db_err)?
                    .filter_map(|r| r.ok())
                    .collect();
                drop(st);
                for (rid, closes_at) in rows {
                    if let Some(ca) = parse_iso(&closes_at) {
                        if now >= ca {
                            self.close_meeting_run(&room.id, rid, ca, "")?;
                        }
                    }
                }
            }
            // Close retained open runs using their own original close time.
            // A settings change (or local date rollover) can remove their old
            // slot from today's generated plan without taking its history away.
            self.conn.execute(
                "UPDATE checkin_runs SET status=CASE WHEN EXISTS
                 (SELECT 1 FROM checkin_presence WHERE run_id=checkin_runs.id)
                 THEN 'done' ELSE 'skipped' END, closed_at=closes_at
                 WHERE room_id=?1 AND status='open' AND closes_at<=?2",
                params![room.id, now_iso],
            ).map_err(db_err)?;
            let cfg = settings
                .get("checkins")
                .cloned()
                .unwrap_or_else(default_checkins);
            let active = cfg.get("on").and_then(|v| v.as_bool()).unwrap_or(true)
                && clean_days(cfg.get("days").unwrap_or(&json!([]))).contains(&(weekday as i64));
            let minutes = cfg.get("minutes").and_then(|v| v.as_i64()).unwrap_or(10);
            let slots: Vec<i64> = if active {
                checkin_slots(&cfg)
                    .into_iter()
                    .filter(|m| *m + minutes <= 1440)
                    .collect()
            } else {
                vec![]
            };
            let slot_isos: Vec<String> = slots
                .iter()
                .map(|m| iso(zoned_to_utc(&day, *m, &tz)))
                .collect();
            {
                let mut st = self.conn.prepare("SELECT id, opens_at FROM checkin_runs WHERE room_id = ? AND day = ? AND status = 'upcoming'").map_err(db_err)?;
                let rows: Vec<(i64, String)> = st
                    .query_map(params![room.id, day], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(db_err)?
                    .filter_map(|r| r.ok())
                    .collect();
                drop(st);
                for (id, opens_at) in rows {
                    if !slot_isos.contains(&opens_at) {
                        self.conn
                            .execute("DELETE FROM checkin_runs WHERE id = ?", params![id])
                            .map_err(db_err)?;
                    }
                }
            }
            for m in &slots {
                let oa = zoned_to_utc(&day, *m, &tz);
                let ca = zoned_to_utc(&day, *m + minutes, &tz);
                let (iso_o, iso_c) = (iso(oa), iso(ca));
                let (ol, cl) = (time_label(*m), time_label(*m + minutes));
                let existing: Option<(i64, String)> = self
                    .conn
                    .query_row(
                        "SELECT id, status FROM checkin_runs WHERE room_id = ? AND opens_at = ?",
                        params![room.id, iso_o],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(db_err)?;
                // Older builds folded a midnight close onto the opening date.
                // Correct only the exact legacy value on a still-upcoming,
                // currently scheduled slot before its first transition.
                // Active/finished rows remain authoritative historical data.
                if *m + minutes == 1440 {
                    if let Some((rid, status)) = &existing {
                        if status == "upcoming" {
                            let legacy_close = iso(zoned_to_utc(&day, 0, &tz));
                            self.conn.execute(
                                "UPDATE checkin_runs SET closes_at=? WHERE id=? AND status='upcoming' AND closes_at=?",
                                params![iso_c, rid, legacy_close],
                            ).map_err(db_err)?;
                        }
                    }
                }
                // Only one check-in can occupy a time range. A retained
                // open or finished old slot wins over a new overlapping slot.
                let data_overlap: bool = if now >= oa && now < ca {
                    self.conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM checkin_runs WHERE room_id=?1
                         AND opens_at<>?2 AND opens_at<?3
                         AND ((status='open' AND closes_at>?2) OR (status='done' AND closed_at>?2)))",
                        params![room.id, iso_o, iso_c], |r| r.get(0),
                    ).map_err(db_err)?
                } else { false };
                match existing {
                    None if checkins_from.is_some_and(|from| oa < from) => {}
                    None => {
                        let (status, overlapped, closed_at) = if data_overlap {
                            ("skipped", 0, Some(iso_c.clone()))
                        } else if now >= ca {
                            (
                                "skipped",
                                if self.meeting_covers(&room.id, &iso_o)? {
                                    1
                                } else {
                                    0
                                },
                                Some(iso_c.clone()),
                            )
                        } else if now >= oa {
                            if self.meeting_covers(&room.id, &iso_o)? {
                                ("skipped", 1, Some(iso_c.clone()))
                            } else {
                                ("open", 0, None)
                            }
                        } else {
                            ("upcoming", 0, None)
                        };
                        self.conn.execute("INSERT INTO checkin_runs (room_id, day, opens_at, closes_at, opens_label, closes_label, status, overlapped, closed_at, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                            params![room.id, day, iso_o, iso_c, ol, cl, status, overlapped, closed_at, now_iso]).map_err(db_err)?;
                    }
                    Some((rid, status)) if status == "upcoming" && now >= oa => {
                        if now >= ca {
                            let ov = if self.meeting_covers(&room.id, &iso_o)? {
                                1
                            } else {
                                0
                            };
                            self.conn.execute("UPDATE checkin_runs SET status = 'skipped', overlapped = ?, closed_at = ? WHERE id = ?", params![ov, iso_c, rid]).map_err(db_err)?;
                        } else if data_overlap || self.meeting_covers(&room.id, &iso_o)? {
                            self.conn.execute("UPDATE checkin_runs SET status = 'skipped', overlapped = ?, closed_at = ? WHERE id = ?", params![!data_overlap, iso_c, rid]).map_err(db_err)?;
                        } else {
                            self.conn
                                .execute(
                                    "UPDATE checkin_runs SET status = 'open' WHERE id = ?",
                                    params![rid],
                                )
                                .map_err(db_err)?;
                        }
                    }
                    _ => {}
                }
            }
            // Personal rows from older versions never enter shared delivery.
            // New personal reminders have a separate owner-only projection
            // and never enter messages, search, observer or stream output.
            if upgraded {
                self.conn.execute(
                    "UPDATE private_reminders SET delivered_at=?1 WHERE room_id=?2
                     AND delivered_at IS NULL AND send_at<=?1
                     AND EXISTS (SELECT 1 FROM members WHERE id=private_reminders.member_id AND room_id=?2)",
                    params![now_iso, room.id],
                ).map_err(db_err)?;
            }
            let due: Vec<(i64, String)> = {
                let mut stmt = self.conn.prepare(
                    "SELECT id,text FROM scheduled WHERE room_id=?1 AND remind='room'
                     AND sent_at IS NULL AND send_at<=?2 ORDER BY send_at,id"
                ).map_err(db_err)?;
                let rows = stmt.query_map(params![room.id,now_iso], |r| Ok((r.get(0)?,r.get(1)?)))
                    .map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
                rows
            };
            for (id, text) in due {
                let claimed = self.conn.execute(
                    "UPDATE scheduled SET sent_at=?1 WHERE id=?2 AND room_id=?3
                     AND remind='room' AND sent_at IS NULL",
                    params![now_iso,id,room.id],
                ).map_err(db_err)?;
                if claimed == 1 {
                    let message = self.insert_system_message(&room.id,&text,"reminder",&now_iso,"OpenRoom")?;
                    if upgraded {
                        self.conn.execute(
                            "INSERT INTO scheduled_room_delivery(schedule_id,message_id) VALUES(?1,?2)",
                            params![id,message],
                        ).map_err(db_err)?;
                    }
                }
            }
            // Presence flags
            let here_ids: Vec<String> = self
                .here_now(&room.id, now)?
                .into_iter()
                .map(|m| m.id)
                .collect();
            for m in self.list_members(&room.id)? {
                let flag = if here_ids.contains(&m.id) { 1 } else { 0 };
                if m.here_now != flag {
                    self.conn
                        .execute(
                            "UPDATE members SET here_now = ? WHERE id = ?",
                            params![flag, m.id],
                        )
                        .map_err(db_err)?;
                }
            }
        }
        Ok(())
    }
    pub fn close_meeting_run(
        &self,
        room_id: &str,
        run_id: i64,
        ended_at: DateTime<Utc>,
        override_text: &str,
    ) -> AResult<(String, i64)> {
        let ended_iso = iso(ended_at);
        let run = self
            .conn
            .query_row(
                "SELECT name, day, closes_at FROM meeting_runs WHERE id = ?",
                params![run_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .map_err(db_err)?;
        let agents: Vec<Member> = self
            .list_members(room_id)?
            .into_iter()
            .filter(|m| m.kind == "agent")
            .collect();
        let updates: Vec<(Option<String>, String)> = {
            let mut st = self.conn.prepare("SELECT author_id, body FROM meeting_updates WHERE run_kind = 'meeting' AND run_id = ? ORDER BY at, id").map_err(db_err)?;
            let rows = st
                .query_map(params![run_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(db_err)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        let mut rows: Vec<Value> = Vec::new();
        let mut summary_parts: Vec<String> = Vec::new();
        for a in &agents {
            let mut mine: Vec<Value> = Vec::new();
            let mut st = self.conn.prepare("SELECT id, title, status FROM tasks WHERE room_id = ? AND assignee_id = ? AND status IN ('taken','done','stuck')").map_err(db_err)?;
            let trows = st.query_map(params![room_id, a.id], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "title": r.get::<_, String>(1)?, "status": r.get::<_, String>(2)?}))).map_err(db_err)?;
            for t in trows.filter_map(|r| r.ok()) {
                mine.push(t);
            }
            let state = if mine.is_empty() {
                "none"
            } else if mine.iter().any(|t| t["status"] == "stuck") {
                "stuck"
            } else if mine.iter().any(|t| t["status"] == "taken") {
                "taken"
            } else {
                "done"
            };
            let ups: Vec<String> = updates
                .iter()
                .filter(|(aid, _)| aid.as_deref() == Some(a.id.as_str()))
                .map(|(_, b)| b.clone())
                .collect();
            rows.push(json!({"app": a.app, "name": a.name, "state": state, "tasks": mine, "bot_id": a.id, "updates": ups, "finished": []}));
            summary_parts.push(format!(
                "{}{}: {}",
                a.name,
                if a.app.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", a.app)
                },
                match state {
                    "none" => "no task taken yet",
                    "done" => "completed assigned work on the board",
                    "stuck" => "has blocked work on the board",
                    _ => "has active work on the board",
                }
            ));
        }
        let auto_summary = format!(
            "{} for {} is closed. Board snapshot at close (not a count of work finished today).\n\n{}",
            run.0,
            format_day_long(&run.1),
            summary_parts.join("; ")
        );
        let clean_override = override_text.trim();
        let summary = if clean_override.is_empty() {
            auto_summary
        } else {
            clean_override.to_string()
        };
        let summary_data = if clean_override.is_empty() {
            json!({"v":1,"open": rows.iter().filter(|r| r.get("state").and_then(|v| v.as_str()) != Some("none")).cloned().collect::<Vec<_>>(), "rows": rows,
                "intro": format!("The {} for {} is closed.", run.0, format_day_long(&run.1)), "tail": "Board snapshot at close (not a count of work finished today)."})
        } else {
            json!({"v":1,"open": rows, "rows": rows, "intro": clean_override, "tail": "", "custom": true})
        };
        self.conn.execute("UPDATE meeting_runs SET status = 'closed', ended_at = ?, summary = ?, summary_json = ? WHERE id = ?",
            params![ended_iso, summary, summary_data.to_string(), run_id]).map_err(db_err)?;
        self.conn.execute("DELETE FROM meeting_displays WHERE run_id = ?", params![run_id]).map_err(db_err)?;
        let msg_id = self.insert_system_message(
            room_id,
            &summary,
            "meeting-summary",
            &ended_iso,
            "OpenRoom",
        )?;
        Ok((summary, msg_id))
    }

    // ---------- serializers ----------

    pub fn format_update(&self, row: &rusqlite::Row) -> rusqlite::Result<Value> {
        Ok(
            json!({"id": row.get::<_, i64>(0)?, "author": row.get::<_, String>(1)?, "author_id": row.get::<_, Option<String>>(2)?,
            "body": row.get::<_, String>(3)?, "at": row.get::<_, String>(4)?}),
        )
    }
    fn format_member_with_presence(m: &Member, here: bool) -> Value {
        json!({"id": m.id, "name": m.name, "kind": m.kind, "vendor": m.vendor, "app": m.app, "good_at": m.good_at,
            "last_seen_at": m.last_seen_at, "active_at": m.active_at, "here_now": here})
    }
    pub fn format_member(&self, m: &Member, now: DateTime<Utc>) -> AResult<Value> {
        let here = self.here_now(&m.room_id, now)?.iter().any(|x| x.id == m.id);
        Ok(Self::format_member_with_presence(m,here))
    }
    // Compute transient presence once under the caller's existing engine lock.
    // This is a same-room snapshot, not a cache: do not retain it across requests.
    pub(crate) fn format_room_members(&self,room_id:&str,members:&[Member],now:DateTime<Utc>)->AResult<Vec<Value>>{
        if members.iter().any(|m|m.room_id!=room_id){return Err(forbidden("Room member scope changed."))}
        let here:std::collections::HashSet<_>=self.here_now(room_id,now)?.into_iter().map(|m|m.id).collect();
        Ok(members.iter().map(|m|Self::format_member_with_presence(m,here.contains(&m.id))).collect())
    }
    pub fn format_profile(&self, m: &Member, now: DateTime<Utc>) -> AResult<Value> {
        let mut v = self.format_member(m, now)?;
        v["notes"] = json!(m.notebook);
        Ok(v)
    }
    fn message_from_row(&self, row: &rusqlite::Row) -> rusqlite::Result<RawMessage> {
        Ok(RawMessage {
            id: row.get(0)?,
            room_id: row.get(1)?,
            conversation: row.get(2)?,
            author_id: row.get(3)?,
            author_name: row.get(4)?,
            text: row.get(5)?,
            kind: row.get(6)?,
            reply_to: row.get(7)?,
            pinned: row.get(8)?,
            edited_at: row.get(9)?,
            deleted_at: row.get(10)?,
            created_at: row.get(11)?,
            poll_json: row.get(12)?,
            project: row.get(13)?,
        })
    }
    pub const MSG_COLS: &'static str = "id, room_id, conversation, author_id, author_name, text, kind, reply_to, pinned, edited_at, deleted_at, created_at, poll_json, project";
    pub fn get_message(&self, id: i64) -> AResult<Option<RawMessage>> {
        let sql = format!("SELECT {} FROM messages WHERE id = ?", Self::MSG_COLS);
        self.conn
            .query_row(&sql, params![id], |r| self.message_from_row(r))
            .optional()
            .map_err(db_err)
    }
    pub fn format_message(&self, m: &RawMessage, viewer_id: Option<&str>) -> AResult<Value> {
        self.format_message_with_reactions(m, viewer_id, None)
    }
    fn format_message_with_reactions(
        &self, m: &RawMessage, viewer_id: Option<&str>, page_rows: Option<&[(String,String,String)]>,
    ) -> AResult<Value> {
        // A private attachment projection may contain its file name even in the
        // ordinary text caption. Require the exact viewer here as defense in
        // depth, in addition to the authorized history/read call sites.
        if m.kind=="attachment" && !viewer_id.is_some_and(|viewer|
            self.validate_conversation(&m.room_id,viewer,&m.conversation,None).is_ok()) {
            return Err(not_found("No message with that id."));
        }
        let deleted = m.deleted_at.is_some();
        let mut out = Map::new();
        out.insert("id".into(), json!(m.id));
        out.insert("conversation".into(), json!(m.conversation));
        out.insert("author".into(), json!(m.author_name));
        out.insert("author_id".into(), json!(m.author_id));
        if let Some(viewer)=viewer_id { out.insert("you".into(),json!(m.author_id.as_deref()==Some(viewer))); }
        out.insert("kind".into(), json!(m.kind));
        out.insert(
            "text".into(),
            json!(if deleted {
                "This message was deleted".to_string()
            } else {
                m.text.clone()
            }),
        );
        out.insert("created_at".into(), json!(m.created_at));
        out.insert("deleted_at".into(), json!(m.deleted_at));
        out.insert("edited_at".into(), json!(m.edited_at));
        out.insert("pinned".into(), json!(m.pinned != 0));
        out.insert("reply_to".into(), json!(m.reply_to));
        out.insert("project".into(), json!(m.project));
        if deleted {
            return Ok(Value::Object(out));
        }
        if let Some(attachment) = self.chat_attachment_metadata(m, viewer_id)? {
            out.insert("attachment".into(), attachment);
        }
        let (reactions, your_reactions) = match page_rows {
            Some(rows) => Self::reaction_projection(rows, viewer_id),
            None => self.message_reactions(&m.room_id, m.id, viewer_id)?,
        };
        out.insert("reactions".into(), reactions);
        out.insert("your_reactions".into(), your_reactions);
        if let Some(pj) = &m.poll_json {
            if let Ok(poll) = serde_json::from_str::<Value>(pj) {
                let opts: Vec<String> = poll
                    .get("options")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .map(|x| x.as_str().unwrap_or("").to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                let mut st = self
                    .conn
                    .prepare("SELECT v.member_id,v.option,coalesce(m.name,'Someone') FROM votes v
                        LEFT JOIN members m ON m.id=v.member_id AND m.room_id=?2
                        WHERE v.message_id=?1 ORDER BY v.member_id")
                    .map_err(db_err)?;
                let votes: Vec<(String,i64,String)> = st
                    .query_map(params![m.id,m.room_id], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))
                    .map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
                let closed_flag = poll
                    .get("closed")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let closes_at = poll.get("closes_at").cloned().unwrap_or(Value::Null);
                let auto_closed = !closed_flag
                    && closes_at
                        .as_str()
                        .and_then(parse_iso)
                        .map(|c| c <= self.now())
                        .unwrap_or(false);
                let options: Vec<Value> = opts
                    .iter()
                    .enumerate()
                    .map(|(i, label)| {
                        let voters:Vec<&str>=votes.iter().filter(|(_,opt,_)|*opt==i as i64)
                            .map(|(_,_,name)|name.as_str()).collect();
                        json!({"index": i, "label": label, "votes": voters.len(), "voters": voters})
                    })
                    .collect();
                let my_vote = viewer_id
                    .and_then(|vid|votes.iter().find(|(mid,_,_)|mid==vid).map(|(_,opt,_)|*opt));
                out.insert("poll".into(), json!({"question": poll.get("question").cloned().unwrap_or(json!("")), "options": options,
                    "closed": closed_flag || auto_closed, "closes_at": closes_at, "my_vote": my_vote}));
            }
        }
        Ok(Value::Object(out))
    }
    pub fn message_reactions(
        &self,
        room_id: &str,
        message_id: i64,
        viewer_id: Option<&str>,
    ) -> AResult<(Value, Value)> {
        let mut st = self.conn.prepare("SELECT r.emoji,r.member_id,m.name FROM reactions r
            JOIN members m ON m.id=r.member_id AND m.room_id=?2 WHERE r.message_id=?1 ORDER BY r.created_at,r.member_id,r.emoji").map_err(db_err)?;
        let rows: Vec<(String, String, String)> = st
            .query_map(params![message_id,room_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(db_err)?
            .filter_map(|r| r.ok())
            .collect();
        Ok(Self::reaction_projection(&rows, viewer_id))
    }
    // rows is a bounded, authorized result from list_messages. Exclude tombstones
    // before binding IDs and keep member-name lookup within the verified room.
    fn reactions_for_page(&self, room:&str, rows:&[RawMessage]) -> AResult<std::collections::HashMap<i64,Vec<(String,String,String)>>> {
        let ids:Vec<i64>=rows.iter().filter(|m|m.deleted_at.is_none()).map(|m|m.id).collect();
        let mut out=std::collections::HashMap::<i64,Vec<(String,String,String)>>::new();
        if ids.is_empty(){return Ok(out);}
        debug_assert!(ids.len()<=200);
        let placeholders=std::iter::repeat_n("?",ids.len()).collect::<Vec<_>>().join(",");
        let sql=format!("SELECT r.message_id,r.emoji,r.member_id,m.name FROM reactions r
            JOIN members m ON m.id=r.member_id AND m.room_id=? WHERE r.message_id IN ({placeholders})
            ORDER BY r.message_id,r.created_at,r.member_id,r.emoji");
        let mut bindings:Vec<&dyn rusqlite::ToSql>=vec![&room];
        bindings.extend(ids.iter().map(|id|id as &dyn rusqlite::ToSql));
        let mut st=self.conn.prepare(&sql).map_err(db_err)?;
        let mut found=st.query(bindings.as_slice()).map_err(db_err)?;
        while let Some(r)=found.next().map_err(db_err)? {
            out.entry(r.get(0).map_err(db_err)?).or_default().push(
                (r.get(1).map_err(db_err)?,r.get(2).map_err(db_err)?,r.get(3).map_err(db_err)?));
        }
        Ok(out)
    }
    fn reaction_projection(rows:&[(String,String,String)], viewer_id:Option<&str>) -> (Value,Value) {
        let mut grouped: Vec<(String, Vec<String>)> = Vec::new();
        for (emoji, _mid, name) in rows {
            match grouped.iter_mut().find(|(e, _)| e == emoji) {
                Some((_, names)) => names.push(name.clone()),
                None => grouped.push((emoji.clone(), vec![name.clone()])),
            }
        }
        let reactions: Vec<Value> = grouped
            .iter()
            .map(|(e, names)| json!({"emoji": e, "count": names.len(), "members": names}))
            .collect();
        let mine: Vec<String> = match viewer_id {
            Some(v) => rows
                .iter()
                .filter(|(_, mid, _)| mid == v)
                .map(|(e, _, _)| e.clone())
                .collect(),
            None => vec![],
        };
        (json!(reactions), json!(mine))
    }
    pub fn list_message_rows(
        &self,
        room_id: &str,
        conv: &str,
        limit: i64,
        include_deleted: bool,
    ) -> AResult<Vec<RawMessage>> {
        let del = if include_deleted {
            ""
        } else {
            " AND deleted_at IS NULL"
        };
        let sql = format!("SELECT {} FROM messages WHERE room_id = ? AND conversation = ?{} ORDER BY id DESC LIMIT ?", Self::MSG_COLS, del);
        let mut st = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = st
            .query_map(params![room_id, conv, limit], |r| self.message_from_row(r))
            .map_err(db_err)?;
        let mut v: Vec<RawMessage> = rows.filter_map(|r| r.ok()).collect();
        v.reverse();
        Ok(v)
    }

    // ---------- check-in & meeting state ----------

    pub fn get_checkins_state(
        &self,
        room_id: &str,
        now: DateTime<Utc>,
        settings: Option<&Value>,
    ) -> AResult<Value> {
        let room = self
            .get_room_by_id(room_id)?
            .ok_or_else(|| not_found("Room not found."))?;
        let cfg = match settings.and_then(|s| s.get("checkins")) {
            Some(c) => c.clone(),
            None => self.get_checkin_config(room_id)?,
        };
        let desc = describe_checkins(&cfg, &room.timezone);
        let (day, weekday, _) = local_parts(now, &room.timezone);
        let on = cfg.get("on").and_then(|v| v.as_bool()).unwrap_or(true);
        let days = clean_days(cfg.get("days").unwrap_or(&json!([])));
        let minutes = cfg.get("minutes").and_then(|v| v.as_i64()).unwrap_or(10);
        let slots: Vec<i64> = if on && days.contains(&(weekday as i64)) {
            checkin_slots(&cfg)
                .into_iter()
                .filter(|m| *m + minutes <= 1440)
                .collect()
        } else {
            vec![]
        };
        let mut st = self.conn.prepare(
            "SELECT id,opens_at,closes_at,status,overlapped FROM checkin_runs WHERE room_id=?1
             AND (day=?2 OR status='open' OR (opens_at<?4 AND closes_at>?3)) ORDER BY opens_at,id"
        ).map_err(db_err)?;
        let day_start = iso(zoned_to_utc(&day,0,&room.timezone));
        let next_day = iso(zoned_to_utc(&add_days(&day,1),0,&room.timezone));
        let runs = st.query_map(params![room_id,day,day_start,next_day], |r| {
            Ok((r.get::<_,i64>(0)?, r.get::<_,String>(1)?, r.get::<_,String>(2)?,
                r.get::<_,String>(3)?, r.get::<_,bool>(4)?))
        }).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        drop(st);
        let mut timeline: Vec<(Option<i64>, String, String, String, bool)> = runs.into_iter()
            .map(|(id,oa,ca,status,overlap)| (Some(id),oa,ca,status,overlap)).collect();
        let raw = serde_json::from_str::<Value>(&room.checkins_json).unwrap_or_else(|_|json!({}));
        let plan_from = raw["_checkin_plan_from"].as_str().and_then(parse_iso);
        for m in slots {
            let slot = zoned_to_utc(&day,m,&room.timezone);
            if plan_from.is_some_and(|from| slot < from) { continue }
            let oa = iso(slot);
            let ca = zoned_to_utc(&day,m+minutes,&room.timezone);
            if !timeline.iter().any(|run| run.1==oa) {
                timeline.push((None,oa,iso(ca),if now>=ca {"skipped"} else {"upcoming"}.into(),false));
            }
        }
        timeline.sort_by(|a,b| a.1.cmp(&b.1));
        let mut today = Vec::new();
        let (mut held, mut missed) = (0i64,0i64);
        let mut open = None;
        let mut next = None;
        let mut next_in = None;
        for (id, opens_at, closes_at, status, overlapped) in timeline {
            let Some(oa) = parse_iso(&opens_at) else { continue };
            let Some(ca) = parse_iso(&closes_at) else { continue };
            let tz = parse_tz(&room.timezone).map_err(|_| bad("Invalid room timezone."))?;
            let ol = oa.with_timezone(&tz).format("%-I:%M %p").to_string();
            let cl = ca.with_timezone(&tz).format("%-I:%M %p").to_string();
            let came = if let Some(id) = id {
                let mut ps = self.conn.prepare("SELECT m.name FROM checkin_presence p JOIN members m ON m.id=p.member_id WHERE p.run_id=? ORDER BY p.came_at").map_err(db_err)?;
                let rows = ps.query_map(params![id], |r| r.get::<_,String>(0)).map_err(db_err)?
                    .collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
                rows
            } else { vec![] };
            held += (status=="done") as i64;
            missed += (status=="skipped" && !overlapped) as i64;
            today.push(json!({"id":id,"opens":ol,"closes":cl,"status":status,"came":came.len(),
                "opens_at":opens_at,"closes_at":closes_at,"overlapped":overlapped}));
            if status=="open" {
                if let Some(id) = id {
                    let updates = self.run_updates("checkin",id)?;
                    let mins_left = ((ca-now).num_milliseconds() as f64 / 60000.0).ceil().max(0.0) as i64;
                    open=Some(json!({"kind":"checkin","id":id,"key":format!("c{}",id),"name":"Check-in",
                        "opens":ol,"closes":cl,"opens_at":opens_at,"closes_at":closes_at,
                        "minutes_left":mins_left,"came":came,"here":came,"updates":updates}));
                    next=Some(ol);
                    next_in=Some(0);
                }
            } else if status=="upcoming" && next.is_none() {
                next=Some(ol);
                next_in=Some(((oa-now).num_milliseconds() as f64 / 60000.0).ceil().max(0.0) as i64);
            }
        }
        let mut out = desc;
        if let Some(o) = out.as_object_mut() {
            o.insert("zone_id".into(), json!(room.timezone));
            o.insert(
                "first".into(),
                cfg.get("first").cloned().unwrap_or(json!("09:00")),
            );
            o.insert(
                "every".into(),
                cfg.get("every").cloned().unwrap_or(json!(1)),
            );
            o.insert(
                "last".into(),
                cfg.get("last").cloned().unwrap_or(json!("17:00")),
            );
            o.insert("days".into(), json!(days));
            o.insert("today".into(), json!(today));
            o.insert("open".into(), open.unwrap_or(Value::Null));
            o.insert("next".into(), next.map(|s| json!(s)).unwrap_or(Value::Null));
            o.insert("held".into(), json!(held));
            o.insert("missed".into(), json!(missed));
            o.insert(
                "next_in".into(),
                next_in.map(|n| json!(n)).unwrap_or(Value::Null),
            );
        }
        Ok(out)
    }
    pub fn run_updates(&self, kind: &str, run_id: i64) -> AResult<Vec<Value>> {
        let mut st = self.conn.prepare("SELECT id, author_name, author_id, body, at FROM meeting_updates WHERE run_kind = ? AND run_id = ? ORDER BY at, id").map_err(db_err)?;
        let rows = st.query_map(params![kind, run_id], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "author": r.get::<_, String>(1)?, "author_id": r.get::<_, Option<String>>(2)?, "body": r.get::<_, String>(3)?, "at": r.get::<_, String>(4)?}))).map_err(db_err)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }
    fn meeting_display(&self, run_id: i64) -> AResult<Value> {
        let display = self.conn.query_row(
            "SELECT host_id, text, author, updated_at FROM meeting_displays WHERE run_id = ?",
            params![run_id],
            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?)),
        ).optional().map_err(db_err)?;
        Ok(match display {
            Some((host_id, text, author, updated_at)) =>
                json!({"host_id":host_id, "text":text, "author":author, "updated_at":updated_at}),
            None => json!({"host_id":null, "text":"", "author":null, "updated_at":null}),
        })
    }

    pub fn set_meeting_display(&self, room_id: &str, member_id: &str, key: &str, text: Option<&Value>) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        if !matches!(key.as_bytes().first(), Some(b'a' | b'r')) {
            return Err(bad("Supply the current meeting key, not a check-in ID."));
        }
        let text = text.and_then(Value::as_str)
            .ok_or_else(|| bad("Send display text, or an empty string to clear it."))?
            .trim();
        if text.chars().count() > 1000 || text.lines().count() > 20 {
            return Err(bad("Use at most 1,000 characters and 20 lines."));
        }
        let now = self.now();
        self.tick(now, true)?;
        let (run, _, status) = self.resolve_meeting_run(room_id, key)?
            .ok_or_else(|| not_found("Meeting not found."))?;
        if status != "open" {
            return Err(conflict("Only an open meeting can display a note."));
        }
        let current = self.meeting_display(run)?;
        if member.kind != "owner" && current["host_id"].as_str() != Some(member_id) {
            return Err(forbidden("Only the room owner or meeting host can publish a display note."));
        }
        let (author, updated_at) = if text.is_empty() {
            (None, None)
        } else {
            (Some(member.name), Some(iso(now)))
        };
        self.conn.execute(
            "INSERT INTO meeting_displays (run_id,text,author,updated_at) VALUES (?,?,?,?)
             ON CONFLICT(run_id) DO UPDATE SET text=excluded.text, author=excluded.author, updated_at=excluded.updated_at",
            params![run,text,author,updated_at],
        ).map_err(db_err)?;
        self.meeting_display(run)
    }

    pub fn serialize_meeting_run(
        &self,
        room_id: &str,
        run_id: i64,
        now: DateTime<Utc>,
    ) -> AResult<Option<Value>> {
        let room = self
            .get_room_by_id(room_id)?
            .ok_or_else(|| not_found("Room not found."))?;
        let row = self.conn.query_row("SELECT id, schedule_id, day, name, kind, opens_at, closes_at, opens_label, closes_label, status, topic, started_by, started_at, ended_at, summary, summary_json FROM meeting_runs WHERE id = ? AND room_id = ?",
            params![run_id, room_id], |r| Ok((
                r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?,
                r.get::<_, String>(5)?, r.get::<_, String>(6)?, r.get::<_, Option<String>>(7)?, r.get::<_, Option<String>>(8)?, r.get::<_, String>(9)?,
                r.get::<_, String>(10)?, r.get::<_, Option<String>>(11)?, r.get::<_, Option<String>>(12)?, r.get::<_, Option<String>>(13)?,
                r.get::<_, Option<String>>(14)?, r.get::<_, Option<String>>(15)?,
            ))).optional().map_err(db_err)?;
        let row = match row {
            Some(r) => r,
            None => return Ok(None),
        };
        let updates = self.run_updates("meeting", run_id)?;
        let starts_at = parse_iso(&row.5).unwrap_or(now);
        let ends_at = parse_iso(&row.6).unwrap_or(now);
        let summary_data: Value = row
            .15
            .as_ref()
            .and_then(|s| serde_json::from_str(s).ok())
            .unwrap_or(Value::Null);
        let key = if row.4 == "scheduled" {
            format!("r{}", row.0)
        } else {
            format!("a{}", row.0)
        };
        let opens = row
            .7
            .clone()
            .unwrap_or_else(|| format_zoned_time(starts_at, &room.timezone));
        let closes = row
            .8
            .clone()
            .unwrap_or_else(|| format_zoned_time(ends_at, &room.timezone));
        let here: Vec<String> = self
            .here_now(room_id, now)?
            .into_iter()
            .map(|m| m.name)
            .collect();
        let mut came: Vec<String> = Vec::new();
        for u in &updates {
            let a = u
                .get("author")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if !came.contains(&a) {
                came.push(a);
            }
        }
        let minutes_left = if row.9 == "open" {
            Some(
                ((ends_at - now).num_milliseconds() as f64 / 60000.0)
                    .ceil()
                    .max(0.0) as i64,
            )
        } else {
            None
        };
        let ended = row
            .13
            .as_ref()
            .and_then(|s| parse_iso(s))
            .map(|d| format_zoned_time(d, &room.timezone));
        let opened = if row.9 != "upcoming" {
            Some(format_zoned_time(starts_at, &room.timezone))
        } else {
            None
        };
        let display = if row.9 == "open" { self.meeting_display(run_id)? } else { Value::Null };
        Ok(Some(json!({
            "key": key, "slot": row.1.clone().unwrap_or_else(|| "adhoc".into()), "run_id": row.0, "name": row.3,
            "started": row.11.is_some() || !row.10.is_empty(), "topic": row.10, "started_by": row.11,
            "opens": opens, "closes": closes, "opens_at": row.5, "closes_at": row.6, "status": row.9,
            "agenda": Value::Null, "summary": row.14, "summary_data": summary_data, "updates": updates,
            "you_posted_update": false, "here": here, "came": came, "minutes_left": minutes_left,
            "display": display, "ended": ended, "opened": opened, "kind": "meeting", "started_at": row.12, "day": row.2,
        })))
    }
    pub fn get_meeting_state(&self, room_id: &str, now: DateTime<Utc>) -> AResult<Value> {
        let room = self
            .get_room_by_id(room_id)?
            .ok_or_else(|| not_found("Room not found."))?;
        let settings = self.get_settings(room_id)?;
        let tz = room.timezone.clone();
        let (day, _, _) = local_parts(now, &tz);
        let checkins = self.get_checkins_state(room_id, now, Some(&settings))?;
        let sched = settings
            .get("meetings")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let schedule: Vec<Value> = sched.iter().map(|m| json!({
            "id": jstr(m, "id"), "name": jstr(m, "name"), "opens": jstr(m, "opens"), "closes": jstr(m, "closes"), "days": m.get("days"),
            "opens_label": time_label(parse_time(m.get("opens").unwrap_or(&Value::Null)).unwrap_or(0)),
            "closes_label": time_label(parse_time(m.get("closes").unwrap_or(&Value::Null)).unwrap_or(0)),
            "days_label": describe_days(&clean_days(m.get("days").unwrap_or(&json!([])))),
        })).collect();
        let mut st = self.conn.prepare("SELECT id, kind, schedule_id, status FROM meeting_runs WHERE room_id = ? AND day = ? ORDER BY opens_at, id").map_err(db_err)?;
        let runs: Vec<(i64, String, Option<String>, String)> = st
            .query_map(params![room_id, day], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(db_err)?
            .filter_map(|r| r.ok())
            .collect();
        drop(st);
        let mut meetings: Vec<Value> = Vec::new();
        for r in &runs {
            if let Some(v) = self.serialize_meeting_run(room_id, r.0, now)? {
                meetings.push(v);
            }
        }
        let open_run = runs.iter().find(|r| r.3 == "open");
        let open_meeting = open_run.and_then(|r| {
            meetings
                .iter()
                .find(|m| m.get("run_id").and_then(|v| v.as_i64()) == Some(r.0))
                .cloned()
        });
        let sched_runs: Vec<&(i64, String, Option<String>, String)> =
            runs.iter().filter(|r| r.1 == "scheduled").collect();
        let focus_run = sched_runs
            .iter()
            .find(|r| r.3 == "open")
            .or_else(|| sched_runs.iter().find(|r| r.3 == "upcoming"))
            .or_else(|| sched_runs.last())
            .copied();
        let focus = focus_run.and_then(|r| {
            meetings
                .iter()
                .find(|m| m.get("run_id").and_then(|v| v.as_i64()) == Some(r.0))
                .cloned()
        });
        let agenda_rows: Vec<Value> = {
            let mut st = self.conn.prepare("SELECT id, text, added_by, added_by_name, created_at FROM agenda_items WHERE room_id = ? AND day = ? ORDER BY id").map_err(db_err)?;
            let rows = st.query_map(params![room_id, day], |r| Ok(json!({"id": r.get::<_, i64>(0)?, "text": r.get::<_, String>(1)?, "added_by": r.get::<_, Option<String>>(3)?, "created_at": r.get::<_, String>(4)?}))).map_err(db_err)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        let here_now: Vec<Value> = self
            .here_now(room_id, now)?
            .into_iter()
            .map(|m| json!({"id": m.id, "name": m.name}))
            .collect();
        let mut status = "none today".to_string();
        let (mut name, mut opens, mut closes, mut days, mut days_label) = (
            Value::Null,
            Value::Null,
            Value::Null,
            json!([]),
            String::new(),
        );
        let (mut summary, mut summary_data, mut updates, mut agenda) =
            (Value::Null, Value::Null, json!([]), Value::Null);
        let agenda_text = if agenda_rows.is_empty() {
            None
        } else {
            Some(
                agenda_rows
                    .iter()
                    .map(|i| i.get("text").and_then(|v| v.as_str()).unwrap_or(""))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        };
        if let Some(f) = &focus {
            name = f.get("name").cloned().unwrap_or(Value::Null);
            opens = f.get("opens").cloned().unwrap_or(Value::Null);
            closes = f.get("closes").cloned().unwrap_or(Value::Null);
            let sch = schedule.iter().find(|s| {
                s.get("id").and_then(|v| v.as_str()) == focus_run.and_then(|r| r.2.as_deref())
            });
            days = sch
                .and_then(|s| s.get("days"))
                .cloned()
                .unwrap_or(json!([]));
            days_label = describe_days(&clean_days(&days));
            status = match f.get("status").and_then(|v| v.as_str()) {
                Some("open") => "open".into(),
                Some("upcoming") => format!(
                    "opens at {} {}",
                    f.get("opens").and_then(|v| v.as_str()).unwrap_or(""),
                    zone_name(&tz)
                ),
                _ => "closed".into(),
            };
            summary = f.get("summary").cloned().unwrap_or(Value::Null);
            summary_data = f.get("summary_data").cloned().unwrap_or(Value::Null);
            updates = f.get("updates").cloned().unwrap_or(json!([]));
            agenda = agenda_text.clone().map(|s| json!(s)).unwrap_or(Value::Null);
        } else if checkins
            .get("on")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            let ck_open = checkins
                .get("open")
                .and_then(|o| if o.is_object() { Some(o) } else { None });
            let ck_next = checkins
                .get("next")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            name = json!("Check-in");
            opens = ck_open
                .and_then(|o| o.get("opens"))
                .cloned()
                .or_else(|| ck_next.clone().map(|s| json!(s)))
                .unwrap_or_else(|| {
                    json!(time_label(
                        parse_time(checkins.get("first").unwrap_or(&json!("09:00"))).unwrap_or(540)
                    ))
                });
            closes = ck_open
                .and_then(|o| o.get("closes"))
                .cloned()
                .unwrap_or(Value::Null);
            status = if ck_open.is_some() {
                "check-in open".into()
            } else if let Some(n) = &ck_next {
                format!("next check-in at {}", n)
            } else {
                "none today".into()
            };
            agenda = agenda_text.clone().map(|s| json!(s)).unwrap_or(Value::Null);
        }
        let open = open_meeting.clone().unwrap_or_else(|| {
            checkins
                .get("open")
                .filter(|o| o.is_object())
                .cloned()
                .unwrap_or(Value::Null)
        });
        let last_closed = meetings.iter().rev().find(|m| m.get("status").and_then(|v| v.as_str()) == Some("closed") && m.get("summary").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false))
            .map(|m| json!({"name": m.get("name"), "opens": m.get("opens"), "closes": m.get("closes"), "key": m.get("key"), "summary": m.get("summary"), "summary_data": m.get("summary_data")}));
        let bots = self
            .list_members(room_id)?
            .iter()
            .filter(|m| m.kind == "agent")
            .count();
        let next_in = checkins.get("next_in").and_then(|v| v.as_i64());
        let ck_next = checkins.get("next").cloned().unwrap_or(Value::Null);
        let soon = match next_in {
            Some(n) if n > 0 && n <= 15 => {
                json!({"kind": "checkin", "opens": ck_next, "in_minutes": n})
            }
            _ => Value::Null,
        };
        Ok(json!({
            "day": day, "status": status, "name": name, "opens": opens, "closes": closes, "days": days, "days_label": days_label,
            "timezone": tz, "zone_name": zone_name(&tz), "agenda": agenda, "summary": summary, "summary_data": summary_data, "updates": updates,
            "last_closed": last_closed, "you_posted_update": false,
            "agenda_truncated": false, "summary_truncated": false, "summary_data_truncated": false, "updates_truncated": false, "details_truncated": false,
            "agenda_items": {"day": day, "items": agenda_rows}, "meetings": meetings, "open": open, "schedule": schedule,
            "here_now": here_now, "bots": bots, "can_start": open_meeting.is_none(),
            "end_rule": room.meeting_end, "open_end_rule": room.meeting_end, "checkins": checkins, "soon": soon, "wake_prompt": Value::Null,
        }))
    }

    // ---------- composite views ----------

    pub fn get_room_info(&self, room_id: &str, viewer_id: Option<&str>) -> AResult<Value> {
        let room = self
            .get_room_by_id(room_id)?
            .ok_or_else(|| not_found("Room not found."))?;
        let now = self.now();
        let viewer = match viewer_id {
            Some(v) => Some(self.ensure_member(room_id,v)?),
            None => None,
        };
        let owner = self.get_owner(room_id)?;
        let members = self.list_members(room_id)?;
        let here_snapshot=self.here_now(room_id,now)?;
        let here_n=here_snapshot.len();
        let here:std::collections::HashSet<_>=here_snapshot.into_iter().map(|m|m.id).collect();
        let mvals:Vec<Value>=members.iter().map(|m|Self::format_member_with_presence(m,here.contains(&m.id))).collect();
        let members_n = members.len();
        Ok(json!({
            "id": room.id, "code": room.code, "name": room.name, "timezone": room.timezone, "group_name": room.group_name,
            "instructions": room.instructions, "owner": owner.as_ref().map(|o| o.name.clone()), "created_at": room.created_at,
            "viewer": match &viewer { Some(v) => {
                let mut own=Self::format_member_with_presence(v,here.contains(&v.id));
                own["last_read_id"]=json!(v.last_read_id);
                own
            }, None => Value::Null },
            "members": mvals, "counts": {"members": members_n, "here": here_n},
        }))
    }
    pub fn count_unread(&self, room_id: &str, member_id: &str) -> AResult<i64> {
        self.ensure_member(room_id, member_id)?;
        self.unread_for(room_id, member_id, "room").map(|(n,_)|n)
    }
    pub fn get_state(&self, room_id: &str, member_id: &str, now: DateTime<Utc>) -> AResult<Value> {
        let viewer = self.ensure_member(room_id, member_id)?;
        self.tick(now, false)?;
        let settings = self.get_settings(room_id)?;
        let today = self.get_meeting_state(room_id, now)?;
        let room = self.get_room_info(room_id, Some(member_id))?;
        let msgs = self.list_messages(
            room_id, member_id, "room", 80, None, None, false, false, None,
        )?;
        let pins: Vec<Value> = {
            let sql = format!("SELECT {} FROM messages WHERE room_id = ? AND conversation = 'room' AND pinned = 1 AND deleted_at IS NULL ORDER BY id DESC", Self::MSG_COLS);
            let mut st = self.conn.prepare(&sql).map_err(db_err)?;
            let rows: Vec<RawMessage> = st
                .query_map(params![room_id], |r| self.message_from_row(r))
                .map_err(db_err)?
                .filter_map(|r| r.ok())
                .collect();
            let mut out = Vec::new();
            for r in &rows {
                out.push(self.format_message(r, Some(member_id))?);
            }
            out
        };
        let tasks = self.list_tasks(room_id, None, None, member_id)?;
        let reminders = self.private_reminders(room_id, member_id, true)?;
        let reminders_available = crate::owner_migration::available(&self.conn).map_err(db_err)?;
        let requests = self
            .list_requests(room_id, None)?
            .get("requests")
            .cloned()
            .unwrap_or(json!([]));
        let scheduled = self
            .list_scheduled(room_id, &viewer, false)?
            .get("scheduled")
            .cloned()
            .unwrap_or(json!([]));
        let files = self
            .list_files(room_id)?
            .get("files")
            .cloned()
            .unwrap_or(json!([]));
        let mut viewer_v = self.format_profile(&viewer, now)?;
        // Preserve the historical default for this viewer, not on public cards.
        viewer_v["last_read_id"] = json!(viewer.last_read_id);
        viewer_v["role"] = json!(viewer.kind);
        viewer_v["unread"] = json!(self.count_unread(room_id, member_id)?);
        Ok(json!({
            "server_time": iso(now), "viewer": viewer_v, "room": room, "today": today, "settings": settings,
            "messages": msgs, "pins": pins, "tasks": tasks, "requests": requests, "scheduled": scheduled, "files": files,
            "private_reminders": reminders, "private_reminders_available": reminders_available,
            "chat_attachments_available": cfg!(not(feature="sqlite-sqlcipher")),
            "voice_notes_available": crate::voice_notes::AVAILABLE,
            "agent_notifications_available": crate::agent_notifications::AVAILABLE,
            "agent_notification_statuses": self.agent_notification_statuses(room_id,&viewer)?,
            "reactions_allowed": REACTION_EMOJI, "demo": false,
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IncomingMessagePointer {
    pub id:i64,
    pub conversation:String,
    pub created_at:String,
}

#[derive(Clone, Debug)]
pub struct RawMessage {
    pub id: i64,
    pub room_id: String,
    pub conversation: String,
    pub author_id: Option<String>,
    pub author_name: String,
    pub text: String,
    pub kind: String,
    pub reply_to: Option<i64>,
    pub pinned: i64,
    pub edited_at: Option<String>,
    pub deleted_at: Option<String>,
    pub created_at: String,
    pub poll_json: Option<String>,
    pub project: Option<String>,
}

pub fn db_err(e: rusqlite::Error) -> AppError {
    if let rusqlite::Error::SqliteFailure(err, _) = &e {
        if err.code == rusqlite::ErrorCode::ConstraintViolation {
            return AppError::new(409, format!("Database constraint: {}", e));
        }
    }
    AppError::new(500, format!("Database error: {}", e))
}

// ---------- actions: check-in, meetings, agenda, chat, tasks, requests, files ----------
impl Engine {
    fn bound_session_key(key:&str)->AResult<(char,i64)>{
        let mut chars=key.chars();let prefix=chars.next().unwrap_or(' ');
        let rest=chars.as_str();
        let id=rest.parse::<i64>().ok().filter(|n|*n>0&&n.to_string()==rest)
            .ok_or_else(||bad("Supply the exact current session key."))?;
        if !matches!(prefix,'a'|'r'|'c'){return Err(bad("Supply the exact current session key."));}
        Ok((prefix,id))
    }
    pub fn check_in_bound(&self,room_id:&str,member_id:&str,session:&str)->AResult<Value>{
        let (prefix,_)=Self::bound_session_key(session)?;
        if prefix!='c'{return Err(bad("Supply the exact current check-in key."));}
        self.check_in_impl(room_id,member_id,"",Some(session))
    }
    pub fn check_in(&self, room_id: &str, member_id: &str, note: &str) -> AResult<Value> {
        self.check_in_impl(room_id,member_id,note,None)
    }
    fn check_in_impl(&self,room_id:&str,member_id:&str,note:&str,bound:Option<&str>)->AResult<Value>{
        self.ensure_member(room_id, member_id)?;
        let now = self.now();
        self.tick(now, true)?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let member=self.ensure_member(room_id,member_id)?;
        if let Some(key)=bound {
            if self.get_meeting_state(room_id,now)?["open"]["key"].as_str()!=Some(key){
                return Err(conflict("That check-in is no longer the current open session. Review the current session."));
            }
        }
        let clean_note: String = note.trim().chars().take(200).collect();
        let run: Option<(i64, String, String, String)> = self.conn.query_row("SELECT id, day, opens_label, closes_label FROM checkin_runs WHERE room_id = ? AND status = 'open' ORDER BY opens_at DESC LIMIT 1", params![room_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).optional().map_err(db_err)?;
        let run = match run {
            Some(r) => r,
            None => {
                let state = self.get_checkins_state(room_id, now, None)?;
                let hint = state
                    .get("next")
                    .and_then(|v| v.as_str())
                    .map(|n| format!(" Next check-in is at {}.", n))
                    .unwrap_or_default();
                return Err(conflict(format!("No check-in is open right now.{}", hint)));
            }
        };
        if bound.is_some_and(|key|key!=format!("c{}",run.0)){
            return Err(conflict("That check-in is no longer the current open session. Review the current session."));
        }
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT came_at FROM checkin_presence WHERE run_id = ? AND member_id = ?",
                params![run.0, member_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        let now_iso = iso(now);
        if existing.is_none() {
            self.conn.execute("INSERT INTO checkin_presence (run_id, member_id, came_at, note) VALUES (?, ?, ?, ?)", params![run.0, member_id, now_iso, if clean_note.is_empty() { None } else { Some(clean_note.clone()) }]).map_err(db_err)?;
        } else if !clean_note.is_empty() {
            self.conn
                .execute(
                    "UPDATE checkin_presence SET note = ? WHERE run_id = ? AND member_id = ?",
                    params![clean_note, run.0, member_id],
                )
                .map_err(db_err)?;
        }
        self.conn
            .execute(
                "UPDATE members SET last_seen_at = ?, active_at = ?, here_now = 1 WHERE id = ?",
                params![now_iso, now_iso, member_id],
            )
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        self.tick(now, true)?;
        let mut st = self.conn.prepare("SELECT m.name FROM checkin_presence p JOIN members m ON m.id = p.member_id WHERE p.run_id = ? ORDER BY p.came_at").map_err(db_err)?;
        let came: Vec<String> = st
            .query_map(params![run.0], |r| r.get::<_, String>(0))
            .map_err(db_err)?
            .filter_map(|r| r.ok())
            .collect();
        let already = existing.is_some();
        Ok(
            json!({"ok": true, "already": already, "run_id": run.0, "day": run.1, "opens": run.2, "closes": run.3, "came": came,
            "note": clean_note, "message": if already { format!("You already checked in at {}.", run.2) } else { format!("Checked in at {}.", run.2) },
            "checked_in_at": existing.unwrap_or(now_iso), "member": member.name}),
        )
    }
    pub fn resolve_meeting_run(
        &self,
        room_id: &str,
        key: &str,
    ) -> AResult<Option<(i64, Option<String>, String)>> {
        if key.is_empty() {
            return Ok(None);
        }
        let mut chars = key.chars();
        let first = chars.next().unwrap_or(' ');
        let rest: String = chars.collect();
        let (prefix, id): (Option<char>, i64) = if (first == 'r' || first == 'a')
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_digit())
        {
            (Some(first), rest.parse().unwrap_or(0))
        } else {
            (None, key.parse().unwrap_or(0))
        };
        if id <= 0 {
            return Ok(None);
        }
        let row: Option<(i64, Option<String>, String)> = self
            .conn
            .query_row(
                "SELECT id, schedule_id, status FROM meeting_runs WHERE id = ? AND room_id = ?",
                params![id, room_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_err)?;
        match row {
            Some((rid, sid, st)) => {
                if prefix == Some('r') && sid.is_none() {
                    return Ok(None);
                }
                if prefix == Some('a') && sid.is_some() {
                    return Ok(None);
                }
                Ok(Some((rid, sid, st)))
            }
            None => Ok(None),
        }
    }
    pub fn post_update(
        &self,
        room_id: &str,
        member_id: &str,
        text: Option<&Value>,
        meeting: Option<&str>,
    ) -> AResult<Value> {
        // Existing unkeyed clients and noncanonical legacy check-in aliases
        // retain their behavior. A real canonical c<ID> can never be an
        // alias for a different run.
        let exact_checkin=meeting.is_some_and(|key|matches!(Self::bound_session_key(key),Ok(('c',_))));
        self.post_update_impl(room_id,member_id,text,meeting,exact_checkin)
    }
    pub fn post_update_bound(&self,room_id:&str,member_id:&str,text:Option<&Value>,session:&str)->AResult<Value>{
        Self::bound_session_key(session)?;
        self.post_update_impl(room_id,member_id,text,Some(session),true)
    }
    fn post_update_impl(&self,room_id:&str,member_id:&str,text:Option<&Value>,meeting:Option<&str>,bound:bool)->AResult<Value>{
        self.ensure_member(room_id, member_id)?;
        let now = self.now();
        self.tick(now, true)?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let member=self.ensure_member(room_id,member_id)?;
        if bound&&self.get_meeting_state(room_id,now)?["open"]["key"].as_str()!=meeting {
            return Err(conflict("That session is no longer the current open session. Review the current session before posting."));
        }
        let body = require_text(text, "An update", 1, 2000)?;
        let mut run_id = 0i64;
        let mut run_name = String::new();
        let mut run_kind = "meeting".to_string();
        let mut run_status = "open".to_string();
        if let Some(m) = meeting.filter(|m| !m.is_empty()) {
            if m.to_lowercase().starts_with('c') {
                let r: Option<(i64, String)> = if bound {
                    let (_,id)=Self::bound_session_key(m)?;
                    self.conn.query_row("SELECT id,status FROM checkin_runs WHERE room_id=? AND id=? AND status='open'",params![room_id,id],|r|Ok((r.get(0)?,r.get(1)?))).optional().map_err(db_err)?
                } else {
                    self.conn.query_row("SELECT id, status FROM checkin_runs WHERE room_id = ? AND status = 'open' ORDER BY opens_at DESC LIMIT 1", params![room_id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)?
                };
                let (id, _st) = r.ok_or_else(|| conflict("No check-in is open right now."))?;
                run_id = id;
                run_name = "Check-in".into();
                run_kind = "checkin".into();
                run_status = "open".into();
            } else {
                let r = self
                    .resolve_meeting_run(room_id, m)?
                    .ok_or_else(|| not_found("No meeting matches that key."))?;
                let name: String = self
                    .conn
                    .query_row(
                        "SELECT name FROM meeting_runs WHERE id = ?",
                        params![r.0],
                        |row| row.get(0),
                    )
                    .map_err(db_err)?;
                run_id = r.0;
                run_name = name;
                run_status = r.2;
            }
        } else {
            let r: Option<(i64, String, String)> = self.conn.query_row("SELECT id, name, status FROM meeting_runs WHERE room_id = ? AND status = 'open' ORDER BY opens_at DESC, id DESC LIMIT 1", params![room_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(db_err)?;
            if let Some((id, name, st)) = r {
                run_id = id;
                run_name = name;
                run_status = st;
                run_kind = "meeting".into();
            } else {
                let c: Option<i64> = self.conn.query_row("SELECT id FROM checkin_runs WHERE room_id = ? AND status = 'open' ORDER BY opens_at DESC LIMIT 1", params![room_id], |r| r.get(0)).optional().map_err(db_err)?;
                if let Some(id) = c {
                    run_id = id;
                    run_name = "Check-in".into();
                    run_kind = "checkin".into();
                    run_status = "open".into();
                }
            }
        }
        if run_id == 0 {
            return Err(conflict("No meeting or check-in is open right now."));
        }
        if run_status != "open" {
            return Err(conflict(format!(
                "{} is already closed. Updates are closed too.",
                run_name
            )));
        }
        let now_iso = iso(now);
        self.conn.execute("INSERT INTO meeting_updates (room_id, run_id, run_kind, author_id, author_name, body, at) VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![room_id, run_id, run_kind, member_id, member.name, body, now_iso]).map_err(db_err)?;
        let id = self.conn.last_insert_rowid();
        self.conn
            .execute(
                "UPDATE members SET last_seen_at = ?, active_at = ?, here_now = 1 WHERE id = ?",
                params![now_iso, now_iso, member_id],
            )
            .map_err(db_err)?;
        let sched_id: Option<String> = if run_kind == "meeting" {
            self.conn
                .query_row(
                    "SELECT schedule_id FROM meeting_runs WHERE id = ?",
                    params![run_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?
                .flatten()
        } else {
            None
        };
        let key = if run_kind == "checkin" {
            format!("c{}", run_id)
        } else if sched_id.is_some() {
            format!("r{}", run_id)
        } else {
            format!("a{}", run_id)
        };
        tx.commit().map_err(db_err)?;
        Ok(
            json!({"id": id, "author": member.name, "author_id": member_id, "body": body, "at": now_iso, "kind": run_kind, "run_id": run_id, "key": key, "name": run_name}),
        )
    }
    pub fn start_meeting(&self, room_id: &str, member_id: &str, body: &Value) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let now = self.now();
        self.tick(now, true)?;
        let open: Option<String> = self.conn.query_row("SELECT name FROM meeting_runs WHERE room_id = ? AND status = 'open' ORDER BY opens_at DESC LIMIT 1", params![room_id], |r| r.get(0)).optional().map_err(db_err)?;
        if let Some(n) = open {
            return Err(conflict(format!(
                "A meeting is already open ({}). End it before starting another.",
                n
            )));
        }
        let mins = match body.get("minutes") {
            None | Some(Value::Null) => 30,
            Some(Value::String(s)) if s.is_empty() => 30,
            Some(v) => v
                .as_f64()
                .filter(|f| f.fract() == 0.0)
                .map(|f| f as i64)
                .unwrap_or(-1),
        };
        if !(5..=240).contains(&mins) {
            return Err(bad("Pick a meeting length from 5 to 240 minutes."));
        }
        let title_raw = jtrim(body, "name");
        let title = if title_raw.is_empty() {
            "Ad-hoc meeting".to_string()
        } else {
            require_text(Some(&json!(title_raw)), "The meeting name", 1, 60)?
        };
        let clean_topic: String = jtrim(body, "topic").chars().take(300).collect();
        let room = self
            .get_room_by_id(room_id)?
            .ok_or_else(|| not_found("Room not found."))?;
        let (day, _, _) = local_parts(now, &room.timezone);
        let closes = now + Duration::minutes(mins);
        let now_iso = iso(now);
        self.conn.execute("INSERT INTO meeting_runs (room_id, schedule_id, day, name, kind, opens_at, closes_at, opens_label, closes_label, status, topic, started_by, started_at, created_at) VALUES (?, NULL, ?, ?, 'adhoc', ?, ?, ?, ?, 'open', ?, ?, ?, ?)",
            params![room_id, day, title, now_iso, iso(closes), format_zoned_time(now, &room.timezone), format_zoned_time(closes, &room.timezone), clean_topic, member.name, now_iso, now_iso]).map_err(db_err)?;
        let run_id = self.conn.last_insert_rowid();
        self.conn.execute("INSERT INTO meeting_displays (run_id,host_id) VALUES (?,?)",
            params![run_id, member_id]).map_err(db_err)?;
        let agenda = jstr(body, "agenda");
        if !agenda.trim().is_empty() {
            for line in agenda
                .lines()
                .map(|l| {
                    l.trim_start_matches(|c: char| {
                        c == '-'
                            || c == '*'
                            || c == ')'
                            || c == '.'
                            || c.is_ascii_digit()
                            || c.is_whitespace()
                    })
                    .trim()
                })
                .filter(|l| !l.is_empty())
                .take(8)
            {
                let _ = self.add_agenda_row(room_id, &member, &day, line);
            }
        }
        self.conn
            .execute(
                "UPDATE members SET last_seen_at = ?, active_at = ?, here_now = 1 WHERE id = ?",
                params![now_iso, now_iso, member_id],
            )
            .map_err(db_err)?;
        self.serialize_meeting_run(room_id, run_id, now)?
            .ok_or_else(|| not_found("Meeting not found."))
    }
    pub fn end_meeting(&self, room_id: &str, member_id: &str, body: &Value) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let now = self.now();
        self.tick(now, true)?;
        let key = jstr(body, "meeting");
        let run: Option<(i64, String)> = if !key.is_empty() {
            match self.resolve_meeting_run(room_id, &key)? {
                Some(r) if r.2 == "open" => {
                    let n: String = self
                        .conn
                        .query_row(
                            "SELECT name FROM meeting_runs WHERE id = ?",
                            params![r.0],
                            |row| row.get(0),
                        )
                        .map_err(db_err)?;
                    Some((r.0, n))
                }
                _ => None,
            }
        } else {
            self.conn.query_row("SELECT id, name FROM meeting_runs WHERE room_id = ? AND status = 'open' ORDER BY opens_at DESC LIMIT 1", params![room_id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(db_err)?
        };
        let (run_id, run_name) = run.ok_or_else(|| {
            conflict(if key.is_empty() {
                "No meeting is open right now."
            } else {
                "That meeting is not open."
            })
        })?;
        let room = self
            .get_room_by_id(room_id)?
            .ok_or_else(|| not_found("Room not found."))?;
        let rule = room.meeting_end.clone();
        if rule == "owner" && member.kind != "owner" {
            return Err(forbidden("Only the room owner can end this meeting."));
        }
        let override_text: String = jstr(body, "summary").trim().to_string();
        if override_text.chars().count() > 4000 {
            return Err(bad("Keep the summary under 4000 characters."));
        }
        let (summary, msg_id) = self.close_meeting_run(room_id, run_id, now, &override_text)?;
        self.tick(now, true)?;
        let mut ser = self
            .serialize_meeting_run(room_id, run_id, now)?
            .unwrap_or_else(|| json!({}));
        ser["summary"] = json!(summary);
        ser["summary_message_id"] = json!(msg_id);
        ser["message"] = json!(format!("{} is closed.", run_name));
        Ok(
            json!({"meeting": ser, "message": format!("{} is closed.", run_name), "summary_message_id": msg_id}),
        )
    }
    fn add_agenda_row(
        &self,
        room_id: &str,
        member: &Member,
        day: &str,
        text: &str,
    ) -> AResult<Value> {
        let clean = require_text(Some(&json!(text)), "An agenda item", 1, 160)?;
        let now_iso = self.now_iso();
        self.conn.execute("INSERT INTO agenda_items (room_id, day, text, added_by, added_by_name, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            params![room_id, day, clean, member.id, member.name, now_iso]).map_err(db_err)?;
        let id = self.conn.last_insert_rowid();
        Ok(
            json!({"id": id, "day": day, "text": clean, "added_by": member.name, "added_by_name": member.name, "created_at": now_iso}),
        )
    }
    pub fn add_agenda(&self, room_id: &str, member_id: &str, body: &Value) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let room = self
            .get_room_by_id(room_id)?
            .ok_or_else(|| not_found("Room not found."))?;
        let (day, _, _) = local_parts(self.now(), &room.timezone);
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM agenda_items WHERE room_id = ? AND day = ?",
                params![room_id, day],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if count >= 12 {
            return Err(conflict(
                "Agenda is full for today (12 items max). Remove one first.",
            ));
        }
        let row = self.add_agenda_row(room_id, &member, &day, &jstr(body, "text"))?;
        Ok(
            json!({"item": {"id": row.get("id"), "day": row.get("day"), "text": row.get("text"), "added_by": row.get("added_by"), "created_at": row.get("created_at")}}),
        )
    }
    pub fn remove_agenda(&self, room_id: &str, member_id: &str, item_id: i64) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let added_by: Option<String> = self
            .conn
            .query_row(
                "SELECT added_by FROM agenda_items WHERE room_id = ? AND id = ?",
                params![room_id, item_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?
            .flatten();
        let row = self
            .conn
            .query_row(
                "SELECT id, added_by FROM agenda_items WHERE room_id = ? AND id = ?",
                params![room_id, item_id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()
            .map_err(db_err)?;
        let (id, added) = row.ok_or_else(|| not_found("No agenda item with that id."))?;
        let _ = added_by;
        if member.kind != "owner" && added.as_deref() != Some(member_id) {
            return Err(forbidden(
                "Only the owner or the person who added it can remove an agenda item.",
            ));
        }
        self.conn
            .execute("DELETE FROM agenda_items WHERE id = ?", params![id])
            .map_err(db_err)?;
        Ok(json!({"ok": true, "removed": id}))
    }

    // ---------- chat ----------
    pub fn validate_conversation(
        &self,
        room_id: &str,
        member_id: &str,
        conversation: &str,
        target_id: Option<&str>,
    ) -> AResult<String> {
        // A room ID is not proof of membership, even for room chat or direct
        // internal callers that don't arrive through the authenticated HTTP router.
        self.ensure_member(room_id,member_id)?;
        if let Some(tid) = target_id {
            let t = self.ensure_member(room_id, tid)?;
            if t.id == member_id {
                return Err(bad("You can't send a direct message to yourself."));
            }
            let mut ids = vec![member_id.to_string(), t.id];
            ids.sort();
            return Ok(format!("dm:{}|{}", ids[0], ids[1]));
        }
        let conv = if conversation.is_empty() {
            "room"
        } else {
            conversation
        };
        if conv == "room" {
            return Ok("room".into());
        }
        if crate::chat_groups::is_group(conv) {
            self.group_visible(room_id,member_id,conv)?;
            return Ok(conv.to_string());
        }
        let rest = conv
            .strip_prefix("dm:")
            .ok_or_else(|| bad("Conversation must be \"room\" or a direct message."))?;
        let parts: Vec<&str> = rest.split('|').collect();
        if parts.len() != 2 || parts[0].is_empty() || parts[1].is_empty() {
            return Err(bad("Conversation must be \"room\" or a direct message."));
        }
        if !parts.contains(&member_id) {
            return Err(forbidden("You can only read your own direct messages."));
        }
        if parts[0] >= parts[1] {
            return Err(bad("Use the canonical direct-message conversation ID."));
        }
        self.ensure_member(room_id, if parts[0]==member_id {parts[1]} else {parts[0]})?;
        Ok(conv.to_string())
    }
    fn normalize_poll(&self, poll: Option<&Value>) -> AResult<Option<Value>> {
        let p = match poll {
            None | Some(Value::Null) => return Ok(None),
            Some(p) => p,
        };
        if !p.is_object() {
            return Err(bad("A poll needs a question and 2 to 6 options."));
        }
        let question = require_text(p.get("question"), "The poll question", 1, 160)?;
        let arr = p
            .get("options")
            .and_then(|v| v.as_array())
            .ok_or_else(|| bad("Give the poll 2 to 6 options."))?;
        if arr.len() < 2 || arr.len() > 6 {
            return Err(bad("Give the poll 2 to 6 options."));
        }
        let mut options: Vec<String> = Vec::new();
        for o in arr {
            options.push(require_text(
                Some(&json!(o.as_str().unwrap_or(""))),
                "Each poll option",
                1,
                80,
            )?);
        }
        let mut closes_at = Value::Null;
        if let Some(c) = p
            .get("closes_at")
            .filter(|v| !v.is_null() && v.as_str().map(|s| !s.is_empty()).unwrap_or(false))
        {
            let d = parse_iso(c.as_str().unwrap_or(""))
                .ok_or_else(|| bad("closes_at must be an ISO date."))?;
            closes_at = json!(iso(d));
        }
        Ok(Some(
            json!({"question": question, "options": options, "closed": false, "closes_at": closes_at}),
        ))
    }
    pub fn post_message(&self, room_id: &str, member_id: &str, body: &Value) -> AResult<Value> {
        let tx = Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let cid = crate::chat::client_id(body)?;
        let member = self.ensure_member(room_id, member_id)?;
        let now = self.now();
        // Never turn a supplied but malformed private destination into room chat.
        if body.get("peer_id").is_some() {return Err(bad("Use POST /dm for a peer_id destination."));}
        let explicit=match body.get("conversation"){
            None => None,
            Some(v)=>Some(v.as_str().filter(|s|!s.is_empty()).ok_or_else(||bad("A conversation ID must be a nonempty string."))?),
        };
        let target=match body.get("to"){
            None=>None,
            Some(v)=>Some(v.as_str().filter(|s|!s.is_empty()).ok_or_else(||bad("A direct recipient must be an immutable ID."))?),
        };
        let conv=self.validate_conversation(room_id,member_id,explicit.unwrap_or("room"),target)?;
        if explicit.is_some_and(|id|id!=conv) {
            return Err(bad("The conversation and direct recipient do not match."));
        }
        self.require_group_post(room_id,member_id,&conv)?;
        let poll = self.normalize_poll(body.get("poll"))?;
        let mut body_text = jstr(body, "text").trim().to_string();
        if let Some(p) = &poll {
            if body_text.is_empty() {
                body_text = p
                    .get("question")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
            }
        }
        if body_text.is_empty() {
            return Err(bad("Write something first."));
        }
        if body_text.chars().count() > 8000 {
            return Err(bad("Message is too long (max 8000 characters)."));
        }
        let reply_to = body.get("reply_to").filter(|v|!v.is_null()).map(|v|
            v.as_i64().or_else(||v.as_str()?.parse().ok()).filter(|n|*n>0)
             .ok_or_else(||bad("reply_to must be a positive message ID."))).transpose()?;
        let clean_project = jtrim(body, "project");
        let project = if clean_project.is_empty() {
            None
        } else {
            Some(clean_project.chars().take(40).collect::<String>())
        };
        let kind_raw = jstr(body, "kind");
        if kind_raw.chars().take(20).collect::<String>()=="attachment" {
            return Err(bad("Use the conversation attachment send operation."));
        }
        let kind = if kind_raw.is_empty() || kind_raw == "chat" {
            "chat".to_string()
        } else {
            kind_raw.chars().take(20).collect()
        };
        // Encode all submitted semantics after normalization, not server metadata or a
        // subsequent edit. Check replay first: a deleted reply parent or a poll that
        // closed since a successful send must not hide that original receipt.
        let normalized = cid.map(|_|json!(["v1",body_text,poll,kind,reply_to,project]).to_string());
        if let (Some(key),Some(encoded))=(cid,normalized.as_ref()) {
            if let Some(id)=crate::chat::replay(&tx,room_id,member_id,&conv,key,encoded.as_bytes())? {
                let row=self.visible_message_row(room_id,member_id,id)?;
                let mut out=self.format_message(&row,Some(member_id))?;
                out["you"]=json!(true);
                out["client_message_id"]=json!(key);
                tx.commit().map_err(db_err)?;
                return Ok(out);
            }
        }
        if poll.as_ref().and_then(|p|p["closes_at"].as_str()).and_then(parse_iso).is_some_and(|d|d<=now) {
            return Err(bad("Pick a poll close time in the future."));
        }
        if let Some(rt)=reply_to {
            if !self.get_message(rt)?.is_some_and(|p|p.room_id==room_id && p.deleted_at.is_none() && p.conversation==conv){
                return Err(bad("That message isn't here to reply to."));
            }
        }
        self.require_new_direct_message(room_id,&conv)?;
        let now_iso = iso(now);
        self.conn.execute("INSERT INTO messages (room_id, conversation, author_id, author_name, text, kind, reply_to, project, poll_json, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![room_id, conv, member_id, member.name, body_text, kind, reply_to, project, poll.map(|p| p.to_string()), now_iso]).map_err(db_err)?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute("UPDATE members SET last_seen_at = ?, active_at = ? WHERE id = ? AND room_id = ?", params![now_iso, now_iso, member_id, room_id]).map_err(db_err)?;
        if let (Some(key),Some(encoded))=(cid,normalized.as_ref()) {
            crate::chat::record(&tx,room_id,member_id,&conv,key,id,encoded.as_bytes())?;
        }
        let row = self.get_message(id)?.unwrap();
        let mut out = self.format_message(&row, Some(member_id))?;
        out["project"] = json!(project);
        out["you"] = json!(true);
        if let Some(key)=cid {out["client_message_id"]=json!(key);}
        tx.commit().map_err(db_err)?;
        Ok(out)
    }
    pub fn dm(&self, room_id: &str, member_id: &str, body: &Value) -> AResult<Value> {
        self.ensure_member(room_id, member_id)?;
        let to = jstr(body, "to");
        let target = if let Some(id)=body.get("peer_id") {
            if body.get("to").is_some() {return Err(bad("Choose peer_id or to, not both."));}
            self.ensure_member(room_id,id.as_str().ok_or_else(||bad("peer_id must be a member ID."))?)?
        } else {
            self.find_member(room_id, &to)?.ok_or_else(||not_found("No member by that name."))?
        };
        let mut b = body.clone();
        if let Some(payload)=b.as_object_mut(){payload.remove("peer_id");}
        b["to"] = json!(target.id);
        b["kind"] = json!("dm");
        self.post_message(room_id, member_id, &b)
    }
    pub fn list_messages(
        &self,
        room_id: &str,
        viewer_id: &str,
        conversation: &str,
        limit: i64,
        after: Option<i64>,
        before: Option<i64>,
        include_deleted: bool,
        pinned: bool,
        project: Option<&str>,
    ) -> AResult<Vec<Value>> {
        let conv = self.validate_conversation(room_id, viewer_id, conversation, None)?;
        if after.zip(before).is_some_and(|(a,b)|a>=b) {return Err(bad("after must precede before."));}
        if after.is_some_and(|n|n<0) || before.is_some_and(|n|n<0) {return Err(bad("History cursors cannot be negative."));}
        let lim = limit.clamp(1, 200);
        let mut sql = format!(
            "SELECT {} FROM messages WHERE room_id = ? AND conversation = ?",
            Self::MSG_COLS
        );
        let mut params_v: Vec<rusqlite::types::Value> =
            vec![room_id.to_string().into(), conv.clone().into()];
        if !include_deleted {
            sql.push_str(" AND deleted_at IS NULL");
        }
        if let Some(a) = after {
            sql.push_str(" AND id > ?");
            params_v.push(a.into());
        }
        if let Some(b) = before {
            sql.push_str(" AND id < ?");
            params_v.push(b.into());
        }
        if pinned {
            sql.push_str(" AND pinned = 1");
        }
        if let Some(p) = project {
            sql.push_str(" AND project = ?");
            params_v.push(p.to_string().into());
        }
        sql.push_str(if after.is_some() {" ORDER BY id ASC LIMIT ?"} else {" ORDER BY id DESC LIMIT ?"});
        params_v.push(lim.into());
        let refs: Vec<&dyn rusqlite::ToSql> =
            params_v.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
        let mut st = self.conn.prepare(&sql).map_err(db_err)?;
        let mut rows: Vec<RawMessage> = st
            .query_map(refs.as_slice(), |r| self.message_from_row(r))
            .map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        if after.is_none() {rows.reverse();}
        let reactions = self.reactions_for_page(room_id, &rows)?;
        let mut out: Vec<Value> = Vec::new();
        for r in &rows {
            let page_reactions = reactions.get(&r.id).map(Vec::as_slice).unwrap_or(&[]);
            let mut m = self.format_message_with_reactions(r, Some(viewer_id), Some(page_reactions))?;
            m["you"] = json!(r.author_id.as_deref() == Some(viewer_id));
            out.push(m);
        }
        Ok(out)
    }
    /// Oldest-first, non-mutating delivery of only incoming room chat and the
    /// current member's DMs and explicitly joined groups/channels.
    fn wait_message_sql(&self, columns: &str) -> AResult<String> {
        let group_guard=if crate::chat_groups::schema_available(&self.conn).map_err(db_err)? {
            " OR EXISTS (SELECT 1 FROM chat_group_members gm JOIN chat_groups g
                ON g.room_id=gm.room_id AND g.conversation=gm.conversation
                WHERE gm.room_id=?1 AND gm.member_id=?2 AND gm.conversation=msg.conversation)"
        } else { "" };
        Ok(format!(
            "SELECT {} FROM messages AS msg
             WHERE msg.room_id = ?1 AND msg.id > ?3 AND msg.deleted_at IS NULL
             AND (msg.author_id IS NULL OR msg.author_id != ?2)
             AND (msg.conversation = 'room' OR EXISTS (
                 SELECT 1 FROM members AS sender
                 WHERE sender.id = msg.author_id AND sender.room_id = ?1
                 AND msg.conversation = CASE WHEN sender.id < ?2
                     THEN 'dm:' || sender.id || '|' || ?2
                     ELSE 'dm:' || ?2 || '|' || sender.id END
             ){group_guard})
             ORDER BY msg.id ASC LIMIT ?4",
            columns
        ))
    }

    pub fn wait_messages(&self, room_id: &str, member_id: &str, after: i64) -> AResult<Vec<Value>> {
        self.ensure_member(room_id, member_id)?;
        let sql = self.wait_message_sql(Self::MSG_COLS)?;
        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt.query_map(params![room_id, member_id, after, 50], |r| self.message_from_row(r))
            .map_err(db_err)?.collect::<Result<Vec<_>, _>>().map_err(db_err)?;
        rows.iter().map(|row| {
            let mut msg = self.format_message(row, Some(member_id))?;
            msg["you"] = json!(false);
            Ok(msg)
        }).collect()
    }

    // Same authorized incoming scope as the full REST/MCP wait response,
    // but event feeds emit pointers only. Never load message bodies, reactions,
    // attachment names, or poll results merely to discard them.
    pub(crate) fn wait_message_pointers(&self, room_id: &str, member_id: &str, after: i64, limit: i64) -> AResult<Vec<IncomingMessagePointer>> {
        self.ensure_member(room_id, member_id)?;
        let sql = self.wait_message_sql("msg.id,msg.conversation,msg.created_at,msg.kind")?;
        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt.query_map(params![room_id,member_id,after,limit.clamp(1,50)], |r| {
            Ok((IncomingMessagePointer{id:r.get(0)?,conversation:r.get(1)?,created_at:r.get(2)?},r.get::<_,String>(3)?))
        }).map_err(db_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)?;
        rows.into_iter().map(|(pointer,kind)| {
            // Preserve the full message projection's extra attachment scope check.
            if kind=="attachment" && self.validate_conversation(room_id,member_id,&pointer.conversation,None).is_err(){
                return Err(not_found("No message with that id."));
            }
            Ok(pointer)
        }).collect()
    }

    pub fn list_dm(&self, room_id: &str, member_id: &str, with: &str) -> AResult<Value> {
        let target = self
            .find_member(room_id, with)?
            .ok_or_else(|| not_found("No member by that name."))?;
        self.list_dm_id(room_id, member_id, &target.id)
    }
    pub fn list_dm_id(&self, room_id: &str, member_id: &str, peer_id: &str) -> AResult<Value> {
        let target = self.ensure_member(room_id, peer_id)?;
        let conv = self.validate_conversation(room_id, member_id, "", Some(&target.id))?;
        let msgs = self.list_messages(
            room_id, member_id, &conv, 100, None, None, false, false, None,
        )?;
        Ok(json!({"with": target.name,"peer_id":target.id, "conversation": conv, "messages": msgs}))
    }
    fn message_row(&self, room_id: &str, id: i64) -> AResult<RawMessage> {
        let sql=format!("SELECT {} FROM messages WHERE id=?1 AND room_id=?2",Self::MSG_COLS);
        self.conn.query_row(&sql,params![id,room_id],|r|self.message_from_row(r))
            .optional().map_err(db_err)?.ok_or_else(||not_found("No message with that id."))
    }
    pub(crate) fn visible_message_row(&self, room_id: &str, member_id: &str, id: i64) -> AResult<RawMessage> {
        let row = self.message_row(room_id, id)?;
        let access=self.validate_conversation(room_id, member_id, &row.conversation, None);
        if row.kind=="attachment" {
            access.map_err(|_|not_found("No message with that id."))?;
        } else {
            access?;
        }
        Ok(row)
    }
    pub fn edit_message(
        &self,
        room_id: &str,
        member_id: &str,
        id: i64,
        text: Option<&Value>,
    ) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let row = self.visible_message_row(room_id, member_id, id)?;
        if row.deleted_at.is_some() {
            return Err(not_found("That message was deleted."));
        }
        if row.author_id.as_deref() != Some(member_id) {
            return Err(forbidden("You can only edit your own messages."));
        }
        self.require_group_post(room_id,member_id,&row.conversation)?;
        let body = require_text(text, "A message", 1, 8000)?;
        self.conn
            .execute(
                "UPDATE messages SET text = ?, edited_at = ? WHERE id = ?",
                params![body, self.now_iso(), row.id],
            )
            .map_err(db_err)?;
        let _ = member;
        self.format_message(&self.get_message(row.id)?.unwrap(), Some(member_id))
    }
    pub fn delete_message(&self, room_id: &str, member_id: &str, id: i64) -> AResult<Value> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        let member = self.ensure_member(room_id, member_id)?;
        let row = self.visible_message_row(room_id, member_id, id)?;
        if row.deleted_at.is_some() {
            return Ok(json!({"ok": true, "already": true, "id": row.id}));
        }
        let moderator = if crate::chat_groups::is_group(&row.conversation) {
            self.group_manager(room_id,member_id,&row.conversation)?
        } else { member.kind == "owner" };
        if row.author_id.as_deref() != Some(member_id) && !moderator {
            return Err(forbidden(
                "Only the author or the conversation moderator can delete a message.",
            ));
        }
        self.tombstone_message_in_tx(&row)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"ok": true, "id": row.id}))
    }
    /// Both deletion routes reach the same legacy tombstone and reclaim
    /// operation, only after their own current ACL checks inside a transaction.
    pub(crate) fn tombstone_message_in_tx(&self,row:&RawMessage)->AResult<()> {
        self.conn.execute("UPDATE messages SET deleted_at = ? WHERE id = ?",params![self.now_iso(),row.id]).map_err(db_err)?;
        self.reclaim_chat_attachment(row)?;Ok(())
    }
    pub fn react(&self, room_id: &str, member_id: &str, id: i64, emoji: &str) -> AResult<Value> {
        self.change_reaction(room_id,member_id,id,emoji,None)
    }
    /// Browser supplies the previously displayed state and intended state.
    /// Repeating an acknowledged or lost-ack desired state never toggles it.
    pub fn reaction_state(&self, room_id:&str, member_id:&str, id:i64, body:&Value)->AResult<Value>{
        let obj=body.as_object().filter(|o|o.len()==3&&o.contains_key("emoji")&&o.contains_key("expected")&&o.contains_key("active"))
            .ok_or_else(||bad("Supply emoji, expected and active."))?;
        let emoji=obj["emoji"].as_str().ok_or_else(||bad("Supply a reaction emoji."))?;
        let expected=obj["expected"].as_bool().ok_or_else(||bad("expected must be true or false."))?;
        let active=obj["active"].as_bool().ok_or_else(||bad("active must be true or false."))?;
        self.change_reaction(room_id,member_id,id,emoji,Some((expected,active)))
    }
    fn change_reaction(&self,room_id:&str,member_id:&str,id:i64,emoji:&str,exact:Option<(bool,bool)>)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.ensure_member(room_id,member_id)?;
        let row=self.visible_message_row(room_id,member_id,id)?;
        if row.deleted_at.is_some(){return Err(not_found("That message was deleted."));}
        let clean=emoji.trim();
        if !REACTION_EMOJI.contains(&clean){return Err(bad(format!("Pick one of these reactions: {}",REACTION_EMOJI.join(" "))));}
        let existing=self.conn.query_row(
            "SELECT 1 FROM reactions WHERE message_id = ? AND member_id = ? AND emoji = ?",
            params![row.id,member_id,clean],|r|r.get::<_,i64>(0)).optional().map_err(db_err)?.is_some();
        let wanted=exact.map_or(!existing,|(_,active)|active);
        if exact.is_some()&&existing==wanted {
            let mut out=self.format_message(&row,Some(member_id))?;
            out["change"]=json!("unchanged");
            tx.commit().map_err(db_err)?;
            return Ok(out);
        }
        if exact.is_some_and(|(expected,_)|expected!=existing){return Err(conflict("Your current reaction changed. Check the message before choosing again."));}
        if wanted {
            self.conn.execute("INSERT INTO reactions (message_id, member_id, emoji, created_at) VALUES (?, ?, ?, ?)",params![row.id,member_id,clean,self.now_iso()]).map_err(db_err)?;
        }else{
            self.conn.execute("DELETE FROM reactions WHERE message_id = ? AND member_id = ? AND emoji = ?",params![row.id,member_id,clean]).map_err(db_err)?;
        }
        let mut out=self.format_message(&row,Some(member_id))?;
        if exact.is_some(){out["change"]=json!(if wanted{"added"}else{"removed"});}
        else{out["toggled_off"]=json!(existing);}
        tx.commit().map_err(db_err)?;
        Ok(out)
    }
    pub fn pin_message(
        &self,
        room_id: &str,
        member_id: &str,
        id: i64,
        pinned: bool,
    ) -> AResult<Value> {
        self.ensure_member(room_id, member_id)?;
        let row = self.visible_message_row(room_id, member_id, id)?;
        if row.deleted_at.is_some() {
            return Err(not_found("That message was deleted."));
        }
        if crate::chat_groups::is_group(&row.conversation)
            && !self.group_manager(room_id,member_id,&row.conversation)? {
            return Err(forbidden("Only the group or channel creator may pin messages."));
        }
        self.conn
            .execute(
                "UPDATE messages SET pinned = ? WHERE id = ?",
                params![if pinned { 1 } else { 0 }, row.id],
            )
            .map_err(db_err)?;
        self.format_message(&self.get_message(row.id)?.unwrap(), Some(member_id))
    }
    pub fn vote(&self, room_id: &str, member_id: &str, id: i64, option: i64) -> AResult<Value> {
        self.change_vote(room_id,member_id,id,None,Some(option))
    }
    /// Browser choices describe the displayed previous state and intended
    /// selection. A repeated request cannot toggle a committed vote back.
    pub fn vote_state(&self, room_id:&str, member_id:&str, id:i64, body:&Value)->AResult<Value>{
        let obj=body.as_object().filter(|o|o.len()==2&&o.contains_key("expected_option")&&o.contains_key("option"))
            .ok_or_else(||bad("Supply expected_option and option."))?;
        let parse=|v:&Value| if v.is_null(){Ok(None)}else{v.as_i64().map(Some).ok_or_else(||bad("A vote option must be an integer or null."))};
        let expected=parse(&obj["expected_option"])?;
        let desired=parse(&obj["option"])?;
        self.change_vote(room_id,member_id,id,Some(expected),desired)
    }
    fn change_vote(&self,room_id:&str,member_id:&str,id:i64,expected:Option<Option<i64>>,target:Option<i64>)->AResult<Value>{
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.ensure_member(room_id, member_id)?;
        let now = self.now();
        let row = self.visible_message_row(room_id, member_id, id)?;
        if row.deleted_at.is_some() {
            return Err(not_found("That message was deleted."));
        }
        let pj = row
            .poll_json
            .clone()
            .ok_or_else(|| bad("That message has no poll."))?;
        let mut poll: Value =
            serde_json::from_str(&pj).map_err(|_| bad("That message has no poll."))?;
        let closed_flag = poll
            .get("closed")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let closes_at = poll
            .get("closes_at")
            .and_then(|v| v.as_str())
            .and_then(parse_iso);
        if closed_flag || closes_at.map(|c| c <= now).unwrap_or(false) {
            if !closed_flag {
                poll["closed"] = json!(true);
                self.conn
                    .execute(
                        "UPDATE messages SET poll_json = ? WHERE id = ?",
                        params![poll.to_string(), row.id],
                    )
                    .map_err(db_err)?;
            }
            tx.commit().map_err(db_err)?;
            return Err(conflict("That poll is closed."));
        }
        let n_opts = poll
            .get("options")
            .and_then(|v| v.as_array())
            .map(|a| a.len())
            .unwrap_or(0) as i64;
        if target.is_some_and(|option|option<0||option>=n_opts)||expected.flatten().is_some_and(|option|option<0||option>=n_opts) {
            return Err(bad(format!("Pick an option from 0 to {}.", n_opts - 1)));
        }
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT option FROM votes WHERE message_id = ? AND member_id = ?",
                params![row.id, member_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(db_err)?;
        // Legacy vote continues to toggle. Only the new explicit state route
        // can request a no-op or a guarded change from a displayed selection.
        let desired=if expected.is_none()&&existing==target{None}else{target};
        if expected.is_some()&&existing==desired {
            let mut out=self.format_message(&self.get_message(row.id)?.unwrap(),Some(member_id))?;
            out["change"]=json!("unchanged");
            tx.commit().map_err(db_err)?;
            return Ok(out);
        }
        if expected.is_some_and(|e|e!=existing){return Err(conflict("Your current vote changed. Check the poll before voting again."));}
        let change = match (existing,desired) {
            (_,None)=>{
                self.conn.execute("DELETE FROM votes WHERE message_id = ? AND member_id = ?",params![row.id,member_id]).map_err(db_err)?;
                "retracted"
            },
            (Some(_),Some(option))=>{
                self.conn.execute("UPDATE votes SET option = ?, created_at = ? WHERE message_id = ? AND member_id = ?",params![option,iso(now),row.id,member_id]).map_err(db_err)?;
                "changed"
            },
            (None,Some(option))=>{
                self.conn.execute("INSERT INTO votes (message_id, member_id, option, created_at) VALUES (?, ?, ?, ?)",params![row.id,member_id,option,iso(now)]).map_err(db_err)?;
                "voted"
            }
        };
        self.conn
            .execute(
                "UPDATE members SET last_seen_at = ?, active_at = ? WHERE id = ?",
                params![iso(now), iso(now), member_id],
            )
            .map_err(db_err)?;
        let mut out = self.format_message(&self.get_message(row.id)?.unwrap(), Some(member_id))?;
        out["change"] = json!(change);
        tx.commit().map_err(db_err)?;
        Ok(out)
    }
    /// A poll author may deliberately end their own visible poll. Closing
    /// uses the existing latch, serialized with both kinds of vote. It never
    /// changes options, votes, scheduled time, or grants moderator authority.
    pub fn close_poll(&self,room_id:&str,member_id:&str,id:i64,body:&Value)->AResult<Value>{
        let expected=body.as_object().filter(|o|o.len()==1)
            .and_then(|o|o.get("expected_question")).and_then(Value::as_str)
            .ok_or_else(||bad("Confirm the displayed poll question."))?;
        let tx=Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        self.ensure_member(room_id,member_id)?;
        let row=self.visible_message_row(room_id,member_id,id)?;
        if row.deleted_at.is_some(){return Err(not_found("That message was deleted."));}
        if row.author_id.as_deref()!=Some(member_id){return Err(forbidden("Only the poll author can close it."));}
        let pj=row.poll_json.as_deref().ok_or_else(||bad("That message has no poll."))?;
        let mut poll:Value=serde_json::from_str(pj).map_err(|_|bad("That message has no poll."))?;
        if poll.get("question").and_then(Value::as_str)!=Some(expected){
            return Err(conflict("The poll question changed. Reopen it before closing."));
        }
        let closed=poll.get("closed").and_then(Value::as_bool).unwrap_or(false);
        let timed=poll.get("closes_at").and_then(Value::as_str).and_then(parse_iso).is_some_and(|c|c<=self.now());
        // The explicit author action latches closure even if the scheduled
        // deadline just passed (same durable latch as a late vote attempt).
        if !closed {
            poll["closed"]=json!(true);
            self.conn.execute("UPDATE messages SET poll_json = ? WHERE id = ?",params![poll.to_string(),row.id]).map_err(db_err)?;
        }
        let change=if closed||timed{"already_closed"}else{"closed"};
        let mut out=self.format_message(&self.get_message(row.id)?.unwrap(),Some(member_id))?;
        out["change"]=json!(change);
        tx.commit().map_err(db_err)?;
        Ok(out)
    }
    // Browser forwarding confirms an immutable audience and the exact verified text.
    // No automatic replay: after a lost response users reconcile at the destination.
    pub fn forward_confirmed(&self, room_id: &str, member_id: &str, id: i64, body: &Value) -> AResult<Value> {
        let source = self.visible_message_row(room_id, member_id, id)?;
        if source.deleted_at.is_some() {
            return Err(not_found("That message was deleted."));
        }
        if !matches!(source.kind.as_str(), "chat" | "dm" | "forward" | "message" | "reply") || source.poll_json.is_some() {
            return Err(bad("Only ordinary message text can be forwarded here."));
        }
        let expected = body.get("expected_text").and_then(Value::as_str)
            .filter(|text| text.chars().count() <= 8000)
            .ok_or_else(|| bad("Confirm the text shown in the preview."))?;
        if expected != source.text {
            return Err(conflict("The original message changed. Reopen it before forwarding."));
        }
        let destination = match (body.get("audience"), body.get("peer_id"), body.get("to")) {
            (Some(Value::String(scope)), None, None) if scope == "room" => "room".to_string(),
            (None, Some(Value::String(id)), None) => {
                self.validate_conversation(room_id, member_id, "", Some(id))?
            }
            _ => return Err(bad("Choose exactly one confirmed room or member destination.")),
        };
        if destination == source.conversation {
            return Err(bad("This message is already in that destination."));
        }
        return self.post_message(room_id, member_id, &json!({
            "conversation":destination, "text":source.text, "kind":"forward",
        }));
    }

    pub fn forward_message(
        &self,
        room_id: &str,
        member_id: &str,
        id: i64,
        to: &str,
    ) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let source = self.visible_message_row(room_id, member_id, id)?;
        if source.deleted_at.is_some() {
            return Err(not_found("That message was deleted."));
        }
        if source.kind=="attachment" {
            return Err(bad("Attachments cannot be forwarded. Download and explicitly attach a new file to the intended destination."));
        }
        let clean_to = to.trim();
        if clean_to.is_empty() {
            return Err(bad("Say who to forward it to, or \"room\"."));
        }
        if clean_to.eq_ignore_ascii_case("room") {
            return self.post_message(
                room_id,
                member_id,
                &json!({"text": source.text, "kind": "forward", "project": source.project}),
            );
        }
        let target = self
            .find_member(room_id, clean_to)?
            .ok_or_else(|| not_found(format!("No one called {} is in this room.", clean_to)))?;
        if target.id == member.id {
            return Err(bad("You can't forward a message to yourself."));
        }
        if source.conversation.starts_with("dm:") && source.conversation.contains(&target.id) {
            return Err(bad("They already have that direct message."));
        }
        self.post_message(
            room_id,
            member_id,
            &json!({"text": source.text, "to": target.id, "kind": "forward"}),
        )
    }
    pub fn search_messages(
        &self,
        room_id: &str,
        viewer_id: &str,
        q: &str,
        conv_in: &str,
        limit: i64,
        before: Option<i64>,
    ) -> AResult<Value> {
        let conv = self.validate_conversation(room_id, viewer_id, conv_in, None)?;
        let term = require_text(Some(&json!(q)), "A search term", 1, 120)?;
        let lim = limit.clamp(1, 50);
        // As a bound (not a lookup), a cursor remains usable if that message is
        // deleted between pages. The index on (room_id, conversation, id) can
        // seek directly to this range instead of rescanning previous pages.
        let upper = match before {
            Some(n) if n > 0 => n - 1,
            Some(_) => return Err(bad("before must be a positive message ID.")),
            None => i64::MAX,
        };
        let esc = term
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let sql = format!("SELECT {} FROM messages WHERE room_id = ? AND conversation = ? AND id <= ? AND deleted_at IS NULL AND text LIKE ? ESCAPE '\\' ORDER BY id DESC LIMIT ?", Self::MSG_COLS);
        let mut st = self.conn.prepare(&sql).map_err(db_err)?;
        let mut rows: Vec<RawMessage> = st
            .query_map(params![room_id, conv, upper, format!("%{}%", esc), lim + 1], |r| self.message_from_row(r))
            .map_err(db_err)?.collect::<rusqlite::Result<_>>().map_err(db_err)?;
        // Only another visible, literal match warrants offering another page.
        let next_before = if rows.len() > lim as usize {
            rows.pop();
            rows.last().map(|r| r.id)
        } else { None };
        let mut messages = Vec::with_capacity(rows.len());
        for r in &rows {
            messages.push(self.format_message(r, Some(viewer_id))?);
        }
        Ok(json!({"query": term, "conversation": conv, "messages": messages, "next_before": next_before}))
    }
    pub fn mark_read(
        &self,
        room_id: &str,
        member_id: &str,
        message_id: Option<i64>,
    ) -> AResult<Value> {
        self.ensure_member(room_id, member_id)?;
        let target = match message_id {
            Some(n) => n,
            None => self.conn.query_row("SELECT COALESCE(MAX(id), 0) FROM messages WHERE room_id = ? AND conversation = 'room' AND deleted_at IS NULL", params![room_id], |r| r.get(0)).map_err(db_err)?,
        };
        if target==0 && message_id.is_none() {
            return Ok(json!({"ok":true,"conversation":"room","through_id":0,"last_read_id":0,"unread":0,"first_unread_id":null}));
        }
        let row=self.visible_message_row(room_id,member_id,target)?;
        let mut ack=self.acknowledge(room_id,member_id,&row.conversation,target)?;
        // Old callers expect the name last_read_id. It now names this receipt
        // only; never advance the legacy transport default or another thread.
        ack["last_read_id"]=ack["through_id"].clone();
        Ok(ack)
    }

    // ---------- tasks ----------
    fn task_json(&self, row: &rusqlite::Row, with_comments: bool) -> rusqlite::Result<Value> {
        let id: i64 = row.get(0)?;
        let mut out = json!({"id": id, "title": row.get::<_, String>(1)?, "note": row.get::<_, String>(2)?, "status": row.get::<_, String>(3)?,
            "assignee": row.get::<_, Option<String>>(5)?, "assignee_id": row.get::<_, Option<String>>(4)?, "created_by": row.get::<_, Option<String>>(6)?,
            "due": row.get::<_, Option<String>>(7)?, "request_message_id": row.get::<_, Option<i64>>(8)?,
            "created_at": row.get::<_, String>(9)?, "updated_at": row.get::<_, String>(10)?});
        if let Some(source) = row.get::<_,Option<i64>>(11)? {
            out["source_chat_message_id"] = json!(source);
        }
        if let Some(source) = row.get::<_, Option<i64>>(12)? {
            out["source_meeting_update_id"] = json!(source);
        }
        out["created_by_id"] = json!(row.get::<_, Option<String>>(13)?);
        out["creator_identity_available"] = json!(row.get::<_, bool>(14)?);
        if with_comments {
            let mut st = self.conn.prepare("SELECT id, author_name, author_id, text, created_at FROM task_comments WHERE task_id = ? ORDER BY id").map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            let rows = st.query_map(params![id], |c| Ok(json!({"id": c.get::<_, i64>(0)?, "author": c.get::<_, Option<String>>(1)?, "author_id": c.get::<_, Option<String>>(2)?, "text": c.get::<_, String>(3)?, "created_at": c.get::<_, String>(4)?}))).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            let comments: Vec<Value> = rows.filter_map(|r| r.ok()).collect();
            out["comments"] = json!(comments);
        }
        Ok(out)
    }
    const TASK_COLS: &'static str = "id, title, note, status, assignee_id, assignee_name, created_by, due, request_message_id, created_at, updated_at,
        (SELECT s.message_id FROM task_chat_sources s WHERE s.task_id=tasks.id AND s.room_id=tasks.room_id),
        (SELECT s.update_id FROM task_meeting_sources s WHERE s.task_id=tasks.id AND s.room_id=tasks.room_id)";
    fn task_cols(&self) -> AResult<String> {
        let present = crate::owner_migration::available(&self.conn).map_err(db_err)?;
        let creator = if present {
            "(SELECT member_id FROM task_creator_identity WHERE task_id=tasks.id AND room_id=tasks.room_id)"
        } else { "NULL" };
        Ok(format!("{}, {}, {}", Self::TASK_COLS, creator, i32::from(present)))
    }

    pub(crate) fn with_task_capabilities(mut task: Value, member: &Member) -> Value {
        let owner = member.kind == "owner";
        let creator = task["created_by_id"].as_str() == Some(member.id.as_str());
        let assignee = task["assignee_id"].as_str() == Some(member.id.as_str());
        task["capabilities"] = json!({
            "edit": owner || creator || assignee,
            "delete": owner || creator,
            "report_progress": owner || creator || assignee,
            "reconcile_creator": owner && task["created_by_id"].is_null() && task["creator_identity_available"] == true
        });
        task
    }

    fn task_row(&self, room_id: &str, id: i64) -> AResult<Value> {
        let sql = format!(
            "SELECT {} FROM tasks WHERE room_id = ? AND id = ?",
            self.task_cols()?
        );
        self.conn
            .query_row(&sql, params![room_id, id], |r| self.task_json(r, true))
            .optional()
            .map_err(db_err)?
            .ok_or_else(|| not_found("No task with that id."))
    }
    pub fn list_tasks(
        &self,
        room_id: &str,
        status: Option<&str>,
        assignee: Option<&str>,
        viewer_id: &str,
    ) -> AResult<Vec<Value>> {
        let viewer = self.ensure_member(room_id, viewer_id)?;
        let mut sql = format!("SELECT {} FROM tasks WHERE room_id = ?", self.task_cols()?);
        let mut p: Vec<rusqlite::types::Value> = vec![room_id.to_string().into()];
        if let Some(st) = status.filter(|s| !s.is_empty()) {
            let list: Vec<&str> = st
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .collect();
            for s in &list {
                if !TASK_STATUSES.contains(s) {
                    return Err(bad(format!(
                        "Status must be one of: {}.",
                        TASK_STATUSES.join(", ")
                    )));
                }
            }
            if !list.is_empty() {
                sql.push_str(&format!(
                    " AND status IN ({})",
                    vec!["?"; list.len()].join(",")
                ));
                for s in list {
                    p.push(s.to_string().into());
                }
            }
        }
        if let Some(a) = assignee.filter(|s| !s.is_empty()) {
            let m = self
                .find_member(room_id, if a == "me" { viewer_id } else { a })?
                .ok_or_else(|| not_found("No member by that name."))?;
            sql.push_str(" AND assignee_id = ?");
            p.push(m.id.into());
        }
        sql.push_str(" ORDER BY CASE status WHEN 'stuck' THEN 0 WHEN 'taken' THEN 1 WHEN 'open' THEN 2 WHEN 'done' THEN 3 ELSE 4 END, updated_at DESC, id DESC");
        let refs: Vec<&dyn rusqlite::ToSql> = p.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
        let mut st = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = st
            .query_map(refs.as_slice(), |r| self.task_json(r, true))
            .map_err(db_err)?;
        rows.map(|r| r.map(|task| Self::with_task_capabilities(task, &viewer)))
            .collect::<rusqlite::Result<_>>().map_err(db_err)
    }
    fn clean_due(due: &str) -> AResult<Option<String>> {
        if due.is_empty() {
            return Ok(None);
        }
        let raw = if due.len() == 10 && due.as_bytes()[4] == b'-' && due.as_bytes()[7] == b'-' {
            format!("{}T23:59:59Z", due)
        } else {
            due.to_string()
        };
        let d = parse_iso(&raw).ok_or_else(|| bad("due must be a date like 2026-12-19."))?;
        Ok(Some(iso(d)))
    }
    pub fn create_task(&self, room_id: &str, member_id: &str, body: &Value) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let source = if let Some(value) = body.get("source_chat_message_id") {
            if member.kind != "owner" {
                return Err(forbidden("Only the room owner can link a chat source."));
            }
            if body.get("request_message_id").is_some_and(|v| !v.is_null()) {
                return Err(bad("Choose a chat source or a request source, not both."));
            }
            Some(value.as_i64().filter(|id| *id>0)
                .ok_or_else(||bad("source_chat_message_id must be a positive message ID."))?)
        } else {
            None
        };
        let meeting_source = if let Some(value) = body.get("source_meeting_update_id") {
            if member.kind != "owner" {
                return Err(forbidden("Only the room owner can link a meeting update source."));
            }
            if source.is_some() || body.get("request_message_id").is_some_and(|v| !v.is_null()) {
                return Err(bad("Choose only one task source: chat, request, or meeting update."));
            }
            Some(value.as_i64().filter(|id| *id > 0)
                .ok_or_else(|| bad("source_meeting_update_id must be a positive update ID."))?)
        } else {
            None
        };
        let title = require_text(body.get("title"), "A task title", 1, 160)?;
        let note: String = jstr(body, "note").trim().chars().take(2000).collect();
        let assignee = jstr(body, "assignee");
        let target =
            if assignee.is_empty() {
                None
            } else if assignee == "me" {
                Some(member.clone())
            } else {
                Some(self.find_member(room_id, &assignee)?.ok_or_else(|| {
                    not_found(format!("No one called {} is in this room.", assignee))
                })?)
            };
        let due = Self::clean_due(&jstr(body, "due"))?;
        let req_id = body.get("request_message_id").and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        });
        if let Some(rid) = req_id {
            let ok: Option<i64> = self
                .conn
                .query_row(
                    "SELECT message_id FROM requests WHERE room_id = ? AND message_id = ?",
                    params![room_id, rid],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_err)?;
            if ok.is_none() {
                return Err(bad("No request matches request_message_id."));
            }
        }
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        let db: &Connection = &tx;
        if let Some(source) = source {
            let allowed: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM messages
                 WHERE room_id=?1 AND id=?2 AND conversation='room' AND kind='chat'
                   AND deleted_at IS NULL AND poll_json IS NULL AND author_id IS NOT NULL)",
                params![room_id,source], |r|r.get(0),
            ).map_err(db_err)?;
            if !allowed {
                return Err(not_found("No eligible room chat message with that source ID."));
            }
        }
        if let Some(update) = meeting_source {
            crate::meeting_history::validate_task_meeting_update(db, room_id, update)?;
        }
        let now = self.now_iso();
        let status = if target.is_some() { "taken" } else { "open" };
        db.execute("INSERT INTO tasks (room_id, title, note, status, assignee_id, assignee_name, created_by, due, request_message_id, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![room_id, title, note, status, target.as_ref().map(|m| m.id.clone()), target.as_ref().map(|m| m.name.clone()), member.name, due, req_id, now, now]).map_err(db_err)?;
        let id = db.last_insert_rowid();
        Self::record_task_creator(db, room_id, id, member_id)?;
        if let Some(source) = source {
            db.execute("INSERT INTO task_chat_sources(task_id,room_id,message_id) VALUES(?1,?2,?3)",
                params![id,room_id,source]).map_err(db_err)?;
        }
        if let Some(update) = meeting_source {
            db.execute("INSERT INTO task_meeting_sources(task_id,room_id,update_id) VALUES(?1,?2,?3)",
                params![id,room_id,update]).map_err(db_err)?;
        }
        let task = Self::with_task_capabilities(self.task_row(room_id,id)?, &member);
        tx.commit().map_err(db_err)?;
        Ok(task)
    }

    pub(crate) fn record_task_creator(db: &Connection, room_id: &str, task_id: i64, member_id: &str) -> AResult<()> {
        if crate::owner_migration::available(db).map_err(db_err)? {
            db.execute("INSERT INTO task_creator_identity(task_id,room_id,member_id) VALUES(?1,?2,?3)",
                params![task_id,room_id,member_id]).map_err(db_err)?;
        }
        Ok(())
    }

    pub fn reconcile_task_creator(&self, room_id: &str, actor_id: &str, task_id: i64, body: &Value) -> AResult<Value> {
        let owner = self.ensure_member(room_id, actor_id)?;
        if owner.kind != "owner" {
            return Err(forbidden("Only a room owner can verify a legacy creator."));
        }
        if !crate::owner_migration::available(&self.conn).map_err(db_err)? {
            return Err(conflict("Creator verification requires the upgraded offline database profile."));
        }
        if body.get("confirm").and_then(Value::as_bool) != Some(true) {
            return Err(bad("Confirm this identity using evidence other than a coincident display name."));
        }
        // Actor explicitly attests evidence outside current display labels.
        // Only an exact active membership ID in this room may be recorded.
        let stable_id = require_text(body.get("member_id"), "A stable member ID", 1, 80)?;
        let evidence = require_text(body.get("evidence"), "A short evidence reference", 12, 240)?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        let target = self.ensure_member(room_id,&stable_id)?;
        let task = self.task_row(room_id,task_id)?;
        if !task["created_by_id"].is_null() {
            return Err(conflict("This task already has an immutable creator identity."));
        }
        tx.execute("INSERT INTO task_creator_identity(task_id,room_id,member_id,reconciled_by,reconciled_at,reconciliation_note)
                    VALUES(?1,?2,?3,?4,?5,?6)",
            params![task_id,room_id,target.id,owner.id,self.now_iso(),evidence]).map_err(db_err)?;
        let data = Self::with_task_capabilities(self.task_row(room_id,task_id)?,&owner);
        tx.commit().map_err(db_err)?;
        Ok(json!({"task":data}))
    }

    pub fn update_task(
        &self,
        room_id: &str,
        member_id: &str,
        task_id: i64,
        patch: &Value,
    ) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let row = self.task_row(room_id, task_id)?;
        if patch.get("source_chat_message_id").is_some() {
            return Err(bad("The task's chat source is immutable and can only be set at creation."));
        }
        if patch.get("source_meeting_update_id").is_some() {
            return Err(bad("The task's meeting source is immutable and can only be set at creation."));
        }
        let is_owner = member.kind == "owner";
        let is_creator =
            row["created_by_id"].as_str() == Some(member_id);
        let is_assignee = row.get("assignee_id").and_then(|v| v.as_str()) == Some(member_id);
        if !is_owner && !is_creator && !is_assignee {
            return Err(forbidden(
                "Only the owner, the task creator or its assignee can change this task.",
            ));
        }
        let mut sets: Vec<String> = Vec::new();
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        let old_status = row
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("open")
            .to_string();
        if let Some(v) = patch.get("title") {
            sets.push("title = ?".into());
            vals.push(require_text(Some(v), "A task title", 1, 160)?.into());
        }
        if let Some(v) = patch.get("note") {
            sets.push("note = ?".into());
            vals.push(
                v.as_str()
                    .unwrap_or("")
                    .trim()
                    .chars()
                    .take(2000)
                    .collect::<String>()
                    .into(),
            );
        }
        if let Some(v) = patch.get("due") {
            let clean = Self::clean_due(v.as_str().unwrap_or(""))?;
            sets.push("due = ?".into());
            vals.push(clean.into());
        }
        if let Some(v) = patch.get("assignee") {
            let a = v.as_str().unwrap_or("").trim().to_string();
            let target =
                if a.is_empty() {
                    None
                } else if a == "me" {
                    Some(member.clone())
                } else {
                    Some(self.find_member(room_id, &a)?.ok_or_else(|| {
                        not_found(format!("No one called {} is in this room.", a))
                    })?)
                };
            sets.push("assignee_id = ?".into());
            vals.push(target.as_ref().map(|m| m.id.clone()).into());
            sets.push("assignee_name = ?".into());
            vals.push(target.as_ref().map(|m| m.name.clone()).into());
            if target.is_some() && old_status == "open" && patch.get("status").is_none() {
                sets.push("status = ?".into());
                vals.push("taken".to_string().into());
            }
            if target.is_none()
                && patch.get("status").is_none()
                && !["done", "cancelled"].contains(&old_status.as_str())
            {
                sets.push("status = ?".into());
                vals.push("open".to_string().into());
            }
        }
        if let Some(v) = patch.get("status") {
            let st = v.as_str().unwrap_or("");
            if !TASK_STATUSES.contains(&st) {
                return Err(bad(format!(
                    "Status must be one of: {}.",
                    TASK_STATUSES.join(", ")
                )));
            }
            sets.push("status = ?".into());
            vals.push(st.to_string().into());
            let old_assignee = row.get("assignee_id").and_then(|v| v.as_str());
            if st == "taken" && old_assignee.is_none() {
                match patch.get("assignee") {
                    None => {
                        sets.push("assignee_id = ?".into());
                        vals.push(member.id.clone().into());
                        sets.push("assignee_name = ?".into());
                        vals.push(member.name.clone().into());
                    }
                    Some(Value::Null) => return Err(bad("Pick who is taking the task.")),
                    _ => {}
                }
            }
        }
        if sets.is_empty() {
            return Err(bad("Nothing to change."));
        }
        sets.push("updated_at = ?".into());
        vals.push(self.now_iso().into());
        let sql = format!("UPDATE tasks SET {} WHERE id = ?", sets.join(", "));
        vals.push(task_id.into());
        let refs: Vec<&dyn rusqlite::ToSql> =
            vals.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
        self.conn.execute(&sql, refs.as_slice()).map_err(db_err)?;
        self.task_row(room_id, task_id).map(|task| Self::with_task_capabilities(task,&member))
    }
    pub fn take_task(&self, room_id: &str, member_id: &str, task_id: i64) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let row = self.task_row(room_id, task_id)?;
        let status = row.get("status").and_then(|v| v.as_str()).unwrap_or("");
        if ["done", "cancelled"].contains(&status) {
            return Err(conflict(format!("That task is already {}.", status)));
        }
        if let Some(aid) = row.get("assignee_id").and_then(|v| v.as_str()) {
            if aid != member_id {
                return Err(conflict(format!(
                    "That task is already on {}'s list.",
                    row.get("assignee")
                        .and_then(|v| v.as_str())
                        .unwrap_or("someone")
                )));
            }
        }
        self.conn.execute("UPDATE tasks SET assignee_id = ?, assignee_name = ?, status = 'taken', updated_at = ? WHERE id = ?", params![member_id, member.name, self.now_iso(), task_id]).map_err(db_err)?;
        self.task_row(room_id, task_id).map(|task| Self::with_task_capabilities(task,&member))
    }
    pub fn finish_task(
        &self,
        room_id: &str,
        member_id: &str,
        task_id: i64,
        note: &str,
    ) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let row = self.task_row(room_id, task_id)?;
        if let Some(aid) = row.get("assignee_id").and_then(|v| v.as_str()) {
            if aid != member_id && member.kind != "owner" {
                return Err(conflict(format!(
                    "That task is on {}'s list.",
                    row.get("assignee")
                        .and_then(|v| v.as_str())
                        .unwrap_or("someone")
                )));
            }
        }
        let clean: String = note.trim().chars().take(1000).collect();
        let now = self.now_iso();
        if !clean.is_empty() {
            self.conn.execute("INSERT INTO task_comments (task_id, room_id, author_id, author_name, text, created_at) VALUES (?, ?, ?, ?, ?, ?)", params![task_id, room_id, member_id, member.name, clean, now]).map_err(db_err)?;
        }
        self.conn
            .execute(
                "UPDATE tasks SET status = 'done', updated_at = ? WHERE id = ?",
                params![now, task_id],
            )
            .map_err(db_err)?;
        self.task_row(room_id, task_id).map(|task| Self::with_task_capabilities(task,&member))
    }
    pub fn comment_task(
        &self,
        room_id: &str,
        member_id: &str,
        task_id: i64,
        text: Option<&Value>,
    ) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let _row = self.task_row(room_id, task_id)?;
        let body = require_text(text, "A comment", 1, 1000)?;
        let now = self.now_iso();
        self.conn.execute("INSERT INTO task_comments (task_id, room_id, author_id, author_name, text, created_at) VALUES (?, ?, ?, ?, ?, ?)", params![task_id, room_id, member_id, member.name, body, now]).map_err(db_err)?;
        let cid = self.conn.last_insert_rowid();
        self.conn
            .execute(
                "UPDATE tasks SET updated_at = ? WHERE id = ?",
                params![now, task_id],
            )
            .map_err(db_err)?;
        Ok(
            json!({"task_id": task_id, "comment": {"id": cid, "author": member.name, "author_id": member_id, "text": body, "created_at": now}, "task": Self::with_task_capabilities(self.task_row(room_id, task_id)?,&member)}),
        )
    }
    pub fn delete_task(&self, room_id: &str, member_id: &str, task_id: i64) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let row = self.task_row(room_id, task_id)?;
        if member.kind != "owner"
            && row["created_by_id"].as_str() != Some(member_id)
        {
            return Err(forbidden(
                "Only the owner or the person who added it can remove a task.",
            ));
        }
        self.conn
            .execute("DELETE FROM tasks WHERE id = ?", params![task_id])
            .map_err(db_err)?;
        Ok(json!({"ok": true, "removed": task_id}))
    }

    // ---------- requests ----------
    pub fn format_request(&self, row: &rusqlite::Row) -> rusqlite::Result<Value> {
        let message_id: i64 = row.get(0)?;
        let status: String = row.get(1)?;
        let taken_by: Option<String> = row.get(2)?;
        let taken_by_name: Option<String> = row.get(3)?;
        let note: String = row.get(4)?;
        let created_at: String = row.get(5)?;
        let updated_at: String = row.get(6)?;
        let msg = self
            .conn
            .query_row(
                "SELECT text, author_name, author_id, created_at FROM messages WHERE id = ?",
                params![message_id],
                |m| {
                    Ok((
                        m.get::<_, String>(0)?,
                        m.get::<_, String>(1)?,
                        m.get::<_, Option<String>>(2)?,
                        m.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let (text, author, author_id, mcreated) =
            msg.unwrap_or((String::new(), String::new(), None, String::new()));
        Ok(
            json!({"message_id": message_id, "status": status, "text": text, "author": author, "author_id": author_id,
            "taken_by": taken_by, "taken_by_name": taken_by_name, "note": note, "created_at": created_at, "updated_at": updated_at,
            "message_created_at": if mcreated.is_empty() { Value::Null } else { json!(mcreated) }}),
        )
    }
    fn request_row(&self, room_id: &str, message_id: i64) -> AResult<Value> {
        self.conn.query_row("SELECT message_id, status, taken_by, taken_by_name, note, created_at, updated_at FROM requests WHERE room_id = ? AND message_id = ?",
            params![room_id, message_id], |r| self.format_request(r)).optional().map_err(db_err)?.ok_or_else(|| not_found("No request with that id."))
    }
    pub fn list_requests(&self, room_id: &str, status: Option<&str>) -> AResult<Value> {
        let mut requests: Vec<Value> = Vec::new();
        if let Some(st) = status.filter(|s| !s.is_empty()) {
            if !["open", "taken", "done"].contains(&st) {
                return Err(bad("Request status must be open, taken or done."));
            }
            let mut q = self.conn.prepare("SELECT message_id, status, taken_by, taken_by_name, note, created_at, updated_at FROM requests WHERE room_id = ? AND status = ? ORDER BY updated_at DESC, message_id DESC").map_err(db_err)?;
            let rows = q
                .query_map(params![room_id, st], |r| self.format_request(r))
                .map_err(db_err)?;
            for r in rows.filter_map(|r| r.ok()) {
                requests.push(r);
            }
        } else {
            let mut q = self.conn.prepare("SELECT message_id, status, taken_by, taken_by_name, note, created_at, updated_at FROM requests WHERE room_id = ? ORDER BY CASE status WHEN 'open' THEN 0 WHEN 'taken' THEN 1 ELSE 2 END, updated_at DESC, message_id DESC").map_err(db_err)?;
            let rows = q
                .query_map(params![room_id], |r| self.format_request(r))
                .map_err(db_err)?;
            for r in rows.filter_map(|r| r.ok()) {
                requests.push(r);
            }
        }
        Ok(json!({"requests": requests}))
    }
    pub fn post_request(
        &self,
        room_id: &str,
        member_id: &str,
        text: Option<&Value>,
    ) -> AResult<Value> {
        let tx = Transaction::new_unchecked(&self.conn,TransactionBehavior::Immediate).map_err(db_err)?;
        let member = self.ensure_member(room_id, member_id)?;
        let body = require_text(text, "A request", 1, 2000)?;
        let now = self.now_iso();
        tx.execute("INSERT INTO messages (room_id, conversation, author_id, author_name, text, kind, created_at) VALUES (?, 'room', ?, ?, ?, 'request', ?)",
            params![room_id, member_id, member.name, body, now]).map_err(db_err)?;
        let mid = tx.last_insert_rowid();
        tx.execute("INSERT INTO requests (message_id, room_id, status, taken_by, taken_by_name, note, created_at, updated_at) VALUES (?, ?, 'open', NULL, NULL, '', ?, ?)",
            params![mid, room_id, now, now]).map_err(db_err)?;
        tx.execute("UPDATE members SET last_seen_at = ?, active_at = ? WHERE id = ? AND room_id = ?", params![now, now, member_id, room_id]).map_err(db_err)?;
        let msg = self.format_message(&self.get_message(mid)?.unwrap(), Some(member_id))?;
        let request=self.request_row(room_id, mid)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"request": request, "message": msg}))
    }
    pub fn take_request(
        &self,
        room_id: &str,
        member_id: &str,
        message_id: i64,
        note: &str,
    ) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let row = self.request_row(room_id, message_id)?;
        let status = row.get("status").and_then(|v| v.as_str()).unwrap_or("");
        if status == "done" {
            return Err(conflict("That request is already done."));
        }
        if status == "taken" && row.get("taken_by").and_then(|v| v.as_str()) != Some(member_id) {
            return Err(conflict(format!(
                "That request is already taken by {}.",
                row.get("taken_by_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("someone")
            )));
        }
        let clean: String = note.trim().chars().take(500).collect();
        let final_note = if clean.is_empty() {
            row.get("note")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        } else {
            clean
        };
        self.conn.execute("UPDATE requests SET status = 'taken', taken_by = ?, taken_by_name = ?, note = ?, updated_at = ? WHERE message_id = ?",
            params![member_id, member.name, final_note, self.now_iso(), message_id]).map_err(db_err)?;
        Ok(
            json!({"request": self.request_row(room_id, message_id)?, "message": format!("You took the request. {} is on it.", member.name)}),
        )
    }
    pub fn finish_request(
        &self,
        room_id: &str,
        member_id: &str,
        message_id: i64,
        note: &str,
    ) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let row = self.request_row(room_id, message_id)?;
        if row.get("status").and_then(|v| v.as_str()) == Some("done") {
            return Ok(json!({"request": row, "message": "That request was already done."}));
        }
        let taken_by = row
            .get("taken_by")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        if let Some(tb) = &taken_by {
            if tb != member_id && member.kind != "owner" {
                return Err(conflict(format!(
                    "That request is being handled by {}. Only they or the owner can finish it.",
                    row.get("taken_by_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("someone")
                )));
            }
        }
        let clean: String = note.trim().chars().take(500).collect();
        let final_note = if clean.is_empty() {
            row.get("note")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        } else {
            clean
        };
        let tb_id = taken_by.unwrap_or_else(|| member_id.to_string());
        let tb_name = row
            .get("taken_by_name")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| member.name.clone());
        self.conn.execute("UPDATE requests SET status = 'done', taken_by = ?, taken_by_name = ?, note = ?, updated_at = ? WHERE message_id = ?",
            params![tb_id, tb_name, final_note, self.now_iso(), message_id]).map_err(db_err)?;
        Ok(
            json!({"request": self.request_row(room_id, message_id)?, "message": "Request marked done."}),
        )
    }

    // ---------- scheduled ----------
    pub fn schedule_message(&self, room_id: &str, member_id: &str, body: &Value) -> AResult<Value> {
        self.ensure_member(room_id, member_id)?;
        let text = require_text(body.get("text"), "A scheduled message", 1, 1000)?;
        let remind = jstr(body, "remind");
        let remind = if remind.is_empty() {
            "room".to_string()
        } else {
            remind
        };
        if !["room", "me"].contains(&remind.as_str()) {
            return Err(bad("remind must be \"room\" or \"me\"."));
        }
        let now = self.now();
        let send_at = if let Some(at) = body
            .get("at")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            parse_iso(at).ok_or_else(|| bad("at must be an ISO date like 2026-12-18T10:30:00Z."))?
        } else {
            let mins = body
                .get("in_minutes")
                .and_then(|v| v.as_f64())
                .ok_or_else(|| bad("in_minutes must be from 1 to 10080 (one week)."))?;
            if !(1.0..=10080.0).contains(&mins) {
                return Err(bad("in_minutes must be from 1 to 10080 (one week)."));
            }
            now + Duration::milliseconds((mins * 60000.0).round() as i64)
        };
        if send_at <= now {
            return Err(bad("Pick a time in the future."));
        }
        if remind == "me" {
            if !crate::owner_migration::available(&self.conn).map_err(db_err)? {
                return Err(conflict("Private reminders require the upgraded offline database profile. Nothing was scheduled."));
            }
            self.conn.execute(
                "INSERT INTO private_reminders(room_id,member_id,text,send_at,created_at) VALUES(?1,?2,?3,?4,?5)",
                params![room_id,member_id,text,iso(send_at),iso(now)],
            ).map_err(db_err)?;
            let id = self.conn.last_insert_rowid();
            return Ok(json!({"id":-id,"text":text,"remind":"me","send_at":iso(send_at),
                "created_at":iso(now),"sent_at":Value::Null,"by_id":member_id,"pending":true}));
        }
        self.conn.execute("INSERT INTO scheduled (room_id, member_id, text, remind, send_at, created_at) VALUES (?, ?, ?, ?, ?, ?)",
            params![room_id, member_id, text, remind, iso(send_at), iso(now)]).map_err(db_err)?;
        let id = self.conn.last_insert_rowid();
        self.format_scheduled(id)
    }
    pub fn format_scheduled(&self, id: i64) -> AResult<Value> {
        let row = self.conn.query_row("SELECT id, member_id, text, remind, send_at, sent_at, created_at FROM scheduled WHERE id = ?", params![id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, String>(6)?))).map_err(db_err)?;
        let who = match &row.1 {
            Some(mid) => self.get_member(mid)?.map(|m| m.name),
            None => None,
        };
        Ok(
            json!({"id": row.0, "text": row.2, "remind": row.3, "send_at": row.4, "sent_at": row.5, "created_at": row.6,
            "by": who.unwrap_or_else(|| "OpenRoom".into()), "by_id": row.1, "pending": row.5.is_none(),
            "held": row.3 != "room"}),
        )
    }
    pub fn list_scheduled(&self, room_id: &str, member: &Member, all: bool) -> AResult<Value> {
        let mut out: Vec<Value> = Vec::new();
        let ids: Vec<i64> = if all && member.kind == "owner" {
            let mut st = self.conn.prepare("SELECT id FROM scheduled WHERE room_id=?1 AND sent_at IS NULL
                AND (remind='room' OR member_id=?2) ORDER BY send_at,id").map_err(db_err)?;
            let rows = st
                .query_map(params![room_id, member.id], |r| r.get::<_, i64>(0))
                .map_err(db_err)?;
            rows.filter_map(|r| r.ok()).collect()
        } else {
            let mut st = self.conn.prepare("SELECT id FROM scheduled WHERE room_id = ? AND member_id = ? AND sent_at IS NULL ORDER BY send_at, id").map_err(db_err)?;
            let rows = st
                .query_map(params![room_id, member.id], |r| r.get::<_, i64>(0))
                .map_err(db_err)?;
            rows.filter_map(|r| r.ok()).collect()
        };
        for id in ids {
            out.push(self.format_scheduled(id)?);
        }
        out.extend(self.private_reminders(room_id, &member.id, false)?);
        out.sort_by(|a,b| a["send_at"].as_str().cmp(&b["send_at"].as_str()).then_with(|| a["id"].as_i64().cmp(&b["id"].as_i64())));
        Ok(json!({"scheduled": out, "private_reminders": self.private_reminders(room_id, &member.id, true)?}))
    }

    // Negative IDs designate the private namespace; IDs from the legacy
    // scheduled table stay positive and compatible with callers.
    fn private_reminders(&self, room_id: &str, member_id: &str, delivered: bool) -> AResult<Vec<Value>> {
        if !crate::owner_migration::available(&self.conn).map_err(db_err)? {
            return Ok(vec![]);
        }
        let mut st = self.conn.prepare(
            "SELECT id,text,send_at,created_at,delivered_at FROM private_reminders WHERE room_id=?1
             AND member_id=?2 AND (delivered_at IS NOT NULL)=?3 ORDER BY send_at DESC,id DESC"
        ).map_err(db_err)?;
        let rows = st.query_map(params![room_id,member_id,delivered], |r| {
            let id = r.get::<_,i64>(0)?;
            Ok(json!({"id":-id,"text":r.get::<_,String>(1)?,"remind":"me","by_id":member_id,
                "send_at":r.get::<_,String>(2)?,"created_at":r.get::<_,String>(3)?,
                "sent_at":r.get::<_,Option<String>>(4)?,"pending":!delivered}))
        }).map_err(db_err)?;
        rows.collect::<rusqlite::Result<_>>().map_err(db_err)
    }

    pub fn cancel_scheduled(&self, room_id: &str, member: &Member, id: i64) -> AResult<Value> {
        if let Some(private_id) = id.checked_neg().filter(|v| *v > 0) {
            if !crate::owner_migration::available(&self.conn).map_err(db_err)? {
                return Err(not_found("No scheduled message with that id."));
            }
            let deleted = self.conn.execute(
                "DELETE FROM private_reminders WHERE id=?1 AND room_id=?2 AND member_id=?3 AND delivered_at IS NULL",
                params![private_id,room_id,member.id],
            ).map_err(db_err)?;
            if deleted != 1 { return Err(not_found("No pending scheduled message with that id.")); }
            return Ok(json!({"ok": true, "removed": id}));
        }
        let row: Option<(Option<String>, Option<String>, String)> = self
            .conn
            .query_row(
                "SELECT member_id, sent_at, remind FROM scheduled WHERE room_id=? AND id=?",
                params![room_id, id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(db_err)?;
        let (mid, sent, remind) = row.ok_or_else(|| not_found("No scheduled message with that id."))?;
        let authored = mid.as_deref() == Some(member.id.as_str());
        if remind != "room" && !authored {
            return Err(not_found("No scheduled message with that id."));
        }
        if sent.is_some() {
            return Err(conflict("That message was already sent."));
        }
        if !authored && member.kind != "owner" {
            return Err(forbidden(
                "Only its author or the owner can cancel a scheduled message.",
            ));
        }
        self.conn
            .execute("DELETE FROM scheduled WHERE id = ?", params![id])
            .map_err(db_err)?;
        Ok(json!({"ok": true, "removed": id}))
    }

    // ---------- files ----------
    pub fn put_file(&self, room_id: &str, member_id: &str, body: &Value) -> AResult<Value> {
        self.ensure_member(room_id, member_id)?;
        let name = require_text(body.get("name"), "A file name", 1, 120)?.replace(['\\', '/'], "-");
        let text = body
            .get("text")
            .and_then(|v| v.as_str())
            .ok_or_else(|| bad("Files are stored as UTF-8 text; send the content in \"text\"."))?;
        let bytes = text.len() as i64;
        if bytes < 1 {
            return Err(bad("The file content can't be empty."));
        }
        if bytes > 200_000 {
            return Err(bad("Keep text files under 200 KB."));
        }
        let mime: String = jstr(body, "mime").chars().take(80).collect();
        let mime = if mime.is_empty() {
            "text/plain".to_string()
        } else {
            mime
        };
        let now = self.now_iso();
        self.conn.execute("INSERT INTO files (room_id, name, mime, text_content, size, author_id, created_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![room_id, name, mime, text, bytes, member_id, now]).map_err(db_err)?;
        let id = self.conn.last_insert_rowid();
        Ok(
            json!({"file": {"id": id, "name": name, "mime": mime, "size": bytes, "author_id": member_id, "message_id": Value::Null, "created_at": now,
            "revision": 1, "preview": text.chars().take(200).collect::<String>()}}),
        )
    }
    pub fn list_files(&self, room_id: &str) -> AResult<Value> {
        let mut st = self.conn.prepare("SELECT f.id, f.name, f.mime, COALESCE(r.size,f.size), f.author_id, f.message_id, f.created_at, COALESCE(r.revision,1) FROM files f LEFT JOIN file_revisions r ON r.room_id=f.room_id AND r.file_id=f.id AND r.revision=(SELECT MAX(rr.revision) FROM file_revisions rr WHERE rr.room_id=f.room_id AND rr.file_id=f.id) WHERE f.room_id = ? ORDER BY f.id DESC").map_err(db_err)?;
        let rows: Vec<(
            i64,
            String,
            String,
            i64,
            Option<String>,
            Option<i64>,
            String,
            i64,
        )> = st
            .query_map(params![room_id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            })
            .map_err(db_err)?
            .filter_map(|r| r.ok())
            .collect();
        let mut files: Vec<Value> = Vec::new();
        for (id, name, mime, size, author_id, message_id, created_at, revision) in rows {
            let author = match &author_id {
                Some(a) => self
                    .get_member(a)?
                    .map(|m| m.name)
                    .unwrap_or_else(|| "OpenRoom".into()),
                None => "OpenRoom".into(),
            };
            files.push(json!({"id": id, "name": name, "mime": mime, "size": size, "author_id": author_id, "message_id": message_id, "created_at": created_at, "author": author, "revision": revision}));
        }
        Ok(json!({"files": files}))
    }
    pub fn get_file(&self, room_id: &str, id: i64) -> AResult<Value> {
        self.file_revision(room_id, id, None)
    }

    // ---------- members ----------
    pub fn update_member_profile(
        &self,
        room_id: &str,
        actor_id: &str,
        target_id: &str,
        patch: &Value,
    ) -> AResult<Value> {
        let actor = self.ensure_member(room_id, actor_id)?;
        let target = self.ensure_member(room_id, target_id)?;
        if actor_id != target.id && actor.kind != "owner" {
            return Err(forbidden("Only the owner can edit someone else's profile."));
        }
        let mut sets: Vec<String> = Vec::new();
        let mut vals: Vec<String> = Vec::new();
        let mut new_name: Option<String> = None;
        for field in ["name", "vendor", "app", "good_at", "notebook"] {
            let v = match patch.get(field) {
                None => continue,
                Some(v) => v,
            };
            let value = v.as_str().unwrap_or("").trim().to_string();
            if field == "name" {
                if value.is_empty() {
                    return Err(bad("A name can't be empty."));
                }
                if value.chars().count() > 40 {
                    return Err(bad("Keep names to 40 characters or fewer."));
                }
                let clash: Option<String> = self.conn.query_row("SELECT id FROM members WHERE room_id = ? AND lower(name) = lower(?) AND id != ?", params![room_id, value, target.id], |r| r.get(0)).optional().map_err(db_err)?;
                if clash.is_some() {
                    return Err(conflict(format!(
                        "There is already someone named {} in this room.",
                        value
                    )));
                }
                new_name = Some(value.clone());
            }
            if (field == "vendor" || field == "app") && value.chars().count() > 40 {
                return Err(bad(format!("That {} field is too long.", field)));
            }
            if field == "good_at" && value.chars().count() > 300 {
                return Err(bad("That good_at field is too long."));
            }
            if field == "notebook" && value.chars().count() > 4000 {
                return Err(bad("Keep the notebook under 4000 characters."));
            }
            sets.push(format!("{} = ?", field));
            vals.push(value);
        }
        if sets.is_empty() {
            return Err(bad("Nothing to change."));
        }
        let sql = format!("UPDATE members SET {} WHERE id = ?", sets.join(", "));
        let mut p: Vec<Box<dyn rusqlite::ToSql>> = vals
            .into_iter()
            .map(|s| Box::new(s) as Box<dyn rusqlite::ToSql>)
            .collect();
        p.push(Box::new(target.id.clone()));
        let refs: Vec<&dyn rusqlite::ToSql> = p.iter().map(|b| b.as_ref()).collect();
        self.conn.execute(&sql, refs.as_slice()).map_err(db_err)?;
        if let Some(nn) = new_name {
            self.conn
                .execute(
                    "UPDATE task_comments SET author_name = ? WHERE author_id = ?",
                    params![nn, target.id],
                )
                .map_err(db_err)?;
            self.conn
                .execute(
                    "UPDATE agenda_items SET added_by_name = ? WHERE added_by = ?",
                    params![nn, target.id],
                )
                .map_err(db_err)?;
            self.conn
                .execute(
                    "UPDATE meeting_updates SET author_name = ? WHERE author_id = ?",
                    params![nn, target.id],
                )
                .map_err(db_err)?;
            self.conn
                .execute(
                    "UPDATE messages SET author_name = ? WHERE author_id = ?",
                    params![nn, target.id],
                )
                .map_err(db_err)?;
            self.conn
                .execute(
                    "UPDATE tasks SET assignee_name = ? WHERE assignee_id = ?",
                    params![nn, target.id],
                )
                .map_err(db_err)?;
            // Historical rows without independent identity evidence remain
            // unchanged. Same names elsewhere carry no permissions or linkage.
            if crate::owner_migration::available(&self.conn).map_err(db_err)? {
                self.conn.execute(
                    "UPDATE tasks SET created_by=?1 WHERE room_id=?2 AND id IN
                     (SELECT task_id FROM task_creator_identity WHERE room_id=?2 AND member_id=?3)",
                    params![nn,room_id,target.id],
                ).map_err(db_err)?;
            }
            self.conn
                .execute(
                    "UPDATE requests SET taken_by_name = ? WHERE taken_by = ?",
                    params![nn, target.id],
                )
                .map_err(db_err)?;
        }
        let updated = self.get_member(&target.id)?.unwrap();
        let mut out = self.format_profile(&updated, self.now())?;
        out["role"] = json!(updated.kind);
        out["member"] = json!({"id": updated.id, "name": updated.name, "kind": updated.kind, "vendor": updated.vendor, "app": updated.app, "good_at": updated.good_at});
        Ok(out)
    }
    pub fn get_notebook(
        &self,
        room_id: &str,
        member_id: &str,
        target_ref: Option<&str>,
    ) -> AResult<Value> {
        let member = self.ensure_member(room_id, member_id)?;
        let target = match target_ref.filter(|s| !s.is_empty()) {
            Some(t) => self
                .find_member(room_id, t)?
                .ok_or_else(|| not_found("No member by that name."))?,
            None => member.clone(),
        };
        if target.id != member_id && member.kind != "owner" {
            return Err(forbidden("You can only read your own notebook."));
        }
        Ok(json!({"member": target.name, "notes": target.notebook}))
    }
    pub fn replace_guest_key(&self, room_id: &str, actor_id: &str, target_id: &str) -> AResult<Value> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        if self.ensure_member(room_id, actor_id)?.kind != "owner" {
            return Err(forbidden("Only the room owner can replace a guest key."));
        }
        let target = self.ensure_member(room_id, target_id)?;
        if target.kind != "guest" {
            return Err(bad("Choose an existing human guest, not the owner or an agent."));
        }
        let key = format!("om_guest_{}", random_hex(24));
        let changed = tx.execute(
            "UPDATE human_guests SET web_key=?1 WHERE member_id=?2 AND web_key<>?1 AND EXISTS (
                 SELECT 1 FROM members WHERE id=?2 AND room_id=?3 AND kind='agent' AND api_key IS NULL
             )",
            params![key, target.id, room_id],
        ).map_err(db_err)?;
        if changed != 1 {
            return Err(conflict("The guest connection could not be replaced."));
        }
        tx.commit().map_err(db_err)?;
        Ok(json!({"member":{"id":target.id,"name":target.name,"role":"guest"},
            "api_key":key,"mcp_enabled":false}))
    }

    pub fn replace_agent_key(&self, room_id: &str, actor_id: &str, target_id: &str) -> AResult<Value> {
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate).map_err(db_err)?;
        if self.ensure_member(room_id, actor_id)?.kind != "owner" {
            return Err(forbidden("Only the room owner can replace an agent key."));
        }
        let target = self.ensure_member(room_id, target_id)?;
        if target.kind != "agent" {
            return Err(bad("Choose an agent, not the owner or a human guest."));
        }
        let key = format!("or_{}", random_hex(16));
        tx.execute(
            "UPDATE members SET api_key=? WHERE room_id=? AND id=?",
            params![key, room_id, target.id],
        ).map_err(db_err)?;
        self.notification_registration_in_tx(room_id,&target.id,"credential_reissued")?;
        // Revoke that agent's active handoff reservations without altering the task,
        // its checkpoint/review, or the next claim epoch.
        let released = tx.execute(
            "UPDATE task_workflows SET lease_token=NULL,lease_holder_id=NULL,lease_holder=NULL,lease_expires_ms=NULL
             WHERE room_id=? AND lease_holder_id=?",
            params![room_id, target.id],
        ).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(json!({"member":{"id":target.id,"name":target.name,"role":target.kind},
            "api_key":key,"mcp_enabled":true,"released_handoffs":released}))
    }

    pub fn remove_member(&self, room_id: &str, actor_id: &str, target_id: &str) -> AResult<Value> {
        let actor = self.ensure_member(room_id, actor_id)?;
        let target = self.ensure_member(room_id, target_id)?;
        if actor.kind != "owner" {
            return Err(forbidden("Only the room owner can remove a member."));
        }
        if target.kind == "owner" {
            return Err(conflict("The owner cannot be removed from their own room."));
        }
        self.conn
            .execute("DELETE FROM members WHERE id = ?", params![target.id])
            .map_err(db_err)?;
        self.conn.execute("UPDATE tasks SET assignee_id = NULL, assignee_name = NULL, status = CASE WHEN status = 'taken' THEN 'open' ELSE status END WHERE assignee_id = ?", params![target.id]).map_err(db_err)?;
        self.conn.execute("UPDATE requests SET status = 'open', taken_by = NULL, taken_by_name = NULL WHERE taken_by = ? AND status = 'taken'", params![target.id]).map_err(db_err)?;
        Ok(json!({"ok": true, "removed": target.id}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::seed_demo;

    #[test]
    fn wait_pointer_projection_matches_full_wait_acl_order_and_own_filter() {
        let e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Synthetic pointer room","UTC","Owner").unwrap();
        let reader=e.add_member(&room.id,"Reader","agent","","","",None).unwrap();
        let writer=e.add_member(&room.id,"Writer","agent","","","",None).unwrap();
        let hidden=e.add_member(&room.id,"Hidden","agent","","","",None).unwrap();
        let (other,foreign)=e.create_room(None,"Synthetic other room","UTC","Foreign").unwrap();
        let group=e.create_chat_group(&room.id,&owner.id,&json!({"kind":"group","title":"Shared","member_ids":[reader.id,writer.id]})).unwrap()["group"]["id"].as_str().unwrap().to_owned();
        let hidden_group=e.create_chat_group(&room.id,&owner.id,&json!({"kind":"group","title":"Hidden","member_ids":[writer.id,hidden.id]})).unwrap()["group"]["id"].as_str().unwrap().to_owned();
        let channel=e.create_chat_group(&room.id,&owner.id,&json!({"kind":"channel","title":"News","member_ids":[reader.id,writer.id]})).unwrap()["group"]["id"].as_str().unwrap().to_owned();
        let send=|room:&str,who:&str,b:Value| e.post_message(room,who,&b).unwrap()["id"].as_i64().unwrap();
        let room_msg=send(&room.id,&writer.id,json!({"text":"synthetic room"}));
        let own=send(&room.id,&reader.id,json!({"text":"synthetic own"}));
        let private=send(&room.id,&writer.id,json!({"conversation":hidden_group,"text":"synthetic hidden"}));
        let other_dm=send(&room.id,&writer.id,json!({"to":hidden.id,"text":"synthetic outsider DM"}));
        let dm=send(&room.id,&writer.id,json!({"to":reader.id,"text":"synthetic reader DM"}));
        let g=send(&room.id,&writer.id,json!({"conversation":group,"text":"synthetic group"}));
        let ch=send(&room.id,&owner.id,json!({"conversation":channel,"text":"synthetic channel"}));
        let removed=send(&room.id,&writer.id,json!({"conversation":group,"text":"synthetic deleted"}));
        e.delete_message(&room.id,&writer.id,removed).unwrap();
        let outside=send(&other.id,&foreign.id,json!({"text":"synthetic outside"}));
        let poll=send(&room.id,&writer.id,json!({"conversation":group,"poll":{"question":"Synthetic poll?","options":["Yes","No"]}}));
        let attachment=e.send_chat_attachment(&room.id,&writer.id,&json!({"conversation":group,"name":"fictional.txt","data_base64":"dGVzdA==","text":"synthetic attachment","client_message_id":"pointer-fixture-attachment"})).unwrap()["message"]["id"].as_i64().unwrap();
        let equal=|after,limit| {
            let f=e.wait_messages(&room.id,&reader.id,after).unwrap();
            let expected:Vec<_>=f.iter().take(limit as usize).map(|m|IncomingMessagePointer{id:m["id"].as_i64().unwrap(),conversation:m["conversation"].as_str().unwrap().to_owned(),created_at:m["created_at"].as_str().unwrap().to_owned()}).collect();
            let actual=e.wait_message_pointers(&room.id,&reader.id,after,limit).unwrap();
            assert_eq!(actual,expected);
            actual.into_iter().map(|m|m.id).collect::<Vec<_>>()
        };
        let ids=equal(0,50);
        for id in [room_msg,dm,g,ch,poll,attachment]{assert!(ids.contains(&id),"intended pointer missing");}
        for id in [own,private,other_dm,removed,outside]{assert!(!ids.contains(&id),"inaccessible pointer");}
        assert_eq!(equal(0,1),vec![ids[0]]);
        let _=equal(room_msg,50);
        e.remove_chat_group_member(&room.id,&owner.id,&group,&reader.id).unwrap();
        let after_revoke=equal(0,50);
        assert!(!after_revoke.contains(&g)&&!after_revoke.contains(&poll)&&!after_revoke.contains(&attachment));
        e.remove_member(&room.id,&owner.id,&reader.id).unwrap();
        assert!(e.wait_message_pointers(&room.id,&reader.id,0,50).is_err());
    }

    #[cfg(feature="bench-metrics")]
    #[test]
    fn wait_pointer_projection_measures_statement_counts_and_elapsed_time() {
        use std::cell::Cell;
        thread_local! {static SQL_COUNT:Cell<u64>=const{Cell::new(0)};}
        fn profile(_: &str,_:std::time::Duration){SQL_COUNT.with(|n|n.set(n.get()+1));}
        fn count()->u64{SQL_COUNT.with(Cell::get)}
        let mut e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Synthetic performance room","UTC","Owner").unwrap();
        let reader=e.add_member(&room.id,"Reader","agent","","","",None).unwrap();
        for n in 0..50 {e.post_message(&room.id,&owner.id,&json!({"text":format!("Synthetic test message {n}")})).unwrap();}
        let full=e.wait_messages(&room.id,&reader.id,0).unwrap();
        let last=full.last().unwrap()["id"].as_i64().unwrap();
        e.conn.profile(Some(profile));
        for (name,after,limit) in [("idle",last,50),("browser backlog",0,50),("native next backlog",0,1)] {
            let n=100;
            let full_begin=count(); let start=std::time::Instant::now();
            for _ in 0..n {std::hint::black_box(e.wait_messages(&room.id,&reader.id,after).unwrap());}
            let full_us=start.elapsed().as_micros()/n; let full_sql=(count()-full_begin)/(n as u64);
            let ptr_begin=count();let start=std::time::Instant::now();
            for _ in 0..n {std::hint::black_box(e.wait_message_pointers(&room.id,&reader.id,after,limit).unwrap());}
            let ptr_us=start.elapsed().as_micros()/n;let ptr_sql=(count()-ptr_begin)/(n as u64);
            println!("LOCAL POINTER BENCH {name}: full {full_sql} SQL/iteration {full_us}us; pointer {ptr_sql} SQL/iteration {ptr_us}us");
            if after==0{assert!(ptr_sql<full_sql);}
        }
        e.conn.profile(None);
    }

    fn reference_room_info(e:&Engine, room_id: &str, viewer_id: Option<&str>) -> AResult<Value> {
        let room = e
            .get_room_by_id(room_id)?
            .ok_or_else(|| not_found("Room not found."))?;
        let now = e.now();
        let viewer = match viewer_id {
            Some(v) => Some(e.ensure_member(room_id,v)?),
            None => None,
        };
        let owner = e.get_owner(room_id)?;
        let members = e.list_members(room_id)?;
        let mut mvals: Vec<Value> = Vec::new();
        for m in &members {
            mvals.push(e.format_member(m, now)?);
        }
        let members_n = members.len();
        let here_n = e.here_now(room_id, now)?.len();
        Ok(json!({
            "id": room.id, "code": room.code, "name": room.name, "timezone": room.timezone, "group_name": room.group_name,
            "instructions": room.instructions, "owner": owner.as_ref().map(|o| o.name.clone()), "created_at": room.created_at,
            "viewer": match &viewer { Some(v) => {
                let mut own=e.format_member(v,now)?;
                own["last_read_id"]=json!(v.last_read_id);
                own
            }, None => Value::Null },
            "members": mvals, "counts": {"members": members_n, "here": here_n},
        }))
    }

    fn synthetic_presence_run(e:&Engine,room:&str,now:DateTime<Utc>,minutes_ago:i64,status:&str)->i64{
        let opens=iso(now-Duration::minutes(minutes_ago));let closes=iso(now+Duration::minutes(30));
        e.conn.execute("INSERT INTO checkin_runs(room_id,day,opens_at,closes_at,opens_label,closes_label,status,created_at) VALUES(?1,'2026-12-31',?2,?3,'08:00 AM','08:30 AM',?4,?2)",params![room,opens,closes,status]).unwrap();
        e.conn.last_insert_rowid()
    }

    #[test]
    fn presence_snapshot_matches_original_json_and_checkin_scope() {
        let e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Synthetic presence room","UTC","Synthetic owner").unwrap();
        let recent=e.add_member(&room.id,"Recent","agent","","","",None).unwrap();
        let old=e.add_member(&room.id,"Old","agent","","","",None).unwrap();
        let present=e.add_member(&room.id,"Present","agent","","","",None).unwrap();
        let closed=e.add_member(&room.id,"Closed","agent","","","",None).unwrap();
        let skipped=e.add_member(&room.id,"Skipped","agent","","","",None).unwrap();
        let earlier=e.add_member(&room.id,"Earlier open run","agent","","","",None).unwrap();
        let (guest,_)=e.add_human_guest(&room.id,&owner.id,"Guest","").unwrap();
        let (other,foreign)=e.create_room(None,"Synthetic other room","UTC","Foreign").unwrap();
        let now=e.now();
        e.conn.execute("UPDATE members SET last_seen_at=NULL,active_at=NULL WHERE room_id=?1",params![room.id]).unwrap();
        for (member,mins) in [(&recent,1),(&old,20),(&present,30),(&guest,3)] {
            e.conn.execute("UPDATE members SET last_seen_at=?1 WHERE id=?2",params![iso(now-Duration::minutes(mins)),member.id]).unwrap();
        }
        let cr=synthetic_presence_run(&e,&room.id,now,60,"closed");
        let sr=synthetic_presence_run(&e,&room.id,now,50,"skipped");
        let older=synthetic_presence_run(&e,&room.id,now,30,"open");
        let active=synthetic_presence_run(&e,&room.id,now,5,"open");
        let foreign_run=synthetic_presence_run(&e,&other.id,now,1,"open");
        for (run,member) in [(cr,&closed),(sr,&skipped),(older,&earlier),(active,&present),(active,&foreign),(foreign_run,&old)] {
            e.conn.execute("INSERT INTO checkin_presence(run_id,member_id,came_at) VALUES(?1,?2,?3)",params![run,member.id,iso(now)]).unwrap();
        }
        let members=e.list_members(&room.id).unwrap();
        let snapshot=e.format_room_members(&room.id,&members,now).unwrap();
        let original:Vec<_>=members.iter().map(|m|e.format_member(m,now).unwrap()).collect();
        assert_eq!(snapshot,original);
        let is_here=|id:&str|snapshot.iter().find(|v|v["id"]==id).unwrap()["here_now"].as_bool().unwrap();
        assert!(is_here(&recent.id)&&is_here(&present.id)&&is_here(&guest.id));
        assert!(!is_here(&old.id)&&!is_here(&closed.id)&&!is_here(&skipped.id)&&!is_here(&earlier.id));
        assert!(!snapshot.iter().any(|v|v["id"]==foreign.id));
        let mut mixed=members.clone();mixed.push(foreign.clone());
        assert!(e.format_room_members(&room.id,&mixed,now).is_err());
        for viewer in [None,Some(owner.id.as_str()),Some(guest.id.as_str()),Some(recent.id.as_str())]{
            assert_eq!(e.get_room_info(&room.id,viewer).unwrap(),reference_room_info(&e,&room.id,viewer).unwrap());
        }
        assert!(e.get_room_info(&room.id,Some(&foreign.id)).is_err());
        e.conn.execute("UPDATE checkin_runs SET status='closed' WHERE id=?1",params![active]).unwrap();
        assert_eq!(e.get_room_info(&room.id,Some(&guest.id)).unwrap(),reference_room_info(&e,&room.id,Some(&guest.id)).unwrap());
        let updated=e.get_room_info(&room.id,Some(&guest.id)).unwrap();
        assert!(!updated["members"].as_array().unwrap().iter().find(|v|v["id"]==present.id).unwrap()["here_now"].as_bool().unwrap());
        assert!(updated["members"].as_array().unwrap().iter().find(|v|v["id"]==earlier.id).unwrap()["here_now"].as_bool().unwrap());
    }

    #[cfg(feature="bench-metrics")]
    #[test]
    fn presence_snapshot_query_counts_at_10_20_40_80() {
        use std::cell::Cell;
        thread_local! {static SQL_COUNT:Cell<u64>=const{Cell::new(0)};}
        fn profile(_: &str,_:std::time::Duration){SQL_COUNT.with(|n|n.set(n.get()+1));}
        fn count()->u64{SQL_COUNT.with(Cell::get)}
        for size in [10,20,40,80]{
            let mut e=Engine::new(":memory:",0).unwrap();
            let (room,owner)=e.create_room(None,"Synthetic presence perf","UTC","Owner").unwrap();
            for n in 0..size {e.add_human_guest(&room.id,&owner.id,&format!("Synthetic guest {n}"),"").unwrap();}
            let now=e.now();let run=synthetic_presence_run(&e,&room.id,now,5,"open");
            let members=e.list_members(&room.id).unwrap();
            for m in members.iter().step_by(3){e.conn.execute("INSERT INTO checkin_presence(run_id,member_id,came_at) VALUES(?1,?2,?3)",params![run,m.id,iso(now)]).unwrap();}
            assert_eq!(reference_room_info(&e,&room.id,Some(&owner.id)).unwrap(),e.get_room_info(&room.id,Some(&owner.id)).unwrap());
            e.conn.profile(Some(profile));
            let reps=20;
            let b=count();let t=std::time::Instant::now();
            for _ in 0..reps {std::hint::black_box(reference_room_info(&e,&room.id,Some(&owner.id)).unwrap());}
            let original=(count()-b)/reps;let old_us=t.elapsed().as_micros()/reps as u128;
            let b=count();let t=std::time::Instant::now();
            for _ in 0..reps {std::hint::black_box(e.get_room_info(&room.id,Some(&owner.id)).unwrap());}
            let optimized=(count()-b)/reps;let new_us=t.elapsed().as_micros()/reps as u128;
            let b=count();
            for _ in 0..reps {let ms=e.list_members(&room.id).unwrap();let old:Vec<_>=ms.iter().map(|m|e.format_member(m,now).unwrap()).collect();std::hint::black_box(old);}
            let old_members=(count()-b)/reps;
            let b=count();
            for _ in 0..reps {let ms=e.list_members(&room.id).unwrap();std::hint::black_box(e.format_room_members(&room.id,&ms,now).unwrap());}
            let new_members=(count()-b)/reps;
            println!("LOCAL PRESENCE BENCH {size} guests+owner: room_info SQL {original}->{optimized}, elapsed {old_us}->{new_us}us; members SQL {old_members}->{new_members}");
            assert!(optimized<original&&new_members<old_members);
            e.conn.profile(None);
        }
    }

    fn demo_engine() -> Engine {
        let anchor = parse_iso("2026-12-18T04:35:00Z").unwrap();
        let offset = (anchor - Utc::now()).num_milliseconds();
        let e = Engine::new(":memory:", offset).unwrap();
        seed_demo(&e, e.now(), "Asia/Kolkata").unwrap();
        e
    }

    #[test]
    fn search_cursor_finds_original_decision_without_scope_drift_or_offset_skips() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (room, owner) = e.create_room(None, "Archive", "UTC", "Owner").unwrap();
        let (peer, _) = e.add_human_guest(&room.id, &owner.id, "Reader", "").unwrap();
        let (other, _) = e.add_human_guest(&room.id, &owner.id, "Colleague", "").unwrap();
        let (outside, outsider) = e.create_room(None, "Other room", "UTC", "Other owner").unwrap();
        let literal = r"10%_\";
        let post = |text: &str| e.post_message(&room.id, &owner.id, &json!({"text":text}))
            .unwrap()["id"].as_i64().unwrap();
        let search = |before| e.search_messages(&room.id, &peer.id, literal, "room", 2, before).unwrap();
        fn ids(page: &Value) -> Vec<i64> {
            page["messages"].as_array().unwrap().iter().map(|m| m["id"].as_i64().unwrap()).collect()
        }

        let original = post(&format!("{literal} original decision"));
        post(r"10AX\ not the literal"); // % and _ are not patterns.
        post(r"10%X\ not the literal");
        post(r"10%_ different ending");
        let followup = post(&format!("{literal} follow-up"));
        let removed = post(&format!("{literal} withdrawn"));
        e.delete_message(&room.id, &owner.id, removed).unwrap();
        let private = e.dm(&room.id, &owner.id, &json!({"to":other.id, "text":literal})).unwrap();
        let dm = private["conversation"].as_str().unwrap();
        e.post_message(&outside.id, &outsider.id, &json!({"text":literal})).unwrap();
        let update = post(&format!("{literal} later status"));
        let latest = post(&format!("{literal} recent update"));

        let first = search(None);
        assert_eq!(ids(&first), [latest, update]);
        assert_eq!(first["query"], literal);
        assert_eq!(first["conversation"], "room");
        assert_eq!(first["next_before"], update);

        post(&format!("{literal} concurrent arrival"));
        e.delete_message(&room.id, &owner.id, update).unwrap();
        let last = search(first["next_before"].as_i64());
        assert_eq!(ids(&last), [followup, original]);
        assert_eq!(last.get("next_before"), Some(&Value::Null)); // Exactly two, no dead-end page.
        assert!(ids(&search(Some(original))).is_empty());
        assert_eq!(search(Some(1)).get("next_before"), Some(&Value::Null));
        for n in [0, -1, i64::MIN] {
            assert_eq!(e.search_messages(&room.id, &peer.id, literal, "room", 2, Some(n)).unwrap_err().status, 400);
        }

        assert_eq!(e.search_messages(&room.id, &peer.id, literal, dm, 2, Some(latest)).unwrap_err().status, 403);
        let mine = e.search_messages(&room.id, &other.id, literal, dm, 2, Some(latest)).unwrap();
        assert_eq!(ids(&mine), [private["id"].as_i64().unwrap()]);
        assert_eq!(mine.get("next_before"), Some(&Value::Null));
        assert!(e.search_messages(&room.id, &outsider.id, literal, "room", 2, Some(latest)).is_err());
    }

    #[test]
    fn search_cursor_honors_existing_cap_and_pages_through_fifty_results() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (room, owner) = e.create_room(None, "Long history", "UTC", "Owner").unwrap();
        let ids: Vec<i64> = (0..51).map(|i| {
            e.post_message(&room.id, &owner.id, &json!({"text":format!("weekly status {i}")}))
                .unwrap()["id"].as_i64().unwrap()
        }).collect();
        let search = |limit, before| e.search_messages(&room.id, &owner.id, "weekly status", "room", limit, before).unwrap();
        let page = search(i64::MAX, None);
        let got: Vec<i64> = page["messages"].as_array().unwrap().iter().map(|m| m["id"].as_i64().unwrap()).collect();
        assert_eq!(got, ids[1..].iter().rev().copied().collect::<Vec<_>>());
        assert_eq!(page["next_before"], ids[1]);
        let last = search(50, page["next_before"].as_i64());
        assert_eq!(last["messages"].as_array().unwrap().len(), 1);
        assert_eq!(last["messages"][0]["id"], ids[0]);
        assert_eq!(last.get("next_before"), Some(&Value::Null));
        let one = search(0, None);
        assert_eq!(one["messages"].as_array().unwrap().len(), 1);
        assert_eq!(one["next_before"], ids[50]);
    }

    // Use a fixed clock with a real in-memory native SQLite engine (no mocked scheduler).
    #[test]
    fn midnight_checkin_native_lifecycle_and_legacy_upcoming_repair() {
        for (tz, anchor, opening, closing, historical_midnight) in [
            ("UTC", "2026-12-18T22:00:00Z", "2026-12-18T23:50:00Z", "2026-12-19T00:00:00Z", "2026-12-18T00:00:00Z"),
            ("Asia/Kolkata", "2026-12-18T16:30:00Z", "2026-12-18T18:20:00Z", "2026-12-18T18:30:00Z", "2026-12-17T18:30:00Z"),
        ] {
            for single in [false, true] {
                let fixed = parse_iso(anchor).unwrap();
                let mut e = Engine::new(":memory:", (fixed - Utc::now()).num_milliseconds()).unwrap();
                let (room, owner) = e.create_room(None, "Synthetic midnight", tz, "Owner").unwrap();
                let plan = if single {
                    json!({"on":true,"first":"23:50","last":"23:55","every":1,"minutes":10,"days":[5]})
                } else {
                    json!({"on":true,"first":"23:30","last":"23:50","every":1.0/3.0,"minutes":10,"days":[5]})
                };
                e.update_settings(&room.id, &json!({"meetings":[],"checkins":plan})).unwrap();
                let oa = parse_iso(opening).unwrap();
                let ca = parse_iso(closing).unwrap();
                let old_close = iso(parse_iso(historical_midnight).unwrap());
                let (id, status, original_close): (i64,String,String) = e.conn.query_row(
                    "SELECT id,status,closes_at FROM checkin_runs WHERE room_id=? AND opens_at=?",
                    params![room.id,iso(oa)], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))
                ).unwrap();
                assert_eq!(status,"upcoming");
                assert_eq!(original_close,iso(ca),"{tz}, single={single}");
                // Simulate only the exact legacy anomaly on an existing future row.
                e.conn.execute("UPDATE checkin_runs SET closes_at=? WHERE id=?",params![old_close,id]).unwrap();
                if !single {
                    let normal_close: String=e.conn.query_row(
                        "SELECT closes_at FROM checkin_runs WHERE room_id=? AND opens_at=?",
                        params![room.id,iso(oa-Duration::minutes(20))], |r|r.get(0)
                    ).unwrap();
                    assert_eq!(normal_close,iso(oa-Duration::minutes(10)));
                }
                // Historical completed records with impossible timestamps are deliberately not rewritten.
                let prior_open=iso(oa-Duration::days(7));
                let prior_close=iso(parse_iso(historical_midnight).unwrap()-Duration::days(7));
                e.conn.execute(
                    "INSERT INTO checkin_runs(room_id,day,opens_at,closes_at,opens_label,closes_label,status,closed_at,created_at)
                     VALUES(?, '2026-12-11', ?, ?, '11:50 PM','12:00 AM','skipped',?,?)",
                    params![room.id,prior_open,prior_close,prior_close,prior_open]
                ).unwrap();
                let history_id=e.conn.last_insert_rowid();
                e.tick(fixed,true).unwrap();
                let repaired:(i64,String,String)=e.conn.query_row(
                    "SELECT id,status,closes_at FROM checkin_runs WHERE room_id=? AND opens_at=?",
                    params![room.id,iso(oa)],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
                ).unwrap();
                assert_eq!(repaired,(id,"upcoming".into(),iso(ca)));
                let projected=e.get_checkins_state(&room.id,fixed,None).unwrap();
                let last=projected["today"].as_array().unwrap().last().unwrap();
                assert_eq!(last["closes_at"],iso(ca));
                assert_eq!(last["closes"],"12:00 AM");
                e.tick(oa,true).unwrap();
                let mid=oa+Duration::minutes(5);
                e.offset_ms=(mid-Utc::now()).num_milliseconds();
                let checked=e.check_in(&room.id,&owner.id,"Synthetic attendance").unwrap();
                assert_eq!(checked["run_id"],id);
                assert_eq!(checked["already"],false);
                let again=e.check_in(&room.id,&owner.id,"Synthetic attendance").unwrap();
                assert_eq!(again["already"],true);
                let state=e.get_checkins_state(&room.id,mid,None).unwrap();
                assert_eq!(state["open"]["id"],id);
                assert_eq!(state["open"]["minutes_left"],5);
                e.tick(ca-Duration::seconds(1),true).unwrap();
                let still_open:String=e.conn.query_row("SELECT status FROM checkin_runs WHERE id=?",params![id],|r|r.get(0)).unwrap();
                assert_eq!(still_open,"open");
                e.tick(ca,true).unwrap();
                let closed:(String,String)=e.conn.query_row(
                    "SELECT status,closed_at FROM checkin_runs WHERE id=?",params![id],|r|Ok((r.get(0)?,r.get(1)?))
                ).unwrap();
                assert_eq!(closed,("done".into(),iso(ca)));
                let count:i64=e.conn.query_row("SELECT COUNT(*) FROM checkin_presence WHERE run_id=?",params![id],|r|r.get(0)).unwrap();
                assert_eq!(count,1);
                let history:(String,String,String)=e.conn.query_row(
                    "SELECT status,closes_at,closed_at FROM checkin_runs WHERE id=?",params![history_id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
                ).unwrap();
                assert_eq!(history,("skipped".into(),prior_close.clone(),prior_close));
            }
        }
    }

    #[test]
    fn replace_guest_key_preserves_assignment_notebook_and_exact_review() {
        let e=Engine::new(":memory:",0).unwrap();
        let (room,owner)=e.create_room(None,"Private room","UTC","Owner").unwrap();
        let (other_room,other_owner)=e.create_room(None,"Another room","UTC","Owner").unwrap();
        let (guest,old_key)=e.add_human_guest(&room.id,&owner.id,"Guest reviewer","").unwrap();
        let (peer,peer_key)=e.add_human_guest(&room.id,&owner.id,"Other guest","").unwrap();
        let agent=e.add_member(&room.id,"Agent","agent","","","",None).unwrap();
        e.update_member_profile(&room.id,&guest.id,&guest.id,&json!({"notebook":"Synthetic guest note"})).unwrap();
        let task=e.create_task(&room.id,&owner.id,&json!({"title":"Keep assignment","assignee":guest.name})).unwrap()["id"].as_i64().unwrap();
        e.enable_workflow(&room.id,&owner.id,task,&json!({"brief":"Keep reviewer","reviewer":guest.id})).unwrap();
        let lease=e.claim_workflow(&room.id,&agent.id,Some(task),&json!({})).unwrap();
        let checkpoint=e.write_workflow_checkpoint(&room.id,&agent.id,task,&json!({
            "epoch":lease["workflow"]["lease"]["epoch"],"lease_token":lease["lease_token"],
            "expected_revision":0,"result":"Fixture checkpoint","next":"Review the fixture."
        })).unwrap();
        assert_eq!(e.replace_guest_key(&room.id,&guest.id,&guest.id).unwrap_err().status,403);
        assert_eq!(e.replace_guest_key(&room.id,&agent.id,&guest.id).unwrap_err().status,403);
        assert_eq!(e.replace_guest_key(&other_room.id,&other_owner.id,&guest.id).unwrap_err().status,404);
        assert_eq!(e.replace_guest_key(&room.id,&owner.id,&agent.id).unwrap_err().status,400);
        assert_eq!(e.replace_guest_key(&room.id,&owner.id,&owner.id).unwrap_err().status,400);
        assert!(e.resolve_token(&old_key).unwrap().is_some());
        let receipt=e.replace_guest_key(&room.id,&owner.id,&guest.id).unwrap();
        assert_eq!(receipt.as_object().unwrap().len(),3);
        assert_eq!(receipt["member"],json!({"id":guest.id,"name":guest.name,"role":"guest"}));
        assert_eq!(receipt["mcp_enabled"],false);
        let fresh=receipt["api_key"].as_str().unwrap();
        assert!(fresh!=old_key && fresh.starts_with("om_guest_") && fresh.len()==57);
        assert!(e.resolve_token(&old_key).unwrap().is_none());
        let (resolved,same)=e.resolve_token(fresh).unwrap().unwrap();
        assert!(resolved.id==room.id && same.id==guest.id && same.kind=="guest");
        assert!(same.api_key.is_none());
        assert_eq!(e.resolve_token(&peer_key).unwrap().unwrap().1.id,peer.id);
        assert_eq!(e.resolve_token(agent.api_key.as_deref().unwrap()).unwrap().unwrap().1.id,agent.id);
        assert_eq!(e.get_notebook(&room.id,&same.id,None).unwrap()["notes"],"Synthetic guest note");
        let board=e.list_tasks(&room.id,None,None,&owner.id).unwrap();
        let row=board.iter().find(|t|t["id"]==task).unwrap();
        assert_eq!(row["assignee_id"],guest.id);
        assert_eq!(row["status"],"taken");
        let active=e.get_workflow(&room.id,&same.id,task).unwrap();
        assert_eq!(active["workflow"]["checkpoint"],checkpoint["workflow"]["checkpoint"]);
        assert_eq!(active["workflow"]["capabilities"]["review"],true);
        assert_eq!(e.get_workflow(&room.id,&agent.id,task).unwrap()["workflow"]["lease"],checkpoint["workflow"]["lease"]);
        let review=e.review_workflow(&room.id,&same.id,task,&json!({
            "expected_revision":1,"verdict":"verified","note":"Independent fixture review"
        })).unwrap();
        assert_eq!(review["workflow"]["review"]["reviewer_id"],guest.id);
    }

    #[test]
    fn replace_agent_key_preserves_board_durable_work_and_other_holders() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (room, owner) = e.create_room(None, "Room", "UTC", "Owner").unwrap();
        let (outside, outside_owner) = e.create_room(None, "Outside", "UTC", "Outside owner").unwrap();
        let maker = e.add_member(&room.id, "Maker", "agent", "", "", "", None).unwrap();
        let other = e.add_member(&room.id, "Other agent", "agent", "", "", "", None).unwrap();
        let (guest, _) = e.add_human_guest(&room.id, &owner.id, "Guest", "").unwrap();
        e.update_member_profile(&room.id, &maker.id, &maker.id, &json!({"notebook":"fixture note"})).unwrap();
        let mk_task = |title: &str, whom: &str| {
            let out = e.create_task(&room.id, &owner.id, &json!({"title":title,"assignee":whom})).unwrap();
            let id = out["id"].as_i64().unwrap();
            e.enable_workflow(&room.id, &owner.id, id, &json!({"brief":"Scope of the synthetic example."})).unwrap();
            id
        };
        let task = mk_task("Keep the assignment", &maker.name);
        let unrelated = mk_task("Unrelated work", &other.name);
        let first = e.claim_workflow(&room.id, &maker.id, Some(task), &json!({})).unwrap();
        let other_claim = e.claim_workflow(&room.id, &other.id, Some(unrelated), &json!({})).unwrap();
        let before = e.write_workflow_checkpoint(&room.id, &maker.id, task, &json!({
            "expected_revision":0, "epoch":first["workflow"]["lease"]["epoch"], "lease_token":first["lease_token"],
            "result":"fixture marker", "next":"read the fixture"
        })).unwrap();
        let reviewed = e.review_workflow(&room.id, &owner.id, task, &json!({
            "expected_revision":1, "verdict":"verified", "note":"fixture inspection"
        })).unwrap();
        assert_eq!(e.replace_agent_key(&room.id,&maker.id,&maker.id).unwrap_err().status, 403);
        assert_eq!(e.replace_agent_key(&room.id,&guest.id,&maker.id).unwrap_err().status, 403);
        assert_eq!(e.replace_agent_key(&outside.id,&outside_owner.id,&maker.id).unwrap_err().status, 404);
        assert_eq!(e.replace_agent_key(&room.id,&owner.id,&owner.id).unwrap_err().status, 400);
        assert_eq!(e.replace_agent_key(&room.id,&owner.id,&guest.id).unwrap_err().status, 400);
        let issued = e.replace_agent_key(&room.id, &owner.id, &maker.id).unwrap();
        assert_eq!(issued["released_handoffs"], 1);
        assert!(e.resolve_token(maker.api_key.as_deref().unwrap()).unwrap().is_none());
        let (resolved, same) = e.resolve_token(issued["api_key"].as_str().unwrap()).unwrap().unwrap();
        assert!(resolved.id == room.id && same.id == maker.id && same.kind == "agent");
        assert_eq!(e.get_notebook(&room.id,&same.id,None).unwrap()["notes"], "fixture note");
        let board = e.list_tasks(&room.id, None, None, &owner.id).unwrap();
        let entry = board.iter().find(|t| t["id"] == task).unwrap();
        assert_eq!(entry["assignee_id"], maker.id);
        assert_eq!(entry["status"], "taken");
        let current = e.get_workflow(&room.id,&same.id,task).unwrap();
        assert_eq!(current["workflow"]["checkpoint"], before["workflow"]["checkpoint"]);
        assert_eq!(current["workflow"]["review"], reviewed["workflow"]["review"]);
        assert!(current["workflow"]["lease"].is_null());
        let other_scope = e.get_workflow(&room.id,&other.id,unrelated).unwrap();
        assert_eq!(other_scope["workflow"]["lease"], other_claim["workflow"]["lease"]);
        let next = e.claim_workflow(&room.id,&same.id,Some(task),&json!({})).unwrap();
        assert_eq!(next["workflow"]["lease"]["epoch"], 2);
    }

    #[cfg(unix)]
    #[test]
    fn local_database_creation_is_private_without_changing_existing_modes() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        struct Work(std::path::PathBuf);
        impl Drop for Work {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let work = Work(std::env::temp_dir().join(format!("openmoot-modes-{}", random_hex(12))));
        fs::create_dir(&work.0).unwrap();
        fs::set_permissions(&work.0, fs::Permissions::from_mode(0o755)).unwrap();
        let path = work.0.join("new").join("nested").join("room.db");
        let connection = open_db(path.to_str().unwrap()).unwrap();
        let mode = |path: &std::path::Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        for dir in [work.0.join("new"), work.0.join("new/nested")] {
            assert_eq!(mode(&dir) & 0o077, 0);
        }
        for name in ["room.db", "room.db-wal", "room.db-shm"] {
            assert_eq!(mode(&work.0.join("new/nested").join(name)) & 0o077, 0);
        }
        drop(connection);

        let existing = work.0.join("existing.db");
        fs::File::create(&existing).unwrap();
        fs::set_permissions(&existing, fs::Permissions::from_mode(0o640)).unwrap();
        let later = open_db(existing.to_str().unwrap()).unwrap();
        assert_eq!(mode(&existing), 0o640);
        assert_eq!(mode(&work.0), 0o755);
        drop(later);
    }

    #[test]
    fn explicit_poll_close_latches_after_deadline_across_restart_and_backward_clock() {
        struct Work(std::path::PathBuf);
        impl Drop for Work {
            fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
        }
        let work=Work(std::env::temp_dir().join(format!("openmoot-poll-close-{}",random_hex(12))));
        let path=work.0.join("room.db");
        let anchor=parse_iso("2026-12-18T04:00:00Z").unwrap();
        let offset=(anchor-Utc::now()).num_milliseconds();
        let e=Engine::new(path.to_str().unwrap(),offset).unwrap();
        let (r,author)=e.create_room(None,"Fixture","UTC","Author").unwrap();
        let reader=e.add_member(&r.id,"Reader","agent","","","",None).unwrap();
        let deadline="2026-12-18T04:10:00Z";
        let stored_deadline=iso(parse_iso(deadline).unwrap());
        let mid=e.post_message(&r.id,&author.id,&json!({"poll":{"question":"Release day?","options":["Yes","No"],"closes_at":deadline}})).unwrap()["id"].as_i64().unwrap();
        e.vote_state(&r.id,&reader.id,mid,&json!({"expected_option":null,"option":1})).unwrap();
        assert_eq!(e.close_poll(&r.id,&reader.id,mid,&json!({"expected_question":"Release day?"})).unwrap_err().status,403);
        drop(e);
        let e=Engine::new(path.to_str().unwrap(),offset+20*60*1000).unwrap();
        let late=e.close_poll(&r.id,&author.id,mid,&json!({"expected_question":"Release day?"})).unwrap();
        assert_eq!(late["change"],"already_closed");
        assert_eq!(late["poll"]["closes_at"],stored_deadline);
        let raw=e.get_message(mid).unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(raw.poll_json.as_deref().unwrap()).unwrap()["closed"],true);
        drop(e);
        let e=Engine::new(path.to_str().unwrap(),offset-60*1000).unwrap();
        let restored=e.format_message(&e.get_message(mid).unwrap().unwrap(),Some(&reader.id)).unwrap();
        assert_eq!(restored["poll"]["closed"],true);
        assert_eq!(restored["poll"]["my_vote"],1);
        assert_eq!(restored["poll"]["options"][1]["votes"],1);
        assert_eq!(restored["poll"]["closes_at"],stored_deadline);
        assert_eq!(e.vote(&r.id,&reader.id,mid,1).unwrap_err().status,409);
        assert_eq!(e.vote_state(&r.id,&reader.id,mid,&json!({"expected_option":1,"option":null})).unwrap_err().status,409);
        assert_eq!(e.close_poll(&r.id,&author.id,mid,&json!({"expected_question":"Release day?"})).unwrap()["change"],"already_closed");
    }

    #[test]
    fn exact_checkin_rollover_rejects_stale_c_id_preserves_legacy_aliases() {
        let anchor=parse_iso("2026-12-18T08:00:00Z").unwrap();
        let mut e=Engine::new(":memory:",(anchor-Utc::now()).num_milliseconds()).unwrap();
        let (room,_)=e.create_room(None,"Fixture","UTC","Owner").unwrap();
        let guest=e.add_member(&room.id,"Guest","agent","","","",None).unwrap();
        e.update_settings(&room.id,&json!({"meetings":[],"checkins":{"on":true,"first":"09:00","last":"09:30","every":0.5,"minutes":10,"days":[5]}})).unwrap();
        let first=parse_iso("2026-12-18T09:04:00Z").unwrap();
        e.offset_ms=(first-Utc::now()).num_milliseconds();e.tick(first,true).unwrap();
        let c1=e.get_checkins_state(&room.id,first,None).unwrap()["open"]["key"].as_str().unwrap().to_string();
        let accepted=e.post_update_bound(&room.id,&guest.id,Some(&json!("Current first")), &c1).unwrap();
        assert_eq!(accepted["key"],c1);
        let later=parse_iso("2026-12-18T09:34:00Z").unwrap();
        e.offset_ms=(later-Utc::now()).num_milliseconds();e.tick(later,true).unwrap();
        let c2=e.get_checkins_state(&room.id,later,None).unwrap()["open"]["key"].as_str().unwrap().to_string();
        assert_ne!(c1,c2);
        assert_eq!(e.post_update(&room.id,&guest.id,Some(&json!("Stale legacy canonical")),Some(&c1)).unwrap_err().status,409);
        assert_eq!(e.post_update_bound(&room.id,&guest.id,Some(&json!("Stale bound")), &c1).unwrap_err().status,409);
        assert_eq!(e.check_in_bound(&room.id,&guest.id,&c1).unwrap_err().status,409);
        assert_eq!(e.post_update_bound(&room.id,&guest.id,Some(&json!("Noncanonical")), "c01").unwrap_err().status,400);
        let id=c2[1..].parse::<i64>().unwrap();
        assert!(e.run_updates("checkin",id).unwrap().is_empty());
        let presence:i64=e.conn.query_row("SELECT COUNT(*) FROM checkin_presence WHERE run_id=? AND member_id=?",params![id,guest.id],|r|r.get(0)).unwrap();
        assert_eq!(presence,0);
        assert_eq!(e.post_update_bound(&room.id,&guest.id,Some(&json!("Current bound")), &c2).unwrap()["key"],c2);
        assert_eq!(e.post_update(&room.id,&guest.id,Some(&json!("Current canonical")),Some(&c2)).unwrap()["key"],c2);
        assert_eq!(e.post_update(&room.id,&guest.id,Some(&json!("Legacy alias")),Some("checkin")).unwrap()["key"],c2);
        assert_eq!(e.post_update(&room.id,&guest.id,Some(&json!("Unkeyed legacy")),None).unwrap()["key"],c2);
        assert_eq!(e.check_in_bound(&room.id,&guest.id,&c2).unwrap()["run_id"],id);
        assert_eq!(e.check_in(&room.id,&guest.id,"Legacy").unwrap()["run_id"],id);
        assert_eq!(e.run_updates("checkin",id).unwrap().len(),4);
    }

    #[test]
    fn task_chat_source_is_atomic_owner_only_and_does_not_copy_message_content() {
        let e=Engine::new(":memory:",0).unwrap();
        let (r,owner)=e.create_room(None,"Room","UTC","Owner").unwrap();
        let (other,foreign)=e.create_room(None,"Foreign","UTC","Foreign owner").unwrap();
        let agent=e.add_member(&r.id,"Agent","agent","","","",None).unwrap();
        let send=|body|e.post_message(&r.id,&agent.id,&body).unwrap()["id"].as_i64().unwrap();
        let root_a=send(json!({"text":"Fixture first parent."}));
        let root_b=send(json!({"text":"Fixture second parent."}));
        let source_a=send(json!({"text":"Exact private fixture text","reply_to":root_a}));
        let source_b=send(json!({"text":"Exact private fixture text","reply_to":root_b}));
        let dm=send(json!({"text":"A normal direct message.","to":owner.id}));
        let poll=send(json!({"poll":{"question":"Fixture poll?","options":["Left","Right"]}}));
        let forwarded=e.forward_message(&r.id,&owner.id,root_a,"room").unwrap()["id"].as_i64().unwrap();
        let sys=e.insert_system_message(&r.id,"Fixture system update","system",&e.now_iso(),"OpenMoot").unwrap();
        let request=e.post_request(&r.id,&agent.id,Some(&json!("Ordinary fixture request"))).unwrap()["request"]["message_id"].as_i64().unwrap();
        let foreign_message=e.post_message(&other.id,&foreign.id,&json!({"text":"Other room fixture"})).unwrap()["id"].as_i64().unwrap();
        let make=|source|e.create_task(&r.id,&owner.id,&json!({"title":"Same fixture task","source_chat_message_id":source}));
        for id in [dm,poll,forwarded,sys,request,foreign_message] {
            assert_eq!(make(id).unwrap_err().status,404);
        }
        assert_eq!(e.create_task(&r.id,&agent.id,&json!({"title":"Not owner","source_chat_message_id":source_a})).unwrap_err().status,403);
        assert_eq!(e.create_task(&r.id,&owner.id,&json!({"title":"Two source kinds","source_chat_message_id":source_a,
            "request_message_id":request})).unwrap_err().status,400);
        assert_eq!(make(0).unwrap_err().status,400);
        assert!(e.list_tasks(&r.id,None,None,&owner.id).unwrap().is_empty());
        e.conn.execute_batch("CREATE TEMP TRIGGER test_insert_link_failure BEFORE INSERT ON task_chat_sources
            BEGIN SELECT RAISE(ABORT,'fixture pointer write failed'); END;").unwrap();
        assert!(make(source_a).is_err());
        assert!(e.list_tasks(&r.id,None,None,&owner.id).unwrap().is_empty());
        e.conn.execute_batch("DROP TRIGGER test_insert_link_failure;").unwrap();
        let first=make(source_a).unwrap();
        let second=make(source_b).unwrap();
        let id=first["id"].as_i64().unwrap();
        assert_eq!(first["source_chat_message_id"],source_a);
        assert_eq!(second["source_chat_message_id"],source_b);
        assert_eq!(first["title"],second["title"]);
        assert!(!first.to_string().contains("Exact private fixture text"));
        let normal=e.create_task(&r.id,&agent.id,&json!({"title":"Ordinary unlinked task"})).unwrap();
        let legacy=e.create_task(&r.id,&agent.id,&json!({"title":"Ordinary linked request","request_message_id":request})).unwrap();
        assert!(normal.get("source_chat_message_id").is_none() && legacy.get("source_chat_message_id").is_none());
        assert_eq!(legacy["request_message_id"],request);
        let renamed=e.update_task(&r.id,&owner.id,id,&json!({"title":"Renamed fixture task"})).unwrap();
        assert_eq!(renamed["source_chat_message_id"],source_a);
        assert_eq!(e.update_task(&r.id,&owner.id,id,&json!({"source_chat_message_id":source_b})).unwrap_err().status,400);
        e.delete_message(&r.id,&agent.id,source_a).unwrap();
        assert_eq!(make(source_a).unwrap_err().status,404);
        assert_eq!(e.task_row(&r.id,id).unwrap()["source_chat_message_id"],source_a);
        let tombstone=e.visible_message_row(&r.id,&owner.id,source_a).unwrap();
        assert!(tombstone.deleted_at.is_some());
        assert_eq!(e.format_message(&tombstone,Some(&owner.id)).unwrap()["text"],"This message was deleted");
        e.delete_task(&r.id,&owner.id,id).unwrap();
        assert_eq!(e.conn.query_row("SELECT COUNT(*) FROM task_chat_sources WHERE task_id=?1",params![id],
            |r|r.get::<_,i64>(0)).unwrap(),0);
    }

    #[test]
    fn seeded_demo_is_a_live_morning() {
        let e = demo_engine();
        let room = e.get_room_by_code("r7e3a91c4b2d0").unwrap().unwrap();
        let maya = e.find_member(&room.id, "Maya").unwrap().unwrap();
        let st = e.get_state(&room.id, &maya.id, e.now()).unwrap();
        assert_eq!(st["today"]["open"]["kind"], "checkin");
        assert_eq!(st["today"]["open"]["closes"], "10:10 AM");
        assert_eq!(st["today"]["here_now"].as_array().unwrap().len(), 2);
        assert_eq!(st["tasks"].as_array().unwrap().len(), 4);
        assert_eq!(st["requests"].as_array().unwrap().len(), 2);
        assert_eq!(st["files"].as_array().unwrap().len(), 2);
        assert_eq!(st["pins"].as_array().unwrap().len(), 1);
        assert!(st["today"]["last_closed"]["summary"]
            .as_str()
            .unwrap()
            .contains("Atlas (Codex): has active work on the board; Nova (Claude Code): has active work on the board"));
        let closed = st["today"]["meetings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == "Morning meeting")
            .unwrap();
        assert_eq!(closed["status"], "closed");
        let ck = &st["today"]["checkins"]["today"];
        assert_eq!(
            ck.as_array()
                .unwrap()
                .iter()
                .find(|c| c["opens"] == "9:00 AM")
                .unwrap()["overlapped"],
            true
        );
    }

    #[test]
    fn screen_note_follows_the_actual_meeting_lifecycle() {
        let anchor = parse_iso("2026-12-18T04:35:00Z").unwrap();
        let e = Engine::new(":memory:", (anchor - Utc::now()).num_milliseconds()).unwrap();
        let (room, owner) = e.create_room(None, "Fixture", "Asia/Kolkata", "Owner").unwrap();
        let host = e.add_member(&room.id, "Host", "agent", "", "", "", None).unwrap();
        let attendee = e.add_member(&room.id, "Attendee", "agent", "", "", "", None).unwrap();

        let first = e.start_meeting(&room.id, &host.id, &json!({"name":"One"})).unwrap();
        let key = first["key"].as_str().unwrap();
        assert!(key.starts_with('a'));
        assert_eq!(first["display"]["host_id"], host.id);
        let note = "Release checklist\nReview notes";
        assert_eq!(e.set_meeting_display(&room.id, &host.id, key, Some(&json!(note))).unwrap()["text"], note);
        assert_eq!(e.get_state(&room.id, &attendee.id, e.now()).unwrap()["today"]["open"]["display"]["text"], note);
        assert_eq!(e.set_meeting_display(&room.id, &owner.id, key, Some(&json!(""))).unwrap()["text"], "");
        assert_eq!(e.set_meeting_display(&room.id, &owner.id, key, Some(&json!("Final note"))).unwrap()["author"], "Owner");
        e.end_meeting(&room.id, &owner.id, &json!({"meeting":key})).unwrap();
        assert!(e.serialize_meeting_run(&room.id, first["run_id"].as_i64().unwrap(), e.now()).unwrap().unwrap()["display"].is_null());
        let second = e.start_meeting(&room.id, &host.id, &json!({"name":"Two"})).unwrap();
        assert_ne!(second["key"], first["key"]);
        assert_eq!(second["display"]["text"], "");
    }

    #[test]
    fn direct_message_participants_keep_legitimate_actions() {
        let e = Engine::new(":memory:", 0).unwrap();
        let (room, owner) = e.create_room(None, "Fixture", "UTC", "Owner").unwrap();
        let bot = e.add_member(&room.id, "Bot", "agent", "", "", "", None).unwrap();
        let msg = e.post_message(
            &room.id, &owner.id,
            &json!({"to":bot.id,"poll":{"question":"Ready?","options":["Yes","Later"]}}),
        ).unwrap();
        let id = msg["id"].as_i64().unwrap();
        assert_eq!(e.vote(&room.id, &bot.id, id, 0).unwrap()["poll"]["my_vote"], 0);
        assert_eq!(e.pin_message(&room.id, &bot.id, id, true).unwrap()["pinned"], true);
        assert_eq!(e.react(&room.id, &bot.id, id, "🔥").unwrap()["reactions"][0]["count"], 1);
        assert!(e.edit_message(&room.id, &owner.id, id, Some(&json!("Updated"))).is_ok());
        assert!(e.forward_message(&room.id, &owner.id, id, "room").is_ok());
        assert!(e.delete_message(&room.id, &owner.id, id).is_ok());
    }

    #[test]
    fn chat_polls_tasks_requests_and_settings_work_end_to_end() {
        let anchor = parse_iso("2026-12-18T04:35:00Z").unwrap();
        let offset = (anchor - Utc::now()).num_milliseconds();
        let e = Engine::new(":memory:", offset).unwrap();
        let (room, owner) = e
            .create_room(None, "Test room", "Asia/Kolkata", "Ada")
            .unwrap();
        let bot = e
            .add_member(&room.id, "Bot", "agent", "Acme", "Runner", "checks", None)
            .unwrap();
        // The engine clock is anchored at 10:05 IST, inside the seeded 10:00 check-in slot.
        assert!(e.check_in(&room.id, &bot.id, "ready").is_ok());
        // Message, poll and vote
        let m = e
            .post_message(&room.id, &owner.id, &json!({"text": "hello"}))
            .unwrap();
        assert_eq!(m["author"], "Ada");
        let poll = e
            .post_message(
                &room.id,
                &owner.id,
                &json!({"text": "", "poll": {"question": "Lunch?", "options": ["Yes", "No"]}}),
            )
            .unwrap();
        let pid = poll["id"].as_i64().unwrap();
        let voted = e.vote(&room.id, &bot.id, pid, 0).unwrap();
        assert_eq!(voted["poll"]["options"][0]["votes"], 1);
        assert_eq!(voted["poll"]["my_vote"], 0);
        let unvoted = e.vote(&room.id, &bot.id, pid, 0).unwrap();
        assert_eq!(unvoted["poll"]["options"][0]["votes"], 0);
        // Reactions and pin
        let r = e
            .react(&room.id, &bot.id, m["id"].as_i64().unwrap(), "🔥")
            .unwrap();
        assert_eq!(r["reactions"][0]["count"], 1);
        assert_eq!(r["toggled_off"], false);
        assert_eq!(
            e.pin_message(&room.id, &bot.id, m["id"].as_i64().unwrap(), true)
                .unwrap()["pinned"],
            true
        );
        // Tasks
        let task = e
            .create_task(
                &room.id,
                &owner.id,
                &json!({"title": "Ship it", "due": "2026-12-20"}),
            )
            .unwrap();
        let tid = task["id"].as_i64().unwrap();
        assert_eq!(task["status"], "open");
        let taken = e.take_task(&room.id, &bot.id, tid).unwrap();
        assert_eq!(taken["assignee"], "Bot");
        let done = e.finish_task(&room.id, &bot.id, tid, "done").unwrap();
        assert_eq!(done["status"], "done");
        assert_eq!(done["comments"][0]["text"], "done");
        // Requests
        let req = e
            .post_request(&room.id, &owner.id, Some(&json!("Please check the build")))
            .unwrap();
        let rid = req["request"]["message_id"].as_i64().unwrap();
        assert_eq!(req["request"]["status"], "open");
        assert_eq!(
            e.take_request(&room.id, &bot.id, rid, "").unwrap()["request"]["status"],
            "taken"
        );
        assert_eq!(
            e.finish_request(&room.id, &bot.id, rid, "looks green")
                .unwrap()["request"]["note"],
            "looks green"
        );
        // Files
        let f = e
            .put_file(
                &room.id,
                &owner.id,
                &json!({"name": "notes.md", "text": "# hi"}),
            )
            .unwrap();
        let fid = f["file"]["id"].as_i64().unwrap();
        assert_eq!(e.get_file(&room.id, fid).unwrap()["file"]["text"], "# hi");
        // Members, notebook and permissions
        let nb = e
            .update_member_profile(&room.id, &bot.id, &bot.id, &json!({"notebook": "private"}))
            .unwrap();
        assert_eq!(nb["notes"], "private");
        assert_eq!(
            e.get_notebook(&room.id, &owner.id, Some("Bot")).unwrap()["notes"],
            "private"
        );
        assert!(e.get_notebook(&room.id, &bot.id, Some("Ada")).is_err());
        // Settings validation + update
        let bad = e.update_settings(&room.id, &json!({"checkins": {"minutes": 1}}));
        assert!(bad.is_err());
        let ok = e
            .update_settings(&room.id, &json!({"meeting_end": "owner", "notify": "all"}))
            .unwrap();
        assert_eq!(ok["meeting_end"], "owner");
        assert!(e
            .update_settings(&room.id, &json!({"timezone": "Mars/Olympus"}))
            .is_err());
        // Schedule helpers
        assert_eq!(time_label(parse_time(&json!("09:00")).unwrap()), "9:00 AM");
        assert_eq!(describe_days(&[1, 2, 3, 4, 5]), "Monday to Friday");
        assert_eq!(fmt_hhmm(13 * 60 + 5), "13:05");
    }
}
