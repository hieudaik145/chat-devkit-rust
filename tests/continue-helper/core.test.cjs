"use strict";
const {test}=require("node:test");
const assert=require("node:assert/strict");
const C=require("../../browser-extension/chatgpt-continue-helper/core.js");
const project="g-p-"+"a".repeat(32);
const id="11111111-1111-4111-8111-111111111111";
const cfg=C.settings({enabled:true});
const probe=(patch={})=>({ok:true,composer:true,fingerprint:"turn1",latestUser:{id:"user1",hash:"u1"},userCount:1,...patch});
test("safe defaults and bounded settings",()=>{
  assert.equal(C.settings().enabled,false);
  assert.equal(C.settings().captureRecent,false);
  assert.equal(C.settings().silent,true);
  assert.equal(C.settings({maxContinues:1000,refreshMinutes:0}).maxContinues,50);
  assert.equal(C.settings({refreshMinutes:0}).refreshMinutes,1);
});
test("routes and explicit landing bindings preserve conversation and project",()=>{
  const r=C.route("/g/"+project+"-slug/c/"+id),landing=C.route(r.landing);
  assert.equal(r.project,project);
  assert.equal(landing.id,"");
  assert.equal(C.bindingNext({...landing,monitor:true},r).key,r.key);
  assert.equal(C.bindingNext({...r,monitor:true},C.route("/c/"+id)),null);
  assert.equal(C.route("https://example.org/c/"+id),null);
  assert.equal(C.route("/g/g-custom/c/"+id),null);
  assert.equal(C.route("/share/"+id),null);
});
test("final protocol only, no quoted or fenced status",()=>{
  assert.equal(C.finalStatus("Done.\nCONTINUE_HELPER_STATUS: READY_FOR_RUNTIME_TEST"),C.STATUS.READY);
  assert.equal(C.finalStatus("CONTINUE_HELPER_STATUS: CONTINUE_REQUIRED\nMore prose"),"");
  assert.equal(C.finalStatus("Example:\n"+String.fromCharCode(96).repeat(3)+"\nCONTINUE_HELPER_STATUS: CONTINUE_REQUIRED"),"");
  assert.equal(C.finalStatus("> CONTINUE_HELPER_STATUS: CONTINUE_REQUIRED"),"");
});
test("guarded plan blocks non-authorized, restricted or ambiguous actions",()=>{
  const t=C.emptyThread();
  for(const patch of [{draft:true},{attachment:true},{generating:true},{blocked:true},{deliveryAmbiguous:true},{composer:false},{status:C.STATUS.BLOCKED}]){
    assert.equal(C.plan(t,probe({status:C.STATUS.CONTINUE,...patch}),cfg),null);
  }
  assert.equal(C.plan(t,probe({status:C.STATUS.CONTINUE}),C.settings()),null);
  assert.equal(C.plan(t,probe({status:C.STATUS.CONTINUE}),cfg).kind,"continue");
  t.count=cfg.maxContinues;
  assert.equal(C.plan(t,probe({status:C.STATUS.CONTINUE}),cfg),null);
  t.pending={id:"pending"};
  assert.equal(C.plan(t,probe({nativeLimit:true}),cfg),null);
});
test("native length error is distinct from usage limits and cannot resend on old signal",()=>{
  assert.equal(C.nativeLimit("You've reached the maximum length for this conversation."),true);
  assert.equal(C.nativeLimit("Usage limit reached"),false);
  assert.equal(C.restriction("Rate limit reached"),true);
  const t=C.emptyThread();
  assert.equal(C.plan(t,probe({nativeLimit:true,composer:false}),cfg).trigger,"native");
  assert.equal(C.plan(t,probe({nativeLimit:true,composer:false}),cfg,"handoff").trigger,"native");
  t.lastAction="turn1";
  assert.equal(C.plan(t,probe({nativeLimit:true,status:C.STATUS.READY}),cfg),null);
});
test("message error recovery requires a visible user turn, never ambiguous timeout",()=>{
  const t=C.emptyThread();
  assert.equal(C.transientError("Unable to display this message due to an error."),true);
  assert.equal(C.plan(t,probe({transientError:true,errorAfterUser:true}),cfg).kind,"continue");
  assert.equal(C.plan(t,probe({transientError:true,errorAfterUser:false}),cfg),null);
  assert.equal(C.plan(t,probe({transientError:true,errorAfterUser:true,deliveryAmbiguous:true}),cfg),null);
});
test("goal review before queue; held item is not automatically replayed",()=>{
  const t=C.emptyThread();t.goal="Validate task";t.queue=[{id:"q",text:"Next"}];
  const p=probe({status:C.STATUS.READY});
  assert.equal(C.plan(t,p,cfg).kind,"goal");
  t.goalReviewed=true;
  assert.equal(C.plan(t,p,cfg).itemId,"q");
  t.queue[0].held=true;
  assert.equal(C.plan(t,p,cfg),null);
});
test("matching new user receipt is required to consume queue",()=>{
  const t=C.emptyThread();t.queue=[{id:"q",text:"Next"}];t.count=3;
  const pending={kind:"queue",itemId:"q",hash:"next",before:{id:"user1",hash:"u1",count:1},trigger:"turn1"};
  t.pending=pending;
  assert.equal(C.commitDelivery(t,pending,probe({userCount:1,draft:false})),false);
  assert.equal(t.queue.length,1);
  assert.equal(C.commitDelivery(t,pending,probe({latestUser:{id:"user1",hash:"next"},userCount:1})),false);
  assert.equal(C.commitDelivery(t,pending,probe({latestUser:{id:"user2",hash:"next"},userCount:2})),true);
  assert.equal(t.queue.length,0);assert.equal(t.count,0);assert.equal(t.pending,null);
  assert.equal(t.consumed[0],"q");assert.equal(t.lastAction,"turn1");
});
const rows=Array.from({length:14},(_,i)=>({role:i%2?"assistant":"user",id:"m"+i,text:"message"+i}));
test("recent context retains five complete pairs and a pending user",()=>{
  const result=C.recentPairs([...rows,{role:"user",id:"m14",text:"pending"}]);
  assert.equal(result.pairs,5);assert.equal(result.rows.length,11);assert.equal(result.rows[0].id,"m4");
  assert.equal(result.rows.at(-1).role,"user");
  const merged=C.mergeRecent(rows.slice(0,12),rows.slice(10));
  assert.equal(merged.pairs,5);assert.equal(merged.rows[0].id,"m4");
  assert.equal(C.mergeRecent(rows,[{role:"user",id:"other",text:"other"}]).truncated,true);
});
test("bounded fallback never silently cuts a message; manual summary has unique receipt",()=>{
  const recent=C.recentPairs([{role:"user",text:"x".repeat(600000)},{role:"assistant",text:"y"}]);
  assert.equal(recent.truncated,true);
  assert.equal(recent.rows.length,0);
  const text=C.fallbackHandoff(C.recentPairs(rows),"/c/"+id);
  assert.match(text,/possibly partial/);assert.match(text,/message13/);assert.doesNotMatch(text,/message0\b/);
  assert.equal(C.finalHandoff("summary\nCONTINUE_HELPER_HANDOFF_READY:a","b"),"");
  assert.equal(C.finalHandoff("summary\nCONTINUE_HELPER_HANDOFF_READY:a","a"),"summary");
});

test("custom prompt applies only to normal continuation, with Unicode and safe defaults",()=>{
  const t=C.emptyThread(),text="  Ti\u1ebfp t\u1ee5c\n\u4e0b\u4e00\u6b65  ";
  const binding={useCustomContinuePrompt:true,customContinuePrompt:text};
  const next=probe({status:C.STATUS.CONTINUE});
  assert.equal(C.plan(t,next,cfg,"",binding).text,text.trim());
  assert.equal(C.plan(t,probe(),cfg,"continue",binding).text,text.trim());
  assert.equal(C.plan(t,probe({transientError:true,errorAfterUser:true}),cfg,"",binding).text,text.trim());
  for(const other of [{},{...binding,useCustomContinuePrompt:false},{...binding,customContinuePrompt:" \n "},{...binding,customContinuePrompt:123}]){
    assert.equal(C.plan(t,next,cfg,"",other).text,C.CONTINUATION);
  }
  assert.equal(C.plan(t,probe({status:C.STATUS.BLOCKED}),cfg,"",binding),null);
  assert.equal(C.plan(t,probe({deliveryAmbiguous:true}),cfg,"continue",binding),null);
  t.queue=[{id:"q",text:"queue item"}];t.goal="check goal";
  assert.match(C.plan(t,probe({status:C.STATUS.READY}),cfg,"",binding).text,/check goal/);
  t.goalReviewed=true;
  assert.equal(C.plan(t,probe({status:C.STATUS.READY}),cfg,"",binding).text,"queue item");
});
test("assistant-only limit is an exact notice and uses a non-native migration trigger",()=>{
  const notice="You've reached the maximum length for this conversation, but you can keep talking by starting a new chat.";
  assert.equal(C.unverifiedLimit(notice),true);
  assert.equal(C.unverifiedLimit(notice.replace("'","\u2019")),true);
  assert.equal(C.unverifiedLimit("Conversation has reached its maximum length."),true);
  for(const other of ["The error was: "+notice,'"' +notice+'"',"Usage limit reached","Rate limit reached","We can test conversation length limit by using a prompt."]){
    assert.equal(C.unverifiedLimit(other),false);
  }
  const t=C.emptyThread();
  assert.equal(C.plan(t,probe({unverifiedLimit:true}),cfg).trigger,"unverified");
  assert.equal(C.plan(t,probe({unverifiedLimit:true,nativeLimit:true,composer:false}),cfg).trigger,"native");
  for(const patch of [{draft:true},{attachment:true},{generating:true},{blocked:true},{deliveryAmbiguous:true},{composer:false}]){
    assert.equal(C.plan(t,probe({unverifiedLimit:true,...patch}),cfg),null);
  }
  t.lastAction="turn1";
  assert.equal(C.plan(t,probe({unverifiedLimit:true}),cfg),null);
});
