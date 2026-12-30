#!/usr/bin/env python3
"""Actual stock multi-text forwarding: normal mobile entry, atomic native receipt and old writer."""
import argparse,base64,json,re,sqlite3,subprocess,tempfile,uuid
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import parse_qs,urlencode,urlsplit
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(check,**kw):print(json.dumps(dict(check=check,**kw)),flush=True)
 def nonce():return uuid.uuid4().hex
 with tempfile.TemporaryDirectory(prefix='public-forward-batch-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server','--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1'])
   owner=b.new_page(viewport={'width':390,'height':820});owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Forward fixture');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text());owner.close()
   def person(name,kind='human'):
    inv=s.invite(name,kind=kind);st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def mid(who):return who['member']['id']
   def dm(who,peer):return 'dm:'+'|'.join(sorted([mid(who),mid(peer)]))
   def send(who,conv,text,**other):
    st,r=req(who,'POST','/messages',{'conversation':conv,'text':text,**other});assert st==200;return r['message']['id']
   def history(who,conv):
    st,r=req(who,'GET','/messages',conversation=conv,limit=100);assert st==200;return r['messages']
   def exact(who,id):
    st,r=req(who,'GET','/messages/'+str(id));assert st==200;return r['message']
   def audience(who,dest):
    st,r=req(who,'GET','/forward-batches/audience',destination=dest);assert st==200 and r['destination']==dest;return r
   def body(who,source,dest,ids):
    return {'request_id':nonce(),'source_conversation':source,'destination':dest,'audience_token':audience(who,dest)['audience_token'],'messages':[{k:m[k] for k in ('id','text','edited_at')} for m in [exact(who,id) for id in ids]]}
   def forward(who,body):return req(who,'POST','/forward-batches',body)
   def receipt(who,x):return req(who,'GET','/forward-batches/receipt/'+x['request_id'])
   def outputs(who,dest,result,expected):
    rows=[m for m in history(who,dest) if m['id'] in result['output_ids']];assert [m['id'] for m in rows]==result['output_ids'];assert [m['text'] for m in rows]==expected;assert all(m['kind']=='forward' and m['reply_to'] is None and m['project'] is None and not m.get('poll') and not m.get('attachment') for m in rows);return rows
   def release(held):
    try:held[0][0].fulfill(response=held[0][1])
    except Exception as e:assert any(x in str(e).lower() for x in ('canceled','not found','invalid','already handled')),str(e)
   for w,scheme in ((320,'dark'),(390,'light')):
    reader=person('Reader '+str(w));peer=person('Source '+str(w));ca=person('Café '+str(w));cb=person('Cafe\u0301 '+str(w));gone=person('Gone '+str(w));other=person('Other '+str(w));agent=person('Agent '+str(w),'agent');rid=mid(reader);conv=dm(reader,peer);dest=dm(reader,cb);decoy=dm(reader,ca);gonedest=dm(reader,gone)
    t1='First ordinary text '+str(w);t2='Own reply: Ελληνικά 🪴 '+str(w);t3='Third original text '+str(w)
    first=send(peer,conv,t1);second=send(reader,conv,t2,reply_to=first,project='Synthetic');third=send(peer,conv,t3);poll=send(peer,conv,'Vote',poll={'question':'Vote','options':['A','B']});fileid=req(peer,'POST','/chat-attachments',{'conversation':conv,'name':'fixture.txt','data_base64':base64.b64encode(b'fixture bytes').decode(),'client_message_id':nonce(),'text':'File caption not batch-forwardable'})[1]['message']['id'];hidden=send(peer,dm(peer,other),'Hidden private decoy')
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Not a batch destination '+str(w),'member_ids':[rid,mid(peer)]})['group']['id'];groupmsg=send(peer,group,'Group only text')
    assert 'forward_batches_available' not in req(reader,'GET','/conversations')[1] and req(reader,'GET','/conversations',forward_batches=1)[1]['forward_batches_available'] is True and req(agent,'GET','/conversations',forward_batches=1)[1]['forward_batches_available'] is False
    p=b.new_page(viewport={'width':w,'height':820},is_mobile=True,has_touch=True,color_scheme=scheme,service_workers='block');p.set_default_timeout(25000);writes=[];reads=[];outside=[];errors=[]
    def observe(r):
     u=urlsplit(r.url);q=parse_qs(u.query)
     if u.scheme in ('http','https') and f'{u.scheme}://{u.netloc}'!=s.origin:outside.append(1)
     if r.method in ('POST','PATCH','DELETE') and u.path.startswith('/api/v1/'):writes.append((u.path,r.post_data_json))
     if r.method=='GET' and ('/forward-batches/' in u.path or u.path=='/api/v1/messages' or u.path.startswith('/api/v1/messages/')):reads.append((u.path,q))
    p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/')
    def login(who):
     p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').tap();expect(p.locator('.moot-chat-list')).to_be_visible()
    login(reader);row=p.locator('button[data-conversation="'+conv+'"]');expect(row).to_be_visible();row.tap();
    def msg(id):return p.locator(f'[data-msg-id="{id}"]')
    def menu(id):
     m=msg(id);expect(m).to_be_visible()
     if not m.locator('.moot-message-menu').evaluate('e=>e.open'):m.locator('.msg-text').tap()
     return m.locator('.moot-message-menu')
    def close(d):d.get_by_role('button',name='Close',exact=True).tap();expect(d).to_be_hidden()
    def select(id):
     menu(id).get_by_role('button',name='Select messages',exact=True).tap();d=p.get_by_role('dialog',name='Select messages');expect(d).to_be_visible();return d
    def choice(d,id):return d.locator(f'[data-forward-source="{id}"]')
    def pick(d):
     d.get_by_role('button',name='Choose destination').tap();d=p.get_by_role('dialog',name='Forward messages');expect(d.get_by_label('Find a destination')).to_be_enabled();return d
    def target(d,id):return d.locator('button[data-forward-dest="'+id+'"]')
    def confirm(d,id):
     target(d,id).tap();d=p.get_by_role('dialog',name='Confirm forwarding');expect(d).to_be_visible();return d
    def status(d):
     d.get_by_role('button',name=re.compile(r'^Forward [2-9] messages$')).tap();st=p.get_by_role('dialog',name='Forwarding status');expect(st).to_be_visible();return st
    def begin(ids,destination):
     d=select(ids[-1]);assert choice(d,ids[-1]).locator('input').is_checked()
     for m in reversed(ids[:-1]):choice(d,m).tap()
     d=pick(d);return confirm(d,destination)
    def batches():return [v for path,v in writes if path=='/api/v1/forward-batches']
    def hit(c):
     c.scroll_into_view_if_needed();box=c.bounding_box();assert box and box['height']>=44 and box['width']>=44 and c.evaluate('e=>{const r=e.getBoundingClientRect();const h=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return h===e||e.contains(h)}'),box
    expect(msg(fileid)).to_be_visible();p.wait_for_timeout(600);menu(first).get_by_role('button',name='Reply',exact=True).tap();draft='Retained unsent draft '+str(w);p.locator('#moot-compose-text').fill(draft);expect(p.locator('#moot-reply')).to_be_visible();before=list(writes);prior_history=history(reader,conv);p.set_viewport_size({'width':w,'height':330})
    m=menu(second);expect(m.get_by_role('button',name='Forward',exact=True)).to_be_visible();expect(m.get_by_role('button',name='Save message',exact=True)).to_be_visible();expect(m.get_by_role('button',name='Pin',exact=True)).to_be_visible();hit(m.get_by_role('button',name='Select messages'));p.screenshot(path=str(a.out/f'action-short-{w}.png'));m.get_by_role('button',name='Select messages').tap();d=p.get_by_role('dialog',name='Select messages');expect(d).to_be_visible();assert choice(d,second).locator('input').is_checked();assert not choice(d,poll).count() and not choice(d,fileid).count();expect(d.get_by_role('button',name='Choose destination')).to_be_disabled();hit(choice(d,third));choice(d,third).tap();hit(choice(d,first));choice(d,first).tap();expect(d.get_by_role('status')).to_contain_text('3 selected');hit(d.get_by_role('button',name='Choose destination'));p.screenshot(path=str(a.out/f'select-short-{w}.png'));d=pick(d);d.get_by_label('Find a destination').fill('CAFÉ '+str(w));expect(d.locator('[data-forward-dest]')).to_have_count(2);one,two=target(d,decoy),target(d,dest);ta=one.locator('small').last.inner_text();tb=two.locator('small').last.inner_text();assert ta!=tb and all(re.fullmatch(r'Tag [23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{5}-[23456789ABCDEFGHJKLMNPQRSTUVWXYZ]{5}',x) for x in (ta,tb));assert mid(ca) not in d.inner_text() and mid(cb) not in d.inner_text();hit(two);p.screenshot(path=str(a.out/f'destination-short-{w}.png'));d=confirm(d,dest);expect(d).to_contain_text(tb);expect(d).to_contain_text('private chat to a different audience');assert d.locator('.moot-forward-batch-preview li div').all_inner_texts()==[t1,t2,t3];hit(d.get_by_role('button',name='Forward 3 messages'));p.screenshot(path=str(a.out/f'confirm-short-{w}.png'));assert writes==before,(writes[len(before):]);p.set_viewport_size({'width':w,'height':820});p.screenshot(path=str(a.out/f'confirm-{w}.png'));report('ordinary 330 selection, reverse taps still chronological, ineligible media/poll absent, same-looking contact tags exact and full explicit private text preview before any write',width=w)
    # Genuine lost POST response: commit once, GET-only reconciliation.
    lost=[]
    def lose(route):
     if route.request.method=='POST' and not lost:
      actual=route.fetch();assert actual.status==200;lost.append(actual.json());route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/forward-batches?*',lose);d.get_by_role('button',name='Forward 3 messages').tap();expect(p.locator('#toast-root .toast').filter(has_text='Forwarded 3 messages.')).to_be_visible(timeout=25000);p.unroute('**/api/v1/forward-batches?*',lose);assert len(lost)==1 and len(batches())==1;sent=batches()[0];assert [x['id'] for x in sent['messages']]==[first,second,third] and sent['destination']==dest;assert receipt(reader,sent)[1]==lost[0];outputs(cb,dest,lost[0],[t1,t2,t3]);assert history(ca,decoy)==[] and history(reader,conv)==prior_history;assert req(other,'GET','/forward-batches/receipt/'+sent['request_id'])[1]['state']=='missing';assert not any(path.endswith('/conversations/read') for path,_ in writes[len(before):]),writes[len(before):];assert writes[len(before):]==[('/api/v1/forward-batches',sent)];expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_be_visible();report('lost committed response GET-only verified exact 3 output rows, wrong same-looking contact receives zero, no extra ACK/write or reply/draft change',width=w)
    # Actual unsent failure and manual retry (same nonce/body), after closing and reopening status.
    d=begin([first,second],'room');expect(d).to_contain_text('Everyone in Forward fixture');expect(d).to_contain_text('current recipients');expect(d).to_contain_text('Future members');d.locator('.moot-forward-audience summary').tap();expect(d.locator('.moot-forward-audience ul')).to_be_visible();failed=[]
    def drop(route):
     if route.request.method=='POST' and not failed:failed.append(route.request.post_data_json);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/forward-batches?*',drop);st=status(d);expect(st.get_by_role('button',name='Retry same batch')).to_be_visible(timeout=25000);expect(st).to_contain_text('Previously reviewed: Everyone in Forward fixture');assert len(failed)==1 and receipt(reader,failed[0])[1]['state']=='missing';p.unroute('**/api/v1/forward-batches?*',drop);close(st);menu(first).get_by_role('button',name='Check previous forward',exact=True).tap();st=p.get_by_role('dialog',name='Forwarding status');expect(st.get_by_role('button',name='Retry same batch')).to_be_visible();expect(st).to_contain_text('Previously reviewed: Everyone in Forward fixture');assert len(batches())==2;st.get_by_role('button',name='Retry same batch').tap();expect(p.locator('#toast-root .toast').filter(has_text='Forwarded 2 messages.')).to_be_visible();assert batches()[-1]==failed[0] and len(batches())==3;room_result=receipt(reader,failed[0])[1];outputs(peer,'room',room_result,[t1,t2]);expect(p.locator('#moot-compose-text')).to_have_value(draft);expect(p.locator('#moot-reply')).to_be_visible();report('room audience disclosed, failed before send returns missing, close/reopen pending check is GET-only and explicit retry identical nonce/body commits once',width=w)
    # Exact current source revision and delete conflict must not partially forward.
    d=begin([first,second],decoy);assert req(reader,'PATCH','/messages/'+str(second),{'text':'Changed source revision '+str(w)})[0]==200;st=status(d);expect(st.get_by_role('button',name='Start new review')).to_be_visible();expect(st.get_by_role('status')).to_contain_text('selected message changed');assert receipt(reader,batches()[-1])[1]['state']=='missing' and history(ca,decoy)==[];read_start=len(reads);write_start=len(writes);st.get_by_role('button',name='Start new review').tap();expect(st).to_be_hidden();expect(msg(second)).to_contain_text('Changed source revision '+str(w));assert any(path=='/api/v1/messages/'+str(second) for path,_ in reads[read_start:]) and not any(path=='/api/v1/messages' for path,_ in reads[read_start:]) and len(writes)==write_start;expect(p.locator('#moot-compose-text')).to_have_value(draft);
    d=begin([first,third],decoy);assert req(peer,'DELETE','/messages/'+str(third))[0]==200;st=status(d);expect(st.get_by_role('button',name='Start new review')).to_be_visible();expect(st.get_by_role('status')).to_contain_text('selected message is no longer available');assert receipt(reader,batches()[-1])[1]['state']=='missing' and history(ca,decoy)==[];st.get_by_role('button',name='Start new review').tap();expect(st).to_be_hidden();report('edit or deletion after full review rejects entire actual batch without receipt or partial destination messages',width=w)
    # Actual changed room audience after confirm should fail, even though source unchanged.
    d=begin([first,second],'room');before_room=history(reader,'room');extra=person('New room recipient '+str(w));st=status(d);expect(st.get_by_role('button',name='Start new review')).to_be_visible();expect(st.get_by_role('status')).to_contain_text('audience changed');assert receipt(reader,batches()[-1])[1]['state']=='missing' and history(reader,'room')==before_room;st.get_by_role('button',name='Start new review').tap();expect(st).to_be_hidden();report('room membership changes after explicit review refuse entire batch, no new audience sharing',width=w)
    # Held real audience response then destination removed, no review and no write.
    d=select(first);choice(d,second).tap();d=pick(d);held=[]
    def hold_audience(route):
     if not held:
      actual=route.fetch();assert actual.status==200;held.append((route,actual))
     else:route.continue_()
    p.route('**/api/v1/forward-batches/audience?*',hold_audience);target(d,gonedest).tap();
    for _ in range(70):
     if held:break
     p.wait_for_timeout(100)
    assert held and held[0][1].json()['destination']==gonedest;num=len(batches());s.owner_api('DELETE','/members/'+mid(gone));release(held);p.unroute('**/api/v1/forward-batches/audience?*',hold_audience);expect(d.get_by_role('status')).to_contain_text('could not be verified');assert not p.get_by_role('dialog',name='Confirm forwarding').count() and len(batches())==num;close(d);report('held authorized destination then actual peer revoke cannot expose confirmation or dispatch',width=w)
    # Native atomic transaction, exact stable receipt, malformed/mixed scope and forbidden kinds.
    x=body(reader,conv,decoy,[first,second]);baseline=history(reader,decoy);actual_texts=[m['text'] for m in x['messages']];
    with sqlite3.connect(s.data/'openmoot.db') as db:
     db.execute("CREATE TRIGGER test_forward_batch_mid_failure BEFORE INSERT ON messages WHEN NEW.kind='forward' AND NEW.text LIKE 'Changed source revision %' BEGIN SELECT RAISE(ABORT,'synthetic second insert refused'); END");db.commit()
    assert forward(reader,x)[0]>=400 and history(reader,decoy)==baseline and receipt(reader,x)[1]['state']=='missing'
    with sqlite3.connect(s.data/'openmoot.db') as db:db.execute('DROP TRIGGER test_forward_batch_mid_failure');db.commit()
    with ThreadPoolExecutor(2) as pool:results=list(pool.map(lambda _:forward(reader,x),range(2)))
    assert results[0]==results[1] and results[0][0]==200;rr=results[0][1];outputs(ca,decoy,rr,actual_texts);assert len(history(reader,decoy))==len(baseline)+2
    changed=json.loads(json.dumps(x));changed['messages'][0]['text']+='!';assert forward(reader,changed)[0]==409 and receipt(reader,x)[1]==rr
    for bad_body in ({**x,'request_id':nonce(),'viewer_id':mid(other)},{**x,'request_id':nonce(),'messages':list(reversed(x['messages']))},{**x,'request_id':nonce(),'messages':[x['messages'][0]]*2},{**x,'request_id':nonce(),'messages':[x['messages'][0],{'id':hidden,'text':'Hidden private decoy','edited_at':None}]},{**x,'request_id':nonce(),'source_conversation':group},{**x,'request_id':nonce(),'messages':[x['messages'][0],{'id':poll,'text':'Vote','edited_at':None}]},{**x,'request_id':nonce(),'messages':[x['messages'][0],{'id':fileid,'text':'File caption not batch-forwardable','edited_at':None}]}):
     assert forward(reader,bad_body)[0]>=400
    hidden_body={**x,'request_id':nonce(),'messages':[x['messages'][0],{'id':hidden,'text':'Hidden private decoy','edited_at':None}]};missing_body={**hidden_body,'request_id':nonce(),'messages':[x['messages'][0],{'id':9007199254740991,'text':'Hidden private decoy','edited_at':None}]};assert forward(reader,hidden_body)==forward(reader,missing_body) and forward(reader,hidden_body)[0]==404;assert forward(agent,x)[0]==403 and receipt(agent,x)[0]==403 and len(history(reader,decoy))==len(baseline)+2;report('native injected second INSERT failure rolls back first+receipt; concurrent exact retry one pair only, changed nonce body and spoof/mixed/media/poll/group/agent rejected',width=w)
    if w==390:
     # A committed receipt can be held after its authorized read, or denied
     # before its native read. Both revoke paths must offer a safe recovery
     # without stale recipient disclosure, replay or successful UI receipt.
     for hold_real in (True,False):
      removed=person('Receipt revoked '+str(hold_real));rd=dm(reader,removed);d=begin([first,second],rd);held=[]
      def hold_receipt(route):
       if not held:
        if hold_real:
         actual=route.fetch();assert actual.status==200 and actual.json()['state']=='committed';held.append((route,actual))
        else:held.append((route,None))
       else:route.continue_()
      p.route('**/api/v1/forward-batches/receipt/*?*',hold_receipt);num=len(batches());st=status(d)
      for _ in range(70):
       if held:break
       p.wait_for_timeout(100)
      assert held and len(batches())==num+1;current_batch=batches()[-1];assert receipt(reader,current_batch)[1]['state']=='committed';s.owner_api('DELETE','/members/'+mid(removed))
      if hold_real:release(held)
      else:held[0][0].continue_()
      p.unroute('**/api/v1/forward-batches/receipt/*?*',hold_receipt);expect(st.get_by_role('status')).to_contain_text('conversation is no longer available');expect(st.get_by_role('button',name='Start new review')).to_be_visible();expect(st.get_by_role('button',name='Retry same batch')).to_be_hidden();assert 'Previously reviewed:' not in st.inner_text() and removed['member']['name'] not in st.inner_text() and receipt(reader,current_batch)[0] in (403,404) and len(batches())==num+1;st.get_by_role('button',name='Start new review').tap();expect(st).to_be_hidden()
     report('real committed receipt held then revoke and delayed native receipt denied after revoke; fresh current scope recovers without stale label, retry, success or duplicate',width=w)
     # Actual committed POST response held; account switches, late receipt cannot announce or expose old request.
     d=begin([first,second],dest);held=[]
     def hold_post(route):
      if not held and route.request.method=='POST':
       actual=route.fetch();assert actual.status==200;held.append((route,actual))
      else:route.continue_()
     p.route('**/api/v1/forward-batches?*',hold_post);st=status(d)
     for _ in range(70):
      if held:break
      p.wait_for_timeout(100)
     assert held;hbody=batches()[-1];close(st);p.get_by_role('button',name='Back to Chats').tap();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();login(other);release(held);p.unroute('**/api/v1/forward-batches?*',hold_post);assert not p.get_by_role('dialog',name='Forwarding status').count() and receipt(other,hbody)[1]['state']=='missing';assert receipt(reader,hbody)[1]==held[0][1].json();assert not p.locator('#toast-root .toast').filter(has_text='Forwarded 2 messages.').count();report('same-tab account switch during held committed POST cannot expose old receipt or announce old success, native original owner receipt preserved',width=w)
    assert not outside and not errors,(outside,errors);p.close()
    if a.previous:
     # Immediate previous public stock writer understands actual outputs and can
     # delete source/output, revoke peers, rotate actor's key and delete actors.
     # Minimal receipt tombstone survives, no recreation; viewer FK deletes.
     goodbye=person('Viewer delete '+str(w));goodbye_ids=[send(peer,dm(peer,goodbye),'Goodbye '+str(n)) for n in range(2)];gx=body(goodbye,dm(peer,goodbye),'room',goodbye_ids);assert forward(goodbye,gx)[0]==200
     s.stop();s.binary=a.previous;s.start();assert receipt(reader,x)[0]==404;assert exact(ca,rr['output_ids'][0])['text']==actual_texts[0]
     assert req(reader,'DELETE','/messages/'+str(rr['output_ids'][0]))[0]==200;assert req(peer,'DELETE','/messages/'+str(first))[0]==200;newreader=s.owner_api('POST','/members/'+rid+'/replace-guest-key',{});assert newreader['member']['id']==rid and req(reader,'GET','/state')[0]==401;s.owner_api('DELETE','/members/'+mid(cb));s.owner_api('DELETE','/members/'+mid(goodbye));s.stop()
     with sqlite3.connect(s.data/'openmoot.db') as db:
      assert db.execute('SELECT count(*) FROM forward_batch_receipts WHERE viewer_id=? AND request_id=?',(rid,x['request_id'])).fetchone()[0]==1;assert db.execute('SELECT count(*) FROM forward_batch_receipts WHERE viewer_id=?',(mid(goodbye),)).fetchone()[0]==0;assert not db.execute('PRAGMA foreign_key_check').fetchall();assert set(x[1] for x in db.execute('PRAGMA table_info(forward_batch_receipts)'))=={'room_id','viewer_id','request_id','source_conversation','destination','salt','body_tag','output_ids'}
     s.binary=a.binary;s.start();assert receipt(reader,x)[0]==401 and receipt(newreader,x)[1]==rr and forward(newreader,x)[1]==rr;assert exact(ca,rr['output_ids'][0])['deleted_at'] is not None;assert [m['id'] for m in history(newreader,decoy)]==[m['id'] for m in baseline]+[rr['output_ids'][1]];assert receipt(newreader,sent)[0] in (403,404) and forward(newreader,sent)[0] in (403,404);report('actual immediate previous writer: ordinary outputs read/deleted, source deleted, old receipt tombstone never recreates; key rotation and viewer FK cleanup; revoked destination receipt and retry denied',width=w)
   # Ordinary historical entry from saved message: loaded scope, not hidden
   # latest history or read acknowledgement. Recipient exercises actual GUI.
   hr=person('Historical reader');hp=person('Historical source');hd=person('Historical recipient');hs=person('Historical single recipient');hc=dm(hr,hp);hc_dest=dm(hr,hd)
   history_ids=[send(hp,hc,'Historical marker '+str(n)) for n in range(67)];assert req(hr,'PATCH','/messages/'+str(history_ids[0])+'/saved',{'conversation':hc,'saved':True})[0]==200
   def hu():return next(x['unread'] for x in req(hr,'GET','/conversations',limit=100)[1]['items'] if x['id']==hc)
   assert hu()==67;p=b.new_page(viewport={'width':390,'height':820},is_mobile=True,has_touch=True,color_scheme='dark',service_workers='block');p.set_default_timeout(25000);writes=[];outside=[];errors=[];p.on('request',observe);p.on('pageerror',lambda _:errors.append(1));p.goto(s.origin+'/');login(hr)
   p.get_by_role('button',name='Settings and account').tap();p.get_by_role('dialog',name='Account').get_by_role('button',name='Saved messages',exact=True).tap();sd=p.get_by_role('dialog',name='Saved messages');sr=sd.locator(f'[data-saved-id="{history_ids[0]}"] button[data-saved-open]');expect(sr).to_be_visible();sr.tap();expect(msg(history_ids[0])).to_be_visible();expect(p.get_by_role('button',name='Back to saved messages',exact=True)).to_be_visible();assert hu()==67
   before=list(writes);d=select(history_ids[0]);
   for id in history_ids[1:10]:choice(d,id).tap()
   expect(d.get_by_role('status')).to_contain_text('10 selected');expect(choice(d,history_ids[10]).locator('input')).to_be_disabled();choice(d,history_ids[9]).tap();expect(choice(d,history_ids[10]).locator('input')).to_be_enabled();close(d);assert writes==before;assert hu()==67
   d=begin(history_ids[:2],hc_dest);assert d.locator('.moot-forward-batch-preview li div').all_inner_texts()==['Historical marker 0','Historical marker 1'];d.get_by_role('button',name='Forward 2 messages').tap();expect(p.locator('#toast-root .toast').filter(has_text='Forwarded 2 messages.')).to_be_visible();sent_h=batches()[-1];rr_h=receipt(hr,sent_h)[1];assert writes[len(before):]==[('/api/v1/forward-batches',sent_h)],writes[len(before):];assert hu()==67;
   menu(history_ids[0]).get_by_role('button',name='Forward',exact=True).tap();single=p.get_by_role('dialog',name='Forward message');single.get_by_label('Destination').select_option(mid(hs));single.get_by_role('button',name='Review destination').tap();single=p.get_by_role('dialog',name='Confirm forwarding');expect(single).to_contain_text('Historical marker 0');single.get_by_role('button',name='Forward now',exact=True).tap();expect(single).to_be_hidden();assert [m['text'] for m in history(hs,dm(hr,hs))]==['Historical marker 0'] and hu()==67;assert not outside and not errors;p.close()
   p=b.new_page(viewport={'width':390,'height':820},is_mobile=True,has_touch=True,color_scheme='light',service_workers='block');p.goto(s.origin+'/');login(hd);r=p.locator('button[data-conversation="'+hc_dest+'"]');expect(r).to_be_visible();r.tap();forwards=p.locator('.moot-log .msg--forward');expect(forwards).to_have_count(2);assert forwards.locator('.msg-text').all_inner_texts()==['Historical marker 0','Historical marker 1'];assert forwards.get_by_text('Forwarded',exact=True).count()==2;p.screenshot(path=str(a.out/'actual-recipient-390.png'));p.close();report('ordinary historical saved entry allows loaded text selection capped at10, no hidden 67 unread ACK, actual other recipient GUI sees exactly ordered forwards; old single Forward unchanged')
   native_ten=body(hr,hc,hc_dest,history_ids[:10]);assert forward(hr,native_ten)[0]==200;out_ten=receipt(hr,native_ten)[1];outputs(hd,hc_dest,out_ten,['Historical marker '+str(n) for n in range(10)]);native_eleven=body(hr,hc,hc_dest,history_ids[:11]);assert forward(hr,native_eleven)[0]==400 and receipt(hr,native_eleven)[1]['state']=='missing'
   longtext='🪴'*8000;longid=send(hr,hc,longtext);longbatch=body(hr,hc,hc_dest,[history_ids[0],longid]);st,exact_long=forward(hr,longbatch);assert st==200;outputs(hd,hc_dest,exact_long,['Historical marker 0',longtext]);report('native exact maximum10 and >10 refusal, full 8000 Unicode-scalar original preserved without truncation')
   b.close();s.stop();malformed=Path(tmp)/'malformed-forward.db'
   with sqlite3.connect(s.data/'openmoot.db') as src,sqlite3.connect(malformed) as dst:src.backup(dst)
   with sqlite3.connect(malformed) as db:db.execute('ALTER TABLE forward_batch_receipts ADD COLUMN unexpected TEXT');db.commit()
   process=subprocess.run([str(a.binary.resolve()),'--private','--db',str(malformed),'--expect-room',s.owner['room_code'],'--host','127.0.0.1','--port',str(s.port),'--no-open'],env=s.env,cwd=tmp,capture_output=True,timeout=10);assert process.returncode!=0
   with sqlite3.connect(malformed) as db:assert 'unexpected' in {x[1] for x in db.execute('PRAGMA table_info(forward_batch_receipts)')}
   report('malformed optional native receipt schema startup refused, no auto repair')
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
