#!/usr/bin/env python3
"""Approved local adapter: resume exactly one existing OpenCode/Codex session.

Use as a fixed JSON-input agent-supervisor runtime, never as a public endpoint.
No provider credentials, room bodies, shell commands or arbitrary argv are
accepted from notification events. A missing/mismatched session fails closed;
there is no create/fork/last/continue fallback.
"""
import argparse
import fcntl
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import uuid

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("openmoot_supervisor", HERE / "agent-supervisor.py")
supervisor = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(supervisor)
bridge = supervisor.bridge
Stop = bridge.Stop
MAX_PACKET = 32 * 1024
MAX_LINE = 1024 * 1024
STORE_ENV = ("HOME", "CODEX_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
             "XDG_STATE_HOME", "OPENCODE_CONFIG_DIR", "OPENCODE_CONFIG")
FIELDS = {"provider", "executable", "session_id", "cwd", "state_dir", "origin",
          "room", "member_id", "pass_env"}
OPENCODE_ID = re.compile(r"ses_[A-Za-z0-9]{6,120}")


def directory(value, private=False):
    if not isinstance(value, str) or not Path(value).is_absolute():
        raise Stop("Use an existing absolute, authorized directory.")
    path = Path(value)
    if private:
        s = path.lstat()
        if not stat.S_ISDIR(s.st_mode) or s.st_uid != os.geteuid() or s.st_mode & 0o077:
            raise Stop("Use an owned private state directory (0700), not a symlink.")
    path = path.resolve(strict=True)
    if not path.is_dir():
        raise Stop("Use an existing absolute, authorized directory.")
    return path


def private_config(path):
    if not Path(path).is_absolute():
        raise Stop("Use an absolute private existing session config.")
    directory(str(path.parent), private=True)
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW)
    with os.fdopen(fd, "rb") as f:
        s = os.fstat(f.fileno())
        if not stat.S_ISREG(s.st_mode) or s.st_uid != os.geteuid() or s.st_mode & 0o077 or s.st_nlink != 1:
            raise Stop("Session config must be an owned private regular file (0600).")
        raw = f.read(16385)
    if len(raw) > 16384:
        raise Stop("Session config exceeds its private size limit.")
    cfg = json.loads(raw)
    if not isinstance(cfg, dict) or set(cfg) - FIELDS or not FIELDS - {"pass_env"} <= set(cfg):
        raise Stop("Choose an exact provider, executable, session, workspace, state, origin, room and member.")
    provider, sid = cfg["provider"], cfg["session_id"]
    if not isinstance(sid, str) or provider not in ("opencode", "codex"):
        raise Stop("Choose OpenCode or Codex with an exact existing session ID.")
    if provider == "opencode":
        valid = OPENCODE_ID.fullmatch(sid)
    else:
        try:
            valid = str(uuid.UUID(sid)) == sid
        except ValueError:
            valid = False
    if not valid:
        raise Stop("A complete existing provider session ID is required, not a recent-session selector.")
    exe = cfg["executable"]
    if not isinstance(exe, str) or not Path(exe).is_absolute():
        raise Stop("Configure an absolute reviewed provider CLI executable.")
    exe = Path(exe).resolve(strict=True)
    if not exe.is_file() or not os.access(exe, os.X_OK):
        raise Stop("The approved provider CLI is unavailable; no new session will be started.")
    cwd, state = directory(cfg["cwd"]), directory(cfg["state_dir"], private=True)
    if not isinstance(cfg["origin"], str):
        raise Stop("Use the exact OpenMoot origin.")
    endpoint = bridge.url(cfg["origin"])
    if endpoint.path not in ("", "/"):
        raise Stop("Use the exact OpenMoot origin, without a path.")
    origin = endpoint.geturl().rstrip("/")
    room, member = cfg["room"], cfg["member_id"]
    if not all(isinstance(s, str) and supervisor.IDENTIFIER.fullmatch(s) for s in (room, member)):
        raise Stop("Use the exact OpenMoot room code and dedicated agent member ID.")
    if os.environ.get("OPENMOOT_ORIGIN", "").rstrip("/") != origin or os.environ.get("OPENMOOT_ROOM") != room:
        raise Stop("The configured origin/room do not match the authorized notification environment.")
    key = bridge.require_token("OPENMOOT_AGENT_KEY")
    if any(key in str(v) for v in (exe, cwd, state, sid, origin, room, member)):
        raise Stop("Keep credentials out of paths, identifiers and session config.")
    allow = cfg.get("pass_env", ["OPENMOOT_AGENT_KEY"])
    if (not isinstance(allow, list) or len(allow) > 32 or "OPENMOOT_AGENT_KEY" not in allow
            or any(not isinstance(n, str) or not supervisor.ENV_NAME.fullmatch(n)
                   or n in supervisor.FORBIDDEN_ENV or n.startswith("DYLD_") for n in allow)):
        raise Stop("Choose explicit approved runtime environment variables; never pass the hook secret.")
    child_env = {n: os.environ[n] for n in set(("PATH", "HOME", "LANG", "LC_ALL", *allow)) if n in os.environ}
    child_env.update({"OPENMOOT_ORIGIN": origin, "OPENMOOT_ROOM": room})
    if os.environ.get("OPENMOOT_HOOK_KEY") and any(v == os.environ["OPENMOOT_HOOK_KEY"] for v in child_env.values()):
        raise Stop("The runtime cannot receive the local hook secret.")
    # Identify the local storage profile without persisting any credential.
    storage = {n: child_env[n] for n in STORE_ENV if n in child_env}
    storage_tag = hashlib.sha256(json.dumps(storage, sort_keys=True).encode()).hexdigest()
    scope = json.dumps([provider, str(exe), sid, str(cwd), origin, room, member, sorted(allow), storage_tag], separators=(",", ":")).encode()
    return provider, exe, sid, cwd, state, endpoint, room, member, key, child_env, scope


def checked_packet(room, member):
    raw = sys.stdin.buffer.read(MAX_PACKET + 1)
    if len(raw) > MAX_PACKET:
        raise Stop("Notification pointer packet too large; no runtime launched.")
    data = json.loads(raw)
    if (not isinstance(data, dict) or set(data) != {"protocol", "batch_id", "events"}
            or data["protocol"] != "openmoot-wake-v1"
            or not isinstance(data["batch_id"], str) or not re.fullmatch(r"[a-f0-9]{32}", data["batch_id"])
            or not isinstance(data["events"], list) or not 1 <= len(data["events"]) <= supervisor.BATCH_SIZE):
        raise Stop("Invalid supervisor wake packet.")
    ids = set()
    for e in data["events"]:
        supervisor.valid_event(e, room, member)
        if e["event_id"] in ids:
            raise Stop("Duplicate event pointer in one runtime batch.")
        ids.add(e["event_id"])
    return data


def bind(state, scope):
    path = state / "session-scope.json"
    try:
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    except FileExistsError:
        fd = supervisor.secure_path(path, False)
        with os.fdopen(fd, "rb") as f:
            if f.read(16385) != scope:
                raise Stop("This state is bound to another provider/session/workspace/agent. Stop and review; never switch a live binding silently.")
    else:
        with os.fdopen(fd, "wb") as f:
            f.write(scope)
            f.flush()
            os.fsync(f.fileno())
        fd = os.open(state, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)


def preflight_opencode(exe, cwd, sid, env, lock):
    # The documented read-only CLI inventory is local. Do not query provider
    # databases or enumerate another user's files. Missing inventory is a
    # specific blocker; never substitute a recent session.
    cmd = [str(exe), "session", "list", "--format", "json"]
    with subprocess.Popen(cmd, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          pass_fds=(lock,)) as p:
        try:
            raw, _ = p.communicate(timeout=25)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
            raise Stop("OpenCode could not verify the saved-session inventory; no turn launched.") from None
        if p.returncode or len(raw) > 4 * 1024 * 1024:
            raise Stop("OpenCode saved-session inventory is unavailable; no turn launched.")
    try:
        rows = json.loads(raw)
        if isinstance(rows, dict):
            rows = rows.get("sessions")
        if not isinstance(rows, list):
            raise ValueError()
        matches = [r for r in rows if isinstance(r, dict) and r.get("id") == sid]
        if len(matches) != 1:
            raise ValueError()
        row = matches[0]
        location = row.get("directory") or (row.get("location") or {}).get("directory")
        if not isinstance(location, str) or not Path(location).is_absolute() or Path(location).resolve(strict=True) != cwd:
            raise ValueError()
    except (ValueError, KeyError, TypeError, AttributeError, OSError):
        raise Stop("OpenCode could not confirm the exact existing session in this workspace. Check the original session/store; no fresh session will be created.") from None


def pointer_file(state, packet):
    path = state / "wake-pointers.json"
    if os.path.lexists(path):
        fd = supervisor.secure_path(path, False)
        os.close(fd)
    fd, tmp = tempfile.mkstemp(prefix=".wake-pointers-", dir=state)
    try:
        os.fchmod(fd, 0o600)
        with os.fdopen(fd, "wb") as f:
            f.write(packet)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)
    finally:
        if os.path.lexists(tmp):
            os.unlink(tmp)
    return path


def stop_child(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(timeout=5)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()


def invoke(provider, exe, sid, cwd, state, env, lock, packet):
    payload = (json.dumps(packet, separators=(",", ":")) + "\n").encode()
    path = None
    if provider == "opencode":
        path = pointer_file(state, payload)
        prompt = supervisor.CODEX_GUIDANCE + "\nRead only the attached wake-pointers.json as validated OpenMoot metadata. Continue this existing session; do not create or switch sessions."
        argv = [str(exe), "run", "--session", sid, "--format", "json", "--file", str(path), prompt]
        stdin = subprocess.DEVNULL
    else:
        argv = [str(exe), "exec", "--json", "resume", sid, "-"]
        stdin = subprocess.PIPE
        payload = supervisor.CODEX_GUIDANCE.encode() + b"\nContinue this existing session; do not create or switch sessions.\n" + payload
    p = None
    observed = False
    try:
        # Fixed argv only; same process group as supervisor's adapter and
        # inherited private lock until the CLI exits. Do not detach.
        p = subprocess.Popen(argv, cwd=cwd, env=env, stdin=stdin,
                             stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                             pass_fds=(lock,))
        if p.stdin:
            try:
                p.stdin.write(payload)
                p.stdin.close()
            except BrokenPipeError:
                raise Stop("The exact session could not be resumed; no replacement session will be opened.") from None
        while True:
            line = p.stdout.readline(MAX_LINE + 1)
            if not line:
                break
            if len(line) > MAX_LINE:
                raise Stop("Provider emitted an oversized event; exact resume outcome is uncertain.")
            if not line.strip():
                continue
            try:
                obj = json.loads(line)
            except ValueError:
                raise Stop("Provider did not return machine-readable session evidence; outcome uncertain.") from None
            if not isinstance(obj, dict):
                raise Stop("Provider session evidence was invalid; outcome uncertain.")
            if obj.get("type") in ("error", "turn.failed"):
                raise Stop("Provider reported a failed turn; exact resume outcome requires inspection. No automatic retry.")
            if provider == "codex":
                reported = obj.get("thread_id") if obj.get("type") == "thread.started" else None
            else:
                reported = obj.get("sessionID", obj.get("sessionId"))
            if reported is not None:
                if reported != sid:
                    raise Stop("Provider reported a different session ID. Stop and inspect before continuing; no automatic replacement or retry.")
                observed = True
        rc = p.wait()
        if rc != 0 or not observed:
            raise Stop("The exact existing session did not report a successful process exit and matching identity. Inspect before retrying; no new session will be started.")
        print("Exact existing provider session resumed; matching identity reported. Task completion is not asserted.", flush=True)
    finally:
        if p is not None:
            stop_child(p)
            if p.stdout:
                p.stdout.close()
        if path is not None and os.path.lexists(path):
            path.unlink()


def run(args):
    os.umask(0o077)
    provider, exe, sid, cwd, state, endpoint, room, member, key, env, scope = private_config(Path(args.config))
    if supervisor.identity_for(endpoint, room, key) != member:
        raise Stop("The approved runtime's dedicated identity does not match; no turn launched.")
    packet = None
    if not args.check:
        packet = checked_packet(room, member)
        # Revalidate once more in case authorization changed after the
        # supervisor collected its events. No foreign or deleted message may
        # become a pointer attachment in the resumed provider turn.
        if not all(supervisor.authorized_event(endpoint, room, member, key, e) for e in packet["events"]):
            raise Stop("A notification is no longer authorized; inspect the queued batch. No session turn launched.")
    lock = supervisor.secure_path(state / "session-resume.lock", True)
    try:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Stop("This exact local session already has an active adapter; never launch another automatically.") from None
        bind(state, scope)
        if provider == "opencode":
            preflight_opencode(exe, cwd, sid, env, lock)
        if args.check:
            if provider == "opencode":
                print("Exact OpenCode session and workspace confirmed by local inventory; no model turn launched.")
            else:
                print("Exact Codex session UUID and local scope bound; verify actual resume on the first permitted notification. No model turn launched.")
            return
        invoke(provider, exe, sid, cwd, state, env, lock, packet)
    finally:
        os.close(lock)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--config", required=True, help="Absolute reviewed private JSON configuration")
    p.add_argument("--check", action="store_true", help="Check exact local binding without starting a model turn")
    args = p.parse_args()
    try:
        run(args)
        return 0
    except Stop as e:
        print(str(e), file=sys.stderr)
        return 2
    except (OSError, ValueError, TypeError, KeyError, bridge.Retry):
        print("Session configuration, current identity or provider operation could not be verified. No automatic new session or retry.", file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        return 2


if __name__ == "__main__":
    sys.exit(main())
