#!/usr/bin/env python3
"""Actual stock one-file forward: ordinary mobile entry, exact bytes and receipt, no browser payload transfer."""
import argparse,base64,json,re,sqlite3,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 def nonce():return uuid.uuid4().hex
 with tempfile.TemporaryDirectory(prefix='public-file-forward-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('File fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def send(who,conv,name,data,**extra):
    st,r=req(who,'POST','/chat-attachments',{'conversation':conv,'name':name,'data_base64':base64.b64encode(data).decode(),'client_message_id':nonce(),**extra});assert st==200,r;return r['message']['id']
   def history(who,conv):
    st,r=req(who,'GET','/messages',conversation=conv,limit=100);assert st==200;return r['messages']
   def download(who,conv,id):
    return s.request('GET',f'/api/v1/chat-attachments/{id}/download?'+urlencode({'room':s.owner['room_code'],'conversation':conv}),key=who['api_key'])
   def review(who,source,dest,id):return req(who,'GET','/forward-files/review',source=source,destination=dest,message_id=id)
   def body(who,source,dest,id):
    st,r=review(who,source,dest,id);assert st==200,r
    return {'request_id':nonce(),'source_conversation':source,'destination':dest,'message_id':id,'audience_token':r['audience']['audience_token'],'file_token':r['file_token']}
   def receipt(who,x):return req(who,'GET','/forward-files/receipt/'+x['request_id'])
   def fwd(who,x):return req(who,'POST','/forward-files',x)
   # A small real static PNG from prior ordinary file fixture, not user data.
   # Actual conservative RGB PNG.
   import struct,zlib
   def chunk(kind,data):return struct.pack('>I',len(data))+kind+data+struct.pack('>I',zlib.crc32(kind+data)&0xffffffff)
   png=b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',2,1,8,2,0,0,0))+chunk(b'IDAT',zlib.compress(b'\x00\xff\x00\x00\x00\x80\xff'))+chunk(b'IEND',b'')
   for w,scheme in ((320,'dark'),(390,'light')):
    reader,peer,ca,cb,gone,outside=[person(n+' '+str(w)) for n in ('Reader','Source','Café','Cafe\u0301','Gone','Outside')];agent=person('Agent '+str(w),'agent')
    conv=dm(reader,peer);dest=dm(reader,cb);decoy=dm(reader,ca);gonedest=dm(reader,gone)
    st,r=req(peer,'POST','/messages',{'conversation':conv,'text':'Original reply quote'});assert st==200;quote=r['message']['id']
    data=('Exact private bytes தமிழ் '+str(w)).encode();name='Note தமிழ்.txt'
    fid=send(peer,conv,name,data,text='Private caption not copied',reply_to=quote);photo=send(peer,conv,'Photo.png',png,text='Private photo caption')
    voice=send(peer,conv,'voice-note.webm',base64.b64decode((Path(__file__).parent/'fixtures/voice-note-chromium-silence.b64').read_text()),voice_note={'mime_type':'audio/webm;codecs=opus','duration_ms':1600})
    hidden=send(peer,dm(peer,outside),'Hidden.txt',b'hidden')
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Not a forwarding source '+str(w),'member_ids':[mid(reader),mid(peer)]})['group']['id']
    groupfile=send(peer,group,'Group.txt',b'group')
    assert 'forward_files_available' not in req(reader,'GET','/conversations')[1] and req(reader,'GET','/conversations',forward_files=1)[1]['forward_files_available'] is True and req(agent,'GET','/conversations',forward_files=1)[1]['forward_files_available'] is False
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];payload=[];errors=[];external=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:external.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
     if '/chat-attachments' in u.path and (r.method=='POST' or u.path.endswith(('/download','/preview'))):payload.append(u.path)
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();p.locator('button[data-conversation="'+conv+'"]').tap()
    def msg(id):return p.locator(f'[data-msg-id="{id}"]')
    def menu(id):
     m=msg(id);expect(m).to_be_visible()
     if not m.locator('.moot-message-menu').evaluate('e=>e.open'):
      area=m.locator('.msg-text') if m.locator('.msg-text').count() else m.locator('.moot-file-info');area.tap()
     return m.locator('.moot-message-menu')
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def target(d,id):return d.locator('button[data-forward-dest="'+id+'"]')
    def begin(id,dest):
     menu(id).get_by_role('button',name='Forward file',exact=True).tap();d=p.get_by_role('dialog',name='Forward file');expect(d.get_by_label('Find a destination')).to_be_enabled();target(d,dest).tap();d=p.get_by_role('dialog',name='Confirm file forwarding');expect(d).to_be_visible();return d
    def posts():return [v for path,v in writes if path=='/api/v1/forward-files']
    def hit(c):
     c.scroll_into_view_if_needed();box=c.bounding_box();assert box and box['height']>=44 and box['width']>=44 and c.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}'),box
    expect(msg(voice)).to_be_visible();m=menu(voice);assert not m.get_by_role('button',name='Forward file',exact=True).count();p.wait_for_timeout(600);menu(quote).get_by_role('button',name='Reply',exact=True).tap();draft='Retained unsent draft '+str(w);p.locator('#moot-compose-text').fill(draft);expect(p.locator('#moot-reply')).to_be_visible();before=list(writes);initial=history(reader,conv);p.set_viewport_size({'width':w,'height':330})
    m=menu(fid);hit(m.get_by_role('button',name='Forward file',exact=True));p.screenshot(path=str(a.out/f'action-short-{w}.png'));m.get_by_role('button',name='Forward file',exact=True).tap();d=p.get_by_role('dialog',name='Forward file');expect(d.get_by_label('Find a destination')).to_be_enabled();d.get_by_label('Find a destination').fill('CAFÉ '+str(w));expect(d.locator('[data-forward-dest]')).to_have_count(2);one,two=target(d,decoy),target(d,dest);ta=one.locator('small').last.inner_text();tb=two.locator('small').last.inner_text();assert ta!=tb;assert not target(d,'room').count() and not target(d,conv).count() and mid(ca) not in d.inner_text() and mid(cb) not in d.inner_text();hit(two);p.screenshot(path=str(a.out/f'choose-short-{w}.png'));two.tap();d=p.get_by_role('dialog',name='Confirm file forwarding');expect(d).to_be_visible();expect(d).to_contain_text(tb);expect(d).to_contain_text(name);expect(d).to_contain_text(str(len(data))+' B');expect(d).to_contain_text('Original caption, author, reply and reactions are not copied');expect(d).to_contain_text('private chat with someone else');assert 'Private caption not copied' not in d.inner_text();hit(d.get_by_role('button',name='Forward file',exact=True));p.screenshot(path=str(a.out/f'confirm-short-{w}.png'));assert writes==before;report('ordinary actual mobile exact filename/size direct same-looking recipient tag, disclosure, no preconfirm writes or payload',width=w)
    lost=[]
    def lose(route):
     if route.request.method=='POST' and not lost:
      actual=route.fetch();assert actual.status==200;lost.append(actual.json());route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/forward-files?*',lose);d.get_by_role('button',name='Forward file',exact=True).tap();expect(p.locator('#toast-root .toast').filter(has_text='File forwarded.')).to_be_visible(timeout=25000);p.unroute('**/api/v1/forward-files?*',lose);assert len(lost)==1 and len(posts())==1;sent=posts()[0];assert receipt(reader,sent)[1]==lost[0];out=lost[0]['output_ids'][0];rows=history(cb,dest);assert len(rows)==1 and rows[0]['id']==out and rows[0]['author_id']==mid(reader) and rows[0]['text']=='Attachment: '+name and rows[0]['reply_to'] is None and not rows[0].get('poll') and rows[0]['attachment']['name']==name and rows[0]['attachment']['size']==len(data);assert download(cb,dest,out)==(200,data) and download(peer,dest,out)[0]==404 and history(ca,decoy)==[] and history(reader,conv)==initial;assert writes[len(before):]==[('/api/v1/forward-files',sent)] and not payload;expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_be_visible();report('lost actual committed response reconciled GET-only, one exact separate file and no caption/reply/author, wrong contact zero, no hidden ACK or payload',width=w)
    # A true delivery failure before native dispatch; close status, recover via current message action.
    p.set_viewport_size({'width':w,'height':820});d=begin(photo,decoy);failed=[]
    def drop(route):
     if route.request.method=='POST' and not failed:failed.append(route.request.post_data_json);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/forward-files?*',drop);d.get_by_role('button',name='Forward file',exact=True).tap();status=p.get_by_role('dialog',name='Forwarding status');expect(status.get_by_role('button',name='Retry same file')).to_be_visible(timeout=25000);assert receipt(reader,failed[0])[1]['state']=='missing';p.unroute('**/api/v1/forward-files?*',drop);close(status);p.get_by_role('button',name='Open conversation details').tap();p.get_by_role('button',name='Check previous forward',exact=True).last.tap();status=p.get_by_role('dialog',name='Forwarding status');expect(status.get_by_role('button',name='Retry same file')).to_be_visible();status.get_by_role('button',name='Retry same file').tap();expect(p.locator('#toast-root .toast').filter(has_text='File forwarded.')).to_be_visible();assert posts()[-1]==failed[0];pic=receipt(reader,failed[0])[1]['output_ids'][0];assert download(ca,decoy,pic)==(200,png);st,r=req(ca,'GET',f'/chat-attachments/{pic}/preview',conversation=decoy);assert st==200 and base64.b64decode(r['data_base64'])==png;report('actual PNG copied with exact same immutable bytes and conservative preview, explicit identical retry via details, no browser file transfer',width=w)
    # Source deleted after review; no partial copy.
    deleted=send(peer,conv,'Delete.txt',b'delete fixture');expect(msg(deleted)).to_be_visible(timeout=25000);d=begin(deleted,dest);assert req(peer,'DELETE',f'/messages/{deleted}')[0]==200;d.get_by_role('button',name='Forward file',exact=True).tap();status=p.get_by_role('dialog',name='Forwarding status');expect(status.get_by_role('button',name='Start new review')).to_be_visible();assert receipt(reader,posts()[-1])[1]['state']=='missing';assert len(history(cb,dest))==1;status.get_by_role('button',name='Start new review').tap();expect(status).to_be_hidden();report('actual source delete after confirmation refuses copy, no receipt or duplicate',width=w)
    # Native fault after message insert, retry concurrency, scope and identity.
    x=body(reader,conv,dest,fid);old=history(reader,dest)
    with sqlite3.connect(s.data/'openmoot.db') as db:
     db.execute("CREATE TRIGGER test_forward_file_fail BEFORE INSERT ON chat_attachments WHEN NEW.conversation='"+dest+"' BEGIN SELECT RAISE(ABORT,'fixture refusal'); END");db.commit()
    assert fwd(reader,x)[0]>=400 and history(reader,dest)==old and receipt(reader,x)[1]['state']=='missing'
    with sqlite3.connect(s.data/'openmoot.db') as db:db.execute('DROP TRIGGER test_forward_file_fail');db.commit()
    with ThreadPoolExecutor(2) as pool:results=list(pool.map(lambda _:fwd(reader,x),range(2)))
    assert results[0]==results[1] and results[0][0]==200;newid=results[0][1]['output_ids'][0];assert download(cb,dest,newid)==(200,data) and len(history(reader,dest))==len(old)+1
    assert fwd(reader,{**x,'file_token':'0'*64})[0]==409 and receipt(reader,x)[1]==results[0][1];assert receipt(outside,x)[1]['state']=='missing';assert req(reader,'GET','/forward-batches/receipt/'+x['request_id'])[0]==409
    for bad in ({**x,'request_id':nonce(),'message_id':hidden},{**x,'request_id':nonce(),'source_conversation':group,'message_id':groupfile},{**x,'request_id':nonce(),'destination':'room'},{**x,'request_id':nonce(),'destination':conv},{**x,'request_id':nonce(),'viewer_id':mid(peer)}):assert fwd(reader,bad)[0]>=400
    assert review(reader,conv,dest,hidden)==review(reader,conv,dest,9007199254740991) and review(reader,conv,dest,hidden)[0]==404 and fwd(agent,x)[0]==403
    assert review(reader,group,dest,groupfile)[0]>=400 and review(reader,conv,dest,voice)[0]==400
    y=body(reader,conv,gonedest,fid);assert s.owner_api('DELETE','/members/'+mid(gone));assert fwd(reader,y)[0]>=400
    if w==390:
     # A native committed receipt is held, then destination is actually revoked.
     # The UI must not display success or a stale recipient and never resend.
     removed=person('Receipt revoked');rd=dm(reader,removed);d=begin(fid,rd);held=[]
     def hold(route):
      if not held:
       actual=route.fetch();assert actual.status==200 and actual.json()['state']=='committed';held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/forward-files/receipt/*?*',hold);num=len(posts());d.get_by_role('button',name='Forward file',exact=True).tap();status=p.get_by_role('dialog',name='Forwarding status')
     for _ in range(70):
      if held:break
      p.wait_for_timeout(100)
     assert held and len(posts())==num+1;current=posts()[-1];assert receipt(reader,current)[1]['state']=='committed';s.owner_api('DELETE','/members/'+mid(removed))
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
     p.unroute('**/api/v1/forward-files/receipt/*?*',hold)
     if status.is_visible():
      expect(status.get_by_role('status')).to_contain_text('conversation is no longer available');expect(status.get_by_role('button',name='Retry same file')).to_be_hidden();assert removed['member']['name'] not in status.inner_text();status.get_by_role('button',name='Start new review').tap();expect(status).to_be_hidden()
     assert receipt(reader,current)[0] in (403,404) and len(posts())==num+1;report('actual committed held receipt then peer revoke hides stale identity, no retry or duplicate and native read now denied',width=w)
    assert not payload and not external and not errors;report('native exact transaction rollback on attachment insert failure, concurrent one copy, changed intent/hidden/group/room/self/agent/revoked recipient refused',width=w)
    p.close()
    if a.previous:
     s.stop();s.binary=a.previous;s.start();assert download(cb,dest,newid)==(200,data);assert req(reader,'DELETE',f'/messages/{newid}')[0]==200 and download(cb,dest,newid)[0]==404;assert download(peer,conv,fid)==(200,data)
     s.stop();s.binary=a.binary;s.start();assert receipt(reader,x)[1]==results[0][1] and fwd(reader,x)==results[0];assert download(cb,dest,newid)[0]==404;report('immediate prior stock writer same database normal output read/delete/reclaim; source independent, exact receipt prevents re-creation after old deletion',width=w)
   # Existing room quota: fill by actual ordinary uploads, not synthetic DB edits.
   quota_body=body(reader,conv,dest,fid);made=[]
   while True:
    st,r=req(reader,'POST','/chat-attachments',{'conversation':conv,'name':'Quota.txt','data_base64':'eA==','client_message_id':nonce()})
    if st==409:break
    assert st==200,r;made.append(r['message']['id']);assert len(made)<=64
   assert made and fwd(reader,quota_body)[0]==409 and receipt(reader,quota_body)[1]['state']=='missing'
   assert req(reader,'DELETE',f'/messages/{made[-1]}')[0]==200
   st,r=fwd(reader,quota_body);assert st==200 and download(cb,dest,r['output_ids'][0])==(200,data)
   report('existing 64-file quota rejects new forward atomically, deleting one ordinary file frees capacity and exact retry succeeds',actual_added=len(made))
   for id in made[:-1]:assert req(reader,'DELETE',f'/messages/{id}')[0]==200
   large=b'Z'*524288;big=send(peer,conv,'Large.dat',large);large_body=body(reader,conv,dest,big);fill=[]
   while True:
    st,r=req(reader,'POST','/chat-attachments',{'conversation':conv,'name':'Fill.dat','data_base64':base64.b64encode(large).decode(),'client_message_id':nonce()})
    if st==409:break
    assert st==200,r;fill.append(r['message']['id']);assert len(fill)<=16
   assert fill and fwd(reader,large_body)[0]==409 and receipt(reader,large_body)[1]['state']=='missing'
   assert req(reader,'DELETE',f'/messages/{fill[-1]}')[0]==200
   st,r=fwd(reader,large_body);assert st==200 and download(cb,dest,r['output_ids'][0])==(200,large)
   report('existing 8 MiB room quota independently rejects 512 KiB forward before item cap; released bytes allow exact retry',actual_large_uploads=len(fill))

   b.close()
  finally:s.stop()

if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
