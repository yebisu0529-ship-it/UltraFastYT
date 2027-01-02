(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  // Safe fallback: the 20 canonical UltraFastYT themes (matches themes.js).
  // Only used if window.RYTM.THEMES is not loaded yet; the live list is read
  // dynamically at rebuild time so Theme Studio additions always appear.
  const FALLBACK_THEMES = [
    { id: "studio-noir", label: "Studio Noir", desc: "Matte graphite studio console & warm brass" },
    { id: "kyoto-washi", label: "Kyoto Washi", desc: "Warm editorial washi paper & vermilion ink" },
    { id: "oled-ink", label: "OLED Ink", desc: "True #000000 black with razor hairline borders" },
    { id: "braun-atelier", label: "Braun Atelier", desc: "Tactile industrial aluminum & signal orange" },
    { id: "mcintosh-blue", label: "McIntosh Blue", desc: "Black glass faceplate & meter cyan blue" },
    { id: "nord-frost", label: "Nord Frost", desc: "Polar snow surface & deep fjord blue" },
    { id: "tokyo-rain", label: "Tokyo Rain", desc: "Wet midnight slate & cool rain blue" },
    { id: "sakura-dusk", label: "Sakura Dusk", desc: "Twilight plum charcoal & soft sakura rose" },
    { id: "matcha-zen", label: "Matcha Zen", desc: "Stone tea-house paper & deep Uji matcha" },
    { id: "amber-tape", label: "Amber Tape", desc: "Reel-to-reel charcoal & phosphor VU amber" },
    { id: "swiss-gallery", label: "Swiss Gallery", desc: "Gallery white grid & International red" },
    { id: "catppuccin-mocha", label: "Catppuccin Mocha", desc: "Velvet mocha dark & pastel mauve" },
    { id: "cyber-neon", label: "Cyber Neon", desc: "Deep cyber obsidian & electric cyan magenta" },
    { id: "sunset-lofi", label: "Sunset Lo-Fi", desc: "Warm dusk plum & analog amber coral" },
    { id: "emerald-vinyl", label: "Emerald Vinyl", desc: "Spruce lacquer dark & gold sleeve leaf" },
    { id: "aurora-glass", label: "Aurora Glass", desc: "Northern night indigo & boreal prism green" },
    { id: "crimson-studio", label: "Crimson Studio", desc: "Velvet booth crimson & warm rose metering" },
    { id: "pastel-cream", label: "Pastel Cream", desc: "Soft cream stationery & cobaltberry ink" },
    { id: "ocean-abyss", label: "Ocean Abyss", desc: "Hadal trench cobalt & bioluminescent teal" },
    { id: "monochrome-zen", label: "Monochrome Zen", desc: "Warm rice stone & sumi charcoal minimalism" }
  ];

  function tr(key, fallback, vars) {
    const val = RYTM.i18n?.t?.(key, vars);
    if (val && val !== key) return val;
    let str = fallback || key;
    if (vars) {
      for (const [k, v] of Object.entries(vars)) {
        str = str.replaceAll(`{${k}}`, String(v));
      }
    }
    return str;
  }

  function getThemeList() {
    const live = window.RYTM && Array.isArray(window.RYTM.THEMES) && window.RYTM.THEMES.length
      ? window.RYTM.THEMES
      : FALLBACK_THEMES;
    const loc = RYTM.i18n?.getLocale?.() || (document.documentElement.lang === "ja" ? "ja" : "en");
    return live.map((th) => {
      const enTitle = (th.title && typeof th.title === "object") ? (th.title.en || th.title.ja) : th.title;
      const locTitle = (th.title && typeof th.title === "object") ? (th.title[loc] || th.title.en || th.title.ja) : th.title;
      const themeKey = `theme_${String(th.id || "").replace(/-/g, "_")}`;
      const i18nLabel = tr(themeKey, locTitle || th.label || th.id);
      const desc = (th.desc && typeof th.desc === "object") ? (th.desc[loc] || th.desc.en || th.desc.ja) : th.desc;
      return {
        id: th.id,
        label: i18nLabel,
        searchText: `${i18nLabel} ${enTitle || ""} ${th.label || ""} ${th.id} ${desc || ""}`,
        desc: desc || th.category || tr("cmd_meta_theme", "Theme"),
        isDark: Boolean(th.isDark)
      };
    });
  }

  // Parse YouTube timestamp params: t=90, t=90s, t=1m30s, t=1h2m3s, t=1m30, t=2.5m.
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
      const m = /(?:^|[?&])t=([^&]+)/.exec(u.hash.replace(/^#/, ""));
      if (m) raw = m[1];
    }
    return raw ? parseTimestampToMs(raw) : 0;
  }

  function formatStartMs(ms) {
    const total = Math.round((ms || 0) / 1000);
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = total % 60;
    const ss = String(s).padStart(2, "0");
    return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
  }

  function extractYouTubeUrl(raw) {
    const text = (raw || "").trim();
    if (!/^https?:\/\//i.test(text)) return null;
    try {
      const u = new URL(text);
      const host = u.hostname.replace(/^www\./, "").toLowerCase();
      let id = null;
      if (host === "youtu.be") {
        id = u.pathname.split("/").filter(Boolean)[0] || null;
      } else if (host.endsWith("youtube.com")) {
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

  function formatMetaParts(...parts) {
    return parts
      .map((part) => String(part ?? "").trim())
      .filter(Boolean)
      .join(" · ");
  }

  function isAbortError(err) {
    return Boolean(err && (err.name === "AbortError" || err.code === 20));
  }

  class CommandPalette {
    constructor() {
      this.overlay = null;
      this.returnFocus = null;
      this.input = null;
      this.resultsEl = null;
      this.items = [];
      this.selectedIdx = 0;
      this.searchTimer = null;
      this.searchAbort = null;
      this.searchSeq = 0;
      this.remoteLoading = false;
      this.musicError = null;
      this.youtubeError = null;
      this.sourceFilter = "all";
      this.remoteMusic = [];
      this.remoteYoutube = [];
      this.hooks = {};
    }

    init(hooks) {
      this.hooks = hooks || {};
      this.overlay = document.getElementById("cmdPaletteOverlay");
      this.input = document.getElementById("cmdPaletteInput");
      this.resultsEl = document.getElementById("cmdPaletteResults");
      if (!this.overlay || !this.input || !this.resultsEl) return;

      RYTM.i18n?.onChange?.(() => {
        if (this.input) {
          this.input.placeholder = tr("cmd_placeholder", "Search Music, Library, YouTube, actions, or paste URL...");
        }
        if (this.isOpen()) this.rebuild();
      });

      this.overlay.addEventListener("click", (e) => {
        if (e.target === this.overlay) this.close();
      });

      this.input.addEventListener("input", () => {
        this.selectedIdx = 0;
        this.rebuild();
        this.scheduleRemoteSearch(this.input.value.trim());
      });

      this.input.addEventListener("keydown", (e) => {
        if (e.isComposing || e.keyCode === 229) return;
        if (e.key === "ArrowDown") {
          e.preventDefault();
          this.moveSelection(1);
        } else if (e.key === "ArrowUp") {
          e.preventDefault();
          this.moveSelection(-1);
        } else if (e.key === "Enter") {
          e.preventDefault();
          this.executeSelected();
        } else if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          this.close();
        }
      });
    }

    isOpen() {
      return Boolean(this.overlay && this.overlay.classList.contains("open"));
    }

    closeConflictingModals() {
      // Close other full-screen modal overlays so Ctrl+K is never occluded by a sibling backdrop.
      const modalIds = ["settingsModal", "shortcutsModal"];
      modalIds.forEach((id) => {
        const el = document.getElementById(id);
        if (el && el !== this.overlay) el.classList.remove("open");
      });
      document.querySelectorAll(".modal-overlay.open").forEach((el) => {
        if (el !== this.overlay) el.classList.remove("open");
      });
    }

    open(prefill = "") {
      if (!this.overlay || document.getElementById("setupModal")?.classList.contains("open")) return;
      if (!this.isOpen()) this.returnFocus = document.activeElement;
      this.closeConflictingModals();
      this.input.placeholder = tr("cmd_placeholder", "Search Music, Library, YouTube, actions, or paste URL...");
      this.input.value = prefill;
      this.selectedIdx = 0;
      this.sourceFilter = "all";
      this.remoteMusic = [];
      this.remoteYoutube = [];
      this.remoteLoading = false;
      this.musicError = null;
      this.youtubeError = null;
      this.overlay.classList.add("open");
      this.rebuild();
      this.input.focus({ preventScroll: true });
      if (prefill) this.scheduleRemoteSearch(prefill);
    }

    close() {
      if (!this.overlay) return;
      const focused = document.activeElement;
      const returnFocus = this.returnFocus;
      this.returnFocus = null;
      this.overlay.classList.remove("open");
      clearTimeout(this.searchTimer);
      this.searchTimer = null;
      if (this.searchAbort) {
        try { this.searchAbort.abort(); } catch (_) {}
        this.searchAbort = null;
      }
      this.searchSeq += 1;
      this.remoteLoading = false;
      if (this.overlay.contains(focused)) {
        focused.blur();
        returnFocus?.focus?.({ preventScroll: true });
      }
    }

    toggle() {
      if (this.isOpen()) this.close();
      else this.open();
    }

    scheduleRemoteSearch(q, { immediate = false } = {}) {
      clearTimeout(this.searchTimer);
      this.searchTimer = null;
      if (this.searchAbort) {
        try { this.searchAbort.abort(); } catch (_) {}
        this.searchAbort = null;
      }
      const seq = ++this.searchSeq;
      if (!q || q.length < 2 || extractYouTubeUrl(q)) {
        this.remoteMusic = [];
        this.remoteYoutube = [];
        this.remoteLoading = false;
        this.musicError = null;
        this.youtubeError = null;
        this.rebuild();
        return;
      }
      this.remoteMusic = [];
      this.remoteYoutube = [];
      this.musicError = null;
      this.youtubeError = null;
      this.remoteLoading = true;
      this.rebuild();

      const runSearch = async () => {
        if (seq !== this.searchSeq || !this.isOpen()) return;
        const controller = typeof AbortController !== "undefined" ? new AbortController() : null;
        this.searchAbort = controller;
        const reqOpts = controller ? { signal: controller.signal } : {};
        const ytEnabled = Boolean(this.hooks.isYoutubeEnabled && this.hooks.isYoutubeEnabled());
        const hideShorts = this.hooks.getHideShorts ? this.hooks.getHideShorts() : true;

        const musicPromise = RYTM.api.searchMusic(q, "all", reqOpts);
        const ytPromise = ytEnabled
          ? RYTM.api.searchYoutube(q, hideShorts, reqOpts)
          : Promise.resolve({ items: [] });

        const [musicSettled, ytSettled] = await Promise.allSettled([musicPromise, ytPromise]);
        if (seq !== this.searchSeq || (controller && controller.signal.aborted)) return;
        if (this.input.value.trim() !== q) return;

        if (musicSettled.status === "fulfilled") {
          const r = musicSettled.value;
          this.remoteMusic = ((r && r.tracks) || []).slice(0, 6);
          this.musicError = null;
        } else if (!isAbortError(musicSettled.reason)) {
          this.remoteMusic = [];
          this.musicError = tr("search_load_error", "Search failed. Check your connection and try again.");
        }

        if (ytEnabled) {
          if (ytSettled.status === "fulfilled") {
            const r = ytSettled.value;
            this.remoteYoutube = ((r && r.items) || []).slice(0, 5);
            this.youtubeError = null;
          } else if (!isAbortError(ytSettled.reason)) {
            this.remoteYoutube = [];
            this.youtubeError = tr("search_load_error", "Search failed. Check your connection and try again.");
          }
        } else {
          this.remoteYoutube = [];
          this.youtubeError = null;
        }

        this.remoteLoading = false;
        this.rebuild();
      };

      if (immediate) {
        runSearch();
      } else {
        this.searchTimer = setTimeout(runSearch, 220);
      }
    }

    rebuild() {
      const q = (this.input.value || "").trim();
      const ql = q.toLowerCase();
      const ytEnabled = Boolean(this.hooks.isYoutubeEnabled && this.hooks.isYoutubeEnabled());
      if (!ytEnabled && this.sourceFilter === "cinema") {
        this.sourceFilter = "all";
      }
      const filter = this.sourceFilter;
      const showMusic = filter === "all" || filter === "music";
      const showCinema = ytEnabled && (filter === "all" || filter === "cinema");
      const showGeneral = filter === "all";
      const groups = [];

      const parsedUrl = extractYouTubeUrl(q);
      if (parsedUrl) {
        const startSuffix = parsedUrl.startMs > 0 ? ` @ ${formatStartMs(parsedUrl.startMs)}` : "";
        const musicAxisLabel = tr("cmd_axis_music", "Music Axis");
        const ytAxisLabel = tr("cmd_axis_youtube", "YouTube Cinema");
        const urlActions = [
          {
            title: `${tr("cmd_url_play", "Play pasted URL directly")} (${parsedUrl.id})${startSuffix}`,
            meta: parsedUrl.isMusicUrl || !ytEnabled ? musicAxisLabel : ytAxisLabel,
            run: () => this.hooks.playUrlId && this.hooks.playUrlId(parsedUrl.id, parsedUrl.isMusicUrl || !ytEnabled ? "music" : "youtube", parsedUrl.startMs || 0)
          }
        ];
        if (ytEnabled) {
          const targetAxisLabel = parsedUrl.isMusicUrl ? ytAxisLabel : musicAxisLabel;
          urlActions.push({
            title: tr(
              "cmd_url_open_alt",
              `Open ${parsedUrl.id} in ${targetAxisLabel}${startSuffix}`,
              { id: parsedUrl.id, axis: targetAxisLabel, suffix: startSuffix }
            ),
            meta: tr("cmd_alt_axis", "Alternate Axis"),
            run: () => this.hooks.playUrlId && this.hooks.playUrlId(parsedUrl.id, parsedUrl.isMusicUrl ? "youtube" : "music", parsedUrl.startMs || 0)
          });
        }
        groups.push({ label: tr("cmd_group_url", "URL Auto-Play"), items: urlActions });
      }

      if (showMusic && this.remoteMusic.length) {
        groups.push({
          label: tr("cmd_group_music", "YouTube Music"),
          items: this.remoteMusic.map((trItem) => ({
            title: trItem.title,
            meta: formatMetaParts(trItem.artist, tr("axis_music", "Music")),
            run: () => this.hooks.playTrack && this.hooks.playTrack(trItem)
          }))
        });
      }

      if (showCinema && this.remoteYoutube.length) {
        groups.push({
          label: tr("cmd_group_youtube", "YouTube Cinema"),
          items: this.remoteYoutube.map((v) => ({
            title: v.title,
            meta: formatMetaParts(v.channel, tr("cmd_meta_cinema", "Cinema")),
            run: () => this.hooks.playVideo && this.hooks.playVideo(v)
          }))
        });
      }

      if (showMusic) {
        const localTracks = (this.hooks.getLocalLibrary ? this.hooks.getLocalLibrary() : [])
          .filter((trItem) => !ql || `${trItem.title} ${trItem.artist} ${trItem.album || ""}`.toLowerCase().includes(ql))
          .slice(0, 5);
        if (localTracks.length) {
          groups.push({
            label: tr("cmd_group_library", "Local Library"),
            items: localTracks.map((trItem) => ({
              title: trItem.title,
              meta: formatMetaParts(trItem.artist, trItem.is_liked ? tr("cmd_meta_liked", "Liked") : ""),
              run: () => this.hooks.playTrack && this.hooks.playTrack(trItem)
            }))
          });
        }
      }

      const actions = [
        { title: tr("cmd_play_pause", "Play / Pause"), meta: "Space", run: () => this.hooks.togglePlay && this.hooks.togglePlay() },
        // No global keyboard binding for next track exists (music axis maps
        // Space/←/→/L/E/Q/F only), so the accurate source is the dock button.
        { title: tr("cmd_next_track", "Next Track"), meta: tr("cmd_meta_dock_next", "Dock ▸▸"), run: () => this.hooks.next && this.hooks.next() },
        {
          title: tr("cmd_cycle_repeat", "Cycle Repeat Mode"),
          meta: tr("cmd_meta_repeat", "Repeat"),
          run: () => {
            if (typeof this.hooks.cycleRepeat === "function") this.hooks.cycleRepeat();
            else document.getElementById("dockRepeatBtn")?.click();
          }
        },
        {
          title: tr("cmd_clear_queue", "Clear Queue"),
          meta: tr("cmd_meta_queue", "Queue"),
          keywords: "clear queue empty reset キュー クリア",
          run: () => {
            if (typeof this.hooks.clearQueue === "function") this.hooks.clearQueue();
            else RYTM.api?.clearQueue?.().catch?.(() => {});
          }
        },
        ...((ytEnabled && (this.hooks.isYoutubeCinemaActive ? this.hooks.isYoutubeCinemaActive() : Boolean(RYTM.youtubeAxis?.currentVideo)))
          ? [
              { title: tr("cmd_yt_fullscreen", "YouTube Cinema Fullscreen"), meta: `${tr("cmd_meta_cinema", "Cinema")} · F`, keywords: "fullscreen cinema youtube", run: () => RYTM.youtubeAxis?.toggleFullscreen?.() },
              { title: tr("cmd_yt_theater", "YouTube Cinema Theater Mode"), meta: `${tr("cmd_meta_cinema", "Cinema")} · T`, keywords: "theater cinema youtube", run: () => RYTM.youtubeAxis?.toggleTheater?.() },
              { title: tr("cmd_yt_captions", "Toggle YouTube Cinema Captions"), meta: `${tr("cmd_meta_cinema", "Cinema")} · C`, keywords: "captions subtitles cc cinema youtube", run: () => RYTM.youtubeAxis?.toggleCaptions?.() }
            ]
          : []),
        { title: tr("discover_title", "Discovery Lab (Unheard Music & Popular Mixes)"), meta: tr("nav_discover", "Discover"), keywords: "discover unheard mixes radar", run: () => this.hooks.navigate && this.hooks.navigate("discover") },
        { title: tr("stage_title", "Lyrics Player"), meta: "L", keywords: "lyrics player stage 歌詞付き再生 歌詞", run: () => this.hooks.navigate && this.hooks.navigate("stage") },
        { title: tr("eq_title", "10-Band Parametric EQ Studio"), meta: "E", keywords: "eq equalizer bass", run: () => this.hooks.navigate && this.hooks.navigate("eq") },
        { title: tr("cache_title", "Offline LRU Audio Cache"), meta: tr("nav_cache", "LRU Cache"), keywords: "cache storage lru キャッシュ ストレージ", run: () => this.hooks.navigate && this.hooks.navigate("cache") },
        { title: tr("cmd_toggle_mini", "Toggle Mini-Player (360×112)"), meta: "Shift+F", keywords: "mini player compact", run: () => this.hooks.toggleMini && this.hooks.toggleMini() },
        {
          title: tr("theme_studio_title", "Open Theme Studio"),
          meta: tr("setting_theme", "Theme"),
          keywords: "theme studio preset colors appearance テーマ",
          run: () => {
            if (typeof this.hooks.openThemeStudio === "function") this.hooks.openThemeStudio();
            else document.getElementById("themeQuickBtn")?.click();
          }
        },
        {
          title: tr("cmd_open_custom_theme", "Open Custom Wallpaper / Theme Studio"),
          meta: tr("custom_theme_tab", "Custom & Wallpaper"),
          keywords: "custom wallpaper background image css theme カスタム 壁紙 背景",
          run: () => {
            if (typeof this.hooks.openCustomTheme === "function") {
              this.hooks.openCustomTheme();
              return;
            }
            if (typeof this.hooks.openThemeStudio === "function") this.hooks.openThemeStudio("custom");
            else document.getElementById("themeQuickBtn")?.click();
            requestAnimationFrame(() => {
              document.querySelector('#themeStudio [data-studio-mode="custom"]')?.click();
            });
          }
        },
        {
          title: tr("cmd_open_copilot", "Open AI Copilot"),
          meta: "Ctrl+J",
          run: () => {
            if (typeof this.hooks.openCopilot === "function") this.hooks.openCopilot();
            else if (typeof RYTM.aiAgent?.open === "function") RYTM.aiAgent.open();
            else if (typeof RYTM.aiAgent?.toggle === "function") RYTM.aiAgent.toggle();
            else if (document.getElementById("aiCopilotBtn")) document.getElementById("aiCopilotBtn").click();
            else if (typeof RYTM.copilot?.open === "function") RYTM.copilot.open();
            else if (typeof RYTM.copilot?.toggle === "function") RYTM.copilot.toggle();
            else if (document.getElementById("copilotOpenBtn")) document.getElementById("copilotOpenBtn").click();
            else if (document.getElementById("copilotBtn")) document.getElementById("copilotBtn").click();
            else if (document.getElementById("view-copilot") && typeof this.hooks.navigate === "function") this.hooks.navigate("copilot");
          }
        },
        { title: tr("auth.sign_in_cta", "Official YouTube Music Login"), meta: (RYTM.i18n?.platform || "windows") === "windows" ? "DPAPI" : tr("cloud.pill_dpapi", "Encrypted"), run: () => this.hooks.authSignIn && this.hooks.authSignIn() },
        {
          title: tr("auth.switch_account", "Switch Account"),
          meta: (RYTM.i18n?.platform || "windows") === "windows" ? "DPAPI" : tr("cloud.pill_dpapi", "Encrypted"),
          run: () => {
            if (typeof this.hooks.switchAccount === "function") this.hooks.switchAccount();
            else if (!RYTM.api?.ipc?.("switch_account") && typeof this.hooks.authSignIn === "function") this.hooks.authSignIn();
          }
        },
        { title: tr("cloud.liked", "YT Music Cloud Liked"), meta: tr("cmd_meta_cloud", "Cloud"), run: () => this.hooks.navigate && this.hooks.navigate("cloud-liked") },
        { title: tr("cloud.playlists", "YT Music Cloud Playlists"), meta: tr("cmd_meta_cloud", "Cloud"), run: () => this.hooks.navigate && this.hooks.navigate("cloud-playlists") },
        { title: tr("cmd_toggle_lang", "Toggle Language (EN / 日本語)"), meta: "i18n", run: () => this.hooks.toggleLang && this.hooks.toggleLang() },
        {
          title: tr("cmd_check_updates", "Check for Updates"),
          meta: tr("cmd_meta_update", "Update"),
          keywords: "update check version upgrade release アップデート 更新 バージョン 確認",
          run: () => {
            if (typeof this.hooks.checkForUpdates === "function") {
              this.hooks.checkForUpdates();
            } else if (typeof RYTM.app?.openUpdateSettings === "function") {
              RYTM.app.openUpdateSettings({ triggerUpdateCheck: true });
            } else if (typeof this.hooks.openSettings === "function") {
              this.hooks.openSettings({ focusUpdates: true, triggerUpdateCheck: true });
            }
          }
        },
        { title: tr("settings_title", "Open Settings"), meta: tr("cmd_meta_config", "Config"), run: () => this.hooks.openSettings && this.hooks.openSettings() },
        { title: tr("setup_title", "Hardware & sound setup"), meta: tr("cmd_meta_config", "Config"), run: () => this.hooks.openHardwareSetup && this.hooks.openHardwareSetup() },
        {
          title: tr("setting_tray", "Hibernate WebView to Tray (~12MB)"),
          meta: "IPC",
          run: () => (typeof this.hooks.hibernate === "function" ? this.hooks.hibernate() : RYTM.api.ipc("hibernate"))
        }
      ];
      if (ytEnabled) {
        actions.unshift({
          title: tr("cmd_switch_axis", "Switch Axis: Music ↔ YouTube"),
          meta: "Shift+M / V",
          run: () => this.hooks.toggleAxis && this.hooks.toggleAxis()
        });
        actions.push({
          title: RYTM.i18n?.getLocale?.() === "ja" ? "Talk風Live翻訳 (PLaMo)" : "Talk-style Live Translate (PLaMo)",
          meta: "Ctrl+Shift+L",
          keywords: "talk line translate plamo labs 翻訳 ライブ翻訳",
          run: () => this.hooks.toggleTalkTranslate && this.hooks.toggleTalkTranslate()
        });
      }
      if (showGeneral) {
        const matchedActions = actions.filter((a) => !ql || `${a.title} ${a.meta} ${a.keywords || ""}`.toLowerCase().includes(ql));
        if (matchedActions.length) groups.push({ label: tr("cmd_group_actions", "Quick Actions"), items: matchedActions });

        const matchedThemes = getThemeList().filter((th) => !ql || `${th.searchText} theme`.toLowerCase().includes(ql));
        if (matchedThemes.length) {
          groups.push({
            label: tr("cmd_group_themes", "UltraFastYT Themes"),
            items: matchedThemes.map((th) => ({
              title: th.label,
              meta: th.desc,
              run: () => this.hooks.setTheme && this.hooks.setTheme(th.id)
            }))
          });
        }
      }

      const nextItems = [];
      groups.forEach((g) => {
        g.items.forEach((item) => nextItems.push(item));
      });
      this.items = nextItems;
      this.selectedIdx = nextItems.length
        ? Math.max(0, Math.min(this.selectedIdx, nextItems.length - 1))
        : 0;

      const filterPills = [
        { id: "all", label: tr("cmd_filter_all", "All") },
        { id: "music", label: tr("cmd_filter_music", "Music") }
      ];
      if (ytEnabled) {
        filterPills.push({ id: "cinema", label: tr("cmd_filter_cinema", "Cinema") });
      }

      let html = `
        <div class="palette-filter-bar" role="tablist" style="display:flex;align-items:center;gap:6px;padding:4px 8px 8px;border-bottom:1px solid var(--border-hairline);margin-bottom:4px">
          ${filterPills.map((p) => {
            const active = this.sourceFilter === p.id;
            return `<button type="button" class="btn btn-sm ${active ? "btn-accent" : ""}" role="tab" aria-selected="${active ? "true" : "false"}" data-palette-filter="${p.id}" style="padding:3px 10px;font-size:11.5px;border-radius:999px">${escapeHtml(p.label)}</button>`;
          }).join("")}
        </div>
      `;

      if (this.remoteLoading) {
        html += `<div class="section-sub palette-loading" role="status" aria-live="polite" style="padding:10px 12px;display:flex;align-items:center;gap:8px">${escapeHtml(tr("search_loading", "Searching…"))}</div>`;
      }

      const activeErrors = [];
      if (showMusic && this.musicError) {
        activeErrors.push(`${tr("cmd_group_music", "YouTube Music")}: ${this.musicError}`);
      }
      if (showCinema && this.youtubeError) {
        activeErrors.push(`${tr("cmd_group_youtube", "YouTube Cinema")}: ${this.youtubeError}`);
      }
      if (activeErrors.length) {
        html += `
          <div class="inline-error-banner" role="alert" style="display:flex;align-items:center;justify-content:space-between;gap:10px;padding:9px 12px;margin:4px 6px;border-radius:var(--radius-md);border:1px solid color-mix(in srgb, var(--danger, #f0606d) 40%, transparent);background:color-mix(in srgb, var(--danger, #f0606d) 10%, var(--bg-well, transparent));font-size:12px">
            <span>${escapeHtml(activeErrors.join(" / "))}</span>
            <button type="button" class="btn btn-sm" data-palette-retry>${escapeHtml(tr("common_retry", "Retry"))}</button>
          </div>
        `;
      }

      let idx = 0;
      groups.forEach((g) => {
        html += `<div class="palette-group">${escapeHtml(g.label)}</div>`;
        g.items.forEach((item) => {
          html += `
            <div class="palette-item ${idx === this.selectedIdx ? "selected" : ""}" data-pidx="${idx}">
              <span class="truncate" style="font-weight:550">${escapeHtml(item.title)}</span>
              ${item.meta ? `<span class="kbd-chip" style="white-space:nowrap;flex-shrink:0;max-width:220px;overflow:hidden;text-overflow:ellipsis">${escapeHtml(item.meta)}</span>` : ""}
            </div>
          `;
          idx += 1;
        });
      });

      if (!this.items.length && !this.remoteLoading && !activeErrors.length) {
        html += `<div class="section-sub" style="padding:18px 12px">${escapeHtml(tr("cmd_empty", "No matching commands or tracks."))}</div>`;
      }

      this.resultsEl.innerHTML = html;
      this.resultsEl.querySelectorAll("[data-palette-filter]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          e.stopPropagation();
          this.sourceFilter = btn.dataset.paletteFilter || "all";
          this.selectedIdx = 0;
          this.rebuild();
          this.input?.focus();
        });
      });
      this.resultsEl.querySelector("[data-palette-retry]")?.addEventListener("click", (e) => {
        e.stopPropagation();
        this.scheduleRemoteSearch(this.input.value.trim(), { immediate: true });
      });
      this.resultsEl.querySelectorAll("[data-pidx]").forEach((el) => {
        el.addEventListener("click", (e) => {
          e.stopPropagation();
          this.selectedIdx = Number(el.dataset.pidx);
          this.executeSelected();
        });
      });
    }

    moveSelection(delta) {
      if (!this.items.length) {
        this.selectedIdx = 0;
        return;
      }
      const clamped = Math.max(0, Math.min(this.selectedIdx, this.items.length - 1));
      this.selectedIdx = (clamped + delta + this.items.length) % this.items.length;
      this.resultsEl.querySelectorAll("[data-pidx]").forEach((el) => {
        const active = Number(el.dataset.pidx) === this.selectedIdx;
        el.classList.toggle("selected", active);
        if (active) el.scrollIntoView({ block: "nearest" });
      });
    }

    executeSelected() {
      if (!this.items.length) return;
      const idx = Math.max(0, Math.min(this.selectedIdx, this.items.length - 1));
      const item = this.items[idx];
      if (!item) return;
      this.close();
      item.run();
    }
  }

  function escapeHtml(s) {
    return String(s ?? "")
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;");
  }

  RYTM.commandPalette = new CommandPalette();
  // RYTM.THEMES intentionally left untouched here: themes.js owns the canonical
  // 20-theme registry and must never be overwritten by the palette again.
})();
