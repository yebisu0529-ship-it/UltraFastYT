"use strict";

// Loads the shipped ui/js/i18n.js and ui/js/ai-agent.js into a vm context with a recording DOM.
// Every querySelector() answer is a stable element, so tests read the HTML the real code produced.
// RYTM_UI_DIR points the suite at a copy of ui/ (used to check that the tests fail when the code is broken).

const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const ROOT = path.resolve(__dirname, "..", "..");
const UI = process.env.RYTM_UI_DIR ? path.resolve(process.env.RYTM_UI_DIR) : path.join(ROOT, "ui");

function readUi(rel) {
  return fs.readFileSync(path.join(UI, rel), "utf8");
}

class FakeElement {
  constructor(tag = "div", registry = null) {
    this.tagName = String(tag).toUpperCase();
    this.nodeType = 1;
    this.id = "";
    this.className = "";
    this.innerHTML = "";
    this.textContent = "";
    this.value = "";
    this.disabled = false;
    this.dataset = {};
    this.style = {};
    this.scrollTop = 0;
    this.scrollHeight = 0;
    this.clientHeight = 0;
    this.focused = false;
    this.options = [];
    this.attrs = new Map();
    this.listeners = new Map();
    this.byQuery = new Map();
    this.byQueryAll = new Map();
    this.registry = registry;
    const self = this;
    this.classList = {
      contains: (name) => self.className.split(/\s+/).includes(name),
      add: (...names) => {
        const set = new Set(self.className.split(/\s+/).filter(Boolean));
        names.forEach((name) => set.add(name));
        self.className = [...set].join(" ");
      },
      remove: (...names) => {
        self.className = self.className.split(/\s+/).filter((name) => name && !names.includes(name)).join(" ");
      },
      toggle: (name, force) => {
        const on = force === undefined ? !self.classList.contains(name) : Boolean(force);
        if (on) self.classList.add(name);
        else self.classList.remove(name);
        return on;
      }
    };
  }

  setAttribute(name, value) {
    this.attrs.set(name, String(value));
  }

  getAttribute(name) {
    return this.attrs.has(name) ? this.attrs.get(name) : null;
  }

  hasAttribute(name) {
    return this.attrs.has(name);
  }

  appendChild(child) {
    if (this.registry && child && child.id) this.registry.set(child.id, child);
    return child;
  }

  insertBefore(child) {
    return child;
  }

  prepend() {}

  remove() {}

  resize(height) {
    this.clientHeight = height;
    this.onResize?.([{ target: this }]);
  }

  focus() {
    this.focused = true;
  }

  scrollIntoView() {}

  contains() {
    return false;
  }

  closest() {
    return null;
  }

  addEventListener(type, handler) {
    if (!this.listeners.has(type)) this.listeners.set(type, []);
    this.listeners.get(type).push(handler);
  }

  dispatch(type, event = {}) {
    for (const handler of this.listeners.get(type) || []) handler(event);
  }

  querySelector(selector) {
    if (!this.byQuery.has(selector)) {
      const child = new FakeElement("div", this.registry);
      if (selector.startsWith("#") && /^#[\w-]+$/.test(selector)) child.id = selector.slice(1);
      this.byQuery.set(selector, child);
    }
    return this.byQuery.get(selector);
  }

  // [data-foo] selectors resolve against this element's innerHTML; the same objects come back until it changes,
  // so listeners the code binds after rendering can be fired by the test.
  querySelectorAll(selector) {
    const hit = /^\[data-([a-z0-9-]+)\]$/.exec(selector);
    if (!hit) return [];
    const cached = this.byQueryAll.get(selector);
    if (cached && cached.html === this.innerHTML) return cached.items;
    const items = [];
    const tag = new RegExp(`<([a-z0-9]+)\\b[^>]*?(?<=\\s)data-${hit[1]}(?=[\\s=>/])[^>]*>`, "g");
    for (const match of this.innerHTML.matchAll(tag)) {
      const item = new FakeElement(match[1], this.registry);
      for (const pair of match[0].matchAll(/\bdata-([a-z0-9-]+)(?:="([^"]*)")?/g)) {
        item.dataset[camel(pair[1])] = unescapeAttr(pair[2] ?? "");
      }
      item.disabled = /\sdisabled(\s|>|=)/.test(match[0]);
      items.push(item);
    }
    this.byQueryAll.set(selector, { html: this.innerHTML, items });
    return items;
  }
}

class FakeDocument extends FakeElement {
  constructor() {
    super("#document", new Map());
    this.readyState = "complete";
    this.activeElement = null;
    this.body = new FakeElement("body", this.registry);
    this.head = new FakeElement("head", this.registry);
    this.documentElement = new FakeElement("html", this.registry);
  }

  createElement(tag) {
    return new FakeElement(tag, this.registry);
  }

  getElementById(id) {
    return this.registry.get(id) || null;
  }
}

function httpError(status, message) {
  return Object.assign(new Error(message), { status });
}

// route(method, path, body) returns the JSON the server would send, or throws httpError(...).
// now freezes Date.now() inside the page under test, so two sends land in the same millisecond every time.
function createUi({ locale = "ja", route = () => ({}), previewMode = false, now } = {}) {
  const calls = [];
  const store = new Map([["rytm_locale", locale]]);
  const document = new FakeDocument();
  const sandbox = {
    document,
    navigator: { language: locale, languages: [locale], platform: "Win32", userAgent: "Windows NT 10.0" },
    localStorage: { getItem: (key) => (store.has(key) ? store.get(key) : null), setItem: (key, value) => store.set(key, String(value)) },
    sessionStorage: { getItem: () => null },
    requestAnimationFrame: (fn) => fn(),
    ResizeObserver: class {
      constructor(callback) { this.callback = callback; }
      observe(element) { element.onResize = this.callback; }
    },
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    AbortController,
    Intl,
    console
  };
  sandbox.window = sandbox;
  const windowListeners = new Map();
  sandbox.addEventListener = (type, fn) => windowListeners.set(type, fn);
  vm.createContext(sandbox);
  if (now !== undefined) vm.runInContext(`Date.now = () => ${Number(now)};`, sandbox);

  const run = (rel) => vm.runInContext(readUi(rel), sandbox, { filename: rel });
  run("js/i18n.js");
  sandbox.RYTM.api = {
    previewMode,
    async request(method, requestPath, body) {
      const snapshot = body === undefined ? undefined : JSON.parse(JSON.stringify(body));
      calls.push({ method, path: requestPath, body: snapshot });
      return route(method, requestPath, snapshot);
    }
  };
  run("js/ai-agent.js");

  const agent = sandbox.RYTM.aiAgent;
  const el = (selector) => agent.drawer.querySelector(selector);
  return {
    agent,
    calls,
    document,
    rytm: sandbox.RYTM,
    windowKey: (event) => windowListeners.get("keydown")(event),
    i18n: sandbox.RYTM.i18n,
    el,
    feedHtml: () => el("#rytmAiFeed").innerHTML,
    galleryHtml: () => el("#rytmAiGalleryList").innerHTML,
    chipsHtml: () => el("#rytmAiGalleryGroups").innerHTML,
    noticeHtml: () => el("#rytmAiGalleryNotice").innerHTML,
    callsTo: (method, pathPrefix) => calls.filter((c) => c.method === method && c.path.startsWith(pathPrefix))
  };
}

const settle = async (rounds = 4) => {
  for (let i = 0; i < rounds; i += 1) await new Promise((resolve) => setImmediate(resolve));
};

function camel(attr) {
  return attr.replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
}

function unescapeAttr(value) {
  return value.replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
}

// Every <button> in `html` carrying the data attribute, as the click target the browser would deliver.
function buttonsWith(html, attr) {
  const found = [];
  const tag = new RegExp(`<button\\b[^>]*\\b${attr}="([^"]*)"[^>]*>`, "g");
  for (const match of html.matchAll(tag)) {
    const dataset = {};
    for (const pair of match[0].matchAll(/\bdata-([a-z0-9-]+)="([^"]*)"/g)) {
      dataset[camel(pair[1])] = unescapeAttr(pair[2]);
    }
    const target = {
      dataset,
      disabled: /\sdisabled(\s|>|=)/.test(match[0]),
      value: unescapeAttr(match[1]),
      closest(selector) {
        const hit = /^\[data-([a-z0-9-]+)\]$/.exec(selector);
        return hit && camel(hit[1]) in dataset ? target : null;
      }
    };
    found.push(target);
  }
  return found;
}

function click(target, isTrusted = true) {
  return { target, isTrusted };
}

const VOID_TAGS = new Set(["input", "br", "img", "hr", "meta", "link", "wbr"]);

// Generated markup goes through innerHTML, where a stray tag silently reshapes the page.
function assertWellFormed(html, label) {
  const open = [];
  for (const match of html.matchAll(/<(\/?)([a-zA-Z][\w-]*)\b[^>]*?(\/?)>/g)) {
    const name = match[2].toLowerCase();
    if (VOID_TAGS.has(name) || match[3]) continue;
    if (!match[1]) {
      open.push(name);
    } else if (open.pop() !== name) {
      throw new Error(`${label}: </${name}> does not close the open <${name}> element`);
    }
  }
  if (open.length) throw new Error(`${label}: unclosed <${open.join("> <")}>`);
}

module.exports = { ROOT, UI, readUi, createUi, httpError, settle, buttonsWith, click, assertWellFormed };
