#!/usr/bin/env python3
"""Actual ordinary current deletion review, uncertain receipt, ACL and old stock writer."""
import argparse,base64,json,re,sqlite3,tempfile,uuid
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-delete-review-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Deletion fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close();owner_id=s.owner_api('GET','/state')['viewer']['id']
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id'] if 'member' in who else owner_id
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def send(who,conv,text,**other):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text,**other});assert st==200;return r['message']['id']
   def exact(who,id):
    st,r=req(who,'GET','/messages/'+str(id));assert st==200;return r['message']
   def preview(who,id,conv):return req(who,'GET','/messages/'+str(id)+'/delete-preview',conversation=conv)
   def confirm(who,id,conv,review):return req(who,'POST','/messages/'+str(id)+'/delete-confirmed',{'conversation':conv,'expected_revision':review['revision']})
   def history(who,conv,**q):return req(who,'GET','/messages',conversation=conv,limit=100,**q)[1]['messages']
   def saved(who,conv,id):return req(who,'PATCH','/messages/'+str(id)+'/saved',{'conversation':conv,'saved':True})[0]
   def saved_ids(who):return [r['id'] for r in req(who,'GET','/saved-messages',limit=100)[1]['items']]
   def download(who,conv,id):return s.request('GET','/api/v1/chat-attachments/'+str(id)+'/download?'+urlencode({'room':s.owner['room_code'],'conversation':conv}),key=who['api_key'])
   def attachment(who,conv,name,text):
    body={'conversation':conv,'name':name,'text':text,'data_base64':base64.b64encode(b'authorized disposable file bytes').decode(),'client_message_id':uuid.uuid4().hex};st,r=req(who,'POST','/chat-attachments',body);assert st==200;return r['message']['id'],body
   def release(held):
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));peer=person('Café '+str(w));ambig=person('Cafe\u0301 '+str(w));other=person('Another '+str(w));rid=mid(reader);conv=dm(reader,peer);foreign=dm(peer,other);hidden=send(peer,foreign,'Hidden decoy');anchor=send(peer,conv,'Unrelated reply anchor '+str(w));original=('Original full text '+str(w)+' · '+'Tamil தமிழ் 🪴 '*18).rstrip();target=send(reader,conv,original);lost_id,filebody=attachment(reader,conv,'Plain fixture '+str(w)+'.txt','File caption '+str(w));uncertain=send(reader,conv,'Uncertain delete '+str(w));pollid=send(reader,conv,'Poll original',poll={'question':'Deliberate poll question','options':['First option','Second option']});roomid=send(peer,'room','Room moderator source '+str(w));
    group=req(reader,'POST','/chat-groups',{'kind':'group','title':'Shared review '+str(w),'member_ids':[mid(peer),owner_id]})[1]['group']['id'];gm=send(peer,group,'Group member message '+str(w));channel=req(reader,'POST','/chat-groups',{'kind':'channel','title':'Bulletin '+str(w),'member_ids':[mid(peer),owner_id]})[1]['group']['id'];cm=send(reader,channel,'Channel original '+str(w));rev_group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Revoked review '+str(w),'member_ids':[rid]})['group']['id'];rev_msg=send(reader,rev_group,'Own message to retain after revoke');hidden_group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Hidden '+str(w),'member_ids':[mid(other)]})['group']['id'];hg=send(other,hidden_group,'Hidden group text')
    if w==390:
     rev2=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Receipt revoke group','member_ids':[rid]})['group']['id'];rev2id=send(reader,rev2,'Deleted before access ended')
    for id in (target,lost_id):assert saved(reader,conv,id)==200 and saved(peer,conv,id)==200
    assert req(reader,'POST','/messages/'+str(lost_id)+'/pin',{'pinned':True})[0]==200;assert download(peer,conv,lost_id)==(200,b'authorized disposable file bytes')
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];reads=[];outside=[];errors=[]
    def observe(r):
     u=urlsplit(r.url);q=parse_qs(u.query)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json if r.post_data else None,r.method))
     if r.method=='GET' and ('/messages' in u.path or '/download' in u.path):reads.append((u.path,q))
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/')
    def login(who):
     p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    def row(id):return p.locator('.moot-chat-list .moot-rows button[data-conversation="'+id+'"]')
    def msg(id):return p.locator(f'[data-msg-id="{id}"]')
    def openchat(cid,id):expect(row(cid)).to_be_visible();row(cid).tap();expect(msg(id)).to_be_visible();p.wait_for_timeout(350)
    def back():p.get_by_role('button',name='Back to Chats').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    def menu(id):
     m=msg(id);expect(m).to_be_visible()
     if not m.locator('.moot-message-menu').evaluate('e=>e.open'):m.locator('.msg-text').tap()
     return m.locator('.moot-message-menu')
    def open_review(id,wait=True):
     menu(id).get_by_role('button',name='Delete',exact=True).tap();d=p.get_by_role('dialog',name='Delete message');expect(d).to_be_visible()
     if wait:expect(d.get_by_role('button',name='Delete for everyone',exact=True)).to_be_enabled()
     return d
    def delete(d):d.get_by_role('button',name='Delete for everyone',exact=True).tap()
    def close(d):d.get_by_role('button',name='Cancel',exact=True).tap();expect(d).to_be_hidden()
    def post_deletes():return [(path,body) for path,body,method in writes if method=='POST' and path.endswith('/delete-confirmed')]
    def hit(c):
     c.scroll_into_view_if_needed();box=c.bounding_box();assert box and box['height']>=44 and box['width']>=44 and c.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}'),box
    login(reader);openchat(conv,pollid);menu(anchor).get_by_role('button',name='Reply',exact=True).tap();draft='Retained unrelated draft '+str(w);p.locator('#moot-compose-text').fill(draft);expect(p.locator('#moot-reply')).to_contain_text('Unrelated reply anchor');before=list(writes);p.set_viewport_size({'width':w,'height':330});m=menu(target);hit(m.get_by_role('button',name='Delete',exact=True));d=open_review(target);expect(d).to_contain_text('Direct message with Café '+str(w));expect(d).to_contain_text('Tag ');assert mid(peer) not in d.inner_text() and mid(ambig) not in d.inner_text();expect(d.locator('.moot-delete-text')).to_have_text(original);assert d.locator('.moot-delete-text').text_content()==original;expect(d.locator('.moot-delete-scroll-hint')).to_be_visible();box=d.locator('.moot-delete-preview');assert box.evaluate('e=>e.clientHeight>=70&&e.scrollHeight>e.clientHeight');box.evaluate('e=>e.scrollTop=e.scrollHeight');assert box.evaluate('e=>e.scrollTop>0&&e.scrollTop+e.clientHeight>=e.scrollHeight-2');box.evaluate('e=>e.scrollTop=0');expect(d).to_contain_text('Copies, downloads and backups may remain');hit(d.get_by_role('button',name='Delete for everyone'));scope=d.locator('#moot-delete-action-scope');expect(scope).to_be_visible();expect(scope).to_contain_text('Direct message with Café '+str(w));bounds=scope.bounding_box();assert bounds and bounds['y']>=0 and bounds['y']+bounds['height']<=330,bounds;hit(d.get_by_role('button',name='Cancel'));p.screenshot(path=str(a.out/f'review-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});expect(scope).to_be_hidden();p.screenshot(path=str(a.out/f'review-{w}.png'));assert writes==before;close(d);assert not exact(reader,target)['deleted_at'];expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_contain_text('Unrelated reply anchor');report('ordinary 330 exact named DM and same-looking contact comparison tag, complete Unicode preview, 44px controls, Cancel no write and unrelated reply/draft intact',width=w)
    d=open_review(target);changed='Edited in another session '+str(w)+' 🪴';assert req(reader,'PATCH','/messages/'+str(target),{'text':changed})[0]==200;prior=len(post_deletes());delete(d);expect(d.get_by_role('status')).to_contain_text('message or audience changed');expect(d.locator('.moot-delete-text')).to_have_text(changed);assert exact(peer,target)['text']==changed and not exact(peer,target)['deleted_at'] and len(post_deletes())==prior+1;first_post=post_deletes()[-1];delete(d);expect(d).to_be_hidden();assert exact(peer,target)['deleted_at'] and target not in saved_ids(reader) and target not in saved_ids(peer);second_post=post_deletes()[-1];assert second_post[0]==first_post[0] and second_post[1]['expected_revision']!=first_post[1]['expected_revision'];assert len(post_deletes())==prior+2;expect(msg(target)).to_have_count(0);expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_contain_text('Unrelated reply anchor');assert all(method!='DELETE' for _,_,method in writes);report('actual externally edited source survives stale confirm; exact updated preview and second deliberate tap only, saved refs removed, draft/reply unchanged',width=w)
    # Genuine lost response after native attachment commit, exact tombstone read only.
    d=open_review(lost_id);expect(d).to_contain_text('Plain fixture '+str(w)+'.txt');expect(d).to_contain_text('File caption '+str(w));expect(d).to_contain_text('stored attachment');expect(d).to_contain_text('shared Pinned messages');lost=[];num=len(post_deletes());read_before=len(reads)
    def lose(route):
     if not lost:
      actual=route.fetch();assert actual.status==200 and actual.json()['state']=='deleted';lost.append(actual.json());route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/messages/'+str(lost_id)+'/delete-confirmed?*',lose);delete(d);expect(d).to_be_hidden();expect(p.locator('#toast-root .toast').filter(has_text='Message is deleted (checked).').last).to_be_visible();p.unroute('**/api/v1/messages/'+str(lost_id)+'/delete-confirmed?*',lose);assert len(lost)==1 and len(post_deletes())==num+1 and sum(path.endswith('/delete-preview') for path,_ in reads[read_before:])==2;assert download(peer,conv,lost_id)[0]==404 and lost_id not in saved_ids(reader) and lost_id not in saved_ids(peer) and lost_id not in [m['id'] for m in history(reader,conv,pinned=1)];assert preview(reader,lost_id,conv)[1]=={'viewer_id':rid,'conversation':conv,'id':lost_id,'state':'deleted'};expect(msg(lost_id)).to_have_count(0);expect(p.locator('#moot-compose-text')).to_have_value(draft);report('actual commit/lost DELETE-confirmed response recovered by two exact GET tombstone checks only, stored attachment unavailable, saved/shared pin references gone, no duplicate write',width=w)
    # Failed before dispatch and subsequent exact read unavailable: still present,
    # no false success, explicit check before any new deliberate confirm.
    d=open_review(uncertain);dropped=[];blocked=[];num=len(post_deletes())
    def drop(route):dropped.append(1);route.abort('failed')
    def block_read(route):
     if not blocked:blocked.append(1);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/messages/'+str(uncertain)+'/delete-confirmed?*',drop);p.route('**/api/v1/messages/'+str(uncertain)+'/delete-preview?*',block_read);delete(d);expect(d.get_by_role('status')).to_contain_text('Deletion is unconfirmed');expect(d.get_by_role('button',name='Check again')).to_be_visible();expect(d.get_by_role('button',name='Delete for everyone')).to_be_hidden();assert not exact(reader,uncertain)['deleted_at'] and len(dropped)==1 and len(blocked)==1 and len(post_deletes())==num+1;p.unroute('**/api/v1/messages/'+str(uncertain)+'/delete-confirmed?*',drop);p.unroute('**/api/v1/messages/'+str(uncertain)+'/delete-preview?*',block_read);d.get_by_role('button',name='Check again').tap();expect(d.get_by_role('status')).to_contain_text('message is still present');assert len(post_deletes())==num+1;delete(d);expect(d).to_be_hidden();assert exact(reader,uncertain)['deleted_at'] and len(post_deletes())==num+2;report('request lost before commit and verification unavailable never inferred delete, Check again GET-only proves present, new deliberate confirm only',width=w)
    d=open_review(pollid);expect(d).to_contain_text('Poll');expect(d).to_contain_text('Deliberate poll question');expect(d).to_contain_text('First option');expect(d).to_contain_text('Second option');delete(d);expect(d).to_be_hidden();assert exact(reader,pollid)['deleted_at'] and req(peer,'POST','/messages/'+str(pollid)+'/vote',{'option':0})[0]>=400;report('ordinary poll review shows full question/options and removal consequence; deleted poll cannot receive votes',width=w)
    back();openchat(group,gm);d=open_review(gm);expect(d).to_contain_text('Group · Shared review '+str(w));expect(d).to_contain_text('Deleting as moderator');expect(d).to_contain_text('3 member');req(reader,'POST','/chat-groups/'+group+'/members',{'member_ids':[mid(other)]});delete(d);expect(d.get_by_role('status')).to_contain_text('message or audience changed');expect(d).to_contain_text('4 member');assert not exact(peer,gm)['deleted_at'];assert preview(s.owner,gm,group)[0]==403;delete(d);expect(d).to_be_hidden();assert exact(peer,gm)['deleted_at'];back();openchat(channel,cm);d=open_review(cm);expect(d).to_contain_text('Channel · Bulletin '+str(w));expect(d).to_contain_text('3 member');assert preview(peer,cm,channel)[0]==403;delete(d);expect(d).to_be_hidden();assert exact(peer,cm)['deleted_at'];back();report('creator moderator group audience changes reject old token and require current explicit review; room owner not implicit group admin, channel subscriber cannot delete, creator channel works',width=w)
    # Held real initially authorized source review then current group revocation.
    openchat(rev_group,rev_msg);held=[]
    def hold_preview(route):
     if not held:actual=route.fetch();assert actual.status==200 and actual.json()['state']=='present';held.append((route,actual))
     else:route.continue_()
    p.route('**/api/v1/messages/'+str(rev_msg)+'/delete-preview?*',hold_preview);d=open_review(rev_msg,False)
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held;num=len(post_deletes());s.owner_api('DELETE','/chat-groups/'+rev_group+'/members/'+rid);release(held);p.unroute('**/api/v1/messages/'+str(rev_msg)+'/delete-preview?*',hold_preview)
    for _ in range(70):
     if not d.count() or 'Could not verify' in d.get_by_role('status').inner_text():break
     p.wait_for_timeout(100)
    if d.count():expect(d.get_by_role('button',name='Delete for everyone')).to_be_hidden();expect(d.get_by_role('status')).to_contain_text('Could not verify');close(d)
    assert len(post_deletes())==num and not s.owner_api('GET','/messages/'+str(rev_msg))['message']['deleted_at'] and preview(reader,rev_msg,rev_group)[0] in (403,404);report('held authorized deletion preview then actual group revoke: no stale confirm, no write, retained original current owner',width=w)
    # Re-open original authorized direct thread and its independent draft.
    if p.get_by_role('button',name='Back to Chats').count() and p.get_by_role('button',name='Back to Chats').is_visible():back()
    openchat(conv,anchor);expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_contain_text('Unrelated reply anchor')
    # Native scope mismatch uniform, role recheck, no hidden row/extra fields.
    assert preview(reader,hidden,conv)==preview(reader,9007199254740991,conv) and preview(reader,hidden,conv)[0]==404;assert preview(reader,hg,hidden_group)[0] in (403,404);assert preview(peer,roomid,'room')[0]==200 and preview(reader,roomid,'room')[0]==403
    r=preview(s.owner,roomid,'room')[1];assert r['authority']=='moderator' and r['audience']['kind']=='room';extra=person('new audience '+str(w));assert confirm(s.owner,roomid,'room',r)[0]==409 and not exact(peer,roomid)['deleted_at'];fresh=preview(s.owner,roomid,'room')[1];assert fresh['revision']!=r['revision'] and fresh['audience']['member_count']==r['audience']['member_count']+1
    assert req(s.owner,'POST','/messages/'+str(roomid)+'/delete-confirmed',{'conversation':'room','expected_revision':fresh['revision'],'viewer_id':rid})[0]==400;assert confirm(s.owner,roomid,'room',fresh)[0]==200 and exact(peer,roomid)['deleted_at'];report('native exact room audience/role checked transactionally, membership drift rejects, hidden/foreign/missing ID uniform, spoof field rejected',width=w)
    # Ordinary actual room moderator UI and no implicit owner override in a
    # private group or subscribed channel, separate from the native checks.
    gm2=send(peer,group,'Group retained for noncreator owner');cm2=send(reader,channel,'Channel retained for subscriber');room_ui=send(peer,'room','Room moderator reviewed '+str(w));reader_page=p;p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/');login(s.owner);openchat(group,gm2);assert menu(gm2).get_by_role('button',name='Delete',exact=True).count()==0;back();openchat(channel,cm2);assert menu(cm2).get_by_role('button',name='Delete',exact=True).count()==0;back();openchat('room',room_ui);d=open_review(room_ui);expect(d).to_contain_text('Room chat · Deletion fixture');expect(d).to_contain_text('Deleting as moderator');expect(d).to_contain_text('Room moderator reviewed '+str(w));p.screenshot(path=str(a.out/f'room-review-{w}.png'));delete(d);expect(d).to_be_hidden();assert exact(peer,room_ui)['deleted_at'] and not exact(peer,gm2)['deleted_at'] and not exact(reader,cm2)['deleted_at'];p.close();p=reader_page;report('actual ordinary room moderator review names workspace and author; noncreator owner in group/channel has no Delete affordance',width=w)
    # Actual fault after tombstone begins but before stored attachment reclaim.
    failure_id,fb=attachment(reader,conv,'Atomic rollback '+str(w)+'.txt','Atomic caption');assert saved(reader,conv,failure_id)==200;fprev=preview(reader,failure_id,conv)[1]
    with sqlite3.connect(s.data/'openmoot.db') as db:db.execute("CREATE TRIGGER test_delete_reclaim_failure BEFORE DELETE ON chat_attachments WHEN OLD.message_id="+str(failure_id)+" BEGIN SELECT RAISE(ABORT,'synthetic reclaim failure'); END");db.commit()
    assert confirm(reader,failure_id,conv,fprev)[0]>=400 and not exact(reader,failure_id)['deleted_at'] and failure_id in saved_ids(reader) and download(peer,conv,failure_id)[0]==200
    with sqlite3.connect(s.data/'openmoot.db') as db:db.execute('DROP TRIGGER test_delete_reclaim_failure');db.commit()
    assert confirm(reader,failure_id,conv,fprev)[0]==200 and download(peer,conv,failure_id)[0]==404 and failure_id not in saved_ids(reader);assert confirm(reader,failure_id,conv,fprev)[1]['already'] is True;report('native injected attachment reclaim failure rolls back tombstone/saved trigger/bytes atomically; explicit same revision succeeds once and repeat only already-deleted state',width=w)
    if w==390:
     # A held positive tombstone GET is not sufficient after current group
     # access is revoked. The second exact read must deny or the modal closes.
     back();openchat(rev2,rev2id);expect(p.locator('#toast-root .toast').filter(has_text='Message is deleted (checked).')).to_have_count(0,timeout=10000);d=open_review(rev2id);held=[]
     def hold_tombstone(route):
      if not held:actual=route.fetch();assert actual.status==200 and actual.json()['state']=='deleted';held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/messages/'+str(rev2id)+'/delete-preview?*',hold_tombstone);num=len(post_deletes());delete(d)
     for _ in range(70):
      if held:break
      p.wait_for_timeout(100)
     assert held and len(post_deletes())==num+1;s.owner_api('DELETE','/chat-groups/'+rev2+'/members/'+rid);release(held);p.unroute('**/api/v1/messages/'+str(rev2id)+'/delete-preview?*',hold_tombstone)
     for _ in range(70):
      if not d.count() or 'Deletion is unconfirmed' in d.get_by_role('status').inner_text():break
      p.wait_for_timeout(100)
     if d.count():expect(d.get_by_role('button',name='Delete for everyone')).to_be_hidden();expect(d.get_by_role('status')).to_contain_text('Deletion is unconfirmed');close(d)
     assert not p.locator('#toast-root .toast').filter(has_text='Message is deleted (checked).').count() and preview(reader,rev2id,rev2)[0] in (403,404) and s.owner_api('GET','/messages/'+str(rev2id))['message']['deleted_at'];assert len(post_deletes())==num+1
     if p.get_by_role('button',name='Back to Chats').count() and p.get_by_role('button',name='Back to Chats').is_visible():back()
     openchat(conv,anchor);expect(p.locator('#moot-compose-text')).to_have_value(draft);report('held committed exact tombstone then current group revoke never announces stale success or resends, owner current tombstone positive and original other draft retained',width=w)
     # Actual account switch while a committed POST response is held. Do not
     # reveal the previous receipt in the new account even after late response.
     acct=send(reader,conv,'Account switch delete');expect(msg(acct)).to_be_visible(timeout=25000);d=open_review(acct);held=[]
     def hold_post(route):
      if not held:actual=route.fetch();assert actual.status==200 and actual.json()['state']=='deleted';held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/messages/'+str(acct)+'/delete-confirmed?*',hold_post);delete(d)
     for _ in range(70):
      if held:break
      p.wait_for_timeout(100)
     assert held;close(d);back();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();login(other);release(held);p.unroute('**/api/v1/messages/'+str(acct)+'/delete-confirmed?*',hold_post);assert not p.get_by_role('dialog',name='Delete message').count() and not p.locator('#toast-root .toast').filter(has_text='Message is deleted (checked).').count();assert preview(other,acct,conv)[0] in (403,404) and preview(reader,acct,conv)[1]['state']=='deleted';report('same-tab account switch during held committed delete: old receipt cannot announce or expose to new viewer',width=w)
    assert not outside and not errors,(outside,errors);p.close()
    if a.previous:
     old_edit=send(reader,conv,'Old writer edit original');old_delete,old_body=attachment(reader,conv,'Old writer delete.txt','Old writer caption');assert saved(reader,conv,old_delete)==200 and saved(peer,conv,old_delete)==200;before_edit=preview(reader,old_edit,conv)[1];before_delete=preview(reader,old_delete,conv)[1]
     s.stop();s.binary=a.previous;s.start();assert preview(reader,old_edit,conv)[0]==404;assert req(reader,'PATCH','/messages/'+str(old_edit),{'text':'Changed by prior writer'})[0]==200;st,res=req(reader,'DELETE','/messages/'+str(old_delete));assert st==200 and res=={'ok':True,'id':old_delete};assert req(reader,'DELETE','/messages/'+str(old_delete))[1]=={'ok':True,'already':True,'id':old_delete};s.stop()
     with sqlite3.connect(s.data/'openmoot.db') as db:assert not db.execute('PRAGMA foreign_key_check').fetchall();assert db.execute('SELECT count(*) FROM personal_saved_messages WHERE message_id=?',(old_delete,)).fetchone()[0]==0;assert db.execute('SELECT count(*) FROM chat_attachments WHERE message_id=?',(old_delete,)).fetchone()[0]==0;assert not db.execute("SELECT 1 FROM sqlite_schema WHERE name LIKE '%delete_review%' OR name LIKE '%message_deletion%'").fetchall()
     s.binary=a.binary;s.start();assert confirm(reader,old_edit,conv,before_edit)[0]==409 and exact(reader,old_edit)['text']=='Changed by prior writer' and not exact(reader,old_edit)['deleted_at'];assert preview(reader,old_delete,conv)[1]['state']=='deleted' and confirm(reader,old_delete,conv,before_delete)[1]['already'] is True;report('actual immediate previous writer same DB original DELETE JSON/reclaim/saved lifecycle unchanged, prior edit invalidates new token, exact tombstone read only, no schema added',width=w)
   # Historical ordinary saved entry, unrelated 65 unseen messages stay unread.
   hr=person('Historical delete reader');hp=person('Historical source');hc=dm(hr,hp);early=send(hr,hc,'Old own exact delete anchor');later=[send(hp,hc,'Hidden unread '+str(n)) for n in range(65)];assert saved(hr,hc,early)==200
   def unread():return next(x['unread'] for x in req(hr,'GET','/conversations',limit=100)[1]['items'] if x['id']==hc)
   assert unread()==65;p=b.new_page(viewport={'width':390,'height':820},is_mobile=True,has_touch=True,color_scheme='dark',service_workers='block');p.set_default_timeout(25000);writes=[];reads=[];outside=[];errors=[];p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/');login(hr);p.get_by_role('button',name='Settings and account').tap();p.get_by_role('dialog',name='Account').get_by_role('button',name='Saved messages',exact=True).tap();sd=p.get_by_role('dialog',name='Saved messages');sd.locator(f'[data-saved-id="{early}"] button[data-saved-open]').tap();expect(msg(early)).to_be_visible();expect(p.get_by_role('button',name='Back to saved messages',exact=True)).to_be_visible();before=list(writes);rh=len(reads);p.locator('#moot-compose-text').fill('Historical retained draft');d=open_review(early);delete(d);expect(d).to_be_hidden();assert unread()==65 and exact(hr,early)['deleted_at'] and early not in saved_ids(hr) and not any(method=='POST' and path.endswith('/conversations/read') for path,_,method in writes[len(before):]);assert not any(path=='/api/v1/messages' for path,_ in reads[rh:]);expect(p.locator('#moot-compose-text')).to_have_value('Historical retained draft');p.get_by_role('button',name='Back to saved messages',exact=True).tap();sd=p.get_by_role('dialog',name='Saved messages');expect(sd.locator(f'[data-saved-id="{early}"]')).to_have_count(0);assert unread()==65;assert not outside and not errors;p.close();report('historical saved entry exact confirmed own deletion leaves actual65 hidden unread, no hidden history/ACK, draft retained and deleted saved ref absent')
   b.close();s.stop()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
