const el = (id) => document.getElementById(id);
const form = el('observer-form');
const connectPane = el('observer-connect');
const view = el('observer-view');
const details = el('observer-content');
const room = el('observer-room');
const key = el('observer-key');
const status = el('observer-status');
const refresh = el('observer-refresh');
const submit = el('observer-submit');
let connection = null;
let sequence = 0;

const labels = {open:'Open', taken:'Taken', stuck:'Stuck', done:'Done', cancelled:'Cancelled'};
function add(parent, tag, value) {
  const node = document.createElement(tag);
  node.textContent = value;
  parent.append(node);
  return node;
}
function time(value) {
  const d = new Date(value);
  return Number.isFinite(d.getTime()) ? d.toLocaleString() : '';
}
function cleanSnapshot() {
  details.hidden = true;
  el('observer-chat').replaceChildren();
  el('observer-tasks').replaceChildren();
  el('observer-title').textContent = 'Observer view';
  el('observer-meta').textContent = '';
}
function forget(message) {
  ++sequence;
  connection = null;
  cleanSnapshot();
  key.value = '';
  view.hidden = true;
  connectPane.hidden = false;
  refresh.disabled = false;
  submit.disabled = false;
  status.textContent = message;
  el('observer-connect-title').focus();
}
function show(data) {
  el('observer-title').textContent = data.room.name;
  el('observer-meta').textContent = data.observer.label + ' · Captured ' + time(data.checked_at) +
    ' · Access expires ' + time(data.observer.expires_at);
  const chat = el('observer-chat');
  chat.replaceChildren();
  for (const record of data.messages) {
    const row = document.createElement('li');
    add(row, 'strong', record.author || 'Room member');
    const at = add(row, 'time', time(record.created_at));
    at.dateTime = record.created_at;
    add(row, 'p', record.text);
    chat.append(row);
  }
  if (!data.messages.length) add(chat,'li','No ordinary shared messages yet.');
  const tasks = el('observer-tasks');
  tasks.replaceChildren();
  for (const record of data.tasks) {
    const row = document.createElement('li');
    add(row,'strong',record.title);
    add(row,'p',labels[record.status] || 'Unknown status');
    tasks.append(row);
  }
  if (!data.tasks.length) add(tasks,'li','No tasks yet.');
  details.hidden = false;
}
async function read(pair, initial) {
  const current = ++sequence;
  if (!initial) {
    cleanSnapshot();
    status.textContent = 'Checking the current snapshot…';
  }
  const button = initial ? submit : refresh;
  button.disabled = true;
  try {
    const qs = new URLSearchParams({room:pair.room});
    const answer = await fetch('/api/v1/observe?' + qs,{cache:'no-store',
      headers:{Authorization:'Bearer ' + pair.key}});
    if (current !== sequence) return;
    if (answer.status === 401) {
      forget('This observer key no longer works for this room, or it has expired.');
      return;
    }
    if (!answer.ok) throw new Error('No snapshot');
    const data = await answer.json();
    if (current !== sequence) return;
    if (typeof data?.room?.name !== 'string' || !data.observer || !Array.isArray(data.messages) || !Array.isArray(data.tasks)) {
      throw new Error('No snapshot');
    }
    connection = pair;
    key.value = '';
    connectPane.hidden = true;
    view.hidden = false;
    show(data);
    status.textContent = 'Current snapshot loaded.';
    if (initial) el('observer-title').focus();
  } catch {
    if (current !== sequence) return;
    if (initial) key.value = '';
    else cleanSnapshot();
    status.textContent = 'Could not load the snapshot. Check the connection and retry.';
  } finally {
    if (current === sequence) button.disabled = false;
  }
}
form.addEventListener('submit', (event) => {
  event.preventDefault();
  if (submit.disabled || !room.value.trim() || !key.value.trim()) return;
  void read({room:room.value.trim(),key:key.value.trim()},true);
});
refresh.addEventListener('click', () => { if (connection && !refresh.disabled) void read(connection,false); });
el('observer-disconnect').addEventListener('click', () => forget('Disconnected from the observer view.'));
