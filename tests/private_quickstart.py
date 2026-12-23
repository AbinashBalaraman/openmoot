#!/usr/bin/env python3
"""Exercise the local stock binary with fresh synthetic identities. Never reuses an existing store."""
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlencode

def check(ok, message):
    if not ok:
        raise RuntimeError(message)

def main(binary):
    executable = str(Path(binary).resolve(strict=True))
    with tempfile.TemporaryDirectory(prefix="openmoot-public-check-") as folder:
        env = {"HOME": folder, "PATH": os.defpath, "LANG": "C", "OPENROOM_SEED": "0"}
        db = str(Path(folder, "test.db"))
        result = subprocess.run([executable, "create-room", "--name", "Test room", "--owner",
                                 "Example owner", "--timezone", "UTC", "--db", db, "--json"],
                                cwd=folder, env=env, capture_output=True, timeout=10)
        check(result.returncode == 0, "new fixture room was not created")
        record = json.loads(result.stdout)
        room, owner = record["room"]["code"], record["key"]
        args = "?" + urlencode({"room": room})
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        proc = subprocess.Popen([executable, "--private", "--host", "127.0.0.1", "--port", str(port),
                                 "--db", db, "--expect-room", room, "--no-open"], cwd=folder, env=env,
                                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        def req(method, path, key=None, obj=None):
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            headers = {} if key is None else {"Authorization": "Bearer " + key}
            data = None if obj is None else json.dumps(obj).encode()
            if data is not None:
                headers["Content-Type"] = "application/json"
            try:
                conn.request(method, path, body=data, headers=headers)
                res = conn.getresponse()
                return res.status, res.read(1_000_000)
            finally:
                conn.close()
        try:
            for _ in range(100):
                check(proc.poll() is None, "fixture service exited")
                try:
                    if req("GET", "/healthz")[0] == 200:
                        break
                except OSError:
                    pass
                time.sleep(0.05)
            else:
                raise RuntimeError("fixture service not ready")
            status, page = req("GET", "/")
            check(status == 200 and b'id="app"' in page, "browser shell missing")
            check(req("GET","/api/v1/bootstrap")[0] == 404, "demo bootstrap not refused")
            check(req("GET","/api/v1/state" + args)[0] == 401, "anonymous state not refused")
            status, res = req("POST","/api/v1/guest-invitations" + args, owner, {"name":"Example guest"})
            check(status == 200, "issue invitation failed")
            claim = {"room_code":room, "invitation_code":json.loads(res)["invitation_code"]}
            status, res = req("POST","/api/v1/guest-invitations/accept", obj=claim)
            check(status == 200, "guest redemption failed")
            data = json.loads(res); guest = data["api_key"]
            check(data["mcp_enabled"] is False and data["member"]["role"] == "guest","unexpected guest role")
            check(req("POST","/api/v1/guest-invitations/accept", obj=claim)[0] == 404,"invitation reused")
            check(req("GET","/api/v1/guest-invitations" + args, guest)[0] == 403, "guest issued owner access")
            for name, sender, reader in [("Example owner", owner, guest), ("Example guest", guest, owner)]:
                txt = "Test message from " + name
                status, res = req("POST","/api/v1/messages"+args,sender,{"text":txt})
                check(status == 200, "chat send failed")
                mid = json.loads(res)["message"]["id"]
                status, res = req("GET","/api/v1/messages/"+str(mid)+args,reader)
                check(status == 200,"recipient chat read failed")
                msg=json.loads(res)["message"]
                check(msg["id"] == mid and msg["text"] == txt and msg["author"] == name, "chat identity mismatch")
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill(); proc.wait(timeout=5)
                    raise RuntimeError("fixture failed graceful shutdown")
    print("PASS: private browser shell, anonymous denials, one-use guest invitation, guest scope, and two-way chat.")

if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: python3 tests/private_quickstart.py PATH_TO_BUILT_OPENMOOT")
    try:
        main(sys.argv[1])
    except (RuntimeError, OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
        print("FAIL:", str(exc) if isinstance(exc, RuntimeError) else type(exc).__name__, file=sys.stderr)
        raise SystemExit(1)
