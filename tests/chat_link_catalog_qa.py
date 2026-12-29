#!/usr/bin/env python3
"""Ordinary public standalone shared links, exact bounded current conversation."""
import argparse,base64,json,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit,parse_qs
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw): print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-chat-links-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Shared links fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   readers=[person('Reader '+str(w)) for w in (320,390)];other=person('Unrelated')
   group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Shared links','member_ids':[x['member']['id'] for x in readers]})['group']['id']
   private=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Private decoy','member_ids':[other['member']['id']]})['group']['id']
   channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Channel links','member_ids':[readers[1]['member']['id']]})['group']['id']
   oid=s.owner_api('GET','/state')['viewer']['id'];dm='dm:'+'|'.join(sorted([oid,other['member']['id']]))
   def send(conv,text): return s.owner_api('POST','/messages',{'conversation':conv,'text':text})['message']['id']
   literal="https://example.invalid/O'Reilly";mid=send(group,'Tamil தமிழ் '+literal+' and https://second.invalid/p.')
   send(group,'Not a link https://user@secret.invalid/a')
   for i in range(61):send(group,'No link '+str(i))
   send(private,'https://private.invalid/');send(dm,'https://dm.invalid/');channel_mid=send(channel,'https://channel.invalid/');send('room','https://room.invalid/');caption_id=s.owner_api('POST','/chat-attachments',{'conversation':'room','name':'Local note.txt','data_base64':base64.b64encode(b'Synthetic local note').decode(),'client_message_id':'link-caption-fixture','text':'Visible caption https://caption.invalid/only'})['message']['id']
   def req(who,method,path,body=None,**q):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**q}),body,who['api_key']);return st,json.loads(raw)
   for conv in (private,dm,channel):
    status=req(readers[0],'GET','/messages',conversation=conv,limit=20)[0];assert status in (403,404),status
   assert req(readers[1],'GET','/messages',conversation=channel,limit=20)[0]==200
   report('existing native current read scope rejects unrelated group/DM/channel; allowed channel unchanged')
   for width,scheme,reader in zip((320,390),('dark','light'),readers):
    st,r=req(reader,'GET','/messages',conversation=group,limit=1);assert st==200;tail=r['messages'][-1]['id']
    assert req(reader,'POST','/conversations/read',{'conversation':group,'through_id':tail})[0]==200
    ctx=b.new_context(viewport={'width':width,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme,service_workers='block')
    p=ctx.new_page();p.set_default_timeout(25000);outside=[];writes=[];payload=[];pages=[];errors=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method=='GET' and u.path=='/api/v1/messages' and parse_qs(u.query).get('limit')==['20']:pages.append(parse_qs(u.query))
     if u.path.endswith(('/preview','/download')):payload.append(u.path)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append(u.path)
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
    p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();p.locator('button[data-conversation="'+group+'"]').tap()
    p.wait_for_function("()=>document.querySelectorAll('.moot-log [data-msg-id]').length>0")
    assert not p.locator('[data-msg-id="'+str(mid)+'"]').count()
    p.locator('#moot-compose-text').fill('Unsent exact draft')
    writes.clear();p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('button',name='Links',exact=True).tap()
    d=p.get_by_role('dialog',name='Links · Shared links');status=d.locator('#moot-catalog-status');rows=d.locator('#moot-catalog-results li');older=d.get_by_role('button',name='Older messages');newer=d.get_by_role('button',name='Newer messages')
    expect(status).to_contain_text('No links in these messages. Older messages may contain links.');assert len(pages)==1 and rows.count()==0
    older.tap();expect(status).to_contain_text('No links in these messages. Older messages may contain links.');assert len(pages)==2
    older.tap();expect(status).to_contain_text('No links in these messages. Older messages may contain links.');assert len(pages)==3
    older.tap();expect(rows).to_have_count(1);expect(status).to_contain_text('No older messages.');expect(rows).to_contain_text(literal);expect(rows).to_contain_text('+1 more');assert not rows.locator('a').count()
    assert 'secret.invalid' not in d.inner_text() and 'private.invalid' not in d.inner_text()
    p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100)
    rects=[]
    for ctr in (d.get_by_role('button',name='Close',exact=True),newer,rows.first.locator('button')):
     r=ctr.bounding_box();assert r and r['height']>=44 and r['width']>=44 and 0<=r['y'] and r['y']+r['height']<=330,r
     assert ctr.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return e===h||e.contains(h)})}"),r;rects.append(r)
    p.screenshot(path=str(a.out/f'links-{width}.png'));p.set_viewport_size({'width':width,'height':820})
    send(group,'Unread after catalogue '+str(width))
    rows.first.locator('button').tap();expect(d).to_be_hidden();source=p.locator('[data-msg-id="'+str(mid)+'"]');expect(source.locator('a')).to_have_count(2);expect(p.locator('#moot-compose-text')).to_have_value('Unsent exact draft')
    assert not writes and not outside and not payload and not errors
    p.get_by_role('button',name='Back to links').tap();expect(rows).to_have_count(1);expect(rows.first.locator('button')).to_be_focused();assert not writes
    report('actual bounded empty batches, valid literal multi-link row, compact controls, exact original and return, unsent draft and no implicit read/write/network',width=width,geometry=rects)
    # Revoke after older history native response is obtained, before delivery;
    # the second ordinary scope check must not paint the previously valid URL.
    newer.tap();expect(status).to_contain_text('No links in these messages.')
    def held(route):
     if parse_qs(urlsplit(route.request.url).query).get('limit')==['20']:
      response=route.fetch();s.owner_api('DELETE','/chat-groups/'+group+'/members/'+reader['member']['id']);route.fulfill(response=response)
     else:route.continue_()
    p.route('**/api/v1/messages?*',held);older.tap();expect(d).to_be_hidden(timeout=30000)
    assert req(reader,'GET','/messages',conversation=group,limit=20)[0] in (403,404) and not p.get_by_text(literal,exact=True).count()
    assert not outside and not payload and not errors
    report('held previously authorized history response after membership revocation never paints links',width=width)
    ctx.close()
   # Actual read-only subscriber and exact source changed before opening.
   p=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True)
   def login(reader):
    p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
   p.goto(s.origin+'/');login(readers[1]);p.locator('button[data-conversation="'+channel+'"]').tap();expect(p.locator('[data-msg-id="'+str(channel_mid)+'"]')).to_be_visible()
   p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('button',name='Links',exact=True).tap()
   d=p.get_by_role('dialog',name='Links · Channel links');row=d.locator('#moot-catalog-results button');expect(row).to_have_count(1)
   s.owner_api('DELETE','/messages/'+str(channel_mid));row.tap();expect(d.locator('#moot-catalog-status')).to_contain_text(__import__('re').compile('changed|no longer available'));assert not row.count()
   d.get_by_role('button',name='Check again').tap();expect(d.locator('#moot-catalog-status')).to_contain_text('No older messages.');assert not row.count()
   report('ordinary channel subscriber sees links; deleted exact source remains unavailable and explicit refresh is empty')
   d.get_by_role('button',name='Close',exact=True).tap()
   held_mid=send(channel,'https://held-account.invalid/')
   held=[]
   def hold(route):
    if parse_qs(urlsplit(route.request.url).query).get('limit')==['20']:
     real=route.fetch();assert real.status==200;held.append((route,real))
    else:route.continue_()
   p.route('**/api/v1/messages?*',hold);p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('button',name='Links',exact=True).tap()
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held and held[0][1].json()['messages'][-1]['id']==held_mid
   d.get_by_role('button',name='Close',exact=True).tap();p.get_by_role('button',name='Back to Chats',exact=True).tap();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();login(other)
   rr,rs=held[0]
   try:rr.fulfill(response=rs)
   except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid')),str(e)
   p.wait_for_timeout(200);assert not d.count() and 'held-account.invalid' not in p.locator('.moot-chat-list').inner_text()
   report('held actual link page cannot restore results after reconnect as another account')
   # The newly connected ordinary contact can read its own DM and room only.
   p.unroute('**/api/v1/messages?*',hold);payload=[];outside=[]
   p.on('request',lambda r:payload.append(r.url) if urlsplit(r.url).path.endswith(('/preview','/download')) else outside.append(r.url) if r.url.startswith('http') and not r.url.startswith(s.origin) else None)
   for conv,label,url,count in ((dm,'Fixture owner','https://dm.invalid/',1),('room','Shared links fixture','https://caption.invalid/only',2)):
    p.locator('button[data-conversation="'+conv+'"]').tap();p.wait_for_function("()=>document.querySelectorAll('.moot-log [data-msg-id]').length>0")
    p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('button',name='Links',exact=True).tap()
    dlg=p.get_by_role('dialog',name='Links · '+label);results=dlg.locator('#moot-catalog-results');expect(results.locator('button')).to_have_count(count);expect(results).to_contain_text(url);assert not results.locator('a').count() and 'held-account.invalid' not in results.inner_text()
    if conv=='room':
     results.get_by_role('button',name='Open message containing '+url).tap();expect(p.locator('[data-msg-id="'+str(caption_id)+'"] .msg-text a')).to_have_text(url)
     p.get_by_role('button',name='Back to links').tap();expect(results.locator('button')).to_have_count(count)
    dlg.get_by_role('button',name='Close',exact=True).tap();p.get_by_role('button',name='Back to Chats',exact=True).tap()
   assert not payload and not outside
   p.close();report('ordinary current DM and room catalogue, visible attachment caption exact source, no implicit attachment payload or external request')
   b.close()
   if a.previous:
    s.stop();s.binary=a.previous;s.start();assert req(s.owner,'GET','/messages',conversation=group,limit=20)[0]==200
    report('previous exact public writer opens same database and ordinary history intact')
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
