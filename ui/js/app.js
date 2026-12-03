(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const THEME_LABELS = {
    "obsidian-vinyl": "Obsidian",
    "kyoto-paper": "Kyoto",
    "oled-pure": "OLED",
    "phosphor-studio": "Studio"
  };

  const THEME_ORDER = ["obsidian-vinyl", "kyoto-paper", "oled-pure", "phosphor-studio"];
  const SB_VIDEO_CATS = ["sponsor", "selfpromo", "interaction", "intro", "outro", "music_offtopic"];

  const state = {
    health: { ram_mb: 34.2, rustyoutube_compiled: true, youtube_axis_enabled: true, axis: "music" },
    config: null,
    snapshot: null,
    axis: "music",
    view: "home",
    chartsCountry: "JP",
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
    pendingPreviewSignIn: false,
    cloudLiked: [],
    cloudPlaylists: [],
    cloudHistory: [],
    cloudLoaded: false,
    cloudLoading: false,
    cloudError: null,
    activeCloudPlaylist: null,
    sponsorSegments: [],
    queueOpen: false,
    lastTrackId: null,
    lastPosSyncAt: Date.now(),
    lastSyncedPosMs: 0,
    abPendingA: null
  };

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
    const valid = THEME_ORDER.includes(themeId) ? themeId : "obsidian-vinyl";
    document.documentElement.setAttribute("data-theme", valid);
    const btn = document.getElementById("themeQuickBtn");
    if (btn) btn.textContent = THEME_LABELS[valid] || valid;
    if (state.config) state.config.theme = valid;
    setTimeout(() => RYTM.visualizer.refreshThemeColors(), 20);
  }

  function applyPalette(palette) {
    if (!palette) return;
    const root = document.documentElement.style;
    if (palette.ambient_primary) root.setProperty("--ambient-primary", palette.ambient_primary);
    if (palette.ambient_secondary) root.setProperty("--ambient-secondary", palette.ambient_secondary);
    if (palette.surface_tint) root.setProperty("--surface-tint", palette.surface_tint);
    const theme = document.documentElement.getAttribute("data-theme");
    if (palette.accent_luminous && theme !== "phosphor-studio" && theme !== "kyoto-paper") {
      root.setProperty("--accent-luminous", palette.accent_luminous);
    } else {
      root.removeProperty("--accent-luminous");
    }
    setTimeout(() => RYTM.visualizer.refreshThemeColors(), 20);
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

  async function switchAxis(targetAxis, { mediaId = null, positionMs = null } = {}) {
    const norm = RYTM.api.normalizeAxis(targetAxis);
    if (norm === "youtube" && !isYoutubeEnabled()) {
      showToast("warn", RYTM.i18n.t("yt_disabled_msg"));
      return;
    }
    if (norm === state.axis && !mediaId) return;

    const currentPos = state.axis === "youtube"
      ? RYTM.youtubeAxis.getCurrentPositionMs()
      : getInterpolatedPosMs();
    const pos = typeof positionMs === "number" ? positionMs : Math.floor(currentPos);
    const id = mediaId
      || (state.axis === "youtube" ? RYTM.youtubeAxis.currentVideo?.id : state.snapshot?.current_track?.id)
      || null;

    let handoffSent = false;
    if (id) {
      try {
        const snap = await RYTM.api.handoff(norm, id, pos);
        handoffSent = true;
        applySnapshot(snap);
      } catch (err) {
        showToast("error", err.message || "Handoff failed");
      }
    }

    setAxisUI(norm);
    if (norm === "youtube") {
      await RYTM.youtubeAxis.activate(id, pos, { notifyBackend: !handoffSent });
    }
  }

  function navigateView(view) {
    if (state.axis === "youtube") setAxisUI("music");
    state.view = view;
    document.querySelectorAll("#musicNav [data-view]").forEach((btn) => {
      btn.classList.toggle("active", btn.dataset.view === view);
    });
    document.querySelectorAll("#musicViews .view-panel").forEach((sec) => {
      sec.classList.toggle("active", sec.id === `view-${view}`);
    });

    if (view === "home") renderHomeView();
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
      navDot.classList.toggle("online", Boolean(auth.signed_in));
      navDot.title = auth.signed_in ? `${t("auth.signed_in")}: ${authDisplayName(auth)}` : t("auth.signed_out");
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
    pop.querySelector('[data-auth-action="switch"]')?.addEventListener("click", () => handleSignIn());
    pop.querySelector('[data-auth-action="signout"]')?.addEventListener("click", () => handleSignOut());
    setAccountMenuOpen(state.accountMenuOpen);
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

  function applySnapshot(snap) {
    if (!snap) return;
    state.snapshot = snap;
    state.lastSyncedPosMs = snap.position_ms || 0;
    state.lastPosSyncAt = Date.now();

    const playing = isPlayingSnapshot(snap);
    document.body.classList.toggle("is-playing", playing);

    const snapAxis = RYTM.api.normalizeAxis(snap.axis);
    if (snapAxis === "youtube" && isYoutubeEnabled()) {
      if (state.axis !== "youtube") setAxisUI("youtube");
      const vid = snap.current_video?.id || null;
      if (vid && RYTM.youtubeAxis.currentVideo?.id !== vid && RYTM.youtubeAxis.loadingVideoId !== vid) {
        RYTM.youtubeAxis.activate(vid, snap.position_ms || 0, { notifyBackend: false });
      }
    } else if (snapAxis === "music" && state.axis === "youtube") {
      setAxisUI("music");
    }

    if (snap.ram_mb > 0) {
      const ramEl = document.getElementById("ramValue");
      if (ramEl) ramEl.textContent = `${snap.ram_mb.toFixed(1)} MB`;
    }
    const engEl = document.getElementById("sidebarEngine");
    const codecEl = document.getElementById("sidebarCodec");
    if (engEl && snap.audio_engine) engEl.textContent = snap.audio_engine.replace("rust-", "");
    if (codecEl && snap.codec_info) codecEl.textContent = snap.codec_info;

    if (snap.palette) applyPalette(snap.palette);
    if (snap.eq) RYTM.eqStudio.setEq(snap.eq, state.view === "eq");

    const track = snap.current_track;
    if (track && track.id !== state.lastTrackId) {
      state.lastTrackId = track.id;
      onTrackChanged(track);
    }

    syncDockUI();
    syncQueueUI();
    RYTM.miniPlayer.sync(snap);
    syncFallbackAudio(snap);

    if (state.view === "home") updateHomeHero();
    if (state.view === "stage") updateStageMeta();
  }

  async function onTrackChanged(track) {
    RYTM.lyrics.loadForTrack(track);
    buildDockWaveform(track.id);
    try {
      const pal = await RYTM.api.getPalette(track.id, track.thumbnail_url);
      if (state.lastTrackId === track.id && pal) applyPalette(pal);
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

  function syncFallbackAudio(snap) {
    const audioEl = document.getElementById("fallbackAudio");
    if (!audioEl) return;
    const useWebAudio = isBrowserAudioMode(snap);
    if (!useWebAudio || RYTM.api.previewMode || state.axis !== "music" || !snap.current_track) {
      if (!audioEl.paused) audioEl.pause();
      return;
    }
    const desiredSrc = RYTM.api.audioStreamUrl(snap.current_track.id);
    const targetSec = Math.max(0, (snap.position_ms || 0) / 1000);
    if (audioEl.dataset.trackId !== snap.current_track.id) {
      audioEl.dataset.trackId = snap.current_track.id;
      audioEl.src = desiredSrc;
      if (targetSec > 0) {
        audioEl.addEventListener("loadedmetadata", () => {
          if (Number.isFinite(audioEl.duration)) {
            audioEl.currentTime = Math.min(audioEl.duration, targetSec);
          }
        }, { once: true });
      }
    } else if (Number.isFinite(audioEl.currentTime) && Math.abs(audioEl.currentTime - targetSec) > 1.8) {
      audioEl.currentTime = targetSec;
    }
    audioEl.volume = snap.muted ? 0 : Math.max(0, Math.min(1, snap.volume ?? 0.85));
    audioEl.playbackRate = snap.playback_rate || 1.0;
    const playing = isPlayingSnapshot(snap);
    if (playing && audioEl.paused) audioEl.play().catch(() => {});
    else if (!playing && !audioEl.paused) audioEl.pause();
  }

  // =========================================================================
  // Floating Acoustic Dock & Waveform Scrubber
  // =========================================================================
  function buildDockWaveform(seedStr = "rytm") {
    const wf = document.getElementById("dockWaveform");
    if (!wf) return;
    let seed = 0;
    for (let i = 0; i < seedStr.length; i++) seed = (seed * 31 + seedStr.charCodeAt(i)) >>> 0;
    const overlay = document.getElementById("dockSbOverlay");
    wf.innerHTML = "";
    const count = 56;
    for (let i = 0; i < count; i++) {
      const bar = document.createElement("i");
      const n = Math.abs(Math.sin((i + 1) * 0.41 + (seed % 17)) * Math.cos((i + 3) * 0.19 + (seed % 7)));
      bar.style.height = `${Math.round(24 + n * 76)}%`;
      wf.appendChild(bar);
    }
    if (overlay) wf.appendChild(overlay);
    renderDockSponsorMarkers();
  }

  function renderDockSponsorMarkers() {
    const overlay = document.getElementById("dockSbOverlay");
    const dur = state.snapshot?.duration_ms || state.snapshot?.current_track?.duration_ms || 0;
    if (!overlay || !dur) return;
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
    if (art) art.src = (tr && tr.thumbnail_url) || RYTM.svgArt("#36267d", "#d48d48", "RYTM");
    const title = document.getElementById("dockTitle");
    const artist = document.getElementById("dockArtist");
    if (title) title.textContent = tr ? tr.title : "Select a track";
    if (artist) artist.textContent = tr ? `${tr.artist}${tr.is_cached ? " · CACHE" : ""}` : "RYTM Audiophile Engine";

    const playIcon = document.getElementById("dockPlayIcon");
    if (playIcon) {
      playIcon.innerHTML = playing
        ? '<rect x="6" y="4" width="4" height="16"/><rect x="14" y="4" width="4" height="16"/>'
        : '<polygon points="7 4 20 12 7 20 7 4"/>';
    }

    const likeBtn = document.getElementById("dockLikeBtn");
    if (likeBtn) {
      const liked = Boolean(tr && tr.is_liked);
      likeBtn.classList.toggle("active", liked);
      likeBtn.style.color = liked ? "var(--danger)" : "";
    }

    const q = snap.queue || {};
    document.getElementById("dockShuffleBtn")?.classList.toggle("active", Boolean(q.shuffle));
    const repBtn = document.getElementById("dockRepeatBtn");
    if (repBtn) {
      repBtn.classList.toggle("active", q.repeat && q.repeat !== "off");
      repBtn.title = `Repeat: ${q.repeat || "off"}`;
    }

    const vol = document.getElementById("dockVolume");
    if (vol && document.activeElement !== vol) {
      vol.value = String(Math.round((snap.muted ? 0 : (snap.volume ?? 0.85)) * 100));
    }
    document.getElementById("dockMuteBtn")?.classList.toggle("active", Boolean(snap.muted));

    updateProgressTick();
  }

  function updateProgressTick() {
    if (!state.snapshot || state.axis !== "music") return;
    const pos = getInterpolatedPosMs();
    const dur = state.snapshot.duration_ms || state.snapshot.current_track?.duration_ms || 0;

    const curEl = document.getElementById("dockCurTime");
    const durEl = document.getElementById("dockDurTime");
    if (curEl) curEl.textContent = fmtTime(pos);
    if (durEl) durEl.textContent = fmtTime(dur);

    const ratio = dur > 0 ? Math.max(0, Math.min(1, pos / dur)) : 0;
    const bars = document.querySelectorAll("#dockWaveform > i");
    const playedCount = Math.round(ratio * bars.length);
    bars.forEach((b, i) => b.classList.toggle("played", i < playedCount));

    if (state.view === "stage") RYTM.lyrics.updateTime(pos);
    if (RYTM.miniPlayer.enabled) {
      RYTM.miniPlayer.progress = ratio;
      const mt = document.getElementById("miniTime");
      if (mt) mt.textContent = fmtTime(pos);
      RYTM.miniPlayer.drawWave();
    }
  }

  // =========================================================================
  // Slide-Over Queue Drawer with Drag-and-Drop Reorder
  // =========================================================================
  function syncQueueUI() {
    const q = state.snapshot?.queue || { items: [], current_index: null, autoplay_radio: true };
    const list = document.getElementById("queueList");
    const radioSwitch = document.getElementById("smartRadioToggle");
    const sub = document.getElementById("queueSubtitle");
    if (radioSwitch) {
      radioSwitch.classList.toggle("on", Boolean(q.autoplay_radio));
      radioSwitch.setAttribute("aria-checked", String(Boolean(q.autoplay_radio)));
    }
    if (sub) sub.textContent = `${q.items.length} tracks · ${RYTM.i18n.t("queue_drag_hint")}`;
    if (!list) return;

    if (!q.items.length) {
      list.innerHTML = `<div class="section-sub" style="padding:18px 8px">${RYTM.i18n.t("empty_queue")}</div>`;
      return;
    }

    let dragFromIdx = null;
    list.innerHTML = q.items.map((tr, i) => `
      <div class="queue-item ${i === q.current_index ? "current" : ""}" draggable="true" data-qidx="${i}">
        <span class="mono" style="font-size:10px;color:var(--text-muted)">${String(i + 1).padStart(2, "0")}</span>
        <img class="queue-thumb" src="${escapeAttr(tr.thumbnail_url)}" alt="">
        <div style="min-width:0" data-qplay="${i}">
          <div class="truncate" style="font-size:12.5px;font-weight:600">${escapeHtml(tr.title)}</div>
          <div class="truncate" style="font-size:11px;color:var(--text-secondary)">${escapeHtml(tr.artist)}</div>
        </div>
        <button class="tb-icon-btn" data-qdel="${i}" type="button" style="width:24px;height:24px" title="Remove">×</button>
      </div>
    `).join("");

    list.querySelectorAll(".queue-item").forEach((row) => {
      const idx = Number(row.dataset.qidx);
      row.addEventListener("dragstart", (e) => {
        dragFromIdx = idx;
        e.dataTransfer.effectAllowed = "move";
      });
      row.addEventListener("dragover", (e) => {
        e.preventDefault();
        row.classList.add("drag-over");
      });
      row.addEventListener("dragleave", () => row.classList.remove("drag-over"));
      row.addEventListener("drop", async (e) => {
        e.preventDefault();
        row.classList.remove("drag-over");
        if (dragFromIdx === null || dragFromIdx === idx) return;
        const from = dragFromIdx;
        dragFromIdx = null;
        const nextQueue = await RYTM.api.reorderQueue(from, idx).catch(() => null);
        if (nextQueue && state.snapshot) {
          state.snapshot.queue = nextQueue;
          syncQueueUI();
        }
      });
    });

    list.querySelectorAll("[data-qplay]").forEach((el) => {
      el.addEventListener("click", () => {
        const tr = q.items[Number(el.dataset.qplay)];
        if (tr) playTrack(tr);
      });
    });

    list.querySelectorAll("[data-qdel]").forEach((btn) => {
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        const nextQueue = await RYTM.api.removeQueueIndex(Number(btn.dataset.qdel)).catch(() => null);
        if (nextQueue && state.snapshot) {
          state.snapshot.queue = nextQueue;
          syncQueueUI();
        }
      });
    });
  }

  // =========================================================================
  // Music Views Rendering
  // =========================================================================
  async function loadHomeData() {
    state.homeData = await RYTM.api.getMusicHome().catch(() => ({ quick_picks: [], sections: [], featured_playlists: [] }));
    if (state.view === "home") renderHomeView();
  }

  const loadHome = loadHomeData;

  function renderHomeView() {
    const el = document.getElementById("view-home");
    if (!el) return;
    const t = RYTM.i18n.t;
    const home = state.homeData || { quick_picks: [], sections: [], featured_playlists: [] };
    const lead = state.snapshot?.current_track || home.quick_picks[0];
    const mode = RYTM.visualizer.getMode();

    el.innerHTML = `
      <div class="hero-bento">
        <div class="hero-card" id="homeHeroCard">
          <img class="hero-art" id="homeHeroArt" src="${escapeAttr((lead && lead.thumbnail_url) || RYTM.svgArt("#4b32b8", "#e59a50", "RYTM"))}" alt="">
          <div class="hero-info">
            <span class="hero-kicker">KODAMA ACOUSTIC ENGINE · OKLCH LIVE</span>
            <h1 class="hero-title truncate" id="homeHeroTitle">${escapeHtml(lead ? lead.title : "RustYouTubeMusic")}</h1>
            <div class="hero-artist truncate" id="homeHeroArtist">${escapeHtml(lead ? `${lead.artist}${lead.album ? ` · ${lead.album}` : ""}` : "Audiophile desktop streaming")}</div>
            <div class="hero-actions">
              <button class="btn btn-accent" id="homePlayLeadBtn" type="button">${t("play_now")}</button>
              <button class="btn" id="homeRadioBtn" type="button">${t("start_radio")} ∞</button>
              ${isYoutubeEnabled() ? `<button class="btn" id="homeWatchVidBtn" type="button">${t("play_video_axis")}</button>` : ""}
            </div>
          </div>
        </div>

        <div class="viz-mini-card">
          <div class="viz-meta-row">
            <span>64-BAND SPECTRUM FFT</span>
            <div class="chip-row">
              ${["silk", "bars", "vinyl", "off"].map((m) => `
                <button class="chip ${mode === m ? "active" : ""}" data-viz-mode="${m}" style="padding:2px 8px;font-size:10.5px" type="button">${t(`viz_${m}`)}</button>
              `).join("")}
            </div>
          </div>
          <div class="viz-canvas-wrap"><canvas id="homeVizCanvas"></canvas></div>
          <div class="viz-meta-row">
            <span id="homeVizCodec">${escapeHtml(state.snapshot?.codec_info || "AAC 44.1kHz")}</span>
            <span id="homeVizSource" style="color:var(--accent-secondary)">${state.snapshot?.cache_hit ? "LRU CACHE HIT" : "STREAMING"}</span>
          </div>
        </div>
      </div>

      <div>
        <div class="section-bar" style="margin-bottom:12px">
          <h2 class="section-title">${t("quick_picks")}</h2>
          <span class="section-sub">${home.quick_picks.length} tracks</span>
        </div>
        <div class="card-grid" id="homeQuickGrid">
          ${home.quick_picks.map((tr) => trackCardHtml(tr)).join("")}
        </div>
      </div>

      ${(home.featured_playlists || []).length ? `
        <div>
          <div class="section-bar" style="margin-bottom:12px">
            <h2 class="section-title">${t("featured_playlists")}</h2>
          </div>
          <div class="card-grid">
            ${home.featured_playlists.map((pl) => `
              <div class="media-card" data-pl-open="${escapeAttr(pl.id)}">
                <div class="media-thumb-wrap"><img class="media-thumb" src="${escapeAttr(pl.thumbnail_url)}" alt=""></div>
                <div class="media-title truncate">${escapeHtml(pl.title)}</div>
                <div class="media-sub truncate">${escapeHtml(pl.subtitle || "")}</div>
              </div>
            `).join("")}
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
    `;

    RYTM.visualizer.register("home", document.getElementById("homeVizCanvas"));

    el.querySelector("#homePlayLeadBtn")?.addEventListener("click", () => {
      if (state.snapshot?.current_track) togglePlayPause();
      else if (lead) playTrack(lead);
    });
    el.querySelector("#homeRadioBtn")?.addEventListener("click", () => lead && startSmartRadio(lead));
    el.querySelector("#homeWatchVidBtn")?.addEventListener("click", () => switchAxis("youtube"));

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
      card.addEventListener("click", async () => {
        const pl = await RYTM.api.getMusicPlaylist(card.dataset.plOpen).catch(() => null);
        if (pl && pl.tracks && pl.tracks.length) {
          setAxisUI("music");
          await RYTM.api.updateQueue({ tracks: pl.tracks, play_now: true }).catch(() => {});
          const snap = await RYTM.api.getPlayerState().catch(() => null);
          if (snap) applySnapshot(snap);
        } else {
          navigateView("playlists");
        }
      });
    });
  }

  function updateHomeHero() {
    const tr = state.snapshot?.current_track;
    const codecEl = document.getElementById("homeVizCodec");
    const srcEl = document.getElementById("homeVizSource");
    if (codecEl) codecEl.textContent = state.snapshot?.codec_info || "AAC 44.1kHz";
    if (srcEl) srcEl.textContent = state.snapshot?.cache_hit ? "LRU CACHE HIT" : "STREAMING";
    if (!tr) return;
    const art = document.getElementById("homeHeroArt");
    const title = document.getElementById("homeHeroTitle");
    const artist = document.getElementById("homeHeroArtist");
    if (art && tr.thumbnail_url) art.src = tr.thumbnail_url;
    if (title) title.textContent = tr.title;
    if (artist) artist.textContent = `${tr.artist}${tr.album ? ` · ${tr.album}` : ""}`;
  }

  async function loadAndRenderExplore() {
    const el = document.getElementById("view-explore");
    if (!el) return;
    const t = RYTM.i18n.t;
    state.chartsData = await RYTM.api.getMusicCharts(state.chartsCountry).catch(() => ({
      country: state.chartsCountry, top_tracks: [], trending_videos: [], genres: []
    }));
    const d = state.chartsData;
    const countries = ["JP", "US", "GB", "KR", "DE"];

    el.innerHTML = `
      <div class="section-bar">
        <h2 class="section-title">${t("charts_title")}</h2>
        <div class="chip-row">
          ${countries.map((c) => `<button class="chip ${c === state.chartsCountry ? "active" : ""}" data-country="${c}" type="button">${c}</button>`).join("")}
        </div>
      </div>

      ${(d.genres || []).length ? `
        <div class="chip-row">
          ${d.genres.map((g) => `<button class="chip" data-genre="${escapeAttr(g)}" type="button">${escapeHtml(g)}</button>`).join("")}
        </div>
      ` : ""}

      <div>
        <h3 style="font-size:15px;margin-bottom:10px">${t("top_tracks")} (${escapeHtml(d.country)})</h3>
        <div class="track-list">${d.top_tracks.map((tr, i) => trackRowHtml(tr, i)).join("")}</div>
      </div>

      ${(d.trending_videos || []).length ? `
        <div>
          <h3 style="font-size:15px;margin-bottom:10px">${t("trending_videos")}</h3>
          <div class="card-grid">${d.trending_videos.map((tr) => trackCardHtml(tr)).join("")}</div>
        </div>
      ` : ""}
    `;

    el.querySelectorAll("[data-country]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.chartsCountry = btn.dataset.country;
        loadAndRenderExplore();
      });
    });

    el.querySelectorAll("[data-genre]").forEach((btn) => {
      btn.addEventListener("click", () => RYTM.commandPalette.open(btn.dataset.genre));
    });

    bindTrackRows(el, d.top_tracks);
    bindTrackCards(el, d.trending_videos || []);
  }

  function renderStageView() {
    const el = document.getElementById("view-stage");
    if (!el) return;
    const t = RYTM.i18n.t;
    const tr = state.snapshot?.current_track;
    const mode = RYTM.visualizer.getMode();

    el.innerHTML = `
      <div class="stage-grid">
        <div class="stage-left">
          <div class="stage-cover-wrap">
            <img class="stage-cover" id="stageCoverImg" src="${escapeAttr((tr && tr.thumbnail_url) || RYTM.svgArt("#4b32b8", "#e59a50", "STAGE"))}" alt="">
          </div>
          <div style="text-align:center;max-width:100%">
            <h2 id="stageTrackTitle" class="truncate" style="font-size:21px;font-weight:700">${escapeHtml(tr ? tr.title : "Idle")}</h2>
            <div id="stageTrackArtist" class="section-sub truncate">${escapeHtml(tr ? tr.artist : "Select a track")}</div>
          </div>
          <div class="chip-row">
            ${["silk", "bars", "vinyl", "off"].map((m) => `
              <button class="chip ${mode === m ? "active" : ""}" data-stage-viz="${m}" type="button">${t(`viz_${m}`)}</button>
            `).join("")}
            <button class="chip" id="stageAbBtn" type="button">${state.snapshot?.ab_loop ? "Clear A-B" : (state.abPendingA !== null ? "Set B" : "A-B Loop")}</button>
          </div>
          <div class="stage-viz-box"><canvas id="stageVizCanvas"></canvas></div>
        </div>

        <div class="stage-lyrics-panel" id="lyricsStageMount"></div>
      </div>
    `;

    RYTM.visualizer.register("stage", document.getElementById("stageVizCanvas"));
    RYTM.lyrics.mount(document.getElementById("lyricsStageMount"), {
      onSeek: (ms) => seekTo(ms)
    });
    if (tr) RYTM.lyrics.loadForTrack(tr);

    el.querySelectorAll("[data-stage-viz]").forEach((btn) => {
      btn.addEventListener("click", () => {
        RYTM.visualizer.setMode(btn.dataset.stageViz);
        el.querySelectorAll("[data-stage-viz]").forEach((b) => b.classList.toggle("active", b === btn));
      });
    });

    el.querySelector("#stageAbBtn")?.addEventListener("click", async () => {
      const now = Math.floor(getInterpolatedPosMs());
      if (state.snapshot?.ab_loop) {
        state.abPendingA = null;
        const snap = await RYTM.api.setAbLoop({ clear: true }).catch(() => null);
        if (snap) applySnapshot(snap);
      } else if (state.abPendingA === null) {
        state.abPendingA = now;
        showToast("info", `A-Loop point set at ${fmtTime(now)}`);
      } else {
        const a = Math.min(state.abPendingA, now);
        const b = Math.max(state.abPendingA + 1000, now);
        state.abPendingA = null;
        const snap = await RYTM.api.setAbLoop({ a_ms: a, b_ms: b }).catch(() => null);
        if (snap) applySnapshot(snap);
      }
      renderDockSponsorMarkers();
      renderStageView();
    });
  }

  function updateStageMeta() {
    const tr = state.snapshot?.current_track;
    if (!tr) return;
    const img = document.getElementById("stageCoverImg");
    const title = document.getElementById("stageTrackTitle");
    const artist = document.getElementById("stageTrackArtist");
    if (img && tr.thumbnail_url) img.src = tr.thumbnail_url;
    if (title) title.textContent = tr.title;
    if (artist) artist.textContent = tr.artist;
  }

  function renderEqView() {
    const el = document.getElementById("view-eq");
    if (!el) return;
    RYTM.eqStudio.mount(el, {
      eq: state.snapshot?.eq || state.config?.eq,
      onChange: async (nextEq) => {
        const snap = await RYTM.api.setEq(nextEq).catch(() => null);
        if (snap) applySnapshot(snap);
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
      setAxisUI("music");
      await RYTM.api.updateQueue({ tracks: state.likedTracks, play_now: true }).catch(() => {});
      const snap = await RYTM.api.getPlayerState().catch(() => null);
      if (snap) applySnapshot(snap);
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
          <input class="text-input" id="newPlName" type="text" placeholder="${escapeAttr(t("playlist_name_placeholder"))}" style="min-width:210px">
          <button class="btn btn-accent btn-sm" type="submit">${t("create_playlist")}</button>
        </form>
      </div>
      <div style="display:flex;flex-direction:column;gap:14px">
        ${state.playlists.map((pl) => `
          <div class="control-card">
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
            <div class="track-list">${(pl.tracks || []).map((tr, i) => trackRowHtml(tr, i)).join("")}</div>
          </div>
        `).join("")}
      </div>
    `;

    bindLibraryScopeSwitch(el);
    el.querySelector("#createPlForm")?.addEventListener("submit", async (e) => {
      e.preventDefault();
      const name = el.querySelector("#newPlName").value.trim();
      if (!name) return;
      await RYTM.api.createPlaylist(name, null, state.snapshot?.current_track ? [state.snapshot.current_track] : []).catch(() => {});
      loadAndRenderPlaylists();
    });

    el.querySelectorAll("[data-pl-play]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        const pl = state.playlists.find((p) => p.id === btn.dataset.plPlay);
        if (pl && pl.tracks && pl.tracks.length) {
          setAxisUI("music");
          await RYTM.api.updateQueue({ tracks: pl.tracks, play_now: true }).catch(() => {});
          const snap = await RYTM.api.getPlayerState().catch(() => null);
          if (snap) applySnapshot(snap);
        }
      });
    });

    el.querySelectorAll("[data-pl-addcur]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        if (!state.snapshot?.current_track) return;
        await RYTM.api.addPlaylistTrack(btn.dataset.plAddcur, state.snapshot.current_track).catch(() => {});
        showToast("info", "Added current track to playlist.");
        loadAndRenderPlaylists();
      });
    });

    el.querySelectorAll("[data-pl-export]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const pid = btn.dataset.plExport;
        const fmt = btn.dataset.fmt;
        if (!RYTM.api.previewMode) {
          window.open(RYTM.api.playlistExportUrl(pid, fmt), "_blank");
          return;
        }
        const pl = state.playlists.find((p) => p.id === pid);
        if (!pl) return;
        const content = fmt === "json"
          ? JSON.stringify(pl, null, 2)
          : `#EXTM3U\n${pl.tracks.map((tr) => `#EXTINF:${Math.round(tr.duration_ms / 1000)},${tr.artist} - ${tr.title}\nhttps://music.youtube.com/watch?v=${tr.id}`).join("\n")}`;
        const blob = new Blob([content], { type: fmt === "json" ? "application/json" : "audio/x-mpegurl" });
        const a = document.createElement("a");
        a.href = URL.createObjectURL(blob);
        a.download = `${pl.name.replace(/\W+/g, "_")}.${fmt}`;
        a.click();
      });
    });

    el.querySelectorAll("[data-pl-del]").forEach((btn) => {
      btn.addEventListener("click", async () => {
        await RYTM.api.deletePlaylist(btn.dataset.plDel).catch(() => {});
        loadAndRenderPlaylists();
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
      const [likedRes, plRes, histRes] = await Promise.all([
        RYTM.api.cloudLiked(),
        RYTM.api.cloudPlaylists(),
        RYTM.api.cloudHistory()
      ]);
      state.cloudLiked = (likedRes && likedRes.tracks) || [];
      state.cloudPlaylists = (plRes && plRes.playlists) || [];
      state.cloudHistory = (histRes && histRes.tracks) || [];
      state.cloudLoaded = true;
      state.cloudError = null;
      const badge = document.getElementById("cloudLikedCountBadge");
      if (badge) {
        badge.textContent = String(state.cloudLiked.length);
        badge.classList.remove("hidden");
      }
    } catch (err) {
      state.cloudError = err.message || "Cloud sync failed";
    } finally {
      state.cloudLoading = false;
      if (isCloudView(state.view)) renderCloudView(state.view);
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
                    <button class="thumb-play-fab" data-cloud-pl-play="${escapeAttr(pl.id)}" type="button" title="${escapeAttr(t("play_now"))}">▶</button>
                  </div>
                  <div class="media-title truncate">${escapeHtml(pl.title)}</div>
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
      btn.addEventListener("click", () => handleSignIn());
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
        setAxisUI("music");
        await RYTM.api.updateQueue({ tracks, play_now: true }).catch(() => {});
        const snap = await RYTM.api.getPlayerState().catch(() => null);
        if (snap) applySnapshot(snap);
      });
    });

    el.querySelectorAll("[data-cloud-pl-play]").forEach((btn) => {
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        const pl = await RYTM.api.getMusicPlaylist(btn.dataset.cloudPlPlay).catch(() => null);
        if (pl && pl.tracks && pl.tracks.length) {
          setAxisUI("music");
          await RYTM.api.updateQueue({ tracks: pl.tracks, play_now: true }).catch(() => {});
          const snap = await RYTM.api.getPlayerState().catch(() => null);
          if (snap) applySnapshot(snap);
        }
      });
    });

    el.querySelectorAll("[data-cloud-pl-open]").forEach((card) => {
      card.addEventListener("click", async () => {
        const pid = card.dataset.cloudPlOpen;
        const meta = state.cloudPlaylists.find((p) => p.id === pid);
        const full = await RYTM.api.getMusicPlaylist(pid).catch(() => null);
        if (full) {
          state.activeCloudPlaylist = {
            ...full,
            name: full.name || (meta && meta.title) || "Playlist",
            cover_url: full.cover_url || (meta && meta.thumbnail_url) || null
          };
          renderCloudView("cloud-playlists");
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
              <span class="mono" style="color:var(--accent-luminous)">${a.play_count} plays</span>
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
          <span>LRU Utilization</span>
          <span class="mono">${pct.toFixed(1)}%</span>
        </div>
        <div class="cache-meter"><div class="cache-meter-fill" style="width:${pct}%"></div></div>
        <div class="mono section-sub selectable">${t("cache_dir")}: ${escapeHtml(c.cache_dir)}</div>
      </div>
    `;

    el.querySelector("#purgeCacheBtn")?.addEventListener("click", async () => {
      state.cache = await RYTM.api.clearCache().catch(() => state.cache);
      showToast("info", t("cache_cleared"));
      loadAndRenderCache();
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
          <span class="tag-pill ${auth.signed_in ? "accent" : ""}">${escapeHtml(auth.signed_in ? t("auth.signed_in") : t("auth.signed_out"))}</span>
        </div>

        <div class="settings-account-meta">
          <span class="tag-pill">${escapeHtml(t("auth.account_source"))}: ${escapeHtml(formatAuthSource(auth.auth_source))}</span>
          <span class="tag-pill mono">${escapeHtml(auth.auth_source || "none")}</span>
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
    mount.querySelector("#cfgSwitchAccountBtn")?.addEventListener("click", () => handleSignIn());
    mount.querySelector("#cfgSyncCloudBtn")?.addEventListener("click", () => handleSyncCloud());
    mount.querySelector("#cfgSignOutBtn")?.addEventListener("click", () => handleSignOut());
  }

  function openSettingsModal() {
    const modal = document.getElementById("settingsModal");
    const body = document.getElementById("settingsBody");
    if (!modal || !body || !state.config) return;
    const c = state.config;
    const t = RYTM.i18n.t;

    body.innerHTML = `
      <div id="settingsAccountMount"></div>

      <div>
        <div style="font-size:12.5px;font-weight:600;margin-bottom:8px">${t("setting_theme")}</div>
        <div class="theme-swatches">
          ${[
            ["obsidian-vinyl", "Obsidian", "linear-gradient(135deg,#121420,#6742d6,#e59c52)"],
            ["kyoto-paper", "Kyoto Paper", "linear-gradient(135deg,#f4f1ea,#e2d8c5,#a84a2d)"],
            ["oled-pure", "OLED Pure", "linear-gradient(135deg,#000,#111,#fff)"],
            ["phosphor-studio", "Studio", "linear-gradient(135deg,#18191d,#ff5b22,#34e69c)"]
          ].map(([id, name, bg]) => `
            <button class="theme-card ${c.theme === id ? "active" : ""}" data-set-theme="${id}" type="button">
              <div class="swatch-bar" style="background:${bg}"></div>
              <strong>${name}</strong>
            </button>
          `).join("")}
        </div>
      </div>

      <div class="settings-row">
        <span>${t("setting_locale")}</span>
        <select class="tb-pill-btn" id="cfgLocale">
          <option value="auto" ${c.locale === "auto" ? "selected" : ""}>Auto</option>
          <option value="en" ${c.locale === "en" ? "selected" : ""}>English</option>
          <option value="ja" ${c.locale === "ja" ? "selected" : ""}>日本語</option>
        </select>
      </div>

      <div class="settings-row">
        <span>${t("setting_youtube_axis")}</span>
        <button class="switch ${c.youtube_axis_enabled ? "on" : ""}" id="cfgYtAxis" type="button"></button>
      </div>

      <div class="settings-row">
        <span>${t("setting_audio_engine")}</span>
        <select class="tb-pill-btn" id="cfgEngine">
          <option value="native" ${c.audio_engine === "native" ? "selected" : ""}>Native Rust (cpal + symphonia)</option>
          <option value="webview" ${c.audio_engine === "webview" ? "selected" : ""}>WebView Audio Fallback</option>
        </select>
      </div>

      <div class="settings-row">
        <span>${t("setting_audio_quality")}</span>
        <select class="tb-pill-btn" id="cfgQuality">
          <option value="high" ${c.audio_quality === "high" ? "selected" : ""}>High (Opus 256k / Best)</option>
          <option value="medium" ${c.audio_quality === "medium" ? "selected" : ""}>Medium (128k)</option>
          <option value="low" ${c.audio_quality === "low" ? "selected" : ""}>Low (Bandwidth Saver)</option>
        </select>
      </div>

      <div class="settings-row">
        <span>${t("setting_sb_music")}</span>
        <button class="switch ${c.sponsorblock_music_skip ? "on" : ""}" id="cfgSbMusic" type="button"></button>
      </div>

      <div class="control-card">
        <div style="font-size:12.5px;font-weight:600">${t("setting_sb_video")}</div>
        <div class="chip-row">
          ${SB_VIDEO_CATS.map((cat) => `
            <button class="chip ${(c.sponsorblock_video_categories || []).includes(cat) ? "active" : ""}" data-sb-cat="${cat}" type="button">${cat}</button>
          `).join("")}
        </div>
      </div>

      <div class="settings-row">
        <span>${t("setting_discord")}</span>
        <button class="switch ${c.discord_rpc_enabled ? "on" : ""}" id="cfgDiscord" type="button"></button>
      </div>

      <div class="settings-row">
        <span>${t("setting_tray")}</span>
        <button class="switch ${c.tray_hibernate_webview ? "on" : ""}" id="cfgTray" type="button"></button>
      </div>

      <div class="settings-row">
        <span>${t("setting_hide_shorts")}</span>
        <button class="switch ${c.hide_shorts ? "on" : ""}" id="cfgShorts" type="button"></button>
      </div>

      <div class="settings-row">
        <span>${t("setting_cache_max")}</span>
        <input class="text-input mono" id="cfgCacheMax" type="number" min="128" max="32768" value="${c.cache_max_mb || 2048}" style="max-width:120px">
      </div>

      <div class="settings-row">
        <span>${t("setting_invidious")}</span>
        <input class="text-input mono" id="cfgInvidious" type="text" value="${escapeAttr(c.invidious_url || "")}" placeholder="https://inv.nadeko.net" style="max-width:260px">
      </div>

      <div class="settings-row">
        <span>${t("setting_ytdlp")}</span>
        <input class="text-input mono" id="cfgYtdlp" type="text" value="${escapeAttr(c.yt_dlp_path || "")}" placeholder="yt-dlp" style="max-width:260px">
      </div>

      <div class="settings-row">
        <span>${t("setting_cookies")}</span>
        <input class="text-input mono" id="cfgCookies" type="text" value="${escapeAttr(c.cookies_path || "")}" placeholder="cookies.txt" style="max-width:260px">
      </div>

      <div style="display:flex;justify-content:flex-end;gap:8px;padding-top:6px">
        <button class="btn btn-accent" id="cfgSaveBtn" type="button">${t("save_settings")}</button>
      </div>
    `;

    body.querySelectorAll("[data-set-theme]").forEach((btn) => {
      btn.addEventListener("click", () => {
        applyTheme(btn.dataset.setTheme);
        body.querySelectorAll("[data-set-theme]").forEach((b) => b.classList.toggle("active", b === btn));
      });
    });

    body.querySelectorAll(".switch").forEach((sw) => {
      sw.addEventListener("click", () => sw.classList.toggle("on"));
    });

    body.querySelectorAll("[data-sb-cat]").forEach((chip) => {
      chip.addEventListener("click", () => chip.classList.toggle("active"));
    });

    body.querySelector("#cfgSaveBtn").addEventListener("click", async () => {
      const nextCfg = {
        ...state.config,
        theme: document.documentElement.getAttribute("data-theme") || "obsidian-vinyl",
        locale: body.querySelector("#cfgLocale").value,
        youtube_axis_enabled: body.querySelector("#cfgYtAxis").classList.contains("on"),
        audio_engine: body.querySelector("#cfgEngine").value,
        audio_quality: body.querySelector("#cfgQuality").value,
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
      const saved = await RYTM.api.putSettings(nextCfg).catch(() => nextCfg);
      state.config = saved;
      RYTM.i18n.setLocale(saved.locale);
      RYTM.youtubeAxis.setConfig(saved);
      syncAxisVisibility();
      updateLangButton();
      showToast("info", RYTM.i18n.t("settings_saved"));
      modal.classList.remove("open");
    });

    renderSettingsAccountSection();
    modal.classList.add("open");
  }

  function openShortcutsModal() {
    const modal = document.getElementById("shortcutsModal");
    const body = document.getElementById("shortcutsBody");
    if (!modal || !body) return;
    const rows = [
      ["Command Palette", "Ctrl+K / /"],
      ["Play / Pause", "Space"],
      ["Seek -10s / +10s", "← / →"],
      ["Handoff to Music Axis", "M"],
      ["Handoff to RustYoutube", "V"],
      ["Immersive Stage & Lyrics", "L"],
      ["10-Band EQ Studio", "E"],
      ["Toggle Queue Drawer", "Q"],
      ["Mini-Player (360×112)", "F"],
      ["Keyboard Shortcuts", "?"],
      ["Close Overlay", "Esc"]
    ];
    body.innerHTML = `<div class="shortcut-grid">${rows.map(([label, key]) => `
      <div class="shortcut-row"><span>${label}</span><span class="kbd-chip">${key}</span></div>
    `).join("")}</div>`;
    modal.classList.add("open");
  }

  // =========================================================================
  // Actions & Playback Helpers
  // =========================================================================
  async function playTrack(track) {
    if (!track) return;
    setAxisUI("music");
    const snap = await RYTM.api.play({ track, axis: "music" }).catch((err) => {
      showToast("error", err.message || "Playback error");
      return null;
    });
    if (snap) applySnapshot(snap);
  }

  async function togglePlayPause() {
    if (!state.snapshot) return;
    const playing = isPlayingSnapshot(state.snapshot);
    const snap = await (playing ? RYTM.api.pause() : RYTM.api.resume()).catch(() => null);
    if (snap) applySnapshot(snap);
  }

  async function seekTo(ms) {
    const snap = await RYTM.api.seek(ms).catch(() => null);
    if (snap) applySnapshot(snap);
  }

  async function startSmartRadio(track) {
    const res = await RYTM.api.getMusicRadio(track.id).catch(() => ({ tracks: [] }));
    const tracks = [track, ...(res.tracks || []).filter((t) => t.id !== track.id)];
    setAxisUI("music");
    await RYTM.api.updateQueue({ tracks, play_now: true, autoplay_radio: true }).catch(() => {});
    const snap = await RYTM.api.getPlayerState().catch(() => null);
    if (snap) applySnapshot(snap);
    showToast("info", `Infinite Smart Radio seeded from "${track.title}"`);
  }

  async function toggleLikeTrack(track) {
    if (!track) return;
    const res = await RYTM.api.toggleLike(track).catch(() => null);
    if (res && typeof res.liked === "boolean") {
      track.is_liked = res.liked;
      if (state.snapshot?.current_track?.id === track.id) {
        state.snapshot.current_track.is_liked = res.liked;
      }
      syncDockUI();
      RYTM.miniPlayer.sync(state.snapshot);
      loadAndRenderLiked();
    }
  }

  function updateLangButton() {
    const btn = document.getElementById("langQuickBtn");
    if (btn) btn.textContent = RYTM.i18n.getLocale().toUpperCase();
  }

  // =========================================================================
  // Track Templates & Binding
  // =========================================================================
  function trackCardHtml(tr) {
    const isNow = state.snapshot?.current_track?.id === tr.id;
    return `
      <div class="media-card ${isNow ? "playing" : ""}" data-track-id="${escapeAttr(tr.id)}">
        <div class="media-thumb-wrap">
          <img class="media-thumb" src="${escapeAttr(tr.thumbnail_url)}" alt="">
          ${tr.is_cached ? `<span class="thumb-badge">CACHE</span>` : ""}
          <span class="thumb-play-fab">▶</span>
        </div>
        <div class="media-title truncate">${escapeHtml(tr.title)}</div>
        <div class="media-sub truncate">${escapeHtml(tr.artist)}</div>
      </div>
    `;
  }

  function trackRowHtml(tr, idx) {
    const isNow = state.snapshot?.current_track?.id === tr.id;
    return `
      <div class="track-row ${isNow ? "playing" : ""}" data-row-track="${escapeAttr(tr.id)}">
        <span class="track-row-idx">${String(idx + 1).padStart(2, "0")}</span>
        <img class="track-row-thumb" src="${escapeAttr(tr.thumbnail_url)}" alt="">
        <div style="min-width:0">
          <div class="truncate" style="font-weight:600;font-size:13px">${escapeHtml(tr.title)}</div>
          <div class="truncate" style="font-size:11.5px;color:var(--text-secondary)">${escapeHtml(tr.artist)}${tr.album ? ` · ${escapeHtml(tr.album)}` : ""}</div>
        </div>
        <div class="track-row-actions">
          ${tr.is_cached ? `<span class="tag-pill accent">CACHE</span>` : ""}
          <button class="tb-icon-btn" data-row-like="${escapeAttr(tr.id)}" type="button" style="color:${tr.is_liked ? "var(--danger)" : ""}" title="Like">♥</button>
          <button class="tb-icon-btn" data-row-queue="${escapeAttr(tr.id)}" type="button" title="Add to Queue">+</button>
        </div>
        <span class="mono" style="font-size:11px;color:var(--text-muted)">${fmtTime(tr.duration_ms)}</span>
      </div>
    `;
  }

  function bindTrackCards(container, tracks) {
    const map = new Map(tracks.map((tr) => [tr.id, tr]));
    container.querySelectorAll("[data-track-id]").forEach((el) => {
      el.addEventListener("click", () => {
        const tr = map.get(el.dataset.trackId);
        if (tr) playTrack(tr);
      });
    });
  }

  function bindTrackRows(container, tracks) {
    const map = new Map(tracks.map((tr) => [tr.id, tr]));
    container.querySelectorAll("[data-row-track]").forEach((row) => {
      row.addEventListener("click", () => {
        const tr = map.get(row.dataset.rowTrack);
        if (tr) playTrack(tr);
      });
    });
    container.querySelectorAll("[data-row-like]").forEach((btn) => {
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        const tr = map.get(btn.dataset.rowLike);
        if (tr) toggleLikeTrack(tr);
      });
    });
    container.querySelectorAll("[data-row-queue]").forEach((btn) => {
      btn.addEventListener("click", async (e) => {
        e.stopPropagation();
        const tr = map.get(btn.dataset.rowQueue);
        if (!tr) return;
        const nextQueue = await RYTM.api.updateQueue({ tracks: [tr] }).catch(() => null);
        if (nextQueue && state.snapshot) {
          state.snapshot.queue = nextQueue;
          syncQueueUI();
          showToast("info", `Queued "${tr.title}"`);
        }
      });
    });
  }

  // =========================================================================
  // Global Event Wiring & Initialization
  // =========================================================================
  function wireGlobalEvents() {
    // Native frameless drag region
    document.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      if (e.target.closest("button, input, select, a, canvas, .mini-wave-canvas, .axis-switcher, .cmd-trigger, .account-control, .account-popover")) return;
      if (e.target.closest("[data-drag-region]")) {
        RYTM.api.ipc("drag");
      }
    });

    // Titlebar Account Pill & outside-click close for Account Menu popover
    document.getElementById("accountPillBtn")?.addEventListener("click", (e) => {
      e.stopPropagation();
      if (!state.auth.signed_in) {
        handleSignIn();
      } else {
        setAccountMenuOpen(!state.accountMenuOpen);
      }
    });

    document.addEventListener("click", (e) => {
      if (state.accountMenuOpen && !e.target.closest("#accountControl")) {
        setAccountMenuOpen(false);
      }
    });

    // Browser HTML5 fallback audio events (active in --web / WebView audio mode)
    const fallbackAudio = document.getElementById("fallbackAudio");
    if (fallbackAudio) {
      fallbackAudio.addEventListener("timeupdate", () => {
        if (!isBrowserAudioMode(state.snapshot) || state.axis !== "music") return;
        if (Number.isFinite(fallbackAudio.currentTime)) {
          state.lastSyncedPosMs = Math.floor(fallbackAudio.currentTime * 1000);
          state.lastPosSyncAt = Date.now();
        }
        if (Number.isFinite(fallbackAudio.duration) && fallbackAudio.duration > 0 && state.snapshot && !state.snapshot.duration_ms) {
          state.snapshot.duration_ms = Math.floor(fallbackAudio.duration * 1000);
        }
      });
      fallbackAudio.addEventListener("ended", async () => {
        if (!isBrowserAudioMode(state.snapshot) || state.axis !== "music") return;
        const snap = await RYTM.api.next().catch(() => null);
        if (snap) applySnapshot(snap);
      });
    }

    document.getElementById("winMinBtn")?.addEventListener("click", () => RYTM.api.ipc("minimize"));
    document.getElementById("winMaxBtn")?.addEventListener("click", () => RYTM.api.ipc("maximize"));
    document.getElementById("winCloseBtn")?.addEventListener("click", () => RYTM.api.ipc("close"));
    document.getElementById("hibernateBtn")?.addEventListener("click", () => {
      const sent = RYTM.api.ipc("hibernate");
      if (!sent) showToast("info", "Tray WebView hibernation requires the native Rust desktop wrapper.");
    });

    document.getElementById("miniToggleBtn")?.addEventListener("click", () => RYTM.miniPlayer.toggle());
    document.getElementById("cmdOpenBtn")?.addEventListener("click", () => RYTM.commandPalette.open());
    document.getElementById("settingsBtn")?.addEventListener("click", openSettingsModal);
    document.getElementById("shortcutsOpenBtn")?.addEventListener("click", openShortcutsModal);

    document.getElementById("themeQuickBtn")?.addEventListener("click", () => {
      const cur = document.documentElement.getAttribute("data-theme") || "obsidian-vinyl";
      const next = THEME_ORDER[(THEME_ORDER.indexOf(cur) + 1) % THEME_ORDER.length];
      applyTheme(next);
      if (state.config) RYTM.api.putSettings({ ...state.config, theme: next }).catch(() => {});
    });

    document.getElementById("langQuickBtn")?.addEventListener("click", () => {
      const next = RYTM.i18n.toggleLocale();
      updateLangButton();
      if (state.config) {
        state.config.locale = next;
        RYTM.api.putSettings(state.config).catch(() => {});
      }
      navigateView(state.view);
      if (state.axis === "youtube") RYTM.youtubeAxis.renderShell();
    });

    document.getElementById("axisMusicBtn")?.addEventListener("click", () => switchAxis("music"));
    document.getElementById("axisYoutubeBtn")?.addEventListener("click", () => switchAxis("youtube"));

    document.querySelectorAll("#musicNav [data-view]").forEach((btn) => {
      btn.addEventListener("click", () => navigateView(btn.dataset.view));
    });

    document.querySelectorAll("#youtubeNav [data-yt-tab]").forEach((btn) => {
      btn.addEventListener("click", () => RYTM.youtubeAxis.setTab(btn.dataset.ytTab));
    });

    // Dock controls
    document.getElementById("dockArt")?.addEventListener("click", () => navigateView("stage"));
    document.getElementById("dockTitle")?.addEventListener("click", () => navigateView("stage"));
    document.getElementById("dockPlayBtn")?.addEventListener("click", togglePlayPause);
    document.getElementById("dockPrevBtn")?.addEventListener("click", async () => {
      const snap = await RYTM.api.prev().catch(() => null);
      if (snap) applySnapshot(snap);
    });
    document.getElementById("dockNextBtn")?.addEventListener("click", async () => {
      const snap = await RYTM.api.next().catch(() => null);
      if (snap) applySnapshot(snap);
    });
    document.getElementById("dockLikeBtn")?.addEventListener("click", () => {
      if (state.snapshot?.current_track) toggleLikeTrack(state.snapshot.current_track);
    });
    document.getElementById("dockHandoffYtBtn")?.addEventListener("click", () => switchAxis("youtube"));
    document.getElementById("dockStageBtn")?.addEventListener("click", () => navigateView("stage"));
    document.getElementById("dockEqBtn")?.addEventListener("click", () => navigateView("eq"));
    document.getElementById("dockQueueBtn")?.addEventListener("click", toggleQueueDrawer);
    document.getElementById("queueCloseBtn")?.addEventListener("click", () => setQueueDrawer(false));

    document.getElementById("dockShuffleBtn")?.addEventListener("click", async () => {
      const q = state.snapshot?.queue || { items: [], shuffle: false };
      const next = await RYTM.api.updateQueue({ tracks: [], shuffle: !q.shuffle }).catch(() => null);
      if (next && state.snapshot) { state.snapshot.queue = next; syncDockUI(); }
    });

    document.getElementById("dockRepeatBtn")?.addEventListener("click", async () => {
      const q = state.snapshot?.queue || { items: [], repeat: "off" };
      const order = ["off", "all", "one"];
      const nextRep = order[(order.indexOf(q.repeat || "off") + 1) % order.length];
      const next = await RYTM.api.updateQueue({ tracks: [], repeat: nextRep }).catch(() => null);
      if (next && state.snapshot) { state.snapshot.queue = next; syncDockUI(); }
    });

    document.getElementById("smartRadioToggle")?.addEventListener("click", async () => {
      const q = state.snapshot?.queue || { items: [], autoplay_radio: true };
      const next = await RYTM.api.updateQueue({ tracks: [], autoplay_radio: !q.autoplay_radio }).catch(() => null);
      if (next && state.snapshot) { state.snapshot.queue = next; syncQueueUI(); }
    });

    document.getElementById("dockWaveform")?.addEventListener("click", (e) => {
      const dur = state.snapshot?.duration_ms || state.snapshot?.current_track?.duration_ms || 0;
      if (!dur) return;
      const rect = e.currentTarget.getBoundingClientRect();
      const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
      seekTo(ratio * dur);
    });

    document.getElementById("dockVolume")?.addEventListener("input", (e) => {
      const vol = Number(e.target.value) / 100;
      RYTM.api.setVolume({ volume: vol, muted: vol === 0 }).then((s) => s && applySnapshot(s)).catch(() => {});
    });

    document.getElementById("dockMuteBtn")?.addEventListener("click", () => {
      const muted = !(state.snapshot && state.snapshot.muted);
      RYTM.api.setVolume({ muted }).then((s) => s && applySnapshot(s)).catch(() => {});
    });

    // Modals close buttons & backdrop click
    ["settingsModal", "shortcutsModal"].forEach((id) => {
      const modal = document.getElementById(id);
      modal?.addEventListener("click", (e) => {
        if (e.target === modal) modal.classList.remove("open");
      });
    });
    document.getElementById("settingsCloseBtn")?.addEventListener("click", () => document.getElementById("settingsModal")?.classList.remove("open"));
    document.getElementById("shortcutsCloseBtn")?.addEventListener("click", () => document.getElementById("shortcutsModal")?.classList.remove("open"));

    // Keyboard shortcuts
    window.addEventListener("keydown", (e) => {
      const typing = ["INPUT", "TEXTAREA", "SELECT"].includes(document.activeElement?.tagName);
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        RYTM.commandPalette.toggle();
        return;
      }
      if (e.key === "Escape") {
        setAccountMenuOpen(false);
        RYTM.commandPalette.close();
        document.getElementById("settingsModal")?.classList.remove("open");
        document.getElementById("shortcutsModal")?.classList.remove("open");
        setQueueDrawer(false);
        return;
      }
      if (typing || RYTM.commandPalette.isOpen()) return;

      if (e.key === "/") { e.preventDefault(); RYTM.commandPalette.open(); }
      else if (e.key === "?") { e.preventDefault(); openShortcutsModal(); }
      else if (e.key === " ") { e.preventDefault(); togglePlayPause(); }
      else if (e.key === "ArrowRight") { e.preventDefault(); seekTo(getInterpolatedPosMs() + 10000); }
      else if (e.key === "ArrowLeft") { e.preventDefault(); seekTo(Math.max(0, getInterpolatedPosMs() - 10000)); }
      else if (e.key.toLowerCase() === "m") { e.preventDefault(); if (state.axis === "youtube") RYTM.youtubeAxis.triggerHandoffToMusic(); else switchAxis("music"); }
      else if (e.key.toLowerCase() === "v") { e.preventDefault(); switchAxis("youtube"); }
      else if (e.key.toLowerCase() === "l") { e.preventDefault(); navigateView("stage"); }
      else if (e.key.toLowerCase() === "e") { e.preventDefault(); navigateView("eq"); }
      else if (e.key.toLowerCase() === "q") { e.preventDefault(); toggleQueueDrawer(); }
      else if (e.key.toLowerCase() === "f") { e.preventDefault(); RYTM.miniPlayer.toggle(); }
    });
  }

  function setQueueDrawer(open) {
    state.queueOpen = Boolean(open);
    document.getElementById("queueDrawer")?.classList.toggle("open", state.queueOpen);
    document.getElementById("dockQueueBtn")?.classList.toggle("active", state.queueOpen);
  }

  function toggleQueueDrawer() {
    setQueueDrawer(!state.queueOpen);
  }

  async function boot() {
    wireGlobalEvents();
    buildDockWaveform("kodama");

    RYTM.api.on("connection", ({ mode }) => {
      const dot = document.getElementById("connDot");
      if (!dot) return;
      dot.className = "status-dot" + (mode === "preview" ? " preview" : mode === "live" ? "" : " offline");
      dot.title = mode === "preview" ? RYTM.i18n.t("preview_mode_badge") : mode;
    });

    RYTM.api.on("state", (snap) => applySnapshot(snap));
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
      showToast("info", RYTM.i18n.t("handoff_done", { axis: to === "youtube" ? "RustYoutube" : "Music", time: fmtTime(h.position_ms) }));
      setAxisUI(to);
      if (to === "youtube") RYTM.youtubeAxis.activate(h.media_id, h.position_ms, { notifyBackend: false });
    });
    RYTM.api.on("auth", (accountStatus) => {
      handleAuthUpdate(accountStatus, { fromWs: true });
    });

    RYTM.i18n.onChange(() => {
      renderAccountPill();
      if (document.getElementById("settingsModal")?.classList.contains("open")) {
        renderSettingsAccountSection();
      }
    });

    RYTM.commandPalette.init({
      isYoutubeEnabled,
      getHideShorts: () => Boolean(state.config?.hide_shorts),
      getLocalLibrary: () => [...state.likedTracks, ...state.historyTracks, ...(state.homeData?.quick_picks || [])],
      playTrack,
      playVideo: async (v) => {
        const snap = await RYTM.api.play({ video: v, axis: "youtube" }).catch(() => null);
        if (snap) applySnapshot(snap);
        setAxisUI("youtube");
        await RYTM.youtubeAxis.activate(v.id, 0, { notifyBackend: false });
      },
      playUrlId: async (id, axis) => {
        if (axis === "youtube" && isYoutubeEnabled()) {
          const snap = await RYTM.api.play({ video_id: id, axis: "youtube" }).catch(() => null);
          if (snap) applySnapshot(snap);
          setAxisUI("youtube");
          await RYTM.youtubeAxis.activate(id, 0, { notifyBackend: false });
        } else {
          setAxisUI("music");
          const snap = await RYTM.api.play({ video_id: id, axis: "music" }).catch(() => null);
          if (snap) applySnapshot(snap);
        }
      },
      togglePlay: togglePlayPause,
      next: () => RYTM.api.next().then((s) => s && applySnapshot(s)).catch(() => {}),
      navigate: navigateView,
      toggleMini: () => RYTM.miniPlayer.toggle(),
      toggleAxis: () => switchAxis(state.axis === "music" ? "youtube" : "music"),
      toggleLang: () => { RYTM.i18n.toggleLocale(); updateLangButton(); navigateView(state.view); },
      openSettings: openSettingsModal,
      authSignIn: handleSignIn,
      setTheme: (id) => {
        applyTheme(id);
        if (state.config) RYTM.api.putSettings({ ...state.config, theme: id }).catch(() => {});
      }
    });

    RYTM.youtubeAxis.mount(document.getElementById("youtubeAxisRoot"), {
      toast: showToast,
      onHideShortsChange: (val) => {
        if (state.config) {
          state.config.hide_shorts = val;
          RYTM.api.putSettings(state.config).catch(() => {});
        }
      },
      onHandoffToMusic: async (videoId, posMs) => {
        await switchAxis("music", { mediaId: videoId, positionMs: posMs });
      }
    });

    RYTM.miniPlayer.init({
      prev: () => RYTM.api.prev().then((s) => s && applySnapshot(s)).catch(() => {}),
      togglePlay: togglePlayPause,
      next: () => RYTM.api.next().then((s) => s && applySnapshot(s)).catch(() => {}),
      toggleLike: () => state.snapshot?.current_track && toggleLikeTrack(state.snapshot.current_track),
      handoff: () => switchAxis(state.axis === "music" ? "youtube" : "music"),
      seek: seekTo
    });

    let initInfo;
    try {
      initInfo = await RYTM.api.init();
    } catch (_) {
      return;
    }

    state.health = initInfo.health || state.health;
    state.config = await RYTM.api.getSettings().catch(() => ({
      locale: "auto", theme: "obsidian-vinyl", youtube_axis_enabled: true, hide_shorts: true
    }));

    applyTheme(state.config.theme || "obsidian-vinyl");
    RYTM.i18n.setLocale(state.config.locale || "auto");
    updateLangButton();
    RYTM.youtubeAxis.setConfig(state.config);
    syncAxisVisibility();

    const snap = await RYTM.api.getPlayerState().catch(() => null);
    if (snap) applySnapshot(snap);

    const [authRes] = await Promise.all([
      RYTM.api.authStatus().catch(() => null),
      loadHomeData(),
      loadAndRenderLiked()
    ]);
    if (authRes) {
      handleAuthUpdate(authRes, { fromWs: false, silent: true });
    } else {
      renderAccountPill();
    }

    if (RYTM.api.bootstrap.mini) {
      RYTM.miniPlayer.setEnabled(true);
    }

    const startAxis = RYTM.api.bootstrap.axis || RYTM.api.normalizeAxis(state.health.axis);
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
