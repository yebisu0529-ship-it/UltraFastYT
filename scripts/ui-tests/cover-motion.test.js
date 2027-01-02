"use strict";

// Run: node --test scripts/ui-tests/cover-motion.test.js
// The Stage cover stays still. The sound shows as a halo of particles around it, made by
// ui/js/cover-halo.js and painted through ui/js/visualizer.js. The halo is read back from the
// canvas calls it makes, and every setting that has to silence it is compared with a run that
// has no halo at all, frame by frame.

const test = require("node:test");
const assert = require("node:assert/strict");
const vm = require("node:vm");
const { readUi } = require("./harness.js");

// ---------------------------------------------------------------------------
// CSS: what the stylesheet lets the sound touch
// ---------------------------------------------------------------------------

function cssRules(source) {
  const text = source.replace(/\/\*[\s\S]*?\*\//g, "");
  const rules = [];
  const open = [];
  let start = 0;
  for (let i = 0; i < text.length; i += 1) {
    const ch = text[i];
    if (ch === '"' || ch === "'") {
      for (i += 1; i < text.length && text[i] !== ch; i += 1) if (text[i] === "\\") i += 1;
    } else if (ch === "{") {
      open.push({ prelude: text.slice(start, i).trim(), bodyStart: i + 1 });
      start = i + 1;
    } else if (ch === "}") {
      const block = open.pop();
      if (block && !block.prelude.startsWith("@")) {
        rules.push({
          selectors: block.prelude.split(",").map((s) => s.trim().replace(/\s+/g, " ")),
          body: text.slice(block.bodyStart, i),
          context: open.map((o) => o.prelude).join(" ")
        });
      }
      start = i + 1;
    } else if (ch === ";" && open.length === 0) {
      start = i + 1;
    }
  }
  return rules;
}

function declarations(body) {
  return [...body.matchAll(/(?:^|;)\s*([a-z-]+)\s*:\s*([^;]+)/gi)].map((m) => [m[1].toLowerCase(), m[2].trim()]);
}

function evalCss(expression, vars) {
  const js = expression
    .replace(/var\(\s*(--[\w-]+)\s*(?:,\s*([^)]*))?\)/g, (_, name, fallback) => (name in vars ? vars[name] : (fallback ?? "0")))
    .replace(/calc\(/g, "(");
  assert.match(js, /^[\d\s.+\-*/(),a-z]*$/, `only plain math is evaluated: ${js}`);
  return new Function("clamp", `return (${js});`)((lo, v, hi) => Math.min(Math.max(v, lo), hi));
}

const stylesheet = () => cssRules(readUi("styles/kodama.css"));
const SOUND_VAR = /--(?:viz|rytm)-/;

test("the Stage cover and the boxes around it never read the sound", () => {
  const rules = stylesheet();
  const frame = /\.stage-cover-wrap\b|\.stage-cover\b|#stageCoverImg|\.stage-hero-center\b|\.stage-left-foreground\b|\.stage-backdrop\b/;
  const found = rules.filter((rule) => rule.selectors.some((selector) => frame.test(selector)));
  assert.ok(found.length >= 5, "the cover rules were found");
  for (const rule of found) {
    assert.doesNotMatch(rule.body, SOUND_VAR, `${rule.selectors.join(", ")} must not follow the sound`);
  }
  const orb = rules.find((rule) => rule.selectors.includes(".play-orb"));
  assert.match(orb.body, SOUND_VAR, "the check can see a rule that does follow the sound");
});

test("the cover is a circle in the vinyl mode, the outline the halo follows there", () => {
  const rule = stylesheet().find((r) => r.selectors.includes('.stage-left[data-viz-mode="vinyl"] .stage-cover-wrap'));
  assert.match(rule.body, /border-radius:\s*50%/);
});

test("a small thumbnail stays still and only fades a faint light in", () => {
  const thumb = /\.dock-art\b|\.dock-art-wrap\b|\.mini-art-btn\b|#dockArt\b|#miniArt\b/;
  const driven = stylesheet().filter((r) => r.selectors.some((s) => thumb.test(s)) && SOUND_VAR.test(r.body));
  assert.ok(driven.length > 0, "the thumbnail light exists");
  for (const rule of driven) {
    assert.ok(rule.selectors.every((s) => /::(?:before|after)$/.test(s)), `${rule.selectors.join(", ")} lights a pseudo element, not the picture`);
    for (const [prop, value] of declarations(rule.body)) {
      if (SOUND_VAR.test(value)) assert.equal(prop, "opacity", `${prop} must not follow the sound`);
    }
  }
});

test("the thumbnail light follows the Waveform FX setting and Reduce Motion", () => {
  const rules = stylesheet();
  const glow = rules.find((r) => r.selectors.includes(".dock-art-wrap::after"));
  const opacity = declarations(glow.body).find(([prop]) => prop === "opacity")[1];
  const scaleOf = (rule) => Number(/--rytm-fx-scale:\s*([\d.]+)/.exec(rule.body)[1]);
  const setting = (mode) => scaleOf(rules.find((r) => !r.context && r.selectors.includes(`[data-waveform-fx="${mode}"]`) && /--rytm-fx-scale/.test(r.body)));
  const reduced = scaleOf(rules.find((r) => /prefers-reduced-motion/.test(r.context) && r.selectors.includes('[data-waveform-fx="dynamic"]')));
  const light = (scale, energy = 0.8) => evalCss(opacity, { "--rytm-energy": energy, "--rytm-fx-scale": scale });
  assert.ok(light(setting("dynamic")) > light(setting("subtle")), "subtle is fainter than dynamic");
  assert.ok(light(setting("subtle")) > 0, "subtle still shows a light");
  assert.equal(light(setting("off")), 0, "off shows no light");
  assert.equal(light(reduced), 0, "Reduce Motion shows no light");
  assert.equal(light(1, 0), 0, "silence shows no light");
});

// ---------------------------------------------------------------------------
// The halo on its own: no DOM, a recording canvas
// ---------------------------------------------------------------------------

function loadHalo() {
  const sandbox = vm.createContext({});
  vm.runInContext("globalThis.window = globalThis;", sandbox);
  vm.runInContext(readUi("js/cover-halo.js"), sandbox, { filename: "js/cover-halo.js" });
  return sandbox.RYTM.coverHalo;
}

function seeded(seed) {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 4294967296;
  };
}

function recorder() {
  const dots = [];
  const state = { fillStyle: "", globalAlpha: 1, globalCompositeOperation: "source-over" };
  const stack = [];
  let arc = null;
  let calls = 0;
  const ctx = {
    save() { calls += 1; stack.push({ ...state }); },
    restore() { calls += 1; Object.assign(state, stack.pop()); },
    beginPath() { calls += 1; arc = null; },
    arc(x, y, r) { calls += 1; arc = { x, y, r }; },
    fill() { calls += 1; dots.push({ ...arc, alpha: state.globalAlpha, color: state.fillStyle, blend: state.globalCompositeOperation }); }
  };
  for (const key of Object.keys(state)) {
    Object.defineProperty(ctx, key, { get: () => state[key], set: (v) => { calls += 1; state[key] = v; } });
  }
  return { ctx, dots, state, calls: () => calls, depth: () => stack.length };
}

const COVER = { x: 114, y: 220, w: 252, h: 252, r: 6, room: 114 };
const COLORS = ["rgb(244,190,112)", "rgb(112,226,190)", "rgb(243,245,249)"];
const LOUD = { live: true, fx: "dynamic", bass: 0.9, mid: 0.5, treble: 0.25, peak: 0.95, onBeat: false };
const FPS = 60;

// The farthest a particle centre can be from the cover edge: its start gap, its reach (a beat and a bright light
// fly a little farther than the trickle), the upward drift above the cover, and slack for the sideways flutter.
const farthestAllowed = (tuning, reach) => tuning.startGapPx[1] + reach * Math.max(tuning.beatReach, tuning.lightReach) + tuning.risePx + 2;

const every = (period, seconds) => new Set(Array.from({ length: Math.floor((seconds * FPS) / period) }, (_, k) => k * period));

// Signed distance from a point to the rounded rectangle, positive outside it.
function outside(shape, px, py) {
  const qx = Math.abs(px - (shape.x + shape.w / 2)) - (shape.w / 2 - shape.r);
  const qy = Math.abs(py - (shape.y + shape.h / 2)) - (shape.h / 2 - shape.r);
  return Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - shape.r;
}

function simulate(api, { seconds, feel = {}, shape = COVER, seed = 1, beats = new Set() }, onFrame = () => {}) {
  const halo = new api.CoverHalo({ rand: seeded(seed) });
  const frames = Math.round(seconds * FPS);
  for (let f = 0; f < frames; f += 1) {
    const input = { ...LOUD, ...(typeof feel === "function" ? feel(f / FPS) : feel), onBeat: beats.has(f) };
    halo.update(1 / FPS, input, shape);
    onFrame(halo, f / FPS, f);
  }
  return halo;
}

function paint(halo) {
  const rec = recorder();
  halo.draw(rec.ctx, COLORS);
  return rec;
}

test("outlinePoint walks the cover outline with outward normals", () => {
  const { outlinePoint } = loadHalo();
  for (const shape of [COVER, { ...COVER, r: 126 }]) {
    const out = { x: 0, y: 0, nx: 0, ny: 0 };
    for (let k = 0; k < 400; k += 1) {
      outlinePoint(shape, k / 400, out);
      assert.ok(Math.abs(outside(shape, out.x, out.y)) < 1e-6, `point ${k} lies on the outline`);
      assert.ok(outside(shape, out.x + out.nx, out.y + out.ny) > 0.9, `normal ${k} points out`);
      assert.ok(Math.abs(Math.hypot(out.nx, out.ny) - 1) < 1e-9, `normal ${k} has length one`);
    }
  }
});

test("particles never reach the cover, square or circle", () => {
  const api = loadHalo();
  for (const shape of [COVER, { ...COVER, r: 126 }]) {
    let nearest = Infinity;
    let drawn = 0;
    simulate(api, { seconds: 12, shape, beats: every(30, 12) }, (halo) => {
      for (const dot of paint(halo).dots) {
        drawn += 1;
        nearest = Math.min(nearest, outside(shape, dot.x, dot.y));
      }
    });
    assert.ok(drawn > 500, "the halo was drawn");
    assert.ok(nearest >= 1, `the nearest particle centre is ${nearest.toFixed(2)}px from the cover`);
  }
});

test("a harder bass throws the particles farther out", () => {
  const api = loadHalo();
  const farthest = (bass) => {
    let far = 0;
    simulate(api, { seconds: 10, feel: { bass }, beats: every(30, 10) }, (halo) => {
      for (const dot of paint(halo).dots) far = Math.max(far, outside(COVER, dot.x, dot.y));
    });
    return far;
  };
  const soft = farthest(0.15);
  const hard = farthest(0.95);
  const { reachPx } = api.TUNING;
  assert.ok(soft <= farthestAllowed(api.TUNING, reachPx[0]), `soft bass stays near the cover (${soft.toFixed(1)}px)`);
  assert.ok(hard > soft + 25, `hard bass reaches farther (${hard.toFixed(1)}px against ${soft.toFixed(1)}px)`);
  assert.ok(hard <= farthestAllowed(api.TUNING, reachPx[1]), `reach stays inside the tuned limit (${hard.toFixed(1)}px)`);
});

test("the reach is held inside the room beside the cover", () => {
  const api = loadHalo();
  const shape = { ...COVER, room: 40 };
  let side = 0;
  simulate(api, { seconds: 10, shape, beats: every(30, 10) }, (halo) => {
    for (const dot of paint(halo).dots) side = Math.max(side, dot.x - (shape.x + shape.w), shape.x - dot.x);
  });
  assert.ok(side > 15, "the particles still fly");
  assert.ok(side <= shape.room - api.TUNING.edgeMarginPx + 2, `particles stop ${side.toFixed(1)}px beside the cover, short of the panel edge`);
});

test("a beat lights the halo up", () => {
  const api = loadHalo();
  const brightness = (beats) => {
    let total = 0;
    simulate(api, { seconds: 3.05, beats }, (halo, _t, f) => {
      if (f === 182) total = paint(halo).dots.reduce((sum, dot) => sum + dot.alpha, 0);
    });
    return total;
  };
  const steady = brightness(new Set());
  const beat = brightness(new Set([180]));
  assert.ok(steady > 0, "the halo is showing without a beat");
  assert.ok(beat > steady * 1.15, `brightness after a beat ${beat.toFixed(2)} against ${steady.toFixed(2)}`);
});

test("bright lights stay very few and the glints stay bounded", () => {
  const api = loadHalo();
  const peak = (fx) => {
    const most = { motes: 0, lights: 0 };
    simulate(api, { seconds: 30, feel: { fx }, beats: every(15, 30) }, (halo) => {
      const { motes, lights } = halo.stats();
      most.motes = Math.max(most.motes, motes);
      most.lights = Math.max(most.lights, lights);
    });
    return most;
  };
  const dynamic = peak("dynamic");
  const subtle = peak("subtle");
  assert.ok(dynamic.lights >= 1, "bright lights appear on beats");
  assert.ok(dynamic.lights <= 4, `very few bright lights at once, saw ${dynamic.lights}`);
  assert.ok(subtle.lights <= dynamic.lights, "subtle never shows more lights than dynamic");
  assert.ok(dynamic.lights <= api.TUNING.fx.dynamic.lights && subtle.lights <= api.TUNING.fx.subtle.lights, "each setting keeps to its own cap");
  assert.ok(dynamic.motes <= api.TUNING.maxMotes, `at most ${api.TUNING.maxMotes} glints, saw ${dynamic.motes}`);
});

test("the subtle setting is calmer than dynamic", () => {
  const api = loadHalo();
  const measure = (fx) => {
    let alive = 0;
    let frames = 0;
    let far = 0;
    simulate(api, { seconds: 12, feel: { fx }, beats: every(30, 12) }, (halo, t) => {
      if (t < 3) return;
      alive += halo.alive;
      frames += 1;
      for (const dot of paint(halo).dots) far = Math.max(far, outside(COVER, dot.x, dot.y));
    });
    return { alive: alive / frames, far };
  };
  const dynamic = measure("dynamic");
  const subtle = measure("subtle");
  assert.ok(subtle.alive < dynamic.alive * 0.6, `subtle shows ${subtle.alive.toFixed(1)} particles against ${dynamic.alive.toFixed(1)}`);
  assert.ok(subtle.far < dynamic.far * 0.85, `subtle reaches ${subtle.far.toFixed(1)}px against ${dynamic.far.toFixed(1)}px`);
});

test("silence at the speakers spawns nothing", () => {
  const api = loadHalo();
  const halo = simulate(api, { seconds: 3, feel: { peak: 0, mid: 0, treble: 0, bass: 0 } });
  assert.equal(halo.alive, 0);
});

test("the halo fades away when the sound stops and then does no canvas work", () => {
  const api = loadHalo();
  const halo = simulate(api, { seconds: 4, beats: every(30, 4) });
  assert.ok(halo.alive > 0, "the halo was showing");
  for (let f = 0; f < 1.5 * FPS; f += 1) halo.update(1 / FPS, { ...LOUD, live: false }, COVER);
  assert.equal(halo.alive, 0, "everything has faded within a second and a half");
  assert.equal(paint(halo).calls(), 0, "an empty halo leaves the canvas alone");
  assert.equal(paint(new api.CoverHalo()).calls(), 0, "so does a new one");
});

test("painting is additive light and leaves the canvas state as it found it", () => {
  const api = loadHalo();
  const halo = simulate(api, { seconds: 4, beats: every(30, 4) });
  const rec = paint(halo);
  assert.ok(rec.dots.length > 0);
  assert.ok(rec.dots.every((dot) => dot.blend === "lighter"), "particles add light");
  assert.equal(rec.depth(), 0, "save and restore are balanced");
  assert.equal(rec.state.globalCompositeOperation, "source-over");
  assert.equal(rec.state.globalAlpha, 1);
});

test("most particles are fine points and nothing is a big blob", () => {
  const api = loadHalo();
  const radii = [];
  simulate(api, { seconds: 10, beats: every(30, 10) }, (halo) => {
    for (const dot of paint(halo).dots) radii.push(dot.r);
  });
  assert.ok(radii.length > 500);
  assert.ok(radii.filter((r) => r <= 2.2).length / radii.length > 0.7, "most particles are fine glints of two pixels or less");
  assert.ok(Math.max(...radii) <= 20, "even a bright light's glow stays small beside the cover");
});

test("the halo is painted in the theme colors it is given", () => {
  const api = loadHalo();
  const used = new Set();
  simulate(api, { seconds: 10, beats: every(30, 10) }, (halo) => {
    for (const dot of paint(halo).dots) used.add(dot.color);
  });
  assert.deepEqual([...used].sort(), [...COLORS].sort());
});

test("the tuning table is live: editing a number changes a halo that is already running", () => {
  const api = loadHalo();
  const halo = new api.CoverHalo({ rand: seeded(1) });
  let far = 0;
  for (let f = 0; f < 10 * FPS; f += 1) {
    if (f === 2 * FPS) api.TUNING.reachPx[1] = 24;
    halo.update(1 / FPS, { ...LOUD, bass: 0.95, onBeat: f % 30 === 0 }, COVER);
    if (f >= 7 * FPS) for (const dot of paint(halo).dots) far = Math.max(far, outside(COVER, dot.x, dot.y));
  }
  assert.ok(far > 5 && far <= farthestAllowed(api.TUNING, 24), `reach follows the edited limit (${far.toFixed(1)}px)`);
});

// ---------------------------------------------------------------------------
// The halo inside the visualizer: settings, modes and the existing effects
// ---------------------------------------------------------------------------

function recordingContext(sink) {
  const state = {};
  const plain = (value) => (value !== null && (typeof value === "object" || typeof value === "function") ? "[object]" : value);
  return new Proxy({}, {
    get(_, prop) {
      if (prop in state) return state[prop];
      return (...args) => {
        sink().push([prop, ...args.map(plain)]);
        if (prop === "createRadialGradient" || prop === "createLinearGradient") {
          return { addColorStop: (...stop) => sink().push(["addColorStop", ...stop]) };
        }
        return undefined;
      };
    },
    set(_, prop, value) {
      state[prop] = value;
      sink().push([`set:${prop}`, plain(value)]);
      return true;
    }
  });
}

const KICK_EVERY = 30;

function bandLevels(low, mid, high) {
  return Array.from({ length: 64 }, (_, i) => {
    const hz = 20 * 1000 ** ((i + 0.5) / 64);
    return hz < 175 ? low : hz < 2850 ? mid : high;
  });
}

function loudSpectrum(frame) {
  const kick = frame % KICK_EVERY < 8;
  const bass = kick ? 0.9 : 0.25;
  return { bands: bandLevels(bass, 0.45, 0.2), peak: kick ? 0.95 : 0.6 };
}

function softSpectrum() {
  return { bands: bandLevels(0.2, 0.5, 0.3), peak: 0.6 };
}

// Plays the visualizer on a fake Stage for a number of frames and returns the canvas calls of each frame.
function playStage({
  halo = true, fx = "dynamic", fxSource = "attr", reduced = false, mode = "silk", cover = true, coverSize = 252,
  seconds = 6, spectrum = loudSpectrum, silenceFrame = Infinity, onFrame = () => {}, breakHalo = null, otherCanvas = false
} = {}) {
  const env = { fx, reduced };
  const clock = { now: 1000 };
  const queue = [];
  let ops = [];
  const stageBox = { left: 0, top: 0, width: 480, height: 700, right: 480, bottom: 700 };
  const coverBox = { left: 114, top: 220, width: coverSize, height: coverSize, right: 114 + coverSize, bottom: 220 + coverSize };
  const coverEl = { isConnected: true, getBoundingClientRect: () => coverBox };
  const stageLeft = {
    isConnected: true,
    dataset: {},
    style: { setProperty() {} },
    querySelector: (selector) => (selector === ".stage-cover-wrap" ? coverEl : null)
  };
  const context = recordingContext(() => ops);
  const canvas = {
    isConnected: true,
    width: 0,
    height: 0,
    getBoundingClientRect: () => stageBox,
    getContext: () => context,
    closest: (selector) => (cover && selector === ".stage-left" ? stageLeft : null)
  };
  const document = {
    hidden: false,
    documentElement: {},
    body: {
      appendChild() {},
      getAttribute: (name) => (fxSource === "attr" && name === "data-waveform-fx" ? env.fx : null)
    },
    createElement: () => ({ style: {}, remove() {} }),
    querySelector: (selector) => (selector === "#view-stage .stage-left" ? stageLeft : null),
    addEventListener() {}
  };
  const sandbox = {
    document,
    performance: { now: () => clock.now },
    requestAnimationFrame: (fn) => queue.push(fn),
    cancelAnimationFrame() {},
    ResizeObserver: class { observe() {} unobserve() {} },
    MutationObserver: class { observe() {} },
    matchMedia: () => ({ matches: env.reduced }),
    getComputedStyle: () => ({ color: "rgb(232, 182, 108)" }),
    devicePixelRatio: 1,
    console
  };
  Object.defineProperty(sandbox, "__rytmWaveformState", { get: () => (fxSource === "state" ? { fxMode: env.fx, ...env.wave } : undefined) });
  sandbox.window = sandbox;
  vm.createContext(sandbox);
  vm.runInContext("(() => { let s = 123456789; Math.random = () => { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; }; })();", sandbox);
  if (halo) vm.runInContext(readUi("js/cover-halo.js"), sandbox, { filename: "js/cover-halo.js" });
  vm.runInContext(readUi("js/visualizer.js"), sandbox, { filename: "js/visualizer.js" });
  if (breakHalo) {
    sandbox.RYTM.coverHalo.CoverHalo.prototype[breakHalo] = () => { throw new Error("broken halo"); };
  }

  const visualizer = sandbox.RYTM.visualizer;
  if (mode !== "silk") visualizer.setMode(mode);
  visualizer.register("stage", canvas);
  if (otherCanvas) {
    // A canvas with its own mode keeps the loop running even when the global mode is off.
    const homeBox = { left: 0, top: 0, width: 360, height: 200, right: 360, bottom: 200 };
    visualizer.register("home", { isConnected: true, width: 0, height: 0, getBoundingClientRect: () => homeBox, getContext: () => context, closest: () => null }, { modeOverride: "silk" });
  }

  const frames = [];
  const total = Math.round(seconds * FPS);
  for (let f = 0; f < total; f += 1) {
    onFrame(f, env, visualizer);
    clock.now += 1000 / FPS;
    ops = [];
    if (f < silenceFrame) visualizer.pushSpectrum(spectrum(f));
    const tick = queue.shift();
    if (tick) tick();
    frames.push(ops);
  }
  return frames;
}

function assertSameFrames(actual, expected, label) {
  assert.equal(actual.length, expected.length, `${label}: same number of frames`);
  for (let i = 0; i < actual.length; i += 1) {
    if (JSON.stringify(actual[i]) !== JSON.stringify(expected[i])) assert.fail(`${label}: frame ${i} differs from a run without the halo`);
  }
}

// The halo paints last, just before the frame's closing restore. Everything before it has to be
// what a run without the halo drew, and what is left over is read back as particles.
function haloDots(frame, plain, index) {
  assert.ok(frame.length >= plain.length, `frame ${index}: nothing the existing effects draw was lost`);
  assert.equal(JSON.stringify(frame.slice(0, Math.max(plain.length - 1, 0))), JSON.stringify(plain.slice(0, -1)), `frame ${index}: the existing effects are drawn unchanged`);
  assert.equal(JSON.stringify(frame.at(-1)), JSON.stringify(plain.at(-1)), `frame ${index}: the frame still closes the same way`);
  const dots = [];
  let alpha = 1;
  let color = "";
  let at = null;
  for (const [name, ...args] of frame.slice(Math.max(plain.length - 1, 0), plain.length ? -1 : 0)) {
    if (name === "set:globalAlpha") alpha = args[0];
    else if (name === "set:fillStyle") color = args[0];
    else if (name === "arc") at = { x: args[0], y: args[1], r: args[2] };
    else if (name === "fill") dots.push({ ...at, alpha, color });
  }
  return dots;
}

const dotsOf = (frames, plains) => frames.map((frame, i) => haloDots(frame, plains[i], i));

test("a halo of light particles surrounds the Stage cover while music plays, outside it", () => {
  const plain = playStage({ halo: false });
  const dots = dotsOf(playStage({}), plain);
  const all = dots.flat();
  assert.ok(all.length > 300, `the halo was drawn (${all.length} particles over the run)`);
  const cover = { ...COVER, r: loadHalo().TUNING.cornerPx };
  const distances = all.map((dot) => outside(cover, dot.x, dot.y));
  assert.ok(Math.min(...distances) >= 1, `no particle centre is closer than ${Math.min(...distances).toFixed(2)}px to the cover`);
  assert.ok(Math.max(...distances) > 30, "and they spread out into the margin");
});

test("Waveform FX off draws no halo, whether the app says so by attribute or by shared state", () => {
  const plain = playStage({ halo: false });
  for (const fxSource of ["attr", "state"]) {
    assertSameFrames(playStage({ fx: "off", fxSource }), plain, `fx off by ${fxSource}`);
  }
  assert.ok(dotsOf(playStage({ fx: "dynamic", fxSource: "state" }), plain).flat().length > 0, "the same wiring shows the halo when it is on");
});

test("the OS Reduce Motion setting draws no halo", () => {
  assertSameFrames(playStage({ reduced: true }), playStage({ halo: false }), "reduce motion");
});

test("the off visualizer mode draws no halo", () => {
  const plain = playStage({ halo: false, mode: "off" });
  assert.ok(plain.every((frame) => frame.length === 0), "the off mode paints nothing at all");
  assertSameFrames(playStage({ mode: "off" }), plain, "viz mode off");
});

test("the off mode keeps the halo away even while another canvas keeps the loop running", () => {
  const plain = playStage({ halo: false, mode: "off", otherCanvas: true });
  assert.ok(plain.some((frame) => frame.length > 0), "the other canvas is still drawn");
  assertSameFrames(playStage({ mode: "off", otherCanvas: true }), plain, "viz mode off with a second canvas");
});

test("a canvas with no cover behind it never gets a halo", () => {
  assertSameFrames(playStage({ cover: false }), playStage({ halo: false, cover: false }), "no cover");
});

test("a hidden cover gets no halo", () => {
  assertSameFrames(playStage({ coverSize: 0 }), playStage({ halo: false, coverSize: 0 }), "hidden cover");
});

test("radial rays share the actual centre of the vinyl and start beyond its rim", () => {
  for (const coverSize of [164, 252]) {
    for (const fx of ["dynamic", "off"]) {
      const [frame] = playStage({ mode: "vinyl", coverSize, fx, seconds: 0.1 });
      const cx = COVER.x + coverSize / 2;
      const cy = COVER.y + coverSize / 2;
      const rays = frame.filter(op => op[0] === "moveTo");
      assert.equal(rays.length, 96);
      for (const [, x, y] of rays) {
        const gap = Math.hypot(x - cx, y - cy) - coverSize / 2;
        assert.ok(gap >= 2 && gap <= 10, "all rays should stay just outside the record");
      }
    }
  }
});

test("the halo layer preserves each mode's underlying canvas drawing", () => {
  for (const mode of ["silk", "bars", "vinyl", "prism"]) {
    const plain = playStage({ halo: false, mode, seconds: 3 });
    const dots = dotsOf(playStage({ mode, seconds: 3 }), plain);
    assert.ok(dots.flat().length > 100, `${mode}: the halo shows`);
  }
});

test("the halo follows the circle that the vinyl mode makes of the cover", () => {
  const share = (mode) => {
    const plain = playStage({ halo: false, mode, spectrum: softSpectrum, seconds: 6 });
    const dots = dotsOf(playStage({ mode, spectrum: softSpectrum, seconds: 6 }), plain).flat();
    assert.ok(dots.length > 100, `${mode}: the halo shows`);
    // A soft bass keeps every particle within gap, reach and drift of the outline, about 43px.
    return dots.filter((dot) => Math.hypot(dot.x - 240, dot.y - 346) - 126 > 46).length / dots.length;
  };
  assert.ok(share("silk") > 0.03, "around a square cover the particles reach into the corners, far from the inscribed circle");
  assert.equal(share("vinyl"), 0, "around the round vinyl cover none of them leaves the circle's margin");
});

test("when the sound stops the halo fades out and the other effects carry on", () => {
  const options = { seconds: 8, silenceFrame: 180 };
  const plain = playStage({ ...options, halo: false });
  const dots = dotsOf(playStage(options), plain);
  assert.ok(dots[170].length > 0, "the halo shows right until the sound stops");
  for (let i = 180 + 150; i < dots.length; i += 1) assert.equal(dots[i].length, 0, `frame ${i}: the halo has faded out`);
});

test("switching Waveform FX off takes the halo away at once and back on brings it back", () => {
  const options = {
    seconds: 8,
    onFrame: (f, env) => {
      if (f === 120) env.fx = "off";
      if (f === 240) env.fx = "dynamic";
    }
  };
  const plain = playStage({ ...options, halo: false });
  const dots = dotsOf(playStage(options), plain);
  assert.ok(dots[119].length > 0, "showing before the switch");
  for (let i = 120; i < 240; i += 1) assert.equal(dots[i].length, 0, `frame ${i}: off means no halo`);
  assert.ok(dots[300].length > 0, "showing again after switching back");
});

test("quiet decoded kicks produce light before the waveform has loaded", () => {
  const spectrum = (frame) => {
    const i = Math.floor((frame % 30) / 3);
    const peak = [0.052, 0.091, 0.065, 0.041, 0.021, 0.014, 0.009, 0.007, 0.006, 0.005][i];
    const bass = [0.01, 0.038, 0.033, 0.022, 0.011, 0.007, 0.005, 0.002, 0.002, 0.001][i];
    return { peak, bands: Array.from({ length: 64 }, (_, n) => (n < 8 ? bass : peak * 0.24)) };
  };
  const opts = { spectrum, seconds: 3 };
  const dots = dotsOf(playStage(opts), playStage({ ...opts, halo: false }));
  assert.ok(dots.slice(FPS).some(frame => frame.length >= 4), "a quiet kick should be visible around the cover");
});

test("the track waveform lights the cover with no live FFT and a silent beat grid stays dark", () => {
  const render = (energy) => {
    const opts = {
      fxSource: "state", seconds: 3, silenceFrame: 0,
      onFrame(f, env) {
        env.wave = { playing: true, trackId: "track", map: {}, energy, beat: Math.exp(-(f % 30) / 5) };
      }
    };
    return dotsOf(playStage(opts), playStage({ ...opts, halo: false }));
  };
  assert.ok(render(0.45).flat().length > 300);
  assert.equal(render(1 / 255).flat().length, 0);
});

test("changing tracks clears the previous cover's particles", () => {
  const opts = {
    fxSource: "state", seconds: 1.5, silenceFrame: FPS,
    onFrame(f, env) {
      env.wave = { playing: true, trackId: f < FPS ? "first" : "next" };
    }
  };
  const dots = dotsOf(playStage(opts), playStage({ ...opts, halo: false }));
  assert.ok(dots[FPS - 1].length);
  assert.equal(dots.slice(FPS).flat().length, 0);
});

test("pausing fades the cover halo even while spectrum frames arrive", () => {
  const opts = {
    fxSource: "state", seconds: 4,
    onFrame(f, env) {
      env.wave = { playing: f < FPS, trackId: "first" };
    }
  };
  const dots = dotsOf(playStage(opts), playStage({ ...opts, halo: false }));
  assert.ok(dots[FPS - 1].length);
  assert.ok(dots[FPS].length, "the first paused frame still shows the halo");
  assert.equal(dots.slice(3 * FPS).flat().length, 0, "the halo finishes fading while paused");
});

test("an effect failure is isolated to one track without retrying on every frame", () => {
  for (const method of ["draw", "update"]) {
    let attempts = 0;
    const opts = {
      fxSource: "state", seconds: 3,
      onFrame(f, env, visualizer) {
        env.wave = { playing: true, trackId: f < FPS ? "one" : "two" };
        if (f === 4 && visualizer.coverHalo) {
          const previous = visualizer.coverHalo[method];
          visualizer.coverHalo[method] = function (...args) {
            if (!attempts++) throw new Error("one bad frame");
            return previous.apply(this, args);
          };
        }
      }
    };
    const dots = dotsOf(playStage(opts), playStage({ ...opts, halo: false }));
    assert.equal(attempts, 1);
    assert.equal(dots.slice(5, FPS).flat().length, 0);
    assert.ok(dots.slice(FPS + 1).flat().length, method + " recovers on a new track");
  }
});

test("a failing halo cannot stop the existing effects", () => {
  const plain = playStage({ halo: false, seconds: 3 });
  for (const breakHalo of ["update", "draw"]) {
    assertSameFrames(playStage({ seconds: 3, breakHalo }), plain, `halo ${breakHalo} throws`);
  }
});
