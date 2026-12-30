#!/usr/bin/env python3
"""Actual stock metadata-only owner message report, exact private scope, prior-writer lifetime."""
import argparse,base64,json,sqlite3,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-message-report-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   p=b.new_page(viewport={'width':390,'height':820});p.goto(s.origin+'/');p.get_by_label('Workspace name').fill('Report fixture');p.get_by_label('Your name').fill('Fixture owner');p.get_by_label('Time zone').fill('UTC');p.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());p.get_by_role('button',name='Create workspace').click();expect(p.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());p.close()
   owner={'api_key':s.owner['api_key'],'member':s.owner_api('GET','/state')['viewer']}
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def send(who,conv,text):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text});assert st==200;return r['message']['id']
   def history(who,conv):
    st,r=req(who,'GET','/messages',conversation=conv,limit=100);assert st==200;return r['messages']
   def preview(who,conv,id):return req(who,'GET','/message-reports/preview',conversation=conv,message_id=id)
   def intent(who,conv,id,reason='spam'):
    st,r=preview(who,conv,id);assert st==200,r;return {'message_id':id,'conversation':conv,'owner_id':r['owner']['id'],'revision':r['revision'],'reason':reason}
   def submit(who,x):return req(who,'POST','/message-reports',x)
   def receipt(who,id):return req(who,'GET','/message-reports/receipt',message_id=id)
   def cases(who,**query):
    st,r=req(who,'GET','/message-reports',**query);assert st==200;return r
   def case(who,id):return req(who,'GET',f'/message-reports/{id}')
   def open_page(who,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();return p
   def queue(p,is_owner=False):
    p.get_by_role('button',name='Settings and account').tap();d=p.get_by_role('dialog',name='Account');d.get_by_role('button',name='Message reports' if is_owner else 'My reports',exact=True).tap();d=p.get_by_role('dialog',name='Message reports' if is_owner else 'My reports');expect(d).to_be_visible();return d
   def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
   for w,scheme in ((320,'dark'),(390,'light')):
    reader,peer,other=[person(x+' '+str(w)) for x in ('Reporter','Other contact','Bystander')];agent=person('Agent '+str(w),'agent')
    conv=dm(reader,peer);oc=dm(reader,other)
    secret='SYNTHETIC_PRIVATE_BODY_'+str(w)+' om_join_00000000000000000000000000000000'
    original=send(peer,conv,secret);changed=send(peer,conv,'Original to be edited');private_other=send(peer,dm(peer,other),'Hidden bystander message')
    owner_message=send(owner,dm(reader,owner),'Owner ordinary message')
    st,r=req(peer,'POST','/chat-attachments',{'conversation':conv,'name':'SYNTHETIC_PRIVATE_FILENAME.txt','text':'SYNTHETIC_PRIVATE_CAPTION','data_base64':base64.b64encode(b'SYNTHETIC_PRIVATE_FILE_BYTES').decode(),'client_message_id':uuid.uuid4().hex});assert st==200;fid=r['message']['id']
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Private group fixture '+str(w),'member_ids':[mid(reader),mid(peer)]})['group']['id']
    gid=send(peer,group,'SYNTHETIC_PRIVATE_GROUP_BODY');aid=send(agent,'room','Synthetic agent message')
    assert req(reader,'GET','/conversations',message_reports=1)[1]['message_reports_available'] is True and req(owner,'GET','/conversations',message_reports=1)[1]['message_reports_available'] is True and req(agent,'GET','/conversations',message_reports=1)[1]['message_reports_available'] is False
    assert 'message_reports_available' not in req(reader,'GET','/conversations')[1]
    assert preview(reader,conv,private_other)[0]==404 and preview(reader,conv,9007199254740991)[0]==404 and preview(reader,dm(reader,owner),owner_message)[0]==400 and preview(owner,'room',aid)[0]==403 and preview(agent,'room',aid)[0]==403
    assert req(owner,'GET',f'/messages/{original}')[0] in (403,404)
    assert req(reader,'PATCH','/conversations/direct-block',{'conversation':conv,'blocked':True,'expected_peer_name':peer['member']['name']})[0]==200
    p=open_page(reader,w,scheme);writes=[];payload=[];outside=[];errors=[]
    def record(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
     if '/chat-attachments/' in u.path and u.path.endswith(('/preview','/download')):payload.append(u.path)
    p.on('request',record);p.on('pageerror',lambda _:errors.append(1));p.locator('button[data-conversation="'+conv+'"]').tap()
    def msg(id):return p.locator(f'[data-msg-id="{id}"]')
    def menu(id):
     m=msg(id);expect(m).to_be_visible()
     if not m.locator('.moot-message-menu').evaluate('e=>e.open'):m.locator('.msg-text').tap()
     return m.locator('.moot-message-menu')
    def review(id):
     menu(id).get_by_role('button',name='Report message',exact=True).tap();d=p.get_by_role('dialog',name='Report message');expect(d).to_be_visible();return d
    def posts():return [v for path,v in writes if path=='/api/v1/message-reports']
    expect(msg(fid)).to_be_visible();p.wait_for_timeout(600);menu(original).get_by_role('button',name='Reply',exact=True).tap();draft='Keep exact unrelated draft '+str(w);p.locator('#moot-compose-text').fill(draft);before=list(writes);baseline=history(reader,conv);p.set_viewport_size({'width':w,'height':330});d=review(original);sendbtn=d.get_by_role('button',name='Send report',exact=True);expect(sendbtn).to_be_visible();expect(sendbtn).to_be_disabled();expect(d).to_contain_text('not the message content');expect(d).to_contain_text('more information');expect(d).to_contain_text('No text, caption, files or other history are included');expect(d).to_contain_text('Fixture owner');expect(d).to_contain_text(peer['member']['name']);assert secret not in d.inner_text() and mid(peer) not in d.inner_text() and mid(owner) not in d.inner_text();d.get_by_label('Reason').select_option('harassment');expect(sendbtn).to_be_enabled();expect(d.get_by_role('status')).to_contain_text('Reference and reason only; no message content');sendbtn.scroll_into_view_if_needed();box=sendbtn.bounding_box();assert box and box['height']>=44 and box['width']>=44 and sendbtn.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');p.screenshot(path=str(a.out/f'report-short-{w}.png'));assert writes==before;report('ordinary blocked-DM received message report, explicit exact current workspace owner and subject, metadata-only no body/file/reply, reason required, no write before 44px confirmation',width=w)
    lost=[]
    def lose(route):
     if route.request.method=='POST' and not lost:
      actual=route.fetch();assert actual.status==200;lost.append(actual.json());route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/message-reports?*',lose);p.route('**/api/v1/message-reports',lose);sendbtn.tap();expect(d.get_by_role('status')).to_contain_text('Sent to the workspace owner for manual review');assert len(lost)==1 and len(posts())==1;sent=posts()[0];r=lost[0]['report'];ref=r['id'];assert set(sent)=={'message_id','conversation','reason','owner_id','revision'} and secret not in json.dumps(sent) and secret not in json.dumps(r);assert receipt(reader,original)[1]==lost[0] and receipt(other,original)[1]['state']=='missing' and receipt(peer,original)[1]['state']=='missing'
    assert writes[len(before):]==[('/api/v1/message-reports',sent)] and history(reader,conv)==baseline and not payload
    assert cases(peer)['items']==[] and cases(other)['items']==[] and case(peer,ref)[0]==404 and case(other,ref)[0]==404 and req(other,'PATCH',f'/message-reports/{ref}',{'reviewed':True})[0]==403
    assert req(owner,'GET',f'/messages/{original}')[0] in (403,404) and case(owner,ref)[1]['report']==r
    d.get_by_role('button',name='My reports',exact=True).tap();d=p.get_by_role('dialog',name='My reports');expect(d.locator(f'[data-report-case="{ref}"]')).to_be_visible();expect(d).to_contain_text('Awaiting owner review');assert secret not in d.inner_text();close(d);expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_be_visible();p.unroute('**/api/v1/message-reports?*',lose);p.unroute('**/api/v1/message-reports',lose);report('actual lost committed report receipt GET-only exactly one case, no hidden ACK/write or payload, recipient owner cannot open private source, subject and bystander cannot read case',width=w)
    # Independent actual owner browser cannot fetch hidden DM; sees only case reference and reason.
    q=open_page(owner,w,scheme);qreads=[];qwrites=[]
    q.on('request',lambda r:qreads.append(r.url) if r.method=='GET' else qwrites.append((urlsplit(r.url).path,r.post_data_json)) if r.method=='PATCH' else None)
    q.set_viewport_size({'width':w,'height':330});d=queue(q,True);row=d.locator(f'[data-report-case="{ref}"]');expect(row).to_be_visible();expect(row).to_contain_text('Harassment or threats');expect(row).to_contain_text(reader['member']['name']);expect(row).to_contain_text(peer['member']['name']);assert secret not in d.inner_text();mark=row.get_by_role('button',name='Mark report #'+str(ref)+' reviewed',exact=True);mark.scroll_into_view_if_needed();box=mark.bounding_box();assert box and box['height']>=44 and box['width']>=44 and mark.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');q.screenshot(path=str(a.out/f'owner-queue-short-{w}.png'))
    lost_review=[]
    def lose_review(route):
     if route.request.method=='PATCH' and not lost_review:
      actual=route.fetch();assert actual.status==200;lost_review.append(actual.json());route.abort('failed')
     else:route.continue_()
    q.route('**/api/v1/message-reports/'+str(ref)+'?*',lose_review);q.route('**/api/v1/message-reports/'+str(ref),lose_review);mark.tap();expect(row).to_contain_text('Reviewed by owner');expect(d.get_by_role('status')).to_contain_text('No moderation action was taken');assert len(lost_review)==1 and qwrites==[('/api/v1/message-reports/'+str(ref),{'reviewed':True})];assert not any(f'/messages/{original}' in u or '/chat-attachments/' in u for u in qreads);q.close()
    assert case(owner,ref)[1]['report']['reviewed_at'] and case(reader,ref)[1]['report']['reviewed_at'];assert submit(reader,sent)[1]['report']['id']==ref and submit(reader,{**sent,'reason':'spam'})[0]==409
    report('actual owner account queue with metadata-only case and 44px Mark reviewed; lost PATCH read-only exact reconciliation, reporter sees status and no moderation action, no source/payload fetch',width=w)
    # Actual source attachment report contains neither filename nor caption or bytes.
    p.set_viewport_size({'width':w,'height':820});d=review(fid);expect(d.get_by_role('button',name='Send report')).to_be_visible();assert 'SYNTHETIC_PRIVATE_FILENAME' not in d.inner_text() and 'SYNTHETIC_PRIVATE_CAPTION' not in d.inner_text();d.get_by_label('Reason').select_option('spam');d.get_by_role('button',name='Send report').tap();expect(d.get_by_role('status')).to_contain_text('Sent to the workspace owner');close(d);fcase=receipt(reader,fid)[1]['report'];assert 'SYNTHETIC_PRIVATE' not in json.dumps(fcase) and not payload
    # Current source revision/edit/delete; hidden and agent/owner/reporter spoof paths.
    expect(msg(changed)).to_be_visible(timeout=25000);d=review(changed);expect(d.get_by_role('button',name='Send report')).to_be_visible();d.get_by_label('Reason').select_option('other');assert req(peer,'PATCH',f'/messages/{changed}',{'text':'Changed before report'})[0]==200;d.get_by_role('button',name='Send report').tap();expect(d.get_by_role('status')).to_contain_text('not confirmed');assert receipt(reader,changed)[1]['state']=='missing';close(d)
    deleted=send(other,oc,'Delete before report');x=intent(reader,oc,deleted);assert req(other,'DELETE',f'/messages/{deleted}')[0]==200;assert submit(reader,x)[0]==404 and receipt(reader,deleted)[1]['state']=='missing'
    assert submit(reader,{**sent,'content':'private wider context'})[0]==400 and preview(reader,group,private_other)[0]==404 and submit(agent,sent)[0]==403
    gbody=intent(reader,group,gid);g=submit(reader,gbody);assert g[0]==200;gref=g[1]['report']['id']
    s.owner_api('DELETE',f'/chat-groups/{group}/members/{mid(reader)}');assert preview(reader,group,gid)[0]==404 and receipt(reader,gid)[1]['report']['id']==gref
    report('actual file metadata-only report, edited/deleted pre-submit original rejected, hidden/agent/spoof denied; deliberately submitted group case remains own metadata after source membership revoke',width=w)
    # Agent report subject valid, exact concurrent replay only one case.
    ax=intent(reader,'room',aid,'unsafe')
    with ThreadPoolExecutor(2) as pool:rr=list(pool.map(lambda _:submit(reader,ax),range(2)))
    assert rr[0]==rr[1] and rr[0][0]==200
    ar=rr[0][1]['report'];assert ar['subject']['id']==mid(agent)
    assert not errors and not outside and not payload;report('actual simultaneous exact report replay creates one case for dedicated agent subject, no hidden reads or external calls',width=w)
    if w==390:
     # Held successful source review followed by real member removal: no
     # stale owner/subject confirmation or report write.
     pending=send(other,oc,'Held source fixture');p.get_by_role('button',name='Back to Chats').tap();p.locator('button[data-conversation="'+oc+'"]').tap();expect(msg(pending)).to_be_visible();held=[]
     def hold_source(route):
      if not held:
       actual=route.fetch();assert actual.status==200;held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/message-reports/preview?*',hold_source);num=len(posts());d=review(pending)
     for _ in range(70):
      if held:break
      p.wait_for_timeout(100)
     assert held;s.owner_api('DELETE','/members/'+mid(other))
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
     p.unroute('**/api/v1/message-reports/preview?*',hold_source)
     if d.is_visible():
      expect(d.get_by_role('button',name='Send report',exact=True)).to_be_hidden()
      expect(d.get_by_role('status')).to_contain_text('Could not verify')
     assert len(posts())==num and receipt(reader,pending)[1]['state']=='missing'
     report('actual held authorized source review and peer removal cannot offer stale submission or copy evidence',width=w)
     # Owner queue held before reporter deletion: refreshed current list
     # must omit the cascaded case, not show the departed reporter.
     gone=person('Gone reporter');gone_id=send(peer,'room','Gone report source');gr=submit(gone,intent(gone,'room',gone_id))[1]['report']['id']
     q=open_page(owner,w,scheme);stale=[]
     def hold_queue(route):
      if not stale:
       actual=route.fetch();assert actual.status==200 and any(x['id']==gr for x in actual.json()['items']);stale.append((route,actual))
      else:route.continue_()
     q.route('**/api/v1/message-reports?*',hold_queue);d=queue(q,True)
     for _ in range(70):
      if stale:break
      q.wait_for_timeout(100)
     assert stale;s.owner_api('DELETE','/members/'+mid(gone));stale[0][0].fulfill(response=stale[0][1]);q.unroute('**/api/v1/message-reports?*',hold_queue)
     expect(d.get_by_role('status')).to_contain_text('on this page');assert not d.locator(f'[data-report-case="{gr}"]').count() and gone['member']['name'] not in d.inner_text();assert case(owner,gr)[0]==404;q.close()
     report('actual held owner queue after reporter removal is reread and omits erased case; no stale metadata displayed',width=w)
     # Actual native open-report bound and ordinary owner paging. A reviewed
     # case frees capacity, no duplicate; older page has exact distinct refs.
     quota=person('Quota reporter');quota_refs=[]
     for i in range(21):
      id=send(agent,'room','Quota source '+str(i));qb=intent(quota,'room',id);st,r=submit(quota,qb)
      if i<20:assert st==200;quota_refs.append(r['report']['id'])
      else:assert st==409 and receipt(quota,id)[1]['state']=='missing';break
     assert len(quota_refs)==20
     assert req(owner,'PATCH',f'/message-reports/{quota_refs[0]}',{'reviewed':True})[0]==200
     assert submit(quota,qb)[0]==200;all_cases=cases(quota,limit=30);assert len(all_cases['items'])==21
     one=cases(quota,limit=20);two=cases(quota,limit=20,before=one['next_before']);assert [r['id'] for r in one['items']]+[r['id'] for r in two['items']]==[r['id'] for r in all_cases['items']]
     q=open_page(owner,w,scheme);d=queue(q,True);expect(d.get_by_role('button',name='Older',exact=True)).to_be_visible();first_ids=d.locator('[data-report-case]').evaluate_all('xs=>xs.map(e=>e.dataset.reportCase)');d.get_by_role('button',name='Older',exact=True).tap();expect(d.get_by_role('button',name='Newer',exact=True)).to_be_visible();second_ids=d.locator('[data-report-case]').evaluate_all('xs=>xs.map(e=>e.dataset.reportCase)');assert first_ids and second_ids and not set(first_ids)&set(second_ids);d.get_by_role('button',name='Newer',exact=True).tap();expect(d.locator('[data-report-case]')).to_have_count(len(first_ids));q.close()
     report('actual 20 open cases per reporter cap; owner review frees capacity, 21 own refs exact cursor and ordinary owner older/newer page without duplicate',width=w)
    p.close()
    if a.previous:
     s.stop();s.binary=a.previous;s.start();assert req(owner,'GET',f'/messages/{original}')[0] in (403,404);assert req(peer,'DELETE',f'/messages/{original}')[0]==200;assert req(reader,'GET','/message-reports')[0]==404
     s.owner_api('DELETE','/members/'+mid(peer))
     with sqlite3.connect(s.data/'openmoot.db') as db:
      assert db.execute('SELECT subject_id FROM message_reports WHERE id=?',(ref,)).fetchone()==(None,)
      data=db.execute('SELECT * FROM message_reports WHERE id=?',(ref,)).fetchone();assert secret not in repr(data) and 'SYNTHETIC_PRIVATE' not in repr(data)
     s.stop();s.binary=a.binary;s.start();assert case(owner,ref)[1]['report']['subject'] is None and case(reader,ref)[1]['report']['subject'] is None and receipt(reader,original)[1]['state']=='committed';assert req(owner,'GET',f'/messages/{original}')[0] in (403,404)
     s.stop();s.binary=a.previous;s.start();s.owner_api('DELETE','/members/'+mid(reader));new=person(reader['member']['name']);assert mid(new)!=mid(reader);s.stop();s.binary=a.binary;s.start();assert case(owner,ref)[0]==404 and cases(new)['items']==[]
     report('actual immediate previous stock writer soft-delete source retains only deliberate case metadata, subject removal nulls identity, reporter removal cascades, new identity sees no old cases; old owner never gains source access',width=w)
   b.close()
  finally:s.stop()

if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
