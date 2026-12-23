//! A whole-database ciphertext copy, same existing key. Not online backup,
//! a single-room export, a rekey operation, or an app/CLI entry point.

use super::{
    absent, canonical_local, clean_sidecars, enforce_safe_connection, fingerprint,
    integrity, key_receipt, private, publish_new_path, verify_identity, verify_metadata,
    zero_rows, verify_room_packages_profile, Db, Fingerprint, Result, StageDir, StageError, StageExpectation, StageOpen,
    StageReceipt,
};
use rusqlite::Connection;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

/// Explicit cap for this offline path. Larger DBs need a separately reviewed
/// operator storage procedure; never fall back to unguarded filesystem copy.
pub const MAX_COLD_COPY_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;

/// The caller has already acquired its ordinary exclusive lifetime guard.
/// These two resources are owned together and remain alive through publish.
pub struct GuardedEncrypted {
    pub conn: Connection,
    pub lock: File,
}

fn encrypted_stamp(path: &Path) -> Result<Fingerprint> {
    let meta = fs::symlink_metadata(path).map_err(|_| StageError::Source)?;
    if !canonical_local(path) || !meta.is_file() || !private(&meta) || meta.nlink() != 1
        || !(100..=MAX_COLD_COPY_BYTES).contains(&meta.len()) || !clean_sidecars(path)
    {
        return Err(StageError::Source);
    }
    Ok(fingerprint(&meta))
}

fn file_stamp(file: &File) -> Result<Fingerprint> {
    file.metadata().map(|m| fingerprint(&m)).map_err(|_| StageError::Verify)
}

fn assert_encrypted_header(file: &File) -> Result<()> {
    let mut header = [0; 16];
    file.read_exact_at(&mut header, 0).map_err(|_| StageError::Verify)?;
    if &header == b"SQLite format 3\0" {
        return Err(StageError::Verify);
    }
    Ok(())
}

fn guarded_copy_receipt(
    source: &Path,
    seal: &Fingerprint,
    held: &GuardedEncrypted,
    expected: &StageExpectation<'_>,
) -> Result<()> {
    if &file_stamp(&held.lock)? != seal || encrypted_stamp(source).ok().as_ref() != Some(seal) {
        return Err(StageError::Changed);
    }
    assert_encrypted_header(&held.lock)?;
    key_receipt(&held.conn, source, StageOpen::VerifyExistingReadOnly)?;
    enforce_safe_connection(&held.conn)?;
    held.conn.execute_batch("PRAGMA query_only=ON;").map_err(|_| StageError::Verify)?;
    let mode = held.conn.query_row("PRAGMA main.journal_mode", [], |row| row.get::<_, String>(0))
        .map_err(|_| StageError::Verify)?;
    if mode != "delete" {
        return Err(StageError::Source);
    }
    verify_metadata(&held.conn, Db::Main, expected.schema)?;
    verify_room_packages_profile(&held.conn)?;
    verify_identity(&held.conn, Db::Main, expected)?;
    integrity(&held.conn, Db::Main)?;
    zero_rows(&held.conn, "PRAGMA main.cipher_integrity_check")
}

fn copy_locked_bytes(source: &File, output: &mut File, bytes: u64) -> Result<()> {
    let mut buffer = vec![0; CHUNK_BYTES];
    let mut offset = 0;
    while offset < bytes {
        let len = (bytes - offset).min(CHUNK_BYTES as u64) as usize;
        source.read_exact_at(&mut buffer[..len], offset).map_err(|_| StageError::Export)?;
        output.write_all(&buffer[..len]).map_err(|_| StageError::Export)?;
        offset += len as u64;
    }
    Ok(())
}

fn compare_locked_bytes(source: &File, copied: &File, bytes: u64) -> Result<()> {
    let mut a = vec![0; CHUNK_BYTES];
    let mut b = vec![0; CHUNK_BYTES];
    let mut offset = 0;
    while offset < bytes {
        let len = (bytes - offset).min(CHUNK_BYTES as u64) as usize;
        source.read_exact_at(&mut a[..len], offset).map_err(|_| StageError::Changed)?;
        copied.read_exact_at(&mut b[..len], offset).map_err(|_| StageError::Changed)?;
        if a[..len] != b[..len] {
            return Err(StageError::Changed);
        }
        offset += len as u64;
    }
    Ok(())
}

/// Uses only the authorized keyed callback; no key is accepted or inserted
/// into SQL here. The callback must key each read-only SQLite handle with the
/// same already-held passphrase, refuse unknown settings, open the actual
/// specified file WITHOUT SQLite CREATE or immutable URI aliases, and hold
/// the same exclusive file guard used by the service for this inode. The
/// files must live in trusted private local storage. Stop all writers first:
/// an advisory lock does not constrain uncooperative SQLite/programs.
pub fn copy_cold_encrypted<F>(
    source: &Path,
    destination: &Path,
    expected: StageExpectation<'_>,
    mut open_guarded: F,
) -> Result<StageReceipt>
where
    F: FnMut(&Path) -> rusqlite::Result<GuardedEncrypted>,
{
    copy_with_upgrade(source,destination,expected,&mut open_guarded,None)
}

/// As for cold copy, but migrate only the private, verified intermediate copy.
pub fn copy_with_upgrade<F>(
    source:&Path,destination:&Path,expected:StageExpectation<'_>,mut open_guarded:F,
    mut upgrade:Option<&mut dyn FnMut(&Path)->rusqlite::Result<()>>,
)->Result<StageReceipt> where F:FnMut(&Path)->rusqlite::Result<GuardedEncrypted> {
    if expected.room_code.is_empty() || expected.room_code.len() > 128
        || expected.owner_id.is_empty() || expected.owner_id.len() > 128
        || expected.schema.user_version < 0
    {
        return Err(StageError::Identity);
    }
    let original = encrypted_stamp(source)?;
    let parent = destination.parent().ok_or(StageError::Destination)?;
    if !destination.is_absolute() || destination.to_str().is_none()
        || destination.file_name().is_none() || !absent(destination) || !clean_sidecars(destination)
    {
        return Err(StageError::Destination);
    }
    let held = open_guarded(source).map_err(|_| StageError::KeyedFactory)?;
    guarded_copy_receipt(source, &original, &held, &expected)?;

    let work = StageDir::reserve(parent, original.owner_uid)?;
    let fresh = fs::symlink_metadata(&work.file).map_err(|_| StageError::Destination)?;
    let mut output = OpenOptions::new().write(true).open(&work.file).map_err(|_| StageError::Destination)?;
    let reserved = output.metadata().map_err(|_| StageError::Destination)?;
    if !fresh.is_file() || reserved.len() != 0 || reserved.nlink() != 1
        || reserved.mode() & 0o777 != 0o600 || reserved.uid() != work.owner_uid
        || fingerprint(&fresh) != fingerprint(&reserved)
    {
        return Err(StageError::Destination);
    }
    copy_locked_bytes(&held.lock, &mut output, original.bytes)?;
    output.sync_all().map_err(|_| StageError::Export)?;
    let seal = file_stamp(&output)?;
    if seal.bytes != original.bytes || seal.device != reserved.dev() || seal.inode != reserved.ino()
        || seal.owner_uid != work.owner_uid || seal.links != 1
    {
        return Err(StageError::Changed);
    }
    drop(output);

    let copied = open_guarded(&work.file).map_err(|_| StageError::KeyedFactory)?;
    guarded_copy_receipt(&work.file, &seal, &copied, &expected)?;
    // A separate second pass over the same locked original and the verified
    // copy, not just size/stat equality and no parsing of encrypted bytes.
    compare_locked_bytes(&held.lock, &copied.lock, original.bytes)?;
    if file_stamp(&held.lock)? != original || file_stamp(&copied.lock)? != seal
        || encrypted_stamp(source).ok().as_ref() != Some(&original)
        || encrypted_stamp(&work.file).ok().as_ref() != Some(&seal)
    {
        return Err(StageError::Changed);
    }
    drop(copied);
    let mut bytes=original.bytes;
    if let Some(apply)=upgrade.as_mut() {
        apply(&work.file).map_err(|_|StageError::Schema)?;
    }
    let after=encrypted_stamp(&work.file)?;
    let validated=open_guarded(&work.file).map_err(|_|StageError::KeyedFactory)?;
    guarded_copy_receipt(&work.file,&after,&validated,&expected)?;
    if upgrade.is_some() {
        if !verify_room_packages_profile(&validated.conn)?.has_review() {return Err(StageError::Schema);}
        bytes=after.bytes;
    }
    validated.lock.sync_all().map_err(|_|StageError::Export)?;
    if file_stamp(&held.lock)?!=original || encrypted_stamp(source).ok().as_ref()!=Some(&original)
        || file_stamp(&validated.lock)?!=after || encrypted_stamp(&work.file).ok().as_ref()!=Some(&after) {return Err(StageError::Changed);}
    publish_new_path(&work, destination, parent)?;

    // The guard and its SQLite connection own the verified original through
    // fsync + publication. Drop the staging name while the copy lock still
    // protects its inode: on success the destination now has one name.
    drop(work);
    drop(validated);
    drop(held);
    Ok(StageReceipt { bytes, schema: expected.schema })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::DirBuilder;
    use std::io::{Seek, SeekFrom};
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};

    #[test]
    fn inventory_rejects_missing_and_unexpected_objects() {
        let conn = Connection::open_in_memory().unwrap();
        assert_eq!(verify_room_packages_profile(&conn), Err(StageError::Schema));
        // Check the actual application schema, not a fixture built from the
        // allowlist itself. This catches newly added/mistyped stock objects.
        conn.execute_batch(crate::db::SCHEMA).unwrap();
        assert_eq!(verify_room_packages_profile(&conn), Ok(super::super::RoomPackagesProfile::Legacy));
        conn.execute_batch("CREATE VIEW unexpected AS SELECT id FROM rooms;").unwrap();
        assert_eq!(verify_room_packages_profile(&conn), Err(StageError::Schema));
        conn.execute_batch("DROP VIEW unexpected;
                            DROP VIEW task_workflow_prerequisite_proofs;
                            CREATE TABLE task_workflow_prerequisite_proofs(fake INTEGER);").unwrap();
        assert_eq!(verify_room_packages_profile(&conn), Err(StageError::Schema));
    }

    #[test]
    fn second_pass_compares_beyond_one_chunk() {
        let dir = fs::canonicalize(std::env::temp_dir()).unwrap()
            .join(format!(".openmoot-cold-copy-test-{}", crate::engine::random_hex(12)));
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let source = dir.join("source");
        let dest = dir.join("copy");
        let bytes = vec![42u8; 2 * CHUNK_BYTES + 37];
        fs::write(&source, &bytes).unwrap();
        let a = File::open(&source).unwrap();
        let mut b = OpenOptions::new().create_new(true).write(true).read(true).mode(0o600)
            .open(&dest).unwrap();
        copy_locked_bytes(&a, &mut b, bytes.len() as u64).unwrap();
        assert!(compare_locked_bytes(&a, &b, bytes.len() as u64).is_ok());
        b.seek(SeekFrom::Start((2 * CHUNK_BYTES + 2) as u64)).unwrap();
        b.write_all(&[43]).unwrap();
        assert_eq!(compare_locked_bytes(&a, &b, bytes.len() as u64), Err(StageError::Changed));
        fs::remove_dir_all(&dir).unwrap();
    }
}
