#!/usr/bin/env python3
"""Actual authorized held-query and verification deadlines in ordinary global search."""
import argparse,base64,json,tempfile,time
from datetime import datetime,timezone
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-search-deadline-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Deadline fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name):
    inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def send(who,conv,text,file=False):
    body={'conversation':conv,'text':text}
    if file:body.update(name='deadline-file.txt',client_message_id='deadline-'+str(time.monotonic_ns()),data_base64=base64.b64encode(b'fixture only').decode())
    st,r=req(who,'POST','/chat-attachments' if file else '/messages',body);assert st==200;return r['message']['id']
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));peer=person('Peer '+str(w));other=person('Other '+str(w));rid,pid=mid(reader),mid(peer);dm='dm:'+'|'.join(sorted([rid,pid]));group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Deadline group '+str(w),'member_ids':[rid,pid]})['group']['id'];hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Hidden '+str(w),'member_ids':[pid]})['group']['id']
    marker='deadline '+str(w);msg=send(peer,dm,marker+' source https://source.invalid/'+str(w));file=send(peer,dm,marker+' attachment',True);rev=send(peer,group,marker+' revoked https://revoked.invalid/'+str(w));decoy=send(peer,hidden,marker+' revoked hidden https://hidden.invalid/'+str(w));othermsg=send(other,'room','other definite '+str(w));link_ids=[send(peer,dm,marker+' link '+str(i)+' https://example.invalid/'+str(w)+'/'+str(i)) for i in range(22)];safe_rev=send(peer,dm,marker+' revoked but retained')
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];payload=[];outside=[];errors=[];queries=[]
    # Observe the real request's original AbortSignal, not a synthetic response
    # or fake timer. No auth header, key, payload, or result body recorded here.
    p.add_init_script('''(()=>{const original=window.fetch,ids=new WeakMap();let next=1;window.__deadlineReads=[];window.fetch=function(input,opts){const u=new URL(typeof input==='string'?input:input.url,location.href);const signal=opts?.signal;if(signal&&u.pathname.startsWith('/api/v1/')){if(!ids.has(signal))ids.set(signal,next++);const r={path:u.pathname,query:u.searchParams.get('q'),signal:ids.get(signal),aborted:signal.aborted};window.__deadlineReads.push(r);signal.addEventListener('abort',()=>{r.aborted=true},{once:true});}return original.apply(this,arguments);};})()''')
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append(u.path)
     if u.path.endswith(('/preview','/download')):payload.append(u.path)
     if u.path in ('/api/v1/search/all','/api/v1/search/all-files'):queries.append((u.path,parse_qs(u.query)))
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    def open_search():
     p.get_by_role('button',name='Search messages in all chats').tap();d=p.get_by_role('dialog',name='Search all chats');expect(d).to_be_visible();return d
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def submit(d,term):d.locator('#moot-query').fill(term);d.get_by_role('button',name='Search',exact=True).tap()
    def rows(d):return d.locator('#moot-results button')
    def hit(d,id):return d.locator('#moot-results button[data-id="'+str(id)+'"]')
    def query_mode(d,mode):
     if mode!='Messages':d.get_by_role('button',name=mode,exact=True).tap()
     if mode!='Links':submit(d,marker)
    def observe_read(path,q=None):
     arr=p.evaluate('window.__deadlineReads');matches=[x for x in arr if x['path']==path and (q is None or x['query']==q)];assert matches,(path,q);return matches[-1]
    def signal_aborted(signal):return p.evaluate('(id)=>window.__deadlineReads.filter(x=>x.signal===id).every(x=>x.aborted)',signal)
    def hold_once(glob,match=lambda _:True):
     held=[]
     def handler(route):
      if not held and match(route):
       real=route.fetch();assert real.status==200;held.append((route,real))
      else:route.continue_()
     p.route(glob,handler);return held,handler
    def wait_held(held):
     for _ in range(150):
      if held:return
      p.wait_for_timeout(20)
     assert held,'real response not held'
    def release(glob,held,handler):
     route,real=held[0]
     try:route.fulfill(response=real)
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid')),str(e)
     p.unroute(glob,handler)
    def retry(d):return d.get_by_role('button',name='Retry search',exact=True)
    def timed_out(d,signal,started,text='Search took too long'):
     expect(d.locator('#moot-search-status')).to_contain_text(text,timeout=14000);elapsed=time.monotonic()-started;assert 7.5<elapsed<14,elapsed
     expect(rows(d)).to_have_count(0);expect(retry(d)).to_be_visible();expect(retry(d)).to_be_enabled();assert signal_aborted(signal),signal
     assert p.locator('.moot-chat-list').is_visible();return round(elapsed,2)
    if a.baseline:
     d=open_search();expect(d.locator('#moot-search-sender')).to_be_enabled()
     if w==320:
      glob='**/api/v1/search/all?*';held,handler=hold_once(glob);d.get_by_role('button',name='Links',exact=True).tap();wait_held(held);sig=observe_read('/api/v1/search/all','http')['signal'];p.wait_for_timeout(11500);expect(d.locator('#moot-search-status')).to_have_text('Checking messages…');assert not signal_aborted(sig) and not retry(d).count();p.screenshot(path=str(a.out/'stock-hung-links.png'));release(glob,held,handler);report('stock held authorized Links query remains indefinitely checking without retry at 11.5s',width=w)
     else:
      submit(d,marker+' source');expect(hit(d,msg)).to_be_visible();glob='**/api/v1/messages/'+str(msg)+'?*';held,handler=hold_once(glob);hit(d,msg).tap();wait_held(held);sig=observe_read('/api/v1/messages/'+str(msg))['signal'];p.wait_for_timeout(11500);expect(d.locator('#moot-search-status')).to_have_text('Checking this message…');expect(hit(d,msg)).to_be_disabled();assert not signal_aborted(sig) and not retry(d).count();p.screenshot(path=str(a.out/'stock-hung-open.png'));close(d);release(glob,held,handler);report('stock held authorized exact message verification leaves all results disabled without retry at 11.5s',width=w)
     p.close();continue
    # Independent sender-directory failure, not an empty directory or search.
    glob='**/api/v1/members?*';held,handler=hold_once(glob);d=open_search();wait_held(held);sig=observe_read('/api/v1/members')['signal'];expect(d.locator('#moot-search-contact-status')).to_contain_text('Contacts took too long',timeout=14000);expect(d.locator('#moot-search-sender')).to_be_disabled();expect(d.get_by_role('button',name='Retry contacts')).to_be_enabled();assert signal_aborted(sig) and not queries;release(glob,held,handler);expect(d.locator('#moot-search-sender')).to_be_disabled();d.get_by_role('button',name='Retry contacts').tap();expect(d.locator('#moot-search-sender')).to_be_enabled();assert any(x==pid for x in d.locator('#moot-search-sender option').evaluate_all('xs=>xs.map(x=>x.value)'));assert not queries;report('held current sender directory is failure not empty, exact signal aborted, explicit contacts retry without search',width=w)
    for mode,path in (('Messages','/api/v1/search/all'),('Photos & files','/api/v1/search/all-files'),('Links','/api/v1/search/all')):
     if mode!='Messages':
      # Empty phrase before switching so the mode's existing automatic search
      # cannot make an extra query (Links deliberately starts its own browse).
      if not d.locator('#moot-query').is_hidden():d.locator('#moot-query').fill('')
     p.set_viewport_size({'width':w,'height':330});glob='**'+path+'?*';held,handler=hold_once(glob);start=time.monotonic();prior=len(queries);query_mode(d,mode);wait_held(held);assert len(queries)==prior+1;wire=held[0][1].json();assert wire['hits'] and all(h['id']!=decoy for h in wire['hits']);sig=observe_read(path,'http' if mode=='Links' else marker)['signal'];elapsed=timed_out(d,sig,start);p.wait_for_timeout(150);assert len(queries)==prior+1
     box=retry(d).bounding_box();assert box and box['height']>=44 and box['y']>=0 and box['y']+box['height']<=330,box;assert retry(d).evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');expect(retry(d)).to_be_focused();status_box=d.locator('#moot-search-status').bounding_box();assert status_box and status_box['y']>=0 and status_box['y']+status_box['height']<=330,status_box;p.screenshot(path=str(a.out/f'timeout-{w}-{mode.split()[0]}.png'));p.set_viewport_size({'width':w,'height':820});release(glob,held,handler);expect(rows(d)).to_have_count(0);expect(retry(d)).to_be_visible();retry(d).tap();expect(retry(d)).to_be_hidden();expect(rows(d).first).to_be_visible();assert len(queries)==prior+2 and queries[-1]==queries[-2];assert not hit(d,decoy).count();report('real held query times out, signal aborted, late response ignored, explicit same-query retry only',width=w,mode=mode,elapsed=elapsed)
    # Links pagination uses the exact prior cursor on deliberate retry.
    older=d.get_by_role('button',name='Older messages');expect(older).to_be_enabled();glob='**/api/v1/search/all?*';held,handler=hold_once(glob,lambda r:'before' in parse_qs(urlsplit(r.request.url).query));start=time.monotonic();prior=len(queries);older.tap();wait_held(held);sig=observe_read('/api/v1/search/all','http')['signal'];expected_before=queries[-1][1]['before'];timed_out(d,sig,start);release(glob,held,handler);retry(d).tap();expect(retry(d)).to_be_hidden();expect(d.locator('#moot-search-status')).to_contain_text('linked');assert len(queries)==prior+2 and queries[-1][1]['before']==expected_before;report('held Links next page clears older rendered rows and retries same exact page cursor only by user',width=w)
    # Strict sender/date query succeeds but its fresh room verification stalls.
    d.get_by_role('button',name='Messages',exact=True).tap();rev_term=marker+' revoked';d.locator('#moot-query').fill(rev_term);d.get_by_label('From').select_option(pid);today=datetime.now(timezone.utc).date().isoformat();d.locator('#moot-search-day').fill(today);st,pre=req(reader,'GET','/search/all',q=rev_term,limit=20,sender=pid,day=today,zone='UTC');assert st==200 and {h['id'] for h in pre['hits']}=={rev,safe_rev};glob='**/api/v1/room?*';held,handler=hold_once(glob);start=time.monotonic()
    with p.expect_response(lambda r:urlsplit(r.url).path=='/api/v1/search/all' and parse_qs(urlsplit(r.url).query).get('q')==[rev_term]) as actual:d.get_by_role('button',name='Search',exact=True).tap()
    assert actual.value.status==200 and {h['id'] for h in actual.value.json()['hits']}=={rev,safe_rev};wait_held(held);sig=observe_read('/api/v1/search/all',rev_term)['signal'];assert observe_read('/api/v1/room')['signal']==sig;assert queries[-1][1]['sender']==[pid] and queries[-1][1]['day']==[today] and queries[-1][1]['zone']==['UTC'];s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid);timed_out(d,sig,start);release(glob,held,handler);expect(rows(d)).to_have_count(0);retry(d).tap();expect(retry(d)).to_be_hidden();expect(hit(d,safe_rev)).to_be_visible();expect(rows(d)).to_have_count(1);assert not hit(d,rev).count() and not hit(d,decoy).count();assert d.get_by_label('From').input_value()==pid and d.locator('#moot-search-day').input_value()==today;report('held fresh room verification shares query signal, actual pre-revoke native result held group+retained row, explicit retry only retained row with strict filters',width=w)
    # Held exact message opening; Retry search never opens by itself.
    if w==320:d.get_by_label('From').select_option('');d.locator('#moot-search-day').fill('')
    submit(d,marker+' source');expect(hit(d,msg)).to_be_visible();glob='**/api/v1/messages/'+str(msg)+'?*' if w==320 else '**/api/v1/room?*';held,handler=hold_once(glob);start=time.monotonic();prior=len(queries);hit(d,msg).tap();wait_held(held);sig=observe_read('/api/v1/messages/'+str(msg))['signal'];
    if w==390:assert observe_read('/api/v1/room')['signal']==sig
    expect(hit(d,msg)).to_be_disabled();timed_out(d,sig,start,'Checking this message took too long');release(glob,held,handler);retry(d).tap();expect(hit(d,msg)).to_be_visible();assert len(queries)==prior+1 and d.is_visible() and p.locator('.moot-chat-list').is_visible();hit(d,msg).tap();expect(p.locator(f'[data-msg-id="{msg}"]')).to_be_visible();report('held exact message opening releases disabled state; explicit search retry not automatic navigation, next deliberate choice exact source',width=w,held='message' if w==320 else 'fresh room verification after exact message read')
    # Restoring a search can itself need the current sender directory. Links
    # hides optional filters; recovery must be visible outside that disclosure.
    source=msg
    if w==320:
     p.get_by_role('button',name='Back to search results').tap();expect(hit(d,msg)).to_be_focused();d.get_by_role('button',name='Links',exact=True).tap();source=link_ids[-1];expect(hit(d,source)).to_be_visible();hit(d,source).tap();expect(p.locator(f'[data-msg-id="{source}"]')).to_be_visible()
    p.set_viewport_size({'width':w,'height':330});glob='**/api/v1/members?*';held,handler=hold_once(glob);prior=len(queries);p.get_by_role('button',name='Back to search results').tap();wait_held(held);sig=observe_read('/api/v1/members')['signal'];expect(d.locator('#moot-search-contact-status')).to_contain_text('Contacts took too long',timeout=14000);expect(rows(d)).to_have_count(0);assert signal_aborted(sig) and len(queries)==prior
    rcontact=d.get_by_role('button',name='Retry contacts');expect(rcontact).to_be_focused();box=rcontact.bounding_box();assert box and box['height']>=44 and box['y']>=0 and box['y']+box['height']<=330,box
    if w==320:expect(d.locator('#moot-search-filter-fields')).to_be_hidden()
    else:expect(d.get_by_label('From')).to_have_value(pid);expect(d.get_by_label('From')).to_be_disabled();expect(d.get_by_label('From').locator('option:checked')).to_have_text('Previous sender (checking…)')
    p.screenshot(path=str(a.out/f'restored-contact-timeout-{w}.png'));release(glob,held,handler);rcontact.tap();expect(retry(d)).to_be_focused();assert len(queries)==prior and not rows(d).count();retry(d).tap();expect(hit(d,source)).to_be_focused();assert len(queries)==prior+1
    if w==390:expect(d.get_by_label('From')).to_have_value(pid);expect(d.locator('#moot-search-day')).to_have_value(today)
    p.set_viewport_size({'width':w,'height':820});report('restored search contact timeout visible at 330 even collapsed; exact prior sender retained, deliberate contacts then search retry, no automatic replay and original source focus',width=w)
    if w==390:d.get_by_label('From').select_option('');d.locator('#moot-search-day').fill('')
    else:d.get_by_role('button',name='Messages',exact=True).tap();d.locator('#moot-query').fill('')
    # New query cancels old deadline, cannot paint or surface old timeout later.
    glob='**/api/v1/search/all?*';held,handler=hold_once(glob,lambda r:parse_qs(urlsplit(r.request.url).query).get('q')==[marker+' source']);submit(d,marker+' source');wait_held(held);sig=observe_read('/api/v1/search/all',marker+' source')['signal'];submit(d,'other definite '+str(w));expect(hit(d,othermsg)).to_be_visible();assert signal_aborted(sig);release(glob,held,handler);p.wait_for_timeout(10500);expect(hit(d,othermsg)).to_be_visible();expect(retry(d)).to_be_hidden();assert not hit(d,msg).count();report('new query cancels exact old deadline and response, no late retry/status takeover',width=w)
    close(d);assert not writes and not payload and not outside and not errors,(writes,payload,outside,errors);p.close()
    if a.previous:
     before=req(reader,'GET','/search/all',q=marker,limit=20);s.stop();s.binary=a.previous;s.start();assert req(reader,'GET','/search/all',q=marker,limit=20)==before;s.stop();s.binary=a.binary;s.start();report('previous exact writer same native authorized response and unchanged DB',width=w)
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);p.add_argument('--baseline',action='store_true');main(p.parse_args())
