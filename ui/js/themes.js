(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const THEMES = [
    {
      id: "studio-noir",
      label: "Studio Noir",
      title: { en: "Studio Noir", ja: "スタジオ・ノワール" },
      desc: { en: "Matte graphite studio console & warm brass", ja: "マットグラファイトとブラスアクセント" },
      category: "dark",
      categories: ["dark"],
      isDark: true,
      isLight: false,
      isHardware: false,
      radiusGrammar: "crisp",
      allowsAdaptiveTint: true,
      isDefault: true
    },
    {
      id: "kyoto-washi",
      label: "Kyoto Washi",
      title: { en: "Kyoto Washi", ja: "京都和紙" },
      desc: { en: "Warm editorial washi paper & vermilion ink", ja: "温かみのある和紙と朱色のアクセント" },
      category: "light",
      categories: ["light"],
      isDark: false,
      isLight: true,
      isHardware: false,
      radiusGrammar: "soft",
      allowsAdaptiveTint: false,
      isDefault: false
    },
    {
      id: "oled-ink",
      label: "OLED Ink",
      title: { en: "OLED Ink", ja: "OLEDインク" },
      desc: { en: "True #000000 black with razor hairline borders", ja: "漆黒OLEDと極細ヘアライン境界" },
      category: "dark",
      categories: ["dark"],
      isDark: true,
      isLight: false,
      isHardware: false,
      radiusGrammar: "sharp",
      allowsAdaptiveTint: true,
      isDefault: false
    },
    {
      id: "braun-atelier",
      label: "Braun Atelier",
      title: { en: "Braun Atelier", ja: "ブラウン・アトリエ" },
      desc: { en: "Tactile industrial aluminum & signal orange", ja: "インダストリアルアルミとシグナルオレンジ" },
      category: "hardware",
      categories: ["light", "hardware"],
      isDark: false,
      isLight: true,
      isHardware: true,
      radiusGrammar: "crisp",
      allowsAdaptiveTint: false,
      isDefault: false
    },
    {
      id: "mcintosh-blue",
      label: "McIntosh Blue",
      title: { en: "McIntosh Blue", ja: "マッキントッシュ・ブルー" },
      desc: { en: "Black glass faceplate & meter cyan blue", ja: "ブラックグラスとメーターブルー" },
      category: "hardware",
      categories: ["dark", "hardware"],
      isDark: true,
      isLight: false,
      isHardware: true,
      radiusGrammar: "sharp",
      allowsAdaptiveTint: false,
      isDefault: false
    },
    {
      id: "nord-frost",
      label: "Nord Frost",
      title: { en: "Nord Frost", ja: "ノード・フロスト" },
      desc: { en: "Polar snow surface & deep fjord blue", ja: "澄んだ雪面とフィヨルドブルー" },
      category: "light",
      categories: ["light"],
      isDark: false,
      isLight: true,
      isHardware: false,
      radiusGrammar: "soft",
      allowsAdaptiveTint: false,
      isDefault: false
    },
    {
      id: "tokyo-rain",
      label: "Tokyo Rain",
      title: { en: "Tokyo Rain", ja: "東京の雨" },
      desc: { en: "Wet midnight slate & cool rain blue", ja: "雨夜のアスファルトと静かなブルー" },
      category: "dark",
      categories: ["dark"],
      isDark: true,
      isLight: false,
      isHardware: false,
      radiusGrammar: "crisp",
      allowsAdaptiveTint: true,
      isDefault: false
    },
    {
      id: "sakura-dusk",
      label: "Sakura Dusk",
      title: { en: "Sakura Dusk", ja: "桜の夕暮れ" },
      desc: { en: "Twilight plum charcoal & soft sakura rose", ja: "暮色のチャコールと淡い桜色" },
      category: "dark",
      categories: ["dark"],
      isDark: true,
      isLight: false,
      isHardware: false,
      radiusGrammar: "soft",
      allowsAdaptiveTint: true,
      isDefault: false
    },
    {
      id: "matcha-zen",
      label: "Matcha Zen",
      title: { en: "Matcha Zen", ja: "抹茶・禅" },
      desc: { en: "Stone tea-house paper & deep Uji matcha", ja: "茶室トーンの紙面と宇治抹茶" },
      category: "light",
      categories: ["light"],
      isDark: false,
      isLight: true,
      isHardware: false,
      radiusGrammar: "soft",
      allowsAdaptiveTint: false,
      isDefault: false
    },
    {
      id: "amber-tape",
      label: "Amber Tape",
      title: { en: "Amber Tape", ja: "アンバーテープ" },
      desc: { en: "Reel-to-reel charcoal & phosphor VU amber", ja: "オープンリール風チャコールとVUアンバー" },
      category: "hardware",
      categories: ["dark", "hardware"],
      isDark: true,
      isLight: false,
      isHardware: true,
      radiusGrammar: "crisp",
      allowsAdaptiveTint: false,
      isDefault: false
    },
    {
      id: "swiss-gallery",
      label: "Swiss Gallery",
      title: { en: "Swiss Gallery", ja: "スイス・ギャラリー" },
      desc: { en: "Gallery white grid & International red", ja: "ギャラリーホワイトとスイスレッド" },
      category: "light",
      categories: ["light"],
      isDark: false,
      isLight: true,
      isHardware: false,
      radiusGrammar: "sharp",
      allowsAdaptiveTint: false,
      isDefault: false
    },
    {
      id: "catppuccin-mocha",
      label: "Catppuccin Mocha",
      title: { en: "Catppuccin Mocha", ja: "キャットプシン・モカ" },
      desc: { en: "Velvet mocha dark & pastel mauve", ja: "ベルベットモカとモーヴアクセント" },
      category: "dark",
      categories: ["dark"],
      isDark: true,
      isLight: false,
      isHardware: false,
      radiusGrammar: "soft",
      allowsAdaptiveTint: true,
      isDefault: false
    }
  ];

  const LEGACY_MAP = {
    "obsidian-vinyl": "studio-noir",
    "kyoto-paper": "kyoto-washi",
    "oled-pure": "oled-ink",
    "phosphor-studio": "amber-tape"
  };

  const DENSITIES = ["compact", "standard", "comfortable"];

  const BY_ID = new Map(THEMES.map((th) => [th.id, th]));
  const subscribers = new Set();
  let probeEl = null;
  let lastNotifiedId = null;

  function t(key, fallback) {
    if (RYTM.i18n && typeof RYTM.i18n.t === "function") {
      const res = RYTM.i18n.t(key);
      if (res && res !== key) return res;
    }
    return fallback;
  }

  function currentLocale() {
    if (RYTM.i18n && typeof RYTM.i18n.getLocale === "function") {
      return RYTM.i18n.getLocale();
    }
    return document.documentElement.lang === "ja" ? "ja" : "en";
  }

  function normalize(id) {
    const raw = String(id || "").trim().toLowerCase();
    if (BY_ID.has(raw)) return raw;
    if (Object.prototype.hasOwnProperty.call(LEGACY_MAP, raw)) return LEGACY_MAP[raw];
    return "studio-noir";
  }

  function getMeta(id) {
    return BY_ID.get(normalize(id)) || THEMES[0];
  }

  function getTitle(id, locale = currentLocale()) {
    const meta = getMeta(id);
    const i18nKey = `theme_${meta.id.replace(/-/g, "_")}`;
    const translated = t(i18nKey, "");
    if (translated) return translated;
    return (meta.title && (meta.title[locale] || meta.title.en)) || meta.label;
  }

  function syncThemeUI(canonicalId) {
    const meta = getMeta(canonicalId);
    document.documentElement.style.colorScheme = meta.isDark ? "dark" : "light";

    if (document.body) {
      document.body.classList.toggle("theme-allows-tint", Boolean(meta.allowsAdaptiveTint));
      document.body.classList.toggle("theme-hardware", Boolean(meta.isHardware));
    }

    const title = getTitle(canonicalId);
    const labelEl = document.getElementById("themeQuickBtnLabel");
    if (labelEl) {
      labelEl.textContent = title;
    } else {
      const btn = document.getElementById("themeQuickBtn");
      if (btn) btn.textContent = title;
    }
  }

  function notifySubscribers(canonicalId) {
    const meta = getMeta(canonicalId);
    lastNotifiedId = canonicalId;
    syncThemeUI(canonicalId);
    if (RYTM.visualizer && typeof RYTM.visualizer.refreshThemeColors === "function") {
      RYTM.visualizer.refreshThemeColors();
    }
    subscribers.forEach((fn) => {
      try {
        fn(canonicalId, meta);
      } catch (_) {}
    });
  }

  function applyThemeVisual(id) {
    const canonicalId = normalize(id);
    const current = document.documentElement.getAttribute("data-theme");
    if (current !== canonicalId) {
      document.documentElement.setAttribute("data-theme", canonicalId);
    }
    if (lastNotifiedId !== canonicalId) {
      notifySubscribers(canonicalId);
    } else {
      syncThemeUI(canonicalId);
    }
    return canonicalId;
  }

  function setAdaptiveTint(enabled) {
    const on = Boolean(enabled);
    document.documentElement.dataset.adaptiveTint = on ? "on" : "off";
    if (document.body) {
      document.body.classList.toggle("adaptive-tint-on", on);
    }
    return on;
  }

  function normalizeDensity(density) {
    const raw = String(density || "").trim().toLowerCase();
    return DENSITIES.includes(raw) ? raw : "standard";
  }

  function applyDensity(density) {
    const norm = normalizeDensity(density);
    document.documentElement.setAttribute("data-density", norm);
    return norm;
  }

  function getProbeElement() {
    if (probeEl && probeEl.isConnected) return probeEl;
    probeEl = document.createElement("span");
    probeEl.id = "rytmColorProbe";
    probeEl.setAttribute("aria-hidden", "true");
    probeEl.style.cssText =
      "position:fixed;left:-9999px;top:-9999px;width:0;height:0;visibility:hidden;pointer-events:none;overflow:hidden;";
    (document.body || document.documentElement).appendChild(probeEl);
    return probeEl;
  }

  function readCssColor(probe, varName, fallback) {
    probe.style.color = `var(${varName})`;
    const resolved = getComputedStyle(probe).color;
    return resolved || fallback;
  }

  function getComputedColors() {
    const probe = getProbeElement();
    if (document.body && probe.parentElement !== document.body) {
      document.body.appendChild(probe);
    }
    const accentLuminous = readCssColor(probe, "--accent-luminous", "#e5a94c");
    const accentSecondary = readCssColor(probe, "--accent-secondary", "#4cc9a0");
    const textPrimary = readCssColor(probe, "--text-primary", "#f0f2f5");
    const borderStrong = readCssColor(probe, "--border-strong", "#363b49");
    const bgCanvas = readCssColor(probe, "--bg-canvas", "#0e0f12");
    const bgElevated = readCssColor(probe, "--bg-elevated", "#15171c");

    return {
      accentLuminous,
      accentSecondary,
      textPrimary,
      borderStrong,
      bgCanvas,
      bgElevated,
      accent: accentLuminous,
      secondary: accentSecondary,
      text: textPrimary,
      border: borderStrong,
      canvas: bgCanvas,
      elevated: bgElevated
    };
  }

  function escapeHtml(s) {
    return String(s ?? "")
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;");
  }

  function renderThemeStudioGrid(containerEl, options = {}) {
    if (!containerEl) return null;

    let committedId = normalize(
      options.committedId || document.documentElement.getAttribute("data-theme") || "studio-noir"
    );
    let adaptiveTint = Boolean(options.adaptiveTint);
    let activeFilter = "all";

    const onPreview = typeof options.onPreview === "function" ? options.onPreview : null;
    const onCommit = typeof options.onCommit === "function" ? options.onCommit : null;
    const onToggleTint = typeof options.onToggleTint === "function" ? options.onToggleTint : null;
    const onEscape = typeof options.onEscape === "function" ? options.onEscape : null;

    const FILTERS = [
      { id: "all", key: "theme_all", fallback: "All" },
      { id: "dark", key: "theme_dark", fallback: "Dark" },
      { id: "light", key: "theme_light", fallback: "Light" },
      { id: "hardware", key: "theme_hardware", fallback: "Hardware" }
    ];

    function getFilteredThemes() {
      if (activeFilter === "all") return THEMES;
      return THEMES.filter((th) => th.categories.includes(activeFilter));
    }

    function render() {
      const visible = getFilteredThemes();
      const tintAllowed = getMeta(committedId).allowsAdaptiveTint;

      containerEl.innerHTML = `
        <div class="theme-studio-head">
          <div class="theme-studio-title-row">
            <span class="theme-studio-title">${escapeHtml(t("theme_studio_title", "Theme Studio"))}</span>
            <span class="theme-studio-count mono">${visible.length} / ${THEMES.length}</span>
          </div>
          <div class="theme-filter-row" role="tablist" aria-label="Theme Categories">
            ${FILTERS.map((f) => `
              <button
                class="chip theme-filter-chip ${activeFilter === f.id ? "active" : ""}"
                data-theme-filter="${f.id}"
                type="button"
                role="tab"
                aria-selected="${activeFilter === f.id ? "true" : "false"}"
              >${escapeHtml(t(f.key, f.fallback))}</button>
            `).join("")}
          </div>
        </div>

        <div class="theme-studio-grid" role="listbox" aria-label="Themes">
          ${visible.map((th) => {
            const isActive = th.id === committedId;
            const title = getTitle(th.id);
            const catTag = th.isHardware ? "HW" : "";
            return `
              <button
                class="theme-studio-card ${isActive ? "active" : ""}"
                data-theme-id="${escapeHtml(th.id)}"
                type="button"
                role="option"
                aria-selected="${isActive ? "true" : "false"}"
                title="${escapeHtml(title)}"
              >
                <div class="theme-mini-canvas" data-theme="${escapeHtml(th.id)}" aria-hidden="true">
                  <div class="theme-mini-tb">
                    <span class="theme-mini-tb-dot"></span>
                    <span class="theme-mini-tb-line"></span>
                  </div>
                  <div class="theme-mini-body">
                    <div class="theme-mini-side">
                      <span class="theme-mini-nav active"></span>
                      <span class="theme-mini-nav"></span>
                      <span class="theme-mini-nav"></span>
                    </div>
                    <div class="theme-mini-main">
                      <div class="theme-mini-art-row">
                        <span class="theme-mini-art"></span>
                        <div class="theme-mini-lines">
                          <span class="theme-mini-line primary"></span>
                          <span class="theme-mini-line muted"></span>
                        </div>
                      </div>
                      <div class="theme-mini-bar">
                        <span class="theme-mini-bar-fill"></span>
                      </div>
                    </div>
                  </div>
                </div>
                <div class="theme-card-label-row">
                  <span class="theme-card-name truncate">${escapeHtml(title)}</span>
                  ${catTag ? `<span class="theme-card-tag mono">${catTag}</span>` : ""}
                  <svg class="theme-card-check" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" aria-hidden="true"><polyline points="20 6 9 17 4 12"/></svg>
                </div>
              </button>
            `;
          }).join("")}
        </div>

        <div class="theme-studio-footer">
          <div class="theme-tint-copy">
            <span class="theme-tint-label">${escapeHtml(t("adaptive_tint_label", "Album Art Tint on Playback Bar"))}</span>
            <span class="theme-tint-desc">${escapeHtml(t("adaptive_tint_desc", tintAllowed ? "Subtle cover halo on playback bar" : "Disabled on editorial & hardware themes"))}</span>
          </div>
          <button
            class="switch ${adaptiveTint ? "on" : ""}"
            id="themeStudioTintSwitch"
            type="button"
            role="switch"
            aria-checked="${adaptiveTint ? "true" : "false"}"
            aria-label="${escapeAttrLabel(t("adaptive_tint_label", "Album Art Tint on Playback Bar"))}"
          ></button>
        </div>
      `;

      bindEvents();
    }

    function escapeAttrLabel(s) {
      return escapeHtml(s);
    }

    function updateCommittedVisuals() {
      containerEl.querySelectorAll(".theme-studio-card").forEach((card) => {
        const match = card.dataset.themeId === committedId;
        card.classList.toggle("active", match);
        card.setAttribute("aria-selected", match ? "true" : "false");
      });
    }

    function previewTheme(id) {
      const canonical = applyThemeVisual(id);
      if (onPreview) onPreview(canonical);
    }

    function commitTheme(id) {
      committedId = normalize(id);
      applyThemeVisual(committedId);
      updateCommittedVisuals();
      if (onCommit) onCommit(committedId);
    }

    function bindEvents() {
      containerEl.querySelectorAll("[data-theme-filter]").forEach((btn) => {
        btn.addEventListener("click", () => {
          activeFilter = btn.dataset.themeFilter || "all";
          render();
        });
      });

      const grid = containerEl.querySelector(".theme-studio-grid");
      const cards = Array.from(containerEl.querySelectorAll(".theme-studio-card"));

      cards.forEach((card, idx) => {
        const id = card.dataset.themeId;
        card.addEventListener("mouseenter", () => previewTheme(id));
        card.addEventListener("focus", () => previewTheme(id));
        card.addEventListener("click", () => commitTheme(id));
        card.addEventListener("keydown", (e) => {
          const cols = 3;
          let targetIdx = null;
          if (e.key === "ArrowRight") targetIdx = (idx + 1) % cards.length;
          else if (e.key === "ArrowLeft") targetIdx = (idx - 1 + cards.length) % cards.length;
          else if (e.key === "ArrowDown") targetIdx = Math.min(cards.length - 1, idx + cols);
          else if (e.key === "ArrowUp") targetIdx = Math.max(0, idx - cols);
          else if (e.key === "Home") targetIdx = 0;
          else if (e.key === "End") targetIdx = cards.length - 1;
          else if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            commitTheme(id);
            return;
          } else if (e.key === "Escape") {
            e.preventDefault();
            previewTheme(committedId);
            if (onEscape) onEscape();
            return;
          }
          if (targetIdx !== null && cards[targetIdx]) {
            e.preventDefault();
            cards[targetIdx].focus();
          }
        });
      });

      if (grid) {
        grid.addEventListener("mouseleave", () => {
          const cur = normalize(document.documentElement.getAttribute("data-theme"));
          if (cur !== committedId) {
            previewTheme(committedId);
          }
        });
      }

      const tintSwitch = containerEl.querySelector("#themeStudioTintSwitch");
      if (tintSwitch) {
        tintSwitch.addEventListener("click", () => {
          adaptiveTint = !adaptiveTint;
          tintSwitch.classList.toggle("on", adaptiveTint);
          tintSwitch.setAttribute("aria-checked", adaptiveTint ? "true" : "false");
          setAdaptiveTint(adaptiveTint);
          if (onToggleTint) onToggleTint(adaptiveTint);
        });
      }
    }

    render();

    return {
      setCommitted(id) {
        committedId = normalize(id);
        applyThemeVisual(committedId);
        updateCommittedVisuals();
      },
      setAdaptiveTint(flag) {
        adaptiveTint = Boolean(flag);
        setAdaptiveTint(adaptiveTint);
        const sw = containerEl.querySelector("#themeStudioTintSwitch");
        if (sw) {
          sw.classList.toggle("on", adaptiveTint);
          sw.setAttribute("aria-checked", adaptiveTint ? "true" : "false");
        }
      },
      getCommitted() {
        return committedId;
      },
      rerender: render
    };
  }

  const themeObserver = new MutationObserver((mutations) => {
    for (const m of mutations) {
      if (m.type === "attributes" && m.attributeName === "data-theme") {
        const raw = document.documentElement.getAttribute("data-theme");
        const canonical = normalize(raw);
        if (raw !== canonical) {
          document.documentElement.setAttribute("data-theme", canonical);
          return;
        }
        if (lastNotifiedId !== canonical) {
          notifySubscribers(canonical);
        }
      }
    }
  });

  themeObserver.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-theme"]
  });

  document.addEventListener("DOMContentLoaded", () => {
    const initial = normalize(document.documentElement.getAttribute("data-theme"));
    applyThemeVisual(initial);
    if (document.documentElement.dataset.adaptiveTint !== "on") {
      setAdaptiveTint(false);
    }
    if (!document.documentElement.getAttribute("data-density")) {
      applyDensity("standard");
    }
  });

  RYTM.THEMES = THEMES;
  RYTM.themes = {
    THEMES,
    LIST: THEMES,
    DENSITIES,
    LEGACY_MAP,
    normalize,
    normalizeDensity,
    applyDensity,
    getMeta,
    getTitle,
    applyThemeVisual,
    setAdaptiveTint,
    getComputedColors,
    renderThemeStudioGrid,
    onChange(fn) {
      if (typeof fn !== "function") return () => {};
      subscribers.add(fn);
      return () => subscribers.delete(fn);
    }
  };
})();
