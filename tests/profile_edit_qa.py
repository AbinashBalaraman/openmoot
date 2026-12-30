#!/usr/bin/env python3
"""Real ordinary account profile, sparse native PATCH and contact read recovery."""
import argparse,json,tempfile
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
   with tempfile.TemporaryDirectory(prefix='public-profile-') as tmp:
    s=Installation(a.binary,tmp);s.start()
    try:
     p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];errors=[];external=[]
     def observe(r):
      u=urlsplit(r.url)
      if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:external.append(1)
      if r.method=='PATCH' and u.path.startswith('/api/v1/members/'):writes.append((u.path,r.post_data_json))
     p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/');p.get_by_label('Workspace name').fill('Profile fixture');p.get_by_label('Your name').fill('Fixture Owner');p.get_by_label('Time zone').fill('UTC');p.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());p.get_by_role('button',name='Create workspace').click();expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
     def req(who,method,path,body=None,expected=200):
      st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code']}),body,who['api_key']);assert st==expected,(method,path,st);return json.loads(raw)
     def state(who):return req(who,'GET','/state')['viewer']
     def person(name):
      inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
     def more():
      p.get_by_role('button',name='Settings and account').tap();p.get_by_role('button',name='Profile & appearance').tap();expect(p.locator('.om-identity h1')).to_be_visible()
     def f_open():
      p.get_by_role('button',name='Edit profile',exact=True).tap();f=p.locator('form[data-form=edit-member]');expect(f).to_be_visible();return f
     def save(f):f.get_by_role('button',name='Save profile').tap()
     def back():p.get_by_role('button',name='Back to Chats').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
     def login(who):
      expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
     def switch(who):
      p.get_by_role('button',name='Settings and account').tap();p.get_by_role('dialog',name='Account').get_by_role('button',name='Switch workspace').tap();p.get_by_role('button',name='Disconnect this tab',exact=True).tap();p.get_by_role('button',name='Disconnect',exact=True).tap();login(who)
     owner=s.owner;initial=state(owner);mid=initial['id'];more()
     if a.baseline:
      assert not p.get_by_role('button',name='Edit profile',exact=True).count();p.screenshot(path=str(a.out/f'profile-stock-{w}.png'));p.get_by_role('button',name='People & invitations').tap();p.locator('[data-member-id="'+mid+'"] summary').tap();f=f_open();old=f.locator('[name=app]').input_value();req(owner,'PATCH','/members/me',{'app':'Independent external app'});f.locator('[name=name]').fill('Renamed');save(f);expect(f).to_be_hidden();assert state(owner)['app']==old and state(owner)['name']=='Renamed';report('stock missing direct edit; name-only edit overwrote concurrent app',width=w);continue
     # Direct ordinary entry and first display name field, without requiring technical profile fields.
     p.set_viewport_size({'width':w,'height':330});edit=p.get_by_role('button',name='Edit profile',exact=True);box=edit.bounding_box();assert box and box['height']>=44 and box['y']+box['height']<=330,box;p.screenshot(path=str(a.out/f'profile-short-{w}.png'));f=f_open();expect(f.locator('[name=name]')).to_have_value('Fixture Owner');expect(f.get_by_role('button',name='Save profile')).to_be_disabled();expect(f.locator('#em-check')).to_be_hidden();assert not f.locator('.om-profile-details').evaluate('e=>e.open');f.locator('[name=name]').fill('Owner '+str(w));btn=f.get_by_role('button',name='Save profile');box=btn.bounding_box();p.screenshot(path=str(a.out/f'profile-editor-short-{w}.png'));assert box and box['height']>=44 and box['y']+box['height']<=330,box;assert btn.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}')
     req(owner,'PATCH','/members/me',{'app':'Concurrent app','notebook':'Concurrent notebook','good_at':'Concurrent skill'});save(f);expect(f).to_be_hidden();expect(p.locator('.om-identity h1')).to_have_text('Owner '+str(w));v=state(owner);assert v['id']==mid and v['name']=='Owner '+str(w) and v['app']=='Concurrent app' and v['notes']=='Concurrent notebook' and v['good_at']=='Concurrent skill';assert writes==[('/api/v1/members/me',{'name':'Owner '+str(w)})];report('direct account edit at 330px, actual own exact ID and sparse name-only PATCH preserves independent concurrent fields',width=w)
     p.set_viewport_size({'width':w,'height':820});f=f_open();f.locator('.om-profile-details summary').tap();expect(f.locator('[name=app]')).to_have_value('Concurrent app');expect(f.locator('[name=notebook]')).to_have_value('Concurrent notebook');f.locator('[name=app]').fill('Mine');req(owner,'PATCH','/members/me',{'app':'New elsewhere','vendor':'Independent vendor'});save(f);expect(f.locator('#em-status')).to_contain_text('changed elsewhere');expect(f.locator('#em-current-values')).to_contain_text('New elsewhere');assert len(writes)==1 and state(owner)['app']=='New elsewhere';expect(f.locator('[name=app]')).to_have_value('Mine');expect(f.locator('[name=vendor]')).to_have_value('Independent vendor');save(f);expect(f).to_be_hidden();assert writes[-1][1]=={'app':'Mine'} and state(owner)['vendor']=='Independent vendor';report('same-field fresh conflict preserves draft and shows current value, deliberate second save only changed app',width=w)
     # Native Unicode-scalar trim parity, no silent maxlength truncation.
     f=f_open();f.locator('[name=name]').fill('🟢'*41);expect(f.get_by_role('button',name='Save profile')).to_be_disabled();assert len(f.locator('[name=name]').input_value())==41;f.locator('[name=name]').fill('🟢'*40+'\u0085\u00a0');expect(f.get_by_role('button',name='Save profile')).to_be_enabled();save(f);expect(f).to_be_hidden();assert state(owner)['name']=='🟢'*40 and writes[-1][1]=={'name':'🟢'*40};report('native trimmed Unicode scalar length exact, over-limit value retained and blocked',width=w)
     # Actual lost successful write response, no replay; read confirms values.
     f=f_open();f.locator('[name=name]').fill('Recovered '+str(w));prior=len(writes);lost=[]
     def lose(route):
      if route.request.method=='PATCH' and not lost:
       response=route.fetch();assert response.status==200;lost.append(1);route.abort('failed')
      else:route.continue_()
     p.route('**/api/v1/members/me?*',lose);save(f);expect(f.locator('#em-status')).to_contain_text('not confirmed');assert len(writes)==prior+1;expect(f.get_by_role('button',name='Save profile')).to_be_disabled();assert state(owner)['name']=='Recovered '+str(w);f.get_by_role('button',name='Check current profile').tap();expect(f).to_be_hidden();assert len(writes)==prior+1;expect(p.locator('.om-identity h1')).to_have_text('Recovered '+str(w));p.unroute('**/api/v1/members/me?*',lose);report('real committed response lost, deliberate readback confirms current matching name without replay',width=w)
     # Native duplicate rejection preserves draft and existing identity.
     other=person('Other contact');f=f_open();f.locator('[name=name]').fill('Other contact');save(f);expect(f.locator('#em-status')).to_contain_text('already someone named');expect(f.locator('[name=name]')).to_have_value('Other contact');assert state(owner)['id']==mid and state(owner)['name']=='Recovered '+str(w);f.get_by_role('button',name='Cancel').tap();report('native duplicate name rejection retains draft; identity and permissions unchanged',width=w)
     # People surface distinguishes stale cache from healthy empty result.
     req(owner,'DELETE','/members/'+other['member']['id']);p.route('**/api/v1/state?*',lambda route:route.abort('failed'));p.get_by_role('button',name='People & invitations').tap();expect(p.locator('#om-contacts-status')).to_contain_text('Could not refresh contacts');assert 'No other contacts yet' not in p.locator('#om-contacts-status').inner_text();p.unroute('**/api/v1/state?*');p.get_by_role('button',name='Refresh contacts').tap();expect(p.locator('#om-contacts-status')).to_have_text('No other contacts yet.');assert p.locator('.om-person').count()==1;report('failed fresh current contacts read shows cached warning and retry; healthy owner-only directory shows empty contacts',width=w)
     # A delayed earlier People response must not restore stale profile data.
     back();more();old_people=[]
     def hold_people(route):
      if not old_people:old_people.append((route,route.fetch()))
      else:route.continue_()
     p.route('**/api/v1/state?*',hold_people);p.get_by_role('button',name='People & invitations').tap()
     for _ in range(100):
      if old_people:break
      p.wait_for_timeout(20)
     assert old_people and old_people[0][1].status==200;row=p.locator('[data-member-id="'+mid+'"]');row.locator('summary').tap();row.get_by_role('button',name='Edit profile').tap();f=p.locator('form[data-form=edit-member]');expect(f).to_be_visible();f.locator('[name=name]').fill('Fresh '+str(w));save(f);expect(f).to_be_hidden();expect(p.locator('[data-member-id="'+mid+'"] h3')).to_have_text('Fresh '+str(w));old_people[0][0].fulfill(response=old_people[0][1]);p.unroute('**/api/v1/state?*',hold_people);back();more();expect(p.locator('.om-identity h1')).to_have_text('Fresh '+str(w));assert state(owner)['name']=='Fresh '+str(w);p.get_by_role('button',name='People & invitations').tap();report('older held People read cannot replace profile after explicit fresh edit',width=w)
     # A delayed authorized old-profile read cannot open in a new account.
     guest=person('Guest profile')
     # Use the ordinary owner directory again, then refresh while entering it.
     back();more();p.get_by_role('button',name='People & invitations').tap();expect(p.locator('[data-member-id="'+guest['member']['id']+'"]')).to_be_visible();row=p.locator('[data-member-id="'+guest['member']['id']+'"]');row.locator('summary').tap();row.get_by_role('button',name='Edit profile').tap();f=p.locator('form[data-form=edit-member]');expect(f).to_be_visible();f.locator('.om-profile-details summary').tap();f.locator('[name=good_at]').fill('Owner edit independent skill');req(guest,'PATCH','/members/me',{'app':'Guest concurrent app'});save(f);expect(f).to_be_hidden();assert state(guest)['app']=='Guest concurrent app' and state(guest)['good_at']=='Owner edit independent skill';assert writes[-1]==('/api/v1/members/'+guest['member']['id'],{'good_at':'Owner edit independent skill'});report('existing owner edit of another member still exact and sparse, preserves guest concurrent app',width=w)
     back();more();held=[]
     def hold(route):
      if not held:held.append((route,route.fetch()))
      else:route.continue_()
     p.route('**/api/v1/state?*',hold);p.get_by_role('button',name='Edit profile',exact=True).tap();expect(p.get_by_role('dialog',name='Edit your profile')).to_contain_text('Checking current profile');
     for _ in range(100):
      if held:break
      p.wait_for_timeout(20)
     assert held and held[0][1].status==200
     p.get_by_role('button',name='Close',exact=True).tap();back();switch(guest)
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid'))
     p.unroute('**/api/v1/state?*',hold);expect(p.get_by_role('dialog',name='Edit your profile')).to_have_count(0);more();expect(p.locator('.om-identity h1')).to_have_text('Guest profile');f=f_open();f.locator('[name=name]').fill('Guest renamed');save(f);expect(f).to_be_hidden();expect(p.locator('.om-identity h1')).to_have_text('Guest renamed');assert state(guest)['id']==guest['member']['id'] and state(owner)['name']=='Fresh '+str(w);req(guest,'PATCH','/members/'+mid,{'name':'Forbidden'},expected=403);report('held old-account profile cannot reopen after disconnect; guest direct edit exact own member, cannot edit owner',width=w)
     # Prior native writer and new browser still canonical; no schema change.
     if a.previous:
      s.stop();s.binary=str(a.previous.resolve());s.start();old=state(owner);assert old['id']==mid and old['name']=='Fresh '+str(w);req(owner,'PATCH','/members/me',{'vendor':'Previous writer'});s.stop();s.binary=str(a.binary.resolve());s.start();assert state(owner)['vendor']=='Previous writer' and state(owner)['id']==mid
     assert not errors and not external,(errors,external);p.close();report('same canonical native member survives previous writer restart and old field patch, no off-origin traffic',width=w)
    finally:s.stop()
  b.close()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);p.add_argument('--baseline',action='store_true');main(p.parse_args())
