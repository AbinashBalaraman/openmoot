#!/usr/bin/env python3
"""Standalone OpenMoot first-run GUI and one-use invitation navigation checks.

All data belongs to a disposable local workspace. OAuth route metadata uses
a fictional HTTPS issuer; no external client, signup, callback or email.
"""
import argparse,http.client,json,os,socket,subprocess,tempfile,time,uuid
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
class Installation:
    def __init__(self,binary,root):
        self.binary=str(Path(binary).resolve());self.root=Path(root);self.data=self.root/'workspace'
        self.env={'PATH':os.defpath,'HOME':str(self.root),'LANG':'C'}
        with socket.socket() as s:s.bind(('127.0.0.1',0));self.port=s.getsockname()[1]
        self.origin=f'http://127.0.0.1:{self.port}';self.process=None

    def start(self,*args):
        self.process=subprocess.Popen([self.binary,'--private','--self-host-dir',str(self.data),'--host','127.0.0.1','--port',str(self.port),'--no-open',*args],env=self.env,cwd=self.root,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        for _ in range(200):
            assert self.process.poll() is None,'server exited'
            try:
                if self.request('GET','/healthz')[0]==200:return
            except OSError:pass
            time.sleep(.05)
        raise AssertionError('health deadline')

    def stop(self):
        if self.process:
            self.process.terminate();self.process.wait(timeout=10);self.process=None

    def request(self,method,path,body=None,key=None):
        h={}
        if body is not None:h['Content-Type']='application/json'
        if key:h['Authorization']='Bearer '+key
        c=http.client.HTTPConnection('127.0.0.1',self.port,timeout=6)
        try:
            c.request(method,path,json.dumps(body).encode() if body is not None else None,h)
            r=c.getresponse();return r.status,r.read()
        finally:c.close()

    def owner_api(self,method,path,body=None,expected=200):
        status,raw=self.request(method,'/api/v1'+path+'?'+urlencode({'room':self.owner['room_code']}),body,self.owner['api_key'])
        assert status==expected,(method,path,status)
        return json.loads(raw)

    def members_named(self,name):
        return [m for m in self.owner_api('GET','/state')['room']['members'] if m['name']==name]

    def pending_named(self,name):
        return [m for m in self.owner_api('GET','/contact-invitations')['invitations'] if m['name']==name]

    def invite(self,name,provider='codex',kind='agent'):
        return self.owner_api('POST','/contact-invitations',{'name':name,'kind':kind,**({'provider':provider} if kind=='agent' else {})})

    def exact_agent(self,key):
        status,raw=self.request('GET','/api/v1/state?'+urlencode({'room':self.owner['room_code']}),key=key)
        assert status==200;return json.loads(raw)['viewer']['id']

def main(a):
    a.out.mkdir(parents=True,exist_ok=True)
    def check(name,**extra):print(json.dumps({'check':name,**extra}),flush=True)
    with tempfile.TemporaryDirectory(prefix='standalone-navigation-') as tmp,sync_playwright() as pw:
        server=Installation(a.binary,tmp);server.start()
        try:
            browser=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
            off_origin=[];errors=[]
            def page(width,scheme='light'):
                ctx=browser.new_context(viewport={'width':width,'height':844},is_mobile=True,has_touch=True,service_workers='block',color_scheme=scheme)
                p=ctx.new_page();p.set_default_timeout(25000)
                p.on('pageerror',lambda _:errors.append(1))
                p.on('request',lambda r:off_origin.append(1) if urlsplit(r.url).scheme in ('http','https') and urlsplit(r.url).netloc!=urlsplit(server.origin).netloc else None)
                return ctx,p
            ownerctx,owner=page(390)
            owner.goto(server.origin+'/',wait_until='commit')
            owner.get_by_label('Workspace name').fill('Synthetic standalone');owner.get_by_label('Your name').fill('Local owner');owner.get_by_label('Time zone').fill('UTC')
            code=(server.data/'setup-code').read_text().strip()
            owner.get_by_label('One-time setup code').fill(code);owner.get_by_role('button',name='Create workspace').click()
            expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
            server.owner=json.loads((server.data/'owner-access.json').read_text())
            assert not (server.data/'setup-code').exists() and server.owner_api('GET','/state')['viewer']['role']=='owner'
            status,raw=server.request('GET','/api/v1/signup/options');assert status==200 and json.loads(raw)=={'google':False,'email':False,'synthetic':False}
            check('protected ordinary standalone first-run GUI establishes one room; hosted signup remains disabled')
            # The standalone's supported local operator setup: an exact
            # fictional managed route so a ChatGPT-selected guest is eligible.
            server.stop()
            cfg=Path(tmp)/'oauth.json';cfg.write_text(json.dumps({'issuer':'https://local.fixture.test','resource':'https://local.fixture.test/mcp','room_id':server.owner['room_id'],'clients':[{'client_id':'local-fixture-public','redirect_uri':'https://client.fixture.test/callback','provider':'chatgpt'}]}));cfg.chmod(0o600)
            server.start('--db',str(server.data/'openmoot.db'),'--expect-room',server.owner['room_code'],'--oauth-config',str(cfg))
            owner.reload(wait_until='commit');expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
            assert server.owner_api('GET','/state')['connection']['oauth']['available']
            check('same self-host room restart preserves owner session and explicit local managed metadata')
            for width,scheme in ((320,'dark'),(390,'light')):
                ctx,p=page(width,scheme);reads=[];claims=[]
                def count(r):
                    route=urlsplit(r.url).path
                    if r.method=='POST' and route=='/api/v1/contact-invitations/info':reads.append(1)
                    if r.method=='POST' and route=='/api/v1/contact-invitations/claim':claims.append(1)
                p.on('request',count)
                status=p.locator('#invite-info');advice=p.locator('#invite-recovery');join=p.get_by_role('button',name='Join',exact=True)
                def open_inv(i,name):
                    p.goto(server.origin+i['join_path'],wait_until='commit')
                    expect(status).to_contain_text(name);expect(join).to_be_enabled()
                    assert not urlsplit(p.url).fragment
                def rejected(message):
                    expect(status).to_have_text(message);expect(join).to_be_disabled()
                    expect(advice).to_contain_text('Account → Contacts / Pending invitations')
                    expect(advice).to_contain_text('Never share keys.')
                    assert not urlsplit(p.url).fragment and p.locator('#agent-join-key').count()==0
                revoked=f'Revoked contact {width}';i=server.invite(revoked)
                open_inv(i,revoked);server.owner_api('DELETE','/contact-invitations/'+i['invitation']['id'])
                with p.expect_response(lambda r:urlsplit(r.url).path=='/api/v1/contact-invitations/claim') as response:join.click()
                assert response.value.status==404
                rejected('Join not confirmed for '+revoked+'.')
                assert not server.members_named(revoked) and len(claims)==1
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100)
                rect=advice.bounding_box();assert rect and rect['y']>=0 and rect['y']+rect['height']<=330,rect
                p.screenshot(path=str(a.out/f'recovery-{width}.png'));p.set_viewport_size({'width':width,'height':844})
                check('actual revoked invitation fails closed with visible owner recovery',width=width)
                pending=f'Pending contact {width}';i=server.invite(pending);prior=len(reads)
                open_inv(i,pending);assert len(reads)==prior+1 and len(claims)==1 and len(server.pending_named(pending))==1
                check('fresh same-tab hash promptly reads exact new invitation and disappears; no automatic claim',width=width)
                # Failure before commit and loss after real commit are both
                # uncertain to the browser, but distinct in the owner roster.
                def refuse(r):r.abort('failed')
                p.route('**/api/v1/contact-invitations/claim',refuse);join.click();rejected('Join not confirmed for '+pending+'.')
                assert not server.members_named(pending) and len(server.pending_named(pending))==1 and len(claims)==2
                owner.get_by_role('button',name='Settings and account',exact=True).click();owner.get_by_role('dialog',name='Account').get_by_role('button',name='Pending invitations',exact=True).click()
                expect(owner.get_by_role('dialog',name='Pending invitations').get_by_text(pending,exact=True)).to_be_visible()
                owner.get_by_role('dialog',name='Pending invitations').get_by_role('button',name='Close',exact=True).click()
                p.unroute('**/api/v1/contact-invitations/claim',refuse)
                open_inv(i,pending)
                def lose(r):
                    observed=r.fetch();assert observed.status==200;r.abort('failed')
                p.route('**/api/v1/contact-invitations/claim',lose);join.click();rejected('Join not confirmed for '+pending+'.')
                p.unroute('**/api/v1/contact-invitations/claim',lose)
                assert len(server.members_named(pending))==1 and not server.pending_named(pending) and len(claims)==3
                owner.reload(wait_until='commit');expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
                owner.get_by_role('button',name='Settings and account',exact=True).click();owner.get_by_role('dialog',name='Account').get_by_role('button',name='Contacts',exact=True).click()
                expect(owner.get_by_text(pending,exact=True)).to_be_visible()
                owner.get_by_role('button',name='Back to Chats',exact=True).click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible()
                p.reload(wait_until='commit');rejected('Open the complete invitation link you received.')
                p.goto(server.origin+i['join_path'],wait_until='commit');rejected('This invitation could not be verified.')
                assert pending not in status.inner_text() and len(claims)==3
                unknown=uuid.uuid4().hex+uuid.uuid4().hex[:16]
                p.goto(server.origin+'/join#om_join_'+unknown,wait_until='commit');rejected('This invitation could not be verified.')
                assert pending not in status.inner_text() and len(server.members_named(pending))==1
                check('uncommitted failure stays pending; lost committed response leaves exact existing contact; owner recovery, reload and used/unknown privacy',width=width)
                earlier=f'Earlier lookup {width}';latest=f'Managed receipt {width}';first=server.invite(earlier);second=server.invite(latest,'chatgpt');held=[]
                earlier_code=first['join_path'].split('#',1)[1]
                def hold_lookup(r):
                    if r.request.post_data_json.get('code')==earlier_code:
                        res=r.fetch();assert res.status==200;held.append((r,res))
                    else:r.continue_()
                p.route('**/api/v1/contact-invitations/info',hold_lookup)
                p.goto(server.origin+first['join_path'],wait_until='commit')
                expect(status).to_have_text('Checking this invitation…');p.wait_for_timeout(200);assert held
                open_inv(second,latest)
                r,res=held.pop();r.fulfill(response=res);p.wait_for_timeout(200);expect(status).to_contain_text(latest)
                assert earlier not in status.inner_text() and len(claims)==3
                p.unroute('**/api/v1/contact-invitations/info',hold_lookup)
                check('earlier authentic delayed invitation lookup cannot overwrite newer one',width=width)
                separate=f'Other contact {width}';third=server.invite(separate);held=[]
                def hold_claim(r):
                    res=r.fetch();assert res.status==200;held.append((r,res))
                p.route('**/api/v1/contact-invitations/claim',hold_claim)
                join.click();expect(status).to_have_text('Joining…');p.wait_for_timeout(200)
                assert held and len(server.members_named(latest))==1
                prior=len(reads)
                p.goto(server.origin+third['join_path'],wait_until='commit')
                expect(p.locator('#another-join-link')).to_contain_text('new tab')
                assert not urlsplit(p.url).fragment and len(reads)==prior and len(claims)==4 and len(server.pending_named(separate))==1
                r,res=held.pop();answer=res.json();key=answer['api_key'];r.fulfill(response=res)
                expect(p.get_by_role('heading',name='Bot connection')).to_be_visible()
                expect(p.get_by_text('Registered as '+latest+'. The original invitation is now used.',exact=False)).to_be_visible()
                expect(p.locator('#agent-join-key')).to_have_value('')
                assert key not in p.content() and server.exact_agent(key)==server.members_named(latest)[0]['id']
                p.unroute('**/api/v1/contact-invitations/claim',hold_claim)
                # Completed managed page remains a hidden-key public receipt.
                p.goto(server.origin+third['join_path'],wait_until='commit')
                expect(p.locator('#another-join-link')).to_be_visible()
                assert not urlsplit(p.url).fragment and len(reads)==prior and len(claims)==4 and key not in p.content()
                p.get_by_text('Native key for an authorized local host',exact=True).click();p.get_by_role('button',name='Reveal key',exact=True).click();expect(p.locator('#agent-join-key')).to_have_value(key)
                p.get_by_role('button',name='Hide key',exact=True).click();expect(p.locator('#agent-join-key')).to_have_value('');assert key not in p.content()
                other=ctx.new_page();other.goto(server.origin+third['join_path'],wait_until='commit');expect(other.locator('#invite-info')).to_contain_text(separate);expect(other.get_by_role('button',name='Join',exact=True)).to_be_enabled()
                assert not urlsplit(other.url).fragment and len(server.pending_named(separate))==1 and not server.members_named(separate);other.close()
                p.reload(wait_until='commit');rejected('Open the complete invitation link you received.')
                assert len(server.members_named(latest))==1 and len(claims)==4
                check('in-flight and completed managed receipt preserved; native key still hidden unless deliberately revealed, other link remains pending/new tab works',width=width)
                human=f'Human guest {width}';hi=server.invite(human,kind='human')
                open_inv(hi,human)
                with p.expect_response(lambda r:urlsplit(r.url).path=='/api/v1/contact-invitations/claim') as response:join.click()
                guest=response.value.json();assert response.value.status==200
                expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible()
                p.reload(wait_until='commit');expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
                assert server.exact_agent(guest['api_key'])==server.members_named(human)[0]['id'] and len(server.members_named(human))==1 and len(claims)==5
                check('ordinary human contact joins once and reloads into same identity',width=width)
                ctx.close()
            assert not errors and not off_origin
            check('no off-origin browser requests or page errors during actual standalone navigation')
            ownerctx.close();browser.close()
        finally:server.stop()
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
