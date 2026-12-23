// Topbar, timetable, navigation, Today tab and context panel.

import { app, CHAT_THEME_MODES, CHAT_THEME_ACCENTS } from './store.js';
import {
  esc, plural, fmtDateShort, fmtTime, clockParts, countdown, leftLabel, msgTime, avatarFor,
  renderMessage, emptyLine, statusLabel,
} from './ui.js';

export const ICONS = {
  today: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="4.5" width="18" height="16.5" rx="3"/><path d="M3 9.5h18M8 2.8v3.4M16 2.8v3.4M8 14h2.2M13.8 14H16M8 17.4h2.2"/></svg>',
  chat: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20.5 11.6a8.4 8.4 0 0 1-9 8.4 9.5 9.5 0 0 1-3-.6L3.5 21l1.8-4.6a8.1 8.1 0 0 1-1.2-4.3 8.4 8.4 0 0 1 9-8.4 8.4 8.4 0 0 1 7.4 7.9Z"/><path d="M8.2 10.8h.1M12 10.8h.1M15.8 10.8h.1"/></svg>',
  tasks: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3.5" y="3.5" width="17" height="17" rx="3.5"/><path d="m8 12.2 2.7 2.7 5.3-5.6"/></svg>',
  inbox: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="2"/><path d="m4 7 8 6 8-6"/></svg>',
  requests: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 13.5 6.2 5h11.6L20 13.5v4.2a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-4.2Z"/><path d="M4 13.5h4l1.2 2.2h5.6L16 13.5h4M12 7v4M10 9.2h4"/></svg>',
  files: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M13.5 3.5H7A2.5 2.5 0 0 0 4.5 6v12A2.5 2.5 0 0 0 7 20.5h10a2.5 2.5 0 0 0 2.5-2.5V9.5l-6-6Z"/><path d="M13.5 3.5v6h6M8.5 13h7M8.5 16.5h4.5"/></svg>',
  people: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="9" cy="8.5" r="3.2"/><path d="M3.5 19.5a5.5 5.5 0 0 1 11 0M16 5.7a3 3 0 0 1 0 5.7M17.5 14.4a4.6 4.6 0 0 1 3 4.6"/></svg>',
  settings: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 7h10M18 7h2M4 17h2M10 17h10M4 12h4M12 12h8"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/><circle cx="10" cy="12" r="2"/></svg>',
  api: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m8 8-4 4 4 4M16 8l4 4-4 4M13.5 5l-3 14"/></svg>',
  lock: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="4.5" y="10.5" width="15" height="10" rx="2.5"/><path d="M8 10.5V8a4 4 0 0 1 8 0v2.5"/></svg>',
};

export const TABS = [
  { id: 'today', label: 'Today', num: '01' },
  { id: 'chat', label: 'Chat', num: '02' },
  { id: 'tasks', label: 'Tasks', num: '03' },
  { id: 'requests', label: 'Requests', num: '04' },
  { id: 'files', label: 'Files', num: '05' },
  { id: 'people', label: 'People', num: '06' },
  { id: 'inbox', label: 'Inbox', num: '07' },
  { id: 'settings', label: 'Settings', num: '08' },
];

export function navCounts(state) {
  const viewer = state.viewer || {};
  const tasks = state.tasks || [];
  const requests = state.requests || [];
  const activeTasks = tasks.filter((t) => t.status !== 'done' && t.status !== 'cancelled').length;
  const reqActive = requests.filter((r) => r.status !== 'done').length;
  const reqOpen = requests.filter((r) => r.status === 'open').length;
  const inboxVisible = (state.inbox?.items || []).filter((i) => i.status === 'open' && i.recipient_id === viewer.id).length;
  const exactInbox = state.inbox?.open_received_total;
  const inboxOpen = Number.isSafeInteger(exactInbox) && exactInbox >= 0 ? exactInbox : inboxVisible;
  return {
    today: null,
    inbox: inboxOpen ? { n: inboxOpen, hot: true, label: `${inboxOpen} needing attention` } : null,
    chat: viewer.unread > 0 ? { n: viewer.unread, hot: true, label: `${viewer.unread} unread` } : null,
    tasks: activeTasks ? { n: activeTasks, hot: false, label: `${activeTasks} active` } : null,
    requests: reqActive ? { n: reqActive, hot: reqOpen > 0, label: `${reqActive} needing attention` } : null,
    files: (state.files || []).length ? { n: state.files.length, hot: false, label: `${state.files.length} files` } : null,
    people: (state.room?.members || []).length ? { n: state.room.members.length, hot: false, label: `${state.room.members.length} members` } : null,
    settings: null,
  };
}

export function renderTopbarRoom(state) {
  const room = state.room || {};
  return `<span class="topbar-room-name" title="${esc(room.name)}">${esc(room.name)}</span><span class="room-code-chip" title="Room code">${esc(room.code)}</span>`;
}

export function renderStatusPill(state) {
  const t = state.today || {};
  const open = t.open;
  if (open && open.kind === 'meeting') {
    return `<span class="status-pill is-meeting" id="status-pill"><span class="pill-text">Meeting · ${esc(open.name)}</span></span>`;
  }
  if (open && open.kind === 'checkin') {
    return `<span class="status-pill" id="status-pill"><span class="pill-text">Check-in open</span></span>`;
  }
  const next = (t.checkins && t.checkins.next) || null;
  return `<span class="status-pill is-idle" id="status-pill"><span class="pill-text">Idle${next ? ` · next ${esc(next)}` : ''}</span></span>`;
}

export function renderTopbarViewer(state) {
  const members = state.room?.members || [];
  const viewer = state.viewer || {};
  const infoBtn = `<button type="button" class="tb-icon" data-action="api-info" aria-label="API and MCP connection" title="API &amp; MCP">${ICONS.api}</button>`;
  if (app.boot?.demo) {
    const opts = members.map((m) => {
      const suffix = m.role === 'owner' ? ' (owner)' : m.app ? ` · ${m.app}` : '';
      return `<option value="${esc(m.id)}"${m.id === viewer.id ? ' selected' : ''}>${esc(m.name)}${esc(suffix)}</option>`;
    }).join('');
    return (
      `<span class="viewer-label">Viewing as</span>` +
      `<select class="select-dark" id="viewer-select" data-change="viewer" aria-label="Viewing as">${opts}</select>` +
      infoBtn
    );
  }
  return `${avatarFor(viewer.name, { size: 'sm', kind: viewer.kind })}<span class="tb-who" title="${esc(viewer.name)}">${esc(viewer.name)}</span>${infoBtn}` +
    `<button type="button" class="tb-icon" data-action="disconnect" aria-label="Disconnect this tab" title="Disconnect this tab">${ICONS.lock}</button>`;
}

export function isClosedMeetingRun(meeting) {
  return meeting?.kind === 'meeting' && meeting.status === 'closed' &&
    typeof meeting.key === 'string' && /^[ar][1-9]\d*$/.test(meeting.key);
}

export function renderTimetable(state, nowMs) {
  const t = state.today || {};
  const items = [];
  for (const m of t.meetings || []) {
    let st = 'upcoming';
    if (m.status === 'open') st = 'open';
    else if (m.status === 'closed') st = 'done';
    let stateText = 'Scheduled';
    if (st === 'open') stateText = leftLabel(m.closes_at, nowMs);
    else if (st === 'done') stateText = 'Closed';
    else if (m.started) stateText = 'Starting';
    items.push({ type: 'meeting', label: m.name, time: m.opens, opens_at: m.opens_at, st, stateText, closedKey: isClosedMeetingRun(m) ? m.key : null });
  }
  const ck = t.checkins || {};
  for (const c of ck.today || []) {
    let st = 'upcoming';
    let stateText = 'Upcoming';
    if (c.status === 'open') { st = 'open'; stateText = leftLabel(c.closes_at, nowMs); }
    else if (c.status === 'done') { st = 'done'; stateText = `Held · ${plural(c.came, 'here')}`; }
    else if (c.status === 'upcoming') { st = 'upcoming'; stateText = 'Upcoming'; }
    else { st = 'missed'; stateText = c.overlapped ? 'Overlapped' : 'Skipped'; }
    items.push({ type: 'checkin', label: 'Check-in', time: c.opens, opens_at: c.opens_at, st, stateText });
  }
  items.sort((a, b) => (new Date(a.opens_at) - new Date(b.opens_at)) || (a.type === 'meeting' ? -1 : 1));

  const head =
    `<div class="timetable-head">` +
    `<span class="tt-kicker">Today</span>` +
    `<span class="tt-date">${esc(fmtDateShort(nowMs))}</span>` +
    `<span class="tt-zone">${esc(t.zone_name || state.room?.timezone || '')}</span>` +
    `<span class="tt-swipe">swipe →</span>` +
    `</div>`;
  if (!items.length) {
    return head + `<div class="strip-track"><p class="strip-empty">No check-ins or meetings on today's timetable.</p></div>`;
  }
  const slots = items.map((it) =>
    `<div class="slot slot--${it.st}${it.type === 'meeting' ? ' slot--meeting' : ''}" role="listitem" title="${esc(`${it.label} at ${it.time} — ${it.stateText}`)}">` +
    `<span class="slot-time"${it.closedKey ? ` id="meeting-time-${esc(it.closedKey)}"` : ''}>${esc(it.time)}</span>` +
    `<span class="slot-label"${it.closedKey ? ` id="meeting-name-${esc(it.closedKey)}"` : ''}>${esc(it.label)}</span>` +
    `<span class="slot-state">${esc(it.stateText)}</span>` +
    (it.closedKey ? `<button class="slot-updates" type="button" id="meeting-updates-${esc(it.closedKey)}" data-action="meeting-view-updates" data-key="${esc(it.closedKey)}" aria-describedby="meeting-name-${esc(it.closedKey)} meeting-time-${esc(it.closedKey)}">View updates</button>` : '') +
    `</div>`
  ).join('');
  return head + `<div class="strip-track" role="list" aria-label="Today's schedule">${slots}</div>`;
}

const PREVIEW_TABS = [
  {id:'chat',label:'Chats'}, {id:'tasks',label:'Work'}, {id:'inbox',label:'Inbox'},
  {id:'today',label:'Meetings'}, {id:'more',label:'More', icon:'settings'},
];
const PREVIEW = new URLSearchParams(globalThis.location?.search || '').get('chats')==='1';
const currentNav = id => id===app.tab || id==='tasks'&&app.tab==='requests' || id==='more'&&['files','settings','people'].includes(app.tab);
export function renderPreviewMore(theme) {
  const options = (list, chosen) => Object.entries(list).map(([id, label]) =>
    `<option value="${id}"${id === chosen ? ' selected' : ''}>${esc(label)}</option>`).join('');
  return '<section class="panel"><h1>More</h1><div class="moot-detail-actions">' +
    [['files','Files & attachments'],['people','People & invitations'],['settings','Settings & connection']].map(([id,label]) =>
      '<button class="btn btn-soft" type="button" data-action="tab" data-tab="'+id+'">'+label+'</button>').join('') +
    '<button class="btn btn-soft" type="button" data-action="api-info">API &amp; MCP</button></div></section>' +
    `<section class="panel moot-appearance" aria-labelledby="moot-appearance-title">
      <h2 id="moot-appearance-title">Appearance</h2>
      <p id="moot-appearance-note" class="muted">These choices only affect Chats in this browser. System follows your device.</p>
      <div class="moot-appearance-fields">
        <div class="field"><label for="moot-theme-mode">Color mode</label>
          <select id="moot-theme-mode" data-change="moot-theme-mode" aria-describedby="moot-appearance-note">${options(CHAT_THEME_MODES, theme.mode)}</select></div>
        <div class="field"><label for="moot-theme-accent">Accent color</label>
          <select id="moot-theme-accent" data-change="moot-theme-accent">${options(CHAT_THEME_ACCENTS, theme.accent)}</select></div>
      </div>
      <p id="moot-appearance-status" role="status"></p>
    </section>`;
}
export function renderRail(state) {
  if (PREVIEW) return renderTabbar(state);
  const counts = navCounts(state);
  const nav = TABS.map((t) => {
    const c = counts[t.id];
    const active = app.tab === t.id;
    return (
      `<button type="button" class="nav-btn${active ? ' is-active' : ''}" data-action="tab" data-tab="${t.id}" aria-current="${active ? 'page' : 'false'}">` +
      `<span class="nav-num">${t.num}</span><span class="nav-label">${t.label}</span>` +
      (c ? `<span class="nav-count${c.hot ? ' is-hot' : ''}" aria-label="${esc(c.label)}">${c.n}</span>` : '') +
      `</button>`
    );
  }).join('');
  return (
    `<div class="rail-card"><div class="nav-list">${nav}</div></div>` +
    `<div class="rail-note">` +
    `<div class="rail-note-title"><span>Agents welcome</span><span class="rail-dot" aria-hidden="true"></span></div>` +
    `<div class="rail-code">${esc(state.room?.code)}</div>` +
    `<p>Every button here is also a REST call and an MCP tool. Hand an agent a key and it can check in, take tasks and post updates.</p>` +
    `<button type="button" class="btn btn-sm btn-primary" data-action="api-info">API &amp; MCP →</button>` +
    `</div>`
  );
}

export function renderTabbar(state) {
  const counts = navCounts(state);
  return (PREVIEW ? PREVIEW_TABS : TABS).map((t) => {
    const c = counts[t.id];
    const active = PREVIEW ? currentNav(t.id) : app.tab === t.id;
    return (
      `<button type="button" class="tab-btn${active ? ' is-active' : ''}" data-action="tab" data-tab="${t.id}" aria-current="${active ? 'page' : 'false'}">` +
      `${ICONS[t.icon || t.id]}<span>${t.label}</span>` +
      (c ? `<span class="tab-badge">${c.n}</span>` : '') +
      `</button>`
    );
  }).join('');
}

// ---- Composer ----

export function renderComposer(state) {
  const c = app.composer;
  const replyParent = c.replyTo ? (state.messages || []).find((m) => m.id === c.replyTo) : null;
  const replyChip = c.replyTo
    ? `<div class="reply-chip"><span>Replying to ${esc(replyParent ? replyParent.author : `#${c.replyTo}`)}: ${esc(replyParent ? String(replyParent.text).slice(0, 70) : '')}</span><button type="button" class="pin-unpin" data-action="cancel-reply" aria-label="Cancel reply">×</button></div>`
    : '';
  let pollForm = '';
  if (c.poll) {
    const opts = c.pollOpts.map((v, i) =>
      `<div class="reply-chip"><input type="text" id="poll-option-${i}" name="pollopt" data-bind="poll-opt" data-index="${i}" value="${esc(v)}" maxlength="80" placeholder="Option ${i + 1}" aria-label="Poll option ${i + 1}" required>` +
      (c.pollOpts.length > 2 ? `<button type="button" class="pin-unpin" data-action="poll-opt-remove" data-index="${i}" aria-label="Remove option ${i + 1}">×</button>` : '') +
      `</div>`
    ).join('');
    pollForm =
      `<div class="poll-form">` +
      `<div class="field"><label for="poll-question">Poll question</label><input type="text" id="poll-question" name="pollq" data-bind="poll-q" value="${esc(c.pollQ)}" maxlength="160" placeholder="What should we ship first?" required></div>` +
      `<div class="poll-opts">${opts}</div>` +
      (c.pollOpts.length < 6 ? `<div><button type="button" class="btn btn-sm btn-ghost" data-action="poll-opt-add">+ Add option</button></div>` : '') +
      `</div>`;
  }
  const placeholder = c.poll ? 'Optional intro for your poll…' : 'Message the room…';
  return (
    `<form class="composer" id="composer-form" data-form="composer">` +
    replyChip + pollForm +
    `<div class="composer-row">` +
    `<label class="visually-hidden" for="composer-text">Message the room</label>` +
    `<textarea id="composer-text" name="text" rows="2" maxlength="8000" placeholder="${placeholder}" data-bind="composer-text" data-composer>${esc(c.text)}</textarea>` +
    `</div>` +
    `<div class="composer-tools">` +
    `<button type="submit" class="btn btn-primary btn-sm">Send</button>` +
    `<button type="button" class="btn btn-sm btn-ghost toggle-btn${c.poll ? ' is-on' : ''}" data-action="toggle-poll" aria-pressed="${c.poll ? 'true' : 'false'}">${c.poll ? 'Remove poll' : 'Add poll'}</button>` +
    `<span class="spacer"></span>` +
    `<span class="composer-hint">${c.poll ? 'Poll · 2–6 options' : 'Enter sends · Shift+Enter new line'}</span>` +
    `</div>` +
    `</form>`
  );
}

// ---- Today tab ----

function findNext(state, nowMs) {
  const t = state.today || {};
  const list = [];
  for (const m of t.meetings || []) {
    if (m.status === 'upcoming' && new Date(m.opens_at).getTime() > nowMs - 60000) {
      list.push({ type: 'meeting', label: m.name, time: m.opens, opens_at: m.opens_at, meta: `runs until ${m.closes}` });
    }
  }
  for (const c of t.checkins?.today || []) {
    if (c.status === 'upcoming' && new Date(c.opens_at).getTime() > nowMs - 60000) {
      list.push({ type: 'checkin', label: 'Check-in', time: c.opens, opens_at: c.opens_at, meta: `until ${c.closes}` });
    }
  }
  list.sort((a, b) => new Date(a.opens_at) - new Date(b.opens_at));
  return list[0] || null;
}

function stat(label, value) {
  return `<div class="now-stat"><span class="now-stat-label">${esc(label)}</span><span class="now-stat-value">${esc(value)}</span></div>`;
}

export function renderNowCard(state, nowMs) {
  const t = state.today || {};
  const open = t.open;
  const viewer = state.viewer || {};
  const next = findNext(state, nowMs);

  if (open && open.kind === 'meeting') {
    const names = open.here || t.here_now?.map((h) => h.name) || [];
    const ownerOnly = (t.open_end_rule ?? t.end_rule) === 'owner';
    const endBtn = (!ownerOnly || state.viewer?.role === 'owner')
      ? `<button type="button" class="btn btn-ghost btn-sm" data-action="end-meeting">End meeting</button>`
      : '';
    const screen = open.display || {};
    const canPublish = viewer.role === 'owner' || screen.host_id === viewer.id;
    const image = t.png_enabled === true ? open.png : null;
    const imageControls = t.png_enabled === true ?
      '<div class="meeting-png-controls form-row">' +
      (image ? '<button type="button" class="btn btn-dark btn-sm" data-action="read-meeting-png">View meeting image</button>' : '') +
      (canPublish ? '<button type="button" class="btn btn-soft btn-sm" data-action="select-meeting-png">Publish PNG</button>' +
        '<button type="button" class="btn btn-ghost btn-sm" data-action="clear-meeting-png">Clear meeting image</button>' : '') +
      '</div>' : '';
    const clip = t.clip_enabled === true ? open.clip : null;
    const clipControls = t.clip_enabled === true ?
      '<div class="meeting-clip-controls form-row">' +
      (clip ? '<button type="button" class="btn btn-dark btn-sm" data-action="play-meeting-clip">Play meeting clip</button>' : '') +
      (canPublish ? '<button type="button" class="btn btn-soft btn-sm" data-action="select-meeting-clip">Publish clip</button>' +
        '<button type="button" class="btn btn-ghost btn-sm" data-action="clear-meeting-clip">Clear meeting clip</button>' : '') +
      '</div>' : '';
    const audio = t.meeting_audio_enabled === true ? open.audio : null;
    const audioControls = t.meeting_audio_enabled === true ?
      '<div class="meeting-audio-controls form-row">' +
      (audio ? '<button type="button" class="btn btn-dark btn-sm" data-action="play-meeting-audio">Play meeting audio</button>' : '') +
      (canPublish ? '<button type="button" class="btn btn-soft btn-sm" data-action="select-meeting-audio">Publish audio</button>' +
        '<button type="button" class="btn btn-ghost btn-sm" data-action="clear-meeting-audio">Clear meeting audio</button>' : '') +
      '</div>' : '';
    const av = t.meeting_av_enabled === true ? open.av : null;
    const avControls = t.meeting_av_enabled === true ?
      '<div class="meeting-av-controls form-row">' +
      (av ? '<button type="button" class="btn btn-dark btn-sm" data-action="play-meeting-av">Play meeting video with sound</button>' : '') +
      (canPublish ? '<button type="button" class="btn btn-soft btn-sm" data-action="select-meeting-av">Publish video with sound</button>' +
        '<button type="button" class="btn btn-ghost btn-sm" data-action="clear-meeting-av">Clear meeting video with sound</button>' : '') +
      '</div>' : '';
    const screenContent = screen.text
      ? `<p>${esc(screen.text).replace(/\r?\n/g, '<br>')}</p><p class="small">Published by ${esc(screen.author || 'a room member')}</p>`
      : '<p class="small">' + (image || clip || audio || av ? 'No text on the meeting screen.' : 'Nothing is on the meeting screen yet.') + '</p>';
    const screenForm = canPublish
      ? `<form data-form="meeting-display" class="stack"><input type="hidden" name="meeting" value="${esc(open.key)}"><label for="meeting-display-text">Display text</label><textarea id="meeting-display-text" name="text" rows="3" maxlength="1000" placeholder="Paste a short note or leave blank to clear">${esc(screen.text || '')}</textarea><div><button class="btn btn-soft btn-sm" type="submit">Update screen</button></div></form>`
      : '';
    return (
      `<section class="now-card" aria-label="Open meeting">` +
      `<div class="now-inner">` +
      `<p class="eyebrow">Meeting open · ${esc(leftLabel(open.closes_at, nowMs))} · ends ${esc(open.closes)}</p>` +
      `<h2>${esc(open.name)}</h2>` +
      `<p class="now-sub">${open.topic ? `<strong>Topic:</strong> ${esc(open.topic)}` : 'No topic set yet — post an update to say what you are working on.'}${open.started_by ? ` Started by ${esc(open.started_by)}.` : ''}</p>` +
      `<div class="now-stats">` +
      stat('Time left', leftLabel(open.closes_at, nowMs)) +
      stat('Here now', names.length ? names.join(', ') : 'Nobody yet') +
      stat('Updates', String((open.updates || []).length)) +
      stat('Ends', fmtTime(open.closes_at)) +
      `</div>` +
      `<div class="now-actions">` +
      `<button type="button" class="btn btn-primary btn-sm" data-action="focus-update">Post an update</button>` +
      `<button type="button" class="btn btn-soft btn-sm" data-action="focus-agenda">Add to agenda</button>` +
      endBtn + (ownerOnly && state.viewer?.role !== 'owner' ? `<span class="small">The owner ends this meeting.</span>` : '') +
      `</div>` +
      `<section aria-label="Meeting screen" class="ctx-card"><h3>Meeting screen</h3>${screenContent}${screenForm}${imageControls}${clipControls}${audioControls}${avControls}</section>` +
      `</div></section>`
    );
  }

  if (open && open.kind === 'checkin') {
    const came = open.came || [];
    const mine = came.includes(viewer.name);
    const here = t.here_now?.map((h) => h.name) || [];
    return (
      `<section class="now-card" aria-label="Open check-in">` +
      `<div class="now-inner">` +
      `<p class="eyebrow">Check-in open · ${esc(leftLabel(open.closes_at, nowMs))} · closes ${esc(open.closes)}</p>` +
      `<h2>${mine ? `You're checked in, ${esc(viewer.name)}` : `Check in, ${esc(viewer.name)}`}</h2>` +
      `<p class="now-sub">${came.length ? `<strong>${esc(came.join(', '))}</strong> ${came.length === 1 ? 'is' : 'are'} here.` : 'Nobody has checked in yet. Be first, then post what you are working on.'}${t.checkins?.short ? ` Check-ins run ${esc(t.checkins.short)}.` : ''}</p>` +
      `<div class="now-stats">` +
      stat('Time left', leftLabel(open.closes_at, nowMs)) +
      stat('Checked in', String(came.length)) +
      stat('Updates', String((open.updates || []).length)) +
      stat('Closes', fmtTime(open.closes_at)) +
      `</div>` +
      `<div class="now-actions">` +
      (mine
        ? `<button type="button" class="btn btn-soft btn-sm" disabled>Checked in ✓</button>`
        : `<button type="button" class="btn btn-primary btn-sm" data-action="checkin">Check in</button>`) +
      `<button type="button" class="btn btn-ghost btn-sm" data-action="focus-update">Post an update</button>` +
      (here.length ? `<span class="small">Here now: ${esc(here.join(', '))}</span>` : '') +
      `</div>` +
      `</div></section>`
    );
  }

  const here = t.here_now?.map((h) => h.name) || [];
  const canStart = t.can_start !== false;
  if (next) {
    return (
      `<section class="now-card" aria-label="Between sessions">` +
      `<div class="now-inner">` +
      `<p class="eyebrow">Between sessions · starts ${esc(countdown(next.opens_at, nowMs))}</p>` +
      `<h2>Next up: ${esc(next.label)} at ${esc(next.time)}</h2>` +
      `<p class="now-sub">${esc(fmtDateShort(next.opens_at))} · ${esc(next.meta)}. Updates open when a session starts — until then use chat, tasks and requests.</p>` +
      `<div class="now-stats">` +
      stat('Starts in', countdown(next.opens_at, nowMs).replace(/^in /, '')) +
      stat('Here now', here.length ? here.join(', ') : 'Nobody marked here') +
      stat('Held today', plural(t.checkins?.held || 0, 'check-in')) +
      stat('Meetings', String((t.meetings || []).length)) +
      `</div>` +
      `<div class="now-actions">` +
      (canStart ? `<button type="button" class="btn btn-primary btn-sm" data-action="start-meeting">Start an ad-hoc meeting</button>` : '') +
      `<button type="button" class="btn btn-ghost btn-sm" data-action="tab" data-tab="chat">Open chat</button>` +
      `<button type="button" class="btn btn-soft btn-sm" data-action="focus-agenda">Add to agenda</button>` +
      `</div>` +
      `</div></section>`
    );
  }

  return (
    `<section class="now-card" aria-label="Quiet room">` +
    `<div class="now-inner">` +
    `<p class="eyebrow">Room is quiet</p>` +
    `<h2>Nothing else on the timetable today</h2>` +
    `<p class="now-sub">No more check-ins or meetings are scheduled for ${esc(t.days_label || 'today')}. Start a meeting if you need one, or keep things moving in chat and tasks.</p>` +
    `<div class="now-stats">` +
    stat('Here now', here.length ? here.join(', ') : 'Nobody marked here') +
    stat('Held today', plural(t.checkins?.held || 0, 'check-in')) +
    stat('Meetings today', String((t.meetings || []).length)) +
    `</div>` +
    `<div class="now-actions">` +
    (canStart ? `<button type="button" class="btn btn-primary btn-sm" data-action="start-meeting">Start an ad-hoc meeting</button>` : '') +
    `<button type="button" class="btn btn-ghost btn-sm" data-action="tab" data-tab="chat">Open chat</button>` +
    `<button type="button" class="btn btn-soft btn-sm" data-action="focus-agenda">Add to agenda</button>` +
    `</div>` +
    `</div></section>`
  );
}

export function renderToday(state, nowMs) {
  const hour = clockParts(nowMs).hour;
  const greet = hour < 12 ? 'Good morning' : hour < 17 ? 'Good afternoon' : 'Good evening';
  const pins = state.pins || [];
  const messages = state.messages || [];
  const viewer = state.viewer || {};
  let pinnedBar = '';
  if (pins.length) {
    const p = pins[0];
    const canUnpin = p.author_id === viewer.id || viewer.role === 'owner';
    pinnedBar =
      `<div class="pinned-bar">` +
      `<span class="pin-tag">Pinned</span>` +
      `<div class="pinned-body"><div class="pinned-text">${esc(p.text)}</div>` +
      `<div class="pinned-meta">${esc(p.author)} · ${esc(msgTime(p.created_at, nowMs))}${pins.length > 1 ? ` · +${pins.length - 1} more pinned` : ''}</div></div>` +
      (canUnpin ? `<button type="button" class="pin-unpin" data-action="pin" data-id="${p.id}" data-pinned="1" aria-label="Unpin message">×</button>` : '') +
      `</div>`;
  }
  const feed = messages.length
    ? messages.map((m) => renderMessage(state, m, { nowMs })).join('')
    : emptyLine('No messages yet. Say hello to the room.');
  const notesText = state.room?.group_name ? `${state.room.group_name} · ` : '';
  return (
    `<div class="page-head">` +
    `<div><p class="eyebrow">${esc(`${greet}, ${viewer.name}`)} · ${esc(state.today?.days_label || '')}</p>` +
    `<h1>${esc(state.room?.name || 'Room')}, live</h1>` +
    `<p>${esc(notesText)}${esc(state.room?.instructions || 'Welcome to the room.')}</p></div>` +
    `<button type="button" class="btn btn-sm btn-soft" id="meeting-history-open" data-action="meeting-history-open">Meeting history</button>` +
    `</div>` +
    renderNowCard(state, nowMs) +
    `<section class="panel feed-panel" aria-label="Room feed">` +
    `<div class="panel-head"><h2>Room feed</h2><span class="eyebrow">${plural(messages.length, 'message')}</span></div>` +
    pinnedBar +
    `<div class="feed">${feed}</div>` +
    renderComposer(state) +
    `</section>`
  );
}

// ---- Context panel ----

export function renderContext(state, nowMs) {
  const t = state.today || {};
  const open = t.open;
  const next = findNext(state, nowMs);
  const viewer = state.viewer || {};

  // Pulse
  let pulseHtml = '';
  let presenceNames = [];
  let presenceLabel = 'Here now';
  if (open && open.kind === 'meeting') {
    const names = open.here || [];
    presenceNames = names.length ? names : (t.here_now || []).map((h) => h.name);
    presenceLabel = names.length ? 'In the meeting' : 'Here now';
    pulseHtml =
      `<div class="pulse-line"><span class="pulse-mark is-open" aria-hidden="true"></span><div class="pulse-main">` +
      `<strong>${esc(open.name)} · ${esc(leftLabel(open.closes_at, nowMs))}</strong>` +
      `<span>Ends ${esc(open.closes)} · ${(open.updates || []).length} ${plural((open.updates || []).length, 'update')}${open.started_by ? ` · started by ${esc(open.started_by)}` : ''}</span>` +
      `</div></div>`;
  } else if (open && open.kind === 'checkin') {
    presenceNames = open.came || [];
    presenceLabel = 'Checked in';
    pulseHtml =
      `<div class="pulse-line"><span class="pulse-mark is-open" aria-hidden="true"></span><div class="pulse-main">` +
      `<strong>Check-in open · ${esc(leftLabel(open.closes_at, nowMs))}</strong>` +
      `<span>Closes ${esc(open.closes)} · ${presenceNames.length} here · ${(open.updates || []).length} ${plural((open.updates || []).length, 'update')}</span>` +
      `</div></div>`;
  } else {
    presenceNames = (t.here_now || []).map((h) => h.name);
    pulseHtml =
      `<div class="pulse-line"><span class="pulse-mark is-idle" aria-hidden="true"></span><div class="pulse-main">` +
      `<strong>Between sessions</strong>` +
      `<span>${next ? `Next: ${esc(next.label)} at ${esc(next.time)} (${esc(countdown(next.opens_at, nowMs))})` : 'Nothing else scheduled today'}</span>` +
      `</div></div>`;
  }
  const presence = presenceNames.length
    ? `<div class="presence" aria-label="${esc(presenceLabel)}">` + presenceNames.map((n) => `<span class="person-chip"><span class="person-here-dot" aria-hidden="true"></span>${esc(n)}</span>`).join('') + `</div>`
    : `<p class="ctx-empty">${open ? 'No one has joined yet.' : 'Nobody is marked here right now.'}</p>`;

  // Post update
  let updateBody = '';
  if (open) {
    const ups = open.updates || [];
    updateBody =
      `<form class="update-form" data-form="update">` +
      `<div class="field"><label class="visually-hidden" for="update-input">Post an update</label>` +
      `<textarea id="update-input" name="text" maxlength="2000" placeholder="What are you working on?" data-bind="update-draft" required>${esc(app.updateDraft || '')}</textarea></div>` +
      `<button type="submit" class="btn btn-primary btn-sm">Post</button>` +
      `</form>` +
      (ups.length
        ? `<div class="update-list">` + ups.slice(-6).reverse().map((u) =>
          `<div class="update-item"><div class="update-head"><strong>${esc(u.author)}</strong><time datetime="${esc(u.at)}">${esc(fmtTime(u.at))}</time></div><p>${esc(u.body)}</p></div>`).join('') + `</div>`
        : `<p class="ctx-empty update-empty">No updates yet. Say what you're on.</p>`);
  } else {
    updateBody = `<p class="ctx-empty">Updates open while a meeting or check-in is running.${next ? ` Next: ${esc(next.label)} at ${esc(next.time)}.` : ''}</p>`;
  }

  // Agenda
  const ag = t.agenda_items || { day: '', items: [] };
  const agendaList = ag.items.length
    ? `<div class="agenda-list">` + ag.items.map((it, i) => {
      const canRemove = viewer.role === 'owner' || it.added_by === viewer.id;
      return `<div class="agenda-item"><span class="agenda-num">${i + 1}</span><span class="agenda-text">${esc(it.text)}</span>` +
        (canRemove ? `<button type="button" class="agenda-x" data-action="agenda-remove" data-id="${it.id}" aria-label="Remove agenda item ${i + 1}: ${esc(it.text)}">×</button>` : '') +
        `</div>`;
    }).join('') + `</div>`
    : `<p class="ctx-empty">No agenda items for today yet. Add the topics you want to cover.</p>`;

  // Mini tasks
  const active = (state.tasks || []).filter((t2) => t2.status !== 'done' && t2.status !== 'cancelled');
  const order = (t2) => (t2.assignee_id === viewer.id ? 0 : t2.status === 'open' ? 1 : 2);
  const sorted = [...active].sort((a, b) => order(a) - order(b) || a.id - b.id);
  const mini = sorted.length
    ? sorted.slice(0, 4).map((t2) => {
      const mine = t2.assignee_id === viewer.id;
      const canTake = (t2.status === 'open' || !t2.assignee_id) && !['done', 'cancelled'].includes(t2.status);
      let act = '';
      if (canTake) act = `<button type="button" class="btn btn-sm btn-soft" data-action="task-take" data-id="${t2.id}">Take</button>`;
      else if (mine) act = `<button type="button" class="btn btn-sm btn-ghost" data-action="task-done" data-id="${t2.id}">Done</button>`;
      return (
        `<div class="mini-task">` +
        `<div class="mini-task-main"><div class="mini-task-title">${esc(t2.title)}</div>` +
        `<div class="mini-task-meta">${esc(statusLabel(t2.status))}${t2.assignee ? ` · ${esc(t2.assignee)}` : ' · unassigned'}</div></div>` +
        `<div class="mini-task-actions">${act}</div>` +
        `</div>`
      );
    }).join('')
    : `<p class="ctx-empty">No open tasks. Add one in Tasks.</p>`;

  return (
    `<section class="ctx-card" aria-label="Room pulse">` +
    `<div class="ctx-title"><span>Room pulse</span><span>${esc(t.zone_name || '')}</span></div>` +
    pulseHtml + `<div class="presence-label">${esc(presenceLabel)}</div>` + presence +
    `</section>` +

    `<section class="ctx-card" aria-label="Post update">` +
    `<div class="ctx-title"><span>Post update</span><span>${open ? esc(open.kind === 'checkin' ? 'Check-in' : open.name) : 'Closed'}</span></div>` +
    updateBody +
    `</section>` +

    `<section class="ctx-card" aria-label="Agenda">` +
    `<div class="ctx-title"><span>Agenda · today</span><span>${ag.items.length}/12</span></div>` +
    agendaList +
    `<form class="agenda-add" data-form="agenda-add">` +
    `<label class="visually-hidden" for="agenda-input">Add agenda item</label>` +
    `<input id="agenda-input" name="text" type="text" maxlength="160" placeholder="Add a topic…" value="${esc(app.agendaDraft || '')}" data-bind="agenda-draft" required>` +
    `<button type="submit" class="btn btn-primary btn-sm">Add</button>` +
    `</form>` +
    `</section>` +

    `<section class="ctx-card" aria-label="Up next tasks">` +
    `<div class="ctx-title"><span>Up next</span><button type="button" class="ctx-link" data-action="tab" data-tab="tasks">All tasks →</button></div>` +
    mini +
    `</section>`
  );
}

// ---- Connect screen (demo off) ----

export function renderSavedConnectionRecovery(retrying) {
  return `<section class="signed-out" aria-labelledby="saved-connection-title">
    <p class="eyebrow">Self-hosted room</p>
    <h1 id="saved-connection-title" tabindex="-1">Saved connection not verified</h1>
    <p>OpenMoot couldn’t verify this tab’s saved connection. No room is open. Retry when the server is reachable, or forget the connection to sign in again.</p>
    ${retrying ? '<p role="status">Checking saved connection…</p>' : ''}
    <div class="form-row">
      <button type="button" class="btn btn-primary" id="saved-connection-retry" data-action="saved-connection-retry"${retrying ? ' disabled' : ''}>Retry saved connection</button>
      <button type="button" class="btn btn-ghost" data-action="saved-connection-forget">Forget saved connection</button>
    </div>
  </section>`;
}

export function renderConnect() {
  return (
    `<section class="signed-out" aria-labelledby="connect-title">` +
    `<p class="eyebrow">Self-hosted room</p>` +
    `<h1 id="connect-title">Connect to your OpenMoot</h1>` +
    `<p>Enter the room code and an API key — the owner key printed by the server, or a member key from the owner. The key is sent only to this OpenMoot server.</p>` +
    `<form data-form="connect" class="inline-form" novalidate>` +
    `<div class="field"><label for="connect-room">Room code</label><input id="connect-room" name="room" type="text" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="r7e3a91c4b2d0" required value="${esc(app.connectRoom || '')}"></div>` +
    `<div class="field"><label for="connect-key">API key</label><input id="connect-key" name="key" type="password" autocomplete="off" placeholder="or_…" required></div>` +
    `<div class="field"><label class="remember-room"><input name="remember" type="checkbox" aria-describedby="remember-room-note"${app.connectRemember ? ' checked' : ''}> Remember this room in this browser</label><p id="remember-room-note" class="small">Only check this on a trusted browser. Otherwise reloading this tab will sign you out.</p></div>` +
    (app.connectError ? `<div class="auth-msg" role="alert">${esc(app.connectError)}</div>` : '') +
    `<button class="btn btn-primary" type="submit">Open the room</button>` +
    `</form>` +
    `<button type="button" class="btn btn-ghost" data-action="use-guest-invitation">Use a guest invitation</button>` +
    `<p class="small">Private mode is the default. To try a temporary sample room on this computer, start OpenMoot with <code>--demo</code> instead. Demo rooms are separate from private rooms.</p>` +
    `</section>`
  );
}
