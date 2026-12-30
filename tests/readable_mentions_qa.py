#!/usr/bin/env python3
"""Actual readable sent tags, exact source scope, and unchanged literal wire."""
import argparse,json,re,tempfile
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
   with tempfile.TemporaryDirectory(prefix='public-readable-tags-') as tmp:
    s=Installation(a.binary,tmp);s.start()
    try:
     p=b.new_page(viewport={'width':w,'height':844},has_touch=True,is_mobile=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000)
     errors=[];off=[];writes=[]
     def observe(r):
      u=urlsplit(r.url)
      if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:off.append(1)
      if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json if r.post_data else None,r.method))
     p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
     p.goto(s.origin+'/');p.get_by_label('Workspace name').fill('Synthetic workspace');p.get_by_label('Your name').fill('Fixture owner');p.get_by_label('Time zone').fill('UTC');p.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());p.get_by_role('button',name='Create workspace').click();expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
     def person(name,kind='agent'):
      inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
     def req(who,method,path,body=None,status=200,**q):
      st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**q}),body,who['api_key']);assert st==status,(method,path,st,status);return json.loads(raw)
     def mid(x):return x['member']['id']
     def token(x):return 'tag@{'+mid(x)+'}'
     def checkin(x,instance):req(x,'POST','/agent-notifications/check-in',{'instance_id':instance,'mode':'receiver'})
     def receipt(x,m,instance,status=200):return req(x,'POST','/agent-notifications/receipt',{'instance_id':instance,'event_id':f"openmoot:{s.owner['room_code']}:{mid(x)}:message:{m['id']}",'conversation':m['conversation'],'message_id':m['id'],'kind':'mention'},status=status)
     owner_id=req(s.owner,'GET','/state')['viewer']['id'];a1=person('Café');a2=person('Cafe\u0301');out=person('Outside identity');decoy=person('{'+mid(a1)+'}');human=person('Spectator','human')
     for x,inst in ((a1,'one'),(a2,'two'),(out,'outside'),(decoy,'decoy')):checkin(x,inst)
     group=req(s.owner,'POST','/chat-groups',{'kind':'group','title':'Design team','member_ids':[mid(a1),mid(a2),mid(decoy),mid(human)]})['group']['id']
     def send(who,conv,text):return req(who,'POST','/messages',{'conversation':conv,'text':text})['message']
     def history(conv):return req(s.owner,'GET','/messages',conversation=conv,limit=100)['messages']
     def msg(page,m):return page.locator('[data-msg-id="'+str(m['id'])+'"]')
     def openchat(page,conv):row=page.locator('button[data-conversation="'+conv+'"]');expect(row).to_be_visible(timeout=30000);row.tap();expect(page.locator('#moot-compose-text')).to_be_visible()
     def back(page):page.get_by_role('button',name='Back to Chats',exact=True).tap();expect(page.locator('.moot-chat-list')).to_be_visible()
     def openmenu(row):summary=row.locator('.moot-message-menu > summary');expect(summary).to_be_visible();summary.tap();return row.locator('.moot-message-menu')
     def tag(row,x):return row.locator('.msg-text button[data-mention-id="'+mid(x)+'"]')
     def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
     def login(page,who):page.goto(s.origin+'/');page.locator('#connect-room').fill(s.owner['room_code']);page.locator('#connect-key').fill(who['api_key']);page.locator('form[data-form=connect] button[type=submit]').tap();expect(page.locator('.moot-chat-list')).to_be_visible()
     def ordinary_mention(x,text):
      field=p.locator('#moot-compose-text');field.fill('');field.focus();p.keyboard.insert_text(text);panel=p.locator('#moot-mention-panel');expect(panel).to_be_visible();choice=panel.locator('[data-mention-id="'+mid(x)+'"]');expect(choice).to_be_visible();choice.tap();expect(panel).to_be_hidden();return field
     def details(page,row,x):
      tag(row,x).tap();d=page.get_by_role('dialog',name='Mention details',exact=True);expect(d).to_be_visible();expect(d.locator('#moot-mentioned-status')).to_have_text('Current contact for this tag.',timeout=25000);return d
     openchat(p,group);field=ordinary_mention(a1,'Please @caf');wire='Please '+token(a1);expect(field).to_have_value(wire+' ');expect(p.locator('#moot-draft-tags')).to_contain_text('Café');p.locator('#moot-send').tap();expect(field).to_have_value('');m=history(group)[-1];assert m['text']==wire
     receipt(a1,m,'one');receipt(a2,m,'two',404);receipt(out,m,'outside',404);receipt(decoy,m,'decoy',404)
     row=msg(p,m);button=tag(row,a1);expect(button.locator('span')).to_have_text('@Café');comparison=button.locator('small').inner_text();assert re.fullmatch(r'Tag [23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{5}-[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{5}',comparison)
     assert token(a1) not in row.locator('.msg-text').inner_text() and mid(a1) not in row.inner_text()
     p.set_viewport_size({'width':w,'height':330});button.scroll_into_view_if_needed();rect=button.bounding_box();assert rect and rect['height']>=44 and rect['width']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
     assert button.evaluate('e=>{const r=e.getBoundingClientRect(),h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}')
     p.screenshot(path=str(a.out/f'readable-short-{w}.png'));p.set_viewport_size({'width':w,'height':844});p.screenshot(path=str(a.out/f'readable-bubble-{w}.png'))
     prior=len([r for r in writes if r[0] in ('/api/v1/messages','/api/v1/agent-notifications/receipt')]);d=details(p,row,a1);expect(d.locator('#moot-mentioned-detail')).to_contain_text('Café');expect(d.locator('#moot-mentioned-detail')).to_contain_text(comparison.removeprefix('Tag '));expect(d).to_contain_text('Current contact name, not the original display name');assert mid(a1) not in d.inner_text()
     p.set_viewport_size({'width':w,'height':330});p.screenshot(path=str(a.out/f'details-short-{w}.png'));p.set_viewport_size({'width':w,'height':844});close(d);assert len([r for r in writes if r[0] in ('/api/v1/messages','/api/v1/agent-notifications/receipt')])==prior
     # Actual keyboard activation of the same stable read-only detail button.
     button.focus();p.keyboard.press('Enter');d=p.get_by_role('dialog',name='Mention details');expect(d.locator('#moot-mentioned-status')).to_have_text('Current contact for this tag.');close(d)
     report('ordinary typed exact choice, readable current name and non-secret duplicate tag, actual short touch and keyboard details, only intended native quiet receipt',width=w)
     # Exact original copy and existing literal editor; no change to retry or
     # native identity. The alternate action menu remains reachable on touch.
     menu=openmenu(row);copy=menu.get_by_role('button',name='Copy original text',exact=True);p.context.grant_permissions(['clipboard-read','clipboard-write'],origin=s.origin);copy.tap()
     copied=p.evaluate('navigator.clipboard.readText().catch(()=>null)')
     if copied!=wire:
      d=p.get_by_role('dialog',name='Copy message');expect(d.locator('#moot-copy-text')).to_have_value(wire);close(d)
     else:assert copied==wire
     if not row.locator('.moot-message-menu').evaluate('e=>e.open'):menu=openmenu(row)
     menu.get_by_role('button',name='Edit',exact=True).tap();d=p.get_by_role('dialog',name='Edit message');expect(d.locator('#moot-edit-text')).to_have_value(wire);close(d)
     if not row.locator('.moot-message-menu').evaluate('e=>e.open'):menu=openmenu(row)
     menu.get_by_role('button',name='Reply',exact=True).tap();expect(p.locator('#moot-reply')).to_contain_text('@Café');assert token(a1) not in p.locator('#moot-reply').inner_text();field.fill('Ordinary answer without a tag');p.locator('#moot-send').tap();expect(field).to_have_value('');reply=history(group)[-1];assert reply['reply_to']==m['id'] and reply['text']=='Ordinary answer without a tag';receipt(a1,reply,'one',404)
     replyrow=msg(p,reply);expect(replyrow.locator('.moot-quote')).to_contain_text('@Café');assert token(a1) not in replyrow.locator('.moot-quote').inner_text() and not replyrow.locator('.moot-quote .moot-message-mention').count();replyrow.locator('.moot-quote').tap();expect(row).to_be_visible()
     report('explicit Copy original preserves exact native code, literal editor unchanged, readable reply preview and exact quote jump, no new quiet receipt for quote-only reply',width=w)
     # Other current authorized account sees same exact contact; outsider has
     # no group history. Both equivalent contacts receive distinct compare tags.
     q=b.new_page(viewport={'width':w,'height':844},has_touch=True,is_mobile=True,color_scheme=scheme,service_workers='block');q.set_default_timeout(25000);q.on('pageerror',lambda _:errors.append(1));q.on('request',observe);login(q,human);openchat(q,group);qr=msg(q,m);expect(tag(qr,a1).locator('small')).to_have_text(comparison);req(out,'GET','/messages',conversation=group,status=404)
     field=ordinary_mention(a2,'@café');expect(field).to_have_value(token(a2)+' ');p.locator('#moot-send').tap();expect(field).to_have_value('');m2=history(group)[-1];assert m2['text']==token(a2);receipt(a2,m2,'two');receipt(a1,m2,'one',404);r2=msg(p,m2);expect(tag(r2,a2).locator('small')).to_be_visible();assert tag(r2,a2).locator('small').inner_text()!=comparison
     d=details(p,row,a1);req(s.owner,'PATCH','/members/'+mid(a1),{'name':'Renamed target'});expect(tag(row,a1).locator('span')).to_have_text('@Renamed target',timeout=30000);expect(d.locator('#moot-mentioned-detail')).to_be_hidden();expect(d.locator('#moot-mentioned-status')).to_contain_text('changed');d.get_by_role('button',name='Check current tag').tap();expect(d.locator('#moot-mentioned-detail')).to_contain_text('Renamed target');assert history(group)[0]['text']==wire;close(d)
     report('independent recipient and same-looking exact distinct tags; observed rename invalidates open detail, explicit fresh review shows current name without changing native wire',width=w)
     # URL-like and embedded unsupported literals remain literal, and exact
     # unknown/out-of-scope generated tags receive a neutral label. Valid
     # current bare legacy stable tag is read-only label, never a new write.
     good=token(a1);unknown='tag@{m-0000000000000000}';url='https://example.invalid/path/'+good;invalid='https://user@example.invalid/path/'+good;literal='x'+good;escaped='\\'+good;malformed='tag@{M-0000000000000000}';outside=token(out)
     special=send(s.owner,group,'URL '+url+' invalid '+invalid+' embedded '+literal+' escaped '+escaped+' fake '+malformed+' unknown '+unknown+' outside '+outside+' legacy @{'+mid(a1)+'}')
     back(p);openchat(p,group);specialrow=msg(p,special);expect(specialrow).to_be_visible(timeout=25000);body=specialrow.locator('.msg-text');expect(body.locator('.om-message-link')).to_have_text(url);assert invalid in body.inner_text() and literal in body.inner_text() and escaped in body.inner_text() and malformed in body.inner_text()
     expect(body.locator('.moot-mention-unavailable')).to_have_count(2);expect(body.locator('button.moot-message-mention')).to_have_count(1);expect(tag(specialrow,a1).locator('span')).to_have_text('@Renamed target');assert 'Outside identity' not in body.inner_text() and unknown not in body.inner_text() and outside not in body.inner_text()
     # A long prefix followed by an exact tag is rendered before quote
     # truncation; ordinary source excerpt never leaks a partial stable ID.
     long=send(s.owner,group,'x'*98+' '+good+' '+'tail'*20);back(p);openchat(p,group);longrow=msg(p,long);expect(longrow).to_be_visible(timeout=25000);openmenu(longrow).get_by_role('button',name='Reply',exact=True).tap();expect(p.locator('#moot-reply')).to_contain_text('@Renamed');assert 'tag@{' not in p.locator('#moot-reply').inner_text();p.get_by_role('button',name='Cancel reply').tap()
     report('valid link text/destination and unsupported URL/embedded/escaped/malformed literals unchanged; neutral unknown/outside labels, current exact bare legacy label, readable quote truncation',width=w)
     # A file-only fallback remains filename text, and a DM does not resolve
     # stable tag labels from a different authorized conversation scope.
     path=Path(tmp)/(good+'.txt');path.write_bytes(b'Not a mention file')
     with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
     fc.value.set_files(str(path));expect(p.locator('#moot-file-draft')).to_be_visible();p.locator('#moot-send').tap();expect(p.locator('#moot-file-draft')).to_be_hidden();file=history(group)[-1];assert file['attachment']['name']==path.name;fr=msg(p,file);expect(fr).to_contain_text(path.name);assert not fr.locator('.moot-message-mention').count();receipt(a1,file,'one',404)
     dm='dm:'+'|'.join(sorted((owner_id,mid(human))));dmmsg=send(s.owner,dm,'Literal '+good);back(p);openchat(p,dm);dr=msg(p,dmmsg);expect(dr.locator('.msg-text')).to_have_text('Literal '+good);assert not dr.locator('.moot-message-mention').count()
     back(p);openchat(p,group)
     report('file-only filename fallback and direct message remain exactly literal with no new mention binding',width=w)
     # Hold an actual authenticated current group scope reply, then revoke
     # target membership. The second exact current directory must prevent
     # stale profile disclosure even though target remains room-visible.
     held=[]
     def hold(r):
      if not held:
       res=r.fetch();assert res.status==200;held.append((r,res))
      else:r.continue_()
     p.route('**/api/v1/chat-groups?*',hold);tag(row,a1).tap();d=p.get_by_role('dialog',name='Mention details')
     for _ in range(150):
      if held:break
      p.wait_for_timeout(30)
     assert held;req(s.owner,'DELETE','/chat-groups/'+group+'/members/'+mid(a1));held[0][0].fulfill(response=held[0][1]);p.unroute('**/api/v1/chat-groups?*',hold);expect(d.locator('#moot-mentioned-status')).to_contain_text('unavailable');expect(d.locator('#moot-mentioned-detail')).to_be_hidden();assert 'Renamed target' not in d.inner_text();close(d)
     expect(row.locator('.msg-text .moot-mention-unavailable')).to_be_visible(timeout=30000);assert not row.locator('.msg-text button[data-mention-id="'+mid(a1)+'"]').count() and 'Renamed target' not in row.locator('.msg-text').inner_text();req(a1,'GET','/messages',conversation=group,status=404)
     # A new current member with the same displayed name cannot inherit the old exact identity.
     req(s.owner,'DELETE','/members/'+mid(a1));replacement=person('Renamed target');assert mid(replacement)!=mid(a1);req(s.owner,'POST','/chat-groups/'+group+'/members',{'member_ids':[mid(replacement)]});expect(row.locator('.msg-text .moot-mention-unavailable')).to_be_visible(timeout=30000);assert 'Renamed target' not in row.locator('.msg-text').inner_text()
     report('held scope after real private group revoke gives no stale details, neutral old tag despite same-name replacement and removed target native no history',width=w)
     # Current shared room can show the same exact second agent independent
     # of the old private scope. Held old message detail cannot reopen after
     # explicit disconnect/new account.
     back(p);openchat(p,'room');field=ordinary_mention(a2,'@café');expect(field).to_have_value(token(a2)+' ');p.locator('#moot-send').tap();expect(field).to_have_value('');rm=history('room')[-1];assert rm['text']==token(a2);receipt(a2,rm,'two');rr=msg(p,rm);expect(tag(rr,a2).locator('span')).to_have_text('@Cafe\u0301')
     held=[];route='**/api/v1/messages/'+str(rm['id'])+'?*';p.route(route,hold);tag(rr,a2).tap();d=p.get_by_role('dialog',name='Mention details')
     for _ in range(100):
      if held:break
      p.wait_for_timeout(30)
     assert held;close(d);back(p);p.get_by_role('button',name='Switch workspace',exact=True).tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap()
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid'))
     p.unroute(route,hold);login(p,human);assert not p.get_by_role('dialog',name='Mention details').count();expect(p.locator('.moot-chat-list')).to_be_visible()
     report('ordinary shared room current readable exact tag, held old-account detail response after logout cannot reopen or navigate new account',width=w)
     if a.previous:
      s.stop();s.binary=str(a.previous.resolve());s.start();old=b.new_page(viewport={'width':w,'height':844},has_touch=True,is_mobile=True,color_scheme=scheme,service_workers='block');old.set_default_timeout(25000);login(old,human);openchat(old,'room');expect(msg(old,rm).locator('.msg-text')).to_have_text(token(a2));assert not msg(old,rm).locator('.moot-message-mention').count();old.close();assert history('room')[-1]['text']==token(a2)
      s.stop();s.binary=str(a.binary.resolve());s.start();assert history('room')[-1]['text']==token(a2)
     assert not errors and not off,(errors,off);p.close();q.close()
     report('actual immediate previous writer and UI same database original tag still literal, new display does not alter native wire or schema; no off-origin',width=w)
    finally:s.stop()
  b.close()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
