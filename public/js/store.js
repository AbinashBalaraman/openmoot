// Shared client state, API access, toasts and modal helpers.

// The entry URL never selects another shell. The saved identity remains tab-scoped.
export const app = {
  epoch: 0,
  sessionAbort: new AbortController(),
  boot: null,
  state: null,
  tab: 'chat',
  viewerKey: null,
  roomKey: null,
  demo: false,
  clockOffset: 0,
  busy: false,
  modal: null,
  chat: { mode: 'room', dmWith: '', dmMessages: [], results: null, query: '', selected: null },
  composer: { text: '', replyTo: null, poll: false, pollQ: '', pollOpts: ['', ''], project: '' },
  taskFilter: 'all',
  reqFilter: 'all',
  showConnect: false,
  connectError: '',
  settingsDraft: null,
  autoTimer: null,
};

export class ApiError extends Error {
  constructor(message, status = 0, jsonError = null) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.jsonError = jsonError;
  }
}

export function roomCode() {
  return app.state?.room?.code || app.boot?.room?.code || app.roomKey?.room || '';
}

export function isOwner() {
  return app.state?.viewer?.role === 'owner' || app.state?.viewer?.kind === 'owner';
}

export async function api(path, { method = 'GET', body, room, key, rejectRedirect = false, signal = app.sessionAbort.signal } = {}) {
  const code = room ?? roomCode();
  const k = key ?? app.viewerKey;
  const url = path==='/state'?'/api/v1/state?profile_avatars=1':path.startsWith('/api/') || path.startsWith('/healthz') ? path : `/api/v1${path}`;
  const sep = url.includes('?') ? '&' : '?';
  const full = code && !url.startsWith('/healthz') ? `${url}${sep}room=${encodeURIComponent(code)}` : url;
  const headers = {};
  if (k) headers.Authorization = `Bearer ${k}`;
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  let res;
  try {
    res = await fetch(full, {
      method,
      headers,
      signal,
      cache: 'no-store',
      redirect: rejectRedirect ? 'error' : 'follow',
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
  } catch (error) {
    if (signal?.aborted) throw error;
    throw new ApiError('Cannot reach the OpenMoot server. Is it still running?', 0);
  }
  let raw;
  try { raw = await res.text(); }
  catch (error) {
    if (signal?.aborted) throw error;
    throw new ApiError('The connection dropped before confirmation.', 0);
  }
  let data = null;
  let parsed = false;
  if (raw) {
    try { data = JSON.parse(raw); parsed = true; } catch { data = { error: raw }; }
  }
  if (!res.ok) {
    const msg = data && (typeof data.error === 'string' ? data.error : data.error?.message || data.message);
    const jsonError = parsed && /^application\/json(?:;|$)/i.test(res.headers.get('content-type') || '') &&
      typeof data?.error === 'string' ? data.error : null;
    throw new ApiError(msg || `Request failed with status ${res.status}.`, res.status, jsonError);
  }
  return data;
}

export function toast(text, kind = 'ok') {
  const root = document.getElementById('toast-root');
  if (!root) return;
  const el = document.createElement('div');
  el.className = `toast${kind === 'error' ? ' toast--error' : ''}`;
  el.setAttribute('role', kind === 'error' ? 'alert' : 'status');
  el.textContent = text;
  root.appendChild(el);
  while (root.children.length > 4) root.removeChild(root.firstElementChild);
  setTimeout(() => { if (el.isConnected) el.remove(); }, kind === 'error' ? 6000 : 3800);
}

export const CHAT_THEME_KEY = 'openmoot.chat-theme.v1';
export const CHAT_THEME_MODES = Object.freeze({ system: 'System', light: 'Light', dark: 'Dark' });
export const CHAT_THEME_ACCENTS = Object.freeze({ green: 'OpenMoot Green', ocean: 'Ocean Blue', plum: 'Plum', amber: 'Amber' });
const CHAT_THEME_DEFAULT = Object.freeze({ mode: 'system', accent: 'ocean' });

export function normalizeChatTheme(value) {
  const allow = (field, options) => typeof value?.[field] === 'string' &&
    Object.hasOwn(options, value[field]) ? value[field] : CHAT_THEME_DEFAULT[field];
  return { mode: allow('mode', CHAT_THEME_MODES), accent: allow('accent', CHAT_THEME_ACCENTS) };
}

export function readChatTheme(storage) {
  try {
    return normalizeChatTheme(JSON.parse((storage ?? globalThis.localStorage).getItem(CHAT_THEME_KEY)));
  } catch {
    return { ...CHAT_THEME_DEFAULT };
  }
}

export function saveChatTheme(value, storage) {
  const theme = normalizeChatTheme(value);
  try {
    (storage ?? globalThis.localStorage).setItem(CHAT_THEME_KEY, JSON.stringify(theme));
    return { theme, remembered: true };
  } catch {
    return { theme, remembered: false };
  }
}

const DIALOG_CONTROLS = 'a[href], button, input:not([type=hidden]), select, textarea, summary, [tabindex]';

function visibleDialogControl(el) {
  return Boolean(el?.isConnected && !el.matches(':disabled') && !el.closest('[hidden], [inert]') &&
    getComputedStyle(el).visibility === 'visible' && el.getClientRects().length);
}

function dialogTabStops(dialog) {
  return [...dialog.querySelectorAll(DIALOG_CONTROLS)].filter((el) => el.tabIndex >= 0 && visibleDialogControl(el));
}

export function openModal(html, { wide = false, label = 'Dialog' } = {}) {
  const root = document.getElementById('modal-root');
  if (!root) return;
  const shell = document.getElementById('app');
  const active = document.activeElement;
  // Async dialog refreshes must not replace the original invoking control.
  const opener = app.modal?.opener || (shell?.contains(active) ? active : null);
  app.modal?.dispose?.();
  app.modal = { wide, opener };
  root.innerHTML =
    `<div class="modal-backdrop" data-action="modal-backdrop">` +
    `<div class="modal${wide ? ' modal--wide' : ''}" role="dialog" aria-modal="true" aria-label="${escapeAttr(label)}" tabindex="-1">` +
    html +
    `</div></div>`;
  if (shell) shell.inert = true;
  const dialog = root.querySelector('[role="dialog"]');
  const autofocus = dialog.querySelector('[data-autofocus]');
  const initial = visibleDialogControl(autofocus) ? autofocus : (dialogTabStops(dialog)[0] || dialog);
  initial.focus({ preventScroll: true });
}

export function keepModalFocus(event) {
  if (!app.modal || event.key !== 'Tab' || event.altKey || event.ctrlKey || event.metaKey || event.defaultPrevented) return;
  const dialog = document.querySelector('#modal-root [role="dialog"]');
  if (!dialog) return;
  const stops = dialogTabStops(dialog);
  const active = document.activeElement;
  const index = stops.indexOf(active);
  if (index !== -1) {
    if (event.shiftKey ? index > 0 : index < stops.length - 1) return;
  } else if (dialog.contains(active)) {
    // A programmatically focused heading isn't itself a Tab stop. Keep
    // native reading order when it still has an in-dialog neighbor in the
    // direction of travel (for example a freshly opened checkpoint history).
    const direction = event.shiftKey ? Node.DOCUMENT_POSITION_PRECEDING : Node.DOCUMENT_POSITION_FOLLOWING;
    if (stops.some((el) => active.compareDocumentPosition(el) & direction)) return;
  }
  event.preventDefault();
  const wrap = event.shiftKey ? stops.at(-1) : stops[0];
  (wrap || dialog).focus({ preventScroll: !wrap });
}

export function closeModal() {
  const root = document.getElementById('modal-root');
  const closing = app.modal;
  app.modal = null;
  closing?.dispose?.();
  if (root) root.innerHTML = '';
  if (!closing) return;
  const shell = document.getElementById('app');
  if (shell) shell.inert = false;
  const requested = closing.returnFocus?.();
  const restore = visibleDialogControl(requested) ? requested : closing.opener;
  if (visibleDialogControl(restore)) restore.focus({ preventScroll: true });
}

function escapeAttr(v) {
  return String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

// ---- viewer selection (demo) & saved connection (non-demo) ----

const VIEWER_PREFIX = 'openmoot.viewer.';
const CONN_KEY = 'openmoot.connection';
const TAB_CONN_KEY = 'openmoot.tab-connection';
export const TAB_DRAFT_RECOVERY_KEY = 'openmoot.tab-drafts.v1';
export const TAB_DRAFT_MARKER_PREFIX = 'openmoot-draft-tab:';
export function clearTabDraftStorage(){
  let cleared=false;try{sessionStorage.removeItem(TAB_DRAFT_RECOVERY_KEY);cleared=sessionStorage.getItem(TAB_DRAFT_RECOVERY_KEY)===null;}catch{}
  try{if(window.name.startsWith(TAB_DRAFT_MARKER_PREFIX))window.name='';}catch{}
  return cleared;
}
export function canRememberTabDrafts(){
  const conn=savedConnection();
  return !app.demo&&Boolean(tabRemembersKey&&conn&&app.state?.room?.code===conn.room&&app.viewerKey===conn.key);
}
// undefined = not yet picked. null = intentionally signed out in this tab.
let tabConnection;
let tabRemembersKey = false;

export function savedViewerId(code) {
  try { return localStorage.getItem(VIEWER_PREFIX + code) || ''; } catch { return ''; }
}

export function saveViewerId(code, id) {
  try { localStorage.setItem(VIEWER_PREFIX + code, id); } catch { /* private mode */ }
}

function parseConnection(raw) {
  try {
    const value = JSON.parse(raw);
    return typeof value?.room === 'string' && value.room &&
      typeof value?.key === 'string' && value.key ? { room: value.room, key: value.key } : null;
  } catch { return null; }
}

function browserDefaultConnection() {
  try { return parseConnection(localStorage.getItem(CONN_KEY)); } catch { return null; }
}

export function savedConnection() {
  if (tabConnection !== undefined) return tabConnection;
  try {
    const picked = sessionStorage.getItem(TAB_CONN_KEY);
    if (picked !== null) {
      tabConnection = parseConnection(picked);
    } else {
      // New tabs may start with the one existing browser-wide default. Pin
      // that choice before the first verification request, including a failed
      // request, so a different tab can't redirect a pending retry.
      const remembered = browserDefaultConnection();
      sessionStorage.setItem(TAB_CONN_KEY, JSON.stringify(remembered));
      tabConnection = remembered;
    }
  } catch {
    // When this tab cannot keep its own choice, require explicit sign-in
    // instead of guessing which other tab's connection a reload should use.
    tabConnection = null;
  }
  tabRemembersKey = Boolean(tabConnection);
  return tabConnection;
}

export function saveConnection(conn, { remember = false } = {}) {
  if(!conn)clearTabDraftStorage();
  const previous = savedConnection();
  const previousWasSaved = tabRemembersKey;
  tabConnection = conn;
  tabRemembersKey = false;
  try {
    // Persist a signed-out marker, not the key, for a live memory-only tab.
    // Otherwise reloading it could silently switch to another tab's default.
    sessionStorage.setItem(TAB_CONN_KEY, JSON.stringify(remember ? conn : null));
    tabRemembersKey = Boolean(conn && remember);
  } catch {
    try { sessionStorage.removeItem(TAB_CONN_KEY); } catch { /* unavailable */ }
  }
  try {
    if (conn) {
      if (tabRemembersKey && remember !== 'tab') localStorage.setItem(CONN_KEY, JSON.stringify(conn));
    } else if (previousWasSaved) {
      // Sign out of this tab. Forget the persistent default only if it is
      // the same connection, never another team's more recent sign-in.
      const remembered = browserDefaultConnection();
      if (previous && remembered?.room === previous.room && remembered.key === previous.key) {
        localStorage.removeItem(CONN_KEY);
      }
    }
  } catch { /* storage unavailable */ }
}

export function applyDemoViewer(memberId) {
  const b = app.boot;
  if (!b || !b.demo) return;
  const chosen = b.members.find((m) => m.id === memberId) || b.members.find((m) => m.id === b.default_member_id) || b.members[0];
  if (!chosen) return;
  app.viewerKey = chosen.api_key;
  app.roomKey = b.room_key;
  app.viewerId = chosen.id;
  saveViewerId(b.room.code, chosen.id);
}
