(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const THEMES = [
    { id: "obsidian-vinyl", label: "Obsidian Vinyl", desc: "Smoked acoustic glass & Oklch mesh" },
    { id: "kyoto-paper", label: "Kyoto Paper", desc: "Warm editorial washi light theme" },
    { id: "oled-pure", label: "OLED Pure", desc: "True #000000 black, crisp hairlines" },
    { id: "phosphor-studio", label: "Phosphor Studio", desc: "Hardware graphite & signal orange" }
  ];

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
      return { id, isMusicUrl: host.startsWith("music."), raw: text };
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
        const urlActions = [
          {
            title: `${t("cmd_url_play")} (${parsedUrl.id})`,
            meta: parsedUrl.isMusicUrl || !ytEnabled ? "Music Axis" : "RustYoutube Cinema",
            run: () => this.hooks.playUrlId && this.hooks.playUrlId(parsedUrl.id, parsedUrl.isMusicUrl || !ytEnabled ? "music" : "youtube")
          }
        ];
        if (ytEnabled) {
          urlActions.push({
            title: `Open ${parsedUrl.id} in ${parsedUrl.isMusicUrl ? "RustYoutube Cinema" : "Music Axis"}`,
            meta: "Alternate Axis",
            run: () => this.hooks.playUrlId && this.hooks.playUrlId(parsedUrl.id, parsedUrl.isMusicUrl ? "youtube" : "music")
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
        { title: "Next Track", meta: "Shift+N", run: () => this.hooks.next && this.hooks.next() },
        { title: "Immersive Stage & Lyrics", meta: "L", run: () => this.hooks.navigate && this.hooks.navigate("stage") },
        { title: "10-Band Parametric EQ Studio", meta: "E", run: () => this.hooks.navigate && this.hooks.navigate("eq") },
        { title: "Toggle Mini-Player (360×112)", meta: "F", run: () => this.hooks.toggleMini && this.hooks.toggleMini() },
        { title: "Official YouTube Music Login", meta: "DPAPI", run: () => this.hooks.authSignIn && this.hooks.authSignIn() },
        { title: "YT Music Cloud Liked", meta: "Cloud", run: () => this.hooks.navigate && this.hooks.navigate("cloud-liked") },
        { title: "YT Music Cloud Playlists", meta: "Cloud", run: () => this.hooks.navigate && this.hooks.navigate("cloud-playlists") },
        { title: "Toggle Language (EN / 日本語)", meta: "i18n", run: () => this.hooks.toggleLang && this.hooks.toggleLang() },
        { title: "Open Settings", meta: "Config", run: () => this.hooks.openSettings && this.hooks.openSettings() },
        { title: "Hibernate WebView to Tray (~12MB)", meta: "Rust IPC", run: () => RYTM.api.ipc("hibernate") }
      ];
      if (ytEnabled) {
        actions.unshift({
          title: "Switch Axis: Music ↔ RustYoutube",
          meta: "M / V",
          run: () => this.hooks.toggleAxis && this.hooks.toggleAxis()
        });
      }
      const matchedActions = actions.filter((a) => !ql || `${a.title} ${a.meta}`.toLowerCase().includes(ql));
      if (matchedActions.length) groups.push({ label: t("cmd_group_actions"), items: matchedActions });

      const matchedThemes = THEMES.filter((th) => !ql || `${th.label} ${th.id} ${th.desc} theme`.toLowerCase().includes(ql));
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
  RYTM.THEMES = THEMES;
})();
