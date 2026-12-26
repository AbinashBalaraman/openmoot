"""Native OpenMoot integration replay. Local, generated fixtures and throwaway room keys only."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import io
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import time
from urllib.error import HTTPError
from urllib.request import build_opener, ProxyHandler, Request

from PIL import Image, PngImagePlugin

CLIENT = build_opener(ProxyHandler({}))
MAIN, OTHER = "opm-png-a", "opm-png-b"

def wait_for(check, seconds=7):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        result = check()
        if result:
            return result
        time.sleep(.015)
    raise AssertionError("fixture deadline")

def wire(origin, method, path, key=None, payload=None, room=MAIN, headers=None):
    assert re.fullmatch(r"http://127\.0\.0\.1:\d+", origin)
    h = dict(headers or {})
    if key:
        h["Authorization"] = "Bearer " + key
    if isinstance(payload, dict):
        h["Content-Type"] = "application/json"
        payload = json.dumps(payload).encode()
    req = Request(origin + "/api/v1" + path + "?room=" + room, data=payload, headers=h, method=method)
    try:
        with CLIENT.open(req, timeout=18) as res:
            return res.status, res.headers, res.read(1_000_000)
    except HTTPError as err:
        with err:
            return err.code, err.headers, err.read(1_000_000)

def ok(result, expected=200):
    status, _, data = result
    assert status == expected, f"expected {expected}, received {status}"
    return json.loads(data)

def room(binary, db, code, env):
    raw = subprocess.check_output([binary,"create-room","--db",db,"--code",code,"--name",code,"--timezone","UTC","--json"],env=env)
    return json.loads(raw)["key"]

def port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return str(s.getsockname()[1])

def server_args(binary, db, config, portnum):
    args = [binary,"serve","--private","--db",db,"--host","127.0.0.1","--port",portnum,"--no-open"]
    if config is not None:
        args.extend(["--meeting-png-config",config])
    return args

@contextmanager
def server(binary, db, config, env):
    p = port()
    proc = subprocess.Popen(server_args(binary,db,config,p), env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    origin = "http://127.0.0.1:" + p
    def listening():
        assert proc.poll() is None, "fixture server exited during startup"
        try:
            with socket.create_connection(("127.0.0.1",int(p)),timeout=.2):
                return True
        except OSError:
            return False
    try:
        wait_for(listening)
        yield origin
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=8)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()

def upload(o, key, payload, code=MAIN):
    h = {"Content-Type":"application/octet-stream","X-OpenMoot-Attachment-Name":"generated-fixture.png"}
    return ok(wire(o,"POST","/attachments",key,payload,code,h),201)["attachment"]["id"]

def start(o,key):
    return ok(wire(o,"POST","/meeting/start",key,{"name":"Synthetic static picture"}))["meeting"]["key"]

def end(o,key, run):
    return ok(wire(o,"POST","/meeting/end",key,{"meeting":run}))

def route(run):
    return "/meeting/" + run + "/display/png"

def members(o, owner):
    return [
        ok(wire(o,"POST","/members",owner,{"name":name,"role":role})) for name,role in [
            ("Fixture Agent Host","agent"),("Fixture Agent Attendee","agent"),("Fixture Guest","guest")]
    ]

def verify_pixels(original_like):
    with Image.open(io.BytesIO(original_like)) as im:
        assert im.format == "PNG" and im.mode == "RGBA" and im.size == (2,1)
        assert [im.getpixel((0,0)), im.getpixel((1,0))] == [(211,22,99,127),(18,91,207,255)]
        assert not im.info
    assert b"fixture metadata not for derivative" not in original_like
    assert b"unused trailer" not in original_like

def run(binary, config):
    with tempfile.TemporaryDirectory(prefix="openmoot-meeting-png-") as d:
        root = Path(d)
        env = {"HOME":d, "PATH":"/usr/bin:/bin", "LANG":"C.UTF-8"}
        bad_config = root/"bad.json"
        bad_config.write_text("{}")
        missing = root/"must-not-create.sqlite"
        bad_result = subprocess.run(server_args(binary,missing,bad_config,port()),env=env,capture_output=True,timeout=15)
        assert bad_result.returncode != 0 and not missing.exists() and not bad_result.stdout
        valid = json.loads(Path(config).read_text())
        launcher = Path(valid["launcher"]).resolve(strict=True)

        # A trusted, test-only operator launcher holds normal decoding at an explicit
        # file gate. This is not a server setting, endpoint, or app-distributed helper.
        # On release it executes the exact unmodified production launcher.
        entered, proceed = root/"entered",root/"proceed"
        wrapper = root/"gated-launcher.py"
        wrapper.write_text("import os,sys,time\nfrom pathlib import Path\n"
            "if sys.argv[1]=='normalize':\n"
            f"    Path({str(entered)!r}).touch()\n"
            "    deadline=time.monotonic()+5\n"
            f"    while not Path({str(proceed)!r}).exists():\n"
            "        if time.monotonic()>deadline: sys.exit(2)\n"
            "        time.sleep(.01)\n"
            f"os.execv(sys.executable,[sys.executable,'-I','-B',{str(launcher)!r},*sys.argv[1:]])\n")
        gated = root/"gated.json"
        gated.write_text(json.dumps({**valid,"launcher":str(wrapper)}))
        db = root/"fixture.sqlite"
        owner = room(binary,db,MAIN,env)
        other = room(binary,db,OTHER,env)

        im = Image.new("RGBA",(2,1))
        im.putdata([(211,22,99,127),(18,91,207,255)])
        info = PngImagePlugin.PngInfo()
        info.add_text("fixture","fixture metadata not for derivative")
        fp = io.BytesIO()
        im.save(fp,format="PNG",pnginfo=info)
        png = fp.getvalue() + b"unused trailer"

        with server(binary,db,None,env) as o:
            who = members(o,owner)
            host, attendee, guest = (q["api_key"] for q in who)
            key = start(o,host)
            off = ok(wire(o,"GET","/state",owner))["today"]
            assert off["png_enabled"] is False and off["open"]["png"] is None
            assert wire(o,"GET",route(key),attendee)[0] == 503
            assert wire(o,"PUT",route(key),host,{"attachment_id":1})[0] == 503
            assert wire(o,"PUT","/meeting/"+key+"/display",host,{"text":"Text stays."})[0] == 200

        with server(binary,db,config,env) as o:
            original = upload(o,host,png)
            foreign = upload(o,other,png,OTHER)
            invalid = upload(o,host,b"not an image")
            assert wire(o,"GET",route(key),None)[0] == 401
            assert wire(o,"GET",route(key),other)[0] == 401
            assert wire(o,"GET",route(key),other,room=OTHER)[0] == 404
            assert wire(o,"PUT",route(key),attendee,{"attachment_id":original})[0] == 403
            assert wire(o,"DELETE",route(key),guest)[0] == 403
            assert wire(o,"PUT",route(key),host,{"attachment_id":foreign})[0] == 404
            assert wire(o,"GET",route("c"+key[1:]),attendee)[0] == 404
            assert wire(o,"PUT",route(key),host,{"attachment_id":original,"url":"fixture"})[0] == 400
            result = ok(wire(o,"PUT",route(key),host,{"attachment_id":original}))["png"]
            today = ok(wire(o,"GET","/state",guest))["today"]
            assert today["png_enabled"] and today["open"]["png"] == result
            assert today["open"]["display"]["text"] == "Text stays."
            assert wire(o,"PUT",route(key),owner,{"attachment_id":invalid})[0] == 422
            status, headers, canonical = wire(o,"GET",route(key),guest)
            assert status == 200 and len(canonical) == result["size"] and len(canonical) <= 524288
            assert headers["Content-Type"] == "image/png" and headers["X-Content-Type-Options"] == "nosniff"
            assert headers["Cache-Control"] == "no-store"
            assert int(headers["X-OpenMoot-Display-Generation"]) == result["generation"]
            verify_pixels(canonical)
            assert wire(o,"GET",f"/attachments/{original}/download",guest)[2] == png

        with server(binary,db,config,env) as o:
            assert wire(o,"GET",route(key),attendee)[2] == canonical
            assert ok(wire(o,"DELETE",route(key),owner)) == {"png":None}
            assert wire(o,"GET",route(key),guest)[0] == 404
            updated = ok(wire(o,"PUT",route(key),owner,{"attachment_id":original}))["png"]
            assert updated["generation"] > result["generation"]
            assert wire(o,"DELETE",f"/attachments/{original}",host)[0] == 200
            assert wire(o,"GET",route(key),guest)[0] == 404

        with server(binary,db,gated,env) as o, ThreadPoolExecutor(max_workers=1) as pool:
            def check_race(actor, current, change, expect):
                source = upload(o,owner,png)
                entered.unlink(missing_ok=True)
                proceed.unlink(missing_ok=True)
                future = pool.submit(wire,o,"PUT",route(current),actor,{"attachment_id":source})
                try:
                    wait_for(entered.exists)
                    started = time.monotonic()
                    assert wire(o,"GET","/state",attendee)[0] == 200
                    assert time.monotonic()-started < 3
                    assert wire(o,"PUT",route(current),owner,{"attachment_id":source})[0] == 409
                    change(source)
                finally:
                    proceed.touch()
                assert future.result()[0] == expect
                assert wire(o,"GET",route(current),attendee)[0] == 404
            check_race(host,key,lambda _: ok(wire(o,"DELETE",route(key),owner)),409)
            check_race(host,key,lambda aid: ok(wire(o,"DELETE",f"/attachments/{aid}",owner)),409)
            check_race(host,key,lambda _: end(o,owner,key),409)
            new = start(o,host)
            assert new != key and wire(o,"GET",route(new),attendee)[0] == 404
            host_id = who[0]["member"]["id"]
            check_race(host,new,lambda _: ok(wire(o,"POST",f"/members/{host_id}/replace-key",owner,{})),401)
        print("PASS: real native REST, sandbox preflight, trusted derivative and exact pixels, no fallback, single permit, four stale races, scoped rooms and cleanup.")

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary")
    p.add_argument("config")
    a = p.parse_args()
    run(str(Path(a.binary).resolve(strict=True)),Path(a.config).resolve(strict=True))
