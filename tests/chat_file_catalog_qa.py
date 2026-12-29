#!/usr/bin/env python3
"""Public standalone current-conversation file catalogue, native scope and ordinary browser."""
import argparse,base64,json,tempfile
from pathlib import Path
from urllib.parse import urlsplit,urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation
from received_png_viewer_qa import drawing

def main(a):
    a.out.mkdir(parents=True,exist_ok=True);original=drawing()
    def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
    with tempfile.TemporaryDirectory(prefix='standalone-chat-file-catalog-') as tmp,sync_playwright() as pw:
        s=Installation(a.binary,tmp);s.start()
        try:
            b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
            owner=b.new_page(viewport={'width':390,'height':844},has_touch=True,is_mobile=True)
            owner.goto(s.origin+'/',wait_until='commit')
            owner.get_by_label('Workspace name').fill('Synthetic files workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click()
            expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
            s.owner=json.loads((s.data/'owner-access.json').read_text())
            def person(name):
                invite=s.invite(name);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':invite['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
            readers=[person('Reader 320'),person('Reader 390')];other=person('Other contact')
            group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Shared drawings','member_ids':[p['member']['id'] for p in readers]})['group']['id']
            private=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Private decoy','member_ids':[other['member']['id']]})['group']['id']
            channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Read-only channel','member_ids':[readers[1]['member']['id']]})['group']['id']
            owner_id=s.owner_api('GET','/state')['viewer']['id']
            dm='dm:'+'|'.join(sorted([owner_id,other['member']['id']]))
            def send(conv,name,blob,cid):
                return s.owner_api('POST','/chat-attachments',{'conversation':conv,'name':name,'data_base64':base64.b64encode(blob).decode(),'client_message_id':cid,'text':'Synthetic caption'})['message']
            # Fresh old-schema installation: read-only catalogue starts empty.
            st,raw=s.request('GET','/api/v1/chat-attachments?'+urlencode({'room':s.owner['room_code'],'conversation':group}),key=readers[0]['api_key'])
            assert st==200 and json.loads(raw)=={'conversation':group,'attachments':[],'next_before':None}
            ids=[]
            for i in range(25):
                name=f'Drawing {i:02}.png' if i==0 else f'File {i:02}.txt'
                ids.append(send(group,name,original if i==0 else f'Literal fixture {i}'.encode(),f'public-file-{i}')['id'])
            send(private,'Private decoy.txt',b'private','private-decoy');send(dm,'DM decoy.txt',b'dm','dm-decoy');send('room','Room shared.txt',b'room','room-file');send(channel,'Channel shared.txt',b'channel','channel-file')
            for i in range(65):s.owner_api('POST','/messages',{'conversation':group,'text':'Later message '+str(i),'client_message_id':'later-'+str(i)})
            def catalog(who,conv,**params):
                st,raw=s.request('GET','/api/v1/chat-attachments?'+urlencode({'room':s.owner['room_code'],'conversation':conv,**params}),key=who['api_key'])
                return st,json.loads(raw)
            p1=catalog(readers[0],group)[1];assert [r['id'] for r in p1['attachments']]==ids[::-1][:20] and p1['next_before']==ids[5]
            assert all(set(r)=={'id','kind','conversation','author','created_at','attachment'} and set(r['attachment'])=={'message_id','name','size','preview_kind'} for r in p1['attachments'])
            p2=catalog(readers[0],group,before=ids[5])[1];assert [r['id'] for r in p2['attachments']]==ids[:5][::-1] and p2['next_before'] is None
            for conv in (private,dm,channel,''):assert catalog(readers[0],conv)[0]==404
            assert catalog(readers[0],group,limit=21)[0]==400 and catalog(readers[0],group,before=0)[0]==400
            assert catalog(readers[0],'room')[1]['attachments'][0]['attachment']['name']=='Room shared.txt'
            assert catalog(readers[1],channel)[1]['attachments'][0]['attachment']['name']=='Channel shared.txt'
            assert catalog(other,dm)[1]['attachments'][0]['attachment']['name']=='DM decoy.txt'
            report('native exact private/group/room/channel/DM scope and stable bounded metadata-only pages, invalid bounds refused')
            for width,scheme,reader in ((320,'dark',readers[0]),(390,'light',readers[1])):
                # Set the fixture reader's deliberate previous read position so
                # the normal latest page hides the first shared file.
                st,raw=s.request('GET','/api/v1/messages?'+urlencode({'room':s.owner['room_code'],'conversation':group,'limit':1}),key=reader['api_key'])
                assert st==200;tail=json.loads(raw)['messages'][-1]['id']
                st,_=s.request('POST','/api/v1/conversations/read?'+urlencode({'room':s.owner['room_code']}),{'conversation':group,'through_id':tail},reader['api_key']);assert st==200
                ctx=b.new_context(viewport={'width':width,'height':820},has_touch=True,is_mobile=True,service_workers='block',color_scheme=scheme,accept_downloads=True)
                p=ctx.new_page();p.set_default_timeout(25000);catalog_reads=[];payloads=[];writes=[];outside=[];errors=[]
                def observe(r):
                    u=urlsplit(r.url)
                    if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
                    if r.method=='GET' and u.path=='/api/v1/chat-attachments':catalog_reads.append(u.query)
                    if u.path.endswith(('/preview','/download')):payloads.append(u.path)
                    if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append(u.path)
                p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
                def login(key):
                    expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(key);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
                p.goto(s.origin+'/',wait_until='commit');login(reader['api_key'])
                p.locator('button[data-conversation="'+group+'"]').click();expect(p.locator('#moot-thread-title')).to_have_text('Shared drawings')
                p.wait_for_function("()=>document.querySelectorAll('.moot-log [data-msg-id]').length>0");assert not p.locator('[data-msg-id="'+str(ids[0])+'"]').count()
                caption=p.locator('#moot-compose-text');caption.fill('Local unsent draft');writes.clear()
                p.locator('#moot-thread-info').tap();p.get_by_role('button',name='Photos & files',exact=True).tap()
                dlg=p.get_by_role('dialog',name='Photos & files · Shared drawings');rows=dlg.locator('#moot-catalog-results li');expect(rows).to_have_count(20)
                assert len(catalog_reads)==1 and not payloads and not writes;expect(dlg).to_contain_text('File 24.txt');assert not dlg.get_by_text('Private decoy.txt').count()
                older=dlg.get_by_role('button',name='Older files');newer=dlg.get_by_role('button',name='Newer files');close=dlg.get_by_role('button',name='Close',exact=True)
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100);rects=[]
                for ctr in (close,older,rows.first.locator('button')):
                    r=ctr.bounding_box();assert r and r['height']>=44 and r['width']>=44 and 0<=r['y'] and r['y']+r['height']<=330,r
                    assert ctr.evaluate("(e)=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return e===h||e.contains(h)})}")
                    rects.append(r)
                p.screenshot(path=str(a.out/f'catalog-short-{width}.png'));p.set_viewport_size({'width':width,'height':820})
                older.tap();expect(rows).to_have_count(5);expect(newer).to_be_visible();expect(older).to_be_hidden();assert len(catalog_reads)==2
                newer.tap();expect(rows).to_have_count(20);older.tap();expect(rows).to_have_count(5)
                expect(dlg.get_by_role('button',name='Open message for Drawing 00.png')).to_be_visible()
                # New unread message while catalog is open: no catalog or
                # explicit historical jump should acknowledge this new row.
                s.owner_api('POST','/messages',{'conversation':group,'text':'Fresh unread '+str(width),'client_message_id':'fresh-'+str(width)})
                dlg.get_by_role('button',name='Open message for Drawing 00.png').tap()
                expect(dlg).to_be_hidden();row=p.locator('[data-msg-id="'+str(ids[0])+'"]');expect(row.get_by_role('button',name='Preview Drawing 00.png')).to_be_visible()
                expect(caption).to_have_value('Local unsent draft');assert not payloads and not writes
                back=p.get_by_role('button',name='Back to files',exact=True);expect(back).to_be_visible()
                with p.expect_response(lambda r:urlsplit(r.url).path.endswith('/preview')) as preview:row.get_by_role('button',name='Preview Drawing 00.png').tap()
                assert base64.b64decode(preview.value.json()['data_base64'])==original
                p.get_by_role('dialog',name='Attachment preview').get_by_role('button',name='Close').tap()
                with p.expect_download() as dl:row.get_by_role('button',name='Download Drawing 00.png').tap()
                assert Path(dl.value.path()).read_bytes()==original
                back.tap();expect(rows).to_have_count(5);expect(dlg.get_by_role('button',name='Open message for Drawing 00.png')).to_be_focused()
                assert len(payloads)==2 and not writes
                report('actual current-chat catalogue short viewport, older/newer pages, historical exact source and Back to files, no implicit payload/read write',width=width,geometry=rects)
                # Exact membership revocation while on metadata catalogue.
                s.owner_api('DELETE','/chat-groups/'+group+'/members/'+reader['member']['id'])
                expect(dlg).to_be_hidden(timeout=30000);assert catalog(reader,group)[0]==404
                assert not p.get_by_role('button',name='Open message for Drawing 00.png').count() and not outside and not errors
                report('live membership revocation closes catalogue, scoped endpoint now404, no external requests',width=width)
                ctx.close()
            # Deleted attachments vanish in native read-only catalogue; old page
            # boundary can still resume without treating IDs as authority.
            s.owner_api('DELETE','/messages/'+str(ids[0]))
            assert all(r['id']!=ids[0] for r in catalog(s.owner,group,before=ids[5])[1]['attachments'])
            report('native tombstone omitted from older page')
            b.close()
        finally:s.stop()
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
