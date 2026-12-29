#!/usr/bin/env python3
"""Actual public poll expected/desired state and lost-receipt recovery."""
import argparse,json,tempfile
from datetime import datetime,timezone,timedelta
from pathlib import Path
from urllib.parse import urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(name,**kw):print(json.dumps(dict(check=name,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-poll-state-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server'])
   owner=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Fixture poll workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def current(who,mid):
    st,r=req(who,'GET','/messages/'+str(mid));assert st==200;return r['message']['poll']['my_vote']
   def vote(who,mid,expected,want):
    return req(who,'POST','/messages/'+str(mid)+'/vote-state',{'expected_option':expected,'option':want})
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));outsider=person('Outside '+str(w));rid=reader['member']['id']
    channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Poll channel '+str(w),'member_ids':[rid]})['group']['id']
    mid=s.owner_api('POST','/messages',{'conversation':channel,'poll':{'question':'Choose a day '+str(w),'options':['Monday','Tuesday']}})['message']['id'];route='**/api/v1/messages/'+str(mid)+'/'
    assert vote(outsider,mid,None,0)[0]==404
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();p.locator('button[data-conversation="'+channel+'"]').click()
    row=p.locator('[data-msg-id="'+str(mid)+'"]');first=row.locator('[data-option="0"]');second=row.locator('[data-option="1"]');check=row.get_by_role('button',name='Check current vote')
    expect(first).to_be_visible();expect(first).to_have_attribute('aria-pressed','false')
    writes=[];reads=[];p.on('request',lambda r:writes.append(r.post_data_json) if r.method=='POST' and ('/vote-state?' in r.url or '/vote?' in r.url) else reads.append(r.url) if r.method=='GET' and '/messages/'+str(mid)+'?' in r.url else None)
    # Real server commit; both native write acknowledgement and initial GET
    # fail at the browser transport. No second write while uncertain.
    lost=[];failed_read=[]
    def lose_vote(r):
     if r.request.method=='POST' and not lost:
      res=r.fetch();assert res.status==200;lost.append(res.json()['message']['poll']['my_vote']);r.abort('failed')
     else:r.continue_()
    def fail_check(r):
     if r.request.method=='GET' and not failed_read:failed_read.append(1);r.abort('failed')
     else:r.continue_()
    p.route(route+'vote-state?*',lose_vote);p.route('**/api/v1/messages/'+str(mid)+'?*',fail_check)
    first.tap();expect(check).to_be_visible();expect(first).to_be_disabled();expect(second).to_be_disabled();assert lost==[0] and current(reader,mid)==0 and writes==[{'expected_option':None,'option':0}]
    p.screenshot(path=str(a.out/f'uncertain-{w}.png'));p.unroute(route+'vote-state?*',lose_vote);p.unroute('**/api/v1/messages/'+str(mid)+'?*',fail_check)
    n=len(reads);check.tap();expect(first).to_have_attribute('aria-pressed','true');expect(first).to_be_enabled();assert len(reads)>n and len(writes)==1 and current(reader,mid)==0
    report('real lost vote commit + failed current read locks choices; explicit current GET confirms without repeat',width=w)
    # Withdrawal itself is desired null, lost ACK then fresh GET recovers.
    lost.clear();p.route(route+'vote-state?*',lose_vote);first.tap();expect(first).to_have_attribute('aria-pressed','false');expect(first).to_be_enabled();assert lost==[None] and current(reader,mid) is None and writes[-1]=={'expected_option':0,'option':None};p.unroute(route+'vote-state?*',lose_vote)
    report('actual committed withdrawal acknowledgement loss reconciles null, no re-vote',width=w)
    # Another legitimate tab selects Tuesday, stale UI still shows None.
    assert vote(reader,mid,None,1)[0]==200;expect(first).to_have_attribute('aria-pressed','false');expect(second).to_have_attribute('aria-pressed','false')
    before=len(writes);first.tap();expect(second).to_have_attribute('aria-pressed','true');expect(second).to_be_enabled();assert current(reader,mid)==1
    assert len(writes)==before+1 and writes[-1]=={'expected_option':None,'option':0}
    # Explicit choice after readback now replaces Tuesday with Monday.
    first.tap();expect(first).to_have_attribute('aria-pressed','true');expect(first).to_be_enabled();assert current(reader,mid)==0 and writes[-1]=={'expected_option':1,'option':0}
    assert vote(reader,mid,None,0)[1]['message']['change']=='unchanged'
    assert vote(reader,mid,None,1)[0]==409 and current(reader,mid)==0
    report('stale current option CAS blocks accidental change, explicit fresh select works; exact same desired retry idempotent',width=w)
    # A true native commit followed by a browser going offline before the
    # readback must retain an explicit, actionable GET-only recovery.
    offline=[]
    def lose_offline(r):
     if r.request.method=='POST' and not offline:
      res=r.fetch();assert res.status==200;offline.append(res.json()['message']['poll']['my_vote']);p.context.set_offline(True);r.abort('failed')
     else:r.continue_()
    p.route(route+'vote-state?*',lose_offline);before=len(writes);first.tap();p.wait_for_function('()=>!navigator.onLine')
    expect(check).to_be_visible();expect(check).to_be_disabled();expect(first).to_be_disabled();assert offline==[None] and current(reader,mid) is None and len(writes)==before+1
    p.context.set_offline(False);p.wait_for_function('()=>navigator.onLine');expect(check).to_be_enabled();expect(first).to_be_disabled()
    p.screenshot(path=str(a.out/f'reconnect-{w}.png'));n=len(reads);check.tap();expect(first).to_have_attribute('aria-pressed','false');expect(first).to_be_enabled();assert len(reads)>n and len(writes)==before+1 and current(reader,mid) is None
    p.unroute(route+'vote-state?*',lose_offline);assert vote(reader,mid,None,0)[0]==200
    report('actual network loss after committed withdrawal, reconnect exposes current GET without automatic vote or reversal',width=w)
    # Ordinary legacy toggle remains compatible with the same native row.
    assert req(reader,'POST','/messages/'+str(mid)+'/vote',{'option':0})[1]['message']['poll']['my_vote'] is None
    assert req(reader,'POST','/messages/'+str(mid)+'/vote',{'option':1})[1]['message']['poll']['my_vote']==1
    assert req(reader,'POST','/messages/'+str(mid)+'/vote-state',{'expected_option':1,'option':None,'extra':True})[0]==400
    assert vote(reader,mid,1,9)[0]==400
    assert vote(reader,mid,1,None)[0]==200
    # Native remains scoped to current visible group/channel membership.
    s.owner_api('DELETE','/chat-groups/'+channel+'/members/'+rid)
    assert vote(reader,mid,None,0)[0]==404;expect(p.locator('button[data-conversation="'+channel+'"]')).not_to_be_visible(timeout=30000)
    report('legacy toggle same votes row; invalid fields rejected and removed member no view or vote',width=w)
    p.close()
   # Timed closure: actual native format is time-based; no vote after expiry.
   reader=person('Timed reader');close=(datetime.now(timezone.utc)+timedelta(seconds=4)).isoformat().replace('+00:00','Z')
   timed=s.owner_api('POST','/messages',{'poll':{'question':'Timed poll','options':['Yes','No'],'closes_at':close}})['message']['id']
   assert vote(reader,timed,None,0)[0]==200
   import time;time.sleep(5)
   assert vote(reader,timed,0,None)[0]==409 and req(reader,'POST','/messages/'+str(timed)+'/vote',{'option':0})[0]==409 and current(reader,timed)==0
   report('real timed closure rejects desired withdrawal and legacy toggle, existing vote retained')
   if a.previous:
    # Prior exact public writer opens the same disposable fixture DB and
    # reads/writes its existing votes table; no migration or auth change.
    s.stop();s.binary=a.previous;s.start()
    assert current(reader,timed)==0
    ordinary=s.owner_api('POST','/messages',{'poll':{'question':'Old writer poll','options':['Yes','No']}})['message']['id']
    assert req(reader,'POST','/messages/'+str(ordinary)+'/vote',{'option':1})[1]['message']['poll']['my_vote']==1
    s.stop();s.binary=a.binary;s.start();assert current(reader,ordinary)==1 and vote(reader,ordinary,1,None)[0]==200
    report('exact previous public writer reads and writes same restored database votes, final writer sees legacy result')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
