"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const { readUi, settle } = require("./harness.js");

const LIST_TOP = 100;
const LIST_HEIGHT = 400;
const LINE_HEIGHT = 80;
const LINE_GAP = 12;
const ANCHOR = LIST_HEIGHT * 0.36;
const STAYS_ON_TARGET = new Set(["scroll", "scrollend"]);

const camel = (name) => name.replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
const decode = (text) => text.replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
const copy = (value) => JSON.parse(JSON.stringify(value));

const ON = { enabled: true, auto_switch_no_lyrics: true, prefetch_next: true };
const OFF = { ...ON, enabled: false };
const sung = () => ({ track_id: "song", synced: true, instrumental: false, source: "lrclib", lines: [{ time_ms: 1_000, text: "La" }], plain: null });
const missing = () => ({ track_id: "song", synced: false, instrumental: false, source: "none", lines: [], plain: null });
const instrumental = () => ({ ...missing(), instrumental: true, source: "manual" });

const chord = (start_ms, end_ms, label) => ({ start_ms, end_ms, label });
const span = (start_ms, end_ms, label) => ({ start_ms, end_ms, label });
const note = (start_ms, end_ms, pitch) => ({ start_ms, end_ms, pitch });
const CHART = {
  version: 1,
  duration_ms: 24_000,
  bpm: 120,
  key_label: "E♭ major",
  meter_label: "4/4",
  downbeats_ms: Array.from({ length: 12 }, (_, i) => i * 2_000),
  chords: [
    chord(0, 3_000, "E♭M7"), chord(3_000, 4_000, "Fm7"), chord(4_000, 8_000, "B♭7"),
    chord(8_000, 9_000, "Cm7"), chord(9_000, 9_500, "F7"), chord(9_500, 10_000, "Fm7"),
    chord(10_000, 12_000, "B♭7sus4"), chord(12_000, 13_000, "C♯m7♭5/G♯"), chord(13_000, 14_000, "F♯7sus4"),
    chord(14_000, 24_000, "E♭M7")
  ],
  melody: [note(100, 900, 63), note(2_500, 3_500, 70), note(4_500, 5_000, 65), note(5_800, 6_400, 67)],
  sections: [span(0, 4_000, "intro"), span(4_000, 16_000, "verse"), span(16_000, 24_000, "chorus")]
};

class El {
  constructor(doc, tag) {
    Object.assign(this, {
      doc, tagName: tag.toUpperCase(), parent: null, children: [], attributes: new Map(), dataset: {},
      id: "", className: "", text: "", hidden: false, disabled: false, scrollTop: 0, listeners: new Map()
    });
    const vars = new Map();
    this.style = { setProperty: (name, value) => vars.set(name, value), getPropertyValue: (name) => vars.get(name) };
    const names = () => this.className.split(/\s+/).filter(Boolean);
    const set = (name, on) => {
      this.className = names().filter((other) => other !== name).concat(on ? [name] : []).join(" ");
    };
    this.classList = {
      contains: (name) => names().includes(name),
      add: (...list) => list.forEach((name) => set(name, true)),
      remove: (...list) => list.forEach((name) => set(name, false)),
      toggle: (name, force = !names().includes(name)) => set(name, Boolean(force))
    };
  }

  get textContent() { return this.text + this.children.map((child) => child.textContent).join(""); }
  set textContent(value) { this.children.splice(0); this.text = String(value); }

  set innerHTML(html) {
    this.textContent = "";
    const open = [this];
    const token = /<(\/)?([a-z0-9]+)((?:\s+[a-z][a-z0-9-]*(?:="[^"]*")?)*)\s*>|([^<]+)/gi;
    for (const [, closing, tag, attrs, text] of html.matchAll(token)) {
      if (text !== undefined) open.at(-1).text += decode(text.trim());
      else if (closing) open.pop();
      else {
        const el = open.at(-1).appendChild(this.doc.createElement(tag));
        for (const [, name, value] of attrs.matchAll(/([a-z][a-z0-9-]*)(?:="([^"]*)")?/gi)) el.setAttribute(name, decode(value ?? ""));
        open.push(el);
      }
    }
  }

  setAttribute(name, value) {
    this.attributes.set(name, String(value));
    if (name === "class") this.className = String(value);
    else if (name === "hidden" || name === "disabled") this[name] = true;
    else if (name === "id" || name === "type") this[name] = String(value);
    else if (name.startsWith("data-")) this.dataset[camel(name.slice(5))] = String(value);
  }

  getAttribute(name) {
    if (name === "class") return this.className;
    if (name === "id") return this.id || null;
    if (name.startsWith("data-")) return this.dataset[camel(name.slice(5))] ?? null;
    return this.attributes.get(name) ?? null;
  }

  removeAttribute(name) { this.attributes.delete(name); }
  appendChild(child) { child.remove(); child.parent = this; this.children.push(child); return child; }
  prepend(child) { child.remove(); child.parent = this; this.children.unshift(child); }
  remove() {
    if (this.parent) this.parent.children.splice(this.parent.children.indexOf(this), 1);
    this.parent = null;
  }
  replaceWith(fresh) {
    const home = this.parent;
    fresh.remove();
    home.children.splice(home.children.indexOf(this), 1, fresh);
    fresh.parent = home;
    this.parent = null;
  }
  get firstElementChild() { return this.children[0] ?? null; }
  contains(node) { return Boolean(node) && (node === this || this.contains(node.parent)); }
  closest(selector) { return this.matches(selector) ? this : (this.parent?.closest(selector) ?? null); }

  matches(selector) {
    return selector.split(",").some((part) => {
      const tokens = part.trim().match(/^[a-z0-9]+|#[\w-]+|\.[\w-]+|\[[^\]]+\]/gi) ?? [];
      assert.equal(tokens.join(""), part.trim(), `selector the test DOM understands: ${selector}`);
      return tokens.every((item) => {
        if (item[0] === "#") return this.id === item.slice(1);
        if (item[0] === ".") return this.classList.contains(item.slice(1));
        if (item[0] !== "[") return this.tagName === item.toUpperCase();
        const [, name, value] = /^\[([\w-]+)(?:="([^"]*)")?\]$/.exec(item);
        return value === undefined ? this.getAttribute(name) !== null : this.getAttribute(name) === value;
      });
    });
  }

  querySelectorAll(selector) {
    return this.children.flatMap((child) => [...(child.matches(selector) ? [child] : []), ...child.querySelectorAll(selector)]);
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] ?? null; }

  addEventListener(type, listener) {
    if (!this.listeners.has(type)) this.listeners.set(type, []);
    this.listeners.get(type).push(listener);
  }

  fire(type, init = {}) {
    const event = {
      type, target: this, currentTarget: this, defaultPrevented: false, ...init,
      preventDefault() { this.defaultPrevented = true; },
      stopPropagation() {}
    };
    for (let node = this; node; node = STAYS_ON_TARGET.has(type) ? null : node.parent) {
      for (const listener of node.listeners.get(type) ?? []) listener(event);
    }
    return event;
  }

  focus() { this.doc.activeElement = this; this.fire("focusin"); }

  get clientHeight() { return this.classList.contains("lyrics-scroller") ? LIST_HEIGHT : 0; }
  get scrollHeight() {
    const tail = Number.parseFloat(this.style.getPropertyValue("--lyric-tail")) || 0;
    return this.querySelectorAll(".chord-line").length * (LINE_HEIGHT + LINE_GAP) + tail;
  }

  getBoundingClientRect() {
    if (this.classList.contains("lyrics-scroller")) return { top: LIST_TOP, height: LIST_HEIGHT, bottom: LIST_TOP + LIST_HEIGHT };
    const line = this.closest(".chord-line");
    const list = line?.closest(".lyrics-scroller");
    if (!list) return { top: 0, height: 0, bottom: 0 };
    const top = LIST_TOP + list.querySelectorAll(".chord-line").indexOf(line) * (LINE_HEIGHT + LINE_GAP) - list.scrollTop;
    return { top, height: LINE_HEIGHT, bottom: top + LINE_HEIGHT };
  }

  scrollTo({ top }) {
    this.scrollTop = Math.min(Math.max(0, top), Math.max(0, this.scrollHeight - this.clientHeight));
    this.fire("scroll");
    this.fire("scrollend");
  }
}

function createDocument() {
  const doc = {
    activeElement: null,
    createElement: (tag) => new El(doc, tag),
    getElementById: (id) => doc.body.querySelector(`#${id}`),
    addEventListener() {}
  };
  for (const part of ["head", "body", "documentElement"]) doc[part] = doc.createElement(part);
  return doc;
}

function createContext(locale) {
  const doc = createDocument();
  const clock = { now: 1_700_000_000_000 };
  const window = { RYTM: {}, matchMedia: () => ({ matches: false }) };
  const store = new Map([["rytm_locale", locale]]);
  const localStorage = {
    getItem: (key) => store.get(key) ?? null,
    setItem: (key, value) => store.set(key, String(value)),
    removeItem: (key) => store.delete(key)
  };
  const sandbox = vm.createContext({ window, document: doc, clock, localStorage, console: { ...console, warn() {} } });
  vm.runInContext("Date.now = () => clock.now;", sandbox);
  const load = (file, edit = (source) => source) => vm.runInContext(edit(readUi(file)), sandbox, { filename: file });
  load("js/i18n.js");
  window.RYTM.i18n.setLocale(locale);
  return { window, doc, clock, load };
}

async function openPanel({ bundle = sung(), bundles = {}, sheetsage = ON, status = null, chart = null, locale = "ja" } = {}) {
  const { window, doc, clock, load } = createContext(locale);
  window.RYTM.api = {
    previewMode: false,
    getLyrics: async (id) => copy(bundles[id] ?? bundle),
    request: async () => ({ offset_ms: 0 })
  };
  load("js/lyrics.js");
  const stage = window.RYTM.lyrics;
  const host = doc.body.appendChild(doc.createElement("div"));
  const calls = [];
  stage.mount(host, {
    focusMode: false,
    onSeek: (ms) => calls.push(["seek", ms]),
    onModeChange: (mode) => calls.push(["mode", mode]),
    onRefreshLyrics: () => calls.push(["refresh"]),
    onToggleInstrumental: (flag) => calls.push(["instrumental", flag]),
    onEnableSheetSage: () => calls.push(["enable"]),
    onRetryChordChart: () => calls.push(["retry"]),
    onRecheckSheetSage: () => calls.push(["recheck"])
  });
  stage.setSheetSageState(sheetsage, status);
  const open = async (id) => {
    await stage.loadForTrack({ id, title: id, artist: "Artist", duration_ms: 24_000 });
    await settle();
  };
  await open("song");
  if (chart) stage.setChordChart({ track_id: "song", stage: "ready", chart });

  const all = (selector) => host.querySelectorAll(selector);
  const page = {
    stage, host, doc, clock, calls, open, all,
    get list() { return host.querySelector("#lyricsScrollerEl"); },
    get title() { return host.querySelector("#lyricsHeaderTitle").textContent; },
    get mode() { return all("[data-lyric-mode]").find((button) => button.getAttribute("aria-pressed") === "true").dataset.lyricMode; },
    get bars() { return all("[data-chord-bar]"); },
    get rows() { return all(".lyric-item"); },
    get pill() { return host.querySelector("[data-lyric-return]"); },
    control: (name) => host.querySelector(`[data-lyric-ctl="${name}"]`),
    modeButton: (mode) => host.querySelector(`[data-lyric-mode="${mode}"]`),
    with: (selector, name) => all(selector).filter((el) => el.classList.contains(name)),
    lines: () => all("[data-chord-line]").map((row) => [row.querySelector(".chord-sec")?.textContent ?? "", row.querySelectorAll("[data-chord-bar]").length]),
    lineTop: (index) => all("[data-chord-line]")[index].getBoundingClientRect().top - LIST_TOP,
    progress: (index) => page.bars[index].querySelector("[data-chord-prog]").style.width,
    play: (ms) => stage.updateTime(ms),
    scrollAsReader(top) {
      page.list.fire("wheel");
      page.list.scrollTop = top;
      page.list.fire("scroll");
      page.list.fire("scrollend");
    }
  };
  return page;
}

test("an empty or instrumental track opens the chord chart only when the settings or a saved chart allow it", async () => {
  const cases = [
    ["no lyrics, SheetSage2 on", { bundle: missing() }, "chord_chart"],
    ["instrumental, SheetSage2 on", { bundle: instrumental() }, "chord_chart"],
    ["instrumental, SheetSage2 off, chart saved", { bundle: instrumental(), sheetsage: OFF, chart: CHART }, "chord_chart"],
    ["no lyrics, auto switch off", { bundle: missing(), sheetsage: { ...ON, auto_switch_no_lyrics: false } }, "calm"],
    ["no lyrics, SheetSage2 off", { bundle: missing(), sheetsage: OFF }, "calm"],
    ["sung track with a chart", { bundle: sung(), chart: CHART }, "calm"]
  ];
  for (const [name, options, expected] of cases) {
    const page = await openPanel(options);
    assert.equal(page.mode, expected, name);
    assert.equal(page.title === "コード譜", expected === "chord_chart", name);
    assert.equal(page.rows.length, expected === "calm" ? options.bundle.lines.length : 0, name);
  }

  const chosen = await openPanel({ chart: CHART });
  chosen.stage.setDisplayMode("chord_chart");
  assert.equal(chosen.mode, "chord_chart", "the saved stage style wins over lyrics");
  assert.equal(chosen.bars.length, 12);
});

test("the mode buttons switch the panel, and the choice holds for that track", async () => {
  const page = await openPanel({ bundle: instrumental(), bundles: { next: instrumental(), vocal: sung() }, chart: CHART });
  assert.equal(page.mode, "chord_chart");

  page.modeButton("calm").fire("click");
  assert.equal(page.mode, "calm");
  assert.match(page.list.textContent, /インスト曲/);
  page.stage.setSheetSageState({ ...ON, prefetch_next: false }, null);
  page.stage.setChordChart({ track_id: "song", stage: "ready", chart: { ...CHART, bpm: 121 } });
  assert.equal(page.mode, "calm", "new data does not undo the listener's choice");

  await page.open("next");
  assert.equal(page.mode, "chord_chart", "the next instrumental track switches again");
  await page.open("vocal");
  assert.equal(page.mode, "calm");

  page.modeButton("chord_chart").focus();
  page.modeButton("chord_chart").fire("click");
  assert.equal(page.mode, "chord_chart");
  assert.equal(page.doc.activeElement, page.modeButton("chord_chart"), "keyboard focus stays on the switch");
  assert.deepEqual(page.calls, [["mode", "calm"], ["mode", "chord_chart"]]);
});

test("bars run four to a line, break on a new section and carry Japanese or English names", async () => {
  for (const [locale, names] of [["ja", ["イントロ", "Aメロ", "", "サビ"]], ["en", ["Intro", "Verse", "", "Chorus"]]]) {
    const page = await openPanel({ bundle: instrumental(), chart: CHART, locale });
    assert.deepEqual(page.lines(), [[names[0], 2], [names[1], 4], [names[2], 2], [names[3], 4]], locale);
    assert.equal(page.host.querySelector(".chord-meta").textContent, "E♭ major · 4/4 · 120 BPM");
    const labels = (index) => page.bars[index].querySelectorAll("[data-chord-seg]").map((el) => [el.textContent, el.classList.contains("is-cont")]);
    assert.deepEqual(labels(0), [["E♭M7", false]]);
    assert.deepEqual(labels(1), [["E♭M7", true], ["Fm7", false]], "a held chord is carried into the next bar");
  }

  const sections = [span(0, 2_000, "pre-chorus"), span(2_000, 4_000, "inst"), span(4_000, 6_000, "Coda")];
  const page = await openPanel({ bundle: instrumental(), chart: { ...CHART, duration_ms: 6_000, downbeats_ms: [0, 2_000, 4_000], chords: [], melody: [], sections } });
  assert.deepEqual(page.lines(), [["Bメロ", 1], ["間奏", 1], ["Coda", 1]]);
});

test("a chart that counts every other beat is written with the tempo that is heard, whichever comes first", async () => {
  const halved = { ...CHART, meter_label: "2/4", bpm: 60.2 };
  const heard = { sections: [], peaks: [], bpm: 121.2 };
  const written = (page) => page.host.querySelector(".chord-meta").textContent;

  const page = await openPanel({ bundle: instrumental(), chart: halved });
  assert.equal(written(page), "E♭ major · 2/4 · 60 BPM");
  page.stage.applyWaveformMap("song", heard);
  assert.equal(written(page), "E♭ major · 4/4 · 121 BPM", "the number the rest of the page shows");

  const late = await openPanel({ bundle: instrumental() });
  late.stage.applyWaveformMap("song", heard);
  late.stage.setChordChart({ track_id: "song", stage: "ready", chart: halved });
  assert.equal(written(late), "E♭ major · 4/4 · 121 BPM");

  for (const [bpm, expected] of [[124, "4/4 · 120 BPM"], [126, "2/4 · 60 BPM"], [60, "2/4 · 60 BPM"]]) {
    const other = await openPanel({ bundle: instrumental(), chart: halved });
    other.stage.applyWaveformMap("song", { ...heard, bpm });
    assert.equal(written(other), `E♭ major · ${expected}`, String(bpm));
  }
});

test("a bar with three chords or a long run of names is marked dense", async () => {
  const page = await openPanel({ bundle: instrumental(), chart: CHART });
  assert.deepEqual(page.with("[data-chord-bar]", "is-dense").map((bar) => bar.dataset.chordBar), ["4", "6"]);
});

test("playback time lights the line, bar, chord and melody note and fills the current bar", async () => {
  const page = await openPanel({ bundle: instrumental(), chart: CHART });
  const lit = () => ({
    line: page.with("[data-chord-line]", "is-active").map((el) => el.dataset.chordLine),
    bar: page.with("[data-chord-bar]", "is-active").map((el) => el.dataset.chordBar),
    chord: page.with("[data-chord-seg]", "is-active").map((el) => el.textContent),
    note: page.with("[data-chord-note]", "is-active").map((el) => el.dataset.startMs)
  });
  const past = () => page.with("[data-chord-line]", "is-past").map((el) => el.dataset.chordLine);

  page.stage.setOffset(5_000);
  page.play(2_600);
  assert.deepEqual(lit(), { line: ["0"], bar: ["1"], chord: ["E♭M7"], note: ["2500"] }, "the lyric offset does not move the chart");
  assert.equal(page.progress(1), "30.0%");

  page.play(3_200);
  assert.deepEqual(lit(), { line: ["0"], bar: ["1"], chord: ["Fm7"], note: ["2500"] });
  assert.equal(page.progress(1), "60.0%");

  page.play(6_100);
  assert.deepEqual(lit(), { line: ["1"], bar: ["3"], chord: ["B♭7"], note: ["5800"] });
  assert.equal(page.progress(1), "0%");
  assert.equal(page.progress(3), "5.0%");
  assert.deepEqual(past(), ["0"]);

  page.play(30_000);
  assert.deepEqual(lit(), { line: ["3"], bar: [], chord: [], note: [] });
  assert.deepEqual(past(), ["0", "1", "2"]);
});

test("the chart follows the playing line, waits for a reader and returns on request", async () => {
  const page = await openPanel({ bundle: instrumental(), chart: CHART });
  page.play(1_000);
  page.scrollAsReader(200);
  assert.equal(page.pill.hidden, false);

  page.clock.now += 5_000;
  page.play(5_000);
  assert.equal(page.list.scrollTop, 200, "the list stays where the reader left it");
  page.stage.setChordChart({ track_id: "song", stage: "ready", chart: { ...CHART, bpm: 121 } });
  assert.equal(page.list.scrollTop, 200, "a refreshed chart keeps the reader's place");
  assert.equal(page.pill.hidden, false);

  page.pill.fire("click");
  assert.equal(page.pill.hidden, true);
  assert.equal(page.list.scrollTop, 0);
  page.clock.now += 2_000;
  page.play(17_000);
  assert.ok(Math.abs(page.lineTop(3) - ANCHOR) < 1, `the playing line sits at ${page.lineTop(3)}`);
});

test("reopening the player follows the song again, even if the reader had scrolled away", async () => {
  const page = await openPanel({ bundle: instrumental(), chart: CHART });
  page.play(1_000);
  page.scrollAsReader(200);
  const reopened = page.doc.body.appendChild(page.doc.createElement("div"));
  page.stage.mount(reopened);
  assert.equal(reopened.querySelector("[data-lyric-return]").hidden, true);
  page.stage.updateTime(17_000);
  const lines = reopened.querySelectorAll("[data-chord-line]");
  assert.ok(Math.abs(lines[3].getBoundingClientRect().top - LIST_TOP - ANCHOR) < 1, "the new panel follows");
});

test("tapping a bar seeks to its start", async () => {
  const page = await openPanel({ bundle: instrumental(), chart: CHART });
  page.bars[6].fire("click");
  page.bars[0].fire("click");
  assert.deepEqual(page.calls, [["seek", 12_000], ["seek", 0]]);
});

test("the arrow keys walk the bars from one tab stop", async () => {
  const page = await openPanel({ bundle: instrumental(), chart: CHART });
  page.play(2_600);
  const stops = () => page.bars.flatMap((bar, index) => (bar.tabIndex === 0 ? [index] : []));
  assert.deepEqual(stops(), [1]);
  page.bars[1].focus();
  assert.equal(page.bars[1].fire("keydown", { key: "ArrowDown" }).defaultPrevented, true);
  assert.equal(page.doc.activeElement, page.bars[2]);
  assert.deepEqual(stops(), [2]);
  page.bars[2].fire("keydown", { key: "ArrowUp" });
  assert.equal(page.doc.activeElement, page.bars[1]);
});

test("search again and the instrumental mark reach the player from every lyrics state", async () => {
  for (const [bundle, marked] of [[sung(), false], [missing(), false], [instrumental(), true]]) {
    const page = await openPanel({ bundle, sheetsage: OFF });
    assert.equal(page.control("refresh").textContent, "もう一度探す");
    const mark = page.control("instrumental");
    assert.equal(mark.textContent, "この曲はインスト");
    assert.equal(mark.getAttribute("aria-pressed"), String(marked));
    assert.equal(mark.classList.contains("active"), marked);
    page.control("refresh").fire("click");
    mark.fire("click");
    assert.deepEqual(page.calls, [["refresh"], ["instrumental", !marked]]);
  }
});

test("a track without a chart offers to turn on SheetSage2, install it or try again", async () => {
  const off = await openPanel({ bundle: missing(), sheetsage: OFF });
  off.modeButton("chord_chart").fire("click");
  assert.match(off.list.textContent, /CC BY-NC 4\.0/);
  off.control("enable-sheetsage").fire("click");
  assert.deepEqual(off.calls.at(-1), ["enable"]);

  const uninstalled = await openPanel({ bundle: missing(), status: { installed: false, install_hint: "scripts/install-sheetsage2.ps1" } });
  assert.match(uninstalled.list.textContent, /install-sheetsage2\.ps1/);
  uninstalled.control("recheck-sheetsage").fire("click");
  assert.deepEqual(uninstalled.calls, [["recheck"]]);

  const page = await openPanel({ bundle: missing() });
  const seen = new Set();
  for (const stage of ["queued", "caching_audio", "starting_engine", "transcribing"]) {
    page.stage.setChordChart({ track_id: "song", stage });
    seen.add(page.list.textContent);
    assert.equal(page.control("retry-chord-chart"), null, stage);
  }
  assert.equal(seen.size, 4, "each stage says what it is doing");

  page.stage.setChordChart({ track_id: "song", stage: "failed", message: "engine stopped" });
  assert.match(page.list.textContent, /engine stopped/);
  page.control("retry-chord-chart").fire("click");
  assert.deepEqual(page.calls, [["retry"]]);

  page.stage.setChordChart({ track_id: "other", stage: "ready", chart: CHART });
  assert.equal(page.bars.length, 0, "a chart for another track is ignored");
});

test("a picked mode holds in the view it was picked in and is forgotten when the track changes", async () => {
  const page = await openPanel({ bundle: instrumental(), bundles: { next: instrumental() }, chart: CHART });
  page.modeButton("calm").fire("click");

  page.control("focus").fire("click");
  assert.equal(page.mode, "chord_chart", "focus mode still switches to the chart on its own");
  assert.equal(page.bars.length, 12);
  page.control("focus").fire("click");
  assert.equal(page.mode, "calm", "the normal view keeps the pick");

  await page.open("next");
  await page.open("song");
  assert.equal(page.mode, "chord_chart", "coming back to the track starts fresh");
});

test("a finished chart without bars says so instead of offering to make one", async () => {
  const barless = { ...CHART, downbeats_ms: [] };
  for (const [locale, sheetsage, message] of [["ja", ON, /小節を検出できませんでした/], ["en", OFF, /No bars were detected for this track\./]]) {
    const page = await openPanel({ bundle: missing(), sheetsage, chart: barless, locale });
    assert.match(page.list.textContent, message, locale);
    assert.ok(page.control("retry-chord-chart") === null, locale);
    assert.ok(page.control("enable-sheetsage") === null, locale);
  }
});

test("search again keeps keyboard focus while it runs and ignores a second press", async () => {
  const page = await openPanel({ sheetsage: OFF });
  page.control("refresh").focus();
  page.stage.setLoading({ id: "song" });

  const busy = page.control("refresh");
  assert.ok(page.doc.activeElement === busy, "focus stays on search again");
  assert.equal(busy.getAttribute("aria-disabled"), "true");
  assert.equal(busy.disabled, false);
  busy.fire("click");
  assert.deepEqual(page.calls, []);
});

test("a slow chart answer replaces neither a newer event nor the chart of a track returned to", async () => {
  const player = openPlayer({ bundle: sung() });
  const answers = [];
  player.api.getTrackChordChart = () => new Promise((resolve) => answers.push(resolve));
  const stage = () => player.state.chordChart?.stage ?? null;
  const show = async (id) => {
    await player.loadTrackLyrics({ id, title: id, artist: "Artist", duration_ms: 24_000 });
    await settle();
  };

  await show("song");
  await show("other");
  await show("song");
  answers[0]({ track_id: "song", stage: "failed" });
  await settle();
  assert.equal(stage(), null, "the first visit's answer is dropped");

  player.onChordChartUpdated({ track_id: "song", stage: "transcribing" });
  answers[2]({ track_id: "song", stage: "queued" });
  await settle();
  assert.equal(stage(), "transcribing", "the event is newer than the answer in flight");

  await show("other");
  answers[3]({ track_id: "other", stage: "queued" });
  await settle();
  assert.equal(stage(), "queued", "an answer nothing has overtaken still lands");
});

test("the client asks for refreshed lyrics, the instrumental mark, the chart and the engine", async () => {
  const requests = [];
  const sandbox = {
    window: { RYTM: {}, location: { protocol: "http:", search: "", pathname: "/", hash: "" } },
    sessionStorage: { getItem: () => null, setItem() {} },
    fetch: async (url, init) => {
      requests.push([init.method, url, init.body && JSON.parse(init.body)]);
      return { ok: true, headers: { get: () => "application/json" }, json: async () => null };
    },
    URL,
    URLSearchParams
  };
  vm.runInNewContext(readUi("js/api.js"), sandbox, { filename: "api.js" });
  const { api } = sandbox.window.RYTM;

  await api.getLyrics("a b", { title: "T", artist: "A", duration_ms: 1_000 }, { refresh: true });
  await api.getLyrics("a b", { title: "T" });
  await api.setLyricsInstrumental("a b", true);
  await api.getTrackChordChart("a b");
  await api.getTrackChordChart("a b", true);
  await api.getSheetSageStatus();
  await api.startSheetSage();
  await api.stopSheetSage();

  assert.deepEqual(requests, [
    ["GET", "/api/lyrics/a%20b?title=T&artist=A&duration_ms=1000&refresh=true", undefined],
    ["GET", "/api/lyrics/a%20b?title=T", undefined],
    ["PUT", "/api/lyrics/a%20b/instrumental", { instrumental: true }],
    ["GET", "/api/tracks/a%20b/chord-chart", undefined],
    ["GET", "/api/tracks/a%20b/chord-chart?transcribe=true", undefined],
    ["GET", "/api/sheetsage/status", undefined],
    ["POST", "/api/sheetsage/start", undefined],
    ["POST", "/api/sheetsage/stop", undefined]
  ]);
});

function openPlayer({ bundle = missing(), sheetsage = ON, stage = { visualizer: "aurora", lyrics: "calm", focus_lyrics: "kinetic", font_scale: 1 } } = {}) {
  const { window, load } = createContext("ja");
  const requests = [];
  const saved = [];
  window.RYTM.api = {
    previewMode: false,
    request: async () => ({ offset_ms: 0 }),
    getLyrics: async (id, meta, options) => {
      requests.push(options.refresh ? "lyrics refresh" : "lyrics");
      return copy(bundle);
    },
    getTrackChordChart: async (id, transcribe) => {
      requests.push(transcribe ? "transcribe" : "chart");
      return transcribe ? { track_id: id, stage: "queued" } : null;
    },
    getSheetSageStatus: async () => ({ installed: true, running: false }),
    setLyricsInstrumental: async (id, flag) => {
      requests.push(`instrumental ${flag}`);
      return flag ? instrumental() : sung();
    },
    putSettings: async (config) => {
      saved.push(copy(config));
      return copy(config);
    }
  };
  load("js/lyrics.js");
  load("js/app.js", (source) => source.replace(
    'document.addEventListener("DOMContentLoaded", boot);',
    "window.player = { state, loadTrackLyrics, applyLyricsBundle, onChordChartUpdated, onLyricsModeChange, enableSheetSage, setTrackInstrumental };"
  ));
  window.player.state.config = { sheetsage: copy(sheetsage), stage: copy(stage) };
  const track = { id: "song", title: "Song", artist: "Artist", duration_ms: 24_000 };
  return {
    ...window.player,
    api: window.RYTM.api,
    requests,
    saved,
    lyrics: window.RYTM.lyrics,
    async start() {
      await window.player.loadTrackLyrics(track);
      await settle();
    }
  };
}

test("a track with no lyrics is transcribed only when SheetSage2 is on and the chart is what shows", async () => {
  for (const [name, options, expected] of [
    ["no lyrics", {}, ["chart", "lyrics", "transcribe"]],
    ["no lyrics, SheetSage2 off", { sheetsage: OFF }, ["chart", "lyrics"]],
    ["sung track", { bundle: sung() }, ["chart", "lyrics"]],
    ["sung track, chord chart chosen", { bundle: sung(), stage: { lyrics: "chord_chart" } }, ["chart", "lyrics", "transcribe"]],
    ["chord chart chosen, SheetSage2 off", { sheetsage: OFF, stage: { lyrics: "chord_chart" } }, ["chart", "lyrics"]]
  ]) {
    const player = openPlayer(options);
    player.lyrics.setSheetSageState(player.state.config.sheetsage, null);
    player.lyrics.setDisplayMode(player.state.config.stage.lyrics);
    await player.start();
    assert.deepEqual(player.requests, expected, name);
  }
});

test("turning on SheetSage2 saves the setting and starts a transcription", async () => {
  const player = openPlayer({ sheetsage: OFF });
  await player.start();
  await player.enableSheetSage();
  await settle();
  assert.equal(player.saved.at(-1).sheetsage.enabled, true);
  assert.deepEqual(player.requests, ["chart", "lyrics", "transcribe"]);
});

test("marking a track instrumental updates the panel and transcribes it", async () => {
  const player = openPlayer({ bundle: sung() });
  player.lyrics.setSheetSageState(player.state.config.sheetsage, null);
  await player.start();
  await player.setTrackInstrumental(true);
  await settle();
  assert.equal(player.lyrics.bundle.instrumental, true);
  assert.deepEqual(player.requests, ["chart", "lyrics", "instrumental true", "transcribe"]);

  player.applyLyricsBundle({ ...sung(), track_id: "other" });
  assert.equal(player.lyrics.bundle.instrumental, true, "lyrics pushed for another track are ignored");
  player.applyLyricsBundle(sung());
  assert.equal(player.lyrics.bundle.lines.length, 1);
});

test("picking a mode saves the style of the view in use without losing the native kinetic style", async () => {
  const player = openPlayer({ sheetsage: OFF });
  const pick = async (mode) => {
    player.onLyricsModeChange(mode);
    await settle();
    const { lyrics, focus_lyrics } = player.saved.at(-1).stage;
    return [lyrics, focus_lyrics];
  };
  player.lyrics.focusMode = true;
  assert.deepEqual(await pick("calm"), ["calm", "kinetic"]);
  assert.deepEqual(await pick("chord_chart"), ["calm", "chord_chart"]);
  assert.deepEqual(await pick("calm"), ["calm", "calm"]);
  player.lyrics.focusMode = false;
  assert.deepEqual(await pick("chord_chart"), ["chord_chart", "calm"]);
});
