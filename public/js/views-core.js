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
  files: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 7a2 2 0 0 1 2-2h5l2 2h7a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/></svg>',
  people: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="9" cy="8.5" r="3.2"/><path d="M3.5 19.5a5.5 5.5 0 0 1 11 0M16 5.7a3 3 0 0 1 0 5.7M17.5 14.4a4.6 4.6 0 0 1 3 4.6"/></svg>',
  settings: '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 7h10M18 7h2M4 17h2M10 17h10M4 12h4M12 12h8"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/><circle cx="10" cy="12" r="2"/></svg>',
  more: '<svg class="icon" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><circle cx="5" cy="12" r="1.7"/><circle cx="12" cy="12" r="1.7"/><circle cx="19" cy="12" r="1.7"/></svg>',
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
  return `<button class="workspace-switch" type="button" data-action="workspace-menu" aria-label="Workspace: ${esc(room.name)}"><span class="topbar-room-name">${esc(room.name)}</span><span aria-hidden="true">⌄</span></button>`;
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

function accountButton(state, cls='om-account') {
  const viewer=state.viewer||{};
  return '<button type="button" class="'+cls+'" data-action="workspace-menu" aria-label="'+esc('Account and workspaces: '+(viewer.name||'Member'))+'" title="'+esc(viewer.name||'Member')+'">'+avatarFor(viewer,{size:'sm'})+'</button>';
}

export function renderTopbarViewer(state) {
  const members=state.room?.members||[];
  const viewer=state.viewer||{};
  if (app.boot?.demo) {
    const opts=members.map(m=>{
      const suffix=m.role==='owner'?' (owner)':m.app?' · '+m.app:'';
      return '<option value="'+esc(m.id)+'"'+(m.id===viewer.id?' selected':'')+'>'+esc(m.name+suffix)+'</option>';
    }).join('');
    return '<span class="visually-hidden">Viewing as</span><select class="select-dark" id="viewer-select" data-change="viewer" aria-label="Viewing as">'+opts+'</select>'+accountButton(state);
  }
  return accountButton(state);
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
    if (st === 'open') stateText = 'Open';
    else if (st === 'done') stateText = 'Closed';
    else if (m.started) stateText = 'Starting';
    items.push({ type: 'meeting', label: m.name, time: m.opens, opens_at: m.opens_at, st, stateText, closedKey: isClosedMeetingRun(m) ? m.key : null });
  }
  const ck = t.checkins || {};
  for (const c of ck.today || []) {
    let st = 'upcoming';
    let stateText = 'Upcoming';
    if (c.status === 'open') { st = 'open'; stateText = 'Open'; }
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
    `<span class="tt-swipe">Schedule · room time</span>` +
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

const WORKSPACE_TABS = [
  {id:'chat',label:'Chats'}, {id:'today',label:'Meetings'}, {id:'tasks',label:'Tasks'},
  {id:'files',label:'Files'}, {id:'more',label:'More', icon:'more'},
];
const currentNav = id => id===app.tab || id==='tasks'&&app.tab==='requests' || id==='chat'&&app.tab==='inbox' || id==='more'&&['settings','people'].includes(app.tab);
export function renderPreviewMore(theme) {
  const viewer=app.state?.viewer||{}, connector=app.state?.connection||{};
  const row=(action,label,icon,tab='')=>`<button class="om-pref-row" type="button" data-action="${action}"${tab?' data-tab="'+tab+'"':''}>${ICONS[icon]}<span>${label}</span><span class="om-row-arrow" aria-hidden="true">›</span></button>`;
  const group=(title,body)=>`<section class="om-pref-group"><h2>${title}</h2><div class="om-pref-list">${body}</div></section>`;
  const choices=(key,values,selected)=>{
    const legends={mode:'Color mode',accent:'Accent color'};
    return `<fieldset class="om-pref-options" id="moot-theme-${key}"><legend>${legends[key]}</legend><div class="om-pref-options-grid is-${key}">`+
      values.map(([id,label,visible])=>`<label class="om-pref-option"><input id="om-pref-${key}-${id}" type="radio" name="theme-${key}" value="${id}" aria-label="${esc(label)}" data-change="moot-theme-${key}" ${selected===id?'checked':''}><span class="om-choice-face">${key==='accent'?'<span class="om-swatch is-'+id+'" aria-hidden="true"></span>':''}<span>${esc(visible||label)}</span></span></label>`).join('')+'</div></fieldset>';
  };
  return `<div class="om-preferences"><header class="om-identity"><h1 dir="auto">${esc(viewer.name||'Profile')}</h1><p dir="auto">${esc(app.state?.room?.name||'Workspace')}${viewer.role?' · '+esc(viewer.role.charAt(0).toUpperCase()+viewer.role.slice(1)):''}</p></header>`+
    group('Your profile',row('edit-member','Edit profile','people')+(app.state?.profile_avatars_available===true&&['owner','guest'].includes(viewer.role)?row('profile-photo','Profile photo','people'):''))+
    group('Workspace',row('tab','People &amp; invitations','people','people')+row('tab','Private inbox','inbox','inbox')+row('tab','Settings &amp; connection','settings','settings'))+
    group('Agent connections',(viewer.role==='owner'&&connector.oauth_management===true?row('oauth-connections','Connected apps','lock'):'')+
      (viewer.role==='owner'?row('add-bot','Register an agent directly','people'):'')+row('api-info','API &amp; MCP','api'))+
    `<section class="om-pref-group" aria-labelledby="moot-appearance-title"><h2 id="moot-appearance-title">Appearance</h2><div class="om-pref-controls"><p class="om-pref-note" id="moot-appearance-note">Applies in this browser. System follows your device.</p>`+
    choices('mode',Object.entries(CHAT_THEME_MODES),theme.mode)+choices('accent',['ocean','green','plum','amber'].map(id=>[id,CHAT_THEME_ACCENTS[id],{ocean:'Ocean',green:'Green',plum:'Plum',amber:'Amber'}[id]]),theme.accent)+
    '<p class="om-pref-note" id="moot-appearance-status" role="status"></p></div></section></div>';
}
export function renderRail(state) {
  return '<div class="om-rail-brand" aria-hidden="true"><img src="/brand/mark.svg" alt="" width="32" height="32"></div><div class="om-rail-items">'+renderTabbar(state)+'</div><div class="om-rail-account">'+accountButton(state)+'</div>';
}

export function renderTabbar(state) {
  const counts = navCounts(state);
  return WORKSPACE_TABS.map((t) => {
    const c = counts[t.id];
    const active = currentNav(t.id);
    return (
      `<button type="button" class="tab-btn${active ? ' is-active' : ''}" data-action="tab" data-tab="${t.id}" aria-current="${active ? 'page' : 'false'}">` +
      `${ICONS[t.icon || t.id]}<span>${t.label}</span>` +
      (c ? `<span class="tab-badge" aria-label="${esc(c.label)}">${c.n>99?'99+':c.n}</span>` : '') +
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

// The native meeting "here" array is room-wide presence, not meeting
// attendance. "came" for a meeting is the authors of submitted updates;
// for a check-in it is exact recorded check-in membership.
function actualNames(value) {
  return Array.isArray(value) ? [...new Set(value.filter(n=>typeof n==='string'&&n.trim()))] : null;
}
// Meeting came names are derived by the native engine from the exact update
// records. Use a contributor's authoritative update author ID, never match
// a mutable display name against the current member directory.
function meetingContributorAvatars(state, open) {
  const authorIds = new Map();
  for (const update of Array.isArray(open?.updates) ? open.updates : []) {
    if (typeof update?.author !== 'string' || typeof update?.author_id !== 'string' || !update.author_id) continue;
    if (!authorIds.has(update.author)) authorIds.set(update.author, new Set());
    authorIds.get(update.author).add(update.author_id);
  }
  const peers = new Map();
  for (const [author, ids] of authorIds) {
    if (ids.size !== 1) continue;  // Ambiguous historical names remain neutral.
    const id = ids.values().next().value;
    const member = (state.room?.members || []).find(m=>m.id===id);
    if (member) peers.set(author, {...member, name:author});
  }
  return peers;
}
function participantRow(label, values, empty, unavailable, peers = new Map(), showNames=false) {
  const names=actualNames(values);
  if(names===null)return '<div class="p81-people"><span class="p81-people-label">'+esc(label)+'</span><p class="small">'+esc(unavailable)+'</p></div>';
  if(!names.length)return '<div class="p81-people"><span class="p81-people-label">'+esc(label)+' · 0</span><p class="small">'+esc(empty)+'</p></div>';
  const shown=names.slice(0,4);
  const stack='<span class="p81-avatars" aria-hidden="true">'+
    shown.map(n=>'<span class="p81-avatar" title="'+esc(n)+'">'+avatarFor(peers.get(n)||n,{size:'sm'})+'</span>').join('')+
    (names.length>shown.length?'<span class="p81-avatar-more">+'+(names.length-shown.length)+'</span>':'')+'</span>';
  const accessible='<span class="visually-hidden">'+esc(names.join(', '))+'</span>';
  const head='<div class="p81-people"><span class="p81-people-label">'+esc(label)+' · <strong>'+names.length+'</strong></span>';
  if(showNames) return head+'<details class="p81-name-disclosure"><summary class="p81-people-row" aria-label="View all '+names.length+' names">'+stack+
    '<span class="p81-view-names">View names</span></summary><ul>'+names.map(n=>'<li>'+esc(n)+'</li>').join('')+'</ul></details>'+accessible+'</div>';
  return head+'<div class="p81-people-row">'+stack+
    '<span class="p81-person-names" title="'+esc(names.join(', '))+'" aria-hidden="true">'+esc(names.slice(0,2).join(', '))+
    (names.length>2?' +'+(names.length-2)+' more':'')+'</span>'+accessible+'</div></div>';
}
const timestamp=value=>typeof value==='string'&&value.trim()?Date.parse(value):NaN;
function liveLabel(open,nowMs,label,ownerEnded=false) {
  const end=timestamp(open.closes_at);
  const elapsed=!ownerEnded&&Number.isFinite(end)&&end<=nowMs;
  return '<p class="p81-session-state'+(elapsed?'':' p81-session-open')+'">'+
    (!elapsed?'<span class="p81-live-dot" aria-hidden="true"></span>':'')+
    esc(elapsed?'Window ending':label)+'</p>';
}
function sessionTiming(open,nowMs,ownerEnded=false) {
  const end=timestamp(open.closes_at);
  if(!Number.isFinite(end))return '<p class="p81-no-time">'+(ownerEnded?'Owner ends this meeting.':'No timed end shown.')+'</p>';
  const started=timestamp(open.started_at),opened=timestamp(open.opens_at);
  const start=Number.isFinite(started)?started:opened;
  const progress=Number.isFinite(start)&&end>start&&nowMs>=start
    ? Math.max(0,Math.min(100,Math.floor(100*(nowMs-start)/(end-start)))) : null;
  const remaining=end<=nowMs?(ownerEnded?'Planned window elapsed':'Window elapsed'):(ownerEnded?leftLabel(open.closes_at,nowMs).replace(/ left$/,' left on the schedule'):leftLabel(open.closes_at,nowMs));
  // One visible timing line. Exact absolute room time remains in the
  // accessible time element and an unobtrusive native title.
  const exactLabel=ownerEnded?'Scheduled until ':'Ends ';
  const exactTime=fmtTime(open.closes_at);
  return '<div class="p81-session-time"><div class="p81-time-row" title="'+esc(exactLabel+exactTime+' · room time')+'"><strong>'+esc(remaining)+'</strong>'+
    '<span class="visually-hidden p81-time-detail">'+exactLabel+'<time datetime="'+esc(open.closes_at)+'">'+esc(exactTime)+'</time> · room time</span></div>'+
    (progress===null?'':'<progress class="p81-progress" max="100" value="'+progress+'" aria-label="Elapsed session window" aria-valuetext="'+progress+'% of the timed session window elapsed"></progress>')+'</div>';
}
function nextTiming(next,nowMs) {
  const date=timestamp(next.opens_at);
  return Number.isFinite(date)?'<div class="p81-time-row p81-next-time"><strong>'+esc(countdown(next.opens_at,nowMs))+'</strong>'+
    '<span>Starts <time datetime="'+esc(next.opens_at)+'">'+esc(fmtDateShort(next.opens_at)+' · '+next.time)+'</time> · room time</span></div>':
    '<p class="p81-no-time">Scheduled start time unavailable.</p>';
}

export function renderNowCard(state, nowMs) {
  const t = state.today || {};
  const open = t.open;
  const viewer = state.viewer || {};
  const next = findNext(state, nowMs);

  if (open && open.kind === 'meeting') {
    const ownerOnly = (t.open_end_rule ?? t.end_rule) === 'owner';
    const endBtn = (!ownerOnly || state.viewer?.role === 'owner')
      ? `<button type="button" class="btn btn-ghost btn-sm" data-action="end-meeting" data-key="${esc(open.key)}">End meeting</button>`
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
      `<section class="now-card om-meeting-live" aria-label="Open meeting">` +
      `<div class="now-inner">` +
      '<img class="om-meeting-art" src="/brand/meeting.svg" width="200" height="112" alt="">'+liveLabel(open,nowMs,'Meeting open',ownerOnly) +
      `<h2>${esc(open.name)}</h2>` +
      sessionTiming(open,nowMs,ownerOnly) +
      participantRow('Posted an update',open.came,'No contributors yet.','Contributor details unavailable.',meetingContributorAvatars(state,open),true) +
      `<div class="now-actions"><button type="button" class="btn btn-primary btn-sm" data-action="focus-update">Post an update</button></div>` +
      `<details aria-label="Meeting screen and controls" class="p81-meeting-screen" data-meeting-key="${esc(open.key)}" data-meeting-room="${esc(state.room?.code||'')}" data-meeting-viewer="${esc(viewer.id||'')}"><summary>Meeting controls</summary>` +
      `<p class="om-meeting-topic">${open.topic ? esc(open.topic) : 'No topic set.'}${open.started_by ? ` · Started by ${esc(open.started_by)}` : ''}</p>` +
      `<p class="om-meeting-count">${esc(plural((open.updates || []).length,'update'))}</p><div class="om-meeting-secondary form-row"><button type="button" class="btn btn-soft btn-sm" data-action="focus-agenda">Add to agenda</button>` +
      endBtn + (ownerOnly && state.viewer?.role !== 'owner' ? `<span class="small">The owner ends this meeting.</span>` : '') +
      `</div><h3>Meeting screen</h3>${screenContent}${screenForm}${imageControls}${clipControls}${audioControls}${avControls}</details>` +
      `</div></section>`
    );
  }

  if (open && open.kind === 'checkin') {
    const came = actualNames(open.came);
    const mine = came?.includes(viewer.name)===true;
    return (
      `<section class="now-card om-meeting-live" aria-label="Open check-in">` +
      `<div class="now-inner">` +
      '<img class="om-meeting-art" src="/brand/meeting.svg" width="200" height="112" alt="">'+liveLabel(open,nowMs,'Check-in open') +
      `<h2>${mine ? "You're checked in" : "Check in"}</h2>` +
      sessionTiming(open,nowMs) +
      participantRow('Checked in',came,'Nobody has checked in yet.','Check-in details unavailable.',new Map(),true) +
      `<p class="p81-update-count">${esc(plural((open.updates || []).length,'update'))}</p>` +
      `<div class="now-actions">` +
      (mine
        ? `<button type="button" class="btn btn-soft btn-sm" disabled>Checked in ✓</button>`
        : `<button type="button" class="btn btn-primary btn-sm" data-action="checkin" data-session="${esc(open.key)}">Check in</button>`) +
      `<button type="button" class="btn btn-ghost btn-sm" data-action="focus-update">Post an update</button>` +
      `</div>` +
      `</div></section>`
    );
  }

  const canStart = t.can_start !== false;
  if (next) {
    return (
      `<section class="now-card" aria-label="Between sessions">` +
      `<div class="now-inner">` +
      '<p class="p81-session-state">Next up</p>' +
      `<h2>${esc(next.label)}</h2>` +
      nextTiming(next,nowMs) +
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
    '<p class="p81-session-state">No active session</p>' +
    '<h2>No more sessions today</h2>' +
    '<p class="now-sub">Nothing else is scheduled today in room time.</p>' +
    `<div class="now-actions">` +
    (canStart ? `<button type="button" class="btn btn-primary btn-sm" data-action="start-meeting">Start an ad-hoc meeting</button>` : '') +
    `<button type="button" class="btn btn-ghost btn-sm" data-action="tab" data-tab="chat">Open chat</button>` +
    `<button type="button" class="btn btn-soft btn-sm" data-action="focus-agenda">Add to agenda</button>` +
    `</div>` +
    `</div></section>`
  );
}

function meetingWeek(state, nowMs) {
  const zone=state.room?.timezone||state.today?.timezone||state.today?.zone_name;
  let today=state.today?.day;
  if (!/^\d{4}-\d{2}-\d{2}$/.test(today||'')) {
    try {const parts=new Intl.DateTimeFormat('en-CA',{timeZone:zone,year:'numeric',month:'2-digit',day:'2-digit'}).formatToParts(new Date(nowMs));const part=n=>parts.find(p=>p.type===n)?.value; today=part('year')+'-'+part('month')+'-'+part('day');}catch{today=new Date(nowMs).toISOString().slice(0,10);}
  }
  const date=new Date(today+'T12:00:00Z');
  if(!Number.isFinite(date.getTime()))return '';
  const monday=new Date(date);monday.setUTCDate(date.getUTCDate()-((date.getUTCDay()+6)%7));
  const monthFormat=new Intl.DateTimeFormat(undefined,{timeZone:'UTC',month:'short',year:'numeric'});
  const labelFormat=new Intl.DateTimeFormat(undefined,{timeZone:'UTC',weekday:'short'});
  const sunday=new Date(monday);sunday.setUTCDate(monday.getUTCDate()+6);
  const month=monthFormat.format(monday), lastMonth=monthFormat.format(sunday);
  return '<section class="om-week" aria-label="Current week in room time"><div class="om-week-context">'+esc(month===lastMonth?month:month+' – '+lastMonth)+(zone?' · '+esc(zone):'')+'</div><div class="om-week-days">'+Array.from({length:7},(_,i)=>{const d=new Date(monday);d.setUTCDate(monday.getUTCDate()+i);const iso=d.toISOString().slice(0,10);return '<time datetime="'+iso+'"'+(iso===today?' class="om-week-current" aria-current="date"':'')+'><span>'+esc(labelFormat.format(d))+'</span><strong>'+d.getUTCDate()+'</strong></time>';}).join('')+'</div></section>';
}
function meetingUpcoming(state,nowMs) {
  const today=state.today||{};
  const all=[...(today.meetings||[]).filter(m=>m.status==='upcoming').map(m=>({...m,label:m.name,type:'meeting'})),...(today.checkins?.today||[]).filter(m=>m.status==='upcoming').map(m=>({...m,label:'Check-in',type:'checkin'}))].filter(m=>Number.isFinite(Date.parse(m.opens_at))&&Date.parse(m.opens_at)>=nowMs-60000).sort((a,b)=>Date.parse(a.opens_at)-Date.parse(b.opens_at));
  const rows=all.slice(today.open?0:1,today.open?3:4); if(!rows.length)return '';
  return '<section class="om-upcoming"><h2>Up next</h2>'+rows.map(m=>'<div class="om-event-row om-event-row--'+m.type+'"><span class="om-event-stripe" aria-hidden="true"></span><div><strong>'+esc(m.label)+'</strong><time datetime="'+esc(m.opens_at)+'">'+esc(m.opens||fmtTime(m.opens_at))+' · room time</time></div></div>').join('')+'</section>';
}
export function renderToday(state, nowMs) {
  const summaries = (state.messages || []).filter(m => m.kind === 'meeting-summary');
  const viewer = state.viewer || {};
  const feed = summaries.length
    ? summaries.map(m => renderMessage(state, m, { nowMs })).join('')
    : emptyLine('No meeting summaries yet. Closed meetings appear here.');
  return (
    '<section class="om-work-page om-meetings-page"><div class="om-work-head"><h1>Meetings</h1><button type="button" class="om-work-primary" aria-label="Open meeting history" title="Meeting history" id="meeting-history-open" data-action="meeting-history-open"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="5" width="18" height="16" rx="3"/><path d="M7 3v4m10-4v4M3 10h18"/></svg></button></div>'+
    meetingWeek(state,nowMs)+renderNowCard(state, nowMs)+meetingUpcoming(state,nowMs)+
    '<div class="om-meeting-links"><button type="button" class="btn btn-ghost" data-action="meeting-history-open">Meeting history <span aria-hidden="true">›</span></button>'+
    (viewer.role === 'owner' ? '<button type="button" class="btn btn-ghost" data-action="tab" data-tab="settings" data-open-section="checkins">Weekly schedule <span aria-hidden="true">›</span></button>' : '')+
    '</div><details class="om-meeting-summaries"><summary>Meeting summaries ('+esc(summaries.length)+')</summary><div class="feed">'+feed+'</div></details></section>'
  );
}

// ---- Context panel ----

export function renderContext(state, nowMs) {
  const t = state.today || {};
  const open = t.open;
  const viewer = state.viewer || {};

  // Native here_now is room presence, never inferred meeting attendance.
  const presenceNames = actualNames(Array.isArray(t.here_now)?t.here_now.map(h=>h.name):null);
  const presence = participantRow('Here in room',presenceNames,'Nobody is marked here right now.','Room presence unavailable.');

  // A draft belongs to the session shown when it was written. A changed
  // run never silently receives it, even when two sessions share a name.
  let updateBody = '';
  const draft=String(app.updateDraft||''),target=app.updateDraftTarget;
  const stale=Boolean(draft.trim()&&(!target||target.key!==open?.key));
  if (open || draft) {
    const ups = open?.updates || [];
    const currentName=open?String(open.name||'Check-in'):'';
    const currentLabel=open?`${currentName} · ${t.day||''} · ${open.opens||''}–${open.closes||''} (${t.zone_name||t.timezone||state.room?.timezone||''})`:'';
    const targetLabel=target?`${target.name} · ${target.day} · ${target.opens}–${target.closes} (${target.zone})`:'an unassigned session';
    const review=stale?`<div class="om-update-target-review" role="status"><p>Draft for <strong>${esc(targetLabel)}</strong>.</p><p>${open?'The current session is '+esc(currentLabel)+'.':'No session is currently open.'} Your draft is unchanged.</p>${open?`<button type="button" class="btn btn-soft" data-action="review-update-target" data-session="${esc(open.key)}">Review for current session</button>`:''}</div>`:'';
    updateBody =
      `<form class="update-form" data-form="update" data-session="${esc(open?.key||'')}" data-session-name="${esc(currentName)}" data-session-day="${esc(t.day||'')}" data-session-opens="${esc(open?.opens||'')}" data-session-closes="${esc(open?.closes||'')}" data-session-zone="${esc(t.zone_name||t.timezone||state.room?.timezone||'')}">` +
      `<div class="field"><label class="visually-hidden" for="update-input">Post an update</label><textarea id="update-input" name="text" maxlength="2000" placeholder="What are you working on?" data-bind="update-draft" required>${esc(draft)}</textarea></div>` +
      review+
      `<button type="submit" class="btn btn-primary btn-sm"${!open||stale?' disabled':''}>Post</button>` +
      `</form>` +
      (ups.length
        ? `<div class="update-list">` + ups.slice(-6).reverse().map((u) =>
          `<div class="update-item"><div class="update-head"><strong>${esc(u.author)}</strong><time datetime="${esc(u.at)}">${esc(fmtTime(u.at))}</time></div><p>${esc(u.body)}</p></div>`).join('') + `</div>`
        : open?`<p class="ctx-empty update-empty">No updates yet. Say what you're on.</p>`:'');
  } else {
    updateBody = `<p class="ctx-empty">Updates open while a meeting or check-in is running.</p>`;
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
    `<section class="ctx-card" aria-label="Room presence">` +
    '<div class="ctx-title"><span>Room presence</span></div>' +
    presence + '<p class="small p81-presence-note">Room presence is not meeting attendance.</p>' +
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
    `<div class="ctx-title"><span>Current assignments</span><button type="button" class="ctx-link" data-action="tab" data-tab="tasks">All tasks →</button></div>` +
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
    `<details class="om-public-guest"><summary>Use a guest invitation</summary><p>Enter the room code and one-use invitation code from your room owner. Access is not remembered on this browser.</p><form class="stack" data-form="accept-guest-invitation"><div class="field"><label for="accept-invitation-room">Room code</label><input id="accept-invitation-room" name="room" maxlength="64" autocapitalize="none" spellcheck="false" autocomplete="off" required></div><div class="field"><label for="accept-invitation-code">Invitation code</label><input id="accept-invitation-code" name="code" type="password" maxlength="80" autocomplete="off" required></div><p class="small" role="alert" data-invitation-error hidden></p><button class="btn btn-primary" type="submit">Accept invitation</button></form></details>` +
    `<p class="small">Private mode is the default. To try a temporary sample room on this computer, start OpenMoot with <code>--demo</code> instead. Demo rooms are separate from private rooms.</p>` +
    `</section>`
  );
}
