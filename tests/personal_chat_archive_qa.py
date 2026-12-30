#!/usr/bin/env python3
"""Actual ordinary personal Archive, filtered pagination, private history and prior writer."""
import argparse,json,sqlite3,subprocess,tempfile
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-personal-archive-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Personal archive fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def send(who,conv,text):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text});assert st==200;return r['message']['id']
   def archived(who,conv):
    st,r=req(who,'GET','/conversations/archive',conversation=conv);assert st==200 and r['viewer_id']==mid(who) and r['conversation']==conv;return r['archived']
   def set_archive(who,conv,active):return req(who,'PATCH','/conversations/archive',{'conversation':conv,'archived':active})
   def pins(who):
    st,r=req(who,'GET','/conversations/pins');assert st==200;return [x['id'] for x in r['items']]
   def pin(who,conv,active=True):return req(who,'PATCH','/conversations/pins',{'conversation':conv,'active':active})
   def native_page(who,mode=None,limit=30,cursor=None):
    q={'limit':limit,'personal_pins':1};
    if mode:q['archive']=mode
    if cursor:q['cursor']=cursor
    st,r=req(who,'GET','/conversations',**q);assert st==200;return r
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));old=person('Essential old '+str(w));empty=person('Empty archive '+str(w));empty2=person('Empty second '+str(w));longpeer=person('Long archive '+str(w));revpeer=person('Remove peer '+str(w));other=person('Other '+str(w));agent=person('Agent '+str(w),'agent');rid=mid(reader);oldconv=dm(reader,old);emptyconv=dm(reader,empty);empty2conv=dm(reader,empty2);longconv=dm(reader,longpeer);revconv=dm(reader,revpeer);msg=send(old,oldconv,'Essential older chat '+str(w));revmsg=send(revpeer,revconv,'Revocable peer '+str(w));longids=[send(longpeer,longconv,'Older archived unread '+str(n)) for n in range(55)];busy=[]
    for n in range(35):
     peer=person('Busy '+str(w)+' '+str(n));conv=dm(reader,peer);last=send(peer,conv,'Recent message '+str(n));busy.append((peer,conv,last))
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Personal group '+str(w),'member_ids':[rid,mid(other)]})['group']['id'];channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Personal channel '+str(w),'member_ids':[rid]})['group']['id'];hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Hidden '+str(w),'member_ids':[mid(other)]})['group']['id'];groupmsg=s.owner_api('POST','/messages',{'conversation':group,'text':'Visible group'})['message']['id'];s.owner_api('POST','/messages',{'conversation':channel,'text':'Visible channel'});s.owner_api('POST','/messages',{'conversation':hidden,'text':'Hidden group'})
    newest=busy[-1];assert pin(reader,oldconv)[0]==200;assert pin(reader,group)[0]==200
    legacy=native_page(reader,None,100);legacy_ids=[x['id'] for x in legacy['items']];assert len(legacy_ids)>=38 and 'personal_archive' not in legacy and 'archive_mode' not in legacy
    active=native_page(reader,'active');assert [x['id'] for x in active['items']]==legacy_ids[:30] and active['personal_archive']['available'] and not active['personal_archive']['room_archived'];assert native_page(reader,'archived')['items']==[]
    def page(who):
     p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();return p
    p=page(reader);writes=[];outside=[];errors=[];reads=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
     if r.method=='GET' and u.path=='/api/v1/conversations/archive':reads.append(parse_qs(u.query).get('conversation'))
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));directory=p.locator('.moot-chat-list .moot-rows')
    def row(conv):return directory.locator('button[data-conversation="'+conv+'"]')
    def nav(arch=True):return p.get_by_role('button',name='Archived chats' if arch else 'Back to active Chats',exact=True)
    def view(arch=True):
     nav(arch).tap();expect(p.get_by_role('heading',name='Archived' if arch else 'Chats',exact=True)).to_be_visible();expect(directory).to_have_attribute('aria-label','Archived chats' if arch else 'Chats')
     heading=p.get_by_role('heading',name='Archived' if arch else 'Chats',exact=True);assert heading.evaluate('e=>{const r=document.createRange();r.selectNodeContents(e);return r.getClientRects().length===1}');expect(p.get_by_role('button',name='New chat',exact=True)).to_be_hidden() if arch else expect(p.get_by_role('button',name='New chat',exact=True)).to_be_visible()
    def details():
     p.get_by_role('button',name='Open conversation details').tap();d=p.get_by_role('dialog');expect(d).to_be_visible();return d
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def back():p.get_by_role('button',name='Back to Chats').tap();expect(directory).to_be_visible()
    def button(d,wanted=True):return d.get_by_role('button',name='Archive chat' if wanted else 'Unarchive chat',exact=True)
    def toggle(d,wanted=True):
     btn=button(d,wanted);expect(btn).to_be_enabled();btn.tap();expect(button(d,not wanted)).to_be_enabled()
    def open_peer(who):
     p.get_by_role('button',name='New chat',exact=True).tap();p.get_by_role('button',name='Message a contact').tap();d=p.get_by_role('dialog',name='New chat');d.locator('#moot-picker-query').fill(who['member']['name']);d.locator('button[data-peer="'+mid(who)+'"]').tap();expect(p.locator('#moot-thread-title')).to_have_text(who['member']['name'])
    def archive_writes():return sum(x[0]=='/api/v1/conversations/archive' for x in writes)
    if a.baseline:raise AssertionError('Use the separate exact stock baseline observation.')
    # Compact visible Archived navigation and current-chat personal archive.
    expect(nav()).to_be_visible();p.set_viewport_size({'width':w,'height':330});r=nav().bounding_box();assert r and r['height']>=44 and r['x']>=0 and r['x']+r['width']<=w+1,r;assert nav().evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');p.screenshot(path=str(a.out/f'active-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});expect(row(oldconv).locator('.moot-personal-pin-indicator')).to_be_visible();row(oldconv).tap();expect(p.locator(f'[data-msg-id="{msg}"]')).to_be_visible();draft='Keep private draft '+str(w);p.locator('#moot-compose-text').fill(draft);d=details();expect(d.get_by_role('button',name='Unpin chat for me')).to_be_visible();p.wait_for_timeout(600);before=list(writes);before_state=native_page(reader,None,100);p.set_viewport_size({'width':w,'height':330});btn=button(d);r=btn.bounding_box();assert r and r['height']>=44 and r['y']>=0 and r['y']+r['height']<=330,r;assert btn.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');p.screenshot(path=str(a.out/f'archive-detail-short-{w}.png'));toggle(d);assert writes[len(before):]==[('/api/v1/conversations/archive',{'conversation':oldconv,'archived':True})],writes[len(before):];assert archived(reader,oldconv) and oldconv in pins(reader);assert native_page(reader,None,100)==before_state;close(d);p.set_viewport_size({'width':w,'height':820});expect(p.locator('#moot-compose-text')).to_have_value(draft);back();expect(row(oldconv)).to_have_count(0);report('ordinary 330 header and detail archive controls, pinned old chat hidden from active, private pin/history/unread/draft unchanged, no archive ACK',width=w)
    # Archiving a normal first-page DM must refill the ordinary page, not
    # filter the already-selected 30. A held pre-change page cannot restore it.
    target=newest[1];row(target).tap();d=details();held=[]
    if w==320:
     def hold(route):
      q=parse_qs(urlsplit(route.request.url).query)
      if not held and q.get('archive')==['active'] and 'cursor' not in q:
       actual=route.fetch();assert actual.status==200;held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/conversations?*',hold)
     for _ in range(110):
      if held:break
      p.wait_for_timeout(150)
     assert held and target in [x['id'] for x in held[0][1].json()['items']]
    toggle(d);assert archived(reader,target);close(d);back();expect(row(target)).to_have_count(0);expected=[x for x in legacy_ids if x not in (oldconv,target)][:30];fresh=native_page(reader,'active');assert [x['id'] for x in fresh['items']]==expected and len(fresh['items'])==30;expect(row(expected[-1])).to_be_visible()
    if held:
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid')),str(e)
     p.unroute('**/api/v1/conversations?*',hold);expect(row(target)).to_have_count(0)
    assert [x['id'] for x in native_page(reader,None,100)['items']]==legacy_ids;report('active native archive predicate before keyset fills exact 30 from past prior cursor; held old active page cannot restore row; default legacy page unchanged',width=w)
    # New incoming message remains archived, unread retained; no implicit read.
    old_before=next(x for x in native_page(reader,'archived',100)['items'] if x['id']==oldconv)['unread'];ack_before=sum(x[0]=='/api/v1/conversations/read' for x in writes);incoming=send(old,oldconv,'New archived message '+str(w));p.wait_for_timeout(500);expect(row(oldconv)).to_have_count(0);view();expect(row(oldconv)).to_be_visible();expect(row(oldconv).locator('.moot-personal-pin-indicator')).to_be_visible();assert directory.locator('button[data-conversation]').first.get_attribute('data-conversation')==oldconv;expect(row(oldconv)).to_contain_text('Draft');newstate=next(x for x in native_page(reader,'archived',100)['items'] if x['id']==oldconv);assert newstate['unread']==old_before+1 and newstate['last_message']['id']==incoming and sum(x[0]=='/api/v1/conversations/read' for x in writes)==ack_before;expect(p.locator('#moot-archive-note')).to_contain_text('even when messages arrive');p.screenshot(path=str(a.out/f'archived-list-{w}.png'));report('real incoming archived message remains hidden active, appears archived with incremented unread and retained pin/draft; no automatic ACK/unarchive',width=w)
    # Unarchive ordinary pinned row with a lost committed response (GET only).
    row(oldconv).tap();d=details();expect(button(d,False)).to_be_visible();prior=archive_writes();reads_before=len(reads);lost=[]
    def lose(route):
     if route.request.method=='PATCH' and not lost:
      result=route.fetch();assert result.status==200;lost.append(1);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/conversations/archive?*',lose);toggle(d,False);assert len(lost)==1 and archive_writes()==prior+1 and len(reads)>reads_before and not archived(reader,oldconv);p.unroute('**/api/v1/conversations/archive?*',lose);close(d);expect(p.locator('#moot-compose-text')).to_have_value(draft);back();expect(row(oldconv)).to_have_count(0);view(False);expect(row(oldconv).locator('.moot-personal-pin-indicator')).to_be_visible();assert oldconv in pins(reader);row(oldconv).tap();d=details();toggle(d);close(d);back();expect(row(oldconv)).to_have_count(0);report('lost committed desired unarchive recovered by GET only, returns saved pin to active, explicit rearchive and original draft retained',width=w)
    # Empty DM off-directory, group, channel, room personal archive. Existing
    # shared group owner-gone flag/permissions are untouched.
    open_peer(empty);d=details();expect(button(d)).to_be_enabled();toggle(d);close(d);back();expect(row(emptyconv)).to_have_count(0)
    for conv in (group,channel,'room'):
     row(conv).tap();d=details();toggle(d);close(d);back();expect(row(conv)).to_have_count(0)
    assert req(reader,'GET','/chat-groups/'+group)[1]['group']['archived'] is False;assert group in pins(reader);view();expect(row(emptyconv)).to_be_visible();expect(row(emptyconv)).to_contain_text('No messages yet');expect(row(group).locator('.moot-personal-pin-indicator')).to_be_visible();expect(row(channel)).to_be_visible();expect(row('room')).to_be_visible();report('off-page empty DM exact archive status and archived entry, room/group/channel personal only, shared group lifecycle and pin independent',width=w)
    # Fresh archived list opens first unread proper, no hidden/skipped read.
    assert set_archive(reader,longconv,True)[0]==200;q=page(reader);q.bring_to_front();q.get_by_role('button',name='Archived chats',exact=True).tap();qd=q.locator('.moot-chat-list .moot-rows');qr=qd.locator('button[data-conversation="'+longconv+'"]');expect(qr.locator('.moot-unread')).to_contain_text('55')
    with q.expect_request(lambda r:urlsplit(r.url).path=='/api/v1/messages' and parse_qs(urlsplit(r.url).query).get('conversation')==[longconv]) as got:
     with q.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/conversations/read' and r.request.post_data_json.get('conversation')==longconv) as ack:qr.tap()
    assert parse_qs(urlsplit(got.value.url).query).get('around')==[str(longids[0])];expect(q.locator(f'[data-msg-id="{longids[0]}"]')).to_be_visible();receipt=ack.value.json();assert ack.value.status==200 and 0<receipt['unread']<55 and receipt['through_id']<longids[-1];q.close();p.bring_to_front();assert archived(reader,longconv);report('actual archived 55-unread older DM opens exact first-unread anchor, ordinary visible partial read only, remains archived',width=w)
    # Archive more than one page: native cursor handles archived empty DMs
    # after real message rows, and UI More loads same without duplicates.
    assert set_archive(reader,empty2conv,True)[0]==200;assert set_archive(reader,revconv,True)[0]==200
    for _,conv,_ in busy[:31]:assert set_archive(reader,conv,True)[0]==200
    all_archive=native_page(reader,'archived',100)['items'];assert len(all_archive)>30;expected_ids=[x['id'] for x in all_archive];assert set(expected_ids[-2:])=={emptyconv,empty2conv};last_with_message=all_archive[-3];cursor='va:'+str(last_with_message['last_message']['id'])+':'+last_with_message['id'];first_empty=native_page(reader,'archived',1,cursor);assert first_empty['items'][0]['last_message'] is None and first_empty['next_cursor'].startswith('va:0:');second_empty=native_page(reader,'archived',1,first_empty['next_cursor']);assert {first_empty['items'][0]['id'],second_empty['items'][0]['id']}=={emptyconv,empty2conv} and second_empty['next_cursor'] is None;assert req(reader,'GET','/conversations',archive='active',cursor=first_empty['next_cursor'])[0]==400
    # Refresh the ordinary archived surface by switching out/back.
    view(False);view();expect(p.get_by_role('button',name='More conversations')).to_be_visible();p.get_by_role('button',name='More conversations').tap();expect(row(empty2conv)).to_be_visible();assert row(emptyconv).count()==row(empty2conv).count()==1;ui_direct=[x.get_attribute('data-conversation') for x in directory.locator('button[data-kind=direct]').all()];assert set(ui_direct)==set(expected_ids) and len(ui_direct)==len(set(ui_direct));report('archived native va cursor includes empty DMs after >30 retained conversations, actual Archived More exact complete deduplicated list',width=w)
    # Account isolation, exact authorization, shared group state unchanged.
    assert set_archive(reader,hidden,True)[0]==404 and set_archive(reader,dm(old,other),True)[0]==403 and set_archive(agent,'room',True)[0]==403 and req(reader,'PATCH','/conversations/archive',{'conversation':'room','archived':True,'viewer_id':mid(other)})[0]==400
    o=page(other);expect(o.locator('.moot-chat-list button[data-conversation="room"]')).to_be_visible();expect(o.locator('.moot-chat-list button[data-conversation="'+group+'"]')).to_be_visible();assert not archived(other,'room') and not archived(other,group);assert set_archive(other,'room',True)[0]==200;assert archived(reader,'room') and archived(other,'room');o.close();assert not outside and not errors,(outside,errors);p.close();report('actual other account active room/group independent, hidden/foreign/agent/other-viewer request rejected, no off-origin',width=w)
    # Actual previous writer ignores new archive view but FK cascade removes
    # personal group state on revoke/rejoin and both peer/viewer state on deletion.
    if a.previous:
     s.stop();s.binary=a.previous;s.start();assert req(reader,'GET','/conversations',limit=30)[0]==200 and req(reader,'GET','/conversations/archive',conversation=oldconv)[0]==404;assert req(reader,'GET','/messages/'+str(msg))[0]==200
     s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid);s.owner_api('POST','/chat-groups/'+group+'/members',{'member_ids':[rid]});s.owner_api('DELETE','/members/'+mid(revpeer));s.owner_api('DELETE','/members/'+mid(other));new_reader=s.owner_api('POST','/members/'+rid+'/replace-guest-key',{});assert new_reader['member']['id']==rid and req(reader,'GET','/state')[0]==401;s.stop()
     with sqlite3.connect(s.data/'openmoot.db') as db:
      assert db.execute('SELECT count(*) FROM personal_group_archives WHERE viewer_id=? AND conversation=?',(rid,group)).fetchone()[0]==0
      assert db.execute('SELECT count(*) FROM personal_chat_archives WHERE viewer_id=? OR peer_id=?',(mid(other),mid(revpeer))).fetchone()[0]==0
      assert db.execute('SELECT count(*) FROM personal_group_pins WHERE viewer_id=? AND conversation=?',(rid,group)).fetchone()[0]==0
      assert not db.execute('PRAGMA foreign_key_check').fetchall()
     s.binary=a.binary;s.start();assert req(reader,'GET','/conversations/archive',conversation=oldconv)[0]==401;assert not archived(new_reader,group) and archived(new_reader,oldconv) and archived(new_reader,'room') and group not in pins(new_reader) and oldconv in pins(new_reader);assert req(new_reader,'GET','/messages/'+str(msg))[0]==200
     q=page(new_reader);expect(q.locator('.moot-chat-list button[data-conversation="'+group+'"]').first).to_be_visible();assert not q.locator('.moot-chat-list button[data-conversation="'+oldconv+'"]').count();q.get_by_role('button',name='Archived chats',exact=True).tap();expect(q.locator('.moot-chat-list button[data-conversation="'+oldconv+'"] .moot-personal-pin-indicator')).to_be_visible();assert not q.locator('.moot-chat-list button[data-conversation="'+group+'"]').count();q.close();report('actual prior writer group revoke/rejoin, peer/viewer delete and pin cascade, canonical new key retains legitimate personal archive only',width=w)
   b.close();s.stop()
   malformed=Path(tmp)/'malformed-archive.db'
   with sqlite3.connect(s.data/'openmoot.db') as src,sqlite3.connect(malformed) as dst:src.backup(dst)
   with sqlite3.connect(malformed) as db:db.execute('DROP TABLE personal_chat_archives');db.execute('CREATE TABLE personal_chat_archives (room_id TEXT)');db.commit()
   process=subprocess.run([str(a.binary.resolve()),'--private','--db',str(malformed),'--expect-room',s.owner['room_code'],'--host','127.0.0.1','--port',str(s.port),'--no-open'],env=s.env,cwd=tmp,capture_output=True,timeout=10);assert process.returncode!=0
   with sqlite3.connect(malformed) as db:assert db.execute("SELECT sql FROM sqlite_schema WHERE name='personal_chat_archives'").fetchone()[0]=='CREATE TABLE personal_chat_archives (room_id TEXT)'
   report('actual malformed optional archive schema startup refused, no automatic repair')
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);p.add_argument('--baseline',action='store_true');main(p.parse_args())
