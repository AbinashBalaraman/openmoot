#!/usr/bin/env python3
"""Actual public poll expected/desired state and lost-receipt recovery."""
import argparse,json,tempfile,base64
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
   owner=b.new_page(viewport={'width':390,'height':820},has_touch=True,is_mobile=True);owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Fixture poll workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click();expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,r=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(r)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   reader=person('Search reader');peer=person('Older file peer');outsider=person('Private contact');rid=reader['member']['id'];pid=peer['member']['id']
   group=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Project planning','member_ids':[rid]})['group']['id'];channel=s.owner_api('POST','/chat-groups',{'kind':'channel','title':'Announcements','member_ids':[rid]})['group']['id'];hidden=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Private decoy','member_ids':[outsider['member']['id']]})['group']['id']
   dm='dm:'+'|'.join(sorted([rid,pid]));term='quarterly_10%_தமிழ்';name=term+'.txt';caption='Separate caption \\ review';payload='PAYLOAD-ONLY-UNIQUE'
   def send(who,conv,n,c,cid,extra=None):
    st,res=req(who,'POST','/chat-attachments',{'conversation':conv,'name':n,'text':c,'data_base64':base64.b64encode(payload.encode()).decode(),'client_message_id':cid,**(extra or {})});assert st==200,(st,res);return res['message']['id']
   def search(q=term,before=None,who=reader,limit=20):
    return req(who,'GET','/search/all-files',q=q,limit=limit,**({'before':before} if before is not None else {}))
   rm=send(s.owner,'room',name,'Room distinct caption','room-file');gm=send(s.owner,group,name,caption,'group-file');dmfile=send(peer,dm,name,caption,'direct-file');expected={rm,gm,dmfile}
   for n in range(32):
    contact=person('Recent contact '+str(n));conv='dm:'+'|'.join(sorted([rid,contact['member']['id']]));assert req(contact,'POST','/messages',{'conversation':conv,'text':'Recent chat '+str(n)})[0]==200
   for n in range(24):
    conv=group if n%2 else channel;expected.add(send(s.owner,conv,term.upper()+'.txt','Additional caption '+str(n),'file-'+str(n)))
   for n in range(55):s.owner_api('POST','/messages',{'conversation':group,'text':'Later ordinary post '+str(n)})
   hd=send(s.owner,hidden,name,'Hidden group file','hidden-group');hconv='dm:'+'|'.join(sorted([outsider['member']['id'],pid]));hdm=send(outsider,hconv,name,'Hidden DM file','hidden-direct')
   wildcard=send(s.owner,'room','quarterlyX10ABCதமிழ்.txt','Wildcard decoy','wildcard');ordinary=s.owner_api('POST','/messages',{'text':term+' plain text not file'})['message']['id']
   deleted=send(s.owner,'room',name,'Deleted file','deleted');s.owner_api('DELETE','/messages/'+str(deleted));departed=person('Departed peer');dconv='dm:'+'|'.join(sorted([rid,departed['member']['id']]));gone=send(departed,dconv,name,'Departed file','gone');s.owner_api('DELETE','/members/'+departed['member']['id'])
   voice=send(s.owner,group,'internal-generated-voice.webm','Ordinary voice caption','voice',{'data_base64':(Path(__file__).parent/'fixtures/voice-note-chromium-silence.b64').read_text().strip(),'voice_note':{'mime_type':'audio/webm;codecs=opus','duration_ms':1600}})
   st,first=search();assert st==200 and len(first['hits'])==20 and first['next_before']==first['hits'][-1]['id'];st,second=search(before=first['next_before']);assert st==200 and second['next_before'] is None
   hits=first['hits']+second['hits'];ids=[h['id'] for h in hits];assert ids==sorted(expected,reverse=True) and not ({hd,hdm,wildcard,ordinary,deleted,gone}&set(ids));assert all(h['file_name'].lower()==name.lower() and h['file_size']==len(payload) for h in hits)
   for h in hits:assert set(h)=={'id','conversation','kind','title','peer_id','author','created_at','text','file_name','file_size'}
   assert payload not in json.dumps(hits) and base64.b64encode(payload.encode()).decode() not in json.dumps(hits);assert search(q=payload)[1]['hits']==[]
   assert {h['id'] for h in search(q=caption)[1]['hits']}=={gm,dmfile};assert search(before=0)[0]==400 and search(limit=21)[0]==400
   assert search(q='internal-generated-voice')[1]['hits']==[]
   vh=search(q='Ordinary voice caption')[1]['hits'];assert len(vh)==1 and vh[0]['id']==voice and vh[0]['file_name']=='Voice message' and 'internal-generated' not in json.dumps(vh)
   report('native filename/caption literal 27 exact scoped matches, pages20+7; no nonfile/hidden/revoked/deleted/wildcard or payload; visible voice label only')
   def page(who,w,scheme):
    p=b.new_page(viewport={'width':w,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();return p
   def open_files(p,q=term):
    p.get_by_role('button',name='Search messages in all chats').tap();d=p.get_by_role('dialog',name='Search all chats');expect(d).to_be_visible();d.get_by_role('button',name='Photos & files',exact=True).tap();expect(d.get_by_role('button',name='Photos & files',exact=True)).to_have_attribute('aria-pressed','true');d.locator('#moot-query').fill(q);d.get_by_role('button',name='Search',exact=True).tap();return d
   def result(d,id):return d.locator('#moot-results button[data-id="'+str(id)+'"]')
   for w,scheme in ((320,'dark'),(390,'light')):
    p=page(reader,w,scheme);expect(p.locator('button[data-conversation="'+group+'"]')).to_be_visible();assert not p.locator('button[data-conversation="'+dm+'"]').count();reads=[];payloads=[]
    p.on('request',lambda q:reads.append(q.post_data_json) if q.method=='POST' and '/conversations/read?' in q.url else payloads.append(q.url) if '/chat-attachments/' in q.url and ('/download?' in q.url or '/preview?' in q.url) else None)
    d=open_files(p);expect(d.locator('#moot-results button')).to_have_count(20);expect(d.locator('#moot-results')).to_contain_text('Announcements');expect(d.locator('#moot-results')).to_contain_text(term.upper()+'.txt');assert not reads and not payloads
    p.screenshot(path=str(a.out/f'first-{w}.png'));p.set_viewport_size({'width':w,'height':330});d.get_by_role('button',name='Photos & files',exact=True).scroll_into_view_if_needed();rect=d.get_by_role('button',name='Photos & files',exact=True).bounding_box();assert rect and rect['height']>=44 and rect['y']>=0 and rect['y']+rect['height']<=330,rect;p.screenshot(path=str(a.out/f'modes-short-{w}.png'));p.set_viewport_size({'width':w,'height':820})
    d.get_by_role('button',name='Show older matches').tap();expect(d.locator('#moot-results button')).to_have_count(7);expect(result(d,gm).locator('.om-global-file-name')).to_have_text(name);expect(result(d,dmfile)).to_contain_text('Older file peer');expect(result(d,gm)).to_contain_text(caption);p.screenshot(path=str(a.out/f'older-{w}.png'))
    exact_route='**/api/v1/messages/'+str(gm)+'?*';p.route(exact_route,lambda rr:rr.abort('failed'));result(d,gm).tap();expect(d.locator('#moot-search-status')).to_contain_text('Could not check this message');expect(result(d,gm)).to_be_enabled();assert not reads and not payloads;p.unroute(exact_route);result(d,gm).tap();expect(p.locator('#moot-thread-title')).to_have_text('Project planning');expect(p.locator('[data-msg-id="'+str(gm)+'"]')).to_contain_text(name);assert not reads and not payloads
    p.get_by_role('button',name='Back to search results').tap();d=p.get_by_role('dialog',name='Search all chats');expect(d.get_by_role('button',name='Photos & files',exact=True)).to_have_attribute('aria-pressed','true');expect(result(d,gm)).to_be_focused();result(d,dmfile).tap();expect(p.locator('#moot-thread-title')).to_have_text('Older file peer');expect(p.locator('[data-msg-id="'+str(dmfile)+'"]')).to_contain_text(name);assert not reads and not payloads
    p.get_by_role('button',name='Back to search results').tap();d=p.get_by_role('dialog',name='Search all chats');expect(result(d,dmfile)).to_be_focused();d.locator('#moot-query').fill(caption);d.get_by_role('button',name='Search',exact=True).tap();expect(d.locator('#moot-results button')).to_have_count(2);expect(result(d,gm).locator('.om-global-file-name')).to_have_text(name)
    d.locator('#moot-query').fill('Ordinary voice caption');d.get_by_role('button',name='Search',exact=True).tap();expect(d.locator('#moot-results button')).to_have_count(1);expect(result(d,voice).locator('.om-global-file-name')).to_have_text('Voice message');assert 'internal-generated' not in d.inner_text();result(d,voice).tap();voice_row=p.locator('[data-msg-id="'+str(voice)+'"]');expect(voice_row.locator('.moot-voice-message')).to_be_visible();expect(voice_row.locator('.msg-text')).to_have_text('Ordinary voice caption');voice_row.locator('.msg-text').scroll_into_view_if_needed();caption_rect=voice_row.locator('.msg-text').bounding_box();log_rect=p.locator('.moot-log').bounding_box();assert caption_rect['y']>=log_rect['y']-1 and caption_rect['y']+caption_rect['height']<=log_rect['y']+log_rect['height']+1,(caption_rect,log_rect);assert 'internal-generated' not in voice_row.inner_text() and not payloads and not reads;p.screenshot(path=str(a.out/f'voice-source-{w}.png'));p.get_by_role('button',name='Back to search results').tap();d=p.get_by_role('dialog',name='Search all chats');expect(result(d,voice)).to_be_focused();expect(d.get_by_role('button',name='Photos & files',exact=True)).to_have_attribute('aria-pressed','true');d.locator('#moot-query').fill('internal-generated-voice');d.get_by_role('button',name='Search',exact=True).tap();expect(d.locator('#moot-search-status')).to_contain_text('No matching files');assert not reads and not payloads
    d.get_by_role('button',name='Close',exact=True).tap();p.close();report('ordinary Photos & files both widths, exact old group and off-directory direct source, mode/page return focus, caption and visible voice label, zero automatic payload/ACK',width=w)
   # Held file result is filtered before paint after actual revoke.
   revoke=s.owner_api('POST','/chat-groups',{'kind':'group','title':'Revoked files','member_ids':[rid]})['group']['id'];rev=send(s.owner,revoke,'held-revoke-unique.txt','Distinct private caption','held-revoke');p=page(reader,390,'light');held=[]
   def hold(r):
    real=r.fetch();assert real.status==200;held.append((r,real))
   p.route('**/api/v1/search/all-files?*',hold);d=open_files(p,'held-revoke-unique')
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held and held[0][1].json()['hits'][0]['id']==rev;s.owner_api('DELETE','/chat-groups/'+revoke+'/members/'+rid);rr,rs=held[0];rr.fulfill(response=rs);expect(d.locator('#moot-search-status')).to_contain_text('Some matches are no longer available');assert not result(d,rev).count() and 'Distinct private caption' not in d.inner_text();p.unroute('**/api/v1/search/all-files?*',hold);d.get_by_role('button',name='Close',exact=True).tap();p.close();report('actual authorized file result held past membership revoke cannot paint metadata or caption')
   # Mode switch with old file response held cannot replace newer message scope.
   p=page(reader,390,'light');held=[];p.route('**/api/v1/search/all-files?*',hold);d=open_files(p)
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held;d.get_by_role('button',name='Messages',exact=True).tap();expect(d.get_by_role('button',name='Messages',exact=True)).to_have_attribute('aria-pressed','true');expect(d.locator('#moot-results button')).to_have_count(1);expect(result(d,ordinary)).to_be_visible();rr,rs=held[0]
   try:rr.fulfill(response=rs)
   except Exception as e:assert 'canceled' in str(e).lower() or 'not found' in str(e).lower() or 'invalid' in str(e).lower(),str(e)
   p.wait_for_timeout(200);expect(d.locator('#moot-results button')).to_have_count(1);assert not d.locator('.om-global-file-name').count();d.get_by_role('button',name='Close',exact=True).tap();p.close();report('ordinary Messages mode preserved, delayed old Files result cannot replace newer mode')
   # Exact file deleted after hit, no wrong source/preview.
   p=page(reader,390,'light');d=open_files(p,caption);expect(result(d,gm)).to_be_visible();s.owner_api('DELETE','/messages/'+str(gm));result(d,gm).tap();expect(d.locator('#moot-search-status')).to_contain_text('no longer available');assert not result(d,gm).count();assert not p.locator('[data-msg-id="'+str(gm)+'"]').count();d.get_by_role('button',name='Close',exact=True).tap();p.close();report('exact previously visible deleted file refuses navigation without downloading')
   # Old identity held file response cannot render after switch.
   p=page(reader,390,'light');held=[];p.route('**/api/v1/search/all-files?*',hold);d=open_files(p,caption)
   for _ in range(100):
    if held:break
    p.wait_for_timeout(20)
   assert held and held[0][1].json()['hits'][0]['id']==dmfile;d.get_by_role('button',name='Close',exact=True).tap();p.locator('button[data-action="workspace-menu"]:visible').first.tap();p.get_by_role('button',name='Disconnect this tab').tap();p.get_by_role('button',name='Disconnect',exact=True).tap();expect(p.locator('#connect-room')).to_be_visible();p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(outsider['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();rr,rs=held[0]
   try:rr.fulfill(response=rs)
   except Exception as e:assert 'canceled' in str(e).lower() or 'not found' in str(e).lower() or 'invalid' in str(e).lower(),str(e)
   p.wait_for_timeout(200);assert not p.get_by_role('dialog',name='Search all chats').count();assert caption not in p.locator('.moot-chat-list').inner_text();p.close();report('ordinary current identity switch while private attachment search response held cannot restore old data')
   if a.previous:
    s.stop();s.binary=a.previous;s.start();st,old=req(reader,'GET','/chat-attachments',conversation=dm);assert st==200 and old['attachments'][0]['id']==dmfile
    oldid=send(peer,dm,'Prior-writer-file.txt','Old writer caption','old-file');s.stop();s.binary=a.binary;s.start();assert search(q='Prior-writer-file')[1]['hits'][0]['id']==oldid;report('prior exact public writer existing chat catalogue and same native attachment write, final search sees same DB')
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);p.add_argument('--previous',type=Path);main(p.parse_args())
