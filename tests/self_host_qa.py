#!/usr/bin/env python3
"""Exercise real protected bootstrap, native/GUI, concurrency and restart.
Only disposable synthetic installations; no external services or real keys.
"""
import argparse,concurrent.futures,hashlib,http.client,json,os,pathlib,socket,sqlite3,stat,subprocess,tempfile,time
P=pathlib.Path
ap=argparse.ArgumentParser()
ap.add_argument("binary",type=P)
ap.add_argument("--chromium",type=P)
ap.add_argument("--screenshots",type=P)
ap.add_argument("--launcher",type=P,help="Also run the real one-command native installer for browser or API setup")
args=ap.parse_args()
binary=args.binary.resolve()
checks=[]
def verify(label,ok=True):
    assert ok,label
    checks.append(label);print("PASS",label,flush=True)
class Install:
    def __init__(self,parent,name):
        self.parent=P(parent);self.dir=self.parent/name
        self.log=self.parent/(name+".service.txt")
        self.proc=None
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0));self.port=sock.getsockname()[1]
        self.origin=f"http://127.0.0.1:{self.port}"
    def start(self,launcher=False,extra_args=()):
        assert self.proc is None
        command=[str(binary),"--private","--self-host-dir",str(self.dir),"--host","127.0.0.1","--port",str(self.port),"--no-open"]
        command.extend(extra_args)
        env=os.environ.copy()
        env["OPENMOOT_SIGNUP_SYNTHETIC"]="loopback-test"
        env.pop("OPENROOM_PUBLIC",None)
        if launcher:
            env.update(OPENMOOT_DATA_DIR=str(self.dir),OPENMOOT_PORT=str(self.port),OPENMOOT_OFFLINE="1")
            command=[str(args.launcher.resolve()),"native"]
        with self.log.open("ab")as log:
            self.proc=subprocess.Popen(command,stdout=log,stderr=log,env=env)
        deadline=time.monotonic()+240
        while time.monotonic()<deadline:
            if self.proc.poll()is not None:raise AssertionError("Server exited before health: "+str(self.proc.returncode))
            try:
                status,_,_=self.request("GET","/healthz"); 
                if status==200:return
            except OSError:pass
            time.sleep(.15)
        raise AssertionError("Server health timeout")
    def stop(self):
        if self.proc:
            self.proc.terminate()
            try:self.proc.wait(10)
            except subprocess.TimeoutExpired:self.proc.kill();self.proc.wait()
            self.proc=None
    def request(self,method,path,body=None,key=None,headers=None):
        h={}
        if body is not None:h["Content-Type"]="application/json"
        if key:h["Authorization"]="Bearer "+key
        h.update(headers or {})
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=6)
        try:
            c.request(method,path,body=json.dumps(body).encode() if body is not None else None,headers=h)
            r=c.getresponse();return r.status,dict(r.getheaders()),r.read()
        finally:c.close()
    def setup(self,code,**kw):
        return self.request("POST","/api/v1/self-host/setup",{"code":code,"name":"Research workspace","owner":"Asha","timezone":"UTC"},headers={"Origin":self.origin,**kw})
    def state(self,credentials):
        st,_,raw=self.request("GET","/api/v1/state?room="+credentials["room_code"],key=credentials["api_key"])
        assert st==200;return json.loads(raw)
    def code(self):
        return (self.dir/"setup-code").read_text().strip()
    def reject_start(self,dir_path):
        cmd=[str(binary),"--private","--self-host-dir",str(dir_path),"--port","0","--no-open"]
        r=subprocess.run(cmd,capture_output=True,timeout=5);assert r.returncode!=0
    def assert_log_private(self,*secrets):
        data=self.log.read_text()
        assert all(secret not in data for secret in secrets)
def snapshot_db(source,dst):
    c=sqlite3.connect("file:"+str(source)+"?mode=ro",uri=True)
    t=sqlite3.connect(dst)
    try:c.backup(t)
    finally:t.close();c.close()
    dst.chmod(0o600)
def private(path,mode):
    return not path.is_symlink() and stat.S_IMODE(path.stat().st_mode)==mode

with tempfile.TemporaryDirectory(prefix="selfhost-accept-")as tmp:
  a=Install(tmp,"api")
  try:
    a.start(launcher=bool(args.launcher and not args.chromium))
    code=a.code()
    st,_,body=a.request("GET","/")
    verify("clean one-room install serves first-run GUI at ordinary root",st==200 and b"One-time setup code" in body and code.encode() not in body)
    verify("setup directory and code file are private",private(a.dir,0o700) and private(a.dir/"setup-code",0o600) and len(code)==64)
    verify("no anonymous demo bootstrap",a.request("GET","/api/v1/bootstrap")[0]==404)
    verify("reject missing Origin and spoofed outside origin",a.request("POST","/api/v1/self-host/setup",{"code":code})[0]==403 and a.setup(code,Origin="https://outside.example")[0]==403)
    verify("reject external Host even with matching external Origin",a.setup(code,Host="outside.example",Origin="http://outside.example")[0]==403)
    verify("reject unsupported content type",a.setup(code,**{"Content-Type":"text/plain"})[0]==403)
    verify("wrong setup code rejected without reflection",a.setup("0"*64)[0]==403 and code.encode() not in a.setup("1"*64)[2])
    verify("no setup receipt or owner before correct code",not(a.dir/"owner-access.json").exists() and json.loads(a.request("GET","/healthz")[2])["rooms"]==0)
    # Restart with an expired pending code. Unused prior code must not survive.
    a.stop();past=time.time()-25*3600;os.utime(a.dir/"setup-code",(past,past));a.start()
    current=a.code()
    verify("expired unused code rotated at restart and prior rejected",current!=code and a.setup(code)[0]==403)
    # A primary DB image before the valid creation simulates missing later WAL.
    stale_primary=(a.dir/"openmoot.db").read_bytes()
    # Invalid timezone must not consume the code or latch a creation attempt.
    invalid=a.request("POST","/api/v1/self-host/setup",{"code":current,"name":"Research workspace","owner":"Asha","timezone":"Does/NotExist"},headers={"Origin":a.origin})
    verify("invalid fields do not latch or consume valid setup code",invalid[0]==400 and not(a.dir/"provision-attempted").exists())
    # Another process cannot open the same data dir; no other existing files changed.
    a.reject_start(a.dir);verify("concurrent second instance refused")
    with concurrent.futures.ThreadPoolExecutor(2)as pool:
        results=list(pool.map(lambda _:a.setup(current),range(2)))
    verify("concurrent valid requests create exactly one room",sorted(r[0]for r in results)==[201,404])
    creds=json.loads(next(r[2]for r in results if r[0]==201))
    verify("one-time code retired, private access receipt matches",not(a.dir/"setup-code").exists() and not(a.dir/"pending-room-code").exists() and not(a.dir/"provision-attempted").exists() and private(a.dir/"owner-access.json",0o600) and json.loads((a.dir/"owner-access.json").read_text())==creds)
    state=a.state(creds)
    verify("owner authenticated to exact selected workspace",state["room"]["name"]=="Research workspace" and state["viewer"]["name"]=="Asha" and state["viewer"]["role"]=="owner")
    verify("post-setup no native unauthenticated owner access",a.setup(current)[0]==404 and a.request("GET","/api/v1/state?room="+creds["room_code"])[0] in (401,403) and a.request("GET","/api/v1/bootstrap")[0]==404)
    verify("normal Chats shell replaces setup, explicit setup page unavailable",b"One-time setup code" not in a.request("GET","/")[2] and a.request("GET","/setup.html")[0]==404)
    verify("managed OAuth and URL auth remain opt-in",state["connection"]["oauth"]["available"] is False and state["connection"]["mcp_links"]["available"] is False)
    verify("private signup stays disabled even with synthetic legacy environment",json.loads(a.request("GET","/api/v1/signup/options")[2])=={"google":False,"email":False,"synthetic":False} and a.request("POST","/api/v1/signup/start",{"provider":"email","name":"Unexpected guest","email":"unused@example.invalid"})[0]==404)

    verify("raw /mcp still requires bearer",a.request("POST","/mcp",{"jsonrpc":"2.0","id":1,"method":"initialize"})[0]==401)
    a.stop();a.start();again=a.state(creds)
    verify("restart preserves same room, owner and credential",again["room"]["code"]==state["room"]["code"] and again["viewer"]["id"]==state["viewer"]["id"] and a.setup(current)[0]==404)
    a.assert_log_private(code,current,creds["api_key"]);verify("service logs contain neither setup code nor owner key")
    a.stop()
    # Enable an exact synthetic managed provider once, then add two independent
    # bot contacts without restarting or calling any external provider.
    conf=P(tmp)/"oauth.json";conf.write_text(json.dumps({"issuer":"https://moot.fixture.test","resource":"https://moot.fixture.test/mcp","room_id":creds["room_id"],"clients":[{"client_id":"test-client","redirect_uri":"https://client.fixture.test/callback","provider":"chatgpt"}]}));conf.chmod(0o600)
    a.start(extra_args=("--db",str(a.dir/"openmoot.db"),"--expect-room",creds["room_code"],"--oauth-config",str(conf)))
    metadata=a.request("GET","/.well-known/oauth-authorization-server",headers={"Host":"moot.fixture.test"})
    rm=a.request("GET","/.well-known/oauth-protected-resource/mcp",headers={"Host":"moot.fixture.test"})
    verify("one-time local operator config enables real MCP OAuth discovery",metadata[0]==200 and rm[0]==200 and json.loads(rm[2])["resource"]=="https://moot.fixture.test/mcp")
    bots=[]
    for name in ("Managed One","Managed Two"):
        st,_,raw=a.request("POST","/api/v1/contact-invitations?room="+creds["room_code"],{"kind":"agent","name":name,"provider":"chatgpt"},key=creds["api_key"]);assert st==200
        code=json.loads(raw)["join_path"].split("#",1)[1]
        st,_,raw=a.request("POST","/api/v1/contact-invitations/claim",{"code":code});assert st==200
        bot=json.loads(raw);assert bot["connection"]["oauth"]["available"] and not bot["connection"]["oauth"]["authorized"];bots.append(bot)
    verify("one configured room provisions two distinct eligible managed contacts without restart",bots[0]["member"]["id"]!=bots[1]["member"]["id"] and bots[0]["api_key"]!=bots[1]["api_key"])
    own=a.request("GET","/api/v1/agent-connection-options?room="+creds["room_code"],key=bots[0]["api_key"])
    foreign=a.request("GET","/api/v1/agent-connection-options?room="+creds["room_code"]+"&member_id="+bots[1]["member"]["id"],key=bots[0]["api_key"])
    verify("agent connection options preserve per-agent scope",own[0]==200 and foreign[0]==404 and json.loads(own[2])["member_id"]==bots[0]["member"]["id"])
    a.stop()
    # Synthetic damaged copies: never mutate the installation under test.
    broken=P(tmp)/"missing-db";broken.mkdir(mode=0o700)
    for name in ("room-code","owner-access.json"):
        (broken/name).write_bytes((a.dir/name).read_bytes());(broken/name).chmod(0o600)
    a.reject_start(broken);verify("marker and receipt with missing DB fail closed",not(broken/"openmoot.db").exists())
    wrong=P(tmp)/"mismatch";wrong.mkdir(mode=0o700)
    snapshot_db(a.dir/"openmoot.db",wrong/"openmoot.db")
    (wrong/"room-code").write_text("r000000000000\n");(wrong/"room-code").chmod(0o600)
    original=hashlib.sha256((wrong/"openmoot.db").read_bytes()).digest()
    a.reject_start(wrong);verify("wrong expected room rejected before any DB mutation",original==hashlib.sha256((wrong/"openmoot.db").read_bytes()).digest())
    # Pending state is bound to the exact intended room. Never adopt another DB.
    substituted=P(tmp)/"substituted";substituted.mkdir(mode=0o700)
    for name,value in (("pending-room-code","r000000000000\n"),("setup-code","f"*64+"\n")):
        (substituted/name).write_text(value);(substituted/name).chmod(0o600)
    snapshot_db(a.dir/"openmoot.db",substituted/"openmoot.db")
    before=hashlib.sha256((substituted/"openmoot.db").read_bytes()).digest();a.reject_start(substituted);verify("pending provision refuses unrelated substituted database before mutation",not(substituted/"owner-access.json").exists() and before==hashlib.sha256((substituted/"openmoot.db").read_bytes()).digest())
    # Negative: raw-primary image without committed WAL after a valid attempt.
    stale=P(tmp)/"raw-copy";stale.mkdir(mode=0o700)
    for name,value in (("pending-room-code",creds["room_code"]+"\n"),("provision-attempted",creds["room_code"]+"\n"),("setup-code","e"*64+"\n")):
        (stale/name).write_text(value);(stale/name).chmod(0o600)
    (stale/"openmoot.db").write_bytes(stale_primary);(stale/"openmoot.db").chmod(0o600)
    a.reject_start(stale);verify("attempted creation with stale raw DB (missing WAL) never reopens setup",not(stale/"owner-access.json").exists())
    early=P(tmp)/"pre-db-interruption";early.mkdir(mode=0o700)
    for name,value in (("pending-room-code","r000000000001\n"),("setup-code","a"*64+"\n")):
        (early/name).write_text(value);(early/name).chmod(0o600)
    a.reject_start(early);verify("interruption before DB creation requires explicit local recovery",not(early/"openmoot.db").exists())
    # Simulate an interrupted response after commit, before receipt finalization using a consistent SQLite backup.
    recovered=Install(tmp,"interrupted");recovered.dir.mkdir(mode=0o700)
    for name,value in (("pending-room-code",creds["room_code"]+"\n"),("provision-attempted",creds["room_code"]+"\n"),("setup-code","d"*64+"\n")):
        (recovered.dir/name).write_text(value);(recovered.dir/name).chmod(0o600)
    snapshot_db(a.dir/"openmoot.db",recovered.dir/"openmoot.db")
    try:
        recovered.start()
        verify("interrupted matching committed room recovers receipt without reopening setup",json.loads((recovered.dir/"owner-access.json").read_text())==creds and not (recovered.dir/"setup-code").exists() and not(recovered.dir/"provision-attempted").exists() and recovered.state(creds)["viewer"]["id"]==state["viewer"]["id"])
    finally:recovered.stop()
    unsafe=P(tmp)/"unsafe";unsafe.mkdir(mode=0o755)
    a.reject_start(unsafe);verify("insecure directory refused before DB creation",not(unsafe/"openmoot.db").exists())
    alias=P(tmp)/"alias";alias.symlink_to(a.dir,target_is_directory=True)
    a.reject_start(alias);verify("symlinked state directory refused")
    link=P(tmp)/"linked";link.mkdir(mode=0o700);(link/"setup-code").symlink_to(a.dir/"room-code")
    a.reject_start(link);verify("symlinked setup-code file refused",not(link/"openmoot.db").exists())
  finally:a.stop()
  if args.chromium:
    from playwright.sync_api import sync_playwright,expect
    b=Install(tmp,"browser")
    try:
      b.start(launcher=bool(args.launcher))
      code=b.code()
      with sync_playwright()as pw:
        browser=pw.chromium.launch(executable_path=str(args.chromium),args=["--no-sandbox","--disable-dev-shm-usage","--disable-background-networking","--no-proxy-server","--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"])
        ctx=browser.new_context(viewport={"width":390,"height":844},is_mobile=True,has_touch=True,device_scale_factor=1,permissions=["clipboard-read","clipboard-write"])
        page=ctx.new_page();errors=[];outside=[]
        page.on("pageerror",lambda e: errors.append(str(e)))
        page.on("request",lambda r:outside.append(r.url) if r.url.startswith(("http://","https://")) and not r.url.startswith(b.origin+"/") else None)
        page.goto(b.origin+"/",wait_until="domcontentloaded")
        expect(page.get_by_role("heading",name="Make it yours.")).to_be_visible(timeout=10000)
        if args.screenshots:
            args.screenshots.mkdir(parents=True,exist_ok=True)
            page.screenshot(path=str(args.screenshots/"setup-mobile.png"))
        page.get_by_label("Workspace name").fill("Test studio");page.get_by_label("Your name").fill("Asha");page.get_by_label("Time zone").fill("UTC");page.get_by_label("One-time setup code").fill(code)
        page.get_by_role("button",name="Create workspace").click()
        expect(page.get_by_role("heading",name="Chats",exact=True)).to_be_visible(timeout=20000)
        verify("real phone-width first-run form enters ordinary Chats")
        if args.screenshots:page.screenshot(path=str(args.screenshots/"chats-mobile.png"))
        page.get_by_role("button",name="New chat",exact=True).click();page.get_by_role("button",name="Add bot").click()
        page.get_by_label("Name",exact=True).fill("Atlas");page.get_by_label("Agent app").select_option("codex")
        expect(page.locator("#moot-provider-method")).to_contain_text("Dedicated key");page.get_by_role("button",name="Create invitation").click()
        expect(page.locator("#moot-invite-link")).to_be_visible();p=page.locator("#moot-invite-instructions").input_value()
        verify("owner can add ordinary dedicated bot via provider-specific GUI","OPENMOOT_AGENT_KEY" in p and code not in p and json.loads((b.dir/"owner-access.json").read_text())["api_key"] not in p)
        page.get_by_role("button",name="Close",exact=True).click()
        page.reload(wait_until="domcontentloaded");expect(page.get_by_role("heading",name="Chats",exact=True)).to_be_visible(timeout=20000)
        verify("browser session reconnects to same room after reload")
        verify("no browser errors or off-origin fetches",not errors and not outside)
        browser.close()
      creds=json.loads((b.dir/"owner-access.json").read_text());b.assert_log_private(code,creds["api_key"])
      verify("actual installer GUI did not leak owner or setup secret in logs")
    finally:b.stop()
print(f"{len(checks)} self-host acceptance checks passed")
