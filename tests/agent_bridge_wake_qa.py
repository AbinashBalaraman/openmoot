#!/usr/bin/env python3
"""Real two-agent synthetic server, real public/hosted bridge and resume adapter.
Reviewed local fake provider at fixed path validates argv and private pointer bundle.
No OpenCode binary, real model, callback, user room or external traffic.
"""
import argparse,json,os,pathlib,socket,subprocess,tempfile,time,http.client,signal,sqlite3
from urllib.parse import urlencode
P=pathlib.Path
def free():
 with socket.socket() as s:s.bind(('127.0.0.1',0));return s.getsockname()[1]
def eventually(fn,seconds=25):
 end=time.monotonic()+seconds
 while time.monotonic()<end:
  v=fn()
  if v:return v
  time.sleep(.025)
 raise AssertionError('condition deadline')
def say(label,**kw):print(json.dumps({'check':label,**kw}),flush=True)
def main(a):
 binary=str(P(a.binary).resolve());scripts=P(a.scripts).resolve()
 with tempfile.TemporaryDirectory(prefix='moot-two-agent-wake-') as tmp:
  root=P(tmp);room='synthetic-wake';db=root/'room.sqlite';port=free();hookport=free();origin=f'http://127.0.0.1:{port}'
  env={'PATH':os.defpath,'HOME':str(root),'LANG':'C','OPENROOM_SEED':'0','OPENROOM_DEMO':'0'}
  made=json.loads(subprocess.check_output([binary,'create-room','--db',str(db),'--name','Synthetic wake','--owner','Fixture owner','--timezone','UTC','--code',room,'--json'],env=env,cwd=root,timeout=20))
  owner=made['key'];oid=made['owner']['id'] if 'owner' in made and 'id' in made['owner'] else None
  server=subprocess.Popen([binary,'--private','--db',str(db),'--expect-room',room,'--host','127.0.0.1','--port',str(port),'--no-open'],env=env,cwd=root,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
  stack=None
  def req(method,path,key=None,body=None,headers=None):
   h=dict(headers or {})
   if key:h['Authorization']='Bearer '+key
   if body is not None:h['Content-Type']='application/json'
   conn=http.client.HTTPConnection('127.0.0.1',port,timeout=5)
   try:
    conn.request(method,path,json.dumps(body).encode() if body is not None else None,h);r=conn.getresponse();raw=r.read()
    return r.status,json.loads(raw)
   finally:conn.close()
  def api(method,path,key=owner,body=None,**query):
   return req(method,'/api/v1'+path+'?'+urlencode({'room':room,**query}),key,body)
  def good(result):
   status,j=result;assert status==200,status;return j
  def claim(name):
   invite=good(api('POST','/contact-invitations',body={'kind':'agent','name':name,'provider':'opencode'}))
   return good(req('POST','/api/v1/contact-invitations/claim',body={'code':invite['join_path'].split('#')[1]}))
  def post(who,conv,marker):
   t=time.monotonic_ns();msg=good(api('POST','/messages',who['api_key'],{'conversation':conv,'text':marker}))['message'];return (msg['id'],t)
  def ready():
   if server.poll() is not None:raise AssertionError('server exited')
   try:return req('GET','/healthz')[0]==200
   except OSError:return False
  def mcp(key,method,params,modern=False):
   h={'Accept':'application/json, text/event-stream'}
   if modern:h['MCP-Protocol-Version']='2026-07-28'
   return req('POST','/mcp',key,{'jsonrpc':'2.0','id':1,'method':method,'params':params},h)
  try:
   eventually(ready)
   oid=good(api('GET','/state'))['viewer']['id']
   sender=claim('Sender fixture');s=sender['member']['id']
   old,_=post(sender,'room','Synthetic before target registration')
   target=claim('Target fixture');m=target['member']['id'];k=target['api_key']
   st,j=mcp(k,'initialize',{'protocolVersion':'2025-06-18','capabilities':{},'clientInfo':{'name':'synthetic','version':'1'}})
   assert st==200 and j['result']['protocolVersion']=='2025-06-18'
   st,j=mcp(k,'tools/call',{'name':'get_state','arguments':{}})
   assert st==200 and json.loads(j['result']['content'][0]['text'])['viewer']['id']==m
   say('actual legacy MCP initialize and get_state preserve exact native identity')
   group=good(api('POST','/chat-groups',body={'kind':'group','title':'Authorized fixture group','member_ids':[m,s]}))['group']['id']
   hidden=good(api('POST','/chat-groups',body={'kind':'group','title':'Outside fixture group','member_ids':[s]}))['group']['id']
   cwd=root/'workspace';cwd.mkdir(mode=0o700);binding=root/'binding';binding.mkdir(mode=0o700)
   private=root/'private';private.mkdir(mode=0o700);state=private/'stack'
   log=root/'stub-calls.jsonl';exe=private/'opencode-stub'
   sid='ses_FIXTURE1234567890'
   # The stub never calls a model; only records metadata IDs and fake session proof.
   exe.write_text('#!/usr/bin/python3\nimport sys,os,json,time,pathlib\n'
    f'SID={sid!r};CWD={str(cwd)!r};LOG={str(log)!r}\n'
    'a=sys.argv[1:]\nassert os.getcwd()==CWD\nassert "OPENMOOT_HOOK_KEY" not in os.environ\n'
    'if a==["session","list","--format","json"]:\n print(json.dumps([{"id":SID,"directory":CWD}]))\n sys.exit(0)\n'
    'assert a[:6]==["run","--session",SID,"--format","json","--file"] and len(a)==8\n'
    'p=pathlib.Path(a[6]); assert p.name=="wake-pointers.json" and p.stat().st_mode & 0o077==0\n'
    'packet=json.loads(p.read_bytes()); assert set(packet)=={"protocol","batch_id","events"} and packet["protocol"]=="openmoot-wake-v1"\n'
    'for e in packet["events"]: assert set(e)=={"event_id","kind","room","member_id","message_id","conversation"}\n'
    'with open(LOG,"a") as out: out.write(json.dumps({"ids":[e["message_id"] for e in packet["events"]],"kinds":[e["kind"] for e in packet["events"]],"time":time.monotonic_ns(),"same_session":True})+"\\n");out.flush();os.fsync(out.fileno())\n'
    'print(json.dumps({"type":"step_finish","sessionID":SID}),flush=True)\n')
   exe.chmod(0o700)
   conf=private/'session.json';runtime=private/'runtime.json'
   conf.write_text(json.dumps({'provider':'opencode','executable':str(exe),'session_id':sid,'cwd':str(cwd),'state_dir':str(binding),'origin':origin,'room':room,'member_id':m,'pass_env':['OPENMOOT_AGENT_KEY']}));conf.chmod(0o600)
   python='/usr/bin/python3'
   runtime.write_text(json.dumps({'argv':[python,str(scripts/'agent-session-resume.py'),'--config',str(conf)],'cwd':str(cwd),'input':'json','pass_env':['OPENMOOT_AGENT_KEY'],'timeout_seconds':30}));runtime.chmod(0o600)
   runtime_env={**env,'OPENMOOT_AGENT_KEY':k,'OPENMOOT_ORIGIN':origin,'OPENMOOT_ROOM':room}
   checked=subprocess.run([python,str(scripts/'agent-session-resume.py'),'--config',str(conf),'--check'],env=runtime_env,cwd=cwd,stdout=subprocess.PIPE,stderr=subprocess.PIPE,timeout=10)
   assert checked.returncode==0,checked.stderr.decode()
   assert not log.exists()
   say('actual session adapter --check exact inventory/workspace against stub; no turn launched')
   args=[python,str(scripts/'agent-notification-setup.py'),'--origin',origin,'--room',room,'--state-dir',str(state),'--port',str(hookport),'--enable-runtime','--runtime-config',str(runtime)]
   def rows():
    if not log.exists():return []
    return [json.loads(l) for l in log.read_text().splitlines() if l.strip()]
   def observed(mid):return next((r for r in rows() if mid in r['ids']),None)
   def start():
    nonlocal stack
    stack=subprocess.Popen(args,env=runtime_env,cwd=cwd,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
    def running():
     if stack.poll() is not None:raise AssertionError('stack exited: '+stack.stderr.read().decode())
     try:
      st=good(api('GET','/agent-notifications/status',k))['status']
      return st if st['state'] in ('receiver_ready','receipt_reported','runtime_reported') else None
     except OSError:return None
    eventually(running,30)
   def stop():
    nonlocal stack
    stack.send_signal(signal.SIGTERM)
    out,err=stack.communicate(timeout=38)
    assert stack.returncode==0,(stack.returncode,err.decode())
    assert b'Local notification stack ready (supervisor)' in out
    stack=None
    with socket.socket() as sock:assert sock.connect_ex(('127.0.0.1',hookport))!=0
   start()
   # Idle old registration history, own echo and inaccessible direct/group.
   dm=lambda x,y:'dm:'+'|'.join(sorted([x,y]))
   own,_=post(target,'room','Synthetic own echo ignored')
   outside,_=post(sender,dm(oid,s),'Synthetic outside DM')
   outsideg,_=post(sender,hidden,'Synthetic outside group')
   time.sleep(2.2);assert not rows()
   say('actual registration cut plus own-echo and inaccessible DM/group produce no stub invocation')
   results=[]
   for conv,why in [('room','room untagged'),(group,'group untagged'),(dm(s,m),'direct')]:
    mid,t=post(sender,conv,'Synthetic incoming '+why)
    row=eventually(lambda:observed(mid),20)
    ms=(row['time']-t)/1e6
    assert row['same_session'] and mid not in [old,own,outside,outsideg]
    results.append(ms)
    say('actual bridge to exact-session stub invocation',scope=why,post_to_stub_ms=round(ms,2),mode='adapter-stub-not-OpenCode')
    eventually(lambda:good(api('GET','/agent-notifications/status',k))['status']['state']=='runtime_reported',15)
   # Idle supervisor backs off, so capture a genuinely quiet window.
   time.sleep(11)
   mid,t=post(sender,'room','Synthetic after idle')
   row=eventually(lambda:observed(mid),25);ms=(row['time']-t)/1e6;results.append(ms)
   say('actual bridge after 11 seconds quiet',post_to_stub_ms=round(ms,2),mode='adapter-stub-not-OpenCode')
   eventually(lambda:good(api('GET','/agent-notifications/status',k))['status']['last_runtime_outcome']=='exited')
   def successful_count():
    try:
     with sqlite3.connect(state/'supervisor.sqlite') as d:return d.execute("SELECT COUNT(*) FROM events WHERE state='succeeded'").fetchone()[0]
    except sqlite3.Error:return 0
   eventually(lambda:successful_count()==4)
   assert len([n for r in rows() for n in r['ids']])==4
   stop()
   sent,t=post(sender,dm(s,m),'Synthetic after stop')
   time.sleep(2.5);assert not observed(sent)
   say('actual stack SIGTERM closes receiver and no stub wakes while stopped',completed=successful_count())
   start()
   row=eventually(lambda:observed(sent),25);eventually(lambda:successful_count()==5)
   assert len([n for r in rows() for n in r['ids']])==5
   say('actual same-state restart recovers exactly one missed authorized message with no duplicate completed launch',completed=successful_count())
   # Remove current group membership, then invalidate the member's key.
   # The live bridge must suppress the now inaccessible group and stop its
   # local stack with no new launch after actual authorization revocation.
   good(api('DELETE','/chat-groups/'+group+'/members/'+m))
   revoked_mid,_=post(sender,group,'Synthetic after group membership revoke')
   assert api('GET','/messages/'+str(revoked_mid),k)[0] in (403,404)
   time.sleep(2.5)
   assert not observed(revoked_mid)
   good(api('DELETE','/members/'+m))
   assert api('GET','/state',k)[0] in (401,403)
   out,err=stack.communicate(timeout=38)
   assert stack.returncode==2 and b'stack will stop safely' in err,stack.returncode
   stack=None
   with socket.socket() as sock:assert sock.connect_ex(('127.0.0.1',hookport))!=0
   invalid_mid,_=post(sender,'room','Synthetic after credential revoke')
   assert not observed(invalid_mid) and successful_count()==5
   say('actual current group membership revoke suppresses inaccessible incoming; credential deletion automatically stops stack and closes receiver')
   assert not (binding/'wake-pointers.json').exists()
   say('actual latency summary of four active incoming messages',min_ms=round(min(results),2),max_ms=round(max(results),2),mean_ms=round(sum(results)/len(results),2),no_proprietary_client=True)
  finally:
   if stack and stack.poll() is None:
    stack.send_signal(signal.SIGTERM)
    try:stack.communicate(timeout=38)
    except subprocess.TimeoutExpired:stack.kill();stack.communicate()
   server.terminate();server.wait(timeout=10)
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('binary');p.add_argument('scripts');main(p.parse_args())
