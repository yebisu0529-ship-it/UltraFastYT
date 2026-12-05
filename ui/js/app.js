(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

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
    homeLoading: false,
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
    lastTrackId: null,
    lastPosSyncAt: Date.now(),
    lastSyncedPosMs: 0,
    lastFallbackBackendPosMs: null,
    lastFallbackSyncEpoch: null,
    abPendingA: null
  };

  let popoverStudioCtrl = null;
  let settingsStudioCtrl = null;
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

  async function handleUploadWallpaper(fileOrPath) {
    try {
      if (typeof fileOrPath === "string") {
        await RYTM.api.uploadWallpaperPath(fileOrPath);
      } else if (fileOrPath) {
        await RYTM.api.uploadWallpaperFile(fileOrPath);
      } else {
        return;
      }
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
    const prevCfg = state.config ? { ...state.config } : null;
    settingsWriteChain = settingsWriteChain
      .catch(() => {})
      .then(async () => {
        if (!state.config) return null;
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
          if (prevCfg) state.config = prevCfg;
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
    return snap.status === "playing" || snap.status.state === "playing";
  }

  function getInterpolatedPosMs() {
    if (!state.snapshot) return 0;
    const base = state.lastSyncedPosMs;
    if (!isPlayingSnapshot(state.snapshot) || state.axis !== "music") return base;
    const elapsed = (Date.now() - state.lastPosSyncAt) * (state.snapshot.playback_rate || 1.0);
    const dur = state.snapshot.duration_ms || 0;
    return dur > 0 ? Math.min(dur, base + elapsed) : base + elapsed;
  }

  function showToast(level, message) {
    const stack = document.getElementById("toastStack");
    if (!stack || !message) return;
    const el = document.createElement("div");
    el.className = `toast ${level || "info"}`;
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
    el.addEventListener("click", dismiss, { once: true });
    stack.appendChild(el);
    setTimeout(dismiss, 3600);
  }

  function applyTheme(themeId) {
    return commitTheme(themeId, { persist: false });
  }

  function clearAmbientPaletteVars() {
    const root = document.documentElement.style;
    root.removeProperty("--ambient-primary");
    root.removeProperty("--ambient-secondary");
    root.removeProperty("--surface-tint");
    const hasCustomAccent = Boolean(state.config?.custom_theme?.enabled && state.config?.custom_theme?.accent_hex);
    if (!hasCustomAccent) {
      root.removeProperty("--accent-luminous");
    }
  }

  function applyPalette(palette) {
    const tintEnabled = Boolean(state.config?.album_art_adaptive_tint);
    const activeTheme = normalizeThemeId(document.documentElement.getAttribute("data-theme"));
    const allowed = tintEnabled && themeAllowsAdaptiveTint(activeTheme);
    RYTM.themes?.setAdaptiveTint?.(tintEnabled);

    const root = document.documentElement.style;
    // Never override theme surface, canvas, or text/accent tokens.
    root.removeProperty("--surface-tint");
    const hasCustomAccent = Boolean(state.config?.custom_theme?.enabled && state.config?.custom_theme?.accent_hex);
    if (!hasCustomAccent) {
      root.removeProperty("--accent-luminous");
    }

    if (!allowed || !palette) {
      clearAmbientPaletteVars();
      setTimeout(() => RYTM.visualizer?.refreshThemeColors?.(), 20);
      return;
    }

    if (palette.ambient_primary) root.setProperty("--ambient-primary", palette.ambient_primary);
    else root.removeProperty("--ambient-primary");
    if (palette.ambient_secondary) root.setProperty("--ambient-secondary", palette.ambient_secondary);
    else root.removeProperty("--ambient-secondary");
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
    }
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

  function maybeAttachCornerMini() {
    const yt = RYTM.youtubeAxis;
    const mini = document.getElementById("cornerMiniCinema");
    const slot = document.getElementById("cornerMiniVideoSlot");
    const titleEl = document.getElementById("cornerMiniTitle");
    if (!yt || !mini || !slot || !yt.currentVideo || !yt.isBackendOrLocalPlaying?.()) return false;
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

  async function switchAxis(targetAxis, { mediaId = null, positionMs = null, allowCornerMini = false, handoff = false } = {}) {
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
        RYTM.api.switchAxis("youtube").catch(() => null);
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
      setAxisUI(norm);
      if (norm === "youtube" && !hadActiveVideo) {
        await RYTM.youtubeAxis.activate(null, null, { notifyBackend: false });
      }
      const resSnap = await RYTM.api.switchAxis(norm).catch(() => null);
      if (resSnap) {
        applySnapshot(resSnap, { skipVideoActivate: norm === "youtube" && !hadActiveVideo });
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
    setAxisUI(norm);

    let handoffSent = false;
    let nextSnap = snapBefore;
    if (id) {
      state.pendingHandoffId = id;
      try {
        const resSnap = await RYTM.api.handoff(norm, id, handoffPos);
        handoffSent = true;
        if (resSnap) {
          nextSnap = resSnap;
          applySnapshot(resSnap);
        }
      } catch (err) {
        showToast("error", err.message || "Handoff failed");
      } finally {
        if (state.pendingHandoffId === id) state.pendingHandoffId = null;
      }
    }

    if (norm === "music" && handoff) {
      openLyricsPlayerForTrack(nextSnap?.current_track || null);
    } else if (norm === "youtube") {
      const activatePos = typeof handoffPos === "number" ? handoffPos : (nextSnap?.position_ms ?? Math.floor(currentPos));
      await RYTM.youtubeAxis.activate(id, activatePos, {
        notifyBackend: !handoffSent,
        videoHint
      });
    }
  }

  function navigateView(view) {
    state.view = view;
    document.querySelectorAll("#musicNav [data-view]").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.view === view);
    });
    document.querySelectorAll("#musicViews .view-panel").forEach((sec) => {
      sec.classList.toggle("active", sec.id === `view-${view}`);
    });

    if (view === "home") renderHomeView();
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
      queueTrack: async (tr) => {
        if (!tr) return;
        try {
          const nextQueue = await RYTM.api.updateQueue({ tracks: [tr] });
          if (nextQueue && state.snapshot) {
            state.snapshot.queue = nextQueue;
            syncQueueUI();
          }
          showToast("info", `Queued "${tr.title}"`);
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_playback"));
        }
      },
      toggleLike: (tr) => toggleLikeTrack(tr),
      startRadio: (tr) => tr && startSmartRadio(tr),
      playTracks: async (tracks) => playQueueTracks(tracks, { autoplayRadio: true }),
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
    if (!snap || !RYTM.miniPlayer) return;
    const axis = RYTM.api.normalizeAxis(snap.axis || state.axis);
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

  function updatePlaybackInfoPanel() {
    const sp = state.signalPath || state.snapshot?.signal_path || null;
    const lm = state.loudness || state.snapshot?.loudness || null;
    const snap = state.snapshot;

    const homeSignal = document.getElementById("homeSignalMount");
    if (homeSignal) homeSignal.innerHTML = renderSignalPathHtml(sp);
    const homeLufs = document.getElementById("homeLufsMount");
    if (homeLufs) homeLufs.innerHTML = renderLoudnessGridHtml(lm);

    const codecEl = document.getElementById("homeVizCodec");
    const srcEl = document.getElementById("homeVizSource");
    if (codecEl) codecEl.textContent = snap?.codec_info || RYTM.i18n.t("status_idle");
    if (srcEl) srcEl.textContent = snap?.cache_hit ? RYTM.i18n.t("source_cache_hit") : (snap?.current_track ? RYTM.i18n.t("source_streaming") : RYTM.i18n.t("source_idle"));

    const homeDev = document.getElementById("homeTelemetryDevice");
    if (homeDev) {
      const devLabel = snap?.output_device || state.config?.audio_output_device || RYTM.i18n.t("audio_device_default");
      homeDev.textContent = snap?.wasapi_exclusive_active ? `${devLabel} · ${RYTM.i18n.t("audio_exclusive_active")}` : devLabel;
    }

    const settingsSignal = document.getElementById("settingsSignalMount");
    if (settingsSignal && document.getElementById("settingsModal")?.classList.contains("open")) {
      settingsSignal.innerHTML = `${renderSignalPathHtml(sp)}<div style="margin-top:8px">${renderLoudnessGridHtml(lm)}</div>`;
    }
  }

  function dispatchTelemetry() {
    const sp = state.signalPath || state.snapshot?.signal_path || null;
    const lm = state.loudness || state.snapshot?.loudness || null;
    RYTM.eqStudio?.setTelemetry?.({
      signal_path: sp,
      loudness: lm,
      snapshot: state.snapshot
    });
    updatePlaybackInfoPanel();
  }

  function applySnapshot(snap, { skipVideoActivate = false } = {}) {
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

    const audioEl = document.getElementById("fallbackAudio");
    const sameFallbackTrack = Boolean(
      audioEl && snap.current_track && audioEl.dataset.trackId === snap.current_track.id
    );
    const backendPosUnchanged = sameFallbackTrack
      && (snap.position_ms || 0) === state.lastFallbackBackendPosMs
      && (snap.sync_epoch ?? null) === state.lastFallbackSyncEpoch;

    state.snapshot = snap;
    if (isBrowserAudioMode(snap) && RYTM.api.normalizeAxis(snap.axis) === "music" && backendPosUnchanged && Number.isFinite(audioEl.currentTime)) {
      state.lastSyncedPosMs = Math.floor(audioEl.currentTime * 1000);
      state.lastPosSyncAt = Date.now();
    } else {
      state.lastSyncedPosMs = snap.position_ms || 0;
      state.lastPosSyncAt = Date.now();
    }
    if (snap.signal_path) state.signalPath = snap.signal_path;
    if (snap.loudness) state.loudness = snap.loudness;

    const playing = isPlayingSnapshot(snap);
    document.body.classList.toggle("is-playing", playing);

    const snapAxis = RYTM.api.normalizeAxis(snap.axis);
    const cornerMiniActive = Boolean(RYTM.youtubeAxis?.cornerMiniActive);
    if (snapAxis === "youtube" && isYoutubeEnabled()) {
      if (state.axis !== "youtube" && !cornerMiniActive) setAxisUI("youtube");
      const vid = snap.current_video?.id || null;
      if (!skipVideoActivate && vid && RYTM.youtubeAxis.currentVideo?.id !== vid && RYTM.youtubeAxis.loadingVideoId !== vid) {
        RYTM.youtubeAxis.activate(vid, snap.position_ms || 0, {
          notifyBackend: false,
          videoHint: snap.current_video || buildSeedVideoFromSnapshot(vid)
        });
      }
      if (cornerMiniActive && snap.current_video?.title) {
        const cmTitle = document.getElementById("cornerMiniTitle");
        if (cmTitle) cmTitle.textContent = snap.current_video.title;
      }
    } else if (snapAxis === "music" && state.axis === "youtube") {
      setAxisUI("music");
    }

    RYTM.youtubeAxis?.onBackendState?.(snap);

    const ramMb = typeof snap.ram_mb === "number" && snap.ram_mb > 0
      ? snap.ram_mb
      : (typeof state.health?.ram_mb === "number" && state.health.ram_mb > 0 ? state.health.ram_mb : null);
    updateRamTelemetryUi(ramMb);

    const engEl = document.getElementById("sidebarEngine");
    const codecEl = document.getElementById("sidebarCodec");
    if (engEl && snap.audio_engine) engEl.textContent = snap.audio_engine.replace("rust-", "");
    if (codecEl) codecEl.textContent = snap.codec_info || RYTM.i18n.t("status_idle");

    applyPalette(snap.palette);
    if (snap.eq) {
      RYTM.eqStudio.setEq(snap.eq, state.view === "eq");
      if (state.config) {
        const eqSrc = RYTM.eqStudio?.eq || snap.eq;
        state.config.eq = {
          ...eqSrc,
          bands_db: Array.isArray(eqSrc.bands_db) ? eqSrc.bands_db.slice() : eqSrc.bands_db
        };
      }
    }

    const track = snap.current_track;
    if (track && track.id !== state.lastTrackId) {
      state.lastTrackId = track.id;
      onTrackChanged(track);
    } else if (!track && state.lastTrackId !== null) {
      state.lastTrackId = null;
      state.abPendingA = null;
    }

    dispatchTelemetry();
    syncDockUI();
    syncQueueUI();
    if (state.repeatPopoverOpen) renderRepeatModePopover();
    renderDockSponsorMarkers();
    syncMiniPlayerFromSnapshot(snap);
    syncFallbackAudio(snap);

    RYTM.discoverView?.setPlayingTrackId?.(track?.id || null);
    if (state.view === "home") updateHomeHero();
    if (state.view === "stage") updateStageMeta();
  }

  async function onTrackChanged(track) {
    state.nextPrefetchedKey = null;
    state.abPendingA = null;
    RYTM.lyrics.loadForTrack(track);
    buildDockWaveform(track.id);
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
    analyser: null,
    source: null,
    bins: null,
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
    if (!audioEl || fallbackAnalyser.failed || document.hidden) return;
    if (typeof window === "undefined" || !(window.AudioContext || window.webkitAudioContext)) return;
    if (!fallbackAnalyser.ctx) {
      try {
        const Ctx = window.AudioContext || window.webkitAudioContext;
        const ctx = new Ctx();
        const source = ctx.createMediaElementSource(audioEl);
        const analyser = ctx.createAnalyser();
        analyser.fftSize = 256;
        analyser.smoothingTimeConstant = 0.72;
        source.connect(analyser);
        analyser.connect(ctx.destination);
        fallbackAnalyser.ctx = ctx;
        fallbackAnalyser.source = source;
        fallbackAnalyser.analyser = analyser;
        fallbackAnalyser.bins = new Uint8Array(analyser.frequencyBinCount);
      } catch (_) {
        fallbackAnalyser.failed = true;
        return;
      }
    }
    if (fallbackAnalyser.ctx?.state === "suspended") {
      fallbackAnalyser.ctx.resume().catch(() => {});
    }
    if (fallbackAnalyser.rafId) return;
    const pump = () => {
      if (audioEl.paused || state.axis !== "music" || document.hidden || !isBrowserAudioMode(state.snapshot)) {
        fallbackAnalyser.rafId = null;
        return;
      }
      fallbackAnalyser.rafId = requestAnimationFrame(pump);
      if (!fallbackAnalyser.analyser || !fallbackAnalyser.bins) return;
      fallbackAnalyser.analyser.getByteFrequencyData(fallbackAnalyser.bins);
      const len = fallbackAnalyser.bins.length;
      const bands = new Array(64);
      let peak = 0;
      for (let i = 0; i < 64; i++) {
        const srcIdx = Math.min(len - 1, Math.floor((i / 64) * len));
        const val = fallbackAnalyser.bins[srcIdx] / 255;
        bands[i] = val;
        if (val > peak) peak = val;
      }
      const payload = { bands, peak, position_ms: getInterpolatedPosMs() };
      RYTM.visualizer?.pushSpectrum(payload);
      RYTM.miniPlayer?.pushSpectrum(payload);
    };
    fallbackAnalyser.rafId = requestAnimationFrame(pump);
  }

  function syncFallbackAudio(snap) {
    const audioEl = document.getElementById("fallbackAudio");
    if (!audioEl) return;
    const useWebAudio = isBrowserAudioMode(snap);
    if (!useWebAudio || RYTM.api.previewMode || state.axis !== "music" || !snap.current_track) {
      if (!audioEl.paused) audioEl.pause();
      stopFallbackAnalyser();
      return;
    }
    if (!audioEl.crossOrigin) audioEl.crossOrigin = "anonymous";
    const desiredSrc = RYTM.api.audioStreamUrl(snap.current_track.id);
    const targetMs = Math.max(0, Number(snap.position_ms) || 0);
    const targetSec = targetMs / 1000;
    const syncEpoch = snap.sync_epoch ?? null;

    if (audioEl.dataset.trackId !== snap.current_track.id) {
      audioEl.dataset.trackId = snap.current_track.id;
      state.lastFallbackBackendPosMs = targetMs;
      state.lastFallbackSyncEpoch = syncEpoch;
      audioEl.src = desiredSrc;
      if (targetSec > 0) {
        audioEl.addEventListener("loadedmetadata", () => {
          if (Number.isFinite(audioEl.duration)) {
            audioEl.currentTime = Math.min(audioEl.duration, targetSec);
          }
        }, { once: true });
      }
    } else {
      const backendPosChanged = targetMs !== state.lastFallbackBackendPosMs || syncEpoch !== state.lastFallbackSyncEpoch;
      state.lastFallbackBackendPosMs = targetMs;
      state.lastFallbackSyncEpoch = syncEpoch;
      if (backendPosChanged && Number.isFinite(audioEl.currentTime) && Math.abs(audioEl.currentTime * 1000 - targetMs) > 1500) {
        audioEl.currentTime = Number.isFinite(audioEl.duration) ? Math.min(audioEl.duration, targetSec) : targetSec;
      }
    }
    audioEl.loop = Boolean(snap.queue?.repeat === "one");
    audioEl.volume = snap.muted ? 0 : Math.max(0, Math.min(1, snap.volume ?? 0.85));
    audioEl.preservesPitch = true;
    audioEl.mozPreservesPitch = true;
    audioEl.webkitPreservesPitch = true;
    audioEl.playbackRate = snap.playback_rate || 1.0;
    const playing = isPlayingSnapshot(snap);
    if (playing && audioEl.paused) {
      audioEl.play().then(() => ensureFallbackAnalyser(audioEl)).catch(() => {});
    } else if (playing && !audioEl.paused) {
      ensureFallbackAnalyser(audioEl);
    } else if (!playing && !audioEl.paused) {
      audioEl.pause();
      stopFallbackAnalyser();
    }
  }

  // =========================================================================
  // Floating Acoustic Dock & 72px Horizontal Scrub Bar
  // =========================================================================
  function buildDockWaveform(_seedStr = "ultrafast") {
    const wf = document.getElementById("dockWaveform");
    if (!wf) return;
    let fill = document.getElementById("dockScrubFill");
    if (!fill) {
      let track = wf.querySelector(".dock-scrub-track");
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
    if (!wf.hasAttribute("tabindex")) wf.setAttribute("tabindex", "0");
    wf.setAttribute("role", "slider");
    wf.setAttribute("aria-valuemin", "0");
    renderDockSponsorMarkers();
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
    if (art) art.src = (tr && tr.thumbnail_url) || RYTM.svgArt("#36267d", "#d48d48", "UF");
    const title = document.getElementById("dockTitle");
    const artist = document.getElementById("dockArtist");
    if (title) title.textContent = tr ? tr.title : RYTM.i18n.t("select_track");
    if (artist) artist.textContent = tr ? `${tr.artist}${tr.is_cached ? " · CACHE" : ""}` : RYTM.i18n.t("status_ready");

    const playIcon = document.getElementById("dockPlayIcon");
    if (playIcon) {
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
    document.getElementById("dockShuffleBtn")?.classList.toggle("active", Boolean(q.shuffle));
    const repBtn = document.getElementById("dockRepeatBtn");
    if (repBtn) {
      const rep = q.repeat || "off";
      repBtn.dataset.repeat = rep;
      repBtn.classList.toggle("active", rep !== "off");
      repBtn.setAttribute("aria-expanded", String(Boolean(state.repeatPopoverOpen)));
      const tipKey = rep === "one" ? "repeat_one" : (rep === "all" ? "repeat_all" : "repeat_off");
      const shortKey = rep === "one" ? "repeat_short_one" : (rep === "all" ? "repeat_short_all" : "repeat_short_off");
      const tip = RYTM.i18n.t(tipKey);
      repBtn.title = tip;
      repBtn.setAttribute("aria-label", tip);
      const iconEl = document.getElementById("dockRepeatIcon");
      if (iconEl) {
        iconEl.innerHTML = rep === "one"
          ? `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/><text x="12" y="15.5" text-anchor="middle" fill="currentColor" stroke="none" font-size="9.5" font-weight="800" font-family="system-ui, sans-serif">1</text></svg>`
          : `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/></svg>`;
      }
      const lblEl = document.getElementById("dockRepeatLabel");
      if (lblEl) lblEl.textContent = RYTM.i18n.t(shortKey);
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
    document.getElementById("dockMuteBtn")?.classList.toggle("active", Boolean(snap.muted));

    updateProgressTick();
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
      remaining_ms: nextRem,
      fading: Boolean(payload.fading)
    };
    state.lastSleepSyncAt = Date.now();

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
        try {
          const next = await RYTM.api.setSleepTimer(chosen.payload);
          if (next) {
            applySleepTimerState(next);
            if (state.sleepPopoverOpen) renderSleepTimerPopover();
          }
        } catch (err) {
          showToast("error", err?.message || String(err));
        }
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
    syncFallbackAudio(state.snapshot);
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
        syncFallbackAudio(state.snapshot);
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
      const q = state.snapshot?.queue;
      const items = q?.items || [];
      const idx = typeof q?.current_index === "number" ? q.current_index : -1;
      let nextTrack = null;
      if (items.length > 1 && idx >= 0 && q?.repeat !== "one") {
        if (idx + 1 < items.length) nextTrack = items[idx + 1];
        else if (q?.repeat === "all") nextTrack = items[0];
      }
      if (nextTrack?.id && nextTrack.id !== state.snapshot?.current_track?.id) {
        const key = `m:${nextTrack.id}`;
        if (state.nextPrefetchedKey !== key && !prefetchState.completedKeys.has(key)) {
          state.nextPrefetchedKey = key;
          prefetchState.completedKeys.add(key);
          RYTM.api.prefetchMedia(nextTrack.id, false).catch(() => {});
        }
      }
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
    const pos = state.axis === "youtube"
      ? RYTM.youtubeAxis.getCurrentPositionMs()
      : getInterpolatedPosMs();
    const dur = state.axis === "youtube"
      ? (RYTM.youtubeAxis.getDurationMs?.() || state.snapshot.duration_ms || 0)
      : (state.snapshot.duration_ms || state.snapshot.current_track?.duration_ms || 0);
    const ratio = dur > 0 ? Math.max(0, Math.min(1, pos / dur)) : 0;

    if (state.axis === "music") {
      const curEl = document.getElementById("dockCurTime");
      const durEl = document.getElementById("dockDurTime");
      if (curEl) curEl.textContent = fmtTime(pos);
      if (durEl) durEl.textContent = fmtTime(dur);

      const fill = document.getElementById("dockScrubFill");
      if (fill) fill.style.width = `${(ratio * 100).toFixed(2)}%`;

      const wf = document.getElementById("dockWaveform");
      if (wf) {
        wf.setAttribute("aria-valuemax", String(Math.max(0, Math.round(dur / 1000))));
        wf.setAttribute("aria-valuenow", String(Math.max(0, Math.round(pos / 1000))));
        wf.setAttribute("aria-valuetext", `${fmtTime(pos)} / ${fmtTime(dur)}`);
      }

      if (state.view === "stage") {
        const sCur = document.getElementById("stageCurTime");
        const sDur = document.getElementById("stageDurTime");
        const sFill = document.getElementById("stageScrubFill");
        const sWf = document.getElementById("stageScrubWaveform");
        if (sCur) sCur.textContent = fmtTime(pos);
        if (sDur) sDur.textContent = fmtTime(dur);
        if (sFill) sFill.style.width = `${(ratio * 100).toFixed(2)}%`;
        if (sWf) {
          sWf.setAttribute("aria-valuemax", String(Math.max(0, Math.round(dur / 1000))));
          sWf.setAttribute("aria-valuenow", String(Math.max(0, Math.round(pos / 1000))));
          sWf.setAttribute("aria-valuetext", `${fmtTime(pos)} / ${fmtTime(dur)}`);
        }
        RYTM.lyrics.updateTime(pos);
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
    return `${ids}|${q?.current_index ?? ""}|${q?.repeat || "off"}|${Boolean(q?.shuffle)}|${Boolean(q?.autoplay_radio)}|${items.length}`;
  }

  function syncQueueUI({ force = false } = {}) {
    const q = state.snapshot?.queue || { items: [], current_index: null, autoplay_radio: true };
    const list = document.getElementById("queueList");
    const radioSwitch = document.getElementById("smartRadioToggle");
    const sub = document.getElementById("queueSubtitle");
    if (radioSwitch) {
      radioSwitch.classList.toggle("on", Boolean(q.autoplay_radio));
      radioSwitch.setAttribute("aria-checked", String(Boolean(q.autoplay_radio)));
    }
    if (sub) sub.textContent = `${RYTM.i18n.t("queue_tracks_count", { count: q.items.length })} · ${RYTM.i18n.t("queue_drag_hint")}`;
    if (!list) return;

    if (state.queueDragging && !force) {
      state.pendingQueueSync = true;
      return;
    }

    const fp = getQueueFingerprint(q);
    if (!force && fp === state.lastQueueFingerprint) {
      return;
    }
    state.lastQueueFingerprint = fp;
    state.pendingQueueSync = false;

    if (!q.items.length) {
      list.innerHTML = `<div class="section-sub" style="padding:18px 8px">${RYTM.i18n.t("empty_queue")}</div>`;
      return;
    }

    let dragFromIdx = null;
    list.innerHTML = q.items.map((tr, i) => `
      <div class="queue-item ${i === q.current_index ? "current" : ""}" draggable="true" data-qidx="${i}">
        <span class="mono" style="font-size:10px;color:var(--text-muted)">${String(i + 1).padStart(2, "0")}</span>
        <img class="queue-thumb" src="${escapeAttr(tr.thumbnail_url)}" alt="">
        <div style="min-width:0;position:relative">
          <button class="track-row-trigger truncate" data-qplay="${i}" type="button" aria-label="${escapeAttr(trackLabel(tr))}" style="font-size:12.5px;font-weight:600">${escapeHtml(tr.title)}</button>
          <div class="truncate" style="font-size:11px;color:var(--text-secondary)">${escapeHtml(tr.artist)}</div>
        </div>
        <button class="tb-icon-btn" data-qdel="${i}" type="button" style="width:24px;height:24px" title="${escapeAttr(RYTM.i18n.t("queue_remove"))}" aria-label="${escapeAttr(RYTM.i18n.t("queue_remove"))}">×</button>
      </div>
    `).join("");

    list.querySelectorAll(".queue-item").forEach((row) => {
      const idx = Number(row.dataset.qidx);
      row.addEventListener("dragstart", (e) => {
        state.queueDragging = true;
        dragFromIdx = idx;
        row.classList.add("dragging");
        if (e.dataTransfer) {
          e.dataTransfer.effectAllowed = "move";
          try { e.dataTransfer.setData("text/plain", String(idx)); } catch (_) {}
        }
      });
      row.addEventListener("dragend", () => {
        state.queueDragging = false;
        dragFromIdx = null;
        list.querySelectorAll(".queue-item.drag-over, .queue-item.dragging").forEach((el) => {
          el.classList.remove("drag-over", "dragging");
        });
        if (state.pendingQueueSync) {
          state.pendingQueueSync = false;
          syncQueueUI();
        }
      });
      row.addEventListener("dragover", (e) => {
        e.preventDefault();
        row.classList.add("drag-over");
      });
      row.addEventListener("dragleave", () => row.classList.remove("drag-over"));
      row.addEventListener("drop", async (e) => {
        e.preventDefault();
        row.classList.remove("drag-over");
        state.queueDragging = false;
        if (dragFromIdx === null || dragFromIdx === idx) return;
        const from = dragFromIdx;
        dragFromIdx = null;
        try {
          const nextQueue = await RYTM.api.reorderQueue(from, idx);
          if (nextQueue && state.snapshot) {
            state.snapshot.queue = nextQueue;
            syncQueueUI({ force: true });
          }
        } catch (err) {
          showToast("error", err?.message || String(err));
        }
      });
      row.addEventListener("click", (e) => {
        if (e.target.closest("[data-qdel]")) return;
        const tr = q.items[idx];
        if (tr) playTrack(tr);
      });
    });

    list.querySelectorAll("[data-qdel]").forEach((btn) => {
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        try {
          const nextQueue = await RYTM.api.removeQueueIndex(Number(btn.dataset.qdel));
          if (nextQueue && state.snapshot) {
            state.snapshot.queue = nextQueue;
            syncQueueUI({ force: true });
          }
        } catch (err) {
          showToast("error", err?.message || String(err));
        }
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
      return d;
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
    state.homeLoading = true;
    const data = await RYTM.api.getMusicHome().catch(() => null);
    state.homeLoading = false;
    state.homeData = data || state.homeData || { quick_picks: [], sections: [], featured_playlists: [] };
    if (data) {
      writeCachedHomeData(state.config?.locale || "auto", data);
    }
    if (render && state.view === "home" && state.axis === "music") renderHomeView();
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

  function heroPlayCtaLabel(lead) {
    const t = RYTM.i18n.t;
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
        <img class="quick-row-thumb" src="${escapeAttr(tr.thumbnail_url)}" alt="">
        <div style="min-width:0">
          <button class="track-row-trigger truncate" type="button" aria-label="${escapeAttr(trackLabel(tr))}" style="font-size:13px;font-weight:600">${escapeHtml(tr.title)}</button>
          <div class="truncate" style="font-size:11.5px;color:var(--text-secondary)">${escapeHtml(tr.artist)}${tr.is_cached ? " · CACHE" : ""}</div>
        </div>
        <div class="quick-row-right">
          <button class="tb-icon-btn ${liked ? "active" : ""}" data-row-like="${escapeAttr(tr.id)}" type="button" title="Like" aria-label="Like" aria-pressed="${liked ? "true" : "false"}" style="position:relative;z-index:2;color:${liked ? "var(--danger)" : ""}">${liked ? "♥" : "♡"}</button>
          ${Number(tr?.duration_ms) >= 1000 ? `<span class="mono" style="font-size:11px;color:var(--text-muted)">${trackDurationLabel(tr)}</span>` : ""}
        </div>
      </div>
    `;
  }

  function featuredPlaylistCardHtml(pl) {
    return `
      <div class="media-card" data-pl-open="${escapeAttr(pl.id)}">
        <div class="media-thumb-wrap">
          <img class="media-thumb" src="${escapeAttr(pl.thumbnail_url)}" alt="">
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
      const trackCount = (pl.tracks || []).length;
      const subText = `${trackCount} tracks${pl.description ? ` · ${pl.description}` : ""}`;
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
            <button class="btn btn-sm" id="homeNewPlaylistCancelBtn" type="button">×</button>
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

  function renderHomeView() {
    const el = document.getElementById("view-home");
    if (!el) return;
    const t = RYTM.i18n.t;
    const home = state.homeData || { quick_picks: [], sections: [], featured_playlists: [] };
    const lead = state.snapshot?.current_track || home.quick_picks[0];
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
      <div class="hero-card" id="homeHeroCard">
        <img class="hero-art" id="homeHeroArt" src="${escapeAttr((lead && lead.thumbnail_url) || RYTM.svgArt("#4b32b8", "#e59a50", "UF"))}" alt="" style="width:112px;height:112px">
        <div class="hero-info">
          <span class="hero-kicker">UltraFast Acoustic Engine</span>
          <h1 class="hero-title" id="homeHeroTitle" style="display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden">${escapeHtml(lead ? lead.title : "UltraFastYT")}</h1>
          <div class="hero-artist truncate" id="homeHeroArtist">${escapeHtml(lead ? `${lead.artist}${lead.album ? ` · ${lead.album}` : ""}` : "UltraFastYT Audiophile Engine")}</div>
          <div class="hero-actions">
            <button class="btn btn-accent" id="homePlayLeadBtn" type="button">${escapeHtml(heroPlayCtaLabel(lead))}</button>
            <div style="position:relative;display:inline-flex">
              <button class="btn" id="homeHeroMoreBtn" type="button" aria-haspopup="menu" aria-expanded="${state.homeHeroMenuOpen ? "true" : "false"}" aria-label="More actions">…</button>
              <div class="account-popover ${state.homeHeroMenuOpen ? "open" : ""}" id="homeHeroMenu" role="menu" style="left:0;right:auto;min-width:190px">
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
          <span class="section-sub">${home.quick_picks.length ? `${home.quick_picks.length} tracks` : (state.homeLoading ? escapeHtml(t("home_loading_picks")) : "0 tracks")}</span>
        </div>
        <div class="quick-list" id="homeQuickGrid">
          ${home.quick_picks.length
            ? home.quick_picks.map((tr) => quickRowHtml(tr)).join("")
            : (state.homeLoading ? Array.from({ length: 6 }, () => `<div class="quick-row-skeleton" aria-hidden="true"></div>`).join("") : "")}
        </div>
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

      ${(home.sections || []).map((sec) => `
        <div>
          <div class="section-bar" style="margin-bottom:12px">
            <h2 class="section-title">${escapeHtml(sec.title)}</h2>
          </div>
          <div class="card-grid">${sec.items.map((tr) => trackCardHtml(tr)).join("")}</div>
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
      if (disclosure?.open && homeCanvas) {
        requestAnimationFrame(() => {
          RYTM.visualizer.register("home", homeCanvas);
        });
      } else {
        RYTM.visualizer.unregister("home");
      }
    };
    if (disclosure) {
      disclosure.addEventListener("toggle", () => {
        state.homePlaybackOpen = Boolean(disclosure.open);
        syncHomeVizRegistration();
      });
      syncHomeVizRegistration();
    }

    el.querySelector("#homePlayLeadBtn")?.addEventListener("click", () => {
      if (state.snapshot?.current_track) togglePlayPause();
      else if (lead) playTrack(lead);
    });
    el.querySelector("#homeHeroMoreBtn")?.addEventListener("click", (e) => {
      e.stopPropagation();
      setHomeHeroMenuOpen(!state.homeHeroMenuOpen);
    });
    el.querySelector("#homeRadioBtn")?.addEventListener("click", () => {
      setHomeHeroMenuOpen(false);
      if (lead) startSmartRadio(lead);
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
        await RYTM.api.createPlaylist(name, null, state.snapshot?.current_track ? [state.snapshot.current_track] : []);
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
      const openHomePl = async () => {
        const pid = card.dataset.homePlOpen;
        const kind = card.dataset.homePlKind;
        if (kind === "local") {
          state.selectedLocalPlaylistId = pid;
          navigateView("playlists");
          return;
        }
        const meta = state.cloudPlaylists.find((p) => p.id === pid);
        const full = await RYTM.api.getMusicPlaylist(pid).catch(() => null);
        if (full) {
          state.activeCloudPlaylist = {
            ...full,
            name: full.name || meta?.title || "Playlist",
            cover_url: full.cover_url || meta?.thumbnail_url || null
          };
        }
        navigateView("cloud-playlists");
      };
      card.querySelector(".media-card-trigger").addEventListener("click", openHomePl);
    });

    el.querySelectorAll("[data-viz-mode]").forEach((btn) => {
      btn.addEventListener("click", () => {
        RYTM.visualizer.setMode(btn.dataset.vizMode);
        el.querySelectorAll("[data-viz-mode]").forEach((b) => b.classList.toggle("active", b === btn));
      });
    });

    bindTrackCards(el, [
      ...home.quick_picks,
      ...(home.sections || []).flatMap((s) => s.items)
    ]);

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
    const lead = tr || state.homeData?.quick_picks?.[0] || null;
    updatePlaybackInfoPanel();

    const playBtn = document.getElementById("homePlayLeadBtn");
    if (playBtn) playBtn.textContent = heroPlayCtaLabel(lead);

    document.querySelectorAll("#view-home [data-track-id]").forEach((el) => {
      el.classList.toggle("playing", Boolean(tr && el.dataset.trackId === tr.id));
    });

    if (!tr) return;
    const art = document.getElementById("homeHeroArt");
    const title = document.getElementById("homeHeroTitle");
    const artist = document.getElementById("homeHeroArtist");
    if (art && tr.thumbnail_url) art.src = tr.thumbnail_url;
    if (title) title.textContent = tr.title;
    if (artist) artist.textContent = `${tr.artist}${tr.album ? ` · ${tr.album}` : ""}`;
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
          <span class="section-sub" id="exploreTrackCount">${state.chartsLoading ? escapeHtml(t("charts_loading_genre")) : `${displayedTracks.length} tracks`}</span>
        </div>
        ${state.chartsLoading && !displayedTracks.length
          ? `<div class="control-card"><span class="section-sub explore-loading-note">${escapeHtml(t("charts_loading_genre"))}</span></div>`
          : (displayedTracks.length
            ? `<div class="track-list" id="exploreTrackList">${displayedEntries.map((entry, i) => trackRowHtml(entry.track, i, { rankBadge: showOrigRank ? `#${entry.origRank}` : null })).join("")}</div>`
            : `<div class="control-card"><span class="section-sub">${escapeHtml(t("charts_empty_genre"))}</span></div>`)}
      </div>

      ${trendingVideos.length && !state.chartsLoading ? `
        <div>
          <h3 style="font-size:15px;margin-bottom:10px">${t("trending_videos")}</h3>
          <div class="card-grid">${trendingVideos.map((tr) => trackCardHtml(tr)).join("")}</div>
        </div>
      ` : ""}
    `;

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
        playQueueTracks(displayedTracks, { autoplayRadio: true });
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
    state.chartsLoading = true;
    renderExploreView();

    const data = await RYTM.api
      .getMusicCharts(state.chartsCountry, state.chartsGenre, state.chartsGenreParams)
      .catch(() => ({
        country: state.chartsCountry,
        genre: state.chartsGenre,
        top_tracks: [],
        trending_videos: [],
        genres: [],
        genre_items: []
      }));

    if (seq !== state.chartsReqSeq) return;
    state.chartsLoading = false;
    state.chartsData = data;
    renderExploreView({ forceReroll });
  }

  function renderStageView() {
    const el = document.getElementById("view-stage");
    if (!el) return;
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
    const safeCover = (tr && tr.thumbnail_url) || RYTM.svgArt("#4b32b8", "#e59a50", "LYRICS");
    const backdropCss = tr?.thumbnail_url
      ? `background-image:url("${escapeAttr(tr.thumbnail_url)}")`
      : `background-image:radial-gradient(circle at 40% 35%, color-mix(in srgb, var(--accent-luminous) 48%, #10131b), #07090f 75%)`;
    const abActive = Boolean(state.snapshot?.ab_loop);
    const abPending = state.abPendingA !== null && !abActive;

    el.innerHTML = `
      <div class="stage-grid ${focusOn ? "lyrics-focus" : ""}">
        <div class="stage-left" data-viz-mode="${escapeAttr(mode)}">
          <div class="stage-backdrop" id="stageBackdrop" style="${backdropCss}"></div>
          <canvas class="stage-viz-canvas-full" id="stageVizCanvas"></canvas>

          <div class="stage-left-foreground">
            <div class="stage-viz-topbar" id="stageVizTopbar">
              ${["silk", "bars", "vinyl", "prism", "off"].map((m) => `
                <button class="chip ${mode === m ? "active" : ""}" data-stage-viz="${m}" type="button">${escapeHtml(t(`viz_${m}`))}</button>
              `).join("")}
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
                <button class="ctrl-btn ${liked ? "active" : ""} ${tr ? "" : "is-idle"}" id="stageLikeBtn" type="button" title="${escapeAttr(t("dock_like"))}" aria-label="${escapeAttr(t("dock_like"))}" aria-pressed="${liked ? "true" : "false"}" style="${liked ? "color:var(--danger)" : ""}">
                  <svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z"/></svg>
                </button>
              </div>

              <div class="stage-scrub-row">
                <span id="stageCurTime">0:00</span>
                <div class="stage-scrub-waveform" id="stageScrubWaveform" role="slider" tabindex="0" aria-label="${escapeAttr(t("dock_seek_aria"))}" aria-valuemin="0">
                  <div class="stage-scrub-track">
                    <div class="stage-scrub-fill" id="stageScrubFill"></div>
                  </div>
                </div>
                <span id="stageDurTime">0:00</span>
              </div>

              <div class="stage-hud-actions">
                <div class="stage-transport-cluster">
                  <button class="ctrl-btn" id="stagePrevBtn" type="button" title="${escapeAttr(t("dock_prev"))}" aria-label="${escapeAttr(t("dock_prev"))}">
                    <svg aria-hidden="true" width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="19 20 9 12 19 4 19 20"/><rect x="5" y="4" width="2.5" height="16"/></svg>
                  </button>
                  <button class="play-orb" id="stagePlayBtn" type="button" title="${escapeAttr(t("dock_play_pause"))}" aria-label="${escapeAttr(t("dock_play_pause"))}">
                    <svg id="stagePlayIcon" aria-hidden="true" width="15" height="15" viewBox="0 0 24 24" fill="currentColor">
                      ${playing
                        ? '<rect x="6" y="4" width="4" height="16"/><rect x="14" y="4" width="4" height="16"/>'
                        : '<polygon points="7 4 20 12 7 20 7 4"/>'}
                    </svg>
                  </button>
                  <button class="ctrl-btn" id="stageNextBtn" type="button" title="${escapeAttr(t("dock_next"))}" aria-label="${escapeAttr(t("dock_next"))}">
                    <svg aria-hidden="true" width="15" height="15" viewBox="0 0 24 24" fill="currentColor"><polygon points="5 4 15 12 5 20 5 4"/><rect x="16.5" y="4" width="2.5" height="16"/></svg>
                  </button>
                </div>

                <div class="stage-repeat-bar">
                  <div class="stage-segmented" role="group" aria-label="${escapeAttr(t("dock_repeat"))}">
                    ${[
                      ["off", t("repeat_short_off")],
                      ["all", t("repeat_short_all")],
                      ["one", t("repeat_short_one")]
                    ].map(([id, label]) => `
                      <button class="stage-seg-btn ${curRep === id ? "active" : ""}" data-stage-repeat="${id}" type="button" aria-pressed="${curRep === id ? "true" : "false"}">${escapeHtml(label)}</button>
                    `).join("")}
                  </div>
                  <div class="stage-ab-group">
                    <button class="chip ${abActive || abPending ? "active" : ""}" id="stageAbBtn" type="button">${escapeHtml(abActive ? t("yt_ab_clear") : (abPending ? t("yt_ab_set_b") : t("stage_ab_loop")))}</button>
                    <button class="chip ${abPending ? "" : "hidden"}" id="stageAbCancelBtn" type="button">${escapeHtml(t("ab_cancel"))}</button>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="stage-lyrics-panel" id="lyricsStageMount"></div>
      </div>
    `;

    RYTM.visualizer.register("stage", document.getElementById("stageVizCanvas"));
    RYTM.lyrics.mount(document.getElementById("lyricsStageMount"), {
      onSeek: (ms) => seekTo(ms),
      focusMode: focusOn,
      onToggleFocus: (flag) => {
        state.stageLyricsFocus = Boolean(flag);
        el.querySelector(".stage-grid")?.classList.toggle("lyrics-focus", state.stageLyricsFocus);
      }
    });
    if (tr) RYTM.lyrics.loadForTrack(tr);

    el.querySelector("#stagePlayBtn")?.addEventListener("click", togglePlayPause);
    el.querySelector("#stagePrevBtn")?.addEventListener("click", async () => {
      try {
        const snap = await RYTM.api.prev();
        if (snap) applySnapshot(snap);
      } catch (err) {
        showToast("error", err?.message || RYTM.i18n.t("err_playback"));
      }
    });
    el.querySelector("#stageNextBtn")?.addEventListener("click", async () => {
      try {
        const snap = await RYTM.api.next();
        if (snap) applySnapshot(snap);
      } catch (err) {
        showToast("error", err?.message || RYTM.i18n.t("err_playback"));
      }
    });
    el.querySelector("#stageLikeBtn")?.addEventListener("click", () => {
      toggleLikeTrack(state.snapshot?.current_track || null);
    });

    const stageWf = el.querySelector("#stageScrubWaveform");
    if (stageWf) {
      const scrubFromPointer = (clientX) => {
        const dur = state.snapshot?.duration_ms || state.snapshot?.current_track?.duration_ms || 0;
        if (!dur) return;
        const rect = stageWf.getBoundingClientRect();
        if (!rect.width) return;
        const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
        seekTo(ratio * dur);
      };
      stageWf.addEventListener("pointerdown", (e) => {
        if (e.button !== 0) return;
        scrubFromPointer(e.clientX);
        const onMove = (ev) => scrubFromPointer(ev.clientX);
        const onUp = () => {
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
        };
        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onUp);
      });
      stageWf.addEventListener("keydown", (e) => {
        const dur = state.snapshot?.duration_ms || state.snapshot?.current_track?.duration_ms || 0;
        if (!dur) return;
        const pos = getInterpolatedPosMs();
        if (e.key === "ArrowRight" || e.key === "ArrowUp") {
          e.preventDefault();
          e.stopPropagation();
          seekTo(Math.min(dur, pos + 5000));
        } else if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
          e.preventDefault();
          e.stopPropagation();
          seekTo(Math.max(0, pos - 5000));
        } else if (e.key === "Home") {
          e.preventDefault();
          e.stopPropagation();
          seekTo(0);
        } else if (e.key === "End") {
          e.preventDefault();
          e.stopPropagation();
          seekTo(dur);
        }
      });
    }

    el.querySelectorAll("[data-stage-viz]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const nextMode = btn.dataset.stageViz;
        RYTM.visualizer.setMode(nextMode);
        el.querySelectorAll("[data-stage-viz]").forEach((b) => b.classList.toggle("active", b === btn));
        const leftBox = el.querySelector(".stage-left");
        if (leftBox) leftBox.dataset.vizMode = nextMode;
      });
    });

    el.querySelectorAll("[data-stage-repeat]").forEach((btn) => {
      btn.addEventListener("click", () => setRepeatMode(btn.dataset.stageRepeat, { notifyToast: true }));
    });

    el.querySelector("#stageAbBtn")?.addEventListener("click", () => toggleAbLoopAction());
    el.querySelector("#stageAbCancelBtn")?.addEventListener("click", () => cancelPendingAbLoopAction());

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
    if (tr) {
      if (img && tr.thumbnail_url) img.src = tr.thumbnail_url;
      if (backdrop) {
        if (tr.thumbnail_url) {
          backdrop.style.backgroundImage = `url("${tr.thumbnail_url.replaceAll('"', "%22").replace(/[\r\n]/g, "")}")`;
        } else {
          backdrop.style.backgroundImage = "";
        }
      }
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
  }

  function renderEqView() {
    const el = document.getElementById("view-eq");
    if (!el) return;
    RYTM.eqStudio.mount(el, {
      eq: state.snapshot?.eq || state.config?.eq,
      onChange: async (nextEq) => {
        try {
          const snap = await RYTM.api.setEq(nextEq);
          if (snap) applySnapshot(snap);
        } catch (err) {
          showToast("error", err?.message || String(err));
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
    const res = await RYTM.api.getPlaylists().catch(() => ({ playlists: [] }));
    state.playlists = res.playlists || [];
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
        ${state.playlists.map((pl) => `
          <div class="control-card" data-pl-card="${escapeAttr(pl.id)}" style="${state.selectedLocalPlaylistId === pl.id ? "border-color:var(--border-accent)" : ""}">
            <div class="section-bar">
              <div>
                <strong style="font-size:15px">${escapeHtml(pl.name)}</strong>
                <div class="section-sub">${(pl.tracks || []).length} tracks ${pl.description ? `· ${escapeHtml(pl.description)}` : ""}</div>
              </div>
              <div class="chip-row">
                <button class="btn btn-sm btn-accent" data-pl-play="${escapeAttr(pl.id)}" type="button">${t("play_now")}</button>
                <button class="btn btn-sm" data-pl-addcur="${escapeAttr(pl.id)}" type="button">+ Current</button>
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
        await RYTM.api.createPlaylist(name, null, state.snapshot?.current_track ? [state.snapshot.current_track] : []);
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
          await RYTM.api.addPlaylistTrack(btn.dataset.plAddcur, state.snapshot.current_track);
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
          showToast("error", err?.message || RYTM.i18n.t("err_export_playlist") || "Failed to export playlist");
        }
      });
    });

    el.querySelectorAll("[data-pl-del]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const pid = btn.dataset.plDel;
        const pl = state.playlists.find((p) => p.id === pid);
        const label = pl ? `"${pl.name}"` : "this playlist";
        const msg = RYTM.i18n.getLocale() === "ja"
          ? `プレイリスト ${label} を削除しますか？`
          : `Delete playlist ${label}?`;
        if (typeof window.confirm === "function" && !window.confirm(msg)) return;
        try {
          await RYTM.api.deletePlaylist(pid);
          if (state.selectedLocalPlaylistId === pid) state.selectedLocalPlaylistId = null;
          await loadAndRenderPlaylists();
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_delete_playlist"));
        }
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
            <span class="section-sub">${state.cloudLiked.length} tracks</span>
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
              <div class="section-sub truncate">${tracks.length} tracks${pl.description ? ` · ${escapeHtml(pl.description)}` : ""}</div>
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
            <span class="section-sub">${state.cloudHistory.length} tracks</span>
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

  function closeSettingsModal() {
    const modal = document.getElementById("settingsModal");
    if (!modal) return;
    modal.classList.remove("open");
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

  function openSettingsModal() {
    const modal = document.getElementById("settingsModal");
    const body = document.getElementById("settingsBody");
    if (!modal || !body || !state.config) return;
    const c = state.config;
    const t = RYTM.i18n.t;
    const hideShortsVal = c.hide_shorts !== false;
    const syncNativeVal = c.video_sync_native_audio !== false;
    const videoQualityVal = c.video_preferred_quality || "1080p";
    const densityVal = normalizeDensityId(c.ui_density);
    const sp = state.signalPath || state.snapshot?.signal_path || null;
    const lm = state.loudness || state.snapshot?.loudness || null;

    body.innerHTML = `
      <div id="settingsAccountMount"></div>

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

      <div class="settings-row">
        <label for="cfgEngine">${escapeHtml(t("setting_audio_engine"))}</label>
        <select class="tb-pill-btn" id="cfgEngine">
          <option value="native" ${c.audio_engine === "native" ? "selected" : ""}>${escapeHtml(t("audio_engine_native"))}</option>
          <option value="webview" ${c.audio_engine === "webview" ? "selected" : ""}>${escapeHtml(t("audio_engine_webview"))}</option>
        </select>
      </div>

      <div class="settings-row audio-device-row">
        <label for="cfgAudioDevice">${escapeHtml(t("audio_device"))}</label>
        <select class="tb-pill-btn" id="cfgAudioDevice" style="max-width:260px">
          <option value="">${escapeHtml(c.audio_output_device || t("audio_device_default"))}</option>
        </select>
      </div>

      <div class="settings-row">
        <div style="min-width:0">
          <label for="cfgWasapiExclusive" style="font-size:13px">${escapeHtml(t("wasapi_exclusive"))}</label>
          <div style="font-size:11px;color:var(--warn);margin-top:2px">${escapeHtml(t("wasapi_exclusive_desc"))}</div>
        </div>
        <button class="switch ${c.wasapi_exclusive ? "on" : ""}" id="cfgWasapiExclusive" data-cfg-switch type="button" role="switch" aria-checked="${Boolean(c.wasapi_exclusive)}"></button>
      </div>

      <div class="settings-row">
        <label for="cfgQuality">${escapeHtml(t("setting_audio_quality"))}</label>
        <select class="tb-pill-btn" id="cfgQuality">
          <option value="high" ${c.audio_quality === "high" ? "selected" : ""}>${escapeHtml(t("audio_quality_high"))}</option>
          <option value="medium" ${c.audio_quality === "medium" ? "selected" : ""}>${escapeHtml(t("audio_quality_medium"))}</option>
          <option value="low" ${c.audio_quality === "low" ? "selected" : ""}>${escapeHtml(t("audio_quality_low"))}</option>
        </select>
      </div>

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

      <div class="settings-row">
        <label for="cfgVideoSyncNativeAudio">${escapeHtml(t("yt_synced_native"))}</label>
        <button class="switch ${syncNativeVal ? "on" : ""}" id="cfgVideoSyncNativeAudio" data-cfg-switch type="button" role="switch" aria-checked="${syncNativeVal}"></button>
      </div>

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
        <label for="cfgCacheMax">${escapeHtml(t("setting_cache_max"))}</label>
        <input class="text-input mono" id="cfgCacheMax" type="number" min="128" max="32768" value="${c.cache_max_mb || 2048}" style="max-width:120px">
      </div>

      <div class="settings-row">
        <label for="cfgInvidious">${escapeHtml(t("setting_invidious"))}</label>
        <input class="text-input mono" id="cfgInvidious" type="text" value="${escapeAttr(c.invidious_url || "")}" placeholder="https://inv.nadeko.net" style="max-width:260px">
      </div>

      <div class="settings-row">
        <label for="cfgYtdlp">${escapeHtml(t("setting_ytdlp"))}</label>
        <input class="text-input mono" id="cfgYtdlp" type="text" value="${escapeAttr(c.yt_dlp_path || "")}" placeholder="yt-dlp" style="max-width:260px">
      </div>

      <div class="settings-row">
        <label for="cfgCookies">${escapeHtml(t("setting_cookies"))}</label>
        <input class="text-input mono" id="cfgCookies" type="text" value="${escapeAttr(c.cookies_path || "")}" placeholder="cookies.txt" style="max-width:260px">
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

      <div style="display:flex;justify-content:flex-end;gap:8px;padding-top:6px">
        <button class="btn btn-accent" id="cfgSaveBtn" type="button">${t("save_settings")}</button>
      </div>
    `;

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

    // Scope explicitly to Settings switches so #themeStudioTintSwitch never double-toggles.
    body.querySelectorAll(".switch[data-cfg-switch]").forEach((sw) => {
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

    RYTM.api.getAudioDevices().then((res) => {
      const sel = body.querySelector("#cfgAudioDevice");
      if (!sel || !sel.isConnected || !res || !Array.isArray(res.devices)) return;
      const desired = c.audio_output_device || res.active_device || "default";
      sel.innerHTML = res.devices.map((d) => {
        const suffix = d.supports_exclusive ? RYTM.i18n.t("audio_device_exclusive_suffix") : "";
        return `<option value="${escapeAttr(d.id)}" ${d.id === desired ? "selected" : ""}>${escapeHtml(d.name)}${escapeHtml(suffix)}</option>`;
      }).join("");
      if (!sel.value && res.devices.length) {
        sel.value = res.devices[0].id;
      }
    }).catch(() => {});

    body.querySelector("#cfgSaveBtn").addEventListener("click", async () => {
      const devRaw = body.querySelector("#cfgAudioDevice")?.value || "";
      const selectedDevice = (!devRaw || devRaw === "default") ? null : devRaw;
      const wasapiExcl = Boolean(body.querySelector("#cfgWasapiExclusive")?.classList.contains("on"));
      const patch = {
        theme: getCommittedTheme(),
        ui_density: normalizeDensityId(body.querySelector("#cfgUiDensity")?.value || state.config?.ui_density),
        album_art_adaptive_tint: Boolean(state.config?.album_art_adaptive_tint),
        custom_theme: settingsStudioCtrl?.getCustomTheme?.() || state.config?.custom_theme,
        locale: body.querySelector("#cfgLocale").value,
        youtube_axis_enabled: body.querySelector("#cfgYtAxis").classList.contains("on"),
        audio_engine: body.querySelector("#cfgEngine").value,
        audio_output_device: selectedDevice,
        wasapi_exclusive: wasapiExcl,
        audio_quality: body.querySelector("#cfgQuality").value,
        video_preferred_quality: body.querySelector("#cfgVideoQuality").value || "1080p",
        video_sync_native_audio: body.querySelector("#cfgVideoSyncNativeAudio").classList.contains("on"),
        sponsorblock_music_skip: body.querySelector("#cfgSbMusic").classList.contains("on"),
        sponsorblock_video_categories: Array.from(body.querySelectorAll("[data-sb-cat].active")).map((b) => b.dataset.sbCat),
        discord_rpc_enabled: body.querySelector("#cfgDiscord").classList.contains("on"),
        tray_hibernate_webview: body.querySelector("#cfgTray").classList.contains("on"),
        hide_shorts: body.querySelector("#cfgShorts").classList.contains("on"),
        cache_max_mb: Math.max(128, Number(body.querySelector("#cfgCacheMax").value) || 2048),
        invidious_url: body.querySelector("#cfgInvidious").value.trim() || null,
        yt_dlp_path: body.querySelector("#cfgYtdlp").value.trim() || null,
        cookies_path: body.querySelector("#cfgCookies").value.trim() || null
      };

      let saved = null;
      try {
        saved = await queueSettingsWrite(patch);
      } catch (_) {
        return;
      }
      await RYTM.api.setAudioOutput({ device_id: selectedDevice, exclusive: wasapiExcl }).catch((err) => {
        showToast("error", err?.message || RYTM.i18n.t("err_update_audio_device"));
        return null;
      });

      const effective = saved || { ...state.config, ...patch };
      state.config = effective;
      commitTheme(effective.theme, { persist: false });
      applyCurrentCustomTheme(effective.custom_theme);
      applyDensitySetting(effective.ui_density, { persist: false });
      setAdaptiveTintEnabled(effective.album_art_adaptive_tint, { persist: false });
      RYTM.i18n.setLocale(effective.locale);
      RYTM.youtubeAxis.setConfig(effective);
      syncAxisVisibility();
      updateLangButton();
      showToast("info", RYTM.i18n.t("settings_saved"));
      closeSettingsModal();
    });

    renderSettingsAccountSection();
    modal.classList.add("open");
  }

  function openShortcutsModal() {
    const modal = document.getElementById("shortcutsModal");
    const body = document.getElementById("shortcutsBody");
    if (!modal || !body) return;
    const t = RYTM.i18n.t;
    const rows = [
      [t("shortcut_cmd_palette"), "Ctrl+K / /"],
      [t("shortcut_ai_copilot"), "Ctrl+J"],
      [t("shortcut_play_pause"), "Space"],
      [t("shortcut_seek"), "← / →"],
      [t("shortcut_handoff_music"), "M"],
      [t("shortcut_handoff_youtube"), "V"],
      [t("shortcut_cinema_transport"), "J / L / K / Shift+M"],
      [t("shortcut_cinema_view"), "F / C / 0-9"],
      [t("shortcut_stage"), "L"],
      [t("shortcut_eq"), "E"],
      [t("shortcut_queue"), "Q"],
      [t("shortcut_mini"), "F"],
      [t("shortcut_help"), "?"],
      [t("shortcut_close"), "Esc"]
    ];
    body.innerHTML = `<div class="shortcut-grid">${rows.map(([label, key]) => `
      <div class="shortcut-row"><span>${escapeHtml(label)}</span><span class="kbd-chip">${escapeHtml(key)}</span></div>
    `).join("")}</div>`;
    modal.classList.add("open");
  }

  // =========================================================================
  // Actions & Playback Helpers
  // =========================================================================
  function openLyricsPlayerForTrack(track) {
    if (state.view !== "stage") {
      navigateView("stage");
    } else {
      updateStageMeta();
    }
    if (track && RYTM.lyrics?.loadForTrack) {
      RYTM.lyrics.loadForTrack(track);
    }
  }

  async function playQueueTracks(tracks, { autoplayRadio = false, openLyrics = true } = {}) {
    if (!Array.isArray(tracks) || !tracks.length) return null;
    try {
      hideAndDetachCornerMini({ pauseIfPlaying: true });
      setAxisUI("music");
      if (openLyrics) {
        openLyricsPlayerForTrack(tracks[0]);
      }
      const payload = { tracks, play_now: true };
      if (autoplayRadio) payload.autoplay_radio = true;
      await RYTM.api.updateQueue(payload);
      const snap = await RYTM.api.getPlayerState();
      if (snap) applySnapshot(snap);
      if (openLyrics && snap?.current_track) {
        RYTM.lyrics?.loadForTrack?.(snap.current_track);
      }
      return snap;
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_playback"));
      return null;
    }
  }

  async function playTrack(track, { openLyrics = true } = {}) {
    if (!track) return;
    hideAndDetachCornerMini({ pauseIfPlaying: true });
    setAxisUI("music");
    if (openLyrics) {
      openLyricsPlayerForTrack(track);
    }
    const snap = await RYTM.api.play({ track, axis: "music" }).catch((err) => {
      showToast("error", err.message || RYTM.i18n.t("err_playback"));
      return null;
    });
    if (snap) applySnapshot(snap);
    if (openLyrics && snap?.current_track) {
      RYTM.lyrics?.loadForTrack?.(snap.current_track);
    }
  }

  async function togglePlayPause() {
    if (!state.snapshot || !state.snapshot.current_track) {
      const lead = state.homeData?.quick_picks?.[0];
      if (lead) {
        await playTrack(lead);
        return;
      }
      const isJa = RYTM.i18n?.getLocale?.() === "ja";
      showToast("info", isJa ? "再生中の曲を選択してください" : "Play or select a track first");
      return;
    }
    try {
      const playing = isPlayingSnapshot(state.snapshot);
      const snap = await (playing ? RYTM.api.pause() : RYTM.api.resume());
      if (snap) applySnapshot(snap);
    } catch (err) {
      showToast("error", err?.message || RYTM.i18n.t("err_playback"));
    }
  }

  async function seekTo(ms) {
    const clamped = Math.max(0, Math.round(ms || 0));
    const audioEl = document.getElementById("fallbackAudio");
    if (audioEl && isBrowserAudioMode(state.snapshot) && state.axis === "music" && state.snapshot?.current_track) {
      const targetSec = clamped / 1000;
      audioEl.currentTime = Number.isFinite(audioEl.duration) ? Math.min(audioEl.duration, targetSec) : targetSec;
      state.lastFallbackBackendPosMs = clamped;
      state.lastSyncedPosMs = clamped;
      state.lastPosSyncAt = Date.now();
    }
    const snap = await RYTM.api.seek(clamped).catch(() => null);
    if (snap) applySnapshot(snap);
  }

  async function startSmartRadio(track) {
    const res = await RYTM.api.getMusicRadio(track.id).catch(() => ({ tracks: [] }));
    const tracks = [track, ...(res.tracks || []).filter((t) => t.id !== track.id)];
    await playQueueTracks(tracks, { autoplayRadio: true, openLyrics: true });
    showToast("info", RYTM.i18n.t("toast_smart_radio_seeded", { title: track.title }));
  }

  function trackDurationLabel(tr) {
    return Number(tr?.duration_ms) >= 1000 ? fmtTime(tr.duration_ms) : "—";
  }

  function markTrackListLikedState(list, trackId, liked) {
    if (!Array.isArray(list)) return;
    for (const item of list) {
      const tr = item && item.track ? item.track : item;
      if (tr && tr.id === trackId) tr.is_liked = liked;
    }
  }

  function isTrackLiked(trackId) {
    if (!trackId) return false;
    if ((state.likedTracks || []).some((t) => t && t.id === trackId)) return true;
    if (state.snapshot?.current_track?.id === trackId && state.snapshot.current_track.is_liked) return true;
    if (state.snapshot?.current_video?.id === trackId && state.snapshot.current_video.is_liked) return true;
    const lists = [
      state.homeData?.quick_picks,
      ...(state.homeData?.sections || []).map((s) => s.items),
      state.chartsData?.top_tracks,
      state.chartsData?.trending_videos,
      state.historyTracks
    ];
    for (const arr of lists) {
      if (!Array.isArray(arr)) continue;
      const found = arr.find((t) => t && t.id === trackId);
      if (found && found.is_liked) return true;
    }
    return false;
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

    const badge = document.getElementById("likedCountBadge");
    if (badge) badge.textContent = String((state.likedTracks || []).length);

    document.querySelectorAll(`[data-row-like="${CSS.escape(trackId)}"]`).forEach((btn) => {
      btn.classList.toggle("active", flag);
      btn.style.color = flag ? "var(--danger)" : "";
      btn.setAttribute("aria-pressed", flag ? "true" : "false");
      if (!btn.querySelector("svg")) {
        btn.textContent = flag ? "♥" : "♡";
      }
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
      const nextQueue = await RYTM.api.clearQueue();
      if (nextQueue && state.snapshot) {
        state.snapshot.queue = nextQueue;
        state.lastQueueFingerprint = null;
        syncQueueUI({ force: true });
        syncDockUI();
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

  function trackCardHtml(tr) {
    const isNow = state.snapshot?.current_track?.id === tr.id;
    const liked = Boolean(tr.is_liked || isTrackLiked(tr.id));
    return `
      <div class="media-card ${isNow ? "playing" : ""}" data-track-id="${escapeAttr(tr.id)}">
        <div class="media-thumb-wrap">
          <img class="media-thumb" src="${escapeAttr(tr.thumbnail_url)}" alt="">
          ${tr.is_cached ? `<span class="thumb-badge">CACHE</span>` : ""}
          <button class="thumb-like-fab ${liked ? "active" : ""}" data-row-like="${escapeAttr(tr.id)}" type="button" title="Like" aria-label="Like" aria-pressed="${liked ? "true" : "false"}">${liked ? "♥" : "♡"}</button>
          <span class="thumb-play-fab" aria-hidden="true">▶</span>
        </div>
        <button class="media-card-trigger media-title truncate" type="button" aria-label="${escapeAttr(trackLabel(tr))}">${escapeHtml(tr.title)}</button>
        <div class="media-sub truncate">${escapeHtml(tr.artist)}</div>
      </div>
    `;
  }

  function trackRowHtml(tr, idx, { removeFromPlaylistId = null, rankBadge = null } = {}) {
    const isNow = state.snapshot?.current_track?.id === tr.id;
    const liked = Boolean(tr.is_liked || isTrackLiked(tr.id));
    return `
      <div class="track-row ${isNow ? "playing" : ""}" data-row-track="${escapeAttr(tr.id)}">
        <span class="track-row-idx">${String(idx + 1).padStart(2, "0")}</span>
        <img class="track-row-thumb" src="${escapeAttr(tr.thumbnail_url)}" alt="">
        <div style="min-width:0">
          <button class="track-row-trigger truncate" type="button" aria-label="${escapeAttr(trackLabel(tr))}" style="font-weight:600;font-size:13px">${escapeHtml(tr.title)}</button>
          <div class="truncate" style="font-size:11.5px;color:var(--text-secondary)">${escapeHtml(tr.artist)}${tr.album ? ` · ${escapeHtml(tr.album)}` : ""}</div>
        </div>
        <div class="track-row-actions">
          ${rankBadge ? `<span class="tag-pill explore-rank-badge">${escapeHtml(rankBadge)}</span>` : ""}
          ${tr.is_cached ? `<span class="tag-pill accent">CACHE</span>` : ""}
          <button class="tb-icon-btn ${liked ? "active" : ""}" data-row-like="${escapeAttr(tr.id)}" type="button" style="color:${liked ? "var(--danger)" : ""}" title="Like" aria-label="Like" aria-pressed="${liked ? "true" : "false"}">${liked ? "♥" : "♡"}</button>
          <button class="tb-icon-btn" data-row-queue="${escapeAttr(tr.id)}" type="button" title="${escapeAttr(RYTM.i18n.t("track_add_queue_title"))}" aria-label="${escapeAttr(RYTM.i18n.t("track_add_queue_title"))}">+</button>
          ${removeFromPlaylistId ? `<button class="tb-icon-btn" data-row-pl-remove="${escapeAttr(tr.id)}" data-pl-id="${escapeAttr(removeFromPlaylistId)}" type="button" title="${escapeAttr(RYTM.i18n.t("delete"))}" aria-label="${escapeAttr(RYTM.i18n.t("delete"))}" style="color:var(--danger)">×</button>` : ""}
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

  async function playUrlById(id, axis, startPositionMs = 0) {
    if (!id) return false;
    const startMs = typeof startPositionMs === "number" && startPositionMs > 0 ? Math.round(startPositionMs) : 0;
    if (axis === "youtube" && isYoutubeEnabled()) {
      hideAndDetachCornerMini({ pauseIfPlaying: false });
      const playPayload = { video_id: id, axis: "youtube" };
      if (startMs > 0) playPayload.position_ms = startMs;
      const snap = await RYTM.api.play(playPayload).catch(() => null);
      if (snap) applySnapshot(snap);
      setAxisUI("youtube");
      await RYTM.youtubeAxis.activate(
        id,
        startMs > 0 ? startMs : null,
        { notifyBackend: false, videoHint: snap?.current_video || null }
      );
    } else {
      hideAndDetachCornerMini({ pauseIfPlaying: true });
      setAxisUI("music");
      const snap = await RYTM.api.play({ video_id: id, axis: "music" }).catch(() => null);
      if (snap) applySnapshot(snap);
      openLyricsPlayerForTrack(snap?.current_track || null);
      if (startMs > 0) {
        await seekTo(startMs);
      }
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
    attachPrefetchHandlers,
    schedulePrefetch,
    cancelPrefetch,
    navigateView,
    toggleLikeTrack,
    isTrackLiked,
    showToast,
    openThemeStudio
  };

  function bindTrackCards(container, tracks) {
    const map = new Map(tracks.map((tr) => [tr.id, tr]));
    container.querySelectorAll("[data-track-id]").forEach((el) => {
      if (el.dataset.trackCardBound === "1") return;
      el.dataset.trackCardBound = "1";
      const id = el.dataset.trackId;
      attachPrefetchHandlers(el, () => id, false);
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
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        const tr = map.get(btn.dataset.rowQueue);
        if (!tr) return;
        try {
          const nextQueue = await RYTM.api.updateQueue({ tracks: [tr] });
          if (nextQueue && state.snapshot) {
            state.snapshot.queue = nextQueue;
            syncQueueUI();
            showToast("info", `Queued "${tr.title}"`);
          }
        } catch (err) {
          showToast("error", err?.message || RYTM.i18n.t("err_playback"));
        }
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
      if (!dt || !dt.types) return false;
      const types = Array.from(dt.types);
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
          setAxisUI("music");
          const snap = await RYTM.api.playLocalFile(audioFile.path.trim()).catch((err) => {
            showToast("error", err?.message || RYTM.i18n.t("err_play_local_file"));
            return null;
          });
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

    // Browser HTML5 fallback audio events (active in --web / WebView audio mode)
    const fallbackAudio = document.getElementById("fallbackAudio");
    if (fallbackAudio) {
      fallbackAudio.addEventListener("timeupdate", () => {
        if (!isBrowserAudioMode(state.snapshot) || state.axis !== "music") return;
        if (Number.isFinite(fallbackAudio.currentTime)) {
          const posMs = Math.floor(fallbackAudio.currentTime * 1000);
          state.lastSyncedPosMs = posMs;
          state.lastPosSyncAt = Date.now();
          const ab = state.snapshot?.ab_loop;
          if (Array.isArray(ab) && ab.length === 2 && ab[1] > ab[0] && posMs >= ab[1]) {
            fallbackAudio.currentTime = ab[0] / 1000;
          }
        }
        if (Number.isFinite(fallbackAudio.duration) && fallbackAudio.duration > 0 && state.snapshot && !state.snapshot.duration_ms) {
          state.snapshot.duration_ms = Math.floor(fallbackAudio.duration * 1000);
        }
      });
      fallbackAudio.addEventListener("ended", async () => {
        if (!isBrowserAudioMode(state.snapshot) || state.axis !== "music") return;
        if (state.snapshot?.queue?.repeat === "one") {
          fallbackAudio.currentTime = 0;
          fallbackAudio.play().catch(() => {});
          state.lastSyncedPosMs = 0;
          state.lastPosSyncAt = Date.now();
          return;
        }
        const snap = await RYTM.api.next().catch(() => null);
        if (snap) applySnapshot(snap);
      });
    }

    document.getElementById("winMinBtn")?.addEventListener("click", () => {
      if (!RYTM.api.ipc("minimize")) {
        showToast("info", RYTM.i18n?.getLocale?.() === "ja" ? "デスクトップ版限定のウィンドウ操作です" : "Window minimize is desktop-only");
      }
    });
    document.getElementById("winMaxBtn")?.addEventListener("click", () => {
      if (!RYTM.api.ipc("maximize")) {
        if (!document.fullscreenElement) {
          document.documentElement.requestFullscreen?.().catch(() => {});
        } else {
          document.exitFullscreen?.().catch(() => {});
        }
      }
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
    document.getElementById("dockPrevBtn")?.addEventListener("click", async () => {
      try {
        const snap = await RYTM.api.prev();
        if (snap) applySnapshot(snap);
      } catch (err) {
        showToast("error", err?.message || RYTM.i18n.t("err_playback"));
      }
    });
    document.getElementById("dockNextBtn")?.addEventListener("click", async () => {
      try {
        const snap = await RYTM.api.next();
        if (snap) applySnapshot(snap);
      } catch (err) {
        showToast("error", err?.message || RYTM.i18n.t("err_playback"));
      }
    });
    document.getElementById("dockLikeBtn")?.addEventListener("click", () => {
      toggleLikeTrack(state.snapshot?.current_track || null);
    });
    document.getElementById("dockHandoffYtBtn")?.addEventListener("click", () => switchAxis("youtube", { handoff: true }));
    document.getElementById("dockStageBtn")?.addEventListener("click", () => navigateView("stage"));
    document.getElementById("dockEqBtn")?.addEventListener("click", () => navigateView("eq"));
    document.getElementById("dockQueueBtn")?.addEventListener("click", toggleQueueDrawer);
    document.getElementById("queueCloseBtn")?.addEventListener("click", () => setQueueDrawer(false));
    document.getElementById("queueClearBtn")?.addEventListener("click", () => clearQueueAction());

    document.getElementById("dockShuffleBtn")?.addEventListener("click", async () => {
      const q = state.snapshot?.queue || { items: [], shuffle: false };
      try {
        const next = await RYTM.api.updateQueue({ tracks: [], shuffle: !q.shuffle });
        if (next && state.snapshot) { state.snapshot.queue = next; syncDockUI(); }
      } catch (err) {
        showToast("error", err?.message || RYTM.i18n.t("err_playback"));
      }
    });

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
        const next = await RYTM.api.updateQueue({ tracks: [], autoplay_radio: !q.autoplay_radio });
        if (next && state.snapshot) { state.snapshot.queue = next; syncQueueUI(); }
      } catch (err) {
        showToast("error", err?.message || RYTM.i18n.t("err_playback"));
      }
    });

    const dockWf = document.getElementById("dockWaveform");
    if (dockWf) {
      const scrubFromPointer = (clientX) => {
        const dur = state.snapshot?.duration_ms || state.snapshot?.current_track?.duration_ms || 0;
        if (!dur) return;
        const rect = dockWf.getBoundingClientRect();
        if (!rect.width) return;
        const ratio = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
        seekTo(ratio * dur);
      };
      dockWf.addEventListener("pointerdown", (e) => {
        if (e.button !== 0) return;
        scrubFromPointer(e.clientX);
        const onMove = (ev) => scrubFromPointer(ev.clientX);
        const onUp = () => {
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onUp);
        };
        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onUp);
      });
      dockWf.addEventListener("keydown", (e) => {
        const dur = state.snapshot?.duration_ms || state.snapshot?.current_track?.duration_ms || 0;
        if (!dur) return;
        const pos = getInterpolatedPosMs();
        if (e.key === "ArrowRight" || e.key === "ArrowUp") {
          e.preventDefault();
          e.stopPropagation();
          seekTo(Math.min(dur, pos + 5000));
        } else if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
          e.preventDefault();
          e.stopPropagation();
          seekTo(Math.max(0, pos - 5000));
        } else if (e.key === "Home") {
          e.preventDefault();
          e.stopPropagation();
          seekTo(0);
        } else if (e.key === "End") {
          e.preventDefault();
          e.stopPropagation();
          seekTo(dur);
        }
      });
    }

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
    document.getElementById("shortcutsModal")?.addEventListener("click", (e) => {
      if (e.target.id === "shortcutsModal") e.target.classList.remove("open");
    });
    document.getElementById("settingsCloseBtn")?.addEventListener("click", closeSettingsModal);
    document.getElementById("shortcutsCloseBtn")?.addEventListener("click", () => document.getElementById("shortcutsModal")?.classList.remove("open"));

    let lastFocusViaKeyboard = false;
    window.addEventListener("pointerdown", () => { lastFocusViaKeyboard = false; }, true);
    window.addEventListener("mousedown", () => { lastFocusViaKeyboard = false; }, true);

    // Axis-scoped Keyboard shortcuts (Theme Studio Escape/Arrow prioritized when open)
    window.addEventListener("keydown", (e) => {
      if (e.key === "Tab") {
        lastFocusViaKeyboard = true;
      } else if (!["Enter", " ", "Shift", "Home", "End"].includes(e.key) && !e.key.startsWith("Arrow")) {
        lastFocusViaKeyboard = false;
      }
      const typing = ["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName)
        || Boolean(document.activeElement?.isContentEditable);

      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        closeThemeStudio({ restoreCommitted: true });
        RYTM.commandPalette.toggle();
        return;
      }

      if (isThemeStudioOpen()) {
        if (e.key === "Escape") {
          e.preventDefault();
          closeThemeStudio({ restoreCommitted: true });
          document.getElementById("themeQuickBtn")?.focus();
          return;
        }
        if (e.target.closest("#themeStudio") && ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "Enter", " "].includes(e.key)) {
          return;
        }
      }

      if (e.key === "Escape") {
        closeThemeStudio({ restoreCommitted: true });
        setSleepPopoverOpen(false);
        setRepeatPopoverOpen(false);
        setAccountMenuOpen(false);
        setHomeHeroMenuOpen(false);
        RYTM.commandPalette.close();
        closeSettingsModal();
        document.getElementById("shortcutsModal")?.classList.remove("open");
        setQueueDrawer(false);
        return;
      }

      if (typing || RYTM.commandPalette.isOpen()) return;
      if (document.getElementById("settingsModal")?.classList.contains("open")) return;
      if (document.getElementById("shortcutsModal")?.classList.contains("open")) return;
      if (e.key === " " && lastFocusViaKeyboard && e.target?.closest?.("button, summary")) return;

      const lower = e.key.toLowerCase();

      if (e.key === "/") {
        e.preventDefault();
        RYTM.commandPalette.open();
        return;
      }
      if (e.key === "?") {
        e.preventDefault();
        openShortcutsModal();
        return;
      }

      if (!e.ctrlKey && !e.metaKey && !e.altKey) {
        if (lower === "m" && !e.shiftKey) {
          e.preventDefault();
          if (state.axis === "youtube") {
            if (RYTM.youtubeAxis.currentVideo) RYTM.youtubeAxis.triggerHandoffToMusic();
            else switchAxis("music");
          } else {
            switchAxis("music");
          }
          return;
        }
        if (lower === "m" && e.shiftKey) {
          e.preventDefault();
          if (state.axis === "youtube") {
            RYTM.youtubeAxis.toggleMute?.();
          } else {
            const muted = !(state.snapshot && state.snapshot.muted);
            RYTM.api.setVolume({ muted }).then((s) => s && applySnapshot(s)).catch(() => {});
          }
          return;
        }
        if (lower === "v" && !e.shiftKey) {
          e.preventDefault();
          switchAxis("youtube", { handoff: true });
          return;
        }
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

      const inSlider = Boolean(
        e.target?.closest?.('input[type="range"], [role="slider"]')
        || document.activeElement?.matches?.('input[type="range"], [role="slider"]')
      );
      if (e.key === " ") { e.preventDefault(); togglePlayPause(); }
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
      else if (lower === "f") { e.preventDefault(); RYTM.miniPlayer.toggle(); }
    });
  }

  function setQueueDrawer(open) {
    state.queueOpen = Boolean(open);
    const drawer = document.getElementById("queueDrawer");
    const trigger = document.getElementById("dockQueueBtn");
    if (!drawer) return;
    if (state.queueOpen) {
      state.queueReturnFocus = document.activeElement;
    } else {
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
    drawer.inert = !state.queueOpen;
    drawer.setAttribute("aria-hidden", String(!state.queueOpen));
    trigger?.classList.toggle("active", state.queueOpen);
    trigger?.setAttribute("aria-expanded", String(state.queueOpen));
    if (state.queueOpen) document.getElementById("queueCloseBtn")?.focus();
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
      : (mode === "live" ? RYTM.i18n.t("status_connected") : mode);
    dot.title = label;
    dot.setAttribute("aria-label", label);
  }

  async function boot() {
    wireGlobalEvents();
    setQueueDrawer(state.queueOpen);
    buildDockWaveform("ultrafast");

    RYTM.api.on("connection", ({ mode }) => {
      state.connectionMode = mode;
      const dot = document.getElementById("connDot");
      if (!dot) return;
      dot.className = "status-dot" + (mode === "preview" ? " preview" : mode === "live" ? "" : " offline");
      syncConnDotTitle();
    });

    RYTM.api.on("state", (snap) => applySnapshot(snap));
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
            videoHint: buildSeedVideoFromSnapshot(h.media_id)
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
      updateSleepTimerUi();
      if (state.sleepPopoverOpen) renderSleepTimerPopover();
      if (state.repeatPopoverOpen) renderRepeatModePopover();
      syncDockUI();
      syncQueueUI({ force: true });
      syncMiniPlayerFromSnapshot(state.snapshot);
      updatePlaybackInfoPanel();
      const codecEl = document.getElementById("sidebarCodec");
      if (codecEl && !state.snapshot?.codec_info) {
        codecEl.textContent = RYTM.i18n.t("status_idle");
      }
      if (state.view === "stage") updateStageMeta();
      RYTM.themes?.applyThemeVisual?.(state.previewTheme || getCommittedTheme());
      if (state.themeStudioOpen) popoverStudioCtrl?.rerender?.();
      if (document.getElementById("settingsModal")?.classList.contains("open")) {
        openSettingsModal();
      }
      if (document.getElementById("shortcutsModal")?.classList.contains("open")) {
        openShortcutsModal();
      }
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
        const snap = await RYTM.api.play({ video: v, axis: "youtube" }).catch(() => null);
        if (snap) applySnapshot(snap);
        setAxisUI("youtube");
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
      openSettings: openSettingsModal,
      openThemeStudio: (mode) => openThemeStudio(mode),
      openCustomTheme: () => openThemeStudio("custom"),
      clearQueue: clearQueueAction,
      authSignIn: handleSignIn,
      switchAccount: () => handleSwitchAccount(),
      hibernate: () => triggerHibernate(),
      isYoutubeCinemaActive: () => isYoutubeEnabled() && Boolean(RYTM.youtubeAxis?.currentVideo),
      setTheme: (id) => commitTheme(id, { persist: true })
    });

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
      onHandoffToMusic: async (videoId, posMs) => {
        const sameBackendAudio = !isBrowserAudioMode(state.snapshot)
          && state.snapshot?.video_mode === "synced_native"
          && state.snapshot?.audio_media_id === videoId;
        await switchAxis("music", {
          mediaId: videoId,
          positionMs: sameBackendAudio ? null : posMs,
          handoff: true
        });
      }
    });

    RYTM.miniPlayer.init({
      prev: () => RYTM.api.prev().then((s) => s && applySnapshot(s)).catch((err) => showToast("error", err?.message || RYTM.i18n.t("err_playback"))),
      togglePlay: () => {
        if (state.axis === "youtube") RYTM.youtubeAxis.togglePlayPause?.();
        else togglePlayPause();
      },
      next: () => RYTM.api.next().then((s) => s && applySnapshot(s)).catch((err) => showToast("error", err?.message || RYTM.i18n.t("err_playback"))),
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
      ...loadedCfg,
      theme: normalizeThemeId(loadedCfg?.theme || "studio-noir"),
      ui_density: normalizeDensityId(loadedCfg?.ui_density || "standard"),
      album_art_adaptive_tint: Boolean(loadedCfg?.album_art_adaptive_tint),
      hide_shorts: loadedCfg?.hide_shorts !== false,
      video_preferred_quality: loadedCfg?.video_preferred_quality || "1080p",
      video_sync_native_audio: loadedCfg?.video_sync_native_audio !== false,
      wasapi_exclusive: Boolean(loadedCfg?.wasapi_exclusive)
    };

    commitTheme(state.config.theme, { persist: false });
    applyCurrentCustomTheme(state.config.custom_theme);
    applyDensitySetting(state.config.ui_density, { persist: false });
    setAdaptiveTintEnabled(state.config.album_art_adaptive_tint, { persist: false });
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
      await RYTM.youtubeAxis.activate(state.snapshot?.current_video?.id || null, state.snapshot?.position_ms || 0);
    } else {
      setAxisUI("music");
      navigateView("home");
    }

    setInterval(updateProgressTick, 140);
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
