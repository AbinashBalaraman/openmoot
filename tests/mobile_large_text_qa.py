#!/usr/bin/env python3
"""Public-only actual large-browser-font mixed-language composer usability."""
import argparse,base64,json,tempfile
from pathlib import Path
from urllib.parse import urlsplit,urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation
from received_png_viewer_qa import drawing

def geometry(locator):
 return locator.evaluate("""el=>{const r=el.getBoundingClientRect(),x=r.left+r.width/2,y=r.top+r.height/2,h=document.elementFromPoint(x,y);return {x:r.x,y:r.y,w:r.width,h:r.height,hit:el===h||el.contains(h),visible:r.width>0&&r.height>0&&r.left>=0&&r.right<=innerWidth&&r.top>=0&&r.bottom<=innerHeight}}""")
def full_target(locator):
 g=geometry(locator);assert g['w']>=44 and g['h']>=44 and g['visible'] and g['hit'],g
 assert locator.evaluate("""e=>{let r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{let x=document.elementFromPoint(r.left+r.width/2,y);return x===e||e.contains(x)})}"""),g
 return g
def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(name,**kw):print(json.dumps(dict(check=name,**kw),ensure_ascii=False),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-large-text-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server'])
   owner=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);owner.goto(s.origin+'/')
   owner.get_by_label('Workspace name').fill('Fixture mixed languages');owner.get_by_label('Your name').fill('தமிழ் العربية பெயர் Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   title='العربية தமிழ் Longer conversation title for the fixture'
   source='مرحبا بالعالم தமிழ் வணக்கம் 🌿 https://example.invalid/'+('a'*120)
   note='مرحبا தமிழ் 🪴 '+('சோதனை نص طويل '*10)+'End'
   fname='العربية தமிழ் '+('longfilename'*5)+'.png';original=drawing()
   for w,scheme in ((320,'dark'),(390,'light')):
    inv=s.invite('العربية தமிழ் Long contact '+str(w),kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;peer=json.loads(r)
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':title,'member_ids':[peer['member']['id']]})['group']['id']
    src=s.owner_api('POST','/messages',{'conversation':group,'text':source})['message']['id']
    poll=s.owner_api('POST','/messages',{'conversation':group,'poll':{'question':'العربية தமிழ் Which long option?','options':['தமிழ் العربية வணக்கம் مرحبا '+('word '*8),'No']}})['message']['id']
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);outside=[];p.context.route('**/*',lambda q:q.continue_() if q.request.url.startswith(s.origin) else (outside.append(q.request.url),q.abort('blockedbyclient')));p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(peer['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();p.locator('button[data-conversation="'+group+'"]').click();expect(p.locator('#moot-thread-title')).to_have_text(title)
    c=p.context.new_cdp_session(p);field=p.locator('#moot-compose-text');assert field.evaluate("e=>getComputedStyle(e).fontSize")=='16px';c.send('Page.setFontSizes',{'fontSizes':{'standard':28,'fixed':24}});assert field.evaluate("e=>getComputedStyle(e).fontSize")=='28px'
    row=p.locator('[data-msg-id="'+str(src)+'"]');expect(row.locator('.msg-text')).to_have_text(source);assert row.locator('.msg-text').evaluate('e=>e.scrollWidth<=e.clientWidth+1')
    # Long poll remains within message bubble in actual large-font layout.
    pollrow=p.locator('[data-msg-id="'+str(poll)+'"]');expect(pollrow).to_contain_text('العربية தமிழ் Which long option?')
    assert pollrow.locator('.poll').evaluate('e=>e.scrollWidth<=e.clientWidth+2')
    assert pollrow.locator('.poll-opt').first.evaluate('e=>e.scrollWidth<=e.clientWidth+2')
    # Ordinary non-link text tap still opens message actions. The long source
    # now intentionally contains an actual hyperlink; never tap that target
    # just to invoke Reply or navigate an external test address.
    def open_reply():
     plain=row.locator('.msg-text');expect(plain).to_be_visible();point=plain.evaluate("e=>{const log=e.closest('.moot-log'),r=document.createRange();r.setStart(e.firstChild,0);r.setEnd(e.firstChild,4);let b=r.getBoundingClientRect();const v=log.getBoundingClientRect();log.scrollTop+=b.top-v.top-12;b=r.getBoundingClientRect();const x=b.x+b.width/2,y=b.y+b.height/2,h=document.elementFromPoint(x,y);return {x,y,hit:e.contains(h)&&!h.closest('a')}}");assert point['hit'],point;p.touchscreen.tap(point['x'],point['y']);row.locator('.moot-message-menu').get_by_role('button',name='Reply',exact=True).tap()
    open_reply();field.fill(note);expect(field).to_have_value(note);assert field.evaluate("e=>getComputedStyle(e).direction")=='rtl'
    def choose():
     with p.expect_file_chooser() as fc:p.get_by_role('button',name='Attach file',exact=True).tap()
     fc.value.set_files({'name':fname,'mimeType':'image/png','buffer':original});expect(p.locator('#moot-file-draft')).to_contain_text(fname)
    choose();draft=p.locator('#moot-file-draft');send=p.get_by_role('button',name='Send',exact=True);remove=draft.get_by_role('button',name='Remove attachment');preview=draft.get_by_role('button',name='Preview unsent picture');cancel=p.get_by_role('button',name='Cancel reply');context=p.locator('.moot-compose-context')
    for h in (820,330,260):
     p.set_viewport_size({'width':w,'height':h});p.wait_for_timeout(100);g=full_target(send);assert field.evaluate('e=>e.getBoundingClientRect().bottom<=innerHeight');expect(field).to_have_value(note);expect(draft).to_contain_text(fname);expect(cancel).to_be_attached()
     geometry_pair=p.evaluate("()=>({log:document.querySelector('.moot-log').getBoundingClientRect().bottom,footer:document.querySelector('.moot-chat-thread>footer').getBoundingClientRect().top})")
     assert geometry_pair['log']<=geometry_pair['footer']+1,geometry_pair
     p.screenshot(path=str(a.out/f'composer-{w}-{h}.png'))
     if h==330:
      # A real finger swipe inside context moves it without moving the
      # composer Send row. Inertial scroll is left to Chromium.
      rect=context.bounding_box();assert rect['height']>=44,rect
      def swipe(up):
       x=rect['x']+rect['width']/2;lo=rect['y']+8;hi=rect['y']+rect['height']-8
       start,end=(hi,lo) if up else (lo,hi)
       c.send('Input.dispatchTouchEvent',{'type':'touchStart','touchPoints':[{'x':x,'y':start}]})
       for i in range(1,7):
        c.send('Input.dispatchTouchEvent',{'type':'touchMove','touchPoints':[{'x':x,'y':start+(end-start)*i/6}]});p.wait_for_timeout(20)
       c.send('Input.dispatchTouchEvent',{'type':'touchEnd','touchPoints':[]});p.wait_for_timeout(150)
      for _ in range(10):
       if context.evaluate('e=>e.scrollTop<1'):break
       swipe(False)
      before=context.evaluate('e=>e.scrollTop');assert before<1,before
      for _ in range(10):
       if remove.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const h=document.elementFromPoint(r.left+r.width/2,y);return h===e||e.contains(h)})}"):break
       swipe(True)
      assert context.evaluate('e=>e.scrollTop')>before
      full_target(remove);full_target(send)
      p.screenshot(path=str(a.out/f'touch-context-{w}-{h}.png'))
     # Ordinary keyboard focus moves to context controls and exposes each,
     # while Send remains fixed in the actual viewport. No synthetic DOM scroll.
     for control in (cancel,preview,remove):
      control.focus();p.keyboard.press('Tab');p.keyboard.press('Shift+Tab');p.wait_for_timeout(80);full_target(control);full_target(send)
     p.screenshot(path=str(a.out/f'controls-{w}-{h}.png'))
     report('large text actual Send and each context control reachable at short viewport',width=w,height=h,send=g)
    p.set_viewport_size({'width':w,'height':330});remove.focus();full_target(remove);remove.press('Enter');expect(draft).to_be_hidden();expect(field).to_have_value(note);expect(cancel).to_be_attached()
    choose();preview.focus();full_target(preview);preview.press('Enter');dlg=p.get_by_role('dialog',name='Unsent picture');expect(dlg).to_be_visible();expect(dlg).to_contain_text(fname);dlg.get_by_role('button',name='Close',exact=True).press('Enter');expect(dlg).to_be_hidden()
    # Real cancel via keyboard preserves file and text; reselect the same
    # source at normal height, then exact native ordinary Send at 330.
    cancel.focus();full_target(cancel);cancel.press('Enter');expect(cancel).not_to_be_attached();expect(draft).to_contain_text(fname);expect(field).to_have_value(note)
    p.set_viewport_size({'width':w,'height':820});open_reply();p.set_viewport_size({'width':w,'height':330});full_target(send)
    with p.expect_response(lambda r:r.request.method=='POST' and urlsplit(r.url).path=='/api/v1/chat-attachments') as receipt:send.tap()
    r=receipt.value;assert r.status==200;msg=r.json()['message'];assert msg['text']==note and msg['reply_to']==src and msg['attachment']['name']==fname
    st,raw=s.request('GET',f"/api/v1/chat-attachments/{msg['id']}/download?"+urlencode({'room':s.owner['room_code'],'conversation':group}),key=s.owner['api_key']);assert st==200 and raw==original
    assert not outside;report('exact original photo and mixed Unicode caption/quote sent through actual visible short-height Send; remove/cancel preserve draft',width=w)
    p.close()
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
