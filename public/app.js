// OpenMoot browser client entry point: boot, rendering, delegated events, timers.

import {
  app, api, ApiError, toast, openModal, closeModal,
  applyDemoViewer, savedViewerId, savedConnection, saveConnection, saveViewerId, keepModalFocus,
  CHAT_THEME_KEY, CHAT_THEME_MODES, CHAT_THEME_ACCENTS, readChatTheme, saveChatTheme,
} from './js/store.js';
import * as ui from './js/ui.js';
import * as core from './js/views-core.js';
import * as pages from './js/views-pages.js';
import * as modals from './js/views-modals.js';
import * as meetingClips from './js/meeting-clips.js';
import * as roomPackages from './js/room-packages.js';
import * as chatPreview from './js/chat-preview.js';
const { previewEnabled, resetChatPreview } = chatPreview;
let chatTheme = previewEnabled ? readChatTheme() : null;
let legacyChat = '';
let meetingReplyAttempt = 0;
const classicDmDrafts = new Map(), classicRevisions = new Map();
const classicPending = new Map(), classicStatus = new Map();
let classicPosting = null;
const classicIme = new WeakMap();
const blankClassicRoom = () => ({text:'',replyTo:null,poll:false,pollQ:'',pollOpts:['',''],project:''});
function classicHasDraft() {
  const c=app.composer;
  return Boolean(c?.text?.trim()||c?.replyTo||c?.project?.trim()||c?.pollQ?.trim()||
    c?.pollOpts?.some(x=>x.trim())||app.dmText?.trim()||
    [...classicDmDrafts.values()].some(x=>x.trim())||classicPending.size);
}
function touchClassic(key='room') { classicRevisions.set(key,(classicRevisions.get(key)||0)+1); }

chatPreview.configureChatPreview({ authLost: handleAuthLost, navigate: chooseRoomTab, historyNavigate: tab => {
  const draft=fileDraftForRefresh();
  if (app.modal || !validTab(tab) || (tab!=='files' && draft &&
      (draft.elements.namedItem('name')?.value || draft.elements.namedItem('text')?.value))) return false;
  switchTab(tab,'restore');
  return app.tab===tab;
}, historyPreview: () => !legacyChat, attachments: openAttachments, refreshInbox: () => {
  const scope = inboxScope();
  if (scope) return requestInbox(scope).then(() => paintRestoredInbox(scope));
}, refreshMeeting: async () => {
  if (!app.state) return;
  try { await refreshState(); if (app.tab==='chat'&&!legacyChat) renderAll(); }
  catch (error) { if(confirmedAuthLoss(error))handleAuthLost(error); }
}, legacy: action => {
  if (app.tab !== 'chat') return;
  chatPreview.pauseChatPreview();
  legacyChat = action;
  app.chat.mode = 'room';
  renderAll();
  if (action === 'legacy-poll') document.querySelector('[data-action="toggle-poll"]')?.click();
  else document.querySelector('[aria-label="Scheduled messages"]')?.scrollIntoView({block:'start'});
} });

window.__openmoot = app;

const $ = (sel) => document.querySelector(sel);

const els = {
  app: $('#app'),
  topbarRoom: $('#topbar-room'),
  topbarViewer: $('#topbar-viewer'),
  timetable: $('#timetable'),
  rail: $('#rail'),
  main: $('#main'),
  context: $('#context'),
  tabbar: $('#tabbar'),
  modalRoot: $('#modal-root'),
  clockDate: $('#clock-date'),
  clockTime: $('#clock-time'),
};

function nowMs() {
  return Date.now() + app.clockOffset;
}

// ------------------------------------------------------------------ boot

async function boot() {
  bindEvents();
  // Discovery is optional: the existing private form works even while the
  // server's initial mode request has not settled.
  const loading = Array.from(els.main.childNodes);
  const title = document.title;
  const epoch = app.epoch;
  renderConnectScreen();
  let form = els.main.querySelector('form[data-form="connect"]');
  let invitation = els.main.querySelector('[data-action="use-guest-invitation"]');
  const listeners = new AbortController();
  let claimed = false;
  const retire = () => {
    listeners.abort();
    form = null;
    invitation = null;
  };
  const manual = target => target && (form?.contains(target) || invitation?.contains(target));
  const claim = ({ target }) => {
    if (!manual(target)) return;
    claimed = true;
    retire();
  };
  for (const type of ['focusin', 'pointerdown', 'input', 'change', 'submit', 'click']) {
    els.main.addEventListener(type, claim, { capture: true, signal: listeners.signal });
  }
  const stillAutomatic = () => !claimed && app.epoch === epoch && !app.state &&
    !app.busy && !app.modal && form?.isConnected && !manual(document.activeElement) &&
    Array.from(form.querySelectorAll('input')).every(input => input.type === 'checkbox'
      ? input.checked === input.defaultChecked : input.value === input.defaultValue);

  try {
    let bootData = null;
    try {
      const res = await fetch('/api/v1/bootstrap', { cache: 'no-store' });
      if (res.ok) bootData = await res.json();
      else if (res.status === 404) void discardPrivateDiscoveryBody(res).catch(() => {});
    } catch { /* server unreachable */ }
    if (!stillAutomatic()) return;

    if (bootData?.demo === true && typeof bootData.room?.code === 'string' && bootData.room.code &&
        Array.isArray(bootData.members) && bootData.members.length &&
        bootData.members.every(member => typeof member?.id === 'string' && typeof member.api_key === 'string')) {
      // Only a pristine form may hand over to explicit demo mode. Retire
      // the form before the asynchronous room read can publish demo state.
      els.main.replaceChildren(...loading);
      els.app.dataset.state = 'loading';
      document.title = title;
      retire();
      app.boot = bootData;
      app.demo = true;
      const saved = savedViewerId(bootData.room.code);
      const pick = bootData.members.some((m) => m.id === saved) ? saved : bootData.default_member_id;
      applyDemoViewer(pick);
      try {
        await refreshState({initialDemo:true});
        if (app.epoch !== epoch) return;
        if (previewEnabled) app.tab = 'chat';
        renderAll();
        startTimers();
        markRead();
      } catch (err) {
        if (app.epoch !== epoch) return;
        toast(err.message || 'Could not open the demo room.', 'error');
        renderConnectScreen();
      }
      return;
    }

    app.boot = null;
    app.demo = false;
    if (savedConnection()) await verifySavedConnection(stillAutomatic);
    // Without a saved connection the provisional form is already correct.
  } finally {
    retire();
  }
}

// Release the short private-mode reply on the original connection without
// waiting for it, parsing it, or giving it any say in session state.
async function discardPrivateDiscoveryBody(response) {
  if (response.redirected || response.url !== window.location.origin + '/api/v1/bootstrap' || !response.body) return;
  const length = response.headers.get('content-length');
  const encoding = response.headers.get('content-encoding');
  const type = response.headers.get('content-type');
  if (!/^[1-9][0-9]{0,3}$/.test(length ?? '') || Number(length) > 1024 ||
      (encoding && encoding.toLowerCase() !== 'identity') || !/^application\/json(?:\s*;|$)/i.test(type ?? '')) return;
  const reader = response.body.getReader();
  const timeout = setTimeout(() => { void reader.cancel().catch(() => {}); }, 2000);
  try {
    let remaining = Number(length);
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return;
      remaining -= value.byteLength;
      if (remaining < 0) {
        await reader.cancel();
        return;
      }
    }
  } finally {
    clearTimeout(timeout);
    reader.releaseLock();
  }
}

let savedRecovery = false;
let savedAttempt = null;

function savedRoomStateMatches(state, room) {
  const viewer = state?.viewer;
  return state?.room?.code === room &&
    state.connection?.room_code === room &&
    typeof state.room.name === 'string' &&
    typeof viewer?.id === 'string' && viewer.id.length > 0 &&
    typeof viewer.name === 'string' && ['owner', 'agent', 'guest'].includes(viewer.role) &&
    state.room.viewer?.id === viewer.id &&
    Array.isArray(state.room.members) && state.room.members.some((m) => m.id === viewer.id) &&
    Number.isFinite(Date.parse(state.server_time));
}

async function verifySavedConnection(stillAutomatic = () => true) {
  if (!stillAutomatic() || savedAttempt || app.state) return;
  const conn = savedConnection();
  if (!conn) {
    savedRecovery = false;
    renderConnectScreen();
    return;
  }
  const attempt = {};
  const sameSavedPair = () => {
    const current = savedConnection();
    return current?.room === conn.room && current.key === conn.key;
  };
  const isCurrent = () => stillAutomatic() && savedAttempt === attempt && !app.state && sameSavedPair();
  savedAttempt = attempt;
  if (savedRecovery) {
    renderConnectScreen();
    document.getElementById('saved-connection-title')?.focus({ preventScroll: true });
  }
  const opts = { room: conn.room, key: conn.key };
  try {
    const state = await api('/state', opts);
    if (!isCurrent()) return;
    if (!savedRoomStateMatches(state, conn.room)) throw new Error('Unverified room state.');
    state.inbox = await api('/inbox', opts).catch(() => null);
    if (!isCurrent()) return;

    savedRecovery = false;
    app.roomKey = { room: conn.room, key: conn.key };
    app.viewerKey = conn.key;
    app.state = state;
    if (previewEnabled) app.tab = 'chat';
    app.clockOffset = new Date(state.server_time).getTime() - Date.now();
    app.connectError = '';
    renderAll();
    startTimers();
    markRead();
  } catch (error) {
    if (!isCurrent()) return;
    if (error instanceof ApiError && error.status === 401 &&
        ['That API key is not valid.', 'That API key belongs to a different room.'].includes(error.jsonError)) {
      saveConnection(null);
      savedRecovery = false;
      app.connectRoom = conn.room;
      app.connectError = 'This saved key no longer works for that room. Enter your room code and key again.';
    } else {
      savedRecovery = true;
    }
  } finally {
    if (savedAttempt === attempt) {
      savedAttempt = null;
      if (!app.state && stillAutomatic()) {
        if (!sameSavedPair()) savedRecovery = false;
        renderConnectScreen();
      }
    }
  }
}

// A verified private connection gets one operational Inbox request at a time.
let inboxConnection = null;
let inboxRequestSerial = 0;

function activeInboxConnection(scope) {
  return scope && scope === inboxConnection && !app.demo &&
    app.viewerKey === scope.key && app.state?.room?.code === scope.room && app.state?.viewer?.id === scope.viewer;
}

function inboxScope() {
  if (app.demo || !app.state?.viewer?.id || !app.state?.room?.code || !app.viewerKey) return null;
  if (!activeInboxConnection(inboxConnection)) {
    inboxConnection = { key: app.viewerKey, room: app.state.room.code, viewer: app.state.viewer.id,
      inbox: app.state.inbox ?? null, minimumStart: 0, pending: null };
  }
  return inboxConnection;
}

function requestInbox(scope, freshSince = 0) {
  if (!activeInboxConnection(scope)) return Promise.resolve();
  scope.minimumStart = Math.max(scope.minimumStart, freshSince);
  if (scope.pending) return scope.pending;
  scope.pending = (async () => {
    while (activeInboxConnection(scope)) {
      const started = ++inboxRequestSerial;
      try {
        const value = await api('/inbox', { room: scope.room, key: scope.key });
        if (!activeInboxConnection(scope)) return;
        if (started < scope.minimumStart) continue;
        if (Array.isArray(value?.items) && value.items.every((i) =>
          i && (i.recipient_id === scope.viewer || i.sender_id === scope.viewer)) &&
          Number.isSafeInteger(value.open_received_total) && value.open_received_total >= 0) {
          scope.inbox = value;
          app.state.inbox = value;
        }
      } catch (err) {
        if (!activeInboxConnection(scope)) return;
        if (started < scope.minimumStart) continue;
        if (err instanceof ApiError && err.status === 401 &&
          ['That API key is not valid.', 'That API key belongs to a different room.'].includes(err.jsonError)) {
          handleAuthLost(err);
          return;
        }
        // A transient or unattributed failure never replaces the last good Inbox.
      }
      return;
    }
  })().finally(() => { scope.pending = null; });
  return scope.pending;
}

function paintRestoredInbox(scope) {
  if (!activeInboxConnection(scope) || document.hidden || !scope.inbox) return;
  paintAvailableInbox();
}

function paintAvailableInbox() {
  const count = core.navCounts(app.state).inbox;
  for (const [nav, cls] of [[els.rail, 'nav-count'], [els.tabbar, 'tab-badge']]) {
    const button = nav.querySelector('[data-action="tab"][data-tab="inbox"]');
    if (!button) continue;
    let badge = button.querySelector(`.${cls}`);
    if (!count) { badge?.remove(); continue; }
    if (!badge) { badge = document.createElement('span'); button.append(badge); }
    badge.className = cls + (cls === 'nav-count' && count.hot ? ' is-hot' : '');
    if (cls === 'nav-count') badge.setAttribute('aria-label', count.label);
    badge.textContent = String(count.n);
  }
  if (app.tab !== 'inbox') return;
  const status = document.getElementById('inbox-status');
  if (status) status.hidden = true;
  for (const [id, incoming] of [['inbox-received-rows', true], ['inbox-sent-rows', false]]) {
    const rows = document.getElementById(id);
    // Do not disrupt a focused action within the list (draft controls are outside).
    if (!rows || rows.contains(document.activeElement)) continue;
    rows.innerHTML = pages.renderInboxRows(app.state, nowMs(), incoming);
  }
}

async function refreshState({ inboxAfterWrite = false, initialDemo = false } = {}) {
  const key = app.viewerKey;
  const room = app.roomKey?.room || app.boot?.room?.code || app.state?.room?.code;
  const opts = { key, room };
  const scope = inboxScope();
  const epoch = app.epoch;
  const current = () => app.epoch === epoch && (scope ? activeInboxConnection(scope) : app.viewerKey === key);
  const demo = initialDemo && app.demo && !app.state ? app.boot : null;
  const viewer = app.viewerId;
  const demoCurrent = () => current() && app.demo && app.boot===demo &&
    app.viewerId===viewer && (app.roomKey?.room || app.boot?.room?.code)===room;
  let data, inbox, demoInbox;
  try {
    if (demo) {
      // The room state gates the first demo paint; optional Inbox does not.
      const state = api('/state', opts);
      demoInbox = api('/inbox', opts).catch(() => null);
      data = await state;
      if (!demoCurrent() || app.state) return app.state;
      if (data?.room?.code!==room || data?.viewer?.id!==viewer) {
        throw new Error('Demo room or viewer did not match.');
      }
      data.demoInboxStatus = 'loading';
    } else {
      [data, inbox] = await Promise.all([
        api('/state', opts),
        scope ? requestInbox(scope, inboxAfterWrite ? inboxRequestSerial + 1 : 0) : api('/inbox', opts).catch(() => null),
      ]);
    }
  } catch (err) {
    if (!(demo ? demoCurrent() : current())) return app.state;
    throw err;
  }
  if (!current()) return app.state;
  data.inbox = demo ? null : scope ? scope.inbox : inbox;
  app.state = data;
  app.clockOffset = new Date(data.server_time).getTime() - Date.now();
  meetingClips.checkClipScope();
  app.connectError = '';
  if (demoInbox) void demoInbox.then(value => {
    if (!demoCurrent() || app.state!==data) return;
    if (Array.isArray(value?.items) && value.items.every(item =>
        item && (item.recipient_id===viewer || item.sender_id===viewer)) &&
        Number.isSafeInteger(value.open_received_total) && value.open_received_total>=0) {
      data.inbox=value;
      delete data.demoInboxStatus;
      // This only patches Inbox rows/status/badges, including while hidden.
      paintAvailableInbox();
    } else {
      data.demoInboxStatus='unavailable';
      if (app.tab==='inbox') {
        const status=document.getElementById('inbox-status');
        if (status) {status.hidden=false;status.textContent='Inbox is temporarily unavailable. Refresh to try again.';}
      }
    }
  });
  return data;
}

function startTimers() {
  stopTimers();
  app.autoTimer = setInterval(autoRefresh, 10000);
  app.clockTimer = setInterval(clockTick, 1000);
}

function stopTimers() {
  inboxConnection = null;
  if (app.autoTimer) { clearInterval(app.autoTimer); app.autoTimer = null; }
  if (app.clockTimer) { clearInterval(app.clockTimer); app.clockTimer = null; }
}

function autoRefreshView() {
  const scope = inboxScope();
  const key = app.viewerKey, room = app.state?.room?.code, viewer = app.state?.viewer?.id, epoch = app.epoch;
  const tab = app.tab, dm = app.chat.dmWith;
  return () => Boolean(app.state && app.epoch===epoch && app.viewerKey === key &&
    app.state.room?.code === room && app.state.viewer?.id === viewer &&
    app.tab === tab && app.chat.dmWith === dm && (!scope || activeInboxConnection(scope)));
}

function editingDuringRefresh(preserveUnfocusedDraft = false) {
  const ae = document.activeElement;
  if (ae && els.app.contains(ae) && /^(INPUT|TEXTAREA|SELECT)$/.test(ae.tagName)) return true;
  if (document.querySelector('#app details[open]')) return true;
  // A window can briefly take focus away from the editor during restoration.
  // Keep any unsent Inbox draft in its existing DOM node even then.
  return preserveUnfocusedDraft && app.tab === 'inbox' && Boolean(document.getElementById('inbox-text')?.value);
}

async function autoRefresh() {
  if (!app.state || app.busy || document.hidden) return;
  void refreshHandoffQueue();
  if (previewEnabled && app.tab === 'chat' && !legacyChat) {
    chatPreview.refreshChatPreview();
    return;
  }
  if (app.modal && !app.modal.clipPlayback) return;
  if (editingDuringRefresh()) return;
  const sameView = autoRefreshView();
  try {
    await refreshState();
    if (sameView() && app.tab === 'chat' && app.chat.mode === 'dm' && app.chat.dmWith) {
      try { await loadDm(); } catch { /* keep previous thread */ }
    }
  } catch (err) {
    if (sameView() && err instanceof ApiError && err.status === 401 && !app.demo) { handleAuthLost(err); return; }
    return;
  }
  // While awaiting state, the visitor may have started typing, opened a modal,
  // hidden the window, or changed connections. Data can update, not that DOM.
  if (sameView() && !document.hidden && !app.busy && !app.modal && !editingDuringRefresh(true)) {
    // Use focus at redraw time, not when the network request began.
    const taskId = focusedTaskHandoffId();
    const fileDraft = fileDraftForRefresh();
    renderAll();
    if (fileDraft) {
      els.main.querySelector('form[data-form="add-file"]')?.replaceWith(fileDraft);
    }
    restoreTaskHandoffFocus(taskId);
  }
}

function fileDraftForRefresh() {
  // Retain only the current Files composer for this same-view redraw. The
  // shared list still refreshes; a normal Save or navigation clears the form.
  if (app.tab !== 'files') return null;
  const form = els.main.querySelector('form[data-form="add-file"]');
  if (!(form instanceof HTMLFormElement)) return null;
  const name = form.elements.namedItem('name')?.value ?? '';
  const text = form.elements.namedItem('text')?.value ?? '';
  const mime = form.elements.namedItem('mime')?.value ?? 'text/plain';
  return name || text || mime !== 'text/plain' ? form : null;
}

function focusedTaskHandoffId() {
  const button = document.activeElement;
  if (app.tab !== 'tasks' || !(button instanceof HTMLButtonElement) ||
      !els.main.contains(button) || button.disabled || button.dataset.action !== 'task-handoff') return null;
  const id = button.dataset.id;
  return /^[1-9][0-9]*$/.test(id || '') &&
    button.closest('article[data-task-id]')?.dataset.taskId === id ? id : null;
}

function restoreTaskHandoffFocus(id) {
  // Only restore a focus the redraw removed. Never substitute another card.
  if (id === null || document.activeElement !== document.body) return;
  const matches = els.main.querySelectorAll(
    `article[data-task-id="${id}"] button[data-action="task-handoff"][data-id="${id}"]`
  );
  const button = matches.length === 1 ? matches[0] : null;
  if (!button || button.disabled || button.getAttribute('aria-disabled') === 'true' ||
      button.closest('[hidden], [inert]') || !button.getClientRects().length ||
      getComputedStyle(button).visibility !== 'visible') return;
  try { button.focus({ preventScroll: true }); } catch { /* ignore */ }
}

function confirmedAuthLoss(err) {
  return err instanceof ApiError && err.status === 401 &&
    ['That API key is not valid.', 'That API key belongs to a different room.'].includes(err.jsonError);
}

let dmRequest = null;
let searchRequest = null;
function resetSession({ keepDemo = false } = {}) {
  app.epoch++;
  app.sessionAbort.abort();
  app.sessionAbort = new AbortController();
  dmRequest?.abort(); dmRequest = null;
  searchRequest?.abort(); searchRequest = null;
  resetChatPreview();
  legacyChat = '';
  meetingReplyAttempt++;
  classicDmDrafts.clear(); classicRevisions.clear(); classicPending.clear(); classicStatus.clear();
  classicPosting=null;
  handoffTokens.clear();
  clearHandoffQueue();
  stopTimers();
  savedAttempt = null;
  savedRecovery = false;
  // Lose callback access before disposing the dialog and before repainting.
  if (app.modal) app.modal.returnFocus = null;
  closeModal();
  app.state = null;
  if (!keepDemo) {
    app.viewerKey = null;
    app.roomKey = null;
    app.boot = null;
    app.demo = false;
  }
  Object.assign(app, {
    tab: 'today', busy: false, chat: { mode: 'room', dmWith: '', dmMessages: [], results: null, query: '', selected: null },
    composer: blankClassicRoom(),
    dmText: '', updateDraft: '', agendaDraft: '', taskFilter: 'all', reqFilter: 'all',
    settingsDraft: null, connectError: '', connectRoom: '', connectRemember: false,
  });
  els.main.replaceChildren();
  els.context.replaceChildren();
  document.getElementById('toast-root')?.replaceChildren();
  meetingClips.checkClipScope();
}

function handleAuthLost(err) {
  if (!confirmedAuthLoss(err) && err?.status === 401) {
    toast('Could not verify the room connection. Reconnect or retry.', 'error');
    return;
  }
  saveConnection(null);
  resetSession();
  app.connectError = `${err.message || 'Your key was rejected.'} Enter your room code and key again.`;
  renderConnectScreen();
}

// ------------------------------------------------------------------ render

function clockTick() {
  if (!app.state) return;
  meetingClips.checkClipScope();
  const cp = ui.clockParts(nowMs());
  if (els.clockDate) els.clockDate.textContent = cp.date;
  if (els.clockTime) els.clockTime.textContent = cp.time;
}

function renderClockChip() {
  const chip = document.getElementById('clock-chip');
  if (!chip || chip.dataset.bound === '1') return;
  chip.dataset.bound = '1';
  els.clockDate = document.getElementById('clock-date');
  els.clockTime = document.getElementById('clock-time');
}

function applyChatTheme(active = false) {
  if (!previewEnabled) return;
  const roots = [els.app, els.modalRoot, document.getElementById('toast-root')];
  for (const root of roots) {
    if (!root) continue;
    if (active || root === els.app && app.state) {
      root.dataset.mootMode = chatTheme.mode;
      root.dataset.mootAccent = chatTheme.accent;
    } else {
      delete root.dataset.mootMode;
      delete root.dataset.mootAccent;
    }
  }
}
function changeChatTheme(field, value) {
  if (!previewEnabled || app.tab !== 'more' || !app.state) return;
  const options = field === 'mode' ? CHAT_THEME_MODES : CHAT_THEME_ACCENTS;
  if (!Object.hasOwn(options, value)) return;
  const { theme, remembered } = saveChatTheme({ ...chatTheme, [field]: value });
  chatTheme = theme;
  applyChatTheme();
  const status = document.getElementById('moot-appearance-status');
  if (status) status.textContent = remembered ? options[value] + ' selected for Chats.' :
    options[value] + ' selected for this tab. Browser storage is unavailable.';
}

function renderConnectScreen() {
  if (!app.state) {
    applyChatTheme();
    els.app.dataset.state = 'connect';
    els.app.dataset.tab = 'today';
    els.topbarRoom.innerHTML = '<span class="topbar-room-name">Not connected</span>';
    const pill = document.getElementById('status-pill');
    if (pill) pill.outerHTML = '<span class="status-pill is-idle" id="status-pill"><span class="pill-text">Signed out</span></span>';
    els.topbarViewer.innerHTML = '';
    els.timetable.innerHTML = '';
    els.rail.innerHTML = '';
    els.tabbar.innerHTML = '';
    els.context.innerHTML = '';
    els.main.innerHTML = savedRecovery ? core.renderSavedConnectionRecovery(Boolean(savedAttempt)) : core.renderConnect();
    document.title = 'OpenMoot — connect to your room';
  }
}

function renderMain() {
  const state = app.state;
  const ms = nowMs();
  switch (app.tab) {
    case 'chat': return pages.renderChat(state, ms);
    case 'inbox': return pages.renderInbox(state, ms);
    case 'tasks': return pages.renderTasks(state, ms, handoffQueue);
    case 'requests': return pages.renderRequests(state, ms);
    case 'files': return pages.renderFiles(state, ms);
    case 'people': return pages.renderPeople(state, ms);
    case 'settings': return pages.renderSettings(state);
    default: return core.renderToday(state, ms);
  }
}

function renderAll() {
  const state = app.state;
  if (!state) { renderConnectScreen(); return; }
  const ae = document.activeElement;
  const keepId = ae && els.app.contains(ae) && ae.id ? ae.id : null;
  const keepSel = keepId && typeof ae.selectionStart === 'number' ? [ae.selectionStart, ae.selectionEnd, ae.selectionDirection] : null;

  els.app.dataset.state = 'ready';
  els.app.dataset.chatPreview = previewEnabled ? '1' : '0';
  els.app.dataset.threadShell = previewEnabled && app.tab==='chat' && !legacyChat ? '1' : '0';
  els.app.dataset.tab = app.tab;
  applyChatTheme(els.app.dataset.threadShell === '1');
  els.topbarRoom.innerHTML = core.renderTopbarRoom(state);
  const pill = document.getElementById('status-pill');
  if (pill) pill.outerHTML = core.renderStatusPill(state);
  els.topbarViewer.innerHTML = core.renderTopbarViewer(state);
  els.timetable.innerHTML = `<div class="timetable-inner">${core.renderTimetable(state, nowMs())}</div>`;
  els.rail.innerHTML = core.renderRail(state);
  els.tabbar.innerHTML = core.renderTabbar(state);
  if (previewEnabled && app.tab === 'chat' && !legacyChat) chatPreview.mountChatPreview(els.main);
  else if (previewEnabled && app.tab === 'more') els.main.innerHTML = core.renderPreviewMore(chatTheme);
  else {
    els.main.innerHTML = (legacyChat && app.tab==='chat' ? '<button type="button" class="btn btn-soft" data-action="return-preview">Back to Chats</button>' : '') + renderMain();
    if (previewEnabled && app.tab==='today') {
      els.main.querySelector('#composer-form')?.remove();
      els.main.insertAdjacentHTML('afterbegin','<button type="button" class="btn btn-soft" data-action="tab" data-tab="chat">Return to Chats</button>');
    }
    if (previewEnabled && (app.tab==='tasks'||app.tab==='requests')) {
      els.main.insertAdjacentHTML('afterbegin',
        '<nav class="moot-secondary" aria-label="Work views"><button type="button" class="btn btn-soft" data-action="tab" data-tab="tasks">Tasks</button><button type="button" class="btn btn-soft" data-action="tab" data-tab="requests">Requests</button></nav>');
    }
  }
  els.context.innerHTML = core.renderContext(state, nowMs());
  paintClassicSend();
  renderClockChip();
  clockTick();
  document.title = `${state.room.name} · OpenMoot`;

  if (keepId) {
    const el = document.getElementById(keepId);
    if (el && !el.hidden && (/^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName) || el.id === 'handoff-queue-open' || el.dataset.action === 'inbox-open-handoff' || el.dataset.action === 'meeting-view-updates' || el.dataset.action === 'req-open-linked' || el.dataset.action === 'req-create-linked' || el.id === 'inbox-attention-open' || el.dataset.action === 'chat-create-source-task' || el.dataset.action === 'task-view-source' || el.id === 'meeting-history-open')) {
      try { el.focus({ preventScroll: true }); } catch { /* ignore */ }
      if (keepSel && typeof el.setSelectionRange === 'function') {
        try { el.setSelectionRange(...keepSel); } catch { /* ignore */ }
      }
    }
  }
}

function focusEl(id, { respectNewFocus = false } = {}) {
  const el = document.getElementById(id);
  if (!el) return false;
  const previousFocus = respectNewFocus ? document.activeElement : null;
  try { el.scrollIntoView({ block: 'center', behavior: 'smooth' }); } catch { /* ignore */ }
  setTimeout(() => {
    // A delayed classic editor focus should not pull keystrokes back from a
    // field the visitor has since entered, or from a replaced editor node.
    if (respectNewFocus && (!el.isConnected || document.activeElement !== previousFocus)) return;
    try { el.focus({ preventScroll: true }); } catch { /* ignore */ }
  }, 60);
  return true;
}

// The classic room and preview's classic poll entry share a room draft.
function classicScope(peer=null) {
  const room=app.state?.room?.code, viewer=app.state?.viewer?.id;
  if(!room||!viewer||!app.viewerKey) return null;
  return {epoch:app.epoch,room,viewer,key:peer?'dm:'+peer:'room',peer,tab:app.tab,legacy:legacyChat,
    conversation:peer?'dm:'+ [viewer,peer].sort().join('|'):'room'};
}
function classicCurrent(sc) {
  return app.epoch===sc.epoch&&app.state?.room?.code===sc.room&&app.state?.viewer?.id===sc.viewer;
}
function classicVisible(sc) {
  return classicCurrent(sc)&&app.tab===sc.tab&&legacyChat===sc.legacy&&
    (sc.peer ? app.tab==='chat'&&app.chat.mode==='dm'&&app.chat.dmWith===sc.peer
      : app.tab==='today' ? !previewEnabled : app.tab==='chat'&&app.chat.mode!=='dm'&&(!previewEnabled||legacyChat));
}
function classicSnapshot(sc) {
  if(sc.peer) return app.chat.dmWith===sc.peer?app.dmText||'':classicDmDrafts.get(sc.peer)||'';
  const c=app.composer;
  return JSON.stringify([c.text,c.replyTo,c.project,c.poll,c.pollQ,c.pollOpts]);
}
function newClassicSubmission(sc,body) {
  const id=globalThis.crypto?.randomUUID?.()||Array.from(crypto.getRandomValues(new Uint8Array(16)),
    n=>n.toString(16).padStart(2,'0')).join('');
  return {body:{...body,client_message_id:id},revision:classicRevisions.get(sc.key)||0,
    draft:classicSnapshot(sc),created:Date.now(),uncertain:false};
}
function paintClassicSend() {
  const form=els.main.querySelector('#composer-form, #dm-form');
  if(!form) return;
  const peer=form.dataset.peer||null;
  const key=peer?'dm:'+peer:'room';
  const button=form.querySelector('button[type="submit"]');
  if(!button) return;
  button.textContent=classicPending.get(key)?.uncertain?'Retry same send':peer?'Send privately':'Send';
  button.disabled=classicPosting?.key===key||Boolean(peer&&app.chat.dmResolved!==peer);
  let status=form.querySelector('[data-classic-send-status]');
  if(!status&&classicStatus.has(key)) {
    status=document.createElement('p');
    status.dataset.classicSendStatus='';
    status.className='hint';
    status.setAttribute('role','status');
    form.append(status);
  }
  if(status) status.textContent=classicStatus.get(key)||'';
}
function redrawClassicSend(sc) {
  if(!classicVisible(sc)||app.modal) return;
  const composition=classicIme.get(document.activeElement);
  if(composition) {composition.redraw=sc;return;}
  renderAll();
}

async function submitClassic(sc,entry) {
  if(app.busy||!classicCurrent(sc)) return null;
  if(Date.now()-entry.created>86400000) {
    classicStatus.set(sc.key,'Send status unknown. Check conversation history before repeating this send.');
    paintClassicSend();
    return null;
  }
  app.busy=true;classicPosting=sc;
  classicPending.set(sc.key,entry);
  classicStatus.set(sc.key,'Sending…');
  paintClassicSend();
  try {
    let receipt;
    try {
      receipt=await api(sc.peer?'/dm':'/messages',{method:'POST',body:entry.body});
      if(!classicCurrent(sc)) return null;
      if(receipt?.client_message_id!==entry.body.client_message_id||
        receipt.message?.conversation!==sc.conversation||!Number.isSafeInteger(receipt.message?.id)||
        receipt.message.id<1) throw new ApiError('Unverified send receipt.',0);
    } catch(err) {
      if(!classicCurrent(sc)) return null;
      if(confirmedAuthLoss(err)&&!app.demo&&app.viewerKey) {handleAuthLost(err);return null;}
      entry.uncertain=!(err instanceof ApiError)||err.status===0||err.status>=500;
      if(!entry.uncertain) classicPending.delete(sc.key);
      const message=entry.uncertain
        ? 'Send not confirmed. Retry sends only the original draft to this conversation.'
        : err.message||'Message not sent. Your draft was kept.';
      classicStatus.set(sc.key,message);
      if(classicVisible(sc)) toast(message,'error');
      return null;
    }
    classicPending.delete(sc.key);
    // Apply the authoritative mutation receipt before optional state readback.
    if((classicRevisions.get(sc.key)||0)===entry.revision&&classicSnapshot(sc)===entry.draft) {
      if(sc.peer) {
        classicDmDrafts.delete(sc.peer);
        if(app.chat.dmWith===sc.peer) app.dmText='';
      } else app.composer=blankClassicRoom();
      touchClassic(sc.key);
    }
    const message=entry.body.poll?'Poll posted.':sc.peer?'Direct message sent.':'Message sent.';
    classicStatus.set(sc.key,message);
    if(classicVisible(sc)) {
      redrawClassicSend(sc);
      toast(message);
      try {
        if(sc.peer) await loadDm(); else await refreshState({inboxAfterWrite:true});
        redrawClassicSend(sc);
      } catch(error) {
        if(!classicVisible(sc)) return receipt;
        if(confirmedAuthLoss(error)&&!app.demo&&!app.modal) handleAuthLost(error);
        else toast('Sent. Refresh failed; the view may be out of date.','error');
      }
    }
    return receipt;
  } finally {
    if(classicCurrent(sc)&&classicPosting===sc) {
      classicPosting=null;app.busy=false;paintClassicSend();
    }
  }
}

async function replyFromMeetings(id) {
  const attempt=++meetingReplyAttempt;
  const epoch=app.epoch, room=app.state?.room?.code, viewer=app.state?.viewer?.id;
  const sameSession=()=>app.epoch===epoch&&app.state?.room?.code===room&&app.state?.viewer?.id===viewer;
  const same=()=>meetingReplyAttempt===attempt&&app.tab==='today'&&sameSession();
  if(!app.state?.messages?.some(m=>m.id===id&&m.conversation==='room'&&!m.deleted_at)) return;
  try {
    const result=await api('/messages/'+id);
    if(!same()) return;
    const message=result?.message;
    if(message?.id!==id||message.conversation!=='room'||message.deleted_at) {
      toast('This room message is no longer available.','error'); return;
    }
    switchTab('chat','meeting');
    await chatPreview.openRoomReplyFromMeeting(message,()=>{
      if(!sameSession()||app.tab!=='chat') return;
      switchTab('today','restore');
      const focus=els.main.querySelector('button[data-action="reply"][data-id="'+id+'"]');
      focus?.focus({preventScroll:true});
    });
  } catch(error) {
    if(!same()) return;
    if(confirmedAuthLoss(error)) handleAuthLost(error);
    else toast('Could not open the original room message.','error');
  }
}

// ------------------------------------------------------------------ shared action runner

async function act(fn, { success, refresh = true, close = false, after } = {}) {
  if (app.busy) return null;
  const epoch = app.epoch;
  const same = () => app.epoch === epoch;
  app.busy = true;
  let committed = false;
  let result;
  try {
    result = await fn();
    committed = true;
    if (!same()) return null;
    if (close) closeModal();
    let data = app.state;
    let refreshError = null;
    if (refresh) {
      try { data = await refreshState({ inboxAfterWrite: true }); }
      catch (error) { refreshError = error; }
    }
    if (!same()) return null;
    // Deliver one-time receipts and clear a submitted draft even when readback failed.
    if (after) {
      if (refresh) after(data, result); else after(result);
    } else if (refresh && !refreshError) renderAll();
    if (refresh && !refreshError) void refreshHandoffQueue({ afterWrite: true });
    if (success) toast(typeof success === 'function' ? success(result) : success);
    if (refreshError) {
      // Keep a newly issued one-time receipt visible. The next verified refresh
      // handles a confirmed key revocation; never replay this committed write.
      if (confirmedAuthLoss(refreshError) && !app.modal) handleAuthLost(refreshError);
      else toast('Saved. Refresh failed; the view may be out of date.', 'error');
    }
    return result;
  } catch (err) {
    if (!same()) return null;
    if (committed) {
      toast('Saved, but the view could not update.', 'error');
      return result;
    }
    if (confirmedAuthLoss(err) && !app.demo && app.viewerKey) handleAuthLost(err);
    else if (err instanceof ApiError && (err.status === 0 || err.status >= 500)) {
      toast('Could not confirm the result. Check current status before repeating the action.', 'error');
    } else toast(err?.message || 'Something went wrong.', 'error');
    return null;
  } finally {
    if (same()) app.busy = false;
  }
}

async function openSharedFile(id, revision, editing = false) {
  const viewerKey = app.viewerKey;
  openModal(modals.fileLoadingModal('File'), { wide: true, label: 'Shared file' });
  try {
    const [res, history] = await Promise.all([
      api(`/files/${id}${revision ? `?revision=${revision}` : ''}`),
      api(`/files/${id}/revisions`),
    ]);
    if (app.viewerKey !== viewerKey || !app.modal) return;
    openModal(modals.fileModal(res.file, history.revisions, editing && res.file.can_edit), { wide: true, label: res.file.name });
  } catch (err) {
    if (app.viewerKey !== viewerKey) return;
    closeModal();
    toast(err.message || 'Could not open that file.', 'error');
  }
}

function val(form, name) {
  const v = new FormData(form).get(name);
  return v === null || v === undefined ? '' : String(v).trim();
}

function daysFrom(form) {
  return [...form.querySelectorAll('input[name="days"]:checked')].map((el) => Number(el.value));
}

function findMessage(id) {
  if (previewEnabled && !legacyChat && app.tab==='chat') return chatPreview.previewMessage(id);
  const num = Number(id);
  const pools = [app.state?.messages, app.chat.dmMessages, app.chat.results?.messages, app.state?.pins];
  for (const pool of pools) {
    if (Array.isArray(pool)) { const hit = pool.find((m) => m.id === num); if (hit) return hit; }
  }
  return null;
}

function findTask(id) { return (app.state?.tasks || []).find((t) => t.id === Number(id)) || null; }
function findRequest(id) { return (app.state?.requests || []).find((r) => r.message_id === Number(id)) || null; }
function mayCreateLinkedTask(request, viewer) {
  return Boolean(viewer?.id && request?.status === 'taken' &&
    (viewer.role === 'owner' || request.taken_by === viewer.id));
}
function findMember(id) { return (app.state?.room?.members || []).find((m) => m.id === id) || null; }

// ------------------------------------------------------------------ navigation & read state

let handoffQueue = null;
let pendingQueue = null;
const paintedQueueContent = new WeakMap();

function clearHandoffQueue() {
  handoffQueue = null;
  pendingQueue = null;
}

function paintHandoffQueue() {
  const summary = document.getElementById('handoff-queue-summary');
  if (!summary) return;
  const replaceIfChanged = (el, html) => {
    const previous = paintedQueueContent.get(el);
    if (previous !== html) {
      if (el.innerHTML !== html) el.innerHTML = html;
      paintedQueueContent.set(el, html);
    }
  };
  const next = pages.nextHandoffItem(handoffQueue);
  const open = document.getElementById('handoff-queue-open');
  replaceIfChanged(summary, pages.renderHandoffQueueSummary(handoffQueue));
  if (open) {
    const hadFocus = document.activeElement === open;
    open.dataset.id = next?.task_id ?? '';
    open.hidden = !next;
    if (!next && hadFocus) document.getElementById('handoff-queue-title')?.focus({ preventScroll: true });
  }
  const rows = new Map((handoffQueue?.items || []).map((item) => [item.task_id, item]));
  for (const el of els.main.querySelectorAll('[data-handoff-queue-row]')) {
    replaceIfChanged(el, pages.renderHandoffQueueRow(rows.get(Number(el.dataset.handoffQueueRow)), handoffQueue));
  }
}

async function refreshHandoffQueue({ afterWrite = false } = {}) {
  if (app.tab !== 'tasks' || document.hidden || !pages.canSeeHandoffQueue(app.state)) return;
  if (pendingQueue && !afterWrite) return;
  const scope = { key: app.viewerKey, room: app.state.room.code, viewer: app.state.viewer.id };
  pendingQueue = scope;
  const isCurrent = () => pendingQueue === scope && app.viewerKey === scope.key &&
    app.state?.room?.code === scope.room && app.state?.viewer?.id === scope.viewer && app.tab === 'tasks';
  try {
    const snapshot = await api('/handoffs/queue', { key: scope.key, room: scope.room });
    if (isCurrent()) handoffQueue = Array.isArray(snapshot?.items) ? snapshot : { error: true };
  } catch {
    if (isCurrent()) handoffQueue = { error: true };
  } finally {
    if (isCurrent() && !document.hidden) paintHandoffQueue();
    if (pendingQueue === scope) pendingQueue = null;
  }
}

function validTab(tab) {
  return core.TABS.some(t => t.id===tab) || (previewEnabled && tab==='more');
}

function chooseRoomTab(tab) {
  const draft = fileDraftForRefresh();
  if (!draft) return switchTab(tab);
  if (tab === 'files') return; // Reselecting the current tab must not discard a draft.
  if (!draft.elements.namedItem('name')?.value && !draft.elements.namedItem('text')?.value) {
    return switchTab(tab);
  }
  if (app.busy || app.modal || !validTab(tab)) return;
  const title = 'Leave Files without saving?';
  const sameView = autoRefreshView();
  openModal(modals.confirmModal({
    title,
    message: 'Your unsaved file has not been shared. Cancel to keep editing, or discard the draft and leave Files.',
    form: 'discard-file-draft',
    submitLabel: 'Discard draft and leave',
  }), { label: title });
  if (!app.modal) return;
  app.modal.fileDraftLeave = { draft, sameView, tab };
  els.modalRoot.querySelector('form[data-form="discard-file-draft"] button[data-action="close-modal"]')
    ?.focus({ preventScroll: true });
}

function switchTab(tab, mobileHistory) {
  if (!validTab(tab)) tab = 'today';
  const changed = app.tab !== tab;
  if (changed && mobileHistory!=='restore') chatPreview.recordMobileChatTab?.(tab,mobileHistory);
  if (changed && app.tab==='chat') { chatPreview.pauseChatPreview(); dmRequest?.abort(); searchRequest?.abort(); }
  if (changed) { legacyChat=''; meetingReplyAttempt++; if(tab!=='chat') chatPreview.clearMeetingReplyReturn?.(); }
  app.tab = tab;
  if (changed) clearHandoffQueue();
  renderAll();
  if (changed && tab === 'tasks') void refreshHandoffQueue();
  if (changed) {
    try { window.scrollTo({ top: 0, behavior: 'smooth' }); } catch { /* ignore */ }
    try { els.main.focus({ preventScroll: true }); } catch { /* ignore */ }
  }
  markRead();
  if (tab === 'chat' && (!previewEnabled||legacyChat) && app.chat.mode === 'dm' && app.chat.dmWith) {
    loadDm().then(() => { if (app.tab === 'chat') renderAll(); }).catch(() => {});
  }
}

async function markRead() {
  const s = app.state;
  if (!s || app.tab !== 'chat' || app.chat.mode !== 'room' || document.hidden || (previewEnabled && !legacyChat)) return;
  if (!(s.viewer?.unread > 0)) return;
  const last = (s.messages || []).filter((m) => m.conversation === 'room').at(-1);
  if (!last) return;
  try {
    await api('/conversations/read', { method: 'POST', body: { conversation:'room', through_id:last.id } });
    if (app.tab === 'chat') return; // keep the badge visible while browsing chat
    const data = await refreshState();
    if (!app.modal) {
      els.rail.innerHTML = core.renderRail(data);
      els.tabbar.innerHTML = core.renderTabbar(data);
    }
  } catch { /* unread badge is best-effort */ }
}

async function changeViewer(id) {
  if (app.busy) return;
  app.busy = true;
  try {
    resetSession({ keepDemo: true });
    app.busy = true;
    applyDemoViewer(id);
    const data = await refreshState();
    renderAll();
    void refreshHandoffQueue();
    toast(`Now viewing as ${data.viewer.name}${data.viewer.role === 'owner' ? ' (owner)' : ''}.`);
    markRead();
  } catch (err) {
    toast(err.message || 'Could not switch viewer.', 'error');
  } finally {
    app.busy = false;
  }
}

// ------------------------------------------------------------------ direct messages

async function loadDm() {
  const peer=app.chat.dmWith;
  if(!peer)return false;
  const epoch=app.epoch;
  dmRequest?.abort();
  const ctrl=new AbortController();
  dmRequest=ctrl;
  const scope=()=>app.epoch===epoch&&app.tab==='chat'&&app.chat.mode==='dm'&&app.chat.dmWith===peer&&!ctrl.signal.aborted;
  try{
    const res=await api('/dm?peer_id='+encodeURIComponent(peer),{signal:ctrl.signal});
    if(!scope())return false;
    const expected='dm:'+ [app.state.viewer.id,peer].sort().join('|');
    if(res.conversation!==expected||!Array.isArray(res.messages)||res.messages.some(m=>m.conversation!==expected)) throw new Error('Unverified direct messages.');
    app.chat.dmMessages=res.messages;
    app.chat.dmResolved=peer;
    return true;
  }catch(err){if(scope())throw err;return false;}
  finally{if(dmRequest===ctrl)dmRequest=null;}
}

async function selectDm(id) {
  if(app.chat.dmWith) classicDmDrafts.set(app.chat.dmWith,app.dmText||'');
  app.chat.dmWith=findMember(id)?.id||'';
  app.chat.dmMessages=[];
  app.chat.dmResolved='';
  app.dmText=classicDmDrafts.get(app.chat.dmWith)||'';
  dmRequest?.abort();
  const same=autoRefreshView();
  renderAll();
  if(!app.chat.dmWith)return;
  try{
    if(await loadDm()&&same()){
      renderAll();
      focusEl('dm-text');
    }
  }catch(err){if(same())toast(err.message||'Could not load direct messages.','error');}
}

async function copyFrom(el) {
  const target = document.getElementById(el.dataset.copyTarget || '');
  if (!target) return;
  const text = 'value' in target && target.tagName === 'INPUT' ? target.value : (target.textContent || '');
  let ok = false;
  try { await navigator.clipboard.writeText(text); ok = true; }
  catch {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.className = 'visually-hidden';
    document.body.appendChild(ta);
    ta.select();
    try { ok = document.execCommand('copy'); } catch { ok = false; }
    ta.remove();
  }
  toast(ok ? 'Copied to clipboard.' : 'Could not copy — select the text and copy it manually.', ok ? 'ok' : 'error');
  return ok;
}

// Lease tokens only live in this tab, and only for the current authenticated viewer.
const handoffTokens = new Map();
// A claim receipt belongs only to its initiating authenticated dialog; it is
// never copied into app state, drafts, saved connection storage, or the URL.
const browserClaimAttempts = new WeakMap();

function sameHandoff(view) {
  return app.modal?.handoffView === view &&
    app.state?.viewer?.id === view.viewer && app.state?.room?.code === view.room;
}

function renderHandoff(view) {
  view.history = null;
  view.artifactRead = null;
  view.upstreamRead = null;
  const viewer = app.state.viewer;
  const w = view.workflow;
  const lease = w?.lease;
  const auth = handoffTokens.get(view.task.id);
  const held = lease?.mine && auth && lease.epoch === auth.epoch;
  const attempt = browserClaimAttempts.get(view);
  const claimAttempt = attempt && attempt.key === app.viewerKey ? attempt.phase : null;
  const advisory = w?.caps ?? w?.capabilities;
  const author = w?.checkpoint?.author_id ?? w?.checkpoint?.worker_id ?? w?.checkpoint?.member_id;
  const activeTask = w && !['done', 'cancelled'].includes(w.task_status);
  const canReview = Boolean(w?.checkpoint && author && author !== viewer.id && !['done', 'cancelled'].includes(w.task_status) &&
    (viewer.role === 'owner' || w.reviewer_id === viewer.id));
  const caps = w ? {
    claim: !claimAttempt && (advisory?.claim ?? Boolean(activeTask && !lease && ['owner','agent'].includes(viewer.role))),
    renew: Boolean(held && (advisory?.renew ?? advisory?.write ?? activeTask)),
    release: Boolean(held && (advisory?.release ?? activeTask)),
    checkpoint: Boolean(held && (advisory?.checkpoint ?? advisory?.write ?? activeTask)),
    review: advisory?.review ?? canReview,
    replaceReviewer: viewer.role === 'owner' && advisory?.replace_reviewer === true,
  } : { enable: viewer.role === 'owner' && !['done', 'cancelled'].includes(view.task.status) };
  openModal(modals.handoffModal(view.task, {
    enabled: Boolean(w), revision: w?.revision, brief: w?.brief,
    notice: view.notice,
    latest: w?.checkpoint, lease, review: w?.review, caps, claimAttempt,
    reviewReplacement: w?.review_replacement,
    prerequisite: w?.prerequisite,
    prerequisiteChoices: view.prerequisiteChoices,
    artifactFiles: app.state.files || [],
    invalidPrerequisiteProof: Boolean(held && w?.prerequisite && advisory?.write === false && activeTask),
    members: app.state.room?.members || [], tokenMissing: Boolean(lease?.mine && !held && !claimAttempt),
  }, view.draft, view.issue), { wide: true, label: 'Task handoff' });
  app.modal.handoffView = view;
  app.modal.returnFocus = view.returnFocus;
}

function taskHandoffRoute(view) {
  return `/tasks/${encodeURIComponent(view.task.id)}/handoff`;
}

async function loadHandoff(view) {
  const key = app.viewerKey;
  const res = await api(taskHandoffRoute(view), { room: view.room, key });
  if (!sameHandoff(view) || key !== app.viewerKey) return;
  if (view.reviewTarget) {
    const w = res.workflow;
    if (w?.task_id !== view.task.id || w.revision !== view.reviewTarget ||
        w.checkpoint?.revision !== view.reviewTarget || w.capabilities?.review !== true || w.review !== null) {
      throw new Error('That pending review changed. Reopen Reviews for me to see the current list.');
    }
    view.reviewTarget = null;
  }
  view.workflow = res.workflow;
  if (view.returnFocus && res.workflow?.task_id === view.task.id) {
    view.task = { ...view.task, title: res.workflow.title, status: res.workflow.task_status };
  }
  if (!res.workflow?.lease?.mine ||
      handoffTokens.get(view.task.id)?.epoch !== res.workflow.lease.epoch) {
    handoffTokens.delete(view.task.id);
  }
  view.issue = null;
  renderHandoff(view);
  if (!view.workflow && app.state.viewer.role === 'owner' && !['done','cancelled'].includes(view.task.status)) {
    void loadPrerequisiteChoices(view, view.prerequisiteChoices?.query || '');
  }
}

async function loadPrerequisiteChoices(view, query) {
  if (!sameHandoff(view) || view.workflow || app.state.viewer.role !== 'owner') return;
  const previous = view.prerequisiteChoices;
  if (previous?.loading && previous.query === query) return;
  captureHandoffDraft(view);
  const choice = { query, input: query, loading: true, items: previous?.items || [] };
  view.prerequisiteChoices = choice;
  const restore = () => {
    if (!sameHandoff(view) || view.prerequisiteChoices !== choice || view.workflow) return;
    captureHandoffDraft(view);
    const field = document.activeElement;
    const search = document.getElementById('handoff-prerequisite-query');
    if (search) choice.input = search.value;
    const fieldId = field?.id;
    const start = field?.selectionStart, end = field?.selectionEnd;
    renderHandoff(view);
    const fresh = fieldId && document.getElementById(fieldId);
    if (fresh) {
      fresh.focus({ preventScroll: true });
      if (typeof start === 'number' && typeof fresh.setSelectionRange === 'function') fresh.setSelectionRange(start, end);
    }
  };
  restore();
  try {
    const suffix = query ? '?' + new URLSearchParams({ q: query }) : '';
    const data = await api('/handoffs/prerequisite-options' + suffix);
    if (!sameHandoff(view) || view.prerequisiteChoices !== choice || view.workflow) return;
    if (!Array.isArray(data?.options)) throw new Error('Unexpected prerequisite list.');
    captureHandoffDraft(view);
    const selected = choice.items.find((item) => String(item.task_id) === view.draft.prerequisite_task_id);
    choice.items = data.options.filter((item) => item.task_id !== view.task.id);
    if (selected && !choice.items.some((item) => item.task_id === selected.task_id)) choice.items.unshift(selected);
    choice.hasMore = data.has_more === true;
  } catch {
    choice.error = true;
  } finally {
    choice.loading = false;
    restore();
  }
}

function searchPrerequisiteChoices() {
  const view = app.modal?.handoffView;
  const field = document.getElementById('handoff-prerequisite-query');
  if (!view || !field) return;
  const query = field.value.trim();
  if ([...query].length > 120) { toast('Use at most 120 characters.', 'error'); return; }
  void loadPrerequisiteChoices(view, query);
}

function setHandoffError(view, err, write) {
  if (!sameHandoff(view)) return;
  if (err instanceof ApiError && err.status === 401 && !app.demo && app.viewerKey) {
    handleAuthLost(err);
    return;
  }
  if (view.workflow === undefined) {
    openModal(modals.handoffErrorModal(err.message || 'Could not load the task handoff.'), { label: 'Task handoff' });
    app.modal.returnFocus = view.returnFocus;
    return;
  }
  const stale = write && err instanceof ApiError && err.status === 409;
  view.issue = {
    stale,
    message: stale ? `${err.message} Your draft is still here. Refresh latest and review the changes before trying again.`
      : err.message || 'Could not update the task handoff.',
  };
  renderHandoff(view);
}

async function openHandoff(el, fromQueue = false) {
  if (app.busy) return;
  const id = Number(el.dataset.id);
  const next = fromQueue ? pages.nextHandoffItem(handoffQueue) : null;
  if (fromQueue && (app.tab !== 'tasks' || !pages.canSeeHandoffQueue(app.state) || !next || id !== next.task_id)) {
    toast('The next handoff changed. Check the queue again.', 'error');
    return;
  }
  const direct = findTask(id);
  const task = fromQueue ? { ...(direct || {}), id, title: next.title, status: next.task_status } : direct;
  if (!task) return;
  const returnFocus = fromQueue ? () => {
    const button = document.getElementById('handoff-queue-open');
    return button && !button.hidden && Number(button.dataset.id) === id
      ? button : document.getElementById('handoff-queue-title');
  } : () => el;
  return showHandoff(task, returnFocus);
}

function reviewAttentionOpener() {
  return document.getElementById('task-review-attention');
}

function sameReviewAttention(view) {
  return app.modal?.reviewAttention === view && app.tab === 'tasks' && app.viewerKey === view.key &&
    app.state?.room?.code === view.room && app.state?.viewer?.id === view.viewer;
}

function renderReviewAttention(view, focusTask = null) {
  const selector = '#modal-root [role="dialog"]';
  const scroll = sameReviewAttention(view) ? document.querySelector(selector)?.scrollTop : null;
  openModal(modals.reviewAttentionModal(view), { label: 'Reviews for me' });
  app.modal.reviewAttention = view;
  app.modal.returnFocus = reviewAttentionOpener;
  const dialog = document.querySelector(selector);
  if (dialog && scroll != null) dialog.scrollTop = scroll;
  if (focusTask && dialog) dialog.querySelector(`[data-action="review-attention-checkpoint"][data-task="${focusTask}"]`)?.focus();
}

async function fetchReviewAttention(view, reset = false) {
  if (!sameReviewAttention(view) || view.loading || (!reset && !view.nextAfter)) return;
  if (reset) {
    view.items = [];
    view.nextAfter = null;
  }
  const after = view.nextAfter;
  let focusTask = null;
  view.loading = true;
  view.error = false;
  renderReviewAttention(view);
  try {
    const data = await api('/handoffs/review-attention' + (after ? '?after=' + after : ''),
      { room: view.room, key: view.key });
    if (!sameReviewAttention(view)) return;
    let last = after || 0;
    if (!Array.isArray(data?.items) || data.items.length > 20 || !data.items.every((item) => {
      if (!Number.isSafeInteger(item?.task_id) || item.task_id <= last || typeof item.title !== 'string' ||
          !Number.isSafeInteger(item.revision) || item.revision < 1) return false;
      last = item.task_id;
      return true;
    }) || (data.next_after !== null && (data.items.length !== 20 || data.next_after !== last))) {
      throw new Error('Invalid review list.');
    }
    view.items.push(...data.items);
    view.nextAfter = data.next_after;
    if (after) focusTask = data.items[0]?.task_id;
  } catch (err) {
    if (!sameReviewAttention(view)) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo) {
      handleAuthLost(err);
      return;
    }
    view.error = true;
  } finally {
    if (sameReviewAttention(view)) {
      view.loading = false;
      renderReviewAttention(view, focusTask);
    }
  }
}

function openReviewAttention() {
  if (app.busy || app.tab !== 'tasks' || !app.state?.viewer?.id || !app.state?.room?.code) return;
  const view = { key: app.viewerKey, room: app.state.room.code, viewer: app.state.viewer.id,
    items: [], nextAfter: null, loading: false, error: false };
  renderReviewAttention(view);
  void fetchReviewAttention(view, true);
}

function openReviewAttentionCheckpoint(el) {
  const view = app.modal?.reviewAttention;
  if (app.busy || !view || !sameReviewAttention(view)) return;
  const id = Number(el.dataset.task), revision = Number(el.dataset.revision);
  const item = view.items.find((i) => i.task_id === id && i.revision === revision);
  if (!item) return;
  const task = findTask(id) || { id, title: item.title };
  void showHandoff(task, reviewAttentionOpener, null, revision);
}

function openInboxHandoff(el) {
  if (app.busy || app.tab !== 'inbox') return;
  const { state } = app;
  const id = Number(el.dataset.id);
  const item = state?.inbox?.items?.find((candidate) => candidate.id === id &&
    [candidate.sender_id, candidate.recipient_id].includes(state.viewer?.id));
  const notice = pages.reviewedHandoffNotice(item);
  if (!notice || !state.room?.code || !state.viewer?.id) {
    toast('That notice is no longer in your inbox.', 'error');
    return;
  }
  const task = findTask(notice.task_id) || { id: notice.task_id, title: `Task #${notice.task_id}` };
  return showHandoff(task, () => document.getElementById(`inbox-handoff-${id}`) || document.getElementById('inbox-title'), notice);
}

async function showHandoff(task, returnFocus, notice = null, reviewTarget = null) {
  const view = { task, viewer: app.state?.viewer?.id, room: app.state?.room?.code, draft: {}, issue: null, returnFocus, notice, reviewTarget };
  openModal(modals.handoffLoadingModal(), { wide: true, label: 'Task handoff' });
  app.modal.handoffView = view;
  app.modal.returnFocus = returnFocus;
  try { await loadHandoff(view); } catch (err) { setHandoffError(view, err, false); }
}

function captureHandoffDraft(view) {
  const dialog = document.querySelector('#modal-root [role="dialog"]');
  for (const form of dialog?.querySelectorAll('form[data-form]') || []) {
    const data = Object.fromEntries(new FormData(form));
    delete data.revision;
    delete data.task_id;
    if (form.dataset.form?.startsWith('task-handoff-')) Object.assign(view.draft, data);
  }
}

async function refreshHandoff() {
  const view = app.modal?.handoffView;
  if (!view || app.busy || !sameHandoff(view) || browserClaimAttempts.get(view)?.phase === 'checking') return;
  captureHandoffDraft(view);
  closeHandoffUpstream(false);
  app.busy = true;
  try { await loadHandoff(view); } catch (err) { setHandoffError(view, err, false); }
  finally { app.busy = false; }
}

function paintHandoffHistory(view, focus = false) {
  const pane = document.getElementById('handoff-history-pane');
  if (!pane || !sameHandoff(view) || !view.history) return;
  pane.hidden = false;
  pane.innerHTML = modals.handoffHistoryPane(view.history);
  const read = view.upstreamRead;
  if (read?.history === view.history) {
    read.opener = [...pane.querySelectorAll('[data-action="open-handoff-upstream"]')]
      .find((el) => el.dataset.checkpoint === String(read.checkpoint));
    read.opener?.setAttribute('aria-expanded', 'true');
  }
  document.querySelector('[data-action="task-handoff-history"]')?.setAttribute('aria-expanded', 'true');
  if (focus) pane.querySelector('#handoff-history-title')?.focus({ preventScroll: false });
}

async function fetchHandoffHistory(view, first = false) {
  const history = view.history;
  if (!history || history.busy || !sameHandoff(view)) return;
  history.busy = true;
  history.error = null;
  paintHandoffHistory(view, first);
  const params = new URLSearchParams({limit: '20'});
  if (history.nextBefore !== null) params.set('before', String(history.nextBefore));
  try {
    const res = await api(`${taskHandoffRoute(view)}/history?${params}`);
    if (!sameHandoff(view) || view.history !== history) return;
    if (history.latest === null) history.latest = res.current_revision;
    const known = new Set(history.entries.map((entry) => entry.revision));
    const added = (res.entries || []).filter((entry) => !known.has(entry.revision));
    history.entries.push(...added);
    history.nextBefore = res.next_before ?? null;
    history.busy = false;
    paintHandoffHistory(view);
    const revision = added[0]?.revision;
    if (first || revision == null) document.getElementById('handoff-history-title')?.focus({ preventScroll: true });
    else {
      const item = [...document.querySelectorAll('#handoff-history-pane article')].find((el) => el.dataset.handoffRevision === String(revision));
      const heading = item?.querySelector('h4');
      heading?.setAttribute('tabindex', '-1');
      heading?.focus();
    }
  } catch (err) {
    if (!sameHandoff(view) || view.history !== history) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo && app.viewerKey) {
      handleAuthLost(err);
      return;
    }
    history.error = err.message || 'Could not load checkpoint history.';
    history.busy = false;
    paintHandoffHistory(view, true);
  }
}

function showHandoffHistory() {
  const view = app.modal?.handoffView;
  if (!view || !sameHandoff(view) || !view.workflow) return;
  if (view.history) {
    document.getElementById('handoff-history-title')?.focus();
    return;
  }
  view.history = { entries: [], latest: null, nextBefore: null, busy: false, error: null };
  fetchHandoffHistory(view, true);
}

function closeHandoffHistory() {
  const view = app.modal?.handoffView;
  if (!view || !sameHandoff(view)) return;
  if (view.artifactRead?.historical) closeHandoffArtifact(false);
  if (view.upstreamRead?.history) closeHandoffUpstream(false);
  view.history = null;
  const pane = document.getElementById('handoff-history-pane');
  if (pane) {
    pane.hidden = true;
    pane.replaceChildren();
  }
  const opener = document.querySelector('[data-action="task-handoff-history"]');
  opener?.setAttribute('aria-expanded', 'false');
  opener?.focus();
}

function moreHandoffHistory() {
  const view = app.modal?.handoffView;
  if (view?.history && (view.history.nextBefore !== null || view.history.error)) fetchHandoffHistory(view);
}

function closeHandoffArtifact(restore = true) {
  const view=app.modal?.handoffView;
  if (!view || !sameHandoff(view) || !view.artifactRead) return;
  const read=view.artifactRead;
  view.artifactRead=null;
  const pane=document.getElementById('handoff-artifact-preview');
  if (pane) { pane.hidden=true; pane.replaceChildren(); }
  if (restore && read.opener?.isConnected) read.opener.focus({preventScroll:true});
}

async function openHandoffArtifact(el) {
  const view=app.modal?.handoffView;
  const pane=document.getElementById('handoff-artifact-preview');
  const revision=Number(el.dataset.checkpoint);
  const historical=Boolean(el.closest('[data-handoff-revision]'));
  if (!view || !sameHandoff(view) || !pane) return;
  const checkpoint=historical ? view.history?.entries.find((entry) => entry.revision===revision) : view.workflow?.checkpoint;
  const artifact=checkpoint?.artifact;
  if (checkpoint?.revision!==revision || !Number.isSafeInteger(artifact?.file_id) || artifact.file_id<1 ||
      !Number.isSafeInteger(artifact.revision) || artifact.revision<1) return;
  const key=app.viewerKey;
  const pending={opener:el,historical};
  view.artifactRead=pending;
  const stillOpen=()=>sameHandoff(view) && view.artifactRead===pending && app.viewerKey===key && pane.isConnected;
  const show=(content)=>{
    if (!stillOpen()) return;
    pane.hidden=false;
    pane.innerHTML=modals.handoffArtifactPreview({checkpoint:revision,...content});
    document.getElementById('handoff-artifact-preview-title')?.focus();
  };
  show({pending:true});
  try {
    const res=await api('/files/' + artifact.file_id + '?revision=' + artifact.revision, {room:view.room,key});
    const file=res?.file;
    if (file?.id!==artifact.file_id || file.revision!==artifact.revision || typeof file.text!=='string') {
      show({error:'The server did not return that exact attached revision.'}); return;
    }
    show({file});
  } catch (err) {
    if (!stillOpen()) return;
    if (err instanceof ApiError && err.status===401 && !app.demo) handleAuthLost(err);
    else show({error:err instanceof ApiError && err.status===404 ? 'The attached revision is no longer available.' :
      'Could not read the attached revision. Try again.'});
  }
}

function closeHandoffUpstream(restore = true) {
  const view = app.modal?.handoffView;
  if (!view || !sameHandoff(view) || !view.upstreamRead) return;
  const read = view.upstreamRead;
  view.upstreamRead = null;
  const pane = document.getElementById('handoff-upstream-preview');
  if (pane) { pane.hidden = true; pane.replaceChildren(); }
  read.opener?.setAttribute('aria-expanded', 'false');
  if (restore) {
    const focus = read.opener?.isConnected ? read.opener :
      document.getElementById('handoff-history-title') || document.querySelector('[data-action="task-handoff-history"]');
    focus?.focus({ preventScroll: true });
  }
}

function sameUpstreamRead(view, read, pane) {
  return sameHandoff(view) && view.upstreamRead === read && app.viewerKey === read.key &&
    (!read.history || read.history === view.history) && pane.isConnected;
}

async function openHandoffUpstream(el) {
  const view = app.modal?.handoffView;
  const pane = document.getElementById('handoff-upstream-preview');
  if (!view || !sameHandoff(view) || !pane) return;
  const revision = Number(el.dataset.checkpoint);
  const historical = Boolean(el.closest('#handoff-history-pane [data-handoff-revision]'));
  const history = historical ? view.history : null;
  const checkpoint = historical
    ? history?.entries.find((entry) => entry.revision === revision) : view.workflow?.checkpoint;
  if (!Number.isSafeInteger(revision) || revision < 1 || checkpoint?.revision !== revision) return;
  const source = modals.recordedHandoffPointer(checkpoint);
  if (!source || !Number.isSafeInteger(source.revision + 1)) return;
  if (view.upstreamRead?.opener === el && !view.upstreamRead.error) {
    pane.querySelector('#handoff-upstream-title')?.focus();
    return;
  }
  closeHandoffUpstream(false);
  const read = { opener: el, checkpoint: revision, source, history, key: app.viewerKey };
  view.upstreamRead = read;
  el.setAttribute('aria-expanded', 'true');
  pane.hidden = false;
  pane.innerHTML = '<div class="form-row"><h3 id="handoff-upstream-title" tabindex="-1">Upstream checkpoint</h3>' +
    '<button type="button" class="btn btn-ghost btn-sm" data-action="close-handoff-upstream">Close upstream preview</button></div>' +
    '<div id="handoff-upstream-result" aria-live="polite"></div>';
  const content = pane.querySelector('#handoff-upstream-result');
  const showError = (error) => {
    read.error = true;
    content.innerHTML = modals.handoffUpstreamResult({ error });
  };
  content.innerHTML = modals.handoffUpstreamResult({});
  pane.querySelector('#handoff-upstream-title').focus();
  try {
    const res = await api('/tasks/' + source.taskId + '/handoff/history?before=' + (source.revision + 1) + '&limit=1',
      { room: view.room, key: read.key });
    if (!sameUpstreamRead(view, read, pane)) return;
    const entry = Array.isArray(res?.entries) && res.entries.length === 1 ? res.entries[0] : null;
    if (res?.task_id !== source.taskId || entry?.revision !== source.revision ||
        typeof entry?.result !== 'string' || (entry.review != null && entry.review.revision !== source.revision)) {
      showError('The exact upstream checkpoint is no longer available.');
      return;
    }
    const candidate = entry.artifact;
    read.artifact = Number.isSafeInteger(candidate?.file_id) && candidate.file_id > 0 &&
      Number.isSafeInteger(candidate.revision) && candidate.revision > 0 ? candidate : null;
    content.innerHTML = modals.handoffUpstreamResult({ source, entry: { ...entry, artifact: read.artifact } });
  } catch (err) {
    if (!sameUpstreamRead(view, read, pane)) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo) handleAuthLost(err);
    else showError(err instanceof ApiError && (err.status === 403 || err.status === 404)
      ? 'The exact upstream checkpoint is no longer available.' : 'Could not read the upstream checkpoint. Try again.');
  }
}

async function openHandoffUpstreamFile(el) {
  const view = app.modal?.handoffView;
  const read = view?.upstreamRead;
  const pane = document.getElementById('handoff-upstream-file');
  if (!read?.artifact || !pane || !sameUpstreamRead(view, read, pane) || read.fileRead) return;
  const artifact = read.artifact;
  read.fileRead = true;
  el.setAttribute('aria-expanded', 'true');
  pane.hidden = false;
  pane.innerHTML = modals.handoffUpstreamFile({});
  const showError = (error) => {
    read.fileRead = false;
    pane.innerHTML = modals.handoffUpstreamFile({ error });
  };
  try {
    const res = await api('/files/' + artifact.file_id + '?revision=' + artifact.revision,
      { room: view.room, key: read.key });
    if (!sameUpstreamRead(view, read, pane)) return;
    const file = res?.file;
    if (file?.id !== artifact.file_id || file.revision !== artifact.revision || typeof file.text !== 'string') {
      showError('The exact upstream file revision is no longer available.');
      return;
    }
    pane.innerHTML = modals.handoffUpstreamFile({ file });
  } catch (err) {
    if (!sameUpstreamRead(view, read, pane)) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo) handleAuthLost(err);
    else showError(err instanceof ApiError && (err.status === 403 || err.status === 404)
      ? 'The exact upstream file revision is no longer available.' : 'Could not read the upstream file revision. Try again.');
  }
}

function currentBrowserClaim(view, attempt) {
  return sameHandoff(view) && browserClaimAttempts.get(view) === attempt &&
    app.viewerKey === attempt.key && view.task.id === attempt.task;
}

function applyBrowserClaimReceipt(view, attempt, data) {
  if (!currentBrowserClaim(view, attempt)) return false;
  const w = data?.workflow, lease = w?.lease, token = data?.lease_token;
  if (w?.task_id !== attempt.task || lease?.mine !== true || lease.holder_id !== view.viewer ||
      !Number.isSafeInteger(lease.epoch) || lease.epoch < 1 ||
      typeof token !== 'string' || !/^[a-f0-9]{64}$/.test(token)) {
    throw new Error('Unconfirmed claim response');
  }
  handoffTokens.set(attempt.task, { epoch: lease.epoch, token });
  browserClaimAttempts.delete(view);
  view.workflow = w;
  view.issue = null;
  renderHandoff(view);
  return true;
}

function showBrowserClaimCheck(view, attempt, message) {
  if (!currentBrowserClaim(view, attempt)) return;
  attempt.phase = 'unknown';
  view.issue = message ? { stale: false, message } : null;
  renderHandoff(view);
  document.getElementById('handoff-check-claim')?.focus({ preventScroll: true });
}

async function claimHandoff(form) {
  const view = app.modal?.handoffView;
  if (!view || app.busy || !sameHandoff(view) || view.issue?.stale || browserClaimAttempts.has(view)) return;
  if (app.demo || !app.viewerKey || typeof globalThis.crypto?.getRandomValues !== 'function') {
    return submitHandoff('claim', form);
  }
  let receipt;
  try {
    receipt = Array.from(globalThis.crypto.getRandomValues(new Uint8Array(32)),
      (n) => n.toString(16).padStart(2, '0')).join('');
  } catch {
    return submitHandoff('claim', form);
  }
  captureHandoffDraft(view);
  const attempt = { key: app.viewerKey, task: view.task.id, receipt, phase: 'sending' };
  browserClaimAttempts.set(view, attempt);
  app.busy = true;
  view.issue = null;
  renderHandoff(view);
  try {
    const data = await api(`${taskHandoffRoute(view)}/claim`, { method: 'POST',
      room: view.room, key: attempt.key, body: { receipt: attempt.receipt }, rejectRedirect: true });
    if (applyBrowserClaimReceipt(view, attempt, data)) {
      void refreshHandoffQueue({ afterWrite: true });
      toast('Resume slot claimed.');
    }
  } catch (err) {
    if (!currentBrowserClaim(view, attempt)) return;
    if (err instanceof ApiError && err.status > 0 && err.status < 500) {
      browserClaimAttempts.delete(view);
      setHandoffError(view, err, true);
    } else {
      showBrowserClaimCheck(view, attempt);
    }
  } finally {
    app.busy = false;
  }
}

async function checkBrowserClaim() {
  const view = app.modal?.handoffView;
  if (!view || app.busy) return;
  const attempt = browserClaimAttempts.get(view);
  if (!attempt || attempt.phase !== 'unknown' || !currentBrowserClaim(view, attempt)) return;
  captureHandoffDraft(view);
  // This is an explicit read, not a room write. The local phase fences
  // duplicates without blocking the next dialog while the reply is pending.
  attempt.phase = 'checking';
  view.issue = null;
  renderHandoff(view);
  try {
    const data = await api(`${taskHandoffRoute(view)}/check-claim-attempt`, { method: 'POST',
      room: view.room, key: attempt.key, body: { receipt: attempt.receipt }, rejectRedirect: true });
    if (applyBrowserClaimReceipt(view, attempt, data)) toast('Confirmed this tab’s original resume slot.');
  } catch (err) {
    if (!currentBrowserClaim(view, attempt)) return;
    if (err instanceof ApiError && err.status === 401 &&
        ['That API key is not valid.', 'That API key belongs to a different room.'].includes(err.jsonError)) {
      browserClaimAttempts.delete(view);
      handleAuthLost(err);
    } else if (err instanceof ApiError && err.status === 404) {
      browserClaimAttempts.delete(view);
      view.issue = { stale: true, message: 'No live receipt was found for this claim. Refresh latest before trying again.' };
      renderHandoff(view);
      document.querySelector('[data-action="task-handoff-refresh"]')?.focus({ preventScroll: true });
    } else {
      showBrowserClaimCheck(view, attempt, 'Could not confirm the original claim. Try checking again; no new claim was made.');
    }
  }
}

async function submitHandoff(action, form) {
  const view = app.modal?.handoffView;
  if (!view || app.busy || !sameHandoff(view) || view.issue?.stale) return;
  captureHandoffDraft(view);
  const value = (name) => new FormData(form).get(name) ?? '';
  const body = {};
  const auth = handoffTokens.get(view.task.id);
  if (['renew', 'release', 'checkpoint'].includes(action)) {
    if (!auth || auth.epoch !== view.workflow?.lease?.epoch) {
      setHandoffError(view, new Error('This browser no longer holds the resume slot. Refresh latest.'), false);
      return;
    }
    Object.assign(body, { epoch: auth.epoch, lease_token: auth.token });
  }
  if (action === 'enable') {
    Object.assign(body, { brief: value('brief'), reviewer: value('reviewer') || undefined });
    const raw = value('prerequisite_task_id');
    if (raw !== '') {
      const id = Number(raw);
      if (!/^[1-9]\d*$/.test(raw) || !Number.isSafeInteger(id) || id === view.task.id ||
          !view.prerequisiteChoices?.items?.some((item) => item.task_id === id)) {
        setHandoffError(view, new Error('Choose another task with an enabled handoff as the prerequisite.'), false);
        return;
      }
      body.prerequisite_task_id = id;
    }
  }
  if (action === 'checkpoint') {
    Object.assign(body, { expected_revision: view.workflow.revision,
      result: value('result'), next: value('next'), blocker: value('blocker') || undefined, evidence: value('evidence') || undefined });
    const rawFile=value('artifact_file_id'), rawRev=value('artifact_revision');
    if (rawFile!=='' || rawRev!=='') {
      const fileId=Number(rawFile), revision=Number(rawRev);
      if (!Number.isSafeInteger(fileId) || fileId<1 || !Number.isSafeInteger(revision) || revision<1 ||
          !app.state.files?.some((f) => f.id===fileId)) {
        setHandoffError(view, new Error('Choose a shared file and enter its exact positive revision, or leave both attachment fields empty.'), false);
        return;
      }
      body.artifact={file_id:fileId,revision};
    }
  }
  if (action === 'review') Object.assign(body, { expected_revision: view.workflow.revision, verdict: value('verdict'), note: value('note') });
  if (action === 'replace-reviewer') {
    if (app.state?.viewer?.role !== 'owner' || view.workflow?.capabilities?.replace_reviewer !== true) return;
    Object.assign(body, { expected_revision: Number(value('revision')), reviewer_id: value('replacement_reviewer_id') });
  }

  const limits = { brief: 8000, result: 4000, next: 4000, blocker: 4000, evidence: 4000, note: 4000 };
  const tooLarge = Object.keys(limits).find((name) => typeof body[name] === 'string'
    && new TextEncoder().encode(body[name]).length > limits[name]);
  if (tooLarge) {
    setHandoffError(view, new Error(`${tooLarge === 'brief' ? 'Exact brief' : 'This field'} must fit within ${limits[tooLarge]} UTF-8 bytes. Shorten it and try again.`), false);
    return;
  }
  app.busy = true;
  try {
    const res = await api(`${taskHandoffRoute(view)}/${action}`, { method: 'POST', body });
    if (app.state?.viewer?.id !== view.viewer || app.state?.room?.code !== view.room) return;
    void refreshHandoffQueue({ afterWrite: true });
    if (res.lease_token && res.workflow?.lease?.mine) {
      handoffTokens.set(view.task.id, { epoch: res.workflow.lease.epoch, token: res.lease_token });
    } else if (action === 'release') {
      handoffTokens.delete(view.task.id);
    }
    if (!sameHandoff(view)) return;
    view.workflow = res.workflow;
    view.issue = null;
    if (action === 'checkpoint') for (const name of ['result','next','blocker','evidence','artifact_file_id','artifact_revision']) delete view.draft[name];
    if (action === 'review') for (const name of ['verdict','note']) delete view.draft[name];
    if (action === 'replace-reviewer') delete view.draft.replacement_reviewer_id;
    if (action === 'enable') for (const name of ['brief','reviewer','prerequisite_task_id']) delete view.draft[name];
    renderHandoff(view);
    toast({
      enable: 'Task handoff enabled.', claim: 'Resume slot claimed.', renew: 'Resume slot renewed.',
      release: 'Resume slot released.', checkpoint: 'Checkpoint saved.', review: 'Review saved.',
      'replace-reviewer': 'Replacement reviewer assigned.',
    }[action]);
  } catch (err) {
    setHandoffError(view, err, true);
  } finally {
    app.busy = false;
  }
}

// Meeting history is fetched only from this authenticated dialog.
function currentMeetingHistory(view) {
  return app.modal?.meetingHistory === view && app.viewerKey === view.key &&
    app.state?.viewer?.id === view.viewer && app.state?.room?.code === view.room;
}

function paintMeetingHistory(view, focusId) {
  openModal(modals.meetingHistoryModal(view, app.state?.viewer?.role === 'owner'), { wide: true, label: 'Meeting history' });
  app.modal.meetingHistory = view;
  app.modal.returnFocus = () => document.getElementById('meeting-history-open');
  document.getElementById(focusId || 'meeting-history-query')?.focus({ preventScroll: true });
}

function keepMeetingSearchDraft(view) {
  const query = document.getElementById('meeting-history-query');
  if (query) view.draft = query.value;
}

function openMeetingHistory() {
  if (app.tab !== 'today' || !app.viewerKey || !app.state?.viewer?.id || !app.state?.room?.code) return;
  const view = { key: app.viewerKey, room: app.state.room.code, viewer: app.state.viewer.id,
    zone: app.state.room.timezone, draft: '', query: '', meetings: [], next: null, detail: null };
  paintMeetingHistory(view);
  void loadMeetingHistory(view);
}

async function loadMeetingHistory(view, cursor = null) {
  if (!currentMeetingHistory(view)) return;
  const detail = view.detail;
  const epoch = {};
  view.epoch = epoch;
  view.retryCursor = cursor;
  view.error = '';
  view.loading = true;
  keepMeetingSearchDraft(view);
  paintMeetingHistory(view, detail ? 'meeting-history-detail' : undefined);
  const current = () => currentMeetingHistory(view) && view.epoch === epoch && detail === view.detail;
  const params = new URLSearchParams({ limit: '20' });
  if (!detail && view.query) params.set('q', view.query);
  if (cursor != null) params.set(detail ? 'after' : 'before', String(cursor));
  const path = detail ? `/meetings/history/${encodeURIComponent(detail.seed.key)}` : '/meetings/history';
  const merge = (oldRows, newRows, key) => {
    const ids = new Set(oldRows.map((row) => row[key]));
    return oldRows.concat(newRows.filter((row) => {
      if (ids.has(row[key])) return false;
      ids.add(row[key]); return true;
    }));
  };
  try {
    const out = await api(`${path}?${params}`, { key: view.key, room: view.room });
    if (!current()) return;
    const next = detail ? out?.next_after : out?.next_before;
    const rows = detail ? out?.updates : out?.meetings;
    if (!Array.isArray(rows) || (detail && out.meeting?.key !== detail.seed.key)) throw new Error('Unexpected history response.');
    if (detail) {
      detail.meeting = out.meeting;
      detail.updates = merge(cursor == null ? [] : detail.updates, rows, 'id');
      detail.next = next != null && String(next) !== String(cursor) ? next : null;
    } else {
      view.meetings = merge(cursor == null ? [] : view.meetings, rows, 'key');
      view.next = next != null && String(next) !== String(cursor) ? next : null;
    }
  } catch (error) {
    if (!current()) return;
    if (error instanceof ApiError && error.status === 401 && !app.demo &&
        ['That API key is not valid.', 'That API key belongs to a different room.'].includes(error.jsonError)) {
      handleAuthLost(error);
      return;
    }
    view.error = 'Could not load meeting history. Try again.';
  } finally {
    if (current()) {
      keepMeetingSearchDraft(view);
      view.loading = false;
      paintMeetingHistory(view, detail ? 'meeting-history-detail' : undefined);
    }
  }
}

function attentionIdentity(view) {
  return app.tab === 'inbox' && app.viewerKey === view.key &&
    app.state?.viewer?.id === view.viewer && app.state?.room?.code === view.room;
}

function currentAttention(view) {
  return app.modal?.inboxAttention === view && attentionIdentity(view);
}

function paintAttention(view, focusId) {
  if (!attentionIdentity(view)) return;
  openModal(modals.inboxAttentionModal(view, nowMs()), { wide: true, label: 'Open inbox review' });
  app.modal.inboxAttention = view;
  app.modal.returnFocus = () => document.getElementById('inbox-attention-open');
  const groupId = view.group === 'requests' ? 'inbox-attention-requests' : 'inbox-attention-heads-up';
  (document.getElementById(focusId || groupId) || document.getElementById(groupId))?.focus({ preventScroll: true });
}

async function loadAttention(view, after = null, focusId) {
  if (!currentAttention(view) || view.saving) return;
  const epoch = {};
  const group = view.group;
  view.epoch = epoch;
  view.retryCursor = after;
  view.loading = true;
  view.error = '';
  paintAttention(view, focusId);
  const current = () => currentAttention(view) && view.epoch === epoch && view.group === group;
  try {
    const params = new URLSearchParams({ group, limit: '20' });
    if (after != null) params.set('after', String(after));
    const data = await api(`/inbox/attention?${params}`, { key: view.key, room: view.room });
    if (!current()) return;
    if (!Array.isArray(data?.items) || !['requests', 'heads_up', 'total'].every((n) =>
      Number.isSafeInteger(data.counts?.[n]) && data.counts[n] >= 0)) throw new Error('Unexpected inbox response.');
    const ids = new Set((after == null ? [] : view.items).map((item) => item.id));
    const items = data.items.filter((item) => {
      if (!Number.isSafeInteger(item.id) || item.id < 1 || item.status !== 'open' ||
          item.recipient_id !== view.viewer || (item.type === 'heads_up') !== (group === 'heads_up') || ids.has(item.id)) return false;
      ids.add(item.id);
      return true;
    });
    view.items = (after == null ? [] : view.items).concat(items);
    view.counts = data.counts;
    view.next = Number.isSafeInteger(data.next_after) && data.next_after > (after ?? 0) ? data.next_after : null;
  } catch (err) {
    if (!current()) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo &&
        ['That API key is not valid.', 'That API key belongs to a different room.'].includes(err.jsonError)) {
      handleAuthLost(err);
      return;
    }
    view.error = 'Could not load open inbox items. Try again.';
  } finally {
    if (current()) {
      view.loading = false;
      paintAttention(view, view.error ? 'inbox-attention-retry' : focusId);
    }
  }
}

function attentionItem(view, id) {
  return view.items.find((item) => item.id === id && item.status === 'open' && item.recipient_id === view.viewer);
}

async function handleAttentionItem(view, id) {
  if (!currentAttention(view) || view.loading || view.saving || !attentionItem(view, id)) return;
  view.saving = true;
  view.error = '';
  paintAttention(view);
  try {
    await api(`/inbox/${id}`, { method: 'PATCH', body: {}, key: view.key, room: view.room });
    if (!attentionIdentity(view)) return;
    // Reuse the ordinary inbox response and its exact navigation count.
    const scope = inboxScope();
    const inbox = scope
      ? await requestInbox(scope, inboxRequestSerial + 1).then(() => activeInboxConnection(scope) ? scope.inbox : null)
      : await api('/inbox', { key: view.key, room: view.room }).catch(() => null);
    if (!attentionIdentity(view) || (scope && !activeInboxConnection(scope))) return;
    if (inbox) {
      app.state.inbox = inbox;
      renderAll();
    }
    if (!currentAttention(view)) return;
    view.items = view.items.filter((item) => item.id !== id);
    toast('Marked handled.');
  } catch (err) {
    view.saving = false;
    if (currentAttention(view)) {
      if (err instanceof ApiError && err.status === 401 && !app.demo &&
          ['That API key is not valid.', 'That API key belongs to a different room.'].includes(err.jsonError)) {
        handleAuthLost(err);
        return;
      }
      view.error = 'Could not mark this item handled. Refresh the list before trying again.';
      view.retryCursor = null;
      paintAttention(view, 'inbox-attention-retry');
    }
    return;
  } finally {
    view.saving = false;
  }
  if (currentAttention(view)) void loadAttention(view);
}

function currentInboxAnswer(view) {
  return app.modal?.inboxAnswer === view && attentionIdentity(view);
}

function paintInboxAnswer(view) {
  if (!attentionIdentity(view)) return;
  openModal(modals.inboxAnswerModal(view), { label: 'Private inbox answer' });
  app.modal.inboxAnswer = view;
  app.modal.returnFocus = () => {
    if (!attentionIdentity(view)) return null;
    if (view.parent) {
      paintAttention(view.parent, view.completed ? undefined : view.openerId);
      if (view.completed) void loadAttention(view.parent);
      return document.activeElement;
    }
    return document.getElementById(view.openerId) ||
      document.querySelector(`#inbox-received-rows [data-inbox-item-id="${view.item.id}"]`) ||
      document.getElementById('inbox-attention-open');
  };
}

function openInboxAnswer(el) {
  if (app.tab !== 'inbox' || !app.viewerKey || app.busy) return;
  const { viewer, room, inbox } = app.state || {};
  const id = Number(el.dataset.id);
  if (!viewer?.id || !room?.code || !Number.isSafeInteger(id) || id < 1) return;
  const parent = el.dataset.source === 'attention' ? app.modal?.inboxAttention : null;
  let item;
  if (parent) {
    if (!currentAttention(parent) || parent.loading || parent.saving) return;
    item = attentionItem(parent, id);
  } else {
    if (app.modal || el.dataset.source !== 'received' || !el.closest('#inbox-received-rows')) return;
    item = inbox?.items?.find((i) => i.id === id);
  }
  if (!pages.canAnswerInboxItem(item, viewer.id)) return;
  paintInboxAnswer({ item, parent, openerId: el.id, key: app.viewerKey, room: room.code,
    viewer: viewer.id, draft: '', saving: false, blocked: false });
}

async function submitInboxAnswer(form) {
  const view = app.modal?.inboxAnswer;
  if (!view || !currentInboxAnswer(view) || view.saving || view.blocked) return;
  view.draft = String(new FormData(form).get('note') ?? '');
  // Match the existing Rust note contract: Unicode whitespace at the edges,
  // and at most 2,000 Unicode scalar values rather than UTF-16 code units.
  const note = view.draft.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '');
  if (!note || [...note].length > 2000) {
    view.error = 'Enter a private answer of 1–2,000 characters.';
    paintInboxAnswer(view);
    return;
  }
  view.saving = true;
  view.error = '';
  paintInboxAnswer(view);
  try {
    const data = await api(`/inbox/${view.item.id}`, {
      method: 'PATCH', body: { note }, room: view.room, key: view.key, rejectRedirect: true,
    });
    if (!currentInboxAnswer(view)) return;
    const saved = data?.item;
    if (saved?.id !== view.item.id || saved.recipient_id !== view.viewer ||
        saved.sender_id !== view.item.sender_id || saved.type !== view.item.type || saved.status !== 'resolved') {
      throw new Error('Unconfirmed response');
    }
    const answered = saved.resolution === note;
    view.completed = true;
    if (view.parent) view.parent.items = view.parent.items.filter((item) => item.id !== saved.id);
    // Refresh only the Inbox rows/count; leave the unrelated New item draft
    // and current dialog intact, even when the network read is delayed.
    const scope = inboxScope();
    if (scope) {
      await requestInbox(scope, inboxRequestSerial + 1);
      if (!currentInboxAnswer(view) || !activeInboxConnection(scope)) return;
      paintRestoredInbox(scope);
    }
    if (!answered) {
      view.saving = false;
      view.blocked = true;
      view.error = 'This item was already handled. Your answer was not saved; your text is still here.';
      paintInboxAnswer(view);
      return;
    }
    closeModal();
    toast('Your private answer is on the original item.');
  } catch (err) {
    if (!currentInboxAnswer(view)) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo &&
        ['That API key is not valid.', 'That API key belongs to a different room.'].includes(err.jsonError)) {
      handleAuthLost(err);
      return;
    }
    view.saving = false;
    view.error = 'The answer was not confirmed. Your text is still here. Retrying uses the same item, not a new message.';
    paintInboxAnswer(view);
  }
}

function currentChatTaskSource(view) {
  return app.modal?.chatTaskSource === view && app.tab === (view.create ? 'chat' : 'tasks') &&
    app.viewerKey === view.key && app.state?.room?.code === view.room &&
    app.state?.viewer?.id === view.viewer && (!view.create || app.state.viewer.role === 'owner');
}

function paintChatTaskSource(view) {
  openModal(modals.chatTaskSourceModal(view, nowMs(), app.state.room.members || []),
    { wide: true, label: view.create ? 'Create task from message' : 'Source message' });
  app.modal.chatTaskSource = view;
  app.modal.returnFocus = () => document.getElementById(view.focusId) || els.main;
}

async function openChatTaskSource(id, create, focusId) {
  if (app.busy || !app.viewerKey || !app.state?.viewer?.id || !app.state?.room?.code) return;
  const view = { id, create, focusId, loading: true, key: app.viewerKey,
    room: app.state.room.code, viewer: app.state.viewer.id };
  paintChatTaskSource(view);
  try {
    const data = await api(`/messages/${id}`, { key: view.key, room: view.room });
    if (!currentChatTaskSource(view)) return;
    if (data?.message?.id === id && ui.eligibleChatTaskSource(data.message)) view.message = data.message;
  } catch (error) {
    if (!currentChatTaskSource(view)) return;
    if (error instanceof ApiError && error.status === 401 && !app.demo &&
        ['That API key is not valid.', 'That API key belongs to a different room.'].includes(error.jsonError)) {
      handleAuthLost(error);
      return;
    }
  } finally {
    if (currentChatTaskSource(view)) {
      view.loading = false;
      paintChatTaskSource(view);
    }
  }
}

function sameMeetingTaskSession(view) {
  return app.viewerKey === view.key && app.state?.room?.code === view.room &&
    app.state?.viewer?.id === view.viewer;
}

function currentMeetingTaskSource(view) {
  return app.modal?.meetingTaskSource === view && sameMeetingTaskSession(view);
}

function paintMeetingTaskSource(view) {
  openModal(modals.meetingTaskSourceModal(view, app.state.room.members || []), {
    wide: true, label: view.history ? 'Create task from update' : 'Original meeting update',
  });
  app.modal.meetingTaskSource = view;
  app.modal.returnFocus = () => {
    if (!sameMeetingTaskSession(view)) return null;
    if (view.history && !view.created) {
      paintMeetingHistory(view.history, view.focusId);
    } else if (view.handoff) {
      renderHandoff(view.handoff);
      return document.getElementById(view.focusId);
    } else {
      return document.getElementById(view.focusId);
    }
    return null;
  };
}

async function viewTaskMeetingSource(task, focusId, handoff) {
  const id = task?.source_meeting_update_id;
  if (!Number.isSafeInteger(id) || id < 1 || app.busy || !app.viewerKey ||
      !app.state?.viewer?.id || !app.state?.room?.code) return;
  if (handoff) captureHandoffDraft(handoff);
  const view = { id, focusId, handoff, loading: true, key: app.viewerKey,
    room: app.state.room.code, viewer: app.state.viewer.id };
  paintMeetingTaskSource(view);
  try {
    const out = await api(`/tasks/${encodeURIComponent(task.id)}/meeting-source`, { key: view.key, room: view.room });
    if (!currentMeetingTaskSource(view)) return;
    const src = out?.source;
    if (src?.id === id && typeof src.body === 'string' && typeof src.author === 'string' &&
        typeof src.at === 'string' && /^[ar][1-9]\d*$/.test(src.meeting?.key || '')) view.source = src;
  } catch (err) {
    if (currentMeetingTaskSource(view) && err instanceof ApiError && err.status === 401 && !app.demo) {
      handleAuthLost(err);
      return;
    }
  } finally {
    if (currentMeetingTaskSource(view)) {
      view.loading = false;
      paintMeetingTaskSource(view);
    }
  }
}

// Binary attachment bodies stay outside the text-file API and are never rendered.
const MAX_ROOM_ATTACHMENT = 512 * 1024;

function sameAttachmentIdentity(view) {
  return app.viewerKey === view.key && app.state?.room?.code === view.room &&
    app.state?.viewer?.id === view.viewer && app.tab === 'files';
}

function currentAttachments(view) {
  return sameAttachmentIdentity(view) && app.modal?.attachments === view;
}

function paintAttachments(view) {
  openModal(modals.attachmentsModal(view), { wide: true, label: 'Binary attachments' });
  app.modal.attachments = view;
  app.modal.returnFocus = () => document.getElementById('room-attachments-open');
}

function attachmentRow(value) {
  return Number.isSafeInteger(value?.id) && value.id > 0 && typeof value.name === 'string' &&
    Number.isSafeInteger(value.size) && value.size > 0 && value.size <= MAX_ROOM_ATTACHMENT &&
    (value.author_id === null || typeof value.author_id === 'string');
}

async function loadAttachments(view) {
  view.loading = true;
  paintAttachments(view);
  try {
    const result = await api('/attachments', view);
    if (!currentAttachments(view)) return;
    if (!Array.isArray(result?.attachments) || !result.attachments.every(attachmentRow)) {
      throw new Error('Unexpected attachment list.');
    }
    view.items = result.attachments;
  } catch (err) {
    if (currentAttachments(view)) {
      if (err instanceof ApiError && err.status === 401 && !app.demo) handleAuthLost(err);
      else view.error = err.message || 'Could not list attachments.';
    }
  } finally {
    if (currentAttachments(view)) {
      view.loading = false;
      paintAttachments(view);
    }
  }
}

function openAttachments() {
  const viewer = app.state?.viewer, room = app.state?.room?.code, key = app.viewerKey;
  if (app.tab !== 'files' || !viewer?.id || !room || !key) return;
  void loadAttachments({ room, key, viewer: viewer.id, owner: viewer.role === 'owner' });
}

function attachmentResponseUrl(view, path = '') {
  return '/api/v1/attachments' + path + '?room=' + encodeURIComponent(view.room);
}

async function binaryFetch(view, path = '', options = {}) {
  let response;
  try {
    response = await fetch(attachmentResponseUrl(view, path), {
      ...options, cache: 'no-store', redirect: 'error', credentials: 'same-origin',
      headers: { Authorization: `Bearer ${view.key}`, ...(options.headers || {}) },
    });
  } catch {
    throw new ApiError('Could not reach this OpenMoot server.');
  }
  if (!response.ok) {
    const body = await response.json().catch(() => null);
    throw new ApiError(typeof body?.error === 'string' ? body.error : 'The attachment request did not complete.', response.status);
  }
  return response;
}

async function uploadRoomAttachment(form) {
  const view = app.modal?.attachments;
  if (!view || !currentAttachments(view) || view.busy || view.loading) return;
  const file = form.elements.file?.files?.[0];
  if (!file || file.size < 1 || file.size > MAX_ROOM_ATTACHMENT) {
    view.error = 'Choose a non-empty attachment no larger than 512 KiB.';
    paintAttachments(view);
    return;
  }
  view.busy = true;
  view.error = '';
  paintAttachments(view);
  try {
    const response = await binaryFetch(view, '', {
      method: 'POST', body: file,
      headers: { 'Content-Type': 'application/octet-stream', 'X-OpenMoot-Attachment-Name': encodeURIComponent(file.name) },
    });
    if (response.status !== 201 || !attachmentRow((await response.json())?.attachment)) {
      throw new Error('The server did not confirm that the attachment was saved.');
    }
    if (!currentAttachments(view)) return;
    toast('Attachment uploaded.');
    view.busy = false;
    void loadAttachments(view);
  } catch (err) {
    if (!currentAttachments(view)) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo) { handleAuthLost(err); return; }
    view.busy = false;
    view.error = err.message || 'Could not upload the attachment.';
    paintAttachments(view);
  }
}

async function downloadRoomAttachment(button) {
  const view = app.modal?.attachments;
  if (!view || !currentAttachments(view) || view.busy) return;
  const id = Number(button.dataset.id);
  const item = view.items?.find((row) => row.id === id);
  if (!item) return;
  button.disabled = true;
  try {
    const response = await binaryFetch(view, `/${id}/download`);
    // Do not assume an authenticated gateway supplied a valid attachment response.
    if (!currentAttachments(view)) return;
    if (response.headers.get('content-type') !== 'application/octet-stream' ||
        !/^attachment(?:;|$)/i.test(response.headers.get('content-disposition') || '') ||
        response.headers.get('x-content-type-options') !== 'nosniff') {
      throw new Error('The server did not return a download-only file of the expected size.');
    }
    const length = response.headers.get('content-length');
    if (length != null && Number(length) !== item.size) throw new Error('Unexpected attachment size.');
    const reader = response.body?.getReader();
    if (!reader) throw new Error('This browser cannot read the attachment stream.');
    const bytes = new Uint8Array(item.size);
    let used = 0, finished = false;
    try {
      while (currentAttachments(view)) {
        const { value, done } = await reader.read();
        if (done) { finished = true; break; }
        if (used + value.length > bytes.length) throw new Error('Unexpected attachment size.');
        bytes.set(value, used);
        used += value.length;
      }
    } finally {
      if (!finished) void reader.cancel().catch(() => {});
      reader.releaseLock();
    }
    if (!currentAttachments(view)) return;
    if (!finished || used !== item.size) throw new Error('Unexpected attachment size.');
    const url = URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' }));
    const link = document.createElement('a');
    link.href = url;
    link.download = `openmoot-attachment-${id}.bin`;
    document.body.appendChild(link);
    try { link.click(); }
    finally {
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
    }
  } catch (err) {
    if (!currentAttachments(view)) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo) handleAuthLost(err);
    else toast(err.message || 'Could not download the attachment.', 'error');
  } finally {
    if (currentAttachments(view)) button.disabled = false;
  }
}

function confirmRemoveAttachment(el) {
  const view = app.modal?.attachments;
  const id = Number(el.dataset.id);
  const item = view?.items?.find((row) => row.id === id);
  if (!view || !currentAttachments(view) || !item || (!view.owner && item.author_id !== view.viewer)) return;
  openModal(modals.confirmModal({
    title: 'Remove attachment?', message: `Remove "${item.name}" for all room members? This cannot be undone here.`,
    submitLabel: 'Remove attachment', form: 'confirm-remove-room-attachment',
  }), { label: 'Remove attachment' });
  app.modal.attachmentRemoval = { view, id };
}

async function removeRoomAttachment() {
  const dialog = app.modal;
  const pending = dialog?.attachmentRemoval;
  if (!pending || pending.busy || !sameAttachmentIdentity(pending.view)) return;
  pending.busy = true;
  const { view, id } = pending;
  const current = () => app.modal === dialog && sameAttachmentIdentity(view);
  try {
    const result = await api(`/attachments/${id}`, { ...view, method: 'DELETE' });
    if (!current()) return;
    if (result?.ok !== true || result.removed !== id) throw new Error('The server did not confirm this removal.');
    view.error = '';
    toast('Attachment removed.');
    void loadAttachments(view);
  } catch (err) {
    if (!current()) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo) { handleAuthLost(err); return; }
    toast(err.message || 'Could not remove the attachment.', 'error');
  } finally {
    pending.busy = false;
  }
}

// Static meeting images are room-authorized, generated derivatives only.
function meetingPngScope() {
  const state = app.state, open = state?.today?.open;
  if (app.tab !== 'today' || !app.viewerKey || !state?.viewer?.id || !state?.room?.code ||
      state.today?.png_enabled !== true || open?.kind !== 'meeting' || !/^[ar][1-9]\d*$/.test(open.key)) return null;
  return { room: state.room.code, key: app.viewerKey, viewer: state.viewer.id, meeting: open.key,
    canWrite: state.viewer.role === 'owner' || open.display?.host_id === state.viewer.id, image: open.png };
}

function sameMeetingPngScope(scope, { write = false } = {}) {
  const current = meetingPngScope();
  return current?.room === scope.room && current?.key === scope.key &&
    current?.viewer === scope.viewer && current?.meeting === scope.meeting &&
    (!write || current.canWrite);
}

function meetingPngPath(scope) {
  return '/meeting/' + encodeURIComponent(scope.meeting) + '/display/png';
}

function meetingPngDescriptor(image) {
  return Number.isSafeInteger(image?.generation) && image.generation > 0 &&
    Number.isSafeInteger(image.attachment_id) && image.attachment_id > 0 &&
    Number.isSafeInteger(image.size) && image.size > 0 && image.size <= MAX_ROOM_ATTACHMENT;
}

async function selectMeetingPng() {
  const scope = meetingPngScope();
  if (!scope?.canWrite) return;
  openModal(modals.meetingPngPublishModal({ loading: true }), { label: 'Publish a meeting PNG' });
  const pending = app.modal;
  try {
    const result = await api('/attachments', scope);
    if (app.modal !== pending || !sameMeetingPngScope(scope,{write:true})) return;
    if (!Array.isArray(result?.attachments) || !result.attachments.every(attachmentRow)) {
      throw new Error('Unexpected attachment list.');
    }
    openModal(modals.meetingPngPublishModal({ items: result.attachments }), { label: 'Publish a meeting PNG' });
    app.modal.meetingPng = { scope, ids: new Set(result.attachments.map((row) => row.id)) };
    document.getElementById('meeting-png-source')?.focus({preventScroll:true});
  } catch (err) {
    if (app.modal !== pending || !sameMeetingPngScope(scope,{write:true})) return;
    closeModal();
    if (err instanceof ApiError && err.status === 401 && !app.demo) handleAuthLost(err);
    else toast(err.message || 'Could not list meeting attachments.', 'error');
  }
}

async function publishMeetingPng(form) {
  const dialog = app.modal, view = dialog?.meetingPng;
  const selected = Number(form.elements.attachment.value);
  if (!view || view.busy || !view.ids.has(selected) || !sameMeetingPngScope(view.scope,{write:true})) return;
  view.busy = true;
  const submit = form.querySelector('button[type="submit"]');
  const issue = document.getElementById('meeting-png-issue');
  issue.hidden = true;
  submit.disabled = true;
  const current = () => app.modal === dialog && sameMeetingPngScope(view.scope,{write:true});
  try {
    const result = await api(meetingPngPath(view.scope), { ...view.scope, method:'PUT', body:{attachment_id:selected} });
    if (!current()) return;
    if (!meetingPngDescriptor(result?.png) || result.png.attachment_id !== selected) {
      throw new Error('The server did not confirm the requested image.');
    }
    closeModal();
    await refreshState();
    if (sameMeetingPngScope(view.scope)) {
      renderAll();
      toast('Meeting image published.');
    }
  } catch (err) {
    if (!current()) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo) { handleAuthLost(err); return; }
    issue.textContent = err.status === 422 ? 'That attachment could not be used as a static PNG.' :
      (err.message || 'The meeting image was not published.');
    issue.hidden = false;
  } finally {
    view.busy = false;
    if (current()) submit.disabled = false;
  }
}

function confirmMeetingPngClear() {
  const scope = meetingPngScope();
  if (!scope?.canWrite) return;
  openModal(modals.confirmModal({ title:'Clear meeting image?',
    message:'This clears the current meeting image and cancels a pending publish for this screen. The source attachment and text stay.',
    form:'confirm-clear-meeting-png',submitLabel:'Clear image' }), { label:'Clear meeting image' });
  app.modal.clearMeetingPng = { scope, busy:false };
}

async function clearMeetingPng() {
  const dialog = app.modal, pending = dialog?.clearMeetingPng;
  if (!pending || pending.busy || !sameMeetingPngScope(pending.scope,{write:true})) return;
  pending.busy = true;
  const current = () => app.modal === dialog && sameMeetingPngScope(pending.scope,{write:true});
  try {
    const result = await api(meetingPngPath(pending.scope), { ...pending.scope, method:'DELETE' });
    if (!current()) return;
    if (result?.png !== null) throw new Error('The server did not confirm the image was cleared.');
    closeModal();
    await refreshState();
    if (sameMeetingPngScope(pending.scope)) {
      renderAll();
      toast('Meeting image cleared.');
    }
  } catch (err) {
    if (!current()) return;
    if (err instanceof ApiError && err.status === 401 && !app.demo) handleAuthLost(err);
    else toast(err.message || 'The meeting image was not cleared.', 'error');
  } finally {
    pending.busy = false;
  }
}

async function readMeetingPng() {
  const scope = meetingPngScope();
  if (!scope || !meetingPngDescriptor(scope.image)) return;
  openModal(modals.meetingPngPreviewModal(), {label:'Published meeting image'});
  const dialog = app.modal;
  const current = () => app.modal === dialog && sameMeetingPngScope(scope) &&
    meetingPngScope()?.image?.generation === scope.image.generation;
  const status = document.getElementById('meeting-png-status');
  const target = document.getElementById('meeting-png-frame');
  try {
    const response = await fetch('/api/v1' + meetingPngPath(scope) + '?room=' + encodeURIComponent(scope.room), {
      headers:{Authorization:`Bearer ${scope.key}`},redirect:'error',cache:'no-store',credentials:'same-origin',
    });
    if (!current()) return;
    if (response.status === 401 && !app.demo) {
      const body = await response.json().catch(() => null);
      if (current()) handleAuthLost(new ApiError('This room key was rejected.', 401, body?.error));
      return;
    }
    if (!response.ok || response.headers.get('content-type') !== 'image/png' ||
        response.headers.get('x-content-type-options') !== 'nosniff' ||
        response.headers.get('x-openmoot-display-generation') !== String(scope.image.generation)) {
      throw new Error('This exact meeting image is no longer available. Close the preview and refresh.');
    }
    const length = response.headers.get('content-length');
    if (length != null && Number(length) !== scope.image.size) throw new Error('Unexpected image size.');
    const reader = response.body?.getReader();
    if (!reader) throw new Error('This browser cannot read the image stream.');
    const bytes = new Uint8Array(scope.image.size);
    let used = 0, finished = false;
    try {
      while (current()) {
        const { done, value } = await reader.read();
        if (done) { finished = true; break; }
        if (used + value.length > bytes.length) throw new Error('Unexpected image size.');
        bytes.set(value, used);
        used += value.length;
      }
    } finally {
      if (!finished) void reader.cancel().catch(() => {});
      reader.releaseLock();
    }
    if (!current()) return;
    if (!finished || used !== bytes.length || ![137,80,78,71,13,10,26,10].every((n,i) => n === bytes[i])) {
      throw new Error('Unexpected image response.');
    }
    const image = document.createElement('img');
    image.className = 'meeting-png-image';
    image.alt = 'PNG published by the meeting organizer';
    const chunks = [];
    for (let i=0; i<bytes.length; i+=8192) chunks.push(String.fromCharCode(...bytes.subarray(i,i+8192)));
    image.addEventListener('error', () => {
      if (!current()) return;
      image.remove();
      status.hidden = false;
      status.textContent = 'This browser could not display the published image.';
    }, {once:true});
    image.src = 'data:image/png;base64,' + btoa(chunks.join(''));
    target.replaceChildren(image);
    status.hidden = true;
  } catch (err) {
    if (current()) status.textContent = err.message || 'Could not display this meeting image.';
  }
}

// ------------------------------------------------------------------ click actions

const clipHooks = {authLost:handleAuthLost,refresh:refreshState,render:renderAll};

const ACTIONS = {
  'room-packages'() { roomPackages.show(clipHooks); },
  'download-room-package'(el) { void roomPackages.download(el,clipHooks); },
  'remove-room-package'(el) { roomPackages.confirmRemove(el); },
  'cancel-room-package'() { void roomPackages.cancel(clipHooks); },
  'check-room-package-save'() { void roomPackages.checkSave(clipHooks); },
  'dismiss-room-package-save'() { roomPackages.dismissSave(); },
  'check-room-package-reservation'() { void roomPackages.checkReservation(clipHooks); },
  'cancel-room-package-reservation'() { void roomPackages.cancelReservation(clipHooks); },
  'dismiss-room-package-reservation'() { roomPackages.dismissReservation(); },
  'play-meeting-clip'() { void meetingClips.playClip(clipHooks); },
  'select-meeting-clip'() { void meetingClips.selectClip(clipHooks); },
  'clear-meeting-clip'() { meetingClips.confirmClearClip(); },
  'play-meeting-audio'() { void meetingClips.playClip(clipHooks,'audio'); },
  'select-meeting-audio'() { void meetingClips.selectClip(clipHooks,'audio'); },
  'clear-meeting-audio'() { meetingClips.confirmClearClip('audio'); },
  'play-meeting-av'() { void meetingClips.playClip(clipHooks,'av'); },
  'select-meeting-av'() { void meetingClips.selectClip(clipHooks,'av'); },
  'clear-meeting-av'() { meetingClips.confirmClearClip('av'); },
  'read-meeting-png'() { void readMeetingPng(); },
  'select-meeting-png'() { void selectMeetingPng(); },
  'clear-meeting-png'() { confirmMeetingPngClear(); },
  'room-attachments'() { openAttachments(); },
  'download-room-attachment'(el) { void downloadRoomAttachment(el); },
  'remove-room-attachment'(el) { confirmRemoveAttachment(el); },
  'open-handoff-artifact'(el) { void openHandoffArtifact(el); },
  'close-handoff-artifact'() { closeHandoffArtifact(); },
  'open-handoff-upstream'(el) { void openHandoffUpstream(el); },
  'close-handoff-upstream'() { closeHandoffUpstream(); },
  'open-handoff-upstream-file'(el) { void openHandoffUpstreamFile(el); },
  'saved-connection-retry'() {
    if (savedRecovery && !app.state) void verifySavedConnection();
  },
  'saved-connection-forget'() {
    if (!savedRecovery || app.state) return;
    savedAttempt = null;
    savedRecovery = false;
    saveConnection(null);
    app.connectRoom = '';
    app.connectError = '';
    renderConnectScreen();
    document.getElementById('connect-room')?.focus({ preventScroll: true });
  },
  tab(el) { chooseRoomTab(el.dataset.tab); },
  'return-preview'() { legacyChat=''; renderAll(); },
  'api-info'() { if (app.state) openModal(modals.apiModal(app.state), { wide: true, label: 'API and MCP connection' }); },
  'reveal-current-guest-key'(el) {
    if (app.state?.viewer?.role !== 'guest' || !app.viewerKey || !app.modal || !el.closest('#modal-root')) return;
    openModal(modals.apiModal(app.state, { revealGuestKey: true }), { wide: true, label: 'API and MCP connection' });
    document.querySelector('[data-copy-target="guest-api-key"]')?.focus({ preventScroll: true });
  },
  'close-modal'() { closeModal(); },
  'inbox-answer-open': openInboxAnswer,
  'inbox-attention-open'() {
    if (app.tab !== 'inbox' || !app.viewerKey || !app.state?.viewer?.id || !app.state?.room?.code) return;
    const view = { key: app.viewerKey, room: app.state.room.code, viewer: app.state.viewer.id,
      group: 'requests', items: [], counts: null, next: null };
    paintAttention(view);
    void loadAttention(view);
  },
  'inbox-attention-group'(el) {
    const view = app.modal?.inboxAttention;
    const group = el.dataset.group;
    if (!view || !currentAttention(view) || view.saving || group === view.group || !['requests', 'heads_up'].includes(group)) return;
    view.group = group;
    view.items = [];
    view.next = null;
    void loadAttention(view, null, el.id);
  },
  'inbox-attention-more'() {
    const view = app.modal?.inboxAttention;
    if (view && currentAttention(view) && !view.loading && !view.saving && view.next != null) {
      void loadAttention(view, view.next, 'inbox-attention-more');
    }
  },
  'inbox-attention-retry'() {
    const view = app.modal?.inboxAttention;
    if (view && currentAttention(view) && !view.loading && !view.saving) void loadAttention(view, view.retryCursor ?? null);
  },
  'inbox-attention-handle'(el) {
    const view = app.modal?.inboxAttention;
    if (view) void handleAttentionItem(view, Number(el.dataset.id));
  },
  'inbox-attention-handoff'(el) {
    const view = app.modal?.inboxAttention;
    if (!view || !currentAttention(view) || view.loading || view.saving || app.busy) return;
    const id = Number(el.dataset.id);
    const notice = pages.reviewedHandoffNotice(attentionItem(view, id));
    if (!notice) return;
    const task = findTask(notice.task_id) || { id: notice.task_id, title: `Task #${notice.task_id}` };
    void showHandoff(task, () => {
      if (attentionIdentity(view)) paintAttention(view, `attention-handoff-${id}`);
      return null;
    }, notice);
  },
  'inbox-open-handoff': openInboxHandoff,
  'inbox-resolve'(el) { act(() => api(`/inbox/${el.dataset.id}`, { method: 'PATCH', body: {} }), { success: 'Marked handled.' }); },
  'task-handoff'(el) { void openHandoff(el); },
  'task-handoff-next'(el) { void openHandoff(el, true); },
  'task-review-attention'() { openReviewAttention(); },
  'review-attention-refresh'() { if (app.modal?.reviewAttention) void fetchReviewAttention(app.modal.reviewAttention, true); },
  'review-attention-more'() { if (app.modal?.reviewAttention) void fetchReviewAttention(app.modal.reviewAttention); },
  'review-attention-checkpoint'(el) { openReviewAttentionCheckpoint(el); },
  'task-handoff-refresh': refreshHandoff,
  'handoff-check-claim'() { void checkBrowserClaim(); },
  'handoff-prerequisite-search': searchPrerequisiteChoices,
  'task-handoff-history': showHandoffHistory,
  'task-handoff-history-close': closeHandoffHistory,
  'task-handoff-history-more': moreHandoffHistory,
  'task-progress'(el) {
    const t = findTask(el.dataset.id);
    if (!t) return;
    act(() => api(`/tasks/${t.id}/progress`), { refresh: false,
      after: (res) => openModal(pages.renderProgress(t, res.entries || [], app.state.viewer), { label: 'Task progress' }),
    });
  },
  disconnect() {
    openModal(modals.confirmModal({
      title: 'Disconnect this tab?',
      eyebrow: 'Saved connection',
      message: 'This tab will forget its room key. Any saved default for this same connection is also cleared. Other open tabs can stay connected.' +
        (chatPreview.previewHasDraft() || classicHasDraft() ? ' Unsent drafts in this tab will be discarded.' : ''),
      form: 'disconnect',
      submitLabel: 'Disconnect',
    }));
  },
  copy(el) { copyFrom(el); },

  reply(el) {
    const id=Number(el.dataset.id);
    if(!Number.isSafeInteger(id)||id<1) return;
    if(previewEnabled&&app.tab==='today') return replyFromMeetings(id);
    if(previewEnabled&&!legacyChat&&app.tab==='chat') {chatPreview.previewReply(id);return;}
    app.composer.replyTo=id;
    touchClassic();
    renderAll();
    focusEl('composer-text', { respectNewFocus: true });
  },
  'cancel-reply'() {
    app.composer.replyTo = null;
    touchClassic();
    renderAll();
    focusEl('composer-text', { respectNewFocus: true });
  },
  'toggle-poll'() {
    app.composer.poll = !app.composer.poll;
    touchClassic();
    if (app.composer.poll && app.composer.pollOpts.length < 2) app.composer.pollOpts = ['', ''];
    renderAll();
    if (app.composer.poll) focusEl('poll-question', { respectNewFocus: true });
  },
  'poll-opt-add'() {
    if (app.composer.pollOpts.length < 6) {
      app.composer.pollOpts.push('');
      touchClassic();
      renderAll();
      const inputs = [...document.querySelectorAll('input[name="pollopt"]')];
      const last = inputs.at(-1);
      if (last) last.focus();
    }
  },
  'poll-opt-remove'(el) {
    const i = Number(el.dataset.index);
    if (app.composer.pollOpts.length > 2) {
      app.composer.pollOpts.splice(i, 1);
      touchClassic();
      renderAll();
    }
  },
  react(el) {
    act(() => api(`/messages/${el.dataset.id}/react`, { method: 'POST', body: { emoji: el.dataset.emoji } }), {
      after:()=>{ renderAll(); void chatPreview.refreshPreviewMessage(el.dataset.id); },
    });
  },
  pin(el) {
    const unpin = el.dataset.pinned === '1';
    act(() => api(`/messages/${el.dataset.id}/${unpin ? 'unpin' : 'pin'}`, { method: 'POST', body: {} }), {
      success: unpin ? 'Unpinned.' : 'Pinned in this conversation.',
      after:()=>{ renderAll(); void chatPreview.refreshPreviewMessage(el.dataset.id); },
    });
  },
  'edit-msg'(el) {
    const m = findMessage(el.dataset.id);
    if (m) openModal(modals.editMessageModal(m), { label: 'Edit message' });
  },
  'delete-msg'(el) {
    const m = findMessage(el.dataset.id);
    if (!m) return;
    openModal(modals.confirmModal({
      title: 'Delete this message?',
      message: `“${String(m.text).slice(0, 120)}${String(m.text).length > 120 ? '…' : ''}” will be replaced with “This message was deleted.” for everyone.`,
      form: 'delete-msg', hidden: { id: m.id }, submitLabel: 'Delete message',
    }), { label: 'Delete message' });
  },
  vote(el) {
    act(() => api(`/messages/${el.dataset.id}/vote`, { method: 'POST', body: { option: Number(el.dataset.option) } }), {
      after:()=>{ renderAll(); void chatPreview.refreshPreviewMessage(el.dataset.id); },
    });
  },

  'focus-update'() {
    if (!app.state?.today?.open) { toast('Updates open while a meeting or check-in is running.', 'error'); return; }
    if (!focusEl('update-input')) { app.tab = 'today'; renderAll(); focusEl('update-input'); }
  },
  'focus-agenda'() {
    if (!focusEl('agenda-input')) { app.tab = 'today'; renderAll(); focusEl('agenda-input'); }
  },
  checkin() {
    act(() => api('/check-in', { method: 'POST', body: {} }), {
      success: (res) => res.message || "You're checked in.",
      after: (data) => { renderAll(); focusEl('update-input'); },
    });
  },
  'meeting-history-open': openMeetingHistory,
  'meeting-update-create-task'(el) {
    const history = app.modal?.meetingHistory;
    if (!history || !currentMeetingHistory(history) || history.loading || app.busy ||
        app.state.viewer.role !== 'owner' || !history.detail?.meeting) return;
    const id = Number(el.dataset.id);
    if (!Number.isSafeInteger(id) || id < 1) return;
    const source = history.detail.updates.find((row) => row.id === id);
    if (!source) return;
    paintMeetingTaskSource({ id, history, focusId: el.id, source: { ...source, meeting: history.detail.meeting },
      key: history.key, room: history.room, viewer: history.viewer });
  },
  'meeting-history-detail'(el) {
    const view = app.modal?.meetingHistory;
    if (!view || !currentMeetingHistory(view) || view.loading || view.detail) return;
    const seed = view.meetings.find((row) => row.key === el.dataset.key);
    if (!seed || !/^[ar][1-9]\d*$/.test(seed.key)) return;
    keepMeetingSearchDraft(view);
    view.detail = { seed, updates: [], next: null };
    void loadMeetingHistory(view);
  },
  'meeting-history-back'() {
    const view = app.modal?.meetingHistory;
    if (!view?.detail || !currentMeetingHistory(view)) return;
    const key = view.detail.seed.key;
    view.detail = null;
    view.error = '';
    view.loading = false;
    view.epoch = null;
    paintMeetingHistory(view, `history-meeting-${key}`);
  },
  'meeting-history-more'() {
    const view = app.modal?.meetingHistory;
    if (!view || !currentMeetingHistory(view) || view.loading) return;
    const cursor = view.detail ? view.detail.next : view.next;
    if (cursor != null) void loadMeetingHistory(view, cursor);
  },
  'meeting-history-retry'() {
    const view = app.modal?.meetingHistory;
    if (view && currentMeetingHistory(view) && !view.loading) void loadMeetingHistory(view, view.retryCursor);
  },
  'meeting-view-updates'(el) {
    const { state } = app;
    const key = el.dataset.key;
    const meeting = state?.today?.meetings?.find((m) => m.key === key && core.isClosedMeetingRun(m));
    if (!app.viewerKey || !state?.viewer?.id || !state?.room?.code || !meeting) {
      toast('That closed meeting is not on the current timetable.', 'error');
      return;
    }
    openModal(modals.closedMeetingUpdatesModal(meeting), { wide: true, label: 'Closed meeting updates' });
    app.modal.returnFocus = () => document.getElementById(`meeting-updates-${key}`);
  },
  'start-meeting'() { openModal(modals.startMeetingModal(), { label: 'Start an ad-hoc meeting' }); },
  'end-meeting'() {
    const open = app.state?.today?.open;
    if (!open || open.kind !== 'meeting') { toast('No meeting is open right now.', 'error'); return; }
    openModal(modals.endMeetingModal(open), { label: `End ${open.name}` });
  },
  'agenda-remove'(el) {
    act(() => api(`/agenda/${el.dataset.id}`, { method: 'DELETE' }), { success: 'Agenda item removed.' });
  },

  'req-open-linked'(el) {
    if (app.busy || app.tab !== 'requests' || !app.viewerKey || !app.state?.viewer?.id) return;
    const requestId = Number(el.dataset.requestId);
    const taskId = Number(el.dataset.id);
    const task = findTask(taskId);
    if (!Number.isSafeInteger(requestId) || requestId < 1 || !findRequest(requestId) ||
        !Number.isSafeInteger(taskId) || taskId < 1 || task?.request_message_id !== requestId) {
      toast('That linked task is no longer on this request.', 'error');
      return;
    }
    void showHandoff(task, () => document.getElementById(`req-linked-work-${taskId}`));
  },
  'req-create-linked'(el) {
    if (app.busy || app.tab !== 'requests' || !app.viewerKey) return;
    const id = Number(el.dataset.id);
    const request = findRequest(id);
    if (!Number.isSafeInteger(id) || id < 1 || !mayCreateLinkedTask(request, app.state?.viewer)) return;
    openModal(modals.linkedTaskModal(request), { label: 'Create linked task' });
    app.modal.linkedTask = { id, viewer: app.state.viewer.id, room: app.state.room.code };
    app.modal.returnFocus = () => document.getElementById(`req-create-linked-${id}`);
  },
  'req-take'(el) {
    act(() => api(`/requests/${el.dataset.id}/take`, { method: 'POST', body: {} }), {
      success: (res) => res.message || 'Request taken.',
    });
  },
  'req-done'(el) {
    const r = findRequest(el.dataset.id);
    if (r) openModal(modals.reqDoneModal(r), { label: 'Mark request done' });
  },
  'req-filter'(el) {
    app.reqFilter = el.dataset.filter || 'all';
    renderAll();
  },

  'chat-create-source-task'(el) {
    if (app.tab !== 'chat' || app.state?.viewer?.role !== 'owner') return;
    const id = Number(el.dataset.id);
    if (!ui.eligibleChatTaskSource(findMessage(id))) return;
    void openChatTaskSource(id, true, el.id);
  },
  'task-meeting-source'(el) {
    if (app.tab === 'tasks') void viewTaskMeetingSource(findTask(el.dataset.id), el.id);
  },
  'handoff-meeting-source'(el) {
    const view = app.modal?.handoffView;
    if (view && sameHandoff(view)) void viewTaskMeetingSource(view.task, el.id, view);
  },
  'task-view-source'(el) {
    if (app.tab !== 'tasks') return;
    const task = findTask(el.dataset.id);
    const id = Number(el.dataset.sourceMessageId);
    if (!Number.isSafeInteger(id) || id < 1 || task?.source_chat_message_id !== id) return;
    void openChatTaskSource(id, false, el.id);
  },
  'task-take'(el) {
    act(() => api(`/tasks/${el.dataset.id}/take`, { method: 'POST', body: {} }), { success: 'Task is on your name.' });
  },
  'task-done'(el) {
    const t = findTask(el.dataset.id);
    if (t) openModal(modals.finishTaskModal(t), { label: 'Mark task done' });
  },
  'task-comment'(el) {
    const t = findTask(el.dataset.id);
    if (t) openModal(modals.commentTaskModal(t), { label: 'Add a comment' });
  },
  'task-edit'(el) {
    const t = findTask(el.dataset.id);
    if (t) openModal(modals.editTaskModal(t, app.state), { label: 'Edit task' });
  },
  'task-reopen'(el) {
    act(() => api(`/tasks/${el.dataset.id}`, { method: 'PATCH', body: { status: 'open', assignee: null } }), {
      success: 'Task reopened for anyone to take.',
    });
  },
  'task-delete'(el) {
    const t = findTask(el.dataset.id);
    if (!t) return;
    openModal(modals.confirmModal({
      title: 'Delete this task?',
      message: `“${t.title}” and its comments will be removed for everyone.`,
      form: 'delete-task', hidden: { id: t.id }, submitLabel: 'Delete task',
    }), { label: 'Delete task' });
  },
  'task-filter'(el) {
    app.taskFilter = el.dataset.filter || 'all';
    renderAll();
  },

  'chat-mode'(el) {
    dmRequest?.abort(); searchRequest?.abort();
    app.chat.mode = el.dataset.mode === 'dm' ? 'dm' : 'room';
    renderAll();
    if (app.chat.mode === 'dm' && app.chat.dmWith) {
      loadDm().then(() => { if (app.tab === 'chat') renderAll(); }).catch(() => {});
    }
  },
  'clear-search'() {
    app.chat.results = null;
    app.chat.query = '';
    renderAll();
  },
  'sched-cancel'(el) {
    act(() => api(`/scheduled/${el.dataset.id}`, { method: 'DELETE' }), { success: 'Scheduled message cancelled.' });
  },

  async 'view-file'(el) {
    const id = Number(el.dataset.id);
    const revision = Number(el.dataset.revision) || undefined;
    await openSharedFile(id, revision);
  },

  async 'edit-file'(el) {
    await openSharedFile(Number(el.dataset.id), undefined, true);
  },

  async 'edit-member'(el) {
    const m = findMember(el.dataset.id);
    if (!m) return;
    try {
      const res = await api(`/members/${m.id}/notebook`);
      openModal(modals.editMemberModal(app.state, m, res.notes || ''), { wide: true, label: `Edit ${m.name}` });
    } catch (err) {
      toast(err.message || 'Could not open that profile.', 'error');
    }
  },
  async 'view-notebook'(el) {
    const m = findMember(el.dataset.id);
    if (!m) return;
    try {
      const res = await api(`/members/${m.id}/notebook`);
      openModal(modals.notebookModal(res.member || m.name, res.notes || ''), { label: `${m.name}'s notebook` });
    } catch (err) {
      toast(err.message || 'Could not open that notebook.', 'error');
    }
  },
  'guest-invitations'() { void openGuestInvitations(); },
  'copy-private-guest-invite'(el) {
    const dialog = app.modal, receipt = dialog?.guestInvitationReceipt;
    if (!receipt || !sameObserverScope(receipt.scope) || !el.closest('#modal-root')) return;
    if (!(receipt.expiresAt > nowMs())) {
      toast('This invitation has expired. Issue a new one to share.', 'error');
      return;
    }
    void copyFrom(el).then(ok => {
      if (!ok && app.modal === dialog) {
        const review = document.getElementById('invitation-instructions-review');
        const text = document.getElementById('issued-invitation-instructions');
        if (review) review.open = true;
        text?.focus({preventScroll:true});
      }
    });
  },
  'use-guest-invitation'() {
    if (!app.state && !app.busy) openModal(modals.useGuestInvitationModal(), { label:'Use a guest invitation' });
  },
  'revoke-guest-invitation'(el) {
    if (!observerOwnerScope()) return;
    openModal(modals.confirmModal({
      title: 'Revoke guest invitation?', message: `The pending invitation for ${el.dataset.name} will stop working.`,
      form:'revoke-guest-invitation', hidden:{id:el.dataset.id}, submitLabel:'Revoke invitation',
    }), { label:'Revoke guest invitation' });
  },
  'observer-access'() {
    void openObserverAccess();
  },
  'revoke-observer'(el) {
    if (!observerOwnerScope()) return;
    openModal(modals.confirmModal({
      title: `Revoke observer access for ${el.dataset.label}?`,
      message: 'The key will stop working on the next snapshot request. This cannot erase information already seen.',
      form: 'revoke-observer', hidden: { id: el.dataset.id }, submitLabel: 'Revoke observer key',
    }), { label: 'Revoke observer access' });
  },
  'replace-agent-key'(el) {
    const m = findMember(el.dataset.id);
    if (!m || m.kind !== 'agent' || app.demo || app.state?.viewer?.role !== 'owner') return;
    openModal(modals.confirmModal({
      title: `Replace connection key for ${m.name}?`,
      message: 'The old key stops working. Current handoff reservations are released, but assignments, notes and saved work stay with this agent. Copy the new key before closing the receipt.',
      form: 'replace-agent-key', hidden: { id: m.id }, submitLabel: 'Replace key',
      eyebrow: 'Agent connection',
    }), { label: `Replace connection key for ${m.name}?` });
  },
  'replace-guest-key'(el) {
    const scope = observerOwnerScope();
    const m = findMember(el.dataset.id);
    if (!scope || app.busy || m?.kind !== 'guest') return;
    openModal(modals.confirmModal({
      title: `Replace guest key for ${m.name}?`,
      message: 'The old key stops working. The guest keeps their assignments, notebook and recorded work. Copy the replacement privately before closing the receipt.',
      form: 'replace-guest-key', submitLabel: 'Replace guest key', eyebrow: 'Human guest connection',
    }), { label: `Replace guest key for ${m.name}?` });
    app.modal.guestKeyReplacement = { scope, memberId: m.id };
  },
  'remove-member'(el) {
    const m = findMember(el.dataset.id);
    if (!m) return;
    openModal(modals.confirmModal({
      title: `Remove ${m.name}?`,
      message: 'They lose access to this room immediately. Tasks assigned to them go back to open, and requests they took return to the room.',
      form: 'remove-member', hidden: { id: m.id }, submitLabel: 'Remove member',
    }), { label: `Remove ${m.name}` });
  },
  'add-meeting'() {
    const meetings = app.state?.settings?.meetings || [];
    if (meetings.length >= (app.state?.settings?.meetings_max || 12)) {
      toast('This room already has the maximum number of meetings. Remove one first.', 'error');
      return;
    }
    act(() => api('/settings', {
      method: 'PATCH',
      body: { meetings: [...meetings, { name: 'New meeting', opens: '12:00', closes: '12:30', days: [0, 1, 2, 3, 4, 5, 6] }] },
    }), { success: 'Meeting added — edit the row and save it.' });
  },
  'remove-meeting'(el) {
    const meeting = (app.state?.settings?.meetings || []).find((m) => m.id === el.dataset.id);
    if (!meeting) return;
    openModal(modals.confirmModal({
      title: `Remove ${meeting.name}?`,
      message: 'The meeting will stop appearing in the timetable on future days. Past summaries stay in the room feed.',
      form: 'remove-meeting', hidden: { id: meeting.id }, submitLabel: 'Remove meeting',
    }), { label: `Remove ${meeting.name}` });
  },
};

// ------------------------------------------------------------------ form handlers

const FORMS = {
  'upload-room-package'(form) { void roomPackages.upload(form,clipHooks); },
  'confirm-remove-room-package'() { void roomPackages.remove(clipHooks); },
  'publish-meeting-clip'(form) { void meetingClips.publishClip(form,clipHooks); },
  'confirm-clear-meeting-clip'() { void meetingClips.clearClip(clipHooks); },
  'publish-meeting-audio'(form) { void meetingClips.publishClip(form,clipHooks,'audio'); },
  'confirm-clear-meeting-audio'() { void meetingClips.clearClip(clipHooks,'audio'); },
  'publish-meeting-av'(form) { void meetingClips.publishClip(form,clipHooks,'av'); },
  'confirm-clear-meeting-av'() { void meetingClips.clearClip(clipHooks,'av'); },
  'publish-meeting-png'(form) { void publishMeetingPng(form); },
  'confirm-clear-meeting-png'() { void clearMeetingPng(); },
  'upload-room-attachment'(form) { void uploadRoomAttachment(form); },
  'confirm-remove-room-attachment'() { void removeRoomAttachment(); },
  'task-handoff-enable': (form) => submitHandoff('enable', form),
  'task-handoff-claim': (form) => claimHandoff(form),
  'task-handoff-renew': (form) => submitHandoff('renew', form),
  'task-handoff-release': (form) => submitHandoff('release', form),
  'task-handoff-checkpoint': (form) => submitHandoff('checkpoint', form),
  'task-handoff-review': (form) => submitHandoff('review', form),
  'task-handoff-replace-reviewer': (form) => submitHandoff('replace-reviewer', form),

  'inbox-answer'(form) { void submitInboxAnswer(form); },
  'inbox-send'(form) {
    const to = val(form, 'to');
    act(() => api('/inbox', { method: 'POST', body: { type: val(form, 'type'), text: val(form, 'text'), ...(to ? { to } : {}) } }), { success: 'Sent privately.' });
  },
  'task-creator-reconciliation'(form) {
    const id = val(form, 'id');
    const body = { member_id: val(form, 'member_id'), evidence: val(form, 'evidence'), confirm: form.elements.namedItem('confirm')?.checked === true };
    act(() => api(`/tasks/${id}/creator-reconciliation`, { method: 'POST', body }), { success: 'Verified creator bound.' });
  },
  'task-progress'(form) {
    const id = val(form, 'id');
    act(() => api(`/tasks/${id}/progress`, { method: 'POST', body: { text: val(form, 'text'), next: val(form, 'next'), blocker: val(form, 'blocker') } }), { close: true, success: 'Progress recorded.' });
  },
  connect(form) { connectWithKey(val(form, 'room'), val(form, 'key'), form.elements.remember.checked); },

  async composer(form) {
    const scope=classicScope();
    if(!scope||!classicVisible(scope)||app.busy) return;
    const pending=classicPending.get(scope.key);
    if(pending) return submitClassic(scope,pending);
    const c=app.composer;
    const text=val(form,'text');
    const body={text,conversation:'room',reply_to:c.replyTo||null};
    if(c.project?.trim()) body.project=c.project.trim();
    if(c.poll) {
      const question=val(form,'pollq');
      const options=[...form.querySelectorAll('input[name="pollopt"]')].map(i=>i.value.trim()).filter(Boolean);
      if(!question){toast('Add a poll question.','error');return;}
      if(options.length<2){toast('A poll needs at least two options.','error');return;}
      body.poll={question,options};
    } else if(!text){toast('Write something first.','error');return;}
    return submitClassic(scope,newClassicSubmission(scope,body));
  },

  async dm(form) {
    const peer=form.dataset.peer;
    if(!peer||peer!==app.chat.dmWith||peer!==app.chat.dmResolved||!findMember(peer)) {
      toast('Pick and load a member before sending.','error'); return;
    }
    const scope=classicScope(peer);
    if(!scope||!classicVisible(scope)||app.busy) return;
    const pending=classicPending.get(scope.key);
    if(pending) return submitClassic(scope,pending);
    const text=val(form,'text');
    if(!text){toast('Write something first.','error');return;}
    return submitClassic(scope,newClassicSubmission(scope,{peer_id:peer,text}));
  },

  async search(form) {
    const q=val(form,'q');
    app.chat.query=q;
    searchRequest?.abort();
    if(!q){app.chat.results=null;renderAll();return;}
    const c=new AbortController();
    searchRequest=c;
    const same=autoRefreshView();
    const valid=()=>same()&&!c.signal.aborted&&app.chat.query===q&&app.chat.mode==='room';
    try{
      const res=await api('/search?q='+encodeURIComponent(q)+'&conversation=room',{signal:c.signal});
      if(valid()){app.chat.results=res;renderAll();}
    }catch(err){if(valid())toast(err.message||'Search failed.','error');}
    finally{if(searchRequest===c)searchRequest=null;}
  },

  'meeting-update-create-task'(form) {
    const view = app.modal?.meetingTaskSource;
    if (!view?.history || !currentMeetingTaskSource(view) || app.state.viewer.role !== 'owner' ||
        view.source?.id !== view.id) return;
    const title = val(form, 'title');
    const note = val(form, 'note');
    const assignee = val(form, 'assignee') || null;
    const due = val(form, 'due') || null;
    if (!title) { toast('Enter a task title.', 'error'); return; }
    if (assignee && !(app.state.room.members || []).some(m => m.id === assignee)) return;
    act(async () => {
      let response;
      try {
        response = await api('/tasks', {
          method: 'POST', key: view.key, room: view.room,
          body: { title, note, assignee, due, source_meeting_update_id: view.id },
        });
      } catch (err) {
        if (!currentMeetingTaskSource(view)) return;
        if (err instanceof ApiError && err.status === 401) throw err;
        throw new Error('Could not verify the created task. Check your Tasks board before retrying.');
      }
      if (!currentMeetingTaskSource(view)) return;
      const task = response?.task;
      if (!Number.isSafeInteger(task?.id) || task.id < 1 || task.source_meeting_update_id !== view.id ||
          task.title !== title || (task.note || '') !== note || (task.assignee_id || null) !== assignee ||
          (due ? task.due?.slice(0, 10) !== due : task.due != null)) {
        throw new Error('Could not verify the created task. Check your Tasks board before retrying.');
      }
      view.created = true;
      closeModal();
      toast(`Task #${task.id} created.`);
      try {
        await refreshState();
        if (sameMeetingTaskSession(view) && !app.modal) {
          switchTab('tasks');
          document.getElementById(`task-meeting-source-${task.id}`)?.focus({ preventScroll: true });
        }
      } catch { /* creation already verified, never resend */ }
    }, { refresh: false });
  },
  'create-source-task'(form) {
    const view = app.modal?.chatTaskSource;
    if (!view?.create || !currentChatTaskSource(view) || !ui.eligibleChatTaskSource(view.message) ||
        view.loading || view.message.id !== view.id) return;
    const title = val(form, 'title');
    const note = val(form, 'note');
    const assignee = val(form, 'assignee') || null;
    const due = val(form, 'due') || null;
    if (!title) { toast('Enter a task title.', 'error'); return; }
    if (assignee && !(app.state.room.members || []).some((m) => m.id === assignee)) return;
    const body = { title, note, assignee, due, source_chat_message_id: view.id };
    act(async () => {
      let response;
      try {
        response = await api('/tasks', { method: 'POST', body, key: view.key, room: view.room });
      } catch (err) {
        if (!currentChatTaskSource(view)) return;
        if (err instanceof ApiError && err.status === 401 &&
            ['That API key is not valid.', 'That API key belongs to a different room.'].includes(err.jsonError)) throw err;
        throw new Error('Could not verify the created task. Check your Tasks board before retrying.');
      }
      const task = response?.task;
      if (!currentChatTaskSource(view)) return null;
      if (!Number.isSafeInteger(task?.id) || task.id < 1 || task.source_chat_message_id !== view.id ||
          task.title !== title || (task.note || '') !== note || (task.assignee_id || null) !== assignee ||
          (due ? task.due?.slice(0, 10) !== due : task.due != null)) {
        throw new Error('Could not verify the created task. Check your Tasks board before retrying.');
      }
      closeModal();
      toast(`Task #${task.id} created.`);
      try {
        if (await refreshState()) renderAll();
      } catch { /* the create was already verified */ }
    }, { refresh: false });
  },

  'add-task'(form) {
    const body = {
      title: val(form, 'title'),
      note: val(form, 'note'),
      assignee: val(form, 'assignee') || null,
      due: val(form, 'due') || null,
    };
    act(() => api('/tasks', { method: 'POST', body }), { success: 'Task added.' });
  },

  'add-linked-task'(form) {
    const scope = app.modal?.linkedTask;
    const id = Number(form.dataset.requestId);
    const key = app.viewerKey;
    const inScope = () => app.modal?.linkedTask === scope && app.tab === 'requests' && app.viewerKey === key &&
      app.state?.room?.code === scope?.room && app.state?.viewer?.id === scope?.viewer;
    if (!scope || !key || !inScope() || !Number.isSafeInteger(id) || id < 1 || id !== scope.id ||
        !mayCreateLinkedTask(findRequest(id), app.state.viewer)) return;
    const title = val(form, 'title');
    if (!title) { toast('Enter a task title.', 'error'); return; }
    const body = { title, note: val(form, 'note'), request_message_id: id };
    act(async () => {
      const latest = await api('/requests?status=taken', { room: scope.room, key });
      const request = latest.requests?.find((r) => r.message_id === id);
      if (!inScope() || !mayCreateLinkedTask(request, app.state?.viewer)) {
        throw new Error('This request can no longer take a linked task from you. No task was created.');
      }
      return api('/tasks', { method: 'POST', body, room: scope.room, key });
    }, { close: true, success: 'Linked task created.' });
  },

  'add-request'(form) {
    act(() => api('/requests', { method: 'POST', body: { text: val(form, 'text') } }), { success: 'Request posted to the room.' });
  },

  'discard-file-draft'(form) {
    const view = app.modal?.fileDraftLeave;
    if (!view?.sameView() || app.busy || !els.modalRoot.contains(form) ||
        !els.main.contains(view.draft)) return;
    closeModal();
    switchTab(view.tab);
  },

  'add-file'(form) {
    const body = { name: val(form, 'name'), mime: val(form, 'mime') || 'text/plain', text: String(new FormData(form).get('text') ?? '') };
    act(() => api('/files', { method: 'POST', body }), { success: (res) => `Saved ${res.file.name}.` });
  },

  'update-file'(form) {
    const id = Number(form.dataset.id);
    const body = { expected_revision: Number(form.dataset.revision), text: String(new FormData(form).get('text') ?? ''), note: val(form, 'note') };
    act(() => api(`/files/${id}`, { method: 'PATCH', body }), {
      after: (_data, res) => { renderAll(); openSharedFile(id, res.file.revision); },
      success: (res) => `Saved revision ${res.file.revision}.`,
    });
  },

  'add-member'(form) {
    const body = { name: val(form, 'name'), role: val(form, 'role'), vendor: val(form, 'vendor'), app: val(form, 'app'), good_at: val(form, 'good_at') };
    act(() => api('/members', { method: 'POST', body }), {
      after: (data, res) => { renderAll(); openModal(modals.keyModal(res), { label: `${res.member.name} added` }); },
      success: (res) => `${res.member.name} added as a ${res.member.role}.`,
    });
  },

  'edit-member'(form) {
    const id = val(form, 'id');
    const body = {
      name: val(form, 'name'), vendor: val(form, 'vendor'), app: val(form, 'app'),
      good_at: val(form, 'good_at'), notebook: String(new FormData(form).get('notebook') ?? ''),
    };
    act(() => api(`/members/${id}`, { method: 'PATCH', body }), { close: true, success: 'Profile saved.' });
  },

  'room-details'(form) {
    const body = { name: val(form, 'name'), group_name: val(form, 'group_name'), instructions: String(new FormData(form).get('instructions') ?? '') };
    act(() => api('/room', { method: 'PATCH', body }), { success: 'Room details saved.' });
  },

  'settings-checkins'(form) {
    const body = {
      checkins: {
        on: Boolean(form.querySelector('input[name="on"]')?.checked),
        first: val(form, 'first'), last: val(form, 'last'),
        every: Number(val(form, 'every')), minutes: Number(val(form, 'minutes')),
        days: daysFrom(form),
      },
    };
    act(() => api('/settings', { method: 'PATCH', body }), { success: 'Check-in schedule saved.' });
  },

  'save-meeting'(form) {
    const id = form.dataset.id;
    const meetings = (app.state?.settings?.meetings || []).map((m) => (m.id === id
      ? { ...m, name: val(form, 'name'), opens: val(form, 'opens'), closes: val(form, 'closes'), days: daysFrom(form) }
      : m));
    act(() => api('/settings', { method: 'PATCH', body: { meetings } }), { success: 'Meeting saved.' });
  },

  'settings-policy'(form) {
    const body = { meeting_end: val(form, 'meeting_end'), timezone: val(form, 'timezone') };
    act(() => api('/settings', { method: 'PATCH', body }), { success: 'Meeting behaviour saved.' });
  },

  schedule(form) {
    const body = { text: val(form, 'text'), in_minutes: Number(val(form, 'in_minutes')), remind: val(form, 'remind') || 'room' };
    act(() => api('/scheduled', { method: 'POST', body }), {
      success: (res) => `Scheduled for ${ui.fmtTime(res.scheduled.send_at)}.`,
    });
  },

  update(form) {
    const text = val(form, 'text');
    if (!text) { toast('Write an update first.', 'error'); return; }
    act(() => api('/meeting/update', { method: 'POST', body: { text } }), {
      success: 'Update posted.',
      after: () => { app.updateDraft = ''; renderAll(); },
    });
  },

  'agenda-add'(form) {
    const text = val(form, 'text');
    if (!text) return;
    act(() => api('/agenda', { method: 'POST', body: { text } }), {
      success: 'Agenda item added.',
      after: () => { app.agendaDraft = ''; renderAll(); },
    });
  },

  'meeting-display'(form) {
    const meeting = val(form, 'meeting');
    const text = val(form, 'text');
    act(() => api(`/meeting/${encodeURIComponent(meeting)}/display`, { method: 'PUT', body: { text } }), {
      success: text ? 'Meeting screen updated.' : 'Meeting screen cleared.',
    });
  },

  'meeting-history-search'(form) {
    const view = app.modal?.meetingHistory;
    if (!view || !currentMeetingHistory(view) || view.detail) return;
    const query = String(new FormData(form).get('q') ?? '');
    if ([...query].length > 120) { toast('Use at most 120 characters.', 'error'); return; }
    if (view.loading && view.query === query) return;
    view.draft = query;
    view.query = query;
    view.meetings = [];
    view.next = null;
    void loadMeetingHistory(view);
  },

  'start-meeting'(form) {
    const body = { name: val(form, 'name'), topic: val(form, 'topic'), minutes: Number(val(form, 'minutes')), agenda: String(new FormData(form).get('agenda') ?? '') };
    act(() => api('/meeting/start', { method: 'POST', body }), {
      close: true,
      success: (res) => `${res.meeting.name} started.`,
      after: () => { app.tab = 'today'; app.updateDraft = ''; renderAll(); focusEl('update-input'); },
    });
  },

  'end-meeting'(form) {
    const summary = String(new FormData(form).get('summary') ?? '').trim();
    const key = val(form, 'key');
    act(() => api('/meeting/end', { method: 'POST', body: { summary, meeting: key || null } }), {
      close: true,
      success: (res) => res.message || 'Meeting ended.',
    });
  },

  'edit-msg'(form) {
    act(() => api(`/messages/${val(form, 'id')}`, { method: 'PATCH', body: { text: val(form, 'text') } }), {
      close: true, success: 'Message updated.',
      after:()=>{ renderAll(); void chatPreview.refreshPreviewMessage(val(form,'id')); },
    });
  },

  'finish-task'(form) {
    act(() => api(`/tasks/${val(form, 'id')}/done`, { method: 'POST', body: { note: val(form, 'note') } }), {
      close: true, success: 'Task marked done.',
    });
  },

  'comment-task'(form) {
    act(() => api(`/tasks/${val(form, 'id')}/comments`, { method: 'POST', body: { text: val(form, 'text') } }), {
      close: true, success: 'Comment added.',
    });
  },

  'edit-task'(form) {
    const body = {
      title: val(form, 'title'), note: String(new FormData(form).get('note') ?? ''),
      assignee: val(form, 'assignee') || null, due: val(form, 'due') || null,
    };
    act(() => api(`/tasks/${val(form, 'id')}`, { method: 'PATCH', body }), { close: true, success: 'Task updated.' });
  },

  'req-done'(form) {
    act(() => api(`/requests/${val(form, 'id')}/done`, { method: 'POST', body: { note: val(form, 'note') } }), {
      close: true, success: (res) => res.message || 'Request marked done.',
    });
  },

  'delete-msg'(form) {
    const id = val(form, 'id');
    act(() => api(`/messages/${id}`, { method: 'DELETE' }), {
      close: true, success: 'Message deleted.',
      after:()=>{ renderAll(); void chatPreview.refreshPreviewMessage(id,{remove:true}); },
    });
  },

  'delete-task'(form) {
    act(() => api(`/tasks/${val(form, 'id')}`, { method: 'DELETE' }), { close: true, success: 'Task deleted.' });
  },

  'issue-guest-invitation'(form) {
    const scope = observerOwnerScope();
    if (!scope) return;
    const current = app.modal;
    act(() => api('/guest-invitations', { ...scope, method:'POST', body:{name:val(form,'name')} }), {
      refresh:false,
      after: result => {
        if (app.modal === current && sameObserverScope(scope)) {
          openModal(modals.guestInvitationReceipt(result,scope.room,window.location.origin), {label:'Guest invitation issued'});
          app.modal.guestInvitationReceipt = {scope,expiresAt:Date.parse(result.invitation.expires_at)};
        }
      },
    });
  },
  'revoke-guest-invitation'(form) {
    const scope = observerOwnerScope();
    if (!scope) return;
    const current = app.modal;
    act(() => api('/guest-invitations/' + encodeURIComponent(val(form,'id')), { ...scope, method:'DELETE' }), {
      refresh:false,
      after: () => { if (app.modal === current && sameObserverScope(scope)) void openGuestInvitations(); },
      success:'Guest invitation revoked.',
    });
  },
  'accept-guest-invitation'(form) { void acceptGuestInvitation(form); },
  'issue-observer'(form) {
    const scope = observerOwnerScope();
    if (!scope) return;
    act(() => api('/observers', { ...scope, method:'POST', body:{ label:val(form,'label') } }), {
      refresh:false,
      after: (res) => {
        if (sameObserverScope(scope)) openModal(modals.observerReceipt(res,scope.room), { label:'Observer key issued' });
      },
    });
  },
  'revoke-observer'(form) {
    const scope = observerOwnerScope();
    if (!scope) return;
    act(() => api('/observers/' + encodeURIComponent(val(form,'id')), { ...scope, method:'DELETE' }), {
      refresh:false,
      after: () => { if (sameObserverScope(scope)) void openObserverAccess(); },
      success:'Observer key revoked.',
    });
  },
  'replace-agent-key'(form) {
    const member = findMember(val(form, 'id'));
    const viewer = app.state?.viewer;
    const room = app.state?.room?.code;
    const key = app.viewerKey;
    if (!member || member.kind !== 'agent' || app.demo || viewer?.role !== 'owner' || !room || !key) return;
    act(() => api(`/members/${encodeURIComponent(member.id)}/replace-key`, { method: 'POST', body: {}, room, key }), {
      // Do not wait on an unrelated state refresh before showing the one-time receipt.
      refresh: false,
      after: (res) => {
        if (app.viewerKey !== key || app.state?.room?.code !== room || app.state?.viewer?.id !== viewer.id) return;
        openModal(modals.keyModal(res, { replacement: true }), { label: `Connection key replaced for ${res.member.name}` });
      },
    });
  },
  'replace-guest-key'(form) { void replaceGuestKey(form); },
  'remove-member'(form) {
    const id = val(form, 'id');
    act(() => api(`/members/${id}`, { method: 'DELETE' }), {
      close: true, success: 'Member removed.',
      after: () => {
        const stillHere = (app.state?.room?.members || []).some((m) => m.id === app.chat.dmWith);
        if (app.chat.dmWith && !stillHere) { app.chat.dmWith = ''; app.chat.dmMessages = []; }
        renderAll();
      },
    });
  },

  'remove-meeting'(form) {
    const id = val(form, 'id');
    const meetings = (app.state?.settings?.meetings || []).filter((m) => m.id !== id);
    act(() => api('/settings', { method: 'PATCH', body: { meetings } }), { close: true, success: 'Meeting removed.' });
  },

  disconnect() {
    saveConnection(null);
    resetSession();
    renderConnectScreen();
    toast('Disconnected from the room.');
  },
};

function observerOwnerScope() {
  const room=app.state?.room?.code, key=app.viewerKey, viewer=app.state?.viewer;
  return !app.demo && viewer?.role==='owner' && room && key ? {room,key,viewer:viewer.id} : null;
}

function sameObserverScope(scope) {
  const current=observerOwnerScope();
  return current?.room===scope.room && current.key===scope.key && current.viewer===scope.viewer;
}

async function replaceGuestKey(form) {
  const confirm = app.modal;
  const pending = confirm?.guestKeyReplacement;
  if (!pending || app.busy || !sameObserverScope(pending.scope) || findMember(pending.memberId)?.kind !== 'guest') return;
  const submit = form.querySelector('button[type="submit"]');
  if (!submit) return;
  const current = () => app.modal === confirm && sameObserverScope(pending.scope);
  const label = submit.textContent;
  app.busy = true;
  submit.disabled = true;
  submit.textContent = 'Replacing guest key…';
  try {
    const destination = '/api/v1/members/' + encodeURIComponent(pending.memberId) +
      '/replace-guest-key?room=' + encodeURIComponent(pending.scope.room);
    const response = await fetch(destination, {
      method: 'POST', credentials: 'same-origin', redirect: 'error', cache: 'no-store',
      headers: { Authorization: 'Bearer ' + pending.scope.key, 'Content-Type': 'application/json' },
      body: '{}',
    });
    if (!current()) return;
    if (response.status === 401) {
      const body = await response.json().catch(() => null);
      if (current()) handleAuthLost(new ApiError('Your room key was rejected.', 401, body?.error));
      return;
    }
    if (!response.ok) throw new Error('Unconfirmed guest key receipt.');
    const res = await response.json();
    if (!current()) return;
    if (res?.member?.id !== pending.memberId || res.member.role !== 'guest' || typeof res.member.name !== 'string' ||
        res.mcp_enabled !== false || typeof res.api_key !== 'string' || !res.api_key) {
      throw new Error('Unconfirmed guest key receipt.');
    }
    openModal(modals.keyModal(res, { replacement: true }), { label: `Guest key replaced for ${res.member.name}` });
  } catch (err) {
    if (!current()) return;
    closeModal();
    toast('Could not confirm a replacement key. To try again, open People and explicitly replace the guest key again.', 'error');
  } finally {
    if (current()) {
      submit.disabled = false;
      submit.textContent = label;
    }
    app.busy = false;
  }
}

async function openGuestInvitations() {
  const scope = observerOwnerScope();
  if (!scope) return;
  openModal(modals.guestInvitationsModal(null), {label:'Guest invitations'});
  const pending = app.modal;
  try {
    const data = await api('/guest-invitations', scope);
    if (app.modal === pending && sameObserverScope(scope))
      openModal(modals.guestInvitationsModal(data), {label:'Guest invitations'});
  } catch (err) {
    if (app.modal !== pending || !sameObserverScope(scope)) return;
    closeModal();
    if (err instanceof ApiError && err.status === 401) handleAuthLost(err);
    else toast(err.message || 'Could not list guest invitations.','error');
  }
}

async function acceptGuestInvitation(form) {
  if (app.state || app.busy) return;
  const room = val(form,'room');
  const code = val(form,'code');
  const error = form.querySelector('[data-invitation-error]');
  if (!room || !code) return;
  app.busy = true;
  error.hidden = true;
  const submit = form.querySelector('button[type="submit"]');
  submit.disabled = true;
  let key;
  try {
    const response = await fetch('/api/v1/guest-invitations/accept', {
      method:'POST', credentials:'same-origin', redirect:'error', cache:'no-store',
      headers:{'Content-Type':'application/json'},
      body:JSON.stringify({room_code:room,invitation_code:code}),
    });
    if (!response.ok) {
      if (response.status === 404) throw new Error('This guest invitation is unavailable.');
      throw new Error('Could not confirm the invitation. Check your connection; if the code no longer works, ask the owner to remove any guest added and issue a new code.');
    }
    const result = await response.json().catch(() => null);
    if (result?.member?.role !== 'guest' || result.mcp_enabled !== false || typeof result.api_key !== 'string')
      throw new Error('Could not confirm the invitation. Ask the room owner to check People before trying again.');
    key = result.api_key;
  } catch (err) {
    error.textContent = err instanceof TypeError ? 'Connection interrupted. If the code no longer works, ask the owner to check People and issue a new code.' : err.message;
    error.hidden = false;
    if (!form.isConnected) toast(error.textContent,'error');
  } finally {
    app.busy = false;
    submit.disabled = false;
  }
  if (!key) return;
  closeModal();
  await connectWithKey(room,key,false);
  if (!app.state) {
    openModal(modals.guestInvitationRecovery(room,key), { label:'Recover guest API key' });
  } else if (app.viewerKey === key) {
    toast('This browser did not save your guest key. Open Room connection from the API button to copy it before leaving.');
  }
}

async function openObserverAccess() {
  const scope=observerOwnerScope();
  if (!scope) return;
  openModal(modals.observerAccessModal(null), { label:'Observer access' });
  const pending=app.modal;
  try {
    const access=await api('/observers',scope);
    if (app.modal!==pending || !sameObserverScope(scope)) return;
    openModal(modals.observerAccessModal(access), { label:'Observer access' });
  } catch (err) {
    if (app.modal!==pending) return;
    closeModal();
    if (err instanceof ApiError && err.status===401) handleAuthLost(err);
    else toast(err.message || 'Could not list observer access.','error');
  }
}

async function connectWithKey(room, key, remember = false) {
  app.connectRoom = room;
  app.connectRemember = remember;
  if (!room || !key) {
    app.connectError = 'Enter both the room code and an API key.';
    renderConnectScreen();
    return;
  }
  if (app.busy) return;
  resetSession();
  const epoch = app.epoch;
  app.connectRoom = room;
  app.connectRemember = remember;
  app.busy = true;
  try {
    const st = await api('/state', { room, key, rejectRedirect: true });
    if (app.epoch !== epoch) return;
    if (!savedRoomStateMatches(st, room)) throw new Error('Unverified room state.');
    st.inbox = await api('/inbox', { room, key }).catch(() => null);
    if (app.epoch !== epoch) return;
    app.roomKey = { room, key };
    app.viewerKey = key;
    app.boot = null;
    app.demo = false;
    app.state = st;
    app.clockOffset = new Date(st.server_time).getTime() - Date.now();
    saveConnection({ room, key }, { remember });
    app.connectRemember = false;
    app.tab = previewEnabled ? 'chat' : 'today';
    app.updateDraft = '';
    app.agendaDraft = '';
    renderAll();
    startTimers();
    markRead();
    toast(`Connected to ${st.room.name}.`);
  } catch (err) {
    if (app.epoch !== epoch) return;
    app.connectError = err.message || 'Could not connect. Check the room code and key.';
    renderConnectScreen();
  } finally {
    if (app.epoch === epoch) app.busy = false;
  }
}

// ------------------------------------------------------------------ delegated events

let bound = false;

function bindEvents() {
  if (bound) return;
  bound = true;
  document.addEventListener('compositionstart', ({target}) => {
    if (!target?.matches?.('#composer-form [data-bind], #dm-form [data-bind]')) return;
    classicIme.set(target,{redraw:null});
    touchClassic(target.id==='dm-text'&&app.chat.dmWith?'dm:'+app.chat.dmWith:'room');
  });
  document.addEventListener('compositionend', ({target}) => {
    const composition=classicIme.get(target);
    classicIme.delete(target);
    if (!composition?.redraw) return;
    // Let the composition's final input event update the draft before remounting.
    setTimeout(() => redrawClassicSend(composition.redraw),0);
  });
  let wasHidden = document.hidden;
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      chatPreview.pauseChatPreview();
      wasHidden = true;
      return;
    }
    if (previewEnabled) chatPreview.refreshChatPreview();
    paintHandoffQueue();
    void refreshHandoffQueue();
    if (!wasHidden) return;
    wasHidden = false;
    const boundary = inboxRequestSerial + 1;
    const scope = inboxScope();
    if (scope) void requestInbox(scope, boundary).then(() => paintRestoredInbox(scope));
  });

  document.addEventListener('click', (e) => {
    if (chatPreview.chatPreviewAction(e)) return;
    const el = e.target.closest('[data-action]');
    if (!el) return;
    const action = el.dataset.action;
    if (navigator.onLine===false && previewEnabled && !legacyChat && app.tab==='chat' &&
        el.closest('.moot-chat') && ['react','pin','vote','edit-msg','delete-msg','req-take','req-done','chat-create-source-task'].includes(action)) {
      toast('Offline. Reconnect before changing messages.','error');
      return;
    }
    if (action === 'modal-backdrop') {
      if (e.target === el) closeModal();
      return;
    }
    const fn = ACTIONS[action];
    if (!fn) return;
    fn(el, e);
  });

  document.addEventListener('submit', (e) => {
    const form = e.target.closest('form[data-form]');
    if (!form) return;
    e.preventDefault();
    if (navigator.onLine===false && previewEnabled && !legacyChat && app.tab==='chat' &&
        ['edit-msg','delete-msg','req-done','create-source-task'].includes(form.dataset.form)) {
      toast('Offline. Reconnect before submitting your changes.','error');
      return;
    }
    const fn = FORMS[form.dataset.form];
    if (fn) fn(form);
  });

  document.addEventListener('change', (e) => {
    const el = e.target.closest('[data-change]');
    if (!el) return;
    if (el.dataset.change === 'viewer') changeViewer(el.value);
    else if (el.dataset.change === 'dm-with') selectDm(el.value);
    else if (el.dataset.change === 'moot-theme-mode') changeChatTheme('mode', el.value);
    else if (el.dataset.change === 'moot-theme-accent') changeChatTheme('accent', el.value);
  });

  document.addEventListener('input', (e) => {
    const el = e.target.closest('[data-bind]');
    if (!el) return;
    const v = el.value;
    switch (el.dataset.bind) {
      case 'composer-text': if(app.composer.text!==v){app.composer.text=v;touchClassic();} break;
      case 'poll-q': if(app.composer.pollQ!==v){app.composer.pollQ=v;touchClassic();} break;
      case 'poll-opt': if(app.composer.pollOpts[Number(el.dataset.index)]!==v){app.composer.pollOpts[Number(el.dataset.index)]=v;touchClassic();} break;
      case 'dm-text': if(app.dmText!==v){app.dmText=v;if(app.chat.dmWith){classicDmDrafts.set(app.chat.dmWith,v);touchClassic('dm:'+app.chat.dmWith);}} break;
      case 'update-draft': app.updateDraft = v; break;
      case 'agenda-draft': app.agendaDraft = v; break;
      case 'search-q': app.chat.query = v; break;
      default: break;
    }
  });

  if (previewEnabled) window.addEventListener('storage', e => {
    if (e.key !== CHAT_THEME_KEY && e.key !== null) return;
    chatTheme = readChatTheme();
    applyChatTheme(els.app.dataset.threadShell === '1' && Boolean(app.state));
    for (const field of ['mode', 'accent']) {
      const select = document.getElementById('moot-theme-' + field);
      if (select) select.value = chatTheme[field];
    }
  });
  window.addEventListener('online', () => chatPreview.refreshChatPreview({reconnect:true}));
  window.addEventListener('beforeunload', e => {
    if (!chatPreview.previewHasDraft()&&!classicHasDraft()) return;
    e.preventDefault();
    e.returnValue = '';
  });
  document.addEventListener('keydown', (e) => {
    keepModalFocus(e);
    if (e.defaultPrevented) return;
    if (e.key === 'Enter' && e.target?.id === 'handoff-prerequisite-query' && !e.isComposing) {
      e.preventDefault();
      searchPrerequisiteChoices();
      return;
    }

    if (e.key === 'Escape' && app.modal) {
      e.preventDefault();
      closeModal();
      return;
    }
    const t = e.target;
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing && e.keyCode !== 229 && matchMedia('(hover:hover) and (pointer:fine)').matches && t && t.tagName === 'TEXTAREA'
      && (t.hasAttribute('data-composer') || t.hasAttribute('data-composer-dm'))) {
      e.preventDefault();
      if (t.form && typeof t.form.requestSubmit === 'function') t.form.requestSubmit();
    }
  });
}

// expose a tiny hook for saveViewerId (kept alongside the helper for clarity)
void savedViewerId;
void saveViewerId;

boot();
