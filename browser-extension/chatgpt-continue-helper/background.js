"use strict";
importScripts("core.js");
const C = ContinueCore;
const P = C.PREFIX;
const SETTINGS = P+"settings";
const B = id => P+"tab:"+id;
const T = key => P+"thread:"+key;
const R = key => P+"recent:"+key;
const L = id => P+"live:"+id;
const HOST = "org.chatdevkit.continue_helper_logger";
const WATCHDOG = P+"watchdog";
const locks = new Map(), ticks = new Map();
let startupReady=Promise.resolve();
const delay = ms => new Promise(resolve=>setTimeout(resolve,ms));
const storage = chrome.storage.local;
const get = async key => (await storage.get(key))[key];
const put = (key,value) => storage.set({[key]:value});
const config = async () => C.settings(await get(SETTINGS));
const threadState = async key => ({...C.emptyThread(),...(await get(T(key)) || {})});
function serial(key, fn) {
  const previous = locks.get(key) || Promise.resolve();
  const result = previous.catch(()=>{}).then(fn);
  const tail = result.catch(()=>{});
  locks.set(key,tail);
  tail.finally(()=>{if(locks.get(key)===tail)locks.delete(key);});
  return result;
}
async function validTab(id) {
  try {
    const tab=await chrome.tabs.get(id), route=C.route(tab.url);
    return !tab.incognito && route ? {tab,route} : null;
  } catch { return null; }
}
async function tabs() {
  return (await chrome.tabs.query({url:"https://chatgpt.com/*"})).filter(t=>!t.incognito && C.route(t.url));
}
async function binding(tab,route) {
  const old=await get(B(tab.id)), next=C.bindingNext(old,route);
  if (old && !next) await storage.remove(B(tab.id));
  else if (next && (old.key!==next.key || old.path!==next.path)) await put(B(tab.id),next);
  return {...(next || {monitor:false,refresh:false,key:route.key,path:route.path}),
    ...C.continuePromptSettings(next)};
}
async function selected(id,key,monitor=true) {
  const current=await validTab(id);
  if (!current || current.route.key!==key || !(await config()).enabled) return false;
  const b=await binding(current.tab,current.route);
  return monitor ? b.monitor===true : b.refresh===true || b.monitor===true;
}
async function setSelection(tabId,patch,expectedKey=null) {
  const current=await validTab(tabId);
  if(!current || expectedKey&&current.route.key!==expectedKey) return {ok:false,reason:"unsupported-or-changed-tab"};
  return serial("selection",async()=>{
    if(!C.same((await validTab(tabId))?.route,current.route))return {ok:false,reason:"route-changed"};
    const previous=await binding(current.tab,current.route);
    if(patch.monitor===true) {
      for(const tab of await tabs()) {
        if(tab.id===tabId || !C.same(C.route(tab.url),current.route)) continue;
        if((await binding(tab,C.route(tab.url))).monitor) return {ok:false,reason:"conversation-already-monitored-in-another-tab"};
      }
    }
    const next={...previous,key:current.route.key,path:current.route.path};
    for(const key of ["monitor","refresh","useCustomContinuePrompt"]) if(typeof patch[key]==="boolean") next[key]=patch[key];
    if(Object.hasOwn(patch,"customContinuePrompt")) {
      if(typeof patch.customContinuePrompt!=="string" || patch.customContinuePrompt.length>C.MAX_PROMPT_CHARS)
        return {ok:false,reason:"invalid-continue-prompt"};
      next.customContinuePrompt=patch.customContinuePrompt;
    }
    if(!next.lastRefresh)next.lastRefresh=Date.now();
    await put(B(tabId),next);
    return {ok:true,binding:next};
  });
}
async function deadline(promise,ms=2200) {
  let timer;
  try { return await Promise.race([promise,new Promise((_,reject)=>{timer=setTimeout(()=>reject(Error("renderer-timeout")),ms);})]); }
  finally { clearTimeout(timer); }
}
async function message(tabId,command,args={},ms=2200) {
  try { return await deadline(chrome.tabs.sendMessage(tabId,{type:P+command,...args},{frameId:0}),ms); }
  catch { return null; }
}
async function probe(tab,options={},repair=false) {
  let out=await message(tab.id,"probe",options);
  if(out?.ok) return out;
  if(out?.reason==="conversation-dom-transition") {
    await delay(500);
    out=await message(tab.id,"probe",options);
    if(out) return out;
  }
  if(repair && !out) {
    // Rebind only our packaged isolated-world script in the verified tab.
    const current=await validTab(tab.id);
    if(current && C.same(current.route,C.route(tab.url)) && current.tab.status==="complete") {
      try { await deadline(chrome.scripting.executeScript({target:{tabId:tab.id},files:["core.js","content.js"]}),2500); } catch {}
      out=await message(tab.id,"probe",options);
      if(out?.ok) return out;
    }
  }
  return {ok:false,reason:out?.reason || "renderer-unavailable"};
}
async function live(id,state,detail,extra={}) {
  const value={state,detail,checkedAt:Date.now(),...extra};
  await chrome.storage.session.set({[L(id)]:value}).catch(()=>{});
  return value;
}
async function diagnostic(event,tabId,state="") {
  try {
    if(!(await config()).diagnostics || !(await chrome.permissions.contains({permissions:["nativeMessaging"]})))return;
    // Fixed metadata only: never send prompts, responses, drafts, tokens or arbitrary errors.
    await deadline(chrome.runtime.sendNativeMessage(HOST,{type:"append",events:[
      {ts:new Date().toISOString(),extensionVersion:chrome.runtime.getManifest().version,event,tabId:Number.isInteger(tabId)?tabId:null,state}
    ]}),2000);
  } catch {}
}
async function cacheRecent(route,observed) {
  if(!route?.id || !observed?.rows?.length || !(await config()).captureRecent)return;
  return serial("recent-cache",async()=>{
    if(!(await config()).captureRecent)return;
    const old=await get(R(route.key));
    const merged=C.mergeRecent(old?.rows,observed.rows);
    merged.truncated ||= Boolean(observed.truncated);
    const value={...merged,path:route.path,at:Date.now()};
    const all=await storage.get(null);
    const others=Object.entries(all).filter(([k])=>k.startsWith(P+"recent:") && k!==R(route.key)).sort((a,b)=>b[1].at-a[1].at);
    let used=new TextEncoder().encode(JSON.stringify(value)).length;
    const remove=[];
    for(const [i,[k,v]] of others.entries()) {
      used+=new TextEncoder().encode(JSON.stringify(v)).length;
      if(used>3*1024*1024 || i>=15)remove.push(k);
    }
    if(remove.length)await storage.remove(remove);
    await put(R(route.key),value);
  });
}
async function sourceStillAllowed(m) {
  return selected(m.sourceTabId,m.sourceKey);
}
async function click(tabId,p) {
  const params={x:p.x,y:p.y,button:"left",clickCount:1};
  await chrome.debugger.sendCommand({tabId},"Input.dispatchMouseEvent",{type:"mousePressed",...params});
  await chrome.debugger.sendCommand({tabId},"Input.dispatchMouseEvent",{type:"mouseReleased",...params});
}
async function wake(tabId,foreground=false) {
  const current=await validTab(tabId);
  if(!current)return false;
  if(foreground) {
    await chrome.windows.update(current.tab.windowId,{focused:true}).catch(()=>{});
    await chrome.tabs.update(tabId,{active:true}).catch(()=>{});
  }
  const target={tabId};
  let attached=false;
  try {
    await chrome.debugger.attach(target,"1.3"); attached=true;
    if(!C.same((await validTab(tabId))?.route,current.route))return false;
    // Use browser lifecycle recovery only; never emulate user presence or idle state.
    await chrome.debugger.sendCommand(target,"Page.setWebLifecycleState",{state:"active"});
    return true;
  } catch { return false; }
  finally { if(attached)await chrome.debugger.detach(target).catch(()=>{}); }
}

// All automatic/manual sends use this single, one-shot dispatch lane.
// Receipt is durable BEFORE the trusted click. Ambiguous outcomes are held.
async function dispatch(tab,route,owner,thread,action,observed,mayAct) {
  if(thread.pending || !(await mayAct()))return {ok:false,reason:"not-authorized-or-pending"};
  const target={tabId:tab.id},id=crypto.randomUUID();
  let attached=false,attempted=false;
  try {
    await chrome.debugger.attach(target,"1.3"); attached=true;
    if(!(await mayAct()) || !C.same((await validTab(tab.id))?.route,route))return {ok:false,reason:"selection-or-route-changed"};
    const prepared=await message(tab.id,"prepare",{
      id,key:route.key,fingerprint:observed.fingerprint,text:action.text,
      emptyLanding:action.kind==="target-handoff"
    },4000);
    if(!prepared?.ok)return {ok:false,reason:prepared?.reason || "prepare-unconfirmed"};
    let point=null;
    for(let i=0;i<8;i++) {
      point=await message(tab.id,"verify",{id,key:route.key},1500);
      if(point?.ok)break;
      if(point?.reason!=="send-control-not-ready")break;
      await delay(150);
    }
    if(!point?.ok || point.hash!==prepared.hash || !(await mayAct()))return {ok:false,reason:point?.reason || "send-not-ready"};
    const pending={id,kind:action.kind,itemId:action.itemId || "",tabId:tab.id,routeKey:route.key,
      hash:prepared.hash,before:prepared.before,trigger:observed.fingerprint,at:Date.now()};
    thread.pending=pending;
    await put(T(owner),thread);
    attempted=true;
    // Recheck the exact composer and current permission after persistence.
    if(!(await mayAct()) || !C.same((await validTab(tab.id))?.route,route))return {ok:false,reason:"dispatch-held-after-final-check"};
    const final=await message(tab.id,"verify",{id,key:route.key},1500);
    if(!final?.ok || final.hash!==pending.hash)return {ok:false,reason:"dispatch-held-after-final-check"};
    await click(tab.id,final);
    await live(tab.id,"SENDING","Prompt dispatched; waiting for a matching new user turn.");
    void diagnostic("send.dispatched",tab.id,action.kind);
    return {ok:true,reason:"awaiting-delivery"};
  } catch {
    return {ok:false,reason:attempted ? "delivery-ambiguous" : "browser-send-unavailable"};
  } finally {
    if(attached)await chrome.debugger.detach(target).catch(()=>{});
  }
}
async function finalizeMigration(owner,thread,target,route,observed) {
  const m=thread.migration,pending=thread.pending;
  if(!m || m.paused || !pending || pending.paused || observed.key!==route.key || pending.kind!=="target-handoff" || m.targetTabId!==target.id ||
    !route.id || route.key===m.sourceKey || route.project!==m.project || !C.delivered(pending,observed))return false;
  const dest=await threadState(route.key);
  if(dest.pending || dest.migration || (dest.goal && dest.goal!==thread.goal))return false;
  return serial("selection",async()=>{
    // Transfer the latest per-tab selection atomically with the destination receipt.
    const source=await validTab(m.sourceTabId),destination=await validTab(target.id);
    if(!source || source.route.key!==m.sourceKey || !C.same(destination?.route,route))return false;
    const sourceBinding=await binding(source.tab,source.route);
    const custom=C.continuePromptSettings(sourceBinding);
    const queue=[...thread.queue,...dest.queue].filter((item,index,array)=>array.findIndex(x=>x.id===item.id)===index);
    if(queue.length>C.MAX_QUEUE)return false;
    const targetThread={...dest,queue,goal:thread.goal || dest.goal,goalReviewed:false,
      goalTrace:thread.goalTrace,consumed:[...new Set([...thread.consumed,...dest.consumed])].slice(-200),
      count:thread.count,lastAction:"",recentMigrationAt:Date.now()};
    const sourceThread={...thread,queue:[],goal:"",goalReviewed:false,pending:null,migration:null,lastAction:m.triggerFingerprint};
    // Source queue and monitor state are cleared only together with the verified destination.
    await storage.set({
      [T(owner)]:sourceThread,[T(route.key)]:targetThread,
      [B(m.sourceTabId)]:{key:m.sourceKey,path:m.sourcePath,monitor:false,refresh:false,...custom},
      [B(target.id)]:{key:route.key,path:route.path,monitor:sourceBinding?.monitor===true,refresh:sourceBinding?.refresh===true,lastRefresh:Date.now(),...custom}
    });
    await live(m.sourceTabId,"OFF","Handoff delivered; original conversation preserved.");
    await live(target.id,"WATCHING","Handoff confirmed. Queue, goal and tab settings transferred.");
    void diagnostic("migration.completed",target.id);
    return true;
  });
}
async function reconcile(owner,thread,tab,route,observed) {
  const p=thread.pending;
  if(!p || p.tabId!==tab.id || p.paused){await live(tab.id,"NEEDS_ATTENTION","An unresolved send is held. Inspect it and explicitly pause before continuing.");return false;}
  if(p.kind==="target-handoff") {
    if(await finalizeMigration(owner,thread,tab,route,observed))return true;
  } else if(route.key===p.routeKey && C.commitDelivery(thread,p,observed)) {
    if(p.kind==="source-handoff" && thread.migration) {
      thread.migration.phase="source-wait";
      thread.migration.requestHash=p.hash;
    }
    await put(T(owner),thread);
    await live(tab.id,"WATCHING","Delivery confirmed by the new user turn.");
    void diagnostic("send.confirmed",tab.id,p.kind);
    return true;
  }
  const old=Date.now()-p.at>20000;
  await live(tab.id,old?"NEEDS_ATTENTION":"SENDING",old?
    "Delivery is unconfirmed. Inspect the conversation; no automatic replay will occur.":
    "Waiting for the matching new user turn.",{pending:true});
  return false;
}
async function openTarget(owner,thread,cfg) {
  const m=thread.migration;
  if(!m || m.phase!=="ready" || !m.handoff || !(await sourceStillAllowed(m)))return;
  m.phase="opening"; await put(T(owner),thread);
  try {
    const source=await validTab(m.sourceTabId);
    if(!source || source.route.key!==m.sourceKey || !(await sourceStillAllowed(m)))throw Error("source changed");
    // Start inside the same authenticated browser/profile. For Projects,
    // enter the project via its verified sidebar link, not an arbitrary URL.
    const url=m.project ? "https://chatgpt.com"+m.sourcePath : "https://chatgpt.com/";
    const target=await chrome.tabs.create({url,active:!cfg.silent,windowId:source.tab.windowId,openerTabId:source.tab.id});
    if(!Number.isInteger(target?.id))throw Error("target unavailable");
    m.targetTabId=target.id; m.phase=m.project?"target-navigate":"target-wait";
    await put(T(owner),thread);
    await live(m.sourceTabId,"RECOVERING","Waiting for the verified new-chat surface.");
    void diagnostic("migration.target-opened",target.id);
  } catch {
    // An interrupted create is ambiguous; never create another automatically.
    m.phase="attention"; m.reason="target-open-unconfirmed"; await put(T(owner),thread);
  }
}
async function startMigration(owner,thread,tab,route,observed,trigger,cfg) {
  if(!route.id || thread.migration || thread.pending || !observed.ok || observed.deliveryAmbiguous || observed.draft || observed.attachment ||
      observed.generating || observed.blocked || (trigger==="native" && !observed.nativeLimit) ||
      (trigger==="unverified" && (!observed.unverifiedLimit || !C.safeComposer(observed))))return {ok:false,reason:"handoff-unsafe"};
  if(trigger!=="manual" && Date.now()-(thread.recentMigrationAt || 0)<120000)return {ok:false,reason:"migration-loop-guard"};
  const recentProbe=await probe(tab,{recent:true});
  if(!recentProbe.ok || recentProbe.key!==route.key || recentProbe.draft || recentProbe.attachment ||
      recentProbe.generating || recentProbe.blocked || recentProbe.deliveryAmbiguous || (trigger==="native"&&!recentProbe.nativeLimit) ||
      (trigger==="unverified" && (!recentProbe.unverifiedLimit || !C.safeComposer(recentProbe) ||
        recentProbe.fingerprint!==observed.fingerprint)))return {ok:false,reason:"source-changed"};
  const cache=await get(R(owner));
  const recent=C.mergeRecent(cache?.rows,recentProbe.recent?.rows);
  recent.truncated ||= Boolean(cache?.truncated || recentProbe.recent?.truncated);
  const fallback=C.fallbackHandoff(recent,route.path);
  const m={id:crypto.randomUUID(),sourceTabId:tab.id,sourceKey:owner,sourcePath:route.path,
    project:route.project,landing:route.landing,targetTabId:null,trigger,triggerFingerprint:recentProbe.fingerprint,
    startedAt:Date.now(),phase:"ready",handoff:fallback};
  thread.migration=m;
  // A native length error uses the snapshot immediately. An assistant-only
  // signal, like a manual request, must obtain a verified source summary.
  if((trigger==="manual" || trigger==="unverified") && C.safeComposer(recentProbe) && !recentProbe.nativeLimit) {
    m.phase="source-request";
    await put(T(owner),thread);
    const result=await dispatch(tab,route,owner,thread,{kind:"source-handoff",text:C.handoffRequest(m.id)},recentProbe,()=>sourceStillAllowed(m));
    if(!result.ok && !thread.pending) {
      m.phase="attention";m.reason=result.reason;await put(T(owner),thread);
    }
    return result;
  }
  if(!fallback){m.phase="attention";m.reason="recent-context-unavailable";}
  await put(T(owner),thread);
  if(m.phase==="ready")await openTarget(owner,thread,cfg);
  return {ok:m.phase!=="attention",reason:m.reason || "handoff-started"};
}
async function advanceMigration(owner,thread,tab,route,cfg) {
  const m=thread.migration;
  if(!m)return;
  if(m.paused){await live(tab.id,"NEEDS_ATTENTION","Handoff is held after browser restart or tab closure; inspect and explicitly pause it.");return;}
  if(!(await sourceStillAllowed(m)))return;
  const isSource=tab.id===m.sourceTabId,isTarget=tab.id===m.targetTabId;
  if(!isSource&&!isTarget)return;
  const observed=await probe(tab,{handoffId:m.id,requestHash:m.requestHash},true);
  if(!observed.ok || observed.key!==route.key){await live(tab.id,"NEEDS_ATTENTION","Handoff renderer is unavailable or changed; no send or reload attempted.");return;}
  if(thread.pending) {
    if(thread.pending.tabId===tab.id)await reconcile(owner,thread,tab,route,observed);
    return;
  }
  if(isSource) {
    if(route.key!==m.sourceKey)return;
    if(m.phase==="source-wait") {
      if(observed.handoff && !observed.generating && !observed.draft && !observed.attachment) {
        const handoff=observed.handoff+"\n\n"+C.CONTINUATION;
        if(handoff.length>C.MAX_PROMPT_CHARS){m.phase="attention";m.reason="handoff-summary-too-large";}
        else {m.handoff=handoff;m.phase="ready";}
        await put(T(owner),thread);
      } else if(observed.nativeLimit && m.handoff && !observed.draft&&!observed.attachment&&!observed.generating) {
        m.phase="ready";await put(T(owner),thread);
      }
    }
    if(m.phase==="ready" && !observed.draft && !observed.attachment && !observed.generating && !observed.blocked)await openTarget(owner,thread,cfg);
    else await live(tab.id,m.phase==="attention"||Date.now()-m.startedAt>300000?"NEEDS_ATTENTION":"RECOVERING",
      m.reason || "Waiting for handoff progress; the original queue is preserved.");
    return;
  }
  if(route.project!==m.project) {
    await live(tab.id,"NEEDS_ATTENTION","Target is outside the source Project. Handoff not sent.");return;
  }
  if(m.phase==="target-navigate" && route.key===m.sourceKey) {
    if(m.navigationDispatched) {await live(tab.id,"NEEDS_ATTENTION","Project navigation unconfirmed. Open the correct Project home manually.");return;}
    const target={tabId:tab.id};
    let attached=false;
    try {
      await chrome.debugger.attach(target,"1.3");attached=true;
      const p=await message(tab.id,"project-point",{key:route.key,landing:m.landing});
      if(!p?.ok || !(await sourceStillAllowed(m)) || !C.same((await validTab(tab.id))?.route,route)){await live(tab.id,"NEEDS_ATTENTION","Project link is not verified. Open the correct Project home manually.");return;}
      m.navigationDispatched=true;await put(T(owner),thread);
      const final=await message(tab.id,"project-point",{key:route.key,landing:m.landing});
      if(final?.ok && await sourceStillAllowed(m))await click(tab.id,final);
    } catch {}
    finally{if(attached)await chrome.debugger.detach(target).catch(()=>{});}
    await live(tab.id,"RECOVERING","Waiting for Project home; no second navigation click will be replayed.");
    return;
  }
  if(!route.id && route.project===m.project && m.handoff &&
      ["target-navigate","target-wait"].includes(m.phase)) {
    if(!C.safeComposer(observed) || observed.nativeLimit || observed.userCount || observed.assistantCount) {
      await live(tab.id,"NEEDS_ATTENTION","Waiting for an empty, verified new-chat composer; existing content is preserved.");return;
    }
    m.phase="target-wait";await put(T(owner),thread);
    const result=await dispatch(tab,route,owner,thread,{kind:"target-handoff",text:m.handoff},observed,()=>sourceStillAllowed(m));
    if(!result.ok)await live(tab.id,"NEEDS_ATTENTION",result.reason);
    return;
  }
  await live(tab.id,"NEEDS_ATTENTION","Target is not the expected new-chat landing; no prompt sent.");
}
async function migrationOwner(tabId) {
  const current=await validTab(tabId);
  if(!current)return null;
  const all=await storage.get(null);
  for(const [k,v] of Object.entries(all)){
    const m=v?.migration;
    if(!k.startsWith(P+"thread:") || !m)continue;
    if(current.route.key===m.sourceKey && (m.sourceTabId===tabId || m.paused))return k.slice((P+"thread:").length);
    if(!m.paused && m.targetTabId===tabId && current.route.project===m.project)return k.slice((P+"thread:").length);
  }
  return null;
}
async function maybeRefresh(tab,route,b,cfg,observed,manual=false) {
  if(!C.safeComposer(observed) || observed.nativeLimit || observed.unverifiedLimit || !(await selected(tab.id,route.key,false)))return false;
  if(!manual) {
    if(!cfg.autoRefresh || !b.refresh || Date.now()-(b.lastRefresh||0)<cfg.refreshMinutes*60000)return false;
    if(cfg.silent && (tab.active || !observed.loadError))return false;
  }
  const final=await probe(tab);
  if(!C.safeComposer(final) || final.key!==route.key || final.nativeLimit || final.unverifiedLimit || !(await selected(tab.id,route.key,false)))return false;
  const fresh=await validTab(tab.id), freshCfg=await config();
  if(!fresh || fresh.route.key!==route.key || !freshCfg.enabled)return false;
  const freshBinding=await binding(fresh.tab,fresh.route);
  if(!manual && (!freshCfg.autoRefresh || !freshBinding.refresh || (freshCfg.silent && (fresh.tab.active || !final.loadError))))return false;
  await put(B(tab.id),{...freshBinding,lastRefresh:Date.now()});
  await live(tab.id,"RECOVERING","Refreshing a verified idle tab.");
  await chrome.tabs.reload(tab.id);
  void diagnostic("tab.refresh",tab.id);
  return true;
}
async function processTab(tabId,manual="",expectedKey=null) {
  await startupReady;
  const current=await validTab(tabId);
  if(!current || expectedKey&&current.route.key!==expectedKey)return {ok:false,reason:"unsupported-or-changed-tab"};
  const {tab,route}=current,cfg=await config(),b=await binding(tab,route);
  const migration=await migrationOwner(tabId);
  if(migration) {
    if(manual)return {ok:false,reason:"handoff-already-active"};
    await serial(T(migration),async()=>advanceMigration(migration,await threadState(migration),tab,route,cfg));
    return {ok:true};
  }
  if(!(cfg.enabled&&(b.monitor||b.refresh))&&!cfg.captureRecent)return {ok:false,reason:"monitor-off"};
  let observed=await probe(tab,{recent:cfg.captureRecent},cfg.enabled&&(b.monitor||b.refresh));
  if(!observed.ok && observed.reason==="conversation-dom-transition") {
    if(b.monitor)await live(tabId,"CHECKING","Waiting for the conversation view to settle.");
    return {ok:false,reason:observed.reason};
  }
  if(!observed.ok && cfg.enabled&&b.monitor) {
    if(await selected(tabId,route.key))await wake(tabId,false);
    observed=await probe(tab,{recent:cfg.captureRecent},true);
  }
  if(!observed.ok || observed.key!==route.key) {
    if(b.monitor)await live(tabId,"MANUAL_CHECK","Renderer cannot be verified. Wake & check; no automatic reload or send.");
    return {ok:false,reason:observed.reason || "route-changed"};
  }
  if(cfg.captureRecent && observed.recent)await cacheRecent(route,observed.recent);
  if(!cfg.enabled||(!b.monitor&&!b.refresh))return {ok:true};
  if(!route.id) {
    await live(tabId,observed.generating?"RUNNING":"WATCHING","Waiting for a conversation identity.");
    return {ok:true};
  }
  return serial(T(route.key),async()=>{
    if(!await selected(tabId,route.key,false))return {ok:false,reason:"selection-changed"};
    const thread=await threadState(route.key);
    if(thread.pending) {
      await reconcile(route.key,thread,tab,route,observed);
      return {ok:false,reason:"pending-delivery"};
    }
    if(thread.migration)return {ok:false,reason:"handoff-active"};
    if(manual==="refresh")return {ok:await maybeRefresh(tab,route,b,cfg,observed,true),reason:"refresh-checked"};
    if(b.monitor && await selected(tabId,route.key)) {
      const latest=await validTab(tabId);
      if(!latest || !C.same(latest.route,route))return {ok:false,reason:"route-changed"};
      const action=C.plan(thread,observed,cfg,manual,await binding(latest.tab,latest.route));
      if(action?.kind==="migration")return startMigration(route.key,thread,tab,route,observed,action.trigger,cfg);
      if(action) {
        const result=await dispatch(tab,route,route.key,thread,action,observed,()=>selected(tabId,route.key));
        if(!result.ok)await live(tabId,"NEEDS_ATTENTION",result.reason);
        return result;
      }
    }
    if(await maybeRefresh(tab,route,b,cfg,observed))return {ok:true,reason:"refreshed"};
    const state=observed.blocked||observed.deliveryAmbiguous?"NEEDS_ATTENTION":observed.generating?"RUNNING":observed.draft||observed.attachment?"NEEDS_ATTENTION":"WATCHING";
    const detail=observed.deliveryAmbiguous?"Delivery timed out. Inspect the conversation; no automatic replay.":observed.blocked?"User action, permission or account restriction requires attention.":observed.draft||observed.attachment?"Draft/attachment preserved.":observed.generating?"Generation is visible.":observed.status || "Renderer is responsive.";
    await live(tabId,state,detail,{probe:observed.status||"idle",count:thread.count});
    return {ok:!manual,reason:manual?"no-safe-action":"observed"};
  });
}
function tick(id,manual="",expectedKey=null) {
  if(ticks.has(id))return manual?Promise.resolve({ok:false,reason:"tab-check-in-progress"}):ticks.get(id);
  const task=processTab(id,manual,expectedKey).catch(async()=>{
    await live(id,"NEEDS_ATTENTION","Local helper operation failed; inspect settings and storage.");
    return {ok:false,reason:"helper-operation-failed"};
  }).finally(()=>ticks.delete(id));
  ticks.set(id,task);return task;
}
async function sweep(){
  const cfg=await config();
  if(!cfg.enabled&&!cfg.captureRecent)return;
  const open=await tabs();
  await Promise.allSettled(open.map(t=>tick(t.id)));
}
async function loadPacks() {
  const load=async(path)=>{
    if(!/^(?:presets\/[\w-]+\.json|prompts\/[\w-]+\/[\w-]+\.md)$/.test(path))throw Error("invalid pack resource");
    const response=await fetch(chrome.runtime.getURL(path));
    if(!response.ok)throw Error("pack unavailable");
    return response;
  };
  const index=await (await load("presets/index.json")).json();
  const packs=[];
  for(const path of index.presets||[]) {
    const pack=await (await load(path)).json(),items=[];
    if(!/^[\w-]+$/.test(pack.id)||!Array.isArray(pack.items))continue;
    for(const item of pack.items) {
      if(!/^[\w-]+$/.test(item.id))continue;
      const text=await (await load(item.path)).text();
      if(text.trim()&&text.length<=C.MAX_PROMPT_CHARS)items.push({id:"pack:"+pack.id+":"+item.id,title:item.title,text});
    }
    packs.push({id:pack.id,title:pack.title,items});
  }
  return packs;
}
async function threadEdit(id,command,args) {
  const current=await validTab(id);
  if(!current?.route.id || args.routeKey!==current.route.key)return {ok:false,reason:"existing-unchanged-conversation-required"};
  const key=current.route.key;
  return serial(T(key),async()=>{
    if(!C.same((await validTab(id))?.route,current.route))return {ok:false,reason:"route-changed"};
    const thread=await threadState(key);
    if(thread.migration)return {ok:false,reason:"handoff-active"};
    if(command==="goal-save"){
      if(thread.pending)return {ok:false,reason:"pending-delivery"};
      const goal=String(args.text||"").trim();
      if(goal.length>20000)return {ok:false,reason:"goal-too-large"};
      thread.goal=goal;thread.goalReviewed=false;
      thread.goalTrace=[{at:Date.now(),event:thread.goal?"goal saved":"goal cleared"}];
    } else if(command==="queue-add"||command==="queue-continue") {
      const text=command==="queue-continue"?C.CONTINUATION:String(args.text||"").trim();
      if(!text||text.length>C.MAX_PROMPT_CHARS||thread.queue.length>=C.MAX_QUEUE)return {ok:false,reason:"invalid-or-full-queue"};
      if(!thread.queue.some(x=>x.text===text))thread.queue.push({id:crypto.randomUUID(),title:"",text});
    } else if(command==="pack-add") {
      const pack=(await loadPacks()).find(p=>p.id===args.packId);
      if(!pack)return {ok:false,reason:"pack-unavailable"};
      const items=pack.items.filter(x=>!thread.consumed.includes(x.id)&&!thread.queue.some(q=>q.id===x.id));
      if(thread.queue.length+items.length>C.MAX_QUEUE)return {ok:false,reason:"queue-full"};
      thread.queue.push(...items);
    } else if(command==="queue-edit"||command==="queue-delete") {
      if(thread.pending?.itemId===args.itemId)return {ok:false,reason:"pending-queue-item"};
      const item=thread.queue.find(x=>x.id===args.itemId);
      if(!item)return {ok:false,reason:"queue-item-missing"};
      if(command==="queue-delete")thread.queue=thread.queue.filter(x=>x.id!==item.id);
      else {
        const text=String(args.text||"").trim();
        if(!text||text.length>C.MAX_PROMPT_CHARS)return {ok:false,reason:"invalid-prompt"};
        item.text=text;item.held=false;
      }
    } else return {ok:false,reason:"unknown-edit"};
    await put(T(key),thread);
    return {ok:true};
  });
}
async function resolveHeld(id,expectedKey) {
  const current=await validTab(id);
  if(!current || current.route.key!==expectedKey)return {ok:false,reason:"unsupported-or-changed-tab"};
  const owner=await migrationOwner(id)||current.route.key;
  return serial(T(owner),async()=>{
    if(!C.same((await validTab(id))?.route,current.route))return {ok:false,reason:"route-changed"};
    const thread=await threadState(owner),p=thread.pending,m=thread.migration;
    if(!p&&!m)return {ok:false,reason:"nothing-held"};
    if(p?.kind==="queue"){
      const item=thread.queue.find(x=>x.id===p.itemId);
      if(item)item.held=true;
    }
    if(p?.trigger)thread.lastAction=p.trigger;
    if(m?.triggerFingerprint)thread.lastAction=m.triggerFingerprint;
    thread.pending=null;thread.migration=null;
    await put(T(owner),thread);
    await setSelection(m?.sourceTabId||id,{monitor:false,refresh:false},m?.sourceKey||current.route.key);
    if(m && id!==m.sourceTabId)await setSelection(id,{monitor:false,refresh:false},current.route.key);
    await live(id,"OFF","Unresolved action paused. Inspect the chat before re-enabling; queued items were preserved.");
    return {ok:true};
  });
}
async function statusView(id,includePacks=false) {
  const cfg=await config(),current=await validTab(id);
  const base={ok:true,config:cfg,tab:null,route:null,binding:{monitor:false,refresh:false,...C.continuePromptSettings()},queue:[],goal:"",goalReviewed:false,goalTrace:[],pending:false,migration:false,recent:0,live:{state:"OFF",detail:"Select a ChatGPT conversation."}};
  if(includePacks)base.packs=(await loadPacks()).map(p=>({id:p.id,title:p.title,count:p.items.length}));
  if(!current)return base;
  const {tab,route}=current,b=await binding(tab,route);
  const owner=await migrationOwner(id)||route.key,thread=await threadState(owner),recent=route.id?await get(R(route.key)):null;
  let state=(await chrome.storage.session.get(L(id)))[L(id)];
  if(!cfg.enabled||(!b.monitor&&!thread.migration))state={state:"OFF",detail:"Monitoring is disabled."};
  else if(!state)state={state:"CHECKING",detail:"Waiting for the next quiet check."};
  return {...base,tab:{id,title:tab.title||"ChatGPT",active:tab.active,windowId:tab.windowId},route,binding:b,
    queue:thread.queue.map(x=>({...x})),goal:thread.goal,goalReviewed:thread.goalReviewed,goalTrace:thread.goalTrace,
    pending:Boolean(thread.pending),migration:Boolean(thread.migration),recent:recent?.pairs||0,live:state,
    nextRefresh:b.refresh&&cfg.autoRefresh?(b.lastRefresh||Date.now())+cfg.refreshMinutes*60000:null};
}
async function ui(command,args={}) {
  await startupReady;
  const id=Number(args.tabId);
  if(["selection","goal-save","queue-add","queue-edit","queue-delete","queue-continue","pack-add","resolve-held","focus","wake","continue","handoff","refresh","check"].includes(command)){
    const current=await validTab(id);
    if(!current || current.route.key!==args.routeKey)return {ok:false,reason:"conversation-changed-refresh-ui"};
  }
  if(command==="view")return statusView(id,true);
  if(command==="list")return {ok:true,config:await config(),items:await Promise.all((await tabs()).map(t=>statusView(t.id)))};
  if(command==="settings")return serial("settings",async()=>{
    const value=C.settings({...await config(),...args.patch});await put(SETTINGS,value);return {ok:true,config:value};
  });
  if(command==="selection")return setSelection(id,args.patch||{},args.routeKey);
  if(command==="select-all"){
    const value=args.enabled===true;
    for(const tab of await tabs())await setSelection(tab.id,{monitor:value});
    return {ok:true};
  }
  if(command==="clear-cache")return serial("recent-cache",async()=>{
    const all=await storage.get(null);await storage.remove(Object.keys(all).filter(k=>k.startsWith(P+"recent:")));return {ok:true};
  });
  if(command==="diagnostics"){
    try{
      if(!(await config()).diagnostics || !(await chrome.permissions.contains({permissions:["nativeMessaging"]})))return {ok:false,reason:"disabled"};
      const response=await deadline(chrome.runtime.sendNativeMessage(HOST,{type:"status"}),2500);
      return response?.ok?{ok:true,path:response.currentLogPath||""}:{ok:false,reason:"native-host-unavailable"};
    }catch{return {ok:false,reason:"native-host-unavailable"};}
  }
  if(["goal-save","queue-add","queue-edit","queue-delete","queue-continue","pack-add"].includes(command))return threadEdit(id,command,args);
  if(command==="resolve-held")return resolveHeld(id,args.routeKey);
  if(command==="focus"){
    const current=await validTab(id);if(!current)return {ok:false,reason:"unsupported-tab"};
    await chrome.windows.update(current.tab.windowId,{focused:true});await chrome.tabs.update(id,{active:true});return {ok:true};
  }
  if(command==="wake") {
    const current=await validTab(id);
    if(!current || !await selected(id,current.route.key,false))return {ok:false,reason:"monitor-off"};
    await wake(id,true);
    // Explicit wake is a read-only renderer check, not a request to send.
    const p=await probe((await validTab(id))?.tab||current.tab,{},true);
    await live(id,p.ok?"WATCHING":"MANUAL_CHECK",p.ok?"Renderer responds.":"Renderer is unavailable.");
    return {ok:p.ok,reason:p.ok?"renderer-responsive":"renderer-unavailable"};
  }
  if(["continue","handoff","refresh"].includes(command))return tick(id,command,args.routeKey);
  if(command==="check"){const current=await validTab(id);if(!current)return {ok:false};
    const p=await probe(current.tab);await live(id,p.ok?p.generating?"RUNNING":"WATCHING":"NOT_RESPONDING",p.ok?"Renderer responds.":"Renderer unavailable.");return {ok:p.ok};}
  return {ok:false,reason:"unknown-command"};
}
chrome.runtime.onMessage.addListener((message,sender,respond)=>{
  if(sender.id!==chrome.runtime.id || !message?.type?.startsWith(P))return;
  if(message.type===P+"changed"){
    if(sender.frameId!==0 || !Number.isInteger(sender.tab?.id) || sender.tab.incognito || !C.route(sender.tab.url))return;
    // Unselected tabs perform no reads unless recent-context capture was explicitly enabled.
    void tick(sender.tab.id);respond({ok:true});return;
  }
  if(message.type!==P+"ui" || !String(sender.url||"").startsWith(chrome.runtime.getURL("")))return;
  ui(message.command,message.args).then(respond).catch(()=>respond({ok:false,reason:"local-operation-failed"}));
  return true;
});
chrome.alarms.onAlarm.addListener(alarm=>{if(alarm.name===WATCHDOG)void sweep();});
chrome.tabs.onUpdated.addListener((id,change,tab)=>{
  if(change.url || change.status==="complete") {
    if(!C.route(tab.url)||tab.incognito)void storage.remove(B(id));
    else void tick(id);
  }
});
async function holdLostTab(id=null) {
  const all=await storage.get(null);
  for(const [key,value] of Object.entries(all)){
    if(!key.startsWith(P+"thread:"))continue;
    if(!value?.pending && !value?.migration)continue;
    if(id!==null && value.pending?.tabId!==id && value.migration?.sourceTabId!==id && value.migration?.targetTabId!==id)continue;
    await serial(key,async()=>{
      const latest=await get(key); if(!latest)return;
      if(latest.pending && (id===null || latest.pending.tabId===id))latest.pending.paused=true;
      if(latest.migration && (id===null || latest.migration.sourceTabId===id || latest.migration.targetTabId===id))latest.migration.paused=true;
      await put(key,latest);
    });
  }
}
chrome.tabs.onRemoved.addListener(id=>{
  void storage.remove(B(id));void chrome.storage.session.remove(L(id));void holdLostTab(id).catch(()=>{});
});
chrome.runtime.onStartup.addListener(()=>{
  // Numeric tab IDs are session-local. Do not replay a pending dispatch or
  // migration against a tab ID reused after browser startup.
  startupReady=(async()=>{
    const all=await storage.get(null);await storage.remove(Object.keys(all).filter(k=>k.startsWith(P+"tab:")));
    await holdLostTab();
  })();
});
chrome.alarms.create(WATCHDOG,{periodInMinutes:0.5});
