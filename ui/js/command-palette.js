(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  // Safe fallback: the 12 canonical UltraFastYT themes (matches themes.js).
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
    { id: "catppuccin-mocha", label: "Catppuccin Mocha", desc: "Velvet mocha dark & pastel mauve" }
  ];

  function getThemeList() {
    const live = window.RYTM && Array.isArray(window.RYTM.THEMES) && window.RYTM.THEMES.length
      ? window.RYTM.THEMES
      : FALLBACK_THEMES;
    return live.map((th) => {
      const title = (th.title && typeof th.title === "object") ? (th.title.en || th.title.ja) : th.title;
      const desc = (th.desc && typeof th.desc === "object") ? (th.desc.en || th.desc.ja) : th.desc;
      return {
        id: th.id,
        label: th.label || title || th.id,
        desc: desc || th.category || "Theme",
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
    if (compound) {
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

  class CommandPalette {
    constructor() {
      this.overlay = null;
      this.input = null;
      this.resultsEl = null;
      this.items = [];
      this.selectedIdx = 0;
      this.searchTimer = null;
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

      this.overlay.addEventListener("click", (e) => {
        if (e.target === this.overlay) this.close();
      });

      this.input.addEventListener("input", () => {
        this.selectedIdx = 0;
        this.rebuild();
        this.scheduleRemoteSearch(this.input.value.trim());
      });

      this.input.addEventListener("keydown", (e) => {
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
          this.close();
        }
      });
    }

    isOpen() {
      return Boolean(this.overlay && this.overlay.classList.contains("open"));
    }

    open(prefill = "") {
      if (!this.overlay) return;
      this.input.placeholder = RYTM.i18n.t("cmd_placeholder");
      this.input.value = prefill;
      this.selectedIdx = 0;
      this.remoteMusic = [];
      this.remoteYoutube = [];
      this.overlay.classList.add("open");
      this.rebuild();
      requestAnimationFrame(() => this.input.focus());
      if (prefill) this.scheduleRemoteSearch(prefill);
    }

    close() {
      if (!this.overlay) return;
      this.overlay.classList.remove("open");
      clearTimeout(this.searchTimer);
    }

    toggle() {
      if (this.isOpen()) this.close();
      else this.open();
    }

    scheduleRemoteSearch(q) {
      clearTimeout(this.searchTimer);
      if (!q || q.length < 2 || extractYouTubeUrl(q)) {
        this.remoteMusic = [];
        this.remoteYoutube = [];
        return;
      }
      this.searchTimer = setTimeout(async () => {
        const ytEnabled = Boolean(this.hooks.isYoutubeEnabled && this.hooks.isYoutubeEnabled());
        const tasks = [
          RYTM.api.searchMusic(q, "all").then((r) => (r && r.tracks) || []).catch(() => [])
        ];
        if (ytEnabled) {
          const hideShorts = this.hooks.getHideShorts ? this.hooks.getHideShorts() : true;
          tasks.push(RYTM.api.searchYoutube(q, hideShorts).then((r) => (r && r.items) || []).catch(() => []));
        } else {
          tasks.push(Promise.resolve([]));
        }
        const [mTracks, ytItems] = await Promise.all(tasks);
        if (this.input.value.trim() !== q) return;
        this.remoteMusic = mTracks.slice(0, 6);
        this.remoteYoutube = ytItems.slice(0, 5);
        this.rebuild();
      }, 220);
    }

    rebuild() {
      const q = (this.input.value || "").trim();
      const ql = q.toLowerCase();
      const t = RYTM.i18n.t;
      const ytEnabled = Boolean(this.hooks.isYoutubeEnabled && this.hooks.isYoutubeEnabled());
      const groups = [];

      const parsedUrl = extractYouTubeUrl(q);
      if (parsedUrl) {
        const startSuffix = parsedUrl.startMs > 0 ? ` @ ${formatStartMs(parsedUrl.startMs)}` : "";
        const urlActions = [
          {
            title: `${t("cmd_url_play")} (${parsedUrl.id})${startSuffix}`,
            meta: parsedUrl.isMusicUrl || !ytEnabled ? "Music Axis" : "YouTube Cinema",
            run: () => this.hooks.playUrlId && this.hooks.playUrlId(parsedUrl.id, parsedUrl.isMusicUrl || !ytEnabled ? "music" : "youtube", parsedUrl.startMs || 0)
          }
        ];
        if (ytEnabled) {
          urlActions.push({
            title: `Open ${parsedUrl.id} in ${parsedUrl.isMusicUrl ? "YouTube Cinema" : "Music Axis"}${startSuffix}`,
            meta: "Alternate Axis",
            run: () => this.hooks.playUrlId && this.hooks.playUrlId(parsedUrl.id, parsedUrl.isMusicUrl ? "youtube" : "music", parsedUrl.startMs || 0)
          });
        }
        groups.push({ label: "URL Auto-Play", items: urlActions });
      }

      if (this.remoteMusic.length) {
        groups.push({
          label: t("cmd_group_music"),
          items: this.remoteMusic.map((tr) => ({
            title: tr.title,
            meta: `${tr.artist} · Music`,
            run: () => this.hooks.playTrack && this.hooks.playTrack(tr)
          }))
        });
      }

      if (ytEnabled && this.remoteYoutube.length) {
        groups.push({
          label: t("cmd_group_youtube"),
          items: this.remoteYoutube.map((v) => ({
            title: v.title,
            meta: `${v.channel} · Cinema`,
            run: () => this.hooks.playVideo && this.hooks.playVideo(v)
          }))
        });
      }

      const localTracks = (this.hooks.getLocalLibrary ? this.hooks.getLocalLibrary() : [])
        .filter((tr) => !ql || `${tr.title} ${tr.artist} ${tr.album || ""}`.toLowerCase().includes(ql))
        .slice(0, 5);
      if (localTracks.length) {
        groups.push({
          label: t("cmd_group_library"),
          items: localTracks.map((tr) => ({
            title: tr.title,
            meta: `${tr.artist}${tr.is_liked ? " · ♥" : ""}`,
            run: () => this.hooks.playTrack && this.hooks.playTrack(tr)
          }))
        });
      }

      const actions = [
        { title: "Play / Pause", meta: "Space", run: () => this.hooks.togglePlay && this.hooks.togglePlay() },
        // No global keyboard binding for next track exists (music axis maps
        // Space/←/→/L/E/Q/F only), so the accurate source is the dock button.
        { title: "Next Track", meta: "Dock ▸▸", run: () => this.hooks.next && this.hooks.next() },
        { title: "YouTube Cinema Fullscreen", meta: "Cinema · F", run: () => RYTM.youtubeAxis?.toggleFullscreen?.() },
        { title: "YouTube Cinema Theater Mode", meta: "Cinema · T", run: () => RYTM.youtubeAxis?.toggleTheater?.() },
        { title: "Toggle YouTube Cinema Captions", meta: "Cinema · C", run: () => RYTM.youtubeAxis?.toggleCaptions?.() },
        { title: "Discovery Lab (Unheard Music & Popular Mixes)", meta: "Discover", run: () => this.hooks.navigate && this.hooks.navigate("discover") },
        { title: "Immersive Stage & Lyrics", meta: "L", run: () => this.hooks.navigate && this.hooks.navigate("stage") },
        { title: "10-Band Parametric EQ Studio", meta: "E", run: () => this.hooks.navigate && this.hooks.navigate("eq") },
        { title: "Toggle Mini-Player (360×112)", meta: "F", run: () => this.hooks.toggleMini && this.hooks.toggleMini() },
        {
          title: "Open Theme Studio",
          meta: "Theme",
          run: () => {
            if (typeof this.hooks.openThemeStudio === "function") this.hooks.openThemeStudio();
            else document.getElementById("themeQuickBtn")?.click();
          }
        },
        { title: "Official YouTube Music Login", meta: "DPAPI", run: () => this.hooks.authSignIn && this.hooks.authSignIn() },
        { title: "YT Music Cloud Liked", meta: "Cloud", run: () => this.hooks.navigate && this.hooks.navigate("cloud-liked") },
        { title: "YT Music Cloud Playlists", meta: "Cloud", run: () => this.hooks.navigate && this.hooks.navigate("cloud-playlists") },
        { title: "Toggle Language (EN / 日本語)", meta: "i18n", run: () => this.hooks.toggleLang && this.hooks.toggleLang() },
        { title: "Open Settings", meta: "Config", run: () => this.hooks.openSettings && this.hooks.openSettings() },
        { title: "Hibernate WebView to Tray (~12MB)", meta: "IPC", run: () => RYTM.api.ipc("hibernate") }
      ];
      if (ytEnabled) {
        actions.unshift({
          title: "Switch Axis: Music ↔ YouTube",
          meta: "M / V",
          run: () => this.hooks.toggleAxis && this.hooks.toggleAxis()
        });
      }
      const matchedActions = actions.filter((a) => !ql || `${a.title} ${a.meta}`.toLowerCase().includes(ql));
      if (matchedActions.length) groups.push({ label: t("cmd_group_actions"), items: matchedActions });

      const matchedThemes = getThemeList().filter((th) => !ql || `${th.label} ${th.id} ${th.desc} theme`.toLowerCase().includes(ql));
      if (matchedThemes.length) {
        groups.push({
          label: t("cmd_group_themes"),
          items: matchedThemes.map((th) => ({
            title: th.label,
            meta: th.desc,
            run: () => this.hooks.setTheme && this.hooks.setTheme(th.id)
          }))
        });
      }

      this.items = [];
      let html = "";
      groups.forEach((g) => {
        html += `<div class="palette-group">${escapeHtml(g.label)}</div>`;
        g.items.forEach((item) => {
          const idx = this.items.length;
          this.items.push(item);
          html += `
            <div class="palette-item ${idx === this.selectedIdx ? "selected" : ""}" data-pidx="${idx}">
              <span class="truncate" style="font-weight:550">${escapeHtml(item.title)}</span>
              <span class="kbd-chip">${escapeHtml(item.meta)}</span>
            </div>
          `;
        });
      });

      if (!this.items.length) {
        html = `<div class="section-sub" style="padding:18px 12px">No matching commands or tracks.</div>`;
      }

      this.resultsEl.innerHTML = html;
      this.resultsEl.querySelectorAll("[data-pidx]").forEach((el) => {
        el.addEventListener("click", () => {
          this.selectedIdx = Number(el.dataset.pidx);
          this.executeSelected();
        });
      });
    }

    moveSelection(delta) {
      if (!this.items.length) return;
      this.selectedIdx = (this.selectedIdx + delta + this.items.length) % this.items.length;
      this.resultsEl.querySelectorAll("[data-pidx]").forEach((el) => {
        const active = Number(el.dataset.pidx) === this.selectedIdx;
        el.classList.toggle("selected", active);
        if (active) el.scrollIntoView({ block: "nearest" });
      });
    }

    executeSelected() {
      const item = this.items[this.selectedIdx];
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
  // 12-theme registry and must never be overwritten by the palette again.
})();
