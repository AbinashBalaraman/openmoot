#!/usr/bin/env python3
"""Actual cross-zone meeting draft binding; previous native writer compatibility."""
import argparse,json,tempfile,time
from datetime import datetime,timezone,timedelta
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
   room_zone=next(z for z in zones if now.astimezone(ZoneInfo(z)).hour<8 or 18<=now.astimezone(ZoneInfo(z)).hour<23)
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
   def show_start(p):
    p.get_by_role('button',name='Start an ad-hoc meeting').tap();d=p.get_by_role('dialog',name='Start an ad-hoc meeting');expect(d).to_be_visible();return d
   def fields(d,name,topic='A topic',agenda='A agenda',mins='25'):
    d.locator('#sm-name').fill(name);d.locator('#sm-topic').fill(topic);d.locator('#sm-agenda').fill(agenda);d.locator('#sm-minutes').select_option(mins)
   def rows():return s.owner_api('GET','/state')['today']['meetings']
   def status(d):return d.locator('.om-meeting-start-status')
   def short_controls(p,d,w,out,buttons):
    p.set_viewport_size({'width':w,'height':330});p.wait_for_timeout(100);r=status(d).bounding_box();assert r and r['y']>=0 and r['y']+r['height']<=330,r
    for name in buttons:
     control=d.get_by_role('button',name=name,exact=True);rect=control.bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,(name,rect,r)
     assert control.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}")
    p.screenshot(path=str(a.out/f'{out}-{w}.png'));p.set_viewport_size({'width':w,'height':820})
   for w,scheme in ((320,'dark'),(390,'light')):
    p=page(s.owner,w,scheme);d=show_start(p);name='Lost Start '+str(w);fields(d,name);writes=[]
    def lose(r):
     real=r.fetch();assert real.status==200;writes.append(r.request.post_data_json);r.abort('failed')
    p.route('**/api/v1/meeting/start?*',lose);d.get_by_role('button',name='Start meeting',exact=True).tap();expect(status(d)).to_contain_text('is open');expect(status(d)).to_contain_text(name);expect(d.get_by_role('button',name='Start meeting',exact=True)).not_to_be_visible();assert len(writes)==1;aa=current();assert aa['name']==name;p.unroute('**/api/v1/meeting/start?*',lose)
    short_controls(p,d,w,'active',('Close','Check status'));d.get_by_role('button',name='Check status').tap();expect(status(d)).to_contain_text('is open');assert current()['key']==aa['key']
    end(aa['key']);d.get_by_role('button',name='Check status').tap();expect(status(d)).to_contain_text('Matching name does not identify your request');expect(status(d)).to_contain_text('separate meeting');assert current() is None
    short_controls(p,d,w,'separate',('Close','Start separate meeting'));assert sum(m['name']==name for m in rows())==1
    # User deliberately chooses to start another; exact separate action only.
    with p.expect_response(lambda r:'/meeting/start?' in r.url and r.request.method=='POST') as good:d.get_by_role('button',name='Start separate meeting').tap()
    assert good.value.status==200;expect(d).not_to_be_visible();bb=current();assert bb['key']!=aa['key'] and bb['name']==name;assert sum(m['name']==name for m in rows())==2;end(bb['key']);p.close();report('lost committed Start read review; current open prevents repeat; closed same-name not request identity; deliberate separate only',width=w)
    p=page(s.owner,w,scheme);d=show_start(p);fields(d,'Held Start '+str(w));held=[]
    def hold(r):
     real=r.fetch();assert real.status==200;held.append((r,real))
    p.route('**/api/v1/meeting/start?*',hold);d.get_by_role('button',name='Start meeting',exact=True).tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert held;fields(d,'Newer unsent '+str(w),'Newer topic','Newer agenda','60');d.locator('#sm-topic').focus();d.locator('#sm-topic').evaluate('e=>e.setSelectionRange(1,4)');rr,rs=held[0];rr.fulfill(response=rs);p.unroute('**/api/v1/meeting/start?*',hold);expect(status(d)).to_contain_text('Held Start '+str(w)+' started');expect(d.locator('#sm-name')).to_have_value('Newer unsent '+str(w));expect(d.locator('#sm-topic')).to_have_value('Newer topic');expect(d.locator('#sm-agenda')).to_have_value('Newer agenda');expect(d.locator('#sm-minutes')).to_have_value('60');assert d.locator('#sm-topic').evaluate('e=>[e.selectionStart,e.selectionEnd]')==[1,4];assert current()['name']=='Held Start '+str(w);end(current()['key']);d.get_by_role('button',name='Check status').tap();expect(d.get_by_role('button',name='Start separate meeting')).to_be_visible();d.get_by_role('button',name='Close',exact=True).tap();assert current() is None;p.close();report('delayed success preserves newer name/topic/agenda/length and selection; no implicit new start',width=w)
    p=page(s.owner,w,scheme);d=show_start(p);fields(d,'Failed Start '+str(w));posts=[]
    def fail(r):posts.append(r.request.post_data_json);r.abort('failed')
    def state(r):
     if posts:r.abort('failed')
     else:r.continue_()
    p.route('**/api/v1/meeting/start?*',fail);p.route('**/api/v1/state?*',state);d.get_by_role('button',name='Start meeting',exact=True).tap();expect(status(d)).to_contain_text('Could not check current meeting');assert len(posts)==1 and current() is None
    short_controls(p,d,w,'unknown',('Close','Check status'));p.unroute('**/api/v1/state?*',state);p.unroute('**/api/v1/meeting/start?*',fail);d.get_by_role('button',name='Check status').tap();expect(status(d)).to_contain_text('Previous start not confirmed');expect(d.get_by_role('button',name='Start separate meeting')).to_be_visible();expect(d.locator('#sm-name')).to_have_value('Failed Start '+str(w));assert current() is None
    # Other client starts while separate confirmation visible; fresh GET blocks it.
    cc=start('Other client active '+str(w));p.on('request',lambda r:posts.append(r.post_data_json) if r.method=='POST' and '/meeting/start?' in r.url else None);d.get_by_role('button',name='Start separate meeting').tap();expect(status(d)).to_contain_text(cc['name']);assert len(posts)==1 and current()['key']==cc['key'];d.get_by_role('button',name='Close',exact=True).tap();end(cc['key']);p.close();report('precommit failure and offline read unknown; explicit status review; successor active before separate action gets no POST',width=w)
   # Room date changes genuinely across authorized timezone update; old closed
   # record no longer in today's snapshot, cannot identify previous start.
   p=page(s.owner,390,'light');d=show_start(p);fields(d,'Old day lost');p.route('**/api/v1/meeting/start?*',lose);d.get_by_role('button',name='Start meeting',exact=True).tap();expect(status(d)).to_contain_text('is open');aa=current();end(aa['key']);p.unroute('**/api/v1/meeting/start?*',lose);s.owner_api('PATCH','/settings',{'timezone':browser_zone});assert s.owner_api('GET','/state')['today']['day']!=aa['day'];assert not any(m['key']==aa['key'] for m in rows());d.get_by_role('button',name='Check status').tap();expect(status(d)).to_contain_text('Room date changed; previous start not confirmed');expect(d.get_by_role('button',name='Start separate meeting')).to_be_visible();d.get_by_role('button',name='Close',exact=True).tap();assert current() is None;p.close();s.owner_api('PATCH','/settings',{'timezone':room_zone});report('actual room timezone/day changes, absent older receipt is unknown, no automatic repeat')
   # Native timed scheduled meeting becoming active while Start dialog open.
   p=page(s.owner,390,'light');d=show_start(p);fields(d,'Not a second timed meeting');
   now=datetime.now(timezone.utc).astimezone(ZoneInfo(room_zone));opening=(now+timedelta(minutes=1)).replace(second=0,microsecond=0);closing=opening+timedelta(minutes=15)
   assert opening.date()==closing.date(),'fixture away from room-local midnight'
   s.owner_api('PATCH','/settings',{'meetings':[{'id':'timed-fixture','name':'Scheduled current meeting','opens':opening.strftime('%H:%M'),'closes':closing.strftime('%H:%M'),'days':[0,1,2,3,4,5,6]}]})
   for _ in range(80):
    timed=current()
    if timed and timed['key'].startswith('r'):break
    time.sleep(1)
   assert timed and timed['key'].startswith('r');posts=[];p.on('request',lambda r:posts.append(r.post_data_json) if r.method=='POST' and '/meeting/start?' in r.url else None);d.get_by_role('button',name='Start meeting',exact=True).tap();expect(status(d)).to_contain_text('Scheduled current meeting');assert not posts and current()['key']==timed['key'];d.get_by_role('button',name='Close',exact=True).tap();end(timed['key']);p.close();s.owner_api('PATCH','/settings',{'meetings':[]});report('real native scheduled r run becomes current while Start visible: fresh check prevents any second POST')
   # Real current ordinary guest can start per existing native policy. Revoke
   # while success acknowledgement held; refresh handles actual auth loss.
   guest=person('Departed guest');p=page(guest,390,'light');d=show_start(p);fields(d,'Guest acknowledged late');held=[];p.route('**/api/v1/meeting/start?*',hold);d.get_by_role('button',name='Start meeting',exact=True).tap()
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held;aa=current();s.owner_api('DELETE','/members/'+guest['member']['id']);rr,rs=held[0];rr.fulfill(response=rs);expect(d).not_to_be_visible(timeout=25000);expect(p.locator('#connect-key')).to_be_visible(timeout=25000);assert current()['key']==aa['key'];end(aa['key']);p.close();report('actual revoked current guest after acknowledged start, stale dialog cannot replay or expose state')
   guest=person('First identity');other=person('Next identity');p=page(guest,390,'light');d=show_start(p);fields(d,'First identity meeting');held=[];p.route('**/api/v1/meeting/start?*',hold);d.get_by_role('button',name='Start meeting',exact=True).tap()
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held;aa=current();d.get_by_role('button',name='Close',exact=True).tap();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible()
   p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(other['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();rr,rs=held[0]
   try:rr.fulfill(response=rs)
   except Exception as e:assert 'canceled' in str(e).lower() or 'not found' in str(e).lower() or 'invalid' in str(e).lower(),str(e)
   p.wait_for_timeout(150);expect(p.get_by_role('dialog',name='Start an ad-hoc meeting')).not_to_be_visible();assert current()['key']==aa['key'];end(aa['key']);p.close();report('ordinary disconnect and different current identity while old Start ACK held cannot restore old modal or repeat')
   if a.previous:
    s.stop();s.binary=a.previous;s.start();aa=start('Prior exact writer start');assert current()['key']==aa['key'];end(aa['key']);s.stop();s.binary=a.binary;s.start();assert any(m['key']==aa['key'] and m['status']=='closed' for m in rows());report('prior exact native writer unmodified start/end and persisted current writer reads same DB')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
