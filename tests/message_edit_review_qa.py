#!/usr/bin/env python3
"""Actual ordinary edit preserves full Unicode, exact revision and newer draft."""
import argparse,base64,json,sqlite3,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 pattern='தமிழ் العربية 🪴𐐷';desired='\ufeff'+(pattern*1000)[:7998]+'終';assert len(desired)==8000 and len(desired.encode('utf-16-le'))//2>8000
 wire='\u0085 '+desired+'\u00a0\n'
 with tempfile.TemporaryDirectory(prefix='public-edit-review-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Edit fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close();owner_id=s.owner_api('GET','/state')['viewer']['id']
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
   def preview(who,id,conv):return req(who,'GET','/messages/'+str(id)+'/edit-preview',conversation=conv)
   def confirm(who,id,conv,review,text):return req(who,'POST','/messages/'+str(id)+'/edit-confirmed',{'conversation':conv,'expected_revision':review['revision'],'text':text})
   def history(who,conv):return req(who,'GET','/messages',conversation=conv,limit=100)[1]['messages']
   def download(who,conv,id):return s.request('GET','/api/v1/chat-attachments/'+str(id)+'/download?'+urlencode({'room':s.owner['room_code'],'conversation':conv}),key=who['api_key'])
   def release(held,abort=False):
    try:
     if abort:held[0][0].abort('failed')
     else:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));peer=person('Café '+str(w));ambig=person('Cafe\u0301 '+str(w));other=person('Another '+str(w));creator=person('Group creator '+str(w));rid=mid(reader);conv=dm(reader,peer);foreign=dm(peer,other);hidden=send(peer,foreign,'Hidden decoy');anchor=send(peer,conv,'Unrelated reply anchor '+str(w));target=send(reader,conv,'Original Unicode target');stale=send(reader,conv,'Original stale target');pending=send(reader,conv,'Original in-flight target');later=send(reader,conv,'Original later-write target');uncertain=send(reader,conv,'Uncertain save');gone=send(reader,conv,'Original to be deleted');acct=send(reader,conv,'Original account switch target');
    filebody={'conversation':conv,'name':'Fixture '+str(w)+'.txt','data_base64':base64.b64encode(b'authorized fixture bytes').decode(),'client_message_id':uuid.uuid4().hex};st,r=req(reader,'POST','/chat-attachments',filebody);assert st==200;fileid=r['message']['id'];filemeta=r['message']['attachment'];pollid=send(reader,conv,'Original question',poll={'question':'Original question','options':['First','Second']});assert req(peer,'POST','/messages/'+str(pollid)+'/vote',{'option':0})[0]==200;roomid=send(peer,'room','Other author room text')
    group=req(reader,'POST','/chat-groups',{'kind':'group','title':'Shared review '+str(w),'member_ids':[mid(peer),owner_id]})[1]['group']['id'];gm=send(reader,group,'Group own text '+str(w));channel=req(reader,'POST','/chat-groups',{'kind':'channel','title':'Bulletin '+str(w),'member_ids':[mid(peer),owner_id]})[1]['group']['id'];cm=send(reader,channel,'Channel original '+str(w));rev_group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Revoked review '+str(w),'member_ids':[rid]})['group']['id'];rev_msg=send(reader,rev_group,'Own message to retain after revoke');rogroup=req(creator,'POST','/chat-groups',{'kind':'group','title':'Read-only later '+str(w),'member_ids':[rid]})[1]['group']['id'];romsg=send(reader,rogroup,'Own text in soon archived group');hidden_group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Hidden '+str(w),'member_ids':[mid(other)]})['group']['id'];hg=send(other,hidden_group,'Hidden group text')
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
     if not m.locator('.moot-message-menu').evaluate('e=>e.open'):(m.locator('.msg-text') if m.locator('.msg-text').count() else m.locator('.moot-file-info')).tap()
     return m.locator('.moot-message-menu')
    def open_edit(id,caption=False,wait=True):
     menu(id).get_by_role('button',name='Edit caption' if caption else 'Edit',exact=True).tap();d=p.get_by_role('dialog',name='Edit caption' if caption else 'Edit message');expect(d).to_be_visible();field=d.locator('#moot-edit-text')
     if wait:expect(field).to_be_enabled();expect(d.locator('#moot-edit-audience')).to_be_visible()
     return d,field
    def save(d):d.get_by_role('button',name='Save changes',exact=True).tap()
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def post_edits():return [(path,body) for path,body,method in writes if method=='POST' and path.endswith('/edit-confirmed')]
    def hit(c):
     c.scroll_into_view_if_needed();box=c.bounding_box();assert box and box['height']>=44 and box['width']>=44 and c.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}'),box
    def replace_by_user(field,text):field.fill('');field.focus();p.keyboard.insert_text(text);assert field.input_value()==text
    login(reader);openchat(conv,pollid);menu(anchor).get_by_role('button',name='Reply',exact=True).tap();draft='Unrelated composer draft '+str(w);p.locator('#moot-compose-text').fill(draft);expect(p.locator('#moot-reply')).to_contain_text('Unrelated reply anchor');before=list(writes);d,field=open_edit(target);assert not field.get_attribute('maxlength');expect(d).to_contain_text('Direct message with Café '+str(w));assert mid(peer) not in d.inner_text() and mid(ambig) not in d.inner_text();
    replace_by_user(field,desired+'X');expect(d.locator('#moot-edit-count')).to_have_text('8,001 / 8,000 characters');expect(d.locator('#moot-edit-error')).to_contain_text('all your text is still here');expect(d.get_by_role('button',name='Save changes')).to_be_disabled();assert writes==before
    replace_by_user(field,wire);expect(d.locator('#moot-edit-count')).to_have_text('8,000 / 8,000 characters');expect(d.get_by_role('button',name='Save changes')).to_be_enabled();p.set_viewport_size({'width':w,'height':330});hit(d.get_by_role('button',name='Save changes'));scope=d.locator('#moot-edit-action-scope');expect(scope).to_contain_text('Direct message with Café '+str(w));assert scope.evaluate('e=>{const r=e.getBoundingClientRect(),m=e.closest(\".modal\").getBoundingClientRect();return r.top>=Math.max(0,m.top)-1&&r.bottom<=Math.min(innerHeight,m.bottom)+1}');p.screenshot(path=str(a.out/f'edit-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});save(d);expect(d).to_be_hidden();assert exact(peer,target)['text']==desired and len(exact(peer,target)['text'])==8000;assert post_edits()[-1][1]['text']==wire;expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_contain_text('Unrelated reply anchor');d,field=open_edit(target);assert field.input_value()==desired;expect(d.get_by_role('button',name='Save changes')).to_be_disabled();close(d);report('real keyboard insert exact 8001 mixed Unicode retained unsendable; valid8000 with Rust outer trim and FEFF preserved, short44px Save, native exact and reopened complete; other composer draft/reply untouched',width=w)
    # Another same-author session changes the actual source after review.
    d,field=open_edit(stale);field.fill('My local edit survives '+str(w));assert req(reader,'PATCH','/messages/'+str(stale),{'text':'Changed in another session'})[0]==200;num=len(post_edits());save(d);expect(d.locator('#moot-edit-conflict')).to_be_visible();expect(d.locator('#moot-edit-current')).to_have_text('Changed in another session');expect(field).to_have_value('My local edit survives '+str(w));expect(d.get_by_role('button',name='Save changes')).to_be_disabled();assert exact(peer,stale)['text']=='Changed in another session' and len(post_edits())==num+1
    assert req(reader,'PATCH','/messages/'+str(stale),{'text':'Changed again during review'})[0]==200;d.get_by_role('button',name='Keep my edit').tap();expect(d.locator('#moot-edit-current')).to_have_text('Changed again during review');expect(d.get_by_role('button',name='Save changes')).to_be_disabled();assert len(post_edits())==num+1;d.get_by_role('button',name='Keep my edit').tap();expect(d.locator('#moot-edit-conflict')).to_be_hidden();expect(field).to_have_value('My local edit survives '+str(w));expect(d.get_by_role('button',name='Save changes')).to_be_enabled();save(d);expect(d).to_be_hidden();assert exact(peer,stale)['text']=='My local edit survives '+str(w) and len(post_edits())==num+2;report('actual independent stale edit and changed again during review cannot overwrite until fresh explicit current review then deliberate Save; complete local text retained',width=w)
    # Commit genuinely occurs, but earlier held response is lost. A newer
    # typed edit must not be discarded or resubmitted by receipt recovery.
    d,field=open_edit(pending);field.fill('Earlier attempted edit '+str(w));held=[];num=len(post_edits());recovery_gets=[]
    def track_recovery(route):
     recovery_gets.append(route.request.method);route.continue_()
    p.route('**/api/v1/messages/'+str(pending)+'/edit-preview?*',track_recovery)
    def hold_edit(route):
     if not held:actual=route.fetch();assert actual.status==200;held.append((route,actual))
     else:route.continue_()
    p.route('**/api/v1/messages/'+str(pending)+'/edit-confirmed?*',hold_edit);save(d)
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held and exact(peer,pending)['text']=='Earlier attempted edit '+str(w);expect(field).to_be_editable();field.fill('Newer local edit after dispatch '+str(w));release(held,abort=True);p.unroute('**/api/v1/messages/'+str(pending)+'/edit-confirmed?*',hold_edit);expect(d.get_by_role('status').filter(has_text='newer text is kept')).to_be_visible();expect(field).to_have_value('Newer local edit after dispatch '+str(w));assert len(post_edits())==num+1 and recovery_gets==['GET','GET'],(num+1,len(post_edits()),recovery_gets);p.unroute('**/api/v1/messages/'+str(pending)+'/edit-preview?*',track_recovery);expect(d.get_by_role('button',name='Save changes')).to_be_enabled();save(d);expect(d).to_be_hidden();assert len(post_edits())==num+2 and exact(peer,pending)['text']=='Newer local edit after dispatch '+str(w);expect(p.locator('#moot-compose-text')).to_have_value(draft);report('actual lost successful edit response verified only by exact GET, newer typed local edit stays open, second explicit Save changes only latest revision',width=w)
    # A true committed edit then another native edit, before lost response
    # recovery. Current state differs and must not be inferred as success.
    d,field=open_edit(later);field.fill('First attempted later edit');held=[];num=len(post_edits());p.route('**/api/v1/messages/'+str(later)+'/edit-confirmed?*',hold_edit);save(d)
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held;field.fill('Newer local draft awaiting review');assert req(reader,'PATCH','/messages/'+str(later),{'text':'Another native edit after commit'})[0]==200;release(held,abort=True);p.unroute('**/api/v1/messages/'+str(later)+'/edit-confirmed?*',hold_edit);expect(d.locator('#moot-edit-current')).to_have_text('Another native edit after commit');expect(field).to_have_value('Newer local draft awaiting review');expect(d.get_by_role('button',name='Save changes')).to_be_disabled();assert len(post_edits())==num+1 and exact(peer,later)['text']=='Another native edit after commit';close(d);d,field=open_edit(later);expect(field).to_have_value('Newer local draft awaiting review');expect(d.locator('#moot-edit-current')).to_have_text('Another native edit after commit');d.get_by_role('button',name='Use current text').tap();expect(d.locator('#moot-edit-conflict')).to_be_hidden();expect(field).to_have_value('Another native edit after commit');expect(d.get_by_role('button',name='Save changes')).to_be_disabled();assert len(post_edits())==num+1;close(d);report('commit followed by different native edit never inferred current success; newer local draft survives dialog close/reopen, explicit Use current discards edit without write',width=w)
    d,field=open_edit(uncertain);field.fill('Unconfirmed retained draft');dropped=[];blocked=[];num=len(post_edits())
    def drop(route):dropped.append(1);route.abort('failed')
    def block_read(route):
     if not blocked:blocked.append(1);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/messages/'+str(uncertain)+'/edit-confirmed?*',drop);p.route('**/api/v1/messages/'+str(uncertain)+'/edit-preview?*',block_read);save(d);expect(d.get_by_role('status').filter(has_text='Save is not confirmed')).to_be_visible();expect(field).to_have_value('Unconfirmed retained draft');expect(d.get_by_role('button',name='Save changes')).to_be_disabled();assert exact(reader,uncertain)['text']=='Uncertain save' and len(post_edits())==num+1;p.unroute('**/api/v1/messages/'+str(uncertain)+'/edit-confirmed?*',drop);p.unroute('**/api/v1/messages/'+str(uncertain)+'/edit-preview?*',block_read);d.get_by_role('button',name='Check current message').tap();expect(d.get_by_role('status').filter(has_text='current message is unchanged')).to_be_visible();assert len(post_edits())==num+1;save(d);expect(d).to_be_hidden();assert exact(peer,uncertain)['text']=='Unconfirmed retained draft' and len(post_edits())==num+2;report('unavailable exact recovery retains draft and blocks save; explicit current GET proves unchanged, only manual next save writes',width=w)
    # Verified existing attachment caption only. Empty uses original native
    # placeholder internally, never exposes it as editable caption or deletes bytes.
    d,field=open_edit(fileid,True);expect(d).to_contain_text('File: Fixture '+str(w)+'.txt');expect(field).to_have_value('');expect(d.get_by_role('button',name='Save changes')).to_be_disabled();field.fill('Attachment: Fixture '+str(w)+'.txt');expect(d.locator('#moot-edit-error')).to_contain_text('empty caption');expect(d.get_by_role('button',name='Save changes')).to_be_disabled();field.fill('Caption changed 🪴 '+str(w));save(d);expect(d).to_be_hidden();assert exact(peer,fileid)['text']=='Caption changed 🪴 '+str(w) and exact(peer,fileid)['attachment']==filemeta and download(peer,conv,fileid)==(200,b'authorized fixture bytes');d,field=open_edit(fileid,True);expect(field).to_have_value('Caption changed 🪴 '+str(w));field.fill('');expect(d.get_by_role('button',name='Save changes')).to_be_enabled();save(d);expect(d).to_be_hidden();assert exact(peer,fileid)['text']=='Attachment: Fixture '+str(w)+'.txt' and exact(peer,fileid)['attachment']==filemeta and download(peer,conv,fileid)==(200,b'authorized fixture bytes');assert req(reader,'POST','/chat-attachments',filebody)[1]['message']['id']==fileid;d,field=open_edit(fileid,True);expect(field).to_have_value('');close(d)
    m=menu(pollid);assert m.get_by_role('button',name='Edit',exact=True).count()==0;poll=preview(reader,pollid,conv)[1];assert poll['editable'] is False and 'poll question' in poll['reason'] and poll['message']['poll']['question']=='Original question';assert req(reader,'POST','/messages/'+str(pollid)+'/edit-confirmed',{'conversation':conv,'expected_revision':'0'*64,'text':'Set new question'})[0]==403;assert exact(reader,pollid)['poll']['options'][0]['votes']==1;report('ordinary verified file-only caption blank, add/clear uses send-time sentinel without exposing it or changing bytes/name/receipt; reserved sentinel blocked; poll question/options/votes not editable',width=w)
    d,field=open_edit(gone);field.fill('Draft before deleted source');assert req(reader,'DELETE','/messages/'+str(gone))[0]==200;num=len(post_edits());save(d);expect(d.get_by_role('status').filter(has_text='original message is deleted')).to_be_visible();expect(field).to_have_value('Draft before deleted source');expect(d.get_by_role('button',name='Copy edit text')).to_be_visible();expect(d.get_by_role('button',name='Save changes')).to_be_disabled();assert len(post_edits())==num+1 and exact(reader,gone)['deleted_at'];close(d);report('source deleted while edit open: exact tombstone, local text kept copyable, no re-create or retry',width=w)
    back();openchat(group,gm);d,field=open_edit(gm);expect(d).to_contain_text('Group · Shared review '+str(w));field.fill('Reviewed group edit');assert req(reader,'POST','/chat-groups/'+group+'/members',{'member_ids':[mid(other)]})[0]==200;save(d);expect(d.locator('#moot-edit-conflict')).to_be_visible();expect(d.locator('#moot-edit-audience')).to_contain_text('4 member');assert exact(peer,gm)['text']=='Group own text '+str(w);d.get_by_role('button',name='Keep my edit').tap();expect(d.get_by_role('button',name='Save changes')).to_be_enabled();save(d);expect(d).to_be_hidden();assert exact(other,gm)['text']=='Reviewed group edit';back();openchat(channel,cm);d,field=open_edit(cm);expect(d).to_contain_text('Channel · Bulletin '+str(w));field.fill('Channel updated '+str(w));save(d);expect(d).to_be_hidden();assert exact(peer,cm)['text']=='Channel updated '+str(w) and preview(peer,cm,channel)[0]==403;back();report('ordinary exact group audience change requires re-review, channel creator own text works, subscribers cannot edit another message',width=w)
    openchat(rogroup,romsg);d,field=open_edit(romsg);field.fill('Draft after group archived');s.owner_api('DELETE','/members/'+mid(creator));save(d);expect(d.get_by_role('status').filter(has_text='read-only')).to_be_visible();expect(field).to_have_value('Draft after group archived');expect(d.get_by_role('button',name='Save changes')).to_be_disabled();assert exact(reader,romsg)['text']=='Own text in soon archived group';close(d);back();report('current group posting permission revoked while editing: own text unchanged, retained draft copyable, no edit permission escalation',width=w)
    openchat(rev_group,rev_msg);held=[]
    def hold_preview(route):
     if not held:actual=route.fetch();assert actual.status==200 and actual.json()['editable'];held.append((route,actual))
     else:route.continue_()
    p.route('**/api/v1/messages/'+str(rev_msg)+'/edit-preview?*',hold_preview);d,field=open_edit(rev_msg,wait=False)
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held;num=len(post_edits());s.owner_api('DELETE','/chat-groups/'+rev_group+'/members/'+rid);release(held);p.unroute('**/api/v1/messages/'+str(rev_msg)+'/edit-preview?*',hold_preview)
    for _ in range(70):
     if not d.count() or 'Could not check the current message' in d.locator('#moot-edit-status').inner_text():break
     p.wait_for_timeout(100)
    if d.count():expect(d.get_by_role('button',name='Save changes')).to_be_disabled();expect(d.locator('#moot-edit-status')).to_contain_text('Could not check');close(d)
    assert len(post_edits())==num and s.owner_api('GET','/messages/'+str(rev_msg))['message']['text']=='Own message to retain after revoke';assert preview(reader,rev_msg,rev_group)[0] in (403,404);report('held authorized current source preview then actual group revoke cannot enable stale edit or write',width=w)
    # Ordinary directory revocation may auto-return while the dialog is
    # closing. Wait for the authoritative disappearance and Chats rather
    # than racing a Back button that can detach between observation/tap.
    expect(row(rev_group)).to_have_count(0,timeout=25000);expect(p.locator('.moot-chat-list')).to_be_visible(timeout=25000)
    openchat(conv,anchor);expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_contain_text('Unrelated reply anchor');
    # Exact native scope and atomic concurrent CAS, actual owner not allowed
    # to edit another author even as room moderator.
    assert preview(reader,hidden,conv)==preview(reader,9007199254740991,conv) and preview(reader,hidden,conv)[0]==404;assert preview(reader,hg,hidden_group)[0] in (403,404);assert preview(s.owner,roomid,'room')[0]==403;native_id=send(reader,conv,'Concurrent native source');rv=preview(reader,native_id,conv)[1]
    assert req(reader,'POST','/messages/'+str(native_id)+'/edit-confirmed',{'conversation':conv,'expected_revision':rv['revision'],'text':'Spoof','viewer_id':mid(other)})[0]==400
    with ThreadPoolExecutor(2) as pool:out=list(pool.map(lambda text:confirm(reader,native_id,conv,rv,text),['First competing edit','Second competing edit']))
    assert sorted(x[0] for x in out)==[200,409] and exact(peer,native_id)['text'] in ('First competing edit','Second competing edit');report('native exact canonical scope/own author, hidden/missing uniform, spoof rejected, competing confirmed writes one current version only',width=w)
    if w==390:
     # Held committed POST then explicit same-tab account switch. Old
     # unsaved draft and receipt must not reach different viewer.
     d,field=open_edit(acct);field.fill('Attempt before disconnect');held=[];p.route('**/api/v1/messages/'+str(acct)+'/edit-confirmed?*',hold_edit);save(d)
     for _ in range(70):
      if held:break
      p.wait_for_timeout(100)
     assert held;field.fill('Newer draft previous identity');close(d);back();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();disc=p.get_by_role('dialog');expect(disc).to_contain_text('Unsent drafts');p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();login(other);release(held);p.unroute('**/api/v1/messages/'+str(acct)+'/edit-confirmed?*',hold_edit);assert not p.get_by_role('dialog',name='Edit message').count() and 'Newer draft previous identity' not in p.locator('.moot-chat-list').inner_text();assert preview(other,acct,conv)[0] in (403,404) and exact(reader,acct)['text']=='Attempt before disconnect';report('actual account switch during held committed edit warns unsent drafts, old draft/current receipt never appears in new account',width=w)
    assert not outside and not errors,(outside,errors);p.close()
    if a.previous:
     old_id=send(reader,conv,'Prior writer original');old_r=preview(reader,old_id,conv)[1];s.stop();s.binary=a.previous;s.start();assert preview(reader,old_id,conv)[0]==404;st,res=req(reader,'PATCH','/messages/'+str(old_id),{'text':'Prior writer update'});assert st==200 and set(res)=={'message'} and res['message']['text']=='Prior writer update';s.stop()
     with sqlite3.connect(s.data/'openmoot.db') as db:assert not db.execute('PRAGMA foreign_key_check').fetchall();assert not db.execute("SELECT 1 FROM sqlite_schema WHERE name LIKE '%edit_review%' OR name LIKE '%message_editing%'").fetchall()
     s.binary=a.binary;s.start();assert confirm(reader,old_id,conv,old_r,'Stale candidate edit')[0]==409 and exact(reader,old_id)['text']=='Prior writer update';new_r=preview(reader,old_id,conv)[1];assert confirm(reader,old_id,conv,new_r,'Current candidate update')[0]==200 and exact(peer,old_id)['text']=='Current candidate update';report('actual immediate previous writer same DB original PATCH JSON unchanged; prior edit invalidates confirmed revision; no schema added',width=w)
   # Historical ordinary saved entry. Hidden messages remain unread and no
   # extra conversation history/ACK accompanies exact source editing.
   hr=person('Historical edit reader');hp=person('Historical source');hc=dm(hr,hp);early=send(hr,hc,'Old own exact edit anchor');[send(hp,hc,'Hidden unread '+str(n)) for n in range(65)];assert req(hr,'PATCH','/messages/'+str(early)+'/saved',{'conversation':hc,'saved':True})[0]==200
   def unread():return next(x['unread'] for x in req(hr,'GET','/conversations',limit=100)[1]['items'] if x['id']==hc)
   assert unread()==65;p=b.new_page(viewport={'width':390,'height':820},is_mobile=True,has_touch=True,color_scheme='dark',service_workers='block');p.set_default_timeout(25000);writes=[];reads=[];outside=[];errors=[];p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/');login(hr);p.get_by_role('button',name='Settings and account').tap();p.get_by_role('dialog',name='Account').get_by_role('button',name='Saved messages',exact=True).tap();sd=p.get_by_role('dialog',name='Saved messages');sd.locator(f'[data-saved-id="{early}"] button[data-saved-open]').tap();expect(msg(early)).to_be_visible();expect(p.get_by_role('button',name='Back to saved messages',exact=True)).to_be_visible();before=list(writes);rh=len(reads);p.locator('#moot-compose-text').fill('Historical retained draft');d,field=open_edit(early);field.fill('Historical edited text');save(d);expect(d).to_be_hidden();assert unread()==65 and exact(hr,early)['text']=='Historical edited text' and not any(method=='POST' and path.endswith('/conversations/read') for path,_,method in writes[len(before):]);assert not any(path=='/api/v1/messages' for path,_ in reads[rh:]);expect(p.locator('#moot-compose-text')).to_have_value('Historical retained draft');p.get_by_role('button',name='Back to saved messages',exact=True).tap();sd=p.get_by_role('dialog',name='Saved messages');expect(sd.locator(f'[data-saved-id="{early}"]')).to_contain_text('Historical edited text');assert unread()==65;assert not outside and not errors;p.close();report('historical saved entry exact confirmed edit leaves actual65 hidden unread, no hidden history/ACK, composer draft retained and saved reference shows current text')
   b.close();s.stop()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
