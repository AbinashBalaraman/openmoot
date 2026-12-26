# Back up a private standard SQLite room

For the one-command self-host installation, also preserve the private installation metadata (room marker, owner recovery receipt and any pending/attempted setup metadata) along with a consistent database snapshot. See [self-host recovery](SELF-HOST.md). Never assume a bare primary SQLite file contains newer WAL commits.

A backup contains private conversations and authentication keys. Keep plaintext on private local storage. This procedure is for stock SQLite, **not** SQLCipher. The source must be a genuine database you own, not an untrusted file.

1. Record your build digest, expected room, current membership/revocations, and a last confirmed item you can check later. For the simplest consistency boundary, stop the service and confirm the writer has exited. Preserve its database and any SQLite sidecars together in place; never delete or copy only the live WAL.
2. Use a fresh private directory (0700) with enough room for source, snapshot, archive and a separate restore. A consistent snapshot can be made with the SQLite Online Backup API in Python 3.11+. The following writes into a **new** directory under your home directory; if any check fails, do not export that snapshot.

```sh
umask 077
export SOURCE_DB=/absolute/path/to/your/private/openmoot.db
export SNAP_DIR="$(mktemp -d "$HOME/openmoot-snapshot.XXXXXXXX")"
python3 - <<'PY'
import os, sqlite3
from contextlib import closing
from pathlib import Path
src = Path(os.environ["SOURCE_DB"]).resolve(strict=True)
out = Path(os.environ["SNAP_DIR"]) / "openmoot.db"
if not src.is_file() or out.exists():
    raise SystemExit("Expected an existing source and a fresh target.")
with closing(sqlite3.connect(src.as_uri() + "?mode=ro", uri=True)) as a, closing(sqlite3.connect(out)) as b:
    a.backup(b)
    if b.execute("PRAGMA journal_mode=DELETE").fetchone()[0].lower() != "delete":
        raise SystemExit("Unable to make a standalone snapshot.")
    if b.execute("PRAGMA quick_check").fetchall() != [("ok",)] or list(b.execute("PRAGMA foreign_key_check")):
        raise SystemExit("Snapshot integrity check failed.")
    tables = {r[0] for r in b.execute("SELECT name FROM sqlite_schema WHERE type='table'")}
    if not {"rooms","members","messages"} <= tables:
        raise SystemExit("This is not the expected application schema.")
PY
```

3. On a supported private Linux/POSIX setup, the optional `scripts/backup-archive.py` uses Python ≥3.11, SQLite and OpenSSL 3.x CMS to encrypt the standalone snapshot for a separately verified recipient. The helper limits snapshots to 128 MiB; for larger data use a separately approved, tested encrypted backup service. Protect the receiver private key separately from the backup server; never send the key/passphrase in chat or store it beside the archive. Verify the public certificate fingerprint by a trusted channel before encrypting.

```sh
python3 scripts/backup-archive.py encrypt "$SNAP_DIR/openmoot.db" "$ARCHIVE_DIR/room.cms" \
  --recipient-cert "$RECIPIENT_CERT" --recipient-sha256 "$VERIFIED_CERT_SHA256"
```

4. Store **only the encrypted archive**, its digest and non-secret recovery instructions in a durable, access-controlled location. Git history is not a backup store. On an isolated restore host with approved key access, create a new owner-only restore directory. Never overwrite the original or activate two live writers.

```sh
python3 scripts/backup-archive.py stage-restore "$ARCHIVE_DIR/room.cms" "$FRESH_RESTORE_DIR/openmoot.db" \
  --recipient-cert "$RECIPIENT_CERT" --private-key "$RECIPIENT_PRIVATE_KEY"
./target/release/openmoot --private --host 127.0.0.1 --port 8788 \
  --db "$FRESH_RESTORE_DIR/openmoot.db" --expect-room "$EXPECTED_ROOM_CODE" --no-open
```

Verify restored content with original authorized test credentials, roles, review history, last confirmed changes and revocations while the host is isolated. Reconcile any writes or access revocations that happened after the snapshot before cutover. Then close the restored test listener and handle test copies per your retention policy. A successful local snapshot or `quick_check` alone does not prove a working off-host restore.
