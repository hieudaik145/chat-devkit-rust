"use strict";
const {test}=require("node:test"),assert=require("node:assert/strict");
const fs=require("node:fs"),path=require("node:path"),vm=require("node:vm");
const dir=path.join(__dirname,"../../browser-extension/chatgpt-continue-helper");
const C=require(path.join(dir,"core.js"));
const source=fs.readFileSync(path.join(dir,"continue-prompt-ui.js"),"utf8");
class Element {
  constructor(tag){this.tag=tag;this.children=[];this.value="";this.checked=false;this.hidden=false;this.events={};}
  append(...children){this.children.push(...children);}
  replaceChildren(...children){this.children=children;}
  setAttribute(){}
  addEventListener(name,fn){this.events[name]=fn;}
}
const all=e=>[e,...e.children.flatMap(all)];
test("shared editor saves, retains unsaved text on polling, resets, and binds exact tab and route",async()=>{
  const calls=[],ctx=vm.createContext({ContinueCore:C,document:{createElement:t=>new Element(t)},
    chrome:{runtime:{sendMessage:async m=>{
      calls.push(m);
      return {ok:true,binding:m.args.patch};
    }}}});
  vm.runInContext(source,ctx);
  const root=new Element("div"),tab={id:5},key="home:one";
  const mount=state=>ctx.mountContinuePromptEditor(root,tab,key,state);
  const state={useCustomContinuePrompt:false,customContinuePrompt:"old"};
  mount(state);
  const get=()=>{const nodes=all(root);return {
    toggle:nodes.find(n=>n.tag==="input"),input:nodes.find(n=>n.tag==="textarea"),
    save:nodes.find(n=>n.textContent==="Save prompt"),reset:nodes.find(n=>n.textContent==="Reset to default")
  };};
  const wait=()=>new Promise(r=>setImmediate(r));
  let ui=get();assert.equal(ui.toggle.checked,false);assert.equal(ui.input.value,"old");
  ui.toggle.checked=true;ui.toggle.events.change();await wait();
  ui.input.value="New\n\u4e0b\u4e00\u6b65";
  mount({useCustomContinuePrompt:true,customContinuePrompt:"old"});
  assert.equal(get().input.value,"New\n\u4e0b\u4e00\u6b65");
  ui.save.events.click();await wait();
  assert.equal(calls.at(-1).args.tabId,5);assert.equal(calls.at(-1).args.routeKey,key);
  assert.equal(calls.at(-1).args.patch.customContinuePrompt,ui.input.value);
  assert.equal(calls.at(-1).args.patch.useCustomContinuePrompt,true);
  ui.reset.events.click();await wait();
  assert.equal(calls.at(-1).args.patch.customContinuePrompt,"");
  assert.equal(ui.toggle.checked,false);
  ctx.mountContinuePromptEditor(root,{id:6},"home:two",{useCustomContinuePrompt:true,customContinuePrompt:"B"});
  ui=get();assert.equal(ui.input.value,"B");
  ui.save.events.click();await wait();
  assert.equal(calls.at(-1).args.tabId,6);assert.equal(calls.at(-1).args.routeKey,"home:two");
});
