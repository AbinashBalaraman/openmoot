//! Operator-only, cold standalone snapshot -> new encrypted sibling.
//! Deliberately not a CLI, serving path, general DB import, or key-custody implementation.
//! Call only after stopping writers, using operator-controlled local storage.
#![cfg(unix)]

pub(super) mod cold_encrypted_copy;
mod packages_profile;
pub use packages_profile::{verify_room_packages_profile, RoomPackagesProfile};

use rusqlite::{params, Connection, DatabaseName};
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageOpen {
    /// Open this exact existing zero-length file read/write, without CREATE.
    FreshExisting,
    /// Open this exact existing file SQLite READ_ONLY, without CREATE.
    VerifyExistingReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
#[allow(dead_code)] // Typed checks and tests support all SQLite metadata values.
pub enum AutoVacuum {
    None = 0,
    Full = 1,
    Incremental = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StageSchema {
    pub user_version: i32,
    pub auto_vacuum: AutoVacuum,
}

pub struct StageExpectation<'a> {
    pub room_code: &'a str,
    pub owner_id: &'a str,
    pub schema: StageSchema,
}

#[derive(Debug, PartialEq, Eq)]
pub struct StageReceipt {
    pub bytes: u64,
    pub schema: StageSchema,
}

/// Stable categories only: never emit Sqlite diagnostics, a key or any SQL/data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageError {
    Source,
    Destination,
    Identity,
    Schema,
    KeyedFactory,
    Verify,
    Export,
    Changed,
    /// The verified ciphertext link already exists; directory fsync failed.
    /// Do not automatically delete a destination or treat it as durable.
    PublishedButNotDurable,
}

impl fmt::Display for StageError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Source => "Use a completed private standalone plaintext OpenMoot snapshot; stop all writers first.",
            Self::Destination => "Choose a new file in a private existing local directory owned by the snapshot owner.",
            Self::Identity => "The snapshot did not contain the exact expected room and consistent owner.",
            Self::Schema => "The snapshot schema metadata does not match the explicit expectation.",
            Self::KeyedFactory => "The approved SQLCipher connection was not keyed for the exact staged file.",
            Self::Verify => "The snapshot or staged encrypted file did not pass verification.",
            Self::Export => "SQLCipher could not stage and close the encrypted snapshot.",
            Self::Changed => "The source or staging file changed during export. Nothing was published.",
            Self::PublishedButNotDurable => "The verified encrypted link exists but directory sync failed. Stop and verify the file before using it.",
        })
    }
}

impl std::error::Error for StageError {}

type Result<T> = std::result::Result<T, StageError>;

#[derive(Eq, PartialEq)]
struct Fingerprint {
    device: u64,
    inode: u64,
    owner_uid: u32,
    links: u64,
    bytes: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

fn fingerprint(m: &Metadata) -> Fingerprint {
    Fingerprint {
        device: m.dev(),
        inode: m.ino(),
        owner_uid: m.uid(),
        links: m.nlink(),
        bytes: m.len(),
        mtime: (m.mtime(), m.mtime_nsec()),
        ctime: (m.ctime(), m.ctime_nsec()),
    }
}

fn absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut raw: OsString = path.as_os_str().into();
    raw.push(suffix);
    raw.into()
}

const SIDECARS: &[&str] = &["-wal", "-shm", "-journal"];

fn clean_sidecars(path: &Path) -> bool {
    SIDECARS.iter().all(|suffix| absent(&sidecar(path, suffix)))
}

fn private(m: &Metadata) -> bool {
    m.mode() & 0o077 == 0
}

fn canonical_local(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some()
        && fs::canonicalize(path).is_ok_and(|resolve| resolve == path)
}

fn source_stamp(path: &Path) -> Result<Fingerprint> {
    let meta = fs::symlink_metadata(path).map_err(|_| StageError::Source)?;
    if !canonical_local(path) || !meta.is_file() || !private(&meta) || meta.nlink() != 1
        || !clean_sidecars(path) || meta.len() < 100
    {
        return Err(StageError::Source);
    }
    let mut header = [0; 100];
    let mut file = File::open(path).map_err(|_| StageError::Source)?;
    if fingerprint(&file.metadata().map_err(|_| StageError::Source)?) != fingerprint(&meta) {
        return Err(StageError::Source);
    }
    file.read_exact(&mut header).map_err(|_| StageError::Source)?;
    // SQLite header bytes 18/19: legacy rollback format, not a raw WAL main.
    if &header[..16] != b"SQLite format 3\0" || header[18..20] != [1, 1] {
        return Err(StageError::Source);
    }
    Ok(fingerprint(&meta))
}

struct StageDir {
    dir: PathBuf,
    file: PathBuf,
    owner_uid: u32,
}

impl StageDir {
    fn reserve(parent: &Path, source_uid: u32) -> Result<Self> {
        let root = fs::symlink_metadata(parent).map_err(|_| StageError::Destination)?;
        if !canonical_local(parent) || !root.is_dir() || !private(&root) || root.uid() != source_uid {
            return Err(StageError::Destination);
        }
        for _ in 0..4 {
            let dir = parent.join(format!(".openmoot-encrypted-{}", crate::engine::random_hex(12)));
            match DirBuilder::new().mode(0o700).create(&dir) {
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(StageError::Destination),
                Ok(()) => {}
            }
            let work = Self { file: dir.join("encrypted.db"), dir, owner_uid: root.uid() };
            let f = OpenOptions::new().write(true).create_new(true).mode(0o600)
                .open(&work.file).map_err(|_| StageError::Destination)?;
            let m = f.metadata().map_err(|_| StageError::Destination)?;
            if !m.is_file() || m.len() != 0 || m.mode() & 0o777 != 0o600 || m.uid() != work.owner_uid || m.nlink() != 1 {
                return Err(StageError::Destination);
            }
            return Ok(work);
        }
        Err(StageError::Destination)
    }
}

impl Drop for StageDir {
    fn drop(&mut self) {
        for suffix in SIDECARS {
            let _ = fs::remove_file(sidecar(&self.file, suffix));
        }
        let _ = fs::remove_file(&self.file);
        let _ = fs::remove_dir(&self.dir);
    }
}

fn readonly_uri(path: &Path) -> String {
    let mut uri = "file:".to_string();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~') {
            uri.push(char::from(b));
        } else {
            use std::fmt::Write;
            let _ = write!(uri, "%{b:02X}");
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    uri
}

fn attach_source(conn: &Connection, source: &Path) -> Result<()> {
    conn.execute("ATTACH DATABASE ?1 AS plain KEY ''", [readonly_uri(source)])
        .map_err(|_| StageError::Source)?;
    if conn.is_readonly(DatabaseName::Attached("plain")).ok() != Some(true) {
        return Err(StageError::Source);
    }
    Ok(())
}

fn key_receipt(conn: &Connection, file: &Path, mode: StageOpen) -> Result<()> {
    let read_only = mode == StageOpen::VerifyExistingReadOnly;
    if conn.path().map(Path::new) != Some(file)
        || conn.is_readonly(DatabaseName::Main).ok() != Some(read_only)
        // These SQLCipher 4.22.0 PRAGMAs return SQLite TEXT via
        // sqlcipher_vdbe_return_string, unlike the integer core PRAGMAs below.
        || conn.query_row("PRAGMA cipher_status", [], |r| r.get::<_, String>(0)).ok().as_deref() != Some("1")
        || conn.query_row("PRAGMA cipher_plaintext_header_size", [], |r| r.get::<_, String>(0)).ok().as_deref() != Some("0")
        || conn.query_row("PRAGMA cipher_provider", [], |r| r.get::<_, String>(0)).ok().as_deref() != Some("openssl")
    {
        return Err(StageError::KeyedFactory);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Db {
    Main,
    Source,
}

impl Db {
    fn name(self) -> &'static str {
        match self { Self::Main => "main", Self::Source => "plain" }
    }
}

fn verify_metadata(conn: &Connection, db: Db, schema: StageSchema) -> Result<()> {
    for (name, expected) in [
        ("user_version", i64::from(schema.user_version)),
        ("auto_vacuum", i64::from(schema.auto_vacuum as i32)),
        ("application_id", 0),
    ] {
        if conn.query_row(&format!("PRAGMA {}.{name}", db.name()), [], |r| r.get::<_, i64>(0)).ok() != Some(expected) {
            return Err(StageError::Schema);
        }
    }
    Ok(())
}

fn verify_identity(conn: &Connection, db: Db, expected: &StageExpectation<'_>) -> Result<()> {
    let alias = db.name();
    let tables = conn.query_row(
        "SELECT count(*) FROM pragma_table_list WHERE schema=?1 AND type='table' AND name IN ('rooms','members','tasks')",
        [alias], |r| r.get::<_, i64>(0),
    ).map_err(|_| StageError::Identity)?;
    if tables != 3 { return Err(StageError::Identity); }
    // The expected owner member ID isn't a key. Verify owner-key consistency
    // inside SQLite; never retrieve, serialize, print, or bind the room key.
    let valid = conn.query_row(
        &format!("SELECT EXISTS(
                    SELECT 1 FROM {alias}.rooms r JOIN {alias}.members m ON m.room_id=r.id
                    WHERE r.code=?1 COLLATE BINARY AND m.id=?2 COLLATE BINARY
                    AND m.kind='owner' AND r.key<>'' AND m.api_key=r.key
                    AND (SELECT count(*) FROM {alias}.members only_owner WHERE only_owner.room_id=r.id AND only_owner.kind='owner')=1
                 )"),
        params![expected.room_code, expected.owner_id], |r| r.get::<_, bool>(0),
    ).map_err(|_| StageError::Identity)?;
    if !valid { return Err(StageError::Identity); }
    Ok(())
}

fn zero_rows(conn: &Connection, sql: &str) -> Result<()> {
    let mut stmt = conn.prepare(sql).map_err(|_| StageError::Verify)?;
    let mut rows = stmt.query([]).map_err(|_| StageError::Verify)?;
    if rows.next().map_err(|_| StageError::Verify)?.is_some() {
        return Err(StageError::Verify);
    }
    Ok(())
}

fn integrity(conn: &Connection, db: Db) -> Result<()> {
    let alias = db.name();
    let sql = format!("PRAGMA {alias}.integrity_check");
    let mut stmt = conn.prepare(&sql).map_err(|_| StageError::Verify)?;
    let mut rows = stmt.query([]).map_err(|_| StageError::Verify)?;
    let first = rows.next().map_err(|_| StageError::Verify)?.ok_or(StageError::Verify)?;
    if first.get::<_, String>(0).map_err(|_| StageError::Verify)? != "ok"
        || rows.next().map_err(|_| StageError::Verify)?.is_some()
    {
        return Err(StageError::Verify);
    }
    zero_rows(conn, &format!("PRAGMA {alias}.foreign_key_check"))
}

fn enforce_safe_connection(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY;")
        .map_err(|_| StageError::Verify)?;
    for (sql, want) in [
        ("PRAGMA trusted_schema", 0),
        ("PRAGMA foreign_keys", 1),
        ("PRAGMA temp_store", 2),
    ] {
        if conn.query_row(sql, [], |r| r.get::<_, i64>(0)).ok() != Some(want) {
            return Err(StageError::Verify);
        }
    }
    Ok(())
}

fn compare_identity_and_schema(conn: &Connection, profile: RoomPackagesProfile) -> Result<()> {
    // Fixed stock-table count guard, not a row-by-row proof of all work.
    // Never interpolate names or SQL supplied by either database.
    // The independent fixture separately compares every typed row and BLOB.
    const STOCK_COUNTS: &[&str] = &[
        "rooms", "members", "messages", "tasks", "task_workflow_checkpoints",
        "task_workflow_reviews", "files", "file_revisions", "room_attachments",
    ];
    let package = profile.has_packages().then_some(&"room_packages");
    let sources = profile.has_checkpoint_sources().then_some(&crate::db::CHECKPOINT_SOURCE_TABLE);
    for table in STOCK_COUNTS.iter().chain(package).chain(sources) {
        let ordinary = |alias: &str| conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_list WHERE schema=?1 AND name=?2 AND type='table')",
            [alias, *table], |r| r.get::<_, bool>(0),
        ).map_err(|_| StageError::Verify);
        if !ordinary("main")? || !ordinary("plain")? {
            return Err(StageError::Verify);
        }
        zero_rows(conn, &format!(
            "SELECT 1 WHERE (SELECT count(*) FROM main.{table}) <> (SELECT count(*) FROM plain.{table})"
        ))?;
    }
    for (a, b) in [("plain", "main"), ("main", "plain")] {
        if profile.has_review() {
            // Origin of identifiers is the compiled-in DDL, not external SQL.
            for (table,kind,_) in crate::review_schema::definitions().map_err(|_|StageError::Schema)? {
                if kind=="table" {
                    zero_rows(conn,&format!("SELECT * FROM {a}.{table} EXCEPT SELECT * FROM {b}.{table}"))?;
                }
            }
        }
        if profile.has_checkpoint_sources() {
            zero_rows(conn, &format!(
                "SELECT room_id,task_id,checkpoint_revision,source_task_id,source_revision
                 FROM {a}.task_workflow_checkpoint_sources
                 EXCEPT SELECT room_id,task_id,checkpoint_revision,source_task_id,source_revision
                 FROM {b}.task_workflow_checkpoint_sources"
            ))?;
        }
        zero_rows(conn, &format!(
            "SELECT type,name,tbl_name FROM {a}.sqlite_schema
             EXCEPT SELECT type,name,tbl_name FROM {b}.sqlite_schema"
        ))?;
        zero_rows(conn, &format!(
            "SELECT r.id,m.id FROM {a}.rooms r JOIN {a}.members m ON m.room_id=r.id WHERE m.kind='owner'
             EXCEPT SELECT r.id,m.id FROM {b}.rooms r JOIN {b}.members m ON m.room_id=r.id WHERE m.kind='owner'"
        ))?;
        zero_rows(conn, &format!(
            "SELECT name,seq FROM {a}.sqlite_sequence EXCEPT SELECT name,seq FROM {b}.sqlite_sequence"
        ))?;
    }
    Ok(())
}

fn publish_verified_stage(
    work: &StageDir,
    source: &Path,
    original: &Fingerprint,
    destination: &Path,
    parent: &Path,
    seal: &Fingerprint,
) -> Result<()> {
    let mut verify_file = File::open(&work.file).map_err(|_| StageError::Verify)?;
    let mut header = [0; 16];
    verify_file.read_exact(&mut header).map_err(|_| StageError::Verify)?;
    if &header == b"SQLite format 3\0" { return Err(StageError::Verify); }
    verify_file.sync_all().map_err(|_| StageError::Verify)?;
    if fingerprint(&verify_file.metadata().map_err(|_| StageError::Verify)?) != *seal
        || fingerprint(&fs::symlink_metadata(&work.file).map_err(|_| StageError::Verify)?) != *seal
        || !clean_sidecars(&work.file)
        || source_stamp(source).ok().as_ref() != Some(original)
    {
        return Err(StageError::Changed);
    }
    publish_new_path(work, destination, parent)
}

fn publish_new_path(work: &StageDir, destination: &Path, parent: &Path) -> Result<()> {
    let directory = File::open(parent).map_err(|_| StageError::Destination)?;
    let dir_meta = directory.metadata().map_err(|_| StageError::Destination)?;
    if !dir_meta.is_dir() || !private(&dir_meta) || dir_meta.uid() != work.owner_uid {
        return Err(StageError::Destination);
    }
    if !clean_sidecars(destination) { return Err(StageError::Destination); }
    fs::hard_link(&work.file, destination).map_err(|_| StageError::Destination)?;
    directory.sync_all().map_err(|_| StageError::PublishedButNotDurable)?;
    Ok(())
}

/// Requires an approved factory (normally compiled against qualified SQLCipher),
/// exact pinned schema/room information and quiesced local storage. Factory
/// must neither initialize OpenMoot nor change journaling settings before the
/// staged connection is handed over; it must enable URI handling to allow the
/// bound readonly source alias. No key reaches this function or any SQL here.
pub fn stage_encrypted<F>(
    source: &Path,
    destination: &Path,
    expected: StageExpectation<'_>,
    mut open_keyed: F,
) -> Result<StageReceipt>
where
    F: FnMut(&Path, StageOpen) -> rusqlite::Result<Connection>,
{
    if expected.room_code.is_empty() || expected.room_code.len() > 128
        || expected.owner_id.is_empty() || expected.owner_id.len() > 128
        || expected.schema.user_version < 0
    {
        return Err(StageError::Identity);
    }
    let original = source_stamp(source)?;
    let parent = destination.parent().ok_or(StageError::Destination)?;
    if !destination.is_absolute() || destination.to_str().is_none()
        || destination.file_name().is_none() || !absent(destination) || !clean_sidecars(destination)
    {
        return Err(StageError::Destination);
    }
    let work = StageDir::reserve(parent, original.owner_uid)?;
    let profile = {
        let mode = StageOpen::FreshExisting;
        let conn = open_keyed(&work.file, mode).map_err(|_| StageError::KeyedFactory)?;
        key_receipt(&conn, &work.file, mode)?;
        enforce_safe_connection(&conn)?;
        attach_source(&conn, source)?;
        verify_metadata(&conn, Db::Source, expected.schema)?;
        let profile = packages_profile::verify_inventory(&conn,Db::Source)?;
        verify_identity(&conn, Db::Source, &expected)?;
        integrity(&conn, Db::Source)?;
        let journal = conn.query_row("PRAGMA main.journal_mode=DELETE", [], |r| r.get::<_, String>(0))
            .map_err(|_| StageError::Export)?;
        if journal != "delete" { return Err(StageError::Export); }
        // Only typed integers; no user-supplied strings or key material.
        conn.execute_batch(&format!("PRAGMA main.synchronous=FULL; PRAGMA main.auto_vacuum={};", expected.schema.auto_vacuum as i32))
            .map_err(|_| StageError::Export)?;
        conn.query_row("SELECT sqlcipher_export('main','plain')", [], |_| Ok(()))
            .map_err(|_| StageError::Export)?;
        conn.execute_batch(&format!("PRAGMA main.user_version={}; DETACH DATABASE plain;", expected.schema.user_version))
            .map_err(|_| StageError::Export)?;
        conn.close().map_err(|_| StageError::Export)?;
        profile
    };
    if !clean_sidecars(&work.file) { return Err(StageError::Verify); }
    let completed = fs::symlink_metadata(&work.file).map_err(|_| StageError::Verify)?;
    if !completed.is_file() || completed.mode() & 0o777 != 0o600 || completed.len() < 100 || completed.uid() != work.owner_uid || completed.nlink() != 1 {
        return Err(StageError::Verify);
    }
    let seal = fingerprint(&completed);
    {
        let mode = StageOpen::VerifyExistingReadOnly;
        let conn = open_keyed(&work.file, mode).map_err(|_| StageError::KeyedFactory)?;
        key_receipt(&conn, &work.file, mode)?;
        enforce_safe_connection(&conn)?;
        conn.execute_batch("PRAGMA query_only=ON;").map_err(|_| StageError::Verify)?;
        verify_metadata(&conn, Db::Main, expected.schema)?;
        verify_identity(&conn, Db::Main, &expected)?;
        integrity(&conn, Db::Main)?;
        zero_rows(&conn, "PRAGMA main.cipher_integrity_check")?;
        attach_source(&conn, source)?;
        if verify_room_packages_profile(&conn)? != profile
            || packages_profile::verify_inventory(&conn,Db::Source)? != profile { return Err(StageError::Schema); }
        compare_identity_and_schema(&conn,profile)?;
        conn.close().map_err(|_| StageError::Verify)?;
    }
    publish_verified_stage(&work, source, &original, destination, parent, &seal)?;
    Ok(StageReceipt { bytes: completed.len(), schema: expected.schema })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::OpenFlags;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = fs::canonicalize(std::env::temp_dir()).unwrap()
                .join(format!("openmoot-stage-test-{}", crate::engine::random_hex(10)));
            DirBuilder::new().mode(0o700).create(&root).unwrap();
            Self(root)
        }

        fn source(&self) -> PathBuf {
            let path = self.0.join("known 'standalone'?%#.db");
            OpenOptions::new().create_new(true).write(true).mode(0o600).open(&path).unwrap();
            let db = Connection::open(&path).unwrap();
            db.execute_batch(
                "PRAGMA journal_mode=DELETE;
                 CREATE TABLE rooms(id TEXT PRIMARY KEY,code TEXT,key TEXT);
                 CREATE TABLE members(id TEXT PRIMARY KEY,room_id TEXT,kind TEXT,api_key TEXT);
                 CREATE TABLE tasks(id INTEGER PRIMARY KEY);
                 INSERT INTO rooms VALUES('fixture-room','fixture-code','synthetic-identity-marker');
                 INSERT INTO members VALUES('fixture-owner','fixture-room','owner','synthetic-identity-marker');"
            ).unwrap();
            db.close().unwrap();
            path
        }

        fn items(&self) -> usize {
            fs::read_dir(&self.0).unwrap().count()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn expectation() -> StageExpectation<'static> {
        StageExpectation {
            room_code: "fixture-code",
            owner_id: "fixture-owner",
            schema: StageSchema { user_version: 0, auto_vacuum: AutoVacuum::None },
        }
    }

    #[test]
    fn hard_link_and_source_sidecar_refuse_before_callback() {
        let holder = Fixture::new();
        let source = holder.source();
        let dest = holder.0.join("result");
        let alias = holder.0.join("unwanted-alias");
        let original = fs::read(&source).unwrap();
        fs::hard_link(&source, &alias).unwrap();
        let run = || stage_encrypted(&source, &dest, expectation(), |_, _| {
            panic!("unsafe source must not reach the trusted factory")
        });
        assert_eq!(run(), Err(StageError::Source));
        fs::remove_file(&alias).unwrap();
        for suffix in SIDECARS {
            let side = sidecar(&source, suffix);
            fs::write(&side, []).unwrap();
            assert_eq!(run(), Err(StageError::Source));
            fs::remove_file(&side).unwrap();
        }
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_eq!(holder.items(), 1);
    }

    #[test]
    fn wrong_factory_path_mode_or_key_never_publishes_or_echoes_inner_error() {
        let holder = Fixture::new();
        let source = holder.source();
        let dest = holder.0.join("result");
        let before = fs::read(&source).unwrap();
        for scenario in 0..4 {
            let mut visits = 0;
            let outcome = stage_encrypted(&source, &dest, expectation(), |file, mode| {
                visits += 1;
                assert_eq!(mode, StageOpen::FreshExisting);
                assert_eq!(fs::metadata(file).unwrap().len(), 0);
                assert_eq!(fs::metadata(file).unwrap().mode() & 0o777, 0o600);
                match scenario {
                    0 => Err(rusqlite::Error::InvalidParameterName("SYNTHETIC-SECRET-IN-INNER-ERROR".into())),
                    1 => Connection::open_with_flags(&source, OpenFlags::SQLITE_OPEN_READ_ONLY),
                    2 => Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY),
                    _ => Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE),
                }
            });
            assert_eq!(visits, 1);
            assert_eq!(outcome, Err(StageError::KeyedFactory));
            assert!(!outcome.unwrap_err().to_string().contains("SYNTHETIC"));
            assert_eq!(holder.items(), 1);
            assert!(absent(&dest));
        }
        assert_eq!(fs::read(&source).unwrap(), before);
    }

    #[test]
    fn expected_room_and_owner_checks_are_exact_and_secret_free() {
        let holder = Fixture::new();
        let source = holder.source();
        let conn = Connection::open_with_flags(&source, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(verify_identity(&conn, Db::Main, &expectation()), Ok(()));
        let mut check = expectation();
        check.room_code = "FIXTURE-CODE";
        assert_eq!(verify_identity(&conn, Db::Main, &check), Err(StageError::Identity));
        check.room_code = "fixture-code";
        check.owner_id = "wrong-owner";
        let e = verify_identity(&conn, Db::Main, &check).unwrap_err();
        assert_eq!(e, StageError::Identity);
        assert!(!e.to_string().contains("synthetic-identity-marker"));
        assert_eq!(verify_metadata(&conn, Db::Main, expectation().schema), Ok(()));
        check.schema.user_version = 12;
        assert_eq!(verify_metadata(&conn, Db::Main, check.schema), Err(StageError::Schema));
        let uri = readonly_uri(&source);
        assert!(uri.contains("%20%27standalone%27%3F%25%23.db?mode=ro&immutable=1"));
    }

    #[test]
    fn existing_and_late_destination_are_never_replaced() {
        let holder = Fixture::new();
        let source = holder.source();
        let dest = holder.0.join("result");
        let witness = b"existing path is unchanged";
        fs::write(&dest, witness).unwrap();
        assert_eq!(stage_encrypted(&source, &dest, expectation(), |_, _| {
            panic!("busy destination must not reach the key factory")
        }), Err(StageError::Destination));

        // Test publication primitive alone; fake sealed bytes are not an
        // encrypted success witness. Production calls this only after reopen.
        let stamp = source_stamp(&source).unwrap();
        let work = StageDir::reserve(&holder.0, stamp.owner_uid).unwrap();
        fs::write(&work.file, [82u8; 128]).unwrap();
        let seal = fingerprint(&fs::metadata(&work.file).unwrap());
        assert_eq!(publish_verified_stage(&work, &source, &stamp, &dest, &holder.0, &seal),
                   Err(StageError::Destination));
        assert_eq!(fs::read(&dest).unwrap(), witness);
    }

    #[test]
    fn post_verification_link_and_sidecar_changes_block_publication() {
        let holder = Fixture::new();
        let source = holder.source();
        let dest = holder.0.join("result");
        let original = source_stamp(&source).unwrap();
        let work = StageDir::reserve(&holder.0, original.owner_uid).unwrap();
        fs::write(&work.file, [82u8; 128]).unwrap();
        let stage_seal = fingerprint(&fs::metadata(&work.file).unwrap());
        let publish = || publish_verified_stage(&work, &source, &original, &dest, &holder.0, &stage_seal);
        let extra_link = holder.0.join("stage-alias");
        fs::hard_link(&work.file, &extra_link).unwrap();
        assert_eq!(publish(), Err(StageError::Changed));
        assert!(absent(&dest));
        fs::remove_file(&extra_link).unwrap();

        let late_sidecar = sidecar(&source, "-wal");
        let stage_seal = fingerprint(&fs::metadata(&work.file).unwrap());
        fs::write(&late_sidecar, []).unwrap();
        assert_eq!(publish_verified_stage(&work, &source, &original, &dest, &holder.0, &stage_seal),
                   Err(StageError::Changed));
        assert!(absent(&dest));
        fs::remove_file(&late_sidecar).unwrap();

        // Deliberate late change in this disposable fixture, not a production
        // migration that ever writes the source.
        let source_conn = Connection::open(&source).unwrap();
        source_conn.execute("INSERT INTO tasks VALUES (1)", []).unwrap();
        source_conn.close().unwrap();
        assert_eq!(publish_verified_stage(&work, &source, &original, &dest, &holder.0, &stage_seal),
                   Err(StageError::Changed));
        assert!(absent(&dest));
    }
}
