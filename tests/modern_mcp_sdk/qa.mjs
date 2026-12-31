/** Actual official SDK client against isolated public Rust server; test-only.
 * No external traffic, OpenCode runtime/model, provider or real workspace.
 */
import assert from 'node:assert/strict';
import {createServer as createTCP} from 'node:net';
import {spawn,spawnSync} from 'node:child_process';
import {mkdtemp,rm,readFile,writeFile} from 'node:fs/promises';
import {readFileSync,statSync,existsSync,chmodSync,writeFileSync,unlinkSync,symlinkSync,linkSync} from 'node:fs';
import {resolve,join} from 'node:path';
import {createHash,createCipheriv,randomBytes} from 'node:crypto';
import {setTimeout as delay} from 'node:timers/promises';
import {Client,StreamableHTTPClientTransport} from '@modelcontextprotocol/client';
import {EventsClientExtension} from '@modelcontextprotocol/client/ext/events';
const binary=resolve(process.argv[2]||'');
const prefix=resolve(process.argv[3]||'.');
const previous=resolve(process.argv[4]||join(prefix,'base.elf'));
const expected=createHash('sha256').update(await readFile(binary)).digest('hex');
const root=await mkdtemp(join(prefix,'synthetic-'));
let native=null;
const checks=[],timings=[],wire=[],serverFrames=[],errors=[],clients=[];
const secrets=new Set();
let seq=0,origin='',nativeOrigin='',room='',owner='',nativeRoomId='';
const now=()=>performance.now();
const bounded=(p,ms=12000)=>Promise.race([p,delay(ms,undefined,{ref:false}).then(()=>{throw Error('fixture deadline')})]);
async function until(test,ms=10000){const deadline=now()+ms;while(now()<deadline){if(test())return;await delay(30)}assert.ok(test(),'condition deadline')}
function pass(name,more={}){checks.push({name,...more});console.log(JSON.stringify({result:'PASS',check:name,...more}))}
async function request(path,key,method='GET',body,signal){
 const url=new URL(path,nativeOrigin);assert.equal(url.origin,nativeOrigin);
 const response=await fetch(url,{method,headers:{...(key?{Authorization:'Bearer '+key}:{}),...(body===undefined?{}:{'Content-Type':'application/json'})},body:body===undefined?undefined:JSON.stringify(body),redirect:'error',signal:signal||AbortSignal.timeout(7000)});
 return {status:response.status,body:await response.json()};
}
async function rest(path,key,method='GET',body,query={}){return request('/api/v1'+path+'?'+new URLSearchParams({room,...query}),key,method,body)}
async function ok(path,key,method='GET',body,query={}){const r=await rest(path,key,method,body,query);assert.equal(r.status,200,'native '+path.split('/')[1]+' '+method);return r.body}
function envelope(method,params={}){return {jsonrpc:'2.0',id:++seq,method,params}}
async function rpc(key,method,params={},signal){
 const r=await request('/mcp',key,'POST',envelope(method,params),signal);return r;
}
async function legacyTool(key,name,args={},signal){
 const r=await rpc(key,'tools/call',{name,arguments:args},signal);
 if(r.status===401||r.status===403)throw Error('Native authorization revoked');
 if(r.status!==200||!r.body.result||r.body.result.isError)throw Error('Native tool not available');
 return r.body.result;
}
async function state(key,signal){return (await legacyTool(key,'get_state',{},signal)).structuredContent}

// Adversarial fixture: reproduce the prior *rejected* client-key-only
// construction. Independently implement test-only HChaCha20 to exercise a
// correctly encrypted chosen cursor, not merely corrupt random bytes.
function hchacha(key,nonce){
 const x=new Uint32Array(16);const words=Buffer.from('expand 32-byte k');for(let i=0;i<4;i++)x[i]=words.readUInt32LE(i*4);
 for(let i=0;i<8;i++)x[4+i]=key.readUInt32LE(i*4);for(let i=0;i<4;i++)x[12+i]=nonce.readUInt32LE(i*4);
 const rot=(v,n)=>(v<<n)|(v>>>(32-n));
 function qr(a,b,c,d){x[a]+=x[b];x[d]=rot(x[d]^x[a],16);x[c]+=x[d];x[b]=rot(x[b]^x[c],12);x[a]+=x[b];x[d]=rot(x[d]^x[a],8);x[c]+=x[d];x[b]=rot(x[b]^x[c],7)}
 for(let i=0;i<10;i++){qr(0,4,8,12);qr(1,5,9,13);qr(2,6,10,14);qr(3,7,11,15);qr(0,5,10,15);qr(1,6,11,12);qr(2,7,8,13);qr(3,4,9,14)}
 const out=Buffer.alloc(32);[0,1,2,3,12,13,14,15].forEach((j,i)=>out.writeUInt32LE(x[j],i*4));return out
}
assert.equal(hchacha(Buffer.from('000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f','hex'),Buffer.from('000000090000004a0000000031415927','hex')).toString('hex'),'82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc');
function clientForge(p,roomId,newAad,serverFixtureKey=null,fixtureTime=Date.now()){
 const prefix=Buffer.from('openmoot:mcp-events:message.created:v1\0');const fields=[roomId,p.id].map(x=>{const b=Buffer.from(x),len=Buffer.alloc(4);len.writeUInt32BE(b.length);return Buffer.concat([len,b])});
 const scope=Buffer.concat([prefix,...fields,...(newAad?[createHash('sha256').update(p.key).digest()]:[])]);
 const key=serverFixtureKey||createHash('sha256').update('OpenMoot native Events cursor key v1\0').update(p.key).digest();
 const nonce=randomBytes(24),plain=Buffer.alloc(17);plain[0]=1;plain.writeBigInt64BE(0n,1);plain.writeBigInt64BE(BigInt(fixtureTime),9);
 const sub=hchacha(key,nonce.subarray(0,16)),iv=Buffer.concat([Buffer.alloc(4),nonce.subarray(16)]);
 const cipher=createCipheriv('chacha20-poly1305',sub,iv,{authTagLength:16});cipher.setAAD(scope,{plaintextLength:plain.length});
 return 'omc1.'+Buffer.concat([nonce,cipher.update(plain),cipher.final(),cipher.getAuthTag()]).toString('base64url')
}
function dbCheck(db,code){const p=spawnSync('python3',['-c',code,db],{encoding:'utf8'});assert.equal(p.status,0,'synthetic database fixture');return p.stdout.trim()}
function keyPath(db){return db+'.mcp-event-key'}
function keyDigest(db){
 const path=keyPath(db),m=statSync(path),key=readFileSync(path);assert.ok(m.isFile()&&m.nlink===1&&(m.mode&0o077)===0&&key.length===32&&!key.equals(Buffer.alloc(32)));
 assert.equal(dbCheck(db,"import sqlite3,sys; c=sqlite3.connect(sys.argv[1]); print(c.execute('SELECT count(*) FROM sqlite_schema WHERE name=?',('mcp_event_cursor_secret',)).fetchone()[0])"),'0');
 return createHash('sha256').update(key).digest('hex')
}
const sdkError=e=>errors.push({type:e?.kind||e?.name||"Error"});
function observeSSE(response,id){
 if(!response.body||!response.headers.get('content-type')?.includes('text/event-stream'))return response;
 let pending='',decoder=new TextDecoder();
 const transform=new TransformStream({transform(chunk,controller){
  pending+=decoder.decode(chunk,{stream:true});
  // Record only fixed message method, correlation, shape/pointer presence;
  // never store raw SSE content, cursor, identities, or secrets.
  let split;
  while((split=/\r?\n\r?\n/.exec(pending))){
   const frame=pending.slice(0,split.index);pending=pending.slice(split.index+split[0].length);
   const data=frame.split(/\r?\n/).filter(l=>l.startsWith('data:')).map(l=>l.slice(5).trimStart()).join('\n');
   if(!data)continue;try{const m=JSON.parse(data),params=m.params||{};
    const methods=['notifications/events/active','notifications/events/event','notifications/events/heartbeat','notifications/events/error','notifications/events/terminated'];
    if(methods.includes(m.method))serverFrames.push({kind:m.method,correlated:params._meta?.['io.modelcontextprotocol/subscriptionId']===id,dataKeys:m.method==='notifications/events/event'?Object.keys(params.data||{}).sort():undefined,cursorType:typeof params.cursor,truncated:m.method==='notifications/events/active'?params.truncated:undefined,code:params.error?.code});
    else if(m.id===id&&m.result)serverFrames.push({kind:'complete',correlated:m.result._meta?.['io.modelcontextprotocol/subscriptionId']===id,resultType:m.result.resultType});
   }catch{}
  }
  controller.enqueue(chunk);
 }});
 return new Response(response.body.pipeThrough(transform),{status:response.status,headers:response.headers});
}
function clientFetch(label){
 return async (input,init)=>{
  const u=new URL(typeof input==='string'||input instanceof URL?String(input):input.url);assert.ok([origin,nativeOrigin].includes(u.origin),'no external client network');
  const h=new Headers(init?.headers);let body;try{body=JSON.parse(init?.body||'')}catch{}
  const r=await fetch(input,{...init,redirect:'error'});
  wire.push({label,method:body?.method??init?.method??null,version:h.get('mcp-protocol-version'),routingMethod:h.get('mcp-method'),routingName:h.get('mcp-name'),metaVersion:body?.params?._meta?.['io.modelcontextprotocol/protocolVersion']??null,status:r.status,mime:r.headers.get('content-type')?.split(';')[0]??null});
  return body?.method==="events/stream"?observeSSE(r,body.id):r;
 }
}
async function connect(key,to,label){
 const events=new EventsClientExtension({onerror:sdkError});
 const client=new Client({name:'openmoot-protocol-fixture',version:'1.0.0'},{versionNegotiation:{mode:'auto'},extensions:[events]});
 client.onerror=sdkError;
 const transport=new StreamableHTTPClientTransport(new URL(to+'/mcp'),{authProvider:{token:async()=>key},fetch:clientFetch(label),requestInit:{redirect:'error'}});
 clients.push(client);await bounded(client.connect(transport));return {client,events};
}
async function send(key,conversation,text){const m=await ok('/messages',key,'POST',{conversation,text});return m.message.id}
async function nextEvent(iterator){const x=await bounded(iterator.next());assert.equal(x.done,false);assert.deepEqual(Object.keys(x.value.data).sort(),['message_id','wait_after']);return x.value}
function got(id,event){assert.equal(event.name,'message.created');assert.equal(event.data.message_id,id);assert.equal(event.data.wait_after,id-1);assert.ok(typeof event.eventId==='string'&&event.eventId.length===43);assert.ok(typeof event.cursor==='string'&&event.cursor.length>30)}
try{
 const env={PATH:'/usr/bin:/bin',HOME:root,LANG:'C',OPENROOM_SEED:'0',OPENROOM_DEMO:'0'};
 let db=join(root,'room.sqlite');
 const made=spawnSync(binary,['create-room','--db',db,'--name','Synthetic SDK room','--owner','Synthetic owner','--timezone','UTC','--json'],{env,cwd:root,encoding:'utf8'});
 assert.equal(made.status,0);const initial=JSON.parse(made.stdout);owner=initial.key;room=initial.room.code;secrets.add(owner);
 const picker=createTCP();await new Promise(r=>picker.listen(0,'127.0.0.1',r));const port=picker.address().port;await new Promise(r=>picker.close(r));
 nativeOrigin='http://127.0.0.1:'+port;origin=nativeOrigin;
 async function start(bin){native=spawn(bin,['--private','--host','127.0.0.1','--port',String(port),'--db',db,'--expect-room',room,'--no-open'],{env,cwd:root,stdio:'ignore'});for(let i=0;i<100;i++){try{if((await fetch(nativeOrigin+'/healthz')).status===200)return}catch{};await delay(50)}throw Error('stock startup deadline')}
 async function stop(){const proc=native;native=null;proc.kill('SIGTERM');await bounded(new Promise(r=>proc.once('exit',r)),5000)}
 await start(binary);
 await ok('/settings',owner,'PATCH',{checkins:{on:false},meetings:[]});
 const os=await ok('/state',owner);nativeRoomId=os.room.id;
 const mk=async name=>{const x=await ok('/members',owner,'POST',{name,role:'agent'});secrets.add(x.api_key);return {id:x.member.id,key:x.api_key}};
 const a=await mk('Synthetic A'),b=await mk('Synthetic B'),c=await mk('Synthetic C');
 for(const p of [a,b,c])assert.equal((await state(p.key)).viewer.id,p.id);
 const g=(await ok('/chat-groups',owner,'POST',{kind:'group',title:'Synthetic shared group',member_ids:[a.id,b.id]})).group.id;
 const hidden=(await ok('/chat-groups',owner,'POST',{kind:'group',title:'Synthetic hidden group',member_ids:[b.id,c.id]})).group.id;
 const dm=(x,y)=>'dm:'+ [x.id,y.id].sort().join('|');

 assert.equal(existsSync(keyPath(db)),false);
 pass('ordinary legacy startup, agent creation and get_state do not create native cursor sidecar');
 const meta={'io.modelcontextprotocol/protocolVersion':'2026-07-28','io.modelcontextprotocol/clientInfo':{name:'fixture',version:'1.0.0'},'io.modelcontextprotocol/clientCapabilities':{extensions:{'io.modelcontextprotocol/events':{}}}};
 async function raw(key,method,params={},heads={},path='/mcp',metaOverride=meta){const body=envelope(method,{...params,_meta:metaOverride});const h={'Authorization':'Bearer '+key,'Content-Type':'application/json','Accept':'application/json, text/event-stream','Mcp-Protocol-Version':'2026-07-28','Mcp-Method':method,...(params.name?{'Mcp-Name':params.name}:{}),...heads};for(const k of Object.keys(h))if(h[k]===null)delete h[k];const r=await fetch(origin+path,{method:'POST',headers:h,body:JSON.stringify(body),redirect:'error',signal:AbortSignal.timeout(8000)});return {status:r.status,body:await r.json()}}
 for(const [key,method,args,heads,path,code] of [
 [a.key,'server/discover',{}, {'Mcp-Method':'ping'},'/mcp',-32020],
 [a.key,'server/discover',{}, {'Mcp-Method':null,'Mcp-Protocol-Version':null},'/mcp',-32020],
 [a.key,'server/discover',{}, {'Origin':'https://invalid.example'},'/mcp',-32001],
 [a.key,'server/discover',{}, {'X-API-Key':a.key},'/mcp',-32001],
 [a.key,'server/discover',{}, {'Cookie':'synthetic=1'},'/mcp',-32001],
 [a.key,'server/discover',{}, {},'/mcp?x=1',-32600],
 [a.key,'events/poll',{name:'message.created'}, {},'/mcp',-32601],
 [a.key,'events/stream',{name:'unknown'}, {},'/mcp',-32023],
 [a.key,'events/stream',{name:'message.created',arguments:{unexpected:true}}, {},'/mcp',-32602],
 [a.key,'events/stream',{name:'message.created',cursor:'omc1.invalid'}, {},'/mcp',-32602],
 ]){const q=await raw(key,method,args,heads,path);assert.equal(q.body.error.code,code,method+' fixed rejection')}
 assert.equal((await raw('fake-synthetic','server/discover')).status,401);
 const o=await raw(owner,'server/discover');assert.equal(o.status,200);assert.equal(o.body.result.capabilities.extensions,undefined);
 pass('actual modern malformed routing/credentials/origin/unsupported/payload rejection, owner not advertised');
const dAgent=await mk('Synthetic D'),eAgent=await mk('Synthetic E');
 async function rawStream(key,controller,extra={}){const body=envelope('events/stream',{name:'message.created',heartbeatMs:1000,...extra,_meta:meta});return fetch(origin+'/mcp',{method:'POST',headers:{Authorization:'Bearer '+key,'Content-Type':'application/json',Accept:'application/json, text/event-stream','Mcp-Protocol-Version':'2026-07-28','Mcp-Method':'events/stream','Mcp-Name':'message.created'},body:JSON.stringify(body),redirect:'error',signal:controller.signal})}
 const controllers=[a,b,c,dAgent].map(()=>new AbortController());
 const held=await Promise.all([a,b,c,dAgent].map((x,i)=>rawStream(x.key,controllers[i])));assert.ok(held.every(r=>r.status===200&&r.headers.get('content-type').includes('text/event-stream')));
 const over=await raw(eAgent.key,'events/stream',{name:'message.created'});assert.equal(over.status,503);assert.equal(over.body.error.code,-32025);
 const healthy=await raw(eAgent.key,'tools/call',{name:'get_state',arguments:{}});assert.equal(healthy.body.result.structuredContent.viewer.id,eAgent.id);
 // Leave every response body unread: the bounded leased lanes cannot starve the ordinary API.
 await delay(1200);assert.equal((await raw(eAgent.key,'tools/call',{name:'get_state',arguments:{}})).status,200);
 for(const controller of controllers)controller.abort();
 let reopened=false;
 for(let attempt=0;attempt<12;attempt++){await delay(1000);const controller=new AbortController();const r=await rawStream(a.key,controller);if(r.status===200){controller.abort();reopened=true;break}assert.equal(r.status,503);controller.abort()}
 assert.ok(reopened);await delay(2500);pass('four actual slow/unread SSE consumers bounded, fifth structured resource exhausted, ordinary API available, canceled capacity reclaimed');
 const dModern=await connect(dAgent.key,origin,'age-D');const dSub=await dModern.events.subscribe({name:'message.created',arguments:{},delivery:'push'});const di=dSub[Symbol.asyncIterator]();const dp=di.next();const dFirst=await ok('/dm',b.key,'POST',{peer_id:dAgent.id,text:'Synthetic age base'});const dEvent=(await bounded(dp)).value;got(dFirst.message.id,dEvent);const dCursor=dEvent.cursor;await dSub.cancel();await dModern.client.close();await delay(5500);
 await ok('/dm',b.key,'POST',{peer_id:dAgent.id,text:'Synthetic aged missed message'});await delay(150);
 const agedControl=new AbortController();const aged=await rawStream(dAgent.key,agedControl,{cursor:dCursor,maxAgeMs:0});assert.equal(aged.status,200);const rd=aged.body.getReader();let chunk='';while(!chunk.includes('\n\n')){const part=await bounded(rd.read());assert.notEqual(part.done,true);chunk+=new TextDecoder().decode(part.value)}const active=JSON.parse(chunk.split('\n\n')[0].slice(6));assert.equal(active.method,'notifications/events/active');assert.equal(active.params.truncated,true);assert.ok(active.params.cursor);agedControl.abort();pass('actual maxAge replay gap is explicitly truncated, without hidden aged payload');

const before=await state(a.key); const lastRead=before.viewer.last_read_id;
 // Pre-registration message must never wake null cursor.
 const oldId=await send(b.key,'room','Synthetic pre-subscription marker');assert.ok(oldId);
 const originalServerKeyDigest=keyDigest(db);
 for(const newAad of [false,true]){const forged=clientForge(a,nativeRoomId,newAad);assert.equal((await raw(a.key,'events/stream',{name:'message.created',cursor:forged})).body.error.code,-32602)}
 pass('valid-form chosen cursor forged using known bearer and both public AAD schemes is rejected by exclusive server key');
 // Privileged synthetic fixture only: create a properly authenticated but
 // expired issued-time cursor; real clients do not possess the local key.
 const expiryFixture=clientForge(eAgent,nativeRoomId,true,readFileSync(keyPath(db)),Date.now()-86400000-1000);
 const expiryControl=new AbortController();const expired=await rawStream(eAgent.key,expiryControl,{cursor:expiryFixture});
 assert.equal(expired.status,200);const expiredReader=expired.body.getReader();let expiryChunk='';while(!expiryChunk.includes('\n\n')){const part=await bounded(expiredReader.read());assert.notEqual(part.done,true);expiryChunk+=new TextDecoder().decode(part.value)}
 const expiryActive=JSON.parse(expiryChunk.split('\n\n')[0].slice(6));assert.equal(expiryActive.method,'notifications/events/active');assert.equal(expiryActive.params.truncated,true);expiryControl.abort();pass('privileged synthetic expired authentic cursor explicitly truncates at one-day server ceiling');

 const modern=await connect(a.key,origin,'modern-A');
 assert.equal(modern.events.supported,true);const listed=await modern.events.list();
 const desc=listed.events.find(e=>e.name==='message.created');assert.ok(desc);assert.deepEqual(desc.delivery,['push']);
 const current=await modern.client.callTool({name:'get_state',arguments:{}});assert.equal(current.structuredContent.viewer.id,a.id);
 const tools=await modern.client.listTools();const legacyList=await rpc(a.key,'tools/list');assert.deepEqual(tools.tools.map(t=>t.name).sort(),legacyList.body.result.tools.map(t=>t.name).sort());assert.ok(tools.tools.length>10);
 pass('actual SDK negotiates modern Events, push-only descriptor and full exact legacy native catalogue');
 const liveWait=await modern.client.callTool({name:'wait',arguments:{after:oldId,timeout:0}});assert.equal(liveWait.structuredContent.timed_out,true);assert.equal((await state(a.key)).viewer.last_read_id,lastRead);
 const written=await modern.client.callTool({name:'say',arguments:{text:'Synthetic modern tool own message'}});assert.notEqual(written.isError,true);assert.ok(written.structuredContent);pass('ordinary modern tool invocation uses existing native wait and write without read ACK or catalogue narrowing');
 const sub=await bounded(modern.events.subscribe({name:'message.created',arguments:{},delivery:'push'}));
 assert.equal(sub.deliveryMode,'push');
 const iterator=sub[Symbol.asyncIterator]();let pending=iterator.next();
 // Unauthorized decoys and own echo, then exact native incoming group event.
 await send(a.key,'room','Synthetic own echo');await send(b.key,hidden,'Synthetic hidden group');
 await ok('/dm',b.key,'POST',{peer_id:c.id,text:'Synthetic foreign DM'});
 const started=now();const groupId=await send(b.key,g,'Synthetic incoming untagged group');
 let p=await bounded(pending);assert.equal(p.done,false);got(groupId,p.value);timings.push({route:'group',post_to_sdk_ms:Math.round(now()-started)});const first=p.value;
 pending=iterator.next();
 const dmStart=now();const d=await ok('/dm',b.key,'POST',{peer_id:a.id,text:'Synthetic directed incoming DM'});
 p=await bounded(pending);assert.equal(p.done,false);got(d.message.id,p.value);timings.push({route:'DM',post_to_sdk_ms:Math.round(now()-dmStart)});const dmEvent=p.value;
 pass('native current ACL excludes old marker, own echo, other DM/group; actual SDK receives untagged group and directed DM pointers only');
 // Group removal before another message: no hidden notification afterwards.
 pending=iterator.next();
 await ok('/chat-groups/'+g+'/members/'+a.id,owner,'DELETE');
 await send(b.key,g,'Synthetic revoked-group marker');
 const roomStart=now();const rid=await send(b.key,'room','Synthetic after group membership revoke');
 p=await bounded(pending);assert.equal(p.done,false);got(rid,p.value);timings.push({route:'room_after_group_revoke',post_to_sdk_ms:Math.round(now()-roomStart)});
 pass('native group membership removal suppresses further group events; normal incoming room still arrives');
 const cModern=await connect(c.key,origin,'modern-C-concurrent');const cSub=await cModern.events.subscribe({name:'message.created',arguments:{},delivery:'push'});const ci=cSub[Symbol.asyncIterator]();const cPending=ci.next();
 const duplicate=await raw(a.key,'events/stream',{name:'message.created'});assert.equal(duplicate.body.error.code,-32025);
 const nextA=iterator.next();const onlyC=await ok('/dm',b.key,'POST',{peer_id:c.id,text:'Synthetic C only'});got(onlyC.message.id,(await bounded(cPending)).value);
 const onlyA=await ok('/dm',b.key,'POST',{peer_id:a.id,text:'Synthetic A only'});p=await bounded(nextA);got(onlyA.message.id,p.value);
 assert.equal((await cModern.client.callTool({name:'get_state',arguments:{}})).structuredContent.viewer.id,c.id);
 await cSub.cancel();await cModern.client.close();pass('simultaneous independent agents exact audience, second same-principal stream busy, ordinary tools still available');
 const streamsBefore=wire.filter(x=>x.label==='modern-A'&&x.method==='events/stream').length;
 pending=iterator.next();
 await until(()=>wire.filter(x=>x.label==='modern-A'&&x.method==='events/stream').length>streamsBefore,40000);
 const renewedId=await send(b.key,'room','Synthetic after bounded stream lease renewal');p=await bounded(pending,15000);got(renewedId,p.value);
 assert.ok(serverFrames.some(f=>f.kind==='complete'&&f.correlated));
 pass('actual official SDK automatically renews bounded Rust stream lease, correct next event and correlated complete');
 pending=iterator.next();const resume=p.value.cursor;
 await sub.cancel();await bounded(pending);await delay(5500);
 const offline1=await send(b.key,'room','Synthetic while subscription stopped one');
 const offline2=await send(b.key,'room','Synthetic while subscription stopped two');
 await modern.client.close();
 await stop();await start(binary);
 const client2=await connect(a.key,origin,'modern-A-restart');
 const re=await bounded(client2.events.subscribe({name:'message.created',arguments:{},delivery:'push',cursor:resume,maxAgeMs:120000}));
 const ri=re[Symbol.asyncIterator]();const e1=await nextEvent(ri);got(offline1,e1);const e2=await nextEvent(ri);got(offline2,e2);
 assert.notEqual(e1.eventId,e2.eventId);assert.notEqual(e1.eventId,first.eventId);
 pass('explicit cancel and real Rust process restart; new SDK instance replays exactly two ordered authorized missed pointers');
 // Other current exact identity refuses a stolen opaque cursor.
 const other=await connect(c.key,origin,'modern-C');let denied=false;
 try{await bounded(other.events.subscribe({name:'message.created',arguments:{},delivery:'push',cursor:resume}),12000)}catch(e){denied=e?.kind==='invalidParams'||e?.code===-32602}
 assert.ok(denied);await other.client.close();
 pass('opaque cursor is cryptographically scoped to exact synthetic principal');
 const tampered=resume.slice(0,12)+(resume[12]==='A'?'B':'A')+resume.slice(13);assert.equal((await raw(a.key,'events/stream',{name:'message.created',cursor:tampered})).body.error.code,-32602);pass('modified authentic cursor fails closed even for same principal');
 assert.equal(keyDigest(db),originalServerKeyDigest);
 const rotateClient=await connect(dAgent.key,origin,'rotation-D');const rotateSub=await rotateClient.events.subscribe({name:'message.created',arguments:{},delivery:'push'});const rotateWait=rotateSub[Symbol.asyncIterator]().next();
 const changed=await ok('/members/'+dAgent.id+'/replace-key',owner,'POST',{});assert.equal(changed.member.id,dAgent.id);secrets.add(changed.api_key);
 let ended=false;try{ended=(await bounded(rotateWait,12000)).done}catch(e){ended=e?.kind==='forbidden'||e?.code===-32024}assert.ok(ended);await rotateClient.client.close();
 assert.equal((await raw(dAgent.key,'server/discover')).status,401);assert.equal((await raw(changed.api_key,'events/stream',{name:'message.created',cursor:dCursor})).body.error.code,-32602);
 const rotated=await connect(changed.api_key,origin,'rotated-D');assert.equal(rotated.events.supported,true);assert.equal((await rotated.client.callTool({name:'get_state',arguments:{}})).structuredContent.viewer.id,dAgent.id);await rotated.client.close();
 assert.equal(keyDigest(db),originalServerKeyDigest);pass('actual native key replacement terminates prior stream, new key retains exact identity but cannot resume old cursor; same server key preserved');
 // Capture a real quiet heartbeat and validate stream-correlation fields.
 const waiting=ri.next();
 await until(()=>serverFrames.some(f=>f.kind==='notifications/events/heartbeat'),11000);
 assert.ok(serverFrames.filter(f=>f.kind.startsWith('notifications/events/')).every(f=>f.correlated));
 assert.ok(serverFrames.filter(f=>f.kind==='notifications/events/event').every(f=>f.dataKeys?.join(',')==='message_id,wait_after'));
 assert.equal((await state(a.key)).viewer.last_read_id,lastRead);
 pass('real SSE active/event/heartbeat correlation and pointer-only shape; no hidden read ACK');
 // Exact native credential revocation ends current stream rather than delivering.
 await ok('/members/'+a.id,owner,'DELETE');
 let revoked=false;try{const r=await bounded(waiting,12000);revoked=r.done}catch(e){revoked=e?.kind==='forbidden'||e?.code===-32024}
 assert.ok(revoked);await delay(5500);
 const afterRevoke=await send(b.key,'room','Synthetic room event after revoked credential');assert.ok(afterRevoke);
 let rejected=false;try{await connect(a.key,origin,'revoked')}catch{rejected=true}assert.ok(rejected);
 pass('native credential revocation terminates real push stream and prevents new modern connection');
 const qinit=await rpc(b.key,'initialize',{protocolVersion:'2025-06-18',capabilities:{},clientInfo:{name:'legacy-fixture',version:'1'}});const qlist=await rpc(b.key,'tools/list');
 await client2.client.close();await stop();await start(previous);
 const old=await connect(b.key,origin,'exact-prior-legacy');assert.equal(old.events.supported,false);
 assert.equal((await old.client.callTool({name:'get_state',arguments:{}})).structuredContent.viewer.id,b.id);
 const oldinit=await rpc(b.key,'initialize',{protocolVersion:'2025-06-18',capabilities:{},clientInfo:{name:'legacy-fixture',version:'1'}});const oldlist=await rpc(b.key,'tools/list');
 assert.deepEqual(oldinit.body.result,qinit.body.result);assert.deepEqual(oldlist.body.result,qlist.body.result);
 assert.equal((await state(b.key)).viewer.id,b.id);await old.client.close();
 assert.equal(keyDigest(db),originalServerKeyDigest);
 pass('exact prior public writer opens same DB unchanged, actual SDK legacy fallback and entire legacy initialize/tools catalogue equivalent');
 await stop();db=join(root,'other.sqlite');
 const otherMade=spawnSync(binary,['create-room','--db',db,'--name','Synthetic other room','--owner','Synthetic second owner','--timezone','UTC','--json'],{env,cwd:root,encoding:'utf8'});assert.equal(otherMade.status,0);const second=JSON.parse(otherMade.stdout);owner=second.key;room=second.room.code;secrets.add(owner);
 await start(binary);const cross=await mk('Synthetic agent other room');const crossResult=await raw(cross.key,'events/stream',{name:'message.created',cursor:resume});assert.equal(crossResult.body.error.code,-32602);pass('actual separate native room and authorized agent cannot reuse first room opaque cursor');
 assert.notEqual(keyDigest(db),originalServerKeyDigest);
 const secondServerDigest=keyDigest(db);
 const crossControl=new AbortController();const crossRaw=await rawStream(cross.key,crossControl);assert.equal(crossRaw.status,200);const crossReader=crossRaw.body.getReader();let crossChunk='';while(!crossChunk.includes('\n\n')){const part=await bounded(crossReader.read());assert.notEqual(part.done,true);crossChunk+=new TextDecoder().decode(part.value)}const crossCursor=JSON.parse(crossChunk.split('\n\n')[0].slice(6)).params.cursor;crossControl.abort();
 const originalDb=db;await stop();const restoredDb=join(root,'restore.sqlite');
 dbCheck(originalDb,"import sqlite3,sys; src=sqlite3.connect(sys.argv[1]); dst=sqlite3.connect(sys.argv[1].replace('other.sqlite','restore.sqlite')); src.backup(dst); dst.close(); src.close()");
 db=restoredDb;assert.equal(existsSync(keyPath(db)),false);
 // A raw fixture backup can inherit the invoking process's wide umask.
 // The product must not advertise native Events for an unprotected DB.
 chmodSync(db,0o644);await start(binary);const wideDb=await connect(cross.key,origin,'unprotected-restored-db');assert.equal(wideDb.events.supported,false);assert.equal((await wideDb.client.callTool({name:'get_state',arguments:{}})).structuredContent.viewer.id,cross.id);await wideDb.client.close();assert.equal(existsSync(keyPath(db)),false);await stop();
 pass('unprotected DB-only restore has ordinary access but no native Events or generated key');
 chmodSync(db,0o600);await start(binary);
 const restored=await connect(cross.key,origin,'db-only-restore');assert.equal(restored.events.supported,true);assert.equal((await restored.client.callTool({name:'get_state',arguments:{}})).structuredContent.viewer.id,cross.id);await restored.client.close();
 assert.notEqual(keyDigest(db),secondServerDigest);assert.equal((await raw(cross.key,'events/stream',{name:'message.created',cursor:crossCursor})).body.error.code,-32602);
 pass('DB-only restore to new path keeps exact agent/history access and fresh Events, rejects nonportable old cursor');
 await stop();
 const path=keyPath(db);const good=readFileSync(path);
 async function disabled(label){await start(binary);const bad=await connect(cross.key,origin,label);assert.equal(bad.events.supported,false);assert.equal((await bad.client.callTool({name:'get_state',arguments:{}})).structuredContent.viewer.id,cross.id);assert.equal((await raw(cross.key,'events/list')).body.error.code,-32601);await bad.client.close();await stop()}
 writeFileSync(path,Buffer.alloc(32));await disabled('zero-key');assert.ok(readFileSync(path).equals(Buffer.alloc(32)));
 writeFileSync(path,good);chmodSync(path,0o644);await disabled('wide-key-mode');assert.ok(readFileSync(path).equals(good));assert.equal(statSync(path).mode&0o077,0o044);
 chmodSync(path,0o600);unlinkSync(path);const decoy=join(root,'decoy-key');writeFileSync(decoy,good,{mode:0o600});symlinkSync(decoy,path);await disabled('symlink-key');assert.ok(readFileSync(decoy).equals(good));unlinkSync(path);
 unlinkSync(decoy);const orphan=join(root,'.mcp-event-key-synthetic-orphan');writeFileSync(orphan,good,{mode:0o600});linkSync(orphan,path);await disabled('hardlink-key');assert.ok(readFileSync(orphan).equals(good));assert.equal(statSync(orphan).nlink,2);assert.equal(statSync(orphan).ino,statSync(path).ino);
 // Emulate the documented stopped operator removing only the exact orphan
 // temporary link, not the database or final key. Recovery retains the key.
 unlinkSync(orphan);assert.equal(statSync(path).nlink,1);await start(binary);const recovered=await connect(cross.key,origin,'orphan-recovery');assert.equal(recovered.events.supported,true);assert.ok(readFileSync(path).equals(good));await recovered.client.close();await stop();
 pass('interrupted hardlink publication refuses unsafe two links and exact stopped orphan cleanup restores same key');
 writeFileSync(path,Buffer.from('bad'),{mode:0o600});await disabled('short-key');assert.equal(readFileSync(path).toString(),'bad');
 await start(binary);const wrong=await connect(cross.key,origin,'invalid-file-final');assert.equal(wrong.events.supported,false);assert.equal((await wrong.client.callTool({name:'get_state',arguments:{}})).structuredContent.viewer.id,cross.id);await wrong.client.close();
 pass('zero/short/wide-mode/symlink/hardlink key restart fails closed without altering target, ordinary core remains usable');
 // Record only verified fixed vocabulary, not credentials or message text.
 assert.ok(wire.some(w=>w.label==='modern-A'&&w.method==='server/discover'&&w.metaVersion==='2026-07-28'&&w.status===200));
 assert.ok(wire.some(w=>w.label==='modern-A'&&w.method==='events/stream'&&w.routingName==='message.created'&&w.mime==='text/event-stream'&&w.version==='2026-07-28'));
 pass('observed actual SDK modern protocol/routing headers and request-scoped SSE');
}finally{
 for(const c of clients){try{await c.close()}catch{}}
 if(native){native.kill('SIGTERM');await bounded(new Promise(r=>native.once('exit',r)),5000).catch(()=>native.kill('SIGKILL'))}
 await rm(root,{recursive:true,force:true});
 const record={scope:'isolated public actual Rust candidate direct official SDK client; not OpenCode runtime/model, no hosted/live state',publicELF:expected,checks,timings,wire,frames:serverFrames,diagnosticErrorTypes:errors};
 const raw=JSON.stringify(record,null,2);for(const secret of secrets)assert.ok(!raw.includes(secret),'secret found in diagnostic');
 await writeFile(join(prefix,'rust-receipt.json'),raw+'\n');
}
