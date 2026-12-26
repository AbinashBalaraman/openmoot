// Owner-initiated member registration, not a provider connection or remote agent launch.
import { app, api, ApiError, openModal, closeModal, toast } from './store.js';
import { agentProviderSetup } from './ui.js';

const providers = ['OpenAI', 'Anthropic', 'Google', 'Other / custom'];
function scope() {
  const room = app.state?.room?.code;
  const viewer = app.state?.viewer;
  if (!room || !app.viewerKey || !viewer?.id || viewer.role !== 'owner' || app.demo || app.state?.demo) return null;
  return { room, key: app.viewerKey, id: viewer.id, epoch: app.epoch };
}
const sameScope = s => Boolean(s && app.epoch === s.epoch && app.viewerKey === s.key &&
  app.state?.room?.code === s.room && app.state?.viewer?.id === s.id && app.state?.viewer?.role === 'owner' &&
  !app.demo && !app.state?.demo);

function sheet(label, heading, sub) {
  openModal('<section class="bot-sheet-body"></section>', {label});
  const dialog = document.querySelector('#modal-root [role="dialog"]');
  if (!dialog) return null;
  dialog.classList.add('bot-sheet');
  dialog.parentElement.classList.add('bot-sheet-backdrop');
  const root = dialog.querySelector('.bot-sheet-body');
  const head = node('header','bot-sheet-head');
  const title = node('div');
  title.append(node('h2','',heading), node('p','bot-sheet-sub',sub));
  const done = btn('Back','bot-sheet-close');
  done.addEventListener('click', closeModal);
  head.append(done); root.append(head); const art=node('img','om-setup-art');art.src='/brand/setup.svg';art.alt='';art.width=240;art.height=110;root.append(art,title);
  return { dialog, root, modal: app.modal };
}
function node(tag, cls='', text='') {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text) n.textContent = text;
  return n;
}
function btn(label, cls='btn btn-soft') {
  const b = node('button',cls,label); b.type='button'; return b;
}
function field(name, control) {
  const l = node('label','bot-sheet-field'); l.append(node('span','',name),control); return l;
}
function status(root, text) {
  const line = root.querySelector('[data-bot-status]');
  if (line) line.textContent = text;
}
const fallbackNotice = 'Check People before creating another agent. If it was added, replace its key there.';
function instructions(provider) {
  const id=({OpenAI:'codex',Anthropic:'claude-code',Google:'gemini-cli','Other / custom':'custom'})[provider]||'custom';
  const setup=agentProviderSetup(id,location.origin);
  return 'Native local agent setup. '+setup.method+'\n'+setup.text+'\n\nFor managed ChatGPT/Dots or Claude OAuth, use Chats → New chat → Add bot, select the actual managed app, and follow its available connection path. This native-key receipt is not a managed OAuth authorization.\nAutomatic notification setup guide: '+setup.skill;
}

function showReceipt(s, {member, key, provider}, onCreated) {
  if (!sameScope(s)) return;
  const v = sheet('Agent setup','Connect your agent','Your new agent is registered in this room. Waiting for first observed activity.');
  if (!v) return;
  let secret = key;
  const receipt = node('p','bot-sheet-agent-name',member.name);
  receipt.setAttribute('data-bot-member','');
  const warning = node('p','bot-sheet-warning','This dedicated agent key works with OpenMoot REST and MCP in this room. It is not restricted to one project or read-only. OpenMoot has not connected a provider or started an agent.');
  const steps = node('section','bot-sheet-section');
  const setup = node('pre','bot-sheet-code',instructions(provider)); setup.setAttribute('data-bot-instructions','');
  const copySetup = btn('Copy setup instructions'); copySetup.setAttribute('data-bot-copy-setup','');
  const reveal = btn('Reveal one-time key','btn btn-primary'); reveal.setAttribute('data-bot-reveal','');
  const value = node('textarea','bot-sheet-code'); value.readOnly=true; value.rows=2; value.hidden=true; value.setAttribute('aria-label','Dedicated agent API key'); value.setAttribute('data-bot-key',''); value.setAttribute('autocomplete','off'); value.spellcheck=false;
  const copyKey = btn('Copy key'); copyKey.hidden=true;
  const hide = btn('Hide key'); hide.hidden=true;
  const line = node('p','bot-sheet-status'); line.setAttribute('data-bot-status',''); line.setAttribute('role','status');
  const buttons = node('div','bot-sheet-actions'); buttons.append(reveal,copyKey,hide);
  function concealed() { value.value=''; value.hidden=true; copyKey.hidden=true; hide.hidden=true; reveal.hidden=false; }
  v.modal.dispose=()=>{ secret=''; concealed(); };
  reveal.addEventListener('click',()=>{ if (!sameScope(s) || !secret) return; value.hidden=false; value.value=secret; reveal.hidden=true; copyKey.hidden=false; hide.hidden=false; value.focus(); });
  hide.addEventListener('click',()=>{ concealed(); reveal.focus(); });
  async function copy(text, msg, fallback) {
    if (!sameScope(s) || app.modal !== v.modal) return;
    try {
      await navigator.clipboard.writeText(text);
      if(app.modal === v.modal) status(v.root,msg);
    } catch {
      if(app.modal !== v.modal) return;
      if (fallback?.select) { fallback.focus(); fallback.select(); }
      status(v.root,'Clipboard unavailable. Select and copy the text manually.');
    }
  }
  copySetup.addEventListener('click',()=>copy(setup.textContent,'Setup copied. It contains no secret.',setup));
  copyKey.addEventListener('click',()=>{ if (secret && !value.hidden) void copy(secret,'Key copied. Store it privately; clear your clipboard when finished.',value); });
  const endpoint = node('input','bot-sheet-code'); endpoint.readOnly=true; endpoint.value=new URL('/mcp',location.origin).href; endpoint.setAttribute('aria-label','MCP endpoint');
  const copyEndpoint = btn('Copy endpoint'); copyEndpoint.addEventListener('click',()=>copy(endpoint.value,'Endpoint copied.',endpoint));
  steps.append(node('h3','','Connect your agent'),field('MCP endpoint',endpoint),copyEndpoint,setup,copySetup);
  const check = btn('Check activity','btn btn-soft'); check.setAttribute('data-bot-check-connection','');
  const observed = node('p','bot-sheet-status','Waiting for first observed activity. Have your agent post a room message or check in, then check activity.'); observed.setAttribute('data-bot-observed',''); observed.setAttribute('role','status');
  const current = () => sameScope(s) && app.modal === v.modal;
  check.addEventListener('click',async () => {
    if (!current() || check.disabled) return;
    check.disabled = true;
    try {
      // Query as the owner. Never test using the new secret: that would itself
      // mark this agent active and manufacture a false connection signal.
      const state = await api('/state',{room:s.room,key:s.key,rejectRedirect:true});
      if (!current()) return;
      if (state?.room?.code !== s.room || state?.viewer?.id !== s.id || state.viewer.role !== 'owner' ||
          !Array.isArray(state.room.members)) throw new Error('Unverified room identity.');
      const m = state.room.members.find(p=>p.id === member.id && p.kind === 'agent');
      if (!m) {
        secret = ''; concealed(); reveal.disabled=true;
        observed.textContent='This agent is no longer available in this room. Check People before setting up another agent.';
      } else if (typeof m.last_seen_at === 'string' && Number.isFinite(Date.parse(m.last_seen_at))) {
        observed.textContent = 'Last active ' + new Date(m.last_seen_at).toLocaleString() + '. This is observed room activity, not live presence.';
        const hint=v.root.querySelector('.bot-sheet-sub');if(hint)hint.textContent='Registered in this room. Activity was observed for this agent.';
      } else observed.textContent='Waiting for first observed activity. A read-only MCP handshake does not update this status; have your agent post a room message or check in, then check again.';
    } catch (e) {
      if (!current()) return;
      if (e instanceof ApiError && [401,403].includes(e.status)) {secret='';concealed();closeModal();toast('Room access changed. Open People to check the agent again.','error');return;}
      observed.textContent='Could not check the current status. No connection has been confirmed.';
    } finally { if(current())check.disabled=false; }
  });
  const verifier=node('section','bot-sheet-section');verifier.append(node('h3','','Verify connection'),observed,check);
  const done = btn('Done','btn btn-soft'); done.addEventListener('click',closeModal);
  v.root.append(receipt,warning,node('p','','The key is shown only here. Reveal it when you are ready to save it privately.'),buttons,value,steps,verifier,
    node('p','bot-sheet-hint','To invalidate a key, open More → People & invitations, select the agent’s Replace key action, or Remove the agent to revoke access. Never give an agent your owner key.'),line,done);
  v.dialog.focus({preventScroll:true});
  try { Promise.resolve(onCreated?.()).catch(()=>{}); } catch { /* registration already committed */ }
}

export function openBotOnboarding({onCreated}={}) {
  const s=scope();
  if (!s || app.busy) return;
  const v=sheet('Add an agent','Add an agent','Advanced native-key setup for a local client. For managed OAuth, use Chats → Add bot.');
  if (!v) return;
  const form=node('form','bot-sheet-form');
  const picker=node('select'); picker.name='provider'; picker.setAttribute('data-bot-provider','');
  for (const provider of providers) { const option=node('option','',provider); option.value=provider; picker.append(option); }
  picker.hidden=true; picker.tabIndex=-1; picker.setAttribute('aria-hidden','true');
  const choices=node('fieldset','bot-provider-choices');
  choices.append(node('legend','','Provider / setup guide'));
  const optionCopy=['Codex local MCP configuration','Claude Code local MCP configuration','Gemini CLI local MCP configuration','Compatible MCP / REST client'];
  for(const [i,provider] of providers.entries()){
    const label=node('label','bot-provider-card');
    const radio=node('input'); radio.type='radio'; radio.name='provider-card'; radio.value=provider; radio.checked=i===0;
    const words=node('span','bot-provider-copy');words.append(node('strong','',['Codex','Claude Code','Gemini CLI','Custom MCP client'][i]),node('small','',optionCopy[i]));
    const icon=node('span','om-provider-icon om-provider-icon-'+i,['‹›','✧','◇','{ }'][i]);icon.setAttribute('aria-hidden','true'); const arrow=node('span','om-provider-arrow','›');arrow.setAttribute('aria-hidden','true');label.append(radio,icon,words,arrow);choices.append(label);
    radio.addEventListener('change',()=>{if(radio.checked)picker.value=provider;});
  }
  picker.addEventListener('change',()=>{for(const radio of choices.querySelectorAll('input'))radio.checked=radio.value===picker.value;});
  const name=node('input'); name.name='name'; name.type='text'; name.maxLength=40; name.placeholder='e.g. Release tester'; name.setAttribute('autocomplete','off');
  const client=node('input'); client.name='client'; client.type='text'; client.maxLength=40; client.placeholder='e.g. Codex'; client.setAttribute('autocomplete','off');
  const confirm=btn('Create room agent','btn btn-primary'); confirm.type='submit'; confirm.setAttribute('data-bot-create','');
  const line=node('p','bot-sheet-status'); line.setAttribute('data-bot-status',''); line.setAttribute('role','status');
  const next=btn('Continue →','btn btn-primary');next.setAttribute('data-bot-next','');
  const change=btn('Change setup guide','btn btn-soft');const step=node('section','om-bot-confirm');step.hidden=true;
  const roomName=app.state?.room?.name||'this room';
  step.append(node('h3','','Name and confirm'),field('Agent name (optional)',name),field('Client name (optional)',client),
    node('p','bot-sheet-warning','Destination: '+roomName+'. Creating an agent grants a dedicated room-member key for web + MCP; it is not read-only or limited to one project. Provider labels are generic setup hints; no external account is connected or started.'),confirm,change);
  next.addEventListener('click',()=>{ choices.hidden=true; next.hidden=true; step.hidden=false; name.focus(); });
  change.addEventListener('click',()=>{ step.hidden=true; choices.hidden=false; next.hidden=false; choices.querySelector('input:checked')?.focus(); });
  form.append(picker,choices,next,step,line);
  v.root.append(form); choices.querySelector('input:checked')?.focus({preventScroll:true});
  let pending=false, committed=false;
  form.addEventListener('submit',async event=>{
    event.preventDefault();
    if (pending || committed || !sameScope(s) || app.modal!==v.modal) return;
    pending=true; confirm.disabled=true;
    const provider=picker.value;
    if (!providers.includes(provider)) { pending=false; confirm.disabled=false; return; }
    // Omitted names are generated locally; never pick or reuse an existing member.
    const display=name.value.trim() || ('Room agent ' + [...crypto.getRandomValues(new Uint8Array(3))].map(n=>n.toString(16).padStart(2,'0')).join(''));
    const body={name:display, role:'agent', vendor:provider==='Other / custom'?'Other':provider, app:client.value.trim(), good_at:''};
    status(v.root,'Creating room member…');
    try {
      const result=await api('/members',{method:'POST',body,room:s.room,key:s.key,rejectRedirect:true});
      committed=true;
      if (!sameScope(s)) return;
      const key=result?.api_key, member=result?.member;
      if (member?.role!=='agent'||member?.name!==display||typeof member?.id!=='string'||result?.mcp_enabled!==true||typeof key!=='string'||!key) {
        status(v.root,'Registration could not be verified. '+fallbackNotice); return;
      }
      // If the owner dismissed/replaced the sheet, do not reopen any secret
      // receipt unexpectedly; they can recover independently via Replace key.
      if(app.modal!==v.modal){ toast('Agent added. '+fallbackNotice); try {Promise.resolve(onCreated?.()).catch(()=>{});} catch{}; return; }
      showReceipt(s,{member,key,provider},onCreated);
    } catch (error) {
      if(!sameScope(s)||app.modal!==v.modal) return;
      const known=error instanceof ApiError && [400,403,409,422].includes(error.status);
      if (known) { status(v.root,error.status===409?'A member with that name already exists. Choose another name.':'The room did not accept this registration.'); confirm.disabled=false; }
      else { committed=true; status(v.root,'Could not confirm creation. '+fallbackNotice); }
    } finally { pending=false; }
  });
}
