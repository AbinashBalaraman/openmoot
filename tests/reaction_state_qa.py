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
   def current(who,mid,emoji='👍'):
    st,r=req(who,'GET','/messages/'+str(mid));assert st==200;return emoji in r['message']['your_reactions']
   def desired(who,mid,expected,active,emoji='👍'):
    return req(who,'POST','/messages/'+str(mid)+'/reaction-state',{'emoji':emoji,'expected':expected,'active':active})
   def page(who,g,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();p.locator('button[data-conversation="'+g+'"]').click();return p
   def choose(row,emoji='👍',mine=False):
    menu=row.locator('.moot-message-menu')
    if not menu.evaluate('e=>e.open'):row.locator('.msg-text').tap()
    sub=menu.locator('.react-menu')
    if not sub.evaluate('e=>e.open'):sub.locator('summary').tap()
    return menu.get_by_role('button',name=('Remove reaction ' if mine else 'React ')+emoji,exact=True)
   saved=[]
   for w,scheme,kind in ((320,'dark','group'),(390,'light','channel')):
    reader=person('Reader '+str(w));outsider=person('Outsider '+str(w));rid=reader['member']['id'];g=s.owner_api('POST','/chat-groups',{'kind':kind,'title':'Reaction '+kind+' '+str(w),'member_ids':[rid]})['group']['id']
    mid=s.owner_api('POST','/messages',{'conversation':g,'text':'React here '+str(w)})['message']['id'];s.owner_api('POST','/messages',{'conversation':g,'text':'Second message below target'})
    route='**/api/v1/messages/'+str(mid)+'/reaction-state?*';exact='**/api/v1/messages/'+str(mid)+'?*'
    assert desired(outsider,mid,False,True)[0]==404
    p=page(reader,g,w,scheme);row=p.locator('[data-msg-id="'+str(mid)+'"]');expect(row).to_be_visible();
    if kind=='channel':expect(p.locator('#moot-compose-text')).to_be_disabled();expect(p.locator('#moot-send')).to_be_disabled()
    chip=row.locator('.reaction-chip[data-emoji="👍"]');check=row.get_by_role('button',name='Check reactions');writes=[];reads=[]
    p.on('request',lambda q:writes.append(q.post_data_json) if q.method=='POST' and ('/reaction-state?' in q.url or '/react?' in q.url) else reads.append(q.url) if q.method=='GET' and '/messages/'+str(mid)+'?' in q.url else None)
    lost=[];failed=[]
    def lose(r):
     real=r.fetch();assert real.status==200;lost.append(real.json()['message']['your_reactions']);r.abort('failed')
    def fail_check(r):
     if not failed:failed.append(1);r.abort('failed')
     else:r.continue_()
    p.route(route,lose);p.route(exact,fail_check);choose(row).tap();expect(check).to_be_visible();expect(check).to_be_enabled();assert current(reader,mid) and lost==[['👍']] and writes==[{'emoji':'👍','expected':False,'active':True}]
    # Ordinary menu reopening during uncertain state cannot repeat Add.
    expect(choose(row)).to_be_disabled();assert len(writes)==1;row.locator('.msg-text').tap()
    p.screenshot(path=str(a.out/f'uncertain-{w}.png'));p.unroute(route,lose);p.unroute(exact,fail_check);n=len(reads);check.tap();expect(chip).to_have_attribute('aria-pressed','true');expect(chip).to_be_enabled();assert len(reads)>n and len(writes)==1 and current(reader,mid)
    report('actual Add commit lost + exact read fails; menu choice locked; deliberate GET only confirms current reaction',width=w,kind=kind)
    lost.clear();p.route(route,lose);chip.tap();expect(chip).not_to_be_visible();expect(check).not_to_be_visible();assert lost==[[]] and not current(reader,mid) and writes[-1]=={'emoji':'👍','expected':True,'active':False};p.unroute(route,lose)
    report('actual Remove commit lost; fresh GET shows no reaction, no repeated mutation',width=w)
    # Independent legitimate same identity reaction; stale visible Add means
    # desired already holds. It must never toggle off.
    assert desired(reader,mid,False,True)[0]==200;expect(chip).not_to_be_visible();before=len(writes);choose(row).tap();expect(chip).to_have_attribute('aria-pressed','true');expect(chip).to_be_enabled();assert current(reader,mid) and len(writes)==before+1 and writes[-1]=={'emoji':'👍','expected':False,'active':True}
    assert desired(reader,mid,False,True)[1]['message']['change']=='unchanged'
    assert desired(reader,mid,False,False)[0]==409 and current(reader,mid)
    assert desired(reader,mid,False,True,'❤️')[0]==200 and current(reader,mid,'❤️') and current(reader,mid)
    report('stale same Add idempotent instead of reversal, strict expected-state conflict and independent emoji',width=w)
    # Remove commits, then true browser offline before read. Reconnection does
    # not mutate, explicit GET required to unlock uncertain controls.
    offline=[]
    def offline_loss(r):
     real=r.fetch();assert real.status==200;offline.append(real.json()['message']['your_reactions']);p.context.set_offline(True);r.abort('failed')
    p.route(route,offline_loss);before=len(writes);chip.tap();p.wait_for_function('()=>!navigator.onLine');expect(check).to_be_visible();expect(check).to_be_disabled();assert not current(reader,mid) and current(reader,mid,'❤️') and len(writes)==before+1
    p.context.set_offline(False);p.wait_for_function('()=>navigator.onLine');expect(check).to_be_enabled();p.screenshot(path=str(a.out/f'reconnect-{w}.png'));p.set_viewport_size({'width':w,'height':330});check.scroll_into_view_if_needed();rect=check.bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect;assert check.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}");p.screenshot(path=str(a.out/f'reconnect-short-{w}.png'));n=len(reads);check.tap();p.set_viewport_size({'width':w,'height':820});expect(check).not_to_be_visible();expect(chip).not_to_be_visible();assert len(reads)>n and len(writes)==before+1 and not current(reader,mid);p.unroute(route,offline_loss)
    report('true offline after committed removal and reconnect; explicit read-only status, no replay, other emoji retained',width=w)
    # Old route format and exact strict body; group/channel ACL unchanged.
    old=req(reader,'POST','/messages/'+str(mid)+'/react',{'emoji':'👍'});assert old[0]==200 and old[1]['toggled_off'] is False and current(reader,mid)
    assert req(reader,'POST','/messages/'+str(mid)+'/react',{'emoji':'👍'})[1]['toggled_off'] is True
    assert req(reader,'POST','/messages/'+str(mid)+'/reaction-state',{'emoji':'👍','expected':False,'active':True,'extra':1})[0]==400
    assert req(reader,'POST','/messages/'+str(mid)+'/reaction-state',{'emoji':'👍','expected':'false','active':True})[0]==400
    assert desired(reader,mid,False,True,'not-an-emoji')[0]==400
    assert desired(reader,mid,False,True)[0]==200
    s.owner_api('DELETE','/chat-groups/'+g+'/members/'+rid);assert desired(reader,mid,True,False)[0]==404;expect(p.locator('button[data-conversation="'+g+'"]')).not_to_be_visible(timeout=30000)
    report('legacy toggle response and strict bool/emoji fields, current removed member denied',width=w,kind=kind);p.close()
    guest=person('Prior viewer '+str(w));message=s.owner_api('POST','/messages',{'text':'Prior writer '+str(w)})['message']['id'];assert desired(guest,message,False,True)[0]==200;saved.append((guest,message))
   # Genuine old bounded-history response starts before write. Exact GET
   # after commit must not be replaced by the stale in-flight reconciliation.
   reader=person('History reader');g=s.owner_api('POST','/chat-groups',{'kind':'group','title':'History reaction','member_ids':[reader['member']['id']]})['group']['id'];mid=s.owner_api('POST','/messages',{'conversation':g,'text':'History race target'})['message']['id'];s.owner_api('POST','/messages',{'conversation':g,'text':'Next history message'});p=page(reader,g,390,'light');row=p.locator('[data-msg-id="'+str(mid)+'"]');expect(row).to_be_visible();held=[]
   def old_history(route):
    if not held and 'after=' in route.request.url and 'before=' in route.request.url:
     old=route.fetch();assert old.status==200;held.append((route,old))
    else:route.continue_()
   p.route('**/api/v1/messages?*',old_history)
   for _ in range(130):
    if held:break
    p.wait_for_timeout(100)
   assert held;old=held[0][1].json()['messages'];assert not next(x for x in old if x['id']==mid)['your_reactions'];choose(row).tap();chip=row.locator('.reaction-chip[data-emoji="👍"]');expect(chip).to_have_attribute('aria-pressed','true');expect(chip).to_be_enabled();rr,rs=held[0]
   try:rr.fulfill(response=rs)
   except Exception as e:assert 'canceled' in str(e).lower() or 'not found' in str(e).lower() or 'invalid' in str(e).lower(),str(e)
   p.wait_for_timeout(200);expect(chip).to_have_attribute('aria-pressed','true');assert current(reader,mid);p.unroute('**/api/v1/messages?*',old_history);report('actual old bounded history response held across reaction confirmation cannot overwrite exact GET')
   # Exact GET begun after native commit but before membership revocation;
   # fetch only after revoke, so no stale response can re-enable controls.
   waiting=[]
   def hold_check(route):
    if not waiting:waiting.append(route)
    else:route.continue_()
   p.route('**/api/v1/messages/'+str(mid)+'?*',hold_check);chip.tap()
   for _ in range(100):
    if waiting:break
    p.wait_for_timeout(20)
   assert waiting and not current(reader,mid);s.owner_api('DELETE','/chat-groups/'+g+'/members/'+reader['member']['id']);rr=waiting[0];denied=rr.fetch();assert denied.status==404;rr.fulfill(response=denied);expect(row).not_to_be_visible(timeout=25000);assert desired(reader,mid,False,True)[0]==404;p.close();report('real current membership revoked between commit and exact read; unavailable target removed and no new reaction authority')
   # Deleted message cannot accept a new reaction, even if desired already held.
   guest=person('Deletion reader');mid=s.owner_api('POST','/messages',{'text':'Deleted exact target'})['message']['id'];assert desired(guest,mid,False,True)[0]==200;s.owner_api('DELETE','/messages/'+str(mid));assert desired(guest,mid,False,True)[0]==404
   report('native exact deleted target denied before desired no-op')
   if a.previous:
    guest,mid=saved[-1];s.stop();s.binary=a.previous;s.start();assert current(guest,mid);assert req(guest,'POST','/messages/'+str(mid)+'/react',{'emoji':'👍'})[1]['toggled_off'] is True;s.stop();s.binary=a.binary;s.start();assert not current(guest,mid) and desired(guest,mid,False,True)[0]==200
    report('actual previous exact native writer reads and toggles same reaction table, final writer sees unchanged schema result')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
