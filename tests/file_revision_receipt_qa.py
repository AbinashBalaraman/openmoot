#!/usr/bin/env python3
"""Real public workspace Files revision receipt and newer-draft recovery."""
import argparse,json,tempfile
from pathlib import Path
from urllib.parse import urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(name,**kw):print(json.dumps(dict(check=name,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-file-receipt-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server'])
   own=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);own.goto(s.origin+'/');own.get_by_label('Workspace name').fill('Fixture file workspace');own.get_by_label('Your name').fill('Fixture owner');own.get_by_label('Time zone').fill('UTC');own.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());own.get_by_role('button',name='Create workspace').click();expect(own.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def file(who,id,rev=None):
    st,r=req(who,'GET','/files/'+str(id),**({'revision':rev} if rev else {}));assert st==200;return r['file']
   def create(who,name,text):
    st,r=req(who,'POST','/files',{'name':name,'mime':'text/markdown','text':text});assert st==200;return r['file']['id']
   def page(who,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();p.locator('button[data-conversation="room"]').click();p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('dialog',name='Room information').get_by_role('button',name='Files',exact=True).tap();expect(p.locator('#app')).to_have_attribute('data-tab','files');return p
   def edit(p,id):
    p.locator('#om-file-text-'+str(id)).tap();p.get_by_role('button',name='Edit latest').tap();expect(p.locator('#edit-file-body')).to_be_visible()
    return p.locator('#edit-file-body'),p.locator('#edit-file-note'),p.get_by_role('button',name='Save new revision')
   prior=[]
   for w,scheme in ((320,'dark'),(390,'light')):
    author=person('File author '+str(w));other=person('Other reader '+str(w))
    ids=[create(author,tag+' '+str(w)+'.md','Original exact '+tag+'\n  ') for tag in ('Lost match','Concurrent','Newer draft','Precommit','Definite conflict','Stale check','Account switch','Revoke')]
    lost_id,concurrent,newer,precommit,definite,stalecheck,switchfile,revoke=ids
    p=page(author,w,scheme);writes=[];reads=[]
    def observe(r):
     if r.method=='PATCH' and '/api/v1/files/' in r.url:writes.append((r.url,r.post_data_json))
     elif r.method=='GET' and '/api/v1/files/' in r.url:reads.append(r.url)
    p.on('request',observe)
    body='Submitted exact தமிழ் 🌿\n  ';note='Change note'
    def lost_patch(id,commit=True):
     got=[]
     def intercept(r):
      if r.request.method=='PATCH' and not got:
       if commit:
        real=r.fetch();assert real.status==200;got.append(real.json()['file']['revision'])
       else:got.append('before')
       r.abort('failed')
      else:r.continue_()
     p.route('**/api/v1/files/'+str(id)+'?*',intercept);return got,intercept
    def check_panel():return p.locator('.om-file-conflict')
    def review():
     panel=check_panel();check=panel.get_by_role('button',name='Check saved revisions');expect(check).to_be_enabled();before=len(writes);n=len(reads);check.tap();expect(panel.get_by_role('button',name='Compare revisions')).to_be_visible();assert len(writes)==before and len(reads)>n;return panel
    f,n,save=edit(p,lost_id);f.fill(body);n.fill(note);got,intercept=lost_patch(lost_id,w==320)
    save.tap();panel=check_panel();expect(panel).to_contain_text('Save not confirmed');expect(save).to_be_disabled()
    # On 390 another authorized editor creates the same contents after a
    # precommit abort, disproving any matching-text request-identity claim.
    if w==390:
     assert got==['before'];assert req(s.owner,'PATCH','/files/'+str(lost_id),{'expected_revision':1,'text':body,'note':note})[0]==200
    else:assert got==[2]
    p.unroute('**/api/v1/files/'+str(lost_id)+'?*',intercept)
    before=len(writes);panel=review();expect(panel).to_contain_text('not which request created them');expect(panel).to_contain_text('No new save is needed');expect(save).to_be_disabled();expect(f).to_have_value(body);expect(n).to_have_value(note)
    panel.get_by_role('button',name='Compare revisions').tap();expect(panel.get_by_role('button',name='Use revision 2 as editing base (keep my draft)')).to_be_disabled();expect(panel.get_by_label('Latest observed revision 2 contents')).to_have_text(body)
    p.screenshot(path=str(a.out/f'matching-{w}.png'));panel.get_by_role('button',name='View matching saved revision 2').tap();expect(p.locator('#file-content')).to_have_text(body);assert len(writes)==before and file(author,lost_id)['revision']==2
    p.keyboard.press('Escape');report('lost or precommit response with existing matching revision; GET-only immutable/current review, no duplicate or identity claim',width=w)
    # Native commit r2 is followed by another writer r3; preserve new draft
    # text and note while reading both immutable expected-next and latest.
    f,n,save=edit(p,concurrent);f.fill(body);n.fill(note);got,intercept=lost_patch(concurrent);save.tap();expect(check_panel()).to_contain_text('Save not confirmed');assert got==[2]
    assert req(s.owner,'PATCH','/files/'+str(concurrent),{'expected_revision':2,'text':'Concurrent latest content','note':'Concurrent note'})[0]==200
    f.fill('Newer unsaved body தமிழ்\n  ');n.fill('Newer unsaved note');p.unroute('**/api/v1/files/'+str(concurrent)+'?*',intercept)
    panel=review();expect(panel).to_contain_text('Revision 2 contains the submitted text and note');expect(panel).to_contain_text('latest observed revision is 3');panel.get_by_role('button',name='Compare revisions').tap()
    expect(panel.get_by_label('Matching submitted contents in revision 2 contents')).to_have_text(body);expect(panel.get_by_label('Latest observed revision 3 contents')).to_have_text('Concurrent latest content');expect(f).to_have_value('Newer unsaved body தமிழ்\n  ');expect(n).to_have_value('Newer unsaved note');assert not panel.get_by_role('button',name='View matching saved revision 2').is_visible()
    before=len(writes);panel.get_by_role('button',name='Use revision 3 as editing base (keep my draft)').tap();expect(save).to_be_enabled();assert len(writes)==before
    save.tap();expect(p.locator('#file-content')).to_have_text('Newer unsaved body தமிழ்');assert file(author,concurrent)['revision']==4 and file(author,concurrent)['text']=='Newer unsaved body தமிழ்\n  ' and file(author,concurrent)['note']=='Newer unsaved note'
    p.keyboard.press('Escape');report('concurrent newer revision does not replace current draft, compare original/expected-next/latest, explicit rebase and exact new revision',width=w)
    # Genuine delayed successful acknowledgement while user keeps typing.
    f,n,save=edit(p,newer);f.fill('First sent body');n.fill('First note');held=[]
    def hold(r):
     if r.request.method=='PATCH' and not held:
      true=r.fetch();assert true.status==200;held.append((r,true))
     else:r.continue_()
    p.route('**/api/v1/files/'+str(newer)+'?*',hold);save.tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1 and file(author,newer)['revision']==2
    f.fill('Newer body after save 🌿');n.fill('Newer note after save');f.focus();f.evaluate('e=>e.setSelectionRange(2,7)');rr,rs=held[0];rr.fulfill(response=rs);p.unroute('**/api/v1/files/'+str(newer)+'?*',hold)
    panel=check_panel();expect(panel).to_contain_text('Saved revision acknowledged');expect(f).to_have_value('Newer body after save 🌿');expect(n).to_have_value('Newer note after save');assert f.evaluate('e=>[e.selectionStart,e.selectionEnd]')==[2,7];expect(save).to_be_disabled()
    panel=review();expect(panel).to_contain_text('The original save was acknowledged');panel.get_by_role('button',name='Compare revisions').tap();panel.get_by_role('button',name='Use revision 2 as editing base (keep my draft)').tap();expect(save).to_be_enabled();save.tap();expect(p.locator('#file-content')).to_have_text('Newer body after save 🌿');assert file(author,newer)['revision']==3 and file(author,newer)['note']=='Newer note after save'
    p.keyboard.press('Escape');report('genuine delayed successful acknowledgement preserves newer body and note, explicit review/rebase and ordinary exact save',width=w)
    # A failed-before-commit cannot be claimed unsaved until current GET;
    # user sees same base and consciously retries, one new revision.
    f,n,save=edit(p,precommit);f.fill('New text after failure');n.fill('New note');got,intercept=lost_patch(precommit,False);save.tap();expect(check_panel()).to_contain_text('Save not confirmed');assert got==['before'] and file(author,precommit)['revision']==1
    p.unroute('**/api/v1/files/'+str(precommit)+'?*',intercept)
    p.set_viewport_size({'width':w,'height':330});check=check_panel().get_by_role('button',name='Check saved revisions');check.focus();p.keyboard.press('Tab');p.keyboard.press('Shift+Tab');p.wait_for_timeout(100)
    rect=check.bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
    assert check.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}")
    p.screenshot(path=str(a.out/f'short-check-{w}.png'));panel=review();expect(panel).to_contain_text('A delayed save may still arrive');panel.get_by_role('button',name='Compare revisions').tap();panel.get_by_role('button',name='Use revision 1 as editing base (keep my draft)').tap();expect(save).to_be_enabled();assert not check.is_visible();p.set_viewport_size({'width':w,'height':820});save.tap();expect(p.locator('#file-content')).to_have_text('New text after failure');assert file(author,precommit)['revision']==2
    p.keyboard.press('Escape');report('precommit lost response checks same current revision and deliberate retry only; no definite unsaved claim',width=w)
    f,n,save=edit(p,definite);f.fill('Definite conflict draft');n.fill('Note')
    assert req(s.owner,'PATCH','/files/'+str(definite),{'expected_revision':1,'text':'Concurrent definitive','note':'Other'})[0]==200
    save.tap();compare=p.get_by_role('button',name='Compare original and latest');expect(compare).to_be_enabled();expect(f).to_have_value('Definite conflict draft');compare.tap();p.get_by_role('button',name='Use revision 2 as editing base (keep my draft)').tap();save.tap();expect(p.locator('#file-content')).to_have_text('Definite conflict draft');assert file(author,definite)['revision']==3
    p.keyboard.press('Escape');report('existing ordinary definite conflict comparison and explicit rebase remain functional',width=w)
    # A current GET returns an authoritative older snapshot; another writer
    # commits before its response reaches the browser. Immutable original
    # reveals a newer current number; no stale editing base is offered.
    f,n,save=edit(p,stalecheck);f.fill('My unsaved stale review');got,intercept=lost_patch(stalecheck,False);save.tap();expect(check_panel()).to_contain_text('Save not confirmed');p.unroute('**/api/v1/files/'+str(stalecheck)+'?*',intercept)
    held=[]
    def hold_latest(r):
     if r.request.method=='GET' and 'revision=' not in r.request.url and not held:
      real=r.fetch();assert real.status==200;held.append((r,real))
     else:r.continue_()
    p.route('**/api/v1/files/'+str(stalecheck)+'?*',hold_latest);check_panel().get_by_role('button',name='Check saved revisions').tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1 and req(s.owner,'PATCH','/files/'+str(stalecheck),{'expected_revision':1,'text':'New current revision','note':'Other writer'})[0]==200
    rr,rs=held[0];rr.fulfill(response=rs);expect(check_panel()).to_contain_text('Could not verify the current and immutable revisions');expect(save).to_be_disabled();assert not check_panel().get_by_role('button',name='Use latest revision as editing base (keep my draft)').is_visible()
    p.unroute('**/api/v1/files/'+str(stalecheck)+'?*',hold_latest);panel=review();expect(panel).to_contain_text('Latest observed revision is 2');expect(f).to_have_value('My unsaved stale review')
    p.keyboard.press('Escape');report('actual delayed current read superseded by native newer writer cannot present stale base; fresh check required',width=w)
    # Delayed authorized response from old account followed by ordinary
    # disconnect and new login cannot repopulate old editor or expose draft.
    f,n,save=edit(p,switchfile);f.fill('Old account unsaved draft');got,intercept=lost_patch(switchfile,False);save.tap();expect(check_panel()).to_contain_text('Save not confirmed');p.unroute('**/api/v1/files/'+str(switchfile)+'?*',intercept)
    held=[];p.route('**/api/v1/files/'+str(switchfile)+'?*',hold_latest);check_panel().get_by_role('button',name='Check saved revisions').tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1
    p.keyboard.press('Escape');p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap()
    expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(other['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
    rr,rs=held[0]
    try:rr.fulfill(response=rs)
    except Exception as e:
     # The old identity session may have canceled its own HTTP request.
     assert 'canceled' in str(e).lower() or 'not found' in str(e).lower() or 'invalid' in str(e).lower(),str(e)
    p.wait_for_timeout(200);assert not p.locator('#edit-file-body').count() and not p.locator('.om-file-conflict').count()
    p.unroute('**/api/v1/files/'+str(switchfile)+'?*',hold_latest)
    assert file(other,switchfile)['text']=='Original exact Account switch\n  ' and file(other,switchfile)['can_edit'] is False
    p.close();p=page(author,w,scheme);p.on('request',observe)
    report('account disconnect/new login while native old read held cannot restore old draft or editor; current other account read-only',width=w)
    # Current author revoke during a delayed actual GET; result must not
    # expose file content on an unrelated account or keep the editor active.
    f,n,save=edit(p,revoke);f.fill('Unknown edit');got,intercept=lost_patch(revoke,False);save.tap();expect(check_panel()).to_contain_text('Save not confirmed');p.unroute('**/api/v1/files/'+str(revoke)+'?*',intercept)
    held=[]
    def hold_get(r):
     if r.request.method=='GET' and not held:
      real=r.fetch();assert real.status==200;held.append((r,real))
     else:r.continue_()
    p.route('**/api/v1/files/'+str(revoke)+'?*',hold_get);check_panel().get_by_role('button',name='Check saved revisions').tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1
    s.owner_api('DELETE','/members/'+author['member']['id']);rr,rs=held[0];rr.fulfill(response=rs)
    expect(p.locator('#edit-file-body')).not_to_be_visible(timeout=30000);assert req(author,'GET','/files/'+str(revoke))[0]==401;assert file(s.owner,revoke)['revision']==1
    assert req(other,'PATCH','/files/'+str(revoke),{'expected_revision':1,'text':'Not mine'})[0]==403
    report('revoked author during genuine delayed read cannot re-enable editor; current native ACL unchanged',width=w)
    prior.append(precommit);p.close()
   if a.previous:
    s.stop();s.binary=a.previous;s.start();assert file(s.owner,prior[-1])['revision']==2
    assert req(s.owner,'PATCH','/files/'+str(prior[-1]),{'expected_revision':2,'text':'Previous exact writer','note':'Old writer note'})[0]==200
    s.stop();s.binary=a.binary;s.start();assert file(s.owner,prior[-1])['text']=='Previous exact writer' and file(s.owner,prior[-1],1)['text']=='Original exact Precommit\n  '
    report('actual previous exact native writer reads and appends same file revisions, final writer preserves immutable original')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
