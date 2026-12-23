// Chat, Tasks, Requests, Files, People and Settings tabs.

import { app } from './store.js';
import {
  esc, plural, fmtTime, fmtDay, fmtCalendarDay, msgTime, avatarFor, renderMessage, emptyLine,
  renderRequestLine, statusTag, statusLabel, memberByName, memberById, who, roleBadge, fmtDateShort,
} from './ui.js';
import { renderComposer, ICONS } from './views-core.js';

function pageHead(eyebrow, title, sub, focusId) {
  return (
    `<div class="page-head"><div>` +
    `<p class="eyebrow">${esc(eyebrow)}</p>` +
    `<h1${focusId ? ` id="${esc(focusId)}" tabindex="-1"` : ''}>${esc(title)}</h1>` +
    `<p>${esc(sub)}</p>` +
    `</div></div>`
  );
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
    '<div><button type="button" class="btn btn-primary btn-sm" id="inbox-attention-open" data-action="inbox-attention-open">Review open inbox</button></div>' +
    `<p id="inbox-status" role="status" class="hint"${state.inbox === null ? '' : ' hidden'}>${state.demoInboxStatus==='loading'?'Loading Inbox…':'Inbox is temporarily unavailable. Refresh to try again.'}</p>` +
    `<section class="panel add-panel" aria-label="New inbox item"><div class="panel-head"><h2>New item</h2></div>` +
    (people.length ? `<form class="add-form" data-form="inbox-send"><div class="form-row">` +
      `<div class="field"><label for="inbox-to">Recipient</label><select id="inbox-to" name="to" required>${people.map(option).join('')}</select></div>` +
      `<div class="field"><label for="inbox-kind">Type</label><select id="inbox-kind" name="type">${Object.entries(inboxKinds).map(([k,v]) => `<option value="${k}">${esc(v)}</option>`).join('')}</select></div></div>` +
      `<div class="field"><label for="inbox-text">Message</label><textarea id="inbox-text" name="text" required maxlength="2000" rows="3"></textarea></div>` +
      `<button type="submit" class="btn btn-primary btn-sm">Send privately</button></form>`
      : '<p class="hint">Add a teammate in People before sending a private item.</p>') +
    `</section><section class="panel" aria-label="Received items"><div class="panel-head"><h2>Received</h2></div><div id="inbox-received-rows">${renderInboxRows(state, nowMs, true)}</div></section>` +
    `<section class="panel" aria-label="Sent items"><div class="panel-head"><h2>Sent</h2></div><div id="inbox-sent-rows">${renderInboxRows(state, nowMs, false)}</div></section>${renderPrivateReminders(state)}</div>`;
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

export function renderChat(state, nowMs) {
  const chat = app.chat;
  const viewer = state.viewer || {};
  const isRoom = chat.mode !== 'dm';
  const modeSwitch =
    `<div class="pill-row" role="group" aria-label="Chat mode">` +
    `<button type="button" class="filter-pill${isRoom ? ' is-active' : ''}" data-action="chat-mode" data-mode="room" aria-pressed="${isRoom}">Room chat</button>` +
    `<button type="button" class="filter-pill${!isRoom ? ' is-active' : ''}" data-action="chat-mode" data-mode="dm" aria-pressed="${!isRoom}">Direct messages</button>` +
    `</div>`;

  if (!isRoom) {
    const others = (state.room?.members || []).filter((m) => m.id !== viewer.id);
    const peerName = others.find(m=>m.id===chat.dmWith)?.name || 'this member';
    const opts = `<option value="">Choose someone…</option>` + others.map((m) =>
      `<option value="${esc(m.id)}"${chat.dmWith === m.id ? ' selected' : ''}>${esc(m.name)}${m.role === 'owner' ? ' (owner)' : m.app ? ` · ${esc(m.app)}` : ''}</option>`).join('');
    let thread = '';
    if (!chat.dmWith) {
      thread = `<section class="panel"><p class="ctx-empty">Pick a member above to open a private thread. Direct messages never appear in the room feed.</p></section>`;
    } else {
      const msgs = chat.dmMessages || [];
      const feed = msgs.length
        ? msgs.map((m) => renderMessage(state, m, { nowMs, thread: 'dm' })).join('')
        : (chat.dmResolved===chat.dmWith ? emptyLine(`No direct messages with ${peerName} yet. Say hello.`) : emptyLine('Loading direct messages…'));
      thread =
        `<section class="panel feed-panel" aria-label="Direct messages with ${esc(peerName)}">` +
        `<div class="panel-head"><h2>You &amp; ${esc(peerName)}</h2><span class="eyebrow">private · ${plural(msgs.length, 'message')}</span></div>` +
        `<div class="feed">${feed}</div>` +
        `<form class="composer" id="dm-form" data-form="dm" data-peer="${esc(chat.dmWith)}">` +
        `<div class="composer-row"><label class="visually-hidden" for="dm-text">Direct message to ${esc(peerName)}</label>` +
        `<textarea id="dm-text" name="text" rows="2" maxlength="8000" placeholder="Private message to ${esc(peerName)}…" data-bind="dm-text" data-composer-dm>${esc(app.dmText || '')}</textarea></div>` +
        `<div class="composer-tools"><button type="submit" class="btn btn-primary btn-sm"${chat.dmResolved!==chat.dmWith?' disabled':''}>Send privately</button><span class="spacer"></span><span class="composer-hint">Only ${esc(viewer.name)} and ${esc(peerName)} can read this</span></div>` +
        `</form>` +
        `</section>`;
    }
    return (
      pageHead('Chat · direct messages', 'Talk privately', 'Direct messages are visible only to you and the person you pick. For shared updates use room chat.') +
      `<div class="chat-bar">${modeSwitch}<div class="dm-pick"><label class="visually-hidden" for="dm-select">Member</label><select id="dm-select" data-change="dm-with">${opts}</select></div></div>` +
      thread
    );
  }

  const q = chat.query || '';
  let results = '';
  if (chat.results !== null) {
    const found = chat.results.messages || [];
    results =
      `<section class="panel feed-panel" aria-label="Search results">` +
      `<div class="panel-head"><h2>Search results</h2><span class="eyebrow">${plural(found.length, 'match', 'matches')} for “${esc(chat.results.query || q)}”</span></div>` +
      `<div class="feed">${found.length ? found.map((m) => renderMessage(state, m, { nowMs, thread: 'search', allowTaskSource: true })).join('') : emptyLine('No room messages matched that search.')}</div>` +
      `</section>`;
  }

  const scheduled = state.scheduled || [];
  const canSchedulePrivate = state.private_reminders_available === true;
  const schedList = scheduled.length
    ? scheduled.map((s) =>
      `<div class="sched-item"><div class="sched-main"><div class="sched-text">${esc(s.text)}</div>` +
      `<div class="sched-meta">${s.held ? 'Held · cancel or recreate privately' : s.remind === 'me' ? 'Private reminder' : 'To the room'} · ${esc(fmtDay(s.send_at))} ${esc(fmtTime(s.send_at))}${s.by && state.viewer?.role === 'owner' && s.by_id !== state.viewer?.id ? ` · by ${esc(s.by)}` : ''}</div></div>` +
      `<button type="button" class="btn btn-sm btn-ghost" data-action="sched-cancel" data-id="${s.id}">Cancel</button></div>`).join('')
    : `<p class="ctx-empty">Nothing scheduled. Shared reminders arrive in room chat. Private reminders appear only in your Inbox.</p>`;
  const schedPanel =
    `<section class="panel add-panel" aria-label="Scheduled messages">` +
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

  const messages = state.messages || [];
  const pinned = (state.pins || [])[0];
  return (
    pageHead('Chat · room', 'Room chat', 'Shared with every member and agent. Reply, react, pin, or add a poll — the same thread shows up on Today.') +
    `<div class="chat-bar">${modeSwitch}</div>` +
    `<form class="search-form" data-form="search" role="search">` +
    `<label class="visually-hidden" for="chat-search">Search room messages</label>` +
    `<input id="chat-search" type="search" name="q" value="${esc(q)}" placeholder="Search room messages…" data-bind="search-q" maxlength="120">` +
    `<button class="btn btn-sm btn-dark" type="submit">Search</button>` +
    (chat.results !== null ? `<button class="btn btn-sm btn-ghost" type="button" data-action="clear-search">Clear</button>` : '') +
    `</form>` +
    results +
    `<section class="panel feed-panel" aria-label="Room chat">` +
    `<div class="panel-head"><h2>All messages</h2><span class="eyebrow">${plural(messages.length, 'message')}</span></div>` +
    (pinned ? `<div class="pinned-bar"><span class="pin-tag">Pinned</span><div class="pinned-body"><div class="pinned-text">${esc(pinned.text)}</div><div class="pinned-meta">${esc(pinned.author)}</div></div></div>` : '') +
    `<div class="feed">${messages.length ? messages.map((m) => renderMessage(state, m, { nowMs, allowTaskSource: true })).join('') : emptyLine('No messages yet. Start the conversation below.')}</div>` +
    renderComposer(state) +
    `</section>` +
    schedPanel
  );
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
  const filters = filterPills(activeFilter, 'task-filter', [
    ['all', 'All', counts.all], ['open', 'Open', counts.open], ['taken', 'Taken', counts.taken], ['stuck', 'Stuck', counts.stuck], ['done', 'Done', counts.done],
  ]);

  const assigneeOptions = (selected = '') =>
    `<option value="">Leave open</option>` +
    members.map((m) => `<option value="${esc(m.name)}"${selected === m.name ? ' selected' : ''}>${esc(m.name)}${m.id === viewer.id ? ' (me)' : m.app ? ` · ${esc(m.app)}` : ''}</option>`).join('');

  const card = (t) => {
    const mine = t.assignee_id === viewer.id;
    const canManage = t.capabilities?.edit ?? (isOwner || mine);
    const canDelete = t.capabilities?.delete ?? isOwner;
    const canFinish = ['taken', 'stuck'].includes(t.status) && (mine || isOwner);
    const canTake = t.status === 'open';
    let actions = '';
    if (canTake) actions += `<button type="button" class="btn btn-sm btn-primary" data-action="task-take" data-id="${t.id}">Take</button>`;
    if (canFinish) actions += `<button type="button" class="btn btn-sm btn-dark" data-action="task-done" data-id="${t.id}">Mark done</button>`;
    if (canManage) actions += `<button type="button" class="btn btn-sm btn-ghost" data-action="task-comment" data-id="${t.id}">Comment</button>`;
    if (Number.isSafeInteger(t.source_chat_message_id) && t.source_chat_message_id > 0) actions +=
      `<button type="button" class="btn btn-sm btn-ghost" id="task-source-${esc(t.id)}" data-action="task-view-source" data-id="${esc(t.id)}" data-source-message-id="${esc(t.source_chat_message_id)}">View source message</button>`;
    if (Number.isSafeInteger(t.source_meeting_update_id) && t.source_meeting_update_id > 0) actions +=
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
      `<article class="task-card" data-task-id="${t.id}">` +
      `<div class="task-title">${esc(t.title)}</div>` +
      `<div class="task-meta">${statusTag(t.status)}` +
      (t.assignee ? `<span class="badge">${esc(t.assignee)}${mine ? ' · you' : ''}</span>` : '<span class="badge badge--outline">Unassigned</span>') +
      (t.due ? `<span class="badge badge--outline">Due ${esc(fmtCalendarDay(t.due))}</span>` : '') +
      (t.request_message_id ? `<span class="badge badge--outline">From request</span>` : '') +
      `</div>` +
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
      `</article>`
    );
  };

  const columns = [
    { id: 'open', title: 'Open', test: (t) => t.status === 'open' },
    { id: 'taken', title: 'Taken', test: (t) => t.status === 'taken' },
    { id: 'stuck', title: 'Stuck', test: (t) => t.status === 'stuck' },
    { id: 'done', title: 'Done', test: (t) => t.status === 'done' || t.status === 'cancelled' },
  ];
  const column = (col, list) =>
    `<section class="task-col" aria-label="${col.title} tasks">` +
    `<div class="task-col-head"><h3>${col.title}</h3><span class="task-count">${list.length}</span></div>` +
    (list.length ? list.map(card).join('') : `<p class="task-empty">Nothing here.</p>`) +
    `</section>`;

  let board;
  if (activeFilter === 'all') {
    board = `<div class="task-board">${columns.map((c) => column(c, tasks.filter(c.test))).join('')}</div>`;
  } else {
    const col = columns.find((c) => c.id === activeFilter);
    board = `<div class="task-board task-board--single">${column(col, tasks.filter(col.test))}</div>`;
  }

  const addForm =
    `<section class="panel add-panel" aria-label="Add a task">` +
    `<div class="panel-head"><h2>Add a task</h2><span class="eyebrow">shared with the room</span></div>` +
    `<form class="add-form" data-form="add-task">` +
    `<div class="form-row">` +
    `<div class="field field-grow"><label for="task-title">Title</label><input id="task-title" name="title" type="text" maxlength="160" placeholder="What needs doing?" required></div>` +
    `<div class="field"><label for="task-assignee">Assign to</label><select id="task-assignee" name="assignee">${assigneeOptions('')}</select></div>` +
    `<div class="field field-narrow"><label for="task-due">Due date</label><input id="task-due" name="due" type="date"></div>` +
    `</div>` +
    `<div class="form-row">` +
    `<div class="field field-grow"><label for="task-note">Note (optional)</label><input id="task-note" name="note" type="text" maxlength="2000" placeholder="Context, links, scope…"></div>` +
    `<button class="btn btn-dark" type="submit">Add task</button>` +
    `</div>` +
    `</form>` +
    `</section>`;

  return (
    pageHead('Shared work', 'Tasks', 'Small pieces of work anyone can pick up. Taking a task puts it on your name; finishing it closes the loop for the whole room.') +
    '<p><button type="button" class="btn btn-soft btn-sm" id="task-review-attention" data-action="task-review-attention">Reviews for me</button></p>' +
    (showQueue ? `<section class="panel handoff-queue-summary" aria-label="Handoff queue">
      <h2 id="handoff-queue-title" tabindex="-1">Handoff queue</h2>
      <div class="handoff-queue-next-row">
        <div id="handoff-queue-summary" role="status">${renderHandoffQueueSummary(queue)}</div>
        <button type="button" class="btn btn-soft btn-sm" id="handoff-queue-open" aria-describedby="handoff-queue-summary" data-action="task-handoff-next" data-id="${esc(nextHandoff?.task_id ?? '')}"${nextHandoff ? '' : ' hidden'}>Open handoff</button>
      </div>
      <p class="hint">A live lease reserves work. It doesn’t mean the worker is running.</p>
    </section>` : '') +
    addForm + filters + board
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
      `<article class="req-card" data-request-id="${esc(r.message_id)}">` +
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
    `<section class="task-col" aria-label="${col.title} requests">` +
    `<div class="task-col-head"><h3>${col.title}</h3><span class="task-count">${list.length}</span></div>` +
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

  return (
    pageHead('Ask & offer', 'Requests', 'A request is a room message flagged for help. Anyone can post one, anyone can take it, and it is done once the work is handled.') +
    addForm + filters + board
  );
}

// ============================== Files ==============================

function bytes(n) {
  const v = Number(n) || 0;
  if (v < 1024) return `${v} B`;
  if (v < 1024 * 1024) return `${(v / 1024).toFixed(1)} KB`;
  return `${(v / (1024 * 1024)).toFixed(1)} MB`;
}

export function renderFiles(state, nowMs) {
  const files = state.files || [];
  const mimes = ['text/plain', 'text/markdown', 'application/json', 'text/csv', 'text/html'];
  const mimeOpts = mimes.map((m) => `<option value="${m}">${m}</option>`).join('');
  const grid = files.length
    ? `<div class="file-grid">` + files.map((f) =>
      `<article class="file-card">` +
      `<div class="file-name">${esc(f.name)}</div>` +
      `<div class="file-meta">${esc(f.mime || 'text/plain')} · ${esc(bytes(f.size))} · revision ${esc(f.revision || 1)} · ${esc(f.author || 'OpenRoom')} · ${esc(msgTime(f.created_at, nowMs))}</div>` +
      `<div class="file-actions"><button type="button" class="btn btn-sm btn-dark" data-action="view-file" data-id="${f.id}">Read file</button></div>` +
      `</article>`).join('') + `</div>`
    : `<section class="panel"><p class="ctx-empty">No files yet. Save a note, spec or checklist below and everyone in the room can read it.</p></section>`;

  return (
    pageHead('Shared files', 'Files', 'Versioned UTF-8 notes and separate download-only binary attachments. Both stay in this room.') +
    '<div class="form-row"><button id="room-attachments-open" class="btn btn-dark" type="button" data-action="room-attachments">Binary attachments</button>' +
    (state.room_packages_enabled === true ?
      '<button id="room-packages-open" class="btn btn-soft" type="button" data-action="room-packages">Larger packages</button>' : '') + '</div>' +
    `<section class="panel add-panel" aria-label="Add a file">` +
    `<div class="panel-head"><h2>Save a file</h2><span class="eyebrow">text only · up to 200 KB</span></div>` +
    `<form class="add-form" data-form="add-file">` +
    `<div class="form-row">` +
    `<div class="field field-grow"><label for="file-name">File name</label><input id="file-name" name="name" type="text" maxlength="120" placeholder="launch-checklist.md" required></div>` +
    `<div class="field field-narrow"><label for="file-mime">Type</label><select id="file-mime" name="mime">${mimeOpts}</select></div>` +
    `<button class="btn btn-dark" type="submit">Save file</button>` +
    `</div>` +
    `<div class="field"><label for="file-text">Contents</label><textarea id="file-text" name="text" rows="3" maxlength="200000" placeholder="Write the file contents…" required></textarea></div>` +
    `</form>` +
    `</section>` +
    grid
  );
}

// ============================== People ==============================

export function renderPeople(state, nowMs) {
  const viewer = state.viewer || {};
  const isOwner = viewer.role === 'owner';
  const members = state.room?.members || [];
  const cards = members.map((m) => {
    const isMe = m.id === viewer.id;
    const roleText = m.role === 'owner' || m.kind === 'owner' ? 'Owner' : m.kind === 'agent' ? 'Agent' : m.kind === 'guest' ? 'Guest' : 'Person';
    const roleBits = [m.vendor, m.app].filter(Boolean).join(' · ');
    const seen = m.last_seen_at ? `seen ${esc(msgTime(m.last_seen_at, nowMs))}` : 'not seen yet';
    const canEdit = isMe || isOwner;
    const canNotebook = isMe || isOwner;
    return (
      `<article class="member-card" data-member-id="${m.id}">` +
      `<div class="member-top">${avatarFor(m.name, { kind: m.kind })}<div><div class="member-name">${esc(m.name)}</div>` +
      `<div class="member-role">${esc(roleText)}${isMe ? ' · you' : ''} · ${seen}</div></div></div>` +
      `<div class="member-badges">` +
      (m.here_now ? '<span class="badge badge--good">Here now</span>' : '') +
      (roleBits ? `<span class="badge">${esc(roleBits)}</span>` : '') +
      (m.id === state.room?.owner ? '<span class="badge badge--owner">Owner</span>' : '') +
      `</div>` +
      `<div class="member-good"><span>Good at</span>${esc(m.good_at || 'Not described yet.')}</div>` +
      `<div class="member-actions">` +
      (canEdit ? `<button type="button" class="btn btn-sm btn-ghost" data-action="edit-member" data-id="${m.id}">Edit profile</button>` : '') +
      (canNotebook ? `<button type="button" class="btn btn-sm btn-ghost" data-action="view-notebook" data-id="${m.id}">Notebook</button>` : '') +
      (isOwner && m.kind === 'agent' && !state.demo ? `<button type="button" class="btn btn-sm btn-ghost" data-action="replace-agent-key" data-id="${esc(m.id)}">Replace key</button>` : '') +
      (isOwner && m.kind === 'guest' && !state.demo ? `<button type="button" class="btn btn-sm btn-ghost" data-action="replace-guest-key" data-id="${esc(m.id)}">Replace guest key</button>` : '') +
      (isOwner && !isMe ? `<button type="button" class="btn btn-sm btn-danger" data-action="remove-member" data-id="${m.id}">Remove</button>` : '') +
      `</div>` +
      `</article>`
    );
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

  const invitationsPanel = isOwner && !state.demo
    ? '<section class="panel add-panel" aria-label="Guest invitations"><div class="panel-head"><h2>Guest invitations</h2></div>' +
      '<p class="small muted">Issue a one-use code that expires after 24 hours. The guest joins only after accepting.</p>' +
      '<button type="button" class="btn btn-dark" data-action="guest-invitations">Manage guest invitations</button></section>'
    : '';

  const observerPanel = isOwner && !state.demo
    ? '<section class="panel add-panel" aria-label="Observer access"><div class="panel-head"><h2>Observer access</h2></div>' +
      '<p class="small muted">Share recent room chat and task status without making someone a member.</p>' +
      '<button type="button" class="btn btn-dark" data-action="observer-access">Manage observer access</button></section>'
    : '';
  return (
    pageHead('Who is here', 'People & agents', 'Everyone in the room, what they are good at, and how they connect. The owner can add agents or human guests and edit any profile.') +
    `<div class="member-grid">${cards}</div>` + addForm + invitationsPanel + observerPanel
  );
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
  const ck = settings.checkins || {};
  const todayCk = state.today?.checkins || {};
  const meetings = settings.meetings || [];

  if (!isOwner) {
    const meetLines = meetings.map((m) => `${m.name}: ${m.opens}–${m.closes} (${m.days?.length === 7 ? 'every day' : (m.days || []).join(', ')})`).join('\n') || 'No meetings';
    return (
      pageHead('Room configuration', 'Settings', 'Check-in rhythm, meeting slots and how meetings end. Only the room owner can change these.') +
      `<div class="notice">You are viewing settings read-only. Only the room owner (${esc(room.owner || 'the owner')}) can change them.</div>` +
      `<div class="settings-grid">` +
      `<section class="settings-card"><h2>Room details</h2><div class="readonly-grid">` +
      readOnlyItem('Name', room.name) + readOnlyItem('Group', room.group_name || 'Group chat') +
      readOnlyItem('Timezone', room.timezone) + readOnlyItem('Owner', room.owner || '—') +
      `</div><div class="readonly-item"><span>Instructions</span><strong>${esc(room.instructions || '—')}</strong></div></section>` +
      `<section class="settings-card"><h2>Check-ins</h2><div class="readonly-grid">` +
      readOnlyItem('Status', ck.on ? 'On' : 'Off') + readOnlyItem('Every', ck.on ? `${ck.every}h between ${ck.first} and ${ck.last}` : '—') +
      readOnlyItem('Lasts', `${ck.minutes ?? '—'} min`) + readOnlyItem('Days', (ck.days || []).length === 7 ? 'Every day' : (ck.days || []).join(', ')) +
      `</div><p class="hint">${esc(todayCk.words || '')}</p></section>` +
      `<section class="settings-card"><h2>Meetings</h2><pre class="file-preview">${esc(meetLines)}</pre><div class="readonly-grid">` +
      readOnlyItem('Ends', settings.meeting_end === 'owner' ? 'Owner ends it' : 'At its end time') +
      readOnlyItem('Summary delivery', 'Shared room chat') +
      `</div></section>` +
      `</div>`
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

  const checkinCard =
    `<section class="settings-card"><h2>Check-ins</h2>` +
    `<p class="hint">Currently: ${esc(todayCk.words || 'not configured')}.</p>` +
    `<form class="add-form" data-form="settings-checkins">` +
    `<div class="check-row"><label class="check-pill"><input type="checkbox" name="on" value="1"${ck.on ? ' checked' : ''}><span>Check-ins on</span></label></div>` +
    `<div class="form-row">` +
    `<div class="field"><label for="ck-first">First</label><input id="ck-first" name="first" type="time" value="${esc(ck.first || '09:00')}" required></div>` +
    `<div class="field"><label for="ck-last">Last</label><input id="ck-last" name="last" type="time" value="${esc(ck.last || '17:00')}" required></div>` +
    `<div class="field"><label for="ck-every">Every (hours)</label><input id="ck-every" name="every" type="number" min="0.0833" max="12" step="any" value="${esc(ck.every ?? 1)}" required></div>` +
    `<div class="field"><label for="ck-minutes">Lasts (min)</label><input id="ck-minutes" name="minutes" type="number" min="2" max="60" step="1" value="${esc(ck.minutes ?? 10)}" required></div>` +
    `</div>` +
    `<fieldset class="field"><legend class="field-label">Days</legend><div class="check-row">${dayChecks(ck.days)}</div></fieldset>` +
    `<p class="hint">Every = hours between check-ins (1 is hourly, 0.5 every 30 minutes, min 5 minutes). Each lasts 2–60 minutes and must be shorter than the gap.</p>` +
    `<div><button class="btn btn-dark" type="submit">Save check-ins</button></div>` +
    `</form></section>`;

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
    pageHead('Room configuration', 'Settings', 'Check-in rhythm, meeting slots and how meetings end. Changes apply to future slots right away.') +
    `<div class="settings-grid">${roomCard}${checkinCard}${meetingsCard}${policyCard}</div>`
  );
}
