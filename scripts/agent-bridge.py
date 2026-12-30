#!/usr/bin/env python3
"""OpenMoot agent notification worker: all authorized incoming messages by default; optional quieter mentions-only group policy."""
import argparse
import hmac
import http.client
import json
import os
import re
import secrets
import sqlite3
import stat
import sys
import time
from pathlib import Path
from urllib.parse import urlencode, urlsplit

MAX_RESPONSE = 32 * 1024 * 1024
MAX_ID = (1 << 63) - 1
class Stop(Exception): pass
class Retry(Exception): pass


def url(value, loopback=False):
    parsed = urlsplit(value)
    if (parsed.scheme not in ("http", "https") or not parsed.hostname or
            parsed.username or parsed.password or parsed.query or parsed.fragment):
        raise Stop("Use an absolute URL without credentials, query or fragment.")
    local = parsed.hostname in ("127.0.0.1", "::1")
    if loopback and not local:
        raise Stop("Notification hook must use a numeric loopback address.")
    if not local and parsed.scheme != "https":
        raise Stop("Remote OpenMoot origins require HTTPS.")
    return parsed


def call(endpoint, path, token, payload=None, timeout=40, require_ack=False):
    cls = http.client.HTTPSConnection if endpoint.scheme == "https" else http.client.HTTPConnection
    conn = cls(endpoint.hostname, endpoint.port, timeout=timeout)
    try:
        headers = {"Authorization": "Bearer " + token, "Accept": "application/json",
                   "Content-Type": "application/json"}
        conn.request("POST" if payload is not None else "GET", path,
                     json.dumps(payload).encode() if payload is not None else None, headers)
        response = conn.getresponse()
        if payload is not None:
            # The receiver acknowledges only after recording the event durably.
            if 200 <= response.status < 300:
                if require_ack:
                    raw = response.read(4097)
                    if len(raw) > 4096 or json.loads(raw) != {"accepted": True}:
                        raise Retry("Local receiver acknowledgement not confirmed; cursor retained.")
                return None
            raise Retry("Local hook did not acknowledge; cursor retained.")
        if response.status in (401, 403):
            raise Stop("OpenMoot agent authorization is no longer valid.")
        if response.status != 200:
            raise Retry("OpenMoot temporarily unavailable.")
        raw = response.read(MAX_RESPONSE + 1)
        if len(raw) > MAX_RESPONSE:
            raise Stop("OpenMoot reply is too large; no cursor advanced.")
        return json.loads(raw)
    except (OSError, ValueError, http.client.HTTPException):
        raise Retry("Connection interrupted; cursor retained.") from None
    finally:
        conn.close()



class StatusReporter:
    """Optional authenticated readiness reporting, never an execution grant."""
    def __init__(self, endpoint, room, key, instance, mode):
        self.endpoint, self.room, self.key = endpoint, room, key
        self.instance, self.mode = instance, mode
        self.supported = bool(instance)
        self.warned = False
        self.last = 0.0

    def post(self, action, fields):
        if not self.supported:
            return False
        cls = http.client.HTTPSConnection if self.endpoint.scheme == "https" else http.client.HTTPConnection
        conn = cls(self.endpoint.hostname, self.endpoint.port, timeout=3)
        try:
            path = "/api/v1/agent-notifications/" + action + "?" + urlencode({"room": self.room})
            conn.request("POST", path, json.dumps({"instance_id": self.instance, **fields}).encode(),
                         {"Authorization": "Bearer " + self.key, "Content-Type": "application/json"})
            res = conn.getresponse()
            res.read(4097)
            if 200 <= res.status < 300:
                return True
            if action == "check-in" and res.status in (404, 405, 501):
                self.supported = False
                print("Server does not support readiness reporting; local delivery remains active.", flush=True)
                return False
        except (OSError, ValueError, http.client.HTTPException):
            pass
        finally:
            conn.close()
        if not self.warned:
            print("Readiness report not confirmed; local authorized delivery continues.", file=sys.stderr, flush=True)
            self.warned = True
        return False

    def heartbeat(self, hook, hook_key, force=False):
        if not self.supported:
            return False
        if not force and time.monotonic() - self.last < 20:
            return True
        # The local reference receiver must authenticate a fresh health read.
        try:
            ready = call(hook, "/events", hook_key, timeout=3)
        except (Stop, Retry):
            return False
        if not isinstance(ready, dict) or not isinstance(ready.get("events"), list):
            return False
        accepted = self.post("check-in", {"mode": self.mode})
        if accepted:
            self.last = time.monotonic()
        return accepted

    def event(self, action, event, outcome=None):
        fields = {k: event[k] for k in ("event_id", "message_id", "conversation", "kind")}
        if outcome is not None:
            fields["outcome"] = outcome
        return self.post(action, fields)

def require_token(name):
    token = os.environ.get(name, "")
    if not token or len(token) > 4096 or not all(33 <= ord(c) <= 126 for c in token):
        raise Stop("Missing or invalid secret in " + name)
    return token


def address_message(message, viewer, roster, group_policy="all"):
    """DM membership comes from the exact scoped server conversation, not text."""
    if message.get("you") or message.get("deleted_at") or not message.get("author_id") or message.get("author_id") == viewer:
        return None
    conversation = message.get("conversation", "")
    if conversation.startswith("dm:"):
        ids = conversation[3:].split("|")
        if len(ids) != 2 or len(set(ids)) != 2 or viewer not in ids:
            raise Stop("Unexpected direct-message scope; cursor retained.")
        return "direct_message"
    if conversation != "room" and not re.fullmatch(r"(group|channel):[0-9a-f]{24}", conversation):
        raise Stop("Unknown conversation type; cursor retained.")
    if group_policy == "all":
        return "group_message"
    body = message.get("text", "")
    if not isinstance(body, str):
        raise Stop("Invalid message payload.")
    # In a group, an automatic file-name label is not an intentional mention.
    # The canonical message projection carries the exact immutable file name;
    # normal captions (including stable mention tokens) still use the same
    # matching logic. Direct attachments already returned direct_message above.
    attachment = message.get("attachment")
    if (message.get("kind") == "attachment" and isinstance(attachment, dict)
            and isinstance(attachment.get("name"), str)
            and body == "Attachment: " + attachment["name"]):
        return None
    if "@{" + viewer + "}" in body:
        return "mention"
    # Plain @Name is a convenience fallback for unique names only. Do not
    # interpret a longer contact name as a reference to its shorter prefix.
    names = {}
    for item in roster:
        name = item.get("name", "").strip().casefold()
        if name:
            names.setdefault(name, []).append(item.get("id"))
    folded = body.casefold()
    for match in re.finditer(r"(?<![\w@])@", folded):
        tail = folded[match.end():]
        # Reserve the exact existing stable token syntax, not a decoy name.
        if re.match(r"\{m-[0-9a-f]{16}\}", tail):
            continue
        candidates = [name for name in names if tail.startswith(name) and
                      (len(tail) == len(name) or not (tail[len(name)].isalnum() or tail[len(name)] == "_"))]
        if candidates and names[max(candidates, key=len)] == [viewer]:
            return "mention"
    return None


def cursor_db(path, identity, initial, group_policy=None):
    parent = path.parent
    parent.mkdir(parents=True, mode=0o700, exist_ok=True)
    st = parent.lstat()
    if not stat.S_ISDIR(st.st_mode) or st.st_uid != os.geteuid() or st.st_mode & 0o077:
        raise Stop("Use an owned private state directory (0700).")
    fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    st = os.fstat(fd)
    if st.st_uid != os.geteuid() or not stat.S_ISREG(st.st_mode) or st.st_mode & 0o077 or st.st_nlink != 1:
        os.close(fd)
        raise Stop("State file must be an owned private regular file (0600).")
    os.close(fd)
    import fcntl
    lock = os.open(parent / (path.name + ".lock"), os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        os.close(lock)
        raise Stop("A bridge is already using this cursor.") from None
    db = sqlite3.connect(path)
    db.execute("CREATE TABLE IF NOT EXISTS cursor (scope TEXT PRIMARY KEY,id INTEGER NOT NULL)")
    row = db.execute("SELECT scope,id FROM cursor").fetchone()
    fresh_cursor = row is None
    if fresh_cursor:
        db.execute("INSERT INTO cursor VALUES (?,?)", (identity, initial))
        db.commit()
    elif row[0] != identity:
        raise Stop("Cursor belongs to another origin, room, agent or receiver.")
    db.execute("CREATE TABLE IF NOT EXISTS notification_policy (policy TEXT NOT NULL)")
    tracked=db.execute("SELECT policy FROM notification_policy").fetchall()
    if not tracked:
        if group_policy is None and not fresh_cursor:
            db.close(); os.close(lock)
            raise Stop("Existing legacy cursor: explicitly choose --group-policy all (new default) or mentions (previous behavior) after reviewing runtime permissions.")
        group_policy=group_policy or "all"
        db.execute("INSERT INTO notification_policy VALUES (?)",(group_policy,))
    elif len(tracked)==1 and tracked[0][0] in ("all","mentions"):
        group_policy=group_policy or tracked[0][0]
        if tracked[0][0]!=group_policy:
            db.execute("UPDATE notification_policy SET policy=?",(group_policy,))
    else:
        db.close();os.close(lock)
        raise Stop("Invalid preserved notification policy; inspect private state.")
    db.commit()
    return db, lock, group_policy


def run(args):
    endpoint, hook = url(args.origin), url(args.hook, loopback=True)
    if endpoint.path not in ("", "/"):
        raise Stop("Use the OpenMoot origin, without a path.")
    agent_key, hook_key = require_token("OPENMOOT_AGENT_KEY"), require_token("OPENMOOT_HOOK_KEY")
    if hmac.compare_digest(agent_key, hook_key):
        raise Stop("Use a separate local hook secret.")
    def api(route, **query):
        return call(endpoint, "/api/v1/" + route + "?" + urlencode({"room": args.room, **query}), agent_key)
    delay = 1
    while True:
        try:
            state = api("state")
            viewer = state["viewer"]
            if viewer.get("role") != "agent":
                raise Stop("Only a dedicated agent credential can run the bridge.")
            member_id = viewer["id"]
            break
        except Retry as err:
            print(str(err), file=sys.stderr, flush=True)
            time.sleep(delay); delay = min(30, delay * 2)
    identity = json.dumps([endpoint.scheme, endpoint.hostname, endpoint.port, args.room,
                           member_id, hook.scheme, hook.hostname, hook.port, hook.path])
    db, lock, group_policy = cursor_db(Path(args.state), identity, args.after, args.group_policy)
    delay = 1
    reporter = StatusReporter(endpoint, args.room, agent_key, args.instance_id, args.mode)
    reporter.heartbeat(hook, hook_key, force=True)
    print("Agent notification bridge ready; no work is executed by the bridge.", flush=True)
    try:
        while True:
            after = db.execute("SELECT id FROM cursor").fetchone()[0]
            try:
                reporter.heartbeat(hook, hook_key)
                result = api("wait", after=after, timeout=25)
                batch = result["messages"]
                if not isinstance(batch, list) or len(batch) > 50:
                    raise Stop("Unexpected notification batch.")
                expected = after
                for message in batch:
                    mid = message.get("id")
                    if type(mid) is not int or not expected < mid <= MAX_ID:
                        raise Stop("Invalid notification ordering; cursor retained.")
                    expected = mid
                if result.get("next_after") != expected:
                    raise Stop("Unexpected cursor; no messages acknowledged.")
                if batch:
                    roster = api("members")["members"]
                    # The wait result can become stale during a failed hook/reconnect.
                    # Reconnect retries read the scoped source again before delivery.
                    for message in batch:
                        mid = message["id"]
                        kind = address_message(message, member_id, roster, group_policy)
                        if kind:
                            event = {"event_id": f"openmoot:{args.room}:{member_id}:message:{mid}",
                                     "kind": kind, "room": args.room, "member_id": member_id,
                                     "message_id": mid, "conversation": message["conversation"]}
                            call(hook, hook.path or "/", hook_key, event, timeout=8, require_ack=bool(args.instance_id))
                            reporter.event("receipt", event)
                        db.execute("UPDATE cursor SET id=?", (mid,))
                        db.commit()
                delay = 1
            except Retry as err:
                print(str(err), file=sys.stderr, flush=True)
                time.sleep(delay + secrets.randbelow(1000) / 1000)
                delay = min(30, delay * 2)
    finally:
        db.close()
        os.close(lock)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--origin", required=True)
    p.add_argument("--room", required=True)
    p.add_argument("--hook", required=True, help="Operator-controlled local callback URL")
    p.add_argument("--state", required=True, help="Cursor SQLite path under a private 0700 directory")
    p.add_argument("--after", required=True, type=int, help="Explicit initial last processed message ID (0 replays history)")
    p.add_argument("--instance-id", help="Controlled local setup instance for readiness reporting")
    p.add_argument("--group-policy", choices=("all","mentions"), help="Default all for fresh cursors, preserved choice on restart; old cursor requires explicit upgrade choice")
    p.add_argument("--mode", choices=("receiver", "supervisor"), default="receiver")
    args = p.parse_args()
    if args.instance_id and not re.fullmatch(r"[A-Za-z0-9._-]{1,64}", args.instance_id):
        p.error("Invalid local setup instance ID.")
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,80}", args.room) or not 0 <= args.after <= MAX_ID:
        p.error("Invalid room or initial cursor.")
    try:
        run(args)
    except Stop as err:
        print(str(err), file=sys.stderr)
        return 2
    except (KeyError, TypeError, ValueError, sqlite3.Error, OSError):
        print("Invalid local state or upstream response; stopped safely.", file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        return 0


if __name__ == "__main__":
    sys.exit(main())
