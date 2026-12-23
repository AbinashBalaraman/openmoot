//! Explicit Linux-only opening of an already exported SQLCipher database.
//! Key custody stays here; app operations use a verified SQLite connection.
use crate::engine::Engine;
use rusqlite::{params, Connection, OpenFlags};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

const EXPECTED_CIPHER: &str = "4.22.0";
const BUSY_ERROR: &str = "This encrypted file is already in use by OpenMoot. Stop that instance and retry.";
const KEY_ERROR: &str = "Supply an inherited, readable private database-key descriptor.";
const DB_ERROR: &str = "Could not verify the existing encrypted database with the supplied key.";
const ROOM_ERROR: &str = "The encrypted database does not contain the expected room with one matching owner.";
const PROVIDER_ERROR: &str = "The approved system SQLCipher 4.22.0 OpenSSL provider is required.";

pub(super) struct Key([u8; 66]);

pub(super) struct GuardedRoom {
    pub conn: Connection,
    // Keeps a lock on this file for the lifetime of the serving/maintenance
    // operation. Vendor utilities don't participate; operators still must
    // keep all writers stopped while carrying out offline maintenance.
    pub lock: File,
}

impl Drop for Key {
    fn drop(&mut self) {
        // Avoid leaving this temporary application buffer populated. The
        // provider still owns its connection state until the connection closes.
        for byte in &mut self.0 {
            unsafe { core::ptr::write_volatile(byte, 0) }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

pub(super) fn take_key(fd: i32) -> Result<Key, String> {
    if fd < 3 {
        return Err(KEY_ERROR.into());
    }
    // One owner from command-line startup, before worker creation. Establish
    // that fd is open, mark it CLOEXEC, and immediately transfer ownership.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0 {
        return Err(KEY_ERROR.into());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    let meta = file.metadata().map_err(|_| KEY_ERROR.to_string())?;
    let uid = unsafe { libc::geteuid() };
    if !meta.is_file() || meta.mode() & 0o077 != 0 || (meta.uid() != uid && meta.uid() != 0) {
        return Err(KEY_ERROR.into());
    }
    let mut key = Key([0; 66]);
    let mut len = 0;
    let mut input = file.take(key.0.len() as u64);
    while len < key.0.len() {
        let got = input.read(&mut key.0[len..]).map_err(|_| KEY_ERROR.to_string())?;
        if got == 0 { break; }
        len += got;
    }
    drop(input);
    if !matches!(len, 64 | 65) || (len == 65 && key.0[64] != b'\n')
        || !key.0[..64].iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(KEY_ERROR.into());
    }
    Ok(key)
}

fn private_existing(path: &Path) -> Result<File, String> {
    let parent = path.parent().ok_or_else(|| DB_ERROR.to_string())?;
    if !path.is_absolute() || fs::canonicalize(path).ok().as_deref() != Some(path) {
        return Err(DB_ERROR.into());
    }
    let uid = unsafe { libc::geteuid() };
    let private = |meta: &fs::Metadata| meta.uid() == uid && meta.mode() & 0o077 == 0;
    let parent_meta = fs::symlink_metadata(parent).map_err(|_| DB_ERROR.to_string())?;
    let file_meta = fs::symlink_metadata(path).map_err(|_| DB_ERROR.to_string())?;
    if !parent_meta.is_dir() || !private(&parent_meta)
        || !file_meta.is_file() || !private(&file_meta) || file_meta.len() == 0 || file_meta.nlink() != 1
    {
        return Err(DB_ERROR.into());
    }
    let mut header = [0_u8; 16];
    let mut file = OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC).open(path)
        .map_err(|_| DB_ERROR.to_string())?;
    let actual = file.metadata().map_err(|_| DB_ERROR.to_string())?;
    if actual.dev() != file_meta.dev() || actual.ino() != file_meta.ino()
        || !private(&actual) || actual.nlink() != 1
    {
        return Err(DB_ERROR.into());
    }
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(BUSY_ERROR.into());
    }
    file.read_exact(&mut header).map_err(|_| DB_ERROR.to_string())?;
    if &header == b"SQLite format 3\0" {
        return Err(DB_ERROR.into());
    }
    // Don't follow an existing sidecar through a different trust boundary.
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        match fs::symlink_metadata(name) {
            Ok(m) if m.is_file() && private(&m) && m.nlink() == 1 => {},
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {},
            _ => return Err(DB_ERROR.into()),
        }
    }
    Ok(file)
}

fn provider_connection(path: &Path, key: &Key, access: OpenFlags) -> Result<Connection, String> {
    let flags = access | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_NOFOLLOW | OpenFlags::SQLITE_OPEN_URI;
    let conn = Connection::open_with_flags(path, flags).map_err(|_| DB_ERROR.to_string())?;
    // SQLCipher must see the key on this exact sqlite3 handle before the first
    // page/schema read. It interprets this ASCII secret as a passphrase and
    // applies its normal KDF; no raw-key syntax or compatibility flags.
    let rc = unsafe { rusqlite::ffi::sqlite3_key(conn.handle(), key.0.as_ptr().cast(), 64) };
    if rc != rusqlite::ffi::SQLITE_OK {
        return Err(DB_ERROR.into());
    }
    let version: String = conn.query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .map_err(|_| PROVIDER_ERROR.to_string())?;
    let provider: String = conn.query_row("PRAGMA cipher_provider", [], |r| r.get(0))
        .map_err(|_| PROVIDER_ERROR.to_string())?;
    if version != format!("{EXPECTED_CIPHER} community")
        || !provider.eq_ignore_ascii_case("openssl")
    {
        return Err(PROVIDER_ERROR.into());
    }
    let plaintext: String = conn.query_row("PRAGMA cipher_plaintext_header_size", [], |r| r.get(0))
        .map_err(|_| PROVIDER_ERROR.to_string())?;
    if plaintext != "0" {
        return Err(PROVIDER_ERROR.into());
    }
    Ok(conn)
}

pub(super) fn open_for_stage(path: &Path, key: &Key, read_only: bool) -> rusqlite::Result<Connection> {
    let access = if read_only { OpenFlags::SQLITE_OPEN_READ_ONLY } else { OpenFlags::SQLITE_OPEN_READ_WRITE };
    provider_connection(path, key, access).map_err(|_| rusqlite::Error::InvalidQuery)
}

pub(super) fn open_guarded(path: &Path, room: &str, key: &Key, read_only: bool) -> Result<GuardedRoom, String> {
    let lock = private_existing(path)?;
    let access = if read_only { OpenFlags::SQLITE_OPEN_READ_ONLY } else { OpenFlags::SQLITE_OPEN_READ_WRITE };
    let conn = provider_connection(path, key, access)?;
    conn.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;")
        .map_err(|_| DB_ERROR.to_string())?;
    let memory: i32 = conn.query_row("PRAGMA temp_store", [], |r| r.get(0)).map_err(|_| DB_ERROR.to_string())?;
    if memory != 2 {
        return Err(DB_ERROR.into());
    }
    let tables: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN
         ('rooms','members','tasks','human_guests','observer_access','guest_invitations','task_workflows',
          'room_attachments','meeting_png_generation','meeting_png')",
        [], |r| r.get(0)).map_err(|_| DB_ERROR.to_string())?;
    // The pinned provider returns a SQLite TEXT scalar, not INTEGER.
    let active: String = conn.query_row("PRAGMA cipher_status", [], |r| r.get(0))
        .map_err(|_| DB_ERROR.to_string())?;
    if tables != 10 || active != "1" {
        return Err(DB_ERROR.into());
    }
    let owner: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM rooms r JOIN members m ON m.room_id=r.id
           WHERE r.code=?1 COLLATE BINARY AND m.kind='owner'
             AND length(r.key)>0 AND typeof(r.key)='text' AND m.api_key=r.key
             AND (SELECT count(*) FROM members x WHERE x.room_id=r.id AND x.kind='owner')=1)",
        params![room], |r| r.get(0)).map_err(|_| DB_ERROR.to_string())?;
    if !owner {
        return Err(ROOM_ERROR.into());
    }
    // An older staged profile may omit the optional checkpoint source table.
    // Validate its canonical shape if present without migrating ciphertext.
    crate::db::verify_checkpoint_sources(&conn,"main").map_err(|_| DB_ERROR.to_string())?;
    // The supported input is an offline export of the current schema. Do not
    // run SCHEMA here: startup does not initialize or migrate ciphertext.
    crate::review_schema::present(&conn,"main").map_err(|_| DB_ERROR.to_string())?;
    Ok(GuardedRoom { conn, lock })
}

// The valid DDL alone does not make a usable reviewed store. A complete
// offline migration leaves exactly one immutable, integer history boundary.
fn verify_review_boundary(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT count(*)=1 AND count(CASE WHEN singleton=1
            AND typeof(message_id)='integer' AND message_id>=0 THEN 1 END)=1
         FROM conversation_history_boundary",
        [], |row| row.get(0),
    )
}

pub(super) fn open_expected(path: &str, room: &str, key_fd: i32) -> Result<(Engine, File), String> {
    let key = take_key(key_fd)?;
    let GuardedRoom {conn, lock} = open_guarded(Path::new(path), room, &key, false)?;
    if !crate::staged_encryption::verify_room_packages_profile(&conn).is_ok_and(|p|p.has_review()) {
        return Err("This encrypted database must be upgraded on a new offline copy using upgrade-review-copy; no changes were made.".into());
    }
    if !verify_review_boundary(&conn).is_ok_and(|valid| valid) {
        return Err("This encrypted database has an incomplete review boundary; keep the original and restore a verified offline copy.".into());
    }
    Ok((Engine {conn, offset_ms: 0, last_tick: Default::default()}, lock))
}

#[cfg(test)]
mod review_boundary_tests {
    use super::*;
    #[test]
    fn keyed_serve_needs_the_committed_history_singleton() {
        let conn=Connection::open_in_memory().unwrap();
        conn.execute_batch(crate::db::SCHEMA).unwrap();
        conn.execute_batch(crate::chat::CHAT_SCHEMA).unwrap();
        // A synthetic schema fixture intentionally stopped before its
        // normal one-time backfill is not ready to serve.
        assert!(!verify_review_boundary(&conn).unwrap());
        crate::chat::migrate(&conn).unwrap();
        assert!(verify_review_boundary(&conn).unwrap());
        assert_eq!(conn.query_row("SELECT message_id FROM conversation_history_boundary",[],|r|r.get::<_,i64>(0)).unwrap(),0);
    }
}
