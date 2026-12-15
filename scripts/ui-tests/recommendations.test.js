"use strict";

// Boots the shipped ui/js/i18n.js, discover.js and app.js against a small DOM and a server that leaves hidden
// tracks out of Home and Discover, then presses the buttons a listener would press.

const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const { readUi, settle, assertWellFormed } = require("./harness.js");

const track = (id, title, artist) => ({ id, title, artist, thumbnail_url: `art-${id}`, duration_ms: 200000 });
const A = track("aaaaaaaaaaa", "Alpha", "Aoi");
const B = track("bbbbbbbbbbb", "Bravo", "Beni");
const C = track("ccccccccccc", "Charlie <3", "Chika & Co");
const D = track("ddddddddddd", "Delta", "Dai");
const ref = ({ id, title, artist }) => ({ id, title, artist });
const HIDDEN = "/api/music/hidden";

function createServer({ hidden = [] } = {}) {
  const server = {
    hidden: new Map(hidden.map((t) => [t.id, ref(t)])),
    quickPicks: [A, B, C],
    shelf: [B, D],
    calls: [],
    gates: [],
    failPuts: 0,
    offline: false
  };
  const visible = (list) => list.filter((t) => !server.hidden.has(t.id));
  const respond = (method, path, body) => {
    if (path === HIDDEN && method === "GET") return [...server.hidden.values()];
    if (path === HIDDEN) {
      if (server.failPuts > 0) {
        server.failPuts -= 1;
        throw new Error("offline");
      }
      const next = [...server.hidden].filter(([id]) => id !== body.track.id);
      server.hidden = new Map(body.hidden ? [[body.track.id, body.track], ...next] : next);
      return { ok: true };
    }
    if (path === "/api/music/home") {
      return { quick_picks: visible(server.quickPicks), sections: [{ title: "Shelf", items: visible(server.shelf) }], featured_playlists: [] };
    }
    if (path === "/api/music/discover") return { tracks: visible([A, D]).map((t) => ({ track: t, reason: "" })) };
    if (path === "/api/music/mixes") return { mixes: [{ id: "mix1", title: "Mix", tracks: [A, D] }] };
    return null;
  };
  // hold() delays the next matching request. A read answers with the state when it was sent; a write applies on release.
  server.hold = (method, path) => {
    let release;
    const gate = new Promise((resolve) => { release = resolve; });
    server.gates.push({ method, path, gate });
    return release;
  };
  server.request = async (method, path, body) => {
    const copy = body === undefined ? undefined : JSON.parse(JSON.stringify(body));
    server.calls.push({ method, path, body: copy });
    const index = server.gates.findIndex((g) => g.method === method && g.path === path);
    const gate = index >= 0 ? server.gates.splice(index, 1)[0].gate : null;
    const snapshot = method === "GET" && !server.offline ? JSON.stringify(respond(method, path, copy)) : null;
    if (gate) await gate;
    if (server.offline) throw new Error("offline");
    return method === "GET" ? JSON.parse(snapshot) : respond(method, path, copy);
  };
  server.saves = () => server.calls.filter((c) => c.method === "PUT" && c.path === HIDDEN).map((c) => c.body);
  server.count = (method, path) => server.calls.filter((c) => c.method === method && c.path === path).length;
  return server;
}

class El {
  constructor(doc, tag = "div") {
    Object.assign(this, { doc, tagName: tag.toUpperCase(), nodeType: 1, id: "", className: "", textContent: "", value: "", disabled: false, isConnected: true, offsetParent: {} });
    this.dataset = {};
    this.children = [];
    this.attrs = new Map();
    this.listeners = new Map();
    this.found = new Map();
    this.lists = new Map();
    this.html = "";
    const style = {
      setProperty: (name, value) => { style[name] = value; },
      removeProperty: (name) => { delete style[name]; },
      getPropertyValue: (name) => style[name] || ""
    };
    this.style = style;
    const names = () => this.className.split(/\s+/).filter(Boolean);
    this.classList = {
      contains: (name) => names().includes(name),
      add: (...added) => { this.className = [...new Set([...names(), ...added])].join(" "); },
      remove: (...gone) => { this.className = names().filter((name) => !gone.includes(name)).join(" "); },
      toggle: (name, force) => {
        const on = force ?? !names().includes(name);
        this.classList[on ? "add" : "remove"](name);
        return on;
      }
    };
  }

  get innerHTML() { return this.html; }

  set innerHTML(value) {
    this.html = String(value);
    this.found.clear();
    this.lists.clear();
  }

  querySelector(selector) {
    if (!this.found.has(selector)) this.found.set(selector, new El(this.doc));
    return this.found.get(selector);
  }

  querySelectorAll(selector) {
    const hit = /^\[data-([a-z0-9-]+)\]$/.exec(selector);
    if (!hit) return [];
    if (!this.lists.has(selector)) {
      const tags = new RegExp(`<([a-z0-9]+)\\b[^>]*?(?<=\\s)data-${hit[1]}(?=[\\s=>/])[^>]*>`, "g");
      this.lists.set(selector, Array.from(this.html.matchAll(tags), (match) => {
        const item = new El(this.doc, match[1]);
        for (const [, name, raw = ""] of match[0].matchAll(/\bdata-([a-z0-9-]+)(?:="([^"]*)")?/g)) {
          item.dataset[name.replace(/-([a-z])/g, (_, ch) => ch.toUpperCase())] = raw
            .replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&quot;", '"').replaceAll("&#39;", "'").replaceAll("&amp;", "&");
        }
        return item;
      }));
    }
    return this.lists.get(selector);
  }

  setAttribute(name, value) { this.attrs.set(name, String(value)); }
  getAttribute(name) { return this.attrs.get(name) ?? null; }
  hasAttribute(name) { return this.attrs.has(name); }
  removeAttribute(name) { this.attrs.delete(name); }
  addEventListener(type, handler) { this.listeners.set(type, [...(this.listeners.get(type) || []), handler]); }
  removeEventListener() {}
  dispatch(type, event) { for (const handler of this.listeners.get(type) || []) handler(event); }
  appendChild(child) { this.children.push(child); return child; }
  after() {}
  remove() {}
  focus() { this.doc.activeElement = this; }
  closest(selector) { return selector === "button" && this.tagName === "BUTTON" ? this : null; }
  contains(other) { return other === this; }
  scrollIntoView() {}
}

const press = (el, extra = {}) => el.dispatch("click", { target: el, currentTarget: el, detail: 1, preventDefault() {}, stopPropagation() {}, ...extra });

async function openPage({ server = createServer(), locale = "ja", storage = {}, health = {} } = {}) {
  const registry = new Map();
  const apiListeners = new Map();
  const windowListeners = new Map();
  const clock = { now: 10_000 };
  const store = new Map(Object.entries({ rytm_locale: locale, ...storage }));
  const doc = { activeElement: null, visibilityState: "visible", addEventListener() {}, querySelector: () => null };
  Object.assign(doc, {
    body: new El(doc, "body"),
    documentElement: new El(doc, "html"),
    createElement: (tag) => new El(doc, tag),
    getElementById: (id) => registry.get(id) ?? null,
    querySelectorAll: (selector) => [...registry.values()].flatMap((el) => el.querySelectorAll(selector))
  });
  const element = (id) => {
    const el = new El(doc);
    el.id = id;
    registry.set(id, el);
    return el;
  };
  for (const id of ["view-home", "view-discover", "toastStack", "settingsModal", "settingsBody", "settingsHiddenMount"]) element(id);
  registry.get("view-discover").className = "active";

  const sandbox = vm.createContext({
    document: doc,
    navigator: { language: locale, languages: [locale] },
    localStorage: { getItem: (key) => store.get(key) ?? null, setItem: (key, value) => store.set(key, String(value)), removeItem: (key) => store.delete(key) },
    location: { protocol: "http:", origin: "http://127.0.0.1", pathname: "/", search: "", hash: "" },
    performance: { now: () => clock.now },
    setTimeout: () => 0,
    clearTimeout() {},
    setInterval: () => 0,
    clearInterval() {},
    requestAnimationFrame: () => 0,
    cancelAnimationFrame() {},
    AbortController,
    URL,
    URLSearchParams,
    console: { ...console, warn() {} }
  });
  sandbox.window = sandbox;
  sandbox.addEventListener = (type, handler) => windowListeners.set(type, handler);
  sandbox.matchMedia = () => ({ matches: false, addEventListener() {} });
  const run = (file, transform = (source) => source) => vm.runInContext(transform(readUi(file)), sandbox, { filename: file });
  run("js/i18n.js", (source) => source.replace("const LOCALE_STORAGE_KEY", "window.localeTables = DICT; const LOCALE_STORAGE_KEY"));

  const quiet = (base) => new Proxy(base, { get: (target, key) => (key in target || key === "then" ? target[key] : () => undefined) });
  const api = {
    previewMode: false,
    bootstrap: { axis: "music" },
    normalizeAxis: (axis) => (axis === "youtube" || axis === "you_tube" ? "youtube" : "music"),
    on: (event, handler) => apiListeners.set(event, handler),
    init: async () => ({ health }),
    request: server.request,
    seek: async () => null,
    getSettings: async () => ({ locale }),
    getMusicHome: () => server.request("GET", "/api/music/home"),
    getMusicDiscover: () => server.request("GET", "/api/music/discover"),
    getMusicMixes: () => server.request("GET", "/api/music/mixes"),
    play: (body) => server.request("POST", "/api/player/play", body),
    updateQueue: (body) => server.request("POST", "/api/player/queue", body)
  };
  const rytm = sandbox.RYTM;
  Object.assign(rytm, {
    api: new Proxy(api, { get: (target, key) => (key in target || key === "then" ? target[key] : async () => null) }),
    visualizer: quiet({}),
    miniPlayer: quiet({}),
    lyrics: quiet({ container: null }),
    youtubeAxis: quiet({ currentVideo: null }),
    commandPalette: quiet({ isOpen: () => false }),
    svgArt: () => "placeholder"
  });
  run("js/discover.js");
  run("js/audio-output.js");
  run("js/app.js", (source) => source.replace('document.addEventListener("DOMContentLoaded", boot);', "window.testBoot = boot;"));
  await sandbox.testBoot();
  await settle(8);

  const home = registry.get("view-home");
  const discover = registry.get("view-discover");
  const card = registry.get("settingsHiddenMount");
  const byData = (view, key, value) => view.querySelectorAll(`[data-${key.replace(/[A-Z]/g, (ch) => `-${ch.toLowerCase()}`)}]`).find((el) => el.dataset[key] === value);
  const toasts = () => registry.get("toastStack").children.filter((el) => el.style.opacity !== "0");
  return {
    server, rytm, doc, store, clock, home, discover, card, tables: sandbox.localeTables, settle: () => settle(8),
    shown: () => [...new Set(home.querySelectorAll("[data-track-id]").map((el) => el.dataset.trackId))].sort(),
    hideButton: (id, view = home) => byData(view, "recHide", id),
    async hide(id, view = home, extra) {
      const button = byData(view, "recHide", id);
      assert.ok(button, `no hide button for ${id}`);
      clock.now += 1000;
      press(button, extra);
      await settle(8);
    },
    title: (id) => byData(home, "trackId", id).querySelector(".media-card-trigger, .track-row-trigger"),
    toasts,
    async toastAction(text) {
      const toast = toasts().find((el) => el.textContent.includes(text));
      assert.ok(toast, `no open toast containing ${text}: ${toasts().map((el) => el.textContent)}`);
      press(toast.children[0]);
      await settle(8);
    },
    async emit(event, payload) {
      apiListeners.get(event)(payload);
      await settle(8);
    },
    async key(key) {
      windowListeners.get("keydown")({ key, target: doc.body, preventDefault() {} });
      await settle(8);
    }
  };
}

const ids = (...tracks) => tracks.map((t) => t.id).sort();

test("hidden tracks never show in Quick Picks or shelves, even when a response still carries them", async () => {
  const server = createServer({ hidden: [B] });
  const leaky = server.request;
  server.request = (method, path, body) => (path === "/api/music/home"
    ? Promise.resolve({ quick_picks: [A, B, C], sections: [{ title: "Shelf", items: [B, D] }] })
    : leaky(method, path, body));
  const page = await openPage({ server });
  assert.deepEqual(page.shown(), ids(A, C, D));
  assert.equal(page.hideButton(B.id), undefined);
  for (const t of [A, C, D]) assert.ok(page.hideButton(t.id), `${t.title} can be hidden`);
  assert.match(page.home.innerHTML, /aria-label="おすすめに表示しない"/);
  assertWellFormed(page.home.innerHTML, "home");
});

test("hiding saves the track without playing it, and Undo brings it straight back", async () => {
  const page = await openPage();
  const homeReads = page.server.count("GET", "/api/music/home");

  await page.hide(A.id);
  assert.deepEqual(page.server.saves(), [{ track: ref(A), hidden: true }]);
  assert.deepEqual(page.shown(), ids(B, C, D));
  assert.match(page.home.innerHTML, /id="homeHeroTitle"[^>]*>Bravo</);
  assert.equal(page.server.count("POST", "/api/player/play") + page.server.count("POST", "/api/player/queue"), 0);

  await page.toastAction("Alpha");
  assert.deepEqual(page.server.saves()[1], { track: ref(A), hidden: false });
  assert.deepEqual(page.shown(), ids(A, B, C, D));
  assert.equal(page.server.count("GET", "/api/music/home"), homeReads, "the data on screen still had the track");

  press(page.title(C.id));
  await page.settle();
  assert.equal(page.server.count("POST", "/api/player/play"), 1, "the row itself still plays");
});

test("a second click that lands on the next row does not hide it too", async () => {
  const page = await openPage();
  await page.hide(A.id);
  page.clock.now += 100;
  press(page.hideButton(B.id));
  await page.settle();
  assert.deepEqual(page.server.saves().map((s) => s.track.id), [A.id]);
  await page.hide(B.id);
  assert.deepEqual(page.server.saves().map((s) => s.track.id), [A.id, B.id]);
});

test("a save that fails offline puts the track back and offers a retry", async () => {
  const page = await openPage();
  page.server.failPuts = 1;
  await page.hide(A.id);
  assert.deepEqual(page.shown(), ids(A, B, C, D));
  assert.deepEqual(page.toasts().map((el) => el.children[0]?.textContent), ["再試行"], "no Undo for a change that was not made");

  await page.toastAction("保存できませんでした");
  assert.deepEqual(page.shown(), ids(B, C, D));
  assert.equal(page.server.hidden.has(A.id), true);
});

test("Undo pressed while the hide is still saving is sent after it, and the echo cannot re-hide", async () => {
  const page = await openPage();
  const release = page.server.hold("PUT", HIDDEN);
  await page.hide(A.id);
  await page.toastAction("Alpha");
  await page.emit("recommendation_changed", { track: ref(A), hidden: true });
  assert.deepEqual(page.shown(), ids(A, B, C, D));
  assert.equal(page.server.saves().length, 1, "the second save waits for the first");

  release();
  await page.settle();
  assert.deepEqual(page.server.saves().map((s) => s.hidden), [true, false]);
  assert.equal(page.server.hidden.size, 0);
  assert.deepEqual(page.shown(), ids(A, B, C, D));
});

test("changes from another client show up, refetching only a track the server had left out", async () => {
  const page = await openPage({ server: createServer({ hidden: [B] }) });
  assert.deepEqual(page.shown(), ids(A, C, D));
  const reads = page.server.count("GET", "/api/music/home");

  page.server.hidden.set(C.id, ref(C));
  await page.emit("recommendation_changed", { track: ref(C), hidden: true });
  assert.deepEqual(page.shown(), ids(A, D));
  page.server.hidden.delete(C.id);
  await page.emit("recommendation_changed", { track: ref(C), hidden: false });
  assert.deepEqual(page.shown(), ids(A, C, D));
  assert.equal(page.server.count("GET", "/api/music/home"), reads);

  page.server.hidden.delete(B.id);
  await page.emit("recommendation_changed", { track: ref(B), hidden: false });
  assert.deepEqual(page.shown(), ids(A, B, C, D));
  assert.equal(page.server.count("GET", "/api/music/home"), reads + 1);
  assert.equal(page.server.saves().length, 0);
});

test("reconnecting picks up changes missed while the socket was down", async () => {
  const page = await openPage({ server: createServer({ hidden: [B] }) });
  page.server.hidden = new Map([[A.id, ref(A)]]);
  await page.emit("ws_reconnected", {});
  assert.deepEqual(page.shown(), ids(B, C, D));
});

test("a lagged socket refreshes missed hides and restores without a reconnect", async () => {
  const page = await openPage({ server: createServer({ hidden: [B] }) });
  page.server.hidden = new Map([[A.id, ref(A)]]);
  await page.emit("recommendations_invalidated");
  assert.deepEqual(page.shown(), ids(B, C, D));
  assert.equal(page.server.saves().length, 0);
});

test("a list requested before a change cannot undo it when it arrives late", async () => {
  const page = await openPage();
  const releaseSave = page.server.hold("PUT", HIDDEN);
  await page.hide(A.id);
  const releaseList = page.server.hold("GET", HIDDEN);
  await page.emit("ws_reconnected", {});
  await page.emit("recommendation_changed", { track: ref(D), hidden: true });
  releaseSave();
  await page.settle();
  releaseList();
  await page.settle();
  assert.deepEqual(page.shown(), ids(B, C));
});

test("an offline start keeps hidden tracks out of the cached Home", async () => {
  const server = createServer();
  server.offline = true;
  const page = await openPage({
    server,
    storage: {
      rytm_hidden_tracks_v1: JSON.stringify([ref(B)]),
      rytm_home_swr_v1: JSON.stringify({ ts: Date.now(), locale: "auto", data: { quick_picks: [A, B], sections: [] } })
    }
  });
  assert.deepEqual(page.shown(), ids(A));
});

test("with everything hidden, Home says so and nothing hidden can start playing", async () => {
  const page = await openPage();
  for (const t of [A, B, C, D]) await page.emit("recommendation_changed", { track: ref(t), hidden: true });
  assert.deepEqual(page.shown(), []);
  assert.match(page.home.innerHTML, /id="homeRecEmpty"/);
  assert.match(page.home.innerHTML, /data-rec-manage/);
  assert.doesNotMatch(page.home.innerHTML, />Shelf</, "an emptied shelf loses its heading");
  assertWellFormed(page.home.innerHTML, "empty home");

  await page.key(" ");
  press(page.home.querySelector("#homePlayLeadBtn"));
  await page.settle();
  assert.equal(page.server.count("POST", "/api/player/play"), 0);

  await page.emit("recommendation_changed", { track: ref(C), hidden: false });
  await page.key(" ");
  assert.deepEqual(page.server.calls.filter((c) => c.path === "/api/player/play").map((c) => c.body.track.id), [C.id]);
});

test("Settings lists hidden tracks newest first and shows each one again", async () => {
  const page = await openPage({ server: createServer({ hidden: [B] }) });
  await page.hide(C.id);
  page.rytm.app.openSettingsModal({ focusHidden: true });
  await page.settle();
  const listed = () => page.card.querySelectorAll("[data-rec-show]").map((el) => el.dataset.recShow);
  assert.deepEqual(listed(), [C.id, B.id]);
  assert.match(page.card.innerHTML, /Charlie &lt;3/);
  assert.match(page.card.innerHTML, /Chika &amp; Co/);
  assertWellFormed(page.card.innerHTML, "settings card");

  page.clock.now += 1000;
  press(page.card.querySelectorAll("[data-rec-show]")[1]);
  await page.settle();
  assert.deepEqual(page.server.saves().at(-1), { track: ref(B), hidden: false });
  assert.deepEqual(listed(), [C.id]);
  assert.deepEqual(page.shown(), ids(A, B, D), "the server had left Bravo out, so Home was fetched again");
});

test("confirming a cached list keeps the restore button under the user's pointer", async () => {
  const page = await openPage({ server: createServer({ hidden: [B] }) });
  const release = page.server.hold("GET", HIDDEN);
  page.rytm.app.openSettingsModal({ focusHidden: true });
  const original = page.card.querySelectorAll("[data-rec-show]")[0];
  original.focus();
  release();
  await page.settle();
  const [confirmed] = page.card.querySelectorAll("[data-rec-show]");
  assert.equal(confirmed === original, true);
  assert.equal(page.doc.activeElement === confirmed, true);
  press(confirmed);
  await page.settle();
  assert.deepEqual(page.server.saves(), [{ track: ref(B), hidden: false }]);
});

test("synthesized clicks cannot hide or restore recommendations", async () => {
  const page = await openPage({ server: createServer({ hidden: [B] }) });
  await page.hide(A.id, page.home, { isTrusted: false });
  page.rytm.app.openSettingsModal({ focusHidden: true });
  await page.settle();
  page.clock.now += 1000;
  press(page.card.querySelectorAll("[data-rec-show]")[0], { isTrusted: false });
  await page.settle();
  assert.deepEqual(page.server.saves(), []);
  assert.deepEqual(page.shown(), ids(A, C, D));
  assert.equal(page.server.count("POST", "/api/player/play"), 0);
});

test("Settings only offers engine choices when the running player can switch", async () => {
  for (const canSwitch of [false, true]) {
    const page = await openPage({ health: { can_switch_audio_engine: canSwitch } });
    page.rytm.app.openSettingsModal();
    const markup = page.doc.getElementById("settingsBody").innerHTML;
    assert.equal(markup.includes('id="cfgEngine"'), canSwitch);
    assert.equal(markup.includes('id="cfgVideoSyncNativeAudio"'), canSwitch);
    assert.ok(markup.includes('id="cfgOutputName"'));
  }
});

test("Settings offers a retry when the list cannot be read", async () => {
  const page = await openPage();
  page.server.offline = true;
  page.rytm.app.openSettingsModal();
  await page.settle();
  assert.match(page.card.innerHTML, /id="cfgHiddenRetryBtn"/);

  page.server.offline = false;
  page.server.hidden.set(A.id, ref(A));
  press(page.card.querySelector("#cfgHiddenRetryBtn"));
  await page.settle();
  assert.deepEqual(page.card.querySelectorAll("[data-rec-show]").map((el) => el.dataset.recShow), [A.id]);
  assert.doesNotMatch(page.card.innerHTML, /cfgHiddenRetryBtn/);
});

test("a keyboard user lands on Undo and then back on the restored button", async () => {
  const page = await openPage();
  await page.hide(A.id, page.home, { detail: 0 });
  const undo = page.toasts()[0].children[0];
  assert.equal(page.doc.activeElement, undo);
  press(undo, { detail: 0 });
  await page.settle();
  assert.equal(page.doc.activeElement.dataset.recHide, A.id);
});

test("Discover hides recommendations only, and Dive skips them", async () => {
  const page = await openPage();
  page.rytm.app.navigateView("discover");
  await page.settle();
  const rows = () => page.discover.querySelectorAll("[data-disc-track-id]").map((el) => el.dataset.discTrackId);
  assert.deepEqual(rows(), [A.id, D.id]);

  const row = page.discover.querySelectorAll("[data-disc-track-id]")[1];
  press(row, { target: page.hideButton(D.id, page.discover) });
  assert.equal(page.server.count("POST", "/api/player/play"), 0, "the row ignores clicks on its buttons");

  await page.hide(A.id, page.discover);
  assert.deepEqual(rows(), [D.id]);
  assert.deepEqual(page.server.saves(), [{ track: ref(A), hidden: true }]);

  press(page.discover.querySelector("#discoverDiveBtn"));
  await page.settle();
  assert.deepEqual(page.server.calls.find((c) => c.path === "/api/player/queue").body.tracks.map((t) => t.id), [D.id]);

  await page.emit("recommendation_changed", { track: ref(D), hidden: true });
  assert.deepEqual(rows(), []);
  assert.match(page.discover.innerHTML, /data-rec-manage/);

  page.rytm.app.navigateView("discover");
  await page.settle();
  page.rytm.discoverView.openMix(page.rytm.discoverView.getMergedMixes()[0]);
  await page.settle();
  assert.deepEqual(rows(), [A.id, D.id], "a mix is a playlist and keeps its tracks");
  assert.doesNotMatch(page.discover.innerHTML, /data-rec-hide/);
});

test("every hidden-recommendation string exists in English and Japanese with the same placeholders", async () => {
  const page = await openPage({ locale: "en" });
  assert.match(page.home.innerHTML, /aria-label="Don&#39;t show in recommendations"/);
  const used = new Set(["js/app.js", "js/discover.js"].flatMap((file) => Array.from(readUi(file).matchAll(/\bt\("(rec_[a-z_]+)"/g), ([, key]) => key)));
  assert.ok(used.size >= 10);
  const holes = (text) => (text.match(/\{\w+\}/g) || []).sort().join();
  for (const key of used) {
    assert.ok(page.tables.en[key] && page.tables.ja[key], key);
    assert.equal(holes(page.tables.ja[key]), holes(page.tables.en[key]), key);
  }
});

test("a delayed hide notification after both saves cannot reverse Undo or steal keyboard focus", async () => {
  const page = await openPage();
  await page.hide(A.id, page.home, { detail: 0 });
  await page.toastAction("Alpha");
  const restored = page.hideButton(A.id);
  assert.equal(page.doc.activeElement === restored, true);
  assert.equal(page.server.hidden.size, 0);
  const release = page.server.hold("GET", HIDDEN);
  await page.emit("recommendation_changed", { track: ref(A), hidden: true });
  assert.deepEqual(page.shown(), ids(A, B, C, D));
  assert.equal(page.hideButton(A.id) === restored, true);
  await page.emit("recommendation_changed", { track: ref(A), hidden: false });
  release();
  await page.settle();
  assert.equal(page.hideButton(A.id) === restored, true);
  assert.equal(page.server.saves().length, 2);
});

test("a real remote change after Undo still wins even if our own notifications were lost", async () => {
  const page = await openPage();
  await page.hide(B.id);
  await page.toastAction("Bravo");
  page.server.hidden.set(B.id, ref(B));
  await page.emit("recommendation_changed", { track: ref(B), hidden: true });
  assert.deepEqual(page.shown(), ids(A, C, D));
  assert.equal(page.server.saves().length, 2);
});

test("failed hide followed by a failed Undo never offers a retry for an already visible song", async () => {
  const page = await openPage();
  const release = page.server.hold("PUT", HIDDEN);
  page.server.failPuts = 2;
  await page.hide(A.id);
  await page.toastAction("Alpha");
  release();
  await page.settle();
  assert.equal(page.server.hidden.size, 0);
  assert.deepEqual(page.shown(), ids(A, B, C, D));
  assert.equal(page.toasts().some((el) => el.textContent.includes("保存できませんでした")), false);
});

test("if Undo alone fails the saved hide is retained and can be retried", async () => {
  const page = await openPage();
  await page.hide(A.id);
  page.server.failPuts = 1;
  await page.toastAction("Alpha");
  assert.deepEqual(page.shown(), ids(B, C, D));
  await page.toastAction("保存できませんでした");
  assert.deepEqual(page.shown(), ids(A, B, C, D));
  assert.equal(page.server.hidden.size, 0);
});

test("re-entering Discover during a restore skips the server-filtered cache", async () => {
  const page = await openPage({ server: createServer({ hidden: [A] }) });
  const rows = () => page.discover.querySelectorAll("[data-disc-track-id]").map((el) => el.dataset.discTrackId);
  page.rytm.app.navigateView("discover");
  await page.settle();
  assert.deepEqual(rows(), [D.id]);
  page.server.hidden.delete(A.id);
  const release = page.server.hold("GET", "/api/music/discover");
  await page.emit("recommendation_changed", { track: ref(A), hidden: false });
  page.rytm.app.navigateView("home");
  page.rytm.app.navigateView("discover");
  await page.settle();
  release();
  await page.settle();
  assert.deepEqual(rows(), [A.id, D.id]);
});

test("a failed Discover restore refresh keeps the feed but retries on the next visit", async () => {
  const page = await openPage({ server: createServer({ hidden: [A] }) });
  const rows = () => page.discover.querySelectorAll("[data-disc-track-id]").map((el) => el.dataset.discTrackId);
  page.rytm.app.navigateView("discover");
  await page.settle();
  page.server.hidden.delete(A.id);
  page.server.offline = true;
  await page.emit("recommendation_changed", { track: ref(A), hidden: false });
  assert.deepEqual(rows(), [D.id]);
  page.server.offline = false;
  page.rytm.app.navigateView("home");
  page.rytm.app.navigateView("discover");
  await page.settle();
  assert.deepEqual(rows(), [A.id, D.id]);
});

test("Discover keeps a complete feed for an immediate hide and Undo without refetching", async () => {
  const page = await openPage();
  page.rytm.app.navigateView("discover");
  await page.settle();
  const count = () => page.server.count("GET", "/api/music/discover");
  const initial = count();
  await page.hide(A.id, page.discover);
  await page.toastAction("Alpha");
  page.rytm.app.navigateView("home");
  page.rytm.app.navigateView("discover");
  await page.settle();
  assert.equal(count(), initial);
});

test("three delayed notices cannot undo a second deliberate hide of the same song", async () => {
  const page = await openPage();
  await page.hide(A.id);
  await page.toastAction("Alpha");
  await page.hide(A.id);
  assert.deepEqual(page.server.saves().map(({ hidden }) => hidden), [true, false, true]);
  for (const hidden of [true, false, true]) {
    await page.emit("recommendation_changed", { track: ref(A), hidden });
    assert.deepEqual(page.shown(), ids(B, C, D));
  }
  assert.equal(page.server.saves().length, 3);
});
