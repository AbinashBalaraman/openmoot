#!/usr/bin/env python3
"""Real numerical-loopback receiver, synthetic hook and pointers, no agent model."""
import argparse,concurrent.futures,http.client,json,os,pathlib,socket,sqlite3,subprocess,tempfile,time
P=pathlib.Path
def check(label,**kw):print(json.dumps({'check':label,**kw}),flush=True)
def main(script):
 with tempfile.TemporaryDirectory(prefix='moot-receiver-wait-') as tmp:
  root=P(tmp);db=root/'receiver.sqlite';secret='fixture-only-hook-secret-not-real-key'
  with socket.socket() as sock:sock.bind(('127.0.0.1',0));port=sock.getsockname()[1]
  proc=subprocess.Popen(['/usr/bin/python3',str(P(script).resolve()),'--port',str(port),'--db',str(db),'--max-pending','1'],env={'PATH':os.defpath,'HOME':tmp,'OPENMOOT_HOOK_KEY':secret},stdout=subprocess.PIPE,stderr=subprocess.PIPE,cwd=root)
  def req(path,body=None,token=secret,timeout=10):
   conn=http.client.HTTPConnection('127.0.0.1',port,timeout=timeout)
   try:
    h={'Authorization':'Bearer '+token,'Content-Type':'application/json'}
    conn.request('POST' if body is not None else 'GET',path,json.dumps(body).encode() if body is not None else None,h)
    r=conn.getresponse();return r.status,json.loads(r.read())
   finally:conn.close()
  def event(i):
   return {'event_id':f'openmoot:fixture:m-target:message:{i}','kind':'group_message','room':'fixture','member_id':'m-target','message_id':i,'conversation':'room'}
  try:
   deadline=time.monotonic()+5
   while time.monotonic()<deadline:
    assert proc.poll() is None
    try:
     if req('/events')==(200,{'events':[]}):break
    except OSError:pass
    time.sleep(.025)
   else:raise AssertionError('receiver readiness')
   assert req('/events?wait=8',token='bad')==(401,{})
   assert req('/notify',event(1),token='bad')==(401,{})
   for path in ('/events?wait=-1','/events?wait=9','/events?wait=1&wait=2','/events?wait=abc','/events?token=fixture'):
    assert req(path)==(400,{})
   check('authenticated wait and strict bounded query; old immediate endpoint unchanged')
   with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
    def waiter():
     begin=time.monotonic();result=req('/events?wait=8');return time.monotonic(),result,begin
    future=pool.submit(waiter)
    time.sleep(.15)
    assert req('/events?wait=2')==(503,{})
    assert req('/events')==(200,{'events':[]})
    start=time.monotonic();assert req('/notify',event(1))==(200,{'accepted':True})
    finished,result,begin=future.result(timeout=3)
    assert result==(200,{'events':[event(1)]}) and 0<=finished-start<3 and finished-begin<8
    with sqlite3.connect(db) as reader:
     assert json.loads(reader.execute("SELECT payload FROM notifications WHERE event_id=?",(event(1)['event_id'],)).fetchone()[0])==event(1)
    check('actual one held wait receives concurrent committed pointer; second wait refused but immediate GET/POST remain available',notify_to_wait_return_ms=round((finished-start)*1000,3))
   assert req('/events?wait=8')==(200,{'events':[event(1)]})
   assert req('/notify',event(1))==(200,{'accepted':True})
   assert req('/notify',{**event(1),'conversation':'different'})==(409,{'accepted':False})
   assert req('/notify',event(2))==(503,{'accepted':False})
   assert req('/ack',{'event_id':event(1)['event_id']})==(200,{'accepted':True})
   assert req('/notify',event(1))==(200,{'accepted':True})
   assert req('/events')==(200,{'events':[]})
   check('actual dedup tombstone, conflicting duplicate, bounded queue retry, old ack and GET unchanged')
   begin=time.monotonic();assert req('/events?wait=1')==(200,{'events':[]});duration=time.monotonic()-begin
   assert .95<=duration<2.5;check('actual empty wait blocks at bounded deadline without immediate empty spin',wait_ms=round(duration*1000,3))
   # Cancel a disconnected HTTP wait. The single waiter is reclaimed by
   # the explicit bounded deadline; no SQLite write/read lock is retained.
   with socket.create_connection(('127.0.0.1',port)) as canceled:
    canceled.sendall(f'GET /events?wait=1 HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {secret}\r\nConnection: close\r\n\r\n'.encode())
    time.sleep(.12)
   time.sleep(1.05);assert req('/events?wait=0')==(200,{'events':[]})
   begin=time.monotonic();assert req('/events?wait=1')==(200,{'events':[]});assert time.monotonic()-begin>=.95
   check('disconnected wait releases bounded waiter; subsequent wait works')
   # Eight deliberately idle local sockets hit the connection cap. A ninth
   # cannot create an unmanaged worker; closing sockets recovers the service.
   slow=[socket.create_connection(('127.0.0.1',port),timeout=2) for _ in range(8)]
   try:
    time.sleep(.2)
    with socket.create_connection(('127.0.0.1',port),timeout=2) as extra:
     extra.settimeout(2)
     try:extra.sendall(b'GET /events HTTP/1.0\r\n\r\n');assert extra.recv(16)==b''
     except (ConnectionResetError,BrokenPipeError):pass
   finally:
    for s in slow:s.close()
   deadline=time.monotonic()+3
   while time.monotonic()<deadline:
    try:
     if req('/events')==(200,{'events':[]}):break
    except (OSError,http.client.HTTPException):pass
    time.sleep(.05)
   else:raise AssertionError('connection capacity did not recover')
   check('bounded eight local connections; excess refused and capacity recovered')
  finally:
   proc.terminate();proc.communicate(timeout=10)
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('script');main(p.parse_args().script)
