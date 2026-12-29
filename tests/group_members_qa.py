#!/usr/bin/env python3
"""Actual standalone member grant disclosure and read-only publishing controls."""
import argparse,json,tempfile
from pathlib import Path
from urllib.parse import urlencode
from playwright.sync_api import sync_playwright,expect
from contact_invitation_navigation_qa import Installation

def main(a):
 a.out.mkdir(parents=True,exist_ok=True)
 def report(name,**kw):print(json.dumps(dict(check=name,**kw)),flush=True)
 with tempfile.TemporaryDirectory(prefix='public-group-grant-') as tmp,sync_playwright() as pw:
  s=Installation(a.binary,tmp);s.start()
  try:
   b=pw.chromium.launch(executable_path=str(a.chromium.resolve()),args=['--no-sandbox','--disable-dev-shm-usage','--disable-background-networking','--no-proxy-server'])
   owner=b.new_page(viewport={'width':390,'height':844},has_touch=True,is_mobile=True)
   owner.goto(s.origin+'/');owner.get_by_label('Workspace name').fill('Fixture group workspace');owner.get_by_label('Your name').fill('Fixture owner');owner.get_by_label('Time zone').fill('UTC');owner.get_by_label('One-time setup code').fill((s.data/'setup-code').read_text().strip());owner.get_by_role('button',name='Create workspace').click()
   expect(owner.get_by_role('heading',name='Chats',exact=True)).to_be_visible(timeout=25000);s.owner=json.loads((s.data/'owner-access.json').read_text())
   def person(name):
    inv=s.invite(name,kind='human');st,raw=s.request('POST','/api/v1/contact-invitations/claim',{'code':inv['join_path'].split('#')[1]});assert st==200;return json.loads(raw)
   def req(who,method,path,body=None,**query):
    st,raw=s.request(method,'/api/v1'+path+'?'+urlencode({'room':s.owner['room_code'],**query}),body,who['api_key']);return st,json.loads(raw)
   def group_info(who,g):
    st,r=req(who,'GET','/chat-groups/'+g);assert st==200;return r['group']
   def page(who,width,scheme):
    p=b.new_page(viewport={'width':width,'height':820},has_touch=True,is_mobile=True,color_scheme=scheme);p.set_default_timeout(25000);p.goto(s.origin+'/');p.locator('#connect-room').fill(s.owner['room_code']);p.locator('#connect-key').fill(who['api_key']);p.locator('form[data-form=connect] button[type=submit]').click();expect(p.locator('.moot-chat-list')).to_be_visible();return p
   def open_chat(p,g,name):
    p.locator('button[data-conversation="'+g+'"]').click();expect(p.locator('#moot-thread-title')).to_have_text(name)
   def open_add(p,name,kind):
    p.locator('#moot-thread-info').tap();dlg=p.get_by_role('dialog',name=name,exact=True);expect(dlg).to_be_visible();label='Add subscribers' if kind=='channel' else 'Add members';dlg.get_by_role('button',name=label).tap();f=p.get_by_role('dialog',name=label);expect(f).to_be_visible();return f
   def menu(p,mid):
    row=p.locator('[data-msg-id="'+str(mid)+'"]');row.locator('.msg-text').tap();return row.locator('.moot-message-menu')
   for width,scheme in ((320,'dark'),(390,'light')):
    maker=person('Publisher '+str(width));reader=person('Later Contact '+str(width));cid=reader['member']['id'];creator=maker['member']['id']
    def create(kind,title,ids):
     st,r=req(maker,'POST','/chat-groups',{'kind':kind,'title':title,'member_ids':ids});assert st==200;return r['group']['id']
    channel=create('channel','News '+str(width),[]);group=create('group','Project '+str(width),[cid])
    st,r=req(maker,'POST','/messages',{'conversation':channel,'text':'Retained announcement','client_message_id':'notice-'+str(width)});assert st==200;notice=r['message']['id']
    st,r=req(maker,'POST','/messages',{'conversation':channel,'poll':{'question':'Read the announcement?','options':['Yes','No']}});assert st==200;poll=r['message']['id']
    st,r=req(reader,'POST','/messages',{'conversation':group,'text':'Own retained message','client_message_id':'own-'+str(width)});assert st==200;own=r['message']['id']
    assert req(reader,'GET','/messages',conversation=channel)[0]==404
    p=page(maker,width,scheme);writes=[];p.on('request',lambda r:writes.append(r.post_data_json) if r.method=='POST' and '/chat-groups/'+channel+'/members?' in r.url else None)
    open_chat(p,channel,'News '+str(width));f=open_add(p,'News '+str(width),'channel');label=f.get_by_role('button',name='Add subscribers');expect(f.locator('.moot-group-target')).to_have_text('To News '+str(width));expect(f).to_contain_text('New subscribers can read its retained messages');expect(label).to_be_disabled()
    f.locator('input[value="'+cid+'"]').tap();expect(f.locator('.moot-group-selected')).to_have_text('1 selected: Later Contact '+str(width));expect(label).to_be_enabled()
    p.screenshot(path=str(a.out/f'add-{width}.png'));label.tap();expect(f).not_to_be_visible();assert group_info(maker,channel)['member_ids']==sorted([creator,cid]) or set(group_info(maker,channel)['member_ids'])=={creator,cid};assert writes==[{'member_ids':[cid]}]
    assert req(reader,'GET','/messages',conversation=channel)[0]==200
    report('named exact grant with disclosure and selected contact, one actual native grant',width=width)
    # Title changed in another legitimate creator session while selecting.
    another=person('Another '+str(width));aid=another['member']['id']
    f=open_add(p,'News '+str(width),'channel');f.locator('input[value="'+aid+'"]').tap()
    assert req(maker,'PATCH','/chat-groups/'+channel,{'expected_title':'News '+str(width),'title':'New title '+str(width)})[0]==200
    f.get_by_role('button',name='Add subscribers').tap();expect(f.get_by_role('status')).to_contain_text('changed');expect(f.get_by_role('button',name='Add subscribers')).to_be_disabled();assert len(writes)==1 and aid not in group_info(maker,channel)['member_ids']
    f.get_by_role('button',name='Close').tap();expect(p.locator('#moot-thread-title')).to_have_text('New title '+str(width),timeout=30000)
    report('stale named target review blocks grant before write',width=width)
    # Real lost acknowledgement: one native grant commits, browser sees failure.
    lost=[]
    def lose_ack(route):
     if route.request.method=='POST' and not lost:
      result=route.fetch();assert result.status==200;lost.append(1);route.abort('failed')
     else:route.continue_()
    p.route('**/api/v1/chat-groups/'+channel+'/members?*',lose_ack)
    f=open_add(p,'New title '+str(width),'channel');f.locator('input[value="'+aid+'"]').tap();f.get_by_role('button',name='Add subscribers').tap()
    expect(f.get_by_role('status')).to_contain_text('Add not confirmed');expect(f.get_by_role('button',name='Add subscribers')).to_be_disabled()
    assert lost==[1] and len(writes)==2 and aid in group_info(maker,channel)['member_ids']
    f.get_by_role('button',name='Close').tap();p.unroute('**/api/v1/chat-groups/'+channel+'/members?*',lose_ack)
    f=open_add(p,'New title '+str(width),'channel');assert not f.locator('input[value="'+aid+'"]').count();assert len(writes)==2;f.get_by_role('button',name='Close').tap()
    # Actual group creator can grant member history, same named disclosure.
    p.get_by_role('button',name='Back to Chats').tap();open_chat(p,group,'Project '+str(width));f=open_add(p,'Project '+str(width),'group')
    expect(f.locator('.moot-group-target')).to_have_text('To Project '+str(width));expect(f).to_contain_text('New members can read its retained messages')
    f.locator('input[value="'+aid+'"]').tap();expect(f.locator('.moot-group-selected')).to_have_text('1 selected: Another '+str(width))
    f.get_by_role('button',name='Add members').tap();expect(f).not_to_be_visible();assert aid in group_info(maker,group)['member_ids']
    assert req(another,'GET','/messages',conversation=group)[0]==200
    report('actual lost acknowledgement stops retry; reopen current members; named group grant',width=width)
    # Actual subscriber UI: reaction and vote remain available, publishing absent.
    q=page(reader,width,scheme);open_chat(q,channel,'New title '+str(width));expect(q.locator('#moot-compose-text')).to_be_disabled();expect(q.locator('#moot-compose-emoji')).to_be_hidden();expect(q.locator('#moot-compose-attachment')).to_be_hidden();expect(q.locator('#moot-compose-mention')).to_be_hidden();expect(q.locator('#moot-send')).to_be_disabled()
    m=menu(q,notice);assert not m.get_by_role('button',name='Reply',exact=True).count();assert not m.get_by_role('button',name='Edit',exact=True).count();m.get_by_text('React +').tap();m.get_by_role('button',name='React 👍').tap();expect(q.locator('[data-msg-id="'+str(notice)+'"] .reaction-chip')).to_have_attribute('aria-pressed','true')
    q.locator('[data-msg-id="'+str(poll)+'"]').get_by_role('button',name='Yes').tap();expect(q.locator('[data-msg-id="'+str(poll)+'"] .poll-opt.is-mine')).to_contain_text('Yes')
    q.screenshot(path=str(a.out/f'subscriber-{width}.png'))
    report('read-only subscriber has no publishing controls but actual reaction and vote work',width=width)
    q.get_by_role('button',name='Back to Chats').tap();open_chat(q,group,'Project '+str(width));expect(q.locator('#moot-compose-emoji')).to_be_visible()
    m=menu(q,own);expect(m.get_by_role('button',name='Edit',exact=True)).to_be_visible();m.locator('summary').first.tap()
    s.owner_api('DELETE','/members/'+creator)
    expect(q.locator('#moot-compose-text')).to_have_attribute('placeholder','This conversation is read-only',timeout=30000);expect(q.locator('#moot-compose-emoji')).to_be_hidden()
    m=menu(q,own);assert not m.get_by_role('button',name='Edit',exact=True).count();assert not m.get_by_role('button',name='Reply',exact=True).count();expect(m.get_by_role('button',name='Delete',exact=True)).to_be_visible()
    assert req(reader,'PATCH','/messages/'+str(own),{'text':'Not permitted'})[0]==403
    assert req(reader,'DELETE','/messages/'+str(own))[0]==200
    report('creator-gone group controls refresh; own edit unavailable, existing own delete preserved',width=width)
    p.close();q.close()
   b.close()
  finally:s.stop()
if __name__=='__main__':
 p=argparse.ArgumentParser(description=__doc__);p.add_argument('binary',type=Path);p.add_argument('--chromium',type=Path,required=True);p.add_argument('--out',type=Path,required=True);main(p.parse_args())
