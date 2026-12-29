#!/usr/bin/env python3
"""Real standalone recorder, exact authorized received voice, session-only resume."""
import argparse,base64,json,random,struct,tempfile,wave
from pathlib import Path
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def fake_wav(path):
    # Original nonmusical deterministic pseudo-noise, no song or external asset.
    rng=random.Random(19);last=0;samples=[]
    for i in range(16000*12):
        last=.83*last+.17*rng.uniform(-1,1)
        samples.append(int(12000*last*(0.4+0.6*((i//1800)%5)/4)))
    with wave.open(str(path),'wb') as w:
        w.setnchannels(1);w.setsampwidth(2);w.setframerate(16000)
        w.writeframes(struct.pack('<'+'h'*len(samples),*samples))

def main(a):
    a.out.mkdir(parents=True,exist_ok=True)
    def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
    with tempfile.TemporaryDirectory(prefix='standalone-voice-resume-') as tmp,sync_playwright() as pw:
        s=Installation(a.binary,tmp);s.start()
        try:
            fake=Path(tmp)/'original-fake-microphone.wav';fake_wav(fake)
            b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1','--use-fake-ui-for-media-stream','--use-fake-device-for-media-stream','--use-file-for-fake-audio-capture='+str(fake)])
            oc=b.new_context(viewport={'width':390,'height':820},has_touch=True,is_mobile=True,permissions=['microphone']);owner=oc.new_page()
            owner.goto(s.origin+'/',wait_until='commit')
            owner.get_by_label('Workspace name').fill('Synthetic voice workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click()
            expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
            def person(name):
                inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
            for width,scheme in ((320,'dark'),(390,'light')):
                reader=person('Voice reader '+str(width));other=person('Second reader '+str(width))
                group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Voice '+str(width),'member_ids':[reader['member']['id'],other['member']['id']]})['group']['id']
                owner.reload(wait_until='commit');expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000)
                owner.locator('button[data-conversation="'+group+'"]').click();expect(owner.locator('#moot-thread-title')).to_have_text('Voice '+str(width))
                recorded_bytes={}
                def record():
                    mic=owner.get_by_role('button',name='Record voice message');expect(mic).to_be_visible();mic.tap()
                    expect(owner.locator('#moot-voice-state')).to_have_text('Recording');owner.wait_for_timeout(6500)
                    owner.get_by_role('button',name='Stop and keep recording').tap();expect(owner.locator('#moot-file-draft')).to_contain_text('Voice message')
                    with owner.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/chat-attachments') as rr:owner.get_by_role('button',name='Send',exact=True).tap()
                    assert rr.value.status==200;msg=rr.value.json()['message'];meta=msg['attachment'];assert meta['voice_note']['mime_type']=='audio/webm;codecs=opus' and 5000<meta['voice_note']['duration_ms']<=60000 and 0<meta['size']<=524288
                    recorded_bytes[msg['id']]=base64.b64decode(rr.value.request.post_data_json['data_base64']);assert len(recorded_bytes[msg['id']])==meta['size']
                    return msg
                first=record();second=record()
                ctx=b.new_context(viewport={'width':width,'height':820},has_touch=True,is_mobile=True,service_workers='block',color_scheme=scheme)
                p=ctx.new_page();p.set_default_timeout(25000);downloads=[];writes=[];outside=[];errors=[]
                def observe(r):
                    u=urlsplit(r.url)
                    if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
                    if u.path.endswith('/download'):downloads.append(u.path)
                    if r.method=='POST' and u.path in ('/api/v1/messages','/api/v1/dm','/api/v1/chat-attachments'):writes.append(u.path)
                p.on('request',observe);p.on('pageerror',lambda _:errors.append(1))
                current_key=[None];native_verified=set()
                def login(key):
                    current_key[0]=key
                    expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(key);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible()
                p.goto(s.origin+'/',wait_until='commit');login(reader['api_key'])
                def group_open():
                    p.locator('button[data-conversation="'+group+'"]').click();expect(p.locator('#moot-thread-title')).to_have_text('Voice '+str(width))
                group_open()
                dlg=p.get_by_role('dialog',name='Voice message');audio=dlg.locator('audio');status=dlg.locator('#moot-voice-play-status')
                close=dlg.get_by_role('button',name='Close',exact=True);restart=dlg.get_by_role('button',name='Start over',exact=True)
                def state():
                    return audio.evaluate('e=>({time:e.currentTime,paused:e.paused,ended:e.ended,ready:e.readyState,duration:String(e.duration)})')
                def listen(msg):
                    before=len(downloads)
                    with p.expect_response(lambda r:urlsplit(r.url).path.endswith('/'+str(msg['id'])+'/download')) as response:
                        p.locator('[data-msg-id="'+str(msg['id'])+'"]').get_by_role('button',name='Listen to voice message').tap()
                    assert response.value.status==200
                    stated=response.value.header_value('content-length')
                    assert stated is None or int(stated)==len(recorded_bytes[msg['id']])
                    # Independently verify the native authorized exact bytes.
                    # Chromium may discard a completed streamed fetch body from
                    # its inspector; do not intercept or replace the real player
                    # download merely to get a testing copy.
                    scope=(current_key[0],msg['id'])
                    if scope not in native_verified:
                        st,raw=s.request('GET',f"/api/v1/chat-attachments/{msg['id']}/download?"+urlencode({'room':s.owner['room_code'],'conversation':group}),key=current_key[0]);assert st==200 and raw==recorded_bytes[msg['id']]
                        native_verified.add(scope)
                    expect(audio).to_be_visible()
                    p.wait_for_function("()=>{const e=document.querySelector('#moot-voice-player');return e&&e.readyState>=2&&!e.paused}")
                    assert len(downloads)==before+1 and downloads[-1].endswith('/'+str(msg['id'])+'/download')
                def pause_toggle():
                    r=audio.bounding_box();p.touchscreen.tap(r['x']+20,r['y']+r['height']/2)
                def at_least(t):
                    p.wait_for_function("t=>document.querySelector('#moot-voice-player')?.currentTime>t",arg=t)
                def close_voice():
                    when=state()['time'];p.evaluate("window.fixtureAudio=document.querySelector('#moot-voice-player')");close.tap();expect(dlg).to_be_hidden()
                    assert p.evaluate("window.fixtureAudio.getAttribute('src')===null&&window.fixtureAudio.paused")
                    return when
                def resumes(msg,previous):
                    listen(msg);expect(status).to_contain_text('Resumed at');expect(restart).to_be_visible()
                    actual=state()['time'];assert abs(actual-previous)<.65,(actual,previous)
                    return actual
                listen(first);assert state()['time']<.75;at_least(1.5);pause_toggle();p.wait_for_function("()=>document.querySelector('#moot-voice-player')?.paused")
                when=state()['time'];p.wait_for_timeout(400);assert abs(state()['time']-when)<.05
                pause_toggle();p.wait_for_function("()=>!document.querySelector('#moot-voice-player')?.paused");at_least(2.3)
                previous=close_voice();first_closed=previous;actual=resumes(first,previous);first_resumed=actual
                p.set_viewport_size({'width':width,'height':330});p.wait_for_timeout(100)
                rects=[]
                for control in (close,restart):
                    r=control.bounding_box();assert r and r['height']>=44 and r['width']>=44 and 0<=r['y'] and r['y']+r['height']<=330,r
                    assert control.evaluate("(e)=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.x+r.width/2,y);return e===h||e.contains(h)})}")
                    rects.append(r)
                p.screenshot(path=str(a.out/f'resume-{width}.png'));p.set_viewport_size({'width':width,'height':820})
                restart.tap();expect(status).to_contain_text('from the beginning');p.wait_for_function("()=>document.querySelector('#moot-voice-player')?.currentTime<.65")
                at_least(1.4);pause_toggle();p.wait_for_function("()=>document.querySelector('#moot-voice-player')?.paused");previous=close_voice()
                # Explicit chat switch never opens the player or starts a download.
                before=len(downloads);p.get_by_role('button',name='Back to Chats').tap();p.locator('button[data-conversation="room"]').click();assert not dlg.count()
                p.get_by_role('button',name='Back to Chats').tap();group_open();assert len(downloads)==before and not dlg.count()
                resumes(first,previous)
                report('actual recorder/native pause-resume, close and explicit fresh resume, Start over, chat switch preserves exact same-note position without auto read',width=width,recorded_ms=first['attachment']['voice_note']['duration_ms'],closed_at=first_closed,resumed_at=first_resumed,chat_switch_position=previous,geometry=rects)
                # Browser network interruption closes audio and preserves bounded
                # progress. Reconnect only refreshes ordinary chat, never plays.
                at_least(2);previous=state()['time'];before=len(downloads)
                p.evaluate("window.fixtureAudio=document.querySelector('#moot-voice-player')")
                ctx.set_offline(True);expect(dlg).to_be_hidden()
                assert p.evaluate("window.fixtureAudio.getAttribute('src')===null&&window.fixtureAudio.paused")
                ctx.set_offline(False);p.wait_for_timeout(500);assert len(downloads)==before and not dlg.count()
                resumes(first,previous);close_voice()
                # Other exact note starts from beginning; its end clears only
                # that note, including Chromium's initially infinite duration.
                listen(second);assert state()['time']<.75 and not restart.is_visible()
                at_least(1.2);previous_second=close_voice();resumes(second,previous_second)
                p.wait_for_function("()=>document.querySelector('#moot-voice-player')?.ended",timeout=15000);close_voice()
                listen(second);assert state()['time']<.75 and not restart.is_visible();close_voice()
                report('offline closes decoded source and reconnect does not autoplay; other exact note separate and reached end clears progress',width=width)
                # Existing note still remembered by this identity. Ordinary
                # disconnect and different human same group must start at zero.
                resumes(first,previous);close_voice()
                p.get_by_role('button',name='Back to Chats').tap();p.get_by_role('button',name='Switch workspace',exact=True).tap()
                p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();login(other['api_key']);group_open()
                listen(first);assert state()['time']<.75 and not restart.is_visible();at_least(1.4)
                p.evaluate("window.fixtureAudio=document.querySelector('#moot-voice-player')")
                s.owner_api('DELETE','/messages/'+str(first['id']))
                expect(dlg).to_be_hidden(timeout=30000);assert p.evaluate("window.fixtureAudio.getAttribute('src')===null")
                st,_=s.request('GET',f"/api/v1/chat-attachments/{first['id']}/download?"+urlencode({'room':s.owner['room_code'],'conversation':group}),key=other['api_key']);assert st==404
                listen(second);at_least(1.4);p.evaluate("window.fixtureAudio=document.querySelector('#moot-voice-player')")
                s.owner_api('DELETE','/chat-groups/'+group+'/members/'+other['member']['id'])
                expect(dlg).to_be_hidden(timeout=30000);assert p.evaluate("window.fixtureAudio.getAttribute('src')===null")
                st,_=s.request('GET',f"/api/v1/chat-attachments/{second['id']}/download?"+urlencode({'room':s.owner['room_code'],'conversation':group}),key=other['api_key']);assert st==404
                # Same identity rejoining the same retained group has a fresh
                # authorization, but must not inherit the revoked listening slot.
                s.owner_api('POST','/chat-groups/'+group+'/members',{'member_ids':[other['member']['id']]})
                native_verified.discard((other['api_key'],second['id']))
                if p.get_by_role('button',name='Back to Chats').is_visible():
                    p.get_by_role('button',name='Back to Chats').tap()
                expect(p.locator('button[data-conversation="'+group+'"]')).to_be_visible(timeout=30000)
                group_open();listen(second);assert state()['time']<.75 and not restart.is_visible();close_voice()
                assert not writes and not outside and not errors
                report('ordinary disconnect/new identity resets progress; known deletion/revoke close decoded source, native404, same-account rejoin starts beginning, no writes',width=width,second_recorded_ms=second['attachment']['voice_note']['duration_ms'])
                ctx.close()
            b.close()
        finally:s.stop()
if __name__=='__main__':
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
