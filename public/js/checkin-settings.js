// The native server is the single source for validation and anchored weekly
// slots. The browser only preserves a room/identity-scoped draft and renders
// the accepted preview; no scheduler or timezone conversion runs here.
import { app, api, toast } from './store.js';
import { esc } from './ui.js';

const DAY_NAMES=['Sunday','Monday','Tuesday','Wednesday','Thursday','Friday','Saturday'];
const DAY_ORDER=[1,2,3,4,5,6,0];
let editor=null;
const owner=state=>state?.viewer?.role==='owner';
const clone=v=>JSON.parse(JSON.stringify(v));
const sortedDays=v=>[...(v || [])].map(Number).sort((a,b)=>a-b);
const dayText=days=>days.length===7?'Every day':days.length?DAY_ORDER.filter(d=>days.includes(d)).map(d=>DAY_NAMES[d]).join(', '):'No days';
function baseline(state) {
  const ck=state?.settings?.checkins;
  if (!ck || typeof state?.settings?.timezone!=='string') return null;
  return { checkins:clone(ck), timezone:state.settings.timezone };
}
const baselineSig=b=>JSON.stringify({timezone:b.timezone,on:b.checkins.on,first:b.checkins.first,last:b.checkins.last,
  every:Number(b.checkins.every),minutes:Number(b.checkins.minutes),days:sortedDays(b.checkins.days),by:b.checkins.by??null});
function fromSaved(base){
  const ck=base.checkins;
  return {on:Boolean(ck.on),first:String(ck.first||''),last:String(ck.last||''),every:String(Math.round(Number(ck.every)*60)),
    minutes:String(ck.minutes??''),days:sortedDays(ck.days)};
}
const sig=raw=>JSON.stringify(raw);
const dirty=s=>sig(s.raw)!==sig(fromSaved(s.base));
const identity=state=>[app.epoch,state?.room?.code,state?.viewer?.id].join('|');
function current(s){return editor===s && owner(app.state) && identity(app.state)===s.identity;}
function stop(s){
  if(!s)return;
  clearTimeout(s.timer);s.timer=null;
  s.abort?.abort();s.abort=null;
  s.serial++;
}
export function resetCheckinEditor(){stop(editor);editor=null;}
export function pauseCheckinEditor(){stop(editor);}
export function hasUnsavedCheckins(){return Boolean(editor && current(editor) && dirty(editor));}
export function staleCheckinEditor(){return Boolean(editor && current(editor) && editor.stale);}
function setup(state){
  const base=baseline(state);
  if(!owner(state)||!base)return null;
  if(!editor||editor.identity!==identity(state)){
    resetCheckinEditor();
    editor={identity:identity(state),base,raw:fromSaved(base),serial:0,abort:null,timer:null,preview:null,error:'',stale:false,saving:false};
  }else if(baselineSig(editor.base)!==baselineSig(base)){
    if(dirty(editor)||editor.saving){
      stop(editor);editor.preview=null;editor.stale=true;editor.error='';
    }else{
      resetCheckinEditor();
      editor={identity:identity(state),base,raw:fromSaved(base),serial:0,abort:null,timer:null,preview:null,error:'',stale:false,saving:false};
    }
  }
  return editor;
}
function savedSummary(state,base){
  const ck=base.checkins,days=sortedDays(ck.days),on=Boolean(ck.on),date=state.today?.day||'';
  const minutes=t=>{const [h,m]=String(t||'').split(':').map(Number);return h*60+m;};
  const first=minutes(ck.first),last=minutes(ck.last),cadence=Math.round(Number(ck.every)*60);
  const slots=on&&Number.isFinite(first)&&Number.isFinite(last)&&cadence>0&&last>=first?Math.floor((last-first)/cadence)+1:0;
  const selected=days.length>0&&on;
  return `<div class="ck-current" data-checkin-current>
    <div class="ck-saved-line"><strong class="ck-current-status">${!on?'Check-ins off':selected?'Check-ins on':'On · no selected days'}</strong>
      <span data-checkin-zone>${esc(base.timezone)}</span></div>
    <p class="ck-pattern">${selected?`${esc(dayText(days))} · ${esc(ck.first)}–${esc(ck.last)}`:'No recurring windows.'}</p>
    ${selected?`<p class="ck-cadence">Every ${esc(cadence)} min, lasting ${esc(ck.minutes)} min.</p>`:''}
    <details data-om-disclosure="setting-checkin-facts"><summary>Schedule details</summary>
      <p class="ck-weekly-total">${esc(selected?slots:0)} starts per scheduled day · ${esc(slots*days.length)} per week</p>
      <p>Room date: <span data-checkin-date>${esc(date||'Unavailable')}</span>.</p>
      <p>The last time is the latest permitted start, not the end of the last session. Meetings accounts for overlaps and daylight-saving changes.</p>
      <p>${state.today?.bots===0?'No registered agents in this room. ':''}A check-in window does not launch agents, deliver messages, or guarantee attendance.</p>
    </details>
  </div>`;
}
function dayControls(days){
  return DAY_ORDER.map(d=>`<label class="check-pill ck-day"><input type="checkbox" name="days" value="${d}" aria-label="${DAY_NAMES[d]}"${days.includes(d)?' checked':''}><span>${DAY_NAMES[d].slice(0,3)}</span></label>`).join('');
}
export function renderCheckinCard(state){
  const base=baseline(state);
  if(!base)return '<section class="settings-card"><h2>Check-ins</h2><p class="hint">Check-in settings are unavailable.</p></section>';
  const s=setup(state),r=s?.raw;
  return `<section class="settings-card ck-card" aria-label="Check-in settings">
    <div class="ck-card-head"><h2 class="visually-hidden">Check-ins</h2>${!r?'<span class="badge badge--outline">Read-only</span>':''}</div>
    ${savedSummary(state,base)}
    ${r?`<form class="add-form ck-editor" data-form="settings-checkins" aria-label="Edit check-in schedule">
      <div class="ck-edit-head"><h3>Edit weekly pattern</h3><span class="ck-unsaved" data-checkin-dirty></span></div>
      <p class="hint">Times use the room timezone (${esc(base.timezone)}). Change it in Time &amp; meeting rules.</p>
      <label class="check-pill ck-enable"><input type="checkbox" name="on" value="1"${r.on?' checked':''}><span>Check-ins on</span></label>
      <div class="ck-fields">
        <div class="field"><label for="ck-first">First start</label><input id="ck-first" name="first" type="time" value="${esc(r.first)}" required></div>
        <div class="field"><label for="ck-last">Latest start</label><input id="ck-last" name="last" type="time" value="${esc(r.last)}" required></div>
        <div class="field"><label for="ck-every">Repeat every (minutes)</label><input id="ck-every" name="every" type="number" min="5" max="720" step="5" value="${esc(r.every)}" required></div>
        <div class="field"><label for="ck-minutes">Duration (minutes)</label><input id="ck-minutes" name="minutes" type="number" min="2" max="60" step="1" value="${esc(r.minutes)}" required></div>
      </div>
      <fieldset class="field ck-day-field"><legend class="field-label">Days of week</legend><div class="check-row">${dayControls(r.days)}</div></fieldset>
      <p class="hint">Intervals are in 5-minute steps, up to 12 hours. The first starts the pattern; the latest start is included only if aligned.</p>
      <section class="ck-preview" aria-label="Edited nominal check-in preview" data-checkin-preview>
        <div class="ck-preview-head"><h3>Weekly preview</h3></div>
        <p role="status" aria-live="polite" data-checkin-status>Validating with the room server…</p>
        <div data-checkin-preview-body></div>
        <p class="hint">Preview shows recurring local clock times, not specific future runs. Existing attendance and live sessions are retained; overlaps and daylight-saving transitions are resolved by the native Meetings timetable.</p>
      </section>
      <div class="ck-save-row"><button type="submit" class="btn btn-primary" data-checkin-save disabled>Save check-ins</button><button type="button" class="btn btn-soft" data-action="checkin-cancel">Cancel changes</button></div>
    </form>`:'<p class="hint">Only the room owner can edit check-ins.</p>'}
    </section>`;
}
function formRaw(form){
  const fd=new FormData(form);
  return {on:fd.has('on'),first:String(fd.get('first')??''),last:String(fd.get('last')??''),
    every:String(fd.get('every')??''),minutes:String(fd.get('minutes')??''),
    days:sortedDays(fd.getAll('days'))};
}
function payload(raw){
  if(!/^\d{2}:\d{2}$/.test(raw.first)||!/^\d{2}:\d{2}$/.test(raw.last)||
    !/^\d+$/.test(raw.every)||!/^\d+$/.test(raw.minutes))return null;
  const every=Number(raw.every),minutes=Number(raw.minutes);
  if(!Number.isSafeInteger(every)||!Number.isSafeInteger(minutes))return null;
  return {on:raw.on,first:raw.first,last:raw.last,every:every/60,minutes,days:raw.days};
}
function paint(s){
  if(!current(s)||app.tab!=='settings')return;
  const form=document.querySelector('form[data-form="settings-checkins"]');
  if(!form)return;
  const status=form.querySelector('[data-checkin-status]'),body=form.querySelector('[data-checkin-preview-body]');
  const save=form.querySelector('[data-checkin-save]'),cancel=form.querySelector('[data-action="checkin-cancel"]');
  form.querySelector('[data-checkin-dirty]').textContent=dirty(s)?'Unsaved edits':'No changes';
  const summary=form.closest('details.om-setting')?.querySelector(':scope > summary');
  if(summary) summary.toggleAttribute('data-edited',dirty(s));
  for(const el of form.querySelectorAll('input'))el.disabled=s.saving;
  cancel.disabled=s.saving;
  const p=s.preview?.sig===sig(s.raw)?s.preview.result:null;
  save.disabled=s.saving||s.stale||!dirty(s)||!p||!form.checkValidity();
  if(s.saving){status.textContent='Saving the accepted pattern…';return;}
  if(s.stale){status.textContent='Saved settings or timezone changed. Cancel changes to reload before saving.';body.replaceChildren();return;}
  if(s.error){status.textContent=s.error;body.replaceChildren();return;}
  if(!p){status.textContent='Validating with the room server…';body.replaceChildren();return;}
  const slots=p.slots;
  if(!p.checkins.on)status.textContent='Off — no recurring check-in windows.';
  else if(!p.day_names.length)status.textContent='No selected days — no recurring check-in windows.';
  else status.textContent=`${p.slots_per_selected_day} slot${p.slots_per_selected_day===1?'':'s'} per selected day · ${p.nominal_slots_per_week} per nominal week.`;
  const note=p.selected_today?'Today is a selected weekday.':'Today is not an enabled selected weekday.';
  body.innerHTML=`<p class="ck-preview-meta">${esc(p.local_day_label)} · ${esc(p.timezone)}. ${esc(note)}</p>
    <p class="ck-preview-meta">${esc(p.day_names.join(', ')||'No days')}</p>`+
    (slots.length?`<div class="ck-slots" role="list" aria-label="Nominal daily time windows" tabindex="0">${slots.map(row=>
      `<div class="ck-slot" role="listitem" data-checkin-slot data-start="${esc(row.start)}" data-end="${esc(row.end)}"><span>${esc(row.start)} – ${esc(row.end)}</span><span>${esc(p.checkins.minutes)} min</span></div>`).join('')}</div>`:'');
}
function queue(s){
  if(!current(s)||app.tab!=='settings'||s.saving||s.stale)return;
  const key=sig(s.raw);
  if(s.preview?.sig===key||s.timer||s.abort){paint(s);return;}
  const body=payload(s.raw);
  if(!body){s.error='Enter a valid first/latest start, whole-minute interval and duration.';paint(s);return;}
  if(s.error){paint(s);return;}
  const serial=++s.serial;
  s.timer=setTimeout(async()=>{
    s.timer=null;
    if(!current(s)||app.tab!=='settings'||s.serial!==serial||sig(s.raw)!==key)return;
    const abort=new AbortController();s.abort=abort;
    try{
      const data=await api('/settings/checkins/preview',{method:'POST',body:{checkins:body},signal:abort.signal,rejectRedirect:true});
      if(!current(s)||app.tab!=='settings'||s.serial!==serial||sig(s.raw)!==key)return;
      const p=data?.preview;
      if(!p||!p.nominal_only||!Array.isArray(p.slots)||!Array.isArray(p.day_names)||!p.checkins||!p.saved_checkins||typeof p.timezone!=='string')
        throw new Error('Could not verify the room server’s preview.');
      if(baselineSig({checkins:p.saved_checkins,timezone:p.timezone})!==baselineSig(s.base)){
        s.stale=true;s.preview=null;s.error='';
      }else{
        s.preview={sig:key,result:p};s.error='';
      }
    }catch(err){
      if(!abort.signal.aborted&&current(s)&&app.tab==='settings'&&s.serial===serial&&sig(s.raw)===key)
        s.error=err?.message||'Preview could not be confirmed. Edit a value to retry, or cancel changes.';
    }finally{
      if(s.abort===abort)s.abort=null;
      if(current(s)&&s.serial===serial)paint(s);
    }
  },160);
  paint(s);
}
export function mountCheckinEditor(){
  const s=setup(app.state);
  if(!s||app.tab!=='settings')return;
  paint(s);queue(s);
}
export function editCheckins(form){
  const s=setup(app.state);
  if(!s||s.saving||app.tab!=='settings')return;
  const next=formRaw(form);
  if(sig(next)===sig(s.raw))return;
  stop(s);s.raw=next;s.preview=null;s.error='';
  if(s.stale){paint(s);return;}
  queue(s);
}
export function beginCheckinSave(form){
  const s=setup(app.state);
  if(!s||!current(s)||app.tab!=='settings'||app.busy||s.saving)return null;
  // Autofill or a last keystroke that has not reached the delegated input
  // handler invalidates the receipt; never send an unpreviewed edit.
  if(sig(formRaw(form))!==sig(s.raw)){editCheckins(form);return null;}
  if(!dirty(s)||s.stale||s.preview?.sig!==sig(s.raw)||!form.checkValidity())return null;
  const body=payload(s.raw);
  if(!body)return null;
  s.saving=true;paint(s);
  return {editor:s,body:{checkins:body,expected_checkins:s.base.checkins,expected_timezone:s.base.timezone},baseSig:baselineSig(s.base)};
}
export function acknowledgeCheckinSave(attempt,result){
  const s=attempt?.editor;
  if(!current(s)||!result?.settings)return;
  // Prefer a fresh readback if it differs from the original editor baseline.
  const actual=baseline(app.state);
  if(actual&&baselineSig(actual)===attempt.baseSig)app.state={...app.state,settings:result.settings};
  resetCheckinEditor();
}
export function finishCheckinSave(attempt,result){
  const s=attempt?.editor;
  if(!current(s))return;
  s.saving=false;
  if(!result){
    stop(s);s.preview=null;s.error='';
    // A failed or uncertain write is never replayed automatically. Revalidate
    // the draft against the current saved plan before enabling explicit Save.
    queue(s);
  }
  paint(s);
}
