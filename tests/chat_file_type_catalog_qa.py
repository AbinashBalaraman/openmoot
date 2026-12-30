#!/usr/bin/env python3
"""Actual public per-chat file-type filters through ordinary installed browser."""
import argparse,base64,json,tempfile,sqlite3
from pathlib import Path
from urllib.parse import urlsplit,urlencode,parse_qs
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation
from received_png_viewer_qa import drawing

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(name,**kw): print(json.dumps(dict(check=name,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-file-type-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Synthetic file types');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   readers=[person('Reader 320'),person('Reader 390')];other=person('Private contact');ids=[r['member']['id'] for r in readers];oid=s.owner_api('GET','/state')['viewer']['id']
   group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Shared drawings','member_ids':ids})['group']['id'];channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Announcements','member_ids':ids})['group']['id'];hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Private drawings','member_ids':[other['member']['id']]})['group']['id'];dm='dm:'+'|'.join(sorted([oid,other['member']['id']]))
   def cat(who=readers[0],conv=group,**q):return req(who,'GET','/chat-attachments',conversation=conv,**q)
   def send(conv,name,blob=b'opaque bytes',**extra):
    st,res=req(s.owner,'POST','/chat-attachments',{'conversation':conv,'name':name,'text':'Literal synthetic caption','data_base64':base64.b64encode(blob).decode(),'client_message_id':'typed-file-'+str(send.n),**extra});send.n+=1;assert st==200,(st,res);return res['message']['id']
   send.n=0
   raw=cat()[1];assert raw=={'conversation':group,'attachments':[],'next_before':None}
   if not a.baseline:
    assert cat(type='voice')[1]=={**raw,'type':'voice'}
    with sqlite3.connect(s.data/'openmoot.db') as db:assert not db.execute("SELECT 1 FROM sqlite_schema WHERE name IN ('chat_voice_notes','chat_attachments')").fetchall()
   old=send(group,'Old drawing.PNG',drawing());opaque_img=send(group,'Imperfect.jpg');images=[old,opaque_img]
   for n in range(20):images.append(send(group,f'File {n:02}.GIF'))
   docs=[send(group,f'Notes {n:02}.pdf') for n in range(24)]
   fake_suffix=send(group,'not-image.png.txt');ordinary_voice=send(group,'Opaque.webm')
   if not a.baseline:
    assert cat(type='voice')[1]['attachments']==[]
    assert ordinary_voice in [m['id'] for m in cat(type='other')[1]['attachments']]
    with sqlite3.connect(s.data/'openmoot.db') as db:assert not db.execute("SELECT 1 FROM sqlite_schema WHERE name='chat_voice_notes'").fetchall()
   voice=send(group,'internal-generated-voice.webm',data_base64=(Path(__file__).parent/'fixtures/voice-note-chromium-silence.b64').read_text().strip(),voice_note={'mime_type':'audio/webm;codecs=opus','duration_ms':1600})
   hidden_id=send(hidden,'Hidden private.png');dm_id=send(dm,'Hidden direct.png');channel_id=send(channel,'Channel picture.jpg');room_id=send('room','Room picture.webp');deleted=send(group,'removed.jpeg');s.owner_api('DELETE','/messages/'+str(deleted))
   for n in range(65):s.owner_api('POST','/messages',{'conversation':group,'text':'Later ordinary post '+str(n)})
   def page(reader,w,scheme):
    ctx=b.new_context(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme,service_workers='block');p=ctx.new_page();p.set_default_timeout(25000)
    p.goto(s.origin+'/');login(p,reader);return ctx,p
   def login(p,reader):
    p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
   def open_files(p,conv=group,title='Shared drawings',draft=None):
    p.locator('button[data-conversation="'+conv+'"]').tap();expect(p.locator('#moot-thread-title')).to_have_text(title);p.wait_for_function("()=>document.querySelectorAll('.moot-log [data-msg-id]').length>0");
    if draft is not None:p.locator('#moot-compose-text').fill(draft)
    p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('button',name='Photos & files',exact=True).tap();return p.get_by_role('dialog',name='Photos & files · '+title)
   if a.baseline:
    for w,scheme,reader in zip((320,390),('dark','light'),readers):
     ctx,p=page(reader,w,scheme);d=open_files(p);expect(d.locator('#moot-catalog-results li')).to_have_count(20);assert d.get_by_role('button',name='Images',exact=True).count()==0 and 'Old drawing.PNG' not in d.inner_text();p.screenshot(path=str(a.out/f'baseline-{w}.png'));report('exact stock current-chat catalogue has no type controls; older image hidden behind recent other files',width=w);ctx.close()
    b.close();return
   def paged(kind,who=readers[0],conv=group):
    out=[];before=None
    while True:
     st,d=cat(who,conv,type=kind,**({'before':before} if before else {}));assert st==200 and d['type']==kind and d['conversation']==conv;rows=d['attachments'];assert len(rows)<=20;out.extend(rows);before=d['next_before'];
     if not before:break
     assert before==rows[-1]['id']
    return out
   assert [m['id'] for m in paged('images')]==images[::-1]
   assert [m['id'] for m in paged('voice')]==[voice]
   assert [m['id'] for m in paged('other')]==[ordinary_voice,fake_suffix]+docs[::-1]
   assert {m['id'] for m in paged('all')}==set(images+docs+[fake_suffix,ordinary_voice,voice])
   assert cat()[1]=={k:v for k,v in cat(type='all')[1].items() if k!='type'}
   assert cat(type='unknown')[0]==400 and cat(type='images',limit=21)[0]==400 and cat(type='voice',before=0)[0]==400
   for c in (hidden,dm):assert cat(conv=c,type='images')[0]==404
   assert [m['id'] for m in paged('images',conv=channel)]==[channel_id] and [m['id'] for m in paged('images',conv='room')]==[room_id]
   assert all(set(m)=={'id','kind','conversation','author','created_at','attachment'} and 'bytes' not in m['attachment'] for kind in ['images','voice','other'] for m in paged(kind))
   report('native type partition before bounded descending cursor; optional voice schema not created by reads; legacy default exact, ACL and deleted rows excluded; no payload')
   for width,scheme,reader in zip((320,390),('dark','light'),readers):
    st,res=req(reader,'GET','/messages',conversation=group,limit=1);assert st==200;tail=res['messages'][-1]['id'];assert req(reader,'POST','/conversations/read',{'conversation':group,'through_id':tail})[0]==200
    ctx,p=page(reader,width,scheme);writes=[];payload=[];outside=[];errors=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if u.path.endswith(('/preview','/download')):payload.append(u.path)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append(u.path)
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));d=open_files(p,draft='Unsent exact draft');caption=p.locator('#moot-compose-text');writes.clear();rows=d.locator('#moot-catalog-results li');expect(rows).to_have_count(20)
    p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100)
    controls=[d.get_by_role('button',name=k,exact=True) for k in ('All','Images','Voice','Other')]
    rects=[]
    for ctr in controls:
     r=ctr.bounding_box();assert r and r['height']>=44 and r['width']>=44 and 0<=r['y'] and r['y']+r['height']<=330,r
     assert ctr.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return e===h||e.contains(h)})}"),r;rects.append(r)
    assert controls[0].evaluate('e=>getComputedStyle(e).backgroundColor')!=controls[1].evaluate('e=>getComputedStyle(e).backgroundColor');p.screenshot(path=str(a.out/f'types-short-{width}.png'));p.set_viewport_size({'width':width,'height':820})
    controls[1].tap();expect(d.locator('#moot-catalog-help')).to_contain_text('by filename');expect(rows).to_have_count(20);expect(rows.first).to_contain_text('File 19.GIF');expect(controls[1]).to_have_attribute('aria-pressed','true')
    d.get_by_role('button',name='Older files').tap();expect(rows).to_have_count(2);expect(d.locator('#moot-catalog-results')).to_contain_text('Imperfect.jpg');expect(d.locator('#moot-catalog-results')).to_contain_text('Old drawing.PNG');p.screenshot(path=str(a.out/f'images-{width}.png'))
    send(group,f'Unrelated after catalogue {width}.txt')
    d.get_by_role('button',name='Open message for Old drawing.PNG').tap();expect(d).to_be_hidden();source=p.locator('[data-msg-id="'+str(old)+'"]');expect(source).to_contain_text('Old drawing.PNG');expect(caption).to_have_value('Unsent exact draft');assert not writes and not payload and not outside and not errors
    p.get_by_role('button',name='Back to files').tap();expect(controls[1]).to_have_attribute('aria-pressed','true');expect(rows).to_have_count(2);expect(d.get_by_role('button',name='Open message for Old drawing.PNG')).to_be_focused()
    controls[2].tap();expect(rows).to_have_count(1);expect(d.locator('#moot-catalog-results')).to_contain_text('Voice message');assert 'internal-generated' not in d.inner_text();controls[3].tap();expect(rows).to_have_count(20);expect(d.locator('#moot-catalog-results')).to_contain_text('Opaque.webm');expect(d.locator('#moot-catalog-results')).to_contain_text('not-image.png.txt');assert not rows.get_by_text('Voice message').count()
    # Hold a prior native image response while selecting Voice; late receipt
    # must not overwrite the current type or render unrequested filenames.
    held=[]
    def hold(route):
     q=parse_qs(urlsplit(route.request.url).query)
     if q.get('type')==['images'] and not held:
      actual=route.fetch();assert actual.status==200;held.append((route,actual))
     else:route.continue_()
    p.route('**/api/v1/chat-attachments?*',hold);controls[1].tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert held;controls[2].tap();expect(rows).to_have_count(1);expect(d.locator('#moot-catalog-results')).to_contain_text('Voice message')
    rr,rs=held[0]
    try:rr.fulfill(response=rs)
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid')),str(e)
    p.wait_for_timeout(150);expect(controls[2]).to_have_attribute('aria-pressed','true');expect(rows).to_have_count(1);expect(d.locator('#moot-catalog-results')).to_contain_text('Voice message');p.unroute('**/api/v1/chat-attachments?*',hold)
    assert not writes and not payload and not outside and not errors
    report('ordinary filter chips, exact older image and Back restoring same filter/page/draft; structured voice only, stale held filter response ignored, no payload/write/read ACK',width=width,geometry=rects)
    # Use the actual authorized response before removing the member. Fresh
    # scope after it arrives must stop rendering and retire the stale chat.
    def revoke(route):
     q=parse_qs(urlsplit(route.request.url).query)
     if q.get('type')==['images']:
      actual=route.fetch();assert actual.status==200;s.owner_api('DELETE','/chat-groups/'+group+'/members/'+reader['member']['id']);route.fulfill(response=actual)
     else:route.continue_()
    p.route('**/api/v1/chat-attachments?*',revoke);controls[1].tap();expect(d).to_be_hidden(timeout=30000);assert cat(reader,type='images')[0]==404 and not p.get_by_text('File 19.GIF',exact=True).count();assert not payload and not outside and not errors
    report('native typed response held across membership revoke never paints results',width=width);ctx.close()
   # Keep a channel reader in an active ordinary scope and switch identities
   # while the filtered receipt is held, then deliver only the old response.
   ctx,p=page(readers[1],390,'light');d=open_files(p,channel,'Announcements');expect(d.locator('#moot-catalog-results li')).to_have_count(1)
   held=[]
   def hold_account(route):
    if parse_qs(urlsplit(route.request.url).query).get('type')==['images']:
     real=route.fetch();assert real.status==200;held.append((route,real))
    else:route.continue_()
   p.route('**/api/v1/chat-attachments?*',hold_account);d.get_by_role('button',name='Images',exact=True).tap()
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held;d.get_by_role('button',name='Close',exact=True).tap();p.get_by_role('button',name='Back to Chats',exact=True).tap();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();login(p,other)
   rr,rs=held[0]
   try:rr.fulfill(response=rs)
   except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid')),str(e)
   p.wait_for_timeout(150);assert not d.count() and 'Channel picture.jpg' not in p.locator('.moot-chat-list').inner_text();ctx.close();report('old account typed metadata cannot paint after actual disconnect and new identity')
   if a.previous:
    s.stop();s.binary=str(a.previous.resolve());s.start();old_page=cat(s.owner,group)[1];assert 'type' not in old_page and old_page['attachments'];s.stop();s.binary=str(a.binary.resolve());s.start();assert cat(s.owner,group)[1]==old_page;report('prior exact writer on same untouched database retains exact All catalogue response')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);p.add_argument('--baseline',action='store_true');main(p.parse_args())
