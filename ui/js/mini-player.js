(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  class MiniPlayerController {
    constructor() {
      this.enabled = false;
      this.progress = 0;
      this.durationMs = 0;
      this.bars = new Array(32).fill(0.35).map((_, i) => 0.25 + 0.65 * Math.abs(Math.sin(i * 0.45) * Math.cos(i * 0.19)));
      this.liveBands = new Float32Array(32);
      this.hooks = {};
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
    }

    setEnabled(flag, { notifyIpc = true } = {}) {
      this.enabled = Boolean(flag);
      document.body.classList.toggle("mini-mode", this.enabled);
      if (notifyIpc) {
        RYTM.api.ipc("mini_mode", { enabled: this.enabled });
      }
      this.drawWave();
    }

    toggle() {
      this.setEnabled(!this.enabled);
    }

    sync(snapshot) {
      if (!snapshot) return;
      const track = snapshot.current_track;
      const playing = snapshot.status && (snapshot.status.state === "playing" || snapshot.status === "playing");
      this.durationMs = snapshot.duration_ms || (track ? track.duration_ms : 0) || 0;
      this.progress = this.durationMs > 0 ? Math.min(1, (snapshot.position_ms || 0) / this.durationMs) : 0;

      const art = document.getElementById("miniArt");
      const title = document.getElementById("miniTitle");
      const artist = document.getElementById("miniArtist");
      const time = document.getElementById("miniTime");
      const playIcon = document.getElementById("miniPlayIcon");
      const likeBtn = document.getElementById("miniLikeBtn");

      if (art && track && track.thumbnail_url) art.src = track.thumbnail_url;
      if (title) title.textContent = track ? track.title : "RYTM";
      if (artist) artist.textContent = track ? track.artist : "Ready";
      if (time) time.textContent = formatTime(snapshot.position_ms || 0);
      if (playIcon) {
        playIcon.innerHTML = playing
          ? '<rect x="6" y="4" width="4" height="16"/><rect x="14" y="4" width="4" height="16"/>'
          : '<polygon points="7 4 20 12 7 20 7 4"/>';
      }
      if (likeBtn) {
        likeBtn.classList.toggle("active", Boolean(track && track.is_liked));
        likeBtn.style.color = (track && track.is_liked) ? "var(--danger)" : "";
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

    drawWave() {
      if (!this.canvas || !this.enabled) return;
      const ctx = this.canvas.getContext("2d");
      if (!ctx) return;
      const w = this.canvas.width;
      const h = this.canvas.height;
      ctx.clearRect(0, 0, w, h);

      const rootStyle = getComputedStyle(document.documentElement);
      const playedColor = rootStyle.getPropertyValue("--accent-luminous").trim() || "#e8b66c";
      const idleColor = rootStyle.getPropertyValue("--border-strong").trim() || "rgba(255,255,255,0.22)";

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
