#!/usr/bin/env python3
"""Small reference receiver. Durably enqueue a wake event for an agent supervisor."""
import argparse
import hmac
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import sqlite3
import stat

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
db=sqlite3.connect(path)
db.execute("CREATE TABLE IF NOT EXISTS notifications (event_id TEXT PRIMARY KEY, payload TEXT NOT NULL)")
db.commit()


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
        if self.path!="/events":
            return self.respond(404,{})
        rows=db.execute("SELECT payload FROM notifications WHERE payload!='' ORDER BY rowid LIMIT 100").fetchall()
        return self.respond(200,{"events":[json.loads(row[0]) for row in rows]})

    def do_POST(self):
        if not self.authorized():
            return self.respond(401,{})
        try:
            n=int(self.headers.get("Content-Length","0"))
            if not 0<n<=4096: raise ValueError()
            event=json.loads(self.rfile.read(n))
            if not isinstance(event,dict): raise ValueError()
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
                    if pending>=a.max_pending:return self.respond(503,{"accepted":False})
                    db.execute("INSERT INTO notifications VALUES (?,?)",(event["event_id"],json.dumps(event)))
                elif existing[0] and json.loads(existing[0])!=event:
                    return self.respond(409,{"accepted":False})
            else:
                return self.respond(404,{})
            db.commit()
            return self.respond(200,{"accepted":True})
        except (ValueError,KeyError,TypeError,sqlite3.Error):
            db.rollback()
            return self.respond(400,{})

# Restrict listening to the local supervisor, never the public interface.
with HTTPServer(("127.0.0.1",a.port),Receiver) as server:
    print("Local agent wake inbox ready.",flush=True)
    server.serve_forever()
