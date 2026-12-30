#!/usr/bin/env python3
"""Actual ordinary scoped chat-name search before native paging."""
import argparse,json,tempfile
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-name-search-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Name fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def send(who,conv,text):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text});assert st==200;return r['message']['id']
   def name(who,term,mode='active',view='all',limit=30,cursor=None,id=None):
    q={'limit':limit,'personal_pins':1,'name':term,'archive':mode,'unread_view':view}
    if cursor:q['cursor']=cursor
    if id:q['name_id']=id
    return req(who,'GET','/conversations',**q)
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));old=person('Old Cedar '+str(w));a1=person('Café peer '+str(w));a2=person('Cafe\u0301 peer '+str(w));literal=person('Budget %_ '+str(w));decoy=person('Budget Ax '+str(w));rev=person('Remove Cedar '+str(w));other=person('Other '+str(w));empty=person('Empty pinned Violet '+str(w));rid=mid(reader);oc=dm(reader,old);c1=dm(reader,a1);c2=dm(reader,a2);lc=dm(reader,literal);dc=dm(reader,decoy);rc=dm(reader,rev);ec=dm(reader,empty)
    oldmsg=send(old,oc,'Older message');m1=send(reader,c1,'Exact composed destination');m2=send(reader,c2,'Exact decomposed destination');send(reader,lc,'Literal percent and underscore');send(reader,dc,'Budget %_ and old cedar message body only');send(reader,rc,'Revocable marker')
    busy=[]
    for n in range(35):
     peer=person('Busy '+str(w)+' '+str(n));conv=dm(reader,peer);last=send(reader,conv,'My recent message '+str(n));busy.append((peer,conv,last))
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Café team '+str(w),'member_ids':[rid,mid(other)]})['group']['id'];channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Cafe\u0301 team '+str(w),'member_ids':[rid]})['group']['id'];hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Café team '+str(w),'member_ids':[mid(other)]})['group']['id']
    legacy=req(reader,'GET','/conversations',limit=30)[1];assert len(legacy['items'])==30 and oc not in [r['id'] for r in legacy['items']] and 'name_query' not in legacy
    assert [r['id'] for r in name(reader,'old cedar')[1]['items']]==[oc]
    assert set(r['id'] for r in name(reader,'CAFÉ PEER')[1]['items'])=={c1,c2}
    assert [r['id'] for r in name(reader,'%_')[1]['items']]==[lc]
    assert name(reader,'Café team',id=hidden)[0]==404 and name(reader,'Café team',id=group)[1]['name_match'] is True
    assert name(reader,'Café peer',id=dc)[1]['name_match'] is False
    def page(who):
     p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();return p
    p=page(reader);writes=[];payload=[];outside=[];errors=[];name_requests=[]
    def observe(r):
     u=urlsplit(r.url);q=parse_qs(u.query)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
     if r.method=='GET' and ('/download' in u.path or u.path=='/api/v1/messages' or u.path.startswith('/api/v1/messages/')):payload.append((u.path,q.get('conversation')))
     if r.method=='GET' and u.path=='/api/v1/conversations' and 'name' in q:name_requests.append(q)
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));directory=p.locator('.moot-chat-list .moot-rows');search=p.locator('#moot-list-query')
    def row(id):return directory.locator('button[data-conversation="'+id+'"]')
    def find(term):search.fill(term)
    def fil(mode):p.locator('[data-filter='+mode+']').tap();expect(p.locator('[data-filter='+mode+']')).to_have_attribute('aria-pressed','true')
    def back():p.get_by_role('button',name='Back to Chats').tap();expect(directory).to_be_visible()
    expect(row(busy[-1][1])).to_be_visible();p.set_viewport_size({'width':w,'height':330});r=search.bounding_box();assert r and r['height']>=44 and r['y']+r['height']<=330;find('OLD CEDAR');expect(row(oc).locator('.moot-unread')).to_contain_text('1');expect(row(dc)).to_have_count(0);assert not writes and not payload and req(reader,'GET','/conversations',limit=30)[1]==legacy;expect(p.get_by_role('button',name='More conversations')).to_be_hidden();p.screenshot(path=str(a.out/f'old-result-short-{w}.png'));p.set_viewport_size({'width':w,'height':820});report('actual older authorized chat beyond first35 by literal name in real short viewport; no payload fetch or ACK',width=w)
    find('%_');expect(row(lc)).to_be_visible();expect(row(dc)).to_have_count(0);assert not writes and not payload;report('literal SQL wildcard characters match names only, never decoy message text',width=w)
    assert req(reader,'PATCH','/conversations/pins',{'conversation':ec,'active':True})[0]==200;find('Empty pinned Violet');expect(row(ec).locator('.moot-personal-pin-indicator')).to_be_visible();expect(row(ec)).to_contain_text('No messages yet');assert name(reader,'Empty pinned Violet',id=ec)[1]['name_match'] is True;report('ordinary empty pinned contact found by name independent of normal message page',width=w)

    find('CAFÉ PEER');expect(row(c1)).to_be_visible();expect(row(c2)).to_be_visible();tags=[row(x).locator('.moot-directory-compare').inner_text() for x in (c1,c2)];assert tags[0]!=tags[1] and all(x.startswith('Contact tag ') and not rid in x for x in tags);p.screenshot(path=str(a.out/f'equivalent-names-{w}.png'))
    row(c2).tap();expect(p.locator(f'[data-msg-id="{m2}"]')).to_be_visible();expect(p.locator(f'[data-msg-id="{m1}"]')).to_have_count(0);assert any(q.get('name_id')==[c2] for q in name_requests);draft='Exact draft '+str(w);p.locator('#moot-compose-text').fill(draft);back();expect(search).to_have_value('CAFÉ PEER');expect(row(c2)).to_contain_text('Draft');row(c1).tap();expect(p.locator(f'[data-msg-id="{m1}"]')).to_be_visible();expect(p.locator('#moot-compose-text')).to_have_value('');back();row(c2).tap();expect(p.locator('#moot-compose-text')).to_have_value(draft);back();report('NFC and case-equivalent distinct actual names show stable comparison tags, explicit fresh exact selection and independent draft',width=w)
    assert req(reader,'PATCH','/conversations/archive',{'conversation':c2,'archived':True})[0]==200;assert req(reader,'PATCH','/conversations/unread',{'conversation':c1,'marked_unread':True})[0]==200
    fil('unread');expect(row(c1)).to_be_visible();expect(row(c2)).to_have_count(0);assert set(r['id'] for r in name(reader,'café peer',view='unread')[1]['items'])=={c1}
    p.get_by_role('button',name='Archived chats',exact=True).tap();expect(search).to_have_value('CAFÉ PEER');expect(row(c2)).to_be_visible();expect(row(c1)).to_have_count(0);fil('unread');expect(row(c2)).to_have_count(0);p.get_by_role('button',name='Back to active Chats',exact=True).tap();expect(search).to_have_value('CAFÉ PEER');expect(row(c1)).to_be_visible();report('current active/unread/archived name scopes before paging, same query retained through explicit archive view',width=w)
    find('Café team');expect(row(group)).to_be_visible();expect(row(channel)).to_be_visible();assert not row(hidden).count();gtags=[row(x).locator('.moot-directory-compare').inner_text() for x in (group,channel)];assert gtags[0]!=gtags[1] and gtags[0].startswith('Group tag ') and gtags[1].startswith('Channel tag ')
    for conv in (group,channel):
     with p.expect_request(lambda r:urlsplit(r.url).path=='/api/v1/messages' and parse_qs(urlsplit(r.url).query).get('conversation')==[conv]) as got:row(conv).tap()
     expect(p.locator('#moot-thread-title')).to_contain_text('team '+str(w))
     if conv==channel:expect(p.locator('#moot-compose-text')).to_be_disabled()
     back();expect(search).to_have_value('Café team')
    fil('groups');expect(row(group)).to_be_visible();expect(row(channel)).to_have_count(0);fil('channels');expect(row(channel)).to_be_visible();expect(row(group)).to_have_count(0);fil('all');report('same-looking authorized group/channel distinguished and actual fresh exact opens, subscriber read-only; hidden group absent; existing filters exact',width=w)
    # Native name cursor binds term, actual More includes all 35 matching DMs.
    find('Busy '+str(w));expect(row(busy[-1][1])).to_be_visible();first=name(reader,'Busy '+str(w))[1];assert len(first['items'])==30 and first['next_cursor'].startswith('vn:');assert name(reader,'Old Cedar',cursor=first['next_cursor'])[0]==400;second=name(reader,'Busy '+str(w),cursor=first['next_cursor'])[1];assert len(second['items'])==5 and not second['next_cursor'];p.get_by_role('button',name='More conversations').tap();expect(row(busy[0][1])).to_be_visible();actual=[x.get_attribute('data-conversation') for x in directory.locator('button[data-kind=direct]').all()];assert set(actual)=={x[1] for x in busy} and len(actual)==35;report('native matching keyset before page, cursor bound to term, actual More returns35 exact deduplicated',width=w)
    # Held real query response is superseded by newer input; revoke before
    # fresh query validation and never expose stale result or read payload.
    held=[]
    def hold(route):
     q=parse_qs(urlsplit(route.request.url).query)
     if not held and q.get('name')==['Remove Cedar'] and 'name_id' not in q:
      actual=route.fetch();assert actual.status==200;held.append((route,actual))
     else:route.continue_()
    p.route('**/api/v1/conversations?*',hold);find('Remove Cedar')
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held and held[0][1].json()['items'][0]['id']==rc;s.owner_api('DELETE','/members/'+mid(rev));find('OLD CEDAR');expect(row(oc)).to_be_visible()
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
    p.unroute('**/api/v1/conversations?*',hold);expect(row(rc)).to_have_count(0);find('Remove Cedar');expect(p.get_by_text('No conversations match.')).to_be_visible();assert not row(rc).count();report('held prior name response cannot repaint newer query; fresh actual roster after revoke returns true empty',width=w)
    # Held real query produces explicit failure, not false empty, with no
    # automatic retry, then deliberate Retry search recovers actual match.
    if w==320:
     held=[]
     def stall(route):
      q=parse_qs(urlsplit(route.request.url).query)
      if not held and q.get('name')==['Budget %_'] and 'name_id' not in q:
       actual=route.fetch();assert actual.status==200;held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/conversations?*',stall);find('Budget %_');expect(p.get_by_role('button',name='Retry search',exact=True)).to_be_visible(timeout=15000);assert not row(lc).count() and not p.get_by_text('No conversations match.',exact=True).count();before=sum(x.get('name')==['Budget %_'] for x in name_requests);p.wait_for_timeout(1000);assert sum(x.get('name')==['Budget %_'] for x in name_requests)==before
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
     p.unroute('**/api/v1/conversations?*',stall);p.get_by_role('button',name='Retry search',exact=True).tap();expect(row(lc)).to_be_visible();report('held actual name query deadline, explicit retry not false empty, no late result or automatic retry',width=w)
    # Hold a real authorized exact name-selection receipt and ordinary
    # group refresh, revoke membership, then release the old exact receipt.
    find('Café team');expect(row(group)).to_be_visible();before_payload=len(payload);held_choice=[];held_groups=[]
    def hold_choice(route):
     q=parse_qs(urlsplit(route.request.url).query)
     if not held_choice and q.get('name_id')==[group]:
      actual=route.fetch();assert actual.status==200 and actual.json()['name_match'];held_choice.append((route,actual))
     else:route.continue_()
    def hold_group_refresh(route):
     actual=route.fetch();assert actual.status==200;held_groups.append((route,actual))
    p.route('**/api/v1/conversations?*',hold_choice);p.route('**/api/v1/chat-groups?*',hold_group_refresh);row(group).tap()
    for _ in range(70):
     if held_choice:break
     p.wait_for_timeout(100)
    assert held_choice;s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid)
    try:held_choice[0][0].fulfill(response=held_choice[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
    p.wait_for_timeout(700)
    assert len(payload)==before_payload, 'revoked held exact selection opened history'
    p.unroute('**/api/v1/conversations?*',hold_choice);p.unroute('**/api/v1/chat-groups?*',hold_group_refresh)
    for route,actual in held_groups:
     try:route.fulfill(response=actual)
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
    find('Café team');expect(row(group)).to_have_count(0,timeout=15000);assert len(payload)==before_payload
    # Same tab account switch while a prior real authorized query is held.
    held=[]
    def hold_account(route):
     q=parse_qs(urlsplit(route.request.url).query)
     if not held and q.get('name')==['OLD CEDAR'] and 'name_id' not in q:
      actual=route.fetch();assert actual.status==200;held.append((route,actual))
     else:route.continue_()
    p.route('**/api/v1/conversations?*',hold_account);find('OLD CEDAR')
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held and held[0][1].json()['items'][0]['id']==oc
    p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(other['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
    p.unroute('**/api/v1/conversations?*',hold_account);expect(search).to_have_value('');find('Old Cedar');expect(p.get_by_text('No conversations match.')).to_be_visible();assert not row(oc).count()
    assert not outside and not errors,(outside,errors);assert all(path=='/api/v1/conversations/read' for path,_ in writes),writes;assert 'name_query' not in req(reader,'GET','/conversations',limit=30)[1]
    p.close();report('held exact authorized selection then revoke never opens history; same-tab new account rejects held old query and no off-origin/mutation',width=w)
    if a.previous:
     s.stop();s.binary=a.previous;s.start();assert req(reader,'GET','/conversations',limit=30)[0]==200 and req(reader,'GET','/messages/'+str(oldmsg))[0]==200;before=req(reader,'GET','/conversations',limit=30)[1];s.stop();s.binary=a.binary;s.start();assert req(reader,'GET','/conversations',limit=30)[1]==before and [x['id'] for x in name(reader,'Old Cedar')[1]['items']]==[oc];report('actual exact previous unread writer same DB and identical default native response; name search no schema/history mutation',width=w)
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
