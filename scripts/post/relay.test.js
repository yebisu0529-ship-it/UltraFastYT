import assert from "node:assert/strict";
import { generateKeyPairSync, verify } from "node:crypto";
import { beforeEach, test } from "node:test";
import { quiet, read, written } from "./relay.js";

const PAGE = "https://yebisu0529-ship-it.github.io";
const REPO = "yebisu0529-ship-it/UltraFastYT";
const MARK = "<!-- from the form on the page -->";
const ISSUES = `https://api.github.com/repos/${REPO}/issues`;
const TOKENS = "https://api.github.com/app/installations/88/access_tokens";
const good = { kind: "bug", text: "再生が止まりました\r\n画面が閉じます", setup: "v0.2.5、Windows 11", site: "" };
const { privateKey, publicKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
const KEY = privateKey.export({ type: "pkcs8", format: "pem" });
const env = { PAGE, REPO, APP: "77", INSTALLATION: "88", KEY };
let relay, issues, calls, failure;

beforeEach(async t => {
  relay = (await import(`./relay.js?test=${encodeURIComponent(t.name)}`)).default;
  issues = [];
  calls = [];
  failure = "";
  t.mock.method(globalThis, "fetch", async (url, { method, headers, body }) => {
    const sent = body && JSON.parse(body);
    calls.push({ url, method, headers, sent });
    if (failure === url) return new Response("private error detail", { status: 500 });
    if (url === TOKENS) {
      return Response.json({ token: "test-token", expires_at: new Date(Date.now() + 36e5).toISOString() }, { status: 201 });
    }
    if (method === "GET") {
      const creator = new URL(url).searchParams.get("creator");
      const matched = creator ? issues.filter(i => (i.user?.login || "") === creator) : issues;
      return Response.json(matched.slice(-100).reverse());
    }
    const number = issues.length + 1;
    const issue = { ...sent, number, user: { login: "ultrafastyt-post[bot]", type: "Bot" }, created_at: new Date().toISOString(), html_url: `https://github.com/${REPO}/issues/${number}` };
    issues.push(issue);
    return Response.json(issue, { status: 201 });
  });
});

async function send(data = good, { origin = PAGE, method = "POST", ip = "192.0.2.1", ...bindings } = {}) {
  const headers = { "Content-Type": "application/json" };
  if (origin) headers.Origin = origin;
  if (ip) headers["CF-Connecting-IP"] = ip;
  const request = new Request("https://relay.example/", {
    method, headers, body: method === "POST" ? typeof data === "string" ? data : JSON.stringify(data) : undefined,
  });
  const response = await relay.fetch(request, { ...env, ...bindings });
  const answer = response.status === 204 ? null : await response.json();
  return { status: response.status, answer, headers: response.headers };
}

function check({ status, answer }, expected, data) {
  assert.equal(status, expected);
  assert.deepEqual(answer, data);
}

test("creates a public issue with the repository owner assigned and drops contact fields", async () => {
  const payload = { ...good, contact: "private@example.org" };
  const result = await send(payload);
  check(result, 201, { number: 1, url: `https://github.com/${REPO}/issues/1` });
  assert.equal(result.headers.get("Access-Control-Allow-Origin"), PAGE);
  assert.deepEqual(calls.map(c => [c.method, c.url]), [
    ["POST", TOKENS],
    ["GET", ISSUES + "?state=all&creator=ultrafastyt-post%5Bbot%5D&sort=created&direction=desc&per_page=100"],
    ["POST", ISSUES],
  ]);
  assert.deepEqual(calls[2].sent, {
    title: "不具合: 再生が止まりました",
    body: `> 再生が止まりました\n> 画面が閉じます\n\n**使っている環境**: v0\\.2\\.5、Windows 11\n\n${MARK}`,
    labels: ["bug"], assignees: ["yebisu0529-ship-it"],
  });
  assert.ok(!Object.hasOwn(read(JSON.stringify(payload)), "contact"));
  assert.ok(calls.every(c => c.headers["User-Agent"] === "ultrafastyt-post"));
});

test("signs RS256 claims and reuses an issue-only token until five minutes before expiry", async t => {
  const now = 1800000000;
  let clock = now * 1000;
  t.mock.method(Date, "now", () => clock);
  assert.equal((await send()).status, 201);
  clock += 55 * 60000 - 1;
  assert.equal((await send({ kind: "wish", text: "再生履歴を見たい" })).status, 201);
  assert.equal(calls.filter(c => c.url === TOKENS).length, 1);
  const { headers, sent } = calls[0];
  assert.deepEqual(sent, { repositories: ["UltraFastYT"], permissions: { issues: "write" } });
  const [head, claims, signature] = headers.Authorization.slice("Bearer ".length).split(".");
  assert.deepEqual(JSON.parse(Buffer.from(head, "base64url")), { alg: "RS256", typ: "JWT" });
  assert.deepEqual(JSON.parse(Buffer.from(claims, "base64url")), { iss: env.APP, iat: now - 60, exp: now + 540 });
  assert.ok(verify("RSA-SHA256", Buffer.from(`${head}.${claims}`), publicKey, Buffer.from(signature, "base64url")));
  assert.ok(calls.slice(1).every(c => c.headers.Authorization === "Bearer test-token"));
  clock++;
  assert.equal((await send({ kind: "other", text: "アイコンについて" })).status, 201);
  assert.equal(calls.filter(c => c.url === TOKENS).length, 2);
  assert.deepEqual(issues.map(i => i.labels), [["bug"], ["enhancement"], ["question"]]);
});

test("enforces the page origin before preflight and POST", async () => {
  check(await send(good, { origin: "https://elsewhere.example" }), 403, { why: "page" });
  check(await send(good, { origin: "", method: "OPTIONS" }), 403, { why: "page" });
  const preflight = await send(good, { method: "OPTIONS" });
  check(preflight, 204, null);
  assert.equal(preflight.headers.get("Access-Control-Allow-Origin"), PAGE);
  assert.equal(preflight.headers.get("Access-Control-Allow-Headers"), "Content-Type");
  assert.equal(preflight.headers.get("Access-Control-Max-Age"), "86400");
  assert.equal(preflight.headers.get("Vary"), "Origin");
  check(await send(good, { method: "GET" }), 405, { why: "post" });
  assert.equal(calls.length, 0);
});

test("rejects malformed, oversized, short or mistyped input before calling GitHub", async () => {
  const valid = JSON.stringify(good);
  const atLimit = valid + " ".repeat(40000 - Buffer.byteLength(valid));
  for (const invalid of [
    "{", null, {}, { ...good, kind: "toString" }, { ...good, kind: ["bug"] }, { ...good, kind: "invalid" },
    { ...good, text: " 1234\u0000 " }, { ...good, text: 12345 }, { ...good, text: "a".repeat(4001) },
    { ...good, setup: null }, { ...good, setup: "x".repeat(301) }, { ...good, extra: "あ".repeat(14000) },
    atLimit + " ",
  ]) check(await send(invalid), 400, { why: "form" });
  assert.equal(calls.length, 0);
  assert.equal((await send(atLimit)).status, 201);
  const clean = read(JSON.stringify({ ...good, text: " 12\0\u0008\u000b\u001f\u007f\u00ad\u200b\u202e\ufeff\u{e0069}\u{e0067}3\r4\r\n5\t6👨‍👩‍👧 " }));
  assert.equal(clean.text, "123\n4\n5\t6👨‍👩‍👧");
});

test("acknowledges the honeypot without contacting GitHub", async () => {
  check(await send({ ...good, site: "filled" }), 201, {});
  assert.equal(calls.length, 0);
});

test("deduplicates a retry and supplies the issue link if GitHub omits html_url", async () => {
  const first = await send();
  delete issues[0].html_url;
  check(await send(), 201, first.answer);
  issues[0].html_url = `https://github.com/${REPO}/issues/1#issue-1`;
  check(await send(), 201, { number: 1, url: issues[0].html_url });
  assert.equal(issues.length, 1);
});

test("enforces per-person and global limits with separate keys and IPv6 /64", async () => {
  const keys = [];
  const block = { limit: async ({ key }) => { keys.push(key); return { success: false }; } };
  check(await send(good, { PER_PERSON: block }), 429, { why: "slow" });
  check(await send(good, { PER_PERSON: block, ip: "2001:db8::1" }), 429, { why: "slow" });
  check(await send(good, { PER_PERSON: block, ip: "2001:db8:0:0:abcd::99" }), 429, { why: "slow" });
  check(await send(good, { PER_PERSON: block, ip: "" }), 429, { why: "slow" });
  check(await send(good, { EVERYBODY: block }), 429, { why: "slow" });
  assert.deepEqual(keys, ["192.0.2.1", "2001:0db8:0000:0000", "2001:0db8:0000:0000", "", "all"]);
  assert.equal(calls.length, 0);
});

test("ignores pull requests and human issues in dedupe and daily cap", async () => {
  const { title, body } = written(good);
  const now = new Date().toISOString();
  for (let n = 1; n <= 49; n++) {
    issues.push({ number: n, title: `human-${n}`, body: MARK, user: { type: "User" }, created_at: now });
    issues.push({ number: n + 100, title: `pr-${n}`, body: MARK, user: { type: "Bot" }, pull_request: {}, created_at: now });
  }
  issues.push(
    { number: 201, title, body, user: { type: "User" }, created_at: now, html_url: `https://github.com/${REPO}/issues/201` },
    { number: 202, title, body, user: { type: "Bot" }, pull_request: {}, created_at: now, html_url: `https://github.com/${REPO}/pull/202` },
  );
  const created = await send();
  assert.equal(created.status, 201);
  assert.equal(created.answer.number, issues.length);
  assert.equal(calls.filter(c => c.method === "POST" && c.url === ISSUES).length, 1);
});

test("caps marked submissions over 24 hours without blocking duplicates or letting human issues dilute it", async () => {
  await send();
  for (let n = 2; n <= 100; n++) issues.push({ ...issues[0], number: n, title: String(n) });
  issues.push({ number: 101, title: "human", body: "hi", user: { login: "someone", type: "User" }, created_at: new Date().toISOString() });
  const another = { ...good, text: "新しい不具合です" };
  check(await send(another), 429, { why: "full" });
  check(await send(), 201, { number: 1, url: issues[0].html_url });
  issues[0].created_at = new Date(Date.now() - 864e5 - 1).toISOString();
  assert.equal((await send(another)).status, 201);
  issues[1].body = null;
  assert.equal((await send()).status, 201);
});

test("reports GitHub failures without logging the response body", async t => {
  const errors = t.mock.method(console, "error", () => {});
  failure = ISSUES;
  check(await send(), 502, { why: "github" });
  assert.deepEqual(errors.mock.calls[0].arguments, [`POST /repos/${REPO}/issues: 500`]);
});

test("quotes Markdown and neutralizes mentions, references, URLs and embedded markers", () => {
  const raw = "@me #1 GH-1 gh-42 https://evil.example ![x](y) <b> `c` 1. a_b";
  const escaped = "\\@\u200bme \\#\u200b1 GH\\-\u200b1 gh\\-\u200b42 https\\:\u200b\\/\\/evil\\.example \\!\\[x\\]\\(y\\) \\<b\\> \\`c\\` 1\\. a\\_b";
  assert.equal(quiet(raw), escaped);
  const { title, body } = written({ kind: "other", text: raw + "\n" + MARK, setup: raw, contact: "hidden" });
  assert.doesNotMatch(title, /@me|#1|GH-1|gh-42|https:\/\//);
  assert.equal(body, `> ${escaped}\n> ${quiet(MARK)}\n\n**使っている環境**: ${escaped}\n\n${MARK}`);
  assert.equal(body.split(MARK).length, 2);
  assert.equal(written({ kind: "wish", text: "🎵".repeat(70) }).title, "要望: " + "🎵".repeat(59) + "…");
});
