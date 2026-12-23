//! Explicit opt-in, offline staging and byte-exact encrypted copies.
use crate::cipher_store::{open_for_stage, open_guarded, take_key};
use crate::staged_encryption::cold_encrypted_copy::{copy_with_upgrade, GuardedEncrypted};
use crate::staged_encryption::{stage_encrypted, AutoVacuum, StageError, StageExpectation, StageOpen, StageSchema};
use serde_json::json;
use std::path::Path;

const STAGE_USAGE: &str = "Usage: openmoot stage-encrypted --source ABSOLUTE_STOCK_SNAPSHOT --destination ABSOLUTE_NEW_CIPHERTEXT --room CODE --owner-id MEMBER_ID --key-fd FD\nUse a completed private standalone stock backup. Stop writers, keep the rollback copy, and supply the encryption key only through a private inherited descriptor.";

const COPY_USAGE: &str = "Usage: openmoot copy-encrypted --source ABSOLUTE_STOPPED_CIPHERTEXT --destination ABSOLUTE_NEW_CIPHERTEXT --room CODE --owner-id MEMBER_ID --key-fd FD\nCopy a stopped, standalone private encrypted database (all its rooms), using its existing passphrase and a fresh destination.";

pub fn run(args: &[String], command:&str) -> Result<(), String> {
    let needs_copy=command!="stage-encrypted";
    let upgrade=command=="upgrade-review-copy";
    let usage = if upgrade {"Usage: openmoot upgrade-review-copy --source ABSOLUTE_STOPPED_CIPHERTEXT --destination ABSOLUTE_NEW_CIPHERTEXT --room CODE --owner-id MEMBER_ID --key-fd FD. The original is never upgraded or replaced."} else if needs_copy { COPY_USAGE } else { STAGE_USAGE };
    if args.len() == 1 && matches!(args[0].as_str(), "--help" | "-h") {
        println!("{usage}");
        return Ok(());
    }
    let mut source = None;
    let mut destination = None;
    let mut room = None;
    let mut owner = None;
    let mut key_fd = None;
    let mut items = args.iter().map(String::as_str);
    while let Some(flag) = items.next() {
        let slot = match flag {
            "--source" => &mut source,
            "--destination" => &mut destination,
            "--room" => &mut room,
            "--owner-id" => &mut owner,
            "--key-fd" => &mut key_fd,
            _ => return Err(usage.into()),
        };
        if slot.is_some() { return Err(usage.into()); }
        *slot = Some(items.next().filter(|v| !v.trim().is_empty() && !v.starts_with("--")).ok_or(usage)?);
    }
    let source = Path::new(source.ok_or(usage)?);
    let destination = Path::new(destination.ok_or(usage)?);
    let room = room.ok_or(usage)?;
    let owner = owner.ok_or(usage)?;
    let fd = key_fd.and_then(|arg| arg.parse::<i32>().ok()).filter(|fd| *fd >= 3).ok_or(usage)?;
    let key = take_key(fd)?;
    // This command is only for completed stock OpenMoot snapshots. Unknown
    // user metadata is refused rather than auto-converted to current defaults.
    let expected = StageExpectation {
        room_code: room,
        owner_id: owner,
        schema: StageSchema { user_version: 0, auto_vacuum: AutoVacuum::None },
    };
    if needs_copy {
        let mut apply=|file:&Path| {
            let guard=open_guarded(file,room,&key,false).map_err(|_|rusqlite::Error::InvalidQuery)?;
            crate::review_schema::offline_upgrade(&guard.conn)
        };
        let receipt = copy_with_upgrade(source, destination, expected, |file| {
            let hold = open_guarded(file, room, &key, true).map_err(|_| rusqlite::Error::InvalidQuery)?;
            Ok(GuardedEncrypted { conn: hold.conn, lock: hold.lock })
        }, if upgrade {Some(&mut apply)} else {None}).map_err(|e| match e {
            StageError::Source => "Use a stopped private standalone encrypted database up to 8 GiB in DELETE mode with no sidecars.".to_string(),
            StageError::KeyedFactory => "Could not exclusively open the encrypted backup. Stop OpenMoot first and check the exact room, passphrase and paths. No copy was published.".to_string(),
            _ => e.to_string(),
        })?;
        println!("{}", json!({"copied":true,"upgraded":upgrade,"storage":"sqlcipher","bytes":receipt.bytes,"source_modified":false,"switched":false}));
    } else {
        let receipt = stage_encrypted(source, destination, expected, |file, mode| {
            open_for_stage(file, &key, mode == StageOpen::VerifyExistingReadOnly)
        }).map_err(|e| e.to_string())?;
        println!("{}", json!({"staged":true,"storage":"sqlcipher","bytes":receipt.bytes,"source_modified":false,"switched":false}));
    }
    Ok(())
}
