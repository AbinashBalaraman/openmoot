#!/usr/bin/env python3
"""Actual own server send receipt and truthful ordinary Message info; no recipient activity."""
import argparse,base64,json,tempfile,uuid
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-own-receipt-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   p=b.new_page(viewport={'width':390,'height':820});p.goto(s.origin+'/');p.get_by_label('Workspace name').fill('Message info fixture');p.get_by_label('Your name').fill('Fixture owner');p.get_by_label('Time zone').fill('America/New_York');p.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());p.get_by_role('button',name='Create workspace').click();expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());p.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def receipt(who,conv,cid):return req(who,'GET','/conversations/send-receipt',conversation=conv,client_message_id=cid)
   def history(who,conv):
    st,r=req(who,'GET','/messages',conversation=conv,limit=100);assert st==200;return r['messages']
   def send(who,conv,text,**extra):return req(who,'POST','/messages',{'conversation':conv,'text':text,**extra})
   def page(who,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();return p
   def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
   for w,scheme in ((320,'dark'),(390,'light')):
    sender,peer,other=[person(x+' '+str(w)) for x in ('Sender','Café','Cafe\u0301')];agent=person('Agent '+str(w),'agent')
    conv=dm(sender,peer);oc=dm(sender,other);ac=dm(sender,agent)
    quote=send(peer,conv,'Original peer message')[1]['message']['id'];send(other,oc,'Unrelated direct');send(agent,ac,'Agent direct intro')
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Info group '+str(w),'member_ids':[mid(sender),mid(peer)]})['group']['id']
    gcid='group-info-'+str(w);gmsg=send(sender,group,'Group own info',client_message_id=gcid)[1]['message']['id'];assert receipt(sender,group,gcid)[1]['message_id']==gmsg and receipt(peer,group,gcid)[1]['state']=='missing';amsg=send(sender,ac,'Own agent direct')[1]['message']['id']
    p=page(sender,w,scheme);writes=[];reads=[];outside=[];errors=[]
    def record(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
     if r.method=='GET' and u.path.startswith('/api/v1/'):reads.append((u.path,parse_qs(u.query)))
    p.on('request',record);p.on('pageerror',lambda _:errors.append(1));p.locator('button[data-conversation="'+conv+'"]').tap()
    field=p.locator('#moot-compose-text');status=p.locator('#moot-thread-status')
    def msg(id):return p.locator(f'[data-msg-id="{id}"]')
    def menu(id):
     m=msg(id);expect(m).to_be_visible()
     if not m.locator('.moot-message-menu').evaluate('e=>e.open'):m.locator('.msg-text').tap()
     return m.locator('.moot-message-menu')
    def info(id):
     menu(id).get_by_role('button',name='Message info',exact=True).tap();d=p.get_by_role('dialog',name='Message info');expect(d).to_be_visible();return d
    def posts():return [v for path,v in writes if path in ('/api/v1/messages','/api/v1/dm','/api/v1/chat-attachments')]
    def checkbtn():return p.get_by_role('button',name='Check send status',exact=True)
    expect(msg(quote)).to_be_visible();field.fill('Actual private ordinary send '+str(w));p.get_by_role('button',name='Send',exact=True).tap();expect(status).to_have_text('Saved on server');saved=history(sender,conv)[-1]['id'];first=posts()[-1];assert receipt(sender,conv,first['client_message_id'])[1]['message_id']==saved
    tick=msg(saved).locator('.moot-saved-mark');assert tick.get_attribute('aria-label')=='Saved on server' and 'not a delivery or read receipt' in tick.get_attribute('title')
    assert not menu(quote).get_by_role('button',name='Message info',exact=True).count()
    p.set_viewport_size({'width':w,'height':330});m=menu(saved);button=m.get_by_role('button',name='Message info',exact=True);button.scroll_into_view_if_needed();box=button.bounding_box();assert box and box['height']>=44 and box['width']>=44 and button.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');before=len(writes);rd=len(reads);button.tap();d=p.get_by_role('dialog',name='Message info');expect(d.get_by_role('status')).to_have_text('Saved on server (checked).');expect(d).to_contain_text('Direct message with '+peer['member']['name']);expect(d).to_contain_text('America/New_York');expect(d).to_contain_text('not proof of device delivery, reading, or an agent response');assert mid(peer) not in d.inner_text() and 'Actual private ordinary send' not in d.inner_text();assert len(writes)==before and all(path!='/api/v1/messages' for path,_ in reads[rd:]) and [(path,q) for path,q in reads[rd:] if path.startswith('/api/v1/messages/')]==[(f'/api/v1/messages/{saved}',{'room':[s.owner['room_code']]}),(f'/api/v1/messages/{saved}',{'room':[s.owner['room_code']]})]
    again=d.get_by_role('button',name='Check again',exact=True);box=again.bounding_box();assert box and box['height']>=44 and box['width']>=44 and box['y']>=0 and box['y']+box['height']<=330,box
    assert again.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');p.screenshot(path=str(a.out/f'message-info-short-{w}.png'));q=page(peer,w,scheme);q.locator('button[data-conversation="'+conv+'"]').tap();expect(q.locator(f'[data-msg-id="{saved}"]')).to_be_visible();q.wait_for_timeout(500);q.close();expect(d.get_by_role('status')).to_have_text('Saved on server (checked).');close(d)
    assert receipt(peer,conv,first['client_message_id'])[1]['state']=='missing' and receipt(other,conv,first['client_message_id'])[0] in (403,404) and receipt(sender,oc,first['client_message_id'])[1]['state']=='missing'
    report('actual ordinary private sender tick truthful, touch Message info exact current chat/tag/room timezone and own server saved status, independent recipient opens but no read/delivery change or hidden ACK/history',width=w)
    otherid=send(peer,conv,'Peer same exact client ID',client_message_id=first['client_message_id'])[1]['message']['id']
    assert otherid!=saved and receipt(peer,conv,first['client_message_id'])[1]['message_id']==otherid and receipt(sender,conv,first['client_message_id'])[1]['message_id']==saved

    # Independent offline unattempted draft is not queued.
    p.set_viewport_size({'width':w,'height':820});p.context.set_offline(True);field.fill('Offline unsent draft '+str(w));expect(status).to_contain_text('Your draft is not queued');expect(p.locator('#moot-send')).to_be_disabled();n=len(posts());d=info(saved);expect(d.get_by_role('status')).to_contain_text('Offline. Reconnect');expect(d.locator('#moot-message-info-detail')).to_be_hidden();p.context.set_offline(False);d.get_by_role('button',name='Check again').tap();expect(d.get_by_role('status')).to_have_text('Saved on server (checked).');close(d);p.wait_for_timeout(600);assert len(posts())==n;expect(field).to_have_value('Offline unsent draft '+str(w))
    # Actual commit and lost response, distinct newer local draft, offline,
    # reconnect then explicit exact GET-only status rather than resend.
    lost=[]
    def lose(route):
     if route.request.method=='POST' and not lost:
      actual=route.fetch();assert actual.status==200;lost.append(actual.json());route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/dm?*',lose);field.fill('Actual commit then lost '+str(w));p.get_by_role('button',name='Send',exact=True).tap();expect(status).to_contain_text('Send not confirmed');assert len(lost)==1;body=posts()[-1];id=lost[0]['message']['id'];field.fill('Newer draft remains '+str(w));p.context.set_offline(True);expect(status).to_contain_text('Earlier send not confirmed; it may already be saved');expect(checkbtn()).to_be_disabled();p.screenshot(path=str(a.out/f'offline-uncertain-{w}.png'));assert receipt(sender,conv,body['client_message_id'])[1]['message_id']==id
    p.context.set_offline(False);expect(checkbtn()).to_be_enabled();p.wait_for_timeout(500);p.set_viewport_size({'width':w,'height':330});checkbtn().scroll_into_view_if_needed();box=checkbtn().bounding_box();assert box and box['height']>=44 and box['width']>=44 and checkbtn().evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');p.screenshot(path=str(a.out/f'check-receipt-short-{w}.png'));n=len(posts());rd=len(reads);checkbtn().tap();expect(status).to_have_text('Earlier send confirmed saved on server.');expect(field).to_have_value('Newer draft remains '+str(w));assert len(posts())==n and len([m for m in history(peer,conv) if m['id']==id])==1
    assert any(path=='/api/v1/conversations/send-receipt' and q.get('client_message_id')==[body['client_message_id']] for path,q in reads[rd:]);p.unroute('**/api/v1/dm?*',lose);p.set_viewport_size({'width':w,'height':820});report('actual lost committed text then offline remains uncertain, unattempted offline distinct and no auto replay on reconnect; explicit own GET-only receipt confirms original once and preserves newer draft',width=w)
    # Actual committed attachment; check after expiry is read-only and
    # confirms old file without silently reattaching it to newer caption.
    lost_file=[]
    def lose_file(route):
     if route.request.method=='POST' and not lost_file:
      actual=route.fetch();assert actual.status==200;lost_file.append(actual.json());route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/chat-attachments?*',lose_file);field.fill('Original file caption')
    with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
    fc.value.set_files({'name':'Own.txt','mimeType':'text/plain','buffer':b'Exact fixture file bytes'});expect(p.locator('#moot-file-draft')).to_contain_text('Own.txt');p.get_by_role('button',name='Send',exact=True).tap();expect(status).to_contain_text('Attachment send not confirmed');x=posts()[-1];fileid=lost_file[0]['message']['id'];field.fill('New caption stays as text')
    p.evaluate("window.originalNow=Date.now;Date.now=()=>window.originalNow()+25*60*60*1000");p.context.set_offline(True);expect(status).to_contain_text('too old to retry');p.context.set_offline(False);expect(checkbtn()).to_be_enabled();expect(p.locator('#moot-send')).to_be_disabled();n=len(posts());checkbtn().tap();expect(status).to_have_text('Earlier send confirmed saved on server.');p.evaluate("Date.now=window.originalNow;delete window.originalNow");expect(field).to_have_value('New caption stays as text');expect(p.locator('#moot-file-draft')).to_be_hidden();assert len(posts())==n and receipt(sender,conv,x['client_message_id'])[1]['message_id']==fileid;p.unroute('**/api/v1/chat-attachments?*',lose_file)
    st,data=s.request('GET',f'/api/v1/chat-attachments/{fileid}/download?'+urlencode({'room':s.owner['room_code'],'conversation':conv}),key=peer['api_key']);assert st==200 and data==b'Exact fixture file bytes'
    report('actual lost committed file, simulated elapsed25h disables retry but GET exact receipt still available; old file cleared not requeued, newer caption text retained and recipient bytes unchanged',width=w)
    # Failure before dispatch: missing is unknown, exact explicit retry unchanged.
    drop=[]
    def fail(route):
     if route.request.method=='POST' and not drop:drop.append(route.request.post_data_json);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/dm?*',fail);field.fill('Failed before dispatch '+str(w));p.get_by_role('button',name='Send',exact=True).tap();expect(status).to_contain_text('Send not confirmed');n=len(posts());checkbtn().tap();expect(status).to_contain_text('No confirmed receipt yet');expect(status).to_contain_text('may already be saved');assert len(posts())==n and receipt(sender,conv,drop[0]['client_message_id'])[1]['state']=='missing';p.unroute('**/api/v1/dm?*',fail);p.get_by_role('button',name='Retry same send',exact=True).tap();expect(status).to_have_text('Saved on server');assert posts()[-1]==drop[0] and len(posts())==n+1;report('actual missing receipt does not claim failure, explicitly retry unchanged nonce/body only, no automatic new send',width=w)
    if w==390:
     # Missing expired receipt remains unknown, even when read-only check
     # completes; no retry or silent discard of independent newer draft.
     drop.clear();p.route('**/api/v1/dm?*',fail);field.fill('Expired missing fixture');p.get_by_role('button',name='Send',exact=True).tap();expect(status).to_contain_text('Send not confirmed');field.fill('Independent text after expired attempt');p.evaluate("window.originalNow=Date.now;Date.now=()=>window.originalNow()+25*60*60*1000");p.context.set_offline(True);expect(status).to_contain_text('too old to retry');p.context.set_offline(False);expect(checkbtn()).to_be_enabled();n=len(posts());checkbtn().tap();expect(status).to_contain_text('No confirmed receipt yet');expect(status).to_contain_text('too old to retry');expect(p.locator('#moot-send')).to_be_disabled();assert len(posts())==n
     p.get_by_role('button',name='Discard pending attempt',exact=True).tap();d=p.get_by_role('dialog',name='Discard pending attempt?');expect(d).to_contain_text('does not delete a message that may already have arrived');d.get_by_role('button',name='Discard pending attempt',exact=True).tap();expect(field).to_have_value('Independent text after expired attempt');p.evaluate("Date.now=window.originalNow;delete window.originalNow");p.unroute('**/api/v1/dm?*',fail);report('actual failed-before-dispatch and simulated expired window, read-only missing remains unknown/too old, explicit old discard retains newer draft and does not send',width=w)
    # Positive tombstone after actual saved send between initial read and current scope verification.
    old=send(sender,conv,'Own message to delete',client_message_id='deleted-'+str(w))[1]['message']['id'];expect(msg(old)).to_be_visible(timeout=25000);held=[]
    def hold_msg(route):
     if route.request.method=='GET' and not held:
      actual=route.fetch();assert actual.status==200;held.append((route,actual))
     else:route.continue_()
    p.route('**/api/v1/messages/'+str(old)+'?*',hold_msg);d=info(old)
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held and req(sender,'DELETE',f'/messages/{old}')[0]==200;held[0][0].fulfill(response=held[0][1]);p.unroute('**/api/v1/messages/'+str(old)+'?*',hold_msg);expect(d.get_by_role('status')).to_have_text('Deleted on server (checked).');expect(d).to_contain_text('Deleted at');close(d);assert receipt(sender,conv,'deleted-'+str(w))[1]['state']=='deleted'
    p.get_by_role('button',name='Back to Chats').tap();p.locator('button[data-conversation="'+group+'"]').tap();d=info(gmsg);expect(d.get_by_role('status')).to_have_text('Saved on server (checked).');expect(d).to_contain_text('Group: Info group');close(d);p.get_by_role('button',name='Back to Chats').tap();p.locator('button[data-conversation="'+ac+'"]').tap();d=info(amsg);expect(d.get_by_role('status')).to_have_text('Saved on server (checked).');expect(d).to_contain_text('not proof of device delivery, reading, or an agent response');close(d);s.owner_api('DELETE',f'/chat-groups/{group}/members/{mid(sender)}');assert receipt(sender,group,gcid)[0] in (403,404)
    report('actual held message info read followed by real deletion verifies tombstone not stale saved; current group and agent direct own info truthful, no delivery/wake/read claim',width=w)
    if w==390:
     p.get_by_role('button',name='Back to Chats').tap();p.locator('button[data-conversation="'+oc+'"]').tap()
     lost.clear();p.route('**/api/v1/dm?*',lose);field.fill('Actual receipt pending before revoke');p.get_by_role('button',name='Send',exact=True).tap();expect(status).to_contain_text('Send not confirmed');last=posts()[-1];assert receipt(sender,oc,last['client_message_id'])[1]['state']=='saved';p.unroute('**/api/v1/dm?*',lose);held_receipt=[]
     def hold_receipt(route):
      if not held_receipt:
       actual=route.fetch();assert actual.status==200 and actual.json()['state']=='saved';held_receipt.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/conversations/send-receipt?*',hold_receipt);n=len(posts());checkbtn().tap()
     for _ in range(70):
      if held_receipt:break
      p.wait_for_timeout(100)
     assert held_receipt;s.owner_api('DELETE','/members/'+mid(other))
     try:held_receipt[0][0].fulfill(response=held_receipt[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
     p.unroute('**/api/v1/conversations/send-receipt?*',hold_receipt)
     if p.locator('#moot-thread-title').inner_text()==other['member']['name']:expect(status).to_contain_text('Could not verify')
     assert 'Earlier send confirmed saved' not in status.inner_text() and receipt(sender,oc,last['client_message_id'])[0] in (403,404) and len(posts())==n
     report('actual held positive own receipt then real peer removal cannot confirm stale scope or replay; current native receipt denied',width=w)
     # Independent account switch while a real positive own receipt is held.
     if p.locator('.moot-chat').get_attribute('data-thread')=='true':p.get_by_role('button',name='Back to Chats').tap()
     p.locator('button[data-conversation="'+conv+'"]').tap()
     lost.clear();p.route('**/api/v1/dm?*',lose);field.fill('Old account send before switch');p.get_by_role('button',name='Send',exact=True).tap();expect(status).to_contain_text('Send not confirmed');switchbody=posts()[-1];p.unroute('**/api/v1/dm?*',lose)
     held_receipt.clear();p.route('**/api/v1/conversations/send-receipt?*',hold_receipt);n=len(posts());checkbtn().tap()
     for _ in range(70):
      if held_receipt:break
      p.wait_for_timeout(100)
     assert held_receipt;p.get_by_role('button',name='Back to Chats').tap();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();expect(p.get_by_role('dialog')).to_contain_text('Unsent drafts');p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible()
     try:held_receipt[0][0].fulfill(response=held_receipt[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
     p.unroute('**/api/v1/conversations/send-receipt?*',hold_receipt);p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(peer['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();p.locator('button[data-conversation="'+conv+'"]').tap();expect(field).to_have_value('');assert not checkbtn().is_visible() and 'Earlier send confirmed saved' not in status.inner_text() and receipt(peer,conv,switchbody['client_message_id'])[1]['state']=='missing' and len(posts())==n
     report('actual held positive receipt then disconnect/new account cannot reconcile old attempt, new draft empty and other account receipt missing',width=w)

    assert not outside and not errors
    p.close()
    if a.previous:
     # Prior same-DB writer lacks GET but records ordinary immutable nonce.
     s.stop();s.binary=a.previous;s.start();oldbody={'conversation':conv,'text':'Previous writer ordinary message','client_message_id':'previous-'+str(w)};st,r=req(sender,'POST','/messages',oldbody);assert st==200;oid=r['message']['id'];assert receipt(sender,conv,'previous-'+str(w))[0]==404
     s.stop();s.binary=a.binary;s.start();assert receipt(sender,conv,'previous-'+str(w))[1]['message_id']==oid
     s.stop();s.binary=a.previous;s.start();assert req(sender,'DELETE',f'/messages/{oid}')[0]==200;s.stop();s.binary=a.binary;s.start();assert receipt(sender,conv,'previous-'+str(w))[1]['state']=='deleted'
     report('actual immediate previous writer same DB original send/soft deletion receipt readable by current new GET; old route absent and old write/replay unchanged',width=w)
   b.close()
  finally:s.stop()

if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
