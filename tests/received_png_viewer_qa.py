#!/usr/bin/env python3
"""Public standalone ordinary chat image viewer; disposable fixture, no extra bytes."""
import argparse,base64,json,random,struct,tempfile,zlib
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

# Small original block lettering, no installed font or image dependency.
GLYPHS={
 'C':['01110','10001','10000','10000','10000','10001','01110'],
 'L':['10000','10000','10000','10000','10000','10000','11111'],
 'E':['11111','10000','10000','11110','10000','10000','11111'],
 'A':['01110','10001','10001','11111','10001','10001','10001'],
 'R':['11110','10001','10001','11110','10100','10010','10001'],
 'N':['10001','11001','10101','10011','10001','10001','10001'],
 '4':['00100','01100','10100','10100','11111','00100','00100'],
 '2':['01110','10001','00001','00010','00100','01000','11111'],
 'M':['10001','11011','10101','10101','10001','10001','10001'],
 ' ':['00000']*7,
}
def png(w,h,pixels):
    def chunk(t,data):return struct.pack('>I',len(data))+t+data+struct.pack('>I',zlib.crc32(t+data)&0xffffffff)
    rows=b''.join(b'\0'+pixels[i*w*3:(i+1)*w*3] for i in range(h))
    return b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR',struct.pack('>IIBBBBB',w,h,8,2,0,0,0))+chunk(b'IDAT',zlib.compress(rows,6))+chunk(b'IEND',b'')
def drawing():
    w,h=1200,1800;pixels=bytearray(b'\xff'*(w*h*3))
    def rect(x,y,ww,hh,color):
        row=bytes(color)*ww
        for yy in range(y,y+hh):
            start=3*(yy*w+x);pixels[start:start+len(row)]=row
    for y in range(40,1640,48):
        rect(40,y,1120,36,(235,241,249));rect(58,y+12,640,3,(90,105,130));rect(58,y+20,350,3,(130,140,155))
    rect(970,1650,210,112,(230,240,253));rect(970,1650,210,3,(20,50,90));rect(970,1759,210,3,(20,50,90))
    def text(value,x,y,scale):
        for i,c in enumerate(value):
            for row,line in enumerate(GLYPHS[c]):
                for col,pixel in enumerate(line):
                    if pixel=='1':rect(x+(i*6+col)*scale,y+row*scale,scale,scale,(8,20,34))
    text('CLEARANCE',988,1680,3);text('42 MM',1004,1714,4)
    return png(w,h,bytes(pixels))
def main(a):
    a.out.mkdir(parents=True,exist_ok=True)
    original=drawing();large=png(768,768,random.Random(42).randbytes(768*768*3))
    assert len(original)<524288<len(large)
    def check(name,**extra):print(json.dumps({'check':name,**extra}),flush=True)
    with tempfile.TemporaryDirectory(prefix='standalone-received-png-') as tmp,sync_playwright() as pw:
        s=Installation(a.binary,tmp);s.start()
        try:
            b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
            owner=b.new_page(viewport={'width':390,'height':844},has_touch=True,is_mobile=True)
            owner.goto(s.origin+'/',wait_until='commit')
            owner.get_by_label('Workspace name').fill('Synthetic image workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click()
            expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
            s.owner=json.loads((s.data/'owner-access.json').read_text())
            for width,scheme in ((320,'dark'),(390,'light')):
                invite=s.invite('Reader '+str(width));st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':invite['join_path'].split('#')[1]});assert st==200;reader=json.loads(raw)
                group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Drawing '+str(width),'member_ids':[reader['member']['id']]})['group']['id']
                def send(name,blob,suffix):
                    r=s.owner_api('POST','/chat-attachments',{'conversation':group,'name':name,'data_base64':base64.b64encode(blob).decode(),'client_message_id':f'drawing-{width}-{suffix}','text':'Fixture file'})
                    return r['message']
                name='Fixture drawing.png';msg=send(name,original,'png');assert msg['attachment']['preview_kind']=='png'
                text=send('Literal note.txt',b'Literal <script>window.unsafe=true</script>','text');assert text['attachment']['preview_kind']=='text'
                jpeg=send('Download-only.jpg',b'\xff\xd8\xff\xe0synthetic opaque JPEG-like fixture\xff\xd9','jpg');assert jpeg['attachment']['preview_kind']=='none'
                ctx=b.new_context(viewport={'width':width,'height':820},has_touch=True,is_mobile=True,service_workers='block',color_scheme=scheme,accept_downloads=True)
                p=ctx.new_page();p.set_default_timeout(25000);previews=[];payloads=[];uploads=[];errors=[];outside=[]
                def observe(r):
                    u=urlsplit(r.url)
                    if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
                    if u.path.endswith('/preview'):previews.append(u.path)
                    if u.path.endswith('/download'):payloads.append(u.path)
                    if r.method=='POST' and u.path=='/api/v1/chat-attachments':uploads.append(1)
                p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
                def login(key):
                    expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(key);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
                p.goto(s.origin+'/',wait_until='commit');login(reader['api_key'])
                p.locator('button[data-conversation="'+group+'"]').click();expect(p.locator('#moot-thread-title')).to_have_text('Drawing '+str(width))
                def row(mid):return p.locator('[data-msg-id="'+str(mid)+'"]')
                imgrow=row(msg['id']);expect(imgrow.get_by_role('button',name='Preview '+name)).to_be_visible()
                assert not previews and not payloads
                d=p.get_by_role('dialog',name='Attachment preview');host=p.locator('#moot-file-preview-content');img=host.locator('img')
                def open_image():
                    with p.expect_response(lambda r:urlsplit(r.url).path.endswith('/preview')) as rr:imgrow.get_by_role('button',name='Preview '+name).tap()
                    result=rr.value.json();assert base64.b64decode(result['data_base64'])==original
                    expect(d).to_be_visible();expect(img).to_be_visible();p.wait_for_function("()=>document.querySelector('#moot-file-preview-content img')?.naturalWidth===1200")
                    expect(d.get_by_role('button',name='Fit',exact=True)).to_have_attribute('aria-pressed','true')
                open_image()
                fit=d.get_by_role('button',name='Fit',exact=True);full=d.get_by_role('button',name='Full size',exact=True)
                expect(full).to_have_attribute('aria-pressed','false')
                fit_geom=img.evaluate('(e)=>({w:e.getBoundingClientRect().width,h:e.getBoundingClientRect().height})');assert fit_geom['w']<1200 and len(previews)==1
                full.tap();expect(full).to_have_attribute('aria-pressed','true');expect(fit).to_have_attribute('aria-pressed','false')
                assert img.evaluate('(e)=>e.getBoundingClientRect().width===1200&&e.getBoundingClientRect().height===1800')
                # Native scroll region is keyboard-operable.
                host.focus();expect(host).to_be_focused();host.press('ArrowRight');p.wait_for_function("()=>document.querySelector('#moot-file-preview-content').scrollLeft>0")
                host.press('ArrowDown');p.wait_for_function("()=>document.querySelector('#moot-file-preview-content').scrollTop>0")
                # Explicit 330px short screen must show all essential controls
                # and a real image viewport without auto-scrolling to a button.
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100)
                geometry=[]
                for control in (d.get_by_role('button',name='Close',exact=True),fit,full):
                    rect=control.bounding_box();assert rect and rect['height']>=44 and rect['width']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
                    assert control.evaluate('(e)=>{const r=e.getBoundingClientRect(),hit=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return e===hit||e.contains(hit)}')
                    geometry.append(rect)
                viewport=host.bounding_box();assert viewport and viewport['height']>=90 and viewport['y']>=0 and viewport['y']+viewport['height']<=330,viewport
                p.screenshot(path=str(a.out/f'full-short-{width}.png'))
                # The active mode text/background have an accessible contrast.
                colors=full.evaluate("e=>[getComputedStyle(e).color,getComputedStyle(e).backgroundColor]")
                inactive=fit.evaluate("e=>[getComputedStyle(e).color,getComputedStyle(e).backgroundColor]")
                assert colors[1]!=inactive[1],(colors,inactive)
                def lum(color):
                    n=[int(i) for i in color.split('(')[1].split(')')[0].split(',')[:3]]
                    v=[(x/255/12.92 if x/255<=.04045 else ((x/255+.055)/1.055)**2.4) for x in n];return sum(x*y for x,y in zip(v,(.2126,.7152,.0722)))
                contrast=(max(map(lum,colors))+.05)/(min(map(lum,colors))+.05);assert contrast>=4.5,colors
                fit.tap();expect(fit).to_have_attribute('aria-pressed','true')
                p.wait_for_function("args=>{const [active,idle]=args,b=document.querySelectorAll('.moot-png-modes button');return getComputedStyle(b[0]).backgroundColor===active&&getComputedStyle(b[1]).backgroundColor===idle}",arg=[colors[1],inactive[1]],timeout=3000)
                full.tap();expect(full).to_have_attribute('aria-pressed','true')
                p.wait_for_function("args=>{const [active,idle]=args,b=document.querySelectorAll('.moot-png-modes button');return getComputedStyle(b[1]).backgroundColor===active&&getComputedStyle(b[0]).backgroundColor===idle}",arg=[colors[1],inactive[1]],timeout=3000)
                p.screenshot(path=str(a.out/f'distinct-short-{width}.png'))
                p.set_viewport_size({'width':width,'height':820});fit.tap();full.tap()
                # Real single-finger native pans reach bottom/right native
                # details. No JS scroll assignment is used for this witness.
                cdp=ctx.new_cdp_session(p)
                def pan(axis):
                    r=host.bounding_box()
                    if axis=='x':x0=r['x']+r['width']-22;x1=r['x']+20;y0=y1=r['y']+r['height']/2
                    else:y0=r['y']+r['height']-22;y1=r['y']+20;x0=x1=r['x']+r['width']/2
                    cdp.send('Input.dispatchTouchEvent',{'type':'touchStart','touchPoints':[{'x':x0,'y':y0}]})
                    for j in range(1,9):
                        cdp.send('Input.dispatchTouchEvent',{'type':'touchMove','touchPoints':[{'x':x0+(x1-x0)*j/8,'y':y0+(y1-y0)*j/8}]});p.wait_for_timeout(18)
                    cdp.send('Input.dispatchTouchEvent',{'type':'touchEnd','touchPoints':[]});p.wait_for_timeout(100)
                def scroll():return host.evaluate('(e)=>({x:e.scrollLeft,y:e.scrollTop,mx:e.scrollWidth-e.clientWidth,my:e.scrollHeight-e.clientHeight})')
                for axis in ('x','y'):
                    old=scroll();previous=old[axis]
                    for _ in range(12):
                        pan(axis);cur=scroll()
                        if cur[axis]>=cur['m'+axis]-2:break
                        assert cur[axis]>previous,(axis,previous,cur);previous=cur[axis]
                    assert scroll()[axis]>=scroll()['m'+axis]-2,(axis,scroll())
                detail=img.evaluate("(e)=>{const r=e.getBoundingClientRect(),v=e.parentElement.getBoundingClientRect();return {inside:r.left+988>=v.left&&r.left+1150<=v.right&&r.top+1680>=v.top&&r.top+1742<=v.bottom,scale:r.width/e.naturalWidth}}");assert detail['inside'] and detail['scale']==1
                p.screenshot(path=str(a.out/f'full-detail-{width}.png'))
                assert len(previews)==1 and not payloads
                fit.tap();assert scroll()['x']==scroll()['y']==0;expect(fit).to_have_attribute('aria-pressed','true')
                p.evaluate("window.fixtureImage=document.querySelector('#moot-file-preview-content img')")
                d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden();assert p.evaluate("window.fixtureImage.getAttribute('src')===null")
                open_image();assert len(previews)==2;full.tap()
                check('actual one-request PNG Fit/Full size, exact bytes, native keyboard/pan detail, short complete controls and contrast, close/reopen reset',width=width,contrast=contrast,active_background=colors[1],inactive_background=inactive[1],geometry=geometry,viewport=viewport)
                d.get_by_role('button',name='Close',exact=True).tap()
                # Existing escaped text and JPEG download-only stay separate.
                row(text['id']).get_by_role('button',name='Preview Literal note.txt').tap();expect(host.locator('pre')).to_have_text('Literal <script>window.unsafe=true</script>')
                assert not p.evaluate('Boolean(window.unsafe)') and not host.locator('script').count() and not d.get_by_role('button',name='Full size',exact=True).count()
                d.get_by_role('button',name='Close',exact=True).tap()
                assert not row(jpeg['id']).get_by_role('button',name='Preview Download-only.jpg').count()
                with p.expect_download() as dl:row(jpeg['id']).get_by_role('button',name='Download Download-only.jpg').tap()
                assert Path(dl.value.path()).read_bytes()==b'\xff\xd8\xff\xe0synthetic opaque JPEG-like fixture\xff\xd9'
                # Existing local chosen file behavior remains scoped and no
                # new upload occurs before ordinary Send.
                with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
                fc.value.set_files({'name':'Local.png','mimeType':'image/png','buffer':original})
                draft=p.locator('#moot-file-draft');expect(draft).to_contain_text('Local.png');p.locator('#moot-compose-text').fill('Local caption')
                with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
                fc.value.set_files({'name':'Large.png','mimeType':'image/png','buffer':large})
                expect(p.locator('#moot-thread-status')).to_contain_text('512 KiB');expect(draft).to_contain_text('Local.png');expect(p.locator('#moot-compose-text')).to_have_value('Local caption');assert not uploads
                p.get_by_role('dialog',name='Smaller picture copy').get_by_role('button',name='Close').tap()
                check('escaped text preview, JPEG download-only exact bytes and existing unsent photo/size behavior unchanged',width=width)
                open_image();full.tap();p.evaluate("window.fixtureImage=document.querySelector('#moot-file-preview-content img')")
                before=len(previews)
                s.owner_api('DELETE','/chat-groups/'+group+'/members/'+reader['member']['id'])
                expect(d).to_be_hidden(timeout=30000);assert p.evaluate("window.fixtureImage.getAttribute('src')===null")
                status,raw=s.request('GET',f"/api/v1/chat-attachments/{msg['id']}/preview?"+urlencode({'room':s.owner['room_code'],'conversation':group}),key=reader['api_key']);assert status==404
                assert len(previews)==before and not errors and not outside
                check('live group removal closes full-size preview, clears decoded source and denies original endpoint',width=width)
                ctx.close()
            b.close()
        finally:s.stop()
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
