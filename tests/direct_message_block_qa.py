#!/usr/bin/env python3
"""Actual stock personal pairwise new-DM block: ordinary UI, all new-row paths, old stock writer."""
import argparse,base64,json,sqlite3,tempfile,uuid
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
from urllib.parse import urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 def nonce():return uuid.uuid4().hex
 with tempfile.TemporaryDirectory(prefix='public-direct-block-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Direct safety fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def hist(who,conv):
    st,r=req(who,'GET','/messages',conversation=conv,limit=100);assert st==200;return r['messages']
   def get(who,conv):return req(who,'GET','/conversations/direct-block',conversation=conv)
   def set_(who,conv,peer,blocked):return req(who,'PATCH','/conversations/direct-block',{'conversation':conv,'blocked':blocked,'expected_peer_name':peer['member']['name']})
   def send(who,conv,text,**extra):return req(who,'POST','/messages',{'conversation':conv,'text':text,**extra})
   def file_body(conv,name='Fixture.txt',data=b'file',**extra):return {'conversation':conv,'name':name,'client_message_id':nonce(),'data_base64':base64.b64encode(data).decode(),**extra}
   voice=base64.b64decode((Path(__file__).parent/'fixtures/voice-note-chromium-silence.b64').read_text())
   def file_forward_body(who,dest,fid):
    st,r=req(who,'GET','/forward-files/review',source='room',destination=dest,message_id=fid);assert st==200
    return {'request_id':nonce(),'source_conversation':'room','destination':dest,'message_id':fid,'audience_token':r['audience']['audience_token'],'file_token':r['file_token']}
   def batch_body(who,dest,ids):
    st,r=req(who,'GET','/forward-batches/audience',destination=dest);assert st==200
    return {'request_id':nonce(),'source_conversation':'room','destination':dest,'audience_token':r['audience_token'],'messages':[{k:m[k] for k in ('id','text','edited_at')} for m in [req(who,'GET',f'/messages/{id}')[1]['message'] for id in ids]]}
   def refusal(x):
    st,r=x;assert st==409 and 'New direct messages are unavailable in this conversation.' in r.get('error',''),(st,r)
    assert 'blocker' not in r and 'blocked' not in r
   def attempts(who,peer,conv,quote,ids,fid):
    prior=hist(who,conv)
    refusal(send(who,conv,'Denied plain',client_message_id=nonce()))
    refusal(req(who,'POST','/dm',{'peer_id':mid(peer),'text':'Denied legacy DM'}))
    refusal(send(who,conv,'Denied reply',reply_to=quote))
    refusal(send(who,conv,'Denied poll',poll={'question':'Denied poll','options':['A','B']}))
    refusal(req(who,'POST','/chat-attachments',file_body(conv)))
    refusal(req(who,'POST','/chat-attachments',file_body(conv,'voice-note.webm',voice,voice_note={'mime_type':'audio/webm;codecs=opus','duration_ms':1600})))
    refusal(req(who,'POST',f'/messages/{ids[0]}/forward',{'to':mid(peer)}))
    actual=req(who,'GET',f'/messages/{ids[0]}')[1]['message']['text']
    refusal(req(who,'POST',f'/messages/{ids[0]}/forward',{'peer_id':mid(peer),'expected_text':actual}))
    xb=batch_body(who,conv,ids);refusal(req(who,'POST','/forward-batches',xb));assert req(who,'GET','/forward-batches/receipt/'+xb['request_id'])[1]['state']=='missing'
    xf=file_forward_body(who,conv,fid);refusal(req(who,'POST','/forward-files',xf));assert req(who,'GET','/forward-files/receipt/'+xf['request_id'])[1]['state']=='missing'
    for tool,args in [('say',{'conversation':conv,'text':'Denied MCP say'}),('dm',{'to':mid(peer),'text':'Denied MCP DM'})]:
     st,raw=s.request('POST','/mcp',{'jsonrpc':'2.0','id':1,'method':'tools/call','params':{'name':tool,'arguments':args}},who['api_key']);assert st==403 and 'Guest keys work with the web and REST API, not MCP.' in raw.decode(),(st,raw[:100])
    assert hist(who,conv)==prior
   for w,scheme in ((320,'dark'),(390,'light')):
    reader,peer,other=[person(x+' '+str(w)) for x in ('Reader','Unwanted contact','Other')];agent=person('Agent '+str(w),'agent')
    conv=dm(reader,peer);oc=dm(reader,other);ac=dm(reader,agent)
    original={'conversation':conv,'text':'Original received message','client_message_id':nonce()};st,r=req(peer,'POST','/messages',original);assert st==200;quote=r['message']['id']
    ids=[send(peer,'room',t)[1]['message']['id'] for t in ('Room original one '+str(w),'Room original two '+str(w))]
    st,r=req(peer,'POST','/chat-attachments',file_body('room'));assert st==200;fid=r['message']['id']
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Shared group '+str(w),'member_ids':[mid(reader),mid(peer)]})['group']['id']
    assert 'direct_blocks_available' not in req(reader,'GET','/conversations')[1] and req(reader,'GET','/conversations',direct_blocks=1)[1]['direct_blocks_available'] is True and req(agent,'GET','/conversations',direct_blocks=1)[1]['direct_blocks_available'] is False
    assert get(reader,conv)[1]['blocked'] is False and get(peer,conv)[1]['blocked'] is False and get(other,conv)[0] in (403,404) and get(reader,group)[0]==400
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];errors=[];external=[]
    def record(r):
     u=urlsplit(r.url)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:external.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
    p.on('request',record);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(reader['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible();p.locator('button[data-conversation="'+conv+'"]').tap()
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def blockposts():return [v for path,v in writes if path=='/api/v1/conversations/direct-block']
    def info():
     p.get_by_role('button',name='Open conversation details').tap();d=p.get_by_role('dialog',name=peer['member']['name']);expect(d).to_be_visible();return d
    def open_block(blocked=False):
     d=info();d.get_by_role('button',name='Unblock new direct messages' if blocked else 'Block new direct messages',exact=True).tap();d=p.get_by_role('dialog',name='Direct messages');expect(d.get_by_role('button',name='Unblock new direct messages' if blocked else 'Block new direct messages',exact=True)).to_be_visible();return d
    row=p.locator(f'[data-msg-id="{quote}"]');expect(row).to_be_visible();row.locator('.msg-text').tap();row.locator('.moot-message-menu').get_by_role('button',name='Reply',exact=True).tap();draft='Keep my independent draft '+str(w);p.locator('#moot-compose-text').fill(draft);p.wait_for_timeout(700);before=list(writes);baseline=hist(reader,conv)
    p.set_viewport_size({'width':w,'height':330});d=open_block();expect(d).to_contain_text('both directions');expect(d).to_contain_text('Existing history, edits and reactions remain');expect(d).to_contain_text('private Help stay unchanged');expect(d).to_contain_text('No report is sent');expect(d).to_contain_text('Your choice is private');expect(d).to_contain_text(peer['member']['name']);assert mid(peer) not in d.inner_text()
    confirm=d.get_by_role('button',name='Block new direct messages',exact=True);confirm.scroll_into_view_if_needed();box=confirm.bounding_box();assert box and box['height']>=44 and box['width']>=44 and confirm.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}');p.screenshot(path=str(a.out/f'confirm-short-{w}.png'));assert writes==before;close(d)
    row.locator('.msg-text').tap();d=row.locator('.moot-message-menu');expect(d.get_by_role('button',name='Direct message safety')).to_be_visible();d.get_by_role('button',name='Direct message safety').tap();d=p.get_by_role('dialog',name='Direct messages');expect(d.get_by_role('button',name='Block new direct messages',exact=True)).to_be_visible();assert not blockposts();report('ordinary conversation details and incoming message action explicit both-direction direct-only block review, exact contact tag and no implicit report or write',width=w)
    # Genuine lost PATCH response. Read own state, no automatic resend.
    lost=[]
    def lose(route):
     if route.request.method=='PATCH' and not lost:
      actual=route.fetch();assert actual.status==200;lost.append(actual.json());route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/conversations/direct-block?*',lose);p.route('**/api/v1/conversations/direct-block',lose)
    d.get_by_role('button',name='Block new direct messages',exact=True).tap();expect(d.get_by_role('status')).to_have_text('New direct messages blocked.');assert len(lost)==1 and len(blockposts())==1 and get(reader,conv)[1]['blocked'] is True and get(peer,conv)[1]['blocked'] is False;assert writes[len(before):]==[('/api/v1/conversations/direct-block',blockposts()[0])];close(d);p.unroute('**/api/v1/conversations/direct-block?*',lose);p.unroute('**/api/v1/conversations/direct-block',lose);expect(p.locator('#moot-thread-status')).to_contain_text('You blocked new direct messages');expect(p.locator('#moot-send')).to_be_disabled();expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_be_visible();assert hist(reader,conv)==baseline
    report('actual lost successful block PATCH confirmed by own GET only; own send disabled, exact local draft/reply/history retained, peer own block state false',width=w)
    # Fresh independent account browser: blocker sees own state, peer sees
    # only a neutral refused send and retains their draft. No other-list leak.
    q=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');q.set_default_timeout(25000)
    def enter(who):
     q.goto(s.origin+'/');q.locator('#connect-room').fill(s.owner['room_code']);q.locator('#connect-key').fill(who['api_key']);q.locator('form[data-form=connect] button[type=submit]').tap();expect(q.locator('.moot-chat-list')).to_be_visible();q.locator('button[data-conversation="'+conv+'"]').tap()
    enter(reader);expect(q.locator('#moot-thread-status')).to_contain_text('You blocked new direct messages');expect(q.locator('#moot-send')).to_be_disabled();q.close()
    q=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');q.set_default_timeout(25000);enter(peer);text='Peer attempted message remains local';q.locator('#moot-compose-text').fill(text);q.get_by_role('button',name='Send',exact=True).tap();expect(q.locator('#moot-thread-status')).to_contain_text('New direct messages are unavailable');expect(q.locator('#moot-compose-text')).to_have_value(text);assert text not in [m['text'] for m in hist(reader,conv)];assert 'You blocked new direct messages' not in q.locator('#moot-thread-status').inner_text();q.close()
    report('fresh blocker browser recovers own server preference; actual peer ordinary send gets neutral refusal and retains unsent text without learning whose choice',width=w)

    attempts(reader,peer,conv,quote,ids,fid);attempts(peer,reader,conv,quote,ids,fid);st,r=req(peer,'POST','/messages',original);assert st==200 and r['message']['id']==quote
    assert send(peer,'room','Shared ordinary post')[0]==200 and send(peer,group,'Shared group ordinary reply')[0]==200 and send(reader,oc,'Unrelated DM')[0]==200
    assert req(peer,'PATCH',f'/messages/{quote}',{'text':'Existing history changed while blocked'})[0]==200
    assert req(reader,'POST',f'/messages/{quote}/react',{'emoji':'👍'})[0]==200
    def agent_blocked():
     for tool,args in [('say',{'conversation':ac,'text':'Denied agent say'}),('dm',{'to':mid(reader),'text':'Denied agent DM'})]:
      astatus,araw=s.request('POST','/mcp',{'jsonrpc':'2.0','id':1,'method':'tools/call','params':{'name':tool,'arguments':args}},agent['api_key']);assert astatus==200 and 'New direct messages are unavailable in this conversation.' in araw.decode()
     assert hist(reader,ac)==[]
    assert set_(reader,ac,agent,True)[1]['blocked'] is True;agent_blocked()
    assert get(other,conv)[0] in (403,404) and set_(agent,ac,reader,True)[0]==403 and set_(reader,conv,dict(peer,member=dict(peer['member'],name='Wrong contact name')),False)[0]==409
    report('all current native text, reply, poll, attachment, voice, old/new single text forward, text batch, file forward and raw MCP paths refuse neutral in both directions; old committed receipt, room/group, unrelated DM and disclosed historical edits/reactions work',width=w)
    # Both participants may independently block; one person's unblock changes only own choice.
    assert set_(peer,conv,reader,True)[1]['blocked'] is True
    p.set_viewport_size({'width':w,'height':820});d=open_block(True);d.get_by_role('button',name='Unblock new direct messages',exact=True).tap();expect(d.get_by_role('status')).to_contain_text('Your block removed');close(d);assert get(reader,conv)[1]['blocked'] is False and get(peer,conv)[1]['blocked'] is True;refusal(send(reader,conv,'Still refused'));assert set_(peer,conv,reader,False)[1]['blocked'] is False;assert send(peer,conv,'Allowed after both unblock')[0]==200;expect(p.locator('#moot-compose-text')).to_have_value(draft);assert not errors and not external
    report('explicit own unblock independent of other participant, no queued messages delivered on unblock; ordinary new contact after both allow',width=w)
    if w==390:
     # Race two actual native writers: once the block commit is confirmed no
     # subsequent new message may appear, even if a send won before it.
     with ThreadPoolExecutor(2) as pool:
      pending=pool.submit(send,peer,conv,'Racing direct message')
      choice=pool.submit(set_,reader,conv,peer,True)
      assert choice.result()[0]==200;rst,_=pending.result();assert rst in (200,409)
     boundary=hist(reader,conv);refusal(send(peer,conv,'After block confirmation'));assert hist(reader,conv)==boundary
     assert set_(reader,conv,peer,False)[1]['blocked'] is False
     # Actual held current setting + peer revocation means no stale confirmation.
     p.get_by_role('button',name='Back to Chats').tap();p.locator('button[data-conversation="'+oc+'"]').tap()
     expect(p.locator('#moot-thread-title')).to_have_text(other['member']['name']);p.wait_for_timeout(500)
     p.get_by_role('button',name='Open conversation details').tap();d=p.get_by_role('dialog',name=other['member']['name']);held=[]
     def hold(route):
      if route.request.method=='GET' and not held:
       actual=route.fetch();assert actual.status==200;held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/conversations/direct-block?*',hold);num=len(blockposts());d.get_by_role('button',name='Block new direct messages',exact=True).tap();dlg=p.get_by_role('dialog',name='Direct messages')
     for _ in range(70):
      if held:break
      p.wait_for_timeout(100)
     assert held;s.owner_api('DELETE','/members/'+mid(other))
     try:held[0][0].fulfill(response=held[0][1])
     except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
     p.unroute('**/api/v1/conversations/direct-block?*',hold)
     if dlg.is_visible():
      expect(dlg.get_by_role('button',name='Block new direct messages',exact=True)).to_be_hidden()
      expect(dlg.get_by_role('status')).to_contain_text('Could not verify')
     assert len(blockposts())==num
     report('actual current native block/send race, no post-confirmation new row; held old contact state then revoked peer cannot offer stale confirmation or write',width=w)
    # Older writer comparison uses actual same DB and shared trigger, not a mock.
    assert set_(reader,conv,peer,True)[1]['blocked'] is True
    p.close()
    if a.previous:
     s.stop();s.binary=a.previous;s.start();attempts(reader,peer,conv,quote,ids,fid);attempts(peer,reader,conv,quote,ids,fid);agent_blocked();assert send(peer,group,'Previous writer group')[0]==200
     assert req(peer,'POST','/messages',original)[0]==200;assert req(reader,'GET','/conversations/direct-block',conversation=conv)[0]==404
     s.owner_api('DELETE','/members/'+mid(peer))
     with sqlite3.connect(s.data/'openmoot.db') as db:assert db.execute('SELECT count(*) FROM personal_dm_blocks WHERE viewer_id=? OR peer_id=?',(mid(peer),mid(peer))).fetchone()[0]==0
     new=person(peer['member']['name']);assert mid(new)!=mid(peer) and send(new,dm(reader,new),'Current newly invited contact')[0]==200
     s.stop();s.binary=a.binary;s.start();assert get(reader,dm(reader,new))[1]['blocked'] is False and get(reader,conv)[0] in (403,404)
     report('actual immediate prior stock writer all same blocked new-row paths refused, old original receipt and shared group intact; prior member removal cascades private block; new invitation new ID not inherited',width=w)
   b.close()
  finally:s.stop()

if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
