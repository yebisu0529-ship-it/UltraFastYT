(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const MODES = ["silk", "bars", "vinyl", "prism", "off"];
  const MAX_PARTICLES = 72;
  const MAX_SHOCKWAVES = 8;
  const SPECTRUM_BANDS = 64;
  const SILENCE = 0.008;

  function clamp01(v) {
    const n = Number(v);
    if (!Number.isFinite(n)) return 0;
    return n < 0 ? 0 : n > 1 ? 1 : n;
  }

  let colorResolverCtx = null;

  function resolveColorViaCanvas(raw) {
    if (typeof document === "undefined") return null;
    try {
      if (!colorResolverCtx) {
        const c = document.createElement("canvas");
        c.width = 1;
        c.height = 1;
        colorResolverCtx = c.getContext("2d", { willReadFrequently: true });
      }
      if (!colorResolverCtx) return null;
      colorResolverCtx.clearRect(0, 0, 1, 1);
      colorResolverCtx.fillStyle = "rgba(0, 0, 0, 0)";
      colorResolverCtx.fillStyle = raw;
      colorResolverCtx.fillRect(0, 0, 1, 1);
      const px = colorResolverCtx.getImageData(0, 0, 1, 1).data;
      if (px && px[3] > 0) {
        return [px[0], px[1], px[2]];
      }
    } catch (_) {}
    return null;
  }

  function resolveColorViaDom(raw) {
    if (typeof document === "undefined" || !document.body) return null;
    try {
      const el = document.createElement("span");
      el.style.display = "none";
      el.style.color = raw;
      document.body.appendChild(el);
      const computed = getComputedStyle(el).color;
      el.remove();
      if (computed && computed !== raw) {
        return parseRgbDirect(computed);
      }
    } catch (_) {}
    return null;
  }

  function parseRgbDirect(raw) {
    if (raw.startsWith("#")) {
      const hex = raw.slice(1);
      if (hex.length === 3 || hex.length === 4) {
        return [
          parseInt(hex[0] + hex[0], 16) || 0,
          parseInt(hex[1] + hex[1], 16) || 0,
          parseInt(hex[2] + hex[2], 16) || 0
        ];
      }
      if (hex.length >= 6) {
        return [
          parseInt(hex.slice(0, 2), 16) || 0,
          parseInt(hex.slice(2, 4), 16) || 0,
          parseInt(hex.slice(4, 6), 16) || 0
        ];
      }
    }
    const rgbMatch = /rgba?\(\s*([\d.]+)(%?)\s*[\s,]\s*([\d.]+)(%?)\s*[\s,]\s*([\d.]+)(%?)/i.exec(raw);
    if (rgbMatch) {
      const toByte = (val, pct) => {
        const n = Number(val) || 0;
        const scaled = pct === "%" ? (n / 100) * 255 : n;
        return Math.max(0, Math.min(255, Math.round(scaled)));
      };
      return [
        toByte(rgbMatch[1], rgbMatch[2]),
        toByte(rgbMatch[3], rgbMatch[4]),
        toByte(rgbMatch[5], rgbMatch[6])
      ];
    }
    const srgbMatch = /color\(\s*srgb\s+([-\d.]+)\s+([-\d.]+)\s+([-\d.]+)/i.exec(raw);
    if (srgbMatch) {
      return [
        Math.max(0, Math.min(255, Math.round((Number(srgbMatch[1]) || 0) * 255))),
        Math.max(0, Math.min(255, Math.round((Number(srgbMatch[2]) || 0) * 255))),
        Math.max(0, Math.min(255, Math.round((Number(srgbMatch[3]) || 0) * 255)))
      ];
    }
    return null;
  }

  function parseRgbComponents(color) {
    const raw = String(color || "").trim();
    if (!raw) return [232, 182, 108];
    const direct = parseRgbDirect(raw);
    if (direct) return direct;
    const fromCanvas = resolveColorViaCanvas(raw);
    if (fromCanvas) return fromCanvas;
    const fromDom = resolveColorViaDom(raw);
    if (fromDom) return fromDom;
    return [232, 182, 108];
  }

  function rgbLuminance(rgb) {
    return (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]) / 255;
  }

  function ensureStageLuminousRgb(rgb, minLum, fallbackRgb) {
    const lum = rgbLuminance(rgb);
    if (lum >= minLum) return rgb;
    if (fallbackRgb) return fallbackRgb.slice();
    const t = Math.min(0.75, (minLum - lum) / Math.max(0.1, 1 - lum));
    return [
      Math.round(rgb[0] + (243 - rgb[0]) * t),
      Math.round(rgb[1] + (245 - rgb[1]) * t),
      Math.round(rgb[2] + (249 - rgb[2]) * t)
    ];
  }

  function rgbaFromRgb(rgb, alpha) {
    const a = Math.max(0, Math.min(1, Number(alpha) || 0));
    return `rgba(${rgb[0]},${rgb[1]},${rgb[2]},${a.toFixed(3)})`;
  }

  class SpectrumVisualizer {
    constructor() {
      this.mode = "silk";
      this.canvases = new Map();
      this.target = new Float32Array(SPECTRUM_BANDS);
      this.shortPower = new Float32Array(SPECTRUM_BANDS);
      this.longPower = new Float32Array(SPECTRUM_BANDS);
      this.envelope = new Float32Array(SPECTRUM_BANDS);
      this.onsets = new Float32Array(SPECTRUM_BANDS);
      this.sustain = new Float32Array(SPECTRUM_BANDS);
      this.peaks = new Float32Array(SPECTRUM_BANDS);
      this.lastAudioAt = null;
      this.spectrumPeak = 0;
      this.spectrumLevel = 0;
      this.peakLevel = 0;
      this.bassLevel = 0;
      this.midLevel = 0;
      this.trebleLevel = 0;
      this.lastBeatAt = -Infinity;
      this.beatReady = true;
      this.running = false;
      this.raf = null;
      this.rafId = null;
      this.lastSpectrumAt = -Infinity;
      this.lastAudibleAt = -Infinity;
      this.accentColor = "#e8b66c";
      this.secondaryColor = "#5fe6b4";
      this.inkColor = "#f3f5f9";
      this.accentRgb = parseRgbComponents(this.accentColor);
      this.secondaryRgb = parseRgbComponents(this.secondaryColor);
      this.inkRgb = parseRgbComponents(this.inkColor);
      this.themeRefreshQueued = false;
      this.consecutiveErrors = 0;
      this.particles = Array.from({ length: MAX_PARTICLES }, (_, idx) => ({
        x: (idx * 0.6180339) % 1,
        y: (idx * 0.381966) % 1,
        vx: 0,
        vy: -0.0012 - (idx % 5) * 0.00035,
        size: 1.4 + (idx % 4) * 0.85,
        life: (idx % 10) / 10,
        maxLife: 1,
        kind: idx % 3
      }));
      this.shockwaves = Array.from({ length: MAX_SHOCKWAVES }, () => ({
        active: false,
        progress: 0,
        strength: 0,
        colorKind: 0
      }));
      this.tick = this.tick.bind(this);

      this.coverHalo = null;
      this.haloFailed = false;
      this.haloLastAt = 0;
      this.haloBeatSeen = 0;
      this.haloTrack = null;
      this.haloIgnoreThrough = -Infinity;
      this.haloPulsing = false;
      this.haloLastBurst = -Infinity;
      this.haloFeel = { live: false, fx: "dynamic", bass: 0, mid: 0, treble: 0, peak: 0, onBeat: false };
      this._haloColors = [this.accentColor, this.secondaryColor, this.inkColor];
      this.haloColors = this._haloColors;
      this._visibleEntries = [];
      this.reducedMotionQuery = null;
      if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
        try {
          this.reducedMotionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
          const onMotionChange = () => {
            if (!this.isReducedMotion()) this.ensureRunning();
          };
          if (typeof this.reducedMotionQuery?.addEventListener === "function") {
            this.reducedMotionQuery.addEventListener("change", onMotionChange);
          } else if (typeof this.reducedMotionQuery?.addListener === "function") {
            this.reducedMotionQuery.addListener(onMotionChange);
          }
        } catch (_) {}
      }

      if (typeof ResizeObserver !== "undefined") {
        this.resizeObserver = new ResizeObserver((entries) => {
          let becameVisible = false;
          for (const entry of entries) {
            this.invalidateLayoutCache(entry.target || null);
            const cr = entry.contentRect;
            if (cr && cr.width > 0 && cr.height > 0) {
              becameVisible = true;
            }
          }
          if (becameVisible) this.ensureRunning();
        });
      } else {
        this.resizeObserver = null;
      }

      this.onWindowResize = () => {
        this.invalidateLayoutCache();
        this.ensureRunning();
      };
      if (typeof window !== "undefined" && typeof window.addEventListener === "function") {
        window.addEventListener("resize", this.onWindowResize, { passive: true });
      }

      if (typeof MutationObserver !== "undefined" && document.documentElement) {
        this.themeObserver = new MutationObserver(() => this.queueThemeRefresh());
        this.themeObserver.observe(document.documentElement, {
          attributeFilter: ["data-theme", "style"],
          childList: false,
          subtree: false
        });
      }
      if (typeof MutationObserver !== "undefined" && typeof document !== "undefined" && document.body) {
        this.bodyStateObserver = new MutationObserver(() => {
          const wave = typeof window !== "undefined" ? window.__rytmWaveformState : null;
          const bodyPlaying = Boolean(document.body?.classList?.contains?.("is-playing"));
          if (bodyPlaying || (wave?.playing && this.readFxMode(wave) !== "off")) {
            this.ensureRunning();
          }
        });
        try {
          this.bodyStateObserver.observe(document.body, {
            attributes: true,
            attributeFilter: ["data-waveform-fx", "class"],
            childList: false,
            subtree: false
          });
        } catch (_) {}
      }
      if (typeof document !== "undefined" && document.addEventListener) {
        document.addEventListener("visibilitychange", () => {
          if (document.hidden) {
            this.stopLoop();
          } else {
            this.invalidateLayoutCache();
            this.ensureRunning();
          }
        });
      }
    }

    queueThemeRefresh() {
      if (this.themeRefreshQueued) return;
      this.themeRefreshQueued = true;
      requestAnimationFrame(() => {
        this.themeRefreshQueued = false;
      this.consecutiveErrors = 0;
        this.refreshThemeColors();
      });
    }

    applyResolvedPalette() {
      const rawAccent = parseRgbComponents(this.accentColor);
      const rawSecondary = parseRgbComponents(this.secondaryColor);
      const rawInk = parseRgbComponents(this.inkColor);
      // .stage-left is always dark (#080a10); keep additive glow colors luminous on light themes.
      this.accentRgb = ensureStageLuminousRgb(rawAccent, 0.28, null);
      this.secondaryRgb = ensureStageLuminousRgb(rawSecondary, 0.28, null);
      this.inkRgb = ensureStageLuminousRgb(rawInk, 0.45, [243, 245, 249]);
      this.accentColor = `rgb(${this.accentRgb[0]},${this.accentRgb[1]},${this.accentRgb[2]})`;
      this.secondaryColor = `rgb(${this.secondaryRgb[0]},${this.secondaryRgb[1]},${this.secondaryRgb[2]})`;
      this.inkColor = `rgb(${this.inkRgb[0]},${this.inkRgb[1]},${this.inkRgb[2]})`;
      if (this._haloColors) {
        this._haloColors[0] = this.accentColor;
        this._haloColors[1] = this.secondaryColor;
        this.haloColors = this._haloColors;
        this._haloColors[2] = this.inkColor;
      }
    }

    refreshThemeColors() {
      const themesApi = RYTM.themes;
      if (themesApi && typeof themesApi.getComputedColors === "function") {
        try {
          const c = themesApi.getComputedColors();
          this.accentColor = c.accentLuminous || c.accent || this.accentColor;
          this.secondaryColor = c.accentSecondary || c.secondary || this.secondaryColor;
          this.inkColor = c.textPrimary || c.text || this.inkColor;
          this.applyResolvedPalette();
          return;
        } catch (_) {}
      }
      if (!document.body) return;
      const probe = document.createElement("span");
      probe.style.display = "none";
      probe.style.color = "var(--accent-luminous)";
      document.body.appendChild(probe);
      this.accentColor = getComputedStyle(probe).color || "#e8b66c";
      probe.style.color = "var(--accent-secondary)";
      this.secondaryColor = getComputedStyle(probe).color || "#5fe6b4";
      probe.style.color = "var(--text-primary)";
      this.inkColor = getComputedStyle(probe).color || "#f3f5f9";
      probe.remove();
      this.applyResolvedPalette();
    }

    setMode(mode) {
      if (!MODES.includes(mode)) return;
      this.mode = mode;
      const stageLeft = document.querySelector("#view-stage .stage-left");
      if (stageLeft) stageLeft.dataset.vizMode = mode;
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
          if (this.resizeObserver) {
            if (entry.canvas) {
              try { this.resizeObserver.unobserve(entry.canvas); } catch (_) {}
            }
            if (entry.coverEl) {
              try { this.resizeObserver.unobserve(entry.coverEl); } catch (_) {}
            }
          }
          entry.panelObserver?.disconnect?.();
          this.canvases.delete(id);
        }
      }
    }

    invalidateLayoutCache(target = null) {
      for (const entry of this.canvases.values()) {
        if (!target || entry.canvas === target) {
          entry.rectDirty = true;
          entry.coverDirty = true;
        } else if (entry.coverEl === target) {
          entry.coverDirty = true;
        }
      }
    }

    readCanvasMetrics(entry) {
      const canvas = entry?.canvas;
      if (!canvas) return null;
      const rect = entry.rect || (entry.rect = { width: 0, height: 0, left: 0, top: 0 });
      const dpr = Math.min((typeof window !== "undefined" && window.devicePixelRatio) || 1, 2);
      if (entry._cachedCanvas !== canvas) {
        entry._cachedCanvas = canvas;
        entry.rectDirty = true;
        entry.coverDirty = true;
      }
      if (entry.rectDirty !== false) {
        const raw = typeof canvas.getBoundingClientRect === "function"
          ? canvas.getBoundingClientRect()
          : { width: canvas.width || 0, height: canvas.height || 0, left: 0, top: 0 };
        rect.width = Number(raw?.width) || 0;
        rect.height = Number(raw?.height) || 0;
        rect.left = Number(raw?.left) || 0;
        rect.top = Number(raw?.top) || 0;
        entry.rectDirty = false;
        entry.dpr = dpr;
        entry.pixelWidth = Math.round(rect.width * dpr);
        entry.pixelHeight = Math.round(rect.height * dpr);
      } else if (entry.dpr !== dpr) {
        entry.dpr = dpr;
        entry.pixelWidth = Math.round(rect.width * dpr);
        entry.pixelHeight = Math.round(rect.height * dpr);
      }
      return rect;
    }

    hasVisibleCanvas() {
      for (const entry of this.canvases.values()) {
        if (!entry.canvas || !entry.canvas.isConnected) continue;
        const activeMode = entry.modeOverride || this.mode;
        if (activeMode === "off") continue;
        if (!this.resizeObserver && entry.rect && (entry.rect.width <= 0 || entry.rect.height <= 0)) {
          entry.rectDirty = true;
        }
        const rect = this.readCanvasMetrics(entry);
        if (rect && rect.width > 0 && rect.height > 0) return true;
      }
      return false;
    }

    register(id, canvas, options = {}) {
      if (!canvas) return;
      const prev = this.canvases.get(id);
      if (prev) {
        if (prev.canvas && prev.canvas !== canvas && this.resizeObserver) {
          try { this.resizeObserver.unobserve(prev.canvas); } catch (_) {}
        }
        if (prev.coverEl && this.resizeObserver) {
          try { this.resizeObserver.unobserve(prev.coverEl); } catch (_) {}
        }
        prev.panelObserver?.disconnect?.();
      }
      const rect = { width: 0, height: 0, left: 0, top: 0 };
      const entry = {
        canvas,
        _cachedCanvas: canvas,
        modeOverride: options.modeOverride || null,
        painted: true,
        rect,
        dpr: 1,
        pixelWidth: 0,
        pixelHeight: 0,
        rectDirty: true,
        coverBox: { width: 0, height: 0, left: 0, top: 0 },
        coverDirty: true,
        viewItem: null
      };
      entry.viewItem = { canvas, activeMode: entry.modeOverride || this.mode, rect, entry, shape: null };
      this.canvases.set(id, entry);
      if (this.resizeObserver) {
        try { this.resizeObserver.observe(canvas); } catch (_) {}
      }
      this.refreshThemeColors();
      this.ensureRunning();
    }

    unregister(id) {
      const prev = this.canvases.get(id);
      this.canvases.delete(id);
      if (prev) {
        prev.panelObserver?.disconnect?.();
        if (this.resizeObserver) {
          if (prev.coverEl) {
            try { this.resizeObserver.unobserve(prev.coverEl); } catch (_) {}
          }
          if (prev.canvas) {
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
        }
      }
      if (!this.hasActiveVisualMode()) {
        this.stopLoop();
      }
    }

    browserSpectrum(analyser, sampleRate) {
      analyser.fftSize = sampleRate > 64000 ? 4096 : 2048;
      analyser.minDecibels = -90;
      analyser.maxDecibels = -12;
      analyser.smoothingTimeConstant = 0;
      const bins = new Uint8Array(analyser.frequencyBinCount);
      const binHz = sampleRate / analyser.fftSize;
      const last = bins.length - 1;
      const edges = Array.from({ length: SPECTRUM_BANDS + 1 }, (_, i) =>
        20 * Math.pow(1000, i / SPECTRUM_BANDS) / binHz);
      const ranges = edges.slice(0, -1).map((lo, i) => {
        const hi = Math.min(last, edges[i + 1]);
        const center = Math.max(1, Math.min(last, Math.sqrt(lo * hi)));
        return { lo: Math.max(1, Math.ceil(lo)), hi: Math.floor(hi), center };
      });
      const bands = new Array(SPECTRUM_BANDS).fill(0);
      const frame = { bands, peak: 0, position_ms: 0 };
      let lastVolume = 1;
      return (positionMs, volume = 1) => {
        frame.position_ms = positionMs;
        frame.peak = 0;
        if (!(volume > 0)) {
          bands.fill(0);
          return frame;
        }
        if (lastVolume !== volume) {
          const offset = 20 * Math.log10(Math.max(0.001, Math.min(1, volume)));
          analyser.minDecibels = -90 + offset;
          analyser.maxDecibels = -12 + offset;
          lastVolume = volume;
        }
        analyser.getByteFrequencyData(bins);
        for (let i = 0; i < SPECTRUM_BANDS; i++) {
          // unslop-anything-ignore welcome-back
          const { lo, hi, center } = ranges[i];
          let strongest = 0;
          if (lo > hi && lo <= last) {
            const j = Math.floor(center);
            strongest = bins[j] + (bins[Math.min(last, j + 1)] - bins[j]) * (center - j);
          } else {
            for (let j = lo; j <= hi; j++) strongest = Math.max(strongest, bins[j]);
          }
          bands[i] = (strongest / 255) ** 2;
          frame.peak = Math.max(frame.peak, bands[i]);
        }
        return frame;
      };
    }

    pushSpectrum(payload) {
      if (!payload || !Array.isArray(payload.bands)) return;
      this.spectrumPeak = clamp01(payload.peak);
      let max = this.spectrumPeak;
      for (let i = 0; i < SPECTRUM_BANDS; i++) {
        const value = clamp01(payload.bands[i]);
        this.target[i] = value;
        max = Math.max(max, value);
      }
      this.lastSpectrumAt = typeof performance !== "undefined" ? performance.now() : Date.now();
      if (max > SILENCE) {
        this.lastAudibleAt = this.lastSpectrumAt;
        if (!this.running && this.hasVisibleCanvas()) this.ensureRunning();
      }
    }

    ensureRunning() {
      if (this.running || (typeof document !== "undefined" && document.hidden) || !this.hasActiveVisualMode()) return;
      if (!this.resizeObserver) {
        for (const entry of this.canvases.values()) {
          if (entry.rect && (entry.rect.width <= 0 || entry.rect.height <= 0)) {
            entry.rectDirty = true;
          }
        }
      }
      this.consecutiveErrors = 0;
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
      this.resetCoverHalo();
    }

    resetCoverHalo() {
      this.haloLastAt = 0;
      this.haloBeatSeen = this.lastBeatAt;
      this.haloIgnoreThrough = this.lastSpectrumAt;
      this.haloPulsing = false;
      this.haloLastBurst = -Infinity;
      if (this.coverHalo) this.coverHalo.clear();
    }

    spawnShockwave(strength) {
      let slot = this.shockwaves.find((s) => !s.active);
      if (!slot) slot = this.shockwaves[0];
      slot.active = true;
      slot.progress = 0;
      slot.strength = clamp01(strength);
      slot.colorKind = (slot.colorKind + 1) % 2;
    }

    spawnParticleBurst(count, strength) {
      let spawned = 0;
      for (let i = 0; i < this.particles.length && spawned < count; i++) {
        const p = this.particles[i];
        if (p.life < 0.72) continue;
        p.x = 0.25 + Math.random() * 0.5;
        p.y = 0.35 + Math.random() * 0.35;
        const ang = Math.random() * Math.PI * 2;
        const spd = 0.002 + strength * 0.005;
        p.vx = Math.cos(ang) * spd;
        p.vy = Math.sin(ang) * spd - 0.0015;
        p.size = 1.8 + Math.random() * 2.6;
        p.life = 0;
        p.maxLife = 0.75 + Math.random() * 0.5;
        p.kind = spawned % 3;
        spawned++;
      }
    }

    updateAudioState(now) {
      const frameMs = now - (this.lastAudioAt ?? now - 1000 / 60);
      this.lastAudioAt = now;
      const fresh = now - this.lastSpectrumAt < 250;
      if (frameMs > 1000) {
        this.shortPower.fill(0);
        this.longPower.fill(0);
        this.peaks.fill(0);
        this.peakLevel = 0;
        this.beatReady = true;
        for (const wave of this.shockwaves) wave.active = false;
      }
      const dt = Math.min(100, frameMs);
      const attack = 1 - Math.exp(-dt / 28);
      const release = 1 - Math.exp(-dt / 135);
      const integrate = 1 - Math.exp(-dt / 550);
      const fall = Math.exp(-dt / 210);
      let bassPower = 0;
      let midPower = 0;
      let treblePower = 0;
      let bassOnset = 0;
      let strongest = 0;

      for (let i = 0; i < SPECTRUM_BANDS; i++) {
        const sample = fresh ? this.target[i] : 0;
        const power = sample * sample;
        const short = this.shortPower[i];
        const next = short + (power - short) * (power > short ? attack : release);
        const long = this.longPower[i] + (power - this.longPower[i]) * integrate;
        const level = Math.sqrt(next);
        const sustain = Math.sqrt(long);
        const onset = Math.max(0, level - sustain);
        this.shortPower[i] = next;
        this.longPower[i] = long;
        this.envelope[i] = level;
        this.sustain[i] = sustain;
        this.onsets[i] = onset;
        this.peaks[i] = Math.max(level, this.peaks[i] * fall);
        strongest = Math.max(strongest, level);

        if (i < 20) {
          bassPower += next;
          bassOnset += onset * onset;
        } else if (i < 46) {
          midPower += next;
        } else {
          treblePower += next;
        }
      }

      const bass = this.bassLevel = Math.sqrt(bassPower / 20);
      this.midLevel = Math.sqrt(midPower / 26);
      this.trebleLevel = Math.sqrt(treblePower / 18);
      const peakTarget = fresh ? this.spectrumPeak : 0;
      this.peakLevel += (peakTarget - this.peakLevel) * (peakTarget > this.peakLevel ? attack : release);

      const onset = Math.sqrt(bassOnset / 20);
      if (onset < 0.035) this.beatReady = true;
      if (this.beatReady && onset > 0.07 && now - this.lastBeatAt > 160) {
        this.beatReady = false;
        this.lastBeatAt = now;
        this.spawnShockwave(clamp01(onset * 3));
        this.spawnParticleBurst(6, bass);
      }

      for (const wave of this.shockwaves) {
        if (!wave.active) continue;
        wave.progress += dt / 680;
        if (wave.progress >= 1) wave.active = false;
      }

      if (strongest > SILENCE) {
        const step = dt / (1000 / 60);
        const drift = (1 + bass * 2.2) * step;
        for (const p of this.particles) {
          p.x += p.vx * drift;
          p.y += p.vy * drift;
          p.life += 0.011 * step;
          if (p.life >= p.maxLife || p.y < -0.05 || p.x < -0.05 || p.x > 1.05) {
            p.x = Math.random();
            p.y = 0.68 + Math.random() * 0.34;
            p.vx = (Math.random() - 0.5) * 0.0014;
            p.vy = -(0.001 + Math.random() * 0.0022);
            p.size = 1.4 + Math.random() * 2.5;
            p.life = 0;
            p.maxLife = 0.8 + Math.random() * 0.5;
          }
        }
      }
      this.spectrumLevel = strongest;
      return strongest > SILENCE || this.shockwaves.some((wave) => wave.active);
    }

    readFxMode(wave) {
      let raw = wave?.fxMode || "";
      if (!raw && document.body) raw = document.body.getAttribute?.("data-waveform-fx") || "";
      const norm = String(raw || "dynamic").trim().toLowerCase();
      return norm === "off" || norm === "subtle" ? norm : "dynamic";
    }

    isReducedMotion() {
      return Boolean(this.reducedMotionQuery && this.reducedMotionQuery.matches);
    }

    // The canvas that sits behind a Stage cover owns the halo. Other canvases have no cover.
    findCover(entry) {
      const known = entry.coverEl;
      if (known && known.isConnected !== false) return known;
      if (known === null) return null;
      const panel = typeof entry.canvas.closest === "function" ? entry.canvas.closest(".stage-left") : null;
      entry.coverEl = panel ? panel.querySelector(".stage-cover-wrap") : null;
      if (entry.coverEl && this.resizeObserver) {
        try { this.resizeObserver.observe(entry.coverEl); } catch (_) {}
      }
      if (panel && !entry.panelObserver && typeof MutationObserver !== "undefined") {
        entry.panelObserver = new MutationObserver(() => {
          entry.rectDirty = true;
          entry.coverDirty = true;
          this.ensureRunning();
        });
        try {
          entry.panelObserver.observe(panel, {
            attributes: true,
            attributeFilter: ["class", "data-viz-mode"],
            childList: false,
            subtree: false
          });
        } catch (_) {}
      }
      return entry.coverEl;
    }

    stageCoverShape(item) {
      if (item.shape) return item.shape;
      if (item.rect.height < 150) return null;
      const entry = item.entry;
      const coverEl = this.findCover(entry);
      if (!coverEl) return null;
      if (entry._cachedCoverEl !== coverEl) {
        entry._cachedCoverEl = coverEl;
        entry.coverDirty = true;
      }
      const box = entry.coverBox || (entry.coverBox = { width: 0, height: 0, left: 0, top: 0 });
      if (entry.coverDirty !== false || (!this.resizeObserver && (box.width <= 0 || box.height <= 0))) {
        const rawBox = typeof coverEl.getBoundingClientRect === "function"
          ? coverEl.getBoundingClientRect()
          : null;
        box.width = Number(rawBox?.width) || 0;
        box.height = Number(rawBox?.height) || 0;
        box.left = Number(rawBox?.left) || 0;
        box.top = Number(rawBox?.top) || 0;
        entry.coverDirty = false;
      }
      if (box.width < 8 || box.height < 8) return null;
      const shape = entry.coverShape ??= {};
      shape.x = box.left - item.rect.left;
      shape.y = box.top - item.rect.top;
      shape.w = box.width;
      shape.h = box.height;
      shape.r = item.activeMode === "vinyl" ? Math.min(box.width, box.height) / 2 : (RYTM.coverHalo?.TUNING?.cornerPx ?? 0);
      shape.room = Math.min(shape.x, item.rect.width - shape.x - shape.w);
      item.shape = shape;
      return shape;
    }

    // Moves the halo one frame and returns the visible canvas it should be drawn into, or null.
    // Waveform FX "off", the OS Reduce Motion setting and the "off" viz mode all end up as null.
    stepCoverHalo(now, items) {
      const api = RYTM.coverHalo;
      if (!api) return null;
      const wave = window.__rytmWaveformState;
      const track = wave?.trackId ?? null;
      if (this.haloTrack !== track) {
        if (this.haloTrack !== null) this.resetCoverHalo();
        this.haloTrack = track;
        this.haloFailed = false;
      }
      if (this.haloFailed) return null;
      const fx = this.readFxMode(wave);
      if (fx === "off" || this.isReducedMotion()) {
        this.resetCoverHalo();
        return null;
      }
      const target = items.find(item => this.stageCoverShape(item));
      if (!target) {
        this.resetCoverHalo();
        return null;
      }

      const paused = wave?.playing === false;
      if (paused) this.haloIgnoreThrough = this.lastSpectrumAt;
      if (!this.coverHalo) {
        if (paused) return null;
        this.coverHalo = new api.CoverHalo();
      }
      const halo = this.coverHalo;
      const dt = this.haloLastAt ? (now - this.haloLastAt) / 1000 : 0;
      this.haloLastAt = now;

      const feel = this.haloFeel;
      const fft = !paused && this.lastSpectrumAt > this.haloIgnoreThrough
        && now - this.lastSpectrumAt < api.TUNING.idleAfterMs;
      const mapped = wave?.playing && wave.map;
      const scale = fx === "subtle" ? 0.45 : 1;
      const energy = mapped ? clamp01((wave.energy || 0) / scale) : 0;
      const pulse = mapped && energy > 0.02 ? clamp01((wave.beat || 0) / scale) : 0;
      feel.fx = fx;
      const bass = fft ? this.bassLevel : 0;
      feel.bass = Math.max(bass, pulse * Math.min(1, energy * 3));
      feel.mid = fft ? this.midLevel : 0;
      feel.treble = fft ? this.trebleLevel : 0;
      feel.peak = Math.max(fft ? this.peakLevel : 0, energy);
      feel.live = Math.max(feel.peak, feel.bass, feel.mid, feel.treble) > 0.012;
      const attack = Math.max(pulse, fft ? Math.min(this.peakLevel * 4, bass * 15) : 0);
      const rising = !this.haloPulsing && attack >= 0.24;
      this.haloPulsing = rising || (this.haloPulsing && attack > 0.11);
      feel.onBeat = (rising || (bass > 0.22 && this.lastBeatAt !== this.haloBeatSeen))
        && now - this.haloLastBurst >= 180;
      if (feel.onBeat) this.haloLastBurst = now;
      this.haloBeatSeen = this.lastBeatAt;
      this._haloColors[0] = this.accentColor;
      this._haloColors[1] = this.secondaryColor;
      this._haloColors[2] = this.inkColor;
      halo.update(dt, feel, target.shape);
      return target;
    }

    tick() {
      if (!this.running) return;
      if ((typeof document !== "undefined" && document.hidden) || !this.hasActiveVisualMode()) {
        this.stopLoop();
        return;
      }

      this.pruneDisconnected();

      const visibleEntries = this._visibleEntries;
      visibleEntries.length = 0;
      this.canvases.forEach((entry) => {
        const { canvas, modeOverride } = entry;
        const activeMode = modeOverride || this.mode;
        if (activeMode === "off") return;
        const rect = this.readCanvasMetrics(entry);
        if (rect && rect.width > 0 && rect.height > 0) {
          const item = entry.viewItem || (entry.viewItem = { canvas, activeMode, rect, entry, shape: null });
          item.canvas = canvas;
          item.activeMode = activeMode;
          item.rect = rect;
          item.entry = entry;
          item.shape = null;
          visibleEntries.push(item);
        }
      });

      if (visibleEntries.length === 0) {
        this.running = false;
        this.raf = null;
        this.rafId = null;
        this.resetCoverHalo();
        return;
      }

      const now = typeof performance !== "undefined" ? performance.now() : Date.now();
      const spectrumVisible = this.updateAudioState(now);

      let haloTarget = null;
      try {
        haloTarget = this.stepCoverHalo(now, visibleEntries);
      } catch (_) {
        this.haloFailed = true;
        this.coverHalo = null;
      }

      let frameHadError = false;
      const wave = window.__rytmWaveformState;
      const mappedPlayback = wave?.playing && wave.map;
      const shouldPaint = spectrumVisible || this.peakLevel > SILENCE
        || now - this.lastAudibleAt < 2500 || mappedPlayback || this.coverHalo?.alive > 0;
      for (const item of visibleEntries) {
        const { canvas, activeMode, rect, entry } = item;
        if (rect.width < 8 || rect.height < 8) {
          if (!shouldPaint) entry.painted = false;
          continue;
        }
        if (!shouldPaint && !entry.painted) continue;
        entry.painted = Boolean(shouldPaint);

        const dpr = entry.dpr;
        const w = entry.pixelWidth;
        const h = entry.pixelHeight;
        if (canvas.width !== w || canvas.height !== h) {
          canvas.width = w;
          canvas.height = h;
        }

        const ctx = canvas.getContext("2d");
        if (!ctx) continue;
        const compact = rect.height < 150;
        ctx.save();
        try {
          ctx.scale(dpr, dpr);
          ctx.clearRect(0, 0, rect.width, rect.height);

          if (spectrumVisible) {
            const cover = this.stageCoverShape(item);
            if (cover?.room >= 28 && activeMode !== "vinyl") {
              this.drawCoverSpectrum(ctx, rect.width, rect.height, activeMode, cover);
            } else if (activeMode === "silk") this.drawAurora(ctx, rect.width, rect.height, compact);
            else if (activeMode === "bars") this.drawNeonBars(ctx, rect.width, rect.height, compact);
            else if (activeMode === "vinyl") this.drawRadialCorona(ctx, rect.width, rect.height, compact, cover);
            else if (activeMode === "prism") this.drawPrism(ctx, rect.width, rect.height, compact);
          }

          if (item === haloTarget) {
            try {
              this.coverHalo.draw(ctx, this._haloColors);
            } catch (_) {
              this.haloFailed = true;
              this.coverHalo = null;
            }
          }
        } catch (err) {
          frameHadError = true;
          this.consecutiveErrors += 1;
          if (this.consecutiveErrors >= 3) {
            this.stopLoop();
            return;
          }
        } finally {
          ctx.restore();
        }
      }

      if (!frameHadError) {
        this.consecutiveErrors = 0;
      }

      if (!shouldPaint && !visibleEntries.some((it) => it.entry.painted)) {
        this.stopLoop();
        return;
      }
      if (this.running) {
        this.raf = requestAnimationFrame(this.tick);
        this.rafId = this.raf;
      }
    }

    drawShockwaves(ctx, cx, cy, maxR, compact) {
      if (compact) return;
      ctx.save();
      ctx.globalCompositeOperation = "lighter";
      for (let i = 0; i < this.shockwaves.length; i++) {
        const sw = this.shockwaves[i];
        if (!sw.active) continue;
        const r = maxR * (0.24 + sw.progress * 0.86);
        const alpha = (1 - sw.progress) * (0.28 + sw.strength * 0.32);
        const rgb = sw.colorKind === 0 ? this.accentRgb : this.secondaryRgb;
        ctx.strokeStyle = rgbaFromRgb(rgb, alpha);
        ctx.lineWidth = Math.max(1, (1 - sw.progress) * 3.5);
        ctx.beginPath();
        ctx.arc(cx, cy, r, 0, Math.PI * 2);
        ctx.stroke();
      }
      ctx.restore();
    }

    drawBokehParticles(ctx, w, h, compact, intensity) {
      if (compact || intensity <= SILENCE) return;
      ctx.save();
      ctx.globalCompositeOperation = "lighter";
      for (let i = 0; i < this.particles.length; i++) {
        const p = this.particles[i];
        const fade = Math.sin(Math.min(1, p.life / p.maxLife) * Math.PI);
        const alpha = fade * Math.min(0.75, intensity * 1.6);
        if (alpha <= 0.02) continue;
        const rgb = p.kind === 0 ? this.accentRgb : (p.kind === 1 ? this.secondaryRgb : this.inkRgb);
        const px = p.x * w;
        const py = p.y * h;
        const rad = p.size * (0.9 + this.trebleLevel * 1.4);
        ctx.fillStyle = rgbaFromRgb(rgb, alpha);
        ctx.beginPath();
        ctx.arc(px, py, rad, 0, Math.PI * 2);
        ctx.fill();
      }
      ctx.restore();
    }

    drawCoverSpectrum(ctx, w, h, mode, cover) {
      const reach = Math.min(cover.room - 17, cover.w * 0.55);
      const span = cover.h - 8;
      const bottom = cover.y + cover.h - 4;
      const gradient = ctx.createLinearGradient(0, bottom, 0, bottom - span);
      gradient.addColorStop(0, this.accentColor);
      gradient.addColorStop(0.52, this.secondaryColor);
      gradient.addColorStop(1, this.inkColor);
      ctx.globalCompositeOperation = "lighter";
      ctx.lineJoin = "round";
      const strength = clamp01(this.spectrumLevel * 2.6);

      for (let side = -1; side <= 1; side += 2) {
        const base = side < 0 ? cover.x - 9 : cover.x + cover.w + 9;
        if (mode === "silk") {
          for (let pass = 0; pass < 2; pass++) {
            const levels = pass === 0 ? this.shortPower : this.longPower;
            let lastX = base;
            let lastY = bottom;
            ctx.beginPath();
            for (let i = 0; i < SPECTRUM_BANDS; i++) {
              let power = 0;
              for (let j = Math.max(0, i - 4); j <= Math.min(SPECTRUM_BANDS - 1, i + 4); j++) {
                power += (5 - Math.abs(j - i)) * levels[j];
              }
              const level = Math.sqrt(power / 25);
              const swell = pass === 0 ? 1.44 * level + this.onsets[i] * 0.18 : 0.84 * level;
              const x = base + side * reach * clamp01(swell);
              const y = bottom - span * i / (SPECTRUM_BANDS - 1);
              if (i === 0) ctx.moveTo(x, y);
              else ctx.quadraticCurveTo(lastX, lastY, (lastX + x) / 2, (lastY + y) / 2);
              lastX = x;
              lastY = y;
            }
            ctx.lineTo(lastX, lastY);
            ctx.strokeStyle = gradient;
            ctx.globalAlpha = (pass === 0 ? 0.88 : 0.54) * strength;
            ctx.lineWidth = pass === 0 ? 2 : 1;
            ctx.stroke();
            ctx.lineTo(base, bottom - span);
            ctx.lineTo(base, bottom);
            ctx.closePath();
            ctx.fillStyle = gradient;
            ctx.globalAlpha = (pass === 0 ? 0.22 : 0.13) * strength;
            ctx.fill();
          }
          ctx.globalAlpha = 1;
          continue;
        }

        const group = mode === "bars" ? 2 : 4;
        const step = span * group / SPECTRUM_BANDS;
        for (let from = 0; from < SPECTRUM_BANDS; from += group) {
          let power = 0;
          let sustain = 0;
          let peak = 0;
          let onset = 0;
          for (let j = from; j < from + group; j++) {
            power += this.shortPower[j];
            sustain += this.longPower[j];
            peak = Math.max(peak, this.peaks[j]);
            onset = Math.max(onset, this.onsets[j]);
          }
          const level = Math.sqrt(power / group);
          const y = bottom - step * (from / group + 0.5);
          if (mode === "bars") {
            if (peak <= SILENCE) continue;
            const width = reach * clamp01(level + 0.35 * onset);
            const cap = reach * Math.min(1, Math.max(peak, width / reach));
            ctx.fillStyle = gradient;
            ctx.fillRect(base + Math.min(0, side * width), y - step * 0.33, width, step * 0.66);
            ctx.fillStyle = rgbaFromRgb(this.inkRgb, 0.45 + 0.55 * clamp01(onset * 2));
            ctx.fillRect(base + side * cap - 1, y - step * 0.33, 2, step * 0.66);
          } else if (level > SILENCE) {
            const rgb = from < 20 ? this.accentRgb : from < 46 ? this.secondaryRgb : this.inkRgb;
            const tip = base + side * reach * clamp01(1.42 * level + 0.85 * onset);
            const ridge = base + side * reach * 0.45 * Math.min(level, Math.sqrt(sustain / group));
            ctx.beginPath();
            ctx.moveTo(base, y + step * 0.52);
            ctx.lineTo(tip, y);
            ctx.lineTo(base, y - step * 0.52);
            ctx.lineTo(ridge, y);
            ctx.closePath();
            ctx.fillStyle = rgbaFromRgb(rgb, Math.min(0.88, level + 0.15 + onset));
            ctx.fill();
            ctx.strokeStyle = rgbaFromRgb(rgb, Math.min(1, 0.42 + level + onset));
            ctx.lineWidth = 1.2;
            ctx.stroke();
          }
        }
      }
      this.drawShockwaves(ctx, cover.x + cover.w / 2, cover.y + cover.h / 2, Math.min(w, h) * 0.48, false);
      this.drawBokehParticles(ctx, w, h, false, Math.max(this.bassLevel, this.midLevel, this.trebleLevel));
    }

    drawAurora(ctx, w, h, compact) {
      const center = h * (compact ? 0.52 : 0.46);
      const amp = h * (compact ? 0.44 : 0.38);
      const strength = clamp01(this.spectrumLevel * 2.6);
      ctx.globalCompositeOperation = "lighter";
      const body = ctx.createLinearGradient(0, center - amp, 0, center + amp);
      body.addColorStop(0, rgbaFromRgb(this.accentRgb, 0.45 * strength));
      body.addColorStop(0.55, rgbaFromRgb(this.secondaryRgb, 0.2 * strength));
      body.addColorStop(1, rgbaFromRgb(this.secondaryRgb, 0));

      ctx.beginPath();
      for (let i = 0; i < SPECTRUM_BANDS; i++) {
        const x = w * i / (SPECTRUM_BANDS - 1);
        const y = center - amp * (this.envelope[i] + this.onsets[i] * 0.4);
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.strokeStyle = rgbaFromRgb(this.accentRgb, 0.88 * strength);
      ctx.lineWidth = compact ? 1.5 : 2.5;
      ctx.stroke();
      ctx.lineTo(w, center);
      ctx.lineTo(0, center);
      ctx.closePath();
      ctx.fillStyle = body;
      ctx.fill();

      ctx.beginPath();
      for (let i = 0; i < SPECTRUM_BANDS; i++) {
        const x = w * i / (SPECTRUM_BANDS - 1);
        const y = center + amp * Math.min(this.sustain[i], this.envelope[i] * 1.5);
        if (i === 0) ctx.moveTo(x, y);
        else ctx.lineTo(x, y);
      }
      ctx.strokeStyle = rgbaFromRgb(this.secondaryRgb, 0.66 * strength);
      ctx.lineWidth = compact ? 1 : 2;
      ctx.stroke();
      this.drawShockwaves(ctx, w * 0.5, center, Math.max(w, h) * 0.48, compact);
      this.drawBokehParticles(ctx, w, h, compact, Math.max(this.bassLevel, this.midLevel, this.trebleLevel));
    }

    drawNeonBars(ctx, w, h, compact) {
      const count = Math.max(4, Math.min(SPECTRUM_BANDS, Math.floor(w / (compact ? 4 : 6))));
      const step = w / count;
      const barW = step * 0.66;
      const baseline = h * (compact ? 0.91 : 0.72);
      const amp = baseline * 0.85;
      const gradient = ctx.createLinearGradient(0, baseline - amp, 0, baseline);
      gradient.addColorStop(0, this.inkColor);
      gradient.addColorStop(0.3, this.accentColor);
      gradient.addColorStop(1, this.secondaryColor);

      for (let i = 0; i < count; i++) {
        const start = Math.floor(i * SPECTRUM_BANDS / count);
        const end = Math.floor((i + 1) * SPECTRUM_BANDS / count);
        let power = 0;
        let peak = 0;
        let onset = 0;
        for (let j = start; j < end; j++) {
          power += this.shortPower[j];
          peak = Math.max(peak, this.peaks[j]);
          onset = Math.max(onset, this.onsets[j]);
        }
        if (peak <= SILENCE) continue;
        const height = Math.sqrt(power / (end - start)) * amp;
        const x = i * step + (step - barW) / 2;
        ctx.fillStyle = gradient;
        ctx.fillRect(x, baseline - height, barW, height);
        ctx.fillStyle = rgbaFromRgb(this.inkRgb, 0.48 + 0.52 * clamp01(onset * 2));
        ctx.fillRect(x, baseline - peak * amp - 2, barW, 2);
      }
      this.drawShockwaves(ctx, w * 0.5, baseline * 0.7, Math.min(w, h) * 0.48, compact);
      this.drawBokehParticles(ctx, w, h, compact, Math.max(this.bassLevel, this.midLevel, this.trebleLevel));
    }

    drawRadialCorona(ctx, w, h, compact, cover) {
      const cx = cover ? cover.x + cover.w / 2 : w / 2;
      const cy = cover ? cover.y + cover.h / 2 : h / 2;
      const outerRadius = Math.min(cx, cy, w - cx, h - cy) * 0.93;
      const baseRadius = cover ? cover.r + 7 : outerRadius * 0.4;
      const span = Math.max(0, outerRadius - baseRadius);
      ctx.globalCompositeOperation = "lighter";
      ctx.lineCap = "round";
      const rays = compact ? SPECTRUM_BANDS : 96;
      for (let i = 0; i < rays; i++) {
        const bin = Math.floor(i * SPECTRUM_BANDS / rays);
        const level = this.envelope[bin];
        if (level <= SILENCE || span <= 0) continue;
        const angle = (i / rays - 0.25) * 2 * Math.PI;
        const cos = Math.cos(angle);
        const sin = Math.sin(angle);
        const tip = baseRadius + span * Math.min(1, level + 0.65 * this.onsets[bin]);
        const rgb = bin < 20 ? this.accentRgb : bin < 46 ? this.secondaryRgb : this.inkRgb;
        ctx.strokeStyle = rgbaFromRgb(rgb, Math.min(0.96, 0.22 + level));
        ctx.lineWidth = (compact ? 1.2 : 2.2) + this.onsets[bin] * 2;
        ctx.beginPath();
        ctx.moveTo(cx + cos * baseRadius, cy + sin * baseRadius);
        ctx.lineTo(cx + cos * tip, cy + sin * tip);
        ctx.stroke();
      }
      this.drawShockwaves(ctx, cx, cy, outerRadius, compact);
      this.drawBokehParticles(ctx, w, h, compact, Math.max(this.bassLevel, this.midLevel, this.trebleLevel));
    }

    drawPrism(ctx, w, h, compact) {
      const cx = w / 2;
      const cy = h * 0.5;
      const facets = 16;
      const base = Math.min(w, h) * (compact ? 0.17 : 0.22);
      const span = base * 1.15;
      ctx.globalCompositeOperation = "lighter";
      for (let i = 0; i < facets; i++) {
        const from = i * 4;
        let shortPower = 0;
        let longPower = 0;
        let onset = 0;
        for (let j = from; j < from + 4; j++) {
          shortPower += this.shortPower[j];
          longPower += this.longPower[j];
          onset = Math.max(onset, this.onsets[j]);
        }
        const level = Math.sqrt(shortPower / 4);
        if (level <= SILENCE) continue;
        const angle = (i / facets - 0.25) * Math.PI * 2;
        const spread = Math.PI / facets;
        const root = base * (0.65 + Math.min(Math.sqrt(longPower / 4), level) * 0.35);
        const tip = root + span * clamp01(level + onset * 1.2);
        const rgb = from < 20 ? this.accentRgb : from < 46 ? this.secondaryRgb : this.inkRgb;
        ctx.beginPath();
        ctx.moveTo(cx + Math.cos(angle - spread) * root, cy + Math.sin(angle - spread) * root);
        ctx.lineTo(cx + Math.cos(angle) * tip, cy + Math.sin(angle) * tip);
        ctx.lineTo(cx + Math.cos(angle + spread) * root, cy + Math.sin(angle + spread) * root);
        ctx.closePath();
        ctx.fillStyle = rgbaFromRgb(rgb, Math.min(0.9, 0.14 + level * 0.5 + onset));
        ctx.fill();
        ctx.strokeStyle = rgbaFromRgb(rgb, Math.min(1, 0.38 + onset + level * 0.4));
        ctx.lineWidth = compact ? 1 : 1.8;
        ctx.stroke();
      }
      this.drawShockwaves(ctx, cx, cy, Math.min(w, h) * 0.46, compact);
      this.drawBokehParticles(ctx, w, h, compact, Math.max(this.bassLevel, this.midLevel, this.trebleLevel));
    }
  }

  RYTM.visualizer = new SpectrumVisualizer();
})();
