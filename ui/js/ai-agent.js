(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const STYLE_ID = "rytmAiAgentStyles";
  const DRAWER_ID = "rytmAiDrawer";
  const BACKDROP_ID = "rytmAiBackdrop";

  const LEGACY_PROVIDERS = new Set(["gemini_api", "anthropic_api"]);

  const PROVIDER_DISPLAY_NAMES = {
    codex_cli: "Codex CLI",
    openai_oauth: "OpenAI OAuth",
    openai_api: "OpenAI API",
    openrouter: "OpenRouter",
    ollama: "Ollama",
    custom_openai_compatible: "Local Server",
    gemini_api: "Gemini API",
    anthropic_api: "Anthropic API"
  };

  function formatProviderName(id) {
    const key = String(id || "").trim();
    if (!key) return "";
    return PROVIDER_DISPLAY_NAMES[key] || key;
  }

  const PROVIDERS = [
    {
      id: "codex_cli",
      labelKey: "ai_provider_codex_cli_label",
      hintKey: "ai_provider_codex_cli_hint",
      defaultModel: "auto",
      defaultBaseUrl: "",
      needsKey: false,
      needsBaseUrl: false,
      presetModels: [
        "auto",
        "gpt-6.3-astra",
        "gpt-5.4",
        "gpt-5.3-codex",
        "o4-mini",
        "gpt-oss:20b"
      ]
    },
    {
      id: "openai_oauth",
      labelKey: "ai_provider_openai_oauth_label",
      hintKey: "ai_provider_openai_oauth_hint",
      defaultModel: "gpt-4.1",
      defaultBaseUrl: "https://api.openai.com/v1",
      needsKey: false,
      needsBaseUrl: false,
      presetModels: ["gpt-4.1", "gpt-4.1-mini", "gpt-4o", "o4-mini"]
    },
    {
      id: "openai_api",
      labelKey: "ai_provider_openai_api_label",
      hintKey: "ai_provider_openai_api_hint",
      defaultModel: "gpt-4.1",
      defaultBaseUrl: "https://api.openai.com/v1",
      needsKey: true,
      needsBaseUrl: false,
      presetModels: ["gpt-4.1", "gpt-4.1-mini", "gpt-4o", "o4-mini"]
    },
    {
      id: "ollama",
      labelKey: "ai_provider_ollama_label",
      hintKey: "ai_provider_ollama_hint",
      defaultModel: "gpt-oss:20b",
      defaultBaseUrl: "http://127.0.0.1:11434/v1",
      needsKey: false,
      needsBaseUrl: true,
      presetModels: ["gpt-oss:20b", "llama3.2", "qwen2.5:7b", "gemma3:4b"]
    },
    {
      id: "custom_openai_compatible",
      labelKey: "ai_provider_custom_label",
      hintKey: "ai_provider_custom_hint",
      defaultModel: "gpt-oss-20b",
      defaultBaseUrl: "http://127.0.0.1:8080/v1",
      needsKey: false,
      needsBaseUrl: true,
      presetModels: ["gpt-oss-20b", "local-model"]
    },
    {
      id: "openrouter",
      labelKey: "ai_provider_openrouter_label",
      hintKey: "ai_provider_openrouter_hint",
      defaultModel: "anthropic/claude-sonnet-4",
      defaultBaseUrl: "https://openrouter.ai/api/v1",
      needsKey: false,
      needsBaseUrl: false,
      presetModels: [
        "anthropic/claude-sonnet-4",
        "openai/gpt-4.1",
        "google/gemini-2.5-flash",
        "deepseek/deepseek-chat-v3-0324"
      ]
    }
  ];

  const QUICK_CHIPS = [
    {
      id: "yt_playlist",
      labelKey: "ai_chip_yt_playlist_label",
      promptKey: "ai_chip_yt_playlist_prompt"
    },
    {
      id: "curate_queue",
      labelKey: "ai_chip_curate_queue_label",
      promptKey: "ai_chip_curate_queue_prompt"
    },
    {
      id: "theme_eq",
      labelKey: "ai_chip_theme_eq_label",
      promptKey: "ai_chip_theme_eq_prompt"
    },
    {
      id: "player_status",
      labelKey: "ai_chip_status_label",
      promptKey: "ai_chip_status_prompt"
    }
  ];

  // Mirrors rytm_core::copilot::Group::ALL. A group from a newer server sorts after these, in arrival order.
  const SAMPLE_GROUP_ORDER = ["sound", "mix", "playback", "insights", "discover", "video"];
  const SAMPLE_GROUP_FALLBACK = "other";
  // The API carries neither value: they mirror rytm_core::EQ_FREQUENCIES_HZ and rytm_core::copilot::PREVIEW_SECS.
  const EQ_BAND_HZ = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
  const EQ_PREVIEW_SECS = 20;
  const EQ_STATUSES = new Set(["preview", "track", "restored", "saved", "undone", "expired"]);
  const EQ_OPERATIONS = new Set(["preview", "track", "restore", "save", "undo"]);
  const LOCAL_ACTION_TIMEOUT_MS = 30000;

  const CODEX_MODEL_CHOICES = [
    { model: "auto", labelKey: "ai_codex_model_auto" },
    { model: "gpt-6.3-astra", labelKey: "ai_codex_model_astra" }
  ];

  const MCP_CLAUDE_CURSOR_JSON = JSON.stringify(
    {
      mcpServers: {
        ultrafastyt: {
          command: "UltraFastYT.exe",
          args: ["mcp"]
        }
      }
    },
    null,
    2
  );

  const MCP_VSCODE_JSON = JSON.stringify(
    {
      servers: {
        ultrafastyt: {
          type: "stdio",
          command: "UltraFastYT.exe",
          args: ["mcp"]
        }
      }
    },
    null,
    2
  );

  const MCP_CODEX_CLI = [
    "# Register UltraFastYT MCP server in Codex CLI",
    "codex mcp add ultrafastyt -- UltraFastYT.exe mcp",
    "",
    "# Run AI Copilot tasks directly from CLI",
    'UltraFastYT.exe ai "Curate a late-night jazz queue"',
    "UltraFastYT.exe mcp"
  ].join("\n");

  function tr(key, vars) {
    const fn = RYTM.i18n && typeof RYTM.i18n.t === "function" ? RYTM.i18n.t : null;
    if (fn) return fn(key, vars);
    return key;
  }

  function promptLabel() {
    const label = tr("ai_prompt_label");
    if (label !== "ai_prompt_label") return label;
    return RYTM.i18n?.getLocale?.() === "ja" ? "Copilot へのメッセージ" : "Message to Copilot";
  }

  function escapeHtml(s) {
    return String(s ?? "")
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;");
  }

  function escapeAttr(s) {
    return escapeHtml(s).replaceAll("'", "&#39;");
  }

  function formatRichText(raw) {
    const escaped = escapeHtml(raw);
    return escaped
      .replace(/`([^`\n]+)`|\*\*([^*\n]+)\*\*/g, (_, code, bold) =>
        code !== undefined
          ? `<code class="rytm-ai-inline-code">${code}</code>`
          : `<strong>${bold}</strong>`
      )
      .replace(/\n/g, "<br>");
  }

  function clipStepText(raw, maxLen = 140) {
    const clean = String(raw ?? "").replace(/\s+/g, " ").trim();
    if (!clean) return "";
    if (clean.length <= maxLen) return clean;
    return `${clean.slice(0, Math.max(0, maxLen - 3)).trimEnd()}...`;
  }

  function parseStepObject(raw) {
    if (!raw) return null;
    if (typeof raw === "object" && !Array.isArray(raw)) return raw;
    if (typeof raw === "string") {
      const t = raw.trim();
      if (t.startsWith("{") && t.endsWith("}")) {
        try {
          const parsed = JSON.parse(t);
          if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) return parsed;
        } catch (_) {}
      }
    }
    return null;
  }

  function formatStepSummary(step) {
    if (!step || typeof step !== "object") return "";
    const kind = String(step.kind || "").toLowerCase();
    const toolName = String(step.tool || step.name || step.tool_name || "");
    const detailObj = parseStepObject(step.detail ?? step.args ?? step.input);

    const errText =
      (detailObj && typeof detailObj.error === "string" && detailObj.error) ||
      (typeof step.error === "string" && step.error) ||
      "";
    if (errText) return clipStepText(errText, 140);

    if (kind === "tool_start") {
      if (detailObj) {
        for (const key of ["query", "name", "action", "theme", "preset", "view", "axis"]) {
          const val = detailObj[key];
          if (typeof val === "string" || typeof val === "number") {
            const hint = clipStepText(String(val), 90);
            if (hint) return hint;
          }
        }
        if (Array.isArray(detailObj.queries) && detailObj.queries.length) {
          const first = clipStepText(String(detailObj.queries[0]), 70);
          if (first) {
            return detailObj.queries.length > 1
              ? clipStepText(`${first} (+${detailObj.queries.length - 1})`, 90)
              : first;
          }
        }
      }
      return "";
    }

    const rawSummary = typeof step.summary === "string" ? step.summary.trim() : "";
    const isGenericCompleted =
      !rawSummary ||
      rawSummary === `${toolName} completed` ||
      rawSummary.toLowerCase() === "completed";

    if (!isGenericCompleted) {
      return clipStepText(rawSummary, 140);
    }

    const conciseDetail =
      (detailObj && typeof detailObj.summary === "string" && detailObj.summary) ||
      (detailObj && typeof detailObj.message === "string" && detailObj.message) ||
      (typeof step.message === "string" && step.message) ||
      (typeof step.text === "string" && step.text) ||
      (typeof step.detail === "string" && !step.detail.trim().startsWith("{") && !step.detail.trim().startsWith("[")
        ? step.detail
        : "");
    if (conciseDetail) return clipStepText(conciseDetail, 140);

    return rawSummary ? clipStepText(rawSummary, 140) : "";
  }

  const TRACE_LABELS = new Map([
    ["search_music", "ai_step_search_music"],
    ["search_youtube", "ai_step_search_youtube"],
    ["get_player_state", "ai_step_get_player_state"],
    ["get_lyrics", "ai_step_get_lyrics"],
    ["get_charts", "ai_step_get_charts"],
    ["list_playlists", "ai_step_list_playlists"],
    ["propose_playlist", "ai_step_propose_playlist"],
    ["create_playlist", "ai_step_create_playlist"],
    ["add_to_playlist", "ai_step_add_to_playlist"],
    ["remove_from_playlist", "ai_step_remove_from_playlist"],
    ["delete_playlist", "ai_step_delete_playlist"],
    ["enqueue_tracks", "ai_step_enqueue_tracks"],
    ["play_music", "ai_step_play_music"],
    ["play_youtube_video", "ai_step_play_youtube_video"],
    ["control_playback", "ai_step_control_playback"],
    ["set_eq", "ai_step_set_eq"],
    ["set_theme", "ai_step_set_theme"],
    ["copilot_action", "ai_step_copilot_action"],
  ]);

  function stepStatusLabel(status) {
    if (status === "error") return tr("ai_trace_status_error");
    if (status === "ok") return tr("ai_trace_status_ok");
    return tr("ai_trace_status_running");
  }

  function upsertStep(steps, norm) {
    if (!Array.isArray(steps) || !norm) return;
    if (norm.id) {
      const idx = steps.findIndex((s) => s.id === norm.id);
      if (idx >= 0) {
        const prev = steps[idx];
        if ((prev.status === "ok" || prev.status === "error") && norm.status === "running") {
          return;
        }
        const merged = { ...norm };
        if (!merged.detail && prev.detail) {
          merged.detail = prev.detail;
        } else if (
          merged.status === "ok" &&
          merged.detail === `${merged.tool} completed` &&
          prev.detail &&
          prev.status === "running"
        ) {
          merged.detail = prev.detail;
        }
        steps[idx] = merged;
        return;
      }
    }

    if (norm.status !== "running") {
      const runningIdx = steps.findIndex((s) => s.status === "running" && s.tool === norm.tool);
      if (runningIdx >= 0) {
        const prev = steps[runningIdx];
        const merged = { ...norm, id: norm.id || prev.id };
        if (!merged.detail && prev.detail) {
          merged.detail = prev.detail;
        } else if (merged.status === "ok" && merged.detail === `${merged.tool} completed` && prev.detail) {
          merged.detail = prev.detail;
        }
        steps[runningIdx] = merged;
        return;
      }
    }

    if (steps.some((s) => s.tool === norm.tool && s.status === norm.status && s.detail === norm.detail)) {
      return;
    }
    steps.push(norm);
  }

  function resolveApiToken() {
    if (RYTM.api && RYTM.api.token) return RYTM.api.token;
    if (window.__RYTM_BOOTSTRAP__ && window.__RYTM_BOOTSTRAP__.token) {
      return window.__RYTM_BOOTSTRAP__.token;
    }
    try {
      return sessionStorage.getItem("rytm_token") || "";
    } catch (_) {
      return "";
    }
  }

  function isPreviewMode() {
    return Boolean(RYTM.api && RYTM.api.previewMode);
  }

  function createRunId() {
    return `run_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`;
  }

  let messageSeq = 0;

  // The counter keeps ids apart when two messages are made in the same millisecond. Lookups by message id depend on that.
  function createMessageId(prefix) {
    messageSeq += 1;
    return `${prefix}_${Date.now()}_${messageSeq}`;
  }

  function isAbortError(err) {
    return Boolean(err && (err.name === "AbortError" || err.code === 20));
  }

  function isNetworkOrTimeoutError(err) {
    if (!err) return false;
    if (err instanceof TypeError) return true;
    const msg = String(err.message || "").toLowerCase();
    return (
      msg.includes("failed to fetch") ||
      msg.includes("networkerror") ||
      msg.includes("load failed") ||
      msg.includes("network request failed") ||
      msg.includes("timeout") ||
      msg.includes("timed out")
    );
  }

  async function apiCall(method, path, body, options = {}) {
    if (RYTM.api && typeof RYTM.api.request === "function") {
      return RYTM.api.request(method, path, body, options);
    }
    const baseUrl = (RYTM.api && RYTM.api.baseUrl) || "";
    const headers = {};
    const token = resolveApiToken();
    if (token) headers["X-Rytm-Token"] = token;
    if (body !== undefined) headers["Content-Type"] = "application/json";
    const res = await fetch(`${baseUrl}${path}`, {
      method,
      headers,
      body: body !== undefined ? JSON.stringify(body) : undefined,
      signal: options && options.signal
    });
    if (!res.ok) {
      let errData = null;
      try { errData = await res.json(); } catch (_) {}
      const err = new Error((errData && errData.error) || `HTTP ${res.status}`);
      err.status = res.status;
      err.data = errData;
      throw err;
    }
    const ct = res.headers.get("content-type") || "";
    if (ct.includes("application/json")) return res.json();
    return res.text();
  }

  async function copyToClipboard(text) {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
      await navigator.clipboard.writeText(text);
      return;
    }
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    document.execCommand("copy");
    ta.remove();
  }

  function normalizeModelList(raw) {
    const arr = Array.isArray(raw)
      ? raw
      : Array.isArray(raw && raw.models)
        ? raw.models
        : Array.isArray(raw && raw.data)
          ? raw.data
          : [];
    const seen = new Set();
    const out = [];
    for (const item of arr) {
      const name = typeof item === "string"
        ? item.trim()
        : String(item?.name || item?.id || item?.model || "").trim();
      if (name && !seen.has(name)) {
        seen.add(name);
        out.push(name);
      }
    }
    return out;
  }

  function uiLocale() {
    return RYTM.i18n?.getLocale?.() === "ja" ? "ja" : "en";
  }

  function describeRequestError(err) {
    if (isAbortError(err) || isNetworkOrTimeoutError(err)) return tr("ai_network_error");
    return err && err.message ? err.message : tr("ai_request_failed");
  }

  function trackTime(durationMs) {
    if (!Number.isSafeInteger(durationMs) || durationMs < 1) return "";
    const seconds = Math.floor(durationMs / 1000);
    const hours = Math.floor(seconds / 3600);
    const mins = Math.floor(seconds / 60) % 60;
    const pad = (n) => String(n).padStart(2, "0");
    return (hours ? hours + ":" + pad(mins) : mins) + ":" + pad(seconds % 60);
  }

  function toProposalCard(proposal) {
    if (!proposal || typeof proposal !== "object") return null;
    return {
      ...proposal,
      tracks: Array.isArray(proposal.tracks) ? proposal.tracks.map((t) => ({ ...t })) : [],
      _status: "pending",
      _error: null,
      _result: null
    };
  }

  const MEDIA_LIMIT = 6;
  const MEDIA_PREVIEW = 3;
  const MEDIA_MAX_MS = 100 * 3600 * 1000;
  const MEDIA_ID = /^[A-Za-z0-9_-]{11}$/;
  const MEDIA_AXES = new Set(["music", "youtube"]);

  // Server text ends up on a button: drop control and bidi-override characters, collapse spaces, cap the length.
  function mediaText(raw, limit) {
    if (typeof raw !== "string") return "";
    const text = raw
      .replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]/g, " ")
      .replace(/[\u200b\u200e\u200f\u061c\u202a-\u202e\u2066-\u2069\ufeff]/g, "")
      .replace(/\s+/g, " ")
      .trim();
    const chars = Array.from(text);
    return chars.length > limit ? `${chars.slice(0, limit - 1).join("").trimEnd()}…` : text;
  }

  // Candidates are the search results the server attached to a final step as detail.media. The answer text is never read for them.
  function normalizeMedia(raw) {
    const out = [];
    const seen = new Set();
    for (const item of Array.isArray(raw) ? raw.slice(0, MEDIA_LIMIT) : []) {
      if (!item || typeof item !== "object") continue;
      const { axis, id } = item;
      const title = mediaText(item.title, 160);
      if (!MEDIA_AXES.has(axis) || typeof id !== "string" || !MEDIA_ID.test(id) || !title) continue;
      const key = `${axis}:${id}`;
      if (seen.has(key)) continue;
      seen.add(key);
      const ms = item.duration_ms;
      out.push({
        key,
        axis,
        id,
        title,
        byline: mediaText(item.byline, 120),
        duration_ms: Number.isSafeInteger(ms) && ms > 0 && ms <= MEDIA_MAX_MS ? ms : 0
      });
    }
    return out;
  }

  function nearFeedEnd(feed, height = feed.clientHeight) {
    return feed.scrollHeight - feed.scrollTop - height <= 40;
  }

  function youtubeAvailable() {
    return typeof RYTM.isYoutubeEnabled === "function" && RYTM.isYoutubeEnabled() === true;
  }

  // A step in an HTTP result belongs to the run that was sent. Only a step naming another run is refused.
  function isFinalOf(step, runId) {
    if (!step || typeof step !== "object" || String(step.kind || "").toLowerCase() !== "final") return false;
    const owner = step.run_id || step.runId;
    return !owner || String(owner) === runId;
  }

  function mediaFocusKey(el) {
    const d = el && el.dataset;
    if (!d) return "";
    if (d.aiMedia !== undefined) return `pick|${d.aiMedia}|${d.mediaAxis}|${d.mediaId}`;
    return d.aiMediaMore !== undefined ? `more|${d.aiMediaMore}` : "";
  }

  function mediaItemHtml(msgId, item, status, locked) {
    const axis = tr(item.axis === "youtube" ? "ai_media_axis_youtube" : "ai_media_axis_music");
    const time = trackTime(item.duration_ms);
    const label = tr("ai_media_play_aria", { title: item.title, detail: [item.byline, axis, time].filter(Boolean).join(" · ") });
    const mine = status && status.key === item.key ? status.kind : "";
    const state = mine === "busy" ? " is-busy" : mine === "ok" ? " is-done" : "";
    return `
      <li>
        <button type="button" class="rytm-ai-media-item${state}" data-ai-media="${escapeAttr(msgId)}" data-media-axis="${escapeAttr(item.axis)}" data-media-id="${escapeAttr(item.id)}" title="${escapeAttr(item.title)}" aria-label="${escapeAttr(label)}"${locked ? " disabled" : ""}>
          <span class="rytm-ai-media-main">
            <span class="rytm-ai-media-name">${escapeHtml(item.title)}</span>
            ${item.byline ? `<span class="rytm-ai-media-byline">${escapeHtml(item.byline)}</span>` : ""}
          </span>
          <span class="rytm-ai-media-side">
            <span class="rytm-ai-media-axis" data-axis="${escapeAttr(item.axis)}">${escapeHtml(axis)}</span>
            ${time ? `<span class="rytm-ai-media-time">${escapeHtml(time)}</span>` : ""}
          </span>
        </button>
      </li>
    `;
  }

  function mediaStatusHtml(msgId, media) {
    const status = media.status;
    if (!status) return "";
    const title = (media.items.find((item) => item.key === status.key) || {}).title || "";
    if (status.kind === "busy") {
      return `<span class="rytm-ai-media-status" role="status">${escapeHtml(tr("ai_media_starting"))}</span>`;
    }
    if (status.kind === "error") {
      const text = tr(status.reason === "youtube" ? "ai_media_err_youtube" : "ai_media_err_failed", { title });
      return `<span class="rytm-ai-media-status is-error" role="alert">${escapeHtml(text)}</span>`;
    }
    return `<span class="rytm-ai-media-status" role="status">✓ ${escapeHtml(tr("ai_media_started", { title }))}</span>
      <button type="button" class="btn btn-sm rytm-ai-media-open" data-ai-media-open="${escapeAttr(msgId)}">${escapeHtml(tr("ai_media_open_player"))}</button>`;
  }

  function foldText(raw) {
    return String(raw ?? "").normalize("NFKC").toLowerCase();
  }

  // The server owns the catalog. A sample with a prompt runs through the AI; one without runs on this device.
  function normalizeSamples(raw) {
    const list = Array.isArray(raw) ? raw : Array.isArray(raw && raw.samples) ? raw.samples : [];
    const seen = new Set();
    const out = [];
    for (const item of list) {
      if (!item || typeof item !== "object") continue;
      const id = typeof item.id === "string" ? item.id.trim() : "";
      const title = typeof item.title === "string" ? item.title.trim() : "";
      if (!id || !title || seen.has(id)) continue;
      seen.add(id);
      out.push({
        id,
        group: typeof item.group === "string" && item.group.trim() ? item.group.trim() : SAMPLE_GROUP_FALLBACK,
        title,
        detail: typeof item.detail === "string" ? item.detail.trim() : "",
        prompt: typeof item.prompt === "string" && item.prompt.trim() ? item.prompt : null
      });
    }
    return out;
  }

  function sampleGroupLabel(group) {
    const key = `ai_gallery_group_${group}`;
    const label = tr(key);
    return label !== key ? label : group.charAt(0).toUpperCase() + group.slice(1);
  }

  function buildGalleryView(items, { query = "", group = "all" } = {}) {
    const tokens = foldText(query).split(/\s+/).filter(Boolean);
    const buckets = new Map();
    for (const item of items) {
      if (!buckets.has(item.group)) buckets.set(item.group, []);
      buckets.get(item.group).push(item);
    }
    const rank = (id) => {
      const at = SAMPLE_GROUP_ORDER.indexOf(id);
      return at < 0 ? SAMPLE_GROUP_ORDER.length : at;
    };
    const ids = [...buckets.keys()].sort((a, b) => rank(a) - rank(b));
    const active = ids.includes(group) ? group : "all";
    const chips = [];
    const sections = [];
    let matched = 0;
    let shown = 0;
    for (const id of ids) {
      const label = sampleGroupLabel(id);
      const hits = tokens.length
        ? buckets.get(id).filter((item) => {
            const haystack = foldText(`${item.title} ${item.detail} ${label}`);
            return tokens.every((token) => haystack.includes(token));
          })
        : buckets.get(id);
      chips.push({ id, label, count: hits.length });
      matched += hits.length;
      if (active === "all" || active === id) {
        sections.push({ id, label, items: hits });
        shown += hits.length;
      }
    }
    return { query, group: active, total: items.length, matched, shown, chips, sections };
  }

  function galleryDomId(group) {
    return `rytmAiGalleryGroup-${String(group).replace(/[^A-Za-z0-9_-]/g, "_")}`;
  }

  function sampleItemHtml(sample, busy) {
    const ai = Boolean(sample.prompt);
    const badge = tr(ai ? "ai_gallery_badge_ai" : "ai_gallery_badge_local");
    const hint = ai ? `${badge}: ${sample.prompt}` : sample.detail || sample.title;
    return `
      <li>
        <button type="button" class="rytm-ai-sample ${ai ? "is-ai" : "is-local"}" data-ai-sample="${escapeAttr(sample.id)}" data-ai-kind="${ai ? "ai" : "local"}" title="${escapeAttr(hint)}"${busy ? " disabled" : ""}>
          <span class="rytm-ai-sample-main">
            <span class="rytm-ai-sample-title">${escapeHtml(sample.title)}</span>
            ${sample.detail ? `<span class="rytm-ai-sample-detail">${escapeHtml(sample.detail)}</span>` : ""}
          </span>
          <span class="rytm-ai-sample-badge">${escapeHtml(badge)}</span>
        </button>
        ${ai ? `<button type="button" class="btn btn-sm" data-ai-edit-sample="${escapeAttr(sample.id)}" aria-label="${escapeAttr(tr("ai_edit_sample") + " " + sample.title)}"${busy ? " disabled" : ""}>${escapeHtml(tr("ai_edit_sample"))}</button>` : ""}
      </li>
    `;
  }

  function gallerySectionHtml(section, busy) {
    const domId = galleryDomId(section.id);
    return `
      <section data-ai-gallery-section="${escapeAttr(section.id)}" aria-labelledby="${escapeAttr(domId)}">
        <h3 class="rytm-ai-gallery-group-title" id="${escapeAttr(domId)}">
          <span>${escapeHtml(section.label)}</span>
          <span class="rytm-ai-gallery-group-count">${section.items.length}</span>
        </h3>
        <ul class="rytm-ai-gallery-items">${section.items.map((item) => sampleItemHtml(item, busy)).join("")}</ul>
      </section>
    `;
  }

  function galleryMessageHtml(text, { error = false, action = "" } = {}) {
    return `<div class="rytm-ai-gallery-message${error ? " is-error" : ""}"><span>${escapeHtml(text)}</span>${action}</div>`;
  }

  function galleryParts(model) {
    const blank = { chips: "", notice: "", status: "", list: "" };
    if (model.mode === "preview") return { ...blank, list: galleryMessageHtml(tr("ai_gallery_preview")) };
    if (model.mode === "loading") return { ...blank, list: galleryMessageHtml(tr("ai_gallery_loading")) };
    if (model.mode === "error") {
      const retry = `<button type="button" class="btn btn-sm" data-ai-gallery-retry="1">${escapeHtml(tr("common_retry"))}</button>`;
      return { ...blank, list: galleryMessageHtml(tr("ai_gallery_failed", { msg: model.error }), { error: true, action: retry }) };
    }

    const { view, busy } = model;
    const chips = [{ id: "all", label: tr("ai_gallery_group_all"), count: view.matched }, ...view.chips]
      .map(
        (chip) =>
          `<button type="button" class="rytm-ai-chip rytm-ai-gallery-chip${chip.count ? "" : " is-empty"}" data-ai-gallery-group="${escapeAttr(chip.id)}" aria-pressed="${view.group === chip.id ? "true" : "false"}">${escapeHtml(chip.label)}<span class="rytm-ai-gallery-chip-count">${chip.count}</span></button>`
      )
      .join("");
    const sections = view.sections.filter((section) => section.items.length);
    const list = sections.length
      ? sections.map((section) => gallerySectionHtml(section, busy)).join("")
      : galleryMessageHtml(tr("ai_gallery_no_match", { query: view.query.trim() }));
    const filtered = Boolean(view.query.trim()) || view.group !== "all";

    let notice = "";
    if (busy) {
      notice = `<div class="rytm-ai-gallery-notice">${escapeHtml(tr("ai_gallery_busy"))}</div>`;
    } else if (model.needAi) {
      notice = `<div class="rytm-ai-gallery-notice"><span>${escapeHtml(tr("ai_gallery_need_ai"))}</span><button type="button" class="btn btn-sm" data-ai-gallery-setup="1">${escapeHtml(tr("ai_gallery_open_setup"))}</button></div>`;
    }
    return {
      chips,
      notice,
      status: filtered ? tr("ai_gallery_count", { shown: view.shown, total: view.total }) : "",
      list
    };
  }

  function makeEqCard(raw, extra = {}) {
    if (!raw || typeof raw !== "object") return null;
    const id = typeof raw.id === "string" ? raw.id.trim() : "";
    if (!id) return null;
    const bands = EQ_BAND_HZ.map((_, i) => {
      const db = Array.isArray(raw.bands_db) ? Number(raw.bands_db[i]) : 0;
      return Number.isFinite(db) ? db : 0;
    });
    const dominant = raw.dominant_band;
    return {
      id,
      title: typeof raw.title === "string" ? raw.title : "",
      bands,
      dominant: Number.isInteger(dominant) && dominant >= 0 && dominant < EQ_BAND_HZ.length ? dominant : null,
      native: raw.native === true,
      measured: Boolean(raw.media_id),
      action: typeof extra.action === "string" && extra.action ? extra.action : null,
      summary: typeof extra.summary === "string" ? extra.summary.trim() : "",
      phase: "offered",
      canUndo: false,
      busy: null,
      error: null
    };
  }

  function applyEqStatus(card, status) {
    if (!EQ_STATUSES.has(status)) return false;
    const before = `${card.phase}|${card.canUndo}`;
    if (status === "preview") {
      if (card.phase === "offered") card.phase = "previewing";
    } else if (status === "track") {
      if (card.phase === "offered" || card.phase === "previewing") card.phase = "track";
    } else if (status === "restored") {
      if (card.phase === "previewing" || card.phase === "track") card.phase = "offered";
    } else if (status === "saved") {
      card.phase = "saved";
      card.canUndo = true;
    } else if (status === "undone") {
      if (card.phase === "saved") {
        card.phase = "undone";
        card.canUndo = false;
      }
    } else if (status === "expired") {
      if (card.phase === "saved") card.canUndo = false;
      else if (card.phase !== "undone") card.phase = "expired";
    }
    return before !== `${card.phase}|${card.canUndo}`;
  }

  function formatHz(hz) {
    return hz >= 1000 ? `${hz / 1000}k` : String(hz);
  }

  function formatDb(db) {
    const rounded = Math.round(db * 100) / 100;
    return `${rounded > 0 ? "+" : ""}${rounded.toFixed(Number.isInteger(rounded * 10) ? 1 : 2)}`;
  }

  function eqAvailable(card, operation, playback) {
    if (operation !== "preview" && operation !== "track") return true;
    return card.native && (playback == null || playback === "playing" || (operation === "track" && playback === "paused"));
  }

  function eqNote(card, playback) {
    if (card.phase === "track") return tr("ai_eq_note_track");
    if (card.phase === "previewing") return tr("ai_eq_note_preview", { secs: EQ_PREVIEW_SECS });
    if (card.phase === "saved") return tr(card.canUndo ? "ai_eq_note_saved" : "ai_eq_note_saved_final");
    if (card.phase === "undone") return tr("ai_eq_note_undone");
    if (card.phase === "expired") return tr(card.measured ? "ai_eq_note_previous" : "ai_eq_note_expired");
    if (!card.native) return tr("ai_eq_note_no_preview");
    return tr(eqAvailable(card, "preview", playback) ? "ai_eq_note_offer" : "ai_eq_note_wait", { secs: EQ_PREVIEW_SECS });
  }

  function eqActionsHtml(card, playback) {
    const id = escapeAttr(card.id);
    const op = (name, labelKey, { primary = false, disabled = false } = {}) =>
      `<button type="button" class="btn btn-sm${primary ? " btn-accent" : ""}" data-ai-eq-op="${name}" data-eq-id="${id}"${card.busy || disabled ? " disabled" : ""}>${escapeHtml(tr(labelKey))}</button>`;
    const track = card.native ? op("track", "ai_eq_btn_track", { disabled: !eqAvailable(card, "track", playback) }) : "";
    if (card.phase === "offered") {
      const preview = eqAvailable(card, "preview", playback);
      return (
        op("preview", "ai_eq_btn_preview", { primary: preview, disabled: !preview }) +
        track +
        op("save", "ai_eq_btn_save", { primary: !card.native })
      );
    }
    if (card.phase === "previewing" || card.phase === "track") {
      return op("restore", "ai_eq_btn_restore") + (card.phase === "previewing" ? track : "") + op("save", "ai_eq_btn_save", { primary: true });
    }
    if (card.phase === "saved" && card.canUndo) return op("undo", "ai_eq_btn_undo");
    if (card.phase === "expired" && card.action) {
      return `<button type="button" class="btn btn-sm" data-ai-eq-again="${id}"${card.busy ? " disabled" : ""}>${escapeHtml(tr(card.measured ? "ai_eq_btn_analyze" : "ai_eq_btn_again"))}</button>`;
    }
    return "";
  }

  function eqCardHtml(card, playback) {
    const scale = Math.max(3, ...card.bands.map((db) => Math.abs(db)));
    const bars = card.bands
      .map((db, i) => {
        const strongest = card.dominant === i;
        const hint = `${EQ_BAND_HZ[i]} Hz: ${formatDb(db)} dB${strongest ? ` (${tr("ai_eq_dominant_title")})` : ""}`;
        return `<span class="rytm-ai-eq-band${strongest ? " is-strongest" : ""}" title="${escapeAttr(hint)}" aria-hidden="true"><span class="rytm-ai-eq-plot"><span class="rytm-ai-eq-bar ${db < 0 ? "is-cut" : "is-boost"}" style="--eq-h:${Math.round((Math.abs(db) / scale) * 100)}%"></span></span><span class="rytm-ai-eq-hz">${formatHz(EQ_BAND_HZ[i])}</span></span>`;
      })
      .join("");
    const list = card.bands.map((db, i) => `${EQ_BAND_HZ[i]} Hz ${formatDb(db)} dB`).join(", ");
    return `
      <div class="rytm-ai-eq-card" data-eq-id="${escapeAttr(card.id)}" data-eq-phase="${card.phase}">
        <div class="rytm-ai-eq-head">
          <span class="rytm-ai-eq-title">${escapeHtml(card.title || tr("ai_eq_badge"))}</span>
          <span class="rytm-ai-eq-badge">${escapeHtml(tr("ai_eq_badge"))}</span>
        </div>
        ${card.summary ? `<div class="rytm-ai-eq-summary">${escapeHtml(card.summary)}</div>` : ""}
        <div class="rytm-ai-eq-bands" role="img" aria-label="${escapeAttr(tr("ai_eq_bands_aria", { list }))}">${bars}</div>
        <div class="rytm-ai-eq-note">${escapeHtml(card.busy ? tr("ai_working") : eqNote(card, playback))}</div>
        ${card.error ? `<div class="rytm-ai-eq-error">${escapeHtml(card.error)}</div>` : ""}
        <div class="rytm-ai-eq-actions">${eqActionsHtml(card, playback)}</div>
      </div>
    `;
  }

  function injectStyles() {
    if (document.getElementById(STYLE_ID)) return;
    const style = document.createElement("style");
    style.id = STYLE_ID;
    style.textContent = `
      .rytm-ai-backdrop {
        position: fixed;
        top: var(--titlebar-h, 44px);
        right: 0;
        bottom: var(--dock-h, 72px);
        left: 0;
        z-index: 22;
        background: color-mix(in srgb, var(--bg-canvas) 54%, transparent);
        opacity: 0;
        visibility: hidden;
        pointer-events: none;
        transition: opacity 0.2s ease, visibility 0.2s linear;
      }

      .rytm-ai-backdrop.open {
        opacity: 1;
        visibility: visible;
        pointer-events: auto;
      }

      body.mini-mode .rytm-ai-backdrop {
        display: none;
      }

      .rytm-ai-drawer {
        position: fixed;
        top: var(--titlebar-h, 44px);
        right: 0;
        bottom: var(--dock-h, 72px);
        width: min(440px, 100vw);
        z-index: 24;
        background: var(--bg-elevated, #15171c);
        color: var(--text-primary, #f0f2f5);
        border-left: 1px solid var(--border-strong, var(--border-hairline, #252832));
        box-shadow: var(--shadow-dock, -12px 0 34px rgba(0, 0, 0, 0.28));
        display: flex;
        flex-direction: column;
        transform: translateX(100%);
        visibility: hidden;
        transition: transform 0.22s cubic-bezier(0.22, 1, 0.36, 1), visibility 0.22s linear;
        font-family: var(--font-sans, system-ui, sans-serif);
      }

      body.axis-youtube .rytm-ai-backdrop,
      body.axis-youtube .rytm-ai-drawer {
        bottom: 0;
      }

      .rytm-ai-drawer.open {
        transform: translateX(0);
        visibility: visible;
      }

      html[data-has-wallpaper="on"] .rytm-ai-drawer,
      html[data-has-wallpaper="on"] .rytm-ai-header {
        background: color-mix(in srgb, var(--bg-elevated, #15171c) var(--surface-alpha-pct, 84%), transparent);
        backdrop-filter: blur(12px);
        -webkit-backdrop-filter: blur(12px);
      }

      body.mini-mode .rytm-ai-drawer {
        display: none;
      }

      .rytm-ai-header {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 10px;
        padding: 12px 14px 10px;
        border-bottom: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        background: var(--bg-elevated, #15171c);
      }

      .rytm-ai-title-wrap {
        display: flex;
        align-items: center;
        gap: 8px;
        min-width: 0;
      }

      .rytm-ai-orb {
        width: 24px;
        height: 24px;
        border-radius: var(--radius-md, 6px);
        background: var(--bg-active, rgba(229, 169, 76, 0.14));
        border: 1px solid var(--border-accent, rgba(229, 169, 76, 0.45));
        color: var(--accent-luminous, #e5a94c);
        display: inline-flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
      }

      .rytm-ai-title {
        font-size: 13.5px;
        font-weight: 650;
        color: var(--text-primary, #f0f2f5);
        white-space: nowrap;
      }

      .rytm-ai-status-badge {
        display: inline-flex;
        align-items: center;
        gap: 5px;
        font-size: 10.5px;
        font-weight: 600;
        padding: 2px 8px;
        border-radius: 999px;
        background: var(--bg-card, var(--bg-panel, #191b22));
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        color: var(--text-secondary, #a1a8b8);
        max-width: 190px;
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .rytm-ai-status-badge[data-state="connected"] {
        color: var(--accent-secondary, #4cc9a0);
        border-color: color-mix(in srgb, var(--accent-secondary, #4cc9a0) 45%, transparent);
      }

      .rytm-ai-status-badge[data-state="warning"] {
        color: var(--warn, #e6a832);
        border-color: color-mix(in srgb, var(--warn, #e6a832) 45%, transparent);
      }

      .rytm-ai-status-dot {
        width: 6px;
        height: 6px;
        border-radius: 50%;
        background: currentColor;
        flex-shrink: 0;
      }

      .rytm-ai-tabs {
        display: grid;
        grid-template-columns: repeat(3, minmax(0, 1fr));
        gap: 6px;
        padding: 8px 14px;
        border-bottom: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        background: var(--bg-elevated, #15171c);
      }

      .rytm-ai-tab-btn {
        appearance: none;
        border: 1px solid transparent;
        background: transparent;
        color: var(--text-secondary, #a1a8b8);
        font-size: 12px;
        font-weight: 600;
        padding: 6px 8px;
        min-width: 0;
        line-height: 1.25;
        overflow-wrap: anywhere;
        border-radius: var(--radius-md, 4px);
        cursor: pointer;
        transition: background 0.15s ease, color 0.15s ease, border-color 0.15s ease;
      }

      .rytm-ai-tab-btn:hover {
        background: var(--bg-hover, #22252e);
        color: var(--text-primary, #f0f2f5);
      }

      .rytm-ai-tab-btn.active {
        background: var(--bg-card, var(--bg-panel, #191b22));
        color: var(--text-primary, #f0f2f5);
        border-color: var(--border-accent, rgba(229, 169, 76, 0.45));
      }

      .rytm-ai-panel {
        flex: 1;
        min-height: 0;
        display: none;
        flex-direction: column;
      }

      .rytm-ai-panel.active {
        display: flex;
      }

      .rytm-ai-chips {
        display: flex;
        flex-wrap: wrap;
        gap: 6px;
        padding: 10px 14px 8px;
        border-bottom: 1px solid var(--border-subtle, var(--border-hairline, #252832));
      }

      .rytm-ai-chip {
        appearance: none;
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        background: var(--bg-card, var(--bg-panel, #191b22));
        color: var(--text-secondary, #a1a8b8);
        font-size: 11px;
        font-weight: 500;
        padding: 4px 9px;
        border-radius: 999px;
        cursor: pointer;
        transition: border-color 0.15s ease, color 0.15s ease, background 0.15s ease;
      }

      .rytm-ai-chip:hover {
        border-color: var(--accent-luminous, #e5a94c);
        color: var(--text-primary, #f0f2f5);
        background: var(--bg-hover, #22252e);
      }

      .rytm-ai-feed {
        flex: 1;
        min-height: 0;
        overflow-y: auto;
        padding: 12px 14px;
        display: flex;
        flex-direction: column;
        gap: 10px;
      }

      .rytm-ai-empty {
        padding: 14px;
        border-radius: var(--radius-lg, 6px);
        background: var(--bg-card, var(--bg-panel, #191b22));
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        display: flex;
        flex-direction: column;
        gap: 6px;
      }

      .rytm-ai-empty-title {
        font-size: 13px;
        font-weight: 650;
        color: var(--text-primary, #f0f2f5);
      }

      .rytm-ai-empty-desc {
        font-size: 12px;
        line-height: 1.5;
        color: var(--text-secondary, #a1a8b8);
      }

      .rytm-ai-onboard-section {
        display: flex;
        flex-direction: column;
        gap: 8px;
      }

      .rytm-ai-onboard-heading {
        font-size: 11px;
        font-weight: 700;
        letter-spacing: 0.03em;
        color: var(--text-muted, #828a9b);
        padding: 0 2px;
      }

      .rytm-ai-onboard-grid {
        display: flex;
        flex-direction: column;
        gap: 8px;
      }

      .rytm-ai-onboard-card {
        display: flex;
        flex-direction: column;
        gap: 6px;
        padding: 11px 12px;
        border-radius: var(--radius-lg, 6px);
        background: var(--bg-card, var(--bg-panel, #191b22));
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        transition: border-color 0.15s ease, background 0.15s ease;
      }

      .rytm-ai-onboard-card.recommended {
        border-color: var(--border-accent, rgba(229, 169, 76, 0.45));
        background: color-mix(in srgb, var(--accent-luminous, #e5a94c) 6%, var(--bg-card, #191b22));
      }

      .rytm-ai-onboard-card-title {
        font-size: 12.5px;
        font-weight: 650;
        color: var(--text-primary, #f0f2f5);
      }

      .rytm-ai-onboard-card-desc {
        font-size: 11.5px;
        line-height: 1.45;
        color: var(--text-secondary, #a1a8b8);
      }

      .rytm-ai-onboard-card-actions {
        display: flex;
        align-items: center;
        justify-content: flex-start;
        margin-top: 2px;
      }

      .rytm-ai-msg {
        display: flex;
        flex-direction: column;
        gap: 6px;
        padding: 10px 12px;
        border-radius: var(--radius-lg, 6px);
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        background: var(--bg-card, var(--bg-panel, #191b22));
        font-size: 12.5px;
        line-height: 1.5;
        word-break: break-word;
      }

      .rytm-ai-msg.user {
        align-self: flex-end;
        max-width: 88%;
        background: var(--bg-active, rgba(229, 169, 76, 0.14));
        border-color: var(--border-accent, rgba(229, 169, 76, 0.45));
      }

      .rytm-ai-msg.assistant {
        align-self: stretch;
      }

      .rytm-ai-msg-role {
        display: flex;
        align-items: center;
        justify-content: space-between;
        font-size: 10.5px;
        font-weight: 700;
        text-transform: uppercase;
        letter-spacing: 0.04em;
        color: var(--text-muted, #828a9b);
      }

      .rytm-ai-running-pill {
        display: inline-flex;
        align-items: center;
        gap: 5px;
        color: var(--accent-luminous, #e5a94c);
        font-weight: 600;
        text-transform: none;
        letter-spacing: 0;
      }

      .rytm-ai-pulse {
        width: 6px;
        height: 6px;
        border-radius: 50%;
        background: var(--accent-luminous, #e5a94c);
        animation: rytmAiPulse 1s ease-in-out infinite;
      }

      @keyframes rytmAiPulse {
        0%, 100% { opacity: 0.35; transform: scale(0.85); }
        50% { opacity: 1; transform: scale(1.15); }
      }

      @media (prefers-reduced-motion: reduce) {
        .rytm-ai-pulse { animation: none; }
        .rytm-ai-backdrop, .rytm-ai-drawer, .rytm-ai-trace-chev { transition: none; }
      }

      .rytm-ai-trace {
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        border-radius: var(--radius-md, 4px);
        background: var(--bg-well, var(--bg-elevated, #0e0f12));
        margin: 2px 0;
      }

      .rytm-ai-trace.has-error {
        border-color: color-mix(in srgb, var(--danger, #f0606d) 45%, transparent);
      }

      .rytm-ai-trace-summary {
        list-style: none;
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
        min-height: 28px;
        padding: 4px 9px;
        cursor: pointer;
        font-size: 11.5px;
        font-weight: 600;
        color: var(--text-secondary, #a1a8b8);
        user-select: none;
        border-radius: var(--radius-md, 4px);
      }

      .rytm-ai-trace-summary::-webkit-details-marker {
        display: none;
      }

      .rytm-ai-trace-summary:hover {
        color: var(--text-primary, #f0f2f5);
        background: var(--bg-hover, #22252e);
      }

      .rytm-ai-trace-summary:focus-visible {
        outline: 2px solid var(--accent-luminous);
        outline-offset: 2px;
      }

      .rytm-ai-trace.has-error .rytm-ai-trace-summary {
        color: var(--danger, #f0606d);
      }

      .rytm-ai-trace-left {
        display: inline-flex;
        align-items: center;
        gap: 6px;
        min-width: 0;
      }

      .rytm-ai-trace-label {
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }

      .rytm-ai-trace-chev {
        flex-shrink: 0;
        transition: transform 0.16s ease;
        opacity: 0.8;
      }

      .rytm-ai-trace[open] > .rytm-ai-trace-summary .rytm-ai-trace-chev {
        transform: rotate(90deg);
      }

      .rytm-ai-trace[open] > .rytm-ai-trace-summary {
        border-bottom: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        border-bottom-left-radius: 0;
        border-bottom-right-radius: 0;
      }

      .rytm-ai-steps {
        display: flex;
        flex-direction: column;
        gap: 4px;
        padding: 6px 8px;
      }

      .rytm-ai-step {
        display: flex;
        flex-direction: column;
        gap: 2px;
        padding: 5px 7px;
        border-radius: var(--radius-sm, 4px);
        background: var(--bg-card, var(--bg-panel, #191b22));
        border-left: 2px solid var(--border-subtle, var(--border-hairline, #252832));
        font-size: 11.5px;
      }

      .rytm-ai-step-head {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
      }

      .rytm-ai-tool-name {
        font-family: var(--font-mono, monospace);
        font-size: 11px;
        font-weight: 600;
        color: var(--accent-luminous, #e5a94c);
      }

      .rytm-ai-step-status {
        font-size: 10px;
        font-weight: 600;
        padding: 1px 6px;
        border-radius: 999px;
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        color: var(--text-secondary, #a1a8b8);
      }

      .rytm-ai-step-status.ok {
        color: var(--accent-secondary, #4cc9a0);
      }

      .rytm-ai-step-status.error {
        color: var(--danger, #f0606d);
      }

      .rytm-ai-step-detail {
        color: var(--text-secondary, #a1a8b8);
        font-family: var(--font-mono, monospace);
        font-size: 10.5px;
        white-space: pre-wrap;
        word-break: break-word;
      }

      .rytm-ai-msg-body {
        color: var(--text-primary, #f0f2f5);
      }

      .rytm-ai-msg-error {
        color: var(--danger, #f0606d);
        font-size: 12px;
      }

      .rytm-ai-inline-code {
        font-family: var(--font-mono, monospace);
        font-size: 11px;
        padding: 1px 4px;
        border-radius: 3px;
        background: var(--bg-well, var(--bg-elevated, #0e0f12));
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
      }

      .rytm-ai-composer {
        padding: 10px 14px 12px;
        border-top: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        background: var(--bg-elevated, #15171c);
        display: flex;
        flex-direction: column;
        gap: 8px;
      }

      .rytm-ai-textarea {
        width: 100%;
        min-height: 62px;
        max-height: 148px;
        resize: none;
        padding: 8px 10px;
        border-radius: var(--radius-md, 4px);
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        background: var(--bg-well, var(--bg-card, #0e0f12));
        color: var(--text-primary, #f0f2f5);
        font-family: inherit;
        font-size: 12.5px;
        line-height: 1.45;
      }

      .rytm-ai-composer-bar {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
      }

      .rytm-ai-hint {
        font-size: 11px;
        line-height: 1.45;
        color: var(--text-muted, #828a9b);
      }

      .rytm-ai-link {
        color: var(--accent-luminous, #e5a94c);
        text-decoration: underline;
        text-underline-offset: 2px;
      }

      .rytm-ai-composer-actions {
        display: flex;
        align-items: center;
        gap: 6px;
      }

      .rytm-ai-settings-scroll {
        flex: 1;
        min-height: 0;
        overflow-y: auto;
        padding: 12px 14px 16px;
        display: flex;
        flex-direction: column;
        gap: 12px;
      }

      .rytm-ai-card {
        padding: 12px;
        border-radius: var(--radius-lg, 6px);
        background: var(--bg-card, var(--bg-panel, #191b22));
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        display: flex;
        flex-direction: column;
        gap: 10px;
      }

      .rytm-ai-card-head {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
      }

      .rytm-ai-card-title {
        font-size: 12.5px;
        font-weight: 650;
        color: var(--text-primary, #f0f2f5);
      }

      .rytm-ai-field {
        display: flex;
        flex-direction: column;
        gap: 4px;
      }

      .rytm-ai-label-row {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
      }

      .rytm-ai-label {
        font-size: 11px;
        font-weight: 600;
        color: var(--text-secondary, #a1a8b8);
      }

      .rytm-ai-input,
      .rytm-ai-select {
        width: 100%;
        padding: 7px 9px;
        border-radius: var(--radius-md, 4px);
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        background: var(--bg-well, var(--bg-elevated, #0e0f12));
        color: var(--text-primary, #f0f2f5);
        font-family: inherit;
        font-size: 12px;
      }

      .rytm-ai-textarea:focus-visible,
      .rytm-ai-input:focus-visible,
      .rytm-ai-select:focus-visible {
        outline: 2px solid var(--accent-luminous);
        outline-offset: 2px;
      }

      .rytm-ai-input-row {
        display: flex;
        align-items: center;
        gap: 6px;
      }

      .rytm-ai-input-row .rytm-ai-input,
      .rytm-ai-input-row .rytm-ai-select {
        flex: 1;
        min-width: 0;
      }

      .rytm-ai-btn-row {
        display: flex;
        flex-wrap: wrap;
        gap: 6px;
        align-items: center;
      }

      .rytm-ai-details {
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        border-radius: var(--radius-md, 4px);
        padding: 8px 10px;
        background: var(--bg-well, var(--bg-elevated, #0e0f12));
      }

      .rytm-ai-details summary {
        cursor: pointer;
        font-size: 11.5px;
        font-weight: 600;
        color: var(--text-secondary, #a1a8b8);
        user-select: none;
      }

      .rytm-ai-details-body {
        display: flex;
        flex-direction: column;
        gap: 8px;
        margin-top: 9px;
      }

      .rytm-ai-banner {
        display: flex;
        flex-direction: column;
        gap: 7px;
        padding: 9px 10px;
        border-radius: var(--radius-md, 4px);
        border: 1px solid color-mix(in srgb, var(--warn, #e6a832) 45%, transparent);
        background: color-mix(in srgb, var(--warn, #e6a832) 10%, var(--bg-well, #0e0f12));
        font-size: 11.5px;
        line-height: 1.45;
        color: var(--text-primary, #f0f2f5);
      }

      .rytm-ai-waiting {
        display: flex;
        align-items: center;
        gap: 8px;
        padding: 8px 10px;
        border-radius: var(--radius-md, 4px);
        border: 1px solid var(--border-accent, rgba(229, 169, 76, 0.45));
        background: var(--bg-active, rgba(229, 169, 76, 0.14));
        font-size: 11.5px;
        line-height: 1.45;
        color: var(--text-primary, #f0f2f5);
      }

      .rytm-ai-feedback {
        font-size: 11.5px;
        line-height: 1.45;
        padding: 7px 9px;
        border-radius: var(--radius-sm, 4px);
        background: var(--bg-well, var(--bg-elevated, #0e0f12));
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        color: var(--text-secondary, #a1a8b8);
      }

      .rytm-ai-feedback.ok {
        color: var(--accent-secondary, #4cc9a0);
        border-color: color-mix(in srgb, var(--accent-secondary, #4cc9a0) 35%, transparent);
      }

      .rytm-ai-feedback.error {
        color: var(--danger, #f0606d);
        border-color: color-mix(in srgb, var(--danger, #f0606d) 35%, transparent);
      }

      .rytm-ai-msg-error-row {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
        flex-wrap: wrap;
      }

      #rytmAiSendBtn.is-stop {
        background: var(--danger, #f0606d);
        border-color: var(--danger, #f0606d);
        color: #ffffff;
      }

      .rytm-ai-mcp-tabs {
        display: flex;
        gap: 4px;
        flex-wrap: wrap;
      }

      .rytm-ai-code-wrap {
        position: relative;
      }

      .rytm-ai-code {
        margin: 0;
        padding: 9px 10px;
        border-radius: var(--radius-md, 4px);
        background: var(--bg-well, var(--bg-elevated, #0e0f12));
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        color: var(--text-primary, #f0f2f5);
        font-family: var(--font-mono, monospace);
        font-size: 11px;
        line-height: 1.45;
        overflow-x: auto;
        white-space: pre;
      }
    `;
    (document.head || document.documentElement).appendChild(style);
  }

  class AiAgentDrawer {
    constructor() {
      this.drawer = null;
      this.backdrop = null;
      this.activeTab = null;
      this.activeMcpTab = "claude";
      this.messages = [];
      this.eqPlayback = null;
      this.activeRun = null;
      this.activeRunId = null;
      this.activeAbort = null;
      this.cancelledRunIds = new Set();
      this.sending = false;
      this.config = null;
      this.configLoaded = false;
      this.escapeBound = false;
      this.globalBindingsBound = false;
      this.i18nUnsub = null;
      this.selectedProvider = "codex_cli";
      this.legacyProvider = null;
      this.ollamaModels = [];
      this.ollamaGuideVisible = false;
      this.oauthWaiting = false;
      this.oauthPollTimer = null;
      this.lastFeedback = null;
      this.localBusy = false;
      this.gallery = { query: "", group: "all" };
      this.sampleCache = new Map();
      this.sampleInflight = new Set();
      this.sampleErrors = new Map();
      this.galleryScroll = 0;
      this.previewConfig = {
        provider: "codex_cli",
        model: "auto",
        base_url: "",
        connected: false,
        has_credentials: false
      };
    }

    ensureBackdrop(targetParent) {
      const existingBackdrop = document.getElementById(BACKDROP_ID);
      if (existingBackdrop) {
        this.backdrop = existingBackdrop;
        return existingBackdrop;
      }
      const backdrop = document.createElement("div");
      backdrop.id = BACKDROP_ID;
      backdrop.className = "rytm-ai-backdrop";
      backdrop.setAttribute("aria-hidden", "true");
      backdrop.addEventListener("click", () => this.close());
      const host = targetParent || document.body;
      host.appendChild(backdrop);
      this.backdrop = backdrop;
      return backdrop;
    }

    mount(targetParent) {
      injectStyles();
      const existing = document.getElementById(DRAWER_ID);
      if (existing) {
        this.drawer = existing;
        this.ensureBackdrop(targetParent || existing.parentElement || document.body);
        this.syncTriggerButtons(this.isOpen());
        return existing;
      }

      const host = targetParent || document.body;
      this.ensureBackdrop(host);

      const drawer = document.createElement("aside");
      drawer.id = DRAWER_ID;
      drawer.className = "rytm-ai-drawer";
      drawer.setAttribute("aria-label", tr("ai_copilot"));
      drawer.setAttribute("aria-hidden", "true");
      drawer.innerHTML = this.buildShellHtml();

      host.appendChild(drawer);
      this.drawer = drawer;
      this.bindEvents();
      this.subscribeI18n();
      this.syncProviderFormFromSelection();
      this.renderMessages();
      this.renderGallery();
      this.renderMcpSnippet();
      this.refreshConfig({ silent: true });
      this.syncTriggerButtons(this.isOpen());
      return drawer;
    }

    subscribeI18n() {
      if (this.i18nUnsub) return;
      if (RYTM.i18n && typeof RYTM.i18n.onChange === "function") {
        this.i18nUnsub = RYTM.i18n.onChange(() => this.refreshI18n());
      }
    }

    getProviderMeta(id) {
      return PROVIDERS.find((p) => p.id === id) || PROVIDERS[0];
    }

    isProviderConnected() {
      if (isPreviewMode()) {
        return Boolean(this.previewConfig?.connected || this.previewConfig?.has_credentials);
      }
      const cfg = this.config;
      if (!cfg) return false;
      return Boolean(
        cfg.connected ||
          cfg.authenticated ||
          cfg.has_credentials ||
          cfg.api_key_set ||
          cfg.oauth_connected ||
          cfg.provider === "ollama"
      );
    }

    buildShellHtml() {
      const chipsHtml = QUICK_CHIPS.map(
        (c) => `<button class="rytm-ai-chip" type="button" data-ai-chip="${escapeAttr(c.id)}">${escapeHtml(tr(c.labelKey))}</button>`
      ).join("");

      const providerOptionsHtml = PROVIDERS.map(
        (p) => `<option value="${escapeAttr(p.id)}">${escapeHtml(tr(p.labelKey))}</option>`
      ).join("");

      const codexPicksHtml = CODEX_MODEL_CHOICES.map(
        (c) => `<button class="btn btn-sm rytm-ai-codex-pick" type="button" data-codex-model="${escapeAttr(c.model)}" aria-pressed="false">${escapeHtml(tr(c.labelKey))}</button>`
      ).join("");

      return `
        <div class="rytm-ai-header">
          <div class="rytm-ai-title-wrap">
            <span class="rytm-ai-orb" aria-hidden="true">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                <path d="M12 3l2.2 5.8L20 11l-5.8 2.2L12 19l-2.2-5.8L4 11l5.8-2.2Z"/>
              </svg>
            </span>
            <span class="rytm-ai-title" id="rytmAiHeaderTitle">${escapeHtml(tr("ai_copilot"))}</span>
          </div>
          <div style="display:flex;align-items:center;gap:6px;min-width:0">
            <span class="rytm-ai-status-badge" id="rytmAiStatusBadge" data-state="idle">
              <span class="rytm-ai-status-dot"></span>
              <span id="rytmAiStatusText">${escapeHtml(tr("ai_status_checking"))}</span>
            </span>
            <button class="tb-icon-btn" id="rytmAiCloseBtn" type="button" aria-label="${escapeAttr(tr("ai_close_aria"))}" title="${escapeAttr(tr("ai_close_title"))}">
              <svg width="14" height="14" viewBox="0 0 24 24" stroke="currentColor" stroke-width="2">
                <line x1="6" y1="6" x2="18" y2="18"/><line x1="18" y1="6" x2="6" y2="18"/>
              </svg>
            </button>
          </div>
        </div>

        <div class="rytm-ai-tabs" id="rytmAiTabList" role="tablist" aria-label="${escapeAttr(tr("ai_tabs_aria"))}">
          <button class="rytm-ai-tab-btn active" type="button" role="tab" aria-selected="true" data-ai-tab="chat">
            ${escapeHtml(tr("ai_tab_chat"))}
          </button>
          <button class="rytm-ai-tab-btn" type="button" role="tab" aria-selected="false" data-ai-tab="samples">
            ${escapeHtml(tr("ai_tab_samples"))}
          </button>
          <button class="rytm-ai-tab-btn" type="button" role="tab" aria-selected="false" data-ai-tab="providers">
            ${escapeHtml(tr("ai_tab_providers"))}
          </button>
        </div>

        <section class="rytm-ai-panel active" id="rytmAiTabChat" role="tabpanel">
          <div class="rytm-ai-chips" id="rytmAiChipsRow">${chipsHtml}</div>
          <div class="rytm-ai-feed" id="rytmAiFeed"></div>
          <div class="rytm-ai-composer">
            <button id="rytmAiQuote" type="button" class="btn btn-sm" hidden></button>
            <label class="sr-only" for="rytmAiPromptInput">${escapeHtml(promptLabel())}</label>
            <textarea
              class="rytm-ai-textarea"
              id="rytmAiPromptInput"
              aria-label="${escapeAttr(promptLabel())}"
              placeholder="${escapeAttr(tr("ai_chat_placeholder"))}"
              rows="2"
            ></textarea>
            <div class="rytm-ai-composer-bar">
              <span class="rytm-ai-hint" id="rytmAiComposerHint">${escapeHtml(tr("ai_composer_hint"))}</span>
              <div class="rytm-ai-composer-actions">
                <button class="btn btn-sm" id="rytmAiClearChatBtn" type="button">${escapeHtml(tr("ai_clear_chat"))}</button>
                <button class="btn btn-accent btn-sm" id="rytmAiSendBtn" type="button">${escapeHtml(tr("ai_send"))}</button>
              </div>
            </div>
          </div>
        </section>

        <section class="rytm-ai-panel" id="rytmAiTabSamples" role="tabpanel">
          <div class="rytm-ai-gallery-head">
            <p class="rytm-ai-gallery-intro" id="rytmAiGalleryIntro">${escapeHtml(tr("ai_gallery_intro"))}</p>
            <label class="sr-only" id="rytmAiGallerySearchLabel" for="rytmAiGallerySearch">${escapeHtml(tr("ai_gallery_search_label"))}</label>
            <input class="rytm-ai-input rytm-ai-gallery-search" id="rytmAiGallerySearch" type="search" autocomplete="off" autocapitalize="off" spellcheck="false" enterkeyhint="search" placeholder="${escapeAttr(tr("ai_gallery_search_placeholder"))}">
            <div class="rytm-ai-gallery-groups" id="rytmAiGalleryGroups" role="group" aria-label="${escapeAttr(tr("ai_gallery_groups_aria"))}"></div>
            <div id="rytmAiGalleryNotice"></div>
            <div class="rytm-ai-gallery-status" id="rytmAiGalleryStatus" role="status" aria-live="polite"></div>
          </div>
          <div class="rytm-ai-gallery-list" id="rytmAiGalleryList"></div>
        </section>

        <section class="rytm-ai-panel" id="rytmAiTabProviders" role="tabpanel">
          <div class="rytm-ai-settings-scroll">
            <div class="rytm-ai-card">
              <div class="rytm-ai-card-head">
                <span class="rytm-ai-card-title" id="rytmAiProviderCardTitle">${escapeHtml(tr("ai_provider_card_title"))}</span>
                <button class="btn btn-sm" id="rytmAiRefreshCfgBtn" type="button">${escapeHtml(tr("ai_refresh"))}</button>
              </div>

              <div class="rytm-ai-banner hidden" id="rytmAiLegacyBanner">
                <div id="rytmAiLegacyBannerText"></div>
                <div class="rytm-ai-btn-row">
                  <button class="btn btn-accent btn-sm" id="rytmAiLegacySwitchBtn" type="button">${escapeHtml(tr("ai_legacy_switch_btn"))}</button>
                  <button class="btn btn-sm" id="rytmAiLegacyClearBtn" type="button">${escapeHtml(tr("ai_btn_clear_auth"))}</button>
                </div>
              </div>

              <div class="rytm-ai-field">
                <label class="rytm-ai-label" id="rytmAiProviderLabel" for="rytmAiProviderSelect">${escapeHtml(tr("ai_provider_label"))}</label>
                <select class="rytm-ai-select" id="rytmAiProviderSelect">${providerOptionsHtml}</select>
              </div>

              <div class="rytm-ai-hint" id="rytmAiProviderHint"></div>

              <div class="rytm-ai-field hidden" id="rytmAiOAuthClientIdField">
                <label class="rytm-ai-label" id="rytmAiOAuthClientIdLabel" for="rytmAiOAuthClientIdInput">${escapeHtml(tr("ai_oauth_client_id_label"))}</label>
                <input class="rytm-ai-input" id="rytmAiOAuthClientIdInput" type="text" autocomplete="off" placeholder="app_...">
              </div>

              <div class="rytm-ai-btn-row" id="rytmAiOAuthRow">
                <button class="btn btn-accent btn-sm" id="rytmAiOAuthBtn" type="button">${escapeHtml(tr("ai_btn_codex_login"))}</button>
              </div>

              <div class="rytm-ai-waiting hidden" id="rytmAiOAuthWaitingBanner">
                <span class="rytm-ai-pulse"></span>
                <span id="rytmAiOAuthWaitingText">${escapeHtml(tr("ai_codex_oauth_waiting"))}</span>
              </div>

              <details class="rytm-ai-details hidden" id="rytmAiOAuthAdvanced">
                <summary id="rytmAiOAuthAdvancedSummary">${escapeHtml(tr("ai_oauth_advanced_summary"))}</summary>
                <div class="rytm-ai-details-body">
                  <div class="rytm-ai-field">
                    <label class="rytm-ai-label" id="rytmAiOAuthAuthorizeLabel" for="rytmAiOAuthAuthorizeInput">${escapeHtml(tr("ai_oauth_authorize_url_label"))}</label>
                    <input class="rytm-ai-input" id="rytmAiOAuthAuthorizeInput" type="url" autocomplete="off" placeholder="https://auth.openai.com/oauth/authorize">
                  </div>
                  <div class="rytm-ai-field">
                    <label class="rytm-ai-label" id="rytmAiOAuthTokenLabel" for="rytmAiOAuthTokenInput">${escapeHtml(tr("ai_oauth_token_url_label"))}</label>
                    <input class="rytm-ai-input" id="rytmAiOAuthTokenInput" type="url" autocomplete="off" placeholder="https://auth.openai.com/oauth/token">
                  </div>
                  <div class="rytm-ai-field">
                    <label class="rytm-ai-label" id="rytmAiOAuthScopesLabel" for="rytmAiOAuthScopesInput">${escapeHtml(tr("ai_oauth_scopes_label"))}</label>
                    <input class="rytm-ai-input" id="rytmAiOAuthScopesInput" type="text" autocomplete="off" placeholder="openid profile email offline_access">
                  </div>
                </div>
              </details>

              <div class="rytm-ai-field" id="rytmAiBaseUrlField">
                <label class="rytm-ai-label" id="rytmAiBaseUrlLabel" for="rytmAiBaseUrlInput">${escapeHtml(tr("ai_base_url_label"))}</label>
                <div class="rytm-ai-input-row">
                  <input class="rytm-ai-input" id="rytmAiBaseUrlInput" type="url" autocomplete="off" placeholder="http://127.0.0.1:11434/v1">
                  <button class="btn btn-sm hidden" id="rytmAiDetectOllamaBtn" type="button">${escapeHtml(tr("ai_btn_detect_ollama"))}</button>
                </div>
              </div>

              <div class="rytm-ai-hint hidden" id="rytmAiOllamaGuide">
                <span id="rytmAiOllamaGuidePrefix">${escapeHtml(tr("ai_ollama_guide_prefix"))}</span>
                <a class="rytm-ai-link" id="rytmAiOllamaGuideLink" href="https://ollama.com" target="_blank" rel="noopener">${escapeHtml(tr("ai_ollama_guide_link"))}</a>
              </div>

              <div class="rytm-ai-field hidden" id="rytmAiOllamaSelectField">
                <select class="rytm-ai-select" id="rytmAiOllamaModelSelect"></select>
              </div>

              <div class="rytm-ai-field" id="rytmAiModelField">
                <label class="rytm-ai-label" id="rytmAiModelLabel" for="rytmAiModelInput">${escapeHtml(tr("ai_model_label"))}</label>
                <input class="rytm-ai-input" id="rytmAiModelInput" type="text" list="rytmAiModelDatalist" autocomplete="off" placeholder="${escapeAttr(tr("ai_model_placeholder"))}">
                <datalist id="rytmAiModelDatalist"></datalist>
                <div class="rytm-ai-codex-picks hidden" id="rytmAiCodexModelPicks">
                  <span class="rytm-ai-label" id="rytmAiCodexModelLabel">${escapeHtml(tr("ai_codex_model_label"))}</span>
                  <div class="rytm-ai-btn-row" role="group" aria-labelledby="rytmAiCodexModelLabel">${codexPicksHtml}</div>
                  <span class="rytm-ai-hint" id="rytmAiCodexModelHint">${escapeHtml(tr("ai_codex_model_hint"))}</span>
                </div>
              </div>

              <div class="rytm-ai-field" id="rytmAiApiKeyField">
                <div class="rytm-ai-label-row">
                  <label class="rytm-ai-label" id="rytmAiApiKeyLabel" for="rytmAiApiKeyInput">${escapeHtml(tr("ai_api_key_label"))}</label>
                  <a class="rytm-ai-hint rytm-ai-link hidden" id="rytmAiKeyGuideLink" href="https://platform.openai.com/api-keys" target="_blank" rel="noopener">${escapeHtml(tr("ai_openai_key_link"))}</a>
                </div>
                <input class="rytm-ai-input" id="rytmAiApiKeyInput" type="password" autocomplete="off" placeholder="sk-...">
              </div>

              <details class="rytm-ai-details hidden" id="rytmAiOpenRouterManual">
                <summary id="rytmAiOpenRouterManualSummary">${escapeHtml(tr("ai_openrouter_manual_summary"))}</summary>
                <div class="rytm-ai-details-body" id="rytmAiOpenRouterManualBody"></div>
              </details>

              <div class="rytm-ai-btn-row" id="rytmAiPrimaryActionsRow">
                <button class="btn btn-accent btn-sm" id="rytmAiSaveAndTestBtn" type="button">${escapeHtml(tr("ai_btn_save_and_test"))}</button>
                <button class="btn btn-sm" id="rytmAiTestBtn" type="button">${escapeHtml(tr("ai_btn_test_connection"))}</button>
                <button class="btn btn-sm" id="rytmAiClearCredsBtn" type="button">${escapeHtml(tr("ai_btn_clear_auth"))}</button>
              </div>

              <div class="rytm-ai-feedback hidden" id="rytmAiProviderFeedback"></div>
            </div>

            <div class="rytm-ai-card" id="rytmAiMcpCard">
              <div class="rytm-ai-card-head">
                <span class="rytm-ai-card-title" id="rytmAiMcpTitle">${escapeHtml(tr("ai_mcp_title"))}</span>
                <button class="btn btn-sm" id="rytmAiCopyMcpBtn" type="button">${escapeHtml(tr("ai_mcp_copy"))}</button>
              </div>
              <div class="rytm-ai-hint" id="rytmAiMcpDesc">${escapeHtml(tr("ai_mcp_desc"))}</div>
              <div class="rytm-ai-mcp-tabs">
                <button class="rytm-ai-chip" type="button" data-mcp-tab="claude">${escapeHtml(tr("ai_mcp_tab_claude"))}</button>
                <button class="rytm-ai-chip" type="button" data-mcp-tab="vscode">${escapeHtml(tr("ai_mcp_tab_vscode"))}</button>
                <button class="rytm-ai-chip" type="button" data-mcp-tab="codex">${escapeHtml(tr("ai_mcp_tab_codex"))}</button>
              </div>
              <div class="rytm-ai-code-wrap">
                <pre class="rytm-ai-code" id="rytmAiMcpCode"></pre>
              </div>
            </div>
          </div>
        </section>
      `;
    }

    bindEvents() {
      if (!this.drawer) return;

      this.drawer.querySelector("#rytmAiCloseBtn")?.addEventListener("click", () => this.close());

      this.drawer.querySelectorAll("[data-ai-tab]").forEach((btn) => {
        btn.addEventListener("click", () => this.switchTab(btn.dataset.aiTab));
      });

      this.drawer.querySelectorAll("[data-ai-chip]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const chip = QUICK_CHIPS.find((c) => c.id === btn.dataset.aiChip);
          if (chip) this.sendPrompt(tr(chip.promptKey));
        });
      });

      const promptInput = this.drawer.querySelector("#rytmAiPromptInput");
      if (promptInput) {
        promptInput.addEventListener("keydown", (e) => {
          if (e.isComposing || e.keyCode === 229) return;
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            this.submitFromInput();
          }
        });
      }

      this.drawer.querySelector("#rytmAiQuote")?.addEventListener("click", () => this.quoteAnswer(""));
      this.drawer.querySelector("#rytmAiSendBtn")?.addEventListener("click", () => {
        if (this.sending) this.cancelActiveRun();
        else this.submitFromInput();
      });
      this.drawer.querySelector("#rytmAiClearChatBtn")?.addEventListener("click", () => {
        if (this.sending) this.cancelActiveRun();
        this.messages = [];
        this.quoteAnswer("");
        this.activeRun = null;
        this.renderMessages();
      });

      const feed = this.drawer.querySelector("#rytmAiFeed");
      feed?.addEventListener("click", (e) => this.onFeedClick(e));
      if (feed && typeof ResizeObserver !== "undefined") {
        let height = feed.clientHeight;
        new ResizeObserver(() => {
          const next = feed.clientHeight;
          if (next > 0 && next < height && nearFeedEnd(feed, height)) {
            feed.scrollTop = feed.scrollHeight;
          }
          height = next;
        }).observe(feed);
      }
      this.drawer.querySelector("#rytmAiTabSamples")?.addEventListener("click", (e) => this.onGalleryClick(e));
      const gallerySearch = this.drawer.querySelector("#rytmAiGallerySearch");
      if (gallerySearch) {
        gallerySearch.addEventListener("input", () => this.setGalleryQuery(gallerySearch.value));
        gallerySearch.addEventListener("keydown", (e) => {
          if (e.isComposing || e.keyCode === 229) return;
          if (e.key === "Escape" && gallerySearch.value) {
            e.preventDefault();
            e.stopPropagation();
            gallerySearch.value = "";
            this.setGalleryQuery("");
          }
        });
      }
      // A hidden panel loses its scroll offset, so it is kept here and put back when the tab is shown again.
      const galleryList = this.drawer.querySelector("#rytmAiGalleryList");
      galleryList?.addEventListener(
        "scroll",
        () => {
          if (this.activeTab === "samples") this.galleryScroll = galleryList.scrollTop;
        },
        { passive: true }
      );
      this.drawer.querySelector("#rytmAiModelInput")?.addEventListener("input", () => this.syncCodexModelPicks());
      this.drawer.querySelector("#rytmAiCodexModelPicks")?.addEventListener("click", (e) => this.onCodexPick(e));

      const providerSel = this.drawer.querySelector("#rytmAiProviderSelect");
      if (providerSel) {
        providerSel.addEventListener("change", () => {
        this.quoteAnswer("");
        this.selectedProvider = providerSel.value;
          this.ollamaGuideVisible = false;
          this.stopOAuthPolling();
          this.syncProviderFormFromSelection({ resetDefaults: true });
        });
      }

      const ollamaSel = this.drawer.querySelector("#rytmAiOllamaModelSelect");
      if (ollamaSel) {
        ollamaSel.addEventListener("change", () => {
          const modelInput = this.drawer?.querySelector("#rytmAiModelInput");
          if (modelInput && ollamaSel.value) modelInput.value = ollamaSel.value;
        });
      }

      this.drawer.querySelector("#rytmAiRefreshCfgBtn")?.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) return;
        this.refreshConfig({ silent: false });
      });
      this.drawer.querySelector("#rytmAiOAuthBtn")?.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) return;
        this.startOAuth();
      });
      this.drawer.querySelector("#rytmAiDetectOllamaBtn")?.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) return;
        this.detectOllamaModels();
      });
      this.drawer.querySelector("#rytmAiSaveAndTestBtn")?.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) return;
        this.saveAndTest();
      });
      this.drawer.querySelector("#rytmAiTestBtn")?.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) return;
        this.testConnection();
      });
      this.drawer.querySelector("#rytmAiClearCredsBtn")?.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) return;
        this.clearCredentials();
      });
      this.drawer.querySelector("#rytmAiLegacyClearBtn")?.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) return;
        this.clearCredentials();
      });
      this.drawer.querySelector("#rytmAiLegacySwitchBtn")?.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) return;
        this.legacyProvider = null;
        this.selectedProvider = "codex_cli";
        this.syncProviderFormFromSelection({ resetDefaults: true });
        this.renderLegacyBanner();
      });

      this.drawer.querySelectorAll("[data-mcp-tab]").forEach((btn) => {
        btn.addEventListener("click", () => {
          this.activeMcpTab = btn.dataset.mcpTab || "claude";
          this.renderMcpSnippet();
        });
      });

      this.drawer.querySelector("#rytmAiCopyMcpBtn")?.addEventListener("click", async (e) => {
        if (e && e.isTrusted === false) return;
        const text = this.getMcpSnippetText();
        const btn = this.drawer.querySelector("#rytmAiCopyMcpBtn");
        try {
          await copyToClipboard(text);
          if (btn) {
            btn.textContent = tr("ai_mcp_copied");
            setTimeout(() => {
              if (btn) btn.textContent = tr("ai_mcp_copy");
            }, 1500);
          }
        } catch (_) {
          this.showProviderFeedback("error", tr("ai_clipboard_unavailable"));
        }
      });

      if (!this.escapeBound) {
        this.escapeBound = true;
        document.addEventListener("keydown", (e) => {
          if (e.isComposing || e.keyCode === 229) return;
          if (e.key === "Escape" && this.isOpen()) {
            e.preventDefault();
            e.stopPropagation();
            this.close();
          }
        });
      }
    }

    initGlobalBindings() {
      this.subscribeI18n();
      this.syncTriggerButtons(this.isOpen());
      if (this.globalBindingsBound) return;
      this.globalBindingsBound = true;

      // Capture phase prevents double-toggling when another script also binds #aiCopilotBtn or Ctrl+J.
      document.addEventListener(
        "click",
        (e) => {
          const btn =
            e.target && typeof e.target.closest === "function"
              ? e.target.closest("#aiCopilotBtn")
              : null;
          if (!btn) return;
          e.preventDefault();
          e.stopPropagation();
          this.toggle();
        },
        true
      );

      window.addEventListener(
        "keydown",
        (e) => {
          if (e.isComposing || e.keyCode === 229) return;
          if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && String(e.key || "").toLowerCase() === "j") {
            e.preventDefault();
            e.stopPropagation();
            e.stopImmediatePropagation();
            if (e.repeat) return;
            RYTM.commandPalette?.close?.();
            this.toggle();
          }
        },
        true
      );
    }

    refreshI18n() {
      if (!this.drawer) return;
      this.drawer.setAttribute("aria-label", tr("ai_copilot"));

      const setText = (sel, text) => {
        const el = this.drawer.querySelector(sel);
        if (el) el.textContent = text;
      };

      setText("#rytmAiHeaderTitle", tr("ai_copilot"));
      const closeBtn = this.drawer.querySelector("#rytmAiCloseBtn");
      if (closeBtn) {
        closeBtn.setAttribute("aria-label", tr("ai_close_aria"));
        closeBtn.setAttribute("title", tr("ai_close_title"));
      }

      const tabList = this.drawer.querySelector("#rytmAiTabList");
      if (tabList) tabList.setAttribute("aria-label", tr("ai_tabs_aria"));
      setText('[data-ai-tab="chat"]', tr("ai_tab_chat"));
      setText('[data-ai-tab="samples"]', tr("ai_tab_samples"));
      setText('[data-ai-tab="providers"]', tr("ai_tab_providers"));

      QUICK_CHIPS.forEach((chip) => {
        setText(`[data-ai-chip="${chip.id}"]`, tr(chip.labelKey));
      });

      const promptInput = this.drawer.querySelector("#rytmAiPromptInput");
      if (promptInput) {
        promptInput.setAttribute("placeholder", tr("ai_chat_placeholder"));
        promptInput.setAttribute("aria-label", promptLabel());
      }
      setText('label[for="rytmAiPromptInput"]', promptLabel());
      setText("#rytmAiComposerHint", tr("ai_composer_hint"));
      setText("#rytmAiClearChatBtn", tr("ai_clear_chat"));
      setText("#rytmAiSendBtn", this.sending ? tr("ai_stop") : tr("ai_send"));

      setText("#rytmAiProviderCardTitle", tr("ai_provider_card_title"));
      setText("#rytmAiRefreshCfgBtn", tr("ai_refresh"));
      setText("#rytmAiProviderLabel", tr("ai_provider_label"));
      setText("#rytmAiLegacySwitchBtn", tr("ai_legacy_switch_btn"));
      setText("#rytmAiLegacyClearBtn", tr("ai_btn_clear_auth"));
      setText("#rytmAiOAuthClientIdLabel", tr("ai_oauth_client_id_label"));
      setText("#rytmAiOAuthAdvancedSummary", tr("ai_oauth_advanced_summary"));
      setText("#rytmAiOAuthAuthorizeLabel", tr("ai_oauth_authorize_url_label"));
      setText("#rytmAiOAuthTokenLabel", tr("ai_oauth_token_url_label"));
      setText("#rytmAiOAuthScopesLabel", tr("ai_oauth_scopes_label"));
      setText("#rytmAiDetectOllamaBtn", tr("ai_btn_detect_ollama"));
      setText("#rytmAiOllamaGuidePrefix", tr("ai_ollama_guide_prefix"));
      setText("#rytmAiOllamaGuideLink", tr("ai_ollama_guide_link"));
      setText("#rytmAiModelLabel", tr("ai_model_label"));
      setText("#rytmAiOpenRouterManualSummary", tr("ai_openrouter_manual_summary"));
      setText("#rytmAiSaveAndTestBtn", tr("ai_btn_save_and_test"));
      setText("#rytmAiTestBtn", tr("ai_btn_test_connection"));
      setText("#rytmAiClearCredsBtn", tr("ai_btn_clear_auth"));

      setText("#rytmAiGalleryIntro", tr("ai_gallery_intro"));
      setText("#rytmAiGallerySearchLabel", tr("ai_gallery_search_label"));
      this.drawer.querySelector("#rytmAiGallerySearch")?.setAttribute("placeholder", tr("ai_gallery_search_placeholder"));
      this.drawer.querySelector("#rytmAiGalleryGroups")?.setAttribute("aria-label", tr("ai_gallery_groups_aria"));
      setText("#rytmAiCodexModelLabel", tr("ai_codex_model_label"));
      setText("#rytmAiCodexModelHint", tr("ai_codex_model_hint"));
      CODEX_MODEL_CHOICES.forEach((choice) => {
        setText(`[data-codex-model="${choice.model}"]`, tr(choice.labelKey));
      });

      setText("#rytmAiMcpTitle", tr("ai_mcp_title"));
      setText("#rytmAiCopyMcpBtn", tr("ai_mcp_copy"));
      setText("#rytmAiMcpDesc", tr("ai_mcp_desc"));
      setText('[data-mcp-tab="claude"]', tr("ai_mcp_tab_claude"));
      setText('[data-mcp-tab="vscode"]', tr("ai_mcp_tab_vscode"));
      setText('[data-mcp-tab="codex"]', tr("ai_mcp_tab_codex"));

      const providerSel = this.drawer.querySelector("#rytmAiProviderSelect");
      if (providerSel) {
        Array.from(providerSel.options).forEach((opt) => {
          const meta = PROVIDERS.find((p) => p.id === opt.value);
          if (meta) opt.textContent = tr(meta.labelKey);
        });
      }

      this.syncProviderFormFromSelection();
      this.renderLegacyBanner();
      this.refreshStatusBadgeFromState();
      this.renderMessages();
      this.renderGallery();
      if (this.activeTab === "samples" || this.sampleCache.size > 0) this.ensureSamples({ force: true });
    }

    syncTriggerButtons(isOpen) {
      const open = Boolean(isOpen);
      const ids = ["aiCopilotBtn"];
      for (const id of ids) {
        const el = document.getElementById(id);
        if (!el) continue;
        el.classList.toggle("active", open);
        el.setAttribute("aria-expanded", open ? "true" : "false");
      }
    }

    isOpen() {
      return Boolean(this.drawer && this.drawer.classList.contains("open"));
    }

    open() {
      this.mount();
      if (this.backdrop) {
        this.backdrop.classList.add("open");
        this.backdrop.setAttribute("aria-hidden", "false");
      }
      this.drawer.classList.add("open");
      this.drawer.setAttribute("aria-hidden", "false");
      if (!this.configLoaded) {
        this.refreshConfig({ silent: true });
      }
      if (!this.activeTab) {
        this.switchTab(this.messages.length || isPreviewMode() ? "chat" : "samples");
      } else if (this.activeTab === "samples") {
        this.ensureSamples({ force: true });
      }
      if (this.activeTab === "chat") {
        requestAnimationFrame(() => {
          if (this.activeTab === "chat" && this.isOpen()) this.drawer.querySelector("#rytmAiPromptInput")?.focus();
        });
      }
      this.syncTriggerButtons(true);
    }

    close() {
      if (this.backdrop) {
        this.backdrop.classList.remove("open");
        this.backdrop.setAttribute("aria-hidden", "true");
      }
      if (!this.drawer) {
        this.syncTriggerButtons(false);
        return;
      }
      this.drawer.classList.remove("open");
      this.drawer.setAttribute("aria-hidden", "true");
      this.syncTriggerButtons(false);
    }

    toggle() {
      if (this.isOpen()) this.close();
      else this.open();
    }

    switchTab(tab) {
      this.activeTab = tab === "providers" || tab === "samples" ? tab : "chat";
      if (!this.drawer) return;
      this.drawer.querySelectorAll("[data-ai-tab]").forEach((btn) => {
        const isActive = btn.dataset.aiTab === this.activeTab;
        btn.classList.toggle("active", isActive);
        btn.setAttribute("aria-selected", isActive ? "true" : "false");
      });
      this.drawer.querySelector("#rytmAiTabChat")?.classList.toggle("active", this.activeTab === "chat");
      this.drawer.querySelector("#rytmAiTabSamples")?.classList.toggle("active", this.activeTab === "samples");
      this.drawer.querySelector("#rytmAiTabProviders")?.classList.toggle("active", this.activeTab === "providers");
      if (this.activeTab === "samples") this.ensureSamples({ force: true });
    }

    renderLegacyBanner() {
      if (!this.drawer) return;
      const banner = this.drawer.querySelector("#rytmAiLegacyBanner");
      const textEl = this.drawer.querySelector("#rytmAiLegacyBannerText");
      if (!banner || !textEl) return;
      if (!this.legacyProvider) {
        banner.classList.add("hidden");
        textEl.textContent = "";
        return;
      }
      banner.classList.remove("hidden");
      textEl.textContent = tr("ai_legacy_banner", { provider: formatProviderName(this.legacyProvider) });
    }

    updateModelDatalist(meta) {
      if (!this.drawer) return;
      const dl = this.drawer.querySelector("#rytmAiModelDatalist");
      const ollamaSelField = this.drawer.querySelector("#rytmAiOllamaSelectField");
      const ollamaSel = this.drawer.querySelector("#rytmAiOllamaModelSelect");
      if (!dl) return;

      const models = meta.id === "ollama" && this.ollamaModels.length
        ? this.ollamaModels
        : (meta.presetModels || []);

      dl.innerHTML = models.map((m) => `<option value="${escapeAttr(m)}"></option>`).join("");

      if (ollamaSelField && ollamaSel) {
        const showSelect = meta.id === "ollama" && this.ollamaModels.length > 0;
        ollamaSelField.classList.toggle("hidden", !showSelect);
        if (showSelect) {
          const curVal = this.drawer.querySelector("#rytmAiModelInput")?.value || "";
          ollamaSel.innerHTML = this.ollamaModels
            .map((m) => `<option value="${escapeAttr(m)}" ${m === curVal ? "selected" : ""}>${escapeHtml(m)}</option>`)
            .join("");
        } else {
          ollamaSel.innerHTML = "";
        }
      }
    }

    syncProviderFormFromSelection({ resetDefaults = false } = {}) {
      if (!this.drawer) return;
      const meta = this.getProviderMeta(this.selectedProvider);
      const sel = this.drawer.querySelector("#rytmAiProviderSelect");
      const hintEl = this.drawer.querySelector("#rytmAiProviderHint");
      const oauthBtn = this.drawer.querySelector("#rytmAiOAuthBtn");
      const oauthWaitingText = this.drawer.querySelector("#rytmAiOAuthWaitingText");
      const oauthRow = this.drawer.querySelector("#rytmAiOAuthRow");
      const waitingBanner = this.drawer.querySelector("#rytmAiOAuthWaitingBanner");
      const manualDetails = this.drawer.querySelector("#rytmAiOpenRouterManual");
      const manualBody = this.drawer.querySelector("#rytmAiOpenRouterManualBody");
      const card = this.drawer.querySelector("#rytmAiTabProviders .rytm-ai-card");

      const baseUrlField = this.drawer.querySelector("#rytmAiBaseUrlField");
      const baseUrlLabel = this.drawer.querySelector("#rytmAiBaseUrlLabel");
      const baseUrlInput = this.drawer.querySelector("#rytmAiBaseUrlInput");
      const detectOllamaBtn = this.drawer.querySelector("#rytmAiDetectOllamaBtn");
      const ollamaGuide = this.drawer.querySelector("#rytmAiOllamaGuide");
      const ollamaSelectField = this.drawer.querySelector("#rytmAiOllamaSelectField");

      const modelField = this.drawer.querySelector("#rytmAiModelField");
      const modelInput = this.drawer.querySelector("#rytmAiModelInput");

      const apiKeyField = this.drawer.querySelector("#rytmAiApiKeyField");
      const apiKeyLabel = this.drawer.querySelector("#rytmAiApiKeyLabel");
      const apiKeyInput = this.drawer.querySelector("#rytmAiApiKeyInput");
      const keyGuideLink = this.drawer.querySelector("#rytmAiKeyGuideLink");
      const saveAndTestBtn = this.drawer.querySelector("#rytmAiSaveAndTestBtn");
      const primaryActionsRow = this.drawer.querySelector("#rytmAiPrimaryActionsRow");

      const matchesLoaded = Boolean(this.config && this.config.provider === meta.id);

      if (sel && sel.value !== meta.id) sel.value = meta.id;
      if (hintEl) {
        if (meta.id === "codex_cli" && !isPreviewMode() && this.config && this.config.codex_installed === false) {
          hintEl.textContent = tr("ai_codex_not_installed");
        } else {
          hintEl.textContent = tr(meta.hintKey);
        }
      }

      if (modelInput) {
        modelInput.placeholder = meta.defaultModel || tr("ai_model_placeholder");
        if (resetDefaults) {
          modelInput.value = matchesLoaded && this.config.model ? this.config.model : (meta.defaultModel || "");
        } else if (!modelInput.value) {
          modelInput.value = (matchesLoaded && this.config.model) ? this.config.model : (meta.defaultModel || "");
        }
      }

      if (baseUrlInput) {
        baseUrlInput.placeholder = meta.defaultBaseUrl || "http://127.0.0.1:8080/v1";
        if (resetDefaults) {
          baseUrlInput.value = matchesLoaded && this.config.base_url
            ? this.config.base_url
            : (meta.needsBaseUrl ? (meta.defaultBaseUrl || "") : "");
        } else if (!baseUrlInput.value && meta.needsBaseUrl) {
          baseUrlInput.value = (matchesLoaded && this.config.base_url) ? this.config.base_url : (meta.defaultBaseUrl || "");
        }
      }

      if (apiKeyInput) {
        const hasSavedKey = Boolean(matchesLoaded && (this.config?.has_credentials || this.config?.api_key_set));
        if (hasSavedKey) {
          apiKeyInput.placeholder = tr("ai_api_key_saved_placeholder");
        } else {
          apiKeyInput.placeholder = meta.id === "openrouter" ? "sk-or-v1-..." : "sk-...";
        }
      }

      // Place modelField and apiKeyField inside collapsible <details> for OpenRouter,
      // or directly inside the card before primaryActionsRow for other providers.
      if (meta.id === "openrouter") {
        if (manualDetails && manualBody && modelField && apiKeyField && primaryActionsRow) {
          manualDetails.classList.remove("hidden");
          if (modelField.parentElement !== manualBody) manualBody.appendChild(modelField);
          if (apiKeyField.parentElement !== manualBody) manualBody.appendChild(apiKeyField);
          if (saveAndTestBtn && saveAndTestBtn.parentElement !== manualBody) {
            manualBody.appendChild(saveAndTestBtn);
          }
        }
      } else {
        if (manualDetails && card && modelField && apiKeyField && primaryActionsRow) {
          manualDetails.classList.add("hidden");
          card.insertBefore(modelField, primaryActionsRow);
          card.insertBefore(apiKeyField, primaryActionsRow);
          if (saveAndTestBtn && saveAndTestBtn.parentElement !== primaryActionsRow) {
            primaryActionsRow.prepend(saveAndTestBtn);
          }
        }
      }

      const oauthClientIdField = this.drawer.querySelector("#rytmAiOAuthClientIdField");
      const oauthAdvancedDetails = this.drawer.querySelector("#rytmAiOAuthAdvanced");
      const isOpenAiOAuth = meta.id === "openai_oauth";
      const isOAuthProvider = meta.id === "codex_cli" || isOpenAiOAuth || meta.id === "openrouter";
      if (oauthClientIdField) oauthClientIdField.classList.toggle("hidden", !isOpenAiOAuth);
      if (oauthAdvancedDetails) oauthAdvancedDetails.classList.toggle("hidden", !isOpenAiOAuth);
      if (oauthBtn) {
        oauthBtn.textContent = meta.id === "codex_cli"
          ? tr("ai_btn_codex_login")
          : (isOpenAiOAuth ? tr("ai_btn_openai_oauth_login") : tr("ai_btn_openrouter_login"));
      }
      if (oauthWaitingText) {
        oauthWaitingText.textContent = meta.id === "codex_cli"
          ? tr("ai_codex_oauth_waiting")
          : (isOpenAiOAuth ? tr("ai_openai_oauth_waiting") : tr("ai_oauth_waiting"));
      }
      if (oauthRow) oauthRow.classList.toggle("hidden", !isOAuthProvider);
      if (waitingBanner) waitingBanner.classList.toggle("hidden", !(isOAuthProvider && this.oauthWaiting));

      if (baseUrlField) baseUrlField.classList.toggle("hidden", !meta.needsBaseUrl);
      if (baseUrlLabel) {
        baseUrlLabel.textContent = meta.id === "custom_openai_compatible"
          ? tr("ai_base_url_label")
          : tr("ai_base_url_optional_label");
      }
      if (detectOllamaBtn) detectOllamaBtn.classList.toggle("hidden", meta.id !== "ollama");
      if (ollamaGuide) ollamaGuide.classList.toggle("hidden", !(meta.id === "ollama" && this.ollamaGuideVisible));

      if (apiKeyField) apiKeyField.classList.toggle("hidden", meta.id === "ollama" || meta.id === "codex_cli" || isOpenAiOAuth);
      if (apiKeyLabel) {
        apiKeyLabel.textContent = meta.id === "custom_openai_compatible"
          ? tr("ai_api_key_optional_label")
          : tr("ai_api_key_label");
      }

      if (keyGuideLink) {
        if (meta.id === "openrouter") {
          keyGuideLink.classList.remove("hidden");
          keyGuideLink.href = "https://openrouter.ai/keys";
          keyGuideLink.textContent = tr("ai_openrouter_key_link");
        } else if (meta.id === "openai_api") {
          keyGuideLink.classList.remove("hidden");
          keyGuideLink.href = "https://platform.openai.com/api-keys";
          keyGuideLink.textContent = tr("ai_openai_key_link");
        } else {
          keyGuideLink.classList.add("hidden");
        }
      }

      this.updateModelDatalist(meta);
      this.syncCodexModelPicks(meta);
    }

    getMcpSnippetText() {
      if (this.activeMcpTab === "vscode") return MCP_VSCODE_JSON;
      if (this.activeMcpTab === "codex") return MCP_CODEX_CLI;
      return MCP_CLAUDE_CURSOR_JSON;
    }

    renderMcpSnippet() {
      if (!this.drawer) return;
      const codeEl = this.drawer.querySelector("#rytmAiMcpCode");
      if (codeEl) codeEl.textContent = this.getMcpSnippetText();
      this.drawer.querySelectorAll("[data-mcp-tab]").forEach((btn) => {
        const active = btn.dataset.mcpTab === this.activeMcpTab;
        btn.style.borderColor = active ? "var(--accent-luminous, #e5a94c)" : "";
        btn.style.color = active ? "var(--text-primary, #f0f2f5)" : "";
      });
    }

    updateStatusBadge(state, label) {
      if (!this.drawer) return;
      const badge = this.drawer.querySelector("#rytmAiStatusBadge");
      const text = this.drawer.querySelector("#rytmAiStatusText");
      if (badge) badge.setAttribute("data-state", state || "idle");
      if (text) text.textContent = label || tr("ai_status_setup_needed");
      this.renderGallery();
    }

    refreshStatusBadgeFromState() {
      if (this.oauthWaiting) {
        this.updateStatusBadge("warning", tr("ai_status_waiting_oauth"));
        return;
      }
      if (isPreviewMode()) {
        const p = this.previewConfig;
        const providerLabel = formatProviderName(p.provider);
        this.updateStatusBadge(
          p.has_credentials || p.connected ? "connected" : "warning",
          p.has_credentials || p.connected
            ? tr("ai_status_preview_connected", { provider: providerLabel })
            : tr("ai_status_preview")
        );
        return;
      }
      if (!this.configLoaded) {
        this.updateStatusBadge("idle", tr("ai_status_checking"));
        return;
      }
      if (!this.config) {
        this.updateStatusBadge("warning", tr("ai_status_offline"));
        return;
      }
      const cfg = this.config;
      const provider = cfg.provider || cfg.active_provider || "codex_cli";
      const providerLabel = formatProviderName(provider);
      const model = cfg.model || "";
      if (this.isProviderConnected()) {
        this.updateStatusBadge(
          "connected",
          model
            ? tr("ai_status_ready_model", { provider: providerLabel, model })
            : tr("ai_status_ready", { provider: providerLabel })
        );
      } else {
        this.updateStatusBadge("warning", tr("ai_status_setup_needed"));
      }
    }

    showProviderFeedback(level, message) {
      this.lastFeedback = message ? { level, message } : null;
      if (!this.drawer) return;
      const el = this.drawer.querySelector("#rytmAiProviderFeedback");
      if (!el) return;
      if (!message) {
        el.className = "rytm-ai-feedback hidden";
        el.textContent = "";
        return;
      }
      el.className = `rytm-ai-feedback ${level === "ok" ? "ok" : level === "error" ? "error" : ""}`;
      el.textContent = message;
    }

    applyConfig(cfg, { preview = false } = {}) {
      this.config = cfg || {};
      this.configLoaded = true;

      if (preview) {
        const p = this.previewConfig;
        const safeId = LEGACY_PROVIDERS.has(p.provider) ? "codex_cli" : (p.provider || "codex_cli");
        this.legacyProvider = LEGACY_PROVIDERS.has(p.provider) ? p.provider : null;
        this.selectedProvider = safeId;
        const meta = this.getProviderMeta(safeId);
        if (this.drawer) {
          const modelInput = this.drawer.querySelector("#rytmAiModelInput");
          const baseUrlInput = this.drawer.querySelector("#rytmAiBaseUrlInput");
          if (modelInput) modelInput.value = p.model || meta.defaultModel || "";
          if (baseUrlInput) baseUrlInput.value = p.base_url || "";
        }
        this.syncProviderFormFromSelection();
        this.renderLegacyBanner();
        this.refreshStatusBadgeFromState();
        this.renderMessages();
        return;
      }

      const rawProvider = cfg.provider || cfg.active_provider || "codex_cli";
      if (LEGACY_PROVIDERS.has(rawProvider)) {
        this.legacyProvider = rawProvider;
        this.selectedProvider = "codex_cli";
      } else {
        this.legacyProvider = null;
        this.selectedProvider = PROVIDERS.some((p) => p.id === rawProvider) ? rawProvider : "codex_cli";
      }

      const meta = this.getProviderMeta(this.selectedProvider);
      const model = cfg.model || meta.defaultModel || "";
      const baseUrl = cfg.base_url || (meta.needsBaseUrl ? meta.defaultBaseUrl : "");

      if (this.drawer) {
        const modelInput = this.drawer.querySelector("#rytmAiModelInput");
        const baseUrlInput = this.drawer.querySelector("#rytmAiBaseUrlInput");
        const clientIdInput = this.drawer.querySelector("#rytmAiOAuthClientIdInput");
        const authUrlInput = this.drawer.querySelector("#rytmAiOAuthAuthorizeInput");
        const tokenUrlInput = this.drawer.querySelector("#rytmAiOAuthTokenInput");
        const scopesInput = this.drawer.querySelector("#rytmAiOAuthScopesInput");
        if (modelInput && !LEGACY_PROVIDERS.has(rawProvider)) {
          modelInput.value = model;
        }
        if (baseUrlInput && !LEGACY_PROVIDERS.has(rawProvider)) {
          baseUrlInput.value = baseUrl;
        }
        if (clientIdInput && cfg.oauth_client_id !== undefined) {
          clientIdInput.value = cfg.oauth_client_id || "";
        }
        if (authUrlInput && cfg.oauth_authorize_url !== undefined) {
          authUrlInput.value = cfg.oauth_authorize_url || "";
        }
        if (tokenUrlInput && cfg.oauth_token_url !== undefined) {
          tokenUrlInput.value = cfg.oauth_token_url || "";
        }
        if (scopesInput && cfg.oauth_scopes !== undefined) {
          scopesInput.value = cfg.oauth_scopes || "";
        }
      }

      this.syncProviderFormFromSelection();
      this.renderLegacyBanner();
      this.refreshStatusBadgeFromState();
      this.renderMessages();
    }

    async refreshConfig({ silent = false } = {}) {
      if (isPreviewMode()) {
        this.applyConfig(this.previewConfig, { preview: true });
        return this.previewConfig;
      }
      try {
        const res = await apiCall("GET", "/api/ai/config");
        if (isPreviewMode() || (!res || Object.keys(res).length === 0)) {
          this.applyConfig(this.previewConfig, { preview: true });
          return this.previewConfig;
        }
        this.applyConfig(res, { preview: false });
        if (!silent) this.showProviderFeedback("ok", tr("ai_config_synced"));
        return res;
      } catch (err) {
        this.config = null;
        this.configLoaded = true;
        this.refreshStatusBadgeFromState();
        if (!silent) {
          this.showProviderFeedback("error", err && err.message ? err.message : tr("ai_status_offline"));
        }
        this.renderMessages();
        return null;
      }
    }

    readProviderFormPayload() {
      const provider = this.drawer?.querySelector("#rytmAiProviderSelect")?.value || this.selectedProvider;
      const meta = this.getProviderMeta(provider);
      const rawModel = (this.drawer?.querySelector("#rytmAiModelInput")?.value || "").trim();
      const rawBaseUrl = (this.drawer?.querySelector("#rytmAiBaseUrlInput")?.value || "").trim();
      const apiKey = (this.drawer?.querySelector("#rytmAiApiKeyInput")?.value || "").trim();
      const oauthClientId = (this.drawer?.querySelector("#rytmAiOAuthClientIdInput")?.value || "").trim();
      const oauthAuthorizeUrl = (this.drawer?.querySelector("#rytmAiOAuthAuthorizeInput")?.value || "").trim();
      const oauthTokenUrl = (this.drawer?.querySelector("#rytmAiOAuthTokenInput")?.value || "").trim();
      const oauthScopes = (this.drawer?.querySelector("#rytmAiOAuthScopesInput")?.value || "").trim();
      const model = rawModel || meta.defaultModel || "";
      const baseUrl = rawBaseUrl || (meta.needsBaseUrl ? (meta.defaultBaseUrl || "") : "");
      return {
        provider,
        model,
        base_url: baseUrl || null,
        api_key: apiKey || null,
        oauth_client_id: oauthClientId || null,
        oauth_authorize_url: oauthAuthorizeUrl || null,
        oauth_token_url: oauthTokenUrl || null,
        oauth_scopes: oauthScopes || null
      };
    }

    buildConfigPayload(formPayload) {
      const body = {
        provider: formPayload.provider,
        model: formPayload.model,
        base_url: formPayload.base_url
      };
      if (formPayload.provider === "openai_oauth") {
        body.oauth_client_id = formPayload.oauth_client_id;
        body.oauth_authorize_url = formPayload.oauth_authorize_url;
        body.oauth_token_url = formPayload.oauth_token_url;
        body.oauth_scopes = formPayload.oauth_scopes;
      }
      return body;
    }

    stopOAuthPolling() {
      if (this.oauthPollTimer) {
        clearInterval(this.oauthPollTimer);
        this.oauthPollTimer = null;
      }
      if (this.oauthWaiting) {
        this.oauthWaiting = false;
        this.syncProviderFormFromSelection();
        this.refreshStatusBadgeFromState();
      }
    }

    startOAuthPolling() {
      this.stopOAuthPolling();
      this.oauthWaiting = true;
      this.syncProviderFormFromSelection();
      this.refreshStatusBadgeFromState();

      let ticks = 0;
      const maxTicks = 30;
      this.oauthPollTimer = setInterval(async () => {
        ticks += 1;
        if (ticks > maxTicks) {
          this.stopOAuthPolling();
          this.showProviderFeedback("error", tr("ai_oauth_timeout"));
          return;
        }
        try {
          const res = await apiCall("GET", "/api/ai/config");
          const connected = Boolean(
            res && (res.connected || res.authenticated || res.has_credentials || res.oauth_connected)
          );
          if (connected) {
            const activeProvider = res?.provider || this.selectedProvider;
            this.stopOAuthPolling();
            this.applyConfig(res, { preview: false });
            this.showProviderFeedback(
              "ok",
              tr(
                activeProvider === "codex_cli"
                  ? "ai_codex_oauth_connected"
                  : (activeProvider === "openai_oauth" ? "ai_openai_oauth_connected" : "ai_oauth_connected")
              )
            );
          }
        } catch (_) {}
      }, 2000);
    }

    async startOAuth(providerOverride) {
      const payload = this.readProviderFormPayload();
      const requested = providerOverride || payload.provider || this.selectedProvider || "codex_cli";
      const targetProvider = (requested === "openrouter" || requested === "openai_oauth" || requested === "codex_cli")
        ? requested
        : "codex_cli";
      const meta = this.getProviderMeta(targetProvider);
      this.selectedProvider = targetProvider;
      this.legacyProvider = null;

      if (targetProvider === "openai_oauth" && !isPreviewMode() && !payload.oauth_client_id) {
        this.syncProviderFormFromSelection();
        this.showProviderFeedback("error", tr("ai_err_need_oauth_client_id"));
        this.drawer?.querySelector("#rytmAiOAuthClientIdInput")?.focus();
        return;
      }

      if (isPreviewMode()) {
        this.previewConfig = {
          ...this.previewConfig,
          provider: targetProvider,
          model: (payload.provider === targetProvider && payload.model) || meta.defaultModel,
          base_url: meta.defaultBaseUrl || "",
          oauth_client_id: targetProvider === "openai_oauth" ? (payload.oauth_client_id || "app_preview") : undefined,
          has_credentials: true,
          connected: true
        };
        this.applyConfig(this.previewConfig, { preview: true });
        this.showProviderFeedback(
          "ok",
          tr(
            targetProvider === "codex_cli"
              ? "ai_preview_codex_oauth"
              : (targetProvider === "openai_oauth" ? "ai_openai_oauth_connected" : "ai_preview_oauth")
          )
        );
        return;
      }

      this.showProviderFeedback(
        "",
        tr(
          targetProvider === "codex_cli"
            ? "ai_codex_oauth_waiting"
            : (targetProvider === "openai_oauth" ? "ai_openai_oauth_waiting" : "ai_oauth_waiting")
        )
      );
      try {
        const startBody = {
          provider: targetProvider,
          model: (payload.provider === targetProvider && payload.model) ? payload.model : undefined
        };
        if (targetProvider === "openai_oauth") {
          startBody.oauth_client_id = payload.oauth_client_id;
          if (payload.oauth_authorize_url) startBody.oauth_authorize_url = payload.oauth_authorize_url;
          if (payload.oauth_token_url) startBody.oauth_token_url = payload.oauth_token_url;
          if (payload.oauth_scopes) startBody.oauth_scopes = payload.oauth_scopes;
        }
        const res = await apiCall("POST", "/api/ai/oauth/start", startBody);
        if (res && (res.already_logged_in || (res.connected && targetProvider === "codex_cli"))) {
          this.stopOAuthPolling();
          await this.refreshConfig({ silent: true });
          this.showProviderFeedback(
            "ok",
            tr(targetProvider === "openai_oauth" ? "ai_openai_oauth_connected" : "ai_codex_oauth_connected")
          );
          return;
        }
        const authUrl = res && (res.auth_url || res.url);
        if (authUrl) {
          try { window.open(authUrl, "_blank", "noopener"); } catch (_) {}
        }
        this.startOAuthPolling();
      } catch (err) {
        this.stopOAuthPolling();
        this.showProviderFeedback("error", tr("ai_oauth_failed", { msg: err?.message || "OAuth error" }));
      }
    }

    async detectOllamaModels() {
      const payload = this.readProviderFormPayload();
      const baseUrl = payload.base_url || this.getProviderMeta("ollama").defaultBaseUrl;
      this.showProviderFeedback("", tr("ai_detecting_ollama"));
      this.ollamaGuideVisible = false;
      this.syncProviderFormFromSelection();

      try {
        const res = RYTM.api && typeof RYTM.api.listOllamaModels === "function"
          ? await RYTM.api.listOllamaModels(baseUrl)
          : await apiCall("GET", `/api/ai/ollama/models${baseUrl ? `?base_url=${encodeURIComponent(baseUrl)}` : ""}`);
        if (res && res.reachable === false) {
          this.ollamaModels = [];
          this.ollamaGuideVisible = true;
          this.syncProviderFormFromSelection();
          this.showProviderFeedback("error", tr("ai_ollama_unreachable", { url: res.base_url || baseUrl }));
          return;
        }
        const models = normalizeModelList(res);
        this.ollamaModels = models;

        if (!models.length) {
          this.ollamaGuideVisible = true;
          this.syncProviderFormFromSelection();
          this.showProviderFeedback("error", tr("ai_ollama_none"));
          return;
        }

        const modelInput = this.drawer?.querySelector("#rytmAiModelInput");
        if (modelInput && (!modelInput.value || !models.includes(modelInput.value))) {
          modelInput.value = models[0];
        }
        this.ollamaGuideVisible = false;
        this.syncProviderFormFromSelection();
        this.showProviderFeedback("ok", tr("ai_ollama_found", { count: models.length, models: models.slice(0, 4).join(", ") }));
      } catch (_) {
        this.ollamaModels = [];
        this.ollamaGuideVisible = true;
        this.syncProviderFormFromSelection();
        this.showProviderFeedback("error", tr("ai_ollama_unreachable", { url: baseUrl }));
      }
    }

    async saveAndTest() {
      const payload = this.readProviderFormPayload();
      const meta = this.getProviderMeta(payload.provider);

      if (payload.provider === "custom_openai_compatible" && !payload.base_url) {
        this.showProviderFeedback("error", tr("ai_err_need_base_url"));
        return;
      }

      const matchesLoaded = Boolean(this.config && this.config.provider === payload.provider);
      const hasSaved = Boolean(matchesLoaded && (this.config?.has_credentials || this.config?.api_key_set));
      if (meta.needsKey && !payload.api_key && !hasSaved) {
        this.showProviderFeedback("error", tr("ai_err_need_api_key"));
        return;
      }

      if (isPreviewMode()) {
        this.legacyProvider = null;
        this.previewConfig = {
          ...this.previewConfig,
          provider: payload.provider,
          model: payload.model || meta.defaultModel || "",
          base_url: payload.base_url || "",
          has_credentials: true,
          connected: true
        };
        const keyInput = this.drawer?.querySelector("#rytmAiApiKeyInput");
        if (keyInput) keyInput.value = "";
        this.applyConfig(this.previewConfig, { preview: true });
        this.showProviderFeedback("ok", tr("ai_preview_saved"));
        return;
      }

      this.showProviderFeedback("", tr("ai_testing_connection"));
      try {
        const configBody = this.buildConfigPayload(payload);
        await apiCall("PUT", "/api/ai/config", configBody);
        if (payload.api_key || !meta.needsKey) {
          const credBody = { ...configBody };
          if (payload.api_key) credBody.api_key = payload.api_key;
          await apiCall("POST", "/api/ai/credentials", credBody);
        }
        const keyInput = this.drawer?.querySelector("#rytmAiApiKeyInput");
        if (keyInput) keyInput.value = "";
        this.legacyProvider = null;
        await this.refreshConfig({ silent: true });
        await this.testConnection({ fromSave: true });
      } catch (err) {
        this.showProviderFeedback("error", tr("ai_test_failed", { msg: err?.message || "error" }));
      }
    }

    async testConnection({ fromSave = false } = {}) {
      if (isPreviewMode()) {
        this.showProviderFeedback("ok", fromSave ? tr("ai_preview_saved") : tr("ai_test_ok"));
        return;
      }
      if (!fromSave) {
        this.showProviderFeedback("", tr("ai_testing_connection"));
      }
      try {
        const res = RYTM.api && typeof RYTM.api.testAiConnection === "function"
          ? await RYTM.api.testAiConnection()
          : await apiCall("POST", "/api/ai/test");
        if (res && res.ok === false) {
          throw new Error(res.error || res.message || "test failed");
        }
        this.showProviderFeedback("ok", tr("ai_test_ok"));
        await this.refreshConfig({ silent: true });
      } catch (err) {
        this.showProviderFeedback("error", tr("ai_test_failed", { msg: err?.message || "unreachable" }));
      }
    }

    async clearCredentials() {
      this.stopOAuthPolling();
      if (isPreviewMode()) {
        this.legacyProvider = null;
        this.previewConfig = { ...this.previewConfig, has_credentials: false, connected: false };
        this.applyConfig(this.previewConfig, { preview: true });
        this.showProviderFeedback("ok", tr("ai_preview_cleared"));
        return;
      }
      try {
        await apiCall("DELETE", "/api/ai/credentials");
        const keyInput = this.drawer?.querySelector("#rytmAiApiKeyInput");
        if (keyInput) keyInput.value = "";
        this.legacyProvider = null;
        this.showProviderFeedback("ok", tr("ai_cleared_ok"));
        await this.refreshConfig({ silent: true });
      } catch (err) {
        this.showProviderFeedback("error", err && err.message ? err.message : tr("ai_request_failed"));
      }
    }

    handleOnboardingAction(action) {
      if (action === "codex_cli") {
        this.switchTab("providers");
        this.selectedProvider = "codex_cli";
        this.legacyProvider = null;
        this.syncProviderFormFromSelection({ resetDefaults: true });
        this.renderLegacyBanner();
        this.startOAuth("codex_cli");
        return;
      }
      if (action === "openai_oauth") {
        this.switchTab("providers");
        this.selectedProvider = "openai_oauth";
        this.legacyProvider = null;
        this.syncProviderFormFromSelection({ resetDefaults: true });
        this.renderLegacyBanner();
        requestAnimationFrame(() => {
          this.drawer?.querySelector("#rytmAiOAuthClientIdInput")?.focus();
        });
        return;
      }
      if (action === "openai_api") {
        this.switchTab("providers");
        this.selectedProvider = "openai_api";
        this.legacyProvider = null;
        this.syncProviderFormFromSelection({ resetDefaults: true });
        this.renderLegacyBanner();
        requestAnimationFrame(() => {
          this.drawer?.querySelector("#rytmAiApiKeyInput")?.focus();
        });
        return;
      }
      if (action === "ollama") {
        this.switchTab("providers");
        this.selectedProvider = "ollama";
        this.legacyProvider = null;
        this.syncProviderFormFromSelection({ resetDefaults: true });
        this.renderLegacyBanner();
        this.detectOllamaModels();
        return;
      }
      if (action === "custom_openai_compatible") {
        this.switchTab("providers");
        this.selectedProvider = "custom_openai_compatible";
        this.legacyProvider = null;
        this.syncProviderFormFromSelection({ resetDefaults: true });
        this.renderLegacyBanner();
        requestAnimationFrame(() => {
          this.drawer?.querySelector("#rytmAiBaseUrlInput")?.focus();
        });
        return;
      }
      if (action === "openrouter") {
        this.switchTab("providers");
        this.selectedProvider = "openrouter";
        this.legacyProvider = null;
        this.syncProviderFormFromSelection({ resetDefaults: true });
        this.renderLegacyBanner();
        this.startOAuth("openrouter");
        return;
      }
      if (action === "mcp") {
        this.switchTab("providers");
        requestAnimationFrame(() => {
          this.drawer?.querySelector("#rytmAiMcpCard")?.scrollIntoView({ behavior: "smooth", block: "start" });
        });
      }
    }

    isBusy() {
      return Boolean(this.sending || this.localBusy);
    }

    needsAiConnection() {
      return !isPreviewMode() && this.configLoaded && !this.isProviderConnected();
    }

    findSample(id) {
      for (const list of [this.sampleCache.get(uiLocale()), ...this.sampleCache.values()]) {
        const hit = list && list.find((sample) => sample.id === id);
        if (hit) return hit;
      }
      return null;
    }

    async ensureSamples({ force = false } = {}) {
      if (isPreviewMode()) {
        this.renderGallery();
        return;
      }
      const locale = uiLocale();
      if (force) this.sampleErrors.delete(locale);
      if (this.sampleCache.has(locale) || this.sampleInflight.has(locale) || this.sampleErrors.has(locale)) {
        this.renderGallery();
        return;
      }
      this.sampleInflight.add(locale);
      this.renderGallery();
      try {
        const raw = await apiCall("GET", `/api/ai/samples?locale=${encodeURIComponent(locale)}`);
        const items = normalizeSamples(raw);
        if (!items.length) throw new Error(tr("ai_gallery_none"));
        this.sampleCache.set(locale, items);
      } catch (err) {
        this.sampleErrors.set(locale, describeRequestError(err));
      } finally {
        this.sampleInflight.delete(locale);
        this.renderGallery();
        if (this.messages.some((m) => m.playbackOffers?.length)) this.renderMessages({ preserveScroll: true });
      }
    }

    galleryModel() {
      const busy = this.isBusy();
      if (isPreviewMode()) return { mode: "preview", busy };
      const locale = uiLocale();
      const items = this.sampleCache.get(locale);
      if (items) {
        return { mode: "ready", busy, needAi: this.needsAiConnection(), view: buildGalleryView(items, this.gallery) };
      }
      if (this.sampleErrors.has(locale)) return { mode: "error", busy, error: this.sampleErrors.get(locale) };
      return { mode: "loading", busy };
    }

    renderGallery({ resetScroll = false } = {}) {
      if (!this.drawer) return;
      const list = this.drawer.querySelector("#rytmAiGalleryList");
      const chips = this.drawer.querySelector("#rytmAiGalleryGroups");
      const notice = this.drawer.querySelector("#rytmAiGalleryNotice");
      const status = this.drawer.querySelector("#rytmAiGalleryStatus");
      if (!list || !chips || !notice || !status) return;
      const parts = galleryParts(this.galleryModel());
      if (resetScroll) this.galleryScroll = 0;
      const focused = document.activeElement;
      const focusedGroup = focused && chips.contains(focused) ? focused.dataset.aiGalleryGroup : undefined;
      chips.innerHTML = parts.chips;
      notice.innerHTML = parts.notice;
      status.textContent = parts.status;
      list.innerHTML = parts.list;
      if (this.activeTab === "samples") list.scrollTop = this.galleryScroll;
      if (focusedGroup !== undefined) {
        const same = Array.from(chips.querySelectorAll("[data-ai-gallery-group]")).find(
          (el) => el.dataset.aiGalleryGroup === focusedGroup
        );
        if (same) same.focus();
      }
    }

    setGalleryQuery(value) {
      this.gallery.query = String(value ?? "");
      this.renderGallery({ resetScroll: true });
    }

    setGalleryGroup(group) {
      this.gallery.group = group || "all";
      this.renderGallery({ resetScroll: true });
    }

    onGalleryClick(e) {
      const target = e && e.target;
      const hit = (selector) => (target && typeof target.closest === "function" ? target.closest(selector) : null);
      const edit = hit("[data-ai-edit-sample]");
      if (edit) {
        if (e.isTrusted === false || edit.disabled || this.isBusy()) return;
        const sample = this.findSample(edit.dataset.aiEditSample);
        const input = this.drawer.querySelector("#rytmAiPromptInput");
        if (!input || !sample?.prompt) return;
        this.switchTab("chat");
        if (!input.value.trim()) {
          this.quoteAnswer("");
          input.value = sample.prompt;
        }
        input.focus();
        return;
      }
      const sampleBtn = hit("[data-ai-sample]");
      if (sampleBtn) {
        if (e.isTrusted !== false && !sampleBtn.disabled) this.runSample(sampleBtn.dataset.aiSample);
        return;
      }
      const chip = hit("[data-ai-gallery-group]");
      if (chip) {
        this.setGalleryGroup(chip.dataset.aiGalleryGroup);
        return;
      }
      if (hit("[data-ai-gallery-retry]")) {
        this.ensureSamples({ force: true });
        return;
      }
      if (hit("[data-ai-gallery-setup]")) this.switchTab("providers");
    }

    onFeedClick(e) {
      const target = e && e.target;
      const hit = (selector) => (target && typeof target.closest === "function" ? target.closest(selector) : null);
      const quote = hit("[data-ai-quote]");
      if (quote) {
        if (e.isTrusted === false) return;
        const source = this.messages.find((m) => m.id === quote.dataset.aiQuote && m.role === "assistant");
        if (source?.text && !source.error && !source.pending && source.via !== "local") {
          this.quoteAnswer(source.text);
          this.drawer.querySelector("#rytmAiPromptInput")?.focus();
        }
        return;
      }
      const choice = hit("[data-ai-playback]");
      if (choice) {
        if (e.isTrusted !== false && !choice.disabled) this.decidePlayback(choice.dataset.aiPlayback, choice.dataset.decision);
        return;
      }
      const op = hit("[data-ai-eq-op]");
      if (op) {
        if (e.isTrusted !== false) this.operateEq(op.dataset.eqId, op.dataset.aiEqOp);
        return;
      }
      const again = hit("[data-ai-eq-again]");
      if (again) {
        if (e.isTrusted !== false) this.rerunEq(again.dataset.aiEqAgain);
        return;
      }
      const pick = hit("[data-ai-media]");
      if (pick) {
        if (e.isTrusted !== false && !pick.disabled) this.playMedia(pick.dataset.aiMedia, pick.dataset.mediaAxis, pick.dataset.mediaId);
        return;
      }
      const fold = hit("[data-ai-media-more]");
      if (fold) {
        if (e.isTrusted !== false) this.toggleMedia(fold.dataset.aiMediaMore);
        return;
      }
      const watch = hit("[data-ai-media-open]");
      if (watch) {
        if (e.isTrusted !== false) this.openMediaPlayer(watch.dataset.aiMediaOpen);
        return;
      }
      if (hit("[data-ai-open-samples]")) this.switchTab("samples");
    }

    syncCodexModelPicks(meta = this.getProviderMeta(this.selectedProvider)) {
      const picks = this.drawer?.querySelector("#rytmAiCodexModelPicks");
      if (!picks) return;
      picks.classList.toggle("hidden", meta.id !== "codex_cli");
      const current = (this.drawer.querySelector("#rytmAiModelInput")?.value || "").trim();
      picks.querySelectorAll("[data-codex-model]").forEach((btn) => {
        const active = btn.dataset.codexModel === current;
        btn.classList.toggle("active", active);
        btn.setAttribute("aria-pressed", active ? "true" : "false");
      });
    }

    // Fills the field only. Nothing is saved until the user presses Save & Test.
    onCodexPick(e) {
      const target = e && e.target;
      const btn = target && typeof target.closest === "function" ? target.closest("[data-codex-model]") : null;
      if (!btn || e.isTrusted === false) return;
      const input = this.drawer?.querySelector("#rytmAiModelInput");
      if (!input) return;
      input.value = btn.dataset.codexModel || "";
      this.syncCodexModelPicks();
    }

    runSample(id) {
      const sample = this.findSample(id);
      if (!sample) return null;
      return sample.prompt ? this.sendPrompt(sample.prompt, { sample }) : this.runLocalAction(sample);
    }

    async requestLocalAction(action) {
      const controller = typeof AbortController !== "undefined" ? new AbortController() : null;
      const timer = controller ? setTimeout(() => controller.abort(), LOCAL_ACTION_TIMEOUT_MS) : null;
      try {
        return await apiCall(
          "POST",
          "/api/ai/action",
          { action, locale: uiLocale(), publish: false },
          controller ? { signal: controller.signal } : {}
        );
      } finally {
        if (timer) clearTimeout(timer);
      }
    }

    async runLocalAction(sample) {
      if (!sample || !sample.id || this.isBusy()) return null;
      this.open();
      this.switchTab("chat");
      this.localBusy = true;
      this.renderGallery();

      this.messages.push({
        id: createMessageId("u"),
        role: "user",
        text: sample.title,
        steps: [],
        sample: { id: sample.id, ai: false }
      });
      const msg = {
        id: createMessageId("a"),
        via: "local",
        localAction: { id: sample.id, title: sample.title },
        role: "assistant",
        text: "",
        steps: [],
        traceOpen: false,
        pending: true,
        error: null
      };
      this.messages.push(msg);
      this.renderMessages({ forceScrollBottom: true });

      try {
        if (isPreviewMode()) {
          msg.text = tr("ai_preview_reply");
        } else {
          this.applyActionReply(msg, await this.requestLocalAction(sample.id));
        }
      } catch (err) {
        msg.error = describeRequestError(err);
      } finally {
        msg.pending = false;
        this.localBusy = false;
        this.renderGallery();
        this.renderMessages({ preserveScroll: true });
      }
      return msg;
    }

    applyActionReply(msg, res) {
      const reply = res && typeof res === "object" ? res : {};
      const text = typeof reply.reply === "string" ? reply.reply.trim() : "";
      const proposal = reply.proposal && reply.proposal.proposal_id ? toProposalCard(reply.proposal) : null;
      if (proposal) {
        const pid = String(proposal.proposal_id);
        const known = this.messages.some(
          (m) => Array.isArray(m.proposals) && m.proposals.some((p) => String(p.proposal_id) === pid)
        );
        if (!known) msg.proposals = [proposal];
      }
      const eq = makeEqCard(reply.eq, { action: reply.action, summary: text });
      if (eq && !this.findEqCard(eq.id)) msg.eqOffers = [eq];
      const holdsReply = Array.isArray(msg.eqOffers) && msg.eqOffers.length > 0;
      msg.text = holdsReply ? "" : text || (msg.proposals && msg.proposals.length ? "" : tr("ai_completed"));
    }

    findEqCard(id) {
      for (const msg of this.messages) {
        const hit = Array.isArray(msg.eqOffers) && msg.eqOffers.find((card) => card.id === id);
        if (hit) return hit;
      }
      return null;
    }

    onPlaybackState(status) {
      const state = status?.state ?? status;
      const next = state === "playing" || state === "paused" ? state : "stopped";
      if (next === this.eqPlayback) return;
      this.eqPlayback = next;
      if (this.messages.some(m => m.eqOffers?.some(c => c.native && (c.phase === "offered" || c.phase === "previewing")))) {
        this.renderMessages({ preserveScroll: true });
      }
    }

    async operateEq(id, operation) {
      const card = this.findEqCard(id);
      if (!card || card.busy || !EQ_OPERATIONS.has(operation)) return;
      if (!eqAvailable(card, operation, this.eqPlayback)) return;
      card.busy = operation;
      card.error = null;
      this.renderMessages({ preserveScroll: true });
      try {
        const res = await apiCall("POST", "/api/ai/eq", { id: card.id, operation });
        const status = res && typeof res.status === "string" ? res.status : "";
        if (res?.id !== card.id || !EQ_STATUSES.has(status)) throw new Error(tr("ai_eq_unexpected"));
        applyEqStatus(card, status);
      } catch (err) {
        // A rejected restore or undo means the server holds nothing to restore or undo. The card follows that
        // instead of keeping a button that cannot work, for example after a missed eq_status event.
        const rejected = err && typeof err.status === "number" && err.status >= 400 && err.status < 500;
        if (rejected && operation === "restore") applyEqStatus(card, "restored");
        else if (rejected && operation === "undo") applyEqStatus(card, "expired");
        else card.error = describeRequestError(err);
      } finally {
        card.busy = null;
        this.renderMessages({ preserveScroll: true });
      }
    }

    rerunEq(id) {
      const card = this.findEqCard(id);
      if (!card || !card.action) return null;
      const sample = this.findSample(card.action);
      return this.runLocalAction({ id: card.action, title: sample ? sample.title : card.title });
    }

    syncEqStatus(id, status) {
      const card = this.findEqCard(id);
      if (card && applyEqStatus(card, status)) this.renderMessages({ preserveScroll: true });
    }

    messageForRun(runId) {
      const known = runId && this.messages.find((m) => m.role === "assistant" && m.runId === runId);
      if (known) return known;
      const msg = { id: createMessageId("a"), runId, role: "assistant", text: "", steps: [], traceOpen: false, pending: Boolean(runId), error: null };
      this.messages.push(msg);
      if (runId) this.activeRun = msg;
      return msg;
    }

    playbackSample(action) {
      const sample = this.findSample(action);
      return sample && sample.group === "playback" && !sample.prompt ? sample : null;
    }

    playbackOfferHtml(offer) {
      const item = this.playbackSample(offer.action);
      if (!item) return "";
      const status = offer.status || "offer";
      const retry = status === "rejected";
      const hint = tr(`ai_playback_${status}`);
      const detail = offer.detail ? `<div>${escapeHtml(offer.detail)}</div>` : "";
      const buttons = status !== "offer" && !retry ? "" : `<div class="rytm-ai-proposal-actions">
        <button type="button" class="btn btn-sm btn-accent" data-ai-playback="${escapeAttr(offer.id)}" data-decision="${retry ? "retry" : "apply"}" ${this.isBusy() ? "disabled" : ""}>${escapeHtml(tr(retry ? "ai_playback_retry" : "ai_playback_apply"))}</button>
        <button type="button" class="btn btn-sm" data-ai-playback="${escapeAttr(offer.id)}" data-decision="dismiss">${escapeHtml(tr("ai_playback_dismiss"))}</button>
      </div>`;
      return `<div class="rytm-ai-proposal-card">
        <div class="rytm-ai-proposal-head"><span class="rytm-ai-proposal-title">${escapeHtml(item.title)}</span></div>
        <div class="rytm-ai-proposal-rationale" role="status">${escapeHtml(hint)}${detail}</div>${buttons}
      </div>`;
    }

    findPlaybackOffer(id) {
      for (const msg of this.messages) {
        const offer = msg.playbackOffers?.find((item) => item.id === id);
        if (offer) return offer;
      }
      return null;
    }

    async decidePlayback(id, decision) {
      const offer = this.findPlaybackOffer(id);
      if (!offer || (offer.status && offer.status !== "rejected")) return;
      if (decision === "dismiss") {
        offer.status = "dismissed";
        offer.detail = "";
        this.renderMessages({ preserveScroll: true });
        return;
      }
      if (decision !== (offer.status === "rejected" ? "retry" : "apply") || this.isBusy()) return;
      const item = this.playbackSample(offer.action);
      if (!item) return;
      if (isPreviewMode()) {
        offer.status = "preview";
        this.renderMessages({ preserveScroll: true });
        return;
      }
      offer.status = "applying";
      offer.detail = "";
      this.localBusy = true;
      this.renderGallery();
      this.renderMessages({ preserveScroll: true });
      try {
        const result = await this.requestLocalAction(item.id);
        if (result?.action === item.id && typeof result.reply === "string" && result.reply.trim()) {
          offer.status = "applied";
          offer.detail = result.reply.trim();
        } else {
          offer.status = "unconfirmed";
        }
      } catch (error) {
        offer.status = error?.status === 400 ? "rejected" : "unconfirmed";
        offer.detail = describeRequestError(error);
      } finally {
        this.localBusy = false;
        this.renderGallery();
        this.renderMessages({ preserveScroll: true });
      }
    }

    attachEqOffer(step, stepRunId) {
      const card = makeEqCard(step.eq, { action: step.action, summary: step.summary });
      if (!card || this.findEqCard(card.id)) return;
      const target = this.messageForRun(stepRunId);
      target.eqOffers = Array.isArray(target.eqOffers) ? target.eqOffers : [];
      target.eqOffers.push(card);
      this.renderMessages({ preserveScroll: true });
    }

    // The same list reaches the page on the socket and in the HTTP result. The first one a message receives is the one it keeps.
    attachMedia(msg, detail) {
      if (!msg || msg.role !== "assistant" || msg.media || msg.error || msg.cancelled || msg.via === "local") return false;
      const items = normalizeMedia(detail && typeof detail === "object" ? detail.media : null);
      if (!items.length) return false;
      msg.media = { items, open: false, status: null };
      return true;
    }

    mediaReady(msg) {
      return Boolean(
        msg && msg.media && msg.text && !msg.pending && !msg.error && !msg.cancelled && msg.via !== "local" &&
        typeof RYTM.playMediaById === "function"
      );
    }

    visibleMedia(msg) {
      if (!this.mediaReady(msg)) return [];
      const video = youtubeAvailable();
      return msg.media.items.filter((item) => item.axis === "music" || video);
    }

    findMediaMessage(id) {
      return this.messages.find((m) => m.id === id && m.role === "assistant") || null;
    }

    mediaHtml(msg) {
      if (!this.mediaReady(msg)) return "";
      const media = msg.media;
      const items = this.visibleMedia(msg);
      const status = mediaStatusHtml(msg.id, media);
      if (!items.length) {
        return media.status && media.status.kind === "error" ? `<div class="rytm-ai-media-foot">${status}</div>` : "";
      }
      const folded = items.length > MEDIA_PREVIEW && !media.open;
      const listId = `rytmAiMedia_${String(msg.id).replace(/[^A-Za-z0-9_-]/g, "_")}`;
      const more = items.length > MEDIA_PREVIEW
        ? `<button type="button" class="btn btn-sm btn-ghost rytm-ai-media-more" data-ai-media-more="${escapeAttr(msg.id)}" aria-expanded="${folded ? "false" : "true"}" aria-controls="${listId}">${escapeHtml(folded ? tr("ai_media_more", { count: items.length - MEDIA_PREVIEW }) : tr("ai_media_less"))}</button>`
        : "";
      const rows = (folded ? items.slice(0, MEDIA_PREVIEW) : items)
        .map((item) => mediaItemHtml(msg.id, item, media.status, Boolean(this.mediaBusy)))
        .join("");
      return `
        <div class="rytm-ai-media" role="group" aria-label="${escapeAttr(tr("ai_media_title"))}">
          <div class="rytm-ai-media-head">
            <span class="rytm-ai-media-title">${escapeHtml(tr("ai_media_title"))}</span>
            <span class="rytm-ai-media-hint">${escapeHtml(tr("ai_media_hint"))}</span>
          </div>
          <ul class="rytm-ai-media-list" id="${listId}">${rows}</ul>
          ${more || status ? `<div class="rytm-ai-media-foot">${more}${status}</div>` : ""}
        </div>
      `;
    }

    restoreMediaFocus(key) {
      const active = document.activeElement;
      const feed = this.drawer && this.drawer.querySelector("#rytmAiFeed");
      if (!key || !feed || (active && active !== document.body)) return;
      const targets = [...feed.querySelectorAll("[data-ai-media]"), ...feed.querySelectorAll("[data-ai-media-more]")];
      const hit = targets.find((el) => mediaFocusKey(el) === key && !el.disabled);
      if (hit) hit.focus();
    }

    // One click starts one item on its own axis. The stored list decides what may play, never the attributes on the clicked element.
    async playMedia(msgId, axis, id) {
      if (this.mediaBusy) return false;
      const msg = this.findMediaMessage(msgId);
      const item = this.mediaReady(msg) ? msg.media.items.find((it) => it.axis === axis && it.id === id) : null;
      if (!item) return false;
      const media = msg.media;
      const focusKey = mediaFocusKey(document.activeElement);
      const mark = (kind, reason) => {
        media.status = { kind, key: item.key, axis: item.axis, reason };
        this.renderMessages({ preserveScroll: true });
      };
      if (item.axis === "youtube" && !youtubeAvailable()) {
        mark("error", "youtube");
        return false;
      }
      for (const other of this.messages) {
        if (other.media && other !== msg) other.media.status = null;
      }
      this.mediaBusy = true;
      mark("busy");
      let started = false;
      try {
        started = (await RYTM.playMediaById(item.id, item.axis)) === true;
      } catch (_) {
        started = false;
      } finally {
        this.mediaBusy = false;
      }
      mark(started ? "ok" : "error", "failed");
      this.restoreMediaFocus(focusKey);
      return started;
    }

    toggleMedia(msgId) {
      const msg = this.findMediaMessage(msgId);
      if (!msg || this.visibleMedia(msg).length <= MEDIA_PREVIEW) return;
      const focusKey = mediaFocusKey(document.activeElement);
      msg.media.open = !msg.media.open;
      this.renderMessages({ preserveScroll: true });
      this.restoreMediaFocus(focusKey);
    }

    openMediaPlayer(msgId) {
      const msg = this.findMediaMessage(msgId);
      const status = msg && msg.media && msg.media.status;
      if (!status || status.kind !== "ok") return;
      this.close();
      if (status.axis === "music" && typeof RYTM.openPlayer === "function") RYTM.openPlayer();
    }

    retryMessage(msgId) {
      const msg = this.messages.find((m) => m.id === msgId);
      if (msg && msg.localAction) return this.runLocalAction(msg.localAction);
      const text = this.resolveRetryPrompt(msgId);
      return text ? this.sendPrompt(text, { sample: msg?.sample, quote: msg?.quote }) : null;
    }

    quoteAnswer(text) {
      const excerpt = Array.from(text.trim());
      this.quotedAnswer = excerpt.slice(0, 1800).join("") + (excerpt.length > 1800 ? "…" : "");
      const quote = this.drawer?.querySelector("#rytmAiQuote");
      if (quote) {
        quote.hidden = !this.quotedAnswer;
        quote.textContent = this.quotedAnswer ? `${tr("ai_quote_remove")} · ${this.quotedAnswer}` : "";
      }
    }

    submitFromInput() {
      const input = this.drawer?.querySelector("#rytmAiPromptInput");
      if (!input) return;
      const text = input.value.trim();
      if (!text || this.isBusy()) return;
      input.value = "";
      const quote = this.quotedAnswer;
      this.quoteAnswer("");
      this.sendPrompt(text, { quote });
    }

    stepLabel(step) {
      const title = step.action && this.sampleCache.get(uiLocale())?.find((item) => item.id === step.action)?.title;
      if (title) return title;
      const key = TRACE_LABELS.get(step.tool);
      return key ? tr(key) : step.tool;
    }

    normalizeStep(raw) {
      if (!raw || typeof raw !== "object") return null;
      const kind = String(raw.kind || "").toLowerCase();
      if (kind === "final") return null;
      const tool = raw.tool || raw.name || raw.tool_name || raw.kind || raw.type || "step";
      let status = "running";
      if (raw.status || raw.state) {
        const rawStatus = String(raw.status || raw.state).toLowerCase();
        if (rawStatus === "error" || rawStatus === "failed") status = "error";
        else if (rawStatus === "ok" || rawStatus === "done" || rawStatus === "completed" || rawStatus === "success") status = "ok";
      } else if (raw.error || (raw.detail && (raw.detail.ok === false || raw.detail.error))) {
        status = "error";
      } else if (kind === "tool_start" || kind === "thinking") {
        status = "running";
      } else if (kind === "tool_result" || raw.result !== undefined || raw.output !== undefined) {
        status = "ok";
      }
      const stepId = raw.call_id || raw.step_id || raw.id || (raw.step != null ? `step_${raw.step}` : null);
      const action = tool === "copilot_action" && typeof raw.detail?.action === "string" ? raw.detail.action : null;
      const detail = formatStepSummary(raw);
      const generic = detail === `${tool} completed` || detail === action || (action && detail === `${action} completed`);
      return {
        id: stepId ? String(stepId) : null,
        kind,
        tool: String(tool),
        action,
        status,
        detail: generic ? "" : detail
      };
    }

    cancelActiveRun() {
      const runId = this.activeRunId;
      const controller = this.activeAbort;
      const msg = this.activeRun;
      if (!this.sending && !runId && !controller) return;

      if (runId) {
        this.cancelledRunIds.add(runId);
        if (this.cancelledRunIds.size > 50) {
          const oldest = this.cancelledRunIds.values().next().value;
          this.cancelledRunIds.delete(oldest);
        }
      }
      this.activeAbort = null;
      this.activeRunId = null;

      if (controller) {
        try { controller.abort(); } catch (_) {}
      }
      if (runId && !isPreviewMode()) {
        const cancelPromise =
          RYTM.api && typeof RYTM.api.cancelAiRun === "function"
            ? RYTM.api.cancelAiRun(runId)
            : apiCall("POST", "/api/ai/cancel", { run_id: runId });
        cancelPromise.catch(() => {});
      }

      if (msg) {
        msg.pending = false;
        msg.cancelled = true;
        if (!msg.text && !msg.error) {
          msg.error = tr("ai_cancelled");
        }
      }
      this.activeRun = null;
      this.sending = false;
      this.updateComposerDisabled(false);
      this.renderMessages({ preserveScroll: true });
    }

    onAiStep(step) {
      if (!this.drawer) this.mount();
      if (step && step.kind === "oauth_error") {
        this.stopOAuthPolling();
        this.showProviderFeedback("error", tr("ai_oauth_failed", { msg: step.error || "OAuth error" }));
        return;
      }
      if (step && step.kind === "oauth_connected") {
        this.stopOAuthPolling();
        const resolvedProvider = step.provider || this.config?.provider || this.selectedProvider || "codex_cli";
        const okMsg = tr(
          resolvedProvider === "codex_cli"
            ? "ai_codex_oauth_connected"
            : (resolvedProvider === "openai_oauth" ? "ai_openai_oauth_connected" : "ai_oauth_connected")
        );
        this.showProviderFeedback("ok", okMsg);
        Promise.resolve(this.refreshConfig({ silent: true }))
          .then(() => {
            this.showProviderFeedback("ok", okMsg);
            const provider = step.provider || this.config?.provider || this.selectedProvider || "codex_cli";
            const providerLabel = formatProviderName(provider);
            const model = step.model || this.config?.model || "";
            if (!this.configLoaded || !this.isProviderConnected()) {
              this.updateStatusBadge(
                "connected",
                model
                  ? tr("ai_status_ready_model", { provider: providerLabel, model })
                  : tr("ai_status_ready", { provider: providerLabel })
              );
            }
          })
          .catch(() => {});
        return;
      }

      if (step && String(step.kind || "").toLowerCase() === "eq_status") {
        this.syncEqStatus(step.id, step.status);
        return;
      }

      const stepRunId = step && (step.run_id || step.runId) ? String(step.run_id || step.runId) : null;
      if (stepRunId && this.cancelledRunIds.has(stepRunId)) {
        return;
      }
      if (stepRunId && this.activeRunId && stepRunId !== this.activeRunId) {
        return;
      }

      const kind = String((step && step.kind) || "").toLowerCase();
      if (kind === "final" || kind === "error" || kind === "cancelled") {
        const targetMsg = stepRunId && this.messages.find((m) => m.role === "assistant" && m.runId === stepRunId);
        const gotMedia = kind === "final" && this.attachMedia(targetMsg, step.detail);
        if (targetMsg && targetMsg.pending) {
          targetMsg.pending = false;
          if (!targetMsg.promptText && step.summary) {
            if (kind === "final") targetMsg.text = String(step.summary);
            else targetMsg.error = String(step.summary);
          }
          if (this.activeRun === targetMsg && !this.sending) this.activeRun = null;
          this.renderMessages({ preserveScroll: true });
        } else if (gotMedia) {
          this.renderMessages({ preserveScroll: true });
        }
        return;
      }

      if (kind === "playback_offer") {
        if (!step.id || typeof step.id !== "string" || !step.action || typeof step.action !== "string" || this.findPlaybackOffer(step.id)) return;
        if (this.sampleCache.has(uiLocale()) && !this.playbackSample(step.action)) return;
        const targetMsg = this.messageForRun(stepRunId);
        (targetMsg.playbackOffers ||= []).push({ id: step.id, action: step.action });
        if (!this.sampleCache.has(uiLocale())) this.ensureSamples({ force: true });
        this.renderMessages({ preserveScroll: true });
        return;
      }

      if (kind === "playlist_proposal" && step && step.proposal) {
        const pid = String(step.proposal.proposal_id || "");
        if (!pid || this.messages.some((m) => m.proposals?.some((p) => String(p.proposal_id) === pid))) return;
        const targetMsg = this.messageForRun(stepRunId);
        (targetMsg.proposals ||= []).push(toProposalCard(step.proposal));
        this.renderMessages({ preserveScroll: true });
        return;
      }

      if (kind === "eq_offer") {
        if (step.eq) this.attachEqOffer(step, stepRunId);
        return;
      }

      const norm = this.normalizeStep(step);
      if (!norm) return;

      const targetMsg = this.messageForRun(stepRunId);
      if (stepRunId && !targetMsg.pending) return;

      upsertStep(targetMsg.steps, norm);
      this.renderMessages({ preserveScroll: true });
    }

    async sendPrompt(prompt, options) {
      const clean = String(prompt || "").trim();
      if (!clean || this.isBusy()) return;
      const quote = options?.quote;
      const submitted = quote
        ? `${tr("ai_quote_reference")}\n${JSON.stringify({ previous_answer: quote })}\n\n${tr("ai_quote_new_question")}\n${clean}`
        : clean;
      const sample = options && options.sample ? { id: options.sample.id, ai: true } : undefined;

      this.open();
      this.switchTab("chat");
      this.sending = true;
      this.updateComposerDisabled(true);

      const runId = createRunId();
      const controller = typeof AbortController !== "undefined" ? new AbortController() : null;
      this.activeRunId = runId;
      this.activeAbort = controller;

      this.messages.push({ id: createMessageId("u"), role: "user", text: clean, steps: [], sample });
      const assistantMsg = {
        id: createMessageId("a"),
        runId,
        promptText: clean,
        quote: quote || null,
        sample,
        role: "assistant",
        text: "",
        steps: [],
        traceOpen: false,
        pending: true,
        error: null
      };
      this.messages.push(assistantMsg);
      this.activeRun = assistantMsg;
      this.renderMessages({ forceScrollBottom: true });

      if (isPreviewMode()) {
        const previewStep = {
          id: `prev_${Date.now()}`,
          tool: "get_player_state",
          status: "ok",
          detail: "playback=idle, queue=0, theme=studio-noir, eq=flat"
        };
        assistantMsg.steps.push(previewStep);
        assistantMsg.pending = false;
        assistantMsg.text = tr("ai_preview_reply");
        this.activeRun = null;
        this.activeRunId = null;
        this.activeAbort = null;
        this.sending = false;
        this.updateComposerDisabled(false);
        this.renderMessages({ forceScrollBottom: true });
        return assistantMsg;
      }

      try {
        const effectiveProvider = this.legacyProvider || this.selectedProvider;
        const payload = {
          prompt: submitted,
          run_id: runId,
          provider: effectiveProvider || undefined
        };
        const reqOpts = controller ? { signal: controller.signal } : {};
        const res =
          RYTM.api && typeof RYTM.api.runAi === "function"
            ? await RYTM.api.runAi(payload, reqOpts)
            : await apiCall("POST", "/api/ai/run", payload, reqOpts);

        if (this.cancelledRunIds.has(runId)) {
          assistantMsg.cancelled = true;
          if (!assistantMsg.error) assistantMsg.error = tr("ai_cancelled");
          return assistantMsg;
        }

        const returnedSteps = Array.isArray(res && res.steps)
          ? res.steps
          : Array.isArray(res && res.tool_calls)
            ? res.tool_calls
            : [];

        if (returnedSteps.length) {
          for (const rawStep of returnedSteps) {
            const norm = this.normalizeStep(rawStep);
            if (norm) upsertStep(assistantMsg.steps, norm);
            else if (isFinalOf(rawStep, runId)) this.attachMedia(assistantMsg, rawStep.detail);
          }
        }

        const replyText =
          (res && (res.reply || res.message || res.answer || res.text || res.output)) ||
          (res && Object.keys(res).length === 0
            ? tr("ai_empty_reply")
            : tr("ai_completed"));
        assistantMsg.text = String(replyText);
      } catch (err) {
        if (this.cancelledRunIds.has(runId) || isAbortError(err)) {
          assistantMsg.cancelled = true;
          assistantMsg.error = tr("ai_cancelled");
        } else if (isNetworkOrTimeoutError(err)) {
          assistantMsg.error = tr("ai_network_error");
        } else {
          assistantMsg.error = err && err.message ? err.message : tr("ai_request_failed");
        }
      } finally {
        assistantMsg.pending = false;
        if (this.activeRun === assistantMsg || this.activeRunId === runId) {
          this.activeRun = null;
          this.activeRunId = null;
          this.activeAbort = null;
          this.sending = false;
          this.updateComposerDisabled(false);
        }
        this.renderMessages({ preserveScroll: true });
      }
      return assistantMsg;
    }

    updateComposerDisabled(running) {
      if (!this.drawer) return;
      const sendBtn = this.drawer.querySelector("#rytmAiSendBtn");
      if (sendBtn) {
        const isRunning = Boolean(running);
        sendBtn.disabled = false;
        sendBtn.dataset.mode = isRunning ? "stop" : "send";
        sendBtn.classList.toggle("is-stop", isRunning);
        sendBtn.textContent = isRunning ? tr("ai_stop") : tr("ai_send");
      }
      this.renderGallery();
    }

    resolveRetryPrompt(msgId) {
      const idx = this.messages.findIndex((m) => m.id === msgId);
      if (idx < 0) return "";
      const target = this.messages[idx];
      if (target && target.promptText) return target.promptText;
      for (let i = idx - 1; i >= 0; i -= 1) {
        if (this.messages[i] && this.messages[i].role === "user" && this.messages[i].text) {
          return this.messages[i].text;
        }
      }
      return "";
    }

    renderMessages({ preserveScroll = false, forceScrollBottom = false } = {}) {
      if (!this.drawer) return;
      const feed = this.drawer.querySelector("#rytmAiFeed");
      if (!feed) return;

      const prevScrollTop = feed.scrollTop;
      const wasNearBottom = nearFeedEnd(feed);

      if (!this.messages.length) {
        const connected = this.isProviderConnected();
        if (connected) {
          feed.innerHTML = `
            <div class="rytm-ai-empty">
              <div class="rytm-ai-empty-title">${escapeHtml(tr("ai_empty_title"))}</div>
              <div class="rytm-ai-empty-desc">${escapeHtml(tr("ai_empty_desc_connected"))}</div>
              <button class="btn btn-sm btn-accent rytm-ai-empty-cta" type="button" data-ai-open-samples="1">${escapeHtml(tr("ai_gallery_browse"))}</button>
            </div>
          `;
          return;
        }

        const cards = [
          {
            id: "codex_cli",
            recommended: true,
            titleKey: "ai_onboard_codex_title",
            descKey: "ai_onboard_codex_desc",
            btnKey: "ai_onboard_codex_btn"
          },
          {
            id: "openai_oauth",
            recommended: false,
            titleKey: "ai_onboard_openai_oauth_title",
            descKey: "ai_onboard_openai_oauth_desc",
            btnKey: "ai_onboard_openai_oauth_btn"
          },
          {
            id: "openai_api",
            recommended: false,
            titleKey: "ai_onboard_openai_title",
            descKey: "ai_onboard_openai_desc",
            btnKey: "ai_onboard_openai_btn"
          },
          {
            id: "ollama",
            recommended: false,
            titleKey: "ai_onboard_ollama_title",
            descKey: "ai_onboard_ollama_desc",
            btnKey: "ai_onboard_ollama_btn"
          },
          {
            id: "custom_openai_compatible",
            recommended: false,
            titleKey: "ai_onboard_custom_title",
            descKey: "ai_onboard_custom_desc",
            btnKey: "ai_onboard_custom_btn"
          },
          {
            id: "openrouter",
            recommended: false,
            titleKey: "ai_onboard_openrouter_title",
            descKey: "ai_onboard_openrouter_desc",
            btnKey: "ai_onboard_openrouter_btn"
          },
          {
            id: "mcp",
            recommended: false,
            titleKey: "ai_onboard_mcp_title",
            descKey: "ai_onboard_mcp_desc",
            btnKey: "ai_onboard_mcp_btn"
          }
        ];

        feed.innerHTML = `
          <div class="rytm-ai-empty">
            <div class="rytm-ai-empty-title">${escapeHtml(tr("ai_empty_title"))}</div>
            <div class="rytm-ai-empty-desc">${escapeHtml(tr("ai_empty_desc_setup"))}</div>
            <button class="btn btn-sm btn-accent rytm-ai-empty-cta" type="button" data-ai-open-samples="1">${escapeHtml(tr("ai_gallery_browse"))}</button>
          </div>
          <div class="rytm-ai-onboard-section">
            <div class="rytm-ai-onboard-heading">${escapeHtml(tr("ai_onboard_heading"))}</div>
            <div class="rytm-ai-onboard-grid">
              ${cards.map((c) => `
                <div class="rytm-ai-onboard-card ${c.recommended ? "recommended" : ""}">
                  <div class="rytm-ai-onboard-card-title">${escapeHtml(tr(c.titleKey))}</div>
                  <div class="rytm-ai-onboard-card-desc">${escapeHtml(tr(c.descKey))}</div>
                  <div class="rytm-ai-onboard-card-actions">
                    <button class="btn btn-sm ${c.recommended ? "btn-accent" : ""}" type="button" data-ai-onboard="${escapeAttr(c.id)}">
                      ${escapeHtml(tr(c.btnKey))}
                    </button>
                  </div>
                </div>
              `).join("")}
            </div>
          </div>
        `;

        feed.querySelectorAll("[data-ai-onboard]").forEach((btn) => {
          btn.addEventListener("click", () => this.handleOnboardingAction(btn.dataset.aiOnboard));
        });
        return;
      }

      feed.innerHTML = this.messages
        .map((msg) => {
          if (msg.role === "user") {
            return `
              <div class="rytm-ai-msg user">
                <div class="rytm-ai-msg-role"><span>${escapeHtml(tr("ai_role_you"))}</span>${msg.sample ? `<span class="rytm-ai-msg-tag">${escapeHtml(tr(msg.sample.ai ? "ai_sample_tag_ai" : "ai_sample_tag_local"))}</span>` : ""}</div>
                <div class="rytm-ai-msg-body">${formatRichText(msg.text)}</div>
              </div>
            `;
          }

          let stepsHtml = "";
          if (msg.steps && msg.steps.length) {
            const count = msg.steps.length;
            const errorCount = msg.steps.filter((s) => s.status === "error").length;
            const activeStep = [...msg.steps].reverse().find((s) => s.status === "running") || msg.steps[count - 1];
            const summaryLabel = msg.pending
              ? tr("ai_trace_running", { tool: this.stepLabel(activeStep), count })
              : (errorCount > 0
                  ? tr("ai_trace_summary_errors", { count, errors: errorCount })
                  : tr("ai_trace_summary", { count }));
            const dotHtml = msg.pending ? `<span class="rytm-ai-pulse" aria-hidden="true"></span>` : "";
            stepsHtml = `
              <details class="rytm-ai-trace${errorCount > 0 ? " has-error" : ""}" data-ai-trace="${escapeAttr(msg.id)}"${msg.traceOpen ? " open" : ""}>
                <summary class="rytm-ai-trace-summary">
                  <span class="rytm-ai-trace-left">
                    ${dotHtml}
                    <span class="rytm-ai-trace-label">${escapeHtml(summaryLabel)}</span>
                  </span>
                  <svg class="rytm-ai-trace-chev" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">
                    <polyline points="9 6 15 12 9 18"/>
                  </svg>
                </summary>
                <div class="rytm-ai-steps">
                  ${msg.steps
                    .map(
                      (s) => `
                        <div class="rytm-ai-step">
                          <div class="rytm-ai-step-head">
                            <span class="rytm-ai-tool-name" title="${escapeAttr(s.tool)}">${escapeHtml(this.stepLabel(s))}</span>
                            <span class="rytm-ai-step-status ${escapeAttr(s.status)}">${escapeHtml(stepStatusLabel(s.status))}</span>
                          </div>
                          ${s.detail ? `<div class="rytm-ai-step-detail">${escapeHtml(s.detail)}</div>` : ""}
                        </div>
                      `
                    )
                    .join("")}
                </div>
              </details>
            `;
          }

          const statusHtml = msg.pending
            ? `<span class="rytm-ai-running-pill"><span class="rytm-ai-pulse" aria-hidden="true"></span><span>${escapeHtml(tr("ai_working"))}</span></span>`
            : "";

          const proposalsHtml = Array.isArray(msg.proposals) && msg.proposals.length
            ? msg.proposals
                .map((prop) => {
                  const isJa = RYTM.i18n?.getLocale?.() === "ja";
                  const tracks = Array.isArray(prop.tracks) ? prop.tracks : [];
                  const status = prop._status || "pending";
                  const isPending = status === "pending" || status === "error";
                  const copy = prop.queue_copy;
                  const canRemove = isPending && !copy && tracks.length > 1;
                  const targetLabel = prop.target === "youtube_cloud"
                    ? "YouTube Music"
                    : (isJa ? "ローカル" : "Local");
                  const n = copy && Number.isSafeInteger(copy.track_count) ? copy.track_count : tracks.length;
                  const count = isJa ? `${n}曲` : `${n} ${n === 1 ? "track" : "tracks"}`;
                  const total = copy ? trackTime(copy.duration_ms) : tracks.every((t) => trackTime(t.duration_ms)) ? trackTime(tracks.reduce((sum, t) => sum + t.duration_ms, 0)) : "";
                  const preview = n > tracks.length ? (isJa ? `先頭${tracks.length}曲を表示中。保存対象は全${n}曲です。` : `Showing the first ${tracks.length} tracks. All ${n} will be saved.`) : "";
                  const tracksLabel = total ? `${count} · ${total}` : count;
                  const rowsHtml = tracks
                    .map((t, index) => {
                      const cover = t.thumbnail_url || (/^[A-Za-z0-9_-]{11}$/.test(t.id || "") ? `https://i.ytimg.com/vi/${t.id}/mqdefault.jpg` : "");
                      const thumb = cover
                        ? `<img class="rytm-ai-proposal-thumb" src="${escapeAttr(cover)}" alt="" loading="lazy" />`
                        : `<span class="rytm-ai-proposal-thumb placeholder">♪</span>`;
                      const rmBtn = canRemove
                        ? `<button type="button" class="rytm-ai-proposal-rm" data-ai-proposal-remove="${escapeAttr(prop.proposal_id)}" data-track-index="${index}" data-track-id="${escapeAttr(t.id)}" aria-label="${escapeAttr((isJa ? "候補から外す " : "Remove from draft ") + (t.title || ""))}"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18"/></svg></button>`
                        : "";
                      return `
                        <div class="rytm-ai-proposal-track">
                          ${thumb}
                          <div class="rytm-ai-proposal-track-meta">
                            <div class="rytm-ai-proposal-track-title">${escapeHtml(t.title || "")}</div>
                            <div class="rytm-ai-proposal-track-artist">${escapeHtml(t.artist || "")}</div>
                          </div>
                          ${trackTime(t.duration_ms) ? `<span class="rytm-ai-proposal-time">${trackTime(t.duration_ms)}</span>` : ""}
                          ${rmBtn}
                        </div>
                      `;
                    })
                    .join("");
                  const sub = prop.rationale || prop.description || "";
                  const subHtml = sub ? `<div class="rytm-ai-proposal-rationale">${escapeHtml(sub)}</div>` : "";
                  const errBanner = prop._error ? `<div class="rytm-ai-proposal-error">${escapeHtml(prop._error)}</div>` : "";
                  let actionsHtml = "";
                  if (status === "applying") {
                    actionsHtml = `<div class="rytm-ai-proposal-status">${escapeHtml(isJa ? "プレイリストを作成中…" : "Creating playlist…")}</div>`;
                  } else if (status === "queuing" || status === "queued") {
                    actionsHtml = `<div class="rytm-ai-proposal-status">${escapeHtml(tr(status === "queued" ? "ai_proposal_queued" : "ai_proposal_queuing"))}</div>`;
                  } else if (status === "approved") {
                    const doneText = prop._result?.started_playback
                      ? (isJa ? "作成して再生中" : "Saved & Playing")
                      : (isJa ? "保存完了" : "Saved");
                    actionsHtml = `
                      <div class="rytm-ai-proposal-actions">
                        <span class="rytm-ai-proposal-done">✓ ${escapeHtml(doneText)}</span>
                        ${prop._result?.started_playback
                          ? `<button type="button" class="btn btn-sm" data-ai-proposal-open-player="1">${escapeHtml(isJa ? "プレイヤーを開く" : "Open player")}</button>`
                          : prop._result?.playlist_id
                            ? `<button type="button" class="btn btn-sm" data-ai-proposal-open="${escapeAttr(prop.proposal_id)}">${isJa ? "プレイリストを開く" : "Open playlist"}</button>`
                            : ""}
                      </div>
                    `;
                  } else if (status === "dismissed") {
                    actionsHtml = `<div class="rytm-ai-proposal-status muted">${escapeHtml(isJa ? "却下済み" : "Dismissed")}</div>`;
                  } else {
                    actionsHtml = `
                      <div class="rytm-ai-proposal-actions">
                        ${copy ? `<button type="button" class="btn btn-sm btn-accent" data-ai-proposal-save="${escapeAttr(prop.proposal_id)}">${isJa ? "コピーを保存" : "Save a copy"}</button>` : `
                        <button type="button" class="btn btn-sm btn-accent" data-ai-proposal-approve="${escapeAttr(prop.proposal_id)}">${escapeHtml(isJa ? "保存して再生" : "Save & play")}</button>
                        <button type="button" class="btn btn-sm" data-ai-proposal-save="${escapeAttr(prop.proposal_id)}">${escapeHtml(isJa ? "保存のみ" : "Save Only")}</button>
                        <button type="button" class="btn btn-sm" data-ai-proposal-queue="${escapeAttr(prop.proposal_id)}">${escapeHtml(tr("ai_proposal_queue"))}</button>
                        `}
                        <button type="button" class="btn btn-sm btn-ghost" data-ai-proposal-dismiss="${escapeAttr(prop.proposal_id)}">${escapeHtml(isJa ? "却下" : "Dismiss")}</button>
                      </div>
                    `;
                  }
                  return `
                    <div class="rytm-ai-proposal-card" data-proposal-id="${escapeAttr(prop.proposal_id)}">
                      <div class="rytm-ai-proposal-head">
                        <span class="rytm-ai-proposal-title">${escapeHtml(prop.name || "Playlist")}</span>
                        <span class="rytm-ai-proposal-badges">
                          <span class="rytm-ai-proposal-badge">${escapeHtml(targetLabel)}</span>
                          <span class="rytm-ai-proposal-count">${escapeHtml(tracksLabel)}</span>
                        </span>
                      </div>
                      ${subHtml}
                      ${preview ? `<div class="rytm-ai-proposal-rationale">${escapeHtml(preview)}</div>` : ""}
                      <div class="rytm-ai-proposal-tracks">${rowsHtml}</div>
                      ${errBanner}
                      ${actionsHtml}
                    </div>
                  `;
                })
                .join("")
            : "";

          const localTagHtml = msg.via === "local" ? `<span class="rytm-ai-msg-tag">${escapeHtml(tr("ai_reply_tag_local"))}</span>` : "";
          const roleEndHtml = localTagHtml || statusHtml ? `<span class="rytm-ai-msg-role-end">${localTagHtml}${statusHtml}</span>` : "";
          const eqHtml = Array.isArray(msg.eqOffers) && msg.eqOffers.length ? msg.eqOffers.map(card => eqCardHtml(card, this.eqPlayback)).join("") : "";

          const bodyHtml = msg.text ? `<div class="rytm-ai-msg-body">${formatRichText(msg.text)}</div>` : "";
          const retryPrompt = msg.error ? this.resolveRetryPrompt(msg.id) : "";
          const retryBtnHtml = retryPrompt
            ? `<button type="button" class="btn btn-sm" data-ai-retry="${escapeAttr(msg.id)}">${escapeHtml(tr("common_retry"))}</button>`
            : "";
          const errHtml = msg.error
            ? `<div class="rytm-ai-msg-error"><div class="rytm-ai-msg-error-row"><span>${escapeHtml(msg.error)}</span>${retryBtnHtml}</div></div>`
            : "";

          return `
            <div class="rytm-ai-msg assistant">
              <div class="rytm-ai-msg-role">
                <span>${escapeHtml(tr("ai_role_copilot"))}</span>
                ${roleEndHtml}
              </div>
              ${stepsHtml}
              ${proposalsHtml}
              ${eqHtml}
              ${(msg.playbackOffers || []).map((offer) => this.playbackOfferHtml(offer)).join("")}
              ${bodyHtml}
              ${this.mediaHtml(msg)}
              ${msg.text && msg.via !== "local" && !msg.pending && !msg.error && !msg.cancelled
                ? `<button type="button" class="btn btn-sm" data-ai-quote="${escapeAttr(msg.id)}">${escapeHtml(tr("ai_ask_followup"))}</button>`
                : ""}
              ${errHtml}
            </div>
          `;
        })
        .join("");

      feed.querySelectorAll("[data-ai-trace]").forEach((det) => {
        det.addEventListener("toggle", () => {
          const target = this.messages.find((m) => m.id === det.dataset.aiTrace);
          if (target) target.traceOpen = det.open;
        });
      });

      feed.querySelectorAll("[data-ai-retry]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          const target = this.messages.find((m) => m.id === btn.dataset.aiRetry);
          if (target && target.localAction && e && e.isTrusted === false) return;
          this.retryMessage(btn.dataset.aiRetry);
        });
      });

      const findProposal = (pid) => {
        for (const m of this.messages) {
          const hit = Array.isArray(m.proposals) && m.proposals.find((p) => String(p.proposal_id) === String(pid));
          if (hit) return hit;
        }
        return null;
      };

      const editable = (prop) => prop && ["pending", "error"].includes(prop._status);
      const submitProposal = async (pid, operation) => {
        const prop = findProposal(pid);
        if (!editable(prop) || !Array.isArray(prop.tracks) || !prop.tracks.length) return;
        if (prop.queue_copy && operation !== "save") return;
        const enqueue = operation === "queue";
        prop._status = enqueue ? "queuing" : "applying";
        prop._error = null;
        this.renderMessages({ preserveScroll: true });
        try {
          const res = enqueue ? await apiCall("POST", "/api/player/queue", {
            tracks: prop.tracks,
            play_now: false
          }) : await apiCall("POST", "/api/ai/approve-playlist", {
            proposal_id: prop.proposal_id,
            name: prop.name,
            description: prop.description || null,
            target: prop.target || "local",
            privacy: prop.privacy || "private",
            tracks: prop.tracks,
            start_playback: operation === "approve"
          });
          prop._status = enqueue ? "queued" : "approved";
          prop._result = res;
          if (!enqueue && typeof RYTM.refreshPlaylists === "function") {
            Promise.resolve().then(() => RYTM.refreshPlaylists()).catch(() => {});
          }
        } catch (err) {
          prop._status = "error";
          prop._error = err && err.message ? err.message : tr("ai_request_failed");
        }
        this.renderMessages({ preserveScroll: true });
      };

      feed.querySelectorAll("[data-ai-proposal-remove]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          const prop = findProposal(btn.dataset.aiProposalRemove);
          if (e.isTrusted === false || !editable(prop) || prop.queue_copy || !Array.isArray(prop.tracks) || prop.tracks.length <= 1) return;
          const index = Number(btn.dataset.trackIndex);
          if (!Number.isSafeInteger(index) || prop.tracks[index]?.id !== btn.dataset.trackId) return;
          prop.tracks.splice(index, 1);
          this.renderMessages({ preserveScroll: true });
        });
      });

      for (const operation of ["approve", "save", "queue"]) {
        const key = "aiProposal" + operation[0].toUpperCase() + operation.slice(1);
        feed.querySelectorAll(`[data-ai-proposal-${operation}]`).forEach((btn) => {
          btn.addEventListener("click", (e) => {
            if (e.isTrusted !== false) submitProposal(btn.dataset[key], operation);
          });
        });
      }

      feed.querySelectorAll("[data-ai-proposal-dismiss]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          const prop = findProposal(btn.dataset.aiProposalDismiss);
          if (e.isTrusted === false || !editable(prop)) return;
          prop._status = "dismissed";
          this.renderMessages({ preserveScroll: true });
        });
      });

      feed.querySelectorAll("[data-ai-proposal-open]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          const prop = findProposal(btn.dataset.aiProposalOpen);
          if (e.isTrusted === false || !prop?._result?.playlist_id || typeof RYTM.openMusicPlaylist !== "function") return;
          this.close();
          RYTM.openMusicPlaylist(prop._result.playlist_id, prop.target || "local");
        });
      });

      feed.querySelectorAll("[data-ai-proposal-open-player]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          if (e.isTrusted !== false && typeof RYTM.openPlayer === "function") {
            this.close();
            RYTM.openPlayer();
          }
        });
      });

      if (forceScrollBottom || (!preserveScroll && wasNearBottom) || (preserveScroll && wasNearBottom)) {
        feed.scrollTop = feed.scrollHeight;
      } else {
        feed.scrollTop = prevScrollTop;
      }
    }
  }

  RYTM.aiAgent = new AiAgentDrawer();

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", () => RYTM.aiAgent.initGlobalBindings(), { once: true });
  } else {
    RYTM.aiAgent.initGlobalBindings();
  }
})();
