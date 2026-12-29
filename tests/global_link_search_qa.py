#!/usr/bin/env python3
"""Public standalone cross-chat link browsing using ordinary authorized text projection."""
import argparse,base64,json,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit,parse_qs
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-global-links-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Shared link workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def req(who,method,path,body=None,**q):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**q}),body,who['api_key']);return st,json.loads(raw)
   reader=person('Reader');peer=person('Older peer');outsider=person('Unrelated');rid=reader['member']['id'];pid=peer['member']['id']
   group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Planning','member_ids':[rid]})['group']['id'];channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Announcements','member_ids':[rid]})['group']['id'];hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Private decoy','member_ids':[outsider['member']['id']]})['group']['id']
   def send(conv,text):return s.owner_api('POST','/messages',{'conversation':conv,'text':text})['message']['id']
   room=send('room','Tamil தமிழ் HTTP://room.invalid/Case');groupid=send(group,"https://example.invalid/O'Reilly and https://second.invalid/p.")
   dm='dm:'+'|'.join(sorted([rid,pid]));st,r=req(peer,'POST','/messages',{'conversation':dm,'text':'https://older.invalid/path'});assert st==200;dmid=r['message']['id']
   caption=s.owner_api('POST','/chat-attachments',{'conversation':channel,'name':'http source.txt','data_base64':base64.b64encode(b'Synthetic local text').decode(),'client_message_id':'link-caption','text':'Visible link https://caption.invalid/only'})['message']['id']
   generated=s.owner_api('POST','/chat-attachments',{'conversation':channel,'name':'http hidden.txt','data_base64':base64.b64encode(b'Not a link').decode(),'client_message_id':'generated-label'})['message']['id']
   for n in range(32):
    contact=person('Recent contact '+str(n));conv='dm:'+'|'.join(sorted([rid,contact['member']['id']]));assert req(contact,'POST','/messages',{'conversation':conv,'text':'Recent chat '+str(n)})[0]==200
   for i in range(55):send(group,'Later ordinary message '+str(i))
   for i in range(40):send(channel if i%2 else group,'Not clickable http example '+str(i)+' https://user@bad.invalid/token')
   decoy=send(hidden,'https://private.invalid/');st,r=req(outsider,'POST','/messages',{'to':pid,'text':'https://other-dm.invalid/'});assert st==200;hidden_dm=r['message']['id']
   deleted=send(group,'https://deleted.invalid/');s.owner_api('DELETE','/messages/'+str(deleted))
   def search(who=reader,before=None):return req(who,'GET','/search/all',q='http',limit=20,**({'before':before} if before else {}))
   st,first=search();assert st==200 and len(first['hits'])==20 and first['next_before']
   st,second=search(before=first['next_before']);assert st==200 and len(second['hits'])==20 and second['next_before']
   st,third=search(before=second['next_before']);assert st==200 and third['next_before'] is None
   ids=[m['id'] for m in third['hits']];assert set(ids)=={generated,caption,dmid,groupid,room};assert not {decoy,hidden_dm,deleted}&set(ids)
   report('existing literal HTTP superset bounded20, canonical authorized room/DM/group/channel; no hidden/deleted scope; case-insensitive candidate')
   def page(who,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();return p
   def mode(p):
    p.get_by_role('button',name='Search messages in all chats').tap();d=p.get_by_role('dialog',name='Search all chats');d.get_by_role('button',name='Links',exact=True).tap();return d
   def result(d,id):return d.locator('#moot-results button[data-id="'+str(id)+'"]')
   for w,scheme in ((320,'dark'),(390,'light')):
    p=page(reader,w,scheme);assert not p.locator('button[data-conversation="'+dm+'"]').count()
    requests=[];outside=[];payload=[];acks=[];errors=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if u.path=='/api/v1/search/all':requests.append(parse_qs(u.query))
     if u.path.endswith(('/preview','/download')):payload.append(u.path)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):acks.append(u.path)
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
    d=mode(p);status=d.locator('#moot-search-status');rows=d.locator('#moot-results button');older=d.get_by_role('button',name='Older messages');newer=d.get_by_role('button',name='Newer messages')
    expect(status).to_contain_text('No links in this batch. Older messages may contain links.');assert rows.count()==0 and len(requests)==1
    p.set_viewport_size({'width':w,'height':330});p.wait_for_timeout(100);rects=[]
    for ctr in (d.get_by_role('button',name='Close',exact=True),older,d.get_by_role('button',name='Links',exact=True)):
     r=ctr.bounding_box();assert r and r['height']>=44 and r['width']>=44 and r['y']>=0 and r['y']+r['height']<=330,r;assert ctr.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return e===h||e.contains(h)})}"),r;rects.append(r)
    p.screenshot(path=str(a.out/f'empty-short-{w}.png'));older.tap();expect(status).to_contain_text('No links in this batch. Older messages may contain links.');assert len(requests)==2
    older.tap();p.set_viewport_size({'width':w,'height':820});expect(rows).to_have_count(4);expect(status).to_contain_text('4 linked messages on this page.');assert not d.locator('#moot-results a').count();assert not result(d,generated).count()
    expect(result(d,caption)).to_contain_text('https://caption.invalid/only');expect(result(d,caption)).to_contain_text('Announcements');expect(result(d,room)).to_contain_text('HTTP://room.invalid/Case');expect(result(d,groupid)).to_contain_text("O'Reilly");expect(result(d,groupid)).to_contain_text('+1 more');expect(result(d,dmid)).to_contain_text('Older peer')
    assert len(requests)==3 and all(r['q']==['http'] and r['limit']==['20'] for r in requests)
    p.screenshot(path=str(a.out/f'links-{w}.png'));p.set_viewport_size({'width':w,'height':330});p.wait_for_timeout(100);p.screenshot(path=str(a.out/f'populated-short-{w}.png'));result(d,caption).scroll_into_view_if_needed();r=result(d,caption).bounding_box();assert r and r['height']>=44 and r['y']>=0 and r['y']+r['height']<=330,r;assert result(d,caption).evaluate("e=>{const r=e.getBoundingClientRect();return e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))}");p.screenshot(path=str(a.out/f'populated-scroll-{w}.png'));p.set_viewport_size({'width':w,'height':820});result(d,groupid).tap();expect(p.locator('[data-msg-id="'+str(groupid)+'"] .msg-text a')).to_have_count(2)
    p.set_viewport_size({'width':w,'height':330});back=p.get_by_role('button',name='Back to search results');expect(back).to_be_visible();assert back.evaluate("e=>{const r=e.getBoundingClientRect();return r.height>=44&&r.top>=0&&r.bottom<=innerHeight&&e.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))}")
    back.tap();p.set_viewport_size({'width':w,'height':820});expect(result(d,groupid)).to_be_focused();result(d,dmid).tap();expect(p.locator('[data-msg-id="'+str(dmid)+'"] .msg-text a')).to_have_text('https://older.invalid/path');back.tap();expect(result(d,dmid)).to_be_focused()
    if w==390:
     d.get_by_role('button',name='Messages',exact=True).tap();expect(d.locator('#moot-query')).to_be_visible();d.locator('#moot-query').fill('caption.invalid');d.get_by_role('button',name='Search',exact=True).tap();expect(result(d,caption)).to_be_visible();expect(result(d,caption)).to_contain_text('Visible link')
     d.get_by_role('button',name='Photos & files',exact=True).tap();expect(result(d,caption)).to_contain_text('http source.txt');assert not d.get_by_role('button',name='Refresh links').is_visible()
     d.get_by_role('button',name='Links',exact=True).tap();expect(status).to_contain_text('No links in this batch. Older messages may contain links.');expect(d.locator('#moot-query')).to_be_hidden();assert not rows.count()
     report('actual Links to Messages and Photos & files and back preserves ordinary literal search; no automatic cross-mode link loading')
    assert not outside and not payload and not acks and not errors
    report('actual two empty batches, exact valid links and current chat labels, old group and off-directory DM exact source/return, 330 controls and no external/payload/ACK',width=w,geometry=rects)
    p.close()
   # Actual source changed while mode shows old result; exact read must not open.
   p=page(reader,390,'light');d=mode(p)
   for _ in range(2):expect(d.get_by_role('button',name='Older messages')).to_be_enabled();d.get_by_role('button',name='Older messages').tap()
   expect(result(d,caption)).to_be_visible();s.owner_api('DELETE','/messages/'+str(caption));result(d,caption).tap();expect(d.locator('#moot-search-status')).to_contain_text('no longer available');assert not result(d,caption).count();p.close();report('deleted exact source from previously visible Links result is not opened')
   # Hold real old current scope before revoke; first candidate actually contains valid link.
   rev=send(group,'https://revoke.invalid/');p=page(reader,390,'light');held=[]
   def hold(route):
    if parse_qs(urlsplit(route.request.url).query).get('q')==['http']:
     real=route.fetch();assert real.status==200;held.append((route,real))
    else:route.continue_()
   p.route('**/api/v1/search/all?*',hold);d=mode(p)
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held and held[0][1].json()['hits'][0]['id']==rev;s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid);rr,rs=held[0];rr.fulfill(response=rs);expect(d.locator('#moot-search-status')).to_contain_text('Some matches are no longer available');assert not result(d,rev).count();p.close();report('held authorized native candidate then group revoked: fresh scope suppresses link body')
   # Old account held while disconnect/reconnect; scope must never paint.
   account=send(channel,'https://account-held.invalid/');p=page(reader,390,'light');held=[];p.route('**/api/v1/search/all?*',hold);d=mode(p)
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held and held[0][1].json()['hits'][0]['id']==account
   d.get_by_role('button',name='Close',exact=True).tap();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(outsider['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();rr,rs=held[0]
   try:rr.fulfill(response=rs)
   except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid')),str(e)
   p.wait_for_timeout(200);assert not d.count() and 'account-held.invalid' not in p.locator('.moot-chat-list').inner_text();p.close();report('held prior-account native candidate cannot restore results after reconnect')
   b.close()
   if a.previous:
    s.stop();s.binary=a.previous;s.start();assert search()[0]==200;report('previous exact writer reads same authorized candidate projection and database')
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
