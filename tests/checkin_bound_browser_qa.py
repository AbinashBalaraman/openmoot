#!/usr/bin/env python3
"""Actual current check-in UI on a native scheduled slot, key-bound attendance/update."""
import argparse,json,tempfile,time
from datetime import datetime,timezone,timedelta
from pathlib import Path
from urllib.parse import urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 with tempfile.TemporaryDirectory(prefix='public-checkin-bound-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server'])
   own=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True,timezone_id='America/Los_Angeles');own.goto(s.origin+'/');own.get_by_label('Workspace name').fill('Native scheduled check-in');own.get_by_label('Your name').fill('Fixture owner');own.get_by_label('Time zone').fill('UTC');own.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());own.get_by_role('button',name='Create workspace').click();expect(own.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def page(who,w):
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,timezone_id='America/Los_Angeles');p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();p.locator('button[data-conversation="room"]').click();p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('dialog',name='Room information').get_by_role('button',name='Meeting history & schedule',exact=True).tap();return p
   first=person('First check-in');second=person('Second check-in')
   now=datetime.now(timezone.utc);start=(now+timedelta(minutes=1)).replace(second=0,microsecond=0)
   assert start.hour<23 or start.minute<45, 'choose fixture runtime away from UTC midnight'
   s.owner_api('PATCH','/settings',{'meetings':[],'checkins':{'on':True,'first':start.strftime('%H:%M'),'last':(start+timedelta(minutes=1)).strftime('%H:%M'),'every':1,'minutes':10,'days':[0,1,2,3,4,5,6]}})
   opened=None
   for _ in range(80):
    state=s.owner_api('GET','/state');c=state['today']['open']
    if c and c['kind']=='checkin':opened=c;break
    time.sleep(1)
   assert opened and opened['key'].startswith('c')
   p=page(first,320);q=page(second,390)
   expect(p.get_by_role('heading',name='Check in',exact=True)).to_be_visible();expect(q.get_by_role('heading',name='Check in',exact=True)).to_be_visible()
   with p.expect_response(lambda r:r.request.method=='POST' and '/check-in/bound?' in r.url) as ack:p.get_by_role('button',name='Check in',exact=True).tap()
   assert ack.value.status==200 and 'c'+str(ack.value.json()['run_id'])==opened['key'];expect(p.get_by_role('heading',name="You're checked in",exact=True)).to_be_visible()
   p.get_by_role('button',name='Post an update',exact=True).tap();p.locator('#update-input').fill('Current check-in update')
   with p.expect_response(lambda r:r.request.method=='POST' and '/meeting/update-bound?' in r.url) as update:p.locator('form[data-form=update] button[type=submit]').tap()
   assert update.value.status==200 and update.value.json()['update']['key']==opened['key'];expect(p.locator('#update-input')).to_have_value('')
   p.locator('#update-input').fill('Stale check-in update');q.get_by_role('button',name='Post an update',exact=True).tap();q.locator('#update-input').fill('Keep second view stale')
   meeting=s.owner_api('POST','/meeting/start',{'name':'Meeting now current','minutes':20})['meeting']
   with q.expect_response(lambda r:r.request.method=='POST' and '/check-in/bound?' in r.url) as stale:q.get_by_role('button',name='Check in',exact=True).tap()
   assert stale.value.status==409
   with p.expect_response(lambda r:r.request.method=='POST' and '/meeting/update-bound?' in r.url) as stale_update:p.locator('form[data-form=update] button[type=submit]').tap()
   assert stale_update.value.status==409;expect(p.locator('#update-input')).to_have_value('Stale check-in update');expect(p.locator('form[data-form=update] button[type=submit]')).to_be_disabled()
   current=s.owner_api('GET','/state')['today']['open'];assert current['key']==meeting['key'] and not current['updates']
   ck=s.owner_api('GET','/check-in')['checkins']['open'];assert ck['key']==opened['key'] and ck['came']==['First check-in'] and [u['body'] for u in ck['updates']]==['Current check-in update']
   print(json.dumps({'check':'actual native scheduled current check-in UI exact attendance and update; stale displayed check-in when meeting becomes current rejected, no retarget','checkin':opened['key'],'meeting':meeting['key'],'widths':[320,390]}),flush=True)
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);main(p.parse_args())
