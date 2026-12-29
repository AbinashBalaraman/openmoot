#!/usr/bin/env python3
"""Public standalone exact creator rename CAS, real group/channel information."""
import argparse,json,tempfile
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
    a.out.mkdir(parents=True,exist_ok=True)
    def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
    with tempfile.TemporaryDirectory(prefix='standalone-group-name-') as tmp,sync_playwright() as pw:
        s=Installation(a.binary,tmp);s.start()
        try:
            b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
            owner=b.new_page(viewport={'width':390,'height':844},has_touch=True,is_mobile=True)
            owner.goto(s.origin+'/',wait_until='commit')
            owner.get_by_label('Workspace name').fill('Synthetic group workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click()
            expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
            oid=s.owner_api('GET','/state')['viewer']['id']
            def person(name):
                inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
            def req(who,method,path,body=None,**query):
                st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
            def group_info(who,id):
                st,r=req(who,'GET','/chat-groups/'+id);assert st==200;return r['group']
            def history(who,id):
                st,r=req(who,'GET','/messages',conversation=id,limit=200);assert st==200;return r['messages']
            for width,scheme in ((320,'dark'),(390,'light')):
                creator=person('Actual creator '+str(width));reader=person('Regular member '+str(width));outsider=person('Later member '+str(width))
                cid=creator['member']['id'];rid=reader['member']['id'];new_id=outsider['member']['id']
                def create(kind,title):
                    st,r=req(creator,'POST','/chat-groups',{'kind':kind,'title':title,'member_ids':[oid,rid]});assert st==200;return r['group']['id']
                group=create('group','Project '+str(width));channel=create('channel','News '+str(width))
                def message(conv,text,key):
                    st,r=req(creator,'POST','/messages',{'conversation':conv,'text':text,'client_message_id':key});assert st==200;return r['message']
                source=message(group,'Original retained group message','group-old-'+str(width));channel_old=message(channel,'Original retained announcement','channel-old-'+str(width))
                members0=group_info(creator,group)['member_ids'];channel_members=group_info(creator,channel)['member_ids']
                patch=lambda who,id,expected,title:req(who,'PATCH','/chat-groups/'+id,{'expected_title':expected,'title':title})[0]
                for who in (s.owner,reader):assert patch(who,group,'Project '+str(width),'Not authorized')==403
                assert patch(outsider,group,'Project '+str(width),'Not authorized')==404
                assert patch(creator,group,' Project '+str(width),'Whitespace mismatch')==409
                assert patch(creator,group,'Project '+str(width),'Invalid\nname')==400
                st,_=req(creator,'PATCH','/chat-groups/'+group,{'expected_title':'Project '+str(width),'title':'Bad fields','creator_id':oid});assert st==400
                assert group_info(creator,group)['title']=='Project '+str(width)
                assert req(reader,'POST','/messages',{'conversation':channel,'text':'Not publisher','client_message_id':'channel-denied-'+str(width)})[0]==403
                ctx=b.new_context(viewport={'width':width,'height':820},has_touch=True,is_mobile=True,service_workers='block',color_scheme=scheme)
                p=ctx.new_page();p.set_default_timeout(25000);patches=[];reads=[];writes=[];outside=[];errors=[]
                def observe(r):
                    u=urlsplit(r.url)
                    if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
                    if r.method=='PATCH' and '/api/v1/chat-groups/' in u.path:patches.append((u.path,r.post_data_json))
                    if r.method=='GET' and '/api/v1/chat-groups/' in u.path:reads.append(u.path)
                    if r.method=='POST' and u.path in ('/api/v1/messages','/api/v1/dm','/api/v1/chat-attachments'):writes.append(u.path)
                p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
                def login(key):
                    expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(key);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
                p.goto(s.origin+'/',wait_until='commit');login(creator['api_key'])
                title=p.locator('#moot-thread-title');field=p.locator('#moot-compose-text');quote=p.locator('#moot-reply')
                def open_thread(id,name):
                    p.locator('button[data-conversation="'+id+'"]').click();expect(title).to_have_text(name)
                def details(name):
                    p.locator('#moot-thread-info').tap();dlg=p.get_by_role('dialog',name=name,exact=True);expect(dlg).to_be_visible();return dlg
                def close(dlg):dlg.get_by_role('button',name='Close',exact=True).tap()
                def old_draft():
                    expect(field).to_have_value('Existing group draft '+str(width));expect(quote).to_contain_text(source['text'])
                open_thread(group,'Project '+str(width))
                row=p.locator('[data-msg-id="'+str(source['id'])+'"]');row.locator('.msg-text').tap();row.locator('.moot-message-menu').get_by_role('button',name='Reply',exact=True).tap();field.fill('Existing group draft '+str(width))
                info=details('Project '+str(width));expect(info).to_contain_text('New members can read retained history');expect(info).to_contain_text('All members can send messages');expect(info.get_by_text('Creator',exact=True)).to_be_visible();expect(info.get_by_text('Member',exact=True).first).to_be_visible()
                rename=info.get_by_role('button',name='Rename group',exact=True)
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100);r=rename.bounding_box();assert r and r['height']>=44 and r['width']>=44 and r['y']>=0 and r['y']+r['height']<=330,r
                assert rename.evaluate("(e)=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return e===h||e.contains(h)})}")
                p.screenshot(path=str(a.out/f'group-details-{width}.png'));p.set_viewport_size({'width':width,'height':820})
                rename.tap();dlg=p.get_by_role('dialog',name='Rename group');inp=dlg.get_by_label('New name (1–80 characters)');save=dlg.get_by_role('button',name='Save name');check=dlg.get_by_role('button',name='Check current name');status=dlg.locator('#moot-rename-status')
                expect(inp).to_have_value('Project '+str(width));expect(inp).to_be_enabled();expect(save).to_be_disabled()
                # Meaningful stale edit: same actual creator changes title from
                # another authorized request after current name was read.
                expected='Project '+str(width);concurrent='Concurrent '+str(width);desired='Reviewed '+str(width)+' 🌿'
                inp.fill(desired);expect(save).to_be_enabled()
                assert patch(creator,group,expected,concurrent)==200
                if width==390:expect(title).to_have_text(concurrent,timeout=30000)
                save.tap();expect(check).to_be_visible();expect(save).to_be_disabled();assert group_info(creator,group)['title']==concurrent
                count=len(patches);check.tap();expect(dlg.locator('#moot-rename-current')).to_have_text('Current name: '+concurrent);expect(inp).to_have_value(desired);expect(save).to_be_enabled();assert len(patches)==count
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100);rect=save.bounding_box();assert rect and rect['height']>=44 and rect['width']>=44 and 0<=rect['y'] and rect['y']+rect['height']<=330,rect
                assert save.evaluate("(e)=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return e===h||e.contains(h)})}")
                p.screenshot(path=str(a.out/f'rename-group-{width}.png'));p.set_viewport_size({'width':width,'height':820})
                save.tap();expect(status).to_have_text('Name saved.');expect(title).to_have_text(desired);assert patches[-1][1]=={'expected_title':concurrent,'title':desired}
                close(dlg);old_draft();expect(row).to_be_visible();assert history(creator,group)[0]['id']==source['id'] and len(history(creator,group))==1 and group_info(creator,group)['member_ids']==members0
                report('actual creator-only group rename and stale-title CAS, GET-only review before deliberate save, exact current title, same message/membership/draft/reply',width=width,geometry=[r,rect])
                # Real successful delayed response must not restore an older
                # known title. Test delayed writer receipt on 320 and delayed
                # initial current-name read on 390, never fake responses.
                if width==320:
                    info=details(desired);info.get_by_role('button',name='Rename group',exact=True).tap()
                    dlg=p.get_by_role('dialog',name='Rename group');inp=dlg.get_by_label('New name (1–80 characters)');save=dlg.get_by_role('button',name='Save name');status=dlg.locator('#moot-rename-status')
                    expect(inp).to_have_value(desired);expect(inp).to_be_enabled()
                    held=[]
                    def hold_patch(route):
                        if route.request.method=='PATCH' and not held:
                            res=route.fetch();assert res.status==200;held.append((route,res))
                        else:route.continue_()
                    p.route('**/api/v1/chat-groups/'+group+'?*',hold_patch)
                    transient='First accepted 320';newest='Later current 320';inp.fill(transient);save.tap()
                    for _ in range(100):
                        if held:break
                        p.wait_for_timeout(20)
                    assert len(held)==1 and group_info(creator,group)['title']==transient
                    assert patch(creator,group,transient,newest)==200
                    expect(title).to_have_text(newest,timeout=30000);count=len(patches)
                    r0,res=held[0];r0.fulfill(response=res)
                    expect(status).to_contain_text('Your rename was accepted, but the current name is different');expect(title).to_have_text(newest)
                    assert len(patches)==count and group_info(creator,group)['title']==newest
                    p.unroute('**/api/v1/chat-groups/'+group+'?*',hold_patch);close(dlg);old_draft()
                    report('actual delayed successful rename response superseded by later creator write; only GET refresh, no stale title or retry',width=width)
                else:
                    held=[]
                    def hold_get(route):
                        if route.request.method=='GET' and not held:
                            res=route.fetch();assert res.status==200;held.append((route,res))
                        else:route.continue_()
                    p.route('**/api/v1/chat-groups/'+group+'?*',hold_get)
                    info=details(desired);info.get_by_role('button',name='Rename group',exact=True).tap()
                    dlg=p.get_by_role('dialog',name='Rename group');inp=dlg.get_by_label('New name (1–80 characters)');save=dlg.get_by_role('button',name='Save name');check=dlg.get_by_role('button',name='Check current name');status=dlg.locator('#moot-rename-status')
                    for _ in range(100):
                        if held:break
                        p.wait_for_timeout(20)
                    assert len(held)==1
                    newest='Later current 390';assert patch(creator,group,desired,newest)==200
                    expect(title).to_have_text(newest,timeout=30000);count=len(patches)
                    r0,res=held[0];r0.fulfill(response=res)
                    expect(status).to_contain_text('changed while checking');expect(title).to_have_text(newest);expect(save).to_be_disabled()
                    check.tap();expect(inp).to_have_value(newest);expect(save).to_be_disabled();assert len(patches)==count
                    p.unroute('**/api/v1/chat-groups/'+group+'?*',hold_get);close(dlg);old_draft()
                    report('actual delayed authorized current-name GET did not overwrite later-known title; explicit fresh GET, no write',width=width)
                p.get_by_role('button',name='Back to Chats').tap();open_thread(channel,'News '+str(width))
                expect(p.locator('#moot-thread-scope')).to_have_text('Channel · 2 subscribers')
                info=details('News '+str(width));expect(info).to_contain_text('Only the creator can post');expect(info).to_contain_text('New members can read retained history');expect(info.get_by_text('Creator',exact=True)).to_be_visible();expect(info.get_by_text('Subscriber',exact=True).first).to_be_visible()
                info.get_by_role('button',name='Rename channel',exact=True).tap()
                dlg=p.get_by_role('dialog',name='Rename channel');inp=dlg.get_by_label('New name (1–80 characters)');save=dlg.get_by_role('button',name='Save name');check=dlg.get_by_role('button',name='Check current name');status=dlg.locator('#moot-rename-status')
                expect(inp).to_have_value('News '+str(width));expect(inp).to_be_enabled()
                # Real native write commits, browser loses acknowledgement.
                lost=[]
                def intercept(route):
                    if route.request.method=='PATCH' and not lost:
                        res=route.fetch();assert res.status==200;lost.append(res.json()['group']['title']);route.abort('failed')
                    else:route.continue_()
                p.route('**/api/v1/chat-groups/'+channel+'?*',intercept)
                channel_name='Announcements '+str(width);inp.fill(channel_name);save.tap();expect(status).to_contain_text('Save not confirmed');expect(save).to_be_disabled();expect(check).to_be_visible()
                assert lost==[channel_name] and group_info(creator,channel)['title']==channel_name
                writes_before=len(patches);read_before=len(reads)
                check.tap();expect(status).to_contain_text('Current name matches your requested name');expect(title).to_have_text(channel_name);expect(save).to_be_disabled();assert len(patches)==writes_before and len(reads)>read_before
                p.unroute('**/api/v1/chat-groups/'+channel+'?*',intercept)
                close(dlg);assert group_info(creator,channel)['member_ids']==channel_members and history(creator,channel)[0]['id']==channel_old['id']
                # Actual new member can read retained messages after explicit
                # ordinary creator add operation; outsiders had no access.
                assert req(outsider,'GET','/messages',conversation=channel)[0]==404
                st,_=req(creator,'POST','/chat-groups/'+channel+'/members',{'member_ids':[new_id]});assert st==200
                assert history(outsider,channel)[0]['id']==channel_old['id']
                report('actual channel subscriber roles and creator-only name, genuine commit/lost ACK check current GET only, retained history after later subscriber added',width=width)
                # Actual room owner is subscriber, not group/channel creator.
                p.get_by_role('button',name='Back to Chats').tap();p.get_by_role('button',name='Switch workspace',exact=True).tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap()
                login(s.owner['api_key']);open_thread(channel,channel_name);info=details(channel_name)
                assert not info.get_by_role('button',name='Rename channel').count();expect(info.get_by_text('Subscriber',exact=True).first).to_be_visible();close(info)
                # The actual creator leaves workspace by ordinary owner removal.
                s.owner_api('DELETE','/members/'+cid)
                expect(field).to_have_attribute('placeholder','This conversation is read-only',timeout=30000)
                info=details(channel_name);expect(info).to_contain_text('Read-only: the creator is no longer in this workspace');assert not info.get_by_role('button',name='Rename channel').count() and not info.get_by_text('Creator',exact=True).count()
                assert patch(s.owner,channel,channel_name,'No override')==403
                assert group_info(s.owner,channel)['creator_id'] is None and history(s.owner,channel)[0]['id']==channel_old['id']
                assert not writes and not outside and not errors
                report('actual owner has no creator override; creator-gone channel stays named, explicitly read-only, retained messages intact',width=width)
                ctx.close()
            b.close()
        finally:s.stop()
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
