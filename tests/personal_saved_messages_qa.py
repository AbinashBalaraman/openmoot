#!/usr/bin/env python3
"""Actual private saved message references, historical source and old writer lifecycle."""
import argparse,base64,json,sqlite3,subprocess,tempfile
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-saved-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Saved fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def send(who,conv,text):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text});assert st==200;return r['message']['id']
   def mark(who,conv,id,value=True):return req(who,'PATCH','/messages/'+str(id)+'/saved',{'conversation':conv,'saved':value})
   def saved(who,conv,id):
    st,r=req(who,'GET','/messages/'+str(id)+'/saved',conversation=conv);assert st==200 and r['conversation']==conv and r['id']==id and r['viewer_id']==mid(who);return r['saved']
   def listing(who,limit=100,cursor=None):
    q={'limit':limit}
    if cursor:q['before']=cursor
    st,r=req(who,'GET','/saved-messages',**q);assert st==200 and r['viewer_id']==mid(who);return r
   def unread(who,conv):
    r=req(who,'GET','/conversations',limit=100)[1];return next(x['unread'] for x in r['items'] if x['id']==conv)
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));peer=person('Peer '+str(w));revpeer=person('Revoked peer '+str(w));other=person('Other '+str(w));agent=person('Agent '+str(w),'agent');rid=mid(reader);conv=dm(reader,peer);revconv=dm(reader,revpeer);otherconv=dm(peer,other);msg=send(peer,conv,'Original private save '+str(w));revmsg=send(revpeer,revconv,'Remove peer saved '+str(w));hiddenmsg=send(peer,otherconv,'Private foreign decoy')
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Saved group '+str(w),'member_ids':[rid,mid(other)]})['group']['id'];channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Saved channel '+str(w),'member_ids':[rid]})['group']['id'];hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Hidden group '+str(w),'member_ids':[mid(other)]})['group']['id']
    gmsg=s.owner_api('POST','/messages',{'conversation':group,'text':'Group save marker'})['message']['id'];filemsg=s.owner_api('POST','/chat-attachments',{'conversation':group,'name':'Saved fixture '+str(w)+'.txt','data_base64':base64.b64encode(b'authorized synthetic file body').decode(),'client_message_id':'saved-fixture-'+str(w),'text':'Saved file caption'})['message']['id'];cmsg=s.owner_api('POST','/messages',{'conversation':channel,'text':'Read-only channel saved marker'})['message']['id'];hmsg=s.owner_api('POST','/messages',{'conversation':hidden,'text':'Hidden group secret decoy'})['message']['id'];roommsg=send(peer,'room','Room bookmark '+str(w));deletedmsg=send(peer,'room','Old writer soft-delete '+str(w))
    # Ordinary default native history has no private state; new opt-in only.
    old_history=req(reader,'GET','/messages',conversation=conv)[1];assert 'personal_saved_available' not in old_history and all('saved_by_me' not in m for m in old_history['messages']);assert listing(reader)['items']==[]
    def page(who):
     p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();return p
    p=page(reader);writes=[];payload=[];outside=[];errors=[];reads=[]
    def observe(r):
     u=urlsplit(r.url);q=parse_qs(u.query)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
     if r.method=='GET' and ('/download' in u.path or u.path=='/api/v1/messages' or (u.path.startswith('/api/v1/messages/') and not u.path.endswith('/saved'))):payload.append((u.path,q))
     if r.method=='GET' and u.path.endswith('/saved'):reads.append((u.path,q))
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));directory=p.locator('.moot-chat-list .moot-rows')
    def row(id):return directory.locator('button[data-conversation="'+id+'"]')
    def message(id):return p.locator(f'[data-msg-id="{id}"]')
    def menu(id):
     m=message(id);expect(m).to_be_visible()
     if not m.locator('.moot-message-menu').evaluate('e=>e.open'):m.locator('.msg-text').tap()
     return m.locator('.moot-message-menu')
    def button(id,wanted=True):return menu(id).get_by_role('button',name='Save message' if wanted else 'Remove saved message',exact=True)
    def back():p.get_by_role('button',name='Back to Chats').tap();expect(directory).to_be_visible()
    def saved_list():
     p.get_by_role('button',name='Settings and account').tap();d=p.get_by_role('dialog',name='Account');d.get_by_role('button',name='Saved messages',exact=True).tap();d=p.get_by_role('dialog',name='Saved messages');expect(d).to_be_visible();return d
    def saved_row(d,id):return d.locator(f'[data-saved-id="{id}"]')
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def changes():return sum(path.endswith('/saved') for path,_ in writes)
    expect(row(conv)).to_be_visible();row(conv).tap();expect(message(msg)).to_be_visible();p.wait_for_timeout(600);draft='Exact retained draft '+str(w);p.locator('#moot-compose-text').fill(draft);before=list(writes);state=req(reader,'GET','/messages',conversation=conv)[1];p.set_viewport_size({'width':w,'height':330});btn=button(msg);expect(menu(msg).get_by_role('button',name='Forward',exact=True)).to_be_visible();expect(menu(msg).get_by_role('button',name='Pin',exact=True)).to_be_visible();r=btn.bounding_box();assert r and r['height']>=44 and r['width']>=44;btn.scroll_into_view_if_needed();assert btn.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');p.screenshot(path=str(a.out/f'save-action-short-{w}.png'));btn.tap();expect(message(msg).locator('.moot-personal-saved-mark')).to_be_visible();assert saved(reader,conv,msg) and not saved(peer,conv,msg);assert writes[len(before):]==[('/api/v1/messages/'+str(msg)+'/saved',{'conversation':conv,'saved':True})],writes[len(before):];assert req(reader,'GET','/messages',conversation=conv)[1]==state and req(reader,'GET','/messages/'+str(msg))[1]['message']['pinned'] is False
    p.set_viewport_size({'width':w,'height':820});expect(p.locator('#moot-compose-text')).to_have_value(draft);assert req(reader,'GET','/messages',conversation=conv,saved=1)[1]['messages'][0]['saved_by_me'] is True;report('actual ordinary 330 Save action private desired state and bookmark, never shared pin or extra ACK, retained draft, default history exact',width=w)
    # Lost remove committed, GET-only recovery, explicit resave.
    lost=[];prior=changes();reads_before=len(reads)
    def lose(route):
     if route.request.method=='PATCH' and not lost:
      actual=route.fetch();assert actual.status==200;lost.append(1);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/messages/'+str(msg)+'/saved?*',lose);button(msg,False).tap();expect(message(msg).locator('.moot-personal-saved-mark')).to_have_count(0);assert len(lost)==1 and changes()==prior+1 and len(reads)>reads_before and not saved(reader,conv,msg);p.unroute('**/api/v1/messages/'+str(msg)+'/saved?*',lose);button(msg).tap();expect(message(msg).locator('.moot-personal-saved-mark')).to_be_visible();assert saved(reader,conv,msg);back();report('lost committed Remove receipt recovered GET-only; explicit resave, no duplicate ref or draft loss',width=w)
    # Reconnect after generating backlog so existing live-event payload
    # catch-up is not mistaken for new saved-list fetches. The prior ordinary
    # save/removal preserved its original draft; historical navigation will
    # exercise a new independent draft in this fresh session.
    assert not outside and not errors;p.close()
    longids=[send(peer,conv,'Later unread '+str(n)) for n in range(65)];assert unread(reader,conv)==65
    for target,cid in ((roommsg,'room'),(gmsg,group),(revmsg,revconv),(deletedmsg,'room')):assert mark(reader,cid,target)[0]==200
    p=page(reader);writes=[];payload=[];outside=[];errors=[];reads=[];p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));directory=p.locator('.moot-chat-list .moot-rows')
    # Subscriber ordinary save action available despite read-only composer.
    row(channel).tap();expect(message(cmsg)).to_be_visible();expect(p.locator('#moot-compose-text')).to_be_disabled();button(cmsg).tap();expect(message(cmsg).locator('.moot-personal-saved-mark')).to_be_visible();assert saved(reader,channel,cmsg);back();row(group).tap();expect(message(filemsg)).to_be_visible();p.wait_for_timeout(600);button(filemsg).tap();expect(message(filemsg).locator('.moot-personal-saved-mark')).to_be_visible();expect(p.locator('#toast-root .toast').filter(has_text='Saved for you.').last).to_be_visible();assert saved(reader,group,filemsg);back()
    # Actual private saved list entry, metadata only, no read or payload.
    before_payload=len(payload);before=list(writes);d=saved_list();expect(saved_row(d,msg)).to_be_visible();expect(saved_row(d,gmsg)).to_be_visible();expect(saved_row(d,cmsg)).to_be_visible();expect(saved_row(d,filemsg)).to_contain_text('Saved fixture '+str(w)+'.txt');expect(d).to_contain_text('Only you');assert len(payload)==before_payload and writes==before,(payload[before_payload:],writes[len(before):]);assert unread(reader,conv)==65,unread(reader,conv);assert not listing(other)['items'];p.screenshot(path=str(a.out/f'saved-list-{w}.png'));p.set_viewport_size({'width':w,'height':330});assert p.locator('#toast-root .toast').filter(has_text='Saved for you.').count()>0;first_open=saved_row(d,filemsg).locator('button[data-saved-open]');first_remove=saved_row(d,filemsg).get_by_role('button',name='Remove saved message');first_open.scroll_into_view_if_needed();first_remove.scroll_into_view_if_needed()
    for control in (first_open,first_remove):
     rb=control.bounding_box();assert rb and rb['height']>=44 and rb['width']>=44 and control.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}'),rb
    filename=first_open.locator('.moot-saved-file-name');expect(filename).to_have_text('Saved fixture '+str(w)+'.txt');assert filename.evaluate('e=>{const r=document.createRange();r.selectNodeContents(e);const parent=e.parentElement.getBoundingClientRect();return [...r.getClientRects()].every(x=>x.left>=parent.left-1&&x.right<=parent.right+1&&x.top>=parent.top-1&&x.bottom<=parent.bottom+1)}');p.screenshot(path=str(a.out/f'saved-list-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});report('ordinary Saved messages from Chats menu, private cross-chat/file name metadata, subscriber save, 330 open/remove hit targets, no download/ACK or shared pins',width=w)
    with p.expect_request(lambda r:urlsplit(r.url).path=='/api/v1/messages' and parse_qs(urlsplit(r.url).query).get('conversation')==[conv]) as got:saved_row(d,msg).locator('button[data-saved-open]').tap()
    assert parse_qs(urlsplit(got.value.url).query).get('around')==[str(msg)];expect(message(msg)).to_be_visible();expect(p.get_by_role('button',name='Back to saved messages',exact=True)).to_be_visible();expect(p.locator('#moot-compose-text')).to_have_value('');historical_draft='Historical draft '+str(w);p.locator('#moot-compose-text').fill(historical_draft);p.wait_for_timeout(800);assert unread(reader,conv)==65 and not any(path=='/api/v1/conversations/read' and body.get('conversation')==conv for path,body in writes[len(before):]);p.screenshot(path=str(a.out/f'historical-source-{w}.png'));p.get_by_role('button',name='Back to saved messages',exact=True).tap();d=p.get_by_role('dialog',name='Saved messages');expect(saved_row(d,msg)).to_be_visible();assert saved_row(d,msg).locator('button[data-saved-open]').evaluate('e=>document.activeElement===e');saved_row(d,gmsg).locator('button[data-saved-open]').tap();expect(message(gmsg)).to_be_visible();expect(p.locator('#moot-compose-text')).to_have_value('');p.get_by_role('button',name='Back to saved messages',exact=True).tap();d=p.get_by_role('dialog',name='Saved messages');expect(saved_row(d,msg)).to_be_visible();saved_row(d,msg).locator('button[data-saved-open]').tap();expect(message(msg)).to_be_visible();expect(p.locator('#moot-compose-text')).to_have_value(historical_draft);assert unread(reader,conv)==65;back();report('saved historical exact around anchor and Back to saved page/focus, real65 hidden unread unchanged and independent draft retained across source switches',width=w)
    # Multiple pages by save order, duplicate desired Save no reordering.
    for id in longids[:31]:assert mark(reader,conv,id)[0]==200
    allrows=listing(reader)['items'];assert len(allrows)>30 and len({r['id'] for r in allrows})==len(allrows);assert mark(reader,conv,longids[0])[0]==200 and listing(reader)['items']==allrows
    first=listing(reader,30);second=listing(reader,30,first['next_before']);assert [r['id'] for r in first['items']]+[r['id'] for r in second['items']]==[r['id'] for r in allrows]
    d=saved_list();expect(d.get_by_role('button',name='Show older saved')).to_be_visible();d.get_by_role('button',name='Show older saved').tap();expect(saved_row(d,msg)).to_be_visible();r=saved_row(d,msg).get_by_role('button',name='Remove saved message');r.tap();expect(saved_row(d,msg)).to_have_count(0);assert not saved(reader,conv,msg);d.get_by_role('button',name='Show newer saved').tap();expect(saved_row(d,longids[30])).to_be_visible();close(d);report('native exact saved-order cursor and actual older/newer pages, explicit list Remove no shared change or replay',width=w)
    assert mark(reader,otherconv,hiddenmsg)[0] in (403,404) and mark(reader,hidden,hmsg)[0] in (403,404) and mark(agent,'room',roommsg)[0]==403 and req(reader,'PATCH','/messages/'+str(roommsg)+'/saved',{'conversation':'room','saved':True,'viewer_id':mid(other)})[0]==400
    assert mark(other,'room',roommsg)[0]==200;assert listing(other)['items'][0]['id']==roommsg and saved(reader,'room',roommsg);assert not saved(peer,'room',roommsg);report('exact foreign/hidden/agent/spoofed viewer denied and same message independently private per account',width=w)
    # Held authorized list then group revoke/rejoin; current references recheck
    # must not restore old saved ref even when retained history becomes visible.
    assert mark(reader,group,gmsg)[0]==200;held=[]
    def hold(route):
     if not held:
      actual=route.fetch();assert actual.status==200;held.append((route,actual))
     else:route.continue_()
    # Make the group ref newest so held first page contains it.
    assert mark(reader,group,gmsg,False)[0]==200 and mark(reader,group,gmsg,True)[0]==200
    p.route('**/api/v1/saved-messages?*',hold);d=saved_list()
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held and any(x['id']==gmsg for x in held[0][1].json()['items']);s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid);s.owner_api('POST','/chat-groups/'+group+'/members',{'member_ids':[rid]})
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
    p.unroute('**/api/v1/saved-messages?*',hold);expect(saved_row(d,longids[30])).to_be_visible();expect(saved_row(d,gmsg)).to_have_count(0);assert not saved(reader,group,gmsg);close(d);report('held actual old saved page cannot resurrect group ref after revoke and rejoin despite retained history entitlement',width=w)
    # A held successful exact saved-state check must not open the historical
    # source after the membership is revoked and regranted; final exact read
    # sees no private ref and never fetches history.
    assert mark(reader,group,gmsg)[0]==200;d=saved_list();expect(saved_row(d,gmsg)).to_be_visible();held=[];before_payload=len(payload)
    def hold_choice(route):
     if not held:
      actual=route.fetch();assert actual.status==200 and actual.json()['saved'];held.append((route,actual))
     else:route.continue_()
    p.route('**/api/v1/messages/'+str(gmsg)+'/saved?*',hold_choice);saved_row(d,gmsg).locator('button[data-saved-open]').tap()
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held;s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid);s.owner_api('POST','/chat-groups/'+group+'/members',{'member_ids':[rid]})
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
    expect(saved_row(d,gmsg)).to_have_count(0,timeout=15000);assert len(payload)==before_payload;p.unroute('**/api/v1/messages/'+str(gmsg)+'/saved?*',hold_choice);close(d);report('held exact authorized saved check then revoke/rejoin cannot navigate source or fetch hidden history',width=w)

    if w==390:
     held=[]
     def hold_account(route):
      if not held:
       actual=route.fetch();assert actual.status==200;held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/saved-messages?*',hold_account);d=saved_list()
     for _ in range(70):
      if held:break
      p.wait_for_timeout(100)
     assert held and any(x['id']==longids[30] for x in held[0][1].json()['items']);close(d)
     p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(other['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
     p.unroute('**/api/v1/saved-messages?*',hold_account);expect(directory.locator('button[data-conversation="room"]')).to_be_visible();d=saved_list();expect(saved_row(d,roommsg)).to_be_visible();expect(saved_row(d,longids[30])).to_have_count(0);assert d.locator('[data-saved-id]').count()==1;close(d);report('same-tab actual account switch while private saved page held cannot reveal reader refs, other own list exact',width=w)
    # Actual previous writer same DB deletes viewer/peer and group ref, and
    # soft-delete trigger on messages must clean private refs in old writer.
    assert mark(reader,group,gmsg)[0]==200 and mark(other,'room',deletedmsg)[0]==200;assert mark(reader,channel,cmsg)[0]==200
    assert not outside and not errors,(outside,errors);p.close()
    if a.previous:
     s.stop();s.binary=a.previous;s.start();assert req(reader,'GET','/saved-messages')[0]==404;assert req(reader,'GET','/messages/'+str(roommsg))[0]==200
     assert req(peer,'DELETE','/messages/'+str(deletedmsg))[0]==200;s.owner_api('DELETE','/messages/'+str(cmsg))
     s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid);s.owner_api('POST','/chat-groups/'+group+'/members',{'member_ids':[rid]});s.owner_api('DELETE','/members/'+mid(revpeer));s.owner_api('DELETE','/members/'+mid(other));new_reader=s.owner_api('POST','/members/'+rid+'/replace-guest-key',{});assert new_reader['member']['id']==rid and req(reader,'GET','/state')[0]==401;s.stop()
     with sqlite3.connect(s.data/'openmoot.db') as db:
      assert db.execute('SELECT count(*) FROM personal_saved_messages WHERE message_id=? OR viewer_id=? OR peer_id=?',(deletedmsg,mid(other),mid(revpeer))).fetchone()[0]==0
      assert db.execute('SELECT count(*) FROM personal_group_saved_messages WHERE (viewer_id=? AND conversation=?) OR message_id=?',(rid,group,cmsg)).fetchone()[0]==0;assert db.execute('SELECT count(*) FROM chat_group_members WHERE conversation=? AND member_id=?',(channel,rid)).fetchone()[0]==1
      assert not db.execute('PRAGMA foreign_key_check').fetchall()
     s.binary=a.binary;s.start();assert req(reader,'GET','/saved-messages')[0]==401;assert not saved(new_reader,group,gmsg) and saved(new_reader,'room',roommsg);assert req(new_reader,'GET','/messages/'+str(deletedmsg)+'/saved',conversation='room')[0]==404;assert revmsg not in [r['id'] for r in listing(new_reader)['items']];report('actual exact previous stock writer base/group soft-delete triggers erase private refs even retained membership, group revoke/rejoin and peer/viewer FK cleanup, key rotation retains current refs only',width=w)
   b.close();s.stop()
   malformed=Path(tmp)/'malformed-saved.db'
   with sqlite3.connect(s.data/'openmoot.db') as src,sqlite3.connect(malformed) as dst:src.backup(dst)
   with sqlite3.connect(malformed) as db:db.execute('DROP TRIGGER personal_saved_on_delete');db.execute('CREATE TRIGGER personal_saved_on_delete AFTER UPDATE OF deleted_at ON messages BEGIN SELECT 1; END');db.commit()
   process=subprocess.run([str(a.binary.resolve()),'--private','--db',str(malformed),'--expect-room',s.owner['room_code'],'--host','127.0.0.1','--port',str(s.port),'--no-open'],env=s.env,cwd=tmp,capture_output=True,timeout=10);assert process.returncode!=0
   with sqlite3.connect(malformed) as db:assert 'SELECT 1' in db.execute("SELECT sql FROM sqlite_schema WHERE name='personal_saved_on_delete'").fetchone()[0]
   report('actual malformed optional saved lifecycle trigger startup refused, no automatic repair')
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
