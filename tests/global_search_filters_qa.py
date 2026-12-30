#!/usr/bin/env python3
"""Actual ordinary global sender/calendar search, native scope and mobile recovery."""
import argparse,base64,json,sqlite3,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw): print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='moot-global-filters-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820},is_mobile=True,has_touch=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Calendar fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('America/New_York');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name):
    inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   reader=person('Reader');sam=person('Sam');twin=person('Ｓam');other=person('Other');departed=person('Departed');rid=reader['member']['id'];sid=sam['member']['id'];tid=twin['member']['id'];did=departed['member']['id']
   group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Shared calendar','member_ids':[rid,sid,tid,did]})['group']['id']
   hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Hidden calendar','member_ids':[sid]})['group']['id']
   dm='dm:'+'|'.join(sorted([rid,sid]));dates={}
   def send(who,conv,label,wire,file=False):
    body={'conversation':conv,'text':'calendar marker '+label+' https://example.invalid/'+label}
    if file:body.update(name=label+'.txt',client_message_id=label,data_base64=base64.b64encode(b'fixture body only').decode())
    st,r=req(who,'POST','/chat-attachments' if file else '/messages',body);assert st==200,(st,r);mid=r['message']['id'];dates[mid]=wire;return mid
   spring_before=send(sam,dm,'spring-before','2025-03-09T04:59:59.999Z')
   spring_start=send(sam,dm,'spring-start','2025-03-09T05:00:00.000Z')
   spring_legacy=send(sam,group,'spring-legacy','2025-03-10T03:59:59')
   spring_end=send(sam,dm,'spring-end','2025-03-10T04:00:00.000Z')
   fall1=send(sam,dm,'fall-first','2025-11-02T05:30:00.000Z')
   fall2=send(sam,group,'fall-second','2025-11-02T06:30:00.000Z')
   fall_end=send(sam,dm,'fall-final','2025-11-03T04:59:59.999Z')
   fall_after=send(sam,dm,'fall-after','2025-11-03T05:00:00.000Z')
   apia_before=send(sam,dm,'apia-before','2011-12-30T09:59:59.999Z')
   apia_after=send(sam,dm,'apia-after','2011-12-30T10:00:00.000Z')
   file=send(sam,group,'spring-shared-file','2025-03-09T13:00:00.000Z',True)
   twin_id=send(twin,group,'same-looking-other','2025-03-09T13:00:00.000Z')
   hidden_id=send(sam,hidden,'hidden-scope','2025-03-09T13:00:00.000Z')
   hidden_dm=send(sam,'dm:'+'|'.join(sorted([sid,other['member']['id']])),'hidden-dm','2025-03-09T13:00:00.000Z')
   departed_id=send(departed,group,'departed-body','2025-03-09T13:00:00.000Z')
   only_old=send(sam,group,'old-page-target','2025-03-09T18:00:00.000Z')
   for n in range(24):send(twin,group,'recent-'+str(n),'2025-03-12T13:00:00.000Z')
   deleted=send(sam,group,'deleted','2025-03-09T13:00:00.000Z');s.owner_api('DELETE','/messages/'+str(deleted));s.owner_api('DELETE','/members/'+did)
   s.stop()
   with sqlite3.connect(s.data/'openmoot.db') as db: db.executemany('UPDATE messages SET created_at=? WHERE id=?',[(wire,mid) for mid,wire in dates.items()])
   s.start()
   def search(path='/search/all',q='calendar marker',**params):return req(reader,'GET',path,q=q,limit=20,**params)
   def ids(value):assert value[0]==200,value;return [h['id'] for h in value[1]['hits']]
   expected={spring_start,spring_legacy,file,only_old}
   def page(w,scheme,who=reader):
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,timezone_id='Asia/Tokyo',service_workers='block');p.set_default_timeout(20000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();return p
   def open_search(p):
    p.get_by_role('button',name='Search messages in all chats').tap();d=p.get_by_role('dialog',name='Search all chats');expect(d).to_be_visible();return d
   def hit(d,mid):return d.locator(f'#moot-results button[data-id="{mid}"]')
   def choose(d,sender=sid,day='2025-03-09',q=''):
    d.locator('#moot-query').fill(q);expect(d.locator('#moot-search-sender')).to_be_enabled();d.get_by_label('From').select_option(sender);d.locator('#moot-search-day').fill(day);d.get_by_role('button',name='Search',exact=True).tap()
   if a.baseline:
    result=search(sender=sid,day='2025-03-09');assert result[0]==200 and set(ids(result))!=expected and 'filters' not in result[1]
    for w,scheme in ((320,'dark'),(390,'light')):
     p=page(w,scheme);d=open_search(p);assert d.locator('#moot-search-sender').count()==0 and d.locator('#moot-search-day').count()==0;p.screenshot(path=str(a.out/f'missing-{w}.png'));p.close();report('exact stock ordinary search lacks sender/date controls',width=w)
    report('exact stock ignores sender/day query and wrong first page contains new other-sender rows',hits=len(result[1]['hits']));b.close();return
   result=search(sender=sid,day='2025-03-09',zone='America/New_York')
   assert set(ids(result))==expected and result[1]['filters']=={'sender':sid,'day':'2025-03-09','zone':'America/New_York'} and all(h['sender_id']==sid for h in result[1]['hits'])
   assert set(ids(search(sender=sid,day='2025-11-02')))=={fall1,fall2,fall_end}
   assert set(ids(search(sender=tid,day='2025-03-09')))=={twin_id}
   first=search(q='',sender=tid);assert len(ids(first))==20 and first[1]['next_before']==ids(first)[-1]
   second=search(q='',sender=tid,before=first[1]['next_before']);assert len(ids(second))==5 and twin_id in ids(second) and second[1]['next_before'] is None
   date_only=search(q='',day='2025-03-09');assert set(ids(date_only))==expected|{twin_id,departed_id}
   assert all('sender_id' not in h for h in date_only[1]['hits'])

   assert ids(search(sender=did,day='2025-03-09'))==ids(search(sender='nonexistent-member',day='2025-03-09'))==[]
   assert set(ids(search(q='',sender=sid,day='2025-03-09')))==expected
   assert ids(search('/search/all-files',q='',sender=sid,day='2025-03-09'))==[file]
   assert search(day='2025-02-29')[0]==400 and search(day='2025-3-9')[0]==400 and search(day='0000-01-01')[0]==400 and search(zone='UTC')[0]==400 and search(day='2025-03-09',zone='UTC')[0]==409 and search(q='')[0]==400
   assert not ({hidden_id,hidden_dm,deleted,departed_id}&set(ids(result)))
   report('native strict exact authorized sender and room day before page limit; 23-hour spring, 25-hour fall, repeated hour, legacy UTC, empty phrase, files and hidden/departed exclusion')
   stock=search();stock_files=search('/search/all-files')
   if a.previous:
    s.stop();s.binary=a.previous;s.start();assert search()==stock and search('/search/all-files')==stock_files;s.stop();s.binary=a.binary;s.start();report('previous exact writer returns identical unfiltered text and file response JSON')
   s.owner_api('PATCH','/settings',{'timezone':'Pacific/Apia'})
   assert ids(search(sender=sid,day='2011-12-30'))==[]
   assert apia_before in ids(search(sender=sid,day='2011-12-29')) and apia_after in ids(search(sender=sid,day='2011-12-31'))
   s.owner_api('PATCH','/settings',{'timezone':'America/New_York'})
   report('native skipped Samoa calendar day empty; adjacent local days remain correct')
   for w,scheme in ((320,'dark'),(390,'light')):
    p=page(w,scheme);acks=[];payload=[];p.on('request',lambda r:acks.append(1) if r.method=='POST' and '/conversations/read?' in r.url else payload.append(1) if '/chat-attachments/' in r.url and ('/preview?' in r.url or '/download?' in r.url) else None)
    d=open_search(p);d.get_by_role('button',name='Links',exact=True).tap();toggle=d.locator('#moot-link-filters');expect(toggle).to_be_visible();expect(d.locator('#moot-search-day')).to_be_hidden();toggle.tap();expect(d.locator('#moot-search-day')).to_be_visible();expect(d.locator('#moot-search-sender')).to_be_enabled();d.get_by_label('From').select_option(sid);d.locator('#moot-search-day').fill('2025-03-09');expect(toggle).to_be_hidden();d.get_by_role('button',name='Search',exact=True).tap();expect(d.locator('#moot-results button')).to_have_count(4);d.get_by_role('button',name='Messages',exact=True).tap();choose(d);expect(d.locator('#moot-results button')).to_have_count(4);assert {int(x.get_attribute('data-id')) for x in d.locator('#moot-results button').all()}==expected
    expect(hit(d,spring_legacy)).to_contain_text('Mar 9');assert not acks and not payload
    labels=d.locator('#moot-search-sender option').all_text_contents();assert any(sid[-6:] in x for x in labels) and any(tid[-6:] in x for x in labels) and not any('Departed' in x for x in labels)
    date_control=d.locator('#moot-search-day');assert date_control.bounding_box()['width']>=155 and date_control.input_value()=='2025-03-09'
    zone_note=d.locator('#moot-date-zone');expect(zone_note).to_have_text('Dates use America/New_York room time.')
    assert zone_note.evaluate('e=>e.scrollWidth<=e.clientWidth+1') and all(x.evaluate('e=>e.scrollWidth<=e.clientWidth+1') for x in d.locator('[data-search-mode]').all())
    p.screenshot(path=str(a.out/f'filtered-{w}.png'));p.set_viewport_size({'width':w,'height':330});p.wait_for_timeout(100)
    for control in (d.locator('#moot-search-sender'),d.locator('#moot-search-day')):
     control.scroll_into_view_if_needed();rect=control.bounding_box();assert rect and rect['height']>=44 and rect['x']>=0 and rect['x']+rect['width']<=w+1,rect
     assert control.evaluate("e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}")
    p.screenshot(path=str(a.out/f'filtered-short-{w}.png'));p.set_viewport_size({'width':w,'height':820})
    hit(d,spring_legacy).tap();expect(p.locator(f'[data-msg-id="{spring_legacy}"]')).to_be_visible();assert "March 9" in p.locator(f'[data-msg-id="{spring_legacy}"]').evaluate("e=>{let n=e.previousElementSibling;while(n&&!n.matches('.moot-day[title]'))n=n.previousElementSibling;return n?.getAttribute('title')||''}");p.get_by_role('button',name='Back to search results').tap();d=p.get_by_role('dialog',name='Search all chats');expect(hit(d,spring_legacy)).to_be_focused();expect(d.locator('#moot-search-sender')).to_have_value(sid);expect(d.locator('#moot-search-day')).to_have_value('2025-03-09')
    d.get_by_role('button',name='Photos & files',exact=True).tap();expect(d.locator('#moot-results button')).to_have_count(1);expect(hit(d,file)).to_be_visible();assert not payload
    d.get_by_role('button',name='Links',exact=True).tap();expect(d.locator('#moot-results button')).to_have_count(4);expect(d.locator('#moot-query')).to_be_hidden();expect(d.locator('#moot-search-day')).to_be_visible();expect(d.locator('#moot-link-filters')).to_be_hidden()
    assert not acks;d.get_by_role('button',name='Close',exact=True).tap();p.close();report('ordinary mobile sender/date selection, visible dates in nonlocal device timezone, exact jump/return and filters shared by files/links, no ACK or payload',width=w)
   # A genuine receipt from the original zone must never paint after the timezone changes.
   p=page(390,'light');d=open_search(p);held=[]
   def hold(r):
    real=r.fetch();assert real.status==200;held.append((r,real))
   p.route('**/api/v1/search/all?*',hold);choose(d)
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held and set(h['id'] for h in held[0][1].json()['hits'])==expected
   s.owner_api('PATCH','/settings',{'timezone':'UTC'});held[0][0].fulfill(response=held[0][1]);expect(d.locator('#moot-search-status')).to_contain_text('Room timezone changed');assert not d.locator('#moot-results button').count();p.close()
   s.owner_api('PATCH','/settings',{'timezone':'America/New_York'});report('held actual date response after room timezone change rejected before display')
   p=page(390,'light');d=open_search(p);held=[];p.route('**/api/v1/search/all?*',hold);choose(d)
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held;s.owner_api('DELETE','/members/'+sid);held[0][0].fulfill(response=held[0][1]);expect(d.locator('#moot-search-status')).to_contain_text('no longer available');assert not d.locator('#moot-results button').count() and not d.locator('#moot-search-sender option[value="'+sid+'"]').count();p.close();report('held genuine sender result loses current directory identity, no stale body or sender option')
   p=page(320,'dark');d=open_search(p);held=[];p.route('**/api/v1/search/all?*',hold);choose(d,tid)
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held;d.get_by_role('button',name='Close',exact=True).tap();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(other['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
   try:held[0][0].fulfill(response=held[0][1])
   except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid'))
   assert not p.get_by_role('dialog',name='Search all chats').count() and 'same-looking-other' not in p.locator('.moot-chat-list').inner_text();p.close();report('held exact selected sender/date response cannot persist across accounts')
   b.close()
  finally:s.stop()

if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);p.add_argument('--baseline',action='store_true');main(p.parse_args())
