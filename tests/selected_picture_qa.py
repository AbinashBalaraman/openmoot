#!/usr/bin/env python3
"""Public-only browser preview of an unsent original, then ordinary exact send."""
import argparse,base64,json,random,struct,tempfile
from pathlib import Path
from urllib.parse import urlsplit,urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation
from received_png_viewer_qa import drawing,png

def main(a):
    a.out.mkdir(parents=True,exist_ok=True)
    original=drawing();large=png(768,768,random.Random(42).randbytes(768*768*3))
    assert len(original)<524288<len(large)
    def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
    with tempfile.TemporaryDirectory(prefix='standalone-local-picture-') as tmp,sync_playwright() as pw:
        s=Installation(a.binary,tmp);s.start()
        try:
            b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
            owner=b.new_page(viewport={'width':390,'height':844},has_touch=True,is_mobile=True)
            owner.goto(s.origin+'/',wait_until='commit')
            owner.get_by_label('Workspace name').fill('Synthetic picture workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click()
            expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
            s.owner=json.loads((s.data/'owner-access.json').read_text())
            # Browser-generated original JPEG with synthetic metadata retained on the wire.
            data=owner.evaluate("""()=>{const c=document.createElement('canvas');c.width=640;c.height=480;const x=c.getContext('2d');x.fillStyle='#3f76ab';x.fillRect(0,0,640,480);x.fillStyle='#fff';x.font='48px sans-serif';x.fillText('Sample photo',70,220);x.fillStyle='#efae38';x.fillRect(100,280,440,90);return c.toDataURL('image/jpeg',.88).split(',')[1]}""")
            jpg=base64.b64decode(data);marker=b'fixture original metadata'
            jpg=jpg[:2]+b'\xff\xfe'+struct.pack('>H',len(marker)+2)+marker+jpg[2:]
            for width,scheme in ((320,'dark'),(390,'light')):
                invite=s.invite('Sender '+str(width));st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':invite['join_path'].split('#')[1]});assert st==200;sender=json.loads(raw)
                group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Pictures '+str(width),'member_ids':[sender['member']['id']]})['group']['id']
                ctx=b.new_context(viewport={'width':width,'height':820},has_touch=True,is_mobile=True,service_workers='block',color_scheme=scheme,accept_downloads=True)
                p=ctx.new_page();p.set_default_timeout(25000);uploads=[];reads=[];outside=[];errors=[]
                def observe(r):
                    u=urlsplit(r.url)
                    if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
                    if u.path.endswith(('/preview','/download')):reads.append(u.path)
                    if r.method=='POST' and u.path=='/api/v1/chat-attachments':uploads.append(r.post_data_json)
                p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
                p.goto(s.origin+'/',wait_until='commit');expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(sender['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
                p.locator('button[data-conversation="'+group+'"]').click();expect(p.locator('#moot-thread-title')).to_have_text('Pictures '+str(width))
                draft=p.locator('#moot-file-draft');field=p.locator('#moot-compose-text');field.fill('Exact local caption')
                def choose(name,blob,mime='image/png'):
                    with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
                    fc.value.set_files({'name':name,'mimeType':mime,'buffer':blob})
                def preview(name,w,h,expected):
                    btn=draft.get_by_role('button',name='Preview unsent picture');expect(btn).to_be_visible()
                    r=btn.bounding_box();assert r['width']>=44 and r['height']>=44
                    btn.tap();dlg=p.get_by_role('dialog',name='Unsent picture');expect(dlg).to_be_visible()
                    img=dlg.locator('img');expect(img).to_be_visible()
                    p.wait_for_function("args=>{const i=document.querySelector('#moot-draft-picture-content img');return i?.naturalWidth===args[0]&&i.naturalHeight===args[1]}",arg=[w,h])
                    expect(dlg).to_contain_text(name);expect(dlg).to_contain_text('Pictures '+str(width));expect(dlg).to_contain_text('Nothing sent');expect(dlg).to_contain_text('metadata stay unchanged');expect(dlg).to_contain_text(expected)
                    assert base64.b64decode(img.get_attribute('src').split(',')[1])==(original if name.endswith('.png') else jpg)
                    return dlg,img
                choose('Original drawing.png',original);expect(draft).to_contain_text('Original drawing.png')
                assert not uploads and not reads and not p.get_by_role('dialog',name='Unsent picture').count()
                dlg,img=preview('Original drawing.png',1200,1800,'supported PNGs')
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100)
                close=dlg.get_by_role('button',name='Close',exact=True);r=close.bounding_box();ir=img.bounding_box();note=dlg.locator('.moot-draft-picture-note').bounding_box()
                assert r['height']>=44 and r['width']>=44 and 0<=r['y'] and r['y']+r['height']<=330,r
                assert ir['height']>=85 and ir['y']>=0 and ir['y']+ir['height']<=330,ir
                assert note['y']>=0 and note['y']+note['height']<=330,note
                p.screenshot(path=str(a.out/f'png-review-{width}.png'))
                p.evaluate("window.fixtureImage=document.querySelector('#moot-draft-picture-content img')")
                close.press('Enter');expect(dlg).to_be_hidden();assert p.evaluate("window.fixtureImage.getAttribute('src')===null")
                p.set_viewport_size({'width':width,'height':820});expect(field).to_have_value('Exact local caption');expect(draft).to_contain_text('Original drawing.png')
                assert not uploads and not reads
                report('selected PNG local exact bytes, no read/upload, visible short device preview/disclosure and keyboard close',width=width,close=r,image=ir,note=note)
                choose('Too large.png',large);expect(p.locator('#moot-thread-status')).to_contain_text('512 KiB');expect(draft).to_contain_text('Original drawing.png')
                p.get_by_role('dialog',name='Smaller picture copy').get_by_role('button',name='Close').tap()
                # File-selection cancellation must not replace original.
                with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
                fc.value.set_files([]);expect(draft).to_contain_text('Original drawing.png')
                choose('Broken.png',b'not an image');expect(draft).to_contain_text('Broken.png')
                draft.get_by_role('button',name='Preview unsent picture').tap();expect(dlg).to_contain_text('Local picture preview unavailable');assert not dlg.locator('img').count()
                close.tap();choose('Original photo.jpg',jpg,'image/jpeg')
                dlg,img=preview('Original photo.jpg',640,480,'Recipients can download it.')
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100);p.screenshot(path=str(a.out/f'jpeg-review-{width}.png'))
                close.tap();p.set_viewport_size({'width':width,'height':820})
                expect(field).to_have_value('Exact local caption');assert not uploads and not reads
                # Ordinary Send is the only uploader, recipient authorized native download exact.
                with p.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/chat-attachments') as rr:p.get_by_role('button',name='Send',exact=True).tap()
                res=rr.value.json();msg=res['message'];assert rr.value.status==200 and msg['attachment']['preview_kind']=='none'
                assert len(uploads)==1 and base64.b64decode(uploads[0]['data_base64'])==jpg and uploads[0]['text']=='Exact local caption'
                st,raw=s.request('GET',f"/api/v1/chat-attachments/{msg['id']}/download?"+urlencode({'room':s.owner['room_code'],'conversation':group}),key=s.owner['api_key']);assert st==200
                assert raw==jpg
                expect(draft).to_be_hidden()
                report('oversize/cancel/corrupt fail without uploads, explicit JPEG preview and ordinary exact original send incl metadata',width=width,bytes=len(jpg))
                choose('Original drawing.png',original);dlg,img=preview('Original drawing.png',1200,1800,'supported PNGs')
                close.tap();field.fill('Exact PNG caption')
                with p.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/chat-attachments') as png_receipt:p.get_by_role('button',name='Send',exact=True).tap()
                png_msg=png_receipt.value.json()['message'];assert png_receipt.value.status==200 and png_msg['attachment']['preview_kind']=='png'
                assert len(uploads)==2 and base64.b64decode(uploads[1]['data_base64'])==original
                # Ordinary recipient GUI explicitly opens the exact PNG bytes.
                owner.reload(wait_until='commit');expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
                owner.locator('button[data-conversation="'+group+'"]').click()
                with owner.expect_response(lambda r:urlsplit(r.url).path.endswith('/preview')) as recipient_preview:
                    owner.locator('[data-msg-id="'+str(png_msg['id'])+'"]').get_by_role('button',name='Preview Original drawing.png').tap()
                assert base64.b64decode(recipient_preview.value.json()['data_base64'])==original
                owner.wait_for_function("()=>document.querySelector('#moot-file-preview-content img')?.naturalWidth===1200")
                owner.get_by_role('dialog',name='Attachment preview').get_by_role('button',name='Close',exact=True).tap()
                report('ordinary PNG Send and recipient explicit preview exact original bytes',width=width,bytes=len(original))
                choose('Original drawing.png',original);dlg,img=preview('Original drawing.png',1200,1800,'supported PNGs')
                p.evaluate("window.fixtureImage=document.querySelector('#moot-draft-picture-content img')")
                s.owner_api('DELETE','/chat-groups/'+group+'/members/'+sender['member']['id'])
                expect(dlg).to_be_hidden(timeout=30000);assert p.evaluate("window.fixtureImage.getAttribute('src')===null")
                assert len(uploads)==2 and not reads and not outside and not errors
                report('live access removal clears local decoded source and no extra write or payload',width=width)
                ctx.close()
            b.close()
        finally:s.stop()
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
