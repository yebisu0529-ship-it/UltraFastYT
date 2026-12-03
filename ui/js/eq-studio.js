(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const FREQ_LABELS = ["32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
  const PRESETS = {
    "Flat": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    "Harman Target": [3.5, 2.5, 1.0, -0.5, -0.5, 0.0, 1.0, 2.2, 2.5, 1.0],
    "Audiophile Warm": [2.2, 2.8, 1.6, 0.4, -0.4, 0.2, 1.2, 1.8, 1.4, 0.8],
    "Vocal Presence": [-1.0, -0.5, 0.2, 1.4, 2.8, 3.4, 2.6, 1.2, 0.4, 0.0],
    "Club Sub": [5.8, 4.6, 2.4, 0.4, -1.2, -0.6, 0.8, 1.8, 2.6, 2.0],
    "Studio Monitor": [0.6, 0.4, 0.0, -0.2, 0.0, 0.2, 0.6, 0.8, 0.5, 0.3]
  };
  const CROSSFEED_MODES = [
    { id: "off", label: "Off" },
    { id: "default", label: "BS2B Default" },
    { id: "cmoy", label: "Chu Moy" },
    { id: "jmeier", label: "Jan Meier" }
  ];

  class EqStudio {
    constructor() {
      this.container = null;
      this.onChange = null;
      this.debounceTimer = null;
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

    mount(container, { eq, onChange } = {}) {
      this.container = container;
      if (onChange) this.onChange = onChange;
      if (eq) this.setEq(eq, false);
      this.render();
    }

    setEq(eq, rerender = true) {
      if (!eq) return;
      const cf = String(eq.crossfeed || "off").toLowerCase();
      this.eq = {
        enabled: Boolean(eq.enabled),
        preset: eq.preset || "Custom",
        bands_db: Array.isArray(eq.bands_db) && eq.bands_db.length === 10
          ? eq.bands_db.map((v) => clampDb(Number(v) || 0))
          : [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        loudness_norm: Boolean(eq.loudness_norm),
        crossfade_secs: Math.max(0, Math.min(12, Number(eq.crossfade_secs) || 0)),
        bass_boost: Math.max(0, Math.min(12, Number(eq.bass_boost) || 0)),
        pure_direct: Boolean(eq.pure_direct),
        true_peak_limiter: eq.true_peak_limiter !== undefined ? Boolean(eq.true_peak_limiter) : true,
        auto_headroom: eq.auto_headroom !== undefined ? Boolean(eq.auto_headroom) : true,
        crossfeed: CROSSFEED_MODES.some((m) => m.id === cf) ? cf : "off"
      };
      if (rerender && this.container) this.render();
    }

    emitUpdate(immediate = false) {
      if (typeof this.onChange !== "function") return;
      clearTimeout(this.debounceTimer);
      const snapshot = { ...this.eq, bands_db: this.eq.bands_db.slice() };
      if (immediate) {
        this.onChange(snapshot);
      } else {
        this.debounceTimer = setTimeout(() => this.onChange(snapshot), 65);
      }
    }

    render() {
      if (!this.container) return;
      const t = RYTM.i18n.t;
      const eq = this.eq;

      this.container.innerHTML = `
        <div class="eq-shell">
          <div class="section-bar">
            <div>
              <h2 class="section-title">${t("eq_title")}</h2>
              <div class="section-sub mono">${t("eq_subtitle")}</div>
            </div>
            <div style="display:flex;align-items:center;gap:12px;flex-wrap:wrap">
              <button class="btn btn-sm" id="eqResetBtn" type="button">${t("eq_reset")}</button>
              <label style="display:flex;align-items:center;gap:8px;font-size:12.5px;font-weight:600" title="${t("eq_pure_direct_desc")}">
                <span>${t("eq_pure_direct")}</span>
                <button class="switch ${eq.pure_direct ? "on" : ""}" id="eqPureDirectSwitch" type="button" role="switch" aria-checked="${eq.pure_direct}"></button>
              </label>
              <label style="display:flex;align-items:center;gap:8px;font-size:12.5px;font-weight:600">
                <span>${t("eq_enable")}</span>
                <button class="switch ${eq.enabled ? "on" : ""}" id="eqEnableSwitch" type="button" role="switch" aria-checked="${eq.enabled}"></button>
              </label>
            </div>
          </div>

          <div class="chip-row" id="eqPresetRow">
            ${Object.keys(PRESETS).map((name) => `
              <button class="chip ${eq.preset === name ? "active" : ""}" data-preset="${name}" type="button">${name}</button>
            `).join("")}
          </div>

          <div class="eq-canvas-card" style="opacity:${eq.enabled && !eq.pure_direct ? 1 : 0.45}">
            <div class="eq-svg-wrap" id="eqSvgWrap">
              <svg id="eqSvg" viewBox="0 0 800 240" preserveAspectRatio="none"></svg>
            </div>
            <div class="eq-readout-row" id="eqReadoutRow"></div>
          </div>

          <div class="eq-controls-grid">
            <div class="control-card">
              <div class="control-card-head">
                <span>${t("eq_loudness")}</span>
                <button class="switch ${eq.loudness_norm ? "on" : ""}" id="eqLoudnessSwitch" type="button" role="switch" aria-checked="${eq.loudness_norm}"></button>
              </div>
              <div class="section-sub">${t("eq_loudness_desc")}</div>
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <span>${t("eq_auto_headroom")}</span>
                <button class="switch ${eq.auto_headroom ? "on" : ""}" id="eqHeadroomSwitch" type="button" role="switch" aria-checked="${eq.auto_headroom}"></button>
              </div>
              <div class="section-sub">${t("eq_auto_headroom_desc")}</div>
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <span>${t("eq_true_peak")}</span>
                <button class="switch ${eq.true_peak_limiter ? "on" : ""}" id="eqTruePeakSwitch" type="button" role="switch" aria-checked="${eq.true_peak_limiter}"></button>
              </div>
              <div class="section-sub">${t("eq_true_peak_desc")}</div>
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <span>${t("eq_crossfeed")}</span>
                <span class="mono">${eq.crossfeed}</span>
              </div>
              <div class="chip-row" style="margin:6px 0 4px">
                ${CROSSFEED_MODES.map((m) => `
                  <button class="chip ${eq.crossfeed === m.id ? "active" : ""}" data-crossfeed="${m.id}" type="button">${m.label}</button>
                `).join("")}
              </div>
              <div class="section-sub">${t("eq_crossfeed_desc")}</div>
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <span>${t("eq_crossfade")}</span>
                <span class="mono" id="eqCrossfadeVal">${eq.crossfade_secs.toFixed(1)}s</span>
              </div>
              <input type="range" id="eqCrossfadeSlider" min="0" max="12" step="0.5" value="${eq.crossfade_secs}">
            </div>

            <div class="control-card">
              <div class="control-card-head">
                <span>${t("eq_bass")}</span>
                <span class="mono" id="eqBassVal">+${eq.bass_boost.toFixed(1)} dB</span>
              </div>
              <input type="range" id="eqBassSlider" min="0" max="12" step="0.5" value="${eq.bass_boost}">
            </div>
          </div>
        </div>
      `;

      this.bindControls();
      this.drawCurve();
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

    drawCurve() {
      const svg = this.container?.querySelector("#eqSvg");
      const readouts = this.container?.querySelector("#eqReadoutRow");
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
        <g data-band="${i}">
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
        <path d="${areaD}" fill="url(#eqAreaGrad)"/>
        <path d="${pathD}" fill="none" stroke="var(--accent-luminous)" stroke-width="3" stroke-linecap="round"/>
        ${nodesSvg}
      `;

      readouts.innerHTML = this.eq.bands_db.map((db, i) => `
        <div class="eq-band-pill">
          <span class="eq-band-db">${db >= 0 ? "+" : ""}${db.toFixed(1)}</span>
          <span class="eq-band-hz">${FREQ_LABELS[i]}Hz</span>
        </div>
      `).join("");

      svg.querySelectorAll("[data-band]").forEach((g) => {
        const idx = Number(g.dataset.band);
        g.addEventListener("dblclick", () => {
          this.eq.bands_db[idx] = 0;
          this.eq.preset = "Custom";
          this.drawCurve();
          this.emitUpdate(true);
        });
        g.addEventListener("pointerdown", (ev) => {
          ev.preventDefault();
          const rect = svg.getBoundingClientRect();
          const updateFromEvent = (e) => {
            const relY = ((e.clientY - rect.top) / rect.height) * H;
            const norm = (relY - padY) / usableH;
            const db = clampDb(12 - norm * 24);
            this.eq.bands_db[idx] = Math.round(db * 2) / 2;
            this.eq.preset = "Custom";
            this.container.querySelectorAll("[data-preset]").forEach((b) => b.classList.remove("active"));
            this.drawCurve();
            this.emitUpdate(false);
          };
          updateFromEvent(ev);
          const onMove = (e) => updateFromEvent(e);
          const onUp = () => {
            window.removeEventListener("pointermove", onMove);
            window.removeEventListener("pointerup", onUp);
            this.emitUpdate(true);
          };
          window.addEventListener("pointermove", onMove);
          window.addEventListener("pointerup", onUp);
        });
      });
    }
  }

  function clampDb(v) {
    return Math.max(-12, Math.min(12, v));
  }

  function buildSmoothPath(pts) {
    if (!pts.length) return "";
    let d = `M ${pts[0].x} ${pts[0].y}`;
    for (let i = 0; i < pts.length - 1; i++) {
      const p0 = pts[Math.max(0, i - 1)];
      const p1 = pts[i];
      const p2 = pts[i + 1];
      const p3 = pts[Math.min(pts.length - 1, i + 2)];
      const cp1x = p1.x + (p2.x - p0.x) / 6;
      const cp1y = p1.y + (p2.y - p0.y) / 6;
      const cp2x = p2.x - (p3.x - p1.x) / 6;
      const cp2y = p2.y - (p3.y - p1.y) / 6;
      d += ` C ${cp1x.toFixed(1)} ${cp1y.toFixed(1)}, ${cp2x.toFixed(1)} ${cp2y.toFixed(1)}, ${p2.x.toFixed(1)} ${p2.y.toFixed(1)}`;
    }
    return d;
  }

  RYTM.eqStudio = new EqStudio();
  RYTM.EQ_PRESETS = PRESETS;
})();
