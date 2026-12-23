#!/usr/bin/env python3
"""Encrypt a standalone OpenMoot snapshot, or stage a decrypted copy offline."""
from argparse import ArgumentParser
from contextlib import closing
import os
from pathlib import Path
import re
import shutil
import sqlite3
import stat
import subprocess
import sys
import tempfile


MAX_SNAPSHOT = 128 * 1024 * 1024
MAX_ARCHIVE = MAX_SNAPSHOT + 1024 * 1024


class Refused(Exception):
    pass


def openssl(tool, *args, capture=False):
    result = subprocess.run([tool,*map(str,args)], stdout=subprocess.PIPE if capture else subprocess.DEVNULL,
                            stderr=None if not capture else subprocess.DEVNULL, check=False)
    if result.returncode:
        raise Refused("OpenSSL could not complete the requested operation.")
    return result.stdout


def authenticated_cms(tool, archive):
    require_budget(archive, MAX_ARCHIVE, "Encrypted archive")
    # OpenSSL has a structure printer but no field-only CMS inspect switch.
    # Drain its bounded-input diagnostic stream without saving or buffering
    # content. Check the actual content cipher, not a recipient algorithm or
    # an attribute OID that happens to have a similar name.
    outer = b"  contentType: id-smime-ct-authEnvelopedData (1.2.840.113549.1.9.16.1.23)"
    data = b"      contentType: pkcs7-data (1.2.840.113549.1.7.1)"
    gcm = b"        algorithm: aes-256-gcm (2.16.840.1.101.3.4.1.46)"
    expected = (
        b"CMS_ContentInfo:", outer, b"  d.authEnvelopedData:",
        b"    authEncryptedContentInfo:", data,
        b"      contentEncryptionAlgorithm:", gcm,
    )
    position = 0
    with subprocess.Popen([tool,"cms","-cmsout","-inform","DER","-in",str(archive),"-print","-noout"],
                          stdout=subprocess.PIPE,stderr=subprocess.DEVNULL) as proc:
        for raw in proc.stdout:
            line = raw.rstrip()
            if position == len(expected):
                continue
            if line == expected[position]:
                position += 1
                continue
            # Between AuthEnvelopedData and the encrypted-content block OpenSSL
            # shows recipient metadata. Every other expected field is adjacent.
            if position != 3:
                position = -1
                break
        if position < 0:
            proc.stdout.close()
        if proc.wait() or position != len(expected):
            raise Refused("Expected an authenticated OpenMoot CMS archive (AES-256-GCM).")


def require_budget(path, cap, label):
    if path.stat().st_size > cap:
        mib = cap // (1024 * 1024)
        raise Refused(f"{label} exceeds the offline {mib} MiB limit.")


def validate_snapshot(snapshot):
    require_budget(snapshot, MAX_SNAPSHOT, "SQLite snapshot")
    if any(Path(str(snapshot)+ending).exists() for ending in ("-wal","-shm","-journal")):
        raise Refused("Use a completed standalone backup snapshot, not a database with sidecars.")
    # Immutable reads avoid writing lock/sidecar files. Inspect the on-disk
    # format before opening because immutable mode need not report the WAL bit.
    with snapshot.open("rb") as stream:
        header = stream.read(20)
    if not header.startswith(b"SQLite format 3\x00") or header[18:20] != b"\x01\x01":
        raise Refused("Expected a standalone DELETE-journal SQLite snapshot.")
    with closing(sqlite3.connect(snapshot.as_uri()+"?mode=ro&immutable=1",uri=True)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        names = {r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        if not {"rooms","members","tasks"} <= names:
            raise Refused("Snapshot does not contain the expected OpenMoot tables.")
        if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
            raise Refused("Snapshot failed SQLite integrity check.")
        if db.execute("PRAGMA foreign_key_check").fetchone() is not None:
            raise Refused("Snapshot failed SQLite foreign-key check.")


def publish(stage, dest):
    if dest.exists() or dest.is_symlink():
        raise Refused("Output already exists; choose an unused name.")
    if stat.S_IMODE(stage.stat().st_mode) != 0o600:
        raise Refused("Unexpected working-file permissions; output was not published.")
    with stage.open("rb") as f:
        os.fsync(f.fileno())
    # Hard-link is an exclusive atomic publication, not a check-then-rename.
    os.link(stage,dest)
    fd = os.open(dest.parent,os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def input_file(path):
    p = path.expanduser().resolve(strict=True)
    if not p.is_file() or not p.stat().st_size:
        raise Refused("Provide an existing nonempty regular input file.")
    return p


def main():
    p = ArgumentParser(description=__doc__)
    cmds = p.add_subparsers(dest="operation",required=True)
    export = cmds.add_parser("encrypt",help="encrypt a validated standalone snapshot with the pinned public recipient certificate")
    export.add_argument("input",type=Path,metavar="SNAPSHOT")
    export.add_argument("output",type=Path,metavar="ARCHIVE")
    export.add_argument("--recipient-cert",required=True,type=Path)
    export.add_argument("--recipient-sha256",required=True)
    restore = cmds.add_parser("stage-restore",help="stage authenticated plaintext in a private new path; does not start OpenMoot")
    restore.add_argument("input",type=Path,metavar="ARCHIVE")
    restore.add_argument("output",type=Path,metavar="NEW_DB")
    restore.add_argument("--recipient-cert",required=True,type=Path)
    restore.add_argument("--private-key",required=True,type=Path)
    a = p.parse_args()
    if os.name != "posix":
        raise Refused("Use this helper on a private POSIX filesystem.")
    tool = shutil.which("openssl")
    if not tool:
        raise Refused("OpenSSL 3.x with CMS, AES-GCM and RSA-OAEP support is required.")
    dest = a.output.expanduser()
    parent = dest.parent.resolve(strict=True)
    dest = parent / dest.name
    meta = parent.stat()
    if not parent.is_dir() or meta.st_uid != os.getuid() or stat.S_IMODE(meta.st_mode) & 0o077:
        raise Refused("Use an existing private output directory you own (mode 0700).")
    if dest.exists() or dest.is_symlink() or any(Path(str(dest)+x).is_symlink() or Path(str(dest)+x).exists()
                                                for x in ("-wal","-shm","-journal")):
        raise Refused("Choose an unused output path without SQLite sidecars.")
    src, cert = input_file(a.input), input_file(a.recipient_cert)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(dir=parent,prefix=".openmoot-archive-") as temp:
        stage = Path(temp)/"new-output"
        if a.operation == "encrypt":
            pin = a.recipient_sha256.replace(":","").lower()
            if not re.fullmatch(r"[0-9a-f]{64}",pin):
                raise Refused("Supply the complete out-of-band SHA-256 certificate fingerprint.")
            # A single staged public certificate is the one fingerprinted and used.
            staged_cert = Path(temp)/"recipient.pem"
            with cert.open("rb") as stream:
                public_cert = stream.read(131073)
            if len(public_cert)>131072 or not re.fullmatch(rb"\s*-----BEGIN CERTIFICATE-----\s+[A-Za-z0-9+/=\s]+-----END CERTIFICATE-----\s*",public_cert):
                raise Refused("Provide a single PEM public certificate, not a bundle or private key.")
            staged_cert.write_bytes(public_cert)
            text = openssl(tool,"x509","-in",staged_cert,"-noout","-fingerprint","-sha256",capture=True)
            exact = re.fullmatch(rb"(?i)sha256 fingerprint=((?:[0-9a-f]{2}:){31}[0-9a-f]{2})\s*",text)
            if not exact or exact[1].decode().replace(":","").lower()!=pin:
                raise Refused("Recipient certificate does not match the supplied SHA-256 fingerprint.")
            validate_snapshot(src)
            openssl(tool,"cms","-encrypt","-binary","-aes-256-gcm","-in",src,"-outform","DER","-out",stage,
                    "-recip",staged_cert,"-keyopt","rsa_padding_mode:oaep","-keyopt","rsa_oaep_md:sha256")
            authenticated_cms(tool,stage)
        else:
            key = input_file(a.private_key)
            # Bound processing to a stopped, operator-controlled filesystem.
            # The verified mode is mandatory, even if OpenSSL decrypts other CMS modes.
            authenticated_cms(tool,src)
            openssl(tool,"cms","-decrypt","-binary","-inform","DER","-in",src,"-out",stage,
                    "-recip",cert,"-inkey",key)
            validate_snapshot(stage)
        publish(stage,dest)
    if a.operation == "encrypt":
        print("Encrypted archive written. The original snapshot is unchanged.")
    else:
        print("Private restore staged. Use the expected-room startup guard before opening it.")


if __name__ == "__main__":
    try:
        main()
    except (Refused,OSError,sqlite3.DatabaseError) as error:
        # Standard I/O and SQLite errors can contain caller-specific paths.
        print(str(error) if isinstance(error,Refused) else "Could not finish safely. Check inputs and whether a new output was published.",file=sys.stderr)
        sys.exit(1)
