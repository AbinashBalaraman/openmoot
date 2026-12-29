#!/usr/bin/env python3
"""Public standalone separate original multi-file batches, exact native receipts."""
import argparse,base64,json,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
    a.out.mkdir(parents=True,exist_ok=True)
    def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
    with tempfile.TemporaryDirectory(prefix='standalone-multi-file-') as tmp,sync_playwright() as pw:
        chrome=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
        s=Installation(a.binary,tmp);s.start()
        try:
            owner=chrome.new_page(viewport={'width':390,'height':844},has_touch=True,is_mobile=True)
            owner.goto(s.origin+'/',wait_until='commit')
            owner.get_by_label('Workspace name').fill('Synthetic batch workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click()
            expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
            s.owner=json.loads((s.data/'owner-access.json').read_text())
            def person(name):
                inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
            def history(conv,who=None):
                st,raw=s.request('GET','/api/v1/messages?'+urlencode({'room':s.owner['room_code'],'conversation':conv,'limit':200}),key=(who or s.owner)['api_key']);assert st==200;return json.loads(raw)['messages']
            def files_in(conv):
                return [m for m in history(conv) if m['kind']=='attachment']
            for width,scheme in ((320,'dark'),(390,'light')):
                reader=person('Sender '+str(width));other=person('Second sender '+str(width));outside=person('Outside '+str(width))
                rid=reader['member']['id'];other_id=other['member']['id']
                group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Batch '+str(width),'member_ids':[rid,other_id]})['group']['id']
                source=s.owner_api('POST','/messages',{'conversation':group,'text':'Group source quote','client_message_id':'quote-'+str(width)})['message']
                ctx=chrome.new_context(viewport={'width':width,'height':820},has_touch=True,is_mobile=True,service_workers='block',color_scheme=scheme)
                p=ctx.new_page();p.set_default_timeout(25000);writes=[];payloads=[];external=[];errors=[]
                def observe(r):
                    u=urlsplit(r.url)
                    if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:external.append(1)
                    if r.method=='POST' and u.path in ('/api/v1/chat-attachments','/api/v1/messages','/api/v1/dm'):writes.append((u.path,r.post_data_json))
                    if u.path.endswith(('/preview','/download')):payloads.append(u.path)
                p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
                def login(key):
                    expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(key);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
                p.goto(s.origin+'/',wait_until='commit');login(reader['api_key'])
                def group_open():
                    p.locator('button[data-conversation="'+group+'"]').click();expect(p.locator('#moot-thread-title')).to_have_text('Batch '+str(width))
                group_open()
                field=p.locator('#moot-compose-text');file_draft=p.locator('#moot-file-draft');reply=p.locator('#moot-reply')
                row=p.locator('[data-msg-id="'+str(source['id'])+'"]');row.locator('.msg-text').tap();row.locator('.moot-message-menu').get_by_role('button',name='Reply',exact=True).tap()
                expect(reply).to_contain_text(source['text']);field.fill('Existing single-file caption')
                def original(name,data=None):
                    return {'name':name,'mimeType':'text/plain','buffer':data if data is not None else (name+' original bytes').encode()}
                def choose(files):
                    with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
                    assert fc.value.is_multiple();fc.value.set_files(files)
                choose(original('Prior.txt'));expect(file_draft).to_contain_text('Prior.txt')
                dlg=p.get_by_role('dialog',name='Send separate files');items=dlg.locator('#moot-batch-items li');status=dlg.locator('#moot-batch-status');close=dlg.get_by_role('button',name='Close',exact=True)
                strip=p.locator('#moot-batch-draft');review=p.get_by_role('button',name='Review files',exact=True)
                send=dlg.locator('#moot-batch-send');discard=dlg.locator('#moot-batch-discard')
                def prior_draft():
                    expect(field).to_have_value('Existing single-file caption');expect(file_draft).to_contain_text('Prior.txt');expect(reply).to_contain_text(source['text'])
                choose([original(f'Too-many-{i}.txt') for i in range(6)]);expect(p.locator('#moot-thread-status')).to_contain_text('two to five');assert not dlg.count()
                choose([original('Allowed.txt'),original('Oversize.bin',b'x'*524289)]);expect(p.locator('#moot-thread-status')).to_contain_text('512 KiB');assert not dlg.count() and not writes;prior_draft()
                originals={x['name']:x['buffer'] for x in [original('A.txt'),original('B.txt'),original('C.txt'),original('D.txt')]}
                choose([original(x) for x in originals]);expect(dlg).to_be_visible();expect(dlg).to_contain_text('Group: Batch '+str(width));expect(dlg).to_contain_text('No captions are copied');assert not writes
                def order():return items.locator('.moot-batch-info strong').all_text_contents()
                expect(items).to_have_count(4);assert order()==['A.txt','B.txt','C.txt','D.txt']
                dlg.get_by_role('button',name='Move up C.txt').tap();dlg.get_by_role('button',name='Move up C.txt').tap()
                dlg.get_by_role('button',name='Remove B.txt').tap();assert order()==['C.txt','A.txt','D.txt'];expect(send).to_have_text('Send 3 separate files')
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100);rects=[]
                for ctrl in (close,send,items.first.get_by_role('button',name='Move down C.txt'),items.first.get_by_role('button',name='Remove C.txt')):
                    r=ctrl.bounding_box();assert r and r['height']>=44 and r['width']>=44 and 0<=r['y'] and r['y']+r['height']<=330,r
                    assert ctrl.evaluate("(e)=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return e===h||e.contains(h)})}")
                    rects.append(r)
                info=items.first.locator('.moot-batch-info').bounding_box();assert info and info['y']>=0 and info['y']+info['height']<=330,info
                p.screenshot(path=str(a.out/f'batch-short-{width}.png'));p.set_viewport_size({'width':width,'height':820})
                close.tap();expect(strip).to_contain_text('0 of 3');prior_draft();review.tap();assert order()==['C.txt','A.txt','D.txt'] and not writes
                # Genuine native commit, browser never receives the successful
                # response. First in order succeeded, third must not dispatch.
                lost=[]
                def lose(route):
                    body=route.request.post_data_json
                    if route.request.method=='POST' and body.get('name')=='A.txt' and not lost:
                        response=route.fetch();assert response.status==200
                        lost.append(response.json()['message']['id']);route.abort('failed')
                    else:route.continue_()
                p.route('**/api/v1/chat-attachments?*',lose)
                send.tap();expect(status).to_contain_text('Delivery was not confirmed')
                expect(items.nth(0)).to_contain_text('Confirmed sent');expect(items.nth(1)).to_contain_text('Delivery unconfirmed');expect(items.nth(2)).to_contain_text('Not sent')
                assert [b['name'] for _,b in writes]==['C.txt','A.txt'];first_attempt=writes[1][1]
                native=files_in(group);assert [m['attachment']['name'] for m in native]==['C.txt','A.txt'] and native[-1]['id']==lost[0]
                close.tap();expect(strip).to_contain_text('unconfirmed delivery');prior_draft();review.tap()
                expect(send).to_have_text('Retry same file');send.tap();expect(status).to_contain_text('Retry confirmed')
                assert writes[2][1]==first_attempt and len(files_in(group))==2
                expect(send).to_have_text('Send remaining 1 file');send.tap();expect(status).to_contain_text('All selected files were confirmed')
                native=files_in(group);assert [m['attachment']['name'] for m in native]==['C.txt','A.txt','D.txt']
                for m in native:
                    assert m['author_id']==rid and m['reply_to'] is None and m['text']=='Attachment: '+m['attachment']['name']
                    st,data=s.request('GET',f"/api/v1/chat-attachments/{m['id']}/download?"+urlencode({'room':s.owner['room_code'],'conversation':group}),key=other['api_key']);assert st==200 and data==originals[m['attachment']['name']]
                    st,_=s.request('GET',f"/api/v1/chat-attachments/{m['id']}/download?"+urlencode({'room':s.owner['room_code'],'conversation':group}),key=outside['api_key']);assert st==404
                assert all('text' not in body and 'reply_to' not in body and 'voice_note' not in body for _,body in writes)
                close.tap();expect(strip).to_be_hidden();prior_draft()
                report('actual 2–5 original selection, invalid whole-batch refused, reorder/remove, exact destination and old caption/reply/file preserved, genuine lost ACK retries exact nonce/body with no duplicate, explicit continuation',width=width,geometry=rects)
                p.unroute('**/api/v1/chat-attachments?*',lose)
                # Actual Close during genuine committed but held response stops
                # remainder and exposes same exact retry on reopening.
                held=[]
                def hold(route):
                    body=route.request.post_data_json
                    if route.request.method=='POST' and body.get('name')=='E.txt' and not held:
                        res=route.fetch();assert res.status==200;held.append((route,res))
                    else:route.continue_()
                p.route('**/api/v1/chat-attachments?*',hold)
                choose([original('E.txt'),original('F.txt')]);send.tap()
                for _ in range(100):
                    if held:break
                    p.wait_for_timeout(20)
                assert len(held)==1
                ebody=writes[-1][1];assert ebody['name']=='E.txt'
                close.tap();expect(strip).to_contain_text('unconfirmed delivery')
                route,res=held[0]
                try:route.fulfill(response=res)
                except Exception:pass
                p.unroute('**/api/v1/chat-attachments?*',hold)
                p.wait_for_timeout(150);assert writes[-1][1]==ebody and [m['attachment']['name'] for m in files_in(group)][-1]=='E.txt'
                review.tap();expect(send).to_have_text('Retry same file');send.tap();expect(status).to_contain_text('Retry confirmed')
                assert writes[-1][1]==ebody and [m['attachment']['name'] for m in files_in(group)].count('E.txt')==1
                expect(send).to_have_text('Send remaining 1 file');send.tap();expect(status).to_contain_text('All selected files were confirmed');close.tap();prior_draft()
                report('Close after native commit but before acknowledgement stops remainder, reopened unconfirmed exact retry then explicit remaining file, no duplicate',width=width)
                # Local unsent batch remains only in this tab identity. Second
                # human after ordinary disconnect cannot see first draft.
                choose([original('Unsent one.txt'),original('Unsent two.txt')]);close.tap()
                before=len(writes);p.get_by_role('button',name='Back to Chats').tap()
                p.get_by_role('button',name='Switch workspace',exact=True).tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap()
                login(other['api_key']);group_open();expect(strip).to_be_hidden();expect(field).to_have_value('');expect(file_draft).to_be_hidden();expect(reply).to_be_hidden();assert len(writes)==before
                # Actual membership removal while first dispatch awaits receipt,
                # native current access then denies retry and no next dispatch.
                held2=[]
                def hold2(route):
                    body=route.request.post_data_json
                    if route.request.method=='POST' and body.get('name')=='G.txt':
                        res=route.fetch();assert res.status==200;held2.append((route,res))
                    else:route.continue_()
                p.route('**/api/v1/chat-attachments?*',hold2)
                choose([original('G.txt'),original('H.txt')]);send.tap()
                for _ in range(100):
                    if held2:break
                    p.wait_for_timeout(20)
                assert len(held2)==1;s.owner_api('DELETE','/chat-groups/'+group+'/members/'+other_id)
                expect(dlg).to_be_hidden(timeout=30000)
                route,res=held2[0]
                try:route.fulfill(response=res)
                except Exception:pass
                assert len(writes)==before+1 and writes[-1][1]['name']=='G.txt'
                names=[m['attachment']['name'] for m in files_in(group)];assert names.count('G.txt')==1 and 'H.txt' not in names
                assert not payloads and not external and not errors
                report('ordinary account switch forgets previous batch/draft, actual membership revoke mid-dispatch stops remainder and clears review',width=width)
                ctx.close()
            chrome.close()
        finally:s.stop()
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
