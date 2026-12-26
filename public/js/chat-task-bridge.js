// Room chat → exact linked task → native handoff. No private DM or implicit
// execution authority, no writes from the picker, no cached task substitution.
import {app, api, ApiError, openModal, toast} from './store.js';
import {eligibleChatTaskSource,esc} from './ui.js';

const positive=id=>Number.isSafeInteger(id)&&id>0;
const scoped=(scope)=>app.epoch===scope.epoch&&app.viewerKey===scope.key&&
  app.state?.viewer?.id===scope.viewer&&app.state?.room?.code===scope.room&&app.tab==='chat';

function sourceScope(id,readVisible) {
  if(!positive(id)||!eligibleChatTaskSource(readVisible(id))||!app.viewerKey||!app.state?.viewer?.id||!app.state?.room?.code) return null;
  return {id,readVisible,epoch:app.epoch,key:app.viewerKey,room:app.state.room.code,viewer:app.state.viewer.id};
}
const activeSource=s=>scoped(s)&&eligibleChatTaskSource(s.readVisible(s.id))&&s.readVisible(s.id)?.id===s.id;
const authenticTask=(t,id,source)=>positive(t?.id)&&t.id===id&&t.source_chat_message_id===source&&typeof t.title==='string';
function focusBack(id) {
  const card=document.querySelector('.moot-log-records [data-msg-id="'+Number(id)+'"]');
  return card?.querySelector('.chat-linked-task-chip')||card?.querySelector('.moot-message-menu summary')||card?.querySelector('[data-action="chat-linked-tasks"]')||document.getElementById('main');
}
async function exactSource(s) {
  if(!activeSource(s)) throw new Error('The source message is no longer visible in this room chat.');
  const r=await api('/messages/'+s.id,{room:s.room,key:s.key});
  if(!activeSource(s)||r?.message?.id!==s.id||!eligibleChatTaskSource(r.message))
    throw new Error('The exact shared message is no longer available.');
  return r.message;
}
export function makeChatTaskBridge(id,readVisible) {
  const scope=sourceScope(id,readVisible);
  if(!scope)return null;
  return {
    sourceId:id,
    isCurrent:()=>scoped(scope),
    returnFocus:()=>focusBack(id),
    async verifyTask(taskId) {
      if(!positive(taskId)) throw new Error('Invalid linked task.');
      await exactSource(scope);
      const r=await api('/tasks/'+taskId,{room:scope.room,key:scope.key});
      if(!activeSource(scope)||!authenticTask(r?.task,taskId,id))
        throw new Error('The server no longer returns that exact task linked to this message.');
      return r.task;
    },
    isAuthLoss:error=>error instanceof ApiError&&error.status===401&&scoped(scope),
  };
}
export async function openChatLinkedTasks(id,{readVisible,openHandoff,onAuthLost}) {
  if(app.busy||app.modal)return;
  const scope=sourceScope(id,readVisible), bridge=makeChatTaskBridge(id,readVisible);
  if(!scope||!bridge)return;
  const state={loading:true,error:'',tasks:[],opening:false};
  let modal;
  const current=()=>scoped(scope)&&app.modal===modal;
  const view=()=> {
    const heading='<div class="modal-head"><h2>Linked tasks</h2><button type="button" class="btn btn-soft" data-action="close-modal">Close</button></div>';
    let body='<p class="hint">Message #'+id+' · Shared room chat. Only tasks linked to this exact source are shown. Opening one does not claim, start or review it.</p>';
    if(state.loading)body+='<p role="status">Loading linked tasks…</p>';
    else if(state.error)body+='<p role="alert">'+esc(state.error)+'</p>';
    else if(!state.tasks.length)body+='<p role="status">No tasks linked to this message yet.</p>';
    else {
      if(state.truncated)body+='<p class="hint">Showing the first 100 linked tasks. All tasks remain accessible on the Tasks board.</p>';
      body+='<ul class="stack" aria-label="Tasks linked to this message">';
      for(const task of state.tasks)body+='<li class="ctx-card"><h3>'+esc(task.title)+'</h3><p>Task #'+task.id+' · '+esc(task.status)+' · '+esc(task.assignee||'Unassigned')+'</p><button type="button" class="btn btn-primary" data-linked-task-id="'+task.id+'">Open task &amp; handoff</button></li>';
      body+='</ul>';
    }
    openModal(heading+'<div class="stack moot-modal">'+body+'</div>',{label:'Linked tasks'});
    modal=app.modal;
    modal.returnFocus=bridge.returnFocus;
    const dialog=document.querySelector('#modal-root [role="dialog"]');
    dialog?.addEventListener('click',async event=>{
      const button=event.target.closest('[data-linked-task-id]');
      if(!button||!current()||state.opening)return;
      const taskId=Number(button.dataset.linkedTaskId);
      if(!state.tasks.some(t=>t.id===taskId))return;
      state.opening=true;button.disabled=true;
      try {
        const task=await bridge.verifyTask(taskId);
        if(!current())return;
        await openHandoff(task,bridge);
      } catch(error) {
        if(!current())return;
        if(bridge.isAuthLoss(error)){onAuthLost(error);return;}
        state.error='Could not verify the linked task. Close this view and reopen the message to refresh.';
        state.loading=false;view();
      } finally {state.opening=false;}
    });
  };
  view();
  try {
    await exactSource(scope);
    const result=await api('/tasks',{room:scope.room,key:scope.key});
    if(!current())return;
    if(!Array.isArray(result?.tasks)||!activeSource(scope))throw new Error('Unexpected task list.');
    // All tasks are shared room records. Filter only the exact immutable
    // association; never substitute titles, labels, nearby IDs or messages.
    const exact=result.tasks.filter(t=>authenticTask(t,t?.id,id));
    state.truncated=exact.length>100;state.tasks=exact.slice(0,100);
    state.loading=false;view();
  } catch(error) {
    if(!current())return;
    if(bridge.isAuthLoss(error)){onAuthLost(error);return;}
    state.loading=false;
    state.error='Could not verify links for this shared message. Close and reopen it to retry.';
    view();
  }
}
