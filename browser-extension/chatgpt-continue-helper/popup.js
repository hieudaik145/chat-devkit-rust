"use strict";
const P=ContinueCore.PREFIX;
const $=id=>document.getElementById(id);
let currentId=null,current=null,busy=false,refreshing=false;
const call=(command,args={})=>chrome.runtime.sendMessage({type:P+"ui",command,args:{tabId:currentId,routeKey:current?.route?.key,...args}});
const label=(id,value)=>{const e=$(id);if(e)e.textContent=String(value??"—");};
function badge(id,state){
  const e=$(id);if(!e)return;
  const value=String(state||"OFF");e.textContent=value.replaceAll("_"," ");
  const cls={OFF:"off",WATCHING:"on",RUNNING:"on",SENDING:"checking",RECOVERING:"checking",CHECKING:"checking",MANUAL_CHECK:"attention",NEEDS_ATTENTION:"attention",NOT_RESPONDING:"attention"};
  const base=id==="live-status-badge"?"live-status-badge":id==="status"?"status":"tab-badge";
  e.className=base+" "+(cls[value]||"on");
}
function inputValue(id,value){const e=$(id);if(e&&document.activeElement!==e)e.value=String(value??"");}
function checked(id,value){const e=$(id);if(e)e.checked=value===true;}
function make(tag,cls,text){const e=document.createElement(tag);if(cls)e.className=cls;if(text!==undefined)e.textContent=text;return e;}
function actionButton(text,handler,disabled=false){
  const e=make("button","",text);e.type="button";e.disabled=disabled;e.addEventListener("click",handler);return e;
}
function renderQueue(items,canEdit,pending,migration){
  const container=$("queue-list");
  if(container.contains(document.activeElement))return;
  container.replaceChildren();
  for(const [i,item] of items.entries()){
    const row=make("div","queue-item");
    const title=make("div","queue-item-head",(i+1)+". "+(item.title||"Prompt")+(item.held?" · HELD":""));
    const text=make("textarea","");text.rows=3;text.value=item.text;text.readOnly=!canEdit||pending||migration;
    const controls=make("div","queue-actions");
    controls.append(actionButton("Save",()=>perform("queue-edit",{itemId:item.id,text:text.value}),!canEdit||pending||migration),
      actionButton("Delete",()=>perform("queue-delete",{itemId:item.id}),!canEdit||pending||migration));
    row.append(title,text,controls);container.append(row);
  }
  $("queue-empty").hidden=items.length>0;
}
function render(view){
  current=view;
  const cfg=view.config,selected=Boolean(view.tab),hasThread=Boolean(view.route?.id);
  checked("enabled",cfg.enabled);checked("silent-monitor",cfg.silent);checked("auto-refresh-enabled",cfg.autoRefresh);
  inputValue("auto-refresh-minutes",cfg.refreshMinutes);inputValue("max-auto-continues",cfg.maxContinues);
  checked("capture-recent",cfg.captureRecent);checked("diagnostics-enabled",cfg.diagnostics);
  checked("monitor-this-tab",view.binding.monitor);checked("refresh-this-tab",view.binding.refresh);
  mountContinuePromptEditor($("continue-prompt-editor"),view.tab,view.route?.key,view.binding);
  badge("status",cfg.enabled?"ON":"OFF");
  badge("tab-state-badge",view.binding.monitor?"ON":"OFF");
  label("current-tab-name",view.tab?.title||"Select a supported ChatGPT tab");
  badge("live-status-badge",view.live.state);label("live-status-detail",view.live.detail);
  label("live-checked-at",view.live.checkedAt?new Date(view.live.checkedAt).toLocaleTimeString():"Waiting for check");
  label("live-renderer",["MANUAL_CHECK","NOT_RESPONDING"].includes(view.live.state)?"Unavailable":view.live.state==="OFF"?"—":"Observed");
  label("live-lifecycle",view.migration?"HANDOFF":view.pending?"PENDING":view.binding.monitor?"MONITOR":"OFF");
  label("live-probe",view.live.probe||"—");
  label("live-goal",view.goal?(view.goalReviewed?"REVIEW SENT":"SET"):"UNSET");
  label("live-queue",view.queue.length);
  label("live-watchdog",cfg.enabled?"30 s":"—");
  label("live-refresh",view.nextRefresh?new Date(view.nextRefresh).toLocaleTimeString():"—");
  label("recent-count",view.recent+" completed exchange(s) cached");
  badge("goal-state-badge",view.goal?(view.goalReviewed?"REVIEW SENT":"SET"):"UNSET");
  label("goal-context",view.route?.id?"Current conversation":"Open an existing conversation");
  inputValue("goal-prompt",view.goal);
  label("goal-trace",view.goalTrace.map(t=>new Date(t.at).toLocaleTimeString()+" "+t.event).join("\n")||"No Goal Gate events yet.");
  label("queue-context",view.route?.id?"Current conversation":"Open an existing conversation");
  badge("queue-count",view.queue.length+" queued");
  for(const id of ["monitor-this-tab","refresh-this-tab"])$(id).disabled=!selected;
  for(const id of ["manual-wake-check","manual-refresh-now","manual-continue-now","manual-handoff-new-chat"])$(id).disabled=!selected||!cfg.enabled||!view.binding.monitor||view.pending||view.migration;
  $("manual-wake-check").disabled=!selected||!cfg.enabled||!view.binding.monitor;
  $("manual-queue-continuation").disabled=!hasThread||view.migration;
  for(const id of ["goal-save","goal-clear","queue-add"])$(id).disabled=!hasThread||view.migration||view.pending;
  $("resolve-held").hidden=!(view.pending||view.migration);
  renderQueue(view.queue,hasThread,view.pending,view.migration);
  const packs=$("queue-preset-list");
  if(!packs.contains(document.activeElement)){
    packs.replaceChildren();
    for(const pack of view.packs||[])packs.append(actionButton(pack.title+" ("+pack.count+")",()=>perform("pack-add",{packId:pack.id}),!hasThread||view.migration));
  }
}
async function refresh(){
  if(refreshing||busy)return;
  refreshing=true;
  try{
    const active=(await chrome.tabs.query({active:true,currentWindow:true}))[0];
    currentId=active?.id??null;
    const view=await call("view");
    if(view?.ok)render(view);
    const list=await call("list");
    if(list?.ok)label("tab-summary",list.items.filter(t=>t.binding.monitor).length+" ChatGPT tabs selected");
  }catch{label("manual-action-status","Extension state unavailable.");}
  finally{refreshing=false;}
}
async function perform(command,args={}){
  if(busy)return;
  busy=true;
  try{
    const r=await call(command,args);
    label("manual-action-status",r?.ok?(r.reason||"Updated."):(r?.reason||"Action unavailable."));
  }catch{label("manual-action-status","Action failed; inspect extension status.");}
  finally{busy=false;await refresh();}
}
const configKeys={"enabled":"enabled","silent-monitor":"silent","auto-refresh-enabled":"autoRefresh","capture-recent":"captureRecent"};
for(const [id,key] of Object.entries(configKeys))$(id).addEventListener("change",()=>perform("settings",{patch:{[key]:$(id).checked}}));
for(const [id,key] of [["auto-refresh-minutes","refreshMinutes"],["max-auto-continues","maxContinues"]])$(id).addEventListener("change",()=>perform("settings",{patch:{[key]:Number($(id).value)}}));
for(const [id,key] of [["monitor-this-tab","monitor"],["refresh-this-tab","refresh"]])$(id).addEventListener("change",()=>perform("selection",{patch:{[key]:$(id).checked}}));
for(const [id,command] of [["manual-wake-check","wake"],["manual-refresh-now","refresh"],["manual-continue-now","continue"],["manual-queue-continuation","queue-continue"],["manual-handoff-new-chat","handoff"]])$(id).addEventListener("click",()=>perform(command));
$("open-tab-monitor").addEventListener("click",()=>chrome.tabs.create({url:chrome.runtime.getURL("monitor.html")}));
$("monitor-all").addEventListener("click",()=>perform("select-all",{enabled:true}));
$("monitor-none").addEventListener("click",()=>perform("select-all",{enabled:false}));
$("goal-save").addEventListener("click",()=>perform("goal-save",{text:$("goal-prompt").value}));
$("goal-clear").addEventListener("click",()=>perform("goal-save",{text:""}));
$("queue-add").addEventListener("click",async()=>{const e=$("queue-new-prompt"),text=e.value;await perform("queue-add",{text});if(current?.queue.some(q=>q.text===text.trim()))e.value="";});
$("clear-recent").addEventListener("click",()=>{if(confirm("Clear all locally cached recent exchanges?"))void perform("clear-cache");});
$("resolve-held").addEventListener("click",()=>{if(confirm("Pause this unresolved action without replaying it? Inspect the old and new chats and any held queue item before enabling monitoring again."))void perform("resolve-held");});
async function diagnostics(){
  try{const r=await call("diagnostics");label("diagnostic-log-detail",r?.ok?"Local log host connected.":r?.reason||"Disabled");label("diagnostic-log-path",r?.path||"");}
  catch{label("diagnostic-log-detail","Native log host unavailable.");}
}
$("diagnostics-enabled").addEventListener("change",async()=>{
  const enabled=$("diagnostics-enabled").checked;
  if(enabled && !await chrome.permissions.request({permissions:["nativeMessaging"]})){$("diagnostics-enabled").checked=false;return;}
  await perform("settings",{patch:{diagnostics:enabled}});await diagnostics();
});
$("diagnostics-check").addEventListener("click",()=>void diagnostics());
void refresh().then(diagnostics);
setInterval(()=>void refresh(),2000);
