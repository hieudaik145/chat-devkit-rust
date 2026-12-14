"use strict";
const {test}=require("node:test"),assert=require("node:assert/strict");
const fs=require("node:fs"),path=require("node:path"),vm=require("node:vm");
const {createHash}=require("node:crypto");
const dir=path.join(__dirname,"../../browser-extension/chatgpt-continue-helper");
const C=require(path.join(dir,"core.js"));
const source=fs.readFileSync(path.join(dir,"content.js"),"utf8");
const notice="You've reached the maximum length for this conversation, but you can keep talking by starting a new chat.";
const url="https://chatgpt.com/c/11111111-1111-4111-8111-111111111111";
const hash=async t=>createHash("sha256").update(String(t)).digest("hex");
async function snapshotFixture(text,{native=false,generating=false,lastUser=false}={}) {
  let clock=1000;
  const el={compareDocumentPosition:()=>4};
  const rows=[{role:"user",id:"u",text:"task",el},{role:"assistant",id:"a",text,el}];
  if(lastUser)rows.push({role:"user",id:"u2",text:"new request",el});
  const state={editor:{},alerts:native?[{text:notice}]:[],generating,blocked:false,draft:false,attachment:false};
  const ctx=vm.createContext({C,location:{href:url},Date:{now:()=>clock},hash,messages:()=>rows,
    uiState:()=>state,textOf:e=>e.text,enabled:()=>true,Node:{DOCUMENT_POSITION_FOLLOWING:4}});
  const a=source.indexOf('let previousRoute = ""'),b=source.indexOf("let prepared = null",a);
  assert.ok(a>=0&&b>a);
  vm.runInContext(source.slice(a,b),ctx);
  assert.equal((await ctx.snapshot()).reason,"conversation-dom-transition");
  clock+=500;
  return ctx.snapshot();
}
test("actual content snapshot distinguishes native alerts, settled assistant notice and prose",async()=>{
  const sim=await snapshotFixture(notice);
  assert.equal(sim.ok,true);assert.equal(sim.unverifiedLimit,true);assert.equal(sim.nativeLimit,false);
  const native=await snapshotFixture(notice,{native:true});
  assert.equal(native.nativeLimit,true);assert.equal(native.unverifiedLimit,false);
  for(const p of [await snapshotFixture("The platform may report: "+notice),
    await snapshotFixture(notice,{generating:true}),await snapshotFixture(notice,{lastUser:true})]){
    assert.equal(p.unverifiedLimit,false);assert.equal(p.nativeLimit,false);
  }
});
