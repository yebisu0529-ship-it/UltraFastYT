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
    },
    {
      id: "cyber-neon",
      label: "Cyber Neon",
      title: { en: "Cyber Neon", ja: "サイバー・ネオン" },
      desc: { en: "Midnight indigo matrix & electric cyan-magenta", ja: "ディープインディゴと電脳シアン・ネオン" },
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
      id: "sunset-lofi",
      label: "Sunset Lofi",
      title: { en: "Sunset Lofi", ja: "サンセット・ローファイ" },
      desc: { en: "Warm dusk plum & analog sunset tangerine", ja: "夕暮れプラムと温かなタンジェリン" },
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
      id: "emerald-vinyl",
      label: "Emerald Vinyl",
      title: { en: "Emerald Vinyl", ja: "エメラルド・バイナル" },
      desc: { en: "Deep British emerald chassis & brushed brass", ja: "深緑のスタジオ筐体とブラスゴールド" },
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
      id: "aurora-glass",
      label: "Aurora Glass",
      title: { en: "Aurora Glass", ja: "オーロラ・グラス" },
      desc: { en: "Polar teal night & luminescent aurora mint", ja: "極夜のティールとオーロラミント" },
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
      id: "crimson-studio",
      label: "Crimson Studio",
      title: { en: "Crimson Studio", ja: "クリムゾン・スタジオ" },
      desc: { en: "Mastering console obsidian & ruby fader accent", ja: "マスタリング卓の黒鉛とルビーレッド" },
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
      id: "pastel-cream",
      label: "Pastel Cream",
      title: { en: "Pastel Cream", ja: "パステル・クリーム" },
      desc: { en: "Warm vanilla paper & mulberry rose ink", ja: "バニラペーパーと穏やかなベリーローズ" },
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
      id: "ocean-abyss",
      label: "Ocean Abyss",
      title: { en: "Ocean Abyss", ja: "オーシャン・アビス" },
      desc: { en: "Abyssal deep trench blue & bioluminescent aqua", ja: "深海のネイビーと発光アクアブルー" },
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
      id: "monochrome-zen",
      label: "Monochrome Zen",
      title: { en: "Monochrome Zen", ja: "モノクローム・禅" },
      desc: { en: "Mineral stone paper & pure sumi charcoal", ja: "石目ペーパーと純粋な墨のモノトーン" },
      category: "light",
      categories: ["light"],
      isDark: false,
      isLight: true,
      isHardware: false,
      radiusGrammar: "sharp",
      allowsAdaptiveTint: false,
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
  let cachedColors = null;
  let cachedColorsKey = "";

  function invalidateColorCache() {
    cachedColors = null;
    cachedColorsKey = "";
  }

  function themeColorCacheKey() {
    const root = document.documentElement;
    if (!root) return "";
    const st = root.style;
    const inlineVars = st && typeof st.getPropertyValue === "function"
      ? `${st.getPropertyValue("--accent-luminous")}|${st.getPropertyValue("--accent-secondary")}|${st.getPropertyValue("--bg-canvas")}|${st.getPropertyValue("--text-primary")}|${st.getPropertyValue("--ambient-primary")}|${st.getPropertyValue("--ambient-secondary")}`
      : "";
    return `${root.getAttribute?.("data-theme") || ""}|${root.getAttribute?.("data-custom-theme") || ""}|${root.dataset?.adaptiveTint || ""}|${inlineVars}`;
  }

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
    invalidateColorCache();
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
      invalidateColorCache();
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
    const nextVal = on ? "on" : "off";
    if (document.documentElement.dataset.adaptiveTint !== nextVal) {
      document.documentElement.dataset.adaptiveTint = nextVal;
      invalidateColorCache();
    }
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
    const key = themeColorCacheKey();
    if (cachedColors && document.body && cachedColorsKey === key) {
      return cachedColors;
    }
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

    const colors = {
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
    if (document.body) {
      cachedColors = colors;
      cachedColorsKey = key;
    }
    return colors;
  }

  function escapeHtml(s) {
    return String(s ?? "")
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;");
  }

  const HEX_RE = /^#([0-9a-fA-F]{6}|[0-9a-fA-F]{3})$/;
  const WALLPAPER_FITS = ["cover", "contain", "stretch", "auto"];
  const WALLPAPER_FIT_CSS = {
    cover: "cover",
    contain: "contain",
    stretch: "100% 100%",
    auto: "auto"
  };
  const LOCAL_WALLPAPER_URL = "/api/theme/wallpaper";

  const DEFAULT_CUSTOM_THEME = {
    enabled: false,
    wallpaper_source: null,
    wallpaper_alpha: 0.48,
    wallpaper_blur_px: 0,
    wallpaper_fit: "cover",
    surface_alpha: 0.84,
    accent_hex: null,
    accent_secondary_hex: null,
    canvas_hex: null,
    custom_css: null
  };

  function stripSurroundingQuotes(raw) {
    let s = String(raw ?? "").trim();
    while (
      (s.startsWith('"') && s.endsWith('"') && s.length >= 2) ||
      (s.startsWith("'") && s.endsWith("'") && s.length >= 2)
    ) {
      s = s.slice(1, -1).trim();
    }
    return s;
  }

  function fileUriToLocalPath(uri) {
    try {
      const u = new URL(uri);
      if (u.protocol !== "file:") return null;
      let p = decodeURIComponent(u.pathname || "");
      if (u.host && u.host.toLowerCase() !== "localhost") {
        return `\\\\${u.host}${p.replace(/\//g, "\\")}`;
      }
      if (/^\/[a-zA-Z]:[\\/]/.test(p)) {
        p = p.slice(1);
      }
      return p;
    } catch (_) {
      const rest = String(uri || "").replace(/^file:\/\//i, "");
      if (/^\/[a-zA-Z]:[\\/]/.test(rest)) return rest.slice(1);
      return rest;
    }
  }

  function classifyWallpaperInput(raw) {
    const clean = stripSurroundingQuotes(raw);
    if (!clean) return { kind: "empty", value: "" };
    if (/^file:\/\//i.test(clean)) {
      const localPath = fileUriToLocalPath(clean);
      if (localPath) return { kind: "local_path", value: localPath };
    }
    if (
      /^[a-zA-Z]:[\\/]/.test(clean) ||
      /^\\\\[^\\]/.test(clean) ||
      (/^\/(?!api\/)/.test(clean) && !clean.startsWith("//"))
    ) {
      return { kind: "local_path", value: clean };
    }
    return { kind: "url", value: clean };
  }

  function clampNumber(value, min, max, fallback) {
    const n = Number(value);
    if (!Number.isFinite(n)) return fallback;
    return Math.min(max, Math.max(min, n));
  }

  function normalizeHexOrNull(value) {
    const s = typeof value === "string" ? value.trim() : "";
    const m = HEX_RE.exec(s);
    if (!m) return null;
    const h = m[1].toLowerCase();
    if (h.length === 3) {
      return `#${h[0]}${h[0]}${h[1]}${h[1]}${h[2]}${h[2]}`;
    }
    return `#${h}`;
  }

  function parseHexRgb(hex) {
    const m = /^#([0-9a-fA-F]{6}|[0-9a-fA-F]{3})$/.exec(String(hex || "").trim());
    if (!m) return { r: 0, g: 0, b: 0 };
    const h =
      m[1].length === 3
        ? m[1][0] + m[1][0] + m[1][1] + m[1][1] + m[1][2] + m[1][2]
        : m[1];
    return {
      r: parseInt(h.slice(0, 2), 16),
      g: parseInt(h.slice(2, 4), 16),
      b: parseInt(h.slice(4, 6), 16)
    };
  }

  function relativeLuminance(hex) {
    const { r, g, b } = parseHexRgb(hex);
    const lin = (v) => {
      const c = v / 255;
      return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
    };
    return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  }

  function contrastRatio(l1, l2) {
    return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
  }

  function pickContrastInk(bgHex, lightHex = "#f5f7fa", darkHex = "#141414") {
    const bgLum = relativeLuminance(bgHex);
    const lightRatio = contrastRatio(bgLum, relativeLuminance(lightHex));
    const darkRatio = contrastRatio(bgLum, relativeLuminance(darkHex));
    return darkRatio > lightRatio ? darkHex : lightHex;
  }

  function mixHex(hexA, hexB, ratio) {
    const a = parseHexRgb(hexA);
    const b = parseHexRgb(hexB);
    const ch = (x, y) => Math.round(x + (y - x) * ratio);
    const toHex2 = (v) => Math.max(0, Math.min(255, v)).toString(16).padStart(2, "0");
    return `#${toHex2(ch(a.r, b.r))}${toHex2(ch(a.g, b.g))}${toHex2(ch(a.b, b.b))}`;
  }

  function normalizeCustomTheme(raw) {
    const src = raw && typeof raw === "object" ? raw : {};
    const cfg = { ...DEFAULT_CUSTOM_THEME };
    cfg.enabled = Boolean(src.enabled);
    const source = typeof src.wallpaper_source === "string" ? src.wallpaper_source.trim() : "";
    cfg.wallpaper_source = source ? source : null;
    cfg.wallpaper_alpha = clampNumber(src.wallpaper_alpha, 0, 1, DEFAULT_CUSTOM_THEME.wallpaper_alpha);
    cfg.wallpaper_blur_px = clampNumber(src.wallpaper_blur_px, 0, 40, DEFAULT_CUSTOM_THEME.wallpaper_blur_px);
    const fit = typeof src.wallpaper_fit === "string" ? src.wallpaper_fit.trim().toLowerCase() : "";
    cfg.wallpaper_fit = WALLPAPER_FITS.includes(fit) ? fit : DEFAULT_CUSTOM_THEME.wallpaper_fit;
    cfg.surface_alpha = clampNumber(src.surface_alpha, 0.35, 1, DEFAULT_CUSTOM_THEME.surface_alpha);
    cfg.accent_hex = normalizeHexOrNull(src.accent_hex);
    cfg.accent_secondary_hex = normalizeHexOrNull(src.accent_secondary_hex);
    cfg.canvas_hex = normalizeHexOrNull(src.canvas_hex);
    const css = typeof src.custom_css === "string" ? src.custom_css : "";
    cfg.custom_css = css.trim() ? css : null;
    return cfg;
  }

  function ensureCustomWallpaperLayer() {
    let layer = document.getElementById("customWallpaperLayer");
    if (!layer) {
      layer = document.createElement("div");
      layer.id = "customWallpaperLayer";
      layer.setAttribute("aria-hidden", "true");
      (document.body || document.documentElement).prepend(layer);
    }
    layer.className = "custom-wallpaper-layer";
    return layer;
  }

  function ensureCustomStyleElement() {
    let el = document.getElementById("rytmCustomThemeCss");
    if (!el) {
      el = document.createElement("style");
      el.id = "rytmCustomThemeCss";
      (document.head || document.documentElement).appendChild(el);
    }
    return el;
  }

  function resolveLocalWallpaperUrl() {
    let candidate = null;
    try {
      if (typeof RYTM !== "undefined" && RYTM.api && typeof RYTM.api.wallpaperUrl === "function") {
        candidate = RYTM.api.wallpaperUrl();
      }
    } catch (_) {
      candidate = null;
    }
    return typeof candidate === "string" && candidate ? candidate : LOCAL_WALLPAPER_URL;
  }

  function resolveCustomWallpaperUrl(cfg, wallpaperUrl) {
    const override = typeof wallpaperUrl === "string" ? wallpaperUrl.trim() : "";
    if (override) return override;
    const source = cfg.wallpaper_source || "";
    if (!source) return "";
    if (source === "local") return cfg.enabled ? resolveLocalWallpaperUrl() : LOCAL_WALLPAPER_URL;
    return source;
  }

  function applyCustomTheme(cfg, { wallpaperUrl = null } = {}) {
    const norm = normalizeCustomTheme(cfg || {});
    const root = document.documentElement;
    const layer = ensureCustomWallpaperLayer();
    const url = resolveCustomWallpaperUrl(norm, wallpaperUrl);
    const wallpaperOn = Boolean(norm.enabled && url);

    if (wallpaperOn) {
      root.setAttribute("data-has-wallpaper", "on");
      root.style.setProperty("--wallpaper-alpha", String(norm.wallpaper_alpha));
      root.style.setProperty("--wallpaper-blur", `${Math.round(norm.wallpaper_blur_px)}px`);
      root.style.setProperty("--wallpaper-fit", WALLPAPER_FIT_CSS[norm.wallpaper_fit] || "cover");
      const safeUrl = url.replace(/[\r\n]/g, "").replace(/\\/g, "/").replace(/"/g, "%22");
      layer.style.backgroundImage = `url("${safeUrl}")`;
    } else {
      root.removeAttribute("data-has-wallpaper");
      root.style.setProperty("--wallpaper-alpha", "0");
      layer.style.backgroundImage = "";
    }

    if (norm.enabled) {
      root.style.setProperty(
        "--surface-alpha-pct",
        `${Math.round(clampNumber(norm.surface_alpha, 0.35, 1, 0.84) * 100)}%`
      );
    } else {
      root.style.removeProperty("--surface-alpha-pct");
    }

    const colorOverrides = [
      ["--accent-luminous", norm.accent_hex],
      ["--accent-secondary", norm.accent_secondary_hex],
      ["--bg-canvas", norm.canvas_hex]
    ];
    colorOverrides.forEach(([varName, hex]) => {
      if (norm.enabled && hex) {
        root.style.setProperty(varName, hex);
      } else {
        root.style.removeProperty(varName);
      }
    });

    // Derived WCAG-safe tokens: keep text legible over a custom accent/canvas.
    const accentHex = norm.accent_hex;
    if (norm.enabled && accentHex) {
      root.style.setProperty("--text-on-accent", pickContrastInk(accentHex, "#f5f7fa", "#141414"));
      const { r, g, b } = parseHexRgb(accentHex);
      root.style.setProperty("--bg-active", `rgba(${r}, ${g}, ${b}, 0.14)`);
      root.style.setProperty("--border-accent", `rgba(${r}, ${g}, ${b}, 0.48)`);
    } else {
      root.style.removeProperty("--text-on-accent");
      root.style.removeProperty("--bg-active");
      root.style.removeProperty("--border-accent");
    }

    const canvasHex = norm.canvas_hex;
    if (norm.enabled && canvasHex) {
      if (pickContrastInk(canvasHex, "#ffffff", "#141414") === "#141414") {
        // Light canvas: force clean light-mode readable surfaces.
        root.style.setProperty("--text-primary", "#17181c");
        root.style.setProperty("--text-secondary", "#444854");
        root.style.setProperty("--text-muted", "#5c6170");
        root.style.setProperty("--bg-elevated", "#ffffff");
        root.style.setProperty("--bg-panel", "#eceef2");
        root.style.setProperty("--bg-well", "#e3e6ec");
      } else {
        // Dark canvas: readable text plus lightly tinted surfaces.
        root.style.setProperty("--text-primary", "#f0f2f5");
        root.style.setProperty("--text-secondary", "#a5acbc");
        root.style.setProperty("--text-muted", "#808899");
        root.style.setProperty("--bg-elevated", mixHex(canvasHex, "#ffffff", 0.1));
        root.style.setProperty("--bg-panel", mixHex(canvasHex, "#ffffff", 0.06));
        root.style.setProperty("--bg-well", mixHex(canvasHex, "#000000", 0.2));
      }
    } else {
      root.style.removeProperty("--text-primary");
      root.style.removeProperty("--text-secondary");
      root.style.removeProperty("--text-muted");
      root.style.removeProperty("--bg-elevated");
      root.style.removeProperty("--bg-panel");
      root.style.removeProperty("--bg-well");
    }

    root.setAttribute("data-custom-theme", norm.enabled ? "on" : "off");

    const styleEl = ensureCustomStyleElement();
    styleEl.textContent = norm.enabled && norm.custom_css ? norm.custom_css : "";
    invalidateColorCache();

    return { ...norm };
  }

  function exportCustomThemeJson(cfg) {
    try {
      const blob = new Blob([JSON.stringify(cfg, null, 2)], { type: "application/json" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "rytm-custom-theme.json";
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 2000);
    } catch (_) {}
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
    const onCustomChange = typeof options.onCustomChange === "function" ? options.onCustomChange : null;
    const onUploadWallpaper = typeof options.onUploadWallpaper === "function" ? options.onUploadWallpaper : null;
    const onClearWallpaper = typeof options.onClearWallpaper === "function" ? options.onClearWallpaper : null;
    const onToast = typeof options.onToast === "function"
      ? options.onToast
      : (level, msg) => RYTM.app?.showToast?.(level, msg);

    const isPrimaryPopover = containerEl.id === "themeStudio";
    const idPrefix = typeof options.idPrefix === "string"
      ? options.idPrefix
      : (isPrimaryPopover ? "" : `${containerEl.id || "cfg"}-`);
    const cid = (base) => `${idPrefix}${base}`;
    const loc = () => currentLocale();
    const lt = (en, ja) => (loc() === "ja" ? ja : en);

    let studioMode = options.initialMode === "custom" ? "custom" : "presets";
    let customCfg = normalizeCustomTheme(options.customTheme || DEFAULT_CUSTOM_THEME);
    let customWallpaperUrl = typeof options.customWallpaperUrl === "string" ? options.customWallpaperUrl : "";
    let committedCustom = { ...customCfg };
    let committedWallpaperUrl = customWallpaperUrl;

    function commitCustom(patch, { persist = false, rerender = false, syncUi = true } = {}) {
      customCfg = normalizeCustomTheme({ ...customCfg, ...patch });
      applyCustomTheme(customCfg, { wallpaperUrl: customWallpaperUrl });
      if (persist) {
        committedCustom = { ...customCfg };
        committedWallpaperUrl = customWallpaperUrl;
      }
      if (onCustomChange) {
        try { onCustomChange({ ...customCfg }, { persist }); } catch (_) {}
      }
      if (rerender) {
        render();
      } else if (syncUi && studioMode === "custom") {
        syncCustomPanelUi();
      }
    }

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

    const STUDIO_MODES = [
      { id: "presets", key: "presets_tab", fallback: "Presets" },
      { id: "custom", key: "custom_theme_tab", fallback: "Custom & Wallpaper" }
    ];

    function renderModeRow() {
      return `
        <div class="theme-mode-row" role="tablist" aria-label="Theme Studio Mode">
          ${STUDIO_MODES.map((m) => `
            <button
              class="chip theme-mode-chip ${studioMode === m.id ? "active" : ""}"
              data-studio-mode="${m.id}"
              type="button"
              role="tab"
              aria-selected="${studioMode === m.id ? "true" : "false"}"
            >${escapeHtml(t(m.key, m.fallback))}</button>
          `).join("")}
        </div>
      `;
    }

    function renderCustomSliderRow(role, label, min, max, step, value, fmt) {
      const inputId = cid(role);
      const valId = cid(`${role}Val`);
      return `
        <label class="theme-custom-row theme-range-row" for="${escapeHtml(inputId)}">
          <span>${escapeHtml(label)}</span>
          <span class="mono" id="${escapeHtml(valId)}" data-val-role="${escapeHtml(role)}">${fmt(value)}</span>
          <input type="range" id="${escapeHtml(inputId)}" data-role="${escapeHtml(role)}" min="${min}" max="${max}" step="${step}" value="${value}">
        </label>
      `;
    }

    function renderCustomColorRow(key, label, hex, fallback) {
      return `
        <div class="theme-custom-row theme-color-row">
          <span>${escapeHtml(label)}</span>
          <button
            class="chip"
            data-custom-color-clear="${key}"
            type="button"
            aria-label="${escapeHtml(label)}"
            ${hex ? "" : "disabled"}
            style="padding:1px 7px;font-size:11px;line-height:1.4"
          >&times;</button>
          <input
            type="color"
            data-custom-color="${key}"
            value="${hex || fallback}"
            aria-label="${escapeHtml(label)}"
            style="width:34px;height:24px;padding:0 2px;border:1px solid var(--border-strong);border-radius:var(--radius-sm);background:var(--bg-well);cursor:pointer;${hex ? "" : "opacity:0.45;"}"
          >
        </div>
      `;
    }

    function getActivePreviewInfo() {
      const cfg = customCfg;
      const resolvedUrl = resolveCustomWallpaperUrl(cfg, customWallpaperUrl);
      const hasSource = Boolean(cfg.wallpaper_source || customWallpaperUrl);
      const isLocal = cfg.wallpaper_source === "local" || Boolean(customWallpaperUrl);
      return {
        hasSource,
        url: resolvedUrl,
        isLocal,
        enabled: Boolean(cfg.enabled)
      };
    }

    function syncCustomPanelUi() {
      const panel = containerEl.querySelector(".theme-custom-panel");
      if (!panel) return;
      const cfg = customCfg;
      const usingLocal = Boolean(customWallpaperUrl) || cfg.wallpaper_source === "local";
      const urlValue = cfg.wallpaper_source && cfg.wallpaper_source !== "local" ? cfg.wallpaper_source : "";
      const alphaPct = Math.round(clampNumber(cfg.wallpaper_alpha, 0, 1, 0.48) * 100);
      const surfacePct = Math.round(clampNumber(cfg.surface_alpha, 0.35, 1, 0.84) * 100);
      const blurPx = Math.round(clampNumber(cfg.wallpaper_blur_px, 0, 40, 0));

      const enableSw = panel.querySelector('[data-role="customThemeEnableSwitch"]');
      if (enableSw) {
        enableSw.classList.toggle("on", Boolean(cfg.enabled));
        enableSw.setAttribute("aria-checked", cfg.enabled ? "true" : "false");
      }

      const chooseBtn = panel.querySelector('[data-role="customWallpaperChooseBtn"]');
      if (chooseBtn) chooseBtn.classList.toggle("active", usingLocal);

      const clearBtn = panel.querySelector('[data-role="customWallpaperClearBtn"]');
      if (clearBtn) clearBtn.disabled = !(cfg.wallpaper_source || customWallpaperUrl);

      const urlInput = panel.querySelector('[data-role="customWallpaperUrlInput"]');
      if (urlInput && document.activeElement !== urlInput) {
        urlInput.value = urlValue;
      }

      const previewBox = panel.querySelector('[data-role="customWallpaperPreview"]');
      const previewImg = panel.querySelector('[data-role="customWallpaperPreviewImg"]');
      const previewTitle = panel.querySelector('[data-role="customWallpaperPreviewTitle"]');
      const previewSub = panel.querySelector('[data-role="customWallpaperPreviewSub"]');
      const info = getActivePreviewInfo();
      if (previewBox) {
        previewBox.classList.toggle("hidden", !info.hasSource || !info.url);
        if (previewImg && info.url) {
          if (previewImg.getAttribute("src") !== info.url) {
            previewImg.style.display = "";
            previewImg.src = info.url;
          }
        } else if (previewImg) {
          previewImg.removeAttribute("src");
        }
        if (previewTitle) {
          previewTitle.textContent = info.enabled
            ? lt("Wallpaper active", "カスタム壁紙を適用中")
            : lt("Wallpaper paused (enable switch above)", "壁紙は一時停止中（上のスイッチで有効化）");
        }
        if (previewSub) {
          previewSub.textContent = info.isLocal
            ? lt("Stored local image", "保存済みローカル画像")
            : (urlValue || "");
        }
      }

      const syncSlider = (role, val, text) => {
        const sl = panel.querySelector(`[data-role="${role}"]`);
        const lbl = panel.querySelector(`[data-val-role="${role}"]`);
        if (sl && document.activeElement !== sl) sl.value = String(val);
        if (lbl) lbl.textContent = text;
      };
      syncSlider("customWallpaperAlpha", alphaPct, `${alphaPct}%`);
      syncSlider("customSurfaceAlpha", surfacePct, `${surfacePct}%`);
      syncSlider("customWallpaperBlur", blurPx, `${blurPx}px`);

      const fitSel = panel.querySelector('[data-role="customWallpaperFitSelect"]');
      if (fitSel && document.activeElement !== fitSel) {
        fitSel.value = cfg.wallpaper_fit || "cover";
      }

      const defaults = {
        accent_hex: "#e5a94c",
        accent_secondary_hex: "#4cc9a0",
        canvas_hex: "#0e0f12"
      };
      panel.querySelectorAll("[data-custom-color]").forEach((input) => {
        const key = input.dataset.customColor;
        const hex = cfg[key] || null;
        if (document.activeElement !== input) {
          input.value = hex || defaults[key] || "#e5a94c";
        }
        input.style.opacity = hex ? "1" : "0.45";
      });
      panel.querySelectorAll("[data-custom-color-clear]").forEach((btn) => {
        const key = btn.dataset.customColorClear;
        btn.disabled = !cfg[key];
      });

      const cssInput = panel.querySelector('[data-role="customCssInput"]');
      if (cssInput && document.activeElement !== cssInput) {
        cssInput.value = cfg.custom_css || "";
      }
    }

    function renderCustomMode() {
      const cfg = customCfg;
      const usingLocal = Boolean(customWallpaperUrl) || cfg.wallpaper_source === "local";
      const urlValue = cfg.wallpaper_source && cfg.wallpaper_source !== "local" ? cfg.wallpaper_source : "";
      const alphaPct = Math.round(clampNumber(cfg.wallpaper_alpha, 0, 1, 0.48) * 100);
      const surfacePct = Math.round(clampNumber(cfg.surface_alpha, 0.35, 1, 0.84) * 100);
      const blurPx = Math.round(clampNumber(cfg.wallpaper_blur_px, 0, 40, 0));
      const previewInfo = getActivePreviewInfo();
      const applyLabel = lt("Apply", "適用");

      containerEl.innerHTML = `
        ${renderModeRow()}
        <div class="theme-custom-panel">
          <div class="theme-custom-row" style="display:flex;justify-content:space-between;align-items:center;gap:8px">
            <span style="font-size:12px;font-weight:650">${escapeHtml(t("wallpaper_enable", "Custom Wallpaper"))}</span>
            <button
              class="switch ${cfg.enabled ? "on" : ""}"
              id="${escapeHtml(cid("customThemeEnableSwitch"))}"
              data-role="customThemeEnableSwitch"
              type="button"
              role="switch"
              aria-checked="${cfg.enabled ? "true" : "false"}"
              aria-label="${escapeHtml(t("wallpaper_enable", "Custom Wallpaper"))}"
            ></button>
          </div>

          <div class="theme-custom-row" style="display:flex;gap:6px;align-items:center;flex-wrap:wrap">
            <button class="chip ${usingLocal ? "active" : ""}" id="${escapeHtml(cid("customWallpaperChooseBtn"))}" data-role="customWallpaperChooseBtn" type="button">${escapeHtml(t("wallpaper_choose", "Choose Image"))}</button>
            <button class="chip" id="${escapeHtml(cid("customWallpaperClearBtn"))}" data-role="customWallpaperClearBtn" type="button" ${cfg.wallpaper_source || customWallpaperUrl ? "" : "disabled"}>${escapeHtml(t("wallpaper_clear", "Clear"))}</button>
            <input type="file" id="${escapeHtml(cid("customWallpaperFileInput"))}" data-role="customWallpaperFileInput" accept=".png,.jpg,.jpeg,.webp,.gif,.avif,image/png,image/jpeg,image/webp,image/gif,image/avif" style="display:none">
          </div>

          <div class="theme-wallpaper-url-row">
            <input
              class="text-input"
              id="${escapeHtml(cid("customWallpaperUrlInput"))}"
              data-role="customWallpaperUrlInput"
              type="text"
              value="${escapeHtml(urlValue)}"
              placeholder="${escapeHtml(t("wallpaper_url_placeholder", "Image URL (https://...)..."))}"
            >
            <button
              class="btn btn-sm btn-accent"
              id="${escapeHtml(cid("customWallpaperApplyBtn"))}"
              data-role="customWallpaperApplyBtn"
              type="button"
            >${escapeHtml(applyLabel)}</button>
          </div>

          <div class="theme-wallpaper-preview ${previewInfo.hasSource && previewInfo.url ? "" : "hidden"}" id="${escapeHtml(cid("customWallpaperPreview"))}" data-role="customWallpaperPreview">
            <img class="theme-wallpaper-preview-thumb" data-role="customWallpaperPreviewImg" src="${escapeHtml(previewInfo.url || "")}" alt="">
            <div class="theme-wallpaper-preview-meta">
              <strong class="truncate" data-role="customWallpaperPreviewTitle">${escapeHtml(previewInfo.enabled ? lt("Wallpaper active", "カスタム壁紙を適用中") : lt("Wallpaper paused (enable switch above)", "壁紙は一時停止中（上のスイッチで有効化）"))}</strong>
              <span class="mono truncate" data-role="customWallpaperPreviewSub">${escapeHtml(previewInfo.isLocal ? lt("Stored local image", "保存済みローカル画像") : urlValue)}</span>
            </div>
          </div>

          ${renderCustomSliderRow("customWallpaperAlpha", t("wallpaper_alpha", "Wallpaper Opacity"), 0, 100, 1, alphaPct, (v) => `${v}%`)}
          ${renderCustomSliderRow("customSurfaceAlpha", t("surface_alpha", "Panel Opacity"), 35, 100, 1, surfacePct, (v) => `${v}%`)}
          ${renderCustomSliderRow("customWallpaperBlur", t("wallpaper_blur", "Blur (px)"), 0, 40, 1, blurPx, (v) => `${v}px`)}

          <label class="theme-custom-row" for="${escapeHtml(cid("customWallpaperFitSelect"))}" style="display:flex;justify-content:space-between;align-items:center;gap:10px;font-size:12px">
            <span>${escapeHtml(t("wallpaper_fit", "Image Fit"))}</span>
            <select class="text-input" id="${escapeHtml(cid("customWallpaperFitSelect"))}" data-role="customWallpaperFitSelect" style="font-size:12px;padding:3px 6px;max-width:140px">
              <option value="cover" ${cfg.wallpaper_fit === "cover" ? "selected" : ""}>Cover</option>
              <option value="contain" ${cfg.wallpaper_fit === "contain" ? "selected" : ""}>Contain</option>
              <option value="stretch" ${cfg.wallpaper_fit === "stretch" ? "selected" : ""}>Stretch</option>
              <option value="auto" ${cfg.wallpaper_fit === "auto" ? "selected" : ""}>Auto</option>
            </select>
          </label>

          ${renderCustomColorRow("accent_hex", t("custom_accent", "Accent Color"), cfg.accent_hex, "#e5a94c")}
          ${renderCustomColorRow("accent_secondary_hex", t("custom_secondary", "Secondary Accent"), cfg.accent_secondary_hex, "#4cc9a0")}
          ${renderCustomColorRow("canvas_hex", t("custom_canvas", "Canvas Color"), cfg.canvas_hex, "#0e0f12")}

          <label class="theme-custom-row" for="${escapeHtml(cid("customCssInput"))}" style="font-size:12px;font-weight:650">${escapeHtml(t("custom_css_label", "Custom CSS"))}</label>
          <textarea
            class="text-input mono"
            id="${escapeHtml(cid("customCssInput"))}"
            data-role="customCssInput"
            rows="4"
            spellcheck="false"
            style="width:100%;font-size:11px;line-height:1.5;resize:vertical"
            placeholder=":root { --radius-md: 10px; }"
          >${escapeHtml(cfg.custom_css || "")}</textarea>

          <div style="display:flex;gap:6px;flex-wrap:wrap">
            <button class="chip" id="${escapeHtml(cid("customThemeResetBtn"))}" data-role="customThemeResetBtn" type="button">${escapeHtml(t("custom_reset", "Reset"))}</button>
            <button class="chip" id="${escapeHtml(cid("customThemeExportBtn"))}" data-role="customThemeExportBtn" type="button">${escapeHtml(t("custom_export", "Export JSON"))}</button>
            <button class="chip" id="${escapeHtml(cid("customThemeImportBtn"))}" data-role="customThemeImportBtn" type="button">${escapeHtml(t("custom_import", "Import JSON"))}</button>
            <input type="file" id="${escapeHtml(cid("customThemeImportInput"))}" data-role="customThemeImportInput" accept="application/json,.json" style="display:none">
          </div>
        </div>
      `;
    }

    function render() {
      if (studioMode === "custom") {
        renderCustomMode();
        bindEvents();
        return;
      }

      const visible = getFilteredThemes();
      const tintAllowed = getMeta(committedId).allowsAdaptiveTint;

      containerEl.innerHTML = `
        ${renderModeRow()}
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
            id="${escapeHtml(cid("themeStudioTintSwitch"))}"
            data-role="themeStudioTintSwitch"
            type="button"
            role="switch"
            aria-checked="${adaptiveTint ? "true" : "false"}"
            aria-label="${escapeAttrLabel(t("adaptive_tint_label", "Album Art Tint on Playback Bar"))}"
            ${tintAllowed ? "" : 'disabled aria-disabled="true" style="opacity:0.48;cursor:not-allowed"'}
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
      // Keep the tint switch honest when the committed theme changes without a re-render.
      const tintSwitch = containerEl.querySelector('[data-role="themeStudioTintSwitch"]');
      if (tintSwitch) {
        const allowed = Boolean(getMeta(committedId).allowsAdaptiveTint);
        tintSwitch.disabled = !allowed;
        tintSwitch.setAttribute("aria-disabled", allowed ? "false" : "true");
        if (allowed) {
          tintSwitch.style.removeProperty("opacity");
          tintSwitch.style.removeProperty("cursor");
        } else {
          tintSwitch.style.opacity = "0.48";
          tintSwitch.style.cursor = "not-allowed";
        }
      }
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

    function bindCustomEvents() {
      const panel = containerEl.querySelector(".theme-custom-panel");
      if (!panel) return;

      const enableSwitch = panel.querySelector('[data-role="customThemeEnableSwitch"]');
      if (enableSwitch) {
        enableSwitch.addEventListener("click", () => {
          const nextOn = !customCfg.enabled;
          enableSwitch.classList.toggle("on", nextOn);
          enableSwitch.setAttribute("aria-checked", nextOn ? "true" : "false");
          commitCustom({ enabled: nextOn }, { persist: true });
        });
      }

      const chooseBtn = panel.querySelector('[data-role="customWallpaperChooseBtn"]');
      const fileInput = panel.querySelector('[data-role="customWallpaperFileInput"]');
      if (chooseBtn && fileInput) {
        chooseBtn.addEventListener("click", () => fileInput.click());
        fileInput.addEventListener("change", () => {
          const file = fileInput.files && fileInput.files[0];
          fileInput.value = "";
          if (!file) return;
          if (onUploadWallpaper) {
            try { onUploadWallpaper(file); } catch (_) {}
            return;
          }
          const reader = new FileReader();
          reader.addEventListener("load", () => {
            customWallpaperUrl = String(reader.result || "");
            commitCustom({ enabled: true, wallpaper_source: "local" }, { persist: true });
          });
          reader.readAsDataURL(file);
        });
      }

      const clearBtn = panel.querySelector('[data-role="customWallpaperClearBtn"]');
      if (clearBtn) {
        clearBtn.addEventListener("click", () => {
          customWallpaperUrl = "";
          commitCustom({ wallpaper_source: null }, { persist: true });
          if (onClearWallpaper) {
            try { onClearWallpaper(); } catch (_) {}
          }
        });
      }

      const urlInput = panel.querySelector('[data-role="customWallpaperUrlInput"]');
      const applyBtn = panel.querySelector('[data-role="customWallpaperApplyBtn"]');
      const previewImg = panel.querySelector('[data-role="customWallpaperPreviewImg"]');
      const previewSub = panel.querySelector('[data-role="customWallpaperPreviewSub"]');
      if (previewImg) {
        previewImg.addEventListener("error", () => {
          if (!previewImg.getAttribute("src")) return;
          previewImg.style.display = "none";
          if (previewSub) {
            previewSub.textContent = lt("Image failed to load", "画像を読み込めませんでした");
          }
        });
        previewImg.addEventListener("load", () => {
          previewImg.style.display = "";
        });
      }

      let suppressBlurChange = false;
      const applyWallpaperInput = (rawValue) => {
        const parsed = classifyWallpaperInput(rawValue);
        if (parsed.kind === "empty") {
          customWallpaperUrl = "";
          if (urlInput) urlInput.value = "";
          commitCustom({ wallpaper_source: null }, { persist: true });
          return;
        }
        if (parsed.kind === "local_path") {
          onToast?.(
            "warn",
            lt(
              "Local file paths cannot be imported directly. Click Choose Image to upload a local file.",
              "ローカルパスは直接指定できません。「画像を選択」から画像ファイルをアップロードしてください。"
            )
          );
          return;
        }
        customWallpaperUrl = "";
        if (urlInput) urlInput.value = parsed.value;
        commitCustom({ enabled: true, wallpaper_source: parsed.value }, { persist: true });
      };

      if (applyBtn && urlInput) {
        applyBtn.addEventListener("pointerdown", () => {
          suppressBlurChange = true;
          setTimeout(() => { suppressBlurChange = false; }, 250);
        });
        applyBtn.addEventListener("click", () => {
          suppressBlurChange = false;
          applyWallpaperInput(urlInput.value);
        });
      }
      if (urlInput) {
        urlInput.addEventListener("keydown", (e) => {
          if (e.isComposing || e.keyCode === 229) return;
          if (e.key === "Enter") {
            e.preventDefault();
            suppressBlurChange = true;
            setTimeout(() => { suppressBlurChange = false; }, 250);
            applyWallpaperInput(urlInput.value);
          }
        });
        urlInput.addEventListener("change", () => {
          if (suppressBlurChange) {
            suppressBlurChange = false;
            return;
          }
          applyWallpaperInput(urlInput.value);
        });
      }

      const alphaSlider = panel.querySelector('[data-role="customWallpaperAlpha"]');
      if (alphaSlider) {
        alphaSlider.addEventListener("input", () => {
          const label = panel.querySelector('[data-val-role="customWallpaperAlpha"]');
          if (label) label.textContent = `${alphaSlider.value}%`;
          commitCustom({ wallpaper_alpha: Number(alphaSlider.value) / 100 }, { persist: false, syncUi: false });
        });
        alphaSlider.addEventListener("change", () => {
          commitCustom({ wallpaper_alpha: Number(alphaSlider.value) / 100 }, { persist: true });
        });
      }

      const surfaceSlider = panel.querySelector('[data-role="customSurfaceAlpha"]');
      if (surfaceSlider) {
        surfaceSlider.addEventListener("input", () => {
          const label = panel.querySelector('[data-val-role="customSurfaceAlpha"]');
          if (label) label.textContent = `${surfaceSlider.value}%`;
          commitCustom({ surface_alpha: Number(surfaceSlider.value) / 100 }, { persist: false, syncUi: false });
        });
        surfaceSlider.addEventListener("change", () => {
          commitCustom({ surface_alpha: Number(surfaceSlider.value) / 100 }, { persist: true });
        });
      }

      const blurSlider = panel.querySelector('[data-role="customWallpaperBlur"]');
      if (blurSlider) {
        blurSlider.addEventListener("input", () => {
          const label = panel.querySelector('[data-val-role="customWallpaperBlur"]');
          if (label) label.textContent = `${blurSlider.value}px`;
          commitCustom({ wallpaper_blur_px: Number(blurSlider.value) }, { persist: false, syncUi: false });
        });
        blurSlider.addEventListener("change", () => {
          commitCustom({ wallpaper_blur_px: Number(blurSlider.value) }, { persist: true });
        });
      }

      const fitSelect = panel.querySelector('[data-role="customWallpaperFitSelect"]');
      if (fitSelect) {
        fitSelect.addEventListener("change", () => {
          commitCustom({ wallpaper_fit: fitSelect.value }, { persist: true });
        });
      }

      panel.querySelectorAll("[data-custom-color]").forEach((input) => {
        const key = input.dataset.customColor;
        input.addEventListener("input", () => commitCustom({ enabled: true, [key]: input.value }, { persist: false }));
        input.addEventListener("change", () => commitCustom({ enabled: true, [key]: input.value }, { persist: true }));
      });
      panel.querySelectorAll("[data-custom-color-clear]").forEach((btn) => {
        btn.addEventListener("click", () => {
          commitCustom({ [btn.dataset.customColorClear]: null }, { persist: true });
        });
      });

      const cssInput = panel.querySelector('[data-role="customCssInput"]');
      if (cssInput) {
        cssInput.addEventListener("input", () => {
          const hasCss = Boolean(cssInput.value.trim());
          commitCustom(
            hasCss ? { enabled: true, custom_css: cssInput.value } : { custom_css: null },
            { persist: false }
          );
        });
        cssInput.addEventListener("change", () => {
          const hasCss = Boolean(cssInput.value.trim());
          commitCustom(
            hasCss ? { enabled: true, custom_css: cssInput.value } : { custom_css: null },
            { persist: true }
          );
        });
      }

      const resetBtn = panel.querySelector('[data-role="customThemeResetBtn"]');
      if (resetBtn) {
        resetBtn.addEventListener("click", () => {
          const hadLocal = customCfg.wallpaper_source === "local" || Boolean(customWallpaperUrl);
          customWallpaperUrl = "";
          commitCustom(DEFAULT_CUSTOM_THEME, { persist: true, rerender: true });
          if (hadLocal && onClearWallpaper) {
            try { onClearWallpaper(); } catch (_) {}
          }
        });
      }

      const exportBtn = panel.querySelector('[data-role="customThemeExportBtn"]');
      if (exportBtn) {
        exportBtn.addEventListener("click", () => exportCustomThemeJson({ ...customCfg }));
      }

      const importBtn = panel.querySelector('[data-role="customThemeImportBtn"]');
      const importInput = panel.querySelector('[data-role="customThemeImportInput"]');
      if (importBtn && importInput) {
        importBtn.addEventListener("click", () => importInput.click());
        importInput.addEventListener("change", () => {
          const file = importInput.files && importInput.files[0];
          importInput.value = "";
          if (!file) return;
          const reader = new FileReader();
          reader.addEventListener("load", () => {
            let parsed = null;
            try {
              parsed = JSON.parse(String(reader.result || ""));
            } catch (_) {
              parsed = null;
            }
            if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
              onToast?.("error", lt("Invalid custom theme JSON file.", "有効なカスタムテーマJSONファイルではありません。"));
              return;
            }
            const nextNorm = normalizeCustomTheme(parsed);
            if (nextNorm.wallpaper_source !== "local") customWallpaperUrl = "";
            commitCustom(nextNorm, { persist: true, rerender: true });
            onToast?.("info", lt("Imported custom theme JSON.", "カスタムテーマJSONを読み込みました。"));
          });
          reader.readAsText(file);
        });
      }
    }

    function bindEvents() {
      containerEl.querySelectorAll("[data-studio-mode]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const next = btn.dataset.studioMode === "custom" ? "custom" : "presets";
          if (next !== studioMode) {
            studioMode = next;
            render();
          }
        });
      });

      if (studioMode === "custom") {
        bindCustomEvents();
        return;
      }

      containerEl.querySelectorAll("[data-theme-filter]").forEach((btn) => {
        btn.addEventListener("click", () => {
          activeFilter = btn.dataset.themeFilter || "all";
          render();
        });
      });

      const grid = containerEl.querySelector(".theme-studio-grid");
      const cards = Array.from(containerEl.querySelectorAll(".theme-studio-card"));

      // Columns are derived from the real layout so Up/Down move by one visual row.
      // Falls back to 3 when layout metrics are unavailable (headless/zero rects).
      function gridColumnCount() {
        const first = cards[0];
        if (!first || typeof first.getBoundingClientRect !== "function") return 3;
        let firstRect = null;
        try {
          firstRect = first.getBoundingClientRect();
        } catch (_) {
          return 3;
        }
        const finite = (v) => typeof v === "number" && Number.isFinite(v);
        const hasMetrics =
          firstRect &&
          finite(firstRect.top) &&
          (firstRect.top !== 0 || firstRect.left !== 0 || firstRect.width !== 0 || firstRect.height !== 0);
        if (!hasMetrics) return 3;
        const firstTop = Math.round(firstRect.top);
        let sameRow = 0;
        cards.forEach((card) => {
          let rect = null;
          try {
            rect = card.getBoundingClientRect();
          } catch (_) {
            return;
          }
          if (rect && finite(rect.top) && Math.round(rect.top) === firstTop) sameRow += 1;
        });
        return Math.max(1, sameRow || 3);
      }

      cards.forEach((card, idx) => {
        const id = card.dataset.themeId;
        card.addEventListener("mouseenter", () => previewTheme(id));
        card.addEventListener("focus", () => previewTheme(id));
        card.addEventListener("click", () => commitTheme(id));
        card.addEventListener("keydown", (e) => {
          const cols = gridColumnCount();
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

      const tintSwitch = containerEl.querySelector('[data-role="themeStudioTintSwitch"]');
      if (tintSwitch) {
        tintSwitch.addEventListener("click", () => {
          if (!getMeta(committedId).allowsAdaptiveTint) return;
          adaptiveTint = !adaptiveTint;
          tintSwitch.classList.toggle("on", adaptiveTint);
          tintSwitch.setAttribute("aria-checked", adaptiveTint ? "true" : "false");
          setAdaptiveTint(adaptiveTint);
          if (onToggleTint) onToggleTint(adaptiveTint);
        });
      }
    }

    function revertPreviewToCommitted() {
      previewTheme(committedId);
      customCfg = { ...committedCustom };
      customWallpaperUrl = committedWallpaperUrl;
      applyCustomTheme(committedCustom, { wallpaperUrl: committedWallpaperUrl });
      if (studioMode === "custom") syncCustomPanelUi();
      if (onEscape) onEscape();
    }

    if (containerEl._rytmClickStopHandler) {
      containerEl.removeEventListener("click", containerEl._rytmClickStopHandler);
    }
    const onContainerClick = (e) => {
      e.stopPropagation();
    };
    containerEl._rytmClickStopHandler = onContainerClick;
    containerEl.addEventListener("click", onContainerClick);

    if (containerEl._rytmKeydownHandler) {
      containerEl.removeEventListener("keydown", containerEl._rytmKeydownHandler);
    }
    const onContainerKeydown = (e) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key !== "Escape") return;
      e.preventDefault();
      revertPreviewToCommitted();
    };
    containerEl._rytmKeydownHandler = onContainerKeydown;
    containerEl.addEventListener("keydown", onContainerKeydown);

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
        const sw = containerEl.querySelector('[data-role="themeStudioTintSwitch"]');
        if (sw) {
          sw.classList.toggle("on", adaptiveTint);
          sw.setAttribute("aria-checked", adaptiveTint ? "true" : "false");
        }
      },
      getCommitted() {
        return committedId;
      },
      setCustomTheme(cfg, wallpaperUrl) {
        customCfg = normalizeCustomTheme(cfg || DEFAULT_CUSTOM_THEME);
        if (typeof wallpaperUrl === "string") customWallpaperUrl = wallpaperUrl;
        committedCustom = { ...customCfg };
        committedWallpaperUrl = customWallpaperUrl;
        applyCustomTheme(customCfg, { wallpaperUrl: customWallpaperUrl });
        if (studioMode === "custom") {
          if (containerEl.querySelector(".theme-custom-panel")) syncCustomPanelUi();
          else render();
        }
      },
      getCustomTheme() {
        return { ...customCfg };
      },
      setStudioMode(mode) {
        const next = mode === "custom" ? "custom" : "presets";
        if (next === studioMode) return;
        studioMode = next;
        render();
      },
      rerender: render
    };
  }

  const themeObserver = new MutationObserver((mutations) => {
    for (const m of mutations) {
      if (m.type === "attributes" && m.attributeName === "data-theme") {
        invalidateColorCache();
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
    invalidateColorCache,
    renderThemeStudioGrid,
    DEFAULT_CUSTOM_THEME,
    normalizeCustomTheme,
    applyCustomTheme,
    onChange(fn) {
      if (typeof fn !== "function") return () => {};
      subscribers.add(fn);
      return () => subscribers.delete(fn);
    }
  };
})();
