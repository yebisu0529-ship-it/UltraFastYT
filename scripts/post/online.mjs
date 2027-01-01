import { spawnSync } from "node:child_process";
import { createPrivateKey, randomBytes, sign } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as wait } from "node:timers/promises";

const HERE = import.meta.dirname;
const NAME = "ultrafastyt-post";
const HOME = "https://yebisu0529-ship-it.github.io/UltraFastYT/";
const PAGE = new URL(HOME).origin;
const REPO = "yebisu0529-ship-it/UltraFastYT";
const APP_FILE = join(HERE, "app.json");
const TRY = process.env.TRY === "1";

function ask(path, method = "GET", token) {
  return fetch("https://api.github.com" + path, {
    method,
    headers: {
      Accept: "application/vnd.github+json",
      "User-Agent": NAME,
      ...(token && { Authorization: `Bearer ${token}` }),
    },
  });
}

function authorize(repository) {
  const state = randomBytes(16).toString("hex");
  return new Promise((resolve, reject) => {
    const server = createServer(async (request, response) => {
      const origin = `http://127.0.0.1:${server.address().port}`;
      const url = new URL(request.url, origin);
      if (url.pathname === "/" + state) {
        const manifest = {
          name: NAME, url: HOME, public: false,
          description: "Posts feedback from the UltraFastYT page into GitHub Issues.",
          redirect_url: origin + "/made",
          hook_attributes: { url: HOME, active: false },
          default_permissions: { issues: "write" }, default_events: [],
        };
        const value = JSON.stringify(manifest).replaceAll("&", "&amp;").replaceAll('"', "&quot;");
        response.setHeader("Content-Type", "text/html; charset=utf-8");
        return response.end(`<form method="post" action="https://github.com/settings/apps/new?state=${state}"><input type="hidden" name="manifest" value="${value}"></form><script>document.forms[0].submit()</script>`);
      }
      const code = url.searchParams.get("code");
      if (url.pathname !== "/made" || url.searchParams.get("state") !== state || !code) {
        return response.writeHead(404).end();
      }
      try {
        const result = await ask(`/app-manifests/${encodeURIComponent(code)}/conversions`, "POST");
        if (!result.ok) throw new Error(`GitHub App creation failed (${result.status})`);
        const app = await result.json();
        const location = `https://github.com/apps/${app.slug}/installations/new/permissions?suggested_target_id=${repository.owner.id}&repository_ids[]=${repository.id}`;
        response.writeHead(302, { Location: location, Connection: "close" }).end();
        resolve(app);
      } catch (error) {
        response.writeHead(502).end("GitHub App creation failed.");
        reject(error);
      } finally {
        server.close();
      }
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const url = `http://127.0.0.1:${server.address().port}/${state}`;
      console.log(`OPEN ${url}`);
      const browser = spawnSync("cmd", ["/c", "start", "", url], { windowsVerbatimArguments: true });
      if (browser.status !== 0) {
        server.close();
        reject(new Error("Could not open the browser"));
      }
    });
  });
}

async function makeApp(repo) {
  const response = await ask(`/repos/${repo}`);
  if (!response.ok) throw new Error(`Cannot read ${repo} (${response.status})`);
  const made = await authorize(await response.json());
  const key = createPrivateKey(made.pem);
  const app = String(made.id);
  const b64 = value => Buffer.from(JSON.stringify(value)).toString("base64url");
  console.log(`Waiting for ${made.slug} to be installed on ${repo}`);
  for (let attempt = 0; attempt < 300; attempt++) {
    const now = Math.floor(Date.now() / 1000);
    const jwt = `${b64({ alg: "RS256", typ: "JWT" })}.${b64({ iat: now - 60, exp: now + 540, iss: app })}`;
    const token = `${jwt}.${sign("RSA-SHA256", Buffer.from(jwt), key).toString("base64url")}`;
    const result = await ask(`/repos/${repo}/installation`, "GET", token);
    if (result.ok) {
      const installation = String((await result.json()).id);
      return { config: { repo, app, installation, bot: `${made.slug}[bot]` }, key: key.export({ type: "pkcs8", format: "pem" }) };
    }
    if (result.status !== 404) throw new Error(`Installation check failed (${result.status})`);
    await wait(3000);
  }
  throw new Error(`Timed out waiting for ${made.slug} to be installed on ${repo}`);
}

function deploy(config, key, dry = TRY) {
  const text = value => ({ type: "text", value });
  const limit = (namespace, n) => ({ type: "rate-limit", namespace, simple: { limit: n, period: 60 } });
  const hold = () => {};
  process.on("SIGINT", hold);
  process.on("SIGBREAK", hold);
  const folder = mkdtempSync(join(tmpdir(), "ultrafastyt-post-"));
  const out = join(folder, ".cloudflare/output/v0");
  const worker = join(out, "workers/default");
  try {
    mkdirSync(join(worker, "bundle"), { recursive: true });
    copyFileSync(join(HERE, "relay.js"), join(worker, "bundle/relay.js"));
    writeFileSync(join(out, "config.json"), JSON.stringify({ buildContext: { isPreview: false } }));
    writeFileSync(join(worker, "worker.config.json"), JSON.stringify({
      name: NAME, compatibilityDate: "2026-11-20", workersDev: true, previewUrls: false,
      observability: { enabled: false },
      env: {
        PAGE: text(PAGE), REPO: text(config.repo), APP: text(config.app), INSTALLATION: text(config.installation),
        BOT: text(config.bot || `${NAME}[bot]`),
        KEY: { type: "secret" }, PER_PERSON: limit("2801", 3), EVERYBODY: limit("2802", 20),
      },
      manifest: { type: "partial", mainModule: "relay.js", modules: {} },
    }));
    if (key) writeFileSync(join(folder, "secret.json"), JSON.stringify({ KEY: key }), { mode: 0o600 });
    const args = dry ? " --dry-run" : key ? " --secrets-file secret.json" : "";
    const result = spawnSync(`cf deploy --prebuilt${args}`, {
      cwd: folder, shell: true, encoding: "utf8", stdio: dry ? "inherit" : ["ignore", "ignore", "pipe"],
    });
    if (result.status !== 0) {
      const detail = (result.stderr || "").trim();
      throw new Error(`cf deploy failed (${result.status})${detail ? `\n${detail}` : ""}`);
    }
  } finally {
    rmSync(folder, { recursive: true, force: true });
    process.off("SIGINT", hold);
    process.off("SIGBREAK", hold);
  }
}

const repo = process.argv[2];
if (repo && repo !== REPO) throw new Error(`Expected ${REPO}`);
if (TRY) {
  deploy({ repo: REPO, app: "1", installation: "2", bot: `${NAME}[bot]` });
} else {
  if (!repo && !existsSync(APP_FILE)) throw new Error(`First run: node scripts/post/online.mjs ${REPO}`);
  if (repo) {
    const auth = spawnSync("cf auth whoami", { shell: true, stdio: "ignore" });
    if (auth.status !== 0) throw new Error("Cloudflare login required before creating the GitHub App");
    deploy({ repo: REPO, app: "1", installation: "2", bot: `${NAME}[bot]` }, "", true);
  }
  const { config, key } = repo ? await makeApp(repo) : { config: JSON.parse(readFileSync(APP_FILE, "utf8")) };
  if (config.repo !== REPO) throw new Error(`Expected ${REPO}`);
  deploy(config, key, false);
  if (key) writeFileSync(APP_FILE, JSON.stringify(config, null, 2) + "\n");
  const address = `https://${NAME}.studioyebisu.workers.dev/`;
  writeFileSync(join(HERE, "address.txt"), address + "\n");
  console.log(`${address} posts feedback to ${REPO}`);
}
