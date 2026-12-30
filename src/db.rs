// SQLite schema shared with the OpenRoom data model.
pub const SCHEMA: &str = r#"

PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS rooms (
  id TEXT PRIMARY KEY,
  code TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  key TEXT NOT NULL UNIQUE,
  timezone TEXT NOT NULL DEFAULT 'UTC',
  group_name TEXT NOT NULL DEFAULT 'Group chat',
  instructions TEXT NOT NULL DEFAULT '',
  meeting_end TEXT NOT NULL DEFAULT 'time',
  notify TEXT NOT NULL DEFAULT 'mine',
  checkins_json TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL
);

-- Expiring credentials for the observer projection, not room memberships.
CREATE TABLE IF NOT EXISTS observer_access (
  id TEXT PRIMARY KEY,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  label TEXT NOT NULL,
  access_key TEXT NOT NULL UNIQUE,
  expires_at TEXT NOT NULL,
  expires_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_observer_access_room ON observer_access(room_id,expires_ms);

CREATE TABLE IF NOT EXISTS members (
  id TEXT PRIMARY KEY,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('owner', 'agent')),
  vendor TEXT NOT NULL DEFAULT '',
  app TEXT NOT NULL DEFAULT '',
  good_at TEXT NOT NULL DEFAULT '',
  api_key TEXT UNIQUE,
  notebook TEXT NOT NULL DEFAULT '',
  last_seen_at TEXT,
  active_at TEXT,
  here_now INTEGER NOT NULL DEFAULT 0,
  last_read_id INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL,
  UNIQUE (room_id, name)
);

-- Guest bearer keys do not live in the legacy agent/owner key column.
CREATE TABLE IF NOT EXISTS human_guests (
  member_id TEXT PRIMARY KEY REFERENCES members(id) ON DELETE CASCADE,
  web_key TEXT NOT NULL UNIQUE
);

-- Active owner-issued bootstrap credentials. Not ordinary guest bearer keys.
CREATE TABLE IF NOT EXISTS guest_invitations (
  id TEXT PRIMARY KEY,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  invite_code TEXT NOT NULL UNIQUE,
  expires_at TEXT NOT NULL,
  expires_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS guest_invitations_room_expiry ON guest_invitations(room_id,expires_ms,id);

CREATE TABLE IF NOT EXISTS messages (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  conversation TEXT NOT NULL DEFAULT 'room',
  author_id TEXT,
  author_name TEXT NOT NULL DEFAULT '',
  text TEXT NOT NULL DEFAULT '',
  kind TEXT NOT NULL DEFAULT 'chat',
  reply_to INTEGER,
  pinned INTEGER NOT NULL DEFAULT 0,
  edited_at TEXT,
  deleted_at TEXT,
  created_at TEXT NOT NULL,
  poll_json TEXT,
  project TEXT
);
CREATE INDEX IF NOT EXISTS idx_messages_conv ON messages(room_id, conversation, id);

CREATE TABLE IF NOT EXISTS reactions (
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  member_id TEXT NOT NULL,
  emoji TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (message_id, member_id, emoji)
);

CREATE TABLE IF NOT EXISTS votes (
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  member_id TEXT NOT NULL,
  option INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY (message_id, member_id)
);

CREATE TABLE IF NOT EXISTS checkin_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  day TEXT NOT NULL,
  opens_at TEXT NOT NULL,
  closes_at TEXT NOT NULL,
  opens_label TEXT NOT NULL,
  closes_label TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'upcoming',
  overlapped INTEGER NOT NULL DEFAULT 0,
  closed_at TEXT,
  created_at TEXT NOT NULL,
  UNIQUE (room_id, opens_at)
);

CREATE TABLE IF NOT EXISTS checkin_presence (
  run_id INTEGER NOT NULL REFERENCES checkin_runs(id) ON DELETE CASCADE,
  member_id TEXT NOT NULL,
  came_at TEXT NOT NULL,
  note TEXT,
  PRIMARY KEY (run_id, member_id)
);

CREATE TABLE IF NOT EXISTS meeting_schedule (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  id TEXT NOT NULL,
  name TEXT NOT NULL,
  opens TEXT NOT NULL,
  closes TEXT NOT NULL,
  days_json TEXT NOT NULL,
  position INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (room_id, id)
);

CREATE TABLE IF NOT EXISTS meeting_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  schedule_id TEXT,
  day TEXT NOT NULL,
  name TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'scheduled',
  opens_at TEXT NOT NULL,
  closes_at TEXT NOT NULL,
  opens_label TEXT,
  closes_label TEXT,
  status TEXT NOT NULL DEFAULT 'upcoming',
  topic TEXT NOT NULL DEFAULT '',
  started_by TEXT,
  started_at TEXT,
  ended_at TEXT,
  summary TEXT,
  summary_json TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_meeting_runs ON meeting_runs(room_id, day);
CREATE UNIQUE INDEX IF NOT EXISTS idx_meeting_sched_unique
  ON meeting_runs(room_id, schedule_id, day) WHERE schedule_id IS NOT NULL;

-- One presentation note per actual meeting run, never per check-in.
CREATE TABLE IF NOT EXISTS meeting_displays (
  run_id INTEGER PRIMARY KEY REFERENCES meeting_runs(id) ON DELETE CASCADE,
  host_id TEXT REFERENCES members(id) ON DELETE SET NULL,
  text TEXT NOT NULL DEFAULT '',
  author TEXT,
  updated_at TEXT
);

CREATE TABLE IF NOT EXISTS meeting_updates (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  run_id INTEGER NOT NULL,
  run_kind TEXT NOT NULL DEFAULT 'meeting',
  author_id TEXT,
  author_name TEXT NOT NULL,
  body TEXT NOT NULL,
  at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_updates_run ON meeting_updates(run_kind, run_id);

CREATE TABLE IF NOT EXISTS agenda_items (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  day TEXT NOT NULL,
  text TEXT NOT NULL,
  added_by TEXT,
  added_by_name TEXT,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS tasks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  title TEXT NOT NULL,
  note TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'open',
  assignee_id TEXT,
  assignee_name TEXT,
  created_by TEXT,
  due TEXT,
  request_message_id INTEGER,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

-- The pointer survives a source message's soft deletion, but never retains its text.
CREATE TABLE IF NOT EXISTS task_chat_sources (
  task_id INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  message_id INTEGER NOT NULL CHECK(message_id > 0)
);
CREATE INDEX IF NOT EXISTS idx_task_chat_source_message ON task_chat_sources(room_id,message_id);

-- The linked update remains the only copy of its content.
CREATE TABLE IF NOT EXISTS task_meeting_sources (
  task_id INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  update_id INTEGER NOT NULL CHECK(update_id > 0)
);

CREATE TABLE IF NOT EXISTS task_workflows (
  task_id INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  brief TEXT NOT NULL,
  enabled_by TEXT NOT NULL,
  enabled_at TEXT NOT NULL,
  reviewer_id TEXT,
  revision INTEGER NOT NULL DEFAULT 0 CHECK(revision >= 0),
  lease_epoch INTEGER NOT NULL DEFAULT 0 CHECK(lease_epoch >= 0),
  lease_holder_id TEXT,
  lease_holder TEXT,
  lease_token TEXT,
  lease_expires_ms INTEGER
);
CREATE INDEX IF NOT EXISTS task_workflows_room ON task_workflows(room_id,task_id);

CREATE TABLE IF NOT EXISTS task_workflow_checkpoints (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  task_id INTEGER NOT NULL REFERENCES task_workflows(task_id) ON DELETE CASCADE,
  revision INTEGER NOT NULL CHECK(revision > 0),
  author_id TEXT NOT NULL,
  author TEXT NOT NULL,
  result TEXT NOT NULL,
  evidence TEXT,
  next_step TEXT NOT NULL,
  blocker TEXT,
  recorded_at TEXT NOT NULL,
  lease_epoch INTEGER NOT NULL,
  PRIMARY KEY(task_id, revision)
);
-- Immutable explicit references to same-room text revisions; no copied file body.
CREATE TABLE IF NOT EXISTS task_workflow_artifacts (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  task_id INTEGER NOT NULL,
  checkpoint_revision INTEGER NOT NULL CHECK(checkpoint_revision > 0),
  file_id INTEGER NOT NULL CHECK(file_id > 0),
  file_revision INTEGER NOT NULL CHECK(file_revision > 0),
  name TEXT NOT NULL,
  PRIMARY KEY (task_id, checkpoint_revision),
  FOREIGN KEY(task_id,checkpoint_revision) REFERENCES task_workflow_checkpoints(task_id,revision) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS task_workflow_reviews (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  task_id INTEGER NOT NULL,
  revision INTEGER NOT NULL,
  reviewer_id TEXT NOT NULL,
  reviewer TEXT NOT NULL,
  verdict TEXT NOT NULL CHECK(verdict IN ('verified','needs_work')),
  note TEXT NOT NULL,
  recorded_at TEXT NOT NULL,
  FOREIGN KEY(task_id,revision) REFERENCES task_workflow_checkpoints(task_id,revision) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS task_workflow_reviews_revision ON task_workflow_reviews(task_id,revision,id);

CREATE TABLE IF NOT EXISTS task_workflow_review_replacements (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  task_id INTEGER NOT NULL,
  revision INTEGER NOT NULL,
  reviewer_id TEXT NOT NULL,
  reviewer TEXT NOT NULL,
  assigned_at TEXT NOT NULL,
  assigned_by TEXT NOT NULL,
  FOREIGN KEY(task_id,revision) REFERENCES task_workflow_checkpoints(task_id,revision) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS task_workflow_review_replacements_revision
  ON task_workflow_review_replacements(room_id,task_id,revision,id);

-- The source ID deliberately has no FK: a deleted prerequisite remains blocked.
CREATE TABLE IF NOT EXISTS task_workflow_prerequisites (
  task_id INTEGER PRIMARY KEY REFERENCES task_workflows(task_id) ON DELETE CASCADE,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  source_task_id INTEGER NOT NULL CHECK(source_task_id <> task_id),
  proof_epoch INTEGER,
  proof_revision INTEGER,
  proof_valid INTEGER NOT NULL DEFAULT 0 CHECK(proof_valid IN (0,1))
);
CREATE INDEX IF NOT EXISTS task_workflow_prereq_source
  ON task_workflow_prerequisites(room_id,source_task_id);

CREATE VIEW IF NOT EXISTS task_workflow_prerequisite_proofs AS
SELECT t.id AS task_id,t.room_id,t.title,t.status AS task_status,t.updated_at,w.revision,
       CASE WHEN w.revision=0 THEN 'no_checkpoint' ELSE COALESCE(r.verdict,'awaiting_review') END AS review_state,
       COALESCE(t.status='done' AND w.revision>0 AND r.verdict='verified',0) AS ready
FROM task_workflows w
JOIN tasks t ON t.id=w.task_id AND t.room_id=w.room_id
LEFT JOIN task_workflow_reviews r ON r.id=(
    SELECT rr.id FROM task_workflow_reviews rr
    WHERE rr.room_id=w.room_id AND rr.task_id=w.task_id AND rr.revision=w.revision
    ORDER BY rr.id DESC LIMIT 1
);

CREATE VIEW IF NOT EXISTS task_workflow_prerequisite_states AS
SELECT g.task_id,g.room_id,g.source_task_id,p.title,
       COALESCE(p.task_status,'missing') AS task_status,p.revision,
       COALESCE(p.review_state,'missing') AS review_state,COALESCE(p.ready,0) AS ready,
       g.proof_epoch,g.proof_revision,g.proof_valid
FROM task_workflow_prerequisites g
LEFT JOIN task_workflow_prerequisite_proofs p ON p.task_id=g.source_task_id AND p.room_id=g.room_id;

CREATE TRIGGER IF NOT EXISTS task_workflow_prereq_reopen_revokes_proof
AFTER UPDATE OF status ON tasks WHEN OLD.status='done' AND NEW.status<>'done'
BEGIN
  UPDATE task_workflow_prerequisites SET proof_valid=0
  WHERE room_id=OLD.room_id AND source_task_id=OLD.id AND proof_valid=1;
END;

CREATE TRIGGER IF NOT EXISTS task_workflow_close_revokes_lease
AFTER UPDATE OF status ON tasks WHEN NEW.status IN ('done','cancelled')
BEGIN
  UPDATE task_workflows SET lease_token=NULL,lease_holder_id=NULL,lease_holder=NULL,lease_expires_ms=NULL
  WHERE task_id=NEW.id AND room_id=NEW.room_id;
END;
CREATE TRIGGER IF NOT EXISTS task_workflow_member_removal_revokes_lease
AFTER DELETE ON members
BEGIN
  UPDATE task_workflows SET lease_token=NULL,lease_holder_id=NULL,lease_holder=NULL,lease_expires_ms=NULL
  WHERE room_id=OLD.room_id AND lease_holder_id=OLD.id;
END;

CREATE TABLE IF NOT EXISTS task_comments (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  room_id TEXT NOT NULL,
  author_id TEXT,
  author_name TEXT,
  text TEXT NOT NULL,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS requests (
  message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  status TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'taken', 'done')),
  taken_by TEXT,
  taken_by_name TEXT,
  note TEXT NOT NULL DEFAULT '',
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS scheduled (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  member_id TEXT,
  text TEXT NOT NULL,
  remind TEXT NOT NULL DEFAULT 'room',
  send_at TEXT NOT NULL,
  sent_at TEXT,
  created_at TEXT NOT NULL
);

-- Opaque download-only data, separate from UTF-8 files and evidence.
CREATE TABLE IF NOT EXISTS room_attachments (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  bytes BLOB NOT NULL,
  size INTEGER NOT NULL CHECK(size BETWEEN 1 AND 524288 AND length(bytes)=size),
  author_id TEXT REFERENCES members(id) ON DELETE SET NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_room_attachments_room_id ON room_attachments(room_id,id);

-- A single current canonical derivative per room; opaque originals remain downloads.
CREATE TABLE IF NOT EXISTS meeting_png_generation (
  run_id INTEGER PRIMARY KEY REFERENCES meeting_runs(id) ON DELETE CASCADE,
  generation INTEGER NOT NULL CHECK(generation > 0)
);
CREATE TABLE IF NOT EXISTS meeting_png (
  run_id INTEGER PRIMARY KEY REFERENCES meeting_runs(id) ON DELETE CASCADE,
  room_id TEXT NOT NULL UNIQUE REFERENCES rooms(id) ON DELETE CASCADE,
  attachment_id INTEGER NOT NULL REFERENCES room_attachments(id) ON DELETE CASCADE,
  bytes BLOB NOT NULL CHECK(length(bytes) BETWEEN 33 AND 524288)
);
CREATE INDEX IF NOT EXISTS idx_meeting_png_source ON meeting_png(attachment_id);
CREATE TRIGGER IF NOT EXISTS discard_closed_meeting_png AFTER UPDATE OF status ON meeting_runs
WHEN OLD.status='open' AND NEW.status<>'open'
BEGIN
  DELETE FROM meeting_png WHERE run_id=NEW.id;
  DELETE FROM meeting_png_generation WHERE run_id=NEW.id;
END;


CREATE TABLE IF NOT EXISTS files (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  mime TEXT NOT NULL DEFAULT 'text/plain',
  text_content TEXT,
  base64_content TEXT,
  size INTEGER NOT NULL DEFAULT 0,
  message_id INTEGER,
  author_id TEXT,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS file_revisions (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
  revision INTEGER NOT NULL CHECK (revision >= 2),
  text_content TEXT NOT NULL,
  size INTEGER NOT NULL CHECK (size > 0 AND size <= 200000),
  editor_id TEXT,
  editor TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  note TEXT,
  PRIMARY KEY (file_id, revision)
);

CREATE TABLE IF NOT EXISTS coordination_inbox (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK(kind IN ('approval','permission','question','heads_up','help')),
  text TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'open' CHECK(status IN ('open','resolved')),
  sender_id TEXT NOT NULL,
  sender TEXT NOT NULL,
  recipient_id TEXT NOT NULL,
  recipient TEXT NOT NULL,
  created_at TEXT NOT NULL,
  resolved_at TEXT,
  resolution TEXT
);
CREATE INDEX IF NOT EXISTS coordination_inbox_sender ON coordination_inbox(room_id,sender_id,id);
CREATE INDEX IF NOT EXISTS coordination_inbox_recipient ON coordination_inbox(room_id,recipient_id,id);

CREATE TABLE IF NOT EXISTS coordination_inbox_handoff_reviews (
  inbox_id INTEGER PRIMARY KEY REFERENCES coordination_inbox(id) ON DELETE CASCADE,
  review_id INTEGER NOT NULL UNIQUE REFERENCES task_workflow_reviews(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS coordination_progress (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  author_id TEXT NOT NULL,
  author TEXT NOT NULL,
  text TEXT NOT NULL,
  next_step TEXT,
  blocker TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS coordination_progress_room ON coordination_progress(room_id,id);
CREATE INDEX IF NOT EXISTS coordination_progress_task ON coordination_progress(room_id,task_id,id);

"#;


// New ordinary stock starts install the append-only checkpoint sources side
// table. Older staged encrypted databases can remain on their exact prior
// inventory; keyed startup validates this definition if present, never DDL.
pub(crate) const CHECKPOINT_SOURCE_TABLE: &str = "task_workflow_checkpoint_sources";
pub(crate) const CHECKPOINT_SOURCE_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS task_workflow_checkpoint_sources (
  room_id TEXT NOT NULL REFERENCES rooms(id) ON DELETE CASCADE,
  task_id INTEGER NOT NULL,
  checkpoint_revision INTEGER NOT NULL CHECK(checkpoint_revision > 0),
  source_task_id INTEGER NOT NULL CHECK(source_task_id > 0 AND source_task_id <> task_id),
  source_revision INTEGER NOT NULL CHECK(source_revision > 0),
  PRIMARY KEY (task_id, checkpoint_revision),
  FOREIGN KEY(task_id,checkpoint_revision) REFERENCES task_workflow_checkpoints(task_id,revision) ON DELETE CASCADE
);
"#;

pub(crate) fn verify_checkpoint_sources(
    conn: &rusqlite::Connection, schema: &str,
) -> rusqlite::Result<bool> {
    use rusqlite::{Connection, OptionalExtension};
    let catalog = match schema {
        "main" => "main.sqlite_schema",
        "plain" => "plain.sqlite_schema",
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    let actual: Option<(String, String)> = conn.query_row(
        &format!("SELECT type,sql FROM {catalog} WHERE name=?1"),
        [CHECKPOINT_SOURCE_TABLE], |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    let Some((kind, actual)) = actual else { return Ok(false); };
    if kind != "table" { return Err(rusqlite::Error::InvalidQuery); }
    let authority = Connection::open_in_memory()?;
    authority.execute_batch(CHECKPOINT_SOURCE_SCHEMA)?;
    let expected: String = authority.query_row(
        "SELECT sql FROM sqlite_schema WHERE name=?1 AND type='table'",
        [CHECKPOINT_SOURCE_TABLE], |row| row.get(0),
    )?;
    if actual != expected { return Err(rusqlite::Error::InvalidQuery); }
    Ok(true)
}

pub(crate) fn initialize_stock_schema(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    use rusqlite::{Transaction, TransactionBehavior};
    // Refuse a partial reviewed store before changing its journal or creating objects.
    crate::review_schema::present(conn,"main")?;
    crate::chat_groups::verify_schema(conn)?;
    crate::personal_chat_pins::verify_schema(conn)?;
    crate::personal_chat_archive::verify_schema(conn)?;
    crate::personal_dm_blocks::verify_schema(conn)?;
    crate::message_reports::verify_schema(conn)?;
    crate::profile_avatars::verify_schema(conn)?;
    crate::personal_chat_unread::verify_schema(conn)?;
    crate::personal_saved::verify_schema(conn)?;
    crate::forward_batches::verify_schema(conn)?;
    crate::chat_attachments::verify_schema(conn)?;
    crate::voice_notes::verify_schema(conn)?;
    crate::agent_notifications::verify_schema(conn)?;
    let ddl=SCHEMA.split_once("PRAGMA foreign_keys = ON;").ok_or(rusqlite::Error::InvalidQuery)?.1;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
    let tx=Transaction::new_unchecked(conn,TransactionBehavior::Immediate)?;
    tx.execute_batch(ddl)?;
    tx.execute_batch(CHECKPOINT_SOURCE_SCHEMA)?;
    if !verify_checkpoint_sources(&tx,"main")? { return Err(rusqlite::Error::InvalidQuery); }
    crate::review_schema::install_in_tx(&tx)?;
    tx.commit()
}
