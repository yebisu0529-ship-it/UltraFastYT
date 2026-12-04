(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const STYLE_ID = "rytmAiAgentStyles";
  const DRAWER_ID = "rytmAiDrawer";

  const PROVIDERS = [
    {
      id: "openai_oauth",
      label: "OpenAI (ChatGPT OAuth PKCE)",
      defaultModel: "gpt-5.4",
      defaultBaseUrl: "",
      needsKey: false,
      needsBaseUrl: false,
      hint: "Sign in securely via OpenAI OAuth PKCE in your browser without pasting an API key."
    },
    {
      id: "openai_api",
      label: "OpenAI (API Key)",
      defaultModel: "gpt-4.1",
      defaultBaseUrl: "https://api.openai.com/v1",
      needsKey: true,
      needsBaseUrl: false,
      hint: "Uses your OpenAI Platform API key stored locally."
    },
    {
      id: "openrouter",
      label: "OpenRouter",
      defaultModel: "anthropic/claude-sonnet-4",
      defaultBaseUrl: "https://openrouter.ai/api/v1",
      needsKey: true,
      needsBaseUrl: true,
      hint: "Route to any model available on OpenRouter."
    },
    {
      id: "gemini_api",
      label: "Google Gemini (API Key)",
      defaultModel: "gemini-2.5-flash",
      defaultBaseUrl: "https://generativelanguage.googleapis.com/v1beta",
      needsKey: true,
      needsBaseUrl: false,
      hint: "Uses Google AI Studio / Gemini API key."
    },
    {
      id: "anthropic_api",
      label: "Anthropic Claude (API Key)",
      defaultModel: "claude-sonnet-4-20250514",
      defaultBaseUrl: "https://api.anthropic.com/v1",
      needsKey: true,
      needsBaseUrl: false,
      hint: "Uses your Anthropic Console API key."
    },
    {
      id: "ollama",
      label: "Ollama (Local)",
      defaultModel: "llama3.2",
      defaultBaseUrl: "http://127.0.0.1:11434/v1",
      needsKey: false,
      needsBaseUrl: true,
      hint: "Runs locally against Ollama without cloud API keys."
    },
    {
      id: "custom_openai_compatible",
      label: "Custom OpenAI-Compatible",
      defaultModel: "local-model",
      defaultBaseUrl: "http://127.0.0.1:8080/v1",
      needsKey: false,
      needsBaseUrl: true,
      hint: "Connect LM Studio, vLLM, llama.cpp server, or any OpenAI-compatible endpoint (API key optional)."
    }
  ];

  const QUICK_CHIPS = [
    {
      id: "yt_playlist",
      label: "Create YouTube Playlist",
      prompt: "Create a YouTube Music playlist of late-night Japanese jazz and ambient tracks based on my current taste."
    },
    {
      id: "curate_queue",
      label: "Curate Queue by Mood",
      prompt: "Curate my Up Next queue with 6 cohesive tracks matching the current track's mood."
    },
    {
      id: "theme_eq",
      label: "Theme & EQ Preset",
      prompt: "Switch to a fitting theme and adjust the 10-band EQ preset for warm late-night acoustic listening."
    },
    {
      id: "inspect_ui",
      label: "Inspect UI Tree",
      prompt: "Inspect the live UI tree and summarize the active view, playback state, and interactive controls."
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
    'UltraFastYT.exe ai run "Curate a late-night jazz queue"',
    "UltraFastYT.exe ai status",
    "UltraFastYT.exe mcp"
  ].join("\n");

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
      .replace(/`([^`\n]+)`/g, '<code class="rytm-ai-inline-code">$1</code>')
      .replace(/\n/g, "<br>");
  }

  function formatStepSummary(step) {
    if (!step || typeof step !== "object") return "";
    const detail = step.detail ?? step.summary ?? step.message ?? step.text ?? step.error ?? step.result ?? step.output ?? step.args ?? step.input;
    if (detail === undefined || detail === null || detail === "") return "";
    if (typeof detail === "string") return detail;
    try {
      const json = JSON.stringify(detail);
      return json.length > 180 ? `${json.slice(0, 177)}...` : json;
    } catch (_) {
      return String(detail);
    }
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

  async function apiCall(method, path, body) {
    if (RYTM.api && typeof RYTM.api.request === "function") {
      return RYTM.api.request(method, path, body);
    }
    const baseUrl = (RYTM.api && RYTM.api.baseUrl) || "";
    const headers = {};
    const token = resolveApiToken();
    if (token) headers["X-Rytm-Token"] = token;
    if (body !== undefined) headers["Content-Type"] = "application/json";
    const res = await fetch(`${baseUrl}${path}`, {
      method,
      headers,
      body: body !== undefined ? JSON.stringify(body) : undefined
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

  function injectStyles() {
    if (document.getElementById(STYLE_ID)) return;
    const style = document.createElement("style");
    style.id = STYLE_ID;
    style.textContent = `
      .rytm-ai-drawer {
        position: fixed;
        top: var(--titlebar-h, 44px);
        right: 0;
        bottom: var(--dock-h, 72px);
        width: min(440px, 100vw);
        z-index: 36;
        background: var(--bg-elevated, #15171c);
        color: var(--text-primary, #f0f2f5);
        border-left: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        box-shadow: -12px 0 34px rgba(0, 0, 0, 0.28);
        display: flex;
        flex-direction: column;
        transform: translateX(100%);
        visibility: hidden;
        transition: transform 0.22s cubic-bezier(0.22, 1, 0.36, 1), visibility 0.22s linear;
        font-family: var(--font-sans, system-ui, sans-serif);
      }

      .rytm-ai-drawer.open {
        transform: translateX(0);
        visibility: visible;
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
        max-width: 170px;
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

      .rytm-ai-steps {
        display: flex;
        flex-direction: column;
        gap: 5px;
        margin: 2px 0;
        padding-left: 8px;
        border-left: 2px solid var(--border-subtle, var(--border-hairline, #252832));
      }

      .rytm-ai-step {
        display: flex;
        flex-direction: column;
        gap: 2px;
        padding: 5px 8px;
        border-radius: var(--radius-sm, 4px);
        background: var(--bg-well, var(--bg-elevated, #0e0f12));
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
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
        resize: vertical;
        padding: 8px 10px;
        border-radius: var(--radius-md, 4px);
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        background: var(--bg-well, var(--bg-card, #0e0f12));
        color: var(--text-primary, #f0f2f5);
        font-family: inherit;
        font-size: 12.5px;
        line-height: 1.45;
        outline: none;
      }

      .rytm-ai-textarea:focus {
        border-color: var(--accent-luminous, #e5a94c);
      }

      .rytm-ai-composer-bar {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 8px;
      }

      .rytm-ai-hint {
        font-size: 10.5px;
        color: var(--text-muted, #828a9b);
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
        outline: none;
      }

      .rytm-ai-input:focus,
      .rytm-ai-select:focus {
        border-color: var(--accent-luminous, #e5a94c);
      }

      .rytm-ai-btn-row {
        display: flex;
        flex-wrap: wrap;
        gap: 6px;
      }

      .rytm-ai-feedback {
        font-size: 11.5px;
        padding: 6px 8px;
        border-radius: var(--radius-sm, 4px);
        background: var(--bg-well, var(--bg-elevated, #0e0f12));
        border: 1px solid var(--border-subtle, var(--border-hairline, #252832));
        color: var(--text-secondary, #a1a8b8);
      }

      .rytm-ai-feedback.ok {
        color: var(--accent-secondary, #4cc9a0);
      }

      .rytm-ai-feedback.error {
        color: var(--danger, #f0606d);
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
      this.activeTab = "chat";
      this.activeMcpTab = "claude";
      this.messages = [];
      this.activeRun = null;
      this.sending = false;
      this.config = null;
      this.configLoaded = false;
      this.providerFeedback = null;
      this.escapeBound = false;
      this.globalBindingsBound = false;
      this.selectedProvider = "openai_oauth";
      this.previewConfig = {
        provider: "openai_oauth",
        model: "gpt-5.4",
        base_url: "",
        oauth_client_id: "",
        connected: false,
        has_credentials: false
      };
    }

    mount(targetParent) {
      injectStyles();
      const existing = document.getElementById(DRAWER_ID);
      if (existing) {
        this.drawer = existing;
        return existing;
      }

      const drawer = document.createElement("aside");
      drawer.id = DRAWER_ID;
      drawer.className = "rytm-ai-drawer";
      drawer.setAttribute("aria-label", "AI Copilot");
      drawer.setAttribute("aria-hidden", "true");
      drawer.innerHTML = this.buildShellHtml();

      const host = targetParent || document.body;
      host.appendChild(drawer);
      this.drawer = drawer;
      this.bindEvents();
      this.syncProviderFormFromSelection();
      this.renderMessages();
      this.renderMcpSnippet();
      this.refreshConfig({ silent: true });
      return drawer;
    }

    buildShellHtml() {
      const chipsHtml = QUICK_CHIPS.map(
        (c) => `<button class="rytm-ai-chip" type="button" data-ai-chip="${escapeAttr(c.id)}">${escapeHtml(c.label)}</button>`
      ).join("");

      const providerOptionsHtml = PROVIDERS.map(
        (p) => `<option value="${escapeAttr(p.id)}">${escapeHtml(p.label)}</option>`
      ).join("");

      return `
        <div class="rytm-ai-header">
          <div class="rytm-ai-title-wrap">
            <span class="rytm-ai-orb" aria-hidden="true">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                <path d="M12 3l2.2 5.8L20 11l-5.8 2.2L12 19l-2.2-5.8L4 11l5.8-2.2Z"/>
              </svg>
            </span>
            <span class="rytm-ai-title">AI Copilot</span>
          </div>
          <div style="display:flex;align-items:center;gap:6px;min-width:0">
            <span class="rytm-ai-status-badge" id="rytmAiStatusBadge" data-state="idle">
              <span class="rytm-ai-status-dot"></span>
              <span id="rytmAiStatusText">Checking…</span>
            </span>
            <button class="tb-icon-btn" id="rytmAiCloseBtn" type="button" aria-label="Close AI Copilot" title="Close">
              <svg width="14" height="14" viewBox="0 0 24 24" stroke="currentColor" stroke-width="2">
                <line x1="6" y1="6" x2="18" y2="18"/><line x1="18" y1="6" x2="6" y2="18"/>
              </svg>
            </button>
          </div>
        </div>

        <div class="rytm-ai-tabs" role="tablist" aria-label="AI Copilot Tabs">
          <button class="rytm-ai-tab-btn active" type="button" role="tab" aria-selected="true" data-ai-tab="chat">
            Chat &amp; Automation
          </button>
          <button class="rytm-ai-tab-btn" type="button" role="tab" aria-selected="false" data-ai-tab="providers">
            Providers &amp; MCP Setup
          </button>
        </div>

        <section class="rytm-ai-panel active" id="rytmAiTabChat" role="tabpanel">
          <div class="rytm-ai-chips">${chipsHtml}</div>
          <div class="rytm-ai-feed" id="rytmAiFeed"></div>
          <div class="rytm-ai-composer">
            <textarea
              class="rytm-ai-textarea"
              id="rytmAiPromptInput"
              placeholder="Ask AI to curate queues, build playlists, tune EQ, or drive the UI..."
              rows="2"
            ></textarea>
            <div class="rytm-ai-composer-bar">
              <span class="rytm-ai-hint">Enter to send · Shift+Enter newline</span>
              <div class="rytm-ai-composer-actions">
                <button class="btn btn-sm" id="rytmAiClearChatBtn" type="button">Clear</button>
                <button class="btn btn-accent btn-sm" id="rytmAiSendBtn" type="button">Send</button>
              </div>
            </div>
          </div>
        </section>

        <section class="rytm-ai-panel" id="rytmAiTabProviders" role="tabpanel">
          <div class="rytm-ai-settings-scroll">
            <div class="rytm-ai-card">
              <div class="rytm-ai-card-head">
                <span class="rytm-ai-card-title">Model Provider &amp; Credentials</span>
                <button class="btn btn-sm" id="rytmAiRefreshCfgBtn" type="button">Refresh</button>
              </div>

              <div class="rytm-ai-field">
                <label class="rytm-ai-label" for="rytmAiProviderSelect">Provider</label>
                <select class="rytm-ai-select" id="rytmAiProviderSelect">${providerOptionsHtml}</select>
              </div>

              <div class="rytm-ai-hint" id="rytmAiProviderHint"></div>

              <div class="rytm-ai-field">
                <label class="rytm-ai-label" for="rytmAiModelInput">Model</label>
                <input class="rytm-ai-input" id="rytmAiModelInput" type="text" autocomplete="off" placeholder="gpt-5.4">
              </div>

              <div class="rytm-ai-field">
                <label class="rytm-ai-label" for="rytmAiBaseUrlInput">Base URL (optional)</label>
                <input class="rytm-ai-input" id="rytmAiBaseUrlInput" type="url" autocomplete="off" placeholder="https://api.openai.com/v1">
              </div>

              <div class="rytm-ai-field" id="rytmAiOAuthClientIdField">
                <label class="rytm-ai-label" for="rytmAiOAuthClientIdInput">OAuth Client ID (optional)</label>
                <input class="rytm-ai-input" id="rytmAiOAuthClientIdInput" type="text" autocomplete="off" placeholder="app_... / client_id">
              </div>

              <div class="rytm-ai-field" id="rytmAiApiKeyField">
                <label class="rytm-ai-label" for="rytmAiApiKeyInput">API Key</label>
                <input class="rytm-ai-input" id="rytmAiApiKeyInput" type="password" autocomplete="off" placeholder="sk-...">
              </div>

              <div class="rytm-ai-btn-row">
                <button class="btn btn-accent btn-sm" id="rytmAiOAuthBtn" type="button">Connect OpenAI / OAuth (PKCE)</button>
                <button class="btn btn-accent btn-sm" id="rytmAiSaveCredsBtn" type="button">Save API Key</button>
                <button class="btn btn-sm" id="rytmAiSaveConfigBtn" type="button">Save Config</button>
                <button class="btn btn-sm" id="rytmAiClearCredsBtn" type="button">Clear Credentials</button>
              </div>

              <div class="rytm-ai-feedback hidden" id="rytmAiProviderFeedback"></div>
            </div>

            <div class="rytm-ai-card">
              <div class="rytm-ai-card-head">
                <span class="rytm-ai-card-title">MCP &amp; CLI Setup</span>
                <button class="btn btn-sm" id="rytmAiCopyMcpBtn" type="button">Copy</button>
              </div>
              <div class="rytm-ai-hint">
                Connect Claude Desktop, Cursor, VS Code, or Codex directly to UltraFastYT via stdio MCP or CLI.
              </div>
              <div class="rytm-ai-mcp-tabs">
                <button class="rytm-ai-chip" type="button" data-mcp-tab="claude">Claude / Cursor</button>
                <button class="rytm-ai-chip" type="button" data-mcp-tab="vscode">VS Code</button>
                <button class="rytm-ai-chip" type="button" data-mcp-tab="codex">Codex &amp; CLI</button>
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
          if (chip) this.sendPrompt(chip.prompt);
        });
      });

      const promptInput = this.drawer.querySelector("#rytmAiPromptInput");
      if (promptInput) {
        promptInput.addEventListener("keydown", (e) => {
          if (e.isComposing) return;
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            this.submitFromInput();
          }
        });
      }

      this.drawer.querySelector("#rytmAiSendBtn")?.addEventListener("click", () => this.submitFromInput());
      this.drawer.querySelector("#rytmAiClearChatBtn")?.addEventListener("click", () => {
        if (this.sending) return;
        this.messages = [];
        this.activeRun = null;
        this.renderMessages();
      });

      const providerSel = this.drawer.querySelector("#rytmAiProviderSelect");
      if (providerSel) {
        providerSel.addEventListener("change", () => {
          this.selectedProvider = providerSel.value;
          this.syncProviderFormFromSelection({ resetDefaults: true });
        });
      }

      this.drawer.querySelector("#rytmAiRefreshCfgBtn")?.addEventListener("click", () => this.refreshConfig({ silent: false }));
      this.drawer.querySelector("#rytmAiOAuthBtn")?.addEventListener("click", () => this.startOAuth());
      this.drawer.querySelector("#rytmAiSaveCredsBtn")?.addEventListener("click", () => this.saveCredentials());
      this.drawer.querySelector("#rytmAiSaveConfigBtn")?.addEventListener("click", () => this.saveConfig());
      this.drawer.querySelector("#rytmAiClearCredsBtn")?.addEventListener("click", () => this.clearCredentials());

      this.drawer.querySelectorAll("[data-mcp-tab]").forEach((btn) => {
        btn.addEventListener("click", () => {
          this.activeMcpTab = btn.dataset.mcpTab || "claude";
          this.renderMcpSnippet();
        });
      });

      this.drawer.querySelector("#rytmAiCopyMcpBtn")?.addEventListener("click", async () => {
        const text = this.getMcpSnippetText();
        const btn = this.drawer.querySelector("#rytmAiCopyMcpBtn");
        try {
          await copyToClipboard(text);
          if (btn) {
            btn.textContent = "Copied!";
            setTimeout(() => {
              if (btn) btn.textContent = "Copy";
            }, 1500);
          }
        } catch (_) {
          this.showProviderFeedback("error", "Clipboard access unavailable.");
        }
      });

      if (!this.escapeBound) {
        this.escapeBound = true;
        document.addEventListener("keydown", (e) => {
          if (e.key === "Escape" && this.isOpen()) {
            this.close();
          }
        });
      }
    }

    initGlobalBindings() {
      if (this.globalBindingsBound) return;
      this.globalBindingsBound = true;

      // Capture phase prevents double-toggling when another script also binds #aiCopilotBtn or Ctrl+J.
      document.addEventListener(
        "click",
        (e) => {
          const btn = e.target && typeof e.target.closest === "function" ? e.target.closest("#aiCopilotBtn") : null;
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

    isOpen() {
      return Boolean(this.drawer && this.drawer.classList.contains("open"));
    }

    open() {
      this.mount();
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
    }

    close() {
      if (!this.drawer) return;
      this.drawer.classList.remove("open");
      this.drawer.setAttribute("aria-hidden", "true");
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

    syncProviderFormFromSelection({ resetDefaults = false } = {}) {
      if (!this.drawer) return;
      const meta = PROVIDERS.find((p) => p.id === this.selectedProvider) || PROVIDERS[0];
      const sel = this.drawer.querySelector("#rytmAiProviderSelect");
      const modelInput = this.drawer.querySelector("#rytmAiModelInput");
      const baseUrlInput = this.drawer.querySelector("#rytmAiBaseUrlInput");
      const oauthClientIdField = this.drawer.querySelector("#rytmAiOAuthClientIdField");
      const oauthClientIdInput = this.drawer.querySelector("#rytmAiOAuthClientIdInput");
      const hintEl = this.drawer.querySelector("#rytmAiProviderHint");
      const oauthBtn = this.drawer.querySelector("#rytmAiOAuthBtn");
      const apiKeyField = this.drawer.querySelector("#rytmAiApiKeyField");
      const saveCredsBtn = this.drawer.querySelector("#rytmAiSaveCredsBtn");

      const matchesLoaded = Boolean(this.config && this.config.provider === meta.id);

      if (sel && sel.value !== meta.id) sel.value = meta.id;
      if (modelInput) {
        modelInput.placeholder = meta.defaultModel || "model-id";
        if (resetDefaults) {
          modelInput.value = matchesLoaded && this.config.model ? this.config.model : (meta.defaultModel || "");
        } else if (!modelInput.value && matchesLoaded && this.config.model) {
          modelInput.value = this.config.model;
        }
      }
      if (baseUrlInput) {
        baseUrlInput.placeholder = meta.defaultBaseUrl || "https://api.example.com/v1";
        if (resetDefaults) {
          baseUrlInput.value = matchesLoaded && this.config.base_url
            ? this.config.base_url
            : (meta.needsBaseUrl ? (meta.defaultBaseUrl || "") : "");
        }
      }
      if (oauthClientIdInput && resetDefaults) {
        oauthClientIdInput.value = matchesLoaded && this.config.oauth_client_id ? this.config.oauth_client_id : "";
      }
      if (hintEl) hintEl.textContent = meta.hint;
      if (oauthClientIdField) oauthClientIdField.style.display = meta.id === "openai_oauth" ? "" : "none";
      if (oauthBtn) oauthBtn.style.display = meta.id === "openai_oauth" || meta.id === "openrouter" ? "" : "none";
      if (apiKeyField) apiKeyField.style.display = meta.id === "openai_oauth" ? "none" : "";
      if (saveCredsBtn) saveCredsBtn.style.display = meta.id === "openai_oauth" || meta.id === "ollama" ? "none" : "";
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
      if (text) text.textContent = label || "Not Configured";
    }

    showProviderFeedback(level, message) {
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
        const meta = PROVIDERS.find((item) => item.id === p.provider);
        this.selectedProvider = p.provider || "openai_oauth";
        if (this.drawer) {
          const modelInput = this.drawer.querySelector("#rytmAiModelInput");
          const baseUrlInput = this.drawer.querySelector("#rytmAiBaseUrlInput");
          const oauthClientIdInput = this.drawer.querySelector("#rytmAiOAuthClientIdInput");
          if (modelInput) modelInput.value = p.model || meta?.defaultModel || "";
          if (baseUrlInput) baseUrlInput.value = p.base_url || "";
          if (oauthClientIdInput) oauthClientIdInput.value = p.oauth_client_id || "";
        }
        this.syncProviderFormFromSelection();
        this.updateStatusBadge(p.has_credentials ? "connected" : "warning", p.has_credentials ? `Preview · ${p.provider}` : "Preview Mode");
        return;
      }

      const provider = cfg.provider || cfg.active_provider || "openai_oauth";
      const meta = PROVIDERS.find((p) => p.id === provider);
      const model = cfg.model || meta?.defaultModel || "";
      const baseUrl = cfg.base_url || "";
      const oauthClientId = cfg.oauth_client_id || "";
      const connected = Boolean(
        cfg.connected ||
          cfg.authenticated ||
          cfg.has_credentials ||
          cfg.api_key_set ||
          cfg.oauth_connected ||
          provider === "ollama"
      );

      this.selectedProvider = provider;
      if (this.drawer) {
        const modelInput = this.drawer.querySelector("#rytmAiModelInput");
        const baseUrlInput = this.drawer.querySelector("#rytmAiBaseUrlInput");
        const oauthClientIdInput = this.drawer.querySelector("#rytmAiOAuthClientIdInput");
        if (modelInput) modelInput.value = model;
        if (baseUrlInput) baseUrlInput.value = baseUrl;
        if (oauthClientIdInput) oauthClientIdInput.value = oauthClientId;
      }
      this.syncProviderFormFromSelection();

      const providerMeta = PROVIDERS.find((p) => p.id === provider);
      const shortName = providerMeta ? providerMeta.id : provider;
      if (connected) {
        this.updateStatusBadge("connected", model ? `${shortName} · ${model}` : `${shortName} · Ready`);
      } else {
        this.updateStatusBadge("warning", `${shortName} · Setup Needed`);
      }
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
        if (!silent) this.showProviderFeedback("ok", "Configuration synced.");
        return res;
      } catch (err) {
        this.configLoaded = true;
        this.updateStatusBadge("warning", "Offline / Unconfigured");
        if (!silent) {
          this.showProviderFeedback("error", err && err.message ? err.message : "Could not load /api/ai/config");
        }
        return null;
      }
    }

    readProviderFormPayload() {
      const provider = this.drawer?.querySelector("#rytmAiProviderSelect")?.value || this.selectedProvider;
      const meta = PROVIDERS.find((p) => p.id === provider);
      const rawModel = (this.drawer?.querySelector("#rytmAiModelInput")?.value || "").trim();
      const rawBaseUrl = (this.drawer?.querySelector("#rytmAiBaseUrlInput")?.value || "").trim();
      const apiKey = (this.drawer?.querySelector("#rytmAiApiKeyInput")?.value || "").trim();
      const oauthClientId = (this.drawer?.querySelector("#rytmAiOAuthClientIdInput")?.value || "").trim();
      const model = rawModel || meta?.defaultModel || "";
      const baseUrl = rawBaseUrl || (provider === "custom_openai_compatible" ? (meta?.defaultBaseUrl || "") : "");
      return {
        provider,
        model,
        base_url: baseUrl || null,
        api_key: apiKey || null,
        oauth_client_id: oauthClientId || null
      };
    }

    buildConfigPayload(formPayload) {
      const body = {
        provider: formPayload.provider,
        model: formPayload.model,
        base_url: formPayload.base_url
      };
      if (formPayload.oauth_client_id) {
        body.oauth_client_id = formPayload.oauth_client_id;
      }
      return body;
    }

    async startOAuth() {
      const payload = this.readProviderFormPayload();
      const targetProvider = payload.provider === "openrouter" ? "openrouter" : "openai_oauth";
      if (isPreviewMode()) {
        this.previewConfig = {
          ...this.previewConfig,
          provider: targetProvider,
          model: payload.model || "gpt-5.4",
          ...(payload.oauth_client_id ? { oauth_client_id: payload.oauth_client_id } : {}),
          has_credentials: true,
          connected: true
        };
        this.applyConfig(this.previewConfig, { preview: true });
        this.showProviderFeedback("ok", "Preview mode: simulated OAuth PKCE session.");
        return;
      }
      this.showProviderFeedback("", "Starting OAuth (PKCE) flow…");
      try {
        const oauthBody = {
          provider: targetProvider,
          model: payload.model || undefined
        };
        if (payload.oauth_client_id) {
          oauthBody.oauth_client_id = payload.oauth_client_id;
        }
        const res = await apiCall("POST", "/api/ai/oauth/start", oauthBody);
        const authUrl = res && (res.auth_url || res.url);
        if (authUrl) {
          try { window.open(authUrl, "_blank", "noopener"); } catch (_) {}
          this.showProviderFeedback("ok", "Browser sign-in opened. Complete OAuth to finish connecting.");
        } else {
          this.showProviderFeedback("ok", (res && res.message) || "OAuth PKCE flow started.");
        }
        await this.refreshConfig({ silent: true });
      } catch (err) {
        this.showProviderFeedback("error", err && err.message ? err.message : "OAuth start failed.");
      }
    }

    async saveConfig() {
      const payload = this.readProviderFormPayload();
      const meta = PROVIDERS.find((p) => p.id === payload.provider);
      if (payload.provider === "custom_openai_compatible" && !payload.base_url) {
        this.showProviderFeedback("error", "Enter a Base URL for custom OpenAI-compatible provider.");
        return;
      }
      if (isPreviewMode()) {
        this.previewConfig = {
          ...this.previewConfig,
          provider: payload.provider,
          model: payload.model || meta?.defaultModel || "",
          base_url: payload.base_url || "",
          ...(payload.oauth_client_id ? { oauth_client_id: payload.oauth_client_id } : {}),
          has_credentials: Boolean(this.previewConfig.has_credentials || payload.api_key || !meta?.needsKey),
          connected: Boolean(this.previewConfig.connected || payload.api_key || !meta?.needsKey)
        };
        this.applyConfig(this.previewConfig, { preview: true });
        this.showProviderFeedback("ok", "Preview mode: configuration saved locally.");
        return;
      }
      try {
        const configBody = this.buildConfigPayload(payload);
        await apiCall("PUT", "/api/ai/config", configBody);
        if (payload.api_key) {
          await apiCall("POST", "/api/ai/credentials", {
            ...configBody,
            api_key: payload.api_key
          });
          const keyInput = this.drawer?.querySelector("#rytmAiApiKeyInput");
          if (keyInput) keyInput.value = "";
        }
        this.showProviderFeedback("ok", "Configuration saved.");
        await this.refreshConfig({ silent: true });
      } catch (err) {
        this.showProviderFeedback("error", err && err.message ? err.message : "Failed to save configuration.");
      }
    }

    async saveCredentials() {
      const payload = this.readProviderFormPayload();
      const meta = PROVIDERS.find((p) => p.id === payload.provider);
      if (payload.provider === "custom_openai_compatible" && !payload.base_url) {
        this.showProviderFeedback("error", "Enter a Base URL for custom OpenAI-compatible provider.");
        return;
      }
      if (meta && meta.needsKey && !payload.api_key && !this.config?.has_credentials) {
        this.showProviderFeedback("error", "Enter an API key for this provider before saving.");
        return;
      }
      if (isPreviewMode()) {
        this.previewConfig = {
          ...this.previewConfig,
          provider: payload.provider,
          model: payload.model || meta?.defaultModel || "",
          base_url: payload.base_url || "",
          ...(payload.oauth_client_id ? { oauth_client_id: payload.oauth_client_id } : {}),
          has_credentials: true,
          connected: true
        };
        this.applyConfig(this.previewConfig, { preview: true });
        this.showProviderFeedback("ok", "Preview mode: credentials saved locally.");
        return;
      }
      try {
        const configBody = this.buildConfigPayload(payload);
        await apiCall("PUT", "/api/ai/config", configBody);
        if (payload.api_key || !meta?.needsKey) {
          const credBody = { ...configBody };
          if (payload.api_key) credBody.api_key = payload.api_key;
          await apiCall("POST", "/api/ai/credentials", credBody);
        }
        const keyInput = this.drawer?.querySelector("#rytmAiApiKeyInput");
        if (keyInput) keyInput.value = "";
        this.showProviderFeedback("ok", payload.api_key ? "Credentials saved." : "Configuration saved.");
        await this.refreshConfig({ silent: true });
      } catch (err) {
        this.showProviderFeedback("error", err && err.message ? err.message : "Failed to save credentials.");
      }
    }

    async clearCredentials() {
      if (isPreviewMode()) {
        this.previewConfig = { ...this.previewConfig, has_credentials: false, connected: false };
        this.applyConfig(this.previewConfig, { preview: true });
        this.showProviderFeedback("ok", "Preview mode: credentials cleared.");
        return;
      }
      try {
        await apiCall("DELETE", "/api/ai/credentials");
        const keyInput = this.drawer?.querySelector("#rytmAiApiKeyInput");
        if (keyInput) keyInput.value = "";
        this.showProviderFeedback("ok", "Credentials cleared.");
        await this.refreshConfig({ silent: true });
      } catch (err) {
        this.showProviderFeedback("error", err && err.message ? err.message : "Failed to clear credentials.");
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
      const tool = raw.tool || raw.name || raw.tool_name || raw.kind || raw.type || "step";
      const rawStatus = String(raw.status || raw.state || (raw.error ? "error" : "ok")).toLowerCase();
      let status = "running";
      if (rawStatus === "error" || rawStatus === "failed") status = "error";
      else if (rawStatus === "ok" || rawStatus === "done" || rawStatus === "completed" || rawStatus === "success") status = "ok";
      else if (raw.result !== undefined || raw.output !== undefined) status = "ok";
      return {
        id: raw.step_id || raw.call_id || raw.id || null,
        tool: String(tool),
        status,
        detail: formatStepSummary(raw)
      };
    }

    onAiStep(step) {
      if (!this.drawer) this.mount();
      if (step && step.kind === "oauth_connected") {
        this.showProviderFeedback("ok", "OAuth connected!");
        Promise.resolve(this.refreshConfig({ silent: false }))
          .then(() => {
            this.showProviderFeedback("ok", "OAuth connected!");
            const provider = step.provider || this.config?.provider || this.selectedProvider || "openai_oauth";
            const model = step.model || this.config?.model || "";
            if (!this.configLoaded || !this.config?.connected) {
              this.updateStatusBadge("connected", model ? `${provider} · ${model}` : `${provider} · Connected`);
            }
          })
          .catch(() => {});
        return;
      }
      const norm = this.normalizeStep(step);
      if (!norm) return;

      let targetMsg = this.activeRun;
      if (!targetMsg) {
        targetMsg = {
          id: `run_${Date.now()}`,
          role: "assistant",
          text: "",
          steps: [],
          pending: true,
          error: null
        };
        this.messages.push(targetMsg);
        this.activeRun = targetMsg;
      }

      if (norm.id) {
        const idx = targetMsg.steps.findIndex((s) => s.id === norm.id);
        if (idx >= 0) {
          targetMsg.steps[idx] = norm;
        } else {
          targetMsg.steps.push(norm);
        }
      } else {
        targetMsg.steps.push(norm);
      }
      this.renderMessages();
    }

    async sendPrompt(prompt) {
      const clean = String(prompt || "").trim();
      if (!clean || this.sending) return;

      this.open();
      this.switchTab("chat");
      this.sending = true;
      this.updateComposerDisabled(true);

      this.messages.push({ id: `u_${Date.now()}`, role: "user", text: clean, steps: [] });
      const assistantMsg = {
        id: `a_${Date.now()}`,
        role: "assistant",
        text: "",
        steps: [],
        pending: true,
        error: null
      };
      this.messages.push(assistantMsg);
      this.activeRun = assistantMsg;
      this.renderMessages();

      const uiSnapshot =
        RYTM.domBridge && typeof RYTM.domBridge.snapshot === "function"
          ? RYTM.domBridge.snapshot({ maxElements: 120 })
          : null;

      if (isPreviewMode()) {
        const previewStep = {
          id: `prev_${Date.now()}`,
          tool: "ui_snapshot",
          status: "ok",
          detail: uiSnapshot
            ? `axis=${uiSnapshot.axis}, view=${uiSnapshot.view}, elements=${uiSnapshot.elements.length}`
            : "domBridge not loaded"
        };
        assistantMsg.steps.push(previewStep);
        assistantMsg.pending = false;
        assistantMsg.text = [
          "Running in preview mode (no live Rust backend attached).",
          uiSnapshot
            ? `Inspected UI tree: axis \`${uiSnapshot.axis}\`, view \`${uiSnapshot.view}\`, ${uiSnapshot.elements.length} visible interactive controls.`
            : "DOM bridge is not attached."
        ].join("\n");
        this.activeRun = null;
        this.sending = false;
        this.updateComposerDisabled(false);
        this.renderMessages();
        return assistantMsg;
      }

      try {
        const res = await apiCall("POST", "/api/ai/run", {
          prompt: clean,
          snapshot: uiSnapshot,
          provider: this.selectedProvider || undefined
        });

        const returnedSteps = Array.isArray(res && res.steps)
          ? res.steps
          : Array.isArray(res && res.tool_calls)
            ? res.tool_calls
            : [];

        if (returnedSteps.length) {
          for (const rawStep of returnedSteps) {
            const norm = this.normalizeStep(rawStep);
            if (!norm) continue;
            const existingIdx = norm.id ? assistantMsg.steps.findIndex((s) => s.id === norm.id) : -1;
            if (existingIdx >= 0) assistantMsg.steps[existingIdx] = norm;
            else if (!assistantMsg.steps.some((s) => s.tool === norm.tool && s.detail === norm.detail)) {
              assistantMsg.steps.push(norm);
            }
          }
        }

        const replyText =
          (res && (res.reply || res.message || res.answer || res.text || res.output)) ||
          (res && Object.keys(res).length === 0
            ? "Backend AI endpoint returned an empty response."
            : "Completed.");
        assistantMsg.text = String(replyText);
      } catch (err) {
        assistantMsg.error = err && err.message ? err.message : "AI request failed.";
      } finally {
        assistantMsg.pending = false;
        if (this.activeRun === assistantMsg) this.activeRun = null;
        this.sending = false;
        this.updateComposerDisabled(false);
        this.renderMessages();
      }
      return assistantMsg;
    }

    updateComposerDisabled(disabled) {
      if (!this.drawer) return;
      const sendBtn = this.drawer.querySelector("#rytmAiSendBtn");
      if (sendBtn) {
        sendBtn.disabled = Boolean(disabled);
        sendBtn.textContent = disabled ? "Running…" : "Send";
      }
    }

    renderMessages() {
      if (!this.drawer) return;
      const feed = this.drawer.querySelector("#rytmAiFeed");
      if (!feed) return;

      if (!this.messages.length) {
        feed.innerHTML = `
          <div class="rytm-ai-empty">
            <div class="rytm-ai-empty-title">UltraFastYT AI Copilot</div>
            <div class="rytm-ai-empty-desc">
              Ask me to create YouTube or local playlists, curate your queue by mood, switch themes or EQ presets, or inspect and drive any control in the UI.
            </div>
          </div>
        `;
        return;
      }

      feed.innerHTML = this.messages
        .map((msg) => {
          if (msg.role === "user") {
            return `
              <div class="rytm-ai-msg user">
                <div class="rytm-ai-msg-role"><span>You</span></div>
                <div class="rytm-ai-msg-body">${formatRichText(msg.text)}</div>
              </div>
            `;
          }

          const stepsHtml = msg.steps && msg.steps.length
            ? `<div class="rytm-ai-steps">${msg.steps
                .map(
                  (s) => `
                    <div class="rytm-ai-step">
                      <div class="rytm-ai-step-head">
                        <span class="rytm-ai-tool-name">${escapeHtml(s.tool)}</span>
                        <span class="rytm-ai-step-status ${escapeAttr(s.status)}">${escapeHtml(s.status)}</span>
                      </div>
                      ${s.detail ? `<div class="rytm-ai-step-detail">${escapeHtml(s.detail)}</div>` : ""}
                    </div>
                  `
                )
                .join("")}</div>`
            : "";

          const statusHtml = msg.pending
            ? `<span class="rytm-ai-running-pill"><span class="rytm-ai-pulse"></span><span>Working…</span></span>`
            : "";

          const bodyHtml = msg.text ? `<div class="rytm-ai-msg-body">${formatRichText(msg.text)}</div>` : "";
          const errHtml = msg.error ? `<div class="rytm-ai-msg-error">${escapeHtml(msg.error)}</div>` : "";

          return `
            <div class="rytm-ai-msg assistant">
              <div class="rytm-ai-msg-role">
                <span>Copilot</span>
                ${statusHtml}
              </div>
              ${stepsHtml}
              ${bodyHtml}
              ${errHtml}
            </div>
          `;
        })
        .join("");

      feed.scrollTop = feed.scrollHeight;
    }
  }

  RYTM.aiAgent = new AiAgentDrawer();

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", () => RYTM.aiAgent.initGlobalBindings(), { once: true });
  } else {
    RYTM.aiAgent.initGlobalBindings();
  }
})();
