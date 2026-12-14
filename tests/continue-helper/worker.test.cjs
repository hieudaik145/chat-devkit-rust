"use strict";
const {test}=require("node:test");
const assert=require("node:assert/strict");
const fs=require("node:fs");
const path=require("node:path");
const vm=require("node:vm");
const {createHash,webcrypto}=require("node:crypto");
const dir=path.resolve(__dirname,"../../browser-extension/chatgpt-continue-helper");
const C=require(path.join(dir,"core.js"));
const P=C.PREFIX;
const sourceId="11111111-1111-4111-8111-111111111111", targetId="22222222-2222-4222-8222-222222222222";
const project="g-p-"+"a".repeat(32);
const home="/c/"+sourceId;
const projectPath="/g/"+project+"-fixture/c/"+sourceId;
const digest=text=>createHash("sha256").update(text.replace(/\s+/g," ").trim()).digest("hex");
const clone=structuredClone;
function event(){const handlers=[];return {addListener(fn){handlers.push(fn);},emit(...args){for(const fn of handlers)fn(...args);}};}
function store(){
  const data={};
  return {data,async get(keys){if(keys===null)return clone(data);if(!Array.isArray(keys))keys=[keys];return clone(Object.fromEntries(keys.filter(k=>k in data).map(k=>[k,data[k]])));},
    async set(values){Object.assign(data,clone(values));},async remove(keys){for(const k of Array.isArray(keys)?keys:[keys])delete data[k];}};
}
function fixture(source=home){
  const local=store(),session=store(),open=new Map(),observed=new Map(),prepared=new Map();
  const clicks=[],creates=[],reloads=[],commands=[],injections=[];
  let nextId=2,context,worker;
  function add(id,url,p={}){
    open.set(id,{id,url:"https://chatgpt.com"+url,title:"Fixture",windowId:1,active:id===1,status:"complete",incognito:false});
    observed.set(id,{ok:true,composer:true,draft:false,attachment:false,generating:false,blocked:false,
      fingerprint:"a1",latestUser:{id:"u1",hash:digest("task")},userCount:1,assistantCount:1,status:C.STATUS.CONTINUE,...p});
  }
  add(1,source);
  function getProbe(id){
    const p=observed.get(id),r=C.route(open.get(id).url);
    return {...clone(p),key:r.key,path:r.path};
  }
  const chrome={
    storage:{local,session}, permissions:{contains:async()=>false},
    tabs:{
      onUpdated:event(),onRemoved:event(),query:async()=>clone([...open.values()]),
      get:async id=>{if(!open.has(id))throw Error("no tab");return clone(open.get(id));},
      update:async(id,patch)=>Object.assign(open.get(id),patch),
      create:async options=>{const id=nextId++;creates.push(clone(options));add(id,new URL(options.url).pathname,{fingerprint:"",latestUser:null,userCount:0,assistantCount:0,status:""});return clone(open.get(id));},
      reload:async id=>reloads.push(id),
      sendMessage:async(id,m)=>{
        const cmd=m.type.slice(P.length),p=getProbe(id);
        if(cmd==="probe")return p;
        if(cmd==="prepare"){
          if(!C.safeComposer(p)||p.key!==m.key||p.fingerprint!==m.fingerprint||p.nativeLimit||m.emptyLanding&&(p.userCount||p.assistantCount))return {ok:false,reason:"unsafe"};
          const receipt={id:m.id,key:m.key,hash:digest(m.text),text:m.text,before:{...p.latestUser,count:p.userCount}};
          prepared.set(id,receipt);observed.get(id).draft=true;
          return {ok:true,hash:receipt.hash,before:receipt.before};
        }
        if(cmd==="verify"){
          const r=prepared.get(id);return r&&r.id===m.id&&r.key===p.key&&!p.attachment&&!p.blocked&&!p.generating?{ok:true,x:5,y:10,hash:r.hash}:{ok:false};
        }
        if(cmd==="project-point")return {ok:true,x:12,y:12};
        return null;
      }
    },
    windows:{update:async()=>{}},
    debugger:{attach:async()=>{},detach:async()=>{},sendCommand:async(target,method,args)=>{
      commands.push([target.tabId,method,args.type||""]);
      if(method==="Input.dispatchMouseEvent"&&args.type==="mouseReleased"){
        const receipt=prepared.get(target.tabId);
        const exists=Object.values(local.data).some(v=>v?.pending?.tabId===target.tabId&&v.pending.hash===receipt?.hash ||
          v?.migration?.targetTabId===target.tabId&&v.migration.navigationDispatched);
        assert.equal(exists,true,"receipt must be durable before click");
        clicks.push({tabId:target.tabId,text:receipt?.text,hash:receipt?.hash});
      }
      return {};
    }},
    scripting:{executeScript:async args=>injections.push(args)},
    alarms:{create:()=>{},onAlarm:event()},
    runtime:{id:"fixture-extension",getURL:s=>"chrome-extension://fixture-extension/"+s,getManifest:()=>({version:"1.0.0"}),onMessage:event(),onStartup:event(),sendNativeMessage:async()=>({ok:true})}
  };
  function boot(){
    context=vm.createContext({chrome,URL,TextEncoder,crypto:webcrypto,setTimeout,clearTimeout,console,
      fetch:async url=>{const s=fs.readFileSync(path.join(dir,new URL(url).pathname),"utf8");return {ok:true,text:async()=>s,json:async()=>JSON.parse(s)};}});
    context.importScripts=file=>vm.runInContext(fs.readFileSync(path.join(dir,file),"utf8"),context);
    vm.runInContext(fs.readFileSync(path.join(dir,"background.js"),"utf8"),context);
    worker=vm.runInContext("({ui,tick,processTab,threadState,cacheRecent})",context);
    return worker;
  }
  boot();
  const key=id=>C.route(open.get(id).url).key;
  const ui=(cmd,id=1,args={})=>worker.ui(cmd,{tabId:id,routeKey:key(id),...args});
  const thread=id=>local.data[P+"thread:"+key(id)];
  const select=async id=>{await worker.ui("settings",{patch:{enabled:true}});return ui("selection",id,{patch:{monitor:true}});};
  const tick=(id=1,manual="")=>worker.tick(id,manual,key(id));
  function update(id,patch){Object.assign(observed.get(id),patch);}
  function navigate(id,url,patch={}){open.get(id).url="https://chatgpt.com"+url;update(id,patch);}
  function receipt(id,patch={}){
    const r=prepared.get(id);assert.ok(r);
    update(id,{draft:false,status:"",latestUser:{id:"receipt-"+r.id,hash:r.hash},userCount:(r.before.count||0)+1,
      fingerprint:"user-"+r.id,...patch});
  }
  const ready=()=>vm.runInContext("startupReady",context);
  return {local,session,open,observed,prepared,clicks,creates,reloads,commands,injections,chrome,boot,ui,thread,select,tick,update,navigate,receipt,add,key,ready};
}
test("opt-in selection, duplicate conversation refusal, stale UI route",async()=>{
  const f=fixture();
  await f.tick();assert.equal(f.clicks.length,0);
  await f.select(1);f.add(2,home);
  assert.equal((await f.ui("selection",2,{patch:{monitor:true}})).ok,false);
  assert.equal((await f.ui("continue",1,{routeKey:"wrong"})).ok,false);
  f.navigate(1,"/c/"+targetId);
  assert.equal((await f.ui("view")).binding.monitor,false);
});
test("continuation is one-shot across worker reload and requires a matching receipt",async()=>{
  const f=fixture();await f.select(1);
  await f.tick();assert.equal(f.clicks.length,1);assert.ok(f.thread(1).pending);
  f.boot();await f.tick();assert.equal(f.clicks.length,1);assert.equal(f.thread(1).count,0);
  f.update(1,{draft:false});await f.tick();assert.ok(f.thread(1).pending);
  f.receipt(1);await f.tick();assert.equal(f.thread(1).pending,null);assert.equal(f.thread(1).count,1);
  await f.tick();assert.equal(f.clicks.length,1);
});
test("draft, attachment, generating, approval and delivery timeout do not send",async()=>{
  const f=fixture();await f.select(1);
  for(const field of ["draft","attachment","generating","blocked","deliveryAmbiguous"]){
    f.update(1,{[field]:true});await f.tick();f.update(1,{[field]:false});
  }
  assert.equal(f.clicks.length,0);
});
test("goal review and queued prompt only advance after actual new user receipts",async()=>{
  const f=fixture();await f.select(1);
  await f.ui("goal-save",1,{text:"Check the goal"});await f.ui("queue-add",1,{text:"next task"});
  f.update(1,{status:C.STATUS.READY});await f.tick();
  assert.match(f.clicks[0].text,/Check the goal/);assert.equal(f.thread(1).queue.length,1);
  f.receipt(1);await f.tick();assert.equal(f.thread(1).goalReviewed,true);
  f.update(1,{status:C.STATUS.READY,fingerprint:"review-ready",assistantCount:2});await f.tick();
  assert.equal(f.clicks[1].text,"next task");assert.equal(f.thread(1).queue.length,1);
  f.receipt(1);await f.tick();assert.equal(f.thread(1).queue.length,0);assert.equal(f.thread(1).goalReviewed,false);
});
test("native length limit opens one new home chat, never sends to exhausted source",async()=>{
  const f=fixture();await f.select(1);
  await f.ui("goal-save",1,{text:"finish"});await f.ui("queue-add",1,{text:"next"});
  f.update(1,{nativeLimit:true,composer:false,status:"",recent:C.recentPairs([{role:"user",text:"task"},{role:"assistant",text:"progress"}])});
  await f.tick();assert.equal(f.creates.length,1);assert.equal(f.creates[0].active,false);assert.equal(f.clicks.length,0);
  await f.tick();assert.equal(f.creates.length,1);
  f.update(2,{draft:true});await f.tick(2);assert.equal(f.clicks.length,0);
  f.update(2,{draft:false});await f.tick(2);assert.equal(f.clicks.length,1);assert.equal(f.clicks[0].tabId,2);
  assert.match(f.clicks[0].text,/progress/);assert.equal(f.thread(1).queue.length,1);
  f.navigate(2,"/c/"+targetId);f.receipt(2);await f.tick(2);
  assert.equal(f.thread(1).migration,null);assert.equal(f.thread(1).queue.length,0);
  assert.equal(f.thread(2).queue.length,1);assert.equal(f.thread(2).goal,"finish");
  assert.equal((await f.ui("view",1)).binding.monitor,false);assert.equal((await f.ui("view",2)).binding.monitor,true);
});
test("project handoff verifies project navigation and only sends on same project landing",async()=>{
  const f=fixture(projectPath);await f.select(1);
  f.update(1,{nativeLimit:true,composer:false,recent:C.recentPairs([{role:"user",text:"task"},{role:"assistant",text:"progress"}])});
  await f.tick();assert.match(f.creates[0].url,/\/g\//);
  await f.tick(2);assert.equal(f.clicks.length,1);assert.equal(f.clicks[0].text,undefined);
  await f.tick(2);assert.equal(f.clicks.length,1);
  f.navigate(2,"/");await f.tick(2);assert.equal(f.clicks.length,1);
  f.navigate(2,C.route(projectPath).landing,{fingerprint:"",latestUser:null,userCount:0,assistantCount:0});
  await f.tick(2);assert.equal(f.clicks.length,2);
  f.navigate(2,"/g/"+project+"-fixture/c/"+targetId);f.receipt(2);await f.tick(2);
  assert.equal(f.thread(1).migration,null);assert.equal((await f.ui("view",2)).binding.monitor,true);
});
test("manual handoff requests summary once and opens only after confirmed matching response",async()=>{
  const f=fixture();await f.select(1);
  await f.tick(1,"handoff");assert.equal(f.clicks.length,1);assert.match(f.clicks[0].text,/CONTINUE_HELPER_HANDOFF_READY:/);
  await f.tick();assert.equal(f.creates.length,0);assert.equal(f.clicks.length,1);
  f.receipt(1);await f.tick();assert.equal(f.thread(1).migration.phase,"source-wait");
  f.update(1,{handoff:"Verified summary",status:"",fingerprint:"summary-ready",assistantCount:2});
  await f.tick();assert.equal(f.creates.length,1);
  await f.tick(2);assert.match(f.clicks[1].text,/^Verified summary/);assert.match(f.clicks[1].text,/CONTINUE_HELPER_STATUS:/);
});
test("browser restart holds unresolved dispatch; explicit pause preserves a held queue item",async()=>{
  const f=fixture();await f.select(1);
  await f.ui("queue-add",1,{text:"next"});f.update(1,{status:C.STATUS.READY});await f.tick();
  f.chrome.runtime.onStartup.emit();await f.ready();
  assert.equal(f.thread(1).pending.paused,true);assert.equal((await f.ui("view")).binding.monitor,false);
  await f.select(1);f.receipt(1);await f.tick();assert.equal(f.clicks.length,1);assert.ok(f.thread(1).pending);
  await f.ui("resolve-held");assert.equal(f.thread(1).pending,null);assert.equal(f.thread(1).queue[0].held,true);
  await f.select(1);f.update(1,{status:C.STATUS.READY,fingerprint:"new-ready"});await f.tick();
  assert.equal(f.clicks.length,1);
});
test("recent cache is independent opt-in and clearable",async()=>{
  const f=fixture();f.update(1,{recent:C.recentPairs([{role:"user",text:"task"},{role:"assistant",text:"answer"}])});
  await f.tick();assert.equal(Object.keys(f.local.data).some(k=>k.startsWith(P+"recent:")),false);
  await f.ui("settings",1,{patch:{captureRecent:true}});await f.tick();
  assert.equal((await f.ui("view")).recent,1);assert.equal(f.clicks.length,0);
  await f.ui("settings",1,{patch:{captureRecent:false}});await f.ui("clear-cache");
  assert.equal((await f.ui("view")).recent,0);
});
test("safe manual refresh and silent refresh guard",async()=>{
  const f=fixture();await f.select(1);
  f.update(1,{status:"",draft:true});await f.tick(1,"refresh");assert.equal(f.reloads.length,0);
  f.update(1,{draft:false});await f.tick(1,"refresh");assert.equal(f.reloads.length,1);
  await f.ui("selection",1,{patch:{refresh:true}});await f.ui("settings",1,{patch:{autoRefresh:true,silent:true,refreshMinutes:1}});
  f.local.data[P+"tab:1"].lastRefresh=Date.now()-120000;
  await f.tick();assert.equal(f.reloads.length,1);
  f.open.get(1).active=false;f.update(1,{loadError:true});await f.tick();
  assert.equal(f.reloads.length,2);
});
test("bundled review pack has five generic prompts and duplicate additions are suppressed",async()=>{
  const f=fixture();const v=await f.ui("view");assert.equal(v.packs[0].count,5);
  await f.ui("pack-add",1,{packId:v.packs[0].id});await f.ui("pack-add",1,{packId:v.packs[0].id});
  assert.equal(f.thread(1).queue.length,5);
  assert.equal(f.thread(1).queue.every(x=>x.text.includes("CONTINUE_HELPER_STATUS:")),true);
});

test("custom continuation is tab-local, hot-updated, persisted and reset without replay",async()=>{
  const f=fixture();await f.select(1);
  f.add(2,"/c/"+targetId);await f.select(2);
  const set=async(id,patch)=>f.ui("selection",id,{patch});
  const a="  Ti\u1ebfp t\u1ee5c A\n\u4e0b\u4e00\u6b65  ",b="Continue B";
  assert.equal((await set(1,{useCustomContinuePrompt:true,customContinuePrompt:a})).ok,true);
  assert.equal((await set(2,{useCustomContinuePrompt:true,customContinuePrompt:b})).ok,true);
  await f.tick(1);await f.tick(2);
  assert.deepEqual(f.clicks.map(x=>x.text),[a.trim(),b]);
  await set(1,{customContinuePrompt:"Changed A"});
  await f.tick(1);assert.equal(f.clicks.length,2);
  f.boot();await f.ready();
  assert.equal((await f.ui("view",1)).binding.customContinuePrompt,"Changed A");
  f.receipt(1);await f.tick(1);
  f.update(1,{status:C.STATUS.CONTINUE,fingerprint:"next-a"});await f.tick(1);
  assert.equal(f.clicks.at(-1).text,"Changed A");
  f.receipt(1);await f.tick(1);
  await set(1,{useCustomContinuePrompt:false});
  assert.equal((await f.ui("view",1)).binding.customContinuePrompt,"Changed A");
  f.update(1,{status:C.STATUS.CONTINUE,fingerprint:"disabled-a"});await f.tick(1);
  assert.equal(f.clicks.at(-1).text,C.CONTINUATION);
  f.receipt(1);await f.tick(1);
  await set(1,{useCustomContinuePrompt:true,customContinuePrompt:" \n "});
  f.update(1,{status:C.STATUS.CONTINUE,fingerprint:"blank-a"});await f.tick(1);
  assert.equal(f.clicks.at(-1).text,C.CONTINUATION);
  await set(1,{useCustomContinuePrompt:false,customContinuePrompt:""});
  const reset=(await f.ui("view",1)).binding;
  assert.equal(reset.useCustomContinuePrompt,false);assert.equal(reset.customContinuePrompt,"");
  assert.equal((await f.ui("view",2)).binding.customContinuePrompt,b);
  assert.equal((await set(1,{customContinuePrompt:"x".repeat(C.MAX_PROMPT_CHARS+1)})).ok,false);
});
test("custom prompt follows first landing binding but not a changed existing conversation",async()=>{
  const f=fixture("/");await f.select(1);
  await f.ui("selection",1,{patch:{useCustomContinuePrompt:true,customContinuePrompt:"Landing prompt"}});
  f.navigate(1,home);
  assert.equal((await f.ui("view",1)).binding.customContinuePrompt,"Landing prompt");
  const oldKey=f.key(1);f.navigate(1,"/c/"+targetId);
  assert.equal((await f.ui("selection",1,{routeKey:oldKey,patch:{customContinuePrompt:"Stale editor"}})).ok,false);
  const next=(await f.ui("view",1)).binding;
  assert.equal(next.monitor,false);assert.equal(next.useCustomContinuePrompt,false);assert.equal(next.customContinuePrompt,"");
});
test("assistant limit requests a verified summary once, transfers latest custom setting and continues in new chat",async()=>{
  const f=fixture();await f.select(1);
  await f.ui("selection",1,{patch:{refresh:true,useCustomContinuePrompt:true,customContinuePrompt:"Migration A"}});
  f.update(1,{unverifiedLimit:true,status:"",fingerprint:"assistant-limit"});
  await f.tick();assert.equal(f.clicks.length,1);assert.equal(f.creates.length,0);
  assert.match(f.clicks[0].text,/CONTINUE_HELPER_HANDOFF_READY:/);
  assert.equal(f.thread(1).migration.trigger,"unverified");assert.equal(f.thread(1).pending.kind,"source-handoff");
  f.boot();await f.tick();assert.equal(f.clicks.length,1);
  f.receipt(1,{unverifiedLimit:false});await f.tick();
  assert.equal(f.thread(1).migration.phase,"source-wait");
  await f.tick();assert.equal(f.creates.length,0);
  f.update(1,{handoff:"Verified simulated handoff",fingerprint:"summary-ready",assistantCount:2});
  await f.tick();assert.equal(f.creates.length,1);
  await f.tick();assert.equal(f.creates.length,1);
  await f.tick(2);assert.equal(f.clicks.length,2);assert.match(f.clicks[1].text,/^Verified simulated handoff/);
  await f.ui("selection",1,{patch:{customContinuePrompt:"Migration B"}});
  f.navigate(2,"/c/"+targetId);f.receipt(2);await f.tick(2);
  const dest=(await f.ui("view",2)).binding,src=(await f.ui("view",1)).binding;
  assert.equal(dest.monitor,true);assert.equal(dest.refresh,true);assert.equal(dest.useCustomContinuePrompt,true);
  assert.equal(dest.customContinuePrompt,"Migration B");assert.equal(src.monitor,false);
  f.update(2,{status:C.STATUS.CONTINUE,fingerprint:"target-ready"});await f.tick(2);
  assert.equal(f.clicks.at(-1).text,"Migration B");assert.equal(f.clicks.length,3);
  await f.tick(2);assert.equal(f.clicks.length,3);assert.equal(f.creates.length,1);
});
test("native fallback also transfers disabled saved prompt without sending to source",async()=>{
  const f=fixture();await f.select(1);
  await f.ui("selection",1,{patch:{useCustomContinuePrompt:false,customContinuePrompt:"Retained but disabled"}});
  f.update(1,{nativeLimit:true,composer:false,status:"",recent:C.recentPairs([{role:"user",text:"task"},{role:"assistant",text:"progress"}])});
  await f.tick();assert.equal(f.clicks.length,0);assert.equal(f.creates.length,1);
  await f.tick(2);f.navigate(2,"/c/"+targetId);f.receipt(2);await f.tick(2);
  const dest=(await f.ui("view",2)).binding;
  assert.equal(dest.useCustomContinuePrompt,false);assert.equal(dest.customContinuePrompt,"Retained but disabled");
  f.update(2,{status:C.STATUS.CONTINUE,fingerprint:"target-ready"});await f.tick(2);
  assert.equal(f.clicks.at(-1).text,C.CONTINUATION);
});
test("unverified migration guards and ambiguous handoff preserve draft and never replay",async()=>{
  for(const flag of ["draft","attachment","generating","blocked","deliveryAmbiguous"]){
    const f=fixture();await f.select(1);
    f.update(1,{unverifiedLimit:true,status:"",[flag]:true});
    await f.tick();assert.equal(f.clicks.length,0);assert.equal(f.creates.length,0);
  }
  const f=fixture();await f.select(1);
  f.update(1,{unverifiedLimit:true,status:"",fingerprint:"assistant-limit",recent:C.recentPairs([{role:"user",text:"task"},{role:"assistant",text:"notice"}])});
  await f.tick();assert.equal(f.clicks.length,1);
  f.update(1,{draft:false});await f.tick();await f.tick();
  assert.equal(f.creates.length,0);assert.equal(f.clicks.length,1);assert.ok(f.thread(1).pending);
});
