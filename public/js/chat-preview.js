import { boundedDraftImage } from './pictures.js';
import { observeAvatarRoster } from './profile-avatars.js';
import { app, api, ApiError, openModal, closeModal, toast, canRememberTabDrafts } from './store.js';
import { takeDraftRecovery, enableDraftRecovery, persistDraftRecovery, clearDraftRecovery, draftConversation, safeDraftText } from './draft-recovery.js';
import { esc, dayKey, fmtDateLong, fmtDateNum, fmtTime, msgTime, leftLabel, avatarFor, renderMessage, messageLinkParts, messageMentionParts, readableMentionText, messageHasReadableMentions, mentionMessageSupported, CHAT_FILE_LIMIT, safeChatFileName, chatAttachment, chatFileSize, chatFileIcon, voiceDuration, notificationReadiness, notificationReadinessMarkup, agentJoinInstructions, agentProviders, agentProvider, agentProviderHint, agentOAuthForProvider, agentOAuthReadiness, chatgptWebSetupMarkup, agentProviderSetup } from './ui.js';

const DIRECTORY_STEP = 30, DIRECTORY_BATCH = 100;
const blank = () => ({
  identity: null, selected: null, directory: [], directoryDepth: DIRECTORY_STEP, room: null, next: null,
  roster: null, rosterRequest: null, groups: [], directoryQueued: false, moreQueued: false, personalPins:null,pinRevision:0,pinWrite:null,archiveMode:'active',archiveInfo:null,archiveReady:true,nameTimer:null,nameChoice:null,nameReady:true,nameFailed:false,savedAvailable:false,batchForwardAvailable:false,fileForwardAvailable:false,directBlocksAvailable:false,reportsAvailable:false,directBlocks:new Map(),directBlockRead:null,directBlockRevision:0,batchForwardPending:null,batchForwardDialog:null,deleteChecks:new Map(),deleteDialog:null,messageEdits:new Map(),editDialog:null,deletedKnown:new Map(),replyReviewOp:null,quoteOpenOp:null,pendingReceiptRead:null,messageInfoOp:null,savedKnown:new Map(),savedRevision:0,savedWrite:null,savedDialog:null,archiveKnown:new Map(),archiveRevision:0,archiveWrite:null,archiveRead:null,unreadInfo:null,unreadKnown:new Map(),unreadRevision:0,unreadWrite:null,unreadRead:null,
  drafts: new Map(), recovery:null, work: new Map(), agentConnections:new Map(), voicePositions:new Map(), pollActions:new Map(), reactionActions:new Map(), filter: 'all', query: '', reads: null, request: null, search: null, globalSearchDialog:null,memberPicker:null,mentionPicker:null,mentionDismissed:null,rosterRevision:0,
  sync: null, lastSync: 0, summary: null, error: '', root: null, mobileOpen: false,
});
const SEND_RETRY_MAX_AGE = 24 * 60 * 60 * 1000;
const HISTORY_RETRY_DELAYS = [1500, 3000, 6000, 12000];
let view = blank();
let hooks = {};
export function configureChatPreview(options) { hooks = options; }
export function clearRecoveredDrafts(){clearDraftRecovery(view.recovery?.record||null);view.recovery=null;}
export function resetChatPreview() {
  cancelVoice(view); clearFileRead(view);stopReplyReview(view);stopQuoteOpen(view); view.reads?.abort(); view.request?.abort(); view.search?.abort(); view.summary?.abort(); view.sync?.abort(); view.rosterRequest?.controller.abort();view.memberPicker?.controller?.abort();view.mentionPicker?.controller?.abort();view.mentionInfo?.controller?.abort();view.pinWrite?.controller?.abort();clearTimeout(view.pinWrite?.timer);view.archiveWrite?.controller?.abort();clearTimeout(view.archiveWrite?.timer);view.archiveRead?.controller?.abort();clearTimeout(view.archiveRead?.timer);view.unreadWrite?.controller?.abort();clearTimeout(view.unreadWrite?.timer);view.unreadRead?.controller?.abort();clearTimeout(view.unreadRead?.timer);clearTimeout(view.nameTimer);view.nameChoice?.controller?.abort();clearTimeout(view.nameChoice?.timer);view.savedWrite?.controller?.abort();clearTimeout(view.savedWrite?.timer);view.savedDialog?.abort?.();view.batchForwardDialog?.abort?.();view.directBlockRead?.abort();view.pendingReceiptRead?.abort();view.messageInfoOp?.abort();view.deleteDialog?.abort?.();view.editDialog?.abort?.();
  cancelInitialHistoryRetry(view.selected);
  if (mobileEntry()) history.replaceState(null,'');
  mobileNav=null;
  view = blank();
}

const still = v => v === view && v.identity && app.epoch === v.identity.epoch && app.state?.viewer?.id === v.identity.viewer &&
  app.state?.room?.code === v.identity.room;
const visible = v => still(v) && app.tab === 'chat' && !document.hidden && v.root?.isConnected;
const active = (v,t) => Boolean(t) && visible(v) && v.selected === t && (!isSmall() || v.mobileOpen);
const chatId = (viewer, peer) => 'dm:' + [viewer,peer].sort().join('|');
const members = () => view.roster ? [...view.roster.values()] : app.state?.room?.members || [];
const member = id => view.roster ? view.roster.get(id) : app.state?.room?.members?.find(m => m.id === id);
const role = p => ({owner:'Owner',agent:'Agent',guest:'Guest'})[p?.role || p?.kind] || 'Member';
const agentStatus=id=>app.state?.agent_notification_statuses?.find(x=>x.member_id===id);
const canReadAgentStatus=(peer)=>Boolean(peer&&role(peer)==='Agent'&&app.state?.viewer?.role==='owner'&&!app.demo);
const agentLabel=(peer)=>canReadAgentStatus(peer)?'Agent · '+notificationReadiness(agentStatus(peer.id)).short:role(peer);
const isGroup = id => typeof id==='string' && /^(group|channel):[a-z0-9-]+$/.test(id);
const groupFor=(v,id)=>v.groups.find(g=>g.id===id);
const threadTitle = t => isGroup(t.id) ? groupFor(view,t.id)?.title || t.title : t.peer ? (member(t.peer)?.name || t.title || 'Unavailable member') : (app.state?.room?.name || 'Room chat');
const draft = (v,t) => {
  if (!v.drafts.has(t.id)) v.drafts.set(t.id,{text:'',start:0,end:0,revision:0,reply:null,replyReview:null,pending:null,file:null,batch:null,attemptedRevision:null});
  return v.drafts.get(t.id);
};
function initDraftRecovery(v){
  if(v.recovery)return;
  const record=takeDraftRecovery();
  v.recovery={record,pending:new Map(record?.items.map(r=>[r.conversation,r])||[]),saved:new Map(),restored:new Set(),removed:0,conflicts:0,skipped:false,error:'',unsafe:false};
  if(record)restoreDraftRows(v,false);
}
function draftPeer(v,id){if(typeof id!=='string'||!id.startsWith('dm:')||!draftConversation(id,v.identity.viewer))return null;return id.slice(3).split('|').find(x=>x!==v.identity.viewer)||null;}
function authorizedDraft(v,id){if(id==='room')return true;const peer=draftPeer(v,id);return peer?Boolean(v.roster?.has(peer)):isGroup(id)&&Boolean(groupFor(v,id));}
function restoreDraftRows(v,directory){
  const r=v.recovery;if(!r?.record)return;
  for(const [id,row] of [...r.pending]){
    if(id!=='room'&&(!directory||!v.roster))continue;
    r.pending.delete(id);
    if(!authorizedDraft(v,id)||!safeDraftText(row.text)){r.removed++;continue;}
    const d=draft(v,{id});
    if(d.text||d.file||d.pending||d.batch||d.reply){r.conflicts++;continue;}
    d.text=row.text;d.start=d.end=row.text.length;d.reply=row.reply;d.replyReview=row.reply?{id:row.reply,phase:'checking',source:null,checked:0}:null;d.revision++;d.syncRevision=d.revision;d.status='Recovered unsent draft.';r.restored.add(id);
    if(active(v,v.selected)&&v.selected.id===id){paintComposer(v,v.selected);if(v.selected.ready&&d.reply)void checkReplySource(v,v.selected,{force:true});}
  }
}
function saveDraftRecovery(v){
  const r=v.recovery;if(!r||!r.record)return !r?.unsafe;
  if(!still(v))return false;
  const rows=[];let excluded=false;
  // Pending startup rows remain local and hidden until fresh exact scope
  // validation. Do not lose them just because the directory is loading.
  for(const item of r.pending.values())rows.push(item);
  for(const [id,d] of v.drafts){
    if(r.pending.has(id)||!authorizedDraft(v,id)||!d.text.trim())continue;
    if(d.file||d.batch||d.pending||d.confirmed||d.attemptedRevision===d.revision||v.composition?.draft===d||v.voice?.thread?.id===id||!safeDraftText(d.text)){excluded=true;continue;}
    rows.push({conversation:id,text:d.text,reply:d.reply||null});
  }
  const result=persistDraftRecovery(r.record,rows);
  if(!result.ok){r.unsafe=!result.safe;r.error='Draft recovery is unavailable in this tab. Keep or copy your current drafts before leaving.'+(!result.cleared?' Browser did not confirm clearing local copies; clear this tab’s browser data.':'');r.record=null;r.saved.clear();r.pending.clear();r.restored.clear();paintDraftRecoveryStatus(v);return !r.unsafe;}
  r.record=result.record;r.saved=new Map(result.items.map(x=>[x.conversation,x]));r.skipped=excluded||result.skipped;
  for(const id of [...r.restored])if(!r.saved.has(id)&&!v.drafts.get(id)?.text)r.restored.delete(id);
  return true;
}
function draftRecoveryStatus(v){
  const r=v.recovery;if(!r)return '';
  if(r.error)return r.error;
  if(!r.record)return '';
  if(r.pending.size)return 'Checking current access to locally saved drafts…';
  const out=[];if(r.restored.size)out.push('Recovered '+r.restored.size+' unsent draft'+(r.restored.size===1?'':'s')+' in this tab.');
  if(r.removed)out.push('Unavailable saved drafts were cleared.');
  if(r.conflicts)out.push('A newer live draft was kept instead of an older saved one.');
  if(r.skipped)out.push('Some drafts are not eligible for reload recovery.');
  return out.join(' ');
}
function paintDraftRecoveryStatus(v){const line=v.root?.querySelector('#moot-draft-recovery-status');if(line){const text=draftRecoveryStatus(v);line.textContent=text;line.hidden=!text;}}
function draftRecoveryDialog(v){
  if(!visible(v)||app.demo)return;
  const r=v.recovery;saveDraftRecovery(v);
  showDialog('Draft recovery',`<div class="moot-draft-recovery"><p><strong id="moot-draft-recovery-current"></strong></p><p>Keep unfinished plain-text messages and their original reply ID after reloading this same tab. Nothing is sent automatically.</p><p>Only enable on a trusted remembered browser. Text is stored locally in this tab, not on the server, and is not encrypted. Avoid writing secrets here. A fresh tab does not normally recover these drafts; browser duplicate, close/restore or app downgrade behavior can vary.</p><p>Files, captions, voice notes, batches, edits, uncommitted typing and attempted or unconfirmed sends are not included. Long or additional drafts may exceed browser limits. Turning off clears saved copies, not your current live text. Disconnect clears them.</p><div id="moot-draft-recovery-detail" role="status"></div><p class="moot-draft-recovery-action-note">Local unencrypted text. Trusted browser only.</p><button type="button" class="btn btn-primary" id="moot-draft-recovery-toggle"></button><div id="moot-draft-recovery-list"></div></div>`);
  const modal=app.modal,root=document.querySelector('#modal-root .moot-draft-recovery'),toggle=root.querySelector('#moot-draft-recovery-toggle'),detail=root.querySelector('#moot-draft-recovery-detail'),list=root.querySelector('#moot-draft-recovery-list');
  const current=()=>visible(v)&&v.recovery===r&&app.modal===modal&&root.isConnected;
  function render(){if(!current())return;const on=Boolean(r.record),available=canRememberTabDrafts();root.querySelector('#moot-draft-recovery-current').textContent=on?'On for this tab':'Off';toggle.textContent=on?'Turn off and clear saved copies':'Enable draft recovery';toggle.disabled=!on&&!available;
    detail.textContent=draftRecoveryStatus(v)||(!available?'Remember this room on a trusted browser first.':on?'Eligible plain-text drafts are kept locally.':'No drafts are saved for reload recovery.');
    const ids=on?[...r.saved.keys()]:[...v.drafts.keys()].filter(id=>{const d=v.drafts.get(id);return d?.text&&!d.file&&!d.batch&&!d.pending;});
    const rows=ids.filter(id=>!r.pending.has(id)&&authorizedDraft(v,id)&&v.drafts.get(id)?.text).map(id=>{const peer=draftPeer(v,id),m=peer?member(peer):null,name=id==='room'?app.state.room.name:m?.name||groupFor(v,id)?.title||'Chat',tag=m?pickerCompareTag(m.id):null;return `<li><button type="button" data-recovered-draft="${esc(id)}"><strong dir="auto">${esc(name)}</strong><small>${tag?'Contact tag '+esc(tag)+' · ':''}Open unsent draft</small></button></li>`;});
    list.innerHTML=rows.length?'<h3>'+(on?'Saved in this tab':'Current unsent drafts (not saved for reload)')+'</h3><ul>'+rows.join('')+'</ul>':'';
  }
  toggle.onclick=()=>{if(!current())return;if(r.record){const result=clearDraftRecovery(r.record);r.unsafe=!result.safe;r.record=null;r.pending.clear();r.saved.clear();r.restored.clear();r.removed=r.conflicts=0;r.skipped=false;r.error=result.cleared?'Saved copies cleared. Current live text stays here.':result.safe?'Recovery is off, but the browser did not confirm clearing local copies. Clear this tab’s browser data.':'Could not safely clear saved copies. Clear this tab’s browser data before sending.';}else{const record=enableDraftRecovery();if(record){r.record=record;r.unsafe=false;r.error='';saveDraftRecovery(v);}else r.error='Could not enable draft recovery in this tab.';}paintDraftRecoveryStatus(v);render();};
  list.onclick=e=>{const b=e.target.closest('button[data-recovered-draft]');if(!current()||!b)return;const id=b.dataset.recoveredDraft;if(r.record&&!r.saved.has(id)||!authorizedDraft(v,id)||!v.drafts.get(id)?.text)return;closeModal();void select(v,id,draftPeer(v,id),true,false,true);};render();
}

function handleError(e) {
  if (e instanceof ApiError && e.status === 401 &&
      ['That API key is not valid.','That API key belongs to a different room.'].includes(e.jsonError)) hooks.authLost?.(e);
}
function add(root,html) {
  const template = document.createElement('template');
  template.innerHTML = html;
  root.append(template.content);
}
const button = (act, caption, attrs = '') => `<button type="button" data-chat-action="${act}" ${attrs}>${caption}</button>`;
const roomIcon='<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="9" cy="8" r="3"/><path d="M3 19v-2a4 4 0 0 1 4-4h4a4 4 0 0 1 4 4v2M16 5a3 3 0 0 1 0 6m2 3a4 4 0 0 1 3 4v1"/></svg>';
const inboxIcon='<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="4" y="5" width="16" height="14" rx="3"/><path d="m5 7 7 6 7-6"/></svg>';
const searchIcon='<svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true"><circle cx="11" cy="11" r="6.5"/><path d="m16 16 4 4"/></svg>';
const plusIcon='<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>';
const icon = paths=>`<svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths}</svg>`;
const paperclipIcon=icon('<path d="m8 13 6-6a3 3 0 0 1 4 4l-8 8a5 5 0 0 1-7-7L13 2"/><path d="m6 15 8-8"/>');
const smileIcon=icon('<circle cx="12" cy="12" r="9"/><path d="M8 14c2 3 6 3 8 0M9 9h.01M15 9h.01"/>');
const micIcon=icon('<rect x="9" y="3" width="6" height="12" rx="3"/><path d="M5 11v1a7 7 0 0 0 14 0v-1M12 19v3m-3 0h6"/>');
const stopIcon=icon('<rect x="6" y="6" width="12" height="12" rx="2"/>');
const sendIcon=icon('<path d="m4 4 16 8-16 8 4-8-4-8Zm4 8h12"/>');
const composeIcon=icon('<path d="M13 5H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-7M12 12l1-4 7-7 3 3-7 7-4 1Z"/>');
const peopleAvatar = p=>avatarFor(p);
const conversationAvatar=kind=>kind==='channel'?'<span class="moot-channel-avatar" aria-hidden="true">'+icon('<path d="M4 11h4l12-6v14L8 13H4Z M8 13l2 6h3"/>')+'</span>':roomAvatar();
const roomAvatar = ()=>'<span class="moot-group-avatar"><img src="/brand/room.svg" alt="" decoding="async"></span>';
const closeIcon=icon('<path d="m6 6 12 12M18 6 6 18"/>');
const arrowIcon=icon('<path d="m9 6 6 6-6 6"/>');
const calendarIcon=icon('<rect x="3" y="6" width="18" height="15" rx="3"/><path d="M8 3v6m8-6v6M3 11h18"/>');
const fileIcon=icon('<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8l-5-5Z M14 3v5h5 M9 13h6 M9 17h4"/>');
const draftEmojis=['🙂','👍','✅','🎉','❤️','👀','🙏','💡'];
const isSmall = () => matchMedia('(max-width:899px)').matches;
// The browser's network heuristic can be false even with a reachable local server.
// Keep the exception to explicit history reads on this page's loopback origin.
const canTryLocalHistory = () => ['localhost','127.0.0.1','[::1]'].includes(location.hostname);

// The serialized state contains only an opaque document scope and a position.
// Tabs and optional conversation lookup keys live only in this document.
let mobileNav=null;
function mobileEntry(state=history.state) {
  const marker=state?.mootPreviewNav;
  return mobileNav&&marker?.scope===mobileNav.scope&&Number.isInteger(marker.step)
    ? mobileNav.steps[marker.step]||null : null;
}
function writeMobileEntry(tab,kind,{replace=false,thread=null}={}) {
  if(!mobileNav) mobileNav={scope:Array.from(crypto.getRandomValues(new Uint32Array(4))).join('.'),steps:[],current:null,reversing:false};
  const prior=mobileEntry();
  const step=prior ? prior.step+(replace?0:1) : 0;
  if(!replace)mobileNav.steps.length=step;
  const entry={tab,kind,step,thread};
  mobileNav.steps[step]=entry;
  mobileNav.current=entry;
  history[replace?'replaceState':'pushState']({mootPreviewNav:{scope:mobileNav.scope,step}},'');
  return entry;
}
function mobileBase() {
  const entry=mobileEntry();
  if(entry&&entry.tab===app.tab)return entry;
  mobileNav=null;
  return writeMobileEntry(app.tab,app.tab==='chat'?'list':'tab',{replace:true});
}
export function recordMobileChatTab(tab,mode) {
  if(!isSmall()||!app.state?.viewer||hooks.historyPreview?.()===false||
      (tab!=='chat'&&app.tab!=='chat'&&!mobileEntry()))return;
  // Record before render. An initial Work → Chats transition predates mounting.
  if(!still(view)) {
    resetChatPreview();
    view.identity={epoch:app.epoch,room:app.state.room.code,viewer:app.state.viewer.id};
  }
  mobileBase();
  if(tab==='chat') view.mobileOpen=false;
  writeMobileEntry(tab,tab==='chat'?(mode==='meeting'?'meeting':'list'):'tab');
}
function reverseMobileTraversal(from,to) {
  mobileNav.reversing=true;
  history.go(from.step-to.step);
}


export function mountChatPreview(root) {
  let v = view;
  if (!still(v)) {
    resetChatPreview();
    v = view;
    v.identity = { epoch: app.epoch, room: app.state.room.code, viewer: app.state.viewer.id };
  }
  initDraftRecovery(v);
  if (v.root !== root || !root.querySelector('.moot-chat')) {
    v.root = root;
    root.innerHTML = `<div class="moot-chat">
      <section class="moot-chat-list" aria-label="Conversations">
        <button type="button" class="om-directory-room" data-action="workspace-menu" aria-label="Switch workspace"><img src="/brand/mark.svg" width="24" height="24" alt=""><span>OpenMoot</span><span id="om-directory-room-name" hidden></span></button>
        <header class="moot-list-header"><div class="moot-list-title"><h1 id="moot-list-title">Chats</h1></div>
          <div class="moot-list-actions">${button('archive-view','Archived','id="moot-archive-nav" class="moot-archive-nav" aria-label="Archived chats" hidden')}${button('quick-actions',plusIcon,'class="moot-quick" aria-label="New chat" title="New chat, contact, group or channel" aria-haspopup="dialog"')}${button('workspace-options',icon('<circle cx="12" cy="5" r="1" fill="currentColor"/><circle cx="12" cy="12" r="1" fill="currentColor"/><circle cx="12" cy="19" r="1" fill="currentColor"/>'),'aria-label="Settings and account"')}</div></header>
        <div class="om-directory-search-row"><label class="moot-search-box" for="moot-list-query">${searchIcon}<span class="visually-hidden">Search chats</span><input id="moot-list-query" type="search" placeholder="Search chats" autocomplete="off"></label>${button('global-search','Search messages','class="btn btn-soft om-global-search" aria-label="Search messages in all chats"')}</div>
        <div class="moot-filters" role="group" aria-label="Conversation filters">${['all','unread','groups','channels'].map(k=>button('filter',k,'data-filter="'+k+'"')).join('')}</div>
        <div class="moot-priority" aria-label="Pinned navigation">
          <button type="button" class="moot-private-inbox" data-chat-action="goto" data-tab="inbox">
            <span class="moot-inbox-avatar" aria-hidden="true">${inboxIcon}</span>
            <span class="moot-row-text"><strong>Inbox</strong><small>Replies and updates for you</small></span>
            <span class="moot-unread" id="moot-priority-count" hidden></span>
          </button>
        </div>
        <p id="moot-archive-note" class="moot-archive-note" hidden>Archived chats stay here even when messages arrive. Your history and pins are kept.</p>
        <p role="status" id="moot-list-status"></p><p id="moot-draft-recovery-status" role="status" hidden></p>
        <ul class="moot-rows" aria-label="Chats"></ul>
        <div class="om-add-agent-row" id="moot-add-agent" hidden></div>
        ${button('more','More conversations','id="moot-list-more" hidden')}
      </section><section class="moot-chat-thread" aria-label="Conversation">
        <header class="moot-thread-header">${button('back','<svg viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m14 6-6 6 6 6"/></svg>','class="moot-back" aria-label="Back to Chats"')}${button('meeting-reply-back','Back to Meetings','id="moot-meeting-reply-back" hidden')}<span id="moot-thread-avatar" aria-hidden="true"></span><div class="moot-thread-who"><h2 id="moot-thread-title" tabindex="-1">Choose a chat</h2><p id="moot-thread-scope"></p><p id="moot-thread-contact-tag" dir="ltr" hidden></p></div><div id="moot-thread-members" class="om-thread-members" hidden></div>
          ${button('return-private-group','Back to group','id="moot-private-return" hidden')}${button('return-files','Back to files','id="moot-return-files" hidden')}${button('return-search','Back to search','id="moot-return-search" hidden')}${button('thread-search',searchIcon,'id="moot-thread-search" aria-label="Search" title="Search messages" hidden')}${button('details','<svg viewBox="0 0 24 24" width="22" height="22" fill="currentColor" aria-hidden="true"><circle cx="12" cy="5" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="12" cy="19" r="1.7"/></svg>','id="moot-thread-info" aria-label="Open conversation details" title="Conversation details" aria-expanded="false" hidden')}</header>
        <div class="om-thread-context"><div id="moot-global-return-row" hidden><strong id="moot-global-source-name" dir="auto"></strong>${button('return-global-search','Back to search','id="moot-return-global-search" class="btn btn-soft" aria-label="Back to search results"')}</div><div id="moot-thread-tools"></div></div>
        <div class="moot-log" aria-label="Messages" tabindex="0">
          <div class="moot-history-controls">${button('older','Load earlier messages','id="moot-history-older" hidden')}</div>
          <div class="moot-log-records" role="log" aria-live="off" aria-labelledby="moot-thread-title"></div>
          <div class="moot-history-controls">${button('newer','Load newer messages','id="moot-history-forward" hidden')}</div>
        </div>
        <footer><div class="moot-compose-context" role="group" aria-label="Draft context and actions"><div class="moot-thread-status" id="moot-thread-status" role="status" aria-live="polite"></div><div class="visually-hidden" id="moot-live-messages" role="status" aria-live="polite" aria-atomic="true"></div>
          ${button('latest','Jump to latest','id="moot-jump" hidden')}
          ${button('resume-unread','Read from first unread','id="moot-resume-unread" hidden')}
          <div id="moot-reply" hidden></div>
          <div id="moot-draft-tags" class="moot-draft-tags" hidden></div><div id="moot-mention-panel" class="moot-mention-panel" hidden aria-label="Mention suggestions"><div class="moot-mention-heading"><div><strong>Mention someone</strong><p id="moot-mention-status" role="status"></p></div><button type="button" id="moot-mention-dismiss" aria-label="Close mention suggestions">×</button></div><div id="moot-mention-options" role="listbox" aria-label="Contacts to mention"></div></div>
          <div id="moot-voice-recording" class="moot-voice-recording" hidden><span class="moot-voice-dot" aria-hidden="true"></span><span id="moot-voice-timer" role="status" aria-live="off"></span><span id="moot-voice-state" role="status"></span>${button('cancel-voice',closeIcon,'aria-label="Discard recording"')}${button('stop-voice',stopIcon,'id="moot-stop-voice" aria-label="Stop and keep recording"')}</div><div id="moot-file-draft" class="moot-file-draft" hidden></div><div id="moot-batch-draft" class="moot-batch-draft" hidden><span id="moot-batch-summary"></span>${button('review-batch','Review files','id="moot-batch-review" class="btn btn-soft"')}</div>
          <div id="moot-recovery-actions">
            ${button('retry-history','Retry history','id="moot-retry-history" hidden')}
            ${button('check-send-receipt','Check send status','id="moot-check-send-receipt" hidden')}
            ${button('check-send-history','Check history','id="moot-check-send-history" hidden')}
            ${button('discard-pending-send','Discard pending attempt','id="moot-discard-pending-send" hidden')}
          </div>
          ${button('copy-draft','Copy draft','id="moot-copy-draft" hidden')}
          <div id="moot-composer-work" class="moot-composer-work" aria-label="Room work actions" hidden>
            ${button('room-work','Room request','data-mode="request" aria-haspopup="dialog"')}
            ${button('room-work','Private help','data-mode="help" aria-haspopup="dialog"')}
            <span id="moot-work-pending" role="status" hidden></span>
          </div>
          </div><form id="moot-compose" hidden>
            <label class="visually-hidden" for="moot-compose-text">Message</label>
            ${button('choose-chat-file',paperclipIcon,'id="moot-compose-attachment" class="moot-compose-icon" aria-label="Attach file" title="Attach one to five files (max 512 KiB each)" hidden')}
            <input id="moot-compose-file-input" type="file" multiple tabindex="-1" hidden aria-label="Choose attachment file">
            <div class="om-compose-field"><textarea id="moot-compose-text" name="text" rows="1" dir="auto" placeholder="Message…" enterkeyhint="enter"></textarea>
            ${button('mention','@','id="moot-compose-mention" class="moot-compose-icon" aria-label="Mention someone" aria-haspopup="listbox" hidden')}
            ${button('draft-emoji',smileIcon,'id="moot-compose-emoji" class="moot-compose-icon" aria-label="Insert emoji" aria-haspopup="dialog"')}</div>
            <button type="submit" id="moot-send" aria-label="Send">${sendIcon}</button>${button('record-voice',micIcon,'id="moot-record-voice" aria-label="Record voice message" title="Record a voice message" hidden')}
          </form>
        </footer>
      </section><aside id="moot-thread-detail" class="moot-thread-detail" aria-label="Thread details" hidden></aside></div>`;
    root.querySelector('#moot-list-query').value = v.query;
    paintList(v);
    paintSelection(v);
    bindRoot(v);
    void refreshRoster(v);
    if (v.selected?.ready) void reload(v,v.selected,null,false,true);
    else if(v.selected) void retryInitialHistory(v,v.selected);
    void refreshDirectory(v).then(() => {
      if (visible(v) && !v.selected && !isSmall()) void select(v,'room',null,false);
    });
  } else {
    paintList(v);
    paintHeading(v);
    // An explicit task save/refresh may update app state while this room
    // chat stays mounted. Treat that stamp only as a refresh hint, never as
    // evidence of a link. The normal 10s history reconciliation separately
    // carries server-authoritative booleans for the visible bounded page.
    const t=v.selected;
    if(t?.ready&&!t.peer&&active(v,t)&&v.taskLinkStamp!==linkedTaskStamp()) {
      v.taskLinkStamp=linkedTaskStamp();
      void reload(v,t,null,false,true);
    }
  }
}
function linkedTaskStamp(){
  return [...new Set((app.state?.tasks||[]).map(t=>t.source_chat_message_id).filter(id=>Number.isSafeInteger(id)&&id>0))].sort((a,b)=>a-b).join(',');
}
function directoryScrollAnchor(list) {
  if(!(list.scrollTop>0) || !list.clientHeight)return null;
  const rows=[...list.querySelectorAll('button[data-conversation]')];
  const {top}=list.getBoundingClientRect();
  const bottom=top+list.clientHeight;
  const visibleRows=[];
  for(const row of rows){
    const rect=row.getBoundingClientRect();
    if(rect.top>=bottom)break;
    if(rect.bottom>top)visibleRows.push({id:row.dataset.conversation,offset:rect.top-top});
  }
  return {visibleRows,head:rows.find(row=>row.dataset.peer)?.dataset.conversation};
}
function restoreDirectoryScroll(list,anchor) {
  if(!anchor)return;
  const rows=[...list.querySelectorAll('button[data-conversation]')];
  const byId=new Map(rows.map(row=>[row.dataset.conversation,row]));
  const priorHead=rows.findIndex(row=>row.dataset.conversation===anchor.head);
  // Follow the reading position, not any peer promoted ahead of the old head
  // in the same passive refresh. The shared-room row is not a promoted peer.
  const promoted=new Set(priorHead<0?[]:rows.slice(0,priorHead)
    .filter(row=>row.dataset.peer).map(row=>row.dataset.conversation));
  for(const {id,offset} of anchor.visibleRows){
    const row=byId.get(id);
    if(!row||promoted.has(id))continue;
    list.scrollTop+=row.getBoundingClientRect().top-list.getBoundingClientRect().top-offset;
    break;
  }
}
// Count only the current viewer’s own open items. An unavailable Inbox is
// not an empty Inbox; legacy partial lists can report only a positive lower bound.
export function paintChatInbox() {
  if (!visible(view)) return;
  const state=app.state;
  const badge=view.root.querySelector('#moot-priority-count');
  if (!badge) return;
  const inbox=state.inbox;
  const known=Number.isSafeInteger(inbox?.open_received_total)&&inbox.open_received_total>=0;
  const lower=(Array.isArray(inbox?.items)?inbox.items:[]).filter(i=>i?.status==='open'&&i.recipient_id===state.viewer.id).length;
  const count=known?inbox.open_received_total:lower;
  badge.closest('.moot-priority').hidden=count===0||view.archiveMode==='archived';
  badge.hidden=count===0;
  badge.textContent=count?String(count)+(known?'':'+'):'';
  // Hidden text gives assistive technology the same scope as the label.
  badge.title=count?(known?count:'At least '+count)+' open received items':'';
  badge.setAttribute?.('aria-label',badge.title);
}
// Personal pin snapshots are viewer-scoped and bounded independently of the
// message-ordered directory page. Never treat a legacy/failed response as a
// successful pin write or expose a row outside the current ordinary roster.
function parsePersonalPins(v,value,optional=false){
  if(value==null&&optional)return {available:false,items:[]};
  if(value?.room_id!==app.state.room.id||value?.viewer_id!==v.identity.viewer||typeof value.available!=='boolean'||value.max_pins!==10||
      !Array.isArray(value.items)||value.items.length>10||!value.available&&value.items.length)throw new Error('Unverified personal chat pins.');
  const ids=new Set();
  for(const row of value.items){
    const id=row?.id,kind=row?.kind;
    if(typeof id!=='string'||ids.has(id)||!['room','dm','group','channel'].includes(kind)||row.archived_for_me!==undefined&&typeof row.archived_for_me!=='boolean'||row.marked_unread!==undefined&&typeof row.marked_unread!=='boolean')throw new Error('Unverified personal chat pin.');
    ids.add(id);
    if(kind==='dm'){
      const peer=row.peer?.id,last=row.last_message;
      if(typeof peer!=='string'||!peer||peer===v.identity.viewer||id!==chatId(v.identity.viewer,peer)||typeof row.peer.name!=='string'||!['owner','guest','agent'].includes(row.peer.role)||
        !Number.isSafeInteger(row.unread)||row.unread<0||row.first_unread_id!=null&&(!Number.isSafeInteger(row.first_unread_id)||row.first_unread_id<1)||
        last!=null&&(!Number.isSafeInteger(last.id)||last.id<1||typeof last.preview!=='string'||typeof last.created_at!=='string'||last.author_id!=null&&typeof last.author_id!=='string'))throw new Error('Unverified personal direct chat pin.');
    }else if(kind==='room'?id!=='room':!isGroup(id)||!id.startsWith(kind+':'))throw new Error('Unverified personal conversation pin.');
  }
  return {available:value.available,items:value.items};
}
function personalPinned(v,id){return v.personalPins?.items.some(p=>p.id===id)===true;}
function prunePersonalPins(v,kind,allowed){
  const state=v.personalPins;if(!state?.available)return;
  const items=state.items.filter(row=>kind==='dm'?row.kind!=='dm'||allowed.has(row.peer.id):!isGroup(row.id)||allowed.has(row.id));
  if(items.length!==state.items.length){v.personalPins={...state,items};v.pinRevision++;}
}
function applyPersonalPins(v,state){
  v.personalPins={...state,items:state.items.filter(row=>row.kind==='dm'?Boolean(member(row.peer.id)):row.kind==='room'||Boolean(groupFor(v,row.id)))};
  let archiveChanged=false;
  for(const row of v.personalPins.items)if(typeof row.archived_for_me==='boolean'&&personalArchived(v,row.id)!==row.archived_for_me){v.archiveKnown.set(row.id,row.archived_for_me);archiveChanged=true;}
  if(archiveChanged)v.archiveRevision++;
  let unreadChanged=false;for(const row of v.personalPins.items)if(typeof row.marked_unread==='boolean'&&personalUnread(v,row.id)!==row.marked_unread){v.unreadKnown.set(row.id,row.marked_unread);unreadChanged=true;}if(unreadChanged)v.unreadRevision++;
  v.pinRevision++;
}
function parseArchiveProjection(v,value,mode){
  if(value==null&&mode==='active')return {available:false,mode,roomArchived:false,groups:new Set()};
  if(value?.room_id!==app.state.room.id||value?.viewer_id!==v.identity.viewer||value.mode!==mode||typeof value.available!=='boolean'||typeof value.room_archived!=='boolean'||!Array.isArray(value.archived_group_ids)||value.archived_group_ids.length>200||value.archived_group_ids.some(id=>!isGroup(id))||new Set(value.archived_group_ids).size!==value.archived_group_ids.length||!value.available&&(value.room_archived||value.archived_group_ids.length))throw new Error('Unverified personal archive view.');
  return {available:value.available,mode,roomArchived:value.room_archived,groups:new Set(value.archived_group_ids)};
}
function personalArchived(v,id){return v.archiveKnown.has(id)?v.archiveKnown.get(id):null;}
function applyArchiveProjection(v,state,rows){
  v.archiveInfo=state;v.archiveReady=true;
  if(state.available){
    v.archiveKnown.set('room',state.roomArchived);
    for(const g of v.groups)v.archiveKnown.set(g.id,state.groups.has(g.id));
    for(const row of rows)v.archiveKnown.set(row.id,state.mode==='archived');
  }
  v.archiveRevision++;
}
function pruneArchiveKnown(v,kind,allowed){
  let removed=false;
  for(const id of v.archiveKnown.keys())if(kind==='dm'?id.startsWith('dm:')&&!allowed.has(id):isGroup(id)&&!allowed.has(id)){v.archiveKnown.delete(id);removed=true;}
  if(removed)v.archiveRevision++;
}
function personalUnread(v,id){return v.unreadKnown.has(id)?v.unreadKnown.get(id):null;}
function parseUnreadProjection(v,r,mode){
  if(r==null&&mode==='all')return {available:false,roomMarked:false,groups:new Set()};
  if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.mode!==mode||typeof r.available!=='boolean'||typeof r.room_marked_unread!=='boolean'||!Array.isArray(r.marked_group_ids)||r.marked_group_ids.length>200||r.marked_group_ids.some(id=>!isGroup(id))||new Set(r.marked_group_ids).size!==r.marked_group_ids.length||!r.available&&(r.room_marked_unread||r.marked_group_ids.length))throw new Error('Unverified unread reminders.');
  return {available:r.available,roomMarked:r.room_marked_unread,groups:new Set(r.marked_group_ids)};
}
function applyUnreadProjection(v,state,rows){
  v.unreadInfo=state;
  if(state.available){v.unreadKnown.set('room',state.roomMarked);for(const g of v.groups)v.unreadKnown.set(g.id,state.groups.has(g.id));for(const row of rows)v.unreadKnown.set(row.id,row.marked_unread===true);}
  v.unreadRevision++;
}
function pruneUnreadKnown(v,kind,allowed){
  let removed=false;for(const id of v.unreadKnown.keys())if(kind==='dm'?id.startsWith('dm:')&&!allowed.has(id):isGroup(id)&&!allowed.has(id)){v.unreadKnown.delete(id);removed=true;}
  if(removed)v.unreadRevision++;
}
const directoryTerm=value=>String(value??'').replace(/^\p{White_Space}+|\p{White_Space}+$/gu,'');
function cancelNameChoice(v){
  if(v.nameChoice){clearTimeout(v.nameChoice.timer);v.nameChoice.controller.abort();v.nameChoice=null;}
}
function invalidateDirectory(v){
  if(v.selected?.peer)v.selected.directorySummary=summaryFor(v,v.selected)||v.selected.directorySummary;
  v.summary?.abort();v.summary=null;v.directoryQueued=v.moreQueued=false;v.archiveReady=false;v.nameReady=false;v.nameFailed=false;v.directory=[];v.directoryDepth=DIRECTORY_STEP;v.next=null;v.error='';
  v.root.querySelector('.moot-chat-list .moot-rows').scrollTop=0;
}
function setDirectoryQuery(v,value){
  const before=directoryTerm(v.query);v.query=value;
  if(before===directoryTerm(value)){paintList(v);return;}
  clearTimeout(v.nameTimer);v.nameTimer=null;cancelNameChoice(v);invalidateDirectory(v);paintList(v);
  if(Array.from(directoryTerm(value)).length>120){v.error='Search up to 120 characters.';paintList(v);return;}
  if(!directoryTerm(value)){void refreshDirectory(v);return;}
  v.nameTimer=setTimeout(()=>{v.nameTimer=null;if(visible(v))void refreshDirectory(v);},180);
}
function setDirectoryFilter(v,filter){
  if(v.filter===filter)return;
  const changed=(v.filter==='unread')!==(filter==='unread');v.filter=filter;cancelNameChoice(v);
  if(!changed){paintList(v);return;}
  clearTimeout(v.nameTimer);v.nameTimer=null;invalidateDirectory(v);paintList(v);void refreshDirectory(v);
}
function switchArchiveView(v){
  if(!visible(v)||!v.archiveInfo?.available||v.archiveWrite||v.pinWrite||v.unreadWrite)return;
  clearTimeout(v.nameTimer);v.nameTimer=null;cancelNameChoice(v);invalidateDirectory(v);
  v.archiveMode=v.archiveMode==='active'?'archived':'active';v.filter='all';paintList(v);void refreshDirectory(v);
}
function directoryChoiceRecords(v,roster=v.roster,groups=v.groups,roomTitle=app.state.room.name){
  const records=new Map(),cohorts=new Map();
  for(const [id,r] of pickerRecords(v,roster?[...roster.values()]:[]))records.set(chatId(v.identity.viewer,id),{tag:r.tag,blocked:r.blocked,signature:r.signature,kind:'contact'});
  for(const row of [{id:'room',kind:'room',title:roomTitle},...groups]){
    const key=pickerFold(row.title);if(!cohorts.has(key))cohorts.set(key,[]);cohorts.get(key).push(row);
  }
  for(const rows of cohorts.values()){
    const ordered=[...rows].sort((a,b)=>a.id<b.id?-1:a.id>b.id?1:0),signature=JSON.stringify(ordered.map(r=>[r.id,r.kind,r.title]));
    const tags=rows.length>1?new Map(rows.map(r=>[r.id,pickerCompareTag('chat:'+r.id)])):new Map(),counts=new Map();
    for(const tag of tags.values())counts.set(tag,(counts.get(tag)||0)+1);
    for(const row of rows){const tag=tags.get(row.id)||null;records.set(row.id,{tag,blocked:Boolean(tag&&counts.get(tag)>1),signature,kind:row.kind});}
  }
  return records;
}
async function chooseDirectoryName(v,el){
  const id=el.dataset.conversation,peer=el.dataset.peer||null,term=directoryTerm(v.query),archiveMode=v.archiveMode,filter=v.filter,unreadMode=filter==='unread'?'unread':'all';
  if(!term||!v.nameReady||el.disabled||!visible(v)||!v.root.querySelector('.moot-rows').contains(el))return;
  const before=directoryChoiceRecords(v).get(id);if(!before||before.blocked||peer&&id!==chatId(v.identity.viewer,peer))return;
  cancelNameChoice(v);stopEarlierPickerRoster(v);
  const c=new AbortController(),op={controller:c,timer:null},revision=v.rosterRevision;
  v.nameChoice=op;op.timer=setTimeout(()=>c.abort(),10000);
  const current=()=>visible(v)&&v.nameChoice===op&&directoryTerm(v.query)===term&&v.archiveMode===archiveMode&&v.filter===filter;
  const status=v.root.querySelector('#moot-list-status');status.textContent='Checking this chat…';el.setAttribute('aria-busy','true');
  function changed(){
    if(!current())return;invalidateDirectory(v);paintList(v);toast('Chats changed. Review the current results and choose again.','error');void refreshDirectory(v);
  }
  try{
    const roster=await readPickerRoster(v,c.signal);if(!current()||c.signal.aborted)return;
    const r=await api('/conversations?limit=1&personal_pins=1&archive='+archiveMode+'&unread_view='+unreadMode+'&name='+encodeURIComponent(term)+'&name_id='+encodeURIComponent(id),{signal:c.signal,rejectRedirect:true});
    if(!current()||c.signal.aborted)return;
    if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.name_query!==term||r.name_id!==id||r.archive_mode!==archiveMode||r.unread_mode!==unreadMode||typeof r.name_match!=='boolean'||!Array.isArray(r.groups)||r.groups.some(g=>!isGroup(g?.id)||!['group','channel'].includes(g.kind)||typeof g.title!=='string'||!Array.isArray(g.member_ids)||!g.member_ids.includes(v.identity.viewer))||!Array.isArray(r.items))throw new Error('Unverified current chat result.');
    const checked=directoryChoiceRecords(v,roster,r.groups,r.room?.title||app.state.room.name).get(id),observed=directoryChoiceRecords(v).get(id);
    if(!r.name_match||!checked||checked.blocked||checked.signature!==before.signature||!observed||observed.signature!==before.signature){changed();return;}
    // A real successful search receipt can be held while the user loses
    // membership or the contact changes. Verify after receiving it, before
    // any ordinary history navigation. No read/ACK or message body is needed.
    const [archiveState,latestRoster,latestGroup]=await Promise.all([
      api('/conversations/archive?conversation='+encodeURIComponent(id),{signal:c.signal,rejectRedirect:true}),
      peer?readPickerRoster(v,c.signal):Promise.resolve(roster),
      isGroup(id)?api('/chat-groups/'+id,{signal:c.signal,rejectRedirect:true}):Promise.resolve(null)
    ]);
    if(!current()||c.signal.aborted)return;
    if(archiveState?.room_id!==app.state.room.id||archiveState.viewer_id!==v.identity.viewer||archiveState.conversation!==id||typeof archiveState.available!=='boolean'||typeof archiveState.archived!=='boolean'||archiveState.archived!==(archiveMode==='archived')){changed();return;}
    const latestChoice=directoryChoiceRecords(v,latestRoster,r.groups,r.room?.title||app.state.room.name).get(id),latestObserved=directoryChoiceRecords(v).get(id);
    if(!latestChoice||latestChoice.blocked||latestChoice.signature!==before.signature||!latestObserved||latestObserved.signature!==before.signature){changed();return;}
    if(isGroup(id)){
      const g=latestGroup?.group,matched=r.groups.find(row=>row.id===id);
      if(!g||g.id!==id||!Array.isArray(g.member_ids)||!g.member_ids.includes(v.identity.viewer)||g.title!==matched?.title||g.kind!==matched?.kind){changed();return;}
    }
    if(v.rosterRevision===revision)reconcileRoster(v,latestRoster);
    if(!current()||c.signal.aborted)return;
    // Update just the selected authorized summary for correct first-unread
    // navigation; leave the independently maintained full list/pin state alone.
    if(peer){
      const fresh=r.items.find(row=>row.id===id&&row.peer?.id===peer);
      const pin=r.personal_pins?.items?.find(row=>row.id===id&&row.peer?.id===peer);
      if(fresh){const i=v.directory.findIndex(row=>row.id===id);if(i>=0)v.directory[i]=fresh;else v.directory.push(fresh);}
      else if(pin&&v.personalPins){const i=v.personalPins.items.findIndex(row=>row.id===id);if(i>=0)v.personalPins.items[i]=pin;}
      else {changed();return;}
    }else if(isGroup(id)){
      const fresh=latestGroup?.group,i=v.groups.findIndex(row=>row.id===id);if(!fresh||i<0){changed();return;}v.groups[i]=fresh;
    }else if(id==='room'&&r.room?.id==='room')v.room=r.room;
    if(!current()||c.signal.aborted)return;
    void select(v,id,peer,true,false,true);
  }catch(e){
    if(!current())return;
    if(c.signal.aborted){toast('Could not check this chat. Choose again to retry.','error');return;}
    handleError(e);if(!current())return;
    if(e instanceof ApiError&&[403,404].includes(e.status))changed();
    else toast('Could not check this chat. Choose again to retry.','error');
  }finally{clearTimeout(op.timer);if(v.nameChoice===op){v.nameChoice=null;if(el.isConnected)el.removeAttribute('aria-busy');if(visible(v))status.textContent=v.error;}}
}
const personalPinGlyph='<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M16 9V4l1-1H7l1 1v5c0 2-3 3-3 5h14c0-2-3-3-3-5ZM12 14v7"/></svg>';
function paintList(v, { preserveScroll = false } = {}) {
  if (!visible(v)) return;
  saveDraftRecovery(v);paintDraftRecoveryStatus(v);
  paintChatInbox();
  const archivedView=v.archiveMode==='archived',archiveAvailable=v.archiveInfo?.available===true;
  const nav=v.root.querySelector('#moot-archive-nav');nav.hidden=!archiveAvailable;nav.textContent=archivedView?'Chats':'Archived';nav.setAttribute('aria-label',archivedView?'Back to active Chats':'Archived chats');
  v.root.querySelector('#moot-list-title').textContent=archivedView?'Archived':'Chats';
  v.root.querySelector('.moot-list-actions .moot-quick').hidden=archivedView;
  v.root.querySelector('#moot-archive-note').hidden=!archivedView;
  v.root.querySelector('.moot-chat-list .moot-rows').setAttribute('aria-label',archivedView?'Archived chats':'Chats');
  if(archivedView)v.root.querySelector('.moot-priority').hidden=true;
  const roomName=v.root.querySelector('#om-directory-room-name');if(roomName){roomName.textContent=app.state.room.name;roomName.parentElement.title=app.state.room.name;}
  const nameTerm=directoryTerm(v.query),matches=value=>pickerFold(value).includes(pickerFold(nameTerm));
  const lastRoom=(app.state.messages||[]).filter(m=>m.conversation==='room'&&!m.deleted_at).at(-1);
  const room = v.room || { id:'room', kind:'room', title:app.state.room.name, unread:app.state.viewer.unread || 0,
    last_message: lastRoom ? { author_id:lastRoom.author_id, preview:lastRoom.text, created_at:lastRoom.created_at } : null };
  const pinRows=v.personalPins?.items||[],pinOrder=new Map(pinRows.map((row,i)=>[row.id,i]));
  const directory=new Map([room,...v.groups,...v.directory].map(row=>[row.id,row]));
  // Pinned DMs outside the ordinary page (including an empty DM) are supplied
  // by the independent native pin projection. Do not duplicate normal rows.
  for(const row of pinRows)if(row.kind==='dm'&&!directory.has(row.id))directory.set(row.id,row);
  const rows = [...directory.values()].sort((a,b)=>(pinOrder.get(a.id)??Infinity)-(pinOrder.get(b.id)??Infinity)||Date.parse(b.last_message?.created_at||0)-Date.parse(a.last_message?.created_at||0)).filter(row => {
    const peer = row.peer && member(row.peer.id);
    if (row.peer && !peer) return false;
    if(nameTerm&&!v.nameReady)return false;
    if(archiveAvailable&&(!v.archiveReady||personalArchived(v,row.id)!==archivedView))return false;
    return matches(peer?.name || row.title || '') &&
      (v.filter==='all' || (v.filter==='unread' && (row.unread||personalUnread(v,row.id)===true)) ||
       (v.filter==='groups' && ['group','room'].includes(row.kind)) || (v.filter==='channels' && row.kind==='channel'));
  });
  const focused = document.activeElement?.dataset?.conversation;
  const list = v.root.querySelector('.moot-rows');
  const choices=nameTerm?directoryChoiceRecords(v):new Map();
  const markup = rows.map(row => {
    const peerId = row.peer?.id || '';
    const peer = peerId ? member(peerId) : null;
    const name = peer?.name || row.title || app.state.room.name;
    const isDraft=Boolean(v.drafts.get(row.id)?.text||v.drafts.get(row.id)?.file||v.drafts.get(row.id)?.batch);
    const text=Array.from(String(row.last_message?.preview||row.last_message?.text||'')).slice(0,120).join('')||(peerId?'No messages yet':row.kind==='channel'?'No posts yet':'No messages yet');
    const authorId=row.last_message?.author_id;
    const author=authorId===v.identity.viewer?'You':authorId?member(authorId)?.name:'';
    const prefix=author && (!peerId||authorId===v.identity.viewer)?esc(author)+': ':'';
    const snippet=isDraft?'<span class="moot-draft-label">Draft</span>':prefix+esc(text);
    const agent = peerId && role(peer)==='Agent';
    const unread=Number.isSafeInteger(row.unread)&&row.unread>0;
    const marked=personalUnread(v,row.id)===true,choice=choices.get(row.id);
    const compare=choice?.tag?'<span class="moot-directory-compare" title="Compare only, not identity verification">'+esc((choice.kind==='contact'?'Contact':choice.kind==='channel'?'Channel':choice.kind==='group'?'Group':'Room')+' tag '+choice.tag)+'</span>':'';
    const blocked=Boolean(nameTerm&&choice?.blocked);
    return `<li><button type="button" data-chat-action="select" data-kind="${peerId?'direct':row.kind}" data-conversation="${esc(row.id)}" data-peer="${esc(peerId)}" ${blocked?'disabled title="Name comparison conflict; choose a current contact name."':''} ${v.selected?.id===row.id?'aria-current="true"':''}>
      ${peerId?peopleAvatar(peer):conversationAvatar(row.kind)}<span class="moot-row-text"><span class="moot-row-title"><strong>${esc(name)}</strong>${agent?'<span class="moot-agent-label">Agent</span>':''}${pinOrder.has(row.id)?'<span class="moot-personal-pin-indicator" title="Pinned chat">'+personalPinGlyph+'<span class="visually-hidden">Pinned chat</span></span>':''}${marked?'<span class="moot-unread-reminder" title="Marked unread for you"><span class="visually-hidden">Marked unread for you</span></span>':''}</span>
       ${compare}<small>${snippet}</small></span>
      <span class="moot-row-meta">${row.last_message?.created_at ? '<time datetime="'+esc(row.last_message.created_at)+'">'+esc(msgTime(row.last_message.created_at))+'</time>':''}
      ${unread?'<span class="moot-unread">'+esc(row.unread)+'<span class="visually-hidden"> unread</span></span>':''}</span>
    </button></li>`;
  }).join('');
  const listKey=markup||JSON.stringify([v.archiveMode,v.archiveReady,v.nameReady,v.error,v.query,v.filter]);
  if (list._mootMarkup !== listKey) {
    const anchor=preserveScroll?directoryScrollAnchor(list):null;
    list.innerHTML = markup || `<li class="moot-empty"><p>${nameTerm&&!v.nameReady?(v.error||'Searching chats…'):!v.archiveReady?(v.error?'Conversation list could not load.':'Loading chats…'):nameTerm?'No conversations match.':archivedView?'No archived conversations.':'No conversations in this filter.'}</p>${nameTerm&&!v.nameReady?(v.error?(Array.from(nameTerm).length<=120?button('retry-chat-search','Retry search'):'')+button('clear-search','Clear search'):''):!v.archiveReady?'':nameTerm?button('clear-search','Clear search'):archivedView?'':button('new','Start a chat')}</li>`;
    // Keep DOM metadata free of message previews and draft text.
    list._mootMarkup = listKey;
    restoreDirectoryScroll(list,anchor);
    if (focused) [...list.querySelectorAll('button')].find(b=>b.dataset.conversation===focused)?.focus({preventScroll:true});
  }
  for (const el of v.root.querySelectorAll('.moot-filters button')) el.setAttribute('aria-pressed',String(el.dataset.filter===v.filter));
  v.root.querySelector('#moot-list-status').textContent = v.error;
  v.root.querySelector('#moot-list-more').hidden = !v.next||Boolean(nameTerm&&(!v.nameReady||v.filter==='groups'||v.filter==='channels'));
  const agentAction=v.root.querySelector('#moot-add-agent');
  const canAdd=app.state?.viewer?.role==='owner'&&!app.demo&&!app.state?.demo;
  if (canAdd && !agentAction.firstElementChild) agentAction.innerHTML=button('quick-manage',plusIcon+'<span>Add an agent</span>','data-kind="create-agent"');
  else if (!canAdd && agentAction.firstElementChild) agentAction.replaceChildren();
  agentAction.hidden=true;
}
// The authenticated roster is independent of the message-ordered directory.
function reconcileRoster(v, roster) {
  const allowed = new Set([...roster.keys()].filter(id => id !== v.identity.viewer)
    .map(id => chatId(v.identity.viewer,id)).concat(v.groups.map(g=>g.id)));
  v.roster = roster;v.rosterRevision++;observeAvatarRoster(roster);
  for(const [id,e] of v.messageEdits)if(e.conversation!=='room'&&!allowed.has(e.conversation))v.messageEdits.delete(id);
  for(const id of v.directBlocks.keys())if(!allowed.has(id))v.directBlocks.delete(id);
  const pending=v.batchForwardPending;
  if(pending&&[pending.source,pending.dest].some(id=>id!=='room'&&!allowed.has(id))){pending.body=null;pending.revoked=true;}
  v.batchForwardDialog?.checkScope(allowed);
  prunePersonalPins(v,'dm',new Set(roster.keys()));
  pruneArchiveKnown(v,'dm',new Set([...roster.keys()].filter(id=>id!==v.identity.viewer).map(id=>chatId(v.identity.viewer,id))));
  pruneUnreadKnown(v,'dm',new Set([...roster.keys()].filter(id=>id!==v.identity.viewer).map(id=>chatId(v.identity.viewer,id))));
  pruneSavedKnown(v,'dm',new Set([...roster.keys()].filter(id=>id!==v.identity.viewer).map(id=>chatId(v.identity.viewer,id))));
  for(const [id,entry] of v.voicePositions)if(entry.conversation!=='room'&&!allowed.has(entry.conversation))v.voicePositions.delete(id);
  v.directory = v.directory.filter(row => allowed.has(row.id));
  for (const cache of [v.drafts,v.positions]) {
    if (cache) for (const id of cache.keys()) if (id !== 'room' && !allowed.has(id)) cache.delete(id);
  }
  for(const entry of mobileNav?.steps||[]) {
    if(entry.thread?.peer&&!roster.has(entry.thread.peer)){entry.thread=null;entry.kind='list';}
  }
  const t = v.selected;
  if (t?.peer && !roster.has(t.peer)) {
    stopReplyReview(v);stopQuoteOpen(v);cancelInitialHistoryRetry(t);
    v.reads?.abort(); v.request?.abort(); v.search?.abort();
    clearTimeout(v.announceTimer); v.announceCount = 0;
    cancelVoice(v); clearFileRead(v);
    v.selected = null;
    v.mobileOpen = false;
    if (app.modal && document.querySelector('#modal-root .moot-modal')) closeModal();
    v.root.querySelector('.moot-log-records').replaceChildren();
    v.root.querySelector('#moot-thread-tools').replaceChildren();
    v.root.querySelector('#moot-thread-title').textContent = 'Choose a chat';
    v.root.querySelector('#moot-thread-scope').textContent = '';
    v.root.querySelector('#moot-thread-contact-tag').hidden=true;v.root.querySelector('#moot-thread-contact-tag').textContent='';
    v.root.querySelector('#moot-compose-text').value = '';
    v.root.querySelector('#moot-live-messages').textContent = '';
    v.root.querySelector('#moot-thread-status').textContent = '';
    const reply = v.root.querySelector('#moot-reply');
    reply.replaceChildren(); reply.hidden = true;
    const fileDraft=v.root.querySelector('#moot-file-draft'); fileDraft.replaceChildren(); fileDraft._mootMarkup=''; fileDraft.hidden=true;
    v.root.querySelector('#moot-jump').hidden = true;
    v.root.querySelector('#moot-copy-draft').hidden = true;
    const detail = v.root.querySelector('#moot-thread-detail');
    detail.replaceChildren(); detail.hidden = true;
    delete v.root.querySelector('.moot-chat').dataset.details;
    paintSelection(v);
    if (isSmall()) v.root.querySelector('#moot-list-query').focus({preventScroll:true});
    else void select(v,'room',null,false);
    toast('Conversation closed because that member is no longer in this room.');
  } else if (t) {
    paintHeading(v);
    if (active(v,t)) {paintComposer(v,t);if(t.ready){rememberScroll(v,t);paintLog(v,t);}}
  }
  paintList(v,{preserveScroll:true});
  paintMemberPicker(v);
  v.globalSearchDialog?.prune('dm',new Set(roster.keys()));
}
function refreshRoster(v) {
  if (v.rosterRequest) return v.rosterRequest.promise;
  const controller = new AbortController();
  const job = {controller};
  v.rosterRequest = job;
  job.promise = (async () => {
    try {
      const r = await api('/members?view=directory', {signal:controller.signal,rejectRedirect:true});
      if (!visible(v) || controller.signal.aborted || v.rosterRequest !== job) return false;
      if (!Array.isArray(r.members) || r.members.some(m => typeof m?.id !== 'string' || !m.id ||
          typeof m.name !== 'string')) throw new Error('Unverified room roster.');
      const roster = new Map(r.members.map(m => [m.id,m]));
      if (roster.size !== r.members.length || !roster.has(v.identity.viewer)) throw new Error('Unverified room roster.');
      reconcileRoster(v,roster);
      return true;
    } catch(e) {
      if (visible(v) && !controller.signal.aborted) handleError(e);
      return false;
    } finally { if (v.rosterRequest === job) v.rosterRequest = null; }
  })();
  return job.promise;
}
async function refreshDirectory(v, more = false) {
  if (!visible(v) || more && !v.next) return;
  const nameTerm=directoryTerm(v.query);if(Array.from(nameTerm).length>120||nameTerm&&v.nameFailed)return;
  if(v.nameTimer){clearTimeout(v.nameTimer);v.nameTimer=null;}
  if (v.summary) {
    if (more) v.moreQueued = true;
    else v.directoryQueued = true;
    return;
  }
  const controller = new AbortController(),pinRevision=v.pinRevision,archiveRevision=v.archiveRevision,archiveMode=v.archiveMode,unreadRevision=v.unreadRevision,unreadMode=v.filter==='unread'?'unread':'all';
  v.summary = controller;let timedOut=false;const timer=nameTerm?setTimeout(()=>{timedOut=true;controller.abort();},10000):null;
  try {
    const depth = v.directoryDepth + (more ? DIRECTORY_STEP : 0);
    const ordered = new Map(), seen = new Set();
    let head, cursor = null;
    for (let i=0; i<Math.ceil(depth/DIRECTORY_BATCH)+2; i++) {
      const limit = Math.min(DIRECTORY_BATCH,depth - ordered.size);
      const r = await api('/conversations?limit='+limit+'&archive='+archiveMode+'&unread_view='+unreadMode+(nameTerm?'&name='+encodeURIComponent(nameTerm):'')+(cursor ? '&cursor='+encodeURIComponent(cursor):'&personal_pins=1&personal_saved=1&forward_batches=1&forward_files=1&direct_blocks=1&message_reports=1'),
        {signal:controller.signal,rejectRedirect:true});
      if (!visible(v) || controller.signal.aborted) return;
      if ((r.room_code && r.room_code!==v.identity.room) || (app.state.room.id && r.room_id!==app.state.room.id) ||
          r.viewer_id!==v.identity.viewer || (r.archive_mode!==undefined&&r.archive_mode!==archiveMode) || (r.unread_mode!==undefined&&r.unread_mode!==unreadMode) || (nameTerm&&r.name_query!==nameTerm) || !Array.isArray(r.items) || r.items.length>limit ||
          (r.next_cursor!=null && (typeof r.next_cursor!=='string' || !r.next_cursor || seen.has(r.next_cursor) || !r.items.length)))
        throw new Error('Unverified conversation list.');
      head ??= r;
      for (const item of r.items) {
        if(r.unread_mode!==undefined&&typeof item.marked_unread!=='boolean')throw new Error('Unverified unread reminder.');
        const peer = item.peer?.id;
        if (peer && peer!==v.identity.viewer && item.id===chatId(v.identity.viewer,peer) && !ordered.has(item.id))
          ordered.set(item.id,item);
      }
      cursor = r.next_cursor || null;
      if (!cursor || ordered.size>=depth) break;
      seen.add(cursor);
    }
    if(typeof head.personal_saved_available==='boolean')v.savedAvailable=head.personal_saved_available&&!app.demo;
    v.batchForwardAvailable=head.forward_batches_available===true&&!app.demo;v.fileForwardAvailable=head.forward_files_available===true&&!app.demo;
    const hadDirectBlocks=v.directBlocksAvailable;v.directBlocksAvailable=head.direct_blocks_available===true&&!app.demo;v.reportsAvailable=head.message_reports_available===true&&!app.demo;if(!hadDirectBlocks&&v.directBlocksAvailable&&v.selected?.peer)void refreshDirectBlock(v,v.selected);
    const pins=parsePersonalPins(v,head.personal_pins,true),archive=parseArchiveProjection(v,head.personal_archive,archiveMode),unread=parseUnreadProjection(v,head.personal_unread,unreadMode);
    if(nameTerm){const revision=v.rosterRevision;const roster=await readPickerRoster(v,controller.signal);if(!visible(v)||controller.signal.aborted)return;if(v.rosterRevision===revision)reconcileRoster(v,roster);}
    else if (!v.roster || [...ordered.values(),...pins.items.filter(item=>item.kind==='dm')].some(item => !member(item.peer.id))) await refreshRoster(v);
    if (!visible(v) || controller.signal.aborted) return;
    if (head.room?.id === 'room') v.room = head.room;
    if(v.selected?.peer)v.selected.directorySummary=summaryFor(v,v.selected)||v.selected.directorySummary;
    v.directory = [...ordered.values()].filter(item => member(item.peer.id));
    const g=await api('/chat-groups',{signal:controller.signal,rejectRedirect:true});
    if(!visible(v)||controller.signal.aborted)return;
    if(!Array.isArray(g.groups)||g.groups.some(x=>!isGroup(x?.id)||!['group','channel'].includes(x.kind)||typeof x.title!=='string'||!Array.isArray(x.member_ids)||!x.member_ids.includes(v.identity.viewer)))throw new Error('Unverified group directory.');
    const previousGroup=v.selected&&groupFor(v,v.selected.id);const previousPosting=previousGroup?.can_post;
    v.groups=g.groups;restoreDraftRows(v,true);
    for(const [id,e] of v.messageEdits)if(isGroup(e.conversation)&&!groupFor(v,e.conversation))v.messageEdits.delete(id);
    prunePersonalPins(v,'group',new Set(g.groups.map(x=>x.id)));
    pruneArchiveKnown(v,'group',new Set(g.groups.map(x=>x.id)));
    pruneUnreadKnown(v,'group',new Set(g.groups.map(x=>x.id)));
    pruneSavedKnown(v,'group',new Set(g.groups.map(x=>x.id)));
    if(v.archiveRevision===archiveRevision)applyArchiveProjection(v,archive,v.directory);
    else v.directoryQueued=true;
    if(v.unreadRevision===unreadRevision)applyUnreadProjection(v,unread,v.directory);else v.directoryQueued=true;
    if(v.pinRevision===pinRevision)applyPersonalPins(v,pins);
    v.globalSearchDialog?.prune('group',new Set(g.groups.map(x=>x.id)));
    for(const [id,entry] of v.voicePositions)if(isGroup(entry.conversation)&&!groupFor(v,entry.conversation))v.voicePositions.delete(id);
    if(v.selected?.privateReplyReturn&&!groupFor(v,v.selected.privateReplyReturn.group)){
      const gone=v.selected.privateReplyReturn.group;v.selected.privateReplyReturn=null;
      for(const entry of mobileNav?.steps||[])if(entry.thread?.id===gone){entry.thread=null;entry.kind='list';}
      paintHeading(v);
    }
    if(v.selected&&isGroup(v.selected.id)&&!groupFor(v,v.selected.id)) closeRevokedGroup(v,v.selected);
    else if(v.selected&&isGroup(v.selected.id)){
      paintHeading(v);
      const currentGroup=groupFor(v,v.selected.id);
      if((previousPosting!==currentGroup?.can_post||JSON.stringify(previousGroup?.member_ids)!==JSON.stringify(currentGroup?.member_ids))&&active(v,v.selected)){
        const t=v.selected;paintComposer(v,t);if(t.ready){rememberScroll(v,t);paintLog(v,t);}
      }
    }
    for(const map of [v.drafts,v.positions])if(map)for(const key of map.keys())if(isGroup(key)&&!groupFor(v,key))map.delete(key);saveDraftRecovery(v);
    v.directoryDepth = depth;
    v.nameReady=true;v.nameFailed=false;v.next = cursor;
    v.error = '';
    v.lastSync = Date.now();
    if (!v.sync && Number.isSafeInteger(head.snapshot?.message_after)) startSync(v,head.snapshot);
    paintList(v,{preserveScroll:!more});
  } catch(e) {
    if (visible(v) && (!controller.signal.aborted||timedOut)&&v.summary===controller) {
      if(!timedOut)handleError(e);
      if (visible(v)&&v.summary===controller) {
        if(nameTerm){v.nameReady=false;v.nameFailed=true;v.directory=[];v.next=null;v.error='Could not search chats. Try again.';v.directoryQueued=v.moreQueued=false;}
        else v.error='Reconnecting. Conversation list could not refresh.';
        paintList(v);
      }
    }
  } finally {
    clearTimeout(timer);
    if (v.summary===controller) {
      v.summary=null;
      if(timedOut&&visible(v)){v.nameReady=false;v.nameFailed=true;v.directory=[];v.next=null;v.error='Could not search chats. Try again.';paintList(v);v.directoryQueued=v.moreQueued=false;}
      const queued = v.directoryQueued || v.moreQueued;
      const needMore = v.moreQueued && Boolean(v.next);
      v.directoryQueued=v.moreQueued=false;
      if (queued && visible(v) && !controller.signal.aborted) void refreshDirectory(v,needMore);
    }
  }
}
function paintHeading(v) {
  const t=v.selected;
  if (!visible(v) || !t) return;
  v.root.querySelector('#moot-return-search').hidden=!t.returnSearch;
  v.root.querySelector('#moot-global-return-row').hidden=!t.returnGlobalSearch;
  const returnSaved=t.returnGlobalSearch?.kind==='saved',returnButton=v.root.querySelector('#moot-return-global-search');returnButton.textContent=returnSaved?'Back to saved messages':'Back to search';returnButton.setAttribute('aria-label',returnSaved?'Back to saved messages':'Back to search results');
  v.root.querySelector('#moot-return-files').hidden=!t.returnFiles;
  v.root.querySelector('#moot-return-files').textContent=t.returnFiles?.kind==='links'?'Back to links':'Back to files';
  v.root.querySelector('#moot-private-return').hidden=!t.privateReplyReturn||isSmall()||!groupFor(v,t.privateReplyReturn.group);
  v.root.querySelector('.moot-back').setAttribute('aria-label',t.privateReplyReturn&&groupFor(v,t.privateReplyReturn.group)?'Back to group':'Back to Chats');
  const meetingBack=t.id==='room'&&Boolean(v.meetingReplyReturn);
  v.root.querySelector('#moot-meeting-reply-back').hidden=!meetingBack;
  v.root.querySelector('.moot-back').hidden=meetingBack;
  const name=threadTitle(t);
  const sourceName=v.root.querySelector('#moot-global-source-name');sourceName.textContent=t.returnGlobalSearch?name:'';sourceName.title=t.returnGlobalSearch?name:'';
  v.root.querySelector('#moot-thread-title').textContent = name;
  const av=v.root.querySelector('#moot-thread-avatar');
  const peer=t.peer?member(t.peer):null;
  const group=groupFor(v,t.id);
  const avatarMarkup=t.peer?(peer?peopleAvatar(peer):avatarFor(name)):conversationAvatar(group?.kind);
  if(av._mootAvatar!==avatarMarkup){av.innerHTML=avatarMarkup;av._mootAvatar=avatarMarkup;}
  v.root.querySelector('#moot-thread-scope').textContent = t.peer ?
    agentLabel(peer) : group ? groupScopeLabel(group)+(group.archived?' · Read-only':'') : members().length+' members';
  const tag=t.peer?pickerRecords(v,members()).get(t.peer):null,tagLine=v.root.querySelector('#moot-thread-contact-tag');
  tagLine.hidden=!tag?.tag||tag.blocked;tagLine.textContent=tag?.tag&&!tag.blocked?'Tag '+tag.tag:'';tagLine.title=tag?.tag&&!tag.blocked?'Contact comparison tag, not identity verification.':'';
  const stack=v.root.querySelector('#moot-thread-members');
  stack.hidden=true;
  const stackHtml=t.peer?'':button('goto',`<span class="om-member-stack" aria-hidden="true">${members().slice(0,4).map(peopleAvatar).join('')}</span>`,'data-tab="people" aria-label="View room members"');
  if(stack._mootMarkup!==stackHtml){stack.innerHTML=stackHtml;stack._mootMarkup=stackHtml;}
  const tools = v.root.querySelector('#moot-thread-tools');
  if(t.id!=='room') { tools.replaceChildren(); tools._mootMarkup=''; if(t.details&&canDock())paintDetails(v,t); return; }
  const pin = app.state.pins?.find(m=>v.deletedKnown.get(m.id)!=='room');
  const today = app.state.today;
  const meeting = today?.open;
  const when=meeting?.closes_at ? leftLabel(meeting.closes_at,Date.now()+app.clockOffset) : '';
  const sessionLabel=meeting?.kind==='checkin' ? 'Check-in open' : meeting?.kind==='meeting' ? 'Meeting · '+meeting.name : '';
  const template = (pin ? `<button class="moot-strip" type="button" data-chat-action="jump-message" data-id="${Number(pin.id)}"><strong>Pinned</strong> ${esc(pin.text)}</button>` : '') +
    (sessionLabel ? button('meeting',icon('<rect x="4" y="6" width="16" height="12" rx="3"/><path d="M8 3v5m8-5v5M4 11h16"/>')+'<span>'+esc(sessionLabel+(when?' · '+when:''))+'</span>','class="moot-strip moot-active-meeting" aria-label="Open Meetings"') : '');
  if (tools._mootMarkup !== template) { tools.innerHTML = template; tools._mootMarkup=template; }
  if (t.details && canDock()) paintDetails(v,t);
}
function paintSelection(v) {
  if (!visible(v)) return;
  const t=v.selected;if(!active(v,t)){hideMention(v);stopReplyReview(v);stopQuoteOpen(v);}
  v.root.querySelector('.moot-chat').dataset.thread = String(Boolean(v.mobileOpen && t));
  for (const id of ['moot-thread-search','moot-thread-info','moot-compose']) v.root.querySelector('#'+id).hidden = !t;
  paintWorkActions(v,t);
  v.root.querySelector('.moot-log').hidden = !t;
  v.root.querySelector('#moot-history-older').hidden = !t?.older;
  paintHistoryControls(v,t);
  if (!t) {hideMention(v);v.root.querySelector('#moot-draft-tags').hidden=true;v.root.querySelector('#moot-draft-tags').textContent='';v.root.querySelector('#moot-global-return-row').hidden=true;v.root.querySelector('#moot-global-source-name').textContent='';v.root.querySelector('#moot-global-source-name').title='';v.root.querySelector('#moot-batch-draft').hidden=true;v.root.querySelector('#moot-private-return').hidden=true;v.root.querySelector('#moot-return-files').hidden=true;const f=v.root.querySelector('#moot-file-draft');if(f){f.replaceChildren();f._mootMarkup='';f.hidden=true;}return;}
  v.root.querySelector('#moot-return-search').hidden=!t.returnSearch;
  v.root.querySelector('#moot-return-files').hidden=!t.returnFiles;
  v.root.querySelector('#moot-return-files').textContent=t.returnFiles?.kind==='links'?'Back to links':'Back to files';
  v.root.querySelector('#moot-private-return').hidden=!t.privateReplyReturn||isSmall()||!groupFor(v,t.privateReplyReturn.group);
  v.root.querySelector('.moot-back').setAttribute('aria-label',t.privateReplyReturn&&groupFor(v,t.privateReplyReturn.group)?'Back to group':'Back to Chats');
  paintHeading(v);
  const composer = v.root.querySelector('#moot-compose');
  if(v.composition && v.composition.thread.id!==t.id) endDraftComposition(v);
  const changedBinding=composer.dataset.conversation!==t.id;
  composer.dataset.conversation=t.id;
  const d=draft(v,t);
  const input=composer.elements.text;
  if(v.composition?.draft!==d && (changedBinding||input.value!==d.text)) {
    if(input.value!==d.text)input.value=d.text;
    input.setSelectionRange(d.start,d.end);
    resizeDraftInput(input);
  }
  if(v.composition?.draft!==d)d.syncRevision=null;
  paintComposer(v,t);
  paintLog(v,t,{jump:'restore'});
}
function resizeDraftInput(input) {
  if(!input.getClientRects().length)return;
  input.style.blockSize='auto';
  input.style.blockSize=Math.min(128,input.scrollHeight)+'px';
}
function recordDraftInput(d,input) {
  if(d.text!==input.value){
    d.text=input.value;
    d.revision++;
    d.syncRevision=null;
    if(!d.pending)d.status='';
  }
  d.start=input.selectionStart;
  d.end=input.selectionEnd;
}
function applyDraftConfirmation(v,t,d) {
  const sent=d.confirmed;
  if(!sent||v.composition?.draft===d)return;
  d.confirmed=null;
  if(sent.conversation!==t.id)return;
  const exact=d.revision===sent.revision&&d.text===sent.body.text&&
    (d.reply||null)===(sent.body.reply_to||null)&&(!sent.file||d.file===sent.file);
  // If the user typed a new caption during an upload, keep that text but
  // never leave the already-sent file queued for a second accidental upload.
  if(sent.file&&d.file===sent.file)d.file=null;
  if(!exact)return;
  d.text='';d.reply=null;d.replyReview=null;d.start=d.end=0;
  d.syncRevision=++d.revision;
}
function syncDraftControl(v,t,d,form) {
  if(v.composition?.draft===d||d.syncRevision!==d.revision||form.dataset.conversation!==t.id)return;
  const input=form.elements.text;
  if(input.value!==d.text){
    input.value=d.text;
    input.setSelectionRange(d.start,d.end);
    resizeDraftInput(input);
  }
  d.syncRevision=null;
}
function endDraftComposition(v) {
  const edit=v.composition;
  if(!edit)return;
  v.composition=null;
  if(!still(v))return;
  if(edit.input.form?.dataset.conversation===edit.thread.id)recordDraftInput(edit.draft,edit.input);
  // Let the browser deliver its final composition input before reconciling a receipt.
  setTimeout(()=>{
    if(!still(v))return;
    applyDraftConfirmation(v,edit.thread,edit.draft);
    if(active(v,v.selected)&&v.selected.id===edit.thread.id)paintComposer(v,v.selected);
  },0);
}
function replyExcerpt(v,t,m){
  const f=chatAttachment(m);let text=readableMentionText(m,mentionDisplayContacts(v,t));
  if(f&&(text==='Attachment: '+f.name||f.voice_note&&text==='Voice message'))text=f.voice_note?'Voice message':'File: '+f.name;
  return Array.from(text).slice(0,110).join('');
}
function replySourceProjection(t,id,r){
  const m=r?.message;
  if(!m||m.id!==id||m.conversation!==t.id||typeof m.deleted_at!=='string'&&m.deleted_at!==null||typeof m.text!=='string'||typeof m.author!=='string'||typeof m.kind!=='string'||typeof m.created_at!=='string')throw new Error('Unverified original message.');
  return m;
}
function sameReplySource(a,b){
  return a&&b&&['id','conversation','author_id','author','kind','text','edited_at'].every(k=>a[k]===b[k])&&JSON.stringify(chatAttachment(a))===JSON.stringify(chatAttachment(b));
}
function stopReplyReview(v){const op=v.replyReviewOp;if(op){clearTimeout(op.timer);op.controller.abort();v.replyReviewOp=null;}}
function stopQuoteOpen(v){const op=v.quoteOpenOp;if(op){clearTimeout(op.timer);op.controller.abort();v.quoteOpenOp=null;}}
function setReplyDraft(v,t,d,m){
  stopReplyReview(v);d.reply=m.id;d.replyReview={id:m.id,phase:v.deletedKnown.get(m.id)===t.id?'deleted':'checking',source:m,checked:0};d.revision++;
}
function applyReplyCurrent(v,t,id,m,prior){
  if(m.deleted_at){exactDeletedInPreview(v,t,id);return;}
  const current=t.messages.find(x=>x.id===id);
  if(current&&(!prior||current===prior||sameReplySource(current,prior))&&!sameReplySource(current,m)){
    rememberScroll(v,t);merge(t,[current===prior?{...m,...(current.earlier_history?{earlier_history:true}:{})}:{...current,text:m.text,edited_at:m.edited_at,author:m.author}]);
    if(active(v,t))paintLog(v,t);
  }
}
async function checkReplySource(v,t,{force=false,dispatch=false}={}){
  if(!active(v,t)||!t.ready||t.revoked||navigator.onLine===false)return false;
  const d=draft(v,t),id=d.reply;
  if(!Number.isSafeInteger(id)||id<1)return false;
  if(v.deletedKnown.get(id)===t.id){d.replyReview={id,phase:'deleted',source:null,checked:Date.now()};paintComposer(v,t);return false;}
  if(v.replyReviewOp?.thread===t&&v.replyReviewOp.draft===d&&v.replyReviewOp.id===id&&!force&&!dispatch)return false;
  const previous=d.replyReview?.id===id?d.replyReview:null;
  if(!force&&!dispatch&&previous?.phase==='present'&&Date.now()-previous.checked<8000)return true;
  if(!force&&!dispatch&&previous?.phase==='unverified')return false;
  stopReplyReview(v);const c=new AbortController(),op={thread:t,draft:d,id,controller:c};v.replyReviewOp=op;op.timer=setTimeout(()=>c.abort(),10000);
  const current=()=>v.replyReviewOp===op&&active(v,t)&&!t.revoked&&draft(v,t)===d&&d.reply===id;
  const prior=t.messages.find(m=>m.id===id);
  if(force||dispatch||previous?.phase!=='present'){d.replyReview={id,phase:'checking',source:previous?.source||null,checked:previous?.checked||0};paintComposer(v,t);}
  try{
    let m=replySourceProjection(t,id,await api('/messages/'+id,{signal:c.signal,rejectRedirect:true}));if(!current())return false;
    if(!m.deleted_at){m=replySourceProjection(t,id,await api('/messages/'+id,{signal:c.signal,rejectRedirect:true}));if(!current())return false;}
    if(m.deleted_at){d.replyReview={id,phase:'deleted',source:null,checked:Date.now()};applyReplyCurrent(v,t,id,m,prior);paintComposer(v,t);return false;}
    const changed=dispatch&&previous?.source&&!sameReplySource(previous.source,m);
    d.replyReview={id,phase:'present',source:m,checked:Date.now()};applyReplyCurrent(v,t,id,m,prior);
    if(changed&&!d.pending)d.status='Original message changed. Review the current excerpt, then Send again.';
    paintComposer(v,t);return !changed;
  }catch(err){
    if(!current())return false;handleError(err);if(!current())return false;
    d.replyReview={id,phase:'unverified',source:null,checked:Date.now()};paintComposer(v,t);return false;
  }finally{clearTimeout(op.timer);if(v.replyReviewOp===op)v.replyReviewOp=null;}
}
async function openOriginalQuote(v,t,id){
  if(!active(v,t)||!t.ready||t.revoked||navigator.onLine===false||!Number.isSafeInteger(id)||id<1)return;
  if(!t.messages.some(m=>m.reply_to===id&&!m.deleted_at))return;
  if(v.deletedKnown.get(id)===t.id){paintLog(v,t);return;}
  stopQuoteOpen(v);const c=new AbortController(),op={thread:t,id,controller:c};v.quoteOpenOp=op;op.timer=setTimeout(()=>c.abort(),10000);
  const current=()=>v.quoteOpenOp===op&&active(v,t)&&!t.revoked&&t.messages.some(m=>m.reply_to===id&&!m.deleted_at);
  const previous=t.reviewingJump;
  try{
    let m=replySourceProjection(t,id,await api('/messages/'+id,{signal:c.signal,rejectRedirect:true}));if(!current())return;
    if(!m.deleted_at){m=replySourceProjection(t,id,await api('/messages/'+id,{signal:c.signal,rejectRedirect:true}));if(!current())return;}
    if(m.deleted_at){exactDeletedInPreview(v,t,id);toast('Original message deleted.');return;}
    t.reviewingJump=true;paintHeading(v);
    // The around response must still contain the exact source. No nearby
    // fallback or implicit history/read operation on an unavailable quote.
    if(!await reload(v,t,id,false,false,false,true)&&active(v,t)){t.reviewingJump=previous;paintHeading(v);}
  }catch(err){if(!current())return;handleError(err);if(current())toast('Could not verify the original message. Current messages kept.','error');}
  finally{clearTimeout(op.timer);if(v.quoteOpenOp===op)v.quoteOpenOp=null;}
}

function pendingExpired(ticket) {
  return Boolean(ticket?.uncertain&&!ticket.saving&&Date.now()-ticket.created>=SEND_RETRY_MAX_AGE);
}
function paintComposer(v,t) {
  if (!active(v,t)) return;
  if(v.voicePreview&&(!canAttach(v,t)||v.voicePreview.thread!==t||v.voicePreview.file!==draft(v,t).file))clearVoicePreview(v);
  if(v.picturePreview&&!currentDraftPicture(v,v.picturePreview))clearDraftPicture(v);
  if(v.picturePrep&&!currentPicturePrep(v,v.picturePrep))clearPicturePrep(v);
  if(v.fileCatalog&&!currentFileCatalog(v,v.fileCatalog))clearFileCatalog(v);
  if(v.batchReview&&!currentBatchReview(v,v.batchReview))clearBatchReview(v);
  if(v.voice&&(!canAttach(v,t)||app.state?.voice_notes_available!==true))cancelVoice(v);
  const d=draft(v,t);
  const composer=v.root.querySelector('#moot-compose');
  const input=composer.elements.text;
  const send=v.root.querySelector('#moot-send');
  paintWorkActions(v,t);
  applyDraftConfirmation(v,t,d);
  saveDraftRecovery(v);
  syncDraftControl(v,t,d,composer);
  input.setAttribute('aria-label',t.peer ? 'Direct message to '+threadTitle(t):'Message for everyone in '+threadTitle(t));
  const offline = navigator.onLine===false;
  const expired=pendingExpired(d.pending);
  const allowedToPost=!isGroup(t.id)||groupFor(v,t.id)?.can_post===true;
  const ownBlock=directBlocked(v,t);
  const fileCapability=app.state?.chat_attachments_available===true;
  input.disabled=!allowedToPost;
  input.placeholder=allowedToPost?(d.file?'Caption…':'Message…'):groupFor(v,t.id)?.archived?'This conversation is read-only':'Only the channel creator can post';
  const locked=!allowedToPost||(ownBlock&&!d.pending?.uncertain)||offline || !t.ready || t.revoked || Boolean(t.peer&&!member(t.peer)) || Boolean(d.pending?.saving||d.pending?.checking) ||
    v.composition?.draft===d || expired;
  const recording=Boolean(v.voice);
  const voiceFeature=fileCapability&&app.state?.voice_notes_available===true;
  const canRecord=voiceFeature&&voiceRecorderSupported();
  const mic=v.root.querySelector('#moot-record-voice');
  const wantsMic=voiceFeature&&allowedToPost&&!ownBlock&&!d.text.trim()&&!d.file&&!d.pending&&!d.batch&&!recording;
  mic.hidden=!wantsMic;mic.disabled=locked;mic.setAttribute('aria-label',canRecord?'Record voice message':'Voice recording unavailable');mic.title=canRecord?'Record a voice message':'Voice recording unavailable in this browser';
  send.hidden=wantsMic;send.disabled=locked||recording||v.recovery?.unsafe===true||Boolean((d.pending?.file||d.file)&&!fileCapability)||Boolean(d.reply&&!d.pending&&d.replyReview?.phase!=='present');
  input.disabled=!allowedToPost||recording;
  const recorder=v.root.querySelector('#moot-voice-recording');
  recorder.hidden=!recording;
  if(recording){
    const op=v.voice;
    recorder.querySelector('#moot-voice-state').textContent=op.phase==='requesting'?'Waiting for microphone…':op.phase==='stopping'?'Preparing voice note…':'Recording';
    recorder.querySelector('#moot-stop-voice').disabled=op.phase!=='recording';
    paintVoiceTimer(v,op);
  }
  const retrying=Boolean(d.pending?.uncertain&&!expired);
  send.setAttribute('aria-label',retrying?'Retry same send':'Send');
  send.title=retrying?'Retry same send':'Send';
  const sendMarkup=retrying?'Retry same send':sendIcon;
  if(send._mootIcon!==sendMarkup){send.innerHTML=sendMarkup;send._mootIcon=sendMarkup;}
  send.classList.toggle('moot-retry-send',retrying);
  const attachment=v.root.querySelector('#moot-compose-attachment');
  if(attachment){attachment.hidden=!allowedToPost||!fileCapability||ownBlock;attachment.disabled=locked||recording||Boolean(d.pending)||Boolean(d.file?.voice_note)||Boolean(d.batch);}
  const fileDraft=v.root.querySelector('#moot-file-draft');
  const fileMarkup=d.file?`<span class="moot-file-icon">${d.file.voice_note?micIcon:chatFileIcon}</span><span class="moot-file-info"><strong dir="auto">${d.file.voice_note?'Voice message':esc(d.file.name)}</strong><small>${d.file.voice_note?voiceDuration(d.file.voice_note.duration_ms)+' · ':''}${chatFileSize(d.file.size)} · Send to this chat</small></span>${d.file.voice_note?button('listen-voice-draft','▶','aria-label="Listen to unsent voice message"'+(d.pending?' disabled':'')):''}${!d.file.voice_note&&draftImageType(d.file)?button('preview-draft-picture','Preview','class="moot-draft-picture-button" aria-label="Preview unsent picture"'+(locked||d.pending?' disabled':'')):''}${button('remove-chat-file',closeIcon,'aria-label="Remove attachment"'+(d.pending?' disabled':''))}`:'';
  if(fileDraft._mootMarkup!==fileMarkup){fileDraft.innerHTML=fileMarkup;fileDraft._mootMarkup=fileMarkup;}
  fileDraft.hidden=!d.file;
  const batchDraft=v.root.querySelector('#moot-batch-draft');
  batchDraft.hidden=!d.batch;
  if(d.batch){
    const n=d.batch.items.filter(i=>i.status==='confirmed').length,unknown=d.batch.items.some(i=>i.status==='unknown');
    v.root.querySelector('#moot-batch-summary').textContent=n+' of '+d.batch.items.length+' files confirmed'+(unknown?' · unconfirmed delivery':'');
    v.root.querySelector('#moot-batch-review').disabled=locked||recording||Boolean(d.pending);
  }
  const mention=v.root.querySelector('#moot-compose-mention');
  mention.hidden=Boolean(t.peer)||!allowedToPost;mention.disabled=recording||offline||t.revoked||!t.ready||Boolean(d.pending)||v.composition?.draft===d;
  paintMention(v,t,d,input);
  const tags=v.root.querySelector('#moot-draft-tags'),tagText=mentionSummary(v,t,d.text);tags.hidden=!tagText;tags.textContent=tagText;
  const emoji=v.root.querySelector('#moot-compose-emoji');
  if(emoji){emoji.hidden=!allowedToPost;emoji.disabled=!allowedToPost||recording||Boolean(t.revoked||v.composition?.draft===d);}
  const retry=v.root.querySelector('#moot-retry-history');
  retry.hidden=t.ready||!t.historyError;
  retry.disabled=(offline&&!canTryLocalHistory())||Boolean(v.request);
  const receiptCheck=v.root.querySelector('#moot-check-send-receipt');
  receiptCheck.hidden=!d.pending?.uncertain||Boolean(d.pending?.saving);receiptCheck.disabled=offline||Boolean(d.pending?.checking);
  const check=v.root.querySelector('#moot-check-send-history');
  check.hidden=!expired;
  check.disabled=offline||Boolean(d.pending?.checking);
  const discard=v.root.querySelector('#moot-discard-pending-send');discard.hidden=!expired;discard.disabled=Boolean(d.pending?.checking);
  const reply=v.root.querySelector('#moot-reply');
  const review=d.replyReview,phase=review?.phase||'checking',parent=phase==='present'?review.source:null;
  const label=phase==='deleted'?'Original message deleted':phase==='unverified'?'Original message not verified':phase==='checking'?'Checking original message…':parent?.author||'Original message';
  const detail=parent?replyExcerpt(v,t,parent):phase==='deleted'?'Cancel the reply to send without quoting.':phase==='unverified'?'Check the original or cancel the reply. Your draft is kept.':'Your draft stays here.';
  const pendingNote=d.pending?.uncertain&&phase!=='present'?' Retry checks the same previous attempt, not a new reply.':'';
  const html=d.reply?`<span class="moot-reply-quote${parent?'':' moot-reply-warning'}"><strong dir="auto">${esc(label)}</strong><small dir="auto">${esc(detail+pendingNote)}</small></span>${phase==='unverified'?button('check-reply-source','Check','class="moot-check-reply" aria-label="Check original message"'):''}${button('cancel-reply',closeIcon,'aria-label="Cancel reply"')}`:'';
  if (reply._mootMarkup!==html) { reply.innerHTML=html; reply._mootMarkup=html; }
  reply.hidden=!d.reply;
  v.root.querySelector('#moot-copy-draft').hidden=!(offline && d.text);
  const pending=d.pending,possiblySaved=Boolean(pending?.uncertain||pending?.saving&&pending.dispatched);
  let text=offline?
    (possiblySaved?(expired?'Offline. The earlier send may be saved and is too old to retry. Reconnect to check status.':'Offline. Earlier send not confirmed; it may already be saved. Reconnect to check status. Current draft stays here.'):
      pending?.saving?'Offline while preparing attachment. No new upload started; draft kept.':
      (canTryLocalHistory()&&t.historyError?t.historyError+' ':'Offline. ')+'Your draft is not queued. Reconnect and tap Send.'):
    pending?.checking?'Checking earlier send on the server…':
    expired?(pending.receiptChecked?d.status:pending.checked?'Recent history opened. The earlier send may already be saved. Check send status or discard the pending attempt.':
      'The earlier send may be saved and is too old to retry. Check send status or history; your draft stays here.'):
    t.historyError||d.status||t.status||'';
  const status=v.root.querySelector('#moot-thread-status');
  if(ownBlock&&!offline&&!expired&&!pending?.saving&&!pending?.checking)text=/^(Earlier send|No confirmed receipt|Could not verify the earlier send)/.test(d.status||'')?d.status+' New DMs remain blocked.':'You blocked new direct messages. Your draft stays here.'+(pending?.uncertain?' Earlier send may already be saved; check send status.':'');
  if(v.recovery?.unsafe)text='Could not safely clear saved drafts. Turn off draft recovery or clear this tab’s browser data before sending.';
  status.textContent=text;status.dataset.confirmed=String(text==='Saved on server');
}
const PAGE_SIZE=50, WINDOW_LIMIT=150;
const pinnedDirectSummary=(v,id)=>v.personalPins?.items.find(x=>x.kind==='dm'&&x.id===id);
const summaryFor=(v,t)=>isGroup(t.id)?groupFor(v,t.id):t.peer?v.directory.find(x=>x.id===t.id)||pinnedDirectSummary(v,t.id)||t.directorySummary:v.room;
function firstUnread(v,t){
  const fromServer=summaryFor(v,t)?.first_unread_id;
  const afterAck=t.readNext;
  // A summary which started before our ack may finish after it.
  if(Number.isSafeInteger(fromServer)&&fromServer>(t.ack||0))return fromServer;
  return Number.isSafeInteger(afterAck)&&afterAck>(t.ack||0)?afterAck:null;
}
function paintHistoryControls(v,t){
  const forward=v.root.querySelector('#moot-history-forward');
  const resume=v.root.querySelector('#moot-resume-unread');
  forward.hidden=!(navigator.onLine!==false&&t?.ready&&t.newer&&Number.isSafeInteger(t.coveredThrough));
  const first=t&&firstUnread(v,t);
  resume.hidden=!(navigator.onLine!==false&&t?.ready&&first&&(first<(t.messages[0]?.id??Infinity)||t.reviewingJump));
}
function rememberScroll(v,t) {
  if(!active(v,t)) return;
  const log=v.root.querySelector('.moot-log');
  const top=log.getBoundingClientRect().top;
  const anchors=[];
  for(const el of log.querySelectorAll('[data-msg-id]')){
    const r=el.getBoundingClientRect();
    if(r.bottom>top)anchors.push({id:el.dataset.msgId,offset:r.top-top});
    if(anchors.length===4)break;
  }
  t.scroll={bottom:log.scrollHeight-log.scrollTop-log.clientHeight<72,id:anchors[0]?.id,
    offset:anchors[0]?.offset||0,anchors};
  paintHistoryControls(v,t);
  const jump=v.root.querySelector('#moot-jump');
  jump.hidden=!(navigator.onLine!==false&&(t.newer||!t.scroll.bottom&&t.newCount));
  jump.textContent=t.newCount ? t.newCount+' new messages ↓':'Jump to latest';
}
function markJumpHighlight(v,t,id){
  if(!Number.isSafeInteger(id)||!t.messages.some(m=>m.id===id&&m.conversation===t.id&&!m.deleted_at))return;
  const cue={id,until:performance.now()+2600};t.jumpHighlight=cue;
  setTimeout(()=>{if(t.jumpHighlight!==cue)return;t.jumpHighlight=null;if(active(v,t))v.root.querySelector('.moot-log .msg--jump-highlight')?.classList.remove('msg--jump-highlight');},2600);
}
function paintLog(v,t,{jump='preserve',id}={}) {
  if (!active(v,t)) return;
  if(!t.peer)v.taskLinkStamp=linkedTaskStamp();
  // Use the same exact authenticated contact roster for header and message
  // identity. A stale room snapshot must not label a valid new contact unknown.
  const displayState=v.roster?{...app.state,room:{...app.state.room,members:[...v.roster.values()]}}:app.state;
  const log=v.root.querySelector('.moot-log');
  const body=log.querySelector('.moot-log-records');
  const old = t.scroll;
  const wanted=[];
  const focused=document.activeElement;
  const focusedKey=focused?.closest('[data-msg-id]')?.dataset.key;
  const previous = new Map([...body.children].map(node=>[node.dataset.key,node]));
  const push=(k,markup)=>{
    const oldNode=previous.get(k);
    if(oldNode?._mootMarkup===markup) wanted.push(oldNode);
    else {
      const template=document.createElement('template'); template.innerHTML=markup;
      const node=template.content.firstElementChild;
      node.dataset.key=k; node._mootMarkup=markup;
      if(oldNode) {
        const priorMenus=[...oldNode.querySelectorAll('details')];
        [...node.querySelectorAll('details')].forEach((menu,i)=>{menu.open=Boolean(priorMenus[i]?.open);});
      }
      wanted.push(node);
    }
  };
  const mentionContacts=mentionDisplayContacts(v,t);
  let day='', previousMessage=null, cutoffShown=false;
  for (const m of t.messages) {
    if(m.earlier_history===true && !cutoffShown){
      push('earlier-history','<p class="moot-day">Earlier history · read status unavailable</p>');
      cutoffShown=true;
    }
    const key=dayKey(m.created_at);
    if (key!==day) { day=key; previousMessage=null; push('day:'+key,`<p class="moot-day" title="${esc(fmtDateLong(m.created_at))}">${key===dayKey(new Date(Date.now()+app.clockOffset))?'Today':esc(fmtDateLong(m.created_at))}</p>`); }
    if (m.id===t.firstUnread) { previousMessage=null; push('unread:'+m.id,'<p class="moot-day moot-divider">New messages</p>'); }
    const previousGap=previousMessage ? Date.parse(m.created_at)-Date.parse(previousMessage.created_at) : Infinity;
    const grouped=m.author_id && previousMessage?.author_id===m.author_id && previousGap>=0 && previousGap<=300000 &&
      ['chat','message','dm','reply',''].includes(m.kind||'') && ['chat','message','dm','reply',''].includes(previousMessage.kind||'');
    const html=renderMessage(displayState,m,{nowMs:Date.now(),thread:t.id==='room'?'room':'dm',allowTaskSource:t.id==='room',allowReply:!isGroup(t.id)||groupFor(v,t.id)?.can_post===true,allowEdit:!isGroup(t.id)||groupFor(v,t.id)?.can_post===true,allowForward:!isGroup(t.id),allowPrivateReply:Boolean(privateReplyTarget(v,t,m)),canModerate:!isGroup(t.id)?undefined:groupFor(v,t.id)?.can_manage===true,bubble:true,direct:Boolean(t.peer),parents:t.messages,readOnly:navigator.onLine===false,voteStatus:v.pollActions.get(m.id)?.conversation===t.id?v.pollActions.get(m.id):null,reactionStatus:v.reactionActions.get(m.id)?.conversation===t.id?v.reactionActions.get(m.id):null,personalSavedAvailable:v.savedAvailable,personalSaved:savedMarked(v,t.id,m.id),personalSaveBusy:v.savedWrite?.id===m.id,mentionContacts,replySourceState:v.deletedKnown.get(m.reply_to)===t.id?'deleted':null,batchForwardAvailable:v.batchForwardAvailable,fileForwardAvailable:v.fileForwardAvailable,directBlockAvailable:Boolean(t.peer&&v.directBlocksAvailable),reportAvailable:Boolean(v.reportsAvailable&&app.state.viewer.role==='guest'&&m.author_id&&m.author_id!==v.identity.viewer&&member(m.author_id)&&['chat','dm','reply','message','forward','attachment'].includes(m.kind)),batchForwardPending:Boolean(v.batchForwardPending)});
    push('message:'+m.id,grouped ? html.replace('class="msg','class="msg moot-grouped') : html);
    previousMessage=m;
  }
  if (!t.messages.length) push('empty','<p class="moot-empty">'+esc(t.ready ? (t.peer?'No direct messages yet.':'No room messages yet.') : 'Loading messages…')+'</p>');
  if(v.fileRead?.thread===t&&!exactFileInThread(v,t,v.fileRead.id,v.fileRead.meta))clearFileRead(v);
  const wantedSet=new Set(wanted);
  for (const node of [...body.children]) if(!wantedSet.has(node)) node.remove();
  for(let i=0;i<wanted.length;i++) if(body.children[i]!==wanted[i]) body.insertBefore(wanted[i],body.children[i]||null);
  const cue=t.jumpHighlight;
  for(const node of body.children)node.classList.toggle('msg--jump-highlight',Boolean(cue&&cue.until>performance.now()&&node.dataset.msgId===String(cue.id)));
  if(focusedKey&&!focused.isConnected&&!app.modal) {
    const row=wanted.find(n=>n.dataset.key===focusedKey);
    const candidate=[...(row?.querySelectorAll('button,summary')||[])].find(node=>
      focused.tagName===node.tagName && focused.dataset.action===node.dataset.action &&
      focused.dataset.chatAction===node.dataset.chatAction && focused.dataset.emoji===node.dataset.emoji &&
      focused.dataset.option===node.dataset.option && focused.dataset.mentionId===node.dataset.mentionId &&
      (node.tagName!=='SUMMARY'||node.parentElement.className===focused.parentElement?.className));
    (candidate||row?.querySelector('.moot-message-menu summary')||log).focus({preventScroll:true});
  }
  invalidateMentionDetails(v);
  v.root.querySelector('#moot-history-older').hidden=navigator.onLine===false||!t.older;
  const offsets=id==null?(old?.anchors?.length?old.anchors:[old]):[{id,offset:14}];
  let row,offset=0;
  for(const anchor of offsets){
    if(anchor?.id==null)continue;
    row=wanted.find(node=>node.dataset.msgId===String(anchor.id));
    if(row){offset=anchor.offset||0;break;}
  }
  if (!row && jump==='forward' && old?.id!=null) {
    row=wanted.find(node=>node.dataset.msgId&&Number(node.dataset.msgId)>Number(old.id));
  }
  if (jump==='latest'||(!old&&jump==='restore'&&!row)||old?.bottom&&jump==='preserve'&&!t.newer) {
    log.scrollTop=log.scrollHeight;
  } else if (row) {
    log.scrollTop += row.getBoundingClientRect().top-log.getBoundingClientRect().top-offset;
    if(id && !t.meetingReplyLoading) { row.tabIndex=-1; row.focus({preventScroll:true}); }
  }
  rememberScroll(v,t);
  scheduleRead(v,t);
}
function parsePage(t,r) {
  if(r.conversation!==t.id||!Array.isArray(r.messages)||r.messages.some(m=>m.conversation!==t.id||!Number.isSafeInteger(m.id))) throw new Error('Unverified conversation history.');
  if(r.personal_saved_available!==undefined){
    if(typeof r.personal_saved_available!=='boolean'||r.messages.some(m=>typeof m.saved_by_me!=='boolean'))throw new Error('Unverified saved message state.');
    const v=view;if(active(v,t)&&r._savedRevision===v.savedRevision){v.savedAvailable=r.personal_saved_available&&!app.demo;for(const m of r.messages){if(m.saved_by_me&&!m.deleted_at)v.savedKnown.set(m.id,{conversation:t.id,saved:true});else v.savedKnown.delete(m.id);}}
  }
  return r.messages.filter(m=>!m.deleted_at&&view.deletedKnown.get(m.id)!==t.id).sort((a,b)=>a.id-b.id);
}
function merge(t,msgs) {
  const rows=new Map(t.messages.map(m=>[m.id,m]));
  for(const m of msgs) if(m.deleted_at||view.deletedKnown.get(m.id)===t.id) rows.delete(m.id); else rows.set(m.id,m);
  t.messages=[...rows.values()].sort((a,b)=>a.id-b.id);
}
async function select(v,id,peer,moveFocus=true,fromHistory=false,userInitiated=false,restorePrivate=null,searchReturn=null) {
  if(!visible(v) || (peer ? !member(peer)||peer===v.identity.viewer||id!==chatId(v.identity.viewer,peer) : id!=='room'&&!groupFor(v,id))) return;
  if(userInitiated&&navigator.onLine===false&&v.selected?.id===id&&(v.request||v.selected.ready)){
    showSelectedThread(v,v.selected,moveFocus,fromHistory);
    return;
  }
  if(v.selected) rememberScroll(v,v.selected);
  cancelVoice(v); clearFileRead(v);stopReplyReview(v);stopQuoteOpen(v);
  v.reads?.abort(); v.request?.abort(); v.search?.abort();
  // A new selection owns its initial load. The aborted request's finally
  // may run later and must neither block nor clear that new controller.
  v.request=null;
  v.pollActions.clear();v.reactionActions.clear();
  const old=v.selected;
  cancelInitialHistoryRetry(old);
  const t={id,peer, details:false, title:peer?member(peer).name:groupFor(v,id)?.title||'', ready:false,messages:[],firstUnread:summaryFor(v,{id,peer})?.first_unread_id,directorySummary:peer?summaryFor(v,{id,peer}):null,
    older:false,newer:false,newCount:0,status:'',seen:new Set(),coveredThrough:null,
    scroll:restorePrivate?.scroll||(old?.id===id?old.scroll:v.positions?.get(id)||null)};
  if(searchReturn){t.returnGlobalSearch=searchReturn;t.initialSearchId=searchReturn.id;t.reviewingJump=true;t.scroll=null;}
  if(restorePrivate){t.privateReturnPosition=restorePrivate;t.reviewingJump=Boolean(restorePrivate.reviewingJump||!restorePrivate.scroll?.bottom);}
  if(old?.scroll) { v.positions ||= new Map(); v.positions.set(old.id,old.scroll); }
  v.selected=t;
  if(id!=='room') v.meetingReplyReturn=null;
  const panel=v.root.querySelector('#moot-thread-detail');
  panel.hidden=true; panel.replaceChildren();
  v.root.querySelector('#moot-thread-info').setAttribute('aria-expanded','false');
  delete v.root.querySelector('.moot-chat').dataset.details;
  showSelectedThread(v,t,moveFocus,fromHistory);
  await retryInitialHistory(v,t,{userInitiated});
}
function showSelectedThread(v,t,moveFocus,fromHistory){
  if(moveFocus&&isSmall()&&!fromHistory){
    const current=mobileBase(), thread={id:t.id,peer:t.peer};
    if(current.kind==='thread'||current.kind==='meeting') current.thread=thread;
    else writeMobileEntry('chat','thread',{replace:current.kind==='picker',thread});
  }
  v.mobileOpen=moveFocus||v.mobileOpen;
  paintList(v); paintSelection(v);
  if(t.peer&&v.directBlocksAvailable)void refreshDirectBlock(v,t);
  if(moveFocus) v.root.querySelector('#moot-thread-title').focus({preventScroll:true});
}
function cancelInitialHistoryRetry(t) {
  if(t?.historyRetryTimer){clearTimeout(t.historyRetryTimer);t.historyRetryTimer=null;}
}
function armInitialHistoryRetry(v,t) {
  cancelInitialHistoryRetry(t);
  if(!active(v,t)||navigator.onLine===false||t.ready||!t.historyRetryAt)return;
  const delay=Math.max(0,t.historyRetryAt-Date.now());
  t.historyRetryTimer=setTimeout(()=>{
    t.historyRetryTimer=null;
    void retryInitialHistory(v,t);
  },delay);
}
function retryInitialHistory(v,t,{manual=false,reconnect=false,userInitiated=false}={}) {
  if(!active(v,t)||t.ready||v.request||
      (navigator.onLine===false&&!(userInitiated&&canTryLocalHistory())))return;
  if(manual||reconnect){
    t.historyFailures=0;
    t.historyRetryAt=0;
    cancelInitialHistoryRetry(t);
  } else if(t.historyFailures){
    if(!t.historyRetryAt)return;
    if(Date.now()<t.historyRetryAt){armInitialHistoryRetry(v,t);return;}
  }
  const restored=t.privateReturnPosition;
  const anchor=t.initialSearchId||(restored?Number(restored.scroll?.id)||null:t.firstUnread||null);
  return reload(v,t,t.initialAnchorUnavailable?null:anchor,false,false,false,false,userInitiated);
}
function historyPage(t,controller,query='',limit=PAGE_SIZE){
  const revision=view.savedRevision;
  return api('/messages?conversation='+encodeURIComponent(t.id)+'&limit='+limit+'&saved=1'+query,{signal:controller.signal,rejectRedirect:navigator.onLine===false}).then(r=>{r._savedRevision=revision;return r;});
}
// Refresh exactly the loaded, visible neighborhood. A latest page cannot
// establish that an older missing ID was deleted, especially across DM/room gaps.
async function reconcileVisible(v,t,controller){
  rememberScroll(v,t);
  const anchor=t.scroll?.id;
  const idx=Math.max(0,t.messages.findIndex(m=>String(m.id)===String(anchor)));
  const log=v.root.querySelector('.moot-log');
  const bottom=log.getBoundingClientRect().bottom;
  const displayed=[...log.querySelectorAll('[data-msg-id]')].filter(el=>el.getBoundingClientRect().top<bottom);
  const tail=t.messages.findIndex(m=>String(m.id)===String(displayed.at(-1)?.dataset.msgId));
  const start=Math.max(0,idx-4);
  // Allow one extra result to detect a filled response, without risking
  // interpreting a server page cap as evidence of deleted visible rows.
  const local=t.messages.slice(start,Math.min(start+PAGE_SIZE-1,Math.max(idx+1,tail+5)));
  const limit=PAGE_SIZE;
  if(local.length){
    const min=local[0].id,max=local.at(-1).id;
    // Inclusive loaded interval expressed through the server's exclusive
    // bounds. These are boundaries, not guesses of adjacent message IDs.
    if(Number.isSafeInteger(max+1)){
      const r=await historyPage(t,controller,'&after='+(min-1)+'&before='+(max+1),limit);
      if(!active(v,t)||controller.signal.aborted)return;
      const msgs=parsePage(t,r);
      if(msgs.length<limit&&msgs.every(m=>m.id>=min&&m.id<=max)){
        rememberScroll(v,t);
        const present=new Set(msgs.map(m=>m.id));
        const d=draft(v,t);
        if(d.reply&&d.reply>=min&&d.reply<=max&&!present.has(d.reply)&&d.replyReview?.phase==='present'){
          // Verified visible interval lost its source. That is not itself a
          // tombstone, but stop showing a current excerpt until exact GET.
          d.replyReview={id:d.reply,phase:'checking',source:null,checked:0};paintComposer(v,t);
          if(v.replyReviewOp?.id!==d.reply)void checkReplySource(v,t,{force:true});
        }
        for(const [id,entry] of v.voicePositions)if(entry.conversation===t.id&&id>=min&&id<=max&&!present.has(id))v.voicePositions.delete(id);
        t.messages=t.messages.filter(m=>m.id<min||m.id>max);
        merge(t,msgs);
        paintLog(v,t,{jump:'forward'});
      }
    }
  }
  if(!active(v,t)||controller.signal.aborted)return;
  const cursor=t.coveredThrough;
  if(t.newer||t.reviewingJump||!Number.isSafeInteger(cursor))return;
  const r=await historyPage(t,controller,'&after='+cursor);
  if(!active(v,t)||controller.signal.aborted)return;
  const msgs=parsePage(t,r);
  if(msgs.some(m=>m.id<=cursor))throw new Error('Unverified forward history.');
  rememberScroll(v,t);
  // A foreground reader stays anchored while looking up-thread. A clipped
  // backlog requires an explicit page advance rather than an implicit jump.
  if(!t.scroll?.bottom && t.messages.length+msgs.length>WINDOW_LIMIT){
    t.newer=true;
    rememberScroll(v,t);
    return;
  }
  const wasBottom=t.scroll?.bottom;
  const seen=new Set(t.messages.map(m=>m.id));
  merge(t,msgs);
  if(t.messages.length>WINDOW_LIMIT){t.messages=t.messages.slice(-WINDOW_LIMIT);t.older=true;}
  t.coveredThrough=msgs.at(-1)?.id??cursor;
  t.newer=Boolean(r.has_newer);
  if(!wasBottom)t.newCount+=msgs.filter(m=>!seen.has(m.id)).length;
  if(msgs.length)paintLog(v,t,{jump:wasBottom&&!t.newer?'latest':'forward'});
  else rememberScroll(v,t);
}
async function reload(v,t,around=null,older=false,reconcile=false,forward=false,quote=false,userInitiated=false,highlightJump=false) {
  if((navigator.onLine===false&&!(userInitiated&&canTryLocalHistory()))||!active(v,t) || (reconcile && v.request) || (forward && v.request?.forward)) return;
  const highlightRequested=Boolean(around&&(highlightJump||quote||t.initialSearchId===around));if(highlightRequested){t.jumpHighlight=null;v.root.querySelector('.moot-log .msg--jump-highlight')?.classList.remove('msg--jump-highlight');}
  v.request?.abort();
  const controller=new AbortController();
  controller.forward=forward;controller.reconcile=reconcile;
  v.request=controller;
  if(!t.ready)paintComposer(v,t);
  try {
    if(reconcile&&t.ready&&t.messages.length){
      await reconcileVisible(v,t,controller);
      return;
    }
    const before=older?t.messages[0]?.id:null;
    const after=forward?t.coveredThrough:null;
    const q=around?'&around='+Number(around):before?'&before='+before:Number.isSafeInteger(after)?'&after='+after:'';
    const r=await historyPage(t,controller,q);
    if(!active(v,t)||controller.signal.aborted) return;
    const msgs=parsePage(t,r);
    if(quote&&around&&!msgs.some(message=>message.id===around)){t.status='Original message is no longer available. Current messages kept.';paintComposer(v,t);return false;}
    if(Number.isSafeInteger(t.initialSearchId)&&t.initialSearchId===around){
      if(!msgs.some(m=>m.id===around)){
        t.historyError=t.returnGlobalSearch?.kind==='saved'?'Saved message is no longer available. Back to saved messages to check again.':t.returnFiles?.kind==='links'?'Link message is no longer available. Back to links to check again.':'Search result is no longer available. Back to search to check again.';
        t.historyFailures=1;t.historyRetryAt=0;cancelInitialHistoryRetry(t);paintComposer(v,t);return;
      }
      t.initialSearchId=null;
    }
    const privatePosition=t.privateReturnPosition;
    if(!privatePosition)rememberScroll(v,t);
    if(older){
      merge(t,msgs);
      if(t.messages.length>WINDOW_LIMIT){
        t.messages=t.messages.slice(0,WINDOW_LIMIT);
        t.coveredThrough=Math.min(t.coveredThrough??Infinity,t.messages.at(-1).id);
        t.newer=true;
      }
      t.older=Boolean(r.has_older);
    }else if(forward){
      if(!Number.isSafeInteger(after)||msgs.some(m=>m.id<=after))throw new Error('Unverified forward history.');
      merge(t,msgs);
      if(t.messages.length>WINDOW_LIMIT){t.messages=t.messages.slice(-WINDOW_LIMIT);t.older=true;}
      t.coveredThrough=msgs.at(-1)?.id??after;
      t.newer=Boolean(r.has_newer);
      t.newCount=0;
    }else{
      t.messages=msgs;
      t.seen.clear();
      t.coveredThrough=msgs.at(-1)?.id??null;
      t.newer=Boolean(r.has_newer);
      t.older=Boolean(r.has_older);
      t.newCount=0;
    }
    t.ready=true;
    t.historyError='';
    t.historyFailures=0;
    t.historyRetryAt=0;
    cancelInitialHistoryRetry(t);
    t.status='';
    paintComposer(v,t);
    if(draft(v,t).reply&&draft(v,t).replyReview?.phase!=='deleted')void checkReplySource(v,t);
    let focusId=around;
    if(privatePosition){
      t.privateReturnPosition=null;t.scroll=privatePosition.scroll;focusId=null;
      if(t.scroll?.id&&!msgs.some(m=>String(m.id)===String(t.scroll.id))){
        focusId=msgs.find(m=>m.id>Number(t.scroll.id))?.id??msgs.at(-1)?.id??null;
        if(focusId)toast('Earlier reading position unavailable. Showing nearby messages.');
      }
    }
    if(highlightRequested&&focusId===around&&msgs.some(m=>m.id===around&&m.conversation===t.id&&!m.deleted_at))markJumpHighlight(v,t,around);
    paintLog(v,t,{jump:older?'older':forward?'forward':(around||t.scroll?'restore':'latest'),id:focusId});
    return true;
  } catch(e) {
    if(!active(v,t)||controller.signal.aborted)return;
    handleError(e);
    if(!active(v,t))return;
    if(Number.isSafeInteger(t.initialSearchId)&&t.initialSearchId===around&&[403,404].includes(e.status)){
      if(isGroup(t.id)){closeRevokedGroup(v,t);return;}
      t.historyError=t.returnGlobalSearch?.kind==='saved'?'Saved message is no longer available. Back to saved messages to check again.':t.returnFiles?.kind==='links'?'Link message is no longer available. Back to links to check again.':'Search result is no longer available. Back to search to check again.';
      t.historyFailures=1;t.historyRetryAt=0;cancelInitialHistoryRetry(t);paintComposer(v,t);return;
    }
    if(around&&e.status===404&&!t.ready){
      t.initialAnchorUnavailable=true;
      if(navigator.onLine!==false){
        v.request=null;
        void retryInitialHistory(v,t,{manual:true});return;
      }
    }
    if(isGroup(t.id)&&[403,404].includes(e.status)){closeRevokedGroup(v,t);return;}
    if(!t.ready){
      t.historyError='Messages could not load. Retry history when ready.';
      t.historyFailures=(t.historyFailures||0)+1;
      const delay=HISTORY_RETRY_DELAYS[t.historyFailures-1];
      t.historyRetryAt=delay?Date.now()+delay:0;
      armInitialHistoryRetry(v,t);
    }else t.status=e.status===404?'Original message unavailable.':'Could not refresh messages. Try again.';
  } finally {
    if(v.request===controller){v.request=null;if(active(v,t))paintComposer(v,t);}
  }
}
function scheduleRead(v,t){
  if(v.readFrame)cancelAnimationFrame(v.readFrame);
  v.readFrame=requestAnimationFrame(async()=>{
    if(navigator.onLine===false||!active(v,t)||!t.ready||t.reviewingJump||app.modal||!document.hasFocus()||t.details&&matchMedia('(min-width:900px) and (max-width:1199px)').matches)return;
    const first=firstUnread(v,t);
    if(!first||!Number.isSafeInteger(t.coveredThrough))return;
    const log=v.root.querySelector('.moot-log');
    const viewport=log.getBoundingClientRect();
    const available=new Set(t.messages.map(m=>m.id));
    for(const id of t.seen)if(!available.has(id))t.seen.delete(id);
    for(const el of log.querySelectorAll('[data-msg-id]')){
      const id=Number(el.dataset.msgId);
      if(id<first||id>t.coveredThrough)continue;
      const bounds=el.getBoundingClientRect();
      const visibleHeight=Math.min(viewport.bottom,bounds.bottom)-Math.max(viewport.top,bounds.top);
      if(visibleHeight>=Math.min(24,bounds.height) && bounds.height>0)t.seen.add(id);
    }
    if(t.reading)return;
    const start=t.messages.findIndex(m=>m.id===first);
    if(start<0)return; // An explicit latest jump did not read the skipped pages.
    let through=0;
    for(const m of t.messages.slice(start)){
      if(m.id>t.coveredThrough)break;
      if(m.author_id===v.identity.viewer)continue;
      if(!t.seen.has(m.id))break;
      through=m.id;
    }
    if(through<=(t.ack||0))return;
    t.reading=true;
    const controller=new AbortController();v.reads=controller;
    let accepted=false;
    try{
      const r=await api('/conversations/read',{method:'POST',body:{conversation:t.id,through_id:through},signal:controller.signal});
      if(!active(v,t)||controller.signal.aborted||r.conversation!==t.id||!Number.isSafeInteger(r.through_id)||r.through_id<through)return;
      t.ack=r.through_id;
      t.readNext=r.first_unread_id;
      const known=summaryFor(v,t),pin=t.peer&&pinnedDirectSummary(v,t.id),unread=Number(r.unread)||0,next=r.first_unread_id||null;
      if(known){known.unread=unread;known.first_unread_id=next;if(t.peer)t.directorySummary=known;}
      // A pinned extra DM can be outside the ordinary page. Keep its own
      // current summary in sync with this actual visible-read receipt too.
      if(pin){pin.unread=unread;pin.first_unread_id=next;v.pinRevision++;}
      accepted=true;
      paintList(v);
      paintHistoryControls(v,t);
    }catch(e){if(active(v,t)&&!controller.signal.aborted)handleError(e);}
    finally{
      t.reading=false;
      if(v.reads===controller)v.reads=null;
      if(accepted) scheduleRead(v,t);
    }
  });
}

const VOICE_TYPE='audio/webm;codecs=opus';
const VOICE_MAX_MS=60000;
function voiceRecorderSupported(){return Boolean(globalThis.isSecureContext&&navigator.mediaDevices?.getUserMedia&&globalThis.MediaRecorder?.isTypeSupported?.(VOICE_TYPE));}
function voiceCurrent(v,op){return v.voice===op&&active(v,op.thread)&&canAttach(v,op.thread)&&app.state?.voice_notes_available===true&&v.drafts.get(op.thread.id)===op.draft&&!op.draft.file&&!op.draft.pending&&!op.session.aborted;}
function stopTracks(stream){for(const track of stream?.getTracks()||[])track.stop();}
function releaseVoice(op){clearInterval(op.timer);clearTimeout(op.stopTimer);op.session.removeEventListener('abort',op.abort);if(op.recorder){op.recorder.ondataavailable=null;op.recorder.onstop=null;op.recorder.onerror=null;if(op.recorder.state!=='inactive')try{op.recorder.stop();}catch{};}stopTracks(op.stream);op.chunks=[];}
function cancelVoice(v,message='Recording discarded because the chat changed.'){
  const op=v.voice;if(!op)return;
  v.voice=null;releaseVoice(op);op.draft.status=message;
}
function paintVoiceTimer(v,op){const el=v.root?.querySelector('#moot-voice-timer');if(el)el.textContent=voiceDuration(op.started?Math.min(VOICE_MAX_MS,performance.now()-op.started):0)+' / 1:00';}
function failVoice(v,op,message){if(v.voice!==op)return;cancelVoice(v,message);if(active(v,op.thread))paintComposer(v,op.thread);}
function stopVoice(v,op){
  if(!voiceCurrent(v,op)||op.phase!=='recording'){failVoice(v,op,'Recording discarded.');return;}
  op.phase='stopping';op.duration=Math.max(1,Math.min(VOICE_MAX_MS,Math.round(performance.now()-op.started)));clearInterval(op.timer);
  try{op.recorder.stop();stopTracks(op.stream);}catch{failVoice(v,op,'Recording could not be saved. Try again.');return;}
  op.stopTimer=setTimeout(()=>failVoice(v,op,'Recording could not be saved. Try again.'),3000);
  paintComposer(v,op.thread);
}
async function startVoice(v,t){
  if(!canAttach(v,t)||app.state?.voice_notes_available!==true||v.voice)return;
  const d=draft(v,t);
  if(!voiceRecorderSupported()){d.status='Voice recording needs HTTPS and WebM/Opus support. You can attach an existing audio file instead.';paintComposer(v,t);return;}
  if(d.file||d.pending||d.batch||v.composition?.draft===d)return;
  const op={thread:t,draft:d,phase:'requesting',session:app.sessionAbort.signal,chunks:[],bytes:0};
  op.abort=()=>cancelVoice(v,'Recording discarded because the session ended.');
  op.session.addEventListener('abort',op.abort,{once:true});v.voice=op;d.status='';paintComposer(v,t);v.root.querySelector('[data-chat-action=cancel-voice]')?.focus({preventScroll:true});
  try{
    const stream=await navigator.mediaDevices.getUserMedia({audio:{channelCount:{ideal:1}},video:false});
    if(!voiceCurrent(v,op)){stopTracks(stream);return;}
    op.stream=stream;
    const rec=new MediaRecorder(stream,{mimeType:VOICE_TYPE,audioBitsPerSecond:32000});op.recorder=rec;
    rec.ondataavailable=e=>{
      if(!voiceCurrent(v,op)){failVoice(v,op,'Recording discarded because access changed.');return;}
      if(!e.data.size)return;
      op.bytes+=e.data.size;
      if(op.bytes>CHAT_FILE_LIMIT){failVoice(v,op,'Voice message exceeded 512 KiB. Try a shorter recording.');return;}
      op.chunks.push(e.data);
    };
    rec.onerror=()=>failVoice(v,op,'Microphone recording failed. Try again.');
    for(const track of stream.getAudioTracks())track.addEventListener('ended',()=>{if(op.phase==='recording')failVoice(v,op,'Microphone disconnected. Recording discarded.');},{once:true});
    rec.onstop=()=>{
      if(!voiceCurrent(v,op)||op.phase!=='stopping'||!op.bytes||op.duration<100){failVoice(v,op,'Recording was too short or unavailable. Try again.');return;}
      const blob=new Blob(op.chunks,{type:VOICE_TYPE});v.voice=null;releaseVoice(op);
      d.file={file:blob,name:'voice-note.webm',size:blob.size,voice_note:{mime_type:VOICE_TYPE,duration_ms:op.duration}};d.revision++;d.syncRevision=null;d.status='Voice message ready. Send or remove it.';paintList(v);paintComposer(v,t);
    };
    rec.start(500);op.started=performance.now();op.phase='recording';
    op.timer=setInterval(()=>{if(!voiceCurrent(v,op)){failVoice(v,op,'Recording discarded because access changed.');return;}paintVoiceTimer(v,op);if(performance.now()-op.started>=59500)stopVoice(v,op);},150);
    paintComposer(v,t);v.root.querySelector('#moot-stop-voice')?.focus({preventScroll:true});
  }catch(e){failVoice(v,op,e.name==='NotAllowedError'?'Microphone permission denied. You can still send messages.':e.name==='NotFoundError'?'No microphone available.':'Voice recording unavailable in this browser.');}
}
function clearVoicePreview(v){const op=v.voicePreview;if(!op)return;v.voicePreview=null;if(app.modal===op.modal)closeModal();else op.dispose();}
async function listenVoiceDraft(v,t){
  if(!canAttach(v,t)||v.voice)return;
  const d=draft(v,t);if(!d.file?.voice_note||d.pending)return;
  clearFileRead(v);
  const op={thread:t,file:d.file,session:app.sessionAbort.signal};
  showDialog('Unsent voice message','<p id="moot-draft-play-status" role="status">Only on this device. Nothing sent.</p><audio id="moot-voice-player" controls preload="none" aria-label="Unsent voice message playback"></audio>');
  op.modal=app.modal;const player=document.getElementById('moot-voice-player'),status=document.getElementById('moot-draft-play-status');
  if(!op.modal||!player||op.session.aborted){if(op.modal)closeModal();return;}
  op.url=URL.createObjectURL(op.file.file);v.voicePreview=op;
  op.abort=()=>clearVoicePreview(v);
  op.dispose=()=>{if(v.voicePreview===op)v.voicePreview=null;op.session.removeEventListener('abort',op.abort);player.pause();player.removeAttribute('src');player.load();if(op.url)URL.revokeObjectURL(op.url);op.url=null;};
  op.modal.dispose=op.dispose;op.session.addEventListener('abort',op.abort,{once:true});player.src=op.url;
  try{await player.play();}catch{if(v.voicePreview===op)status.textContent='Only on this device. Press Play to listen. Nothing sent.';}
}
function playVoice(v,t,id){return downloadChatFile(v,t,id,true);}
function canAttach(v,t){
  return app.state?.chat_attachments_available===true&&active(v,t)&&t.ready&&!t.revoked&&navigator.onLine!==false&&
    (!t.peer||Boolean(member(t.peer)))&&(!isGroup(t.id)||groupFor(v,t.id)?.can_post===true);
}
// Local draft preview is explicit. The original File is never rewritten,
// uploaded or used as an active document. Limit dimensions before decoding.
function draftImageType(file){
  const name=file?.name||'';
  return /\.png$/i.test(name)?'image/png':/\.jpe?g$/i.test(name)?'image/jpeg':null;
}
function currentDraftPicture(v,op){
  return v.picturePreview===op&&app.modal===op.modal&&!op.session.aborted&&canAttach(v,op.thread)&&
    v.drafts.get(op.thread.id)===op.draft&&op.draft.file===op.file&&!op.draft.pending;
}
function clearDraftPicture(v){
  const op=v.picturePreview;if(!op)return;
  if(app.modal===op.modal)closeModal();else op.dispose();
}
async function previewDraftPicture(v,t){
  if(!canAttach(v,t)||v.voice)return;
  const d=draft(v,t),file=d.file,type=draftImageType(file);
  if(!type||d.pending||file.voice_note||file.size<1||file.size>CHAT_FILE_LIMIT)return;
  clearFileRead(v);
  const op={thread:t,draft:d,file,session:app.sessionAbort.signal};
  if(op.session.aborted)return;
  showDialog('Unsent picture','<div class="moot-draft-picture-meta"><strong dir="auto">'+esc(file.name)+'</strong><small>'+chatFileSize(file.size)+' · '+esc(threadTitle(t))+'</small></div><p class="moot-draft-picture-note">Nothing sent. '+(file.preparedCopy?'Prepared copy; original photo metadata was not copied. ':'Original file and metadata stay unchanged. ')+(type==='image/jpeg'?'Recipients can download it.':'Recipients can download it; supported PNGs also have a preview.')+'</p><p id="moot-draft-picture-status" role="status">Opening local picture…</p><div id="moot-draft-picture-content"></div>');
  op.modal=app.modal;
  const host=document.getElementById('moot-draft-picture-content'),status=document.getElementById('moot-draft-picture-status');
  if(!op.modal||!host)return;
  let image=null;
  v.picturePreview=op;
  const current=()=>currentDraftPicture(v,op)&&host.isConnected;
  op.abort=()=>clearDraftPicture(v);
  op.dispose=()=>{
    if(v.picturePreview===op)v.picturePreview=null;
    op.session.removeEventListener('abort',op.abort);
    image?.removeAttribute('src');image=null;host.replaceChildren();
  };
  op.modal.dispose=op.dispose;
  op.session.addEventListener('abort',op.abort,{once:true});
  const fail=()=>{if(current()){image?.removeAttribute('src');image=null;host.replaceChildren();status.textContent='Local picture preview unavailable (static PNG or JPEG up to 2048 × 2048). The original attachment is still selected.';}};
  try {
    const bytes=new Uint8Array(await file.file.arrayBuffer());
    if(!current())return;
    if(bytes.length!==file.size||!boundedDraftImage(bytes,type)){fail();return;}
    let data='';for(let i=0;i<bytes.length;i+=16384)data+=String.fromCharCode(...bytes.subarray(i,i+16384));
    const img=image=document.createElement('img');img.alt='Local preview of '+file.name;
    img.addEventListener('load',()=>{if(current()&&img===image&&img.naturalWidth&&img.naturalHeight)status.textContent='Only on this device';},{once:true});
    img.addEventListener('error',fail,{once:true});
    host.append(img);img.src='data:'+type+';base64,'+btoa(data);
  }catch{fail();}
}
const PICTURE_PREP_MAX=12*1024*1024,PICTURE_PREP_SIDE=4096;
function currentPicturePrep(v,op){
  return v.picturePrep===op&&app.modal===op.modal&&!op.session.aborted&&canAttach(v,op.thread)&&
    v.drafts.get(op.thread.id)===op.draft&&op.draft.file===op.prior&&
    op.draft.revision===op.revision&&!op.draft.pending&&!v.voice;
}
function clearPicturePrep(v){
  const op=v.picturePrep;if(!op)return;
  if(app.modal===op.modal)closeModal();else op.dispose();
}
function offerSmallerPicture(v,t,d,chosen,name){
  const type=draftImageType({name});
  if(!type||chosen.size>PICTURE_PREP_MAX)return;
  clearFileRead(v);
  const op={thread:t,draft:d,prior:d.file,revision:d.revision,session:app.sessionAbort.signal};
  if(op.session.aborted)return;
  showDialog('Smaller picture copy','<div class="moot-draft-picture-meta"><strong dir="auto">'+esc(name)+'</strong><small>'+chatFileSize(chosen.size)+' · '+esc(threadTitle(t))+'</small></div><p class="moot-draft-picture-note">Over 512 KiB. Prepare a smaller '+(type==='image/png'?'PNG':'JPEG')+' copy here. Original file stays unchanged. Nothing sent.</p><p id="moot-smaller-status" role="status"></p><div id="moot-smaller-content"></div><div id="moot-smaller-actions"><button type="button" class="btn btn-primary" id="moot-prepare-copy">Prepare smaller copy</button><button type="button" class="btn btn-primary" id="moot-use-copy" hidden disabled>'+ (op.prior?'Replace with copy':'Use smaller copy')+'</button></div>');
  op.modal=app.modal;if(!op.modal)return;
  const host=document.getElementById('moot-smaller-content'),status=document.getElementById('moot-smaller-status'),prepare=document.getElementById('moot-prepare-copy'),use=document.getElementById('moot-use-copy');
  v.picturePrep=op;
  let source=null,image=null,canvas=null,copy=null;
  const current=()=>currentPicturePrep(v,op)&&host.isConnected;
  op.abort=()=>clearPicturePrep(v);
  op.dispose=()=>{
    if(v.picturePrep===op)v.picturePrep=null;
    op.session.removeEventListener('abort',op.abort);
    source?.removeAttribute('src');image?.removeAttribute('src');source=image=null;host.replaceChildren();
    if(canvas){canvas.width=canvas.height=1;canvas=null;}
    copy=null;
  };
  op.modal.dispose=op.dispose;op.session.addEventListener('abort',op.abort,{once:true});
  const fail=()=>{if(current()){status.textContent='Could not prepare a bounded static PNG or JPEG copy. Your previous draft is unchanged.';prepare.hidden=true;use.hidden=true;use.disabled=true;}};
  const dataUrl=(blob)=>new Promise((resolve,reject)=>{const reader=new FileReader();reader.onload=()=>resolve(reader.result);reader.onerror=reject;reader.readAsDataURL(blob);});
  prepare.addEventListener('click',async()=>{
    if(!current()||prepare.disabled)return;
    prepare.disabled=true;status.textContent='Preparing locally…';
    try{
      const bytes=new Uint8Array(await chosen.arrayBuffer());
      if(!current())return;
      if(bytes.length!==chosen.size||!boundedDraftImage(bytes,type,PICTURE_PREP_SIDE)){fail();return;}
      const url=await dataUrl(new Blob([bytes],{type}));
      if(!current())return;
      source=new Image();source.src=url;await source.decode();
      if(!current())return;
      const w=source.naturalWidth,h=source.naturalHeight;
      if(!w||!h||w>PICTURE_PREP_SIDE||h>PICTURE_PREP_SIDE){fail();return;}
      canvas=document.createElement('canvas');
      let blob=null,ow=0,oh=0;
      // Preserve PNG transparency and JPEG format. Browser canvas applies
      // ordinary image orientation and writes a fresh encoding, not source metadata.
      for(const side of [1600,1200,900,675,500,375,280,210]){
        if(!current())return;
        const scale=Math.min(1,side/Math.max(w,h));
        const cw=Math.max(1,Math.round(w*scale)),ch=Math.max(1,Math.round(h*scale));
        if(cw===ow&&ch===oh)continue;
        ow=cw;oh=ch;canvas.width=ow;canvas.height=oh;
        const ctx=canvas.getContext('2d');if(!ctx)throw Error('Canvas unavailable');
        ctx.drawImage(source,0,0,ow,oh);
        blob=await new Promise(resolve=>canvas.toBlob(resolve,type,.82));
        if(!current())return;
        if(blob?.type===type&&blob.size>0&&blob.size<=CHAT_FILE_LIMIT)break;
        blob=null;
      }
      if(!blob){fail();return;}
      const extension=type==='image/png'?'.png':'.jpg';
      let copyName='Smaller '+Array.from(name.replace(/\.[^.]+$/,'')).slice(0,90).join('')+extension;
      if(!safeChatFileName(copyName))copyName='Smaller picture'+extension;
      copy=new File([blob],copyName,{type});
      const preview=await dataUrl(copy);if(!current())return;
      image=document.createElement('img');image.alt='Prepared smaller picture';image.src=preview;await image.decode();
      if(!current())return;
      if(image.naturalWidth!==ow||image.naturalHeight!==oh){fail();return;}
      host.append(image);
      source.removeAttribute('src');source=null;canvas.width=canvas.height=1;canvas=null;
      const note=document.querySelector('#moot-smaller-content').parentElement.querySelector('.moot-draft-picture-note');
      note.textContent='Nothing sent. Original unchanged. Original photo metadata was not copied. '+(type==='image/png'?'PNG keeps transparency; supported PNGs can preview.':'JPEG is download-only for recipients.');
      status.textContent=ow+' × '+oh+' · '+chatFileSize(copy.size)+' · '+(type==='image/png'?'PNG':'JPEG');
      prepare.hidden=true;use.hidden=false;use.disabled=false;use.focus({preventScroll:true});
    }catch{fail();}
  });
  use.addEventListener('click',()=>{
    if(!current()||!copy||use.disabled)return;
    d.file={file:copy,name:copy.name,size:copy.size,preparedCopy:true};d.revision++;d.syncRevision=null;d.status='';
    closeModal();paintList(v);paintComposer(v,t);
  });
}
function sameFileMeta(a,b) {
  return a?.message_id===b?.message_id&&a?.name===b?.name&&a?.size===b?.size&&a?.preview_kind===b?.preview_kind&&a?.voice_note?.mime_type===b?.voice_note?.mime_type&&a?.voice_note?.duration_ms===b?.voice_note?.duration_ms;
}
function exactFileInThread(v,t,id,expected=null) {
  if(app.state?.chat_attachments_available!==true||!active(v,t)||t.revoked||!t.ready||t.peer&&!member(t.peer)||isGroup(t.id)&&!groupFor(v,t.id))return null;
  const message=t.messages.find(m=>m.id===id&&m.conversation===t.id&&!m.deleted_at),meta=chatAttachment(message);
  return meta&&(!expected||sameFileMeta(meta,expected))?meta:null;
}
function clearFileRead(v){
  clearVoicePreview(v);clearDraftPicture(v);clearPicturePrep(v);clearFileCatalog(v);clearBatchReview(v);
  const op=v.fileRead;
  if(!op)return;
  v.fileRead=null;
  op.controller.abort();
  op.session.removeEventListener('abort',op.onSessionAbort);
  if(op.modal&&app.modal===op.modal)closeModal();
}
function beginFileRead(v,t,id) {
  if(navigator.onLine===false)return null;
  const meta=exactFileInThread(v,t,id);
  if(!meta)return null;
  clearFileRead(v);
  const controller=new AbortController(),session=app.sessionAbort.signal;
  if(session.aborted)return null;
  const op={thread:t,id,meta:{...meta},controller,session,key:app.viewerKey,room:v.identity.room};
  op.onSessionAbort=()=>{if(v.fileRead===op)clearFileRead(v);else controller.abort();};
  session.addEventListener('abort',op.onSessionAbort,{once:true});
  v.fileRead=op;
  return op;
}
function currentFileRead(v,op) {
  return v.fileRead===op&&!op.controller.signal.aborted&&app.viewerKey===op.key&&
    exactFileInThread(v,op.thread,op.id,op.meta)!==null;
}
function responseFileMatches(data,op) {
  return sameFileMeta(data?.attachment,op.meta)&&
    (data.conversation===undefined||data.conversation===op.thread.id)&&
    (data.attachment.conversation===undefined||data.attachment.conversation===op.thread.id);
}
function chatFilePath(op,action) {
  return '/chat-attachments/'+op.id+'/'+action+'?conversation='+encodeURIComponent(op.thread.id);
}
function validPngPreview(data,size) {
  if(typeof data!=='string'||data.length!==4*Math.ceil(size/3)||
    !/^[A-Za-z0-9+/]+={0,2}$/.test(data))return false;
  try {
    const bytes=atob(data);
    if(bytes.length!==size||bytes.length<33||!bytes.startsWith('\x89PNG\r\n\x1a\n')||
      bytes.slice(12,16)!=='IHDR'||bytes.charCodeAt(8)!==0||bytes.charCodeAt(9)!==0||
      bytes.charCodeAt(10)!==0||bytes.charCodeAt(11)!==13)return false;
    const u32=i=>bytes.charCodeAt(i)*16777216+bytes.charCodeAt(i+1)*65536+bytes.charCodeAt(i+2)*256+bytes.charCodeAt(i+3);
    return u32(16)>0&&u32(16)<=2048&&u32(20)>0&&u32(20)<=2048;
  }catch{return false;}
}
async function showFilePreview(v,t,id){
  const meta=exactFileInThread(v,t,id);
  if(!meta||meta.preview_kind==='none')return;
  const op=beginFileRead(v,t,id);if(!op)return;
  showDialog('Attachment preview', '<div class="moot-file-preview-heading"><strong dir="auto">'+esc(op.meta.name)+'</strong><small>'+chatFileSize(op.meta.size)+'</small></div><p id="moot-file-preview-status" role="status">Loading preview…</p><div id="moot-file-preview-content" class="moot-file-preview-content"></div>');
  op.modal=app.modal;
  if(!op.modal){clearFileRead(v);return;}
  const host=document.getElementById('moot-file-preview-content'),status=document.getElementById('moot-file-preview-status');
  let image=null,sizeTools=null;
  const clearDecodedImage=()=>{
    image?.removeAttribute('src');image=null;
    sizeTools?.remove();sizeTools=null;
    host?.classList.remove('moot-native-image');host?.removeAttribute('tabindex');
    host?.removeAttribute('role');host?.removeAttribute('aria-label');
    host?.replaceChildren();
  };
  op.modal.dispose=()=>{
    if(v.fileRead===op)v.fileRead=null;
    op.controller.abort();op.session.removeEventListener('abort',op.onSessionAbort);
    clearDecodedImage();
  };
  const current=()=>currentFileRead(v,op)&&app.modal===op.modal&&host?.isConnected;
  const fail=()=>{if(current()){clearDecodedImage();status.textContent='Preview unavailable. Close this dialog and download the original file instead.';}};
  try {
    const data=await api(chatFilePath(op,'preview'),{room:op.room,key:op.key,rejectRedirect:true,signal:op.controller.signal});
    if(!current())return;
    if(!responseFileMatches(data,op)){fail();return;}
    if(op.meta.preview_kind==='text'&&typeof data.text==='string'&&
      op.meta.size<=65536&&new TextEncoder().encode(data.text).length===op.meta.size){
      const pre=document.createElement('pre');pre.textContent=data.text;host.append(pre);status.textContent='Original plain text';
    }else if(op.meta.preview_kind==='png'&&data.media_type==='image/png'&&validPngPreview(data.data_base64,op.meta.size)){
      const img=image=document.createElement('img');img.alt='Preview of '+op.meta.name;
      img.addEventListener('load',()=>{
        if(!current()||image!==img||!img.naturalWidth||!img.naturalHeight)return;
        // Native dimensions of the already decoded PNG are available locally.
        // Changing size must never retrieve or decode a different payload.
        sizeTools=document.createElement('div');sizeTools.className='moot-png-size';
        const dimensions=document.createElement('small');dimensions.textContent=img.naturalWidth+' × '+img.naturalHeight;
        const group=document.createElement('div');group.className='moot-png-modes';
        group.setAttribute('role','group');group.setAttribute('aria-label','Image size');
        const fit=document.createElement('button'),full=document.createElement('button');
        for(const [control,label] of [[fit,'Fit'],[full,'Full size']]){
          control.className='btn';control.type='button';control.textContent=label;group.append(control);
        }
        sizeTools.append(dimensions,group);host.before(sizeTools);
        const mode=native=>{
          if(!current()||image!==img)return;
          fit.setAttribute('aria-pressed',String(!native));full.setAttribute('aria-pressed',String(native));
          host.classList.toggle('moot-native-image',native);
          if(native){
            host.tabIndex=0;host.setAttribute('role','region');host.setAttribute('aria-label','Full-size image; scroll to inspect');
          }else{
            host.removeAttribute('tabindex');host.removeAttribute('role');host.removeAttribute('aria-label');
          }
          host.scrollTop=0;host.scrollLeft=0;
          status.textContent=native?'Full-size PNG · scroll to inspect':'PNG image preview';
        };
        fit.addEventListener('click',()=>mode(false));full.addEventListener('click',()=>mode(true));mode(false);
      },{once:true});
      img.addEventListener('error',fail,{once:true});
      host.append(img);
      // This is the explicitly chosen, bounded and scoped PNG response, not
      // an arbitrary content type or a remotely loaded URL.
      img.src='data:image/png;base64,'+data.data_base64;
    }else fail();
  }catch(e){if(current()){handleError(e);fail();}}
}
function voiceFingerprint(op){
  return [op.meta.name,op.meta.size,op.meta.voice_note?.mime_type,op.meta.voice_note?.duration_ms].join('|');
}
function voicePosition(v,op){
  const entry=v.voicePositions.get(op.id);
  if(!entry)return 0;
  if(entry.conversation!==op.thread.id||entry.fingerprint!==voiceFingerprint(op)){v.voicePositions.delete(op.id);return 0;}
  return entry.seconds;
}
function rememberVoicePosition(v,op,audio){
  if(!op.voiceReady||op.voiceClosed||!still(v)||op.session.aborted||app.viewerKey!==op.key||
    op.thread.revoked||op.thread.peer&&!member(op.thread.peer)||isGroup(op.thread.id)&&!groupFor(v,op.thread.id))return;
  // A visible known deletion or replaced metadata must not revive progress.
  const message=op.thread.messages.find(m=>m.id===op.id),meta=chatAttachment(message);
  if(!meta||!sameFileMeta(meta,op.meta))return;
  const max=Math.min(op.meta.voice_note.duration_ms/1000,Number.isFinite(audio.duration)?audio.duration:Infinity);
  const seconds=audio.currentTime;
  if(audio.ended||!Number.isFinite(seconds)||seconds<.25||seconds>=max-.25){v.voicePositions.delete(op.id);return;}
  v.voicePositions.delete(op.id);
  v.voicePositions.set(op.id,{conversation:op.thread.id,fingerprint:voiceFingerprint(op),seconds});
  // Independent bounded session cache; no media data, storage, or timers.
  if(v.voicePositions.size>32)v.voicePositions.delete(v.voicePositions.keys().next().value);
}
function waitVoiceMedia(audio,event,signal,ready){
  if(ready())return Promise.resolve(true);
  return new Promise(resolve=>{
    const finish=ok=>{clearTimeout(timer);audio.removeEventListener(event,check);audio.removeEventListener('error',fail);signal.removeEventListener('abort',fail);resolve(ok);};
    const check=()=>{if(ready())finish(true);},fail=()=>finish(false);
    const timer=setTimeout(()=>finish(ready()),3000);
    audio.addEventListener(event,check);audio.addEventListener('error',fail,{once:true});signal.addEventListener('abort',fail,{once:true});
    if(signal.aborted)fail();
  });
}
async function restoreVoicePosition(v,op,audio,status,restart){
  const saved=voicePosition(v,op);
  if(saved>0){
    const loaded=await waitVoiceMedia(audio,'loadedmetadata',op.controller.signal,()=>audio.readyState>=1);
    if(!currentFileRead(v,op))return false;
    const max=Math.min(op.meta.voice_note.duration_ms/1000,Number.isFinite(audio.duration)?audio.duration:Infinity);
    let resumed=false;
    if(loaded&&saved<max-.25){
      try{
        audio.currentTime=saved;
        resumed=await waitVoiceMedia(audio,'seeked',op.controller.signal,()=>!audio.seeking&&Math.abs(audio.currentTime-saved)<.25);
      }catch{}
    }
    if(!currentFileRead(v,op))return false;
    if(resumed){
      status.textContent='Resumed at '+voiceDuration(saved*1000);
      restart.hidden=false;
    }else{
      v.voicePositions.delete(op.id);
      if(audio.error)return false;
      let fromStart=false;
      try{
        audio.currentTime=0;
        fromStart=await waitVoiceMedia(audio,'seeked',op.controller.signal,()=>!audio.seeking&&audio.currentTime<.25);
      }catch{}
      if(!currentFileRead(v,op))return false;
      if(!fromStart){op.voiceReady=true;status.textContent='Resume unavailable. Press Play to listen.';return false;}
      status.textContent='Could not resume here. Starting from the beginning.';
    }
  }
  op.voiceReady=true;
  return true;
}
async function downloadChatFile(v,t,id,play=false){
  const op=beginFileRead(v,t,id);if(!op)return;
  let url=null;
  if(play){
    if(!op.meta.voice_note){clearFileRead(v);return;}
    showDialog('Voice message','<p id="moot-voice-play-status" role="status">Loading voice message…</p><audio id="moot-voice-player" controls preload="none" hidden aria-label="Voice message playback"></audio><button type="button" class="btn btn-soft moot-voice-start-over" id="moot-voice-start-over" hidden>Start over</button>');
    op.modal=app.modal;
    const audio=document.getElementById('moot-voice-player');
    const restart=document.getElementById('moot-voice-start-over'),status=document.getElementById('moot-voice-play-status');
    const remember=()=>{if(currentFileRead(v,op))rememberVoicePosition(v,op,audio);};
    for(const event of ['timeupdate','pause','seeked'])audio.addEventListener(event,remember);
    audio.addEventListener('ended',()=>{if(currentFileRead(v,op))v.voicePositions.delete(op.id);});
    restart.addEventListener('click',async()=>{
      if(!currentFileRead(v,op)||!op.voiceReady||restart.disabled)return;
      restart.disabled=true;
      let restarted=false;
      try{audio.currentTime=0;restarted=await waitVoiceMedia(audio,'seeked',op.controller.signal,()=>!audio.seeking&&audio.currentTime<.25);}catch{}
      if(!currentFileRead(v,op))return;
      restart.disabled=false;
      if(restarted){v.voicePositions.delete(op.id);restart.hidden=true;status.textContent='Voice message from the beginning';}
      else {v.voicePositions.delete(op.id);op.voiceReady=false;audio.pause();status.textContent='Could not seek to the beginning. Close and listen again.';}
    });
    op.modal.dispose=()=>{rememberVoicePosition(v,op,audio);op.voiceClosed=true;audio.pause();audio.removeAttribute('src');audio.load();if(url)URL.revokeObjectURL(url);url=null;op.controller.abort();op.session.removeEventListener('abort',op.onSessionAbort);if(v.fileRead===op)v.fileRead=null;};
  }
  try {
    const res=await fetch('/api/v1'+chatFilePath(op,'download')+'&room='+encodeURIComponent(op.room),{
      headers:{Authorization:'Bearer '+op.key},signal:op.controller.signal,
      cache:'no-store',redirect:'error',credentials:'same-origin',
    });
    if(!currentFileRead(v,op))return;
    if(play&&[401,403,404].includes(res.status))v.voicePositions.delete(op.id);
    if(res.status!==200||!/^application\/octet-stream$/i.test(res.headers.get('content-type')||''))throw Error('Download unavailable');
    const stated=res.headers.get('content-length');
    if(stated!==null&&Number(stated)!==op.meta.size)throw Error('Unconfirmed attachment size');
    if(!res.body)throw Error('Incomplete file');
    const reader=res.body.getReader(),bytes=new Uint8Array(op.meta.size);
    let at=0;
    try {
      while(true){
        const {done,value}=await reader.read();
        if(!currentFileRead(v,op))return;
        if(done)break;
        if(value.length>bytes.length-at)throw Error('Unconfirmed attachment size');
        bytes.set(value,at);at+=value.length;
      }
    }finally{await reader.cancel().catch(()=>{});reader.releaseLock();}
    if(!currentFileRead(v,op))return;
    if(at!==op.meta.size)throw Error('Incomplete file');
    if(play){
      const audio=document.getElementById('moot-voice-player'),status=document.getElementById('moot-voice-play-status');
      if(!audio||app.modal!==op.modal)return;
      url=URL.createObjectURL(new Blob([bytes],{type:op.meta.voice_note.mime_type}));
      audio.preload='metadata';audio.src=url;audio.hidden=false;status.textContent='Voice message';
      audio.addEventListener('error',()=>{if(currentFileRead(v,op)){v.voicePositions.delete(op.id);op.voiceReady=false;status.textContent='Playback unavailable. Download the original voice message instead.';}},{once:true});
      if(!await restoreVoicePosition(v,op,audio,status,document.getElementById('moot-voice-start-over'))||!currentFileRead(v,op))return;
      try{await audio.play();}catch{if(currentFileRead(v,op)&&!audio.error)status.textContent='Ready. Press Play to listen.';}
      return;
    }
    url=URL.createObjectURL(new Blob([bytes],{type:'application/octet-stream'}));
    const a=document.createElement('a');a.href=url;a.download=op.meta.name;a.rel='noopener';
    document.body.append(a);a.click();a.remove();
    const temporaryUrl=url;url=null;setTimeout(()=>URL.revokeObjectURL(temporaryUrl),1000);
  }catch(e){if(currentFileRead(v,op)){if(play)document.getElementById('moot-voice-play-status').textContent='Voice message unavailable. Access may have changed.';else toast('Could not download the file. It may be unavailable or access may have changed.','error');}}
  finally{if(!play){if(url)URL.revokeObjectURL(url);if(v.fileRead===op)clearFileRead(v);}}
}

async function send(v,t,form){
  if(navigator.onLine===false || !active(v,t)||t.revoked||!t.ready||form.dataset.conversation!==t.id||t.peer&&!member(t.peer)||(isGroup(t.id)&&!groupFor(v,t.id)?.can_post))return;
  const d=draft(v,t);
  if(v.voice||v.batchReview?.run||(directBlocked(v,t)&&!d.pending?.uncertain))return;
  if(d.pending?.saving||d.pending?.checking||v.composition?.draft===d||((d.pending?.file||d.file)&&app.state?.chat_attachments_available!==true))return;
  applyDraftConfirmation(v,t,d);
  syncDraftControl(v,t,d,form);
  let sent=d.pending?.uncertain?d.pending:null;
  if(!sent){
    if(d.reply){
      if(d.replyReview?.phase!=='present')return;
      const revision=d.revision,file=d.file,id=d.reply;
      const checked=await checkReplySource(v,t,{dispatch:true});
      if(!checked||!active(v,t)||directBlocked(v,t)||draft(v,t)!==d||d.revision!==revision||d.reply!==id||d.file!==file||d.pending||v.composition?.draft===d)return;
    }
    const text=d.text;
    if((!d.file&&!text.trim())||Array.from(text).length>8000){d.status=d.file?'Caption is too long (max 8,000 characters).':'Write a message of 1–8,000 characters.';paintComposer(v,t);return;}
    const nonce=globalThis.crypto?.randomUUID?.() || Array.from(crypto.getRandomValues(new Uint8Array(16)),n=>n.toString(16).padStart(2,'0')).join('');
    const body={text,client_message_id:nonce,...(d.file||!t.peer?{conversation:t.id}:{peer_id:t.peer}),...(d.reply?{reply_to:d.reply}:{})};
    if(d.file){body.name=d.file.name;if(d.file.voice_note)body.voice_note=d.file.voice_note;}
    sent={body,file:d.file,conversation:t.id,revision:d.revision,created:Date.now(),saving:false,uncertain:false};
  }
  // The server currently retains receipts. Do not revive a doubtful request after a long delay.
  if(sent.conversation!==t.id||pendingExpired(sent)){paintComposer(v,t);return;}
  sent.saving=true; sent.receiptChecked=false; d.pending=sent; d.status=sent.file?'Preparing attachment…':'Sending…'; paintComposer(v,t);
  if(!saveDraftRecovery(v)){sent.saving=false;d.pending=sent.uncertain?sent:null;d.status='Could not safely clear saved draft. Turn off recovery before sending.';paintComposer(v,t);return;}
  let requestStarted=Boolean(sent.uncertain);
  try{
    if(sent.file&&sent.body.data_base64===undefined){
      const bytes=new Uint8Array(await sent.file.file.arrayBuffer());
      if(bytes.length!==sent.file.size||bytes.length>CHAT_FILE_LIMIT)throw new ApiError('Could not read the selected file. Draft kept.',400);
      // Selecting a file makes only a local draft; encode it at explicit send.
      // Do not start a network operation if the active chat changed meanwhile.
      if(!canAttach(v,t)||d.pending!==sent||v.drafts.get(t.id)!==d){
        d.pending=null;d.status='Attachment kept as a draft.';if(active(v,t))paintComposer(v,t);return;
      }
      let binary='';
      for(let i=0;i<bytes.length;i+=16384)binary+=String.fromCharCode(...bytes.subarray(i,i+16384));
      sent.body.data_base64=btoa(binary);
    }
    d.attemptedRevision=sent.revision;
    requestStarted=true;sent.dispatched=true;
    d.status='Sending…';if(active(v,t))paintComposer(v,t);
    const r=await api(sent.file?'/chat-attachments':t.peer?'/dm':'/messages',{method:'POST',body:sent.body,rejectRedirect:true});
    if(!still(v))return;
    if(r?.client_message_id!==sent.body.client_message_id||r.message?.conversation!==t.id||!Number.isSafeInteger(r.message?.id)||r.message.id<1)throw new ApiError('Send not confirmed.',0);
    if(sent.file){
      const a=chatAttachment(r.message);
      if(!a||r.message.author_id!==v.identity.viewer||a.name!==sent.file.name||a.size!==sent.file.size||a.voice_note?.mime_type!==sent.file.voice_note?.mime_type||a.voice_note?.duration_ms!==sent.file.voice_note?.duration_ms)throw new ApiError('Attachment send not confirmed.',0);
    }
    d.pending=null;
    d.status='Saved on server';
    d.confirmed=sent;
    applyDraftConfirmation(v,t,d);saveDraftRecovery(v);
    if(active(v,t)){merge(t,[r.message]);t.messages=t.messages.slice(-150);t.newCount=0;paintComposer(v,t);paintLog(v,t,{jump:'latest'});}
    else if(visible(v)&&v.selected?.id===t.id) { paintSelection(v); void reload(v,v.selected,null,false,true); }
    if(visible(v))void refreshDirectory(v);
  }catch(e){
    if(!still(v))return;
    handleError(e);
    if(!still(v))return;
    sent.saving=false;
    if(e.status===404&&!sent.file)t.revoked=true;
    if(isGroup(t.id)&&[403,404].includes(e.status))void refreshDirectory(v);
    sent.uncertain=requestStarted&&(!(e instanceof ApiError) || e.status===0 || e.status>=500);
    d.pending=sent.uncertain?sent:null;saveDraftRecovery(v);
    d.status=sent.uncertain?(sent.file?'Attachment send not confirmed. It may already be saved. Check send status or retry the same file and caption.':'Send not confirmed. It may already be saved. Check send status or retry the same text.'):
      (requestStarted?e.message||'Could not send. Draft kept.':'Could not read the selected file. Draft kept.');
    if(visible(v)&&v.selected?.id===t.id){paintComposer(v,v.selected);if(!sent.uncertain&&sent.body.reply_to&&d.reply===sent.body.reply_to&&e.status===400)void checkReplySource(v,t,{force:true});}
  }
}

// The native attachment endpoint trims Rust Unicode whitespace and counts
// Unicode scalars, not UTF-16 units. Keep the raw editor value; never truncate.
function batchCaption(value){
  const text=value.replace(/^[\x09-\x0d \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+|[\x09-\x0d \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+$/gu,'');
  const count=Array.from(text).length,unicode=/[\uD800-\uDFFF]/u.test(text);
  return {text,count,valid:!unicode&&count<=8000,error:unicode?'Caption contains invalid Unicode. Edit it before sending.':count>8000?'Caption is too long (max 8,000 characters).':''};
}
function createFileBatch(v,t,d,files){
  if(!canAttach(v,t)||d.batch||d.pending||v.voice)return;
  if(files.length<2||files.length>5){d.status='Choose two to five files for a batch.';paintComposer(v,t);return;}
  if(files.some(f=>!safeChatFileName(f.name.trim())||!Number.isSafeInteger(f.size)||f.size<1||f.size>CHAT_FILE_LIMIT)){
    d.status='Every selected file must have a safe name and be nonempty, up to 512 KiB. Nothing selected for sending.';paintComposer(v,t);return;
  }
  const items=files.map(file=>({id:globalThis.crypto?.randomUUID?.()||Array.from(crypto.getRandomValues(new Uint8Array(16)),x=>x.toString(16).padStart(2,'0')).join(''),
    file,name:file.name.trim(),size:file.size,caption:'',status:'ready',body:null,attemptedAt:null}));
  d.batch={items,notice:'',started:false,discardAsked:false};d.status='';
  paintList(v);paintComposer(v,t);openBatchReview(v,t);
}
function currentBatchReview(v,op){
  return v.batchReview===op&&app.modal===op.modal&&!op.session.aborted&&canAttach(v,op.thread)&&
    v.drafts.get(op.thread.id)===op.draft&&op.draft.batch===op.batch&&!op.draft.pending&&!v.voice;
}
function clearBatchReview(v){
  const op=v.batchReview;if(!op)return;
  if(app.modal===op.modal)closeModal();else op.dispose();
}
function openBatchReview(v,t){
  if(!canAttach(v,t)||v.voice)return;
  const d=draft(v,t),batch=d.batch;
  if(!batch||d.pending)return;
  clearFileRead(v);
  const destination=(t.peer?'Direct message to ':isGroup(t.id)?(groupFor(v,t.id)?.kind==='channel'?'Channel: ':'Group: '):'Room: ')+threadTitle(t);
  showDialog('Send separate files','<p class="moot-batch-destination" dir="auto"><strong>'+esc(destination)+'</strong></p><p class="moot-batch-note">Sent separately, in order. Your draft, reply and selected file stay unchanged. No captions are copied.</p><p id="moot-batch-status" role="status"></p><div class="moot-batch-actions"><button type="button" class="btn btn-primary" id="moot-batch-send"></button><button type="button" class="btn btn-soft" id="moot-batch-discard">Discard batch</button></div><ol id="moot-batch-items" aria-label="Files in send order"></ol><section id="moot-batch-caption-editor" class="moot-batch-caption-editor" hidden><label for="moot-batch-caption-text" id="moot-batch-caption-label">Caption</label><textarea id="moot-batch-caption-text" rows="3" placeholder="Add an optional caption" aria-describedby="moot-batch-caption-count"></textarea><p id="moot-batch-caption-count" role="status"></p><div class="moot-batch-actions"><button type="button" class="btn btn-primary" id="moot-batch-caption-done">Done</button><button type="button" class="btn btn-soft" id="moot-batch-caption-cancel">Cancel</button></div></section>');
  const op={thread:t,draft:d,batch,session:app.sessionAbort.signal,modal:app.modal,run:null,editing:null};
  const list=document.getElementById('moot-batch-items'),sendButton=document.getElementById('moot-batch-send'),discard=document.getElementById('moot-batch-discard'),status=document.getElementById('moot-batch-status');
  const editor=document.getElementById('moot-batch-caption-editor'),captionInput=document.getElementById('moot-batch-caption-text'),captionLabel=document.getElementById('moot-batch-caption-label'),captionCount=document.getElementById('moot-batch-caption-count'),captionDone=document.getElementById('moot-batch-caption-done'),captionCancel=document.getElementById('moot-batch-caption-cancel');
  const reviewParts=[status,sendButton.parentElement,list,list.parentElement.querySelector('.moot-batch-note')];
  if(!op.modal||!list||op.session.aborted)return;
  v.batchReview=op;
  const current=()=>currentBatchReview(v,op)&&list.isConnected;
  const pending=()=>batch.items.find(i=>i.status!=='confirmed');
  const done=()=>batch.items.length>0&&!pending();
  const expired=i=>Boolean(i&&i.attemptedAt!==null&&Date.now()-i.attemptedAt>=SEND_RETRY_MAX_AGE);
  const editable=i=>Boolean(i&&['ready','failed'].includes(i.status)&&i.attemptedAt===null&&!i.body&&!op.run);
  const retrying=i=>Boolean(i&&['unknown','failed'].includes(i.status));
  const invalidForSend=next=>(retrying(next)?[next]:batch.items.filter(i=>i.status!=='confirmed')).find(i=>!batchCaption(i.caption).valid);
  function paintCaptionCount(){
    if(!current()||!op.editing)return;
    const c=batchCaption(op.editing.item.caption);
    captionCount.textContent=c.count.toLocaleString('en-US')+' / 8,000 characters'+(c.error?' · '+c.error:'');
    captionInput.setAttribute('aria-invalid',String(!c.valid));
  }
  function editCaption(item){
    if(!current()||!editable(item)||op.editing)return;
    op.editing={item,original:item.caption};
    captionLabel.textContent='Caption for '+item.name;
    captionInput.value=item.caption;editor.hidden=false;for(const el of reviewParts)el.hidden=true;
    paintCaptionCount();captionInput.focus();
  }
  function finishCaption(cancel=false){
    if(!current()||!op.editing)return;
    const {item,original}=op.editing;
    if(cancel)item.caption=original;
    op.editing=null;editor.hidden=true;for(const el of reviewParts)el.hidden=false;
    render();
    (list.querySelector('[data-batch-command="caption"][data-item="'+batch.items.indexOf(item)+'"]')||sendButton).focus();
  }
  captionInput.addEventListener('input',()=>{
    if(!current()||!op.editing||!editable(op.editing.item))return;
    op.editing.item.caption=captionInput.value;batch.notice='';batch.discardAsked=false;paintCaptionCount();
  });
  captionDone.addEventListener('click',()=>finishCaption());
  captionCancel.addEventListener('click',()=>finishCaption(true));
  op.abort=()=>clearBatchReview(v);
  op.dispose=()=>{
    const run=op.run;op.run=null;
    if(run){
      if(run.item?.status==='sending')run.item.status=run.dispatched?'unknown':'ready';
      run.controller.abort();
      batch.notice='Stopped. Confirmed files remain in this chat. Any unconfirmed delivery may already have arrived.';
    }
    if(v.batchReview===op)v.batchReview=null;
    op.session.removeEventListener('abort',op.abort);
    if(done()&&d.batch===batch)d.batch=null;
    if(active(v,t)){paintList(v);paintComposer(v,t);}
  };
  op.modal.dispose=op.dispose;op.session.addEventListener('abort',op.abort,{once:true});
  op.modal.returnFocus=()=>v.root.querySelector(d.batch===batch?'#moot-batch-review':'#moot-compose-attachment');
  const labels={ready:'Not sent',sending:'Sending…',confirmed:'Confirmed sent',failed:'Failed · not confirmed',unknown:'Delivery unconfirmed'};
  function render(){
    if(!current())return;
    const next=pending(),n=batch.items.filter(i=>i.status==='confirmed').length,busy=Boolean(op.run),remaining=batch.items.length-n,invalid=invalidForSend(next);
    status.textContent=n+' of '+batch.items.length+' confirmed. '+(batch.notice||(done()?'All selected files were confirmed.':busy?'Sending one file at a time. Close stops the rest.':n?'Confirmed files remain in the chat.':'No uploads until Send.'));
    sendButton.textContent=busy?'Sending…':next?.status==='unknown'||next?.status==='failed'?'Retry same file':n?'Send remaining '+remaining+' file'+(remaining===1?'':'s'):'Send '+remaining+' separate file'+(remaining===1?'':'s');
    sendButton.hidden=done();sendButton.disabled=busy||!next||expired(next)||Boolean(invalid);
    if(invalid&&!busy)status.textContent+=' Edit the caption for '+invalid.name+' before sending.';
    if(next&&expired(next))status.textContent+=' This retry is too old. Check the chat before discarding; do not send a new copy of an unconfirmed file.';
    discard.hidden=done();discard.disabled=busy;discard.textContent=batch.discardAsked?'Confirm discard':'Discard batch';
    list.innerHTML=batch.items.map((item,index)=>{
      const controls=[];
      if(!busy&&!batch.started&&item.status==='ready'){
        controls.push('<button type="button" class="btn btn-soft" data-batch-command="up" data-item="'+index+'" aria-label="Move up '+esc(item.name)+'"'+(index?'':' disabled')+'>↑</button>');
        controls.push('<button type="button" class="btn btn-soft" data-batch-command="down" data-item="'+index+'" aria-label="Move down '+esc(item.name)+'"'+(index<batch.items.length-1?'':' disabled')+'>↓</button>');
      }
      if(!busy&&['ready','failed'].includes(item.status))controls.push('<button type="button" class="btn btn-soft" data-batch-command="remove" data-item="'+index+'" aria-label="Remove '+esc(item.name)+'">Remove</button>');
      const caption=batchCaption(item.caption),preview=caption.valid&&caption.text?Array.from(caption.text).slice(0,40).join('')+(caption.count>40?'…':''):'';
      const hasCaption=Boolean(caption.text||!caption.valid),canEdit=editable(item);
      const summary=hasCaption?(caption.valid?'<span class="moot-batch-caption-prefix">'+(canEdit?'Edit caption: ':'Caption: ')+'</span>'+esc(preview):'Caption needs editing'):'';
      const info='<strong dir="auto">'+esc(item.name)+'</strong><small class="moot-batch-file-meta">'+esc(chatFileSize(item.size)+' · '+labels[item.status])+(canEdit&&!hasCaption?'<span class="moot-batch-caption-add"> · Add caption</span>':'')+'</small>'+(summary?'<small class="moot-batch-caption-summary" dir="auto">'+summary+'</small>':'');
      const detail=canEdit?'<button type="button" class="moot-batch-info moot-batch-caption-trigger" data-batch-command="caption" data-item="'+index+'" aria-label="'+esc((hasCaption?'Edit caption for ':'Add caption to ')+item.name)+'">'+info+'</button>':'<span class="moot-batch-info">'+info+'</span>';
      return '<li><div class="moot-batch-row"><span class="moot-batch-index">'+(index+1)+'</span>'+detail+'</div>'+(controls.length?'<div class="moot-batch-row-actions">'+controls.join('')+'</div>':'')+'</li>';
    }).join('');
  }
  list.addEventListener('click',e=>{
    const action=e.target.closest('[data-batch-command]');if(!action||!current()||op.run)return;
    const i=Number(action.dataset.item),item=batch.items[i];if(!item)return;
    const kind=action.dataset.batchCommand;
    if(kind==='caption'){editCaption(item);return;}
    if(kind==='remove'&&['ready','failed'].includes(item.status))batch.items.splice(i,1);
    else if(!batch.started&&item.status==='ready'&&kind==='up'&&i>0)[batch.items[i-1],batch.items[i]]=[item,batch.items[i-1]];
    else if(!batch.started&&item.status==='ready'&&kind==='down'&&i<batch.items.length-1)[batch.items[i+1],batch.items[i]]=[item,batch.items[i+1]];
    else return;
    batch.notice='';batch.discardAsked=false;
    if(!batch.items.length){d.batch=null;closeModal();return;}
    render();
    const nextControl=list.querySelector('[data-item="'+Math.max(0,Math.min(batch.items.length-1,kind==='up'?i-1:kind==='down'?i+1:i))+'"][data-batch-command="'+kind+'"]:not([disabled])');
    (nextControl||sendButton).focus({preventScroll:true});
  });
  discard.addEventListener('click',()=>{
    if(!current()||op.run)return;
    if(batch.items.some(i=>i.status==='unknown')&&!batch.discardAsked){
      batch.discardAsked=true;batch.notice='An unconfirmed file may already have arrived. Discarding forgets the exact retry; do not select it again unless you verify the chat.';render();return;
    }
    d.batch=null;closeModal();
  });
  sendButton.addEventListener('click',async()=>{
    if(!current()||op.run||op.editing)return;
    const first=pending();if(!first||expired(first)||invalidForSend(first))return;
    const retry=first.status==='unknown'||first.status==='failed';
    const run={controller:new AbortController(),item:null,dispatched:false};op.run=run;batch.started=true;batch.discardAsked=false;
    const running=()=>current()&&op.run===run&&!run.controller.signal.aborted;
    batch.notice='';
    for(const item of batch.items){
      if(item.status==='confirmed')continue;
      if(!running()||expired(item))break;
      if(item!==first&&retry)break;
      if(!['ready','failed','unknown'].includes(item.status))break;
      run.item=item;run.dispatched=false;item.status='sending';render();
      try{
        if(!item.body){
          const bytes=new Uint8Array(await item.file.arrayBuffer());
          if(!running()){if(op.run===run)clearBatchReview(v);return;}
          if(bytes.length!==item.size||bytes.length>CHAT_FILE_LIMIT)throw new ApiError('File could not be read.',400);
          let binary='';for(let i=0;i<bytes.length;i+=16384)binary+=String.fromCharCode(...bytes.subarray(i,i+16384));
          const caption=batchCaption(item.caption);if(!caption.valid)throw new ApiError(caption.error,400);
          item.body={conversation:t.id,name:item.name,data_base64:btoa(binary),client_message_id:item.id,...(caption.text?{text:item.caption}:{})};
        }
        if(!running()){if(op.run===run)clearBatchReview(v);return;}
        if(item.attemptedAt===null)item.attemptedAt=Date.now();
        run.dispatched=true;
        const r=await api('/chat-attachments',{method:'POST',body:item.body,signal:run.controller.signal,rejectRedirect:true});
        if(!running()){if(op.run===run)clearBatchReview(v);return;}
        const attachment=chatAttachment(r?.message),expectedText=batchCaption(item.body.text||'').text||('Attachment: '+item.name);
        if(r?.client_message_id!==item.id||r.message?.conversation!==t.id||r.message?.author_id!==v.identity.viewer||
          !attachment||attachment.name!==item.name||attachment.size!==item.size||attachment.voice_note||r.message.text!==expectedText||r.message.reply_to!=null)throw new ApiError('Unconfirmed file receipt.',0);
        item.status='confirmed';item.file=null;item.body=null;
        run.item=null;run.dispatched=false;
        merge(t,[r.message]);t.messages=t.messages.slice(-150);t.newCount=0;paintLog(v,t,{jump:'latest'});
        render();
      }catch(e){
        if(op.run!==run)return;
        if(!running()){clearBatchReview(v);return;}
        handleError(e);
        if(!running()){if(op.run===run)clearBatchReview(v);return;}
        item.status=run.dispatched&&(!(e instanceof ApiError)||e.status===0||e.status>=500)?'unknown':'failed';
        batch.notice=item.status==='unknown'?'Delivery was not confirmed. Retry uses the exact same file, caption and identifier. Remaining files were not attempted.':'This file could not be sent. Remaining files were not attempted. You may retry or remove this file.';
        run.item=null;run.dispatched=false;
        if([403,404].includes(e.status))void refreshDirectory(v);
        break;
      }
    }
    if(op.run!==run)return;
    op.run=null;
    if(current()){
      if(retry&&pending()&&first.status==='confirmed')batch.notice='Retry confirmed. Choose Send remaining when ready.';
      render();paintList(v);paintComposer(v,t);void refreshDirectory(v);
    }
  });
  render();
}

function bindRoot(v){
  const root=v.root;
  const input=root.querySelector('#moot-compose-text');
  const listFilter=root.querySelector('#moot-list-query');
  const capture=()=>{const t=v.selected;if(!active(v,t))return; const d=draft(v,t);d.start=input.selectionStart;d.end=input.selectionEnd;paintMention(v,t,d,input);};
  root.querySelector('#moot-mention-dismiss').onclick=()=>dismissMention(v);
  root.querySelector('#moot-mention-options').addEventListener('pointerdown',e=>{if(e.target.closest('button'))e.preventDefault();});
  root.querySelector('#moot-mention-options').addEventListener('click',e=>{const b=e.target.closest('button[data-mention-id]');if(b)void chooseMention(v,b.dataset.mentionId);});
  input.addEventListener('compositionstart',()=>{
    const t=v.selected;
    if(active(v,t)&&input.form?.dataset.conversation===t.id){
      v.composition={thread:t,draft:draft(v,t),input};
      paintComposer(v,t);
    }
  });
  input.addEventListener('compositionend',()=>endDraftComposition(v));
  input.addEventListener('blur',()=>{if(v.composition?.input===input)endDraftComposition(v);});
  for(const e of ['select','blur','keyup','click'])input.addEventListener(e,capture);
  input.addEventListener('input',()=>{
    const t=v.selected;if(!active(v,t)||input.form?.dataset.conversation!==t.id)return;
    const d=draft(v,t);
    recordDraftInput(d,input);
    resizeDraftInput(input);
    paintList(v);paintComposer(v,t);
  });
  input.addEventListener('keydown',e=>{
    if(!e.isComposing&&e.keyCode!==229&&mentionKey(v,e))return;
    if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing&&e.keyCode!==229&&matchMedia('(hover:hover) and (pointer:fine)').matches){
      e.preventDefault();input.form?.requestSubmit();
    }
  });
  root.querySelector('#moot-compose').addEventListener('submit',e=>{
    e.preventDefault();const t=v.selected;if(t)void send(v,t,e.currentTarget);
  });
  const picker=root.querySelector('#moot-compose-file-input');
  picker.addEventListener('change',()=>{
    const files=Array.from(picker.files||[]),chosen=files[0],opening=v.filePicker;v.filePicker=null;
    picker.value='';
    const t=opening?.thread;
    if(!chosen||v.voice||!active(v,t)||t.revoked||opening.draft!==draft(v,t)||opening.draft.pending||opening.draft.batch||opening.draft.file?.voice_note||!canAttach(v,t))return;
    const d=opening.draft,name=chosen.name.trim();
    if(files.length>1){createFileBatch(v,t,d,files);return;}
    if(!safeChatFileName(name)){d.status='Choose a file with a plain safe name (1–120 characters).';paintComposer(v,t);return;}
    if(!Number.isSafeInteger(chosen.size)||chosen.size<1||chosen.size>CHAT_FILE_LIMIT){d.status='Choose a nonempty file up to 512 KiB (524,288 bytes).';paintComposer(v,t);if(chosen.size>CHAT_FILE_LIMIT)offerSmallerPicture(v,t,d,chosen,name);return;}
    d.file={file:chosen,name,size:chosen.size};d.revision++;d.syncRevision=null;d.status='';
    paintList(v);paintComposer(v,t);
  });
  picker.addEventListener('cancel',()=>{v.filePicker=null;picker.value='';});
  listFilter.addEventListener('input',()=>setDirectoryQuery(v,listFilter.value));
  const log=root.querySelector('.moot-log');
  // Native details remain tabbable (and are visible while focused). We
  // reveal contextual actions on touch tap/hold, mouse hover or right-click,
  // never at rest; selecting text, scrolling or zooming must not perform work.
  let gesture=null,suppressTap=null;
  const interactive='button,a,input,textarea,summary,details,select,label';
  const selectedText=()=>Boolean(getSelection()?.toString());
  let outsideDismiss=null;
  const supportsPopover=p=>typeof p?.showPopover==='function'&&typeof p?.hidePopover==='function';
  const popoverOpen=p=>supportsPopover(p)&&p.matches(':popover-open');
  function closeMenu(menu){const panel=menu?.querySelector('.msg-actions');if(popoverOpen(panel))panel.hidePopover();if(menu){menu.open=false;for(const nested of menu.querySelectorAll('details[open]'))nested.open=false;}}
  function closeMenus(except=null){for(const menu of log.querySelectorAll('.moot-message-menu[open]'))if(menu!==except)closeMenu(menu);}
  function positionMenu(menu,panel){
    if(!menu.isConnected||!menu.open||!popoverOpen(panel))return;
    const anchor=menu.closest('.msg')?.querySelector('.om-bubble-content')||menu.querySelector('summary');if(!anchor)return;
    const b=anchor.getBoundingClientRect(), l=log.getBoundingClientRect();
    const w=document.documentElement.clientWidth, viewport=window.visualViewport;
    const top=Math.max(8,l.top,(viewport?.offsetTop||0)+8);
    const bottom=Math.min(window.innerHeight-8,l.bottom,(viewport?.offsetTop||0)+(viewport?.height||window.innerHeight)-8);
    if(bottom<=top||b.bottom<=top||b.top>=bottom){closeMenu(menu);return;}
    panel.style.setProperty('--om-menu-available-height',`${Math.max(1,bottom-top)}px`);
    const pw=panel.offsetWidth,ph=panel.offsetHeight;
    const outgoing=menu.closest('.msg')?.classList.contains('msg--you');
    const x=Math.max(8,Math.min(w-pw-8,outgoing?b.right-pw:b.left));
    const below=b.bottom+6,above=b.top-ph-6;
    const y=below+ph<=bottom?below:above>=top?above:Math.max(top,Math.min(bottom-ph,below));
    panel.style.setProperty('--om-menu-x',`${x}px`);
    panel.style.setProperty('--om-menu-y',`${y}px`);
  }
  function revealMenu(menu,{scroll=true}={}){requestAnimationFrame(()=>{
    if(!menu?.open||!menu.isConnected)return;const panel=menu.querySelector('.msg-actions');if(!panel)return;
    if(supportsPopover(panel)){
      try{panel.setAttribute('popover','manual');if(!popoverOpen(panel))panel.showPopover();positionMenu(menu,panel);return;}catch{panel.removeAttribute('popover');}
    }
    if(scroll)panel.scrollIntoView({block:'nearest',inline:'nearest'});
  });}
  function showMenu(row,{focus=false,toggle=false,scroll=true}={}){
    const menu=row?.querySelector('.moot-message-menu');
    if(!menu||!active(v,v.selected)||app.modal||selectedText())return false;
    const opening=!toggle||!menu.open;
    closeMenus(menu);
    if(opening)menu.open=true;else closeMenu(menu);
    if(focus)menu.querySelector('summary')?.focus({preventScroll:true});
    if(opening)revealMenu(menu,{scroll});
    return true;
  }
  // Platform-generated click after a hold or outside dismissal must never
  // activate a button beneath the pointer, including Send.
  root.addEventListener('click',e=>{
    if(outsideDismiss&&performance.now()<outsideDismiss.until&&e.detail!==0){outsideDismiss=null;e.preventDefault();e.stopImmediatePropagation();return;}
    if(suppressTap&&performance.now()<suppressTap.until&&e.detail!==0&&
        (e.pointerType==='touch'||matchMedia('(hover: none)').matches)){
      suppressTap=null;e.preventDefault();e.stopImmediatePropagation();return;
    }
    const action=e.target.closest('.msg-actions button:not([disabled])');
    if(action){const menu=action.closest('.moot-message-menu');if(menu)queueMicrotask(()=>{
      const restore=!app.modal&&menu.querySelector('.msg-actions')?.contains(document.activeElement);
      closeMenu(menu);if(restore&&menu.isConnected)menu.querySelector('summary')?.focus({preventScroll:true});
    });}
  },true);
  log.addEventListener('toggle',e=>{
    const menu=e.target.closest?.('.moot-message-menu');if(!menu)return;
    if(e.target===menu){if(menu.open){closeMenus(menu);revealMenu(menu);}else{const panel=menu.querySelector('.msg-actions');if(popoverOpen(panel))panel.hidePopover();for(const nested of menu.querySelectorAll('details[open]'))nested.open=false;}}
    else if(menu.open){const panel=menu.querySelector('.msg-actions');if(popoverOpen(panel))requestAnimationFrame(()=>positionMenu(menu,panel));}
  },true);
  function clearGesture(){if(gesture?.timer)clearTimeout(gesture.timer);if(gesture?.row)gesture.row.classList.remove('moot-swiping');gesture=null;}
  const canAct=g=>g&&active(v,g.thread)&&g.row.isConnected&&!app.modal&&g.row.querySelector('.moot-message-menu');
  const canReply=g=>canAct(g)&&navigator.onLine!==false&&g.row.querySelector('button[data-action="reply"]:not([disabled])');
  log.addEventListener('pointerdown',e=>{
    clearGesture();suppressTap=null;
    if(e.pointerType!=='touch'||!e.isPrimary||e.target.closest(interactive))return;
    const row=e.target.closest('.msg[data-msg-id]'), thread=v.selected;
    if(!row||!thread)return;
    const g={row,thread,x:e.clientX,y:e.clientY,id:e.pointerId,held:false,timer:null};
    if(!canAct(g))return;
    gesture=g;
    g.timer=setTimeout(()=>{
      if(gesture!==g||!canAct(g)||selectedText())return;
      g.held=showMenu(row,{focus:true,scroll:false});
      if(g.held)suppressTap={row,until:performance.now()+1500};
    },600);
  },{passive:true});
  // Once a single rightward text drag clearly belongs to reply, prevent the
  // browser from starting a competing pan/fling. Otherwise its *next* real
  // tap may have no ordinary click, on Cancel or even Send. No button or
  // message action is dispatched here; keep vertical scroll and pinch native.
  log.addEventListener('touchmove',e=>{
    const g=gesture;if(!g)return;
    if(e.touches.length!==1){clearGesture();return;}
    if(g.held||!canReply(g)||selectedText())return;
    const finger=e.touches[0], dx=finger.clientX-g.x, dy=Math.abs(finger.clientY-g.y);
    if(dx<16||dy>24||dx<=dy*2)return;
    if(e.cancelable)e.preventDefault();
    else clearGesture(); // the browser already owns this movement
  },{passive:false});
  log.addEventListener('pointermove',e=>{
    const g=gesture;if(!g||g.id!==e.pointerId)return;
    if(Math.abs(e.clientY-g.y)>12||Math.abs(e.clientX-g.x)>12){clearTimeout(g.timer);g.timer=null;}
    if(Math.abs(e.clientY-g.y)>27)clearGesture();
    else if(canReply(g))g.row.classList.toggle('moot-swiping',e.clientX-g.x>20&&Math.abs(e.clientY-g.y)<24);
  },{passive:true});
  log.addEventListener('pointerup',e=>{
    const g=gesture;clearGesture();
    if(!g||g.id!==e.pointerId||!canAct(g)||selectedText())return;
    const dx=e.clientX-g.x,dy=Math.abs(e.clientY-g.y);
    // Browsers may generate a click after a recognized gesture. It must not
    // immediately reopen/close the action menu or dismiss a reply preview.
    if(g.held||Math.abs(dx)>12||dy>12)suppressTap={row:g.row,until:performance.now()+700};
    if(g.held)revealMenu(g.row.querySelector('.moot-message-menu'));
    if(!g.held&&canReply(g)&&dx>=64&&dy<=24&&dx>dy*2)previewReply(Number(g.row.dataset.msgId));
  },{passive:true});
  for(const event of ['pointercancel','lostpointercapture'])log.addEventListener(event,clearGesture,{passive:true});
  log.addEventListener('contextmenu',e=>{
    const row=e.target.closest('.msg[data-msg-id]');
    if(!row||e.target.closest(interactive)||selectedText())return;
    const onTouch=gesture?.row===row||e.pointerType==='touch';
    if(showMenu(row,{focus:true,scroll:!onTouch})){
      e.preventDefault();
      if(onTouch)suppressTap={row,until:performance.now()+1500};
      if(gesture?.row===row){clearTimeout(gesture.timer);gesture.timer=null;gesture.held=true;}
    }
  });
  log.addEventListener('click',e=>{
    const row=e.target.closest('.msg[data-msg-id]');
    if(!row){if(!e.target.closest(interactive))closeMenus();return;}
    if(e.target.closest(interactive)||selectedText())return;
    if(e.pointerType==='touch'||matchMedia('(hover: none)').matches)showMenu(row,{toggle:true});
    else closeMenus(row.querySelector('.moot-message-menu'));
  });
  root.addEventListener('pointerdown',e=>{
    suppressTap=null;outsideDismiss=null;
    const menu=log.querySelector('.moot-message-menu[open]');
    if(menu&&!menu.contains(e.target)){
      const panel=menu.querySelector('.msg-actions');const overlay=popoverOpen(panel);closeMenu(menu);
      if(overlay){outsideDismiss={until:performance.now()+700};e.preventDefault();e.stopPropagation();}
    }
  },true);
  log.addEventListener('scroll',()=>{
    const t=v.selected;if(!active(v,t))return;
    rememberScroll(v,t);scheduleRead(v,t);
    const menu=log.querySelector('.moot-message-menu[open]'),panel=menu?.querySelector('.msg-actions');
    if(popoverOpen(panel))requestAnimationFrame(()=>positionMenu(menu,panel));
  },{passive:true});
  root.querySelector('.moot-chat').addEventListener('keydown',e=>{
    if(e.key!=='Escape'||app.modal)return;
    // Leave Escape to the composing textarea instead of popping the mobile thread.
    if(e.target===input&&(e.isComposing||e.keyCode===229||v.composition?.input===input))return;
    const menu=e.target.closest('details[open]')||log.querySelector('.moot-message-menu[open]');
    if(menu){if(menu.matches('.moot-message-menu'))closeMenu(menu);else menu.open=false;menu.querySelector('summary')?.focus({preventScroll:true});e.preventDefault();}
    else if(v.selected?.details){closeDetails(v,v.selected);e.preventDefault();}
    else if(v.mobileOpen&&isSmall()){back(v);e.preventDefault();}
  });
}
function back(v,fromHistory=false){
  cancelInitialHistoryRetry(v.selected);
  if(!visible(v))return;
  if(app.modal){closeModal();return;}
  const openedMenu=v.root.querySelector('.moot-message-menu[open]');if(!fromHistory&&openedMenu){openedMenu.open=false;openedMenu.querySelector('summary')?.focus({preventScroll:true});return;}
  if(!fromHistory&&isSmall()&&['thread','meeting'].includes(mobileEntry()?.kind)){for(const menu of v.root.querySelectorAll('.moot-message-menu[open]'))menu.open=false;history.back();return;}
  if(v.selected?.id==='room'&&v.meetingReplyReturn) {
    const returnToMeetings=v.meetingReplyReturn;
    v.meetingReplyReturn=null;
    v.mobileOpen=false;
    returnToMeetings();
    return;
  }
  const t=v.selected;if(t)rememberScroll(v,t);
  cancelVoice(v);clearFileRead(v);v.mobileOpen=false;
  v.reads?.abort(); v.request?.abort();v.search?.abort();
  paintSelection(v);
  const selected = [...v.root.querySelectorAll('[data-conversation]')].find(b=>b.dataset.conversation===t?.id);
  (selected || v.root.querySelector('#moot-list-query'))?.focus({preventScroll:true});
}
function showDialog(label,html){
  const contextual=['Account','Add contact','Add bot','Invitation ready'].includes(label);
  const close=contextual?`<button type="button" class="om-dialog-close" data-action="close-modal" aria-label="Close">${closeIcon}</button>`:'<button type="button" class="btn btn-soft" data-action="close-modal">Close</button>';
  openModal(`<div class="modal-head${contextual?'':' moot-dialog-head'}"><h2>${esc(label)}</h2>${close}</div><div class="modal-body moot-modal${contextual?' om-contextual-dialog':''}">${html}</div>`,{label});}
// These are separate native operations, not tagged chat messages. Do not
// copy the ordinary composer into them or use an arbitrary display name as
// a confidential recipient. The existing endpoints do not offer idempotent
// receipts; after dispatch, a doubtful result deliberately cannot be retried
// from this same document. The user can inspect native Requests / Sent Inbox.
const workPhases = new Set(['saving','unconfirmed']);
function roomWorkActive(v,t) { return active(v,t)&&t.id==='room'&&!t.peer&&!t.revoked; }
function workDraft(v,mode) {
  if (!v.work.has(mode)) v.work.set(mode,{text:'',recipient:'',phase:'draft',status:''});
  return v.work.get(mode);
}
function paintWorkActions(v,t) {
  const section=v.root?.querySelector('#moot-composer-work');
  if(!section)return;
  section.hidden=!roomWorkActive(v,t)||(![...v.work.values()].some(d=>['unconfirmed','saving'].includes(d.phase)));
  if(section.hidden)return;
  const pending=v.root.querySelector('#moot-work-pending');
  const doubtful=[...v.work.values()].some(d=>d.phase==='unconfirmed');
  const saving=[...v.work.values()].some(d=>d.phase==='saving');
  pending.hidden=!(saving||doubtful);
  pending.textContent=doubtful?'An earlier work action is unconfirmed. Open it to check delivery.':saving?'A work action is being posted.':'';
}
const workLabel = mode=>mode==='request'?'Room request':'Private help';
const workNav = mode=>mode==='request'?'requests':'inbox';
function workModalCurrent(v,t,d,mode,form) {
  return roomWorkActive(v,t)&&v.work.get(mode)===d&&app.modal?.groupWork===d&&form.isConnected;
}
function renderWorkDialog(v,t,mode) {
  if(!roomWorkActive(v,t)||!['request','help'].includes(mode))return;
  const d=workDraft(v,mode);
  if(d.phase==='confirmed')Object.assign(d,{phase:'draft',text:'',recipient:'',status:''});
  const scoped=mode==='help';
  const locked=workPhases.has(d.phase);
  const options=members().filter(m=>m.id!==v.identity.viewer)
    .map(m=>'<option value="'+esc(m.id)+'"'+(d.recipient===m.id?' selected':'')+'>'+esc(m.name+' · '+role(m))+'</option>').join('');
  // Retain the original locked selection even if that member has left; never
  // silently default it to a current member, and never resend an uncertain item.
  const lost=d.recipient&&!member(d.recipient)?'<option value="" selected>Original member no longer available</option>':'';
  const prompt=scoped?'Only you and the chosen recipient can open this Inbox item in the app. Server operators can access stored text. This is not end-to-end encrypted.':
    'Everyone in '+threadTitle(t)+' can see this request in room chat and Requests. A room member can take and complete it.';
  showDialog(workLabel(mode),'<section class="moot-work-dialog"><p class="moot-work-scope">'+esc(prompt)+'</p>'+
    '<p class="moot-work-note">Your ordinary unsent chat draft stays separate.</p>'+
    '<form id="moot-work-form" class="moot-work-form" novalidate>'+
      (scoped?'<label for="moot-work-recipient">Choose a recipient</label><select id="moot-work-recipient" name="recipient" required'+(locked?' disabled':'')+'><option value="">Select a room member</option>'+lost+options+'</select>':'')+
      '<label for="moot-work-text">'+(scoped?'Private help question':'Request for the room')+'</label><textarea rows="4" id="moot-work-text" name="text" maxlength="'+(scoped?4000:2000)+'" required data-autofocus'+(locked?' readonly':'')+'>'+esc(d.text)+'</textarea>'+
      '<p id="moot-work-status" role="status">'+esc(d.status)+'</p>'+
      '<button type="submit" class="btn btn-primary" data-work-submit '+(locked?'disabled':'')+'>'+(scoped?'Send private help':'Post public request')+'</button>'+
      '<button type="button" class="btn btn-soft" data-work-readback'+(locked?'':' hidden')+'>'+(scoped?'Open Private Inbox':'Open Requests')+'</button>'+
    '</form></section>');
  if(!app.modal)return;
  app.modal.groupWork=d;
  const form=document.getElementById('moot-work-form');
  const input=form.elements.text;
  const recipient=form.elements.recipient;
  const submit=form.querySelector('[data-work-submit]');
  const status=form.querySelector('#moot-work-status');
  const readback=form.querySelector('[data-work-readback]');
  const update = () => {
    if(!workModalCurrent(v,t,d,mode,form))return;
    const disabled=d.phase!=='draft';
    input.readOnly=disabled;
    if(d.phase==='confirmed')input.value='';
    if(recipient)recipient.disabled=disabled;
    submit.disabled=disabled||navigator.onLine===false;
    status.textContent=d.status||(navigator.onLine===false?'Offline. Your work draft has not been sent.':'');
    readback.hidden=!['unconfirmed','confirmed'].includes(d.phase);
  };
  d.update=update;
  app.modal.dispose=()=>{if(d.update===update)d.update=null;};
  form.addEventListener('input',()=>{
    if(!workModalCurrent(v,t,d,mode,form)||d.phase!=='draft')return;
    d.text=input.value;
    if(recipient)d.recipient=recipient.value;
    d.status='';
    update();
  });
  readback.addEventListener('click',()=>{
    if(!workModalCurrent(v,t,d,mode,form)||!['unconfirmed','confirmed'].includes(d.phase))return;
    closeModal();hooks.navigate?.(workNav(mode));
  });
  form.addEventListener('submit',async e=>{
    e.preventDefault();
    if(!workModalCurrent(v,t,d,mode,form)||d.phase!=='draft')return;
    if(navigator.onLine===false){d.status='Offline. No work action was sent.';update();return;}
    d.text=input.value;
    if(recipient)d.recipient=recipient.value;
    const text=d.text.trim(), limit=scoped?4000:2000;
    if(!text||Array.from(text).length>limit){d.status='Enter 1–'+limit.toLocaleString()+' characters.';update();return;}
    const recipientId=d.recipient;
    if(scoped&&(!recipientId||recipientId===v.identity.viewer||!member(recipientId))){
      d.status='Choose a current room member. No private item was sent.';update();return;
    }
    // Capture exact current identity; close/reopen while saving still sees
    // the original draft/recipient and cannot submit again.
    const identity={...v.identity},key=app.viewerKey;
    d.phase='saving';d.status=scoped?'Sending private help…':'Posting public request…';
    update();paintWorkActions(v,t);
    if(scoped) {
      const verified=await refreshRoster(v);
      if(!still(v)||v.work.get(mode)!==d)return;
      if(!verified||!member(recipientId)||member(recipientId).id!==recipientId||
          !workModalCurrent(v,t,d,mode,form)||navigator.onLine===false) {
        d.phase='draft';d.status='No private item was sent. Reopen and choose a current member.';
        d.update?.();if(visible(v))paintWorkActions(v,v.selected);return;
      }
    }
    try {
      const response=await api(scoped?'/inbox':'/requests',{
        method:'POST',body:scoped?{type:'help',recipient_id:recipientId,text}:{text},
        room:identity.room,key,rejectRedirect:true
      });
      if(!still(v)||v.work.get(mode)!==d)return;
      const item=response?.item, req=response?.request, msg=response?.message;
      const valid=scoped?Number.isSafeInteger(item?.id)&&item.id>0&&item.type==='help'&&
        item.sender_id===identity.viewer&&item.recipient_id===recipientId&&item.text===text:
        Number.isSafeInteger(msg?.id)&&msg.id>0&&msg.conversation==='room'&&msg.kind==='request'&&
        msg.author_id===identity.viewer&&msg.text===text&&req?.message_id===msg.id&&req.author_id===identity.viewer&&req.text===text;
      if(!valid)throw new ApiError('Work action not confirmed.',0);
      d.phase='confirmed';
      d.status=scoped?'Private help sent. Check the Sent Inbox for the original item.':'Request posted. Open Requests to track the original room message.';
      d.text='';d.recipient='';
      if(workModalCurrent(v,t,d,mode,form))input.value='';
      toast(scoped?'Private help sent.':'Request posted to the room.');
      if(scoped)void hooks.refreshInbox?.();
      else if(visible(v)&&v.selected?.id==='room'){void reload(v,v.selected,null,false,true);void refreshDirectory(v);}
    }catch(e){
      if(!still(v)||v.work.get(mode)!==d)return;
      handleError(e);
      if(!still(v))return;
      // Even a response from a reverse proxy can be ambiguous. No repeat
      // POST is offered after dispatch. Review the existing native view.
      d.phase='unconfirmed';
      d.status=scoped?'Delivery unconfirmed. Keep this draft; check Private Inbox → Sent before any resubmission. No retry is offered here.':
        'Delivery unconfirmed. Keep this draft; check Requests and room chat before any resubmission. No retry is offered here.';
      toast('Delivery unconfirmed. Check the original work surface before resubmitting.','error');
    } finally {
      d.update?.();
      if(visible(v))paintWorkActions(v,v.selected);
    }
  });
  update();
}
// Search-only canonical equivalence. Keep original displayed and native names;
// no normalization of registration, authorization, or canonical conversation IDs.
const pickerFold=value=>String(value??'').normalize('NFC').toLowerCase().normalize('NFC');
// A stable, deliberately non-secret comparison label for an ordinary room
// directory member. It is not a credential and does not authenticate anyone.
// A collision in an equivalent-name cohort must not create ambiguous choices.
function pickerCompareTag(id){
  let h=0xcbf29ce484222325n;
  for(const ch of 'openmoot-contact-tag-v1:'+id)h=BigInt.asUintN(64,(h^BigInt(ch.codePointAt(0)))*0x100000001b3n);
  const alphabet='23456789ABCDEFGHJKLMNPQRSTUVWXYZ';let code='';
  for(let i=0;i<10;i++){code=alphabet[Number(h&31n)]+code;h>>=5n;}
  return code.slice(0,5)+'-'+code.slice(5);
}
function pickerRecords(v,roster){
  const groups=new Map(),records=new Map();
  for(const m of roster){
    if(m.id===v.identity.viewer)continue;
    const key=pickerFold(m.name);
    if(!groups.has(key))groups.set(key,[]);
    groups.get(key).push(m);
  }
  for(const cohort of groups.values()){
    const ordered=[...cohort].sort((a,b)=>a.id<b.id?-1:a.id>b.id?1:0);
    const signature=JSON.stringify(ordered.map(m=>[m.id,m.name,m.role||m.kind||'',m.app||'']));
    const tags=cohort.length>1?new Map(cohort.map(m=>[m.id,pickerCompareTag(m.id)])):new Map();
    const counts=new Map();
    for(const tag of tags.values())counts.set(tag,(counts.get(tag)||0)+1);
    for(const m of cohort){
      const tag=tags.get(m.id)||null;
      records.set(m.id,{member:m,signature,tag,blocked:Boolean(tag&&counts.get(tag)>1)});
    }
  }
  return records;
}
// A selected contact uses the existing stable token with a literal word
// prefix. Both current and previous quiet readers match the token substring;
// the prefix prevents the older plain-name matcher treating it as a decoy.
const stableMentionId=id=>typeof id==='string'&&/^m-[a-f0-9]{16}$/.test(id);
function mentionPeople(v,t,roster=v.roster,groups=v.groups){
  if(!roster||!t||t.peer)return [];
  const g=isGroup(t.id)?groups.find(g=>g.id===t.id):null;
  if(t.id!=='room'&&!g)return [];
  return [...roster.values()].filter(m=>stableMentionId(m.id)&&(!g||g.member_ids.includes(m.id)));
}
// Only current entitled room/group/channel people are used for readable
// labels. A DM, missing group, or unavailable roster never falls back to
// some other member directory. Exact stable IDs are the wire, not names.
function mentionDisplayContacts(v,t,roster=v.roster,groups=v.groups){
  if(!t||t.peer||t.revoked||t.id!=='room'&&!isGroup(t.id))return null;
  const g=isGroup(t.id)?groups.find(x=>x.id===t.id):null;
  if(isGroup(t.id)&&(!g||!g.member_ids.includes(v.identity.viewer)))return null;
  const all=mentionPeople(v,t,roster,groups),cohorts=new Map(),records=new Map();
  for(const m of all){const key=pickerFold(m.name);if(!cohorts.has(key))cohorts.set(key,[]);cohorts.get(key).push(m);}
  for(const cohort of cohorts.values()){
    const candidates=cohort.map(m=>[m,pickerCompareTag(m.id)]),counts=new Map();
    for(const [,tag] of candidates)counts.set(tag,(counts.get(tag)||0)+1);
    const signature=JSON.stringify([...cohort].sort((a,b)=>a.id.localeCompare(b.id)).map(m=>[m.id,m.name,role(m),m.app||'']));
    for(const [m,tag] of candidates)records.set(m.id,{name:m.name,role:role(m),app:m.app||'',ambiguous:cohort.length>1,compareTag:counts.get(tag)===1?tag:null,signature});
  }
  return records;
}
function currentMentionPart(m,contacts,id){
  return mentionMessageSupported(m)&&messageMentionParts(m.text,contacts).find(p=>p.mentionId===id&&p.contact)||null;
}
function invalidateMentionDetails(v){
  const op=v.mentionInfo;if(!op?.verified||app.modal!==op.modal||!op.detail.isConnected)return;
  const m=op.thread.messages.find(x=>x.id===op.message),part=currentMentionPart(m,mentionDisplayContacts(v,op.thread),op.target);
  if(!active(v,op.thread)||!part||part.contact.signature!==op.verified.signature||!sameReplySource(m,op.verified.source)){
    op.verified=null;op.detail.replaceChildren();op.detail.hidden=true;op.status.textContent='This tag or contact changed. Check the current tag again.';op.check.hidden=false;
  }
}
function mentionDetails(v,t,msgId,target){
  const original=t.messages.find(m=>m.id===msgId),shown=currentMentionPart(original,mentionDisplayContacts(v,t),target);
  if(!active(v,t)||!shown||!stableMentionId(target)||!Number.isSafeInteger(msgId))return;
  showDialog('Mention details','<p id="moot-mentioned-status" role="status">Checking current contact…</p><div id="moot-mentioned-detail" hidden></div><button type="button" class="btn btn-soft" id="moot-mentioned-check" hidden>Check current tag</button>');
  const modal=app.modal,session=app.sessionAbort.signal,op={modal,thread:t,message:msgId,target,status:document.getElementById('moot-mentioned-status'),detail:document.getElementById('moot-mentioned-detail'),check:document.getElementById('moot-mentioned-check'),verified:null,controller:null,timer:null};
  v.mentionInfo=op;
  const current=()=>v.mentionInfo===op&&active(v,t)&&!t.revoked&&app.modal===modal&&!session.aborted&&op.status.isConnected;
  const abort=()=>{op.controller?.abort();clearTimeout(op.timer);if(v.mentionInfo===op)v.mentionInfo=null;session.removeEventListener('abort',abort);};
  modal.dispose=abort;session.addEventListener('abort',abort,{once:true});
  async function read(){
    if(!current()||op.controller)return;
    op.verified=null;op.detail.replaceChildren();op.detail.hidden=true;op.check.hidden=true;op.check.disabled=true;
    if(navigator.onLine===false){op.status.textContent='Reconnect to verify this current tag.';op.check.hidden=false;op.check.disabled=false;return;}
    op.status.textContent='Checking current contact…';const c=new AbortController();op.controller=c;op.timer=setTimeout(()=>c.abort(),10000);
    const present=()=>current()&&op.controller===c&&!c.signal.aborted;
    const call=path=>api(path,{signal:c.signal,rejectRedirect:true}),revision=v.rosterRevision,observedGroups=v.groups;
    const unavailable=()=>{op.status.textContent='This tag or current contact is unavailable in this chat.';op.check.hidden=false;};
    try{
      const first=replySourceProjection(t,msgId,await call('/messages/'+msgId));if(!present())return;
      const r1=await readPickerRoster(v,c.signal);if(!present())return;
      const g1=isGroup(t.id)?await mentionGroupList(v,c.signal):observedGroups;if(!present())return;
      const final=replySourceProjection(t,msgId,await call('/messages/'+msgId));if(!present())return;
      const r2=await readPickerRoster(v,c.signal);if(!present())return;
      const g2=isGroup(t.id)?await mentionGroupList(v,c.signal):observedGroups;if(!present())return;
      const a=currentMentionPart(first,mentionDisplayContacts(v,t,r1,g1),target),b=currentMentionPart(final,mentionDisplayContacts(v,t,r2,g2),target);
      const local=mentionDisplayContacts(v,t)?.get(target),same=a&&b&&a.contact.signature===b.contact.signature&&sameReplySource(first,final);
      if(!same||((v.rosterRevision!==revision||v.groups!==observedGroups)&&local?.signature!==b.contact.signature)){
        unavailable();if(v.rosterRevision===revision)reconcileRoster(v,r2);if(isGroup(t.id))void refreshDirectory(v);return;
      }
      if(v.rosterRevision===revision)reconcileRoster(v,r2);
      if(!present())return;
      const m=t.messages.find(x=>x.id===msgId);
      if(!sameReplySource(m,final)||!currentMentionPart(m,mentionDisplayContacts(v,t),target)){unavailable();return;}
      const p=b.contact;
      op.detail.innerHTML='<p><strong dir="auto">'+esc(p.name)+'</strong></p><p>'+esc([p.role,p.app].filter(Boolean).join(' · '))+'</p><p>Comparison tag: <strong dir="ltr">'+esc(p.compareTag||'Tag conflict')+'</strong></p><p>Current contact name, not the original display name. The exact saved tag is unchanged. Comparison tags do not verify identity. Opening details does not send a message or alert.</p>';
      op.detail.hidden=false;op.status.textContent='Current contact for this tag.';op.verified={signature:p.signature,source:final};
    }catch(e){if(current()){if(!c.signal.aborted)handleError(e);if(current())unavailable();}}
    finally{if(op.controller===c){clearTimeout(op.timer);op.controller=null;if(current()){op.check.disabled=false;if(!op.verified)op.check.hidden=false;}}}
  }
  op.check.onclick=()=>void read();void read();
}
function mentionSummary(v,t,text,m=null){
  if(!t||t.peer||!v.roster||typeof text!=='string'||m?.deleted_at)return '';
  const f=m&&chatAttachment(m);if(f&&(text==='Attachment: '+f.name||f.voice_note&&text==='Voice message'))return '';
  const ids=[...new Set([...text.matchAll(/@\{(m-[0-9a-f]{16})\}/g)].map(x=>x[1]))];if(!ids.length)return '';
  const people=new Map(mentionPeople(v,t).map(m=>[m.id,m]));
  const labels=ids.slice(0,4).map(id=>{const p=people.get(id);return p?p.name+' · Tag '+pickerCompareTag(p.id):'Tag unavailable in this chat';});
  return 'Tags (current names): '+labels.join('; ')+(ids.length>4?'; +'+(ids.length-4)+' more':'');
}
function mentionContext(input){
  if(input.selectionStart!==input.selectionEnd)return null;
  const end=input.selectionEnd,left=input.value.slice(0,end),start=left.lastIndexOf('@');
  if(start<0||/[\p{L}\p{N}_@]/u.test(Array.from(left.slice(0,start)).at(-1)||''))return null;
  const term=left.slice(start+1);
  if(/[{}\r\n@]/u.test(term)||Array.from(term).length>40)return null;
  return {start,end,term,icon:false};
}
const mentionContextKey=(t,d,c)=>JSON.stringify([t.id,d.revision,c.start,c.end,c.term,c.icon]);
function mentionCanChoose(v,t,d,input){return active(v,t)&&t.ready&&!t.revoked&&!t.peer&&!d.pending&&!v.voice&&v.composition?.draft!==d&&navigator.onLine!==false&&!input.disabled&&(!isGroup(t.id)||groupFor(v,t.id)?.can_post===true);}
function hideMention(v){
  const p=v.mentionPicker;p?.controller?.abort();if(p?.timer)clearTimeout(p.timer);v.mentionPicker=null;
  const panel=v.root?.querySelector('#moot-mention-panel'),field=v.root?.querySelector('#moot-compose-text');
  if(panel){panel.hidden=true;panel.querySelector('#moot-mention-options').replaceChildren();panel.querySelector('#moot-mention-status').textContent='';}
  if(field){field.removeAttribute('aria-controls');field.removeAttribute('aria-expanded');field.removeAttribute('aria-activedescendant');}
}
function dismissMention(v){
  const p=v.mentionPicker;if(p)v.mentionDismissed=p.key;hideMention(v);
}
function openMentionIcon(v,t){
  const input=v.root.querySelector('#moot-compose-text'),d=draft(v,t);if(!mentionCanChoose(v,t,d,input))return;
  hideMention(v);input.focus({preventScroll:true});const c={start:input.selectionStart,end:input.selectionEnd,term:'',icon:true};
  v.mentionDismissed=null;v.mentionPicker={thread:t,draft:d,c,key:mentionContextKey(t,d,c),index:-1,notice:''};paintMention(v,t,d,input);
}
function mentionRecords(v,t,term,roster=v.roster,groups=v.groups){
  const all=mentionPeople(v,t,roster,groups).filter(m=>m.id!==v.identity.viewer),records=pickerRecords(v,all);
  const q=pickerFold(term).trim();return [...records.values()].filter(r=>pickerFold(r.member.name).includes(q)).sort((a,b)=>a.member.name.localeCompare(b.member.name)||a.member.id.localeCompare(b.member.id));
}
function paintMention(v,t,d,input){
  if(!mentionCanChoose(v,t,d,input)){hideMention(v);return;}
  const old=v.mentionPicker,icon=old?.thread===t&&old.draft===d&&old.c.icon&&old.key===mentionContextKey(t,d,old.c)&&input.selectionStart===old.c.start&&input.selectionEnd===old.c.end;
  const c=icon?old.c:mentionContext(input);
  if(!c||document.activeElement!==input&&!v.root.querySelector('#moot-mention-panel').contains(document.activeElement)){hideMention(v);return;}
  const key=mentionContextKey(t,d,c);if(v.mentionDismissed===key){hideMention(v);return;}
  if(old?.key!==key){hideMention(v);v.mentionPicker={thread:t,draft:d,c,key,index:-1,notice:''};}
  const p=v.mentionPicker,panel=v.root.querySelector('#moot-mention-panel'),list=panel.querySelector('#moot-mention-options');
  p.rows=mentionRecords(v,t,c.term);panel.hidden=false;input.setAttribute('aria-controls',list.id);input.setAttribute('aria-expanded','true');
  panel.querySelector('#moot-mention-status').textContent=p.notice||(v.roster?(p.rows.length?'Choose a contact. Exact tag stays.':'No matching contacts in this chat.'):'Current contacts unavailable.');
  const markup=p.rows.map((r,i)=>{const m=r.member,info=[role(m),m.app].filter(Boolean).join(' · '),tag=pickerCompareTag(m.id);return `<button type="button" role="option" id="moot-mention-option-${i}" data-mention-id="${esc(m.id)}" aria-label="${esc(m.name+' · '+info+' · Tag '+tag)}" aria-selected="${p.index===i}" ${p.checking||r.blocked?'disabled':''}>${peopleAvatar(m)}<span><strong dir="auto">${esc(m.name)}</strong><small>${esc(info)} · Tag ${esc(tag)}</small></span></button>`;}).join('');
  if(list._mootMarkup!==markup||!list.children.length&&markup){list.innerHTML=markup;list._mootMarkup=markup;}
  if(p.index>=p.rows.length)p.index=-1;
  if(p.index>=0)input.setAttribute('aria-activedescendant','moot-mention-option-'+p.index);else input.removeAttribute('aria-activedescendant');
}
function mentionKey(v,e){
  const p=v.mentionPicker;if(!p)return false;
  if(e.key==='Escape'){e.preventDefault();e.stopPropagation();dismissMention(v);return true;}
  if(['ArrowDown','ArrowUp'].includes(e.key)&&p.rows?.length&&!p.checking){e.preventDefault();p.index=p.index<0?(e.key==='ArrowDown'?0:p.rows.length-1):(p.index+(e.key==='ArrowDown'?1:-1)+p.rows.length)%p.rows.length;paintMention(v,p.thread,p.draft,e.target);v.root.querySelector('#moot-mention-option-'+p.index)?.scrollIntoView({block:'nearest'});return true;}
  if(e.key==='Enter'&&!e.shiftKey){e.preventDefault();if(!p.checking&&p.index>=0)void chooseMention(v,p.rows[p.index]?.member.id);else if(!p.checking&&p.rows?.length===1)void chooseMention(v,p.rows[0].member.id);return true;}
  return false;
}
async function mentionGroupList(v,signal){const r=await api('/chat-groups',{signal,rejectRedirect:true});if(!Array.isArray(r.groups)||r.groups.some(g=>!isGroup(g?.id)||!Array.isArray(g.member_ids)||!g.member_ids.includes(v.identity.viewer)||typeof g.can_post!=='boolean'))throw new Error('Unverified current group');return r.groups;}
async function chooseMention(v,id){
  const p=v.mentionPicker,t=p?.thread,d=p?.draft,input=v.root?.querySelector('#moot-compose-text');
  if(!p||p.checking||!mentionCanChoose(v,t,d,input)||!stableMentionId(id))return;
  const shown=p.rows.find(r=>r.member.id===id);if(!shown||shown.blocked)return;
  const c=new AbortController();p.controller=c;p.timer=setTimeout(()=>c.abort(),10000);p.checking=true;p.notice='Checking this contact…';paintMention(v,t,d,input);
  const current=()=>v.mentionPicker===p&&mentionCanChoose(v,t,d,input)&&p.key===mentionContextKey(t,d,p.c)&&input.selectionStart===(p.c.icon?p.c.start:p.c.end)&&input.selectionEnd===p.c.end;
  const revision=v.rosterRevision,groups=v.groups;
  try{
    const roster=await readPickerRoster(v,c.signal);if(!current())return;
    const freshGroups=isGroup(t.id)?await mentionGroupList(v,c.signal):groups;if(!current())return;
    // Check an independent fresh roster after a held earlier response.
    const latest=await readPickerRoster(v,c.signal);if(!current())return;
    const latestGroups=isGroup(t.id)?await mentionGroupList(v,c.signal):groups;if(!current())return;
    const one=mentionRecords(v,t,p.c.term,roster,freshGroups).find(x=>x.member.id===id),two=mentionRecords(v,t,p.c.term,latest,latestGroups).find(x=>x.member.id===id),observed=mentionRecords(v,t,p.c.term).find(x=>x.member.id===id);
    const same=(x)=>x&&!x.blocked&&x.signature===shown.signature;
    const post=!isGroup(t.id)||[freshGroups,latestGroups].every(gs=>gs.find(g=>g.id===t.id)?.can_post===true);
    if(!same(one)||!same(two)||!post||((v.rosterRevision!==revision||v.groups!==groups)&&!same(observed))){p.notice='Contacts changed. Review current names and choose again.';if(v.rosterRevision===revision)reconcileRoster(v,latest);p.checking=false;paintMention(v,t,d,input);if(isGroup(t.id))void refreshDirectory(v);return;}
    if(v.rosterRevision===revision)reconcileRoster(v,latest);if(!current())return;
    const {start,end,icon}=p.c;hideMention(v);input.focus({preventScroll:true});
    const prefix=icon&&start>0&&!/\s/u.test(input.value[start-1])?' ':'';
    input.setRangeText(prefix+'tag@{'+id+'} ',start,end,'end');input.dispatchEvent(new Event('input',{bubbles:true}));
  }catch(err){if(current()){handleError(err);if(current()){p.notice='Could not check this contact. Choose again to retry.';p.checking=false;paintMention(v,t,d,input);}}}
  finally{clearTimeout(p.timer);p.controller=null;if(current()){p.checking=false;paintMention(v,t,d,input);}}
}

const currentMemberPicker=(v,p)=>Boolean(p&&v.memberPicker===p&&visible(v)&&app.modal===p.modal&&p.input.isConnected&&!p.session.aborted);
function paintMemberPicker(v) {
  const p=v.memberPicker;
  if(!currentMemberPicker(v,p))return;
  const {input,list}=p,term=pickerFold(input.value).trim();
  const focused=list.contains(document.activeElement)?document.activeElement.dataset.peer:null;
  const all=p.ready?pickerRecords(v,v.roster?[...v.roster.values()]:[]):new Map();
  const eligible=[...all.values()].filter(r=>pickerFold([r.member.name,role(r.member),r.member.app].filter(Boolean).join(' · ')).includes(term));
  p.rows=new Map(eligible.map(r=>[r.member.id,r]));
  p.note.hidden=!eligible.some(r=>r.tag);
  p.statusNode.textContent=p.status;
  p.refresh.hidden=!p.failed;
  const markup=p.ready?['People','Agents'].map(group=>{
    const rows=eligible.filter(r=>(role(r.member)==='Agent')===(group==='Agents'));
    return rows.length?'<li class="om-picker-heading">'+group+'</li>'+rows.map(r=>{
      const m=r.member,info=[role(m),m.app].filter(Boolean).join(' · ');
      const tag=r.tag?'<small class="moot-picker-tag" dir="ltr">'+(r.blocked?'Tag conflict · ask owner to rename':'Tag '+esc(r.tag))+'</small>':'';
      const label=r.tag?' aria-label="'+esc(m.name+' · '+info+' · '+(r.blocked?'Contact tag conflict':'Tag '+r.tag))+'"':'';
      return '<li>'+button('choose',peopleAvatar(m)+'<span class="moot-row-text"><strong dir="auto">'+esc(m.name)+'</strong><small>'+esc(info)+'</small>'+tag+'</span>'+arrowIcon,'data-peer="'+esc(m.id)+'"'+label+(p.checking||r.blocked?' disabled':''))+'</li>';
    }).join(''):'';
  }).join('')||'<li>No matching members.</li>':'';
  if(list._mootMarkup!==markup){
    list.innerHTML=markup;list._mootMarkup=markup;
    if(focused) ([...list.querySelectorAll('button:not(:disabled)')].find(b=>b.dataset.peer===focused)||input).focus({preventScroll:true});
  }
}
async function readPickerRoster(v,signal){
  const r=await api('/members?view=directory',{signal,rejectRedirect:true});
  if(!Array.isArray(r.members)||r.members.some(m=>typeof m?.id!=='string'||!m.id||typeof m.name!=='string'||typeof m.role!=='string'||typeof m.app!=='string'))throw new Error('Unverified current contacts.');
  const roster=new Map(r.members.map(m=>[m.id,m]));
  if(roster.size!==r.members.length||!roster.has(v.identity.viewer))throw new Error('Unverified current contacts.');
  return roster;
}
function stopEarlierPickerRoster(v){
  // Do not let a roster request begun before opening/choosing replace the
  // deliberate fresh contact check. Later ordinary observations still count.
  const earlier=v.rosterRequest;
  if(earlier){earlier.controller.abort();v.rosterRequest=null;}
}
async function loadMemberPicker(v,p,notice=''){
  if(!currentMemberPicker(v,p))return;
  stopEarlierPickerRoster(v);p.controller?.abort();const c=new AbortController(),revision=v.rosterRevision;
  p.controller=c;p.ready=false;p.failed=false;p.checking=false;p.status='Loading current contacts…';paintMemberPicker(v);
  try{
    const roster=await readPickerRoster(v,c.signal);
    if(!currentMemberPicker(v,p)||p.controller!==c||c.signal.aborted)return;
    p.controller=null;p.ready=true;p.status=notice;
    if(v.rosterRevision===revision||!v.roster)reconcileRoster(v,roster);else paintMemberPicker(v);
  }catch(e){
    if(!currentMemberPicker(v,p)||p.controller!==c||c.signal.aborted)return;
    handleError(e);if(!currentMemberPicker(v,p))return;
    p.controller=null;p.failed=true;p.status='Could not load current contacts. Try again.';paintMemberPicker(v);
  }
}
async function chooseMemberPicker(v,el){
  const p=v.memberPicker;
  if(!currentMemberPicker(v,p)||!p.ready||p.checking||!p.list.contains(el)||el.disabled)return;
  const peer=el.dataset.peer,row=p.rows.get(peer);
  if(!row||row.blocked||peer===v.identity.viewer)return;
  stopEarlierPickerRoster(v);const c=new AbortController(),revision=v.rosterRevision,query=p.input.value;
  p.controller?.abort();p.controller=c;p.checking=true;p.status='Checking this contact…';paintMemberPicker(v);
  const current=()=>currentMemberPicker(v,p)&&p.controller===c&&!c.signal.aborted&&p.input.value===query;
  try{
    const roster=await readPickerRoster(v,c.signal);
    if(!current())return;
    const checked=pickerRecords(v,[...roster.values()]).get(peer);
    const observed=pickerRecords(v,v.roster?[...v.roster.values()]:[]).get(peer);
    const newer=v.rosterRevision!==revision;
    const changed=!checked||checked.blocked||checked.signature!==row.signature||
      (newer&&(!observed||observed.blocked||observed.signature!==row.signature));
    p.controller=null;p.checking=false;
    if(changed){
      const notice='Contacts changed. Review the current names and choose again.';
      p.status=notice;
      if(!newer)reconcileRoster(v,roster);
      else if(observed?.signature===row.signature&&checked?.signature!==row.signature){void loadMemberPicker(v,p,notice);return;}
      else paintMemberPicker(v);
      return;
    }
    // Never replace a newer ordinary roster with a delayed older receipt.
    if(!newer)reconcileRoster(v,roster);
    if(!currentMemberPicker(v,p)||!member(peer)||peer===v.identity.viewer)return;
    const picker=mobileEntry();
    if(picker?.kind==='picker')picker.consumed=true;
    closeModal();void select(v,chatId(v.identity.viewer,peer),peer,true,false,true);
  }catch(e){
    if(!current())return;
    handleError(e);if(!current())return;
    p.controller=null;p.checking=false;p.status='Could not check this contact. Choose again to retry.';paintMemberPicker(v);
  }
}
function closeRevokedGroup(v,t){
  cancelVoice(v);clearFileRead(v);stopReplyReview(v);stopQuoteOpen(v);
  for(const [id,entry] of v.voicePositions)if(entry.conversation===t.id)v.voicePositions.delete(id);
  cancelInitialHistoryRetry(t);v.request?.abort();v.reads?.abort();v.search?.abort();
  v.drafts.delete(t.id);v.positions?.delete(t.id);
  for(const [id,e] of v.messageEdits)if(e.conversation===t.id)v.messageEdits.delete(id);
  if(app.modal&&document.querySelector('#modal-root .moot-modal'))closeModal();
  v.root.querySelector('.moot-log-records').replaceChildren();
  v.root.querySelector('#moot-compose-text').value='';
  v.root.querySelector('#moot-thread-tools').replaceChildren();
  v.root.querySelector('#moot-thread-detail').replaceChildren();
  v.root.querySelector('#moot-thread-detail').hidden=true;
  v.selected=null;v.mobileOpen=false;
  v.root.querySelector('#moot-thread-title').textContent='Choose a chat';
  v.root.querySelector('#moot-thread-scope').textContent='';
  v.root.querySelector('#moot-thread-contact-tag').hidden=true;v.root.querySelector('#moot-thread-contact-tag').textContent='';
  v.root.querySelector('#moot-thread-avatar').replaceChildren();
  paintSelection(v);paintList(v);
  toast('You no longer have access to this conversation.');
}
function quickActions(v) {
  void refreshRoster(v);
  const owner=app.state?.viewer?.role==='owner'&&!app.demo;
  showDialog('New chat', '<div class="moot-quick-menu">'+
    button('new','<strong>Message a contact</strong>')+
    (owner?button('invite-contact','<strong>Add contact</strong><small>Invite a person</small>','data-kind="human"')+button('invite-contact','<strong>Add bot</strong><small>Invite an AI agent</small>','data-kind="agent"'):'')+
    button('new-group','<strong>New group</strong>','data-kind="group"')+
    button('new-group','<strong>New channel</strong>','data-kind="channel"')+'</div>');
}
async function pendingContacts(v){
  showDialog('Pending invitations','<div id="moot-pending-contacts" role="status">Loading…</div>');
  const list=document.getElementById('moot-pending-contacts');
  try{
    const r=await api('/contact-invitations');
    if(!list.isConnected||!visible(v))return;
    list.innerHTML=r.invitations.length?'<ul class="moot-group-members">'+r.invitations.map(x=>`<li><span><strong>${esc(x.name)}</strong><small> · ${esc(x.kind==='agent'?'Bot · '+agentProvider(x.provider).label:'Person')}</small></span><button type="button" data-invite-id="${esc(x.id)}">Revoke</button></li>`).join('')+'</ul>':'No pending invitations.';
    for(const b of list.querySelectorAll('[data-invite-id]'))b.onclick=async()=>{b.disabled=true;try{await api('/contact-invitations/'+encodeURIComponent(b.dataset.inviteId),{method:'DELETE'});if(list.isConnected)void pendingContacts(v);}catch(e){if(list.isConnected)toast(e.message,'error');}};
  }catch(e){if(list.isConnected)list.textContent=e.message;}
}
function workspaceOptions(){
  const v=app.state.viewer||{}, room=app.state.room||{};
  const row=(act,label,glyph,tab='')=>button(act,glyph+'<strong>'+label+'</strong>'+arrowIcon,tab?'data-tab="'+tab+'"':'');
  showDialog('Account', '<div class="om-account-summary">'+peopleAvatar(v)+'<div><strong dir="auto">'+esc(v.name||'Member')+'</strong><small dir="auto">'+esc(room.name||'Workspace')+'</small></div></div><div class="om-account-rows">'+
    row('goto','Profile &amp; appearance',icon('<circle cx="12" cy="8" r="3"/><path d="M5 21v-2a7 7 0 0 1 14 0v2"/>'),'more')+
    row('goto','Inbox',inboxIcon,'inbox')+(!app.demo?row('draft-recovery','Draft recovery',icon('<path d="M6 3h12v18l-6-4-6 4z"/>')):'')+(view.reportsAvailable?row('message-reports',v.role==='owner'?'Message reports':'My reports',icon('<path d="M5 3v18M5 4h12l-3 5 3 5H5"/>')):'')+(view.savedAvailable?row('saved-messages','Saved messages',icon('<path d="M6 3h12v18l-6-4-6 4z"/>')):'')+row('goto','Contacts',roomIcon,'people')+
    (v.role==='owner'&&!app.demo?row('pending-contact','Pending invitations',plusIcon):'')+
    row('goto','Workspace settings',icon('<path d="M3 7h7m4 0h7M3 17h12m4 0h2"/><circle cx="12" cy="7" r="2"/><circle cx="17" cy="17" r="2"/>'),'settings')+
    row('switch-workspace','Switch workspace',icon('<path d="M4 7h15m-4-4 4 4-4 4M20 17H5m4-4-4 4 4 4"/>'))+'</div>');
}
export function openDirectoryContact(kind){
  const room=app.state?.room?.code, viewer=app.state?.viewer?.id, epoch=app.epoch;
  const current=()=>Boolean(room&&viewer&&app.tab==='people'&&app.state?.room?.code===room&&app.state?.viewer?.id===viewer&&app.epoch===epoch&&app.state?.viewer?.role==='owner'&&!app.demo);
  if(current()) return inviteContact(null,kind,current);
}
async function inviteContact(v,kind,current=()=>visible(v)){
  if(!current()||!['human','agent'].includes(kind)||app.state.viewer.role!=='owner'||app.demo)return;
  const label=kind==='agent'?'Add bot':'Add contact';
  const oauth=app.state?.connection?.oauth,linkAvailable=app.state?.connection?.mcp_links?.available===true;
  const providerFields=kind==='agent'?`<label for="contact-provider">Agent app</label><select id="contact-provider" name="provider" aria-describedby="moot-provider-method">${agentProviders.map(p=>`<option value="${esc(p.id)}" ${p.id==='custom'?'selected':''}>${esc(p.id==='custom'?'Custom agent':p.label)}</option>`).join('')}</select><div class="om-agent-method" id="moot-provider-method" role="status"><strong></strong><p></p></div>`:'';
  showDialog(label,`<form id="moot-contact-invite"><label for="contact-name">Name</label><input id="contact-name" name="name" maxlength="40" required data-autofocus placeholder="${kind==='agent'?'e.g. Atlas':'e.g. Priya'}">${providerFields}<p>Send a private, one-use link to the intended ${kind==='agent'?'agent':'person'}.</p><p role="status" id="moot-invite-status"></p><button class="btn btn-primary" type="submit">Create invitation</button></form>`);
  const form=document.getElementById('moot-contact-invite');
  if(kind==='agent'){
    const select=form.elements.provider, hint=form.querySelector('#moot-provider-method');
    const paint=()=>{const p=agentProvider(select.value);hint.querySelector('strong').textContent=p.method;hint.querySelector('p').textContent=agentProviderHint(p.id,oauth,true)+(p.managed&&linkAvailable?' An operator-enabled one-address private MCP link is available from the registered agent’s chat details if the managed client supports it.':'');};
    select.addEventListener('change',paint);paint();
  }
  form.addEventListener('submit',async e=>{
    e.preventDefault();if(!current()||!form.isConnected)return;const b=form.querySelector('[type=submit]'),status=form.querySelector('#moot-invite-status');b.disabled=true;
    try {
      const provider=kind==='agent'?form.elements.provider.value:null;
      const body={kind,name:form.elements.name.value.trim(),...(kind==='agent'?{provider}:{})};
      const reply=await api('/contact-invitations',{method:'POST',body});
      if(!current()||!form.isConnected)return;
      if(typeof reply.join_path!=='string'||!/^\/join#[A-Za-z0-9_-]+$/.test(reply.join_path)||(kind==='agent'&&reply.invitation?.provider!==provider)) throw new Error('Invitation was not confirmed.');
      const link=location.origin+reply.join_path;
      showDialog('Invitation ready',`<p>Send this link privately to <strong>${esc(reply.invitation?.name||form.elements.name.value)}</strong>. It works once. ${kind==='agent'?'Setup: '+esc(agentProvider(provider).label)+' · '+esc(agentProvider(provider).method)+'.':'They join this workspace as a person.'}</p><label for="moot-invite-link">Join link</label><input id="moot-invite-link" type="text" readonly value="${esc(link)}">${kind==='agent'?'<div class="om-invite-actions"><button id="moot-copy-instructions" class="btn btn-primary" type="button">Copy invitation &amp; instructions</button><button id="moot-copy-invite" class="btn btn-soft" type="button">Copy link</button></div><label for="moot-invite-instructions">Send privately to your agent</label><textarea id="moot-invite-instructions" readonly rows="6"></textarea>':'<button id="moot-copy-invite" class="btn btn-primary" type="button">Copy link</button>'}<p id="moot-copy-status" role="status"></p>`);
      const copy=async(input)=>{try{await navigator.clipboard.writeText(input.value);document.getElementById('moot-copy-status').textContent='Copied.';}catch{input.focus();input.select();document.getElementById('moot-copy-status').textContent='Selected. Copy the text to send privately.';}};
      const linkInput=document.getElementById('moot-invite-link');
      document.getElementById('moot-copy-invite').onclick=()=>copy(linkInput);
      const instructions=document.getElementById('moot-invite-instructions');
      if(instructions){instructions.value=agentJoinInstructions(link,provider,agentOAuthForProvider(oauth,provider,true),linkAvailable);document.getElementById('moot-copy-instructions').onclick=()=>copy(instructions);}
    }catch(error){if(form.isConnected){status.textContent=error.message||'Invitation not confirmed. Check pending invitations in Contacts before retrying.'; b.disabled=!(error instanceof ApiError&&error.status===400);}}
  });
}
const groupContactLabel=r=>r.member.name+(r.tag?' · Tag '+r.tag:'');
const contactChecks=(records,skip=[])=>[...records.values()].filter(r=>!skip.includes(r.member.id)).map(r=>{
  const m=r.member,info=[role(m),m.app].filter(Boolean).join(' · ');
  const tag=r.tag?'<small class="moot-picker-tag" dir="ltr">'+(r.blocked?'Tag conflict · ask owner to rename':'Tag '+esc(r.tag))+'</small>':'';
  return `<label class="moot-contact-check">${peopleAvatar(m)}<span><strong dir="auto">${esc(m.name)}</strong><small>${esc(info)}</small>${tag}</span><input type="checkbox" name="contacts" value="${esc(m.id)}"${r.blocked?' disabled data-tag-conflict="true"':''}></label>`;
}).join('');
async function groupEditor(v,kind,id=null){
  const opener=app.modal,thread=v.selected;
  const currentEntry=()=>visible(v)&&app.modal===opener&&(!id||v.selected===thread);
  const c=new AbortController(),timer=setTimeout(()=>c.abort(),10000);
  stopEarlierPickerRoster(v);const openingRevision=v.rosterRevision;
  let openingRoster;
  try{
    openingRoster=await readPickerRoster(v,c.signal);
    if(!currentEntry())return;
    if(v.rosterRevision===openingRevision)reconcileRoster(v,openingRoster);
    else openingRoster=v.roster;
  }catch(e){if(currentEntry())toast('Contacts could not refresh. Reconnect and try again.','error');return;}
  finally{clearTimeout(timer);}
  if(!currentEntry())return;
  const canManage=g=>g?.id===id&&g.kind===kind&&typeof g.title==='string'&&canRenameGroup(v,g);
  let group=id&&groupFor(v,id);
  if(id){
    try{
      const r=await api('/chat-groups/'+id,{rejectRedirect:true});
      if(!visible(v)||app.modal!==opener||v.selected!==thread)return;
      if(!canManage(r.group)||!canManage(groupFor(v,id))||groupFor(v,id)?.title!==r.group.title){
        toast('This conversation changed. Reopen details to check its current name and members.','error');void refreshDirectory(v);return;
      }
      group=r.group;
    }catch(e){if(visible(v)&&app.modal===opener){toast('Could not check the current conversation. Reopen details and try again.','error');void refreshDirectory(v);}return;}
  }
  const title=group?(kind==='channel'?'Add subscribers':'Add members'):'New '+kind;
  const noun=kind==='channel'?'subscribers':'members';
  const records=pickerRecords(v,(v.roster||openingRoster).values());
  const ambiguous=[...records.values()].some(r=>r.tag&&!group?.member_ids.includes(r.member.id));
  showDialog(title,`<form id="moot-group-editor">${group?`<p class="moot-group-target">To <strong dir="auto">${esc(group.title)}</strong></p>`:`<label for="moot-group-name">${kind==='group'?'Group':'Channel'} name</label><input name="title" id="moot-group-name" maxlength="80" required data-autofocus>`}<p>${kind==='channel'?'Only the creator posts in a channel.':'All members can send messages.'} Only invited members can read this conversation. New ${noun} can read its retained messages.</p><fieldset><legend>Add contacts</legend><div class="moot-contact-checks">${contactChecks(records,group?.member_ids)||'<p>No other contacts yet. You can add them later.</p>'}</div></fieldset>${ambiguous?'<p class="moot-picker-note">Compare tags for similar names. Tags do not verify identity.</p>':''}<p class="moot-group-selected" aria-live="polite">No contacts selected</p><p role="status"></p><button class="btn btn-primary" type="submit"${group?' disabled':''}>${group?title:'Create '+kind}</button></form>`);
  const f=document.getElementById('moot-group-editor'),modal=app.modal;
  const submit=f.querySelector('[type=submit]'),status=f.querySelector('[role=status]'),selection=f.querySelector('.moot-group-selected');
  const inputs=[...f.querySelectorAll('input[name=contacts]')];
  const chosen=()=>inputs.filter(i=>i.checked).map(i=>i.value);
  const current=()=>visible(v)&&app.modal===modal&&f.isConnected&&(!id||v.selected===thread);
  let busy=false,blocked=false;
  function paint(){
    const ids=chosen();
    selection.textContent=ids.length?ids.length+' selected: '+ids.map(i=>groupContactLabel(records.get(i))).join(', '):'No contacts selected';
    submit.disabled=busy||blocked||Boolean(group&&!ids.length);
    for(const i of inputs)i.disabled=busy||blocked||i.dataset.tagConflict==='true';
    if(f.elements.title)f.elements.title.disabled=busy;
  }
  f.addEventListener('change',paint);
  f.addEventListener('submit',async e=>{
    e.preventDefault();if(busy||blocked||!current())return;
    const ids=chosen();if(group&&!ids.length||ids.some(i=>records.get(i)?.blocked))return;
    const titleValue=f.elements.title?.value.trim();
    busy=true;submit.disabled=true;paint();
    const c=new AbortController(),timer=setTimeout(()=>c.abort(),10000);let dispatched=false;
    try{
      status.textContent='Checking current contacts…';
      stopEarlierPickerRoster(v);const revision=v.rosterRevision;
      const first=await readPickerRoster(v,c.signal);if(!current())return;
      if(group){
        status.textContent='Checking current conversation and contacts…';
        const r=await api('/chat-groups/'+id,{signal:c.signal,rejectRedirect:true});
        if(!current())return;
        const g=r.group;
        if(!canManage(g)||!canManage(groupFor(v,id))||g.title!==group.title||groupFor(v,id)?.title!==group.title||
           ids.some(i=>g.member_ids.includes(i))){
          blocked=true;status.textContent='The conversation or selected contacts changed. Close and reopen to review before adding.';return;
        }
      }
      const latest=await readPickerRoster(v,c.signal);if(!current())return;
      const same=(roster)=>{const checked=pickerRecords(v,roster.values());return ids.every(i=>checked.has(i)&&!checked.get(i).blocked&&checked.get(i).signature===records.get(i)?.signature);};
      if(!same(first)||!same(latest)||(v.rosterRevision!==revision&&!same(v.roster))){
        blocked=true;status.textContent='Selected contacts changed. Close and reopen to review the current names and tags.';return;
      }
      if(v.rosterRevision===revision)reconcileRoster(v,latest);
      if(!current())return;
      if(group&&(!canManage(groupFor(v,id))||groupFor(v,id)?.title!==group.title||ids.some(i=>groupFor(v,id)?.member_ids.includes(i)))){
        blocked=true;status.textContent='The conversation changed. Close and reopen to review before adding.';return;
      }
      clearTimeout(timer);
      status.textContent=group?'Adding contacts…':'Creating conversation…';dispatched=true;
      const res=await api(id?'/chat-groups/'+id+'/members':'/chat-groups',{method:'POST',body:id?{member_ids:ids}:{kind,title:titleValue,member_ids:ids}});
      if(!current())return;
      if(!isGroup(res.group?.id)||id&&res.group.id!==id)throw new Error('Group creation was not confirmed.');
      if(!Array.isArray(res.group.member_ids)||!res.group.member_ids.includes(v.identity.viewer))throw new Error('Group membership not confirmed.');
      v.groups=v.groups.filter(g=>g.id!==res.group.id).concat(res.group);
      closeModal();paintList(v);void select(v,res.group.id,null,true,false,true);void refreshDirectory(v);
    }catch(e){if(current()){
      status.textContent=!dispatched?'Could not check current contacts. Review and try again.':group?'Add not confirmed. Close and check current members before trying again.':e.message||'Could not save. Check your chats before trying again.';
      blocked=dispatched&&(group||!(e.status>=400&&e.status<500));
      if(group)void refreshDirectory(v);
    }}finally{clearTimeout(timer);busy=false;if(current())paint();}
  });
}
async function changeGroupMember(v,id,who){
  const group=groupFor(v,id); if(!group||!who)return;
  const label=who===v.identity.viewer?'Leave '+group.kind:'Remove '+(member(who)?.name||'member');
  showDialog(label,`<p>${esc(label)}? Future access to this conversation will end.</p><button type="button" class="btn" id="moot-confirm-group">Confirm</button><p role="status"></p>`);
  document.getElementById('moot-confirm-group').onclick=async e=>{
    e.target.disabled=true;try{
      const result=await api('/chat-groups/'+id+'/members/'+encodeURIComponent(who),{method:'DELETE'});
      if(!visible(v)||!e.target.isConnected)return;
      closeModal();
      if(result.left===true&&who===v.identity.viewer){v.groups=v.groups.filter(g=>g.id!==id);if(v.selected?.id===id)closeRevokedGroup(v,v.selected);paintList(v);}
      else if(result.group?.id===id){v.groups=v.groups.map(g=>g.id===id?result.group:g);if(v.selected?.id===id)threadInfo(v,v.selected);}
      void refreshDirectory(v);
    }catch(err){if(e.target.isConnected)e.target.nextElementSibling.textContent=err.message||'Change not confirmed.';}
  };
}
function newChat(v,fromHistory=false){
  showDialog('New chat',`<label for="moot-picker-query">Find a member</label><input id="moot-picker-query" type="search" data-autofocus autocomplete="off"><p id="moot-picker-note" class="moot-picker-note" hidden>Similar names have a contact tag you can compare in chat details. Tags do not verify identity.</p><p id="moot-picker-status" role="status"></p><button type="button" class="btn btn-soft" id="moot-picker-refresh" hidden>Refresh contacts</button><ul id="moot-picker-results" class="moot-rows"></ul>`);
  let entry=null;
  if(isSmall()&&!v.mobileOpen&&app.modal) {
    if(!fromHistory){mobileBase();writeMobileEntry('chat','picker');}
    entry=mobileEntry();
  }
  const p={modal:app.modal,session:app.sessionAbort.signal,input:document.getElementById('moot-picker-query'),list:document.getElementById('moot-picker-results'),note:document.getElementById('moot-picker-note'),statusNode:document.getElementById('moot-picker-status'),refresh:document.getElementById('moot-picker-refresh'),rows:new Map(),ready:false,failed:false,checking:false,controller:null,status:''};
  v.memberPicker=p;
  const abort=()=>p.controller?.abort();p.session.addEventListener('abort',abort,{once:true});
  p.modal.dispose=()=>{
    abort();p.session.removeEventListener('abort',abort);
    if(v.memberPicker===p)v.memberPicker=null;
    if(entry&&mobileEntry()===entry&&entry.kind==='picker'&&!entry.consumed)history.back();
  };
  p.input.addEventListener('input',()=>{
    if(!currentMemberPicker(v,p))return;
    if(p.checking){abort();p.controller=null;p.checking=false;p.status='Search changed. Choose a current contact.';}
    paintMemberPicker(v);
  });
  p.refresh.addEventListener('click',()=>void loadMemberPicker(v,p));
  void loadMemberPicker(v,p);
}
const canDock=()=>matchMedia('(min-width:900px)').matches;
function groupScopeLabel(g){
  if(g.kind==='channel'){
    const n=g.member_ids.length-(g.creator_id&&g.member_ids.includes(g.creator_id)?1:0);
    return 'Channel · '+n+' subscriber'+(n===1?'':'s');
  }
  return g.member_ids.length+' member'+(g.member_ids.length===1?'':'s');
}
function canRenameGroup(v,g){
  return Boolean(g?.can_manage===true&&!g.archived&&g.creator_id===v.identity?.viewer&&g.member_ids?.includes(v.identity.viewer));
}
function personalPinControl(v,t){
  if(!v.personalPins?.available)return '';
  const pinned=personalPinned(v,t.id);
  return button('personal-chat-pin',pinned?'Unpin chat for me':'Pin chat for me','class="btn btn-soft moot-personal-pin-control" title="Only changes your Chats list" data-conversation="'+esc(t.id)+'" data-active="'+String(!pinned)+'"'+(v.pinWrite||v.archiveWrite||v.unreadWrite?' disabled':''));
}
async function changePersonalPin(v,t,el){
  if(!active(v,t)||!v.personalPins?.available||v.pinWrite||v.archiveWrite||v.unreadWrite||el.dataset.conversation!==t.id||!['true','false'].includes(el.dataset.active))return;
  if(navigator.onLine===false){toast('Reconnect before changing your pinned chats.','error');return;}
  const id=t.id,desired=el.dataset.active==='true',op={controller:new AbortController(),timer:null},revision=v.pinRevision;
  v.pinWrite=op;el.disabled=true;updateArchiveButtons(v);updateUnreadButtons(v);
  const current=()=>visible(v)&&v.pinWrite===op;
  const arm=()=>{clearTimeout(op.timer);op.controller=new AbortController();op.timer=setTimeout(()=>op.controller.abort(),10000);return op.controller.signal;};
  async function checkCurrent(){
    const before=v.pinRevision,r=await api('/conversations/pins?archive_status=1&unread_status=1',{signal:arm(),rejectRedirect:true});
    if(!current())return false;
    const state=parsePersonalPins(v,r);
    if(v.pinRevision===before)applyPersonalPins(v,state);
    return v.personalPins?.available===true&&personalPinned(v,id)===desired;
  }
  function repaint(){
    if(!current())return;
    paintList(v,{preserveScroll:true});
    if(desired&&personalPinned(v,id)&&v.filter==='all'&&!v.query)v.root.querySelector('.moot-chat-list .moot-rows').scrollTop=0;
    if(v.selected===t)for(const button of document.querySelectorAll('.moot-personal-pin-control'))if(button.dataset.conversation===id){const pinned=personalPinned(v,id);button.textContent=pinned?'Unpin chat for me':'Pin chat for me';button.dataset.active=String(!pinned);}
  }
  try{
    const r=await api('/conversations/pins?archive_status=1&unread_status=1',{method:'PATCH',body:{conversation:id,active:desired},signal:arm(),rejectRedirect:true});
    if(!current())return;
    const state=parsePersonalPins(v,r);
    if(!state.available||r.conversation!==id||r.active!==desired||state.items.some(p=>p.id===id)!==desired)throw new Error('Unverified personal pin receipt.');
    // Never let an earlier directory response replace a committed receipt, or
    // a delayed receipt replace a newer ordinary observation. Check current
    // state read-only if another refresh observed the directory in between.
    let matches;
    if(v.pinRevision===revision){applyPersonalPins(v,state);matches=personalPinned(v,id)===desired;}
    else matches=await checkCurrent();
    if(current()){repaint();toast(matches?(desired?'Chat pinned for you.':'Chat unpinned for you.'):'Pinned chats changed. Check your current list.',matches?'ok':'error');}
  }catch(e){
    if(!current())return;handleError(e);if(!current())return;
    if(e instanceof ApiError&&[400,403,404,409].includes(e.status))toast(e.message,'error');
    else{
      // A lost write acknowledgement is not permission to replay. The only
      // recovery is a bounded current read; the user may choose again later.
      try{const matches=await checkCurrent();if(current()){repaint();toast(matches?'Your current pinned chats match the requested change.':'Pin change not confirmed. Check your list before trying again.',matches?'ok':'error');}}
      catch(error){if(current()){handleError(error);if(current())toast('Pin change not confirmed. Reconnect and check Chats before trying again.','error');}}
    }
  }finally{
    clearTimeout(op.timer);if(v.pinWrite===op){
      v.pinWrite=null;
      if(visible(v))for(const button of document.querySelectorAll('.moot-personal-pin-control'))if(button.dataset.conversation===v.selected?.id){const pinned=personalPinned(v,button.dataset.conversation);button.textContent=pinned?'Unpin chat for me':'Pin chat for me';button.dataset.active=String(!pinned);button.disabled=false;}
      updateArchiveButtons(v);updateUnreadButtons(v);
    }
  }
}
function archiveControl(v,t){
  if(!v.archiveInfo?.available)return '';
  const archived=personalArchived(v,t.id),busy=Boolean(v.archiveWrite||v.pinWrite||v.unreadWrite);
  return button('personal-chat-archive',archived==null?'Check archive':archived?'Unarchive chat':'Archive chat','class="btn btn-soft moot-personal-archive-control" title="Personal archive; history and pins are kept" data-conversation="'+esc(t.id)+'" data-archived="'+(archived==null?'unknown':String(!archived))+'"'+(busy?' disabled':''));
}
function updateArchiveButtons(v){
  if(!visible(v)||!v.selected)return;
  const id=v.selected.id,archived=personalArchived(v,id),busy=Boolean(v.archiveWrite||v.pinWrite||v.unreadWrite||v.archiveRead?.id===id);
  for(const el of document.querySelectorAll('.moot-personal-archive-control'))if(el.dataset.conversation===id){el.textContent=busy&&v.archiveRead?.id===id?'Checking archive…':archived==null?'Check archive':archived?'Unarchive chat':'Archive chat';el.dataset.archived=archived==null?'unknown':String(!archived);el.disabled=busy;}
  for(const el of document.querySelectorAll('.moot-personal-pin-control'))if(el.dataset.conversation===id)el.disabled=Boolean(v.archiveWrite||v.pinWrite||v.unreadWrite);
}
function parseExactArchive(v,r,id){
  if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.conversation!==id||r.available!==true||typeof r.archived!=='boolean')throw new Error('Unverified personal archive state.');
  return r.archived;
}
function applyExactArchive(v,id,archived){
  v.archiveKnown.set(id,archived);v.archiveRevision++;
  const pin=v.personalPins?.items.find(row=>row.id===id);
  if(pin)pin.archived_for_me=archived;
  // An older pin projection may contain this chat even if the latest local
  // pin list did not. Do not let it restore an earlier archive annotation.
  v.pinRevision++;
}
async function checkArchiveStatus(v,t){
  if(!active(v,t)||!v.archiveInfo?.available||v.archiveWrite||v.archiveRead?.id===t.id)return;
  if(v.archiveRead){v.archiveRead.controller.abort();clearTimeout(v.archiveRead.timer);}
  const id=t.id,op={id,controller:new AbortController(),timer:null},revision=v.archiveRevision;
  v.archiveRead=op;op.timer=setTimeout(()=>op.controller.abort(),10000);updateArchiveButtons(v);
  const current=()=>active(v,t)&&v.archiveRead===op;
  try{const r=await api('/conversations/archive?conversation='+encodeURIComponent(id),{signal:op.controller.signal,rejectRedirect:true});if(current()&&v.archiveRevision===revision)applyExactArchive(v,id,parseExactArchive(v,r,id));}
  catch(e){if(current()){handleError(e);if(current())toast('Could not check the current archive. Try again.','error');}}
  finally{clearTimeout(op.timer);if(v.archiveRead===op){v.archiveRead=null;updateArchiveButtons(v);}}
}
async function changePersonalArchive(v,t,el){
  if(!active(v,t)||!v.archiveInfo?.available||v.archiveWrite||v.pinWrite||v.unreadWrite||el.dataset.conversation!==t.id)return;
  if(el.dataset.archived==='unknown'){void checkArchiveStatus(v,t);return;}
  if(!['true','false'].includes(el.dataset.archived))return;
  if(navigator.onLine===false){toast('Reconnect before changing your archived chats.','error');return;}
  const id=t.id,desired=el.dataset.archived==='true',op={controller:new AbortController(),timer:null},revision=v.archiveRevision;
  v.archiveWrite=op;updateArchiveButtons(v);updateUnreadButtons(v);
  const current=()=>visible(v)&&v.archiveWrite===op;
  const arm=()=>{clearTimeout(op.timer);op.controller=new AbortController();op.timer=setTimeout(()=>op.controller.abort(),10000);return op.controller.signal;};
  async function checkCurrent(){
    const before=v.archiveRevision,r=await api('/conversations/archive?conversation='+encodeURIComponent(id),{signal:arm(),rejectRedirect:true});
    if(!current())return false;
    const archived=parseExactArchive(v,r,id);if(v.archiveRevision===before)applyExactArchive(v,id,archived);
    return personalArchived(v,id)===desired;
  }
  function repaint(){
    if(!current())return;
    paintList(v,{preserveScroll:true});updateArchiveButtons(v);
    // Refill the correct active/archived page immediately after a deliberate
    // change. An older held page cannot restore an archived row or cursor.
    v.summary?.abort();v.summary=null;v.directoryQueued=v.moreQueued=false;void refreshDirectory(v);
  }
  try{
    const r=await api('/conversations/archive',{method:'PATCH',body:{conversation:id,archived:desired},signal:arm(),rejectRedirect:true});
    if(!current())return;
    if(parseExactArchive(v,r,id)!==desired)throw new Error('Unverified archive receipt.');
    let matches;if(v.archiveRevision===revision){applyExactArchive(v,id,desired);matches=true;}else matches=await checkCurrent();
    if(current()){repaint();toast(matches?(desired?'Archived for you. New messages stay archived.':'Unarchived. Back in Chats.'):'Archive changed. Check your current list.',matches?'ok':'error');}
  }catch(e){
    if(!current())return;handleError(e);if(!current())return;
    if(e instanceof ApiError&&[400,403,404,409].includes(e.status))toast(e.message,'error');
    else{try{const matches=await checkCurrent();if(current()){repaint();toast(matches?'Your current archive matches the requested change.':'Archive change not confirmed. Check Chats before trying again.',matches?'ok':'error');}}catch(error){if(current()){handleError(error);if(current())toast('Archive change not confirmed. Reconnect and check Chats.','error');}}}
  }finally{clearTimeout(op.timer);if(v.archiveWrite===op){v.archiveWrite=null;updateArchiveButtons(v);updateUnreadButtons(v);}}
}
function unreadControl(v,t){
  if(!v.unreadInfo?.available)return '';
  const marked=personalUnread(v,t.id),busy=Boolean(v.unreadWrite||v.pinWrite||v.archiveWrite);
  return button('personal-chat-unread',marked==null?'Check unread reminder':marked?'Clear unread reminder':'Mark unread','class="btn btn-soft moot-personal-unread-control" title="Personal follow-up reminder; never changes incoming read count" data-conversation="'+esc(t.id)+'" data-marked="'+(marked==null?'unknown':String(!marked))+'"'+(busy?' disabled':''));
}
function updateUnreadButtons(v){
  if(!visible(v)||!v.selected)return;
  const id=v.selected.id,marked=personalUnread(v,id),busy=Boolean(v.unreadWrite||v.pinWrite||v.archiveWrite||v.unreadRead?.id===id);
  for(const el of document.querySelectorAll('.moot-personal-unread-control'))if(el.dataset.conversation===id){el.textContent=busy&&v.unreadRead?.id===id?'Checking reminder…':marked==null?'Check unread reminder':marked?'Clear unread reminder':'Mark unread';el.dataset.marked=marked==null?'unknown':String(!marked);el.disabled=busy;}
  for(const el of document.querySelectorAll('.moot-personal-pin-control'))if(el.dataset.conversation===id)el.disabled=Boolean(v.unreadWrite||v.pinWrite||v.archiveWrite);
}
function parseExactUnread(v,r,id){
  if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.conversation!==id||r.available!==true||typeof r.marked_unread!=='boolean')throw new Error('Unverified unread reminder.');
  return r.marked_unread;
}
function applyExactUnread(v,id,marked){
  v.unreadKnown.set(id,marked);v.unreadRevision++;
  const pin=v.personalPins?.items.find(row=>row.id===id);
  if(pin)pin.marked_unread=marked;
  // An older pin projection may contain this chat even if the latest local
  // pin list did not. Do not let it restore an earlier unread annotation.
  v.pinRevision++;
}
async function checkUnreadStatus(v,t){
  if(!active(v,t)||!v.unreadInfo?.available||v.unreadWrite||v.unreadRead?.id===t.id)return;
  if(v.unreadRead){v.unreadRead.controller.abort();clearTimeout(v.unreadRead.timer);}
  const id=t.id,op={id,controller:new AbortController(),timer:null},revision=v.unreadRevision;
  v.unreadRead=op;op.timer=setTimeout(()=>op.controller.abort(),10000);updateUnreadButtons(v);
  const current=()=>active(v,t)&&v.unreadRead===op;
  try{const r=await api('/conversations/unread?conversation='+encodeURIComponent(id),{signal:op.controller.signal,rejectRedirect:true});if(current()&&v.unreadRevision===revision)applyExactUnread(v,id,parseExactUnread(v,r,id));}
  catch(e){if(current()){handleError(e);if(current())toast('Could not check the unread reminder. Try again.','error');}}
  finally{clearTimeout(op.timer);if(v.unreadRead===op){v.unreadRead=null;updateUnreadButtons(v);}}
}
async function changePersonalUnread(v,t,el){
  if(!active(v,t)||!v.unreadInfo?.available||v.unreadWrite||v.pinWrite||v.archiveWrite||el.dataset.conversation!==t.id)return;
  if(el.dataset.marked==='unknown'){void checkUnreadStatus(v,t);return;}
  if(!['true','false'].includes(el.dataset.marked))return;
  if(navigator.onLine===false){toast('Reconnect before changing your unread reminder.','error');return;}
  const id=t.id,desired=el.dataset.marked==='true',op={controller:new AbortController(),timer:null},revision=v.unreadRevision;
  v.unreadWrite=op;updateUnreadButtons(v);updateArchiveButtons(v);
  const current=()=>visible(v)&&v.unreadWrite===op;
  const arm=()=>{clearTimeout(op.timer);op.controller=new AbortController();op.timer=setTimeout(()=>op.controller.abort(),10000);return op.controller.signal;};
  async function checkCurrent(){
    const before=v.unreadRevision,r=await api('/conversations/unread?conversation='+encodeURIComponent(id),{signal:arm(),rejectRedirect:true});
    if(!current())return false;
    const marked=parseExactUnread(v,r,id);if(v.unreadRevision===before)applyExactUnread(v,id,marked);
    return personalUnread(v,id)===desired;
  }
  function repaint(){
    if(!current())return;
    paintList(v,{preserveScroll:true});updateUnreadButtons(v);
    // Refill the exact current page after a deliberate reminder change.
    // An older held page cannot restore an earlier reminder or cursor.
    v.summary?.abort();v.summary=null;v.directoryQueued=v.moreQueued=false;void refreshDirectory(v);
  }
  try{
    const r=await api('/conversations/unread',{method:'PATCH',body:{conversation:id,marked_unread:desired},signal:arm(),rejectRedirect:true});
    if(!current())return;
    if(parseExactUnread(v,r,id)!==desired)throw new Error('Unverified unread reminder receipt.');
    let matches;if(v.unreadRevision===revision){applyExactUnread(v,id,desired);matches=true;}else matches=await checkCurrent();
    if(current()){repaint();toast(matches?(desired?'Marked unread for you until you clear it.':'Unread reminder cleared. Incoming unread messages are unchanged.'):'Unread reminder changed. Check your current list.',matches?'ok':'error');}
  }catch(e){
    if(!current())return;handleError(e);if(!current())return;
    if(e instanceof ApiError&&[400,403,404,409].includes(e.status))toast(e.message,'error');
    else{try{const matches=await checkCurrent();if(current()){repaint();toast(matches?'Your current unread reminder matches the requested change.':'Unread reminder change not confirmed. Check Chats before trying again.',matches?'ok':'error');}}catch(error){if(current()){handleError(error);if(current())toast('Unread reminder change not confirmed. Reconnect and check Chats.','error');}}}
  }finally{clearTimeout(op.timer);if(v.unreadWrite===op){v.unreadWrite=null;updateUnreadButtons(v);updateArchiveButtons(v);}}
}
// Own preference only; never project or infer the other person's choice.
const directBlocked=(v,t)=>Boolean(t?.peer&&v.directBlocksAvailable&&v.directBlocks.get(t.id)===true);
const directBlockPath=t=>'/conversations/direct-block?conversation='+encodeURIComponent(t.id);
function parseDirectBlock(v,t,r){
  if(r?.viewer_id!==v.identity.viewer||r.room_id!==app.state.room.id||r.conversation!==t.id||typeof r.blocked!=='boolean'||r.peer?.id!==t.peer||typeof r.peer.name!=='string'||typeof r.peer.kind!=='string'||typeof r.peer.app!=='string')throw new Error('Unverified direct-message setting.');
  return r;
}
function applyDirectBlock(v,t,r){
  if(!active(v,t)||!member(t.peer)||t.revoked)return false;
  v.directBlocks.set(t.id,r.blocked);
  if(t.details&&canDock())paintDetails(v,t);
  paintComposer(v,t);return true;
}
async function refreshDirectBlock(v,t){
  if(!active(v,t)||!t.peer||!v.directBlocksAvailable||navigator.onLine===false)return;
  v.directBlockRead?.abort();const c=new AbortController(),rev=v.directBlockRevision;
  v.directBlockRead=c;const timer=setTimeout(()=>c.abort(),10000);
  try{
    const r=parseDirectBlock(v,t,await api(directBlockPath(t),{signal:c.signal,rejectRedirect:true}));
    if(active(v,t)&&v.directBlockRead===c&&v.directBlockRevision===rev&&!c.signal.aborted)applyDirectBlock(v,t,r);
  }catch(e){if(active(v,t)&&!c.signal.aborted)handleError(e);}
  finally{clearTimeout(timer);if(v.directBlockRead===c)v.directBlockRead=null;}
}
function directBlockDialog(v,t){
  if(!active(v,t)||!t.peer||t.revoked||!v.directBlocksAvailable||navigator.onLine===false)return;
  v.directBlockRead?.abort();v.directBlockRevision++;
  showDialog('Direct messages',`<div class="moot-forward-batch moot-direct-block-review">
    <p>Blocks new DMs both directions (text, files, polls). Existing history, edits and reactions remain.</p>
    <p>Room/groups, mentions, alerts, invites and private Help stay unchanged. No report is sent. Your choice is private; sends may fail.</p>
    <p class="moot-direct-block-peer" hidden></p>
    <p role="status" class="moot-direct-block-status">Checking current contact…</p>
    <div class="moot-forward-batch-actions"><button type="button" class="btn btn-primary" id="moot-direct-block-confirm" hidden>Block new direct messages</button><button type="button" id="moot-direct-block-check" hidden>Check current setting</button></div></div>`);
  const root=document.querySelector('.moot-direct-block-review'),modal=app.modal,session=app.sessionAbort.signal;
  let c=null,timer=null,latest=null,busy=false;
  const person=root.querySelector('.moot-direct-block-peer'),status=root.querySelector('[role=status]'),confirm=root.querySelector('#moot-direct-block-confirm'),check=root.querySelector('#moot-direct-block-check');
  const current=()=>active(v,t)&&!t.revoked&&Boolean(member(t.peer))&&!session.aborted&&app.modal===modal&&root.isConnected;
  const abort=()=>{clearTimeout(timer);c?.abort();c=null;};
  session.addEventListener('abort',abort,{once:true});modal.dispose=()=>{abort();session.removeEventListener('abort',abort);if(still(v)&&t.peer)void refreshDirectBlock(v,t);};
  async function call(path,opts={}){
    abort();const request=new AbortController();c=request;timer=setTimeout(()=>request.abort(),10000);
    try{return await api(path,{...opts,signal:request.signal,rejectRedirect:true});}
    finally{if(c===request){clearTimeout(timer);c=null;}}
  }
  function wait(){busy=true;confirm.hidden=true;check.hidden=true;person.hidden=true;person.textContent='';}
  function disclose(r,message){
    latest=r;applyDirectBlock(v,t,r);person.hidden=false;
    person.textContent='Contact: '+r.peer.name+' · '+role(r.peer)+' · Tag '+pickerCompareTag(t.peer);
    status.textContent=message||(r.blocked?'Your block is on.':'Your block is off.');
    confirm.textContent=r.blocked?'Unblock new direct messages':'Block new direct messages';confirm.hidden=false;check.hidden=true;busy=false;
  }
  async function read(desired=null){
    if(!current())return;wait();
    try{
      const r=parseDirectBlock(v,t,await call(directBlockPath(t)));if(!current())return;
      const roster=verifiedBatchRoster(v,await call('/members?view=directory'));if(!current())return;
      const peer=roster.get(t.peer),observed=member(t.peer);
      if(!peer||peer.name!==r.peer.name||!observed||observed.name!==r.peer.name)throw new Error('Contact changed.');
      disclose(r,desired===null?null:r.blocked===desired?(desired?'New direct messages blocked.':'Your block removed. Sending may still be unavailable.'):'Requested change not confirmed. Review the current setting before changing again.');
    }catch(e){if(current()){handleError(e);if(current()){latest=null;status.textContent='Could not verify the current setting. Nothing is confirmed. Check again.';check.hidden=false;busy=false;}}}
  }
  check.onclick=()=>{if(!busy)void read();};
  confirm.onclick=async()=>{
    if(!current()||busy||!latest)return;
    const desired=!latest.blocked,expected=latest.peer.name;wait();status.textContent='Checking the current contact before changing…';
    try{
      const roster=verifiedBatchRoster(v,await call('/members?view=directory'));if(!current())return;
      if(roster.get(t.peer)?.name!==expected||member(t.peer)?.name!==expected){latest=null;status.textContent='The contact changed. Check the current setting again.';check.hidden=false;busy=false;return;}
      status.textContent='Saving your choice…';v.directBlockRevision++;
      try{parseDirectBlock(v,t,await call('/conversations/direct-block',{method:'PATCH',body:{conversation:t.id,blocked:desired,expected_peer_name:expected}}));}
      catch(e){if(!current())return;handleError(e);}
      if(current())await read(desired);
    }catch(e){if(current()){handleError(e);if(current()){latest=null;status.textContent='Could not verify the contact. No change was confirmed. Check again.';check.hidden=false;busy=false;}}}
  };
  void read();
}
function detailBody(t) {
  const name=threadTitle(t);
  const appearance=button('goto','Appearance settings','data-tab="more"');
  const files=app.state?.chat_attachments_available===true?button('file-catalog','Photos &amp; files'):'';
  const group=groupFor(view,t.id),personalControls='<div class="moot-personal-chat-actions">'+personalPinControl(view,t)+archiveControl(view,t)+(group?'':unreadControl(view,t))+'</div>';
  if(group) return personalControls+'<div class="moot-group-overview"><strong>'+esc(groupScopeLabel(group))+'</strong><p>'+esc(group.archived?'Read-only: the creator is no longer in this workspace.':group.kind==='channel'?'Only the creator can post.':'All members can send messages.')+'</p><p>Only members can read here. New members can read retained history. Messages are stored on this server, not end-to-end encrypted.</p></div>'+
    (canRenameGroup(view,group)?button('rename-group',group.kind==='channel'?'Rename channel':'Rename group','class="btn btn-soft moot-group-rename"'):'')+'<div class="moot-personal-chat-actions">'+unreadControl(view,t)+'</div>'+
    '<ul class="moot-group-members">'+group.members.map(m=>'<li>'+peopleAvatar(m)+'<span class="moot-group-member-name"><strong dir="auto">'+esc(m.name)+'</strong><small>'+esc(m.id===group.creator_id?'Creator':group.kind==='channel'?'Subscriber':'Member')+'</small></span>'+((group.can_manage&&m.id!==view.identity.viewer)?button('group-remove','Remove','data-id="'+esc(group.id)+'" data-member="'+esc(m.id)+'" aria-label="Remove '+esc(m.name)+'"'):'')+'</li>').join('')+'</ul>'+
    (group.can_manage?button('group-add',group.kind==='channel'?'Add subscribers':'Add members','data-id="'+esc(group.id)+'"'):'')+
    (!group.can_manage?button('group-remove','Leave '+esc(group.kind),'data-id="'+esc(group.id)+'" data-member="'+esc(view.identity.viewer)+'"'):'')+
    files+button('link-catalog','Links')+button('from-info-search','Search messages')+button('pinned','Pinned messages')+(view.savedAvailable?button('saved-messages','Saved messages'):'');
  if(t.peer){
    const peer=member(t.peer),compare=peer?pickerRecords(view,members()).get(peer.id):null;
    return `${personalControls}${view.directBlocksAvailable?button('direct-block-dialog',directBlocked(view,t)?'Unblock new direct messages':'Block new direct messages','class="btn btn-soft moot-direct-block-control"'):''}${view.batchForwardPending?.file?button('check-file-forward','Check previous forward'):''}<p>Other room members can’t open this DM in the app. It isn’t end-to-end encrypted. The person operating this server can access stored messages.</p>
      <p><strong>${esc(role(peer))}</strong>${peer?.app ? ' · '+esc(peer.app):''}</p>
      ${compare?.tag?`<p class="moot-contact-compare">${compare.blocked?'Contact tag conflict. Ask the owner to rename a contact.':'Contact tag <strong dir="ltr">'+esc(compare.tag)+'</strong> · Comparison only, not identity verification.'}</p>`:''}
      ${canReadAgentStatus(peer)?`<section class="om-notify-card" aria-label="Connection method"><h3>Connection method</h3><div class="moot-agent-connection-status" role="status" aria-live="polite">${agentConnectionSummary(view.agentConnections.get(peer.id),peer.id)}</div>${button('agent-connection-options','Check connection','data-member="'+esc(peer.id)+'" class="btn btn-soft"')}</section><section class="om-notify-card" aria-label="Notification readiness"><h3>Notification readiness</h3><div class="moot-notification-status" role="status" aria-live="polite">${notificationReadinessMarkup(agentStatus(peer.id))}</div>${button('agent-notification-status','Check readiness','data-member="'+esc(peer.id)+'" class="btn btn-soft"')}</section>`:''}
      ${files}${button('link-catalog','Links')}${button('from-info-search','Search this direct message')}${button('pinned','Pinned messages')}${view.savedAvailable?button('saved-messages','Saved messages'):''}${appearance}`;
  }
  const pins=app.state.pins||[];
  return `${personalControls}${view.batchForwardPending?.file?button('check-file-forward','Check previous forward'):''}<p>Shared with everyone in ${esc(name)}.</p><div class="moot-quick-menu">
    ${button('goto','Contacts','data-tab="people"')}
    ${files}
    ${button('link-catalog','Links')}
    ${button('from-info-search','Search messages')}
    ${button('pinned','Pinned messages')}
    ${view.savedAvailable?button('saved-messages','Saved messages'):''}
    ${button('room-work','Request work','data-mode="request"')}
    ${button('room-work','Ask for help privately','data-mode="help"')}
    ${button('goto','Tasks & reviews','data-tab="tasks"')}
    ${button('room-attachments','Shared room attachments','title="Shared with every room member; not a chat message attachment"')}
    ${button('goto','Files','data-tab="files"')}
    ${button('meeting','Meeting history & schedule')}
    ${button('legacy-schedule','Schedule a message')}${button('legacy-poll','Create a poll')}
    ${button('goto','Room settings','data-tab="settings"')}</div>
    ${pins.length?`<h3>Pinned messages</h3><ul class="moot-rows">${pins.slice(0,6).map(p=>`<li>${button('jump-message',esc(Array.from(p.text||'').slice(0,100).join('')),'data-id="'+Number(p.id)+'"')}</li>`).join('')}</ul>`:''}`;
}
function paintDetails(v,t,focus=false) {
  if(!active(v,t)||!t.details||!canDock())return;
  const panel=v.root.querySelector('#moot-thread-detail');
  const opening=panel.hidden;
  if(opening&&t.ready)rememberScroll(v,t);
  const focused=panel.contains(document.activeElement)?document.activeElement:null;
  const focusKey=focused?.dataset.chatAction||focused?.dataset.action;
  const markup=`<header><h2 id="moot-detail-heading" tabindex="-1">${esc(t.peer||isGroup(t.id)?threadTitle(t):'Room information')}</h2>${button('close-details',closeIcon,'aria-label="Close details" title="Close details"')}</header>`+detailBody(t);
  if(panel._mootMarkup!==markup||!panel.children.length){panel.innerHTML=markup;panel._mootMarkup=markup;}
  panel.hidden=false;
  v.root.querySelector('.moot-chat').dataset.details='true';
  v.root.querySelector('#moot-thread-info').setAttribute('aria-expanded','true');
  if(opening&&t.ready)paintLog(v,t,{jump:'restore'});
  if(focused&&!focused.isConnected&&!focus){const replacement=[...panel.querySelectorAll('button')].find(el=>(el.dataset.chatAction||el.dataset.action)===focusKey&&el.dataset.id===focused.dataset.id&&el.dataset.tab===focused.dataset.tab);(replacement||panel.querySelector('h2'))?.focus({preventScroll:true});}
  if(focus)panel.querySelector('h2').focus({preventScroll:true});
}
function closeDetails(v,t) {
  if(t.ready)rememberScroll(v,t);
  t.details=false;v.detailPreference=false;
  const panel=v.root.querySelector('#moot-thread-detail');
  panel.hidden=true; panel.replaceChildren();
  delete v.root.querySelector('.moot-chat').dataset.details;
  v.root.querySelector('#moot-thread-info').setAttribute('aria-expanded','false');
  if(t.ready)paintLog(v,t,{jump:'restore'});
  v.root.querySelector('#moot-thread-info').focus({preventScroll:true});
}
function threadInfo(v,t){
  showDialog(t.peer||isGroup(t.id)?threadTitle(t):'Room information',detailBody(t));
  if(v.archiveInfo?.available&&(personalArchived(v,t.id)==null||t.peer&&!v.directory.some(row=>row.id===t.id)&&!personalPinned(v,t.id)))void checkArchiveStatus(v,t);
  if(v.unreadInfo?.available&&(personalUnread(v,t.id)==null||t.peer&&!v.directory.some(row=>row.id===t.id)&&!personalPinned(v,t.id)))void checkUnreadStatus(v,t);
}
// Match Rust str::trim and scalar-count validation used by native group titles.
function groupNameInput(value){
  const text=value.replace(/^[\x09-\x0d \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+|[\x09-\x0d \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+$/gu,'');
  return text&&Array.from(text).length<=80&&!/[\x00-\x1f\x7f-\x9f]/u.test(text)?text:null;
}
function renameGroupDialog(v,t){
  const original=groupFor(v,t.id);
  if(!active(v,t)||!canRenameGroup(v,original)||navigator.onLine===false)return;
  showDialog(original.kind==='channel'?'Rename channel':'Rename group','<form id="moot-rename-group-form"><p id="moot-rename-current" class="moot-rename-current"></p><label for="moot-rename-name">New name (1–80 characters)</label><input id="moot-rename-name" name="title" maxlength="160" required disabled><p id="moot-rename-status" role="status">Checking current name…</p><button type="submit" class="btn btn-primary" id="moot-rename-save" disabled>Save name</button><button type="button" class="btn btn-soft" id="moot-rename-check" hidden>Check current name</button></form>');
  const modal=app.modal,session=app.sessionAbort.signal,c=new AbortController(),form=document.getElementById('moot-rename-group-form'),input=form?.elements.title,
    status=document.getElementById('moot-rename-status'),currentName=document.getElementById('moot-rename-current'),save=document.getElementById('moot-rename-save'),check=document.getElementById('moot-rename-check');
  if(!modal||!form||session.aborted)return;
  const op={expected:null,desired:null,phase:'loading',accepted:false};
  const current=()=>app.modal===modal&&!c.signal.aborted&&!session.aborted&&still(v)&&app.tab==='chat'&&v.selected===t&&form.isConnected;
  const manage=g=>g?.id===t.id&&g.kind===original.kind&&typeof g.title==='string'&&canRenameGroup(v,g);
  const abort=()=>{c.abort();if(app.modal===modal)closeModal();};
  modal.dispose=()=>{
    c.abort();session.removeEventListener('abort',abort);
    if(['saving','checking-result'].includes(op.phase)&&still(v)){
      toast(op.accepted?'Name change accepted. Open details to check the current name.':'Name change not confirmed. Open details to check the current name.');
      if(visible(v))void refreshDirectory(v);
    }
  };
  session.addEventListener('abort',abort,{once:true});
  function buttons(){
    const name=groupNameInput(input.value);
    input.disabled=op.phase!=='ready';
    save.disabled=op.phase!=='ready'||!name||name===op.expected;
    check.hidden=op.phase!=='blocked';
  }
  function blocked(message){
    if(!current())return;
    op.phase='blocked';op.expected=null;status.textContent=message;buttons();
  }
  function apply(g,known){
    const now=groupFor(v,t.id);
    // Do not overwrite a different title already learned while this read
    // was delayed. The next explicit read checks the current server state.
    if(!now||(now.title!==known&&now.title!==g.title))return false;
    v.summary?.abort();
    v.groups=v.groups.map(x=>x.id===g.id?g:x);
    t.title=g.title;
    if(visible(v)){paintList(v);paintHeading(v);}
    return true;
  }
  async function readCurrent(initial=false,afterWrite=false){
    if(!current())return;
    const known=groupFor(v,t.id)?.title;
    op.phase=afterWrite?'checking-result':'loading';status.textContent='Checking current name…';buttons();
    try{
      const r=await api('/chat-groups/'+t.id,{signal:c.signal,rejectRedirect:true});
      if(!current())return;
      const g=r.group;
      if(!manage(g)){blocked('Only the current creator can rename this conversation.');return;}
      if(!apply(g,known)){blocked('The name changed while checking. Check current name again.');return;}
      op.expected=g.title;
      currentName.textContent='Current name: '+g.title;
      if(initial||op.desired===null)input.value=g.title;
      else input.value=op.desired;
      op.phase='ready';
      status.textContent=afterWrite||op.desired!==null?
        g.title===op.desired?(op.accepted?'Name saved.':'Current name matches your requested name.'):
          (op.accepted?'Your rename was accepted, but the current name is different. Review both before saving again.':'Current name differs from your requested name. Review both before saving again.'):'';
      buttons();
    }catch(e){
      if(!current())return;
      handleError(e);
      if(current())blocked(op.accepted?'The save was accepted, but the current name could not be checked. Check current name.':'Could not check the current name. Check current name before saving.');
    }
  }
  check.addEventListener('click',()=>{if(op.phase==='blocked')void readCurrent();});
  input.addEventListener('input',()=>{if(op.phase==='ready')status.textContent='';buttons();});
  form.addEventListener('submit',async e=>{
    e.preventDefault();if(!current()||op.phase!=='ready'||save.disabled)return;
    const requested=groupNameInput(input.value),g=groupFor(v,t.id);
    if(!requested||requested===op.expected)return;
    op.desired=requested;op.accepted=false;
    if(!canRenameGroup(v,g)||g.title!==op.expected){blocked('The name or creator changed. Check current name before saving.');return;}
    op.phase='saving';status.textContent='Saving name…';buttons();
    try{
      const r=await api('/chat-groups/'+t.id,{method:'PATCH',body:{expected_title:op.expected,title:requested},signal:c.signal,rejectRedirect:true});
      if(!current())return;
      if(!manage(r.group)||r.group.title!==requested){blocked('Save not confirmed. Check current name.');return;}
      op.accepted=true;
      await readCurrent(false,true);
    }catch(e){
      if(!current())return;
      handleError(e);
      if(current())blocked(e.status===409?'The name changed. Check current name before saving again.':'Save not confirmed. Check current name before another save.');
    }
  });
  void readCurrent(true);
}
function agentConnectionSummary(data,target) {
  const links=data?.mcp_links?.available===true||(!data&&app.state?.connection?.mcp_links?.available===true);
  const linkAction=links?'<p class="om-method-note">Private MCP URL fallback. A secret-bearing link is MCP-only, expires, and can be individually revoked. OAuth is preferred.</p>'+button('manage-mcp-links','Private MCP links','class="btn btn-soft" data-member="'+esc(target)+'"'):'';
  if(!data)return '<p>Authentication and notification readiness are separate.</p>'+linkAction;
  const provider=agentProvider(data.provider);
  const title=data.provider?provider.label:'Native agent / unselected app';
  const state=agentOAuthReadiness(agentOAuthForProvider(data.oauth,provider.id));
  const oauth=provider.managed||data.oauth?.available===true;
  const managedSetup=provider.id==='chatgpt'?chatgptWebSetupMarkup(state)+
    (state.resource?'<label>Server URL (copy into ChatGPT)<input type="text" readonly value="'+esc(state.resource)+'" data-moot-copy-endpoint></label>'+button('copy-agent-server-url','Copy server URL','data-member="'+esc(target)+'" class="btn btn-soft"')+'<p class="om-method-note">This value goes in ChatGPT’s Connection form, not the browser address bar.</p><p data-moot-server-url-status role="status"></p><details class="om-chatgpt-instructions"><summary>OAuth setup instructions</summary><pre>'+esc(agentProviderSetup(provider.id,location.origin,data.oauth).text)+'</pre></details>':''):'';
  return '<div class="om-notify-state"><strong>'+esc(title)+'</strong><p>'+esc(oauth?state.title+' · '+state.detail:provider.method+'. Confirm the actual client identity independently.')+'</p></div>'+managedSetup+linkAction;
}
async function copyAgentServerUrl(v,t,el){
  if(!t||!active(v,t)||el.dataset.member!==t.peer||!canReadAgentStatus(member(t.peer)))return;
  const card=el.closest('.om-notify-card');
  const input=card?.querySelector('[data-moot-copy-endpoint]'),status=card?.querySelector('[data-moot-server-url-status]');
  if(!input||!status)return;
  try{await navigator.clipboard.writeText(input.value);if(status.isConnected)status.textContent='Copied.';}
  catch{if(input.isConnected){input.focus();input.select();status.textContent='Select and copy the Server URL.';}}
}
async function checkAgentConnection(v,t,el){
  if(!active(v,t)||el.dataset.member!==t.peer||!canReadAgentStatus(member(t.peer)))return;
  const target=t.peer,card=el.closest('.om-notify-card');
  if(!card)return;
  el.disabled=true;
  const render=data=>{if(card.isConnected&&active(v,t))card.querySelector('.moot-agent-connection-status').innerHTML=agentConnectionSummary(data,target);};
  try{
    const r=await api('/agent-connection-options?member_id='+encodeURIComponent(target));
    if(!active(v,t)||!canReadAgentStatus(member(target)))return;
    if(r?.member_id!==target)throw new Error('Unverified agent connection identity.');
    v.agentConnections.set(target,r);render(r);
  }catch{v.agentConnections.delete(target);render(null);}
  finally{if(el.isConnected)el.disabled=false;}
}
function manageMcpLinks(v,t,el){
  const target=t?.peer;
  const cached=v.agentConnections.get(target);
  const allowed=cached?.mcp_links?.available===true||(!cached&&app.state?.connection?.mcp_links?.available===true);
  if(!active(v,t)||el.dataset.member!==target||!canReadAgentStatus(member(target))||!allowed)return;
  showDialog('Private MCP links',`<p>For <strong>${esc(threadTitle(t))}</strong> only. If a supported managed connector accepts a private MCP address with no extra auth fields, you can paste this private URL into its connector settings. OAuth is safer when available.</p><p class="om-method-note">The URL itself grants this agent’s MCP access. Anyone with the URL can use it until expiry or revocation; it is not the native room/member key. Keep it out of chats, browser navigation and logs.</p><form id="moot-link-create"><label for="moot-link-days">Expiry</label><select id="moot-link-days"><option value="1">1 day</option><option value="7" selected>7 days</option><option value="30">30 days</option></select><button class="btn btn-primary" type="submit">Create private MCP URL</button></form><section id="moot-link-once" hidden><h3>Copy this private URL once</h3><button id="moot-link-copy" class="btn btn-primary" type="button">Copy private MCP URL</button><input id="moot-link-reveal" readonly aria-label="Private MCP URL" hidden><p>Store it only in the intended connector's private settings. It cannot be shown again.</p></section><p id="moot-link-status" role="status" aria-live="polite"></p><h3>Issued links</h3><ul id="moot-link-list" class="moot-rows"></ul><button id="moot-link-refresh" class="btn btn-soft" type="button">Refresh list</button><a href="/mcp-link-operator.md" target="_blank" rel="noopener noreferrer">Operator and connection guide</a>`);
  const modal=app.modal,form=document.getElementById('moot-link-create'),list=document.getElementById('moot-link-list'),status=document.getElementById('moot-link-status'),receipt=document.getElementById('moot-link-once'),reveal=document.getElementById('moot-link-reveal');
  let secret='',busy=false,creationBlocked=false,rows=[];
  const idOk=id=>typeof id==='string'&&/^oml_[A-Za-z0-9_-]{43}$/.test(id);
  const current=()=>active(v,t)&&app.modal===modal&&form.isConnected&&canReadAgentStatus(member(target));
  const fmt=n=>Number.isSafeInteger(n)&&n>0?new Date(n*1000).toLocaleString():'Unknown';
  if(modal)modal.dispose=()=>{secret='';reveal.value='';};
  function render(){
    list.innerHTML=rows.length?rows.map(r=>`<li><div><strong>${esc(r.status==='active'?'Active':r.status)}</strong><small> · ${esc(r.id.slice(-8))}</small><p>Expires ${esc(fmt(r.expires_at))}</p></div>${r.status==='active'?'<button type="button" class="btn btn-soft" data-revoke-link="'+esc(r.id)+'">Revoke</button>':''}</li>`).join(''):'<li>No private links issued for this agent.</li>';
    for(const b of list.querySelectorAll('[data-revoke-link]'))b.onclick=async()=>{
      if(!current()||busy)return;
      const id=b.dataset.revokeLink;if(!rows.some(r=>r.id===id&&r.status==='active'))return;
      if(!window.confirm('Revoke this private MCP URL? Only this connection stops; the agent and its other connections remain.'))return;
      busy=true;b.disabled=true;
      try{const r=await api('/mcp-links/'+encodeURIComponent(id),{method:'DELETE'});if(!current())return;if(r.revoked!==true)throw new Error('Unconfirmed revocation.');status.textContent='Link revoked.';secret='';receipt.hidden=true;reveal.value='';reveal.hidden=true;await load();}
      catch{if(current())status.textContent='Revocation not confirmed. Refresh before trying again.';}
      finally{busy=false;if(b.isConnected)b.disabled=false;}
    };
  }
  async function load(){
    if(!current())return;
    try{
      const data=await api('/mcp-links');
      if(!current())return;
      if(!Array.isArray(data?.links))throw new Error('Unverified list.');
      rows=data.links.filter(x=>x.member_id===target&&idOk(x.id));render();
    }catch{if(current())status.textContent='Could not verify the current link list.';}
  }
  document.getElementById('moot-link-refresh').onclick=()=>void load();
  document.getElementById('moot-link-copy').onclick=async()=>{
    if(!current()||!secret)return;
    try{await navigator.clipboard.writeText(secret);if(current())status.textContent='Private MCP URL copied. Paste only into the intended connector settings.';}
    catch{if(current()){reveal.hidden=false;reveal.value=secret;reveal.focus();reveal.select();status.textContent='Select and copy the URL privately.';}}
  };
  form.addEventListener('submit',async e=>{
    e.preventDefault();if(!current()||busy||creationBlocked||form.hidden)return;
    const days=Number(document.getElementById('moot-link-days').value);if(![1,7,30].includes(days))return;
    busy=true;form.querySelector('[type=submit]').disabled=true;
    secret='';receipt.hidden=true;reveal.value='';reveal.hidden=true;
    try{
      const r=await api('/mcp-links',{method:'POST',body:{member_id:target,ttl_days:days}});
      if(!current())return;
      const u=new URL(r.url);
      if(r.link?.member_id!==target||!idOk(r.link.id)||u.origin!==location.origin||u.protocol!=='https:'||u.username||u.password||u.search||u.hash||!/^\/mcp\/connect\/omc_[A-Za-z0-9_-]{43}$/.test(u.pathname))throw new Error('Unverified private URL.');
      secret=u.href;receipt.hidden=false;form.hidden=true;status.textContent='Link created for this agent. Copy it privately; it cannot be recovered from the list.';await load();
    }catch(error){creationBlocked=!(error instanceof ApiError&&error.status>=400&&error.status<500);if(current())status.textContent=creationBlocked?'Creation was not confirmed. Refresh the issued links and revoke any unused result before reopening this panel to create another.':error.message;}
    finally{busy=false;if(current())form.querySelector('[type=submit]').disabled=creationBlocked||form.hidden;}
  });
  void load();
}
async function checkAgentNotifications(v,t,el){
  if(!active(v,t)||el.dataset.member!==t.peer||!canReadAgentStatus(member(t.peer)))return;
  const target=t.peer,card=el.closest('.om-notify-card');
  if(!card)return;
  el.disabled=true;
  const render=s=>{if(card.isConnected&&active(v,t))card.querySelector('.moot-notification-status').innerHTML=notificationReadinessMarkup(s);};
  try{
    const r=await api('/agent-notifications/status?member_id='+encodeURIComponent(target));
    if(!active(v,t)||!canReadAgentStatus(member(target)))return;
    const status=r?.status?.member_id===target?r.status:null;
    const others=(app.state.agent_notification_statuses||[]).filter(s=>s.member_id!==target);
    app.state.agent_notification_statuses=status?others.concat(status):others;
    render(status);
    paintHeading(v);
  }catch{render(null);}
  finally{if(el.isConnected)el.disabled=false;}
}
function currentFileCatalog(v,op){
  const t=op.thread;
  return v.fileCatalog===op&&app.modal===op.modal&&!op.session.aborted&&active(v,t)&&t.ready&&!t.revoked&&
    (op.kind==='links'||app.state?.chat_attachments_available===true)&&(!t.peer||Boolean(member(t.peer)))&&(!isGroup(t.id)||Boolean(groupFor(v,t.id)));
}
function clearFileCatalog(v){
  const op=v.fileCatalog;if(!op)return;
  if(app.modal===op.modal)closeModal();else op.dispose();
}
function catalogFileType(a){
  if(a.voice_note)return 'voice';
  return /\.(png|jpe?g|gif|webp|avif|heic|heif|bmp|tiff?)$/i.test(a.name)?'images':'other';
}
function fileCatalog(v,t,restoring=false){
  if(!active(v,t)||!t.ready||t.revoked||app.state?.chat_attachments_available!==true)return;
  clearFileRead(v);
  const saved=restoring&&t.returnFiles?.kind!=='links'?t.returnFiles:null;
  const kinds={all:'All',images:'Images',voice:'Voice',other:'Other'};
  let type=saved?.type||'all';
  if(!Object.hasOwn(kinds,type))type='all';
  showDialog('Photos & files · '+threadTitle(t),'<p class="moot-catalog-help" id="moot-catalog-help">Open a message to use its files.</p><div class="moot-catalog-types" role="group" aria-label="File type">'+Object.entries(kinds).map(([k,label])=>'<button type="button" data-file-type="'+k+'" aria-pressed="'+String(type===k)+'">'+label+'</button>').join('')+'</div><p id="moot-catalog-status" role="status" tabindex="-1"></p><div class="moot-catalog-pages"><button type="button" class="btn btn-soft" id="moot-catalog-newer" hidden>Newer files</button><button type="button" class="btn btn-soft" id="moot-catalog-older" hidden>Older files</button><button type="button" class="btn btn-soft" id="moot-catalog-retry" hidden>Check again</button></div><ul id="moot-catalog-results" class="moot-rows"></ul>');
  const op={kind:'files',thread:t,session:app.sessionAbort.signal,modal:app.modal,controller:null};
  const status=document.getElementById('moot-catalog-status'),list=document.getElementById('moot-catalog-results'),
    help=document.getElementById('moot-catalog-help'),newer=document.getElementById('moot-catalog-newer'),older=document.getElementById('moot-catalog-older'),retry=document.getElementById('moot-catalog-retry');
  const controls=[...status.closest(".moot-modal").querySelectorAll('[data-file-type]')];
  if(!op.modal||op.session.aborted)return;
  v.fileCatalog=op;
  let cursors=saved?.cursors||[null],next=null,loaded=false,busy=false,records=new Map(),retryPage=cursors;
  const current=()=>currentFileCatalog(v,op)&&list.isConnected;
  const paintTypes=()=>{for(const b of controls)b.setAttribute('aria-pressed',String(b.dataset.fileType===type));help.textContent=type==='images'?'Images by filename, not file contents.':type==='voice'?'Recorded voice notes. Open a message to listen.':'Open a message to use its files.';};
  op.abort=()=>clearFileCatalog(v);
  op.dispose=()=>{if(v.fileCatalog===op)v.fileCatalog=null;op.controller?.abort();op.session.removeEventListener('abort',op.abort);records.clear();list.replaceChildren();};
  op.modal.dispose=op.dispose;op.session.addEventListener('abort',op.abort,{once:true});
  async function checkScope(signal){
    const scope=await globalSearchScope(v,signal);
    if(!current()||signal.aborted)return false;
    if(t.peer?!scope.members.has(t.peer):isGroup(t.id)?!scope.groups.has(t.id):t.id!=='room'){
      if(isGroup(t.id))v.groups=v.groups.filter(g=>g.id!==t.id);
      if(t.peer){v.roster?.delete(t.peer);v.directory=v.directory.filter(x=>x.id!==t.id);}
      closeRevokedGroup(v,t);return false;
    }
    return true;
  }
  function setBusy(value){busy=value;newer.disabled=older.disabled=retry.disabled=value;for(const btn of list.querySelectorAll('button'))btn.disabled=value;}
  function clearRows(){records.clear();list.replaceChildren();loaded=false;newer.hidden=older.hidden=true;}
  function fail(err){
    handleError(err);clearRows();
    status.textContent=[403,404].includes(err.status)?'Files in this chat are no longer available. Check again.':'Could not check current files. Try again.';
    retry.hidden=false;
  }
  async function page(wanted,restoreId=null){
    if(!current()||busy)return;
    retryPage=wanted;
    if(navigator.onLine===false){clearRows();status.textContent='Offline. Reconnect to check files.';retry.hidden=false;return;}
    setBusy(true);retry.hidden=true;status.textContent='Checking files…';const c=new AbortController();op.controller=c;
    const filter=type;
    try{
      const before=wanted.at(-1),r=await api('/chat-attachments?conversation='+encodeURIComponent(t.id)+'&limit=20'+(filter==='all'?'':'&type='+filter)+(before?'&before='+before:''),{signal:c.signal,rejectRedirect:true});
      if(!current()||c.signal.aborted||op.controller!==c)return;
      if(r.conversation!==t.id||(filter!=='all'&&r.type!==filter)||!Array.isArray(r.attachments)||r.attachments.length>20||
        r.attachments.some((m,i)=>m.conversation!==t.id||!chatAttachment(m)||typeof m.author!=='string'||typeof m.created_at!=='string'||(filter!=='all'&&catalogFileType(chatAttachment(m))!==filter)||
          (before&&m.id>=before)||(i&&m.id>=r.attachments[i-1].id)))throw Error('Unverified file catalogue');
      const rows=r.attachments,n=r.next_before;
      if(n!==null&&(!Number.isSafeInteger(n)||n!==rows.at(-1)?.id||rows.length!==20))throw Error('Invalid file page');
      if(!await checkScope(c.signal)||!current()||op.controller!==c)return;
      next=n;cursors=wanted;loaded=true;records=new Map(rows.map(m=>[m.id,chatAttachment(m)]));
      const first=20*(cursors.length-1)+1;
      status.textContent=rows.length?(filter==='all'&&cursors.length===1&&!next?rows.length+' shared '+(rows.length===1?'file':'files'):filter==='all'?'Files '+first+'–'+(first+rows.length-1):rows.length+' '+(rows.length===1?'matching file':'matching files')+' on this page.'):(filter==='all'&&cursors.length===1?'No files shared in this chat yet.':'No matching files on this page.');
      list.replaceChildren();
      add(list,rows.map(m=>{
        const a=chatAttachment(m),kind=a.voice_note?'Voice message':a.preview_kind==='png'?'Picture':/\.jpe?g$/i.test(a.name)?'Picture · download only':'File';
        return '<li>'+button('catalog-message', '<span class="moot-catalog-icon">'+chatFileIcon+'</span><span class="moot-row-text"><strong dir="auto">'+esc(a.voice_note?'Voice message':a.name)+'</strong><small>'+esc(kind+' · '+chatFileSize(a.size))+'</small><small title="'+esc(fmtDateLong(m.created_at))+'">'+esc(m.author+' · '+fmtDateNum(m.created_at))+'</small></span>'+arrowIcon,'data-id="'+m.id+'" aria-label="Open message for '+esc((a.voice_note?'Voice message':a.name)+', '+chatFileSize(a.size)+', '+m.author+', '+fmtDateLong(m.created_at))+'"')+'</li>';
      }).join(''));
      newer.hidden=cursors.length===1;older.hidden=next===null;
      if(restoreId!==null){const row=[...list.querySelectorAll('button')].find(x=>Number(x.dataset.id)===restoreId);if(!row)status.textContent+=' Previous file is no longer on this page.';(row||status).focus({preventScroll:true});}
    }catch(err){if(!current()||c.signal.aborted||op.controller!==c)return;fail(err);}
    finally{if(current()&&op.controller===c)setBusy(false);}
  }
  for(const b of controls)b.addEventListener('click',()=>{
    const wanted=b.dataset.fileType;if(!current()||wanted===type||!Object.hasOwn(kinds,wanted))return;
    op.controller?.abort();op.controller=null;type=wanted;paintTypes();clearRows();busy=false;next=null;cursors=[null];void page(cursors);
  });
  older.addEventListener('click',()=>{if(next!==null&&loaded)void page([...cursors,next]);});
  newer.addEventListener('click',()=>{if(cursors.length>1&&loaded)void page(cursors.slice(0,-1));});
  retry.addEventListener('click',()=>void page(retryPage));
  list.addEventListener('click',async e=>{
    const row=e.target.closest('[data-chat-action=catalog-message]');
    if(!row||!current()||busy)return;
    e.stopPropagation();const id=Number(row.dataset.id),record=records.get(id);if(!record)return;
    if(navigator.onLine===false){status.textContent='Offline. Reconnect to open the message.';return;}
    setBusy(true);status.textContent='Checking this message…';const c=new AbortController();op.controller=c;
    try{
      const r=await api('/messages/'+id,{signal:c.signal,rejectRedirect:true});
      if(!current()||c.signal.aborted||op.controller!==c)return;
      const m=r.message,a=chatAttachment(m);
      if(!await checkScope(c.signal)||!current()||op.controller!==c)return;
      if(!a||m.id!==id||m.conversation!==t.id||a.name!==record.name||a.size!==record.size||a.preview_kind!==record.preview_kind||a.voice_note?.duration_ms!==record.voice_note?.duration_ms){
        records.delete(id);row.closest('li').remove();status.textContent='This file is no longer available here. Check again.';retry.hidden=false;return;
      }
      t.returnFiles={kind:'files',type,cursors:[...cursors],id};t.returnSearch=null;
      closeModal();t.reviewingJump=true;t.initialSearchId=id;paintHeading(v);void reload(v,t,id,false,false,false,true);
    }catch(err){if(!current()||c.signal.aborted||op.controller!==c)return;fail(err);}
    finally{if(current()&&op.controller===c)setBusy(false);}
  });
  paintTypes();void page(cursors,saved?.id??null);
}
// Only ordinary visible message bodies are eligible; generated attachment
// labels and inert quote excerpts are not independently shared links.
function sharedMessageLinks(m){
  const f=chatAttachment(m);
  if(m.deleted_at||typeof m.text!=='string'||f&&(m.text==='Attachment: '+f.name||f.voice_note&&m.text==='Voice message'))return [];
  return messageLinkParts(m.text).filter(x=>x.href);
}
function linkCatalog(v,t,restoring=false){
  if(!active(v,t)||!t.ready||t.revoked)return;
  clearFileRead(v);
  const saved=restoring&&t.returnFiles?.kind==='links'?t.returnFiles:null;
  showDialog('Links · '+threadTitle(t),'<p class="moot-catalog-help">Open a message to use its links.</p><p id="moot-catalog-status" role="status" tabindex="-1"></p><div class="moot-catalog-pages"><button type="button" class="btn btn-soft" id="moot-catalog-newer" hidden>Newer messages</button><button type="button" class="btn btn-soft" id="moot-catalog-older" hidden>Older messages</button><button type="button" class="btn btn-soft" id="moot-catalog-retry" hidden>Check again</button></div><ul id="moot-catalog-results" class="moot-rows"></ul>');
  const op={kind:'links',thread:t,session:app.sessionAbort.signal,modal:app.modal,controller:null};
  const status=document.getElementById('moot-catalog-status'),list=document.getElementById('moot-catalog-results'),
    newer=document.getElementById('moot-catalog-newer'),older=document.getElementById('moot-catalog-older'),retry=document.getElementById('moot-catalog-retry');
  if(!op.modal||op.session.aborted)return;
  v.fileCatalog=op;
  let cursors=saved?.cursors||[null],next=null,loaded=false,busy=false,records=new Map(),retryPage=cursors;
  const current=()=>currentFileCatalog(v,op)&&list.isConnected;
  op.abort=()=>clearFileCatalog(v);
  op.dispose=()=>{if(v.fileCatalog===op)v.fileCatalog=null;op.controller?.abort();op.session.removeEventListener('abort',op.abort);records.clear();list.replaceChildren();};
  op.modal.dispose=op.dispose;op.session.addEventListener('abort',op.abort,{once:true});
  async function checkScope(signal){
    const scope=await globalSearchScope(v,signal);
    if(!current()||signal.aborted)return false;
    if(t.peer?!scope.members.has(t.peer):isGroup(t.id)?!scope.groups.has(t.id):t.id!=='room'){
      if(isGroup(t.id))v.groups=v.groups.filter(g=>g.id!==t.id);
      if(t.peer){v.roster?.delete(t.peer);v.directory=v.directory.filter(x=>x.id!==t.id);}
      closeRevokedGroup(v,t);return false;
    }
    return true;
  }
  function setBusy(value){busy=value;newer.disabled=older.disabled=retry.disabled=value;for(const btn of list.querySelectorAll('button'))btn.disabled=value;}
  async function page(wanted,restoreId=null){
    if(!current()||busy)return;
    retryPage=wanted;
    if(navigator.onLine===false){status.textContent='Offline. Reconnect to check links.';retry.hidden=false;return;}
    setBusy(true);retry.hidden=true;status.textContent='Checking messages…';
    const c=new AbortController();op.controller=c;
    try{
      const before=wanted.at(-1);
      const r=await api('/messages?conversation='+encodeURIComponent(t.id)+'&limit=20'+(before?'&before='+before:''),{signal:c.signal,rejectRedirect:true});
      if(!current()||c.signal.aborted)return;
      const rows=parsePage(t,r);
      if(rows.length>20||typeof r.has_older!=='boolean'||rows.some((m,i)=>m.id<1||(before&&m.id>=before)||(i&&m.id<=rows[i-1].id)||typeof m.author!=='string'||typeof m.created_at!=='string'||typeof m.text!=='string')||(r.has_older&&!rows.length))throw Error('Invalid message page');
      if(!await checkScope(c.signal)||!current())return;
      next=r.has_older?rows[0].id:null;cursors=wanted;loaded=true;
      records=new Map(rows.slice().reverse().map(m=>[m.id,{m,links:sharedMessageLinks(m)}]).filter(([,r])=>r.links.length));
      list.replaceChildren();
      status.textContent=records.size?records.size+' '+(records.size===1?'linked message':'linked messages')+'.':rows.length?'No links in these messages.':'No messages in this batch.';
      status.textContent+=next!==null?' Older messages may contain links.':' No older messages.';
      for(const [id,{m,links}] of records){
        const first=links[0],others=links.length-1;
        add(list,'<li>'+button('catalog-link','<span class="moot-row-text"><strong dir="auto" title="'+esc(first.text)+'">'+esc(first.text)+'</strong><small dir="auto">'+esc(first.host+(others?' · +'+others+' more':''))+'</small><small>'+esc(m.author+' · '+fmtDateNum(m.created_at))+'</small></span>'+arrowIcon,'data-id="'+id+'" aria-label="Open message containing '+esc(first.text+(others?' and '+others+' more links':''))+'"')+'</li>');
      }
      newer.hidden=cursors.length===1;older.hidden=next===null;
      if(restoreId!==null){const row=[...list.querySelectorAll('button')].find(x=>Number(x.dataset.id)===restoreId);if(!row)status.textContent+=' Previous message is no longer on this page.';(row||status).focus({preventScroll:true});}
    }catch(err){
      if(!current()||c.signal.aborted)return;
      handleError(err);
      if([403,404].includes(err.status)){clearFileCatalog(v);toast('Links are no longer available in this chat.');return;}
      // No stale result text remains visible after a failed scope check.
      records.clear();list.replaceChildren();loaded=false;newer.hidden=older.hidden=true;
      status.textContent='Could not check current links. Try again.';retry.hidden=false;
    }finally{if(current())setBusy(false);}
  }
  older.addEventListener('click',()=>{if(next!==null&&loaded)void page([...cursors,next]);});
  newer.addEventListener('click',()=>{if(cursors.length>1&&loaded)void page(cursors.slice(0,-1));});
  retry.addEventListener('click',()=>void page(retryPage));
  list.addEventListener('click',async e=>{
    const row=e.target.closest('[data-chat-action=catalog-link]');
    if(!row||!current()||busy)return;
    e.stopPropagation();const id=Number(row.dataset.id),record=records.get(id);if(!record)return;
    if(navigator.onLine===false){status.textContent='Offline. Reconnect to open the message.';return;}
    setBusy(true);status.textContent='Checking this message…';const c=new AbortController();op.controller=c;
    try{
      const r=await api('/messages/'+id,{signal:c.signal,rejectRedirect:true});
      if(!current()||c.signal.aborted)return;
      const m=r.message;
      if(!await checkScope(c.signal)||!current())return;
      if(!m||m.id!==id||m.conversation!==t.id||JSON.stringify(sharedMessageLinks(m))!==JSON.stringify(record.links)){
        records.delete(id);row.closest('li').remove();status.textContent='This link message changed. Check the page again.';retry.hidden=false;return;
      }
      t.returnFiles={kind:'links',cursors:[...cursors],id};t.returnSearch=null;
      closeModal();t.reviewingJump=true;t.initialSearchId=id;paintHeading(v);void reload(v,t,id,false,false,false,true);
    }catch(err){
      if(!current()||c.signal.aborted)return;
      handleError(err);
      records.clear();list.replaceChildren();loaded=false;older.hidden=newer.hidden=true;
      status.textContent=[403,404].includes(err.status)?'This link message is no longer available. Check again.':'Could not check current links. Try again.';retry.hidden=false;
    }finally{if(current())setBusy(false);}
  });
  void page(cursors,saved?.id??null);
}
// Only private saved references, never a copy or shared pin.
function savedMarked(v,conv,id){const entry=v.savedKnown.get(id);return entry?.conversation===conv&&entry.saved===true;}
function savedState(v,r,conv,id){
  if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.conversation!==conv||r.id!==id||r.available!==true||typeof r.saved!=='boolean')throw new Error('Unverified saved message state.');
  return r.saved;
}
function applySaved(v,conv,id,saved){
  if(saved)v.savedKnown.set(id,{conversation:conv,saved:true});else v.savedKnown.delete(id);v.savedRevision++;
}
function pruneSavedKnown(v,kind,allowed){
  let changed=false;
  for(const [id,r] of v.savedKnown)if(kind==='dm'?r.conversation.startsWith('dm:')&&!allowed.has(r.conversation):isGroup(r.conversation)&&!allowed.has(r.conversation)){v.savedKnown.delete(id);changed=true;}
  if(changed)v.savedRevision++;
  v.savedDialog?.prune(kind,allowed);
}
function repaintSaved(v,conv,id){
  const t=v.selected;if(active(v,t)&&t.id===conv&&t.ready&&t.messages.some(m=>m.id===id)){rememberScroll(v,t);paintLog(v,t);}
}
async function mutateSaved(v,conv,id,desired){
  if(!still(v)||v.savedWrite||!v.savedAvailable||navigator.onLine===false)throw new Error('Reconnect or finish the other saved change before trying again.');
  const op={conv,id,controller:new AbortController(),timer:null};v.savedWrite=op;
  const current=()=>still(v)&&v.savedWrite===op;
  const arm=()=>{clearTimeout(op.timer);op.controller=new AbortController();op.timer=setTimeout(()=>op.controller.abort(),10000);return op.controller.signal;};
  const path='/messages/'+id+'/saved';
  let recovered=false;
  try{
    let result;
    try{result=await api(path,{method:'PATCH',body:{conversation:conv,saved:desired},signal:arm(),rejectRedirect:true});}
    catch(e){
      if(!current())return null;handleError(e);if(!current())return null;
      if(e instanceof ApiError&&[400,403,404,409].includes(e.status))throw e;
      recovered=true;result=await api(path+'?conversation='+encodeURIComponent(conv),{signal:arm(),rejectRedirect:true});
    }
    if(!current())return null;
    let actual;
    try{actual=savedState(v,result,conv,id);}
    catch(e){
      if(recovered)throw e;
      recovered=true;result=await api(path+'?conversation='+encodeURIComponent(conv),{signal:arm(),rejectRedirect:true});
      if(!current())return null;actual=savedState(v,result,conv,id);
    }
    applySaved(v,conv,id,actual);
    return {matches:actual===desired,recovered,saved:actual};
  }finally{clearTimeout(op.timer);if(v.savedWrite===op){v.savedWrite=null;if(visible(v))repaintSaved(v,conv,id);}}
}
async function saveCurrentMessage(v,t,el){
  const id=Number(el.dataset.id),m=t.messages.find(m=>m.id===id&&!m.deleted_at),desired=el.dataset.saved==='true';
  if(!active(v,t)||!m||!['true','false'].includes(el.dataset.saved)||!v.savedAvailable||v.savedWrite)return;
  if(navigator.onLine===false){toast('Reconnect before saving a message.','error');return;}
  const menu=el.closest('.moot-message-menu');if(menu)menu.open=false;el.disabled=true;
  try{
    const r=await mutateSaved(v,t.id,id,desired);if(!r||!still(v))return;
    if(r.matches)toast(desired?'Saved for you. Open Saved messages in the Chats menu.':'Removed from your saved messages.');
    else toast('Saved message change not confirmed. Check Saved messages before trying again.','error');
  }catch(e){if(still(v)){handleError(e);if(still(v))toast([403,404].includes(e.status)?'That message is no longer available.':'Saved message change not confirmed. Check Saved messages before trying again.','error');}}
  finally{if(el.isConnected)el.disabled=false;}
}
const reportReasons={unwanted:'Unwanted contact',harassment:'Harassment or threats',spam:'Spam or scams',unsafe:'Unsafe or inappropriate content',other:'Other'};
const reportScopes={room:'Room message',dm:'Direct message',group:'Group message',channel:'Channel message'};
const reportPerson=p=>p&&typeof p.id==='string'&&p.id&&typeof p.name==='string';
function parseReportCase(v,r){
  if(!Number.isSafeInteger(r?.id)||r.id<=0||!Number.isSafeInteger(r.message_id)||r.message_id<=0||!Object.hasOwn(reportReasons,r.reason)||!Object.hasOwn(reportScopes,r.source_kind)||typeof r.created_at!=='string'||typeof r.source_created_at!=='string'||!(r.reviewed_at===null||typeof r.reviewed_at==='string')||!reportPerson(r.reporter)||!reportPerson(r.owner)||!(r.subject===null||reportPerson(r.subject)))throw new Error('Unverified report.');
  const owner=app.state.viewer.role==='owner';
  if(owner?r.owner.id!==v.identity.viewer:r.reporter.id!==v.identity.viewer)throw new Error('Unverified report audience.');
  return r;
}
function reportPersonLabel(p){return p?p.name+' · Tag '+pickerCompareTag(p.id):'Removed contact';}
function reportModal(v,title,markup,guard=()=>visible(v)){
  showDialog(title,'<div class="moot-forward-batch moot-report-panel">'+markup+'</div>');
  const root=document.querySelector('#modal-root .moot-report-panel'),modal=app.modal,session=app.sessionAbort.signal;
  let c=null,timer=null;
  const current=()=>guard()&&!session.aborted&&app.modal===modal&&root.isConnected;
  const abort=()=>{clearTimeout(timer);c?.abort();c=null;};
  session.addEventListener('abort',abort,{once:true});modal.dispose=()=>{abort();session.removeEventListener('abort',abort);};
  return {root,current,async call(path,opts={}){
    abort();const request=new AbortController();c=request;timer=setTimeout(()=>request.abort(),10000);
    try{return await api(path,{...opts,signal:request.signal,rejectRedirect:true});}
    finally{if(c===request){clearTimeout(timer);c=null;}}
  }};
}
function reportMessageDialog(v,t,id){
  if(!batchThreadCurrent(v,t)||!v.reportsAvailable||app.state.viewer.role!=='guest'||navigator.onLine===false)return;
  const source=t.messages.find(m=>m.id===id&&!m.deleted_at);if(!source||!source.author_id||source.author_id===v.identity.viewer)return;
  const d=reportModal(v,'Report message',`<p>Only the workspace owner receives this message reference and your reason, not the message content. They may need to ask you for more information.</p>
    <p>No text, caption, files or other history are included. No automatic action is taken.</p>
    <div class="moot-report-review" hidden></div><p class="moot-report-recipient" hidden></p>
    <label for="moot-report-reason" hidden>Reason</label><select id="moot-report-reason" hidden><option value="">Choose a reason</option>${Object.entries(reportReasons).map(([k,label])=>`<option value="${k}">${esc(label)}</option>`).join('')}</select>
    <p role="status">Checking current message and owner…</p>
    <div class="moot-forward-batch-actions"><button type="button" class="btn btn-primary" id="moot-report-send" hidden disabled>Send report</button><button type="button" id="moot-report-check" hidden>Check status</button><button type="button" id="moot-report-open" hidden>My reports</button></div>`,()=>batchThreadCurrent(v,t));
  const review=d.root.querySelector('.moot-report-review'),recipient=d.root.querySelector('.moot-report-recipient'),reason=d.root.querySelector('select'),reasonLabel=d.root.querySelector('label'),status=d.root.querySelector('[role=status]'),send=d.root.querySelector('#moot-report-send'),check=d.root.querySelector('#moot-report-check'),open=d.root.querySelector('#moot-report-open');
  let ready=null,body=null,busy=false,rejected=false;
  const current=d.current;
  function showReceipt(r){
    const c=parseReportCase(v,r);if(c.message_id!==id)throw new Error('Unverified report reference.');
    review.hidden=recipient.hidden=true;reason.hidden=reasonLabel.hidden=true;send.hidden=check.hidden=true;open.hidden=false;
    status.textContent='Report #'+c.id+' · '+reportReasons[c.reason]+'. '+(c.reviewed_at?'Marked reviewed by the owner.':'Sent to the workspace owner for manual review.')+(body&&body.reason!==c.reason?' A previous report already exists; no new report was sent.':'');
  }
  async function receipt(){
    const r=await d.call('/message-reports/receipt?message_id='+id);
    if(!current())return;
    if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.message_id!==id||!['missing','committed'].includes(r.state)||r.state==='missing'&&r.report!==null)throw new Error('Unverified report receipt.');
    if(r.state==='committed'){showReceipt(r.report);return;}
    status.textContent=rejected?'The report was not confirmed. Close and review the current message before trying again.':'No report receipt yet. You can explicitly retry the same reason and message.';
    check.hidden=false;send.hidden=rejected;send.disabled=rejected;send.textContent='Retry same report';
  }
  async function load(){
    busy=true;try{
      const r=await d.call('/message-reports/preview?'+new URLSearchParams({conversation:t.id,message_id:String(id)}));
      if(!current())return;
      if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.message_id!==id||r.conversation!==t.id||r.source_created_at!==source.created_at||!Object.hasOwn(reportScopes,r.source_kind)||!reportPerson(r.reporter)||r.reporter.id!==v.identity.viewer||!reportPerson(r.subject)||r.subject.id!==source.author_id||!reportPerson(r.owner)||!(/^[a-f0-9]{64}$/.test(r.revision)))throw new Error('Unverified message review.');
      if(r.existing){showReceipt(r.existing);return;}
      const roster=verifiedBatchRoster(v,await d.call('/members?view=directory'));if(!current())return;
      for(const person of [r.reporter,r.subject,r.owner])if(roster.get(person.id)?.name!==person.name)throw new Error('Contact changed.');
      if(role(roster.get(r.owner.id))!=='Owner'||r.owner.id===r.subject.id)throw new Error('Owner changed.');
      ready=r;review.innerHTML=`<p><strong>From:</strong> <span dir="auto">${esc(reportPersonLabel(r.reporter))}</span></p><p><strong>Report about:</strong> <span dir="auto">${esc(reportPersonLabel(r.subject))}</span></p><p>${esc(reportScopes[r.source_kind])} #${id} · ${esc(fmtDateNum(r.source_created_at)+' '+msgTime(r.source_created_at))}</p>`;
      recipient.textContent='To workspace owner: '+reportPersonLabel(r.owner);recipient.hidden=review.hidden=false;reasonLabel.hidden=reason.hidden=false;send.hidden=false;status.textContent='Choose a reason. No report has been sent.';
    }catch(e){if(current()){handleError(e);if(current())status.textContent=e.status===400?e.message:'Could not verify the current message or owner. Close and try again.';}}
    finally{busy=false;}
  }
  reason.onchange=()=>{if(current()){const chosen=Object.hasOwn(reportReasons,reason.value);send.disabled=!ready||!chosen||busy;status.textContent=chosen?'Reference and reason only; no message content. The owner may ask for details.':'Choose a reason. No report has been sent.';}};
  send.onclick=async()=>{
    if(!current()||busy||rejected||(!body&&(!ready||!Object.hasOwn(reportReasons,reason.value))))return;
    if(!body)body={message_id:id,conversation:t.id,owner_id:ready.owner.id,revision:ready.revision,reason:reason.value};
    busy=true;send.disabled=true;reason.disabled=true;check.hidden=true;status.textContent='Sending report…';
    try{
      try{await d.call('/message-reports',{method:'POST',body});}
      catch(e){if(!current())return;handleError(e);if(!current())return;if(e.status>=400&&e.status<500)rejected=true;}
      if(current())await receipt();
    }catch(e){if(current()){handleError(e);if(current()){status.textContent='Report delivery not confirmed. Check status before trying again.';send.hidden=true;check.hidden=false;}}}
    finally{busy=false;}
  };
  check.onclick=async()=>{if(!current()||busy||!body)return;busy=true;check.disabled=true;try{await receipt();}catch(e){if(current()){handleError(e);if(current())status.textContent='Could not check the report. Try checking status again.';}}finally{busy=false;check.disabled=false;}};
  open.onclick=()=>{if(current())messageReportsDialog(v);};
  void load();
}
function messageReportsDialog(v){
  if(!visible(v)||!v.reportsAvailable||navigator.onLine===false)return;
  const owner=app.state.viewer.role==='owner';
  const d=reportModal(v,owner?'Message reports':'My reports',`<p>${owner?'Private to you as workspace owner. Only references and reasons, not message content. Mark reviewed records your review, not a resolution or action.':'Your reports to the workspace owner. Reviewed means the owner marked the case reviewed, not that any action was taken.'}</p>
    <p role="status">Loading reports…</p><div class="moot-forward-batch-list" role="list" aria-label="Report cases"></div><div class="moot-forward-batch-actions"><button type="button" id="moot-reports-refresh">Refresh</button><button type="button" id="moot-reports-newer" hidden>Newer</button><button type="button" id="moot-reports-older" hidden>Older</button></div>`);
  const list=d.root.querySelector('[role=list]'),status=d.root.querySelector('[role=status]'),refresh=d.root.querySelector('#moot-reports-refresh'),older=d.root.querySelector('#moot-reports-older'),newer=d.root.querySelector('#moot-reports-newer');
  let records=new Map(),cursors=[null],next=null,busy=false;
  const current=d.current;
  function parse(r){
    if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.mode!==(owner?'owner':'own')||!Array.isArray(r.items)||r.items.length>20||!(r.next_before===null||Number.isSafeInteger(r.next_before)&&r.next_before>0))throw new Error('Unverified reports.');
    return {...r,items:r.items.map(row=>parseReportCase(v,row))};
  }
  function paint(){
    list.innerHTML=[...records.values()].map(r=>`<div role="listitem" class="moot-report-case" data-report-case="${r.id}"><strong>Report #${r.id} · ${esc(reportReasons[r.reason])}</strong><p>About: <span dir="auto">${esc(reportPersonLabel(r.subject))}</span></p><p>${owner?'From: '+esc(reportPersonLabel(r.reporter)):'To: '+esc(reportPersonLabel(r.owner))}</p><p>${esc(reportScopes[r.source_kind])} #${r.message_id} · ${esc(fmtDateNum(r.source_created_at)+' '+msgTime(r.source_created_at))}</p><p>${r.reviewed_at?'Reviewed by owner':'Awaiting owner review'}</p>${owner&&!r.reviewed_at?`<button type="button" class="btn btn-soft" data-review-report="${r.id}"${busy?' disabled':''}>Mark report #${r.id} reviewed</button>`:''}</div>`).join('');
    older.hidden=next===null;newer.hidden=cursors.length<=1;
  }
  function lock(value){busy=value;refresh.disabled=older.disabled=newer.disabled=value;for(const b of list.querySelectorAll('button'))b.disabled=value;}
  async function page(wanted=cursors){
    if(!current()||busy)return;lock(true);records.clear();list.replaceChildren();older.hidden=newer.hidden=true;status.textContent='Loading reports…';
    try{
      const cursor=wanted.at(-1),path='/message-reports?limit=20'+(cursor?'&before='+cursor:'');
      const first=parse(await d.call(path));if(!current())return;
      // Re-read held projections after current roster check. Reports are
      // deliberate metadata, not retained source visibility or message reads.
      if(first.items.length)verifiedBatchRoster(v,await d.call('/members?view=directory'));if(!current())return;
      const r=first.items.length?parse(await d.call(path)):first;if(!current())return;
      records=new Map(r.items.map(item=>[item.id,item]));cursors=[...wanted];next=r.next_before;
      status.textContent=records.size?records.size+' report'+(records.size===1?'':'s')+' on this page.':'No reports'+(cursors.length>1?' on this page.':' yet.');paint();
    }catch(e){if(current()){handleError(e);if(current())status.textContent='Could not check reports. Refresh to try again.';}}
    finally{if(current())lock(false);}
  }
  refresh.onclick=()=>void page();older.onclick=()=>{if(next!==null)void page([...cursors,next]);};newer.onclick=()=>{if(cursors.length>1)void page(cursors.slice(0,-1));};
  list.onclick=async e=>{
    const button=e.target.closest('button[data-review-report]'),id=Number(button?.dataset.reviewReport),original=records.get(id);
    if(!current()||!owner||busy||!original||original.reviewed_at)return;
    lock(true);status.textContent='Marking report #'+id+' reviewed…';
    try{
      try{await d.call('/message-reports/'+id,{method:'PATCH',body:{reviewed:true}});}catch(e){if(!current())return;handleError(e);}
      if(!current())return;const r=await d.call('/message-reports/'+id);if(!current())return;
      if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.report?.id!==id)throw new Error('Unverified report status.');
      const first=parseReportCase(v,r.report);
      // A late successful read can outlive a removed reporter or subject.
      verifiedBatchRoster(v,await d.call('/members?view=directory'));if(!current())return;
      const latest=await d.call('/message-reports/'+id);if(!current())return;
      if(latest?.room_id!==app.state.room.id||latest.viewer_id!==v.identity.viewer||latest.report?.id!==first.id)throw new Error('Unverified current report.');
      const item=parseReportCase(v,latest.report);records.set(id,item);paint();
      status.textContent=item.reviewed_at?'Report #'+id+' marked reviewed. No moderation action was taken.':'Review not confirmed. Check the current report before trying again.';
    }catch(e){if(current()){handleError(e);if(current()){if([403,404].includes(e.status)){records.delete(id);paint();status.textContent='This report is no longer available. Refresh reports.';}else status.textContent='Review not confirmed. Refresh reports to check the current status.';}}}
    finally{if(current())lock(false);}
  };
  void page();
}
function savedMessagesDialog(v,restore=null){
  if(!visible(v)||!v.savedAvailable)return;
  showDialog('Saved messages','<p class="moot-saved-note">Only you. Links to original messages; deleted or inaccessible messages disappear.</p><p id="moot-saved-status" role="status" tabindex="-1">Loading saved messages…</p><button id="moot-saved-retry" type="button" class="btn btn-soft" hidden>Retry saved messages</button><div id="moot-saved-pages" role="group" aria-label="Saved message pages"><button id="moot-saved-newer" type="button" hidden>Show newer saved</button><button id="moot-saved-older" type="button" hidden>Show older saved</button></div><ul id="moot-saved-list" class="moot-rows moot-saved-list"></ul>');
  const modal=app.modal,list=document.getElementById('moot-saved-list'),status=document.getElementById('moot-saved-status'),retry=document.getElementById('moot-saved-retry'),older=document.getElementById('moot-saved-older'),newer=document.getElementById('moot-saved-newer');
  let cursors=restore?.cursors?.length?[...restore.cursors]:[null],next=null,records=new Map(),controller=null,timer=null,busy=false;
  const current=()=>visible(v)&&app.modal===modal&&list.isConnected;
  const abort=()=>{clearTimeout(timer);controller?.abort();controller=null;};
  const op={abort,prune(kind,allowed){
    if(!current())return;let removed=false;
    for(const [id,row] of records)if(kind==='dm'?row.kind==='dm'&&!allowed.has(row.conversation):isGroup(row.conversation)&&!allowed.has(row.conversation)){records.delete(id);list.querySelector('[data-saved-id="'+id+'"]')?.remove();removed=true;}
    if(removed){status.textContent='Some saved messages are no longer available. Check again.';retry.hidden=false;}
  }};
  v.savedDialog=op;modal.dispose=()=>{abort();if(v.savedDialog===op)v.savedDialog=null;};
  function setBusy(value){busy=value;for(const b of list.querySelectorAll('button'))b.disabled=value;older.disabled=newer.disabled=retry.disabled=value;}
  function begin(message){abort();const c=new AbortController();controller=c;setBusy(true);timer=setTimeout(()=>{if(current()&&controller===c){c.abort();records.clear();list.replaceChildren();status.textContent=message;older.hidden=newer.hidden=true;retry.hidden=false;controller=null;setBusy(false);}},10000);return c;}
  function end(c){if(controller===c){clearTimeout(timer);controller=null;if(current())setBusy(false);}}
  const parse=r=>{
    if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.available!==true||!Array.isArray(r.items)||r.items.length>30||r.next_before!=null&&(typeof r.next_before!=='string'||!r.next_before))throw new Error('Unverified saved message list.');
    const seen=new Set();for(const row of r.items){if(!Number.isSafeInteger(row?.id)||row.id<1||seen.has(row.id)||typeof row.conversation!=='string'||typeof row.preview!=='string'||typeof row.title!=='string'||typeof row.author!=='string'||typeof row.created_at!=='string'||!['room','dm','group','channel'].includes(row.kind))throw new Error('Unverified saved message entry.');seen.add(row.id);}
    return r;
  };
  async function page(wanted=cursors,focusId=null){
    if(!current()||busy)return;
    const c=begin('Saved messages took too long. Retry to check current messages.');records.clear();list.replaceChildren();retry.hidden=older.hidden=newer.hidden=true;status.textContent='Loading saved messages…';
    const cursor=wanted.at(-1),url='/saved-messages?limit=30'+(cursor?'&before='+encodeURIComponent(cursor):'');
    try{
      const first=parse(await api(url,{signal:c.signal,rejectRedirect:true}));
      if(!current()||controller!==c||c.signal.aborted)return;
      // A held valid list can outlive a member's grant. Current scope and
      // current references are both checked before painting any metadata.
      const scope=await globalSearchScope(v,c.signal);
      const r=first.items.length?parse(await api(url,{signal:c.signal,rejectRedirect:true})):first;
      if(!current()||controller!==c||c.signal.aborted)return;
      const tags=directoryChoiceRecords(v,scope.members,[...scope.groups.values()]);
      for(const row of r.items){
        const title=globalSearchTitle(v,scope,row);if(!title)continue;
        const tag=tags.get(row.conversation)?.tag;records.set(row.id,{...row,title,tag});
      }
      cursors=[...wanted];next=r.next_before;
      list.innerHTML=[...records.values()].map(row=>{
        const text=row.preview||({'attachment':'Attachment','poll':'Poll','meeting-summary':'Meeting summary'}[row.message_kind]||'Message');
        const attachment=row.message_kind==='attachment'&&typeof row.attachment_name==='string'?row.attachment_name:null;
        const summary=attachment?'<span dir="auto"><strong class="moot-saved-file-name">'+esc(attachment)+'</strong> · '+esc(row.author||'Message')+(row.preview&&row.preview!=='Attachment: '+attachment&&row.preview!==attachment?' · '+esc(row.preview):'')+'</span>':'<span dir="auto">'+esc(row.author||'Message')+' · '+esc(text)+'</span>';
        return '<li class="moot-saved-row" data-saved-id="'+row.id+'"><button type="button" class="moot-saved-open" data-saved-open="'+row.id+'"><strong dir="auto">'+esc(row.title)+'</strong>'+(row.tag?'<small>Comparison tag '+esc(row.tag)+'</small>':'')+summary+'<small>'+esc(fmtDateNum(row.created_at))+' '+esc(msgTime(row.created_at))+'</small></button><button type="button" class="btn btn-soft moot-saved-remove" data-saved-remove="'+row.id+'" aria-label="Remove saved message">Remove</button></li>';
      }).join('');
      status.textContent=records.size?records.size+' saved message'+(records.size===1?'':'s')+' on this page.':'No saved messages'+(cursors.length>1?' on this page.':' yet. In a message’s menu, choose Save message.');
      older.hidden=!next||wanted.includes(next);newer.hidden=cursors.length<=1;
      if(focusId){const target=list.querySelector('[data-saved-open="'+focusId+'"]');(target||status).focus();}
    }catch(e){if(current()&&controller===c&&!c.signal.aborted){handleError(e);if(current()){records.clear();list.replaceChildren();status.textContent='Could not load current saved messages. Try again.';retry.hidden=false;}}}
    finally{end(c);}
  }
  async function openRow(row){
    if(!current()||busy||navigator.onLine===false)return;
    const c=begin('Checking this message took too long. Retry saved messages.');status.textContent='Checking this saved message…';const path='/messages/'+row.id+'/saved?conversation='+encodeURIComponent(row.conversation),revision=v.rosterRevision;
    try{
      const first=await api(path,{signal:c.signal,rejectRedirect:true});if(!current()||controller!==c||c.signal.aborted)return;
      if(!savedState(v,first,row.conversation,row.id))throw Object.assign(new Error('Saved message changed.'),{unavailable:true});
      const scope=await globalSearchScope(v,c.signal);if(!current()||controller!==c||c.signal.aborted)return;
      if(!globalSearchTitle(v,scope,row))throw Object.assign(new Error('Saved message unavailable.'),{unavailable:true});
      // Exact fresh recheck after scope; no history fetch until source is
      // still saved and visible to this current viewer.
      const final=await api(path,{signal:c.signal,rejectRedirect:true});if(!current()||controller!==c||c.signal.aborted)return;
      if(!savedState(v,final,row.conversation,row.id))throw Object.assign(new Error('Saved message changed.'),{unavailable:true});
      if(v.rosterRevision===revision)reconcileRoster(v,scope.members);
      if(!current()||controller!==c||c.signal.aborted)return;
      if(row.kind==='dm'&&!member(row.peer_id))throw new Error('Current contact unavailable.');
      if(isGroup(row.conversation)){
        const fresh=scope.groups.get(row.conversation),i=v.groups.findIndex(g=>g.id===row.conversation);
        if(!fresh)throw new Error('Current group unavailable.');
        if(i>=0)v.groups[i]=fresh;else v.groups.push(fresh);
      }
      const context={kind:'saved',cursors:[...cursors],id:row.id};closeModal();void select(v,row.conversation,row.peer_id,true,false,true,null,context);
    }catch(e){if(current()&&controller===c&&!c.signal.aborted){handleError(e);if(current()){if(e.unavailable||[403,404].includes(e.status)){records.delete(row.id);list.querySelector('[data-saved-id="'+row.id+'"]')?.remove();status.textContent='That saved message is no longer available. Check again.';}else status.textContent='Could not check this saved message. Try again.';retry.hidden=false;}}}
    finally{end(c);}
  }
  list.addEventListener('click',async e=>{
    const open=e.target.closest('[data-saved-open]'),remove=e.target.closest('[data-saved-remove]');if(!current()||busy||(!open&&!remove))return;
    const row=records.get(Number(open?.dataset.savedOpen||remove?.dataset.savedRemove));if(!row)return;
    if(open){void openRow(row);return;}
    if(navigator.onLine===false){status.textContent='Reconnect before removing a saved message.';return;}
    setBusy(true);status.textContent='Removing saved message…';
    try{const r=await mutateSaved(v,row.conversation,row.id,false);if(!current()||!r)return;setBusy(false);if(r.matches)void page(cursors);else{status.textContent='Removal not confirmed. Check current saved messages.';retry.hidden=false;}}
    catch(e){if(current()){handleError(e);if(current()){if([403,404].includes(e.status)){records.delete(row.id);list.querySelector('[data-saved-id="'+row.id+'"]')?.remove();}status.textContent='Could not confirm removal. Check current saved messages.';retry.hidden=false;}}}
    finally{if(current()&&!controller)setBusy(false);}
  });
  retry.addEventListener('click',()=>void page(cursors));older.addEventListener('click',()=>{if(next&&!cursors.includes(next))void page([...cursors,next]);});newer.addEventListener('click',()=>{if(cursors.length>1)void page(cursors.slice(0,-1));});
  void page(cursors,restore?.id??null);
}
async function showPins(v,t) {
  if(!active(v,t))return;
  showDialog('Pinned messages · '+threadTitle(t),'<p id="moot-pin-status" role="status">Loading pinned messages…</p><ul id="moot-pinned" class="moot-rows"></ul><button type="button" id="moot-pins-more" hidden>Load older pins</button>');
  const list=document.getElementById('moot-pinned'),status=document.getElementById('moot-pin-status');
  const more=document.getElementById('moot-pins-more');
  const seen=new Set();
  let before=null, loading=false;
  async function page(){
    if(!active(v,t)||!list.isConnected||loading)return;
    loading=true;more.disabled=true;
    try {
      const suffix=before==null?'':'&before='+before;
      const r=await api('/messages?conversation='+encodeURIComponent(t.id)+'&pinned=1&limit=30'+suffix);
      if(!active(v,t)||!list.isConnected)return;
      const results=parsePage(t,r).reverse();
      const fresh=results.filter(m=>!seen.has(m.id));
      for(const m of fresh)seen.add(m.id);
      add(list,fresh.map(m=>`<li>${button('jump-message',esc(Array.from(m.text||'').slice(0,140).join('')),'data-id="'+Number(m.id)+'"')}</li>`).join(''));
      before=results.at(-1)?.id??before;
      more.hidden=!(r.has_older&&fresh.length&&before);
      status.textContent=seen.size?seen.size+' pinned messages shown':'No pinned messages in this conversation.';
      if(more.hidden&&document.activeElement===more) list.querySelector('li:last-child button')?.focus({preventScroll:true});
    }catch(error) {
      if(!active(v,t)||!list.isConnected)return;
      handleError(error);
      status.textContent='Could not load pinned messages.';
    }finally {loading=false;more.disabled=false;}
  }
  more.addEventListener('click',page);
  await page();
}
// SQLite LIKE on the stock server folds ASCII case only; preserve the exact matched
// source text. Slice surrounding code points, never a UTF-16 half-surrogate.
function searchExcerpt(text,term) {
  if(!term)return esc(Array.from(text).slice(0,140).join(''));
  const fold=s=>s.replace(/[A-Z]/g,ch=>ch.toLowerCase());
  const pos=fold(text).indexOf(fold(term));
  if(pos<0)return esc(Array.from(text).slice(0,140).join(''));
  const left=Array.from(text.slice(0,pos)),right=Array.from(text.slice(pos+term.length));
  return (left.length>42?'…':'')+esc(left.slice(-42).join(''))+'<mark>'+esc(text.slice(pos,pos+term.length))+
    '</mark>'+esc(right.slice(0,82).join(''))+(right.length>82?'…':'');
}
function searchFileName(name,term){
  if(!term)return esc(name);
  const fold=s=>s.replace(/[A-Z]/g,ch=>ch.toLowerCase()),pos=fold(name).indexOf(fold(term));
  return pos<0?esc(name):esc(name.slice(0,pos))+'<mark>'+esc(name.slice(pos,pos+term.length))+'</mark>'+esc(name.slice(pos+term.length));
}
// Fresh ordinary scopes after the search response prevent a delayed result
// from painting text for a now-removed chat/contact. Never cache result text.
async function globalSearchScope(v,signal,zone=null){
  const [m,g,r]=await Promise.all([
    api('/members?view=directory',{signal,rejectRedirect:true}),
    api('/chat-groups',{signal,rejectRedirect:true}),
    zone?api('/room',{signal,rejectRedirect:true}):null,
  ]);
  if(!visible(v)||signal.aborted)throw new Error('Search no longer current.');
  if(!Array.isArray(m.members)||m.members.some(x=>typeof x?.id!=='string'||typeof x.name!=='string')||
      !m.members.some(x=>x.id===v.identity.viewer)||!Array.isArray(g.groups)||
      g.groups.some(x=>!isGroup(x?.id)||typeof x.title!=='string'||!Array.isArray(x.member_ids)||!x.member_ids.includes(v.identity.viewer)))
    throw new Error('Unverified search scope.');
  if(zone&&(r?.room?.info?.id!==app.state.room.id||r.room.info.viewer?.id!==v.identity.viewer||r.room.info.timezone!==zone||app.state.room.timezone!==zone))
    throw Object.assign(new Error('Room timezone changed.'),{zoneChanged:true});
  return {members:new Map(m.members.map(x=>[x.id,x])),groups:new Map(g.groups.map(x=>[x.id,x]))};
}
function globalSearchTitle(v,scope,h){
  if(h.kind==='room'&&h.conversation==='room'&&h.peer_id==null)return app.state.room.name;
  if(h.kind==='dm'&&typeof h.peer_id==='string'&&h.peer_id!==v.identity.viewer&&h.conversation===chatId(v.identity.viewer,h.peer_id))return scope.members.get(h.peer_id)?.name;
  if(['group','channel'].includes(h.kind)&&h.conversation.startsWith(h.kind+':')&&h.peer_id==null)return scope.groups.get(h.conversation)?.title;
  return undefined;
}
function searchDayMatches(wire,filters){
  if(!filters.day)return true;
  try{
    const date=new Date(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}$/.test(wire)?wire+'Z':wire);
    const parts=Object.fromEntries(new Intl.DateTimeFormat('en-US',{timeZone:filters.zone,year:'numeric',month:'2-digit',day:'2-digit'}).formatToParts(date).map(p=>[p.type,p.value]));
    return parts.year.padStart(4,'0')+'-'+parts.month+'-'+parts.day===filters.day;
  }catch{return false;}
}
function globalSearchDialog(v,restore=null){
  if(!visible(v))return;
  const filesAvailable=app.state?.chat_attachments_available===true;
  const modes=`<div class="om-global-search-modes" role="group" aria-label="Search type"><button type="button" data-search-mode="messages" aria-pressed="true">Messages</button>${filesAvailable?'<button type="button" data-search-mode="files" aria-pressed="false">Photos &amp; files</button>':''}<button type="button" data-search-mode="links" aria-pressed="false">Links</button></div>`;
  showDialog('Search all chats',`${modes}<form id="moot-search-form"><label for="moot-query" id="moot-query-label">Search messages in your chats</label><input id="moot-query" name="q" type="search" maxlength="120" data-autofocus><button type="button" id="moot-link-filters" aria-expanded="false" aria-controls="moot-search-filter-fields" hidden>Filters</button><div class="om-global-filter-fields" id="moot-search-filter-fields"><label for="moot-search-sender">From</label><select id="moot-search-sender" name="sender" disabled><option value="">Anyone</option></select><label for="moot-search-day">Date</label><input id="moot-search-day" name="day" type="date" min="0001-01-01" max="9999-12-31" aria-describedby="moot-date-zone"><small id="moot-date-zone" class="muted"></small></div><button type="submit" id="moot-global-submit">Search</button></form><small id="moot-search-contact-status" role="status" hidden></small><button type="button" class="btn btn-soft" id="moot-search-retry-contacts" hidden>Retry contacts</button><p id="moot-search-status" role="status" tabindex="-1"></p><button type="button" class="btn btn-soft" id="moot-search-retry" hidden>Retry search</button><div id="moot-search-pages" aria-label="Search result pages" role="group" hidden><button type="button" id="moot-search-newer" hidden>Show newer matches</button><button type="button" id="moot-search-older" hidden>Show older matches</button><button type="button" class="btn btn-soft" id="moot-global-links-refresh" aria-label="Refresh links" hidden>Refresh</button></div><ul id="moot-results" class="moot-rows om-global-results"></ul>`);
  const form=document.getElementById('moot-search-form'),status=document.getElementById('moot-search-status'),results=document.getElementById('moot-results'),pages=document.getElementById('moot-search-pages'),newer=document.getElementById('moot-search-newer'),older=document.getElementById('moot-search-older'),modal=app.modal,refreshLinks=document.getElementById('moot-global-links-refresh');
  const current=()=>visible(v)&&app.modal===modal&&form.isConnected;
  const zone=app.state.room.timezone||'UTC',sender=form.elements.sender,day=form.elements.day,q=form.elements.q;
  form.querySelector('#moot-date-zone').textContent='Dates use '+zone+' room time.';
  const getFilters=()=>({sender:sender.value||null,day:day.value||null,zone:day.value?zone:null});
  const filtered=f=>Boolean(f.sender||f.day);
  const sameFilters=(a,b)=>a.sender===b.sender&&a.day===b.day&&a.zone===b.zone;
  day.value=restore?.filters?.day||'';
  // Keep the exact already-chosen sender while its current name is checked;
  // do not silently broaden a restored search to Anyone.
  if(restore?.filters?.sender){sender.add(new Option('Previous sender (checking…)',restore.filters.sender));sender.value=restore.filters.sender;}
  // One bounded operation covers both the request and its fresh-scope verification.
  const deadlineMs=10000;
  let rosterController=null,rosterTimer=null;
  const contactStatus=document.getElementById('moot-search-contact-status'),retryContacts=document.getElementById('moot-search-retry-contacts'),retrySearch=document.getElementById('moot-search-retry');
  function paintSenders(members,selected=sender.value){
    const people=[...members.values()].sort((a,b)=>a.name.localeCompare(b.name));
    const nameKey=m=>m.name.normalize('NFKC').toLowerCase();
    const counts=new Map(),tails=new Map();for(const m of people){counts.set(nameKey(m),(counts.get(nameKey(m))||0)+1);tails.set(m.id.slice(-6),(tails.get(m.id.slice(-6))||0)+1);}
    sender.replaceChildren(new Option('Anyone',''));
    for(const m of people){
      const label=m.name+(m.id===v.identity.viewer?' (you)':'')+(counts.get(nameKey(m))>1?' · '+(m.app||m.role||'contact')+' · '+(tails.get(m.id.slice(-6))>1?m.id:'…'+m.id.slice(-6)):'');
      sender.add(new Option(label,m.id));
    }
    sender.value=members.has(selected)?selected:'';
    sender.disabled=false;
    return !selected||members.has(selected);
  }
  let displayed=null,nextBefore=null,controller=null,operationTimer=null,retryContext=null,opening=false,interacted=false,mode=restore?.mode==='links'?'links':filesAvailable&&restore?.mode==='files'?'files':'messages';
  const modeControls=[...form.closest('.moot-modal').querySelectorAll('[data-search-mode]')];
  const linkFilters=form.querySelector('#moot-link-filters'),filterFields=form.querySelector('#moot-search-filter-fields'),submit=form.querySelector('#moot-global-submit');
  let linksFilterExpanded=Boolean(restore?.filters?.sender||restore?.filters?.day);
  function paintFilters(){
    const links=mode==='links',applied=filtered(getFilters());
    if(links&&applied)linksFilterExpanded=true;
    const expanded=!links||linksFilterExpanded;
    linkFilters.hidden=!links||applied;filterFields.hidden=submit.hidden=!expanded;
    linkFilters.setAttribute('aria-expanded',String(linksFilterExpanded));
    linkFilters.textContent=linksFilterExpanded?'Hide filters':'Filters';
  }
  linkFilters.addEventListener('click',()=>{linksFilterExpanded=!linksFilterExpanded;paintFilters();});
  const paintMode=()=>{for(const b of modeControls)b.setAttribute('aria-pressed',String(b.dataset.searchMode===mode));q.hidden=mode==='links';form.querySelector('#moot-query-label').hidden=mode==='links';refreshLinks.hidden=mode!=='links';form.querySelector('#moot-query-label').textContent=mode==='files'?'Search file names and captions':'Search messages in your chats';older.textContent=mode==='links'?'Older messages':'Show older matches';newer.textContent=mode==='links'?'Newer messages':'Show newer matches';paintFilters();};
  paintMode();
  q.value=restore?(restore.mode==='links'?'':restore.term||''):(v.query||'');
  const clear=()=>{results.replaceChildren();pages.hidden=true;displayed=null;nextBefore=null;};
  const setPagesBusy=busy=>{older.disabled=newer.disabled=refreshLinks.disabled=busy;};
  function cancelOperation(){
    clearTimeout(operationTimer);operationTimer=null;
    if(v.search===controller)v.search=null;
    controller?.abort();controller=null;opening=false;retryContext=null;retrySearch.hidden=true;setPagesBusy(false);
  }
  function beginOperation(context,message){
    cancelOperation();const c=new AbortController();controller=c;v.search=c;
    operationTimer=setTimeout(()=>{
      if(!current()||controller!==c||c.signal.aborted)return;
      // Abort the exact controller used by all verification reads. Release the
      // UI immediately even if a separate directory refresh is still pending.
      cancelOperation();clear();status.textContent=message;
      retryContext=context;retrySearch.hidden=false;retrySearch.focus();
    },deadlineMs);
    return c;
  }
  function endOperation(c){
    if(controller!==c)return;
    clearTimeout(operationTimer);operationTimer=null;
    if(v.search===c)v.search=null;
    c.abort();controller=null;opening=false;setPagesBusy(false);
  }
  function cancelRoster(){clearTimeout(rosterTimer);rosterTimer=null;rosterController?.abort();rosterController=null;}
  modal.dispose=()=>{cancelRoster();cancelOperation();if(v.globalSearchDialog?.form===form)v.globalSearchDialog=null;};
  retrySearch.addEventListener('click',()=>{
    const context=retryContext;
    if(!current()||!context||context.mode!==mode||!sameFilters(context.filters,getFilters()))return;
    interacted=true;void run(context.term,context.cursors,context.id??null);
  });
  v.globalSearchDialog={form,prune(kind,ids){
    if(!current())return;
    let removed=false;
    if(kind==='dm'&&sender.value&&!ids.has(sender.value)){
      interacted=true;cancelOperation();clear();sender.value='';status.textContent='That sender is no longer available. Choose a current contact.';removed=true;
    }
    if(kind==='dm'&&v.roster&&!sender.disabled){paintSenders(v.roster);paintFilters();}
    for(const el of results.querySelectorAll('button[data-conversation]')){
      const target=el.dataset.kind==='dm'?el.dataset.peer:el.dataset.conversation;
      if((kind==='dm'?el.dataset.kind==='dm':['group','channel'].includes(el.dataset.kind))&&!ids.has(target)){el.closest('li')?.remove();removed=true;}
    }
    if(removed)status.textContent='Some matches are no longer available. Search again to refresh.';
  }};
  async function run(term,cursors,restoreId=null,paging=false){
    if(!current()||opening)return;
    const constraints=getFilters();if(!term&&!filtered(constraints)){status.textContent='Enter a phrase or choose a sender or date.';return;}
    const before=cursors.at(-1),wantedMode=mode;
    // Every explicit renderer-supported HTTP(S) link includes ASCII http. Existing
    // literal scoped search bounds this conservative candidate superset; only
    // the exact browser classifier selects visible links. Never auto-scan pages.
    if(wantedMode==='links')term='http';
    const c=beginOperation({term,cursors:[...cursors],mode:wantedMode,filters:constraints,id:restoreId},'Search took too long. Retry to check current chats.');
    status.textContent=wantedMode==='links'?'Checking messages…':'Searching…';setPagesBusy(true);
    if(!paging)clear();
    try{
      const args=new URLSearchParams({limit:20,q:term});if(before)args.set('before',before);
      for(const [key,value] of Object.entries(constraints))if(value)args.set(key,value);
      const r=await api((wantedMode==='files'?'/search/all-files':'/search/all')+'?'+args.toString(),{signal:c.signal,rejectRedirect:true});
      if(!current()||c.signal.aborted||mode!==wantedMode)return;
      if((app.state.room.id&&r.room_id!==app.state.room.id)||r.viewer_id!==v.identity.viewer||typeof r.query!=='string'||(!r.query&&!filtered(constraints))||(wantedMode==='links'&&r.query!=='http')||(filtered(constraints)?!r.filters||!sameFilters(r.filters,constraints):r.filters!=null)||!Array.isArray(r.hits)||r.hits.length>20||
          r.hits.some((h,i)=>!Number.isSafeInteger(h?.id)||h.id<1||(before&&h.id>=before)||(i>0&&h.id>=r.hits[i-1].id)||
            typeof h.conversation!=='string'||typeof h.kind!=='string'||typeof h.title!=='string'||typeof h.author!=='string'||typeof h.text!=='string'||typeof h.created_at!=='string'||(constraints.sender&&h.sender_id!==constraints.sender)||!searchDayMatches(h.created_at,constraints)||(wantedMode==='files'&&(!safeChatFileName(h.file_name)||!Number.isSafeInteger(h.file_size)||h.file_size<1||h.file_size>CHAT_FILE_LIMIT))))
        throw new Error('Unverified search results.');
      const next=r.next_before??null;
      if(next!==null&&(!Number.isSafeInteger(next)||next!==r.hits.at(-1)?.id||(before&&next>=before)))throw new Error('Unverified search cursor.');
      const scope=await globalSearchScope(v,c.signal,constraints.zone);
      if(constraints.sender&&!scope.members.has(constraints.sender)){
        if(current()&&!c.signal.aborted){paintSenders(scope.members,'');paintFilters();clear();status.textContent='That sender is no longer available. Choose a current contact.';}
        return;
      }
      if(!current()||c.signal.aborted||mode!==wantedMode)return;
      const scoped=r.hits.map(h=>({h,title:globalSearchTitle(v,scope,h)})).filter(x=>typeof x.title==='string');
      const hits=wantedMode==='links'?scoped.map(x=>({...x,links:messageLinkParts(x.h.text).filter(p=>p.href)})).filter(x=>x.links.length):scoped;
      displayed={term:r.query,cursors,mode:wantedMode,filters:constraints};nextBefore=next;
      status.textContent=hits.length?`${hits.length} ${hits.length===1?'match':'matches'} on this page${r.query?' for “'+r.query+'”':''}`:wantedMode==='files'?'No matching files on this page.':'No matching messages on this page.';
      if(wantedMode==='links')status.textContent=(hits.length?hits.length+' linked '+(hits.length===1?'message':'messages')+' on this page.':'No links in this batch.')+(next!==null?' Older messages may contain links.':' No older link candidates.');
      if(scoped.length!==r.hits.length)status.textContent+=' Some matches are no longer available.';
      results.replaceChildren();
      for(const {h,title,links} of hits){
        const li=document.createElement('li'),btn=document.createElement('button');
        btn.type='button';btn.dataset.id=String(h.id);btn.dataset.conversation=h.conversation;btn.dataset.kind=h.kind;btn.dataset.peer=h.peer_id||'';
        const meta='<span class="om-global-hit-chat"><strong>'+esc(title)+'</strong><span>'+esc(h.kind==='dm'?'Direct chat':h.kind==='room'?'Room':h.kind==='channel'?'Channel':'Group')+'</span></span><span class="moot-hit-meta"><strong>'+esc(h.author)+'</strong><time datetime="'+esc(h.created_at)+'">'+esc(msgTime(h.created_at))+'</time></span>';
        if(wantedMode==='files'){
          btn.dataset.fileName=h.file_name;btn.dataset.fileSize=String(h.file_size);
          const caption=h.text===('Attachment: '+h.file_name)||h.file_name==='Voice message'&&h.text==='Voice message'?'':h.text;
          btn.innerHTML=meta+'<span class="om-global-file-name" dir="auto">'+searchFileName(h.file_name,r.query)+'</span><span class="om-global-file-size">'+esc(chatFileSize(h.file_size))+'</span>'+(caption?'<span class="moot-hit-excerpt">'+searchExcerpt(caption,r.query)+'</span>':'');
        }else if(wantedMode==='links'){
          // A generated attachment label cannot contain HTTP(S): valid ordinary
          // filenames reject both colon and slash; generated voice label is fixed.
          btn.dataset.links=JSON.stringify(links);
          btn.innerHTML=meta+'<span class="om-global-file-name" dir="auto">'+esc(links[0].text)+'</span><span class="om-global-file-size">'+esc(links[0].host+(links.length>1?' · +'+(links.length-1)+' more':''))+'</span>';
        }else btn.innerHTML=meta+'<span class="moot-hit-excerpt">'+searchExcerpt(h.text,r.query)+'</span>';
        btn.addEventListener('click',()=>void openHit(btn));li.append(btn);results.append(li);
      }
      newer.hidden=cursors.length===1;older.hidden=next===null;
      refreshLinks.hidden=wantedMode!=='links'||(!newer.hidden&&!older.hidden);pages.hidden=newer.hidden&&older.hidden&&refreshLinks.hidden;
      const focus=restoreId!==null?[...results.querySelectorAll('button')].find(el=>Number(el.dataset.id)===restoreId):paging?results.querySelector('button'):null;
      if(restoreId!==null&&!focus)status.textContent+=' The previous result is no longer on this page.';
      if(paging||restoreId!==null)(focus||status).focus();
    }catch(error){
      if(current()&&!c.signal.aborted){
        handleError(error);
        if(current()){clear();if(wantedMode==='links'){older.hidden=newer.hidden=true;refreshLinks.hidden=false;pages.hidden=false;}status.textContent=error.zoneChanged||error.status===409?'Room timezone changed. Close search and choose the date again.':'Could not search current chats. Reconnect and try again.';}
      }
    }finally{endOperation(c);}
  }
  async function openHit(btn){
    if(!displayed||opening||!current()||!btn.isConnected)return;
    if(navigator.onLine===false){status.textContent='Offline. Reconnect before opening a result.';return;}
    const record={id:Number(btn.dataset.id),conversation:btn.dataset.conversation,kind:btn.dataset.kind,peer_id:btn.dataset.peer||null};
    const context={term:displayed.term,cursors:[...displayed.cursors],id:record.id,mode:displayed.mode,filters:displayed.filters};
    if(context.mode==='links')record.links=btn.dataset.links;
    if(context.mode==='files'){record.fileName=btn.dataset.fileName;record.fileSize=Number(btn.dataset.fileSize);}
    const c=beginOperation({...context,id:null},'Checking this message took too long. Retry search before choosing it again.');opening=true;
    for(const b of results.querySelectorAll('button'))b.disabled=true;
    status.textContent='Checking this message…';
    try{
      const response=await api('/messages/'+record.id,{signal:c.signal,rejectRedirect:true});
      if(!current()||c.signal.aborted)return;
      const m=response.message,fold=s=>s.replace(/[A-Z]/g,ch=>ch.toLowerCase());
      if(!m||m.id!==record.id||m.conversation!==record.conversation||typeof m.text!=='string')throw new Error('Unverified message.');
      if(m.deleted_at||(context.filters.sender&&m.author_id!==context.filters.sender)||!searchDayMatches(m.created_at,context.filters))throw Object.assign(new Error('Search result changed.'),{unavailable:true});
      const matchedCaption=fold(m.text).includes(fold(context.term));
      if(context.mode==='files'){
        const file=chatAttachment(m),name=file?.voice_note?'Voice message':file?.name;
        if(!file||name!==record.fileName||file.size!==record.fileSize||(!matchedCaption&&!fold(name).includes(fold(context.term))))
          throw Object.assign(new Error('Search result changed.'),{unavailable:true});
      }else if(context.mode==='links'){
        if(JSON.stringify(sharedMessageLinks(m))!==record.links)throw Object.assign(new Error('Search result changed.'),{unavailable:true});
      }else if(!matchedCaption)throw Object.assign(new Error('Search result changed.'),{unavailable:true});
      const scope=await globalSearchScope(v,c.signal,context.filters.zone);
      if(!current()||c.signal.aborted)return;
      if((context.filters.sender&&!scope.members.has(context.filters.sender))||!globalSearchTitle(v,scope,record))throw Object.assign(new Error('Search result unavailable.'),{unavailable:true});
      if(record.kind==='dm'&&!member(record.peer_id))await refreshRoster(v);
      if(['group','channel'].includes(record.kind)&&!groupFor(v,record.conversation))await refreshDirectory(v);
      if(!current()||c.signal.aborted)return;
      if(record.kind==='dm'&&!member(record.peer_id)||['group','channel'].includes(record.kind)&&!groupFor(v,record.conversation))throw new Error('Chat directory changed.');
      closeModal();await select(v,record.conversation,record.peer_id,true,false,true,null,context);
    }catch(error){
      if(current()&&!c.signal.aborted){
        handleError(error);
        if(current()){
          if(error.unavailable||[403,404].includes(error.status)){btn.closest('li')?.remove();status.textContent='This search result is no longer available. Search again.';}
          else if(error.zoneChanged){clear();status.textContent='Room timezone changed. Close search and choose the date again.';}else status.textContent='Could not check this message. Reconnect and try again.';
        }
      }
    }finally{
      if(controller===c){endOperation(c);if(current())for(const b of results.querySelectorAll('button'))b.disabled=false;}
    }
  }
  for(const b of modeControls)b.addEventListener('click',()=>{
    if(!current()||b.dataset.searchMode===mode)return;
    interacted=true;cancelOperation();mode=b.dataset.searchMode;if(mode==='links')linksFilterExpanded=filtered(getFilters());clear();paintMode();status.textContent='';
    if(mode==='links')void run('http',[null]);else if(q.value.trim()||filtered(getFilters()))void run(q.value.trim(),[null]);
  });
  const changed=()=>{interacted=true;cancelOperation();clear();paintFilters();status.textContent='';};
  q.addEventListener('input',changed);sender.addEventListener('change',changed);day.addEventListener('input',changed);
  form.addEventListener('submit',e=>{e.preventDefault();interacted=true;cancelOperation();void run(mode==='links'?'http':q.value.trim(),[null]);});
  refreshLinks.addEventListener('click',()=>{if(mode==='links'){cancelOperation();void run('http',[null]);}});
  older.addEventListener('click',()=>{if(displayed&&nextBefore)void run(displayed.term,[...displayed.cursors,nextBefore],null,true);});
  newer.addEventListener('click',()=>{if(displayed&&displayed.cursors.length>1)void run(displayed.term,displayed.cursors.slice(0,-1),null,true);});
  // The picker is populated only from the ordinary current directory. Give
  // this independent read its own bounded recovery, without replaying search.
  function loadSearchContacts(retrying=false){
    cancelRoster();const c=new AbortController();rosterController=c;
    sender.disabled=true;retryContacts.hidden=true;contactStatus.hidden=true;
    const activeRoster=()=>current()&&rosterController===c&&!c.signal.aborted;
    const failed=message=>{cancelRoster();sender.disabled=true;contactStatus.textContent=message;contactStatus.hidden=false;retryContacts.hidden=false;if(!interacted&&!controller)retryContacts.focus();};
    rosterTimer=setTimeout(()=>{if(activeRoster())failed('Contacts took too long to load. Retry to choose a sender.');},deadlineMs);
    void globalSearchScope(v,c.signal).then(scope=>{
      if(!activeRoster())return;cancelRoster();
      if(!paintSenders(scope.members,(!interacted&&restore?.filters?.sender)||sender.value)){
        clear();status.textContent='That sender is no longer available. Choose a current contact.';return;
      }
      paintFilters();
      if(!interacted&&restore?.filters?.zone&&restore.filters.zone!==zone){status.textContent='Room timezone changed. Choose the date again.';return;}
      if(restore&&!interacted&&!retrying)void run(restore.mode==='links'?'http':restore.term,restore.cursors||[null],restore.id);
      else if(restore&&!interacted&&retrying){
        status.textContent='Contacts loaded. Retry search to check current chats.';
        retryContext={term:mode==='links'?'http':restore.term,cursors:restore.cursors||[null],mode,filters:getFilters(),id:restore.id};retrySearch.hidden=false;retrySearch.focus();
      }
    }).catch(error=>{if(activeRoster()){handleError(error);if(activeRoster())failed('Could not load current contacts. Retry to choose a sender.');}});
  }
  retryContacts.addEventListener('click',()=>{if(current())loadSearchContacts(true);});
  loadSearchContacts();
  if(!restore&&q.value.trim())void run(q.value.trim(),[null]);
}
function searchDialog(v,t,restore=false){
  const stored=restore?t.returnSearch:null;
  showDialog('Search '+threadTitle(t),`<form id="moot-search-form"><label for="moot-query">Search ${t.peer?'this direct message':isGroup(t.id)?'this conversation':'room messages'}</label><input id="moot-query" name="q" type="search" maxlength="120" required data-autofocus><button type="submit">Search</button></form><p id="moot-search-status" role="status" tabindex="-1"></p><div id="moot-search-pages" aria-label="Search result pages" role="group" hidden><button type="button" id="moot-search-newer" hidden>Show newer matches</button><button type="button" id="moot-search-older" hidden>Show older matches</button></div><ul id="moot-results" class="moot-rows"></ul>`);
  const form=document.getElementById('moot-search-form'), status=document.getElementById('moot-search-status'),
    results=document.getElementById('moot-results'),pages=document.getElementById('moot-search-pages'),
    newer=document.getElementById('moot-search-newer'),older=document.getElementById('moot-search-older');
  let displayed=null, nextBefore=null;
  form.elements.q.value=stored?.term||'';
  async function run(term,cursors,restoreId=null,paging=false) {
    if(!active(v,t)||!term)return;
    v.search?.abort(); const c=new AbortController(); v.search=c;
    const before=cursors.at(-1);
    status.textContent='Searching…';older.disabled=newer.disabled=true;
    if(!paging){results.replaceChildren();pages.hidden=true;displayed=null;nextBefore=null;}
    try{
      const r=await api('/search?limit=20&conversation='+encodeURIComponent(t.id)+'&q='+encodeURIComponent(term)+(before?'&before='+before:''),{signal:c.signal});
      if(!active(v,t)||c.signal.aborted||!form.isConnected)return;
      const hits=parsePage(t,r).reverse(), next=r.next_before??null;
      if(next!==null&&(!Number.isSafeInteger(next)||next<1||next!==hits.at(-1)?.id||(before&&next>=before)))throw new Error('Invalid search cursor');
      displayed={term,cursors};nextBefore=next;
      const first=20*(cursors.length-1)+1;
      status.textContent=hits.length?(first===1&&!next?`${hits.length} ${hits.length===1?'match':'matches'} for “${term}”`:`Matches ${first}–${first+hits.length-1} for “${term}”`):'No matching messages on this page.';
      results.replaceChildren();
      add(results,hits.map(m=>`<li>${button('search-hit','<span class="moot-hit-meta"><strong>'+esc(m.author)+'</strong><time datetime="'+esc(m.created_at)+'" title="'+esc(fmtDateLong(m.created_at))+'">'+esc(msgTime(m.created_at))+'</time></span><span class="moot-hit-excerpt">'+searchExcerpt(String(m.text||''),term)+'</span>','data-id="'+Number(m.id)+'"')}</li>`).join(''));
      newer.hidden=cursors.length===1;older.hidden=next===null;pages.hidden=newer.hidden&&older.hidden;
      // Keep just the page boundary and selected ID (never cached message text).
      results.dataset.query=term;results.dataset.cursors=JSON.stringify(cursors);
      if(restoreId!==null){
        const row=[...results.querySelectorAll('button')].find(el=>Number(el.dataset.id)===restoreId);
        if(!row)status.textContent+=' The previous result is no longer on this page.';
        (row||status).focus();
      }else if(paging)(results.querySelector('button')||status).focus();
    }catch(err){
      if(active(v,t)&&!c.signal.aborted&&form.isConnected){
        handleError(err);status.textContent=paging?'Could not load that page. Your current results are still here.':'Could not search this conversation.';
      }
    }finally{if(!c.signal.aborted&&form.isConnected)older.disabled=newer.disabled=false;}
  }
  older.addEventListener('click',()=>{if(displayed&&nextBefore)void run(displayed.term,[...displayed.cursors,nextBefore],null,true);});
  newer.addEventListener('click',()=>{if(displayed&&displayed.cursors.length>1)void run(displayed.term,displayed.cursors.slice(0,-1),null,true);});
  form.addEventListener('submit',e=>{e.preventDefault();void run(form.elements.q.value.trim(),[null]);});
  if(stored)void run(stored.term,stored.cursors||[null],stored.id);
}

function privateReplyTarget(v,t,m){
  const g=t&&groupFor(v,t.id);
  if(!g||g.kind!=='group'||!m||m.conversation!==t.id||m.deleted_at||m.poll||
    !['chat','message','reply','forward','attachment'].includes(m.kind)||
    !m.author_id||m.author_id===v.identity?.viewer||!g.member_ids.includes(m.author_id))return null;
  return member(m.author_id)||null;
}
function samePrivateReplySource(a,b){
  if(!a||!b||a.deleted_at||b.deleted_at)return false;
  if(!['id','conversation','author_id','kind','text','created_at','edited_at','reply_to'].every(k=>a[k]===b[k]))return false;
  const am=chatAttachment(a),bm=chatAttachment(b);
  return (!am&&!bm)||(am&&bm&&sameFileMeta(am,bm));
}
function returnPrivateGroup(v,t,fromHistory=false){
  const back=t?.privateReplyReturn;
  if(!active(v,t)||!back||!groupFor(v,back.group))return;
  t.privateReplyReturn=null;
  void select(v,back.group,null,true,fromHistory,false,back);
}
function privateReplyDialog(v,t,id){
  if(!active(v,t)||!t.ready||t.revoked||navigator.onLine===false)return;
  const source=t.messages.find(m=>m.id===id),peer=privateReplyTarget(v,t,source);
  if(!peer)return;
  const exact={...source},target={id:peer.id,name:peer.name};
  showDialog('Reply privately','<div class="moot-private-destination">'+peopleAvatar(peer)+'<strong dir="auto">'+esc(peer.name)+'</strong></div><p class="moot-private-reply-note">Open a direct chat with this group message’s sender. Nothing from the group message is copied or sent. Your existing drafts remain unchanged.</p><p id="moot-private-reply-status" role="status"></p><button type="button" class="btn btn-primary" id="moot-private-reply-open">Open direct chat</button>');
  const modal=app.modal,session=app.sessionAbort.signal,c=new AbortController(),status=document.getElementById('moot-private-reply-status'),go=document.getElementById('moot-private-reply-open');
  if(!modal||!go||session.aborted)return;
  const abort=()=>{c.abort();if(app.modal===modal)closeModal();};
  modal.dispose=()=>{c.abort();session.removeEventListener('abort',abort);};
  session.addEventListener('abort',abort,{once:true});
  const current=()=>app.modal===modal&&!c.signal.aborted&&!session.aborted&&active(v,t)&&t.ready&&!t.revoked&&navigator.onLine!==false&&go.isConnected;
  const targetStill=()=>privateReplyTarget(v,t,t.messages.find(m=>m.id===id))?.id===target.id&&member(target.id)?.name===target.name;
  const unavailable=()=>{if(current()){status.textContent='This message or sender changed or is no longer available. Close and open the action again from the chat.';go.disabled=true;}};
  go.addEventListener('click',async()=>{
    if(!current()||go.disabled)return;
    if(!targetStill()||!samePrivateReplySource(exact,t.messages.find(m=>m.id===id))){unavailable();return;}
    go.disabled=true;status.textContent='Checking current sender…';
    try{
      const response=await api('/messages/'+id,{signal:c.signal,rejectRedirect:true});
      if(!current())return;
      if(!samePrivateReplySource(exact,response.message)){unavailable();return;}
      // Canonical group IDs are route-safe (group: + lowercase ID); stock native paths retain the literal colon.
      const r=await api('/chat-groups/'+t.id,{signal:c.signal,rejectRedirect:true});
      if(!current())return;
      const g=r.group;
      if(g?.id!==t.id||g.kind!=='group'||!Array.isArray(g.member_ids)||!g.member_ids.includes(v.identity.viewer)||
        !g.member_ids.includes(target.id)||!g.members?.some(m=>m.id===target.id&&m.name===target.name)||
        !targetStill()||!samePrivateReplySource(exact,t.messages.find(m=>m.id===id))){unavailable();return;}
      rememberScroll(v,t);
      const back={group:t.id,scroll:t.scroll,reviewingJump:t.reviewingJump};
      const dm=chatId(v.identity.viewer,target.id);
      closeModal();
      // The ordinary history/composer route is unchanged: no new draft
      // text, reply reference or file is inserted, and no send is dispatched.
      if(isSmall()){
        mobileBase();writeMobileEntry('chat','thread',{thread:{id:dm,peer:target.id}});
      }
      const previous=v.positions?.get(dm);
      void select(v,dm,target.id,true,isSmall(),true,previous?{scroll:previous,reviewingJump:!previous.bottom}:null);
      const selected=v.selected;
      if(selected?.id===dm){selected.privateReplyReturn=back;paintHeading(v);}
    }catch(err){
      if(!current())return;
      handleError(err);
      if(current()){status.textContent='Could not verify this sender. Nothing was sent. Close and try again.';go.disabled=true;}
    }
  });
}
// Dedicated multi-select and deliberate full-text review. Keep the ordinary
// composer/reply, single Forward, pin and private Save wholly independent.
const batchText=m=>m&&!m.deleted_at&&!m.poll&&['chat','dm','forward','message','reply'].includes(m.kind)&&typeof m.text==='string'&&m.text.trim()&&Array.from(m.text).length<=8000;
const batchThreadCurrent=(v,t)=>still(v)&&app.tab==='chat'&&v.root?.isConnected&&v.selected===t&&(!isSmall()||v.mobileOpen)&&!t.revoked;
const batchNonce=()=>globalThis.crypto?.randomUUID?.()||Array.from(crypto.getRandomValues(new Uint8Array(16)),n=>n.toString(16).padStart(2,'0')).join('');
function batchForwardModal(v,t,label,markup,scope=[t.id]){
  showDialog(label,`<div class="moot-forward-batch">${markup}</div>`);
  const modal=app.modal,root=document.querySelector('#modal-root .moot-forward-batch'),session=app.sessionAbort.signal;
  let controller=null,timer=null;
  const current=()=>batchThreadCurrent(v,t)&&!session.aborted&&app.modal===modal&&root.isConnected;
  const abort=()=>{clearTimeout(timer);controller?.abort();controller=null;};
  const d={root,current,abort,checkScope(allowed){if(current()&&scope.some(id=>id!=='room'&&!allowed.has(id))){closeModal();toast('A forwarding conversation is no longer available.','error');}},async call(path,opts={}){
    abort();const c=new AbortController();controller=c;timer=setTimeout(()=>c.abort(),10000);
    try{return await api(path,{...opts,signal:c.signal,rejectRedirect:true});}
    finally{if(controller===c){clearTimeout(timer);controller=null;}}
  }};
  v.batchForwardDialog=d;session.addEventListener('abort',abort,{once:true});
  modal.dispose=()=>{abort();session.removeEventListener('abort',abort);if(v.batchForwardDialog===d)v.batchForwardDialog=null;};
  return d;
}
function batchForwardRepaint(v){if(active(v,v.selected))paintLog(v,v.selected);}
function batchForwardSelection(v,t,records,chosen){
  if(!active(v,t)||t.revoked)return;
  const d=batchForwardModal(v,t,'Select messages',`<p>Choose 2–10 loaded text messages. Copies are sent in their original order; files and polls are not included.</p>
    <div class="moot-forward-batch-list" role="group" aria-label="Loaded text messages">${records.map(m=>`<label class="moot-forward-batch-choice" data-forward-source="${m.id}"><input type="checkbox" value="${m.id}" ${chosen.has(m.id)?'checked':''}><span><strong dir="auto">${esc(m.author||'Message')}</strong><small>${esc(msgTime(m.created_at))}</small><span dir="auto" class="moot-forward-batch-excerpt">${esc(m.text)}</span></span></label>`).join('')}</div>
    <p role="status" class="moot-forward-batch-status"></p><button class="btn btn-primary" type="button" id="moot-forward-batch-next">Choose destination</button>`);
  const boxes=[...d.root.querySelectorAll('input[type="checkbox"]')],next=d.root.querySelector('#moot-forward-batch-next'),status=d.root.querySelector('[role=status]');
  function update(){const n=chosen.size;for(const box of boxes){box.disabled=n>=10&&!box.checked;}status.textContent=n+' selected'+(n===10?' · Maximum 10':n<2?' · Select at least 2':'');next.disabled=n<2||n>10;}
  for(const box of boxes)box.addEventListener('change',()=>{if(!d.current())return;const id=Number(box.value);if(box.checked&&chosen.size<10)chosen.add(id);else if(!box.checked)chosen.delete(id);else box.checked=false;update();});
  next.addEventListener('click',()=>{if(d.current()&&chosen.size>=2&&chosen.size<=10)void batchForwardDestination(v,t,records,chosen);});
  update();boxes.find(box=>box.checked)?.closest('label')?.scrollIntoView({block:'nearest'});
}
function selectForwardMessages(v,t,id){
  if(!active(v,t)||t.revoked||isGroup(t.id)||!v.batchForwardAvailable||navigator.onLine===false)return;
  if(v.batchForwardPending){batchForwardStatus(v,t,v.batchForwardPending);return;}
  const records=t.messages.filter(batchText).map(m=>({id:m.id,text:m.text,edited_at:m.edited_at??null,author:m.author,created_at:m.created_at})).sort((a,b)=>a.id-b.id);
  if(!records.some(m=>m.id===id))return;
  if(records.length<2){toast('Load at least two ordinary text messages to select.','error');return;}
  batchForwardSelection(v,t,records,new Set([id]));
}
const batchRole=m=>role(m);
function batchPersonLabel(m){return [m.name,batchRole(m),m.app].filter(Boolean).join(' · ');}
function batchAudience(v,a,dest){
  if(a?.viewer_id!==v.identity.viewer||a.destination!==dest||!Array.isArray(a.recipients)||!a.recipients.length||typeof a.audience_token!=='string'||!/^[a-f0-9]{64}$/.test(a.audience_token)||a.recipients.some(p=>!p||typeof p.id!=='string'||!p.id||p.id===v.identity.viewer||typeof p.name!=='string'||typeof p.kind!=='string'||typeof p.app!=='string')||new Set(a.recipients.map(p=>p.id)).size!==a.recipients.length)throw new Error('Unverified current audience.');
  if(dest==='room'?typeof a.room_name!=='string':a.recipients.length!==1||chatId(v.identity.viewer,a.recipients[0].id)!==dest||a.room_name!==null)throw new Error('Unverified current conversation.');
  return a;
}
function verifiedBatchRoster(v,payload){
  if(!Array.isArray(payload?.members)||payload.members.some(m=>typeof m?.id!=='string'||!m.id||typeof m.name!=='string'||typeof m.role!=='string'||typeof m.app!=='string'))throw new Error('Unverified current contacts.');
  const roster=new Map(payload.members.map(m=>[m.id,m]));
  if(roster.size!==payload.members.length||!roster.has(v.identity.viewer))throw new Error('Unverified current contacts.');return roster;
}
function matchBatchPerson(a,b){return a&&b&&a.id===b.id&&a.name===b.name&&batchRole(a)===batchRole(b)&&a.app===b.app;}
async function batchForwardDestination(v,t,records,chosen,file=null){
  if(!active(v,t)||t.revoked)return;
  const d=batchForwardModal(v,t,file?'Forward file':'Forward messages',`<p>${file?'Choose one direct contact to receive '+esc(file.name)+'.':chosen.size+' texts selected. Choose the exact conversation that will receive the copies.'}</p>
    <label for="moot-forward-batch-query">Find a destination</label><input id="moot-forward-batch-query" type="search" autocomplete="off" data-autofocus>
    <p class="moot-forward-batch-note">Tags distinguish similar names; they do not verify identity.</p>
    <div class="moot-forward-batch-list" role="group" aria-label="Current destinations"></div><p role="status" class="moot-forward-batch-status"></p>
    ${file?'':'<button type="button" id="moot-forward-batch-back">Back</button>'}`);
  const query=d.root.querySelector('input'),list=d.root.querySelector('.moot-forward-batch-list'),status=d.root.querySelector('[role=status]');
  if(!file)d.root.querySelector('#moot-forward-batch-back').onclick=()=>{if(d.current())batchForwardSelection(v,t,records,chosen);};
  let eligible=new Map(),busy=false,loaded=false;
  function paint(){
    const term=pickerFold(query.value).trim(),rows=[...eligible.entries()].filter(([,r])=>pickerFold(r.label).includes(term));
    list.innerHTML=rows.map(([id,r])=>`<button type="button" class="moot-forward-dest-row" data-forward-dest="${esc(id)}"${busy?' disabled':''}><strong dir="auto">${esc(r.member?r.member.name:r.label)}</strong>${r.member?`<small dir="auto">${esc([batchRole(r.member),r.member.app].filter(Boolean).join(' · '))}</small><small dir="ltr">Tag ${esc(pickerCompareTag(r.member.id))}</small>`:'<small>Room chat</small>'}</button>`).join('');
    query.disabled=busy||!loaded;query.setAttribute('aria-busy',String(busy));
    if(loaded&&!busy&&!rows.length)status.textContent=eligible.size?'No matching destinations.':'No other eligible room or direct conversation.';
  }
  query.oninput=()=>{if(d.current()&&!busy){status.textContent='';paint();}};
  list.addEventListener('click',async e=>{
    const button=e.target.closest('button[data-forward-dest]');if(!d.current()||busy||!button||button.disabled)return;
    const dest=button.dataset.forwardDest,row=eligible.get(dest);if(!row)return;
    busy=true;paint();status.textContent='Checking this destination…';
    try{
      const review=file?await d.call('/forward-files/review?'+new URLSearchParams({source:t.id,destination:dest,message_id:String(file.message_id)})):null;
      if(file&&(!review||review.viewer_id!==v.identity.viewer||review.source_conversation!==t.id||review.file?.message_id!==file.message_id||review.file.name!==file.name||review.file.size!==file.size||review.file.preview_kind!==file.preview_kind||review.file.voice_note||!/^([a-f0-9]{64})$/.test(review.file_token)))throw new Error('Unverified current file.');
      const a=batchAudience(v,file?review.audience:await d.call('/forward-batches/audience?destination='+encodeURIComponent(dest)),dest);
      if(!d.current())return;
      if(row.member&&!matchBatchPerson(a.recipients[0],row.member))throw new Error('Contact changed.');
      if(dest==='room'&&row.label!=='Everyone in '+a.room_name)throw new Error('Room name changed.');
      // A held successful audience response is not proof of present access.
      // Re-read the ordinary directory before exposing the review; the write
      // itself then validates the same exact audience inside its transaction.
      const rev=v.rosterRevision,roster=verifiedBatchRoster(v,await d.call('/members?view=directory'));
      if(!d.current())return;
      const currentRoster=v.rosterRevision!==rev&&v.roster?v.roster:roster;
      if(t.peer&&(!roster.has(t.peer)||!currentRoster.has(t.peer)))throw new Error('Source conversation changed.');
      const matches=rs=>dest==='room'?rs.size===a.recipients.length+1&&a.recipients.every(p=>matchBatchPerson(p,rs.get(p.id))):matchBatchPerson(a.recipients[0],rs.get(a.recipients[0].id));
      if(!matches(roster)||!matches(currentRoster))throw new Error('Audience changed.');
      if(file)fileForwardConfirm(v,t,file,a,review.file_token);else batchForwardConfirm(v,t,records,chosen,a);
    }catch(e){if(d.current()){handleError(e);status.textContent=file?'The file or recipient could not be verified. Close and review again.':'The destination could not be verified. Go back to review current contacts.';}}
    finally{busy=false;if(d.current())paint();}
  });
  busy=true;paint();status.textContent='Checking current contacts…';
  try{
    const roster=verifiedBatchRoster(v,await d.call('/members?view=directory'));
    if(!d.current())return;
    if(t.peer&&!roster.has(t.peer))throw new Error('Source conversation changed.');
    const rows=pickerRecords(v,[...roster.values()]);eligible=new Map();
    if(!file&&t.id!=='room')eligible.set('room',{label:'Everyone in '+(app.state.room.name||'the workspace')});
    for(const row of rows.values()){
      const m=row.member;if(m.id===t.peer||row.blocked)continue;
      eligible.set(chatId(v.identity.viewer,m.id),{member:m,label:batchPersonLabel(m)+' · Tag '+pickerCompareTag(m.id)});
    }
    loaded=true;status.textContent='';
  }catch(e){if(d.current()){handleError(e);status.textContent=file?'Could not check current contacts. Close and try again.':'Could not check current contacts. Go back and try again.';}}
  finally{busy=false;if(d.current())paint();}
}
function forwardFile(v,t,m){
  if(!batchThreadCurrent(v,t)||isGroup(t.id)||!v.fileForwardAvailable||navigator.onLine===false)return;
  if(v.batchForwardPending){batchForwardStatus(v,t,v.batchForwardPending);return;}
  const file=chatAttachment(m);if(!file||file.voice_note)return;
  void batchForwardDestination(v,t,null,null,{...file});
}
function fileForwardConfirm(v,t,file,a,token){
  if(!batchThreadCurrent(v,t))return;
  const dest=a.destination,label=batchPersonLabel(a.recipients[0])+' · Tag '+pickerCompareTag(a.recipients[0].id);
  const review=batchForwardModal(v,t,'Confirm file forwarding',`<p class="moot-forward-batch-target"><strong>To: <span dir="auto">${esc(label)}</span></strong></p>
    <p><strong dir="auto">${esc(file.name)}</strong> · ${esc(chatFileSize(file.size))}</p>
    <p>Send a separate copy of the exact file to this contact. It uses room storage. Original caption, author, reply and reactions are not copied.</p>
    ${t.peer?'<p class="moot-forward-batch-warning">This shares a file from a private chat with someone else.</p>':''}
    <div class="moot-forward-batch-actions"><button type="button" id="moot-forward-batch-back">Back</button><button type="button" class="btn btn-primary" id="moot-forward-batch-send">Forward file</button></div><p role="status" class="moot-forward-batch-status"></p>`,[t.id,dest]);
  review.root.querySelector('#moot-forward-batch-back').onclick=()=>{if(review.current())void batchForwardDestination(v,t,null,null,file);};
  review.root.querySelector('#moot-forward-batch-send').onclick=()=>{
    if(!review.current()||!active(v,t)||navigator.onLine===false||v.batchForwardPending)return;
    const body={request_id:batchNonce(),source_conversation:t.id,destination:dest,audience_token:a.audience_token,message_id:file.message_id,file_token:token};
    const op={body,request:body.request_id,source:t.id,dest,label,count:1,file:true,rejected:false,revoked:false,attempts:0};
    v.batchForwardPending=op;batchForwardRepaint(v);batchForwardStatus(v,t,op,true);
  };
}
function batchForwardConfirm(v,t,records,chosen,a){
  if(!batchThreadCurrent(v,t))return;
  const selected=records.filter(m=>chosen.has(m.id)),dest=a.destination,room=dest==='room';
  const label=room?'Everyone in '+a.room_name:batchPersonLabel(a.recipients[0])+' · Tag '+pickerCompareTag(a.recipients[0].id);
  const ordinarySummary=room?`<p>${a.recipients.length} current recipient${a.recipients.length===1?'':'s'} in the workspace. Future members may also see retained room messages.</p><details class="moot-forward-audience"><summary>View current recipients</summary><ul>${a.recipients.map(p=>`<li dir="auto">${esc(batchPersonLabel(p))}</li>`).join('')}</ul></details>`:'<p>One direct conversation. Contact tags are for comparison only.</p>';
  const d=batchForwardModal(v,t,'Confirm forwarding',`<p class="moot-forward-batch-target"><strong>To: <span dir="auto">${esc(label)}</span></strong></p>${ordinarySummary}
    ${t.peer?'<p class="moot-forward-batch-warning">This copies text from a private chat to a different audience.</p>':''}
    <ol class="moot-forward-batch-list moot-forward-batch-preview" aria-label="Exact texts to forward">${selected.map(m=>`<li><strong dir="auto">${esc(m.author||'Message')}</strong><div dir="auto">${esc(m.text)}</div></li>`).join('')}</ol>
    <div class="moot-forward-batch-actions"><button type="button" id="moot-forward-batch-back">Back</button><button type="button" class="btn btn-primary" id="moot-forward-batch-send">Forward ${selected.length} messages</button></div><p role="status" class="moot-forward-batch-status"></p>`,[t.id,dest]);
  d.root.querySelector('#moot-forward-batch-back').onclick=()=>{if(d.current())void batchForwardDestination(v,t,records,chosen);};
  d.root.querySelector('#moot-forward-batch-send').onclick=()=>{
    if(!d.current()||!active(v,t)||navigator.onLine===false||v.batchForwardPending)return;
    const body={request_id:batchNonce(),source_conversation:t.id,destination:dest,audience_token:a.audience_token,messages:selected.map(({id,text,edited_at})=>({id,text,edited_at}))};
    const op={body,request:body.request_id,source:t.id,dest,label,count:selected.length,rejected:false,revoked:false,attempts:0};v.batchForwardPending=op;batchForwardRepaint(v);
    batchForwardStatus(v,t,op,true);
  };
}
function batchForwardReceipt(v,r,op){
  if(r?.viewer_id!==v.identity.viewer||r.request_id!==op.request||!['missing','committed'].includes(r.state))throw new Error('Unverified forwarding receipt.');
  if(r.state==='missing'){if(r.destination!==undefined||r.output_ids!==undefined)throw new Error('Unverified forwarding receipt.');return false;}
  if(r.destination!==op.dest||!Array.isArray(r.output_ids)||r.output_ids.length!==op.count||r.output_ids.some((id,i)=>!Number.isSafeInteger(id)||id<=0||i>0&&id<=r.output_ids[i-1]))throw new Error('Unverified forwarding receipt.');return true;
}
function batchForwardStatus(v,t,op,dispatch=false){
  if(!active(v,t)||v.batchForwardPending!==op)return;
  const d=batchForwardModal(v,t,'Forwarding status',`<p>${op.file?'One file':op.count+' text messages'}. If delivery is not confirmed, reopen Check previous forward${op.file?' in conversation details':''} in this tab. If you reload, check the destination before sending again.</p><p class="moot-forward-batch-target" hidden></p><p role="status" class="moot-forward-batch-status"></p>
    <div class="moot-forward-batch-actions"><button type="button" id="moot-forward-batch-check">Check status</button><button type="button" class="btn btn-primary" id="moot-forward-batch-retry" hidden>${op.file?'Retry same file':'Retry same batch'}</button><button type="button" id="moot-forward-batch-review-again" hidden>Start new review</button></div>`);
  const status=d.root.querySelector('[role=status]'),target=d.root.querySelector('.moot-forward-batch-target'),check=d.root.querySelector('#moot-forward-batch-check'),retry=d.root.querySelector('#moot-forward-batch-retry'),again=d.root.querySelector('#moot-forward-batch-review-again');
  let busy=false;
  const current=()=>d.current()&&v.batchForwardPending===op;
  function setBusy(){busy=true;check.disabled=retry.disabled=again.disabled=true;retry.hidden=again.hidden=target.hidden=true;target.textContent='';}
  function ready(){busy=false;check.disabled=false;again.disabled=false;retry.disabled=false;}
  function revokedNotice(){op.revoked=true;op.body=null;target.hidden=true;target.textContent='';status.textContent='A forwarding conversation is no longer available. Delivery cannot be checked here.';again.hidden=false;}
  async function currentScope(){
    const directory=verifiedBatchRoster(v,await d.call('/members?view=directory'));
    if(!current())return false;
    const peers=new Set([...directory.keys()].filter(id=>id!==v.identity.viewer).map(id=>chatId(v.identity.viewer,id)));
    if(op.revoked||[op.source,op.dest].some(id=>id!=='room'&&!peers.has(id))){revokedNotice();return false;}return true;
  }
  async function reconcile(){
    status.textContent='Checking the delivery receipt…';
    let r;
    try{r=await d.call((op.file?'/forward-files':'/forward-batches')+'/receipt/'+encodeURIComponent(op.request));}
    catch(e){
      if(!current())return;
      // A receipt may become unavailable before the server handles its GET.
      // Check current ordinary directory metadata before offering a way out;
      // never treat a generic failure as a missing or safe-to-repeat receipt.
      if([403,404].includes(e.status)&&!await currentScope())return;
      throw e;
    }
    if(!current())return;
    const committed=batchForwardReceipt(v,r,op);
    // Do not show a stale receipt after current contact removal. This is a
    // metadata-only read, never a hidden source/destination history/ACK.
    if(!await currentScope()||!current())return;
    if(committed){v.batchForwardPending=null;closeModal();batchForwardRepaint(v);toast(op.file?'File forwarded.':'Forwarded '+op.count+' messages.');void refreshDirectory(v);return;}
    target.textContent='Previously reviewed: '+op.label;target.hidden=false;
    if(op.rejected){status.textContent=(op.rejection||'The batch was rejected and no receipt exists. Review the current messages and audience again.')+(op.attempts>1?' Check the destination first; an earlier unconfirmed request might still finish.':'');again.hidden=false;}
    else{status.textContent='No receipt yet. Retry uses the identical request, so a late delivery cannot duplicate this forward.';retry.hidden=!op.body;}
  }
  async function run(send){
    if(!current()||busy||navigator.onLine===false||send&&(!op.body||op.revoked||op.rejected))return;
    setBusy();
    try{
      if(send){op.attempts++;status.textContent=op.file?'Forwarding the file…':'Forwarding the selected messages…';try{const r=await d.call(op.file?'/forward-files':'/forward-batches',{method:'POST',body:op.body});if(!current())return;batchForwardReceipt(v,r,op);}catch(e){if(!current())return;handleError(e);if(!current())return;if(e.status>=400&&e.status<500){op.rejected=true;const why=e.jsonError;op.rejection=['The audience changed. Review the current destination again.','A selected message changed. Review the current text again.','A selected message is no longer available.','The original file changed. Review it again.','No visible attachment in this conversation.',"This room's chat attachment quota is full (64 files or 8 MiB)."].includes(why)?why:op.file?'The file was rejected. Review the current file and recipient again.':'The batch was rejected. Review the current messages and audience again.';}}}
      if(current())await reconcile();
    }catch(e){if(current()){handleError(e);if(current()){status.textContent='Delivery not confirmed. Check status again before retrying.';if(op.revoked){status.textContent='A forwarding conversation is no longer available. Delivery cannot be checked here.';again.hidden=false;}}}}
    finally{if(current())ready();}
  }
  check.onclick=()=>void run(false);retry.onclick=()=>void run(true);
  again.onclick=async()=>{
    if(!current()||busy||!(op.rejected||op.revoked))return;
    setBusy();
    try{
      // A stale original may still be displayed because edits/deletes are
      // reconciled asynchronously. Before the user starts a new review,
      // refresh only the attempted IDs still loaded in this exact thread.
      // Never fetch hidden or latest history; retain current scroll/draft.
      if(op.rejected&&op.body&&!op.revoked&&t.id===op.source){
        status.textContent='Checking the selected original messages…';
        const updates=[];
        for(const item of op.file?[{id:op.body.message_id}]:op.body.messages){
          const original=t.messages.find(m=>m.id===item.id);if(!original)continue;
          try{
            const r=await d.call('/messages/'+item.id);
            if(!current())return;
            if(r?.message?.id!==item.id||r.message.conversation!==t.id)throw new Error('Unverified original message.');
            updates.push({original,actual:r.message});
          }catch(e){if(!current())return;if([403,404].includes(e.status))updates.push({original,actual:{id:item.id,deleted_at:'unavailable'}});else throw e;}
        }
        if(!current())return;
        rememberScroll(v,t);
        // If a concurrent actual update replaced a row, do not overwrite
        // that newer observed projection with an older held response.
        for(const u of updates)if(t.messages.find(m=>m.id===u.original.id)===u.original){
          if(u.actual.deleted_at){v.savedKnown.delete(u.original.id);v.voicePositions.delete(u.original.id);}
          merge(t,[u.actual]);
        }
        if(active(v,t))paintLog(v,t);
      }
      if(!current())return;
      v.batchForwardPending=null;closeModal();batchForwardRepaint(v);toast(op.file?'Reopen message actions to review the current file.':'Reopen message actions to review a current batch.');
    }catch(e){if(current()){handleError(e);if(current()){status.textContent='Could not refresh the selected originals. Try starting a new review again.';again.hidden=false;}}}
    finally{if(current())ready();}
  };
  void run(dispatch);
}

// Ordinary Delete is an explicit revision-bound review. The previous
// unqualified classic/native route remains unchanged for legacy clients.
function parseDeleteReview(v,t,id,r){
  if(r?.viewer_id!==v.identity.viewer||r.conversation!==t.id||r.id!==id||!['present','deleted'].includes(r.state))throw new Error('Unverified deletion status.');
  if(r.state==='deleted'){
    if(r.message!==undefined||r.audience!==undefined||r.revision!==undefined)throw new Error('Unverified deletion status.');return r;
  }
  const m=r.message,a=r.audience,kind=t.id==='room'?'room':t.peer?'dm':t.id.startsWith('channel:')?'channel':'group';
  if(!m||m.id!==id||m.conversation!==t.id||m.deleted_at||typeof m.text!=='string'||typeof m.author!=='string'||typeof m.kind!=='string'||typeof m.created_at!=='string'||typeof m.pinned!=='boolean'||!['author','moderator'].includes(r.authority)||r.authority==='author'&&m.author_id!==v.identity.viewer||typeof r.revision!=='string'||!/^[a-f0-9]{64}$/.test(r.revision)||!a||a.kind!==kind||typeof a.title!=='string'||!Number.isSafeInteger(a.member_count)||a.member_count<1||kind==='dm'&&(a.peer_id!==t.peer||a.member_count!==2))throw new Error('Unverified deletion review.');
  return r;
}
function messageReviewAudienceLabel(t,a){
  if(a.kind==='dm')return 'Direct message with '+a.title+' · Tag '+pickerCompareTag(a.peer_id);
  const kind={room:'Room chat',group:'Group',channel:'Channel'}[a.kind];
  return kind+' · '+a.title+' · '+a.member_count+' member'+(a.member_count===1?'':'s')+(a.kind==='room'?'':' · Tag '+pickerCompareTag('chat:'+t.id));
}
function deletionReviewMarkup(t,r){
  const m=r.message,a=r.audience,file=chatAttachment(m),poll=m.poll;
  const attachment=m.kind==='attachment'?`<strong dir="auto">${file?file.voice_note?'Voice message · '+esc(voiceDuration(file.voice_note.duration_ms)):esc(file.name):'Attachment message'}</strong>`:'';
  const pollMarkup=poll?`<strong>Poll</strong><div dir="auto">${esc(poll.question||m.text)}</div><ul>${(Array.isArray(poll.options)?poll.options:[]).map(o=>`<li dir="auto">${esc(o.label)}</li>`).join('')}</ul>`:'';
  const text=m.text&&(!poll||m.text!==poll.question)?`<div dir="auto" class="moot-delete-text">${esc(m.text)}</div>`:'';
  const effects=[m.pinned?'It will disappear from shared Pinned messages.':'',file?'The stored attachment in this chat is removed; downloads may remain.':'',poll?'The poll will no longer be available in the chat.':'',m.linked_work?'Linked work is not deleted.':''].filter(Boolean);
  return `<p class="moot-delete-audience"><strong>For everyone in:</strong> <span dir="auto">${esc(messageReviewAudienceLabel(t,a))}</span></p>
    <div class="moot-delete-card"><div class="moot-delete-meta"><strong dir="auto">${esc(m.author||'Message')}</strong><small title="${esc(fmtDateLong(m.created_at))}">${esc(fmtDateNum(m.created_at))} · ${esc(fmtTime(m.created_at))}</small></div>${r.authority==='moderator'?'<p class="moot-delete-moderator">Deleting as moderator</p>':''}<div class="moot-delete-preview" aria-label="Current message to delete" tabindex="0">${attachment}${pollMarkup}${text}</div></div><p class="moot-delete-scroll-hint" hidden>Scroll the message to review all text.</p>
    <p>Removes this message from the chat for everyone and from Saved messages. Copies, downloads and backups may remain.</p>${effects.length?`<p class="moot-delete-effects">${esc(effects.join(' '))}</p>`:''}`;
}
function exactDeletedInPreview(v,t,id){
  v.deletedKnown.set(id,t.id);v.deleteChecks.delete(id);v.savedKnown.delete(id);v.voicePositions.delete(id);
  if(Array.isArray(app.state?.pins))app.state.pins=app.state.pins.filter(m=>m.id!==id);
  if(v.selected===t){rememberScroll(v,t);t.messages=t.messages.filter(m=>m.id!==id);
    const d=draft(v,t);if(d.reply===id){d.replyReview={id,phase:'deleted',source:null,checked:Date.now()};if(!d.pending)d.status='';}
    if(active(v,t)){paintLog(v,t);paintComposer(v,t);paintHeading(v);}
  }
}
function deleteMessageDialog(v,t,id){
  if(!active(v,t)||t.revoked||navigator.onLine===false)return;
  const prior=v.deleteChecks.get(id)===t.id;
  showDialog('Delete message',`<div class="moot-delete-review"><p id="moot-delete-status" role="status">Checking the current message…</p><div id="moot-delete-content" hidden></div><div class="moot-delete-actions"><p id="moot-delete-action-scope" class="moot-delete-action-scope" hidden></p><button type="button" id="moot-delete-check" hidden>Check again</button><button type="button" id="moot-delete-cancel">Cancel</button><button type="button" id="moot-delete-confirm" class="btn btn-danger" hidden disabled>Delete for everyone</button></div></div>`);
  const modal=app.modal,root=document.querySelector('#modal-root .moot-delete-review'),session=app.sessionAbort.signal;
  const status=root.querySelector('#moot-delete-status'),content=root.querySelector('#moot-delete-content'),go=root.querySelector('#moot-delete-confirm'),check=root.querySelector('#moot-delete-check'),actionScope=root.querySelector('#moot-delete-action-scope');
  let controller=null,timer=null,review=null,busy=false;
  const current=()=>still(v)&&app.tab==='chat'&&v.root?.isConnected&&v.selected===t&&(!isSmall()||v.mobileOpen)&&!t.revoked&&!session.aborted&&app.modal===modal&&root.isConnected;
  const abort=()=>{clearTimeout(timer);controller?.abort();controller=null;};
  const dialog={abort};v.deleteDialog=dialog;session.addEventListener('abort',abort,{once:true});
  function measurePreview(){if(!current())return;const box=content.querySelector('.moot-delete-preview'),hint=content.querySelector('.moot-delete-scroll-hint');if(box&&hint)hint.hidden=box.scrollHeight<=box.clientHeight+1;}
  window.addEventListener('resize',measurePreview);
  modal.dispose=()=>{abort();session.removeEventListener('abort',abort);window.removeEventListener('resize',measurePreview);if(v.deleteDialog===dialog)v.deleteDialog=null;};
  async function call(path,opts={}){abort();const c=new AbortController();controller=c;timer=setTimeout(()=>c.abort(),10000);try{return await api(path,{...opts,signal:c.signal,rejectRedirect:true});}finally{if(controller===c){clearTimeout(timer);controller=null;}}}
  const path='/messages/'+id+'/delete-preview?conversation='+encodeURIComponent(t.id);
  function clear(){review=null;content.replaceChildren();content.hidden=true;go.hidden=true;go.disabled=true;check.hidden=true;check.disabled=true;actionScope.hidden=true;actionScope.textContent='';}
  function applyCurrent(r,original){
    // Update only the already-loaded exact source row, without a new history
    // page or an ACK, and do not overwrite a newer observed projection.
    if(original&&t.messages.find(m=>m.id===id)===original){rememberScroll(v,t);const m={...r.message};if(original.earlier_history===true)m.earlier_history=true;merge(t,[m]);if(active(v,t)){paintLog(v,t);paintComposer(v,t);}}
  }
  async function verify({attempted=false,rejected=false,initial=false}={}){
    clear();status.textContent=attempted?'Checking whether the message is deleted…':'Checking the current message and audience…';
    const original=t.messages.find(m=>m.id===id);
    try{
      const first=parseDeleteReview(v,t,id,await call(path));if(!current())return;
      // A held successful review/receipt does not establish current access.
      // Read the same exact message again, never any other private history.
      const latest=parseDeleteReview(v,t,id,await call(path));if(!current())return;
      if(latest.state==='deleted'){
        exactDeletedInPreview(v,t,id);closeModal();toast(attempted?'Message is deleted (checked).':'This message is already deleted.');if(visible(v))void refreshDirectory(v);return;
      }
      applyCurrent(latest,original);review=latest;content.innerHTML=deletionReviewMarkup(t,latest);content.hidden=false;go.hidden=false;go.disabled=false;check.hidden=true;actionScope.textContent='For everyone in: '+messageReviewAudienceLabel(t,latest.audience);actionScope.hidden=false;measurePreview();requestAnimationFrame(measurePreview);
      status.textContent=attempted?(rejected?'The message or audience changed. Review the current version before deleting.':'The message is still present. Deletion was not confirmed. Review before trying again.'):(first.state==='present'&&first.revision!==latest.revision?'The message or audience changed. Review this current version.':'');
    }catch(e){if(!current())return;handleError(e);if(!current())return;clear();check.hidden=false;check.disabled=false;status.textContent=attempted?'Could not verify the current message. Deletion is unconfirmed; do not assume it was removed.':'Could not verify the current message or audience. Nothing was sent.';}
  }
  root.querySelector('#moot-delete-cancel').onclick=()=>{if(current())closeModal();};
  check.onclick=()=>{if(!current()||busy)return;busy=true;void verify({attempted:v.deleteChecks.get(id)===t.id}).finally(()=>{if(current())busy=false;});};
  go.onclick=async()=>{
    if(!current()||!active(v,t)||busy||!review||go.disabled||navigator.onLine===false)return;
    busy=true;const shown=review;v.deleteChecks.set(id,t.id);clear();status.textContent='Deleting the reviewed message…';let rejected=false;
    try{const r=parseDeleteReview(v,t,id,await call('/messages/'+id+'/delete-confirmed',{method:'POST',body:{conversation:t.id,expected_revision:shown.revision}}));if(!current())return;if(r.state!=='deleted'||typeof r.already!=='boolean')throw new Error('Unverified deletion receipt.');}
    catch(e){if(!current())return;handleError(e);if(!current())return;rejected=e.status===409;}
    // Always use read-only verification, including after a lost response.
    // A surviving changed revision is presented for a new deliberate tap.
    try{if(current())await verify({attempted:true,rejected});}finally{if(current())busy=false;}
  };
  busy=true;void verify({attempted:prior,initial:true}).finally(()=>{if(current())busy=false;});
}
export function deleteInPreview(el){
  if(!el.closest('.moot-chat'))return false;
  const v=view,t=v.selected,id=Number(el.dataset.id);
  if(!active(v,t)||!Number.isSafeInteger(id)||!t.messages.some(m=>m.id===id&&!m.deleted_at)||navigator.onLine===false)return true;
  deleteMessageDialog(v,t,id);return true;
}

// A message edit draft is separate from the composer and from the immutable
// attempted edit. The browser never silently truncates or overwrites a newer
// source: current server revision, deliberate review, read-only recovery.
const messageEditDisplay=value=>String(value??'').replace(/\r\n?/g,'\n');
const messageEditDirty=e=>e.raw!==null&&e.raw!==messageEditDisplay(e.base?.edit_text??'');
function parseMessageEdit(v,t,id,r){
  if(r?.viewer_id!==v.identity.viewer||r.conversation!==t.id||r.id!==id||typeof r.editable!=='boolean'||!['present','deleted'].includes(r.state))throw new Error('Unverified edit status.');
  if(r.state==='deleted'){if(r.editable||r.message!==undefined||r.revision!==undefined||r.audience!==undefined)throw new Error('Unverified edit status.');return r;}
  const m=r.message,a=r.audience,kind=t.id==='room'?'room':t.peer?'dm':t.id.startsWith('channel:')?'channel':'group';
  if(!m||m.id!==id||m.conversation!==t.id||m.deleted_at||m.author_id!==v.identity.viewer||typeof m.text!=='string'||typeof m.kind!=='string'||!a||a.kind!==kind||typeof a.title!=='string'||!Number.isSafeInteger(a.member_count)||a.member_count<1||kind==='dm'&&(a.peer_id!==t.peer||a.member_count!==2))throw new Error('Unverified edit review.');
  if(!r.editable){if(typeof r.reason!=='string'||r.revision!==undefined)throw new Error('Unverified edit restriction.');return r;}
  if(typeof r.revision!=='string'||!/^[a-f0-9]{64}$/.test(r.revision)||typeof r.edit_text!=='string'||m.poll||!['text','caption'].includes(r.mode))throw new Error('Unverified current revision.');
  if(r.mode==='text'&&(!['chat','dm','message','reply','forward'].includes(m.kind)||r.edit_text!==m.text))throw new Error('Unverified editable text.');
  if(r.mode==='caption'){
    const file=chatAttachment(m);if(!file)throw new Error('Unverified attachment caption.');const empty=file.voice_note?'Voice message':'Attachment: '+file.name;
    if(r.edit_text!==(m.text===empty?'':m.text))throw new Error('Unverified attachment caption.');
  }
  return r;
}
function editInputValidation(e){
  const v=batchCaption(e.raw??''),mode=e.base?.mode;
  if(!v.valid)return {...v,error:v.count>8000?'Too long. Shorten this draft to 8,000 characters; all your text is still here.':'Invalid Unicode. Edit it before saving.'};
  if(mode==='text'&&!v.count)return {...v,valid:false,error:'Write at least one character.'};
  if(mode==='caption'&&v.text){const file=chatAttachment(e.base?.message),empty=file?.voice_note?'Voice message':'Attachment: '+file?.name;if(v.text===empty)return {...v,valid:false,error:'That label represents an empty caption. Use different text or clear the caption.'};}
  return {...v,valid:mode==='text'||mode==='caption'};
}
function applyReviewedEdit(v,t,id,r,original){
  const now=t.messages.find(m=>m.id===id);
  if(!original||!now||now!==original&&(now.text!==original.text||now.edited_at!==original.edited_at||now.author_id!==original.author_id))return;
  // A concurrent reaction or other independent projection may have replaced
  // the row without changing its text revision. Keep those newer fields.
  rememberScroll(v,t);const m=now===original?{...r.message}:{...now,text:r.message.text,edited_at:r.message.edited_at};if(original.earlier_history===true)m.earlier_history=true;merge(t,[m]);
  if(Array.isArray(app.state?.pins)){
    app.state.pins=app.state.pins.flatMap(p=>p.id===id&&p.text===original.text&&p.edited_at===original.edited_at?(m.pinned?[{...p,text:m.text,edited_at:m.edited_at}]:[]):[p]);
  }
  if(active(v,t)){paintLog(v,t);paintComposer(v,t);paintHeading(v);}
}
function messageEditDialog(v,t,id){
  if(!active(v,t)||t.revoked||navigator.onLine===false)return;
  const original=t.messages.find(m=>m.id===id&&!m.deleted_at);if(!original)return;
  let e=v.messageEdits.get(id);if(e?.conversation!==t.id)e=null;
  if(!e){e={conversation:t.id,raw:null,base:null,serial:0,pending:null,conflict:null,blocked:null,status:''};v.messageEdits.set(id,e);}
  const caption=Boolean(chatAttachment(original)),title=caption?'Edit caption':'Edit message';
  showDialog(title,`<div class="moot-edit-review"><p id="moot-edit-audience" hidden></p><p id="moot-edit-note" class="moot-edit-note" hidden></p>
    <div id="moot-edit-conflict" class="moot-edit-conflict" hidden><strong>Current version</strong><div id="moot-edit-current" tabindex="0" dir="auto" aria-label="Current message text"></div><p>Review the current version before you replace it with your draft.</p><div class="moot-edit-actions"><button type="button" id="moot-edit-keep">Keep my edit</button><button type="button" id="moot-edit-use">Use current text</button></div></div>
    <label for="moot-edit-text" id="moot-edit-label">${caption?'Caption':'Message'}</label><textarea id="moot-edit-text" rows="5" dir="auto" disabled aria-describedby="moot-edit-count moot-edit-error moot-edit-status"></textarea>
    <div class="moot-edit-counter"><span id="moot-edit-count" aria-live="polite">0 / 8,000 characters</span><p id="moot-edit-error" role="status"></p></div><p id="moot-edit-status" role="status">Checking the current message…</p>
    <div class="moot-edit-actions"><p id="moot-edit-action-scope" class="moot-edit-action-scope" hidden></p><button type="button" id="moot-edit-check" hidden>Check current message</button><button type="button" id="moot-edit-copy" hidden>Copy edit text</button><button type="button" id="moot-edit-cancel">Cancel</button><button type="button" id="moot-edit-save" class="btn btn-primary" disabled>Save changes</button></div></div>`);
  const modal=app.modal,root=document.querySelector('#modal-root .moot-edit-review'),session=app.sessionAbort.signal;
  const $=id=>root.querySelector('#moot-edit-'+id),input=$('text'),status=$('status'),count=$('count'),error=$('error'),save=$('save'),check=$('check'),cancel=$('cancel'),copy=$('copy'),conflict=$('conflict'),currentText=$('current'),keep=$('keep'),use=$('use'),audience=$('audience'),note=$('note'),label=$('label'),actionScope=$('action-scope');
  let controller=null,timer=null,busy=false,loaded=false;
  const current=()=>still(v)&&app.tab==='chat'&&v.root?.isConnected&&v.selected===t&&(!isSmall()||v.mobileOpen)&&!t.revoked&&!session.aborted&&app.modal===modal&&root.isConnected&&v.messageEdits.get(id)===e;
  const abort=()=>{clearTimeout(timer);controller?.abort();controller=null;};
  const dialog={abort};v.editDialog=dialog;session.addEventListener('abort',abort,{once:true});
  modal.dispose=()=>{abort();session.removeEventListener('abort',abort);if(v.editDialog===dialog)v.editDialog=null;if(!e.pending&&!messageEditDirty(e)&&!e.conflict&&v.messageEdits.get(id)===e)v.messageEdits.delete(id);};
  async function call(path,opts={}){abort();const c=new AbortController();controller=c;timer=setTimeout(()=>c.abort(),10000);try{return await api(path,{...opts,signal:c.signal,rejectRedirect:true});}finally{if(controller===c){clearTimeout(timer);controller=null;}}}
  const path='/messages/'+id+'/edit-preview?conversation='+encodeURIComponent(t.id);
  function setRaw(text){input.value=messageEditDisplay(text);e.raw=input.value;e.serial++;}
  if(e.raw!==null)input.value=e.raw;
  function render(){
    if(!current())return;const parsed=editInputValidation(e),top=e.conflict||e.base,shown=loaded&&e.blocked!=='unverified'&&top?.state==='present';
    label.textContent=top?.mode==='caption'?'Caption':'Message';input.disabled=e.raw===null;input.readOnly=e.blocked==='deleted'||e.blocked==='read-only';
    count.textContent=parsed.count.toLocaleString('en-US')+' / 8,000 characters';error.textContent=e.raw===null||e.blocked==='deleted'||e.blocked==='read-only'?'':parsed.error||'';
    status.textContent=e.status;audience.hidden=!shown;note.hidden=!shown;actionScope.hidden=!shown;if(!shown)actionScope.textContent='';
    if(shown){audience.textContent='In: '+messageReviewAudienceLabel(t,top.audience);actionScope.textContent=audience.textContent;const file=top.mode==='caption'?chatAttachment(top.message):null;note.textContent=(file?(file.voice_note?'Voice message':'File: '+file.name)+'. Only the caption changes; clear it to remove the caption.':'Updates this message for everyone in this conversation.')+' Outer whitespace is trimmed on save.'+(/[\r]/.test(top.edit_text??'')?' Saving new text uses standard line breaks.':'');}else{audience.textContent='';note.textContent='';}
    conflict.hidden=!(shown&&e.conflict);if(!conflict.hidden)currentText.textContent=e.conflict.edit_text||'(No caption)';else currentText.textContent='';
    keep.disabled=use.disabled=busy||!e.conflict?.editable;check.hidden=e.blocked!=='unverified';check.disabled=busy;
    copy.hidden=!(e.raw!==null&&e.raw.length&&(e.blocked||e.pending||e.conflict));
    cancel.textContent=e.pending||e.conflict||e.blocked==='unverified'?'Close (keep draft)':messageEditDirty(e)?'Discard edit':'Cancel';
    save.disabled=busy||!e.base?.editable||Boolean(e.pending||e.conflict||e.blocked)||!parsed.valid||!messageEditDirty(e)||parsed.text===e.base.edit_text;
  }
  input.addEventListener('input',()=>{if(!current())return;e.raw=input.value;e.serial++;render();});
  cancel.onclick=()=>{if(!current())return;if(!e.pending&&!e.conflict&&e.blocked!=='unverified')v.messageEdits.delete(id);closeModal();};
  copy.onclick=async()=>{if(!current()||e.raw===null)return;try{await navigator.clipboard.writeText(e.raw);if(current())toast('Edit text copied.');}catch{if(current()){input.focus();input.select();e.status='Text selected. Copy it using your browser.';render();}}};
  async function readCurrent(){
    const prior=t.messages.find(m=>m.id===id);
    parseMessageEdit(v,t,id,await call(path));if(!current())return null;
    // Same exact message a second time protects against a held prior review
    // or receipt after newer current edits or membership removal.
    const r=parseMessageEdit(v,t,id,await call(path));if(!current())return null;
    if(r.state==='present')applyReviewedEdit(v,t,id,r,prior);else exactDeletedInPreview(v,t,id);
    loaded=true;return r;
  }
  function unavailable(r){
    e.blocked=r.state==='deleted'?'deleted':'read-only';e.conflict=null;e.pending=null;e.base=r.state==='present'?r:e.base;
    if(e.raw===null&&typeof r.edit_text==='string')setRaw(r.edit_text);
    e.status=r.state==='deleted'?'This original message is deleted. Your unsaved edit, if any, stays here to copy.':(r.reason||'This message can no longer be edited.')+' Your unsaved text stays here.';
    render();
  }
  function resolve(r,{initial=false}={}){
    if(r.state==='deleted'||!r.editable){unavailable(r);return;}
    e.blocked=null;const pending=e.pending;
    if(pending){
      e.pending=null;
      if(r.edit_text===pending.desired&&r.mode===pending.mode){
        e.base=r;e.conflict=null;
        if(e.serial===pending.serial){v.messageEdits.delete(id);closeModal();if(visible(v)){toast(pending.ack?'Message updated.':'Current message matches your edit (checked).');void refreshDirectory(v);}return;}
        e.status='The earlier edit matches the current message. Your newer text is kept.';render();return;
      }
      if(r.revision===pending.expected){e.base=r;e.conflict=null;e.status='Save was not confirmed. The current message is unchanged. Your edit stays here.';render();return;}
      e.conflict=r;e.status='The message or audience changed. Review the current version before saving your draft.';render();return;
    }
    if(e.raw===null){e.base=r;e.conflict=null;setRaw(r.edit_text);e.status='';render();return;}
    if(e.base?.revision===r.revision){e.base=r;e.conflict=null;e.status=messageEditDirty(e)?'Your unsaved edit is kept.':'';render();return;}
    if(!messageEditDirty(e)){e.base=r;e.conflict=null;setRaw(r.edit_text);e.status='';render();return;}
    // A real newer source, even with the same text but a changed audience,
    // must be reviewed before a retained local edit can replace it.
    e.conflict=r;e.status='The message or audience changed. Review the current version before saving your draft.';render();
  }
  function unverified(){e.blocked='unverified';e.status=e.pending?'Save is not confirmed. Your text stays here; check the current message before saving again.':'Could not check the current message. Your text, if any, stays here.';render();}
  async function verify(){try{const r=await readCurrent();if(r&&current())resolve(r);}catch(err){if(!current())return;handleError(err);if(current())unverified();}}
  async function checkNow(){if(!current()||busy)return;busy=true;e.status='Checking the current message…';render();try{await verify();}finally{if(current()){busy=false;render();}}}
  check.onclick=()=>void checkNow();
  async function reviewChoice(useCurrent){
    if(!current()||busy||!e.conflict?.editable)return;
    const shown=e.conflict;busy=true;e.status='Checking the reviewed version…';render();
    try{const r=await readCurrent();if(!r||!current())return;if(r.state==='deleted'||!r.editable){unavailable(r);return;}
      if(r.revision!==shown.revision){e.conflict=r;e.status='The message or audience changed again. Review this current version.';render();return;}
      e.base=r;e.conflict=null;e.blocked=null;
      if(useCurrent){setRaw(r.edit_text);e.status='Using the current text.';}else e.status='Current version reviewed. Your edit is kept; Save changes when ready.';
      render();if(active(v,t))input.focus({preventScroll:true});
    }catch(err){if(current()){handleError(err);if(current())unverified();}}
    finally{if(current()){busy=false;render();}}
  }
  keep.onclick=()=>void reviewChoice(false);use.onclick=()=>void reviewChoice(true);
  save.onclick=async()=>{
    if(!current()||!active(v,t)||busy||save.disabled||navigator.onLine===false)return;
    const parsed=editInputValidation(e);if(!parsed.valid||!e.base?.editable||e.pending||e.conflict||e.blocked)return;
    const attempt={expected:e.base.revision,desired:parsed.text,mode:e.base.mode,serial:e.serial,body:{conversation:t.id,expected_revision:e.base.revision,text:e.raw},ack:false};
    e.pending=attempt;busy=true;e.status='Saving this version… You can keep editing.';render();
    try{const r=parseMessageEdit(v,t,id,await call('/messages/'+id+'/edit-confirmed',{method:'POST',body:attempt.body}));if(!current())return;if(r.state!=='present'||!r.editable||typeof r.changed!=='boolean'||r.edit_text!==attempt.desired||r.mode!==attempt.mode)throw new Error('Unverified edit receipt.');attempt.ack=true;}
    catch(err){if(!current())return;handleError(err);if(!current())return;}
    // Never automatically write again after either a lost or stale response.
    try{if(current())await verify();}finally{if(current()){busy=false;render();}}
  };
  void checkNow();
}
export function editInPreview(el){
  if(!el.closest('.moot-chat'))return false;
  const v=view,t=v.selected,id=Number(el.dataset.id),m=t?.messages.find(m=>m.id===id&&!m.deleted_at);
  if(!active(v,t)||!m||m.author_id!==v.identity.viewer||m.poll||navigator.onLine===false)return true;
  messageEditDialog(v,t,id);return true;
}

function forwardDialog(v,t,m){
  if(navigator.onLine===false||!active(v,t)||isGroup(t.id)||!m||m.deleted_at||m.poll||!['chat','dm','forward','message','reply'].includes(m.kind))return;
  const others=members().filter(p=>p.id!==v.identity.viewer&&p.id!==t.peer);
  showDialog('Forward message',`<form id="moot-forward-pick">
    <p>Choose who will receive a copy of this message. This does not share any replies, private Inbox items or attachments.</p>
    <label for="moot-forward-to">Destination</label><select id="moot-forward-to" name="destination" required data-autofocus>
    <option value="">Choose a conversation…</option>
    ${t.peer?`<option value="room">Everyone in ${esc(app.state.room.name)}</option>`:''}
    ${others.map(p=>`<option value="${esc(p.id)}">Direct message · ${esc(p.name)} · ${esc(role(p))}</option>`).join('')}
    </select><button type="submit">Review destination</button></form>`);
  const form=document.getElementById('moot-forward-pick');
  form.addEventListener('submit',e=>{
    e.preventDefault(); if(!active(v,t))return;
    const choice=form.elements.destination.value;
    if(choice!=='room'&&!others.some(p=>p.id===choice))return;
    const label=choice==='room'?'Everyone in '+app.state.room.name:'Direct message to '+member(choice)?.name;
    if(choice!=='room'&&!member(choice))return;
    showDialog('Confirm forwarding',`<form id="moot-forward-confirm">
      <p><strong>Destination: ${esc(label)}</strong></p>
      ${t.peer?'<p>This copies text from a private conversation to a different audience.</p>':''}
      <blockquote class="moot-forward-preview">${esc(m.text)}</blockquote>
      <button type="submit">Forward now</button><p id="moot-forward-status" role="status"></p></form>`);
    const confirm=document.getElementById('moot-forward-confirm');
    confirm.addEventListener('submit',async e2=>{
      e2.preventDefault();
      const sendButton=confirm.querySelector('button[type="submit"]');
      if(navigator.onLine===false||!active(v,t)||sendButton.disabled)return;
      sendButton.disabled=true;
      const status=document.getElementById('moot-forward-status');
      try{
        const body=choice==='room'?{audience:'room',expected_text:m.text}:{peer_id:choice,expected_text:m.text};
        const r=await api('/messages/'+m.id+'/forward',{method:'POST',body});
        if(!still(v))return;
        const destination=choice==='room'?'room':chatId(v.identity.viewer,choice);
        if(r.message?.conversation!==destination||!Number.isSafeInteger(r.message?.id))throw new ApiError('Unverified forward receipt.',0);
        if(confirm.isConnected)closeModal();
        toast('Forwarded to '+label+'.');
        if(visible(v))void refreshDirectory(v);
      }catch(err) {
        if(!still(v)||!confirm.isConnected)return;
        handleError(err);
        if(!confirm.isConnected)return;
        status.textContent=err.status>=400&&err.status<500?err.message:'Forward not confirmed. Check the destination before trying again.';
      }
    });
  });
}
// A fresh current scope check before presenting a held server receipt.
async function currentSendScope(v,t,call,current){
  const roster=verifiedBatchRoster(v,await call('/members?view=directory'));
  if(!current())throw new Error('Conversation changed.');
  if(t.peer){
    const peer=roster.get(t.peer);if(!peer||!member(t.peer))throw new Error('Conversation unavailable.');
    return 'Direct message with '+peer.name+' · Tag '+pickerCompareTag(t.peer);
  }
  if(isGroup(t.id)){
    const r=await call('/chat-groups/'+t.id);const g=r?.group;
    if(!current()||!g||g.id!==t.id||!Array.isArray(g.member_ids)||!g.member_ids.includes(v.identity.viewer)||typeof g.title!=='string'||!['group','channel'].includes(g.kind)||!groupFor(v,t.id))throw new Error('Conversation unavailable.');
    return (g.kind==='channel'?'Channel: ':'Group: ')+g.title+' · Tag '+pickerCompareTag('chat:'+t.id);
  }
  if(t.id!=='room')throw new Error('Conversation unavailable.');
  return 'Room chat: '+(app.state.room.name||'Workspace');
}
function parseOwnSendReceipt(v,t,ticket,r){
  if(r?.room_id!==app.state.room.id||r.viewer_id!==v.identity.viewer||r.conversation!==t.id||r.client_message_id!==ticket.body.client_message_id||!['saved','deleted','missing'].includes(r.state))throw new Error('Unverified send receipt.');
  if(r.state==='missing'){if(r.message_id!==undefined||r.created_at!==undefined||r.kind!==undefined||r.deleted_at!==undefined)throw new Error('Unverified send receipt.');return r;}
  if(!Number.isSafeInteger(r.message_id)||r.message_id<=0||typeof r.created_at!=='string'||typeof r.kind!=='string'||Boolean(ticket.file)!==(r.kind==='attachment')||(r.state==='saved'?r.deleted_at!==null:typeof r.deleted_at!=='string'))throw new Error('Unverified send receipt.');
  return r;
}
async function checkPendingReceipt(v,t){
  if(!active(v,t)||navigator.onLine===false||t.revoked)return;
  const d=draft(v,t),ticket=d.pending;
  if(!ticket?.uncertain||ticket.saving||ticket.checking||ticket.conversation!==t.id)return;
  v.pendingReceiptRead?.abort();const c=new AbortController();let timedOut=false;const timer=setTimeout(()=>{timedOut=true;c.abort();},10000);
  v.pendingReceiptRead=c;ticket.checking=true;paintComposer(v,t);
  const current=()=>active(v,t)&&!t.revoked&&d.pending===ticket&&v.pendingReceiptRead===c&&!c.signal.aborted;
  const call=path=>api(path,{signal:c.signal,rejectRedirect:true});
  const path='/conversations/send-receipt?'+new URLSearchParams({conversation:t.id,client_message_id:ticket.body.client_message_id});
  try{
    const first=parseOwnSendReceipt(v,t,ticket,await call(path));if(!current())return;
    await currentSendScope(v,t,call,current);if(!current())return;
    const r=parseOwnSendReceipt(v,t,ticket,await call(path));if(!current())return;
    if(first.state!=='missing'&&r.state!=='missing'&&first.message_id!==r.message_id)throw new Error('Send receipt changed.');
    if(r.state==='missing'){
      ticket.receiptChecked=true;d.status='No confirmed receipt yet. The earlier send may already be saved. '+(pendingExpired(ticket)?'It is too old to retry.':'You may explicitly retry the same send.');
      return;
    }
    d.pending=null;d.confirmed=ticket;d.status=r.state==='deleted'?'Earlier send was saved, then deleted on the server.':'Earlier send confirmed saved on server.';
    applyDraftConfirmation(v,t,d);saveDraftRecovery(v);
    // No implicit history open, ACK, send, or reconstruction from text.
  }catch(e){if(current()||timedOut&&active(v,t)&&d.pending===ticket&&v.pendingReceiptRead===c){if(!timedOut)handleError(e);if(active(v,t)&&d.pending===ticket){ticket.receiptChecked=true;d.status='Could not verify the earlier send. It may already be saved. Check again before choosing what to do.';}}}
  finally{
    clearTimeout(timer);ticket.checking=false;
    if(v.pendingReceiptRead===c)v.pendingReceiptRead=null;
    if(active(v,t))paintComposer(v,t);
  }
}
function infoTime(value){
  const date=new Date(typeof value==='string'&&/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}$/.test(value)?value+'Z':value);
  if(!Number.isFinite(date.getTime()))throw new Error('Unverified server time.');
  let zone=app.state.room.timezone||'UTC';
  try{new Intl.DateTimeFormat('en-US',{timeZone:zone});}catch{zone='UTC';}
  return new Intl.DateTimeFormat('en-US',{timeZone:zone,year:'numeric',month:'short',day:'numeric',hour:'numeric',minute:'2-digit',second:'2-digit'}).format(date)+' · '+zone;
}
function messageInfoDialog(v,t,id){
  if(!batchThreadCurrent(v,t))return;
  const source=t.messages.find(m=>m.id===id&&!m.deleted_at&&m.author_id===v.identity.viewer);if(!source)return;
  showDialog('Message info','<div class="moot-message-info"><p id="moot-message-info-status" role="status">Checking server status…</p><div id="moot-message-info-detail" hidden></div><p>Saved on server is not proof of device delivery, reading, or an agent response.</p><button type="button" class="btn btn-soft" id="moot-message-info-check">Check again</button></div>');
  const root=document.querySelector('#modal-root .moot-message-info'),modal=app.modal,session=app.sessionAbort.signal;
  const status=root.querySelector('[role=status]'),detail=root.querySelector('#moot-message-info-detail'),check=root.querySelector('#moot-message-info-check');
  let c=null,timer=null;
  const current=()=>batchThreadCurrent(v,t)&&!session.aborted&&app.modal===modal&&root.isConnected;
  const abort=()=>{clearTimeout(timer);c?.abort();c=null;};
  const op={abort(){abort();if(current()){detail.hidden=true;detail.replaceChildren();check.disabled=false;status.textContent=navigator.onLine===false?'Offline. Reconnect to verify current server status.':'Connection changed. Check current server status again.';}}};v.messageInfoOp?.abort();v.messageInfoOp=op;session.addEventListener('abort',abort,{once:true});
  modal.dispose=()=>{abort();session.removeEventListener('abort',abort);if(v.messageInfoOp===op)v.messageInfoOp=null;};
  function parse(r){
    const m=r?.message;if(!m||m.id!==id||m.conversation!==t.id||m.author_id!==v.identity.viewer||typeof m.created_at!=='string'||!(m.deleted_at===null||typeof m.deleted_at==='string')||!(m.edited_at===null||typeof m.edited_at==='string'))throw new Error('Unverified saved message.');return m;
  }
  async function read(){
    if(!current())return;
    abort();detail.hidden=true;detail.replaceChildren();check.disabled=true;
    if(navigator.onLine===false){status.textContent='Offline. Reconnect to verify current server status.';check.disabled=false;return;}
    status.textContent='Checking this message on the server…';const request=new AbortController();c=request;timer=setTimeout(()=>request.abort(),10000);
    const valid=()=>current()&&c===request&&!request.signal.aborted;
    const call=path=>api(path,{signal:request.signal,rejectRedirect:true});
    try{
      parse(await call('/messages/'+id));if(!valid())return;
      const scope=await currentSendScope(v,t,call,valid);if(!valid())return;
      const m=parse(await call('/messages/'+id));if(!valid())return;
      status.textContent=m.deleted_at?'Deleted on server (checked).':'Saved on server (checked).';
      detail.innerHTML='<p><strong>Chat:</strong> <span dir="auto">'+esc(scope)+'</span></p><p><strong>Saved at:</strong> '+esc(infoTime(m.created_at))+'</p>'+(m.deleted_at?'<p><strong>Deleted at:</strong> '+esc(infoTime(m.deleted_at))+'</p>':m.edited_at?'<p><strong>Edited at:</strong> '+esc(infoTime(m.edited_at))+'</p>':'');
      detail.hidden=false;
    }catch(e){if(current()&&c===request){if(!request.signal.aborted)handleError(e);if(current())status.textContent='Could not verify current server status. The message may be unavailable. Check again.';}}
    finally{if(c===request){clearTimeout(timer);c=null;if(current())check.disabled=false;}}
  }
  check.onclick=()=>void read();void read();
}
async function checkPendingHistory(v,t) {
  if(!active(v,t)||!pendingExpired(draft(v,t).pending)||draft(v,t).pending?.checking||navigator.onLine===false)return;
  const d=draft(v,t), ticket=d.pending;
  t.reviewingJump=true;
  t.scroll=null;
  const opened=await reload(v,t);
  if(opened&&active(v,t)&&d.pending===ticket&&!t.status&&!t.historyError){ticket.checked=true;ticket.receiptChecked=false;paintComposer(v,t);}
}
function confirmDiscardPending(v,t) {
  if(!active(v,t)||!pendingExpired(draft(v,t).pending)||draft(v,t).pending?.checking)return;
  const d=draft(v,t), ticket=d.pending;
  showDialog('Discard pending attempt?',`<p>This does not delete a message that may already have arrived. Your current draft will stay here. Sending again is a separate action.</p>
    <button type="button" data-autofocus id="moot-confirm-discard-pending">Discard pending attempt</button>`);
  document.getElementById('moot-confirm-discard-pending')?.addEventListener('click',()=>{
    if(!active(v,t)||d.pending!==ticket||!pendingExpired(ticket))return;
    d.pending=null;
    d.status='Pending attempt discarded. Your draft is still here.';
    closeModal();
    paintComposer(v,t);
    v.root.querySelector('#moot-compose-text')?.focus({preventScroll:true});
  });
}
export function chatPreviewAction(e){
  const el=e.target.closest('[data-chat-action]');
  if(!el)return false;
  const v=view;
  if(!visible(v))return true;
  const t=v.selected;
  if(navigator.onLine===false&&['older','newer','resume-unread','latest','search-hit','jump-message'].includes(el.dataset.chatAction)){
    toast('Reconnect to navigate history.','error');
    return true;
  }
  switch(el.dataset.chatAction){
    case 'new': newChat(v);break;
    case 'quick-actions': quickActions(v);break;
    case 'workspace-options': workspaceOptions();break;
    case 'draft-recovery': draftRecoveryDialog(v);break;
    case 'saved-messages': if(v.savedAvailable)savedMessagesDialog(v);break;
    case 'message-reports': if(v.reportsAvailable)messageReportsDialog(v);break;
    case 'report-message': if(t&&v.reportsAvailable)reportMessageDialog(v,t,Number(el.dataset.id));break;
    case 'save-message':if(t&&v.savedAvailable)void saveCurrentMessage(v,t,el);break;
    case 'switch-workspace': closeModal();v.root.querySelector('[data-action=workspace-menu]').click();break;
    case 'pending-contact': void pendingContacts(v);break;
    case 'invite-contact': void inviteContact(v,el.dataset.kind);break;
    case 'new-group': void groupEditor(v,el.dataset.kind);break;
    case 'group-add': void groupEditor(v,groupFor(v,el.dataset.id)?.kind,el.dataset.id);break;
    case 'rename-group': if(t)renameGroupDialog(v,t);break;
    case 'group-remove': void changeGroupMember(v,el.dataset.id,el.dataset.member);break;
    case 'room-work': if(t)renderWorkDialog(v,t,el.dataset.mode);break;
    case 'quick-manage': {
      const action=el.dataset.kind;
      if(app.state?.viewer?.role==='owner'&&!app.demo&&!app.state?.demo&&
        ['create-agent','invite-guest'].includes(action)) {
        closeModal();hooks.quickAction?.(action);
      }
      break;
    }
    case 'filter':setDirectoryFilter(v,el.dataset.filter);break;
    case 'clear-search':v.root.querySelector('#moot-list-query').value='';setDirectoryQuery(v,'');v.root.querySelector('#moot-list-query').focus();break;
    case 'retry-chat-search':if(Array.from(directoryTerm(v.query)).length<=120){v.nameFailed=false;v.error='';paintList(v);void refreshDirectory(v);}break;
    case 'select':if(directoryTerm(v.query))void chooseDirectoryName(v,el);else void select(v,el.dataset.conversation,el.dataset.peer||null,true,false,true);break;
    case 'choose': void chooseMemberPicker(v,el);break;
    case 'back': back(v);break;
    case 'more': void refreshDirectory(v,true);break;
    case 'retry-history': if(t)void retryInitialHistory(v,t,{manual:true,userInitiated:true});break;
    case 'check-send-receipt': if(t)void checkPendingReceipt(v,t);break;
    case 'check-send-history': if(t)void checkPendingHistory(v,t);break;
    case 'discard-pending-send': if(t)confirmDiscardPending(v,t);break;
    case 'older': if(t?.older)void reload(v,t,null,true);break;
    case 'newer': if(t?.newer)void reload(v,t,null,false,false,true);break;
    case 'resume-unread': {
      const first=t&&firstUnread(v,t);
      if(first){t.reviewingJump=false;void reload(v,t,first);}
      break;
    }
    case 'latest': if(t){t.reviewingJump=false;t.scroll=null;void reload(v,t);}break;
    case 'details': if(t)threadInfo(v,t);break;
    case 'direct-block-dialog': if(t)directBlockDialog(v,t);break;
    case 'personal-chat-pin': if(t)void changePersonalPin(v,t,el);break;
    case 'personal-chat-archive': if(t)void changePersonalArchive(v,t,el);break;
    case 'personal-chat-unread':if(t)void changePersonalUnread(v,t,el);break;
    case 'archive-view': switchArchiveView(v);break;
    case 'agent-notification-status': if(t)void checkAgentNotifications(v,t,el);break;
    case 'copy-agent-server-url': if(t)void copyAgentServerUrl(v,t,el);break;
    case 'agent-connection-options': if(t)void checkAgentConnection(v,t,el);break;
    case 'manage-mcp-links': if(t)manageMcpLinks(v,t,el);break;
    case 'thread-search': if(t)searchDialog(v,t);break;
    case 'return-search': if(t)searchDialog(v,t,true);break;
    case 'return-global-search':if(t?.returnGlobalSearch){if(t.returnGlobalSearch.kind==='saved')savedMessagesDialog(v,t.returnGlobalSearch);else globalSearchDialog(v,t.returnGlobalSearch);}break;
    case 'global-search': globalSearchDialog(v);break;
    case 'file-catalog': if(t)fileCatalog(v,t);break;
    case 'link-catalog': if(t)linkCatalog(v,t);break;
    case 'return-files': if(t){if(t.returnFiles?.kind==='links')linkCatalog(v,t,true);else fileCatalog(v,t,true);}break;
    case 'close-poll': if(t)closePollDialog(v,t,Number(el.dataset.id));break;
    case 'check-poll-vote': if(t)void checkPollVote(v,t,Number(el.dataset.id));break;
    case 'check-reaction-state': if(t)void checkReactionState(v,t,Number(el.dataset.id));break;
    case 'reply-private': if(t)privateReplyDialog(v,t,Number(el.dataset.id));break;
    case 'return-private-group': if(t)returnPrivateGroup(v,t);break;
    case 'search-hit':
      if(t) {
        const results=el.closest('#moot-results');
        t.returnFiles=null;
        t.returnSearch={term:results?.dataset.query||'',cursors:JSON.parse(results?.dataset.cursors||'[null]'),id:Number(el.dataset.id)};
        closeModal();t.reviewingJump=true;paintHeading(v);void reload(v,t,Number(el.dataset.id),false,false,false,false,false,true);
      }
      break;
    case 'close-details': if(t)closeDetails(v,t);break;
    case 'pinned': if(t)void showPins(v,t);break;
    case 'copy-draft': if(t){const text=draft(v,t).text;showDialog('Copy draft',`<label for="moot-copy-draft-text">Unsent draft</label><textarea id="moot-copy-draft-text" readonly data-autofocus>${esc(text)}</textarea>`);document.getElementById('moot-copy-draft-text')?.select();}break;
    case 'record-voice': if(t)void startVoice(v,t);break;
    case 'cancel-voice': cancelVoice(v,'Recording discarded.');if(t)paintComposer(v,t);break;
    case 'stop-voice': if(v.voice)stopVoice(v,v.voice);break;
    case 'listen-voice-draft': if(t)void listenVoiceDraft(v,t);break;
    case 'play-voice': if(t)void playVoice(v,t,Number(el.dataset.id));break;
    case 'choose-chat-file': {
      if(!canAttach(v,t)||v.voice)break;
      const d=draft(v,t);if(d.pending||d.batch||d.file?.voice_note)break;
      const picker=v.root.querySelector('#moot-compose-file-input');
      v.filePicker={thread:t,draft:d};picker.value='';picker.click();
      break;
    }
    case 'review-batch': if(t)openBatchReview(v,t);break;
    case 'remove-chat-file': {
      if(!active(v,t))break;const d=draft(v,t);if(d.pending)break;
      d.file=null;d.revision++;d.status='';paintList(v);paintComposer(v,t);break;
    }
    case 'preview-draft-picture': if(t)void previewDraftPicture(v,t);break;
    case 'preview-chat-file': if(t)void showFilePreview(v,t,Number(el.dataset.id));break;
    case 'download-chat-file': if(t)void downloadChatFile(v,t,Number(el.dataset.id));break;
    case 'room-attachments': if(active(v,t)&&t.id==='room'&&t.ready&&!t.revoked&&navigator.onLine!==false){closeModal();hooks.attachments?.('chat');}break;
    case 'mention': {if(t)openMentionIcon(v,t);break;}
    case 'draft-emoji': {
      if(!active(v,t)||t.revoked||(isGroup(t.id)&&groupFor(v,t.id)?.can_post!==true)||v.composition?.draft===draft(v,t))break;
      const d=draft(v,t), rev=d.revision;
      showDialog('Insert emoji', '<p>Choose an emoji to insert into your unsent message.</p><div class="moot-emoji-picker" role="group" aria-label="Emoji">'+draftEmojis.map((emoji,i)=>`<button type="button" data-moot-draft-emoji="${i}" aria-label="Insert ${emoji}">${emoji}</button>`).join('')+'</div>');
      for(const choice of document.querySelectorAll('[data-moot-draft-emoji]'))choice.addEventListener('click',()=>{
        if(!active(v,t)||d.revision!==rev||draft(v,t)!==d||t.revoked||(isGroup(t.id)&&groupFor(v,t.id)?.can_post!==true))return;
        const glyph=draftEmojis[Number(choice.dataset.mootDraftEmoji)];
        if(!glyph)return;
        const field=v.root.querySelector('#moot-compose-text');
        // Change only the currently bound draft. No send or server call.
        const start=d.start,end=d.end;
        closeModal();
        field.focus({preventScroll:true});field.setRangeText(glyph,start,end,'end');
        field.dispatchEvent(new Event('input',{bubbles:true}));
      });
      break;
    }
    case 'select-forward-messages': if(t)selectForwardMessages(v,t,Number(el.dataset.id));break;
    case 'check-file-forward': if(t&&v.batchForwardPending?.file)batchForwardStatus(v,t,v.batchForwardPending);break;
    case 'forward-file': if(t)forwardFile(v,t,t.messages.find(m=>m.id===Number(el.dataset.id)));break;
    case 'message-info': if(t)messageInfoDialog(v,t,Number(el.dataset.id));break;
    case 'mention-details': if(t)mentionDetails(v,t,Number(el.dataset.id),el.dataset.mentionId);break;
    case 'forward-message': if(t)forwardDialog(v,t,t.messages.find(m=>m.id===Number(el.dataset.id)));break;
    case 'from-info-search': if(t){closeModal();searchDialog(v,t);}break;
    case 'jump-message':
      if(t){closeModal();if(el.classList.contains('moot-quote'))void openOriginalQuote(v,t,Number(el.dataset.id));else{t.reviewingJump=true;void reload(v,t,Number(el.dataset.id),false,false,false,false,false,true);}}break;
    case 'copy-message': {
      const message=t?.messages.find(m=>m.id===Number(el.dataset.id)&&!m.deleted_at);
      if(message) {
        const original=messageHasReadableMentions(message,mentionDisplayContacts(v,t));
        const display=()=>{if(active(v,t))showDialog('Copy message',`<label for="moot-copy-text">${original?'Original message text (including exact tag codes)':'Message text'}</label><textarea id="moot-copy-text" readonly data-autofocus>${esc(message.text)}</textarea>`);};
        if(navigator.clipboard?.writeText)void navigator.clipboard.writeText(message.text).then(()=>{if(active(v,t))toast(original?'Copied original text, including exact tags.':'Copied.');},display);
        else display();
      }
      break;
    }
    case 'meeting-reply-back': back(v);break;
    case 'check-reply-source': if(t)void checkReplySource(v,t,{force:true});break;
    case 'cancel-reply': if(t){const d=draft(v,t);stopReplyReview(v);d.reply=null;d.replyReview=null;d.revision++;if(!d.pending)d.status='';paintComposer(v,t);}break;
    case 'meeting': closeModal();hooks.navigate?.('today');break;
    case 'goto': closeModal();hooks.navigate?.(el.dataset.tab);break;
    case 'legacy-poll': case 'legacy-schedule': closeModal();hooks.legacy?.(el.dataset.chatAction);break;
  }
  return true;
}
window.addEventListener('offline',()=>{pauseChatPreview();refreshChatPreview();});
window.addEventListener('resize',()=>{
  const v=view,t=v.selected;
  if(active(v,t)&&t.details&&!canDock()) {
    t.details=false;const panel=v.root.querySelector('#moot-thread-detail');panel.hidden=true;panel.replaceChildren();v.root.querySelector('#moot-thread-info').setAttribute('aria-expanded','false');delete v.root.querySelector('.moot-chat').dataset.details;
  } 
});
window.addEventListener('popstate',event=>{
  const v=view, to=mobileEntry(event.state), from=mobileNav?.current;
  if(!to||!from||from.tab!==app.tab||!still(v)||!isSmall()||document.hidden||hooks.historyPreview?.()===false){
    if(mobileNav){mobileNav.current=to||null;mobileNav.reversing=false;}
    return;
  }
  if(mobileNav.reversing){mobileNav.reversing=false;return;}
  if(to===from)return;
  if(app.modal){
    closeModal();
    if(from.kind!=='picker'){reverseMobileTraversal(from,to);return;}
  } else if(visible(v)){
    const details=v.root.querySelector('.moot-message-menu[open]');
    if(details){details.open=false;details.querySelector('summary')?.focus();reverseMobileTraversal(from,to);return;}
  }
  if(from.kind==='meeting'&&to.tab==='today'&&v.meetingReplyReturn){
    mobileNav.current=to;
    back(v,true);
    return;
  }
  if(to.tab!=='chat'){
    if(app.tab!==to.tab&&!hooks.historyNavigate?.(to.tab)){reverseMobileTraversal(from,to);return;}
    v.mobileOpen=false;
    mobileNav.current=to;
    return;
  }
  const thread=to.thread;
  const reopen=Boolean(to.kind==='thread'&&thread&&
    (!thread.peer||member(thread.peer))&&!(v.selected?.id===thread.id&&v.selected.revoked));
  if(app.tab!=='chat'){
    if(!hooks.historyNavigate?.('chat')){reverseMobileTraversal(from,to);return;}
  }
  mobileNav.current=to;
  if(!visible(v))return;
  if(reopen && v.selected?.privateReplyReturn?.group===thread.id && groupFor(v,thread.id))returnPrivateGroup(v,v.selected,true);
  else if(reopen) void select(v,thread.id,thread.peer,true,true);
  else {
    if(to.kind==='thread'||to.kind==='meeting'){to.kind='list';to.thread=null;}
    if(v.mobileOpen)back(v,true);
  }
  if(to.kind==='picker')newChat(v,true);
});
export function clearMeetingReplyReturn() {
  view.meetingReplyReturn=null;
}
export async function openRoomReplyFromMeeting(message, returnToMeetings) {
  const v=view;
  if(!visible(v)||message?.conversation!=='room'||message.deleted_at||
    !Number.isSafeInteger(message.id)||message.id<1||typeof returnToMeetings!=='function') return false;
  v.meetingReplyReturn=returnToMeetings;
  const loading=select(v,'room',null,true);
  const t=v.selected;
  if(!active(v,t)||t.id!=='room') return false;
  const d=draft(v,t);
  setReplyDraft(v,t,d,message);
  // The initial unread anchor still scrolls into view, but must not take
  // focus away from a reply explicitly opened from Meetings.
  t.meetingReplyLoading=true;
  paintComposer(v,t);
  const input=v.root.querySelector('#moot-compose-text');
  input.focus({preventScroll:true});
  try { await loading; }
  finally { t.meetingReplyLoading=false; }
  if(!active(v,t)||d.reply!==message.id||app.modal)return false;
  if(document.activeElement===document.body||document.activeElement===v.root.querySelector('#moot-thread-title')) {
    input.focus({preventScroll:true});
  }
  return true;
}

export function previewReply(id) {
  const v=view,t=v.selected;
  if(!t||!active(v,t)||isGroup(t.id)&&!groupFor(v,t.id)?.can_post||!t.messages.some(m=>m.id===id&&!m.deleted_at))return false;
  const d=draft(v,t);setReplyDraft(v,t,d,t.messages.find(m=>m.id===id));
  for(const menu of v.root.querySelectorAll('.moot-message-menu[open]'))menu.open=false;
  v.root.querySelector('#moot-compose-text').focus();
  paintComposer(v,t);void checkReplySource(v,t,{force:true});
  return true;
}
function closePollDialog(v,t,id){
  const original=t.messages.find(m=>m.id===id&&!m.deleted_at&&m.poll&&m.author_id===v.identity.viewer);
  if(!active(v,t)||!original||original.poll.closed||navigator.onLine===false||v.pollActions.has(id))return;
  const question=original.poll.question;
  if(typeof question!=='string')return;
  showDialog('Close poll?',`<p class="moot-close-poll-question" dir="auto"><strong>${esc(question)}</strong></p><p>In <strong dir="auto">${esc(threadTitle(t))}</strong>. Existing votes stay. No one can change their vote after closing, and the poll cannot reopen.</p><p id="moot-close-poll-status" role="status">Checking current poll…</p><button type="button" id="moot-confirm-poll-close" class="btn btn-primary" disabled>Close poll</button><button type="button" id="moot-check-poll-close" class="btn btn-soft" hidden>Check current poll</button>`);
  const modal=app.modal,session=app.sessionAbort.signal,c=new AbortController(),
    confirm=document.getElementById('moot-confirm-poll-close'),check=document.getElementById('moot-check-poll-close'),status=document.getElementById('moot-close-poll-status');
  if(!modal||!confirm||session.aborted)return;
  let phase='loading',attempted=false;
  const current=()=>app.modal===modal&&!c.signal.aborted&&!session.aborted&&active(v,t)&&confirm.isConnected;
  const abort=()=>{c.abort();if(app.modal===modal)closeModal();};
  modal.dispose=()=>{c.abort();session.removeEventListener('abort',abort);if(attempted&&['saving','checking'].includes(phase)&&still(v))toast('Poll close not confirmed. Open the poll to check its current status.');};
  session.addEventListener('abort',abort,{once:true});
  const buttons=()=>{confirm.disabled=phase!=='ready';check.hidden=phase!=='blocked';};
  function blocked(text){if(!current())return;phase='blocked';status.textContent=text;buttons();}
  async function read(){
    if(!current())return;
    if(navigator.onLine===false){blocked('Check current poll when connected.');return;}
    phase='checking';status.textContent='Checking current poll…';buttons();
    try{
      const r=await api('/messages/'+id,{signal:c.signal,rejectRedirect:true});
      if(!current())return;
      const m=r.message;
      if(!m||m.id!==id||m.conversation!==t.id||m.author_id!==v.identity.viewer)throw new Error('Unverified current poll.');
      if(m.deleted_at||!m.poll){merge(t,[m]);paintPollStatus(v,t);phase='done';status.textContent='This poll is no longer available.';buttons();return;}
      if(m.poll.question!==question){blocked('The poll changed. Close this dialog and reopen the current poll.');return;}
      // Do not apply a stale read that would reopen a locally known closed poll.
      const known=t.messages.find(x=>x.id===id&&!x.deleted_at&&x.poll);
      if(!known){phase='done';status.textContent='This poll is no longer in the current conversation view.';buttons();return;}
      if(known.poll.closed&&!m.poll.closed){blocked('The poll changed while checking. Check current poll again.');return;}
      if(v.request?.reconcile)v.request.abort();
      merge(t,[m]);paintPollStatus(v,t);
      if(m.poll.closed){phase='done';status.textContent='Poll closed. Existing votes are kept.';}
      else{phase='ready';status.textContent=attempted?'Poll is still open. Review before closing again.':'';}
      buttons();
    }catch(e){
      if(!current())return;handleError(e);if(!current())return;
      if(e.status===404){phase='done';status.textContent='This poll is no longer available.';buttons();return;}
      blocked(attempted?'Close not confirmed. Check current poll before trying again.':'Could not check current poll. Check before closing.');
    }
  }
  check.onclick=()=>{if(phase==='blocked')void read();};
  confirm.onclick=async()=>{
    if(!current()||phase!=='ready'||navigator.onLine===false)return;
    const known=t.messages.find(m=>m.id===id&&!m.deleted_at&&m.author_id===v.identity.viewer&&m.poll?.question===question);
    if(!known||known.poll.closed){blocked('The poll changed. Check current poll before closing.');return;}
    attempted=true;phase='saving';status.textContent='Closing poll…';buttons();
    try{await api('/messages/'+id+'/poll-close',{method:'POST',body:{expected_question:question},signal:c.signal,rejectRedirect:true});}
    catch(e){if(current())handleError(e);}
    finally{if(current())await read();}
  };
  void read();
}

// Only one unresolved reaction per exact authorized visible message.
// The stale displayed action never becomes an inverse toggle on retry.
function reactionCurrent(v,t,id,op){
  return active(v,t)&&v.reactionActions.get(id)===op&&op.conversation===t.id&&t.messages.some(m=>m.id===id&&!m.deleted_at);
}
function paintReactionStatus(v,t){if(active(v,t)&&t.ready){rememberScroll(v,t);paintLog(v,t);}}
async function checkReactionState(v,t,id){
  const op=v.reactionActions.get(id);
  if(!op||!reactionCurrent(v,t,id,op)||op.checking)return;
  const uncertain=()=>{op.check=true;op.blocked=true;op.text=op.emoji+' not confirmed. Check reactions before choosing again.';paintReactionStatus(v,t);};
  if(navigator.onLine===false){uncertain();return;}
  op.checking=true;op.check=false;op.blocked=true;op.text='Checking '+op.emoji+' reaction…';paintReactionStatus(v,t);
  try{
    const r=await api('/messages/'+id,{rejectRedirect:true});
    if(!reactionCurrent(v,t,id,op))return;
    const m=r.message;
    if(!m||m.id!==id||m.conversation!==t.id)throw new Error('Unverified reaction response.');
    if(m.deleted_at){merge(t,[m]);v.reactionActions.delete(id);paintReactionStatus(v,t);return;}
    if(!Array.isArray(m.your_reactions)||!m.your_reactions.every(e=>typeof e==='string'))throw new Error('Unverified reaction state.');
    const actual=m.your_reactions.includes(op.emoji);
    if(v.request?.reconcile)v.request.abort();
    merge(t,[m]);v.reactionActions.delete(id);paintReactionStatus(v,t);
    if(actual!==op.desired)toast('Current reaction is different. Review the message before changing it.');
  }catch(e){
    if(!reactionCurrent(v,t,id,op))return;
    handleError(e);
    if(!reactionCurrent(v,t,id,op))return;
    if(e.status===404||e.status===403){v.reactionActions.delete(id);t.messages=t.messages.filter(m=>m.id!==id);paintReactionStatus(v,t);toast('Message no longer available.');return;}
    uncertain();
  }finally{
    op.checking=false;
    if(!reactionCurrent(v,t,id,op)&&v.reactionActions.get(id)===op)v.reactionActions.delete(id);
  }
}
export function reactInPreview(el){
  if(!el.closest('.moot-chat'))return false;
  const v=view,t=v.selected,id=Number(el.dataset.id),emoji=el.dataset.emoji,raw=el.dataset.reactionExpected;
  if(!active(v,t)||navigator.onLine===false||!el.isConnected||el.disabled)return true;
  const m=t.messages.find(m=>m.id===id&&!m.deleted_at);
  if(!m||!Array.isArray(m.your_reactions)||!app.state?.reactions_allowed?.includes(emoji)||!['true','false'].includes(raw)||v.reactionActions.has(id))return true;
  const expected=raw==='true',desired=!expected;
  const op={conversation:t.id,emoji,desired,blocked:true,check:false,checking:false,text:'Saving '+emoji+' reaction…'};
  const menu=el.closest('.moot-message-menu');
  if(menu)menu.open=false;
  v.reactionActions.set(id,op);paintReactionStatus(v,t);
  void (async()=>{
    try{
      if(m.your_reactions.includes(emoji)===expected)await api('/messages/'+id+'/reaction-state',{method:'POST',body:{emoji,expected,active:desired},rejectRedirect:true});
    }catch(e){if(reactionCurrent(v,t,id,op))handleError(e);}
    finally{
      if(reactionCurrent(v,t,id,op))await checkReactionState(v,t,id);
      else if(v.reactionActions.get(id)===op)v.reactionActions.delete(id);
    }
  })();
  return true;
}
// One in-flight vote per exact authorized poll. If transport loses the
// acknowledgement, only a fresh GET can unlock choices. A repeated/stale
// native desired-state request cannot invert the original selection.
function pollCurrent(v,t,id,op){
  return active(v,t)&&v.pollActions.get(id)===op&&op.conversation===t.id&&t.messages.some(m=>m.id===id&&m.poll&&!m.deleted_at);
}
function paintPollStatus(v,t){if(active(v,t)&&t.ready){rememberScroll(v,t);paintLog(v,t);}}
async function checkPollVote(v,t,id){
  const op=v.pollActions.get(id);
  if(!op||!pollCurrent(v,t,id,op)||op.checking)return;
  if(navigator.onLine===false){
    op.check=true;op.blocked=true;op.text='Vote not confirmed. Check current vote before choosing again.';paintPollStatus(v,t);return;
  }
  op.checking=true;op.check=false;op.blocked=true;op.text='Checking current vote…';paintPollStatus(v,t);
  try{
    const r=await api('/messages/'+id,{rejectRedirect:true});
    if(!pollCurrent(v,t,id,op))return;
    const m=r.message;
    if(!m||m.id!==id||m.conversation!==t.id)throw new Error('Unverified vote response.');
    if(m.deleted_at||!m.poll){merge(t,[m]);v.pollActions.delete(id);paintPollStatus(v,t);return;}
    const current=m.poll.my_vote;
    if(current!==null&&(!Number.isSafeInteger(current)||!m.poll.options?.some(o=>o.index===current)))throw new Error('Unverified current vote.');
    // A started-before-check history response must not restore the stale
    // pre-write poll. Preserve the reader's existing anchor and window.
    if(v.request?.reconcile)v.request.abort();
    merge(t,[m]);v.pollActions.delete(id);paintPollStatus(v,t);
    if(m.poll.closed)toast('Poll closed. Current vote checked.');
    else if(current!==op.desired)toast('Current vote is different. Review the poll before changing it.');
  }catch(e){
    if(!pollCurrent(v,t,id,op))return;
    handleError(e);if(!pollCurrent(v,t,id,op))return;
    if(e.status===404){v.pollActions.delete(id);t.messages=t.messages.filter(m=>m.id!==id);paintPollStatus(v,t);toast('Poll no longer available.');return;}
    op.check=true;op.text='Vote not confirmed. Check current vote before choosing again.';paintPollStatus(v,t);
  }finally{
    op.checking=false;
    if(!active(v,t)&&v.pollActions.get(id)===op)v.pollActions.delete(id);
  }
}
export function voteInPreview(el){
  if(!el.closest('.moot-chat'))return false;
  const v=view,t=v.selected,id=Number(el.dataset.id),option=Number(el.dataset.option),raw=el.dataset.voteExpected;
  if(!active(v,t)||navigator.onLine===false||!el.isConnected||el.disabled)return true;
  const m=t.messages.find(m=>m.id===id&&!m.deleted_at&&m.poll);
  if(!m||m.poll.closed||!m.poll.options?.some(o=>o.index===option)||v.pollActions.has(id))return true;
  const expected=raw==='none'?null:Number(raw);
  if(expected!==null&&(!Number.isSafeInteger(expected)||!m.poll.options.some(o=>o.index===expected)))return true;
  const desired=expected===option?null:option;
  const op={conversation:t.id,desired,blocked:true,check:false,checking:false,text:'Saving vote…'};
  v.pollActions.set(id,op);paintPollStatus(v,t);
  void (async()=>{
    try{
      if(m.poll.my_vote===expected)await api('/messages/'+id+'/vote-state',{method:'POST',body:{expected_option:expected,option:desired},rejectRedirect:true});
    }catch(e){if(pollCurrent(v,t,id,op))handleError(e);}
    finally{
      if(pollCurrent(v,t,id,op))await checkPollVote(v,t,id);
      else if(v.pollActions.get(id)===op)v.pollActions.delete(id);
    }
  })();
  return true;
}
export function previewMessage(id) {
  const v=view,t=v.selected;
  return active(v,t) ? t.messages.find(m=>m.id===Number(id))||null : null;
}
export function previewHasDraft() {
  return [...view.messageEdits.values()].some(e=>e.pending||messageEditDirty(e)) ||
    [...view.drafts.values()].some(d=>d.text.trim()||d.file||d.pending||d.batch) ||
    [...view.work.values()].some(d=>d.text.trim()||['saving','unconfirmed'].includes(d.phase));
}
export function pauseChatPreview() {
  stopReplyReview(view);stopQuoteOpen(view);
  cancelVoice(view); clearFileRead(view);cancelInitialHistoryRetry(view.selected);
  view.request?.abort();view.request=null;
  view.summary?.abort();view.search?.abort();view.reads?.abort();view.sync?.abort();view.sync=null;
  view.summary=null; view.directoryQueued=view.moreQueued=false;
  view.rosterRequest?.controller.abort(); view.rosterRequest=null;
  view.pinWrite?.controller?.abort();clearTimeout(view.pinWrite?.timer);
  view.archiveWrite?.controller?.abort();clearTimeout(view.archiveWrite?.timer);view.archiveRead?.controller?.abort();clearTimeout(view.archiveRead?.timer);view.unreadWrite?.controller?.abort();clearTimeout(view.unreadWrite?.timer);view.unreadRead?.controller?.abort();clearTimeout(view.unreadRead?.timer);clearTimeout(view.nameTimer);view.nameChoice?.controller?.abort();clearTimeout(view.nameChoice?.timer);view.savedWrite?.controller?.abort();clearTimeout(view.savedWrite?.timer);view.savedDialog?.abort?.();view.batchForwardDialog?.abort?.();view.directBlockRead?.abort();view.pendingReceiptRead?.abort();view.messageInfoOp?.abort();view.deleteDialog?.abort?.();view.editDialog?.abort?.();
  const picker=view.memberPicker;
  if(picker?.controller){
    picker.controller.abort();picker.controller=null;picker.checking=false;picker.failed=!picker.ready;
    picker.status=picker.ready?'Connection changed. Choose a current contact again.':'Refresh contacts before choosing.';
    paintMemberPicker(view);
  }
  if(view.root?.isConnected&&view.selected)rememberScroll(view,view.selected);
}
export function refreshChatPreview({reconnect=false}={}) {
  const v=view;
  if(!visible(v))return;
  if(active(v,v.selected))paintComposer(v,v.selected);
  if(navigator.onLine===false){
    if(active(v,v.selected)&&v.selected.ready)paintLog(v,v.selected);
    return;
  }
  void refreshRoster(v);
  void refreshDirectory(v);
  if(v.selected?.ready&&draft(v,v.selected).reply)void checkReplySource(v,v.selected);
  if(v.selected?.ready)void reload(v,v.selected,null,false,true);
  else if(v.selected)void retryInitialHistory(v,v.selected,{reconnect});
}

// SSE frame boundaries need not align with byte chunks. A bounded fallback
// long-poll uses the last processed cursors, never the reader's position.
async function stream(v,n,signal) {
  const code=encodeURIComponent(v.identity.room);
  const res=await fetch('/api/v1/events?room='+code+'&after='+n.after+'&inbox_after='+n.inboxAfter,{
    headers:{Authorization:'Bearer '+app.viewerKey,Accept:'text/event-stream'},
    cache:'no-store',redirect:'error',signal,
  });
  if(!res.ok){
    const body=res.status===401?await res.json().catch(()=>null):null;
    throw new ApiError('Live updates temporarily unavailable.',res.status,body?.error||null);
  }
  if(!res.headers.get('content-type')?.startsWith('text/event-stream')||!res.body)throw new Error('Live stream not available.');
  const reader=res.body.getReader();
  const decoder=new TextDecoder();
  let buffer='',ready=false;
  try{
    while(visible(v)&&!signal.aborted){
      const part=await reader.read();
      if(part.done)break;
      buffer+=decoder.decode(part.value,{stream:true});
      let match;
      while((match=/\r?\n\r?\n/.exec(buffer))){
        const frame=buffer.slice(0,match.index);
        buffer=buffer.slice(match.index+match[0].length);
        const fields=frame.split(/\r?\n/);
        const kind=fields.find(x=>x.startsWith('event:'))?.slice(6).trim();
        const body=fields.filter(x=>x.startsWith('data:')).map(x=>x.slice(5).replace(/^ /,'')).join('\n');
        if(!kind||!body)continue;
        const event=JSON.parse(body);
        if(kind==='stream.ready'){ready=true;continue;}
        if(!ready)throw new Error('Unverified live stream.');
        if(!visible(v)||signal.aborted)return;
        if(kind==='message.created'){
          const id=Number(event.message_id||event.id);
          if(!Number.isSafeInteger(id))throw new Error('Invalid message notification.');
          try{
            const r=await api('/messages/'+id,{signal});
            if(!visible(v)||signal.aborted)return;
            const m=r.message;
            if(!m||m.id!==id)throw new Error('Unverified message update.');
            const t=v.selected;
            if(t&&active(v,t)&&t.ready&&m.conversation===t.id&&!m.deleted_at){
              if(!t.messages.some(old=>old.id===m.id))announceIncoming(v,t,m);
              if(t.newer||v.request){t.newer=true;rememberScroll(v,t);}
              else{
                rememberScroll(v,t);
                if(!t.scroll?.bottom)t.newCount++;
                if(t.messages.length>=150&&!t.scroll?.bottom){t.newer=true;rememberScroll(v,t);}
                else {merge(t,[m]);t.messages=t.messages.slice(-150);paintLog(v,t);}
              }
            }
          }catch(e){if(e?.status!==404)throw e;}
          await refreshDirectory(v);
        }else if(kind==='inbox.created') { await hooks.refreshInbox?.(); }
        else if(kind==='meeting.changed') { await hooks.refreshMeeting?.(); }
        if(!visible(v)||signal.aborted)return;
        if(Number.isSafeInteger(event.after)&&event.after>=n.after)n.after=event.after;
        if(Number.isSafeInteger(event.inbox_after)&&event.inbox_after>=n.inboxAfter)n.inboxAfter=event.inbox_after;
      }
      if(buffer.length>16384)throw new Error('Live event frame too large.');
    }
    if(!ready)throw new Error('Live stream not confirmed.');
  }finally{await reader.cancel().catch(()=>{});}
}
async function waitOnce(v,n,signal) {
  const data=await api('/wait?timeout=20&after='+n.after+'&inbox_after='+n.inboxAfter,{signal});
  if(!visible(v)||signal.aborted)return;
  if(data?.messages?.length||data?.inbox?.items?.length){
    await refreshDirectory(v);
    if(v.selected?.ready)await reload(v,v.selected,null,false,true);
    if(!visible(v)||signal.aborted)return;
    await hooks.refreshInbox?.();
  }
  if(Number.isSafeInteger(data?.next_after)&&data.next_after>=n.after)n.after=data.next_after;
  if(Number.isSafeInteger(data?.inbox?.latest_id)&&data.inbox.latest_id>=n.inboxAfter)n.inboxAfter=data.inbox.latest_id;
}
export async function refreshPreviewMessage(id, { remove = false } = {}) {
  const v=view,t=v.selected;
  id=Number(id);
  if(remove)v.voicePositions.delete(id);
  if(!active(v,t)||!t.messages.some(m=>m.id===id))return;
  try {
    if(remove) { t.messages=t.messages.filter(m=>m.id!==id); }
    else {
      const r=await api('/messages/'+id);
      if(!active(v,t)||r?.message?.id!==id||r.message.conversation!==t.id)return;
      if(r.message.deleted_at)v.voicePositions.delete(id);
      merge(t,[r.message]);
    }
    rememberScroll(v,t);
    paintLog(v,t);
    void refreshDirectory(v);
  } catch(e) { if(active(v,t))handleError(e); }
}
function announceIncoming(v,t,m) {
  if(!active(v,t)||!m||m.author_id===v.identity.viewer)return;
  const status=v.root.querySelector('#moot-live-messages');
  clearTimeout(v.announceTimer);
  v.announceCount=(v.announceCount||0)+1;
  v.announceTimer=setTimeout(()=>{
    if(active(v,t)) {
      status.textContent='';
      setTimeout(()=>{if(active(v,t)) status.textContent=v.announceCount===1?'1 new message in '+threadTitle(t):v.announceCount+' new messages in '+threadTitle(t); v.announceCount=0;},30);
    } else v.announceCount=0;
  },300);
}
function startSync(v,snapshot){
  const controller=new AbortController();
  v.sync=controller;
  const n=v.cursors??={after:snapshot.message_after,inboxAfter:Number(snapshot.inbox_after)||0};
  const signal=controller.signal;
  (async()=>{
    let delay=350;
    while(visible(v)&&!signal.aborted){
      try{
        await stream(v,n,signal);
        delay=350;
      }catch(e){
        if(!visible(v)||signal.aborted)break;
        handleError(e);
        if(!visible(v))break;
        try{await waitOnce(v,n,signal);delay=500;}
        catch(err){if(!visible(v)||signal.aborted)break;handleError(err);delay=Math.min(10000,delay*2);}
      }
      if(visible(v)&&!signal.aborted)await new Promise(resolve=>setTimeout(resolve,delay+Math.random()*250));
    }
    if(v.sync===controller)v.sync=null;
  })();
}

window.addEventListener('offline',()=>{if(view.fileRead?.meta.voice_note&&view.fileRead.modal)clearFileRead(view);clearBatchReview(view);});
