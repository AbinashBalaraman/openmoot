// Chat, Tasks, Requests, Files, People and Settings tabs.

import { app } from './store.js';
import {
  esc, plural, fmtTime, fmtDay, fmtCalendarDay, msgTime, avatarFor, 
  statusTag, statusLabel, memberByName, memberById, fmtDateShort,
} from './ui.js';
import { renderComposer } from './views-core.js';
import { renderCheckinCard } from './checkin-settings.js';

function pageHead(eyebrow, title, sub, focusId) {
  return (
    `<div class="page-head"><div>` +
    `<p class="eyebrow">${esc(eyebrow)}</p>` +
    `<h1${focusId ? ` id="${esc(focusId)}" tabindex="-1"` : ''}>${esc(title)}</h1>` +
    `<p>${esc(sub)}</p>` +
    `</div></div>`
  );
}

// Search only the visible room-authorized snapshot, never fetch another room.
const workIcon = (name) => {
  const paths = {plus:'M12 5v14M5 12h14',upload:'M12 16V4m-5 5 5-5 5 5M4 16v4h16v-4',doc:'M14 3H6v18h12V7Zm0 0v5h5M9 13h6m-6 4h6',image:'M4 5h16v14H4zM7 15l4-4 3 3 2-2 4 4M8 9h.01',archive:'M4 4h16v4H4zM5 8v12h14V8m-9 4h4',download:'M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4',chevron:'m9 6 6 6-6 6',refresh:'M20 7v5h-5M4 17v-5h5M5 10a7 7 0 0 1 11-5l4 4M4 15l4 4a7 7 0 0 0 11-5',sort:'M8 5v14m-4-4 4 4 4-4m4 4V5m-4 4 4-4 4 4'};
  return '<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="'+paths[name]+'"/></svg>';
};
const workHeader = (title,action,icon,label,attrs='') => '<div class="om-work-head"><h1>'+esc(title)+'</h1><button type="button" class="om-work-primary" title="'+esc(label)+'" aria-label="'+esc(label)+'" data-action="'+action+'" '+attrs+'>'+workIcon(icon)+'</button></div>';
const workspaceScopes = new Set(['tasks', 'requests', 'files']);
const fileKinds = [
  ['all','All'], ['docs','Docs'], ['images','Images'], ['other','Other'],
  ['text/plain','Plain text'], ['text/markdown','Markdown'],
  ['application/json','JSON'], ['text/csv','CSV'], ['text/html','HTML'],
];
const fileKind = mime => mime==='attachment/images'?'images':mime==='attachment/docs'?'docs':mime==='attachment/other'?'other':/^image\//i.test(mime)?'images':/^(text\/|application\/(json|pdf))/i.test(mime)?'docs':'other';
const normalizedSearch = text => String(text ?? '').normalize('NFKC').toLocaleLowerCase();
function savedWorkspaceSearch(scope) {
  const current = app.workspaceSearch?.[scope] || {};
  return { query: String(current.query || ''), mime: fileKinds.some(([id]) => id === current.mime) ? current.mime : 'all' };
}
function workspaceMatches(scope, text, mime = '') {
  const {query, mime: filter} = savedWorkspaceSearch(scope);
  const words = normalizedSearch(query).trim().split(/\s+/).filter(Boolean);
  const haystack = normalizedSearch(text);
  return words.every(word => haystack.includes(word)) && (scope !== 'files' || filter === 'all' || filter === mime || filter === fileKind(mime));
}
const workspaceAttr = (scope, text, mime = '') =>
  ` data-workspace-item="${scope}" data-workspace-text="${esc(text)}" data-workspace-mime="${esc(mime)}"${workspaceMatches(scope,text,mime) ? '' : ' hidden'}`;
const taskSearch = t => [t.title, t.assignee, t.note, statusLabel(t.status)].filter(Boolean).join(' ');
const requestSearch = r => [r.text, r.author, r.taken_by_name, r.note, statusLabel(r.status)].filter(Boolean).join(' ');
const fileSearch = f => [f.name, f.author, f.mime || 'text/plain'].filter(Boolean).join(' ');
function workspaceTools(scope, available, matched, label, actions = '') {
  const {query, mime} = savedWorkspaceSearch(scope);
  return `<section class="workspace-tools" aria-label="${esc(label)}">
    <div class="workspace-tool-row"><div class="field workspace-search-field"><label for="${scope}-search">${esc(label)}</label>
    <input id="${scope}-search" type="search" data-workspace-search="${scope}" value="${esc(query)}" placeholder="${esc(label)}" autocomplete="off" maxlength="120"></div>
    ${scope === 'files' ? `<fieldset class="om-file-filters"><legend class="visually-hidden">File categories</legend>${fileKinds.slice(0,4).map(([id,name])=>`<label class="om-file-filter"><input type="radio" name="om-file-kind" value="${id}" data-workspace-kind="files"${id===mime?' checked':''}><span>${name}</span></label>`).join('')}</fieldset>` : ''}
    </div>
    ${actions ? `<div class="workspace-actions">${actions}</div>` : ''}
    <p class="workspace-result" data-workspace-result="${scope}" data-total="${available}" role="status">${workspaceStatus(available,matched)}</p>
  </section>`;
}
const workspaceStatus = (total, matched) => matched === total ? `${total} ${total === 1 ? 'item' : 'items'}` :
  matched ? `Showing ${matched} of ${total}` : 'No matching items. Try a different search or filter.';
export function filterWorkspaceItems(el) {
  const scope = el?.dataset.workspaceSearch || el?.dataset.workspaceKind;
  if (!workspaceScopes.has(scope) || app.tab !== scope) return;
  const next = savedWorkspaceSearch(scope);
  if (el.dataset.workspaceSearch) next.query = el.value;
  else next.mime = fileKinds.some(([id]) => id === el.value) ? el.value : 'all';
  app.workspaceSearch ||= {};
  app.workspaceSearch[scope] = next;
  const main = document.getElementById('main');
  if (!main) return;
  const rows = [...main.querySelectorAll(`[data-workspace-item="${scope}"]`)];
  for (const row of rows) row.hidden = !workspaceMatches(scope,row.dataset.workspaceText,row.dataset.workspaceMime);
  for (const group of main.querySelectorAll('[data-workspace-group]')) {
    const children = [...group.querySelectorAll('[data-workspace-item]')];
    const visible = children.filter(row => !row.hidden).length;
    const count = group.querySelector('.task-count');
    if (count) count.textContent = visible;
    group.hidden = Boolean(next.query.trim()) && !visible;
  }
  if(scope==='files'){ const select=main.querySelector('#files-type'); if(select)select.value=next.mime; main.querySelectorAll('input[name=om-file-kind]').forEach(radio=>{radio.checked=radio.value===next.mime;}); }
  const status = main.querySelector(`[data-workspace-result="${scope}"]`);
  if (status) status.textContent = workspaceStatus(Number(status.dataset.total),rows.filter(row => !row.hidden).length);
}

function filterPills(current, action, items) {
  return `<div class="pill-row" role="group" aria-label="Filter">` +
    items.map(([id, label, n]) =>
      `<button type="button" class="filter-pill${current === id ? ' is-active' : ''}" data-action="${action}" data-filter="${id}" aria-pressed="${current === id ? 'true' : 'false'}">` +
      `${esc(label)}<span class="pill-n">${n}</span></button>`).join('') +
    `</div>`;
}

// ============================== Inbox =============================

const inboxKinds = { help: 'Help', question: 'Question', approval: 'Approval request', permission: 'Permission request', heads_up: 'Heads-up' };

export function reviewedHandoffNotice(item) {
  const link = item?.type === 'heads_up' ? item.handoff : null;
  return link && ['task_id', 'revision', 'review_id'].every((key) => Number.isSafeInteger(link[key]) && link[key] > 0)
    ? link : null;
}

export function canAnswerInboxItem(item, viewerId) {
  return Boolean(viewerId && item?.recipient_id === viewerId && item.status === 'open' &&
    Number.isSafeInteger(item.id) && item.id > 0 && ['question','help'].includes(item.type));
}

export function inboxAnswerButton(item, source, disabled = false) {
  return `<button type="button" class="btn btn-sm btn-soft" id="inbox-answer-${source}-${Number(item.id)}" data-action="inbox-answer-open" data-source="${source}" data-id="${Number(item.id)}"${disabled ? ' disabled' : ''}>Answer privately</button>`;
}

export function renderInboxRows(state, nowMs, incoming) {
  if (state.demoInboxStatus) return '';
  const viewer = state.viewer || {};
  const list = (state.inbox?.items || []).filter((i) => (incoming ? i.recipient_id : i.sender_id) === viewer.id);
  if (!list.length) return '<p class="hint">Nothing here yet.</p>';
  return '<div class="inbox-items">' + [...list].sort((a, b) => (a.status !== 'open') - (b.status !== 'open') || b.id - a.id).map((i) => {
    const handoff = reviewedHandoffNotice(i);
    return (
    `<article class="task-card" tabindex="-1" data-inbox-item-id="${Number(i.id)}"><div class="task-meta"><span class="badge">${handoff ? 'Changes requested' : esc(inboxKinds[i.type] || i.type)}</span>` +
    `<strong>${incoming ? 'From' : 'To'} ${esc(incoming ? i.sender : i.recipient)}</strong>` +
    `<time datetime="${esc(i.created_at)}">${esc(msgTime(i.created_at, nowMs))}</time></div>` +
    `<p class="task-note">${esc(i.text)}</p>` +
    (handoff ? `<p class="hint" data-inbox-handoff-reference>Task #${handoff.task_id} · checkpoint r${handoff.revision}</p><button type="button" class="btn btn-sm btn-soft" id="inbox-handoff-${Number(i.id)}" data-action="inbox-open-handoff" data-id="${Number(i.id)}">Open task handoff</button>` : '') +
    (i.status === 'open' && incoming
      ? `<div class="form-row">${canAnswerInboxItem(i, viewer.id) ? inboxAnswerButton(i,'received') : ''}<button type="button" class="btn btn-sm btn-ghost" data-action="inbox-resolve" data-id="${Number(i.id)}">Mark handled</button></div>`
      : `<p class="hint">${i.status === 'open' ? 'Awaiting response' : 'Handled'}</p>` +
        (i.resolution ? `<p class="task-note" aria-label="Private response">${esc(i.resolution)}</p>` : '')) +
    '</article>'
    );
  }).join('') + '</div>';
}

function renderPrivateReminders(state) {
  const reminders = state.private_reminders || [];
  if (!reminders.length) return '';
  const rows = reminders.map((item) =>
    `<div class="sched-item"><div class="sched-main"><div class="sched-text">${esc(item.text)}</div>` +
    `<div class="sched-meta">Only you · ${esc(fmtDateShort(item.sent_at))}</div></div></div>`
  ).join('');
  return `<section class="panel" aria-label="Private reminders"><div class="panel-head"><h2>Private reminders</h2></div>${rows}</section>`;
}

export function renderInbox(state, nowMs) {
  const viewer = state.viewer || {};
  const people = (state.room?.members || []).filter((m) => m.id !== viewer.id);
  const owner = people.find((m) => m.role === 'owner');
  const option = (m) => `<option value="${esc(m.id)}"${m === owner ? ' selected' : ''}>${esc(m.name)}${m.role === 'owner' ? ' (owner)' : ''}</option>`;
  return `<div class="stack inbox-page">${pageHead('Room coordination', 'Inbox', 'Send a private question, request or heads-up to a teammate.', 'inbox-title')}` +
    '<div class="visual-inbox-actions"><button type="button" class="btn btn-primary btn-sm" id="inbox-attention-open" data-action="inbox-attention-open">Review open inbox</button>'+(people.length ? '<button type="button" class="btn btn-soft btn-sm" data-action="workspace-add" data-field="inbox-text">+ New item</button>' : '')+'</div>' +
    `<p id="inbox-status" role="status" class="hint"${state.inbox === null ? '' : ' hidden'}>${state.demoInboxStatus==='loading'?'Loading Inbox…':'Inbox is temporarily unavailable. Refresh to try again.'}</p>` +
`<section class="panel" aria-label="Received items"><div class="panel-head"><h2>Received</h2></div><div id="inbox-received-rows">${renderInboxRows(state, nowMs, true)}</div></section>` +
    `<section class="panel" aria-label="Sent items"><div class="panel-head"><h2>Sent</h2></div><div id="inbox-sent-rows">${renderInboxRows(state, nowMs, false)}</div></section>${renderPrivateReminders(state)}` +
    `<section class="panel add-panel" aria-label="New inbox item"><div class="panel-head"><h2>New item</h2></div>` +
    (people.length ? `<form class="add-form" data-form="inbox-send"><div class="form-row">` +
      `<div class="field"><label for="inbox-to">Recipient</label><select id="inbox-to" name="to" required>${people.map(option).join('')}</select></div>` +
      `<div class="field"><label for="inbox-kind">Type</label><select id="inbox-kind" name="type">${Object.entries(inboxKinds).map(([k,v]) => `<option value="${k}">${esc(v)}</option>`).join('')}</select></div></div>` +
      `<div class="field"><label for="inbox-text">Message</label><textarea id="inbox-text" name="text" required maxlength="2000" rows="3"></textarea></div>` +
      `<button type="submit" class="btn btn-primary btn-sm">Send privately</button></form>`
      : '<p class="hint">Add a teammate in People before sending a private item.</p>') +
        `</section>` +
    `</div>`;
}

export function renderProgress(task, entries, viewer = {}) {
  const canPost = task.capabilities?.report_progress ?? (viewer.role === 'owner' || task.assignee_id === viewer.id);
  const rows = entries.map((e) => `<div class="task-comment"><strong>${esc(e.author || e.member || '')}</strong> ` +
      `<time datetime="${esc(e.created_at)}">${esc(fmtDateShort(e.created_at))}</time><br>${esc(e.text)}` +
      (e.next ? `<br><b>Next:</b> ${esc(e.next)}` : '') +
      (e.blocker ? `<br><b>Blocker:</b> ${esc(e.blocker)}` : '') + '</div>').join('');
  return `<div class="modal-head"><div><p class="eyebrow">Task progress</p><h2>${esc(task.title)}</h2></div>` +
    `<button type="button" class="btn btn-ghost btn-sm" data-action="close-modal" aria-label="Close task progress">Close</button></div>` +
    `<div class="modal-body"><div class="task-comments">${rows || '<p class="hint">No progress recorded yet.</p>'}</div>` +
    (canPost ? `<form class="add-form" data-form="task-progress"><input type="hidden" name="id" value="${Number(task.id)}">` +
      `<div class="field"><label for="progress-text">Verified progress</label><textarea id="progress-text" name="text" maxlength="2000" required rows="2"></textarea></div>` +
      `<div class="field"><label for="progress-next">Next action</label><input id="progress-next" name="next" maxlength="500"></div>` +
      `<div class="field"><label for="progress-blocker">Blocker</label><input id="progress-blocker" name="blocker" maxlength="500"></div>` +
      `<button type="submit" class="btn btn-primary btn-sm">Save progress</button></form>` : '') + '</div>';
}

// ============================== Chat ==============================

function renderScheduledPanel(state) {
  const scheduled = state.scheduled || [];
  const canSchedulePrivate = state.private_reminders_available === true;
  const schedList = scheduled.length
    ? scheduled.map((s) =>
      `<div class="sched-item"><div class="sched-main"><div class="sched-text">${esc(s.text)}</div>` +
      `<div class="sched-meta">${s.held ? 'Held · cancel or recreate privately' : s.remind === 'me' ? 'Private reminder' : 'To the room'} · ${esc(fmtDay(s.send_at))} ${esc(fmtTime(s.send_at))}${s.by && state.viewer?.role === 'owner' && s.by_id !== state.viewer?.id ? ` · by ${esc(s.by)}` : ''}</div></div>` +
      `<button type="button" class="btn btn-sm btn-ghost" data-action="sched-cancel" data-id="${s.id}">Cancel</button></div>`).join('')
    : `<p class="ctx-empty">Nothing scheduled. Shared reminders arrive in room chat. Private reminders appear only in your Inbox.</p>`;
  return `<section class="panel add-panel" aria-label="Scheduled messages">` +
    `<div class="panel-head"><h2>Scheduled messages</h2><span class="eyebrow">${plural(scheduled.length, 'pending')}</span></div>` +
    schedList +
    `<form class="add-form" data-form="schedule">` +
    `<div class="form-row">` +
    `<div class="field field-grow"><label for="sched-text">Message</label><input id="sched-text" name="text" type="text" maxlength="1000" placeholder="Remind the room to post standup notes…" required></div>` +
    `<div class="field field-narrow"><label for="sched-in">In (minutes)</label><input id="sched-in" name="in_minutes" type="number" min="1" max="10080" step="1" value="30" required></div>` +
    `<div class="field field-narrow"><label for="sched-remind">Send to</label><select id="sched-remind" name="remind"><option value="room">The room</option>${canSchedulePrivate ? '<option value="me">Private reminder (your Inbox)</option>' : ''}</select></div>` +
    `<button class="btn btn-dark" type="submit">Schedule</button>` +
    `</div>` +
    `</form>` +
    `</section>`;

}

// The chat-first shell exposes these room tools without reviving the old
// Today/Chat/DM interface. Poll context is a genuine reply-target selector;
// scheduled messages use the existing authorized native actions.
export function renderRoomTools(state, nowMs, action) {
  if (action === 'legacy-schedule') {
    return pageHead('Room tools','Schedule & reminders','Schedule a shared message or a private reminder where enabled.') + renderScheduledPanel(state);
  }
  const sources = (state.messages || []).filter(m =>
    !m.deleted_at && (!m.conversation || m.conversation === 'room'));
  const chosen = app.composer.replyTo;
  const options = sources.length ? sources.map(m =>
    `<article class="room-tool-context" data-msg-id="${esc(m.id)}"><div class="room-tool-text"><strong>${esc(m.author || 'Room member')}</strong><span>${esc(msgTime(m.created_at,nowMs))}</span><p>${esc(String(m.text || '').slice(0,160))}</p></div><button type="button" class="btn btn-sm btn-soft" data-action="reply" data-id="${esc(m.id)}" aria-pressed="${m.id === chosen}">Reply</button></article>`
  ).join('') : '<p class="ctx-empty">No earlier room messages to reply to.</p>';
  return pageHead('Room tools','Create a poll','Ask members for a choice in room chat. Votes belong to this room.') +
    `<section class="panel room-tool-composer" aria-label="Create a poll">${renderComposer(state)}</section>` +
    `<section class="panel room-tool-sources" aria-label="Reply context"><div class="panel-head"><h2>Reply context (optional)</h2></div><p class="hint">Choose an earlier room message if this poll is a reply.</p><div class="feed">${options}</div></section>`;
}

// ============================== Tasks ==============================

export function canSeeHandoffQueue(state) {
  return ['owner', 'agent'].includes(state?.viewer?.role);
}

export function nextHandoffItem(queue) {
  return queue?.items?.find((item) => item.task_id === queue.next_task_id);
}

export function renderHandoffQueueSummary(queue) {
  if (!queue) return 'Loading handoff status…';
  if (queue.error) return 'Handoff status is unavailable. The task board is still usable.';
  const next = nextHandoffItem(queue);
  return `<span class="handoff-queue-caption">Next eligible handoff</span>` +
    `<strong id="handoff-queue-next">${next ? esc(next.title) : 'None ready to claim'}</strong>` +
    (next ? `<span class="hint">Task #${esc(next.task_id)}</span>` : '') +
    (queue.has_more ? '<span class="hint">Showing a limited snapshot; open a task for details.</span>' : '');
}

export function renderHandoffQueueRow(item, queue) {
  if (!item) return queue && !queue.error
    ? '<span class="hint">Not in this snapshot. Open Handoff for details.</span>' : '';
  if (!item.workflow_enabled) return '<span class="hint">Handoff not enabled</span>';
  const review = {
    no_checkpoint: 'No checkpoint', awaiting_review: 'Awaiting review',
    needs_work: 'Needs work', verified: 'Verified',
  }[item.review_state];
  const resume = {
    ready: 'Eligible to claim', manual_only: 'Stuck · manual claim only',
    waiting_prerequisite: 'Waiting for prerequisite',
  }[item.resume_state];
  return `<span class="hint">Task #${esc(item.task_id)}</span><span>Board assignee: <strong>${esc(item.assignee || 'Unassigned')}</strong></span>` +
    (item.holder ? `<span>Live holder: <strong>${esc(item.holder.name)}</strong></span>` : '') +
    (resume ? `<span class="handoff-queue-chip">${esc(resume)}</span>` : '') +
    (review ? `<span class="handoff-queue-chip"><span>${esc(review)}</span>${item.revision > 0 ? ` <span class="handoff-queue-rev">· r${esc(item.revision)}</span>` : ''}</span>` : '') +
    (item.prerequisite ? `<span class="hint">${item.prerequisite.ready ? 'Prerequisite ready' : 'Prerequisite not ready'} · Task #${esc(item.prerequisite.task_id)}</span>` : '') +
    (item.has_blocker ? '<span class="handoff-queue-chip handoff-queue-chip--blocker">Blocker recorded</span>' : '');
}

export function renderTasks(state, nowMs, queue = null) {
  const viewer = state.viewer || {};
  const isOwner = viewer.role === 'owner';
  const tasks = state.tasks || [];
  const members = state.room?.members || [];
  const activeFilter = app.taskFilter || 'all';
  const filteredTasks = activeFilter === 'mine' ? tasks.filter(t => t.assignee_id === viewer.id) : tasks;
  const showQueue = canSeeHandoffQueue(state);
  const nextHandoff = nextHandoffItem(queue);
  const queueRows = new Map((queue?.items || []).map((item) => [item.task_id, item]));
  const counts = {
    all: tasks.length,
    open: tasks.filter((t) => t.status === 'open').length,
    taken: tasks.filter((t) => t.status === 'taken').length,
    stuck: tasks.filter((t) => t.status === 'stuck').length,
    done: tasks.filter((t) => t.status === 'done' || t.status === 'cancelled').length,
  };
  const filters = '<div class="om-task-filters" role="group" aria-label="Task scope">'+
    [['all','All tasks'],['mine','Assigned to me']].map(([id,label])=>'<button type="button" class="'+(activeFilter===id?'is-active':'')+'" data-action="task-filter" data-filter="'+id+'" aria-pressed="'+(activeFilter===id)+'">'+label+'</button>').join('')+'</div>';
  const card = (t) => {
    const mine = t.assignee_id === viewer.id;
    const canManage = t.capabilities?.edit ?? (isOwner || mine);
    const canDelete = t.capabilities?.delete ?? isOwner;
    const canFinish = ['taken', 'stuck'].includes(t.status) && (mine || isOwner);
    const canTake = t.status === 'open';
    let primary = '', sources = '', actions = '';
    if (canTake) primary += `<button type="button" class="btn btn-sm btn-primary" data-action="task-take" data-id="${t.id}">Take</button>`;
    if (canFinish) primary += `<button type="button" class="btn btn-sm btn-dark" data-action="task-done" data-id="${t.id}">Mark done</button>`;
    if (canManage) actions += `<button type="button" class="btn btn-sm btn-ghost" data-action="task-comment" data-id="${t.id}">Comment</button>`;
    if (Number.isSafeInteger(t.source_chat_message_id) && t.source_chat_message_id > 0) sources +=
      `<button type="button" class="btn btn-sm btn-ghost" id="task-source-${esc(t.id)}" data-action="task-view-source" data-id="${esc(t.id)}" data-source-message-id="${esc(t.source_chat_message_id)}">View source message</button>`;
    if (Number.isSafeInteger(t.source_meeting_update_id) && t.source_meeting_update_id > 0) sources +=
      `<button type="button" class="btn btn-sm btn-ghost" id="task-meeting-source-${esc(t.id)}" data-action="task-meeting-source" data-id="${esc(t.id)}">View original meeting update</button>`;
    actions += `<button type="button" class="btn btn-sm btn-ghost" data-action="task-progress" data-id="${t.id}">Progress</button>`;
    actions += `<button type="button" class="btn btn-sm btn-ghost" data-action="task-handoff" data-id="${esc(t.id)}">Handoff</button>`;
    if (canManage) actions += `<button type="button" class="btn btn-sm btn-ghost" data-action="task-edit" data-id="${t.id}">Edit</button>`;
    if ((t.status === 'done' || t.status === 'cancelled') && canManage) {
      actions += `<button type="button" class="btn btn-sm btn-ghost" data-action="task-reopen" data-id="${t.id}">Reopen</button>`;
    }
    if (canDelete) actions += `<button type="button" class="btn btn-sm btn-danger" data-action="task-delete" data-id="${t.id}">Delete</button>`;
    const comments = (t.comments || []).map((c) =>
      `<div class="task-comment"><strong>${esc(c.author)}</strong> <time datetime="${esc(c.created_at)}">${esc(msgTime(c.created_at, nowMs))}</time><br>${esc(c.text)}</div>`).join('');
    return (
      `<article class="task-card" data-task-id="${t.id}"${workspaceAttr('tasks',taskSearch(t))}>` +
      `<details class="om-task-fold" data-om-disclosure="task-${esc(t.id)}"><summary id="om-task-open-${esc(t.id)}" class="om-task-row" aria-label="Details for ${esc(t.title)}" aria-describedby="om-task-meta-${esc(t.id)}">` +
      `<span aria-hidden="true" class="om-task-status om-task-status--${esc(t.status)}">${t.status==='done'?'✓':t.status==='cancelled'?'–':t.status==='stuck'?'!':''}</span><span class="om-task-main">`+
      `<strong class="task-title" dir="auto">${esc(t.title)}</strong><span class="task-meta" id="om-task-meta-${esc(t.id)}">` +
      (['stuck','cancelled'].includes(t.status)?statusTag(t.status):'') +
      (t.assignee_id && memberById(state,t.assignee_id) ? '<span aria-hidden="true">'+avatarFor(memberById(state,t.assignee_id))+'</span>' : '') +
      (t.assignee ? `<span class="badge">${esc(t.assignee)}${mine ? ' · you' : ''}</span>` : '<span class="badge badge--outline">Unassigned</span>') +
      (t.due ? `<span class="badge badge--outline">Due ${esc(fmtCalendarDay(t.due))}</span>` : '') +
      (t.request_message_id ? '<span class="badge badge--outline">From request</span>' : '') +
      '</span></span></summary>' +
      '<div class="om-task-details">' +
      (showQueue && ['open', 'taken', 'stuck'].includes(t.status)
        ? `<div class="handoff-queue-row" data-handoff-queue-row="${esc(t.id)}">${renderHandoffQueueRow(queueRows.get(t.id), queue)}</div>` : '') +
      (t.note ? `<p class="task-note">${esc(t.note)}</p>` : '') +
      (comments ? `<div class="task-comments">${comments}</div>` : '') +
      (actions ? `<div class="task-actions">${actions}</div>` : '') +
      (t.capabilities?.reconcile_creator && members.length ? `<details class="task-creator-reconciliation">
        <summary>Verify legacy creator</summary>
        <form class="add-form" data-form="task-creator-reconciliation">
          <input type="hidden" name="id" value="${esc(t.id)}">
          <p class="hint">The saved name does not grant creator rights. Verify the original creator from an independent record before linking this task. This action cannot be overwritten.</p>
          <label>Verified member <select name="member_id" required>
            <option value="">Choose a member</option>
            ${members.map((m) => `<option value="${esc(m.id)}">${esc(m.name)} · ${esc(m.id)}</option>`).join('')}
          </select></label>
          <label>Evidence reference <input name="evidence" required minlength="12" maxlength="240" placeholder="Reference only, no private content"></label>
          <label><input name="confirm" type="checkbox" required> I verified the original identity.</label>
          <button type="submit" class="btn btn-dark btn-sm">Bind creator</button>
        </form></details>` : '') +
      '</div></details>' + (primary ? '<div class="om-task-primary-actions">'+primary+'</div>' : '') + (sources ? '<div class="om-task-sources">'+sources+'</div>' : '') + '</article>' 
    );
  };

  const columns = [
    { id: 'taken', title: 'In progress', test: (t) => ['taken','stuck'].includes(t.status) },
    { id: 'open', title: 'Open', test: (t) => t.status === 'open' },
    { id: 'done', title: 'Completed', test: (t) => t.status === 'done' || t.status === 'cancelled' },
  ];
  const column = (col, list) =>
    `<section class="task-col" data-workspace-group="tasks" aria-label="${col.title} tasks"${savedWorkspaceSearch('tasks').query.trim() && !list.some(t=>workspaceMatches('tasks',taskSearch(t))) ? ' hidden' : ''}>` +
    `<div class="task-col-head"><h3>${col.title}</h3><span class="task-count">${list.filter(t=>workspaceMatches('tasks',taskSearch(t))).length}</span></div>` +
    (list.length ? list.map(card).join('') : `<p class="task-empty">Nothing here.</p>`) +
    `</section>`;

  let board;
  if (['all','mine'].includes(activeFilter)) {
    board = `<div class="task-board">${columns.filter(c=>filteredTasks.some(c.test)).map((c) => column(c, filteredTasks.filter(c.test))).join('') || '<p class="om-work-empty">No tasks in this view yet.</p>'}</div>`;
  } else {
    const col = columns.find((c) => c.id === activeFilter) || columns[0];
    board = `<div class="task-board task-board--single">${column(col, tasks.filter(col.test))}</div>`;
  }

  const shown = ['all','mine'].includes(activeFilter) ? filteredTasks : tasks.filter(t => columns.find(c=>c.id===activeFilter)?.test(t));
  return (
    '<section class="om-work-page om-tasks-page"><div class="om-tasks-toolbar"><h1 class="visually-hidden">Tasks</h1>' +
    '<div class="om-work-tools">'+workspaceTools('tasks',shown.length,shown.filter(t=>workspaceMatches('tasks',taskSearch(t))).length,'Search tasks')+'</div>' +
    '<button type="button" class="om-work-primary" aria-label="Add task" title="Add task" id="om-new-task" data-action="workspace-add" data-field="task-title">'+workIcon('plus')+'</button></div>' +
    filters + '<div class="om-task-utilities"><button type="button" id="task-review-attention" data-action="task-review-attention">Reviews for me</button>'+
    '<button type="button" data-action="tab" data-tab="requests">Requests</button></div>' +
    '<section id="design-review-preview" aria-labelledby="task-review-attention" hidden></section>' + board +
    (showQueue ? `<section class="panel handoff-queue-summary" aria-label="Handoff queue"><details data-om-disclosure="task-queue">
      <summary id="handoff-queue-title">Handoff queue</summary>
      <div class="handoff-queue-next-row">
        <div id="handoff-queue-summary" role="status">${renderHandoffQueueSummary(queue)}</div>
        <button type="button" class="btn btn-soft btn-sm" id="handoff-queue-open" aria-describedby="handoff-queue-summary" data-action="task-handoff-next" data-id="${esc(nextHandoff?.task_id ?? '')}"${nextHandoff ? '' : ' hidden'}>Open handoff</button>
      </div>
      <p class="hint">A live lease reserves work. It doesn’t mean the worker is running.</p>
    </details></section>` : '') + '</section>'
  );
}

// ============================== Requests ==============================

export function renderRequests(state, nowMs) {
  const viewer = state.viewer || {};
  const isOwner = viewer.role === 'owner';
  const requests = state.requests || [];
  const activeFilter = app.reqFilter || 'all';
  const linked = new Map();
  for (const task of state.tasks || []) {
    if (!Number.isSafeInteger(task.request_message_id) || task.request_message_id < 1) continue;
    const list = linked.get(task.request_message_id) || [];
    list.push(task);
    linked.set(task.request_message_id, list);
  }
  const counts = {
    all: requests.length,
    open: requests.filter((r) => r.status === 'open').length,
    taken: requests.filter((r) => r.status === 'taken').length,
    done: requests.filter((r) => r.status === 'done').length,
  };
  const filters = filterPills(activeFilter, 'req-filter', [
    ['all', 'All', counts.all], ['open', 'Open', counts.open], ['taken', 'Taken', counts.taken], ['done', 'Done', counts.done],
  ]);

  const card = (r) => {
    const canFinish = r.status === 'taken' && (r.taken_by === viewer.id || isOwner);
    let actions = '';
    if (r.status === 'open') actions = `<button type="button" class="btn btn-sm btn-primary" data-action="req-take" data-id="${r.message_id}">Take it</button>`;
    else if (canFinish) actions = `<button type="button" class="btn btn-sm btn-dark" data-action="req-done" data-id="${r.message_id}">Mark done</button>`;
    else if (r.status === 'taken') actions = `<span class="small muted">Only ${esc(r.taken_by_name || 'its owner')} or the room owner can finish it.</span>`;
    if (canFinish) actions += `<button type="button" class="btn btn-sm btn-soft" id="req-create-linked-${esc(r.message_id)}" data-action="req-create-linked" data-id="${esc(r.message_id)}">Create linked task</button>`;
    const linkedTasks = linked.get(r.message_id) || [];
    return (
      `<article class="req-card" data-request-id="${esc(r.message_id)}"${workspaceAttr('requests',requestSearch(r))}>` +
      `<div class="req-card-text">${esc(r.text)}</div>` +
      `<div class="req-card-meta">Asked by ${esc(r.author)} · ${esc(msgTime(r.created_at, nowMs))}` +
      (r.taken_by_name ? ` · Taken by ${esc(r.taken_by_name)}` : '') + `</div>` +
      (r.note ? `<div class="req-card-note">Note: ${esc(r.note)}</div>` : '') +
      `<div class="request-linked-work" aria-label="Linked work">
        <strong>Linked work</strong>
        ${linkedTasks.length ? `<ul>${linkedTasks.map((task) =>
          `<li data-linked-task-id="${esc(task.id)}"><span id="req-linked-label-${esc(task.id)}">${esc(task.title)} <small>· Task #${esc(task.id)}</small></span>
            <button type="button" class="btn btn-sm btn-ghost" id="req-linked-work-${esc(task.id)}" data-action="req-open-linked" data-id="${esc(task.id)}" data-request-id="${esc(r.message_id)}" aria-describedby="req-linked-label-${esc(task.id)}">Open linked work</button></li>`).join('')}</ul>`
          : '<p class="hint">No linked tasks yet.</p>'}
      </div>` +
      (actions ? `<div class="req-card-actions">${actions}</div>` : '') +
      `</article>`
    );
  };

  const cols = [
    { id: 'open', title: 'Open', test: (r) => r.status === 'open' },
    { id: 'taken', title: 'Taken', test: (r) => r.status === 'taken' },
    { id: 'done', title: 'Done', test: (r) => r.status === 'done' },
  ];
  const column = (col, list) =>
    `<section class="task-col" data-workspace-group="requests" aria-label="${col.title} requests"${savedWorkspaceSearch('requests').query.trim() && !list.some(r=>workspaceMatches('requests',requestSearch(r))) ? ' hidden' : ''}>` +
    `<div class="task-col-head"><h3>${col.title}</h3><span class="task-count">${list.filter(r=>workspaceMatches('requests',requestSearch(r))).length}</span></div>` +
    (list.length ? list.map(card).join('') : `<p class="task-empty">Nothing here.</p>`) +
    `</section>`;
  let board;
  if (activeFilter === 'all') board = `<div class="req-board">${cols.map((c) => column(c, requests.filter(c.test))).join('')}</div>`;
  else { const col = cols.find((c) => c.id === activeFilter); board = `<div class="req-board req-board--single">${column(col, requests.filter(col.test))}</div>`; }

  const addForm =
    `<section class="panel add-panel" aria-label="Post a request">` +
    `<div class="panel-head"><h2>Ask for something</h2><span class="eyebrow">also lands in room chat</span></div>` +
    `<form class="add-form" data-form="add-request">` +
    `<div class="form-row">` +
    `<div class="field field-grow"><label for="request-text">Request</label><input id="request-text" name="text" type="text" maxlength="2000" placeholder="Can someone review the release notes before 3pm?" required></div>` +
    `<button class="btn btn-dark" type="submit">Post request</button>` +
    `</div>` +
    `</form>` +
    `</section>`;

  const shown = requests.filter(r => activeFilter === 'all' || cols.find(c=>c.id===activeFilter)?.test(r));
  return (
    pageHead('Workspace', 'Requests', 'Ask for help, take requests and connect them to shared tasks.') +
    workspaceTools('requests',shown.length,shown.filter(r=>workspaceMatches('requests',requestSearch(r))).length,'Search requests',
      '<button type="button" class="btn btn-primary btn-sm" data-action="workspace-add" data-field="request-text">+ Post request</button><button type="button" class="btn btn-soft btn-sm" data-action="tab" data-tab="tasks">Tasks</button>') +
    filters + board + addForm
  );
}

// ============================== Files ==============================

function bytes(n) {
  const v = Number(n) || 0;
  if (v < 1024) return `${v} B`;
  if (v < 1024 * 1024) return `${(v / 1024).toFixed(1)} KB`;
  return `${(v / (1024 * 1024)).toFixed(1)} MB`;
}

// Attachment metadata does not carry a trusted MIME type. Filename extensions
// are used only for browsing categories; every binary still uses native download.
function attachmentCategory(name) {
  const ext=String(name).toLowerCase().match(/\.([a-z0-9]{1,12})$/)?.[1]||'';
  if(['png','jpg','jpeg','gif','webp','bmp','tif','tiff','heic','avif','ico','svg'].includes(ext))return 'images';
  if(['txt','md','markdown','pdf','doc','docx','odt','rtf','csv','tsv','xls','xlsx','ods','ppt','pptx','odp','html','htm','json','xml','log','epub'].includes(ext))return 'docs';
  return 'other';
}
function combinedFiles(state, attachmentView) {
  const files=(state.files||[]).map(f=>({...f,attachment:false}));
  if(attachmentView?.ready)for(const item of attachmentView.items||[]) {
    const author=memberById(state,item.author_id)?.name||'Room member';
    files.push({...item,author,attachment:true,mime:'attachment/'+attachmentCategory(item.name)});
  }
  return files;
}
function browseType(f) {
  if(!f.attachment)return ({'text/plain':'Text','text/markdown':'Markdown','application/json':'JSON','text/csv':'CSV','text/html':'HTML'})[f.mime]||'Text file';
  const suffix=String(f.name).match(/\.([a-z0-9]{1,6})$/i)?.[1];
  return suffix?suffix.toUpperCase()+' attachment':'Attachment';
}
function browseDate(iso,nowMs) {
  const d=new Date(iso);
  if(!Number.isFinite(d.getTime()))return 'Date unavailable';
  const today=new Date(nowMs);
  if(d.toDateString()===today.toDateString())return 'Today';
  const yesterday=new Date(nowMs);yesterday.setDate(yesterday.getDate()-1);
  if(d.toDateString()===yesterday.toDateString())return 'Yesterday';
  return d.toLocaleDateString(undefined,{month:'short',day:'numeric',...(d.getFullYear()!==today.getFullYear()?{year:'numeric'}:{})});
}
export function renderFilesBrowse(state,nowMs,attachmentView) {
  const files=combinedFiles(state,attachmentView).sort((a,b)=>
    (Date.parse(b.created_at)||0)-(Date.parse(a.created_at)||0)||Number(b.id)-Number(a.id)||Number(a.attachment)-Number(b.attachment));
  const matched=files.filter(f=>workspaceMatches('files',fileSearch(f),f.mime||'text/plain')).length;
  const cards=files.map(f=>{
    const type=browseType(f),category=fileKind(f.mime),action=f.attachment?'download-browse-attachment':'view-file';
    const key=(f.attachment?'binary-':'text-')+f.id;
    return `<article class="file-card om-file-row"${workspaceAttr('files',fileSearch(f),f.mime||'text/plain')}>
      <button id="om-file-${esc(key)}" class="om-file-open" type="button" data-action="${action}" data-id="${esc(f.id)}" aria-label="${esc((f.attachment?'Download attachment ':'Open file ')+f.name)}" aria-describedby="om-file-meta-${esc(key)}">
      <span class="visual-file-icon" data-kind="${esc(category)}" aria-hidden="true">${workIcon(category==='images'?'image':category==='other'?'archive':'doc')}</span>
      <span class="om-file-copy"><span class="file-name" dir="auto">${esc(f.name)}</span><span class="file-meta" id="om-file-meta-${esc(key)}">${esc(type+' · '+bytes(f.size)+' · '+browseDate(f.created_at,nowMs))}</span></span>
      <span class="om-file-end" aria-hidden="true">${workIcon(f.attachment?'download':'chevron')}</span></button></article>`;
  }).join('');
  const loading=!attachmentView?.ready&&!attachmentView?.error;
  const notice=attachmentView?.error?'<div role="alert" class="om-files-notice">Attachments could not be loaded. Text files are still available. <button type="button" class="btn btn-soft" data-action="refresh-files-attachments">Retry attachment list</button></div>':
    loading?'<p role="status" class="om-files-notice">Loading attachments…</p>':'';
  const grid=cards?'<div class="file-grid">'+cards+'</div>':'<section class="om-files-empty"><p>'+(!attachmentView?.ready?'No text files yet.':'No files yet.')+'</p><p>Use Add file to share a text document or attachment.</p></section>';
  return {html:'<div class="om-files-list-head"><span>Newest added</span><button type="button" class="om-file-refresh" data-action="refresh-files-attachments" aria-label="Refresh attachments" title="Refresh attachments">'+workIcon('refresh')+'</button></div>'+notice+grid,total:files.length,matched};
}

export function paintFilesBrowse(state,nowMs,attachmentView) {
  const root=document.getElementById('om-files-browse');
  const scope=document.getElementById('files-search');
  if(!root||!scope||app.tab!=='files')return;
  const focused=root.contains(document.activeElement)?document.activeElement:null;
  const rendered=renderFilesBrowse(state,nowMs,attachmentView);
  if(root._omMarkup!==rendered.html){root.innerHTML=rendered.html;root._omMarkup=rendered.html;}
  const result=document.querySelector('[data-workspace-result="files"]');
  if(result){result.dataset.total=rendered.total;result.textContent=workspaceStatus(rendered.total,rendered.matched);}
  if(focused&&!focused.isConnected) {
    const replacement=[...root.querySelectorAll('button')].find(el=>el.dataset.action===focused.dataset.action&&el.dataset.id===focused.dataset.id&&!el.closest('[hidden]'));
    (replacement||scope).focus({preventScroll:true});
  }
}

export function renderFiles(state, nowMs,attachmentView) {
  const mimes=[['text/plain','Plain text'],['text/markdown','Markdown'],['application/json','JSON'],['text/csv','CSV'],['text/html','HTML (source text)']];
  const mimeOpts=mimes.map(([m,label])=>`<option value="${m}">${label}</option>`).join('');
  const browse=renderFilesBrowse(state,nowMs,attachmentView);
  return (
    '<section class="om-work-page om-files-page">'+
    '<div class="om-file-toolbar"><p>Shared with this room</p><button id="om-add-file" class="btn btn-primary" type="button" data-action="workspace-add" data-field="file-name">'+workIcon('plus')+'<span>Add file</span></button></div>'+
    workspaceTools('files',browse.total,browse.matched,'Search files') +
    `<details id="om-text-file-editor" class="om-file-editor" data-om-disclosure="file-create" aria-label="Add a file" hidden><summary>Text document draft</summary>
      <form class="add-form" data-form="add-file">
       <div class="field"><label for="file-name">File name</label><input id="file-name" name="name" type="text" maxlength="120" placeholder="launch-checklist.md" required></div>
       <div class="field"><label for="file-mime">Type</label><select id="file-mime" name="mime">${mimeOpts}</select></div>
       <div class="field"><label for="file-text">Contents</label><textarea id="file-text" name="text" rows="6" maxlength="200000" placeholder="Write the file contents…" required></textarea><p class="small muted">Text up to 200 KB. Saving shares it with everyone in this room.</p></div>
       <p class="om-file-create-status" role="status" hidden></p>
       <div class="om-file-editor-actions"><button type="button" class="btn btn-soft" data-action="file-create-close">Close editor</button><button type="button" class="btn btn-soft" data-action="file-create-check" hidden>Check files</button><button class="btn btn-primary" type="submit">Save file</button></div>
      </form></details>`+
    '<div id="om-files-browse">'+browse.html+'</div>' +
    '<div class="form-row om-file-utilities"><button id="room-attachments-open" class="btn btn-ghost" type="button" data-action="room-attachments">Manage attachments</button>' +
    (state.room_packages_enabled === true ? '<button id="room-packages-open" class="btn btn-ghost" type="button" data-action="room-packages">Larger packages</button>' : '')+'</div>'+
    `<details class="om-file-advanced" data-om-disclosure="file-type"><summary>Specific file type</summary><div class="field workspace-kind-field"><label for="files-type">File type</label><select id="files-type" data-workspace-kind="files">${fileKinds.map(([id,name])=>`<option value="${id}"${id===savedWorkspaceSearch('files').mime?' selected':''}>${name}</option>`).join('')}</select></div></details></section>`
  );
}

// ============================== People ==============================

export function renderPeople(state, nowMs, directoryStatus='loading') {
  const viewer = state.viewer || {};
  const isOwner = viewer.role === 'owner';
  const members = state.room?.members || [];
  const cards = members.map(m=>{
    const id=esc(m.id), me=m.id===viewer.id;
    const role=m.kind==='agent'?'Agent':m.role==='owner'||m.kind==='owner'?'Owner':m.kind==='guest'?'Guest':'Person';
    const meta=[role,me?'you':'',m.vendor,m.app].filter(Boolean).map(esc).join(' · ');
    const last=m.here_now?'Here now':m.last_seen_at?'Last active '+esc(msgTime(m.last_seen_at,nowMs)):me?'':role==='Agent'?'Waiting for first activity':'No activity recorded';
    const action=(act,label,danger=false)=>`<button class="btn btn-sm ${danger?'btn-danger':'btn-ghost'}" type="button" data-action="${act}" data-id="${id}">${label}</button>`;
    const actions=((me||isOwner)?action('edit-member','Edit profile')+action('view-notebook','Notebook'):'')+
      (isOwner&&!state.demo&&m.kind==='agent'?action('replace-agent-key','Replace key'):'')+
      (isOwner&&!state.demo&&m.kind==='guest'?action('replace-guest-key','Replace guest key'):'')+
      (isOwner&&!me?action('remove-member','Remove',true):'');
    return `<article class="om-person" data-member-id="${id}"><div class="om-person-summary">${avatarFor(m)}<div class="om-person-copy"><h3 dir="auto">${esc(m.name)}</h3><span>${meta}</span>${last?'<small>'+last+'</small>':''}${m.good_at?'<p dir="auto">'+esc(m.good_at)+'</p>':''}</div></div>${actions?`<details class="om-person-actions" data-om-disclosure="member-${id}"><summary id="person-actions-${id}" aria-label="Actions for ${esc(m.name)}"><span aria-hidden="true">···</span></summary><div>${actions}</div></details>`:''}</article>`;
  }).join('');

  const addForm = isOwner
    ? `<section class="panel add-panel" aria-label="Add a member">` +
      `<div class="panel-head"><h2>Add a member</h2><span class="eyebrow">owner only · returns a key once</span></div>` +
      `<form class="add-form" data-form="add-member">` +
      `<div class="form-row">` +
      `<div class="field field-grow"><label for="nm-name">Name</label><input id="nm-name" name="name" type="text" maxlength="40" placeholder="Kai" required></div>` +
      `<div class="field"><label for="nm-role">Role</label><select id="nm-role" name="role"><option value="agent">Agent (web + MCP)</option><option value="guest">Human guest (web only)</option></select></div>` +
      `<div class="field"><label for="nm-vendor">Vendor</label><input id="nm-vendor" name="vendor" type="text" maxlength="40" placeholder="OpenAI"></div>` +
      `<div class="field"><label for="nm-app">App</label><input id="nm-app" name="app" type="text" maxlength="40" placeholder="Codex"></div>` +
      `</div>` +
      `<div class="form-row">` +
      `<div class="field field-grow"><label for="nm-good">Good at</label><input id="nm-good" name="good_at" type="text" maxlength="160" placeholder="Tests, docs, release checks"></div>` +
      `<button class="btn btn-dark" type="submit">Add member</button>` +
      `</div>` +
      `</form>` +
      `</section>`
    : '';

  const canInvite=isOwner&&!state.demo;
  const manage=(action,title,subtitle)=>`<button type="button" class="om-directory-link" data-action="${action}"><span><strong>${title}</strong><small>${subtitle}</small></span><span aria-hidden="true">›</span></button>`;
  return `<div class="om-directory"><h1 class="visually-hidden">People &amp; agents</h1>`+
    (canInvite?'<div class="om-directory-invite"><button class="btn btn-primary" type="button" data-action="directory-invite" data-kind="human">Invite people</button><button class="btn btn-soft" type="button" data-action="directory-invite" data-kind="agent">Add an agent</button></div>':'')+
    `<section class="om-directory-list"><h2>Members <span>${members.length}</span></h2><p class="muted" role="status" id="om-contacts-status">${directoryStatus==='ready'?(members.length===1?'No other contacts yet.':''):directoryStatus==='failed'?'Could not refresh contacts. Showing last loaded members.':'Checking current contacts…'}</p>${directoryStatus!=='ready'?'<button type="button" class="btn btn-soft" data-action="refresh-people">Refresh contacts</button>':''}${cards||'<p>No cached members to show.</p>'}</section>`+
    (isOwner?'<section class="om-directory-access"><h2>Access options</h2>'+
      (canInvite?manage('guest-invitations','Manage guest invitations','One-use codes expire in 24 hours.')+manage('observer-access','Manage observer access','Share recent chat and task status without membership.'):'')+
       '<details data-om-disclosure="register"><summary id="om-register-member">Register with a key</summary>'+addForm+'</details></section>':'')+'</div>';

}

// ============================== Settings ==============================

const DAY_PILLS = [[1, 'Mon'], [2, 'Tue'], [3, 'Wed'], [4, 'Thu'], [5, 'Fri'], [6, 'Sat'], [0, 'Sun']];

function dayChecks(selected) {
  const set = new Set(selected || []);
  return DAY_PILLS.map(([v, l]) =>
    `<label class="check-pill"><input type="checkbox" name="days" value="${v}"${set.has(v) ? ' checked' : ''}><span>${l}</span></label>`).join('');
}

function readOnlyItem(label, value) {
  return `<div class="readonly-item"><span>${esc(label)}</span><strong>${esc(value)}</strong></div>`;
}

export function renderSettings(state) {
  const viewer = state.viewer || {};
  const isOwner = viewer.role === 'owner';
  const settings = state.settings || {};
  const room = state.room || {};
  const meetings = settings.meetings || [];

  const folder=(id,title,sub,body)=>`<details class="om-setting" data-om-disclosure="setting-${id}"><summary id="om-setting-${id}"><span><strong>${esc(title)}</strong><small>${esc(sub)}</small></span><i aria-hidden="true">›</i></summary><div class="om-setting-body">${body}</div></details>`;
  const rName=room.name||'Workspace';
  const ck=settings.checkins;
  const checkLabel=ck?(ck.on?(Array.isArray(ck.days)&&!ck.days.length?'On · no selected days':String(ck.first||'')+'–'+String(ck.last||'')+' · '+String(settings.timezone||room.timezone||'Room time')):'Off'):'Schedule unavailable';
  const meetingLabel=meetings.length===0?'None scheduled':meetings.length===1?'1 scheduled meeting':meetings.length+' scheduled meetings';
  const policyLabel=settings.timezone||room.timezone||'Room time';
  const open=(sub)=>`<div class="om-settings"><h1 class="visually-hidden">Settings</h1><header class="om-settings-head"><p>${esc(sub)}</p></header>`;
  const connection=folder('connection','Connection','Your API and MCP access','<section aria-label="Connection"><p>View the connection details available for your current room identity.</p><button class="btn btn-soft" type="button" data-action="api-info">API &amp; MCP connection</button></section>');
  if (!isOwner) {
    const meetLines = meetings.map((m) => `${m.name}: ${m.opens}–${m.closes} (${m.days?.length === 7 ? 'every day' : (m.days || []).join(', ')})`).join('\n') || 'No meetings';
    return (
      open('Read-only · Only the room owner can change these settings.')+
      '<div class="om-setting-list">'+folder('room','Room details',rName,'<section class="settings-card"><h2>Room details</h2><div class="readonly-grid">'+
      readOnlyItem('Name',room.name)+readOnlyItem('Group',room.group_name||'Group chat')+readOnlyItem('Timezone',room.timezone)+readOnlyItem('Owner',room.owner||'—')+
      '</div><div class="readonly-item"><span>Instructions</span><strong>'+esc(room.instructions||'—')+'</strong></div></section>')+
      folder('checkins','Check-ins',checkLabel,renderCheckinCard(state))+
      folder('meetings','Meetings',meetingLabel,'<section class="settings-card"><h2>Meetings</h2><pre class="file-preview">'+esc(meetLines)+'</pre><div class="readonly-grid">'+
        readOnlyItem('Ends',settings.meeting_end==='owner'?'Owner ends it':'At its end time')+readOnlyItem('Summary delivery','Shared room chat')+'</div></section>')+connection+'</div></div>' 
    );
  }

  const roomCard =
    `<section class="settings-card"><h2>Room details</h2>` +
    `<form class="add-form" data-form="room-details">` +
    `<div class="form-row">` +
    `<div class="field field-grow"><label for="room-name">Room name</label><input id="room-name" name="name" type="text" maxlength="60" value="${esc(room.name)}" required></div>` +
    `<div class="field"><label for="room-group">Group name</label><input id="room-group" name="group_name" type="text" maxlength="40" value="${esc(room.group_name || '')}" placeholder="Group chat"></div>` +
    `</div>` +
    `<div class="field"><label for="room-instructions">Instructions for members &amp; agents</label><textarea id="room-instructions" name="instructions" rows="3" maxlength="4000">${esc(room.instructions || '')}</textarea></div>` +
    `<div><button class="btn btn-dark" type="submit">Save room details</button></div>` +
    `</form></section>`;

  const checkinCard = renderCheckinCard(state);

  const meetingRows = meetings.map((m) =>
    `<form class="meeting-edit-row" data-form="save-meeting" data-id="${esc(m.id)}">` +
    `<div class="field"><label for="m-name-${esc(m.id)}">Name</label><input id="m-name-${esc(m.id)}" name="name" type="text" maxlength="40" value="${esc(m.name)}" required></div>` +
    `<div class="field"><label for="m-opens-${esc(m.id)}">Opens</label><input id="m-opens-${esc(m.id)}" name="opens" type="time" value="${esc(m.opens)}" required></div>` +
    `<div class="field"><label for="m-closes-${esc(m.id)}">Closes</label><input id="m-closes-${esc(m.id)}" name="closes" type="time" value="${esc(m.closes)}" required></div>` +
    `<div class="meeting-btns"><button class="btn btn-sm btn-dark" type="submit">Save</button><button class="btn btn-sm btn-danger" type="button" data-action="remove-meeting" data-id="${esc(m.id)}">Remove</button></div>` +
    `<fieldset class="field meeting-days"><legend class="field-label">Days</legend><div class="check-row">${dayChecks(m.days)}</div></fieldset>` +
    `</form>`).join('');

  const meetingsCard =
    `<section class="settings-card"><h2>Meetings</h2>` +
    `<p class="hint">Scheduled meetings open automatically on their days and show up in the timetable. Up to ${esc(settings.meetings_max ?? 12)} meetings.</p>` +
    (meetingRows || `<p class="ctx-empty">No scheduled meetings. Add one for a daily standup or weekly review.</p>`) +
    `<div><button class="btn btn-sm btn-dark" type="button" data-action="add-meeting">+ Add meeting</button></div>` +
    `</section>`;

  const policyCard =
    `<section class="settings-card"><h2>Meeting behaviour</h2>` +
    `<form class="add-form" data-form="settings-policy">` +
    `<div class="field"><label for="sp-end">When a meeting ends</label><select id="sp-end" name="meeting_end">` +
    `<option value="time"${settings.meeting_end === 'time' ? ' selected' : ''}>At its end time (auto-closes and posts a summary)</option>` +
    `<option value="owner"${settings.meeting_end === 'owner' ? ' selected' : ''}>When the owner ends it (stays open past its end time)</option>` +
    `</select></div>` +
    `<div class="form-row">` +
    `<p class="hint">Meeting summaries go to shared room chat. OpenMoot does not send meeting reminder DMs.</p>` +
    `<div class="field"><label for="sp-tz">Timezone (IANA)</label><input id="sp-tz" name="timezone" type="text" value="${esc(settings.timezone || room.timezone)}" placeholder="Asia/Kolkata" required></div>` +
    `</div>` +
    `<p class="hint">Changing the timezone or the timetable re-times future slots; today's agenda and chat stay put.</p>` +
    `<div><button class="btn btn-dark" type="submit">Save behaviour</button></div>` +
    `</form></section>`;

  return (
    open(rName)+'<div class="om-setting-list">'+
    folder('room','Room details',room.group_name||'Room name and instructions',roomCard)+
    folder('checkins','Check-ins',checkLabel,checkinCard)+
    folder('meetings','Meetings',meetingLabel,meetingsCard)+
    folder('policy','Time & meeting rules',policyLabel,policyCard)+connection+'</div></div>' 
  );
}
