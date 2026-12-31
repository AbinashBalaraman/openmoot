#!/usr/bin/env python3
"""Loopback-only stock multi-client OAuth, provider binding and optional bounded DCR.

Form protocol exercised without a browser or external provider. Independently
verified browser/TLS and actual provider eligibility are separate gates.
"""
import argparse, base64, hashlib, http.client, json, os, secrets, socket, subprocess, tempfile, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from contextlib import contextmanager
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlencode, urlsplit, parse_qs

ISSUER="https://oauth.fixture.test:8443"; RESOURCE=ISSUER+"/mcp"; HOST=urlsplit(ISSUER).netloc
ROOM="oauth-provider-fixture"; SCOPE="mcp:room"
CLIENT_A="fixture-chat-public"; CLIENT_B="fixture-claude-public"
REDIRECT_A="https://chatgpt.com/connector_platform_oauth_redirect"; REDIRECT_B="https://claude.fixture.test/callback"; REDIRECT_D="https://managed.fixture.test/callback"
class Form(HTMLParser):
    def __init__(self,body):self.hidden={};self.agents=[];super().__init__();self.feed(body.decode())
    def handle_starttag(self,tag,attributes):
        a=dict(attributes)
        if tag=="input" and a.get("type")=="hidden":self.hidden[a["name"]]=a["value"]
        if tag=="input" and a.get("type")=="radio" and a.get("name")=="agent_id":self.agents.append(a["value"])
def pair():
    verifier=base64.urlsafe_b64encode(secrets.token_bytes(32)).decode().rstrip("=")
    return verifier,base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")
class Server:
    def __init__(self,port):self.port=port
    def call(self,method,path,body=None,key=None,form=False,headers=None,raw=None):
        h={"Host":HOST,**(headers or {})}
        if key:h["Authorization"]="Bearer "+key
        if body is not None:
            h.setdefault("Content-Type","application/x-www-form-urlencoded" if form else "application/json")
            raw=(urlencode(body) if form else json.dumps(body)).encode()
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=10)
        try:
            c.request(method,path,body=raw,headers=h);r=c.getresponse();return r.status,{k.lower():v for k,v in r.getheaders()},r.read()
        finally:c.close()
    def api(self,method,path,key=None,body=None,expected=200,**q):
        status,_,raw=self.call(method,"/api/v1"+path+"?"+urlencode({"room":ROOM,**q}),body,key)
        assert status==expected,(method,path,status,expected)
        return json.loads(raw)
    def rpc(self,key,method="tools/call",name="get_state",args=None,status=200):
        payload={"jsonrpc":"2.0","id":1,"method":method,"params":{"name":name,"arguments":args or {}}}
        code,_,body=self.call("POST","/mcp",payload,key,headers={"Accept":"application/json,text/event-stream","MCP-Protocol-Version":"2025-03-26"})
        assert code==status,(method,code,status)
        if code!=200:return None
        data=json.loads(body);result=data["result"];assert not result.get("isError"),"MCP tool failure"
        return json.loads(result["content"][0]["text"])
    def authorize(self,client,redirect,challenge,state="fixture-state"):
        params={"client_id":client,"redirect_uri":redirect,"response_type":"code","state":state,"scope":SCOPE,"resource":RESOURCE,"code_challenge":challenge,"code_challenge_method":"S256","ui_locales":"en-US"}
        return self.call("GET","/oauth/authorize?"+urlencode(params))
    def identify(self,client,redirect,owner,challenge):
        status,h,b=self.authorize(client,redirect,challenge);assert status==200
        cookie=h["set-cookie"].split(";",1)[0];headers={"Origin":ISSUER,"Cookie":cookie}
        fields=Form(b).hidden;fields.update(room_code=ROOM,owner_key=owner)
        status,h,b=self.call("POST","/oauth/identify",fields,form=True,headers=headers)
        assert status==200,("identify",status)
        f=Form(b);return f,headers
    def consent(self,f,h,agent=None,approve=True):
        body={**f.hidden,"decision":"approve" if approve else "deny"}
        if agent is not None:body["agent_id"]=agent
        code,headers,raw=self.call("POST","/oauth/consent",body,form=True,headers=h);assert code==303,("consent",code)
        url=urlsplit(headers["location"]);p=parse_qs(url.query);assert p["iss"]==[ISSUER] and p["state"]==["fixture-state"]
        return url,p
    def exchange(self,client,redirect,code,verifier,expected=200):
        return self.token({"grant_type":"authorization_code","client_id":client,"redirect_uri":redirect,"resource":RESOURCE,"code":code,"code_verifier":verifier},expected)
    def refresh(self,client,token,expected=200):
        return self.token({"grant_type":"refresh_token","client_id":client,"resource":RESOURCE,"refresh_token":token},expected)
    def token(self,p,expected):
        status,_,raw=self.call("POST","/oauth/token",p,form=True);assert status==expected,("token",status,expected);return json.loads(raw)
    def revoke(self,client,token):
        assert self.call("POST","/oauth/revoke",{"client_id":client,"token":token,"resource":RESOURCE},form=True)[0]==200

def run(binary,receipt):
    checks=[]
    def passed(name):checks.append(name);print("PASS:",name,flush=True)
    with tempfile.TemporaryDirectory(prefix="om-provider-oauth-") as temp:
        root=Path(temp);db=root/"room.sqlite";cfg=root/"oauth.json";env={"PATH":os.defpath,"HOME":temp,"LANG":"C","OPENROOM_SEED":"0","OPENROOM_DEMO":"0"}
        def create(code):
            cmd=[str(binary),"create-room","--db",str(db),"--name","Synthetic fixture","--owner","Owner","--timezone","UTC","--code",code,"--json"]
            p=subprocess.run(cmd,cwd=root,env=env,capture_output=True,timeout=15,check=True);return json.loads(p.stdout)
        primary=create(ROOM);foreign=create("other-fixture");owner=primary["key"];room_id=primary["room"]["id"]
        native_logs=[]
        @contextmanager
        def start(config=None):
            with socket.socket() as x:x.bind(("127.0.0.1",0));port=x.getsockname()[1]
            args=[str(binary),"--private","--db",str(db),"--expect-room",ROOM,"--host","127.0.0.1","--port",str(port),"--no-open"]
            if config:
                cfg.write_text(json.dumps(config));cfg.chmod(0o600);args.extend(["--oauth-config",str(cfg)])
            native_log=root/("native-"+str(len(native_logs))+".log")
            native_logs.append(native_log)
            with native_log.open("wb") as capture:
                p=subprocess.Popen(args,cwd=root,env=env,stdout=capture,stderr=subprocess.STDOUT)
            c=Server(port)
            try:
                deadline=time.monotonic()+15
                while time.monotonic()<deadline:
                    assert p.poll() is None,"server startup failed"
                    try:
                        if c.call("GET","/healthz")[0]==200:break
                    except OSError:pass
                    time.sleep(.045)
                else:raise AssertionError("server readiness deadline")
                yield c
            finally:p.terminate();p.wait(timeout=8)
        def invite(c,name,provider):
            i=c.api("POST","/contact-invitations",owner,{"name":name,"kind":"agent","provider":provider})
            j=c.api("POST","/contact-invitations/claim",body={"code":i["join_path"].split("#")[1]})
            assert j["provider"]==provider and j["mcp_enabled"]
            return j["api_key"],j["member"]["id"],j["connection"]["oauth"]
        def options(c,key,target=None):return c.api("GET","/agent-connection-options",key,**({"member_id":target} if target else {}))["oauth"]
        with start() as c:
            a,ai,no=invite(c,"Chat first","chatgpt"); assert no["available"] is False
            a2,a2i,_=invite(c,"Chat second","chatgpt")
            b,bi,_=invite(c,"Claude","claude-managed")
            legacy=c.api("POST","/members",owner,{"name":"Manual old"});lg=legacy["api_key"];lgi=legacy["member"]["id"]
            assert c.call("GET","/.well-known/oauth-authorization-server")[0]==404
            assert not options(c,a)["available"]
        legacy_config={"issuer":ISSUER,"resource":RESOURCE,"room_id":room_id,"agent_id":lgi,"client_id":"legacy-fixture-public","redirect_uri":REDIRECT_A}
        with start(legacy_config) as c:
            assert options(c,lg)["available"] and options(c,lg)["agent_selection"]=="pinned"
            assert not options(c,a)["available"] and not options(c,owner,ai)["available"]
            _,_,unavailable=invite(c,"Not pinned","custom");assert not unavailable["available"] and unavailable["reason"]=="agent_not_eligible"
            assert c.call("POST","/oauth/register",{})[0]==404
            assert "registration_endpoint" not in json.loads(c.call("GET","/.well-known/oauth-authorization-server")[2])
            passed("legacy pinned client retained; nonpinned new claim and owner/self options unavailable; DCR not advertised")
        config={"issuer":ISSUER,"resource":RESOURCE,"room_id":room_id,"clients":[{"client_id":CLIENT_A,"redirect_uri":REDIRECT_A,"provider":"chatgpt"},{"client_id":CLIENT_B,"redirect_uri":REDIRECT_B,"provider":"claude-managed"}],"dynamic_redirects":[{"redirect_uri":REDIRECT_D,"provider":"managed-other"}]}
        with start(config) as c:
            d,di,cap=invite(c,"Managed","managed-other")
            assert cap["available"] and cap["registration"]==["dcr"] and not cap["authorized"]
            owner_cap=c.api("GET","/state",owner)["connection"]["oauth"]
            assert set(owner_cap["eligible_providers"])=={"chatgpt","claude-managed","managed-other"}
            assert owner_cap["dcr_eligible_providers"]==["managed-other"] and cap["dcr_eligible_providers"]==["managed-other"]
            assert options(c,a)["dcr_eligible_providers"]==[] and options(c,b)["dcr_eligible_providers"]==[]
            assert options(c,a)["clients"][0]["client_id"]==CLIENT_A and options(c,a)["registration"]==["provided"] and options(c,a)["eligible_providers"]==["chatgpt"]
            assert options(c,b)["clients"][0]["client_id"]==CLIENT_B and not options(c,lg)["available"]
            assert c.api("GET","/agent-connection-options",a)["provider"]=="chatgpt" and c.api("GET","/agent-connection-options",lg)["provider"] is None
            assert cap["eligible_providers"]==["managed-other"]
            assert not options(c,owner,lgi)["available"]
            c.api("GET","/agent-connection-options",a,expected=404,member_id=bi)
            c.api("GET","/agent-connection-options",foreign["key"],expected=401,member_id=ai)
            status,_,meta=c.call("GET","/.well-known/oauth-authorization-server");meta=json.loads(meta);assert status==200 and meta["registration_endpoint"]==ISSUER+"/oauth/register" and "client_id_metadata_document_supported" not in meta
            passed("default-off, provider-bound own/owner capability, no foreign access, signed-out invitation claim DCR capability and exact discovery")
            v,ch=pair()
            assert c.authorize(CLIENT_A,"https://wrong.fixture.test/callback",ch)[0]==400
            assert c.authorize("unknown-client",REDIRECT_A,ch)[0]==400
            f,h=c.identify(CLIENT_A,REDIRECT_A,owner,ch);assert set(f.agents)=={ai,a2i}
            _,p=c.consent(f,h,bi);assert p["error"]==["access_denied"]
            f,h=c.identify(CLIENT_A,REDIRECT_A,owner,ch);_,p=c.consent(f,h,None,False);assert p["error"]==["access_denied"]
            f,h=c.identify(CLIENT_A,REDIRECT_A,owner,ch);_,p=c.consent(f,h,ai);code=p["code"][0];assert not options(c,a)["authorized"]
            c.exchange(CLIENT_B,REDIRECT_B,code,v,400);c.exchange(CLIENT_A,REDIRECT_B,code,v,400);c.exchange(CLIENT_A,REDIRECT_A,code,"z"*43,400)
            # The hint is authorized only at the browser authorization request.
            # The secretless code exchange remains unchanged and single-use.
            c.token({"grant_type":"authorization_code","client_id":CLIENT_A,"redirect_uri":REDIRECT_A,"resource":RESOURCE,"code":code,"code_verifier":v,"ui_locales":"en-US"},400)
            at=c.exchange(CLIENT_A,REDIRECT_A,code,v);assert options(c,a)["authorized"] and not options(c,a2)["authorized"] and not options(c,b)["authorized"]
            assert c.rpc(at["access_token"])["viewer"]["id"]==ai
            status,_,raw=c.call("POST","/mcp",{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"synthetic","version":"1"}}},at["access_token"],headers={"Accept":"application/json,text/event-stream","MCP-Protocol-Version":"2025-03-26"})
            assert status==200,"OAuth initialize failed"
            onboarding=json.loads(raw)["result"]["instructions"].lower()
            assert all(x in onboarding for x in ("room owner can read and edit your notebook","not end-to-end encrypted","server operator can access stored notes")), "Notebook audience omitted for OAuth"
            c.api("GET","/state",at["access_token"],expected=401)
            passed("real consent filters exact provider/agent; wrong provider, deny, mismatched callback/client/PKCE, MCP-only exact selected identity, pending not authorized")
            v,ch=pair();f,h=c.identify(CLIENT_A,REDIRECT_A,owner,ch);_,p=c.consent(f,h,a2i);at2=c.exchange(CLIENT_A,REDIRECT_A,p["code"][0],v)
            v,ch=pair();f,h=c.identify(CLIENT_B,REDIRECT_B,owner,ch);assert f.agents==[bi];_,p=c.consent(f,h,bi);bt=c.exchange(CLIENT_B,REDIRECT_B,p["code"][0],v)
            assert c.rpc(at2["access_token"])["viewer"]["id"]==a2i and c.rpc(bt["access_token"])["viewer"]["id"]==bi
            c.refresh(CLIENT_B,at["refresh_token"],400);c.revoke(CLIENT_B,at["refresh_token"]);assert c.rpc(at["access_token"])["viewer"]["id"]==ai
            grants=c.api("GET","/oauth-grants",owner)["connections"];assert len([g for g in grants if g["status"]=="active"])==3
            ga=next(g for g in grants if g["agent_id"]==ai and g["status"]=="active")
            assert ga["agent_name"]=="Chat first" and ga["client_id"]==CLIENT_A
            c.api("POST","/oauth-grants/"+ga["id"]+"/revoke",owner,{"confirm_grant_id":ga["id"]});c.rpc(at["access_token"],status=401)
            assert not options(c,a)["authorized"] and options(c,a2)["authorized"] and options(c,b)["authorized"]
            passed("multiple selected agents under same/different exact clients, refresh/revoke cross-client isolation and individual owner disconnect")
            register={"redirect_uris":[REDIRECT_D],"token_endpoint_auth_method":"none","grant_types":["authorization_code","refresh_token"],"response_types":["code"],"client_name":"Untrusted fixture name","application_type":"web"}
            for patch in [{"redirect_uris":["https://outside.fixture.test/callback"]},{"redirect_uris":[REDIRECT_D,REDIRECT_A]},
                          {"token_endpoint_auth_method":"client_secret_basic"},{"jwks_uri":"https://outside.fixture.test/keys"},{"jwks":{"keys":[]}},
                          {"application_type":"native"},{"software_statement":"untrusted.synthetic.statement"},{"software_statement":None},
                          {"client_id":CLIENT_A},{"client_secret":"synthetic-injected-secret"},{"client_assertion":"synthetic"},
                          {"registration_access_token":"synthetic"},{"registration_client_uri":"https://outside.fixture.test"},
                          {"token_endpoint_auth_signing_alg":"RS256"},{"TOKEN_ENDPOINT_AUTH_METHOD":"client_secret_basic"},
                          {"redirect_uri":REDIRECT_D},{"grant_type":"client_credentials"},{"response_type":"token"},{"response_mode":"form_post"},
                          {"grant_types":["authorization_code"]},{"response_types":["token"]},{"scope":"mcp:room admin"},
                          {"resource":ISSUER},{"resource":RESOURCE},{"audience":ISSUER},{"issuer":"https://outside.fixture.test"},
                          {"authorization_details":[{"type":"synthetic"}]},{"code_challenge_method":"plain"},{"require_pkce":False},
                          {"dpop_bound_access_tokens":True},{"dpop_bound_access_tokens":"false"},{"tls_client_certificate_bound_access_tokens":True},
                          {"require_pushed_authorization_requests":True},{"require_signed_request_object":True},
                          {"request_uris":["https://outside.fixture.test/request"]},{"request_object_signing_alg":"RS256"},
                          {"id_token_signed_response_alg":"none"},{"client_id_metadata_document_url":"https://outside.fixture.test/metadata"}]:
                assert c.call("POST","/oauth/register",{**register,**patch})[0]==400,("unsupported or invalid registration metadata",next(iter(patch)))
            for name in ("redirect_uris","token_endpoint_auth_method","grant_types","response_types"):
                omitted={k:v for k,v in register.items() if k!=name}
                assert c.call("POST","/oauth/register",omitted)[0]==400,("required registration metadata",name)
            hdr={"Content-Type":"application/json"}
            prefix=json.dumps(register)[:-1]
            for raw in (prefix+', "x_extension": 1, "x_extension": 2}',
                        prefix+', "x_extension": 1, "\\u0078_extension": 2}',
                        prefix+', "redirect_uris": ["https://outside.fixture.test/callback"]}',
                        prefix+', "token_endpoint_auth_method": "none"}',
                        prefix+', "client_name": "duplicate"}',
                        prefix+', "dpop_bound_access_tokens": false, "dpop_bound_access_tokens": true}',
                        prefix+', "x_extension": {"malformed": }}',
                        prefix+', "x_extension": "'+"x"*4097+'"}',
                        prefix+', "'+"x"*129+'": 1}',
                        json.dumps({**register,**{"ext-"+str(i):0 for i in range(64)}}),
                        '[]'):
                assert c.call("POST","/oauth/register",headers=hdr,raw=raw.encode())[0]==400,"malformed, duplicate or out-of-bounds registration accepted"
            passed("DCR preserves exact required public/redirect/grant/scope fields, rejects duplicates, bounds and explicit unsupported security metadata")
            # Realistic provider display/extension metadata. None of these
            # URLs are trusted or fetched, and even invalid external display
            # URLs can be discarded without effect. No value is stored or
            # returned.
            marker="ignored-dcr-metadata-"+secrets.token_hex(8)
            def registered_id(data):
                value=json.loads(data);cid=value["client_id"]
                assert cid.startswith("om_client_") and set(value)=={"client_id","redirect_uris","token_endpoint_auth_method","grant_types","response_types","application_type","scope"}
                assert value["redirect_uris"]==[REDIRECT_D] and value["token_endpoint_auth_method"]=="none"
                assert value["grant_types"]==["authorization_code","refresh_token"] and value["response_types"]==["code"]
                assert value["application_type"]=="web" and value["scope"]==SCOPE and marker.encode() not in data
                return cid
            # Exact observed managed-client extras: client_uri and logo_uri.
            # Disposable loopback HTTP witness catches any accidental network
            # dereference; no external provider or URL is contacted.
            fetched=[]
            class MetadataWitness(BaseHTTPRequestHandler):
                def log_message(self,*args):pass
                def do_GET(self):fetched.append(True);self.send_response(204);self.end_headers()
                do_HEAD=do_POST=do_PUT=do_PATCH=do_DELETE=do_OPTIONS=do_GET
            with ThreadingHTTPServer(("127.0.0.1",0),MetadataWitness) as witness:
                thread=threading.Thread(target=witness.serve_forever,daemon=True);thread.start()
                try:
                    url="http://127.0.0.1:"+str(witness.server_address[1])
                    exact_extras={"client_uri":url+"/client/"+marker,"logo_uri":url+"/logo/"+marker}
                    status,_,data=c.call("POST","/oauth/register",{**register,**exact_extras},headers={"Content-Type":"application/json; charset=utf-8"});assert status==201
                    rid=registered_id(data)
                    extras={"client_uri":"not a valid URL "+marker,"logo_uri":"https://outside.fixture.test/"+marker,
                            "policy_uri":"https://outside.fixture.test/privacy","tos_uri":"https://outside.fixture.test/terms",
                            "contacts":[marker+"@example.invalid"],"software_id":marker,"software_version":"1.2.3",
                            "client_name#ja-Jpan-JP":marker,"vendor_extension":{"unknown":[marker,{"nested":True}]},
                            "x-arbitrary":False,"dpop_bound_access_tokens":False,"tls_client_certificate_bound_access_tokens":False,
                            "require_pushed_authorization_requests":False,"require_signed_request_object":False}
                    status,_,extra_data=c.call("POST","/oauth/register",{**register,**extras});assert status==201
                    assert registered_id(extra_data)!=rid and not fetched
                finally:witness.shutdown();thread.join(timeout=5)
            assert not fetched,"discarded display metadata dereferenced"
            assert all(marker.encode() not in path.read_bytes() for path in root.glob("room.sqlite*") if path.is_file()),"discarded extension stored"
            assert not options(c,d)["authorized"]
            v,ch=pair()
            authorize={"client_id":rid,"redirect_uri":REDIRECT_D,"response_type":"code","state":"fixture-state","scope":SCOPE,"resource":RESOURCE,"code_challenge":ch,"code_challenge_method":"S256"}
            for invalid in ({**authorize,"resource":ISSUER},{k:v for k,v in authorize.items() if k!="resource"}):
                code,h,_=c.call("GET","/oauth/authorize?"+urlencode(invalid));assert code==303
                loc=urlsplit(h["location"]);query=parse_qs(loc.query)
                assert loc.scheme+"://"+loc.netloc+loc.path==REDIRECT_D and query["error"]==["invalid_request"] and "code" not in query and query["state"]==["fixture-state"] and query["iss"]==[ISSUER]
            code,_,page=c.authorize(rid,REDIRECT_D,ch);assert code==200 and marker.encode() not in page
            f,h=c.identify(rid,REDIRECT_D,owner,ch);assert f.agents==[di];_,denied=c.consent(f,h,ai);assert denied["error"]==["access_denied"]
            v,ch=pair();f,h=c.identify(rid,REDIRECT_D,owner,ch);assert f.agents==[di];_,p=c.consent(f,h,di);auth_code=p["code"][0]
            token={"grant_type":"authorization_code","client_id":rid,"redirect_uri":REDIRECT_D,"resource":RESOURCE,"code":auth_code,"code_verifier":v}
            assert c.token({**token,"resource":ISSUER},400)["error"]=="invalid_target"
            assert c.token({k:v for k,v in token.items() if k!="resource"},400)["error"]=="invalid_target"
            dt=c.exchange(rid,REDIRECT_D,auth_code,v)
            assert options(c,d)["authorized"] and c.rpc(dt["access_token"])["viewer"]["id"]==di
            assert options(c,a2)["authorized"] and options(c,b)["authorized"]
            passed("DCR accepts exact client_uri and logo_uri together plus arbitrary harmless extras, no dereference/echo/storage; exact resource, owner consent, provider and existing grants isolated")
            # At most eight per rolling hour, never create unbounded anonymous client rows.
            for _ in range(6):assert c.call("POST","/oauth/register",register)[0]==201
            assert c.call("POST","/oauth/register",register)[0]==429
            passed("optional persisted DCR exact allowlisted callback, public secretless client, provider-specific consent and registration rate bound")
        with start(config) as c:
            assert c.rpc(dt["access_token"])["viewer"]["id"]==di
            dt=c.refresh(rid,dt["refresh_token"]);assert options(c,d)["authorized"]
            c.api("POST","/members/"+a2i+"/replace-key",owner,{})
            c.rpc(at2["access_token"],status=401);assert not options(c,owner,a2i)["authorized"] and options(c,b)["authorized"]
            assert c.call("POST","/oauth/register",register)[0]==429
            passed("actual native restart persists DCR and active grant, cap persists, agent key replacement revokes only its scope")
        config["dynamic_redirects"]=[]
        with start(config) as c:
            c.rpc(dt["access_token"],status=401)
            assert not options(c,d)["available"] and c.call("POST","/oauth/register",register)[0]==404
            assert "registration_endpoint" not in json.loads(c.call("GET","/.well-known/oauth-authorization-server")[2])
            assert c.rpc(bt["access_token"])["viewer"]["id"]==bi
            passed("operator removal of callback disables registration and existing matching grant without harming other configured clients")
        assert all(marker.encode() not in path.read_bytes() for path in native_logs),"discarded extension logged"
        passed("discarded DCR extension marker absent from actual native logs and database files")
    report={"binary_sha256":hashlib.sha256(binary.read_bytes()).hexdigest(),"checks":checks,"scope":"local synthetic form and REST/MCP only; not live ChatGPT or other provider"}
    if receipt:receipt.write_text(json.dumps(report,indent=2)+"\n")
    print(f"{len(checks)}/{len(checks)} provider OAuth HTTP acceptance groups passed.")
if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("binary",type=Path);p.add_argument("--receipt",type=Path);a=p.parse_args();run(a.binary.resolve(strict=True),a.receipt)
