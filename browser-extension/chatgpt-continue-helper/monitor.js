"use strict";
const P=ContinueCore.PREFIX;
const $=id=>document.getElementById(id);
const call=(command,args={})=>chrome.runtime.sendMessage({type:P+"ui",command,args});
const make=(tag,cls,text)=>{const e=document.createElement(tag);if(cls)e.className=cls;if(text!==undefined)e.textContent=text;return e;};
let busy=false,promptTarget=null;
function openPrompt(view){
  promptTarget={id:view.tab.id,key:view.route.key};
  $("continue-prompt-title").textContent=view.tab.title;
  mountContinuePromptEditor($("continue-prompt-editor"),view.tab,view.route.key,view.binding);
  $("continue-prompt-dialog").showModal();
}
$("continue-prompt-dialog").addEventListener("close",()=>{promptTarget=null;});
async function act(command,args={}){
  if(busy)return;
  busy=true;
  try{const r=await call(command,args);$("dashboard-message").textContent=r?.ok?r.reason||"Updated.":r?.reason||"Action unavailable.";}
  catch{$("dashboard-message").textContent="Extension state unavailable.";}
  finally{busy=false;await refresh();}
}
function button(text,handler,disabled=false){const b=make("button","",text);b.type="button";b.disabled=disabled;b.addEventListener("click",handler);return b;}
function toggle(label,checked,handler){const el=make("label","toggle");const input=make("input");input.type="checkbox";input.checked=checked;input.addEventListener("change",()=>handler(input.checked));el.append(input,make("span","",label));return el;}
function card(view){
  const {tab,binding,live,route,config}=view,id=tab.id;
  const el=make("article","tab-card");
  const head=make("div","tab-head");
  head.append(make("strong","tab-name",tab.title),make("span","tab-badge "+(live.state==="RUNNING"?"on":live.state==="OFF"?"off":"checking"),live.state.replaceAll("_"," ")));
  el.append(head,make("div","tab-detail",route.path),make("div","tab-detail",live.detail));
  const options=make("div","tab-toggles");
  options.append(toggle("Monitor",binding.monitor,value=>act("selection",{tabId:id,routeKey:route.key,patch:{monitor:value}})),
    toggle("Auto Refresh",binding.refresh,value=>act("selection",{tabId:id,routeKey:route.key,patch:{refresh:value}})));
  el.append(options,make("div","tab-detail","Queue: "+view.queue.length+" · Goal: "+(view.goal?"set":"unset")));
  const actions=make("div","tab-actions");
  const disabled=!config.enabled||!binding.monitor;
  for(const [title,command,off] of [["Focus","focus",false],["Wake & check","wake",disabled],["Refresh now","refresh",disabled||view.pending||view.migration],["Continue now","continue",disabled||view.pending||view.migration],["Queue continue","queue-continue",!route.id||view.migration],["Handoff","handoff",disabled||view.pending||view.migration]]){
    actions.append(button(title,()=>act(command,{tabId:id,routeKey:route.key}),off));
  }
  actions.append(button("Continue prompt...",()=>openPrompt(view)));
  if(view.pending||view.migration)actions.append(button("Pause unresolved action",()=>{if(confirm("Pause without replaying this action?"))void act("resolve-held",{tabId:id,routeKey:route.key});}));
  el.append(actions);return el;
}
async function refresh(){
  if(busy)return;
  try{
    const r=await call("list");if(!r?.ok)return;
    $("silent-monitor").checked=r.config.silent;
    const items=r.items.sort((a,b)=>Number(b.binding.monitor)-Number(a.binding.monitor));
    $("summary-total").textContent=items.length;
    $("summary-monitored").textContent=items.filter(v=>v.binding.monitor).length;
    $("summary-running").textContent=items.filter(v=>v.live.state==="RUNNING").length;
    $("summary-attention").textContent=items.filter(v=>["NEEDS_ATTENTION","MANUAL_CHECK","NOT_RESPONDING"].includes(v.live.state)).length;
    $("summary-checked").textContent=new Date().toLocaleTimeString();
    $("empty-state").hidden=items.length>0;
    if(promptTarget){
      const view=items.find(v=>v.tab.id===promptTarget.id&&v.route.key===promptTarget.key);
      if(view)mountContinuePromptEditor($("continue-prompt-editor"),view.tab,view.route.key,view.binding);
      else $("continue-prompt-dialog").close();
    }
    if(!$("tab-list").contains(document.activeElement))$("tab-list").replaceChildren(...items.map(card));
  }catch{$("dashboard-message").textContent="Extension state unavailable.";}
}
$("silent-monitor").addEventListener("change",()=>act("settings",{patch:{silent:$("silent-monitor").checked}}));
$("monitor-all").addEventListener("click",()=>act("select-all",{enabled:true}));
$("monitor-none").addEventListener("click",()=>act("select-all",{enabled:false}));
$("refresh-list").addEventListener("click",async()=>{const r=await call("list");if(r?.ok)await Promise.allSettled(r.items.filter(v=>v.binding.monitor).map(v=>call("check",{tabId:v.tab.id,routeKey:v.route.key})));await refresh();});
void refresh();setInterval(()=>void refresh(),4000);
