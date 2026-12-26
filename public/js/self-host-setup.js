import {saveConnection} from './store.js';
const form=document.querySelector('#setup'), status=document.querySelector('#status'), button=form.querySelector('button');
try{form.elements.timezone.value=Intl.DateTimeFormat().resolvedOptions().timeZone||'UTC';}catch{}
form.addEventListener('submit',async e=>{
 e.preventDefault();button.disabled=true;status.textContent='Creating your private workspace…';
 try{
  const request=Object.fromEntries(new FormData(form));request.code=request.code.trim();
  const response=await fetch('/api/v1/self-host/setup',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(request),cache:'no-store',redirect:'error'});
  const data=await response.json();
  if(!response.ok)throw Error(data.error||'Setup could not be completed.');
  if(typeof data.room_code!=='string'||typeof data.api_key!=='string')throw Error('Setup response incomplete.');
  form.reset();
  saveConnection({room:data.room_code,key:data.api_key},{remember:'tab'});
  status.textContent='Workspace created. Opening Chats…';
  location.replace('/');
 }catch(err){
  status.textContent=err.message||'Setup interrupted. Check the private owner-access.json receipt before retrying.';
  button.disabled=false;
 }
});