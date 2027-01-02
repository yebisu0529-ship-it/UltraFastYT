"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const { readUi } = require("./harness.js");

class Element extends EventTarget {
  children = [];
  dataset = {};
  style = {};
  attributes = new Map();
  classList = { toggle() {} };

  get childElementCount() { return this.children.length; }
  appendChild(child) { this.children.push(child); }
  replaceChildren() { this.children.length = 0; }
  getAttribute(name) { return this.attributes.get(name) ?? null; }
  hasAttribute(name) { return this.attributes.has(name); }
  setAttribute(name, value) { this.attributes.set(name, value); }
  getBoundingClientRect() { return { left: 0, width: 400, height: 26 }; }
  getContext() { return null; }
}

function player(duration = 100000) {
  const waveform = new Element();
  const markers = new Element();
  const children = new Map([
    [".dock-scrub-track", new Element()], [".wf-canvas", new Element()],
    [".wf-markers", markers], [".wf-hover-tip", new Element()]
  ]);
  waveform.querySelector = (selector) => children.get(selector);
  const ids = new Map([["dockWaveform", waveform], ["dockScrubFill", new Element()]]);
  const document = new Element();
  document.body = new Element();
  document.getElementById = (id) => ids.get(id) ?? null;
  document.createElement = () => new Element();
  const seeks = [];
  const window = { RYTM: { api: { seek: async (ms) => { seeks.push(ms); } } } };
  const context = vm.createContext({ window, document });
  const app = readUi("js/app.js").replace('document.addEventListener("DOMContentLoaded", boot);',
    'window.testPlayer = { state, bindMusicWaveform, renderMusicProgress, findWaveformSectionAt, clearTrackWaveformState };');
  vm.runInContext(app, context, { filename: "app.js" });
  vm.runInContext(readUi("js/lyrics.js"), context, { filename: "lyrics.js" });
  const { state, bindMusicWaveform, renderMusicProgress, findWaveformSectionAt } = window.testPlayer;
  state.lastTrackId = "test-track";
  state.snapshot = { current_track: { id: state.lastTrackId }, duration_ms: duration };
  bindMusicWaveform(waveform);
  window.RYTM.lyrics.currentTrackId = state.lastTrackId;
  return {
    markers, seeks, window, waveform,
    apply: (map) => window.RYTM.app.applyWaveformMap(state.lastTrackId, map),
    progress: (durationMs) => {
      state.snapshot.duration_ms = durationMs;
      renderMusicProgress("dock", 0, durationMs, 0);
    },
    sectionAt: (ms) => findWaveformSectionAt(state.currentWaveform, ms)
  };
}

function analysis(sections, fields = {}) {
  return {
    version: 2, revision: 1, duration_ms: 100000, covered_ms: 100000,
    is_complete: true, peaks: [32, 48], peak_drop_ms: null, climax_ms: null,
    sections, ...fields
  };
}

function section(kind, start_ms, end_ms) {
  return { kind, start_ms, end_ms, intensity: 220 };
}

function clickMarker(marker) {
  marker.dispatchEvent(new Event("pointerdown", { bubbles: true }));
  marker.dispatchEvent(new Event("click", { bubbles: true, cancelable: true }));
}

test("marker clicks seek to each chorus start and show the chorus at the boundary", () => {
  const p = player();
  assert.equal(p.apply(analysis([
    section("drop", 12500, 17500), section("verse", 17500, 30001),
    section("chorus", 30001, 45000), section("chorus", 75000, 95000)
  ], { peak_drop_ms: 12500, climax_ms: 41321 })), true);
  assert.deepEqual(p.markers.children.map((el) => el.dataset.kind), ["chorus", "chorus"]);
  assert.equal(Number.parseFloat(p.markers.children[0].style.left), 30.001);
  assert.equal(Number.parseFloat(p.markers.children[1].style.left), 75);
  p.markers.children.forEach(clickMarker);
  assert.deepEqual(p.seeks, [30001, 75000]);
  assert.equal(p.sectionAt(p.seeks[0]).kind, "chorus");
  const ctx = p.window.RYTM.lyrics.resolveWaveformContext(p.seeks[0], {
    map: p.window.__rytmWaveformState.map,
    activeSection: section("verse", 17500, 30001), sectionLabel: "Verse"
  });
  assert.equal(ctx.sectionKind, "chorus");
  assert.equal(ctx.isClimax, true);
});

test("drop-only map can be clicked before playback duration arrives and stays aligned as it changes", () => {
  const p = player(0);
  p.apply(analysis([section("drop", 45000, 55000)], { peak_drop_ms: 49000 }));
  const [drop] = p.markers.children;
  assert.equal(drop.dataset.kind, "drop");
  assert.equal(Number.parseFloat(drop.style.left), 45);
  clickMarker(drop);
  p.progress(90000);
  assert.equal(Number.parseFloat(p.markers.children[0].style.left), 50);
  clickMarker(p.markers.children[0]);
  assert.deepEqual(p.seeks, [45000, 45000]);
});

test("only reachable choruses take priority over a drop as playback and loop lengths change", () => {
  const p = player(60000);
  p.apply(analysis([section("drop", 30000, 40000), section("chorus", 60000, 90000)]));
  const click = (kind) => {
    assert.equal(p.markers.children.length, 1);
    const [marker] = p.markers.children;
    assert.equal(marker.dataset.kind, kind);
    clickMarker(marker);
  };
  click("drop");
  p.progress(59000);
  click("drop");
  p.progress(100000);
  click("chorus");
  p.window.testPlayer.state.snapshot.ab_loop = [15000, 60000];
  clickMarker(p.markers.children[0]);
  assert.deepEqual(p.seeks, [30000, 30000, 60000], "a stale marker must not seek back to A");
  p.progress(100000);
  click("drop");
  assert.equal(Number.parseFloat(p.markers.children[0].style.left), 30);
  p.window.testPlayer.state.snapshot.ab_loop = [15000, 30000];
  p.progress(100000);
  assert.equal(p.markers.hidden, true);
  p.window.testPlayer.state.snapshot.ab_loop = null;
  p.progress(100000);
  click("chorus");
  assert.deepEqual(p.seeks, [30000, 30000, 60000, 30000, 60000]);
});

test("absent peak timestamps stay absent and no highlight marker is invented", () => {
  const p = player();
  p.apply(analysis([section("verse", 0, 30000), section("chorus", null, 80000)]));
  const { map } = p.window.__rytmWaveformState;
  assert.equal(map.peak_drop_ms, null);
  assert.equal(map.climax_ms, null);
  assert.equal(p.markers.hidden, true);
  const lyrics = p.window.RYTM.lyrics;
  assert.equal(lyrics.resolveWaveformContext(0, { map }).isClimax, false);
  assert.equal(lyrics.resolveWaveformContext(0, { map: { ...map, revision: 2, peak_drop_ms: 0 } }).isClimax, true);
  assert.equal(lyrics.resolveWaveformContext(0, { map: { ...map, revision: 2, climax_ms: 0 } }).isClimax, true);
});

test("v2 replaces a cached v1 at the same revision and coverage", () => {
  const p = player();
  const v1 = analysis([section("chorus", 24000, 38000)], { version: 1 });
  const v2 = analysis([section("chorus", 29000, 38000)]);
  const lyrics = p.window.RYTM.lyrics;
  assert.equal(lyrics.applyWaveformMap("test-track", v1), true);
  assert.equal(p.apply(v1), true);
  assert.equal(p.apply(v2), true);
  assert.equal(lyrics.resolveWaveformContext(25000, p.window.__rytmWaveformState).sectionKind, "");
  assert.equal(p.apply({ ...v1, revision: 2 }), false);
  clickMarker(p.markers.children[0]);
  assert.deepEqual(p.seeks, [29000]);
});

test("the whole chorus marker hit area previews the exact seek position even over the preceding verse", () => {
  const p = player();
  p.apply(analysis([section("verse", 0, 72000), section("chorus", 72000, 86000)]));
  const marker = p.markers.children[0];
  const hover = p.waveform.querySelector(".wf-hover-tip");
  const at = hit => {
    const e = new Event("pointermove");
    Object.defineProperties(e, {
      clientX: { value: 287 }, pointerType: { value: "mouse" }, pointerId: { value: 1 },
      target: { value: { closest: selector => selector === ".wf-marker" && hit ? marker : null } }
    });
    p.waveform.dispatchEvent(e);
  };
  at(false);
  assert.match(hover.textContent, /1:11.*(Verse|Aメロ)/);
  at(true);
  assert.match(hover.textContent, /1:12.*(Chorus|サビ)/);
  assert.equal(Number.parseFloat(hover.style.left), 72);
  clickMarker(marker);
  assert.deepEqual(p.seeks, [72000]);
});

test("hover never borrows a previous track's duration and clears on a track change", () => {
  const p = player(0);
  p.apply(analysis([section("chorus", 72000, 86000)]));
  const { state } = p.window.testPlayer;
  const tip = p.waveform.querySelector(".wf-hover-tip");
  const move = () => {
    const e = new Event("pointermove");
    Object.defineProperties(e, {
      clientX: { value: 280 }, pointerType: { value: "mouse" }, pointerId: { value: 1 }
    });
    p.waveform.dispatchEvent(e);
  };
  move();
  assert.equal(tip.hidden, false);
  state.lastTrackId = "other";
  state.snapshot.current_track = { id: state.lastTrackId };
  move();
  assert.equal(tip.hidden, true);

  p.apply(analysis([section("drop", 20000, 40000)]));
  move();
  assert.equal(tip.hidden, false);
  state.lastTrackId = null;
  state.snapshot.current_track = null;
  p.window.testPlayer.clearTrackWaveformState();
  assert.equal(tip.hidden, true, "stopping should clear the old tooltip even if the pointer stays still");
  assert.equal(p.markers.hidden, true);
});
