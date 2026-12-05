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
      this.positionMs = 0;
      this.lastSyncAt = 0;
      this.lastSyncEpoch = null;
      this.currentMediaId = null;
      this.isPlaying = false;
      this.playbackRate = 1;
      this.bars = new Array(32).fill(0.35).map((_, i) => 0.25 + 0.65 * Math.abs(Math.sin(i * 0.45) * Math.cos(i * 0.19)));
      this.liveBands = new Float32Array(32);
      this.hooks = {};
      this.lastSnapshot = null;
      this.unsubI18n = null;
      this.waveResizeObserver = null;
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
        if (rect.width <= 0) return;
        const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
        const targetMs = ratio * this.durationMs;
        this.positionMs = targetMs;
        this.lastSyncAt = Date.now();
        this.updateTimeDisplay(targetMs);
        hooks.seek(targetMs);
      });

      this.canvas?.addEventListener("keydown", (e) => {
        if (!this.durationMs || !hooks.seek) return;
        let nextMs = null;
        const curMs = this.resolveLivePositionMs();
        if (e.key === "ArrowLeft") {
          nextMs = Math.max(0, curMs - 5000);
        } else if (e.key === "ArrowRight") {
          nextMs = Math.min(this.durationMs, curMs + 5000);
        } else if (e.key === "Home") {
          nextMs = 0;
        } else if (e.key === "End") {
          nextMs = this.durationMs;
        }
        if (nextMs === null) return;
        e.preventDefault();
        e.stopPropagation();
        this.positionMs = nextMs;
        this.lastSyncAt = Date.now();
        this.updateTimeDisplay(nextMs);
        this.drawWave();
        hooks.seek(nextMs);
      });

      if (this.canvas && typeof ResizeObserver !== "undefined") {
        if (this.waveResizeObserver) {
          try { this.waveResizeObserver.disconnect(); } catch (_) {}
        }
        this.waveResizeObserver = new ResizeObserver(() => {
          if (this.syncCanvasSize() && this.enabled) {
            this.drawWave();
          }
        });
        this.waveResizeObserver.observe(this.canvas);
      }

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
      const bindings = [
        ["miniExpandArtBtn", "mini_expand", "Expand"],
        ["miniPrevBtn", "dock_prev", "Previous"],
        ["miniPlayBtn", "dock_play_pause", "Play / Pause (Space)"],
        ["miniNextBtn", "dock_next", "Next"],
        ["miniLikeBtn", "mini_like", "Like"],
        ["miniHandoffBtn", "cmd_switch_axis", "Switch Axis"],
        ["miniExpandBtn", "mini_expand_window", "Expand Window"]
      ];
      for (const [id, key, fallback] of bindings) {
        const el = document.getElementById(id);
        if (!el) continue;
        const label = tr(key, fallback);
        el.title = label;
        el.setAttribute("aria-label", label);
      }
      if (this.canvas) {
        this.canvas.setAttribute("aria-label", tr("dock_seek_aria", "Seek timeline"));
      }
      if (!this.lastSnapshot) {
        const title = document.getElementById("miniTitle");
        const artist = document.getElementById("miniArtist");
        if (title) title.textContent = tr("mini_select_track", "Select a track");
        if (artist) artist.textContent = tr("mini_ready", "Ready");
      }
    }

    syncCanvasSize() {
      if (!this.canvas) return false;
      const rect = this.canvas.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return false;
      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const w = Math.max(1, Math.round(rect.width * dpr));
      const h = Math.max(1, Math.round(rect.height * dpr));
      if (this.canvas.width !== w || this.canvas.height !== h) {
        this.canvas.width = w;
        this.canvas.height = h;
      }
      return true;
    }

    readFallbackAudioPosMs(snapshot, useVideo) {
      if (useVideo) return null;
      const audioEl = document.getElementById("fallbackAudio");
      if (!audioEl || audioEl.error || audioEl.readyState < 1 || !Number.isFinite(audioEl.currentTime)) {
        return null;
      }
      const engine = snapshot && typeof snapshot.audio_engine === "string" ? snapshot.audio_engine : "";
      const browserEngine = engine === "browser-html5" || engine === "webview";
      if (!browserEngine && audioEl.paused && audioEl.currentTime <= 0) {
        return null;
      }
      return Math.max(0, Math.round(audioEl.currentTime * 1000));
    }

    resolveLivePositionMs() {
      const snap = this.lastSnapshot;
      const axis = snap ? this.readSnapshotAxis(snap) : "music";
      const track = snap ? snap.current_track || null : null;
      const video = snap ? snap.current_video || null : null;
      const useVideo = Boolean(video && (axis === "youtube" || !track));
      const audioMs = this.readFallbackAudioPosMs(snap, useVideo);
      if (audioMs !== null) {
        return this.durationMs > 0 ? Math.min(this.durationMs, audioMs) : audioMs;
      }
      let posMs = this.positionMs || 0;
      if (this.isPlaying && this.lastSyncAt > 0) {
        posMs += Math.max(0, Date.now() - this.lastSyncAt) * (this.playbackRate || 1);
      }
      return this.durationMs > 0 ? Math.min(this.durationMs, Math.max(0, posMs)) : Math.max(0, posMs);
    }

    updateTimeDisplay(posMs) {
      const clampedMs = this.durationMs > 0 ? Math.min(this.durationMs, Math.max(0, posMs || 0)) : Math.max(0, posMs || 0);
      this.progress = this.durationMs > 0 ? Math.min(1, clampedMs / this.durationMs) : 0;
      const time = document.getElementById("miniTime");
      if (time) time.textContent = formatTime(clampedMs);
      if (this.canvas) {
        const durSec = Math.max(0, Math.round((this.durationMs || 0) / 1000));
        const curSec = Math.max(0, Math.round(clampedMs / 1000));
        this.canvas.setAttribute("aria-valuemin", "0");
        this.canvas.setAttribute("aria-valuemax", String(durSec));
        this.canvas.setAttribute("aria-valuenow", String(curSec));
        this.canvas.setAttribute("aria-valuetext", `${formatTime(clampedMs)} / ${formatTime(this.durationMs)}`);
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
      if (this.enabled) {
        this.syncCanvasSize();
        const liveMs = this.resolveLivePositionMs();
        this.positionMs = liveMs;
        this.lastSyncAt = Date.now();
        this.updateTimeDisplay(liveMs);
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
      const mediaId = media ? (media.id || media.video_id || media.title || "") : null;
      const sameMedia = mediaId !== null && mediaId === this.currentMediaId;
      const playing = Boolean(snapshot.status && (snapshot.status.state === "playing" || snapshot.status === "playing"));
      const rawPosMs = Number.isFinite(snapshot.position_ms) ? Math.max(0, snapshot.position_ms) : 0;
      const syncEpoch = snapshot.sync_epoch ?? null;
      const epochChanged = syncEpoch !== null && this.lastSyncEpoch !== null && syncEpoch !== this.lastSyncEpoch;

      this.durationMs = snapshot.duration_ms || (media ? (media.duration_ms || media.durationMs || 0) : 0) || 0;
      this.playbackRate = Number.isFinite(snapshot.playback_rate) && snapshot.playback_rate > 0 ? snapshot.playback_rate : 1;

      const audioMs = this.readFallbackAudioPosMs(snapshot, useVideo);
      let resolvedPosMs = rawPosMs;
      if (audioMs !== null) {
        resolvedPosMs = (epochChanged && rawPosMs === 0 && audioMs < 1500) ? 0 : audioMs;
      } else if (sameMedia && !epochChanged && rawPosMs === 0 && this.positionMs > 1000 && playing) {
        resolvedPosMs = this.resolveLivePositionMs();
      }

      this.currentMediaId = mediaId;
      this.lastSyncEpoch = syncEpoch;
      this.isPlaying = playing;
      this.positionMs = resolvedPosMs;
      this.lastSyncAt = Date.now();
      this.updateTimeDisplay(resolvedPosMs);

      const art = document.getElementById("miniArt");
      const title = document.getElementById("miniTitle");
      const artist = document.getElementById("miniArtist");
      const playIcon = document.getElementById("miniPlayIcon");
      const likeBtn = document.getElementById("miniLikeBtn");

      const fallbackTitle = tr("app_title", "UltraFastYT");
      const fallbackSub = tr("mini_select_track", "Select a track");

      if (art && media && media.thumbnail_url) art.src = media.thumbnail_url;
      if (title) title.textContent = media ? (media.title || fallbackTitle) : fallbackTitle;
      if (artist) artist.textContent = media ? (media.artist || media.channel || fallbackSub) : fallbackSub;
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
      this.syncCanvasSize();
      const ctx = this.canvas.getContext("2d");
      if (!ctx) return;
      const w = this.canvas.width;
      const h = this.canvas.height;
      if (w <= 0 || h <= 0) return;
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
