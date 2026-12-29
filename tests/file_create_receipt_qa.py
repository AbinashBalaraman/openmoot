#!/usr/bin/env python3
"""Actual public new workspace file generated-ID receipt review."""
import argparse,json,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(name,**kw):print(json.dumps(dict(check=name,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-file-create-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server'])
   owner=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Fixture file workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def file(who,id,rev=None):
    st,r=req(who,'GET','/files/'+str(id),**({'revision':rev} if rev else {}));assert st==200;return r['file']
   def files(who,name):
    st,r=req(who,'GET','/files');assert st==200;return [x for x in r['files'] if x['name']==name]
   def create(who,name,text,mime='text/markdown'):
    st,r=req(who,'POST','/files',{'name':name,'mime':mime,'text':text});assert st==200;return r['file']['id']
   def page(who,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();p.locator('button[data-conversation="room"]').click();p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('dialog',name='Room information').get_by_role('button',name='Files',exact=True).tap();expect(p.locator('#app')).to_have_attribute('data-tab','files');return p
   def draft(p,name,text,mime='text/markdown'):
    p.get_by_role('button',name='Add file',exact=True).tap();p.get_by_role('dialog',name='Add file').get_by_role('button',name='New text file',exact=False).tap();p.locator('#file-name').fill(name);p.locator('#file-mime').select_option(mime);p.locator('#file-text').fill(text)
   def fields(p,name,mime,text):
    expect(p.locator('#file-name')).to_have_value(name);expect(p.locator('#file-mime')).to_have_value(mime);expect(p.locator('#file-text')).to_have_value(text)
   def check(p,w):
    button=p.get_by_role('button',name='Check saved files');expect(button).to_be_visible();button.tap();separate=p.get_by_role('button',name='Start a separate file (keep draft)');expect(separate).to_be_visible(timeout=30000);return separate
   prior=[]
   for w,scheme in ((320,'dark'),(390,'light')):
    author=person('File author '+str(w));other=person('Other reader '+str(w));name='Same name '+str(w)+'.md';body='Original Tamil தமிழ் 🌿\n  '
    decoy=create(s.owner,name,'Different same name')
    p=page(author,w,scheme);writes=[];reads=[]
    def observe(r):
     path=urlsplit(r.url).path
     if r.method=='POST' and path=='/api/v1/files':writes.append(r.post_data_json)
     if r.method=='GET' and path.startswith('/api/v1/files'):reads.append(r.url)
    p.on('request',observe)
    draft(p,name,body);held=[]
    def hold_lost(r):
     if r.request.method=='POST' and not held:
      if w==320:
       res=r.fetch();assert res.status==200;held.append((r,res.json()['file']['id']))
      else:held.append((r,None))
     else:r.continue_()
    p.route('**/api/v1/files?*',hold_lost);p.get_by_role('button',name='Save file',exact=True).tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1;rr,mid=held[0]
    if w==320:
     assert mid and file(author,mid,1)['text']==body
     assert req(s.owner,'PATCH','/files/'+str(mid),{'expected_revision':1,'text':'Later content with different byte size','note':'Later revision'})[0]==200
     # User continues editing during the real lost acknowledgement.
     newer_name='Newer draft '+str(w)+'.json';newer_mime='application/json';newer_body='{"new":"தமிழ்"}'
     p.locator('#file-name').fill(newer_name);p.locator('#file-mime').select_option(newer_mime);p.locator('#file-text').fill(newer_body);p.locator('#file-text').focus();p.locator('#file-text').evaluate('e=>e.setSelectionRange(2,7)')
    else:
     # Failed-before-commit request. Other authorized author saves the exact
     # content; matching original must not imply that our request committed.
     mid=create(s.owner,name,body);newer_name=name;newer_mime='text/markdown';newer_body=body
    rr.abort('failed');p.unroute('**/api/v1/files?*',hold_lost)
    expect(p.locator('.om-file-create-status')).to_contain_text('Save not confirmed');expect(p.get_by_role('button',name='Save file',exact=True)).not_to_be_visible();fields(p,newer_name,newer_mime,newer_body)
    if w==320:assert p.locator('#file-text').evaluate('e=>[e.selectionStart,e.selectionEnd]')==[2,7]
    # Short actual Check touch target remains accessible, keyboard focus
    # scrolls without discarding the form.
    p.set_viewport_size({'width':w,'height':330});cb=p.get_by_role('button',name='Check saved files');cb.focus();p.keyboard.press('Tab');p.keyboard.press('Shift+Tab');p.wait_for_timeout(100)
    rect=cb.bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
    assert cb.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}")
    p.screenshot(path=str(a.out/f'check-short-{w}.png'));p.set_viewport_size({'width':w,'height':820})
    n=len(reads);before=len(writes);separate=check(p,w)
    expect(p.locator('.om-file-create-status')).to_contain_text('not which request created them');expect(p.locator('.om-file-create-review')).to_contain_text('Original text matches · file #'+str(mid));expect(p.locator('.om-file-create-review')).to_contain_text('Original text differs · file #'+str(decoy))
    assert len(reads)>n and len(writes)==before and len(files(author,name))==2;fields(p,newer_name,newer_mime,newer_body)
    if w==320:expect(p.locator('.om-file-create-review')).to_contain_text('Current revision 2')
    p.screenshot(path=str(a.out/f'matching-{w}.png'));p.get_by_role('button',name='View original revision 1 of file #'+str(mid)).tap();expect(p.locator('#file-content')).to_have_text(body);p.keyboard.press('Escape');fields(p,newer_name,newer_mime,newer_body)
    # This is an explicit separate-file choice; cancellation doesn't unlock
    # Save and confirmation still causes no POST.
    separate.tap();d=p.get_by_role('dialog',name='Start a separate file?');expect(d).to_contain_text('not a retry');expect(d).to_contain_text('even if its name and contents match');d.get_by_role('button',name='Cancel').tap();expect(p.get_by_role('button',name='Save file',exact=True)).not_to_be_visible()
    separate.tap();d=p.get_by_role('dialog',name='Start a separate file?');expect(d).to_contain_text(newer_name);p.set_viewport_size({'width':w,'height':330});p.wait_for_timeout(100);confirm=d.get_by_role('button',name='Use separate draft');confirm_rect=confirm.bounding_box();assert confirm_rect and confirm_rect['height']>=44 and confirm_rect['y']>=0 and confirm_rect['y']+confirm_rect['height']<=330,confirm_rect
    assert confirm.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}")
    p.screenshot(path=str(a.out/f'separate-confirm-{w}.png'));confirm.tap();p.set_viewport_size({'width':w,'height':820});expect(p.get_by_role('button',name='Save file',exact=True)).to_be_enabled();assert len(writes)==before;fields(p,newer_name,newer_mime,newer_body)
    with p.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/files') as receipt:p.get_by_role('button',name='Save file',exact=True).tap()
    result=receipt.value.json()['file'];assert receipt.value.status==200 and result['id']!=mid and file(author,result['id'],1)['text']==newer_body and len(writes)==before+1
    expect(p.locator('#om-text-file-editor')).not_to_be_visible();prior.append(result['id']);report('lost commit or different-author identical original, exact check only, newer fields intact, deliberate separate file confirmation',width=w,geometry=rect)
    # Real successful response delayed while all 3 fields and selection change.
    draft(p,'Sent original '+str(w)+'.md','Sent first text');held=[]
    def hold_success(r):
     if r.request.method=='POST' and not held:
      res=r.fetch();assert res.status==200;held.append((r,res))
     else:r.continue_()
    p.route('**/api/v1/files?*',hold_success);p.get_by_role('button',name='Save file',exact=True).tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1
    p.locator('#file-name').fill('Changed name '+str(w)+'.json');p.locator('#file-mime').select_option('application/json');p.locator('#file-text').fill('{"new":"Tamil"}');p.locator('#file-text').focus();p.locator('#file-text').evaluate('e=>e.setSelectionRange(2,5)');rr,rs=held[0];sent=rs.json()['file']['id'];rr.fulfill(response=rs);p.unroute('**/api/v1/files?*',hold_success)
    expect(p.locator('.om-file-create-status')).to_contain_text('File creation acknowledged');fields(p,'Changed name '+str(w)+'.json','application/json','{"new":"Tamil"}');assert p.locator('#file-text').evaluate('e=>[e.selectionStart,e.selectionEnd]')==[2,5]
    before=len(writes);separate=check(p,w);expect(p.locator('.om-file-create-status')).to_contain_text('File #'+str(sent)+' was acknowledged');assert len(writes)==before
    separate.tap();p.get_by_role('dialog',name='Start a separate file?').get_by_role('button',name='Use separate draft').tap();fields(p,'Changed name '+str(w)+'.json','application/json','{"new":"Tamil"}')
    with p.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/files') as receipt:p.get_by_role('button',name='Save file',exact=True).tap()
    assert receipt.value.status==200 and file(author,receipt.value.json()['file']['id'])['text']=='{"new":"Tamil"}';expect(p.locator('#om-text-file-editor')).not_to_be_visible();report('delayed acknowledged creation preserves newer name/type/text and selection, explicit separate save',width=w)
    # Precommit failure and genuine absence still never authorize blind replay.
    draft(p,'No match '+str(w)+'.md','Unsaved intended body');route=[]
    def abort_before(r):
     if r.request.method=='POST' and not route:route.append(1);r.abort('failed')
     else:r.continue_()
    p.route('**/api/v1/files?*',abort_before);p.get_by_role('button',name='Save file',exact=True).tap();expect(p.locator('.om-file-create-status')).to_contain_text('Save not confirmed');p.unroute('**/api/v1/files?*',abort_before)
    if w==390:
     for i in range(13):create(s.owner,'No match '+str(w)+'.md','Different original '+str(i))
    before=len(writes);old_reads=len(reads);separate=check(p,w);expect(p.locator('.om-file-create-status')).to_contain_text('No matching original');expect(p.locator('.om-file-create-status')).to_contain_text('does not prove none was created');assert len(writes)==before and len(files(author,'No match '+str(w)+'.md'))==(13 if w==390 else 0)
    if w==390:
     expect(p.locator('.om-file-create-status')).to_contain_text('Checked 12 of 13 files');expect(p.locator('.om-file-create-status')).to_contain_text('older originals were not checked')
     assert sum('revision=1' in u for u in reads[old_reads:])==12
    p.get_by_role('button',name='Close editor').tap();p.get_by_role('button',name='Discard draft').tap()
    report('precommit absence check makes no certainty claim and does not repeat POST',width=w)
    # Same-name catalogue changes after real original response snapshot.
    race_name='Catalogue changed '+str(w)+'.md';race_id=create(s.owner,race_name,'Original decoy');draft(p,race_name,'Intended current body');route.clear();p.route('**/api/v1/files?*',abort_before);p.get_by_role('button',name='Save file',exact=True).tap();expect(p.locator('.om-file-create-status')).to_contain_text('Save not confirmed');p.unroute('**/api/v1/files?*',abort_before)
    held=[]
    def hold_original(r):
     if r.request.method=='GET' and not held:
      res=r.fetch();assert res.status==200;held.append((r,res))
     else:r.continue_()
    p.route('**/api/v1/files/'+str(race_id)+'?*',hold_original);p.get_by_role('button',name='Check saved files').tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1;new_id=create(s.owner,race_name,'Intended current body');rr,rs=held[0];rr.fulfill(response=rs);expect(p.locator('.om-file-create-status')).to_contain_text('Files changed while checking');assert not p.get_by_role('button',name='Start a separate file (keep draft)').is_visible()
    p.unroute('**/api/v1/files/'+str(race_id)+'?*',hold_original);separate=check(p,w);expect(p.locator('.om-file-create-review')).to_contain_text('Original text matches · file #'+str(new_id))
    p.get_by_role('button',name='Close editor').tap();p.get_by_role('button',name='Discard draft').tap();report('real concurrent catalogue addition during original read requires fresh check before separate choice',width=w)
    # Actual old-account native response held through ordinary disconnect.
    switch_name='Account switch '+str(w)+'.md';sid=create(s.owner,switch_name,'Shared original');draft(p,switch_name,'Old account unsaved file');route.clear();p.route('**/api/v1/files?*',abort_before);p.get_by_role('button',name='Save file',exact=True).tap();expect(p.locator('.om-file-create-status')).to_contain_text('Save not confirmed');p.unroute('**/api/v1/files?*',abort_before)
    held=[];p.route('**/api/v1/files/'+str(sid)+'?*',hold_original);p.get_by_role('button',name='Check saved files').tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1
    p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible()
    p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(other['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
    rr,rs=held[0]
    try:rr.fulfill(response=rs)
    except Exception as e:assert 'canceled' in str(e).lower() or 'not found' in str(e).lower() or 'invalid' in str(e).lower(),str(e)
    p.wait_for_timeout(150);assert not p.locator('.om-file-create-review').count();assert file(other,sid,1)['text']=='Shared original';p.close();p=page(author,w,scheme);p.on('request',observe)
    report('ordinary disconnect and new identity while exact old original held cannot restore previous unsaved draft/review',width=w)
    # Revocation while the last genuine original response is delayed. Final
    # current catalogue recheck must deny the old account, not enable Save.
    revoke_name='Revoked '+str(w)+'.md';rid=create(s.owner,revoke_name,'Original for revoked');draft(p,revoke_name,'Unsaved revoked text');route.clear();p.route('**/api/v1/files?*',abort_before);p.get_by_role('button',name='Save file',exact=True).tap();expect(p.locator('.om-file-create-status')).to_contain_text('Save not confirmed');p.unroute('**/api/v1/files?*',abort_before)
    held=[];p.route('**/api/v1/files/'+str(rid)+'?*',hold_original);p.get_by_role('button',name='Check saved files').tap()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1;s.owner_api('DELETE','/members/'+author['member']['id']);rr,rs=held[0];rr.fulfill(response=rs)
    expect(p.locator('#om-text-file-editor')).not_to_be_visible(timeout=30000);assert req(author,'GET','/files')[0]==401 and len(files(s.owner,revoke_name))==1
    report('actual revoked account after authorized original response is denied final catalogue check; no separate action or write',width=w)
    p.close()
   if a.previous:
    s.stop();s.binary=a.previous;s.start();assert file(s.owner,prior[-1],1)['text']==body
    another=create(s.owner,'Previous writer file.md','Legacy original');s.stop();s.binary=a.binary;s.start();assert file(s.owner,another,1)['text']=='Legacy original'
    report('actual previous exact native writer reads created originals and adds same schema file; final writer preserves it')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
