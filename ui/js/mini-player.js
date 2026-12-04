(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  function tr(key, fallback) {
    const val = RYTM.i18n?.t?.(key);
    if (val && val !== key) return val;
    return fallback;
  }

  class MiniPlayerController {
    constructor() {
      this.enabled = false;
      this.progress = 0;
      this.durationMs = 0;
      this.bars = new Array(32).fill(0.35).map((_, i) => 0.25 + 0.65 * Math.abs(Math.sin(i * 0.45) * Math.cos(i * 0.19)));
      this.liveBands = new Float32Array(32);
      this.hooks = {};
      this.lastSnapshot = null;
      this.unsubI18n = null;
    }

    init(hooks = {}) {
      this.hooks = hooks;
      this.canvas = document.getElementById("miniWaveCanvas");

      document.getElementById("miniPrevBtn")?.addEventListener("click", () => hooks.prev && hooks.prev());
      document.getElementById("miniPlayBtn")?.addEventListener("click", () => hooks.togglePlay && hooks.togglePlay());
      document.getElementById("miniNextBtn")?.addEventListener("click", () => hooks.next && hooks.next());
      document.getElementById("miniLikeBtn")?.addEventListener("click", () => hooks.toggleLike && hooks.toggleLike());
      document.getElementById("miniHandoffBtn")?.addEventListener("click", () => hooks.handoff && hooks.handoff());
      document.getElementById("miniExpandBtn")?.addEventListener("click", () => this.setEnabled(false));
      document.getElementById("miniExpandArtBtn")?.addEventListener("click", () => this.setEnabled(false));

      this.canvas?.addEventListener("click", (e) => {
        if (!this.durationMs || !hooks.seek) return;
        const rect = this.canvas.getBoundingClientRect();
        const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
        hooks.seek(ratio * this.durationMs);
      });

      window.addEventListener("rytm:mini", (e) => {
        this.setEnabled(Boolean(e && e.detail && e.detail.enabled), { notifyIpc: false });
      });

      this.applyStaticI18n();
      if (!this.unsubI18n && RYTM.i18n && typeof RYTM.i18n.onChange === "function") {
        this.unsubI18n = RYTM.i18n.onChange(() => {
          this.applyStaticI18n();
          if (this.lastSnapshot) this.sync(this.lastSnapshot);
        });
      }
    }

    applyStaticI18n() {
      const expandArt = document.getElementById("miniExpandArtBtn");
      const likeBtn = document.getElementById("miniLikeBtn");
      const handoffBtn = document.getElementById("miniHandoffBtn");
      const expandBtn = document.getElementById("miniExpandBtn");
      if (expandArt) expandArt.title = tr("mini_expand", "Expand");
      if (likeBtn) likeBtn.title = tr("mini_like", "Like");
      if (handoffBtn) handoffBtn.title = tr("cmd_switch_axis", "Switch Axis");
      if (expandBtn) expandBtn.title = tr("mini_expand_window", "Expand Window");
      if (!this.lastSnapshot) {
        const title = document.getElementById("miniTitle");
        const artist = document.getElementById("miniArtist");
        if (title) title.textContent = tr("mini_select_track", "Select a track");
        if (artist) artist.textContent = tr("mini_ready", "Ready");
      }
    }

    setEnabled(flag, { notifyIpc = true } = {}) {
      this.enabled = Boolean(flag);
      document.body.classList.toggle("mini-mode", this.enabled);
      if (notifyIpc) {
        const sent = RYTM.api.ipc("mini_mode", { enabled: this.enabled });
        if (!sent && this.enabled) {
          const isJa = RYTM.i18n?.getLocale?.() === "ja";
          RYTM.app?.showToast?.(
            "info",
            isJa
              ? "ブラウザ内ミニプレイヤーを表示しました（ウィンドウ縮小はデスクトップ版限定）"
              : "In-page Mini-Player shown (window resizing is desktop-only)"
          );
        }
      }
      this.drawWave();
    }

    toggle() {
      this.setEnabled(!this.enabled);
    }

    readSnapshotAxis(snapshot) {
      try {
        if (RYTM.api && typeof RYTM.api.normalizeAxis === "function") {
          return RYTM.api.normalizeAxis(snapshot.axis);
        }
      } catch (_) {}
      return snapshot.axis === "youtube" ? "youtube" : "music";
    }

    sync(snapshot) {
      if (!snapshot) return;
      this.lastSnapshot = snapshot;
      const track = snapshot.current_track || null;
      const video = snapshot.current_video || null;
      const axis = this.readSnapshotAxis(snapshot);
      // Dual-axis: on the YouTube axis (or whenever no music track is active)
      // mirror the playing video's title/channel/thumbnail/live time instead of
      // stale music metadata.
      const useVideo = Boolean(video && (axis === "youtube" || !track));
      const media = useVideo ? video : track;
      const playing = snapshot.status && (snapshot.status.state === "playing" || snapshot.status === "playing");
      this.durationMs = snapshot.duration_ms || (media ? (media.duration_ms || media.durationMs || 0) : 0) || 0;
      this.progress = this.durationMs > 0 ? Math.min(1, (snapshot.position_ms || 0) / this.durationMs) : 0;

      const art = document.getElementById("miniArt");
      const title = document.getElementById("miniTitle");
      const artist = document.getElementById("miniArtist");
      const time = document.getElementById("miniTime");
      const playIcon = document.getElementById("miniPlayIcon");
      const likeBtn = document.getElementById("miniLikeBtn");

      const fallbackTitle = tr("app_title", "UltraFastYT");
      const fallbackSub = tr("mini_select_track", "Select a track");

      if (art && media && media.thumbnail_url) art.src = media.thumbnail_url;
      if (title) title.textContent = media ? (media.title || fallbackTitle) : fallbackTitle;
      if (artist) artist.textContent = media ? (media.artist || media.channel || fallbackSub) : fallbackSub;
      if (time) time.textContent = formatTime(snapshot.position_ms || 0);
      if (playIcon) {
        playIcon.innerHTML = playing
          ? '<rect x="6" y="4" width="4" height="16"/><rect x="14" y="4" width="4" height="16"/>'
          : '<polygon points="7 4 20 12 7 20 7 4"/>';
      }
      if (likeBtn) {
        const liked = Boolean(media && media.is_liked);
        likeBtn.classList.toggle("active", liked);
        likeBtn.style.color = liked ? "var(--danger)" : "";
        likeBtn.setAttribute("aria-pressed", liked ? "true" : "false");
      }
      this.drawWave();
    }

    pushSpectrum(payload) {
      if (!this.enabled || !payload || !Array.isArray(payload.bands)) return;
      for (let i = 0; i < 32; i++) {
        this.liveBands[i] = payload.bands[i * 2] || 0;
      }
      this.drawWave();
    }

    // Canvas fillStyle cannot parse raw custom-property values like
    // color-mix(...); RYTM.themes.getComputedColors() resolves them through a
    // hidden probe, so all 20 themes render accurately. Falls back to a
    // computed-style read when the themes module is unavailable.
    readThemeColors() {
      const themesApi = RYTM.themes;
      if (themesApi && typeof themesApi.getComputedColors === "function") {
        try {
          const c = themesApi.getComputedColors();
          return {
            played: c.accentLuminous || c.accent || null,
            idle: c.borderStrong || c.border || null
          };
        } catch (_) {}
      }
      const rootStyle = getComputedStyle(document.documentElement);
      return {
        played: rootStyle.getPropertyValue("--accent-luminous").trim() || null,
        idle: rootStyle.getPropertyValue("--border-strong").trim() || null
      };
    }

    drawWave() {
      if (!this.canvas || !this.enabled) return;
      const ctx = this.canvas.getContext("2d");
      if (!ctx) return;
      const w = this.canvas.width;
      const h = this.canvas.height;
      ctx.clearRect(0, 0, w, h);

      const colors = this.readThemeColors();
      const playedColor = colors.played || "#e8b66c";
      const idleColor = colors.idle || "rgba(255,255,255,0.22)";

      const n = this.bars.length;
      const step = w / n;
      for (let i = 0; i < n; i++) {
        const amp = Math.min(1, this.bars[i] * 0.65 + this.liveBands[i] * 0.55);
        const bh = Math.max(3, amp * (h - 2));
        const played = i / n <= this.progress;
        ctx.fillStyle = played ? playedColor : idleColor;
        ctx.fillRect(i * step + 1, (h - bh) / 2, Math.max(2, step - 2), bh);
      }
    }
  }

  function formatTime(ms) {
    const s = Math.max(0, Math.floor((ms || 0) / 1000));
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  }

  RYTM.miniPlayer = new MiniPlayerController();
})();
