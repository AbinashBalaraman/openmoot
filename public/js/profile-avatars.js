import {app,api,openModal,closeModal} from './store.js';
import {boundedDraftImage} from './pictures.js';

const SIDE=96,RGB=SIDE*SIDE*3,B64=RGB/3*4,MAX_INPUT=8*1024*1024,MAX_SIDE=4096;
const idOK=id=>typeof id==='string'&&/^m-[a-f0-9]{16}$/.test(id);
const revOK=r=>typeof r==='string'&&/^[a-f0-9]{32}$/.test(r);
const human=m=>['owner','guest'].includes(m?.role||m?.kind);
function identity(){
  const r=app.state?.room?.id,v=app.state?.viewer;
  return !app.demo&&app.state?.profile_avatars_available===true&&app.viewerKey&&typeof r==='string'&&idOK(v?.id)&&human(v)?{r,v:v.id,e:app.epoch,signal:app.sessionAbort.signal}:null;
}
const current=i=>Boolean(i&&!i.signal.aborted&&app.epoch===i.e&&app.state?.room?.id===i.r&&app.state?.viewer?.id===i.v&&human(app.state?.viewer)&&app.state?.profile_avatars_available===true);
async function callAvatar(i,path,options={}){
  const c=new AbortController(),cancel=()=>c.abort(),timer=setTimeout(cancel,10000);
  if(i.signal.aborted)cancel();else i.signal.addEventListener('abort',cancel,{once:true});
  try{return await api(path,{...options,signal:c.signal,rejectRedirect:true});}
  finally{clearTimeout(timer);i.signal.removeEventListener('abort',cancel);}
}
function dataBytes(s){
  if(typeof s!=='string'||s.length!==B64||!/^[A-Za-z0-9+/]+$/.test(s))throw Error('Invalid photo pixels.');
  const raw=atob(s);if(raw.length!==RGB)throw Error('Invalid photo pixels.');
  return Uint8Array.from(raw,c=>c.charCodeAt(0));
}
function rgbUrl(s){
  const rgb=dataBytes(s),canvas=document.createElement('canvas');canvas.width=canvas.height=SIDE;
  const c=canvas.getContext('2d'),im=c.createImageData(SIDE,SIDE);
  for(let i=0,j=0;i<rgb.length;i+=3,j+=4){im.data[j]=rgb[i];im.data[j+1]=rgb[i+1];im.data[j+2]=rgb[i+2];im.data[j+3]=255;}
  c.putImageData(im,0,0);return canvas.toDataURL('image/png');
}
function validReceipt(r,i,id){
  if(r?.room_id!==i.r||r.viewer_id!==i.v||r.member_id!==id||
    !(r.revision===null&&r.rgb_base64===null||revOK(r.revision)&&typeof r.rgb_base64==='string'))throw Error('Unverified current photo.');
  if(r.revision!==null)dataBytes(r.rgb_base64);
  return r;
}
function validDirectory(r,i){
  if(r?.room_id!==i.r||r.viewer_id!==i.v||!Array.isArray(r.photos)||r.photos.length>128||r.photos.some(x=>!idOK(x?.member_id)||!revOK(x.revision)))throw Error('Unverified photo directory.');
  const out=new Map(r.photos.map(x=>[x.member_id,x.revision]));
  if(out.size!==r.photos.length)throw Error('Unverified photo directory.');
  return out;
}
let owner=null,cache=new Map(),catalog=new Map(),roster=null,serial=0,job=null,timer=null,last=0,unsupported=false;
const roots=()=>[...document.querySelectorAll('[data-human-avatar]')];
function dropNode(n){const img=n.querySelector(':scope > .om-profile-avatar-image');if(img)img.remove();n.classList.remove('has-profile-photo');}
function clear(){
  serial++;cache.clear();catalog.clear();roster=null;last=0;unsupported=false;
  for(const n of roots())dropNode(n);
  owner=null;
}
function sameOwner(i){return owner&&current(owner)&&i&&owner.e===i.e&&owner.r===i.r&&owner.v===i.v;}
function ensureOwner(){
  const i=identity();if(!sameOwner(i)){clear();if(i){owner=i;i.signal.addEventListener('abort',()=>{if(owner===i)clear();},{once:true});}}
  return owner;
}
function visibleNode(n){
  if(n.closest('[hidden],[inert]')||!n.getClientRects().length)return false;
  const b=n.getBoundingClientRect();return b.bottom>=0&&b.top<=innerHeight+120&&b.right>=0&&b.left<=innerWidth;
}
function paint(){
  const i=ensureOwner();
  for(const n of roots()){
    const id=n.dataset.humanAvatar,entry=i&&!document.hidden&&visibleNode(n)&&(!roster||roster.has(id))&&cache.get(id);
    if(!entry||catalog.get(id)!==entry.revision){dropNode(n);continue;}
    const old=n.querySelector(':scope > .om-profile-avatar-image');
    if(old?.dataset.photoRevision===entry.revision)continue;
    dropNode(n);const img=document.createElement('img');img.className='om-profile-avatar-image';img.alt='';img.src=entry.url;img.dataset.photoRevision=entry.revision;n.append(img);n.classList.add('has-profile-photo');
  }
}
function reconcileDirectory(next){
  catalog=next;
  for(const [id,p] of cache)if(next.get(id)!==p.revision||roster&&!roster.has(id))cache.delete(id);
  paint();
}
export function observeAvatarRoster(map){
  if(!ensureOwner()||!(map instanceof Map))return;
  const next=new Set([...map.keys()]);next.add(owner.v);
  if(roster&&[...roster].some(id=>!next.has(id)))serial++;
  roster=next;
  for(const id of cache.keys())if(!roster.has(id))cache.delete(id);
  paint();schedule();
}
async function scan(){
  const i=ensureOwner();if(!i||document.hidden||navigator.onLine===false||unsupported||job)return;
  const ids=[...new Set(roots().filter(visibleNode).map(n=>n.dataset.humanAvatar).filter(id=>idOK(id)&&(!roster||roster.has(id))))].slice(0,32);
  if(!ids.length)return;
  const wanted=ids.filter(id=>catalog.has(id)&&!cache.has(id));
  if(Date.now()-last<10000&&!wanted.length){paint();return;}
  const j={i,s:serial};job=j;
  const here=()=>job===j&&owner===i&&current(i)&&serial===j.s&&!document.hidden;
  try{
    let next=validDirectory(await callAvatar(i,'/profile-avatars'),i);if(!here())return;
    reconcileDirectory(next);last=Date.now();
    const need=ids.filter(id=>next.has(id)&&(!roster||roster.has(id))&&!cache.has(id)).slice(0,8);
    const received=[];
    for(const id of need){
      try{const r=validReceipt(await callAvatar(i,'/profile-avatars/'+encodeURIComponent(id)),i,id);if(!here())return;if(r.revision===next.get(id))received.push(r);}
      catch{if(!here())return;}
    }
    if(received.length){
      next=validDirectory(await callAvatar(i,'/profile-avatars'),i);if(!here())return;
      reconcileDirectory(next);
      for(const r of received)if(next.get(r.member_id)===r.revision&&(!roster||roster.has(r.member_id)))cache.set(r.member_id,{revision:r.revision,url:rgbUrl(r.rgb_base64)});
      paint();
    }
  }catch(e){if(here()){cache.clear();catalog.clear();last=Date.now();if(e.status===404||e.status===403)unsupported=true;paint();}}
  finally{if(job===j)job=null;}
}
function schedule(){if(timer)return;timer=setTimeout(()=>{timer=null;paint();void scan();},120);}
function invalidate(){serial++;cache.clear();catalog.clear();last=0;paint();schedule();}
export function startProfileAvatars(){
  if(!document.body)return;
  const observer=new MutationObserver(records=>{if(records.some(r=>[...r.addedNodes].some(n=>n.nodeType===1&&(n.matches?.('[data-human-avatar]')||n.querySelector?.('[data-human-avatar]')))))schedule();});
  observer.observe(document.body,{childList:true,subtree:true});
  document.addEventListener('visibilitychange',()=>{if(document.hidden){invalidate();}else schedule();});
  window.addEventListener('offline',()=>{invalidate();});
  window.addEventListener('online',schedule);
  window.addEventListener('resize',schedule,{passive:true});
  document.addEventListener('scroll',schedule,{passive:true,capture:true});
  setInterval(()=>{if(!document.hidden){paint();void scan();}},10000);
  schedule();
}

function fileData(file,type){return new Promise((ok,no)=>{const reader=new FileReader();reader.onload=()=>ok(reader.result);reader.onerror=no;reader.readAsDataURL(new Blob([file],{type}));});}
function encodeCanvas(canvas){
  const raw=canvas.getContext('2d').getImageData(0,0,SIDE,SIDE).data;
  let str='';for(let i=0;i<raw.length;i+=4)str+=String.fromCharCode(raw[i],raw[i+1],raw[i+2]);
  return btoa(str);
}
export function openProfilePhoto(){
  const i=identity();if(!i)return;
  openModal('<div class="modal-head"><h2>Profile photo</h2><button class="btn btn-soft" type="button" data-action="close-modal">Close</button></div><div class="om-photo-editor"><p>Visible to current people in this workspace, including the owner. The server operator can access stored photos. Only the square photo is stored; the original and its metadata are not copied. Removing it cannot erase copies already made.</p><div class="om-photo-current"><span id="om-photo-current-label">Checking current photo…</span><img id="om-photo-current" alt="Current profile photo" hidden></div><p id="om-photo-file-hint" class="muted">PNG or JPEG, up to 8 MiB.</p><button id="om-photo-pick" class="btn btn-soft" type="button" aria-describedby="om-photo-file-hint" disabled>Choose photo</button><input id="om-photo-file" aria-label="Choose profile photo" type="file" accept="image/png,image/jpeg" hidden disabled><div id="om-photo-preview" hidden><label for="om-photo-crop">Crop position</label><input id="om-photo-crop" type="range" min="0" max="100" value="50"><p class="muted">Square preview. Transparent areas become white.</p><canvas id="om-photo-canvas" width="96" height="96" role="img" aria-label="Proposed square profile photo"></canvas></div><p id="om-photo-status" role="status"></p><div class="om-photo-actions"><button type="button" class="btn btn-primary" id="om-photo-save" disabled>Save photo</button><button type="button" class="btn btn-soft" id="om-photo-remove" disabled>Remove photo</button><button type="button" class="btn btn-soft" id="om-photo-check" hidden>Check current photo</button></div></div>',{label:'Profile photo'});
  const modal=app.modal,q=id=>document.getElementById(id),file=q('om-photo-file'),pick=q('om-photo-pick'),crop=q('om-photo-crop'),canvas=q('om-photo-canvas'),preview=q('om-photo-preview'),cur=q('om-photo-current'),label=q('om-photo-current-label'),status=q('om-photo-status'),save=q('om-photo-save'),remove=q('om-photo-remove'),check=q('om-photo-check');
  let base=null,source=null,desired=null,busy=false,uncertain=null,token=0,disposed=false;
  const here=()=>!disposed&&app.modal===modal&&current(i)&&file.isConnected;
  modal.dispose=()=>{disposed=true;token++;if(source)source.src='';source=null;desired=null;base=null;canvas.width=canvas.height=0;cur.removeAttribute('src');};
  function render(){if(!here())return;file.disabled=busy||!base||uncertain!==null;pick.disabled=file.disabled;crop.disabled=busy||uncertain!==null;save.disabled=busy||!base||!desired||uncertain!==null||desired===base.rgb_base64;remove.disabled=busy||!base?.revision||uncertain!==null;check.hidden=uncertain===null&&Boolean(base);check.disabled=busy;}
  function showCurrent(r){base=r;cur.hidden=r.revision===null;label.textContent=r.revision===null?'No profile photo (initials shown).':'Current photo';if(r.revision===null)cur.removeAttribute('src');else cur.src=rgbUrl(r.rgb_base64);render();}
  async function read(){return validReceipt(await callAvatar(i,'/profile-avatars/me'),i,i.v);}
  function draw(){
    if(!source||!here())return;
    const w=source.naturalWidth,h=source.naturalHeight,side=Math.min(w,h),p=Number(crop.value)/100,c=canvas.getContext('2d');
    c.fillStyle='#fff';c.fillRect(0,0,SIDE,SIDE);c.drawImage(source,(w-side)*p,(h-side)*p,side,side,0,0,SIDE,SIDE);desired=encodeCanvas(canvas);render();
  }
  pick.onclick=()=>file.click();
  file.onchange=async()=>{
    if(!here()||busy||uncertain!==null)return;
    const f=file.files?.[0],attempt=++token;file.value='';if(!f)return;
    const type=f.type==='image/png'||f.type==='image/jpeg'?f.type:/\.png$/i.test(f.name)?'image/png':/\.jpe?g$/i.test(f.name)?'image/jpeg':null;
    if(!type||!f.size||f.size>MAX_INPUT){status.textContent='Choose a static PNG or JPEG within 8 MiB.';return;}
    busy=true;status.textContent='Preparing square photo locally…';render();
    try{
      const bytes=new Uint8Array(await f.arrayBuffer());if(!here()||attempt!==token)return;
      if(bytes.length!==f.size||!boundedDraftImage(bytes,type,MAX_SIDE))throw Error('Invalid image');
      const url=await fileData(bytes,type);if(!here()||attempt!==token)return;
      const img=new Image();img.src=url;await img.decode();
      if(!here()||attempt!==token){img.src='';return;}
      if(!img.naturalWidth||!img.naturalHeight||img.naturalWidth>MAX_SIDE||img.naturalHeight>MAX_SIDE)throw Error('Invalid dimensions');
      if(source)source.src='';source=img;crop.value='50';preview.hidden=false;draw();status.textContent='Preview only. Save to show this photo to current people in this workspace.';
    }catch{if(here())status.textContent='Could not open a bounded static PNG or JPEG (up to 4096 × 4096). Choose another photo.';}
    finally{if(here()&&attempt===token){busy=false;render();}}
  };
  crop.oninput=draw;
  async function verify(){
    if(!here()||busy)return;
    busy=true;status.textContent='Checking current photo…';render();
    try{const r=await read();if(!here())return;
      const attempt=uncertain;uncertain=null;showCurrent(r);
      if(attempt!==null){if(r.rgb_base64===attempt.rgb){status.textContent='Current photo matches your choice.';if(source)source.src='';source=null;desired=null;preview.hidden=true;invalidate();}
      else status.textContent='Current photo differs. Review it before deliberately saving or removing again.';}
      else status.textContent='';
    }catch{if(here())status.textContent='Could not verify the current photo. Check again before changing.';}
    finally{if(here()){busy=false;render();}}
  }
  async function write(rgb){
    if(!here()||busy||!base||uncertain!==null)return;
    busy=true;status.textContent='Saving your choice…';render();const attempt={rgb,revision:base.revision};
    try{const r=validReceipt(await callAvatar(i,'/profile-avatars/me',{method:'PATCH',body:{expected_revision:attempt.revision,rgb_base64:rgb}}),i,i.v);
      if(!here())return;if(r.rgb_base64!==rgb)throw Error('Unverified save.');
      showCurrent(r);status.textContent=rgb===null?'Profile photo removed. Existing copied images cannot be erased.':'Profile photo saved.';if(source)source.src='';source=null;desired=null;preview.hidden=true;invalidate();
    }catch(e){if(here()){uncertain=attempt;status.textContent=e.status===409?'Photo changed elsewhere. Check the current photo before another change.':'Photo change not confirmed. Check current photo; nothing will be resent automatically.';}}
    finally{if(here()){busy=false;render();}}
  }
  save.onclick=()=>{if(desired)void write(desired);};
  remove.onclick=()=>void write(null);
  check.onclick=()=>void verify();
  void verify();
}
