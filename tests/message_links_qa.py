#!/usr/bin/env python3
"""Actual public poll expected/desired state and lost-receipt recovery."""
import argparse,json,tempfile,base64,base64
from datetime import datetime,timezone,timedelta
from pathlib import Path
from urllib.parse import urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(name,**kw):print(json.dumps(dict(check=name,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-poll-state-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server'])
   owner=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Fixture poll workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner_id=s.owner_api('GET','/state')['viewer']['id']
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   reader=person('Reader');rid=reader['member']['id']
   valid='https://example.invalid/path_(x)?a=1&b=2'
   cases=[
    ('@Fixture owner தமிழ் see ('+valid+'), then HTTPS://EXAMPLE.invalid:443/é！', [valid,'HTTPS://EXAMPLE.invalid:443/é']),
    ('Quoted “https://example.invalid/a[1]” and http://[::1]:8787/path.', ['https://example.invalid/a[1]','http://[::1]:8787/path']),
    ('Relative //example.invalid www.example.invalid ftp://example.invalid mailto:a@example.invalid javascript:https://example.invalid embeddedhttps://example.invalid', []),
    ('Credentials https://alice:dummy@example.invalid/a https://@example.invalid https://alice%40example.invalid@other.invalid', []),
    ('Malformed https:///example.invalid http://256.256.0.1 https://example.invalid:65536 https://%65xample.invalid https://example.invalid\\@other.invalid https://example.invalid/abc'+chr(0x202e)+'def https://example.invalid/'+chr(0xad)+'abc', []),
    ('Plain markup <img src="https://example.invalid/picture.png" onerror="fixture()"> <script>fixture()</script> https://example.invalid/a?x=1&y=2.', ['https://example.invalid/picture.png','https://example.invalid/a?x=1&y=2']),
    ('Long https://example.invalid/'+('segment_'*35)+'?q=தமிழ்', ['https://example.invalid/'+('segment_'*35)+'?q=தமிழ்']),
    ('Unicode path https://example.invalid/தமிழ் and normalized https://example.invalid/a/../b.', ['https://example.invalid/தமிழ்','https://example.invalid/a/../b']),
    ("Actual apostrophe path https://example.invalid/O'Reilly and quoted 'https://example.invalid/doc'.", ["https://example.invalid/O'Reilly","https://example.invalid/doc"]),
    ('Ambiguous raw delimiters https://example.invalid/a"b https://example.invalid/a`b https://example.invalid/a<b', []),
    ('Angle wrapped <https://example.invalid/wrapped>.', ['https://example.invalid/wrapped']),

   ]
   for w,scheme,kind in ((320,'dark','group'),(390,'light','channel')):
    g=s.owner_api('POST','/chat-groups',{'kind':kind,'title':'Link rendering '+str(w),'member_ids':[rid]})['group']['id'];rows=[]
    for text,links in cases:rows.append((s.owner_api('POST','/messages',{'conversation':g,'text':text})['message']['id'],text,links))
    click_url=s.origin+'/healthz?link-test='+str(w);key_url=s.origin+'/healthz?keyboard-link='+str(w)
    rows.append((s.owner_api('POST','/messages',{'conversation':g,'text':'Explicit local link '+click_url})['message']['id'],'Explicit local link '+click_url,[click_url]))
    rows.append((s.owner_api('POST','/messages',{'conversation':g,'text':'Keyboard local link '+key_url})['message']['id'],'Keyboard local link '+key_url,[key_url]))
    caption='File caption https://example.invalid/caption';asset=s.owner_api('POST','/chat-attachments',{'conversation':g,'name':'fixture.txt','text':caption,'data_base64':base64.b64encode(b'local synthetic text').decode(),'client_message_id':'local-file-'+str(w)})['message']['id']
    ctx=b.new_context(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p=ctx.new_page();p.set_default_timeout(25000);outside=[];requests=[];payloads=[]
    def observe(q):
     requests.append(q.url)
     if not q.url.startswith(s.origin) and not q.url.startswith('data:'):outside.append(q.url)
     if '/chat-attachments/' in q.url and ('/preview?' in q.url or '/download?' in q.url):payloads.append(q.url)
    ctx.on('request',observe)
    def protect(route):
     if not route.request.url.startswith(s.origin):route.abort('blockedbyclient')
     else:route.continue_()
    ctx.route('**/*',protect);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();p.locator('button[data-conversation="'+g+'"]').tap()
    contrasts=[]
    for mid,text,expected in rows:
     row=p.locator('[data-msg-id="'+str(mid)+'"]');content=row.locator('.msg-text');expect(content).to_be_visible();assert content.evaluate('e=>e.textContent')==text,(mid,content.inner_text(),text)
     links=content.locator('a.om-message-link');assert links.count()==len(expected),(mid,links.all_text_contents(),expected)
     assert links.all_text_contents()==expected,(mid,links.all_text_contents(),expected)
     assert not content.locator('img,script,iframe,object,embed').count();assert content.evaluate('e=>[...e.children].every(x=>x.tagName==="A")')
     assert content.evaluate('e=>e.scrollWidth<=e.clientWidth+1'),(mid,content.bounding_box())
     for i,literal in enumerate(expected):
      link=links.nth(i);assert link.get_attribute('target')=='_blank' and set(link.get_attribute('rel').split())=={'noopener','noreferrer'} and link.get_attribute('referrerpolicy')=='no-referrer'
      canonical=link.evaluate('e=>new URL(e.textContent).href');assert link.get_attribute('href')==canonical and canonical.startswith(('http://','https://'))
      assert canonical in link.get_attribute('title') and link.get_attribute('aria-label').startswith(literal)
      assert link.evaluate('e=>getComputedStyle(e).textDecorationLine.includes("underline")&&getComputedStyle(e).color===getComputedStyle(e.parentElement).color')
      assert link.evaluate('e=>e.getAttribute("aria-label").includes("destination "+new URL(e.href).host)')
      contrast=link.evaluate("e=>{const c=document.createElement('canvas');c.width=c.height=1;const ctx=c.getContext('2d');const color=s=>{ctx.clearRect(0,0,1,1);ctx.fillStyle=s;ctx.fillRect(0,0,1,1);return Array.from(ctx.getImageData(0,0,1,1).data)};let bg=null,n=e;while(n){const v=color(getComputedStyle(n).backgroundColor);if(v[3]===255){bg=v;break}n=n.parentElement}if(!bg)return 0;const fg=color(getComputedStyle(e).color);if(fg[3]!==255)return 0;const L=a=>a.slice(0,3).map(x=>x/255).map(x=>x<=.04045?x/12.92:((x+.055)/1.055)**2.4).reduce((sum,x,i)=>sum+x*[.2126,.7152,.0722][i],0);return (Math.max(L(fg),L(bg))+.05)/(Math.min(L(fg),L(bg))+.05)}")
      assert contrast>=4.5,contrast;contrasts.append(contrast)
    cap=p.locator('[data-msg-id="'+str(asset)+'"] .msg-text');expect(cap).to_have_text(caption);assert cap.locator('a').count()==1
    assert not outside and not payloads and not any(q in requests for q in (click_url,key_url)),(outside,payloads,requests)
    first=p.locator('[data-msg-id="'+str(rows[0][0])+'"]');first.scroll_into_view_if_needed();p.screenshot(path=str(a.out/f'links-{w}.png'));report('actual source text byte-for-byte visible, validated explicit HTTP(S), punctuation/mixed languages/credentials/malformed/rich text and long layout, no render requests',width=w,min_link_contrast=round(min(contrasts),2))
    # Real touch and keyboard activate only the explicitly selected local
    # synthetic endpoint. External example.invalid links never navigated.
    link=p.locator('[data-msg-id="'+str(rows[-2][0])+'"] a.om-message-link');link.scroll_into_view_if_needed()
    with ctx.expect_page() as pp:link.tap()
    pop=pp.value;pop.wait_for_load_state('domcontentloaded');assert pop.url==click_url and pop.evaluate('()=>window.opener===null&&document.referrer===""');pop.close();assert p.url.startswith(s.origin) and not p.locator('[data-msg-id="'+str(rows[-2][0])+'"] .moot-message-menu').evaluate('e=>e.open')
    link=p.locator('[data-msg-id="'+str(rows[-1][0])+'"] a.om-message-link');link.scroll_into_view_if_needed();link.focus()
    with ctx.expect_page() as pp:p.keyboard.press('Enter')
    pop=pp.value;pop.wait_for_load_state('domcontentloaded');assert pop.url==key_url and pop.evaluate('()=>window.opener===null&&document.referrer===""');pop.close();assert not outside and click_url in requests and key_url in requests
    report('ordinary real touch and keyboard only explicit local activation opens isolated no-opener/no-referrer new tab, no external requests',width=w)
    # Existing global search remains inert metadata, exact message navigation
    # exposes the same safe link only in the source, without implicit click.
    p.get_by_role('button',name='Back to Chats').tap();reads=[];p.on('request',lambda q:reads.append(q.url) if q.method=='POST' and '/conversations/read?' in q.url else None)
    p.get_by_role('button',name='Search messages in all chats').tap();d=p.get_by_role('dialog',name='Search all chats');d.locator('#moot-query').fill(valid);d.get_by_role('button',name='Search',exact=True).tap();result=d.locator('#moot-results button[data-id="'+str(rows[0][0])+'"]');expect(result).to_be_visible();assert not d.locator('#moot-results a').count();result.tap();expect(p.locator('[data-msg-id="'+str(rows[0][0])+'"] a.om-message-link').first).to_have_text(valid);assert not reads and not outside and not payloads
    report('ordinary literal search result remains inert, exact source opens safe link without navigation/read ACK/download',width=w)
    if kind=='group':
     source_row=p.locator('[data-msg-id="'+str(rows[0][0])+'"]');text_node=source_row.locator('.msg-text');expect(p.get_by_role('button',name='Back to search results')).to_be_visible();expect(text_node).to_be_visible()
     point=text_node.evaluate("e=>{e.scrollIntoView({block:'nearest'});const r=document.createRange();r.setStart(e.firstChild,0);r.setEnd(e.firstChild,5);const b=r.getBoundingClientRect();const x=b.x+b.width/2,y=b.y+b.height/2,h=document.elementFromPoint(x,y);return {x,y,hit:e.contains(h)&&!h.closest('a')}}")
     assert point['hit'],point;p.touchscreen.tap(point['x'],point['y']);source_row.locator('.moot-message-menu').get_by_role('button',name='Reply',exact=True).tap();quote=p.locator('#moot-reply');expect(quote).to_be_visible();assert not quote.locator('a').count()
     p.get_by_role('button',name='Mention someone').tap();m=p.locator('#moot-mention-panel');expect(m).to_be_visible();m.get_by_role('option',name=__import__('re').compile('Fixture owner')).tap();field=p.locator('#moot-compose-text');tag='tag@{'+owner_id+'} ';expect(field).to_have_value(tag);expect(p.locator('#moot-draft-tags')).to_contain_text('Fixture owner');reply_text=tag+'see https://example.invalid/reply';field.fill(reply_text)
     with p.expect_response(lambda z:z.request.method=='POST' and '/api/v1/messages?' in z.url) as sent:p.get_by_role('button',name='Send',exact=True).tap()
     assert sent.value.status==200;msg=sent.value.json()['message'];assert msg['text']==reply_text and msg['reply_to']==rows[0][0]
     reply=p.locator('[data-msg-id="'+str(msg['id'])+'"]');expect(reply.locator('.msg-text .moot-message-mention span')).to_have_text('@Fixture owner');assert tag.strip() not in reply.locator('.msg-text').inner_text();expect(reply.locator('.msg-text a')).to_have_text('https://example.invalid/reply');assert reply.locator('.msg-text a').count()==1;assert not reply.locator('.moot-quote a').count();reply.locator('.moot-quote').tap();expect(source_row.locator('.msg-text a').first).to_have_text(valid);assert not outside and not payloads;report('ordinary text tap reply, exact stable mention picker and exact send preserve link/quote semantics; quote jumps source, never external',width=w)
    ctx.close()
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
