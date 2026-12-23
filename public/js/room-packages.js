// Deliberate room-wide package transfer. Original bytes are downloads only.
import { ApiError, app, openModal, toast } from './store.js';
import { esc } from './ui.js';
import { confirmModal } from './views-modals.js';

const FILE_MAX = 12 * 1024 * 1024;
const CHUNK_MAX = 512 * 1024;
const UPLOAD_ID = /^[0-9a-f]{32}$/;
const CONFIRM_MAX = 4096;
const CONFIRM_TIMEOUT_MS = 8000;
const canonicalName = name => name.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '');

function active(view) {
  return Boolean(view && app.modal?.roomPackages === view && app.tab === 'files' &&
    app.state?.room_packages_enabled === true && app.viewerKey === view.key &&
    app.state.room?.code === view.room && app.state.viewer?.id === view.viewer);
}

function newAttempt(size) {
  try {
    const bytes = globalThis.crypto.getRandomValues(new Uint8Array(16));
    return {attempt:Array.from(bytes,b => b.toString(16).padStart(2,'0')).join(''),size,attempted:false};
  } catch {
    return null;
  }
}

function ambiguous(error) {
  return !(error instanceof ApiError) || !error.status || error.status === 408 || error.status >= 500;
}

function transient(error, signal) {
  return signal.aborted || error instanceof TypeError || error?.name === 'AbortError' ||
    (error instanceof ApiError && (error.status === 408 || error.status === 429 || error.status >= 500));
}

function canWrite(view) { return view.role === 'owner' || view.role === 'agent'; }

function packageMeta(row) {
  return Number.isSafeInteger(row?.id) && row.id > 0 && Number.isSafeInteger(row.size) &&
    row.size > 0 && row.size <= FILE_MAX && typeof row.name === 'string' &&
    Array.from(row.name).length > 0 && Array.from(row.name).length <= 120 &&
    !/[\u0000-\u001f\u007f/\\]/u.test(row.name) &&
    (row.author_id === null || typeof row.author_id === 'string');
}

function uploadMeta(data, size, received, id) {
  const u = data?.upload;
  return u && typeof u.id === 'string' && UPLOAD_ID.test(u.id) && (id === undefined || u.id === id) &&
    u.size === size && u.received === received && u.chunk_max === CHUNK_MAX &&
    typeof u.expires_at === 'string' && Number.isFinite(Date.parse(u.expires_at)) ? u : null;
}

function expectedPackage(row, pending, author) {
  return packageMeta(row) && row.author_id === author && row.name === pending.name &&
    row.size === pending.size;
}

async function confirmationJSON(response, expectedStatus = 200) {
  const size = response.headers.get('content-length');
  if (response.status !== expectedStatus || (size !== null && (!/^\d{1,4}$/.test(size) || Number(size) > CONFIRM_MAX))) {
    void response.body?.cancel().catch(() => {});
    throw new Error('Unexpected package confirmation response.');
  }
  const reader = response.body?.getReader();
  if (!reader) throw new Error('Package confirmation has no response body.');
  const buffer = new Uint8Array(CONFIRM_MAX);
  let used = 0, done = false;
  try {
    for (;;) {
      const chunk = await reader.read();
      if (chunk.done) { done = true; break; }
      if (chunk.value.byteLength > CONFIRM_MAX - used) throw new Error('Package confirmation is too large.');
      buffer.set(chunk.value, used);
      used += chunk.value.byteLength;
    }
  } finally {
    if (!done) void reader.cancel().catch(() => {});
    reader.releaseLock();
  }
  try {
    return JSON.parse(new TextDecoder('utf-8', {fatal:true}).decode(buffer.subarray(0, used)));
  } catch {
    throw new Error('Malformed package confirmation response.');
  }
}

function rowLabel(size) {
  if (size >= 1024 * 1024) return (size / (1024 * 1024)).toFixed(1) + ' MiB';
  if (size >= 1024) return (size / 1024).toFixed(1) + ' KiB';
  return size + ' B';
}

function paint(view) {
  const items = view.items || [];
  const buttonsDisabled = view.busy || view.loading ? ' disabled' : '';
  const pending = view.confirmation;
  const reservation = view.reservation;
  const recoveryBusy = view.busy === 'reservation-check' || view.busy === 'reservation-cancel';
  const writesDisabled = pending || reservation ? ' disabled' : buttonsDisabled;
  const body = items.length ? '<ul class="update-list" aria-label="Room packages">' + items.map(row =>
    `<li class="update-item" data-package-id="${row.id}"><div class="update-head"><strong class="attachment-name">${esc(row.name)}</strong><span>${esc(rowLabel(row.size))}</span></div>` +
    (view.confirmed === row.id ? '<p role="status" tabindex="-1" data-autofocus>Save confirmed for this package.</p>' : '') +
    '<div class="form-row">' +
    `<button type="button" class="btn btn-dark btn-sm" data-action="download-room-package" data-id="${row.id}"${buttonsDisabled}>Download package</button>` +
    ((view.role === 'owner' || (view.role === 'agent' && row.author_id === view.viewer)) ?
      `<button type="button" class="btn btn-ghost btn-sm" data-action="remove-room-package" data-id="${row.id}"${writesDisabled}>Remove package</button>` : '') +
    '</div></li>').join('') + '</ul>' :
    '<p>No packages have been shared in this room.</p>';
  view.repainting = true;
  try {
    openModal(
    '<div class="modal-head"><div><p class="eyebrow">Shared in this room</p><h2>Larger packages</h2></div>' +
    '<button type="button" class="modal-close" data-action="close-modal" aria-label="Close dialog">×</button></div>' +
    '<div class="stack"><p>Use packages for runnable project files or deliverables up to 12 MiB. ' +
    'Files are never previewed or executed here. Download only files you trust.</p>' +
    (view.error ? `<p role="alert">${esc(view.error)}</p>` : '') +
    (view.notice ? `<p role="status">${esc(view.notice)}</p>` : '') +
    (pending ? '<section class="stack" aria-label="Package save confirmation">' +
      (view.busy === 'confirmation' ? '<p role="status" tabindex="-1" data-autofocus>Checking the earlier save…</p>' :
        (pending.attempted ?
          '<p role="status">The earlier save is still unresolved. The package may already exist.</p>' :
          '<p role="status">Save was not confirmed. Check this exact upload without sending the file again.</p>')) +
      '<p>Dismiss or close to forget this check; it does not undo or cancel the earlier save.</p>' +
      '<div class="form-row">' +
      (!pending.attempted ? `<button type="button" class="btn btn-primary" data-action="check-room-package-save" data-autofocus${buttonsDisabled}>Check save</button>` : '') +
      `<button type="button" class="btn btn-ghost" data-action="dismiss-room-package-save"${pending.attempted && !view.busy ? ' data-autofocus' : ''}${buttonsDisabled}>Dismiss confirmation</button></div></section>` : '') +
    (reservation ? '<section class="stack" aria-label="Package reservation recovery">' +
      (recoveryBusy ? '<p role="status" tabindex="-1" data-autofocus>' +
        (view.busy === 'reservation-check' ? 'Checking the earlier reservation…' : 'Cancelling the confirmed reservation…') + '</p>' :
        reservation.interrupted && reservation.id ? '<p role="status">The upload was interrupted before saving. Some bytes may still be staged. Cancel this exact upload without sending the file again.</p>' :
        reservation.id ? '<p role="status">This exact reservation was confirmed without any uploaded bytes. You can cancel it without sending the file.</p>' :
        reservation.attempted || reservation.notFound ? '<p role="status">The earlier reservation is still unresolved. It may already exist.</p>' :
        '<p role="status">The reservation was not confirmed. Check the exact attempt without sending the file again.</p>') +
      '<p>Dismiss or close to forget this check; it does not cancel the earlier reservation. Unfinished reservations expire.</p>' +
      '<div class="form-row">' +
      (!reservation.attempted ? `<button type="button" class="btn btn-primary" data-action="check-room-package-reservation" data-autofocus${buttonsDisabled}>Check reservation</button>` : '') +
      (reservation.id ? `<button type="button" class="btn btn-primary" data-action="cancel-room-package-reservation" data-autofocus${buttonsDisabled}>${reservation.interrupted ? 'Cancel interrupted upload' : 'Cancel reservation'}</button>` : '') +
      `<button type="button" class="btn btn-ghost" data-action="dismiss-room-package-reservation"${reservation.attempted && !reservation.id && !view.busy ? ' data-autofocus' : ''}${buttonsDisabled}>Dismiss reservation check</button></div></section>` : '') +
    (view.loading ? '<p role="status">Loading room packages…</p>' : body) +
    (canWrite(view) ? '<form class="stack" data-form="upload-room-package">' +
      `<div class="field"><label for="room-package-file">Choose package</label><input id="room-package-file" type="file" name="file" required${writesDisabled}></div>` +
      `<div><button type="submit" class="btn btn-primary"${writesDisabled}>Upload package</button></div></form>` : '') +
    (view.busy && view.busy !== 'confirmation' && !recoveryBusy ? '<p role="status" id="room-package-status">Starting transfer…</p>' +
      '<progress id="room-package-progress" aria-label="Package transfer progress"></progress>' : '') +
    '<div class="form-row"><button type="button" class="btn btn-ghost" data-action="close-modal">Done</button>' +
    (view.busy === 'upload' ? '<button type="button" class="btn btn-soft" id="room-package-cancel" data-action="cancel-room-package">Cancel upload</button>' : '') +
    '</div></div>', {wide:true, label:'Larger packages'});
  } finally {
    view.repainting = false;
  }
  app.modal.roomPackages = view;
  app.modal.returnFocus = () => document.getElementById('room-packages-open');
  app.modal.dispose = () => {
    view.controller?.abort();
    view.controller = null;
    view.upload = null;
    if (!view.repainting) {
      view.confirmation = null;
      view.reservation = null;
      view.opening = null;
    }
  };
}

function progress(view, value, max, status) {
  if (!active(view)) return;
  const bar = document.getElementById('room-package-progress');
  if (bar) { bar.max = max; bar.value = value; }
  const line = document.getElementById('room-package-status');
  if (line && line.textContent !== status) line.textContent = status;
}

async function request(view, path = '', opts = {}) {
  const qs = new URLSearchParams({room:view.room});
  if (opts.offset !== undefined) qs.set('offset',String(opts.offset));
  const headers = {Authorization:'Bearer ' + view.key};
  if (opts.json !== undefined) headers['Content-Type'] = 'application/json';
  if (opts.bytes) headers['Content-Type'] = 'application/octet-stream';
  const response = await fetch('/api/v1/packages' + path + '?' + qs, {
    method:opts.method || 'GET', headers, cache:'no-store', credentials:'same-origin', redirect:'error',
    signal:opts.signal, body:opts.bytes || (opts.json !== undefined ? JSON.stringify(opts.json) : undefined),
  });
  if (response.ok) return response;
  if (opts.readError === false) {
    void response.body?.cancel().catch(() => {});
    throw new ApiError('The package confirmation request did not complete.',response.status);
  }
  const failure = await response.json().catch(() => null);
  throw new ApiError(typeof failure?.error === 'string' ? failure.error : 'The package request did not complete.',response.status);
}

function errText(e) { return e?.message || 'The package operation did not complete.'; }

function failed(view,e,hooks,override) {
  if (!active(view)) return;
  if (e instanceof ApiError && e.status === 401 && !app.demo) { hooks.authLost(e); return; }
  view.error = override || errText(e);
  view.busy = false;
  paint(view);
}

async function load(view,hooks) {
  view.loading = true;
  paint(view);
  const controller = new AbortController();
  view.controller = controller;
  try {
    const data = await (await request(view,'',{signal:controller.signal})).json();
    if (!active(view) || view.controller !== controller) return;
    if (!Array.isArray(data?.packages) || data.packages.length > 6 || !data.packages.every(packageMeta)) {
      throw new Error('The server returned an unexpected package list.');
    }
    view.items = data.packages;
    view.error = '';
  } catch (e) {
    if (!active(view) || view.controller !== controller) return;
    if (e instanceof ApiError && e.status === 401 && !app.demo) { hooks.authLost(e); return; }
    view.error = errText(e);
  } finally {
    if (active(view) && view.controller === controller) {
      view.loading = false;
      paint(view);
    }
  }
}

export function show(hooks) {
  const {state, viewerKey, tab} = app;
  if (tab !== 'files' || !state?.room_packages_enabled || !state.room?.code ||
      !viewerKey || !state.viewer?.id) return;
  void load({room:state.room.code,key:viewerKey,viewer:state.viewer.id,role:state.viewer.role},hooks);
}

export async function upload(form,hooks) {
  const view = app.modal?.roomPackages;
  const file = form.elements.file?.files?.[0];
  if (!active(view) || view.busy || view.loading || view.confirmation || view.reservation || !canWrite(view)) return;
  if (!file || file.size < 1 || file.size > FILE_MAX) {
    failed(view,new Error('Choose a non-empty package no larger than 12 MiB.'),hooks);
    return;
  }
  view.busy = 'upload';
  view.error = '';
  view.notice = '';
  view.confirmed = null;
  paint(view);
  const controller = new AbortController();
  view.controller = controller;
  const signal = controller.signal;
  const inScope = () => active(view) && view.controller === controller;
  const current = () => inScope() && !signal.aborted;
  const attempt = newAttempt(file.size);
  view.opening = attempt;
  let reserveTimedOut = false;
  const reserveTimer = setTimeout(() => { reserveTimedOut = true; controller.abort(); }, CONFIRM_TIMEOUT_MS);
  let committing = null;
  try {
    const json = {name:file.name,size:file.size};
    if (attempt) json.attempt = attempt.attempt;
    const opening = await request(view,'/uploads',{method:'POST',json,signal});
    if (!inScope()) return;
    let receipt = uploadMeta(await confirmationJSON(opening,201),file.size,0);
    if (!inScope()) return;
    if (reserveTimedOut || !receipt) throw new Error('The server did not reserve this upload.');
    clearTimeout(reserveTimer);
    view.opening = null;
    const id = receipt.id;
    view.upload = id;
    const path = '/uploads/' + id;
    for (let n = 0; current() && n < file.size;) {
      const end = Math.min(file.size,n + CHUNK_MAX);
      progress(view,n,file.size,'Uploading package…');
      const response = await request(view,path + '/chunk',{method:'PUT',offset:n,bytes:file.slice(n,end),signal});
      receipt = uploadMeta(await response.json(),file.size,end,id);
      if (!current()) return;
      if (!receipt) throw new Error('The server did not acknowledge the expected bytes.');
      n = end;
    }
    if (!current()) return;
    committing = {id, name:canonicalName(file.name), size:file.size, attempted:false};
    document.getElementById('room-package-cancel')?.setAttribute('disabled','');
    progress(view,file.size,file.size,'Saving package…');
    const saved = await request(view,path + '/commit',{method:'POST',json:{},signal});
    const result = await saved.json();
    if (!current()) return;
    if (saved.status !== 201 || !expectedPackage(result?.package, committing, view.viewer)) {
      throw new Error('The server did not confirm the saved package.');
    }
    view.upload = null;
    view.busy = false;
    toast('Package uploaded.');
    void load(view,hooks);
  } catch (e) {
    if (!inScope() || (signal.aborted && !reserveTimedOut)) return;
    if (view.opening && ambiguous(e)) {
      view.reservation = view.opening;
      view.opening = null;
      view.busy = false;
      paint(view);
    } else if (committing && ambiguous(e)) {
      view.confirmation = committing;
      view.busy = false;
      paint(view);
    } else if (!committing && view.upload && ambiguous(e)) {
      // The reserve receipt already validated this ID. Never infer whether the failed chunk landed.
      view.reservation = {id:view.upload,attempted:true,interrupted:true};
      view.busy = false;
      paint(view);
    } else {
      view.opening = null;
      failed(view,e,hooks);
    }
  } finally {
    clearTimeout(reserveTimer);
  }
}

export async function checkSave(hooks) {
  const view = app.modal?.roomPackages;
  const pending = view?.confirmation;
  if (!active(view) || view.busy || view.loading || !canWrite(view) || !pending ||
      pending.attempted || !UPLOAD_ID.test(pending.id)) return;
  pending.attempted = true;
  view.busy = 'confirmation';
  view.error = '';
  paint(view);
  const controller = new AbortController();
  view.controller = controller;
  const activeCheck = () => active(view) && view.controller === controller && view.confirmation === pending;
  const timer = setTimeout(() => controller.abort(), CONFIRM_TIMEOUT_MS);
  try {
    const response = await request(view, '/uploads/' + pending.id + '/confirmation',
      {signal:controller.signal,readError:false});
    const data = await confirmationJSON(response);
    if (!activeCheck()) return;
    if (controller.signal.aborted || data?.upload_id !== pending.id ||
        !expectedPackage(data?.package,pending,view.viewer)) throw new Error('The saved package was not confirmed.');
    const row = data.package;
    view.items = [row, ...(view.items || []).filter(item => item.id !== row.id)].slice(0,6);
    view.confirmed = row.id;
    view.confirmation = null;
    view.busy = false;
    paint(view);
  } catch(e) {
    if (!activeCheck()) return;
    if (e instanceof ApiError && e.status === 401 && !app.demo) { hooks.authLost(e); return; }
    if (transient(e,controller.signal)) {
      // A subsequent click may try the read again; never retry it in the background.
      pending.attempted = false;
      view.error = 'The check was interrupted. You can choose Check save again without uploading.';
    }
    view.busy = false;
    paint(view);
  } finally {
    clearTimeout(timer);
  }
}

export function dismissSave() {
  const view = app.modal?.roomPackages;
  if (!active(view) || view.busy || !view.confirmation) return;
  view.confirmation = null;
  view.notice = 'Confirmation dismissed. The earlier save may still exist. Upload again only if you intend to add another package.';
  paint(view);
}

export async function checkReservation(hooks) {
  const view = app.modal?.roomPackages;
  const pending = view?.reservation;
  if (!active(view) || view.busy || view.loading || !canWrite(view) || !pending ||
      pending.attempted || !UPLOAD_ID.test(pending.attempt)) return;
  pending.attempted = true;
  await recoverReservation(view,pending,hooks,false);
}

export async function cancelReservation(hooks) {
  const view = app.modal?.roomPackages;
  const pending = view?.reservation;
  if (!active(view) || view.busy || view.loading || !canWrite(view) ||
      !pending?.id || !UPLOAD_ID.test(pending.id)) return;
  await recoverReservation(view,pending,hooks,true);
}

async function recoverReservation(view,pending,hooks,cancelling) {
  const id = pending.id;
  view.busy = cancelling ? 'reservation-cancel' : 'reservation-check';
  view.error = '';
  paint(view);
  const controller = new AbortController();
  view.controller = controller;
  const current = () => active(view) && view.controller === controller && view.reservation === pending;
  let authLost = false;
  const timer = setTimeout(() => controller.abort(), CONFIRM_TIMEOUT_MS);
  try {
    const path = cancelling ? '/uploads/' + id : '/uploads/by-attempt/' + pending.attempt;
    const data = await confirmationJSON(await request(view,path,{
      method:cancelling ? 'DELETE' : 'GET', signal:controller.signal, readError:false,
    }));
    if (!current()) return;
    if (controller.signal.aborted) throw new Error('The reservation request was interrupted.');
    if (cancelling) {
      if (data?.cancelled !== true) throw new Error('Cancellation was not confirmed.');
      view.reservation = null;
      view.notice = 'Reservation cancelled. No package was published.';
    } else {
      const upload = uploadMeta(data,pending.size,0);
      if (!upload || data.attempt !== pending.attempt) {
        throw new Error('The exact reservation was not confirmed.');
      }
      pending.id = upload.id;
    }
  } catch(e) {
    if (!current()) return;
    if (e instanceof ApiError && e.status === 401 && !app.demo) { authLost = true; hooks.authLost(e); return; }
    if (cancelling) {
      pending.id = null;
      view.error = 'Cancellation was not confirmed. The earlier reservation may still exist.';
    } else if (e instanceof ApiError && e.status === 404) {
      // The original POST may still be settling; no negative inference or automatic retry.
      pending.notFound = true;
      pending.attempted = false;
    } else if (transient(e,controller.signal)) {
      pending.attempted = false;
      view.error = 'The check was interrupted. You can choose Check reservation again without uploading.';
    }
  } finally {
    clearTimeout(timer);
    if (!authLost && active(view) && view.controller === controller) {
      view.busy = false;
      paint(view);
    }
  }
}

export function dismissReservation() {
  const view = app.modal?.roomPackages;
  if (!active(view) || view.busy || !view.reservation) return;
  view.reservation = null;
  view.error = '';
  view.notice = 'Reservation check dismissed. The earlier reservation may still exist until it expires.';
  paint(view);
}

export async function cancel(hooks) {
  const view = app.modal?.roomPackages;
  if (!active(view) || view.busy !== 'upload' || document.getElementById('room-package-cancel')?.disabled) return;
  const id = view.upload;
  view.controller?.abort();
  if (!id && view.opening) {
    view.reservation = view.opening;
    view.opening = null;
    view.busy = false;
    paint(view);
    return;
  }
  const controller = new AbortController();
  view.controller = controller;
  try {
    if (id) {
      const result = await (await request(view,'/uploads/' + id,{method:'DELETE',signal:controller.signal})).json();
      if (result?.cancelled !== true) throw new Error('The server did not confirm cancellation.');
    }
    if (!active(view) || view.controller !== controller) return;
    view.busy = false;
    view.upload = null;
    toast(id ? 'Upload cancelled.' : 'Upload stopped. No package was published.');
    void load(view,hooks);
  } catch(e) {
    if (!active(view) || view.controller !== controller) return;
    failed(view,e,hooks,'Cancellation was not confirmed. No partial package is visible; unfinished transfers expire.');
  }
}

export async function download(button,hooks) {
  const view = app.modal?.roomPackages;
  const row = view?.items?.find(item => item.id === Number(button.dataset.id));
  if (!active(view) || !row || view.busy) return;
  view.busy = 'download';
  view.error = '';
  paint(view);
  const controller = new AbortController();
  view.controller = controller;
  const signal = controller.signal;
  const current = () => active(view) && view.controller === controller && !signal.aborted;
  const all = new Uint8Array(row.size);
  try {
    for (let n = 0; current() && n < row.size;) {
      progress(view,n,row.size,'Downloading package…');
      const end = Math.min(row.size,n + CHUNK_MAX);
      const result = await request(view,'/' + row.id + '/download',{offset:n,signal});
      if (!current()) { void result.body?.cancel().catch(() => {}); return; }
      const raw = result.headers.get('content-length');
      if (result.headers.get('content-type') !== 'application/octet-stream' ||
          !/^attachment(?:;|$)/i.test(result.headers.get('content-disposition') || '') ||
          result.headers.get('x-content-type-options') !== 'nosniff' ||
          result.headers.get('x-openmoot-package-id') !== String(row.id) ||
          result.headers.get('x-openmoot-package-offset') !== String(n) ||
          result.headers.get('x-openmoot-package-size') !== String(row.size) ||
          (raw !== null && raw !== String(end - n))) {
        void result.body?.cancel().catch(() => {});
        throw new Error('The server did not return the expected download-only package chunk.');
      }
      const reader = result.body?.getReader();
      if (!reader) throw new Error('This browser cannot read the package.');
      let finished = false;
      try {
        while (current()) {
          const {done,value} = await reader.read();
          if (done) { finished = true; break; }
          if (n + value.length > end) throw new Error('The package chunk arrived at an unexpected size.');
          all.set(value,n);
          n += value.length;
        }
      } finally {
        if (!finished) void reader.cancel().catch(() => {});
        reader.releaseLock();
      }
      if (!current()) return;
      if (!finished || n !== end) throw new Error('The package download was incomplete.');
    }
    if (!current()) return;
    const url = URL.createObjectURL(new Blob([all],{type:'application/octet-stream'}));
    const link = document.createElement('a');
    link.href = url;
    link.download = row.name;
    document.body.appendChild(link);
    try { link.click(); }
    finally { link.remove(); setTimeout(() => URL.revokeObjectURL(url),1000); }
    view.busy = false;
    paint(view);
  } catch(e) {
    if (current()) failed(view,e,hooks);
  }
}

export function confirmRemove(button) {
  const view = app.modal?.roomPackages;
  const row = view?.items?.find(item => item.id === Number(button.dataset.id));
  if (!active(view) || view.busy || view.confirmation || view.reservation || !row ||
      (view.role !== 'owner' && (view.role !== 'agent' || row.author_id !== view.viewer))) return;
  openModal(confirmModal({title:'Remove package?',message:'Remove "' + row.name + '" for everyone in the room?',
    submitLabel:'Remove package',form:'confirm-remove-room-package'}),{label:'Remove package'});
  app.modal.roomPackages = view;
  app.modal.packageRemoval = row.id;
}

export async function remove(hooks) {
  const view = app.modal?.roomPackages;
  const id = app.modal?.packageRemoval;
  if (!active(view) || view.busy || view.confirmation || view.reservation || !Number.isSafeInteger(id)) return;
  view.busy = 'remove';
  try {
    const response = await request(view,'/' + id,{method:'DELETE'});
    const data = await response.json();
    if (!active(view) || app.modal.packageRemoval !== id) return;
    if (data?.deleted !== true) throw new Error('The server did not confirm removal.');
    toast('Package removed.');
    view.busy = false;
    void load(view,hooks);
  } catch(e) {
    if (active(view) && app.modal.packageRemoval === id) failed(view,e,hooks);
  }
}
