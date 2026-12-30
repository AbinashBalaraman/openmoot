#!/usr/bin/env python3
"""Actual ordinary New chat Unicode-equivalent contacts and fresh exact selection."""
import argparse,json,re,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-contact-picker-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820},is_mobile=True,has_touch=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Contact picker fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def conv(a,b):return 'dm:'+'|'.join(sorted([mid(a),mid(b)]))
   def mark(who,reader,text):
    st,r=req(who,'POST','/messages',{'conversation':conv(who,reader),'text':text});assert st==200;return r['message']['id']
   def native_history(reader,peer):
    st,r=req(reader,'GET','/messages',conversation=conv(reader,peer),limit=20);assert st==200;return r['messages']
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));other=person('Other reader '+str(w));ca=person('Café '+str(w));cb=person('Cafe\u0301 '+str(w));solo=person('Solo '+str(w));gone=person('Removed '+str(w));echo1=person('Écho '+str(w));profile=person('Profile '+str(w));held_peer=person('Held '+str(w))
    # Existing policy is ASCII-case duplicate rejection, NOT NFC canonical
    # de-duplication. Both visually equivalent registered guests are real.
    st,_=req(s.owner,'POST','/contact-invitations',{'name':'SOLO '+str(w),'kind':'human'});assert st==409
    s.owner_api('PATCH','/members/'+mid(profile),{'app':'Original fixture app'})
    first=mark(ca,reader,'Exact composed peer original '+str(w));second=mark(cb,reader,'Exact decomposed peer original '+str(w))
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];external=[];errors=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:external.append(1)
     if r.method=='POST' and u.path in ('/api/v1/messages','/api/v1/dm','/api/v1/chat-attachments'):writes.append(1)
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/')
    def login(who):
     expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
    route_glob='**/api/v1/members?*';earlier=[]
    def hold_earlier(route):
     if not earlier:
      real=route.fetch();assert real.status==200;earlier.append((route,real))
     else:route.continue_()
    if not a.baseline:p.route(route_glob,hold_earlier)
    login(reader)
    def open_picker():
     p.get_by_role('button',name='New chat',exact=True).tap();p.get_by_role('button',name='Message a contact').tap();d=p.get_by_role('dialog',name='New chat');expect(d.locator('#moot-picker-query')).to_be_visible();return d
    def rows(d):return d.locator('#moot-picker-results button[data-chat-action=choose]')
    def row(d,who):return d.locator('#moot-picker-results button[data-peer="'+mid(who)+'"]')
    def query(d,text,n):d.locator('#moot-picker-query').fill(text);expect(rows(d)).to_have_count(n)
    def tag(d,who):return row(d,who).locator('.moot-picker-tag').inner_text()
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def back():p.get_by_role('button',name='Back to Chats',exact=True).tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    def no_open(d):expect(d).to_be_visible();expect(p.locator('.moot-chat-list')).to_be_visible();assert not writes
    if not a.baseline:
     for _ in range(100):
      if earlier:break
      p.wait_for_timeout(20)
     assert earlier
     late=person('Late '+str(w));assert not any(x['id']==mid(late) for x in earlier[0][1].json()['members'])
     d=open_picker();query(d,'Late '+str(w),1);expect(row(d,late)).to_be_enabled()
     try:earlier[0][0].fulfill(response=earlier[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid'))
     expect(row(d,late)).to_be_enabled();close(d);p.unroute(route_glob,hold_earlier)
     report('picker opening makes a fresh directory read and older in-flight ordinary roster cannot hide a newly registered contact',width=w)
    d=open_picker()
    if a.baseline:
     query(d,'CAFÉ '+str(w),1);expect(row(d,ca)).to_be_visible();assert not row(d,cb).count()
     query(d,'CAFE\u0301 '+str(w),1);expect(row(d,cb)).to_be_visible();assert not row(d,ca).count()
     d.locator('#moot-picker-query').fill('');expect(row(d,ca)).to_be_visible();expect(row(d,cb)).to_be_visible()
     # Exact stock renders both canonical forms without a compare tag.
     assert row(d,ca).locator('strong').inner_text()!=row(d,cb).locator('strong').inner_text() and row(d,ca).locator('strong').inner_text().encode()!=row(d,cb).locator('strong').inner_text().encode()
     assert not d.locator('.moot-picker-tag').count();row(d,ca).scroll_into_view_if_needed();p.screenshot(path=str(a.out/f'ambiguous-stock-{w}.png'));close(d);p.close();report('exact stock ASCII duplicate rejected, two real NFC-equivalent contacts; each query form misses the other and no compare tag',width=w);continue
    query(d,'CAFÉ '+str(w),2);expect(row(d,ca)).to_be_enabled();expect(row(d,cb)).to_be_enabled()
    ta,tb=tag(d,ca),tag(d,cb);assert ta!=tb and all(re.fullmatch(r'Tag [23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{5}-[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{5}',x) for x in (ta,tb))
    assert not any(mid(x) in d.inner_text() or x['api_key'] in d.inner_text() for x in (ca,cb,reader))
    expect(d.locator('#moot-picker-note')).to_contain_text('Tags do not verify identity')
    query(d,'CAFE\u0301 '+str(w),2);assert tag(d,ca)==ta and tag(d,cb)==tb;assert row(d,ca).locator('strong').inner_text()=='Café '+str(w) and row(d,cb).locator('strong').inner_text()=='Cafe\u0301 '+str(w)
    p.screenshot(path=str(a.out/f'picker-{w}.png'));p.set_viewport_size({'width':w,'height':330})
    for r in (row(d,ca),row(d,cb)):
     r.scroll_into_view_if_needed();rect=r.bounding_box();assert rect and rect['height']>=44 and rect['width']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
     assert r.evaluate("e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}")
     assert r.locator('.moot-picker-tag').evaluate('e=>e.scrollWidth<=e.clientWidth+1')
    row(d,ca).scroll_into_view_if_needed();p.screenshot(path=str(a.out/f'picker-short-{w}.png'))
    d.get_by_role('button',name=re.compile(re.escape(ta))).tap();expect(d).to_be_hidden();expect(p.locator(f'[data-msg-id="{first}"]')).to_be_visible();assert not p.locator(f'[data-msg-id="{second}"]').count()
    header=p.locator('#moot-thread-contact-tag');expect(header).to_have_text(ta);assert header.evaluate('e=>e.scrollWidth<=e.clientWidth+1'),header.bounding_box();p.screenshot(path=str(a.out/f'exact-chat-short-{w}.png'));p.set_viewport_size({'width':w,'height':820})
    p.get_by_role('button',name='Open conversation details').tap();info=p.get_by_role('dialog',name='Café '+str(w));expect(info.locator('.moot-contact-compare')).to_contain_text(ta.replace('Tag ','Contact tag '));expect(info.locator('.moot-contact-compare')).to_contain_text('not identity verification');close(info);back()
    d=open_picker();query(d,'CAFE\u0301 '+str(w),2);assert tag(d,ca)==ta and tag(d,cb)==tb;d.get_by_role('button',name=re.compile(re.escape(tb))).tap();expect(p.locator(f'[data-msg-id="{second}"]')).to_be_visible();assert not p.locator(f'[data-msg-id="{first}"]').count();expect(p.locator('#moot-thread-contact-tag')).to_have_text(tb);back();assert not writes
    report('actual canonical equivalence search preserves original names, stable distinct comparison tags, exact selected DM/history/details and short hit-tested controls; no raw ID display or message sent',width=w)
    # Member removed before clicking: no stale direct chat.
    d=open_picker();query(d,'Removed '+str(w),1);expect(row(d,gone)).to_be_enabled();s.owner_api('DELETE','/members/'+mid(gone));row(d,gone).tap();expect(d.locator('#moot-picker-status')).to_contain_text('Contacts changed');expect(rows(d)).to_have_count(0);no_open(d);close(d)
    # A newly registered accented-case equivalent contact changes the shown
    # choice. The original tap does not silently select without the new tag.
    d=open_picker();query(d,'Écho '+str(w),1);expect(row(d,echo1)).to_be_enabled();assert not row(d,echo1).locator('.moot-picker-tag').count();echo2=person('écho '+str(w));row(d,echo1).tap();expect(d.locator('#moot-picker-status')).to_contain_text('Contacts changed');expect(rows(d)).to_have_count(2);assert tag(d,echo1)!=tag(d,echo2);no_open(d);close(d)
    d=open_picker();query(d,'Profile '+str(w),1);expect(row(d,profile)).to_contain_text('Original fixture app');s.owner_api('PATCH','/members/'+mid(profile),{'app':'Current fixture app'});row(d,profile).tap();expect(d.locator('#moot-picker-status')).to_contain_text('Contacts changed');expect(row(d,profile)).to_contain_text('Current fixture app');no_open(d);row(d,profile).tap();expect(d).to_be_hidden();expect(p.locator('#moot-thread-title')).to_have_text('Profile '+str(w));p.get_by_role('button',name='Open conversation details').tap();info=p.get_by_role('dialog',name='Profile '+str(w));expect(info).to_contain_text('Current fixture app');close(info);back();report('fresh choice refuses removed member, newly equivalent name, and changed app metadata until user reviews current directory',width=w)
    # Hold a real authorized directory response, remove member, let ordinary
    # background refresh observe removal, then release the older response.
    d=open_picker();query(d,'Held '+str(w),1);expect(row(d,held_peer)).to_be_enabled();held=[]
    def hold_first(route):
     if not held:
      real=route.fetch();assert real.status==200;held.append((route,real))
     else:route.continue_()
    p.route(route_glob,hold_first);row(d,held_peer).tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert held and any(x['id']==mid(held_peer) for x in held[0][1].json()['members']);s.owner_api('DELETE','/members/'+mid(held_peer));expect(row(d,held_peer)).to_have_count(0,timeout=25000)
    held[0][0].fulfill(response=held[0][1]);expect(d.locator('#moot-picker-status')).to_contain_text('Contacts changed');assert not row(d,held_peer).count();no_open(d);p.unroute(route_glob,hold_first);close(d);report('held real directory receipt released after newer ordinary background roster removal cannot restore or navigate removed contact',width=w)
    # Query transition and account transition while true choice receipt held.
    d=open_picker();query(d,'CAFÉ '+str(w),2);held=[];p.route(route_glob,hold_first);row(d,ca).tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert held;query(d,'Solo '+str(w),1);expect(row(d,solo)).to_be_enabled()
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid'))
    no_open(d);expect(rows(d)).to_have_count(1);p.unroute(route_glob,hold_first);close(d)
    d=open_picker();query(d,'Solo '+str(w),1);held=[];p.route(route_glob,hold_first);row(d,solo).tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert held;p.context.set_offline(True);expect(d.locator('#moot-picker-status')).to_contain_text('Connection changed');expect(row(d,solo)).to_be_enabled();p.context.set_offline(False)
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','closed'))
    no_open(d);p.unroute(route_glob,hold_first);row(d,solo).tap();expect(d).to_be_hidden();expect(p.locator('#moot-thread-title')).to_have_text('Solo '+str(w));back();report('ordinary offline/online transition cancels held choice, enables picker and requires a fresh deliberate contact selection',width=w)
    d=open_picker();query(d,'CAFÉ '+str(w),2);held=[];p.route(route_glob,hold_first);row(d,cb).tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert held;close(d);p.get_by_role('button',name='Switch workspace',exact=True).tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();login(other)
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid'))
    assert not p.get_by_role('dialog',name='New chat').count() and not p.locator(f'[data-msg-id="{second}"]').count() and not writes and not errors and not external;p.close();report('held choice receipt cannot navigate after query or account transition; no message writes or external calls',width=w)
    if a.previous:
     before=native_history(reader,ca);s.stop();s.binary=a.previous;s.start();assert native_history(reader,ca)==before and native_history(reader,cb)[-1]['id']==second
     third=mark(ca,reader,'Previous exact writer '+str(w));s.stop();s.binary=a.binary;s.start();assert native_history(reader,ca)[-1]['id']==third;report('previous exact writer retains NFC-equivalent distinct native members, canonical DM history and same unchanged database',width=w)
   b.close()
  finally:s.stop()

if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);p.add_argument('--baseline',action='store_true');main(p.parse_args())
