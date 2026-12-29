#!/usr/bin/env python3
"""Public manual poll close: real author UI, exact receipt and writer compatibility."""
import argparse,json,tempfile,time,concurrent.futures
from datetime import datetime,timezone,timedelta
from pathlib import Path
from urllib.parse import urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(name,**kw):print(json.dumps(dict(check=name,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-poll-close-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server'])
   own=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);own.goto(s.origin+'/');own.get_by_label('Workspace name').fill('Fixture poll workspace');own.get_by_label('Your name').fill('Fixture owner');own.get_by_label('Time zone').fill('UTC');own.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());own.get_by_role('button',name='Create workspace').click();expect(own.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def poll(who,mid):
    st,r=req(who,'GET','/messages/'+str(mid));assert st==200;return r['message']['poll']
   def close(who,mid,q):return req(who,'POST','/messages/'+str(mid)+'/poll-close',{'expected_question':q})
   def vote(who,mid,expected,want):return req(who,'POST','/messages/'+str(mid)+'/vote-state',{'expected_option':expected,'option':want})
   def create(who,conv,q,deadline=None):
    body={'conversation':conv,'poll':{'question':q,'options':['Monday','Tuesday']}}
    if deadline:body['poll']['closes_at']=deadline
    st,r=req(who,'POST','/messages',body);assert st==200;return r['message']['id']
   def page(who,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();return p
   closed_ids=[]
   for w,scheme in ((320,'dark'),(390,'light')):
    author=person('Author '+str(w));reader=person('Voter '+str(w));outsider=person('Outsider '+str(w));aid=author['member']['id'];rid=reader['member']['id']
    group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Planning '+str(w),'member_ids':[aid,rid]})['group']['id']
    question='Choose release day '+str(w)+' தமிழ் 🌿';mid=create(author,group,question)
    assert close(s.owner,mid,question)[0]==403 and close(reader,mid,question)[0]==403 and close(outsider,mid,question)[0]==404
    assert close(author,mid,'Other question')[0]==409
    assert req(author,'POST','/messages/'+str(mid)+'/poll-close',{'expected_question':question,'reopen':True})[0]==400
    assert vote(reader,mid,None,0)[0]==200
    p=page(author,w,scheme);p.locator('button[data-conversation="'+group+'"]').click();row=p.locator('[data-msg-id="'+str(mid)+'"]');trigger=row.get_by_role('button',name='Close poll',exact=True);expect(trigger).to_be_visible()
    posts=[];gets=[];p.on('request',lambda r:posts.append(r.post_data_json) if r.method=='POST' and '/poll-close?' in r.url else gets.append(r.url) if r.method=='GET' and '/messages/'+str(mid)+'?' in r.url else None)
    def dialog():
     trigger.tap();d=p.get_by_role('dialog',name='Close poll?');expect(d).to_be_visible();expect(d).to_contain_text(question);expect(d).to_contain_text('Planning '+str(w));expect(d).to_contain_text('Existing votes stay.');expect(d).to_contain_text('cannot reopen');expect(d.get_by_role('button',name='Close poll',exact=True)).to_be_enabled();return d
    d=dialog();d.get_by_role('button',name='Close',exact=True).tap();expect(d).not_to_be_visible();assert not posts and not poll(author,mid)['closed']
    d=dialog();confirm=d.get_by_role('button',name='Close poll',exact=True);p.set_viewport_size({'width':w,'height':330});p.wait_for_timeout(100)
    rect=confirm.bounding_box();assert rect and rect['height']>=44 and rect['width']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect
    assert confirm.evaluate("e=>{const r=e.getBoundingClientRect();return [r.top+3,r.bottom-3].every(y=>{const x=document.elementFromPoint(r.x+r.width/2,y);return e===x||e.contains(x)})}")
    p.screenshot(path=str(a.out/f'confirm-{w}.png'));p.set_viewport_size({'width':w,'height':820})
    # A real vote arrives during review. Closing must keep it.
    assert vote(reader,mid,0,1)[0]==200
    closed=[]
    def lose_ack(r):
     if r.request.method=='POST' and not closed:
      res=r.fetch();assert res.status==200;closed.append(res.json()['message']['change'])
      if w==390:p.context.set_offline(True)
      r.abort('failed')
     else:r.continue_()
    failed=[]
    def lose_read(r):
     if r.request.method=='GET' and not failed:failed.append(1);r.abort('failed')
     else:r.continue_()
    p.route('**/api/v1/messages/'+str(mid)+'/poll-close?*',lose_ack)
    if w==320:p.route('**/api/v1/messages/'+str(mid)+'?*',lose_read)
    confirm.tap();check=d.get_by_role('button',name='Check current poll');expect(check).to_be_visible();expect(confirm).to_be_disabled();assert closed==['closed'] and posts==[{'expected_question':question}]
    actual=poll(reader,mid);assert actual['closed'] and actual['my_vote']==1 and actual['options'][1]['votes']==1;assert vote(reader,mid,1,None)[0]==409 and req(reader,'POST','/messages/'+str(mid)+'/vote',{'option':0})[0]==409
    if w==320:p.unroute('**/api/v1/messages/'+str(mid)+'?*',lose_read)
    else:p.context.set_offline(False);p.wait_for_function('()=>navigator.onLine')
    p.unroute('**/api/v1/messages/'+str(mid)+'/poll-close?*',lose_ack);n=len(gets);check.tap();expect(d.get_by_role('status')).to_contain_text('Poll closed. Existing votes are kept.');expect(confirm).to_be_disabled();assert len(gets)>n and len(posts)==1
    d.get_by_role('button',name='Close',exact=True).tap();expect(row).to_contain_text('Poll closed');assert not trigger.count();expect(row.locator('[data-option="0"]')).to_be_disabled()
    assert close(author,mid,question)[1]['message']['change']=='already_closed';assert vote(author,mid,None,0)[0]==409
    closed_ids.append((author,reader,mid))
    report('actual author named confirmation, cancel no write, genuine lost closure receipt and GET-only recovery; existing in-review vote retained',width=w,geometry=rect)
    # Room owner is conversation creator, but not poll author; reader has no
    # close button. No native privilege expansion from moderator.
    q=page(reader,w,scheme);q.locator('button[data-conversation="'+group+'"]').click();r=q.locator('[data-msg-id="'+str(mid)+'"]');expect(r).to_contain_text('Poll closed');assert not r.get_by_role('button',name='Close poll',exact=True).count()
    other=create(author,group,'Another open poll '+str(w));expect(q.locator('[data-msg-id="'+str(other)+'"]')).to_be_visible(timeout=30000);assert not q.locator('[data-msg-id="'+str(other)+'"]').get_by_role('button',name='Close poll',exact=True).count()
    # A genuine current poll GET is delayed while its author deletes it
    # through another authorized client. Known deletion cannot reactivate Close.
    extra=create(author,group,'Deleted before review '+str(w))
    extra_row=p.locator('[data-msg-id="'+str(extra)+'"]');expect(extra_row).to_be_visible(timeout=30000)
    held=[]
    def hold_get(r):
     if r.request.method=='GET' and not held:
      result=r.fetch();assert result.status==200;held.append((r,result))
     else:r.continue_()
    p.route('**/api/v1/messages/'+str(extra)+'?*',hold_get);extra_row.get_by_role('button',name='Close poll',exact=True).tap()
    stale=p.get_by_role('dialog',name='Close poll?');expect(stale).to_be_visible()
    for _ in range(100):
     if held:break
     p.wait_for_timeout(20)
    assert len(held)==1;assert req(author,'DELETE','/messages/'+str(extra))[0]==200
    expect(extra_row).not_to_be_visible(timeout=30000)
    rr,rs=held[0];rr.fulfill(response=rs);expect(stale.get_by_role('status')).to_contain_text('no longer in the current conversation view');expect(stale.get_by_role('button',name='Close poll',exact=True)).to_be_disabled()
    assert not extra_row.count() and len(posts)==1
    stale.get_by_role('button',name='Close',exact=True).tap();p.unroute('**/api/v1/messages/'+str(extra)+'?*',hold_get)
    report('genuine delayed current poll read cannot restore locally known deleted poll or enable Close',width=w)
    # Current removed author loses all scope, cannot close their old poll.
    s.owner_api('DELETE','/chat-groups/'+group+'/members/'+aid);assert close(author,other,'Another open poll '+str(w))[0]==404
    report('reader and workspace/group owner do not gain poll-author authority; removed author cannot close',width=w)
    # Keep one room poll for previous writer compatibility (removed author is
    # still a room member, just not in the group).
    roommid=create(author,'room','Manual old writer '+str(w));assert vote(reader,roommid,None,1)[0]==200 and close(author,roommid,'Manual old writer '+str(w))[0]==200
    closed_ids[-1]=(author,reader,roommid);p.close();q.close()
   author,reader,mid=closed_ids[-1]
   deadline=(datetime.now(timezone.utc)+timedelta(seconds=4)).isoformat().replace('+00:00','Z');timed=create(author,'room','Timed poll',deadline);assert vote(reader,timed,None,0)[0]==200;time.sleep(5)
   import sqlite3
   def latch():
    with sqlite3.connect('file:'+str(s.data/'openmoot.db')+'?mode=ro',uri=True) as db:return json.loads(db.execute('SELECT poll_json FROM messages WHERE id=?',(timed,)).fetchone()[0])['closed']
   assert not latch() and close(author,timed,'Timed poll')[1]['message']['change']=='already_closed' and latch()
   assert vote(reader,timed,0,None)[0]==409 and poll(reader,timed)['my_vote']==0
   report('actual timed closure remains final, manual close reports already closed, vote retained')
   # Two authorized native operations race on one poll using the real server;
   # final result conforms to the serialized close/vote ordering.
   race=create(author,'room','Concurrent poll')
   with concurrent.futures.ThreadPoolExecutor(2) as ex:
    f=ex.submit(close,author,race,'Concurrent poll');g=ex.submit(vote,reader,race,None,1);cl=f.result();vo=g.result()
   assert cl[0]==200 and vo[0] in (200,409);pr=poll(reader,race);assert pr['closed'] and pr['my_vote']==(1 if vo[0]==200 else None)
   report('real close/vote concurrent operations produce only a serialized accepted-before-close or rejected-after-close ordering',vote_status=vo[0])
   if a.previous:
    s.stop();s.binary=a.previous;s.start()
    assert poll(reader,mid)['closed'] and poll(reader,mid)['my_vote']==1
    assert req(reader,'POST','/messages/'+str(mid)+'/vote',{'option':1})[0]==409
    legacy=create(author,'room','Legacy new poll');assert req(reader,'POST','/messages/'+str(legacy)+'/vote',{'option':0})[0]==200
    s.stop();s.binary=a.binary;s.start();assert poll(reader,legacy)['my_vote']==0 and close(author,legacy,'Legacy new poll')[0]==200
    report('previous exact public writer reads stored manual closure, rejects legacy toggle; its new poll remains closable by final writer')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
