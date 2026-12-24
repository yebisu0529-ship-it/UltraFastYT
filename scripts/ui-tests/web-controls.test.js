"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const { readUi, settle } = require("./harness.js");

function createPage() {
  const handlers = new Map();
  const elements = new Map();
  const records = { copies: [], fullscreen: [], mini: 0, translate: 0 };
  let modal = false;
  const document = {
    activeElement: { tagName: "BODY" },
    body: { classList: { toggle() {} } },
    documentElement: { requestFullscreen() { records.fullscreen.push("enter"); } },
    exitFullscreen() { records.fullscreen.push("exit"); },
    addEventListener() {},
    createElement: () => ({ getContext: () => null }),
    getElementById: (id) => elements.get(id) ?? null,
    querySelector: (selector) => (modal && selector === "dialog[open]" ? {} : null),
    querySelectorAll: () => []
  };
  const sandbox = vm.createContext({
    document,
    navigator: {
      language: "en",
      clipboard: { async writeText(link) { records.copies.push(link); } }
    },
    performance,
    console,
    // The player arms one-shot timers (control auto-hide, the 2x hold); these tests only check routing.
    setTimeout: () => 0,
    clearTimeout() {}
  });
  sandbox.window = sandbox;
  sandbox.addEventListener = (event, listener) => handlers.set(event, listener);
  sandbox.matchMedia = () => ({ matches: false, addEventListener() {} });
  const run = (file, transform = (source) => source) =>
    vm.runInContext(transform(readUi(file)), sandbox, { filename: file });
  run("js/i18n.js", (source) => source.replace("const LOCALE_STORAGE_KEY", "window.localeTables = DICT; const LOCALE_STORAGE_KEY"));
  const rytm = sandbox.RYTM;
  Object.assign(rytm, {
    api: {},
    svgArt: (a, b) => "art-" + a + b,
    commandPalette: { isOpen: () => false, close() {}, toggle() { records.palette = (records.palette || 0) + 1; } },
    miniPlayer: { toggle() { records.mini++; } }
  });
  run("js/youtube-axis.js");
  Object.assign(rytm.youtubeAxis, {
    activeTab: "cinema",
    currentVideo: { id: "aBcD1234-__" },
    getCurrentPositionMs: () => 7999,
    toggleTalkTranslate() { records.translate++; }
  });
  run("js/app.js", (source) => source.replace(
    'document.addEventListener("DOMContentLoaded", boot);',
    "window.testApp = { wireGlobalEvents, state, normalizeGlassMode, syncQueueUI, trackRowHtml, trackCardHtml, activateHomeLead, updateHomeHero, scheduleAudioRetry, browserAudio, syncAudioElement };"
  ));
  const { wireGlobalEvents, state, normalizeGlassMode } = sandbox.testApp;
  const makeElement = (id, tagName = "DIV") => {
    const listeners = new Map();
    const classes = new Set();
    const el = {
      id, tagName, value: "",
      focus: () => { document.activeElement = el; },
      blur: () => { if (document.activeElement === el) document.activeElement = document.body; },
      select() {},
      contains: (target) => target === el || (id === "queueDrawer" && target?.id === "queueSearchInput"),
      setAttribute() {},
      classList: { toggle(name, on) { if (on) classes.add(name); else classes.delete(name); }, contains: (name) => classes.has(name) },
      addEventListener: (event, listener) => listeners.set(event, listener),
      dispatch: (event, detail) => listeners.get(event)(detail)
    };
    elements.set(id, el);
    return el;
  };
  const key = (key, params) => {
    const event = {
      key, ...params, target: document.activeElement,
      preventDefault() { this.defaultPrevented = true; }
    };
    handlers.get("keydown")(event);
    return Boolean(event.defaultPrevented);
  };
  return {
    sandbox, run, document, rytm, records, state, normalizeGlassMode, wireGlobalEvents, makeElement, key,
    setModal: (open) => { modal = open; }
  };
}

test("local decoder failures stop once, and reopening the same file starts a new session", async () => {
  const { sandbox, document, makeElement, rytm } = createPage();
  const { scheduleAudioRetry, browserAudio, syncAudioElement } = sandbox.testApp;
  const audio = makeElement("fallbackAudio", "AUDIO");
  const stack = makeElement("toastStack");
  const banners = [];
  let paused = 0;
  Object.assign(audio, { error: { code: 4 }, paused: true, pause() {}, hasAttribute: () => false, getAttribute: () => null });
  document.body.classList.remove = () => {};
  document.createElement = () => ({ setAttribute() {}, querySelector: () => ({ addEventListener() {} }) });
  stack.querySelector = () => null;
  stack.appendChild = (node) => banners.push(node.innerHTML);
  sandbox.setTimeout = () => 1;
  sandbox.clearTimeout = () => {};
  rytm.api.normalizeAxis = (v) => v;
  rytm.api.pause = async () => { paused++; };
  const external = { id: "abcdefghijk", audio, intended: true, attempts: 0 };
  scheduleAudioRetry(external);
  assert.equal(external.attempts, 1);
  const local = browserAudio.session = { id: "local:ab9", audio, intended: true, attempts: 0, epoch: 2 };
  scheduleAudioRetry(local);
  scheduleAudioRetry(local);
  await settle();
  assert.equal(local.attempts, 0);
  assert.equal(paused, 1);
  assert.ok(banners.at(-1).includes(rytm.i18n.t("playback_local_error")));
  assert.match(banners.at(-1), /file|ファイル/i);
  const snap = { audio_engine: "browser-html5", current_track: { id: local.id }, axis: "music", status: "playing", sync_epoch: 2 };
  syncAudioElement(snap);
  assert.ok(browserAudio.session === local);
  syncAudioElement({ ...snap, sync_epoch: 3 });
  assert.ok(browserAudio.session !== local);
  assert.equal(browserAudio.session.intended, true);

  const preloaded = browserAudio.session;
  preloaded.intended = false;
  preloaded.failed = false;
  audio.error = { code: 4 };
  syncAudioElement({ ...snap, sync_epoch: 3, status: "stopped" });
  assert.ok(browserAudio.session === preloaded);
  syncAudioElement({ ...snap, sync_epoch: 4 });
  assert.ok(browserAudio.session !== preloaded);
  assert.equal(browserAudio.session.intended, true);
});

test("late sync frames cannot undo a paused snapshot or a seek, even with the same video ID", () => {
  const { rytm } = createPage();
  rytm.api.normalizeAxis = (axis) => axis;
  const player = rytm.youtubeAxis;
  const video = { paused: true, readyState: 3, play() { this.paused = false; return Promise.resolve(); }, pause() { this.paused = true; } };
  Object.assign(player, {
    activeTab: "home", getVideoEl: () => video, isCurrentMedia: () => true,
    isSyncedNative: () => true, applyAudioOwnershipToElement() {},
    syncPlayPauseUi() {}, updateTimelineHud() {}
  });
  player.stream.videoMode = "synced_native";
  const frame = (epoch, seq, position) => ({
    media_id: player.currentVideo.id, sync_epoch: epoch, seq, media_pts_ms: position, rate: 1, running: true
  });
  const paused = (epoch) => ({
    axis: "youtube", current_video: player.currentVideo, sync_epoch: epoch,
    position_ms: 20000, status: "paused", video_mode: "synced_native"
  });
  player.onVideoSyncFrame(frame(5, 30, 16000));
  assert.equal(video.paused, false);
  player.onBackendState(paused(5));
  assert.equal(video.paused, true);
  for (const stale of [frame(5, 30, 16000), frame(5, 25, 14000), frame(4, 91, 8000)]) {
    player.onVideoSyncFrame(stale);
    assert.equal(video.paused, true);
    assert.equal(player.sync.anchor.media_pts_ms, 20000);
  }
  player.onBackendState(paused(6));
  player.onVideoSyncFrame(frame(6, 1, 1000));
  assert.equal(video.paused, false);
  assert.equal(player.sync.anchor.media_pts_ms, 1000);
  player.onBackendState(paused(5));
  assert.equal(player.sync.anchor.media_pts_ms, 1000);
  assert.equal(player.sync.syncEpoch, 6);
});

test("the palette shortcut accepts Ctrl or Command without consuming other shortcuts or toggling on repeat", () => {
  const page = createPage();
  page.wireGlobalEvents();
  for (const modifier of [{ ctrlKey: true }, { metaKey: true }]) {
    assert.equal(page.key("k", modifier), true);
    assert.equal(page.key("k", { ...modifier, repeat: true }), true);
    assert.equal(page.key("K", { ...modifier, shiftKey: true }), false);
    assert.equal(page.key("k", { ...modifier, altKey: true }), false);
  }
  assert.equal(page.records.palette, 2);
});

test("Escape follows the current lyric after scrolling without stealing input or closing two layers", () => {
  const page = createPage();
  const { state, rytm, key } = page;
  Object.assign(state, { axis: "music", view: "stage" });
  let returns = 0;
  rytm.lyrics = { follow: "reading", returnToCurrent() { returns++; } };
  page.makeElement("queueDrawer");
  page.makeElement("queueSearchInput", "INPUT");
  page.makeElement("queueBackdrop");
  page.makeElement("queueCloseBtn");
  page.wireGlobalEvents();
  key("Escape", { isComposing: true });
  key("Escape", { repeat: true });
  state.queueOpen = true;
  key("Escape");
  assert.equal(state.queueOpen, false);
  key("Escape", { defaultPrevented: true });
  page.setModal(true);
  key("Escape");
  page.setModal(false);
  state.view = "home";
  key("Escape");
  state.view = "stage";
  assert.equal(returns, 0);
  assert.equal(key("Escape"), true);
  assert.equal(returns, 1);
});

test("queue and cards show artwork even for a local track without a cover", () => {
  const page = createPage();
  const list = page.makeElement("queueList");
  list.querySelectorAll = () => [];
  const track = { id: "local:123", title: "Rain", artist: "Sky", thumbnail_url: "" };
  page.state.snapshot = { queue: { items: [track], current_index: 0 } };
  const { syncQueueUI, trackRowHtml, trackCardHtml } = page.sandbox.testApp;
  syncQueueUI();
  for (const html of [list.innerHTML, trackRowHtml(track, 0), trackCardHtml(track)]) {
    assert.match(html, /src="art-#[^"]+"/);
  }
  assert.match(trackCardHtml({ ...track, thumbnail_url: "real.jpg" }), /src="real.jpg"/);
});

test("queue, track and playlist controls use named buttons with decorative vector icons", () => {
  const page = createPage();
  const list = page.makeElement("queueList");
  list.querySelectorAll = () => [];
  const sample = { id: "QQabcdefgh0", title: "Coast", artist: "Sea", duration_ms: 123_000 };
  page.state.snapshot = { queue: { items: [sample], current_index: 0 } };
  const { syncQueueUI, trackRowHtml, trackCardHtml } = page.sandbox.testApp;
  syncQueueUI();
  const row = trackRowHtml(sample, 0, { removeFromPlaylistId: "list" });
  const card = trackCardHtml({ ...sample, is_liked: true });
  for (const [html, marker] of [
    [list.innerHTML, "queue-drag-handle"], [row, "data-track-more"], [row, "data-row-pl-remove"],
    [row, "data-row-like"], [card, "data-row-like"]
  ]) {
    const match = html.match(new RegExp('<button[^>]*' + marker + '[^>]*>.*?</button>', "s"));
    assert.ok(match, marker);
    assert.match(match[0], /aria-label="[^"]+"/);
    assert.match(match[0], /<svg [^>]*aria-hidden="true"/);
    assert.doesNotMatch(match[0], /[⠿×⋮♥♡]/);
  }
  assert.match(card, /aria-pressed="true"/);
  assert.match(row, /aria-pressed="false"/);
});

test("Cinema Ctrl+Shift+L reaches Talk once outside text fields, IME and dialogs", () => {
  const page = createPage();
  page.state.axis = "youtube";
  page.wireGlobalEvents();
  const shortcut = { ctrlKey: true, shiftKey: true };
  assert.equal(page.key("L", shortcut), true);
  assert.equal(page.key("L", { metaKey: true, shiftKey: true }), true);
  page.key("L", { ...shortcut, repeat: true });
  page.key("L", { ...shortcut, isComposing: true });
  page.key("L", { ...shortcut, keyCode: 229 });
  page.key("L", { ...shortcut, altKey: true });
  page.setModal(true);
  page.key("L", shortcut);
  page.setModal(false);
  page.makeElement("entry", "INPUT").focus();
  page.key("L", shortcut);
  assert.equal(page.records.translate, 2);
});

test("Shift+P and Shift+N skip one song in Music and leave typing and Cinema alone", async () => {
  const page = createPage();
  page.wireGlobalEvents();
  const calls = [];
  page.rytm.api.prev = async () => { calls.push("prev"); };
  page.rytm.api.next = async () => { calls.push("next"); };
  const shift = { shiftKey: true };
  assert.equal(page.key("P", shift), true);
  assert.equal(page.key("N", shift), true);
  page.key("N", { ...shift, repeat: true });
  assert.equal(page.key("p"), false);
  assert.equal(page.key("N", { ...shift, ctrlKey: true }), false);
  assert.equal(page.key("P", { ...shift, isComposing: true }), false);
  page.makeElement("typed", "INPUT").focus();
  assert.equal(page.key("N", shift), false);
  page.document.activeElement.blur();
  page.state.axis = "youtube";
  page.key("N", shift);
  await new Promise((resolve) => setImmediate(resolve));
  assert.deepEqual(calls, ["prev", "next"]);
});

test("Music F enters and exits fullscreen, while Shift+F opens Mini", () => {
  const page = createPage();
  page.wireGlobalEvents();
  assert.equal(page.key("f"), true);
  page.document.fullscreenElement = page.document.documentElement;
  page.key("f");
  page.key("F", { shiftKey: true });
  page.key("f", { repeat: true });
  assert.deepEqual(page.records.fullscreen, ["enter", "exit"]);
  assert.equal(page.records.mini, 1);
});

function createPalettePage() {
  const page = createPage();
  const frames = [];
  page.sandbox.requestAnimationFrame = (callback) => frames.push(callback);
  page.sandbox.clearTimeout = clearTimeout;
  const opener = page.makeElement("cmdOpenBtn", "BUTTON");
  const overlay = page.makeElement("cmdPaletteOverlay");
  const input = page.makeElement("cmdPaletteInput", "INPUT");
  const results = page.makeElement("cmdPaletteResults");
  overlay.contains = (el) => el === input || el === results;
  overlay.classList.add = (name) => overlay.classList.toggle(name, true);
  overlay.classList.remove = (name) => overlay.classList.toggle(name, false);
  results.querySelectorAll = () => [];
  results.querySelector = () => null;
  page.run("js/command-palette.js");
  const palette = page.rytm.commandPalette;
  palette.init({});
  const flush = () => frames.splice(0).forEach((callback) => callback());
  return { page, palette, opener, input, results, flush };
}

for (const [locale, liked] of [["ja", "高評価"], ["en", "Liked"]]) {
  test(`the palette says in words that a song is liked (${locale})`, () => {
    const { page, palette, results } = createPalettePage();
    page.rytm.i18n.setLocale(locale);
    palette.init({ getLocalLibrary: () => [{ id: "a", title: "Song", artist: "Singer", is_liked: true }] });
    palette.open();
    assert.ok(results.innerHTML.includes(`Singer · ${liked}`), results.innerHTML);
    assert.doesNotMatch(results.innerHTML, /♥/);
  });
}

test("Escape restores palette focus before an immediate Ctrl+F can be mistaken for typing", () => {
  const { page, palette, opener, input, flush } = createPalettePage();
  page.makeElement("queueDrawer");
  page.makeElement("queueBackdrop");
  const search = page.makeElement("queueSearchInput", "INPUT");
  page.wireGlobalEvents();
  opener.focus();
  palette.open();
  flush();
  assert.equal(page.document.activeElement, input);
  input.dispatch("keydown", { key: "Escape", preventDefault() {}, stopPropagation() {} });
  assert.equal(palette.isOpen(), false);
  assert.equal(page.document.activeElement.id, opener.id);
  assert.equal(page.key("f", { ctrlKey: true }), true);
  assert.equal(page.document.activeElement.id, search.id);
});

test("a closed palette never steals focus from a different control on the next frame", () => {
  const { page, palette, opener, flush } = createPalettePage();
  const next = page.makeElement("dockQueueBtn", "BUTTON");
  opener.focus();
  palette.open();
  next.focus();
  palette.close();
  flush();
  assert.equal(page.document.activeElement.id, next.id);
});

test("the palette shows the current Music shortcut for the mini player", () => {
  const { page, palette, results } = createPalettePage();
  palette.open();
  const name = page.rytm.i18n.t("cmd_toggle_mini");
  const row = results.innerHTML.split("data-pidx=").find((part) => part.includes(name));
  assert.ok(row);
  assert.match(row, />Shift\+F<\/span>/);
});

test("Ctrl+F opens and focuses queue search, which filters titles and artists without changing indices", () => {
  const page = createPage();
  const search = page.makeElement("queueSearchInput", "INPUT");
  const drawer = page.makeElement("queueDrawer");
  const empty = page.makeElement("queueSearchEmpty");
  page.makeElement("queueBackdrop");
  page.makeElement("queueCloseBtn");
  const tracks = ["Summer Blue Artist A", "Quiet Rain Artist B"];
  const rows = tracks.map((queueSearch, qidx) => {
    const row = page.makeElement(`row${qidx}`);
    row.dataset = { queueSearch, qidx: String(qidx) };
    return row;
  });
  page.makeElement("queueList").querySelectorAll = () => rows;
  const trigger = page.makeElement("dockQueueBtn", "BUTTON");
  trigger.focus();
  page.wireGlobalEvents();
  assert.equal(page.key("f", { ctrlKey: true }), true);
  assert.equal(drawer.inert, false);
  assert.equal(page.document.activeElement, search);
  search.value = "  ARTIST B ";
  search.dispatch("input");
  assert.deepEqual(rows.map((el) => el.classList.contains("hidden")), [true, false]);
  assert.equal(rows[1].dataset.qidx, "1");
  assert.equal(empty.hidden, true);
  search.value = "summer";
  search.dispatch("input");
  assert.deepEqual(rows.map((el) => el.classList.contains("hidden")), [false, true]);
  search.value = "missing";
  search.dispatch("input");
  assert.equal(empty.hidden, false);
  page.key("Escape");
  assert.equal(search.value, "");
  assert.equal(drawer.inert, true);
  assert.equal(empty.hidden, true);
  assert.equal(page.document.activeElement, trigger);
});

test("Ctrl+Shift+C copies only canonical URLs, omits live timestamps and skips local tracks", async () => {
  const page = createPage();
  const shortcut = { ctrlKey: true, shiftKey: true };
  page.state.snapshot = { current_track: { id: "1234567890_", source: "local" } };
  page.state.lastSyncedPosMs = 83_999;
  page.wireGlobalEvents();
  page.key("C", shortcut);
  page.state.snapshot.current_track.source = "youtube_music";
  page.key("C", shortcut);
  page.state.axis = "youtube";
  page.key("C", shortcut);
  page.rytm.youtubeAxis.videoMeta = { is_live: true };
  page.key("C", shortcut);
  await settle();
  assert.deepEqual(page.records.copies, [
    "https://music.youtube.com/watch?v=1234567890_&t=83s",
    "https://youtu.be/aBcD1234-__?t=7s",
    "https://youtu.be/aBcD1234-__"
  ]);
});

test("lyrics controls serialize per-track writes and restore the saved offset on a new page", async () => {
  const stored = new Map([["/api/lyrics/other/offset", -125]]);
  const writes = [];
  let release;
  const initialize = () => {
    const page = createPage();
    page.rytm.api.request = async (method, path, body) => {
      if (method === "PUT") {
        writes.push([path, body.offset_ms]);
        if (writes.length === 1) await new Promise((resolve) => { release = resolve; });
        stored.set(path, body.offset_ms);
      }
      return { offset_ms: stored.get(path) ?? 0 };
    };
    page.run("js/lyrics.js");
    return page.rytm.lyrics;
  };
  const lyrics = initialize();
  lyrics.setLoading({ id: "track" });
  await settle();
  const buttons = ["offset-up", "offset-down", "offset-reset"].map((lyricCtl) => ({
    dataset: { lyricCtl },
    addEventListener(event, listener) { this.click = listener; }
  }));
  const header = { querySelectorAll: () => buttons };
  lyrics.container = { querySelector: () => header };
  lyrics.bindHeaderEvents();
  lyrics.container = null;
  buttons[0].click({ shiftKey: false });
  buttons[0].click({ shiftKey: true });
  buttons[1].click({ shiftKey: false });
  assert.equal(lyrics.offsetMs, 500);
  await settle();
  assert.deepEqual(writes, [["/api/lyrics/track/offset", 100]]);
  release();
  await settle();
  assert.deepEqual(writes.map(([, ms]) => ms), [100, 600, 500]);
  const reopened = initialize();
  reopened.setLoading({ id: "other" });
  await settle();
  assert.equal(reopened.offsetMs, -125);
  reopened.setLoading({ id: "track" });
  await settle();
  assert.equal(reopened.offsetMs, 500);
  await reopened.setOffset(0);
  assert.equal(stored.get("/api/lyrics/track/offset"), 0);
});

test("a lyrics offset response from a previous track leaves the current track alone", async () => {
  const page = createPage();
  let resolvePrevious;
  page.rytm.api.request = async (method, path) => {
    if (path === "/api/lyrics/previous/offset") {
      return new Promise((resolve) => { resolvePrevious = resolve; });
    }
    return { offset_ms: 700 };
  };
  page.run("js/lyrics.js");
  const lyrics = page.rytm.lyrics;
  lyrics.setLoading({ id: "previous" });
  await settle();
  lyrics.setLoading({ id: "current" });
  await settle();
  resolvePrevious({ offset_ms: -1200 });
  await settle();
  assert.equal(lyrics.offsetMs, 700);
});

function checkEmptyHome(locale, search, selectTrack, ready) {
  const page = createPage();
  const { rytm, state, makeElement } = page;
  rytm.i18n.setLocale(locale);
  const { activateHomeLead, updateHomeHero } = page.sandbox.testApp;
  const title = makeElement("homeHeroTitle");
  const artist = makeElement("homeHeroArtist");
  const action = makeElement("homePlayLeadBtn", "BUTTON");
  const menu = makeElement("homeHeroActions");
  const next = makeElement("homePlayNextBtn", "BUTTON");
  const cover = makeElement("homeHeroArt", "IMG");
  cover.getAttribute = (key) => cover[key];
  let searches = 0;
  let placeholders = 0;
  rytm.svgArt = () => { placeholders++; return "placeholder"; };
  rytm.commandPalette.open = () => searches++;
  state.homeData = { quick_picks: [] };
  updateHomeHero();
  assert.equal(action.textContent, search);
  activateHomeLead();
  assert.equal(searches, 1);
  assert.equal(menu.classList.contains("hidden"), true);
  assert.equal(next.disabled, true);
  state.snapshot = { current_track: { id: "song", title: "Music", artist: "Artist", thumbnail_url: "art" } };
  updateHomeHero();
  assert.equal(title.textContent, "Music");
  assert.equal(artist.textContent, "Artist");
  assert.equal(cover.src, "art");
  assert.equal(menu.classList.contains("hidden"), false);
  assert.equal(next.disabled, false);
  state.snapshot = {};
  updateHomeHero();
  assert.equal(action.textContent, search);
  assert.equal(title.textContent, selectTrack);
  assert.equal(artist.textContent, ready);
  assert.equal(cover.src, "placeholder");
  assert.equal(placeholders, 1);
}

test("an empty home opens search and clears stale track controls in Japanese", () => {
  checkEmptyHome("ja", "検索", "曲を選択", "再生待機中");
});

test("an empty home opens search and clears stale track controls in English", () => {
  checkEmptyHome("en", "Search", "Select a track", "Ready");
});

test("a text with only an English fallback is in both dictionaries", () => {
  const page = createPage();
  const files = Array.from(readUi("index.html").matchAll(/\bjs\/[\w-]+\.js\b/g), ([file]) => file);
  const keys = files.flatMap((file) =>
    Array.from(readUi(file).matchAll(/\btr\(\s*"([a-z][\w.]*)"\s*,\s*"/g), ([, key]) => key));
  assert.ok(keys.length > 100);
  for (const locale of ["en", "ja"]) {
    page.rytm.i18n.setLocale(locale);
    assert.deepEqual(keys.filter((key) => page.rytm.i18n.t(key) === key), [], locale);
  }
});

test("both dictionaries cover translated Web template attributes and literal player labels", () => {
  const page = createPage();
  const keys = new Set(Array.from(readUi("index.html").matchAll(/\bdata-i18n(?:-aria-label|-title|-placeholder)?="([^"]+)"/g), ([, key]) => key));
  for (const file of ["js/app.js", "js/lyrics.js"]) {
    for (const [, key] of readUi(file).matchAll(/\bt\("([a-z][\w.]*)"\)/g)) keys.add(key);
  }
  for (const locale of ["en", "ja"]) {
    const missing = [...keys].filter((key) => !Object.hasOwn(page.sandbox.localeTables[locale], key));
    assert.deepEqual(missing, [], locale);
  }
  assert.deepEqual(["clear", " Dark ", "off", "legacy", null].map(page.normalizeGlassMode), ["clear", "dark", "off", "off", "off"]);
});

test("the narrow-screen Talk grid overrides expanded, collapsed and theater variants", () => {
  const css = readUi("styles/kodama.css");
  const narrow = css.split("@media (max-width: 980px)")[1]?.split("@media")[0] ?? "";
  const rule = /([^{}]+)\{\s*grid-template-columns:\s*minmax\(0,\s*1fr\);\s*\}/g;
  const selectors = Array.from(narrow.matchAll(rule), ([, group]) => group.trim().split(/,\s*/)).flat();
  assert.deepEqual(selectors, [
    ".yt-cinema-grid.talk-open",
    ".yt-cinema-grid.drawer-collapsed.talk-open",
    ".yt-cinema-grid.theater.talk-open"
  ]);
});
