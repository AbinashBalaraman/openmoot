#!/usr/bin/env python3
"""Public standalone larger picture, deliberate local copy and actual recipient."""
import argparse,base64,json,random,struct,tempfile,zlib
from pathlib import Path
from urllib.parse import urlsplit,urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation
from received_png_viewer_qa import drawing

def rgba_png(w,h):
    # Deterministic opaque textured image with genuine transparent left quarter.
    rng=random.Random(42);rows=[]
    for y in range(h):
        row=bytearray(rng.randbytes(w*4))
        for x in range(w):row[x*4+3]=0 if x<w//4 else 255
        rows.append(b'\0'+row)
    def chunk(kind,body):return struct.pack('>I',len(body))+kind+body+struct.pack('>I',zlib.crc32(kind+body)&0xffffffff)
    return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',w,h,8,6,0,0,0))+chunk(b'tEXt',b'Comment\0fixture source metadata')+chunk(b'IDAT',zlib.compress(b''.join(rows)))+chunk(b'IEND',b'')

def main(a):
    a.out.mkdir(parents=True,exist_ok=True)
    original=rgba_png(1000,1400);assert 524288<len(original)<12*1024*1024
    existing=drawing()
    def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
    with tempfile.TemporaryDirectory(prefix='standalone-smaller-picture-') as tmp,sync_playwright() as pw:
        s=Installation(a.binary,tmp);s.start()
        try:
            b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
            owner=b.new_page(viewport={'width':390,'height':844},has_touch=True,is_mobile=True)
            owner.goto(s.origin+'/',wait_until='commit')
            owner.get_by_label('Workspace name').fill('Synthetic picture workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click()
            expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
            # Actual noisy JPEG, with a generic metadata marker and EXIF 90° orientation.
            encoded=owner.evaluate("""()=>{const c=document.createElement('canvas');c.width=1800;c.height=1200;const x=c.getContext('2d');const d=x.createImageData(c.width,c.height);let n=42;for(let i=0;i<d.data.length;i+=4){n=(Math.imul(n,1664525)+1013904223)>>>0;d.data[i]=n&255;d.data[i+1]=n>>>8&255;d.data[i+2]=n>>>16&255;d.data[i+3]=255;}x.putImageData(d,0,0);x.fillStyle='white';x.font='100px sans-serif';x.fillText('Local photo',130,200);return c.toDataURL('image/jpeg',.95).split(',')[1]}""")
            jpg=base64.b64decode(encoded)
            marker=b'fixture source metadata'
            exif=b'Exif\0\0II'+struct.pack('<H',42)+struct.pack('<I',8)+struct.pack('<H',1)+struct.pack('<HHI',0x112,3,1)+struct.pack('<H',6)+b'\0\0'+struct.pack('<I',0)
            jpg=jpg[:2]+b'\xff\xe1'+struct.pack('>H',len(exif)+2)+exif+b'\xff\xfe'+struct.pack('>H',len(marker)+2)+marker+jpg[2:]
            assert 524288<len(jpg)<12*1024*1024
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
                draft=p.locator('#moot-file-draft');field=p.locator('#moot-compose-text');field.fill('Exact caption')
                def choose(name,blob,mime):
                    with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
                    fc.value.set_files({'name':name,'mimeType':mime,'buffer':blob})
                dlg=p.get_by_role('dialog',name='Smaller picture copy');close=dlg.get_by_role('button',name='Close',exact=True);prepare=dlg.get_by_role('button',name='Prepare smaller copy');use=dlg.locator('#moot-use-copy')
                def review(name,blob,mime):
                    choose(name,blob,mime);expect(dlg).to_be_visible();expect(dlg).to_contain_text('Over 512 KiB');expect(use).to_be_hidden();assert not dlg.locator('img').count()
                    prepare.tap();expect(use).to_be_visible();expect(use).to_be_enabled();img=dlg.locator('img');expect(img).to_be_visible()
                    expect(dlg).to_contain_text('Original photo metadata was not copied');expect(dlg).to_contain_text('Original unchanged')
                    encoded=base64.b64decode(img.get_attribute('src').split(',')[1]);assert 0<len(encoded)<=524288 and marker not in encoded
                    geometry=img.evaluate('e=>[e.naturalWidth,e.naturalHeight]')
                    if mime=='image/png':
                        alpha=img.evaluate("""e=>{const c=document.createElement('canvas');c.width=e.naturalWidth;c.height=e.naturalHeight;const x=c.getContext('2d');x.drawImage(e,0,0);return [x.getImageData(2,2,1,1).data[3],x.getImageData(c.width-2,2,1,1).data[3]]}""");assert alpha==[0,255]
                        assert abs(geometry[0]/geometry[1]-1000/1400)<.01
                    else:assert abs(geometry[0]/geometry[1]-1200/1800)<.01,geometry # EXIF rotation
                    p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100)
                    controls=[close.bounding_box(),use.bounding_box()];ir=img.bounding_box();nr=dlg.locator('.moot-draft-picture-note').bounding_box()
                    for control,r in zip((close,use),controls):
                        assert r and r['height']>=44 and r['width']>=44 and 0<=r['y'] and r['y']+r['height']<=330,r
                        assert control.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const hit=document.elementFromPoint(r.x+r.width/2,y);return e===hit||e.contains(hit)})}"),r
                    assert use.evaluate("e=>getComputedStyle(e).backgroundColor!=='rgba(0, 0, 0, 0)'")
                    assert ir['height']>=65 and ir['y']>=0 and ir['y']+ir['height']<=330,ir
                    assert nr['y']>=0 and nr['y']+nr['height']<=330,nr
                    p.screenshot(path=str(a.out/f'{mime.split("/")[-1]}-{width}.png'))
                    p.set_viewport_size({'width':width,'height':820})
                    return encoded,geometry
                choose('Prior.png',existing,'image/png');expect(draft).to_contain_text('Prior.png')
                copy,size=review('Large alpha.png',original,'image/png')
                close.tap();expect(draft).to_contain_text('Prior.png');expect(field).to_have_value('Exact caption');assert not uploads and not reads
                copy,size=review('Large alpha.png',original,'image/png');use.tap()
                expect(draft).to_contain_text('Smaller Large alpha.png');expect(field).to_have_value('Exact caption')
                draft.get_by_role('button',name='Preview unsent picture').tap();local=p.get_by_role('dialog',name='Unsent picture');expect(local).to_contain_text('Prepared copy; original photo metadata was not copied');local.get_by_role('button',name='Close').tap()
                assert not uploads and not reads
                def deliver(blob):
                    with p.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/chat-attachments') as rr:p.get_by_role('button',name='Send',exact=True).tap()
                    assert rr.value.status==200;msg=rr.value.json()['message'];assert base64.b64decode(uploads[-1]['data_base64'])==blob
                    st,raw=s.request('GET',f"/api/v1/chat-attachments/{msg['id']}/download?"+urlencode({'room':s.owner['room_code'],'conversation':group}),key=s.owner['api_key']);assert st==200 and raw==blob
                    expect(draft).to_be_hidden();return msg
                msg=deliver(copy);assert msg['attachment']['preview_kind']=='png'
                report('oversized transparent PNG deliberate cancel then Replace, preserved prior caption and exact recipient PNG copy',width=width,original=len(original),copy=len(copy),dimensions=size)
                field.fill('JPEG caption');copy,size=review('Large rotated.jpg',jpg,'image/jpeg');use.tap();expect(draft).to_contain_text('Smaller Large rotated.jpg');assert len(uploads)==1
                msg=deliver(copy);assert msg['attachment']['preview_kind']=='none'
                report('oversized rotated JPEG deliberate Use, correct aspect and metadata not copied, recipient exact download',width=width,original=len(jpg),copy=len(copy),dimensions=size)
                # Oversize nonimage and malformed image must never be converted.
                choose('Opaque.bin',b'x'*600000,'application/octet-stream');expect(p.locator('#moot-thread-status')).to_contain_text('512 KiB');assert not dlg.count()
                choose('Invalid.png',b'x'*600000,'image/png');expect(dlg).to_be_visible();prepare.tap();expect(dlg).to_contain_text('Could not prepare');expect(use).to_be_hidden();close.tap()
                # Animated envelope and over-bound dimensions are refused
                # before browser decoding, even when the chosen byte size fits.
                def chunk(kind,body):return struct.pack('>I',len(body))+kind+body+struct.pack('>I',zlib.crc32(kind+body)&0xffffffff)
                animated=original[:33]+chunk(b'acTL',struct.pack('>II',2,0))+original[33:]
                wide=original[:8]+chunk(b'IHDR',struct.pack('>IIBBBBB',5000,1400,8,6,0,0,0))+original[33:]
                for n,blob in (('Animated.png',animated),('Over dimension.png',wide)):
                    choose(n,blob,'image/png');prepare.tap();expect(dlg).to_contain_text('Could not prepare');expect(use).to_be_hidden();assert not dlg.locator('img').count();close.tap()
                choose('Too big.png',b'x'*(12*1024*1024+1),'image/png');expect(p.locator('#moot-thread-status')).to_contain_text('512 KiB');assert not dlg.count()
                choose('Large alpha.png',original,'image/png');prepare.tap();expect(use).to_be_visible();p.evaluate("window.fixtureImage=document.querySelector('#moot-smaller-content img')")
                s.owner_api('DELETE','/chat-groups/'+group+'/members/'+sender['member']['id'])
                expect(dlg).to_be_hidden(timeout=30000);assert p.evaluate("window.fixtureImage.getAttribute('src')===null")
                assert len(uploads)==2 and not reads and not outside and not errors
                report('malformed/nonimage/over bound refusal, live revoke closes unsent prepared copy without another write',width=width)
                ctx.close()
            b.close()
        finally:s.stop()
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
