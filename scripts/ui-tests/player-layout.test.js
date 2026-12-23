"use strict";

// The YouTube player's control bar laid out by a real browser: headless Chrome opens ui/index.html over
// file:// (api.js serves its preview data there) and the bar is measured at the widths people use, with
// the crowded case from the live check (4:05 / 2:02:21, a chapter title, 1.25x and an A-B loop).
// Skipped when Chrome is not installed; CHROME_PATH points at another build.

const assert = require("node:assert/strict");
const test = require("node:test");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawn } = require("node:child_process");
const { UI } = require("./harness.js");

const CHROME = [
  process.env.CHROME_PATH,
  "C:/Program Files/Google/Chrome/Application/chrome.exe",
  "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
  "/usr/bin/google-chrome",
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
].find((candidate) => candidate && fs.existsSync(candidate));
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function openBrowser() {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), "rytm-layout-"));
  const chrome = spawn(CHROME, [
    "--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--no-first-run",
    "--allow-file-access-from-files", "--window-size=1600,1100", "about:blank"
  ], { stdio: "ignore" });
  const close = async () => {
    chrome.kill();
    await sleep(300);
    try { fs.rmSync(profile, { recursive: true, force: true }); } catch (_) {}
  };
  try {
    // A crowded machine has needed more than ten seconds to start Chrome.
    const until = async (seconds, what, read) => {
      const end = Date.now() + seconds * 1000;
      for (;;) {
        try {
          const found = await read();
          if (found) return found;
        } catch (_) {}
        if (Date.now() > end) throw new Error(`Chrome gave no ${what} within ${seconds} seconds`);
        await sleep(100);
      }
    };
    const port = await until(60, "port", () => fs.readFileSync(path.join(profile, "DevToolsActivePort"), "utf8").split("\n")[0].trim());
    const target = await until(30, "page", async () => (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find((t) => t.type === "page"));
    const ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      ws.addEventListener("open", resolve, { once: true });
      ws.addEventListener("error", reject, { once: true });
    });
    let id = 0;
    const pending = new Map();
    ws.addEventListener("message", (msg) => {
      const data = JSON.parse(msg.data);
      if (data.id && pending.has(data.id)) {
        pending.get(data.id)(data);
        pending.delete(data.id);
      }
    });
    const send = (method, params = {}) => new Promise((resolve) => {
      const callId = ++id;
      pending.set(callId, resolve);
      ws.send(JSON.stringify({ id: callId, method, params }));
    });
    const evaluate = async (expression) => {
      const res = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
      if (res.result?.exceptionDetails) throw new Error(res.result.exceptionDetails.exception?.description || "page error");
      return res.result?.result?.value;
    };
    return { send, evaluate, close: async () => { ws.close(); await close(); } };
  } catch (err) {
    await close();
    throw err;
  }
}

// Every control of the left group either sits wholly inside the visible row or is dropped whole. The time and
// the chips must also show all their text; the chapter title may end in an ellipsis.
const LEFT = ["ytPlayPauseBtn", "ytNextBtn", "ytVolumeGroup", "ytTimeDisplay", "ytRatePill", "ytAbPill", "ytCurrentChapter"];
const MEASURE = `(() => {
  const frame = document.getElementById("ytPlayerFrame").getBoundingClientRect();
  const group = document.querySelector(".yt-controls-left").getBoundingClientRect();
  const shown = (el) => el.getClientRects().length > 0 && getComputedStyle(el).display !== "none";
  const wholeText = new Set(["ytTimeDisplay", "ytRatePill", "ytAbPill"]);
  const place = (el) => {
    if (!shown(el)) return "hidden";
    const r = el.getBoundingClientRect();
    if (r.top >= group.bottom - 0.5) return "dropped";
    const textFits = !wholeText.has(el.id) || el.scrollWidth <= el.clientWidth + 1;
    return r.right <= group.right + 0.5 && textFits ? "shown" : "cut";
  };
  const left = Object.fromEntries(${JSON.stringify(LEFT)}.map((id) => [id, place(document.getElementById(id))]));
  const right = [...document.querySelectorAll(".yt-controls-right > *")].filter(shown)
    .filter((el) => { const r = el.getBoundingClientRect(); return r.right > frame.right + 0.5 || r.left < group.right - 0.5; })
    .map((el) => el.id);
  const slider = document.getElementById("ytVolumeSlider");
  return { left, clippedRight: right, sliderWidth: shown(slider) ? Math.round(slider.getBoundingClientRect().width) : 0,
    barHeight: Math.round(document.querySelector(".yt-player-bar").getBoundingClientRect().height),
    buttonHeight: Math.round(document.getElementById("ytPlayPauseBtn").getBoundingClientRect().height),
    timeFont: parseFloat(getComputedStyle(document.getElementById("ytTimeDisplay")).fontSize),
    trackHeight: parseFloat(getComputedStyle(document.querySelector(".yt-scrub-track")).height) };
})()`;

// Where keyboard focus is, and whether a sighted user can see it: inside the frame, and for the left group
// inside its one visible row.
const FOCUSED = `(() => {
  const el = document.activeElement;
  const frame = document.getElementById("ytPlayerFrame").getBoundingClientRect();
  const group = document.querySelector(".yt-controls-left");
  const row = group.getBoundingClientRect();
  const r = el.getBoundingClientRect();
  const inFrame = r.width >= 1 && r.height >= 1 && r.left >= frame.left - 0.5 && r.right <= frame.right + 0.5 &&
    r.top >= frame.top - 0.5 && r.bottom <= frame.bottom + 0.5;
  const inRow = !group.contains(el) || (r.top >= row.top - 0.5 && r.bottom <= row.bottom + 0.5 && r.right <= row.right + 0.5);
  return { id: el.id || el.className, inControls: document.getElementById("ytPlayerControls").contains(el), visible: inFrame && inRow };
})()`;

const crowded = (on) => `(() => {
  const ax = RYTM.youtubeAxis;
  ax.clearEndScreen();
  ax.currentVideo.duration_ms = 7341000;
  ax.currentVideo.chapters = [{ title: "Introduction to the series", start_ms: 0 }, { title: "Receiving Input and handling it well", start_ms: 120000 }];
  ax.previewPlaying = false;
  ax.previewPosMs = 245000;
  ax.timeRemaining = ${on};
  ax.applyPlaybackRate(${on ? 1.25 : 1});
  ax.abLoop = ${on ? "[10000, 7300000]" : "null"};
  ax.syncAbLoopUi();
  ax.updateTimelineHud();
  ax.wakePlayerControls();
  return true;
})()`;

function assertWhole(bar, where) {
  assert.equal(bar.left.ytTimeDisplay, "shown", `the time display is whole at ${where}`);
  for (const [id, place] of Object.entries(bar.left)) assert.notEqual(place, "cut", `${id} is never cut at ${where}`);
  assert.deepEqual(bar.clippedRight, [], `the right-hand buttons fit at ${where}`);
}

test("the control bar never cuts or drops the time, dropping the chapter title and chips first", { skip: !CHROME && "Chrome is not installed", timeout: 180_000 }, async () => {
  const browser = await openBrowser();
  try {
    const { send, evaluate } = browser;
    const hoverVolume = async () => {
      const mute = await evaluate(`(() => { const r = document.getElementById("ytMuteBtn").getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`);
      await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: mute.x, y: mute.y });
      await sleep(300);
    };
    const leave = async () => {
      await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 5, y: 5 });
      await sleep(250);
    };
    await send("Page.enable");
    await send("Emulation.setDeviceMetricsOverride", { width: 1600, height: 1100, deviceScaleFactor: 1, mobile: false });
    await send("Page.navigate", { url: "file:///" + path.join(UI, "index.html").replace(/\\/g, "/") });
    for (let i = 0; i < 100 && !(await evaluate("Boolean(window.RYTM?.youtubeAxis && document.getElementById('axisYoutubeBtn'))")); i++) await sleep(100);
    await evaluate(`document.getElementById("axisYoutubeBtn").click(); true`);
    await sleep(500);
    await evaluate(`RYTM.youtubeAxis.loadVideoById("rytm_01_shibuya", 30000); true`);
    for (let i = 0; i < 100 && !(await evaluate("Boolean(document.querySelector('.yt-controls-left'))")); i++) await sleep(100);

    for (const width of [390, 404, 420, 440, 480, 520, 548, 560, 600, 660, 700, 740, 1280]) {
      await evaluate(`document.querySelector(".yt-player-shell").style.width = "${width}px"; true`);
      for (const on of [false, true]) {
        await evaluate(crowded(on));
        await sleep(250);
        const bar = await evaluate(MEASURE);
        const where = `${width} px${on ? ", 1.25x with A-B and remaining time" : ""}`;
        assertWhole(bar, where);
        assert.equal(bar.sliderWidth, 0, `the volume slider stays folded until hovered at ${where}`);
        if (bar.left.ytCurrentChapter !== "shown") {
          for (const id of ["ytPlayPauseBtn", "ytNextBtn", "ytVolumeGroup"]) assert.equal(bar.left[id], "shown", `${id} stays while the chapter drops at ${where}`);
        }
        if (bar.left.ytRatePill === "dropped" || bar.left.ytAbPill === "dropped") {
          assert.notEqual(bar.left.ytCurrentChapter, "shown", `the chapter title goes before the chips at ${where}`);
        }
        await hoverVolume();
        assertWhole(await evaluate(MEASURE), `${where} with the volume slider open`);
        await leave();
      }
      if (width === 548) {
        await evaluate(crowded(false));
        await sleep(250);
        const bar = await evaluate(MEASURE);
        assert.equal(bar.left.ytCurrentChapter, "shown", "a 548 px player still has room for the chapter title");
        await hoverVolume();
        assert.equal((await evaluate(MEASURE)).sliderWidth, 64, "hovering the volume control opens the slider");
        await leave();
      }
    }

    await evaluate(`document.querySelector(".yt-player-shell").style.width = "420px"; true`);
    await evaluate(crowded(true));
    await sleep(300);
    const dropped = Object.entries((await evaluate(MEASURE)).left).filter(([, place]) => place === "dropped").map(([id]) => id);
    assert.ok(dropped.length > 0, "the crowded bar drops something at 420 px");
    await send("DOM.enable");
    await send("Accessibility.enable");
    const { root } = (await send("DOM.getDocument", { depth: 0 })).result;
    for (const id of dropped) {
      const { nodeId } = (await send("DOM.querySelector", { nodeId: root.nodeId, selector: `#${id}` })).result;
      const ax = (await send("Accessibility.getPartialAXTree", { nodeId, fetchRelatives: false })).result;
      assert.equal(ax.nodes[0]?.ignored, true, `${id} leaves the accessibility tree while it is dropped`);
    }
    await evaluate(`document.getElementById("ytPlayPauseBtn").focus(); true`);
    const stops = [];
    for (let i = 0; i < 20; i++) {
      const at = await evaluate(FOCUSED);
      if (!at.inControls) break;
      stops.push(at);
      for (const type of ["keyDown", "keyUp"]) await send("Input.dispatchKeyEvent", { type, key: "Tab", code: "Tab", windowsVirtualKeyCode: 9, nativeVirtualKeyCode: 9 });
    }
    assert.ok(stops.some((stop) => stop.id === "ytTimeDisplay"), "Tab reaches the time display");
    assert.deepEqual(stops.filter((stop) => !stop.visible).map((stop) => stop.id), [], "Tab never lands on a control that is out of sight");
    await evaluate(`document.activeElement.blur(); true`);

    const normal = await evaluate(`(() => { RYTM.youtubeAxis.clearEndScreen(); document.querySelector(".yt-player-shell").style.width = ""; return ${MEASURE}; })()`);
    // Headless Chrome refuses requestFullscreen, so the frame takes the top layer the way fullscreen does.
    await evaluate(`(() => {
      const frame = document.getElementById("ytPlayerFrame");
      frame.classList.add("is-fullscreen");
      Object.assign(frame.style, { position: "fixed", inset: "0", width: "100vw", height: "100vh", zIndex: "99999" });
      return true;
    })()`);
    for (const [width, height] of [[390, 844], [420, 900], [600, 960], [1280, 720]]) {
      await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
      for (const on of [false, true]) {
        await evaluate(crowded(on));
        await sleep(300);
        const bar = await evaluate(MEASURE);
        const where = `full screen at ${width} px${on ? ", 1.25x with A-B and remaining time" : ""}`;
        assertWhole(bar, where);
        assert.equal(bar.left.ytVolumeGroup, "shown", `the volume control stays at ${where}`);
        await hoverVolume();
        assertWhole(await evaluate(MEASURE), `${where} with the volume slider open`);
        await leave();
      }
    }
    await evaluate(crowded(true));
    await sleep(300);
    const big = await evaluate(MEASURE);
    assert.equal(big.barHeight, 54, "full screen uses a 54 px control row");
    assert.equal(big.buttonHeight, 54);
    assert.ok(big.timeFont > normal.timeFont, `larger time text (${normal.timeFont}px to ${big.timeFont}px)`);
    assert.ok(big.trackHeight > normal.trackHeight, `a thicker progress bar (${normal.trackHeight}px to ${big.trackHeight}px)`);
    assert.equal(big.left.ytTimeDisplay, "shown");
    assert.deepEqual(big.clippedRight, []);
  } finally {
    await browser.close();
  }
});
