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
   def show_end(p,name):
    p.get_by_text('Meeting controls',exact=True).tap();p.get_by_role('button',name='End meeting',exact=True).tap();d=p.get_by_role('dialog',name='End '+name);expect(d).to_be_visible();return d
   def exact_closed(key):
    return next(x for x in s.owner_api('GET','/state')['today']['meetings'] if x['key']==key and x['status']=='closed')
   for w,scheme in ((320,'dark'),(390,'light')):
    aa=start('End A '+str(w));p=page(s.owner,w,scheme);expect(p.get_by_role('heading',name=aa['name'],exact=True)).to_be_visible();p.get_by_role('button',name='Post an update',exact=True).tap();p.locator('#update-input').fill('Unsent update for A '+str(w));d=show_end(p,aa['name']);expect(d).to_contain_text(aa['day']);expect(d).to_contain_text(room_zone);d.locator('#em-summary').fill('Summary A '+str(w))
    p.set_viewport_size({'width':w,'height':330});confirm=d.get_by_role('button',name='End meeting');cancel=d.get_by_role('button',name='Keep it open');p.wait_for_timeout(100)
    for control in (confirm,cancel):
     rect=control.bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
     assert control.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}")
    p.screenshot(path=str(a.out/f'confirm-{w}.png'));end(aa['key']);bb=start('End B '+str(w))
    with p.expect_response(lambda r:'/meeting/end?' in r.url and r.request.method=='POST') as rejected:confirm.tap()
    assert rejected.value.status==409 and rejected.value.request.post_data_json['meeting']==aa['key'];status=d.locator('.om-meeting-end-status');expect(status).to_contain_text(aa['name']+' is closed');expect(status).to_contain_text('differs');expect(confirm).not_to_be_visible();assert current()['key']==bb['key'];expect(p.locator('#app h2').filter(has_text=bb['name'])).to_be_visible();expect(d.locator('#em-summary')).to_have_value('Summary A '+str(w));done=d.get_by_role('button',name='Done');rect=done.bounding_box();status_rect=status.bounding_box();p.screenshot(path=str(a.out/f'stale-short-{w}.png'));assert rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330 and status_rect['y']>=0 and status_rect['y']+status_rect['height']<=330,(rect,status_rect);assert done.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}");done.tap();p.set_viewport_size({'width':w,'height':820});expect(p.locator('#update-input')).to_have_value('Unsent update for A '+str(w));expect(p.locator('form[data-form=update] button[type=submit]')).to_be_disabled();report('stale held confirmation remains exact A, native409, current closed readback and no B write; short actual controls',width=w)
    d=show_end(p,bb['name']);d.locator('#em-summary').fill('Committed B '+str(w));writes=[]
    def lose(r):
     real=r.fetch();assert real.status==200;writes.append(r.request.post_data_json);r.abort('failed')
    p.route('**/api/v1/meeting/end?*',lose);d.get_by_role('button',name='End meeting').tap();expect(d.locator('.om-meeting-end-status')).to_contain_text('stored summary matches your text');expect(d.get_by_role('button',name='End meeting')).not_to_be_visible();assert len(writes)==1 and exact_closed(bb['key'])['summary']=='Committed B '+str(w);assert current() is None
    p.screenshot(path=str(a.out/f'receipt-{w}.png'));p.unroute('**/api/v1/meeting/end?*',lose);d.get_by_role('button',name='Done').tap();report('committed response lost: authorized exact status proof, no retry and no identity claim',width=w)
    cc=start('End C '+str(w));p.close();p=page(s.owner,w,scheme);d=show_end(p,cc['name']);d.locator('#em-summary').fill('C retained draft '+str(w));writes=[]
    def fail(r):writes.append(r.request.post_data_json);r.abort('failed')
    p.route('**/api/v1/meeting/end?*',fail);p.route('**/api/v1/state?*',lambda r:r.abort('failed'));p.set_viewport_size({'width':w,'height':330});d.get_by_role('button',name='End meeting').tap();expect(d.locator('.om-meeting-end-status')).to_contain_text('Could not check this meeting');expect(d.get_by_role('button',name='End meeting')).not_to_be_visible();expect(d.get_by_role('button',name='Check status')).to_be_enabled();assert current()['key']==cc['key'] and len(writes)==1;status_rect=d.locator('.om-meeting-end-status').bounding_box();p.screenshot(path=str(a.out/f'unknown-short-{w}.png'));assert status_rect['y']>=0 and status_rect['y']+status_rect['height']<=330,status_rect
    for control in (d.get_by_role('button',name='Done'),d.get_by_role('button',name='Check status')):
     rect=control.bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
     assert control.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}")
    p.set_viewport_size({'width':w,'height':820})
    p.unroute('**/api/v1/state?*');p.unroute('**/api/v1/meeting/end?*',fail);d.get_by_role('button',name='Check status').tap();expect(d.locator('.om-meeting-end-status')).to_contain_text('still open');expect(d.locator('#em-summary')).to_have_value('C retained draft '+str(w));assert current()['key']==cc['key'];d.get_by_role('button',name='End meeting').tap();expect(d.locator('.om-meeting-end-status')).to_contain_text('Summary posted');assert exact_closed(cc['key'])['summary']=='C retained draft '+str(w);d.get_by_role('button',name='Done').tap();report('failed before commit plus unavailable GET: no auto POST, explicit status check restores same draft and deliberate retry',width=w)
    p.close()
   # Real periodic state response crosses opening visible old controls.
   aa=start('Visible old A');p=page(s.owner,390,'light');held=[];writes=[]
   def hold(r):
    if not held:held.append(r)
    else:r.continue_()
   p.route('**/api/v1/state?*',hold);p.on('request',lambda r:writes.append(r.post_data_json) if r.method=='POST' and '/meeting/end?' in r.url else None)
   for _ in range(120):
    if held:break
    p.wait_for_timeout(100)
   assert held;expect(p.get_by_role('heading',name=aa['name'],exact=True)).to_be_visible();p.get_by_text('Meeting controls',exact=True).tap();end(aa['key']);bb=start('Current newer B');rr=held[0];resp=rr.fetch();assert resp.json()['today']['open']['key']==bb['key'];rr.fulfill(response=resp);p.unroute('**/api/v1/state?*',hold);p.wait_for_timeout(300);expect(p.get_by_role('heading',name=aa['name'],exact=True)).to_be_visible();p.get_by_role('button',name='End meeting',exact=True).tap();expect(p.get_by_role('heading',name=bb['name'],exact=True)).to_be_visible();expect(p.get_by_role('dialog')).not_to_be_visible();assert not writes and current()['key']==bb['key'];report('real held state response B with visible A: no B confirmation or mutation; current explicit action required')
   end(bb['key']);p.close()
   if a.previous:
    old=start('Prior writer compatible');s.stop();s.binary=a.previous;s.start();assert current()['key']==old['key'];s.owner_api('POST','/meeting/end',{'summary':'Previous writer unkeyed'});assert exact_closed(old['key'])['summary']=='Previous writer unkeyed';s.stop();s.binary=a.binary;s.start();assert exact_closed(old['key'])['summary']=='Previous writer unkeyed';report('previous exact native writer unkeyed close and persisted receipt, same DB restart')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
