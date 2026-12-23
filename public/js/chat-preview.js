import { app, api, ApiError, openModal, closeModal, toast } from './store.js';
import { esc, dayKey, fmtDateLong, msgTime, leftLabel, avatarFor, renderMessage } from './ui.js';

export const previewEnabled = new URLSearchParams(location.search).get('chats') === '1';
const DIRECTORY_STEP = 30, DIRECTORY_BATCH = 100;
const blank = () => ({
  identity: null, selected: null, directory: [], directoryDepth: DIRECTORY_STEP, room: null, next: null,
  roster: null, rosterRequest: null, directoryQueued: false, moreQueued: false,
  drafts: new Map(), filter: 'all', query: '', reads: null, request: null, search: null,
  sync: null, lastSync: 0, summary: null, error: '', root: null, mobileOpen: false,
});
const SEND_RETRY_MAX_AGE = 24 * 60 * 60 * 1000;
const HISTORY_RETRY_DELAYS = [1500, 3000, 6000, 12000];
let view = blank();
let hooks = {};
export function configureChatPreview(options) { hooks = options; }
export function resetChatPreview() {
  view.reads?.abort(); view.request?.abort(); view.search?.abort(); view.summary?.abort(); view.sync?.abort(); view.rosterRequest?.controller.abort();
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
const threadTitle = t => t.peer ? (member(t.peer)?.name || t.title || 'Unavailable member') : (app.state?.room?.name || 'Room chat');
const draft = (v,t) => {
  if (!v.drafts.has(t.id)) v.drafts.set(t.id,{text:'',start:0,end:0,revision:0,reply:null,pending:null});
  return v.drafts.get(t.id);
};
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
const isSmall = () => matchMedia('(max-width:759px)').matches;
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
  if(!previewEnabled||!isSmall()||!app.state?.viewer||hooks.historyPreview?.()===false||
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
  if (v.root !== root || !root.querySelector('.moot-chat')) {
    v.root = root;
    root.innerHTML = `<div class="moot-chat">
      <section class="moot-chat-list" aria-label="Conversations">
        <header><div><span class="moot-eyebrow">${esc(app.state.room.name)}</span><h1>Chats</h1></div>
          ${button('new','New chat','class="moot-new"')}</header>
        <label class="visually-hidden" for="moot-list-query">Filter conversations</label><input id="moot-list-query" type="search" placeholder="Find a conversation" autocomplete="off">
        <div class="moot-filters" role="group" aria-label="Conversation filters">${['all','unread','people','agents'].map(k=>button('filter',k,'data-filter="'+k+'"')).join('')}</div>
        <p role="status" id="moot-list-status"></p>
        <ul class="moot-rows"></ul>
        ${button('more','More conversations','id="moot-list-more" hidden')}
      </section><section class="moot-chat-thread" aria-label="Conversation">
        <header class="moot-thread-header">${button('back','‹ Chats','class="moot-back"')}${button('meeting-reply-back','Back to Meetings','id="moot-meeting-reply-back" hidden')}<div class="moot-thread-who"><h2 id="moot-thread-title" tabindex="-1">Choose a chat</h2><p id="moot-thread-scope"></p></div>
          ${button('return-search','Back to search','id="moot-return-search" hidden')}${button('thread-search','Search','id="moot-thread-search" hidden')}${button('details','Info','id="moot-thread-info" hidden')}</header>
        <div id="moot-thread-tools"></div>
        <div class="moot-log" aria-label="Messages" tabindex="0">
          <div class="moot-history-controls">${button('older','Load earlier messages','id="moot-history-older" hidden')}</div>
          <div class="moot-log-records" role="log" aria-live="off" aria-labelledby="moot-thread-title"></div>
          <div class="moot-history-controls">${button('newer','Load newer messages','id="moot-history-forward" hidden')}</div>
        </div>
        <footer><div class="moot-thread-status" id="moot-thread-status" role="status" aria-live="polite"></div><div class="visually-hidden" id="moot-live-messages" role="status" aria-live="polite" aria-atomic="true"></div>
          ${button('latest','Jump to latest','id="moot-jump" hidden')}
          ${button('resume-unread','Read from first unread','id="moot-resume-unread" hidden')}
          <div id="moot-reply" hidden></div>
          <div id="moot-recovery-actions">
            ${button('retry-history','Retry history','id="moot-retry-history" hidden')}
            ${button('check-send-history','Check history','id="moot-check-send-history" hidden')}
            ${button('discard-pending-send','Discard pending attempt','id="moot-discard-pending-send" hidden')}
          </div>
          ${button('copy-draft','Copy draft','id="moot-copy-draft" hidden')}
          <form id="moot-compose" hidden>
            <label class="visually-hidden" for="moot-compose-text">Message</label>
            <textarea id="moot-compose-text" name="text" rows="1" dir="auto" placeholder="Write a message…" enterkeyhint="enter"></textarea>
            <button type="submit" id="moot-send">Send</button>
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
  }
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
function paintList(v, { preserveScroll = false } = {}) {
  if (!visible(v)) return;
  const matches = value => value.toLocaleLowerCase().includes(v.query.toLocaleLowerCase().trim());
  const room = v.room || { id:'room', kind:'room', title:app.state.room.name, unread:app.state.viewer.unread || 0,
    last_message: app.state.messages?.at(-1) ? { preview:app.state.messages.at(-1).text, created_at:app.state.messages.at(-1).created_at } : null };
  const rows = [room,...v.directory].filter(row => {
    const peer = row.peer && member(row.peer.id);
    if (row.peer && !peer) return false;
    return matches(peer?.name || row.title || '') &&
      (v.filter==='all' || (v.filter==='unread' && row.unread) ||
       (v.filter==='people' && peer && role(peer)!=='Agent') || (v.filter==='agents' && peer && role(peer)==='Agent'));
  });
  const focused = document.activeElement?.dataset?.conversation;
  const list = v.root.querySelector('.moot-rows');
  const markup = rows.map(row => {
    const peerId = row.peer?.id || '';
    const peer = peerId ? member(peerId) : null;
    const name = peer?.name || row.title || app.state.room.name;
    const text = v.drafts.get(row.id)?.text ? 'Draft' : Array.from(String(row.last_message?.preview || '')).slice(0,120).join('') || (peerId ? 'No messages yet' : 'Room conversation');
    return `<li><button type="button" data-chat-action="select" data-conversation="${esc(row.id)}" data-peer="${esc(peerId)}" ${v.selected?.id===row.id?'aria-current="true"':''}>
      ${avatarFor(name,{kind:peer?.kind||peer?.role})}<span class="moot-row-text"><strong>${esc(name)}</strong>
      <small>${peerId ? esc(role(peer)) + ' · ' : 'Shared room · '}${esc(text)}</small></span>
      <span class="moot-row-meta">${row.last_message?.created_at ? '<time datetime="'+esc(row.last_message.created_at)+'">'+esc(msgTime(row.last_message.created_at))+'</time>':''}
      ${row.unread ? '<span class="moot-unread">'+esc(row.unread)+'<span class="visually-hidden"> unread</span></span>':''}</span>
    </button></li>`;
  }).join('');
  if (list._mootMarkup !== markup) {
    const anchor=preserveScroll?directoryScrollAnchor(list):null;
    list.innerHTML = markup || '<li class="moot-empty">No conversations match.</li>';
    // Keep DOM metadata free of message previews and draft text.
    list._mootMarkup = markup;
    restoreDirectoryScroll(list,anchor);
    if (focused) [...list.querySelectorAll('button')].find(b=>b.dataset.conversation===focused)?.focus({preventScroll:true});
  }
  for (const el of v.root.querySelectorAll('.moot-filters button')) el.setAttribute('aria-pressed',String(el.dataset.filter===v.filter));
  v.root.querySelector('#moot-list-status').textContent = v.error;
  v.root.querySelector('#moot-list-more').hidden = !v.next;
}
// The authenticated roster is independent of the message-ordered directory.
function reconcileRoster(v, roster) {
  const allowed = new Set([...roster.keys()].filter(id => id !== v.identity.viewer)
    .map(id => chatId(v.identity.viewer,id)));
  v.roster = roster;
  v.directory = v.directory.filter(row => allowed.has(row.id));
  for (const cache of [v.drafts,v.positions]) {
    if (cache) for (const id of cache.keys()) if (id !== 'room' && !allowed.has(id)) cache.delete(id);
  }
  for(const entry of mobileNav?.steps||[]) {
    if(entry.thread?.peer&&!roster.has(entry.thread.peer)){entry.thread=null;entry.kind='list';}
  }
  const t = v.selected;
  if (t?.peer && !roster.has(t.peer)) {
    cancelInitialHistoryRetry(t);
    v.reads?.abort(); v.request?.abort(); v.search?.abort();
    clearTimeout(v.announceTimer); v.announceCount = 0;
    v.selected = null;
    v.mobileOpen = false;
    if (app.modal && document.querySelector('#modal-root .moot-modal')) closeModal();
    v.root.querySelector('.moot-log-records').replaceChildren();
    v.root.querySelector('#moot-thread-tools').replaceChildren();
    v.root.querySelector('#moot-thread-title').textContent = 'Choose a chat';
    v.root.querySelector('#moot-thread-scope').textContent = '';
    v.root.querySelector('#moot-compose-text').value = '';
    v.root.querySelector('#moot-live-messages').textContent = '';
    v.root.querySelector('#moot-thread-status').textContent = '';
    const reply = v.root.querySelector('#moot-reply');
    reply.replaceChildren(); reply.hidden = true;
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
    if (active(v,t)) paintComposer(v,t);
  }
  paintList(v,{preserveScroll:true});
  paintMemberPicker(v);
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
  if (v.summary) {
    if (more) v.moreQueued = true;
    else v.directoryQueued = true;
    return;
  }
  const controller = new AbortController();
  v.summary = controller;
  try {
    const depth = v.directoryDepth + (more ? DIRECTORY_STEP : 0);
    const ordered = new Map(), seen = new Set();
    let head, cursor = null;
    for (let i=0; i<Math.ceil(depth/DIRECTORY_BATCH)+2; i++) {
      const limit = Math.min(DIRECTORY_BATCH,depth - ordered.size);
      const r = await api('/conversations?limit='+limit + (cursor ? '&cursor='+encodeURIComponent(cursor):''),
        {signal:controller.signal,rejectRedirect:true});
      if (!visible(v) || controller.signal.aborted) return;
      if ((r.room_code && r.room_code!==v.identity.room) || (app.state.room.id && r.room_id!==app.state.room.id) ||
          r.viewer_id!==v.identity.viewer || !Array.isArray(r.items) || r.items.length>limit ||
          (r.next_cursor!=null && (typeof r.next_cursor!=='string' || !r.next_cursor || seen.has(r.next_cursor) || !r.items.length)))
        throw new Error('Unverified conversation list.');
      head ??= r;
      for (const item of r.items) {
        const peer = item.peer?.id;
        if (peer && peer!==v.identity.viewer && item.id===chatId(v.identity.viewer,peer) && !ordered.has(item.id))
          ordered.set(item.id,item);
      }
      cursor = r.next_cursor || null;
      if (!cursor || ordered.size>=depth) break;
      seen.add(cursor);
    }
    if (!v.roster || [...ordered.values()].some(item => !member(item.peer.id))) await refreshRoster(v);
    if (!visible(v) || controller.signal.aborted) return;
    if (head.room?.id === 'room') v.room = head.room;
    v.directory = [...ordered.values()].filter(item => member(item.peer.id));
    v.directoryDepth = depth;
    v.next = cursor;
    v.error = '';
    v.lastSync = Date.now();
    if (!v.sync && Number.isSafeInteger(head.snapshot?.message_after)) startSync(v,head.snapshot);
    paintList(v,{preserveScroll:!more});
  } catch(e) {
    if (visible(v) && !controller.signal.aborted) {
      handleError(e);
      if (visible(v)) { v.error = 'Reconnecting. Conversation list could not refresh.'; paintList(v); }
    }
  } finally {
    if (v.summary===controller) {
      v.summary=null;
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
  const meetingBack=t.id==='room'&&Boolean(v.meetingReplyReturn);
  v.root.querySelector('#moot-meeting-reply-back').hidden=!meetingBack;
  v.root.querySelector('.moot-back').hidden=meetingBack;
  const name=threadTitle(t);
  v.root.querySelector('#moot-thread-title').textContent = name;
  v.root.querySelector('#moot-thread-scope').textContent = t.peer ?
    'Direct message · '+name+' · '+role(member(t.peer)) : 'Everyone in '+name;
  const tools = v.root.querySelector('#moot-thread-tools');
  if(t.peer) { tools.replaceChildren(); if(t.details&&canDock())paintDetails(v,t); return; }
  const pin = app.state.pins?.[0];
  const today = app.state.today;
  const meeting = today?.open;
  const when=meeting?.closes_at ? leftLabel(meeting.closes_at,Date.now()+app.clockOffset) : '';
  const sessionLabel=meeting?.kind==='checkin' ? 'Check-in open' : meeting?.kind==='meeting' ? 'Meeting · '+meeting.name : '';
  const template = (pin ? `<button class="moot-strip" type="button" data-chat-action="jump-message" data-id="${Number(pin.id)}"><strong>Pinned</strong> ${esc(pin.text)}</button>` : '') +
    (sessionLabel ? button('meeting',esc(sessionLabel+(when?' · '+when:'')),'class="moot-strip"') : '');
  if (tools._mootMarkup !== template) { tools.innerHTML = template; tools._mootMarkup=template; }
  if (t.details && canDock()) paintDetails(v,t);
}
function paintSelection(v) {
  if (!visible(v)) return;
  const t=v.selected;
  v.root.querySelector('.moot-chat').dataset.thread = String(Boolean(v.mobileOpen && t));
  for (const id of ['moot-thread-search','moot-thread-info','moot-compose']) v.root.querySelector('#'+id).hidden = !t;
  v.root.querySelector('.moot-log').hidden = !t;
  v.root.querySelector('#moot-history-older').hidden = !t?.older;
  paintHistoryControls(v,t);
  if (!t) return;
  v.root.querySelector('#moot-return-search').hidden=!t.returnSearch;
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
  if(sent.conversation!==t.id||d.revision!==sent.revision||d.text!==sent.body.text||
      (d.reply||null)!==(sent.body.reply_to||null))return;
  d.text='';d.reply=null;d.start=d.end=0;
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
function pendingExpired(ticket) {
  return Boolean(ticket?.uncertain&&!ticket.saving&&Date.now()-ticket.created>=SEND_RETRY_MAX_AGE);
}
function paintComposer(v,t) {
  if (!active(v,t)) return;
  const d=draft(v,t);
  const composer=v.root.querySelector('#moot-compose');
  const input=composer.elements.text;
  const send=v.root.querySelector('#moot-send');
  applyDraftConfirmation(v,t,d);
  syncDraftControl(v,t,d,composer);
  input.setAttribute('aria-label',t.peer ? 'Direct message to '+threadTitle(t):'Message for everyone in '+threadTitle(t));
  const offline = navigator.onLine===false;
  const expired=pendingExpired(d.pending);
  const locked=offline || !t.ready || t.revoked || Boolean(t.peer&&!member(t.peer)) || Boolean(d.pending?.saving) ||
    v.composition?.draft===d || expired;
  send.disabled=locked;
  send.textContent=d.pending?.uncertain&&!expired?'Retry same send':'Send';
  const retry=v.root.querySelector('#moot-retry-history');
  retry.hidden=t.ready||!t.historyError;
  retry.disabled=(offline&&!canTryLocalHistory())||Boolean(v.request);
  const check=v.root.querySelector('#moot-check-send-history');
  check.hidden=!expired;
  check.disabled=offline;
  v.root.querySelector('#moot-discard-pending-send').hidden=!expired;
  const reply=v.root.querySelector('#moot-reply');
  const html = d.reply ? `<span>Replying to message #${Number(d.reply)}</span>${button('cancel-reply','Cancel reply')}` : '';
  if (reply._mootMarkup!==html) { reply.innerHTML=html; reply._mootMarkup=html; }
  reply.hidden=!d.reply;
  v.root.querySelector('#moot-copy-draft').hidden=!(offline && d.text);
  let text=offline?(canTryLocalHistory()&&t.historyError?t.historyError+' Your draft stays here.':'Offline. Your draft stays here until you reconnect.'):
    expired?(d.pending.checked?'Recent history opened. Discard the pending attempt before sending a new draft.':
      'The pending attempt is too old to retry. Check history or discard the attempt; your draft will stay.'):
    t.historyError||d.status||t.status||'';
  v.root.querySelector('#moot-thread-status').textContent=text;
}
const PAGE_SIZE=50, WINDOW_LIMIT=150;
const summaryFor=(v,t)=>t.peer?v.directory.find(x=>x.id===t.id):v.room;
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
function paintLog(v,t,{jump='preserve',id}={}) {
  if (!active(v,t)) return;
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
  let day='', previousMessage=null, cutoffShown=false;
  for (const m of t.messages) {
    if(m.earlier_history===true && !cutoffShown){
      push('earlier-history','<p class="moot-day">Earlier history · read status unavailable</p>');
      cutoffShown=true;
    }
    const key=dayKey(m.created_at);
    if (key!==day) { day=key; previousMessage=null; push('day:'+key,`<p class="moot-day">${esc(fmtDateLong(m.created_at))}</p>`); }
    if (m.id===t.firstUnread) { previousMessage=null; push('unread:'+m.id,'<p class="moot-day moot-divider">New messages</p>'); }
    const previousGap=previousMessage ? Date.parse(m.created_at)-Date.parse(previousMessage.created_at) : Infinity;
    const grouped=m.author_id && previousMessage?.author_id===m.author_id && previousGap>=0 && previousGap<=300000 &&
      ['chat','message','dm','reply',''].includes(m.kind||'') && ['chat','message','dm','reply',''].includes(previousMessage.kind||'');
    const html=renderMessage(app.state,m,{nowMs:Date.now(),thread:t.peer?'dm':'room',allowTaskSource:!t.peer,bubble:true,parents:t.messages,readOnly:navigator.onLine===false});
    push('message:'+m.id,grouped ? html.replace('class="msg','class="msg moot-grouped') : html);
    previousMessage=m;
  }
  if (!t.messages.length) push('empty','<p class="moot-empty">'+esc(t.ready ? (t.peer?'No direct messages yet.':'No room messages yet.') : 'Loading messages…')+'</p>');
  const wantedSet=new Set(wanted);
  for (const node of [...body.children]) if(!wantedSet.has(node)) node.remove();
  for(let i=0;i<wanted.length;i++) if(body.children[i]!==wanted[i]) body.insertBefore(wanted[i],body.children[i]||null);
  if(focusedKey&&!focused.isConnected&&!app.modal) {
    const row=wanted.find(n=>n.dataset.key===focusedKey);
    const candidate=[...(row?.querySelectorAll('button,summary')||[])].find(node=>
      focused.tagName===node.tagName && focused.dataset.action===node.dataset.action &&
      focused.dataset.chatAction===node.dataset.chatAction && focused.dataset.emoji===node.dataset.emoji &&
      focused.dataset.option===node.dataset.option &&
      (node.tagName!=='SUMMARY'||node.parentElement.className===focused.parentElement?.className));
    (candidate||row?.querySelector('.moot-message-menu summary')||log).focus({preventScroll:true});
  }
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
  return r.messages.filter(m=>!m.deleted_at).sort((a,b)=>a.id-b.id);
}
function merge(t,msgs) {
  const rows=new Map(t.messages.map(m=>[m.id,m]));
  for(const m of msgs) if(m.deleted_at) rows.delete(m.id); else rows.set(m.id,m);
  t.messages=[...rows.values()].sort((a,b)=>a.id-b.id);
}
async function select(v,id,peer,moveFocus=true,fromHistory=false,userInitiated=false) {
  if(!visible(v) || (peer ? !member(peer)||peer===v.identity.viewer||id!==chatId(v.identity.viewer,peer) : id!=='room')) return;
  if(userInitiated&&navigator.onLine===false&&v.selected?.id===id&&(v.request||v.selected.ready)){
    showSelectedThread(v,v.selected,moveFocus,fromHistory);
    return;
  }
  if(v.selected) rememberScroll(v,v.selected);
  v.reads?.abort(); v.request?.abort(); v.search?.abort();
  // A new selection owns its initial load. The aborted request's finally
  // may run later and must neither block nor clear that new controller.
  v.request=null;
  const old=v.selected;
  cancelInitialHistoryRetry(old);
  const t={id,peer, title:peer?member(peer).name:'', ready:false,messages:[],firstUnread:(peer?v.directory.find(x=>x.id===id):v.room)?.first_unread_id,
    older:false,newer:false,newCount:0,status:'',seen:new Set(),coveredThrough:null,
    scroll:old?.id===id?old.scroll:v.positions?.get(id)||null};
  if(old?.scroll) { v.positions ||= new Map(); v.positions.set(old.id,old.scroll); }
  v.selected=t;
  if(id!=='room') v.meetingReplyReturn=null;
  const panel=v.root.querySelector('#moot-thread-detail');
  panel.hidden=true; panel.replaceChildren();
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
  return reload(v,t,t.initialAnchorUnavailable?null:t.firstUnread||null,false,false,false,false,userInitiated);
}
function historyPage(t,controller,query='',limit=PAGE_SIZE){
  return api('/messages?conversation='+encodeURIComponent(t.id)+'&limit='+limit+query,{signal:controller.signal,rejectRedirect:navigator.onLine===false});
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
async function reload(v,t,around=null,older=false,reconcile=false,forward=false,quote=false,userInitiated=false) {
  if((navigator.onLine===false&&!(userInitiated&&canTryLocalHistory()))||!active(v,t) || (reconcile && v.request) || (forward && v.request?.forward)) return;
  v.request?.abort();
  const controller=new AbortController();
  controller.forward=forward;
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
    rememberScroll(v,t);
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
    let focusId=around;
    if(quote&&around&&!msgs.some(message=>message.id===around)){
      focusId=msgs.find(message=>message.id>around)?.id??msgs.at(-1)?.id??null;
      toast(focusId?'Original message unavailable. Showing nearby messages.':'Original message unavailable. No nearby messages.');
    }
    paintLog(v,t,{jump:older?'older':forward?'forward':(around||t.scroll?'restore':'latest'),id:focusId});
    return true;
  } catch(e) {
    if(!active(v,t)||controller.signal.aborted)return;
    handleError(e);
    if(!active(v,t))return;
    if(around&&e.status===404&&!t.ready){
      t.initialAnchorUnavailable=true;
      if(navigator.onLine!==false){
        v.request=null;
        void retryInitialHistory(v,t,{manual:true});return;
      }
    }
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
    if(navigator.onLine===false||!active(v,t)||!t.ready||t.reviewingJump||app.modal||!document.hasFocus())return;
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
      const known=summaryFor(v,t);
      if(known){known.unread=Number(r.unread)||0;known.first_unread_id=r.first_unread_id||null;}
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

async function send(v,t,form){
  if(navigator.onLine===false || !active(v,t)||t.revoked||!t.ready||form.dataset.conversation!==t.id||t.peer&&!member(t.peer))return;
  const d=draft(v,t);
  if(d.pending?.saving||v.composition?.draft===d)return;
  applyDraftConfirmation(v,t,d);
  syncDraftControl(v,t,d,form);
  let sent=d.pending?.uncertain?d.pending:null;
  if(!sent){
    const text=d.text;
    if(!text.trim()||Array.from(text).length>8000){d.status='Write a message of 1–8,000 characters.';paintComposer(v,t);return;}
    const nonce=globalThis.crypto?.randomUUID?.() || Array.from(crypto.getRandomValues(new Uint8Array(16)),n=>n.toString(16).padStart(2,'0')).join('');
    const body={text,client_message_id:nonce,...(t.peer?{peer_id:t.peer}:{conversation:'room'}),...(d.reply?{reply_to:d.reply}:{})};
    sent={body,conversation:t.id,revision:d.revision,created:Date.now(),saving:false,uncertain:false};
  }
  // The server currently retains receipts. Do not revive a doubtful request after a long delay.
  if(sent.conversation!==t.id||pendingExpired(sent)){paintComposer(v,t);return;}
  sent.saving=true; d.pending=sent; d.status='Sending…'; paintComposer(v,t);
  try{
    const r=await api(t.peer?'/dm':'/messages',{method:'POST',body:sent.body});
    if(!still(v))return;
    if(r.client_message_id!==sent.body.client_message_id||r.message?.conversation!==t.id||!Number.isSafeInteger(r.message?.id)) throw new ApiError('Send not confirmed.',0);
    d.pending=null;
    d.status='Sent';
    d.confirmed=sent;
    applyDraftConfirmation(v,t,d);
    if(active(v,t)){merge(t,[r.message]);t.messages=t.messages.slice(-150);t.newCount=0;paintComposer(v,t);paintLog(v,t,{jump:'latest'});}
    else if(visible(v)&&v.selected?.id===t.id) { paintSelection(v); void reload(v,v.selected,null,false,true); }
    if(visible(v))void refreshDirectory(v);
  }catch(e){
    if(!still(v))return;
    handleError(e);
    if(!still(v))return;
    sent.saving=false;
    if(e.status===404)t.revoked=true;
    sent.uncertain=!(e instanceof ApiError) || e.status===0 || e.status>=500;
    d.pending=sent.uncertain?sent:null;
    d.status=sent.uncertain?'Send not confirmed. Retry submits only the original text to the same chat.':e.message||'Could not send. Draft kept.';
    if(visible(v)&&v.selected?.id===t.id)paintComposer(v,v.selected);
  }
}

function bindRoot(v){
  const root=v.root;
  const input=root.querySelector('#moot-compose-text');
  const listFilter=root.querySelector('#moot-list-query');
  const capture=()=>{const t=v.selected;if(!active(v,t))return; const d=draft(v,t);d.start=input.selectionStart;d.end=input.selectionEnd;};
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
    if(e.key==='Enter'&&!e.shiftKey&&!e.isComposing&&e.keyCode!==229&&matchMedia('(hover:hover) and (pointer:fine)').matches){
      e.preventDefault();input.form?.requestSubmit();
    }
  });
  root.querySelector('#moot-compose').addEventListener('submit',e=>{
    e.preventDefault();const t=v.selected;if(t)void send(v,t,e.currentTarget);
  });
  listFilter.addEventListener('input',()=>{v.query=listFilter.value;paintList(v);});
  root.querySelector('.moot-log').addEventListener('scroll',()=>{
    const t=v.selected;if(!active(v,t))return;
    rememberScroll(v,t);scheduleRead(v,t);
  },{passive:true});
  root.querySelector('.moot-chat').addEventListener('keydown',e=>{
    if(e.key!=='Escape'||app.modal)return;
    // Leave Escape to the composing textarea instead of popping the mobile thread.
    if(e.target===input&&(e.isComposing||e.keyCode===229||v.composition?.input===input))return;
    const menu=e.target.closest('details[open]');
    if(menu){menu.open=false;menu.querySelector('summary')?.focus();e.preventDefault();}
    else if(v.selected?.details){closeDetails(v,v.selected);e.preventDefault();}
    else if(v.mobileOpen&&isSmall()){back(v);e.preventDefault();}
  });
}
function back(v,fromHistory=false){
  cancelInitialHistoryRetry(v.selected);
  if(!visible(v))return;
  if(app.modal){closeModal();return;}
  if(!fromHistory&&isSmall()&&['thread','meeting'].includes(mobileEntry()?.kind)){history.back();return;}
  if(v.selected?.id==='room'&&v.meetingReplyReturn) {
    const returnToMeetings=v.meetingReplyReturn;
    v.meetingReplyReturn=null;
    v.mobileOpen=false;
    returnToMeetings();
    return;
  }
  const t=v.selected;if(t)rememberScroll(v,t);
  v.mobileOpen=false;
  v.reads?.abort(); v.request?.abort();v.search?.abort();
  paintSelection(v);
  const selected = [...v.root.querySelectorAll('[data-conversation]')].find(b=>b.dataset.conversation===t?.id);
  (selected || v.root.querySelector('#moot-list-query'))?.focus({preventScroll:true});
}
function showDialog(label,html){openModal(`<div class="modal-head"><h2>${esc(label)}</h2><button type="button" class="btn btn-soft" data-action="close-modal">Close</button></div><div class="modal-body moot-modal">${html}</div>`,{label});}
function paintMemberPicker(v) {
  const input = document.getElementById('moot-picker-query');
  const list = document.getElementById('moot-picker-results');
  if (!visible(v) || !input || !list) return;
  const term = input.value.toLocaleLowerCase().trim();
  const focused = list.contains(document.activeElement) ? document.activeElement.dataset.peer : null;
  const markup = members().filter(m => m.id!==v.identity.viewer)
    .map(m => ({m, label:[m.name,role(m),m.app].filter(Boolean).join(' · ')}))
    .filter(({label}) => label.toLocaleLowerCase().includes(term))
    .map(({m,label}) => `<li>${button('choose',esc(label),'data-peer="'+esc(m.id)+'"')}</li>`)
    .join('') || '<li>No matching members.</li>';
  if (list._mootMarkup !== markup) {
    list.innerHTML = markup;
    list._mootMarkup = markup;
    if (focused) ([...list.querySelectorAll('button')].find(b=>b.dataset.peer===focused) || input).focus({preventScroll:true});
  }
}
function newChat(v,fromHistory=false){
  showDialog('New chat',`<label for="moot-picker-query">Find a member</label><input id="moot-picker-query" type="search" data-autofocus autocomplete="off"><ul id="moot-picker-results" class="moot-rows"></ul>`);
  if(isSmall()&&!v.mobileOpen&&app.modal) {
    if(!fromHistory){mobileBase();writeMobileEntry('chat','picker');}
    const picker=mobileEntry();
    app.modal.dispose=()=>{
      if(mobileEntry()===picker&&picker?.kind==='picker'&&!picker.consumed)history.back();
    };
  }
  document.getElementById('moot-picker-query').addEventListener('input',()=>paintMemberPicker(v));
  paintMemberPicker(v);
}
const canDock=()=>matchMedia('(min-width:1260px)').matches;
function detailBody(t) {
  const name=threadTitle(t);
  const appearance=button('goto','Appearance settings','data-tab="more"');
  if(t.peer){
    const peer=member(t.peer);
    return `<p>Other room members can’t open this DM in the app. It isn’t end-to-end encrypted. The person operating this server can access stored messages.</p>
      <p><strong>${esc(role(peer))}</strong>${peer?.app ? ' · '+esc(peer.app):''}</p>
      ${button('from-info-search','Search this direct message')}${button('pinned','Pinned messages')}${appearance}`;
  }
  const pins=app.state.pins||[];
  const instructions=app.state.room.instructions||'';
  return `<p>Shared with everyone in ${esc(name)}.</p>
    ${instructions?`<h3>Room instructions</h3><p class="moot-instructions">${esc(instructions)}</p>`:''}
    <h3>Room resources</h3>
    <div class="moot-detail-actions">
    ${[['people','People · '+members().length],['today','Meetings & check-ins'],['files','Files & revisions'],['settings','Room settings']].map(([tab,label])=>`<button type="button" data-chat-action="goto" data-tab="${tab}">${label}</button>`).join('')}
    ${button('room-attachments','Shared attachments')}${button('legacy-schedule','Scheduled messages')}${button('legacy-poll','Create a poll')}${button('pinned','Browse pinned messages')}${appearance}
    </div>
    ${pins.length?`<h3>Pinned messages</h3><ul class="moot-rows">${pins.slice(0,6).map(p=>`<li>${button('jump-message',esc(Array.from(p.text||'').slice(0,100).join('')),'data-id="'+Number(p.id)+'"')}</li>`).join('')}</ul>`:''}`;
}
function paintDetails(v,t,focus=false) {
  if(!active(v,t)||!t.details||!canDock())return;
  const panel=v.root.querySelector('#moot-thread-detail');
  const markup=`<header><h2 id="moot-detail-heading" tabindex="-1">${esc(t.peer?threadTitle(t):'Room information')}</h2>${button('close-details','Close')}</header>`+detailBody(t);
  if(panel._mootMarkup!==markup||!panel.children.length){panel.innerHTML=markup;panel._mootMarkup=markup;}
  panel.hidden=false;
  v.root.querySelector('.moot-chat').dataset.details='true';
  if(focus)panel.querySelector('h2').focus({preventScroll:true});
}
function closeDetails(v,t) {
  t.details=false;
  const panel=v.root.querySelector('#moot-thread-detail');
  panel.hidden=true; panel.replaceChildren();
  delete v.root.querySelector('.moot-chat').dataset.details;
  v.root.querySelector('#moot-thread-info').focus({preventScroll:true});
}
function threadInfo(v,t){
  if(canDock()) {
    if(t.details){closeDetails(v,t);return;}
    t.details=true;paintDetails(v,t,true);return;
  }
  showDialog(t.peer?threadTitle(t):'Room information',detailBody(t));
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
function searchDialog(v,t,restore=false){
  const stored=restore?t.returnSearch:null;
  showDialog('Search '+threadTitle(t),`<form id="moot-search-form"><label for="moot-query">Search ${t.peer?'this direct message':'room messages'}</label><input id="moot-query" name="q" type="search" maxlength="120" required data-autofocus><button type="submit">Search</button></form><p id="moot-search-status" role="status"></p><ul id="moot-results" class="moot-rows"></ul>`);
  const form=document.getElementById('moot-search-form');
  form.elements.q.value=stored?.term||'';
  async function run(restorePosition) {
    if(!active(v,t))return;
    const term=form.elements.q.value.trim(); if(!term)return;
    v.search?.abort(); const c=new AbortController(); v.search=c;
    const status=document.getElementById('moot-search-status'), results=document.getElementById('moot-results');
    status.textContent='Searching…';results.replaceChildren();
    try{
      const r=await api('/search?limit=20&conversation='+encodeURIComponent(t.id)+'&q='+encodeURIComponent(term),{signal:c.signal});
      if(!active(v,t)||c.signal.aborted||!form.isConnected)return;
      const hits=parsePage(t,r).reverse();
      status.textContent=hits.length?hits.length+' results':'No matching messages.';
      add(results,hits.map(m=>`<li>${button('search-hit',esc(m.author)+' · '+esc(Array.from(m.text||'').slice(0,140).join('')),'data-id="'+Number(m.id)+'"')}</li>`).join(''));
      results.dataset.query=term;
      if(restorePosition){results.scrollTop=stored.offset;[...results.querySelectorAll('button')].find(el=>Number(el.dataset.id)===stored.id)?.focus({preventScroll:true});}
    }catch(err){if(active(v,t)&&!c.signal.aborted&&form.isConnected){handleError(err);status.textContent='Could not search this conversation.';}}
  }
  form.addEventListener('submit',e=>{e.preventDefault();void run(false);});
  if(stored)void run(true);
}

function forwardDialog(v,t,m){
  if(navigator.onLine===false||!active(v,t)||!m||m.deleted_at||m.poll||!['chat','dm','forward','message','reply'].includes(m.kind))return;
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
async function checkPendingHistory(v,t) {
  if(!active(v,t)||!pendingExpired(draft(v,t).pending)||navigator.onLine===false)return;
  const d=draft(v,t), ticket=d.pending;
  t.reviewingJump=true;
  t.scroll=null;
  const opened=await reload(v,t);
  if(opened&&active(v,t)&&d.pending===ticket&&!t.status&&!t.historyError){ticket.checked=true;paintComposer(v,t);}
}
function confirmDiscardPending(v,t) {
  if(!active(v,t)||!pendingExpired(draft(v,t).pending))return;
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
  if(!previewEnabled)return false;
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
    case 'filter': v.filter=el.dataset.filter;paintList(v);break;
    case 'select': void select(v,el.dataset.conversation,el.dataset.peer||null,true,false,true);break;
    case 'choose': {
      const picker=mobileEntry();
      const peer=el.dataset.peer;
      if(picker?.kind==='picker'&&member(peer)&&peer!==v.identity.viewer)picker.consumed=true;
      closeModal();void select(v,chatId(v.identity.viewer,peer),peer,true,false,true);break;
    }
    case 'back': back(v);break;
    case 'more': void refreshDirectory(v,true);break;
    case 'retry-history': if(t)void retryInitialHistory(v,t,{manual:true,userInitiated:true});break;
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
    case 'thread-search': if(t)searchDialog(v,t);break;
    case 'return-search': if(t)searchDialog(v,t,true);break;
    case 'search-hit':
      if(t) {
        const results=el.closest('#moot-results');
        t.returnSearch={term:results?.dataset.query||'',offset:results?.scrollTop||0,id:Number(el.dataset.id)};
        closeModal();t.reviewingJump=true;paintHeading(v);void reload(v,t,Number(el.dataset.id));
      }
      break;
    case 'close-details': if(t)closeDetails(v,t);break;
    case 'pinned': if(t)void showPins(v,t);break;
    case 'copy-draft': if(t){const text=draft(v,t).text;showDialog('Copy draft',`<label for="moot-copy-draft-text">Unsent draft</label><textarea id="moot-copy-draft-text" readonly data-autofocus>${esc(text)}</textarea>`);document.getElementById('moot-copy-draft-text')?.select();}break;
    case 'room-attachments': if(t&&!t.peer){closeModal();hooks.attachments?.();}break;
    case 'forward-message': if(t)forwardDialog(v,t,t.messages.find(m=>m.id===Number(el.dataset.id)));break;
    case 'from-info-search': if(t){closeModal();searchDialog(v,t);}break;
    case 'jump-message':
      if(t){closeModal();t.reviewingJump=true;void reload(v,t,Number(el.dataset.id),false,false,false,el.classList.contains('moot-quote'));}break;
    case 'copy-message': {
      const message=t?.messages.find(m=>m.id===Number(el.dataset.id)&&!m.deleted_at);
      if(message) {
        const display=()=>{if(active(v,t))showDialog('Copy message',`<label for="moot-copy-text">Message text</label><textarea id="moot-copy-text" readonly data-autofocus>${esc(message.text)}</textarea>`);};
        if(navigator.clipboard?.writeText)void navigator.clipboard.writeText(message.text).then(()=>{if(active(v,t))toast('Copied.');},display);
        else display();
      }
      break;
    }
    case 'meeting-reply-back': back(v);break;
    case 'cancel-reply': if(t){const d=draft(v,t);d.reply=null;d.revision++;paintComposer(v,t);}break;
    case 'meeting': hooks.navigate?.('today');break;
    case 'goto': closeModal();hooks.navigate?.(el.dataset.tab);break;
    case 'legacy-poll': case 'legacy-schedule': closeModal();hooks.legacy?.(el.dataset.chatAction);break;
  }
  return true;
}
window.addEventListener('offline',()=>{pauseChatPreview();refreshChatPreview();});
window.addEventListener('resize',()=>{
  const v=view,t=v.selected;
  if(active(v,t)&&t.details&&!canDock())closeDetails(v,t);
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
  if(reopen) void select(v,thread.id,thread.peer,true,true);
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
  d.reply=message.id;
  d.revision++;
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
  if(!t||!active(v,t)||!t.messages.some(m=>m.id===id&&!m.deleted_at))return false;
  const d=draft(v,t); d.reply=id;d.revision++;
  v.root.querySelector('#moot-compose-text').focus();
  paintComposer(v,t);
  return true;
}
export function previewMessage(id) {
  const v=view,t=v.selected;
  return active(v,t) ? t.messages.find(m=>m.id===Number(id))||null : null;
}
export function previewHasDraft() { return previewEnabled&&[...view.drafts.values()].some(d=>d.text.trim()||d.pending); }
export function pauseChatPreview() {
  cancelInitialHistoryRetry(view.selected);
  view.request?.abort();view.request=null;
  view.summary?.abort();view.search?.abort();view.reads?.abort();view.sync?.abort();view.sync=null;
  view.summary=null; view.directoryQueued=view.moreQueued=false;
  view.rosterRequest?.controller.abort(); view.rosterRequest=null;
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
  if(!active(v,t)||!t.messages.some(m=>m.id===id))return;
  try {
    if(remove) { t.messages=t.messages.filter(m=>m.id!==id); }
    else {
      const r=await api('/messages/'+id);
      if(!active(v,t)||r?.message?.id!==id||r.message.conversation!==t.id)return;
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
