#!/usr/bin/env python3
"""Actual opt-in same-tab reload recovery, exact current scope, no attempted sends."""
import argparse,json,sqlite3,tempfile,uuid
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation
from voice_resume_qa import fake_wav
KEY='openmoot.tab-drafts.v1'

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='draft-recovery-qa-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   fake=Path(tmp)/'synthetic-mic.wav';fake_wav(fake)
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--use-fake-ui-for-media-stream','--use-fake-device-for-media-stream','--use-file-for-fake-audio-capture='+str(fake),'--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1']);p=b.new_page(viewport={'width':390,'height':820});p.goto(s.origin+'/');p.get_by_label('Workspace name').fill('Draft fixture');p.get_by_label('Your name').fill('Fixture owner');p.get_by_label('Time zone').fill('UTC');p.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());p.get_by_role('button',name='Create workspace').click();expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());oid=s.owner_api('GET','/state')['viewer']['id'];p.close()
   def person(name):
    inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id'] if 'member' in who else oid
   def dm(x,y):return 'dm:'+'|'.join(sorted([mid(x),mid(y)]))
   def send(who,conv,text,**other):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text,**other});assert st==200;return r['message']['id']
   def history(who,conv):return req(who,'GET','/messages',conversation=conv,limit=100)[1]['messages']
   def release(held,abort=False):
    try:held[0][0].abort('failed') if abort else held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));peer=person('Writer '+str(w));other=person('Other '+str(w));removed=person('Departing '+str(w));fresh=person('Empty chat '+str(w));rid=mid(reader);conv=dm(reader,peer);oc=dm(reader,other);rc=dm(reader,removed);empty=dm(reader,fresh);anchor=send(peer,conv,'Original reply source '+str(w));send(other,oc,'Second chat');send(removed,rc,'Departing chat');group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Draft group '+str(w),'member_ids':[rid,mid(peer)]})['group']['id'];send(peer,group,'Group anchor');fileconv=dm(reader,s.owner);send(s.owner,fileconv,'File chat');
    ctx=b.new_context(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block',permissions=['microphone']);p=ctx.new_page();p.set_default_timeout(25000);writes=[];outside=[];errors=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json if r.post_data else None,r.method))
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.on('dialog',lambda d:d.accept());p.goto(s.origin+'/')
    def login(page,who,remember=True):
     page.locator('#connect-room').fill(s.owner['room_code']);page.locator('#connect-key').fill(who['api_key']);page.get_by_label('Remember this room in this browser').set_checked(remember);page.locator('form[data-form=connect] button[type=submit]').tap();expect(page.locator('.moot-chat-list')).to_be_visible()
    field=p.locator('#moot-compose-text');reply=p.locator('#moot-reply');send_button=p.locator('#moot-send')
    def row(cid,page=p):return page.locator('.moot-chat-list button[data-conversation="'+cid+'"]')
    def openchat(cid,page=p):expect(row(cid,page)).to_be_visible();row(cid,page).tap();expect(page.locator('#moot-compose-text')).to_be_visible();expect(page.locator('#moot-send')).to_be_enabled() if not page.locator('#moot-reply').is_visible() and not page.locator('#moot-send').is_hidden() else None
    def back(page=p):page.get_by_role('button',name='Back to Chats').tap();expect(page.locator('.moot-chat-list')).to_be_visible()
    def newdm(who):p.get_by_role('button',name='New chat').tap();d=p.get_by_role('dialog',name='New chat');d.get_by_role('button',name='Message a contact').tap();d=p.get_by_role('dialog',name='New chat');d.locator(f'[data-peer="{mid(who)}"]').tap();expect(field).to_be_visible()
    def recovery(page=p):page.get_by_role('button',name='Settings and account').tap();page.get_by_role('dialog',name='Account').get_by_role('button',name='Draft recovery',exact=True).tap();d=page.get_by_role('dialog',name='Draft recovery');expect(d).to_be_visible();return d
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def disk(page=p):return page.evaluate('(k)=>JSON.parse(sessionStorage.getItem(k))',KEY)
    def items(page=p):return {x['conversation']:x for x in (disk(page) or {}).get('items',[])}
    def posts():return [(path,body) for path,body,method in writes if method=='POST' and path in ('/api/v1/dm','/api/v1/messages','/api/v1/chat-attachments')]
    def choose_reply(id):m=p.locator(f'[data-msg-id="{id}"]');expect(m).to_be_visible();m.locator('.msg-text').tap();m.locator('.moot-message-menu').get_by_role('button',name='Reply',exact=True).tap();expect(reply).to_contain_text('Original reply source')
    def reload():p.reload();expect(p.locator('.moot-chat-list')).to_be_visible(timeout=25000)
    login(p,reader);d=recovery();expect(d.locator('#moot-draft-recovery-current')).to_have_text('Off');expect(d).to_contain_text('not encrypted');expect(d).to_contain_text('attempted or unconfirmed sends');assert disk() is None;close(d);openchat(conv);field.fill('Default off unsent');assert disk() is None;back();reload();openchat(conv);expect(field).to_have_value('');back();report('candidate default off on actual remembered browser; real reload reconnects without storing or recovering unsent text',width=w)
    d=recovery();p.set_viewport_size({'width':w,'height':330});enable=d.get_by_role('button',name='Enable draft recovery');enable.scroll_into_view_if_needed();box=enable.bounding_box();assert box and box['height']>=44 and enable.evaluate('e=>{let r=e.getBoundingClientRect(),h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');warning=d.locator('.moot-draft-recovery-action-note');expect(warning).to_contain_text('Local unencrypted text. Trusted browser only');assert warning.evaluate('e=>{const r=e.getBoundingClientRect(),m=e.closest(\".modal\").getBoundingClientRect();return r.top>=Math.max(0,m.top)-1&&r.bottom<=Math.min(innerHeight,m.bottom)+1}');p.screenshot(path=str(a.out/f'draft-opt-in-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});enable.tap();expect(d.locator('#moot-draft-recovery-current')).to_have_text('On for this tab');assert disk()['items']==[];close(d)
    first='First raw தமிழ் العربية 🪴 '+str(w)+'  \n';second='Second independent '+str(w);openchat(conv);choose_reply(anchor);field.fill(first);assert items()[conv]=={'conversation':conv,'text':first,'reply':anchor};back();openchat(oc);field.fill(second);back();assert items()[oc]=={'conversation':oc,'text':second,'reply':None};record=disk();assert set(record)=={'version','marker','room_id','viewer_id','items'} and record['viewer_id']==rid and all(set(i)=={'conversation','text','reply'} for i in record['items']);assert reader['api_key'] not in json.dumps(record) and not posts();
    # Empty exact DM (no native chat yet) remains discoverable via recovery list.
    newdm(fresh)
    expect(field).to_be_visible();field.fill('Empty DM unfinished');back();assert items()[empty]['text']=='Empty DM unfinished'
    # Normal fresh tab and actual opener-copy tab do not restore drafts.
    normal=ctx.new_page();normal.goto(s.origin+'/');expect(normal.locator('.moot-chat-list')).to_be_visible();assert disk(normal) is None;openchat(conv,normal);expect(normal.locator('#moot-compose-text')).to_have_value('');normal.close()
    with ctx.expect_page() as popup:p.evaluate("url=>window.open(url,'_blank')",s.origin+'/')
    copied=popup.value;expect(copied.locator('.moot-chat-list')).to_be_visible();assert disk(copied) is None;openchat(conv,copied);expect(copied.locator('#moot-compose-text')).to_have_value('');copied.close();assert items()[conv]['text']==first
    # Simulate copied browser sessionStorage AND marker on a navigation, not a real browser duplicate UI command; still no recovery.
    clone=ctx.new_page();clone.add_init_script("(()=>{try{const r="+json.dumps(record)+";sessionStorage.setItem('openmoot.tab-drafts.v1',JSON.stringify(r));window.name=r.marker;}catch{}})()");clone.goto(s.origin+'/');expect(clone.locator('.moot-chat-list')).to_be_visible();assert disk(clone) is None;clone.close();report('explicit opt-in plaintext exact raw/reply-only storage; normal fresh tab, actual opener-copy tab and copied-state navigation isolated; browser duplicate UI not claimed',width=w)
    # Same-tab real reload, fresh current scopes before restored draft visible.
    before=len(posts());reload();expect(p.locator('#moot-draft-recovery-status')).to_contain_text('Recovered 3 unsent drafts',timeout=25000);expect(row(conv)).to_contain_text('Draft');expect(row(oc)).to_contain_text('Draft');openchat(conv);expect(field).to_have_value(first);expect(reply).to_contain_text('Original reply source');expect(send_button).to_be_enabled();back();openchat(oc);expect(field).to_have_value(second);back();d=recovery();expect(d.locator('[data-recovered-draft="'+empty+'"]').get_by_text('Empty chat '+str(w))).to_be_visible();d.locator('[data-recovered-draft="'+empty+'"]').tap();expect(field).to_have_value('Empty DM unfinished');field.fill('');back();assert len(posts())==before;report('actual remembered same-tab reload restores two independent exact raw drafts/reply plus empty DM via current authorized recovery list, no implicit native send',width=w)
    # Files/captions, batch and known current key are excluded and prior slot removed immediately.
    openchat(fileconv);field.fill('Plain before attach');assert items()[fileconv]['text']=='Plain before attach';asset=Path(tmp)/('caption-'+str(w)+'.txt');asset.write_bytes(b'local bytes');
    with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
    fc.value.set_files(str(asset));expect(p.locator('#moot-file-draft')).to_be_visible();field.fill('Private file caption');assert fileconv not in items() and reader['api_key'] not in json.dumps(disk());back();openchat(oc);field.fill(reader['api_key']);assert oc not in items() and reader['api_key'] not in json.dumps(disk());field.fill(second);assert items()[oc]['text']==second;back();reload();openchat(fileconv);expect(field).to_have_value('');expect(p.locator('#moot-file-draft')).to_be_hidden();back();report('actual file/caption omitted and previously saved plain slot removed; current app key pasted into draft not stored; independent plain draft retained',width=w)
    # Trusted Chromium composition is not persisted until actual commit.
    openchat(oc);expect(field).to_have_value(second);field.focus();p.keyboard.press('End');cdp=ctx.new_cdp_session(p);cdp.send('Input.imeSetComposition',{'text':'த','selectionStart':1,'selectionEnd':1});expect(field).to_have_value(second+'த');assert oc not in items();cdp.send('Input.insertText',{'text':'தமிழ்'});expect(field).to_have_value(second+'தமிழ்');cdp.detach()
    for _ in range(50):
     if items().get(oc,{}).get('text')==second+'தமிழ்':break
     p.wait_for_timeout(100)
    assert items()[oc]['text']==second+'தமிழ்';field.fill(second);back();report('actual CDP uncommitted IME composition excluded; committed Unicode input exact and reload eligible',width=w)
    # Batch and voice do not store their independent text/caption/file data.
    openchat(fileconv);field.fill('Plain before batch');assert fileconv in items();f1=Path(tmp)/('batch-a-'+str(w)+'.txt');f2=Path(tmp)/('batch-b-'+str(w)+'.txt');f1.write_bytes(b'a');f2.write_bytes(b'b')
    with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
    fc.value.set_files([str(f1),str(f2)]);d=p.get_by_role('dialog',name='Send separate files');expect(d).to_be_visible();assert fileconv not in items();close(d);expect(p.locator('#moot-batch-draft')).to_be_visible();back();reload();openchat(fileconv);expect(field).to_have_value('');expect(p.locator('#moot-batch-draft')).to_be_hidden();mic=p.get_by_role('button',name='Record voice message');expect(mic).to_be_visible();mic.tap();expect(p.locator('#moot-voice-state')).to_have_text('Recording');p.wait_for_timeout(1200);p.get_by_role('button',name='Stop and keep recording').tap();expect(p.locator('#moot-file-draft')).to_contain_text('Voice message');field.fill('Voice caption not stored');assert fileconv not in items();back();reload();openchat(fileconv);expect(field).to_have_value('');expect(p.locator('#moot-file-draft')).to_be_hidden();back();report('actual reviewed batch and fake-microphone voice draft/caption omitted across reload, no file payload or caption stored',width=w)
    # Attempted send must be removed before request leaves browser, and uncertain/newer local text not persisted.
    openchat(oc);field.fill('Attempted immutable '+str(w));assert items()[oc]['text']=='Attempted immutable '+str(w);held=[];route='**/api/v1/dm?*'
    def hold(r):
     if not held:actual=r.fetch();assert actual.status==200;held.append((r,actual))
     else:r.continue_()
    p.route(route,hold);before=len(posts());send_button.tap()
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held and oc not in items();field.fill('Newer text during uncertain attempt');assert oc not in items();release(held,True);p.unroute(route,hold);expect(send_button).to_have_attribute('aria-label','Retry same send');assert oc not in items() and len(posts())==before+1;reload();openchat(oc);expect(field).to_have_value('');assert send_button.get_attribute('aria-label')=='Send';assert len([m for m in history(reader,oc) if m['text']=='Attempted immutable '+str(w)])==1 and len(posts())==before+1;back();report('actual committed send with lost response removed before dispatch; uncertain operation and newer in-flight text never persisted/replayed after reload',width=w)
    # Recovered reply must re-check current source. Held old response then actual deletion prevents Send.
    held=[];reply_route='**/api/v1/messages/'+str(anchor)+'?*'
    p.route(reply_route,hold);openchat(conv);expect(field).to_have_value(first)
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held;expect(reply).to_contain_text('Checking original message');expect(send_button).to_be_disabled();assert req(peer,'DELETE','/messages/'+str(anchor))[0]==200;release(held);p.unroute(reply_route,hold);expect(reply).to_contain_text('Original message deleted');expect(send_button).to_be_disabled();expect(field).to_have_value(first);reply.get_by_role('button',name='Cancel reply').tap();expect(reply).to_be_hidden();assert items()[conv]['reply'] is None and items()[conv]['text']==first;back();report('recovered exact reply ID held current check then genuine deletion, no stale excerpt/Send; Cancel retains full raw text and clears only reply ID',width=w)
    # Fresh scope validation drops unauthorized DM/group drafts before any restoration.
    openchat(rc);field.fill('Departing DM secret fixture text');back();openchat(group);field.fill('Revoked group secret fixture text');back();assert rc in items() and group in items();s.owner_api('DELETE','/members/'+mid(removed));s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid);reload();expect(p.locator('#moot-draft-recovery-status')).to_contain_text('Unavailable saved drafts were cleared',timeout=25000);assert rc not in items() and group not in items() and conv in items();assert not row(rc).count() and not row(group).count();d=recovery();assert not d.locator('[data-recovered-draft="'+rc+'"]').count() and not d.locator('[data-recovered-draft="'+group+'"]').count();close(d);report('after reload fresh native roster/group authorization clears revoked DM/group drafts without rendering, valid independent text preserved',width=w)
    # Opt out clears storage, does not erase live drafts; disconnect clears opt-in and account scope.
    d=recovery();d.get_by_role('button',name='Turn off and clear saved copies').tap();expect(d.locator('#moot-draft-recovery-current')).to_have_text('Off');assert disk() is None;expect(d).to_contain_text('Current unsent drafts (not saved for reload)');d.locator('[data-recovered-draft="'+conv+'"]').tap();expect(field).to_have_value(first);back();reload();newdm(peer);expect(field).to_have_value('');back();d=recovery();d.get_by_role('button',name='Enable draft recovery').tap();close(d);newdm(peer);field.fill('Old identity local draft');back();assert disk();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();expect(p.get_by_role('dialog')).to_contain_text('Unsent drafts');p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();assert disk() is None;login(p,other,False);d=recovery();expect(d.locator('#moot-draft-recovery-current')).to_have_text('Off');expect(d.get_by_role('button',name='Enable draft recovery')).to_be_disabled();assert disk() is None;close(d);assert 'Old identity local draft' not in p.locator('.moot-chat-list').inner_text();assert not outside and not errors,(outside,errors);ctx.close();report('optout clears only saved copies, live draft remains until reload; explicit disconnect actual warning clears stored identity; new memory-only account cannot enable recovery',width=w)
   if a.previous:
    # Browser-only feature adds no native state or message contract. Actual
    # immediately previous stock writer still sends/replays the same DB.
    old_nonce=uuid.uuid4().hex;body={'conversation':conv,'text':'Previous stock writer ordinary text','client_message_id':old_nonce};s.stop();s.binary=a.previous;s.start();st,r=req(reader,'POST','/messages',body);assert st==200;old_id=r['message']['id'];st,r=req(reader,'POST','/messages',body);assert st==200 and r['message']['id']==old_id;s.stop()
    with sqlite3.connect(s.data/'openmoot.db') as db:assert not db.execute('PRAGMA foreign_key_check').fetchall() and not db.execute("SELECT 1 FROM sqlite_schema WHERE name LIKE '%draft_recovery%' OR name LIKE '%tab_draft%'").fetchall()
    s.binary=a.binary;s.start();assert req(reader,'GET','/messages/'+str(old_id))[1]['message']['text']==body['text'];report('actual immediate previous stock writer same DB original send/replay unchanged, no draft recovery schema; browser downgrade recovery not claimed')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
