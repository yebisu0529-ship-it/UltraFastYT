"use strict";

// Run: node --test scripts/ui-tests/ai-agent.test.js
// Drives the shipped ui/js/ai-agent.js through the listeners it registers, against a fake backend,
// and reads back the HTML it rendered.

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { ROOT, readUi, createUi, httpError, settle, buttonsWith, assertWellFormed } = require("./harness.js");

const CONNECTED = { provider: "codex_cli", model: "gpt-5.4", connected: true };

const CATALOG = [
  { id: "official_mv", group: "video", title: "公式MVを探す", detail: "YouTubeで探す", prompt: "公式MVをYouTubeで検索して。" },
  { id: "lab_beta", group: "lab", title: "実験項目", detail: "新しいグループ" },
  { id: "eq_warm", group: "sound", title: "温かい音に", detail: "ピアノや弦の響きに厚みを足す" },
  { id: "ask_sound", group: "sound", title: "今のEQを読み解く", detail: "EQを説明して", prompt: "今のEQを調べて説明して。設定は変えないで。" },
  { id: "focus_25", group: "mix", title: "25分の集中ミックス", detail: "25分以内に収まるように曲を選ぶ" },
  { id: "sleep_15", group: "playback", title: "15分で止める", detail: "タイマーを設定" },
  { id: "queue_report", group: "insights", title: "あとどれくらい？", detail: "残り時間を確認" },
  { id: "related", group: "discover", title: "今の曲から新しい歌手へ", detail: "発掘", prompt: "今の曲から別の歌手を探して。" },
  { id: "eq_warm", group: "sound", title: "重複", detail: "同じidは捨てる" },
  { id: "", group: "sound", title: "id無し", detail: "" },
  { group: "sound", title: "id欠落", detail: "" },
  { id: "no_title", group: "sound", detail: "title missing" },
  null,
  "junk"
];
const CATALOG_IDS = ["eq_warm", "ask_sound", "focus_25", "sleep_15", "queue_report", "related", "official_mv", "lab_beta"];
const AI_IDS = ["ask_sound", "official_mv", "related"];

const eqOffer = (over = {}) => ({
  id: "eq-1",
  title: "温かい音に",
  media_id: null,
  bands_db: [0, 0.5, 1.25, 1, 0.5, 0, -0.25, -0.5, -0.5, -0.25],
  analyzed_ms: 0,
  dominant_band: 3,
  native: true,
  ...over
});

const proposal = (over = {}) => ({
  proposal_id: "prop-1",
  name: "25分の集中ミックス",
  description: null,
  target: "local",
  privacy: "private",
  tracks: [
    { id: "aaaaaaaaaaa", title: "Track One", artist: "Artist A", duration_ms: 200000 },
    { id: "bbbbbbbbbbb", title: "Track Two", artist: "Artist B", duration_ms: 180000 }
  ],
  unresolved_queries: [],
  rationale: "25分以内",
  created_at_ms: 1,
  ...over
});

const EQ_STATUS_FOR = { preview: "preview", track: "track", restore: "restored", save: "saved", undo: "undone" };

function makeRoute({ samples = CATALOG, config = CONNECTED, action, eq, run, approve } = {}) {
  return (method, requestPath, body) => {
    if (requestPath === "/api/ai/config") return config;
    if (requestPath.startsWith("/api/ai/samples")) return typeof samples === "function" ? samples(requestPath) : samples;
    if (requestPath === "/api/ai/action") return action ? action(body) : { action: body.action, reply: "実行しました。" };
    if (requestPath === "/api/ai/eq") return eq ? eq(body) : { id: body.id, status: EQ_STATUS_FOR[body.operation] };
    if (requestPath === "/api/ai/run") return run ? run(body) : { reply: "ok" };
    if (requestPath === "/api/ai/approve-playlist") return approve ? approve(body) : { started_playback: body.start_playback };
    return {};
  };
}

test("holding Ctrl+J or Command+J never closes Copilot again", () => {
  const ui = createUi({ route: makeRoute() });
  ui.agent.initGlobalBindings();
  let toggles = 0;
  ui.agent.toggle = () => { toggles++; };
  for (const modifier of [{ ctrlKey: true }, { metaKey: true }]) {
    const key = { ...modifier, key: "j", preventDefault() {}, stopPropagation() {}, stopImmediatePropagation() {} };
    ui.windowKey(key);
    ui.windowKey({ ...key, repeat: true });
    ui.windowKey({ ...key, shiftKey: true });
    ui.windowKey({ ...key, isComposing: true });
  }
  assert.equal(toggles, 2);
});

async function openSamples(options = {}) {
  const ui = createUi({ route: makeRoute(), ...options });
  ui.agent.open();
  ui.agent.switchTab("samples");
  await settle();
  return ui;
}

const dispatchClick = (ui, selector, target, isTrusted = true) => ui.el(selector).dispatch("click", { target, isTrusted });
const galleryClick = (ui, target, isTrusted) => dispatchClick(ui, "#rytmAiTabSamples", target, isTrusted);
const feedClick = (ui, target, isTrusted) => dispatchClick(ui, "#rytmAiFeed", target, isTrusted);

async function pick(ui, id, isTrusted) {
  const target = buttonsWith(ui.galleryHtml(), "data-ai-sample").find((button) => button.value === id);
  assert.ok(target, `sample ${id} is rendered`);
  galleryClick(ui, target, isTrusted);
  await settle();
}

async function clickRetry(ui, isTrusted = true) {
  const [retry] = ui.el("#rytmAiFeed").querySelectorAll("[data-ai-retry]");
  assert.ok(retry, "a Retry button is rendered");
  retry.dispatch("click", { isTrusted });
  await settle();
}

const sampleIds = (ui) => buttonsWith(ui.galleryHtml(), "data-ai-sample").map((button) => button.value);
const sectionOrder = (ui) => [...ui.galleryHtml().matchAll(/data-ai-gallery-section="([^"]+)"/g)].map((m) => m[1]);
const feedButtons = (ui, attr) => buttonsWith(ui.feedHtml(), attr);
const bubbles = (ui) => (ui.feedHtml().match(/class="rytm-ai-msg (?:user|assistant)"/g) || []).length;
const galleryLocked = (ui) => {
  const buttons = buttonsWith(ui.galleryHtml(), "data-ai-sample");
  return buttons.length > 0 && buttons.every((button) => button.disabled);
};
const galleryOpen = (ui) => buttonsWith(ui.galleryHtml(), "data-ai-sample").every((button) => !button.disabled);
const shownTab = (ui) =>
  ["chat", "samples", "providers"].filter((name) => ui.el(`#rytmAiTab${name[0].toUpperCase()}${name.slice(1)}`).classList.contains("active"));

const eqPhase = (ui, id = "eq-1") => new RegExp(`data-eq-id="${id}" data-eq-phase="(\\w+)"`).exec(ui.feedHtml())?.[1];
const eqOps = (ui) => feedButtons(ui, "data-ai-eq-op");
const eqOp = (ui, name) => eqOps(ui).find((button) => button.value === name);

async function offerEq({ offer = {}, eq, run } = {}) {
  const ui = await openSamples({
    route: makeRoute({ action: (body) => ({ action: body.action, reply: "ピアノや弦の響きに厚みを足す", eq: eqOffer(offer) }), eq, run })
  });
  await pick(ui, "eq_warm");
  return ui;
}

async function operate(ui, name, isTrusted) {
  feedClick(ui, eqOp(ui, name), isTrusted);
  await settle();
}

const FROZEN_NOW = 1700000000000;

// Even numbers are songs, odd numbers are videos. The id is 11 ASCII characters like a real YouTube id.
const cand = (n, over = {}) => ({
  axis: n % 2 ? "youtube" : "music",
  id: `${String(n).padStart(2, "0")}abcdefghi`,
  title: `候補${n}`,
  byline: n % 2 ? `チャンネル${n}` : `歌手${n}`,
  duration_ms: 60000 + n * 1000,
  ...over
});
const finalStep = (runId, media, extra = {}) => ({ kind: "final", run_id: runId, summary: "done", detail: { media }, ...extra });
const mediaButtons = (ui) => feedButtons(ui, "data-ai-media");
const mediaIds = (ui) => mediaButtons(ui).map((button) => button.dataset.mediaId);
const mediaMore = (ui) => feedButtons(ui, "data-ai-media-more")[0];
const mediaOpen = (ui) => feedButtons(ui, "data-ai-media-open")[0];
const assistants = (ui) => ui.agent.messages.filter((m) => m.role === "assistant");

// Stands in for app.js: the same three hooks, recording every call the Copilot makes.
function wirePlayer(ui, { youtube = true, result = true } = {}) {
  const env = { youtube, result, played: [], opened: 0, gate: null, onPlay: null };
  ui.rytm.isYoutubeEnabled = () => env.youtube;
  ui.rytm.openPlayer = () => { env.opened += 1; };
  ui.rytm.playMediaById = async (id, axis) => {
    env.played.push({ id, axis });
    if (env.onPlay) env.onPlay();
    if (env.gate) await env.gate;
    if (env.result instanceof Error) throw env.result;
    return env.result;
  };
  return env;
}

// One answer whose HTTP result carries the candidates and nothing arrives on the socket.
async function answerWith(media, { reply = "候補を見つけました。", ...player } = {}) {
  const ui = await openSamples({
    route: makeRoute({ run: (body) => ({ reply, steps: [{ kind: "tool_result", tool_name: "search_music", detail: { ok: true } }, finalStep(body.run_id, media)] }) })
  });
  const env = wirePlayer(ui, player);
  await ui.agent.sendPrompt("探して");
  return { ui, env };
}

test("opening an empty Copilot starts with samples and keeps the chosen tab on reopen", async () => {
  const ui = createUi({ route: makeRoute() });
  ui.agent.open();
  await settle();
  assert.deepEqual(shownTab(ui), ["samples"]);
  assert.deepEqual(sampleIds(ui).sort(), [...CATALOG_IDS].sort());
  assert.equal(ui.callsTo("POST", "/api/ai/run").length, 0);
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 0);
  ui.agent.switchTab("chat");
  ui.agent.close();
  ui.agent.open();
  await settle();
  assert.deepEqual(shownTab(ui), ["chat"]);
  assert.equal(ui.callsTo("GET", "/api/ai/samples").length, 1);
});

test("a configured local model can answer a sample without stored credentials", async () => {
  const config = {
    provider: "custom_openai_compatible", model: "local", base_url: "http://127.0.0.1:8080/v1",
    connected: true, has_credentials: false, has_api_key: false, oauth_connected: false
  };
  const ui = await openSamples({ route: makeRoute({ config }) });
  assert.equal(ui.noticeHtml(), "");
  await pick(ui, "ask_sound");
  assert.equal(ui.callsTo("POST", "/api/ai/run").length, 1);
  assert.deepEqual(shownTab(ui), ["chat"]);
});

test("the samples tab loads the server catalog for the UI locale and groups it in canonical order", async () => {
  const ui = await openSamples();
  assert.deepEqual(ui.callsTo("GET", "/api/ai/samples").map((c) => c.path), ["/api/ai/samples?locale=ja"]);
  assert.deepEqual(sectionOrder(ui), ["sound", "mix", "playback", "insights", "discover", "video", "lab"]);
  assert.deepEqual(sampleIds(ui).sort(), [...CATALOG_IDS].sort(), "duplicates and malformed rows are dropped");
  assert.deepEqual(shownTab(ui), ["samples"]);
});

test("each sample says whether it uses the AI or stays on the device, in both languages", async () => {
  for (const [locale, ai, local] of [["ja", "AIを使用", "端末内"], ["en", "Uses AI", "On device"]]) {
    const ui = await openSamples({ locale });
    const kinds = buttonsWith(ui.galleryHtml(), "data-ai-kind");
    assert.deepEqual(kinds.filter((b) => b.dataset.aiKind === "ai").map((b) => b.dataset.aiSample).sort(), AI_IDS);
    assert.equal(kinds.filter((b) => b.dataset.aiKind === "local").length, CATALOG_IDS.length - AI_IDS.length);
    const badges = [...ui.galleryHtml().matchAll(/rytm-ai-sample-badge">([^<]+)</g)].map((m) => m[1]);
    assert.equal(badges.filter((b) => b === ai).length, AI_IDS.length, `${locale}: AI badge`);
    assert.equal(badges.filter((b) => b === local).length, CATALOG_IDS.length - AI_IDS.length, `${locale}: on-device badge`);
    assert.equal(ui.callsTo("GET", "/api/ai/samples")[0].path, `/api/ai/samples?locale=${locale}`);
  }
});

test("group headings are the names the native app uses, and an unknown group keeps its id", async () => {
  const ja = await openSamples({ locale: "ja" });
  assert.match(ja.galleryHtml(), /<span>音質<\/span>/);
  assert.match(ja.galleryHtml(), /<span>選曲<\/span>/);
  assert.match(ja.galleryHtml(), /<span>Lab<\/span>/);
  const en = await openSamples({ locale: "en" });
  assert.match(en.galleryHtml(), /<span>Sound<\/span>/);
  assert.match(en.galleryHtml(), /<span>Mixes<\/span>/);
});

test("switching language fetches the other catalog once and remembers both", async () => {
  const ui = await openSamples();
  for (const locale of ["en", "ja", "en"]) {
    ui.i18n.setLocale(locale);
    await settle();
  }
  assert.deepEqual(
    ui.callsTo("GET", "/api/ai/samples").map((c) => c.path),
    ["/api/ai/samples?locale=ja", "/api/ai/samples?locale=en"]
  );
  assert.match(ui.galleryHtml(), /<span>Sound<\/span>/);
  assert.equal(ui.el('[data-ai-tab="samples"]').textContent, "Samples");
});

test("search is width and case insensitive, spans group names, and escapes what it echoes", async () => {
  const ui = await openSamples();
  const search = ui.el("#rytmAiGallerySearch");
  const type = (text) => {
    search.value = text;
    search.dispatch("input");
  };
  type("ＥＱ");
  assert.deepEqual(sampleIds(ui), ["ask_sound"]);
  assert.match(ui.el("#rytmAiGalleryStatus").textContent, /8件中 1件を表示/);

  type("選曲");
  assert.deepEqual(sampleIds(ui), ["focus_25"], "the group label is searchable");

  type('<img src=x onerror="alert(1)">');
  assert.deepEqual(sampleIds(ui), []);
  assert.ok(!ui.galleryHtml().includes("<img"), "the query is not injected as markup");
  assert.match(ui.galleryHtml(), /&lt;img src=x onerror=&quot;alert\(1\)&quot;&gt;/);

  const escape = () => {
    const event = { stopped: false, key: "Escape", preventDefault() {}, stopPropagation() { this.stopped = true; } };
    search.dispatch("keydown", event);
    return event.stopped;
  };
  assert.equal(escape(), true, "Escape clears a query without closing the drawer");
  assert.equal(search.value, "");
  assert.equal(sampleIds(ui).length, CATALOG_IDS.length);
  assert.equal(escape(), false, "with an empty field Escape reaches the drawer");
});

test("group chips narrow the list and keep their counts in step with the query", async () => {
  const ui = await openSamples();
  const chips = () => buttonsWith(ui.chipsHtml(), "data-ai-gallery-group");
  const chip = (id) => chips().find((b) => b.value === id);
  assert.deepEqual(chips().map((b) => b.value), ["all", "sound", "mix", "playback", "insights", "discover", "video", "lab"]);
  galleryClick(ui, chip("sound"));
  assert.deepEqual(sectionOrder(ui), ["sound"]);
  assert.match(ui.chipsHtml(), /data-ai-gallery-group="sound" aria-pressed="true"/);
  assert.match(ui.el("#rytmAiGalleryStatus").textContent, /8件中 2件を表示/);

  ui.el("#rytmAiGallerySearch").value = "EQを";
  ui.el("#rytmAiGallerySearch").dispatch("input");
  assert.match(ui.chipsHtml(), /data-ai-gallery-group="mix" aria-pressed="false">選曲<span class="rytm-ai-gallery-chip-count">0<\/span>/);
  galleryClick(ui, chip("all"));
  assert.deepEqual(sampleIds(ui), ["ask_sound"]);
});

test("the gallery keeps its place when you leave the tab and come back", async () => {
  const ui = await openSamples();
  const list = ui.el("#rytmAiGalleryList");
  list.scrollTop = 240;
  list.dispatch("scroll");
  await pick(ui, "sleep_15");
  assert.deepEqual(shownTab(ui), ["chat"]);
  list.scrollTop = 0;
  ui.agent.switchTab("samples");
  assert.equal(list.scrollTop, 240, "a hidden panel forgets its offset; the page puts it back");

  ui.el("#rytmAiGallerySearch").value = "EQ";
  ui.el("#rytmAiGallerySearch").dispatch("input");
  assert.equal(list.scrollTop, 0, "a new search starts from the top");
  ui.agent.switchTab("chat");
  ui.agent.switchTab("samples");
  assert.equal(list.scrollTop, 0);
});

test("a server without the endpoint leaves chat working and the gallery retryable", async () => {
  let available = false;
  const ui = await openSamples({
    route: makeRoute({
      samples: () => {
        if (!available) throw httpError(404, "Not Found");
        return CATALOG;
      }
    })
  });
  assert.match(ui.galleryHtml(), /サンプルを読み込めませんでした: Not Found/);
  const retry = buttonsWith(ui.galleryHtml(), "data-ai-gallery-retry");
  assert.equal(retry.length, 1);

  await ui.agent.sendPrompt("こんにちは");
  assert.equal(ui.callsTo("POST", "/api/ai/run").length, 1, "plain chat is unaffected");

  available = true;
  galleryClick(ui, retry[0]);
  await settle();
  assert.deepEqual(sampleIds(ui).sort(), [...CATALOG_IDS].sort());
});

test("an empty or malformed catalog reads as unavailable, not as an empty gallery", async () => {
  const ui = await openSamples({ route: makeRoute({ samples: {} }) });
  assert.match(ui.galleryHtml(), /このバージョンには表示できるサンプルがありません/);
});

test("preview mode never calls the catalog endpoint", async () => {
  const ui = createUi({ route: makeRoute(), previewMode: true });
  ui.agent.open();
  ui.agent.switchTab("samples");
  await settle();
  assert.equal(ui.callsTo("GET", "/api/ai/samples").length, 0);
  assert.match(ui.galleryHtml(), /プレビューモードでは利用できません/);
});

test("catalog text is escaped in the rows", async () => {
  const ui = await openSamples({
    route: makeRoute({ samples: [{ id: 'x"><svg>', group: "sound", title: "<b>bold</b>", detail: "<i>d</i>" }] })
  });
  assert.ok(!ui.galleryHtml().includes("<b>") && !ui.galleryHtml().includes("<svg>"));
  assert.match(ui.galleryHtml(), /&lt;b&gt;bold&lt;\/b&gt;/);
  assert.equal(sampleIds(ui)[0], 'x"><svg>');
});

test("sample buttons lock while a request runs and unlock when it ends", async () => {
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const ui = await openSamples({ route: makeRoute({ run: () => gate.then(() => ({ reply: "done" })) }) });
  await pick(ui, "related");
  assert.equal(galleryLocked(ui), true);
  assert.match(ui.noticeHtml(), /実行中です/);

  const before = ui.calls.length;
  galleryClick(ui, buttonsWith(ui.galleryHtml(), "data-ai-sample")[0]);
  await settle();
  assert.equal(ui.calls.length, before, "a locked row does nothing");

  release();
  await settle();
  assert.equal(galleryOpen(ui), true);
  assert.equal(ui.noticeHtml(), "");
});

test("without an AI connection the gallery says so and points to setup", async () => {
  const ui = await openSamples({ route: makeRoute({ config: { provider: "codex_cli", model: "auto", connected: false } }) });
  assert.match(ui.noticeHtml(), /AIは未接続です/);
  galleryClick(ui, buttonsWith(ui.noticeHtml(), "data-ai-gallery-setup")[0]);
  assert.deepEqual(shownTab(ui), ["providers"]);
});

test("the empty chat offers the gallery", async () => {
  const ui = createUi({ route: makeRoute() });
  ui.agent.open();
  ui.agent.switchTab("chat");
  await settle();
  const cta = feedButtons(ui, "data-ai-open-samples");
  assert.equal(cta.length, 1);
  feedClick(ui, cta[0]);
  await settle();
  assert.deepEqual(shownTab(ui), ["samples"]);
  assert.equal(ui.callsTo("GET", "/api/ai/samples").length, 1);
});

test("the tab buttons switch panels and the existing quick chips still send their prompts", async () => {
  const ui = await openSamples();
  const tabs = ui.agent.drawer.querySelectorAll("[data-ai-tab]");
  assert.deepEqual(tabs.map((tab) => tab.dataset.aiTab), ["chat", "samples", "providers"]);
  tabs[0].dispatch("click");
  assert.deepEqual(shownTab(ui), ["chat"]);
  tabs[1].dispatch("click");
  assert.deepEqual(shownTab(ui), ["samples"]);
  assert.equal(tabs[1].getAttribute("aria-selected"), "true");
  assert.equal(tabs[0].getAttribute("aria-selected"), "false");

  const [chip] = ui.agent.drawer.querySelectorAll("[data-ai-chip]");
  chip.dispatch("click");
  await settle();
  assert.equal(ui.callsTo("POST", "/api/ai/run")[0].body.prompt, ui.i18n.t("ai_chip_yt_playlist_prompt"));
  assert.deepEqual(shownTab(ui), ["chat"]);
});

test("a sample with a prompt sends exactly that prompt through the AI run path", async () => {
  const ui = await openSamples();
  await pick(ui, "related");
  const runs = ui.callsTo("POST", "/api/ai/run");
  assert.equal(runs.length, 1);
  assert.equal(runs[0].body.prompt, "今の曲から別の歌手を探して。");
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 0);
  assert.deepEqual(shownTab(ui), ["chat"]);
  assert.match(ui.feedHtml(), /サンプル · AIを使用/);
  assert.match(ui.feedHtml(), /今の曲から別の歌手を探して。/);
});

test("activity names follow the language and use the catalog title, with raw tool IDs available on hover", async () => {
  const ui = await openSamples({
    route: makeRoute({
      run: () => ({
        reply: "確認しました。",
        steps: [
          { kind: "tool_result", call_id: "a", tool_name: "copilot_action", detail: { action: "eq_warm" }, summary: "eq_warm completed" },
          { kind: "tool_result", call_id: "b", tool_name: "get_player_state", summary: "get_player_state completed" }
        ]
      })
    })
  });
  await pick(ui, "ask_sound");
  assert.match(ui.feedHtml(), /title="copilot_action">温かい音に</);
  assert.match(ui.feedHtml(), /title="get_player_state">再生状態を確認</);
  assert.doesNotMatch(ui.feedHtml(), /eq_warm completed|get_player_state completed/);
});

test("a sample without a prompt runs on the device and never reaches the AI", async () => {
  const ui = await openSamples({
    route: makeRoute({ action: (body) => ({ action: body.action, reply: "15分後に再生を停止します。" }) })
  });
  await pick(ui, "sleep_15");
  assert.deepEqual(ui.callsTo("POST", "/api/ai/action").map((c) => c.body), [{ action: "sleep_15", locale: "ja", publish: false }]);
  assert.equal(ui.callsTo("POST", "/api/ai/run").length, 0);
  assert.deepEqual(shownTab(ui), ["chat"]);
  assert.match(ui.feedHtml(), /15分後に再生を停止します。/);
  assert.match(ui.feedHtml(), /サンプル · 端末内/);
  assert.match(ui.feedHtml(), /端末内で実行/);
  assert.match(ui.feedHtml(), />15分で止める</, "the chat shows the sample's title as what you asked");
  assert.equal(galleryOpen(ui), true);
});

test("the local action carries the English locale when the UI is English", async () => {
  const ui = await openSamples({ locale: "en" });
  await pick(ui, "sleep_15");
  assert.deepEqual(ui.callsTo("POST", "/api/ai/action")[0].body, { action: "sleep_15", locale: "en", publish: false });
});

test("a local result with a playlist proposal becomes the existing approval card", async () => {
  const ui = await openSamples({
    route: makeRoute({ action: (body) => ({ action: body.action, reply: "25分の集中ミックス · 2曲の候補です。", proposal: proposal() }) })
  });
  await pick(ui, "focus_25");
  const html = ui.feedHtml();
  assert.match(html, /rytm-ai-proposal-card/);
  assert.match(html, /data-ai-proposal-approve="prop-1"/);
  assert.match(html, /data-ai-proposal-save="prop-1"/);
  assert.match(html, /Track One/);
  assert.match(html, /2曲の候補です。/);
  assert.ok(!html.includes("rytm-ai-eq-card"));
});

test("approving that card saves through the existing playlist endpoint", async () => {
  const ui = await openSamples({
    route: makeRoute({ action: (body) => ({ action: body.action, reply: "候補です。", proposal: proposal() }) })
  });
  await pick(ui, "focus_25");
  ui.el("#rytmAiFeed").querySelectorAll("[data-ai-proposal-approve]")[0].dispatch("click");
  await settle();
  const [saved] = ui.callsTo("POST", "/api/ai/approve-playlist");
  assert.deepEqual(saved.body, {
    proposal_id: "prop-1",
    name: "25分の集中ミックス",
    description: null,
    target: "local",
    privacy: "private",
    tracks: proposal().tracks,
    start_playback: true
  });
  assert.match(ui.feedHtml(), /作成して再生中/);
});

test("only a user-approved playback suggestion reaches the device, exactly once", async () => {
  const ui = await openSamples();
  const observe = { kind: "playback_offer", id: "a", action: "sleep_15", title: "wrong label" };
  for (const action of ["unknown", "focus_25", "ask_sound", "eq_warm"]) {
    ui.agent.onAiStep({ ...observe, id: action, action });
  }
  assert.equal(bubbles(ui), 0);
  ui.agent.onAiStep(observe);
  ui.agent.onAiStep(observe);
  assert.equal(bubbles(ui), 1);
  assert.doesNotMatch(ui.feedHtml(), /wrong label/);
  assert.match(ui.feedHtml(), /15分で止める/);
  const [apply, dismiss] = feedButtons(ui, "data-ai-playback");
  feedClick(ui, apply, false);
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 0);
  feedClick(ui, apply);
  feedClick(ui, apply);
  await settle();
  feedClick(ui, dismiss);
  feedClick(ui, apply);
  assert.match(ui.feedHtml(), /適用済み/);
  assert.match(ui.feedHtml(), /実行しました。/);
  assert.deepEqual(ui.callsTo("POST", "/api/ai/action").map((c) => c.body),
    [{ action: "sleep_15", publish: false, locale: "ja" }]);
  assert.equal(ui.callsTo("POST", "/api/ai/run").length, 0);
});

test("a rejected playback operation stays on its card and only its retry can reapply it", async () => {
  let release;
  let count = 0;
  const gate = new Promise((resolve) => { release = resolve; });
  const ui = await openSamples({ route: makeRoute({ action: async (body) => {
    if (++count === 1) {
      await gate;
      throw httpError(400, "not playing <item>");
    }
    return { action: body.action, reply: "15分後に停止します。" };
  } }) });
  ui.agent.onAiStep({ kind: "playback_offer", id: "timer", action: "sleep_15" });
  const buttons = () => feedButtons(ui, "data-ai-playback");
  const [apply] = buttons();
  feedClick(ui, apply);
  assert.match(ui.feedHtml(), /適用中/);
  assert.doesNotMatch(ui.feedHtml(), /適用済み|承認済み/);
  assert.equal(buttons().length, 0);
  feedClick(ui, apply);
  release();
  await settle();
  assert.match(ui.feedHtml(), /適用できませんでした/);
  assert.match(ui.feedHtml(), /not playing &lt;item&gt;/);
  const [retry] = buttons();
  assert.equal(retry.dataset.decision, "retry");
  assert.equal(feedButtons(ui, "data-ai-retry").length, 0);
  feedClick(ui, apply);
  feedClick(ui, retry, false);
  assert.equal(count, 1);
  feedClick(ui, retry);
  feedClick(ui, retry);
  await settle();
  assert.equal(count, 2);
  assert.match(ui.feedHtml(), /15分後に停止します。/);
  assert.match(ui.feedHtml(), /適用済み/);
  assert.doesNotMatch(ui.feedHtml(), /not playing/);
  assert.equal(buttons().length, 0);
  assert.equal(bubbles(ui), 1);
});

test("unknown outcomes never invite a blind replay of a playback command", async () => {
  for (const action of [
    () => { throw httpError(500, "failed"); },
    () => { throw new Error("Failed to fetch"); },
    () => ({}),
    () => ({ action: "loop_off", reply: "wrong" })
  ]) {
    const ui = await openSamples({ route: makeRoute({ action }) });
    ui.agent.onAiStep({ kind: "playback_offer", id: "timer", action: "sleep_15" });
    const [apply] = feedButtons(ui, "data-ai-playback");
    feedClick(ui, apply);
    await settle();
    assert.match(ui.feedHtml(), /実行結果を確認できませんでした/);
    assert.doesNotMatch(ui.feedHtml(), /承認済み|適用済み|wrong/);
    assert.equal(feedButtons(ui,"data-ai-playback").length, 0);
    feedClick(ui, apply);
    assert.equal(ui.callsTo("POST", "/api/ai/action").length, 1);
  }
});

test("a playback suggestion before the gallery is opened supports dismissal", async () => {
  const ui = createUi({ route: makeRoute() });
  ui.agent.open();
  ui.agent.onAiStep({ kind: "playback_offer", id: "b", action: "sleep_15" });
  await settle();
  const [apply, dismiss] = feedButtons(ui, "data-ai-playback");
  assert.ok(dismiss);
  feedClick(ui, dismiss);
  feedClick(ui, apply);
  assert.match(ui.feedHtml(), /見送りました/);
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 0);
});

test("CLI cards and a delayed completion never take over an active reply", async () => {
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const ui = await openSamples({ route: makeRoute({ run: () => gate }) });
  const sending = ui.agent.sendPrompt("test");
  await settle();
  const current = ui.agent.activeRun;
  ui.agent.onAiStep({ kind: "eq_offer", eq: eqOffer() });
  ui.agent.onAiStep({ kind: "playlist_proposal", proposal: proposal() });
  ui.agent.onAiStep({ kind: "playlist_proposal", proposal: proposal() });
  ui.agent.onAiStep({ kind: "final", run_id: "other", summary: "stray" });
  ui.agent.onAiStep({ kind: "final", summary: "stray" });
  assert.equal(ui.agent.activeRun, current);
  assert.equal(current.pending, true);
  assert.ok(!current.proposals && !current.eqOffers);
  assert.equal(bubbles(ui), 4);
  assert.doesNotMatch(ui.feedHtml(), /stray/);
  ui.agent.onAiStep({ kind: "playback_offer", id: "choice", action: "sleep_15", run_id: current.runId });
  assert.ok(feedButtons(ui, "data-ai-playback")[0].disabled);
  release({ reply: "original" });
  await sending;
  assert.ok(!feedButtons(ui, "data-ai-playback")[0].disabled);
  ui.agent.onAiStep({ kind: "final", run_id: current.runId, summary: "stale" });
  assert.equal(current.text, "original");
});

test("retry keeps the explicit quote without putting the internal instructions in the transcript", async () => {
  let attempts = 0;
  const ui = await openSamples({ route: makeRoute({ run: () => {
    if (++attempts === 1) throw httpError(500, "please retry");
    return { reply: "ok" };
  } }) });
  await ui.agent.sendPrompt("もう少し詳しく", { quote: "選択された回答だけ" });
  await clickRetry(ui);
  const prompts = ui.callsTo("POST", "/api/ai/run").map((c) => c.body.prompt);
  assert.equal(prompts.length, 2);
  assert.equal(prompts[0], prompts[1]);
  assert.equal((prompts[0].match(/previous_answer/g) || []).length, 1);
  assert.doesNotMatch(ui.feedHtml(), /previous_answer|選択された回答だけ/);
});

test("remove one occurrence before queueing, keep order and reject synthetic or duplicate clicks", async () => {
  const ui = await openSamples();
  const draft = proposal();
  draft.tracks.push({ ...draft.tracks[0], title: "Duplicate" });
  ui.agent.onAiStep({ kind: "playlist_proposal", proposal: draft });
  const controls = (operation) => ui.el("#rytmAiFeed").querySelectorAll(`[data-ai-proposal-${operation}]`);
  for (const action of ["approve", "save", "queue", "remove", "dismiss"]) controls(action)[0].dispatch("click", { isTrusted: false });
  assert.match(ui.feedHtml(), /3曲 · 9:40/);
  assert.match(ui.feedHtml(), /3:20/);
  assert.match(ui.feedHtml(), /data-ai-proposal-remove="prop-1"[^>]*><svg [^>]*aria-hidden="true"/);
  controls("remove")[0].dispatch("click", { isTrusted: true });
  assert.match(ui.feedHtml(), /2曲 · 6:20/);
  assert.match(ui.feedHtml(), /Duplicate/);
  assert.doesNotMatch(ui.feedHtml(), /Track One/);
  const queue = controls("queue")[0];
  const remove = controls("remove")[0];
  const save = controls("save")[0];
  queue.dispatch("click", { isTrusted: true });
  remove.dispatch("click", { isTrusted: true });
  await settle();
  save.dispatch("click", { isTrusted: true });
  queue.dispatch("click", { isTrusted: true });
  assert.match(ui.feedHtml(), /キューに追加しました/);
  assert.deepEqual(ui.callsTo("POST", "/api/player/queue").map((c) => c.body),
    [{ tracks: draft.tracks.slice(1), play_now: false }]);
  assert.equal(ui.callsTo("POST", "/api/ai/approve-playlist").length, 0);
});

test("unknown lengths hide the total and saving offers to open the new playlist", async () => {
  const ui = await openSamples({ route: makeRoute({ approve: () => ({ playlist_id: "new", started_playback: false }) }) });
  const draft = proposal();
  draft.tracks[0].duration_ms = 0;
  draft.tracks[1].duration_ms = 3661000;
  ui.agent.onAiStep({ kind: "playlist_proposal", proposal: draft });
  assert.doesNotMatch(ui.feedHtml(), /2曲 ·/);
  assert.match(ui.feedHtml(), /1:01:01/);
  ui.el("#rytmAiFeed").querySelectorAll("[data-ai-proposal-save]")[0].dispatch("click", { isTrusted: true });
  await settle();
  assert.equal(ui.callsTo("POST", "/api/ai/approve-playlist")[0].body.start_playback, false);
  assert.match(ui.feedHtml(), /プレイリストを開く/);
  assert.doesNotMatch(ui.feedHtml(), /プレイヤーを開く/);
});

test("a queue copy distinguishes preview length and total, and can only be saved without playback", async () => {
  const ui = await openSamples();
  const draft = proposal({ queue_copy: { track_count: 120, duration_ms: 7200000 } });
  ui.agent.onAiStep({ kind: "playlist_proposal", proposal: draft });
  assert.match(ui.feedHtml(), /120曲 · 2:00:00/);
  assert.match(ui.feedHtml(), /先頭2曲を表示中。保存対象は全120曲/);
  assert.doesNotMatch(ui.feedHtml(), /data-ai-proposal-(?:queue|remove|approve)=/);
  ui.el("#rytmAiFeed").querySelectorAll("[data-ai-proposal-save]")[0].dispatch("click", { isTrusted: true });
  await settle();
  const saved = ui.callsTo("POST", "/api/ai/approve-playlist")[0];
  assert.equal(saved.body.start_playback, false);
  assert.equal(saved.body.proposal_id, draft.proposal_id);
});

test("a local result with an EQ offer becomes an EQ card that holds the explanation", async () => {
  const ui = await offerEq();
  const html = ui.feedHtml();
  assert.match(html, /rytm-ai-eq-card/);
  assert.equal(eqPhase(ui), "offered");
  assert.equal((html.match(/class="rytm-ai-eq-band(?: is-strongest)?"/g) || []).length, 10);
  assert.match(html, /rytm-ai-eq-band is-strongest/);
  assert.match(html, /試聴は20秒間です。保存するとすべての曲に適用されます。/);
  assert.equal((html.match(/ピアノや弦の響きに厚みを足す/g) || []).length, 1, "the explanation appears once, inside the card");
  assert.equal(eqOp(ui, "preview").disabled, false);
  assert.equal(eqOp(ui, "save").disabled, false);
});

test("pause blocks a timed preview but still allows applying EQ to this track", async () => {
  const ui = await offerEq();
  ui.agent.onPlaybackState({ state: "paused" });
  assert.equal(eqOp(ui, "preview").disabled, true);
  assert.equal(eqOp(ui, "track").disabled, false);
  assert.equal(eqOp(ui, "save").disabled, false);
  assert.match(ui.feedHtml(), /再生すると20秒間試聴できます/);
  await operate(ui, "preview");
  assert.equal(ui.callsTo("POST", "/api/ai/eq").length, 0);
  await operate(ui, "track");
  assert.equal(eqPhase(ui), "track");
  assert.equal(eqOp(ui, "restore").disabled, false);
});

test("a preset waits for playback and keeps its restore button through a pause", async () => {
  const ui = await offerEq();
  for (const state of ["stopped", "loading", "error"]) {
    ui.agent.onPlaybackState(state);
    assert.equal(eqOp(ui, "preview").disabled, true);
    assert.equal(eqOp(ui, "track").disabled, true);
    assert.equal(eqOp(ui, "save").disabled, false);
    await operate(ui, "track");
  }
  assert.equal(ui.callsTo("POST", "/api/ai/eq").length, 0);
  ui.agent.onPlaybackState({ state: "playing" });
  assert.equal(eqOp(ui, "preview").disabled, false);
  assert.equal(eqOp(ui, "track").disabled, false);
  await operate(ui, "preview");
  ui.agent.onPlaybackState("paused");
  assert.equal(eqOp(ui, "restore").disabled, false);
  await operate(ui, "restore");
  assert.equal(eqOp(ui, "preview").disabled, true);
  assert.deepEqual(ui.callsTo("POST", "/api/ai/eq").map(c => c.body.operation), ["preview", "restore"]);
});

test("a measurement uses a distinct explanation and reanalysis button when expired", async () => {
  const ui = await offerEq({ offer: { media_id: "test-song", analyzed_ms: 6000 } });
  ui.agent.onAiStep({ kind: "eq_status", id: "eq-1", status: "expired" });
  assert.match(ui.feedHtml(), /以前の解析結果です/);
  assert.match(ui.feedHtml(), /今の曲を解析/);
  assert.equal(eqOp(ui, "save"), undefined);
});

test("an EQ offer that cannot be auditioned still saves, and preview never reaches the server", async () => {
  const ui = await offerEq({ offer: { native: false } });
  assert.equal(eqOp(ui, "preview").disabled, true);
  assert.equal(eqOp(ui, "save").disabled, false);
  assert.match(ui.feedHtml(), /ここでは試聴できません/);
  await operate(ui, "preview");
  assert.equal(ui.callsTo("POST", "/api/ai/eq").length, 0);
  await operate(ui, "save");
  assert.deepEqual(ui.callsTo("POST", "/api/ai/eq").map((c) => c.body), [{ id: "eq-1", operation: "save" }]);
  assert.equal(eqPhase(ui), "saved");
});

test("a failed track analysis shows the server's explanation and retries on the device", async () => {
  const reason = "原音の解析にはデスクトップ版のネイティブ再生が必要です。ほかの音質も試せます。";
  const ui = await openSamples({ route: makeRoute({ action: () => { throw httpError(400, reason); } }) });
  await pick(ui, "eq_warm");
  assert.match(ui.feedHtml(), new RegExp(reason));
  assert.equal(feedButtons(ui, "data-ai-retry").length, 1, "a failed device action offers Retry");
  assert.equal(galleryOpen(ui), true);

  await clickRetry(ui);
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 2);
  assert.equal(ui.callsTo("POST", "/api/ai/run").length, 0, "retrying a device action never sends its title to the AI");
});

test("a retry needs a real click", async () => {
  const ui = await openSamples({ route: makeRoute({ action: () => { throw httpError(400, "再生中の曲がありません。"); } }) });
  await pick(ui, "sleep_15");
  await clickRetry(ui, false);
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 1);
  await clickRetry(ui, true);
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 2);
});

test("a dropped connection during a local action is reported and releases the gallery", async () => {
  const ui = await openSamples({ route: makeRoute({ action: () => { throw new TypeError("Failed to fetch"); } }) });
  await pick(ui, "sleep_15");
  assert.match(ui.feedHtml(), /サーバーとの接続が中断されました/);
  assert.equal(galleryOpen(ui), true);
});

test("retrying a failed AI sample still goes through the AI path", async () => {
  let attempts = 0;
  const ui = await openSamples({
    route: makeRoute({ run: () => { attempts += 1; if (attempts === 1) throw httpError(500, "AI failed"); return { reply: "ok" }; } })
  });
  await pick(ui, "related");
  assert.match(ui.feedHtml(), /AI failed/);
  await clickRetry(ui);
  assert.equal(ui.callsTo("POST", "/api/ai/run").length, 2);
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 0);
});

test("editing an AI sample preserves drafts and never sends on an IME commit", async () => {
  const ui = await openSamples();
  const edit = buttonsWith(ui.galleryHtml(), "data-ai-edit-sample");
  assert.deepEqual(edit.map((b) => b.value).sort(), [...AI_IDS].sort());
  const input = ui.el("#rytmAiPromptInput");
  const button = edit.find((b) => b.value === "ask_sound");
  input.value = "未送信";
  galleryClick(ui, button);
  assert.equal(input.value, "未送信");
  input.value = "";
  galleryClick(ui, button, false);
  assert.equal(input.value, "");
  galleryClick(ui, button);
  assert.equal(input.value, CATALOG.find((s) => s?.id === "ask_sound").prompt);
  input.dispatch("keydown", { key: "Enter", isComposing: true });
  input.dispatch("keydown", { key: "Enter", keyCode: 229 });
  assert.equal(ui.callsTo("POST", "/api/ai/run").length, 0);
});

test("follow-ups quote only the answer explicitly picked, once, with a Unicode limit", async () => {
  const answer = "🎵".repeat(1801) + "<hidden>";
  const ui = await openSamples({ route: makeRoute({run: () => ({ reply: answer })}) });
  await pick(ui,"ask_sound");
  const [quote] = feedButtons(ui,"data-ai-quote");
  feedClick(ui,quote,false);
  assert.ok(!ui.agent.quotedAnswer);
  feedClick(ui,quote);
  assert.equal(ui.el("#rytmAiQuote").hidden,false);
  const input = ui.el("#rytmAiPromptInput");
  input.value = "もう少し詳しく";
  ui.el("#rytmAiSendBtn").dispatch("click",{isTrusted:true});
  await settle();
  const quoted = ui.callsTo("POST","/api/ai/run")[1].body.prompt;
  assert.equal(JSON.parse(quoted.split("\n")[1]).previous_answer,"🎵".repeat(1800)+"…");
  assert.ok(quoted.endsWith("もう少し詳しく"));
  assert.equal(ui.el("#rytmAiQuote").hidden,true);
  feedClick(ui,quote);
  ui.el("#rytmAiQuote").dispatch("click",{isTrusted:true});
  input.value = "別件";
  ui.el("#rytmAiSendBtn").dispatch("click",{isTrusted:true});
  await settle();
  assert.equal(ui.callsTo("POST","/api/ai/run")[2].body.prompt,"別件");
});

test("local reports never turn into an implicit AI quote", async () => {
  const ui = await openSamples();
  await pick(ui,"queue_report");
  assert.deepEqual(feedButtons(ui,"data-ai-quote"),[]);
});

test("clicks that did not come from the user do nothing", async () => {
  const ui = await openSamples();
  await pick(ui, "sleep_15", false);
  await pick(ui, "related", false);
  assert.equal(ui.calls.filter((c) => c.method === "POST").length, 0);
  assert.equal(bubbles(ui), 0);

  const offered = await offerEq();
  const before = offered.calls.length;
  await operate(offered, "save", false);
  assert.equal(offered.calls.length, before);
  assert.equal(eqPhase(offered), "offered");
});

test("preview, restore, save and undo walk the card through its states", async () => {
  const ui = await offerEq();
  await operate(ui, "preview");
  assert.equal(eqPhase(ui), "previewing");
  assert.match(ui.feedHtml(), /試聴中です。20秒たつと元のEQに戻ります。/);
  assert.deepEqual(eqOps(ui).map((b) => b.value), ["restore", "track", "save"]);

  await operate(ui, "restore");
  assert.equal(eqPhase(ui), "offered");

  await operate(ui, "preview");
  await operate(ui, "save");
  assert.equal(eqPhase(ui), "saved");
  assert.deepEqual(eqOps(ui).map((b) => b.value), ["undo"]);
  assert.match(ui.feedHtml(), /保存しました。すべての曲に適用されています。/);

  await operate(ui, "undo");
  assert.equal(eqPhase(ui), "undone");
  assert.deepEqual(eqOps(ui), []);
  assert.deepEqual(
    ui.callsTo("POST", "/api/ai/eq").map((c) => c.body),
    ["preview", "restore", "preview", "save", "undo"].map((operation) => ({ id: "eq-1", operation }))
  );
});

test("one-track EQ can take over a preview, end with the song, or be restored", async () => {
  const ui = await offerEq();
  assert.match(ui.feedHtml(), /125 Hz \+1\.25 dB/);
  assert.match(ui.feedHtml(), /この曲だけ/);
  await operate(ui, "preview");
  await operate(ui, "track");
  assert.equal(eqPhase(ui), "track");
  assert.match(ui.feedHtml(), /停止するか曲が変わると元のEQに戻ります/);
  assert.deepEqual(eqOps(ui).map((b) => b.value), ["restore", "save"]);
  ui.agent.onAiStep({ kind: "eq_status", id: "eq-1", status: "restored" });
  assert.equal(eqPhase(ui), "offered");
  await operate(ui, "track");
  await operate(ui, "restore");
  assert.equal(eqPhase(ui), "offered");
  assert.deepEqual(ui.callsTo("POST", "/api/ai/eq").map((c) => c.body.operation),
    ["preview", "track", "track", "restore"]);
});

test("an EQ receipt for a different card cannot change this one", async () => {
  const ui = await offerEq({ eq: () => ({ id: "other", status: "saved" }) });
  await operate(ui, "save");
  assert.equal(eqPhase(ui), "offered");
  assert.match(ui.feedHtml(), /解釈できないEQの状態/);
});

test("a refused EQ operation shows the reason on the card and leaves it usable", async () => {
  const ui = await offerEq({ eq: () => { throw httpError(400, "デスクトップ版で曲か動画を再生してから試聴してください。"); } });
  await operate(ui, "preview");
  assert.equal(eqPhase(ui), "offered");
  assert.match(ui.feedHtml(), /デスクトップ版で曲か動画を再生してから試聴してください。/);
  assert.equal(eqOp(ui, "preview").disabled, false);
  assert.equal(eqOp(ui, "save").disabled, false);
});

test("a card whose preview or undo is gone on the server stops offering it", async () => {
  const stale = () => { throw httpError(400, "この提案は期限切れです。もう一度音質を選んでください。"); };
  const ui = await offerEq({ eq: (body) => (body.operation === "restore" || body.operation === "undo" ? stale() : { id: body.id, status: EQ_STATUS_FOR[body.operation] }) });
  await operate(ui, "preview");
  assert.equal(eqPhase(ui), "previewing");
  await operate(ui, "restore");
  assert.equal(eqPhase(ui), "offered", "no preview is running, so the card says so");
  assert.ok(!ui.feedHtml().includes("期限切れです。もう一度音質"), "and does not show a confusing error");

  await operate(ui, "save");
  assert.deepEqual(eqOps(ui).map((b) => b.value), ["undo"]);
  await operate(ui, "undo");
  assert.equal(eqPhase(ui), "saved");
  assert.deepEqual(eqOps(ui), [], "an undo the server refuses is no longer offered");
  assert.match(ui.feedHtml(), /ここからは取り消せません/);
});

test("a dropped connection does not change what the card believes", async () => {
  const ui = await offerEq({ eq: (body) => { if (body.operation === "restore") throw new TypeError("Failed to fetch"); return { id: body.id, status: "preview" }; } });
  await operate(ui, "preview");
  await operate(ui, "restore");
  assert.equal(eqPhase(ui), "previewing", "the preview may still be running");
  assert.match(ui.feedHtml(), /サーバーとの接続が中断されました/);
  assert.equal(eqOp(ui, "restore").disabled, false);
});

test("an unreadable EQ status is reported instead of guessed", async () => {
  const ui = await offerEq({ eq: (body) => ({ id: body.id, status: "bogus" }) });
  await operate(ui, "save");
  assert.equal(eqPhase(ui), "offered");
  assert.match(ui.feedHtml(), /解釈できないEQの状態/);
});

test("eq_status events update the card and never add a chat message", async () => {
  const ui = await offerEq();
  const bubblesBefore = bubbles(ui);
  const emit = (status, id = "eq-1") => ui.agent.onAiStep({ kind: "eq_status", id, status });

  emit("preview");
  assert.equal(eqPhase(ui), "previewing");
  emit("restored");
  assert.equal(eqPhase(ui), "offered");
  emit("saved");
  assert.equal(eqPhase(ui), "saved");
  assert.deepEqual(eqOps(ui).map((b) => b.value), ["undo"]);
  emit("expired");
  assert.equal(eqPhase(ui), "saved", "an expired undo keeps the saved state");
  assert.deepEqual(eqOps(ui), []);
  assert.match(ui.feedHtml(), /ここからは取り消せません/);

  emit("preview", "someone-elses-offer");
  emit("not-a-status");
  ui.i18n.setLocale("en");
  await settle();
  assert.equal(bubbles(ui), bubblesBefore, "a full redraw shows no extra message");
  assert.ok(!ui.feedHtml().includes("eq_status"), "no trace step is recorded for status events");
});

test("an unsaved offer that expires says so and can be rebuilt from its sample", async () => {
  const ui = await offerEq();
  ui.agent.onAiStep({ kind: "eq_status", id: "eq-1", status: "expired" });
  assert.equal(eqPhase(ui), "expired");
  assert.match(ui.feedHtml(), /この提案は期限切れです/);
  const again = feedButtons(ui, "data-ai-eq-again");
  assert.equal(again.length, 1);
  feedClick(ui, again[0]);
  await settle();
  const actions = ui.callsTo("POST", "/api/ai/action");
  assert.equal(actions.length, 2);
  assert.equal(actions[1].body.action, "eq_warm");
});

test("rebuilding an offer waits while another request is running", async () => {
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const ui = await offerEq({ run: () => gate.then(() => ({ reply: "done" })) });
  ui.agent.onAiStep({ kind: "eq_status", id: "eq-1", status: "expired" });
  const sending = ui.agent.sendPrompt("別の質問");
  await settle();
  feedClick(ui, feedButtons(ui, "data-ai-eq-again")[0]);
  await settle();
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 1, "no second device action while the AI is working");
  release();
  await sending;
  feedClick(ui, feedButtons(ui, "data-ai-eq-again")[0]);
  await settle();
  assert.equal(ui.callsTo("POST", "/api/ai/action").length, 2, "and it works once the AI is done");
});

test("a previewing card falls back to offered when another offer takes over the preview", async () => {
  const ui = await offerEq();
  ui.agent.onAiStep({ kind: "eq_status", id: "eq-1", status: "preview" });
  ui.agent.onAiStep({ kind: "eq_status", id: "eq-1", status: "restored" });
  assert.equal(eqPhase(ui), "offered");
  assert.equal(eqOp(ui, "preview").disabled, false);
});

test("eq_offer events from a conversation land on that run's message, once", async () => {
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const ui = await openSamples({ route: makeRoute({ run: () => gate.then(() => ({ reply: "提案しました。" })) }) });
  const sending = ui.agent.sendPrompt("EQを提案して");
  await settle();
  const runId = ui.agent.activeRunId;
  const offer = { kind: "eq_offer", run_id: runId, eq: eqOffer({ id: "eq-chat" }), summary: "会話からの提案", action: "eq_vocal" };

  ui.agent.onAiStep(offer);
  ui.agent.onAiStep(offer);
  assert.equal((ui.feedHtml().match(/class="rytm-ai-eq-card"/g) || []).length, 1);
  assert.match(ui.feedHtml(), /会話からの提案/);
  assert.equal(bubbles(ui), 2, "one question and one answer");
  assert.ok(!ui.feedHtml().includes("eq_offer"), "the offer is a card, not a trace step");

  ui.agent.onAiStep({ kind: "eq_offer", run_id: "another-run", eq: eqOffer({ id: "eq-other" }) });
  assert.ok(!ui.feedHtml().includes("eq-other"), "offers from a different run are ignored while this run is active");

  release();
  await sending;
  assert.match(ui.feedHtml(), /提案しました。/);
  assert.equal((ui.feedHtml().match(/class="rytm-ai-eq-card"/g) || []).length, 1);
});

test("eq_offer events from outside this page open their own message", async () => {
  const ui = await openSamples();
  ui.agent.onAiStep({ kind: "eq_offer", eq: eqOffer({ id: "eq-solo" }), summary: "x" });
  assert.equal(bubbles(ui), 1);
  assert.ok(!ui.feedHtml().includes("rytm-ai-running-pill"), "an offer with no run never leaves a spinner behind");

  ui.agent.onAiStep({ kind: "eq_offer", run_id: "cli-1", eq: eqOffer({ id: "eq-cli" }) });
  assert.equal(bubbles(ui), 2);
  assert.equal((ui.feedHtml().match(/rytm-ai-running-pill/g) || []).length, 1, "a run that is still going shows it");
  ui.agent.onAiStep({ kind: "final", run_id: "cli-1" });
  assert.ok(!ui.feedHtml().includes("rytm-ai-running-pill"));

  ui.agent.onAiStep({ kind: "eq_offer", summary: "no eq" });
  assert.equal(bubbles(ui), 2, "a malformed offer is dropped");
});

test("EQ card text from the server is escaped and the bars follow the gains", async () => {
  const ui = await offerEq({ offer: { title: "<script>alert(1)</script>", bands_db: [3, -3, 0, 0, 0, 0, 0, 0, 0, 0] } });
  const html = ui.feedHtml();
  assert.ok(!html.includes("<script>"));
  assert.match(html, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/);
  assert.match(html, /rytm-ai-eq-bar is-boost" style="--eq-h:100%"/);
  assert.match(html, /rytm-ai-eq-bar is-cut" style="--eq-h:100%"/);
  assert.match(html, /32 Hz \+3\.0 dB, 64 Hz -3\.0 dB/);
});

test("language changes redraw cards and rows in the new language", async () => {
  const ui = await offerEq();
  assert.match(ui.feedHtml(), /試聴は20秒間です/);
  ui.i18n.setLocale("en");
  await settle();
  assert.match(ui.feedHtml(), /Preview plays for 20 seconds\. Saving applies it to every track\./);
  assert.match(ui.feedHtml(), />Preview</);
  assert.match(ui.galleryHtml(), /On device/);
  assert.match(ui.el("#rytmAiGallerySearch").getAttribute("placeholder"), /Search by name or detail/);
});

test("playlist proposals from the conversation still arrive as approval cards", async () => {
  const ui = await openSamples();
  ui.agent.onAiStep({ kind: "playlist_proposal", proposal: proposal({ proposal_id: "prop-ws" }) });
  assert.match(ui.feedHtml(), /data-ai-proposal-approve="prop-ws"/);
  ui.agent.onAiStep({ kind: "playlist_proposal", proposal: proposal({ proposal_id: "prop-ws" }) });
  assert.equal((ui.feedHtml().match(/data-ai-proposal-approve=/g) || []).length, 1);
});

test("a plain prompt keeps the original request shape", async () => {
  const ui = await openSamples();
  await ui.agent.sendPrompt("再生状況を教えて");
  const [run] = ui.callsTo("POST", "/api/ai/run");
  assert.deepEqual(Object.keys(run.body).sort(), ["prompt", "provider", "run_id"]);
  assert.equal(run.body.prompt, "再生状況を教えて");
  assert.ok(!ui.feedHtml().includes("rytm-ai-msg-tag"), "only samples carry a tag");
});

test("the Codex model buttons fill the field and change nothing that is saved", async () => {
  const ui = createUi({ route: makeRoute() });
  ui.agent.open();
  await settle();
  const picks = buttonsWith(ui.agent.drawer.innerHTML, "data-codex-model");
  assert.deepEqual(picks.map((b) => b.value), ["auto", "gpt-6.3-astra"]);
  assert.match(ui.agent.drawer.innerHTML, /自動 \(auto\)/);
  assert.match(ui.agent.drawer.innerHTML, /GPT-6\.3 Astra \(gpt-6\.3-astra\)/);
  assert.match(ui.el("#rytmAiModelDatalist").innerHTML, /value="gpt-6\.3-astra"/);

  const input = ui.el("#rytmAiModelInput");
  const picker = ui.el("#rytmAiCodexModelPicks");
  assert.equal(input.value, "gpt-5.4", "the saved model is shown untouched");
  const before = ui.calls.length;
  picker.dispatch("click", { target: picks[1], isTrusted: true });
  assert.equal(input.value, "gpt-6.3-astra");
  picker.dispatch("click", { target: picks[0], isTrusted: true });
  assert.equal(input.value, "auto");
  assert.equal(ui.calls.length, before, "nothing is sent to the server");
  assert.equal(ui.agent.readProviderFormPayload().model, "auto", "Save & Test would send what the field shows");

  ui.i18n.setLocale("en");
  await settle();
  assert.equal(input.value, "auto", "redrawing the form does not put the saved value back by itself");
  assert.equal(ui.el("#rytmAiStatusText").textContent, "Codex CLI · gpt-5.4", "the saved model is still the connected one");
});

test("the Codex model buttons ignore synthetic clicks and only show for Codex CLI", async () => {
  const ui = createUi({ route: makeRoute() });
  ui.agent.open();
  await settle();
  const [auto] = buttonsWith(ui.agent.drawer.innerHTML, "data-codex-model");
  const input = ui.el("#rytmAiModelInput");
  input.value = "keep-me";
  ui.el("#rytmAiCodexModelPicks").dispatch("click", { target: auto, isTrusted: false });
  assert.equal(input.value, "keep-me");

  assert.equal(ui.el("#rytmAiCodexModelPicks").classList.contains("hidden"), false);
  ui.agent.selectedProvider = "ollama";
  ui.agent.syncProviderFormFromSelection();
  assert.equal(ui.el("#rytmAiCodexModelPicks").classList.contains("hidden"), true);
});

test("the drawer has three tabs with the samples tab between chat and setup", async () => {
  const ui = createUi({ route: makeRoute() });
  ui.agent.open();
  const tabs = [...ui.agent.drawer.innerHTML.matchAll(/data-ai-tab="(\w+)"/g)].map((m) => m[1]);
  assert.deepEqual(tabs, ["chat", "samples", "providers"]);
});

test("everything the page renders is well-formed HTML", async () => {
  const empty = createUi({ route: makeRoute() });
  empty.agent.open();
  await settle();
  assertWellFormed(empty.agent.drawer.innerHTML, "drawer shell");
  assertWellFormed(empty.feedHtml(), "empty chat");

  const ui = await openSamples({
    route: makeRoute({
      action: (body) => (body.action === "focus_25"
        ? { action: body.action, reply: "候補", proposal: proposal() }
        : { action: body.action, reply: "説明", eq: eqOffer({ dominant_band: 2 }) })
    })
  });
  assertWellFormed(ui.galleryHtml(), "gallery list");
  assertWellFormed(ui.chipsHtml(), "gallery chips");
  const search = ui.el("#rytmAiGallerySearch");
  search.value = "zzz";
  search.dispatch("input");
  assertWellFormed(ui.galleryHtml(), "gallery without matches");
  search.value = "";
  search.dispatch("input");
  await pick(ui, "focus_25");
  await pick(ui, "eq_warm");
  ui.agent.onAiStep({ kind: "eq_status", id: "eq-1", status: "saved" });
  assertWellFormed(ui.feedHtml(), "chat with a proposal and an EQ card");

  const failing = await openSamples({ route: makeRoute({ samples: () => { throw httpError(500, "boom <b>"); } }) });
  assertWellFormed(failing.galleryHtml(), "gallery error");
});

test("every class that ends up on a rendered element is defined in the page's CSS", async () => {
  const ui = await openSamples({
    route: makeRoute({ config: { provider: "codex_cli", model: "auto", connected: false } })
  });
  const html = [ui.agent.drawer.innerHTML, ui.galleryHtml(), ui.chipsHtml(), ui.noticeHtml()];
  ui.el("#rytmAiGallerySearch").value = "zzz";
  ui.el("#rytmAiGallerySearch").dispatch("input");
  html.push(ui.galleryHtml(), ui.chipsHtml());

  for (const [id, over] of [["offered", {}], ["offered-no-preview", { native: false }], ["previewing", {}], ["saved", {}], ["saved-final", {}], ["undone", {}], ["expired", {}]]) {
    ui.agent.onAiStep({ kind: "eq_offer", eq: eqOffer({ id, ...over }), action: "eq_warm", summary: id });
  }
  const status = (id, ...list) => list.forEach((s) => ui.agent.onAiStep({ kind: "eq_status", id, status: s }));
  status("previewing", "preview");
  status("saved", "saved");
  status("saved-final", "saved", "expired");
  status("undone", "saved", "undone");
  status("expired", "expired");
  ui.agent.onAiStep({ kind: "playlist_proposal", proposal: proposal() });
  html.push(ui.feedHtml());

  const withTags = await openSamples({ route: makeRoute({ action: () => { throw httpError(400, "e"); } }) });
  await pick(withTags, "sleep_15");
  await pick(withTags, "related");
  html.push(withTags.feedHtml());

  const { ui: found, env } = await answerWith([0, 1, 2, 3, 4, 5].map((n) => cand(n)));
  html.push(found.feedHtml());
  feedClick(found, mediaMore(found));
  html.push(found.feedHtml());
  env.gate = new Promise(() => {});
  feedClick(found, mediaButtons(found)[0]);
  await settle();
  html.push(found.feedHtml());
  const { ui: started } = await answerWith([cand(0)]);
  feedClick(started, mediaButtons(started)[0]);
  await settle();
  html.push(started.feedHtml());
  const { ui: refused } = await answerWith([cand(0)], { result: false });
  feedClick(refused, mediaButtons(refused)[0]);
  await settle();
  html.push(refused.feedHtml());

  const empty = createUi({ route: makeRoute() });
  empty.agent.open();
  await settle();
  html.push(empty.feedHtml());
  const failing = await openSamples({ route: makeRoute({ samples: () => { throw httpError(500, "boom"); } }) });
  html.push(failing.galleryHtml());

  const css = readUi("styles/kodama.css") + ui.document.getElementById("rytmAiAgentStyles").textContent;
  const classes = new Set(html.flatMap((chunk) => [...chunk.matchAll(/class="([^"]*)"/g)].flatMap((m) => m[1].split(/\s+/))));
  const unstyled = [...classes].filter((name) => {
    const ours = /^rytm-ai-(gallery|sample|eq|codex|media|msg-tag|msg-role-end|empty-cta)/.test(name);
    const modifier = /^is-/.test(name) && name !== "is-local";
    return (ours || modifier) && !new RegExp(`\\.${name}(?![\\w-])`).test(css);
  });
  assert.deepEqual(unstyled, [], "rendered classes without a CSS rule");
  for (const name of ["rytm-ai-sample", "is-ai", "is-local", "is-strongest", "is-boost", "is-cut", "is-empty", "is-error", "rytm-ai-msg-tag", "rytm-ai-msg-role-end", "rytm-ai-media-item", "rytm-ai-media-more", "rytm-ai-media-open", "is-busy", "is-done"]) {
    assert.ok(classes.has(name), `${name} was rendered`);
  }
  assert.ok(![...classes].some((name) => /^rytm-ai-sample[^-]/.test(name)), "no class is fused with its neighbour");
});

test("the tab strip is laid out for three tabs and the gallery adapts to narrow drawers", () => {
  assert.match(readUi("js/ai-agent.js"), /\.rytm-ai-tabs \{\s*display: grid;\s*grid-template-columns: repeat\(3, minmax\(0, 1fr\)\);/);
  const css = readUi("styles/kodama.css");
  assert.match(css, /@media \(max-width: 440px\) \{[\s\S]*\.rytm-ai-sample \{[\s\S]*flex-direction: column;/);
  assert.match(css, /\.rytm-ai-gallery-group-title \{[^}]*position: sticky;/);
  assert.match(css, /\.rytm-ai-sample \{[^}]*min-height: 48px;/);
});

function dictionaries() {
  const src = readUi("js/i18n.js");
  const en = src.indexOf("\n    en: {");
  const ja = src.indexOf("\n    ja: {");
  assert.ok(en > 0 && ja > en, "locale tables found");
  const entries = (text) => new Map([...text.matchAll(/^ {6}([a-z0-9_]+): "((?:[^"\\]|\\.)*)",?\r?$/gm)].map((m) => [m[1], m[2]]));
  return { en: entries(src.slice(en, ja)), ja: entries(src.slice(ja)) };
}

test("every AI Copilot string key the page uses exists in English and Japanese with matching placeholders", () => {
  const { en, ja } = dictionaries();
  const source = readUi("js/ai-agent.js");
  // ai_prompt_label is optional: promptLabel() has its own fallback text.
  const optional = new Set(["ai_prompt_label"]);
  const keys = new Set([...source.matchAll(/"(ai_[a-z0-9_]+)"/g)].map((m) => m[1]).filter((key) => !optional.has(key)));
  for (const group of ["sound", "mix", "playback", "insights", "discover", "video", "other"]) keys.add(`ai_gallery_group_${group}`);
  const placeholders = (text) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join(",");
  assert.deepEqual([...keys].filter((key) => !en.get(key) || !ja.get(key)), [], "keys missing from en or ja");
  assert.deepEqual([...keys].filter((key) => placeholders(en.get(key)) !== placeholders(ja.get(key))), [], "placeholders differ between en and ja");
  const untranslated = [...keys].filter(
    (key) => /^ai_(gallery|eq|sample|reply)_|^ai_tab_samples$|^ai_codex_model_/.test(key) && key !== "ai_codex_model_astra" && en.get(key) === ja.get(key)
  );
  assert.deepEqual(untranslated, [], "new keys left untranslated");
});

const COPILOT_RS = path.join(ROOT, "crates", "rytm-core", "src", "copilot.rs");
const TYPES_RS = path.join(ROOT, "crates", "rytm-core", "src", "types.rs");

test("group order and names match rytm_core::copilot::Group", async (t) => {
  if (!fs.existsSync(COPILOT_RS)) return t.skip("copilot.rs is not in this checkout");
  const rust = fs.readFileSync(COPILOT_RS, "utf8");
  const all = /pub const ALL: \[Self; \d+\] = \[([^\]]*)\]/.exec(rust);
  assert.ok(all, "Group::ALL found in copilot.rs");
  const order = [...all[1].matchAll(/Self::(\w+)/g)].map((m) => m[1].toLowerCase());
  assert.ok(order.length >= 6);

  const reversed = [...order].reverse().map((group) => ({ id: `s_${group}`, group, title: group, detail: group }));
  const ui = await openSamples({ route: makeRoute({ samples: reversed }) });
  assert.deepEqual(sectionOrder(ui), order, "sections follow Group::ALL");

  const { en, ja } = dictionaries();
  const labels = [...rust.matchAll(/Self::(\w+) => \("([^"]+)", "([^"]+)"\)/g)];
  assert.equal(labels.length, order.length, "label pairs found");
  for (const [, variant, english, japanese] of labels) {
    const key = `ai_gallery_group_${variant.toLowerCase()}`;
    assert.equal(en.get(key), english, `${key} (en)`);
    assert.equal(ja.get(key), japanese, `${key} (ja)`);
  }
});

test("the preview length and band list shown on EQ cards match the Rust constants", async (t) => {
  if (!fs.existsSync(COPILOT_RS) || !fs.existsSync(TYPES_RS)) return t.skip("Rust sources are not in this checkout");
  const secs = /pub const PREVIEW_SECS: u64 = (\d+);/.exec(fs.readFileSync(COPILOT_RS, "utf8"));
  const hz = /pub const EQ_FREQUENCIES_HZ: \[f32; 10\] = \[([^\]]+)\]/.exec(fs.readFileSync(TYPES_RS, "utf8"));
  assert.ok(secs && hz, "constants found");
  const ui = await offerEq();
  assert.ok(ui.feedHtml().includes(`試聴は${secs[1]}秒間です`), "preview seconds");
  const rendered = /aria-label="帯域ごとのEQ補正: ([^"]+)"/.exec(ui.feedHtml());
  const shown = [...rendered[1].matchAll(/(\d+) Hz/g)].map((m) => Number(m[1]));
  assert.deepEqual(shown, hz[1].split(",").map((v) => v.trim()).filter(Boolean).map(Number.parseFloat));
});

test("candidates sit under the answer as buttons showing title, artist or channel, length and axis", async () => {
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const ui = await openSamples({ route: makeRoute({ run: () => gate }) });
  wirePlayer(ui);
  const sending = ui.agent.sendPrompt("夜に聴く曲を探して");
  await settle();
  ui.agent.onAiStep(finalStep(ui.agent.activeRunId, [0, 1, 2, 3, 4, 5].map((n) => cand(n))));
  assert.equal(mediaButtons(ui).length, 0, "the list waits for the answer text");
  release({ reply: "ジャズを探しました。" });
  await sending;

  const html = ui.feedHtml();
  assertWellFormed(html, "answer with candidates");
  const at = (text) => html.indexOf(text);
  assert.ok(at("ジャズを探しました。") < at("rytm-ai-media-head") && at("rytm-ai-media-head") < at("data-ai-quote"), "between the answer and the follow-up button");
  assert.match(html, /検索で見つかった候補/);
  assert.deepEqual(mediaIds(ui), [0, 1, 2].map((n) => cand(n).id), "the first three show");
  assert.match(html, /<span class="rytm-ai-media-name">候補0<\/span>/);
  assert.match(html, /<span class="rytm-ai-media-byline">歌手0<\/span>/);
  assert.match(html, /<span class="rytm-ai-media-axis" data-axis="music">音楽<\/span>/);
  assert.match(html, /<span class="rytm-ai-media-axis" data-axis="youtube">動画<\/span>/);
  assert.match(html, /<span class="rytm-ai-media-time">1:00<\/span>/);
  assert.match(html, /aria-label="候補1を再生（チャンネル1 · 動画 · 1:01）"/);
  assert.match(html, /aria-expanded="false"[^>]*>ほか3件を表示</);

  feedClick(ui, mediaMore(ui), false);
  assert.equal(mediaButtons(ui).length, 3, "a synthetic click does not expand");
  feedClick(ui, mediaMore(ui));
  assert.deepEqual(mediaIds(ui), [0, 1, 2, 3, 4, 5].map((n) => cand(n).id));
  assert.match(ui.feedHtml(), /aria-expanded="true"[^>]*>表示を減らす</);
  feedClick(ui, mediaMore(ui));
  assert.equal(mediaButtons(ui).length, 3);

  ui.i18n.setLocale("en");
  await settle();
  assert.match(ui.feedHtml(), /Found by search/);
  assert.match(ui.feedHtml(), /<span class="rytm-ai-media-axis" data-axis="youtube">Video<\/span>/);
  assert.match(ui.feedHtml(), /aria-label="Play 候補1 \(チャンネル1 · Video · 1:01\)"/);
  assert.match(ui.feedHtml(), /aria-expanded="false"[^>]*>Show 3 more</);
});

test("the HTTP result alone is enough, and a socket copy of the same run adds nothing", async () => {
  const { ui } = await answerWith([cand(0), cand(1), cand(0)]);
  assert.deepEqual(mediaIds(ui), [cand(0).id, cand(1).id], "a repeated candidate shows once");
  assert.equal(mediaMore(ui), undefined, "three or fewer need no expander");
  const [message] = assistants(ui);
  ui.agent.onAiStep(finalStep(message.runId, [cand(0), cand(1)]));
  ui.agent.onAiStep(finalStep(message.runId, [cand(2), cand(3)]));
  assert.deepEqual(mediaIds(ui), [cand(0).id, cand(1).id], "the first list a run delivers is the one kept");
  assert.equal((ui.feedHtml().match(/rytm-ai-media-head/g) || []).length, 1);
});

test("a socket copy that arrives after the HTTP result still lands on its own answer, once", async () => {
  const ui = await openSamples({ route: makeRoute({ run: () => ({ reply: "先に届いた答え" }) }) });
  wirePlayer(ui);
  await ui.agent.sendPrompt("一つ目");
  await ui.agent.sendPrompt("二つ目");
  const [one] = assistants(ui);
  assert.equal(mediaButtons(ui).length, 0);
  ui.agent.onAiStep(finalStep(one.runId, [cand(0)]));
  ui.agent.onAiStep(finalStep(one.runId, [cand(2)]));
  assert.deepEqual(mediaButtons(ui).map((button) => [button.value, button.dataset.mediaId]), [[one.id, cand(0).id]], "only the first answer got a row");
  assert.match(ui.feedHtml(), /先に届いた答え/);
});

test("a run started outside this page shows its candidates when its final step arrives", async () => {
  const ui = await openSamples();
  wirePlayer(ui);
  ui.agent.onAiStep(finalStep("never-seen", [cand(0)]));
  assert.equal(bubbles(ui), 0, "a final step for an unknown run opens nothing");
  ui.agent.onAiStep({ kind: "tool_start", run_id: "cli-1", tool_name: "search_music", step: 1 });
  ui.agent.onAiStep(finalStep("cli-1", [cand(0), cand(1)], { summary: "CLIからの回答" }));
  assert.deepEqual(mediaIds(ui), [cand(0).id, cand(1).id]);
  assert.match(ui.feedHtml(), /CLIからの回答/);
});

test("candidates stay with their own run: other, earlier and cancelled runs attach nothing", async () => {
  const resolvers = [];
  const ui = await openSamples({ route: makeRoute({ run: () => new Promise((resolve) => resolvers.push(resolve)) }) });
  wirePlayer(ui);

  const first = ui.agent.sendPrompt("一回目");
  await settle();
  const firstRun = ui.agent.activeRunId;
  ui.agent.onAiStep(finalStep("someone-else", [cand(8)]));
  ui.agent.onAiStep({ kind: "final", summary: "no run id", detail: { media: [cand(8)] } });
  resolvers[0]({ reply: "一回目の答え", steps: [finalStep("someone-else", [cand(8)]), finalStep(firstRun, [cand(2)])] });
  await first;

  const second = ui.agent.sendPrompt("二回目");
  await settle();
  const secondRun = ui.agent.activeRunId;
  ui.agent.onAiStep(finalStep(firstRun, [cand(4)]));
  resolvers[1]({ reply: "二回目の答え", steps: [finalStep(secondRun, [cand(6)])] });
  await second;
  ui.agent.onAiStep(finalStep(firstRun, [cand(4)]));
  ui.agent.onAiStep(finalStep(secondRun, [cand(4)]));

  const [one, two] = assistants(ui);
  const pairs = () => mediaButtons(ui).map((button) => [button.value, button.dataset.mediaId]);
  assert.deepEqual(pairs(), [[one.id, cand(2).id], [two.id, cand(6).id]]);

  const third = ui.agent.sendPrompt("三回目");
  await settle();
  const thirdRun = ui.agent.activeRunId;
  ui.agent.cancelActiveRun();
  ui.agent.onAiStep(finalStep(thirdRun, [cand(8)]));
  resolvers[2]({ reply: "取り消した後に届いた答え", steps: [finalStep(thirdRun, [cand(8)])] });
  await third;
  assert.equal(mediaButtons(ui).length, 2, "the cancelled run shows no candidates");
  assert.deepEqual(pairs(), [[one.id, cand(2).id], [two.id, cand(6).id]]);
});

test("only well-formed candidates become buttons, at most six", async () => {
  const bad = [
    ["an unknown axis", { axis: "video" }],
    ["an axis in another case", { axis: "YouTube" }],
    ["no axis", { axis: undefined }],
    ["an id one character short", { id: "abcdefghij" }],
    ["an id one character long", { id: "abcdefghijkl" }],
    ["an id ending in a newline", { id: "abcdefghij\n" }],
    ["a full-width id", { id: "ａｂｃｄｅｆｇｈｉｊｋ" }],
    ["an id with a space", { id: "abcde fghij" }],
    ["an id with a slash", { id: "abcde/fghij" }],
    ["a numeric id", { id: 12345678901 }],
    ["no title", { title: undefined }],
    ["a blank title", { title: " \t\n " }],
    ["a title of invisible characters only", { title: String.fromCharCode(0x200b, 0x202e, 7) }],
    ["a title that is not text", { title: 42 }]
  ];
  for (const [label, over] of bad) {
    const { ui } = await answerWith([cand(0), cand(2, over)]);
    assert.deepEqual(mediaIds(ui), [cand(0).id], label);
  }
  const { ui: mixed } = await answerWith([null, "text", 5, [], { id: cand(0).id }, cand(0)]);
  assert.deepEqual(mediaIds(mixed), [cand(0).id], "entries that are not candidates are skipped");

  const { ui: crowded } = await answerWith([0, 1, 2, 3, 4, 5, 6, 7].map((n) => cand(n)));
  feedClick(crowded, mediaMore(crowded));
  assert.deepEqual(mediaIds(crowded), [0, 1, 2, 3, 4, 5].map((n) => cand(n).id), "the seventh and eighth never show");

  const { ui: absent } = await answerWith([]);
  assert.doesNotMatch(absent.feedHtml(), /rytm-ai-media/);
  const { ui: notAList } = await answerWith({ 0: cand(0) });
  assert.doesNotMatch(notAList.feedHtml(), /rytm-ai-media/);
});

test("candidate text is cleaned, capped and escaped wherever it is written", async () => {
  const bidi = String.fromCharCode(0x202e);
  const zero = String.fromCharCode(0x200b);
  const bell = String.fromCharCode(7);
  const hostile = '<img src=x onerror="alert(1)"> & \'q\'';
  const dollars = "Ca$h $$$ $& $'";
  const { ui, env } = await answerWith([
    cand(0, { title: hostile, byline: hostile }),
    cand(2, { title: `${bidi}evil${zero}${bell} title\n\n  next`, byline: "あ".repeat(500) }),
    cand(4, { title: dollars })
  ]);
  const html = ui.feedHtml();
  assertWellFormed(html, "hostile candidate text");
  assert.doesNotMatch(html, /<img/);
  assert.match(html, /<span class="rytm-ai-media-name">&lt;img src=x onerror=&quot;alert\(1\)&quot;&gt; &amp; 'q'<\/span>/);
  assert.match(html, /title="&lt;img src=x onerror=&quot;alert\(1\)&quot;&gt; &amp; &#39;q&#39;"/);
  assert.ok(![bidi, zero, bell].some((ch) => html.includes(ch)), "invisible and control characters are removed");
  assert.match(html, /<span class="rytm-ai-media-name">evil title next<\/span>/);
  const long = /<span class="rytm-ai-media-byline">(あ+…)<\/span>/.exec(html);
  assert.ok(long && Array.from(long[1]).length === 120, "a long byline is cut to 120 characters");
  assert.match(html, /<span class="rytm-ai-media-name">Ca\$h \$\$\$ \$&amp; \$'<\/span>/);
  assert.match(html, /aria-label="[^"]*Ca\$h \$\$\$ \$&amp; \$&#39;/);

  feedClick(ui, mediaButtons(ui)[2]);
  await settle();
  assert.deepEqual(env.played, [{ id: cand(4).id, axis: "music" }]);
  assert.match(ui.feedHtml(), /✓ 再生を開始しました: Ca\$h \$\$\$ \$&amp; \$'/);
});

test("a length that is not a positive whole number of milliseconds is left out, not guessed", async () => {
  const lengths = [[12345, "0:12"], [3725000, "1:02:05"], [0, ""], [-5, ""], [1.5, ""], [Infinity, ""], [1e12, ""], ["60000", ""], [null, ""]];
  for (const [duration_ms, shown] of lengths) {
    const { ui } = await answerWith([cand(0, { duration_ms })]);
    const time = /<span class="rytm-ai-media-time">([^<]*)<\/span>/.exec(ui.feedHtml());
    assert.equal(time ? time[1] : "", shown, `duration_ms ${String(duration_ms)}`);
    assert.equal(mediaButtons(ui).length, 1, "the candidate still shows without a length");
  }
});

test("a click starts exactly that item on its own axis, once, and only a real click counts", async () => {
  const { ui, env } = await answerWith([cand(0), cand(1), cand(2)]);
  const [song, video, other] = mediaButtons(ui);
  const message = song.value;
  const forged = (dataset, disabled = false) => ({ dataset, disabled, closest(selector) { return selector === "[data-ai-media]" ? this : null; } });

  feedClick(ui, song, false);
  feedClick(ui, forged({ aiMedia: message, mediaAxis: "music", mediaId: "zzzzzzzzzzz" }));
  feedClick(ui, forged({ aiMedia: message, mediaAxis: "youtube", mediaId: song.dataset.mediaId }));
  feedClick(ui, forged({ aiMedia: "a_0", mediaAxis: "music", mediaId: song.dataset.mediaId }));
  feedClick(ui, forged(song.dataset, true));
  await settle();
  assert.deepEqual(env.played, [], "synthetic, unknown, mismatched and disabled targets start nothing");

  let release;
  env.gate = new Promise((resolve) => { release = resolve; });
  feedClick(ui, video);
  feedClick(ui, video);
  feedClick(ui, other);
  await settle();
  assert.deepEqual(env.played, [{ id: cand(1).id, axis: "youtube" }], "one start at a time, on the item's own axis");
  assert.ok(mediaButtons(ui).every((button) => button.disabled), "every candidate waits while one starts");
  assert.match(ui.feedHtml(), /再生を準備しています/);
  release();
  await settle();
  assert.match(ui.feedHtml(), /✓ 再生を開始しました: 候補1/);
  assert.ok(mediaButtons(ui).every((button) => !button.disabled));

  env.gate = null;
  feedClick(ui, song);
  await settle();
  assert.deepEqual(env.played, [{ id: cand(1).id, axis: "youtube" }, { id: cand(0).id, axis: "music" }]);
  assert.match(ui.feedHtml(), /✓ 再生を開始しました: 候補0/);
  assert.doesNotMatch(ui.feedHtml(), /再生を開始しました: 候補1/, "only the latest start is reported");
});

test("with the clock standing still every message still gets its own id", async () => {
  const ui = await openSamples({
    now: FROZEN_NOW,
    route: makeRoute({ run: (body) => ({ reply: `答え ${body.prompt}`, steps: [finalStep(body.run_id, [cand(0)])] }) })
  });
  wirePlayer(ui);
  await ui.agent.sendPrompt("一");
  await ui.agent.sendPrompt("二");
  await pick(ui, "sleep_15");
  await pick(ui, "eq_warm");
  ui.agent.onAiStep({ kind: "tool_start", run_id: "cli-9", tool_name: "search_music", step: 1 });
  ui.agent.onAiStep({ kind: "tool_start", run_id: "cli-10", tool_name: "search_music", step: 1 });

  const ids = ui.agent.messages.map((m) => m.id);
  assert.equal(ids.length, 10, "two prompts and two local actions are four messages each pair, plus two outside runs");
  assert.equal(new Set(ids).size, ids.length, "no two messages share an id");
  const quotes = [...ui.feedHtml().matchAll(/data-ai-quote="([^"]+)"/g)].map((m) => m[1]);
  assert.equal(quotes.length, 2);
  assert.equal(new Set(quotes).size, 2, "each answer's follow-up button names its own answer");
  const rows = mediaButtons(ui);
  assert.equal(rows.length, 2);
  assert.notEqual(rows[0].value, rows[1].value, "each answer's candidates belong to that answer");
});

test("starting an item in one answer clears the start notice of an older answer", async () => {
  const ui = await openSamples({
    now: FROZEN_NOW,
    route: makeRoute({ run: (body) => ({ reply: `答え ${body.prompt}`, steps: [finalStep(body.run_id, [cand(0), cand(2)])] }) })
  });
  const env = wirePlayer(ui);
  await ui.agent.sendPrompt("一");
  await ui.agent.sendPrompt("二");
  const [older, newer] = [0, 1].map((n) => mediaButtons(ui).filter((button) => button.dataset.mediaId === cand(0).id)[n]);
  feedClick(ui, older);
  await settle();
  assert.equal((ui.feedHtml().match(/再生を開始しました/g) || []).length, 1);
  feedClick(ui, newer);
  await settle();
  assert.equal((ui.feedHtml().match(/再生を開始しました/g) || []).length, 1, "only the newest start is reported");
  assert.equal(env.played.length, 2);
  assert.ok(ui.feedHtml().indexOf("再生を開始しました") > ui.feedHtml().indexOf("答え 二"), "it is the newer answer that reports it");
});

test("a start that fails is explained under the list, and the same button can try again", async () => {
  const { ui, env } = await answerWith([cand(0), cand(1)], { result: false });
  const [song] = mediaButtons(ui);
  feedClick(ui, song);
  await settle();
  assert.match(ui.feedHtml(), /role="alert">「候補0」を再生できませんでした。少し待ってからもう一度お試しください。/);
  assert.ok(mediaButtons(ui).every((button) => !button.disabled), "nothing stays locked");

  env.result = new Error("player exploded");
  feedClick(ui, song);
  await settle();
  assert.match(ui.feedHtml(), /role="alert"/);

  env.result = "yes";
  feedClick(ui, song);
  await settle();
  assert.match(ui.feedHtml(), /role="alert"/, "only an explicit true counts as started");

  env.result = true;
  feedClick(ui, song);
  await settle();
  assert.doesNotMatch(ui.feedHtml(), /role="alert"/);
  assert.match(ui.feedHtml(), /✓ 再生を開始しました: 候補0/);
  assert.equal(env.played.length, 4);

  ui.i18n.setLocale("en");
  await settle();
  assert.match(ui.feedHtml(), /✓ Playback started: 候補0/);
});

test("with YouTube off no video is offered, and a stale video button never plays as music", async () => {
  const { ui, env } = await answerWith([0, 1, 2, 3, 4, 5].map((n) => cand(n)), { youtube: false });
  assert.deepEqual(mediaIds(ui), [cand(0).id, cand(2).id, cand(4).id]);
  assert.doesNotMatch(ui.feedHtml(), /youtube/);
  assert.equal(mediaMore(ui), undefined, "three songs need no expander");

  env.youtube = true;
  ui.agent.renderMessages({ preserveScroll: true });
  const video = mediaButtons(ui).find((button) => button.dataset.mediaAxis === "youtube");
  assert.ok(video, "videos come back once YouTube is on");
  env.youtube = false;
  feedClick(ui, video);
  await settle();
  assert.deepEqual(env.played, [], "the video does not play, not even on the music axis");
  assert.match(ui.feedHtml(), /role="alert">YouTube機能がオフのため、この動画は再生できません。/);
  assert.ok(mediaButtons(ui).every((button) => button.dataset.mediaAxis === "music"));

  const { ui: videos } = await answerWith([cand(1), cand(3)], { youtube: false });
  assert.doesNotMatch(videos.feedHtml(), /rytm-ai-media/, "only videos and YouTube off leaves no row");

  const lone = await answerWith([cand(1), cand(3)]);
  const stale = mediaButtons(lone.ui)[0];
  lone.env.youtube = false;
  feedClick(lone.ui, stale);
  await settle();
  assert.deepEqual(lone.env.played, []);
  assert.equal(mediaButtons(lone.ui).length, 0);
  assert.match(lone.ui.feedHtml(), /YouTube機能がオフのため/, "the refusal is still explained when the row has gone");
});

test("without the player hooks nothing is offered, and without the YouTube hook only songs are", async () => {
  const route = makeRoute({ run: (body) => ({ reply: "ok", steps: [finalStep(body.run_id, [cand(0), cand(1)])] }) });
  const bare = await openSamples({ route });
  await bare.agent.sendPrompt("探して");
  assert.doesNotMatch(bare.feedHtml(), /rytm-ai-media/);

  const partial = await openSamples({ route });
  partial.rytm.playMediaById = async () => true;
  await partial.agent.sendPrompt("探して");
  assert.deepEqual(mediaIds(partial), [cand(0).id]);
});

test("candidates wait for a finished answer and never sit under an error", async () => {
  let fail;
  const gate = new Promise((_, reject) => { fail = reject; });
  const ui = await openSamples({ route: makeRoute({ run: () => gate }) });
  wirePlayer(ui);
  const sending = ui.agent.sendPrompt("探して");
  await settle();
  const [message] = assistants(ui);
  ui.agent.onAiStep(finalStep(message.runId, [cand(0)]));
  fail(httpError(500, "server down"));
  await sending;
  assert.match(ui.feedHtml(), /server down/);
  assert.equal(mediaButtons(ui).length, 0);
  ui.agent.onAiStep(finalStep(message.runId, [cand(2)]));
  assert.equal(mediaButtons(ui).length, 0, "a late socket copy cannot put one under the error");
});

test("after a start the row offers the player: music goes to the player, a video stays where it plays", async () => {
  const { ui, env } = await answerWith([cand(0), cand(1)]);
  assert.equal(mediaOpen(ui), undefined, "nothing to open before something started");
  feedClick(ui, mediaButtons(ui)[0]);
  await settle();
  feedClick(ui, mediaOpen(ui), false);
  assert.equal(env.opened, 0, "a synthetic click opens nothing");
  assert.equal(ui.agent.isOpen(), true);
  feedClick(ui, mediaOpen(ui));
  assert.equal(env.opened, 1);
  assert.equal(ui.agent.isOpen(), false);

  ui.agent.open();
  feedClick(ui, mediaButtons(ui)[1]);
  await settle();
  feedClick(ui, mediaOpen(ui));
  assert.equal(env.opened, 1, "the video is already on screen");
  assert.equal(ui.agent.isOpen(), false);
});

test("focus comes back to the control that was used, unless the user already moved on", async () => {
  const { ui, env } = await answerWith([0, 1, 2, 3].map((n) => cand(n)));
  const feed = ui.el("#rytmAiFeed");
  // Like a browser, a redraw of the feed drops focus from anything inside it.
  const inFeed = new Set();
  let markup = feed.innerHTML;
  Object.defineProperty(feed, "innerHTML", {
    get: () => markup,
    set: (value) => {
      markup = value;
      if (inFeed.has(ui.document.activeElement)) ui.document.activeElement = null;
    }
  });
  feed.contains = (el) => inFeed.has(el);
  const live = (attr, id) => {
    const el = feed.querySelectorAll(`[${attr}]`).find((item) => id === undefined || item.dataset.mediaId === id);
    inFeed.add(el);
    return el;
  };
  const song = mediaButtons(ui)[0];
  const id = song.dataset.mediaId;

  ui.document.activeElement = live("data-ai-media", id);
  feedClick(ui, song);
  await settle();
  assert.equal(live("data-ai-media", id).focused, true, "back on the same candidate after the redraw");

  live("data-ai-media", id).focused = false;
  ui.document.activeElement = live("data-ai-media", id);
  env.onPlay = () => { ui.document.activeElement = ui.el("#rytmAiPromptInput"); };
  feedClick(ui, song);
  await settle();
  assert.equal(live("data-ai-media", id).focused, false, "focus the user moved elsewhere is not taken back");

  env.onPlay = null;
  ui.document.activeElement = live("data-ai-media-more");
  feedClick(ui, mediaMore(ui));
  assert.equal(mediaButtons(ui).length, 4, "the list opened");
  assert.equal(live("data-ai-media-more").focused, true, "the expander keeps focus");
});

test("values substituted into a translation are inserted literally", () => {
  const ui = createUi({ route: makeRoute() });
  assert.equal(ui.i18n.t("ai_media_started", { title: "Ca$h $$$ $& $'" }), "再生を開始しました: Ca$h $$$ $& $'");
  assert.equal(ui.i18n.t("ai_media_play_aria", { title: "{detail}", detail: "x" }), "{detail}を再生（x）");
});

test("the candidate row is laid out for touch targets and narrow drawers", () => {
  const css = readUi("styles/kodama.css");
  assert.match(css, /\.rytm-ai-media-item \{[^}]*min-height: 46px;/);
  assert.match(css, /\.rytm-ai-media-main \{[^}]*min-width: 0;/);
  assert.match(css, /\.rytm-ai-media-name \{[^}]*-webkit-line-clamp: 2;/);
  assert.match(css, /@media \(max-width: 440px\) \{\s*\.rytm-ai-media-item \{[^}]*min-height: 52px;/);
  assert.match(css, /\.rytm-ai-media-byline \{[^}]*text-overflow: ellipsis;/);
});

test("app.js provides every player hook the candidate row calls", () => {
  const app = readUi("js/app.js");
  const agent = readUi("js/ai-agent.js");
  for (const hook of ["playMediaById", "isYoutubeEnabled", "openPlayer"]) {
    assert.match(agent, new RegExp(`RYTM\\.${hook}\\b`), `${hook} is called by the Copilot`);
    assert.match(app, new RegExp(`RYTM\\.${hook} = `), `${hook} is assigned by the app`);
  }
  assert.match(app, /RYTM\.playMediaById = \(id, axis\) =>[\s\S]{0,160}isYoutubeEnabled\(\)[\s\S]{0,120}Promise\.resolve\(false\)/, "a video never falls back to the music axis");
});

// Run the shipped player path with a manual clock and the same feed events as a real click.
function playerBridge() {
  const app = readUi("js/app.js");
  const bindings = app.slice(app.indexOf("RYTM.isYoutubeEnabled ="), app.indexOf("RYTM.refreshPlaylists ="));
  const src = app.replace('document.addEventListener("DOMContentLoaded", boot);', `
    Object.assign(bridge, { state, browserAudio, playUrlById });
    applySnapshot = (snap, opts) => {
      state.snapshot = snap;
      bridge.snapshots.push({ snap, opts });
    };
    setAxisUI = axis => bridge.actions.push(axis);
    hideAndDetachCornerMini = opts => bridge.actions.push(opts.pauseIfPlaying ? "pause" : "detach");
    openLyricsPlayerForTrack = track => bridge.actions.push(track.id);
    seekTo = pos => bridge.actions.push(pos);
    ${bindings}
  `);
  let now = 0;
  const timers = [];
  const player = {
    snapshots: [], actions: [], requests: [], enabled: true,
    async tick(ms = 100) {
      now += ms;
      for (const cb of timers.splice(0)) cb();
      await settle();
    },
    pending: () => timers.length
  };
  const video = { paused: true, readyState: 0 };
  const yt = {
    stream: {}, recovery: { retryTimer: null },
    getVideoEl: () => video, isCurrentMedia: el => el?.id === yt.currentVideo?.id,
    shouldUseCompanionAudio: () => false,
    activate: async (id, pos, opts) => {
      player.actions.push([id, pos, opts.notifyBackend]);
      yt.currentVideo = opts.videoHint;
    }
  };
  const api = {
    normalizeAxis: axis => axis === "you_tube" ? "youtube" : axis,
    play: async payload => {
      player.requests.push({ ...payload });
      if (player.result instanceof Error) throw player.result;
      return player.result;
    }
  };
  const RYTM = { api, youtubeAxis: yt };
  require("node:vm").runInNewContext(src, {
    window: { RYTM }, bridge: player, performance: { now: () => now },
    setTimeout: cb => timers.push(cb)
  }, { filename: "app.js" });
  player.state.config = { youtube_axis_enabled: true };
  player.play = RYTM.playMediaById;
  return Object.assign(player, { yt, video });
}

function selection(n, status = "playing", epoch = 7) {
  const item = cand(n);
  const video = item.axis === "youtube";
  return {
    sync_epoch: epoch, status: { state: status }, axis: video ? "you_tube" : "music",
    current_track: video ? null : item, current_video: video ? item : null
  };
}

test("a rejected, unrelated or superseded response never opens a candidate", async () => {
  for (const n of [0, 1]) {
    const { id, axis } = cand(n);
    for (const response of [null, new Error("offline"), selection(n + 2), selection(1 - n),
      selection(n, "error"), selection(n, "stopped"), selection(n, "playing", 4)]) {
      const p = playerBridge();
      p.state.snapshot = selection(n + 2, "playing", 5);
      p.result = response;
      assert.equal(await p.play(id, axis), false, `${axis} ${JSON.stringify(response)}`);
      assert.deepEqual(p.actions, [], "do not hide or pause the current player");
      assert.equal(p.snapshots.length, 0);
      assert.equal(p.pending(), 0);
    }
  }
});

test("turning video off before or during a request cannot open it as music", async () => {
  const p = playerBridge();
  const { id, axis } = cand(1);
  p.result = selection(1);
  p.state.config.youtube_axis_enabled = false;
  assert.equal(await p.play(id, axis), false);
  assert.equal(p.requests.length, 0);
  p.state.config.youtube_axis_enabled = true;
  const playing = p.play(id, axis);
  p.state.config.youtube_axis_enabled = false;
  assert.equal(await playing, false);
  assert.equal(p.requests.length, 1);
  assert.deepEqual(p.actions, []);
});

test("a music result stays pending until its own native stream plays or fails", async () => {
  for (const final of [selection(0), selection(0, "error"), selection(0, "paused"), selection(2), selection(1)]) {
    const { ui } = await answerWith([cand(0)]);
    const p = playerBridge();
    ui.rytm.playMediaById = p.play;
    p.result = selection(0, "loading");
    feedClick(ui, mediaButtons(ui)[0]);
    await settle();
    assert.equal(ui.agent.mediaBusy, true);
    assert.equal(mediaOpen(ui), undefined);
    p.state.snapshot = final;
    await p.tick();
    assert.equal(ui.agent.mediaBusy, false);
    const ok = final.current_track?.id === cand(0).id && final.status.state === "playing";
    assert.equal(Boolean(mediaOpen(ui)), ok);
    assert.equal(ui.feedHtml().includes('role="alert"'), !ok);
    assert.equal(p.pending(), 0);
    assert.deepEqual(p.requests, [{ video_id: cand(0).id, axis: "music" }]);
  }
});

test("video waits for the correct element and rejects terminal stream failure", async () => {
  for (const end of ["playing", "audio-only", "timeout", "preempted"]) {
    const { ui } = await answerWith([cand(1)]);
    const p = playerBridge();
    ui.rytm.playMediaById = p.play;
    p.result = selection(1);
    feedClick(ui, mediaButtons(ui)[0]);
    await settle();
    assert.equal(p.snapshots[0].opts?.skipVideoActivate, true);
    assert.deepEqual(p.actions, ["detach", "youtube", [cand(1).id, null, false]]);
    Object.assign(p.video, { id: cand(3).id, readyState: 4, paused: false });
    await p.tick();
    assert.equal(ui.agent.mediaBusy, true, "the previous clip is still buffered");
    p.video.id = cand(1).id;
    p.video.paused = true;
    await p.tick();
    assert.equal(ui.agent.mediaBusy, true, "can play does not imply playing");
    if (end === "playing") p.video.paused = false;
    if (end === "audio-only") p.yt.stream.audioOnly = true;
    if (end === "preempted") p.state.snapshot = selection(3);
    await p.tick(end === "timeout" ? 60000 : 100);
    assert.equal(ui.agent.mediaBusy, false);
    assert.equal(Boolean(mediaOpen(ui)), end === "playing");
    assert.equal(ui.feedHtml().includes('role="alert"'), end !== "playing");
    assert.equal(p.pending(), 0);
  }
});

test("browser music needs its own ready, playing audio and can fail locally", async () => {
  for (const failed of [true, false]) {
    const p = playerBridge();
    const { id, axis } = cand(0);
    p.result = { ...selection(0), audio_engine: "browser-html5", status: "playing" };
    p.browserAudio.session = { id, audio: { readyState: 0, paused: false } };
    const playing = p.play(id, axis);
    await settle();
    assert.equal(p.pending(), 1);
    p.browserAudio.session.failed = failed;
    p.browserAudio.session.audio.readyState = 3;
    await p.tick();
    assert.equal(await playing, !failed);
    assert.equal(p.pending(), 0);
  }
});

test("the returning Music dock and a follow-up quote do not cover the last action", async () => {
  const { ui } = await answerWith([cand(0)]);
  const feed = ui.el("#rytmAiFeed");
  feed.scrollHeight = 1400;
  let top = 920;
  Object.defineProperty(feed, "scrollTop", {
    get: () => top,
    set: value => { top = Math.min(value, feed.scrollHeight - feed.clientHeight); }
  });
  feed.resize(480);
  feed.resize(408);
  assert.equal(feed.scrollTop, 992, "the 72px player dock returned");
  feed.resize(374);
  assert.equal(feed.scrollTop, 1026, "a quote appeared");
  feed.scrollTop = 450;
  feed.resize(290);
  assert.equal(feed.scrollTop, 450, "reading an earlier turn");
  feed.resize(0);
  feed.resize(272);
  assert.equal(feed.scrollTop, 450, "returning from another tab");
});

test("ordinary timed links retain the original video position and music seek", async () => {
  for (const n of [0, 1]) {
    const p = playerBridge();
    const { id, axis } = cand(n);
    p.result = selection(n, "loading");
    assert.equal(await p.playUrlById(id, axis, 17500), true);
    assert.equal(p.pending(), 0);
    if (n) {
      assert.deepEqual(p.requests, [{ video_id: id, axis, position_ms: 17500 }]);
      assert.deepEqual(p.actions.at(-1), [id, 17500, false]);
    } else {
      assert.deepEqual(p.requests, [{ video_id: id, axis }]);
      assert.equal(p.actions.at(-1), 17500);
    }
  }
});

function mountEqStudio(ui, browserPlayback = false) {
  const vm = require("node:vm");
  vm.runInNewContext(readUi("js/eq-studio.js"), { window: { RYTM: ui.rytm } });
  const studio = ui.rytm.eqStudio;
  const root = ui.document.createElement("div");
  studio.drawCurve = () => {};
  studio.updateTelemetryDom = () => {};
  studio.mount(root, { browserPlayback, onChange: () => assert.fail("a suggestion may not save EQ settings") });
  return root;
}

for (const locale of ["ja", "en"]) {
  test(`EQ Studio offers seven local sound choices without changing playback (${locale})`, async () => {
    const ui = createUi({
      locale,
      route: makeRoute({
        config: { connected: false },
        action: ({ action }) => ({ action, reply: "Measured.", eq: eqOffer({ id: action, analyzed_ms: 6200 }) })
      })
    });
    const root = mountEqStudio(ui);
    const choices = root.querySelectorAll("[data-eq-match]");
    const expected = ["eq_balance", "eq_match_vocal", "eq_match_sub", "eq_match_warm",
      "eq_match_air", "eq_match_soft", "eq_match_personal"];
    assert.deepEqual(choices.map((button) => button.dataset.eqMatch), expected);
    assert.doesNotMatch(root.innerHTML, /sound_eq_|eq_for_track/);
    assert.match(root.innerHTML, locale === "ja" ? /自分の好み/ : /My EQ/);
    for (const button of choices) {
      button.dispatch("click", { isTrusted: false });
      button.dispatch("click", { isTrusted: true });
      await settle();
    }
    const actions = ui.callsTo("POST", "/api/ai/action");
    assert.deepEqual(actions.map((call) => call.body), expected.map((action) => ({ action, locale, publish: false })));
    assert.match(ui.feedHtml(), /rytm-ai-eq-card/);
    assert.equal(ui.callsTo("POST", "/api/ai/run").length, 0);
    assert.equal(ui.callsTo("POST", "/api/ai/eq").length, 0);
  });
}

test("browser-only playback offers usable preset proposals and explains the native requirement", async () => {
  const ui = createUi({
    locale: "ja",
    route: makeRoute({
      config: { connected: false },
      action: ({ action }) => ({ action, reply: "Curve", eq: eqOffer({ id: action, native: false }) })
    })
  });
  const root = mountEqStudio(ui, true);
  const choices = root.querySelectorAll("[data-eq-match]");
  const presets = ["eq_vocal", "eq_sub", "eq_warm", "eq_air", "eq_soft", "eq_speech", "eq_night"];
  assert.deepEqual(choices.map((button) => button.dataset.eqMatch), presets);
  assert.match(root.innerHTML, /ネイティブ再生/);
  assert.doesNotMatch(root.innerHTML, /sound_eq_|eq_for_track|eq_browser_/);
  choices[0].dispatch("click", { isTrusted: true });
  await settle();
  assert.deepEqual(ui.callsTo("POST", "/api/ai/action").map((call) => call.body.action), ["eq_vocal"]);
  assert.equal(ui.callsTo("POST", "/api/ai/eq").length, 0);
  ui.rytm.eqStudio.setTelemetry({ browserPlayback: false });
  assert.equal(root.querySelectorAll("[data-eq-match]")[0].dataset.eqMatch, "eq_balance");
});

test("EQ Studio does not dispatch arbitrary actions from the DOM", async () => {
  const ui = createUi({ route: makeRoute() });
  const root = mountEqStudio(ui);
  const button = root.querySelectorAll("[data-eq-match]")[2];
  button.dataset.eqMatch = "sleep_25";
  button.dispatch("click", { isTrusted: true });
  await settle();
  assert.deepEqual(ui.callsTo("POST", "/api/ai/action").map((c) => c.body.action), ["eq_match_sub"]);
});
