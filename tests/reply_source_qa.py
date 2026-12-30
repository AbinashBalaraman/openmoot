#!/usr/bin/env python3
"""Actual ordinary reply-source availability, exact navigation and safe retry."""
import argparse,base64,json,tempfile,uuid
from pathlib import Path
from urllib.parse import urlencode,urlsplit,parse_qs
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='reply-source-qa-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1']);p=b.new_page(viewport={'width':390,'height':820});p.goto(s.origin+'/');p.get_by_label('Workspace name').fill('Reply fixture');p.get_by_label('Your name').fill('Fixture owner');p.get_by_label('Time zone').fill('UTC');p.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());p.get_by_role('button',name='Create workspace').click();expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());oid=s.owner_api('GET','/state')['viewer']['id'];p.close()
   def person(name):
    inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id'] if 'member' in who else oid
   def dm(x,y):return 'dm:'+'|'.join(sorted([mid(x),mid(y)]))
   def send(who,conv,text,**other):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text,**other});assert st==200;return r['message']['id']
   def history(who,conv):return req(who,'GET','/messages',conversation=conv,limit=100)[1]['messages']
   def exact(who,id):return req(who,'GET','/messages/'+str(id))[1]['message']
   def release(held,abort=False):
    try:held[0][0].abort('failed') if abort else held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));peer=person('Writer '+str(w));other=person('Other '+str(w));conv=dm(reader,peer);oc=dm(reader,other);ocmsg=send(other,oc,'Independent chat');source=send(peer,conv,'Original to be deleted');sentquote=send(reader,conv,'Earlier sent reply',reply_to=source);edited=send(peer,conv,'Original before edit');uncertain=send(peer,conv,'Original unverified check');lost=send(peer,conv,'Original lost receipt parent');stale=send(peer,conv,'Original held lookup');group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Reply group '+str(w),'member_ids':[mid(reader),mid(peer)]})['group']['id'];gsrc=send(peer,group,'Group reply source');gsrc2=send(peer,group,'Group source before revoke');oldconv=dm(reader,s.owner);oldsrc=send(reader,oldconv,'Older valid own source');oldquoted=send(reader,oldconv,'Older reply holder',reply_to=oldsrc);deleted_hist=send(s.owner,oldconv,'Historical source to delete');deleted_quote=send(reader,oldconv,'Historical deleted quote holder',reply_to=deleted_hist)
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];reads=[];outside=[];errors=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json if r.post_data else None,r.method))
     if r.method=='GET' and '/messages' in u.path:reads.append((u.path,parse_qs(u.query)))
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/')
    def login(who):
     p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    field=p.locator('#moot-compose-text');reply=p.locator('#moot-reply');send_button=p.locator('#moot-send')
    def row(cid):return p.locator('.moot-chat-list button[data-conversation="'+cid+'"]')
    def msg(id):return p.locator(f'[data-msg-id="{id}"]')
    def openchat(cid,id=None):expect(row(cid)).to_be_visible();row(cid).tap();expect(field).to_be_visible();p.wait_for_timeout(350);expect(msg(id)).to_be_visible() if id else None
    def back():p.get_by_role('button',name='Back to Chats').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    def choose_reply(id,wait=True):
     m=msg(id);expect(m).to_be_visible();m.scroll_into_view_if_needed();m.locator('.msg-text').tap();m.locator('.moot-message-menu').get_by_role('button',name='Reply',exact=True).tap();expect(reply).to_be_visible();
     if wait:expect(reply.locator('strong')).not_to_have_text('Checking original message…')
    def post_sends():return [(path,body) for path,body,method in writes if method=='POST' and path in ('/api/v1/dm','/api/v1/messages','/api/v1/chat-attachments')]
    def attach(name,content):
     f=Path(tmp)/name;f.write_bytes(content)
     with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
     fc.value.set_files(str(f));expect(p.locator('#moot-file-draft')).to_be_visible();return f
    def cancel():reply.get_by_role('button',name='Cancel reply').tap();expect(reply).to_be_hidden()
    def hit(e):
     e.scroll_into_view_if_needed();box=e.bounding_box();assert box and box['height']>=44 and box['width']>=44 and e.evaluate('e=>{let r=e.getBoundingClientRect(),h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}'),box
    login(reader);openchat(conv,source);choose_reply(source);expect(reply).to_contain_text('Original to be deleted');draft='Unsent retained caption தமிழ் 🪴 '+str(w);field.fill(draft);asset=attach('kept-'+str(w)+'.txt',b'unchanged attachment');before=len(post_sends());held_missing=[];missing_route='**/api/v1/messages/'+str(source)+'?*'
    def hold_missing(r):
     if not held_missing:actual=r.fetch();assert actual.status==200 and actual.json()['message']['deleted_at'];held_missing.append((r,actual))
     else:r.continue_()
    p.route(missing_route,hold_missing);assert req(peer,'DELETE','/messages/'+str(source))[0]==200
    for _ in range(250):
     if held_missing and not msg(source).count():break
     p.wait_for_timeout(100)
    assert held_missing and not msg(source).count();expect(reply).to_contain_text('Checking original message');expect(reply).not_to_contain_text('Original to be deleted');expect(send_button).to_be_disabled();assert len(post_sends())==before;release(held_missing);p.unroute(missing_route,hold_missing);expect(reply).to_contain_text('Original message deleted',timeout=30000);expect(send_button).to_be_disabled();expect(field).to_have_value(draft);expect(p.locator('#moot-file-draft')).to_contain_text(asset.name);expect(msg(sentquote).locator('.moot-quote')).to_contain_text('Original message deleted');assert msg(sentquote).locator('button.moot-quote').count()==0 and len(post_sends())==before
    p.set_viewport_size({'width':w,'height':330});hit(reply.get_by_role('button',name='Cancel reply'));p.screenshot(path=str(a.out/f'reply-deleted-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});cancel();expect(field).to_have_value(draft);expect(p.locator('#moot-file-draft')).to_contain_text(asset.name);send_button.tap();expect(field).to_have_value('');m=history(peer,conv)[-1];assert m['text']==draft and m['reply_to'] is None and m['attachment']['name']==asset.name and len(post_sends())==before+1;st,raw=s.request('GET','/api/v1/chat-attachments/'+str(m['id'])+'/download?'+urlencode({'room':s.owner['room_code'],'conversation':conv}),key=peer['api_key']);assert st==200 and raw==asset.read_bytes();report('verified visible interval missing source immediately blocks stale excerpt/Send while exact tombstone held; current deletion static quote, short44px Cancel and explicit unquoted send retains caption/file bytes',width=w)
    choose_reply(edited);field.fill('Exact response after source edit');before=len(post_sends());assert req(peer,'PATCH','/messages/'+str(edited),{'text':'Changed current source '+str(w)})[0]==200;send_button.tap();expect(reply).to_contain_text('Changed current source '+str(w));expect(p.locator('#moot-thread-status')).to_contain_text('Original message changed');expect(field).to_have_value('Exact response after source edit');assert len(post_sends())==before;send_button.tap();expect(field).to_have_value('');m=history(peer,conv)[-1];assert m['reply_to']==edited and m['text']=='Exact response after source edit' and len(post_sends())==before+1;report('independent edit immediately before deliberate Send refreshes current exact excerpt, no first write, second explicit Send exact parent only',width=w)
    # Unknown current GET is not deletion. Check only reads exact source and retains draft.
    route='**/api/v1/messages/'+str(uncertain)+'?*'
    def drop(r):r.abort('failed')
    p.route(route,drop);choose_reply(uncertain,False);field.fill('Draft during unavailable source');expect(reply).to_contain_text('Original message not verified');expect(send_button).to_be_disabled();assert not reply.get_by_text('Original message deleted').count();p.set_viewport_size({'width':w,'height':330});hit(reply.get_by_role('button',name='Check original message'));hit(reply.get_by_role('button',name='Cancel reply'));p.screenshot(path=str(a.out/f'reply-unknown-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});before=len(post_sends());p.unroute(route,drop);r0=len(reads);reply.get_by_role('button',name='Check original message').tap();expect(reply).to_contain_text('Original unverified check');expect(field).to_have_value('Draft during unavailable source');assert len(post_sends())==before and all(path=='/api/v1/messages/'+str(uncertain) for path,q in reads[r0:]);report('unavailable current exact GET is not labeled deletion; explicit Check only exact source, preserves draft and no write',width=w)
    held=[]
    def hold_source(r):
     if not held:actual=r.fetch();assert actual.status==200;held.append((r,actual))
     else:r.continue_()
    p.route(route,hold_source);send_button.tap()
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held;field.fill('Newer draft during source check');release(held);p.unroute(route,hold_source);expect(reply).to_contain_text('Original unverified check');expect(field).to_have_value('Newer draft during source check');expect(send_button).to_be_enabled();assert len(post_sends())==before;send_button.tap();expect(field).to_have_value('');m=history(peer,conv)[-1];assert m['text']=='Newer draft during source check' and m['reply_to']==uncertain and len(post_sends())==before+1;report('held exact send preflight then newer local text never dispatched automatically, explicit next Send only current draft',width=w)
    # Actual held success then source deleted. Retry must send same old body/nonce despite known deletion, not replace newer text.
    choose_reply(lost);raw='Earlier attempted reply '+str(w);field.fill(raw);file=None
    if w==390:file=attach('retry-'+str(w)+'.txt',b'immutable retry bytes')
    held=[];path='**/api/v1/'+('chat-attachments' if file else 'dm')+'?*'
    def hold_edit(r):
     if not held:actual=r.fetch();assert actual.status==200;held.append((r,actual))
     else:r.continue_()
    p.route(path,hold_edit);before=len(post_sends());send_button.tap()
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held;committed=history(peer,conv)[-1];assert committed['text']==raw and committed['reply_to']==lost;field.fill('Newer local draft '+str(w));assert req(peer,'DELETE','/messages/'+str(lost))[0]==200;release(held,True);p.unroute(path,hold_edit);expect(send_button).to_have_attribute('aria-label','Retry same send');expect(reply).to_contain_text('Original message deleted',timeout=30000);expect(send_button).to_be_enabled();expect(field).to_have_value('Newer local draft '+str(w));old_body=post_sends()[-1];send_button.tap();expect(send_button).to_have_attribute('aria-label','Send');assert post_sends()[-1]==old_body and len(post_sends())==before+2 and len([m for m in history(peer,conv) if m['id']==committed['id']])==1;expect(field).to_have_value('Newer local draft '+str(w));expect(reply).to_contain_text('Original message deleted');expect(send_button).to_be_disabled();cancel();report('actual committed send response lost then original deleted; explicit retry exact original body/nonce succeeds once, newer draft preserved and blocked as new reply until Cancel',width=w,attachment=bool(file))
    # Held positive old lookup then current parent deleted -> second read sees tombstone.
    held=[];route='**/api/v1/messages/'+str(stale)+'?*';p.route(route,hold_edit);choose_reply(stale,False);field.fill('Held source draft');
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held;before=len(post_sends());assert req(peer,'DELETE','/messages/'+str(stale))[0]==200;release(held);p.unroute(route,hold_edit);expect(reply).to_contain_text('Original message deleted');expect(send_button).to_be_disabled();expect(field).to_have_value('Held source draft');assert len(post_sends())==before;cancel();back();openchat(group,gsrc);choose_reply(gsrc);field.fill('Group @Writer');panel=p.locator('#moot-mention-panel');expect(panel).to_be_visible();panel.locator('[data-mention-id="'+mid(peer)+'"]').tap();exact_tag='Group tag@{'+mid(peer)+'} ';expect(field).to_have_value(exact_tag);assert req(peer,'DELETE','/messages/'+str(gsrc))[0]==200;expect(reply).to_contain_text('Original message deleted',timeout=30000);expect(field).to_have_value(exact_tag);expect(p.locator('#moot-draft-tags')).to_contain_text('Writer '+str(w));cancel();expect(field).to_have_value(exact_tag);send_button.tap();expect(field).to_have_value('');m=history(peer,group)[-1];assert m['text']==exact_tag.strip() and m['reply_to'] is None;report('selected exact group mention remains in draft when source deleted; Cancel reply preserves tag and explicit unquoted send literal exact wire',width=w)
    choose_reply(gsrc2);field.fill('Group exact draft');
    # Current group membership revoked during held dispatch preflight; no cross-scope write.
    held=[];route='**/api/v1/messages/'+str(gsrc2)+'?*';p.route(route,hold_edit);before=len(post_sends());send_button.tap()
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held;s.owner_api('DELETE','/chat-groups/'+group+'/members/'+mid(reader));release(held);p.unroute(route,hold_edit);expect(row(group)).to_have_count(0,timeout=30000);expect(p.locator('.moot-chat-list')).to_be_visible();assert len(post_sends())==before;openchat(conv);expect(field).to_have_value('Held source draft');back();report('held positive source response followed by actual deletion cannot enable stale reply; group revoke during held dispatch closes scope, no write, unrelated DM draft retained',width=w)
    # Older source outside latest page: keep exact reply draft/review after switching, current historical quote navigation only exact.
    openchat(oldconv,oldsrc);choose_reply(oldsrc);field.fill('Older exact source draft');[send(reader,oldconv,'Later own '+str(i)) for i in range(65)];back();openchat(oc,ocmsg);field.fill('Independent local draft');back();openchat(oldconv);expect(msg(oldsrc)).to_have_count(0);expect(reply).to_contain_text('Older valid own source',timeout=20000);expect(field).to_have_value('Older exact source draft');expect(send_button).to_be_enabled();before=len(post_sends());send_button.tap();expect(field).to_have_value('');current=history(reader,oldconv)[-1];assert current['reply_to']==oldsrc and len(post_sends())==before+1;quote=msg(current['id']).locator('button.moot-quote');expect(quote).to_be_visible();quote.tap();expect(msg(oldsrc)).to_be_visible();assert msg(oldsrc).evaluate('e=>document.activeElement===e');report('older valid reply source outside latest history window still exact current excerpt, draft survives switch and explicit quote opens exact original',width=w)
    # Historical sent quote whose parent disappears. Explicit source lookup does not switch to arbitrary nearby or request around.
    expect(msg(deleted_quote)).to_be_visible();assert req(s.owner,'DELETE','/messages/'+str(deleted_hist))[0]==200;qt=msg(deleted_quote).locator('button.moot-quote');expect(qt).to_be_visible();r0=len(reads);qt.tap();expect(msg(deleted_quote).locator('.moot-quote')).to_contain_text('Original message deleted');assert not msg(deleted_quote).locator('button.moot-quote').count();assert not any(path=='/api/v1/messages' and 'around' in q for path,q in reads[r0:]);expect(msg(deleted_quote)).to_be_visible();report('historical unknown quote exact tombstone becomes static; no around/nearby replacement or hidden history navigation',width=w)
    assert not outside and not errors,(outside,errors);p.close()
    if a.previous:
     old=send(peer,conv,'Previous writer exact reply parent');cid=uuid.uuid4().hex;body={'conversation':conv,'text':'Previous writer same receipt','reply_to':old,'client_message_id':cid};s.stop();s.binary=a.previous;s.start();st,r=req(reader,'POST','/messages',body);assert st==200 and r['message']['reply_to']==old;old_id=r['message']['id'];assert req(peer,'DELETE','/messages/'+str(old))[0]==200;st,r=req(reader,'POST','/messages',body);assert st==200 and r['message']['id']==old_id;assert req(reader,'POST','/messages',{**body,'client_message_id':uuid.uuid4().hex})[0]==400;s.stop();s.binary=a.binary;s.start();st,r=req(reader,'GET','/messages/'+str(old));assert st==200 and r['message']['deleted_at'];assert exact(reader,old_id)['reply_to']==old;report('actual immediate previous writer same DB original send/replay and deleted-source rejection unchanged; current exact tombstone and historical reply still authorized',width=w)
   hr=person('Historical reader');hp=person('Historical writer');hc=dm(hr,hp);anchor=send(hr,hc,'Exact old quote source');[send(hp,hc,'Hidden unread '+str(i)) for i in range(65)];qmid=send(hr,hc,'Exact saved historical quote',reply_to=anchor);assert req(hr,'PATCH','/messages/'+str(qmid)+'/saved',{'conversation':hc,'saved':True})[0]==200
   def unread():return next(x['unread'] for x in req(hr,'GET','/conversations',limit=100)[1]['items'] if x['id']==hc)
   assert unread()==65;p=b.new_page(viewport={'width':320,'height':820},is_mobile=True,has_touch=True,color_scheme='dark',service_workers='block');p.goto(s.origin+'/');field=p.locator('#moot-compose-text');reply=p.locator('#moot-reply');send_button=p.locator('#moot-send');acks=[];history_reads=[]
   p.on('request',lambda r:acks.append(1) if r.method=='POST' and '/conversations/read?' in r.url else history_reads.append(urlsplit(r.url).path) if r.method=='GET' and '/messages' in r.url else None);login(hr);p.get_by_role('button',name='Settings and account').tap();p.get_by_role('dialog',name='Account').get_by_role('button',name='Saved messages',exact=True).tap();d=p.get_by_role('dialog',name='Saved messages');d.locator('[data-saved-id="'+str(qmid)+'"] button[data-saved-open]').tap();expect(msg(qmid)).to_be_visible();assert not msg(anchor).count() and unread()==65 and not acks;msg(qmid).locator('button.moot-quote').tap();expect(msg(anchor)).to_be_visible();assert unread()==65 and not acks;before=len(history_reads);choose_reply(anchor);expect(reply).to_contain_text('Exact old quote source');assert all(path=='/api/v1/messages/'+str(anchor) for path in history_reads[before:]) and unread()==65 and not acks;field.fill('Historical draft');expect(field).to_have_value('Historical draft');report('actual Saved historical quote exact source navigation and reply check leave 65 hidden unread untouched, no ACK or hidden history from source check');p.close()
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
