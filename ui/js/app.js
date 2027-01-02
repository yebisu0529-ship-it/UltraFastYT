(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const rowIcon = (shapes) => `<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${shapes}</svg>`;
  RYTM.rowIcons = Object.freeze({
    like: rowIcon('<path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"/>'),
    more: rowIcon('<circle cx="12" cy="5" r="1"/><circle cx="12" cy="12" r="1"/><circle cx="12" cy="19" r="1"/>'),
    grip: rowIcon('<circle cx="9" cy="6" r="1"/><circle cx="15" cy="6" r="1"/><circle cx="9" cy="12" r="1"/><circle cx="15" cy="12" r="1"/><circle cx="9" cy="18" r="1"/><circle cx="15" cy="18" r="1"/>'),
    add: rowIcon('<path d="M12 5v14M5 12h14"/>'),
    playNext: rowIcon('<path d="M3 6h8M3 12h8M3 18h18"/><path d="m15 5 6 4-6 4z"/>'),
    playlistAdd: rowIcon('<path d="M3 6h18M3 12h18M3 18h8"/><path d="M18 15v6M15 18h6"/>'),
    remove: rowIcon('<path d="M6 6l12 12M18 6 6 18"/>'),
    hide: rowIcon('<path d="M10.7 5.1A10.7 10.7 0 0 1 12 5c7 0 10 7 10 7a18.5 18.5 0 0 1-2.2 3.2M6.6 6.6A13.5 13.5 0 0 0 2 12s3 7 10 7a9.7 9.7 0 0 0 5.4-1.6M9.9 9.9a3 3 0 0 0 4.2 4.2M2 2l20 20"/>')
  });

  const SB_VIDEO_CATS = ["sponsor", "selfpromo", "interaction", "intro", "outro", "music_offtopic"];
  const FALLBACK_THEMES = [
    { id: "studio-noir", label: "Studio Noir", allowsAdaptiveTint: true },
    { id: "kyoto-washi", label: "Kyoto Washi", allowsAdaptiveTint: false },
    { id: "oled-ink", label: "OLED Ink", allowsAdaptiveTint: true },
    { id: "braun-atelier", label: "Braun Atelier", allowsAdaptiveTint: false },
    { id: "mcintosh-blue", label: "McIntosh Blue", allowsAdaptiveTint: false },
    { id: "nord-frost", label: "Nord Frost", allowsAdaptiveTint: false },
    { id: "tokyo-rain", label: "Tokyo Rain", allowsAdaptiveTint: true },
    { id: "sakura-dusk", label: "Sakura Dusk", allowsAdaptiveTint: true },
    { id: "matcha-zen", label: "Matcha Zen", allowsAdaptiveTint: false },
    { id: "amber-tape", label: "Amber Tape", allowsAdaptiveTint: false },
    { id: "swiss-gallery", label: "Swiss Gallery", allowsAdaptiveTint: false },
    { id: "catppuccin-mocha", label: "Catppuccin Mocha", allowsAdaptiveTint: true },
    { id: "cyber-neon", label: "Cyber Neon", allowsAdaptiveTint: true },
    { id: "sunset-lofi", label: "Sunset Lo-Fi", allowsAdaptiveTint: true },
    { id: "emerald-vinyl", label: "Emerald Vinyl", allowsAdaptiveTint: true },
    { id: "aurora-glass", label: "Aurora Glass", allowsAdaptiveTint: true },
    { id: "crimson-studio", label: "Crimson Studio", allowsAdaptiveTint: true },
    { id: "pastel-cream", label: "Pastel Cream", allowsAdaptiveTint: false },
    { id: "ocean-abyss", label: "Ocean Abyss", allowsAdaptiveTint: true },
    { id: "monochrome-zen", label: "Monochrome Zen", allowsAdaptiveTint: false }
  ];

  const state = {
    health: { ram_mb: null, rustyoutube_compiled: true, youtube_axis_enabled: true, axis: "music" },
    config: null,
    snapshot: null,
    signalPath: null,
    loudness: null,
    axis: "music",
    axisMoves: 0,
    axisSeen: 0,
    view: "home",
    chartsCountry: "JP",
    chartsGenre: null,
    chartsGenreParams: null,
    chartsGenreCatalog: [],
    chartsGenreCatalogCountry: null,
    chartsSort: "ranking",
    chartsRollMap: {},
    chartsLoading: false,
    chartsReqSeq: 0,
    chartsError: false,
    chartsCache: new Map(),
    homeLoading: false,
    homeReqSeq: 0,
    homeError: false,
    homeData: null,
    chartsData: null,
    likedTracks: [],
    playlists: [],
    historyTracks: [],
    stats: null,
    cache: null,
    auth: {
      signed_in: false,
      name: null,
      handle: null,
      email: null,
      avatar_url: null,
      is_premium: false,
      auth_source: "none"
    },
    accountMenuOpen: false,
    themeStudioOpen: false,
    sleepPopoverOpen: false,
    repeatPopoverOpen: false,
    committedTheme: "studio-noir",
    previewTheme: null,
    wallpaperBust: 0,
    homePlaybackOpen: false,
    homeHeroMenuOpen: false,
    homeNewPlaylistOpen: false,
    pendingHandoffId: null,
    pendingPreviewSignIn: false,
    nextPrefetchedKey: null,
    lastVideoIdForPrefetch: null,
    sleepTimer: { active: false, mode: "off", remaining_ms: 0, fading: false },
    sleepSelectedPreset: null,
    lastSleepSyncAt: Date.now(),
    lastSleepPollAt: 0,
    cloudLiked: [],
    cloudPlaylists: [],
    cloudHistory: [],
    cloudLoaded: false,
    cloudLoading: false,
    cloudError: null,
    activeCloudPlaylist: null,
    selectedLocalPlaylistId: null,
    sponsorSegments: [],
    queueOpen: false,
    queueReturnFocus: null,
    queueDragging: false,
    pendingQueueSync: false,
    lastQueueFingerprint: null,
    repeatSeq: 0,
    repeatOptimisticUntil: 0,
    repeatOptimisticValue: null,
    stageLyricsFocus: null,
    stageArtExpanded: false,
    stageQueueCollapsed: readStagePreference("rytm_stage_queue_collapsed"),
    stageMvOptIn: readStagePreference("rytm_stage_mv_optin"),
    lastTrackId: null,
    lastPosSyncAt: Date.now(),
    lastSyncedPosMs: 0,
    abPendingA: null,
    updateStatus: null,
    currentWaveform: null,
    currentWaveformTrackId: null,
    currentWaveformRevision: -1,
    currentWaveformEpoch: null,
    waveformFetchSeq: 0,
    chordChart: null,
    sheetsageStatus: null
  };

  let popoverStudioCtrl = null;
  let settingsStudioCtrl = null;
  let updatePollTimer = null;
  let updatePollInFlight = false;
  let updatePollFailures = 0;
  let updateCheckInFlight = false;
  let startupUpdateTimer = null;
  const modalFocus = new WeakMap();
  const musicDurations = new Map();
  const musicRates = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
  let transportQueue = Promise.resolve();
  let transportSeq = 0;
  let snapshotSeq = 0;
  let pendingResync = null;
  let seekSeq = 0;
  let lyricsRequest = null;
  let chordTranscribeFor = null;
  let chordChartGeneration = 0;
  let stageQueueActionPending = false;
  let stageQueueUserScrollUntil = 0;
  const stageMvCache = new Map();
  let stageMvSeq = 0;
  let stageMv = null;

  const browserAudio = {
    session: null,
    loadSeq: 0,
    lastSyncAt: 0,
    syncRequest: null,
    pendingSync: null
  };

  function tx(key, en, ja, vars = {}) {
    const translated = RYTM.i18n?.t?.(key, vars);
    if (translated && translated !== key) return translated;
    const fallback = RYTM.i18n?.getLocale?.() === "ja" ? ja : en;
    return fallback.replace(/\{(\w+)\}/g, (match, name) => vars[name] ?? match);
  }

  function trackCount(count) {
    return tx("queue_tracks_count", "{count} tracks", "{count}曲", { count });
  }

  function retryBanner(message, id) {
    return `<div class="inline-error-banner" role="alert">
      <span>${escapeHtml(message)}</span>
      <button class="btn btn-sm inline-retry-btn" id="${id}" type="button">${escapeHtml(tx("common_retry", "Retry", "再試行"))}</button>
    </div>`;
  }

  async function postJson(path, body, { signal } = {}) {
    if (typeof RYTM.api.request === "function") return RYTM.api.request("POST", path, body, { signal });
    const response = await fetch(path, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
      signal
    });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    return response.status === 204 ? null : response.json();
  }
  let settingsWriteChain = Promise.resolve();

  const prefetchState = {
    timer: null,
    controller: null,
    inFlightKey: null,
    completedKeys: new Set()
  };

  function getThemeCatalog() {
    const list = RYTM.themes?.THEMES || RYTM.themes?.LIST;
    return Array.isArray(list) && list.length ? list : FALLBACK_THEMES;
  }

  function normalizeDensityId(density) {
    if (RYTM.themes && typeof RYTM.themes.normalizeDensity === "function") {
      return RYTM.themes.normalizeDensity(density);
    }
    const raw = String(density || "").trim().toLowerCase();
    return ["compact", "standard", "comfortable"].includes(raw) ? raw : "standard";
  }

  function normalizeGlassMode(mode) {
    const value = String(mode ?? "").trim().toLowerCase();
    return value === "clear" || value === "dark" ? value : "off";
  }

  function applyDensitySetting(density, { persist = false } = {}) {
    const norm = normalizeDensityId(density);
    if (state.config) state.config.ui_density = norm;
    if (RYTM.themes && typeof RYTM.themes.applyDensity === "function") {
      RYTM.themes.applyDensity(norm);
    } else {
      document.documentElement.setAttribute("data-density", norm);
    }
    if (persist && state.config) {
      queueSettingsWrite({ ui_density: norm }).catch(() => {});
    }
    return norm;
  }

  function normalizeThemeId(id) {
    if (RYTM.themes && typeof RYTM.themes.normalize === "function") {
      return RYTM.themes.normalize(id);
    }
    const raw = String(id || "").trim().toLowerCase();
    const legacy = {
      "obsidian-vinyl": "studio-noir",
      "kyoto-paper": "kyoto-washi",
      "oled-pure": "oled-ink",
      "phosphor-studio": "amber-tape"
    };
    if (legacy[raw]) return legacy[raw];
    const catalog = getThemeCatalog();
    return catalog.some((th) => th.id === raw) ? raw : "studio-noir";
  }

  function getThemeLabel(id) {
    const canonical = normalizeThemeId(id);
    if (RYTM.themes && typeof RYTM.themes.getTitle === "function") {
      return RYTM.themes.getTitle(canonical);
    }
    const item = getThemeCatalog().find((th) => th.id === canonical);
    return item ? item.label : canonical;
  }

  function themeAllowsAdaptiveTint(id) {
    const canonical = normalizeThemeId(id);
    if (RYTM.themes && typeof RYTM.themes.getMeta === "function") {
      return Boolean(RYTM.themes.getMeta(canonical)?.allowsAdaptiveTint);
    }
    const item = getThemeCatalog().find((th) => th.id === canonical);
    return Boolean(item?.allowsAdaptiveTint);
  }

  function getCommittedTheme() {
    return normalizeThemeId(state.config?.theme || state.committedTheme || "studio-noir");
  }

  function previewThemeVisual(themeId) {
    const canonical = normalizeThemeId(themeId);
    state.previewTheme = canonical;
    if (RYTM.themes && typeof RYTM.themes.applyThemeVisual === "function") {
      RYTM.themes.applyThemeVisual(canonical);
    } else {
      document.documentElement.setAttribute("data-theme", canonical);
      const lbl = document.getElementById("themeQuickBtnLabel");
      if (lbl) lbl.textContent = getThemeLabel(canonical);
    }
    applyPalette(state.snapshot?.palette);
    return canonical;
  }

  function restoreCommittedThemeVisual() {
    const committed = getCommittedTheme();
    state.previewTheme = null;
    if (RYTM.themes && typeof RYTM.themes.applyThemeVisual === "function") {
      RYTM.themes.applyThemeVisual(committed);
    } else {
      document.documentElement.setAttribute("data-theme", committed);
      const lbl = document.getElementById("themeQuickBtnLabel");
      if (lbl) lbl.textContent = getThemeLabel(committed);
    }
    applyPalette(state.snapshot?.palette);
    return committed;
  }

  function getLatestEqConfig() {
    return RYTM.eqStudio?.eq || state.snapshot?.eq || state.config?.eq || null;
  }

  function getCustomWallpaperUrl(customCfg = state.config?.custom_theme) {
    return customCfg?.wallpaper_source === "local"
      ? RYTM.api.wallpaperUrl(state.wallpaperBust || null)
      : "";
  }

  function normalizeCustomThemeCfg(raw) {
    if (RYTM.themes && typeof RYTM.themes.normalizeCustomTheme === "function") {
      return RYTM.themes.normalizeCustomTheme(raw || {});
    }
    return { ...(raw || {}) };
  }

  function applyCurrentCustomTheme(customCfg = state.config?.custom_theme, wallpaperUrlOverride = undefined, { commit = true } = {}) {
    const norm = normalizeCustomThemeCfg(customCfg);
    if (commit && state.config) state.config.custom_theme = norm;
    const wpUrl = wallpaperUrlOverride !== undefined
      ? wallpaperUrlOverride
      : getCustomWallpaperUrl(norm);
    RYTM.themes?.applyCustomTheme?.(norm, { wallpaperUrl: wpUrl });
    lastPaletteState = null;
    return { norm, wpUrl };
  }

  function handleCustomThemeChange(nextCustom, { persist = false, source = "" } = {}) {
    const { norm, wpUrl } = applyCurrentCustomTheme(nextCustom, undefined, { commit: Boolean(persist) });
    if (source !== "popover") popoverStudioCtrl?.setCustomTheme?.(norm, wpUrl);
    if (source !== "settings") settingsStudioCtrl?.setCustomTheme?.(norm, wpUrl);
    if (persist && state.config) {
      queueSettingsWrite({ custom_theme: norm }).catch(() => {});
    }
  }

  async function handleUploadWallpaper(file) {
    try {
      if (!file || typeof file === "string") {
        return;
      }
      await RYTM.api.uploadWallpaperFile(file);
      state.wallpaperBust = Date.now();
      const base = state.config?.custom_theme || {};
      const nextCustom = normalizeCustomThemeCfg({
        ...base,
        enabled: true,
        wallpaper_source: "local",
        wallpaper_url: null
      });
      const wpUrl = RYTM.api.wallpaperUrl(state.wallpaperBust);
      applyCurrentCustomTheme(nextCustom, wpUrl);
      popoverStudioCtrl?.setCustomTheme?.(nextCustom, wpUrl);
      settingsStudioCtrl?.setCustomTheme?.(nextCustom, wpUrl);
      if (state.config) {
        await queueSettingsWrite({ custom_theme: nextCustom });
      }
      const isJa = RYTM.i18n?.getLocale?.() === "ja";
      showToast("success", isJa ? "壁紙を適用しました" : "Wallpaper applied");
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_upload_wallpaper"));
    }
  }

  async function handleClearWallpaper() {
    try {
      await RYTM.api.deleteWallpaper();
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_clear_wallpaper"));
      return;
    }
    state.wallpaperBust = Date.now();
    const base = state.config?.custom_theme || {};
    const nextCustom = normalizeCustomThemeCfg({
      ...base,
      wallpaper_source: null,
      wallpaper_url: null
    });
    applyCurrentCustomTheme(nextCustom, "");
    popoverStudioCtrl?.setCustomTheme?.(nextCustom, "");
    settingsStudioCtrl?.setCustomTheme?.(nextCustom, "");
    if (state.config) {
      await queueSettingsWrite({ custom_theme: nextCustom }).catch(() => {});
    }
    const isJa = RYTM.i18n?.getLocale?.() === "ja";
    showToast("info", isJa ? "壁紙をクリアしました" : "Wallpaper cleared");
  }

  function getThemeStudioCustomOptions(sourceKey) {
    return {
      customTheme: state.config?.custom_theme,
      customWallpaperUrl: getCustomWallpaperUrl(state.config?.custom_theme),
      onCustomChange: (nextCustom, opts = {}) => handleCustomThemeChange(nextCustom, { ...opts, source: sourceKey }),
      onUploadWallpaper: (fileOrPath) => handleUploadWallpaper(fileOrPath),
      onClearWallpaper: () => handleClearWallpaper(),
      onToast: showToast
    };
  }

  function queueSettingsWrite(buildPatch, { suppressToast = false } = {}) {
    settingsWriteChain = settingsWriteChain
      .catch(() => {})
      .then(async () => {
        if (!state.config) return null;
        // Taken once earlier writes have settled, so a failure returns to what the server last accepted.
        const prevCfg = { ...state.config };
        const patch = typeof buildPatch === "function" ? buildPatch(state.config) : buildPatch;
        const liveEq = getLatestEqConfig();
        const mergeLiveEq = liveEq && !(patch && Object.prototype.hasOwnProperty.call(patch, "eq"));
        const nextCfg = {
          ...state.config,
          ...(mergeLiveEq
            ? { eq: { ...liveEq, bands_db: Array.isArray(liveEq.bands_db) ? liveEq.bands_db.slice() : liveEq.bands_db } }
            : {}),
          ...patch
        };
        try {
          const saved = await RYTM.api.putSettings(nextCfg);
          state.config = { ...nextCfg, ...(saved && typeof saved === "object" ? saved : {}) };
          return state.config;
        } catch (err) {
          state.config = prevCfg;
          if (!suppressToast) {
            showToast("error", err?.message || RYTM.i18n.t("err_save_settings"));
          }
          throw err;
        }
      });
    return settingsWriteChain;
  }

  function commitTheme(themeId, { persist = true } = {}) {
    const canonical = normalizeThemeId(themeId);
    state.committedTheme = canonical;
    state.previewTheme = null;
    if (state.config) state.config.theme = canonical;
    if (RYTM.themes && typeof RYTM.themes.applyThemeVisual === "function") {
      RYTM.themes.applyThemeVisual(canonical);
    } else {
      document.documentElement.setAttribute("data-theme", canonical);
      const lbl = document.getElementById("themeQuickBtnLabel");
      if (lbl) lbl.textContent = getThemeLabel(canonical);
    }
    popoverStudioCtrl?.setCommitted?.(canonical);
    settingsStudioCtrl?.setCommitted?.(canonical);
    applyPalette(state.snapshot?.palette);
    if (persist && state.config) {
      queueSettingsWrite({ theme: canonical }).catch(() => {});
    }
    return canonical;
  }

  function setAdaptiveTintEnabled(enabled, { persist = true } = {}) {
    const on = Boolean(enabled);
    if (state.config) state.config.album_art_adaptive_tint = on;
    RYTM.themes?.setAdaptiveTint?.(on);
    popoverStudioCtrl?.setAdaptiveTint?.(on);
    settingsStudioCtrl?.setAdaptiveTint?.(on);
    applyPalette(state.snapshot?.palette);
    if (persist && state.config) {
      queueSettingsWrite({ album_art_adaptive_tint: on }).catch(() => {});
    }
    return on;
  }

  function isThemeStudioOpen() {
    return Boolean(state.themeStudioOpen);
  }

  function closeThemeStudio({ restoreCommitted = true } = {}) {
    const pop = document.getElementById("themeStudio");
    const btn = document.getElementById("themeQuickBtn");
    state.themeStudioOpen = false;
    pop?.classList.remove("open");
    btn?.setAttribute("aria-expanded", "false");
    if (restoreCommitted) {
      if (state.previewTheme) restoreCommittedThemeVisual();
      if (state.config) applyCurrentCustomTheme(state.config.custom_theme);
    }
  }

  function openThemeStudio(initialMode = "presets") {
    const pop = document.getElementById("themeStudio");
    const btn = document.getElementById("themeQuickBtn");
    if (!pop || !btn) return;
    setAccountMenuOpen(false);
    setHomeHeroMenuOpen(false);

    if (RYTM.themes && typeof RYTM.themes.renderThemeStudioGrid === "function") {
      popoverStudioCtrl = RYTM.themes.renderThemeStudioGrid(pop, {
        committedId: getCommittedTheme(),
        adaptiveTint: Boolean(state.config?.album_art_adaptive_tint),
        initialMode: initialMode === "custom" ? "custom" : "presets",
        ...getThemeStudioCustomOptions("popover"),
        onPreview: (id) => previewThemeVisual(id),
        onCommit: (id) => commitTheme(id, { persist: true }),
        onToggleTint: (on) => setAdaptiveTintEnabled(on, { persist: true }),
        onEscape: () => {
          closeThemeStudio({ restoreCommitted: true });
          btn.focus();
        }
      });
    } else {
      openSettingsModal();
      return;
    }

    state.themeStudioOpen = true;
    pop.classList.add("open");
    btn.setAttribute("aria-expanded", "true");
  }

  function toggleThemeStudio() {
    if (state.themeStudioOpen) {
      closeThemeStudio({ restoreCommitted: true });
    } else {
      openThemeStudio();
    }
  }

  function isYoutubeEnabled() {
    const compiled = state.health ? state.health.rustyoutube_compiled !== false : RYTM.api.bootstrap.rustyoutube_compiled;
    const cfgEnabled = state.config ? state.config.youtube_axis_enabled !== false : (state.health ? state.health.youtube_axis_enabled !== false : true);
    return Boolean(compiled && cfgEnabled);
  }

  function isPlayingSnapshot(snap) {
    if (!snap || !snap.status) return false;
    if (isBrowserAudioMode(snap) && RYTM.api.normalizeAxis(snap.axis) === "music"
        && browserAudio.session?.id === snap.current_track?.id && browserAudio.session?.failed) return false;
    return snap.status === "playing" || snap.status.state === "playing";
  }

  function getInterpolatedPosMs() {
    if (!state.snapshot) return 0;
    if (state.axis === "music" && !state.snapshot.current_track) return 0;
    if (state.axis === "music" && isBrowserAudioMode(state.snapshot) && !RYTM.api.previewMode) {
      const session = browserAudio.session;
      return session?.id === state.snapshot.current_track?.id ? browserPositionMs(session) : (state.snapshot.position_ms ?? 0);
    }
    const base = state.lastSyncedPosMs;
    if (!isPlayingSnapshot(state.snapshot) || state.axis !== "music") return base;
    const elapsed = (Date.now() - state.lastPosSyncAt) * (state.snapshot.playback_rate || 1.0);
    const dur = state.snapshot.duration_ms || 0;
    return dur > 0 ? Math.min(dur, base + elapsed) : base + elapsed;
  }

  function showToast(level, message, action = null) {
    const stack = document.getElementById("toastStack");
    if (!stack || !message) return null;
    const el = document.createElement("div");
    el.className = `toast ${level || "info"}${action ? " has-action" : ""}`;
    el.textContent = message;
    let dismissed = false;
    const dismiss = () => {
      if (dismissed) return;
      dismissed = true;
      el.style.opacity = "0";
      el.style.transform = "translateY(6px)";
      el.style.transition = "all 0.25s ease";
      setTimeout(() => el.remove(), 260);
    };
    let timer = null;
    const arm = () => {
      clearTimeout(timer);
      timer = setTimeout(dismiss, action ? 8000 : 3600);
    };
    let button = null;
    if (action) {
      button = document.createElement("button");
      button.type = "button";
      button.className = "btn btn-sm toast-action";
      button.textContent = action.label;
      button.addEventListener("click", (event) => {
        if (dismissed || event.isTrusted === false) return;
        dismiss();
        action.run();
      });
      el.appendChild(button);
      // The offer stays open while someone is reaching for it.
      for (const type of ["pointerenter", "focusin"]) el.addEventListener(type, () => clearTimeout(timer));
      for (const type of ["pointerleave", "focusout"]) el.addEventListener(type, arm);
    } else {
      el.addEventListener("click", dismiss, { once: true });
    }
    stack.appendChild(el);
    arm();
    return { dismiss, button };
  }

  function applyTheme(themeId) {
    return commitTheme(themeId, { persist: false });
  }

  let lastPaletteState = null;

  function clearAmbientPaletteVars() {
    const root = document.documentElement?.style;
    if (!root) return;
    root.removeProperty("--ambient-primary");
    root.removeProperty("--ambient-secondary");
    root.removeProperty("--surface-tint");
    const hasCustomAccent = Boolean(state.config?.custom_theme?.enabled && state.config?.custom_theme?.accent_hex);
    if (!hasCustomAccent) {
      root.removeProperty("--accent-luminous");
    }
  }

  function applyPalette(palette) {
    const docEl = document.documentElement;
    if (!docEl) return;
    const tintEnabled = Boolean(state.config?.album_art_adaptive_tint);
    const activeTheme = normalizeThemeId(docEl.getAttribute("data-theme"));
    const allowed = tintEnabled && themeAllowsAdaptiveTint(activeTheme);
    const hasCustomAccent = Boolean(state.config?.custom_theme?.enabled && state.config?.custom_theme?.accent_hex);
    const customAccent = hasCustomAccent ? String(state.config.custom_theme.accent_hex) : "";
    const rawPrimary = String(palette?.ambient_primary || "");
    const rawSecondary = String(palette?.ambient_secondary || "");
    const rawAccent = String(palette?.accent_luminous || "");
    const nextPrimary = allowed && palette ? rawPrimary : "";
    const nextSecondary = allowed && palette ? rawSecondary : "";
    const wantTintAttr = tintEnabled ? "on" : "off";

    if (
      lastPaletteState
      && lastPaletteState.activeTheme === activeTheme
      && lastPaletteState.tintEnabled === tintEnabled
      && lastPaletteState.rawPrimary === rawPrimary
      && lastPaletteState.rawSecondary === rawSecondary
      && lastPaletteState.rawAccent === rawAccent
      && lastPaletteState.customAccent === customAccent
      && docEl.dataset?.adaptiveTint === wantTintAttr
    ) {
      return;
    }

    const prevPrimary = lastPaletteState?.nextPrimary ?? null;
    const prevSecondary = lastPaletteState?.nextSecondary ?? null;
    const prevTint = lastPaletteState?.tintEnabled ?? null;
    const prevTheme = lastPaletteState?.activeTheme ?? null;
    const prevCustomAccent = lastPaletteState?.customAccent ?? null;

    lastPaletteState = {
      activeTheme,
      tintEnabled,
      rawPrimary,
      rawSecondary,
      rawAccent,
      customAccent,
      nextPrimary,
      nextSecondary
    };

    if (prevTint !== tintEnabled || docEl.dataset?.adaptiveTint !== wantTintAttr) {
      RYTM.themes?.setAdaptiveTint?.(tintEnabled);
    }

    const varsChanged =
      prevPrimary === null
      || prevPrimary !== nextPrimary
      || prevSecondary !== nextSecondary
      || prevCustomAccent !== customAccent
      || prevTheme !== activeTheme;

    if (!varsChanged) return;

    const root = docEl.style;
    root.removeProperty("--surface-tint");
    if (!hasCustomAccent) {
      root.removeProperty("--accent-luminous");
    }

    if (!allowed || !palette) {
      clearAmbientPaletteVars();
    } else {
      if (nextPrimary) root.setProperty("--ambient-primary", nextPrimary);
      else root.removeProperty("--ambient-primary");
      if (nextSecondary) root.setProperty("--ambient-secondary", nextSecondary);
      else root.removeProperty("--ambient-secondary");
    }
    RYTM.themes?.invalidateColorCache?.();
    setTimeout(() => RYTM.visualizer?.refreshThemeColors?.(), 20);
  }

  function syncAxisVisibility() {
    const enabled = isYoutubeEnabled();
    document.getElementById("axisSwitcher")?.classList.toggle("hidden", !enabled);
    document.getElementById("dockHandoffYtBtn")?.classList.toggle("hidden", !enabled);
    document.getElementById("miniHandoffBtn")?.classList.toggle("hidden", !enabled);
    if (!enabled && state.axis === "youtube") {
      setAxisUI("music");
    }
  }

  function normalizeAxisRevision(raw) {
    return typeof raw === "number" && Number.isFinite(raw) && raw > 0 ? Math.floor(raw) : 0;
  }

  function beginAxisMove(axis = null) {
    if (axis !== null) setAxisUI(axis);
    state.axisMoves += 1;
  }

  function finishAxisMove(revision = 0) {
    state.axisMoves = Math.max(0, state.axisMoves - 1);
    const rev = normalizeAxisRevision(revision);
    if (rev > state.axisSeen) state.axisSeen = rev;
  }

  function setAxisUI(axis) {
    const norm = RYTM.api.normalizeAxis(axis);
    if (norm === "youtube" && !isYoutubeEnabled()) return;
    state.axis = norm;
    document.body.classList.toggle("axis-youtube", norm === "youtube");
    document.getElementById("axisMusicBtn")?.classList.toggle("active", norm === "music");
    document.getElementById("axisYoutubeBtn")?.classList.toggle("active", norm === "youtube");
    document.getElementById("musicNav")?.classList.toggle("hidden", norm === "youtube");
    document.getElementById("youtubeNav")?.classList.toggle("hidden", norm !== "youtube");
    document.getElementById("musicViews")?.classList.toggle("hidden", norm === "youtube");
    document.getElementById("youtubeAxisRoot")?.classList.toggle("hidden", norm !== "youtube");
    if (norm === "music") {
      RYTM.youtubeAxis.deactivate();
    } else {
      teardownStageMv();
      RYTM.youtubeAxis.syncAmbientMode?.();
    }
    syncWaveformBridgeState({ notifyLyrics: true, notifyMini: true });
  }

  function buildSeedVideoFromSnapshot(id) {
    const snap = state.snapshot;
    if (!id || !snap) return null;
    if (snap.current_video && snap.current_video.id === id) return snap.current_video;
    const tr = snap.current_track;
    if (tr && tr.id === id) {
      return {
        id: tr.id,
        title: tr.title,
        channel: tr.artist,
        channel_id: tr.artist_id || null,
        channel_avatar: null,
        duration_ms: tr.duration_ms || 0,
        view_count_text: null,
        published_text: null,
        thumbnail_url: tr.thumbnail_url,
        description: null,
        is_short: false,
        chapters: []
      };
    }
    return null;
  }

  // Leaving YouTube keeps a playing video in the corner; the player's Miniplayer opens it even when paused.
  function maybeAttachCornerMini({ evenIfPaused = false } = {}) {
    const yt = RYTM.youtubeAxis;
    const mini = document.getElementById("cornerMiniCinema");
    const slot = document.getElementById("cornerMiniVideoSlot");
    const titleEl = document.getElementById("cornerMiniTitle");
    if (!yt || !mini || !slot || !yt.currentVideo || !(evenIfPaused || yt.isBackendOrLocalPlaying?.())) return false;
    if (!yt.attachCornerMini?.(slot)) return false;
    if (titleEl) titleEl.textContent = yt.currentVideo.title || "YouTube Cinema";
    mini.classList.remove("hidden");
    return true;
  }

  function hideAndDetachCornerMini({ pauseIfPlaying = false } = {}) {
    const mini = document.getElementById("cornerMiniCinema");
    const yt = RYTM.youtubeAxis;
    const wasSynced = Boolean(yt?.cornerMiniActive && yt?.isSyncedNative?.());
    if (pauseIfPlaying && yt?.cornerMiniActive) {
      const v = yt.getVideoEl?.();
      if (v && !v.paused) v.pause();
      yt.previewPlaying = false;
      clearInterval(yt.previewTick);
      yt.stopSyncLoop?.();
      yt.stopAudioTap?.();
      yt.stopCompanionAudio?.({ clearSrc: false });
    }
    yt?.detachCornerMini?.();
    mini?.classList.add("hidden");
    if (pauseIfPlaying && wasSynced) {
      RYTM.api.pause().catch(() => {});
    }
  }

  function extractAbLoopObject(raw) {
    if (!raw) return null;
    let a;
    let b;
    if (Array.isArray(raw) && raw.length >= 2) {
      a = Number(raw[0]);
      b = Number(raw[1]);
    } else if (typeof raw === "object") {
      a = Number(raw.a_ms);
      b = Number(raw.b_ms);
    } else {
      return null;
    }
    if (!Number.isFinite(a) || !Number.isFinite(b) || b <= a) return null;
    return { a_ms: Math.max(0, Math.round(a)), b_ms: Math.round(b) };
  }

  async function switchAxis(targetAxis, { mediaId = null, positionMs = null, allowCornerMini = false, handoff = false, abLoop = null } = {}) {
    const norm = RYTM.api.normalizeAxis(targetAxis);
    if (norm === "youtube" && !isYoutubeEnabled()) {
      showToast("warn", RYTM.i18n.t("yt_disabled_msg"));
      return;
    }
    if (norm === state.axis && !mediaId) return;

    if (norm === "youtube" && RYTM.youtubeAxis?.cornerMiniActive && !mediaId) {
      hideAndDetachCornerMini({ pauseIfPlaying: false });
      setAxisUI("youtube");
      RYTM.youtubeAxis.setTab("cinema");
      if (!handoff) {
        beginAxisMove();
        RYTM.api.switchAxis("youtube").then(
          (resSnap) => {
            finishAxisMove(resSnap?.axis_revision);
            if (resSnap) applySnapshot(resSnap, { skipVideoActivate: true });
          },
          () => finishAxisMove()
        );
      }
      return;
    }

    if (norm === "music" && state.axis === "youtube" && allowCornerMini && !mediaId) {
      if (maybeAttachCornerMini()) {
        setAxisUI("music");
        return;
      }
    }

    if (norm === "music") {
      hideAndDetachCornerMini({ pauseIfPlaying: false });
    }

    // P1-18: Top-bar axis toggle switches axes via RYTM.api.switchAxis(axis) cleanly
    // without unintended forced playback handoff.
    if (!handoff && !mediaId) {
      const hadActiveVideo = Boolean(RYTM.youtubeAxis?.currentVideo);
      beginAxisMove(norm);
      let resSnap = null;
      try {
        if (norm === "youtube" && !hadActiveVideo) {
          await RYTM.youtubeAxis.activate(null, null, { notifyBackend: false });
        }
        resSnap = await RYTM.api.switchAxis(norm).catch(() => null);
      } finally {
        finishAxisMove(resSnap?.axis_revision);
      }
      if (resSnap) {
        applySnapshot(resSnap, {
          skipVideoActivate: norm === "youtube" && !hadActiveVideo,
          confirmedVideoReturn: norm === "youtube" && state.axis === norm && hadActiveVideo
        });
      }
      return;
    }

    const snapBefore = state.snapshot;
    const currentPos = state.axis === "youtube"
      ? RYTM.youtubeAxis.getCurrentPositionMs()
      : getInterpolatedPosMs();
    const id = mediaId
      || (state.axis === "youtube"
        ? (RYTM.youtubeAxis.currentVideo?.id || snapBefore?.current_video?.id)
        : snapBefore?.current_track?.id)
      || null;

    const activeAudioId = snapBefore?.audio_media_id
      || (state.axis === "music" ? snapBefore?.current_track?.id : snapBefore?.current_video?.id)
      || null;
    const isSameId = Boolean(id && activeAudioId && id === activeAudioId);
    const backendOwnsAudio = !isBrowserAudioMode(snapBefore) && (
      state.axis === "music" || snapBefore?.video_mode === "synced_native"
    );
    const omitPosition = typeof positionMs !== "number" && isSameId && backendOwnsAudio;
    const handoffPos = omitPosition
      ? null
      : (typeof positionMs === "number" ? Math.max(0, Math.round(positionMs)) : Math.floor(currentPos));

    const videoHint = norm === "youtube" ? buildSeedVideoFromSnapshot(id) : null;
    const preservedAbLoop = extractAbLoopObject(abLoop) || extractAbLoopObject(snapBefore?.ab_loop);
    setAxisUI(norm);

    let handoffSent = false;
    let nextSnap = snapBefore;
    if (id) {
      state.pendingHandoffId = id;
      beginAxisMove();
      let resSnap = null;
      try {
        resSnap = await RYTM.api.handoff(norm, id, handoffPos);
        handoffSent = true;
        if (resSnap) nextSnap = resSnap;
      } catch (err) {
        showToast("error", err.message || "Handoff failed");
      } finally {
        finishAxisMove(resSnap?.axis_revision);
        if (state.pendingHandoffId === id) state.pendingHandoffId = null;
      }
      if (resSnap) applySnapshot(resSnap);
    }

    if (norm === "music" && handoff) {
      if (preservedAbLoop && !extractAbLoopObject(nextSnap?.ab_loop)) {
        const abSnap = await RYTM.api.setAbLoop(preservedAbLoop).catch(() => null);
        if (abSnap) {
          nextSnap = abSnap;
          applySnapshot(abSnap);
        }
      }
      openLyricsPlayerForTrack(nextSnap?.current_track || null);
    } else if (norm === "youtube") {
      const activatePos = typeof handoffPos === "number" ? handoffPos : (nextSnap?.position_ms ?? Math.floor(currentPos));
      const effectiveAbLoop = (nextSnap && Object.prototype.hasOwnProperty.call(nextSnap, "ab_loop"))
        ? extractAbLoopObject(nextSnap.ab_loop)
        : preservedAbLoop;
      await RYTM.youtubeAxis.activate(id, activatePos, {
        notifyBackend: !handoffSent,
        videoHint,
        abLoop: effectiveAbLoop
      });
    }
  }

  function navigateView(view) {
    closeTrackMenu?.();
    state.view = view;
    if (view !== "stage") teardownStageMv();
    document.querySelectorAll("#musicNav [data-view]").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.view === view);
    });
    document.querySelectorAll("#musicViews .view-panel").forEach((sec) => {
      sec.classList.toggle("active", sec.id === `view-${view}`);
    });

    if (view === "home") {
      if (!state.homeData && !state.homeLoading && !state.homeError) loadHomeData();
      else renderHomeView();
    }
    else if (view === "discover") renderDiscoverView();
    else if (view === "explore") loadAndRenderExplore();
    else if (view === "stage") renderStageView();
    else if (view === "eq") renderEqView();
    else if (view === "liked") loadAndRenderLiked();
    else if (view === "playlists") loadAndRenderPlaylists();
    else if (view === "history") loadAndRenderHistory();
    else if (view === "stats") loadAndRenderStats();
    else if (view === "cache") loadAndRenderCache();
    else if (view === "cloud-liked") loadAndRenderCloudView("cloud-liked");
    else if (view === "cloud-playlists") loadAndRenderCloudView("cloud-playlists");
    else if (view === "cloud-history") loadAndRenderCloudView("cloud-history");
  }

  function renderDiscoverView() {
    const el = document.getElementById("view-discover");
    if (!el || !RYTM.discoverView) return;
    RYTM.discoverView.mount(el, {
      playTrack: (tr) => playTrack(tr),
      queueTrack: (tr) => addTrackToQueue(tr, "end"),
      toggleLike: (tr) => toggleLikeTrack(tr),
      startRadio: (tr) => tr && startSmartRadio(tr),
      playTracks: async (tracks) => playQueueTracks(tracks),
      onSnapshot: (snap) => {
        if (snap) applySnapshot(snap);
      },
      onQueue: (nextQueue) => {
        if (state.snapshot && nextQueue) {
          state.snapshot.queue = nextQueue;
          syncQueueUI();
        }
      },
      toast: showToast
    });
    RYTM.discoverView.setPlayingTrackId(state.snapshot?.current_track?.id || null);
  }

  function isCloudView(view) {
    return view === "cloud-liked" || view === "cloud-playlists" || view === "cloud-history";
  }

  // =========================================================================
  // Official YouTube Music Auth & Titlebar Account Pill
  // =========================================================================
  function normalizeAuth(raw) {
    return {
      signed_in: Boolean(raw && raw.signed_in),
      name: (raw && raw.name) || null,
      handle: (raw && raw.handle) || null,
      email: (raw && raw.email) || null,
      avatar_url: (raw && raw.avatar_url) || null,
      is_premium: Boolean(raw && raw.is_premium),
      auth_source: (raw && raw.auth_source) || "none"
    };
  }

  function authDisplayName(auth) {
    return (auth && (auth.name || auth.handle || auth.email)) || "YouTube Music";
  }

  function authInitial(auth) {
    const raw = (auth && (auth.name || (auth.handle ? auth.handle.replace(/^@/, "") : "") || auth.email)) || "Y";
    return String(raw).trim().charAt(0).toUpperCase() || "Y";
  }

  function authSubline(auth) {
    if (!auth) return "";
    const parts = [];
    if (auth.handle) parts.push(auth.handle);
    if (auth.email && auth.email !== auth.handle) parts.push(auth.email);
    return parts.join(" · ");
  }

  function formatAuthSource(source) {
    const t = RYTM.i18n.t;
    const s = String(source || "none").toLowerCase();
    if (s === "none" || !s) return t("auth.source_none");
    if (s.includes("webview") || s.includes("dpapi")) return t("auth.source_webview");
    if (s.includes("cookie")) return t("auth.source_cookies");
    if (s === "preview") return t("auth.source_preview");
    return source;
  }

  function avatarHtml(auth, sizeClass = "") {
    const initial = escapeHtml(authInitial(auth));
    const cls = sizeClass ? `account-avatar ${sizeClass}` : "account-avatar";
    if (auth && auth.avatar_url) {
      return `<span class="${cls}"><img src="${escapeAttr(auth.avatar_url)}" alt="" referrerpolicy="no-referrer"><span class="account-avatar-fallback hidden">${initial}</span></span>`;
    }
    return `<span class="${cls}"><span>${initial}</span></span>`;
  }

  function attachAvatarFallbacks(root) {
    if (!root) return;
    root.querySelectorAll(".account-avatar img").forEach((img) => {
      img.addEventListener("error", () => {
        img.classList.add("hidden");
        img.parentElement?.querySelector(".account-avatar-fallback")?.classList.remove("hidden");
      }, { once: true });
    });
  }

  function setAccountMenuOpen(open) {
    const canOpen = Boolean(open && state.auth.signed_in);
    state.accountMenuOpen = canOpen;
    const pop = document.getElementById("accountPopover");
    const btn = document.getElementById("accountPillBtn");
    if (pop) pop.classList.toggle("open", canOpen);
    if (btn) btn.setAttribute("aria-expanded", String(canOpen));
  }

  function renderAccountPill() {
    const btn = document.getElementById("accountPillBtn");
    const pop = document.getElementById("accountPopover");
    const navDot = document.getElementById("cloudNavDot");
    const t = RYTM.i18n.t;
    const auth = state.auth;

    if (navDot) {
      const statusText = auth.signed_in ? `${t("auth.signed_in")}: ${authDisplayName(auth)}` : t("auth.signed_out");
      navDot.classList.toggle("online", Boolean(auth.signed_in));
      navDot.title = statusText;
      navDot.setAttribute("aria-label", statusText);
    }

    if (!btn || !pop) return;

    if (!auth.signed_in) {
      state.accountMenuOpen = false;
      btn.className = "account-pill signed-out";
      btn.setAttribute("aria-expanded", "false");
      btn.title = t("auth.sign_in_cta");
      btn.innerHTML = `
        <svg class="account-pill-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="8" r="4"/><path d="M4 20c1.5-3.6 4.5-5.5 8-5.5s6.5 1.9 8 5.5"/></svg>
        <span data-i18n="auth.sign_in">${escapeHtml(t("auth.sign_in"))}</span>
      `;
      pop.classList.remove("open");
      pop.innerHTML = "";
      return;
    }

    const displayName = authDisplayName(auth);
    const subline = authSubline(auth);
    btn.className = "account-pill signed-in";
    btn.title = subline ? `${displayName} (${subline})` : displayName;
    btn.innerHTML = `
      ${avatarHtml(auth)}
      <span class="account-name truncate">${escapeHtml(displayName)}</span>
      ${auth.is_premium ? `<span class="premium-badge">${escapeHtml(t("auth.premium"))}</span>` : ""}
      <svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" style="opacity:0.7"><polyline points="6 9 12 15 18 9"/></svg>
    `;
    attachAvatarFallbacks(btn);

    pop.innerHTML = `
      <div class="account-popover-head">
        ${avatarHtml(auth, "lg")}
        <div class="account-popover-meta">
          <div style="display:flex;align-items:center;gap:6px;min-width:0">
            <strong class="truncate" style="font-size:13px">${escapeHtml(displayName)}</strong>
            ${auth.is_premium ? `<span class="premium-badge">${escapeHtml(t("auth.premium"))}</span>` : ""}
          </div>
          ${subline ? `<div class="truncate" style="font-size:11px;color:var(--text-secondary)">${escapeHtml(subline)}</div>` : ""}
          <div class="mono truncate" style="font-size:10px;color:var(--text-muted)">${escapeHtml(formatAuthSource(auth.auth_source))}</div>
        </div>
      </div>
      <div class="account-popover-divider"></div>
      <button class="account-menu-item" data-auth-action="sync" type="button" role="menuitem">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/></svg>
        <span>${escapeHtml(t("auth.sync_cloud"))}</span>
      </button>
      <button class="account-menu-item" data-auth-action="switch" type="button" role="menuitem">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 11h-6"/><path d="m19 8 3 3-3 3"/></svg>
        <span>${escapeHtml(t("auth.switch_account"))}</span>
      </button>
      <button class="account-menu-item danger" data-auth-action="signout" type="button" role="menuitem">
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><polyline points="16 17 21 12 16 7"/><line x1="21" y1="12" x2="9" y2="12"/></svg>
        <span>${escapeHtml(t("auth.sign_out"))}</span>
      </button>
    `;
    attachAvatarFallbacks(pop);

    pop.querySelector('[data-auth-action="sync"]')?.addEventListener("click", () => handleSyncCloud());
    pop.querySelector('[data-auth-action="switch"]')?.addEventListener("click", () => handleSwitchAccount());
    pop.querySelector('[data-auth-action="signout"]')?.addEventListener("click", () => handleSignOut());
    setAccountMenuOpen(state.accountMenuOpen);
  }

  async function handleSwitchAccount() {
    setAccountMenuOpen(false);
    const t = RYTM.i18n.t;
    const sent = RYTM.api.ipc("switch_account");
    if (sent) {
      showToast("info", t("auth.opening_login"));
      return;
    }
    showToast("info", t("auth.switch_account_desktop_only"));
  }

  async function handleSignIn() {
    setAccountMenuOpen(false);
    const t = RYTM.i18n.t;
    try {
      if (RYTM.api.previewMode) state.pendingPreviewSignIn = true;
      const res = await RYTM.api.signIn();
      state.pendingPreviewSignIn = false;
      if (res && res.mode === "preview") {
        showToast("info", t("auth.preview_sign_in_toast"));
      } else if (res && res.message) {
        const level = res.ok ? (res.mode === "web_hint" ? "warn" : "info") : "error";
        showToast(level, res.message);
      } else if (res && res.ok) {
        showToast("info", t("auth.opening_login"));
      }
    } catch (err) {
      state.pendingPreviewSignIn = false;
      showToast("error", t("auth.toast_sign_in_failed", { msg: err.message || "error" }));
    }
  }

  async function handleSignOut() {
    setAccountMenuOpen(false);
    try {
      const status = await RYTM.api.signOut();
      handleAuthUpdate(status, { fromWs: false });
    } catch (err) {
      showToast("error", err.message || "Sign out failed");
    }
  }

  async function handleSyncCloud() {
    setAccountMenuOpen(false);
    const status = await RYTM.api.authStatus().catch(() => null);
    if (status) handleAuthUpdate(status, { fromWs: false, silent: true });
    await Promise.all([loadHome(), refreshCloudLibrary({ force: true })]);
    showToast("info", RYTM.i18n.t("auth.toast_synced"));
  }

  function handleAuthUpdate(rawStatus, { fromWs = false, silent = false } = {}) {
    const prev = state.auth;
    const next = normalizeAuth(rawStatus);
    const wasSignedIn = prev.signed_in;
    const nowSignedIn = next.signed_in;
    const changed = wasSignedIn !== nowSignedIn
      || prev.name !== next.name
      || prev.handle !== next.handle
      || prev.email !== next.email
      || prev.is_premium !== next.is_premium
      || prev.avatar_url !== next.avatar_url
      || prev.auth_source !== next.auth_source;

    state.auth = next;
    renderAccountPill();

    if (document.getElementById("settingsModal")?.classList.contains("open")) {
      renderSettingsAccountSection();
    }

    if (nowSignedIn) {
      if (!wasSignedIn || changed || fromWs) {
        if (!silent || fromWs) loadHome();
        refreshCloudLibrary({ force: true });
      }
      if (!silent && !state.pendingPreviewSignIn && (!wasSignedIn || changed)) {
        const name = authDisplayName(next);
        const key = next.is_premium ? "auth.toast_signed_in_premium" : "auth.toast_signed_in";
        showToast("info", RYTM.i18n.t(key, { name }));
      }
    } else {
      state.cloudLiked = [];
      state.cloudPlaylists = [];
      state.cloudHistory = [];
      state.cloudLoaded = false;
      state.cloudError = null;
      state.activeCloudPlaylist = null;
      const cBadge = document.getElementById("cloudLikedCountBadge");
      if (cBadge) {
        cBadge.textContent = "0";
        cBadge.classList.add("hidden");
      }
      if (wasSignedIn) {
        loadHome();
        if (isCloudView(state.view)) renderCloudView(state.view);
        if (!silent) showToast("info", RYTM.i18n.t("auth.toast_signed_out"));
      }
    }
  }

  function syncMiniPlayerFromSnapshot(snap) {
    if (!snap || typeof RYTM.miniPlayer?.sync !== "function") return;
    const axis = RYTM.youtubeAxis?.cornerMiniActive
      ? RYTM.api.normalizeAxis(snap.axis || state.axis)
      : RYTM.api.normalizeAxis(state.axis || snap.axis);
    const vid = snap.current_video || (axis === "youtube" ? RYTM.youtubeAxis?.currentVideo : null) || null;
    if (axis === "youtube" && vid) {
      const liked = Boolean(vid.is_liked || isTrackLiked(vid.id));
      RYTM.miniPlayer.sync({
        ...snap,
        axis: "youtube",
        current_video: { ...vid, is_liked: liked },
        current_track: {
          id: vid.id,
          title: vid.title,
          artist: vid.channel || "YouTube",
          duration_ms: vid.duration_ms || snap.duration_ms || 0,
          thumbnail_url: vid.thumbnail_url,
          is_liked: liked
        }
      });
      return;
    }
    if (snap.current_track) {
      const liked = Boolean(snap.current_track.is_liked || isTrackLiked(snap.current_track.id));
      RYTM.miniPlayer.sync({
        ...snap,
        position_ms: getInterpolatedPosMs(),
        status: browserAudio.session?.id === snap.current_track.id && browserAudio.session.failed ? "paused" : snap.status,
        current_track: { ...snap.current_track, is_liked: liked }
      });
      return;
    }
    RYTM.miniPlayer.sync(snap);
  }

  function updateRamTelemetryUi(ramMb) {
    const ramEl = document.getElementById("ramValue");
    if (ramEl) {
      ramEl.textContent = (typeof ramMb === "number" && ramMb > 0) ? `${ramMb.toFixed(1)} MB` : "—";
    }
    const homeRam = document.getElementById("homeTelemetryRam");
    if (homeRam) {
      homeRam.textContent = (typeof ramMb === "number" && ramMb > 0) ? `${ramMb.toFixed(1)} MB` : "—";
    }
  }

  function renderSignalPathHtml(sp) {
    const t = RYTM.i18n.t;
    if (!sp || !Array.isArray(sp.stages) || !sp.stages.length) {
      return `<div class="section-sub">${escapeHtml(t("signal_path_title"))}: —</div>`;
    }
    return `
      <div class="signal-chain" aria-label="${escapeAttr(t("signal_path_title"))}">
        ${sp.stages.map((st, idx) => `
          ${idx > 0 ? `<span class="signal-arrow" aria-hidden="true">→</span>` : ""}
          <div class="signal-stage">
            <span class="signal-stage-name">${escapeHtml(st.name)}</span>
            <span class="signal-stage-detail">${escapeHtml(st.detail)}</span>
            ${st.quality_tier ? `<span class="signal-tier" data-tier="${escapeAttr(st.quality_tier)}">${escapeHtml(st.quality_tier)}</span>` : ""}
          </div>
        `).join("")}
      </div>
    `;
  }

  function lufsMeterPct(val, minDb = -48, maxDb = 0) {
    if (typeof val !== "number" || !Number.isFinite(val)) return 0;
    return Math.max(0, Math.min(100, ((val - minDb) / (maxDb - minDb)) * 100));
  }

  function renderLoudnessGridHtml(lm) {
    const t = RYTM.i18n.t;
    const fmtDb = (v, unit) => (typeof v === "number" && Number.isFinite(v)) ? `${v.toFixed(1)} ${unit}` : "—";
    return `
      <div class="lufs-meter-grid">
        <div class="lufs-card">
          <span class="lufs-label">${escapeHtml(t("lufs_momentary"))}</span>
          <span class="lufs-val">${fmtDb(lm?.momentary_lufs, "LUFS")}</span>
          <div class="lufs-bar"><div class="lufs-bar-fill" style="width:${lufsMeterPct(lm?.momentary_lufs)}%"></div></div>
        </div>
        <div class="lufs-card">
          <span class="lufs-label">${escapeHtml(t("lufs_short_term"))}</span>
          <span class="lufs-val">${fmtDb(lm?.short_term_lufs, "LUFS")}</span>
          <div class="lufs-bar"><div class="lufs-bar-fill" style="width:${lufsMeterPct(lm?.short_term_lufs)}%"></div></div>
        </div>
        <div class="lufs-card">
          <span class="lufs-label">${escapeHtml(t("true_peak_meter"))}</span>
          <span class="lufs-val">${fmtDb(lm?.true_peak_dbtp, "dBTP")}</span>
          <div class="lufs-bar"><div class="lufs-bar-fill" style="width:${lufsMeterPct(lm?.true_peak_dbtp, -36, 0)}%"></div></div>
        </div>
        <div class="lufs-card">
          <span class="lufs-label">Headroom</span>
          <span class="lufs-val">${fmtDb(lm?.headroom_db, "dB")}</span>
          <div class="lufs-bar"><div class="lufs-bar-fill" style="width:${Math.max(0, Math.min(100, ((lm?.headroom_db ?? 0) / 12) * 100))}%"></div></div>
        </div>
      </div>
    `;
  }

  function isDisclosureOpen(el) {
    if (!el) return false;
    return typeof el.open === "boolean" ? el.open : Boolean(el.open || el.hasAttribute?.("open"));
  }

  function updatePlaybackInfoPanel() {
    const sp = state.signalPath || state.snapshot?.signal_path || null;
    const lm = state.loudness || state.snapshot?.loudness || null;
    const snap = state.snapshot;

    const homeDisclosure = document.getElementById("homePlaybackDisclosure");
    if (!homeDisclosure || isDisclosureOpen(homeDisclosure)) {
      const homeSignal = document.getElementById("homeSignalMount");
      if (homeSignal) homeSignal.innerHTML = renderSignalPathHtml(sp);
      const homeLufs = document.getElementById("homeLufsMount");
      if (homeLufs) homeLufs.innerHTML = renderLoudnessGridHtml(lm);
    }

    const codecEl = document.getElementById("homeVizCodec");
    const srcEl = document.getElementById("homeVizSource");
    if (codecEl) codecEl.textContent = snap?.codec_info || RYTM.i18n.t("status_idle");
    if (srcEl) srcEl.textContent = snap?.cache_hit ? RYTM.i18n.t("source_cache_hit") : (snap?.current_track ? RYTM.i18n.t("source_streaming") : RYTM.i18n.t("source_idle"));

    const homeDev = document.getElementById("homeTelemetryDevice");
    if (homeDev) {
      const devLabel = snap?.output_device === "Headless Clock" ? RYTM.i18n.t("output_none")
        : snap?.output_device || RYTM.i18n.t("audio_device_default");
      homeDev.textContent = snap?.wasapi_exclusive_active ? `${devLabel} · ${RYTM.i18n.t("audio_exclusive_active")}` : devLabel;
    }

    const settingsSignal = document.getElementById("settingsSignalMount");
    if (settingsSignal && document.getElementById("settingsModal")?.classList.contains("open")) {
      refreshOutputSettings?.(snap, sp, isBrowserAudioMode(snap));
      settingsSignal.innerHTML = `${renderSignalPathHtml(sp)}<div style="margin-top:8px">${renderLoudnessGridHtml(lm)}</div>`;
    }
  }

  function dispatchTelemetry() {
    const sp = state.signalPath || state.snapshot?.signal_path || null;
    const lm = state.loudness || state.snapshot?.loudness || null;
    RYTM.eqStudio?.setTelemetry?.({
      browserPlayback: isBrowserAudioMode(state.snapshot),
      signal_path: sp,
      loudness: lm,
      snapshot: state.snapshot
    });
    updatePlaybackInfoPanel();
  }

  function applySnapshot(snap, { skipVideoActivate = false, resync = false, confirmedVideoReturn = false } = {}) {
    if (!snap) return;

    if (Date.now() < (state.repeatOptimisticUntil || 0) && state.repeatOptimisticValue && snap.queue) {
      if (snap.queue.repeat === state.repeatOptimisticValue) {
        state.repeatOptimisticUntil = 0;
        state.repeatOptimisticValue = null;
      } else {
        snap = {
          ...snap,
          queue: { ...snap.queue, repeat: state.repeatOptimisticValue }
        };
      }
    }

    const activeEpoch = state.snapshot?.sync_epoch;
    if (!resync && snap.sync_epoch && activeEpoch && snap.sync_epoch < activeEpoch) return;
    snapshotSeq++;
    state.snapshot = snap;
    state.lastSyncedPosMs = snap.position_ms ?? 0;
    state.lastPosSyncAt = Date.now();
    if (snap.eq) RYTM.eqStudio.setEq(snap.eq, state.view === "eq");

    const snapAxis = RYTM.api.normalizeAxis(snap.axis);
    const axisRev = normalizeAxisRevision(snap.axis_revision);
    const prevAxisSeen = state.axisSeen;
    let followAxis = false;
    if (state.axisMoves === 0) {
      if (resync) {
        state.axisSeen = axisRev;
        followAxis = true;
      } else if (axisRev > state.axisSeen) {
        state.axisSeen = axisRev;
        followAxis = true;
      }
    } else if (snapAxis === state.axis && axisRev > state.axisSeen) {
      state.axisSeen = axisRev;
    }

    const effectiveAxisSnap = !followAxis && snapAxis !== state.axis
      ? { ...snap, axis: state.axis }
      : snap;
    const cornerMiniActive = Boolean(RYTM.youtubeAxis?.cornerMiniActive);
    syncAudioElement(cornerMiniActive ? snap : effectiveAxisSnap);
    if (snap.signal_path) state.signalPath = snap.signal_path;
    if (snap.loudness) state.loudness = snap.loudness;

    const playing = isPlayingSnapshot(effectiveAxisSnap);
    document.body.classList.toggle("is-playing", playing);
    if (playing && state.axis === "music") RYTM.visualizer?.ensureRunning?.();
    RYTM.aiAgent?.onPlaybackState?.(snap.status);

    if (snapAxis === "youtube" && isYoutubeEnabled()) {
      if (followAxis && state.axis !== "youtube" && !cornerMiniActive) setAxisUI("youtube");
      const vid = snap.current_video?.id || null;
      const legacySameAxisVideo = state.axis === "youtube" && state.axisSeen === 0 && axisRev === 0;
      const videoAdvanced = axisRev > prevAxisSeen;
      const returningToVideo = (followAxis || (confirmedVideoReturn && axisRev === state.axisSeen)) &&
        !cornerMiniActive && RYTM.youtubeAxis.deactivated;
      const needsCinema = RYTM.youtubeAxis.loadingVideoId !== vid && (
        ((followAxis || legacySameAxisVideo) && RYTM.youtubeAxis.currentVideo?.id !== vid) ||
        (followAxis && videoAdvanced && RYTM.youtubeAxis.activeTab !== "cinema" && !cornerMiniActive)
      );
      if (!skipVideoActivate && vid && (returningToVideo || needsCinema)) {
        RYTM.youtubeAxis.activate(vid, snap.position_ms || 0, {
          notifyBackend: false,
          deferPlayback: true,
          videoHint: snap.current_video || buildSeedVideoFromSnapshot(vid),
          abLoop: snap.ab_loop
        });
      }
      if ((followAxis || legacySameAxisVideo) && cornerMiniActive && snap.current_video?.title) {
        const cmTitle = document.getElementById("cornerMiniTitle");
        if (cmTitle) cmTitle.textContent = snap.current_video.title;
      }
    } else if (followAxis && snapAxis === "music" && state.axis === "youtube") {
      setAxisUI("music");
    }

    RYTM.youtubeAxis?.onBackendState?.(effectiveAxisSnap, { resync });

    const ramMb = typeof snap.ram_mb === "number" && snap.ram_mb > 0
      ? snap.ram_mb
      : (typeof state.health?.ram_mb === "number" && state.health.ram_mb > 0 ? state.health.ram_mb : null);
    updateRamTelemetryUi(ramMb);

    const engEl = document.getElementById("sidebarEngine");
    const codecEl = document.getElementById("sidebarCodec");
    if (engEl && snap.audio_engine) engEl.textContent = snap.audio_engine.replace("rust-", "");
    if (codecEl) codecEl.textContent = snap.codec_info || RYTM.i18n.t("status_idle");

    applyPalette(snap.palette);
    if (snap.eq && state.config) state.config.eq = { ...snap.eq, bands_db: snap.eq.bands_db?.slice() };

    const track = snap.current_track;
    if (track && track.id !== state.lastTrackId) {
      state.lastTrackId = track.id;
      onTrackChanged(track);
    } else if (!track && state.lastTrackId !== null) {
      state.lastTrackId = null;
      state.abPendingA = null;
      clearTrackWaveformState();
      loadTrackLyrics(null);
    }

    dispatchTelemetry();
    syncDockUI();
    syncQueueUI();
    if (state.repeatPopoverOpen) renderRepeatModePopover();
    renderDockSponsorMarkers();
    syncMiniPlayerFromSnapshot(snap);
    syncWaveformReactiveLoop();

    RYTM.discoverView?.setPlayingTrackId?.(track?.id || null);
    if (state.view === "home") updateHomeHero();
    if (state.view === "stage") updateStageMeta();
  }

  async function onTrackChanged(track) {
    state.nextPrefetchedKey = null;
    state.abPendingA = null;
    state.currentWaveform = null;
    state.currentWaveformTrackId = track.id;
    state.currentWaveformRevision = -1;
    state.currentWaveformEpoch = null;
    state.waveformFetchSeq++;
    waveformSmoothedBeat = 0;
    waveformSmoothedEnergy = 0;
    waveformSmoothedClimax = 0;
    syncWaveformBridgeState({
      notifyLyrics: true,
      notifyMini: true,
      activeSection: null,
      sectionLabel: "",
      beat: 0,
      energy: 0,
      climax: 0,
      isClimax: false
    });
    loadTrackLyrics(track);
    buildDockWaveform(track.id);
    syncWaveformReactiveLoop();
    fetchTrackWaveform(track.id);
    try {
      const pal = await RYTM.api.getPalette(track.id, track.thumbnail_url);
      if (state.lastTrackId === track.id && pal) {
        if (state.snapshot) state.snapshot.palette = pal;
        applyPalette(pal);
      }
    } catch (_) {}
    try {
      const sb = await RYTM.api.getSponsorBlock(track.id, "music");
      if (state.lastTrackId === track.id) {
        state.sponsorSegments = (sb && sb.segments) || [];
        renderDockSponsorMarkers();
      }
    } catch (_) {
      state.sponsorSegments = [];
      renderDockSponsorMarkers();
    }
  }

  function isBrowserAudioMode(snap) {
    if (!snap || !snap.audio_engine) return false;
    return snap.audio_engine === "browser-html5" || snap.audio_engine === "webview" || snap.audio_engine === "browser";
  }

  const fallbackAnalyser = {
    ctx: null,
    readSpectrum: null,
    source: null,
    rafId: null,
    failed: false
  };

  function stopFallbackAnalyser() {
    if (fallbackAnalyser.rafId) {
      cancelAnimationFrame(fallbackAnalyser.rafId);
      fallbackAnalyser.rafId = null;
    }
  }

  function ensureFallbackAnalyser(audioEl) {
    if (!audioEl || fallbackAnalyser.failed || !isBrowserAudioMode(state.snapshot) || state.axis !== "music") return;
    if (typeof window === "undefined" || !(window.AudioContext || window.webkitAudioContext)) return;
    if (!fallbackAnalyser.ctx) {
      try {
        const Ctx = window.AudioContext || window.webkitAudioContext;
        const ctx = new Ctx();
        const analyser = ctx.createAnalyser();
        const readSpectrum = RYTM.visualizer?.browserSpectrum?.(analyser, ctx.sampleRate);
        if (!RYTM.eqStudio?.connectBrowserAudio?.(ctx, analyser)) analyser.connect(ctx.destination);
        const source = ctx.createMediaElementSource(audioEl);
        source.connect(analyser);
        fallbackAnalyser.ctx = ctx;
        fallbackAnalyser.source = source;
        fallbackAnalyser.readSpectrum = readSpectrum;
      } catch (_) {
        fallbackAnalyser.failed = true;
        return;
      }
    }
    if (fallbackAnalyser.ctx?.state === "suspended") {
      fallbackAnalyser.ctx.resume().catch(() => {});
    }
    if (fallbackAnalyser.rafId || document.hidden || !fallbackAnalyser.readSpectrum) return;
    const pump = () => {
      if (audioEl.paused || state.axis !== "music" || document.hidden || !isBrowserAudioMode(state.snapshot)) {
        fallbackAnalyser.rafId = null;
        return;
      }
      fallbackAnalyser.rafId = requestAnimationFrame(pump);
      const payload = fallbackAnalyser.readSpectrum(getInterpolatedPosMs(), audioEl.muted ? 0 : audioEl.volume);
      RYTM.visualizer?.pushSpectrum(payload);
      RYTM.miniPlayer?.pushSpectrum(payload);
    };
    fallbackAnalyser.rafId = requestAnimationFrame(pump);
  }

  function browserPositionMs(session) {
    if (session.pendingMs !== null) return session.pendingMs;
    return Math.max(0, Math.round(session.audio.currentTime * 1000) || 0);
  }

  function syncBrowserPosition(session = browserAudio.session, force = false) {
    if (!session || session.transitionCount || session.seekPending || !session.audio.hasAttribute("src") || RYTM.api.previewMode) return;
    const { audio } = session;
    const now = Date.now();
    if (!force && (audio.paused || audio.readyState < 2 || audio.error || session.pendingMs !== null
        || now - browserAudio.lastSyncAt < 2000)) return;
    browserAudio.lastSyncAt = now;

    const position_ms = browserPositionMs(session);
    let buffered_ms = position_ms;
    for (let i = 0; i < audio.buffered.length; i++) {
      if (position_ms / 1000 >= audio.buffered.start(i) && position_ms / 1000 <= audio.buffered.end(i)) {
        buffered_ms = Math.round(audio.buffered.end(i) * 1000);
        break;
      }
    }
    browserAudio.pendingSync = {
      session,
      epoch: session.epoch,
      body: { position_ms, buffered_ms, duration_ms: musicDurations.get(session.id) }
    };
    return flushBrowserPosition();
  }

  function flushBrowserPosition() {
    if (browserAudio.syncRequest || !browserAudio.pendingSync) return browserAudio.syncRequest;
    const { session, epoch, body } = browserAudio.pendingSync;
    browserAudio.pendingSync = null;
    browserAudio.syncRequest = Promise.resolve().then(() => {
      if (session !== browserAudio.session || epoch !== session.epoch) return;
      if (typeof RYTM.api.request !== "function" && typeof RYTM.api.syncPosition === "function") {
        return RYTM.api.syncPosition(body);
      }
      return postJson("/api/player/sync-position", body, { signal: globalThis.AbortSignal?.timeout?.(2500) });
    }).catch((err) => {
      if (!session.syncWarning) {
        session.syncWarning = true;
        console.warn("Browser audio position could not sync", err);
      }
    }).finally(() => {
      browserAudio.syncRequest = null;
      return flushBrowserPosition();
    });
    return browserAudio.syncRequest;
  }

  async function changeMusicTrack(action) {
    const session = browserAudio.session;
    if (!session) return action();
    await session.pauseRequest;
    await syncBrowserPosition(session, true);
    session.transitionCount = (session.transitionCount ?? 0) + 1;
    try {
      return await action();
    } finally {
      session.transitionCount--;
    }
  }

  function setBrowserPosition(session, positionMs) {
    const { audio } = session;
    session.pendingMs = positionMs;
    if (!audio.getAttribute("src") || audio.readyState < 1 || audio.error) return;
    const target = Number.isFinite(audio.duration) ? Math.min(audio.duration, positionMs / 1000) : positionMs / 1000;
    if (audio.currentTime !== target) audio.currentTime = target;
    session.pendingMs = null;
  }

  function renderAudioRecovery(session) {
    const stack = document.getElementById("toastStack");
    if (!stack) return;
    stack.querySelector("#browserAudioRecovery")?.remove();
    if (!session || (!session.recovering && !session.failed)) return;
    const banner = document.createElement("div");
    banner.id = "browserAudioRecovery";
    banner.className = `toast ${session.failed ? "error" : "info"}`;
    if (session.failed) {
      const message = session.id.startsWith("local:")
        ? RYTM.i18n.t("playback_local_error")
        : RYTM.i18n.t("playback_stream_error");
      banner.innerHTML = retryBanner(message, "audioStreamRetry");
      banner.querySelector(".inline-retry-btn").addEventListener("click", () => retryBrowserAudio(session));
    } else {
      banner.setAttribute("role", "status");
      const retrying = tx("playback_retrying", "Retrying playback…", "再生を再試行中…");
      banner.textContent = session.attempts ? `${retrying} (${session.attempts}/3)` : retrying;
    }
    stack.appendChild(banner);
  }

  function playBrowserAudio(session) {
    if (!session.intended || session.failed || session.retryTimer || session.playPending || !session.audio.paused) return;
    if (session.audio.error) {
      scheduleAudioRetry(session);
      return;
    }
    const loadSeq = browserAudio.loadSeq;
    session.playPending = true;
    ensureFallbackAnalyser(session.audio);
    session.audio.play().then(() => {
      if (browserAudio.loadSeq === loadSeq && session.intended) ensureFallbackAnalyser(session.audio);
    }).catch((err) => {
      if (browserAudio.loadSeq !== loadSeq || !session.intended || err.name === "AbortError") return;
      if (err.name === "NotAllowedError") stopFailedBrowserAudio(session);
      else scheduleAudioRetry(session);
    }).finally(() => {
      if (browserAudio.loadSeq === loadSeq) session.playPending = false;
    });
  }

  function loadBrowserAudio(session, retry = false) {
    clearTimeout(session.loadTimer);
    clearTimeout(session.stallTimer);
    session.playPending = false;
    const loadSeq = ++browserAudio.loadSeq;
    session.loadTimer = setTimeout(() => {
      session.loadTimer = null;
      if (browserAudio.loadSeq !== loadSeq) return;
      const src = RYTM.api.audioStreamUrl(session.id);
      const url = new URL(src, location.href);
      if (retry) {
        url.searchParams.set("_retry", `${Date.now()}-${loadSeq}`);
        if (!session.audio.paused) session.audio.pause();
      }
      session.audio.src = url.href;
      session.audio.playbackRate = session.audio.defaultPlaybackRate;
      playBrowserAudio(session);
      watchForAudioStall(session);
    }, 0);
  }

  function watchForAudioStall(session) {
    if (!session.intended || session.failed || session.stallTimer || session.retryTimer) return;
    const loadSeq = browserAudio.loadSeq;
    session.stallTimer = setTimeout(() => {
      session.stallTimer = null;
      if (browserAudio.loadSeq === loadSeq && session.intended) scheduleAudioRetry(session);
    }, 8100);
  }

  async function stopFailedBrowserAudio(session) {
    session.failed = true;
    session.intended = false;
    session.recovering = false;
    clearTimeout(session.stallTimer);
    session.stallTimer = null;
    session.audio.pause();
    stopFallbackAnalyser();
    document.body.classList.remove("is-playing");
    syncDockUI();
    if (state.view === "stage") updateStageMeta();
    syncMiniPlayerFromSnapshot(state.snapshot);
    renderAudioRecovery(session);
    session.pauseRequest = RYTM.api.pause().then((snap) => {
      if (snap && browserAudio.session === session) applySnapshot(snap);
    }).catch((err) => console.warn("Could not pause failed browser audio", err));
    await session.pauseRequest;
  }

  function scheduleAudioRetry(session) {
    if (!session.intended || session.failed || session.retryTimer) return;
    clearTimeout(session.stallTimer);
    session.stallTimer = null;
    session.pendingMs = browserPositionMs(session);
    session.healthySince = null;
    const localFileError = session.id.startsWith("local:") && [3, 4].includes(session.audio.error?.code);
    if (localFileError || session.attempts >= 3) {
      stopFailedBrowserAudio(session);
      return;
    }
    session.recovering = true;
    const delay = 500 * 2 ** session.attempts++;
    renderAudioRecovery(session);
    const loadSeq = browserAudio.loadSeq;
    session.retryTimer = setTimeout(() => {
      session.retryTimer = null;
      if (browserAudio.loadSeq === loadSeq && session.intended) loadBrowserAudio(session, true);
    }, delay);
  }

  async function retryBrowserAudio(session) {
    const button = document.getElementById("audioStreamRetry");
    if (button) button.disabled = true;
    try {
      await session.pauseRequest;
      if (browserAudio.session !== session) return;
      const snap = await RYTM.api.resume();
      if (browserAudio.session !== session) return;
      session.failed = false;
      session.attempts = 0;
      session.intended = true;
      session.recovering = true;
      loadBrowserAudio(session, true);
      renderAudioRecovery(session);
      if (snap) applySnapshot(snap);
    } catch (err) {
      if (button?.isConnected) button.disabled = false;
      showToast("error", err?.message || RYTM.i18n.t("err_playback"));
    }
  }

  function syncAudioElement(snap) {
    const audio = document.getElementById("fallbackAudio");
    if (!audio) return;
    const track = RYTM.api.normalizeAxis(snap.axis) === "music" && isBrowserAudioMode(snap) && !RYTM.api.previewMode
      ? snap.current_track : null;
    let session = browserAudio.session;
    const epoch = snap.sync_epoch ?? null;

    const reopened = session && (session.failed || audio.error) && session.id.startsWith("local:") && epoch !== session.epoch
      && (snap.status === "playing" || snap.status?.state === "playing");
    if (!track || session?.id !== track.id || reopened) {
      if (session) {
        clearTimeout(session.loadTimer);
        clearTimeout(session.retryTimer);
        clearTimeout(session.stallTimer);
      }
      browserAudio.session = session = null;
      browserAudio.loadSeq++;
      browserAudio.lastSyncAt = Date.now();
      if (!audio.paused) audio.pause();
      if (audio.hasAttribute("src")) {
        audio.removeAttribute("src");
        audio.load();
      }
      stopFallbackAnalyser();
      renderAudioRecovery(null);
      if (!track) return;
      if (!audio.crossOrigin) audio.crossOrigin = "anonymous";
      browserAudio.session = session = {
        id: track.id, audio, epoch, pendingMs: snap.position_ms ?? 0, attempts: 0, intended: false
      };
      loadBrowserAudio(session);
    } else if (epoch !== session.epoch) {
      session.epoch = epoch;
      if (!session.seekPending) setBrowserPosition(session, snap.position_ms ?? 0);
    }

    const knownDuration = musicDurations.get(track.id);
    if (!track.duration_ms && knownDuration) track.duration_ms = knownDuration;
    if (!snap.duration_ms && knownDuration) snap.duration_ms = knownDuration;
    audio.loop = snap.queue?.repeat === "one";
    audio.muted = Boolean(snap.muted);
    audio.volume = Math.max(0, Math.min(1, snap.volume ?? 0.85));
    audio.preservesPitch = true;
    audio.mozPreservesPitch = true;
    audio.webkitPreservesPitch = true;
    audio.defaultPlaybackRate = snap.playback_rate ?? 1;
    audio.playbackRate = audio.defaultPlaybackRate;

    session.intended = isPlayingSnapshot(snap);
    if (session.intended) {
      if (!session.loadTimer) {
        playBrowserAudio(session);
        if (audio.readyState < 2) watchForAudioStall(session);
      }
    } else {
      clearTimeout(session.stallTimer);
      session.stallTimer = null;
      if (session.retryTimer) {
        clearTimeout(session.retryTimer);
        session.retryTimer = null;
        session.recovering = false;
        loadBrowserAudio(session, true);
        renderAudioRecovery(null);
      }
      if (!audio.paused) audio.pause();
      stopFallbackAnalyser();
    }
  }

  // =========================================================================
  // Floating Acoustic Dock, Spectral Waveform & Reactive FX Bridge
  // =========================================================================
  const reducedMotionMedia = typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia("(prefers-reduced-motion: reduce)")
    : null;
  let waveformRafId = null;
  let waveformResizeObserver = null;
  let waveformReactiveReset = true;
  let waveformLastRatio = 0;
  let waveformMarkerDurationMs = 0;
  let waveformMarkerEndMs = 0;
  let waveformScrubOverrideRatio = null;
  let waveformConsumerHostsCache = null;
  let waveformSmoothedBeat = 0;
  let waveformSmoothedEnergy = 0;
  let waveformSmoothedClimax = 0;
  let waveformLastBeatCss = "";
  let waveformLastEnergyCss = "";
  let waveformLastClimaxCss = "";
  let waveformLastClimaxAttr = "";
  let waveformLastFxAttr = "";
  let waveformLastPublishedSectionKey = "";
  let waveformLastPublishedClimax = false;
  let liveSpectrumEnergy = 0;
  let liveSpectrumBass = 0;
  let liveSpectrumAt = 0;
  const waveformSharedState = {
    trackId: null,
    playbackEpoch: null,
    playback_epoch: null,
    map: null,
    fxMode: "dynamic",
    playing: false,
    activeSection: null,
    sectionLabel: "",
    beat: 0,
    energy: 0,
    climax: 0,
    isClimax: false
  };
  if (typeof window !== "undefined") {
    window.__rytmWaveformState = waveformSharedState;
  }

  function syncWaveformBridgeState({
    notifyLyrics = false,
    notifyMini = false,
    activeSection = null,
    sectionLabel = "",
    beat = waveformSmoothedBeat,
    energy = waveformSmoothedEnergy,
    climax = waveformSmoothedClimax,
    isClimax = false,
    playing = Boolean(isPlayingSnapshot(state.snapshot))
  } = {}) {
    const isMusic = state.axis === "music";
    const trackId = isMusic ? (state.lastTrackId || state.currentWaveformTrackId || null) : null;
    const map = isMusic && trackId && state.currentWaveformTrackId === trackId ? state.currentWaveform : null;
    const playbackEpoch = map ? state.currentWaveformEpoch : null;
    const fxMode = getWaveformFxMode();

    const prevPlaying = waveformSharedState.playing;
    const prevMap = waveformSharedState.map;
    const prevFxMode = waveformSharedState.fxMode;

    waveformSharedState.trackId = trackId;
    waveformSharedState.playbackEpoch = playbackEpoch;
    waveformSharedState.playback_epoch = playbackEpoch;
    waveformSharedState.map = map;
    waveformSharedState.fxMode = fxMode;
    waveformSharedState.playing = Boolean(playing);
    waveformSharedState.activeSection = map ? activeSection : null;
    waveformSharedState.sectionLabel = map ? sectionLabel : "";
    waveformSharedState.beat = Number.isFinite(beat) ? beat : 0;
    waveformSharedState.energy = Number.isFinite(energy) ? energy : 0;
    waveformSharedState.climax = Number.isFinite(climax) ? climax : 0;
    waveformSharedState.isClimax = Boolean(isClimax);
    if (typeof window !== "undefined") {
      window.__rytmWaveformState = waveformSharedState;
    }
    if (
      waveformSharedState.playing
      && waveformSharedState.fxMode !== "off"
      && (!prevPlaying || (waveformSharedState.map && !prevMap) || prevFxMode !== waveformSharedState.fxMode)
    ) {
      RYTM.visualizer?.ensureRunning?.();
    }

    const secKey = waveformSharedState.activeSection
      ? `${waveformSharedState.activeSection.kind || ""}:${waveformSharedState.activeSection.start_ms || 0}:${waveformSharedState.sectionLabel}`
      : "";
    const transitionChanged =
      secKey !== waveformLastPublishedSectionKey
      || waveformSharedState.isClimax !== waveformLastPublishedClimax;
    if (transitionChanged) {
      waveformLastPublishedSectionKey = secKey;
      waveformLastPublishedClimax = waveformSharedState.isClimax;
    }

    if ((notifyLyrics || transitionChanged) && typeof RYTM.lyrics?.setWaveformContext === "function") {
      RYTM.lyrics.setWaveformContext(waveformSharedState);
    }
    if (notifyMini && typeof RYTM.miniPlayer?.setWaveform === "function") {
      RYTM.miniPlayer.setWaveform(map, trackId, playbackEpoch);
    }
  }

  function normalizeWaveformFxMode(raw) {
    const norm = String(raw || "").trim().toLowerCase();
    return norm === "subtle" || norm === "off" ? norm : "dynamic";
  }

  function getWaveformFxMode() {
    return normalizeWaveformFxMode(state.config?.waveform_fx_mode);
  }

  // Target inner wrapper (body) rather than <html> so visualizer.js's
  // MutationObserver on document.documentElement[style] never fires.
  function getWaveformFxHost() {
    return document.body || document.querySelector(".app-shell") || null;
  }

  // Scope per-frame --rytm-* custom properties to consumer hosts so rAF updates
  // never invalidate styles across the entire document tree.
  function getWaveformConsumerHosts() {
    if (waveformConsumerHostsCache) {
      let allConnected = waveformConsumerHostsCache.length > 0;
      for (let i = 0; i < waveformConsumerHostsCache.length; i++) {
        if (waveformConsumerHostsCache[i].isConnected === false) {
          allConnected = false;
          break;
        }
      }
      if (allConnected) return waveformConsumerHostsCache;
    }
    if (typeof document === "undefined" || typeof document.getElementById !== "function") {
      return [];
    }
    const dock = document.getElementById("floatingDock");
    const stage =
      document.getElementById("lyricsStageMount")
      || document.getElementById("stageLyricsPanel")
      || document.getElementById("view-stage")
      || document.getElementById("viewStage");
    const mini = document.getElementById("miniPlayerShell");
    const hosts = [];
    if (dock) hosts.push(dock);
    if (stage && !hosts.includes(stage)) hosts.push(stage);
    if (mini && !hosts.includes(mini)) hosts.push(mini);
    if (hosts.length > 0) {
      waveformConsumerHostsCache = hosts;
    }
    return hosts;
  }

  function setWaveformConsumerVar(prop, value) {
    const hosts = getWaveformConsumerHosts();
    for (let i = 0; i < hosts.length; i++) {
      hosts[i].style?.setProperty?.(prop, value);
    }
  }

  function refreshWaveformConsumerHosts() {
    const prevHosts = waveformConsumerHostsCache || [];
    waveformConsumerHostsCache = null;
    const nextHosts = getWaveformConsumerHosts();
    for (let i = 0; i < prevHosts.length; i++) {
      const prev = prevHosts[i];
      if (!nextHosts.includes(prev) && prev.style?.removeProperty) {
        prev.style.removeProperty("--rytm-beat");
        prev.style.removeProperty("--rytm-energy");
        prev.style.removeProperty("--rytm-climax");
      }
    }
    const beat = waveformLastBeatCss || "0";
    const energy = waveformLastEnergyCss || "0";
    const climax = waveformLastClimaxCss || "0";
    for (let i = 0; i < nextHosts.length; i++) {
      const el = nextHosts[i];
      el.style?.setProperty?.("--rytm-beat", beat);
      el.style?.setProperty?.("--rytm-energy", energy);
      el.style?.setProperty?.("--rytm-climax", climax);
    }
  }

  function isReducedMotionPreferred() {
    return Boolean(reducedMotionMedia && reducedMotionMedia.matches);
  }

  function parseWaveformRgb(colorStr, fallback) {
    const raw = String(colorStr || "").trim();
    if (!raw) return fallback;
    const rgbMatch = raw.match(/rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)/i);
    if (rgbMatch) {
      return [
        Math.max(0, Math.min(255, Math.round(Number(rgbMatch[1]) || 0))),
        Math.max(0, Math.min(255, Math.round(Number(rgbMatch[2]) || 0))),
        Math.max(0, Math.min(255, Math.round(Number(rgbMatch[3]) || 0)))
      ];
    }
    const hexMatch = raw.match(/^#([0-9a-f]{3}|[0-9a-f]{6})$/i);
    if (hexMatch) {
      let hex = hexMatch[1];
      if (hex.length === 3) hex = hex[0] + hex[0] + hex[1] + hex[1] + hex[2] + hex[2];
      return [
        parseInt(hex.slice(0, 2), 16),
        parseInt(hex.slice(2, 4), 16),
        parseInt(hex.slice(4, 6), 16)
      ];
    }
    return fallback;
  }

  function readWaveformPalette() {
    let accent = "";
    let secondary = "";
    let text = "";
    let muted = "";
    if (RYTM.themes && typeof RYTM.themes.getComputedColors === "function") {
      try {
        const c = RYTM.themes.getComputedColors();
        accent = c.accentLuminous || c.accent || "";
        secondary = c.accentSecondary || c.secondary || "";
        text = c.textPrimary || c.text || "";
        muted = c.borderStrong || c.border || "";
      } catch (_) {}
    }
    if (!accent || !text) {
      const styleTarget = getWaveformFxHost();
      if (styleTarget && typeof getComputedStyle === "function") {
        const cs = getComputedStyle(styleTarget);
        if (!accent) accent = cs.getPropertyValue("--accent-luminous").trim();
        if (!secondary) secondary = cs.getPropertyValue("--accent-secondary").trim();
        if (!text) text = cs.getPropertyValue("--text-primary").trim();
        if (!muted) muted = cs.getPropertyValue("--border-strong").trim();
      }
    }
    return {
      accentRgb: parseWaveformRgb(accent, [229, 169, 76]),
      secondaryRgb: parseWaveformRgb(secondary, [76, 201, 160]),
      textRgb: parseWaveformRgb(text, [240, 242, 245]),
      mutedRgb: parseWaveformRgb(muted, [92, 98, 114])
    };
  }

  function rgbaStr(rgb, alpha) {
    return `rgba(${rgb[0]},${rgb[1]},${rgb[2]},${Math.max(0, Math.min(1, alpha)).toFixed(3)})`;
  }

  function getWaveformSectionLabel(kind) {
    switch (String(kind || "").toLowerCase()) {
      case "intro": return tx("waveform_sec_intro", "Intro", "イントロ");
      case "verse": return tx("waveform_sec_verse", "Verse", "Aメロ");
      case "chorus": return tx("waveform_sec_chorus", "Chorus", "サビ");
      case "drop": return tx("waveform_sec_drop", "Drop", "ドロップ");
      case "bridge": return tx("waveform_sec_bridge", "Bridge", "ブリッジ");
      case "outro": return tx("waveform_sec_outro", "Outro", "アウトロ");
      default: return "";
    }
  }

  function readWaveformTimestamp(raw) {
    if (raw == null) return null;
    const ms = Number(raw);
    return Number.isFinite(ms) && ms >= 0 ? ms : null;
  }

  function normalizeWaveformMap(raw) {
    if (!raw || typeof raw !== "object") return null;
    const toByteArray = (arr) => Array.isArray(arr)
      ? arr.map((v) => {
        const n = Number(v);
        return Number.isFinite(n) ? Math.max(0, Math.min(255, Math.round(n))) : 0;
      })
      : [];
    const peaks = toByteArray(raw.peaks);
    const len = peaks.length;
    const fitLen = (arr) => {
      const clean = toByteArray(arr);
      if (!len) return clean;
      if (clean.length === len) return clean;
      if (clean.length > len) return clean.slice(0, len);
      return clean.concat(new Array(len - clean.length).fill(0));
    };
    const durationMs = Number.isFinite(Number(raw.duration_ms)) ? Math.max(0, Number(raw.duration_ms)) : 0;
    const coveredMs = Number.isFinite(Number(raw.covered_ms)) ? Math.max(0, Number(raw.covered_ms)) : durationMs;
    const beatTimes = Array.isArray(raw.beat_times_ms)
      ? raw.beat_times_ms.map((ms) => Number(ms)).filter((ms) => Number.isFinite(ms) && ms >= 0).sort((a, b) => a - b)
      : [];
    const sections = Array.isArray(raw.sections)
      ? raw.sections
        .map((sec) => {
          if (!sec || typeof sec !== "object") return null;
          const startMs = readWaveformTimestamp(sec.start_ms);
          const endMs = readWaveformTimestamp(sec.end_ms);
          const kind = String(sec.kind || "").toLowerCase();
          if (startMs === null || endMs === null || endMs <= startMs) return null;
          if (!["intro", "verse", "chorus", "drop", "bridge", "outro"].includes(kind)) return null;
          const intensity = Number.isFinite(Number(sec.intensity)) ? Math.max(0, Math.min(255, Math.round(Number(sec.intensity)))) : 180;
          return { start_ms: startMs, end_ms: endMs, kind, intensity };
        })
        .filter(Boolean)
        .sort((a, b) => a.start_ms - b.start_ms)
      : [];
    return {
      version: Number(raw.version) || 1,
      revision: Number.isFinite(Number(raw.revision)) ? Math.max(0, Math.floor(Number(raw.revision))) : 0,
      duration_ms: durationMs,
      covered_ms: coveredMs,
      bin_width_ms: Number.isFinite(Number(raw.bin_width_ms)) ? Math.max(0, Number(raw.bin_width_ms)) : 0,
      is_complete: Boolean(raw.is_complete),
      peaks,
      low: fitLen(raw.low),
      mid: fitLen(raw.mid),
      high: fitLen(raw.high),
      vocal: fitLen(raw.vocal),
      bpm: Number.isFinite(Number(raw.bpm)) && Number(raw.bpm) > 0 ? Number(raw.bpm) : null,
      beat_offset_ms: Number.isFinite(Number(raw.beat_offset_ms)) ? Math.max(0, Number(raw.beat_offset_ms)) : 0,
      beat_times_ms: beatTimes,
      sections,
      peak_drop_ms: readWaveformTimestamp(raw.peak_drop_ms),
      climax_ms: readWaveformTimestamp(raw.climax_ms),
      dynamic_range_db: Number.isFinite(Number(raw.dynamic_range_db)) ? Number(raw.dynamic_range_db) : null
    };
  }

  function findWaveformSectionAt(map, posMs) {
    if (!map || !Array.isArray(map.sections) || !Number.isFinite(posMs)) return null;
    for (const sec of map.sections) {
      if (posMs >= sec.start_ms && posMs < sec.end_ms) return sec;
    }
    return null;
  }

  function resetWaveformReactiveVars(host = getWaveformFxHost()) {
    waveformSmoothedBeat = 0;
    waveformSmoothedEnergy = 0;
    waveformSmoothedClimax = 0;
    if (waveformLastBeatCss !== "0") {
      setWaveformConsumerVar("--rytm-beat", "0");
      waveformLastBeatCss = "0";
    }
    if (waveformLastEnergyCss !== "0") {
      setWaveformConsumerVar("--rytm-energy", "0");
      waveformLastEnergyCss = "0";
    }
    if (waveformLastClimaxCss !== "0") {
      setWaveformConsumerVar("--rytm-climax", "0");
      waveformLastClimaxCss = "0";
    }
    if (host && waveformLastClimaxAttr !== "0") {
      host.setAttribute("data-waveform-climax", "0");
    }
    waveformLastClimaxAttr = "0";
    waveformReactiveReset = true;
    syncWaveformBridgeState({
      notifyLyrics: true,
      activeSection: null,
      sectionLabel: "",
      beat: 0,
      energy: 0,
      climax: 0,
      isClimax: false,
      playing: false
    });
  }

  function computeBeatPulse(map, posMs) {
    if (!map || !Number.isFinite(posMs) || posMs < 0) return 0;
    const beats = map.beat_times_ms;
    if (Array.isArray(beats) && beats.length > 0) {
      let lo = 0;
      let hi = beats.length - 1;
      let idx = -1;
      while (lo <= hi) {
        const mid = (lo + hi) >> 1;
        if (beats[mid] <= posMs) {
          idx = mid;
          lo = mid + 1;
        } else {
          hi = mid - 1;
        }
      }
      if (idx >= 0) {
        const dt = posMs - beats[idx];
        if (dt >= 0 && dt < 260) return Math.exp(-dt / 85);
      }
      return 0;
    }
    if (map.bpm && map.bpm > 0) {
      const periodMs = 60000 / map.bpm;
      const offset = map.beat_offset_ms || 0;
      if (posMs >= offset) {
        const phase = ((posMs - offset) % periodMs) / periodMs;
        return Math.exp(-phase * 4.5);
      }
    }
    return 0;
  }

  function stepWaveformReactiveFrame() {
    waveformRafId = null;
    const fxMode = getWaveformFxMode();
    const host = getWaveformFxHost();
    if (!host) return;
    if (!isPlayingSnapshot(state.snapshot) || document.hidden || fxMode === "off" || isReducedMotionPreferred()) {
      if (!waveformReactiveReset) resetWaveformReactiveVars(host);
      return;
    }

    const posMs = state.axis === "youtube"
      ? (RYTM.youtubeAxis?.getCurrentPositionMs?.() || 0)
      : getInterpolatedPosMs();
    const map = state.axis === "music" && state.currentWaveformTrackId === state.lastTrackId
      ? state.currentWaveform
      : null;
    const dur = (state.axis === "music" ? getMusicDurationMs() : 0) || map?.duration_ms || 0;

    let rawEnergy = 0;
    let rawBeat = 0;
    let rawClimax = 0;
    const activeSection = map ? findWaveformSectionAt(map, posMs) : null;
    const sectionLabel = activeSection ? getWaveformSectionLabel(activeSection.kind) : "";

    if (map && map.peaks.length > 0 && dur > 0) {
      const ratio = Math.max(0, Math.min(1, posMs / dur));
      const idx = Math.max(0, Math.min(map.peaks.length - 1, Math.floor(ratio * map.peaks.length)));
      const peakNorm = map.peaks[idx] / 255;
      const lowNorm = (map.low[idx] ?? map.peaks[idx]) / 255;
      rawEnergy = Math.min(1, peakNorm * 0.72 + lowNorm * 0.28);
      rawBeat = computeBeatPulse(map, posMs);

      if (activeSection && (activeSection.kind === "chorus" || activeSection.kind === "drop")) {
        rawClimax = Math.max(0.58, Math.min(1, activeSection.intensity / 255));
      }
      if (map.climax_ms !== null) {
        const dist = Math.abs(posMs - map.climax_ms);
        if (dist < 4500) {
          rawClimax = Math.max(rawClimax, 1 - (dist / 4500) * 0.42);
        }
      }
      if (map.peak_drop_ms !== null) {
        const dist = posMs - map.peak_drop_ms;
        if (dist >= 0 && dist < 3000) {
          rawClimax = Math.max(rawClimax, 1 - (dist / 3000) * 0.35);
        }
      }
    }

    if (Date.now() - liveSpectrumAt < 280) {
      rawEnergy = Math.max(rawEnergy, liveSpectrumEnergy * 0.9);
      rawBeat = Math.max(rawBeat, liveSpectrumBass * 0.85);
    }

    const scale = fxMode === "subtle" ? 0.45 : 1.0;
    waveformSmoothedBeat += (Math.min(1, rawBeat * scale) - waveformSmoothedBeat) * 0.35;
    waveformSmoothedEnergy += (Math.min(1, rawEnergy * scale) - waveformSmoothedEnergy) * 0.22;
    waveformSmoothedClimax += (Math.min(1, rawClimax * scale) - waveformSmoothedClimax) * 0.14;

    const beatCss = waveformSmoothedBeat < 0.005 ? "0" : waveformSmoothedBeat.toFixed(3);
    const energyCss = waveformSmoothedEnergy < 0.005 ? "0" : waveformSmoothedEnergy.toFixed(3);
    const climaxCss = waveformSmoothedClimax < 0.005 ? "0" : waveformSmoothedClimax.toFixed(3);
    const climaxAttr = rawClimax >= 0.5 || waveformSmoothedClimax >= 0.42 ? "1" : "0";

    if (beatCss !== waveformLastBeatCss) {
      setWaveformConsumerVar("--rytm-beat", beatCss);
      waveformLastBeatCss = beatCss;
    }
    if (energyCss !== waveformLastEnergyCss) {
      setWaveformConsumerVar("--rytm-energy", energyCss);
      waveformLastEnergyCss = energyCss;
    }
    if (climaxCss !== waveformLastClimaxCss) {
      setWaveformConsumerVar("--rytm-climax", climaxCss);
      waveformLastClimaxCss = climaxCss;
    }
    if (climaxAttr !== waveformLastClimaxAttr) {
      host.setAttribute("data-waveform-climax", climaxAttr);
      waveformLastClimaxAttr = climaxAttr;
    }
    syncWaveformBridgeState({
      activeSection,
      sectionLabel,
      beat: waveformSmoothedBeat,
      energy: waveformSmoothedEnergy,
      climax: waveformSmoothedClimax,
      isClimax: climaxAttr === "1",
      playing: true
    });
    waveformReactiveReset = false;
    waveformRafId = requestAnimationFrame(stepWaveformReactiveFrame);
  }

  function syncWaveformReactiveLoop() {
    const host = getWaveformFxHost();
    const fxMode = getWaveformFxMode();
    const fxModeChanged = waveformLastFxAttr !== fxMode;
    if (host && fxModeChanged) {
      host.setAttribute("data-waveform-fx", fxMode);
      waveformLastFxAttr = fxMode;
    }
    const shouldRun = Boolean(
      isPlayingSnapshot(state.snapshot)
      && !document.hidden
      && fxMode !== "off"
      && !isReducedMotionPreferred()
    );
    if (!shouldRun) {
      if (waveformRafId !== null) {
        cancelAnimationFrame(waveformRafId);
        waveformRafId = null;
      }
      if (!waveformReactiveReset) {
        resetWaveformReactiveVars(host);
        if (fxModeChanged && typeof RYTM.miniPlayer?.drawWave === "function" && RYTM.miniPlayer.enabled) {
          RYTM.miniPlayer.drawWave({ force: true });
        }
      } else if (fxModeChanged) {
        syncWaveformBridgeState({
          notifyLyrics: true,
          notifyMini: true,
          activeSection: null,
          sectionLabel: "",
          beat: 0,
          energy: 0,
          climax: 0,
          isClimax: false,
          playing: Boolean(isPlayingSnapshot(state.snapshot))
        });
      }
      return;
    }
    if (fxModeChanged) {
      syncWaveformBridgeState({ notifyLyrics: true, notifyMini: true, playing: true });
    }
    waveformReactiveReset = false;
    if (waveformRafId === null) {
      waveformRafId = requestAnimationFrame(stepWaveformReactiveFrame);
    }
  }

  function normalizePlaybackEpoch(raw) {
    if (typeof raw !== "string") return null;
    const trimmed = raw.trim();
    return trimmed ? trimmed : null;
  }

  function splitPlaybackEpochNumber(epoch) {
    let idx = epoch.length;
    while (idx > 0) {
      const code = epoch.charCodeAt(idx - 1);
      if (code < 48 || code > 57) break;
      idx--;
    }
    if (idx >= epoch.length) return null;
    const num = Number(epoch.slice(idx));
    if (!Number.isFinite(num)) return null;
    return { prefix: epoch.slice(0, idx), num };
  }

  function isPlaybackEpochOlder(candidate, current) {
    if (!candidate || !current || candidate === current) return false;
    const candParts = splitPlaybackEpochNumber(candidate);
    const curParts = splitPlaybackEpochNumber(current);
    if (candParts && curParts && candParts.prefix === curParts.prefix) {
      return candParts.num < curParts.num;
    }
    return false;
  }

  // Rule R6 completeness precedence for same-track waveform maps. Complete
  // offline analysis always upgrades partial live snapshots and can never be
  // downgraded back to partial, regardless of live revision number.
  function shouldAcceptWaveformMap(currentMap, currentEpoch, incomingMap, incomingEpoch) {
    if (!currentMap || typeof currentMap !== "object") return true;
    const curComplete = currentMap.is_complete === true;
    const nextComplete = incomingMap.is_complete === true;
    if (curComplete && !nextComplete) return false;

    const curEpoch = normalizePlaybackEpoch(currentEpoch);
    const nextEpoch = normalizePlaybackEpoch(incomingEpoch);
    if (nextEpoch && curEpoch && isPlaybackEpochOlder(nextEpoch, curEpoch)) return false;

    const curVersion = Number(currentMap.version) || 1;
    const nextVersion = Number(incomingMap.version) || 1;
    if (nextVersion !== curVersion) return nextVersion > curVersion;
    if (nextEpoch && nextEpoch !== curEpoch) return true;

    if (!curComplete && nextComplete) return true;

    const curRev = Number.isFinite(Number(currentMap.revision))
      ? Math.max(0, Math.floor(Number(currentMap.revision)))
      : 0;
    const nextRev = Number.isFinite(Number(incomingMap.revision))
      ? Math.max(0, Math.floor(Number(incomingMap.revision)))
      : 0;
    if (nextRev < curRev) return false;
    if (nextRev === curRev) {
      const prevCov = Number(currentMap.covered_ms) || 0;
      const nextCov = Number(incomingMap.covered_ms) || 0;
      if (nextCov <= prevCov) return false;
    }
    return true;
  }

  function clearTrackWaveformState() {
    state.currentWaveform = null;
    state.currentWaveformTrackId = null;
    state.currentWaveformRevision = -1;
    state.currentWaveformEpoch = null;
    state.waveformFetchSeq++;
    waveformSmoothedBeat = 0;
    waveformSmoothedEnergy = 0;
    waveformSmoothedClimax = 0;
    syncWaveformBridgeState({
      notifyLyrics: true,
      notifyMini: true,
      activeSection: null,
      sectionLabel: "",
      beat: 0,
      energy: 0,
      climax: 0,
      isClimax: false,
      playing: false
    });
    syncWaveformReactiveLoop();
    buildDockWaveform(state.lastTrackId || "ultrafast");
  }

  function applyWaveformMap(trackId, rawMap, playbackEpoch = null) {
    if (!trackId || trackId !== state.lastTrackId || !rawMap || typeof rawMap !== "object") return false;
    const incomingEpoch = normalizePlaybackEpoch(
      playbackEpoch ?? rawMap.playback_epoch ?? rawMap.playbackEpoch ?? null
    );
    if (state.currentWaveformTrackId === trackId && state.currentWaveform) {
      if (!shouldAcceptWaveformMap(state.currentWaveform, state.currentWaveformEpoch, rawMap, incomingEpoch)) {
        return false;
      }
    }
    const normalized = normalizeWaveformMap(rawMap);
    if (!normalized) return false;
    const effectiveEpoch = incomingEpoch ?? (state.currentWaveformTrackId === trackId ? state.currentWaveformEpoch : null);
    state.currentWaveform = normalized;
    state.currentWaveformTrackId = trackId;
    state.currentWaveformRevision = normalized.revision;
    state.currentWaveformEpoch = effectiveEpoch;
    syncWaveformBridgeState({ notifyLyrics: true, notifyMini: true });
    buildDockWaveform(trackId);
    syncWaveformReactiveLoop();
    return true;
  }

  async function fetchTrackWaveform(trackId) {
    if (!trackId || typeof RYTM.api?.getTrackWaveform !== "function") return;
    const seq = ++state.waveformFetchSeq;
    try {
      const res = await RYTM.api.getTrackWaveform(trackId);
      if (seq !== state.waveformFetchSeq || state.lastTrackId !== trackId) return;
      const map = res && res.map && typeof res.map === "object" ? res.map : res;
      const epoch = res && typeof res === "object" ? (res.playback_epoch ?? res.playbackEpoch ?? null) : null;
      if (map && typeof map === "object") {
        applyWaveformMap(trackId, map, epoch);
      }
    } catch (_) {
      // Waveform map may still be analyzing or unavailable.
    }
  }

  function handleWaveformUpdated(payload) {
    if (!payload || typeof payload !== "object") return;
    const trackId = typeof payload.track_id === "string" ? payload.track_id : null;
    if (!trackId || trackId !== state.lastTrackId) return;
    const map = payload.map && typeof payload.map === "object" ? payload.map : null;
    if (!map) return;
    applyWaveformMap(trackId, map, payload.playback_epoch ?? payload.playbackEpoch ?? null);
  }

  function ensureDockWaveformStructure(wf) {
    if (!wf) return {};
    let track = wf.querySelector(".dock-scrub-track");
    let fill = document.getElementById("dockScrubFill");
    if (!fill) {
      if (!track) {
        track = document.createElement("div");
        track.className = "dock-scrub-track";
        wf.prepend(track);
      }
      fill = document.createElement("div");
      fill.className = "dock-scrub-fill";
      fill.id = "dockScrubFill";
      track.appendChild(fill);
    }
    let canvas = wf.querySelector(".wf-canvas");
    if (!canvas) {
      canvas = document.createElement("canvas");
      canvas.className = "wf-canvas";
      canvas.setAttribute("aria-hidden", "true");
      canvas.hidden = true;
      if (track && track.parentNode === wf) track.after(canvas);
      else wf.prepend(canvas);
    }
    let sbOverlay = document.getElementById("dockSbOverlay");
    let markers = wf.querySelector(".wf-markers");
    if (!markers) {
      markers = document.createElement("div");
      markers.className = "wf-markers";
      markers.hidden = true;
      if (sbOverlay && sbOverlay.parentNode === wf) sbOverlay.after(markers);
      else wf.appendChild(markers);
    }
    let hoverTip = wf.querySelector(".wf-hover-tip");
    if (!hoverTip) {
      hoverTip = document.createElement("div");
      hoverTip.className = "wf-hover-tip";
      hoverTip.setAttribute("aria-hidden", "true");
      hoverTip.hidden = true;
      wf.appendChild(hoverTip);
    }
    return { track, fill, canvas, markers, hoverTip };
  }

  function waveformSeekEndMs(duration) {
    const loop = state.snapshot?.ab_loop;
    return Array.isArray(loop) && loop[1] > loop[0] ? Math.min(duration, loop[1]) : duration;
  }

  function renderDockWaveformMarkers(wf = document.getElementById("dockWaveform")) {
    if (!wf) return;
    const { markers, hoverTip } = ensureDockWaveformStructure(wf);
    if (!markers) return;
    markers.replaceChildren();
    const map = state.currentWaveformTrackId === state.lastTrackId ? state.currentWaveform : null;
    const dur = getMusicDurationMs() || map?.duration_ms || 0;
    waveformMarkerDurationMs = dur;
    waveformMarkerEndMs = waveformSeekEndMs(dur);
    if (!map || !Array.isArray(map.sections) || dur <= 0) {
      if (hoverTip) hoverTip.hidden = true;
      markers.hidden = true;
      return;
    }
    const jumpPrefix = tx("waveform_jump_drop", "Jump to Drop / Chorus", "サビ・ドロップへ");
    const markerKind = map.sections.some((sec) => sec.kind === "chorus" && sec.start_ms < waveformMarkerEndMs)
      ? "chorus" : "drop";
    for (const sec of map.sections) {
      if (sec.kind !== markerKind || sec.start_ms >= waveformMarkerEndMs) continue;
      const startMs = sec.start_ms;
      const pct = (startMs * 100) / dur;
      const secLabel = getWaveformSectionLabel(sec.kind);
      const timeLabel = fmtTime(startMs);
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = sec.kind === "drop" ? "wf-marker wf-marker--drop" : "wf-marker wf-marker--chorus";
      btn.style.left = `${pct}%`;
      btn.dataset.startMs = String(startMs);
      btn.dataset.kind = sec.kind;
      btn.setAttribute("aria-label", `${jumpPrefix}: ${secLabel} (${timeLabel})`);
      btn.title = `${secLabel} · ${timeLabel}`;
      const labelEl = document.createElement("span");
      labelEl.className = "wf-marker-label";
      labelEl.textContent = secLabel;
      btn.appendChild(labelEl);
      btn.addEventListener("pointerdown", (e) => {
        e.stopPropagation();
      });
      btn.addEventListener("click", (e) => {
        e.preventDefault();
        e.stopPropagation();
        if (state.axis === "music" && state.currentWaveform === map && state.currentWaveformTrackId === state.lastTrackId
            && startMs < waveformSeekEndMs(getMusicDurationMs() || map.duration_ms)) {
          seekTo(startMs);
        }
      });
      btn.addEventListener("keydown", (e) => {
        if (["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "0"].includes(e.key)) {
          e.stopPropagation();
        }
      });
      markers.appendChild(btn);
    }
    markers.hidden = markers.childElementCount === 0;
  }

  function drawDockWaveformCanvas(ratioOverride = null) {
    const wf = document.getElementById("dockWaveform");
    if (!wf) return;
    const { canvas } = ensureDockWaveformStructure(wf);
    const map = state.currentWaveformTrackId === state.lastTrackId ? state.currentWaveform : null;
    const dur = getMusicDurationMs() || map?.duration_ms || 0;
    if (map && (dur !== waveformMarkerDurationMs || waveformSeekEndMs(dur) !== waveformMarkerEndMs)) {
      renderDockWaveformMarkers(wf);
    }
    const hasWaveform = Boolean(map && Array.isArray(map.peaks) && map.peaks.length > 0);
    wf.classList.toggle("has-waveform", hasWaveform);
    if (!canvas) return;
    if (!hasWaveform) {
      canvas.hidden = true;
      const ctx = canvas.getContext("2d");
      if (ctx && canvas.width > 0 && canvas.height > 0) {
        ctx.clearRect(0, 0, canvas.width, canvas.height);
      }
      return;
    }
    canvas.hidden = false;
    const rect = wf.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;

    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const targetW = Math.max(1, Math.round(rect.width * dpr));
    const targetH = Math.max(1, Math.round(rect.height * dpr));
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    const cssW = rect.width;
    const cssH = rect.height;
    ctx.clearRect(0, 0, cssW, cssH);

    if (typeof ratioOverride === "number" && Number.isFinite(ratioOverride)) {
      waveformLastRatio = Math.max(0, Math.min(1, ratioOverride));
    } else if (dur > 0) {
      waveformLastRatio = Math.max(0, Math.min(1, getInterpolatedPosMs() / dur));
    }
    const progressRatio = waveformLastRatio;

    const palette = readWaveformPalette();
    const highPlayedRgb = [
      Math.round((palette.accentRgb[0] + palette.textRgb[0]) * 0.5),
      Math.round((palette.accentRgb[1] + palette.textRgb[1]) * 0.5),
      Math.round((palette.accentRgb[2] + palette.textRgb[2]) * 0.5)
    ];

    const binCount = map.peaks.length;
    const energyBins = map.version >= 2;
    const barCount = Math.max(24, Math.min(220, Math.floor(cssW / 3)));
    const step = cssW / barCount;
    const barW = Math.max(1.5, Math.min(3, step - 1));
    const xOffset = (step - barW) * 0.5;
    const cy = cssH * 0.5;
    const coveredRatio = map.is_complete ? 1 : (dur > 0 ? Math.max(0, Math.min(1, map.covered_ms / dur)) : 1);
    const shimmerPhase = isReducedMotionPreferred() ? 0 : performance.now() * 0.004;

    for (let i = 0; i < barCount; i++) {
      const b0 = Math.floor((i * binCount) / barCount);
      const b1 = Math.max(b0 + 1, Math.floor(((i + 1) * binCount) / barCount));
      let peakMax = 0;
      let peakPower = 0;
      let lowSum = 0;
      let midSum = 0;
      let highSum = 0;
      for (let b = b0; b < b1; b++) {
        const pk = map.peaks[b] || 0;
        if (energyBins) peakPower += pk * pk;
        else peakMax = Math.max(peakMax, pk);
        lowSum += map.low[b] ?? pk;
        midSum += map.mid[b] ?? pk;
        highSum += map.high[b] ?? pk;
      }
      const span = b1 - b0;
      const peakNorm = (energyBins ? Math.sqrt(peakPower / span) : peakMax) / 255;
      const lowNorm = lowSum / (span * 255);
      const midNorm = midSum / (span * 255);
      const highNorm = highSum / (span * 255);
      const x = i * step + xOffset;
      const barRatio = (i + 0.5) / barCount;

      if (!map.is_complete && barRatio > coveredRatio) {
        const shimmerAmp = 0.16 + 0.1 * Math.sin(shimmerPhase + i * 0.42);
        const shimmerH = Math.max(2, shimmerAmp * (cssH - 6));
        ctx.fillStyle = rgbaStr(palette.mutedRgb, 0.24);
        ctx.fillRect(x, cy - shimmerH * 0.5, barW, shimmerH);
        continue;
      }

      const played = barRatio <= progressRatio;
      const totalH = Math.max(2, peakNorm * (cssH - 4));
      const bandSum = lowNorm + midNorm + highNorm || 1;
      const lowFrac = lowNorm / bandSum;
      const midFrac = midNorm / bandSum;
      const highFrac = highNorm / bandSum;

      // High-band outer spectral silhouette
      ctx.fillStyle = played
        ? rgbaStr(highPlayedRgb, 0.44 + 0.42 * highFrac)
        : rgbaStr(palette.mutedRgb, 0.34);
      ctx.fillRect(x, cy - totalH * 0.5, barW, totalH);

      // Mid-band body
      const midH = Math.max(2, totalH * Math.min(1, 0.42 + midFrac * 0.95));
      ctx.fillStyle = played
        ? rgbaStr(palette.accentRgb, 0.92)
        : rgbaStr(palette.accentRgb, 0.28);
      ctx.fillRect(x, cy - midH * 0.5, barW, midH);

      // Low-band bass core
      const lowH = Math.max(1.5, totalH * Math.min(0.85, 0.24 + lowFrac * 0.95));
      ctx.fillStyle = played
        ? rgbaStr(palette.secondaryRgb, 0.84)
        : rgbaStr(palette.secondaryRgb, 0.24);
      ctx.fillRect(x, cy - lowH * 0.5, barW, lowH);
    }

    const playheadX = Math.max(0.75, Math.min(cssW - 0.75, progressRatio * cssW));
    ctx.fillStyle = rgbaStr(palette.textRgb, 0.92);
    ctx.fillRect(playheadX - 0.75, 1, 1.5, Math.max(2, cssH - 2));
  }

  function buildDockWaveform(_seedStr = "ultrafast") {
    const wf = document.getElementById("dockWaveform");
    if (!wf) return;
    ensureDockWaveformStructure(wf);
    if (!wf.hasAttribute("tabindex")) wf.setAttribute("tabindex", "0");
    wf.setAttribute("role", "slider");
    wf.setAttribute("aria-valuemin", "0");
    renderDockSponsorMarkers();
    renderDockWaveformMarkers(wf);
    drawDockWaveformCanvas();
  }

  function bindMusicWaveform(waveform) {
    if (!waveform) return;
    waveform.style.touchAction = "pan-y";
    const { hoverTip } = ensureDockWaveformStructure(waveform);

    if (typeof ResizeObserver !== "undefined" && !waveformResizeObserver) {
      waveformResizeObserver = new ResizeObserver(() => {
        drawDockWaveformCanvas();
      });
      waveformResizeObserver.observe(waveform);
    }

    const SCRUB_SEEK_THROTTLE_MS = 80;
    let activeScrubPointerId = null;
    let lastSentSeekMs = -1;
    let lastSentSeekAt = 0;
    let pendingSeekMs = null;
    let pendingSeekTimer = null;

    const clearPendingScrubTimer = () => {
      if (pendingSeekTimer !== null) {
        clearTimeout(pendingSeekTimer);
        pendingSeekTimer = null;
      }
    };

    const commitScrubSeek = (targetMs) => {
      const roundedMs = Math.max(0, Math.round(targetMs));
      if (roundedMs === lastSentSeekMs) return;
      lastSentSeekMs = roundedMs;
      lastSentSeekAt = Date.now();
      seekTo(roundedMs);
    };

    const resolveScrubTarget = (clientX) => {
      const duration = getMusicDurationMs();
      const { left, width } = waveform.getBoundingClientRect();
      if (!duration || !width) return null;
      const ratio = Math.max(0, Math.min(1, (clientX - left) / width));
      return { duration, ratio, targetMs: duration * ratio };
    };

    const previewScrub = (target) => {
      waveformScrubOverrideRatio = target.ratio;
      renderMusicProgress("dock", target.targetMs, target.duration, target.ratio);
    };

    const scheduleScrubSeek = (targetMs, { immediate = false } = {}) => {
      const roundedMs = Math.max(0, Math.round(targetMs));
      if (roundedMs === lastSentSeekMs) {
        pendingSeekMs = null;
        clearPendingScrubTimer();
        return;
      }
      const elapsed = Date.now() - lastSentSeekAt;
      if (immediate || elapsed >= SCRUB_SEEK_THROTTLE_MS) {
        pendingSeekMs = null;
        clearPendingScrubTimer();
        commitScrubSeek(roundedMs);
        return;
      }
      pendingSeekMs = roundedMs;
      if (pendingSeekTimer === null) {
        pendingSeekTimer = setTimeout(() => {
          pendingSeekTimer = null;
          if (pendingSeekMs !== null && state.axis === "music") {
            const nextMs = pendingSeekMs;
            pendingSeekMs = null;
            commitScrubSeek(nextMs);
          }
        }, Math.max(16, SCRUB_SEEK_THROTTLE_MS - elapsed));
      }
    };

    const finishScrubDrag = (clientX, shouldCommitFinal) => {
      clearPendingScrubTimer();
      let finalMs = pendingSeekMs;
      pendingSeekMs = null;
      if (shouldCommitFinal && typeof clientX === "number" && Number.isFinite(clientX)) {
        const resolved = resolveScrubTarget(clientX);
        if (resolved) {
          previewScrub(resolved);
          finalMs = resolved.targetMs;
        }
      }
      waveformScrubOverrideRatio = null;
      activeScrubPointerId = null;
      if (shouldCommitFinal && finalMs !== null && state.axis === "music") {
        commitScrubSeek(finalMs);
      }
    };

    const updateHoverTip = (clientX, marker = null) => {
      if (!hoverTip) return;
      const map = state.currentWaveformTrackId === state.lastTrackId ? state.currentWaveform : null;
      const duration = getMusicDurationMs() || map?.duration_ms || 0;
      const { left, width } = waveform.getBoundingClientRect();
      if (state.axis !== "music" || !duration || !width) {
        hoverTip.hidden = true;
        return;
      }
      const start = readWaveformTimestamp(marker?.dataset?.startMs);
      const ratio = start !== null ? start / duration : Math.max(0, Math.min(1, (clientX - left) / width));
      const hoverMs = start ?? Math.round(duration * ratio);
      const sec = findWaveformSectionAt(map, hoverMs);
      const secLabel = sec ? getWaveformSectionLabel(sec.kind) : "";
      hoverTip.textContent = secLabel ? `${fmtTime(hoverMs)} · ${secLabel}` : fmtTime(hoverMs);
      hoverTip.style.left = `${(ratio * 100).toFixed(2)}%`;
      hoverTip.hidden = false;
    };

    waveform.addEventListener("pointerdown", (e) => {
      if (e.target && e.target.closest && e.target.closest(".wf-marker")) return;
      if (e.button !== 0 || state.axis !== "music" || !getMusicDurationMs()) return;
      clearPendingScrubTimer();
      pendingSeekMs = null;
      lastSentSeekMs = -1;
      activeScrubPointerId = e.pointerId;
      waveform.setPointerCapture?.(e.pointerId);
      const resolved = resolveScrubTarget(e.clientX);
      if (resolved) {
        previewScrub(resolved);
        scheduleScrubSeek(resolved.targetMs, { immediate: true });
      }
      updateHoverTip(e.clientX);
    });
    waveform.addEventListener("pointermove", (e) => {
      const isCaptured =
        activeScrubPointerId === e.pointerId
        || Boolean(waveform.hasPointerCapture?.(e.pointerId));
      if (isCaptured && state.axis === "music") {
        const resolved = resolveScrubTarget(e.clientX);
        if (resolved) {
          previewScrub(resolved);
          scheduleScrubSeek(resolved.targetMs, { immediate: false });
        }
        updateHoverTip(e.clientX);
      } else if (e.pointerType !== "touch") {
        updateHoverTip(e.clientX, e.target?.closest?.(".wf-marker"));
      }
    });
    waveform.addEventListener("pointerup", (e) => {
      const isCaptured =
        activeScrubPointerId === e.pointerId
        || Boolean(waveform.hasPointerCapture?.(e.pointerId));
      if (!isCaptured) return;
      if (waveform.hasPointerCapture?.(e.pointerId)) {
        try { waveform.releasePointerCapture(e.pointerId); } catch (_) {}
      }
      finishScrubDrag(e.clientX, true);
    });
    waveform.addEventListener("lostpointercapture", (e) => {
      if (activeScrubPointerId === e.pointerId) {
        finishScrubDrag(null, true);
      }
    });
    waveform.addEventListener("pointerleave", () => {
      if (hoverTip && activeScrubPointerId === null) hoverTip.hidden = true;
    });
    waveform.addEventListener("pointercancel", (e) => {
      if (activeScrubPointerId === e.pointerId || Boolean(waveform.hasPointerCapture?.(e.pointerId))) {
        finishScrubDrag(null, false);
      }
      if (hoverTip) hoverTip.hidden = true;
    });
    waveform.addEventListener("keydown", (e) => {
      if (e.target !== waveform) return;
      if (e.isComposing || e.keyCode === 229 || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey || state.axis !== "music" || !state.snapshot?.current_track) return;
      const duration = getMusicDurationMs();
      const pos = getInterpolatedPosMs();
      let target;
      switch (e.key) {
        case "0":
        case "Home": target = 0; break;
        case "End": target = duration; break;
        case "ArrowRight":
        case "ArrowUp": target = duration ? Math.min(duration, pos + 5000) : pos + 5000; break;
        case "ArrowLeft":
        case "ArrowDown": target = Math.max(0, pos - 5000); break;
        default: return;
      }
      e.preventDefault();
      e.stopPropagation();
      seekTo(target);
    });
  }

  function renderDockSponsorMarkers() {
    const overlay = document.getElementById("dockSbOverlay");
    const dur = state.snapshot?.duration_ms || state.snapshot?.current_track?.duration_ms || 0;
    if (!overlay) return;
    if (!dur) {
      overlay.innerHTML = "";
      return;
    }
    let html = "";
    state.sponsorSegments.forEach((seg) => {
      const left = (seg.start_ms / dur) * 100;
      const width = Math.max(0.8, ((seg.end_ms - seg.start_ms) / dur) * 100);
      html += `<span class="sb-seg" data-cat="${escapeAttr(seg.category)}" style="left:${left}%;width:${width}%;border-radius:3px"></span>`;
    });
    if (state.snapshot?.ab_loop) {
      const [a, b] = state.snapshot.ab_loop;
      const left = (a / dur) * 100;
      const width = Math.max(0.8, ((b - a) / dur) * 100);
      html += `<span class="ab-range" style="left:${left}%;width:${width}%"></span>`;
    }
    overlay.innerHTML = html;
  }

  function syncDockUI() {
    const snap = state.snapshot;
    if (!snap) return;
    const tr = snap.current_track;
    const playing = isPlayingSnapshot(snap);

    const art = document.getElementById("dockArt");
    if (art) art.src = mediaCover(tr);
    const title = document.getElementById("dockTitle");
    const artist = document.getElementById("dockArtist");
    if (title) title.textContent = tr ? tr.title : RYTM.i18n.t("select_track");
    if (artist) artist.textContent = tr ? `${tr.artist}${tr.is_cached ? ` · ${RYTM.i18n.t("track_cached")}` : ""}` : RYTM.i18n.t("status_ready");

    const playIcon = document.getElementById("dockPlayIcon");
    if (playIcon) {
      const label = playing ? tx("pause", "Pause", "一時停止") : tx("play", "Play", "再生");
      playIcon.parentElement?.setAttribute("aria-label", label);
      if (playIcon.parentElement) playIcon.parentElement.title = label;
      playIcon.innerHTML = playing
        ? '<rect x="6" y="4" width="4" height="16"/><rect x="14" y="4" width="4" height="16"/>'
        : '<polygon points="7 4 20 12 7 20 7 4"/>';
    }

    const likeBtn = document.getElementById("dockLikeBtn");
    if (likeBtn) {
      const liked = Boolean(tr && (tr.is_liked || isTrackLiked(tr.id)));
      likeBtn.classList.toggle("active", liked);
      likeBtn.classList.toggle("is-idle", !tr);
      likeBtn.style.color = liked ? "var(--danger)" : "";
      likeBtn.setAttribute("aria-pressed", liked ? "true" : "false");
    }

    const q = snap.queue || {};
    syncDockTransport(queueOutlook());
    const repBtn = document.getElementById("dockRepeatBtn");
    if (repBtn) {
      const rep = q.repeat || "off";
      repBtn.dataset.repeat = rep;
      repBtn.classList.toggle("active", rep !== "off");
      repBtn.setAttribute("aria-expanded", String(Boolean(state.repeatPopoverOpen)));
      const tipKey = rep === "one" ? "repeat_one" : (rep === "all" ? "repeat_all" : "repeat_off");
      const tip = RYTM.i18n.t(tipKey);
      repBtn.title = tip;
      repBtn.setAttribute("aria-label", tip);
      const iconEl = document.getElementById("dockRepeatIcon");
      if (iconEl) {
        iconEl.innerHTML = rep === "one"
          ? '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/><path d="M11 10.5L12.5 9v6"/></svg>'
          : '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/></svg>';
      }
      const abDot = document.getElementById("dockAbDot");
      if (abDot) {
        const abActive = Boolean(snap.ab_loop || state.abPendingA !== null);
        abDot.classList.toggle("hidden", !abActive);
      }
    }
    if (state.repeatPopoverOpen) renderRepeatModePopover();

    const vol = document.getElementById("dockVolume");
    if (vol && document.activeElement !== vol) {
      vol.value = String(Math.round((snap.muted ? 0 : (snap.volume ?? 0.85)) * 100));
    }
    const mute = document.getElementById("dockMuteBtn");
    if (mute) {
      const muted = Boolean(snap.muted);
      mute.classList.toggle("active", muted);
      mute.setAttribute("aria-pressed", String(muted));
      const svg = mute.querySelector("svg");
      if (svg) {
        svg.innerHTML = '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/>'
          + (muted ? '<path d="M3 3l18 18"/>' : '<path d="M15.54 8.46a5 5 0 0 1 0 7.07M19.07 4.93a10 10 0 0 1 0 14.14"/>');
      }
    }

    syncMusicSpeedUI();

    updateProgressTick();
  }

  function syncMusicSpeedUI() {
    const button = document.getElementById("dockSpeedBtn");
    if (!button) return;
    const rate = state.snapshot?.playback_rate ?? 1;
    const badge = button.querySelector("#dockSpeedLabel, [data-speed-label]") || button;
    badge.textContent = `${rate}x`;
    const label = tx("playback_speed", "Playback speed", "再生速度");
    button.title = label;
    button.setAttribute("aria-label", `${label} (${rate}x)`);
    document.getElementById("dockSpeedMenu")?.querySelectorAll("[data-dock-speed]").forEach((choice) => {
      const active = Number(choice.dataset.dockSpeed) === rate;
      choice.classList.toggle("active", active);
      choice.setAttribute("aria-checked", String(active));
    });
  }

  let speedQueue = Promise.resolve();

  function setMusicSpeed(rate) {
    if (!musicRates.includes(rate)) return;
    speedQueue = speedQueue.then(async () => {
      if (state.axis !== "music") return;
      const snap = await RYTM.api.setVolume({ playback_rate: rate });
      if (snap && state.axis === "music") applySnapshot(snap);
    }).catch((err) => showToast("error", err?.message || RYTM.i18n.t("err_playback")));
  }

  function wireMusicSpeed() {
    const mute = document.getElementById("dockMuteBtn");
    if (!mute) return;
    if (!document.getElementById("dockSpeedBtn")) {
      mute.insertAdjacentHTML("beforebegin", `
        <div class="dock-speed-wrap" style="position:relative">
          <button class="ctrl-btn" id="dockSpeedBtn" type="button">1x</button>
          <div class="account-popover dock-speed-menu" id="dockSpeedMenu" style="top:auto;bottom:calc(100% + 8px);min-width:88px" hidden></div>
        </div>`);
    }
    const button = document.getElementById("dockSpeedBtn");
    const menu = document.getElementById("dockSpeedMenu");
    if (!menu) return;
    button.setAttribute("aria-haspopup", "menu");
    button.setAttribute("aria-controls", menu.id);
    menu.setAttribute("role", "menu");
    if (!menu.querySelector("[data-dock-speed]")) {
      menu.innerHTML = musicRates.map((rate) => `<button class="account-menu-item" type="button" data-dock-speed="${rate}">${rate}x</button>`).join("");
    }
    const choices = Array.from(menu.querySelectorAll("[data-dock-speed]"));
    choices.forEach((choice) => choice.setAttribute("role", "menuitemradio"));

    const setOpen = (open, focus = false) => {
      menu.hidden = !open;
      menu.classList.toggle("hidden", !open);
      menu.classList.toggle("open", open);
      button.setAttribute("aria-expanded", String(open));
      if (focus) (open ? choices.find((choice) => choice.classList.contains("active")) || choices[0] : button)?.focus();
    };
    setOpen(false);
    syncMusicSpeedUI();
    button.addEventListener("click", () => setOpen(menu.hidden, true));
    menu.addEventListener("click", (e) => {
      const choice = e.target.closest("[data-dock-speed]");
      if (!choice) return;
      setMusicSpeed(Number(choice.dataset.dockSpeed));
      setOpen(false, true);
    });
    menu.addEventListener("keydown", (e) => {
      if (e.isComposing || e.keyCode === 229 || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
      const index = choices.indexOf(document.activeElement);
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        choices[(index + (e.key === "ArrowDown" ? 1 : -1) + choices.length) % choices.length]?.focus();
      } else if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setOpen(false, true);
      }
    });
    document.addEventListener("click", (e) => {
      if (!menu.hidden && !isEventInside(e, button, menu)) setOpen(false);
    });
    button.parentElement.addEventListener("focusout", (e) => {
      if (!menu.hidden && e.relatedTarget !== button && !menu.contains(e.relatedTarget)) setOpen(false);
    });
  }

  function getEffectiveSleepRemainingMs() {
    const st = state.sleepTimer;
    if (!st || !st.active) return 0;
    if (st.mode === "end_of_track") {
      const pos = state.axis === "youtube" ? RYTM.youtubeAxis.getCurrentPositionMs() : getInterpolatedPosMs();
      const dur = state.axis === "youtube"
        ? (RYTM.youtubeAxis.getDurationMs?.() || state.snapshot?.duration_ms || 0)
        : (state.snapshot?.duration_ms || state.snapshot?.current_track?.duration_ms || 0);
      return dur > 0 ? Math.max(0, dur - pos) : (st.remaining_ms || 0);
    }
    const elapsed = Math.max(0, Date.now() - state.lastSleepSyncAt);
    return Math.max(0, (st.remaining_ms || 0) - elapsed);
  }

  function matchSleepPresetFromRemaining(remMs) {
    const mins = Math.max(0, (remMs || 0) / 60000);
    if (mins <= 15) return "15";
    if (mins <= 30) return "30";
    if (mins <= 45) return "45";
    return "60";
  }

  function applySleepTimerState(status) {
    if (!status) return;
    const payload = status.sleep_timer || status;
    const prevActive = Boolean(state.sleepTimer?.active);
    const prevMode = state.sleepTimer?.mode || "off";
    const nextActive = Boolean(payload.active);
    const nextMode = payload.mode || "off";
    const nextRem = Math.max(0, Number(payload.remaining_ms) || 0);

    state.sleepTimer = {
      active: nextActive,
      mode: nextMode,
      minutes: Number(payload.minutes) || null,
      remaining_ms: nextRem,
      fading: Boolean(payload.fading)
    };
    state.lastSleepSyncAt = Date.now();
    RYTM.youtubeAxis?.onSleepTimer?.(state.sleepTimer);

    if (!nextActive || nextMode === "off") {
      state.sleepSelectedPreset = "off";
    } else if (nextMode === "end_of_track") {
      state.sleepSelectedPreset = "end_of_track";
    } else if (!state.sleepSelectedPreset || !["15", "30", "45", "60"].includes(state.sleepSelectedPreset)) {
      state.sleepSelectedPreset = matchSleepPresetFromRemaining(nextRem);
    }

    updateSleepTimerUi();
    if (state.sleepPopoverOpen && (prevActive !== nextActive || prevMode !== nextMode)) {
      renderSleepTimerPopover();
    }
  }

  async function setSleepTimer(payload) {
    if (typeof RYTM.api?.setSleepTimer !== "function") return;
    try {
      const next = await RYTM.api.setSleepTimer(payload);
      if (next) applySleepTimerState(next);
    } catch (err) {
      showToast("error", err?.message || String(err));
    }
  }

  async function refreshSleepTimer() {
    if (typeof RYTM.api?.getSleepTimer !== "function") return;
    const status = await RYTM.api.getSleepTimer().catch(() => null);
    if (status) applySleepTimerState(status);
  }

  function updateSleepTimerUi() {
    const btn = document.getElementById("dockSleepBtn");
    const badge = document.getElementById("dockSleepBadge");
    const statusEl = document.getElementById("sleepTimerStatusText");
    const st = state.sleepTimer;
    const active = Boolean(st && st.active);
    const remMs = getEffectiveSleepRemainingMs();

    if (btn) {
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-expanded", String(Boolean(state.sleepPopoverOpen)));
    }
    if (badge) {
      badge.classList.toggle("hidden", !active);
      if (active) {
        badge.textContent = st.fading ? "FADE" : (st.mode === "end_of_track" && remMs <= 0 ? "EOT" : fmtTime(remMs));
      } else {
        badge.textContent = "";
      }
    }
    if (statusEl) {
      if (!active) {
        statusEl.textContent = RYTM.i18n.t("sleep_off");
      } else if (st.fading) {
        statusEl.textContent = RYTM.i18n.t("sleep_fading");
      } else {
        statusEl.textContent = RYTM.i18n.t("sleep_remaining", { time: fmtTime(remMs) });
      }
    }
  }

  function setSleepPopoverOpen(open) {
    state.sleepPopoverOpen = Boolean(open);
    const pop = document.getElementById("sleepTimerPopover");
    const btn = document.getElementById("dockSleepBtn");
    if (state.sleepPopoverOpen) {
      renderSleepTimerPopover();
      refreshSleepTimer();
    }
    if (pop) pop.classList.toggle("open", state.sleepPopoverOpen);
    if (btn) btn.setAttribute("aria-expanded", String(state.sleepPopoverOpen));
  }

  function toggleSleepPopover() {
    setSleepPopoverOpen(!state.sleepPopoverOpen);
  }

  function renderSleepTimerPopover() {
    const pop = document.getElementById("sleepTimerPopover");
    if (!pop) return;
    const t = RYTM.i18n.t;
    const st = state.sleepTimer;
    const presets = [
      { id: "off", label: t("sleep_off"), payload: { mode: "off" } },
      { id: "15", label: t("sleep_15m"), payload: { mode: "countdown", minutes: 15 } },
      { id: "30", label: t("sleep_30m"), payload: { mode: "countdown", minutes: 30 } },
      { id: "45", label: t("sleep_45m"), payload: { mode: "countdown", minutes: 45 } },
      { id: "60", label: t("sleep_60m"), payload: { mode: "countdown", minutes: 60 } },
      { id: "end_of_track", label: t("sleep_end_of_track"), payload: { mode: "end_of_track" } }
    ];

    const remMs = getEffectiveSleepRemainingMs();
    const activePresetId = !st.active
      ? "off"
      : (st.mode === "end_of_track"
        ? "end_of_track"
        : (state.sleepSelectedPreset && ["15", "30", "45", "60"].includes(state.sleepSelectedPreset)
          ? state.sleepSelectedPreset
          : matchSleepPresetFromRemaining(st.remaining_ms)));

    pop.innerHTML = `
      <div class="sleep-timer-head">
        <span>${escapeHtml(t("sleep_title"))}</span>
        <span class="sleep-timer-status" id="sleepTimerStatusText">${escapeHtml(
          !st.active ? t("sleep_off") : (st.fading ? t("sleep_fading") : t("sleep_remaining", { time: fmtTime(remMs) }))
        )}</span>
      </div>
      <div class="sleep-timer-presets">
        ${presets.map((p) => {
          const isCur = activePresetId === p.id;
          return `<button class="btn btn-sm ${isCur ? "btn-accent" : ""}" data-sleep-preset="${escapeAttr(p.id)}" type="button">${escapeHtml(p.label)}</button>`;
        }).join("")}
      </div>
    `;

    pop.querySelectorAll("[data-sleep-preset]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const chosen = presets.find((p) => p.id === btn.dataset.sleepPreset);
        if (!chosen || typeof RYTM.api?.setSleepTimer !== "function") return;
        state.sleepSelectedPreset = chosen.id;
        await setSleepTimer(chosen.payload);
        if (state.sleepPopoverOpen) renderSleepTimerPopover();
      });
    });
  }

  async function setRepeatMode(nextRep, { notifyToast = false } = {}) {
    if (!["off", "all", "one"].includes(nextRep)) return;
    if (!state.snapshot) state.snapshot = { queue: { items: [], repeat: "off" } };
    if (!state.snapshot.queue) state.snapshot.queue = { items: [], repeat: "off" };
    const prev = state.snapshot.queue.repeat || "off";
    const seq = (state.repeatSeq = (state.repeatSeq || 0) + 1);
    state.snapshot.queue.repeat = nextRep;
    state.repeatOptimisticValue = nextRep;
    state.repeatOptimisticUntil = Date.now() + 1200;
    syncDockUI();
    syncAudioElement(state.snapshot);
    if (state.view === "stage") updateStageMeta();
    try {
      const next = await RYTM.api.updateQueue({ tracks: [], repeat: nextRep });
      if (seq !== state.repeatSeq) return;
      if (next && state.snapshot) {
        state.snapshot.queue = next;
        if (next.repeat === nextRep) {
          state.repeatOptimisticUntil = 0;
          state.repeatOptimisticValue = null;
        }
        syncDockUI();
        syncAudioElement(state.snapshot);
        if (state.view === "stage") updateStageMeta();
        if (notifyToast) {
          const tipKey = nextRep === "one" ? "repeat_one" : (nextRep === "all" ? "repeat_all" : "repeat_off");
          showToast("info", RYTM.i18n.t(tipKey));
        }
      }
    } catch (err) {
      if (seq === state.repeatSeq && state.snapshot?.queue) {
        state.snapshot.queue.repeat = prev;
        state.repeatOptimisticUntil = 0;
        state.repeatOptimisticValue = null;
        syncDockUI();
        syncAudioElement(state.snapshot);
        if (state.view === "stage") updateStageMeta();
      }
      showToast("error", err?.message || RYTM.i18n.t("err_playback"));
    }
  }

  function cycleRepeatMode() {
    const order = ["off", "all", "one"];
    const cur = state.snapshot?.queue?.repeat || "off";
    const nextRep = order[(order.indexOf(cur) + 1) % order.length];
    return setRepeatMode(nextRep, { notifyToast: true });
  }

  async function toggleAbLoopAction() {
    const now = Math.floor(getInterpolatedPosMs());
    const prevPending = state.abPendingA;
    try {
      if (state.snapshot?.ab_loop) {
        state.abPendingA = null;
        const snap = await RYTM.api.setAbLoop({ clear: true });
        if (snap) applySnapshot(snap);
      } else if (state.abPendingA === null) {
        state.abPendingA = now;
        showToast("info", RYTM.i18n.t("toast_ab_set_a", { time: fmtTime(now) }));
      } else {
        const a = Math.min(state.abPendingA, now);
        const b = Math.max(state.abPendingA + 1000, now);
        state.abPendingA = null;
        const snap = await RYTM.api.setAbLoop({ a_ms: a, b_ms: b });
        if (snap) applySnapshot(snap);
      }
    } catch (err) {
      state.abPendingA = prevPending;
      showToast("error", err?.message || String(err));
    }
    syncDockUI();
    renderDockSponsorMarkers();
    if (state.repeatPopoverOpen) renderRepeatModePopover();
    if (state.view === "stage") updateStageMeta();
  }

  function cancelPendingAbLoopAction() {
    if (state.abPendingA === null) return;
    state.abPendingA = null;
    syncDockUI();
    if (state.repeatPopoverOpen) renderRepeatModePopover();
    if (state.view === "stage") updateStageMeta();
  }

  function setRepeatPopoverOpen(open) {
    state.repeatPopoverOpen = Boolean(open);
    const pop = document.getElementById("repeatModePopover");
    const btn = document.getElementById("dockRepeatBtn");
    if (state.repeatPopoverOpen) renderRepeatModePopover();
    if (pop) pop.classList.toggle("open", state.repeatPopoverOpen);
    if (btn) btn.setAttribute("aria-expanded", String(state.repeatPopoverOpen));
  }

  function toggleRepeatPopover() {
    setRepeatPopoverOpen(!state.repeatPopoverOpen);
  }

  function formatAbStatusLabel() {
    const ab = state.snapshot?.ab_loop;
    if (Array.isArray(ab) && ab.length === 2) {
      return `A ${fmtTime(ab[0])} – B ${fmtTime(ab[1])}`;
    }
    if (state.abPendingA !== null) {
      return `A ${fmtTime(state.abPendingA)} …`;
    }
    return RYTM.i18n.t("sleep_off");
  }

  function renderRepeatModePopover() {
    const pop = document.getElementById("repeatModePopover");
    if (!pop) return;
    const t = RYTM.i18n.t;
    const curRep = state.snapshot?.queue?.repeat || "off";
    const choices = [
      { id: "off", label: t("repeat_off"), badge: t("repeat_short_off") },
      { id: "all", label: t("repeat_all"), badge: t("repeat_short_all") },
      { id: "one", label: t("repeat_one"), badge: t("repeat_short_one") }
    ];
    const abActive = Boolean(state.snapshot?.ab_loop);
    const abPending = state.abPendingA !== null && !abActive;
    const abBtnLabel = abActive ? t("yt_ab_clear") : (abPending ? t("yt_ab_set_b") : t("yt_ab_set_a"));

    pop.innerHTML = `
      <div class="sleep-timer-head">
        <span>${escapeHtml(t("repeat_menu_title"))}</span>
      </div>
      <div class="repeat-mode-list">
        ${choices.map((c) => `
          <button class="repeat-mode-opt ${curRep === c.id ? "active" : ""}" data-repeat-choice="${c.id}" type="button">
            <span>${escapeHtml(c.label)}</span>
            <span class="mono" style="font-size:10.5px;opacity:0.8">${escapeHtml(c.badge)}</span>
          </button>
        `).join("")}
      </div>
      <div class="repeat-ab-section">
        <div class="sleep-timer-head">
          <span>${escapeHtml(t("ab_section_title"))}</span>
          <span class="sleep-timer-status">${escapeHtml(formatAbStatusLabel())}</span>
        </div>
        <div class="chip-row">
          <button class="btn btn-sm ${abActive || abPending ? "btn-accent" : ""}" id="repeatAbToggleBtn" type="button">${escapeHtml(abBtnLabel)}</button>
          ${abPending ? `<button class="btn btn-sm" id="repeatAbCancelBtn" type="button">${escapeHtml(t("ab_cancel"))}</button>` : ""}
        </div>
      </div>
    `;

    pop.querySelectorAll("[data-repeat-choice]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const chosen = btn.dataset.repeatChoice;
        await setRepeatMode(chosen, { notifyToast: true });
        setRepeatPopoverOpen(false);
      });
    });
    pop.querySelector("#repeatAbToggleBtn")?.addEventListener("click", () => toggleAbLoopAction());
    pop.querySelector("#repeatAbCancelBtn")?.addEventListener("click", () => cancelPendingAbLoopAction());
  }

  function maybePrefetchNext(pos, dur) {
    if (!dur || dur <= 0 || !pos || pos <= 0) return;
    if (pos / dur < 0.75 && (dur - pos) > 15000) return;
    if (typeof RYTM.api?.prefetchMedia !== "function") return;

    if (state.axis === "youtube") {
      const curVid = RYTM.youtubeAxis?.currentVideo?.id || null;
      if (curVid !== state.lastVideoIdForPrefetch) {
        state.lastVideoIdForPrefetch = curVid;
        state.nextPrefetchedKey = null;
      }
      const nextVid = RYTM.youtubeAxis?.nextVideoHint?.();
      if (nextVid?.id && nextVid.id !== curVid) {
        const key = `v:${nextVid.id}`;
        if (state.nextPrefetchedKey !== key && !prefetchState.completedKeys.has(key)) {
          state.nextPrefetchedKey = key;
          prefetchState.completedKeys.add(key);
          RYTM.api.prefetchMedia(nextVid.id, true).catch(() => {});
        }
      }
      return;
    }

    if (state.axis === "music") {
      const snap = state.snapshot;
      const q = snap?.queue;
      const items = q?.items || [];
      const idx = typeof q?.current_index === "number" ? q.current_index : -1;
      let nextTrack = null;
      if (snap?.next_track_id === undefined && !q?.shuffle && items.length > 1 && idx >= 0 && q?.repeat !== "one") {
        if (idx + 1 < items.length) nextTrack = items[idx + 1];
        else if (q?.repeat === "all") nextTrack = items[0];
      }
      const nextId = snap?.next_track_id ?? nextTrack?.id;
      if (nextId && nextId !== snap?.current_track?.id) {
        const key = `m:${nextId}`;
        if (state.nextPrefetchedKey !== key && !prefetchState.completedKeys.has(key)) {
          state.nextPrefetchedKey = key;
          prefetchState.completedKeys.add(key);
          RYTM.api.prefetchMedia(nextId, false).catch(() => {
            prefetchState.completedKeys.delete(key);
          });
        }
      }
    }
  }

  function renderMusicProgress(prefix, pos, dur, ratio) {
    const current = document.getElementById(`${prefix}CurTime`);
    const duration = document.getElementById(`${prefix}DurTime`);
    const fill = document.getElementById(`${prefix}ScrubFill`);
    const waveform = document.getElementById(`${prefix}Waveform`);
    if (current) current.textContent = fmtTime(pos);
    if (duration) duration.textContent = fmtTime(dur);
    if (fill) fill.style.width = `${ratio * 100}%`;
    if (waveform) {
      waveform.setAttribute("aria-valuemax", String(Math.max(0, Math.round(dur / 1000))));
      waveform.setAttribute("aria-valuenow", String(Math.max(0, Math.round(pos / 1000))));
      waveform.setAttribute("aria-valuetext", `${fmtTime(pos)} / ${fmtTime(dur)}`);
    }
    if (prefix === "dock") {
      drawDockWaveformCanvas(ratio);
    }
  }

  function updateProgressTick() {
    if (state.sleepTimer.active) {
      updateSleepTimerUi();
      const now = Date.now();
      if (now - state.lastSleepPollAt > 5000) {
        state.lastSleepPollAt = now;
        refreshSleepTimer();
      }
    }

    if (!state.snapshot) return;
    if (state.axis === "music") syncBrowserPosition();
    const pos = state.axis === "youtube"
      ? RYTM.youtubeAxis.getCurrentPositionMs()
      : getInterpolatedPosMs();
    const dur = state.axis === "youtube"
      ? (RYTM.youtubeAxis.getDurationMs?.() || state.snapshot.duration_ms || 0)
      : getMusicDurationMs();
    const ratio = dur > 0 ? Math.max(0, Math.min(1, pos / dur)) : 0;

    if (state.axis === "music") {
      if (waveformScrubOverrideRatio === null) {
        renderMusicProgress("dock", pos, dur, ratio);
      }
      if (state.queueOpen) syncQueueClock(pos, dur);
      if (state.view === "stage") {
        syncStageMv(pos);
        RYTM.lyrics.updateTime(pos);
        document.getElementById("lyricsScrollerEl")?.classList.toggle(
          "lyrics-focus-on", RYTM.lyrics.focusMode && RYTM.lyrics.activeIndex >= 0
        );
      }
    }

    maybePrefetchNext(pos, dur);

    if (RYTM.miniPlayer.enabled) {
      RYTM.miniPlayer.durationMs = dur;
      RYTM.miniPlayer.progress = ratio;
      const mt = document.getElementById("miniTime");
      if (mt) mt.textContent = fmtTime(pos);
      RYTM.miniPlayer.drawWave();
    }
  }

  // =========================================================================
  // Slide-Over Queue Drawer with Drag-and-Drop Reorder
  // =========================================================================
  function getQueueFingerprint(q) {
    const items = Array.isArray(q?.items) ? q.items : [];
    const ids = items.map((tr) => tr?.id || "").join(",");
    return `${q?.revision ?? ""}|${ids}|${q?.current_index ?? ""}|${q?.repeat || "off"}|${Boolean(q?.shuffle)}|${Boolean(q?.autoplay_radio)}|${items.length}`;
  }

  // The shuffled order lives on the server. Its next-track hint counts only for the queue it arrived with:
  // a queue-only response (add, reorder, remove, shuffle toggle) reshuffles and leaves the hint behind.
  let orderHint = { snapshot: null, key: "" };

  // What plays when the current track ends, said only as far as this page can know it.
  // next.kind: "track" (a named row), "repeat", "shuffle" (on, order not known here), "radio", "end", "idle".
  function queueOutlook() {
    const snap = state.snapshot;
    const q = snap?.queue || {};
    const items = Array.isArray(q.items) ? q.items : [];
    const current = Number.isInteger(q.current_index) && items[q.current_index] ? q.current_index : -1;
    const outlook = { items, current, shuffle: Boolean(q.shuffle), repeat: q.repeat || "off", next: { kind: "idle" } };
    const key = getQueueFingerprint(q);
    if (orderHint.snapshot !== snap) orderHint = { snapshot: snap, key };
    if (state.axis !== "music" || !snap?.current_track || current < 0) return outlook;

    const row = (index) => (index === current ? { kind: "repeat" } : { kind: "track", index, track: items[index] });
    const ending = { kind: q.autoplay_radio && snap.current_track.source !== "local" ? "radio" : "end" };
    if (outlook.repeat === "one") {
      outlook.next = { kind: "repeat" };
    } else if (!outlook.shuffle || items.length === 1) {
      outlook.next = current + 1 < items.length ? row(current + 1) : (outlook.repeat === "all" ? row(0) : ending);
    } else if (orderHint.key !== key) {
      outlook.next = { kind: "shuffle" };
    } else if (snap.next_track_id == null) {
      // A server that reports neighbours and names no next track has reached the end of its shuffled order.
      outlook.next = snap.prev_track_id != null ? ending : { kind: "shuffle" };
    } else {
      const hinted = snap.next_queue_index;
      const matches = items.flatMap((track, index) => (track.id === snap.next_track_id ? [index] : []));
      const index = matches.includes(hinted) ? hinted : (matches.length === 1 ? matches[0] : -1);
      outlook.next = index >= 0 && index !== current ? row(index) : { kind: "shuffle" };
    }
    return outlook;
  }

  function queueNextText(next) {
    const t = RYTM.i18n.t;
    if (next.kind === "track") return trackLabel(next.track);
    return { repeat: t("queue_next_repeat"), shuffle: t("queue_next_shuffle"), radio: t("queue_next_radio"), end: t("queue_next_end") }[next.kind] || "";
  }

  async function toggleShuffle() {
    const q = state.snapshot?.queue || { items: [], shuffle: false };
    try {
      const next = await RYTM.api.updateQueue({ tracks: [], shuffle: !q.shuffle });
      if (next && state.snapshot) {
        state.snapshot.queue = next;
        syncDockUI();
        syncQueueUI();
      }
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_playback"));
    }
  }

  function syncDockTransport(outlook) {
    const shuffle = document.getElementById("dockShuffleBtn");
    if (shuffle) {
      shuffle.classList.toggle("active", outlook.shuffle);
      shuffle.setAttribute("aria-pressed", String(outlook.shuffle));
    }
    const nothingToSkip = !outlook.items.length && !state.snapshot?.current_track;
    for (const id of ["dockPrevBtn", "dockNextBtn"]) {
      const button = document.getElementById(id);
      if (!button) continue;
      if (nothingToSkip && document.activeElement === button) document.getElementById("dockPlayBtn")?.focus();
      button.disabled = nothingToSkip;
    }
    const next = document.getElementById("dockNextBtn");
    if (next) {
      const label = outlook.next.kind === "track"
        ? RYTM.i18n.t("dock_next_named", { title: outlook.next.track.title })
        : RYTM.i18n.t("dock_next");
      next.title = label;
      next.setAttribute("aria-label", label);
    }
  }

  // A countdown is honest only while the list order is the play order and it ends; otherwise the total stands in.
  let queueClock = { count: 0, counting: false, aheadMs: 0, exact: true };

  function measureQueue(outlook) {
    const counting = outlook.next.kind !== "idle" && !outlook.shuffle && outlook.repeat === "off";
    let aheadMs = 0;
    let exact = true;
    for (const track of counting ? outlook.items.slice(outlook.current + 1) : outlook.items) {
      const duration = Number(withKnownDuration(track).duration_ms) || 0;
      if (duration > 0) aheadMs += duration;
      else exact = false;
    }
    queueClock = { count: outlook.items.length, counting, aheadMs, exact };
  }

  function syncQueueClock(positionMs = getInterpolatedPosMs(), durationMs = getMusicDurationMs()) {
    const { count, counting, aheadMs, exact } = queueClock;
    const leftMs = Math.max(0, durationMs - positionMs);
    const totalMs = aheadMs + (counting ? leftMs : 0);
    const time = `${fmtTime(totalMs)}${exact && (!counting || durationMs > 0) ? "" : "+"}`;
    const summary = totalMs > 0
      ? `${trackCount(count)} · ${RYTM.i18n.t(counting ? "queue_time_left" : "queue_time_total", { time })}`
      : trackCount(count);
    const write = (id, text) => {
      const el = document.getElementById(id);
      if (el && el.textContent !== text) el.textContent = text;
    };
    write("queueSubtitle", summary);
    write("queueNowRemain", durationMs > 0 ? `-${fmtTime(leftMs)}` : "");
  }

  function queueNowCard() {
    const card = document.getElementById("queueNow");
    if (card) return card;
    const bar = document.getElementById("queueDrawer")?.querySelector?.(".section-bar");
    if (!bar) return null;
    bar.insertAdjacentHTML("afterend", `
      <div class="queue-now" id="queueNow" hidden>
        <button class="queue-now-btn" id="queueNowBtn" type="button">
          <img class="queue-now-art" id="queueNowArt" alt="">
          <span class="queue-now-body">
            <span class="queue-now-head"><span class="queue-now-label" id="queueNowLabel"></span><span class="queue-now-remain mono" id="queueNowRemain"></span></span>
            <span class="queue-now-title truncate" id="queueNowTitle"></span>
            <span class="queue-now-artist truncate" id="queueNowArtist"></span>
          </span>
        </button>
        <div class="queue-next"><span class="queue-next-label" id="queueNextLabel"></span><span class="queue-next-text truncate" id="queueNextText"></span></div>
      </div>`);
    document.getElementById("queueNowBtn").addEventListener("click", () => revealCurrentQueueRow({ focus: true }));
    return document.getElementById("queueNow");
  }

  function syncQueueNow(outlook) {
    const card = queueNowCard();
    if (!card) return;
    const track = outlook.items[outlook.current];
    card.hidden = outlook.next.kind === "idle";
    if (card.hidden) return;
    const t = RYTM.i18n.t;
    const jump = `${t("queue_jump_current")}: ${trackLabel(track)}`;
    const button = document.getElementById("queueNowBtn");
    button.title = t("queue_jump_current");
    button.setAttribute("aria-label", jump);
    document.getElementById("queueNowArt").src = mediaCover(track);
    document.getElementById("queueNowLabel").textContent = t("queue_now");
    document.getElementById("queueNowTitle").textContent = track.title;
    document.getElementById("queueNowArtist").textContent = track.artist || "";
    document.getElementById("queueNextLabel").textContent = t("queue_next");
    const next = document.getElementById("queueNextText");
    next.textContent = queueNextText(outlook.next);
    next.dataset.kind = outlook.next.kind;
  }

  function revealCurrentQueueRow({ focus = false } = {}) {
    const row = document.getElementById("queueList")?.querySelector?.(".queue-item.current");
    if (!row) return;
    const search = document.getElementById("queueSearchInput");
    if (search?.value && row.classList.contains("hidden")) {
      search.value = "";
      filterQueueRows();
    }
    row.scrollIntoView({ block: "center", inline: "nearest", container: "nearest" });
    if (focus) row.querySelector("[data-qplay]")?.focus({ preventScroll: true });
  }

  function filterQueueRows() {
    const list = document.getElementById("queueList");
    const empty = document.getElementById("queueSearchEmpty");
    if (!list || !empty) return;
    const query = (document.getElementById("queueSearchInput")?.value ?? "").trim().toLowerCase();
    const rows = list.querySelectorAll("[data-qidx]");
    let matched = false;
    for (const row of rows) {
      const visible = !query || row.dataset.queueSearch.toLowerCase().includes(query);
      row.classList.toggle("hidden", !visible);
      matched ||= visible;
    }
    empty.hidden = !query || matched || !rows.length;
  }

  function syncQueueUI({ force = false } = {}) {
    const q = state.snapshot?.queue || { items: [], current_index: null, autoplay_radio: true };
    renderStageQueuePanel();
    const outlook = queueOutlook();
    const list = document.getElementById("queueList");
    const radioSwitch = document.getElementById("smartRadioToggle");
    if (radioSwitch) {
      radioSwitch.classList.toggle("on", Boolean(q.autoplay_radio));
      radioSwitch.setAttribute("aria-checked", String(Boolean(q.autoplay_radio)));
    }
    measureQueue(outlook);
    syncQueueClock();
    syncQueueNow(outlook);
    syncDockTransport(outlook);
    const clear = document.getElementById("queueClearBtn");
    if (clear) {
      clear.disabled = !q.items.length;
      if (clear.disabled && document.activeElement === clear) document.getElementById("queueCloseBtn")?.focus();
    }
    if (!list) return;

    if (state.queueDragging && !force) {
      state.pendingQueueSync = true;
      return;
    }

    const fp = getQueueFingerprint(q);
    const active = outlook.next.kind !== "idle";
    const nextIndex = outlook.next.kind === "track" ? outlook.next.index : -1;
    const renderKey = `${fp}|${outlook.next.kind}|${nextIndex}`;
    if (!force && renderKey === state.lastQueueFingerprint) {
      return;
    }
    state.lastQueueFingerprint = renderKey;
    state.pendingQueueSync = false;

    const focused = list.contains(document.activeElement) ? document.activeElement : null;
    const heldRow = focused?.closest?.("[data-qidx]");
    list.setAttribute("role", q.items.length ? "list" : "none");
    if (!q.items.length) {
      list.innerHTML = `<div class="section-sub" style="padding:18px 8px">${RYTM.i18n.t("empty_queue")}</div>`;
      filterQueueRows();
      if (focused) document.getElementById("queueCloseBtn")?.focus();
      return;
    }

    let dragFromIdx = null;
    let moving = false;
    const move = async (from, to, focusSelector) => {
      if (moving || from === to || to < 0 || to >= q.items.length) return;
      if (getQueueFingerprint(state.snapshot?.queue) !== fp) {
        syncQueueUI();
        return;
      }
      moving = true;
      try {
        const nextQueue = await RYTM.api.reorderQueue(from, to, q.revision);
        if (acceptQueueEdit(nextQueue)) {
          if (focusSelector) {
            const row = list.querySelector(`[data-qidx="${to}"]`);
            (row?.querySelector(`${focusSelector}:not(:disabled)`) || row?.querySelector(".queue-drag-handle"))?.focus();
          }
        }
      } catch (err) {
        reportQueueEditError(err);
      } finally {
        moving = false;
      }
    };
    const iconChevUp = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="18 15 12 9 6 15"/></svg>';
    const iconChevDown = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>';
    const iconRemove = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>';
    const moveUpLabel = tx("queue_move_up", "Move up", "上へ移動");
    const moveDownLabel = tx("queue_move_down", "Move down", "下へ移動");
    // Rows before the current one are behind the listener only while the list order is the play order and it ends.
    const playedBefore = active && !outlook.shuffle && outlook.repeat === "off" ? outlook.current : 0;
    const reorderHint = escapeAttr(RYTM.i18n.t("queue_reorder_hint"));
    const nextTag = RYTM.i18n.t("queue_tag_next");
    list.innerHTML = q.items.map((tr, i) => {
      const isCurrent = i === q.current_index;
      const isNext = i === nextIndex;
      const tag = active && isCurrent ? RYTM.i18n.t("queue_tag_now") : (isNext ? nextTag : "");
      const label = isNext ? `${nextTag}: ${trackLabel(tr)}` : trackLabel(tr);
      return `
      <div class="queue-item ${isCurrent ? "current" : ""} ${isNext ? "is-next" : ""} ${i < playedBefore ? "is-played" : ""}" role="listitem" draggable="true" data-qidx="${i}" data-qtrack="${escapeAttr(tr.id)}" data-queue-search="${escapeAttr(`${tr.title ?? ""} ${tr.artist ?? ""}`)}">
        <button class="tb-icon-btn queue-drag-handle" data-qact="handle" type="button" draggable="true" title="${reorderHint}" aria-label="${escapeAttr(tx("queue_move_track", "Reorder {title}", "{title}を並べ替え", { title: tr.title }))}" style="width:auto" aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown">${RYTM.rowIcons.grip}</button>
        <img class="queue-thumb" src="${escapeAttr(mediaCover(tr))}" alt="" draggable="false">
        <div style="min-width:0;position:relative">
          <button class="track-row-trigger truncate" data-qplay="${i}" data-qact="play" type="button" aria-label="${escapeAttr(label)}" ${isCurrent ? 'aria-current="true"' : ""} style="font-size:12.5px;font-weight:600">${escapeHtml(tr.title)}</button>
          <div class="queue-item-sub truncate" style="font-size:11px;color:var(--text-secondary)">${tag ? `<span class="queue-tag">${escapeHtml(tag)}</span> ` : ""}${escapeHtml(tr.artist)}</div>
        </div>
        <div class="queue-item-actions" style="display:flex">
          <button class="tb-icon-btn queue-move-up" data-qact="up" type="button" title="${escapeAttr(moveUpLabel)}" aria-label="${escapeAttr(moveUpLabel)}" ${i === 0 ? "disabled" : ""}>${iconChevUp}</button>
          <button class="tb-icon-btn queue-move-down" data-qact="down" type="button" title="${escapeAttr(moveDownLabel)}" aria-label="${escapeAttr(moveDownLabel)}" ${i === q.items.length - 1 ? "disabled" : ""}>${iconChevDown}</button>
          <button class="tb-icon-btn danger queue-remove" data-qdel="${i}" data-qact="remove" type="button" title="${escapeAttr(RYTM.i18n.t("queue_remove"))}" aria-label="${escapeAttr(RYTM.i18n.t("queue_remove"))}">${iconRemove}</button>
        </div>
      </div>`;
    }).join("");

    filterQueueRows();
    const control = (row, act) => row?.querySelector(`[data-qact="${act}"]:not(:disabled)`) || row?.querySelector('[data-qact="play"]');
    if (heldRow) {
      // A redraw keeps a keyboard user on the same track and control without scrolling the list under them.
      const rows = Array.from(list.querySelectorAll("[data-qidx]"));
      const { qidx, qtrack } = heldRow.dataset;
      const row = rows.find((el) => el.dataset.qidx === qidx && el.dataset.qtrack === qtrack)
        || rows.find((el) => el.dataset.qtrack === qtrack)
        || rows[Math.min(Number(qidx), rows.length - 1)];
      control(row, focused.dataset.qact)?.focus({ preventScroll: true });
    }
    list.querySelectorAll(".queue-item").forEach((row) => {
      const idx = Number(row.dataset.qidx);
      row.addEventListener("dragstart", (e) => {
        if (moving) {
          e.preventDefault();
          return;
        }
        state.queueDragging = true;
        dragFromIdx = idx;
        row.classList.add("dragging");
        if (e.dataTransfer) {
          e.dataTransfer.effectAllowed = "move";
          e.dataTransfer.setData("application/x-rytm-queue-index", String(idx));
          e.dataTransfer.setData("text/plain", String(idx));
        }
      });
      row.addEventListener("dragend", () => {
        state.queueDragging = false;
        dragFromIdx = null;
        list.querySelectorAll(".queue-item.drag-over, .queue-item.dragging").forEach((el) => {
          el.classList.remove("drag-over", "dragging");
        });
        if (state.pendingQueueSync) syncQueueUI();
      });
      row.addEventListener("dragover", (e) => {
        e.preventDefault();
        if (!state.queueDragging) return;
        if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
        row.classList.add("drag-over");
      });
      row.addEventListener("dragleave", (e) => {
        if (!row.contains(e.relatedTarget)) row.classList.remove("drag-over");
      });
      row.addEventListener("drop", (e) => {
        e.preventDefault();
        row.classList.remove("drag-over");
        const data = e.dataTransfer?.getData("application/x-rytm-queue-index");
        const from = dragFromIdx ?? (data ? Number(data) : null);
        dragFromIdx = null;
        state.queueDragging = false;
        if (Number.isInteger(from) && from >= 0 && from < q.items.length) move(from, idx);
      });
      row.addEventListener("keydown", (e) => {
        if (e.isComposing || e.keyCode === 229 || e.ctrlKey || e.metaKey || !["ArrowUp", "ArrowDown"].includes(e.key)) return;
        const step = e.key === "ArrowUp" ? -1 : 1;
        if (!e.altKey && e.shiftKey) return;
        e.preventDefault();
        e.stopPropagation();
        if (e.altKey) {
          move(idx, idx + step, ".queue-drag-handle");
          return;
        }
        let target = row;
        do {
          target = step < 0 ? target.previousElementSibling : target.nextElementSibling;
        } while (target?.classList.contains("hidden"));
        control(target, e.target.closest("[data-qact]")?.dataset.qact || "play")?.focus();
      });
      row.querySelector(".queue-move-up")?.addEventListener("click", () => move(idx, idx - 1, ".queue-move-up"));
      row.querySelector(".queue-move-down")?.addEventListener("click", () => move(idx, idx + 1, ".queue-move-down"));
      row.addEventListener("click", (e) => {
        if (e.target.closest("button:not([data-qplay])")) return;
        const tr = q.items[idx];
        if (tr) playTrack(tr, { queueIndex: idx, revision: q.revision });
      });
    });

    list.querySelectorAll("[data-qdel]").forEach((btn) => {
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        if (e.detail > 1 || btn.disabled) return;
        const index = Number(btn.dataset.qdel);
        const keepFocus = document.activeElement === btn;
        btn.disabled = true;
        try {
          const nextQueue = await removeQueueSong(q, index);
          if (nextQueue && state.snapshot) {
            syncQueueUI({ force: true });
            // The pressed button left with its row: the row that took its place keeps a keyboard user going.
            if (keepFocus) {
              list.querySelector(`[data-qidx="${Math.min(index, nextQueue.items.length - 1)}"] [data-qact="remove"]`)?.focus({ preventScroll: true });
            }
          }
        } catch (err) {
          reportQueueEditError(err);
        } finally {
          btn.disabled = false;
        }
      });
    });
  }

  // =========================================================================
  // Hidden Recommendations
  // The server leaves hidden tracks out of Home and Discover. This page keeps the same list and filters
  // again when it draws, so late responses, offline caches and other clients cannot bring a track back.
  // =========================================================================
  const HIDDEN_CACHE_KEY = "rytm_hidden_tracks_v1";
  const hiddenRecs = {
    tracks: new Map(), // id -> { id, title, artist }, newest first like GET /api/music/hidden
    changedDuringLoad: new Set(),
    writes: new Map(), // id -> saves still unanswered; one track's saves go out one at a time
    pendingNotices: new Map(),
    loadSeq: 0,
    loading: false,
    loadError: false,
    lastClickAt: -Infinity,
    undoToast: null
  };

  function toHiddenTrack(track) {
    return { id: String(track.id), title: String(track.title ?? ""), artist: String(track.artist ?? "") };
  }

  function isRecommendationHidden(id) {
    return hiddenRecs.tracks.has(id);
  }

  function visibleRecommendations(tracks) {
    return (tracks || []).filter((tr) => tr && !isRecommendationHidden(tr.id));
  }

  function restoreHiddenCache() {
    try {
      const list = JSON.parse(localStorage.getItem(HIDDEN_CACHE_KEY) || "[]");
      hiddenRecs.tracks = new Map(list.filter((tr) => tr?.id).map((tr) => [String(tr.id), toHiddenTrack(tr)]));
    } catch (_) {}
  }

  function saveHiddenCache() {
    try {
      localStorage.setItem(HIDDEN_CACHE_KEY, JSON.stringify([...hiddenRecs.tracks.values()]));
    } catch (_) {}
  }

  function noteHiddenChange(id) {
    if (hiddenRecs.loading) hiddenRecs.changedDuringLoad.add(id);
  }

  function applyHidden(track, hidden) {
    const entry = toHiddenTrack(track);
    noteHiddenChange(entry.id);
    if (hidden === isRecommendationHidden(entry.id)) return false;
    if (hidden) hiddenRecs.tracks = new Map([[entry.id, entry], ...hiddenRecs.tracks]);
    else hiddenRecs.tracks.delete(entry.id);
    saveHiddenCache();
    return true;
  }

  function refreshRecommendationViews() {
    if (state.view === "home" && state.homeData) renderHomeView();
    RYTM.discoverView?.refreshHidden?.();
    renderHiddenSettings();
  }

  // A track coming back may be missing from data the server had already filtered, or from a request in flight.
  function reloadRecommendationsFor(ids) {
    const home = state.homeData;
    const shown = new Set([...(home?.quick_picks || []), ...(home?.sections || []).flatMap((s) => s.items || [])].map((tr) => tr.id));
    if (state.homeLoading || (home && ids.some((id) => !shown.has(id)))) loadHomeData();
    RYTM.discoverView?.restoreTracks?.(ids);
  }

  function setRecommendationHidden(track, hidden) {
    const entry = toHiddenTrack(track);
    const previous = isRecommendationHidden(entry.id);
    applyHidden(entry, hidden);
    refreshRecommendationViews();
    return saveHidden(entry, hidden, previous);
  }

  function consumeHiddenNotice(id) {
    const count = hiddenRecs.pendingNotices.get(id);
    if (!count) return false;
    if (count === 1) hiddenRecs.pendingNotices.delete(id);
    else hiddenRecs.pendingNotices.set(id, count - 1);
    return true;
  }

  function saveHidden(track, hidden, previous) {
    let write = hiddenRecs.writes.get(track.id);
    if (!write) {
      write = { tail: Promise.resolve(), latest: 0, confirmed: previous, remote: null };
      hiddenRecs.writes.set(track.id, write);
    }
    const op = ++write.latest;
    write.tail = write.tail.then(async () => {
      const expectNotice = !RYTM.api.previewMode && hidden !== write.confirmed;
      if (expectNotice) {
        const pending = hiddenRecs.pendingNotices.get(track.id) || 0;
        hiddenRecs.pendingNotices.set(track.id, pending + 1);
      }
      let saved = false;
      try {
        const res = await RYTM.api.request("PUT", "/api/music/hidden", { track, hidden });
        saved = RYTM.api.previewMode || res?.ok === true;
      } catch (err) {
        console.warn("Hidden track could not be saved", err);
      }
      if (saved) write.confirmed = hidden;
      else if (expectNotice) consumeHiddenNotice(track.id);
      if (op !== write.latest) return;
      hiddenRecs.writes.delete(track.id);
      noteHiddenChange(track.id);
      if (!saved && hidden !== write.confirmed) revertHidden(track, hidden, write.confirmed);
      if (saved && !hidden) reloadRecommendationsFor([track.id]);
      if ((!saved && hidden === write.confirmed)
          || (write.remote !== null && write.remote !== isRecommendationHidden(track.id))) loadHiddenTracks();
    });
    return write.tail;
  }

  function revertHidden(track, attempted, confirmed) {
    if (hiddenRecs.undoToast?.id === track.id) hiddenRecs.undoToast.dismiss();
    if (applyHidden(track, confirmed)) refreshRecommendationViews();
    showToast("error", RYTM.i18n.t("rec_save_failed", { title: track.title }), {
      label: RYTM.i18n.t("common_retry"),
      run: () => setRecommendationHidden(track, attempted)
    });
  }

  function handleRecommendationChanged(payload) {
    const track = payload?.track;
    if (!track?.id || typeof payload.hidden !== "boolean") return;
    const id = String(track.id);
    const pending = consumeHiddenNotice(id);
    const write = hiddenRecs.writes.get(id);
    if (write) {
      // Our own save is still out; compare once the server has answered it.
      write.remote = payload.hidden;
      return;
    }
    if (pending && payload.hidden !== isRecommendationHidden(id)) {
      // A delayed echo and a new change from another client look identical here.
      loadHiddenTracks();
      return;
    }
    if (!applyHidden(track, payload.hidden)) return;
    refreshRecommendationViews();
    if (!payload.hidden) reloadRecommendationsFor([String(track.id)]);
  }

  async function loadHiddenTracks() {
    if (RYTM.api.previewMode) return;
    const seq = ++hiddenRecs.loadSeq;
    hiddenRecs.changedDuringLoad.clear();
    hiddenRecs.loading = true;
    const clearError = hiddenRecs.loadError;
    hiddenRecs.loadError = false;
    if (clearError || !hiddenRecs.tracks.size) renderHiddenSettings();
    let list = null;
    try {
      list = await RYTM.api.request("GET", "/api/music/hidden");
    } catch (err) {
      console.warn("Hidden tracks could not load", err);
    }
    if (seq !== hiddenRecs.loadSeq) return;
    hiddenRecs.loading = false;
    hiddenRecs.loadError = !Array.isArray(list);
    if (Array.isArray(list)) mergeHiddenList(list);
    hiddenRecs.changedDuringLoad.clear();
    if (hiddenRecs.loadError || !hiddenRecs.tracks.size) renderHiddenSettings();
  }

  // The server's list wins, except for tracks changed here after the request left: its answer is older.
  function mergeHiddenList(list) {
    const isNewer = (id) => hiddenRecs.writes.has(id) || hiddenRecs.changedDuringLoad.has(id);
    const previous = hiddenRecs.tracks;
    const next = new Map([...previous].filter(([id]) => isNewer(id)));
    for (const item of list) {
      if (item?.id && !isNewer(String(item.id))) next.set(String(item.id), toHiddenTrack(item));
    }
    const entries = [...previous.values()];
    const updated = [...next.values()];
    if (entries.length === updated.length && entries.every((track, i) =>
      track.id === updated[i].id && track.title === updated[i].title && track.artist === updated[i].artist
    )) return;
    hiddenRecs.tracks = next;
    saveHiddenCache();
    const returned = [...previous.keys()].filter((id) => !next.has(id));
    if (returned.length || updated.some((track) => !previous.has(track.id))) refreshRecommendationViews();
    else renderHiddenSettings();
    if (returned.length) reloadRecommendationsFor(returned);
  }

  // A double click would act again on whichever row slides under the pointer.
  function isRepeatedRecommendationClick() {
    const now = performance.now();
    if (now - hiddenRecs.lastClickAt < 400) return true;
    hiddenRecs.lastClickAt = now;
    return false;
  }

  function hideRecommendationButton(track) {
    const label = escapeAttr(RYTM.i18n.t("rec_hide"));
    return `<button class="tb-icon-btn rec-hide-btn" data-rec-hide="${escapeAttr(track.id)}" type="button" title="${label}" aria-label="${label}">${RYTM.rowIcons.hide}</button>`;
  }

  function onHideRecommendationClick(event, track) {
    event.preventDefault();
    event.stopPropagation();
    if (event.isTrusted === false || !track?.id || isRepeatedRecommendationClick()) return;
    const byKeyboard = event.detail === 0;
    hiddenRecs.undoToast?.dismiss();
    setRecommendationHidden(track, true);
    const toast = showToast("info", RYTM.i18n.t("rec_hidden_toast", { title: track.title }), {
      label: RYTM.i18n.t("rec_undo"),
      run: () => {
        setRecommendationHidden(track, false);
        if (!byKeyboard) return;
        [...document.querySelectorAll("[data-rec-hide]")]
          .find((el) => el.dataset.recHide === String(track.id) && el.offsetParent !== null)?.focus();
      }
    });
    hiddenRecs.undoToast = toast && { id: String(track.id), dismiss: toast.dismiss };
    // The pressed button left with its row, so a keyboard user lands on Undo.
    if (byKeyboard) toast?.button.focus();
  }

  function renderHiddenSettings() {
    const mount = document.getElementById("settingsHiddenMount");
    if (!mount) return;
    const t = RYTM.i18n.t;
    const tracks = [...hiddenRecs.tracks.values()];
    const emptyText = hiddenRecs.loading ? t("cloud.loading") : t("rec_settings_empty");
    mount.innerHTML = `
      <div class="control-card-head">
        <span>${escapeHtml(t("rec_settings_title"))}</span>
        <span class="mono section-sub">${tracks.length}</span>
      </div>
      <div class="section-sub">${escapeHtml(t("rec_settings_hint"))}</div>
      ${hiddenRecs.loadError ? retryBanner(t("rec_settings_load_error"), "cfgHiddenRetryBtn") : ""}
      ${tracks.length ? `<ul class="rec-hidden-list">${tracks.map((tr) => `
        <li class="rec-hidden-item">
          <div class="rec-hidden-meta">
            <div class="truncate">${escapeHtml(tr.title || tr.id)}</div>
            <div class="truncate section-sub">${escapeHtml(tr.artist)}</div>
          </div>
          <button class="btn btn-sm" data-rec-show="${escapeAttr(tr.id)}" type="button" aria-label="${escapeAttr(t("rec_show_again_track", { title: tr.title || tr.id }))}">${escapeHtml(t("rec_show_again"))}</button>
        </li>`).join("")}</ul>` : (hiddenRecs.loadError ? "" : `<div class="section-sub">${escapeHtml(emptyText)}</div>`)}
    `;
    mount.querySelector("#cfgHiddenRetryBtn")?.addEventListener("click", () => loadHiddenTracks());
    mount.querySelectorAll("[data-rec-show]").forEach((btn, index) => {
      btn.addEventListener("click", (event) => {
        if (event.isTrusted === false) return;
        const track = hiddenRecs.tracks.get(btn.dataset.recShow);
        if (!track || isRepeatedRecommendationClick()) return;
        setRecommendationHidden(track, false);
        showToast("info", t("rec_restored_toast", { title: track.title }));
        const rest = mount.querySelectorAll("[data-rec-show]");
        (rest[index] || rest[index - 1])?.focus();
      });
    });
  }

  // =========================================================================
  // Music Views Rendering
  // =========================================================================
  const HOME_SWR_KEY = "rytm_home_swr_v1";
  const HOME_SWR_TTL_MS = 24 * 60 * 60 * 1000;

  function readCachedHomeData(locale) {
    try {
      const raw = localStorage.getItem(HOME_SWR_KEY);
      if (!raw) return null;
      const parsed = JSON.parse(raw);
      if (!parsed || !parsed.data || typeof parsed.ts !== "number") return null;
      if (Date.now() - parsed.ts > HOME_SWR_TTL_MS) return null;
      if (locale && parsed.locale && parsed.locale !== locale) return null;
      const d = parsed.data;
      if (!Array.isArray(d.quick_picks) && !Array.isArray(d.sections)) return null;
      return { ...d, quick_picks: Array.isArray(d.quick_picks) ? d.quick_picks : [] };
    } catch (_) {
      return null;
    }
  }

  function writeCachedHomeData(locale, data) {
    try {
      if (!data) return;
      const hasContent = (Array.isArray(data.quick_picks) && data.quick_picks.length > 0)
        || (Array.isArray(data.sections) && data.sections.length > 0);
      if (!hasContent) return;
      localStorage.setItem(
        HOME_SWR_KEY,
        JSON.stringify({ ts: Date.now(), locale: locale || "auto", data })
      );
    } catch (_) {}
  }

  async function loadHomeData({ render = true } = {}) {
    const seq = ++state.homeReqSeq;
    const locale = state.config?.locale || "auto";
    state.homeLoading = true;
    state.homeError = false;
    const renderIfActive = () => {
      if (render && state.view === "home" && state.axis === "music") renderHomeView();
    };
    if (state.config) renderIfActive();
    try {
      const data = await RYTM.api.getMusicHome();
      if (seq !== state.homeReqSeq) return;
      if (!data || !Array.isArray(data.quick_picks)) throw new Error("Invalid Music Home response");
      state.homeData = data;
      writeCachedHomeData(state.config?.locale || locale, data);
    } catch (err) {
      if (seq !== state.homeReqSeq) return;
      state.homeData ??= readCachedHomeData(state.config?.locale || locale);
      state.homeError = true;
      console.warn("Music Home could not refresh", err);
    } finally {
      if (seq === state.homeReqSeq) {
        state.homeLoading = false;
        renderIfActive();
      }
    }
  }

  async function loadPlaylistsData({ render = true } = {}) {
    const res = await RYTM.api.getPlaylists().catch(() => null);
    if (res && Array.isArray(res.playlists)) {
      state.playlists = res.playlists;
      if (render && state.view === "home" && state.axis === "music") renderHomeView();
    }
  }

  const loadHome = loadHomeData;

  function setHomeHeroMenuOpen(open) {
    state.homeHeroMenuOpen = Boolean(open);
    const menu = document.getElementById("homeHeroMenu");
    const btn = document.getElementById("homeHeroMoreBtn");
    if (menu) menu.classList.toggle("open", state.homeHeroMenuOpen);
    if (btn) btn.setAttribute("aria-expanded", String(state.homeHeroMenuOpen));
  }

  const coverColors = [
    ["#4b32b8", "#e59a50"], ["#25446d", "#27a69a"], ["#682653", "#f39871"],
    ["#244338", "#b3b663"], ["#413775", "#729fe4"], ["#7d333d", "#db9cb4"]
  ];
  const coverPlaceholders = [];
  function mediaCover(track) {
    if (track?.thumbnail_url) return track.thumbnail_url;
    let hash = 0;
    for (const c of track?.id || "") hash = (hash * 31 + c.charCodeAt(0)) >>> 0;
    const slot = hash % coverColors.length;
    return coverPlaceholders[slot] ??= RYTM.svgArt(...coverColors[slot], "♪");
  }

  function homeLeadTrack() {
    return state.snapshot?.current_track || visibleRecommendations(state.homeData?.quick_picks)[0] || null;
  }

  function activateHomeLead() {
    const lead = homeLeadTrack();
    if (!lead) return RYTM.commandPalette.open();
    if (state.snapshot?.current_track) return togglePlayPause();
    return playTrack(lead);
  }

  function heroPlayCtaLabel(lead) {
    const t = RYTM.i18n.t;
    if (!lead) return t("yt_search_btn");
    const isPlayingCur = Boolean(
      lead
      && state.snapshot?.current_track?.id === lead.id
      && isPlayingSnapshot(state.snapshot)
    );
    if (isPlayingCur) {
      return RYTM.i18n.getLocale() === "ja" ? "一時停止" : "Pause";
    }
    return t("play_now");
  }

  function quickRowHtml(tr) {
    const isNow = state.snapshot?.current_track?.id === tr.id;
    const liked = Boolean(tr.is_liked || isTrackLiked(tr.id));
    return `
      <div class="quick-row ${isNow ? "playing" : ""}" data-track-id="${escapeAttr(tr.id)}" style="position:relative;cursor:default">
        <img class="quick-row-thumb" src="${escapeAttr(mediaCover(tr))}" alt="">
        <div style="min-width:0">
          <button class="track-row-trigger truncate" type="button" aria-label="${escapeAttr(trackLabel(tr))}" style="font-size:13px;font-weight:600">${escapeHtml(tr.title)}</button>
          <div class="truncate" style="font-size:11.5px;color:var(--text-secondary)">${escapeHtml(tr.artist)}${tr.is_cached ? ` · ${escapeHtml(RYTM.i18n.t("track_cached"))}` : ""}</div>
        </div>
        <div class="quick-row-right">
          <button class="tb-icon-btn ${liked ? "active" : ""}" data-row-like="${escapeAttr(tr.id)}" type="button" title="${escapeAttr(tx("common_like", "Like", "高評価"))}" aria-label="${escapeAttr(tx("common_like", "Like", "高評価"))}" aria-pressed="${liked ? "true" : "false"}" style="position:relative;z-index:2;color:${liked ? "var(--danger)" : ""}">${RYTM.rowIcons.like}</button>
          ${hideRecommendationButton(tr)}
          ${trackMoreButton()}
          ${withKnownDuration(tr).duration_ms >= 1000 ? `<span class="mono" style="font-size:11px;color:var(--text-muted)">${trackDurationLabel(tr)}</span>` : ""}
        </div>
      </div>
    `;
  }

  function featuredPlaylistCardHtml(pl) {
    return `
      <div class="media-card" data-pl-open="${escapeAttr(pl.id)}">
        <div class="media-thumb-wrap">
          <img class="media-thumb" src="${escapeAttr(mediaCover(pl))}" alt="">
          <span class="thumb-play-fab" aria-hidden="true">▶</span>
        </div>
        <button class="media-card-trigger media-title truncate" type="button">${escapeHtml(pl.title)}</button>
        <div class="media-sub truncate" style="text-align:left">${escapeHtml(pl.subtitle || "")}</div>
      </div>
    `;
  }

  function renderHomeMyPlaylistsSection() {
    const t = RYTM.i18n.t;
    const localLists = Array.isArray(state.playlists) ? state.playlists : [];
    const cloudLists = state.auth?.signed_in && Array.isArray(state.cloudPlaylists)
      ? state.cloudPlaylists
      : [];
    const totalCount = localLists.length + cloudLists.length;

    const localCards = localLists.map((pl) => {
      const thumb = pl.cover_url || pl.tracks?.[0]?.thumbnail_url || RYTM.svgArt("#4b32b8", "#e59a50", "PL");
      const count = (pl.tracks || []).length;
      const subText = `${trackCount(count)}${pl.description ? ` · ${pl.description}` : ""}`;
      const playLabel = `${t("play_now")}: ${pl.name}`;
      return `
        <div class="playlist-home-card" data-home-pl-open="${escapeAttr(pl.id)}" data-home-pl-kind="local" style="cursor:default">
          <div class="media-thumb-wrap">
            <img class="media-thumb playlist-home-thumb" src="${escapeAttr(thumb)}" alt="">
            <button class="thumb-play-fab" data-home-pl-play="${escapeAttr(pl.id)}" data-home-pl-kind="local" type="button" title="${escapeAttr(playLabel)}" aria-label="${escapeAttr(playLabel)}" style="z-index:2">▶</button>
          </div>
          <button class="media-card-trigger playlist-home-title truncate" type="button">${escapeHtml(pl.name)}</button>
          <div class="playlist-home-sub truncate">${escapeHtml(subText)}</div>
        </div>
      `;
    });

    const cloudCards = cloudLists.map((pl) => {
      const thumb = pl.thumbnail_url || RYTM.svgArt("#23478f", "#7eb7eb", "YTM");
      const title = pl.title || pl.name || "Playlist";
      const subText = pl.subtitle || t("cloud.playlists");
      const playLabel = `${t("play_now")}: ${title}`;
      return `
        <div class="playlist-home-card" data-home-pl-open="${escapeAttr(pl.id)}" data-home-pl-kind="cloud" style="cursor:default">
          <div class="media-thumb-wrap">
            <img class="media-thumb playlist-home-thumb" src="${escapeAttr(thumb)}" alt="">
            <button class="thumb-play-fab" data-home-pl-play="${escapeAttr(pl.id)}" data-home-pl-kind="cloud" type="button" title="${escapeAttr(playLabel)}" aria-label="${escapeAttr(playLabel)}" style="z-index:2">▶</button>
          </div>
          <button class="media-card-trigger playlist-home-title truncate" type="button">${escapeHtml(title)}</button>
          <div class="playlist-home-sub truncate">${escapeHtml(subText)}</div>
        </div>
      `;
    });

    return `
      <section id="homeMyPlaylists">
        <div class="section-bar" style="margin-bottom:12px">
          <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
            <h2 class="section-title">${escapeHtml(t("my_playlists"))}</h2>
            <span class="section-sub">${totalCount}</span>
          </div>
          <div class="chip-row">
            <button class="btn btn-sm" id="homeManagePlaylistsBtn" type="button">${escapeHtml(t("manage_playlists"))}</button>
            <button class="btn btn-accent btn-sm" id="homeNewPlaylistBtn" type="button">+ ${escapeHtml(t("create_playlist"))}</button>
          </div>
        </div>
        ${state.homeNewPlaylistOpen ? `
          <form id="homeNewPlaylistForm" class="control-card" style="display:flex;flex-direction:row;align-items:center;gap:8px;margin-bottom:12px;padding:10px 12px">
            <label class="sr-only" for="homeNewPlaylistInput">${escapeHtml(t("playlist_name_placeholder"))}</label>
            <input class="text-input" id="homeNewPlaylistInput" type="text" aria-label="${escapeAttr(t("playlist_name_placeholder"))}" placeholder="${escapeAttr(t("playlist_name_placeholder"))}" style="flex:1;min-width:160px">
            <button class="btn btn-accent btn-sm" type="submit">${escapeHtml(t("create_playlist"))}</button>
            <button class="btn btn-sm" id="homeNewPlaylistCancelBtn" type="button">${escapeHtml(t("cancel_playlist_creation"))}</button>
          </form>
        ` : ""}
        ${totalCount > 0 ? `
          <div class="home-playlists-grid">
            ${localCards.join("")}
            ${cloudCards.join("")}
          </div>
        ` : `
          <div class="control-card">
            <span class="section-sub">${escapeHtml(t("create_new_playlist"))}</span>
          </div>
        `}
      </section>
    `;
  }

  async function openMusicPlaylist(pid, kind) {
    if (state.axis === "youtube") await switchAxis("music", { allowCornerMini: true });
    if (kind === "local") {
      state.selectedLocalPlaylistId = pid;
      navigateView("playlists");
      return;
    }
    const meta = state.cloudPlaylists.find((p) => p.id === pid);
    const full = await RYTM.api.getMusicPlaylist(pid).catch(() => null);
    state.activeCloudPlaylist = full ? {
      ...full,
      name: full.name || meta?.title || "Playlist",
      cover_url: full.cover_url || meta?.thumbnail_url || null
    } : null;
    navigateView("cloud-playlists");
  }

  function renderHomeView() {
    const el = document.getElementById("view-home");
    if (!el) return;
    const t = RYTM.i18n.t;
    const home = state.homeData || { quick_picks: [], sections: [], featured_playlists: [] };
    const quickPicks = visibleRecommendations(home.quick_picks);
    const sections = (home.sections || [])
      .map((sec) => ({ ...sec, items: visibleRecommendations(sec.items) }))
      .filter((sec) => sec.items.length);
    const quickAllHidden = Boolean(state.homeData) && !quickPicks.length && !state.homeLoading
      && hiddenRecs.tracks.size > 0 && (home.quick_picks.length > 0 || !state.homeError);
    const lead = homeLeadTrack();
    const mode = RYTM.visualizer.getMode();
    const ramMb = typeof state.snapshot?.ram_mb === "number" && state.snapshot.ram_mb > 0
      ? state.snapshot.ram_mb
      : (typeof state.health?.ram_mb === "number" && state.health.ram_mb > 0 ? state.health.ram_mb : null);
    const ramText = ramMb !== null ? `${ramMb.toFixed(1)} MB` : "—";
    const sp = state.signalPath || state.snapshot?.signal_path || null;
    const lm = state.loudness || state.snapshot?.loudness || null;
    const devLabel = state.snapshot?.output_device || state.config?.audio_output_device || "Default";
    const devText = state.snapshot?.wasapi_exclusive_active ? `${devLabel} · ${RYTM.i18n.t("audio_exclusive_active")}` : devLabel;

    el.innerHTML = `
      ${state.homeError ? retryBanner(tx("home_load_error", "Home could not be refreshed.", "ホームを更新できませんでした。"), "homeRetryBtn") : ""}
      <div class="hero-card" id="homeHeroCard">
        <img class="hero-art" id="homeHeroArt" src="${escapeAttr(mediaCover(lead))}" alt="">
        <div class="hero-info">
          <span class="hero-kicker">${escapeHtml(t("nav_home"))}</span>
          <h1 class="hero-title" id="homeHeroTitle" style="display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden">${escapeHtml(lead ? lead.title : t("select_track"))}</h1>
          <div class="hero-artist truncate" id="homeHeroArtist">${escapeHtml(lead ? `${lead.artist}${lead.album ? ` · ${lead.album}` : ""}` : t("status_ready"))}</div>
          <div class="hero-actions">
            <button class="btn btn-accent" id="homePlayLeadBtn" type="button">${escapeHtml(heroPlayCtaLabel(lead))}</button>
            <div class="hero-menu-anchor${lead ? "" : " hidden"}" id="homeHeroActions">
              <button class="btn" id="homeHeroMoreBtn" type="button" aria-haspopup="menu" aria-expanded="${state.homeHeroMenuOpen ? "true" : "false"}" aria-label="${escapeAttr(tx("common_more_actions", "More actions", "その他の操作"))}">${RYTM.rowIcons.more}</button>
              <div class="account-popover ${state.homeHeroMenuOpen ? "open" : ""}" id="homeHeroMenu" role="menu">
                <button class="account-menu-item" id="homePlayNextBtn" type="button" role="menuitem" ${lead ? "" : "disabled"}>${escapeHtml(tx("queue_play_next", "Play Next", "次に再生"))}</button>
                <button class="account-menu-item" id="homeAddToPlaylistBtn" type="button" role="menuitem" ${lead ? "" : "disabled"}>${escapeHtml(tx("queue_add_to_playlist", "Add to Playlist…", "プレイリストに追加…"))}</button>
                <button class="account-menu-item" id="homeRadioBtn" type="button" role="menuitem">${escapeHtml(t("start_radio"))} ∞</button>
                ${isYoutubeEnabled() ? `<button class="account-menu-item" id="homeWatchVidBtn" type="button" role="menuitem">${escapeHtml(t("play_video_axis"))}</button>` : ""}
              </div>
            </div>
          </div>
        </div>
      </div>

      <div>
        <div class="section-bar" style="margin-bottom:12px">
          <h2 class="section-title">${t("quick_picks")}</h2>
          <span class="section-sub">${escapeHtml(state.homeLoading && !home.quick_picks.length ? t("home_loading_picks") : (state.homeError && !home.quick_picks.length ? "" : trackCount(quickPicks.length)))}</span>
        </div>
        <div class="quick-list" id="homeQuickGrid">
          ${quickPicks.length
            ? quickPicks.map((tr) => quickRowHtml(tr)).join("")
            : (state.homeLoading && !home.quick_picks.length ? Array.from({ length: 6 }, () => `<div class="quick-row-skeleton" aria-hidden="true"></div>`).join("") : "")}
        </div>
        ${quickAllHidden ? `
          <div class="control-card" id="homeRecEmpty">
            <span class="section-sub">${escapeHtml(t("rec_all_hidden"))}</span>
            <div class="chip-row">
              <button class="btn btn-sm" data-rec-manage type="button">${escapeHtml(t("rec_manage"))}</button>
              <button class="btn btn-sm" id="homeRecReloadBtn" type="button">${escapeHtml(t("rec_reload"))}</button>
            </div>
          </div>
        ` : ""}
      </div>

      ${renderHomeMyPlaylistsSection()}

      ${(home.featured_playlists || []).length ? `
        <div>
          <div class="section-bar" style="margin-bottom:12px">
            <h2 class="section-title">${t("featured_playlists")}</h2>
          </div>
          <div class="card-grid">
            ${home.featured_playlists.map((pl) => featuredPlaylistCardHtml(pl)).join("")}
          </div>
        </div>
      ` : ""}

      ${sections.map((sec) => `
        <div>
          <div class="section-bar" style="margin-bottom:12px">
            <h2 class="section-title">${escapeHtml(sec.title)}</h2>
          </div>
          <div class="card-grid">${sec.items.map((tr) => trackCardHtml(tr, { hideable: true })).join("")}</div>
        </div>
      `).join("")}

      <details class="control-card" id="homePlaybackDisclosure" ${state.homePlaybackOpen ? "open" : ""}>
        <summary class="playback-diag-summary">
          <span>${escapeHtml(t("playback_info_title"))} · ${escapeHtml(t("signal_path_title"))}</span>
          <span class="mono" id="homeTelemetryRam" style="color:var(--text-secondary)">${escapeHtml(ramText)}</span>
        </summary>
        <div style="display:flex;flex-direction:column;gap:12px;padding-top:10px;border-top:1px solid var(--border-hairline);margin-top:8px">
          <div class="viz-meta-row">
            <span>${escapeHtml(t("viz_spectrum_label"))}</span>
            <div class="chip-row">
              ${["silk", "bars", "vinyl", "prism", "off"].map((m) => `
                <button class="chip ${mode === m ? "active" : ""}" data-viz-mode="${m}" type="button">${t(`viz_${m}`)}</button>
              `).join("")}
            </div>
          </div>
          <div class="viz-canvas-wrap"><canvas id="homeVizCanvas"></canvas></div>
          <div class="viz-meta-row">
            <span id="homeVizCodec">${escapeHtml(state.snapshot?.codec_info || t("status_idle"))}</span>
            <span id="homeTelemetryDevice">${escapeHtml(devText)}</span>
            <span id="homeVizSource" style="color:var(--accent-secondary)">${escapeHtml(state.snapshot?.cache_hit ? t("source_cache_hit") : (state.snapshot?.current_track ? t("source_streaming") : t("source_idle")))}</span>
          </div>
          <div id="homeSignalMount">${renderSignalPathHtml(sp)}</div>
          <div id="homeLufsMount">${renderLoudnessGridHtml(lm)}</div>
        </div>
      </details>
    `;

    const disclosure = el.querySelector("#homePlaybackDisclosure");
    const homeCanvas = el.querySelector("#homeVizCanvas");
    const syncHomeVizRegistration = () => {
      if (isDisclosureOpen(disclosure) && homeCanvas) {
        requestAnimationFrame(() => {
          RYTM.visualizer.register("home", homeCanvas);
        });
      } else {
        RYTM.visualizer.unregister("home");
      }
    };
    if (disclosure) {
      disclosure.addEventListener("toggle", () => {
        const isOpen = isDisclosureOpen(disclosure);
        state.homePlaybackOpen = isOpen;
        if (isOpen) {
          updatePlaybackInfoPanel();
        }
        syncHomeVizRegistration();
      });
      syncHomeVizRegistration();
    }

    el.querySelector("#homePlayLeadBtn")?.addEventListener("click", activateHomeLead);
    el.querySelector("#homeHeroMoreBtn")?.addEventListener("click", (e) => {
      e.stopPropagation();
      setHomeHeroMenuOpen(!state.homeHeroMenuOpen);
    });
    el.querySelector("#homePlayNextBtn")?.addEventListener("click", () => {
      setHomeHeroMenuOpen(false);
      el.querySelector("#homeHeroMoreBtn")?.focus();
      const track = homeLeadTrack();
      if (track) addTrackToQueue(track, "next");
    });
    el.querySelector("#homeAddToPlaylistBtn")?.addEventListener("click", () => {
      setHomeHeroMenuOpen(false);
      const trigger = el.querySelector("#homeHeroMoreBtn");
      trigger?.focus();
      const track = homeLeadTrack();
      if (track) openPlaylistPicker(track, trigger);
    });
    el.querySelector("#homeRadioBtn")?.addEventListener("click", () => {
      setHomeHeroMenuOpen(false);
      const track = homeLeadTrack();
      if (track) startSmartRadio(track);
    });
    el.querySelector("#homeWatchVidBtn")?.addEventListener("click", () => {
      setHomeHeroMenuOpen(false);
      switchAxis("youtube", { handoff: true });
    });

    el.querySelector("#homeManagePlaylistsBtn")?.addEventListener("click", () => {
      state.selectedLocalPlaylistId = null;
      navigateView("playlists");
    });

    el.querySelector("#homeNewPlaylistBtn")?.addEventListener("click", () => {
      state.homeNewPlaylistOpen = !state.homeNewPlaylistOpen;
      renderHomeView();
      if (state.homeNewPlaylistOpen) {
        el.querySelector("#homeNewPlaylistInput")?.focus();
      }
    });

    el.querySelector("#homeNewPlaylistCancelBtn")?.addEventListener("click", () => {
      state.homeNewPlaylistOpen = false;
      renderHomeView();
    });

    el.querySelector("#homeNewPlaylistInput")?.addEventListener("keydown", (e) => {
      if ((e.isComposing || e.keyCode === 229) && e.key === "Enter") e.preventDefault();
    });
    el.querySelector("#homeNewPlaylistForm")?.addEventListener("submit", async (e) => {
      e.preventDefault();
      const input = el.querySelector("#homeNewPlaylistInput");
      const name = (input?.value || "").trim();
      if (!name) {
        showToast("warn", RYTM.i18n.t("playlist_name_placeholder"));
        input?.focus();
        return;
      }
      try {
        await RYTM.api.createPlaylist(name, null, state.snapshot?.current_track ? [withKnownDuration(state.snapshot.current_track)] : []);
        state.homeNewPlaylistOpen = false;
        await loadPlaylistsData();
        showToast("info", `${RYTM.i18n.t("create_playlist")}: ${name}`);
      } catch (err) {
        showToast("error", err?.message || RYTM.i18n.t("err_create_playlist"));
      }
    });

    el.querySelectorAll("[data-home-pl-play]").forEach((btn) => {
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        const pid = btn.dataset.homePlPlay;
        const kind = btn.dataset.homePlKind;
        let tracks = [];
        try {
          if (kind === "local") {
            const pl = state.playlists.find((p) => p.id === pid);
            tracks = pl?.tracks || [];
          } else {
            const pl = await RYTM.api.getMusicPlaylist(pid);
            tracks = pl?.tracks || [];
          }
          if (!tracks.length) {
            if (kind === "local") {
              state.selectedLocalPlaylistId = pid;
              navigateView("playlists");
            } else {
              showToast("info", RYTM.i18n.t("empty_queue"));
            }
            return;
          }
          await playQueueTracks(tracks);
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_playback"));
        }
      });
    });

    el.querySelectorAll("[data-home-pl-open]").forEach((card) => {
      const openHomePl = () => openMusicPlaylist(card.dataset.homePlOpen, card.dataset.homePlKind);
      card.querySelector(".media-card-trigger").addEventListener("click", openHomePl);
    });

    el.querySelectorAll("[data-viz-mode]").forEach((btn) => {
      btn.addEventListener("click", () => {
        RYTM.visualizer.setMode(btn.dataset.vizMode);
        el.querySelectorAll("[data-viz-mode]").forEach((b) => b.classList.toggle("active", b === btn));
      });
    });

    el.querySelector("#homeRetryBtn")?.addEventListener("click", () => loadHomeData());
    el.querySelector("#homeRecReloadBtn")?.addEventListener("click", () => loadHomeData());
    el.querySelectorAll("[data-rec-manage]").forEach((btn) => {
      btn.addEventListener("click", () => openSettingsModal({ focusHidden: true }));
    });

    const recommended = [...quickPicks, ...sections.flatMap((s) => s.items)];
    bindTrackCards(el, recommended);
    const recommendedById = new Map(recommended.map((tr) => [tr.id, tr]));
    el.querySelectorAll("[data-rec-hide]").forEach((btn) => {
      btn.addEventListener("click", (e) => onHideRecommendationClick(e, recommendedById.get(btn.dataset.recHide)));
    });

    el.querySelectorAll("[data-pl-open]").forEach((card) => {
      const openPl = async () => {
        try {
          const pl = await RYTM.api.getMusicPlaylist(card.dataset.plOpen);
          if (pl && pl.tracks && pl.tracks.length) {
            await playQueueTracks(pl.tracks);
          } else {
            navigateView("playlists");
          }
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_playback"));
        }
      };
      card.querySelector(".media-card-trigger").addEventListener("click", openPl);
    });
  }

  function updateHomeHero() {
    const tr = state.snapshot?.current_track;
    const lead = homeLeadTrack();
    updatePlaybackInfoPanel();

    const playBtn = document.getElementById("homePlayLeadBtn");
    if (playBtn) playBtn.textContent = heroPlayCtaLabel(lead);

    document.querySelectorAll("#view-home [data-track-id]").forEach((el) => {
      el.classList.toggle("playing", Boolean(tr && el.dataset.trackId === tr.id));
    });

    document.getElementById("homeHeroActions")?.classList.toggle("hidden", !lead);
    if (!lead && state.homeHeroMenuOpen) setHomeHeroMenuOpen(false);
    for (const id of ["homePlayNextBtn", "homeAddToPlaylistBtn"]) {
      const button = document.getElementById(id);
      if (button) button.disabled = !lead;
    }
    const art = document.getElementById("homeHeroArt");
    const title = document.getElementById("homeHeroTitle");
    const artist = document.getElementById("homeHeroArtist");
    if (art) {
      const cover = mediaCover(lead);
      if (art.getAttribute("src") !== cover) art.src = cover;
    }
    if (title) title.textContent = lead ? lead.title : RYTM.i18n.t("select_track");
    if (artist) artist.textContent = lead ? `${lead.artist}${lead.album ? ` · ${lead.album}` : ""}` : RYTM.i18n.t("status_ready");
  }

  function fisherYatesShuffle(arr) {
    const copy = arr.slice();
    const hasCrypto = typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function";
    for (let i = copy.length - 1; i > 0; i--) {
      let j;
      if (hasCrypto) {
        const buf = new Uint32Array(1);
        crypto.getRandomValues(buf);
        j = buf[0] % (i + 1);
      } else {
        j = Math.floor(Math.random() * (i + 1));
      }
      const tmp = copy[i];
      copy[i] = copy[j];
      copy[j] = tmp;
    }
    return copy;
  }

  function exploreRollKey(country, genre, sortMode) {
    return `${country || "JP"}|${genre || "__all__"}|${sortMode || "ranking"}`;
  }

  function resolveExploreGenreCatalog(d) {
    const rawItems = Array.isArray(d?.genre_items) && d.genre_items.length
      ? d.genre_items.map((g) => ({ label: String(g?.label || "").trim(), params: g?.params || null })).filter((g) => g.label)
      : (Array.isArray(d?.genres) ? d.genres.map((g) => ({ label: String(g || "").trim(), params: null })).filter((g) => g.label) : []);
    if (rawItems.length && (state.chartsGenreCatalogCountry !== state.chartsCountry || !state.chartsGenreCatalog.length)) {
      state.chartsGenreCatalog = rawItems;
      state.chartsGenreCatalogCountry = state.chartsCountry;
    }
    return state.chartsGenreCatalog.length ? state.chartsGenreCatalog : rawItems;
  }

  function buildExploreDisplayedEntries(tracks, sortMode, rollKey, forceReroll = false) {
    const source = Array.isArray(tracks) ? tracks : [];
    const baseEntries = source.map((track, idx) => ({ track, origRank: idx + 1 }));
    if (sortMode === "ranking" || baseEntries.length <= 1) {
      return { entries: baseEntries, skip: 0, poolSize: baseEntries.length };
    }

    const skip = sortMode === "mid_popular_random"
      ? (baseEntries.length >= 25 ? 10 : (baseEntries.length >= 14 ? 5 : 0))
      : 0;
    const pool = baseEntries.slice(skip);
    const idSig = pool.map((e) => e.track.id).join(",");

    const cached = !forceReroll ? state.chartsRollMap[rollKey] : null;
    if (cached && cached.idSig === idSig && Array.isArray(cached.entries)) {
      return { entries: cached.entries, skip, poolSize: pool.length };
    }

    const shuffled = fisherYatesShuffle(pool);
    state.chartsRollMap[rollKey] = { idSig, entries: shuffled };
    return { entries: shuffled, skip, poolSize: pool.length };
  }

  function renderExploreView({ forceReroll = false } = {}) {
    const el = document.getElementById("view-explore");
    if (!el) return;
    const t = RYTM.i18n.t;
    const d = state.chartsData || {
      country: state.chartsCountry,
      genre: state.chartsGenre,
      top_tracks: [],
      trending_videos: [],
      genres: [],
      genre_items: []
    };
    const countries = ["JP", "US", "GB", "KR", "DE"];
    const genreChips = resolveExploreGenreCatalog(d);
    const activeGenre = state.chartsGenre;
    const sortMode = state.chartsSort || "ranking";
    const reqCountry = String(state.chartsCountry || "JP").trim().toUpperCase();
    const dCountry = String(d.country || "").trim().toUpperCase();
    const reqGenre = activeGenre ? String(activeGenre).trim().toLowerCase() : "";
    const dGenre = d.genre ? String(d.genre).trim().toLowerCase() : "";
    const dataMatchesSelection = dCountry === reqCountry && dGenre === reqGenre;
    const activeCountry = reqCountry || dCountry || "JP";
    const rawTracks = dataMatchesSelection ? (d.top_tracks || []) : [];
    const trendingVideos = dataMatchesSelection ? (d.trending_videos || []) : [];
    const rollKey = exploreRollKey(activeCountry, activeGenre, sortMode);
    const { entries: displayedEntries, skip, poolSize } = buildExploreDisplayedEntries(
      rawTracks,
      sortMode,
      rollKey,
      forceReroll
    );
    const displayedTracks = displayedEntries.map((e) => e.track);
    const showOrigRank = sortMode !== "ranking";
    const sortOptions = [
      { id: "ranking", label: t("charts_sort_ranking") },
      { id: "popular_random", label: t("charts_sort_popular_random") },
      { id: "mid_popular_random", label: t("charts_sort_mid_random") }
    ];

    const poolHint = sortMode === "popular_random" && poolSize > 0
      ? t("charts_pool_popular_hint", { count: poolSize })
      : (sortMode === "mid_popular_random" && poolSize > 0
        ? t("charts_pool_mid_hint", { from: skip + 1, to: skip + poolSize, skip })
        : "");

    el.innerHTML = `
      <div class="section-bar">
        <h2 class="section-title">${t("charts_title")}</h2>
        <div class="chip-row">
          ${countries.map((c) => `<button class="chip ${c === state.chartsCountry ? "active" : ""}" data-country="${c}" type="button">${c}</button>`).join("")}
        </div>
      </div>

      ${genreChips.length ? `
        <div class="chip-row" id="exploreGenreBar">
          <button class="chip ${!activeGenre ? "active" : ""}" data-explore-genre-all="1" type="button">${escapeHtml(t("charts_all_genres"))}</button>
          ${genreChips.map((g) => {
            const isActive = Boolean(activeGenre && g.label.toLowerCase() === activeGenre.toLowerCase());
            return `<button class="chip ${isActive ? "active" : ""}" data-genre="${escapeAttr(g.label)}" ${g.params ? `data-genre-params="${escapeAttr(g.params)}"` : ""} type="button">${escapeHtml(g.label)}</button>`;
          }).join("")}
        </div>
      ` : ""}

      <div class="explore-controls-bar">
        <div class="explore-sort-group" role="group" aria-label="Ranking sort mode">
          ${sortOptions.map((opt) => `<button class="chip ${sortMode === opt.id ? "active" : ""}" data-explore-sort="${opt.id}" type="button">${escapeHtml(opt.label)}</button>`).join("")}
        </div>
        <div class="chip-row">
          ${showOrigRank && displayedTracks.length > 1 ? `<button class="btn btn-sm" id="exploreRerollBtn" type="button">↻ ${escapeHtml(t("charts_reroll"))}</button>` : ""}
          ${displayedTracks.length ? `<button class="btn btn-accent btn-sm" id="explorePlayAllBtn" type="button">▶ ${escapeHtml(t("charts_play_list"))}</button>` : ""}
        </div>
      </div>

      <div>
        <div class="section-bar" style="margin-bottom:10px">
          <div>
            <h3 style="font-size:15px" id="exploreTracksHeading">${t("top_tracks")} (${escapeHtml(activeCountry)}${activeGenre ? ` · ${escapeHtml(activeGenre)}` : ""})</h3>
            ${poolHint ? `<div class="section-sub" id="explorePoolHint">${escapeHtml(poolHint)}</div>` : ""}
          </div>
          <span class="section-sub" id="exploreTrackCount">${escapeHtml(state.chartsLoading ? t("charts_loading_genre") : (state.chartsError && !displayedTracks.length ? "" : trackCount(displayedTracks.length)))}</span>
        </div>
        ${state.chartsError ? retryBanner(tx("explore_load_error", "Charts could not be refreshed.", "ランキングを更新できませんでした。"), "exploreRetryBtn") : ""}
        ${state.chartsLoading && !displayedTracks.length
          ? `<div class="control-card"><span class="section-sub explore-loading-note">${escapeHtml(t("charts_loading_genre"))}</span></div>`
          : (displayedTracks.length
            ? `<div class="track-list" id="exploreTrackList">${displayedEntries.map((entry, i) => trackRowHtml(entry.track, i, { rankBadge: showOrigRank ? `#${entry.origRank}` : null })).join("")}</div>`
            : (state.chartsError ? "" : `<div class="control-card"><span class="section-sub">${escapeHtml(t("charts_empty_genre"))}</span></div>`))}
      </div>

      ${trendingVideos.length && !state.chartsLoading ? `
        <div>
          <h3 style="font-size:15px;margin-bottom:10px">${t("trending_videos")}</h3>
          <div class="card-grid">${trendingVideos.map((tr) => trackCardHtml(tr)).join("")}</div>
        </div>
      ` : ""}
    `;

    el.querySelector("#exploreRetryBtn")?.addEventListener("click", () => loadAndRenderExplore());

    el.querySelectorAll("[data-country]").forEach((btn) => {
      btn.addEventListener("click", () => {
        if (state.chartsCountry === btn.dataset.country && !state.chartsGenre) return;
        state.chartsCountry = btn.dataset.country;
        state.chartsGenre = null;
        state.chartsGenreParams = null;
        state.chartsGenreCatalog = [];
        state.chartsGenreCatalogCountry = null;
        loadAndRenderExplore();
      });
    });

    el.querySelector("[data-explore-genre-all]")?.addEventListener("click", () => {
      if (!state.chartsGenre) return;
      state.chartsGenre = null;
      state.chartsGenreParams = null;
      loadAndRenderExplore();
    });

    el.querySelectorAll("[data-genre]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const nextGenre = btn.dataset.genre || null;
        const nextParams = btn.dataset.genreParams || null;
        if (state.chartsGenre && nextGenre && state.chartsGenre.toLowerCase() === nextGenre.toLowerCase()) {
          state.chartsGenre = null;
          state.chartsGenreParams = null;
        } else {
          state.chartsGenre = nextGenre;
          state.chartsGenreParams = nextParams;
        }
        loadAndRenderExplore();
      });
    });

    el.querySelectorAll("[data-explore-sort]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const nextSort = btn.dataset.exploreSort || "ranking";
        if (state.chartsSort === nextSort) return;
        state.chartsSort = nextSort;
        renderExploreView();
      });
    });

    el.querySelector("#exploreRerollBtn")?.addEventListener("click", () => {
      renderExploreView({ forceReroll: true });
    });

    el.querySelector("#explorePlayAllBtn")?.addEventListener("click", () => {
      if (displayedTracks.length) {
        playQueueTracks(displayedTracks);
      }
    });

    bindTrackRows(el, displayedTracks);
    if (!state.chartsLoading) {
      bindTrackCards(el, trendingVideos);
    }
  }

  async function loadAndRenderExplore({ forceReroll = false } = {}) {
    const el = document.getElementById("view-explore");
    if (!el) return;
    const seq = ++state.chartsReqSeq;
    const { chartsCountry: country, chartsGenre: genre, chartsGenreParams: params } = state;
    const key = JSON.stringify([RYTM.i18n.getLocale(), country, genre, params]);
    state.chartsLoading = true;
    state.chartsError = false;
    state.chartsData = state.chartsCache.get(key) ?? null;
    renderExploreView();

    try {
      const data = await RYTM.api.getMusicCharts(country, genre, params);
      if (seq !== state.chartsReqSeq) return;
      if (!data || !Array.isArray(data.top_tracks)) throw new Error("Invalid Music Charts response");
      state.chartsData = data;
      state.chartsCache.set(key, data);
    } catch (err) {
      if (seq !== state.chartsReqSeq) return;
      state.chartsError = true;
      console.warn("Music Charts could not refresh", err);
    } finally {
      if (seq === state.chartsReqSeq) {
        state.chartsLoading = false;
        if (state.view === "explore" && state.axis === "music") renderExploreView({ forceReroll });
      }
    }
  }

  function renderLyricsError(request) {
    const scroller = RYTM.lyrics.container?.querySelector("#lyricsScrollerEl");
    if (!scroller || !request?.error || RYTM.lyrics.shownMode === "chord_chart" || scroller.querySelector("#lyricsRetryBtn")) return;
    scroller.innerHTML = retryBanner(tx("lyrics_load_error", "Lyrics could not be loaded.", "歌詞を読み込めませんでした。"), "lyricsRetryBtn");
    scroller.querySelector("#lyricsRetryBtn").addEventListener("click", () => loadTrackLyrics(request.track, { retry: true }));
  }

  async function loadTrackLyrics(track, { retry = false, refresh = false } = {}) {
    const lyrics = RYTM.lyrics;
    if (!track?.id) {
      lyricsRequest = null;
      chordTranscribeFor = null;
      chordChartGeneration += 1;
      state.chordChart = null;
      if (lyrics.currentTrackId) lyrics.loadForTrack(null);
      return;
    }
    if (!retry && lyricsRequest?.track.id === track.id) {
      renderLyricsError(lyricsRequest);
      return;
    }
    const request = { track };
    lyricsRequest = request;
    const previous = refresh ? lyrics.bundle : null;
    lyrics.setLoading(track);
    if (!retry) {
      chordTranscribeFor = null;
      chordChartGeneration += 1;
      state.chordChart = null;
      loadTrackChordChart(track.id);
    }
    try {
      const known = withKnownDuration(track);
      const bundle = await RYTM.api.getLyrics(known.id, known, { refresh });
      if (lyricsRequest !== request) return;
      lyrics.bundle = bundle;
    } catch (err) {
      if (lyricsRequest !== request) return;
      console.warn("Lyrics could not load", err);
      if (previous) {
        lyrics.bundle = previous;
        showToast("error", RYTM.i18n.t("lyrics_load_error"));
      } else {
        request.error = true;
      }
    } finally {
      if (lyricsRequest === request) {
        lyrics.loading = false;
        lyrics.lastPositionMs = getInterpolatedPosMs();
        lyrics.render();
        renderLyricsError(request);
        ensureChordTranscription();
      }
    }
  }

  function applyLyricsBundle(bundle) {
    const lyrics = RYTM.lyrics;
    if (!bundle?.track_id || bundle.track_id !== lyrics.currentTrackId) return;
    if (JSON.stringify(bundle) !== JSON.stringify(lyrics.bundle)) {
      if (lyricsRequest?.track.id === bundle.track_id) lyricsRequest = { track: lyricsRequest.track };
      lyrics.bundle = bundle;
      lyrics.loading = false;
      lyrics.render?.();
    }
    ensureChordTranscription();
  }

  function applyChordChartUpdate(update) {
    if (!update?.track_id || update.track_id !== RYTM.lyrics.currentTrackId) return;
    const known = state.chordChart;
    if (known?.track_id === update.track_id && known.chart && !update.chart) return;
    state.chordChart = update;
    RYTM.lyrics.setChordChart?.(update);
  }

  function onChordChartUpdated(update) {
    if (update?.track_id === RYTM.lyrics.currentTrackId) chordChartGeneration += 1;
    applyChordChartUpdate(update);
    if (update?.stage === "failed") refreshSheetSageStatus();
  }

  async function loadTrackChordChart(trackId, { transcribe = false } = {}) {
    if (typeof RYTM.api?.getTrackChordChart !== "function") return;
    const generation = chordChartGeneration;
    try {
      const update = await RYTM.api.getTrackChordChart(trackId, transcribe);
      if (generation !== chordChartGeneration) return;
      applyChordChartUpdate(update);
      if (!transcribe) ensureChordTranscription();
    } catch (err) {
      console.warn("Chord chart could not load", err);
      if (transcribe && generation === chordChartGeneration) {
        applyChordChartUpdate({ track_id: trackId, stage: "failed", message: err?.message || String(err) });
      }
    }
  }

  function ensureChordTranscription({ force = false } = {}) {
    const lyrics = RYTM.lyrics;
    const id = lyrics?.currentTrackId;
    if (!id || !state.config?.sheetsage?.enabled || state.sheetsageStatus?.installed === false) return;
    if (!force) {
      if (chordTranscribeFor === id || lyrics.effectiveMode?.() !== "chord_chart") return;
      const known = state.chordChart?.track_id === id ? state.chordChart : null;
      if (known && (known.chart || known.stage !== "ready")) return;
    }
    chordTranscribeFor = id;
    loadTrackChordChart(id, { transcribe: true });
  }

  function stageLyricsStyle() {
    const stage = state.config?.stage;
    return (RYTM.lyrics?.focusMode ? stage?.focus_lyrics : stage?.lyrics) === "chord_chart" ? "chord_chart" : "calm";
  }

  function pushSheetSageState() {
    RYTM.lyrics?.setSheetSageState?.(state.config?.sheetsage, state.sheetsageStatus);
  }

  function syncChordPanel() {
    pushSheetSageState();
    RYTM.lyrics?.setDisplayMode?.(stageLyricsStyle());
    ensureChordTranscription();
  }

  async function refreshSheetSageStatus() {
    if (typeof RYTM.api?.getSheetSageStatus !== "function") return;
    try {
      state.sheetsageStatus = await RYTM.api.getSheetSageStatus();
    } catch (err) {
      state.sheetsageStatus = null;
      console.warn("SheetSage2 status could not load", err);
    }
    pushSheetSageState();
  }

  function onLyricsModeChange(mode) {
    const key = RYTM.lyrics.focusMode ? "focus_lyrics" : "lyrics";
    queueSettingsWrite((cfg) => {
      const stored = cfg.stage?.[key];
      const next = mode === "chord_chart" || stored === "chord_chart" ? mode : stored;
      return { stage: { ...cfg.stage, ...(next ? { [key]: next } : {}) } };
    }).catch(() => {});
    if (mode === "chord_chart") ensureChordTranscription();
    else renderLyricsError(lyricsRequest);
  }

  async function setTrackInstrumental(instrumental) {
    const id = RYTM.lyrics.currentTrackId;
    if (!id) return;
    try {
      applyLyricsBundle(await RYTM.api.setLyricsInstrumental(id, instrumental));
    } catch (err) {
      showToast("error", err?.message || String(err));
    }
  }

  async function enableSheetSage() {
    try {
      await queueSettingsWrite((cfg) => ({ sheetsage: { ...cfg.sheetsage, enabled: true } }));
    } catch (_) {
      return;
    }
    await refreshSheetSageStatus();
    ensureChordTranscription({ force: true });
  }

  async function recheckSheetSage() {
    await refreshSheetSageStatus();
    ensureChordTranscription({ force: true });
  }

  function renderStageView() {
    const el = document.getElementById("view-stage");
    if (!el) return;
    teardownStageMv();
    const t = RYTM.i18n.t;
    const tr = state.snapshot?.current_track;
    const playing = isPlayingSnapshot(state.snapshot);
    const liked = Boolean(tr && (tr.is_liked || isTrackLiked(tr.id)));
    const mode = RYTM.visualizer.getMode();
    const curRep = state.snapshot?.queue?.repeat || "off";
    if (state.stageLyricsFocus === null) {
      state.stageLyricsFocus = Boolean(RYTM.lyrics?.focusMode);
    }
    const focusOn = Boolean(state.stageLyricsFocus);
    const queueCollapsed = state.stageQueueCollapsed;
    const mvOptIn = state.stageMvOptIn;
    const safeCover = mediaCover(tr);
    const artLabel = () => t(state.stageArtExpanded ? "stage_art_collapse" : "stage_art_expand");
    const abActive = Boolean(state.snapshot?.ab_loop);
    const abPending = state.abPendingA !== null && !abActive;

    el.innerHTML = `
      <div class="stage-grid ${focusOn ? "lyrics-focus" : ""} ${queueCollapsed ? "stage-queue-collapsed" : ""}">
        <div class="stage-left ${state.stageArtExpanded ? "art-expanded" : ""}" data-viz-mode="${escapeAttr(mode)}">
          <div class="stage-backdrop" id="stageBackdrop"></div>
          <canvas class="stage-viz-canvas-full" id="stageVizCanvas"></canvas>
          <div class="stage-mv-layer" id="stageMvLayer" aria-hidden="true">
            <video id="stageMvVideo" class="stage-mv-video" muted playsinline preload="metadata" aria-hidden="true"></video>
            <div class="stage-mv-badge hidden" id="stageMvBadge" role="status"></div>
          </div>

          <div class="stage-left-foreground">
            <button type="button" class="chip stage-art-toggle" aria-expanded="${state.stageArtExpanded}" aria-controls="stageVizTopbar stageHudControls">${escapeHtml(artLabel())}</button>
            <div class="stage-viz-topbar" id="stageVizTopbar">
              ${["silk", "bars", "vinyl", "prism", "off"].map((m) => `
                <button class="chip ${mode === m ? "active" : ""}" data-stage-viz="${m}" type="button">${escapeHtml(t(`viz_${m}`))}</button>
              `).join("")}
              <button class="chip ${mvOptIn ? "active" : ""}" id="stageMvToggleBtn" data-stage-mv="1" type="button" aria-pressed="${mvOptIn}" title="${escapeAttr(t("stage_mv_tooltip"))}">${escapeHtml(t("stage_mv_btn"))}</button>
              <button class="chip ${!focusOn && !queueCollapsed ? "active" : ""}" id="stageQueueToggleBtn" type="button" aria-controls="stageQueuePanel" aria-expanded="${!focusOn && !queueCollapsed}">${escapeHtml(t("stage_queue_toggle"))}</button>
            </div>

            <div class="stage-hero-center">
              <div class="stage-cover-wrap">
                <img class="stage-cover" id="stageCoverImg" src="${escapeAttr(safeCover)}" alt="">
              </div>
            </div>

            <div class="stage-hud-card">
              <div class="stage-hud-head">
                <div class="stage-transport-meta">
                  <div id="stageTrackTitle" class="stage-transport-meta-title truncate">${escapeHtml(tr ? tr.title : t("status_idle"))}</div>
                  <div id="stageTrackArtist" class="stage-transport-meta-sub truncate">${escapeHtml(tr ? tr.artist : t("select_track"))}</div>
                </div>
                <div class="stage-hud-head-actions" id="stageHudControls">
                  <div class="stage-ab-group">
                    <button class="chip ${abActive || abPending ? "active" : ""}" id="stageAbBtn" type="button">${escapeHtml(abActive ? t("yt_ab_clear") : (abPending ? t("yt_ab_set_b") : t("stage_ab_loop")))}</button>
                    <button class="chip ${abPending ? "" : "hidden"}" id="stageAbCancelBtn" type="button">${escapeHtml(t("ab_cancel"))}</button>
                  </div>
                  <button class="ctrl-btn ${liked ? "active" : ""} ${tr ? "" : "is-idle"}" id="stageLikeBtn" type="button" title="${escapeAttr(t("dock_like"))}" aria-label="${escapeAttr(t("dock_like"))}" aria-pressed="${liked ? "true" : "false"}" style="${liked ? "color:var(--danger)" : ""}">
                    <svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"/></svg>
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="stage-lyrics-panel" id="lyricsStageMount"></div>
        <aside class="stage-queue-panel" id="stageQueuePanel" aria-label="${escapeAttr(t("stage_queue_title"))}" ${focusOn || queueCollapsed ? "hidden" : ""}></aside>
      </div>
    `;
    refreshWaveformConsumerHosts();

    RYTM.visualizer.register("stage", document.getElementById("stageVizCanvas"));
    RYTM.lyrics.mount(document.getElementById("lyricsStageMount"), {
      onSeek: (ms) => seekTo(ms),
      focusMode: focusOn,
      toast: showToast,
      onToggleFocus: (flag) => {
        state.stageLyricsFocus = Boolean(flag);
        el.querySelector(".stage-grid")?.classList.toggle("lyrics-focus", state.stageLyricsFocus);
        renderStageQueuePanel();
        syncChordPanel();
      },
      onModeChange: onLyricsModeChange,
      onRefreshLyrics: () => {
        if (lyricsRequest) loadTrackLyrics(lyricsRequest.track, { retry: true, refresh: true });
      },
      onToggleInstrumental: setTrackInstrumental,
      onEnableSheetSage: enableSheetSage,
      onRetryChordChart: () => ensureChordTranscription({ force: true }),
      onRecheckSheetSage: recheckSheetSage
    });
    syncChordPanel();
    loadTrackLyrics(tr);
    el.querySelector("#lyricsStageMount")?.addEventListener("pointerdown", (e) => {
      if (e.target.closest(".lyrics-scroller")) RYTM.lyrics.userScrollUntil = Date.now() + 4200;
    });

    el.querySelector(".stage-art-toggle")?.addEventListener("click", (event) => {
      state.stageArtExpanded = !state.stageArtExpanded;
      el.querySelector(".stage-left").classList.toggle("art-expanded", state.stageArtExpanded);
      event.currentTarget.setAttribute("aria-expanded", String(state.stageArtExpanded));
      event.currentTarget.textContent = artLabel();
    });
    el.querySelector("#stageLikeBtn")?.addEventListener("click", () => {
      toggleLikeTrack(state.snapshot?.current_track || null);
    });
    el.querySelector("#stageMvToggleBtn")?.addEventListener("click", () => {
      state.stageMvOptIn = !state.stageMvOptIn;
      writeStagePreference("rytm_stage_mv_optin", state.stageMvOptIn);
      syncStageMvLabels();
      updateStageMv(state.snapshot?.current_track);
    });
    el.querySelector("#stageQueueToggleBtn")?.addEventListener("click", () => {
      state.stageQueueCollapsed = !state.stageQueueCollapsed;
      writeStagePreference("rytm_stage_queue_collapsed", state.stageQueueCollapsed);
      renderStageQueuePanel();
    });
    el.querySelector(".stage-grid")?.addEventListener("keydown", (e) => {
      if (e.isComposing || e.keyCode === 229 || e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key === " " && e.target.closest("#stageQueuePanel button, .stage-left-foreground button")) {
        e.stopPropagation();
      }
    });
    bindStageQueuePanel(el.querySelector("#stageQueuePanel"));

    el.querySelectorAll("[data-stage-viz]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const nextMode = btn.dataset.stageViz;
        RYTM.visualizer.setMode(nextMode);
        el.querySelectorAll("[data-stage-viz]").forEach((b) => b.classList.toggle("active", b === btn));
        const leftBox = el.querySelector(".stage-left");
        if (leftBox) leftBox.dataset.vizMode = nextMode;
      });
    });

    el.querySelector("#stageAbBtn")?.addEventListener("click", () => toggleAbLoopAction());
    el.querySelector("#stageAbCancelBtn")?.addEventListener("click", () => cancelPendingAbLoopAction());

    renderStageQueuePanel();
    updateStageMeta();
    updateProgressTick();
  }

  function updateStageMeta() {
    const tr = state.snapshot?.current_track;
    const playing = isPlayingSnapshot(state.snapshot);
    const img = document.getElementById("stageCoverImg");
    const backdrop = document.getElementById("stageBackdrop");
    const leftPanel = document.querySelector("#view-stage .stage-left");
    const title = document.getElementById("stageTrackTitle");
    const artist = document.getElementById("stageTrackArtist");
    const playIcon = document.getElementById("stagePlayIcon");
    const likeBtn = document.getElementById("stageLikeBtn");
    const abBtn = document.getElementById("stageAbBtn");
    const abCancelBtn = document.getElementById("stageAbCancelBtn");
    const curRep = state.snapshot?.queue?.repeat || "off";

    if (leftPanel) leftPanel.dataset.vizMode = RYTM.visualizer.getMode();
    const cover = mediaCover(tr);
    if (img && img.getAttribute("src") !== cover) img.src = cover;
    if (backdrop) {
      backdrop.style.backgroundImage = tr?.thumbnail_url
        ? `url("${tr.thumbnail_url.replaceAll('"', "%22").replace(/[\r\n]/g, "")}")`
        : "";
    }
    if (tr) {
      if (title) title.textContent = tr.title;
      if (artist) artist.textContent = tr.artist;
    } else {
      if (title) title.textContent = RYTM.i18n.t("status_idle");
      if (artist) artist.textContent = RYTM.i18n.t("select_track");
    }
    if (playIcon) {
      playIcon.innerHTML = playing
        ? '<rect x="6" y="4" width="4" height="16"/><rect x="14" y="4" width="4" height="16"/>'
        : '<polygon points="7 4 20 12 7 20 7 4"/>';
      const playBtn = playIcon.parentElement;
      const ja = RYTM.i18n.getLocale() === "ja";
      playBtn.title = playing ? (ja ? "一時停止 (Space)" : "Pause (Space)") : (ja ? "再生 (Space)" : "Play (Space)");
      playBtn.setAttribute("aria-label", playBtn.title);
    }
    if (likeBtn) {
      const liked = Boolean(tr && (tr.is_liked || isTrackLiked(tr.id)));
      likeBtn.classList.toggle("active", liked);
      likeBtn.classList.toggle("is-idle", !tr);
      likeBtn.style.color = liked ? "var(--danger)" : "";
      likeBtn.setAttribute("aria-pressed", liked ? "true" : "false");
    }
    document.querySelectorAll("#view-stage [data-stage-repeat]").forEach((btn) => {
      const active = btn.dataset.stageRepeat === curRep;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", active ? "true" : "false");
    });
    const abActive = Boolean(state.snapshot?.ab_loop);
    const abPending = state.abPendingA !== null && !abActive;
    if (abBtn) {
      abBtn.classList.toggle("active", abActive || abPending);
      abBtn.textContent = abActive
        ? RYTM.i18n.t("yt_ab_clear")
        : (abPending ? RYTM.i18n.t("yt_ab_set_b") : RYTM.i18n.t("stage_ab_loop"));
    }
    if (abCancelBtn) {
      abCancelBtn.classList.toggle("hidden", !abPending);
    }
    renderStageQueuePanel();
    updateStageMv(tr);
    if (playing) RYTM.visualizer?.ensureRunning?.();
  }

  function readStagePreference(key) {
    try { return localStorage.getItem(key) === "true"; } catch (_) { return false; }
  }

  function writeStagePreference(key, enabled) {
    try { localStorage.setItem(key, String(enabled)); } catch (_) {}
  }

  function renderStageQueuePanel() {
    if (state.view !== "stage" || state.axis !== "music") return;
    const panel = document.getElementById("stageQueuePanel");
    if (!panel) return;

    const t = RYTM.i18n.t;
    const expanded = !state.stageQueueCollapsed && !state.stageLyricsFocus;
    const wasHidden = panel.hidden;
    panel.hidden = !expanded;
    panel.closest(".stage-grid").classList.toggle("stage-queue-collapsed", state.stageQueueCollapsed);
    const toggle = document.getElementById("stageQueueToggleBtn");
    toggle.classList.toggle("active", expanded);
    toggle.setAttribute("aria-expanded", String(expanded));
    toggle.textContent = t("stage_queue_toggle");
    if (!expanded) return;

    const snap = state.snapshot;
    const q = snap?.queue;
    const items = q?.items || [];
    const current = q?.current_index ?? -1;
    const upNext = queueOutlook().next;
    const nextIdx = q?.shuffle && upNext.kind === "track" ? upNext.index : -1;
    const activeKey = items[current] ? current + ":" + items[current].id : "";
    const fp = JSON.stringify([
      RYTM.i18n.getLocale(), q?.revision, current, nextIdx, q?.repeat, q?.shuffle, Number(snap?.duration_ms) || 0,
      items.map((tr) => [tr.id, tr.title, tr.artist, tr.thumbnail_url, withKnownDuration(tr).duration_ms])
    ]);
    const activeChanged = activeKey !== panel.dataset.activeTrack;
    if (!wasHidden && panel.dataset.fingerprint === fp) return;

    const oldList = panel.querySelector(".stage-queue-list");
    const scrollTop = oldList?.scrollTop || 0;
    const focused = panel.contains(document.activeElement) ? document.activeElement : null;
    const oldRow = focused?.closest("[data-stage-queue-index]");
    const played = [];
    const upcoming = [];
    let nowPlaying = "";

    const stageChevUp = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="18 15 12 9 6 15"/></svg>';
    const stageChevDown = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polyline points="6 9 12 15 18 9"/></svg>';
    const stageRemove = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>';
    const action = (id, label, icon, disabled = false) =>
      `<button class="stage-queue-act-btn ${id === "remove" ? "danger" : ""}" data-stage-queue-action="${id}" type="button" title="${escapeAttr(label)}" aria-label="${escapeAttr(label)}" ${disabled ? "disabled" : ""}>${icon}</button>`;

    items.forEach((tr, idx) => {
      const isCurrent = idx === current;
      const isNext = idx === nextIdx;
      const isPlayed = idx < current && !isNext;
      const duration = withKnownDuration(tr).duration_ms;
      const effectiveDur = isCurrent
        ? (duration > 0 ? duration : (Number(state.snapshot?.duration_ms) || 0))
        : duration;
      const row = `
        <div class="stage-queue-item ${isCurrent ? "is-current" : ""} ${isPlayed ? "is-played" : ""} ${isNext ? "is-next" : ""}" data-stage-queue-index="${idx}" data-stage-queue-track="${escapeAttr(tr.id)}">
          <span class="stage-queue-idx">${idx + 1}</span>
          <img class="stage-queue-thumb" src="${escapeAttr(mediaCover(tr))}" width="36" height="36" loading="lazy" decoding="async" alt="">
          <div class="stage-queue-meta">
            <button class="stage-queue-item-title" data-stage-queue-action="play" type="button" title="${escapeAttr(tr.title)}" aria-label="${escapeAttr(trackLabel(tr))}" ${isCurrent ? 'aria-current="true"' : ""}>${escapeHtml(tr.title)}</button>
            <div class="stage-queue-item-artist" title="${escapeAttr(tr.artist)}">${escapeHtml(tr.artist)}</div>
            ${isCurrent || isNext ? `<div class="stage-queue-badge-row"><span class="stage-queue-pill active">${escapeHtml(t(isCurrent ? "stage_queue_now_playing" : "stage_queue_next"))}</span></div>` : ""}
          </div>
          ${effectiveDur > 0 ? `<span class="stage-queue-dur">${fmtTime(effectiveDur)}</span>` : ""}
          <div class="stage-queue-actions">
            ${action("up", t("queue_move_up"), stageChevUp, idx === 0)}
            ${action("down", t("queue_move_down"), stageChevDown, idx === items.length - 1)}
            ${action("remove", t("queue_remove"), stageRemove)}
          </div>
        </div>`;

      if (isCurrent) nowPlaying = row;
      else if (isPlayed) played.push(row);
      else if (isNext) upcoming.unshift(row);
      else upcoming.push(row);
    });

    const section = (key, rows) => rows.length
      ? `<h3 class="stage-queue-section-label">${escapeHtml(t(key))}</h3>${rows.join("")}`
      : "";
    panel.setAttribute("aria-label", t("stage_queue_title"));
    panel.innerHTML = `
      <header class="stage-queue-head">
        <div class="stage-queue-head-main">
          <h2 class="stage-queue-title">${escapeHtml(t("stage_queue_title"))}</h2>
          <span class="stage-queue-count">${escapeHtml(trackCount(items.length))}</span>
        </div>
        <div class="stage-queue-pills">
          ${q?.shuffle ? `<span class="stage-queue-pill active">${escapeHtml(t("dock_shuffle"))}</span>` : ""}
          ${["all", "one"].includes(q?.repeat) ? `<span class="stage-queue-pill active">${escapeHtml(t("repeat_" + q.repeat))}</span>` : ""}
        </div>
      </header>
      ${items.length ? `
        <div class="stage-queue-list" tabindex="0" aria-label="${escapeAttr(t("stage_queue_title"))}">
          ${section("stage_queue_played", played)}
          ${nowPlaying}
          ${section("stage_queue_up_next", upcoming)}
        </div>` : `
        <div class="stage-queue-empty">
          <p class="stage-queue-empty-desc">${escapeHtml(t("stage_queue_empty"))}</p>
          <button class="btn btn-sm" data-stage-queue-view="playlists" type="button">${escapeHtml(t("stage_queue_browse_playlists"))}</button>
          <button class="chip" data-stage-queue-view="home" type="button">${escapeHtml(t("nav_home"))}</button>
          <button class="chip" data-stage-queue-view="liked" type="button">${escapeHtml(t("nav_liked"))}</button>
        </div>`}
    `;
    panel.dataset.fingerprint = fp;
    panel.dataset.activeTrack = activeKey;
    const list = panel.querySelector(".stage-queue-list");
    if (!list) return;
    list.scrollTop = scrollTop;
    if (focused && focused === oldList) {
      list.focus({ preventScroll: true });
    } else if (oldRow) {
      const rowAtIndex = list.querySelector(`[data-stage-queue-index="${oldRow.dataset.stageQueueIndex}"]`);
      const row = rowAtIndex?.dataset.stageQueueTrack === oldRow.dataset.stageQueueTrack
        ? rowAtIndex : Array.from(list.querySelectorAll("[data-stage-queue-track]"))
          .find((el) => el.dataset.stageQueueTrack === oldRow.dataset.stageQueueTrack);
      (row?.querySelector(`[data-stage-queue-action="${focused.dataset.stageQueueAction}"]:not(:disabled)`)
        || row?.querySelector('[data-stage-queue-action="play"]') || list).focus({ preventScroll: true });
    }
    if ((activeChanged || wasHidden) && Date.now() >= stageQueueUserScrollUntil) {
      list.querySelector(".is-current")?.scrollIntoView({ block: "nearest", inline: "nearest", container: "nearest" });
    }
  }

  function bindStageQueuePanel(panel) {
    stageQueueUserScrollUntil = 0;
    const noteScroll = () => { stageQueueUserScrollUntil = Date.now() + 4000; };
    panel.addEventListener("wheel", noteScroll, { passive: true });
    panel.addEventListener("touchmove", noteScroll, { passive: true });
    panel.addEventListener("pointerdown", (e) => {
      if (e.target.matches(".stage-queue-list")) noteScroll();
    });
    panel.addEventListener("keydown", (e) => {
      if (e.isComposing || e.keyCode === 229 || e.ctrlKey || e.metaKey || e.altKey) return;
      if (["ArrowUp", "ArrowDown", "PageUp", "PageDown", "Home", "End"].includes(e.key)) {
        e.stopPropagation();
        noteScroll();
      }
    });
    panel.addEventListener("click", async (e) => {
      const view = e.target.closest("[data-stage-queue-view]")?.dataset.stageQueueView;
      if (view) {
        navigateView(view);
        return;
      }
      const row = e.target.closest("[data-stage-queue-index]");
      if (!row || stageQueueActionPending) return;
      const idx = Number(row.dataset.stageQueueIndex);
      const q = state.snapshot?.queue;
      if (q?.items[idx]?.id !== row.dataset.stageQueueTrack) return;
      const action = e.target.closest("[data-stage-queue-action]")?.dataset.stageQueueAction || "play";
      stageQueueActionPending = true;
      try {
        if (action === "play") {
          await playTrack(q.items[idx], { openLyrics: false, queueIndex: idx, revision: q.revision });
          return;
        }
        if (action === "remove") {
          if (!(e.detail > 1)) await removeQueueSong(q, idx);
          return;
        }
        const nextQueue = await RYTM.api.reorderQueue(idx, idx + (action === "up" ? -1 : 1), q.revision);
        acceptQueueEdit(nextQueue);
      } catch (err) {
        reportQueueEditError(err);
      } finally {
        stageQueueActionPending = false;
      }
    });
  }

  function stageMvDurationMatches(trackMs, videoMs) {
    return videoMs > 0 && Math.abs(videoMs - trackMs) <= Math.min(25000, 6000 + trackMs * 0.15);
  }

  async function resolveStageMv(track, duration, signal) {
    if (stageMvCache.has(track.id)) return stageMvCache.get(track.id);

    const query = [track.title, track.artist, "Official Music Video"].filter(Boolean).join(" ");
    const result = await RYTM.api.searchYoutube(query, true, { signal });
    if (signal.aborted) return null;

    const normalize = (str) => String(str || "").normalize("NFKC").toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();
    const song = normalize(track.title).replace(/\s+(official (music video|video|mv|audio)|lyrics?|music video)$/, "");
    const artist = normalize(track.artist);
    const unofficial = /\b(live|cover|karaoke|reaction|teaser|shorts|nightcore|sped up|1 hour)\b/;
    const validId = (id) => /^[\w-]{11}$/.test(id || "");
    let best = null;
    let bestScore = 0;
    for (const item of result?.items || []) {
      if (!validId(item.id) || item.is_short || item.is_live) continue;
      if (duration > 0 && item.duration_ms > 0 && !stageMvDurationMatches(duration, item.duration_ms)) continue;
      const title = normalize(item.title);
      const channel = normalize(item.channel);
      if (!song || !title.includes(song)) continue;
      const credits = artist && (title.includes(artist) || channel.includes(artist));
      const official = /\bofficial (music video|video|mv)\b/.test(title) || title.includes("公式");
      const vevo = channel.endsWith("vevo");
      const artistVideo = artist && channel.includes(artist) && /\b(mv|music video)\b/.test(title);
      if (!official && !vevo && !artistVideo) continue;
      const mismatch = duration > 0 && item.duration_ms > 0 ? Math.abs(item.duration_ms - duration) / 1000 : 0;
      const score = (official ? 45 : 0) + (vevo ? 30 : 0) + (credits ? 22 : 0)
        + (artistVideo ? 10 : 0) - (unofficial.test(title.replace(song, "")) ? 110 : 0) - mismatch;
      if (score > bestScore) {
        best = item;
        bestScore = score;
      }
    }

    if (!best && duration > 0 && validId(track.id)) {
      const details = await RYTM.api.getYoutubeVideo(track.id).catch(() => null);
      if (signal.aborted) return null;
      const video = details?.video;
      if (video?.id === track.id && !video.is_short && !details.is_live
          && stageMvDurationMatches(duration, video.duration_ms)) best = video;
    }

    const resolution = best
      ? { mvId: best.id, title: best.title, unavailable: false }
      : { mvId: null, title: "", unavailable: true };
    if (stageMvCache.size >= 50) stageMvCache.delete(stageMvCache.keys().next().value);
    stageMvCache.set(track.id, resolution);
    return resolution;
  }

  function chooseStageMvFormats(formats, video) {
    const eligible = (formats || []).filter((format) =>
      format.itag > 0 && format.height >= 360 && format.height <= 720 && video.canPlayType(format.mime_type)
    ).sort((a, b) => a.height - b.height || a.bitrate - b.bitrate || a.fps - b.fps);
    const videoOnly = eligible.find((format) =>
      !format.is_muxed && format.mime_type.startsWith("video/mp4") && /avc1|h264/i.test(format.codec)
    );
    const muxed = eligible.find((format) => format.is_muxed);
    return [videoOnly, muxed].filter(Boolean);
  }

  function setStageMvBadge(mv, status) {
    clearTimeout(mv.badgeTimer);
    mv.status = status;
    const mount = status === "active" ? mv.layer : mv.left.querySelector(".stage-left-foreground");
    if (mv.badge.parentElement !== mount) mount.append(mv.badge);
    mv.layer.setAttribute("aria-hidden", String(status !== "active"));
    mv.badge.textContent = RYTM.i18n.t("stage_mv_" + status);
    mv.badge.classList.remove("hidden");
    if (status === "unavailable") {
      mv.badgeTimer = setTimeout(() => {
        mv.badge.classList.add("hidden");
      }, 3200);
    }
  }

  function setStageMvActive(mv, active) {
    if (mv.left.classList.contains("is-mv-active") === active) return;
    mv.left.classList.toggle("is-mv-active", active);
    if (active) RYTM.visualizer.unregister("stage");
    else RYTM.visualizer.register("stage", mv.left.querySelector("#stageVizCanvas"));
  }

  function clearStageMvSource(mv) {
    const video = mv.video;
    if (video.hasAttribute("src")) {
      video.pause();
      video.removeAttribute("src");
      video.load();
    }
    setStageMvActive(mv, false);
  }

  function teardownStageMv() {
    if (!stageMv) return;
    const mv = stageMv;
    stageMv = null;
    stageMvSeq++;
    mv.controller.abort();
    clearTimeout(mv.badgeTimer);
    clearStageMvSource(mv);
    mv.badge.classList.add("hidden");
    mv.layer.setAttribute("aria-hidden", "true");
    mv.layer.append(mv.badge);
  }

  function mountStageMvSource(mv) {
    const format = mv.formats.shift();
    clearStageMvSource(mv);
    if (!format) {
      setStageMvBadge(mv, "unavailable");
      return;
    }
    setStageMvBadge(mv, "loading");
    mv.video.src = RYTM.api.videoStreamUrl(mv.mvId, { itag: format.itag, quality: format.height + "p" });
  }

  async function loadStageMv(mv, track) {
    const { signal } = mv.controller;
    try {
      const result = await resolveStageMv(track, mv.duration, signal);
      if (mv.seq !== stageMvSeq) return;
      if (!result || result.unavailable) {
        setStageMvBadge(mv, "unavailable");
        return;
      }
      const catalog = await RYTM.api.getYoutubeStreams(result.mvId);
      if (mv.seq !== stageMvSeq) return;
      mv.mvId = result.mvId;
      mv.formats = chooseStageMvFormats(catalog?.formats, mv.video);
      mv.badge.title = result.title || "";
      mountStageMvSource(mv);
    } catch (_) {
      if (mv.seq === stageMvSeq) setStageMvBadge(mv, "unavailable");
    }
  }

  function syncStageMvLabels() {
    const toggle = document.getElementById("stageMvToggleBtn");
    if (toggle) {
      const t = RYTM.i18n.t;
      toggle.classList.toggle("active", state.stageMvOptIn);
      toggle.setAttribute("aria-pressed", String(state.stageMvOptIn));
      toggle.title = t("stage_mv_tooltip");
      toggle.textContent = t("stage_mv_btn");
    }
    if (stageMv) stageMv.badge.textContent = RYTM.i18n.t("stage_mv_" + stageMv.status);
  }

  function updateStageMv(track) {
    if (!state.stageMvOptIn || !track?.id || state.view !== "stage" || state.axis !== "music"
        || RYTM.api.normalizeAxis(state.snapshot?.axis) !== "music" || document.visibilityState === "hidden") {
      teardownStageMv();
      return;
    }
    if (stageMv?.trackId === track.id) {
      syncStageMv();
      return;
    }

    teardownStageMv();
    const video = document.getElementById("stageMvVideo");
    if (!video) return;
    video.muted = true;
    video.defaultMuted = true;
    video.volume = 0;
    const mv = {
      seq: ++stageMvSeq,
      trackId: track.id,
      duration: withKnownDuration(track).duration_ms || getMusicDurationMs(),
      controller: new AbortController(),
      video,
      layer: document.getElementById("stageMvLayer"),
      badge: document.getElementById("stageMvBadge"),
      left: video.closest(".stage-left"),
      formats: []
    };
    stageMv = mv;
    const options = { signal: mv.controller.signal };
    video.addEventListener("error", () => {
      if (video.hasAttribute("src")) mountStageMvSource(mv);
    }, options);
    video.addEventListener("loadedmetadata", () => {
      const duration = getMusicDurationMs() || mv.duration;
      if (duration > 0 && Number.isFinite(video.duration) && !stageMvDurationMatches(duration, video.duration * 1000)) {
        clearStageMvSource(mv);
        setStageMvBadge(mv, "unavailable");
        return;
      }
      syncStageMv();
    }, options);
    video.addEventListener("loadeddata", () => syncStageMv(), options);
    video.addEventListener("seeked", () => syncStageMv(), options);
    setStageMvBadge(mv, "loading");
    loadStageMv(mv, track);
  }

  function syncStageMv(posMs) {
    const mv = stageMv;
    if (!mv || mv.status === "unavailable") return;
    const { video } = mv;
    if (video.readyState < 1 || !video.hasAttribute("src")) return;
    const seconds = (posMs ?? getInterpolatedPosMs()) / 1000;
    const end = Number.isFinite(video.duration) ? video.duration : Infinity;
    const position = Math.max(0, Math.min(seconds, end - 0.05));
    const rate = state.snapshot?.playback_rate || 1;
    if (video.playbackRate !== rate) video.playbackRate = rate;
    if (!video.seeking && Math.abs(video.currentTime - position) > 0.35) video.currentTime = position;
    if (mv.status === "loading" && video.readyState >= 2 && !video.seeking) {
      setStageMvActive(mv, true);
      setStageMvBadge(mv, "active");
    }
    if (!isPlayingSnapshot(state.snapshot) || seconds >= end) {
      if (!video.paused) video.pause();
    } else if (video.paused && !mv.playPending) {
      const source = video.getAttribute("src");
      mv.playPending = true;
      video.play().catch((err) => {
        if (mv.seq === stageMvSeq && video.getAttribute("src") === source && err.name !== "AbortError") {
          mountStageMvSource(mv);
        }
      }).finally(() => { mv.playPending = false; });
    }
  }

  function renderEqView() {
    const el = document.getElementById("view-eq");
    if (!el) return;
    RYTM.eqStudio.mount(el, {
      browserPlayback: isBrowserAudioMode(state.snapshot),
      eq: state.snapshot?.eq || state.config?.eq,
      onChange: async (nextEq) => {
        try {
          const saved = (await RYTM.api.setEq(nextEq))?.eq;
          if (saved && state.snapshot) state.snapshot.eq = saved;
          if (saved && state.config) state.config.eq = { ...saved, bands_db: saved.bands_db.slice() };
          return saved;
        } catch (err) {
          showToast("error", err?.message || String(err));
          return state.snapshot?.eq || state.config?.eq;
        }
      }
    });
  }

  async function loadAndRenderLiked() {
    const res = await RYTM.api.getLiked().catch(() => ({ tracks: [] }));
    state.likedTracks = res.tracks || [];
    const badge = document.getElementById("likedCountBadge");
    if (badge) badge.textContent = String(state.likedTracks.length);
    if (state.view !== "liked") return;

    const el = document.getElementById("view-liked");
    el.innerHTML = `
      <div class="section-bar">
        <h2 class="section-title">${RYTM.i18n.t("liked_title")} (${state.likedTracks.length})</h2>
        <div class="chip-row" style="align-items:center">
          ${libraryScopeSwitchHtml("local", "cloud-liked")}
          ${state.likedTracks.length ? `<button class="btn btn-accent btn-sm" id="playAllLikedBtn" type="button">${RYTM.i18n.t("play_now")}</button>` : ""}
        </div>
      </div>
      <div class="track-list">${state.likedTracks.map((tr, i) => trackRowHtml(tr, i)).join("")}</div>
    `;
    bindLibraryScopeSwitch(el);
    el.querySelector("#playAllLikedBtn")?.addEventListener("click", async () => {
      await playQueueTracks(state.likedTracks);
    });
    bindTrackRows(el, state.likedTracks);
  }

  async function loadAndRenderPlaylists() {
    try {
      const res = await RYTM.api.getPlaylists();
      state.playlists = res.playlists || [];
    } catch (err) {
      showToast("error", err?.message || tx("playlists_load_error", "Could not load playlists.", "プレイリストを読み込めませんでした。"));
    }
    if (state.view !== "playlists") return;

    const t = RYTM.i18n.t;
    const el = document.getElementById("view-playlists");
    el.innerHTML = `
      <div class="section-bar">
        <div style="display:flex;align-items:center;gap:12px;flex-wrap:wrap">
          <h2 class="section-title">${t("playlists_title")}</h2>
          ${libraryScopeSwitchHtml("local", "cloud-playlists")}
        </div>
        <form id="createPlForm" style="display:flex;gap:8px">
          <label class="sr-only" for="newPlName">${escapeHtml(t("playlist_name_placeholder"))}</label>
          <input class="text-input" id="newPlName" type="text" aria-label="${escapeAttr(t("playlist_name_placeholder"))}" placeholder="${escapeAttr(t("playlist_name_placeholder"))}" style="min-width:210px">
          <button class="btn btn-accent btn-sm" type="submit">${t("create_playlist")}</button>
        </form>
      </div>
      <div style="display:flex;flex-direction:column;gap:14px">
        ${state.playlists.length ? "" : `<div class="control-card">
          <div class="section-sub">${escapeHtml(tx("playlist_empty_desc", "Create a playlist to save your favorite tracks.", "お気に入りの曲をまとめるプレイリストを作成できます。"))}</div>
          <button class="btn btn-accent btn-sm" id="emptyPlaylistCreateBtn" type="button">${escapeHtml(t("create_playlist"))}</button>
        </div>`}
        ${state.playlists.map((pl) => `
          <div class="control-card" data-pl-card="${escapeAttr(pl.id)}" style="${state.selectedLocalPlaylistId === pl.id ? "border-color:var(--border-accent)" : ""}">
            <div class="section-bar">
              <div>
                <strong style="font-size:15px">${escapeHtml(pl.name)}</strong>
                <div class="section-sub">${escapeHtml(trackCount((pl.tracks || []).length))} ${pl.description ? `· ${escapeHtml(pl.description)}` : ""}</div>
              </div>
              <div class="chip-row">
                <button class="btn btn-sm btn-accent" data-pl-play="${escapeAttr(pl.id)}" type="button">${t("play_now")}</button>
                <button class="btn btn-sm" data-pl-addcur="${escapeAttr(pl.id)}" type="button">${escapeHtml(tx("common_add_current", "+ Current", "＋ 再生中の曲"))}</button>
                <button class="btn btn-sm" data-pl-export="${escapeAttr(pl.id)}" data-fmt="m3u8" type="button">${t("export_m3u8")}</button>
                <button class="btn btn-sm" data-pl-export="${escapeAttr(pl.id)}" data-fmt="json" type="button">${t("export_json")}</button>
                <button class="btn btn-sm" data-pl-del="${escapeAttr(pl.id)}" type="button" style="color:var(--danger)">${t("delete")}</button>
              </div>
            </div>
            <div class="track-list">${(pl.tracks || []).map((tr, i) => trackRowHtml(tr, i, { removeFromPlaylistId: pl.id })).join("")}</div>
          </div>
        `).join("")}
      </div>
    `;

    if (state.selectedLocalPlaylistId) {
      const targetCard = el.querySelector(`[data-pl-card="${CSS.escape(state.selectedLocalPlaylistId)}"]`);
      targetCard?.scrollIntoView?.({ block: "nearest" });
    }

    bindLibraryScopeSwitch(el);
    el.querySelector("#emptyPlaylistCreateBtn")?.addEventListener("click", () => el.querySelector("#newPlName")?.focus());
    el.querySelector("#newPlName")?.addEventListener("keydown", (e) => {
      if ((e.isComposing || e.keyCode === 229) && e.key === "Enter") e.preventDefault();
    });
    el.querySelector("#createPlForm")?.addEventListener("submit", async (e) => {
      e.preventDefault();
      const input = el.querySelector("#newPlName");
      const name = (input?.value || "").trim();
      if (!name) {
        showToast("warn", RYTM.i18n.t("playlist_name_placeholder"));
        input?.focus();
        return;
      }
      try {
        await RYTM.api.createPlaylist(name, null, state.snapshot?.current_track ? [withKnownDuration(state.snapshot.current_track)] : []);
        await loadAndRenderPlaylists();
      } catch (err) {
        showToast("error", err?.message || RYTM.i18n.t("err_create_playlist"));
      }
    });

    el.querySelectorAll("[data-pl-play]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const pl = state.playlists.find((p) => p.id === btn.dataset.plPlay);
        if (!pl || !pl.tracks || !pl.tracks.length) {
          showToast("info", RYTM.i18n.t("empty_queue"));
          return;
        }
        await playQueueTracks(pl.tracks);
      });
    });

    el.querySelectorAll("[data-pl-addcur]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        if (!state.snapshot?.current_track) {
          const isJa = RYTM.i18n?.getLocale?.() === "ja";
          showToast("info", isJa ? "再生中の曲を選択してください" : "Play or select a track first");
          return;
        }
        try {
          await RYTM.api.addPlaylistTrack(btn.dataset.plAddcur, withKnownDuration(state.snapshot.current_track));
          showToast("info", RYTM.i18n.t("toast_added_to_playlist"));
          loadAndRenderPlaylists();
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_create_playlist"));
        }
      });
    });

    el.querySelectorAll("[data-pl-export]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const pid = btn.dataset.plExport;
        const fmt = btn.dataset.fmt || "m3u8";
        const pl = state.playlists.find((p) => p.id === pid);
        const safeBase = (pl?.name || pid || "playlist").replace(/[\\/:*?"<>|\s]+/g, "_");
        const filename = `${safeBase}.${fmt}`;
        try {
          let blob;
          if (!RYTM.api.previewMode) {
            const res = await fetch(RYTM.api.playlistExportUrl(pid, fmt));
            if (!res.ok) throw new Error(`Export failed (${res.status})`);
            blob = await res.blob();
          } else {
            if (!pl) return;
            const content = fmt === "json"
              ? JSON.stringify(pl, null, 2)
              : `#EXTM3U\n${pl.tracks.map((tr) => `#EXTINF:${Math.round(tr.duration_ms / 1000)},${tr.artist} - ${tr.title}\nhttps://music.youtube.com/watch?v=${tr.id}`).join("\n")}`;
            blob = new Blob([content], { type: fmt === "json" ? "application/json" : "audio/x-mpegurl" });
          }
          const url = URL.createObjectURL(blob);
          const a = document.createElement("a");
          a.href = url;
          a.download = filename;
          document.body.appendChild(a);
          a.click();
          a.remove();
          setTimeout(() => URL.revokeObjectURL(url), 1500);
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_export_playlist"));
        }
      });
    });

    el.querySelectorAll("[data-pl-del]").forEach((btn) => {
      btn.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) return;
        const pid = btn.dataset.plDel;
        const pl = state.playlists.find((p) => p.id === pid);
        if (!pl) return;
        const title = tx("playlist_delete_confirm", 'Delete "{name}"?', '「{name}」を削除しますか？', { name: pl.name });
        openActionDialog(title, "", {
          label: t("delete"),
          destructive: true,
          action: async () => {
            await RYTM.api.deletePlaylist(pid);
            if (state.selectedLocalPlaylistId === pid) state.selectedLocalPlaylistId = null;
            await loadAndRenderPlaylists();
          }
        }, btn);
      });
    });

    el.querySelectorAll("[data-row-pl-remove]").forEach((btn) => {
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        const pid = btn.dataset.plId;
        const tid = btn.dataset.rowPlRemove;
        if (!pid || !tid) return;
        try {
          await RYTM.api.removePlaylistTrack(pid, tid);
          await loadAndRenderPlaylists();
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_remove_track"));
        }
      });
    });

    bindTrackRows(el, state.playlists.flatMap((p) => p.tracks || []));
  }

  async function loadAndRenderHistory() {
    const res = await RYTM.api.getHistory().catch(() => ({ tracks: [] }));
    state.historyTracks = res.tracks || [];
    if (state.view !== "history") return;

    const el = document.getElementById("view-history");
    el.innerHTML = `
      <div class="section-bar">
        <h2 class="section-title">${RYTM.i18n.t("history_title")}</h2>
        ${libraryScopeSwitchHtml("local", "cloud-history")}
      </div>
      <div class="track-list">${state.historyTracks.map((tr, i) => trackRowHtml(tr, i)).join("")}</div>
    `;
    bindLibraryScopeSwitch(el);
    bindTrackRows(el, state.historyTracks);
  }

  // =========================================================================
  // YouTube Music Cloud Library (Cloud Liked, Cloud Playlists, Cloud History)
  // =========================================================================
  function libraryScopeSwitchHtml(activeScope, targetView) {
    const t = RYTM.i18n.t;
    const localView = targetView.replace(/^cloud-/, "");
    const cloudView = targetView.startsWith("cloud-") ? targetView : `cloud-${targetView}`;
    return `
      <div class="library-source-switch" role="tablist">
        <button class="library-source-btn ${activeScope === "local" ? "active" : ""}" data-nav-target="${escapeAttr(localView)}" type="button">${escapeHtml(t("cloud.local_tab"))}</button>
        <button class="library-source-btn ${activeScope === "cloud" ? "active" : ""}" data-nav-target="${escapeAttr(cloudView)}" type="button">
          <span class="cloud-status-dot ${state.auth.signed_in ? "online" : ""}"></span>
          <span>${escapeHtml(t("cloud.cloud_tab"))}</span>
        </button>
      </div>
    `;
  }

  function bindLibraryScopeSwitch(container) {
    container.querySelectorAll("[data-nav-target]").forEach((btn) => {
      btn.addEventListener("click", () => navigateView(btn.dataset.navTarget));
    });
  }

  async function refreshCloudLibrary({ force = false } = {}) {
    if (!state.auth.signed_in) return;
    if (state.cloudLoading && !force) return;
    state.cloudLoading = true;
    state.cloudError = null;
    if (isCloudView(state.view) && !state.cloudLoaded) renderCloudView(state.view);

    try {
      const [likedSettle, plSettle, histSettle] = await Promise.allSettled([
        RYTM.api.cloudLiked(),
        RYTM.api.cloudPlaylists(),
        RYTM.api.cloudHistory()
      ]);

      const errors = [];
      if (likedSettle.status === "fulfilled") {
        state.cloudLiked = (likedSettle.value && likedSettle.value.tracks) || [];
      } else {
        errors.push(likedSettle.reason?.message || "Liked sync failed");
      }

      if (plSettle.status === "fulfilled") {
        state.cloudPlaylists = (plSettle.value && plSettle.value.playlists) || [];
      } else {
        errors.push(plSettle.reason?.message || "Playlists sync failed");
      }

      if (histSettle.status === "fulfilled") {
        state.cloudHistory = (histSettle.value && histSettle.value.tracks) || [];
      } else {
        errors.push(histSettle.reason?.message || "History sync failed");
      }

      const anySuccess = likedSettle.status === "fulfilled"
        || plSettle.status === "fulfilled"
        || histSettle.status === "fulfilled";

      state.cloudLoaded = anySuccess;
      state.cloudError = anySuccess ? null : (errors[0] || "Cloud sync failed");
      if (anySuccess && errors.length) {
        showToast("warn", `Partial cloud sync: ${errors[0]}`);
      }

      const badge = document.getElementById("cloudLikedCountBadge");
      if (badge && likedSettle.status === "fulfilled") {
        badge.textContent = String(state.cloudLiked.length);
        badge.classList.remove("hidden");
      }
    } catch (err) {
      state.cloudError = err.message || "Cloud sync failed";
    } finally {
      state.cloudLoading = false;
      if (isCloudView(state.view)) renderCloudView(state.view);
      if (state.view === "home") renderHomeView();
    }
  }

  async function loadAndRenderCloudView(view) {
    renderCloudView(view);
    if (state.auth.signed_in && (!state.cloudLoaded || state.cloudError)) {
      await refreshCloudLibrary({ force: false });
    }
  }

  function renderCloudSignedOutCard() {
    const t = RYTM.i18n.t;
    return `
      <div class="cloud-auth-card">
        <div class="cloud-auth-emblem" aria-hidden="true">
          <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"><path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10Z"/><path d="M9 12.5 11 14.5 15.5 10"/></svg>
        </div>
        <div class="hero-kicker">${escapeHtml(t("cloud.gate_kicker"))}</div>
        <h3 class="cloud-auth-title">${escapeHtml(t("cloud.gate_title"))}</h3>
        <p class="cloud-auth-desc">${escapeHtml(t("cloud.gate_desc"))}</p>
        <div class="cloud-auth-pills">
          <span class="cloud-security-pill">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="4" width="18" height="14" rx="2"/><line x1="8" y1="21" x2="16" y2="21"/><line x1="12" y1="18" x2="12" y2="21"/></svg>
            <span>${escapeHtml(t("cloud.pill_webview"))}</span>
          </span>
          <span class="cloud-security-pill">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/></svg>
            <span>${escapeHtml(t("cloud.pill_dpapi"))}</span>
          </span>
          <span class="cloud-security-pill">
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="10"/><line x1="4.93" y1="4.93" x2="19.07" y2="19.07"/></svg>
            <span>${escapeHtml(t("cloud.pill_zero_browser"))}</span>
          </span>
        </div>
        <div class="hero-actions">
          <button class="btn btn-accent" data-cloud-signin type="button">${escapeHtml(t("auth.sign_in_cta"))}</button>
        </div>
      </div>
    `;
  }

  function renderCloudView(view) {
    const el = document.getElementById(`view-${view}`);
    if (!el) return;
    const t = RYTM.i18n.t;
    const auth = state.auth;
    const tabItems = [
      ["cloud-liked", t("cloud.liked"), state.auth.signed_in ? state.cloudLiked.length : null],
      ["cloud-playlists", t("cloud.playlists"), state.auth.signed_in ? state.cloudPlaylists.length : null],
      ["cloud-history", t("cloud.history"), state.auth.signed_in ? state.cloudHistory.length : null]
    ];

    let bodyHtml = "";
    if (!auth.signed_in) {
      bodyHtml = renderCloudSignedOutCard();
    } else if (state.cloudLoading && !state.cloudLoaded) {
      bodyHtml = `<div class="control-card"><span class="section-sub">${escapeHtml(t("cloud.loading"))}</span></div>`;
    } else if (state.cloudError) {
      bodyHtml = `
        <div class="control-card">
          <div style="font-size:13px;font-weight:600">${escapeHtml(t("cloud.error_load"))}</div>
          <div class="mono section-sub">${escapeHtml(state.cloudError)}</div>
          <div class="chip-row">
            <button class="btn btn-accent btn-sm" data-cloud-sync type="button">${escapeHtml(t("cloud.retry"))}</button>
            <button class="btn btn-sm" data-cloud-signin type="button">${escapeHtml(t("auth.switch_account"))}</button>
          </div>
        </div>
      `;
    } else if (view === "cloud-liked") {
      bodyHtml = state.cloudLiked.length
        ? `
          <div class="section-bar">
            <span class="section-sub">${escapeHtml(trackCount(state.cloudLiked.length))}</span>
            <button class="btn btn-accent btn-sm" data-cloud-playall="liked" type="button">${escapeHtml(t("play_now"))}</button>
          </div>
          <div class="track-list">${state.cloudLiked.map((tr, i) => trackRowHtml(tr, i)).join("")}</div>
        `
        : `<div class="control-card"><span class="section-sub">${escapeHtml(t("cloud.empty_liked"))}</span></div>`;
    } else if (view === "cloud-playlists") {
      if (state.activeCloudPlaylist) {
        const pl = state.activeCloudPlaylist;
        const tracks = pl.tracks || [];
        bodyHtml = `
          <div>
            <button class="btn btn-sm" data-cloud-pl-back type="button">← ${escapeHtml(t("cloud.back_playlists"))}</button>
          </div>
          <div class="cloud-playlist-hero">
            <img src="${escapeAttr(pl.cover_url || (tracks[0] && tracks[0].thumbnail_url) || RYTM.svgArt("#4b32b8", "#e59a50", "CLOUD"))}" alt="">
            <div style="min-width:0;flex:1">
              <div class="hero-kicker">${escapeHtml(t("cloud.playlists"))}</div>
              <h3 class="truncate" style="font-size:19px;font-weight:700;margin:2px 0">${escapeHtml(pl.name || pl.title || "Playlist")}</h3>
              <div class="section-sub truncate">${escapeHtml(trackCount(tracks.length))}${pl.description ? ` · ${escapeHtml(pl.description)}` : ""}</div>
              ${tracks.length ? `<div style="margin-top:10px"><button class="btn btn-accent btn-sm" data-cloud-playall="active-playlist" type="button">${escapeHtml(t("play_now"))}</button></div>` : ""}
            </div>
          </div>
          <div class="track-list">${tracks.map((tr, i) => trackRowHtml(tr, i)).join("")}</div>
        `;
      } else {
        bodyHtml = state.cloudPlaylists.length
          ? `
            <div class="card-grid">
              ${state.cloudPlaylists.map((pl) => `
                <div class="media-card" data-cloud-pl-open="${escapeAttr(pl.id)}">
                  <div class="media-thumb-wrap">
                    <img class="media-thumb" src="${escapeAttr(pl.thumbnail_url || RYTM.svgArt("#4b32b8", "#e59a50", "CLOUD"))}" alt="">
                    <button class="thumb-play-fab" data-cloud-pl-play="${escapeAttr(pl.id)}" type="button" title="${escapeAttr(`${t("play_now")}: ${pl.title || t("cloud.playlists")}`)}" aria-label="${escapeAttr(`${t("play_now")}: ${pl.title || t("cloud.playlists")}`)}">▶</button>
                  </div>
                  <button class="media-card-trigger media-title truncate" type="button">${escapeHtml(pl.title)}</button>
                  <div class="media-sub truncate">${escapeHtml(pl.subtitle || "")}</div>
                </div>
              `).join("")}
            </div>
          `
          : `<div class="control-card"><span class="section-sub">${escapeHtml(t("cloud.empty_playlists"))}</span></div>`;
      }
    } else if (view === "cloud-history") {
      bodyHtml = state.cloudHistory.length
        ? `
          <div class="section-bar">
            <span class="section-sub">${escapeHtml(trackCount(state.cloudHistory.length))}</span>
            <button class="btn btn-accent btn-sm" data-cloud-playall="history" type="button">${escapeHtml(t("play_now"))}</button>
          </div>
          <div class="track-list">${state.cloudHistory.map((tr, i) => trackRowHtml(tr, i)).join("")}</div>
        `
        : `<div class="control-card"><span class="section-sub">${escapeHtml(t("cloud.empty_history"))}</span></div>`;
    }

    el.innerHTML = `
      <div class="section-bar">
        <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
          <h2 class="section-title">${escapeHtml(t("cloud.nav_section"))}</h2>
          ${auth.signed_in ? `
            <span class="tag-pill accent" style="display:inline-flex;align-items:center;gap:6px;padding:3px 9px;border-radius:999px">
              <span>${escapeHtml(authDisplayName(auth))}</span>
              ${auth.is_premium ? `<span class="premium-badge">${escapeHtml(t("auth.premium"))}</span>` : ""}
            </span>
          ` : ""}
        </div>
        <div class="chip-row" style="align-items:center">
          ${libraryScopeSwitchHtml("cloud", view)}
          ${auth.signed_in ? `<button class="btn btn-sm" data-cloud-sync type="button">${escapeHtml(t("cloud.sync_btn"))}</button>` : ""}
        </div>
      </div>

      <div class="chip-row">
        ${tabItems.map(([id, label, count]) => `
          <button class="chip ${view === id ? "active" : ""}" data-cloud-tab="${id}" type="button">
            ${escapeHtml(label)}${typeof count === "number" ? ` (${count})` : ""}
          </button>
        `).join("")}
      </div>

      ${bodyHtml}
    `;

    bindLibraryScopeSwitch(el);
    el.querySelectorAll("[data-cloud-tab]").forEach((btn) => {
      btn.addEventListener("click", () => {
        if (btn.dataset.cloudTab === "cloud-playlists") state.activeCloudPlaylist = null;
        navigateView(btn.dataset.cloudTab);
      });
    });
    el.querySelectorAll("[data-cloud-signin]").forEach((btn) => {
      btn.addEventListener("click", () => (state.auth.signed_in ? handleSwitchAccount() : handleSignIn()));
    });
    el.querySelectorAll("[data-cloud-sync]").forEach((btn) => {
      btn.addEventListener("click", () => handleSyncCloud());
    });

    el.querySelector("[data-cloud-pl-back]")?.addEventListener("click", () => {
      state.activeCloudPlaylist = null;
      renderCloudView("cloud-playlists");
    });

    el.querySelectorAll("[data-cloud-playall]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const src = btn.dataset.cloudPlayall;
        const tracks = src === "liked"
          ? state.cloudLiked
          : src === "history"
            ? state.cloudHistory
            : (state.activeCloudPlaylist?.tracks || []);
        if (!tracks.length) return;
        try {
          await playQueueTracks(tracks);
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_playback"));
        }
      });
    });

    el.querySelectorAll("[data-cloud-pl-play]").forEach((btn) => {
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        try {
          const pl = await RYTM.api.getMusicPlaylist(btn.dataset.cloudPlPlay);
          if (pl && pl.tracks && pl.tracks.length) {
            await playQueueTracks(pl.tracks);
          } else {
            showToast("info", RYTM.i18n.t("empty_queue"));
          }
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_playback"));
        }
      });
    });

    el.querySelectorAll("[data-cloud-pl-open]").forEach((card) => {
      card.querySelector(".media-card-trigger").addEventListener("click", async () => {
        const pid = card.dataset.cloudPlOpen;
        const meta = state.cloudPlaylists.find((p) => p.id === pid);
        try {
          const full = await RYTM.api.getMusicPlaylist(pid);
          if (full) {
            state.activeCloudPlaylist = {
              ...full,
              name: full.name || (meta && meta.title) || "Playlist",
              cover_url: full.cover_url || (meta && meta.thumbnail_url) || null
            };
            renderCloudView("cloud-playlists");
          }
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_playback"));
        }
      });
    });

    if (view === "cloud-liked") bindTrackRows(el, state.cloudLiked);
    else if (view === "cloud-history") bindTrackRows(el, state.cloudHistory);
    else if (view === "cloud-playlists" && state.activeCloudPlaylist) {
      bindTrackRows(el, state.activeCloudPlaylist.tracks || []);
    }
  }

  async function loadAndRenderStats() {
    state.stats = await RYTM.api.getStats().catch(() => ({
      total_plays: 0, total_listen_ms: 0, top_artists: [], top_tracks: [], daily_counts: []
    }));
    if (state.view !== "stats") return;

    const t = RYTM.i18n.t;
    const s = state.stats;
    const hrs = (s.total_listen_ms / 3600000).toFixed(1);
    const maxDaily = Math.max(1, ...(s.daily_counts || []).map((d) => d.play_count));
    const el = document.getElementById("view-stats");

    el.innerHTML = `
      <div class="section-bar"><h2 class="section-title">${t("stats_title")}</h2></div>
      <div class="kpi-grid">
        <div class="kpi-card"><div class="kpi-label">${t("stats_total_plays")}</div><div class="kpi-val">${s.total_plays}</div></div>
        <div class="kpi-card"><div class="kpi-label">${t("stats_total_time")}</div><div class="kpi-val">${hrs}h</div></div>
        <div class="kpi-card"><div class="kpi-label">${t("stats_top_artists")}</div><div class="kpi-val" style="font-size:18px">${escapeHtml((s.top_artists[0] && s.top_artists[0].artist) || "—")}</div></div>
      </div>

      <div>
        <h3 style="font-size:14.5px;margin-bottom:8px">${t("stats_heatmap")}</h3>
        <div class="heatmap-wrap">
          <div class="heatmap-grid">
            ${(s.daily_counts || []).map((d) => {
              const r = d.play_count / maxDaily;
              const lvl = d.play_count === 0 ? "" : r > 0.75 ? "l4" : r > 0.45 ? "l3" : r > 0.2 ? "l2" : "l1";
              return `<div class="heat-cell ${lvl}" title="${escapeAttr(d.date)}: ${d.play_count} plays"></div>`;
            }).join("")}
          </div>
        </div>
      </div>

      <div class="eq-controls-grid">
        <div class="control-card">
          <strong>${t("stats_top_artists")}</strong>
          ${(s.top_artists || []).map((a) => `
            <div class="shortcut-row">
              <span>${escapeHtml(a.artist)}</span>
              <span class="mono" style="color:var(--accent-luminous)">${escapeHtml(t("stats_plays_unit", { count: a.play_count }))}</span>
            </div>
          `).join("")}
        </div>
        <div class="control-card">
          <strong>${t("stats_top_tracks")}</strong>
          ${(s.top_tracks || []).map((tc) => `
            <div class="shortcut-row">
              <span class="truncate">${escapeHtml(tc.track.title)}</span>
              <span class="mono" style="color:var(--accent-secondary)">${tc.play_count}×</span>
            </div>
          `).join("")}
        </div>
      </div>
    `;
  }

  async function loadAndRenderCache() {
    state.cache = await RYTM.api.getCache().catch(() => ({ entry_count: 0, total_bytes: 0, max_bytes: 1, cache_dir: "" }));
    if (state.view !== "cache") return;

    const t = RYTM.i18n.t;
    const c = state.cache;
    const usedMb = (c.total_bytes / 1048576).toFixed(1);
    const maxMb = Math.max(1, Math.round(c.max_bytes / 1048576));
    const pct = Math.min(100, (c.total_bytes / Math.max(1, c.max_bytes)) * 100);
    const el = document.getElementById("view-cache");

    el.innerHTML = `
      <div class="section-bar">
        <h2 class="section-title">${t("cache_title")}</h2>
        <button class="btn btn-sm" id="purgeCacheBtn" type="button" style="color:var(--danger)">${t("cache_clear")}</button>
      </div>
      <div class="kpi-grid">
        <div class="kpi-card"><div class="kpi-label">${t("cache_entries")}</div><div class="kpi-val">${c.entry_count}</div></div>
        <div class="kpi-card"><div class="kpi-label">${t("cache_used")}</div><div class="kpi-val">${usedMb} MB</div></div>
        <div class="kpi-card"><div class="kpi-label">${t("cache_limit")}</div><div class="kpi-val">${maxMb} MB</div></div>
      </div>
      <div class="control-card">
        <div class="control-card-head">
          <span>${escapeHtml(t("cache_utilization"))}</span>
          <span class="mono">${pct.toFixed(1)}%</span>
        </div>
        <div class="cache-meter"><div class="cache-meter-fill" style="width:${pct}%"></div></div>
        <div class="mono section-sub selectable">${t("cache_dir")}: ${escapeHtml(c.cache_dir)}</div>
      </div>
    `;

    el.querySelector("#purgeCacheBtn")?.addEventListener("click", async () => {
      try {
        state.cache = await RYTM.api.clearCache();
        showToast("info", t("cache_cleared"));
        loadAndRenderCache();
      } catch (err) {
        showToast("error", err?.message || String(err));
      }
    });
  }

  // =========================================================================
  // Modals: Settings & Keyboard Shortcuts
  // =========================================================================
  function renderSettingsAccountSection() {
    const mount = document.getElementById("settingsAccountMount");
    if (!mount) return;
    const t = RYTM.i18n.t;
    const auth = state.auth;
    const displayName = authDisplayName(auth);
    const subline = authSubline(auth);
    const rawSource = auth.auth_source && auth.auth_source !== "none" ? auth.auth_source : "";
    // The backend keeps "dpapi" in some source ids on every OS, which would read as a false claim off Windows.
    const showRawSource = rawSource && (RYTM.i18n.platform === "windows" || !rawSource.includes("dpapi"));

    mount.innerHTML = `
      <div class="settings-account-card">
        <div class="settings-account-top">
          <div class="settings-account-identity">
            ${auth.signed_in
              ? avatarHtml(auth, "xl")
              : `<span class="account-avatar xl" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="8" r="4"/><path d="M4 20c1.5-3.6 4.5-5.5 8-5.5s6.5 1.9 8 5.5"/></svg></span>`}
            <div style="min-width:0;flex:1">
              <div class="hero-kicker">${escapeHtml(t("auth.section_title"))}</div>
              <div style="display:flex;align-items:center;gap:7px;flex-wrap:wrap;margin-top:2px">
                <strong class="truncate" style="font-size:15px">${escapeHtml(auth.signed_in ? displayName : t("auth.signed_out"))}</strong>
                ${auth.signed_in && auth.is_premium ? `<span class="premium-badge">${escapeHtml(t("auth.premium"))}</span>` : ""}
              </div>
              ${auth.signed_in && subline ? `<div class="truncate" style="font-size:12px;color:var(--text-secondary)">${escapeHtml(subline)}</div>` : ""}
            </div>
          </div>
          ${auth.signed_in ? `<span class="tag-pill accent">${escapeHtml(t("auth.signed_in"))}</span>` : ""}
        </div>

        <div class="settings-account-meta">
          <span class="tag-pill">${escapeHtml(t("auth.account_source"))}: ${escapeHtml(formatAuthSource(auth.auth_source))}</span>
          ${showRawSource ? `<span class="tag-pill mono">${escapeHtml(rawSource)}</span>` : ""}
          ${auth.signed_in ? `<span class="tag-pill ${auth.is_premium ? "accent" : ""}">${escapeHtml(auth.is_premium ? t("auth.premium") : t("auth.standard"))}</span>` : ""}
        </div>

        <div class="settings-dpapi-note">
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/></svg>
          <span>${escapeHtml(t("auth.dpapi_note"))}</span>
        </div>

        <div class="settings-account-actions">
          ${auth.signed_in
            ? `
              <button class="btn btn-accent btn-sm" id="cfgSwitchAccountBtn" type="button">${escapeHtml(t("auth.switch_account"))}</button>
              <button class="btn btn-sm" id="cfgSyncCloudBtn" type="button">${escapeHtml(t("auth.sync_cloud"))}</button>
              <button class="btn btn-sm" id="cfgSignOutBtn" type="button" style="color:var(--danger)">${escapeHtml(t("auth.sign_out"))}</button>
            `
            : `
              <button class="btn btn-accent btn-sm" id="cfgSignInBtn" type="button">${escapeHtml(t("auth.sign_in_cta"))}</button>
            `}
        </div>
      </div>
    `;
    attachAvatarFallbacks(mount);

    mount.querySelector("#cfgSignInBtn")?.addEventListener("click", () => handleSignIn());
    mount.querySelector("#cfgSwitchAccountBtn")?.addEventListener("click", () => handleSwitchAccount());
    mount.querySelector("#cfgSyncCloudBtn")?.addEventListener("click", () => handleSyncCloud());
    mount.querySelector("#cfgSignOutBtn")?.addEventListener("click", () => handleSignOut());
  }

  function formatByteSize(bytes) {
    const n = Number(bytes);
    if (!Number.isFinite(n) || n <= 0) return "";
    if (n >= 1024 * 1024 * 1024) return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
    if (n >= 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
    if (n >= 1024) return `${Math.round(n / 1024)} KB`;
    return `${Math.round(n)} B`;
  }

  function formatUpdateVersion(ver) {
    const raw = String(ver ?? "").trim();
    if (!raw) return "";
    return /^v/i.test(raw) ? raw : `v${raw}`;
  }

  function isSafeExternalUrl(raw) {
    try {
      const parsed = new URL(String(raw || ""));
      return parsed.protocol === "https:" || parsed.protocol === "http:";
    } catch (_) {
      return false;
    }
  }

  function isUpdateBusyState(st) {
    return st === "checking" || st === "downloading" || st === "verifying" || st === "restarting";
  }

  function getUpdateStatusLabel(status) {
    const t = RYTM.i18n.t;
    switch (status?.state) {
      case "checking": return t("update_checking");
      case "up_to_date": return t("update_up_to_date");
      case "available": return t("update_available_badge");
      case "downloading": return t("update_downloading");
      case "verifying": return t("update_verifying");
      case "restarting": return t("update_restarting");
      case "error": return t("update_error_prefix");
      default: return t("update_idle");
    }
  }

  function formatEditionLabel(edition) {
    const t = RYTM.i18n.t;
    const norm = String(edition || "").toLowerCase();
    if (norm === "musiconly") return t("update_edition_musiconly");
    if (norm === "full") return t("update_edition_full");
    return edition || (state.health?.rustyoutube_compiled === false ? t("update_edition_musiconly") : t("update_edition_full"));
  }

  function renderUpdateBadge() {
    const btn = document.getElementById("updateAvailableBtn");
    if (!btn) return;
    const status = state.updateStatus;
    const available = Boolean(status?.available);
    btn.classList.toggle("hidden", !available);
    if (!available) return;
    const verLabel = formatUpdateVersion(status?.latest_version);
    btn.textContent = verLabel || RYTM.i18n.t("update_badge_ready");
    const tip = verLabel
      ? RYTM.i18n.t("update_toast_available", { ver: verLabel })
      : RYTM.i18n.t("update_available_badge");
    btn.title = tip;
    btn.setAttribute("aria-label", tip);
  }

  function stopUpdatePolling() {
    if (updatePollTimer !== null) {
      clearInterval(updatePollTimer);
      updatePollTimer = null;
    }
    updatePollInFlight = false;
    updatePollFailures = 0;
  }

  function startUpdatePolling() {
    stopUpdatePolling();
    updatePollTimer = setInterval(async () => {
      const modalOpen = Boolean(document.getElementById("settingsModal")?.classList.contains("open"));
      if (!modalOpen) {
        stopUpdatePolling();
        return;
      }
      if (updatePollInFlight) return;
      updatePollInFlight = true;
      try {
        const prevState = state.updateStatus?.state;
        const next = await RYTM.api.getUpdateStatus();
        updatePollFailures = 0;
        if (next && typeof next === "object") {
          state.updateStatus = next;
          renderUpdateBadge();
          renderSettingsUpdateSection();
          if (next.state === "restarting") {
            stopUpdatePolling();
            if (prevState !== "restarting") {
              showToast("info", RYTM.i18n.t("update_toast_restarting"));
            }
          } else if (next.state === "error") {
            stopUpdatePolling();
            if (prevState !== "error") {
              const detail = next.error || next.message || "";
              showToast("error", detail ? `${RYTM.i18n.t("update_error_prefix")}: ${detail}` : RYTM.i18n.t("update_error_prefix"));
            }
          } else if (next.state === "up_to_date" || next.state === "idle") {
            stopUpdatePolling();
          }
        }
      } catch (_) {
        updatePollFailures += 1;
        const cur = state.updateStatus?.state;
        if (cur === "verifying" || cur === "restarting" || updatePollFailures >= 3) {
          stopUpdatePolling();
        }
      } finally {
        updatePollInFlight = false;
      }
    }, 600);
  }

  async function runUpdateCheck({ interactive = false, includePrereleases = null } = {}) {
    if (updateCheckInFlight) return state.updateStatus;
    const toggleEl = document.getElementById("cfgUpdatePrereleases");
    const includePre = typeof includePrereleases === "boolean"
      ? includePrereleases
      : (toggleEl ? toggleEl.classList.contains("on") : (state.config?.update_include_prereleases !== false));
    updateCheckInFlight = true;
    const previous = state.updateStatus;
    if (interactive) {
      state.updateStatus = {
        ...(previous || {}),
        state: "checking",
        error: null
      };
      renderSettingsUpdateSection();
    }
    try {
      const res = await RYTM.api.checkForUpdates({ include_prereleases: includePre });
      if (res && typeof res === "object") {
        state.updateStatus = res;
        renderUpdateBadge();
        renderSettingsUpdateSection();
        if (res.available) {
          const ver = formatUpdateVersion(res.latest_version) || "";
          showToast("info", RYTM.i18n.t("update_toast_available", { ver }));
        } else if (interactive) {
          if (res.state === "error") {
            const detail = res.error || res.message || "";
            showToast("error", detail ? `${RYTM.i18n.t("update_error_prefix")}: ${detail}` : RYTM.i18n.t("update_error_prefix"));
          } else {
            const curVer = formatUpdateVersion(res.current_version || state.health?.version || "0.1.0");
            showToast("info", RYTM.i18n.t("update_toast_up_to_date", { ver: curVer }));
          }
        }
      }
      return state.updateStatus;
    } catch (err) {
      if (interactive) {
        const msg = err?.message || String(err);
        state.updateStatus = {
          ...(previous || {}),
          state: "error",
          error: msg
        };
        renderSettingsUpdateSection();
        showToast("error", `${RYTM.i18n.t("update_error_prefix")}: ${msg}`);
      }
      return null;
    } finally {
      updateCheckInFlight = false;
      renderSettingsUpdateSection();
    }
  }

  async function runUpdateApply() {
    const status = state.updateStatus;
    if (!status || isUpdateBusyState(status.state)) return;
    const toggleEl = document.getElementById("cfgUpdatePrereleases");
    const includePre = toggleEl
      ? toggleEl.classList.contains("on")
      : (state.config?.update_include_prereleases !== false);
    const payload = { include_prereleases: includePre };
    if (status.latest_version) payload.version = status.latest_version;

    state.updateStatus = {
      ...status,
      state: "downloading",
      error: null
    };
    renderSettingsUpdateSection();
    startUpdatePolling();

    try {
      const res = await RYTM.api.applyUpdate(payload);
      const prevState = state.updateStatus?.state;
      if (res && typeof res === "object") {
        state.updateStatus = res;
        renderUpdateBadge();
        renderSettingsUpdateSection();
        if (res.state === "restarting") {
          stopUpdatePolling();
          if (prevState !== "restarting") {
            showToast("info", RYTM.i18n.t("update_toast_restarting"));
          }
        } else if (res.state === "error") {
          stopUpdatePolling();
          const detail = res.error || res.message || "";
          showToast("error", detail ? `${RYTM.i18n.t("update_error_prefix")}: ${detail}` : RYTM.i18n.t("update_error_prefix"));
        }
      }
    } catch (err) {
      stopUpdatePolling();
      const msg = err?.message || String(err);
      state.updateStatus = {
        ...(state.updateStatus || status),
        state: "error",
        error: msg
      };
      renderSettingsUpdateSection();
      showToast("error", `${RYTM.i18n.t("update_error_prefix")}: ${msg}`);
    }
  }

  function renderSettingsUpdateSection() {
    const mount = document.getElementById("settingsUpdateMount");
    if (!mount) return;
    const t = RYTM.i18n.t;
    const status = state.updateStatus || null;
    const curState = updateCheckInFlight ? "checking" : (status?.state || "idle");
    const busy = updateCheckInFlight || isUpdateBusyState(curState);
    const currentVer = formatUpdateVersion(status?.current_version || state.health?.version || "0.1.0");
    const latestVer = formatUpdateVersion(status?.latest_version);
    const editionLabel = formatEditionLabel(status?.edition);
    const assetSize = formatByteSize(status?.asset_size);
    const hasReleaseUrl = Boolean(status?.release_url && isSafeExternalUrl(status.release_url));
    const showInstallBtn = Boolean(status?.available && status?.can_self_update);

    const existingAuto = mount.querySelector("#cfgAutoCheckUpdates");
    const existingPre = mount.querySelector("#cfgUpdatePrereleases");
    const autoCheckVal = existingAuto
      ? existingAuto.classList.contains("on")
      : (state.config?.auto_check_updates !== false);
    const includePreVal = existingPre
      ? existingPre.classList.contains("on")
      : (state.config?.update_include_prereleases !== false);

    let installLabel = t("update_install_btn");
    if (curState === "downloading") installLabel = t("update_downloading");
    else if (curState === "verifying") installLabel = t("update_verifying");
    else if (curState === "restarting") installLabel = t("update_restarting");

    let bannerHtml = "";
    if (curState === "error" && (status?.error || status?.message)) {
      bannerHtml = `<div class="settings-update-banner is-error" role="alert">${escapeHtml(t("update_error_prefix"))}: ${escapeHtml(status.error || status.message)}</div>`;
    } else if (status && status.can_self_update === false) {
      bannerHtml = `<div class="settings-update-banner is-warn">${escapeHtml(status.cannot_self_update_reason || t("update_unavailable_dev"))}</div>`;
    } else if (status?.message && (curState === "downloading" || curState === "verifying" || curState === "restarting")) {
      bannerHtml = `<div class="settings-update-banner" role="status">${escapeHtml(status.message)}</div>`;
    }

    mount.innerHTML = `
      <div class="settings-update-top">
        <div class="settings-update-heading">
          <div class="hero-kicker">${escapeHtml(t("update_section_title"))}</div>
          <div class="settings-update-version-row">
            <span class="settings-update-version">${escapeHtml(currentVer)}</span>
            ${status?.available && latestVer
              ? `<span class="settings-update-arrow" aria-hidden="true">-&gt;</span><span class="settings-update-target">${escapeHtml(latestVer)}</span>`
              : ""}
          </div>
        </div>
        <span class="update-status-pill" data-state="${escapeAttr(curState)}">
          ${busy ? `<svg class="update-spinner" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" aria-hidden="true"><path d="M21 12a9 9 0 1 1-6.219-8.56"/></svg>` : ""}
          <span>${escapeHtml(getUpdateStatusLabel({ state: curState }))}</span>
        </span>
      </div>

      <div class="settings-update-meta">
        <span class="tag-pill">${escapeHtml(t("update_current_version"))}: ${escapeHtml(currentVer)}</span>
        <span class="tag-pill">${escapeHtml(t("update_edition_label"))}: ${escapeHtml(editionLabel)}</span>
        ${status?.platform ? `<span class="tag-pill mono">${escapeHtml(status.platform)}</span>` : ""}
        ${latestVer ? `<span class="tag-pill ${status?.available ? "accent" : ""}">${escapeHtml(t("update_latest_version"))}: ${escapeHtml(latestVer)}</span>` : ""}
        ${status?.asset_name ? `<span class="tag-pill mono">${escapeHtml(status.asset_name)}${assetSize ? ` (${escapeHtml(assetSize)})` : ""}</span>` : ""}
      </div>

      ${busy ? `<div class="settings-update-progress" aria-hidden="true"><div class="settings-update-progress-bar"></div></div>` : ""}

      ${bannerHtml}

      ${status?.release_notes
        ? `
          <details class="settings-update-notes" ${status.available ? "open" : ""}>
            <summary>${escapeHtml(t("update_release_notes_label"))}${status.release_name ? ` · ${escapeHtml(status.release_name)}` : ""}</summary>
            <div class="settings-update-notes-body">${escapeHtml(status.release_notes)}</div>
          </details>
        `
        : ""}

      <div class="settings-update-actions">
        <button class="btn btn-sm" id="cfgCheckUpdateBtn" type="button" ${busy ? "disabled" : ""}>${escapeHtml(curState === "checking" || updateCheckInFlight ? t("update_checking") : t("update_check_btn"))}</button>
        ${showInstallBtn
          ? `<button class="btn btn-accent btn-sm" id="cfgApplyUpdateBtn" type="button" ${busy ? "disabled" : ""}>${escapeHtml(installLabel)}</button>`
          : ""}
        ${hasReleaseUrl
          ? `<a class="btn btn-sm settings-update-link" href="${escapeAttr(status.release_url)}" target="_blank" rel="noopener noreferrer">${escapeHtml(t("update_view_release"))}</a>`
          : ""}
      </div>

      <div class="settings-update-toggles">
        <div class="settings-row">
          <label for="cfgAutoCheckUpdates">${escapeHtml(t("update_auto_check"))}</label>
          <button class="switch ${autoCheckVal ? "on" : ""}" id="cfgAutoCheckUpdates" data-cfg-switch type="button" role="switch" aria-checked="${autoCheckVal}" aria-label="${escapeAttr(t("update_auto_check"))}"></button>
        </div>
        <div class="settings-row">
          <label for="cfgUpdatePrereleases">${escapeHtml(t("update_include_prereleases"))}</label>
          <button class="switch ${includePreVal ? "on" : ""}" id="cfgUpdatePrereleases" data-cfg-switch type="button" role="switch" aria-checked="${includePreVal}" aria-label="${escapeAttr(t("update_include_prereleases"))}"></button>
        </div>
      </div>
    `;

    mount.querySelectorAll(".switch[data-cfg-switch]").forEach((sw) => {
      sw.addEventListener("click", () => {
        const nextOn = !sw.classList.contains("on");
        sw.classList.toggle("on", nextOn);
        sw.setAttribute("aria-checked", String(nextOn));
      });
    });

    mount.querySelector("#cfgCheckUpdateBtn")?.addEventListener("click", () => {
      runUpdateCheck({ interactive: true });
    });
    mount.querySelector("#cfgApplyUpdateBtn")?.addEventListener("click", () => {
      runUpdateApply();
    });
  }

  function openModal(modal) {
    if (!modal.classList.contains("open")) modalFocus.set(modal, document.activeElement);
    modal.classList.add("open");
    if (!modal.contains(document.activeElement)) modal.querySelector(".modal-header button")?.focus();
  }

  function closeModal(modal) {
    if (!modal?.classList.contains("open")) return false;
    modal.classList.remove("open");
    const trigger = modalFocus.get(modal);
    modalFocus.delete(modal);
    if (trigger?.isConnected) trigger.focus();
    return true;
  }

  const hardwareProfiles = ["bit_perfect", "studio_balanced", "wireless_safe"];
  let hardwareSetupGeneration = 0;
  let hardwareSetup = null;

  function detectActiveAudioProfile(config, device) {
    if (Boolean(config?.wasapi_exclusive) && Boolean(config?.eq?.pure_direct)) return "bit_perfect";
    if (device?.interface_kind === "bluetooth" && config?.bluetooth_music_mode !== false) return "wireless_safe";
    return "studio_balanced";
  }

  function hardwareSetupTiers({ os, arch, sheetsage_install_commands: commands }) {
    const tiers = [];
    if (os === "windows" || os === "linux") {
      tiers.push(...["cuda128", "cuda126"].filter((tier) => commands?.[tier]));
    }
    if (os === "macos" && arch === "aarch64" && commands?.mps) tiers.push("mps");
    return [...tiers, "cpu", "skip_lightweight"];
  }

  function hardwareSetupCommand(diagnosis, tier) {
    const { installed, device } = diagnosis.sheetsage_status || {};
    const installedDevice = String(device || "").trim().toLowerCase();
    const matches = tier.startsWith("cuda")
      ? /^cuda(?::\d+)?$/.test(installedDevice) || installedDevice === tier
      : installedDevice === tier;
    return tier !== "skip_lightweight" && (!installed || (installedDevice && !matches))
      ? diagnosis.sheetsage_install_commands?.[tier]
      : null;
  }

  function updateSetupScrollAffordance(body) {
    body.classList.toggle("has-more-content", body.scrollHeight - body.scrollTop - body.clientHeight > 1);
  }

  function renderHardwareSetupModal() {
    const modal = document.getElementById("setupModal");
    if (!hardwareSetup || !modal?.classList.contains("open")) return;
    const body = modal.querySelector("#setupModalBody");
    const card = modal.querySelector(".setup-modal-card");
    const footer = modal.querySelector(".setup-modal-footer");
    const focusId = modal.contains(document.activeElement) ? document.activeElement?.id : null;
    const t = RYTM.i18n.t;
    const label = (key, vars) => escapeHtml(t(key, vars));
    const { diagnosis, draft, loading, saving } = hardwareSetup;
    const disabled = saving || loading ? "disabled" : "";
    const recommended = `<span class="tag-pill setup-recommended">${label("setup_recommended")}</span>`;
    const gib = (mb) => Math.round(mb / 1024);
    const khz = (hz) => hz / 1000;

    const scrollTop = body.scrollTop;
    if (saving) {
      card.setAttribute("aria-busy", "true");
      card.focus();
    } else {
      card.removeAttribute("aria-busy");
    }
    footer.innerHTML = `
      <button class="btn" id="setupKeepCurrent" type="button" ${saving ? "disabled" : ""}>${label("setup_keep")}</button>
      <button class="btn btn-accent" id="setupApply" type="button" ${!diagnosis || disabled ? "disabled" : ""}>${label("setup_apply")}</button>`;
    modal.querySelector("#setupModalClose").disabled = saving;
    footer.querySelector("#setupKeepCurrent").addEventListener("click", dismissHardwareSetup);
    footer.querySelector("#setupApply").addEventListener("click", applyHardwareSetup);
    body.innerHTML = `<p class="setup-assurance-banner">
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true" focusable="false">
        <path d="M12 22s7-3 7-10V5l-7-3-7 3v7c0 7 7 10 7 10Z"/><path d="m9 12 2 2 4-4"/>
      </svg>
      <span>${label("setup_assurance")}</span>
    </p>`;
    if (!diagnosis) {
      body.insertAdjacentHTML("beforeend", loading
        ? `<p role="status">${label("setup_loading")}</p>`
        : `<div class="setup-callout" role="alert">${label("setup_load_error")}
            <button class="btn btn-sm" id="setupRetry" type="button">${label("common_retry")}</button>
          </div>`);
      body.querySelector("#setupRetry")?.addEventListener("click", loadHardwareDiagnosis);
    } else {
      const device = diagnosis.active_audio_device;
      const deviceDetails = device ? [
        device.name,
        device.mix_rate_hz && `${khz(device.mix_rate_hz)} kHz`,
        device.mix_channels === 2 ? t("setup_stereo") : device.mix_channels === 1 ? t("setup_mono")
          : device.mix_channels && t("setup_channels", { count: device.mix_channels }),
        device.supports_exclusive && t("setup_exclusive"),
        device.interface_kind === "bluetooth" && "Bluetooth"
      ].filter(Boolean).join(" · ") : t("setup_no_output");
      const gpuDetails = (diagnosis.gpus || []).filter((gpu) => gpu.vendor !== "none").map((gpu) => [
        gpu.name,
        gpu.vram_mb != null && t("setup_vram", { size: gib(gpu.vram_mb) }),
        gpu.compute_capability && t("setup_compute", { version: gpu.compute_capability.join(".") })
      ].filter(Boolean).join(" / "));
      const osNames = { windows: "Windows", macos: "macOS", linux: "Linux" };
      const pcDetails = [
        ["setup_system", `${osNames[diagnosis.os] || diagnosis.os} ${diagnosis.arch}`],
        ["setup_cpu", [diagnosis.cpu_brand, t("setup_cores", { count: diagnosis.logical_cores })].filter(Boolean).join(" · ")],
        ["setup_ram", `${gib(diagnosis.total_ram_mb)} GiB`],
        ["setup_disk", `${gib(diagnosis.free_disk_mb)} GiB`],
        ["setup_gpu", gpuDetails.length ? gpuDetails.join(" · ") : t("setup_gpu_none")]
      ];
      const devices = diagnosis.audio_devices || [];
      const offlineDevice = draft.device && !devices.some(({ id }) => id === draft.device);
      const command = hardwareSetupCommand(diagnosis, draft.tier);
      const status = diagnosis.sheetsage_status;
      const unloadHint = draft.unloadSecs > 0
        ? label("setup_unload_hint", { minutes: draft.unloadSecs / 60 })
        : label("setup_unload_off_hint");
      body.insertAdjacentHTML("beforeend", `
        <section class="setup-section" aria-labelledby="setupAudioTitle">
          <h3 id="setupAudioTitle">${label("setup_audio")}</h3>
          <p class="setup-spec-summary">${escapeHtml(deviceDetails)}</p>
          <div class="setup-device-row">
            <label for="setupAudioDevice">${label("audio_device")}</label>
            <select class="tb-pill-btn" id="setupAudioDevice" ${disabled}>
              <option value="" ${draft.device ? "" : "selected"}>${label("setup_follow_default")}</option>
              ${offlineDevice ? `<option value="${escapeAttr(draft.device)}" selected>${label("setup_device_offline", { device: draft.device })}</option>` : ""}
              ${devices.map(({ id, name }) => `<option value="${escapeAttr(id)}" ${id === draft.device ? "selected" : ""}>${escapeHtml(name)}</option>`).join("")}
            </select>
            <button class="btn btn-sm" id="setupRefresh" type="button" ${disabled}>${label("setup_refresh")}</button>
          </div>
          ${loading ? `<p role="status">${label("setup_loading")}</p>` : ""}
          ${hardwareSetup.loadError ? `<p class="setup-callout" role="alert">${label("setup_load_error")}</p>` : ""}
          ${diagnosis.os_mix_resample_hint_hz && draft.profile !== "bit_perfect" ? `
            <p class="setup-callout" id="setupResample">${label("setup_resample", {
              source: khz(diagnosis.os_mix_resample_hint_hz)
            })}</p>` : ""}
          ${diagnosis.bluetooth_handsfree_warning ? `<p class="setup-callout" id="setupHandsFree">${label("setup_handsfree")}</p>` : ""}
          <div class="setup-profile-grid" role="group" aria-label="${label("setup_audio")}">
            ${hardwareProfiles.map((profile) => `
              <button class="setup-profile-card" id="setupProfile-${profile}" type="button"
                      aria-pressed="${draft.profile === profile}" ${disabled}>
                <span class="setup-option-heading">
                  <strong>${label(`setup_profile_${profile}`)}</strong>
                  ${diagnosis.recommended_audio_profile === profile ? recommended : ""}
                </span>
                <small>${label(`setup_profile_${profile}_hint`)}</small>
              </button>`).join("")}
          </div>
        </section>
        <section class="setup-section" aria-labelledby="setupPcTitle">
          <h3 id="setupPcTitle">${label("setup_pc")}</h3>
          <dl class="setup-spec-table">
            ${pcDetails.map(([key, value]) => `<dt>${label(key)}</dt><dd>${escapeHtml(value)}</dd>`).join("")}
          </dl>
          <div class="setup-tier-list" role="group" aria-labelledby="setupPcTitle">
            ${hardwareSetupTiers(diagnosis).map((tier) => `
              <label class="setup-tier-option">
                <input type="radio" name="setupTier" id="setupTier-${tier}" ${draft.tier === tier ? "checked" : ""} ${disabled}>
                <span class="setup-tier-copy">
                  <span class="setup-option-heading">
                    <strong>${label(`setup_tier_${tier}`)}</strong>
                    ${diagnosis.recommended_sheetsage_tier === tier ? recommended : ""}
                  </span>
                  <small>${label(`setup_tier_${tier}_hint`)}</small>
                </span>
              </label>`).join("")}
          </div>
          ${command ? `<p class="setup-spec-summary">${status?.installed
            ? label("setup_engine_installed", { device: status.device })
            : label("setup_engine_missing")}</p>
          <div class="setup-cmd-box">
            <code>${escapeHtml(command)}</code>
            <button class="btn btn-sm" id="setupCopy" type="button" ${disabled}>${label("setup_copy")}</button>
          </div>` : ""}
          <p class="setup-spec-summary">${label("setup_license", {
            license: status?.license || t("setup_license_fallback")
          })}</p>
          <label class="setup-unload-row">
            <input type="checkbox" id="setupIdleUnload" ${draft.unloadSecs > 0 ? "checked" : ""} ${disabled}>
            <span><strong>${label("setup_unload")}</strong><small>${unloadHint}</small></span>
          </label>
        </section>`);
      body.querySelector("#setupRefresh").addEventListener("click", loadHardwareDiagnosis);
      body.querySelector("#setupAudioDevice").addEventListener("change", (event) => {
        draft.device = event.target.value;
        draft.deviceChanged = true;
      });
      hardwareProfiles.forEach((profile) => {
        body.querySelector(`#setupProfile-${profile}`).addEventListener("click", () => {
          draft.profile = profile;
          renderHardwareSetupModal();
        });
      });
      hardwareSetupTiers(diagnosis).forEach((tier) => {
        body.querySelector(`#setupTier-${tier}`).addEventListener("change", () => {
          draft.tier = tier;
          renderHardwareSetupModal();
        });
      });
      body.querySelector("#setupIdleUnload").addEventListener("change", (event) => {
        draft.unloadSecs = event.target.checked ? 300 : 0;
        draft.idleUnloadDirty = true;
        renderHardwareSetupModal();
      });
      body.querySelector("#setupCopy")?.addEventListener("click", async () => {
        try {
          if (!navigator.clipboard?.writeText) throw new Error(t("setup_copy_error"));
          await navigator.clipboard.writeText(command);
          showToast("info", t("setup_copied"));
        } catch (_) {
          showToast("error", t("setup_copy_error"));
        }
      });
    }
    body.scrollTop = scrollTop;
    updateSetupScrollAffordance(body);
    if (saving) return;
    const previousFocus = focusId && document.getElementById(focusId);
    if (previousFocus && !previousFocus.disabled) previousFocus.focus({ preventScroll: true });
    else if (!modal.contains(document.activeElement) || document.activeElement === card) {
      (body.querySelector("#setupRetry") || modal.querySelector("#setupModalClose")).focus();
    }
  }

  async function loadHardwareDiagnosis() {
    const generation = ++hardwareSetupGeneration;
    hardwareSetup.loading = true;
    hardwareSetup.loadError = false;
    renderHardwareSetupModal();
    try {
      const diagnosis = await RYTM.api.getHardwareDiagnosis();
      if (generation !== hardwareSetupGeneration) return;
      if (!hardwareProfiles.includes(diagnosis?.recommended_audio_profile)) {
        throw new Error("Invalid hardware diagnosis");
      }
      const config = state.config;
      const tiers = hardwareSetupTiers(diagnosis);
      const recommendedTier = tiers.includes(diagnosis.recommended_sheetsage_tier)
        ? diagnosis.recommended_sheetsage_tier : "cpu";
      const draft = hardwareSetup.draft || {
        profile: config?.hardware_setup_completed === false
          ? diagnosis.recommended_audio_profile
          : config?.audio_profile || detectActiveAudioProfile(config, diagnosis.active_audio_device),
        tier: config?.sheetsage?.preferred_tier || recommendedTier,
        device: config?.audio_output_device || "",
        deviceChanged: false,
        unloadSecs: config?.sheetsage?.idle_unload_secs ?? 300,
        idleUnloadDirty: false
      };
      if (!hardwareProfiles.includes(draft.profile)) {
        draft.profile = detectActiveAudioProfile(config, diagnosis.active_audio_device);
      }
      if (!tiers.includes(draft.tier)) draft.tier = recommendedTier;
      hardwareSetup.draft = draft;
      hardwareSetup.diagnosis = diagnosis;
    } catch (_) {
      if (generation !== hardwareSetupGeneration) return;
      hardwareSetup.loadError = true;
    }
    if (generation !== hardwareSetupGeneration) return;
    hardwareSetup.loading = false;
    renderHardwareSetupModal();
  }

  function openHardwareSetupModal() {
    const modal = document.getElementById("setupModal");
    if (!modal || modal.classList.contains("open")) return;
    const settings = document.querySelector("#settingsModal.open");
    hardwareSetup = { settingsToRestore: settings && !settings.hasAttribute("inert") ? settings : null };
    openModal(modal);
    hardwareSetup.settingsToRestore?.setAttribute("inert", "");
    return loadHardwareDiagnosis();
  }

  function closeHardwareSetupModal({ dismiss = false } = {}) {
    const modal = document.getElementById("setupModal");
    if (!modal?.classList.contains("open") || hardwareSetup?.saving) return;
    if (dismiss && state.config?.hardware_setup_completed === false) return dismissHardwareSetup();
    ++hardwareSetupGeneration;
    hardwareSetup?.settingsToRestore?.removeAttribute("inert");
    hardwareSetup = null;
    modal.querySelector(".setup-modal-card").removeAttribute("aria-busy");
    closeModal(modal);
  }

  function dismissHardwareSetup() {
    return saveHardwareSetup(() => ({ dismiss_only: true }));
  }

  function applyHardwareSetup() {
    const { draft, diagnosis } = hardwareSetup;
    if (!draft || hardwareSetup.loading) return;
    return saveHardwareSetup(() => {
      const firstRun = state.config?.hardware_setup_completed === false;
      return {
        dismiss_only: false,
        audio_profile: draft.profile,
        set_audio_output_device: draft.deviceChanged,
        audio_output_device: draft.device || null,
        sheetsage_tier: draft.tier,
        enable_sheetsage: draft.tier !== "skip_lightweight" &&
          ((firstRun && Boolean(diagnosis.sheetsage_status?.installed)) || Boolean(state.config?.sheetsage?.enabled)),
        ...(firstRun || draft.idleUnloadDirty ? { sheetsage_idle_unload_secs: draft.unloadSecs } : {})
      };
    });
  }

  async function saveHardwareSetup(buildRequest) {
    if (!hardwareSetup || hardwareSetup.saving) return;
    hardwareSetup.saving = true;
    renderHardwareSetupModal();
    const write = settingsWriteChain.catch(() => {}).then(async () => {
      const request = buildRequest();
      const saved = await RYTM.api.applyHardwareSetup(request);
      state.config = { ...state.config, ...saved };
      if (!request.dismiss_only && saved?.eq) {
        if (state.snapshot) state.snapshot.eq = saved.eq;
        RYTM.eqStudio?.setEq?.(saved.eq, state.view === "eq");
      }
      return request;
    });
    settingsWriteChain = write;
    let request;
    try {
      request = await write;
    } catch (_) {
      hardwareSetup.saving = false;
      renderHardwareSetupModal();
      showToast("error", RYTM.i18n.t("setup_save_error"));
      return;
    }
    hardwareSetup.saving = false;
    const diagnosis = hardwareSetup.diagnosis;
    closeHardwareSetupModal();
    if (request.dismiss_only) return;
    syncHardwareSetupSettings(diagnosis);
    updatePlaybackInfoPanel();
    syncChordPanel();
    showToast("info", RYTM.i18n.t("setup_applied"));
  }

  function syncHardwareSetupSettings(diagnosis) {
    const modal = document.getElementById("settingsModal");
    if (!modal?.classList.contains("open")) return;
    const config = state.config;
    const badge = modal.querySelector("#cfgAudioProfileBadge");
    if (badge) {
      badge.hidden = !config.audio_profile;
      badge.textContent = config.audio_profile ? RYTM.i18n.t(`setup_profile_${config.audio_profile}`) : "";
    }
    const select = modal.querySelector("#cfgAudioDevice");
    const id = config.audio_output_device || "default";
    if (select) {
      if (!Array.from(select.options).some((option) => option.value === id)) {
        const option = document.createElement("option");
        option.value = id;
        option.textContent = diagnosis.audio_devices?.find((device) => device.id === id)?.name || id;
        select.append(option);
      }
      select.value = id;
    }
    for (const [selector, enabled] of [
      ["#cfgWasapiExclusive", Boolean(config.wasapi_exclusive)],
      ["#cfgBluetoothMusic", config.bluetooth_music_mode !== false],
      ["#cfgSheetSage", Boolean(config.sheetsage?.enabled)]
    ]) {
      const control = modal.querySelector(selector);
      control?.classList.toggle("on", enabled);
      control?.setAttribute("aria-checked", String(enabled));
    }
    const unload = modal.querySelector("#cfgSheetSageIdleUnload");
    if (unload) unload.value = String(config.sheetsage?.idle_unload_secs ?? 300);
  }

  function closeShortcutsModal() {
    closeModal(document.getElementById("shortcutsModal"));
  }

  function isPaletteShortcut(e) {
    return (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "k";
  }

  function handleModalKey(e) {
    if (e.isComposing || e.keyCode === 229) return false;
    const modal = document.querySelector("#setupModal.open")
      || document.querySelector("#settingsModal.open, #shortcutsModal.open");
    if (!modal) return false;
    const openPalette = isPaletteShortcut(e);
    const unmodifiedEscape = e.key === "Escape" && !e.ctrlKey && !e.metaKey && !e.altKey;
    if (openPalette || unmodifiedEscape) {
      e.preventDefault();
      if (e.repeat) return true;
      if (modal.id === "setupModal") {
        if (unmodifiedEscape) closeHardwareSetupModal({ dismiss: true });
        return true;
      }
      if (modal.id === "settingsModal") closeSettingsModal();
      else closeShortcutsModal();
      if (openPalette) RYTM.commandPalette?.open?.();
    } else if (e.key === "Tab") {
      const focusable = Array.from(modal.querySelectorAll("button, input, select, textarea, a[href], summary, [tabindex]"))
        .filter((el) => !el.matches(":disabled") && el.tabIndex >= 0 && el.getClientRects().length
          && getComputedStyle(el).visibility === "visible" && !el.closest("[inert]"));
      const first = focusable[0];
      const last = focusable.at(-1);
      const current = document.activeElement;
      if (current === (e.shiftKey ? first : last) || !focusable.includes(current)) {
        e.preventDefault();
        (e.shiftKey ? last : first)?.focus();
      }
    }
    return true;
  }

  let refreshOutputSettings = null;

  function closeSettingsModal() {
    const modal = document.getElementById("settingsModal");
    if (!closeModal(modal)) return;
    refreshOutputSettings = null;
    stopUpdatePolling();
    settingsStudioCtrl = null;
    if (state.previewTheme) {
      restoreCommittedThemeVisual();
    }
    if (state.config) {
      applyCurrentCustomTheme(state.config.custom_theme);
    }
    if (state.config?.ui_density) {
      applyDensitySetting(state.config.ui_density, { persist: false });
    }
  }

  function openSettingsModal(opts = {}) {
    const modalOpts = (opts && typeof opts === "object" && !("target" in opts)) ? opts : {};
    const modal = document.getElementById("settingsModal");
    const body = document.getElementById("settingsBody");
    if (!modal || !body || !state.config) return;
    const c = state.config;
    const t = RYTM.i18n.t;
    const hideShortsVal = c.hide_shorts !== false;
    const canSwitchEngine = state.health?.can_switch_audio_engine ?? Boolean(RYTM.api.bootstrap?.port);
    const syncNativeVal = c.video_sync_native_audio !== false;
    const videoQualityVal = c.video_preferred_quality || "1080p";
    const densityVal = normalizeDensityId(c.ui_density);
    const glassMode = normalizeGlassMode(c.glass_mode);
    const waveformFxVal = normalizeWaveformFxMode(c.waveform_fx_mode);
    const sheetsageSwitches = [
      ["cfgSheetSage", "settings_sheetsage_enabled", Boolean(c.sheetsage?.enabled), "settings_sheetsage_enabled_hint"],
      ["cfgSheetSageAutoSwitch", "settings_sheetsage_auto_switch", c.sheetsage?.auto_switch_no_lyrics !== false],
      ["cfgSheetSagePrefetch", "settings_sheetsage_prefetch", c.sheetsage?.prefetch_next !== false]
    ];
    const sp = state.signalPath || state.snapshot?.signal_path || null;
    const lm = state.loudness || state.snapshot?.loudness || null;

    body.innerHTML = `
      <div id="settingsAccountMount"></div>
      <div class="control-card settings-update-card" id="settingsUpdateMount"></div>

      <div class="control-card">
        <div style="font-size:12.5px;font-weight:600;margin-bottom:4px">${escapeHtml(t("setting_theme"))}</div>
        <div id="settingsThemeStudio"></div>
      </div>

      <div class="settings-row">
        <label for="cfgUiDensity">${escapeHtml(t("density_label"))}</label>
        <select class="tb-pill-btn" id="cfgUiDensity">
          <option value="compact" ${densityVal === "compact" ? "selected" : ""}>${escapeHtml(t("density_compact"))}</option>
          <option value="standard" ${densityVal === "standard" ? "selected" : ""}>${escapeHtml(t("density_standard"))}</option>
          <option value="comfortable" ${densityVal === "comfortable" ? "selected" : ""}>${escapeHtml(t("density_comfortable"))}</option>
        </select>
      </div>

      <div class="settings-row">
        <label for="cfgGlassMode">${escapeHtml(t("setting_glass_mode"))}</label>
        <select class="tb-pill-btn" id="cfgGlassMode">
          <option value="off" ${glassMode === "off" ? "selected" : ""}>${escapeHtml(t("glass_mode_off"))}</option>
          <option value="clear" ${glassMode === "clear" ? "selected" : ""}>${escapeHtml(t("glass_mode_clear"))}</option>
          <option value="dark" ${glassMode === "dark" ? "selected" : ""}>${escapeHtml(t("glass_mode_dark"))}</option>
        </select>
      </div>

      <div class="settings-row">
        <label for="cfgLocale">${escapeHtml(t("setting_locale"))}</label>
        <select class="tb-pill-btn" id="cfgLocale">
          <option value="auto" ${c.locale === "auto" ? "selected" : ""}>${escapeHtml(t("settings_lang_auto"))}</option>
          <option value="en" ${c.locale === "en" ? "selected" : ""}>${escapeHtml(t("settings_lang_en"))}</option>
          <option value="ja" ${c.locale === "ja" ? "selected" : ""}>${escapeHtml(t("settings_lang_ja"))}</option>
        </select>
      </div>

      <div class="settings-row">
        <label for="cfgYtAxis">${escapeHtml(t("setting_youtube_axis"))}</label>
        <button class="switch ${c.youtube_axis_enabled !== false ? "on" : ""}" id="cfgYtAxis" data-cfg-switch type="button" role="switch" aria-checked="${c.youtube_axis_enabled !== false}"></button>
      </div>

      ${canSwitchEngine ? `<div class="settings-row">
        <label for="cfgEngine">${escapeHtml(t("setting_audio_engine"))}</label>
        <select class="tb-pill-btn" id="cfgEngine">
          <option value="native" ${c.audio_engine === "native" ? "selected" : ""}>${escapeHtml(t("audio_engine_native"))}</option>
          <option value="webview" ${c.audio_engine === "webview" ? "selected" : ""}>${escapeHtml(t("audio_engine_webview"))}</option>
        </select>
      </div>` : ""}

      <section class="settings-audio" aria-labelledby="cfgOutputTitle">
        <div class="setup-settings-actions">
          <span class="tag-pill accent" id="cfgAudioProfileBadge" ${c.audio_profile ? "" : "hidden"}>${c.audio_profile ? escapeHtml(t(`setup_profile_${c.audio_profile}`)) : ""}</span>
          <button class="btn btn-sm" id="cfgAudioHardwareSetup" type="button">${escapeHtml(t("setup_open"))}</button>
        </div>
        <div class="output-now">
          <span id="cfgOutputTitle">${escapeHtml(t("output_current"))}</span>
          <div class="output-reading" role="status">
            <strong id="cfgOutputName"></strong>
            <span id="cfgOutputDetails"></span>
            <small id="cfgOutputHint"></small>
          </div>
        </div>
        <div class="settings-row audio-device-row">
          <label for="cfgAudioDevice">${escapeHtml(t("audio_device"))}</label>
          <div class="output-choice">
            <select class="tb-pill-btn" id="cfgAudioDevice">
              <option value="${escapeAttr(c.audio_output_device || "default")}">${escapeHtml(t(c.audio_output_device ? "output_saved" : "audio_device_default"))}</option>
            </select>
            <button type="button" class="tb-pill-btn" id="cfgRefreshAudio">${escapeHtml(t("output_refresh"))}</button>
          </div>
          <small id="cfgAudioError" role="status" hidden>${escapeHtml(t("output_load_failed"))}</small>
        </div>
        <div class="settings-row">
          <div>
            <label for="cfgBluetoothMusic">${escapeHtml(t("output_bluetooth_mode"))}</label>
            <small id="cfgBluetoothHint">${escapeHtml(t("output_bluetooth_mode_hint"))}</small>
          </div>
          <button class="switch ${c.bluetooth_music_mode !== false ? "on" : ""}" id="cfgBluetoothMusic" data-cfg-switch type="button" role="switch" aria-describedby="cfgBluetoothHint" aria-checked="${c.bluetooth_music_mode !== false}"></button>
        </div>
        <div class="settings-row">
          <div>
            <label for="cfgWasapiExclusive">${escapeHtml(t("wasapi_exclusive"))}</label>
            <small id="cfgExclusiveHint">${escapeHtml(t("wasapi_exclusive_desc"))}</small>
          </div>
          <button class="switch ${c.wasapi_exclusive ? "on" : ""}" id="cfgWasapiExclusive" data-cfg-switch type="button" role="switch" aria-describedby="cfgExclusiveHint" aria-checked="${Boolean(c.wasapi_exclusive)}"></button>
        </div>
      </section>

      <div class="settings-row">
        <label for="cfgVideoQuality">${escapeHtml(t("yt_quality"))}</label>
        <select class="tb-pill-btn" id="cfgVideoQuality">
          <option value="auto" ${videoQualityVal === "auto" ? "selected" : ""}>${escapeHtml(t("video_quality_auto"))}</option>
          <option value="2160p" ${videoQualityVal === "2160p" ? "selected" : ""}>${escapeHtml(t("video_quality_2160p"))}</option>
          <option value="1440p" ${videoQualityVal === "1440p" ? "selected" : ""}>${escapeHtml(t("video_quality_1440p"))}</option>
          <option value="1080p" ${videoQualityVal === "1080p" ? "selected" : ""}>${escapeHtml(t("video_quality_1080p"))}</option>
          <option value="720p" ${videoQualityVal === "720p" ? "selected" : ""}>${escapeHtml(t("video_quality_720p"))}</option>
        </select>
      </div>

      ${canSwitchEngine ? `<div class="settings-row">
        <label for="cfgVideoSyncNativeAudio">${escapeHtml(t("yt_synced_native"))}</label>
        <button class="switch ${syncNativeVal ? "on" : ""}" id="cfgVideoSyncNativeAudio" data-cfg-switch type="button" role="switch" aria-checked="${syncNativeVal}"></button>
      </div>` : ""}

      <div class="settings-row">
        <label for="cfgSbMusic">${escapeHtml(t("setting_sb_music"))}</label>
        <button class="switch ${c.sponsorblock_music_skip ? "on" : ""}" id="cfgSbMusic" data-cfg-switch type="button" role="switch" aria-checked="${Boolean(c.sponsorblock_music_skip)}"></button>
      </div>

      <div class="control-card">
        <div style="font-size:12.5px;font-weight:600">${t("setting_sb_video")}</div>
        <div class="chip-row">
          ${SB_VIDEO_CATS.map((cat) => `
            <button class="chip ${(c.sponsorblock_video_categories || []).includes(cat) ? "active" : ""}" data-sb-cat="${cat}" type="button">${escapeHtml(t(`sb_cat_${cat}`))}</button>
          `).join("")}
        </div>
      </div>

      <div class="settings-row">
        <label for="cfgDiscord">${escapeHtml(t("setting_discord"))}</label>
        <button class="switch ${c.discord_rpc_enabled ? "on" : ""}" id="cfgDiscord" data-cfg-switch type="button" role="switch" aria-checked="${Boolean(c.discord_rpc_enabled)}"></button>
      </div>

      <div class="settings-row">
        <label for="cfgTray">${escapeHtml(t("setting_tray"))}</label>
        <button class="switch ${c.tray_hibernate_webview ? "on" : ""}" id="cfgTray" data-cfg-switch type="button" role="switch" aria-checked="${Boolean(c.tray_hibernate_webview)}"></button>
      </div>

      <div class="settings-row">
        <label for="cfgShorts">${escapeHtml(t("setting_hide_shorts"))}</label>
        <button class="switch ${hideShortsVal ? "on" : ""}" id="cfgShorts" data-cfg-switch type="button" role="switch" aria-checked="${hideShortsVal}"></button>
      </div>

      <div class="settings-row">
        <div style="min-width:0">
          <label for="cfgWaveformFx" style="font-size:13px">${escapeHtml(t("setting_waveform_fx"))}</label>
          <div style="font-size:11px;color:var(--text-secondary);margin-top:2px">${escapeHtml(t("setting_waveform_fx_hint"))}</div>
        </div>
        <select class="tb-pill-btn" id="cfgWaveformFx">
          <option value="dynamic" ${waveformFxVal === "dynamic" ? "selected" : ""}>${escapeHtml(t("waveform_fx_dynamic"))}</option>
          <option value="subtle" ${waveformFxVal === "subtle" ? "selected" : ""}>${escapeHtml(t("waveform_fx_subtle"))}</option>
          <option value="off" ${waveformFxVal === "off" ? "selected" : ""}>${escapeHtml(t("waveform_fx_off"))}</option>
        </select>
      </div>

      <section class="control-card settings-sheetsage" aria-labelledby="cfgSheetSageTitle">
        <div class="control-card-head">
          <span id="cfgSheetSageTitle">${escapeHtml(t("settings_sheetsage_title"))}</span>
          <span class="tag-pill">${escapeHtml(t("settings_sheetsage_labs"))}</span>
        </div>
        ${sheetsageSwitches.map(([id, labelKey, on, hintKey]) => `
          <div class="settings-row">
            <div>
              <label for="${id}">${escapeHtml(t(labelKey))}</label>
              ${hintKey ? `<small id="${id}Hint">${escapeHtml(t(hintKey))}</small>` : ""}
            </div>
            <button class="switch ${on ? "on" : ""}" id="${id}" data-cfg-switch type="button" role="switch" ${hintKey ? `aria-describedby="${id}Hint"` : ""} aria-checked="${on}"></button>
          </div>
        `).join("")}
        <div class="settings-row">
          <div>
            <span id="cfgSheetSageStatus" role="status">${escapeHtml(t("settings_sheetsage_checking"))}</span>
            <small id="cfgSheetSageDetail"></small>
          </div>
          <button class="btn btn-sm hidden" id="cfgSheetSageEngine" type="button"></button>
        </div>
        <div class="settings-row">
          <label for="cfgSheetSageIdleUnload">${escapeHtml(t("setup_unload"))}</label>
          <select class="tb-pill-btn" id="cfgSheetSageIdleUnload">
            ${[0, 300, 900].map((seconds) => `<option value="${seconds}" ${(c.sheetsage?.idle_unload_secs ?? 300) === seconds ? "selected" : ""}>${escapeHtml(seconds ? t("setup_unload_minutes", { count: seconds / 60 }) : t("setup_unload_off"))}</option>`).join("")}
          </select>
        </div>
        <div class="setup-settings-actions">
          <button class="btn btn-sm" id="cfgSheetSageHardwareSetup" type="button">${escapeHtml(t("setup_open"))}</button>
        </div>
      </section>

      <div class="settings-row">
        <label for="cfgCacheMax">${escapeHtml(t("setting_cache_max"))}</label>
        <input class="text-input mono" id="cfgCacheMax" type="number" min="128" max="32768" value="${c.cache_max_mb || 2048}" style="max-width:120px">
      </div>

      <div class="control-card" id="settingsHiddenMount"></div>

      <div class="control-card settings-cache-card" id="settingsCacheMount">
        <div class="control-card-head">
          <span>${escapeHtml(t("settings_cache_section"))}</span>
          <span class="mono section-sub" id="settingsCacheSummary">…</span>
        </div>
        <div class="section-sub mono truncate" id="settingsCacheDir"></div>
        <div class="settings-cache-actions">
          <button class="btn btn-sm" id="cfgOpenCacheViewBtn" type="button">${escapeHtml(t("settings_cache_open"))}</button>
          <button class="btn btn-sm" id="cfgPurgeCacheBtn" type="button" style="color:var(--danger)">${escapeHtml(t("cache_clear"))}</button>
        </div>
      </div>

      <div class="settings-readonly-note">${escapeHtml(t("setting_config_toml_readonly_note"))}</div>

      <div class="settings-row">
        <label for="cfgInvidious">${escapeHtml(t("setting_invidious"))}</label>
        <input class="text-input mono settings-readonly-input" id="cfgInvidious" type="text" value="${escapeAttr(c.invidious_url || "")}" placeholder="config.toml" readonly style="max-width:260px">
      </div>

      <div class="settings-row">
        <label for="cfgYtdlp">${escapeHtml(t("setting_ytdlp"))}</label>
        <input class="text-input mono settings-readonly-input" id="cfgYtdlp" type="text" value="${escapeAttr(c.yt_dlp_path || "")}" placeholder="config.toml" readonly style="max-width:260px">
      </div>

      <div class="settings-row">
        <label for="cfgCookies">${escapeHtml(t("setting_cookies"))}</label>
        <input class="text-input mono settings-readonly-input" id="cfgCookies" type="text" value="${escapeAttr(c.cookies_path || "")}" placeholder="config.toml" readonly style="max-width:260px">
      </div>

      <details class="control-card" id="settingsSignalDisclosure">
        <summary class="playback-diag-summary">
          <span>${escapeHtml(t("playback_info_title"))} · ${escapeHtml(t("signal_path_title"))}</span>
        </summary>
        <div id="settingsSignalMount" style="padding-top:8px">
          ${renderSignalPathHtml(sp)}
          <div style="margin-top:8px">${renderLoudnessGridHtml(lm)}</div>
        </div>
      </details>

    `;

    let footer = modal.querySelector(".modal-footer, .settings-footer");
    if (!footer) {
      footer = document.createElement("div");
      footer.className = "modal-footer settings-footer";
      footer.style.cssText = "display:flex;justify-content:flex-end;flex-shrink:0;padding:12px 18px;border-top:1px solid var(--border-hairline)";
      body.after(footer);
    }
    footer.innerHTML = `<button class="btn btn-accent" id="cfgSaveBtn" type="button">${escapeHtml(t("save_settings"))}</button>`;

    const themeMount = body.querySelector("#settingsThemeStudio");
    if (themeMount && RYTM.themes && typeof RYTM.themes.renderThemeStudioGrid === "function") {
      settingsStudioCtrl = RYTM.themes.renderThemeStudioGrid(themeMount, {
        committedId: getCommittedTheme(),
        adaptiveTint: Boolean(c.album_art_adaptive_tint),
        ...getThemeStudioCustomOptions("settings"),
        onPreview: (id) => previewThemeVisual(id),
        onCommit: (id) => commitTheme(id, { persist: true }),
        onToggleTint: (on) => setAdaptiveTintEnabled(on, { persist: true }),
        onEscape: () => restoreCommittedThemeVisual()
      });
    } else if (themeMount) {
      themeMount.innerHTML = `<div class="theme-swatches">${getThemeCatalog().map((th) => `
        <button class="theme-card ${getCommittedTheme() === th.id ? "active" : ""}" data-set-theme="${escapeAttr(th.id)}" type="button">
          <strong>${escapeHtml(getThemeLabel(th.id))}</strong>
        </button>
      `).join("")}</div>`;
      themeMount.querySelectorAll("[data-set-theme]").forEach((btn) => {
        btn.addEventListener("click", () => {
          commitTheme(btn.dataset.setTheme, { persist: true });
          themeMount.querySelectorAll("[data-set-theme]").forEach((b) => b.classList.toggle("active", b === btn));
        });
      });
    }

    body.querySelectorAll(".switch[data-cfg-switch]").forEach((sw) => {
      const label = sw.labels?.[0] || body.querySelector(`label[for="${sw.id}"]`);
      sw.setAttribute("aria-label", label?.textContent.trim() || t("settings_title"));
      sw.addEventListener("click", () => {
        const nextOn = !sw.classList.contains("on");
        sw.classList.toggle("on", nextOn);
        sw.setAttribute("aria-checked", String(nextOn));
      });
    });

    body.querySelectorAll("[data-sb-cat]").forEach((chip) => {
      chip.addEventListener("click", () => chip.classList.toggle("active"));
    });

    body.querySelector("#cfgUiDensity")?.addEventListener("change", (e) => {
      const chosen = normalizeDensityId(e.target.value);
      if (RYTM.themes?.applyDensity) RYTM.themes.applyDensity(chosen);
      else document.documentElement.setAttribute("data-density", chosen);
    });

    const deviceSelect = body.querySelector("#cfgAudioDevice");
    body.querySelector("#cfgAudioHardwareSetup")?.addEventListener("click", openHardwareSetupModal);
    body.querySelector("#cfgSheetSageHardwareSetup")?.addEventListener("click", openHardwareSetupModal);
    body.querySelector("#cfgSheetSageIdleUnload")?.addEventListener("change", async (event) => {
      const select = event.target;
      const idle_unload_secs = Number(select.value);
      select.disabled = true;
      try {
        await queueSettingsWrite((config) => ({
          sheetsage: { ...config.sheetsage, idle_unload_secs }
        }));
      } catch (_) {
        select.value = String(state.config?.sheetsage?.idle_unload_secs ?? 300);
      } finally {
        select.disabled = false;
      }
    });
    const refreshSettingsCacheCard = async () => {
      const summaryEl = body.querySelector("#settingsCacheSummary");
      const dirEl = body.querySelector("#settingsCacheDir");
      if (!summaryEl || !summaryEl.isConnected) return;
      const cacheInfo = await RYTM.api.getCache().catch(() => null);
      if (!summaryEl.isConnected || !cacheInfo) return;
      state.cache = cacheInfo;
      const usedMb = ((cacheInfo.total_bytes || 0) / 1048576).toFixed(1);
      const maxMb = Math.max(1, Math.round((cacheInfo.max_bytes || 1048576) / 1048576));
      summaryEl.textContent = t("settings_cache_summary", {
        entries: cacheInfo.entry_count ?? 0,
        used: usedMb,
        limit: maxMb
      });
      if (dirEl) dirEl.textContent = cacheInfo.cache_dir ? `${t("cache_dir")}: ${cacheInfo.cache_dir}` : "";
    };
    refreshSettingsCacheCard();

    body.querySelector("#cfgOpenCacheViewBtn")?.addEventListener("click", () => {
      closeSettingsModal();
      if (state.axis !== "music") switchAxis("music");
      navigateView("cache");
    });

    body.querySelector("#cfgPurgeCacheBtn")?.addEventListener("click", async () => {
      try {
        state.cache = await RYTM.api.clearCache();
        showToast("info", t("cache_cleared"));
        await refreshSettingsCacheCard();
        if (state.view === "cache") loadAndRenderCache();
      } catch (err) {
        showToast("error", err?.message || String(err));
      }
    });

    const renderSheetSageEngine = () => {
      const line = body.querySelector("#cfgSheetSageStatus");
      const engine = body.querySelector("#cfgSheetSageEngine");
      if (!line || !engine) return;
      const status = state.sheetsageStatus;
      let activity = "";
      if (status?.installed) {
        if (status.busy) activity = t("settings_sheetsage_busy");
        else activity = status.running ? t("settings_sheetsage_running") : t("settings_sheetsage_stopped");
      }
      line.textContent = status
        ? [t(status.installed ? "settings_sheetsage_installed" : "settings_sheetsage_missing"), activity, status.device, status.license]
          .filter(Boolean).join(" · ")
        : t("settings_sheetsage_unavailable");
      const detail = body.querySelector("#cfgSheetSageDetail");
      if (detail) detail.textContent = status?.error || (status && !status.installed ? status.install_hint || "" : "");
      engine.textContent = status?.running ? t("settings_sheetsage_stop") : t("settings_sheetsage_start");
      engine.classList.toggle("hidden", !status?.installed || (status.running && !status.managed_by_app));
    };

    body.querySelector("#cfgSheetSageEngine")?.addEventListener("click", async (e) => {
      const button = e.currentTarget;
      const stopping = Boolean(state.sheetsageStatus?.running);
      button.disabled = true;
      try {
        state.sheetsageStatus = await (stopping ? RYTM.api.stopSheetSage() : RYTM.api.startSheetSage());
        pushSheetSageState();
        if (!stopping && !state.sheetsageStatus?.running) {
          setTimeout(() => refreshSheetSageStatus().then(renderSheetSageEngine), 3000);
        }
      } catch (err) {
        showToast("error", err?.message || String(err));
      }
      button.disabled = false;
      renderSheetSageEngine();
    });
    refreshSheetSageStatus().then(renderSheetSageEngine);

    const save = footer.querySelector("#cfgSaveBtn");
    save.addEventListener("click", async () => {
      const selectedDevice = deviceSelect.value === "default" ? null : deviceSelect.value || c.audio_output_device || null;
      const wasapiExcl = Boolean(body.querySelector("#cfgWasapiExclusive")?.classList.contains("on"));
      const patch = {
        theme: getCommittedTheme(),
        glass_mode: normalizeGlassMode(body.querySelector("#cfgGlassMode")?.value),
        ui_density: normalizeDensityId(body.querySelector("#cfgUiDensity")?.value || state.config?.ui_density),
        album_art_adaptive_tint: Boolean(state.config?.album_art_adaptive_tint),
        custom_theme: settingsStudioCtrl?.getCustomTheme?.() || state.config?.custom_theme,
        locale: body.querySelector("#cfgLocale").value,
        youtube_axis_enabled: body.querySelector("#cfgYtAxis").classList.contains("on"),
        audio_output_device: selectedDevice,
        wasapi_exclusive: wasapiExcl,
        bluetooth_music_mode: body.querySelector("#cfgBluetoothMusic").classList.contains("on"),
        video_preferred_quality: body.querySelector("#cfgVideoQuality").value || "1080p",
        ...(canSwitchEngine ? {
          audio_engine: body.querySelector("#cfgEngine").value,
          video_sync_native_audio: body.querySelector("#cfgVideoSyncNativeAudio").classList.contains("on")
        } : {}),
        sponsorblock_music_skip: body.querySelector("#cfgSbMusic").classList.contains("on"),
        sponsorblock_video_categories: Array.from(body.querySelectorAll("[data-sb-cat].active")).map((b) => b.dataset.sbCat),
        discord_rpc_enabled: body.querySelector("#cfgDiscord").classList.contains("on"),
        tray_hibernate_webview: body.querySelector("#cfgTray").classList.contains("on"),
        hide_shorts: body.querySelector("#cfgShorts").classList.contains("on"),
        waveform_fx_mode: normalizeWaveformFxMode(body.querySelector("#cfgWaveformFx")?.value || state.config?.waveform_fx_mode),
        sheetsage: {
          enabled: Boolean(body.querySelector("#cfgSheetSage")?.classList.contains("on")),
          auto_switch_no_lyrics: Boolean(body.querySelector("#cfgSheetSageAutoSwitch")?.classList.contains("on")),
          prefetch_next: Boolean(body.querySelector("#cfgSheetSagePrefetch")?.classList.contains("on"))
        },
        auto_check_updates: body.querySelector("#cfgAutoCheckUpdates")?.classList.contains("on") ?? (state.config?.auto_check_updates !== false),
        update_include_prereleases: body.querySelector("#cfgUpdatePrereleases")?.classList.contains("on") ?? (state.config?.update_include_prereleases !== false),
        cache_max_mb: Math.max(128, Number(body.querySelector("#cfgCacheMax").value) || 2048)
      };

      save.disabled = true;
      let saved = null;
      try {
        saved = await queueSettingsWrite((config) => ({
          ...patch,
          sheetsage: { ...config.sheetsage, ...patch.sheetsage }
        }));
      } catch (_) {
        save.disabled = false;
        return;
      }
      const effective = saved || { ...state.config, ...patch };
      state.config = effective;
      document.documentElement.dataset.glassMode = normalizeGlassMode(effective.glass_mode);
      commitTheme(effective.theme, { persist: false });
      applyCurrentCustomTheme(effective.custom_theme);
      applyDensitySetting(effective.ui_density, { persist: false });
      setAdaptiveTintEnabled(effective.album_art_adaptive_tint, { persist: false });
      syncWaveformReactiveLoop();
      const prevLocale = RYTM.i18n.getLocale();
      RYTM.i18n.setLocale(effective.locale);
      RYTM.youtubeAxis.setConfig(effective);
      syncAxisVisibility();
      updateLangButton();
      syncChordPanel();
      if (RYTM.i18n.getLocale() !== prevLocale) {
        if (state.axis === "youtube") {
          RYTM.youtubeAxis.refreshShellI18n?.();
        } else {
          navigateView(state.view);
        }
      }
      showToast("info", RYTM.i18n.t("settings_saved"));
      closeSettingsModal();
    });

    renderSettingsAccountSection();
    renderSettingsUpdateSection();
    renderHiddenSettings();
    loadHiddenTracks();
    openModal(modal);
    refreshOutputSettings = RYTM.audioOutput.mount(body);
    refreshOutputSettings(state.snapshot, sp, isBrowserAudioMode(state.snapshot));

    if (modalOpts.focusUpdates) {
      requestAnimationFrame(() => {
        document.getElementById("settingsUpdateMount")?.scrollIntoView({ behavior: "smooth", block: "start" });
      });
    }
    if (modalOpts.focusHidden) {
      requestAnimationFrame(() => {
        document.getElementById("settingsHiddenMount")?.scrollIntoView({ behavior: "smooth", block: "start" });
      });
    }

    if (modalOpts.triggerUpdateCheck) {
      runUpdateCheck({ interactive: true });
    } else if (!updateCheckInFlight) {
      RYTM.api.getUpdateStatus().then((status) => {
        if (!status || typeof status !== "object") return;
        state.updateStatus = status;
        renderUpdateBadge();
        if (modal.classList.contains("open")) {
          renderSettingsUpdateSection();
          if (status.state === "downloading" || status.state === "verifying") {
            startUpdatePolling();
          }
        }
      }).catch(() => {});
    }
  }

  function openShortcutsModal() {
    const modal = document.getElementById("shortcutsModal");
    const body = document.getElementById("shortcutsBody");
    if (!modal || !body) return;
    const t = RYTM.i18n.t;
    const youtubeRows = state.axis === "youtube" && RYTM.youtubeAxis?.shortcutRows ? [
      ...RYTM.youtubeAxis.shortcutRows(),
      [t("shortcut_handoff_music"), "Shift+M"],
      [t("shortcut_talk_translate"), "Ctrl+Shift+L"],
      [t("shortcut_queue"), "Q"],
      [t("yt_key_search"), "/"],
      [t("shortcut_cmd_palette"), "Ctrl+K"],
      [t("shortcut_ai_copilot"), "Ctrl+J"],
      [t("shortcut_share_time"), "Ctrl+Shift+C"],
      [t("shortcut_help"), "?"],
      [t("shortcut_close"), "Esc"]
    ] : null;
    const rows = youtubeRows || [
      [t("shortcut_cmd_palette"), "Ctrl+K / /"],
      [t("shortcut_ai_copilot"), "Ctrl+J"],
      [t("shortcut_play_pause"), "Space"],
      [t("shortcut_music_skip"), "Shift+P / Shift+N"],
      [t("shortcut_mute"), "M"],
      [t("shortcut_seek"), "← / → / 0 / Home"],
      [tx("playback_speed", "Playback speed", "再生速度"), "< / >"],
      [t("shortcut_handoff_music"), "Shift+M"],
      [t("shortcut_handoff_youtube"), "V"],
      [t("shortcut_cinema_transport"), "J / L / K / M"],
      [t("shortcut_cinema_view"), "F / C / 0-9"],
      [t("shortcut_talk_translate"), "Ctrl+Shift+L"],
      [t("shortcut_stage"), "L"],
      [t("shortcut_eq"), "E"],
      [t("shortcut_queue"), "Q"],
      [t("queue_search"), "Ctrl+F"],
      [t("shortcut_queue_reorder"), "Alt+↑ / Alt+↓"],
      [t("shortcut_share_time"), "Ctrl+Shift+C"],
      [t("shortcut_music_fullscreen"), "F"],
      [t("shortcut_mini"), "Shift+F"],
      [t("shortcut_help"), "?"],
      [t("shortcut_close"), "Esc"]
    ];
    body.innerHTML = `<div class="shortcut-grid">${rows.map(([label, key]) => `
      <div class="shortcut-row"><span>${escapeHtml(label)}</span><span class="kbd-chip">${escapeHtml(key)}</span></div>
    `).join("")}</div>`;
    openModal(modal);
  }

  // =========================================================================
  // Actions & Playback Helpers
  // =========================================================================
  async function toggleAppFullscreen() {
    const root = document.documentElement;
    const fullscreen = document.fullscreenElement || document.webkitFullscreenElement || document.webkitCurrentFullScreenElement;
    const target = fullscreen ? document : root;
    const toggle = fullscreen
      ? document.exitFullscreen || document.webkitExitFullscreen || document.webkitCancelFullScreen
      : root.requestFullscreen || root.webkitRequestFullscreen || root.webkitRequestFullScreen;
    if (toggle) {
      try {
        await toggle.call(target);
        return;
      } catch (_) {}
    }
    showToast("error", RYTM.i18n.t("fullscreen_unavailable"));
  }

  async function copyPlaybackLink() {
    const t = RYTM.i18n.t;
    const cinema = state.axis === "youtube";
    const video = cinema ? RYTM.youtubeAxis?.currentVideo : null;
    const track = cinema ? null : state.snapshot?.current_track;
    const id = video?.id ?? track?.id;
    if (track?.source === "local" || !/^[A-Za-z0-9_-]{11}$/.test(id ?? "")) {
      showToast("info", t("share_time_no_media"));
      return;
    }

    const pos = cinema ? RYTM.youtubeAxis.getCurrentPositionMs() : getInterpolatedPosMs();
    const seconds = Math.floor(Math.max(0, Number.isFinite(pos) ? pos : 0) / 1000);
    const live = cinema && Boolean(RYTM.youtubeAxis.videoMeta?.is_live || video.is_live || video.live);
    const url = cinema
      ? `https://youtu.be/${id}${live ? "" : `?t=${seconds}s`}`
      : `https://music.youtube.com/watch?v=${id}&t=${seconds}s`;
    try {
      if (typeof navigator.clipboard?.writeText === "function") {
        await navigator.clipboard.writeText(url);
      } else {
        const input = document.createElement("textarea");
        const focus = document.activeElement;
        input.value = url;
        input.readOnly = true;
        input.style.cssText = "position:fixed;opacity:0";
        document.body.append(input);
        try {
          input.select();
          if (!document.execCommand("copy")) throw new Error("Copy failed");
        } finally {
          input.remove();
          focus?.focus();
        }
      }
      showToast("info", t(live || !seconds ? "share_time_copied" : "share_time_copied_at", { time: fmtTime(seconds * 1000) }));
    } catch (_) {
      showToast("error", t("share_time_failed"));
    }
  }

  function openLyricsPlayerForTrack(track) {
    if (state.view !== "stage") {
      navigateView("stage");
    } else {
      updateStageMeta();
    }
    if (track) loadTrackLyrics(track);
  }

  async function playQueueTracks(tracks, { openLyrics = true } = {}) {
    if (!Array.isArray(tracks) || !tracks.length) return null;
    return startMusic(tracks[0], openLyrics, async () => {
      await RYTM.api.updateQueue({ tracks, play_now: true });
      return RYTM.api.getPlayerState();
    });
  }

  async function startMusic(first, openLyrics, start) {
    let snap = null;
    let moved = false;
    try {
      hideAndDetachCornerMini({ pauseIfPlaying: true });
      beginAxisMove("music");
      moved = true;
      if (openLyrics) {
        openLyricsPlayerForTrack(first);
      }
      snap = await changeMusicTrack(start);
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_playback"));
      return null;
    } finally {
      if (moved) finishAxisMove(snap?.axis_revision);
    }
    if (snap) applySnapshot(snap);
    if (openLyrics && snap?.current_track) {
      loadTrackLyrics(snap.current_track);
    }
    return snap;
  }

  async function playTrack(track, { openLyrics = true, queueIndex, revision } = {}) {
    if (!track) return;
    const jump = Number.isInteger(queueIndex);
    if (jump && state.snapshot?.queue?.revision !== revision) {
      reportQueueEditError(new Error("queue_changed"));
      return;
    }
    hideAndDetachCornerMini({ pauseIfPlaying: true });
    beginAxisMove("music");
    if (openLyrics && !jump) openLyricsPlayerForTrack(track);
    let snap = null;
    try {
      snap = await changeMusicTrack(() => jump
        ? RYTM.api.playQueueIndex(queueIndex, revision)
        : RYTM.api.play({ track, axis: "music" })
      ).catch((err) => {
        if (jump) reportQueueEditError(err);
        else showToast("error", err.message || RYTM.i18n.t("err_playback"));
        return null;
      });
    } finally {
      finishAxisMove(snap?.axis_revision);
    }
    if (openLyrics && jump && snap?.current_track) openLyricsPlayerForTrack(snap.current_track);
    if (snap) applySnapshot(snap);
    if (openLyrics && snap?.current_track) {
      loadTrackLyrics(snap.current_track);
    }
  }

  async function togglePlayPause() {
    if (!state.snapshot || !state.snapshot.current_track) {
      const lead = visibleRecommendations(state.homeData?.quick_picks)[0];
      if (lead) {
        await playTrack(lead);
        return;
      }
      const isJa = RYTM.i18n?.getLocale?.() === "ja";
      showToast("info", isJa ? "再生中の曲を選択してください" : "Play or select a track first");
      return;
    }
    try {
      const session = browserAudio.session;
      if (session?.failed) {
        await retryBrowserAudio(session);
        return;
      }
      const playing = isPlayingSnapshot(state.snapshot);
      if (playing) await syncBrowserPosition(session, true);
      const snap = await (playing ? RYTM.api.pause() : RYTM.api.resume());
      if (snap) applySnapshot(snap);
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_playback"));
    }
  }

  async function seekTo(ms) {
    try {
      const snap = await RYTM.api.seek(ms);
      if (snap && !isBrowserAudioMode(snap)) applySnapshot(snap);
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_playback"));
    }
  }

  function wireBrowserSeek() {
    const seek = RYTM.api.seek.bind(RYTM.api);
    RYTM.api.seek = (ms) => {
      const session = browserAudio.session;
      const clamped = Math.max(0, Math.round(Number(ms) || 0));
      if (state.axis !== "music" || !session) return seek(clamped);
      const seq = ++seekSeq;
      session.seekPending = true;
      setBrowserPosition(session, clamped);
      updateProgressTick();

      const request = transportQueue.then(async () => {
        if (seq !== seekSeq || browserAudio.session !== session) return null;
        try {
          if (browserAudio.syncRequest) await browserAudio.syncRequest;
          if (seq !== seekSeq || browserAudio.session !== session) return null;
          const snap = await seek(clamped);
          if (seq !== seekSeq || browserAudio.session !== session) return null;
          if (snap) applySnapshot(snap);
          return snap;
        } finally {
          if (seq === seekSeq && browserAudio.session === session) {
            session.seekPending = false;
            syncBrowserPosition(session, true);
          }
        }
      });
      transportQueue = request.catch(() => {});
      return request;
    };
  }

  async function movePlayback(direction) {
    const seq = ++transportSeq;
    const request = transportQueue.then(async () => {
      const snap = await changeMusicTrack(() => RYTM.api[direction]());
      if (snap && seq === transportSeq) applySnapshot(snap);
    });
    transportQueue = request.catch(() => {});
    try {
      await request;
    } catch (err) {
      if (seq === transportSeq) showToast("error", err?.message || RYTM.i18n.t("err_playback"));
    }
  }

  async function startSmartRadio(track) {
    const snap = await startMusic(track, true, () => RYTM.api.startRadio(track));
    if (snap) showToast("info", RYTM.i18n.t("toast_smart_radio_seeded", { title: track.title }));
  }

  function withKnownDuration(track) {
    const duration = musicDurations.get(track.id);
    return !track.duration_ms && duration ? { ...track, duration_ms: duration } : track;
  }

  function getMusicDurationMs() {
    const track = state.snapshot?.current_track;
    return track ? (state.snapshot.duration_ms || withKnownDuration(track).duration_ms || 0) : 0;
  }

  function trackDurationLabel(tr) {
    const duration = tr && withKnownDuration(tr).duration_ms;
    return duration >= 1000 ? fmtTime(duration) : "—";
  }

  function markTrackListLikedState(list, trackId, liked) {
    if (!Array.isArray(list)) return;
    for (const item of list) {
      const tr = item && item.track ? item.track : item;
      if (tr && tr.id === trackId) tr.is_liked = liked;
    }
  }

  const likedCache = {
    set: null,
    rev: 0,
    builtRev: -1,
    likedRef: null,
    likedLen: -1,
    likedFirst: null,
    likedLast: null,
    homeRef: null,
    homeQuickRef: null,
    homeQuickLen: -1,
    homeSecLen: -1,
    chartsRef: null,
    chartsTopRef: null,
    chartsTopLen: -1,
    chartsVidRef: null,
    chartsVidLen: -1,
    histRef: null,
    histLen: -1
  };

  function invalidateLikedCache() {
    likedCache.rev += 1;
    likedCache.set = null;
  }

  function getLikedIdsSet() {
    const likedRef = state.likedTracks || null;
    const likedLen = Array.isArray(likedRef) ? likedRef.length : -1;
    const likedFirst = likedLen > 0 ? likedRef[0] : null;
    const likedLast = likedLen > 0 ? likedRef[likedLen - 1] : null;
    const homeRef = state.homeData || null;
    const homeQuickRef = homeRef?.quick_picks || null;
    const homeQuickLen = Array.isArray(homeQuickRef) ? homeQuickRef.length : -1;
    const homeSecLen = Array.isArray(homeRef?.sections) ? homeRef.sections.length : -1;
    const chartsRef = state.chartsData || null;
    const chartsTopRef = chartsRef?.top_tracks || null;
    const chartsTopLen = Array.isArray(chartsTopRef) ? chartsTopRef.length : -1;
    const chartsVidRef = chartsRef?.trending_videos || null;
    const chartsVidLen = Array.isArray(chartsVidRef) ? chartsVidRef.length : -1;
    const histRef = state.historyTracks || null;
    const histLen = Array.isArray(histRef) ? histRef.length : -1;

    if (
      likedCache.set
      && likedCache.builtRev === likedCache.rev
      && likedCache.likedRef === likedRef
      && likedCache.likedLen === likedLen
      && likedCache.likedFirst === likedFirst
      && likedCache.likedLast === likedLast
      && likedCache.homeRef === homeRef
      && likedCache.homeQuickRef === homeQuickRef
      && likedCache.homeQuickLen === homeQuickLen
      && likedCache.homeSecLen === homeSecLen
      && likedCache.chartsRef === chartsRef
      && likedCache.chartsTopRef === chartsTopRef
      && likedCache.chartsTopLen === chartsTopLen
      && likedCache.chartsVidRef === chartsVidRef
      && likedCache.chartsVidLen === chartsVidLen
      && likedCache.histRef === histRef
      && likedCache.histLen === histLen
    ) {
      return likedCache.set;
    }

    const set = new Set();
    if (Array.isArray(likedRef)) {
      for (let i = 0; i < likedRef.length; i++) {
        const t = likedRef[i];
        if (t && t.id) set.add(t.id);
      }
    }
    const collectLiked = (arr) => {
      if (!Array.isArray(arr)) return;
      for (let i = 0; i < arr.length; i++) {
        const t = arr[i];
        if (t && t.id && t.is_liked) set.add(t.id);
      }
    };
    collectLiked(homeQuickRef);
    if (Array.isArray(homeRef?.sections)) {
      for (let i = 0; i < homeRef.sections.length; i++) {
        collectLiked(homeRef.sections[i]?.items);
      }
    }
    collectLiked(chartsTopRef);
    collectLiked(chartsVidRef);
    collectLiked(histRef);

    likedCache.set = set;
    likedCache.builtRev = likedCache.rev;
    likedCache.likedRef = likedRef;
    likedCache.likedLen = likedLen;
    likedCache.likedFirst = likedFirst;
    likedCache.likedLast = likedLast;
    likedCache.homeRef = homeRef;
    likedCache.homeQuickRef = homeQuickRef;
    likedCache.homeQuickLen = homeQuickLen;
    likedCache.homeSecLen = homeSecLen;
    likedCache.chartsRef = chartsRef;
    likedCache.chartsTopRef = chartsTopRef;
    likedCache.chartsTopLen = chartsTopLen;
    likedCache.chartsVidRef = chartsVidRef;
    likedCache.chartsVidLen = chartsVidLen;
    likedCache.histRef = histRef;
    likedCache.histLen = histLen;
    return set;
  }

  function isTrackLiked(trackId) {
    if (!trackId) return false;
    if (state.snapshot?.current_track?.id === trackId && state.snapshot.current_track.is_liked) return true;
    if (state.snapshot?.current_video?.id === trackId && state.snapshot.current_video.is_liked) return true;
    return getLikedIdsSet().has(trackId);
  }

  function syncLikeButtonsForTrack(trackId, liked, trackObj = null) {
    if (!trackId) return;
    const flag = Boolean(liked);
    if (state.snapshot?.current_track?.id === trackId) {
      state.snapshot.current_track.is_liked = flag;
    }
    if (state.snapshot?.current_video?.id === trackId) {
      state.snapshot.current_video.is_liked = flag;
    }
    if (RYTM.youtubeAxis?.currentVideo?.id === trackId) {
      RYTM.youtubeAxis.currentVideo.is_liked = flag;
    }
    markTrackListLikedState(state.snapshot?.queue?.items, trackId, flag);
    markTrackListLikedState(state.homeData?.quick_picks, trackId, flag);
    for (const sec of state.homeData?.sections || []) {
      markTrackListLikedState(sec?.items, trackId, flag);
    }
    markTrackListLikedState(state.chartsData?.top_tracks, trackId, flag);
    markTrackListLikedState(state.chartsData?.trending_videos, trackId, flag);
    markTrackListLikedState(state.historyTracks, trackId, flag);
    for (const pl of state.playlists || []) {
      markTrackListLikedState(pl?.tracks, trackId, flag);
    }
    markTrackListLikedState(state.cloudLiked, trackId, flag);
    markTrackListLikedState(state.cloudHistory, trackId, flag);
    markTrackListLikedState(state.activeCloudPlaylist?.tracks, trackId, flag);
    markTrackListLikedState(RYTM.discoverView?.feed?.tracks, trackId, flag);
    markTrackListLikedState(RYTM.discoverView?.activeMix?.tracks, trackId, flag);

    if (flag) {
      const existing = (state.likedTracks || []).find((t) => t && t.id === trackId);
      if (existing) {
        existing.is_liked = true;
      } else if (trackObj) {
        state.likedTracks = [{ ...trackObj, is_liked: true }, ...(state.likedTracks || [])];
      }
    } else {
      state.likedTracks = (state.likedTracks || []).filter((t) => t && t.id !== trackId);
    }
    invalidateLikedCache();

    const badge = document.getElementById("likedCountBadge");
    if (badge) badge.textContent = String((state.likedTracks || []).length);

    document.querySelectorAll(`[data-row-like="${CSS.escape(trackId)}"]`).forEach((btn) => {
      btn.classList.toggle("active", flag);
      btn.style.color = flag ? "var(--danger)" : "";
      btn.setAttribute("aria-pressed", flag ? "true" : "false");
    });

    syncDockUI();
    syncMiniPlayerFromSnapshot(state.snapshot);
    if (state.view === "stage") updateStageMeta();
    if (state.view === "liked") loadAndRenderLiked();
  }

  async function toggleLikeTrack(track) {
    const isJa = RYTM.i18n?.getLocale?.() === "ja";
    if (!track || !track.id) {
      showToast("info", isJa ? "再生中の曲を選択してください" : "Play or select a track first");
      return;
    }
    try {
      const res = await RYTM.api.toggleLike(track);
      if (res && typeof res.liked === "boolean") {
        track.is_liked = res.liked;
        syncLikeButtonsForTrack(track.id, res.liked, track);
        showToast(
          res.liked ? "success" : "info",
          isJa
            ? (res.liked ? "高評価に追加しました" : "高評価を解除しました")
            : (res.liked ? "Added to Liked Songs" : "Removed from Liked Songs")
        );
      }
    } catch (err) {
      showToast("error", err?.message || (isJa ? "高評価の更新に失敗しました" : "Failed to update liked state"));
    }
  }

  async function clearQueueAction() {
    try {
      const nextQueue = await changeMusicTrack(() => RYTM.api.clearQueue());
      if (!nextQueue || !state.snapshot) return;
      if (!nextQueue.items.length && state.axis === "music") {
        applySnapshot({
          ...state.snapshot, queue: nextQueue, current_track: null,
          status: "idle", position_ms: 0, duration_ms: 0, buffered_ms: 0, next_track_id: null
        });
      } else {
        state.snapshot.queue = nextQueue;
        syncQueueUI();
      }
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_clear_queue"));
    }
  }

  function triggerHibernate() {
    const sent = RYTM.api.ipc("hibernate");
    if (!sent) showToast("info", RYTM.i18n.t("titlebar_hibernate_note"));
    return sent;
  }

  function updateLangButton() {
    const btn = document.getElementById("langQuickBtn");
    if (btn) btn.textContent = RYTM.i18n.getLocale().toUpperCase();
  }

  // =========================================================================
  // Track Templates & Binding
  // =========================================================================
  function trackLabel(track) {
    return track.artist ? `${track.title} - ${track.artist}` : track.title;
  }

  function trackMoreButton() {
    const label = escapeAttr(tx("common_more_actions", "More actions", "その他の操作"));
    return `<button class="tb-icon-btn track-more-btn" data-track-more type="button" aria-haspopup="menu" aria-expanded="false" aria-label="${label}" title="${label}">${RYTM.rowIcons.more}</button>`;
  }

  let queueEditToast = null;

  function reportQueueEditError(err) {
    if (err?.message?.includes("queue_changed")) showToast("info", RYTM.i18n.t("queue_changed"));
    else showToast("error", err?.message || RYTM.i18n.t("err_playback"));
  }

  // A newer state event may already have moved playback forward at the same queue revision.
  function acceptQueueEdit(queue) {
    const current = state.snapshot?.queue;
    if (!state.snapshot || !Array.isArray(queue?.items)) return false;
    if (Number.isSafeInteger(current?.revision) && Number.isSafeInteger(queue.revision)) {
      if (current.revision > queue.revision) return false;
      if (current.revision === queue.revision && current !== queue) return true;
    }
    state.snapshot.queue = queue;
    syncQueueUI();
    return true;
  }

  async function removeQueueSong(queue, index) {
    const { revision, current_index } = queue;
    const track = queue.items[index];
    if (!track || revision !== state.snapshot?.queue?.revision) throw new Error("queue_changed");
    const remove = () => RYTM.api.removeQueueIndex(index, revision);
    const current = index === current_index && state.axis === "music";
    const result = current ? await changeMusicTrack(remove) : await remove();
    if (!acceptQueueEdit(result)) return null;

    const receipt = result.revision;
    const t = RYTM.i18n.t;
    queueEditToast?.dismiss();
    const undo = Number.isSafeInteger(revision) && receipt === revision + 1 ? {
      label: t("queue_undo"),
      run: async () => {
        if (state.snapshot?.queue?.revision !== receipt) {
          showToast("info", t("queue_undo_stale"));
          return;
        }
        try {
          const restored = await RYTM.api.undoQueueRemoval(receipt);
          if (acceptQueueEdit(restored)) showToast("info", `${t("queue_restored")} · ${track.title}`);
        } catch (err) {
          reportQueueEditError(err);
        }
      }
    } : null;
    queueEditToast = showToast("info", `${t("queue_removed")} · ${track.title}`, undo);
    if (current && RYTM.api.getPlayerState) {
      const seq = snapshotSeq;
      const snap = await RYTM.api.getPlayerState().catch(() => null);
      if (snap && snapshotSeq === seq && snap.queue?.revision === state.snapshot?.queue?.revision) applySnapshot(snap);
    }
    return result;
  }

  // place "next" plays right after the current track; "end" joins the back of the queue.
  async function addTrackToQueue(track, place) {
    if (!track) return;
    const known = withKnownDuration(track);
    try {
      let result;
      if (place !== "next") result = await RYTM.api.updateQueue({ tracks: [known] });
      else if (typeof RYTM.api.playNext === "function") result = await RYTM.api.playNext(known);
      else result = await postJson("/api/queue/play-next", { track: known });
      if (result?.queue && result.status) applySnapshot(result);
      else if (!acceptQueueEdit(result?.queue || result)) return;
      const revision = (result?.queue || result)?.revision;
      const t = RYTM.i18n.t;
      // With shuffle on the server mixes an added track into the unplayed rest, so "end" would promise an order.
      const message = place === "next"
        ? t("queue_play_next_toast")
        : t(state.snapshot?.queue?.shuffle ? "queue_added_shuffle_toast" : "queue_added_toast");
      const index = addedQueueIndex(track, place);
      queueEditToast?.dismiss();
      queueEditToast = showToast("info", `${message} · ${track.title}`, index >= 0
        ? { label: t("queue_undo"), run: () => undoQueueAdd(track, place, revision, index) }
        : null);
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_playback"));
    }
  }

  // Where an add from this page still sits, or -1 once playback or another edit has moved the queue on.
  function addedQueueIndex(track, place) {
    const q = state.snapshot?.queue;
    const items = q?.items || [];
    const current = Number.isInteger(q?.current_index) ? q.current_index : -1;
    const index = place === "next" ? current + 1 : items.length - 1;
    return index !== current && items[index]?.id === track.id ? index : -1;
  }

  async function undoQueueAdd(track, place, revision, index) {
    if (state.snapshot?.queue?.revision !== revision || addedQueueIndex(track, place) !== index) {
      showToast("info", RYTM.i18n.t("queue_undo_stale"));
      return;
    }
    try {
      const nextQueue = await RYTM.api.removeQueueIndex(index, revision);
      if (acceptQueueEdit(nextQueue)) showToast("info", `${RYTM.i18n.t("queue_undo_done")} · ${track.title}`);
    } catch (err) {
      reportQueueEditError(err);
    }
  }

  function openActionDialog(title, content, onSubmit, trigger = document.activeElement) {
    const isDestructive = Boolean(onSubmit?.destructive);
    const dialog = document.createElement("dialog");
    dialog.id = "actionDialogModal";
    dialog.className = "modal-card";
    if (isDestructive) dialog.dataset.destructiveDialog = "true";
    dialog.setAttribute("aria-labelledby", "trackActionDialogTitle");
    dialog.style.cssText = "margin:auto;color:var(--text-primary);width:min(420px,90vw)";
    dialog.innerHTML = `
      <div class="modal-header"><strong id="trackActionDialogTitle">${escapeHtml(title)}</strong></div>
      <form class="modal-body">
        ${content}
        <div class="inline-error-banner hidden" role="alert" data-dialog-error hidden></div>
        <div class="chip-row" style="justify-content:flex-end">
          <button type="button" class="btn" data-dialog-cancel>${escapeHtml(tx("cancel", "Cancel", "キャンセル"))}</button>
          <button type="submit" id="actionDialogOk" class="btn btn-accent${isDestructive ? " btn-danger" : ""}">${escapeHtml(onSubmit.label)}</button>
        </div>
      </form>`;
    dialog.querySelector("[data-dialog-cancel]").addEventListener("click", () => dialog.close());
    const okBtn = dialog.querySelector("#actionDialogOk");
    if (isDestructive && okBtn) {
      okBtn.addEventListener("click", (e) => {
        if (e && e.isTrusted === false) {
          e.preventDefault();
          e.stopPropagation();
        }
      });
    }
    dialog.addEventListener("close", () => {
      dialog.remove();
      if (trigger?.isConnected) trigger.focus();
      else if (state.view === "playlists") document.getElementById("newPlName")?.focus();
    }, { once: true });
    dialog.querySelector("form").addEventListener("submit", async (e) => {
      e.preventDefault();
      if (isDestructive && e.isTrusted === false) return;
      const submit = e.submitter || dialog.querySelector('[type="submit"]');
      if (submit.disabled) return;
      submit.disabled = true;
      const cancel = dialog.querySelector("[data-dialog-cancel]");
      const error = dialog.querySelector("[data-dialog-error]");
      error.hidden = true;
      error.classList.add("hidden");
      cancel.disabled = true;
      const preventCancel = (event) => event.preventDefault();
      dialog.addEventListener("cancel", preventCancel);
      try {
        await onSubmit.action(new FormData(e.currentTarget));
        dialog.close();
      } catch (err) {
        error.textContent = err?.message || String(err);
        error.hidden = false;
        error.classList.remove("hidden");
      } finally {
        submit.disabled = false;
        cancel.disabled = false;
        dialog.removeEventListener("cancel", preventCancel);
      }
    });
    document.body.appendChild(dialog);
    dialog.showModal();
  }

  async function openPlaylistPicker(track, trigger) {
    try {
      const result = await RYTM.api.getPlaylists();
      state.playlists = result.playlists || [];
      const playlists = state.playlists.slice();
      const hasPlaylists = playlists.length > 0;
      const pickerLabel = tx("queue_add_to_playlist", "Add to Playlist…", "プレイリストに追加…");
      const nameLabel = RYTM.i18n.t("playlist_name_placeholder");
      const newPlaylist = `
        <label for="pickerPlaylistName">${escapeHtml(nameLabel)}</label>
        <input class="text-input" id="pickerPlaylistName" name="name" required autofocus>`;
      const picker = `
        <label for="pickerPlaylistId">${escapeHtml(tx("choose_playlist", "Choose a playlist", "プレイリストを選択"))}</label>
        <select class="text-input" id="pickerPlaylistId" name="playlist" autofocus>
          ${playlists.map((pl) => `<option value="${escapeAttr(pl.id)}">${escapeHtml(pl.name)}</option>`).join("")}
        </select>`;
      openActionDialog(pickerLabel, hasPlaylists ? picker : newPlaylist, {
        label: hasPlaylists ? tx("add_to_playlist_confirm", "Add track", "曲を追加") : RYTM.i18n.t("create_playlist"),
        action: async (data) => {
          const known = withKnownDuration(track);
          if (hasPlaylists) {
            const selected = playlists.find((pl) => pl.id === data.get("playlist"));
            if (selected?.tracks?.some((tr) => tr.id === track.id)) {
              showToast("info", tx("track_already_in_playlist", "This track is already in the playlist.", "この曲はすでにプレイリストにあります。"));
              return;
            }
            await RYTM.api.addPlaylistTrack(data.get("playlist"), known);
          } else {
            const name = String(data.get("name") ?? "").trim();
            if (!name) throw new Error(nameLabel);
            await RYTM.api.createPlaylist(name, null, [known]);
          }
          showToast("info", RYTM.i18n.t("toast_added_to_playlist"));
          if (state.view === "playlists") await loadAndRenderPlaylists();
          else await loadPlaylistsData();
        }
      }, trigger);
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_create_playlist"));
    }
  }

  let closeTrackMenu = null;

  function openTrackMenu(trigger, track) {
    if (!track) return;
    const wasOpen = trigger.getAttribute("aria-expanded") === "true";
    closeTrackMenu?.();
    if (wasOpen) return;
    const menu = document.createElement("div");
    menu.className = "account-popover open track-actions-menu";
    menu.setAttribute("role", "menu");
    menu.setAttribute("aria-label", tx("common_more_actions", "More actions", "その他の操作"));
    const t = RYTM.i18n.t;
    const outlook = queueOutlook();
    // Both queue placements sit side by side, each saying where the track lands.
    const actions = [
      { id: "next", icon: RYTM.rowIcons.playNext, label: t("queue_play_next"), hint: t(outlook.current >= 0 ? "queue_hint_next" : "queue_hint_next_idle"), run: () => addTrackToQueue(track, "next") },
      { id: "end", icon: RYTM.rowIcons.add, label: t("track_add_queue_title"), hint: t(outlook.shuffle ? "queue_hint_end_shuffle" : "queue_hint_end"), run: () => addTrackToQueue(track, "end") },
      { id: "playlist", icon: RYTM.rowIcons.playlistAdd, label: tx("queue_add_to_playlist", "Add to Playlist…", "プレイリストに追加…"), hint: "", run: () => openPlaylistPicker(track, trigger) }
    ];
    menu.innerHTML = actions.map(({ id, icon, label, hint }) => `
      <button class="account-menu-item" type="button" role="menuitem" data-track-act="${id}">${icon}<span class="track-menu-text"><span>${escapeHtml(label)}</span> ${hint ? `<span class="track-menu-hint">${escapeHtml(hint)}</span>` : ""}</span></button>`).join("");
    menu.style.cssText = "position:fixed;top:0;left:0;right:auto;width:min(248px,calc(100vw - 16px));z-index:75";
    document.body.appendChild(menu);
    const rect = trigger.getBoundingClientRect();
    menu.style.top = `${Math.max(8, Math.min(innerHeight - menu.offsetHeight - 8, rect.bottom + 4))}px`;
    menu.style.left = `${Math.max(8, Math.min(innerWidth - menu.offsetWidth - 8, rect.right - menu.offsetWidth))}px`;
    trigger.setAttribute("aria-expanded", "true");
    const items = Array.from(menu.querySelectorAll("button"));
    closeTrackMenu = (focus = false) => {
      trigger.setAttribute("aria-expanded", "false");
      menu.remove();
      document.removeEventListener("click", outside);
      window.removeEventListener("resize", closeOnResize);
      closeTrackMenu = null;
      if (focus && trigger.isConnected) trigger.focus();
    };
    const outside = (e) => {
      if (!isEventInside(e, menu, trigger)) closeTrackMenu?.();
    };
    const closeOnResize = () => closeTrackMenu?.();
    document.addEventListener("click", outside);
    window.addEventListener("resize", closeOnResize);
    menu.addEventListener("keydown", (e) => {
      if (e.isComposing || e.keyCode === 229 || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        closeTrackMenu?.(true);
      } else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key)) {
        e.preventDefault();
        e.stopPropagation();
        const step = e.key === "ArrowDown" ? 1 : -1;
        const last = items.length - 1;
        const to = e.key === "Home" ? 0 : (e.key === "End" ? last : (items.indexOf(document.activeElement) + step + items.length) % items.length);
        items[to].focus();
      }
    });
    menu.addEventListener("focusout", (e) => {
      if (e.relatedTarget && !menu.contains(e.relatedTarget)) closeTrackMenu?.();
    });
    items.forEach((item, index) => item.addEventListener("click", () => {
      closeTrackMenu?.(true);
      actions[index].run();
    }));
    items[0].focus();
  }

  function trackCardHtml(tr, { hideable = false } = {}) {
    const isNow = state.snapshot?.current_track?.id === tr.id;
    const liked = Boolean(tr.is_liked || isTrackLiked(tr.id));
    return `
      <div class="media-card ${isNow ? "playing" : ""}" data-track-id="${escapeAttr(tr.id)}">
        <div class="media-thumb-wrap">
          <img class="media-thumb" src="${escapeAttr(mediaCover(tr))}" alt="">
          ${tr.is_cached ? `<span class="thumb-badge">${escapeHtml(RYTM.i18n.t("track_cached"))}</span>` : ""}
          <button class="thumb-like-fab ${liked ? "active" : ""}" data-row-like="${escapeAttr(tr.id)}" type="button" title="${escapeAttr(tx("common_like", "Like", "高評価"))}" aria-label="${escapeAttr(tx("common_like", "Like", "高評価"))}" aria-pressed="${liked ? "true" : "false"}">${RYTM.rowIcons.like}</button>
          <span class="thumb-play-fab" aria-hidden="true">▶</span>
        </div>
        <button class="media-card-trigger media-title truncate" type="button" aria-label="${escapeAttr(trackLabel(tr))}">${escapeHtml(tr.title)}</button>
        <div style="display:flex;align-items:center;justify-content:space-between">
          <div class="media-sub truncate">${escapeHtml(tr.artist)}</div>
          ${hideable ? `<div class="media-card-actions">${hideRecommendationButton(tr)}${trackMoreButton()}</div>` : trackMoreButton()}
        </div>
      </div>
    `;
  }

  function trackRowHtml(tr, idx, { removeFromPlaylistId = null, rankBadge = null } = {}) {
    const isNow = state.snapshot?.current_track?.id === tr.id;
    const liked = Boolean(tr.is_liked || isTrackLiked(tr.id));
    const thumbUrl = tr.thumbnail_url || (/^[A-Za-z0-9_-]{11}$/.test(tr.id || "") ? `https://i.ytimg.com/vi/${tr.id}/mqdefault.jpg` : mediaCover(tr));
    return `
      <div class="track-row ${isNow ? "playing" : ""}" data-row-track="${escapeAttr(tr.id)}">
        <span class="track-row-idx">${String(idx + 1).padStart(2, "0")}</span>
        <img class="track-row-thumb" src="${escapeAttr(thumbUrl)}" alt="">
        <div style="min-width:0">
          <button class="track-row-trigger truncate" type="button" aria-label="${escapeAttr(trackLabel(tr))}" style="font-weight:600;font-size:13px">${escapeHtml(tr.title)}</button>
          <div class="truncate" style="font-size:11.5px;color:var(--text-secondary)">${escapeHtml(tr.artist)}${tr.album ? ` · ${escapeHtml(tr.album)}` : ""}</div>
        </div>
        <div class="track-row-actions">
          ${rankBadge ? `<span class="tag-pill explore-rank-badge">${escapeHtml(rankBadge)}</span>` : ""}
          ${tr.is_cached ? `<span class="tag-pill accent">${escapeHtml(RYTM.i18n.t("track_cached"))}</span>` : ""}
          <button class="tb-icon-btn ${liked ? "active" : ""}" data-row-like="${escapeAttr(tr.id)}" type="button" style="color:${liked ? "var(--danger)" : ""}" title="${escapeAttr(tx("common_like", "Like", "高評価"))}" aria-label="${escapeAttr(tx("common_like", "Like", "高評価"))}" aria-pressed="${liked ? "true" : "false"}">${RYTM.rowIcons.like}</button>
          <button class="tb-icon-btn" data-row-queue="${escapeAttr(tr.id)}" type="button" title="${escapeAttr(RYTM.i18n.t("track_add_queue_title"))}" aria-label="${escapeAttr(RYTM.i18n.t("track_add_queue_title"))}">${RYTM.rowIcons.add}</button>
          ${trackMoreButton()}
          ${removeFromPlaylistId ? `<button class="tb-icon-btn" data-row-pl-remove="${escapeAttr(tr.id)}" data-pl-id="${escapeAttr(removeFromPlaylistId)}" type="button" title="${escapeAttr(RYTM.i18n.t("delete"))}" aria-label="${escapeAttr(RYTM.i18n.t("delete"))}" style="color:var(--danger)">${RYTM.rowIcons.remove}</button>` : ""}
        </div>
        <span class="mono" style="font-size:11px;color:var(--text-muted)">${trackDurationLabel(tr)}</span>
      </div>
    `;
  }

  function cancelPrefetch() {
    clearTimeout(prefetchState.timer);
    prefetchState.timer = null;
    if (prefetchState.controller) {
      try { prefetchState.controller.abort(); } catch (_) {}
      prefetchState.controller = null;
      prefetchState.inFlightKey = null;
    }
  }

  function schedulePrefetch(id, isVideo = false) {
    if (!id || typeof RYTM.api?.prefetchMedia !== "function") return;
    if (state.snapshot?.current_track?.id === id && !isVideo) return;
    const key = `${isVideo ? "v" : "m"}:${id}`;
    if (prefetchState.completedKeys.has(key) || prefetchState.inFlightKey === key) return;

    cancelPrefetch();
    prefetchState.timer = setTimeout(() => {
      prefetchState.timer = null;
      if (prefetchState.completedKeys.has(key)) return;
      const ac = new AbortController();
      prefetchState.controller = ac;
      prefetchState.inFlightKey = key;
      RYTM.api.prefetchMedia(id, isVideo, ac.signal)
        .then(() => {
          if (prefetchState.completedKeys.size > 64) prefetchState.completedKeys.clear();
          prefetchState.completedKeys.add(key);
        })
        .catch(() => {})
        .finally(() => {
          if (prefetchState.controller === ac) {
            prefetchState.controller = null;
            prefetchState.inFlightKey = null;
          }
        });
    }, 150);
  }

  function markClickedPrefetch(id, isVideo = false) {
    if (!id) return;
    const key = `${isVideo ? "v" : "m"}:${id}`;
    clearTimeout(prefetchState.timer);
    prefetchState.timer = null;
    if (prefetchState.inFlightKey && prefetchState.inFlightKey !== key && prefetchState.controller) {
      try { prefetchState.controller.abort(); } catch (_) {}
      prefetchState.controller = null;
      prefetchState.inFlightKey = null;
    }
    prefetchState.completedKeys.add(key);
  }

  function parseTimestampToMs(raw) {
    if (raw === null || raw === undefined) return 0;
    const v = String(raw).trim().toLowerCase();
    if (!v) return 0;
    const compound = /^(\d+(?:\.\d+)?h)?(\d+(?:\.\d+)?m)?(\d+(?:\.\d+)?s?)?$/.exec(v);
    let seconds;
    if (compound && (compound[1] || compound[2] || compound[3])) {
      seconds = (compound[1] ? parseFloat(compound[1]) : 0) * 3600
        + (compound[2] ? parseFloat(compound[2]) : 0) * 60
        + (compound[3] ? parseFloat(compound[3]) : 0);
    } else {
      const plain = Number(v);
      seconds = Number.isFinite(plain) ? plain : NaN;
    }
    if (!Number.isFinite(seconds) || seconds <= 0) return 0;
    return Math.round(seconds * 1000);
  }

  function extractStartPositionMs(u) {
    let raw = u.searchParams.get("t") || u.searchParams.get("start") || null;
    if (!raw && u.hash) {
      const m = /(?:^|[?&#])t=([^&]+)/.exec(u.hash.replace(/^#/, ""));
      if (m) raw = m[1];
    }
    return raw ? parseTimestampToMs(raw) : 0;
  }

  function extractMediaUrl(raw) {
    const text = String(raw || "").trim();
    if (!/^https?:\/\//i.test(text)) return null;
    try {
      const u = new URL(text);
      const host = u.hostname.replace(/^www\./, "").toLowerCase();
      let id = null;
      if (host === "youtu.be") {
        id = u.pathname.split("/").filter(Boolean)[0] || null;
      } else if (host === "youtube.com" || host === "m.youtube.com" || host === "music.youtube.com") {
        if (u.pathname === "/watch") id = u.searchParams.get("v");
        else if (u.pathname.startsWith("/shorts/")) id = u.pathname.split("/")[2];
        else if (u.pathname.startsWith("/live/")) id = u.pathname.split("/")[2];
      }
      if (!id) return null;
      return { id, isMusicUrl: host.startsWith("music."), raw: text, startMs: extractStartPositionMs(u) };
    } catch (_) {
      return null;
    }
  }

  function matchesPlayback(snap, id, axis) {
    const status = snap?.status?.state ?? snap?.status;
    if (status !== "playing" && status !== "loading") return false;
    if (axis === "youtube") {
      return isYoutubeEnabled() && (snap.axis === "youtube" || snap.axis === "you_tube") &&
        snap.current_video?.id === id && snap.video_mode !== "audio_only";
    }
    return axis === "music" && snap.axis === "music" && snap.current_track?.id === id;
  }

  function mediaStarted(el) {
    return el?.readyState >= 2 && !el.paused && !el.ended && !el.error && !el.seeking;
  }

  async function waitForMediaStart(id, axis) {
    const deadline = performance.now() + 20000;
    while (performance.now() < deadline) {
      const snap = state.snapshot;
      if (!matchesPlayback(snap, id, axis)) return false;
      const playing = isPlayingSnapshot(snap);
      if (axis === "youtube") {
        const yt = RYTM.youtubeAxis;
        if (yt.currentVideo?.id !== id || yt.stream.audioOnly) return false;
        const video = yt.getVideoEl();
        if (RYTM.api.previewMode) {
          if (playing && yt.previewPlaying) return true;
        } else if (playing && !yt.loadingVideoId && yt.recovery.retryTimer === null &&
            yt.isCurrentMedia(video) && mediaStarted(video) &&
            (!yt.shouldUseCompanionAudio() || (yt.isCurrentMedia(yt.companionAudioEl) &&
              mediaStarted(yt.companionAudioEl)))) {
          return true;
        }
      } else if (isBrowserAudioMode(snap) && !RYTM.api.previewMode) {
        const session = browserAudio.session;
        if (session?.id !== id || session.failed) return false;
        if (playing && mediaStarted(session.audio)) return true;
      } else if (playing) {
        return true;
      }
      await new Promise(resolve => setTimeout(resolve, 100));
    }
    return false;
  }

  async function playUrlById(id, axis, startPositionMs = 0) {
    if (!id || (axis !== "music" && (axis !== "youtube" || !isYoutubeEnabled()))) return false;
    const startMs = typeof startPositionMs === "number" && startPositionMs > 0 ? Math.round(startPositionMs) : 0;
    const payload = { video_id: id, axis };
    if (axis === "youtube" && startMs > 0) payload.position_ms = startMs;
    const prior = state.snapshot;
    const response = await RYTM.api.play(payload).catch(() => null);
    if (!matchesPlayback(response, id, axis)) return false;

    // The matching state event can arrive before the POST (including a decoder error).
    const latest = state.snapshot;
    const useLatest = response.sync_epoch && latest?.sync_epoch &&
      (latest.sync_epoch > response.sync_epoch ||
        (latest !== prior && latest.sync_epoch === response.sync_epoch));
    const snap = useLatest ? latest : response;
    if (!matchesPlayback(snap, id, axis)) return false;

    // The backend already switched tracks. A pause here would stop the new song.
    hideAndDetachCornerMini({ pauseIfPlaying: false });
    setAxisUI(axis);
    if (axis === "youtube") {
      const yt = RYTM.youtubeAxis;
      const opts = { notifyBackend: false, videoHint: snap.current_video, abLoop: snap.ab_loop };
      const activated = yt.currentVideo?.id === id && yt.stream.audioOnly
        ? yt.loadVideoById(id, startMs || null, opts)
        : yt.activate(id, startMs || null, opts);
      applySnapshot(snap, { skipVideoActivate: true });
      await activated;
    } else {
      if (isBrowserAudioMode(snap) && browserAudio.session?.id === id && browserAudio.session.failed) {
        browserAudio.session = null;
      }
      applySnapshot(snap);
      openLyricsPlayerForTrack(snap.current_track);
      if (startMs > 0) await seekTo(startMs);
    }
    return true;
  }

  async function playUrlTarget(parsed) {
    if (!parsed || !parsed.id) return false;
    const axis = !parsed.isMusicUrl && isYoutubeEnabled() ? "youtube" : "music";
    return playUrlById(parsed.id, axis, parsed.startMs || 0);
  }

  const AUDIO_FILE_EXT_RE = /\.(flac|wav|mp3|opus|m4a|ogg|aac|aiff)$/i;
  const IMAGE_FILE_EXT_RE = /\.(png|jpe?g|webp|gif|avif)$/i;

  function attachPrefetchHandlers(el, getId, isVideo = false) {
    if (!el || typeof getId !== "function") return;
    const start = () => schedulePrefetch(getId(), isVideo);
    const stop = () => cancelPrefetch();
    el.addEventListener("pointerenter", start);
    el.addEventListener("focusin", start);
    el.addEventListener("pointerleave", stop);
    el.addEventListener("focusout", stop);
  }

  RYTM.app = {
    ...(RYTM.app || {}),
    applyWaveformMap,
    attachPrefetchHandlers,
    schedulePrefetch,
    cancelPrefetch,
    navigateView,
    toggleLikeTrack,
    isTrackLiked,
    invalidateLikedCache,
    showToast,
    openThemeStudio,
    openTrackMenu,
    openSettingsModal,
    openHardwareSetupModal,
    closeHardwareSetupModal,
    isRecommendationHidden,
    hideRecommendationButton,
    onHideRecommendationClick,
    openUpdateSettings: (opts = {}) => openSettingsModal({ focusUpdates: true, ...opts }),
    checkForUpdates: (opts = {}) => runUpdateCheck({ interactive: true, ...opts })
  };

  function bindTrackCards(container, tracks) {
    const map = new Map(tracks.map((tr) => [tr.id, tr]));
    container.querySelectorAll("[data-track-id]").forEach((el) => {
      if (el.dataset.trackCardBound === "1") return;
      el.dataset.trackCardBound = "1";
      const id = el.dataset.trackId;
      attachPrefetchHandlers(el, () => id, false);
      el.querySelector("[data-track-more]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        openTrackMenu(e.currentTarget, map.get(id));
      });
      el.querySelector(".media-card-trigger, .track-row-trigger").addEventListener("click", () => {
        markClickedPrefetch(id, false);
        const tr = map.get(id);
        if (tr) playTrack(tr);
      });
    });
    container.querySelectorAll("[data-track-id] [data-row-like]").forEach((btn) => {
      if (btn.dataset.likeBound === "1") return;
      btn.dataset.likeBound = "1";
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        const tr = map.get(btn.dataset.rowLike);
        if (tr) toggleLikeTrack(tr);
      });
    });
  }

  function bindTrackRows(container, tracks) {
    const map = new Map(tracks.map((tr) => [tr.id, tr]));
    container.querySelectorAll("[data-row-track]").forEach((row) => {
      if (row.dataset.trackRowBound === "1") return;
      row.dataset.trackRowBound = "1";
      const id = row.dataset.rowTrack;
      attachPrefetchHandlers(row, () => id, false);
      row.querySelector("[data-track-more]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        openTrackMenu(e.currentTarget, map.get(id));
      });
      row.querySelector(".track-row-trigger").addEventListener("click", () => {
        markClickedPrefetch(id, false);
        const tr = map.get(id);
        if (tr) playTrack(tr);
      });
    });
    container.querySelectorAll("[data-row-track] [data-row-like]").forEach((btn) => {
      if (btn.dataset.likeBound === "1") return;
      btn.dataset.likeBound = "1";
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        const tr = map.get(btn.dataset.rowLike);
        if (tr) toggleLikeTrack(tr);
      });
    });
    container.querySelectorAll("[data-row-track] [data-row-queue]").forEach((btn) => {
      if (btn.dataset.queueBound === "1") return;
      btn.dataset.queueBound = "1";
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        addTrackToQueue(map.get(btn.dataset.rowQueue), "end");
      });
    });
  }

  function isEventInside(e, ...els) {
    const path = typeof e?.composedPath === "function" ? e.composedPath() : [];
    return els.some((el) => {
      if (!el) return false;
      return path.includes(el) || (e.target instanceof Node && el.contains(e.target));
    });
  }

  // =========================================================================
  // Global Event Wiring & Initialization
  // =========================================================================
  function wireGlobalEvents() {
    document.body.classList.toggle("web-shell", !(window.ipc && typeof window.ipc.postMessage === "function"));
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "hidden") teardownStageMv();
      else if (state.view === "stage") updateStageMv(state.snapshot?.current_track);
    });

    // Native frameless drag region
    document.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      if (e.target.closest("button, input, select, a, canvas, .mini-wave-canvas, .axis-switcher, .cmd-trigger, .account-control, .account-popover, .theme-studio-anchor, .theme-studio-popover")) return;
      if (e.target.closest("[data-drag-region]")) {
        RYTM.api.ipc("drag");
      }
    });

    // Titlebar Account Pill & outside-click close for Popovers
    document.getElementById("accountPillBtn")?.addEventListener("click", (e) => {
      e.stopPropagation();
      closeThemeStudio({ restoreCommitted: true });
      setHomeHeroMenuOpen(false);
      if (!state.auth.signed_in) {
        handleSignIn();
      } else {
        setAccountMenuOpen(!state.accountMenuOpen);
      }
    });

    document.addEventListener("click", (e) => {
      if (
        state.accountMenuOpen
        && !isEventInside(e, document.getElementById("accountControl"), document.getElementById("accountPopover"))
      ) {
        setAccountMenuOpen(false);
      }
      if (
        state.themeStudioOpen
        && !isEventInside(e, document.getElementById("themeStudioAnchor"), document.getElementById("themeStudio"))
      ) {
        closeThemeStudio({ restoreCommitted: true });
      }
      if (
        state.sleepPopoverOpen
        && !isEventInside(e, document.getElementById("dockSleepAnchor"), document.getElementById("sleepTimerPopover"))
      ) {
        setSleepPopoverOpen(false);
      }
      if (
        state.repeatPopoverOpen
        && !isEventInside(e, document.getElementById("dockRepeatAnchor"), document.getElementById("repeatModePopover"))
      ) {
        setRepeatPopoverOpen(false);
      }
      if (
        state.homeHeroMenuOpen
        && !isEventInside(e, document.getElementById("homeHeroMoreBtn"), document.getElementById("homeHeroMenu"))
      ) {
        setHomeHeroMenuOpen(false);
      }
    });

    window.addEventListener("rytm:wallpaper", (e) => {
      const detail = e?.detail || {};
      const nextCustom = normalizeCustomThemeCfg(detail.custom_theme || {
        ...(state.config?.custom_theme || {}),
        enabled: true,
        wallpaper_source: "local",
        wallpaper_url: null
      });
      state.wallpaperBust = Date.now();
      const wpUrl = detail.wallpaper_url || getCustomWallpaperUrl(nextCustom);
      applyCurrentCustomTheme(nextCustom, wpUrl);
      popoverStudioCtrl?.setCustomTheme?.(nextCustom, wpUrl);
      settingsStudioCtrl?.setCustomTheme?.(nextCustom, wpUrl);
      const isJa = RYTM.i18n?.getLocale?.() === "ja";
      showToast("success", isJa ? "壁紙を適用しました" : "Wallpaper applied");
    });

    document.getElementById("dockSleepBtn")?.addEventListener("click", (e) => {
      e.stopPropagation();
      closeThemeStudio({ restoreCommitted: true });
      setAccountMenuOpen(false);
      setRepeatPopoverOpen(false);
      toggleSleepPopover();
    });

    document.getElementById("cornerMiniExpandBtn")?.addEventListener("click", () => {
      hideAndDetachCornerMini({ pauseIfPlaying: false });
      setAxisUI("youtube");
      RYTM.youtubeAxis.setTab("cinema");
    });

    document.getElementById("cornerMiniCloseBtn")?.addEventListener("click", () => {
      hideAndDetachCornerMini({ pauseIfPlaying: true });
    });

    // Global Ctrl+V URL paste (outside editable controls)
    window.addEventListener("paste", (e) => {
      if (document.querySelector("#setupModal.open, #settingsModal.open, #shortcutsModal.open, dialog[open]")) return;
      const typing = ["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName)
        || Boolean(document.activeElement?.isContentEditable);
      if (typing || RYTM.commandPalette.isOpen()) return;
      const text = (e.clipboardData || window.clipboardData)?.getData("text") || "";
      const parsed = extractMediaUrl(text);
      if (!parsed) return;
      e.preventDefault();
      playUrlTarget(parsed);
    });

    // Window drag-and-drop for URLs & local audio files
    let dragDepth = 0;
    const isExternalDrag = (dt) => {
      if (!dt?.types || state.queueDragging) return false;
      const types = Array.from(dt.types);
      if (types.includes("application/x-rytm-queue-index")) return false;
      return types.includes("Files") || types.includes("text/uri-list") || types.includes("text/plain");
    };
    window.addEventListener("dragenter", (e) => {
      if (!isExternalDrag(e.dataTransfer)) return;
      e.preventDefault();
      dragDepth += 1;
      document.body.dataset.dropHint = RYTM.i18n.t("drop_hint");
      document.body.classList.add("drag-file-active");
    });
    window.addEventListener("dragover", (e) => {
      if (!isExternalDrag(e.dataTransfer)) return;
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = "copy";
    });
    window.addEventListener("dragleave", () => {
      dragDepth = Math.max(0, dragDepth - 1);
      if (dragDepth === 0) document.body.classList.remove("drag-file-active");
    });
    window.addEventListener("drop", async (e) => {
      if (!isExternalDrag(e.dataTransfer)) return;
      e.preventDefault();
      dragDepth = 0;
      document.body.classList.remove("drag-file-active");

      const dt = e.dataTransfer;
      const uriText = dt.getData("text/uri-list") || dt.getData("text/plain") || "";
      const parsedUrl = extractMediaUrl(uriText);
      if (parsedUrl) {
        await playUrlTarget(parsedUrl);
        return;
      }

      const files = Array.from(dt.files || []);
      const audioFile = files.find((f) => AUDIO_FILE_EXT_RE.test(f.name || ""));
      if (audioFile) {
        if (typeof audioFile.path === "string" && audioFile.path.trim()) {
          hideAndDetachCornerMini({ pauseIfPlaying: true });
          beginAxisMove("music");
          let snap = null;
          try {
            snap = await RYTM.api.playLocalFile(audioFile.path.trim()).catch((err) => {
              showToast("error", err?.message || RYTM.i18n.t("err_play_local_file"));
              return null;
            });
          } finally {
            finishAxisMove(snap?.axis_revision);
          }
          if (snap) applySnapshot(snap);
        } else {
          showToast("info", `${audioFile.name}: ${RYTM.i18n.t("drop_hint")}`);
        }
        return;
      }

      const imageFile = files.find((f) => IMAGE_FILE_EXT_RE.test(f.name || ""));
      if (imageFile) {
        const target = (typeof imageFile.path === "string" && imageFile.path.trim())
          ? imageFile.path.trim()
          : imageFile;
        await handleUploadWallpaper(target);
      }
    });

    const fallbackAudio = document.getElementById("fallbackAudio");
    if (fallbackAudio) {
      const activeSession = () => {
        const session = browserAudio.session;
        return session?.audio === fallbackAudio && !session.loadTimer && fallbackAudio.hasAttribute("src") ? session : null;
      };
      const rememberDuration = () => {
        const session = activeSession();
        const track = state.snapshot?.current_track;
        if (!session || track?.id !== session.id || !Number.isFinite(fallbackAudio.duration) || fallbackAudio.duration <= 0) return;
        const duration = Math.round(fallbackAudio.duration * 1000);
        musicDurations.set(session.id, duration);
        if (!track.duration_ms) track.duration_ms = duration;
        if (!state.snapshot.duration_ms) state.snapshot.duration_ms = duration;
        if (session.pendingMs !== null) setBrowserPosition(session, session.pendingMs);
        if (!session.metadataSynced) {
          session.metadataSynced = true;
          syncBrowserPosition(session, true);
        }
        updateProgressTick();
      };
      fallbackAudio.addEventListener("loadedmetadata", rememberDuration);
      fallbackAudio.addEventListener("durationchange", rememberDuration);
      fallbackAudio.addEventListener("timeupdate", () => {
        const session = activeSession();
        if (!session || session.pendingMs !== null) return;
        const ab = state.snapshot?.ab_loop;
        const pos = browserPositionMs(session);
        if (Array.isArray(ab) && ab[1] > ab[0] && pos >= ab[1]) {
          setBrowserPosition(session, ab[0]);
          syncBrowserPosition(session, true);
        }
        if (session.healthySince !== null && session.healthySince !== undefined
            && Math.abs(pos - session.healthySince) >= 10000) {
          session.attempts = 0;
        }
        updateProgressTick();
      });
      fallbackAudio.addEventListener("playing", () => {
        const session = activeSession();
        if (!session || !session.intended) return;
        clearTimeout(session.stallTimer);
        session.stallTimer = null;
        if (!fallbackAudio.error && session.retryTimer && !session.loadTimer) {
          clearTimeout(session.retryTimer);
          session.retryTimer = null;
          if (session.pendingMs !== null) setBrowserPosition(session, session.pendingMs);
        }
        session.healthySince = browserPositionMs(session);
        session.recovering = false;
        renderAudioRecovery(null);
        ensureFallbackAnalyser(fallbackAudio);
      });
      for (const name of ["waiting", "stalled"]) {
        fallbackAudio.addEventListener(name, () => {
          const session = activeSession();
          if (session && (name === "waiting" || fallbackAudio.readyState < 3)) watchForAudioStall(session);
        });
      }
      fallbackAudio.addEventListener("error", () => {
        const session = activeSession();
        if (session && fallbackAudio.error) scheduleAudioRetry(session);
      });
      fallbackAudio.addEventListener("pause", () => {
        const session = activeSession();
        if (session && !session.recovering && fallbackAudio.paused) syncBrowserPosition(session, true);
      });
      fallbackAudio.addEventListener("ended", () => {
        const session = activeSession();
        if (!session?.intended || !fallbackAudio.ended) return;
        clearTimeout(session.stallTimer);
        session.stallTimer = null;
        if (state.snapshot.queue?.repeat === "one") {
          setBrowserPosition(session, 0);
          playBrowserAudio(session);
          return;
        }
        movePlayback("next");
      });
      document.addEventListener("visibilitychange", () => {
        if (!document.hidden && !fallbackAudio.paused) ensureFallbackAnalyser(fallbackAudio);
      });
    }

    document.getElementById("winMinBtn")?.addEventListener("click", () => {
      if (!RYTM.api.ipc("minimize")) {
        showToast("info", RYTM.i18n?.getLocale?.() === "ja" ? "デスクトップ版限定のウィンドウ操作です" : "Window minimize is desktop-only");
      }
    });
    document.getElementById("winMaxBtn")?.addEventListener("click", async () => {
      if (RYTM.api.ipc("maximize")) return;
      await toggleAppFullscreen();
    });
    document.getElementById("winCloseBtn")?.addEventListener("click", () => {
      if (!RYTM.api.ipc("close")) {
        showToast("info", RYTM.i18n?.getLocale?.() === "ja" ? "ブラウザタブから閉じてください" : "Close this tab from your browser");
      }
    });
    document.getElementById("hibernateBtn")?.addEventListener("click", () => triggerHibernate());

    document.getElementById("miniToggleBtn")?.addEventListener("click", () => RYTM.miniPlayer.toggle());
    document.getElementById("cmdOpenBtn")?.addEventListener("click", () => RYTM.commandPalette.open());
    document.getElementById("settingsBtn")?.addEventListener("click", () => {
      closeThemeStudio({ restoreCommitted: true });
      openSettingsModal();
    });
    document.getElementById("updateAvailableBtn")?.addEventListener("click", () => {
      closeThemeStudio({ restoreCommitted: true });
      openSettingsModal({ focusUpdates: true });
    });
    document.getElementById("shortcutsOpenBtn")?.addEventListener("click", openShortcutsModal);

    document.getElementById("themeQuickBtn")?.addEventListener("click", (e) => {
      e.stopPropagation();
      toggleThemeStudio();
    });

    document.getElementById("themeStudio")?.addEventListener("mouseleave", () => {
      if (state.themeStudioOpen && state.previewTheme) {
        restoreCommittedThemeVisual();
      }
    });

    document.getElementById("langQuickBtn")?.addEventListener("click", () => {
      const next = RYTM.i18n.toggleLocale();
      updateLangButton();
      if (state.config) {
        queueSettingsWrite({ locale: next }).catch(() => {});
      }
      if (state.axis === "youtube") {
        RYTM.youtubeAxis.refreshShellI18n?.();
      } else {
        navigateView(state.view);
      }
    });

    document.getElementById("axisMusicBtn")?.addEventListener("click", () => switchAxis("music", { allowCornerMini: true, handoff: false }));
    document.getElementById("axisYoutubeBtn")?.addEventListener("click", () => switchAxis("youtube", { handoff: false }));

    document.querySelectorAll("#musicNav [data-view]").forEach((btn) => {
      btn.addEventListener("click", () => navigateView(btn.dataset.view));
    });

    document.querySelectorAll("#youtubeNav [data-yt-tab]").forEach((btn) => {
      btn.addEventListener("click", () => RYTM.youtubeAxis.setTab(btn.dataset.ytTab));
    });

    wireMusicSpeed();

    // Dock controls
    const dockTrack = document.getElementById("dockTrackBtn");
    const openStage = () => navigateView("stage");
    if (dockTrack) {
      dockTrack.addEventListener("click", openStage);
    } else {
      document.getElementById("dockArt")?.addEventListener("click", openStage);
      document.getElementById("dockTitle")?.addEventListener("click", openStage);
    }
    document.getElementById("dockPlayBtn")?.addEventListener("click", togglePlayPause);
    document.getElementById("dockPrevBtn")?.addEventListener("click", () => movePlayback("prev"));
    document.getElementById("dockNextBtn")?.addEventListener("click", () => movePlayback("next"));
    document.getElementById("dockLikeBtn")?.addEventListener("click", () => {
      toggleLikeTrack(state.snapshot?.current_track || null);
    });
    document.getElementById("dockHandoffYtBtn")?.addEventListener("click", () => switchAxis("youtube", { handoff: true }));
    document.getElementById("dockStageBtn")?.addEventListener("click", () => navigateView("stage"));
    document.getElementById("dockEqBtn")?.addEventListener("click", () => navigateView("eq"));
    document.getElementById("dockQueueBtn")?.addEventListener("click", toggleQueueDrawer);
    document.getElementById("dockQueueBtn")?.setAttribute("aria-keyshortcuts", "Q");
    const drawer = document.getElementById("queueDrawer");
    if (drawer && !document.getElementById("queueBackdrop")) {
      drawer.insertAdjacentHTML("beforebegin", '<div id="queueBackdrop" class="queue-backdrop" hidden></div>');
    }
    document.getElementById("queueBackdrop")?.addEventListener("click", () => setQueueDrawer(false));
    window.addEventListener("resize", syncQueueLayout);
    document.getElementById("queueCloseBtn")?.addEventListener("click", () => setQueueDrawer(false));
    document.getElementById("queueSearchInput")?.addEventListener("input", filterQueueRows);
    document.getElementById("queueClearBtn")?.addEventListener("click", () => clearQueueAction());

    document.getElementById("dockShuffleBtn")?.addEventListener("click", toggleShuffle);

    document.getElementById("dockRepeatBtn")?.addEventListener("click", (e) => {
      e.stopPropagation();
      closeThemeStudio({ restoreCommitted: true });
      setAccountMenuOpen(false);
      setSleepPopoverOpen(false);
      toggleRepeatPopover();
    });

    document.getElementById("smartRadioToggle")?.addEventListener("click", async () => {
      const q = state.snapshot?.queue || { items: [], autoplay_radio: true };
      try {
        const next = await RYTM.api.setAutoplay(!q.autoplay_radio);
        // The settings form saves this whole object, so it must not bring the old choice back.
        if (next && state.config) state.config.autoplay_radio = next.autoplay_radio;
        if (next && state.snapshot) { state.snapshot.queue = next; syncQueueUI(); }
      } catch (err) {
        showToast("error", err?.message || RYTM.i18n.t("err_playback"));
      }
    });

    bindMusicWaveform(document.getElementById("dockWaveform"));

    document.getElementById("dockVolume")?.addEventListener("input", (e) => {
      const vol = Number(e.target.value) / 100;
      RYTM.api.setVolume({ volume: vol, muted: vol === 0 }).then((s) => s && applySnapshot(s)).catch(() => {});
    });

    document.getElementById("dockMuteBtn")?.addEventListener("click", () => {
      const muted = !(state.snapshot && state.snapshot.muted);
      RYTM.api.setVolume({ muted }).then((s) => s && applySnapshot(s)).catch(() => {});
    });

    // Modals close buttons & backdrop click
    document.getElementById("settingsModal")?.addEventListener("click", (e) => {
      if (e.target.id === "settingsModal") closeSettingsModal();
    });
    document.getElementById("setupModalClose")?.addEventListener("click", () => {
      closeHardwareSetupModal({ dismiss: true });
    });
    const setupBody = document.getElementById("setupModalBody");
    if (setupBody) {
      const updateScroll = () => updateSetupScrollAffordance(setupBody);
      setupBody.addEventListener("scroll", updateScroll, { passive: true });
      if (typeof ResizeObserver === "function") new ResizeObserver(updateScroll).observe(setupBody);
    }
    document.getElementById("setupModal")?.addEventListener("click", (e) => {
      if (e.target.id === "setupModal") closeHardwareSetupModal({ dismiss: true });
    });
    document.getElementById("shortcutsModal")?.addEventListener("click", (e) => {
      if (e.target.id === "shortcutsModal") closeShortcutsModal();
    });
    document.getElementById("settingsCloseBtn")?.addEventListener("click", closeSettingsModal);
    document.getElementById("shortcutsCloseBtn")?.addEventListener("click", closeShortcutsModal);

    let lastFocusViaKeyboard = false;
    window.addEventListener("pointerdown", () => { lastFocusViaKeyboard = false; }, true);
    window.addEventListener("mousedown", () => { lastFocusViaKeyboard = false; }, true);

    // Axis-scoped Keyboard shortcuts (Theme Studio Escape/Arrow prioritized when open)
    window.addEventListener("keydown", (e) => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === "Tab") {
        lastFocusViaKeyboard = true;
      } else if (!["Enter", " ", "Shift", "Home", "End"].includes(e.key) && !e.key.startsWith("Arrow")) {
        lastFocusViaKeyboard = false;
      }
      if (handleModalKey(e) || document.querySelector("dialog[open]")) return;
      const typing = ["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName)
        || Boolean(document.activeElement?.isContentEditable);

      if (isPaletteShortcut(e)) {
        e.preventDefault();
        if (e.repeat) return;
        closeThemeStudio({ restoreCommitted: true });
        RYTM.commandPalette.toggle();
        return;
      }

      if (isThemeStudioOpen()) {
        if (e.key === "Escape" && !e.ctrlKey && !e.metaKey && !e.altKey) {
          e.preventDefault();
          closeThemeStudio({ restoreCommitted: true });
          document.getElementById("themeQuickBtn")?.focus();
          return;
        }
        if (!e.ctrlKey && !e.metaKey && !e.altKey && e.target.closest("#themeStudio") && ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "Enter", " "].includes(e.key)) {
          return;
        }
      }

      if (e.key === "Escape" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        if (!e.defaultPrevented && !typing && !e.repeat && state.axis === "music" && state.view === "stage"
            && RYTM.lyrics?.follow === "reading" && !state.queueOpen && !state.repeatPopoverOpen
            && !state.sleepPopoverOpen && !state.accountMenuOpen && !state.homeHeroMenuOpen && !RYTM.commandPalette.isOpen()) {
          e.preventDefault();
          RYTM.lyrics.returnToCurrent();
          return;
        }
        closeThemeStudio({ restoreCommitted: true });
        setSleepPopoverOpen(false);
        setRepeatPopoverOpen(false);
        setAccountMenuOpen(false);
        setHomeHeroMenuOpen(false);
        RYTM.commandPalette.close();
        closeSettingsModal();
        closeShortcutsModal();
        setQueueDrawer(false);
        return;
      }

      const lower = e.key.toLowerCase();
      const queueSearchFocused = document.activeElement?.id === "queueSearchInput";
      if ((typing && !queueSearchFocused) || RYTM.commandPalette.isOpen()) return;
      if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && lower === "f") {
        e.preventDefault();
        if (!state.queueOpen) setQueueDrawer(true);
        document.getElementById("queueSearchInput")?.focus();
        document.getElementById("queueSearchInput")?.select();
        return;
      }
      if (typing) return;
      if (e.key === " " && lastFocusViaKeyboard && e.target?.closest?.("button, summary")) return;
      if ((e.ctrlKey || e.metaKey) && !e.altKey && e.shiftKey && lower === "c") {
        e.preventDefault();
        if (!e.repeat) copyPlaybackLink();
        return;
      }
      // The player keeps the modified keys it owns (Ctrl+Shift+L, chapter jumps); the rest stay with the browser.
      if (e.ctrlKey || e.metaKey || e.altKey) {
        if (state.axis === "youtube") RYTM.youtubeAxis?.handleMediaKey?.(e);
        return;
      }

      if (e.key === "/") {
        e.preventDefault();
        // YouTube's `/` goes to its search box; Music keeps the command palette.
        if (state.axis === "youtube") RYTM.youtubeAxis?.focusSearch?.();
        else RYTM.commandPalette.open();
        return;
      }
      if (e.key === "?") {
        e.preventDefault();
        if (state.axis === "youtube" && RYTM.youtubeAxis?.handleMediaKey?.(e)) return;
        openShortcutsModal();
        return;
      }

      if (lower === "m" && !e.shiftKey) {
        e.preventDefault();
        if (state.axis === "youtube") {
          if (!RYTM.youtubeAxis.handleMediaKey?.(e)) RYTM.youtubeAxis.toggleMute?.();
        } else {
          const muted = !(state.snapshot && state.snapshot.muted);
          RYTM.api.setVolume({ muted }).then((s) => s && applySnapshot(s)).catch(() => {});
        }
        return;
      }
      if (lower === "m" && e.shiftKey) {
        e.preventDefault();
        if (state.axis === "youtube") {
          if (RYTM.youtubeAxis.currentVideo) RYTM.youtubeAxis.triggerHandoffToMusic();
          else switchAxis("music");
        } else {
          switchAxis("music");
        }
        return;
      }
      if (lower === "v" && !e.shiftKey) {
        e.preventDefault();
        switchAxis("youtube", { handoff: true });
        return;
      }

      if (state.axis === "youtube") {
        if (RYTM.youtubeAxis && typeof RYTM.youtubeAxis.handleMediaKey === "function") {
          const handled = RYTM.youtubeAxis.handleMediaKey(e);
          if (handled) return;
        }
        if (lower === "q") {
          e.preventDefault();
          toggleQueueDrawer();
        }
        return;
      }

      if (e.shiftKey && (lower === "n" || lower === "p")) {
        e.preventDefault();
        if (!e.repeat) movePlayback(lower === "n" ? "next" : "prev");
        return;
      }
      const inSlider = Boolean(
        e.target?.closest?.('input[type="range"], [role="slider"]')
        || document.activeElement?.matches?.('input[type="range"], [role="slider"]')
      );
      if (e.key === "<" || e.key === ">") {
        e.preventDefault();
        const rate = state.snapshot?.playback_rate ?? 1;
        const next = e.key === ">" ? musicRates.find((value) => value > rate) : musicRates.findLast((value) => value < rate);
        if (next) setMusicSpeed(next);
      } else if (e.key === "0" || (e.key === "Home" && !inSlider)) {
        if (!state.snapshot?.current_track) return;
        e.preventDefault();
        seekTo(0);
      } else if (e.key === " ") { e.preventDefault(); togglePlayPause(); }
      else if (e.key === "ArrowRight") {
        if (inSlider) return;
        e.preventDefault();
        seekTo(getInterpolatedPosMs() + 10000);
      }
      else if (e.key === "ArrowLeft") {
        if (inSlider) return;
        e.preventDefault();
        seekTo(Math.max(0, getInterpolatedPosMs() - 10000));
      }
      else if (lower === "l") { e.preventDefault(); navigateView("stage"); }
      else if (lower === "e") { e.preventDefault(); navigateView("eq"); }
      else if (lower === "q") { e.preventDefault(); toggleQueueDrawer(); }
      else if (lower === "f") {
        e.preventDefault();
        if (e.repeat) return;
        if (e.shiftKey) RYTM.miniPlayer.toggle();
        else toggleAppFullscreen();
      }
    });
  }

  function setQueueDrawer(open) {
    state.queueOpen = Boolean(open);
    const drawer = document.getElementById("queueDrawer");
    const trigger = document.getElementById("dockQueueBtn");
    if (!drawer) return;
    if (state.queueOpen) {
      closeTrackMenu?.();
      state.queueReturnFocus = document.activeElement;
    } else {
      const search = document.getElementById("queueSearchInput");
      if (search?.value) {
        search.value = "";
        filterQueueRows();
      }
      if (drawer.contains(document.activeElement)) {
        state.queueReturnFocus?.focus();
        if (drawer.contains(document.activeElement)) {
          const fallback = state.axis === "youtube" ? document.getElementById("axisYoutubeBtn") : trigger;
          fallback?.focus();
        }
      }
      state.queueReturnFocus = null;
    }
    drawer.classList.toggle("open", state.queueOpen);
    document.body.classList.toggle("queue-open", state.queueOpen);
    syncQueueLayout();
    drawer.inert = !state.queueOpen;
    drawer.setAttribute("aria-hidden", String(!state.queueOpen));
    trigger?.classList.toggle("active", state.queueOpen);
    trigger?.setAttribute("aria-expanded", String(state.queueOpen));
    if (state.queueOpen) {
      document.getElementById("queueCloseBtn")?.focus();
      syncQueueClock();
      revealCurrentQueueRow();
    }
  }

  function syncQueueLayout() {
    const drawer = document.getElementById("queueDrawer");
    const main = document.getElementById("mainContent");
    const backdrop = document.getElementById("queueBackdrop");
    const docked = window.matchMedia("(min-width: 1200px)").matches;
    if (main) {
      main.style.marginRight = "";
      if (docked && state.queueOpen && drawer && main.getBoundingClientRect().right > drawer.offsetLeft) {
        main.style.marginRight = `${drawer.offsetWidth}px`;
      }
    }
    if (backdrop) backdrop.hidden = !state.queueOpen || docked;
  }

  function toggleQueueDrawer() {
    setQueueDrawer(!state.queueOpen);
  }

  function syncConnDotTitle() {
    const dot = document.getElementById("connDot");
    if (!dot) return;
    const mode = state.connectionMode || "live";
    const label = mode === "preview"
      ? RYTM.i18n.t("preview_mode_badge")
      : (mode === "live" ? RYTM.i18n.t("status_connected")
        : tx("ws_reconnecting", "Reconnecting…", "再接続中…"));
    dot.title = label;
    dot.setAttribute("aria-label", label);
  }

  function mountYoutubeAxis() {
    RYTM.youtubeAxis.mount(document.getElementById("youtubeAxisRoot"), {
      toast: showToast,
      onHideShortsChange: (val) => {
        if (state.config) {
          queueSettingsWrite({ hide_shorts: Boolean(val) }).catch(() => {});
        }
      },
      onQualityChange: (quality) => {
        if (state.config && quality) {
          queueSettingsWrite({ video_preferred_quality: quality }).catch(() => {});
        }
      },
      onHandoffToMusic: async (videoId, posMs, abLoop = null) => {
        const sameBackendAudio = !isBrowserAudioMode(state.snapshot)
          && state.snapshot?.video_mode === "synced_native"
          && state.snapshot?.audio_media_id === videoId;
        await switchAxis("music", {
          mediaId: videoId,
          positionMs: sameBackendAudio ? null : posMs,
          handoff: true,
          abLoop
        });
      },
      onPlayerPrefsChange: ({ autoplay, ambient, captionSize }) => {
        if (state.config) {
          queueSettingsWrite({ cinema: { autoplay, ambient_mode: ambient, caption_size_percent: captionSize } }).catch(() => {});
        }
      },
      setSleepTimer,
      openShortcuts: openShortcutsModal,
      setMiniplayer: (open) => {
        if (open) return maybeAttachCornerMini({ evenIfPaused: true });
        hideAndDetachCornerMini({ pauseIfPlaying: false });
        return true;
      }
    });
    RYTM.youtubeAxis.onSleepTimer?.(state.sleepTimer);
  }

  async function boot() {
    restoreHiddenCache();
    wireBrowserSeek();
    wireGlobalEvents();
    setQueueDrawer(state.queueOpen);
    syncQueueUI();
    buildDockWaveform("ultrafast");
    resetWaveformReactiveVars(getWaveformFxHost());
    syncWaveformReactiveLoop();
    document.addEventListener("visibilitychange", syncWaveformReactiveLoop);
    if (reducedMotionMedia?.addEventListener) {
      reducedMotionMedia.addEventListener("change", syncWaveformReactiveLoop);
    } else if (reducedMotionMedia?.addListener) {
      reducedMotionMedia.addListener(syncWaveformReactiveLoop);
    }
    RYTM.themes?.onChange?.(() => {
      drawDockWaveformCanvas();
    });

    RYTM.api.on("connection", ({ mode }) => {
      pendingResync = null;
      state.connectionMode = mode;
      const dot = document.getElementById("connDot");
      if (!dot) return;
      dot.className = "status-dot" + (mode === "preview" ? " preview" : mode === "live" ? "" : " offline");
      syncConnDotTitle();
    });

    const acceptServerState = (snap) => {
      if (!snap) return;
      const resync = pendingResync !== null;
      pendingResync = null;
      applySnapshot(snap, { resync });
    };
    RYTM.api.on("state", acceptServerState);
    RYTM.api.on("waveform_updated", (payload) => handleWaveformUpdated(payload));
    RYTM.api.on("lyrics_updated", applyLyricsBundle);
    RYTM.api.on("chord_chart_updated", onChordChartUpdated);
    RYTM.api.on("recommendation_changed", handleRecommendationChanged);
    const resyncRecommendations = () => {
      hiddenRecs.pendingNotices.clear();
      loadHiddenTracks();
    };
    RYTM.api.on("recommendations_invalidated", resyncRecommendations);
    RYTM.api.on("ws_reconnected", async () => {
      resyncRecommendations();
      const request = pendingResync = {};
      try {
        const snap = await RYTM.api.getPlayerState();
        if (snap && pendingResync === request) {
          if (!snap.queue && typeof RYTM.api.getQueue === "function") snap.queue = await RYTM.api.getQueue();
          if (pendingResync === request) acceptServerState(snap);
        }
        if (state.lastTrackId) {
          fetchTrackWaveform(state.lastTrackId);
          loadTrackChordChart(state.lastTrackId);
        }
        syncQueueUI();
        await refreshSleepTimer();
        showToast("info", tx("ws_reconnected", "Connection restored.", "接続が復旧しました。"));
      } catch (err) {
        console.warn("Player could not resync after reconnecting", err);
      }
    });
    RYTM.api.on("queue", (queue) => {
      if (state.snapshot && Array.isArray(queue?.items)) {
        state.snapshot.queue = queue;
        syncQueueUI();
      }
    });
    RYTM.api.on("signal_path", (sp) => {
      state.signalPath = sp;
      if (state.snapshot) state.snapshot.signal_path = sp;
      dispatchTelemetry();
    });
    RYTM.api.on("loudness", (lm) => {
      state.loudness = lm;
      if (state.snapshot) state.snapshot.loudness = lm;
      dispatchTelemetry();
    });
    RYTM.api.on("spectrum", (spec) => {
      RYTM.visualizer.pushSpectrum(spec);
      RYTM.miniPlayer.pushSpectrum(spec);
      if (spec && Array.isArray(spec.bands) && spec.bands.length > 0) {
        let bassSum = 0;
        const bassCount = Math.min(8, spec.bands.length);
        for (let i = 0; i < bassCount; i++) bassSum += Number(spec.bands[i]) || 0;
        liveSpectrumBass = Math.max(0, Math.min(1, bassSum / bassCount));
        liveSpectrumEnergy = Math.max(0, Math.min(1, Number(spec.peak) || liveSpectrumBass));
        liveSpectrumAt = Date.now();
      }
      if (typeof spec.position_ms === "number" && state.axis === "music") {
        state.lastSyncedPosMs = spec.position_ms;
        state.lastPosSyncAt = Date.now();
      }
    });
    RYTM.api.on("toast", ({ level, message }) => showToast(level, message));
    RYTM.api.on("sponsor_skipped", ({ category, saved_ms }) => {
      const sec = Math.max(1, Math.round((saved_ms || 0) / 1000));
      showToast("sponsor", RYTM.i18n.t("sponsor_skipped", { cat: category, sec }));
    });
    RYTM.api.on("handoff", (h) => {
      const to = RYTM.api.normalizeAxis(h.to_axis);
      showToast("info", RYTM.i18n.t("handoff_done", { axis: to === "youtube" ? "YouTube" : "Music", time: fmtTime(h.position_ms) }));
      setAxisUI(to);
      if (to === "youtube") {
        const alreadyActive = state.pendingHandoffId === h.media_id
          || RYTM.youtubeAxis.loadingVideoId === h.media_id
          || (RYTM.youtubeAxis.currentVideo?.id === h.media_id && RYTM.youtubeAxis.activeTab === "cinema");
        if (!alreadyActive) {
          RYTM.youtubeAxis.activate(h.media_id, h.position_ms, {
            notifyBackend: false,
            videoHint: buildSeedVideoFromSnapshot(h.media_id),
            abLoop: state.snapshot?.ab_loop
          });
        }
      }
    });
    RYTM.api.on("auth", (accountStatus) => {
      handleAuthUpdate(accountStatus, { fromWs: true });
    });
    RYTM.api.on("sleep_timer", (status) => {
      applySleepTimerState(status);
    });
    RYTM.api.on("ui_command", (payload) => {
      window.RYTM?.domBridge?.handleRemoteCommand?.(payload);
    });
    RYTM.api.on("ai_step", (payload) => {
      window.RYTM?.aiAgent?.onAiStep?.(payload);
    });

    RYTM.i18n.onChange(() => {
      document.body.dataset.dropHint = RYTM.i18n.t("drop_hint");
      syncConnDotTitle();
      document.title = `${RYTM.i18n.t("app_title")} — ${RYTM.i18n.t("app_subtitle")}`;
      updateLangButton();
      renderAccountPill();
      renderUpdateBadge();
      updateSleepTimerUi();
      if (state.sleepPopoverOpen) renderSleepTimerPopover();
      if (state.repeatPopoverOpen) renderRepeatModePopover();
      syncDockUI();
      renderDockWaveformMarkers();
      syncQueueUI({ force: true });
      syncMiniPlayerFromSnapshot(state.snapshot);
      updatePlaybackInfoPanel();
      const codecEl = document.getElementById("sidebarCodec");
      if (codecEl && !state.snapshot?.codec_info) {
        codecEl.textContent = RYTM.i18n.t("status_idle");
      }
      syncStageMvLabels();
      if (state.view === "stage") updateStageMeta();
      RYTM.themes?.applyThemeVisual?.(state.previewTheme || getCommittedTheme());
      if (state.themeStudioOpen) popoverStudioCtrl?.rerender?.();
      if (document.getElementById("settingsModal")?.classList.contains("open")) {
        openSettingsModal();
      }
      if (document.getElementById("shortcutsModal")?.classList.contains("open")) {
        openShortcutsModal();
      }
      renderHardwareSetupModal();
      RYTM.aiAgent?.refreshI18n?.();
    });

    RYTM.commandPalette.init({
      isYoutubeEnabled,
      getHideShorts: () => state.config?.hide_shorts !== false,
      getLocalLibrary: () => [...state.likedTracks, ...state.historyTracks, ...(state.homeData?.quick_picks || [])],
      playTrack,
      cycleRepeat: () => cycleRepeatMode(),
      playVideo: async (v) => {
        hideAndDetachCornerMini({ pauseIfPlaying: false });
        beginAxisMove("youtube");
        let snap = null;
        try {
          snap = await RYTM.api.play({ video: v, axis: "youtube" }).catch(() => null);
        } finally {
          finishAxisMove(snap?.axis_revision);
        }
        if (snap) applySnapshot(snap, { skipVideoActivate: true });
        await RYTM.youtubeAxis.activate(v.id, 0, { notifyBackend: false, videoHint: v });
      },
      playUrlId: (id, axis, startPositionMs = 0) => playUrlById(id, axis, startPositionMs),
      togglePlay: () => {
        if (state.axis === "youtube") RYTM.youtubeAxis.togglePlayPause?.();
        else togglePlayPause();
      },
      next: () => RYTM.api.next().then((s) => s && applySnapshot(s)).catch(() => {}),
      navigate: (view) => {
        if (state.axis === "youtube") {
          switchAxis("music", { allowCornerMini: true }).then(() => navigateView(view));
        } else {
          navigateView(view);
        }
      },
      toggleMini: () => RYTM.miniPlayer.toggle(),
      toggleAxis: () => switchAxis(state.axis === "music" ? "youtube" : "music", { handoff: false }),
      toggleLang: () => {
        const next = RYTM.i18n.toggleLocale();
        updateLangButton();
        if (state.config) queueSettingsWrite({ locale: next }).catch(() => {});
        if (state.axis === "youtube") RYTM.youtubeAxis.refreshShellI18n?.();
        else navigateView(state.view);
      },
      openSettings: (opts) => openSettingsModal(opts),
      openHardwareSetup: () => openHardwareSetupModal(),
      checkForUpdates: () => {
        closeThemeStudio({ restoreCommitted: true });
        openSettingsModal({ focusUpdates: true, triggerUpdateCheck: true });
      },
      openThemeStudio: (mode) => openThemeStudio(mode),
      openCustomTheme: () => openThemeStudio("custom"),
      clearQueue: clearQueueAction,
      authSignIn: handleSignIn,
      switchAccount: () => handleSwitchAccount(),
      hibernate: () => triggerHibernate(),
      isYoutubeCinemaActive: () => isYoutubeEnabled() && Boolean(RYTM.youtubeAxis?.currentVideo),
      toggleTalkTranslate: () => RYTM.youtubeAxis?.toggleTalkTranslate?.(),
      setTheme: (id) => commitTheme(id, { persist: true })
    });

    RYTM.openPlayer = () => {
      if (state.axis === "youtube") {
        return switchAxis("music", { allowCornerMini: true }).then(() => navigateView("stage"));
      }
      navigateView("stage");
      return Promise.resolve();
    };
    RYTM.openMusicPlaylist = openMusicPlaylist;
    RYTM.isYoutubeEnabled = isYoutubeEnabled;
    // Copilot candidates play through the pasted-link path. A video never falls back to the music axis.
    RYTM.playMediaById = (id, axis) =>
      axis === "music" || (axis === "youtube" && isYoutubeEnabled())
        ? playUrlById(id, axis).then(ok => ok && waitForMediaStart(id, axis))
        : Promise.resolve(false);
    RYTM.refreshPlaylists = () => loadPlaylistsData({ render: state.view === "playlists" });

    mountYoutubeAxis();

    RYTM.miniPlayer.init({
      prev: () => movePlayback("prev"),
      togglePlay: () => {
        if (state.axis === "youtube") RYTM.youtubeAxis.togglePlayPause?.();
        else togglePlayPause();
      },
      next: () => movePlayback("next"),
      toggleLike: () => {
        if (state.axis === "youtube" && RYTM.youtubeAxis?.currentVideo) {
          const v = RYTM.youtubeAxis.currentVideo;
          toggleLikeTrack({
            id: v.id,
            title: v.title || "",
            artist: v.channel || "",
            duration_ms: v.duration_ms || 0,
            thumbnail_url: v.thumbnail_url || "",
            is_liked: Boolean(v.is_liked || isTrackLiked(v.id))
          });
          return;
        }
        toggleLikeTrack(state.snapshot?.current_track || null);
      },
      handoff: () => switchAxis(state.axis === "music" ? "youtube" : "music", { handoff: true }),
      seek: (ms) => {
        if (state.axis === "youtube") RYTM.youtubeAxis.seekToMs(ms);
        else seekTo(ms);
      }
    });

    let initInfo;
    try {
      initInfo = await RYTM.api.init();
    } catch (_) {
      return;
    }

    state.health = initInfo.health || state.health;
    updateRamTelemetryUi(state.health?.ram_mb ?? null);
    loadHiddenTracks();

    const startAxis = RYTM.api.bootstrap.axis || RYTM.api.normalizeAxis(state.health.axis);
    if (startAxis !== "youtube") {
      loadHomeData({ render: true });
    }

    const [loadedCfg, snap, authRes, plRes, likedRes, sleepRes] = await Promise.all([
      RYTM.api.getSettings().catch(() => ({})),
      RYTM.api.getPlayerState().catch(() => null),
      RYTM.api.authStatus().catch(() => null),
      RYTM.api.getPlaylists().catch(() => null),
      RYTM.api.getLiked().catch(() => null),
      typeof RYTM.api?.getSleepTimer === "function"
        ? RYTM.api.getSleepTimer().catch(() => null)
        : Promise.resolve(null)
    ]);

    state.config = {
      locale: "auto",
      theme: "studio-noir",
      ui_density: "standard",
      album_art_adaptive_tint: false,
      youtube_axis_enabled: true,
      audio_engine: "native",
      audio_quality: "high",
      audio_output_device: null,
      wasapi_exclusive: false,
      video_preferred_quality: "1080p",
      video_sync_native_audio: true,
      hide_shorts: true,
      waveform_fx_mode: "dynamic",
      auto_check_updates: true,
      update_include_prereleases: true,
      ...loadedCfg,
      theme: normalizeThemeId(loadedCfg?.theme || "studio-noir"),
      glass_mode: normalizeGlassMode(loadedCfg?.glass_mode),
      ui_density: normalizeDensityId(loadedCfg?.ui_density || "standard"),
      album_art_adaptive_tint: Boolean(loadedCfg?.album_art_adaptive_tint),
      hide_shorts: loadedCfg?.hide_shorts !== false,
      waveform_fx_mode: normalizeWaveformFxMode(loadedCfg?.waveform_fx_mode),
      auto_check_updates: loadedCfg?.auto_check_updates !== false,
      update_include_prereleases: loadedCfg?.update_include_prereleases !== false,
      video_preferred_quality: loadedCfg?.video_preferred_quality || "1080p",
      video_sync_native_audio: loadedCfg?.video_sync_native_audio !== false,
      wasapi_exclusive: Boolean(loadedCfg?.wasapi_exclusive)
    };

    commitTheme(state.config.theme, { persist: false });
    document.documentElement.dataset.glassMode = state.config.glass_mode;
    applyCurrentCustomTheme(state.config.custom_theme);
    applyDensitySetting(state.config.ui_density, { persist: false });
    setAdaptiveTintEnabled(state.config.album_art_adaptive_tint, { persist: false });
    syncWaveformReactiveLoop();
    syncChordPanel();
    if (state.config.sheetsage?.enabled) refreshSheetSageStatus().then(() => ensureChordTranscription());
    RYTM.i18n.setLocale(state.config.locale || "auto");
    document.body.dataset.dropHint = RYTM.i18n.t("drop_hint");
    updateLangButton();
    RYTM.youtubeAxis.setConfig(state.config);
    syncAxisVisibility();

    if (plRes && Array.isArray(plRes.playlists)) {
      state.playlists = plRes.playlists;
    }
    if (likedRes && Array.isArray(likedRes.tracks)) {
      state.likedTracks = likedRes.tracks;
      const badge = document.getElementById("likedCountBadge");
      if (badge) badge.textContent = String(state.likedTracks.length);
    }
    if (sleepRes) {
      applySleepTimerState(sleepRes);
    }

    if (snap) applySnapshot(snap);

    if (authRes) {
      handleAuthUpdate(authRes, { fromWs: false, silent: true });
    } else {
      renderAccountPill();
    }

    if (startAxis !== "youtube") {
      if (state.homeData) {
        writeCachedHomeData(state.config.locale || "auto", state.homeData);
      } else {
        const cachedHome = readCachedHomeData(state.config.locale || "auto");
        if (cachedHome) state.homeData = cachedHome;
      }
    }

    if (RYTM.api.bootstrap.mini) {
      RYTM.miniPlayer.setEnabled(true);
    }

    if (startAxis === "youtube" && isYoutubeEnabled()) {
      setAxisUI("youtube");
      await RYTM.youtubeAxis.activate(state.snapshot?.current_video?.id || null, state.snapshot?.position_ms || 0, {
        abLoop: state.snapshot?.ab_loop
      });
    } else {
      setAxisUI("music");
      navigateView("home");
    }

    if (state.connectionMode === "live" && loadedCfg?.hardware_setup_completed === false && !RYTM.miniPlayer?.enabled) {
      openHardwareSetupModal();
    }

    setInterval(updateProgressTick, 140);

    clearTimeout(startupUpdateTimer);
    startupUpdateTimer = setTimeout(async () => {
      startupUpdateTimer = null;
      if (state.config?.auto_check_updates === false) return;
      try {
        const status = await RYTM.api.getUpdateStatus().catch(() => null);
        if (status && typeof status === "object") {
          state.updateStatus = status;
          renderUpdateBadge();
          if (document.getElementById("settingsModal")?.classList.contains("open")) {
            renderSettingsUpdateSection();
          }
        }
        if (!RYTM.api.previewMode) {
          await runUpdateCheck({ interactive: false });
        }
      } catch (_) {
        // Silent background check.
      }
    }, 4000);
  }

  function fmtTime(ms) {
    const s = Math.max(0, Math.floor((ms || 0) / 1000));
    const h = Math.floor(s / 3600);
    const m = Math.floor((s % 3600) / 60);
    const sec = String(s % 60).padStart(2, "0");
    return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
  }

  function escapeHtml(s) {
    return String(s ?? "").replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");
  }

  function escapeAttr(s) {
    return escapeHtml(s).replaceAll("'", "&#39;");
  }

  document.addEventListener("DOMContentLoaded", boot);
})();
