"use strict";

// Boots the shipped ui/index.html, themes.js, i18n.js, youtube-axis.js and app.js against a small DOM
// parsed from the real markup, so input reaches the player the way a browser delivers it: capture from
// window down to the target, then bubbling back up to document and window (where app.js routes keys).
// Time is a fake clock; the media element and the backend API are fakes that play the browser and the
// Rust server, and they record what the page asked of them.

const vm = require("node:vm");
const { readUi, settle } = require("./harness.js");

const VOID = new Set(["img", "input", "br", "hr", "meta", "link", "source", "track"]);
const decode = (text) => text.replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&quot;", '"').replaceAll("&#39;", "'").replaceAll("&amp;", "&");
const dashed = (key) => `data-${String(key).replace(/[A-Z]/g, (ch) => `-${ch.toLowerCase()}`)}`;

// Fields are non-enumerable so a failed assertion never prints a node through the whole page.
function hide(target, fields) {
  for (const [name, value] of Object.entries(fields)) Object.defineProperty(target, name, { value, writable: true, configurable: true });
  return target;
}

class Text {
  constructor(data) {
    hide(this, { data, parent: null });
  }
}

class El {
  constructor(doc, tag) {
    const names = () => (this.attrs.get("class") || "").split(/\s+/).filter(Boolean);
    hide(this, {
      doc, tagName: tag.toUpperCase(), nodeType: 1, parent: null, nodes: [], html: "", value: "", rect: null,
      attrs: new Map(),
      listeners: new Map(),
      style: { setProperty(name, value) { this[name] = String(value); }, removeProperty(name) { delete this[name]; }, getPropertyValue(name) { return this[name] || ""; } },
      dataset: new Proxy({}, {
        get: (_, key) => (typeof key === "string" ? this.attrs.get(dashed(key)) : undefined),
        set: (_, key, value) => Boolean(this.attrs.set(dashed(key), String(value))),
        deleteProperty: (_, key) => this.attrs.delete(dashed(key)) || true
      }),
      classList: {
        contains: (name) => names().includes(name),
        add: (...added) => this.attrs.set("class", [...new Set([...names(), ...added])].join(" ")),
        remove: (...gone) => this.attrs.set("class", names().filter((name) => !gone.includes(name)).join(" ")),
        toggle: (name, force) => {
          const on = force === undefined ? !names().includes(name) : Boolean(force);
          this.classList[on ? "add" : "remove"](name);
          return on;
        }
      }
    });
  }

  get id() { return this.attrs.get("id") || ""; }
  set id(value) { this.attrs.set("id", value); }
  get className() { return this.attrs.get("class") || ""; }
  set className(value) { this.attrs.set("class", value); }
  get title() { return this.attrs.get("title") || ""; }
  set title(value) { this.attrs.set("title", value); }
  get src() { return this.attrs.get("src") || ""; }
  set src(value) { this.attrs.set("src", value); }
  get hidden() { return this.attrs.has("hidden"); }
  set hidden(on) { if (on) this.attrs.set("hidden", ""); else this.attrs.delete("hidden"); }
  get disabled() { return this.attrs.has("disabled"); }
  set disabled(on) { if (on) this.attrs.set("disabled", ""); else this.attrs.delete("disabled"); }
  get children() { return this.nodes.filter((node) => node instanceof El); }
  get parentNode() { return this.parent; }
  get parentElement() { return this.parent instanceof El ? this.parent : null; }
  get isConnected() { return this.doc.documentElement.contains(this); }
  get offsetWidth() { return 0; }
  get offsetHeight() { return 0; }
  get isContentEditable() { return false; }
  get textContent() { return this.nodes.map((node) => (node instanceof El ? node.textContent : node.data)).join(""); }
  set textContent(value) { this.nodes = [new Text(String(value))]; }
  get innerHTML() { return this.html; }
  set innerHTML(value) {
    this.html = String(value);
    this.nodes = [];
    for (const node of parse(this.doc, this.html)) this.appendChild(node);
  }

  place(nodes, at) {
    for (const node of nodes) {
      if (node.parent) node.parent.nodes = node.parent.nodes.filter((other) => other !== node);
      node.parent = this;
    }
    this.nodes.splice(at, 0, ...nodes);
  }

  appendChild(node) { this.place([node], this.nodes.length); return node; }
  append(...nodes) { this.place(nodes.map((node) => (node instanceof El ? node : new Text(String(node)))), this.nodes.length); }
  prepend(node) { this.place([node], 0); }
  after(node) { this.parent.place([node], this.parent.nodes.indexOf(this) + 1); }
  before(node) { this.parent.place([node], this.parent.nodes.indexOf(this)); }
  replaceChildren(...nodes) { this.nodes = []; this.append(...nodes); }
  insertBefore(node, ref) {
    const at = ref ? this.nodes.indexOf(ref) : -1;
    this.place([node], at < 0 ? this.nodes.length : at);
    return node;
  }
  replaceChild(next, old) {
    const at = this.nodes.indexOf(old);
    old.parent = null;
    this.nodes.splice(at, 1);
    this.place([next], at);
    return old;
  }
  remove() { if (this.parent) this.parent.nodes = this.parent.nodes.filter((node) => node !== this); this.parent = null; }
  insertAdjacentHTML(where, html) {
    const nodes = parse(this.doc, html);
    if (where === "beforeend") this.place(nodes, this.nodes.length);
    else this.parent.place(nodes, this.parent.nodes.indexOf(this) + (where === "afterend" ? 1 : 0));
  }

  contains(other) {
    for (let node = other; node; node = node.parent) if (node === this) return true;
    return false;
  }

  matches(selector) { return selectors(selector).some((chain) => matchChain(this, chain)); }
  closest(selector) {
    for (let node = this; node instanceof El; node = node.parent) if (node.matches(selector)) return node;
    return null;
  }
  querySelectorAll(selector) {
    const found = [];
    const walk = (el) => el.children.forEach((child) => { if (child.matches(selector)) found.push(child); walk(child); });
    walk(this);
    return found;
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }

  setAttribute(name, value) { this.attrs.set(name, String(value)); }
  getAttribute(name) { return this.attrs.has(name) ? this.attrs.get(name) : null; }
  hasAttribute(name) { return this.attrs.has(name); }
  removeAttribute(name) { this.attrs.delete(name); }
  addEventListener(type, handler, options) { addListener(this, type, handler, options); }
  removeEventListener(type, handler) { removeListener(this, type, handler); }
  // Like a browser: focusout on the element losing focus, then focusin on this one; both bubble.
  focus() {
    const previous = this.doc.activeElement;
    if (previous === this) return;
    this.doc.activeElement = this;
    if (previous instanceof El && previous !== this.doc.body) fire(previous, "focusout", { relatedTarget: this });
    fire(this, "focusin", { relatedTarget: previous });
  }
  blur() {
    if (this.doc.activeElement !== this) return;
    this.doc.activeElement = this.doc.body;
    fire(this, "focusout", { relatedTarget: null });
  }
  select() {}
  click() { fire(this, "click", { button: 0, pointerType: "" }); }
  getContext() { return null; }
  getClientRects() { return [this.getBoundingClientRect()]; }
  getBoundingClientRect() { return this.rect || { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 }; }
  setPointerCapture() {}
  releasePointerCapture() {}
  scrollIntoView() {}
}

// Plays the browser's part for <video>: play() and pause() change state and fire the media events.
class Media extends El {
  constructor(doc, tag) {
    super(doc, tag);
    Object.assign(this, {
      paused: true, ended: false, currentTime: 0, duration: NaN, readyState: 0, videoWidth: 0, videoHeight: 0,
      playbackRate: 1, preservesPitch: true, muted: false, volume: 1, playsInline: true, preload: "auto",
      buffered: { length: 0, start: () => 0, end: () => 0 }
    });
  }
  play() {
    if (this.paused) {
      this.paused = false;
      this.ended = false;
      fire(this, "play");
      fire(this, "playing");
    }
    return Promise.resolve();
  }
  pause() {
    if (this.paused) return;
    this.paused = true;
    fire(this, "pause");
  }
  load() {}
}

function addListener(target, type, handler, options) {
  const capture = typeof options === "boolean" ? options : Boolean(options?.capture);
  const list = target.listeners.get(type) || [];
  list.push({ handler, capture, once: Boolean(options?.once) });
  target.listeners.set(type, list);
}

function removeListener(target, type, handler) {
  target.listeners.set(type, (target.listeners.get(type) || []).filter((entry) => entry.handler !== handler));
}

// Capture from window down to the target's parent, then the target, then bubbling back up to window.
function fire(target, type, init = {}) {
  const event = {
    type, target, isTrusted: true, defaultPrevented: false, detail: 1, button: 0,
    preventDefault() { this.defaultPrevented = true; },
    stopPropagation() { this.stopped = true; },
    stopImmediatePropagation() { this.stopped = true; this.stoppedNow = true; },
    composedPath: () => [],
    ...init
  };
  const doc = target.doc || target;
  const path = [];
  for (let node = target; node instanceof El; node = node.parent) path.push(node);
  if (!(target instanceof El)) path.push(target);
  if (target !== doc.window) {
    if (target !== doc) path.push(doc);
    path.push(doc.window);
  }
  const run = (node, phase) => {
    for (const entry of [...(node.listeners.get(type) || [])]) {
      if (event.stoppedNow) return;
      if (phase === "capture" && !entry.capture) continue;
      if (phase === "bubble" && entry.capture) continue;
      if (entry.once) removeListener(node, type, entry.handler);
      event.currentTarget = node;
      entry.handler(event);
    }
  };
  for (const node of path.slice(1).reverse()) {
    run(node, "capture");
    if (event.stopped) return event;
  }
  run(path[0], "target");
  for (const node of path.slice(1)) {
    if (event.stopped) break;
    run(node, "bubble");
  }
  return event;
}

function parse(doc, html) {
  const top = [];
  const open = [];
  const add = (node) => {
    const parent = open.at(-1);
    if (!parent) top.push(node);
    else {
      node.parent = parent;
      parent.nodes.push(node);
    }
  };
  const token = /<!--[\s\S]*?-->|<![^>]*>|<\/([a-zA-Z][\w-]*)\s*>|<([a-zA-Z][\w-]*)((?:\s+[^\s=>\/]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+))?)*)\s*(\/?)>|([^<]+)/g;
  for (const [, closing, tag, attributes, selfClosing, text] of html.matchAll(token)) {
    if (closing) {
      const at = open.findLastIndex((el) => el.tagName === closing.toUpperCase());
      if (at >= 0) open.length = at;
    } else if (tag) {
      const el = tag.toLowerCase() === "video" || tag.toLowerCase() === "audio" ? new Media(doc, tag) : new El(doc, tag);
      for (const [, name, double, single, bare] of attributes.matchAll(/([^\s=>\/]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g)) {
        el.attrs.set(name, decode(double ?? single ?? bare ?? ""));
      }
      if (el.attrs.has("value")) el.value = el.attrs.get("value");
      add(el);
      if (!selfClosing && !VOID.has(tag.toLowerCase())) open.push(el);
    } else if (text !== undefined) {
      add(new Text(decode(text)));
    }
  }
  return top;
}

function split(source, separator) {
  const parts = [];
  let depth = 0;
  let part = "";
  for (const ch of source) {
    if (ch === "(" || ch === "[") depth++;
    if (ch === ")" || ch === "]") depth--;
    if (depth === 0 && separator.test(ch)) {
      parts.push(part);
      part = "";
    } else part += ch;
  }
  return [...parts, part].map((piece) => piece.trim()).filter(Boolean);
}

const selectorCache = new Map();

// An unsupported selector throws, so the page can never pass on a query this DOM answered with nothing.
function selectors(source) {
  if (!selectorCache.has(source)) {
    selectorCache.set(source, split(source, /,/).map((chain) => split(chain.replace(/\s*>\s*/g, " "), /\s/).map(compound)));
  }
  return selectorCache.get(source);
}

function compound(source) {
  const tests = [];
  let rest = source;
  const take = (pattern) => {
    const hit = pattern.exec(rest);
    if (hit) rest = rest.slice(hit[0].length);
    return hit;
  };
  let hit = take(/^[a-zA-Z][\w-]*/);
  if (hit) {
    const tag = hit[0].toUpperCase();
    tests.push((el) => el.tagName === tag);
  }
  while (rest) {
    if ((hit = take(/^#([\w-]+)/))) {
      const id = hit[1];
      tests.push((el) => el.id === id);
    } else if ((hit = take(/^\.([\w-]+)/))) {
      const name = hit[1];
      tests.push((el) => el.classList.contains(name));
    } else if ((hit = take(/^\[([\w-]+)(?:="([^"]*)")?\]/))) {
      const [, name, value] = hit;
      tests.push((el) => el.attrs.has(name) && (value === undefined || el.attrs.get(name) === value));
    } else if ((hit = take(/^:not\(([^()]*)\)/))) {
      const inner = hit[1];
      tests.push((el) => !el.matches(inner));
    } else if ((hit = take(/^:disabled/))) {
      tests.push((el) => el.disabled);
    } else {
      throw new Error(`selector not supported by the test DOM: ${source}`);
    }
  }
  return (el) => tests.every((check) => check(el));
}

function matchChain(el, chain) {
  if (!chain.at(-1)(el)) return false;
  let at = chain.length - 2;
  for (let node = el.parent; at >= 0 && node instanceof El; node = node.parent) if (chain[at](node)) at--;
  return at < 0;
}

const VIDEO = {
  id: "aaaaaaaaaaa", title: "First <b>video</b>", channel: "Alpha & Co", channel_id: "UCalpha", duration_ms: 120_000, thumbnail_url: "https://i.ytimg.com/a.jpg",
  chapters: [{ title: "Intro", start_ms: 0 }, { title: "Middle <tag>", start_ms: 40_000 }, { title: "Finale", start_ms: 90_000 }]
};
const RELATED = [
  { id: "bbbbbbbbbbb", title: "Second <i>clip</i>", channel: "Beta", duration_ms: 200_000, thumbnail_url: 'https://i.ytimg.com/b.jpg" onerror="bad' },
  { id: "ccccccccccc", title: "Third", channel: "Gamma", duration_ms: 60_000, thumbnail_url: "https://i.ytimg.com/c.jpg" }
];

// The Rust server's settings outlive a page: the desktop app serves every launch from a new port, so a
// second page with a fresh localStorage (a new origin) still boots from what the first one saved.
function createServer(settings = {}) {
  return { settings: JSON.parse(JSON.stringify(settings)) };
}

function createPage({ locale = "en", theme = "studio-noir", reducedMotion = false, platform = "Win32", store = new Map(), server = createServer(), axis = "music" } = {}) {
  let now = 0;
  let timerId = 0;
  const timers = new Map();
  const frames = new Map();
  const calls = { setVolume: [], play: [], pause: [], resume: [], ended: [], sleep: [], seek: [], copies: [], fullscreen: [], switchAxis: [], settings: [] };
  const apiListeners = new Map();
  const media = new Map();
  // name -> requests the test answers itself, in call order (see page.gate).
  const gates = new Map();
  let lastEnded = null;
  if (!store.has("rytm_locale")) store.set("rytm_locale", locale);

  const doc = hide({ nodeType: 9, parent: null }, {
    listeners: new Map(), visibilityState: "visible", hidden: false, title: "", documentElement: null, body: null,
    activeElement: null, fullscreenElement: null, window: null
  });
  hide(doc, {
    addEventListener: (type, handler, options) => addListener(doc, type, handler, options),
    removeEventListener: (type, handler) => removeListener(doc, type, handler),
    createElement: (tag) => (["video", "audio"].includes(String(tag).toLowerCase()) ? new Media(doc, tag) : new El(doc, tag)),
    getElementById: (id) => doc.documentElement.querySelectorAll(`#${id}`)[0] || null,
    querySelector: (selector) => doc.documentElement.querySelector(selector),
    querySelectorAll: (selector) => doc.documentElement.querySelectorAll(selector),
    exitFullscreen: async () => {
      calls.fullscreen.push("exit");
      doc.fullscreenElement = null;
      fire(doc, "fullscreenchange");
    },
    execCommand: () => true
  });
  doc.documentElement = parse(doc, readUi("index.html")).find((node) => node instanceof El);
  doc.documentElement.setAttribute("data-theme", theme);
  doc.body = doc.documentElement.querySelector("body");
  doc.activeElement = doc.body;

  const mediaQuery = (query) => {
    if (!media.has(query)) {
      const listeners = new Set();
      media.set(query, {
        matches: query.includes("reduced-motion") ? reducedMotion : false,
        addEventListener: (_, fn) => listeners.add(fn),
        addListener: (fn) => listeners.add(fn),
        removeEventListener: (_, fn) => listeners.delete(fn),
        change(matches) {
          this.matches = matches;
          listeners.forEach((fn) => fn({ matches }));
        }
      });
    }
    return media.get(query);
  };

  const api = {
    previewMode: false,
    bootstrap: { rustyoutube_compiled: true, axis },
    normalizeAxis: (axis) => (String(axis || "").toLowerCase() === "youtube" ? "youtube" : "music"),
    on(event, fn) {
      if (!apiListeners.has(event)) apiListeners.set(event, new Set());
      apiListeners.get(event).add(fn);
      return () => apiListeners.get(event)?.delete(fn);
    },
    ipc() {},
    init: async () => ({ health: { axis: "music" } }),
    getSettings: async () => JSON.parse(JSON.stringify(server.settings)),
    getPlayerState: async () => null,
    authStatus: async () => null,
    getPlaylists: async () => null,
    getLiked: async () => null,
    getUpdateStatus: async () => null,
    setVolume: async (args) => { calls.setVolume.push({ ...args }); return null; },
    play: async (command) => { calls.play.push(command.video_id || command.video?.id); return null; },
    pause: async () => { calls.pause.push(now); return null; },
    resume: async () => { calls.resume.push(now); return null; },
    seek: async (ms) => { calls.seek.push(ms); return null; },
    // Like the Rust server, a second end of one video in one sync epoch is ignored.
    videoEnded: async (id, epoch) => {
      if (lastEnded === `${id}@${epoch}`) return null;
      lastEnded = `${id}@${epoch}`;
      calls.ended.push(id);
      return null;
    },
    switchAxis: async (axis) => { calls.switchAxis.push(axis); return null; },
    setSleepTimer: async (payload) => {
      calls.sleep.push({ ...payload });
      const active = payload.mode !== "off";
      return { active, mode: payload.mode, minutes: payload.minutes ?? null, remaining_ms: active && payload.minutes ? payload.minutes * 60_000 : 0, fading: false };
    },
    getSleepTimer: async () => ({ active: false, mode: "off", remaining_ms: 0 }),
    putSettings: async (config) => {
      calls.settings.push(JSON.parse(JSON.stringify(config)));
      server.settings = JSON.parse(JSON.stringify(config));
      return config;
    },
    setAbLoop: async () => null,
    prefetchMedia: async () => null,
    // Each video's related list is every other known video, so history-skipping can be observed.
    getYoutubeVideo: async (id) => ({
      video: [VIDEO, ...RELATED].find((v) => v.id === id) || { id, title: id, duration_ms: 60_000 },
      related: [VIDEO, ...RELATED].filter((v) => v.id !== id),
      captions: [{ lang_code: "en", name: "English" }]
    }),
    getYoutubeStreams: async () => ({ formats: [] }),
    getSponsorBlock: async () => ({ segments: [] }),
    getSubscriptions: async () => ({ subscriptions: [] }),
    getSubscriptionFeed: async () => ({ items: [] }),
    getWatchLater: async () => ({ items: [] }),
    getYoutubeProgress: async () => ({ items: [] }),
    saveYoutubeProgress: async () => null,
    getYoutubeHome: async () => ({ sections: [{ title: "Recommended", items: RELATED }] }),
    getYoutubeChannelVideos: async () => ({ channel_name: "Alpha & Co", items: RELATED }),
    searchYoutube: async () => ({ items: [] }),
    videoStreamUrl: (id, { quality } = {}) => `/api/stream/video/${id}?quality=${quality}`,
    audioStreamUrl: (id) => `/api/stream/audio/${id}`,
    request: async () => ""
  };
  // A gated request waits until the test answers it: resolve() lets the fake server handle it (or answers
  // with the given value), reject() fails it, as a slow or failing network would.
  for (const [name, handle] of Object.entries(api)) {
    if (typeof handle !== "function" || ["on", "ipc", "normalizeAxis", "videoStreamUrl", "audioStreamUrl"].includes(name)) continue;
    api[name] = (...args) => {
      const answer = gates.get(name)?.shift();
      return answer ? answer(args, handle) : handle(...args);
    };
  }

  const sandbox = vm.createContext({
    document: doc,
    Node: El,
    navigator: {
      language: locale, languages: [locale], platform, userAgent: "Mozilla/5.0",
      clipboard: { writeText: async (text) => { calls.copies.push(text); } }
    },
    localStorage: {
      getItem: (key) => (store.has(key) ? store.get(key) : null),
      setItem: (key, value) => store.set(key, String(value)),
      removeItem: (key) => store.delete(key)
    },
    sessionStorage: { getItem: () => null, setItem() {} },
    performance: { now: () => now },
    console,
    innerWidth: 1280,
    innerHeight: 800,
    setTimeout: (fn, ms = 0) => { timers.set(++timerId, { fn, at: now + Math.max(0, ms) }); return timerId; },
    clearTimeout: (id) => timers.delete(id),
    setInterval: (fn, ms = 0) => { timers.set(++timerId, { fn, at: now + ms, every: Math.max(1, ms) }); return timerId; },
    clearInterval: (id) => timers.delete(id),
    requestAnimationFrame: (fn) => { frames.set(++timerId, fn); return timerId; },
    cancelAnimationFrame: (id) => frames.delete(id),
    getComputedStyle: () => ({ visibility: "visible", getPropertyValue: () => "" }),
    ResizeObserver: class { observe() {} unobserve() {} disconnect() {} },
    MutationObserver: class { observe() {} disconnect() {} },
    IntersectionObserver: class { observe() {} unobserve() {} disconnect() {} },
    URL, URLSearchParams, AbortController, Blob, Intl
  });
  hide(sandbox, { listeners: new Map(), doc });
  sandbox.window = sandbox;
  sandbox.addEventListener = (type, handler, options) => addListener(sandbox, type, handler, options);
  sandbox.removeEventListener = (type, handler) => removeListener(sandbox, type, handler);
  sandbox.matchMedia = mediaQuery;
  doc.window = sandbox;

  const run = (file, transform = (source) => source) => vm.runInContext(transform(readUi(file)), sandbox, { filename: file });
  run("js/themes.js");
  run("js/i18n.js");
  run("js/youtube-axis.js");
  Object.assign(sandbox.RYTM, {
    api,
    svgArt: () => "data:image/svg+xml,art",
    commandPalette: { isOpen: () => false, open() {}, close() {}, toggle() {}, init() {} },
    miniPlayer: { enabled: false, toggle() {}, setEnabled() {}, init() {}, pushSpectrum() {}, syncFromSnapshot() {} }
  });
  run("js/app.js", (source) => source.replace(
    'document.addEventListener("DOMContentLoaded", boot);',
    "window.testApp = { state, boot, wireGlobalEvents, mountYoutubeAxis, setAxisUI, applySleepTimerState, openShortcutsModal };"
  ));
  const app = sandbox.testApp;
  const player = sandbox.RYTM.youtubeAxis;
  const $ = (id) => doc.getElementById(id);

  const page = {
    app, player, doc, calls, store, server, frames, media: mediaQuery, api, $,
    rytm: sandbox.RYTM,
    get now() { return now; },
    hidden: (id) => $(id)?.classList.contains("hidden") !== false,
    video: () => $("ytVideoEl"),
    frame: () => $("ytPlayerFrame"),
    // Runs the pending animation frames once; returns how many the callbacks scheduled again.
    runFrames() {
      const pending = [...frames.values()];
      frames.clear();
      for (const fn of pending) fn(now);
      return frames.size;
    },
    emit(event, payload) {
      for (const fn of apiListeners.get(event) || []) fn(payload);
    },
    // The next call to api[name] waits for the test. Returns { called, args, resolve(value?), reject(error?) };
    // an answer given before the call arrives applies when it does.
    gate(name) {
      const control = { called: false, args: null };
      let answer = null;
      let early = null;
      const decide = (how, value) => (answer ? answer(how, value) : (early = [how, value]));
      control.resolve = (value) => decide("resolve", value);
      control.reject = (error = new Error(`${name} failed`)) => decide("reject", error);
      if (!gates.has(name)) gates.set(name, []);
      gates.get(name).push((args, handle) => new Promise((resolve, reject) => {
        // Copied into this realm, so deepStrictEqual compares the payload and not the page's prototypes.
        Object.assign(control, { called: true, args: JSON.parse(JSON.stringify(args)) });
        answer = (how, value) => {
          if (how === "reject") return reject(value);
          const handled = handle(...args);
          return resolve(value === undefined ? handled : value);
        };
        if (early) answer(...early);
      }));
      return control;
    },
    advance(ms) {
      const end = now + ms;
      for (;;) {
        const next = [...timers.entries()].filter(([, timer]) => timer.at <= end).sort((a, b) => a[1].at - b[1].at)[0];
        if (!next) break;
        const [id, timer] = next;
        now = timer.at;
        if (timer.every) timer.at += timer.every;
        else timers.delete(id);
        timer.fn();
      }
      now = end;
    },
    fire,
    // Keys reach the focused element and bubble to document and window, where app.js routes them.
    key(name, init = {}) {
      return fire(doc.activeElement || doc.body, "keydown", { key: name, code: init.code || "", ...init });
    },
    keyup(name, init = {}) {
      return fire(doc.activeElement || doc.body, "keyup", { key: name, ...init });
    },
    pointer(type, target, init = {}) {
      return fire(target, type, { pointerId: 1, pointerType: "mouse", isPrimary: true, button: 0, clientX: 320, clientY: 180, ...init });
    },
    // A mouse or pen click on the video surface: pointerdown, pointerup, click.
    click(target, init = {}) {
      page.pointer("pointerdown", target, init);
      page.pointer("pointerup", target, init);
      return page.pointer("click", target, init);
    },
    tap(x, init = {}) {
      return page.click(page.video(), { pointerType: "touch", clientX: x, ...init });
    },
    // Opens the YouTube axis on a video and plays it, as the command palette's play path does.
    async watch(video = VIDEO) {
      app.setAxisUI("youtube");
      await player.activate(video.id, 0, { notifyBackend: false, videoHint: video });
      await settle(8);
      const frame = page.frame();
      frame.rect = { left: 0, top: 0, right: 640, bottom: 360, width: 640, height: 360 };
      frame.requestFullscreen = async () => {
        calls.fullscreen.push("enter");
        doc.fullscreenElement = frame;
        fire(doc, "fullscreenchange");
      };
      const el = page.video();
      Object.assign(el, { duration: video.duration_ms / 1000, readyState: 4, videoWidth: 1280, videoHeight: 720 });
      fire(el, "loadedmetadata");
      fire(el, "loadeddata");
      fire(el, "canplay");
      await settle();
      return el;
    },
    endVideo() {
      const el = page.video();
      el.currentTime = el.duration;
      el.paused = true;
      el.ended = true;
      fire(el, "pause");
      fire(el, "ended");
    }
  };

  return page;
}

// The page wired the way the other tests need it, without app.js's boot().
function openPage(options) {
  const page = createPage(options);
  page.app.wireGlobalEvents();
  page.app.mountYoutubeAxis();
  return page;
}

// The page as the desktop app starts it: app.js's boot() loads the server's settings.
async function bootPage(options = {}) {
  const page = createPage(options);
  if (page.server.settings.locale === undefined) page.server.settings.locale = options.locale || "en";
  await page.app.boot();
  await settle(8);
  return page;
}

module.exports = { openPage, bootPage, createServer, VIDEO, RELATED, settle };
