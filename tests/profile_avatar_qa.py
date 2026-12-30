#!/usr/bin/env python3
"""Actual stock human photo set/remove, bounded raw pixels and scoped access."""
import argparse,base64,io,json,sqlite3,tempfile,time
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from PIL import Image,PngImagePlugin
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with sync_playwright() as pw:
  b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
  for w,scheme in ((320,'dark'),(390,'light')):
   with tempfile.TemporaryDirectory(prefix='public-avatar-') as tmp:
    s=Installation(a.binary,tmp);s.start()
    try:
     p=b.new_page(viewport={'width':w,'height':844},has_touch=True,is_mobile=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000)
     errors=[];off=[];writes=[]
     def observe(r):
      u=urlsplit(r.url)
      if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:off.append(1)
      if r.method=='PATCH' and u.path=='/api/v1/profile-avatars/me':writes.append(r.post_data_json)
     p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
     p.goto(s.origin+'/');p.get_by_label('Workspace name').fill('Synthetic workspace');p.get_by_label('Your name').fill('Fixture owner');p.get_by_label('Time zone').fill('UTC');p.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());p.get_by_role('button',name='Create workspace').click();expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
     def person(name,kind='human'):
      invite=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':invite['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
     def req(who,method,path,body=None,status=200,**q):
      st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**q}),body,who['api_key']);assert st==status,(method,path,st,status);return json.loads(raw)
     def mid(x):return x['member']['id']
     normal_state=req(s.owner,'GET','/state');assert 'profile_avatars_available' not in normal_state
     owner_id=normal_state['viewer']['id'];guest=person('Guest profile');gid=mid(guest);agent=person('Agent profile','agent')
     assert req(guest,'GET','/state',profile_avatars=1)['profile_avatars_available'] is True and req(agent,'GET','/state',profile_avatars=1)['profile_avatars_available'] is False
     def login(page,who):
      page.goto(s.origin+'/');page.locator('#connect-room').fill(s.owner['room_code']);page.locator('#connect-key').fill(who['api_key']);page.locator('form[data-form=connect] button[type=submit]').tap();expect(page.locator('.moot-chat-list')).to_be_visible(timeout=25000)
     q=b.new_page(viewport={'width':w,'height':844},has_touch=True,is_mobile=True,color_scheme=scheme,service_workers='block');q.set_default_timeout(25000);q.on('pageerror',lambda _:errors.append(1));q.on('request',observe);login(q,guest)
     def more(page):
      page.get_by_role('button',name='Settings and account',exact=True).tap();page.get_by_role('dialog',name='Account').get_by_role('button',name='Profile & appearance').tap();expect(page.locator('.om-preferences')).to_be_visible()
     def photo(page):
      page.get_by_role('button',name='Profile photo',exact=True).tap();d=page.get_by_role('dialog',name='Profile photo',exact=True);expect(d).to_be_visible();expect(d.locator('#om-photo-file')).to_be_enabled();return d
     def back(page):page.get_by_role('button',name='Back to Chats',exact=True).tap();expect(page.locator('.moot-chat-list')).to_be_visible()
     def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
     def own(who):return req(who,'GET','/profile-avatars/me')
     def solid(r,g,b):return base64.b64encode(bytes((r,g,b))*96*96).decode()
     def fixture():
      im=Image.new('RGB',(240,120),'red');im.paste((15,170,75),(120,0,240,120));meta=PngImagePlugin.PngInfo();meta.add_text('Private-fixture','NEVER_SEND_SOURCE_METADATA');dst=io.BytesIO();im.save(dst,format='PNG',pnginfo=meta);return dst.getvalue()
     def select(d,jpeg=False):
      if jpeg:
       im=Image.new('RGB',(240,120),'red');im.paste((15,170,75),(120,0,240,120));exif=Image.Exif();exif[274]=6;exif[270]='NEVER_SEND_SOURCE_METADATA';dst=io.BytesIO();im.save(dst,format='JPEG',quality=95,exif=exif);payload={'name':'private-oriented-photo.jpg','mimeType':'image/jpeg','buffer':dst.getvalue()}
      else:payload={'name':'private-source-photo.png','mimeType':'image/png','buffer':fixture()}
      d.locator('#om-photo-file').set_input_files(payload);expect(d.locator('#om-photo-preview')).to_be_visible();expect(d.get_by_role('button',name='Save photo')).to_be_enabled()
     def shown(page,id):return page.locator('[data-human-avatar="'+id+'"] .om-profile-avatar-image')
     more(p);d=photo(p);expect(d.locator('#om-photo-current-label')).to_contain_text('initials');assert own(s.owner)['revision'] is None
     p.set_viewport_size({'width':w,'height':330});select(d);d.locator('#om-photo-crop').fill('100');d.locator('#om-photo-canvas').scroll_into_view_if_needed();p.screenshot(path=str(a.out/f'crop-short-{w}.png'));assert not writes
     expect(d.get_by_role('button',name='Check current photo')).to_be_hidden()
     save=d.get_by_role('button',name='Save photo',exact=True);save.scroll_into_view_if_needed();rect=save.bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
     p.screenshot(path=str(a.out/f'confirm-short-{w}.png'));save.tap();expect(d.locator('#om-photo-status')).to_have_text('Profile photo saved.')
     receipt=own(s.owner);assert receipt['rgb_base64']==solid(15,170,75) and len(writes)==1 and set(writes[0])=={'expected_revision','rgb_base64'} and writes[0]['expected_revision'] is None
     assert 'NEVER_SEND_SOURCE_METADATA' not in json.dumps(writes) and 'private-source-photo' not in json.dumps(writes)
     assert own(guest)['revision'] is None;assert req(guest,'GET','/profile-avatars/'+owner_id)['rgb_base64']==receipt['rgb_base64']
     req(agent,'GET','/profile-avatars',status=404);req(agent,'GET','/profile-avatars/'+owner_id,status=404);req(agent,'PATCH','/profile-avatars/me',{'expected_revision':None,'rgb_base64':solid(1,2,3)},status=404)
     req(s.owner,'PATCH','/profile-avatars/'+gid,{'expected_revision':None,'rgb_base64':solid(1,2,3)},status=404)
     observer=req(s.owner,'POST','/observers',{'label':'Synthetic read-only observer'})
     status,_=s.request('GET','/api/v1/profile-avatars/'+owner_id+'?'+urlencode({'room':s.owner['room_code']}),key=observer['observer_key']);assert status in (401,403,404)
     with sqlite3.connect(s.data/'openmoot.db') as db:
      raw,=db.execute('SELECT rgb FROM member_avatars WHERE member_id=?',(owner_id,)).fetchone();assert len(raw)==27648 and raw==base64.b64decode(receipt['rgb_base64'])
     close(d);p.set_viewport_size({'width':w,'height':844});expect(shown(p,owner_id).first).to_be_visible(timeout=25000)
     more(q);q.get_by_role('button',name='People & invitations').tap();expect(shown(q,owner_id).first).to_be_visible(timeout=25000);assert shown(q,owner_id).first.get_attribute('src').startswith('data:image/png;base64,')
     q.screenshot(path=str(a.out/f'other-device-contacts-{w}.png'))
     report('explicit ordinary crop and save only bounded RGB pixels, no filename/source metadata; current independent guest sees same PNG, agent/observer and other-member write denied',width=w)
     dm='dm:'+('|'.join(sorted((owner_id,gid))));m=req(s.owner,'POST','/messages',{'conversation':dm,'text':'Synthetic private greeting','client_message_id':'photo-test'})['message']
     back(q);expect(q.locator('button[data-conversation="'+dm+'"]')).to_be_visible(timeout=30000);row=q.locator('button[data-conversation="'+dm+'"]');expect(row.locator('.om-profile-avatar-image')).to_be_visible(timeout=25000);row.tap();expect(q.locator('#moot-thread-avatar .om-profile-avatar-image')).to_be_visible(timeout=25000);expect(q.locator('[data-msg-id="'+str(m['id'])+'"]')).to_be_visible(timeout=25000);assert not q.locator('[data-msg-id="'+str(m['id'])+'"] .om-profile-avatar-image').count();q.screenshot(path=str(a.out/f'other-device-chat-{w}.png'));back(q)
     group=req(s.owner,'POST','/chat-groups',{'kind':'group','title':'Photo group','member_ids':[gid]})['group']['id'];gm=req(s.owner,'POST','/messages',{'conversation':group,'text':'Synthetic group greeting','client_message_id':'photo-group'})['message'];expect(q.locator('button[data-conversation="'+group+'"]')).to_be_visible(timeout=30000);q.locator('button[data-conversation="'+group+'"]').tap();expect(q.locator('[data-msg-id="'+str(gm['id'])+'"] .om-profile-avatar-image')).to_be_visible(timeout=25000);q.screenshot(path=str(a.out/f'other-device-group-{w}.png'));back(q)
     report('actual current contact photo in Chats row, exact DM header and sender bubble on independent account; no avatar bytes in default state',width=w)
     # Exact current other account can choose its own, owner cannot mutate it.
     more(q);d2=photo(q);select(d2,jpeg=True);d2.locator('#om-photo-crop').fill('0');d2.get_by_role('button',name='Save photo').tap();expect(d2.locator('#om-photo-status')).to_have_text('Profile photo saved.');guest_pixels=own(guest)['rgb_base64'];raw=base64.b64decode(guest_pixels);assert len(raw)==27648 and raw[(48*96+48)*3]>245 and max(raw[(48*96+48)*3+1:(48*96+48)*3+3])<10 and own(s.owner)['revision']==receipt['revision'];close(d2)
     # Invalid and oversize native and local source do not replace current bytes.
     d=photo(p);prior=len(writes)
     d.locator('#om-photo-file').set_input_files({'name':'not-real.png','mimeType':'image/png','buffer':b'not an image'});expect(d.locator('#om-photo-status')).to_contain_text('Could not open');assert len(writes)==prior
     d.locator('#om-photo-file').set_input_files({'name':'large.png','mimeType':'image/png','buffer':b'x'*(8*1024*1024+1)});expect(d.locator('#om-photo-status')).to_contain_text('within 8 MiB');assert len(writes)==prior
     im=Image.new('RGB',(4097,1));dst=io.BytesIO();im.save(dst,format='PNG');d.locator('#om-photo-file').set_input_files({'name':'oversize-dimension.png','mimeType':'image/png','buffer':dst.getvalue()});expect(d.locator('#om-photo-status')).to_contain_text('4096 × 4096');assert len(writes)==prior
     for bad in ('x',base64.b64encode(b'a'*27649).decode(),'<svg>'):
      req(s.owner,'PATCH','/profile-avatars/me',{'expected_revision':receipt['revision'],'rgb_base64':bad},status=400)
     req(s.owner,'PATCH','/profile-avatars/me',{'expected_revision':receipt['revision'],'rgb_base64':solid(1,2,3),'member_id':gid},status=400)
     assert own(s.owner)==receipt and own(guest)['rgb_base64']==guest_pixels
     report('own-human distinct per-account photo; actual EXIF-oriented JPEG crop; invalid and oversized local and native input cannot overwrite existing image',width=w)
     # Competing owner changes after modal review; stale set refuses and preserves proposed crop.
     select(d);d.locator('#om-photo-crop').fill('0');updated=req(s.owner,'PATCH','/profile-avatars/me',{'expected_revision':receipt['revision'],'rgb_base64':solid(0,0,255)})
     d.get_by_role('button',name='Save photo').tap();expect(d.locator('#om-photo-status')).to_contain_text('changed elsewhere');assert own(s.owner)==updated
     expect(d.get_by_role('button',name='Save photo')).to_be_disabled();d.get_by_role('button',name='Check current photo').tap();expect(d.locator('#om-photo-status')).to_contain_text('differs');expect(d.get_by_role('button',name='Save photo')).to_be_enabled()
     lost=[]
     def lose(route):
      if route.request.method=='PATCH' and not lost:
       res=route.fetch();assert res.status==200;lost.append(1);route.abort('failed')
      else:route.continue_()
     p.route('**/api/v1/profile-avatars/me?*',lose);d.get_by_role('button',name='Save photo').tap();expect(d.locator('#om-photo-status')).to_contain_text('not confirmed');assert own(s.owner)['rgb_base64']==solid(255,0,0)
     n=len(writes);d.get_by_role('button',name='Check current photo').tap();expect(d.locator('#om-photo-status')).to_contain_text('matches your choice');assert len(writes)==n and lost==[1]
     p.unroute('**/api/v1/profile-avatars/me?*',lose)
     report('stale photo revision refused; read-only current review then deliberate new save; lost successful response recovered by GET without replay',width=w)
     # Exact stale remove refused, then deliberate remove with lost receipt.
     current=own(s.owner);replacement=req(s.owner,'PATCH','/profile-avatars/me',{'expected_revision':current['revision'],'rgb_base64':solid(20,40,60)})
     d.get_by_role('button',name='Remove photo').tap();expect(d.locator('#om-photo-status')).to_contain_text('changed elsewhere');assert own(s.owner)==replacement
     d.get_by_role('button',name='Check current photo').tap();expect(d.locator('#om-photo-status')).to_contain_text('differs');lost=[];p.route('**/api/v1/profile-avatars/me?*',lose);d.get_by_role('button',name='Remove photo').tap();expect(d.locator('#om-photo-status')).to_contain_text('not confirmed');assert own(s.owner)['revision'] is None;n=len(writes);d.get_by_role('button',name='Check current photo').tap();expect(d.locator('#om-photo-status')).to_contain_text('matches your choice');assert len(writes)==n
     p.unroute('**/api/v1/profile-avatars/me?*',lose);close(d);expect(shown(p,owner_id)).to_have_count(0,timeout=25000)
     q.get_by_role('button',name='People & invitations').tap();expect(shown(q,owner_id)).to_have_count(0,timeout=25000);expect(q.locator('[data-human-avatar="'+owner_id+'"]').first).to_have_text('FO');q.screenshot(path=str(a.out/f'other-device-removed-{w}.png'))
     report('stale remove refused, explicit lost committed remove reconciled GET-only; independent guest returns to initials',width=w)
     # Hold an authentic current photo read in a second browser, remove the
     # subject, and release the old response. The second current directory
     # receipt must reject stale pixels; a fresh caller receives no image.
     revocable=person('Revocable profile');rid=mid(revocable)
     req(revocable,'PATCH','/profile-avatars/me',{'expected_revision':None,'rgb_base64':solid(7,122,233)})
     held=[]
     def hold(route):
      if not held:
       res=route.fetch();assert res.status==200;held.append((route,res))
      else:route.continue_()
     q.route('**/api/v1/profile-avatars/'+rid+'?*',hold)
     back(q);more(q);q.get_by_role('button',name='People & invitations').tap();expect(q.locator('[data-member-id="'+rid+'"]')).to_be_visible(timeout=25000)
     # The normal metadata refresh is bounded to a ten-second cadence.
     # Wait for the actual held authenticated request, not a shorter sleep.
     for _ in range(500):
      if held:break
      q.wait_for_timeout(50)
     assert held and held[0][1].json()['member_id']==rid
     q.evaluate("""id=>{window.photoLeak=0;new MutationObserver(()=>{if(document.querySelector('[data-human-avatar="'+id+'"] .om-profile-avatar-image'))window.photoLeak++}).observe(document.body,{subtree:true,childList:true});}""",rid)
     req(s.owner,'DELETE','/members/'+rid)
     with q.expect_response(lambda r:urlsplit(r.url).path=='/api/v1/profile-avatars' and r.status==200,timeout=25000) as checked:
      try:held[0][0].fulfill(response=held[0][1])
      except Exception as e:assert any(t in str(e).lower() for t in ('canceled','not found','invalid'))
     assert rid not in [x['member_id'] for x in checked.value.json()['photos']]
     expect(shown(q,rid)).to_have_count(0,timeout=25000);assert q.evaluate('window.photoLeak')==0;q.unroute('**/api/v1/profile-avatars/'+rid+'?*',hold)
     req(guest,'GET','/profile-avatars/'+rid,status=404)
     # Hold the old account's own confirmed profile read across disconnect.
     back(q);more(q);held=[];q.route('**/api/v1/profile-avatars/me?*',hold);q.get_by_role('button',name='Profile photo',exact=True).tap();d2=q.get_by_role('dialog',name='Profile photo')
     for _ in range(100):
      if held:break
      q.wait_for_timeout(30)
     assert held and held[0][1].json()['member_id']==gid
     close(d2);back(q);q.get_by_role('button',name='Switch workspace',exact=True).tap();q.get_by_role('button',name='Disconnect this tab').tap();q.get_by_role('button',name='Disconnect',exact=True).tap();expect(q.locator('.om-profile-avatar-image')).to_have_count(0)
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(t in str(e).lower() for t in ('canceled','not found','invalid'))
     q.unroute('**/api/v1/profile-avatars/me?*',hold);assert not q.get_by_role('dialog',name='Profile photo').count()
     login(q,s.owner);more(q);d2=photo(q);expect(d2.locator('#om-photo-current-label')).to_contain_text('initials');close(d2)
     report('held real subject photo response after member revocation stays hidden; old account own read cannot repaint after explicit disconnect/new account',width=w)
     # Exact previous writer removes guest (foreign keys ON), no stale avatar resurrection.
     before=own(guest);assert before['revision']
     if a.previous:
      s.stop();s.binary=str(a.previous.resolve());s.start();req(s.owner,'GET','/profile-avatars',status=404);assert 'profile_avatars_available' not in req(s.owner,'GET','/state',profile_avatars=1)
      old=b.new_page(viewport={'width':w,'height':844},has_touch=True,is_mobile=True,color_scheme=scheme,service_workers='block');old.set_default_timeout(25000);login(old,s.owner);more(old);assert not old.get_by_role('button',name='Profile photo',exact=True).count();old.get_by_role('button',name='People & invitations').tap();expect(old.locator('[data-member-id="'+gid+'"] .om-avatar--person')).to_have_text('GP');old.close();req(s.owner,'DELETE','/members/'+gid)
      s.stop();s.binary=str(a.binary.resolve());s.start()
      req(s.owner,'GET','/profile-avatars/'+gid,status=404)
      with sqlite3.connect(s.data/'openmoot.db') as db:assert db.execute('SELECT count(*) FROM member_avatars WHERE member_id=?',(gid,)).fetchone()==(0,)
      new=person('Guest profile');assert mid(new)!=gid and own(new)['revision'] is None
     report('actual previous same DB writer deletion cascades profile pixels; new identity no inherited photo',width=w)
     assert not errors and not off,(errors,off);p.close();q.close()
    finally:s.stop()
  b.close()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
