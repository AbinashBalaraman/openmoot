#!/usr/bin/env python3
"""Actual ordinary personal chat pins, priority beyond page, ACL and old writer."""
import argparse,concurrent.futures,json,os,sqlite3,subprocess,tempfile
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-personal-pins-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Personal pins fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def send(who,conv,text):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text});assert st==200;return r['message']['id']
   def pins(who):
    st,r=req(who,'GET','/conversations/pins');assert st==200 and r['viewer_id']==mid(who) and r['max_pins']==10;return r
   def pin_ids(who):return [x['id'] for x in pins(who)['items']]
   def set_pin(who,conv,active):return req(who,'PATCH','/conversations/pins',{'conversation':conv,'active':active})
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));old=person('Essential old '+str(w));empty=person('Empty '+str(w));revpeer=person('Remove peer '+str(w));other=person('Other '+str(w));agent=person('Agent '+str(w),'agent');longpeer=person('Long old '+str(w));rid=mid(reader);oldconv=dm(reader,old);emptyconv=dm(reader,empty);revconv=dm(reader,revpeer);longconv=dm(reader,longpeer);msg=send(old,oldconv,'Essential older chat '+str(w));revmsg=send(revpeer,revconv,'Revocable peer '+str(w));longids=[send(longpeer,longconv,'Older unread '+str(n)) for n in range(55)];busy=[]
    for n in range(35):
     peer=person('Busy '+str(w)+' '+str(n));conv=dm(reader,peer);send(peer,conv,'Recent message '+str(n));busy.append((peer,conv))
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Essential group '+str(w),'member_ids':[rid]})['group']['id'];channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Essential channel '+str(w),'member_ids':[rid]})['group']['id'];hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Hidden '+str(w),'member_ids':[mid(other)]})['group']['id']
    groupmsg=s.owner_api('POST','/messages',{'conversation':group,'text':'Visible group'})['message']['id'];s.owner_api('POST','/messages',{'conversation':channel,'text':'Visible channel'});s.owner_api('POST','/messages',{'conversation':hidden,'text':'Hidden group'})
    st,legacy=req(reader,'GET','/conversations',limit=30);assert st==200 and len(legacy['items'])==30 and oldconv not in [x['id'] for x in legacy['items']] and 'personal_pins' not in legacy;old_cursor=legacy['next_cursor'];unread_before={r['id']:r['unread'] for r in legacy['items']}
    st,extended=req(reader,'GET','/conversations',limit=30,personal_pins=1);assert st==200
    if not a.baseline:assert extended['personal_pins']['items']==[] and extended['items']==legacy['items'] and extended['next_cursor']==old_cursor
    else:assert 'personal_pins' not in extended and req(reader,'GET','/conversations/pins')[0]==404
    def page(who):
     p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();return p
    p=page(reader);writes=[];outside=[];errors=[];reads=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
     if r.method=='GET' and u.path=='/api/v1/conversations/pins':reads.append(1)
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
    directory=p.locator('.moot-chat-list .moot-rows');expect(p.get_by_role('button',name='More conversations')).to_be_visible();assert not directory.locator('button[data-conversation="'+oldconv+'"]').count()
    def row(conv):return directory.locator('button[data-conversation="'+conv+'"]')
    def first():return directory.locator('button[data-conversation]').first.get_attribute('data-conversation')
    def indicator(conv):return row(conv).locator('.moot-personal-pin-indicator')
    def open_peer(who):
     p.get_by_role('button',name='New chat',exact=True).tap();p.get_by_role('button',name='Message a contact').tap();d=p.get_by_role('dialog',name='New chat');d.locator('#moot-picker-query').fill(who['member']['name']);d.locator('button[data-peer="'+mid(who)+'"]').tap();expect(p.locator('#moot-thread-title')).to_have_text(who['member']['name'])
    def details():
     p.get_by_role('button',name='Open conversation details').tap();d=p.get_by_role('dialog');expect(d).to_be_visible();return d
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def back():p.get_by_role('button',name='Back to Chats').tap();expect(directory).to_be_visible()
    def button(d,wanted=True):return d.get_by_role('button',name='Pin chat for me' if wanted else 'Unpin chat for me',exact=True)
    def pin_button(d,wanted=True):
     btn=button(d,wanted);expect(btn).to_be_enabled();btn.tap();expect(button(d,not wanted)).to_be_enabled()
    def patch_count():return sum(x[0]=='/api/v1/conversations/pins' for x in writes)
    open_peer(old);expect(p.locator(f'[data-msg-id="{msg}"]')).to_be_visible()
    if a.baseline:
     d=details();expect(d.get_by_role('button',name='Pinned messages')).to_be_visible();assert not button(d).count();p.screenshot(path=str(a.out/f'stock-{w}.png'));p.close();report('35 newer DMs hide essential old; native personal pin absent; ordinary details exposes shared message pins only',width=w);continue
    # User's existing composer draft is untouched by private pin action.
    draft='Keep my draft '+str(w);p.locator('#moot-compose-text').fill(draft);d=details();expect(d.get_by_role('button',name='Pinned messages')).to_be_visible();p.wait_for_timeout(700);before_writes=list(writes);p.set_viewport_size({'width':w,'height':330});btn=button(d);box=btn.bounding_box();assert box and box['height']>=44 and box['y']>=0 and box['y']+box['height']<=330,box;assert btn.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');p.screenshot(path=str(a.out/f'pin-detail-short-{w}.png'));pin_button(d);assert writes[len(before_writes):]==[('/api/v1/conversations/pins',{'conversation':oldconv,'active':True})],writes[len(before_writes):];close(d);p.set_viewport_size({'width':w,'height':820});expect(p.locator('#moot-compose-text')).to_have_value(draft);back();expect(indicator(oldconv)).to_be_visible();assert first()==oldconv and row(oldconv).count()==1;expect(row(oldconv)).to_contain_text('Draft');p.screenshot(path=str(a.out/f'pinned-list-{w}.png'))
    st,after=req(reader,'GET','/conversations',limit=30);assert st==200 and after['items']==legacy['items'] and after['next_cursor']==old_cursor and 'personal_pins' not in after
    st,ext=req(reader,'GET','/conversations',limit=30,personal_pins=1);assert st==200 and ext['items']==after['items'] and ext['next_cursor']==old_cursor and ext['personal_pins']['items'][0]['id']==oldconv and {x['id']:x['unread'] for x in after['items']}==unread_before
    st,nextpage=req(reader,'GET','/conversations',limit=30,cursor=old_cursor,personal_pins=1);assert st==200 and oldconv in [x['id'] for x in nextpage['items']] and 'personal_pins' not in nextpage
    p.get_by_role('button',name='More conversations').tap();expect(row(oldconv)).to_have_count(1);assert first()==oldconv;report('actual 35 newer DMs, exact private old pin visible above normal page with 44px ordinary details, no duplicates after More, ordinary cursor/default JSON/unread/draft untouched',width=w)
    # Shared message pins remain independent and visible to both participants.
    assert req(reader,'GET','/messages/'+str(msg))[1]['message']['pinned'] is False;assert req(old,'POST','/messages/'+str(msg)+'/pin',{'pinned':True})[0]==200;assert req(reader,'GET','/messages/'+str(msg))[1]['message']['pinned'] is True and pin_ids(reader)==[oldconv] and pin_ids(old)==[]
    row(oldconv).tap();expect(p.locator('#moot-compose-text')).to_have_value(draft);d=details();d.get_by_role('button',name='Pinned messages').tap();expect(p.get_by_role('dialog').locator('#moot-pinned')).to_contain_text('Essential older chat');close(p.get_by_role('dialog'));report('shared Pinned messages independent of private conversation pin, peer has no private pin',width=w)
    # Actual lost commit receipt: read only, do not toggle or resend.
    d=details();prior=patch_count();read_before=len(reads);lost=[]
    def lose(route):
     if route.request.method=='PATCH' and not lost:
      actual=route.fetch();assert actual.status==200;lost.append(1);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/conversations/pins?*',lose);pin_button(d,False);assert len(lost)==1 and patch_count()==prior+1 and len(reads)>read_before and oldconv not in pin_ids(reader);assert req(reader,'GET','/messages/'+str(msg))[1]['message']['pinned'] is True;p.unroute('**/api/v1/conversations/pins?*',lose);pin_button(d);close(d);expect(p.locator('#moot-compose-text')).to_have_value(draft);back();assert first()==oldconv;report('lost committed desired unpin receipt repaired by GET only, no resend/toggle; explicit repin and draft/shared pin retained',width=w)
    # Empty direct chat, group, channel, and room all use the same private action.
    open_peer(empty);d=details();pin_button(d);close(d);back();expect(indicator(emptyconv)).to_be_visible();expect(row(emptyconv)).to_contain_text('No messages yet');assert first()==emptyconv and pins(reader)['items'][0]['last_message'] is None
    for conv in (group,channel,'room'):
     row(conv).tap();d=details();pin_button(d);close(d);back();expect(indicator(conv)).to_be_visible();assert first()==conv
    open_peer(revpeer);d=details();pin_button(d);close(d);back();expect(indicator(revconv)).to_be_visible();assert pin_ids(reader)==[revconv,'room',channel,group,emptyconv,oldconv];report('actual empty DM, group, channel and room personal pins with stable most-recent-pinned priority',width=w)
    # A pinned extra DM must use its own first-unread summary even though the
    # fresh browser has not loaded the normal older page. Explicitly opening
    # it reads visible messages normally, never skips to latest or pin-ACKs.
    assert set_pin(reader,longconv,True)[0]==200;st,normal=req(reader,'GET','/conversations',limit=30);assert st==200 and longconv not in [x['id'] for x in normal['items']]
    q=page(reader);q.bring_to_front();qd=q.locator('.moot-chat-list .moot-rows');qr=qd.locator('button[data-conversation="'+longconv+'"]');expect(qr.locator('.moot-personal-pin-indicator')).to_be_visible();expect(qr.locator('.moot-unread')).to_contain_text('55');assert qd.locator('button[data-conversation]').first.get_attribute('data-conversation')==longconv
    with q.expect_request(lambda r:urlsplit(r.url).path=='/api/v1/messages' and parse_qs(urlsplit(r.url).query).get('conversation')==[longconv]) as history:
     with q.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/conversations/read' and r.request.post_data_json.get('conversation')==longconv) as ack:qr.tap()
    assert parse_qs(urlsplit(history.value.url).query).get('around')==[str(longids[0])];expect(q.locator(f'[data-msg-id="{longids[0]}"]')).to_be_visible();receipt=ack.value.json();assert ack.value.status==200 and 0<receipt['unread']<55 and receipt['through_id']<longids[-1]
    q.wait_for_timeout(200);q.get_by_role('button',name='Back to Chats').tap();expect(qd).to_be_visible();remaining=next(x['unread'] for x in pins(reader)['items'] if x['id']==longconv);assert 0<remaining<55;expect(qr.locator('.moot-unread')).to_contain_text(str(remaining));q.close();p.bring_to_front();assert set_pin(reader,longconv,False)[0]==200;report('fresh page pinned extra DM with 55 unread opens exact first unread before normal page, actual visible-read ACK updates own pinned badge without skipping',width=w)
    # A previous directory response held before an explicit pin must not undo the newer receipt.
    if w==320:
     row(revconv).tap();d=details();held=[]
     def hold(route):
      if not held and 'personal_pins' in parse_qs(urlsplit(route.request.url).query):
       real=route.fetch();assert real.status==200;held.append((route,real))
      else:route.continue_()
     p.route('**/api/v1/conversations?*',hold)
     for _ in range(100):
      if held:break
      p.wait_for_timeout(150)
     assert held and revconv in [x['id'] for x in held[0][1].json()['personal_pins']['items']];pin_button(d,False);assert revconv not in pin_ids(reader)
     held[0][0].fulfill(response=held[0][1]);p.unroute('**/api/v1/conversations?*',hold);expect(button(d)).to_be_enabled();close(d);back();assert not indicator(revconv).count();row(revconv).tap();d=details();pin_button(d);close(d);back();assert first()==revconv;report('held older ordinary pin snapshot cannot undo newer desired-state receipt',width=w)
    # Exact auth and max limit including concurrent different intended pins.
    assert set_pin(reader,hidden,True)[0]==404 and set_pin(reader,dm(old,other),True)[0]==403 and set_pin(agent,'room',True)[0]==403 and not pins(agent)['available'];assert req(reader,'PATCH','/conversations/pins',{'conversation':'room','active':True,'viewer_id':mid(other)})[0]==400
    for _,conv in busy[:3]:assert set_pin(reader,conv,True)[0]==200
    assert len(pin_ids(reader))==9
    with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:out=list(pool.map(lambda conv:set_pin(reader,conv,True),[busy[3][1],busy[4][1]]))
    assert sorted(x[0] for x in out)==[200,409] and len(pin_ids(reader))==10;kept=pin_ids(reader);winner=next(x[1]['conversation'] for x in out if x[0]==200);assert set_pin(reader,winner,True)[0]==200 and pin_ids(reader)==kept
    expect(directory.locator('.moot-personal-pin-indicator')).to_have_count(10,timeout=25000);open_peer(busy[5][0]);d=details();button(d).tap();expect(p.locator('#toast-root')).to_contain_text('Unpin one first');expect(button(d)).to_be_enabled();assert pin_ids(reader)==kept;close(d);back();report('actual max10 native concurrent limit, repeated active state unchanged, ordinary max error, hidden/foreign/agent/other-viewer request rejected',width=w)
    # Separate account has no private pins in its own ordinary list; its own room pin independent.
    o=page(other);expect(o.locator('.moot-chat-list .moot-rows button[data-conversation="room"]')).to_be_visible();assert pins(other)['items']==[] and not o.locator('.moot-personal-pin-indicator').count();assert set_pin(other,'room',True)[0]==200;assert pin_ids(reader)==kept and pin_ids(other)==['room'];o.close();report('second real account isolated private pins, same room independently pin-able',width=w)
    if w==390:
     # Same tab changes identity while the old account's real committed
     # desired-state response is held. No old receipt or draft can repaint.
     def switch(who):
      p.get_by_role('button',name='Settings and account').tap();p.get_by_role('dialog',name='Account').get_by_role('button',name='Switch workspace').tap();p.get_by_role('button',name='Disconnect this tab',exact=True).tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(directory).to_be_visible()
     row(oldconv).tap();d=details();held=[]
     def hold_write(route):
      if route.request.method=='PATCH' and not held:
       actual=route.fetch();assert actual.status==200;held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/conversations/pins?*',hold_write);prior=patch_count();button(d,False).tap()
     for _ in range(100):
      if held:break
      p.wait_for_timeout(20)
     assert held and oldconv not in pin_ids(reader);close(d);back();switch(other);expect(directory.locator('.moot-personal-pin-indicator')).to_have_count(1);assert first()=='room' and not row(oldconv).count()
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid')),str(e)
     p.unroute('**/api/v1/conversations/pins?*',hold_write);p.wait_for_timeout(200);expect(directory.locator('.moot-personal-pin-indicator')).to_have_count(1);assert first()=='room' and not row(oldconv).count() and patch_count()==prior+1
     switch(reader);expect(directory.locator('.moot-personal-pin-indicator')).to_have_count(9);open_peer(old);expect(p.locator('#moot-compose-text')).to_have_value('');d=details();pin_button(d);close(d);back();expect(indicator(oldconv)).to_be_visible();kept=pin_ids(reader);assert len(kept)==10;report('held committed old-account receipt cannot repaint after actual disconnect and new account; explicit reconnect sees current state only',width=w)
    assert not outside and not errors,(outside,errors);p.close()
    # Previous exact writer must preserve compatible ordinary DB and cascade
    # membership/peer/viewer deletion, even if a member is regranted later.
    if a.previous:
     s.stop();s.binary=a.previous;s.start();assert req(reader,'GET','/conversations',limit=30)[0]==200 and req(reader,'GET','/conversations/pins')[0]==404;assert req(reader,'GET','/messages/'+str(msg))[1]['message']['pinned'] is True
     s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid);s.owner_api('POST','/chat-groups/'+group+'/members',{'member_ids':[rid]});s.owner_api('DELETE','/members/'+mid(revpeer));s.owner_api('DELETE','/members/'+mid(other));new_reader=s.owner_api('POST','/members/'+rid+'/replace-guest-key',{});assert new_reader['member']['id']==rid;assert req(reader,'GET','/state')[0]==401;s.stop()
     with sqlite3.connect(s.data/'openmoot.db') as db:
      assert db.execute('SELECT count(*) FROM personal_group_pins WHERE viewer_id=? AND conversation=?',(rid,group)).fetchone()[0]==0
      assert db.execute('SELECT count(*) FROM personal_chat_pins WHERE viewer_id=? OR peer_id=?',(mid(other),mid(revpeer))).fetchone()[0]==0
      assert not db.execute('PRAGMA foreign_key_check').fetchall()
     s.binary=a.binary;s.start();assert req(reader,'GET','/conversations/pins')[0]==401;current=pin_ids(new_reader);assert set(current)==set(kept)-{group,revconv};assert req(new_reader,'GET','/chat-groups/'+group)[0]==200;assert req(new_reader,'GET','/messages/'+str(revmsg))[0] in (403,404);assert req(new_reader,'GET','/messages/'+str(msg))[1]['message']['pinned'] is True
     q=page(new_reader);expect(q.locator('.moot-chat-list .moot-rows .moot-personal-pin-indicator')).to_have_count(8);assert not q.locator('button[data-conversation="'+group+'"] .moot-personal-pin-indicator').count() and not q.locator('button[data-conversation="'+revconv+'"]').count();q.close();report('actual prior writer group revoke/rejoin and peer/viewer delete cascade, same canonical new credential retains only authorized private pins, no stale resurrected row',width=w)
   b.close()
   if not a.baseline:
    # Actual malformed optional schema refuses startup without repairing or
    # modifying the malformed object. Copy only our disposable synthetic DB.
    s.stop();malformed=Path(tmp)/'malformed.db'
    with sqlite3.connect(s.data/'openmoot.db') as src,sqlite3.connect(malformed) as dst:src.backup(dst)
    with sqlite3.connect(malformed) as db:db.execute('DROP TABLE personal_chat_pins');db.execute('CREATE TABLE personal_chat_pins (room_id TEXT)');db.commit()
    process=subprocess.run([str(a.binary.resolve()),'--private','--db',str(malformed),'--expect-room',s.owner['room_code'],'--host','127.0.0.1','--port',str(s.port),'--no-open'],env=s.env,cwd=tmp,capture_output=True,timeout=10);assert process.returncode!=0
    with sqlite3.connect(malformed) as db:assert db.execute("SELECT sql FROM sqlite_schema WHERE name='personal_chat_pins'").fetchone()[0]=='CREATE TABLE personal_chat_pins (room_id TEXT)'
    report('actual malformed optional pin schema rejected on startup, no automatic repair or relabeling')
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);p.add_argument('--baseline',action='store_true');main(p.parse_args())
