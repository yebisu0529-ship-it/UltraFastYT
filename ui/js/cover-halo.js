(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const TAU = Math.PI * 2;
  const POOL = 96;
  const MOTE = 0;
  const LIGHT = 1;

  // Stacked discs stand in for a blur on a bright light, widest and faintest first.
  const GLOW_SCALE = [4.4, 3.7, 3.0, 2.4, 1.9, 1.5, 1.1];
  const GLOW_WEIGHT = [0.015, 0.025, 0.04, 0.06, 0.09, 0.14, 0.2];

  // Tuning table for the particle halo around the Stage cover.
  // Every number that changes how the halo looks or feels lives here.
  // Distances are CSS px, times are seconds, levels and chances are 0..1.
  // A [a, b] pair is a range: each particle picks its own value inside it.
  // Try a value live from the console, for example: RYTM.coverHalo.TUNING.reachPx[1] = 110
  const TUNING = {
    // How many
    maxMotes: 64,                // fine glints alive at once

    // How often
    moteRateQuiet: 3,            // motes per second while any sound plays
    moteRateLoud: 18,            // extra motes per second at full energy
    beatBurst: 4,                // extra motes on every detected beat
    lightChance: 0.5,            // chance that a beat also releases one bright light
    lightCooldownSec: 0.6,       // minimum gap between two bright lights

    // How far: bass pushes the reach out
    reachPx: [16, 80],           // travel beyond the cover edge for [soft bass, hard bass]
    beatReach: 1.1,              // glints thrown out by a beat fly this much farther
    lightReach: 1.15,            // bright lights fly this much farther
    bassRange: [0.14, 0.8],      // raw bass level that counts as soft and as hard
    energyRange: [0.016, 0.55],  // raw overall level that counts as quiet and as loud
    energyMix: [0.45, 0.4, 0.15], // how peak, mid and treble make up the overall level
    startGapPx: [3, 11],         // where a particle appears, outside the cover edge
    edgeMarginPx: 8,             // stay this far from the panel edge

    // How long
    moteLifeSec: [1.3, 2.6],
    lightLifeSec: [2.4, 3.8],
    idleFadeRate: 3,             // particles fade this many times faster once the sound stops
    idleAfterMs: 600,            // no spectrum for this long means the sound stopped

    // How it moves
    swayPx: [2, 8],              // sideways flutter size
    swayCycles: [0.6, 1.6],      // flutter cycles over one life
    risePx: 14,                  // upward drift over one life, strongest above the cover

    // How it looks
    fadeInAt: 0.14,              // share of a life spent fading in
    fadeOutFrom: 0.38,           // share of a life after which it starts to fade out
    moteSizePx: [0.7, 1.7],      // radius
    lightSizePx: [2.2, 3.6],     // radius of the bright core, the soft glow reaches about 4x
    moteAlpha: [0.4, 0.9],
    lightAlpha: 0.9,
    twinkle: 0.4,                // 0 = steady, 1 = full blink
    beatFlash: 0.7,              // extra brightness at a beat, 0 = none
    beatDecaySec: 0.22,          // how fast the beat flash fades
    clump: 0.6,                  // 0 = even all around the cover, 1 = drifting clusters
    colorShare: {                // share of [accent, secondary, ink] colors
      mote: [0.45, 0.25, 0.3],
      light: [0.55, 0.45, 0]
    },

    // Per Waveform FX setting. "off" and the OS Reduce Motion setting draw nothing.
    fx: {
      dynamic: { density: 1, reach: 1, alpha: 1, lights: 3 },
      subtle: { density: 0.45, reach: 0.7, alpha: 0.75, lights: 1 }
    },

    cornerPx: 6                  // corner radius of the cover outline, about --radius-art (2 to 6 by theme)
  };

  function clamp01(v) {
    return v < 0 ? 0 : v > 1 ? 1 : v;
  }

  function lerp(a, b, t) {
    return a + (b - a) * t;
  }

  function smooth01(v) {
    const t = clamp01(v);
    return t * t * (3 - 2 * t);
  }

  function smoothstep(lo, hi, v) {
    return smooth01((v - lo) / (hi - lo || 1));
  }

  function between(rand, range) {
    return range[0] + (range[1] - range[0]) * rand();
  }

  function pickColor(share, r) {
    let x = r * (share[0] + share[1] + share[2]);
    for (let c = 0; c < 2; c++) {
      x -= share[c];
      if (x < 0) return c;
    }
    return 2;
  }

  function mulberry32(seed) {
    let s = seed >>> 0;
    return () => {
      s = (s + 0x6d2b79f5) >>> 0;
      let t = s;
      t = Math.imul(t ^ (t >>> 15), t | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  function cornerPoint(out, cx, cy, r, from, s) {
    const ang = r > 0 ? from + s / r : from;
    out.nx = Math.cos(ang);
    out.ny = Math.sin(ang);
    out.x = cx + r * out.nx;
    out.y = cy + r * out.ny;
    return out;
  }

  // Point at fraction u of the perimeter, clockwise from the left end of the top edge,
  // with its outward unit normal. A circle is the rounded rectangle whose radius is half its width.
  function outlinePoint(shape, u, out) {
    const { x, y, w, h } = shape;
    const r = Math.max(0, Math.min(shape.r || 0, w / 2, h / 2));
    const a = w - 2 * r;
    const b = h - 2 * r;
    const q = (Math.PI / 2) * r;
    let s = Math.min(Math.max(u - Math.floor(u), 0), 1 - 1e-9) * (2 * a + 2 * b + 4 * q);
    if (s < a) { out.x = x + r + s; out.y = y; out.nx = 0; out.ny = -1; return out; }
    s -= a;
    if (s < q) return cornerPoint(out, x + w - r, y + r, r, -Math.PI / 2, s);
    s -= q;
    if (s < b) { out.x = x + w; out.y = y + r + s; out.nx = 1; out.ny = 0; return out; }
    s -= b;
    if (s < q) return cornerPoint(out, x + w - r, y + h - r, r, 0, s);
    s -= q;
    if (s < a) { out.x = x + w - r - s; out.y = y + h; out.nx = 0; out.ny = 1; return out; }
    s -= a;
    if (s < q) return cornerPoint(out, x + r, y + h - r, r, Math.PI / 2, s);
    s -= q;
    if (s < b) { out.x = x; out.y = y + h - r - s; out.nx = -1; out.ny = 0; return out; }
    s -= b;
    return cornerPoint(out, x + r, y + r, r, Math.PI, s);
  }

  // Fixed pool of particles. update() moves them and fixes where each one is drawn,
  // draw() only paints. Nothing is allocated per frame and no DOM is touched.
  class CoverHalo {
    constructor(options = {}) {
      this.tuning = options.tuning || TUNING;
      this.rand = options.rand || mulberry32(0x5eed1e55);
      this.on = new Uint8Array(POOL);
      this.kind = new Uint8Array(POOL);
      this.color = new Uint8Array(POOL);
      this.u = new Float32Array(POOL);
      this.age = new Float32Array(POOL);
      this.life = new Float32Array(POOL);
      this.gap = new Float32Array(POOL);
      this.reach = new Float32Array(POOL);
      this.size = new Float32Array(POOL);
      this.alpha = new Float32Array(POOL);
      this.sway = new Float32Array(POOL);
      this.swayCycles = new Float32Array(POOL);
      this.swayPhase = new Float32Array(POOL);
      this.twinkleHz = new Float32Array(POOL);
      this.twinklePhase = new Float32Array(POOL);
      this.x = new Float32Array(POOL);
      this.y = new Float32Array(POOL);
      this.r = new Float32Array(POOL);
      this.a = new Float32Array(POOL);
      this.count = [0, 0];
      this.cursor = 0;
      this.clock = 0;
      this.pulse = 0;
      this.debt = 0;
      this.lightCooldown = 0;
      this.bassLevel = 0;
      this.reachCap = Infinity;
      this.point = { x: 0, y: 0, nx: 0, ny: 0 };
    }

    get alive() {
      return this.count[MOTE] + this.count[LIGHT];
    }

    stats() {
      return { motes: this.count[MOTE], lights: this.count[LIGHT] };
    }

    clear() {
      if (this.alive > 0) {
        this.on.fill(0);
        this.count[MOTE] = 0;
        this.count[LIGHT] = 0;
      }
      this.pulse = 0;
      this.debt = 0;
      this.lightCooldown = 0;
    }

    freeSlot() {
      for (let n = 0; n < POOL; n++) {
        const i = (this.cursor + n) % POOL;
        if (!this.on[i]) {
          this.cursor = (i + 1) % POOL;
          return i;
        }
      }
      return -1;
    }

    // Density wanders slowly around the outline so the halo never reads as an even ring.
    pickPerimeter() {
      const clump = this.tuning.clump;
      for (let n = 0; n < 3; n++) {
        const u = this.rand();
        const hot = 0.5 + 0.5 * Math.sin(TAU * (2 * u + 0.05 * this.clock));
        if (this.rand() < 1 - clump + clump * hot) return u;
      }
      return this.rand();
    }

    launch(kind, fx, reachScale) {
      const T = this.tuning;
      if (kind === MOTE ? this.count[MOTE] >= T.maxMotes : this.count[LIGHT] >= fx.lights) return false;
      const i = this.freeSlot();
      if (i < 0) return false;
      const rnd = this.rand;
      const light = kind === LIGHT;
      const reach = lerp(T.reachPx[0], T.reachPx[1], this.bassLevel) * fx.reach * reachScale * (0.55 + 0.45 * rnd());
      this.on[i] = 1;
      this.kind[i] = kind;
      this.count[kind] += 1;
      this.color[i] = pickColor(light ? T.colorShare.light : T.colorShare.mote, rnd());
      this.u[i] = this.pickPerimeter();
      this.age[i] = 0;
      this.life[i] = between(rnd, light ? T.lightLifeSec : T.moteLifeSec);
      this.gap[i] = between(rnd, T.startGapPx);
      this.reach[i] = Math.min(reach, Math.max(6, this.reachCap - this.gap[i]));
      this.size[i] = between(rnd, light ? T.lightSizePx : T.moteSizePx);
      this.alpha[i] = light ? T.lightAlpha : between(rnd, T.moteAlpha);
      this.sway[i] = between(rnd, T.swayPx) * (rnd() < 0.5 ? -1 : 1);
      this.swayCycles[i] = between(rnd, T.swayCycles);
      this.swayPhase[i] = rnd();
      this.twinkleHz[i] = 1 + rnd() * 2.5;
      this.twinklePhase[i] = rnd();
      return true;
    }

    // dt: seconds since the last call.
    // feel: { live, fx, bass, mid, treble, peak, onBeat } from the existing spectrum, levels 0..1.
    // shape: { x, y, w, h, r, room } the cover outline in canvas px, room = free width beside it.
    update(dt, feel, shape) {
      const T = this.tuning;
      const fx = T.fx[feel.fx] || T.fx.dynamic;
      const step = Math.min(0.1, Math.max(0, dt));
      this.clock += step;
      this.bassLevel = smoothstep(T.bassRange[0], T.bassRange[1], feel.bass);
      this.reachCap = Number.isFinite(shape.room) ? Math.max(12, shape.room - T.edgeMarginPx) : Infinity;
      this.pulse *= Math.exp(-step / T.beatDecaySec);
      this.lightCooldown -= step;

      const ageRate = feel.live ? 1 : T.idleFadeRate;
      for (let i = 0; i < POOL; i++) {
        if (!this.on[i]) continue;
        this.age[i] += (step * ageRate) / this.life[i];
        if (this.age[i] >= 1) {
          this.on[i] = 0;
          this.count[this.kind[i]] -= 1;
        }
      }

      if (feel.live) {
        const mix = T.energyMix;
        const energy = smoothstep(T.energyRange[0], T.energyRange[1],
          feel.peak * mix[0] + feel.mid * mix[1] + feel.treble * mix[2]);
        if (feel.onBeat) {
          this.pulse = 1;
          const burst = Math.round(T.beatBurst * fx.density);
          for (let n = 0; n < burst; n++) this.launch(MOTE, fx, T.beatReach);
          if (this.lightCooldown <= 0 && this.rand() < T.lightChance && this.launch(LIGHT, fx, T.lightReach)) {
            this.lightCooldown = T.lightCooldownSec;
          }
        }
        const rate = energy > 0 ? (T.moteRateQuiet + T.moteRateLoud * energy) * fx.density : 0;
        this.debt = Math.min(3, this.debt + rate * step);
        while (this.debt >= 1) {
          this.debt -= 1;
          this.launch(MOTE, fx, 1);
        }
      }

      const pt = this.point;
      const flash = 1 + T.beatFlash * this.pulse;
      for (let i = 0; i < POOL; i++) {
        if (!this.on[i]) continue;
        const t = this.age[i];
        outlinePoint(shape, this.u[i], pt);
        const dist = this.gap[i] + this.reach[i] * (1 - (1 - t) * (1 - t));
        const sway = this.sway[i] * Math.sin(TAU * (this.swayCycles[i] * t + this.swayPhase[i])) * (0.2 + 0.8 * t);
        this.x[i] = pt.x + pt.nx * dist - pt.ny * sway;
        this.y[i] = pt.y + pt.ny * dist + pt.nx * sway - T.risePx * 0.5 * (1 - pt.ny) * t * t;
        const envelope = smooth01(t / T.fadeInAt) * (1 - smooth01((t - T.fadeOutFrom) / (1 - T.fadeOutFrom)));
        const blink = 1 - T.twinkle * (0.5 + 0.5 * Math.sin(TAU * (this.twinkleHz[i] * t * this.life[i] + this.twinklePhase[i])));
        this.a[i] = clamp01(this.alpha[i] * envelope * blink * fx.alpha * flash);
        this.r[i] = this.size[i] * (1 + 0.2 * this.pulse);
      }
    }

    // colors: [accent, secondary, ink] as CSS color strings.
    draw(ctx, colors) {
      if (this.alive === 0) return;
      ctx.save();
      try {
        ctx.globalCompositeOperation = "lighter";
        for (let c = 0; c < 3; c++) {
          let styleSet = false;
          for (let i = 0; i < POOL; i++) {
            if (!this.on[i] || this.color[i] !== c || this.a[i] < 0.012) continue;
            if (!styleSet) {
              ctx.fillStyle = colors[c];
              styleSet = true;
            }
            if (this.kind[i] === MOTE) {
              ctx.globalAlpha = this.a[i];
              ctx.beginPath();
              ctx.arc(this.x[i], this.y[i], this.r[i], 0, TAU);
              ctx.fill();
              continue;
            }
            for (let g = 0; g < GLOW_SCALE.length; g++) {
              ctx.globalAlpha = this.a[i] * GLOW_WEIGHT[g];
              ctx.beginPath();
              ctx.arc(this.x[i], this.y[i], this.r[i] * GLOW_SCALE[g], 0, TAU);
              ctx.fill();
            }
          }
        }
        if (this.count[LIGHT] > 0) {
          let coreStyleSet = false;
          for (let i = 0; i < POOL; i++) {
            if (!this.on[i] || this.kind[i] !== LIGHT || this.a[i] < 0.012) continue;
            if (!coreStyleSet) {
              ctx.fillStyle = colors[2];
              coreStyleSet = true;
            }
            ctx.globalAlpha = this.a[i];
            ctx.beginPath();
            ctx.arc(this.x[i], this.y[i], this.r[i] * 0.55, 0, TAU);
            ctx.fill();
          }
        }
      } finally {
        ctx.restore();
      }
    }
  }

  RYTM.coverHalo = { TUNING, CoverHalo, outlinePoint };
})();
