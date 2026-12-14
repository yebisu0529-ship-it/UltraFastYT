"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const { readUi } = require("./harness.js");

class Element extends EventTarget {
  children = [];
  attributes = new Map();
  dataset = {};
  scrollTop = 0;
  clientHeight = 100;
  style = new Map();
  classes = new Set();
  classList = {
    add: (...names) => names.forEach(name => this.classes.add(name)),
    remove: (...names) => names.forEach(name => this.classes.delete(name)),
    toggle: (name, force) => force ? this.classes.add(name) : this.classes.delete(name)
  };

  constructor() {
    super();
    this.style.setProperty = this.style.set.bind(this.style);
  }

  appendChild(child) { this.children.push(child); }
  setAttribute(name, value) { this.attributes.set(name, value); }
  removeAttribute(name) { this.attributes.delete(name); }
  querySelector() { return null; }
  querySelectorAll() { return this.children; }
  getBoundingClientRect() { return { top: 100 }; }
  scrollTo(options) { this.scroll = options; }
}

function lyricsStage(lines, reduced = false) {
  const scroller = new Element();
  const panel = new Element();
  panel.querySelector = selector => selector === "#lyricsScrollerEl" ? scroller : null;
  const window = { RYTM: { i18n: { t: key => key } }, matchMedia: () => ({ matches: reduced }) };
  const document = { createElement: () => new Element(), head: new Element(), body: new Element() };
  vm.runInNewContext(readUi("js/lyrics.js"), { window, document }, { filename: "lyrics.js" });
  const stage = window.RYTM.lyrics;
  stage.container = panel;
  stage.bundle = { synced: true, lines };
  stage.render();
  return { stage, rows: scroller.children, scroller };
}

const sung = segment => segment.style.get("--lyric-sung") ?? "0%";

test("timed lyrics mark the current row, completed words and upcoming text through a backward seek", () => {
  const { stage, rows: [first, second, third], scroller } = lyricsStage([
    { time_ms: 1000, text: "First" },
    { time_ms: 2000, text: "Sing <this>!", translation: "Translation", words: [
      { start_ms: 2100, end_ms: 2500, text: "Sing" },
      { start_ms: 2800, end_ms: 3200, text: "<this>" }
    ] },
    { time_ms: 4000, text: "Next" }
  ], true);
  const [line, translation] = second.children;
  const [word1, word2] = line.children;
  assert.equal(line.children.map(el => el.textContent).join(""), "Sing <this>!");
  assert.equal(translation.textContent, "Translation");
  stage.updateTime(2300);
  assert.equal(second.attributes.get("aria-current"), "true");
  assert.ok(first.classes.has("past"));
  assert.ok(!third.classes.has("past") && !third.classes.has("active"));
  assert.deepEqual([sung(word1), sung(word2)], ["50%", "0%"]);
  assert.equal(scroller.scroll.behavior, "instant");
  stage.updateTime(3000);
  assert.deepEqual([sung(word1), sung(word2)], ["100%", "50%"]);
  assert.ok(word1.classes.has("sung"));
  stage.updateTime(4100);
  assert.equal(second.attributes.has("aria-current"), false);
  assert.equal(third.attributes.get("aria-current"), "true");
  stage.updateTime(2100);
  assert.deepEqual([sung(word1), sung(word2)], ["0%", "0%"]);
  assert.ok(!word1.classes.has("sung"));
});

test("line-only lyrics use the vocal curve when present and support offset and manual scroll", () => {
  const { stage, rows, scroller } = lyricsStage([
    { time_ms: 1000, text: "Vocal", vocal_curve_ms: [200, 600, 1600] },
    { time_ms: 3000, end_ms: 4000, text: "Second" }
  ]);
  const segment = row => row.children[0].children[0];
  stage.updateTime(1600);
  assert.equal(sung(segment(rows[0])), "50%");
  assert.equal(scroller.scroll.behavior, "smooth");
  scroller.dispatchEvent(new Event("wheel"));
  const lastScroll = scroller.scroll;
  stage.updateTime(3500);
  assert.equal(scroller.scroll, lastScroll);
  assert.equal(sung(segment(rows[1])), "50%");
  stage.applyOffset(-250);
  assert.equal(sung(segment(rows[1])), "25%");
});

function spectrumCanvas(mode, cover) {
  let now = 1000;
  let nextFrame;
  let paint = [];
  const gradient = { addColorStop() {} };
  const ctx = new Proxy({}, { get(target, name) {
    return target[name] ?? ((...args) => {
      if (name === "createLinearGradient") return gradient;
      if (["stroke", "fill", "fillRect", "moveTo", "lineTo", "quadraticCurveTo", "arc"].includes(name)) paint.push([name, ...args]);
    });
  } });
  const canvas = {
    isConnected: true,
    getBoundingClientRect: () => cover ? { left: 10, top: 15, width: 480, height: 540 } : { width: 256, height: 96 },
    closest: () => cover && { querySelector: () => ({ getBoundingClientRect: () => cover }) },
    getContext: () => ctx
  };
  const window = { RYTM: { themes: { getComputedColors: () => ({}) } } };
  const document = { querySelector: () => null };
  vm.runInNewContext(readUi("js/visualizer.js"), {
    window, document, performance: { now: () => now },
    requestAnimationFrame: fn => { nextFrame = fn; return 1; },
    cancelAnimationFrame: () => { nextFrame = null; }
  }, { filename: "visualizer.js" });
  const viz = window.RYTM.visualizer;
  viz.setMode(mode);
  viz.register("test", canvas);
  return {
    viz,
    frame(bin, level = 0, ms = 1000 / 60) {
      now += ms;
      if (bin !== undefined) {
        const bands = Array(64).fill(0);
        bands[bin] = level;
        viz.pushSpectrum({ bands, peak: level });
      }
      paint = [];
      const tick = nextFrame;
      nextFrame = null;
      tick?.();
      return paint;
    },
    scheduled: () => Boolean(nextFrame)
  };
}

test("the browser maps 64 bands to the same bass, vocal and treble ranges at different sample rates", () => {
  for (const rate of [44_100, 48_000, 96_000]) {
    let tone;
    const analyser = {
      get frequencyBinCount() { return this.fftSize / 2; },
      getByteFrequencyData(bins) {
        bins.fill(0);
        if (tone) bins[Math.round(tone * this.fftSize / rate)] = 201;
      }
    };
    const read = spectrumCanvas("bars").viz.browserSpectrum(analyser, rate);
    for (tone of [70, 440, 1000, 4000, 9000, 16000]) {
      const frame = read(4500);
      assert.equal(frame.position_ms, 4500);
      assert.equal(frame.bands.length, 64);
      const strongest = frame.bands.indexOf(Math.max(...frame.bands));
      const target = 64 * Math.log(tone / 20) / Math.log(1000);
      assert.ok(Math.abs(strongest - target) <= 2, `${tone} Hz at ${rate} mapped to ${strongest}`);
      assert.ok(frame.peak > 0.3 && frame.peak < 1);
      assert.equal(frame.peak, frame.bands[strongest]);
    }
    tone = null;
    const silence = read(9000);
    assert.equal(silence.peak, 0);
    assert.ok(silence.bands.every(band => band === 0));
  }
});

test("a single high bin between two previous sampling points can drive the high end", () => {
  const analyser = {
    get frequencyBinCount() { return this.fftSize / 2; },
    getByteFrequencyData(bins) { bins.fill(0); bins[635] = 255; }
  };
  const frame = spectrumCanvas("prism").viz.browserSpectrum(analyser, 48_000)(0);
  assert.equal(frame.bands.slice(0, 46).reduce((a, b) => a + b), 0);
  assert.equal(Math.max(...frame.bands.slice(46)), 1);
});

function settle(canvas, bin, level, frames) {
  let paint;
  for (let i = 0; i < frames; i++) paint = canvas.frame(bin, level);
  return paint;
}

for (const mode of ["silk", "bars", "vinyl", "prism"]) {
  test(`${mode} draws different frequency regions and settles to an empty canvas`, () => {
    const idle = spectrumCanvas(mode);
    assert.deepEqual(idle.frame(0), []);
    assert.equal(idle.scheduled(), false);
    const low = spectrumCanvas(mode);
    const bass = settle(low, 6, 0.8, 8);
    const treble = settle(spectrumCanvas(mode), 61, 0.8, 8);
    assert.ok(bass.length > 0 && treble.length > 0);
    assert.notDeepEqual(bass, treble);
    assert.ok(low.frame(6).length > 0, "the measured sound decays across frames");
    assert.deepEqual(settle(low, undefined, 0, 180), []);
    assert.equal(low.scheduled(), false);
  });
}

test("the prism facet extends farther on a transient than on an equally loud sustained tone", () => {
  const canvas = spectrumCanvas("prism");
  const tip = paint => paint.find(([name]) => name === "lineTo").slice(1);
  const reach = ([x, y]) => Math.hypot(x - 128, y - 48);
  const attack = reach(tip(settle(canvas, 45, 0.65, 7)));
  const sustained = reach(tip(settle(canvas, 45, 0.65, 180)));
  assert.ok(attack > sustained * 1.12);
});

test("the dock draws sustained v2 energy higher than an isolated peak in the same bin range", () => {
  const heights = [];
  const ctx = {
    clearRect() {},
    setTransform() {},
    fillRect(x, y, w, h) { heights.push(h); }
  };
  const canvas = { getContext: () => ctx };
  const waveform = {
    querySelector: (selector) => selector === ".wf-canvas" ? canvas : new Element(),
    getBoundingClientRect: () => ({ width: 72, height: 40 }),
    classList: { toggle() {} }
  };
  const window = { RYTM: {}, devicePixelRatio: 1 };
  const elements = new Map([["dockWaveform", waveform], ["dockScrubFill", new Element()]]);
  const document = { getElementById: id => elements.get(id), querySelector: () => null, documentElement: {} };
  const source = readUi("js/app.js").replace('document.addEventListener("DOMContentLoaded", boot);',
    'window.testPlayer = { state, drawDockWaveformCanvas, normalizeWaveformMap };');
  vm.runInNewContext(source, { window, document, performance: { now: () => 1000 },
    getComputedStyle: () => ({ getPropertyValue: () => "" }) }, { filename: "app.js" });
  const { state, drawDockWaveformCanvas, normalizeWaveformMap } = window.testPlayer;
  state.lastTrackId = state.currentWaveformTrackId = "track";
  const peaks = Array(96).fill(0);
  peaks[0] = 255;
  peaks.fill(255, 4, 8);
  for (const version of [2, 1]) {
    heights.length = 0;
    state.currentWaveform = normalizeWaveformMap({ version, peaks, is_complete: true });
    drawDockWaveformCanvas(0);
    assert.ok(heights[0] > 0);
    if (version === 2) assert.equal(heights[3], heights[0] * 2);
    else assert.equal(heights[3], heights[0]);
  }
});

function musicAudio({ filters = true, hidden = false, visualizer = true } = {}) {
  const param = (value = 0) => ({
    value, targets: [],
    setTargetAtTime(v, at, tc) { this.targets.push([v, at, tc]); this.value = v; }
  });
  const node = fields => ({
    ...fields, edges: [],
    connect(to) { this.edges.push(to); return to; },
    disconnect(to) { this.edges = this.edges.filter(n => to && n !== to); }
  });
  const contexts = [];
  class AudioContext {
    constructor() {
      this.sampleRate = 48000;
      this.currentTime = 0.5;
      this.destination = node();
      this.source = node();
      this.analyser = node();
      this.filters = [];
      contexts.push(this);
    }
    createAnalyser() { return this.analyser; }
    createMediaElementSource(audio) { this.source.audio = audio; return this.source; }
    createGain() { return node({ gain: param(1) }); }
    createBiquadFilter() {
      if (!filters) throw new Error("Biquad unavailable");
      const f = node({
        frequency: param(), gain: param(), Q: param(),
        getFrequencyResponse(hz, magnitude) {
          magnitude.fill(1);
          for (let i = 0; i < hz.length; i++) {
            if (hz[i] > 1350 && hz[i] < 1460) magnitude[i] = 10 ** (this.gain.value / 20);
          }
        }
      });
      this.filters.push(f);
      return f;
    }
  }
  const window = { RYTM: {}, AudioContext };
  if (visualizer) window.RYTM.visualizer = { browserSpectrum: () => () => ({}) };
  const document = { hidden, activeElement: null, getElementById: () => null, querySelector: () => null };
  const scheduled = new Map();
  let timerId = 0;
  const sandbox = {
    window, document, HTMLElement: Element, requestAnimationFrame: () => 1,
    setTimeout(fn) { scheduled.set(++timerId, fn); return timerId; },
    clearTimeout(id) { scheduled.delete(id); }
  };
  vm.runInNewContext(readUi("js/eq-studio.js"), sandbox);
  const app = readUi("js/app.js").replace('document.addEventListener("DOMContentLoaded", boot);',
    'window.audioTest = { state, ensureFallbackAnalyser, fallbackAnalyser, playBrowserAudio };');
  vm.runInNewContext(app, sandbox);
  const { state, ensureFallbackAnalyser, fallbackAnalyser } = window.audioTest;
  state.axis = "music";
  state.snapshot = { audio_engine: "browser-html5" };
  const audio = {};
  return { eq: window.RYTM.eqStudio, contexts, state, fallbackAnalyser, audio,
    play: window.audioTest.playBrowserAudio,
    settle() { for (const fn of scheduled.values()) fn(); scheduled.clear(); },
    start() { ensureFallbackAnalyser(audio); } };
}

function outputChain(ctx) {
  const path = [];
  for (let n = ctx.analyser; n !== ctx.destination; n = n.edges[0]) {
    assert.ok(path.length < 16);
    assert.equal(n.edges.length, 1, "the analyser must never feed both wet and dry paths");
    if (n !== ctx.analyser) path.push(n);
  }
  return path;
}

test("the browser music output follows EQ snapshots, live edits and bypass without reconnecting", () => {
  const { eq, contexts, audio, start } = musicAudio();
  eq.setEq({ ...eq.eq, bands_db: [0,0,0,0,0,6,3,0,0,0], bass_boost: 2 }, false);
  start();
  start();
  assert.equal(contexts.length, 1);
  const ctx = contexts[0];
  assert.equal(ctx.source.audio, audio);
  assert.deepEqual(ctx.source.edges, [ctx.analyser]);
  const [preamp, ...bands] = outputChain(ctx);
  assert.equal(bands.length, 11);
  assert.deepEqual(bands.map(b => b.frequency.value), [32,64,125,250,500,1000,2000,4000,8000,16000,80]);
  assert.ok(bands.slice(0, 10).every(b => b.type === "peaking" && b.Q.value === 1.1));
  assert.equal(bands[10].type, "lowshelf");
  assert.deepEqual(bands.map(b => b.gain.value), [0,0,0,0,0,6,3,0,0,0,2]);
  assert.ok(Math.abs(preamp.gain.value - 10 ** (-11 / 20)) < 0.001, "uses the combined response between band centers");
  eq.setEq({ ...eq.eq, auto_headroom: false }, false);
  assert.equal(preamp.gain.value, 1);
  eq.eq.bands_db[5] = -7;
  eq.emitUpdate();
  assert.equal(bands[5].gain.value, -7);
  assert.ok(bands[5].gain.targets.at(-1)[2] > 0, "live changes are smoothed");
  const count = bands[5].gain.targets.length;
  eq.setEq({ ...eq.eq }, false);
  assert.equal(bands[5].gain.targets.length, count);
  for (const bypass of [{ pure_direct: true }, { pure_direct: false, enabled: false }]) {
    eq.setEq({ ...eq.eq, ...bypass }, false);
    assert.ok(bands.every(b => b.gain.value === 0));
    assert.equal(preamp.gain.value, 1);
  }
  eq.setEq({ ...eq.eq, enabled: true }, false);
  assert.equal(bands[5].gain.value, -7);
  assert.equal(bands[10].gain.value, 2);
});

test("a background song still gets EQ without scheduling visuals, even if spectrum support is missing", () => {
  for (const options of [{ hidden: true }, { visualizer: false }]) {
    const { eq, contexts, start, fallbackAnalyser } = musicAudio(options);
    start();
    eq.setEq({ ...eq.eq, bass_boost: 6 }, false);
    assert.equal(contexts.length, 1);
    assert.equal(outputChain(contexts[0]).at(-1).gain.value, 6);
    assert.equal(fallbackAnalyser.rafId, null);
  }
});

test("the browser graph ignores native audio and cinema, and plays dry if biquads fail", () => {
  const { state, eq, contexts, start } = musicAudio({ filters: false });
  eq.setEq({ ...eq.eq, bass_boost: 4 }, false);
  state.snapshot.audio_engine = "rust-cpal";
  start();
  state.snapshot.audio_engine = "browser-html5";
  state.axis = "youtube";
  start();
  assert.equal(contexts.length, 0);
  state.axis = "music";
  start();
  assert.equal(contexts.length, 1);
  assert.deepEqual(outputChain(contexts[0]), []);
});

test("Flat and Pure Direct skip the entire filter bank and releasing a bypass keeps a new edit", () => {
  const { eq, contexts, start, settle } = musicAudio();
  start();
  const ctx = contexts[0];
  assert.equal(ctx.filters.length, 0);
  assert.deepEqual(ctx.analyser.edges, [ctx.destination]);
  eq.setEq({ ...eq.eq, bass_boost: 4, pure_direct: true }, false);
  assert.deepEqual(ctx.analyser.edges, [ctx.destination]);
  eq.setEq({ ...eq.eq, pure_direct: false }, false);
  const active = outputChain(ctx);
  assert.equal(active.at(-1).gain.value, 4);
  eq.setEq({ ...eq.eq, enabled: false }, false);
  eq.setEq({ ...eq.eq, enabled: true, bass_boost: 3 }, false);
  settle();
  assert.deepEqual(outputChain(ctx), active);
  assert.equal(active.at(-1).gain.value, 3);
  eq.setEq({ ...eq.eq, pure_direct: true }, false);
  settle();
  assert.deepEqual(ctx.analyser.edges, [ctx.destination]);
  assert.deepEqual(active.at(-1).edges, []);
  eq.setEq({ ...eq.eq, pure_direct: false }, false);
  assert.equal(outputChain(ctx).at(-1).gain.value, 3);
});

test("the browser analyzer compensates for the player volume while preserving the source dynamics", () => {
  let sourceDb = -30;
  let volume = 1;
  const analyser = {
    get frequencyBinCount() { return this.fftSize / 2; },
    getByteFrequencyData(bins) {
      bins.fill(0);
      const db = sourceDb + 20 * Math.log10(volume);
      bins[42] = Math.max(0, Math.min(255, Math.round(255 * (db - this.minDecibels) / (this.maxDecibels - this.minDecibels))));
    }
  };
  const read = spectrumCanvas("bars").viz.browserSpectrum(analyser, 48000);
  const reference = read(0, volume).peak;
  volume = 0.04;
  assert.ok(Math.abs(reference - read(0, volume).peak) < 0.01);
  sourceDb -= 24;
  assert.ok(read(0, volume).peak < reference * 0.5);
  volume = 0;
  assert.equal(read(0, volume).peak, 0);
});

for (const mode of ["silk", "bars", "prism"]) {
  test(mode + " mode keeps midrange energy visible outside the stage cover", () => {
    const cover = { left: 130, top: 155, width: 240, height: 240 };
    const frame = settle(spectrumCanvas(mode, cover), 35, 0.43, 15);
    const visibleMarks = paint => paint.filter(([op, x, y, w, h]) => {
      if (y < 130 || y > 390) return false;
      if (op === "fillRect") return (x + w < 120 || x > 360) && Math.max(w, h) > 6;
      if (mode === "silk" && op !== "quadraticCurveTo") return false;
      return (op === "lineTo" || op === "quadraticCurveTo") && Math.abs(y - 270) < 35 && (x < 102 || x > 378);
    });
    const visible = visibleMarks(frame);
    assert.ok(visible.some(([, x]) => x < 120));
    assert.ok(visible.some(([, x]) => x > 360));
    const low = settle(spectrumCanvas(mode, cover), 5, 0.43, 15);
    assert.notDeepEqual(visible, visibleMarks(low));
  });
}

test("the first browser play call already routes music through the saved EQ", async () => {
  const { eq, contexts, audio, play } = musicAudio();
  eq.setEq({ ...eq.eq, bands_db: [0,0,0,0,0,4,0,0,0,0] }, false);
  audio.paused = true;
  let gain;
  audio.play = () => {
    gain = contexts[0] && outputChain(contexts[0])[6]?.gain?.value;
    audio.paused = false;
    return Promise.resolve();
  };
  play({ audio, intended: true });
  assert.equal(gain, 4);
});

test("slow EQ saves cannot re-enable processing after a newer bypass or erase a pending slider move", async () => {
  const { eq, start, settle, contexts } = musicAudio();
  start();
  const calls = [];
  eq.onChange = value => new Promise(resolve => { calls.push({ value, resolve }); });
  const original = { ...eq.eq };
  eq.eq.bass_boost = 5;
  eq.emitUpdate(true);
  eq.eq.pure_direct = true;
  eq.emitUpdate(true);
  eq.setEq(calls[0].value, false);
  assert.equal(eq.eq.pure_direct, true);
  assert.equal(calls.length, 1);
  calls[0].resolve(calls[0].value);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(calls.length, 2);
  assert.equal(calls[1].value.pure_direct, true);
  eq.eq.bass_boost = 6;
  eq.emitUpdate();
  eq.eq.bass_boost = 7;
  eq.emitUpdate();
  calls[1].resolve(calls[1].value);
  await new Promise(resolve => setImmediate(resolve));
  eq.setEq(original, false);
  assert.equal(eq.eq.bass_boost, 7);
  assert.equal(calls.length, 2);
  settle();
  assert.equal(calls.length, 3);
  assert.equal(calls[2].value.bass_boost, 7);
  assert.equal(calls[2].value.pure_direct, true);
  assert.equal(outputChain(contexts[0]).length, 0);
  calls[2].resolve(calls[2].value);
  await new Promise(resolve => setImmediate(resolve));
  eq.setEq({ ...original, bass_boost: 3 }, false);
  assert.equal(eq.eq.pure_direct, false);
  assert.equal(eq.eq.bass_boost, 3);
});

test("clicking an EQ band moves keyboard focus and a cancelled drag never applies the cancel coordinates", () => {
  const window = Object.assign(new EventTarget(), { RYTM: {} });
  const document = { activeElement: { id: "eqBassSlider" } };
  vm.runInNewContext(readUi("js/eq-studio.js"), { window, document });
  const eq = window.RYTM.eqStudio;
  const band = Object.assign(new EventTarget(), {
    dataset: { band: "5" },
    focus() { document.activeElement = band; }
  });
  const svg = {
    getBoundingClientRect: () => ({ top: 0, height: 240 }),
    querySelector: name => name === "#eqCurvePath" && svg.innerHTML ? { setAttribute() {} } : null,
    querySelectorAll: name => name === "[data-band]" ? [band] : []
  };
  eq.container = { querySelector: name => name === "#eqSvg" ? svg : { children: [] }, querySelectorAll: () => [] };
  eq.drawCurve();
  const down = (target, type, data = {}) =>
    target.dispatchEvent(Object.assign(new Event(type), { pointerId: 3, button: 0, clientY: 120, ...data }));
  down(band, "pointerdown");
  down(window, "pointerup");
  assert.equal(document.activeElement === band, true);
  down(document.activeElement, "keydown", { key: "ArrowUp" });
  assert.equal(eq.eq.bands_db[5], 0.5);
  assert.equal(eq.eq.bass_boost, 0);
  down(band, "pointerdown");
  down(window, "pointermove", { clientY: 71 });
  assert.equal(eq.eq.bands_db[5], 6);
  down(window, "pointerup", { pointerId: 4, clientY: 4 });
  assert.equal(eq.eq.bands_db[5], 6);
  assert.equal(eq.isDraggingBand, true);
  down(window, "pointercancel", { clientY: 0 });
  assert.equal(eq.eq.bands_db[5], 6);
  assert.equal(eq.isDraggingBand, false);
  down(band, "pointerdown");
  window.dispatchEvent(new Event("blur"));
  assert.equal(eq.isDraggingBand, false);
  down(window, "pointermove", { clientY: 200 });
  assert.equal(eq.eq.bands_db[5], 6);
});
