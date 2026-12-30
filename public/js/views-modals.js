// Modal dialog markup. Every modal closes with data-action="close-modal".

import { esc, fmtTime, fmtDateTime, msgTime } from './ui.js';
import { app } from './store.js';
import { reviewedHandoffNotice, canAnswerInboxItem, inboxAnswerButton } from './views-pages.js';

function head(title, sub = '') {
  return (
    `<div class="modal-head"><div>` +
    (sub ? `<p class="eyebrow">${esc(sub)}</p>` : '') +
    `<h2>${esc(title)}</h2></div>` +
    `<button type="button" class="modal-close" data-action="close-modal" aria-label="Close dialog">×</button></div>`
  );
}

export function confirmModal({ title, message, form, hidden = {}, submitLabel = 'Delete', eyebrow = 'Please confirm' }) {
  const hiddenInputs = Object.entries(hidden).map(([k, v]) => `<input type="hidden" name="${esc(k)}" value="${esc(v)}">`).join('');
  return (
    head(title, eyebrow) +
    `<form class="stack" data-form="${esc(form)}">` +
    hiddenInputs +
    `<p>${esc(message)}</p>` +
    `<div class="form-row">` +
    `<button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button>` +
    `<button type="submit" class="btn btn-danger">${esc(submitLabel)}</button>` +
    `</div></form>`
  );
}

export function meetingPngPublishModal(view) {
  const options = (view.items || []).map((item) => `<option value="${esc(item.id)}">${esc(item.name)}</option>`).join('');
  return head('Publish a meeting PNG', 'Current meeting only') +
    '<div class="stack"><p>The image must already be a binary attachment in Files. OpenMoot checks and re-encodes static PNG before anyone can view it. The caption on the text screen stays unchanged.</p>' +
    (view.loading ? '<p role="status">Loading room attachments…</p>' : options ?
      '<form class="stack" data-form="publish-meeting-png"><div class="field"><label for="meeting-png-source">Room attachment</label>' +
      `<select id="meeting-png-source" name="attachment" required><option value="">Choose a PNG attachment</option>${options}</select></div>` +
      '<button class="btn btn-primary" type="submit">Publish image</button></form>' :
      '<p>There are no binary attachments. Add a PNG in Files first.</p>') +
    '<p id="meeting-png-issue" role="alert" hidden></p></div>';
}

export function meetingPngPreviewModal() {
  return head('Published meeting image', 'Current meeting') +
    '<div class="stack"><p id="meeting-png-status" role="status">Reading the current meeting image…</p>' +
    '<div id="meeting-png-frame"></div><button type="button" class="btn btn-ghost" data-action="close-modal">Done</button></div>';
}

export function meetingClipPublishModal(view,kind = 'clip') {
  if (kind === 'audio') return meetingAudioPublishModal(view);
  if (kind === 'av') return meetingAvPublishModal(view);
  const options = (view.items || []).map((item) => `<option value="${esc(item.id)}">${esc(item.name)}</option>`).join('');
  return head('Publish a meeting clip','Current meeting only') +
    '<div class="stack"><p>Choose a silent VP8 WebM attachment no longer than 2 seconds and up to 512 KiB. OpenMoot prepares a separate clip that disappears when the meeting closes or the service restarts.</p>' +
    (view.loading ? '<p role="status">Loading room attachments…</p>' : options ?
      '<form class="stack" data-form="publish-meeting-clip"><div class="field"><label for="meeting-clip-source">Room attachment</label>' +
      `<select id="meeting-clip-source" name="attachment" required><option value="">Choose a WebM attachment</option>${options}</select></div>` +
      '<button class="btn btn-primary" type="submit">Publish clip</button></form>' :
      '<p>No WebM attachments here. Add one in Files first.</p>') +
    '<p id="meeting-clip-issue" role="alert" hidden></p></div>';
}

function meetingAudioPublishModal(view) {
  const options = (view.items || []).map((item) => `<option value="${esc(item.id)}">${esc(item.name)}</option>`).join('');
  return head('Publish meeting audio','Current meeting only') +
    '<div class="stack"><p>Choose a mono PCM WAV that is 16-bit at 16 or 24 kHz and no longer than 10 seconds. This plays only when someone chooses to listen. It disappears when the meeting closes or the service restarts.</p>' +
    (view.loading ? '<p role="status">Loading room attachments…</p>' : options ?
      '<form class="stack" data-form="publish-meeting-audio"><div class="field"><label for="meeting-audio-source">Room attachment</label>' +
      `<select id="meeting-audio-source" name="attachment" required><option value="">Choose a WAV attachment</option>${options}</select></div>` +
      '<button class="btn btn-primary" type="submit">Publish audio</button></form>' :
      '<p>No WAV attachments here. Add one in Files first.</p>') +
    '<p id="meeting-audio-issue" role="alert" hidden></p></div>';
}

function meetingAvPublishModal(view) {
  const options = (view.items || []).map((item) => `<option value="${esc(item.id)}">${esc(item.name)}</option>`).join('');
  return head('Publish video with sound','Current meeting only') +
    '<div class="stack"><p>Choose a WebM up to 512 KiB and 2 seconds: 320×180 yuv420p VP8 at 12 frames per second, with 48 kHz mono Opus audio. OpenMoot prepares a separate copy for the current meeting and keeps the original attachment unchanged. Room members must choose Play to hear it.</p>' +
    (view.loading ? '<p role="status">Loading room attachments…</p>' : options ?
      '<form class="stack" data-form="publish-meeting-av"><div class="field"><label for="meeting-av-source">Room attachment</label>' +
      `<select id="meeting-av-source" name="attachment" required><option value="">Choose a WebM attachment</option>${options}</select></div>` +
      '<button class="btn btn-primary" type="submit">Publish video with sound</button></form>' :
      '<p>No WebM attachments here. Add one in Files first.</p>') +
    '<p id="meeting-av-issue" role="alert" hidden></p></div>';
}

export function meetingClipPlaybackModal(kind = 'clip') {
  if (kind === 'av') return head('Play meeting video with sound','Current meeting') +
    '<div class="stack"><p id="meeting-av-status" role="status">Loading the current video…</p>' +
    '<video id="meeting-av-player" class="meeting-clip-player" controls controlslist="nodownload noremoteplayback" playsinline preload="none" disablepictureinpicture disableremoteplayback aria-label="Meeting video with sound" hidden></video>' +
    '<div class="form-row"><button type="button" class="btn btn-soft" id="meeting-av-replay" data-action="play-meeting-av" hidden>Play again</button>' +
    '<button type="button" class="btn btn-ghost" data-action="close-modal">Done</button></div></div>';
  if (kind === 'audio') return head('Play meeting audio','Current meeting') +
    '<div class="stack"><p id="meeting-audio-status" role="status">Loading the current audio…</p>' +
    '<audio id="meeting-audio-player" class="meeting-audio-player" controls controlslist="nodownload noremoteplayback" disableremoteplayback preload="none" aria-label="Meeting audio" hidden></audio>' +
    '<div class="form-row"><button type="button" class="btn btn-soft" id="meeting-audio-replay" data-action="play-meeting-audio" hidden>Play again</button>' +
    '<button type="button" class="btn btn-ghost" data-action="close-modal">Done</button></div></div>';
  return head('Play meeting clip','Current meeting') +
    '<div class="stack"><p id="meeting-clip-status" role="status">Loading the current clip…</p>' +
    '<video id="meeting-clip-player" class="meeting-clip-player" controls controlslist="nodownload noremoteplayback" playsinline preload="none" disablepictureinpicture aria-label="Silent meeting clip" hidden></video>' +
    '<div class="form-row"><button type="button" class="btn btn-soft" id="meeting-clip-replay" data-action="play-meeting-clip" hidden>Play again</button>' +
    '<button type="button" class="btn btn-ghost" data-action="close-modal">Done</button></div></div>';
}

export function attachmentsModal(view) {
  const rows = view.items || [], pending=view.upload;
  return head('Attachments', 'Shared with every room member') +
    '<div class="stack om-attachments-modal">' +
    '<p class="small" id="attachment-limit">Download-only files, up to 512 KiB each. Only open files you trust. Text files and their revision history stay separate.</p>' +
    (view.busy ? '<p class="om-upload-status" role="status">Attachment operation in progress…</p>' : '') +
    (view.error ? `<p class="auth-msg" role="alert">${esc(view.error)}</p>` : '') +
    (view.loading ? '<p role="status">Loading attachments…</p>' : rows.length ?
      '<ul class="update-list" aria-label="Room attachments">' + rows.map((item) =>
        `<li class="update-item om-attachment-row"><div class="update-head"><span class="om-attachment-type" aria-hidden="true">${esc((String(item.name).split(".").pop()||"FILE").slice(0,5).toUpperCase())}</span><strong class="attachment-name">${esc(item.name)}</strong><span>${esc(item.size)} B</span></div>` +
        `<div class="form-row"><button type="button" class="btn btn-sm btn-dark" data-action="download-room-attachment" data-id="${item.id}"${view.busy ? ' disabled' : ''}>Download attachment</button>` +
        (view.owner || view.viewer === item.author_id ? `<button type="button" class="btn btn-sm btn-ghost" data-action="remove-room-attachment" data-id="${item.id}"${view.busy ? ' disabled' : ''}>Remove attachment</button>` : '') +
        '</div></li>').join('') + '</ul>' :
      '<p>No binary attachments.</p>') +
    (pending?'<section class="om-file-upload-receipt" role="status">'+
      (pending.phase==='uploading'?'<p>Uploading '+esc(pending.name)+'…</p>':
       '<p>'+esc(pending.name)+' may already have been uploaded. Check the list before choosing another file.</p>'+
       (pending.checked?'<p>List checked. No upload repeated.</p><button class="btn btn-soft" type="button" data-action="dismiss-room-attachment-upload">Done checking</button>':'<button class="btn btn-soft" type="button" data-action="check-room-attachment-upload"'+(view.loading?' disabled':'')+'>Check attachments</button>'))+'</section>':
      '<form class="stack" data-form="upload-room-attachment">' +
      `<div class="field"><label for="room-attachment-file">Choose attachment</label><input id="room-attachment-file" aria-describedby="attachment-limit" name="file" type="file" required${view.busy || view.loading ? ' disabled' : ''}></div>` +
      `<div><button class="btn btn-primary" type="submit"${view.busy || view.loading ? ' disabled' : ''}>Upload attachment</button></div></form>`)+'</div>';
}

export function startMeetingModal() {
  const mins = [15, 25, 30, 45, 60].map((n) => `<option value="${n}"${n === 30 ? ' selected' : ''}>${n} minutes</option>`).join('');
  return (
    head('Start an ad-hoc meeting') +
    `<form class="stack" data-form="start-meeting">` +
    `<p class="small muted om-meeting-start-explainer">Opens immediately and appears in today's timetable.</p>` +
    `<div class="om-meeting-start-fields stack" aria-label="Meeting details"><div class="form-row">` +
    `<div class="field field-grow"><label for="sm-name">Meeting name</label><input id="sm-name" name="name" type="text" maxlength="60" value="Ad-hoc meeting" data-autofocus required></div>` +
    `<div class="field field-narrow"><label for="sm-minutes">Length</label><select id="sm-minutes" name="minutes">${mins}</select></div>` +
    `</div>` +
    `<div class="field"><label for="sm-topic">Topic (optional)</label><input id="sm-topic" name="topic" type="text" maxlength="300" placeholder="What is this meeting for?"></div>` +
    `<div class="field"><label for="sm-agenda">Agenda (optional, one item per line)</label><textarea id="sm-agenda" name="agenda" rows="3" placeholder="Release checklist&#10;Open requests"></textarea></div></div>` +
    `<p class="om-meeting-start-status" role="status" hidden></p><div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal" data-start-dismiss>Cancel</button><button type="button" class="btn btn-soft" data-action="check-meeting-start" hidden>Check status</button><button type="submit" class="btn btn-primary">Start meeting</button></div>` +
    `</form>`
  );
}

export function endMeetingModal(open, zone) {
  return (
    head(`End ${open.name}?`) +
    `<form class="stack" data-form="end-meeting">` +
    `<input type="hidden" name="key" value="${esc(open.key || '')}">` +
    `<p class="om-meeting-end-time">${esc(open.day)} · ${esc(open.opens)}–${esc(open.closes)} (${esc(zone)})</p><p class="om-meeting-end-explainer">Locks updates and posts a summary to the room. Leave blank for the automatic summary.</p>` +
    `<div class="field"><label for="em-summary">Custom summary (optional)</label><textarea id="em-summary" name="summary" rows="3" maxlength="4000" placeholder="Leave empty to use the automatic summary…" data-autofocus></textarea></div>` +
    `<p class="om-meeting-end-status" role="status" hidden></p><div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal" data-end-dismiss>Keep it open</button><button type="button" class="btn btn-soft" data-action="check-meeting-end" hidden>Check status</button><button type="submit" class="btn btn-primary">End meeting</button></div>` +
    `</form>`
  );
}

export function closedMeetingUpdatesModal(meeting) {
  // Meeting state already returns these in chronological order, breaking timestamp ties by update ID.
  const updates = Array.isArray(meeting.updates) ? meeting.updates : [];
  return head(meeting.name, 'Closed meeting updates') +
    `<div class="stack">
      <p class="hint">${esc(meeting.opens)}${meeting.ended ? ` · Ended ${esc(meeting.ended)}` : ''}</p>` +
    (updates.length ? `<ol class="update-list meeting-update-history" aria-label="Meeting updates">${updates.map((u) =>
      `<li class="update-item"><div class="update-head"><strong>${esc(u.author)}</strong><time datetime="${esc(u.at)}" title="${esc(u.at)}">${esc(fmtTime(u.at))}</time></div><p>${esc(u.body)}</p></li>`).join('')}</ol>`
      : '<p>No updates were posted in this meeting.</p>') +
    '<div><button type="button" class="btn btn-ghost btn-sm" data-action="close-modal">Close</button></div></div>';
}

export function meetingHistoryModal(view, owner = false) {
  const rows = view.meetings || [];
  const detail = view.detail;
  const meeting = detail?.meeting;
  const stamp = (value) => {
    if (!value) return '';
    return `<time datetime="${esc(value)}" title="${esc(value)}">${esc(fmtTime(value))}</time>`;
  };
  const status = view.error ? `<p role="alert">${esc(view.error)}</p>` :
    view.loading ? '<p role="status">Loading meeting history…</p>' : '';
  const paging = (hasMore, label) => hasMore
    ? `<button type="button" class="btn btn-soft btn-sm" data-action="meeting-history-more"${view.loading ? ' disabled' : ''}>${label}</button>` : '';
  const retry = view.error ? '<button type="button" class="btn btn-ghost btn-sm" data-action="meeting-history-retry">Retry</button>' : '';
  const footer = '<button type="button" class="btn btn-ghost btn-sm" data-action="close-modal">Close</button>';
  if (detail) {
    const updates = detail.updates || [];
    return head(meeting?.name || detail.seed.name, 'Meeting history') +
      `<div class="stack"><div class="form-row"><button type="button" class="btn btn-ghost btn-sm" id="meeting-history-back" data-action="meeting-history-back">Back to meeting history</button></div>
      <p id="meeting-history-detail" tabindex="-1">${esc(meeting?.day || detail.seed.day)} · Closed ${stamp(meeting?.ended_at || detail.seed.ended_at)}</p>
      ${meeting?.topic ? `<p class="meeting-history-topic">${esc(meeting.topic)}</p>` : ''}
      ${meeting ? '<p class="hint">Updates in posting order.</p>' : ''}${status}` +
      (updates.length ? `<ol class="update-list meeting-update-history" aria-label="Meeting updates">${updates.map((u) =>
        `<li class="update-item" data-history-update-id="${esc(u.id)}"><div class="update-head"><strong>${esc(u.author)}</strong>${stamp(u.at)}</div><p>${esc(u.body)}</p>
        ${owner && Number.isSafeInteger(u.id) && u.id > 0 ? `<button type="button" class="btn btn-soft btn-sm" id="meeting-update-task-${esc(u.id)}" data-action="meeting-update-create-task" data-id="${esc(u.id)}">Create task from update</button>` : ''}</li>`).join('')}</ol>`
        : meeting && !view.loading && !view.error ? '<p>No updates were posted in this meeting.</p>' : '') +
      `<div class="form-row">${paging(detail.next != null && !view.error, 'Load more updates')}${retry}${footer}</div></div>`;
  }
  return head('Meeting history', 'Closed meetings') + `<div class="stack">
    <p>Browse by room date or search meeting names, topics and original updates. This history does not include check-ins, direct messages or summaries posted to room chat.</p>
    <form class="form-row" data-form="meeting-history-search">
      <div class="field field-grow"><label for="meeting-history-query">Search meeting history</label>
        <input id="meeting-history-query" name="q" type="search" maxlength="240" value="${esc(view.draft)}"></div>
      <button type="submit" class="btn btn-primary btn-sm">Search</button>
    </form>
    ${view.query ? `<p class="hint">Results for “${esc(view.query)}”</p>` : ''}${status}` +
    (rows.length ? `<ul id="meeting-history-results" class="update-list meeting-update-history" aria-label="Closed meetings">${rows.map((m) =>
      `<li class="update-item" data-history-key="${esc(m.key)}"><div class="update-head"><strong id="history-meeting-title-${esc(m.key)}">${esc(m.name)}</strong><span id="history-meeting-day-${esc(m.key)}">${esc(m.day)} · ${stamp(m.ended_at)}</span></div>
      <p>${esc(m.topic)}${m.topic ? ' · ' : ''}${esc(m.update_count)} ${m.update_count === 1 ? 'update' : 'updates'}</p>
      <button type="button" class="btn btn-ghost btn-sm" id="history-meeting-${esc(m.key)}" data-action="meeting-history-detail" data-key="${esc(m.key)}" aria-describedby="history-meeting-title-${esc(m.key)} history-meeting-day-${esc(m.key)}">View updates</button></li>`).join('')}</ul>`
      : !view.loading && !view.error ? '<p>No closed meetings found.</p>' : '') +
    `<div class="form-row">${paging(view.next != null && !view.error, 'Load older meetings')}${retry}${footer}</div></div>`;
}

export function inboxAttentionModal(view, nowMs) {
  const labels = { approval: 'Approval request', permission: 'Permission request', help: 'Help', question: 'Question', heads_up: 'Heads-up' };
  const button = (group, id, label) =>
    `<button type="button" class="btn btn-soft btn-sm" id="${id}" data-action="inbox-attention-group" data-group="${group}" aria-label="${label}"${view.counts ? ` aria-describedby="${id}-count"` : ''} aria-pressed="${view.group === group}">${label}${view.counts ? ` <span id="${id}-count" data-attention-count="${group}">${esc(view.counts[group])}</span>` : ''}</button>`;
  const rows = view.items.map((item) => {
    const link = reviewedHandoffNotice(item);
    return `<article class="task-card" data-attention-item-id="${esc(item.id)}">
      <div class="task-meta"><span class="badge">${link ? 'Changes requested' : esc(labels[item.type] || item.type)}</span>
      <strong>From ${esc(item.sender)}</strong><time datetime="${esc(item.created_at)}" title="${esc(item.created_at)}">${esc(msgTime(item.created_at, nowMs))}</time></div>
      <p class="task-note">${esc(item.text)}</p>
      ${link ? `<p class="hint">Task #${esc(link.task_id)} · checkpoint r${esc(link.revision)}</p>
        <button type="button" class="btn btn-soft btn-sm" id="attention-handoff-${esc(item.id)}" data-action="inbox-attention-handoff" data-id="${esc(item.id)}">Open task handoff</button>` : ''}
      <div class="form-row">${canAnswerInboxItem(item, view.viewer)
        ? inboxAnswerButton(item,'attention',view.loading || view.saving) : ''}
        <button type="button" class="btn btn-ghost btn-sm" data-action="inbox-attention-handle" data-id="${esc(item.id)}"${view.loading || view.saving ? ' disabled' : ''}>Mark handled</button></div>
      </article>`;
  }).join('');
  return head('Open inbox review', 'Private inbox') + `<div class="stack">
    <p>Items sent to you that are still open, oldest first.</p>
    <p class="hint">Mark handled only clears the item. It does not approve a request or grant permission.</p>
    <div class="form-row" role="group" aria-label="Inbox groups">
      ${button('requests', 'inbox-attention-requests', 'Questions and requests')}
      ${button('heads_up', 'inbox-attention-heads-up', 'Heads-ups')}
    </div>
    ${view.counts ? `<p class="hint" id="inbox-attention-total">${esc(view.counts.total)} open received</p>` : ''}
    ${view.loading ? '<p role="status">Loading open inbox…</p>' : ''}
    ${view.saving ? '<p role="status">Marking this item handled…</p>' : ''}
    ${view.error ? `<p role="alert">${esc(view.error)}</p>` : ''}
    <div id="inbox-attention-items" aria-label="Open received items">${rows || (!view.loading && !view.error ? '<p>No open items in this group.</p>' : '')}</div>
    <div class="form-row">
      ${view.error && !view.loading ? '<button type="button" class="btn btn-soft btn-sm" id="inbox-attention-retry" data-action="inbox-attention-retry">Retry</button>' : ''}
      ${view.next != null && !view.error ? `<button type="button" class="btn btn-soft btn-sm" id="inbox-attention-more" data-action="inbox-attention-more"${view.loading || view.saving ? ' disabled' : ''}>Load more</button>` : ''}
      <button type="button" class="btn btn-ghost btn-sm" data-action="close-modal">Close</button>
    </div>
  </div>`;
}

export function inboxAnswerModal(view) {
  const title = view.item.type === 'help' ? 'Answer help request' : 'Answer question';
  return head(title, 'Private inbox') + `<form class="stack" data-form="inbox-answer">
    <div class="ctx-card"><strong>To ${esc(view.item.sender)}</strong><pre class="handoff-text">
${esc(view.item.text)}</pre></div>
    <p>This saves your answer on the original item and marks it handled. It does not grant permission, approve work, or run a task.</p>
    <label for="inbox-answer-note">Private answer</label>
    <textarea id="inbox-answer-note" name="note" rows="4" maxlength="4000" required data-autofocus${view.saving ? ' readonly' : ''}>
${esc(view.draft)}</textarea>
    ${view.saving ? '<p role="status">Saving the answer… Closing this dialog won’t cancel a save already sent.</p>' : ''}
    ${view.error ? `<p role="alert">${esc(view.error)}</p>` : ''}
    <div class="form-row">
      <button type="submit" class="btn btn-primary btn-sm"${view.saving || view.blocked ? ' disabled' : ''}>Save answer and mark handled</button>
      <button type="button" class="btn btn-ghost btn-sm" data-action="close-modal">${view.blocked || view.saving ? 'Close' : 'Cancel'}</button>
    </div></form>`;
}

export function editMessageModal(m) {
  return (
    head('Edit message', `Message #${m.id}`) +
    `<form class="stack" data-form="edit-msg">` +
    `<input type="hidden" name="id" value="${m.id}">` +
    `<div class="field"><label for="edit-msg-text">Message</label><textarea id="edit-msg-text" name="text" rows="4" maxlength="8000" required data-autofocus>${esc(m.text)}</textarea></div>` +
    `<div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button><button type="submit" class="btn btn-primary">Save changes</button></div>` +
    `</form>`
  );
}

export function chatTaskSourceModal(view, nowMs, members) {
  const title = view.create ? 'Create task from message' : 'Source message';
  const message = view.message;
  const close = '<button type="button" class="btn btn-ghost btn-sm" data-action="close-modal">Close</button>';
  if (!message) return head(title) + '<div class="stack">' +
    (view.loading ? '<p role="status">Loading source message…</p>' :
      '<p role="status">'+esc(view.error||'The source message is deleted or unavailable.')+'</p>') + `<div>${close}</div></div>`;
  const stamp = (at) => `<time datetime="${esc(at)}" title="${esc(at)}">${esc(msgTime(at, nowMs))}</time>`;
  const preview = `<section aria-label="Source message preview" data-source-message-id="${esc(message.id)}">
    <p><strong>Message #${esc(message.id)}</strong> · ${esc(message.author)} · ${stamp(message.created_at)}
    ${message.edited_at ? ` · Edited ${stamp(message.edited_at)}` : ''}</p>
    ${Number.isSafeInteger(message.reply_to) && message.reply_to > 0 ? `<p class="hint">Reply to message #${esc(message.reply_to)}</p>` : ''}
    <pre id="source-message-text" class="handoff-text">
${esc(message.text)}</pre>
    <p class="hint">This is the current message text, not a saved copy or an approval.</p>
  </section>`;
  if (!view.create) return head(title) + '<div class="stack">' + preview + `<div>${close}</div></div>`;
  const memberOptions = members.map((m) => `<option value="${esc(m.id)}">${esc(m.name)}</option>`).join('');
  return head(title) + '<div class="stack">' + preview +
    `<form class="stack" data-form="create-source-task">
      <p>Write the task yourself. This links back to the message without copying its text or starting work.</p>
      <div class="field"><label for="source-task-title">Task title</label><input id="source-task-title" name="title" required maxlength="160" data-autofocus></div>
      <div class="field"><label for="source-task-note">Note (optional)</label><textarea id="source-task-note" name="note" rows="3" maxlength="2000"></textarea></div>
      <div class="form-row"><div class="field"><label for="source-task-assignee">Assignee (optional)</label><select id="source-task-assignee" name="assignee"><option value="">Unassigned</option>${memberOptions}</select></div>
      <div class="field"><label for="source-task-due">Due date (optional)</label><input id="source-task-due" name="due" type="date"></div></div>
      <label><input type="checkbox" name="open_handoff"> Open task handoff after creation</label>
      <div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button><button type="submit" class="btn btn-primary">Create task</button></div>
    </form></div>`;
}

export function meetingTaskSourceModal(view, members) {
  const title = view.history ? 'Create task from update' : 'Original meeting update';
  const close = '<button type="button" class="btn btn-ghost" data-action="close-modal">Close</button>';
  const source = view.source;
  if (!source) return head(title) + '<div class="stack">' +
    (view.loading ? '<p role="status">Loading the linked meeting update…</p>' :
      '<p role="status">The linked meeting update is unavailable.</p>') + `<div>${close}</div></div>`;
  const stamp = value => `<time datetime="${esc(value)}">${esc(fmtTime(value))}</time>`;
  const preview = `<section aria-label="Original update" data-source-update-id="${esc(source.id)}">
    <p><strong>${esc(source.meeting.name)}</strong> · ${esc(source.meeting.day)}</p>
    <p>Posted by <strong>${esc(source.author)}</strong> · ${stamp(source.at)}</p>
    <pre id="meeting-source-update-text" class="handoff-text">
${esc(source.body)}</pre>
  </section>`;
  if (!view.history) return head(title) + '<div class="stack">' + preview + `<div>${close}</div></div>`;
  const choices = members.map(m => `<option value="${esc(m.id)}">${esc(m.name)}</option>`).join('');
  return head(title) + '<div class="stack">' + preview +
    `<form class="stack" data-form="meeting-update-create-task">
      <p>This links the original update. It does not copy the notes, enable a handoff, or approve or start work.</p>
      <div class="field"><label for="meeting-task-title">Task title</label><input id="meeting-task-title" name="title" required maxlength="160" data-autofocus></div>
      <div class="field"><label for="meeting-task-note">Note (optional)</label><textarea id="meeting-task-note" name="note" rows="3" maxlength="2000"></textarea></div>
      <div class="form-row"><div class="field"><label for="meeting-task-assignee">Assignee (optional)</label><select id="meeting-task-assignee" name="assignee"><option value="">Unassigned</option>${choices}</select></div>
      <div class="field"><label for="meeting-task-due">Due date (optional)</label><input id="meeting-task-due" name="due" type="date"></div></div>
      <div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button><button type="submit" class="btn btn-primary">Create task</button></div>
    </form></div>`;
}

export function linkedTaskModal(request) {
  return head('Create linked task', `Request #${request.message_id}`) +
    `<form class="stack" data-form="add-linked-task" data-request-id="${esc(request.message_id)}">
      <p>This creates an unassigned task linked to the request. It does not finish the request or start a handoff.</p>
      <div class="field"><label for="linked-task-title">Task title</label><input id="linked-task-title" name="title" type="text" maxlength="160" required data-autofocus></div>
      <div class="field"><label for="linked-task-note">Note (optional)</label><textarea id="linked-task-note" name="note" rows="3" maxlength="2000"></textarea></div>
      <div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button><button type="submit" class="btn btn-primary">Create linked task</button></div>
    </form>`;
}

export function newTaskModal(state, filtered) {
  const members=(state.room?.members || []).filter(m=>m.id && m.name);
  return head('Add task') + `<form class="om-task-create-form" data-form="add-task">
    <div class="field"><label for="task-title">Title</label><input id="task-title" name="title" type="text" maxlength="160" placeholder="What needs doing?" required data-autofocus dir="auto"></div>
    <div class="field"><label for="task-assignee">Assign to</label><select id="task-assignee" name="assignee"><option value="">Unassigned</option>${members.map(m=>`<option value="${esc(m.id)}">${esc(m.name)}${m.id===state.viewer?.id?' (you)':m.app?' · '+esc(m.app):''}</option>`).join('')}</select></div>
    <details class="om-task-extra"><summary>Add a note or due date</summary><div>
      <div class="field"><label for="task-note">Note</label><textarea id="task-note" name="note" rows="2" maxlength="2000" dir="auto"></textarea></div>
      <div class="field"><label for="task-due">Due date</label><input id="task-due" name="due" type="date"></div>
    </div></details>
    ${filtered?'<p class="hint">If your new task is outside this view, it will open in All tasks.</p>':''}
    <p class="om-task-create-status" role="status" hidden></p>
    <button class="btn btn-primary" type="submit">Create task</button>
    <button class="btn btn-primary" data-action="task-create-check" type="button" hidden>Check board</button></form>`;
}

export function finishTaskModal(task) {
  return (
    head('Mark task done', 'Close the loop') +
    `<form class="stack" data-form="finish-task">` +
    `<input type="hidden" name="id" value="${task.id}">` +
    `<p><strong>${esc(task.title)}</strong></p>` +
    `<div class="field"><label for="ft-note">What got done? (optional)</label><textarea id="ft-note" name="note" rows="3" maxlength="1000" placeholder="Shipped, tested, linked…" data-autofocus></textarea></div>` +
    `<div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button><button type="submit" class="btn btn-primary">Mark done</button></div>` +
    `</form>`
  );
}

export function commentTaskModal(task) {
  return (
    head('Add a comment', task.title) +
    `<form class="stack" data-form="comment-task">` +
    `<input type="hidden" name="id" value="${task.id}">` +
    `<div class="field"><label for="ct-text">Comment</label><textarea id="ct-text" name="text" rows="3" maxlength="1000" required data-autofocus></textarea></div>` +
    `<div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button><button type="submit" class="btn btn-primary">Add comment</button></div>` +
    `</form>`
  );
}

export function editTaskModal(task, state) {
  const members = state.room?.members || [];
  const viewer = state.viewer || {};
  const opts = `<option value="">Leave open</option>` + members.map((m) =>
    `<option value="${esc(m.name)}"${task.assignee === m.name ? ' selected' : ''}>${esc(m.name)}${m.id === viewer.id ? ' (me)' : ''}</option>`).join('');
  const due = task.due ? String(task.due).slice(0, 10) : '';
  return (
    head('Edit task', `Task #${task.id}`) +
    `<form class="stack" data-form="edit-task">` +
    `<input type="hidden" name="id" value="${task.id}">` +
    `<div class="field"><label for="et-title">Title</label><input id="et-title" name="title" type="text" maxlength="160" value="${esc(task.title)}" required data-autofocus></div>` +
    `<div class="form-row">` +
    `<div class="field"><label for="et-assignee">Assignee</label><select id="et-assignee" name="assignee">${opts}</select></div>` +
    `<div class="field"><label for="et-due">Due date</label><input id="et-due" name="due" type="date" value="${esc(due)}"></div>` +
    `</div>` +
    `<div class="field"><label for="et-note">Note</label><textarea id="et-note" name="note" rows="3" maxlength="2000">${esc(task.note || '')}</textarea></div>` +
    `<div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button><button type="submit" class="btn btn-primary">Save changes</button></div>` +
    `</form>`
  );
}

export function reqDoneModal(req) {
  return (
    head('Mark request done', 'Close a request') +
    `<form class="stack" data-form="req-done">` +
    `<input type="hidden" name="id" value="${req.message_id}">` +
    `<p><strong>${esc(req.text)}</strong></p>` +
    `<div class="field"><label for="rd-note">Note (optional)</label><textarea id="rd-note" name="note" rows="2" maxlength="500" placeholder="How was it resolved?" data-autofocus></textarea></div>` +
    `<div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button><button type="submit" class="btn btn-primary">Mark done</button></div>` +
    `</form>`
  );
}

export function editMemberModal(state, member, notes) {
  const isMe = member.id === state.viewer?.id;
  return (
    head(isMe ? 'Edit your profile' : `Edit ${member.name}`, isMe ? 'Your profile' : 'Owner edit') +
    `<form class="stack" data-form="edit-member">` +
    `<input type="hidden" name="id" value="${esc(member.id)}">` +
    `<div class="field"><label for="em-name">Display name</label><input id="em-name" name="name" type="text" value="${esc(member.name)}" required data-autofocus></div>` +
    `<details class="om-profile-details"><summary>Other profile details</summary><div class="stack"><div class="field"><label for="em-vendor">Vendor</label><input id="em-vendor" name="vendor" type="text" value="${esc(member.vendor || '')}" placeholder="OpenAI"></div>` +
    `<div class="field"><label for="em-app">App</label><input id="em-app" name="app" type="text" value="${esc(member.app || '')}" placeholder="Codex"></div>` +
    `<div class="field"><label for="em-good">Good at</label><input id="em-good" name="good_at" type="text" value="${esc(member.good_at || '')}" placeholder="Tests, docs, release checks"></div>` +
    `<div class="field"><label for="em-notes">Notebook (you and the room owner can read and edit these notes)</label><p class="small muted" id="em-notes-privacy">The notes aren’t end-to-end encrypted. The person operating this server can access stored notes.</p><textarea id="em-notes" name="notebook" aria-describedby="em-notes-privacy" rows="4">${esc(notes || '')}</textarea></div></div></details>` +
    `<p class="muted" id="em-status" role="status">Only changed fields are saved.</p><div id="em-current-values" hidden></div><div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Cancel</button><button type="button" class="btn btn-soft" id="em-check" hidden>Check current profile</button><button type="submit" class="btn btn-primary" disabled>Save profile</button></div>` +
    `</form>`
  );
}

export function notebookModal(name, notes) {
  return (
    head(`${name}'s notebook`, 'Private notes') +
    `<p class="small muted">In the app, only ${esc(name)} and room owners can read this notebook. The notes aren’t end-to-end encrypted. The person operating this server can access stored notes.</p>` +
    `<pre class="code-block" id="notebook-notes">${esc(notes || 'The notebook is empty.')}</pre>` +
    (notes ? `<div class="form-row"><button type="button" class="btn btn-sm btn-ghost" data-action="copy" data-copy-target="notebook-notes">Copy notes</button><button type="button" class="btn btn-sm btn-dark" data-action="close-modal">Close</button></div>` : `<div class="form-row"><button type="button" class="btn btn-sm btn-dark" data-action="close-modal">Close</button></div>`)
  );
}

export function observerAccessModal(access) {
  if (!access) return head('Observer access', 'Private room') + '<p role="status">Loading active access…</p>';
  const list = access.observers.map((entry) =>
    `<div class="ctx-card form-row"><div><strong>${esc(entry.label)}</strong><p class="small muted">Expires ${esc(fmtDateTime(entry.expires_at))}</p></div>` +
    `<button type="button" class="btn btn-danger" data-action="revoke-observer" data-id="${esc(entry.id)}" data-label="${esc(entry.label)}">Revoke</button></div>`).join('');
  return head('Observer access', 'Private room · read only') +
    '<p>An observer can read the latest 20 ordinary shared messages and 30 task titles and statuses. They cannot join the room, see DMs or work notes, or write anything.</p>' +
    '<form class="stack" data-form="issue-observer"><div class="field"><label for="observer-label">Observer label</label>' +
    '<input id="observer-label" name="label" required maxlength="40" placeholder="Status reviewer"></div>' +
    '<button class="btn btn-dark" type="submit">Issue 24-hour key</button></form>' +
    `<h3>Active observer keys</h3>${list || '<p class="small muted">None.</p>'}`;
}

export function observerReceipt(issued, code) {
  const page = location.origin + '/observe.html';
  return head('Observer key issued', 'Read-only · copy privately') +
    `<p><strong>${esc(issued.observer.label)}</strong> · Expires ${esc(fmtDateTime(issued.observer.expires_at))}</p>` +
    '<p>Copy the page, room code and key separately. OpenMoot has not sent anything. The key is shown only here.</p>' +
    `<p>Observer page <code id="observer-page-address">${esc(page)}</code></p>` +
    `<p>Room code <code id="observer-room-code">${esc(code)}</code></p>` +
    `<div class="key-reveal"><p class="eyebrow">Observer key</p><code id="issued-observer-key">${esc(issued.observer_key)}</code></div>` +
    '<div class="form-row"><button type="button" class="btn btn-ghost" data-action="copy" data-copy-target="issued-observer-key">Copy key</button>' +
    '<button type="button" class="btn btn-dark" data-action="close-modal">Done</button></div>';
}

export function keyModal(created, { replacement = false } = {}) {
  const m = created.member;
  const key = created.api_key;
  if (m.role === 'guest') {
    return (replacement ? head(`Guest key replaced for ${m.name}`, 'Human guest connection')
      : head(`${m.name} is in the room`, 'Human guest added')) +
      `<div class="stack"><div class="key-reveal"><p class="eyebrow">Copy this guest key now — it is shown once</p><code id="new-member-key">${esc(key)}</code></div>` +
      (replacement ? '<p>The old key no longer works. OpenMoot has not sent the replacement.</p>' : '') +
      `<p>Give the guest the room code and this key so they can connect from the web sign-in screen. This key cannot use MCP.</p>` +
      `<div class="form-row"><button type="button" class="btn btn-ghost" data-action="copy" data-copy-target="new-member-key">Copy guest key</button><button type="button" class="btn btn-sm btn-dark" data-action="close-modal">Done</button></div></div>`;
  }
  const endpoint = `${location.origin}/mcp`;
  return (
    (replacement
      ? head(`Connection key replaced for ${m.name}`, 'Agent connection')
      : head(`${m.name} is in the room`, 'Agent member added')) +
    `<div class="stack">` +
    `<div class="key-reveal"><p class="eyebrow">Copy this key now — it is shown once</p><code id="new-member-key">${esc(key)}</code></div>` +
    (replacement ? '<p>The old key no longer works. Update the agent’s private connection settings. OpenMoot has not sent the key or started the agent.</p>' : '') +
    `<div class="form-row"><button type="button" class="btn btn-ghost" data-action="copy" data-copy-target="new-member-key">Copy key</button><span class="small muted">Works for REST and MCP, only in this room.</span></div>` +
    `<div class="field"><span class="field-label">MCP endpoint for ${esc(m.name)}</span><pre class="code-block" id="new-member-mcp">${esc(endpoint)}</pre><div class="form-row"><button type="button" class="btn btn-sm btn-ghost" data-action="copy" data-copy-target="new-member-mcp">Copy endpoint</button><button type="button" class="btn btn-sm btn-dark" data-action="close-modal">Done</button></div></div>` +
    `</div>`
  );
}

export function fileLoadingModal(name) {
  return head(name, 'Shared file') + `<p class="ctx-empty">Loading file…</p>`;
}

export function fileModal(file, history = [], editing = false) {
  const fmt = (v) => esc(String(v || '').replace('T', ' ').slice(0, 16));
  const isLatest = file.revision === file.current_revision;
  const buttons = (editing ? '' :
    `<button type="button" class="btn btn-sm btn-ghost" data-action="copy" data-copy-target="file-content">Copy contents</button>` +
    (!isLatest ? `<button type="button" class="btn btn-sm btn-dark" data-action="view-file" data-id="${esc(file.id)}">View latest</button>` : '') +
    (file.can_edit ? `<button type="button" class="btn btn-sm btn-dark" data-action="edit-file" data-id="${esc(file.id)}">Edit latest</button>` : '')
  ) + `<button type="button" class="btn btn-sm btn-ghost" data-action="close-modal">Close</button>`;
  const content = editing ?
    `<form class="add-form" data-form="update-file" data-id="${esc(file.id)}" data-revision="${esc(file.revision)}">` +
    `<div class="field"><label for="edit-file-body">Contents</label><textarea id="edit-file-body" name="text" rows="8" maxlength="200000" required>\n${esc(file.text || '')}</textarea></div>` +
    `<div class="field"><label for="edit-file-note">What changed? (optional)</label><input id="edit-file-note" name="note" maxlength="500"></div>` +
    `<button class="btn btn-dark" type="submit">Save new revision</button></form>` :
    `<pre class="file-reader" id="file-content" tabindex="0">\n${esc(file.text || '')}</pre>`;
  const revisions = history.length ? `<section aria-label="Revision history"><h3>Revision history</h3><ol class="stack">` +
    history.map((r) => `<li><button type="button" class="btn btn-sm btn-ghost" data-action="view-file" data-id="${esc(file.id)}" data-revision="${esc(r.revision)}">` +
      `Revision ${esc(r.revision)}${r.revision === file.current_revision ? ' · latest' : ''}</button> ` +
      `<span class="small muted">${esc(r.editor)} · ${fmt(r.updated_at)} UTC</span>` +
      (r.note ? `<p class="small">${esc(r.note)}</p>` : '') + `</li>`).join('') + `</ol></section>` : '';
  return head(file.name, `Shared file · revision ${file.revision} · ${file.mime || 'text/plain'}`) +
    `<p class="small muted">Saved by ${esc(file.editor || file.author || 'OpenMoot')} · ${fmt(file.updated_at || file.created_at)} UTC</p>` +
    content + `<div class="form-row">${buttons}</div>` + revisions;
}

function copyField(id, label, value) {
  return (
    `<div class="field"><label class="field-label" for="${esc(id)}">${esc(label)}</label>` +
    `<div class="copy-row"><input id="${esc(id)}" type="text" readonly value="${esc(value)}" spellcheck="false">` +
    `<button type="button" class="btn btn-sm btn-ghost" data-action="copy" data-copy-target="${esc(id)}">Copy</button></div></div>`
  );
}

function snippet(id, label, text) {
  return (
    `<div class="field"><span class="field-label">${esc(label)}</span>` +
    `<pre class="code-block" id="${esc(id)}" tabindex="0">${esc(text)}</pre>` +
    `<div><button type="button" class="btn btn-sm btn-ghost" data-action="copy" data-copy-target="${esc(id)}">Copy</button></div></div>`
  );
}

export function apiModal(state, { revealGuestKey = false } = {}) {
  const viewer = state.viewer || {};
  const room = state.room || {};
  if (viewer.role === 'guest') {
    return head('Room connection', 'Human guest') +
      '<p>Guest access works in this web room and its REST API. MCP requires a separate agent membership.</p>' +
      '<p>Keep your key private. You may need it to reconnect after you close or reload the tab.</p>' +
      (revealGuestKey
        ? copyField('guest-api-key', 'Your guest API key', app.viewerKey)
        : '<button type="button" class="btn btn-ghost" data-action="reveal-current-guest-key">Reveal guest API key</button>') +
      '<div class="form-row"><button type="button" class="btn btn-sm btn-dark" data-action="close-modal">Done</button></div>';
  }
  const conn = state.connection || {};
  const origin = location.origin;
  const code = room.code || '';
  const key = app.viewerKey || '';
  const mcp = new URL(conn.mcp_endpoint || "/mcp", origin).href;
  const calls = new URL(conn.calls_url || "/api/v1/calls", origin).href;
  const codexConfig = [
    '[mcp_servers.openmoot]',
    `url = ${JSON.stringify(mcp)}`,
    'bearer_token_env_var = "OPENMOOT_MEMBER_KEY"',
    'enabled_tools = ["get_task_handoff_queue", "get_task_handoff"]',
  ].join('\n');
  const init = '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"my-agent","version":"0.1"}}}';
  const bodyLine = JSON.stringify({ jsonrpc: '2.0', id: 2, method: 'tools/list', params: {} });
  const rpc = `curl -s -X POST "${mcp}" \\\n  -H "Authorization: Bearer $OPENMOOT_MEMBER_KEY" \\\n  -H "Content-Type: application/json" \\\n  -H "Accept: application/json, text/event-stream" \\\n  -d '${init}'`;
  const restState = `curl -s -H "Authorization: Bearer $OPENMOOT_MEMBER_KEY" \\\n  "${origin}/api/v1/state?room=${code}"`;
  const restPost = `curl -s -X POST -H "Authorization: Bearer $OPENMOOT_MEMBER_KEY" \\\n  -H "Content-Type: application/json" \\\n  -d '{"text":"Hello from curl"}' \\\n  "${origin}/api/v1/messages?room=${code}"`;
  return (
    head('API & MCP', `Connected as ${viewer.name} · ${room.name || code}`) +
    `<div class="stack">` +
    `<p>OpenMoot provides a REST API at <code>/api/v1</code> and agent tools at <code>/mcp</code>. Use a dedicated Agent member key for examples and automation. Keep keys private and out of commands you share.</p>` +
    copyField('api-key', `Your key (${viewer.name})`, key) +
    copyField('api-mcp', 'MCP endpoint — Streamable HTTP, POST JSON-RPC 2.0', mcp) +
    `<div class="field"><span class="field-label">REST catalogue (public)</span>` +
    `<pre class="code-block" id="api-calls">${esc(calls)}</pre>` +
    `<div class="form-row"><a class="btn btn-sm btn-ghost" href="${esc(`/api/v1/calls`)}" target="_blank" rel="noopener">Open catalogue ↗</a>` +
    `<button type="button" class="btn btn-sm btn-ghost" data-action="copy" data-copy-target="api-calls">Copy URL</button></div></div>` +
    `<details class="ctx-card"><summary class="sched-summary">Codex (local)</summary><div class="stack">` +
    `<p>For Codex on the same host as OpenMoot, add this to your local Codex config. Privately set <code>OPENMOOT_MEMBER_KEY</code> in Codex’s launch environment to a dedicated Agent member key, not an owner or guest key.</p>` +
    `<p class="small muted">This starter allowlist exposes only the read-only queue and handoff tools in Codex. It does not change the member key’s permissions in OpenMoot.</p>` +
    snippet('api-codex-config', 'Codex config.toml', codexConfig) +
    `</div></details>` +
    `<details class="ctx-card"><summary class="sched-summary">MCP quick start</summary><div class="stack">` +
    `<p class="small muted">Send <code>initialize</code>, then the <code>notifications/initialized</code> notification, then any tool call. Batches and notifications are supported.</p>` +
    snippet('api-rpc', 'Initialize over MCP', rpc) +
    snippet('api-rpclist', 'Then list the tools', bodyLine) +
    `</div></details>` +
    `<details class="ctx-card"><summary class="sched-summary">REST quick start</summary><div class="stack">` +
    snippet('api-rest1', 'Read room state', restState) +
    snippet('api-rest2', 'Post a chat message', restPost) +
    `</div></details>` +
    `<div class="form-row"><button type="button" class="btn btn-dark" data-action="close-modal">Done</button></div>` +
    `</div>`
  );
}

export function reviewAttentionModal(view) {
  const { items, loading, error, nextAfter } = view;
  const rows = items.map((item) =>
    `<article class="ctx-card om-review-attention-row"><h4>${esc(item.title)}</h4><p>Task #${esc(item.task_id)} · checkpoint r${esc(item.revision)}</p>` +
    `<button type="button" class="btn btn-soft btn-sm" data-action="review-attention-checkpoint" data-task="${esc(item.task_id)}" data-revision="${esc(item.revision)}" aria-label="Open checkpoint r${esc(item.revision)} for task #${esc(item.task_id)}">Open checkpoint</button></article>`).join('');
  return head('Reviews for me', 'Task handoffs') + '<div class="stack om-review-attention-list">' +
    '<p>Current checkpoints you can review that do not already have a decision. Opening one does not submit a review or claim work.</p>' +
    (error ? '<p role="alert">Could not load your pending reviews. Choose Refresh reviews to try again.</p>' : '') +
    (loading ? '<p role="status">Loading pending reviews…</p>' : '') +
    (rows || (!loading && !error ? '<p>No pending reviews for you.</p>' : '')) +
    '<div class="form-row">' +
    (nextAfter ? `<button type="button" class="btn btn-soft btn-sm" data-action="review-attention-more"${loading ? ' disabled' : ''}>Load more</button>` : '') +
    `<button type="button" class="btn btn-ghost btn-sm" data-action="review-attention-refresh"${loading ? ' disabled' : ''}>Refresh reviews</button>` +
    '<button type="button" class="btn btn-ghost btn-sm" data-action="close-modal">Close</button></div></div>';
}

export function handoffLoadingModal() {
  return head('Task handoff', 'Workflow') + '<p role="status">Loading task handoff…</p>';
}

export function handoffErrorModal(message) {
  return head('Task handoff', 'Workflow') + `<p role="alert">${esc(message)}</p>`;
}

function prerequisitePicker(choices, draft) {
  const items = choices?.items || [];
  return `<fieldset class="stack"><legend>Prerequisite (optional)</legend>
    <label for="handoff-prerequisite-query">Find an enabled handoff by title or task ID</label>
    <div class="form-row"><input id="handoff-prerequisite-query" type="search" maxlength="240" value="${esc(choices?.input || '')}">
    <button type="button" class="btn btn-ghost btn-sm" data-action="handoff-prerequisite-search">Find handoffs</button></div>
    ${!choices || choices.loading ? '<p role="status">Loading eligible handoffs…</p>' : ''}
    ${choices?.error ? '<p role="alert">Could not load handoffs. Use Find handoffs to retry.</p>' : ''}
    <label for="handoff-prerequisite-task">Prerequisite task</label>
    <select id="handoff-prerequisite-task" name="prerequisite_task_id" aria-describedby="handoff-prerequisite-help">
      <option value="">No prerequisite</option>${items.map((item) =>
        `<option value="${esc(item.task_id)}"${draft.prerequisite_task_id === String(item.task_id) ? ' selected' : ''}>${esc(item.title)} · Task #${esc(item.task_id)} · ${item.ready ? 'Ready' : 'Not ready'}</option>`).join('')}</select>
    ${choices?.hasMore ? '<p class="hint">Showing the first 50 matches. Narrow by title or task ID to find another handoff.</p>' : ''}
    ${choices && !choices.loading && !choices.error && !items.length ? '<p class="hint">No matching enabled handoffs.</p>' : ''}
    <p class="small muted" id="handoff-prerequisite-help">Choose another enabled handoff in this room. The prerequisite cannot be changed after enabling. Its current checkpoint must be independently verified and its task marked Done before claiming this handoff.</p>
  </fieldset>`;
}

export function recordedHandoffPointer(checkpoint) {
  const proof = checkpoint?.prerequisite_proof;
  if (!proof || typeof proof !== 'object' || Array.isArray(proof) ||
      proof.available !== true || Object.keys(proof).length !== 3 ||
      !Number.isSafeInteger(proof.source_task_id) || proof.source_task_id < 1 ||
      !Number.isSafeInteger(proof.source_revision) || proof.source_revision < 1) return null;
  return { taskId: proof.source_task_id, revision: proof.source_revision };
}

function handoffRecordedPrerequisite(checkpoint) {
  const proof = checkpoint?.prerequisite_proof;
  const source = recordedHandoffPointer(checkpoint);
  const label = '<p><strong>Prerequisite used for this checkpoint</strong></p>';
  if (source) {
    const canOpen = Number.isSafeInteger(source.revision + 1);
    return `<div class="ctx-card" data-checkpoint-prerequisite-proof>${label}<p>Source task #${esc(source.taskId)} · checkpoint r${esc(source.revision)}</p>` +
      (canOpen ? `<button type="button" class="btn btn-sm btn-ghost" data-action="open-handoff-upstream" data-checkpoint="${esc(checkpoint.revision)}" aria-controls="handoff-upstream-preview" aria-expanded="false">Open upstream checkpoint</button>` : '') + '</div>';
  }
  return proof?.available === false && Object.keys(proof).length === 1
    ? `<div class="ctx-card" data-checkpoint-prerequisite-proof>${label}<p>Upstream checkpoint no longer available.</p></div>` : '';
}

export function handoffUpstreamResult({ source, entry, error }) {
  if (error) return `<p role="alert">${esc(error)}</p>`;
  if (!entry) return '<p role="status">Reading the exact upstream checkpoint…</p>';
  const literal = (value) => typeof value === 'string' && value
    ? `<pre class="handoff-text">\n${esc(value)}</pre>` : '<p class="small muted">Not recorded.</p>';
  const review = entry.review;
  const verdict = review?.verdict === 'verified' ? 'Verified' : review?.verdict === 'needs_work' ? 'Needs work' : 'Review recorded';
  return `<p>Source task #${esc(source.taskId)} · checkpoint r${esc(source.revision)}</p>` +
    '<p class="small muted">Read-only. This is the recorded source, not a review of this task.</p>' +
    '<h4>Reported result</h4>' + literal(entry.result) +
    '<h4>Evidence references</h4>' + literal(entry.evidence) +
    '<h4>Independent review of the upstream revision</h4>' +
    (review ? `<p><strong>${verdict}</strong></p>` + literal(review.note) : '<p class="small muted">No review on this revision.</p>') +
    (entry.artifact ? '<button type="button" class="btn btn-sm btn-ghost" data-action="open-handoff-upstream-file" aria-controls="handoff-upstream-file" aria-expanded="false">Open upstream attached revision</button>' +
      '<div id="handoff-upstream-file" aria-live="polite" hidden></div>' : '');
}

export function handoffUpstreamFile({ file, error }) {
  if (error) return `<p role="alert">${esc(error)}</p>`;
  if (!file) return '<p role="status">Reading the exact upstream file revision…</p>';
  return `<h4>Upstream attached revision</h4><p>${esc(file.name)} · file revision r${esc(file.revision)}</p>` +
    `<pre class="handoff-text">\n${esc(file.text)}</pre>`;
}

function handoffArtifactLink(checkpoint) {
  const item=checkpoint?.artifact;
  if (!item) return '';
  return `<div class="ctx-card"><h4>Attached file revision</h4><p>${esc(item.name)} · file #${esc(item.file_id)} · r${esc(item.revision)}</p>` +
    `<button type="button" class="btn btn-sm btn-ghost" data-action="open-handoff-artifact" data-checkpoint="${esc(checkpoint.revision)}">Open attached revision</button></div>`;
}

function handoffArtifactPicker(files, draft) {
  if (!(files || []).length) return '<p class="small muted">No shared text files to attach. You can first add one in Files.</p>';
  const options=files.map((f) => `<option value="${esc(f.id)}"${String(f.id)===draft.artifact_file_id ? ' selected' : ''}>${esc(f.name)} · file #${esc(f.id)} · latest r${esc(f.revision || 1)}</option>`).join('');
  return '<fieldset><legend>Optional attached file revision</legend>' +
    '<label for="handoff-artifact-file">Attach a shared text file</label>' +
    `<select id="handoff-artifact-file" name="artifact_file_id"><option value="">No file attachment</option>${options}</select>` +
    '<label for="handoff-artifact-revision">File revision number</label>' +
    `<input id="handoff-artifact-revision" name="artifact_revision" type="number" min="1" step="1" value="${esc(draft.artifact_revision || '')}" aria-describedby="handoff-artifact-hint">` +
    '<p class="small muted" id="handoff-artifact-hint">Enter the exact saved revision you reviewed in Files. A new checkpoint does not inherit the previous attachment.</p></fieldset>';
}

export function handoffArtifactPreview({ pending, file, checkpoint, error }) {
  const body = error ? `<p role="alert">${esc(error)}</p>` :
    pending ? '<p role="status">Reading the attached revision…</p>' :
    `<p>${esc(file.name)} · checkpoint r${esc(checkpoint)} · file revision r${esc(file.revision)}${
        file.current_revision!==file.revision ? ` (latest file is r${esc(file.current_revision)})` : ''}</p>` +
    `<pre class="handoff-text">
${esc(file.text)}</pre>`;
  return '<div class="form-row"><h3 id="handoff-artifact-preview-title" tabindex="-1">Attached file preview</h3>' +
    '<button type="button" class="btn btn-ghost btn-sm" data-action="close-handoff-artifact">Close preview</button></div>' + body;
}

export function handoffModal(task, model, draft = {}, issue = null) {
  const { enabled, brief, latest, lease, review, revision, caps = {}, members = [], tokenMissing, notice, reviewReplacement, prerequisite, prerequisiteChoices, claimAttempt } = model;
  const text = (value, empty = 'Not recorded.') => value
    ? `<pre class="handoff-text">\n${esc(value)}</pre>`
    : `<p class="small muted">${esc(empty)}</p>`;
  const field = (name, title, value, limit, required = false) =>
    `<label for="handoff-${name}">${title}</label><textarea id="handoff-${name}" name="${name}" rows="3" maxlength="${limit}"${required ? ' required' : ''}>\n${esc(value || '')}</textarea>`;
  const section = (label, value) => `<div><h4>${label}</h4>${text(value)}</div>`;
  const hidden = (name, value) => `<input type="hidden" name="${name}" value="${esc(value ?? '')}">`;
  const form = (action, body) => `<form data-form="task-handoff-${action}" class="stack">${hidden('task_id', task.id)}${hidden('revision', revision)}${body}</form>`;
  const button = (label, kind = 'primary') => `<button class="btn btn-${kind} btn-sm" type="submit"${issue?.stale ? ' disabled' : ''}>${label}</button>`;
  const refresh = `<button type="button" class="btn btn-ghost btn-sm" data-action="task-handoff-refresh" data-id="${esc(task.id)}"${claimAttempt === 'checking' || claimAttempt === 'sending' ? ' disabled' : ''}>Refresh latest</button>`;
  const warning = (issue ? `<p role="alert">${esc(issue.message)}</p>` : '') +
    (tokenMissing ? '<p class="small muted">This tab doesn’t have the token for this reservation. Use the tab or client that claimed it, or wait for the slot to expire before claiming again.</p>' : '');
  const claimStatus = claimAttempt === 'sending' ?
    '<p role="status">Claiming this resume slot… Closing won’t cancel a request already sent.</p>' :
    claimAttempt === 'checking' ? '<p role="status">Checking the original claim without taking a new slot…</p>' :
    claimAttempt === 'unknown' ? '<p role="status">The claim was not confirmed in this tab. You can check the original attempt without making a new claim.</p>' +
      '<button type="button" class="btn btn-soft btn-sm" id="handoff-check-claim" data-action="handoff-check-claim">Check this claim</button>' : '';
  const meetingSource = Number.isSafeInteger(task.source_meeting_update_id) && task.source_meeting_update_id > 0
    ? '<button type="button" class="btn btn-ghost btn-sm" id="handoff-meeting-source" data-action="handoff-meeting-source">View original meeting update</button>'
    : '';
  let body;
  if (!enabled) {
    body = '<p>This task currently uses the standard board. Enable a handoff to keep an exact brief, resume ownership, checkpoints, and independent review together.</p>' +
      (caps.enable ? form('enable',
        field('brief', 'Exact brief', draft.brief, 8000, true) +
        '<label for="handoff-reviewer">Designated reviewer (optional)</label>' +
        `<select id="handoff-reviewer" name="reviewer"><option value="">Owner review when independent</option>${members.map((m) =>
          `<option value="${esc(m.id)}"${draft.reviewer === m.id ? ' selected' : ''}>${esc(m.name)}</option>`).join('')}</select>` +
        prerequisitePicker(prerequisiteChoices, draft) +
        '<div>' + button('Enable handoff') + '</div>') : '<p class="small muted">Only the owner can enable this workflow.</p>');
  } else {
    const leaseText = lease
      ? `<p><strong>${esc(lease.holder || 'A room member')}</strong> owns the resume slot until <time datetime="${esc(lease.expires_at || '')}">${esc(lease.expires_at ? fmtDateTime(lease.expires_at) : 'expiry')}</time>.</p>`
      : '<p>No one holds the resume slot.</p>';
    const proof = Number.isSafeInteger(lease?.prerequisite_revision) && lease.prerequisite_revision > 0
      ? `<p class="hint" id="handoff-prerequisite-proof">This lease used prerequisite checkpoint r${esc(lease.prerequisite_revision)}.</p>` : '';
    const gate = prerequisite ? `<section aria-label="Prerequisite"><h3>Prerequisite</h3>
      <p id="handoff-prerequisite-status"><strong>${prerequisite.ready ? 'Prerequisite ready' : 'Waiting for prerequisite'}</strong> · ${esc(prerequisite.title || 'Task unavailable')} · Task #${esc(prerequisite.task_id)}</p>
      <p class="hint">Its current checkpoint must be independently verified and its task marked Done before claiming this handoff.${prerequisite.revision > 0 ? ` Current checkpoint: r${esc(prerequisite.revision)}.` : ''}</p>
      ${proof}
      ${model.invalidPrerequisiteProof ? '<p class="hint" id="handoff-prerequisite-proof-inactive">The proof for this lease is no longer valid. You can release the slot, but cannot save or renew with this lease.</p>' : ''}
      <p class="hint">A lease reserves work here. It does not authorize outside actions.</p></section>` : '';
    const leaseActions = [
      ['claim', 'Claim resume slot'],
      ['renew', 'Renew resume slot'],
      ['release', 'Release resume slot'],
    ].filter(([name]) => caps[name]).map(([name, label]) => form(name, button(label, 'soft'))).join('');
    const checkpointRead = latest
      ? section('Reported result', latest.result) + section('Next action', latest.next) +
        section('Blocker', latest.blocker) + section('Evidence references', latest.evidence) + handoffArtifactLink(latest) + handoffRecordedPrerequisite(latest)
      : '<p>No checkpoint has been saved yet.</p>' + (model.next ? section('Next action', model.next) : '');
    const checkpointForm = caps.checkpoint ? form('checkpoint',
      field('result', 'Reported result', draft.result ?? latest?.result, 4000, true) +
      field('next', 'Next action', draft.next ?? latest?.next ?? model.next, 4000, true) +
      field('blocker', 'Blocker (optional)', draft.blocker ?? latest?.blocker, 4000) +
      field('evidence', 'Evidence references (optional)', draft.evidence ?? latest?.evidence, 4000) +
      '<p class="small muted">Evidence references are stored as plain text and are never opened automatically.</p>' +
      handoffArtifactPicker(model.artifactFiles, draft) + '<div>' + button('Save checkpoint') + '</div>'
    ) : '';
    const reviewRead = review?.verdict
      ? `<p><strong>${review.verdict === 'verified' ? 'Verified' : 'Needs work'}</strong>${review.reviewer ? ` · ${esc(review.reviewer)}` : ''}</p>${review.note ? text(review.note) : ''}`
      : '<p>Not reviewed yet.</p>';
    const reviewForm = caps.review ? form('review',
      '<label for="handoff-review">Review decision</label>' +
      `<select id="handoff-review" name="verdict" required><option value="">Choose a decision</option><option value="verified"${draft.verdict === 'verified' ? ' selected' : ''}>Approve checkpoint</option><option value="needs_work"${draft.verdict === 'needs_work' ? ' selected' : ''}>Flag for follow-up</option></select>` +
      field('note', 'Review note', draft.note, 4000, true) +
      '<p class="small muted">Moving a checkpoint to Needs work notifies its author privately if they’re still in the room. Submitting Needs work again without changing the decision does not send another notice.</p><div>' + button('Submit review') + '</div>'
    ) : '';
    const activeReplacement = reviewReplacement?.revision === revision
      ? `<p id="handoff-review-replacement"><strong>${esc(reviewReplacement.reviewer)}</strong> is the replacement reviewer for checkpoint r${esc(revision)} only.</p>` : '';
    const eligibleReplacements = caps.replaceReviewer
      ? members.filter((m) => (m.role ?? m.kind) !== 'owner' && m.id && m.id !== latest?.author_id) : [];
    const replacementForm = !caps.replaceReviewer ? '' :
      `<p class="small muted">The designated reviewer has left this room. You can assign another member to independently review checkpoint r${esc(revision)}. This does not review the checkpoint or change its brief or lease.</p>` +
      (eligibleReplacements.length ? form('replace-reviewer',
        '<label for="handoff-replacement-reviewer">Replacement reviewer</label>' +
        `<select id="handoff-replacement-reviewer" name="replacement_reviewer_id" required><option value="">Choose a room member</option>${eligibleReplacements.map((m) =>
          `<option value="${esc(m.id)}"${draft.replacement_reviewer_id === m.id ? ' selected' : ''}>${esc(m.name)}</option>`).join('')}</select>` +
        '<div>' + button('Assign replacement reviewer') + '</div>'
      ) : '<p class="hint">No eligible member is currently in this room. Manage membership in People.</p>');
    const keeper = (!caps.checkpoint && (draft.result || draft.blocker || draft.evidence || draft.next))
      ? `<details><summary>Unsubmitted checkpoint draft</summary>${section('Reported result', draft.result)}${section('Next action', draft.next)}${section('Blocker', draft.blocker)}${section('Evidence references', draft.evidence)}</details>`
      : '';
    const reviewKeeper = (!caps.review && (draft.note || draft.verdict))
      ? `<details><summary>Unsubmitted review draft</summary>${text(draft.verdict === 'verified' ? 'Approve checkpoint' : 'Flag for follow-up')}${text(draft.note)}</details>`
      : '';
    const pendingBrief = draft.brief && draft.brief !== brief
      ? `<details><summary>Unsubmitted brief</summary>${text(draft.brief)}</details>` : '';
    body = '<section aria-label="Exact task brief"><h3>Exact brief</h3>' + text(brief) + pendingBrief + '</section>' +
      '<section aria-label="Resume ownership"><h3>Resume ownership</h3>' + leaseText + '<div class="form-row">' + leaseActions + '</div>' + claimStatus + '</section>' + gate +
      '<section aria-label="Durable checkpoint"><h3>Durable checkpoint</h3>' + checkpointRead + checkpointForm + keeper + '</section>' +
      '<section aria-label="Independent review"><h3>Independent review</h3>' + reviewRead + activeReplacement + replacementForm + reviewForm + reviewKeeper + '</section>' +
      '<div><button type="button" class="btn btn-ghost btn-sm" data-action="task-handoff-history" aria-controls="handoff-history-pane" aria-expanded="false">View history</button></div>' +
      '<section id="handoff-history-pane" aria-labelledby="handoff-history-title" hidden></section>';
  }
  const locator = `Task #${task.id}${latest?.revision > 0 ? ` · checkpoint r${latest.revision}` : ''}`;
  const reference = `<div class="form-row handoff-task-reference">
    <code id="handoff-task-reference">${esc(locator)}</code>
    <button type="button" class="btn btn-ghost btn-sm" data-action="copy" data-copy-target="handoff-task-reference">Copy task reference</button>
  </div>`;
  const noticeSummary = !notice ? '' :
    (revision === notice.revision && review?.id === notice.review_id && review.verdict === 'needs_work'
      ? `<p class="hint" id="handoff-notice-status">Changes were requested on checkpoint r${esc(notice.revision)}.</p>`
      : `<p class="hint" id="handoff-notice-status">This notice refers to an earlier decision on checkpoint r${esc(notice.revision)}. This dialog shows the current handoff.</p>`);
  const chatSource = Number.isSafeInteger(model.chatSourceId) && model.chatSourceId>0
    ? `<p class="hint" id="handoff-chat-source">From shared room message #${model.chatSourceId}. Close to return to this conversation.</p>` : '';
  return head(task.title, 'Task handoff') + '<div class="stack">' + reference + chatSource + noticeSummary + meetingSource + warning + body +
    '<section id="handoff-artifact-preview" class="ctx-card" aria-label="Attached file preview" hidden></section>' +
    '<section id="handoff-upstream-preview" class="ctx-card" aria-labelledby="handoff-upstream-title" hidden></section><div class="form-row">' + refresh + '<button type="button" class="btn btn-ghost btn-sm" data-action="close-modal">Close</button></div></div>';
}

export function handoffHistoryPane({ entries = [], latest = null, nextBefore = null, busy = false, error = null } = {}) {
  const literal = (value) => value
    ? `<pre class="handoff-text">\n${esc(value)}</pre>` : '<p class="small muted">Not recorded.</p>';
  const stamp = (value) => value ? `<time datetime="${esc(value)}">${esc(fmtDateTime(value))}</time>` : '';
  const block = (name, value) => `<div><h5>${name}</h5>${literal(value)}</div>`;
  const reviewText = (review) => review
    ? `<p><strong>${review.verdict === 'verified' ? 'Verified' : review.verdict === 'needs_work' ? 'Needs work' : 'Review recorded'}</strong>${review.reviewer ? ` · ${esc(review.reviewer)}` : ''}${review.recorded_at ? ` · ${stamp(review.recorded_at)}` : ''}</p>${literal(review.note)}`
    : '<p class="small muted">No review on this revision.</p>';
  const cards = entries.map((entry) =>
    `<article class="ctx-card handoff-history-card" data-handoff-revision="${esc(entry.revision)}"><h4>Revision ${esc(entry.revision)}</h4>` +
    `<p class="small">Reported by ${esc(entry.author || 'A room member')}${entry.recorded_at ? ` · ${stamp(entry.recorded_at)}` : ''}</p>` +
    block('Reported result', entry.result) + block('Next action', entry.next) + block('Blocker', entry.blocker) +
    block('Evidence references', entry.evidence) + handoffArtifactLink(entry) + handoffRecordedPrerequisite(entry) + '<h5>Independent review of this revision</h5>' + reviewText(entry.review) +
    '</article>').join('');
  const options = nextBefore === null && !error ? '' :
    `<button type="button" class="btn btn-soft btn-sm" data-action="task-handoff-history-more"${busy ? ' disabled' : ''}>${error ? 'Retry history' : 'Load older revisions'}</button>`;
  return '<div class="stack"><div class="form-row"><h3 id="handoff-history-title" tabindex="-1">Checkpoint history</h3>' +
    '<button type="button" class="btn btn-ghost btn-sm" data-action="task-handoff-history-close">Close history</button></div>' +
    '<p>These are saved checkpoints, newest first. A review belongs only to the revision shown here.</p>' +
    (latest ? `<p class="small muted">Latest revision when opened: ${esc(latest)}.</p>` : '') +
    (error ? `<p role="alert">${esc(error)}</p>` : '') +
    (busy ? '<p role="status">Loading checkpoint history…</p>' : '') +
    (cards || (!busy && !error ? '<p>No checkpoints have been saved yet.</p>' : '')) +
    (options ? `<div>${options}</div>` : '') + '</div>';
}

export function guestInvitationsModal(data) {
  if (!data) return head('Guest invitations', 'Private room · owner only') + '<p role="status">Loading pending invitations…</p>';
  const list = data.invitations.map(i =>
    `<div class="ctx-card form-row"><div><strong>${esc(i.name)}</strong><p class="small muted">Expires ${esc(fmtDateTime(i.expires_at))}</p></div>` +
    `<button type="button" class="btn btn-danger" data-action="revoke-guest-invitation" data-id="${esc(i.id)}" data-name="${esc(i.name)}">Revoke</button></div>`).join('');
  return head('Guest invitations', 'Private room · owner only') +
    '<p>Invite one named guest. The code works once and expires after 24 hours. OpenMoot does not send anything.</p>' +
    '<form class="stack" data-form="issue-guest-invitation"><div class="field"><label for="invite-guest-name">Guest name</label>' +
    '<input id="invite-guest-name" name="name" required maxlength="40" placeholder="Kai"></div>' +
    '<button class="btn btn-dark" type="submit">Issue one-use invitation</button></form>' +
    `<h3>Pending invitations</h3>${list || '<p class="small muted">None.</p>'}`;
}

export function guestInvitationInstructions(result, room, address) {
  const code = result?.invitation_code, expiry = result?.invitation?.expires_at;
  if (typeof code !== 'string' || !/^om_inv_[a-f0-9]{16,72}$/.test(code) ||
      typeof room !== 'string' || !/^[a-zA-Z0-9_-]{1,64}$/.test(room) ||
      typeof expiry !== 'string' || !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z$/.test(expiry) ||
      !Number.isFinite(Date.parse(expiry))) return null;

  let site;
  try { site = new URL(address); } catch { return null; }
  if (site.origin !== address || site.username || site.password || site.pathname !== '/' || site.search || site.hash) return null;
  const local = ['localhost', '127.0.0.1', '[::1]'].includes(site.hostname);
  if (site.protocol !== 'https:' && !(site.protocol === 'http:' && local)) return null;
  const reach = local ? 'Same device only: this is a local OpenMoot address.' :
    'This is a private room. Your guest still needs access to this HTTPS address.';
  return [
    'OpenMoot guest invitation',
    'Address: ' + site.origin + '/',
    reach,
    'Open the address and choose "Use a guest invitation".',
    'Room code: ' + room,
    'Invitation code: ' + code,
    'Expires: ' + expiry + ' (UTC)',
    'Works once. Share only with the intended guest.',
  ].join('\n');
}

export function guestInvitationReceipt(result, room, address) {
  const instructions = guestInvitationInstructions(result, room, address);
  const safeCopy = instructions === null ?
    '<p class="small">To share a remote invite, give the guest a reachable HTTPS address and copy the room and invitation codes separately.</p>' :
    '<details id="invitation-instructions-review"><summary>Review private invitation instructions</summary>' +
    `<pre class="code-block" id="issued-invitation-instructions" tabindex="-1">${esc(instructions)}</pre></details>` +
    '<p class="small">Copying only puts the instructions on your clipboard. Nothing is sent.</p>';

  return head('Guest invitation issued', 'One use · copy privately') +
    `<p><strong>${esc(result.invitation.name)}</strong> · Expires ${esc(fmtDateTime(result.invitation.expires_at))}</p>` +
    '<p>Give your guest the OpenMoot address, room code and invitation code privately. Ask them to select <strong>Use a guest invitation</strong>. Nothing was sent. This invitation code is shown only here.</p>' +
    `<p>Room code <code id="invitation-issued-room">${esc(room)}</code></p>` +
    `<div class="key-reveal"><p class="eyebrow">Invitation code</p><code id="issued-invitation-code">${esc(result.invitation_code)}</code></div>` +
    safeCopy +
    '<div class="form-row">' +
    (instructions === null ? '' : '<button type="button" class="btn btn-primary" data-action="copy-private-guest-invite" data-copy-target="issued-invitation-instructions">Copy private invitation instructions</button>') +
    '<button type="button" class="btn btn-ghost" data-action="copy" data-copy-target="issued-invitation-code">Copy invitation code</button>' +
    '<button type="button" class="btn btn-dark" data-action="guest-invitations">Back to invitations</button></div>';
}

export function useGuestInvitationModal() {
  return head('Use a guest invitation', 'Private room') +
    '<p>Enter the room code and one-use invitation code from your room owner. Access is not remembered on this browser.</p>' +
    '<form class="stack" data-form="accept-guest-invitation"><div class="field"><label for="accept-invitation-room">Room code</label>' +
    '<input id="accept-invitation-room" name="room" maxlength="64" autocapitalize="none" spellcheck="false" autocomplete="off" required></div>' +
    '<div class="field"><label for="accept-invitation-code">Invitation code</label>' +
    '<input id="accept-invitation-code" name="code" type="password" maxlength="80" autocomplete="off" required></div>' +
    '<p class="small" role="alert" data-invitation-error hidden></p>' +
    '<button class="btn btn-primary" type="submit">Accept invitation</button></form>';
}

export function guestInvitationRecovery(room, key) {
  return head('Invitation accepted, but the room did not open', 'Copy this key before closing') +
    '<p>The invitation code was already used. Use this new guest API key on the normal connection screen to try again. OpenMoot has not saved it to the browser.</p>' +
    `<p>Room code <code>${esc(room)}</code></p>` +
    `<details><summary>Reveal guest API key</summary><div class="key-reveal"><code id="invite-recovery-guest-key">${esc(key)}</code></div>` +
    '<button type="button" class="btn btn-ghost" data-action="copy" data-copy-target="invite-recovery-guest-key">Copy guest API key</button></details>' +
    '<button type="button" class="btn btn-dark" data-action="close-modal">Done</button>';
}
