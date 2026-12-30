#!/usr/bin/env python3
"""Actual per-file batch caption editing, native receipts and exact retry."""
import argparse,base64,json,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-batch-caption-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820},is_mobile=True,has_touch=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Caption fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name):
    inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def history(who,conv):st,r=req(who,'GET','/messages',conversation=conv,limit=200);assert st==200;return [m for m in r['messages'] if m['kind']=='attachment']
   def orig(name):return {'name':name,'mimeType':'text/plain','buffer':('Exact original bytes '+name).encode()}
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));peer=person('Peer '+str(w));outside=person('Outside '+str(w));rid=reader['member']['id']
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Caption group '+str(w),'member_ids':[rid,peer['member']['id']]})['group']['id']
    quote=s.owner_api('POST','/messages',{'conversation':group,'text':'Original reply quote'})['message']
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];payloads=[];errors=[];external=[]
    def observe(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:external.append(1)
     if r.method=='POST' and u.path in ('/api/v1/chat-attachments','/api/v1/messages','/api/v1/dm'):writes.append((u.path,r.post_data_json))
     if u.path.endswith(('/preview','/download')):payloads.append(1)
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();p.locator(f'button[data-conversation="{group}"]').tap();expect(p.locator('#moot-thread-title')).to_have_text('Caption group '+str(w))
    row=p.locator(f'[data-msg-id="{quote["id"]}"]');row.locator('.msg-text').tap();row.locator('.moot-message-menu').get_by_role('button',name='Reply',exact=True).tap()
    field=p.locator('#moot-compose-text');draft=p.locator('#moot-file-draft');reply=p.locator('#moot-reply');field.fill('Independent composer caption')
    def choose(files):
     with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
     assert fc.value.is_multiple();fc.value.set_files(files)
    choose(orig('Prior.txt'));expect(draft).to_contain_text('Prior.txt')
    def unchanged():expect(field).to_have_value('Independent composer caption');expect(draft).to_contain_text('Prior.txt');expect(reply).to_contain_text('Original reply quote')
    files=[orig(x+'.txt') for x in 'ABCDE'];choose(files)
    d=p.get_by_role('dialog',name='Send separate files');expect(d).to_be_visible();expect(d).to_contain_text('Caption group '+str(w));items=d.locator('#moot-batch-items li');send=d.locator('#moot-batch-send');status=d.locator('#moot-batch-status');close=d.get_by_role('button',name='Close',exact=True);review=p.get_by_role('button',name='Review files',exact=True)
    expect(items).to_have_count(5);assert not writes
    if a.baseline:
     assert not d.locator('#moot-batch-caption-editor').count() and not d.get_by_role('button',name='Add caption to A.txt').count()
     expect(d).to_contain_text('No captions are copied');p.screenshot(path=str(a.out/f'missing-{w}.png'));close.tap();unchanged();p.close();report('exact stock ordinary five-file review has no per-file caption editor',width=w);continue
    def open_cap(name,existing=False):
     d.get_by_role('button',name=('Edit caption for ' if existing else 'Add caption to ')+name,exact=True).tap()
     editor=d.locator('#moot-batch-caption-editor');expect(editor).to_be_visible();expect(editor.locator('label')).to_have_text('Caption for '+name);return editor.locator('textarea')
    def done():d.locator('#moot-batch-caption-done').tap();expect(d.locator('#moot-batch-caption-editor')).to_be_hidden()
    def cancel():d.locator('#moot-batch-caption-cancel').tap();expect(d.locator('#moot-batch-caption-editor')).to_be_hidden()
    raw_a='\u0085\u00a0தமிழ் 😀\nline\uFEFF\u00a0';clean_a='தமிழ் 😀\nline\uFEFF';raw_c='\u0085'+'😀'*7999+'க'+'\u00a0\n';clean_c='😀'*7999+'க';over=clean_c+'q'
    cap=open_cap('A.txt');cap.fill(raw_a);done();expect(d.get_by_role('button',name='Edit caption for A.txt')).to_be_focused();cap=open_cap('A.txt',True);expect(cap).to_have_value(raw_a);cap.fill('Do not keep this');cancel();cap=open_cap('A.txt',True);expect(cap).to_have_value(raw_a);done()
    cap=open_cap('B.txt');cap.fill('Discard this caption with its file');done()
    cap=open_cap('C.txt');cap.fill(over);expect(d.locator('#moot-batch-caption-count')).to_contain_text('8,001 / 8,000');expect(cap).to_have_attribute('aria-invalid','true');done();expect(send).to_be_disabled();expect(status).to_contain_text('Edit the caption for C.txt');assert not writes
    # Closing explicitly retains the whole raw invalid draft, no silent truncation.
    cap=open_cap('C.txt',True);expect(cap).to_have_value(over);close.tap();expect(review).to_be_visible();unchanged();review.tap();expect(send).to_be_disabled();cap=open_cap('C.txt',True);expect(cap).to_have_value(over)
    cap.fill(raw_c);expect(d.locator('#moot-batch-caption-count')).to_have_text('8,000 / 8,000 characters');expect(cap).to_have_attribute('aria-invalid','false');done();expect(send).to_be_enabled()
    cap=open_cap('C.txt',True);cap.evaluate("e=>{e.value=String.fromCharCode(0xd800);e.dispatchEvent(new Event('input',{bubbles:true}))}");expect(cap).to_have_attribute('aria-invalid','true');expect(d.locator('#moot-batch-caption-count')).to_contain_text('invalid Unicode');cancel();cap=open_cap('C.txt',True);expect(cap).to_have_value(raw_c);done()
    cap=open_cap('E.txt');cap.fill('\u0085\u00a0\n');expect(d.locator('#moot-batch-caption-count')).to_have_text('0 / 8,000 characters');done()
    d.get_by_role('button',name='Move up C.txt').tap();d.get_by_role('button',name='Move up C.txt').tap();d.get_by_role('button',name='Remove B.txt').tap()
    assert items.locator('.moot-batch-info strong').all_text_contents()==['C.txt','A.txt','D.txt','E.txt'];expect(send).to_have_text('Send 4 separate files');assert not writes
    p.screenshot(path=str(a.out/f'review-{w}.png'))
    p.set_viewport_size({'width':w,'height':330});items.first.scroll_into_view_if_needed();p.wait_for_timeout(100);p.screenshot(path=str(a.out/f'review-short-{w}.png'))
    for control in (close,send,d.get_by_role('button',name='Edit caption for C.txt'),d.get_by_role('button',name='Move down C.txt'),d.get_by_role('button',name='Remove C.txt')):
     r=control.bounding_box();assert r and r['height']>=44 and r['width']>=44 and r['y']>=0 and r['y']+r['height']<=330,r
     assert control.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return h===e||e.contains(h)})}"),(control.get_attribute("aria-label") or control.inner_text(),r)
    p.screenshot(path=str(a.out/f'review-short-{w}.png'));cap=open_cap('C.txt',True);expect(cap).to_have_value(raw_c)
    for control in (cap,d.locator('#moot-batch-caption-done'),d.locator('#moot-batch-caption-cancel')):
     r=control.bounding_box();assert r and r['height']>=44 and r['width']>=44 and r['y']>=0 and r['y']+r['height']<=330,r
     assert control.evaluate("e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}")
    p.screenshot(path=str(a.out/f'caption-short-{w}.png'));done();p.set_viewport_size({'width':w,'height':820});unchanged()
    lost=[]
    def lose(route):
     body=route.request.post_data_json
     if route.request.method=='POST' and body.get('name')=='A.txt' and not lost:
      response=route.fetch();assert response.status==200;lost.append(response.json()['message']['id']);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/chat-attachments?*',lose);send.tap();expect(status).to_contain_text('Delivery was not confirmed')
    expect(items.nth(0)).to_contain_text('Confirmed sent');expect(items.nth(1)).to_contain_text('Delivery unconfirmed');assert [body['name'] for _,body in writes]==['C.txt','A.txt'];a_attempt=writes[1][1];c_attempt=writes[0][1]
    assert a_attempt['text']==raw_a and c_attempt['text']==raw_c and 'reply_to' not in a_attempt and not d.get_by_role('button',name='Edit caption for A.txt').count() and not d.get_by_role('button',name='Edit caption for C.txt').count()
    native=history(reader,group);assert [m['attachment']['name'] for m in native]==['C.txt','A.txt'] and native[0]['text']==clean_c and native[1]['text']==clean_a and native[1]['id']==lost[0]
    # Untouched remaining item's own caption can still be edited; no attempted item can.
    cap=open_cap('D.txt');cap.fill('Later file caption');done();close.tap();unchanged();review.tap();expect(send).to_have_text('Retry same file');send.tap();expect(status).to_contain_text('Retry confirmed');assert writes[-1][1]==a_attempt and len(history(reader,group))==2
    expect(send).to_have_text('Send remaining 2 files');send.tap();expect(status).to_contain_text('All selected files were confirmed')
    native=history(reader,group);assert [m['attachment']['name'] for m in native]==['C.txt','A.txt','D.txt','E.txt'];assert [m['text'] for m in native]==[clean_c,clean_a,'Later file caption','Attachment: E.txt'];assert all(m['reply_to'] is None and m['author_id']==rid for m in native);assert 'text' not in writes[-1][1]
    for m in native:
     name=m['attachment']['name'];query=urlencode({'room':s.owner['room_code'],'conversation':group})
     st,data=s.request('GET',f'/api/v1/chat-attachments/{m["id"]}/download?'+query,key=peer['api_key']);assert st==200 and data==orig(name)['buffer'];assert s.request('GET',f'/api/v1/chat-attachments/{m["id"]}/download?'+query,key=outside['api_key'])[0]==404
    assert req(reader,'POST','/chat-attachments',dict(a_attempt,text='Different caption'))[0]==409
    close.tap();unchanged();p.unroute('**/api/v1/chat-attachments?*',lose);report('actual per-file captions preserved through editing/cancel, over-limit close/reopen, scalar/trim parity, reorder/remove, short viewport, genuine lost receipt exact retry and remaining caption, native bytes/metadata/ACL',width=w)
    # A true successful native commit with a mismatching caption in the browser
    # receipt must not confirm or auto-advance.
    choose([orig('Receipt-one.txt'),orig('Receipt-two.txt')]);cap=open_cap('Receipt-one.txt');cap.fill('Exact receipt caption');done();tampered=[]
    def mismatch(route):
     if route.request.post_data_json.get('name')=='Receipt-one.txt' and not tampered:
      real=route.fetch();assert real.status==200;result=real.json();tampered.append(result['message']['id']);result['message']['text']='Unexpected receipt text';route.fulfill(status=200,content_type='application/json',body=json.dumps(result))
     else:route.continue_()
    p.route('**/api/v1/chat-attachments?*',mismatch);before=len(writes);send.tap();expect(status).to_contain_text('Delivery was not confirmed');assert len(writes)==before+1;body=writes[-1][1];assert history(reader,group)[-1]['text']=='Exact receipt caption';expect(send).to_have_text('Retry same file');send.tap();expect(status).to_contain_text('Retry confirmed');assert writes[-1][1]==body and history(reader,group)[-1]['id']==tampered[0];send.tap();expect(status).to_contain_text('All selected files were confirmed');close.tap();unchanged();p.unroute('**/api/v1/chat-attachments?*',mismatch);assert not payloads and not errors and not external;report('actual successful commit with wrong returned caption does not confirm or dispatch remainder; exact manual retry reconciles original',width=w)
    if a.previous:
     # Old native endpoint already supports caption: test same DB, same exact
     # attempted raw body/nonce, old writer then new reader.
     before_previous=history(reader,group);p.close();s.stop();s.binary=a.previous;s.start();assert history(reader,group)==before_previous
     st,r=req(reader,'POST','/chat-attachments',a_attempt);assert st==200 and r['message']['id']==lost[0] and r['message']['text']==clean_a
     new_body={'conversation':group,'name':'Previous.txt','text':'Previous writer caption','data_base64':base64.b64encode(b'old exact bytes').decode(),'client_message_id':'previous-caption-'+str(w)}
     st,r=req(reader,'POST','/chat-attachments',new_body);assert st==200;oldid=r['message']['id'];s.stop();s.binary=a.binary;s.start();assert history(reader,group)[-1]['id']==oldid and history(reader,group)[-1]['text']=='Previous writer caption';report('previous exact writer same nonce/caption and old-format write on unchanged database, candidate reads exact original caption',width=w)
    else:p.close()
   b.close()
  finally:s.stop()

if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);p.add_argument('--baseline',action='store_true');main(p.parse_args())
