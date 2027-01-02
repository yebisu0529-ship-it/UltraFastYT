"use strict";

// Runs the shipped ui/index.html, ui/js/i18n.js and ui/js/app.js against a small DOM parsed from the real markup,
// then uses the queue drawer, the dock and the track menu the way a listener would. The server here answers queue
// edits with the queue alone, as the real one does, so the next-track hint only arrives with a full snapshot.

const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const { inspect } = require("node:util");
const { readUi, settle, assertWellFormed } = require("./harness.js");

const VOID = new Set(["img", "input", "br", "hr", "meta", "link"]);
const decode = (text) => text.replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&quot;", '"').replaceAll("&#39;", "'").replaceAll("&amp;", "&");
const dashed = (key) => `data-${String(key).replace(/[A-Z]/g, (ch) => `-${ch.toLowerCase()}`)}`;

// A failed assertion prints its operands a thousand levels deep. A node whose parent, children and document were
// printable fields would be printed through every path across the page, so every field of this DOM is non-enumerable.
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
      doc, tagName: tag.toUpperCase(), nodeType: 1, parent: null, nodes: [], html: "", value: "", inert: false, focusOptions: undefined,
      attrs: new Map(),
      listeners: new Map(),
      style: { setProperty(name, value) { this[name] = value; }, removeProperty(name) { delete this[name]; }, getPropertyValue(name) { return this[name] || ""; } },
      dataset: new Proxy({}, {
        get: (_, key) => (typeof key === "string" ? this.attrs.get(dashed(key)) : undefined),
        set: (_, key, value) => Boolean(this.attrs.set(dashed(key), String(value)))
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
  get isConnected() { return this.doc.documentElement.contains(this); }
  get previousElementSibling() { return this.sibling(-1); }
  get nextElementSibling() { return this.sibling(1); }
  get offsetHeight() { return 0; }
  get offsetWidth() { return 0; }

  sibling(step) {
    const all = this.parent ? this.parent.children : [];
    return all[all.indexOf(this) + step] || null;
  }

  get textContent() { return this.nodes.map((node) => (node instanceof El ? node.textContent : node.data)).join(""); }
  set textContent(value) { this.nodes = [new Text(String(value))]; }
  // The words written straight into this element, without those of its child elements (a toast and its button).
  get ownText() { return this.nodes.filter((node) => node instanceof Text).map((node) => node.data).join("").trim(); }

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
  prepend(node) { this.place([node], 0); }
  after(node) { this.parent.place([node], this.parent.nodes.indexOf(this) + 1); }
  replaceChildren() { this.nodes = []; }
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

  addEventListener(type, handler, options) {
    this.listeners.set(type, [...(this.listeners.get(type) || []), { handler, once: Boolean(options?.once) }]);
  }

  removeEventListener(type, handler) {
    this.listeners.set(type, (this.listeners.get(type) || []).filter((entry) => entry.handler !== handler));
  }

  focus(options) {
    this.doc.activeElement = this;
    this.focusOptions = options;
  }

  blur() { if (this.doc.activeElement === this) this.doc.activeElement = this.doc.body; }
  select() {}
  getContext() { return null; }
  getBoundingClientRect() { return { top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 }; }
  scrollIntoView(options) { this.doc.scrolled.push({ el: this, options }); }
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
      const el = new El(doc, tag);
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

// Splits on a separator that sits outside brackets and parentheses.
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

// A selector list as chains of compound tests, right-most last. An unsupported selector throws, so the code under
// test can never pass on a query this DOM silently answered with nothing.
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

// Delivers an event the way the browser does: target first, then each ancestor, then the document.
function fire(el, type, init = {}) {
  const event = {
    type, target: el, isTrusted: true, detail: 1, defaultPrevented: false, stopped: false,
    preventDefault() { this.defaultPrevented = true; },
    stopPropagation() { this.stopped = true; },
    composedPath: () => [],
    ...init
  };
  const doc = el.doc;
  for (let node = el; node && !event.stopped; node = node.parent || (node === doc ? null : doc)) {
    for (const entry of [...(node.listeners.get(type) || [])]) {
      if (entry.once) node.removeEventListener(type, entry.handler);
      event.currentTarget = node;
      entry.handler(event);
    }
  }
  return event;
}

const key = (el, name, init = {}) => fire(el, "keydown", { key: name, ...init });

const named = (el) => {
  if (!(el instanceof El)) return String(el);
  const row = el.closest("[data-qtrack]")?.dataset.qtrack;
  return `<${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ""}${el.dataset.qact ? ` ${el.dataset.qact}` : ""}${row ? ` of ${row}` : ""}>`;
};

// Elements are compared by identity and named in a few words: "focus: <button play of ccc>, wanted <button#queueCloseBtn>".
const same = (actual, expected, label = "element") => assert.ok(actual === expected, `${label}: ${named(actual)}, wanted ${named(expected)}`);

const track = (id, title, artist, seconds) => ({ id, title, artist, thumbnail_url: `art-${id}`, duration_ms: seconds * 1000 });
const A = track("aaaaaaaaaaa", "Alpha", "Aoi", 180);
const B = track("bbbbbbbbbbb", "Bravo", "Beni", 240);
const C = track("ccccccccccc", "Charlie", "Chika", 120);
const D = track("ddddddddddd", "Delta", "Dai", 200);
const X = track("xxxxxxxxxxx", "Xenon <b>", "Xiu & Co", 100);

// Keeps the queue the way the server does and answers every edit with the queue alone.
function createServer(tracks, current) {
  const queue = { items: tracks.slice(), current_index: tracks.length ? current : null, shuffle: false, repeat: "off", autoplay_radio: false };
  const calls = [];
  const copy = (value) => JSON.parse(JSON.stringify(value));
  const answer = (name, args, edit) => {
    calls.push([name, ...copy(args)]);
    edit();
    if (Number.isSafeInteger(queue.revision)) queue.revision++;
    return copy(queue);
  };
  return {
    queue,
    calls,
    api: {
      previewMode: false,
      normalizeAxis: (axis) => axis,
      updateQueue: async (payload) => answer("updateQueue", [payload], () => {
        if (typeof payload.shuffle === "boolean") queue.shuffle = payload.shuffle;
        queue.items.push(...copy(payload.tracks));
      }),
      playNext: async (added) => answer("playNext", [added], () => queue.items.splice((queue.current_index ?? -1) + 1, 0, copy(added))),
      removeQueueIndex: async (index) => answer("removeQueueIndex", [index], () => {
        queue.items.splice(index, 1);
        if (queue.current_index > index) queue.current_index--;
      }),
      reorderQueue: async (from, to) => answer("reorderQueue", [from, to], () => queue.items.splice(to, 0, ...queue.items.splice(from, 1))),
      getPlayerState: async () => null
    },
    // A full playback snapshot: the only message that carries the server's own idea of the next track.
    snapshot(extra = {}) {
      const playing = queue.items[queue.current_index] || null;
      return { status: "paused", current_track: copy(playing), position_ms: 0, duration_ms: playing?.duration_ms || 0, queue: copy(queue), ...copy(extra) };
    }
  };
}

function openPage({ locale = "ja", tracks = [A, B, C, D], current = 1 } = {}) {
  const server = createServer(tracks, current);
  const doc = hide({}, { nodeType: 9, parent: null, listeners: new Map(), scrolled: [], visibilityState: "visible", title: "", documentElement: null, body: null, activeElement: null });
  hide(doc, {
    addEventListener: El.prototype.addEventListener,
    removeEventListener: El.prototype.removeEventListener,
    createElement: (tag) => new El(doc, tag),
    getElementById: (id) => doc.documentElement.querySelectorAll(`#${id}`)[0] || null,
    querySelector: (selector) => doc.documentElement.querySelector(selector),
    querySelectorAll: (selector) => doc.documentElement.querySelectorAll(selector)
  });
  doc.documentElement = parse(doc, readUi("index.html")).find((node) => node instanceof El);
  doc.body = doc.documentElement.querySelector("body");
  doc.activeElement = doc.body;

  let now = 0;
  const timers = [];
  const store = new Map([["rytm_locale", locale]]);
  const sandbox = vm.createContext({
    document: doc,
    Node: El,
    navigator: { language: locale, languages: [locale] },
    localStorage: { getItem: (name) => store.get(name) ?? null, setItem: (name, value) => store.set(name, String(value)) },
    performance,
    console,
    innerWidth: 1280,
    innerHeight: 800,
    setTimeout: (run, ms = 0) => timers.push({ run, due: now + ms }),
    clearTimeout: (id) => { if (timers[id - 1]) timers[id - 1].run = null; },
    setInterval: () => 0,
    clearInterval() {}
  });
  sandbox.window = sandbox;
  sandbox.addEventListener = () => {};
  sandbox.removeEventListener = () => {};
  sandbox.matchMedia = () => ({ matches: false, addEventListener() {} });
  const run = (file, transform = (source) => source) => vm.runInContext(transform(readUi(file)), sandbox, { filename: file });
  run("js/i18n.js", (source) => source.replace("const LOCALE_STORAGE_KEY", "window.localeTables = DICT; const LOCALE_STORAGE_KEY"));
  Object.assign(sandbox.RYTM, { api: server.api, miniPlayer: { enabled: false }, youtubeAxis: { deactivate() {} }, svgArt: () => "placeholder-art" });
  run("js/app.js", (source) => source.replace(
    'document.addEventListener("DOMContentLoaded", boot);',
    "window.testApp = { state, syncQueueUI, syncDockUI, queueOutlook, filterQueueRows, addTrackToQueue, openTrackMenu, setQueueDrawer, toggleShuffle, updateProgressTick, trackRowHtml, bindTrackRows, openShortcutsModal, playQueueTracks };"
  ));
  const app = sandbox.testApp;
  const $ = (id) => doc.getElementById(id);
  const rows = () => $("queueList").querySelectorAll(".queue-item");
  const page = {
    app, doc, server, $, rows,
    i18n: sandbox.RYTM.i18n,
    tables: sandbox.localeTables,
    // What applySnapshot does for the queue and the dock when the server sends a full snapshot.
    arrive(extra) {
      app.state.snapshot = server.snapshot(extra);
      app.state.lastSyncedPosMs = app.state.snapshot.position_ms;
      app.syncDockUI();
      app.syncQueueUI();
    },
    advance(ms) {
      now += ms;
      for (const timer of timers) {
        if (timer.run && timer.due <= now) {
          const { run: due } = timer;
          timer.run = null;
          due();
        }
      }
    },
    rowOf: (id) => rows().find((row) => row.dataset.qtrack === id),
    tagged: (name) => rows().filter((row) => row.classList.contains(name)).map((row) => row.dataset.qtrack),
    tagOf: (row) => row.querySelector(".queue-tag")?.textContent ?? "",
    nextText: () => $("queueNextText").textContent,
    toasts: () => $("toastStack").children.filter((toast) => toast.style.opacity !== "0"),
    lastToast: () => page.toasts().at(-1),
    // A track list as a view draws it, with its buttons bound.
    list(listed) {
      const view = doc.createElement("div");
      doc.body.appendChild(view);
      view.innerHTML = listed.map((item, index) => app.trackRowHtml(item, index)).join("");
      app.bindTrackRows(view, listed);
      return view;
    },
    menu: () => doc.body.querySelector(".track-actions-menu")
  };
  return page;
}

const TEXT = {
  ja: {
    summary: "4曲 · 残り 8:20", ticked: "4曲 · 残り 7:20", total: "4曲 · 合計 12:20", unknown: "5曲 · 合計 12:20+",
    now: "再生中", upNext: "次に再生", tagNow: "再生中", tagNext: "次", jump: "再生中の曲へ移動: Bravo - Beni",
    repeat: "この曲をリピートします", shuffle: "次の曲はシャッフルで決まります", radio: "スマートラジオが似た曲を続けます", end: "この曲でキューは終わりです",
    dockNext: "次の曲", dockNextNamed: "次の曲: Charlie",
    playNext: "次に再生", addEnd: "キューの最後に追加", playlist: "プレイリストに追加",
    hintNext: "再生中の曲のすぐ後", hintNextIdle: "キューの先頭", hintEnd: "いまのキューの最後", hintShuffle: "シャッフル中は順番がおまかせ",
    toastNext: "次に再生します · Xenon <b>", toastEnd: "キューの最後に追加しました · Xenon <b>", toastShuffle: "シャッフルに追加しました · Xenon <b>",
    undo: "元に戻す", undone: "キューから取り消しました · Xenon <b>", stale: "キューが変わったため、元に戻せませんでした",
    reorderHint: "ドラッグ、または Alt+↑ / Alt+↓ で並べ替え", reorderShortcut: "キューの曲を並べ替え"
  },
  en: {
    summary: "4 tracks · 8:20 left", ticked: "4 tracks · 7:20 left", total: "4 tracks · 12:20 total", unknown: "5 tracks · 12:20+ total",
    now: "Now playing", upNext: "Up next", tagNow: "Playing", tagNext: "Next", jump: "Go to the current track: Bravo - Beni",
    repeat: "This track repeats", shuffle: "Shuffle picks the next track", radio: "Smart Radio continues with similar tracks", end: "The queue ends after this track",
    dockNext: "Next", dockNextNamed: "Next: Charlie",
    playNext: "Play Next", addEnd: "Add to End of Queue", playlist: "Add to Playlist",
    hintNext: "Right after the current track", hintNextIdle: "First in the queue", hintEnd: "After everything in the queue", hintShuffle: "Shuffle decides when it plays",
    toastNext: "Will play next · Xenon <b>", toastEnd: "Added to the end of the queue · Xenon <b>", toastShuffle: "Added to the shuffle · Xenon <b>",
    undo: "Undo", undone: "Removed from the queue · Xenon <b>", stale: "The queue has changed, so this was not undone.",
    reorderHint: "Drag, or press Alt+↑ / Alt+↓, to reorder", reorderShortcut: "Move the focused queue track"
  }
};

for (const locale of ["ja", "en"]) {
  const text = TEXT[locale];

  test(`${locale}: the open queue shows what is playing, what comes next and the time left, and returns to the current track`, () => {
    const page = openPage({ locale });
    page.arrive({ position_ms: 60_000 });
    page.app.setQueueDrawer(true);

    assert.equal(page.$("queueSubtitle").textContent, text.summary);
    assert.equal(page.$("queueNow").hidden, false);
    assert.equal(page.$("queueNowLabel").textContent, text.now);
    assert.equal(page.$("queueNowTitle").textContent, "Bravo");
    assert.equal(page.$("queueNowArtist").textContent, "Beni");
    assert.equal(page.$("queueNowRemain").textContent, "-3:00");
    assert.equal(page.$("queueNextLabel").textContent, text.upNext);
    assert.equal(page.nextText(), "Charlie - Chika");
    assert.equal(page.$("queueNowBtn").getAttribute("aria-label"), text.jump);

    assertWellFormed(page.$("queueList").innerHTML, "queue rows");
    assert.equal(page.$("queueList").getAttribute("role"), "list");
    assert.deepEqual(page.rows().map((row) => row.getAttribute("role")), ["listitem", "listitem", "listitem", "listitem"]);
    assert.deepEqual(page.tagged("current"), [B.id]);
    assert.deepEqual(page.tagged("is-next"), [C.id]);
    assert.deepEqual(page.tagged("is-played"), [A.id]);
    assert.deepEqual(page.rows().map(page.tagOf), ["", text.tagNow, text.tagNext, ""]);
    assert.equal(page.rowOf(B.id).querySelector("[data-qplay]").getAttribute("aria-current"), "true");
    assert.equal(page.rowOf(C.id).querySelector("[data-qplay]").getAttribute("aria-label"), `${text.tagNext}: Charlie - Chika`);
    const handle = page.rowOf(C.id).querySelector(".queue-drag-handle");
    assert.equal(handle.title, text.reorderHint);
    assert.equal(handle.getAttribute("aria-keyshortcuts"), "Alt+ArrowUp Alt+ArrowDown");

    same(page.doc.activeElement, page.$("queueCloseBtn"), "focus");
    assert.deepEqual(page.doc.scrolled.map(({ el }) => el.dataset.qtrack), [B.id]);

    page.$("queueSearchInput").value = "delta";
    page.app.filterQueueRows();
    assert.equal(page.rowOf(B.id).classList.contains("hidden"), true);
    fire(page.$("queueNowBtn"), "click");
    assert.equal(page.$("queueSearchInput").value, "");
    assert.equal(page.rowOf(B.id).classList.contains("hidden"), false);
    same(page.doc.activeElement, page.rowOf(B.id).querySelector("[data-qplay]"), "focus");
    const jump = page.doc.scrolled.at(-1);
    same(jump.el, page.rowOf(B.id), "the scrolled row");
    assert.equal(jump.options.block, "center");
    assert.equal(jump.options.behavior, undefined);
  });

  test(`${locale}: the countdown follows playback only while the drawer is open, and gives way to a total when no countdown is honest`, () => {
    const page = openPage({ locale });
    page.arrive({ position_ms: 60_000 });
    page.app.state.lastSyncedPosMs = 120_000;
    page.app.updateProgressTick();
    assert.equal(page.$("queueSubtitle").textContent, text.summary);

    page.app.setQueueDrawer(true);
    assert.equal(page.$("queueSubtitle").textContent, text.ticked);
    page.app.state.lastSyncedPosMs = 180_000;
    page.app.updateProgressTick();
    assert.equal(page.$("queueNowRemain").textContent, "-1:00");

    page.server.queue.repeat = "all";
    page.arrive();
    assert.equal(page.$("queueSubtitle").textContent, text.total);
    assert.deepEqual(page.tagged("is-played"), []);

    page.server.queue.repeat = "off";
    page.server.queue.items.push({ id: "zzzzzzzzzzz", title: "Zulu", artist: "Zen" });
    page.server.queue.shuffle = true;
    page.arrive();
    assert.equal(page.$("queueSubtitle").textContent, text.unknown);
  });

  test(`${locale}: what follows the last track is said as it is: a repeat, Smart Radio or the end of the queue`, () => {
    const page = openPage({ locale, current: 3 });
    page.arrive();
    assert.equal(page.nextText(), text.end);
    assert.equal(page.$("dockNextBtn").title, text.dockNext);

    page.server.queue.autoplay_radio = true;
    page.arrive();
    assert.equal(page.nextText(), text.radio);

    page.server.queue.repeat = "all";
    page.arrive();
    assert.equal(page.nextText(), "Alpha - Aoi");
    assert.deepEqual(page.tagged("is-next"), [A.id]);

    page.server.queue.repeat = "one";
    page.arrive();
    assert.equal(page.nextText(), text.repeat);
    assert.deepEqual(page.tagged("is-next"), []);
    assert.equal(page.$("dockNextBtn").title, text.dockNext);
  });

  test(`${locale}: with shuffle on, a next track is named only while the server's hint belongs to this exact queue`, async () => {
    const page = openPage({ locale });
    page.server.queue.shuffle = true;
    page.arrive({ next_track_id: D.id, next_queue_index: 3, prev_track_id: A.id });
    assert.equal(page.nextText(), "Delta - Dai");
    assert.deepEqual(page.tagged("is-next"), [D.id]);
    assert.equal(page.$("dockNextBtn").getAttribute("aria-label"), text.dockNextNamed.replace("Charlie", "Delta"));
    assert.equal(page.$("dockShuffleBtn").getAttribute("aria-pressed"), "true");

    await page.app.addTrackToQueue(X, "end");
    assert.equal(page.nextText(), text.shuffle);
    assert.deepEqual(page.tagged("is-next"), []);
    assert.equal(page.$("dockNextBtn").getAttribute("aria-label"), text.dockNext);
    assert.equal(page.lastToast().ownText, text.toastShuffle);

    page.arrive({ next_track_id: X.id, next_queue_index: 4, prev_track_id: A.id });
    assert.equal(page.nextText(), "Xenon <b> - Xiu & Co");
    assert.deepEqual(page.tagged("is-next"), [X.id]);

    page.arrive();
    assert.equal(page.nextText(), text.shuffle, "a server that sends no neighbours at all");
    page.arrive({ prev_track_id: A.id });
    assert.equal(page.nextText(), text.end, "the end of the shuffled order");
  });

  test(`${locale}: turning shuffle on never keeps the list order as the claimed next track`, async () => {
    const page = openPage({ locale });
    page.arrive({ next_track_id: C.id, next_queue_index: 2 });
    assert.equal(page.$("dockShuffleBtn").getAttribute("aria-pressed"), "false");
    assert.equal(page.$("dockNextBtn").title, text.dockNextNamed);

    await page.app.toggleShuffle();
    assert.equal(page.$("dockShuffleBtn").getAttribute("aria-pressed"), "true");
    assert.equal(page.$("dockShuffleBtn").classList.contains("active"), true);
    assert.equal(page.nextText(), text.shuffle);
    assert.deepEqual(page.tagged("is-next"), []);
    assert.equal(page.$("dockNextBtn").title, text.dockNext);
  });

  test(`${locale}: the track menu sets Play Next beside Add to End of Queue and says where each one lands`, () => {
    const page = openPage({ locale });
    page.arrive();
    const view = page.list([X]);
    const more = view.querySelector("[data-track-more]");
    more.focus();
    fire(more, "click");

    const items = page.menu().querySelectorAll('[role="menuitem"]');
    assertWellFormed(page.menu().innerHTML, "track menu");
    assert.deepEqual(items.map((item) => item.dataset.trackAct), ["next", "end", "playlist"]);
    assert.deepEqual(items.map((item) => item.querySelector(".track-menu-text").children.map((part) => part.textContent)), [
      [text.playNext, text.hintNext], [text.addEnd, text.hintEnd], [text.playlist]
    ]);
    assert.equal(view.querySelector("[data-row-queue]").getAttribute("aria-label"), text.addEnd);
    assert.equal(view.querySelector("[data-row-queue]").title, text.addEnd);

    same(page.doc.activeElement, items[0], "focus");
    for (const [pressed, landed] of [["ArrowDown", 1], ["ArrowDown", 2], ["ArrowDown", 0], ["ArrowUp", 2], ["Home", 0], ["End", 2]]) {
      const event = key(page.doc.activeElement, pressed);
      same(page.doc.activeElement, items[landed], pressed);
      assert.equal(event.stopped && event.defaultPrevented, true, `${pressed} stays inside the menu`);
    }
    key(page.doc.activeElement, "Escape");
    same(page.menu(), null, "the closed menu");
    same(page.doc.activeElement, more, "focus");
    assert.equal(more.getAttribute("aria-expanded"), "false");

    page.server.queue.shuffle = true;
    page.server.queue.current_index = null;
    page.arrive();
    fire(more, "click");
    assert.deepEqual(page.menu().querySelectorAll(".track-menu-hint").map((hint) => hint.textContent), [text.hintNextIdle, text.hintShuffle]);
  });

  test(`${locale}: Play Next lands right after the current track, Add to End lands last, and each says so with an Undo`, async () => {
    const page = openPage({ locale });
    page.arrive();
    const view = page.list([X]);

    fire(view.querySelector("[data-track-more]"), "click");
    fire(page.menu().querySelector('[data-track-act="next"]'), "click");
    await settle();
    assert.deepEqual(page.server.calls, [["playNext", X]]);
    assert.deepEqual(page.rows().map((row) => row.dataset.qtrack), [A.id, B.id, X.id, C.id, D.id]);
    assert.equal(page.nextText(), "Xenon <b> - Xiu & Co");
    assert.deepEqual(page.tagged("is-next"), [X.id]);
    assert.equal(page.lastToast().ownText, text.toastNext);
    assert.equal(page.lastToast().querySelector("button").textContent, text.undo);

    fire(page.lastToast().querySelector("button"), "click");
    await settle();
    assert.deepEqual(page.server.calls.at(-1), ["removeQueueIndex", 2]);
    assert.deepEqual(page.rows().map((row) => row.dataset.qtrack), [A.id, B.id, C.id, D.id]);
    assert.equal(page.nextText(), "Charlie - Chika");
    assert.equal(page.lastToast().ownText, text.undone);

    fire(view.querySelector("[data-row-queue]"), "click");
    await settle();
    assert.deepEqual(page.server.calls.at(-1), ["updateQueue", { tracks: [X] }]);
    assert.deepEqual(page.rows().map((row) => row.dataset.qtrack), [A.id, B.id, C.id, D.id, X.id]);
    assert.equal(page.nextText(), "Charlie - Chika");
    assert.equal(page.lastToast().ownText, text.toastEnd);
    const firstUndo = page.lastToast();

    fire(view.querySelector("[data-row-queue]"), "click");
    await settle();
    assert.equal(page.toasts().filter((toast) => toast.querySelector("button")).length, 1, "one Undo at a time");
    assert.ok(page.lastToast() !== firstUndo, "the earlier offer gave way to the new one");
    fire(page.lastToast().querySelector("button"), "click");
    await settle();
    assert.deepEqual(page.server.calls.at(-1), ["removeQueueIndex", 5]);
    assert.deepEqual(page.rows().map((row) => row.dataset.qtrack), [A.id, B.id, C.id, D.id, X.id]);
  });

  test(`${locale}: Undo leaves a queue that has moved on alone`, async () => {
    const page = openPage({ locale });
    page.arrive();
    await page.app.addTrackToQueue(X, "next");
    const undo = page.lastToast().querySelector("button");
    page.server.queue.current_index = 2;
    page.arrive();
    const before = page.server.calls.length;
    fire(undo, "click");
    await settle();
    assert.equal(page.server.calls.length, before);
    assert.equal(page.lastToast().ownText, text.stale);
    assert.deepEqual(page.rows().map((row) => row.dataset.qtrack), [A.id, B.id, X.id, C.id, D.id]);
  });

  test(`${locale}: the shortcut list shows how to reorder the queue from the keyboard`, () => {
    const page = openPage({ locale });
    page.app.openShortcutsModal();
    const rows = page.$("shortcutsBody").querySelectorAll(".shortcut-row").map((row) => row.children.map((cell) => cell.textContent));
    assert.deepEqual(rows.find(([, keys]) => keys === "Alt+↑ / Alt+↓"), [text.reorderShortcut, "Alt+↑ / Alt+↓"]);
  });
}

test("starting a list leaves the autoplay choice to its switch", async () => {
  const page = openPage();
  page.arrive();
  await page.app.playQueueTracks([X], { openLyrics: false });
  assert.deepEqual(page.server.calls, [["updateQueue", { tracks: [X], play_now: true }]]);
});

test("with nothing playing the card is hidden and Previous and Next are off, without stranding keyboard focus", () => {
  const page = openPage({ tracks: [] });
  page.$("dockNextBtn").focus();
  page.arrive();
  assert.equal(page.$("queueNow").hidden, true);
  assert.equal(page.$("queueSubtitle").textContent, "0曲");
  assert.equal(page.$("queueList").getAttribute("role"), "none");
  assert.equal(page.$("queueClearBtn").disabled, true);
  assert.equal(page.$("dockPrevBtn").disabled, true);
  assert.equal(page.$("dockNextBtn").disabled, true);
  same(page.doc.activeElement, page.$("dockPlayBtn"), "focus");

  page.server.queue.items.push(A, B);
  page.arrive();
  assert.equal(page.$("queueNow").hidden, true, "a queue with no current track still plays nothing");
  assert.equal(page.$("queueSubtitle").textContent, "2曲 · 合計 7:00");
  assert.deepEqual(page.rows().map(page.tagOf), ["", ""]);
  assert.equal(page.$("dockPrevBtn").disabled, false);
  assert.equal(page.$("dockNextBtn").disabled, false);

  page.server.queue.current_index = 0;
  page.arrive();
  assert.equal(page.$("queueNow").hidden, false);
  page.app.state.axis = "youtube";
  page.app.syncQueueUI();
  assert.equal(page.$("queueNow").hidden, true, "a video is what plays on the YouTube axis");
  assert.deepEqual(page.rows().map(page.tagOf), ["", ""]);
});

test("a hint that could mean two rows names the one the server indexed, or none", () => {
  const page = openPage({ tracks: [A, B, C, B] });
  page.server.queue.shuffle = true;
  page.arrive({ next_track_id: B.id, next_queue_index: 3 });
  assert.deepEqual(page.rows().map((row) => row.classList.contains("is-next")), [false, false, false, true]);
  page.arrive({ next_track_id: B.id });
  assert.equal(page.nextText(), "次の曲はシャッフルで決まります");
  assert.deepEqual(page.tagged("is-next"), []);
  page.arrive({ next_track_id: C.id });
  assert.deepEqual(page.tagged("is-next"), [C.id]);
});

test("arrow keys walk the visible queue rows on the same control and stay inside the list", () => {
  const page = openPage();
  page.arrive();
  page.app.setQueueDrawer(true);
  const control = (id, act) => page.rowOf(id).querySelector(`[data-qact="${act}"]`);

  control(B.id, "play").focus();
  const down = key(page.doc.activeElement, "ArrowDown");
  assert.equal(down.stopped && down.defaultPrevented, true);
  same(page.doc.activeElement, control(C.id, "play"), "focus");
  assert.equal(page.doc.activeElement.focusOptions, undefined, "the browser scrolls the row it walks to into view");
  key(page.doc.activeElement, "ArrowUp");
  key(page.doc.activeElement, "ArrowUp");
  same(page.doc.activeElement, control(A.id, "play"), "focus");
  assert.equal(key(page.doc.activeElement, "ArrowUp").stopped, true);
  same(page.doc.activeElement, control(A.id, "play"), "the first row is the end of the walk");

  page.$("queueSearchInput").value = "l";
  page.app.filterQueueRows();
  assert.deepEqual(page.rows().map((row) => row.classList.contains("hidden")), [false, true, false, false]);
  key(page.doc.activeElement, "ArrowDown");
  same(page.doc.activeElement, control(C.id, "play"), "a filtered-out row is skipped");

  control(C.id, "down").focus();
  key(page.doc.activeElement, "ArrowDown");
  same(page.doc.activeElement, control(D.id, "play"), "the last row cannot move down, so its title takes the focus");
  assert.equal(key(page.doc.activeElement, "ArrowDown", { shiftKey: true }).stopped, false, "Shift+arrow is left alone");
});

for (const locale of ["ja", "en"]) {
  test(`${locale}: removing a duplicate and undoing it keeps playback on the row it reached`, async () => {
    const extra = { ...B, title: "Second Bravo" };
    const page = openPage({ locale, tracks: [A, B, extra, D] });
    const { queue, api, calls } = page.server;
    queue.revision = 44;
    api.removeQueueIndex = async (index, revision) => {
      calls.push(["remove", index, revision]);
      queue.items.splice(index, 1);
      queue.revision++;
      return structuredClone(queue);
    };
    api.undoQueueRemoval = async (revision) => {
      calls.push(["undo", revision]);
      queue.items.splice(2, 0, extra);
      queue.revision++;
      queue.current_index++;
      return structuredClone(queue);
    };
    page.arrive();
    const remove = page.rows()[2].querySelector('[data-qact="remove"]');
    fire(remove, "click");
    await settle();
    assert.deepEqual(calls, [["remove", 2, 44]]);
    assert.equal(page.rows().length, 3);
    assert.ok(page.lastToast()?.ownText.includes("Second Bravo"));
    const button = page.lastToast().querySelector("button");
    assert.equal(button.textContent, TEXT[locale].undo);
    queue.current_index = 2;
    page.arrive({ position_ms: 10000 });
    fire(button, "click", { isTrusted: false });
    assert.equal(calls.length, 1);
    fire(button, "click");
    await settle();
    assert.deepEqual(calls.at(-1), ["undo", 45]);
    assert.deepEqual(page.rows().map((row) => row.dataset.qtrack), [A.id, B.id, B.id, D.id]);
    assert.equal(page.app.state.snapshot.position_ms, 10000);
    assert.equal(page.app.state.snapshot.queue.current_index, 3);
  });
}

test("an Undo for Add cannot remove a newer duplicate at the same position", async () => {
  const page = openPage();
  page.server.queue.revision = 10;
  page.arrive();
  await page.app.addTrackToQueue(X, "end");
  const undo = page.lastToast().querySelector("button");
  page.server.queue.revision += 2;
  page.arrive();
  fire(undo, "click");
  await settle();
  assert.equal(page.server.calls.length, 1);
  assert.equal(page.lastToast().ownText, TEXT.ja.stale);
});

test("the keyboard reorders and removes queue rows without losing its place", async () => {
  const page = openPage();
  page.arrive();
  const control = (id, act) => page.rowOf(id).querySelector(`[data-qact="${act}"]`);

  control(C.id, "handle").focus();
  key(page.doc.activeElement, "ArrowUp", { altKey: true });
  await settle();
  assert.deepEqual(page.server.calls, [["reorderQueue", 2, 1]]);
  assert.deepEqual(page.rows().map((row) => row.dataset.qtrack), [A.id, C.id, B.id, D.id]);
  same(page.doc.activeElement, control(C.id, "handle"), "focus");

  control(C.id, "remove").focus();
  fire(page.doc.activeElement, "click");
  await settle();
  assert.deepEqual(page.server.calls.at(-1), ["removeQueueIndex", 1]);
  assert.deepEqual(page.rows().map((row) => row.dataset.qtrack), [A.id, B.id, D.id]);
  same(page.doc.activeElement, control(B.id, "remove"), "the row that took its place");

  control(D.id, "up").focus();
  page.server.queue.items.reverse();
  page.server.queue.current_index = 1;
  page.arrive();
  assert.deepEqual(page.rows().map((row) => row.dataset.qtrack), [D.id, B.id, A.id]);
  same(page.doc.activeElement, control(D.id, "play"), "the same track, on the nearest control it still has");
  assert.equal(page.doc.activeElement.focusOptions.preventScroll, true, "a redraw does not scroll the list under the user");

  for (const id of [D.id, B.id, A.id]) {
    control(id, "remove").focus();
    fire(page.doc.activeElement, "click");
    await settle();
  }
  assert.equal(page.rows().length, 0);
  same(page.doc.activeElement, page.$("queueCloseBtn"), "focus");
});

test("both dictionaries hold every queue and transport label the page asks for, with the same placeholders", () => {
  const { tables } = openPage();
  const asked = Array.from(readUi("js/app.js").matchAll(/"((?:queue|dock_next|shortcut_queue|track_add_queue)_?[a-z_]*)"/g), ([, name]) => name);
  const names = [...new Set(asked.filter((name) => name.includes("_")).concat("add_to_queue"))];
  assert.ok(names.length > 30, `only ${names.length} labels found`);
  for (const name of names) {
    assert.equal(typeof tables.en[name], "string", `en ${name}`);
    assert.equal(typeof tables.ja[name], "string", `ja ${name}`);
    const holes = (value) => Array.from(value.matchAll(/\{\w+\}/g), ([hole]) => hole).sort();
    assert.deepEqual(holes(tables.ja[name]), holes(tables.en[name]), name);
  }
  for (const locale of ["en", "ja"]) {
    assert.notEqual(tables[locale].queue_play_next, tables[locale].track_add_queue_title);
    assert.notEqual(tables[locale].queue_play_next_toast, tables[locale].queue_added_toast);
    assert.notEqual(tables[locale].queue_added_toast, tables[locale].queue_added_shuffle_toast);
    assert.equal(tables[locale].add_to_queue, tables[locale].track_add_queue_title);
  }
});

test("a failed check would print a page element in a few characters, never the page around it", () => {
  const page = openPage();
  page.arrive();
  const row = page.rows()[0];
  const printed = inspect([page.doc, page.$("queueList"), row, row.nodes[0]], { customInspect: false, depth: 3, getters: true });
  assert.ok(printed.length < 200, `${printed.length} characters`);
});

// Declarations of the rules whose selector list contains `selector`, inside the media query `media` ("" for none).
function declared(css, media, selector) {
  const found = {};
  const scan = (source, within) => {
    const rule = /([^{}]+)\{((?:[^{}]|\{[^{}]*\})*)\}/g;
    for (const [, head, body] of source.matchAll(rule)) {
      const name = head.replace(/\/\*[\s\S]*?\*\//g, "").trim();
      if (name.startsWith("@media")) scan(body, name.replace(/^@media\s*/, ""));
      else if (within === media && name.split(",").some((part) => part.trim() === selector)) {
        for (const pair of body.replace(/\/\*[\s\S]*?\*\//g, "").split(";")) {
          const at = pair.indexOf(":");
          if (at > 0) found[pair.slice(0, at).trim()] = pair.slice(at + 1).trim();
        }
      }
    }
  };
  scan(css, "");
  return found;
}

const px = (value) => Number(/^-?[\d.]+(?=px$)/.exec(value)?.[0] ?? NaN);
// [vertical, horizontal] growth of an `inset` given as one or two negative lengths.
const growth = (inset) => {
  const [vertical, horizontal = vertical] = inset.split(/\s+/).map((part) => 0 - px(part.replace(/^0$/, "0px")));
  return [vertical, horizontal];
};

test("the stylesheet is loaded after the base one and never moves anything on its own", () => {
  const sheets = Array.from(readUi("index.html").matchAll(/<link rel="stylesheet" href="styles\/([\w-]+\.css)">/g), ([, name]) => name);
  assert.ok(sheets.indexOf("transport.css") > sheets.indexOf("kodama.css"), sheets.join(", "));
  const css = readUi("styles/transport.css").replace(/\/\*[\s\S]*?\*\//g, "");
  assert.doesNotMatch(css, /@keyframes|animation|transition|scroll-behavior/);
});

test("on a touch screen every queue and transport target is finger-sized and no target reaches into its neighbour", () => {
  const base = readUi("styles/kodama.css");
  const css = readUi("styles/transport.css");
  const coarse = (selector) => declared(css, "(pointer: coarse)", selector);

  const dockGrowth = growth(coarse(".floating-dock .ctrl-btn::before").inset);
  const transportGrowth = growth(coarse(".dock-transport .ctrl-btn::before").inset);
  const orbGrowth = growth(coarse(".floating-dock .play-orb::before").inset);
  const button = px(declared(base, "", ".ctrl-btn").height);
  const orb = px(declared(base, "", ".play-orb").height);
  assert.ok(button + 2 * dockGrowth[0] >= 44, "dock buttons");
  assert.ok(button + 2 * transportGrowth[0] >= 44 && button + 2 * transportGrowth[1] >= 40, "previous and next");
  assert.ok(orb + 2 * orbGrowth[0] >= 44 && orb + 2 * orbGrowth[1] >= 44, "play");
  assert.ok(dockGrowth[1] * 2 <= px(declared(base, "", ".dock-right").gap), "the right-hand dock buttons stay apart");
  assert.ok(transportGrowth[1] * 2 <= px(coarse(".dock-transport").gap), "the transport buttons stay apart");
  assert.ok(Math.max(...orbGrowth) + transportGrowth[1] <= px(coarse(".dock-transport").gap), "play stays apart from its neighbours");

  const rowButton = coarse(".queue-item-actions .tb-icon-btn");
  const rowGrowth = growth(coarse(".queue-item-actions .tb-icon-btn::before").inset);
  assert.ok(px(rowButton.width) >= 32 && px(rowButton.height) + 2 * rowGrowth[0] >= 44, "queue row buttons");
  assert.equal(rowGrowth[1], 0, "queue row buttons touch, so they grow upward and downward only");
  assert.ok(px(coarse(".queue-item")["min-height"]) >= px(rowButton.height) + 2 * rowGrowth[0], "a row is as tall as its targets");
  assert.ok(px(coarse(".queue-item-actions .queue-remove")["margin-left"]) >= 8, "Remove stands apart from the move buttons");

  const listGrowth = growth(coarse(".track-row-actions .tb-icon-btn::before").inset);
  assert.ok(px(declared(base, "", ".tb-icon-btn").height) + 2 * listGrowth[0] >= 44, "track list buttons");
  assert.ok(listGrowth[1] * 2 <= px(coarse(".track-row-actions").gap), "track list buttons stay apart");
  assert.ok(px(coarse(".track-actions-menu .account-menu-item")["min-height"]) >= 44, "menu rows");
  for (const selector of [".floating-dock .ctrl-btn", ".floating-dock .play-orb", ".queue-item-actions .tb-icon-btn", "#queueCloseBtn"]) {
    assert.equal(coarse(selector).position, "relative", `${selector} holds its own target`);
  }
});

test("a narrow window keeps the queue button in the dock and the drawer inside the screen", () => {
  const css = readUi("styles/transport.css");
  const narrow = (selector) => declared(css, "(max-width: 640px)", selector);
  assert.equal(narrow(".dock-right").display, "flex");
  assert.equal(narrow(".dock-right > :not(#dockQueueBtn)").display, "none");
  assert.equal(narrow(".floating-dock")["grid-template-columns"].split(/\s+(?![^(]*\))/).length, 3, "left, transport and queue columns");
  assert.equal(declared(css, "(max-width: 480px)", ".queue-drawer").width, "100vw");
  assert.equal(declared(css, "", ".queue-drawer")["max-width"], "100vw");
  const base = readUi("styles/kodama.css");
  const drawer = declared(base, "", ".queue-drawer");
  const overlay = declared(base, "", ".queue-backdrop");
  assert.ok(Number(drawer["z-index"]) > Number(overlay["z-index"]), "the drawer handles clicks in front of the backdrop");
  assert.match(declared(base, "", ".queue-search-input").flex, /^0 0 auto$/);

  const shuffleDot = declared(css, "", "#dockShuffleBtn[aria-pressed=\"true\"]::after");
  assert.equal(shuffleDot.content, "\"\"");
  assert.equal(shuffleDot.background, "currentColor", "the state shows as a shape in the icon's own colour");
});
