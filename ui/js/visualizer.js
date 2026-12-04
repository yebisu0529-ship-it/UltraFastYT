(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const MODES = ["silk", "bars", "vinyl", "off"];

  class SpectrumVisualizer {
    constructor() {
      this.mode = "silk";
      this.canvases = new Map();
      this.target = new Float32Array(64);
      this.smooth = new Float32Array(64);
      this.peaks = new Float32Array(64);
      this.peakLevel = 0;
      this.phase = 0;
      this.running = false;
      this.raf = null;
      this.rafId = null;
      this.lastSpectrumAt = 0;
      this.accentColor = "#e8b66c";
      this.secondaryColor = "#5fe6b4";
      this.inkColor = "#f3f5f9";
      this.grooveColor = "rgba(255,255,255,0.16)";
      this.themeRefreshQueued = false;
      this.tick = this.tick.bind(this);

      if (typeof ResizeObserver !== "undefined") {
        this.resizeObserver = new ResizeObserver((entries) => {
          let becameVisible = false;
          for (const entry of entries) {
            const cr = entry.contentRect;
            if (cr && cr.width > 0 && cr.height > 0) {
              becameVisible = true;
              break;
            }
          }
          if (becameVisible) this.ensureRunning();
        });
      } else {
        this.resizeObserver = null;
      }

      // Theme changes and Theme Studio hover previews both land as attribute
      // mutations on <html> (data-theme / inline style for adaptive tint), so
      // observing them recolors the canvas with zero polling-timeout lag.
      if (typeof MutationObserver !== "undefined" && document.documentElement) {
        this.themeObserver = new MutationObserver(() => this.queueThemeRefresh());
        this.themeObserver.observe(document.documentElement, {
          attributeFilter: ["data-theme", "style"],
          childList: false,
          subtree: false
        });
      }
      if (typeof document !== "undefined" && document.addEventListener) {
        document.addEventListener("visibilitychange", () => {
          if (document.hidden) this.stopLoop();
          else this.ensureRunning();
        });
      }
    }

    queueThemeRefresh() {
      if (this.themeRefreshQueued) return;
      this.themeRefreshQueued = true;
      requestAnimationFrame(() => {
        this.themeRefreshQueued = false;
        this.refreshThemeColors();
      });
    }

    refreshThemeColors() {
      const themesApi = RYTM.themes;
      if (themesApi && typeof themesApi.getComputedColors === "function") {
        try {
          const c = themesApi.getComputedColors();
          this.accentColor = c.accentLuminous || c.accent || this.accentColor;
          this.secondaryColor = c.accentSecondary || c.secondary || this.secondaryColor;
          this.inkColor = c.textPrimary || c.text || this.inkColor;
          this.grooveColor = c.borderStrong || c.border || this.grooveColor;
          return;
        } catch (_) {
          // fall through to the computed-style probe below
        }
      }
      const probe = document.createElement("span");
      probe.style.display = "none";
      probe.style.color = "var(--accent-luminous)";
      document.body.appendChild(probe);
      this.accentColor = getComputedStyle(probe).color || "#e8b66c";
      probe.style.color = "var(--accent-secondary)";
      this.secondaryColor = getComputedStyle(probe).color || "#5fe6b4";
      probe.style.color = "var(--text-primary)";
      this.inkColor = getComputedStyle(probe).color || "#f3f5f9";
      probe.style.color = "var(--border-strong)";
      this.grooveColor = getComputedStyle(probe).color || "rgba(255,255,255,0.16)";
      probe.remove();
    }

    setMode(mode) {
      if (!MODES.includes(mode)) return;
      this.mode = mode;
      if (mode === "off") {
        this.canvases.forEach((entry) => {
          const ctx = entry.canvas.getContext("2d");
          if (ctx) ctx.clearRect(0, 0, entry.canvas.width, entry.canvas.height);
        });
        if (!this.hasActiveVisualMode()) {
          this.stopLoop();
          return;
        }
      }
      this.ensureRunning();
    }

    getMode() {
      return this.mode;
    }

    hasActiveVisualMode() {
      if (this.canvases.size === 0) return false;
      if (this.mode !== "off") return true;
      for (const entry of this.canvases.values()) {
        if (entry.modeOverride && entry.modeOverride !== "off") return true;
      }
      return false;
    }

    pruneDisconnected() {
      for (const [id, entry] of this.canvases.entries()) {
        if (!entry.canvas || !entry.canvas.isConnected) {
          if (this.resizeObserver && entry.canvas) {
            try { this.resizeObserver.unobserve(entry.canvas); } catch (_) {}
          }
          this.canvases.delete(id);
        }
      }
    }

    hasVisibleCanvas() {
      for (const entry of this.canvases.values()) {
        if (!entry.canvas || !entry.canvas.isConnected) continue;
        const activeMode = entry.modeOverride || this.mode;
        if (activeMode === "off") continue;
        const rect = entry.canvas.getBoundingClientRect();
        if (rect.width > 0 && rect.height > 0) return true;
      }
      return false;
    }

    register(id, canvas, options = {}) {
      if (!canvas) return;
      const prev = this.canvases.get(id);
      if (prev && prev.canvas && prev.canvas !== canvas && this.resizeObserver) {
        try { this.resizeObserver.unobserve(prev.canvas); } catch (_) {}
      }
      this.canvases.set(id, { canvas, modeOverride: options.modeOverride || null });
      if (this.resizeObserver) {
        try { this.resizeObserver.observe(canvas); } catch (_) {}
      }
      this.refreshThemeColors();
      this.ensureRunning();
    }

    unregister(id) {
      const prev = this.canvases.get(id);
      this.canvases.delete(id);
      if (prev && prev.canvas && this.resizeObserver) {
        let stillUsed = false;
        for (const entry of this.canvases.values()) {
          if (entry.canvas === prev.canvas) {
            stillUsed = true;
            break;
          }
        }
        if (!stillUsed) {
          try { this.resizeObserver.unobserve(prev.canvas); } catch (_) {}
        }
      }
      if (!this.hasActiveVisualMode()) {
        this.stopLoop();
      }
    }

    pushSpectrum(payload) {
      if (!payload || !Array.isArray(payload.bands)) return;
      const len = Math.min(64, payload.bands.length);
      for (let i = 0; i < len; i++) {
        const val = Number(payload.bands[i]) || 0;
        this.target[i] = Math.max(0, Math.min(1, val));
      }
      this.peakLevel = Math.max(0, Math.min(1, Number(payload.peak) || 0));
      this.lastSpectrumAt = typeof performance !== "undefined" ? performance.now() : Date.now();
      if (this.hasVisibleCanvas()) {
        this.ensureRunning();
      }
    }

    ensureRunning() {
      if (this.running || (typeof document !== "undefined" && document.hidden) || !this.hasActiveVisualMode()) return;
      this.running = true;
      this.raf = requestAnimationFrame(this.tick);
      this.rafId = this.raf;
    }

    ensureLoop() {
      return this.ensureRunning();
    }

    stopLoop() {
      this.running = false;
      if (this.raf !== null) {
        cancelAnimationFrame(this.raf);
        this.raf = null;
      }
      this.rafId = null;
    }

    tick() {
      if (!this.running) return;
      if ((typeof document !== "undefined" && document.hidden) || !this.hasActiveVisualMode()) {
        this.stopLoop();
        return;
      }

      this.pruneDisconnected();

      const visibleEntries = [];
      this.canvases.forEach((entry) => {
        const { canvas, modeOverride } = entry;
        const activeMode = modeOverride || this.mode;
        if (activeMode === "off") return;
        const rect = canvas.getBoundingClientRect();
        if (rect.width > 0 && rect.height > 0) {
          visibleEntries.push({ canvas, activeMode, rect });
        }
      });

      if (visibleEntries.length === 0) {
        this.running = false;
        this.raf = null;
        this.rafId = null;
        return;
      }

      this.raf = requestAnimationFrame(this.tick);
      this.rafId = this.raf;

      const now = typeof performance !== "undefined" ? performance.now() : Date.now();
      if (now - this.lastSpectrumAt > 400) {
        for (let i = 0; i < 64; i++) {
          const decayed = this.target[i] * 0.86;
          this.target[i] = decayed < 0.002 ? 0 : decayed;
        }
        const decayedPeak = this.peakLevel * 0.86;
        this.peakLevel = decayedPeak < 0.002 ? 0 : decayedPeak;
      }

      this.phase += 0.032 + this.peakLevel * 0.04;
      for (let i = 0; i < 64; i++) {
        const t = this.target[i];
        const cur = this.smooth[i];
        const coeff = t > cur ? 0.34 : 0.12;
        const next = cur + (t - cur) * coeff;
        this.smooth[i] = next;
        this.peaks[i] = Math.max(next, this.peaks[i] - 0.008);
      }

      visibleEntries.forEach(({ canvas, activeMode, rect }) => {
        if (rect.width < 8 || rect.height < 8) return;

        const dpr = Math.min(window.devicePixelRatio || 1, 2);
        const w = Math.round(rect.width * dpr);
        const h = Math.round(rect.height * dpr);
        if (canvas.width !== w || canvas.height !== h) {
          canvas.width = w;
          canvas.height = h;
        }

        const ctx = canvas.getContext("2d");
        if (!ctx) return;
        ctx.save();
        ctx.scale(dpr, dpr);
        ctx.clearRect(0, 0, rect.width, rect.height);

        if (activeMode === "silk") this.drawSilk(ctx, rect.width, rect.height);
        else if (activeMode === "bars") this.drawBars(ctx, rect.width, rect.height);
        else if (activeMode === "vinyl") this.drawVinyl(ctx, rect.width, rect.height);
        ctx.restore();
      });
    }

    drawSilk(ctx, w, h) {
      const mid = h * 0.54;
      const layers = [
        { color: this.accentColor, alpha: 0.92, width: 2.3, amp: 0.42, speed: 1.0, offset: 0 },
        { color: this.secondaryColor, alpha: 0.58, width: 1.6, amp: 0.34, speed: 1.35, offset: 1.6 },
        { color: this.inkColor, alpha: 0.24, width: 1.1, amp: 0.24, speed: 0.72, offset: 3.1 }
      ];

      layers.forEach((layer, li) => {
        ctx.beginPath();
        const pts = 48;
        for (let i = 0; i <= pts; i++) {
          const norm = i / pts;
          const x = norm * w;
          const bIdx = Math.min(63, Math.floor(norm * 48));
          const energy = this.smooth[bIdx] || 0.04;
          const env = Math.sin(norm * Math.PI);
          const wave = Math.sin(norm * 9.5 + this.phase * layer.speed + layer.offset) * (0.28 + energy * 1.1);
          const ripple = Math.cos(norm * 18 - this.phase * 1.4 + li) * energy * 0.36;
          const y = mid + (wave + ripple) * h * layer.amp * env;
          if (i === 0) ctx.moveTo(x, y);
          else ctx.lineTo(x, y);
        }
        ctx.strokeStyle = layer.color;
        ctx.globalAlpha = layer.alpha;
        ctx.lineWidth = layer.width;
        ctx.stroke();

        if (li === 0) {
          ctx.lineTo(w, h);
          ctx.lineTo(0, h);
          ctx.closePath();
          const grad = ctx.createLinearGradient(0, mid - h * 0.35, 0, h);
          grad.addColorStop(0, this.accentColor);
          grad.addColorStop(1, "transparent");
          ctx.fillStyle = grad;
          ctx.globalAlpha = 0.14;
          ctx.fill();
        }
      });
      ctx.globalAlpha = 1;
    }

    drawBars(ctx, w, h) {
      const count = w < 240 ? 28 : 48;
      const gap = 2.5;
      const barW = Math.max(2, (w - gap * (count - 1)) / count);
      const grad = ctx.createLinearGradient(0, h, 0, 4);
      grad.addColorStop(0, this.secondaryColor);
      grad.addColorStop(1, this.accentColor);

      for (let i = 0; i < count; i++) {
        const idx = Math.min(63, Math.floor((i / count) * 56));
        const val = this.smooth[idx];
        const peak = this.peaks[idx];
        const barH = Math.max(3, val * (h - 10));
        const x = i * (barW + gap);
        const y = h - barH;

        ctx.fillStyle = grad;
        ctx.globalAlpha = 0.88;
        ctx.beginPath();
        ctx.roundRect(x, y, barW, barH, [3, 3, 1, 1]);
        ctx.fill();

        const capY = Math.max(2, h - peak * (h - 10) - 3);
        ctx.fillStyle = this.inkColor;
        ctx.globalAlpha = 0.62;
        ctx.fillRect(x, capY, barW, 2);
      }
      ctx.globalAlpha = 1;
    }

    drawVinyl(ctx, w, h) {
      const cx = w / 2;
      const cy = h / 2;
      const maxR = Math.min(w, h) * 0.44;
      const baseR = maxR * 0.48;

      ctx.strokeStyle = this.grooveColor;
      ctx.lineWidth = 1;
      for (let r = baseR * 0.55; r <= baseR; r += 5) {
        ctx.beginPath();
        ctx.arc(cx, cy, r, 0, Math.PI * 2);
        ctx.stroke();
      }

      const rays = 64;
      for (let i = 0; i < rays; i++) {
        const angle = (i / rays) * Math.PI * 2 + this.phase * 0.25;
        const val = this.smooth[i];
        const r1 = baseR + 3;
        const r2 = r1 + val * (maxR - baseR);
        ctx.beginPath();
        ctx.moveTo(cx + Math.cos(angle) * r1, cy + Math.sin(angle) * r1);
        ctx.lineTo(cx + Math.cos(angle) * r2, cy + Math.sin(angle) * r2);
        ctx.strokeStyle = i % 2 === 0 ? this.accentColor : this.secondaryColor;
        ctx.globalAlpha = 0.42 + val * 0.58;
        ctx.lineWidth = 2;
        ctx.stroke();
      }

      ctx.globalAlpha = 0.88;
      ctx.beginPath();
      ctx.arc(cx, cy, baseR * 0.26 + this.peakLevel * 5, 0, Math.PI * 2);
      ctx.fillStyle = this.accentColor;
      ctx.fill();
      ctx.globalAlpha = 1;
    }
  }

  RYTM.visualizer = new SpectrumVisualizer();
})();
