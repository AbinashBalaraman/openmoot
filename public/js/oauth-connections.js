// Dedicated owner-only grant metadata. Never reads, displays or receives tokens.
import { app, api, openModal } from './store.js';
import { esc } from './ui.js';

const visible = () => app.state?.viewer?.role==='owner' && app.state?.connection?.oauth_management===true;
const current = v => visible() && app.modal?.grantState===v && app.state?.room?.id===v.roomId &&
  app.state.room.code===v.room && app.state.viewer.id===v.viewer && app.viewerKey===v.key;
const grantId = id => typeof id==='string' && /^g_[a-zA-Z0-9_-]{43}$/.test(id);
const fmt = n => Number.isSafeInteger(n) && n>0 ? new Date(n*1000).toLocaleString() : 'Not recorded';
function paint(v) {
  const sub = '<p>Only this room owner can see these app authorizations. An active authorization does not mean an app is online or running.</p>';
  const top = '<div class="modal-head"><h2>Connected apps</h2><button type="button" class="modal-close" data-action="close-modal" aria-label="Close dialog">×</button></div>';
  let html;
  if(v.confirm) {
    const row=v.rows.find(r=>r.id===v.confirm);
    if(!row) return;
    html='<h3>Disconnect this app connection?</h3><p>'+esc(row.client_id||v.client||'App')+' · '+esc(row.agent_name||v.agent||'Dedicated agent')+' · '+esc(row.id.slice(-8))+
      '</p><p>This stops access and refresh for this connection only. Other connections, the agent and its room work are unchanged.</p>'+
      '<div class="form-row"><button type="button" class="btn btn-ghost" data-action="oauth-grant-cancel"'+(v.busy?' disabled':'')+
      '>Cancel</button><button type="button" class="btn btn-danger" data-action="oauth-grant-execute"'+(v.busy?' disabled':'')+'>Disconnect connection</button></div>';
  } else if(v.loading) html='<p role="status">Reading room connections…</p>';
  else {
    html=v.client||v.agent?'<p><b>'+esc(v.client||'App')+'</b> · '+esc(v.agent||'Dedicated agent')+'</p>':'<p>Each authorization is tied to one dedicated agent in this room.</p>';
    html+=v.rows.map(r=>'<article class="panel"><h3>'+esc(r.agent_name||v.agent||'Dedicated agent')+' · '+esc(r.status)+'</h3><p>App: '+esc(r.client_id||v.client||'App')+'<br>Connection: '+esc(r.id.slice(-8))+'</p>'+
      '<p>Approved: '+esc(fmt(r.issued_at))+'<br>Last refresh: '+esc(fmt(r.last_refreshed_at))+'<br>Inactive deadline: '+esc(fmt(r.idle_expires_at))+
      '<br>Final expiry: '+esc(fmt(r.absolute_expires_at))+'</p>'+
      (['active','pending'].includes(r.status)?'<button type="button" class="btn btn-soft" data-action="oauth-grant-select" data-grant="'+esc(r.id)+'">Disconnect</button>':'')+'</article>').join('');
    if(!v.rows.length && !v.error) html+='<p>No app authorizations in this room.</p>';
    html+='<button class="btn btn-ghost" type="button" data-action="oauth-grant-refresh">Refresh list</button>';
  }
  openModal(top+sub+(v.error?'<p role="alert">'+esc(v.error)+'</p>':'')+(v.notice?'<p role="status">'+esc(v.notice)+'</p>':'')+html,{label:'Connected apps'});
  app.modal.grantState=v;
}
async function load(v) {
  v.loading=true; v.confirm=null; v.error=''; v.rows=[]; paint(v);
  const generation=++v.generation;
  try {
    const data=await api('/oauth-grants',{key:v.key,room:v.room,rejectRedirect:true});
    if(!current(v)||v.generation!==generation)return;
    if(data.room_id!==v.roomId || !Array.isArray(data.connections) || data.connections.some(x=>!grantId(x.id)||x.room_id!==v.roomId))throw Error('Unexpected room response.');
    v.rows=data.connections;v.client=data.client_id;v.agent=data.agent_name;
  } catch {if(!current(v)||v.generation!==generation)return;v.error='Could not verify the connection list. Refresh to try again.';}
  v.loading=false;paint(v);
}
async function revoke(v) {
  if(!current(v)||v.busy||!grantId(v.confirm))return;
  const id=v.confirm; v.busy=true;v.notice='';v.error='';paint(v);
  try {
    const reply=await api('/oauth-grants/'+encodeURIComponent(id)+'/revoke',{method:'POST',key:v.key,room:v.room,body:{confirm_grant_id:id},rejectRedirect:true});
    if(!current(v))return;
    if(reply.id!==id || reply.revoked!==true)throw Error();
    v.notice='Connection disconnected.';v.busy=false;await load(v);
  } catch {
    if(!current(v))return;
    v.busy=false;v.confirm=null;v.rows=[];v.error='Disconnect could not be confirmed. Refresh the list before retrying.';paint(v);
  }
}
export const oauthActions={
 'oauth-connections'(){if(visible())void load({key:app.viewerKey,roomId:app.state.room.id,room:app.state.room.code,viewer:app.state.viewer.id,rows:[],generation:0});},
 'oauth-grant-refresh'(){const v=app.modal?.grantState;if(v&&current(v)&&!v.busy)void load(v);},
 'oauth-grant-select'(el){const v=app.modal?.grantState;const id=el.dataset.grant;if(v&&current(v)&&!v.busy&&v.rows.some(r=>r.id===id&&['active','pending'].includes(r.status))){v.confirm=id;v.notice='';paint(v);}},
 'oauth-grant-cancel'(){const v=app.modal?.grantState;if(v&&current(v)&&!v.busy){v.confirm=null;paint(v);}},
 'oauth-grant-execute'(){const v=app.modal?.grantState;if(v)void revoke(v);}
};
