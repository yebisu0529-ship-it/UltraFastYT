"use strict";

// The YouTube player as a viewer drives it: the real page, keys routed by app.js, pointer and touch
// sequences on a fake clock. Expected values come from youtube.com's player (wave-2 parity spec).

const assert = require("node:assert/strict");
const test = require("node:test");
const { openPage, bootPage, createServer, VIDEO, RELATED, settle } = require("./youtube-page.js");

const [B, C] = RELATED;
const playing = (page) => !page.video().paused;
const nativeSnapshot = (extra) => ({
  axis: "youtube", video_mode: "synced_native", current_video: VIDEO, duration_ms: 120_000, sync_epoch: 1, ...extra
});
// The backend switches the player to native audio sync, as the release build's default mode does.
const goNative = async (page, status = "playing", position_ms = 10_000) => {
  page.emit("state", nativeSnapshot({ status, position_ms }));
  await settle();
};
const openContextMenu = (page) => {
  page.pointer("contextmenu", page.video(), { button: 2 });
  return page.$("ytContextMenu");
};
const text = (page, id) => page.$(id).textContent;
const controlsHidden = (page) => page.frame().classList.contains("yt-controls-hidden");
const scale = (page) => page.$("ytCaptionOverlay").style["--yt-caption-scale"];
const hold = (page, init = {}) => {
  page.pointer("pointerdown", page.video(), init);
  page.advance(500);
};
const release = (page, init = {}) => {
  page.pointer("pointerup", page.video(), init);
  page.pointer("click", page.video(), init);
};

test("a click toggles 200 ms later; a fast double click only toggles fullscreen, and the next one restores the view", async () => {
  const page = openPage();
  const video = await page.watch();
  assert.equal(playing(page), true, "playing once the stream can play");

  page.click(video);
  assert.equal(page.hidden("ytBezelCircle"), false, "the bezel shows at once");
  assert.equal(text(page, "ytBezelLabel"), "Pause");
  page.advance(199);
  assert.equal(playing(page), true, "still playing at 199 ms");
  page.advance(1);
  assert.equal(playing(page), false, "paused 200 ms after the click");

  page.$("ytTheaterBtn").click();
  page.click(video);
  page.advance(68);
  page.click(video);
  assert.equal(page.hidden("ytBezelCircle"), true, "the second click hides the bezel");
  page.pointer("dblclick", video);
  await settle();
  page.advance(1000);
  assert.equal(playing(page), false, "a fast double click toggles nothing");
  assert.ok(page.doc.fullscreenElement === page.frame(), "the double click entered fullscreen");

  page.click(video);
  page.advance(68);
  page.click(video);
  page.pointer("dblclick", video);
  await settle();
  assert.equal(page.doc.fullscreenElement, null);
  assert.deepEqual(page.calls.fullscreen, ["enter", "exit"]);
  assert.equal(page.frame().classList.contains("theater"), true, "back to the theater view it left");
  assert.equal(playing(page), false);
});

test("a slow double click toggles twice and still enters fullscreen, as on YouTube", async () => {
  const page = openPage();
  const video = await page.watch();
  page.click(video);
  page.advance(250);
  assert.equal(playing(page), false, "the first click's toggle already ran");
  page.click(video);
  page.pointer("dblclick", video);
  await settle();
  assert.deepEqual(page.calls.fullscreen, ["enter"]);
  page.advance(200);
  assert.equal(playing(page), true, "the second click toggles back");
});

test("a double click counts only when both clicks land on the video, and never after a 2x hold", async () => {
  const page = openPage();
  const video = await page.watch();
  page.click(page.$("ytTimeDisplay"));
  page.click(video);
  page.pointer("dblclick", video);
  await settle();
  page.advance(1000);
  assert.deepEqual(page.calls.fullscreen, [], "the first click was on the time display");

  page.click(video);
  page.advance(100);
  hold(page);
  assert.equal(video.playbackRate, 2);
  release(page);
  page.pointer("dblclick", video);
  await settle();
  assert.deepEqual(page.calls.fullscreen, [], "a held press is not the second click");
  assert.equal(video.playbackRate, 1);
});

test("holding the video 500 ms plays at 2x with the pill, and release restores the exact rate without toggling", async () => {
  const page = openPage();
  const video = await page.watch();
  page.$("ytSettingsBtn").click();
  page.$("ytSettingsMenu").querySelector('[data-menu-nav="speed"]').click();
  const slider = page.$("ytSpeedSlider");
  slider.value = "1.15";
  page.fire(slider, "input");
  await settle();
  assert.equal(video.playbackRate, 1.15);
  page.key("Escape");
  assert.equal(page.hidden("ytSettingsMenu"), true);

  page.pointer("pointerdown", video);
  page.advance(499);
  assert.equal(video.playbackRate, 1.15, "not yet at 499 ms");
  page.advance(1);
  await settle();
  assert.equal(video.playbackRate, 2);
  assert.equal(page.hidden("ytSpeedmasterPill"), false);
  assert.equal(text(page, "ytSpeedmasterPill").trim(), "2x");
  assert.equal(controlsHidden(page), true, "the controls hide while the pill shows");
  release(page);
  page.advance(1000);
  await settle();
  assert.equal(video.playbackRate, 1.15);
  assert.equal(page.hidden("ytSpeedmasterPill"), true);
  assert.equal(playing(page), true, "the release never toggles");
  assert.deepEqual(page.calls.setVolume.filter((call) => "playback_rate" in call).map((call) => call.playback_rate), [1.15, 2, 1.15]);
});

test("holding a paused video plays it at 2x and pauses it again on release", async () => {
  const page = openPage();
  const video = await page.watch();
  page.key("k");
  assert.equal(playing(page), false);
  hold(page);
  assert.equal(playing(page), true);
  assert.equal(video.playbackRate, 2);
  release(page);
  page.advance(500);
  assert.equal(playing(page), false);
  assert.equal(video.playbackRate, 1);
});

test("a press that travels 10 px never reaches 2x but still clicks", async () => {
  const page = openPage();
  const video = await page.watch();
  page.pointer("pointerdown", video, { clientX: 100 });
  page.pointer("pointermove", video, { clientX: 109 });
  page.advance(100);
  page.pointer("pointermove", video, { clientX: 110 });
  page.advance(900);
  assert.equal(video.playbackRate, 1);
  release(page, { clientX: 110 });
  page.advance(200);
  assert.equal(playing(page), false);
});

test("a 2x hold ends on pointer cancel, blur, a hidden tab, Escape, a new video, Music, the miniplayer and the end", async () => {
  const endings = {
    pointercancel: (page) => page.pointer("pointercancel", page.video()),
    blur: (page) => page.fire(page.doc.window, "blur"),
    visibilitychange: (page) => page.fire(page.doc, "visibilitychange"),
    Escape: (page) => page.key("Escape"),
    "a new video": (page) => page.key("N", { shiftKey: true }),
    Music: (page) => page.$("axisMusicBtn").click(),
    miniplayer: (page) => page.key("i"),
    "the end": (page) => page.endVideo()
  };
  for (const [name, end] of Object.entries(endings)) {
    const page = openPage();
    const video = await page.watch();
    page.key(">");
    hold(page);
    assert.equal(video.playbackRate, 2, name);
    await end(page);
    assert.equal(video.playbackRate, 1.25, `${name} restores 1.25x`);
    assert.equal(page.hidden("ytSpeedmasterPill"), true, `${name} hides the pill`);
  }
});

test("< and > during a hold end it first and step from the restored rate", async () => {
  const page = openPage();
  const video = await page.watch();
  hold(page);
  page.key(">");
  assert.equal(video.playbackRate, 1.25);
  assert.equal(text(page, "ytBezelText"), "1.25x");
  assert.equal(page.hidden("ytSpeedmasterPill"), true);
  release(page);
  page.advance(500);
  assert.equal(video.playbackRate, 1.25, "the release after the step changes nothing");
  assert.equal(playing(page), true);
});

test("Space toggles on keyup, a 500 ms Space hold plays at 2x, and k toggles on keydown", async () => {
  const page = openPage();
  const video = await page.watch();
  assert.equal(page.key(" ").defaultPrevented, true);
  page.advance(150);
  assert.equal(playing(page), true, "nothing happens on keydown");
  page.keyup(" ");
  assert.equal(playing(page), false, "paused on keyup");
  assert.equal(text(page, "ytBezelLabel"), "Pause");

  page.key(" ");
  page.advance(250);
  page.key(" ", { repeat: true });
  page.advance(250);
  assert.equal(video.playbackRate, 2);
  assert.equal(playing(page), true, "the paused video plays during the hold");
  page.keyup(" ");
  assert.equal(video.playbackRate, 1);
  assert.equal(playing(page), false, "and pauses again when Space is released");

  page.key("k");
  assert.equal(playing(page), true, "k plays on keydown");
  assert.equal(text(page, "ytBezelLabel"), "Play");
});

test("arrows and J/L seek with a side overlay that adds up; digits, Home and End seek with no overlay", async () => {
  const page = openPage();
  const video = await page.watch();
  video.currentTime = 60;
  page.key("ArrowLeft");
  page.key("ArrowLeft");
  page.key("ArrowLeft");
  assert.equal(video.currentTime, 45);
  assert.equal(text(page, "ytSeekText"), "\u2212 15");
  assert.equal(page.$("ytSeekOverlay").dataset.side, "back");
  page.advance(1359);
  assert.equal(page.hidden("ytSeekOverlay"), false, "fade in, 1 s linger, fade out");
  page.advance(1);
  assert.equal(page.hidden("ytSeekOverlay"), true);

  page.key("l");
  assert.equal(video.currentTime, 55);
  assert.equal(text(page, "ytSeekText"), "+ 10");
  page.key("j");
  assert.equal(text(page, "ytSeekText"), "\u2212 10", "the other direction starts over");
  page.advance(2000);

  for (let step = 0; step < 4; step++) page.key(">");
  page.key("ArrowRight");
  assert.equal(video.currentTime, 55, "5 s at 2x seeks 10 s");
  assert.equal(text(page, "ytSeekText"), "+ 5");
  page.advance(2000);

  page.key("7");
  assert.equal(video.currentTime, 84);
  page.key("3", { code: "Numpad3" });
  assert.equal(video.currentTime, 36);
  page.key("5", { shiftKey: true });
  assert.equal(video.currentTime, 36, "digits with Shift are ignored");
  page.key("End");
  assert.equal(video.currentTime, 118);
  page.key("Home");
  assert.equal(video.currentTime, 0);
  page.key("ArrowLeft");
  assert.equal(page.hidden("ytSeekOverlay"), true, "no overlay when nothing was seeked");
  assert.equal(page.hidden("ytBezelCircle"), true);
});

test(", and . step one frame only while paused", async () => {
  const page = openPage();
  const video = await page.watch();
  video.currentTime = 10;
  assert.equal(page.key(".").defaultPrevented, false, "ignored while playing");
  assert.equal(video.currentTime, 10);
  page.key("k");
  page.key(".");
  assert.equal(video.currentTime, 10.033);
  page.key(",");
  page.key(",");
  assert.equal(video.currentTime, 9.967);
  assert.equal(page.hidden("ytBezelText"), true);
});

test("Up, Down and M show the level near the top, and Up while muted keeps the player muted", async () => {
  const page = openPage();
  await page.watch();
  page.key("ArrowDown");
  assert.equal(text(page, "ytBezelText"), "80%");
  assert.equal(page.hidden("ytBezelCircle"), false, "with the speaker in the circle");
  assert.equal(page.$("ytVolumeSlider").value, "80");
  page.key("m");
  assert.equal(text(page, "ytBezelText"), "0%");
  page.key("ArrowUp");
  assert.equal(text(page, "ytBezelText"), "0%");
  await settle();
  assert.deepEqual(page.calls.setVolume.at(-1), { volume: 0.85, muted: true });
  page.key("m");
  assert.equal(text(page, "ytBezelText"), "85%");
});

test("< and > step 0.25 inside 0.25x-2x; above 2x only < works", async () => {
  const page = openPage();
  const video = await page.watch();
  for (let step = 0; step < 6; step++) page.key(">");
  assert.equal(video.playbackRate, 2);
  page.key("<");
  assert.equal(video.playbackRate, 1.75);
  assert.equal(text(page, "ytBezelText"), "1.75x");
  page.key(",", { shiftKey: true });
  assert.equal(video.playbackRate, 1.5, "Shift+comma on layouts that report it that way");
  page.$("ytSettingsBtn").click();
  page.$("ytSettingsMenu").querySelector('[data-menu-nav="speed"]').click();
  page.$("ytSettingsMenu").querySelector('[data-speed-chip="3"]').click();
  page.key("Escape");
  page.key(">");
  assert.equal(video.playbackRate, 3, "> does nothing above 2x");
  page.key("<");
  assert.equal(video.playbackRate, 2);
});

test("Ctrl+arrows reach the player through app.js and jump to chapter starts; macOS uses Option", async () => {
  const page = openPage();
  const video = await page.watch();
  video.currentTime = 50;
  assert.equal(page.key("ArrowLeft", { ctrlKey: true }).defaultPrevented, true);
  assert.equal(video.currentTime, 0, "the chapter before the current one, never the current one's start");
  assert.equal(text(page, "ytSeekText"), "Intro");
  page.key("ArrowRight", { ctrlKey: true });
  assert.equal(video.currentTime, 40);
  assert.equal(text(page, "ytSeekText"), "Middle <tag>");
  assert.equal(page.key("ArrowRight", { altKey: true }).defaultPrevented, false, "Alt+Right stays Back on Windows");
  for (const [key, init] of [["r", { ctrlKey: true }], ["=", { ctrlKey: true }], ["t", { ctrlKey: true }], ["ArrowLeft", { metaKey: true }]]) {
    assert.equal(page.key(key, init).defaultPrevented, false, `${JSON.stringify(init)} ${key} stays with the browser`);
  }
  assert.equal(video.currentTime, 40);

  const mac = openPage({ platform: "MacIntel" });
  const macVideo = await mac.watch();
  macVideo.currentTime = 50;
  mac.key("ArrowRight", { altKey: true });
  assert.equal(macVideo.currentTime, 90);
  assert.equal(mac.key("ArrowLeft", { ctrlKey: true }).defaultPrevented, false);
});

test("+, = and - step the subtitle size along 50-400% without wrapping, and c shows the captions bezel", async () => {
  const page = openPage();
  await page.watch();
  page.key("+");
  assert.equal(scale(page), "1.5");
  page.key("=");
  page.key("+");
  page.key("+");
  page.key("+");
  assert.equal(scale(page), "4", "stops at 400%");
  for (let step = 0; step < 8; step++) page.key("-");
  assert.equal(scale(page), "0.5", "stops at 50%");
  page.key("c");
  assert.equal(text(page, "ytBezelLabel"), "Subtitles/closed captions on");
  page.key("c");
  assert.equal(text(page, "ytBezelLabel"), "Subtitles/closed captions off");
});

test("Shift+N plays the next pick and Shift+P goes back through the watch history", async () => {
  const page = openPage();
  await page.watch();
  page.key("N", { shiftKey: true });
  assert.equal(text(page, "ytTitleText"), B.title);
  assert.equal(text(page, "ytBezelLabel"), "Next");
  await settle(8);
  assert.deepEqual(page.calls.play, [B.id]);
  page.key("P", { shiftKey: true });
  assert.equal(text(page, "ytTitleText"), VIDEO.title);
  assert.equal(text(page, "ytBezelLabel"), "Previous");
  assert.equal(page.key("P", { shiftKey: true }).defaultPrevented, true);
  assert.equal(text(page, "ytTitleText"), VIDEO.title, "nothing older to return to");
});

test("? opens the shortcuts dialog with the player's keys, and the in-player list in fullscreen", async () => {
  const page = openPage();
  await page.watch();
  page.key("?", { shiftKey: true });
  assert.equal(page.$("shortcutsModal").classList.contains("open"), true);
  const rows = page.$("shortcutsBody").querySelectorAll(".shortcut-row").map((row) => row.children.map((cell) => cell.textContent));
  assert.deepEqual(rows.find(([label]) => label === "Back / forward 5 seconds"), ["Back / forward 5 seconds", "← / →"]);
  assert.deepEqual(rows.find(([label]) => label === "Previous / next chapter"), ["Previous / next chapter", "Ctrl+← / Ctrl+→"]);
  page.key("Escape");
  assert.equal(page.$("shortcutsModal").classList.contains("open"), false);

  page.key("f");
  await settle();
  page.key("?", { shiftKey: true });
  assert.equal(page.$("shortcutsModal").classList.contains("open"), false, "the page dialog would be off screen");
  assert.match(page.$("ytSettingsMenu").textContent, /Back \/ forward 5 seconds/);
});

test("after Music and back the player still answers Escape, chapter keys, ambient mode and Up next", async () => {
  for (const pausedFirst of [true, false]) {
    const page = openPage();
    await page.watch();
    if (pausedFirst) page.key("k");
    page.$("axisMusicBtn").click();
    await settle();
    assert.equal(page.hidden("youtubeAxisRoot"), true);
    page.$("axisYoutubeBtn").click();
    await settle();
    assert.equal(page.hidden("youtubeAxisRoot"), false);

    page.$("ytSettingsBtn").click();
    assert.equal(page.hidden("ytSettingsMenu"), false);
    page.key("Escape");
    assert.equal(page.hidden("ytSettingsMenu"), true, `Escape closes settings (paused first: ${pausedFirst})`);
    assert.equal(page.hidden("ytAmbient"), false, "ambient mode is back");
    page.video().currentTime = 10;
    page.key("ArrowRight", { ctrlKey: true });
    assert.equal(page.video().currentTime, 40, "Ctrl+Right still jumps");
    page.endVideo();
    assert.equal(page.hidden("ytAutonavOverlay"), false, "Up next still counts down");
  }
});

test("Up next counts down 8 s with the next video's details and plays it at 0", async () => {
  const page = openPage();
  await page.watch();
  page.endVideo();
  assert.equal(page.hidden("ytAutonavOverlay"), false);
  assert.equal(text(page, "ytAutonavHeader"), "Up next in 8");
  assert.equal(text(page, "ytAutonavTitle"), B.title);
  assert.match(page.$("ytAutonavOverlay").innerHTML, /src="https:\/\/i\.ytimg\.com\/b\.jpg&quot; onerror=&quot;bad"/);
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Replay");
  page.advance(1000);
  assert.equal(text(page, "ytAutonavHeader"), "Up next in 7");
  page.advance(6999);
  assert.equal(text(page, "ytTitleText"), VIDEO.title);
  page.advance(1);
  assert.equal(text(page, "ytTitleText"), B.title);
  assert.equal(page.hidden("ytAutonavOverlay"), true);
  await settle(8);
  assert.deepEqual(page.calls.ended, [VIDEO.id]);
  assert.deepEqual(page.calls.play, [B.id]);
});

test("in fullscreen the countdown is 3 s, and after Cancel the video stays ended", async () => {
  const page = openPage();
  const video = await page.watch();
  page.key("f");
  await settle();
  page.endVideo();
  assert.equal(text(page, "ytAutonavHeader"), "Up next in 3");
  page.$("ytAutonavCancel").click();
  assert.equal(page.hidden("ytAutonavOverlay"), true);
  page.advance(10_000);
  assert.equal(text(page, "ytTitleText"), VIDEO.title);
  assert.equal(video.ended, true);
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Replay");
});

test("Up next stays away for autoplay off, Loop, an A-B loop and an end-of-video sleep timer", async () => {
  const off = openPage();
  await off.watch();
  off.$("ytAutoplayBtn").click();
  assert.equal(off.$("ytAutoplayBtn").title, "Autoplay is off");
  off.endVideo();
  assert.equal(off.hidden("ytAutonavOverlay"), true, "autoplay off");

  const loop = openPage();
  const loopVideo = await loop.watch();
  loop.pointer("contextmenu", loopVideo, { button: 2 });
  loop.$("ytContextMenu").querySelector('[data-ctx-action="loop"]').click();
  loop.endVideo();
  assert.equal(loop.hidden("ytAutonavOverlay"), true, "Loop restarts instead");
  assert.equal(loopVideo.currentTime, 0);
  assert.equal(playing(loop), true);

  const ab = openPage();
  const abVideo = await ab.watch();
  ab.$("ytSettingsBtn").click();
  abVideo.currentTime = 10;
  ab.$("ytSettingsMenu").querySelector('[data-menu-action="ab"]').click();
  ab.$("ytSettingsBtn").click();
  abVideo.currentTime = 20;
  ab.$("ytSettingsMenu").querySelector('[data-menu-action="ab"]').click();
  ab.endVideo();
  assert.equal(ab.hidden("ytAutonavOverlay"), true, "A-B loop returns to A");
  assert.equal(abVideo.currentTime, 10);

  const sleep = openPage();
  await sleep.watch();
  sleep.app.applySleepTimerState({ active: true, mode: "end_of_track", remaining_ms: 0 });
  sleep.endVideo();
  sleep.app.applySleepTimerState({ active: false, mode: "off", remaining_ms: 0 });
  sleep.advance(10_000);
  assert.equal(sleep.hidden("ytAutonavOverlay"), true, "the sleep timer stopped playback here");
  assert.equal(text(sleep, "ytTitleText"), VIDEO.title);
});

test("with native audio, an end-of-video sleep timer that fires before the end state still blocks Up next", async () => {
  const snapshot = (extra) => ({
    axis: "youtube", video_mode: "synced_native", current_video: VIDEO, duration_ms: 120_000, sync_epoch: 1, ...extra
  });
  for (const timer of [true, false]) {
    const page = openPage();
    await page.watch();
    if (timer) page.app.applySleepTimerState({ active: true, mode: "end_of_track", remaining_ms: 0 });
    page.emit("state", snapshot({ status: "playing", position_ms: 119_500 }));
    if (timer) page.app.applySleepTimerState({ active: false, mode: "off", remaining_ms: 0 });
    page.emit("state", snapshot({ status: "stopped", position_ms: 120_000 }));
    assert.equal(page.hidden("ytAutonavOverlay"), timer, timer ? "the timer fired at this end" : "without it Up next shows");
  }
});

test("the next pick skips videos already in the watch history", async () => {
  const page = openPage();
  await page.watch();
  page.key("N", { shiftKey: true });
  await settle(8);
  page.endVideo();
  assert.equal(text(page, "ytAutonavTitle"), C.title, "the first video was watched, so C comes next");
});

test("touch: one tap toggles after the double-tap window; side double taps seek 10 s and further taps add up", async () => {
  const page = openPage();
  const video = await page.watch();
  video.currentTime = 60;
  page.tap(320);
  page.advance(349);
  assert.equal(playing(page), true);
  page.advance(1);
  assert.equal(playing(page), false, "the toggle waits out the 350 ms window");
  page.key("k");

  page.tap(600);
  page.advance(100);
  page.tap(600);
  assert.equal(video.currentTime, 70);
  assert.equal(text(page, "ytSeekText"), "+ 10");
  page.pointer("dblclick", video, { pointerType: "touch", clientX: 600 });
  page.advance(1000);
  assert.equal(playing(page), true, "100 ms apart: no toggle");
  assert.deepEqual(page.calls.fullscreen, [], "the browser's dblclick is ignored for touch");

  page.tap(20);
  page.advance(300);
  page.tap(20);
  assert.equal(video.currentTime, 60);
  assert.equal(text(page, "ytSeekText"), "\u2212 10");
  page.advance(1000);
  assert.equal(playing(page), true, "300 ms apart: still a double tap");

  page.advance(1000);
  page.tap(600);
  page.advance(100);
  page.tap(600);
  page.advance(100);
  page.tap(600);
  assert.equal(video.currentTime, 80);
  assert.equal(text(page, "ytSeekText"), "+ 20");
  page.advance(1000);
  assert.equal(playing(page), true, "a triple tap seeks twice and never pauses");

  page.advance(1000);
  page.tap(320);
  page.advance(100);
  page.tap(320);
  page.advance(1000);
  assert.equal(video.currentTime, 80);
  assert.equal(playing(page), true, "a double tap in the middle does nothing");
});

test("touch and pen long presses play at 2x without the context menu; a right click opens it", async () => {
  const page = openPage();
  const video = await page.watch();
  hold(page, { pointerType: "touch" });
  assert.equal(video.playbackRate, 2);
  assert.equal(page.pointer("contextmenu", video, { pointerType: "touch" }).defaultPrevented, true);
  assert.equal(page.hidden("ytContextMenu"), true);
  release(page, { pointerType: "touch" });
  page.advance(1000);
  assert.equal(video.playbackRate, 1);
  assert.equal(playing(page), true, "no toggle after the hold");

  hold(page, { pointerType: "pen" });
  page.pointer("contextmenu", video, { pointerType: "pen" });
  assert.equal(page.hidden("ytContextMenu"), true);
  release(page, { pointerType: "pen" });

  page.pointer("pointerdown", video, { button: 2 });
  page.pointer("contextmenu", video, { button: 2 });
  assert.equal(page.hidden("ytContextMenu"), false);
});

test("the context menu lists YouTube's items then the app's, and copies validated links and rounded debug info", async () => {
  const page = openPage();
  const video = await page.watch();
  const menu = () => {
    page.pointer("contextmenu", video, { button: 2 });
    return page.$("ytContextMenu");
  };
  assert.deepEqual(menu().querySelectorAll(".yt-menu-item").map((item) => item.children[0].textContent), [
    "Loop", "Miniplayer", "Copy video URL", "Copy video URL at current time", "Copy embed code", "Copy debug info",
    "Stats for nerds", "Play in Music", "Picture-in-picture"
  ]);
  menu().querySelector('[data-ctx-action="copy-embed"]').click();
  await settle();
  assert.match(page.calls.copies.at(-1), /^<iframe [^>]*src="https:\/\/www\.youtube\.com\/embed\/aaaaaaaaaaa"[^>]*allowfullscreen><\/iframe>$/);

  page.$("ytVolumeSlider").value = "55";
  page.fire(page.$("ytVolumeSlider"), "input");
  page.$("ytSettingsBtn").click();
  page.$("ytSettingsMenu").querySelector('[data-menu-nav="speed"]').click();
  page.$("ytSpeedSlider").value = "1.15";
  page.fire(page.$("ytSpeedSlider"), "input");
  page.key("Escape");
  menu().querySelector('[data-ctx-action="copy-debug"]').click();
  await settle();
  const info = JSON.parse(page.calls.copies.at(-1));
  assert.deepEqual([info.speed, info.volume, info.videoId], [1.15, 0.55, VIDEO.id]);
});

test("settings lead with YouTube's rows, and the speed panel steps 0.05 with presets up to 3x", async () => {
  const page = openPage();
  const video = await page.watch();
  page.$("ytSettingsBtn").click();
  const menu = page.$("ytSettingsMenu");
  assert.deepEqual(menu.querySelectorAll(".yt-menu-item").slice(0, 5).map((row) => row.children[0].textContent),
    ["Ambient mode", "Subtitles/CC", "Sleep timer", "Playback speed", "Quality"]);
  menu.querySelector('[data-menu-nav="speed"]').click();
  const slider = page.$("ytSpeedSlider");
  assert.deepEqual(["min", "max", "step"].map((name) => slider.getAttribute(name)), ["0.25", "2", "0.05"]);
  assert.equal(text(page, "ytSpeedReadout"), "1.00x");
  assert.deepEqual(menu.querySelectorAll("[data-speed-chip]").map((chip) => chip.children[0].textContent), ["1.0", "1.25", "1.5", "2.0", "3.0"]);
  assert.equal(menu.querySelector('[data-speed-chip="1"]').textContent, "1.0Normal");
  menu.querySelector('[data-speed-step="1"]').click();
  assert.equal(text(page, "ytSpeedReadout"), "1.05x");
  menu.querySelector('[data-speed-step="-1"]').click();
  menu.querySelector('[data-speed-step="-1"]').click();
  assert.equal(video.playbackRate, 0.95);
  menu.querySelector('[data-speed-chip="3"]').click();
  assert.equal(text(page, "ytSpeedReadout"), "3.00x");
  assert.equal(menu.querySelector('[data-speed-step="1"]').disabled, true);
  assert.equal(menu.querySelector('[data-speed-chip="3"]').getAttribute("aria-pressed"), "true");
  assert.ok(page.$("ytSpeedSlider") === slider, "updates never replace the slider being dragged");
});

test("Sleep timer offers YouTube's choices and drives the app's sleep timer", async () => {
  const page = openPage();
  await page.watch();
  page.$("ytSettingsBtn").click();
  const menu = page.$("ytSettingsMenu");
  menu.querySelector('[data-menu-nav="sleep"]').click();
  assert.deepEqual(menu.querySelectorAll("[data-menu-sleep]").map((row) => row.children[0].textContent),
    ["Off", "10 minutes", "15 minutes", "20 minutes", "30 minutes", "45 minutes", "60 minutes", "End of video"]);
  assert.match(menu.querySelector('[data-menu-sleep="end"]').textContent, /2 min/);
  menu.querySelector('[data-menu-sleep="20"]').click();
  await settle();
  assert.deepEqual(page.calls.sleep, [{ mode: "countdown", minutes: 20 }]);
  assert.equal(page.hidden("ytSettingsMenu"), true);
  page.$("ytSettingsBtn").click();
  assert.match(menu.querySelector('[data-menu-nav="sleep"]').textContent, /20 min/);
  menu.querySelector('[data-menu-nav="sleep"]').click();
  assert.equal(menu.querySelector('[data-menu-sleep="20"]').getAttribute("aria-checked"), "true");
  menu.querySelector('[data-menu-sleep="end"]').click();
  await settle();
  assert.deepEqual(page.calls.sleep.at(-1), { mode: "end_of_track" });
});

test("Subtitles/CC holds the font size ladder", async () => {
  const page = openPage();
  await page.watch();
  page.$("ytSettingsBtn").click();
  const menu = page.$("ytSettingsMenu");
  menu.querySelector('[data-menu-nav="captions"]').click();
  assert.deepEqual(menu.querySelectorAll(".yt-menu-item").map((row) => row.children[0].textContent), ["Off", "English", "Font size"]);
  menu.querySelector('[data-menu-nav="caption-size"]').click();
  assert.deepEqual(menu.querySelectorAll("[data-menu-caption-size]").map((row) => row.children[0].textContent),
    ["50%", "75%", "100%", "150%", "200%", "300%", "400%"]);
  menu.querySelector('[data-menu-caption-size="200"]').click();
  assert.equal(scale(page), "2");
  assert.ok(menu.querySelector('[data-menu-nav="caption-size"]'), "back on the Subtitles/CC page");
});

test("autoplay starts on, and autoplay, ambient mode and subtitle size survive a restart", async () => {
  const store = new Map();
  const first = openPage({ store });
  await first.watch();
  assert.equal(first.$("ytAutoplayBtn").getAttribute("aria-pressed"), "true");
  assert.equal(first.$("ytAutoplayBtn").title, "Autoplay is on");
  first.$("ytAutoplayBtn").click();
  first.key("+");
  first.$("ytSettingsBtn").click();
  first.$("ytSettingsMenu").querySelector('[data-menu-action="ambient"]').click();
  assert.equal(first.hidden("ytAmbient"), true);

  const second = openPage({ store });
  await second.watch();
  assert.equal(second.$("ytAutoplayBtn").title, "Autoplay is off");
  assert.equal(scale(second), "1.5");
  assert.equal(second.hidden("ytAmbient"), true);
});

test("the server's player preferences win over this origin's storage, and every change is saved back", async () => {
  const store = new Map([["rytm_youtube_player", JSON.stringify({ autoplay: true, ambient: true, captionSize: 100 })]]);
  const page = openPage({ store });
  page.app.state.config = { cinema: { autoplay: false, caption_size_percent: 300, ambient_mode: false } };
  page.player.setConfig(page.app.state.config);
  await page.watch();
  assert.equal(page.$("ytAutoplayBtn").title, "Autoplay is off");
  assert.equal(scale(page), "3");
  assert.equal(page.hidden("ytAmbient"), true);
  page.$("ytAutoplayBtn").click();
  await settle(8);
  assert.deepEqual(page.calls.settings.at(-1).cinema, { autoplay: true, ambient_mode: false, caption_size_percent: 300 });
});

test("ambient glow stays around the player on dark themes and stops for light themes and reduced motion", async () => {
  const page = openPage();
  await page.watch();
  assert.equal(page.hidden("ytAmbient"), false);
  const shell = page.$("ytAmbient").parentNode;
  assert.equal(shell.classList.contains("yt-player-shell"), true);
  assert.equal(shell.querySelector(".yt-watch-meta"), null, "nothing below the player shares the glow box");
  assert.equal(page.runFrames(), 1, "the glow loop keeps going");
  page.media("(prefers-reduced-motion: reduce)").change(true);
  assert.equal(page.hidden("ytAmbient"), true);
  assert.equal(page.runFrames(), 0, "and stops under reduced motion");
  page.media("(prefers-reduced-motion: reduce)").change(false);
  assert.equal(page.runFrames(), 1);
  page.rytm.themes.applyThemeVisual("kyoto-washi");
  assert.equal(page.hidden("ytAmbient"), true, "a light theme turns it off");
  assert.equal(page.runFrames(), 0);

  const light = openPage({ theme: "swiss-gallery" });
  await light.watch();
  assert.equal(light.hidden("ytAmbient"), true);
});

test("paused ambient glow pauses while hidden and samples once when visibility returns", async () => {
  const page = openPage();
  const video = await page.watch();
  const drawn = [];
  page.$("ytGlowCanvas").getContext = () => ({
    globalAlpha: 1,
    drawImage: () => drawn.push(video.currentTime)
  });

  video.pause();
  page.doc.hidden = true;
  page.fire(page.doc, "visibilitychange");
  assert.equal(page.runFrames(), 0, "hidden tab cancels ambient sampling");

  video.currentTime = 42;
  page.doc.hidden = false;
  page.fire(page.doc, "visibilitychange");
  assert.equal(page.runFrames(), 0, "paused sample runs once without rescheduling");
  assert.deepEqual(drawn, [42], "visibility return refreshes the paused glow sample");

  page.fire(page.doc, "visibilitychange");
  assert.equal(page.runFrames(), 0);
  assert.deepEqual(drawn, [42], "unchanged paused frame is not resampled");
});

test("the wheel over the volume control moves about 10% per notch and adds up 4 px touchpad deltas", async () => {
  const page = openPage();
  const video = await page.watch();
  const wheel = (deltaY, deltaMode = 0) => page.fire(page.$("ytVolumeGroup"), "wheel", { deltaY, deltaX: 0, deltaMode });
  assert.equal(wheel(-100).defaultPrevented, true);
  assert.equal(page.$("ytVolumeSlider").value, "95");
  wheel(100);
  for (let burst = 0; burst < 25; burst++) wheel(4);
  assert.equal(page.$("ytVolumeSlider").value, "75");
  await settle();
  const levels = page.calls.setVolume.filter((call) => "volume" in call);
  assert.equal(levels.at(-1).volume, 0.75);
  assert.ok(levels.length <= 3, `requests are coalesced (${levels.length})`);
  wheel(1, 1);
  assert.equal(page.$("ytVolumeSlider").value, "65", "a line-mode notch is 10%");
  page.key("m");
  wheel(-100);
  await settle();
  assert.deepEqual(page.calls.setVolume.at(-1), { volume: 0.75, muted: true });
  const overVideo = page.fire(video, "wheel", { deltaY: -100, deltaX: 0, deltaMode: 0 });
  assert.equal(overVideo.defaultPrevented, false, "the wheel over the video scrolls the page");
});

test("clicking the time switches between elapsed and remaining", async () => {
  const page = openPage();
  const video = await page.watch();
  video.currentTime = 50;
  page.fire(video, "timeupdate");
  assert.equal(text(page, "ytTimeDisplay"), "0:50 / 2:00");
  page.$("ytTimeDisplay").click();
  assert.equal(text(page, "ytTimeDisplay"), "-1:10 / 2:00");
  page.$("ytTimeDisplay").click();
  assert.equal(text(page, "ytTimeDisplay"), "0:50 / 2:00");
});

test("controls hide 3 s after input while playing or paused after playing, except over the controls or with a menu open", async () => {
  const page = openPage();
  const video = await page.watch();
  page.pointer("pointermove", video);
  page.advance(2999);
  assert.equal(controlsHidden(page), false);
  page.advance(1);
  assert.equal(controlsHidden(page), true);
  page.key("ArrowUp");
  assert.equal(controlsHidden(page), false, "a key brings them back");
  page.key("k");
  page.advance(3000);
  assert.equal(controlsHidden(page), true, "paused after playing hides too");
  page.pointer("pointerenter", page.$("ytPlayerControls"));
  page.advance(10_000);
  assert.equal(controlsHidden(page), false, "never with the pointer over the controls");
  page.pointer("pointerleave", page.$("ytPlayerControls"));
  page.$("ytSettingsBtn").click();
  page.advance(10_000);
  assert.equal(controlsHidden(page), false, "never with a menu open");
  page.key("Escape");
  page.pointer("mouseleave", page.frame());
  assert.equal(controlsHidden(page), true, "leaving the player hides them at once");
});

test("the chapter title opens a list that seeks and closes with Escape or a click on the video", async () => {
  const page = openPage();
  const video = await page.watch();
  video.currentTime = 50;
  page.fire(video, "timeupdate");
  assert.equal(text(page, "ytCurrentChapter"), "Middle <tag>");
  page.$("ytCurrentChapter").click();
  const popover = page.$("ytChaptersPopover");
  assert.equal(page.hidden("ytChaptersPopover"), false);
  assert.match(popover.innerHTML, /Middle &lt;tag&gt;/);
  assert.equal(popover.querySelector('[data-yt-chapter="1"]').getAttribute("aria-current"), "true");
  popover.querySelector('[data-yt-chapter="2"]').click();
  assert.equal(video.currentTime, 90);
  assert.equal(page.hidden("ytChaptersPopover"), true);
  page.$("ytCurrentChapter").click();
  assert.equal(page.key("Escape").defaultPrevented, true);
  assert.equal(page.hidden("ytChaptersPopover"), true);
  page.$("ytCurrentChapter").click();
  page.click(video);
  page.advance(500);
  assert.equal(page.hidden("ytChaptersPopover"), true);
  assert.equal(playing(page), true, "the dismissing click does not toggle");
});

test("i and the Miniplayer button move the video to the corner over the home feed and back", async () => {
  const page = openPage();
  const video = await page.watch();
  page.key("i");
  assert.equal(page.hidden("cornerMiniCinema"), false);
  assert.equal(video.parentNode.id, "cornerMiniVideoSlot");
  assert.equal(page.hidden("ytCinemaContainer"), true, "YouTube shows its home feed meanwhile");
  page.key("i");
  assert.equal(page.hidden("cornerMiniCinema"), true);
  assert.equal(video.parentNode.id, "ytPlayerFrame");
  page.$("ytMiniplayerBtn").click();
  assert.equal(video.parentNode.id, "cornerMiniVideoSlot");
  page.$("cornerMiniExpandBtn").click();
  assert.equal(video.parentNode.id, "ytPlayerFrame");
  assert.equal(page.hidden("ytCinemaContainer"), false);
});

test("picking a video from the home feed behind the miniplayer expands it with the new video", async () => {
  const page = openPage();
  await page.watch();
  page.key("i");
  await settle(8);
  page.$("ytTabContainer").querySelector('[data-vid-id="ccccccccccc"] .media-card-trigger').click();
  await settle(8);
  assert.equal(page.hidden("cornerMiniCinema"), true);
  assert.equal(page.video().parentNode.id, "ytPlayerFrame", "the new stream binds in the full player");
  assert.equal(page.video().dataset.videoId, C.id);
  assert.equal(text(page, "ytTitleText"), C.title);
});

test("Japanese labels cover the new controls", async () => {
  const page = openPage({ locale: "ja" });
  const video = await page.watch();
  assert.equal(page.$("ytAutoplayBtn").title, "自動再生はオンです");
  assert.equal(page.$("ytMiniplayerBtn").title, "ミニプレイヤー (I)");
  page.click(video);
  assert.equal(text(page, "ytBezelLabel"), "一時停止");
  page.$("ytSettingsBtn").click();
  page.$("ytSettingsMenu").querySelector('[data-menu-nav="sleep"]').click();
  assert.equal(page.$("ytSettingsMenu").querySelector('[data-menu-sleep="20"]').children[0].textContent, "20 分");
  page.key("Escape");
  page.advance(1000);
  page.endVideo();
  assert.equal(text(page, "ytAutonavHeader"), "8秒後に次の動画を再生");
});

test("native audio: a 2x hold on a paused video released before the backend resumes still ends paused", async () => {
  const page = openPage();
  const video = await page.watch();
  await goNative(page, "paused");
  assert.equal(playing(page), false);
  const resume = page.gate("resume");
  const pause = page.gate("pause");
  page.pointer("pointerdown", video);
  page.advance(505);
  assert.equal(resume.called, true, "the hold asked the backend to play");
  release(page);
  await settle();
  resume.resolve(nativeSnapshot({ status: "playing", position_ms: 10_000 }));
  pause.resolve(nativeSnapshot({ status: "paused", position_ms: 10_100 }));
  await settle(8);
  page.advance(1000);
  await settle(8);
  assert.equal(pause.called, true, "the release asked the backend to pause again");
  assert.deepEqual([page.calls.resume.length, page.calls.pause.length], [1, 1]);
  assert.equal(playing(page), false, "the video stays paused");
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Play (K)");
});

test("native audio: a click pauses the element once, though frames sent before the pause arrive late", async () => {
  const page = openPage();
  const video = await page.watch();
  await goNative(page, "playing");
  const events = [];
  for (const type of ["play", "pause"]) video.addEventListener(type, () => events.push(type));
  const pause = page.gate("pause");
  page.click(video);
  page.advance(200);
  assert.equal(pause.called, true);
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Play (K)", "the button follows the click at once");
  page.emit("video_sync", { media_id: VIDEO.id, sync_epoch: 1, seq: 5, media_pts_ms: 10_300, rate: 1, running: true });
  page.emit("state", nativeSnapshot({ status: "playing", position_ms: 10_300 }));
  page.advance(600);
  pause.resolve(nativeSnapshot({ status: "paused", position_ms: 10_350 }));
  await settle(8);
  page.emit("video_sync", { media_id: VIDEO.id, sync_epoch: 1, seq: 6, media_pts_ms: 10_350, rate: 1, running: false });
  page.advance(600);
  assert.deepEqual(events, ["pause"]);
  assert.equal(playing(page), false);
});

test("a touch tap just before the end never replays the video after Cancel", async () => {
  const page = openPage();
  const video = await page.watch();
  page.tap(320);
  page.advance(100);
  page.endVideo();
  assert.equal(page.hidden("ytAutonavOverlay"), false);
  page.$("ytAutonavCancel").click();
  page.advance(1000);
  assert.equal(video.ended, true, "still ended");
  assert.equal(playing(page), false);
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Replay");
});

test("search results end a 2x hold and stop ambient sampling; a channel page cancels Up next", async () => {
  const page = openPage();
  const video = await page.watch();
  page.key(" ");
  page.advance(500);
  assert.equal(video.playbackRate, 2);
  page.$("ytSearchInput").value = "lofi";
  page.fire(page.$("ytSearchForm"), "submit");
  await settle(8);
  assert.equal(page.hidden("ytTabContainer"), false, "the results show");
  assert.equal(video.playbackRate, 1, "the hold ended");
  assert.equal(page.hidden("ytSpeedmasterPill"), true);
  assert.equal(page.runFrames(), 0, "no ambient sampling behind the results");
  page.keyup(" ");
  assert.equal(playing(page), true, "the Space release does not toggle");

  const channel = openPage();
  await channel.watch();
  channel.endVideo();
  assert.equal(channel.hidden("ytAutonavOverlay"), false);
  channel.$("ytOpenChannelBtn").click();
  await settle(8);
  channel.$("ytBackCinemaBtn").click();
  channel.advance(10_000);
  await settle(8);
  assert.equal(text(channel, "ytTitleText"), VIDEO.title, "the countdown ended when the channel opened");
  assert.deepEqual(channel.calls.play, []);
});

test("a failed settings save rolls back to the last saved settings, not to those before an earlier save", async () => {
  const page = await bootPage({ axis: "youtube" });
  await page.watch();
  const first = page.gate("putSettings");
  const second = page.gate("putSettings");
  page.$("ytAutoplayBtn").click();
  page.key("+");
  await settle(8);
  assert.equal(second.called, false, "saves are serialized");
  first.resolve();
  await settle(8);
  assert.equal(second.called, true);
  second.reject(new Error("offline"));
  await settle(8);
  page.$("ytHideShortsBtn").click();
  await settle(8);
  assert.equal(page.calls.settings.at(-1).hide_shorts, false);
  assert.equal(page.calls.settings.at(-1).cinema?.autoplay, false, "the saved autoplay choice survives the rollback");
  assert.equal(page.server.settings.cinema?.autoplay, false);
});

test("a fresh origin boots with the player preferences the server saved", async () => {
  const server = createServer();
  const first = await bootPage({ server, axis: "youtube" });
  await first.watch();
  first.$("ytAutoplayBtn").click();
  first.key("+");
  await settle(8);
  const second = await bootPage({ server, axis: "youtube", store: new Map() });
  await second.watch();
  assert.equal(second.$("ytAutoplayBtn").title, "Autoplay is off");
  assert.equal(scale(second), "1.5");
});

test("native audio: a failed 2x restore is retried, so a stale 2x snapshot cannot keep the video at 2x", async () => {
  const page = openPage();
  await page.watch();
  await goNative(page, "playing");
  hold(page);
  await settle();
  assert.equal(text(page, "ytRatePill"), "2x");
  const restore = page.gate("setVolume");
  release(page);
  await settle();
  assert.deepEqual(restore.args, [{ playback_rate: 1 }]);
  restore.reject(new Error("busy"));
  await settle();
  page.emit("state", nativeSnapshot({ status: "playing", position_ms: 10_600, playback_rate: 2 }));
  assert.equal(page.hidden("ytRatePill"), true, "the stale 2x snapshot does not win");
  page.advance(250);
  await settle();
  assert.deepEqual(page.calls.setVolume.at(-1), { playback_rate: 1 }, "the restore is sent again");
  page.emit("state", nativeSnapshot({ status: "playing", position_ms: 10_900, playback_rate: 1 }));
  assert.equal(page.hidden("ytRatePill"), true);

  const moved = openPage();
  await moved.watch();
  await goNative(moved, "playing");
  hold(moved);
  await settle();
  const stale = moved.gate("setVolume");
  release(moved);
  await settle();
  moved.key("N", { shiftKey: true });
  stale.reject(new Error("busy"));
  await settle(8);
  moved.advance(2000);
  await settle(8);
  assert.equal(moved.calls.setVolume.filter((call) => call.playback_rate === 1).length, 0, "no retry once another video loads");
});

test("native audio: Loop restarts once when the backend stops at the end, however many end signals follow", async () => {
  const page = openPage();
  await page.watch();
  await goNative(page, "playing", 100_000);
  openContextMenu(page).querySelector('[data-ctx-action="loop"]').click();
  const resume = page.gate("resume");
  page.emit("state", nativeSnapshot({ status: "stopped", position_ms: 120_000 }));
  page.endVideo();
  page.emit("state", nativeSnapshot({ status: "stopped", position_ms: 120_000 }));
  await settle();
  assert.equal(resume.called, true, "the backend reopens a video stopped at its end from the start");
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Pause (K)");
  resume.resolve(nativeSnapshot({ status: "playing", position_ms: 0 }));
  await settle(8);
  page.advance(1000);
  assert.equal(page.calls.resume.length, 1, "one restart");
  assert.deepEqual(page.calls.ended, [], "a loop is not an end");
  assert.equal(page.hidden("ytAutonavOverlay"), true);
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Pause (K)");
  assert.equal(playing(page), true);
});

test("an end-of-video sleep timer wins over Loop: the video stops at its end and the backend hears about it", async () => {
  const page = openPage();
  const video = await page.watch();
  openContextMenu(page).querySelector('[data-ctx-action="loop"]').click();
  page.$("ytSettingsBtn").click();
  page.$("ytSettingsMenu").querySelector('[data-menu-nav="sleep"]').click();
  page.$("ytSettingsMenu").querySelector('[data-menu-sleep="end"]').click();
  await settle(8);
  page.endVideo();
  await settle(8);
  assert.deepEqual(page.calls.ended, [VIDEO.id], "reported, so the backend fires the timer");
  assert.equal(video.currentTime, 120, "not restarted");
  assert.equal(playing(page), false);
  assert.equal(page.hidden("ytAutonavOverlay"), true);
});

test("a second hold while one already plays 2x never toggles, from the mouse or from Space", async () => {
  const page = openPage();
  const video = await page.watch();
  page.key(" ");
  page.advance(500);
  assert.equal(video.playbackRate, 2);
  hold(page);
  release(page);
  page.advance(1000);
  assert.equal(playing(page), true, "the mouse release does not toggle");
  assert.equal(video.playbackRate, 2, "Space still holds");
  page.keyup(" ");
  assert.equal(video.playbackRate, 1);
  assert.equal(playing(page), true);

  hold(page);
  page.key(" ");
  page.advance(500);
  page.keyup(" ");
  page.advance(1000);
  assert.equal(playing(page), true, "the Space release does not toggle");
  assert.equal(video.playbackRate, 2, "the mouse still holds");
  release(page);
  assert.equal(video.playbackRate, 1);
});

test("earlier mouse clicks never pair with a touch double tap's dblclick", async () => {
  const page = openPage();
  const video = await page.watch();
  video.currentTime = 60;
  page.click(video);
  page.advance(3000);
  page.click(video);
  page.advance(3000);
  assert.equal(playing(page), true);
  page.tap(600);
  page.advance(100);
  page.tap(600);
  page.fire(video, "dblclick", { clientX: 600, button: 0 });
  await settle();
  assert.equal(video.currentTime, 70, "the double tap seeks");
  assert.deepEqual(page.calls.fullscreen, [], "and stays out of fullscreen");
});

test("a press dragged out of the player never reaches 2x, and a held button keeps the controls up", async () => {
  const page = openPage();
  const video = await page.watch();
  page.pointer("pointerdown", video, { clientX: 630, clientY: 180 });
  page.pointer("pointermove", page.doc.body, { clientX: 650, clientY: 180 });
  page.advance(600);
  assert.equal(video.playbackRate, 1, "moved 20 px, outside the frame");
  page.pointer("pointerup", page.doc.body, { clientX: 650, clientY: 180 });

  page.pointer("pointerdown", video, { clientX: 100, clientY: 100 });
  page.pointer("pointermove", video, { clientX: 115, clientY: 100 });
  page.advance(5000);
  assert.equal(controlsHidden(page), false, "the button is still down");
  release(page, { clientX: 115, clientY: 100 });
  page.advance(2999);
  assert.equal(controlsHidden(page), false);
  page.advance(201);
  assert.equal(controlsHidden(page), true, "the idle clock starts at the release");
});

test("Space pressed before the search box takes focus neither holds nor toggles there", async () => {
  const page = openPage();
  const video = await page.watch();
  const input = page.$("ytSearchInput");
  page.key(" ");
  input.focus();
  page.advance(600);
  assert.equal(video.playbackRate, 1, "no 2x while typing");
  page.keyup(" ", { isComposing: true });
  page.advance(500);
  assert.equal(playing(page), true, "no toggle");

  input.blur();
  page.key(" ");
  page.advance(500);
  assert.equal(video.playbackRate, 2);
  input.focus();
  page.keyup(" ");
  assert.equal(video.playbackRate, 1, "the release still ends the hold");
  assert.equal(playing(page), true);
});

test("the speed panel's minus during a Space hold steps from the restored rate", async () => {
  const page = openPage();
  const video = await page.watch();
  page.key(">");
  page.$("ytSettingsBtn").click();
  page.$("ytSettingsMenu").querySelector('[data-menu-nav="speed"]').click();
  page.key(" ");
  page.advance(500);
  assert.equal(video.playbackRate, 2);
  page.$("ytSettingsMenu").querySelector('[data-speed-step="-1"]').click();
  assert.equal(video.playbackRate, 1.2);
  assert.equal(text(page, "ytSpeedReadout"), "1.20x");
  page.keyup(" ");
  assert.equal(video.playbackRate, 1.2);
});

test("with every related video watched, nothing plays next", async () => {
  const page = openPage();
  await page.watch();
  page.key("N", { shiftKey: true });
  await settle(8);
  page.key("N", { shiftKey: true });
  await settle(8);
  assert.equal(text(page, "ytTitleText"), C.title);
  page.endVideo();
  assert.equal(page.hidden("ytAutonavOverlay"), true, "the first two were both watched");
  assert.equal(page.$("ytNextBtn").disabled, true);
});

test("/ focuses the YouTube search box on the YouTube axis and keeps the palette on Music", async () => {
  const page = openPage();
  await page.watch();
  let opened = 0;
  page.rytm.commandPalette.open = () => { opened += 1; };
  assert.equal(page.key("/").defaultPrevented, true);
  assert.ok(page.doc.activeElement === page.$("ytSearchInput"), "the search box has focus");
  assert.equal(opened, 0);
  page.$("ytSearchInput").blur();
  page.$("axisMusicBtn").click();
  await settle();
  page.key("/");
  assert.equal(opened, 1, "Music opens the command palette");
});

test("the wheel moves the volume slider even while the slider has focus", async () => {
  const page = openPage();
  await page.watch();
  const slider = page.$("ytVolumeSlider");
  slider.focus();
  assert.equal(page.fire(slider, "wheel", { deltaY: 100, deltaX: 0, deltaMode: 0 }).defaultPrevented, true);
  assert.equal(slider.value, "75");
  await settle();
  assert.equal(page.calls.setVolume.at(-1).volume, 0.75);
});

test("Escape closes an open player menu first, during a 2x hold and with focus in the search box", async () => {
  const page = openPage();
  const video = await page.watch();
  page.key(" ");
  page.advance(500);
  assert.equal(video.playbackRate, 2);
  openContextMenu(page);
  assert.equal(page.hidden("ytContextMenu"), false);
  assert.equal(page.key("Escape").defaultPrevented, true);
  assert.equal(page.hidden("ytContextMenu"), true, "one Escape closes the menu");
  assert.equal(video.playbackRate, 1, "and ends the hold under it");
  page.keyup(" ");
  assert.equal(playing(page), true);

  openContextMenu(page);
  page.$("ytSearchInput").focus();
  page.key("Escape");
  assert.equal(page.hidden("ytContextMenu"), true, "whatever has focus");
});

test("a video that ends with nothing counting down shows more videos to pick from", async () => {
  const page = openPage();
  await page.watch();
  page.$("ytAutoplayBtn").click();
  page.endVideo();
  const region = page.$("ytMoreVideos");
  assert.equal(page.hidden("ytMoreVideos"), false, "autoplay off");
  assert.equal(region.dataset.mode, "endscreen");
  assert.deepEqual(region.querySelectorAll("[data-more-video]").map((tile) => tile.dataset.moreVideo), [B.id, C.id]);
  assert.match(region.innerHTML, /Second &lt;i&gt;clip&lt;\/i&gt;/);
  assert.match(region.innerHTML, /src="https:\/\/i\.ytimg\.com\/b\.jpg&quot; onerror=&quot;bad"/);
  assert.equal(region.querySelector(".yt-more-heading").textContent, "More videos");
  page.click(region.querySelector(`[data-more-video="${C.id}"]`));
  await settle(8);
  assert.equal(text(page, "ytTitleText"), C.title);
  assert.equal(page.hidden("ytMoreVideos"), true);
  assert.deepEqual(page.calls.play, [C.id]);

  const cancelled = openPage({ locale: "ja" });
  await cancelled.watch();
  cancelled.endVideo();
  assert.equal(cancelled.hidden("ytMoreVideos"), true, "not while Up next counts down");
  cancelled.$("ytAutonavCancel").click();
  assert.equal(cancelled.hidden("ytMoreVideos"), false, "after Cancel");
  assert.equal(cancelled.$("ytMoreVideos").querySelector(".yt-more-heading").textContent, "他の動画");
  cancelled.$("ytPlayPauseBtn").click();
  assert.equal(cancelled.hidden("ytMoreVideos"), true, "Replay puts them away");

  const looping = openPage();
  const loopVideo = await looping.watch();
  openContextMenu(looping).querySelector('[data-ctx-action="loop"]').click();
  looping.$("ytAutoplayBtn").click();
  looping.endVideo();
  assert.equal(looping.hidden("ytMoreVideos"), true, "a loop is not an end");
  assert.equal(loopVideo.currentTime, 0);
});

test("in fullscreen the wheel pulls more videos up over the video, and up from the top of the list puts them away", async () => {
  const page = openPage();
  const video = await page.watch();
  const wheel = (target, deltaY) => page.fire(target, "wheel", { deltaY, deltaX: 0, deltaMode: 0 });
  assert.equal(wheel(video, 100).defaultPrevented, false, "the normal view leaves the wheel to the page");
  assert.equal(page.hidden("ytMoreVideos"), true);
  page.key("f");
  await settle();
  assert.equal(wheel(video, 100).defaultPrevented, true);
  const region = page.$("ytMoreVideos");
  assert.equal(page.hidden("ytMoreVideos"), false);
  assert.equal(region.dataset.mode, "drawer");
  assert.equal(playing(page), true, "the video plays on under the list");
  page.advance(5000);
  assert.equal(controlsHidden(page), false, "the controls stay while the list is out");
  region.scrollTop = 120;
  wheel(region.querySelector("[data-more-video]"), -100);
  assert.equal(page.hidden("ytMoreVideos"), false, "scrolling back up the list keeps it");
  region.scrollTop = 0;
  wheel(region.querySelector("[data-more-video]"), -100);
  assert.equal(page.hidden("ytMoreVideos"), true, "up from the top puts it away");
  wheel(video, 100);
  assert.equal(page.hidden("ytMoreVideos"), false);
  page.key("f");
  await settle();
  assert.equal(page.hidden("ytMoreVideos"), true, "leaving fullscreen puts it away");
  page.key("f");
  await settle();
  assert.equal(page.hidden("ytMoreVideos"), true, "and it stays away on the way back");
});

test("native audio: a refused pause, speed or volume change is not retried once Music takes playback over", async () => {
  const page = openPage();
  await page.watch();
  await goNative(page, "playing");
  const pause = page.gate("pause");
  page.key("k");
  assert.equal(pause.called, true);
  const rate = page.gate("setVolume");
  const level = page.gate("setVolume");
  page.key(">");
  page.key("ArrowDown");
  await settle();
  assert.deepEqual([rate.args, level.args], [[{ playback_rate: 1.25 }], [{ volume: 0.8, muted: false }]]);
  pause.reject(new Error("busy"));
  rate.reject(new Error("busy"));
  level.reject(new Error("busy"));
  await settle();
  page.$("axisMusicBtn").click();
  await settle(8);
  for (let i = 0; i < 4; i++) {
    page.advance(1000);
    await settle(8);
  }
  assert.deepEqual(page.calls.pause, [], "no pause reaches the Music track");
  assert.deepEqual(page.calls.setVolume, [], "no speed or volume retry either");
});

test("native audio: a frame sent before the pause but delivered after its answer never restarts the video", async () => {
  const page = openPage();
  const video = await page.watch();
  await goNative(page, "playing");
  const events = [];
  for (const type of ["play", "pause"]) video.addEventListener(type, () => events.push(type));
  const pause = page.gate("pause");
  page.key("k");
  pause.resolve(nativeSnapshot({ status: "paused", position_ms: 10_350 }));
  await settle(8);
  page.emit("video_sync", { media_id: VIDEO.id, sync_epoch: 1, seq: 5, media_pts_ms: 10_300, rate: 1, running: true });
  page.emit("state", nativeSnapshot({ status: "playing", position_ms: 10_300 }));
  page.advance(200);
  assert.equal(playing(page), false, "the late frame predates the pause");
  page.emit("video_sync", { media_id: VIDEO.id, sync_epoch: 1, seq: 6, media_pts_ms: 10_350, rate: 1, running: false });
  page.emit("state", nativeSnapshot({ status: "paused", position_ms: 10_350 }));
  page.advance(1000);
  assert.deepEqual(events, ["pause"]);
  assert.equal(playing(page), false);
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Play (K)");

  const headset = openPage();
  await headset.watch();
  await goNative(headset, "playing");
  const paused = headset.gate("pause");
  headset.key("k");
  paused.resolve(nativeSnapshot({ status: "paused", position_ms: 10_350 }));
  await settle(8);
  headset.emit("video_sync", { media_id: VIDEO.id, sync_epoch: 1, seq: 6, media_pts_ms: 10_350, rate: 1, running: false });
  headset.advance(100);
  headset.emit("video_sync", { media_id: VIDEO.id, sync_epoch: 1, seq: 7, media_pts_ms: 10_350, rate: 1, running: true });
  headset.advance(100);
  assert.equal(playing(headset), true, "once the backend has shown the pause, a headset's play shows at once");
  assert.equal(headset.$("ytPlayPauseBtn").getAttribute("aria-label"), "Pause (K)");
});

test("native audio: with Loop on, a video resumed just before its end still loops when the end beats the resume's answer", async () => {
  const page = openPage();
  await page.watch();
  await goNative(page, "paused", 119_970);
  openContextMenu(page).querySelector('[data-ctx-action="loop"]').click();
  const resume = page.gate("resume");
  const restart = page.gate("resume");
  page.key("k");
  assert.equal(resume.called, true);
  page.emit("state", nativeSnapshot({ status: "stopped", position_ms: 120_000 }));
  resume.resolve(nativeSnapshot({ status: "stopped", position_ms: 120_000 }));
  await settle(8);
  assert.equal(restart.called, true, "Loop reopens the video from the start");
  restart.resolve(nativeSnapshot({ status: "playing", position_ms: 0, sync_epoch: 2 }));
  await settle(8);
  page.advance(1000);
  await settle(8);
  assert.deepEqual(page.calls.ended, [], "a loop is not an end");
  assert.equal(page.hidden("ytMoreVideos"), true, "no end screen");
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Pause (K)");
  assert.equal(playing(page), true);
});

test("a replay is a new playback for the backend, so its end is reported and an end-of-video sleep timer fires", async () => {
  const page = openPage();
  const video = await page.watch();
  page.$("ytAutoplayBtn").click();
  page.endVideo();
  await settle();
  assert.deepEqual(page.calls.ended, [VIDEO.id]);
  const replay = page.gate("play");
  page.$("ytPlayPauseBtn").click();
  await settle();
  assert.equal(replay.called, true, "the backend hears that the video starts over");
  assert.equal(replay.args[0].video_id, VIDEO.id);
  assert.equal(replay.args[0].position_ms, 0);
  replay.resolve({ axis: "youtube", video_mode: "muxed_browser", current_video: VIDEO, status: "playing", position_ms: 0, duration_ms: 120_000, sync_epoch: 2 });
  await settle(8);
  assert.equal(playing(page), true);
  openContextMenu(page).querySelector('[data-ctx-action="loop"]').click();
  page.$("ytSettingsBtn").click();
  page.$("ytSettingsMenu").querySelector('[data-menu-nav="sleep"]').click();
  page.$("ytSettingsMenu").querySelector('[data-menu-sleep="end"]').click();
  await settle(8);
  page.endVideo();
  await settle(8);
  assert.deepEqual(page.calls.ended, [VIDEO.id, VIDEO.id], "the second end reaches the backend too");
  assert.equal(video.currentTime, 120, "the sleep timer wins over Loop");
  assert.equal(playing(page), false);
});

test("native audio: a resume that never answers gives way to the pause queued behind it", async () => {
  const page = openPage();
  const video = await page.watch();
  await goNative(page, "paused");
  const resume = page.gate("resume");
  page.pointer("pointerdown", video);
  page.advance(505);
  assert.equal(resume.called, true, "the hold asked the backend to play");
  release(page);
  page.emit("video_sync", { media_id: VIDEO.id, sync_epoch: 1, seq: 7, media_pts_ms: 10_000, rate: 2, running: true });
  await settle();
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Play (K)");
  for (let i = 0; i < 6 && !page.calls.pause.length; i++) {
    page.advance(1000);
    await settle(8);
  }
  assert.equal(page.calls.pause.length, 1, "the release's pause reached the backend");
  page.emit("video_sync", { media_id: VIDEO.id, sync_epoch: 1, seq: 8, media_pts_ms: 10_400, rate: 1, running: false });
  page.advance(1000);
  await settle(8);
  assert.equal(playing(page), false);
  assert.equal(page.$("ytPlayPauseBtn").getAttribute("aria-label"), "Play (K)");

  const lost = openPage();
  await lost.watch();
  await goNative(lost, "playing");
  for (let i = 0; i < 4; i++) lost.gate("pause");
  const state = lost.gate("getPlayerState");
  lost.key("k");
  for (let i = 0; i < 20 && !state.called; i++) {
    lost.advance(1000);
    await settle(8);
  }
  assert.equal(state.called, true, "after the last try the player asks the backend what it is doing");
  state.resolve(nativeSnapshot({ status: "paused", position_ms: 10_500 }));
  await settle(8);
  lost.advance(2000);
  assert.equal(lost.$("ytPlayPauseBtn").getAttribute("aria-label"), "Play (K)", "and shows that");
  assert.equal(playing(lost), false);
});

test("the fullscreen drawer of more videos goes away when Up next starts, and the wheel cannot bring it over the countdown", async () => {
  const page = openPage();
  const video = await page.watch();
  const wheel = (target, deltaY) => page.fire(target, "wheel", { deltaY, deltaX: 0, deltaMode: 0 });
  page.key("f");
  await settle();
  wheel(video, 100);
  assert.equal(page.$("ytMoreVideos").dataset.mode, "drawer");
  page.endVideo();
  assert.equal(page.hidden("ytAutonavOverlay"), false);
  assert.equal(page.hidden("ytMoreVideos"), true, "Cancel and Play Now are not covered");
  wheel(video, 100);
  assert.equal(page.hidden("ytMoreVideos"), true, "nor while the countdown runs");
  page.$("ytAutonavCancel").click();
  assert.equal(page.$("ytMoreVideos").dataset.mode, "endscreen", "after Cancel the ended video shows them");
});

test("the wheel never opens an empty drawer, and Replay leaves no drawer behind", async () => {
  const page = openPage();
  page.gate("getYoutubeVideo").resolve({ video: VIDEO, related: [], captions: [] });
  const video = await page.watch();
  const wheel = (target, deltaY) => page.fire(target, "wheel", { deltaY, deltaX: 0, deltaMode: 0 });
  page.key("f");
  await settle();
  wheel(video, 100);
  assert.equal(page.hidden("ytMoreVideos"), true, "nothing to show");
  page.advance(3000);
  assert.equal(controlsHidden(page), true, "the controls still hide");
  page.key("Escape");
  await settle();
  assert.deepEqual(page.calls.fullscreen, ["enter", "exit"], "Escape leaves fullscreen");

  const ended = openPage();
  await ended.watch();
  const endedWheel = (target, deltaY) => ended.fire(target, "wheel", { deltaY, deltaX: 0, deltaMode: 0 });
  ended.$("ytAutoplayBtn").click();
  ended.key("f");
  await settle();
  ended.endVideo();
  assert.equal(ended.$("ytMoreVideos").dataset.mode, "endscreen");
  endedWheel(ended.$("ytMoreVideos").querySelector("[data-more-video]"), 100);
  ended.$("ytPlayPauseBtn").click();
  await settle();
  assert.equal(ended.hidden("ytMoreVideos"), true, "the replay plays without a drawer over it");
});

test("watch history that arrives during Up next takes back a pick that was already watched, and Next with it", async () => {
  const page = openPage();
  const history = page.gate("getYoutubeProgress");
  await page.watch();
  page.endVideo();
  assert.equal(text(page, "ytAutonavTitle"), B.title);
  assert.equal(page.$("ytNextBtn").disabled, false);
  history.resolve({ items: [
    { video_id: B.id, position_ms: 200_000, duration_ms: 200_000 },
    { video_id: C.id, position_ms: 60_000, duration_ms: 60_000 }
  ] });
  await settle(8);
  assert.equal(page.hidden("ytAutonavOverlay"), true, "every candidate was watched");
  assert.equal(page.$("ytNextBtn").disabled, true);
  page.advance(10_000);
  await settle(8);
  assert.deepEqual(page.calls.play, [], "nothing plays");
  assert.equal(text(page, "ytTitleText"), VIDEO.title);
});

test("turning Hide Shorts on over an ended video takes the Shorts out of its grid and out of Next", async () => {
  const page = openPage();
  const shorts = [
    { id: "sssssssssss", title: "Short one", channel: "S", duration_ms: 30_000, is_short: true, thumbnail_url: "https://i.ytimg.com/s.jpg" },
    { id: "ttttttttttt", title: "Short two", channel: "T", duration_ms: 40_000, is_short: true, thumbnail_url: "https://i.ytimg.com/t.jpg" }
  ];
  page.gate("getYoutubeVideo").resolve({ video: VIDEO, related: shorts, captions: [] });
  page.$("ytHideShortsBtn").click();
  await settle(8);
  await page.watch();
  page.$("ytAutoplayBtn").click();
  page.endVideo();
  assert.equal(page.$("ytMoreVideos").querySelectorAll("[data-more-video]").length, 2);
  assert.equal(page.$("ytNextBtn").disabled, false);
  page.$("ytHideShortsBtn").click();
  await settle(8);
  assert.equal(page.hidden("ytMoreVideos"), true, "no Shorts left to pick");
  assert.equal(page.$("ytNextBtn").disabled, true);
  page.key("N", { shiftKey: true });
  await settle(8);
  assert.deepEqual(page.calls.play, []);

  const away = openPage();
  away.gate("getYoutubeVideo").resolve({ video: VIDEO, related: shorts, captions: [] });
  away.$("ytHideShortsBtn").click();
  await settle(8);
  await away.watch();
  away.$("ytAutoplayBtn").click();
  away.endVideo();
  away.doc.querySelector('[data-yt-sub="home"]').click();
  await settle(8);
  away.$("ytHideShortsBtn").click();
  await settle(8);
  away.doc.querySelector('[data-yt-sub="cinema"]').click();
  await settle(8);
  assert.equal(away.hidden("ytMoreVideos"), true, "a filter changed on another tab reaches the player too");
  assert.equal(away.$("ytNextBtn").disabled, true);
});

test("during a Space hold the speed panel steps from the chosen rate, so + at 1.25x gives 1.30x", async () => {
  const page = openPage();
  const video = await page.watch();
  page.key(">");
  page.$("ytSettingsBtn").click();
  page.$("ytSettingsMenu").querySelector('[data-menu-nav="speed"]').click();
  page.key(" ");
  page.advance(500);
  assert.equal(video.playbackRate, 2);
  const plus = page.$("ytSettingsMenu").querySelector('[data-speed-step="1"]');
  assert.equal(plus.disabled, false, "+ stays available during the hold");
  assert.equal(text(page, "ytSpeedReadout"), "1.25x", "the panel shows the chosen rate");
  plus.click();
  assert.equal(video.playbackRate, 1.3);
  assert.equal(text(page, "ytSpeedReadout"), "1.30x");
  page.keyup(" ");
  assert.equal(video.playbackRate, 1.3);
});

const readyStream = async (page, video = VIDEO) => {
  await settle(8);
  const el = page.video();
  Object.assign(el, { duration: video.duration_ms / 1000, readyState: 4, videoWidth: 1280, videoHeight: 720 });
  page.fire(el, "loadedmetadata");
  page.fire(el, "loadeddata");
  page.fire(el, "canplay");
  await settle();
  return el;
};

const muxedState = (extra = {}) => ({
  axis: "youtube", current_video: VIDEO, video_mode: "muxed_browser", sync_epoch: 7,
  axis_revision: 10, status: "playing", position_ms: 0, duration_ms: VIDEO.duration_ms, ...extra
});

test("a late play answer cannot undo a websocket pause in the same epoch", async () => {
  const page = openPage();
  const play = page.gate("play");
  const streams = page.gate("getYoutubeStreams");
  page.app.setAxisUI("youtube");
  await page.player.activate(VIDEO.id, 0, { videoHint: VIDEO });
  await settle();
  page.emit("state", muxedState({ status: "paused" }));
  play.resolve(muxedState());
  await settle();
  streams.resolve({ formats: [] });
  await readyStream(page);
  assert.equal(playing(page), false);
});

test("Music takes over before canplay and keeps the hidden video silent", async () => {
  const page = await bootPage({ axis: "youtube" });
  const streams = page.gate("getYoutubeStreams");
  page.emit("state", muxedState());
  page.emit("state", { axis: "music", axis_revision: 11, status: "playing" });
  assert.equal(page.player.deactivated, true);
  streams.resolve({ formats: [] });
  const el = await readyStream(page);
  assert.equal(el.dataset.videoId, VIDEO.id);
  assert.equal(playing(page), false);
});

test("a pause during stream retry survives the replacement source becoming ready", async () => {
  const page = await bootPage({ axis: "youtube" });
  page.emit("state", muxedState());
  const el = await readyStream(page);
  assert.equal(playing(page), true);
  page.fire(el, "error");
  assert.notEqual(page.player.recovery.retryTimer, null);
  page.emit("state", muxedState({ status: "paused" }));
  page.advance(250);
  await readyStream(page);
  assert.equal(playing(page), false);
  page.emit("state", muxedState());
  assert.equal(playing(page), true);
});

test("a new axis revision returns from Music to the same video at the server position", async () => {
  const page = await bootPage({ axis: "youtube" });
  page.emit("state", muxedState());
  await readyStream(page);
  page.emit("state", { axis: "music", axis_revision: 11, status: "playing" });
  assert.equal(playing(page), false);
  page.emit("state", muxedState({ axis_revision: 12, position_ms: 9000 }));
  await settle();
  assert.equal(page.player.deactivated, false);
  assert.equal(playing(page), true);
  assert.equal(page.video().currentTime, 9);
});

test("top bar restores the same deactivated video at the confirmed position", async () => {
  const page = await bootPage({ axis: "youtube" });
  page.emit("state", muxedState({ status: "paused" }));
  await readyStream(page);
  const music = page.gate("switchAxis");
  page.$("axisMusicBtn").click();
  music.resolve({ axis: "music", axis_revision: 11, sync_epoch: 7, status: "paused" });
  await settle(8);
  assert.equal(page.player.deactivated, true);
  const video = page.gate("switchAxis");
  page.$("axisYoutubeBtn").click();
  video.resolve(muxedState({ axis_revision: 12, position_ms: 9000 }));
  await settle(8);
  assert.equal(page.player.deactivated, false);
  assert.equal(playing(page), true);
  assert.equal(page.video().currentTime, 9);
});

for (const first of ["ws", "http"]) {
  test(`reconnect accepts the restarted Music revision once (${first} first)`, async () => {
    const page = await bootPage({ axis: "youtube" });
    page.emit("state", muxedState());
    await readyStream(page);
    const old = page.gate("getPlayerState");
    page.emit("ws_reconnected", {});
    const current = page.gate("getPlayerState");
    page.emit("ws_reconnected", {});
    old.resolve(muxedState({ axis_revision: 20, queue: { items: [] } }));
    await settle(8);
    assert.equal(page.app.state.axisSeen, 10);
    const music = { axis: "music", axis_revision: 1, sync_epoch: 7, status: "paused", queue: { items: [] } };
    if (first === "ws") page.emit("state", music);
    else current.resolve(music);
    await settle(8);
    assert.equal(page.app.state.axis, "music");
    assert.equal(page.app.state.axisSeen, 1);
    assert.equal(playing(page), false);
    const late = muxedState({ axis_revision: 1, queue: { items: [] } });
    if (first === "ws") current.resolve(late);
    else page.emit("state", late);
    await settle(8);
    assert.equal(page.app.state.axis, "music");
    page.emit("state", { ...music, axis_revision: 2, sync_epoch: 8 });
    assert.equal(page.app.state.axisSeen, 2);
    assert.equal(page.app.state.axis, "music");
  });
}

test("only a reconnect resync can move video playback back to an earlier epoch", async () => {
  const page = await bootPage({ axis: "youtube" });
  page.emit("state", muxedState());
  await readyStream(page);
  const restarted = muxedState({ axis_revision: 1, sync_epoch: 1, status: "paused", queue: { items: [] } });
  page.emit("state", restarted);
  assert.equal(playing(page), true);
  const state = page.gate("getPlayerState");
  page.emit("ws_reconnected", {});
  state.resolve(restarted);
  await settle(8);
  assert.equal(page.app.state.snapshot.sync_epoch, 1);
  assert.equal(page.player.sync.syncEpoch, 1);
  assert.equal(page.player.sync.anchor.sync_epoch, 1);
  assert.equal(playing(page), false);
  page.emit("state", muxedState({ axis_revision: 1, sync_epoch: 1 }));
  assert.equal(playing(page), true);
  page.emit("state", muxedState({ axis_revision: 1, sync_epoch: 2, status: "paused" }));
  page.emit("state", muxedState({ axis_revision: 1, sync_epoch: 1 }));
  assert.equal(page.player.sync.syncEpoch, 2);
  assert.equal(playing(page), false);
});

test("playback intent arriving before stream bind survives into canplay, across pause, resume, and video switches", async () => {
  for (const status of ["paused", "stopped"]) {
    const page = openPage();
    const streams = page.gate("getYoutubeStreams");
    page.app.setAxisUI("youtube");
    await page.player.activate(VIDEO.id, 0, { notifyBackend: false, videoHint: VIDEO });
    assert.equal(page.player.isCurrentMedia(page.video()), false, `unbound before streams resolve (${status})`);
    page.emit("state", { axis: "youtube", video_mode: "synced_native", current_video: VIDEO, status: "playing", position_ms: 0, duration_ms: 120_000, sync_epoch: 6 });
    page.emit("state", { axis: "youtube", video_mode: "muxed_browser", current_video: VIDEO, status, position_ms: 0, duration_ms: 120_000, sync_epoch: 7 });
    streams.resolve({ formats: [] });
    await readyStream(page, VIDEO);
    assert.equal(playing(page), false, `${status} before stream bind keeps the bound video paused`);
    page.emit("state", { axis: "youtube", video_mode: "muxed_browser", current_video: VIDEO, status: "playing", position_ms: 0, duration_ms: 120_000, sync_epoch: 7 });
    await settle();
    assert.equal(playing(page), true, `a later playing state after ${status} starts playback`);
  }

  const resumed = openPage();
  const resumedStreams = resumed.gate("getYoutubeStreams");
  resumed.app.setAxisUI("youtube");
  await resumed.player.activate(VIDEO.id, 0, { notifyBackend: false, videoHint: VIDEO });
  resumed.emit("state", { axis: "youtube", video_mode: "synced_native", current_video: VIDEO, status: "playing", position_ms: 0, duration_ms: 120_000, sync_epoch: 6 });
  resumed.emit("state", { axis: "youtube", video_mode: "muxed_browser", current_video: VIDEO, status: "paused", position_ms: 0, duration_ms: 120_000, sync_epoch: 7 });
  resumed.emit("state", { axis: "youtube", video_mode: "muxed_browser", current_video: VIDEO, status: "playing", position_ms: 0, duration_ms: 120_000, sync_epoch: 7 });
  resumedStreams.resolve({ formats: [] });
  await readyStream(resumed, VIDEO);
  assert.equal(playing(resumed), true, "paused then playing before stream bind autoplays once ready");

  const switched = openPage();
  const firstStreams = switched.gate("getYoutubeStreams");
  const secondStreams = switched.gate("getYoutubeStreams");
  switched.app.setAxisUI("youtube");
  await switched.player.activate(VIDEO.id, 0, { notifyBackend: false, videoHint: VIDEO });
  switched.emit("state", { axis: "youtube", video_mode: "synced_native", current_video: VIDEO, status: "playing", position_ms: 0, duration_ms: 120_000, sync_epoch: 6 });
  switched.emit("state", { axis: "youtube", video_mode: "muxed_browser", current_video: VIDEO, status: "paused", position_ms: 0, duration_ms: 120_000, sync_epoch: 7 });
  await switched.player.activate(B.id, 0, { notifyBackend: false, videoHint: B });
  switched.emit("state", { axis: "youtube", video_mode: "muxed_browser", current_video: VIDEO, status: "stopped", position_ms: 0, duration_ms: 120_000, sync_epoch: 8 });
  switched.emit("state", { axis: "youtube", video_mode: "muxed_browser", current_video: B, status: "playing", position_ms: 0, duration_ms: 200_000, sync_epoch: 8 });
  switched.emit("state", { axis: "youtube", video_mode: "muxed_browser", current_video: B, status: "paused", position_ms: 0, duration_ms: 200_000, sync_epoch: 7 });
  firstStreams.resolve({ formats: [] });
  await settle(8);
  assert.equal(switched.player.isCurrentMedia(switched.video()), false, "a late stream list for the previous video binds nothing");
  secondStreams.resolve({ formats: [] });
  const secondEl = await readyStream(switched, B);
  assert.equal(secondEl.dataset.videoId, B.id);
  assert.equal(playing(switched), true, "the newly selected video plays despite the previous video's pause and late replies");
});

test("axis revisions keep late or unnumbered snapshots from rewinding the screen while updating playback, optimistic moves, reconnects, and new videos", async () => {
  const openBooted = async () => {
    const page = await bootPage({ axis: "youtube" });
    const synced = [];
    page.rytm.miniPlayer.sync = (snap) => synced.push(snap);
    page.rytm.app.navigateView("library");
    return { page, synced };
  };

  const { page, synced } = await openBooted();
  page.emit("state", { axis: "music", axis_revision: 0, sync_epoch: 7, current_video: null, status: "paused", volume: 0.9 });
  assert.equal(page.app.state.axis, "youtube", "initial revision 0 does not pull a YouTube boot to Music");
  assert.equal(page.app.state.snapshot.volume, 0.9, "initial revision 0 still updates playback fields");

  page.emit("state", { axis: "music", sync_epoch: 7, current_video: null, status: "paused", volume: 0.85 });
  assert.equal(page.app.state.axis, "youtube", "an omitted axis_revision does not switch axes");
  assert.equal(page.app.state.snapshot.volume, 0.85, "an omitted axis_revision still updates playback fields");

  page.emit("state", { axis: "youtube", axis_revision: 12, sync_epoch: 7, current_video: null, status: "paused", volume: 0.7 });
  page.emit("state", { axis: "music", axis_revision: 11, sync_epoch: 7, current_video: null, status: "playing", position_ms: 4200, volume: 0.4, muted: true });
  assert.equal(page.app.state.axis, "youtube", "Music rev 11 after YouTube rev 12 keeps YouTube on screen");
  assert.equal(page.hidden("youtubeAxisRoot"), false);
  assert.equal(page.app.state.snapshot.volume, 0.4, "older axis_revision still updates volume");
  assert.equal(page.app.state.snapshot.muted, true, "older axis_revision still updates mute");
  assert.equal(page.app.state.snapshot.position_ms, 4200, "older axis_revision still updates position");
  assert.equal(page.doc.body.classList.contains("is-playing"), true, "older axis_revision still updates playing status");
  assert.ok(synced.length >= 4, "miniPlayer receives every snapshot update");

  page.emit("state", { axis: "music", axis_revision: 12, sync_epoch: 7, current_video: null, status: "paused", volume: 0.55, muted: false });
  assert.equal(page.app.state.axis, "youtube", "an equal axis_revision does not switch axes");
  assert.equal(page.app.state.snapshot.volume, 0.55, "equal axis_revision still updates playback state");

  const reverse = await openBooted();
  reverse.page.emit("state", { axis: "music", axis_revision: 12, sync_epoch: 7, current_video: null, status: "paused", volume: 0.6 });
  assert.equal(reverse.page.app.state.axis, "music", "Music rev 12 switches to Music");
  assert.equal(reverse.page.app.state.view, "library", "the selected Music view stays intact");
  reverse.page.emit("state", { axis: "youtube", axis_revision: 11, sync_epoch: 7, current_video: VIDEO, status: "playing", volume: 0.3 });
  assert.equal(reverse.page.app.state.axis, "music", "YouTube rev 11 after Music rev 12 does not rewind to YouTube");
  assert.equal(reverse.page.hidden("musicViews"), false);
  assert.equal(reverse.page.player.currentVideo, null, "stale YouTube rev 11 does not activate a video");
  assert.equal(reverse.page.app.state.snapshot.volume, 0.3, "stale YouTube rev 11 still updates playback level");

  const move = reverse.page.gate("switchAxis");
  reverse.page.$("axisYoutubeBtn").click();
  await settle();
  assert.equal(reverse.page.app.state.axis, "youtube", "clicking YouTube switches optimistically at once");
  reverse.page.emit("state", { axis: "music", axis_revision: 13, sync_epoch: 7, current_video: null, status: "paused", volume: 0.25 });
  assert.equal(reverse.page.app.state.axis, "youtube", "an in-flight optimistic axis switch ignores competing snapshots");
  assert.equal(reverse.page.app.state.snapshot.volume, 0.25, "playback state still updates during an optimistic move");
  move.resolve({ axis: "youtube", axis_revision: 14, sync_epoch: 7, current_video: null, status: "paused", volume: 0.25 });
  await settle(8);
  reverse.page.emit("state", { axis: "music", axis_revision: 13, sync_epoch: 7, current_video: null, status: "paused", volume: 0.2 });
  assert.equal(reverse.page.app.state.axis, "youtube", "stale Music rev 13 after switchAxis rev 14 cannot rewind");

  const failedMove = reverse.page.gate("switchAxis");
  reverse.page.$("axisMusicBtn").click();
  await settle();
  assert.equal(reverse.page.app.state.axis, "music", "offline click moves optimistically to Music");
  failedMove.reject(new Error("offline"));
  await settle(8);
  const reconnectState = reverse.page.gate("getPlayerState");
  reverse.page.emit("ws_reconnected", { mode: "live" });
  reconnectState.resolve({ axis: "youtube", axis_revision: 14, sync_epoch: 7, current_video: null, status: "paused", volume: 0.5, queue: { items: [] } });
  await settle(8);
  assert.equal(reverse.page.app.state.axis, "youtube", "ws_reconnected resyncs the axis with the server state");
  assert.equal(reverse.page.app.state.snapshot.volume, 0.5);

  reverse.page.$("axisMusicBtn").click();
  await settle(8);
  assert.equal(reverse.page.app.state.axis, "music");
  reverse.page.emit("state", { axis: "youtube", axis_revision: 15, sync_epoch: 8, current_video: VIDEO, status: "playing", position_ms: 0, duration_ms: 120_000 });
  await settle(8);
  assert.equal(reverse.page.app.state.axis, "youtube", "a new video with a higher axis_revision switches to YouTube");
  assert.equal(reverse.page.player.currentVideo?.id, VIDEO.id, "the new video activates in Cinema");
  assert.equal(reverse.page.player.activeTab, "cinema");
});

test("stream catalog cache hits preserve original TTL and capability memo includes effective bitrate", async () => {
  const page = openPage();
  const vmDate = page.player.getCachedStreamCatalog.constructor("return Date")();
  const origDateNow = vmDate.now;
  let fakeNow = 1_000_000;
  vmDate.now = () => fakeNow;
  try {
    let streamFetches = 0;
    const probedBitrates = [];
    page.doc.window.navigator.mediaCapabilities = {
      decodingInfo: async (cfg) => {
        probedBitrates.push(cfg.video.bitrate);
        return { supported: true, smooth: true, powerEfficient: true };
      }
    };
    const origGetStreams = page.api.getYoutubeStreams;
    page.api.getYoutubeStreams = async (id) => {
      streamFetches += 1;
      await origGetStreams(id);
      return {
        formats: [
          { itag: 137, mime_type: 'video/mp4; codecs="avc1.640028"', width: 1920, height: 1080, fps: 30, bitrate: 500000, url: `http://127.0.0.1:9/${id}-low.mp4` },
          { itag: 299, mime_type: 'video/mp4; codecs="avc1.640028"', width: 1920, height: 1080, fps: 30, bitrate: 6000000, url: `http://127.0.0.1:9/${id}-high.mp4` }
        ]
      };
    };

    await page.player.resolveAndBindVideo(VIDEO.id, 0, ++page.player.loadSeq);
    assert.equal(streamFetches, 1, "initial bind fetches catalog");
    assert.deepEqual(probedBitrates.sort((a, b) => a - b), [500000, 6000000], "distinct bitrates are probed separately");

    fakeNow += 200_000;
    await page.player.resolveAndBindVideo(VIDEO.id, 0, ++page.player.loadSeq);
    assert.equal(streamFetches, 1, "bind within 5 min hits cache");

    fakeNow += 100_001;
    await page.player.resolveAndBindVideo(VIDEO.id, 0, ++page.player.loadSeq);
    assert.equal(streamFetches, 2, "cache hit does not extend TTL past 300_001 ms from original fetch");
  } finally {
    vmDate.now = origDateNow;
  }
});
