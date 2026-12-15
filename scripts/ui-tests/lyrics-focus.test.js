"use strict";

// Run: node --test scripts/ui-tests/lyrics-focus.test.js
// Loads the shipped ui/js/lyrics.js into a small DOM that lays the lyric rows out in a scrolling list,
// then reads back where the rows sit, what moved the list and what the listener can press.
// The leading and trailing space follow ui/styles/lyrics-focus.css. The last tests read
// the stylesheet itself.

const assert = require("node:assert/strict");
const test = require("node:test");
const vm = require("node:vm");
const { readUi, settle } = require("./harness.js");

const ROW = 40;
const GAP = 18;
const LIST_TOP = 120;
const HEIGHT = 520;
const STAYS_ON_TARGET = new Set(["scroll", "scrollend"]);
const LINES = Array.from({ length: 14 }, (_, i) => ({ time_ms: 10_000 + i * 4_000, text: `Line ${i + 1}` }));

const camel = (name) => name.replace(/-([a-z])/g, (_, ch) => ch.toUpperCase());
const decode = (text) => text.replace(/&quot;/g, '"').replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");

class El {
  constructor(doc, tag) {
    Object.assign(this, {
      doc, tagName: tag.toUpperCase(), parent: null, children: [], attributes: new Map(), dataset: {},
      id: "", className: "", text: "", hidden: false, scrollTop: 0, scrolls: [], listeners: new Map()
    });
    const vars = new Map();
    this.style = { vars, setProperty: (name, value) => vars.set(name, value) };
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
    else if (name === "id" || name === "title" || name === "type") this[name] = String(value);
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

  // Comma lists of compound selectors are all lyrics.js asks for; anything else fails loudly.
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
      type, target: this, defaultPrevented: false, stopped: false, ...init,
      preventDefault() { this.defaultPrevented = true; },
      stopPropagation() { this.stopped = true; }
    };
    for (let node = this; node && !event.stopped; node = STAYS_ON_TARGET.has(type) ? null : node.parent) {
      for (const listener of node.listeners.get(type) ?? []) listener(event);
    }
    return event;
  }

  focus() {
    this.doc.activeElement = this;
    this.fire("focusin");
  }

  get isList() { return this.classList.contains("lyrics-scroller"); }
  get clientHeight() { return this.isList ? this.doc.listHeight : 0; }
  get rowHeight() { return ROW * (Number(this.style.vars.get("--lyric-scale")) || 1); }
  pad(name, unset) {
    const value = this.classList.contains("lyrics-synced") ? this.style.vars.get(name) : undefined;
    return value === undefined ? unset : Number.parseFloat(value);
  }
  get scrollHeight() {
    const rows = this.children.length;
    return this.pad("--lyric-lead", 28) + rows * this.rowHeight + Math.max(0, rows - 1) * GAP + this.pad("--lyric-tail", 96);
  }

  getBoundingClientRect() {
    if (this.isList) return { top: LIST_TOP, height: this.clientHeight, bottom: LIST_TOP + this.clientHeight };
    const list = this.parent;
    if (!list?.isList) return { top: 0, height: 0, bottom: 0 };
    const height = list.rowHeight;
    const top = LIST_TOP + list.pad("--lyric-lead", 28) + list.children.indexOf(this) * (height + GAP) - list.scrollTop;
    return { top, height, bottom: top + height };
  }

  moveTo(top) {
    this.scrollTop = Math.min(Math.max(0, top), Math.max(0, this.scrollHeight - this.clientHeight));
  }

  // The browser reports the player's own scrolling with the same events as the listener's. A glide
  // that is still under way has not reported its end yet.
  scrollTo({ top, behavior }) {
    this.moveTo(top);
    this.scrolls.push({ top: this.scrollTop, behavior });
    this.fire("scroll");
    if (behavior !== "smooth" || !this.doc.glideUnderWay) this.fire("scrollend");
  }
}

class Doc {
  constructor(listHeight) {
    const doc = this;
    this.listHeight = listHeight;
    this.activeElement = null;
    this.observers = new Set();
    this.ResizeObserver = class {
      constructor(callback) { this.callback = callback; }
      observe(target) { this.target = target; doc.observers.add(this); }
      disconnect() { doc.observers.delete(this); }
    };
    for (const part of ["head", "body", "documentElement"]) this[part] = this.createElement(part);
  }

  createElement(tag) { return new El(this, tag); }
  getElementById(id) { return this.body.querySelector(`#${id}`); }
}

async function openLyrics({ lines = LINES, plain = null, height = HEIGHT, reduced = false, locale = "ja", tables = {}, offset = 0 } = {}) {
  const doc = new Doc(height);
  const clock = { now: 1_700_000_000_000 };
  const motion = { matches: reduced };
  const speaking = { locale, listeners: new Set() };
  const seeks = [];
  const window = {
    RYTM: {
      i18n: {
        t: (key) => tables[speaking.locale]?.[key] ?? key,
        getLocale: () => speaking.locale,
        onChange: (listener) => { speaking.listeners.add(listener); return () => speaking.listeners.delete(listener); }
      },
      api: {
        getLyrics: async () => (plain ? { synced: false, source: "lyrics.ovh", lines: [], plain } : { synced: true, source: "lrclib", lines }),
        request: async () => ({ offset_ms: offset })
      }
    },
    matchMedia: () => motion
  };
  const sandbox = vm.createContext({ window, document: doc, clock, ResizeObserver: doc.ResizeObserver });
  vm.runInContext("Date.now = () => clock.now;", sandbox);
  vm.runInContext(readUi("js/lyrics.js"), sandbox, { filename: "lyrics.js" });

  const stage = window.RYTM.lyrics;
  const host = doc.body.appendChild(doc.createElement("div"));
  stage.mount(host, { onSeek: (ms) => seeks.push(ms) });
  await stage.loadForTrack({ id: "song", title: "Song", artist: "Artist", duration_ms: 90_000 });
  await settle();

  // Rows are reported by number, so a failed check prints a number and not the page.
  const page = {
    doc, host, motion, seeks,
    get list() { return host.querySelector(".lyrics-scroller"); },
    get rows() { return page.list.children; },
    get control() { return host.querySelector("[data-lyric-return]"); },
    get sung() { return page.rows.findIndex((row) => row.getAttribute("aria-current") === "true"); },
    get sungPlace() { return page.place(page.sung); },
    get tabStops() { return page.rows.flatMap((row, index) => (row.tabIndex === 0 ? [index] : [])); },
    get focused() { return doc.activeElement === page.control ? "control" : page.rows.indexOf(doc.activeElement); },
    place: (index) => page.rows[index].getBoundingClientRect().top - LIST_TOP,
    marked: (index, name) => page.rows[index].classList.contains(name),
    key: (index, key, held = {}) => page.rows[index].fire("keydown", { key, ...held }),
    tap(index) { page.rows[index].fire("pointerdown"); page.rows[index].fire("click"); },
    wait: (ms) => { clock.now += ms; },
    play: (ms) => stage.updateTime(ms),
    // A later line, after the pause a real song leaves between two lines.
    sing(index) { page.wait(4_000); page.play(lines[index].time_ms); },
    scrollBy(delta, gesture = "wheel") {
      page.list.fire(gesture);
      page.list.moveTo(page.list.scrollTop + delta);
      page.list.fire("scroll");
      page.list.fire("scrollend");
    },
    setLocale(next) { speaking.locale = next; speaking.listeners.forEach((listener) => listener(next)); },
    resize(next) { doc.listHeight = next; doc.observers.forEach((observer) => observer.callback([{ target: observer.target }])); }
  };
  return page;
}

const near = (actual, expected, label) => assert.ok(Math.abs(actual - expected) < 1, `${label}: ${actual} should be ${expected}`);
const away = (actual, expected, label) => assert.ok(Math.abs(actual - expected) > 1, `${label}: ${actual} should not be ${expected}`);

test("the line being sung holds one place in the list from the first line to the last", async () => {
  const page = await openLyrics();
  assert.equal(page.sung, -1);
  assert.ok(page.marked(0, "upnext"), "before the song starts the first line is the one to look at");
  const focal = page.place(0);
  assert.ok(focal > HEIGHT * 0.25 && focal < HEIGHT * 0.45, `the first line waits above the middle, at ${focal}`);

  for (const [index, line] of LINES.entries()) {
    page.play(line.time_ms);
    assert.equal(page.sung, index);
    near(page.sungPlace, focal, `line ${index + 1}`);
  }
  assert.equal(page.marked(0, "upnext"), false);
  assert.ok(page.marked(12, "past") && !page.marked(13, "past"));
  assert.equal(page.control.hidden, true, "following needs no way back");
  assert.equal(page.list.getAttribute("role"), "group");
  assert.equal(page.host.querySelector(`#${page.list.getAttribute("aria-labelledby")}`).textContent, "lyrics_title");
});

for (const gesture of ["wheel", "touchmove", "pointerdown"]) {
  test(`after a ${gesture} scroll the list stays where the reader left it for the rest of the song`, async () => {
    const page = await openLyrics();
    page.play(LINES[4].time_ms);
    assert.ok(page.list.scrollTop > 0, "following moved the list before the reader took over");

    page.scrollBy(-150, gesture);
    const left = page.list.scrollTop;
    const issued = page.list.scrolls.length;
    for (let index = 5; index < LINES.length; index += 1) page.sing(index);

    assert.equal(page.list.scrollTop, left);
    assert.equal(page.list.scrolls.length, issued, "the player issued no scroll while the reader was reading");
    assert.equal(page.sung, 13, "the highlight kept time");
    assert.equal(page.control.hidden, false);
    assert.equal(page.control.dataset.direction, "down");
  });
}

test("one tap on the way back returns to the line being sung and following carries on", async () => {
  const page = await openLyrics();
  const focal = page.place(0);
  page.play(LINES[4].time_ms);
  page.scrollBy(-150);
  page.sing(7);
  away(page.sungPlace, focal, "while reading");

  page.control.fire("click");
  near(page.sungPlace, focal, "after the tap");
  assert.equal(page.list.scrolls.at(-1).behavior, "smooth");
  assert.equal(page.control.hidden, true);
  page.sing(8);
  near(page.sungPlace, focal, "the next line");
});

test("scrolling back onto the line being sung ends reading by itself", async () => {
  const page = await openLyrics();
  page.play(LINES[4].time_ms);
  page.scrollBy(-150);
  assert.equal(page.control.hidden, false);
  page.scrollBy(150);
  assert.equal(page.control.hidden, true);
});

test("during the intro the way back leads to the first line", async () => {
  const page = await openLyrics();
  page.scrollBy(4 * (ROW + GAP));
  assert.equal(page.control.hidden, false);
  assert.equal(page.control.dataset.direction, "up");
  page.wait(4_000);
  page.play(2_000);
  assert.ok(page.list.scrollTop > 0, "the intro does not pull a reader back either");

  page.control.fire("click");
  assert.equal(page.list.scrollTop, 0);
  assert.ok(page.marked(0, "upnext"));
});

test("a reader who scrolled ahead is picked up when the song reaches them, without a jump", async () => {
  const page = await openLyrics();
  const focal = page.place(0);
  page.play(LINES[2].time_ms);
  page.scrollBy(3 * (ROW + GAP));
  const ahead = page.list.scrollTop;
  assert.equal(page.control.hidden, false);
  assert.equal(page.control.dataset.direction, "up");

  page.sing(3);
  page.sing(4);
  assert.equal(page.list.scrollTop, ahead, "still reading while the song is behind");
  page.sing(5);
  assert.equal(page.control.hidden, true, "the song arrived where the reader is");
  assert.ok(Math.abs(page.list.scrollTop - ahead) < ROW, "joining moved the list by less than a line");
  page.sing(6);
  near(page.sungPlace, focal, "following again");
});

test("a nudge within the current line is held during the gesture and then followed, with no way back shown", async () => {
  const page = await openLyrics();
  const focal = page.place(0);
  page.play(LINES[3].time_ms);
  page.scrollBy(-10);
  assert.equal(page.control.hidden, true);

  page.wait(200);
  page.play(LINES[4].time_ms);
  away(page.sungPlace, focal, "the list does not move under the gesture");
  page.wait(2_000);
  page.play(LINES[4].time_ms + 300);
  near(page.sungPlace, focal, "after the gesture");
});

test("the list's own glide to the next line is not taken for the listener's scroll", async () => {
  const page = await openLyrics();
  page.doc.glideUnderWay = true;
  page.play(LINES[3].time_ms);
  const target = page.list.scrollTop;
  page.wait(100);
  page.list.fire("pointerdown");
  page.list.moveTo(target - 30);
  page.list.fire("scroll");
  assert.equal(page.control.hidden, true, "a finger resting on the list while it glides is not reading");

  page.list.moveTo(target);
  page.list.fire("scroll");
  page.list.fire("scrollend");
  page.list.moveTo(target - 200);
  page.list.fire("scroll");
  assert.equal(page.control.hidden, false, "a drag after the glide has ended is");
});

test("tapping a line plays from it, offset included, and follows it", async () => {
  const page = await openLyrics({ offset: 500 });
  const focal = page.place(0);
  page.play(LINES[8].time_ms);
  page.scrollBy(-300);
  assert.equal(page.control.hidden, false);

  page.tap(2);
  assert.deepEqual(page.seeks, [LINES[2].time_ms - 500]);
  assert.equal(page.control.hidden, true);
  page.wait(400);
  page.play(page.seeks[0]);
  assert.equal(page.sung, 2);
  near(page.sungPlace, focal, "the tapped line");

  page.scrollBy(-250);
  page.tap(2);
  assert.deepEqual(page.seeks, [LINES[2].time_ms - 500, LINES[2].time_ms - 500]);
  page.wait(400);
  page.play(page.seeks[1]);
  near(page.sungPlace, focal, "the line being sung, tapped to start it again");
});

test("a larger text size keeps the line being sung in place and leaves a reader's place alone", async () => {
  const page = await openLyrics();
  const focal = page.place(0);
  page.play(LINES[6].time_ms);
  const larger = page.host.querySelector('[data-lyric-ctl="scale-up"]');

  larger.fire("click");
  assert.ok(page.rows[6].getBoundingClientRect().height > ROW, "the rows grew");
  near(page.sungPlace, focal, "after the size change");
  assert.equal(page.list.scrolls.at(-1).behavior, "instant");

  page.scrollBy(-150);
  const left = page.list.scrollTop;
  larger.fire("click");
  assert.equal(page.list.scrollTop, left);
});

test("the keyboard reaches the list once, walks the lines with the arrows and returns with Escape", async () => {
  const page = await openLyrics();
  const focal = page.place(0);
  page.play(LINES[3].time_ms);
  assert.deepEqual(page.tabStops, [3], "Tab lands on the line being sung, not on every line");

  page.rows[3].focus();
  const step = page.key(3, "ArrowDown");
  assert.equal(page.focused, 4);
  assert.equal(step.defaultPrevented, true, "the arrow moves the focus, not the page");
  assert.deepEqual(page.tabStops, [4]);
  assert.equal(page.control.hidden, true, "a line that is already in view needs no scroll");
  page.sing(5);
  assert.deepEqual(page.tabStops, [4], "the song moving on does not move the keyboard's place");

  for (let index = 4; index < 13; index += 1) page.key(index, "ArrowDown");
  assert.equal(page.focused, 13);
  const focused = page.place(13);
  assert.ok(focused >= 0 && focused + ROW <= HEIGHT, `the focused line is in view, at ${focused}`);
  assert.equal(page.control.hidden, false, "walking away from the song is reading");
  assert.equal(page.key(13, "ArrowDown").defaultPrevented, true);
  assert.equal(page.focused, 13, "the last line is the end of the walk");
  page.key(13, "ArrowUp");
  assert.equal(page.focused, 12);

  for (const held of [{ isComposing: true }, { keyCode: 229 }, { ctrlKey: true }, { altKey: true }, { metaKey: true }]) {
    assert.equal(page.key(12, "ArrowUp", held).defaultPrevented, false);
    assert.equal(page.focused, 12);
  }

  let appEscapes = 0;
  page.host.addEventListener("keydown", (event) => { if (event.key === "Escape") appEscapes += 1; });
  const back = page.key(12, "Escape");
  assert.equal(back.defaultPrevented, true);
  assert.equal(appEscapes, 0, "this Escape only leaves reading");
  assert.equal(page.focused, 5);
  assert.deepEqual(page.tabStops, [5]);
  near(page.sungPlace, focal, "after Escape");
  assert.equal(page.control.hidden, true);

  const passed = page.key(5, "Escape");
  assert.equal(passed.defaultPrevented, false);
  assert.equal(appEscapes, 1, "while following, Escape stays the app's");

  page.rows[9].focus();
  assert.deepEqual(page.tabStops, [9], "a line focused by a click is where Tab returns to");
  page.key(9, "PageDown");
  page.list.moveTo(page.list.scrollTop + 300);
  page.list.fire("scroll");
  assert.equal(page.control.hidden, false, "paging the list from the keyboard is reading too");
});

test("the way back keeps keyboard focus on the line being sung when it is pressed or the song arrives", async () => {
  const page = await openLyrics();
  page.play(LINES[2].time_ms);
  page.scrollBy(3 * (ROW + GAP));
  page.control.focus();
  page.control.fire("click");
  assert.equal(page.focused, 2);

  page.scrollBy(3 * (ROW + GAP));
  page.control.focus();
  for (const index of [3, 4, 5]) page.sing(index);
  assert.equal(page.control.hidden, true);
  assert.equal(page.focused, 5, "focus never rests on a hidden control");
});

test("with reduced motion the text stays still while the highlight walks, and every move is a cut", async () => {
  const page = await openLyrics({ reduced: true });
  const focal = page.place(0);
  const moves = [];
  for (const line of LINES) {
    const before = page.list.scrollTop;
    page.play(line.time_ms);
    const at = page.sungPlace;
    assert.ok(at >= 0 && at + ROW <= HEIGHT, `the line being sung is in view at ${at}`);
    if (page.list.scrollTop !== before) moves.push(page.list.scrolls.at(-1).behavior);
  }
  assert.ok(moves.length > 0, "the list still catches up");
  assert.ok(moves.length <= LINES.length / 3, `the list moved for ${moves.length} of ${LINES.length} lines`);
  assert.deepEqual([...new Set(moves)], ["instant"]);

  page.scrollBy(-100);
  const nearby = page.sungPlace;
  away(nearby, focal, "the line being sung, off its place");
  assert.ok(nearby + ROW <= HEIGHT, "and still in view");
  page.control.fire("click");
  assert.equal(page.list.scrolls.at(-1).behavior, "instant");
  near(page.sungPlace, focal, "the way back");

  page.motion.matches = false;
  page.sing(2);
  assert.equal(page.list.scrolls.at(-1).behavior, "smooth", "the setting is read live");
});

test("a shorter window keeps the same share of the list for the first, the current and the last line", async () => {
  const page = await openLyrics();
  const share = page.place(0) / HEIGHT;
  page.play(LINES[6].time_ms);

  page.resize(220);
  near(page.sungPlace, 220 * share, "the current line after the resize");
  assert.equal(page.list.scrolls.at(-1).behavior, "instant");
  page.sing(13);
  near(page.sungPlace, 220 * share, "the last line");
  page.play(0);
  near(page.place(0), 220 * share, "the first line");
  assert.ok(page.place(1) + ROW <= 220, "the line after it is in view");
});

test("the way back is named in the listener's language and announces its key", async () => {
  const page = await openLyrics({ locale: "en" });
  page.play(LINES[4].time_ms);
  page.scrollBy(-150);
  assert.equal(page.control.textContent, "Back to current line");
  assert.match(page.control.title, /Esc/);
  assert.equal(page.control.getAttribute("aria-keyshortcuts"), "Escape");
  assert.equal(page.control.tagName, "BUTTON");

  page.setLocale("ja");
  assert.equal(page.control.textContent, "現在の行へ戻る");
  assert.match(page.control.title, /Esc/);

  const tabled = await openLyrics({ tables: { ja: { lyrics_follow_return: "歌っている行へ", lyrics_follow_return_hint: "戻る (Esc)" } } });
  assert.equal(tabled.control.textContent, "歌っている行へ", "the app's own tables win once they carry the key");
  assert.equal(tabled.control.title, "戻る (Esc)");
});

test("plain lyrics keep the ordinary list and offer no way back", async () => {
  const page = await openLyrics({ plain: "La la\nla" });
  assert.equal(page.list.textContent, "La la\nla");
  assert.equal(page.list.classList.contains("lyrics-synced"), false, "no room is reserved for a line to follow");
  page.scrollBy(40);
  page.play(30_000);
  assert.equal(page.control.hidden, true);
  assert.equal(page.list.scrolls.length, 0);
});

// ---------------------------------------------------------------------------
// CSS: what only the stylesheet can promise
// ---------------------------------------------------------------------------

function cssRules(source) {
  const text = source.replace(/\/\*[\s\S]*?\*\//g, "");
  const rules = [];
  const open = [];
  let start = 0;
  for (let i = 0; i < text.length; i += 1) {
    if (text[i] === '"' || text[i] === "'") {
      const quote = text[i];
      for (i += 1; i < text.length && text[i] !== quote; i += 1) if (text[i] === "\\") i += 1;
    } else if (text[i] === "{") {
      open.push({ prelude: text.slice(start, i).trim(), bodyStart: i + 1 });
      start = i + 1;
    } else if (text[i] === "}") {
      const block = open.pop();
      if (!block.prelude.startsWith("@")) {
        rules.push({
          selectors: block.prelude.split(/,(?![^(]*\))/).map((selector) => selector.trim().replace(/\s+/g, " ")),
          body: text.slice(block.bodyStart, i),
          context: open.map((outer) => outer.prelude).join(" ")
        });
      }
      start = i + 1;
    }
  }
  return rules;
}

const declared = (rule, property) => new RegExp(`(?:^|;)\\s*${property}\\s*:\\s*([^;]+)`).exec(rule.body)?.[1].trim();
// Rules whose subject, the last compound of a selector, is a lyric row.
const styles = (rule) => rule.selectors.some((selector) => /\.lyric-item(?![\w-])[^\s>+~]*$/.test(selector.replace(/,\s+/g, ",")));
// Classes, attributes and pseudo-classes; :is(), :not() and :has() count as their first argument.
const weight = (selector) => (selector.replace(/:(?:is|not|has)\(([^,)]*)[^)]*\)/g, "$1").match(/[.[]|:(?!:)/g) ?? []).length;

test("the stylesheet gives every synced row one size and one weight, also over the older row rules", () => {
  const sheet = cssRules(readUi("styles/lyrics-focus.css"));
  const sized = sheet.filter(styles).filter((rule) => declared(rule, "font-size") || declared(rule, "font-weight"));
  assert.equal(sized.length, 1, "one rule sets the type of a row, so no state can resize it");
  assert.ok(declared(sized[0], "font-size") && declared(sized[0], "font-weight"));
  assert.equal(sized[0].context, "", "the row type does not depend on a media or container condition");

  const older = cssRules(readUi("styles/kodama.css")).filter(styles)
    .filter((rule) => declared(rule, "font-size") || declared(rule, "font-weight"));
  assert.ok(older.length >= 3, "the older rules that resize the active, past and focus-mode rows were found");
  for (const focusMode of [false, true]) {
    const inMode = (selector) => selector.includes(".lyrics-focus-on") === focusMode;
    const theirs = Math.max(...older.flatMap((rule) => rule.selectors.filter(inMode).map(weight)));
    const ours = Math.max(...sized[0].selectors.filter(inMode).map(weight));
    assert.ok(ours > theirs, `${focusMode ? "focus mode" : "the plain list"}: ${ours} must outrank ${theirs}`);
  }

  const script = readUi("js/lyrics.js");
  assert.doesNotMatch(script, /lyric-item[^{`]*\{[^}]*font-(?:size|weight)/, "lyrics.js injects no row type after the stylesheet");
});

test("the stylesheet moves nothing by itself, pads the list from the measured anchor and can hide the way back", () => {
  const css = readUi("styles/lyrics-focus.css");
  const sheet = cssRules(css);
  assert.doesNotMatch(css.replace(/\/\*[\s\S]*?\*\//g, ""), /animation|transition|@keyframes/);

  const list = sheet.find((rule) => rule.selectors.includes(".lyrics-scroller.lyrics-synced") && !rule.context);
  assert.equal(declared(list, "padding-block"), "0", "the viewport may shrink when resizing");
  const edge = (which) => sheet.find((rule) => rule.selectors.includes(`.lyrics-scroller.lyrics-synced > .lyric-item:${which}-child`));
  assert.match(declared(edge("first"), "margin-block-start"), /^var\(--lyric-lead, [\d.]+px\)$/);
  assert.match(declared(edge("last"), "margin-block-end"), /^var\(--lyric-tail, [\d.]+px\)$/);

  const shown = sheet.find((rule) => rule.selectors.includes(".lyrics-host > .lyrics-return") && !rule.context);
  const hidden = sheet.find((rule) => rule.selectors.includes(".lyrics-host > .lyrics-return[hidden]"));
  assert.ok(declared(shown, "display"), "the control sets its own display");
  assert.equal(declared(hidden, "display"), "none");
  assert.ok(sheet.indexOf(hidden) > sheet.indexOf(shown), "hiding comes after showing");
  assert.match(declared(shown, "max-width"), /^calc\(100% - \d+px\)$/, "the control never leaves a narrow panel");
});

test("a narrow panel keeps the lyrics readable and drops the badges before the controls", () => {
  const sheet = cssRules(readUi("styles/lyrics-focus.css"));
  const host = sheet.find((rule) => rule.selectors.includes(".lyrics-host"));
  assert.match(declared(host, "container"), /^lyrics-host \/ inline-size$/);

  const size = declared(sheet.find((rule) => rule.selectors.includes(".lyrics-scroller.lyrics-synced") && !rule.context), "--lyric-size");
  const [, smallest, , largest] = /clamp\((\d+)px, ([\d.]+)cqi, (\d+)px\)/.exec(size);
  assert.ok(Number(smallest) >= 16 && Number(largest) > Number(smallest), `rows shrink no further than ${smallest}px`);
  assert.match(size, /\* var\(--lyric-scale, 1\)/, "the listener's own text size still applies");

  const narrow = sheet.filter((rule) => /^@container lyrics-host \(max-width: \d+px\)$/.test(rule.context));
  const dropped = narrow.find((rule) => declared(rule, "display") === "none");
  assert.deepEqual(dropped.selectors, [".lyrics-header .tag-pill:not(.lyrics-section-pill)"]);
  assert.ok(!narrow.some((rule) => rule.selectors.some((selector) => /lyric-ctl|lyrics-return/.test(selector))), "no control is hidden");
});
