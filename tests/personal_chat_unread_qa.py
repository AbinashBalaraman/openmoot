#!/usr/bin/env python3
"""Actual ordinary private unread reminders and native Unread pagination."""
import argparse,json,sqlite3,subprocess,tempfile
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-personal-unread-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Personal unread fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def send(who,conv,text):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text});assert st==200;return r['message']['id']
   def marked(who,conv):
    st,r=req(who,'GET','/conversations/unread',conversation=conv);assert st==200 and r['viewer_id']==mid(who) and r['conversation']==conv;return r['marked_unread']
   def mark(who,conv,value=True):return req(who,'PATCH','/conversations/unread',{'conversation':conv,'marked_unread':value})
   def archive(who,conv,value=True):return req(who,'PATCH','/conversations/archive',{'conversation':conv,'archived':value})
   def pin(who,conv,value=True):return req(who,'PATCH','/conversations/pins',{'conversation':conv,'active':value})
   def native(who,view=None,mode=None,limit=100,cursor=None):
    q={'limit':limit,'personal_pins':1}
    if mode:q['archive']=mode
    if view:q['unread_view']=view
    if cursor:q['cursor']=cursor
    st,r=req(who,'GET','/conversations',**q);assert st==200;return r
   def direct(who,conv,view='all',mode='active'):
    return next(x for x in native(who,view,mode)['items'] if x['id']==conv)
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));old=person('Old real unread '+str(w));empty=person('Empty reminder '+str(w));empty2=person('Empty second '+str(w));empty3=person('Empty third '+str(w));longpeer=person('Long unread '+str(w));revpeer=person('Remove peer '+str(w));other=person('Other '+str(w));agent=person('Agent '+str(w),'agent');rid=mid(reader);oldconv=dm(reader,old);emptyconv=dm(reader,empty);empty2conv=dm(reader,empty2);empty3conv=dm(reader,empty3);longconv=dm(reader,longpeer);revconv=dm(reader,revpeer);msg=send(old,oldconv,'Older actual unread '+str(w));revmsg=send(reader,revconv,'Revocable peer');longids=[send(longpeer,longconv,'Older unread '+str(n)) for n in range(55)];busy=[]
    for n in range(35):
     peer=person('Busy '+str(w)+' '+str(n));conv=dm(reader,peer);last=send(reader,conv,'My recent message '+str(n));busy.append((peer,conv,last))
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Personal group '+str(w),'member_ids':[rid,mid(other)]})['group']['id'];channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Personal channel '+str(w),'member_ids':[rid]})['group']['id'];hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Hidden '+str(w),'member_ids':[mid(other)]})['group']['id']
    newest=busy[-1];target=newest[1];assert pin(reader,target)[0]==200;legacy=native(reader);assert 'personal_unread' not in legacy and all('marked_unread' not in x for x in legacy['items']);assert all(x['unread']==0 for x in native(reader,None,'active',30)['items']);assert set(x['id'] for x in native(reader,'unread','active')['items'])=={oldconv,longconv}
    def page(who):
     p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();return p
    p=page(reader);writes=[];outside=[];errors=[];reads=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
     if r.method=='GET' and u.path=='/api/v1/conversations/unread':reads.append(parse_qs(u.query).get('conversation'))
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));directory=p.locator('.moot-chat-list .moot-rows')
    def row(conv):return directory.locator('button[data-conversation="'+conv+'"]')
    def filter(mode):p.locator('[data-filter='+mode+']').tap();expect(p.locator('[data-filter='+mode+']')).to_have_attribute('aria-pressed','true')
    def details():
     p.get_by_role('button',name='Open conversation details').tap();d=p.get_by_role('dialog');expect(d).to_be_visible();return d
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def back():p.get_by_role('button',name='Back to Chats').tap();expect(directory).to_be_visible()
    def button(d,wanted=True):return d.get_by_role('button',name='Mark unread' if wanted else 'Clear unread reminder',exact=True)
    def toggle(d,wanted=True):
     btn=button(d,wanted);expect(btn).to_be_enabled();btn.tap();expect(button(d,not wanted)).to_be_enabled()
    def marker_writes():return sum(x[0]=='/api/v1/conversations/unread' for x in writes)
    def open_peer(who):
     p.get_by_role('button',name='New chat',exact=True).tap();p.get_by_role('button',name='Message a contact').tap();d=p.get_by_role('dialog',name='New chat');d.locator('#moot-picker-query').fill(who['member']['name']);d.locator('button[data-peer="'+mid(who)+'"]').tap();expect(p.locator('#moot-thread-title')).to_have_text(who['member']['name'])
    expect(row(target)).to_be_visible();filter('unread');expect(row(oldconv).locator('.moot-unread')).to_contain_text('1');expect(row(longconv).locator('.moot-unread')).to_contain_text('55');expect(row(target)).to_have_count(0);assert not writes;p.screenshot(path=str(a.out/f'actual-unread-filter-{w}.png'));report('native real unread before pagination, ordinary oldest visible without More or ACK, exact separate counts',width=w)
    filter('all');expect(row(target).locator('.moot-personal-pin-indicator')).to_be_visible();row(target).tap();expect(p.locator(f'[data-msg-id="{newest[2]}"]')).to_be_visible();draft='Keep private draft '+str(w);p.locator('#moot-compose-text').fill(draft);d=details();p.wait_for_timeout(600);before=list(writes);state=native(reader);p.set_viewport_size({'width':w,'height':330});btn=button(d);r=btn.bounding_box();assert r and r['height']>=44 and r['y']>=0 and r['y']+r['height']<=330,r;assert btn.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');pin_box=d.get_by_role('button',name='Unpin chat for me').bounding_box();archive_box=d.get_by_role('button',name='Archive chat').bounding_box();assert pin_box and archive_box and abs(pin_box['width']-archive_box['width'])<1 and abs(pin_box['y']-archive_box['y'])<1 and abs(pin_box['x']-r['x'])<1 and abs(archive_box['x']+archive_box['width']-r['x']-r['width'])<1,(pin_box,archive_box,r);p.screenshot(path=str(a.out/f'mark-short-{w}.png'));toggle(d);assert writes[len(before):]==[('/api/v1/conversations/unread',{'conversation':target,'marked_unread':True})],writes[len(before):];assert marked(reader,target) and native(reader)==state;close(d);p.set_viewport_size({'width':w,'height':820});expect(p.locator('#moot-compose-text')).to_have_value(draft);back();filter('unread');expect(row(target).locator('.moot-unread-reminder')).to_be_visible();expect(row(target).locator('.moot-unread')).to_have_count(0);expect(row(target)).to_contain_text('Draft');expect(row(target).locator('.moot-personal-pin-indicator')).to_be_visible();p.screenshot(path=str(a.out/f'manual-unread-{w}.png'));report('330 actual Mark unread; marker only, native legacy and read counts unchanged, pinned draft remains, visible distinct dot and zero fake badge',width=w)
    # Opening once never silently clears marker; lost clear only checks current.
    row(target).tap();d=details();expect(button(d,False)).to_be_visible();prior=marker_writes();reads_before=len(reads);lost=[]
    held=[]
    if w==320:
     def hold(route):
      q=parse_qs(urlsplit(route.request.url).query)
      if not held and q.get('unread_view')==['unread'] and 'cursor' not in q:
       actual=route.fetch();assert actual.status==200;held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/conversations?*',hold)
     for _ in range(110):
      if held:break
      p.wait_for_timeout(150)
     assert held and any(x['id']==target and x['marked_unread'] for x in held[0][1].json()['items'])

    def lose(route):
     if route.request.method=='PATCH' and not lost:
      actual=route.fetch();assert actual.status==200;lost.append(1);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/conversations/unread?*',lose);toggle(d,False);assert len(lost)==1 and marker_writes()==prior+1 and len(reads)>reads_before and not marked(reader,target);p.unroute('**/api/v1/conversations/unread?*',lose);close(d);expect(p.locator('#moot-compose-text')).to_have_value(draft);back();expect(row(target)).to_have_count(0)
    if held:
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid')),str(e)
     p.unroute('**/api/v1/conversations?*',hold);expect(row(target)).to_have_count(0)
    filter('all');expect(row(target).locator('.moot-personal-pin-indicator')).to_be_visible();report('open retains marker; lost clear receipt GET-only; stale pre-clear real directory cannot restore; explicit clear keeps draft/pin',width=w)
    # Older 55 real messages: visible partial ACK only, Clear reminder changes
    # neither remaining unread nor through boundary, and still matches Unread.
    assert mark(reader,longconv)[0]==200;filter('unread');expect(row(longconv).locator('.moot-unread-reminder')).to_be_visible();expect(row(longconv).locator('.moot-unread')).to_contain_text('55')
    with p.expect_request(lambda r:urlsplit(r.url).path=='/api/v1/messages' and parse_qs(urlsplit(r.url).query).get('conversation')==[longconv]) as got:
     with p.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/conversations/read' and r.request.post_data_json.get('conversation')==longconv) as ack:row(longconv).tap()
    assert parse_qs(urlsplit(got.value.url).query).get('around')==[str(longids[0])];expect(p.locator(f'[data-msg-id="{longids[0]}"]')).to_be_visible();receipt=ack.value.json();assert 0<receipt['unread']<55 and receipt['through_id']<longids[-1] and marked(reader,longconv);d=details();p.wait_for_timeout(500);before=list(writes);state=native(reader);toggle(d,False);assert native(reader)==state and writes[len(before):]==[('/api/v1/conversations/unread',{'conversation':longconv,'marked_unread':False})];close(d);back();expect(row(longconv).locator('.moot-unread')).to_be_visible();expect(row(longconv).locator('.moot-unread-reminder')).to_have_count(0);assert direct(reader,longconv)['unread']>0;report('actual first unread55 opens exact anchor and only visible partial read; clear reminder does not acknowledge hidden backlog',width=w)
    # Empty DM and room/group/channel, archive is independent and unread
    # filters match either retained marker or native unread.
    filter('all');open_peer(empty);d=details();expect(button(d)).to_be_enabled();toggle(d);close(d);back();assert marked(reader,emptyconv) and direct(reader,emptyconv)['last_message'] is None;filter('unread');expect(row(emptyconv).locator('.moot-unread-reminder')).to_be_visible();filter('all')
    for conv in (group,channel,'room'):
     row(conv).tap();d=details()
     if conv==group:
      p.set_viewport_size({'width':w,'height':330});btn=button(d);btn.scroll_into_view_if_needed();box=btn.bounding_box();assert box and box['height']>=44 and box['y']>=0 and box['y']+box['height']<=330,box;assert btn.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');p.screenshot(path=str(a.out/f'group-unread-short-scroll-{w}.png'))
     toggle(d);close(d);p.set_viewport_size({'width':w,'height':820});back()
    assert archive(reader,emptyconv)[0]==200;assert archive(reader,group)[0]==200;assert pin(reader,group)[0]==200;filter('unread');expect(row(emptyconv)).to_have_count(0);expect(row(group)).to_have_count(0)
    p.get_by_role('button',name='Archived chats',exact=True).tap();filter('unread');expect(row(emptyconv).locator('.moot-unread-reminder')).to_be_visible();expect(row(group).locator('.moot-personal-pin-indicator')).to_be_visible();expect(row(group).locator('.moot-unread-reminder')).to_be_visible();expect(row('room')).to_have_count(0);assert marked(reader,group) and req(reader,'GET','/chat-groups/'+group)[1]['group']['archived'] is False
    report('empty direct and room/group/channel markers; archived unread matching and private pin state independent; no shared group lifecycle change',width=w)
    p.get_by_role('button',name='Back to active Chats',exact=True).tap()
    # Many manual unread rows and zero cursor; genuine native pre-filter plus
    # actual UI more. Current direct real data may remain unread, not fake count.
    assert mark(reader,empty2conv)[0]==200;assert mark(reader,empty3conv)[0]==200;assert mark(reader,revconv)[0]==200
    for _,conv,_ in busy[:31]:assert mark(reader,conv)[0]==200
    allrows=native(reader,'unread','active')['items'];ids=[x['id'] for x in allrows];assert len(ids)>30 and set(ids[-2:])=={empty2conv,empty3conv} and all(x['marked_unread'] or x['unread']>0 for x in allrows)
    first=native(reader,'unread','active',1);assert first['next_cursor'].startswith('vmu:');assert req(reader,'GET','/conversations',archive='active',unread_view='all',cursor=first['next_cursor'])[0]==400;last_real=allrows[-3];last_cursor='vmu:'+str(last_real['last_message']['id'])+':'+last_real['id'];zero=native(reader,'unread','active',1,last_cursor);assert zero['items'][0]['last_message'] is None and zero['next_cursor'].startswith('vmu:0:');second_zero=native(reader,'unread','active',1,zero['next_cursor']);assert {zero['items'][0]['id'],second_zero['items'][0]['id']}=={empty2conv,empty3conv} and second_zero['next_cursor'] is None
    filter('unread');expect(p.get_by_role('button',name='More conversations')).to_be_visible();p.get_by_role('button',name='More conversations').tap();expect(row(empty2conv)).to_be_visible();expect(row(empty3conv)).to_be_visible();actual=[x.get_attribute('data-conversation') for x in directory.locator('button[data-kind=direct]').all()];assert set(actual)==set(ids) and len(actual)==len(set(actual));report('more than30 marked or truly unread exact native pagination and zero latest empty direct, ordinary More no duplicates',width=w)
    assert mark(reader,hidden)[0]==404 and mark(reader,dm(old,other))[0]==403 and mark(agent,'room')[0]==403 and req(reader,'PATCH','/conversations/unread',{'conversation':'room','marked_unread':True,'viewer_id':mid(other)})[0]==400
    o=page(other);expect(o.locator('.moot-chat-list button[data-conversation="room"]')).to_be_visible();assert not marked(other,'room') and not marked(other,group);assert mark(other,'room')[0]==200;assert marked(reader,'room') and marked(other,'room');o.close();assert not outside and not errors,(outside,errors);p.close();report('actual per-account marker isolation and hidden/foreign/agent/spoofed viewer refused; no off-origin',width=w)
    if a.previous:
     s.stop();s.binary=a.previous;s.start();assert req(reader,'GET','/conversations',limit=30)[0]==200 and req(reader,'GET','/conversations/unread',conversation=revconv)[0]==404;assert req(reader,'GET','/messages/'+str(msg))[0]==200
     s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid);s.owner_api('POST','/chat-groups/'+group+'/members',{'member_ids':[rid]});s.owner_api('DELETE','/members/'+mid(revpeer));s.owner_api('DELETE','/members/'+mid(other));new_reader=s.owner_api('POST','/members/'+rid+'/replace-guest-key',{});assert new_reader['member']['id']==rid and req(reader,'GET','/state')[0]==401;s.stop()
     with sqlite3.connect(s.data/'openmoot.db') as db:
      assert db.execute('SELECT count(*) FROM personal_group_unread WHERE viewer_id=? AND conversation=?',(rid,group)).fetchone()[0]==0
      assert db.execute('SELECT count(*) FROM personal_chat_unread WHERE viewer_id=? OR peer_id=?',(mid(other),mid(revpeer))).fetchone()[0]==0
      assert not db.execute('PRAGMA foreign_key_check').fetchall()
     s.binary=a.binary;s.start();assert req(reader,'GET','/conversations/unread',conversation=emptyconv)[0]==401;assert not marked(new_reader,group) and marked(new_reader,emptyconv) and marked(new_reader,'room');assert req(new_reader,'GET','/messages/'+str(msg))[0]==200
     report('exact previous archive writer same DB deletes revoked group and peers/viewer markers, key rotation retains only legitimate reminders',width=w)
   b.close();s.stop()
   malformed=Path(tmp)/'malformed-unread.db'
   with sqlite3.connect(s.data/'openmoot.db') as src,sqlite3.connect(malformed) as dst:src.backup(dst)
   with sqlite3.connect(malformed) as db:db.execute('DROP TABLE personal_chat_unread');db.execute('CREATE TABLE personal_chat_unread (room_id TEXT)');db.commit()
   process=subprocess.run([str(a.binary.resolve()),'--private','--db',str(malformed),'--expect-room',s.owner['room_code'],'--host','127.0.0.1','--port',str(s.port),'--no-open'],env=s.env,cwd=tmp,capture_output=True,timeout=10);assert process.returncode!=0
   with sqlite3.connect(malformed) as db:assert db.execute("SELECT sql FROM sqlite_schema WHERE name='personal_chat_unread'").fetchone()[0]=='CREATE TABLE personal_chat_unread (room_id TEXT)'
   report('actual malformed optional unread schema startup refused, no automatic repair')
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
