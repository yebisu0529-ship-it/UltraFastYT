(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const MODES = ["silk", "bars", "vinyl", "prism", "off"];
  const MAX_PARTICLES = 72;
  const MAX_SHOCKWAVES = 8;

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

  function drawRoundedRect(ctx, x, y, w, h, radii) {
    if (typeof ctx.roundRect === "function") {
      ctx.roundRect(x, y, w, h, radii);
      return;
    }
    const rArr = Array.isArray(radii) ? radii : [radii || 0, radii || 0, radii || 0, radii || 0];
    const maxR = Math.max(0, Math.min(w, h) / 2);
    const tl = Math.min(maxR, Math.max(0, Number(rArr[0]) || 0));
    const tr = Math.min(maxR, Math.max(0, Number(rArr[1] ?? tl) || 0));
    const br = Math.min(maxR, Math.max(0, Number(rArr[2] ?? tl) || 0));
    const bl = Math.min(maxR, Math.max(0, Number(rArr[3] ?? tr) || 0));
    ctx.moveTo(x + tl, y);
    ctx.lineTo(x + w - tr, y);
    ctx.quadraticCurveTo(x + w, y, x + w, y + tr);
    ctx.lineTo(x + w, y + h - br);
    ctx.quadraticCurveTo(x + w, y + h, x + w - br, y + h);
    ctx.lineTo(x + bl, y + h);
    ctx.quadraticCurveTo(x, y + h, x, y + h - bl);
    ctx.lineTo(x, y + tl);
    ctx.quadraticCurveTo(x, y, x + tl, y);
    ctx.closePath();
  }

  function rgbaFromRgb(rgb, alpha) {
    const a = Math.max(0, Math.min(1, Number(alpha) || 0));
    return `rgba(${rgb[0]},${rgb[1]},${rgb[2]},${a.toFixed(3)})`;
  }

  class SpectrumVisualizer {
    constructor() {
      this.mode = "silk";
      this.canvases = new Map();
      this.target = new Float32Array(64);
      this.smooth = new Float32Array(64);
      this.peaks = new Float32Array(64);
      this.peakLevel = 0;
      this.bassLevel = 0;
      this.midLevel = 0;
      this.trebleLevel = 0;
      this.prevBass = 0;
      this.lastBeatAt = 0;
      this.phase = 0;
      this.running = false;
      this.raf = null;
      this.rafId = null;
      this.lastSpectrumAt = 0;
      this.accentColor = "#e8b66c";
      this.secondaryColor = "#5fe6b4";
      this.inkColor = "#f3f5f9";
      this.grooveColor = "rgba(255,255,255,0.16)";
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
      this.haloIgnoreThrough = 0;
      this.haloPulsing = false;
      this.haloLastBurst = -Infinity;
      this.haloFeel = { live: false, fx: "dynamic", bass: 0, mid: 0, treble: 0, peak: 0, onBeat: false };
      this.haloColors = [this.accentColor, this.secondaryColor, this.inkColor];
      this.reducedMotionQuery = null;
      if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
        try {
          this.reducedMotionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
        } catch (_) {}
      }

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
      probe.style.color = "var(--border-strong)";
      this.grooveColor = getComputedStyle(probe).color || "rgba(255,255,255,0.16)";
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
        this.target[i] = clamp01(payload.bands[i]);
      }
      this.peakLevel = clamp01(payload.peak);
      this.lastSpectrumAt = typeof performance !== "undefined" ? performance.now() : Date.now();
      if (this.hasVisibleCanvas()) {
        this.ensureRunning();
      }
    }

    ensureRunning() {
      if (this.running || (typeof document !== "undefined" && document.hidden) || !this.hasActiveVisualMode()) return;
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
        const p = this.particles[(i + Math.floor(this.phase * 17)) % this.particles.length];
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
      if (now - this.lastSpectrumAt > 400) {
        for (let i = 0; i < 64; i++) {
          const decayed = this.target[i] * 0.86;
          this.target[i] = decayed < 0.002 ? 0 : decayed;
        }
        const decayedPeak = this.peakLevel * 0.86;
        this.peakLevel = decayedPeak < 0.002 ? 0 : decayedPeak;
      }

      for (let i = 0; i < 64; i++) {
        const t = this.target[i];
        const cur = this.smooth[i];
        const coeff = t > cur ? 0.38 : 0.14;
        const next = cur + (t - cur) * coeff;
        this.smooth[i] = next;
        this.peaks[i] = Math.max(next, this.peaks[i] - 0.007);
      }

      let bassSum = 0;
      for (let i = 0; i < 8; i++) bassSum += this.smooth[i];
      let midSum = 0;
      for (let i = 8; i < 28; i++) midSum += this.smooth[i];
      let trebleSum = 0;
      for (let i = 28; i < 64; i++) trebleSum += this.smooth[i];

      const bass = bassSum / 8;
      const mid = midSum / 20;
      const treble = trebleSum / 36;
      const beatDelta = bass - this.prevBass;
      this.prevBass = bass;
      this.bassLevel = bass;
      this.midLevel = mid;
      this.trebleLevel = treble;
      this.phase += 0.024 + bass * 0.048 + mid * 0.022;

      if (beatDelta > 0.068 && bass > 0.22 && now - this.lastBeatAt > 125) {
        this.lastBeatAt = now;
        this.spawnShockwave(0.45 + bass * 0.55);
        this.spawnParticleBurst(6, bass);
      }

      for (let i = 0; i < this.shockwaves.length; i++) {
        const sw = this.shockwaves[i];
        if (!sw.active) continue;
        sw.progress += 0.024 + bass * 0.015;
        if (sw.progress >= 1) sw.active = false;
      }

      const driftBoost = 1 + bass * 2.2;
      for (let i = 0; i < this.particles.length; i++) {
        const p = this.particles[i];
        p.x += p.vx * driftBoost;
        p.y += p.vy * driftBoost;
        p.life += 0.011;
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
      return entry.coverEl;
    }

    stageCoverShape(item) {
      if (item.shape) return item.shape;
      if (item.rect.height < 150) return null;
      const box = this.findCover(item.entry)?.getBoundingClientRect();
      if (!box || box.width < 8 || box.height < 8) return null;
      const shape = item.entry.coverShape ??= {};
      shape.x = box.left - item.rect.left;
      shape.y = box.top - item.rect.top;
      shape.w = box.width;
      shape.h = box.height;
      shape.r = item.activeMode === "vinyl" ? Math.min(box.width, box.height) / 2 : RYTM.coverHalo.TUNING.cornerPx;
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
      if (wave?.playing === false || fx === "off" || this.isReducedMotion()) {
        this.resetCoverHalo();
        return null;
      }
      const target = items.find(item => this.stageCoverShape(item));
      if (!target) {
        this.resetCoverHalo();
        return null;
      }

      if (!this.coverHalo) this.coverHalo = new api.CoverHalo();
      const halo = this.coverHalo;
      const dt = this.haloLastAt ? (now - this.haloLastAt) / 1000 : 0;
      this.haloLastAt = now;

      const feel = this.haloFeel;
      const fft = this.lastSpectrumAt > this.haloIgnoreThrough
        && now - this.lastSpectrumAt < api.TUNING.idleAfterMs;
      const mapped = wave?.playing && wave.map;
      const scale = fx === "subtle" ? 0.45 : 1;
      const energy = mapped ? clamp01((wave.energy || 0) / scale) : 0;
      const pulse = mapped && energy > 0.02 ? clamp01((wave.beat || 0) / scale) : 0;
      feel.fx = fx;
      feel.bass = Math.max(fft ? this.bassLevel : 0, pulse * Math.min(1, energy * 3));
      feel.mid = fft ? this.midLevel : 0;
      feel.treble = fft ? this.trebleLevel : 0;
      feel.peak = Math.max(fft ? this.peakLevel : 0, energy);
      feel.live = Math.max(feel.peak, feel.bass, feel.mid, feel.treble) > 0.012;
      const attack = Math.max(pulse, fft ? Math.min(this.peakLevel * 4, this.bassLevel * 15) : 0);
      const rising = !this.haloPulsing && attack >= 0.24;
      this.haloPulsing = rising || (this.haloPulsing && attack > 0.11);
      feel.onBeat = (rising || (fft && this.lastBeatAt !== this.haloBeatSeen))
        && now - this.haloLastBurst >= 180;
      if (feel.onBeat) this.haloLastBurst = now;
      this.haloBeatSeen = this.lastBeatAt;
      this.haloColors[0] = this.accentColor;
      this.haloColors[1] = this.secondaryColor;
      this.haloColors[2] = this.inkColor;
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

      const visibleEntries = [];
      this.canvases.forEach((entry) => {
        const { canvas, modeOverride } = entry;
        const activeMode = modeOverride || this.mode;
        if (activeMode === "off") return;
        const rect = canvas.getBoundingClientRect();
        if (rect.width > 0 && rect.height > 0) {
          visibleEntries.push({ canvas, activeMode, rect, entry });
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
      this.updateAudioState(now);

      let haloTarget = null;
      try {
        haloTarget = this.stepCoverHalo(now, visibleEntries);
      } catch (_) {
        this.haloFailed = true;
        this.coverHalo = null;
      }

      let frameHadError = false;
      for (const item of visibleEntries) {
        const { canvas, activeMode, rect } = item;
        if (rect.width < 8 || rect.height < 8) continue;

        const dpr = Math.min(window.devicePixelRatio || 1, 2);
        const w = Math.round(rect.width * dpr);
        const h = Math.round(rect.height * dpr);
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

          if (activeMode === "silk") this.drawAurora(ctx, rect.width, rect.height, compact);
          else if (activeMode === "bars") this.drawNeonBars(ctx, rect.width, rect.height, compact);
          else if (activeMode === "vinyl") this.drawRadialCorona(ctx, rect.width, rect.height, compact, this.stageCoverShape(item));
          else if (activeMode === "prism") this.drawPrism(ctx, rect.width, rect.height, compact);

          if (item === haloTarget) {
            try {
              this.coverHalo.draw(ctx, this.haloColors);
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

      if (this.running) {
        this.raf = requestAnimationFrame(this.tick);
        this.rafId = this.raf;
      }
    }

    drawAmbientGlowOrb(ctx, cx, cy, r, rgb, alpha) {
      if (r <= 1 || alpha <= 0.004) return;
      const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, r);
      g.addColorStop(0, rgbaFromRgb(rgb, alpha));
      g.addColorStop(0.55, rgbaFromRgb(rgb, alpha * 0.36));
      g.addColorStop(1, rgbaFromRgb(rgb, 0));
      ctx.fillStyle = g;
      ctx.beginPath();
      ctx.arc(cx, cy, r, 0, Math.PI * 2);
      ctx.fill();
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
      if (compact) return;
      ctx.save();
      ctx.globalCompositeOperation = "lighter";
      for (let i = 0; i < this.particles.length; i++) {
        const p = this.particles[i];
        const fade = Math.sin(Math.min(1, p.life / p.maxLife) * Math.PI);
        const alpha = fade * (0.18 + intensity * 0.55);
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

    drawAurora(ctx, w, h, compact) {
      const bass = this.bassLevel;
      const mid = this.midLevel;
      const baseDim = Math.max(w, h);
      const midY = compact ? h * 0.52 : h * 0.45;

      ctx.save();
      ctx.globalCompositeOperation = "lighter";

      if (!compact) {
        const orb1X = w * (0.34 + Math.sin(this.phase * 0.35) * 0.14);
        const orb1Y = h * (0.38 + Math.cos(this.phase * 0.28) * 0.1);
        const orb2X = w * (0.68 + Math.cos(this.phase * 0.31) * 0.14);
        const orb2Y = h * (0.56 + Math.sin(this.phase * 0.26) * 0.1);
        const orb3X = w * 0.5;
        const orb3Y = h * 0.44;
        this.drawAmbientGlowOrb(ctx, orb1X, orb1Y, baseDim * (0.36 + bass * 0.22), this.accentRgb, 0.28 + bass * 0.3);
        this.drawAmbientGlowOrb(ctx, orb2X, orb2Y, baseDim * (0.34 + mid * 0.2), this.secondaryRgb, 0.24 + mid * 0.26);
        this.drawAmbientGlowOrb(ctx, orb3X, orb3Y, baseDim * (0.28 + this.peakLevel * 0.18), this.accentRgb, 0.14 + this.peakLevel * 0.22);
      }

      const layers = [
        { rgb: this.accentRgb, yBias: 0, amp: compact ? 0.38 : 0.28, speed: 1.0, offset: 0, width: compact ? 2.4 : 4.2, alpha: 0.72 },
        { rgb: this.secondaryRgb, yBias: compact ? 2 : 16, amp: compact ? 0.32 : 0.24, speed: 1.32, offset: 1.7, width: compact ? 1.8 : 3.2, alpha: 0.6 },
        { rgb: this.accentRgb, yBias: compact ? -2 : -18, amp: compact ? 0.24 : 0.2, speed: 0.78, offset: 3.2, width: compact ? 1.4 : 2.4, alpha: 0.44 },
        { rgb: this.inkRgb, yBias: 0, amp: compact ? 0.18 : 0.16, speed: 1.65, offset: 4.4, width: compact ? 1.0 : 1.6, alpha: 0.28 + this.trebleLevel * 0.25 }
      ];

      const pts = 56;
      layers.forEach((layer, li) => {
        const yCoords = new Array(pts + 1);
        for (let i = 0; i <= pts; i++) {
          const norm = i / pts;
          const bIdx = Math.min(63, Math.floor(norm * 48));
          const energy = this.smooth[bIdx] || 0.03;
          const env = 0.28 + 0.72 * Math.sin(norm * Math.PI);
          const wave = Math.sin(norm * 7.5 + this.phase * layer.speed + layer.offset) * (0.12 + energy * 1.15);
          const harm = Math.cos(norm * 15 - this.phase * 1.35 + li * 1.2) * (0.04 + energy * 0.45);
          yCoords[i] = midY + layer.yBias + (wave + harm) * h * layer.amp * env;
        }

        ctx.beginPath();
        ctx.moveTo(0, yCoords[0]);
        for (let i = 1; i < pts; i++) {
          const xc = ((i + 0.5) / pts) * w;
          const yc = (yCoords[i] + yCoords[i + 1]) * 0.5;
          ctx.quadraticCurveTo((i / pts) * w, yCoords[i], xc, yc);
        }
        ctx.lineTo(w, yCoords[pts]);

        // Soft outer bloom + sharp core trace
        ctx.strokeStyle = rgbaFromRgb(layer.rgb, layer.alpha * 0.34);
        ctx.lineWidth = layer.width * 3.1;
        ctx.lineCap = "round";
        ctx.stroke();

        ctx.strokeStyle = rgbaFromRgb(layer.rgb, layer.alpha);
        ctx.lineWidth = layer.width;
        ctx.stroke();

        if (!compact && li < 2) {
          ctx.lineTo(w, h);
          ctx.lineTo(0, h);
          ctx.closePath();
          const grad = ctx.createLinearGradient(0, midY - h * 0.25, 0, h);
          grad.addColorStop(0, rgbaFromRgb(layer.rgb, 0.14 + bass * 0.14));
          grad.addColorStop(1, rgbaFromRgb(layer.rgb, 0));
          ctx.fillStyle = grad;
          ctx.fill();
        }
      });

      this.drawShockwaves(ctx, w * 0.5, midY, baseDim * 0.48, compact);
      ctx.restore();
      this.drawBokehParticles(ctx, w, h, compact, 0.3 + bass * 0.7);
    }

    drawNeonBars(ctx, w, h, compact) {
      const bass = this.bassLevel;
      const count = compact ? (w < 240 ? 28 : 44) : 48;
      const gap = compact ? 2.5 : Math.max(3, Math.round(w * 0.008));
      const padX = compact ? 0 : 12;
      const usableW = Math.max(40, w - padX * 2);
      const barW = Math.max(3, (usableW - gap * (count - 1)) / count);
      const horizonY = compact ? h - 4 : h * 0.67;
      const maxBarH = compact ? h - 10 : h * 0.56;

      if (!compact) {
        ctx.save();
        ctx.globalCompositeOperation = "lighter";
        this.drawAmbientGlowOrb(ctx, w * 0.5, h * 0.42, Math.max(w, h) * (0.34 + bass * 0.22), this.accentRgb, 0.22 + bass * 0.26);
        this.drawShockwaves(ctx, w * 0.5, h * 0.42, Math.min(w, h) * 0.48, false);
        ctx.restore();
      }

      const barGrad = ctx.createLinearGradient(0, horizonY - maxBarH, 0, horizonY);
      barGrad.addColorStop(0, "rgba(255,255,255,0.96)");
      barGrad.addColorStop(0.28, this.accentColor);
      barGrad.addColorStop(1, this.secondaryColor);

      ctx.save();
      if (!compact) {
        ctx.shadowColor = this.accentColor; // unslop-anything-ignore glow-shadow
        ctx.shadowBlur = 12 + bass * 10;
      }

      for (let i = 0; i < count; i++) {
        const distNorm = compact ? i / Math.max(1, count - 1) : Math.abs((i / Math.max(1, count - 1)) * 2 - 1);
        const idx = Math.min(63, Math.floor(distNorm * 54));
        const val = this.smooth[idx];
        const peak = this.peaks[idx];
        const barH = Math.max(compact ? 3 : 6, val * maxBarH);
        const x = padX + i * (barW + gap);
        const y = horizonY - barH;

        ctx.fillStyle = barGrad;
        ctx.globalAlpha = 0.86;
        ctx.beginPath();
        drawRoundedRect(ctx, x, y, barW, barH, [4, 4, 2, 2]);
        ctx.fill();

        const capY = Math.max(4, horizonY - peak * maxBarH - 4);
        ctx.fillStyle = rgbaFromRgb(this.inkRgb, 0.82);
        ctx.fillRect(x, capY, barW, compact ? 2 : 2.5);
      }
      ctx.restore();

      if (!compact) {
        ctx.save();
        const reflHMax = h - horizonY - 8;
        const reflGrad = ctx.createLinearGradient(0, horizonY, 0, h);
        reflGrad.addColorStop(0, rgbaFromRgb(this.secondaryRgb, 0.34));
        reflGrad.addColorStop(1, rgbaFromRgb(this.secondaryRgb, 0));
        ctx.fillStyle = reflGrad;
        for (let i = 0; i < count; i++) {
          const distNorm = Math.abs((i / Math.max(1, count - 1)) * 2 - 1);
          const idx = Math.min(63, Math.floor(distNorm * 54));
          const val = this.smooth[idx];
          const rH = Math.min(reflHMax, val * maxBarH * 0.42);
          const x = padX + i * (barW + gap);
          ctx.beginPath();
          drawRoundedRect(ctx, x, horizonY + 3, barW, Math.max(2, rH), [1, 1, 3, 3]);
          ctx.fill();
        }
        ctx.strokeStyle = rgbaFromRgb(this.inkRgb, 0.18 + bass * 0.24);
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(padX, horizonY + 1);
        ctx.lineTo(w - padX, horizonY + 1);
        ctx.stroke();
        ctx.restore();
        this.drawBokehParticles(ctx, w, h, false, 0.28 + bass * 0.72);
      }
    }

    drawRadialCorona(ctx, w, h, compact, cover) {
      const cx = cover ? cover.x + cover.w / 2 : w * 0.5;
      const cy = cover ? cover.y + cover.h / 2 : h * (compact ? 0.5 : 0.43);
      const bass = this.bassLevel;
      const maxR = cover ? Math.min(cx, cy, w - cx, h - cy) * 0.92 : Math.min(w, h) * (compact ? 0.46 : 0.47);
      const baseR = cover ? cover.r + 2 : compact ? maxR * 0.44 : Math.min(136, maxR * 0.46);

      ctx.save();
      ctx.globalCompositeOperation = "lighter";

      if (!compact) {
        this.drawAmbientGlowOrb(ctx, cx, cy, maxR * (0.95 + bass * 0.35), this.accentRgb, 0.3 + bass * 0.32);
        this.drawAmbientGlowOrb(ctx, cx, cy, maxR * (0.65 + this.midLevel * 0.25), this.secondaryRgb, 0.2 + this.midLevel * 0.25);
        this.drawShockwaves(ctx, cx, cy, maxR * 1.1, false);
      }

      // Subtle inner turntable rings
      ctx.strokeStyle = this.grooveColor;
      ctx.lineWidth = 1;
      for (let r = baseR * 0.55; !cover && r <= baseR; r += compact ? 5 : 9) {
        ctx.beginPath();
        ctx.arc(cx, cy, r, 0, Math.PI * 2);
        ctx.stroke();
      }

      if (!compact) {
        ctx.save();
        ctx.translate(cx, cy);
        ctx.rotate(this.phase * 0.16);
        ctx.setLineDash([16, 12]);
        ctx.strokeStyle = rgbaFromRgb(this.secondaryRgb, 0.35 + this.midLevel * 0.4);
        ctx.lineWidth = 1.6;
        ctx.beginPath();
        ctx.arc(0, 0, baseR + 12 + bass * 8, 0, Math.PI * 2);
        ctx.stroke();
        ctx.restore();
      }

      const rays = compact ? 64 : 96;
      const span = Math.max(12, maxR - baseR);
      ctx.lineCap = "round";
      for (let i = 0; i < rays; i++) {
        const symIdx = Math.floor(((i % (rays / 2)) / (rays / 2)) * 56);
        const val = this.smooth[Math.min(63, symIdx)];
        const angle = (i / rays) * Math.PI * 2 + this.phase * 0.18;
        const cos = Math.cos(angle);
        const sin = Math.sin(angle);
        const r1 = baseR + 4;
        const r2 = r1 + (0.08 + val * 0.92) * span;
        const rgb = i % 3 === 0 ? this.secondaryRgb : this.accentRgb;

        ctx.strokeStyle = rgbaFromRgb(rgb, 0.42 + val * 0.58);
        ctx.lineWidth = compact ? 2 : 3.2;
        ctx.beginPath();
        ctx.moveTo(cx + cos * r1, cy + sin * r1);
        ctx.lineTo(cx + cos * r2, cy + sin * r2);
        ctx.stroke();

        if (!compact && val > 0.25) {
          ctx.fillStyle = rgbaFromRgb(this.inkRgb, 0.55 + val * 0.45);
          ctx.beginPath();
          ctx.arc(cx + cos * (r2 + 5), cy + sin * (r2 + 5), 1.8, 0, Math.PI * 2);
          ctx.fill();
        }
      }

      if (compact) {
        ctx.globalAlpha = 0.88;
        ctx.beginPath();
        ctx.arc(cx, cy, baseR * 0.28 + this.peakLevel * 5, 0, Math.PI * 2);
        ctx.fillStyle = this.accentColor;
        ctx.fill();
      }

      ctx.restore();
      this.drawBokehParticles(ctx, w, h, compact, 0.35 + bass * 0.65);
    }

    drawPrism(ctx, w, h, compact) {
      const cx = w * 0.5;
      const cy = compact ? h * 0.5 : h * 0.43;
      const bass = this.bassLevel;
      const mid = this.midLevel;
      const maxDim = Math.max(w, h);

      ctx.save();
      ctx.globalCompositeOperation = "lighter";

      if (!compact) {
        this.drawAmbientGlowOrb(ctx, cx, cy, maxDim * (0.34 + bass * 0.2), this.secondaryRgb, 0.24 + bass * 0.26);
        const beams = 7;
        for (let b = 0; b < beams; b++) {
          const rot = this.phase * 0.22 + (b / beams) * Math.PI * 2;
          const bVal = this.smooth[(b * 7) % 48] || 0.1;
          const spread = 0.09 + bVal * 0.14;
          const len = maxDim * 0.72;
          const rgb = b % 2 === 0 ? this.accentRgb : this.secondaryRgb;
          const grad = ctx.createRadialGradient(cx, cy, 10, cx, cy, len);
          grad.addColorStop(0, rgbaFromRgb(rgb, 0.2 + bVal * 0.24));
          grad.addColorStop(1, rgbaFromRgb(rgb, 0));
          ctx.fillStyle = grad;
          ctx.beginPath();
          ctx.moveTo(cx, cy);
          ctx.lineTo(cx + Math.cos(rot - spread) * len, cy + Math.sin(rot - spread) * len);
          ctx.lineTo(cx + Math.cos(rot + spread) * len, cy + Math.sin(rot + spread) * len);
          ctx.closePath();
          ctx.fill();
        }

        // Rotating crystalline polygon frames reactive to bass
        const frameR = Math.min(w, h) * (0.28 + bass * 0.14);
        for (let sides of [6, 4]) {
          ctx.save();
          ctx.translate(cx, cy);
          ctx.rotate(this.phase * (sides === 6 ? 0.18 : -0.26));
          ctx.strokeStyle = rgbaFromRgb(sides === 6 ? this.accentRgb : this.secondaryRgb, 0.34 + mid * 0.45);
          ctx.lineWidth = sides === 6 ? 2 : 1.5;
          ctx.beginPath();
          for (let s = 0; s <= sides; s++) {
            const a = (s / sides) * Math.PI * 2;
            const px = Math.cos(a) * frameR;
            const py = Math.sin(a) * frameR;
            if (s === 0) ctx.moveTo(px, py);
            else ctx.lineTo(px, py);
          }
          ctx.stroke();
          ctx.restore();
        }
        this.drawShockwaves(ctx, cx, cy, maxDim * 0.46, false);
      }

      // Mirrored high-voltage oscilloscope ribbons
      const oscPts = 64;
      const oscAmp = compact ? h * 0.38 : h * 0.2;
      for (const [sign, rgb, alpha] of [
        [1, this.accentRgb, 0.85],
        [-1, this.secondaryRgb, 0.72]
      ]) {
        ctx.beginPath();
        for (let i = 0; i < oscPts; i++) {
          const norm = i / (oscPts - 1);
          const x = norm * w;
          const env = Math.sin(norm * Math.PI);
          const v = this.smooth[i] || 0.04;
          const jig = Math.sin(norm * 24 + this.phase * 2.4 * sign) * (0.14 + v * 0.86);
          const y = cy + sign * jig * oscAmp * env;
          if (i === 0) ctx.moveTo(x, y);
          else ctx.lineTo(x, y);
        }
        ctx.strokeStyle = rgbaFromRgb(rgb, alpha * 0.32);
        ctx.lineWidth = compact ? 4 : 6;
        ctx.stroke();

        ctx.strokeStyle = rgbaFromRgb(rgb, alpha);
        ctx.lineWidth = compact ? 1.5 : 2.2;
        ctx.stroke();
      }

      ctx.restore();
      this.drawBokehParticles(ctx, w, h, compact, 0.35 + bass * 0.65);
    }
  }

  RYTM.visualizer = new SpectrumVisualizer();
})();
