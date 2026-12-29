#!/usr/bin/env python3
"""Public standalone ordinary named private reply, no cross-conversation copy."""
import argparse,base64,json,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
    a.out.mkdir(parents=True,exist_ok=True)
    def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
    with tempfile.TemporaryDirectory(prefix='standalone-private-reply-') as tmp,sync_playwright() as pw:
        s=Installation(a.binary,tmp);s.start()
        try:
            b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
            owner=b.new_page(viewport={'width':390,'height':844},has_touch=True,is_mobile=True)
            owner.goto(s.origin+'/',wait_until='commit')
            owner.get_by_label('Workspace name').fill('Synthetic private reply workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click()
            expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
            s.owner=json.loads((s.data/'owner-access.json').read_text())
            def person(name,kind="human"):
                invite=s.invite(name,kind=kind);status,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':invite['join_path'].split('#')[1]});assert status==200;return json.loads(raw)
            def req(who,method,path,body=None,**query):
                status,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key'])
                return status,json.loads(raw)
            def message(who,conv,text,cid):
                status,r=req(who,'POST','/messages',{'conversation':conv,'text':text,'client_message_id':cid});assert status==200,(status,r.get('error'));return r['message']
            for width,scheme in ((320,'dark'),(390,'light')):
                reader=person('Reader '+str(width));sender=person('Target '+str(width),'human' if width==320 else 'agent');bystander=person('Bystander '+str(width))
                rid,aid,bid=[x['member']['id'] for x in (reader,sender,bystander)]
                dm='dm:'+'|'.join(sorted([rid,aid]));other_dm='dm:'+'|'.join(sorted([rid,bid]))
                group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Project '+str(width),'member_ids':[rid,aid,bid]})['group']['id']
                channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Channel '+str(width),'member_ids':[rid,aid]})['group']['id']
                source=message(sender,group,'Confidential group-only source '+str(width),'source-'+str(width))
                own=message(reader,group,'My group message '+str(width),'own-'+str(width))
                older_dm=message(sender,dm,'Earlier private message '+str(width),'older-dm-'+str(width))
                for i in range(65):
                    message(s.owner,group,'Later group message '+str(i),f'g-{width}-{i}')
                    message(sender,dm,'Later DM message '+str(i),f'd-{width}-{i}')
                stale=message(sender,group,'Editable group source','edit-'+str(width))
                removed=message(sender,group,'Deleted group source','remove-'+str(width))
                revoked=message(sender,group,'Sender membership will change','revoke-'+str(width))
                surviving=message(bystander,group,'Viewer membership will change','viewer-revoked-'+str(width))
                st,r=req(sender,'POST','/chat-attachments',{'conversation':group,'name':'Group private file.txt','data_base64':base64.b64encode(b'group-only blob').decode(),'client_message_id':'file-'+str(width),'text':'Group-only attachment caption'});assert st==200;file=r['message']
                ch=message(s.owner,channel,'Read-only notice','channel-'+str(width))
                # Explicit fixture read cursors keep ordinary latest windows,
                # so prior reading offsets truly sit beyond the latest page.
                for conv in (group,dm):
                    st,r=req(reader,'GET','/messages',conversation=conv,limit=1);assert st==200
                    st,_=req(reader,'POST','/conversations/read',{'conversation':conv,'through_id':r['messages'][-1]['id']});assert st==200
                ctx=b.new_context(viewport={'width':width,'height':820},has_touch=True,is_mobile=True,service_workers='block',color_scheme=scheme)
                p=ctx.new_page();p.set_default_timeout(25000);writes=[];payloads=[];outside=[];errors=[]
                def observe(r):
                    u=urlsplit(r.url)
                    if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
                    if u.path.endswith(('/preview','/download')):payloads.append(u.path)
                    if r.method=='POST' and u.path in ('/api/v1/messages','/api/v1/dm','/api/v1/chat-attachments'):writes.append((u.path,r.post_data_json))
                p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
                p.goto(s.origin+'/',wait_until='commit')
                expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
                title=p.locator('#moot-thread-title');field=p.locator('#moot-compose-text');log=p.locator('.moot-log')
                def row(mid):return p.locator('[data-msg-id="'+str(mid)+'"]')
                def open_thread(conv,title_text):
                    p.locator('button[data-conversation="'+conv+'"]').click();expect(title).to_have_text(title_text)
                    p.wait_for_function("()=>document.querySelectorAll('.moot-log [data-msg-id]').length>0")
                def old(mid):
                    assert not row(mid).count()
                    p.get_by_role('button',name='Load earlier messages').tap();expect(row(mid)).to_be_visible()
                    row(mid).scroll_into_view_if_needed()
                def position():
                    return log.evaluate("""e=>{const top=e.getBoundingClientRect().top,a=[...e.querySelectorAll('[data-msg-id]')].find(x=>x.getBoundingClientRect().bottom>top);return [a.dataset.msgId,a.getBoundingClientRect().top-top]}""")
                def check_position(previous):
                    p.wait_for_function("""a=>{const l=document.querySelector('.moot-log'),r=l.querySelector('[data-msg-id="'+a[0]+'"]');return r&&Math.abs(r.getBoundingClientRect().top-l.getBoundingClientRect().top-a[1])<=3}""",arg=previous)
                def menu(mid):
                    r=row(mid);expect(r).to_be_visible()
                    m=r.locator('.moot-message-menu');
                    if m.get_attribute('open') is None:r.locator('.msg-text').tap()
                    expect(m).to_have_attribute('open','');return m
                dlg=p.get_by_role('dialog',name='Reply privately');go=dlg.get_by_role('button',name='Open direct chat');close=dlg.get_by_role('button',name='Close',exact=True)
                def reply(mid):
                    m=menu(mid);m.get_by_role('button',name='Reply privately',exact=True).tap();expect(dlg).to_be_visible()
                open_thread(dm,'Target '+str(width));old(older_dm['id']);m=menu(older_dm['id']);assert not m.get_by_role('button',name='Reply privately').count();m.locator(':scope > summary').tap();field.fill('Prior private draft '+str(width))
                # Existing private draft and its older reading position.
                dm_pos=position()
                p.get_by_role('button',name='Back to Chats').tap()
                open_thread(group,'Project '+str(width));old(source['id']);field.fill('Prior group draft '+str(width))
                row(source['id']).scroll_into_view_if_needed()
                # Self does not get the action; opening group peer is explicit.
                m=menu(own['id']);assert not m.get_by_role('button',name='Reply privately').count();m.locator(':scope > summary').tap()
                row(source['id']).scroll_into_view_if_needed()
                reply(source['id']);expect(dlg).to_contain_text('Target '+str(width));expect(dlg).to_contain_text('Nothing from the group message is copied or sent')
                assert not dlg.get_by_text(source['text']).count() and not writes and not payloads
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100);rects=[]
                for ctrl in (close,go):
                    r=ctrl.bounding_box();assert r and r['height']>=44 and r['width']>=44 and 0<=r['y'] and r['y']+r['height']<=330,r
                    assert ctrl.evaluate("(e)=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return e===h||e.contains(h)})}")
                    rects.append(r)
                p.screenshot(path=str(a.out/f'private-reply-{width}.png'));p.set_viewport_size({'width':width,'height':820})
                group_pos=position()
                close.tap();expect(title).to_have_text('Project '+str(width));expect(field).to_have_value('Prior group draft '+str(width));assert not writes
                row(source['id']).scroll_into_view_if_needed();reply(source['id']);group_pos=position();go.tap()
                expect(dlg).to_be_hidden();expect(title).to_have_text('Target '+str(width));expect(field).to_have_value('Prior private draft '+str(width));check_position(dm_pos)
                expect(p.locator('#moot-file-draft')).to_be_hidden();expect(p.locator('#moot-reply')).to_be_hidden();assert not writes and not payloads
                # Explicit own text, no group quote/reference/attachment.
                field.fill('Only my private answer '+str(width))
                with p.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/dm') as rr:p.get_by_role('button',name='Send',exact=True).tap()
                assert rr.value.status==200;answer=rr.value.json()['message'];assert answer['conversation']==dm and answer['text']=='Only my private answer '+str(width) and answer['reply_to'] is None
                assert len(writes)==1 and writes[0][0]=='/api/v1/dm' and writes[0][1]['peer_id']==aid and not writes[0][1].get('reply_to')
                p.get_by_role('button',name='Back to group',exact=True).tap();expect(title).to_have_text('Project '+str(width));expect(field).to_have_value('Prior group draft '+str(width));check_position(group_pos)
                st,r=req(bystander,'GET','/messages/'+str(answer['id']));assert st in (403,404)
                report('named group-to-DM confirmation and ordinary exact private send, both historical reading offsets and drafts restored, no implicit copy/send',width=width,group_anchor=group_pos,dm_anchor=dm_pos,geometry=rects)
                # Channel lacks the action; direct source also lacks it.
                p.get_by_role('button',name='Back to Chats').tap();open_thread(channel,'Channel '+str(width));m=menu(ch['id']);assert not m.get_by_role('button',name='Reply privately').count();m.locator(':scope > summary').tap()
                p.get_by_role('button',name='Back to Chats').tap();open_thread(group,'Project '+str(width))
                # Explicit latest load before current stale-source actions.
                jump=p.get_by_role('button',name='Jump to latest',exact=True)
                if jump.is_visible():jump.tap()
                expect(row(file['id'])).to_be_visible()
                reply(file['id']);expect(dlg).to_contain_text('Target '+str(width));assert not dlg.get_by_text('Group private file.txt').count();go.tap()
                expect(dlg).to_be_hidden();expect(title).to_have_text('Target '+str(width));expect(field).to_have_value('')
                expect(p.locator('#moot-file-draft')).to_be_hidden();expect(p.locator('#moot-reply')).to_be_hidden();assert len(writes)==1 and not payloads
                p.get_by_role('button',name='Back to group',exact=True).tap();expect(title).to_have_text('Project '+str(width));expect(field).to_have_value('Prior group draft '+str(width))
                # Source is edited after modal opens: local or native check refuses.
                reply(stale['id']);st,_=req(sender,'PATCH','/messages/'+str(stale['id']),{'text':'Edited after private reply opened'});assert st==200
                go.tap();expect(dlg.locator('#moot-private-reply-status')).to_contain_text('changed');expect(title).to_have_text('Project '+str(width));close.tap()
                reply(removed['id']);st,_=req(sender,'DELETE','/messages/'+str(removed['id']));assert st==200
                go.tap();expect(dlg.locator('#moot-private-reply-status')).to_contain_text('changed');close.tap()
                reply(revoked['id']);s.owner_api('DELETE','/chat-groups/'+group+'/members/'+aid)
                go.tap();expect(dlg.locator('#moot-private-reply-status')).to_contain_text('changed');close.tap()
                reply(surviving['id']);s.owner_api('DELETE','/chat-groups/'+group+'/members/'+rid)
                expect(dlg).to_be_hidden(timeout=30000)
                assert len(writes)==1 and not payloads and not outside and not errors
                report('self/direct/channel absent, actual attachment private navigation carries no file/quote/text, edited/deleted/source-sender revoke refused, viewer revoke closes pending action',width=width)
                ctx.close()
            b.close()
        finally:s.stop()
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
