import { app } from './store.js';

// Formatting helpers and small presentational builders shared by all views.

export const esc = (v) => String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
export const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

export function tz() {
  return app.state?.room?.timezone || 'UTC';
}

const timeFormatters = new Map();
const formatLocale = 'en-US';

function fmt(iso, opts, zone = tz()) {
  const date = iso instanceof Date ? iso : new Date(iso);
  if (Number.isNaN(date.getTime())) return '—';
  const key = JSON.stringify([formatLocale, zone, opts]);
  let formatter = timeFormatters.get(key);
  if (!formatter) {
    try { formatter = new Intl.DateTimeFormat(formatLocale, { timeZone: zone, ...opts }); }
    catch { formatter = new Intl.DateTimeFormat(formatLocale, { timeZone: 'UTC', ...opts }); }
    if (timeFormatters.size >= 96) timeFormatters.delete(timeFormatters.keys().next().value);
    timeFormatters.set(key, formatter);
  }
  return formatter.format(date);
}

export function fmtDateTime(iso) {
  return fmt(iso, { year: 'numeric', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

// Task due-date controls use the canonical calendar date component of
// the wire field. It is not a chat timestamp and must not cross a day when
// the room switches timezone.
export function fmtCalendarDay(wireDate) {
  const day = String(wireDate ?? '').match(/^([0-9]{4}-[0-9]{2}-[0-9]{2})(?:T|$)/)?.[1];
  return day ? fmt(day + 'T12:00:00Z', { month: 'short', day: 'numeric' }, 'UTC') : '—';
}

export function fmtTime(iso) {
  return fmt(iso, { hour: 'numeric', minute: '2-digit' });
}

export function fmtTimeSeconds(ms) {
  return fmt(new Date(ms), { hour: 'numeric', minute: '2-digit', second: '2-digit' });
}

export function fmtDateLong(iso) {
  return fmt(iso, { weekday: 'long', month: 'long', day: 'numeric', year: 'numeric' });
}

export function fmtDateShort(iso) {
  return fmt(iso, { weekday: 'short', day: 'numeric', month: 'short' });
}

export function fmtDateNum(iso) {
  return fmt(iso, { day: 'numeric', month: 'short' });
}

export function dayKey(iso) {
  return fmt(iso, { year: 'numeric', month: '2-digit', day: '2-digit' });
}

export function fmtDay(iso) {
  return fmt(iso, { month: 'short', day: 'numeric' });
}

export function msgTime(iso, nowMs = Date.now()) {
  if (dayKey(iso) === dayKey(new Date(nowMs))) return fmtTime(iso);
  return `${fmtDay(iso)}, ${fmtTime(iso)}`;
}

export function clockParts(ms) {
  const d = new Date(ms);
  return {
    date: fmt(d, { weekday: 'short', day: 'numeric', month: 'short' }),
    time: fmt(d, { hour: 'numeric', minute: '2-digit', second: '2-digit' }),
    hour: Number(fmt(d, { hour: 'numeric', hourCycle: 'h23' })),
    long: fmtDateLong(d),
  };
}

export function minutesUntil(iso, nowMs) {
  const t = new Date(iso).getTime();
  if (!Number.isFinite(t)) return 0;
  return Math.max(0, Math.ceil((t - nowMs) / 60000));
}

export function countdown(iso, nowMs) {
  const ms = new Date(iso).getTime() - nowMs;
  if (!Number.isFinite(ms)) return '';
  if (ms <= 0) return 'now';
  const mins = Math.ceil(ms / 60000);
  if (mins < 60) return `in ${mins}m`;
  const h = Math.floor(mins / 60);
  const m = mins % 60;
  return m ? `in ${h}h ${m}m` : `in ${h}h`;
}

export function leftLabel(iso, nowMs) {
  const ms = new Date(iso).getTime() - nowMs;
  if (!Number.isFinite(ms) || ms <= 0) return 'closing';
  const mins = Math.ceil(ms / 60000);
  return mins <= 1 ? 'under 1m left' : `${mins}m left`;
}

export function initials(name) {
  const s = String(name ?? '').trim();
  if (!s) return '??';
  return s.slice(0, 2).toUpperCase();
}

export function avatarFor(name, { size = '', kind = '' } = {}) {
  const text = String(name ?? '');
  if (text === 'OpenRoom' || kind === 'system') {
    return `<span class="avatar avatar--system${size ? ` avatar--${size}` : ''}" aria-hidden="true">OR</span>`;
  }
  let h = 0;
  for (const ch of text) h = (h * 31 + ch.codePointAt(0)) % 6;
  return `<span class="avatar av${h}${size ? ` avatar--${size}` : ''}" aria-hidden="true">${esc(initials(text))}</span>`;
}

export function memberByName(state, name) {
  if (!state || !name) return null;
  return (state.room?.members || []).find((m) => m.name === name) || null;
}

export function memberById(state, id) {
  if (!state || !id) return null;
  return (state.room?.members || []).find((m) => m.id === id) || null;
}

export function who(state, name, id) {
  const m = (id && memberById(state, id)) || memberByName(state, name);
  return m || { name: name || 'Someone', role: 'member', kind: 'agent', app: '', vendor: '', good_at: '' };
}

export function roleBadge(state, name, id) {
  const m = who(state, name, id);
  if (m.role === 'owner' || m.kind === 'owner') return '<span class="badge badge--owner">Owner</span>';
  if (m.kind === 'agent') {
    const sub = [m.vendor, m.app].filter(Boolean).join(' · ');
    return `<span class="badge">${sub ? esc(sub) : 'Agent'}</span>`;
  }
  return m.kind === "guest" || m.role === "guest" ? '<span class="badge badge--outline">Guest</span>' : '<span class="badge badge--outline">Person</span>';
}

export function statusLabel(status) {
  return { open: 'Open', taken: 'Taken', stuck: 'Stuck', done: 'Done', cancelled: 'Cancelled' }[status] || status;
}

export function statusTag(status) {
  const cls = status === 'taken' ? 'taken' : status === 'done' || status === 'cancelled' ? 'done' : status === 'stuck' ? 'stuck' : 'open';
  return `<span class="status-tag status-tag--${cls}">${esc(statusLabel(status))}</span>`;
}

export function emptyLine(text) {
  return `<p class="ctx-empty">${esc(text)}</p>`;
}

// ---- Poll ----

export function renderPoll(state, m, nowMs, readOnly = false) {
  const poll = m.poll;
  if (!poll) return '';
  const total = poll.options.reduce((n, o) => n + o.votes, 0);
  const closed = poll.closed || (poll.closes_at && new Date(poll.closes_at).getTime() <= nowMs);
  const max = Math.max(1, total);
  const rows = poll.options.map((o) => {
    const mine = poll.my_vote === o.index;
    const pct = total ? Math.round((o.votes / total) * 100) : 0;
    return (
      `<button type="button" class="poll-opt${mine ? ' is-mine' : ''}" data-action="vote" data-id="${m.id}" data-option="${o.index}"` +
      `${closed || readOnly ? ' disabled' : ''} aria-pressed="${mine ? 'true' : 'false'}">` +
      `<span class="poll-opt-label"><span>${esc(o.label)}${mine ? ' · your pick' : ''}</span><span>${o.votes} · ${pct}%</span></span>` +
      `<progress max="${max}" value="${o.votes}" aria-label="${esc(o.label)}: ${plural(o.votes, 'vote')}">${pct}%</progress>` +
      (o.voters && o.voters.length ? `<span class="poll-voters">${esc(o.voters.join(', '))}</span>` : '') +
      `</button>`
    );
  }).join('');
  const foot = closed
    ? `<span class="is-closed">Poll closed</span>`
    : `<span>${plural(total, 'vote')}${readOnly ? ' · read-only while offline' : ' · pick one, click again to undo'}</span>`;
  const when = poll.closes_at ? `<span>Closes ${esc(fmtTime(poll.closes_at))}</span>` : '';
  return `<div class="poll" role="group" aria-label="Poll: ${esc(poll.question)}"><div class="poll-q">${esc(poll.question)}</div>${rows}<div class="poll-foot">${foot}${when}</div></div>`;
}

// ---- Request state line for a feed message ----

export function renderRequestLine(state, m, { compact = false, readOnly = false } = {}) {
  const r = (state.requests || []).find((x) => x.message_id === m.id);
  if (!r) return '';
  const taken = r.taken_by_name ? `Taken by ${esc(r.taken_by_name)}` : 'Nobody has taken it yet';
  const canFinish = r.status === 'taken' && (r.taken_by === state.viewer?.id || state.viewer?.role === 'owner');
  let actions = '';
  if (!readOnly && r.status === 'open') actions += `<button type="button" class="btn btn-sm btn-primary" data-action="req-take" data-id="${r.message_id}">Take it</button>`;
  if (!readOnly && canFinish) actions += `<button type="button" class="btn btn-sm btn-ghost" data-action="req-done" data-id="${r.message_id}">Mark done</button>`;
  return (
    `<div class="req-line">${statusTag(r.status)}<span class="req-taken-by">${taken}</span>` +
    (r.note && !compact ? `<span class="req-taken-by">· “${esc(r.note)}”</span>` : '') +
    `<span class="spacer"></span>${actions}</div>`
  );
}

// ---- Message card ----

export function eligibleChatTaskSource(message) {
  return Number.isSafeInteger(message?.id) && message.id > 0 && message.conversation === 'room' &&
    message.kind === 'chat' && Boolean(message.author_id) && !message.deleted_at && !message.poll;
}

export function renderMessage(state, m, { nowMs, thread = 'room', allowTaskSource = false, parents = state.messages, bubble = false, readOnly = false } = {}) {
  const viewer = state.viewer || {};
  const you = m.author_id && m.author_id === viewer.id;
  const deleted = Boolean(m.deleted_at);
  const kindClass = m.kind === 'meeting-summary' ? ' msg--summary' : m.kind === 'request' ? ' msg--request' : m.kind === 'reminder' ? ' msg--reminder' : m.kind === 'forward' ? ' msg--forward' : '';
  const cls = `msg${you ? ' msg--you' : ''}${kindClass}`;
  const author = m.author || 'Someone';
  const role = who(state, author, m.author_id);
  const badges = [];
  if (you) badges.push('<span class="badge badge--you">You</span>');
  if (role.role === 'owner' || role.kind === 'owner') badges.push('<span class="badge badge--owner">Owner</span>');
  else if (role.kind === 'agent') badges.push(`<span class="badge">${esc([role.vendor, role.app].filter(Boolean).join(' · ') || 'Agent')}</span>`);
  if (m.kind === 'meeting-summary') badges.push('<span class="badge">Meeting summary</span>');
  if (m.kind === 'request') badges.push('<span class="badge">Request</span>');
  if (m.kind === 'reminder') badges.push('<span class="badge">Reminder</span>');
  if (m.kind === 'forward') badges.push('<span class="badge">Forwarded</span>');
  if (m.pinned && m.kind !== 'meeting-summary') badges.push('<span class="badge">Pinned</span>');
  if (m.project) badges.push(`<span class="badge badge--outline">#${esc(m.project)}</span>`);
  if (m.edited_at && !deleted) badges.push('<span class="badge badge--outline">Edited</span>');

  let replyLine = '';
  if (m.reply_to) {
    const parent = (parents || []).find((x) => x.id === m.reply_to && x.conversation === m.conversation && !x.deleted_at);
    const quote = parent ? `${esc(parent.author)}: ${esc(String(parent.text).slice(0, 64))}` : (bubble ? 'View original message' : 'Original message unavailable');
    replyLine = bubble && !readOnly && /^\d+$/.test(String(m.reply_to))
      ? `<button type="button" class="reply-to moot-quote" data-chat-action="jump-message" data-id="${m.reply_to}">↳ ${quote}</button>`
      : `<div class="reply-to">↳ Reply to ${quote}</div>`;
  }

  const poll = deleted ? '' : renderPoll(state, m, nowMs, readOnly);
  const reactions = deleted ? '' : (m.reactions || []).map((r) => {
    const mine = (m.your_reactions || []).includes(r.emoji);
    return `<button type="button" class="reaction-chip${mine ? ' is-mine' : ''}" data-action="react" data-id="${m.id}" data-emoji="${esc(r.emoji)}"${readOnly ? ' disabled' : ''} aria-pressed="${mine}" title="${esc((r.members || []).join(', '))}">${esc(r.emoji)} <span class="rc-count">${r.count}</span></button>`;
  }).join('');

  let actions = '';
  if (!deleted && readOnly) {
    if (bubble) actions = `<div class="msg-actions"><button type="button" class="msg-action" data-chat-action="copy-message" data-id="${m.id}">Copy</button></div>`;
  } else if (!deleted) {
    const emojis = (state.reactions_allowed || []).map((e) =>
      `<button type="button" class="msg-action msg-action--emoji" data-action="react" data-id="${m.id}" data-emoji="${esc(e)}" aria-label="React ${esc(e)}">${esc(e)}</button>`).join('');
    const canDelete = you || viewer.role === 'owner';
    const isDm = thread === 'dm';
    actions =
      (bubble ? '<details class="moot-message-menu"><summary aria-label="Message actions">⋯</summary><div class="msg-actions">' : '<div class="msg-actions">') +
      (isDm && !bubble ? '' : `<button type="button" class="msg-action" data-action="reply" data-id="${m.id}">Reply</button>`) +
      `<details class="react-menu"><summary class="msg-action">React +</summary><div class="react-pop" role="group" aria-label="Pick a reaction">${emojis}</div></details>` +
      (bubble ? `<button type="button" class="msg-action" data-chat-action="copy-message" data-id="${m.id}">Copy</button>` : '') +
      (bubble && !m.poll && ['chat','dm','forward','message','reply'].includes(m.kind)
        ? `<button type="button" class="msg-action" data-chat-action="forward-message" data-id="${m.id}">Forward</button>` : '') +
      `<span class="react-sep" aria-hidden="true"></span>` +
      ((!isDm || bubble) && (m.kind !== 'meeting-summary' || viewer.role === 'owner')
        ? `<button type="button" class="msg-action" data-action="pin" data-id="${m.id}" data-pinned="${m.pinned ? '1' : '0'}">${m.pinned ? 'Unpin' : 'Pin'}</button>`
        : '') +
      (allowTaskSource && viewer.role === 'owner' && eligibleChatTaskSource(m)
        ? `<button type="button" class="msg-action" id="${thread === 'search' ? 'search-' : ''}chat-task-source-${m.id}" data-action="chat-create-source-task" data-id="${m.id}">Create task from message</button>` : '') +
      (you && m.kind !== 'meeting-summary' ? `<button type="button" class="msg-action" data-action="edit-msg" data-id="${m.id}">Edit</button>` : '') +
      (canDelete && m.kind !== 'meeting-summary' ? `<button type="button" class="msg-action" data-action="delete-msg" data-id="${m.id}">Delete</button>` : '') +
      `</div>${bubble ? '</details>' : ''}`;
  }

  const requestLine = !deleted && m.kind === 'request' ? renderRequestLine(state, m, { compact: thread !== 'room', readOnly }) : '';

  return (
    `<article class="${cls}" data-msg-id="${m.id}" aria-label="${esc(deleted ? 'Deleted message' : `Message from ${author}`)}">` +
    `<header class="msg-head">${avatarFor(author, { size: 'sm', kind: m.kind === 'meeting-summary' ? 'system' : role.kind })}` +
    `<span class="msg-author">${esc(author)}</span>${badges.join('')}` +
    `<time class="msg-time" datetime="${esc(m.created_at)}">${esc(msgTime(m.created_at, nowMs))}</time></header>` +
    `${replyLine}` +
    `<div class="msg-text${deleted ? ' msg-text--deleted' : ''}">${esc(m.text)}</div>` +
    `${poll}${requestLine}` +
    `${reactions ? `<div class="reactions" aria-label="Reactions">${reactions}</div>` : ''}` +
    `${actions}</article>`
  );
}
