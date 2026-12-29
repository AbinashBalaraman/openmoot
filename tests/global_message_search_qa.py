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
   reader=person('Search reader');peer=person('Older peer');outsider=person('Decoy contact');rid=reader['member']['id'];pid=peer['member']['id']
   group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Project planning','member_ids':[rid]})['group']['id']
   channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Announcements','member_ids':[rid]})['group']['id']
   hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Private decoy','member_ids':[outsider['member']['id']]})['group']['id']
   term='needle 10%_ \\ தமிழ்';roommid=s.owner_api('POST','/messages',{'text':term+' room note'})['message']['id'];groupmid=s.owner_api('POST','/messages',{'conversation':group,'text':term+' group note'})['message']['id']
   dm='dm:'+'|'.join(sorted([rid,pid]));st,res=req(peer,'POST','/messages',{'conversation':dm,'text':term+' older direct'});assert st==200;dmid=res['message']['id']
   expected={roommid,groupmid,dmid}
   # Directory pagination does not bound all-message search.
   for n in range(32):
    contact=person('Recent contact '+str(n));cid=contact['member']['id'];conv='dm:'+'|'.join(sorted([rid,cid]));assert req(contact,'POST','/messages',{'conversation':conv,'text':'Recent chat '+str(n)})[0]==200
   for n in range(24):
    conv=channel if n%2 else group;expected.add(s.owner_api('POST','/messages',{'conversation':conv,'text':term.upper()+' exact '+str(n)})['message']['id'])
   for n in range(55):s.owner_api('POST','/messages',{'conversation':group,'text':'Later ordinary post '+str(n)})
   hiddenmid=s.owner_api('POST','/messages',{'conversation':hidden,'text':term+' hidden group'})['message']['id']
   st,res=req(outsider,'POST','/messages',{'to':pid,'text':term+' hidden private'});assert st==200;hidden_dm=res['message']['id']
   decoy=s.owner_api('POST','/messages',{'text':'needle 10XY \\ தமிழ் decoy'})['message']['id']
   deleted=s.owner_api('POST','/messages',{'text':term+' deleted'})['message']['id'];s.owner_api('DELETE','/messages/'+str(deleted))
   departed=person('Departed peer');st,res=req(departed,'POST','/messages',{'to':rid,'text':term+' departed direct'});assert st==200;gone=res['message']['id'];s.owner_api('DELETE','/members/'+departed['member']['id'])
   def search(before=None,who=reader,q=term,limit=20):
    return req(who,'GET','/search/all',q=q,limit=limit,**({'before':before} if before is not None else {}))
   status,first=search();assert status==200 and len(first['hits'])==20 and first['next_before']==first['hits'][-1]['id'];status,second=search(first['next_before']);assert status==200 and second['next_before'] is None
   hits=first['hits']+second['hits'];ids=[m['id'] for m in hits];assert ids==sorted(expected,reverse=True) and not ({hiddenmid,hidden_dm,decoy,deleted,gone}&set(ids))
   assert search(0)[0]==400 and search(-1)[0]==400 and search(q='')[0]==400
   assert req(reader,'GET','/search',q=term,conversation=dm)[1]['messages'][0]['id']==dmid
   report('native exact literal Unicode, percent/underscore/backslash, bounded descending pages older than directory, hidden/revoked/deleted excluded',hits=len(ids))
   def page(who,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();return p
   def open_search(p,q=term):
    p.locator('#moot-list-query').fill(q);p.get_by_role('button',name='Search messages in all chats').tap();d=p.get_by_role('dialog',name='Search all chats');expect(d).to_be_visible();return d
   def result(d,id):return d.locator('#moot-results button[data-id="'+str(id)+'"]')
   for w,scheme in ((320,'dark'),(390,'light')):
    p=page(reader,w,scheme);expect(p.locator('button[data-conversation="'+group+'"]')).to_be_visible();assert not p.locator('button[data-conversation="'+dm+'"]').count();p.screenshot(path=str(a.out/f'entry-{w}.png'));rect=p.get_by_role('button',name='Search messages in all chats').bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=820,rect;acks=[]
    p.on('request',lambda q:acks.append(q.post_data_json) if q.method=='POST' and '/conversations/read?' in q.url else None)
    d=open_search(p);expect(d.locator('#moot-results button')).to_have_count(20);expect(d.locator('#moot-results')).to_contain_text('Announcements');expect(d.locator('#moot-results')).to_contain_text('Project planning');assert not acks
    p.screenshot(path=str(a.out/f'first-{w}.png'));d.get_by_role('button',name='Show older matches').tap();expect(d.locator('#moot-results button')).to_have_count(7);expect(result(d,roommid)).to_contain_text('Fixture poll workspace');expect(result(d,dmid)).to_contain_text('Older peer');expect(result(d,groupmid)).to_contain_text('group note');assert not acks
    p.screenshot(path=str(a.out/f'older-{w}.png'));result(d,groupmid).tap();expect(d).not_to_be_visible();expect(p.locator('#moot-thread-title')).to_have_text('Project planning');row=p.locator('[data-msg-id="'+str(groupmid)+'"]');expect(row).to_be_visible();assert 'group note' in row.inner_text();assert not acks
    p.screenshot(path=str(a.out/f'jump-{w}.png'));p.set_viewport_size({'width':w,'height':330});p.wait_for_timeout(100);control=p.get_by_role('button',name='Back to search results');rect=control.bounding_box();title=p.locator('#moot-thread-title');assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
    source=p.locator('#moot-global-source-name');expect(source).to_have_text('Project planning');assert source.evaluate('e=>e.scrollWidth<=e.clientWidth+1&&e.scrollHeight<=e.clientHeight+1'),source.bounding_box()
    assert control.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}")
    composer=p.locator('#moot-compose-text').bounding_box();assert composer['y']>=0 and composer['y']+composer['height']<=330,composer
    p.screenshot(path=str(a.out/f'jump-short-{w}.png'));control.tap();p.set_viewport_size({'width':w,'height':820});d=p.get_by_role('dialog',name='Search all chats');expect(result(d,groupmid)).to_be_focused();expect(d.locator('#moot-results button')).to_have_count(7);result(d,dmid).tap();expect(p.locator('#moot-thread-title')).to_have_text('Older peer');expect(p.locator('[data-msg-id="'+str(dmid)+'"]')).to_be_visible();assert not acks
    p.get_by_role('button',name='Back to search results').tap();d=p.get_by_role('dialog',name='Search all chats');expect(result(d,dmid)).to_be_focused();d.get_by_role('button',name='Show newer matches').tap();expect(d.locator('#moot-results button')).to_have_count(20);assert not acks
    d.get_by_role('button',name='Close',exact=True).tap();report('ordinary all-chat search from directory, two pages, exact old group and off-directory direct jump, fresh return/focus, no read ACK',width=w);p.close()
   # Existing ordinary per-chat search remains exact and independent.
   p=page(reader,320,'dark');p.locator('button[data-conversation="'+group+'"]').tap();expect(p.locator('#moot-thread-title')).to_have_text('Project planning');p.get_by_role('button',name='Search',exact=True).tap();d=p.get_by_role('dialog',name='Search Project planning');d.locator('#moot-query').fill(term);d.get_by_role('button',name='Search',exact=True).tap();expect(d.locator('#moot-results')).to_contain_text('group note');assert d.locator('#moot-results button').count()==13;assert not result(d,dmid).count();result(d,groupmid).tap();expect(p.locator('[data-msg-id="'+str(groupmid)+'"]')).to_be_visible();expect(p.get_by_role('button',name='Back to search',exact=True)).to_be_visible();expect(p.get_by_role('button',name='Back to search results',exact=True)).not_to_be_visible();p.get_by_role('button',name='Back to search',exact=True).tap();expect(p.get_by_role('dialog',name='Search Project planning')).to_be_visible();p.close();report('original per-chat literal search, exact jump and return remain ordinary and independently scoped')
   # True held server response includes a soon-revoked group; fresh scope
   # after receipt must withhold its body before it becomes visible.
   revoke=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Revoked during search','member_ids':[rid]})['group']['id'];rev=s.owner_api('POST','/messages',{'conversation':revoke,'text':'held-revoke unique secret'})['message']['id']
   p=page(reader,390,'light');held=[]
   def hold(r):
    real=r.fetch();assert real.status==200;held.append((r,real))
   p.route('**/api/v1/search/all?*',hold);d=open_search(p,'held-revoke')
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held and held[0][1].json()['hits'][0]['id']==rev;s.owner_api('DELETE','/chat-groups/'+revoke+'/members/'+rid);rr,rs=held[0];rr.fulfill(response=rs);expect(d.locator('#moot-search-status')).to_contain_text('Some matches are no longer available');assert not result(d,rev).count();assert 'unique secret' not in d.inner_text();p.unroute('**/api/v1/search/all?*',hold);d.get_by_role('button',name='Close',exact=True).tap();p.close();report('actual search page response authorized then held past membership removal is filtered before display')
   p=page(reader,390,'light');d=open_search(p,'older direct');expect(result(d,dmid)).to_be_visible();dmid_route='**/api/v1/messages/'+str(dmid)+'?*';p.route(dmid_route,lambda rr:rr.abort('failed'));result(d,dmid).tap();expect(d.locator('#moot-search-status')).to_contain_text('Could not check this message');expect(result(d,dmid)).to_be_enabled();assert not p.locator('[data-msg-id="'+str(dmid)+'"]').count();p.unroute(dmid_route);result(d,dmid).tap();expect(p.locator('[data-msg-id="'+str(dmid)+'"]')).to_be_visible();report('actual transient exact result read fails without claiming unavailable; deliberate retry navigates exact source');p.close()
   # Exact visible search result changes/deletes before opening; no fallback.
   p=page(reader,390,'light');d=open_search(p,'group note');expect(result(d,groupmid)).to_be_visible();s.owner_api('DELETE','/messages/'+str(groupmid));result(d,groupmid).tap();expect(d.locator('#moot-search-status')).to_contain_text('no longer available');assert not result(d,groupmid).count();assert not p.locator('[data-msg-id="'+str(groupmid)+'"]').count();d.get_by_role('button',name='Close',exact=True).tap();p.close();report('exact previously displayed deleted hit unavailable, no wrong-message navigation')
   # Old member changes while current exact search response is held.
   p=page(reader,390,'light');held=[];p.route('**/api/v1/search/all?*',hold);d=open_search(p,'older direct')
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held and held[0][1].json()['hits'][0]['id']==dmid;d.get_by_role('button',name='Close',exact=True).tap();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(outsider['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();rr,rs=held[0]
   try:rr.fulfill(response=rs)
   except Exception as e:assert 'canceled' in str(e).lower() or 'not found' in str(e).lower() or 'invalid' in str(e).lower(),str(e)
   p.wait_for_timeout(200);assert not p.get_by_role('dialog',name='Search all chats').count();assert 'older direct' not in p.locator('.moot-chat-list').inner_text();p.close();report('ordinary reconnect as different current identity while old private search receipt held cannot restore old results')
   if a.previous:
    s.stop();s.binary=a.previous;s.start();assert req(reader,'GET','/search',q=term,conversation=dm)[1]['messages'][0]['id']==dmid
    st,old=req(peer,'POST','/messages',{'conversation':dm,'text':'Prior writer needle'});assert st==200;oldid=old['message']['id'];s.stop();s.binary=a.binary;s.start();assert search(q='Prior writer needle')[1]['hits'][0]['id']==oldid;report('previous exact public writer reads old scoped search and writes same DB, new global route sees native row')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
