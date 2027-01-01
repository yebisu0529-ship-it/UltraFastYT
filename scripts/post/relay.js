const KINDS = { bug: ["不具合", "bug"], wish: ["要望", "enhancement"], other: ["そのほか", "question"] };
const LONGEST = { text: 4000, setup: 300 };
const MAX_BYTES = 40000;
const A_DAY = 100;
const MARK = "<!-- from the form on the page -->";
const INVISIBLE = /[\0-\x08\x0b-\x1f\x7f\u00ad\u200b\u200e\u200f\u2028-\u202e\u2060-\u206f\ufeff\u{e0000}-\u{e007f}]/gu;
const encoder = new TextEncoder();
let pass;

function senderKey(ip) {
  if (!ip.includes(":") || ip.includes(".")) return ip;
  const [head, tail = ""] = ip.split("::");
  const left = head ? head.split(":") : [];
  const right = tail ? tail.split(":") : [];
  const full = [...left, ...Array(Math.max(0, 8 - left.length - right.length)).fill("0"), ...right];
  return full.slice(0, 4).map(h => h.padStart(4, "0").toLowerCase()).join(":");
}

export default {
  async fetch(request, env) {
    const headers = {
      "Access-Control-Allow-Origin": env.PAGE,
      "Access-Control-Allow-Headers": "Content-Type",
      "Access-Control-Max-Age": "86400",
      Vary: "Origin",
    };
    const say = (status, answer) => Response.json(answer, { status, headers });
    if (request.headers.get("Origin") !== env.PAGE) return say(403, { why: "page" });
    if (request.method === "OPTIONS") return new Response(null, { status: 204, headers });
    if (request.method !== "POST") return say(405, { why: "post" });

    const told = await form(request);
    if (!told) return say(400, { why: "form" });
    if (told.trap) return say(201, {});
    const who = senderKey(request.headers.get("CF-Connecting-IP") ?? "");
    for (const [counter, key] of [[env.PER_PERSON, who], [env.EVERYBODY, "all"]]) {
      if (counter && !(await counter.limit({ key })).success) return say(429, { why: "slow" });
    }

    try {
      const { title, body, label } = written(told);
      const path = `/repos/${env.REPO}/issues`;
      const bot = env.BOT || "ultrafastyt-post[bot]";
      const token = await entry(env);
      const issues = await github("GET", `${path}?state=all&creator=${encodeURIComponent(bot)}&sort=created&direction=desc&per_page=100`, token);
      const lately = issues.filter(i => !i.pull_request && i.user?.type === "Bot" && i.body?.endsWith(MARK) && Date.now() - Date.parse(i.created_at) < 864e5);
      const same = lately.find(i => i.title === title && i.body === body);
      if (!same && lately.length >= A_DAY) return say(429, { why: "full" });
      const issue = same ?? await github("POST", path, token, {
        title, body, labels: [label], assignees: [env.REPO.split("/")[0]],
      });
      return say(201, {
        number: issue.number,
        url: issue.html_url || `https://github.com/${env.REPO}/issues/${issue.number}`,
      });
    } catch (e) {
      console.error(e.message);
      return say(502, { why: "github" });
    }
  },
};

async function form(request) {
  if (!request.body || Number(request.headers.get("Content-Length")) > MAX_BYTES) return null;
  const bytes = new Uint8Array(MAX_BYTES);
  let size = 0;
  try {
    for await (const chunk of request.body) {
      if (size + chunk.length > MAX_BYTES) return null;
      bytes.set(chunk, size);
      size += chunk.length;
    }
    return read(new TextDecoder("utf-8", { fatal: true }).decode(bytes.subarray(0, size)));
  } catch {
    return null;
  }
}

export function read(sent) {
  if (encoder.encode(sent).length > MAX_BYTES) return null;
  let d;
  try { d = JSON.parse(sent); } catch { return null; }
  if (typeof d?.kind !== "string" || !Object.hasOwn(KINDS, d.kind)) return null;
  const told = { kind: d.kind, trap: d.site };
  for (const [field, limit] of Object.entries(LONGEST)) {
    if (d[field] !== undefined && typeof d[field] !== "string") return null;
    told[field] = (d[field] ?? "").replace(/\r\n?/g, "\n").replace(INVISIBLE, "").trim();
    if (told[field].length > limit) return null;
  }
  return told.text.length < 5 ? null : told;
}

export function quiet(s) {
  return s.replaceAll("://", ":\u200b//").replace(/\b(gh)-(\d)/gi, "$1-\u200b$2").replace(/[!-/:-@[-`{-~]/g, "\\$&").replace(/[@#]/g, "$&\u200b");
}

export function written({ kind, text, setup }) {
  const [name, label] = KINDS[kind];
  const lines = text.split("\n");
  const first = [...lines[0].trim()];
  const summary = first.length > 60 ? first.slice(0, 59).join("") + "…" : first.join("");
  const details = setup ? `**使っている環境**: ${quiet(setup.replaceAll("\n", " "))}\n\n` : "";
  return {
    label,
    title: `${name}: ${summary.replaceAll("://", ":\u200b//").replace(/\b(gh)-(\d)/gi, "$1-\u200b$2").replace(/[@#]/g, "$&\u200b")}`,
    body: `${lines.map(line => `> ${quiet(line)}`).join("\n")}\n\n${details}${MARK}`,
  };
}

async function github(method, path, token, body) {
  const response = await fetch("https://api.github.com" + path, {
    method,
    body: body && JSON.stringify(body),
    headers: {
      Authorization: `Bearer ${token}`,
      Accept: "application/vnd.github+json",
      "User-Agent": "ultrafastyt-post",
      "X-GitHub-Api-Version": "2022-11-28",
    },
  });
  if (!response.ok) throw new Error(`${method} ${path.split("?")[0]}: ${response.status}`);
  try { return await response.json(); } catch { throw new Error("Invalid GitHub response"); }
}

function base64url(bytes) {
  return btoa(String.fromCharCode(...new Uint8Array(bytes))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

async function entry(env) {
  const scope = `${env.APP}/${env.INSTALLATION}/${env.REPO}`;
  if (pass?.scope === scope && Date.now() < pass.until) return pass.token;
  const now = Math.floor(Date.now() / 1000);
  const claims = [{ alg: "RS256", typ: "JWT" }, { iat: now - 60, exp: now + 540, iss: env.APP }];
  const jwt = claims.map(value => base64url(encoder.encode(JSON.stringify(value)))).join(".");
  const der = Uint8Array.from(atob(env.KEY.replace(/-----[^-]+-----|\s/g, "")), c => c.charCodeAt(0));
  const key = await crypto.subtle.importKey("pkcs8", der, { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256" }, false, ["sign"]);
  const signature = await crypto.subtle.sign("RSASSA-PKCS1-v1_5", key, encoder.encode(jwt));
  const got = await github("POST", `/app/installations/${env.INSTALLATION}/access_tokens`, `${jwt}.${base64url(signature)}`, {
    repositories: [env.REPO.split("/")[1]], permissions: { issues: "write" },
  });
  pass = { scope, token: got.token, until: Date.parse(got.expires_at) - 300000 };
  return pass.token;
}
