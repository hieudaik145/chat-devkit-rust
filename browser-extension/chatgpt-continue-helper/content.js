(() => {
  "use strict";
  const C = globalThis.ContinueCore;
  if (!C) return;
  globalThis.__chatDevKitContinueHelper?.dispose?.();

  // DOM compatibility selectors extracted from the previous standalone helper.
  const ASSISTANT = '[data-message-author-role="assistant"], [data-chatgpt-search-unit-key$=":assistant"]';
  const USER = '[data-message-author-role="user"], [data-user-message-bubble="true"], [data-chatgpt-search-unit-key$=":user"]';
  const COMPOSER = ['#prompt-textarea','[data-testid="prompt-textarea"]','textarea[name="prompt-textarea"]'];
  const STOP = 'button[data-testid="stop-button"], button[aria-label*="Stop streaming" i], button[aria-label*="Stop generating" i]';
  const SEND = '[data-testid="send-button"], [data-testid="composer-send-button"], button[aria-label="Send prompt" i], button[aria-label="Send message" i], button[aria-label="Send" i]';
  const ALERT = '[role="alert"], .text-token-text-error, [data-testid="conversation-error"], [data-testid="error-message"]';
  const textOf = element => (element?.innerText || element?.textContent || "").trim();
  const normalized = value => String(value || "").replace(/\r\n?/g,"\n").replace(/\s+/g," ").trim();
  const query = selector => Array.from(document.querySelectorAll(selector));
  function visible(element) {
    if (!element || !element.isConnected) return false;
    const rect = element.getBoundingClientRect(), style = getComputedStyle(element);
    return rect.width > 0 && rect.height > 0 && style.display !== "none" &&
      style.visibility !== "hidden" && !element.closest('[hidden],[aria-hidden="true"]');
  }
  function roleNodes(role) {
    const nodes = query(role === "user" ? USER : ASSISTANT).filter(visible);
    if (nodes.length) return nodes.filter(node => !nodes.some(other => other !== node && other.contains(node)));
    // Older semantic message blocks use a heading instead of role attributes.
    return [...new Set(query("h4").filter(h => (role === "user" ? /^you said\b/i : /^chatgpt said\b/i).test(textOf(h)))
      .map(h => h.parentElement).filter(visible))];
  }
  function messageText(element) {
    let text = textOf(element);
    const heading = Array.from(element.children || []).find(child => child.tagName === "H4");
    if (heading && text.startsWith(textOf(heading))) text = text.slice(textOf(heading).length).trim();
    return text;
  }
  function messageId(element) {
    const own = element.getAttribute("data-message-id") || element.querySelector("[data-message-id]")?.getAttribute("data-message-id");
    const unit = element.closest("[data-chatgpt-search-unit-key]")?.getAttribute("data-chatgpt-search-unit-key");
    return own || unit || "";
  }
  function messages() {
    const all = [...roleNodes("user").map(el => ({el,role:"user"})),
      ...roleNodes("assistant").map(el => ({el,role:"assistant"}))];
    all.sort((a,b) => a.el === b.el ? 0 : a.el.compareDocumentPosition(b.el) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1);
    const seen = new Set();
    return all.map(({el,role}) => ({el,role,id:messageId(el),text:messageText(el)}))
      .filter(row => row.text && (!row.id || !seen.has(row.role+":"+row.id) && seen.add(row.role+":"+row.id)));
  }
  async function hash(text) {
    const bytes = await crypto.subtle.digest("SHA-256",new TextEncoder().encode(normalized(text)));
    return Array.from(new Uint8Array(bytes),v=>v.toString(16).padStart(2,"0")).join("");
  }
  function findComposer() {
    for (const selector of COMPOSER) {
      const found = query(selector).find(visible);
      if (found) return found;
    }
    return null;
  }
  function composerText(editor) {
    return !editor ? "" : ("value" in editor ? editor.value : textOf(editor)).trim();
  }
  function attachment(editor) {
    const host = editor?.closest("form") || editor?.closest('[data-testid*="composer" i]') || editor?.parentElement;
    return Boolean(host && (Array.from(host.querySelectorAll('input[type="file"]')).some(input=>input.files?.length) ||
      Array.from(host.querySelectorAll('[data-testid*="attachment" i], [aria-label*="Remove file" i], [aria-label*="Remove attachment" i], [data-testid*="file-upload" i]')).some(visible)));
  }
  function enabled(element) {
    return visible(element) && !element.disabled && !element.readOnly && element.getAttribute("aria-disabled") !== "true";
  }
  function findSend(editor) {
    const host = editor?.closest("form") || editor?.closest('[data-testid*="composer" i]');
    return Array.from((host || document).querySelectorAll(SEND)).find(enabled) || null;
  }
  function uiState() {
    const editor = findComposer();
    const alerts = query(ALERT).filter(visible).filter(el => !el.closest(USER) && !el.closest("pre,code"));
    const generating = query(STOP).some(visible) || query('main[aria-busy="true"]').some(visible);
    const blocked = query('[role="dialog"][aria-modal="true"], dialog[open]').some(visible) ||
      alerts.some(el => C.restriction(textOf(el))) ||
      query('[data-testid*="approval" i]').some(el=>visible(el) && C.restriction(textOf(el)));
    return {editor, alerts, generating, blocked, draft:Boolean(composerText(editor)), attachment:attachment(editor)};
  }
  let previousRoute = "", previousRows = "", routeChangedAt = 0, staleRows = "";
  async function snapshot(options = {}) {
    const route = C.route(location.href);
    if (!route) return {ok:false, reason:"unsupported-conversation-route"};
    const state = uiState(), rows = messages();
    const rowIdentity = JSON.stringify(rows.map(r=>[r.role,r.id,r.text]));
    if (previousRoute !== route.key) {
      staleRows = previousRoute ? previousRows : "";
      previousRoute = route.key; routeChangedAt = Date.now();
    }
    if (staleRows && staleRows === rowIdentity || Date.now()-routeChangedAt<400) return {ok:false,reason:"conversation-dom-transition"};
    staleRows = ""; previousRows = rowIdentity;
    const user = rows.filter(r=>r.role==="user").at(-1);
    const assistant = rows.filter(r=>r.role==="assistant").at(-1);
    const last = rows.at(-1);
    const latestUser = user ? {id:user.id,hash:await hash(user.text)} : null;
    const latestAssistant = assistant ? {id:assistant.id,hash:await hash(assistant.text)} : null;
    // Native exhaustion is distinct from an assistant-only simulated notice.
    const limitAlert = state.alerts.find(el=>C.nativeLimit(textOf(el)));
    const assistantLimit = !limitAlert && !state.generating && last === assistant &&
      assistant && C.unverifiedLimit(assistant.text);
    const errorAlert = state.alerts.find(el=>C.transientError(textOf(el)));
    const assistantError = assistant && last === assistant && C.transientError(assistant.text) ? assistant.el : null;
    const error = errorAlert || assistantError;
    const errorAfterUser = Boolean(user && error && (error === user.el || user.el.compareDocumentPosition(error) & Node.DOCUMENT_POSITION_FOLLOWING));
    const status = !state.generating && last?.role === "assistant" && !assistantError
      ? C.finalStatus(last.text) : "";
    const fingerprint = user || assistant || limitAlert ? await hash(JSON.stringify([
      route.key,latestUser,latestAssistant, status, Boolean(limitAlert), errorAfterUser && Boolean(error)
    ])) : "";
    if (!C.same(route,C.route(location.href)) || JSON.stringify(messages().map(r=>[r.role,r.id,r.text]))!==rowIdentity) return {ok:false,reason:"conversation-dom-transition"};
    const now = uiState();
    if (now.generating!==state.generating || now.blocked!==state.blocked || now.alerts.map(textOf).join("\n")!==state.alerts.map(textOf).join("\n")) return {ok:false,reason:"conversation-dom-transition"};
    const out = {
      ok:true,path:route.path,key:route.key,composer:enabled(now.editor),generating:now.generating,
      draft:now.draft,attachment:now.attachment,blocked:now.blocked,
      nativeLimit:Boolean(limitAlert),unverifiedLimit:Boolean(assistantLimit),transientError:Boolean(error),deliveryAmbiguous:Boolean(error && /message delivery timed out/i.test(textOf(error))),errorAfterUser,status,
      fingerprint,latestUser,latestAssistant,userCount:rows.filter(r=>r.role==="user").length,
      assistantCount:rows.filter(r=>r.role==="assistant").length,lastRole:last?.role || "",
      loadError:state.alerts.some(el=>/^(?:unable to load conversation|conversation not found|something went wrong)[.!]?$/i.test(textOf(el)))
    };
    if (options.recent && route.id) {
      const completed = now.generating && last?.role==="assistant" ? rows.slice(0,-1) : rows;
      out.recent = C.recentPairs(completed.map(({role,id,text})=>({role,id,text})));
    }
    if (options.handoffId && !now.generating && last?.role==="assistant" &&
        latestUser?.hash === options.requestHash) {
      out.handoff = C.finalHandoff(last.text,options.handoffId);
      if (out.handoff.length > C.MAX_PROMPT_CHARS) out.handoff = "";
    }
    return out;
  }

  let prepared = null, filling = false, inputEpoch = 0;
  function onInput(event) {
    if (!event.isTrusted || filling) return;
    const editor = findComposer();
    if (editor && (editor === event.target || editor.contains(event.target)) ||
        event.target?.matches?.('input[type="file"]')) {
      inputEpoch++;
      prepared = null;
    }
  }
  function fillEmpty(editor,text) {
    if (!enabled(editor) || composerText(editor) || attachment(editor)) return false;
    filling = true;
    try {
      editor.focus({preventScroll:true});
      if ("value" in editor) {
        const prototype = editor instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
        const setter = Object.getOwnPropertyDescriptor(prototype,"value")?.set;
        if (setter) setter.call(editor,text); else editor.value=text;
      } else {
        const selection = window.getSelection(), range = document.createRange();
        range.selectNodeContents(editor);
        range.collapse(false);
        selection?.removeAllRanges(); selection?.addRange(range);
        let inserted = false;
        try { inserted = document.execCommand("insertText",false,text); } catch {}
        if (!inserted && !composerText(editor)) editor.textContent=text;
      }
      editor.dispatchEvent(new InputEvent("input",{bubbles:true,inputType:"insertText",data:text}));
      editor.dispatchEvent(new Event("change",{bubbles:true}));
      return normalized(composerText(editor)) === normalized(text);
    } finally { filling = false; }
  }
  function point(element) {
    if (!enabled(element)) return null;
    const rect=element.getBoundingClientRect(),x=rect.left+rect.width/2,y=rect.top+rect.height/2;
    if (x<0 || y<0 || x>=innerWidth || y>=innerHeight) return null;
    const hit=document.elementFromPoint(x,y);
    return hit && (element===hit || element.contains(hit)) ? {x,y} : null;
  }
  async function prepare(request) {
    const before = await snapshot();
    if (before.key !== request.key || before.fingerprint !== request.fingerprint ||
        !C.safeComposer(before) || (!request.allowLimit && before.nativeLimit) ||
        request.emptyLanding && (before.userCount || before.assistantCount || C.route(location.href)?.id)) {
      return {ok:false,reason:"unsafe-or-changed-composer"};
    }
    const text=String(request.text || "");
    if (!text.trim() || text.length>C.MAX_PROMPT_CHARS) return {ok:false,reason:"invalid-prompt"};
    const digest=await hash(text);
    const fresh=await snapshot();
    if(!fresh.ok || fresh.key!==request.key || fresh.fingerprint!==before.fingerprint || !C.safeComposer(fresh)) return {ok:false,reason:"conversation-changed-before-prepare"};
    const state=uiState(),editor=state.editor;
    if (C.route(location.href)?.key!==request.key || state.generating || state.blocked ||
        state.draft || state.attachment || !fillEmpty(editor,text)) return {ok:false,reason:"prepare-failed-draft-preserved"};
    prepared={id:request.id,key:request.key,text,hash:digest,editor,epoch:inputEpoch,fingerprint:before.fingerprint,allowLimit:request.allowLimit===true};
    return {ok:true,hash:digest,before:{...before.latestUser,count:before.userCount}};
  }
  async function verify(request) {
    const own=prepared;
    const observed=await snapshot();
    if(!own || prepared!==own || !observed.ok || observed.fingerprint!==own.fingerprint) return {ok:false,reason:"conversation-changed-before-send"};
    const state=uiState();
    if (!own || own.id!==request.id || own.key!==request.key || C.route(location.href)?.key!==own.key ||
        own.epoch!==inputEpoch || state.editor!==own.editor || state.generating || state.blocked || state.attachment ||
        normalized(composerText(state.editor))!==normalized(own.text) ||
        (!own.allowLimit && state.alerts.some(el=>C.nativeLimit(textOf(el))))) return {ok:false,reason:"prepared-draft-changed"};
    const p=point(findSend(own.editor));
    return p ? {ok:true,...p,hash:own.hash} : {ok:false,reason:"send-control-not-ready"};
  }
  function projectPoint(request) {
    const current=C.route(location.href), target=C.route(request.landing);
    if (!current || !target || !target.project || current.key!==request.key || current.project!==target.project ||
        target.id || uiState().draft || uiState().attachment || uiState().generating || uiState().blocked) return {ok:false};
    const link=query('a[href]').find(el=>visible(el) && C.same(C.route(el.href),target));
    const p=point(link);
    return p ? {ok:true,...p} : {ok:false,reason:"project-link-unavailable"};
  }
  let timer = null, lastNotice = 0;
  function notice() {
    if (timer) return;
    timer=setTimeout(async()=>{
      timer=null;
      if (Date.now()-lastNotice<1200) return;
      lastNotice=Date.now();
      try {
        const stored=await chrome.storage.local.get(C.PREFIX+"settings");
        const cfg=C.settings(stored[C.PREFIX+"settings"]);
        if (!cfg.enabled && !cfg.captureRecent) return;
        await chrome.runtime.sendMessage({type:C.PREFIX+"changed"}); } catch {}
    },1800);
  }
  const observer = new MutationObserver(notice);
  observer.observe(document.documentElement,{childList:true,subtree:true,characterData:true,attributes:true,attributeFilter:["disabled","aria-disabled","aria-busy","data-testid"]});
  document.addEventListener("input",onInput,true);
  document.addEventListener("change",onInput,true);
  const listener = (request,sender,respond) => {
    if (sender.id!==chrome.runtime.id || !request?.type?.startsWith(C.PREFIX)) return;
    const command=request.type.slice(C.PREFIX.length);
    const task=command==="probe" ? snapshot(request) :
      command==="prepare" ? prepare(request) :
      command==="verify" ? Promise.resolve(verify(request)) :
      command==="project-point" ? Promise.resolve(projectPoint(request)) : null;
    if (!task) return;
    task.then(respond).catch(()=>respond({ok:false,reason:"content-operation-failed"}));
    return true;
  };
  chrome.runtime.onMessage.addListener(listener);
  globalThis.__chatDevKitContinueHelper={dispose(){
    observer.disconnect(); if(timer)clearTimeout(timer);
    document.removeEventListener("input",onInput,true); document.removeEventListener("change",onInput,true);
    try{chrome.runtime.onMessage.removeListener(listener);}catch{}
  }};
  notice();
})();
