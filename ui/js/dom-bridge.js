(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const STYLE_ID = "rytmDomBridgeStyles";
  const HIGHLIGHT_CLASS = "rytm-ai-highlight";
  const HIGHLIGHT_DURATION_MS = 650;
  const MAX_RECENT_REQUESTS = 50;

  const INTERACTIVE_SELECTOR = [
    "button",
    "a",
    "input",
    "select",
    "textarea",
    "summary",
    '[role="button"]',
    '[role="tab"]',
    '[role="switch"]',
    '[role="slider"]',
    '[role="option"]',
    '[role="menuitem"]',
    "[data-vid-id]",
    "[data-track-id]",
    "[data-row-track]",
    "[data-row-like]",
    "[data-row-queue]",
    "[data-row-play]",
    "[data-disc-track-id]",
    "[data-disc-mix-open]",
    "[data-pl-open]",
    "[data-home-pl-open]",
    "[data-cloud-pl-open]",
    "[data-pidx]",
    "[data-rel-id]",
    "[data-nav]",
    "[data-view]",
    "[data-yt-tab]",
    "[data-nav-target]",
    "[data-axis]",
    "[data-theme-id]",
    "[data-playlist-id]"
  ].join(", ");

  const highlightTimers = new WeakMap();
  const recentRequestIds = [];
  const recentRequestSet = new Set();

  const SENSITIVE_ELEMENT_PATTERNS = [
    "cfgytdlp",
    "cfgcookies",
    "cfginvidious",
    "customcss",
    "custom_css",
    "yt_dlp_path",
    "cookies_path",
    "invidious_url",
    "rytmaiclear",
    "rytmaisave",
    "rytmaitest",
    "rytmaioauth",
    "rytmaiapikey",
    "rytmaibaseurl",
    "rytmaiprovider",
    "rytmaimodel",
    "rytmaiconfirm",
    "rytmailegacy",
    "rytmaimcp",
    "rytmaicopymcp",
    "rytmairefreshcfg",
    "rytmaidetectollama",
    "rytmaiollama"
  ];

  const RESTRICTED_SELECTOR = [
    ".rytm-ai-settings-pane",
    ".rytm-ai-settings-scroll",
    '[data-ai-tab="settings"]',
    '[data-ai-tab-panel="settings"]',
    "#rytmAiTabProviders",
    "#rytmAiMcpCard",
    "[data-pl-del]",
    "[data-rec-hide]",
    "[data-rec-show]",
    ".toast-action",
    "#actionDialogOk",
    "#actionDialogModal",
    "#actionDialogModal button.btn-danger",
    "dialog[data-destructive-dialog]",
    'dialog.modal-card[aria-labelledby="trackActionDialogTitle"]'
  ].join(", ");

  function matchesSensitivePattern(raw) {
    if (!raw) return false;
    const norm = String(raw).toLowerCase();
    return SENSITIVE_ELEMENT_PATTERNS.some((pat) => norm.includes(pat));
  }

  function isRestrictedSensitiveElement(el) {
    if (!el || el.nodeType !== 1) return false;
    if (typeof el.matches === "function" && el.matches(RESTRICTED_SELECTOR)) return true;
    if (typeof el.closest === "function" && el.closest(RESTRICTED_SELECTOR)) return true;
    const candidates = [el];
    const closestCtrl = typeof el.closest === "function"
      ? el.closest("input, textarea, select, button")
      : null;
    if (closestCtrl && closestCtrl !== el) candidates.push(closestCtrl);

    for (const node of candidates) {
      if (node.readOnly || (typeof node.hasAttribute === "function" && node.hasAttribute("readonly"))) {
        return true;
      }
      if (node.tagName && node.tagName.toLowerCase() === "input") {
        const inputType = (node.getAttribute("type") || "text").toLowerCase();
        if (inputType === "password") return true;
      }
      if (
        matchesSensitivePattern(node.id)
        || matchesSensitivePattern(node.getAttribute("name"))
        || matchesSensitivePattern(node.getAttribute("aria-label"))
        || matchesSensitivePattern(node.getAttribute("for"))
      ) {
        return true;
      }
      if (node.dataset) {
        for (const [k, v] of Object.entries(node.dataset)) {
          if (k === "aiRef") continue;
          if (matchesSensitivePattern(k) || matchesSensitivePattern(v)) return true;
        }
      }
    }
    return false;
  }

  function ensureStyles() {
    if (document.getElementById(STYLE_ID)) return;
    const style = document.createElement("style");
    style.id = STYLE_ID;
    style.textContent = `
      .${HIGHLIGHT_CLASS} {
        outline: 2px solid var(--accent-luminous, #4b7be5) !important;
        outline-offset: 2px !important;
        box-shadow: 0 0 0 3px var(--accent-luminous, #4b7be5) !important;
        transition: outline-color 0.18s ease, box-shadow 0.18s ease;
      }
    `;
    (document.head || document.documentElement).appendChild(style);
  }

  function flashHighlight(el) {
    if (!el || el.nodeType !== 1) return;
    ensureStyles();
    const prevTimer = highlightTimers.get(el);
    if (prevTimer) clearTimeout(prevTimer);
    el.classList.add(HIGHLIGHT_CLASS);
    const timer = setTimeout(() => {
      el.classList.remove(HIGHLIGHT_CLASS);
      highlightTimers.delete(el);
    }, HIGHLIGHT_DURATION_MS);
    highlightTimers.set(el, timer);
  }

  function nextAnimationFrame() {
    return new Promise((resolve) => {
      if (typeof requestAnimationFrame === "function") {
        requestAnimationFrame(() => resolve());
      } else {
        setTimeout(resolve, 16);
      }
    });
  }

  function normalizeText(raw, maxLen = 100) {
    const clean = String(raw ?? "").replace(/\s+/g, " ").trim();
    if (clean.length <= maxLen) return clean;
    return `${clean.slice(0, maxLen - 1)}…`;
  }

  const HIDDEN_ANCESTOR_SELECTOR = ".hidden, [hidden], .queue-drawer:not(.open), .rytm-ai-drawer:not(.open)";

  function hasHiddenAncestorWalk(el) {
    let cur = el;
    while (cur && cur.nodeType === 1) {
      const cls = cur.classList;
      if ((cls && cls.contains("hidden")) || (typeof cur.hasAttribute === "function" && cur.hasAttribute("hidden"))) {
        return true;
      }
      // Slide-over drawers hide via transform without display:none; skip closed drawers to avoid offscreen phantom refs.
      if (cls && cls.contains("queue-drawer") && !cls.contains("open")) return true;
      if (cls && cls.contains("rytm-ai-drawer") && !cls.contains("open")) return true;
      if (cur === document.body || cur === document.documentElement) break;
      cur = cur.parentElement;
    }
    return false;
  }

  function hasHiddenOrClosedAncestor(el) {
    if (typeof el.closest === "function") {
      try {
        return Boolean(el.closest(HIDDEN_ANCESTOR_SELECTOR));
      } catch (_) {}
    }
    return hasHiddenAncestorWalk(el);
  }

  function isCssNodeVisible(node, styleCache) {
    if (styleCache && styleCache.has(node)) return styleCache.get(node);
    const cs = window.getComputedStyle(node);
    const visible = cs.display !== "none" && cs.visibility !== "hidden" && cs.visibility !== "collapse";
    if (styleCache) styleCache.set(node, visible);
    return visible;
  }

  function isElementVisibleInternal(el, styleCache) {
    if (!el || !el.isConnected || el.nodeType !== 1) return false;
    if (hasHiddenOrClosedAncestor(el)) return false;
    if (typeof el.checkVisibility === "function") {
      try {
        if (!el.checkVisibility({ checkVisibilityCSS: true })) return false;
      } catch (_) {}
    }
    let cur = el;
    while (cur && cur.nodeType === 1) {
      if (!isCssNodeVisible(cur, styleCache)) return false;
      if (cur === document.body || cur === document.documentElement) break;
      cur = cur.parentElement;
    }
    const rect = el.getBoundingClientRect();
    return rect.width > 0 && rect.height > 0;
  }

  function isElementVisible(el) {
    return isElementVisibleInternal(el, null);
  }

  function getAssociatedLabel(el) {
    if (!el || !el.tagName) return null;
    if (el.id) {
      try {
        const forLabel = document.querySelector(`label[for="${CSS.escape(el.id)}"]`);
        if (forLabel) {
          const txt = normalizeText(forLabel.textContent, 80);
          if (txt) return txt;
        }
      } catch (_) {}
    }
    const parentLabel = el.closest("label");
    if (parentLabel) {
      const clone = parentLabel.cloneNode(true);
      clone.querySelectorAll("input, select, textarea").forEach((child) => child.remove());
      const txt = normalizeText(clone.textContent, 80);
      if (txt) return txt;
    }
    return null;
  }

  function getElementLabel(el) {
    return (
      normalizeText(
        el.getAttribute("aria-label") ||
          el.getAttribute("title") ||
          el.getAttribute("placeholder") ||
          getAssociatedLabel(el) ||
          "",
        100
      ) || null
    );
  }

  function getElementText(el) {
    const tag = el.tagName.toLowerCase();
    if (tag === "input") {
      const type = (el.getAttribute("type") || "text").toLowerCase();
      if (type === "button" || type === "submit" || type === "reset") {
        return normalizeText(el.value, 100);
      }
      return "";
    }
    if (tag === "textarea") return "";
    if (tag === "select") {
      const opt = el.options && el.selectedIndex >= 0 ? el.options[el.selectedIndex] : null;
      return opt ? normalizeText(opt.textContent, 100) : "";
    }
    return normalizeText(el.innerText || el.textContent || "", 100);
  }

  function getElementValue(el) {
    const tag = el.tagName.toLowerCase();
    if (tag === "input") {
      const type = (el.getAttribute("type") || "text").toLowerCase();
      if (type === "password") return el.value ? "***" : "";
      if (type === "checkbox" || type === "radio") return undefined;
      return el.value;
    }
    if (tag === "select" || tag === "textarea") {
      return el.value;
    }
    return undefined;
  }

  function getElementChecked(el) {
    const tag = el.tagName.toLowerCase();
    if (tag === "input") {
      const type = (el.getAttribute("type") || "text").toLowerCase();
      if (type === "checkbox" || type === "radio") return Boolean(el.checked);
    }
    const role = el.getAttribute("role");
    if (role === "switch" || role === "checkbox") {
      if (el.hasAttribute("aria-checked")) {
        return el.getAttribute("aria-checked") === "true";
      }
      return el.classList.contains("on");
    }
    return undefined;
  }

  function getElementDataset(el) {
    const out = {};
    if (!el.dataset) return out;
    for (const [k, v] of Object.entries(el.dataset)) {
      if (k === "aiRef") continue;
      out[k] = v;
    }
    return out;
  }

  function readActiveAxis() {
    const activeAxisBtn = document.querySelector(".axis-btn.active[data-axis]");
    if (activeAxisBtn && activeAxisBtn.dataset.axis) return activeAxisBtn.dataset.axis;
    const ytRoot = document.getElementById("youtubeAxisRoot");
    if (ytRoot && !ytRoot.classList.contains("hidden")) return "youtube";
    return "music";
  }

  function readActiveView(axis) {
    if (axis === "youtube") {
      const ytBtn = document.querySelector("#youtubeNav .nav-item.active[data-yt-tab]");
      return (ytBtn && ytBtn.dataset.ytTab) || "cinema";
    }
    const navBtn = document.querySelector("#musicNav .nav-item.active");
    if (navBtn) {
      return navBtn.dataset.view || navBtn.dataset.nav || "home";
    }
    const activePanel = document.querySelector("#musicViews .view-panel.active");
    if (activePanel && activePanel.id && activePanel.id.startsWith("view-")) {
      return activePanel.id.slice(5);
    }
    return "home";
  }

  function readNowPlaying() {
    const titleEl = document.getElementById("dockTitle");
    const artistEl = document.getElementById("dockArtist");
    const curEl = document.getElementById("dockCurTime");
    const durEl = document.getElementById("dockDurTime");
    const playIcon = document.getElementById("dockPlayIcon");
    const title = normalizeText(titleEl ? titleEl.textContent : "", 120);
    const artist = normalizeText(artistEl ? artistEl.textContent : "", 120);
    const playing = Boolean(playIcon && playIcon.querySelector("rect"));
    if (!title || title === "Select a track") {
      return null;
    }
    return {
      title,
      artist,
      currentTime: normalizeText(curEl ? curEl.textContent : "", 24) || "0:00",
      duration: normalizeText(durEl ? durEl.textContent : "", 24) || "0:00",
      playing
    };
  }

  function snapshot({ maxElements = 120 } = {}) {
    const limit = Math.max(1, Math.min(500, Number(maxElements) || 120));

    // Read pass: collect visible candidates, rects, labels, values, and text before mutating attributes.
    const wrapped = "[data-track-id], [data-row-track], [data-pl-open], [data-home-pl-open], [data-cloud-pl-open], [data-vid-id]";
    const snapshotPriority = (el) => {
      if (el.matches(".lyric-item")) return 2;
      if (el.matches("[data-track-id], [data-row-track], [data-row-like], [data-row-queue], [data-row-play], [data-vid-id], .media-card-trigger, .track-row-trigger, .thumb-like-fab, .thumb-play-fab")) {
        return 1;
      }
      return 0;
    };
    const candidates = Array.from(document.querySelectorAll(INTERACTIVE_SELECTOR))
      .filter((el) => !(el.matches(".media-card-trigger, .track-row-trigger") && el.closest(wrapped)))
      .sort((a, b) => snapshotPriority(a) - snapshotPriority(b));
    const seen = new Set();
    const styleCache = new Map();
    const elements = [];
    const refTargets = [];

    for (const el of candidates) {
      if (elements.length >= limit) break;
      if (seen.has(el)) continue;
      seen.add(el);
      if (!isElementVisibleInternal(el, styleCache)) continue;
      if (isRestrictedSensitiveElement(el)) continue;

      const refNum = elements.length + 1;
      const entry = {
        ref: refNum,
        tag: el.tagName.toLowerCase(),
        role: el.getAttribute("role") || null,
        id: el.id || null,
        label: getElementLabel(el),
        text: getElementText(el),
        disabled: Boolean(el.disabled || el.getAttribute("aria-disabled") === "true"),
        dataset: getElementDataset(el)
      };

      const value = getElementValue(el);
      if (value !== undefined) entry.value = value;
      const checked = getElementChecked(el);
      if (checked !== undefined) entry.checked = checked;

      refTargets.push(el);
      elements.push(entry);
    }

    const axis = readActiveAxis();
    const view = readActiveView(axis);
    const title = document.title || "UltraFastYT";
    const nowPlaying = readNowPlaying();

    // Write pass: clear stale refs and stamp new data-ai-ref attributes without interleaved layout reads.
    const previousRefs = document.querySelectorAll("[data-ai-ref]");
    for (let i = 0; i < previousRefs.length; i++) {
      previousRefs[i].removeAttribute("data-ai-ref");
    }
    for (let i = 0; i < refTargets.length; i++) {
      refTargets[i].setAttribute("data-ai-ref", String(i + 1));
    }

    return {
      axis,
      view,
      title,
      nowPlaying,
      elements
    };
  }

  function findByText(queryText) {
    const needle = String(queryText || "").trim().toLowerCase();
    if (!needle) return null;
    const candidates = Array.from(document.querySelectorAll(INTERACTIVE_SELECTOR)).filter(isElementVisible);
    let partial = null;
    let restrictedMatch = false;
    for (const el of candidates) {
      const haystacks = [
        getElementText(el).toLowerCase(),
        (getElementLabel(el) || "").toLowerCase()
      ].filter(Boolean);
      const exact = haystacks.some((h) => h === needle);
      const contains = !exact && haystacks.some((h) => h.includes(needle));
      if (!exact && !contains) continue;
      if (isRestrictedSensitiveElement(el)) {
        restrictedMatch = true;
        continue;
      }
      if (exact) return el;
      if (!partial) partial = el;
    }
    if (partial) return partial;
    if (restrictedMatch) {
      throw new Error("Target element is restricted for security");
    }
    return null;
  }

  function assertAllowedElement(el) {
    if (el && isRestrictedSensitiveElement(el)) {
      throw new Error("Target element is restricted for security");
    }
    return el;
  }

  function resolveElement(action) {
    if (!action || typeof action !== "object") return null;
    if (action.ref !== undefined && action.ref !== null && String(action.ref).trim() !== "") {
      let byRef = null;
      try {
        byRef = document.querySelector(`[data-ai-ref="${CSS.escape(String(action.ref))}"]`);
      } catch (_) {}
      if (byRef) return assertAllowedElement(byRef);
    }
    if (action.selector) {
      let bySel = null;
      try {
        bySel = document.querySelector(String(action.selector));
      } catch (_) {}
      if (bySel) return assertAllowedElement(bySel);
    }
    if (action.matchText || action.targetText || (action.type === "click" && action.text)) {
      return assertAllowedElement(findByText(action.matchText || action.targetText || action.text));
    }
    return null;
  }

  function setNativeInputValue(el, value) {
    const strVal = String(value ?? "");
    const proto = Object.getPrototypeOf(el);
    const desc = proto ? Object.getOwnPropertyDescriptor(proto, "value") : null;
    if (desc && typeof desc.set === "function") {
      desc.set.call(el, strVal);
    } else {
      el.value = strVal;
    }
  }

  function triggerClick(el) {
    if (typeof el.click === "function") {
      el.click();
      return;
    }
    el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, view: window }));
  }

  async function runClick(action) {
    const el = resolveElement(action);
    if (!el) throw new Error("Click target element not found");
    if (isRestrictedSensitiveElement(el)) {
      throw new Error("Target element is restricted for security");
    }
    if (el.disabled || el.getAttribute("aria-disabled") === "true") {
      throw new Error("Target element is disabled");
    }
    let target = el;
    if (el.matches(".media-card, .quick-row, .track-row, .playlist-home-card, .yt-video-card, [data-track-id], [data-row-track], [data-pl-open], [data-home-pl-open], [data-cloud-pl-open], [data-vid-id]")) {
      const innerTrigger = el.querySelector(".media-card-trigger, .track-row-trigger");
      if (innerTrigger && !innerTrigger.disabled && innerTrigger.getAttribute("aria-disabled") !== "true") {
        target = innerTrigger;
      }
    }
    if (isRestrictedSensitiveElement(target)) {
      throw new Error("Target element is restricted for security");
    }
    el.scrollIntoView({ behavior: "smooth", block: "center", inline: "nearest" });
    flashHighlight(el);
    triggerClick(target);
    return { clicked: target.tagName.toLowerCase(), id: target.id || el.id || null, ref: el.getAttribute("data-ai-ref") || null };
  }

  async function runType(action) {
    const el = resolveElement(action);
    if (!el) throw new Error("Type target element not found");
    if (isRestrictedSensitiveElement(el)) {
      throw new Error("Target element is restricted for security");
    }
    if (el.readOnly || el.hasAttribute("readonly")) {
      throw new Error("Target input is read-only");
    }
    if (el.disabled) throw new Error("Target input is disabled");
    el.scrollIntoView({ behavior: "smooth", block: "center", inline: "nearest" });
    flashHighlight(el);
    el.focus();
    const val = String(action.text ?? action.value ?? "");
    setNativeInputValue(el, val);
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    if (action.submit) {
      const enterOpts = { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true };
      el.dispatchEvent(new KeyboardEvent("keydown", enterOpts));
      el.dispatchEvent(new KeyboardEvent("keypress", enterOpts));
      el.dispatchEvent(new KeyboardEvent("keyup", enterOpts));
      if (el.form) {
        if (typeof el.form.requestSubmit === "function") el.form.requestSubmit();
        else el.form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
      }
    }
    return { typedLength: val.length, id: el.id || null, submitted: Boolean(action.submit) };
  }

  async function runSelect(action) {
    const el = resolveElement(action);
    if (!el || el.tagName.toLowerCase() !== "select") {
      throw new Error("Select element not found");
    }
    if (isRestrictedSensitiveElement(el)) {
      throw new Error("Target element is restricted for security");
    }
    if (el.disabled) throw new Error("Select element is disabled");
    el.scrollIntoView({ behavior: "smooth", block: "center", inline: "nearest" });
    flashHighlight(el);

    const desiredValue = action.value !== undefined && action.value !== null ? String(action.value) : null;
    const desiredLabel = String(action.label || action.text || desiredValue || "").trim().toLowerCase();
    const options = Array.from(el.options || []);

    let matched = desiredValue !== null ? options.find((opt) => opt.value === desiredValue) : null;
    if (!matched && desiredLabel) {
      matched = options.find((opt) => (opt.textContent || opt.label || "").trim().toLowerCase() === desiredLabel);
      if (!matched) {
        matched = options.find((opt) => (opt.textContent || opt.label || "").trim().toLowerCase().includes(desiredLabel));
      }
    }
    if (!matched) throw new Error(`Option not found in select: ${desiredValue || desiredLabel}`);

    el.value = matched.value;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    return { value: el.value, label: normalizeText(matched.textContent, 80) };
  }

  async function runScroll(action) {
    let target = document.getElementById("mainContent");
    if (action.target) {
      target = document.querySelector(String(action.target));
      if (target && isRestrictedSensitiveElement(target)) {
        throw new Error("Target element is restricted for security");
      }
    }
    if (!target) {
      target = document.scrollingElement || document.documentElement;
    }
    if (!target) throw new Error("Scroll target not found");

    if (target !== document.documentElement && target !== document.body) {
      flashHighlight(target);
    }

    if (action.top === true || action.to === "top" || action.position === "top") {
      target.scrollTo({ top: 0, behavior: "smooth" });
      return { scrolledTo: "top" };
    }
    if (typeof action.top === "number") {
      target.scrollTo({ top: action.top, behavior: "smooth" });
      return { scrolledTo: action.top };
    }
    if (action.bottom === true || action.to === "bottom" || action.position === "bottom") {
      target.scrollTo({ top: target.scrollHeight, behavior: "smooth" });
      return { scrolledTo: "bottom", scrollHeight: target.scrollHeight };
    }
    const deltaY = Number(action.deltaY ?? action.dy ?? 360) || 0;
    const deltaX = Number(action.deltaX ?? action.dx ?? 0) || 0;
    target.scrollBy({ top: deltaY, left: deltaX, behavior: "smooth" });
    return { deltaY, deltaX, scrollTop: target.scrollTop };
  }

  async function runNavigate(action) {
    const out = {};
    if (action.axis) {
      const axis = String(action.axis);
      const axisBtn = document.querySelector(`[data-axis="${CSS.escape(axis)}"]`);
      if (axisBtn) {
        assertAllowedElement(axisBtn);
        flashHighlight(axisBtn);
        triggerClick(axisBtn);
        out.axis = axis;
      } else {
        throw new Error(`Axis button not found: ${axis}`);
      }
    }

    if (action.view) {
      const view = String(action.view);
      const escaped = CSS.escape(view);
      const navSelectors = [
        `[data-nav="${escaped}"]`,
        `[data-view="${escaped}"]`,
        `[data-yt-tab="${escaped}"]`,
        `[data-nav-target="${escaped}"]`
      ];
      let navBtn = null;
      for (const sel of navSelectors) {
        const candidate = document.querySelector(sel);
        if (candidate && isElementVisible(candidate)) {
          navBtn = candidate;
          break;
        }
      }
      if (!navBtn) {
        for (const sel of navSelectors) {
          const candidate = document.querySelector(sel);
          if (candidate) {
            navBtn = candidate;
            break;
          }
        }
      }
      if (navBtn) {
        assertAllowedElement(navBtn);
        flashHighlight(navBtn);
        triggerClick(navBtn);
        out.view = view;
      } else if (RYTM.app && typeof RYTM.app.navigateView === "function") {
        RYTM.app.navigateView(view);
        out.view = view;
      } else {
        throw new Error(`Navigation target not found: ${view}`);
      }
    }

    if (!out.axis && !out.view) {
      throw new Error("Navigate action requires axis or view");
    }
    return out;
  }

  async function runWait(action) {
    const ms = Math.min(5000, Math.max(0, Number(action.ms) || 300));
    await new Promise((resolve) => setTimeout(resolve, ms));
    return { waitedMs: ms };
  }

  async function execute(action) {
    try {
      if (!action || typeof action !== "object" || !action.type) {
        return { ok: false, error: "Action must include a type", snapshot: snapshot() };
      }

      const type = String(action.type).toLowerCase();
      if (type === "snapshot") {
        const snap = snapshot({ maxElements: action.maxElements });
        return { ok: true, result: { count: snap.elements.length }, snapshot: snap };
      }

      let result;
      if (type === "click") result = await runClick(action);
      else if (type === "type") result = await runType(action);
      else if (type === "select") result = await runSelect(action);
      else if (type === "scroll") result = await runScroll(action);
      else if (type === "navigate") result = await runNavigate(action);
      else if (type === "wait") result = await runWait(action);
      else throw new Error(`Unsupported action type: ${action.type}`);

      await nextAnimationFrame();
      return { ok: true, result, snapshot: snapshot({ maxElements: action.maxElements }) };
    } catch (err) {
      return {
        ok: false,
        error: err && err.message ? err.message : String(err || "Unknown error"),
        snapshot: snapshot()
      };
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

  async function postCommandResult(payload) {
    if (RYTM.api && typeof RYTM.api.request === "function") {
      await RYTM.api.request("POST", "/api/ui/command-result", payload);
      return;
    }
    const baseUrl = (RYTM.api && RYTM.api.baseUrl) || "";
    const headers = { "Content-Type": "application/json" };
    const token = resolveApiToken();
    if (token) headers["X-Rytm-Token"] = token;
    const res = await fetch(`${baseUrl}/api/ui/command-result`, {
      method: "POST",
      headers,
      body: JSON.stringify(payload)
    });
    if (!res.ok) {
      throw new Error(`HTTP ${res.status}`);
    }
  }

  function markRequestSeen(requestId) {
    if (!requestId) return false;
    if (recentRequestSet.has(requestId)) return true;
    recentRequestSet.add(requestId);
    recentRequestIds.push(requestId);
    if (recentRequestIds.length > MAX_RECENT_REQUESTS) {
      const oldest = recentRequestIds.shift();
      if (oldest) recentRequestSet.delete(oldest);
    }
    return false;
  }

  async function handleRemoteCommand(cmd) {
    if (!cmd || typeof cmd !== "object") return null;
    const requestId = cmd.request_id ?? cmd.requestId ?? null;
    if (requestId && markRequestSeen(requestId)) return null;

    const action = cmd.action || cmd;
    let outcome;
    try {
      outcome = await execute(action);
    } catch (err) {
      outcome = {
        ok: false,
        error: err && err.message ? err.message : String(err || "Command execution failed"),
        snapshot: snapshot()
      };
    }

    const payload = {
      request_id: requestId,
      ok: Boolean(outcome && outcome.ok),
      result: outcome ? outcome.result ?? null : null,
      error: outcome ? outcome.error ?? null : "Execution failed",
      snapshot: outcome ? outcome.snapshot ?? snapshot() : snapshot()
    };

    try {
      await postCommandResult(payload);
    } catch (_) {
      // Remote UI command ack failures must not raise uncaught rejections in the renderer.
    }
    return payload;
  }

  RYTM.domBridge = {
    snapshot,
    execute,
    handleRemoteCommand
  };
})();
