// Explicitly opted-in same-tab reload recovery. No server writes, file data,
// credential fields, attempted message receipts or localStorage content.
import {app,canRememberTabDrafts,clearTabDraftStorage,TAB_DRAFT_RECOVERY_KEY as KEY,TAB_DRAFT_MARKER_PREFIX as PREFIX} from './store.js';
const MAX_ROWS=64,MAX_TEXT=65536,MAX_TOTAL=262144,MAX_WIRE=2097152;
const memberId=id=>typeof id==='string'&&/^m-[a-f0-9]{16}$/.test(id);
export function draftConversation(id,viewer){
  if(id==='room'||typeof id==='string'&&/^(group|channel):[a-f0-9]{24}$/.test(id))return true;
  if(typeof id!=='string'||!id.startsWith('dm:'))return false;
  const ids=id.slice(3).split('|');return ids.length===2&&ids.every(memberId)&&ids[0]<ids[1]&&ids.includes(viewer);
}
const markerValid=marker=>typeof marker==='string'&&/^openmoot-draft-tab:[a-f0-9]{32}$/.test(marker);
function verifiedRecord(raw){
  if(typeof raw!=='string'||raw.length>MAX_WIRE)return null;
  const r=JSON.parse(raw);if(!r||Object.keys(r).length!==5||r.version!==1||!markerValid(r.marker)||typeof r.room_id!=='string'||!r.room_id||r.room_id.length>128||!memberId(r.viewer_id)||!Array.isArray(r.items)||r.items.length>MAX_ROWS)return null;
  let total=0;const ids=new Set();
  for(const i of r.items){if(!i||Object.keys(i).length!==3||!draftConversation(i.conversation,r.viewer_id)||ids.has(i.conversation)||typeof i.text!=='string'||!i.text.trim()||i.text.length>MAX_TEXT||i.reply!==null&&(!Number.isSafeInteger(i.reply)||i.reply<1))return null;ids.add(i.conversation);total+=i.text.length;}
  return total<=MAX_TOTAL?r:null;
}
let startup=null;
// sessionStorage is copied by some opener/duplicate flows. Accept only a
// reload navigation in the same named browsing context; fresh navigations
// discard their local copy. The marker contains no identity or user content.
try{
  const raw=sessionStorage.getItem(KEY),nav=performance.getEntriesByType('navigation')[0]?.type;
  if(raw!==null){
    const r=verifiedRecord(raw);
    if(nav==='reload'&&r&&window.name===r.marker)startup=r;else clearTabDraftStorage();
  }else if(window.name.startsWith(PREFIX))window.name='';
}catch{clearTabDraftStorage();}
export function clearDraftRecovery(record=null){startup=null;const cleared=clearTabDraftStorage();let safe=cleared||!record;try{if(record&&window.name!==record.marker)safe=true;}catch{}return {safe,cleared};}
const sameScope=r=>Boolean(r&&r.room_id===app.state?.room?.id&&r.viewer_id===app.state?.viewer?.id&&canRememberTabDrafts());
export function takeDraftRecovery(){
  const r=startup;startup=null;
  if(!r)return null;
  if(!sameScope(r)||window.name!==r.marker){clearDraftRecovery();return null;}
  return r;
}
export function enableDraftRecovery(){
  if(!canRememberTabDrafts()||typeof app.state?.room?.id!=='string'||!memberId(app.state?.viewer?.id))return null;
  try{
    // Do not repurpose an existing named window belonging to another app.
    if(window.name&&!window.name.startsWith(PREFIX))return null;
    const marker=PREFIX+Array.from(crypto.getRandomValues(new Uint8Array(16)),b=>b.toString(16).padStart(2,'0')).join('');
    const r={version:1,marker,room_id:app.state.room.id,viewer_id:app.state.viewer.id,items:[]};
    window.name=marker;sessionStorage.setItem(KEY,JSON.stringify(r));
    if(sessionStorage.getItem(KEY)!==JSON.stringify(r)||window.name!==marker)throw new Error('Storage unavailable');
    return r;
  }catch{clearDraftRecovery();return null;}
}
// Do not persist the app's own current key or recognizable OpenMoot secret
// tokens if pasted into a message. Other sensitive user-written text cannot
// be recognized reliably; the explicit opt-in disclosure says it is plaintext.
export function safeDraftText(text){
  return typeof text==='string'&&Boolean(text.trim())&&text.length<=MAX_TEXT&&
    !(typeof app.viewerKey==='string'&&app.viewerKey.length>=12&&text.includes(app.viewerKey))&&
    !/(?:\bor_[a-f0-9]{24,}|\bom_[a-z]{2,12}_[a-z0-9_-]{20,}|\bBearer\s+[a-z0-9_.-]{24,})/i.test(text);
}
export function persistDraftRecovery(record,rows){
  if(!sameScope(record)||window.name!==record.marker){return {ok:false,...clearDraftRecovery(record),items:[],skipped:true};}
  const items=[],seen=new Set();let total=0,skipped=false;
  for(const r of rows){
    if(!draftConversation(r.conversation,record.viewer_id)||seen.has(r.conversation)||!safeDraftText(r.text)||r.reply!==null&&(!Number.isSafeInteger(r.reply)||r.reply<1)||items.length>=MAX_ROWS||total+r.text.length>MAX_TOTAL){skipped=true;continue;}
    seen.add(r.conversation);total+=r.text.length;items.push({conversation:r.conversation,text:r.text,reply:r.reply});
  }
  const next={version:1,marker:record.marker,room_id:record.room_id,viewer_id:record.viewer_id,items},wire=JSON.stringify(next);
  try{
    if(wire.length>MAX_WIRE)throw new Error('Storage limit');
    if(sessionStorage.getItem(KEY)!==wire)sessionStorage.setItem(KEY,wire);
    if(sessionStorage.getItem(KEY)!==wire)throw new Error('Storage unavailable');
    return {ok:true,items,skipped,record:next};
  }catch{return {ok:false,...clearDraftRecovery(record),items:[],skipped:true};}
}
