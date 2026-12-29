#!/usr/bin/env python3
"""Actual cross-zone meeting draft binding; previous native writer compatibility."""
import argparse,json,tempfile
from datetime import datetime,timezone
from zoneinfo import ZoneInfo
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(name,**kw):print(json.dumps(dict(check=name,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-meeting-binding-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server'])
   # Choose a real room-local hour outside default check-ins, and a browser
   # zone on another local date; existing open runs intentionally survive a
   # settings change, so never assume disabling future slots closes them.
   now=datetime.now(timezone.utc);zones=['UTC','Pacific/Kiritimati','Pacific/Pago_Pago','America/Los_Angeles','Asia/Kolkata']
   room_zone=next(z for z in zones if now.astimezone(ZoneInfo(z)).hour<8 or now.astimezone(ZoneInfo(z)).hour>=18)
   browser_zone=next(z for z in zones if now.astimezone(ZoneInfo(z)).date()!=now.astimezone(ZoneInfo(room_zone)).date())
   own=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True,timezone_id=browser_zone);own.goto(s.origin+'/');own.get_by_label('Workspace name').fill('Cross-zone meeting fixture');own.get_by_label('Your name').fill('Fixture owner');own.get_by_label('Time zone').fill(room_zone);own.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());own.get_by_role('button',name='Create workspace').click();expect(own.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   # Isolate deliberate ad-hoc sessions rather than default check-in timings.
   s.owner_api('PATCH','/settings',{'checkins':{'on':False},'meetings':[]})
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def start(n):return s.owner_api('POST','/meeting/start',{'name':n,'minutes':20})['meeting']
   def end(key):return s.owner_api('POST','/meeting/end',{'meeting':key})
   def current():return s.owner_api('GET','/state')['today']['open']
   assert current() is None,'fixture requires no pre-existing open scheduled run'
   def page(who,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,timezone_id=browser_zone,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();p.locator('button[data-conversation="room"]').click();p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('dialog',name='Room information').get_by_role('button',name='Meeting history & schedule',exact=True).tap();expect(p.locator('#app')).to_have_attribute('data-tab','today');return p
   saved=[]
   for w,scheme in ((320,'dark'),(390,'light')):
    guest=person('Contributor '+str(w));aa=start('Meeting A '+str(w));p=page(guest,w,scheme);expect(p.get_by_role('heading',name=aa['name'],exact=True)).to_be_visible();f=p.locator('#update-input');post=p.locator('form[data-form=update] button[type=submit]');p.get_by_role('button',name='Post an update',exact=True).tap();body='Update intended only for A '+str(w)+' தமிழ் 🌿';f.fill(body);expect(f).to_be_focused()
    writes=[];p.on('request',lambda r:writes.append(r.post_data_json) if r.method=='POST' and '/meeting/update' in r.url else None)
    end(aa['key']);bb=start('Meeting B '+str(w));expect(p.get_by_role('heading',name=aa['name'],exact=True)).to_be_visible()
    with p.expect_response(lambda r:'/meeting/update-bound?' in r.url and r.request.method=='POST') as rejected:post.tap()
    assert rejected.value.status==409;expect(p.get_by_role('heading',name=bb['name'],exact=True)).to_be_visible();expect(f).to_have_value(body);expect(post).to_be_disabled();assert writes==[{'text':body,'session':aa['key']}] and not current()['updates']
    expect(p.locator('.om-update-target-review')).to_contain_text(aa['name']);expect(p.locator('.om-update-target-review')).to_contain_text(bb['name']);p.screenshot(path=str(a.out/f'stale-review-{w}.png'))
    review=p.get_by_role('button',name='Review for current session');review.tap();d=p.get_by_role('dialog',name='Review update target');expect(d).to_contain_text(aa['name']);expect(d).to_contain_text(bb['name']);expect(d).to_contain_text(bb['day']);expect(d).to_contain_text('not posted until you press Post');d.get_by_role('button',name='Cancel').tap();expect(post).to_be_disabled();assert len(writes)==1
    review.tap();d=p.get_by_role('dialog',name='Review update target');confirm=d.get_by_role('button',name='Use current session');p.set_viewport_size({'width':w,'height':330});p.wait_for_timeout(100);rect=confirm.bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
    assert confirm.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}")
    p.screenshot(path=str(a.out/f'retarget-{w}.png'));confirm.tap();p.set_viewport_size({'width':w,'height':820});expect(post).to_be_enabled();expect(f).to_have_value(body);assert len(writes)==1
    with p.expect_response(lambda r:'/meeting/update-bound?' in r.url and r.request.method=='POST') as accepted:post.tap()
    assert accepted.value.status==200 and accepted.value.json()['update']['key']==bb['key'];expect(f).to_have_value('');assert [u['body'] for u in current()['updates']]==[body]
    report('actual stale A blocked, named date/time room-zone B review, Cancel no write, explicit retarget then B only',width=w,geometry=rect,room_zone=room_zone,browser_zone=p.evaluate('Intl.DateTimeFormat().resolvedOptions().timeZone'))
    # While native B update is already committed and acknowledgement held,
    # preserve a newly typed update and its exact B binding.
    f.fill('First update during B');held=[]
    def hold(r):
     if r.request.method=='POST' and not held:
      real=r.fetch();assert real.status==200;held.append((r,real))
     else:r.continue_()
    p.route('**/api/v1/meeting/update-bound?*',hold);post.tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1;f.fill('Newer unsent update in B தமிழ்');f.focus();f.evaluate('e=>e.setSelectionRange(2,6)');p.evaluate("window.oldUpdateField=document.getElementById('update-input')");rr,rs=held[0];rr.fulfill(response=rs);p.unroute('**/api/v1/meeting/update-bound?*',hold)
    p.wait_for_function("()=>document.getElementById('update-input')!==window.oldUpdateField");expect(f).to_have_value('Newer unsent update in B தமிழ்');expect(post).to_be_enabled();assert f.evaluate('e=>[e.selectionStart,e.selectionEnd]')==[2,6]
    end(bb['key']);p.get_by_role('heading',name=bb['name'],exact=True).focus()
    # The exact bound attempt rejects closed B; no current session still
    # shows the local draft, no field loss.
    with p.expect_response(lambda r:'/meeting/update-bound?' in r.url and r.request.method=='POST') as closed:post.tap()
    assert closed.value.status==409;expect(f).to_have_value('Newer unsent update in B தமிழ்');expect(post).to_be_disabled();expect(p.locator('.om-update-target-review')).to_contain_text('No session is currently open')
    cc=start('Meeting C '+str(w))
    # Ordinary manual navigation opens refreshed Meetings, draft stays B;
    # no target change or write merely because C has opened.
    p.get_by_role('button',name='Back to Chats').tap();p.locator('button[data-conversation="room"]').click();p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('dialog',name='Room information').get_by_role('button',name='Meeting history & schedule',exact=True).tap()
    expect(p.get_by_role('heading',name=cc['name'],exact=True)).to_be_visible(timeout=30000);expect(f).to_have_value('Newer unsent update in B தமிழ்');expect(post).to_be_disabled()
    assert not current()['updates']
    # Retarget review while C is visible, but actual current changes to D
    # before user confirms. Fresh check refuses C; no hidden retarget.
    review=p.get_by_role('button',name='Review for current session');review.tap();d=p.get_by_role('dialog',name='Review update target');expect(d).to_contain_text(cc['name']);end(cc['key']);dd=start('Meeting D '+str(w));d.get_by_role('button',name='Use current session').tap();expect(d).not_to_be_visible();expect(p.get_by_role('heading',name=dd['name'],exact=True)).to_be_visible();expect(f).to_have_value('Newer unsent update in B தமிழ்');expect(post).to_be_disabled();assert not current()['updates']
    report('delayed successful response preserves newer text/selection, no-open draft visible, new session change during review never silently retargets',width=w)
    # Retarget D and normal post. Existing legacy unkeyed API still works.
    review.tap();p.get_by_role('dialog',name='Review update target').get_by_role('button',name='Use current session').tap();expect(post).to_be_enabled();post.tap();expect(f).to_have_value('');assert current()['updates'][-1]['body']=='Newer unsent update in B தமிழ்'
    st,r=req(guest,'POST','/meeting/update',{'text':'Legacy unkeyed current'});assert st==200 and r['update']['key']==dd['key']
    st,_=req(guest,'POST','/meeting/update-bound',{'session':aa['key'],'text':'Not old A'});assert st==409
    end(dd['key']);saved.append((guest,dd['key']));p.close()
    report('ordinary current bound update and old unkeyed native update preserved; old exact key rejects without write',width=w)
   if a.previous:
    guest,key=saved[-1];s.stop();s.binary=a.previous;s.start()
    # Prior writer can read new bound updates by existing exact closed-run API.
    assert len(req(guest,'GET','/meetings/history/'+key)[1]['updates'])==2
    old=start('Prior writer meeting');st,r=req(guest,'POST','/meeting/update',{'text':'Prior exact writer unkeyed'});assert st==200 and r['update']['key']==old['key']
    s.stop();s.binary=a.binary;s.start();assert current()['key']==old['key'] and current()['updates'][0]['body']=='Prior exact writer unkeyed'
    assert req(guest,'POST','/meeting/update-bound',{'session':old['key'],'text':'New writer bound'})[0]==200;end(old['key'])
    report('actual previous writer reads bound updates and appends to same existing schema, new writer continues same run')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
