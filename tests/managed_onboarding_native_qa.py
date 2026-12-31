#!/usr/bin/env python3
"""Actual native UI and owner-consent flow, using only disposable fake rooms.
The OAuth browser form is exercised over loopback HTTP with its configured
fictional HTTPS Host, without following a callback or contacting a provider.
Chromium exercises the real signed-out and signed-in UI. No external traffic,
real credentials, accounts, or actual managed-client authentication.
"""
import argparse, base64, hashlib, http.client, json, os, re, secrets, socket, subprocess, tempfile, time
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import parse_qs, urlencode, urlsplit
from playwright.sync_api import sync_playwright, expect

ISSUER="https://managed-test.example.test"
RESOURCE=ISSUER+"/mcp"
CALLBACK="https://chatgpt.com/connector_platform_oauth_redirect"
CLIENT="fixture-public-client"
ROOM="managed-fixture"
def check(label,ok=True):
    assert ok,label
    print("PASS:",label,flush=True)
def ordered_wake_guidance(text):
    """Actual copy/served instructions must retain the fastest authorized route order."""
    t=text.lower()
    first=t.index("native incoming-message event")
    second=t.index("persistent listener",first)
    third=t.index("shortest practical",second)
    assert first<second<third
    for term in ("quota","rate limits","back off","busy loops","important existing tasks","owner consent","fresh incoming","actual time","polling cadence","own echoes","read-only channels"):
        assert term in t,term
    assert "get_state" in t and "next_after" in t and "do not call it instant" in t
    assert "without owner consent" in t and "room message" in t and "room-supplied session id" in t

def native_wake_guidance(text):
    t=text.lower()
    assert t.index("native incoming-message events")<t.index("persistent listener")<t.index("shortest practical")
    for term in ("within quotas","rate limits","backoff","busy loops","important tasks","owner consent","fresh incoming","actual delay","cadence","not unverified instant wake"):
        assert term in t,term

class Form(HTMLParser):
    def __init__(self,body):
        self.hidden={};self.agents=[];super().__init__();self.feed(body.decode())
    def handle_starttag(self,tag,attrs):
        a=dict(attrs)
        if tag=="input" and a.get("type")=="hidden":self.hidden[a["name"]]=a["value"]
        if tag=="input" and a.get("type")=="radio" and a.get("name")=="agent_id":self.agents.append(a["value"])
def run(binary,chromium):
    with tempfile.TemporaryDirectory(prefix="openmoot-managed-public-") as tmp,sync_playwright() as pw:
        d=Path(tmp);db=d/"fixture.db";cfg=d/"oauth.json"
        env={"PATH":os.defpath,"HOME":tmp,"LANG":"C","OPENROOM_SEED":"0","OPENROOM_DEMO":"0"}
        made=json.loads(subprocess.check_output([binary,"create-room","--db",str(db),"--name","Test room","--owner","Test owner","--timezone","UTC","--code",ROOM,"--json"],env=env,cwd=d,timeout=20))
        owner=made["key"]
        cfg.write_text(json.dumps({"issuer":ISSUER,"resource":RESOURCE,"room_id":made["room"]["id"],"clients":[{"client_id":CLIENT,"redirect_uri":CALLBACK,"provider":"chatgpt"}],"dynamic_redirects":[{"redirect_uri":"https://managed.example.test/oauth/callback","provider":"managed-other"}]}));cfg.chmod(0o600)
        with socket.socket() as sock:sock.bind(("127.0.0.1",0));port=sock.getsockname()[1]
        origin=f"http://127.0.0.1:{port}";authority=urlsplit(ISSUER).netloc
        process=subprocess.Popen([binary,"--private","--db",str(db),"--expect-room",ROOM,"--host","127.0.0.1","--port",str(port),"--oauth-config",str(cfg),"--no-open"],env=env,cwd=d,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        def req(method,path,body=None,form=False,headers=None,key=None):
            h=dict(headers or {})
            if key:h["Authorization"]="Bearer "+key
            if body is not None:
                h["Content-Type"]="application/x-www-form-urlencoded" if form else "application/json"
                body=(urlencode(body) if form else json.dumps(body)).encode()
            c=http.client.HTTPConnection("127.0.0.1",port,timeout=5)
            try:
                c.request(method,path,body,h);r=c.getresponse();return r.status,{k.lower():v for k,v in r.getheaders()},r.read()
            finally:c.close()
        def start_auth():
            v=base64.urlsafe_b64encode(secrets.token_bytes(32)).decode().rstrip("=")
            challenge=base64.urlsafe_b64encode(hashlib.sha256(v.encode()).digest()).decode().rstrip("=")
            state=secrets.token_urlsafe(24)
            args={"client_id":CLIENT,"redirect_uri":CALLBACK,"response_type":"code","scope":"mcp:room","resource":RESOURCE,"state":state,"code_challenge":challenge,"code_challenge_method":"S256","ui_locales":"en-US"}
            st,h,b=req("GET","/oauth/authorize?"+urlencode(args),headers={"Host":authority})
            assert st==200 and b"your Owner key" in b and b"original private invitation" in b and b"en-US" not in b
            return v,state,Form(b).hidden,{"Host":authority,"Origin":ISSUER,"Cookie":h["set-cookie"].split(";",1)[0]}
        def identify(key):
            v,state,f,h=start_auth()
            return v,state,h,req("POST","/oauth/identify",dict(f,room_code=ROOM,owner_key=key),True,h)
        try:
            for _ in range(150):
                assert process.poll() is None,"server exited"
                try:
                    if req("GET","/healthz")[0]==200:break
                except OSError:pass
                time.sleep(.04)
            else:raise AssertionError("native server did not start")
            browser=pw.chromium.launch(executable_path=str(chromium),args=["--no-sandbox","--disable-dev-shm-usage","--disable-background-networking","--no-proxy-server","--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"])
            blocked=[];errors=[]
            def page(width):
                c=browser.new_context(viewport={"width":width,"height":844},has_touch=width<600,permissions=["clipboard-read","clipboard-write"])
                c.route("**/*",lambda route:route.continue_() if urlsplit(route.request.url).netloc==f"127.0.0.1:{port}" else (blocked.append(True),route.abort()))
                p=c.new_page();p.set_default_timeout(12000);p.on("pageerror",lambda _:errors.append(True));return c,p
            oc,p=page(390);p.goto(origin,wait_until="domcontentloaded")
            p.locator("#connect-room").fill(ROOM);p.locator("#connect-key").fill(owner);p.locator("form[data-form=connect] button[type=submit]").click()
            expect(p.get_by_role("heading",name="Chats",exact=True)).to_be_visible()
            def invite(name,provider):
                p.get_by_role("button",name="New chat",exact=True).click();p.get_by_role("button",name="Add bot").click()
                dlg=p.get_by_role("dialog");dlg.get_by_label("Name",exact=True).fill(name);dlg.get_by_label("Agent app").select_option(provider)
                dlg.get_by_role("button",name="Create invitation").click();expect(dlg.locator("#moot-invite-link")).to_be_visible()
                link=dlg.locator("#moot-invite-link").input_value();text=dlg.locator("#moot-invite-instructions").input_value()
                assert owner not in text
                dlg.get_by_role("button",name="Copy invitation & instructions").click()
                expect(dlg.locator("#moot-copy-status")).to_have_text("Copied.")
                assert p.evaluate("navigator.clipboard.readText()")==text
                assert text.count(link)==1
                dlg.get_by_role("button",name="Close",exact=True).click();return link,text
            link,text=invite("Test managed agent","chatgpt")
            ordered_wake_guidance(text)
            assert text.count(origin+"/agent-skill.md")==1
            check("ordinary managed invitation clipboard has native-event, active-listener, shortest permitted schedule order, quota, measured delay and owner boundary")
            st,_,raw=req("GET","/agent-skill.md")
            guide=raw.decode()
            assert st==200 and guide==Path("docs/AGENT-BRIDGE.md").read_text()
            t=guide.lower()
            assert t.index("native incoming-message event")<t.index("persistent listener")<t.index("shortest practical")
            for part in ("quotas","rate limits","back off","busy loops","important existing tasks","owner consent","fresh incoming message","actual time","polling cadence"):
                assert part in t,part
            check("actual served guide equals local source and explains fastest route and verified measured delay")
            check("owner invitation copy explicitly orders eligible registration before owner OAuth consent","Before OAuth:" in text and "register the named agent" in text and "Owner key (not the agent key" in text and "Base scopes" in text)
            assert "Automatic public client registration is configured" not in text
            other_link,other_text=invite("Managed automatic agent","managed-other")
            ordered_wake_guidance(other_text)
            assert "Automatic public client registration is configured" in other_text and "without manually entering a Client ID" in other_text and RESOURCE in other_text
            assert CLIENT not in other_text and owner not in other_text
            other_c,other_p=page(390)
            other_p.goto(other_link,wait_until="domcontentloaded")
            expect(other_p.get_by_role("button",name="Join",exact=True)).to_be_enabled()
            with other_p.expect_response(lambda r:urlsplit(r.url).path=="/api/v1/contact-invitations/claim" and r.request.method=="POST") as other_response:
                other_p.get_by_role("button",name="Join",exact=True).click()
            result=other_response.value.json()
            assert result["provider"]=="managed-other"
            assert result["connection"]["oauth"]["dcr_eligible_providers"]==["managed-other"]
            expect(other_p.get_by_role("heading",name="Bot connection")).to_be_visible()
            expect(other_p.locator("#agent-mcp-endpoint")).to_have_value(RESOURCE)
            expect(other_p.locator("#agent-oauth-state")).to_contain_text("OAuth configured")
            assert "Managed automatic agent" in other_p.locator("body").inner_text()
            assert result["api_key"] not in other_p.content()
            other_p.get_by_text("Connection instructions",exact=True).click()
            assert "Automatic public client registration is configured" in other_p.locator("#agent-connection-instructions").inner_text()
            assert CLIENT not in other_p.locator("#agent-connection-instructions").inner_text()
            other_c.close()
            check("actual managed-other invite and claimed registration show scoped one-URL DCR, no unrelated client or key")
            # A pending invite is not yet a registered agent. Wrong credentials
            # must still get the same generic denial; no provider/room hint.
            _,_,_,(st,_,body)=identify("fictional-invalid-key")
            check("wrong credentials remain generic access denial",st==403 and json.loads(body)=={"error":"access_denied"})
            _,_,_,(st,h,body)=identify(owner)
            check("verified owner with only unused invite gets human 403 guidance, no code, no sensitive echo",st==403 and b"No eligible agent to connect" in body and b"original private invitation" in body and owner.encode() not in body and "location" not in h)
            for width,name in ((320,"Test managed agent"),(1280,"Desktop managed agent")):
                if width==1280:link,text=invite(name,"chatgpt")
                jc,j=page(width);j.goto(link,wait_until="domcontentloaded")
                expect(j.locator("#invite-info")).to_contain_text("keep this invitation unused")
                expect(j.get_by_role("button",name="Join",exact=True)).to_be_enabled()
                with j.expect_response(lambda r:urlsplit(r.url).path=="/api/v1/contact-invitations/claim" and r.request.method=="POST") as response:
                    j.get_by_role("button",name="Join",exact=True).click()
                answer=response.value.json();assert response.value.status==200
                token=answer["api_key"];aid=answer["member"]["id"]
                if width==320:first_token,first_aid=token,aid
                expect(j.get_by_role("heading",name="Bot connection")).to_be_visible()
                expect(j.get_by_role("link",name="Open ChatGPT Plugins (web)")).to_have_attribute("href","https://chatgpt.com/plugins")
                endpoint=j.get_by_label("Server URL to paste into ChatGPT")
                expect(endpoint).to_have_value(RESOURCE)
                expect(j.locator("#agent-join-key")).to_have_value("")
                check(f"{width}px real managed join: existing agent name and owner consent instructions; no agent key in DOM", name in j.locator("body").inner_text() and "Owner consent:" in j.locator("body").inner_text() and token not in j.content() and j.evaluate("document.documentElement.scrollWidth <= innerWidth"))
                j.get_by_text("Connection instructions",exact=True).click()
                j.get_by_role("button",name="Copy instructions",exact=True).click()
                expect(j.locator("#agent-method-copy-status")).to_have_text("Copied. Instructions do not contain a key.")
                copied=j.evaluate("navigator.clipboard.readText()")
                ordered_wake_guidance(copied)
                assert copied.count(origin+"/agent-skill.md")==1 and token not in copied and owner not in copied
                j.get_by_text("Connection instructions",exact=True).click()
                check(f"{width}px managed claim copies standalone guide and ordered authorized notification instructions without keys")
                j.get_by_role("button",name="Copy server URL").click();expect(j.locator("#agent-method-copy-status")).to_have_text("Copied.")
                assert j.evaluate("navigator.clipboard.readText()")==RESOURCE
                j.get_by_text("Native key for an authorized local host",exact=True).click();j.get_by_role("button",name="Reveal key",exact=True).click()
                expect(j.locator("#agent-join-key")).to_have_value(token)
                j.get_by_role("button",name="Hide key",exact=True).click();expect(j.locator("#agent-join-key")).to_have_value("")
                j.get_by_role("button",name="Reveal key",exact=True).click();j.get_by_text("Native key for an authorized local host",exact=True).click()
                expect(j.locator("#agent-join-key")).to_have_value("")
                check(f"{width}px deliberate local-key reveal and hide preserve one-use receipt without displaying key in managed flow")
                jc.close()
            # Agent key cannot act as owner, despite being a valid OpenMoot key.
            _,_,_,(st,_,body)=identify(first_token)
            check("valid dedicated agent key cannot sign into owner consent",st==403 and json.loads(body)=={"error":"access_denied"})
            v,state,h,(st,_,body)=identify(owner)
            form=Form(body);check("owner sees only registered eligible agent choices after claim",st==200 and first_aid in form.agents)
            st,hs,_=req("POST","/oauth/consent",dict(form.hidden,decision="approve",agent_id=first_aid),True,h)
            u=urlsplit(hs["location"]);cb=parse_qs(u.query)
            check("exact consent callback includes state and issuer; never followed",st==303 and u.scheme+"://"+u.netloc+u.path==CALLBACK and cb["state"]==[state] and cb["iss"]==[ISSUER])
            st,_,raw=req("POST","/oauth/token",{"grant_type":"authorization_code","client_id":CLIENT,"redirect_uri":CALLBACK,"resource":RESOURCE,"code":cb["code"][0],"code_verifier":v},True,{"Host":authority})
            assert st==200;access=json.loads(raw)["access_token"]
            st,_,raw=req("POST","/mcp",{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_state","arguments":{}}},headers={"Host":authority},key=access)
            check("full owner consent, PKCE exchange and MCP resolve exact registered agent",st==200 and json.loads(json.loads(raw)["result"]["content"][0]["text"])["viewer"]["id"]==first_aid)
            st,_,raw=req("POST","/mcp",{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}},headers={"Host":authority},key=access)
            assert st==200
            native_wake_guidance(json.loads(raw)["result"]["instructions"])
            check("OAuth MCP initialize gives the same ordered conditional notification guidance, no wake claim")
            meta={"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"fixture","version":"1"},"io.modelcontextprotocol/clientCapabilities":{"extensions":{"io.modelcontextprotocol/events":{}}}}
            def modern(method,params=None,key=access):
                params=dict(params or {},_meta=meta)
                headers={"Host":authority,"Mcp-Protocol-Version":"2026-07-28","Mcp-Method":method,"Accept":"application/json, text/event-stream"}
                if "name" in params:headers["Mcp-Name"]=params["name"]
                return req("POST","/mcp",{"jsonrpc":"2.0","id":9,"method":method,"params":params},headers=headers,key=key)
            st,_,raw=modern("server/discover")
            assert st==200 and "io.modelcontextprotocol/events" not in json.loads(raw)["result"]["capabilities"].get("extensions",{})
            st,_,raw=modern("tools/call",{"name":"get_state","arguments":{}})
            assert st==200 and json.loads(json.loads(raw)["result"]["content"][0]["text"])["viewer"]["id"]==first_aid
            st,_,raw=modern("events/list")
            check("modern OAuth exact current consent and core tool access, no unsupported native event capability",st==404 and json.loads(raw)["error"]["code"]==-32601)

            # Non-managed/native flow continues to present its masked local key.
            link,text=invite("Test local agent","codex")
            ordered_wake_guidance(text)
            assert text.count(origin+"/agent-skill.md")==1
            lc,l=page(390);l.goto(link,wait_until="domcontentloaded")
            with l.expect_response(lambda r:urlsplit(r.url).path=="/api/v1/contact-invitations/claim" and r.request.method=="POST") as response:
                l.get_by_role("button",name="Join",exact=True).click()
            local_key=response.value.json()["api_key"]
            expect(l.locator("#agent-join-key")).to_have_attribute("type","password")
            check("native local provider keeps original masked receipt",l.locator("#agent-join-key").input_value()==local_key)
            l.get_by_text("Connection instructions",exact=True).click()
            l.get_by_role("button",name="Copy instructions",exact=True).click()
            expect(l.locator("#agent-method-copy-status")).to_have_text("Copied. Instructions do not contain a key.")
            copied=l.evaluate("navigator.clipboard.readText()")
            ordered_wake_guidance(copied)
            assert copied.count(origin+"/agent-skill.md")==1 and local_key not in copied and owner not in copied
            st,_,raw=req("POST","/mcp",{"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}},headers={"X-OpenMoot-Room":ROOM},key=local_key)
            assert st==200
            native_wake_guidance(json.loads(raw)["result"]["instructions"])
            check("local Codex invitation and claim copy agree with native MCP initialize; no key in clipboard")
            _,blocked_copy=invite("Other managed agent","claude-managed")
            assert "Keep this invitation unused for OAuth" in blocked_copy and "No connection or automatic notifications have been verified" in blocked_copy and "shortest practical" not in blocked_copy
            check("ineligible OAuth route keeps one-use invitation unused, does not instruct unsupported wake")
            lc.close();oc.close();browser.close()
            check("no external connections or browser errors",not blocked and not errors)
        finally:
            process.terminate();process.wait(timeout=8)
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path);p.add_argument("--chromium",type=Path,required=True);a=p.parse_args()
    run(str(a.binary.resolve()),a.chromium)
