#!/usr/bin/env python3
"""Actual group and channel contact identity review, synthetic independent members only."""
import argparse,json,re,tempfile,unicodedata
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with sync_playwright() as pw:
  b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
  for w,scheme in ((320,'dark'),(390,'light')):
   with tempfile.TemporaryDirectory(prefix='public-group-contact-') as tmp:
    s=Installation(a.binary,tmp);s.start()
    try:
     p=b.new_page(viewport={'width':w,'height':844},has_touch=True,is_mobile=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000)
     errors=[];off=[];writes=[]
     def observe(r):
      u=urlsplit(r.url)
      if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:off.append(1)
      if r.method=='POST' and u.path.startswith('/api/v1/chat-groups'):writes.append((u.path,r.post_data_json))
     p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
     p.goto(s.origin+'/');p.get_by_label('Workspace name').fill('Synthetic workspace');p.get_by_label('Your name').fill('Fixture owner');p.get_by_label('Time zone').fill('UTC');p.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());p.get_by_role('button',name='Create workspace').click();expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
     def person(name):
      inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
     def req(who,method,path,body=None,expect_status=200,**q):
      st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**q}),body,who['api_key']);assert st==expect_status,(path,st);return json.loads(raw)
     def mid(x):return x['member']['id']
     def row(d,x):return d.locator('.moot-contact-check:has(input[value="'+mid(x)+'"])')
     def new(kind):
      p.get_by_role('button',name='New chat',exact=True).tap();p.get_by_role('button',name='New '+kind,exact=True).tap();d=p.get_by_role('dialog',name='New '+kind,exact=True);expect(d).to_be_visible();return d
     def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
     def back():p.get_by_role('button',name='Back to Chats',exact=True).tap();expect(p.locator('.moot-chat-list')).to_be_visible()
     def open_chat(g,title):p.locator('button[data-conversation="'+g+'"]').tap();expect(p.locator('#moot-thread-title')).to_have_text(title)
     def add(title,kind):
      p.locator('#moot-thread-info').tap();d=p.get_by_role('dialog',name=title,exact=True);label='Add subscribers' if kind=='channel' else 'Add members';d.get_by_role('button',name=label).tap();d=p.get_by_role('dialog',name=label,exact=True);expect(d).to_be_visible();return d,label
     def tag(d,x):return row(d,x).locator('.moot-picker-tag').inner_text()
     def groupinfo(g):return req(s.owner,'GET','/chat-groups/'+g)['group']
     owner_id=req(s.owner,'GET','/state')['viewer']['id']
     x,y=person('Café'),person('Cafe\u0301')
     d=new('group');assert unicodedata.normalize('NFC',row(d,x).locator('strong').inner_text())==unicodedata.normalize('NFC',row(d,y).locator('strong').inner_text())
     tx,ty=tag(d,x),tag(d,y);assert tx!=ty and all(re.fullmatch(r'Tag [23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{5}-[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{5}',t) for t in (tx,ty))
     expect(d).to_contain_text('Tags do not verify identity');assert not any(mid(z) in d.inner_text() or z['api_key'] in d.inner_text() for z in (x,y))
     p.set_viewport_size({'width':w,'height':330});d.locator('#moot-group-name').fill('Exact team')
     for z in (x,y):
      r=row(d,z);r.scroll_into_view_if_needed();box=r.bounding_box();assert box and box['height']>=44 and box['y']>=0 and box['y']+box['height']<=330,box
      assert r.locator('.moot-picker-tag').evaluate('e=>e.scrollWidth<=e.clientWidth+1')
      assert r.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}')
     row(d,y).tap();expect(d.locator('.moot-group-selected')).to_contain_text(ty)
     listing=d.locator('.moot-contact-checks');listing.evaluate('e=>e.scrollTop=0');listing.scroll_into_view_if_needed()
     for z in (x,y):
      t=row(d,z).locator('.moot-picker-tag');assert t.evaluate('e=>{const r=e.getBoundingClientRect(), l=e.closest(".moot-contact-checks").getBoundingClientRect();return r.top>=Math.max(0,l.top)&&r.bottom<=Math.min(innerHeight,l.bottom)}')
     p.screenshot(path=str(a.out/f'new-group-short-{w}.png'))
     submit=d.get_by_role('button',name='Create group',exact=True);submit.scroll_into_view_if_needed();rect=submit.bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
     assert submit.evaluate('e=>{const r=e.getBoundingClientRect(),h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}')
     p.screenshot(path=str(a.out/f'new-group-confirm-short-{w}.png'))
     submit.tap();expect(d).to_be_hidden();g=p.locator('#moot-thread-title');expect(g).to_have_text('Exact team')
     groups=req(s.owner,'GET','/chat-groups')['groups'];gid=next(g['id'] for g in groups if g['title']=='Exact team')
     assert set(groupinfo(gid)['member_ids'])=={owner_id,mid(y)}
     assert writes==[('/api/v1/chat-groups',{'kind':'group','title':'Exact team','member_ids':[mid(y)]})]
     r=req(s.owner,'POST','/messages',{'conversation':gid,'text':'Private retained fixture','client_message_id':'private'});assert r['message']['id']
     req(y,'GET','/messages',conversation=gid);req(x,'GET','/messages',conversation=gid,expect_status=404)
     report('exact ambiguous contact selection at short viewport creates one group; intended contact can read, decoy cannot',width=w)
     p.set_viewport_size({'width':w,'height':844});back()
     ch=req(s.owner,'POST','/chat-groups',{'kind':'channel','title':'Exact news','member_ids':[]})['group']['id']
     req(s.owner,'POST','/messages',{'conversation':ch,'text':'Retained announcement','client_message_id':'retained'})
     # Directory update is independent; wait ordinary list to observe new conversation.
     expect(p.locator('button[data-conversation="'+ch+'"]')).to_be_visible(timeout=30000)
     open_chat(ch,'Exact news');p.locator('#moot-compose-text').fill('Independent unfinished announcement');d,label=add('Exact news','channel');assert tag(d,x)==tx and tag(d,y)==ty
     expect(d).to_contain_text('New subscribers can read its retained messages');row(d,x).tap();expect(d.locator('.moot-group-selected')).to_contain_text(tx)
     p.set_viewport_size({'width':w,'height':330});row(d,x).scroll_into_view_if_needed();p.screenshot(path=str(a.out/f'grant-channel-short-{w}.png'))
     d.get_by_role('button',name=label,exact=True).tap();expect(d).to_be_hidden();assert writes[-1][1]=={'member_ids':[mid(x)]};req(x,'GET','/messages',conversation=ch);req(y,'GET','/messages',conversation=ch,expect_status=404)
     expect(p.locator('#moot-compose-text')).to_have_value('Independent unfinished announcement')
     report('same exact comparison tags in channel retained-history grant, only confirmed recipient gains access, independent draft preserved',width=w)
     p.set_viewport_size({'width':w,'height':844});back()
     solo=person('Écho');d=new('group');d.locator('#moot-group-name').fill('Review again');row(d,solo).tap();prior=len(writes);echo=person('écho');d.get_by_role('button',name='Create group',exact=True).tap();expect(d.get_by_role('status')).to_contain_text('Selected contacts changed');expect(d.get_by_role('button',name='Create group',exact=True)).to_be_disabled();expect(d.locator('#moot-group-name')).to_have_value('Review again');assert len(writes)==prior;close(d)
     d=new('group');assert tag(d,solo)!=tag(d,echo);close(d)
     report('new equivalent name invalidates initial selection before group write; title retained, no automatic grant',width=w)
     removed=person('Removed contact');changed=person('Changed contact');open_chat(ch,'Exact news');d,label=add('Exact news','channel');row(d,removed).tap();s.owner_api('DELETE','/members/'+mid(removed));d.get_by_role('button',name=label).tap();expect(d.get_by_role('status')).to_contain_text('changed');assert len(writes)==prior;close(d)
     d,label=add('Exact news','channel');row(d,changed).tap();s.owner_api('PATCH','/members/'+mid(changed),{'name':'Renamed contact'});d.get_by_role('button',name=label).tap();expect(d.get_by_role('status')).to_contain_text('changed');assert len(writes)==prior;close(d)
     report('removed or renamed selected contact cannot receive existing private retained history, no write dispatched',width=w)
     d,label=add('Exact news','channel');row(d,changed).tap();held=[]
     def hold(r):
      if not held:
       res=r.fetch();assert res.status==200;held.append((r,res))
      else:r.continue_()
     p.route('**/api/v1/members?*',hold);d.get_by_role('button',name=label).tap()
     for _ in range(100):
      if held:break
      p.wait_for_timeout(20)
     assert held;s.owner_api('PATCH','/members/'+mid(changed),{'app':'Changed after held receipt'});held[0][0].fulfill(response=held[0][1]);expect(d.get_by_role('status')).to_contain_text('changed');assert len(writes)==prior;close(d);p.unroute('**/api/v1/members?*',hold)
     report('held real older roster followed by new app identity observation cannot grant',width=w)
     d,label=add('Exact news','channel');row(d,changed).tap();held=[];p.route('**/api/v1/members?*',hold);d.get_by_role('button',name=label).tap()
     for _ in range(100):
      if held:break
      p.wait_for_timeout(20)
     assert held;close(d)
     expect(p.locator('#moot-compose-text')).to_have_value('Independent unfinished announcement')
     back();p.get_by_role('button',name='Switch workspace',exact=True).tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap()
     p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(y['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(t in str(e).lower() for t in ('canceled','not found','invalid'))
     assert len(writes)==prior and not p.get_by_role('dialog',name='Add subscribers').count() and not p.locator('button[data-conversation="'+ch+'"]').count()
     p.unroute('**/api/v1/members?*',hold)
     report('held old-account grant cannot dispatch after explicit disconnect and new account; independent old draft was retained before sign-out',width=w)
     if a.previous:
      s.stop();s.binary=str(a.previous.resolve());s.start();assert mid(y) in groupinfo(gid)['member_ids'] and mid(x) not in groupinfo(gid)['member_ids'];req(y,'GET','/messages',conversation=gid);req(x,'GET','/messages',conversation=gid,expect_status=404)
      s.stop();s.binary=str(a.binary.resolve());s.start();assert mid(x) in groupinfo(ch)['member_ids'] and mid(y) not in groupinfo(ch)['member_ids']
     assert not errors and not off,(errors,off);p.close()
     report('same database previous stock writer exact group membership/access intact; no off-origin traffic',width=w)
    finally:s.stop()
  b.close()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
