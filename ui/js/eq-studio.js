(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const BAND_HZ = [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
  const FREQ_LABELS = BAND_HZ.map(hz => hz < 1000 ? String(hz) : `${hz / 1000}k`);
  const PRESETS = {
    "Flat": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    "Harman Target": [3.5, 2.5, 1.0, -0.5, -0.5, 0.0, 1.0, 2.2, 2.5, 1.0],
    "Audiophile Warm": [2.2, 2.8, 1.6, 0.4, -0.4, 0.2, 1.2, 1.8, 1.4, 0.8],
    "Vocal Presence": [-1.0, -0.5, 0.2, 1.4, 2.8, 3.4, 2.6, 1.2, 0.4, 0.0],
    "Club Sub": [5.8, 4.6, 2.4, 0.4, -1.2, -0.6, 0.8, 1.8, 2.6, 2.0],
    "Studio Monitor": [0.6, 0.4, 0.0, -0.2, 0.0, 0.2, 0.6, 0.8, 0.5, 0.3]
  };
  const TRACK_MATCHES = [
    "eq_balance", "eq_match_vocal", "eq_match_sub", "eq_match_warm",
    "eq_match_air", "eq_match_soft", "eq_match_personal"
  ];

  const SOUND_PROFILES = {
    eq_vocal: "sound_eq_match_vocal",
    eq_sub: "sound_eq_match_sub",
    eq_warm: "sound_eq_match_warm",
    eq_air: "sound_eq_match_air",
    eq_soft: "sound_eq_match_soft",
    eq_speech: "sound_eq_speech",
    eq_night: "sound_eq_night"
  };

  const PRESET_LABEL_KEYS = {
    "Flat": "eq_preset_flat",
    "Harman Target": "eq_preset_harman",
    "Audiophile Warm": "eq_preset_warm",
    "Vocal Presence": "eq_preset_vocal",
    "Club Sub": "eq_preset_club",
    "Studio Monitor": "eq_preset_studio"
  };
  const CROSSFEED_MODES = [
    { id: "off", labelKey: "eq_crossfeed_off", fallback: "Off" },
    { id: "default", labelKey: "eq_crossfeed_default", fallback: "BS2B Default" },
    { id: "cmoy", labelKey: "eq_crossfeed_cmoy", fallback: "Chu Moy" },
    { id: "jmeier", labelKey: "eq_crossfeed_jmeier", fallback: "Jan Meier" }
  ];

  const SP_ROLES = [
    { key: "source", labelKey: "sp_stage_source", fallback: "Source", match: ["source", "stream", "input", "fetch", "provider", "ytm", "youtube"] },
    { key: "decoder", labelKey: "sp_stage_decoder", fallback: "Decoder", match: ["decoder", "decode", "symphonia", "codec", "demux", "opus", "aac"] },
    { key: "resampler", labelKey: "sp_stage_resampler", fallback: "Resampler", match: ["resampler", "resample", "sample rate", "samplerate", "src", "rate"] },
    { key: "dsp", labelKey: "sp_stage_dsp", fallback: "DSP", match: ["dsp", "eq", "equalizer", "processing", "limiter", "crossfeed", "chain", "loudness"] },
    { key: "output", labelKey: "sp_stage_output", fallback: "Output", match: ["output", "sink", "device", "cpal", "wasapi", "render", "exclusive"] }
  ];

  function tr(key, fallback, vars) {
    const val = RYTM.i18n?.t?.(key, vars);
    if (val && val !== key) return val;
    let out = fallback !== undefined ? fallback : key;
    if (vars) {
      for (const [k, v] of Object.entries(vars)) {
        out = out.replaceAll(`{${k}}`, String(v));
      }
    }
    return out;
  }

  function crossfeedLabel(id) {
    const mode = CROSSFEED_MODES.find((m) => m.id === id) || CROSSFEED_MODES[0];
    return tr(mode.labelKey, mode.fallback);
  }

  class BrowserEqualizer {
    constructor(ctx) {
      this.ctx = ctx;
      this.preamp = ctx.createGain();
      this.output = this.preamp;
      this.filters = [...BAND_HZ, 80].map((hz, index) => {
        const filter = ctx.createBiquadFilter();
        filter.type = index < BAND_HZ.length ? "peaking" : "lowshelf";
        filter.frequency.value = Math.min(hz, ctx.sampleRate * 0.49);
        filter.Q.value = 1.1;
        this.output.connect(filter);
        this.output = filter;
        return filter;
      });
      this.probe = ctx.createBiquadFilter();
      const grid = [0, ...this.filters.map(f => f.frequency.value)];
      for (let i = 0; 16 * 2 ** (i / 64) < ctx.sampleRate / 2; i++) grid.push(16 * 2 ** (i / 64));
      this.hz = new Float32Array(grid);
      this.mag = new Float32Array(grid.length);
      this.phase = new Float32Array(grid.length);
      this.combined = new Float32Array(grid.length);
    }

    headroom(gains) {
      if (!gains.some(db => db > 0)) return 1;
      this.combined.fill(1);
      for (let i = 0; i < gains.length; i++) {
        if (!gains[i]) continue;
        const f = this.filters[i];
        this.probe.type = f.type;
        this.probe.frequency.value = f.frequency.value;
        this.probe.Q.value = f.Q.value;
        this.probe.gain.value = gains[i];
        this.probe.getFrequencyResponse(this.hz, this.mag, this.phase);
        for (let j = 0; j < this.combined.length; j++) this.combined[j] *= this.mag[j];
      }
      let peak = 1;
      for (const v of this.combined) if (Number.isFinite(v)) peak = Math.max(peak, v);
      return 0.9999 / peak;
    }

    apply(eq) {
      const enabled = eq.enabled && !eq.pure_direct;
      const gains = enabled ? [...eq.bands_db, eq.bass_boost] : new Array(11).fill(0);
      const previous = this.gains;
      if (previous && this.auto === eq.auto_headroom && gains.every((db, i) => db === previous[i])) return;
      const level = eq.auto_headroom ? this.headroom(gains) : 1;
      const now = this.ctx.currentTime;
      if (!previous) this.preamp.gain.value = level;
      else if (level !== this.level) this.preamp.gain.setTargetAtTime(level, now, level < this.level ? 0.002 : 0.025);
      this.filters.forEach((f, i) => {
        if (!previous) f.gain.value = gains[i];
        else if (previous[i] !== gains[i]) f.gain.setTargetAtTime(gains[i], now, 0.008);
      });
      this.gains = gains;
      this.level = level;
      this.auto = eq.auto_headroom;
    }
  }

  class EqStudio {
    constructor() {
      this.container = null;
      this.onChange = null;
      this.debounceTimer = null;
      this.isDraggingBand = false;
      this._dragRafId = null;
      this._presetChipsDirty = false;
      this._curveDirty = false;
      this._hiddenObserver = null;
      this._hiddenObservedEl = null;
      this.pendingUpdate = null;
      this.saving = false;
      this.telemetry = { signalPath: null, loudness: null, outputDevice: null, exclusiveActive: null };
      this.eq = {
        enabled: true,
        preset: "Flat",
        bands_db: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        loudness_norm: true,
        crossfade_secs: 0.0,
        bass_boost: 0.0,
        pure_direct: false,
        true_peak_limiter: true,
        auto_headroom: true,
        crossfeed: "off"
      };
    }

    connectBrowserAudio(ctx, input) {
      if (this.browserAudio) return this.browserAudio.ctx === ctx && this.browserAudio.input === input;
      input.connect(ctx.destination);
      this.browserAudio = { ctx, input, bank: null, release: null };
      this.syncBrowserEq(true);
      return true;
    }

    syncBrowserEq(initial = false) {
      const audio = this.browserAudio;
      if (!audio || audio.unsupported) return;
      const { ctx, input } = audio;
      const active = this.eq.enabled && !this.eq.pure_direct
        && (this.eq.bass_boost > 0 || this.eq.bands_db.some(db => db !== 0));
      if (!active && !audio.bank) return;
      if (active && audio.release !== null) {
        clearTimeout(audio.release);
        audio.release = null;
      }
      if (!audio.bank) {
        try {
          const bank = new BrowserEqualizer(ctx);
          if (!initial) bank.apply({ enabled: false, auto_headroom: true });
          bank.apply(this.eq);
          bank.output.connect(ctx.destination);
          input.disconnect(ctx.destination);
          input.connect(bank.preamp);
          audio.bank = bank;
        } catch (_) {
          audio.unsupported = true;
          input.disconnect();
          input.connect(ctx.destination);
        }
        return;
      }
      audio.bank.apply(this.eq);
      if (!active && audio.release === null) {
        audio.release = setTimeout(() => {
          input.disconnect(audio.bank.preamp);
          input.connect(ctx.destination);
          audio.bank.output.disconnect();
          audio.bank = null;
          audio.release = null;
        }, 250);
      }
    }

    getHiddenContainerHost() {
      if (!this.container) return null;
      return typeof this.container.closest === "function" ? this.container.closest(".hidden") : null;
    }

    watchHiddenHost(host) {
      if (!host || typeof MutationObserver === "undefined") return;
      if (this._hiddenObservedEl === host && this._hiddenObserver) return;
      this.unwatchHiddenHost();
      this._hiddenObservedEl = host;
      this._hiddenObserver = new MutationObserver(() => {
        if (!this.container) {
          this.unwatchHiddenHost();
          return;
        }
        const nextHidden = this.getHiddenContainerHost();
        if (!nextHidden) {
          this.unwatchHiddenHost();
          if (this._curveDirty) this.drawCurve();
        } else if (nextHidden !== this._hiddenObservedEl) {
          this.watchHiddenHost(nextHidden);
        }
      });
      try {
        this._hiddenObserver.observe(host, { attributes: true, attributeFilter: ["class"] });
      } catch (_) {
        this.unwatchHiddenHost();
      }
    }

    unwatchHiddenHost() {
      if (this._hiddenObserver) {
        try { this._hiddenObserver.disconnect(); } catch (_) {}
        this._hiddenObserver = null;
      }
      this._hiddenObservedEl = null;
    }

    cancelBandDragFrame() {
      if (this._dragRafId !== null) {
        if (typeof cancelAnimationFrame === "function") {
          cancelAnimationFrame(this._dragRafId);
        }
        this._dragRafId = null;
      }
      this._presetChipsDirty = false;
    }

    flushBandDragFrame() {
      if (this._dragRafId !== null) {
        if (typeof cancelAnimationFrame === "function") {
          cancelAnimationFrame(this._dragRafId);
        }
        this._dragRafId = null;
      }
      if (this._presetChipsDirty && this.container) {
        this.container.querySelectorAll("[data-preset]").forEach((b) => b.classList.remove("active"));
        this._presetChipsDirty = false;
      }
      this.drawCurve();
    }

    scheduleBandDragFrame() {
      if (typeof requestAnimationFrame !== "function") {
        this.flushBandDragFrame();
        return;
      }
      if (this._dragRafId !== null) return;
      this._dragRafId = requestAnimationFrame(() => {
        this._dragRafId = null;
        if (this._presetChipsDirty && this.container) {
          this.container.querySelectorAll("[data-preset]").forEach((b) => b.classList.remove("active"));
          this._presetChipsDirty = false;
        }
        this.drawCurve();
      });
    }

    mount(container, { eq, onChange, browserPlayback = false } = {}) {
      this.cancelBandDragFrame();
      this.unwatchHiddenHost();
      this.container = container;
      this.browserPlayback = browserPlayback;
      if (onChange) this.onChange = onChange;
      if (eq) this.setEq(eq, false);
      this.render();
    }

    setEq(eq, rerender = true) {
      if (!eq || this.pendingUpdate || this.saving) return;
      const active = this.container?.contains(document.activeElement) ? document.activeElement : null;
      const activeBand = active?.closest?.("#eqSvg [data-band]");
      const cf = String(eq.crossfeed || "off").toLowerCase();
      const next = {
        enabled: Boolean(eq.enabled),
        preset: eq.preset || "Custom",
        bands_db: Array.isArray(eq.bands_db) && eq.bands_db.length === BAND_HZ.length
          ? eq.bands_db.map((v) => clampDb(Number(v) || 0))
          : new Array(BAND_HZ.length).fill(0),
        loudness_norm: Boolean(eq.loudness_norm),
        crossfade_secs: Math.max(0, Math.min(12, Number(eq.crossfade_secs) || 0)),
        bass_boost: Math.max(0, Math.min(12, Number(eq.bass_boost) || 0)),
        pure_direct: Boolean(eq.pure_direct),
        true_peak_limiter: eq.true_peak_limiter !== undefined ? Boolean(eq.true_peak_limiter) : true,
        auto_headroom: eq.auto_headroom !== undefined ? Boolean(eq.auto_headroom) : true,
        crossfeed: CROSSFEED_MODES.some((m) => m.id === cf) ? cf : "off"
      };

      const isSliderOrSelect = active instanceof HTMLElement && (active.tagName === "INPUT" || active.tagName === "SELECT");
      const focusIsControl = Boolean(activeBand || isSliderOrSelect);
      const unchanged = serializeEq(next) === serializeEq(this.eq);

      this.eq = next;
      if (!unchanged) this.syncBrowserEq();
      if (!rerender || unchanged) return;
      if (focusIsControl || this.isDraggingBand) {
        this.syncEqReadouts();
      } else if (this.container) {
        if (this.getHiddenContainerHost() && this.container.querySelector("#eqSvg")) {
          this.syncEqReadouts();
        } else {
          this.render();
        }
      }
    }

    // Light-touch sync for echoes that arrive while the user interacts:
    // updates existing nodes only, never rebuilds the DOM, so active
    // crossfade/bass slider drags and band drags survive untouched.
    syncEqReadouts() {
      const root = this.container;
      if (!root) return;
      const eq = this.eq;
      root.querySelectorAll("[data-preset]").forEach((b) => {
        b.classList.toggle("active", eq.preset === b.dataset.preset);
      });
      root.querySelectorAll("[data-crossfeed]").forEach((b) => {
        b.classList.toggle("active", eq.crossfeed === b.dataset.crossfeed);
      });
      const cfLabelEl = root.querySelector("#eqCrossfeedActiveLabel");
      if (cfLabelEl) cfLabelEl.textContent = crossfeedLabel(eq.crossfeed);
      const card = root.querySelector(".eq-canvas-card");
      if (card) card.style.opacity = eq.enabled && !eq.pure_direct ? "1" : "0.45";
      const setSwitch = (sel, on) => {
        const el = root.querySelector(sel);
        if (!el) return;
        el.classList.toggle("on", on);
        el.setAttribute("aria-checked", String(on));
      };
      setSwitch("#eqEnableSwitch", eq.enabled);
      setSwitch("#eqPureDirectSwitch", eq.pure_direct);
      setSwitch("#eqLoudnessSwitch", eq.loudness_norm);
      setSwitch("#eqHeadroomSwitch", eq.auto_headroom);
      setSwitch("#eqTruePeakSwitch", eq.true_peak_limiter);
      const cfSlider = root.querySelector("#eqCrossfadeSlider");
      if (cfSlider) {
        cfSlider.value = String(eq.crossfade_secs);
        const val = root.querySelector("#eqCrossfadeVal");
        if (val) val.textContent = `${eq.crossfade_secs.toFixed(1)}s`;
      }
      const bassSlider = root.querySelector("#eqBassSlider");
      if (bassSlider) {
        bassSlider.value = String(eq.bass_boost);
        const val = root.querySelector("#eqBassVal");
        if (val) val.textContent = `+${eq.bass_boost.toFixed(1)} dB`;
      }
      this.drawCurve();
    }

    emitUpdate(immediate = false) {
      this.syncBrowserEq();
      if (typeof this.onChange !== "function") return;
      clearTimeout(this.debounceTimer);
      this.pendingUpdate = { ...this.eq, bands_db: this.eq.bands_db.slice() };
      this.debounceTimer = null;
      if (immediate) this.flushUpdate();
      else this.debounceTimer = setTimeout(() => {
        this.debounceTimer = null;
        this.flushUpdate();
      }, 65);
    }

    async flushUpdate() {
      if (this.saving) return;
      while (this.pendingUpdate && this.debounceTimer === null) {
        const next = this.pendingUpdate;
        this.pendingUpdate = null;
        this.saving = true;
        let confirmed;
        try {
          confirmed = await this.onChange(next);
        } finally {
          this.saving = false;
        }
        if (confirmed && !this.pendingUpdate) this.setEq(confirmed);
      }
    }

    render() {
      if (!this.container) return;
      this.cancelBandDragFrame();
      const t = RYTM.i18n.t;
      const eq = this.eq;
      const actions = this.browserPlayback ? Object.keys(SOUND_PROFILES) : TRACK_MATCHES;
      const heading = this.browserPlayback ? "eq_browser_profiles" : "eq_for_track";

      this.container.innerHTML = `
        <div class="eq-shell">
          <div class="section-bar">
            <div>
              <h2 class="section-title">${t("eq_title")}</h2>
              <div class="section-sub mono">${t("eq_subtitle")}</div>
            </div>
            <div style="display:flex;align-items:center;gap:12px;flex-wrap:wrap">
              <button class="btn btn-sm" id="eqResetBtn" type="button">${t("eq_reset")}</button>
              <div style="display:flex;align-items:center;gap:8px;font-size:12.5px;font-weight:600" title="${t("eq_pure_direct_desc")}">
                <label for="eqPureDirectSwitch">${t("eq_pure_direct")}</label>
                <button class="switch ${eq.pure_direct ? "on" : ""}" id="eqPureDirectSwitch" type="button" role="switch" aria-checked="${eq.pure_direct}"></button>
              </div>
              <div style="display:flex;align-items:center;gap:8px;font-size:12.5px;font-weight:600">
                <label for="eqEnableSwitch">${t("eq_enable")}</label>
                <button class="switch ${eq.enabled ? "on" : ""}" id="eqEnableSwitch" type="button" role="switch" aria-checked="${eq.enabled}"></button>
              </div>
            </div>
          </div>

          <div class="chip-row" id="eqPresetRow">
            ${Object.keys(PRESETS).map((name) => `
              <button class="chip ${eq.preset === name ? "active" : ""}" data-preset="${name}" type="button">${tr(PRESET_LABEL_KEYS[name] || name, name)}</button>
            `).join("")}
          </div>

          ${RYTM.aiAgent?.runLocalAction ? `
            <section class="eq-match" aria-labelledby="eqMatchTitle">
              <div class="eq-match-heading">
                <strong id="eqMatchTitle">${t(heading)}</strong>
                <span class="section-sub">${t(heading + "_hint")}</span>
              </div>
              <div class="chip-row">
                ${actions.map((action) => `
                  <button class="chip" type="button" data-eq-match="${action}">${t(SOUND_PROFILES[action] || "sound_" + action)}</button>
                `).join("")}
              </div>
            </section>
          ` : ""}

          <div class="eq-canvas-card" style="opacity:${eq.enabled && !eq.pure_direct ? 1 : 0.45}">
            <div class="eq-svg-wrap" id="eqSvgWrap">
              <svg id="eqSvg" viewBox="0 0 800 240" preserveAspectRatio="none"></svg>
            </div>
            <div class="eq-readout-row" id="eqReadoutRow"></div>
          </div>

          ${this.buildTelemetryCardsHtml()}

          <div class="eq-controls-grid">
            <div class="control-card">
              <div class="control-card-head">
                <label for="eqLoudnessSwitch">${t("eq_loudness")}</label>
                <button class="switch ${eq.loudness_norm ? "on" : ""}" id="eqLoudnessSwitch" type="button" role="switch" aria-checked="${eq.loudness_norm}"></button>
              </div>
              <div class="section-sub">${t("eq_loudness_desc")}</div>
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <label for="eqHeadroomSwitch">${t("eq_auto_headroom")}</label>
                <button class="switch ${eq.auto_headroom ? "on" : ""}" id="eqHeadroomSwitch" type="button" role="switch" aria-checked="${eq.auto_headroom}"></button>
              </div>
              <div class="section-sub">${t("eq_auto_headroom_desc")}</div>
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <label for="eqTruePeakSwitch">${t("eq_true_peak")}</label>
                <button class="switch ${eq.true_peak_limiter ? "on" : ""}" id="eqTruePeakSwitch" type="button" role="switch" aria-checked="${eq.true_peak_limiter}"></button>
              </div>
              <div class="section-sub">${t("eq_true_peak_desc")}</div>
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <span>${t("eq_crossfeed")}</span>
                <span class="mono" id="eqCrossfeedActiveLabel">${crossfeedLabel(eq.crossfeed)}</span>
              </div>
              <div class="chip-row" style="margin:6px 0 4px">
                ${CROSSFEED_MODES.map((m) => `
                  <button class="chip ${eq.crossfeed === m.id ? "active" : ""}" data-crossfeed="${m.id}" type="button">${tr(m.labelKey, m.fallback)}</button>
                `).join("")}
              </div>
              <div class="section-sub">${t("eq_crossfeed_desc")}</div>
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <label for="eqCrossfadeSlider">${t("eq_crossfade")}</label>
                <span class="mono" id="eqCrossfadeVal">${eq.crossfade_secs.toFixed(1)}s</span>
              </div>
              <input type="range" id="eqCrossfadeSlider" min="0" max="12" step="0.5" value="${eq.crossfade_secs}">
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <label for="eqBassSlider">${t("eq_bass")}</label>
                <span class="mono" id="eqBassVal">+${eq.bass_boost.toFixed(1)} dB</span>
              </div>
              <input type="range" id="eqBassSlider" min="0" max="12" step="0.5" value="${eq.bass_boost}">
            </div>
          </div>
        </div>
      `;

      this.bindControls();
      this.drawCurve();
      this.updateTelemetryDom();
    }

    bindControls() {
      const root = this.container;
      root.querySelector("#eqEnableSwitch").addEventListener("click", () => {
        this.eq.enabled = !this.eq.enabled;
        this.render();
        this.emitUpdate(true);
      });

      root.querySelector("#eqPureDirectSwitch").addEventListener("click", () => {
        this.eq.pure_direct = !this.eq.pure_direct;
        this.render();
        this.emitUpdate(true);
      });

      root.querySelector("#eqResetBtn").addEventListener("click", () => {
        this.eq.preset = "Flat";
        this.eq.bands_db = PRESETS["Flat"].slice();
        this.eq.bass_boost = 0;
        this.eq.pure_direct = false;
        this.eq.crossfeed = "off";
        this.render();
        this.emitUpdate(true);
      });

      root.querySelectorAll("[data-eq-match]").forEach((btn) => {
        const id = btn.dataset.eqMatch;
        const profile = this.browserPlayback;
        if (!(profile ? Object.hasOwn(SOUND_PROFILES, id) : TRACK_MATCHES.includes(id))) return;
        btn.addEventListener("click", (event) => {
          if (event.isTrusted === false || profile !== this.browserPlayback) return;
          const agent = RYTM.aiAgent;
          if (!agent?.runLocalAction) return;
          if (agent.isBusy?.()) return agent.open();
          const heading = profile ? "eq_browser_profiles" : "eq_for_track";
          agent.runLocalAction({ id, title: tr(heading) + " · " + tr(SOUND_PROFILES[id] || "sound_" + id) });
        });
      });

      root.querySelectorAll("[data-preset]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const name = btn.dataset.preset;
          this.eq.preset = name;
          this.eq.bands_db = PRESETS[name].slice();
          this.eq.enabled = true;
          this.eq.pure_direct = false;
          this.render();
          this.emitUpdate(true);
        });
      });

      root.querySelector("#eqLoudnessSwitch").addEventListener("click", () => {
        this.eq.loudness_norm = !this.eq.loudness_norm;
        this.render();
        this.emitUpdate(true);
      });

      root.querySelector("#eqHeadroomSwitch").addEventListener("click", () => {
        this.eq.auto_headroom = !this.eq.auto_headroom;
        this.render();
        this.emitUpdate(true);
      });

      root.querySelector("#eqTruePeakSwitch").addEventListener("click", () => {
        this.eq.true_peak_limiter = !this.eq.true_peak_limiter;
        this.render();
        this.emitUpdate(true);
      });

      root.querySelectorAll("[data-crossfeed]").forEach((btn) => {
        btn.addEventListener("click", () => {
          this.eq.crossfeed = btn.dataset.crossfeed;
          this.render();
          this.emitUpdate(true);
        });
      });

      const cf = root.querySelector("#eqCrossfadeSlider");
      const cfVal = root.querySelector("#eqCrossfadeVal");
      cf.addEventListener("input", () => {
        this.eq.crossfade_secs = Number(cf.value);
        cfVal.textContent = `${this.eq.crossfade_secs.toFixed(1)}s`;
        this.emitUpdate(false);
      });
      cf.addEventListener("change", () => this.emitUpdate(true));

      const bass = root.querySelector("#eqBassSlider");
      const bassVal = root.querySelector("#eqBassVal");
      bass.addEventListener("input", () => {
        this.eq.bass_boost = Number(bass.value);
        bassVal.textContent = `+${this.eq.bass_boost.toFixed(1)} dB`;
        this.emitUpdate(false);
      });
      bass.addEventListener("change", () => this.emitUpdate(true));
    }

    // --- Signal Path HUD & EBU R128 Loudness Meter --------------------------
    setTelemetry(payload = {}) {
      const snap = payload.snapshot || null;
      const signalPath = payload.signalPath !== undefined ? payload.signalPath
        : (payload.signal_path !== undefined ? payload.signal_path
          : (snap && snap.signal_path ? snap.signal_path : null));
      const loudness = payload.loudness !== undefined ? payload.loudness
        : (snap && snap.loudness ? snap.loudness : null);
      const outputDevice = payload.outputDevice !== undefined ? payload.outputDevice
        : (payload.output_device !== undefined ? payload.output_device
          : (snap && snap.output_device ? snap.output_device : null));
      const exclusiveActive = payload.exclusiveActive !== undefined ? Boolean(payload.exclusiveActive)
        : (payload.exclusive_active !== undefined ? Boolean(payload.exclusive_active)
          : Boolean(snap && snap.wasapi_exclusive_active));
      this.telemetry = { signalPath, loudness, outputDevice, exclusiveActive };
      if (typeof payload.browserPlayback === "boolean" && payload.browserPlayback !== this.browserPlayback
          && !this.isDraggingBand) {
        this.browserPlayback = payload.browserPlayback;
        if (this.container) return this.render();
      }
      this.updateTelemetryDom();
    }

    buildTelemetryCardsHtml() {
      const stageHtml = (role) => `
        <div class="signal-stage">
          <span class="sp-dot" data-sp-dot="${role.key}" aria-hidden="true" style="width:7px;height:7px;border-radius:999px;background:var(--text-muted);flex:none"></span>
          <span style="display:inline-flex;flex-direction:column;line-height:1.3;min-width:0">
            <span style="font-size:9.5px;letter-spacing:0.07em;text-transform:uppercase;font-weight:600;color:var(--text-muted)">${tr(role.labelKey, role.fallback)}</span>
            <span class="signal-stage-detail" data-sp-detail="${role.key}">—</span>
          </span>
        </div>`;
      const meterHtml = (key, label) => `
        <div class="lufs-card">
          <span class="lufs-label">${label}</span>
          <span class="lufs-val" data-lufs-val="${key}">—</span>
          <div class="lufs-bar"><div class="lufs-bar-fill" data-lufs-bar="${key}" style="width:0%"></div></div>
        </div>`;
      return `
        <div class="eq-telemetry-row" style="display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:12px">
          <div class="control-card" id="signalPathCard">
            <div class="control-card-head">
              <span>${tr("signal_path_title", "Signal Path")}</span>
              <span class="tag-pill mono" id="spExclusiveBadge">${tr("sp_mode_shared", "Shared")}</span>
            </div>
            <div class="signal-chain" id="spChain">
              ${SP_ROLES.map((r, i) => `${i > 0 ? '<span class="signal-arrow" aria-hidden="true">→</span>' : ""}${stageHtml(r)}`).join("")}
            </div>
            <div class="section-sub mono" id="spDeviceLine">${tr("sp_device_label", "Device: {device}", { device: "—" })}</div>
          </div>
          <div class="control-card" id="lufsMeterCard">
            <div class="control-card-head">
              <span>${tr("lufs_card_title", "EBU R128 Loudness")}</span>
              <span class="tag-pill mono" id="lufsModeBadge">—</span>
            </div>
            <div class="lufs-meter-grid">
              ${meterHtml("momentary", tr("lufs_momentary_unit", "Momentary LUFS"))}
              ${meterHtml("short_term", tr("lufs_short_term_unit", "Short-Term LUFS"))}
              ${meterHtml("true_peak", tr("lufs_true_peak_unit", "True Peak dBTP"))}
              ${meterHtml("headroom", tr("lufs_headroom_unit", "Headroom dB"))}
              ${meterHtml("track", tr("lufs_track_unit", "Track LKFS"))}
            </div>
          </div>
        </div>
      `;
    }

    ensureTelemetryCards() {
      if (!this.container) return false;
      if (this.container.querySelector("#signalPathCard") && this.container.querySelector("#lufsMeterCard")) return true;
      const shell = this.container.querySelector(".eq-shell") || this.container;
      const holder = document.createElement("div");
      holder.innerHTML = this.buildTelemetryCardsHtml();
      const rowEl = holder.firstElementChild;
      if (!rowEl) return false;
      const anchor = shell.querySelector(".eq-canvas-card");
      if (anchor && anchor.parentElement === shell) anchor.after(rowEl);
      else shell.appendChild(rowEl);
      return true;
    }

    updateTelemetryDom() {
      if (!this.container) return;
      if (!this.ensureTelemetryCards()) return;
      this.updateSignalPathDom();
      this.updateLoudnessDom();
    }

    updateSignalPathDom() {
      const tm = this.telemetry || {};
      const stages = (tm.signalPath && Array.isArray(tm.signalPath.stages)) ? tm.signalPath.stages : [];
      const assigned = new Array(SP_ROLES.length).fill(null);

      for (const st of stages) {
        if (!st) continue;
        const hay = `${st.name || ""} ${st.detail || ""}`.toLowerCase();
        const idx = SP_ROLES.findIndex((r) => r.match.some((k) => hay.includes(k)));
        if (idx >= 0 && !assigned[idx]) assigned[idx] = st;
      }
      let cursor = 0;
      for (let i = 0; i < SP_ROLES.length; i++) {
        if (assigned[i]) continue;
        while (cursor < stages.length) {
          const cand = stages[cursor++];
          if (cand && !assigned.includes(cand)) {
            assigned[i] = cand;
            break;
          }
        }
      }

      SP_ROLES.forEach((role, i) => {
        const detailEl = this.container.querySelector(`[data-sp-detail="${role.key}"]`);
        const dotEl = this.container.querySelector(`[data-sp-dot="${role.key}"]`);
        if (!detailEl || !dotEl) return;
        const st = assigned[i];
        detailEl.textContent = st ? (st.detail || st.name || "—") : "—";
        const tier = st ? String(st.quality_tier || st.qualityTier || "") : "";
        dotEl.style.background = tierDotColor(tier);
        dotEl.title = tier ? tr("sp_quality_tooltip", "Quality: {tier}", { tier }) : "";
      });

      const badge = this.container.querySelector("#spExclusiveBadge");
      if (badge) {
        const exclusive = tm.exclusiveActive === true;
        badge.textContent = exclusive
          ? tr("sp_mode_exclusive", "Exclusive")
          : tr("sp_mode_shared", "Shared");
        badge.classList.toggle("accent", exclusive);
      }
      const deviceLine = this.container.querySelector("#spDeviceLine");
      if (deviceLine) {
        const dev = tm.outputDevice || tr("sp_device_default", "Default");
        deviceLine.textContent = tr("sp_device_label", "Device: {device}", { device: dev });
      }
    }

    updateLoudnessDom() {
      const lm = (this.telemetry && this.telemetry.loudness) || {};
      const rows = [
        { key: "momentary", value: firstFinite(lm.momentary_lufs, lm.momentaryLufs, lm.momentary), min: -48, max: 0, hot: (v) => v > -6 },
        { key: "short_term", value: firstFinite(lm.short_term_lufs, lm.shortTermLufs, lm.short_term), min: -48, max: 0, hot: (v) => v > -6 },
        { key: "true_peak", value: firstFinite(lm.true_peak_dbtp, lm.truePeakDbtp, lm.true_peak), min: -36, max: 0, hot: (v) => v > -1 },
        { key: "headroom", value: firstFinite(lm.headroom_db, lm.headroomDb, lm.headroom), min: 0, max: 12, hot: (v) => v < 1 },
        { key: "track", value: firstFinite(lm.track_lkfs, lm.trackLkfs, lm.integrated_lufs, lm.integrated, lm.lkfs), min: -48, max: 0, hot: (v) => v > -6 }
      ];

      rows.forEach((row) => {
        const valEl = this.container.querySelector(`[data-lufs-val="${row.key}"]`);
        const barEl = this.container.querySelector(`[data-lufs-bar="${row.key}"]`);
        if (!valEl || !barEl) return;
        const v = row.value;
        valEl.textContent = (typeof v === "number")
          ? `${v > 0 && (row.key === "true_peak" || row.key === "headroom") ? "+" : ""}${v.toFixed(1)}`
          : "—";
        const pct = (typeof v === "number")
          ? Math.max(0, Math.min(100, ((v - row.min) / (row.max - row.min)) * 100))
          : 0;
        barEl.style.width = `${pct.toFixed(1)}%`;
        barEl.style.background = (typeof v === "number" && row.hot(v)) ? "var(--danger)" : "";
      });

      const modeBadge = this.container.querySelector("#lufsModeBadge");
      if (modeBadge) {
        const live = rows.some((r) => typeof r.value === "number");
        modeBadge.textContent = live ? tr("lufs_badge_live", "Live") : "—";
        modeBadge.classList.toggle("accent", live);
      }
    }

    drawCurve() {
      if (!this.container) return;
      const hiddenHost = this.getHiddenContainerHost();
      if (hiddenHost) {
        this._curveDirty = true;
        this.watchHiddenHost(hiddenHost);
        return;
      }
      this._curveDirty = false;
      this.unwatchHiddenHost();

      const svg = this.container.querySelector("#eqSvg");
      const readouts = this.container.querySelector("#eqReadoutRow");
      if (!svg || !readouts) return;

      const W = 800;
      const H = 240;
      const padX = 36;
      const padY = 22;
      const usableW = W - padX * 2;
      const usableH = H - padY * 2;

      const points = this.eq.bands_db.map((db, idx) => ({
        x: padX + (idx / 9) * usableW,
        y: padY + ((12 - db) / 24) * usableH,
        db
      }));

      const pathD = buildSmoothPath(points);
      const areaD = `${pathD} L ${points[9].x} ${H - padY} L ${points[0].x} ${H - padY} Z`;

      // Build the SVG skeleton and band handles once so pointer/dblclick events
      // never lose their target element mid-gesture during drag updates.
      if (!svg.querySelector("#eqCurvePath")) {
        const dbLines = [12, 6, 0, -6, -12].map((db) => {
          const y = padY + ((12 - db) / 24) * usableH;
          const zero = db === 0;
          return `
            <line x1="${padX}" y1="${y}" x2="${W - padX}" y2="${y}"
                  stroke="${zero ? "var(--border-strong)" : "var(--border-hairline)"}"
                  stroke-dasharray="${zero ? "" : "4 4"}" stroke-width="${zero ? 1.4 : 1}"/>
            <text x="6" y="${y + 3}" fill="var(--text-muted)" font-family="monospace" font-size="10">${db > 0 ? `+${db}` : db}</text>
          `;
        }).join("");

        const vLines = points.map((p) => `
          <line x1="${p.x}" y1="${padY}" x2="${p.x}" y2="${H - padY}" stroke="var(--border-hairline)" stroke-width="1"/>
        `).join("");

        const nodesSvg = points.map((p, i) => `
          <g data-band="${i}" tabindex="0" role="slider" aria-label="${FREQ_LABELS[i]} Hz" aria-orientation="vertical"
             aria-valuemin="-12" aria-valuemax="12" aria-valuenow="${p.db}" aria-valuetext="${p.db} dB">
            <circle cx="${p.x}" cy="${p.y}" r="14" fill="transparent" class="eq-hit" style="cursor:ns-resize"/>
            <circle cx="${p.x}" cy="${p.y}" r="7" fill="var(--accent-luminous)" stroke="var(--bg-canvas)" stroke-width="2.5" class="eq-node"/>
          </g>
        `).join("");

        svg.innerHTML = `
          <defs>
            <linearGradient id="eqAreaGrad" x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stop-color="var(--accent-luminous)" stop-opacity="0.34"/>
              <stop offset="100%" stop-color="var(--accent-luminous)" stop-opacity="0.02"/>
            </linearGradient>
          </defs>
          ${dbLines}
          ${vLines}
          <path id="eqAreaPath" d="${areaD}" fill="url(#eqAreaGrad)"/>
          <path id="eqCurvePath" d="${pathD}" fill="none" stroke="var(--accent-luminous)" stroke-width="3" stroke-linecap="round"/>
          ${nodesSvg}
        `;

        svg.querySelectorAll("[data-band]").forEach((g) => {
          const idx = Number(g.dataset.band);
          const setBand = (db, flush, coalesce = false) => {
            const nextDb = Math.round(clampDb(db) * 2) / 2;
            const changed = this.eq.bands_db[idx] !== nextDb || this.eq.preset !== "Custom";
            this.eq.bands_db[idx] = nextDb;
            if (this.eq.preset !== "Custom") {
              this.eq.preset = "Custom";
              this._presetChipsDirty = true;
            }
            if (coalesce && !flush) {
              if (changed) {
                this.scheduleBandDragFrame();
                this.emitUpdate(false);
              }
              return;
            }
            this._presetChipsDirty = true;
            this.flushBandDragFrame();
            this.emitUpdate(flush);
          };
          g.addEventListener("dblclick", (ev) => {
            ev.preventDefault();
            ev.stopPropagation();
            setBand(0, true, false);
          });
          g.addEventListener("keydown", (ev) => {
            const current = this.eq.bands_db[idx];
            const values = {
              ArrowUp: current + 0.5, ArrowRight: current + 0.5,
              ArrowDown: current - 0.5, ArrowLeft: current - 0.5,
              Home: -12, End: 12
            };
            if (!Object.hasOwn(values, ev.key)) return;
            ev.preventDefault();
            ev.stopPropagation();
            setBand(values[ev.key], true, false);
          });
          g.addEventListener("pointerdown", (ev) => {
            if (ev.button !== 0 || this.isDraggingBand) return;
            ev.preventDefault();
            g.focus({ preventScroll: true });
            this.isDraggingBand = true;
            const rect = svg.getBoundingClientRect();
            const rectHeight = rect.height || H;
            const startY = ev.clientY;
            let moved = false;
            const computeDbFromEvent = (e) => {
              const relY = ((e.clientY - rect.top) / rectHeight) * H;
              const norm = (relY - padY) / usableH;
              return 12 - norm * 24;
            };
            const onMove = (e) => {
              if (e.pointerId !== ev.pointerId) return;
              if (e.pointerType === "mouse" && !(e.buttons & 1)) return onUp(e);
              if (!moved && Math.abs(e.clientY - startY) < 2) return;
              moved = true;
              setBand(computeDbFromEvent(e), false, true);
            };
            const onUp = (e) => {
              if (e.type !== "blur" && e.pointerId !== ev.pointerId) return;
              this.isDraggingBand = false;
              window.removeEventListener("pointermove", onMove);
              window.removeEventListener("pointerup", onUp);
              window.removeEventListener("pointercancel", onUp);
              window.removeEventListener("blur", onUp);
              if (moved) {
                if (e.type === "pointerup") {
                  setBand(computeDbFromEvent(e), true, false);
                } else {
                  this.flushBandDragFrame();
                  this.emitUpdate(true);
                }
              } else {
                this.cancelBandDragFrame();
              }
            };
            window.addEventListener("pointermove", onMove);
            window.addEventListener("pointerup", onUp);
            window.addEventListener("pointercancel", onUp);
            window.addEventListener("blur", onUp);
          });
        });
      } else {
        const areaPath = svg.querySelector("#eqAreaPath");
        const curvePath = svg.querySelector("#eqCurvePath");
        if (areaPath) areaPath.setAttribute("d", areaD);
        if (curvePath) curvePath.setAttribute("d", pathD);
        points.forEach((p, i) => {
          const g = svg.querySelector(`[data-band="${i}"]`);
          if (!g) return;
          g.setAttribute("aria-valuenow", String(p.db));
          g.setAttribute("aria-valuetext", `${p.db} dB`);
          g.querySelectorAll("circle").forEach((c) => {
            c.setAttribute("cx", String(p.x));
            c.setAttribute("cy", String(p.y));
          });
        });
      }

      if (readouts.children.length !== 10) {
        readouts.innerHTML = this.eq.bands_db.map((db, i) => `
          <div class="eq-band-pill">
            <span class="eq-band-db">${db >= 0 ? "+" : ""}${db.toFixed(1)}</span>
            <span class="eq-band-hz">${FREQ_LABELS[i]}Hz</span>
          </div>
        `).join("");
      } else {
        const dbEls = readouts.querySelectorAll(".eq-band-db");
        this.eq.bands_db.forEach((db, i) => {
          if (dbEls[i]) dbEls[i].textContent = `${db >= 0 ? "+" : ""}${db.toFixed(1)}`;
        });
      }
    }
  }

  function clampDb(v) {
    return Math.max(-12, Math.min(12, v));
  }

  // Deterministic fingerprint used by setEq to skip redundant renders
  // (identical echoed state must not rebuild the DOM).
  function serializeEq(eq) {
    return JSON.stringify([
      eq.enabled, eq.preset, eq.bands_db, eq.loudness_norm, eq.crossfade_secs,
      eq.bass_boost, eq.pure_direct, eq.true_peak_limiter, eq.auto_headroom, eq.crossfeed
    ]);
  }

  function firstFinite(...vals) {
    for (const v of vals) {
      const n = Number(v);
      if (Number.isFinite(n)) return n;
    }
    return null;
  }

  function tierDotColor(tier) {
    const t = String(tier || "").toLowerCase();
    if (!t || t === "none" || t === "unknown") return "var(--text-muted)";
    if (t.includes("lossless") || t.includes("bit-perfect") || t.includes("bitperfect") || t.includes("exclusive")) {
      return "var(--accent-luminous)";
    }
    if (t.includes("lossy") || t.includes("low") || t.includes("downgrade")) return "var(--danger)";
    return "var(--accent-secondary)";
  }

  function buildSmoothPath(pts) {
    const n = pts.length;
    if (!n) return "";
    if (n === 1) return `M ${pts[0].x} ${pts[0].y}`;
    const dx = [];
    const slope = [];
    for (let i = 0; i < n - 1; i++) {
      const h = pts[i + 1].x - pts[i].x;
      dx.push(h);
      slope.push(Math.abs(h) > 1e-6 ? (pts[i + 1].y - pts[i].y) / h : 0);
    }
    const m = new Array(n).fill(0);
    m[0] = slope[0];
    m[n - 1] = slope[n - 2];
    for (let i = 1; i < n - 1; i++) {
      if (slope[i - 1] * slope[i] > 0) {
        m[i] = 0.5 * (slope[i - 1] + slope[i]);
      }
    }
    for (let i = 0; i < n - 1; i++) {
      if (Math.abs(slope[i]) <= 1e-6) {
        m[i] = 0;
        m[i + 1] = 0;
        continue;
      }
      const alpha = m[i] / slope[i];
      const beta = m[i + 1] / slope[i];
      const r2 = alpha * alpha + beta * beta;
      if (r2 > 9) {
        const tau = 3 / Math.sqrt(r2);
        m[i] = tau * alpha * slope[i];
        m[i + 1] = tau * beta * slope[i];
      }
    }
    let d = `M ${pts[0].x} ${pts[0].y}`;
    for (let i = 0; i < n - 1; i++) {
      const h3 = dx[i] / 3;
      const cp1x = pts[i].x + h3;
      const cp1y = pts[i].y + m[i] * h3;
      const cp2x = pts[i + 1].x - h3;
      const cp2y = pts[i + 1].y - m[i + 1] * h3;
      d += ` C ${cp1x.toFixed(1)} ${cp1y.toFixed(1)}, ${cp2x.toFixed(1)} ${cp2y.toFixed(1)}, ${pts[i + 1].x.toFixed(1)} ${pts[i + 1].y.toFixed(1)}`;
    }
    return d;
  }

  RYTM.eqStudio = new EqStudio();
  RYTM.EQ_PRESETS = PRESETS;
})();
