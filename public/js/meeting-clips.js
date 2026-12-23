// Explicit, short-lived playback of an authorized current meeting derivative.
import { app, api, ApiError, openModal, closeModal, toast } from './store.js';
import * as modals from './views-modals.js';

const MAX_ATTACHMENT_BYTES = 512 * 1024;
const profiles = {
  clip: {stateFlag:'clip_enabled', type:'video/webm', max:MAX_ATTACHMENT_BYTES, extension:/\.webm$/i,
    label:'meeting clip', publish:'Publish a meeting clip', path:'/display/clip',
    unsupported:'This attachment is not a supported short, silent VP8 WebM.', description:'Silent clip.',
    fallback:'Select Play on the video controls to start.'},
  audio: {stateFlag:'meeting_audio_enabled', type:'audio/webm', max:96 * 1024, extension:/\.wav$/i,
    label:'meeting audio', publish:'Publish meeting audio', path:'/audio',
    unsupported:'Use a mono PCM WAV, 16-bit at 16 or 24 kHz, no longer than 10 seconds.',
    description:'Meeting audio.', fallback:'Select Play on the audio controls to start.'},
  av: {stateFlag:'meeting_av_enabled', type:'video/webm', max:192 * 1024, extension:/\.webm$/i,
    label:'meeting video with sound', publish:'Publish video with sound', path:'/av',
    unsupported:'Choose a supported short WebM with VP8 video and mono Opus audio.',
    description:'Meeting video with sound.', fallback:'Select Play on the video controls to start with sound.',
    clear:'Clear video', finished:'Video finished.'},
};
const WEBM_MAGIC = [0x1a, 0x45, 0xdf, 0xa3];

function scope(kind = 'clip') {
  const profile = profiles[kind];
  const state = app.state, open = state?.today?.open;
  if (app.tab !== 'today' || !app.viewerKey || !state?.viewer?.id || !state.room?.code ||
      !profile || state.today?.[profile.stateFlag] !== true || open?.kind !== 'meeting' ||
      !/^[ar][1-9]\d*$/.test(open.key) ||
      !(Date.now() + app.clockOffset < Date.parse(open.closes_at))) return null;
  return { room: state.room.code, key: app.viewerKey, viewer: state.viewer.id, meeting: open.key, kind, profile,
    canWrite: state.viewer.role === 'owner' || open.display?.host_id === state.viewer.id, media: open[kind] };
}

function sameScope(expected, { write = false } = {}) {
  const s = scope(expected.kind);
  return s?.room === expected.room && s?.key === expected.key &&
    s?.viewer === expected.viewer && s?.meeting === expected.meeting && (!write || s.canWrite);
}

function descriptor(media, profile) {
  return typeof media?.generation === 'string' && /^[a-zA-Z0-9_-]{16,80}$/.test(media.generation) &&
    Number.isSafeInteger(media.attachment_id) && media.attachment_id > 0 &&
    Number.isSafeInteger(media.size) && media.size >= WEBM_MAGIC.length && media.size <= profile.max;
}

function path(s) {
  return '/meeting/' + encodeURIComponent(s.meeting) + s.profile.path;
}

function upperFirst(value) { return value[0].toUpperCase() + value.slice(1); }

function handleFailure(error, hooks, onOther) {
  if (error instanceof ApiError && error.status === 401 && !app.demo) hooks.authLost(error);
  else onOther(error);
}

export async function selectClip(hooks, kind = 'clip') {
  const s = scope(kind);
  if (!s?.canWrite) return;
  openModal(modals.meetingClipPublishModal({loading:true},kind), {label:s.profile.publish});
  const pending = app.modal;
  try {
    const data = await api('/attachments', s);
    if (app.modal !== pending || !sameScope(s,{write:true})) return;
    if (!Array.isArray(data?.attachments) || !data.attachments.every((item) =>
      Number.isSafeInteger(item?.id) && item.id > 0 && typeof item.name === 'string' &&
      Number.isSafeInteger(item.size) && item.size > 0 && item.size <= MAX_ATTACHMENT_BYTES)) {
      throw new Error('Unexpected attachment list.');
    }
    const items = data.attachments.filter((item) => s.profile.extension.test(item.name));
    openModal(modals.meetingClipPublishModal({items},kind), {label:s.profile.publish});
    app.modal.clipPublish = {scope:s, ids:new Set(items.map((item) => item.id))};
    document.getElementById('meeting-' + kind + '-source')?.focus({preventScroll:true});
  } catch (error) {
    if (app.modal !== pending || !sameScope(s,{write:true})) return;
    closeModal();
    handleFailure(error,hooks,() => toast(error.message || 'Could not list meeting attachments.', 'error'));
  }
}

export async function publishClip(form,hooks,kind = 'clip') {
  const dialog = app.modal, view = dialog?.clipPublish;
  const id = Number(form.elements.attachment.value);
  if (view?.scope.kind !== kind || view.busy || !view.ids.has(id) || !sameScope(view.scope,{write:true})) return;
  const submit = form.querySelector('button[type="submit"]');
  const issue = document.getElementById('meeting-' + kind + '-issue');
  view.busy = true; submit.disabled = true; issue.hidden = true;
  const current = () => app.modal === dialog && sameScope(view.scope,{write:true});
  try {
    const result = await api(path(view.scope), {...view.scope,method:'PUT',body:{attachment_id:id}});
    if (!current()) return;
    if (!descriptor(result?.[kind],view.scope.profile) || result[kind].attachment_id !== id) {
      throw new Error('The server did not confirm this publication.');
    }
    closeModal();
    await hooks.refresh();
    if (sameScope(view.scope)) { hooks.render(); toast(upperFirst(view.scope.profile.label) + ' published.'); }
  } catch (error) {
    if (!current()) return;
    handleFailure(error,hooks,() => {
      issue.textContent = error.status === 422 ? view.scope.profile.unsupported :
        (error.message || 'The media was not published.');
      issue.hidden = false;
    });
  } finally {
    view.busy = false;
    if (current()) submit.disabled = false;
  }
}

export function confirmClearClip(kind = 'clip') {
  const s = scope(kind);
  if (!s?.canWrite) return;
  const label = 'Clear ' + s.profile.label;
  openModal(modals.confirmModal({title:label + '?',
    message:'This removes the published copy and cancels any pending preparation of the same kind. The original attachment stays.',
    form:'confirm-clear-meeting-' + kind,submitLabel:s.profile.clear || ('Clear ' + kind)}), {label});
  app.modal.clipClear = {scope:s,busy:false};
}

export async function clearClip(hooks,kind = 'clip') {
  const dialog = app.modal, view = dialog?.clipClear;
  if (view?.scope.kind !== kind || view.busy || !sameScope(view.scope,{write:true})) return;
  view.busy = true;
  const current = () => app.modal === dialog && sameScope(view.scope,{write:true});
  try {
    const result = await api(path(view.scope), {...view.scope,method:'DELETE'});
    if (!current()) return;
    if (result?.[kind] !== null) throw new Error('The server did not confirm that the media was cleared.');
    closeModal(); await hooks.refresh();
    if (sameScope(view.scope)) { hooks.render(); toast(upperFirst(view.scope.profile.label) + ' cleared.'); }
  } catch (error) {
    if (current()) handleFailure(error,hooks,() => toast(error.message || 'Could not clear ' + view.scope.profile.label + '.', 'error'));
  } finally { view.busy = false; }
}

export function checkClipScope() {
  const playback = app.modal?.clipPlayback;
  if (playback && !playback.current()) {
    closeModal();
    toast('The ' + playback.label + ' is no longer available.');
  }
}

export async function playClip(hooks,kind = 'clip') {
  const s = scope(kind);
  if (!s || !descriptor(s.media,s.profile)) return;
  const {label,type,description,fallback} = s.profile;
  openModal(modals.meetingClipPlaybackModal(kind), {label:'Play ' + label});
  const dialog = app.modal;
  const current = () => app.modal === dialog && sameScope(s) && scope(kind)?.media?.generation === s.media.generation;
  const controller = new AbortController();
  const player = document.getElementById('meeting-' + kind + '-player');
  const status = document.getElementById('meeting-' + kind + '-status');
  const replay = document.getElementById('meeting-' + kind + '-replay');
  let blobUrl;
  function discard() {
    if (!blobUrl) return;
    player.pause();
    player.removeAttribute('src');
    player.load();
    URL.revokeObjectURL(blobUrl);
    blobUrl = undefined;
    player.hidden = true;
  }
  function closeWhenHidden() {
    if (document.hidden && app.modal === dialog) closeModal();
  }
  dialog.clipPlayback = {current,label};
  document.addEventListener('visibilitychange',closeWhenHidden);
  dialog.dispose = () => {
    document.removeEventListener('visibilitychange',closeWhenHidden);
    controller.abort();
    discard();
  };
  const qs = new URLSearchParams({room:s.room,generation:s.media.generation});
  try {
    const response = await fetch('/api/v1' + path(s) + '?' + qs, {
      headers:{Authorization:'Bearer ' + s.key},cache:'no-store',credentials:'same-origin',redirect:'error',
      signal:controller.signal,
    });
    if (!current()) { void response.body?.cancel().catch(() => {}); return; }
    if (response.status === 401) {
      void response.body?.cancel().catch(() => {});
      hooks.authLost(new ApiError('This room key was rejected.',401));
      return;
    }
    const length = response.headers.get('content-length');
    if (!response.ok || response.headers.get('content-type') !== type ||
        response.headers.get('x-content-type-options') !== 'nosniff' ||
        response.headers.get('x-openmoot-display-generation') !== s.media.generation ||
        (length != null && Number(length) !== s.media.size)) {
      void response.body?.cancel().catch(() => {});
      throw new Error('This ' + label + ' changed or is no longer available.');
    }
    const reader = response.body?.getReader();
    if (!reader) throw new Error('This browser could not read the ' + label + '.');
    const bytes = new Uint8Array(s.media.size);
    let used = 0, finished = false;
    try {
      while (current()) {
        const {done,value} = await reader.read();
        if (done) { finished = true; break; }
        if (used + value.length > bytes.length) throw new Error('The ' + label + ' arrived at an unexpected size.');
        bytes.set(value,used); used += value.length;
      }
    } finally {
      if (!finished) void reader.cancel().catch(() => {});
      reader.releaseLock();
    }
    if (!current()) return;
    if (!finished || used !== bytes.length || !WEBM_MAGIC.every((value,index) => value === bytes[index])) {
      throw new Error('The ' + label + ' was incomplete or not WebM.');
    }
    blobUrl = URL.createObjectURL(new Blob([bytes],{type}));
    player.addEventListener('ended', () => {
      if (!current()) { discard(); return; }
      const restoreReplay = document.activeElement === player;
      discard();
      status.textContent = s.profile.finished || (kind === 'audio' ? 'Audio finished.' : 'Clip finished.');
      replay.hidden = false;
      if (restoreReplay) replay.focus({preventScroll:true});
    }, {once:true});
    player.addEventListener('error',() => {
      if (!current() || !blobUrl) return;
      discard();
      status.textContent = 'This browser could not play the ' + label + '.';
    }, {once:true});
    player.src = blobUrl;
    player.hidden = false;
    status.textContent = description;
    // The only call to play follows the user's explicit Play action. Never
    // fetch, set a source, or play a clip from state refresh or markup.
    try { await player.play(); }
    catch { if (current() && blobUrl) status.textContent = fallback; }
  } catch (error) {
    discard();
    if (current()) status.textContent = error.message || 'Could not play this ' + label + '.';
  }
}
