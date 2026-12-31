#!/usr/bin/env python3
"""Ordinary typed @ selection and exact native/previous-writer receipt checks."""
import argparse,base64,importlib.util,json,subprocess,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='typed-mention-qa-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1']);p=b.new_page(viewport={'width':390,'height':820});p.goto(s.origin+'/');p.get_by_label('Workspace name').fill('Mention fixture');p.get_by_label('Your name').fill('Fixture owner');p.get_by_label('Time zone').fill('UTC');p.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());p.get_by_role('button',name='Create workspace').click();expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());p.close();oid=s.owner_api('GET','/state')['viewer']['id']
   def person(name,kind='agent'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200,(st,raw);return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id'] if 'member' in who else oid
   def token(who):return 'tag@{'+mid(who)+'}'
   def send(who,conv,text):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text});assert st==200;return r['message']
   def receipt(who,m,instance):return req(who,'POST','/agent-notifications/receipt',{'instance_id':instance,'event_id':f"openmoot:{s.owner['room_code']}:{mid(who)}:message:{m['id']}",'conversation':m['conversation'],'message_id':m['id'],'kind':'mention'})[0]
   def checkin(who,instance):assert req(who,'POST','/agent-notifications/check-in',{'instance_id':instance,'mode':'receiver'})[0]==200
   for w,scheme in ((320,'dark'),(390,'light')):
    target=person('Straße '+str(w));peer=person('STRASSE '+str(w));decoy=person('{'+mid(target)+'}');same1=person('Café '+str(w));same2=person('Cafe\u0301 '+str(w));other=person('Outside '+str(w));human=person('Human '+str(w),'human');tamil=person('தமிழ் '+str(w));outsider=person('Removed '+str(w));who=[target,peer,decoy,same1,same2,other,tamil,outsider];instances=[f'fixture{w}-{i}' for i in range(len(who))]
    for agent,instance in zip(who,instances):checkin(agent,instance)
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Mention group '+str(w),'member_ids':[mid(target),mid(peer),mid(decoy),mid(same1),mid(same2),mid(human),mid(tamil),mid(outsider)]})['group']['id'];channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Mention channel '+str(w),'member_ids':[mid(target),mid(human)]})['group']['id'];anchor=send(peer,group,'Reply anchor');dm='dm:'+'|'.join(sorted([oid,mid(human)]));send(human,dm,'DM anchor')
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];outside=[];errors=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json if r.post_data else None,r.method))
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/')
    def login(x):
     p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(x['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    field=p.locator('#moot-compose-text');panel=p.locator('#moot-mention-panel');options=panel.locator('#moot-mention-options');tagline=p.locator('#moot-draft-tags');notice=panel.locator('#moot-mention-status')
    def row(cid):return p.locator('.moot-chat-list button[data-conversation="'+cid+'"]')
    def openchat(cid):expect(row(cid)).to_be_visible();row(cid).tap();expect(field).to_be_visible();p.wait_for_timeout(350)
    def back():p.get_by_role('button',name='Back to Chats').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    def type_text(text):field.fill('');field.focus();p.keyboard.insert_text(text);assert field.input_value()==text
    def choice(x):return options.locator('[data-mention-id="'+mid(x)+'"]')
    def select(x):expect(choice(x)).to_be_visible();choice(x).tap();expect(panel).to_be_hidden()
    def posted(conv):return [body for path,body,method in writes if method=='POST' and path=='/api/v1/messages' and body.get('conversation')==conv]
    def last(conv):return req(s.owner,'GET','/messages',conversation=conv,limit=100)[1]['messages'][-1]
    def submit():p.locator('#moot-send').tap();expect(field).to_have_value('')
    login(s.owner);openchat(group);msg=p.locator(f'[data-msg-id="{anchor["id"]}"]');msg.locator('.msg-text').tap();msg.locator('.moot-message-menu').get_by_role('button',name='Reply',exact=True).tap();expect(p.locator('#moot-reply')).to_contain_text('Reply anchor');
    type_text('mail@example.com');expect(panel).to_be_hidden();type_text('Please @Str');expect(panel).to_be_visible();expect(choice(target)).to_be_visible();expect(choice(peer)).to_be_visible();assert not choice(other).count();assert mid(target) not in options.inner_text() and mid(peer) not in options.inner_text();count=len(posted(group));select(target);expect(field).to_have_value('Please '+token(target)+' ');expect(tagline).to_contain_text('Straße '+str(w));expect(tagline).not_to_contain_text(peer['member']['name']);assert len(posted(group))==count;expect(p.locator('#moot-reply')).to_contain_text('Reply anchor');
    # The selected identity is stable across a real rename before Send.
    s.owner_api('PATCH','/members/'+mid(target),{'name':'Renamed target '+str(w)});submit();m=last(group);assert m['text']=='Please '+token(target) and m['reply_to']==anchor['id'];assert [receipt(x,m,i) for x,i in zip(who[:3],instances[:3])]==[200,404,404];bubble=p.locator(f'[data-msg-id="{m["id"]}"]');expect(bubble.locator('.msg-text .moot-message-mention span')).to_have_text('@Renamed target '+str(w),timeout=25000);assert token(target) not in bubble.locator('.msg-text').inner_text();report('typed @ actual exact selection with same-casefold names, hidden outsider absent, no implicit send, original reply retained, renamed target only native receipt; unchanged literal wire and readable current tag',width=w)
    type_text('@café');expect(choice(same1)).to_be_visible();expect(choice(same2)).to_be_visible();assert choice(same1).get_attribute('aria-label')!=choice(same2).get_attribute('aria-label');p.set_viewport_size({'width':w,'height':330});choice(same2).scroll_into_view_if_needed();box=choice(same2).bounding_box();assert box and box['height']>=44 and choice(same2).evaluate('e=>{let r=e.getBoundingClientRect(),h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}'),box;for_tag=choice(same2).locator('small');assert for_tag.evaluate('e=>{const r=e.getBoundingClientRect(),l=e.closest(\"#moot-mention-options\").getBoundingClientRect(),p=e.closest(\"#moot-mention-panel\").getBoundingClientRect(),c=e.closest(\".moot-compose-context\").getBoundingClientRect();return r.top>=Math.max(0,l.top,p.top,c.top)-1&&r.bottom<=Math.min(innerHeight,l.bottom,p.bottom,c.bottom)+1}');dismiss=p.locator('#moot-mention-dismiss');dbox=dismiss.bounding_box();assert dbox and dbox['height']>=44 and dismiss.evaluate('e=>{let r=e.getBoundingClientRect(),h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}'),dbox;p.screenshot(path=str(a.out/f'mention-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});select(same2);expect(field).to_have_value(token(same2)+' ');submit();m=last(group);assert [receipt(x,m,i) for x,i in zip(who[3:5],instances[3:5])]==[404,200];report('NFC case-insensitive typed search shows both visually equivalent contacts with distinct comparison tags, short 44px actual hit target, second exact native receipt only',width=w)
    # Real Chromium composition event and final committed Unicode input;
    # no picker selection/send during unfinished IME composition.
    type_text('@');cdp=p.context.new_cdp_session(p);before=len(posted(group));cdp.send('Input.imeSetComposition',{'text':'த','selectionStart':1,'selectionEnd':1});expect(field).to_have_value('@த');expect(panel).to_be_hidden();expect(p.locator('#moot-send')).to_be_disabled();assert len(posted(group))==before;cdp.send('Input.insertText',{'text':'தமிழ்'});expect(field).to_have_value('@தமிழ்');cdp.detach();assert len(posted(group))==before;expect(choice(tamil)).to_be_visible();select(tamil);expect(field).to_have_value(token(tamil)+' ');submit();assert receipt(tamil,last(group),instances[6])==200;report('IME composition prevents suggestion/send until committed Unicode, Tamil typed query exact contact native receipt',width=w)
    # Trusted keyboard selects the explicitly highlighted exact result,
    # never submits a message or the current composer draft.
    type_text('Punctuation: (@caf');expect(choice(same1)).to_be_visible();expect(choice(same2)).to_be_visible();before=len(posted(group));p.keyboard.press('ArrowDown');selected=options.locator('[aria-selected=true]');expect(selected).to_have_count(1);chosen=selected.get_attribute('data-mention-id');p.keyboard.press('Enter');expect(panel).to_be_hidden();expect(field).to_have_value('Punctuation: (tag@{'+chosen+'} ');assert len(posted(group))==before;field.fill('');report('actual keyboard ArrowDown/Enter explicitly inserts exact contact token at punctuation, no send',width=w)
    # Held lookup, then the user changes the draft and caret. A late prior
    # lookup must not insert into the replacement draft or dispatch anything.
    type_text('@café');expect(choice(same1)).to_be_visible();held=[]
    def hold_roster(route):
     if not held:held.append((route,route.fetch()))
     else:route.continue_()
    p.route('**/api/v1/members?*',hold_roster);choice(same1).tap()
    for _ in range(60):
     if held:break
     p.wait_for_timeout(100)
    assert held;field.fill('Replacement draft '+str(w));
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
    p.unroute('**/api/v1/members?*',hold_roster);expect(panel).to_be_hidden();expect(field).to_have_value('Replacement draft '+str(w));assert len(posted(group))==before;report('held exact roster and newer user draft invalidate old pending choice, no stale insertion or implicit send',width=w)
    type_text('@café');expect(choice(same1)).to_be_visible();held=[];p.route('**/api/v1/members?*',hold_roster);choice(same1).tap()
    for _ in range(60):
     if held:break
     p.wait_for_timeout(100)
    assert held;s.owner_api('PATCH','/members/'+mid(same1),{'name':'Renamed equivalent '+str(w)});held[0][0].fulfill(response=held[0][1]);p.unroute('**/api/v1/members?*',hold_roster);expect(notice).to_contain_text('Contacts changed');expect(field).to_have_value('@café');expect(choice(same1)).to_have_count(0);assert len(posted(group))==before;type_text('@Renamed equivalent');expect(choice(same1)).to_be_visible();select(same1);expect(field).to_have_value(token(same1)+' ');field.fill('');report('held stale contact name then real rename during review refuses prior exact choice, current query/identity must be selected afresh',width=w)
    # Ordinary attachment caption uses the exact same picker, with actual
    # native bytes and receipt. Editing later shows literal unchanged wire.
    asset=Path(tmp)/('caption-'+str(w)+'.txt');asset.write_bytes(b'local tagged caption bytes')
    with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
    fc.value.set_files(str(asset));expect(p.locator('#moot-file-draft')).to_be_visible();type_text('Caption @தமிழ்');expect(choice(tamil)).to_be_visible();p.set_viewport_size({'width':w,'height':330});choice(tamil).scroll_into_view_if_needed();assert choice(tamil).evaluate('e=>{let r=e.getBoundingClientRect(),h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}'),choice(tamil).bounding_box();report('short screen attachment+mention exact hit target',width=w);p.screenshot(path=str(a.out/f'caption-mention-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});select(tamil);caption='Caption '+token(tamil);expect(field).to_have_value(caption+' ');p.locator('#moot-send').tap();expect(field).to_have_value('');m=last(group);assert m['text']==caption and m['attachment']['name']==asset.name and receipt(tamil,m,instances[6])==200
    st,raw=s.request('GET','/api/v1/chat-attachments/'+str(m['id'])+'/download?'+urlencode({'room':s.owner['room_code'],'conversation':group}),key=s.owner['api_key']);assert st==200 and raw==asset.read_bytes();bubble=p.locator(f'[data-msg-id="{m["id"]}"]');expect(bubble.locator('.msg-text .moot-message-mention span')).to_have_text('@தமிழ் '+str(w));assert token(tamil) not in bubble.locator('.msg-text').inner_text();bubble.locator('.moot-message-menu > summary').tap();bubble.locator('.moot-message-menu').get_by_role('button',name='Edit caption').tap();edit=p.get_by_role('dialog',name='Edit caption');expect(edit.locator('#moot-edit-text')).to_have_value(caption);edit.get_by_role('button',name='Close',exact=True).tap();expect(edit).to_be_hidden();report('ordinary actual attachment caption exact token, native bytes unchanged and correct quiet receipt; current editor exposes literal unchanged caption',width=w)
    type_text('Before @Rem');expect(choice(outsider)).to_be_visible();held=[]
    def hold(route):
     if not held:held.append((route,route.fetch()))
     else:route.continue_()
    p.route('**/api/v1/chat-groups?*',hold);choice(outsider).tap()
    for _ in range(60):
     if held:break
     p.wait_for_timeout(100)
    assert held;s.owner_api('DELETE','/chat-groups/'+group+'/members/'+mid(outsider));held[0][0].fulfill(response=held[0][1]);p.unroute('**/api/v1/chat-groups?*',hold);expect(notice).to_contain_text('Contacts changed');expect(field).to_have_value('Before @Rem');expect(choice(outsider)).to_have_count(0,timeout=25000);p.keyboard.press('Escape');expect(panel).to_be_hidden();expect(field).to_have_value('Before @Rem');report('held exact group roster then real recipient revoke refuses stale selection, preserves draft and current no outsider',width=w)
    field.fill('Icon draft ');field.focus();field.evaluate('e=>e.setSelectionRange(e.value.length,e.value.length)');p.locator('#moot-compose-mention').tap();expect(panel).to_be_visible();select(human);expect(field).to_have_value('Icon draft '+token(human)+' ');expect(tagline).to_contain_text('Human '+str(w));field.fill('Left unchanged');back();openchat(dm);type_text('@Human');expect(panel).to_be_hidden();expect(p.locator('#moot-compose-mention')).to_be_hidden();back();openchat(group);expect(field).to_have_value('Left unchanged');back();openchat(channel);type_text('@Renamed');expect(choice(target)).to_be_visible();assert not choice(peer).count();select(target);submit();assert receipt(target,last(channel),instances[0])==200;report('icon shares exact picker, independent chat draft preserved, DM no tag picker, channel creator only current subscribers and exact receipt',width=w)
    assert not outside and not errors,(outside,errors);p.close()
    # Viewer has a read-only channel subscription, cannot open or send tags.
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme);p.goto(s.origin+'/');field=p.locator('#moot-compose-text');panel=p.locator('#moot-mention-panel');login(human);openchat(channel);expect(field).to_be_disabled();expect(panel).to_be_hidden();expect(p.locator('#moot-compose-mention')).to_be_hidden();p.close();report('channel subscriber actual ordinary composer read-only and no mention picker',width=w)
    # Bare stable token decoy reservation current, prefixed wire old-safe.
    bare=send(s.owner,'room','Bare @{'+mid(target)+'}');assert [receipt(x,bare,i) for x,i in zip(who[:3],instances[:3])]==[200,404,404]
    if a.previous:
     s.stop();s.binary=a.previous;s.start();old=send(s.owner,'room','Previous '+token(target));assert [receipt(x,old,i) for x,i in zip(who[:3],instances[:3])]==[200,404,404];old_bare=send(s.owner,'room','Old bare @{'+mid(target)+'}');assert [receipt(x,old_bare,i) for x,i in zip(who[:3],instances[:3])]==[200,404,200];s.stop();s.binary=a.binary;s.start();report('actual previous same DB prefixed stable wire safe exact target, old bare decoy defect reproduced without claiming rollback safety; current bare fixed',width=w)
   # Independent current and previous exact bridge code, no callback/process.
   current=Path('scripts/agent-bridge.py').resolve();previous=Path(tmp)/'old-bridge.py'
   if a.previous_bridge:previous.write_bytes(a.previous_bridge.read_bytes())
   elif a.previous:previous.write_bytes(subprocess.check_output(['git','show','70e19564b6012162cef51d1096b4d6523d95d06a:scripts/agent-bridge.py']))
   def load(path):spec=importlib.util.spec_from_file_location('fixture_bridge_'+path.stem,path);mod=importlib.util.module_from_spec(spec);spec.loader.exec_module(mod);return mod
   for mod,fix in [(load(current),True)]+([(load(previous),False)] if previous.exists() else []):
    roster=[x['member'] for x in who];m={'conversation':'room','author_id':oid,'text':'Check '+token(target)};assert [mod.address_message(m,mid(x),roster,'mentions') for x in who[:3]]==['mention',None,None];m['text']='Check @{'+mid(target)+'}';assert [mod.address_message(m,mid(x),roster,'mentions') for x in who[:3]]==['mention',None,None if fix else 'mention'];assert all(mod.address_message(m,mid(x),roster,'all')=='group_message' for x in who[:3]);
   report('actual current'+(' and exact previous' if previous.exists() else '')+' bridge classifier prefixed stable target only; current bare reserved, default all-awareness unchanged (no real callback)')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);p.add_argument('--previous-bridge',type=Path);main(p.parse_args())
