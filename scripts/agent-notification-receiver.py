#!/usr/bin/env python3
"""Small reference receiver. Durably enqueue a wake event for an agent supervisor."""
import argparse
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import sqlite3
import stat
import re
import threading

p=argparse.ArgumentParser(description=__doc__)
p.add_argument("--port", type=int, default=8766)
p.add_argument("--db", required=True)
p.add_argument("--max-pending",type=int,default=1000,help="Bound pending pointers; retry new notifications when full")
a=p.parse_args()
if not 1<=a.max_pending<=10000:p.error("Invalid pending queue capacity.")
secret=os.environ.get("OPENMOOT_HOOK_KEY", "")
if not secret or not all(33 <= ord(c) <= 126 for c in secret):
    p.error("Set OPENMOOT_HOOK_KEY in the secret environment.")
os.umask(0o077)
path=Path(a.db)
path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
info=path.parent.lstat()
if not stat.S_ISDIR(info.st_mode) or info.st_mode & 0o077 or info.st_uid!=os.geteuid():
    p.error("Use your private 0700 state directory.")
fd=os.open(path,os.O_RDWR|os.O_CREAT|os.O_NOFOLLOW,0o600)
info=os.fstat(fd)
os.close(fd)
if not stat.S_ISREG(info.st_mode) or info.st_mode&0o077 or info.st_uid!=os.geteuid() or info.st_nlink!=1:
    p.error("Use an owned private 0600 regular database file.")
# One durable queue connection guarded by the condition for both immediate
# operations and the single optional long-poll. Waiting releases the lock,
# so a /notify can commit and wake a reader without a polling loop.
db=sqlite3.connect(path,check_same_thread=False)
db.execute("CREATE TABLE IF NOT EXISTS notifications (event_id TEXT PRIMARY KEY, payload TEXT NOT NULL)")
db.commit()
changed=threading.Condition()
wait_slot=threading.BoundedSemaphore(1)
MAX_WAIT=8  # bounded below the supervisor's 10s HTTP read timeout
MAX_CONNECTIONS=8


class BoundedReceiverServer(ThreadingHTTPServer):
    daemon_threads=True
    connections=threading.BoundedSemaphore(MAX_CONNECTIONS)

    def process_request(self,request,client_address):
        # Bound local idle/slow sockets as well as the one admitted wait.
        # A saturated client gets a closed connection; the bridge retries
        # without advancing its durable cursor.
        if not self.connections.acquire(blocking=False):
            self.shutdown_request(request)
            return
        try:
            super().process_request(request,client_address)
        except BaseException:
            self.connections.release()
            raise

    def process_request_thread(self,request,client_address):
        try:
            super().process_request_thread(request,client_address)
        finally:
            self.connections.release()

    def handle_error(self,request,client_address):
        # Disconnects (including a cancelled wait) are normal. Do not log
        # request bodies, authorization or Python tracebacks from clients.
        pass


def pending_rows():
    return db.execute("SELECT payload FROM notifications WHERE payload!='' ORDER BY rowid LIMIT 100").fetchall()


class Receiver(BaseHTTPRequestHandler):
    def setup(self):
        self.request.settimeout(5)
        super().setup()

    def log_message(self,*args): pass

    def authorized(self):
        return hmac.compare_digest(self.headers.get("Authorization",""),"Bearer "+secret)

    def respond(self,status,payload):
        raw=json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("Content-Type","application/json")
        self.send_header("Cache-Control","no-store")
        self.send_header("Content-Length",str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        if not self.authorized():
            return self.respond(401,{})
        wait=0
        if self.path!="/events":
            match=re.fullmatch(r"/events\?wait=([0-9])",self.path)
            if not match:
                return self.respond(400 if self.path.startswith("/events?") else 404,{})
            wait=int(match[1])
            if wait>MAX_WAIT:
                return self.respond(400,{})
        # The old immediate endpoint is unchanged. Admit only one optional
        # waiter so another local request cannot consume all POST capacity.
        if wait and not wait_slot.acquire(blocking=False):
            return self.respond(503,{})
        try:
            with changed:
                rows=pending_rows()
                if wait and not rows:
                    rows=changed.wait_for(pending_rows,timeout=wait)
            return self.respond(200,{"events":[json.loads(row[0]) for row in rows]})
        finally:
            if wait:wait_slot.release()

    def do_POST(self):
        if not self.authorized():
            return self.respond(401,{})
        try:
            n=int(self.headers.get("Content-Length","0"))
            if not 0<n<=4096: raise ValueError()
            event=json.loads(self.rfile.read(n))
            if not isinstance(event,dict): raise ValueError()
        except (ValueError,TypeError):
            return self.respond(400,{})
        status,payload=200,{"accepted":True}
        with changed:
            try:
                inserted=False
                if self.path=="/ack":
                    if not isinstance(event.get("event_id"),str): raise ValueError()
                    # Preserve deduplication even if a bridge lost its delivery response.
                    db.execute("UPDATE notifications SET payload='' WHERE event_id=?",(event["event_id"],))
                elif self.path=="/notify":
                    if set(event)!={"event_id","kind","room","member_id","message_id","conversation"}:
                        raise ValueError()
                    if event["kind"] not in ("mention","group_message","direct_message") or type(event["message_id"]) is not int:
                        raise ValueError()
                    if event["event_id"]!=f'openmoot:{event["room"]}:{event["member_id"]}:message:{event["message_id"]}':
                        raise ValueError()
                    # Previously acknowledged pointers remain deduplicated; a
                    # full pending queue must retry new IDs, never drop or advance
                    # the bridge's cursor. A duplicate still returns success.
                    existing=db.execute("SELECT payload FROM notifications WHERE event_id=?",(event["event_id"],)).fetchone()
                    if existing is None:
                        pending=db.execute("SELECT count(*) FROM notifications WHERE payload!=''").fetchone()[0]
                        if pending>=a.max_pending:
                            status,payload=503,{"accepted":False}
                        else:
                            db.execute("INSERT INTO notifications VALUES (?,?)",(event["event_id"],json.dumps(event)))
                            inserted=True
                    elif existing[0] and json.loads(existing[0])!=event:
                        status,payload=409,{"accepted":False}
                else:
                    status,payload=404,{}
                db.commit()
                # Signal only after a successful durable new insert. Network
                # writes never hold the DB lock. A lost response remains safe.
                if inserted:changed.notify()
            except (ValueError,KeyError,TypeError,sqlite3.Error):
                db.rollback()
                status,payload=400,{}
        return self.respond(status,payload)

# Restrict listening to the local supervisor, never the public interface.
with BoundedReceiverServer(("127.0.0.1",a.port),Receiver) as server:
    print("Local agent wake inbox ready.",flush=True)
    server.serve_forever()
