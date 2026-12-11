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
        grid-template-columns: 1fr 1fr;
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
        padding: 6px 10px;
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
      this.activeTab = "chat";
      this.activeMcpTab = "claude";
      this.messages = [];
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
          <button class="rytm-ai-tab-btn" type="button" role="tab" aria-selected="false" data-ai-tab="providers">
            ${escapeHtml(tr("ai_tab_providers"))}
          </button>
        </div>

        <section class="rytm-ai-panel active" id="rytmAiTabChat" role="tabpanel">
          <div class="rytm-ai-chips" id="rytmAiChipsRow">${chipsHtml}</div>
          <div class="rytm-ai-feed" id="rytmAiFeed"></div>
          <div class="rytm-ai-composer">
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

      this.drawer.querySelector("#rytmAiSendBtn")?.addEventListener("click", () => {
        if (this.sending) this.cancelActiveRun();
        else this.submitFromInput();
      });
      this.drawer.querySelector("#rytmAiClearChatBtn")?.addEventListener("click", () => {
        if (this.sending) this.cancelActiveRun();
        this.messages = [];
        this.activeRun = null;
        this.renderMessages();
      });

      const providerSel = this.drawer.querySelector("#rytmAiProviderSelect");
      if (providerSel) {
        providerSel.addEventListener("change", () => {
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
      if (this.activeTab === "chat") {
        requestAnimationFrame(() => {
          this.drawer.querySelector("#rytmAiPromptInput")?.focus();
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
      this.activeTab = tab === "providers" ? "providers" : "chat";
      if (!this.drawer) return;
      this.drawer.querySelectorAll("[data-ai-tab]").forEach((btn) => {
        const isActive = btn.dataset.aiTab === this.activeTab;
        btn.classList.toggle("active", isActive);
        btn.setAttribute("aria-selected", isActive ? "true" : "false");
      });
      this.drawer.querySelector("#rytmAiTabChat")?.classList.toggle("active", this.activeTab === "chat");
      this.drawer.querySelector("#rytmAiTabProviders")?.classList.toggle("active", this.activeTab === "providers");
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

    submitFromInput() {
      const input = this.drawer?.querySelector("#rytmAiPromptInput");
      if (!input) return;
      const text = input.value.trim();
      if (!text || this.sending) return;
      input.value = "";
      this.sendPrompt(text);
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
      return {
        id: stepId ? String(stepId) : null,
        kind,
        tool: String(tool),
        status,
        detail: formatStepSummary(raw)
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

      const stepRunId = step && (step.run_id || step.runId) ? String(step.run_id || step.runId) : null;
      if (stepRunId && this.cancelledRunIds.has(stepRunId)) {
        return;
      }
      if (stepRunId && this.activeRunId && stepRunId !== this.activeRunId) {
        return;
      }

      const kind = String((step && step.kind) || "").toLowerCase();
      if (kind === "final") {
        const targetMsg = stepRunId
          ? (this.activeRun && this.activeRun.runId === stepRunId
              ? this.activeRun
              : this.messages.find((m) => m.role === "assistant" && m.runId === stepRunId))
          : this.activeRun;
        if (targetMsg) {
          targetMsg.pending = false;
          if (this.activeRun === targetMsg && !this.sending) {
            this.activeRun = null;
          }
          this.renderMessages({ preserveScroll: true });
        }
        return;
      }

      if (kind === "playlist_proposal" && step && step.proposal) {
        let targetMsg = this.activeRun;
        if (stepRunId && (!targetMsg || (targetMsg.runId && targetMsg.runId !== stepRunId))) {
          targetMsg = this.messages.find((m) => m.role === "assistant" && m.runId === stepRunId) || null;
        }
        if (!targetMsg) {
          targetMsg = {
            id: `run_${Date.now()}`,
            runId: stepRunId,
            role: "assistant",
            text: "",
            steps: [],
            proposals: [],
            traceOpen: false,
            pending: true,
            error: null
          };
          this.messages.push(targetMsg);
          this.activeRun = targetMsg;
        } else if (stepRunId && !targetMsg.runId) {
          targetMsg.runId = stepRunId;
        }
        targetMsg.proposals = Array.isArray(targetMsg.proposals) ? targetMsg.proposals : [];
        const pid = String(step.proposal.proposal_id || "");
        if (pid && !targetMsg.proposals.some((p) => String(p.proposal_id) === pid)) {
          targetMsg.proposals.push({
            ...step.proposal,
            tracks: Array.isArray(step.proposal.tracks) ? step.proposal.tracks.map((t) => ({ ...t })) : [],
            _status: "pending",
            _error: null,
            _result: null
          });
        }
        this.renderMessages({ preserveScroll: true });
        return;
      }

      const norm = this.normalizeStep(step);
      if (!norm) return;

      let targetMsg = this.activeRun;
      if (stepRunId && (!targetMsg || (targetMsg.runId && targetMsg.runId !== stepRunId))) {
        targetMsg = this.messages.find((m) => m.role === "assistant" && m.runId === stepRunId) || null;
      }
      if (!targetMsg) {
        targetMsg = {
          id: `run_${Date.now()}`,
          runId: stepRunId,
          role: "assistant",
          text: "",
          steps: [],
          traceOpen: false,
          pending: true,
          error: null
        };
        this.messages.push(targetMsg);
        this.activeRun = targetMsg;
      } else if (stepRunId && !targetMsg.runId) {
        targetMsg.runId = stepRunId;
      }

      upsertStep(targetMsg.steps, norm);
      this.renderMessages({ preserveScroll: true });
    }

    async sendPrompt(prompt) {
      const clean = String(prompt || "").trim();
      if (!clean || this.sending) return;

      this.open();
      this.switchTab("chat");
      this.sending = true;
      this.updateComposerDisabled(true);

      const runId = createRunId();
      const controller = typeof AbortController !== "undefined" ? new AbortController() : null;
      this.activeRunId = runId;
      this.activeAbort = controller;

      this.messages.push({ id: `u_${Date.now()}`, role: "user", text: clean, steps: [] });
      const assistantMsg = {
        id: `a_${Date.now()}`,
        runId,
        promptText: clean,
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
          prompt: clean,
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
      const wasNearBottom = (feed.scrollHeight - feed.scrollTop - feed.clientHeight) <= 40;

      if (!this.messages.length) {
        const connected = this.isProviderConnected();
        if (connected) {
          feed.innerHTML = `
            <div class="rytm-ai-empty">
              <div class="rytm-ai-empty-title">${escapeHtml(tr("ai_empty_title"))}</div>
              <div class="rytm-ai-empty-desc">${escapeHtml(tr("ai_empty_desc_connected"))}</div>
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
                <div class="rytm-ai-msg-role"><span>${escapeHtml(tr("ai_role_you"))}</span></div>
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
              ? tr("ai_trace_running", { tool: activeStep?.tool || "step", count })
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
                            <span class="rytm-ai-tool-name">${escapeHtml(s.tool)}</span>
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
                  const canRemove = isPending && tracks.length > 1;
                  const targetLabel = prop.target === "youtube_cloud"
                    ? "YouTube Music"
                    : (isJa ? "ローカル" : "Local");
                  const tracksLabel = isJa ? `${tracks.length}曲` : `${tracks.length} tracks`;
                  const rowsHtml = tracks
                    .map((t) => {
                      const cover = t.thumbnail_url || (/^[A-Za-z0-9_-]{11}$/.test(t.id || "") ? `https://i.ytimg.com/vi/${t.id}/mqdefault.jpg` : "");
                      const thumb = cover
                        ? `<img class="rytm-ai-proposal-thumb" src="${escapeAttr(cover)}" alt="" loading="lazy" />`
                        : `<span class="rytm-ai-proposal-thumb placeholder">♪</span>`;
                      const rmBtn = canRemove
                        ? `<button type="button" class="rytm-ai-proposal-rm" data-ai-proposal-remove="${escapeAttr(prop.proposal_id)}" data-track-id="${escapeAttr(t.id)}" aria-label="${isJa ? "削除" : "Remove"}">×</button>`
                        : "";
                      return `
                        <div class="rytm-ai-proposal-track">
                          ${thumb}
                          <div class="rytm-ai-proposal-track-meta">
                            <div class="rytm-ai-proposal-track-title">${escapeHtml(t.title || "")}</div>
                            <div class="rytm-ai-proposal-track-artist">${escapeHtml(t.artist || "")}</div>
                          </div>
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
                  } else if (status === "approved") {
                    const doneText = prop._result?.started_playback
                      ? (isJa ? "作成して再生中" : "Saved & Playing")
                      : (isJa ? "保存完了" : "Saved");
                    actionsHtml = `
                      <div class="rytm-ai-proposal-actions">
                        <span class="rytm-ai-proposal-done">✓ ${escapeHtml(doneText)}</span>
                        <button type="button" class="btn btn-sm" data-ai-proposal-open-player="1">${escapeHtml(isJa ? "プレイヤーを開く" : "Open Player")}</button>
                      </div>
                    `;
                  } else if (status === "dismissed") {
                    actionsHtml = `<div class="rytm-ai-proposal-status muted">${escapeHtml(isJa ? "却下済み" : "Dismissed")}</div>`;
                  } else {
                    actionsHtml = `
                      <div class="rytm-ai-proposal-actions">
                        <button type="button" class="btn btn-sm btn-accent" data-ai-proposal-approve="${escapeAttr(prop.proposal_id)}">${escapeHtml(isJa ? "承認して再生開始" : "Approve & Play")}</button>
                        <button type="button" class="btn btn-sm" data-ai-proposal-save="${escapeAttr(prop.proposal_id)}">${escapeHtml(isJa ? "保存のみ" : "Save Only")}</button>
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
                      <div class="rytm-ai-proposal-tracks">${rowsHtml}</div>
                      ${errBanner}
                      ${actionsHtml}
                    </div>
                  `;
                })
                .join("")
            : "";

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
                ${statusHtml}
              </div>
              ${stepsHtml}
              ${proposalsHtml}
              ${bodyHtml}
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
        btn.addEventListener("click", () => {
          if (this.sending) return;
          const retryText = this.resolveRetryPrompt(btn.dataset.aiRetry);
          if (retryText) this.sendPrompt(retryText);
        });
      });

      const findProposal = (pid) => {
        for (const m of this.messages) {
          const hit = Array.isArray(m.proposals) && m.proposals.find((p) => String(p.proposal_id) === String(pid));
          if (hit) return hit;
        }
        return null;
      };

      const submitProposal = async (pid, startPlayback) => {
        const prop = findProposal(pid);
        if (!prop || prop._status === "applying" || prop._status === "approved" || prop._status === "dismissed") return;
        if (!Array.isArray(prop.tracks) || !prop.tracks.length) return;
        prop._status = "applying";
        prop._error = null;
        this.renderMessages({ preserveScroll: true });
        try {
          const res = await apiCall("POST", "/api/ai/approve-playlist", {
            proposal_id: prop.proposal_id,
            name: prop.name,
            description: prop.description || null,
            target: prop.target || "local",
            privacy: prop.privacy || "private",
            tracks: prop.tracks,
            start_playback: Boolean(startPlayback)
          });
          prop._status = "approved";
          prop._result = res;
          if (typeof RYTM.refreshPlaylists === "function") {
            RYTM.refreshPlaylists();
          }
        } catch (err) {
          prop._status = "error";
          prop._error = err && err.message ? err.message : tr("ai_request_failed");
        }
        this.renderMessages({ preserveScroll: true });
      };

      feed.querySelectorAll("[data-ai-proposal-remove]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const prop = findProposal(btn.dataset.aiProposalRemove);
          if (!prop || !Array.isArray(prop.tracks) || prop.tracks.length <= 1) return;
          const tid = btn.dataset.trackId;
          prop.tracks = prop.tracks.filter((t) => String(t.id) !== String(tid));
          this.renderMessages({ preserveScroll: true });
        });
      });

      feed.querySelectorAll("[data-ai-proposal-approve]").forEach((btn) => {
        btn.addEventListener("click", () => submitProposal(btn.dataset.aiProposalApprove, true));
      });

      feed.querySelectorAll("[data-ai-proposal-save]").forEach((btn) => {
        btn.addEventListener("click", () => submitProposal(btn.dataset.aiProposalSave, false));
      });

      feed.querySelectorAll("[data-ai-proposal-dismiss]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const prop = findProposal(btn.dataset.aiProposalDismiss);
          if (!prop) return;
          prop._status = "dismissed";
          this.renderMessages({ preserveScroll: true });
        });
      });

      feed.querySelectorAll("[data-ai-proposal-open-player]").forEach((btn) => {
        btn.addEventListener("click", () => {
          if (typeof RYTM.openPlayer === "function") {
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
