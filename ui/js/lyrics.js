(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const SCALE_STORAGE_KEY = "rytm_lyrics_scale";
  const FOCUS_STORAGE_KEY = "rytm_lyrics_focus";
  const SCALE_MIN = 0.85;
  const SCALE_MAX = 1.55;
  const SCALE_STEP = 0.1;
  const OFFSET_MIN_MS = -5000;
  const OFFSET_MAX_MS = 5000;
  const OFFSET_STEP_MS = 250;

  function clamp(value, min, max) {
    const n = Number(value);
    if (!Number.isFinite(n)) return min;
    return Math.min(max, Math.max(min, n));
  }

  function clampScale(value) {
    return clamp(value, SCALE_MIN, SCALE_MAX);
  }

  function clampOffsetMs(value) {
    const n = Number(value);
    const stepped = Number.isFinite(n) ? Math.round(n / OFFSET_STEP_MS) * OFFSET_STEP_MS : 0;
    return Math.min(OFFSET_MAX_MS, Math.max(OFFSET_MIN_MS, stepped));
  }

  function loadStoredScale() {
    try {
      const raw = localStorage.getItem(SCALE_STORAGE_KEY);
      if (raw !== null && raw !== "") {
        const n = Number(raw);
        if (Number.isFinite(n)) return clampScale(n);
      }
    } catch (_) {}
    return 1;
  }

  function storeScale(value) {
    try {
      localStorage.setItem(SCALE_STORAGE_KEY, String(value));
    } catch (_) {}
  }

  function loadStoredFocus() {
    try {
      const raw = localStorage.getItem(FOCUS_STORAGE_KEY);
      return raw === "1" || raw === "true";
    } catch (_) {
      return false;
    }
  }

  function storeFocus(flag) {
    try {
      localStorage.setItem(FOCUS_STORAGE_KEY, flag ? "1" : "0");
    } catch (_) {}
  }

  function escapeHtml(s) {
    return String(s ?? "")
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;");
  }

  let stageStyleEl = null;
  function ensureStageStyle() {
    if (stageStyleEl && stageStyleEl.isConnected) return;
    stageStyleEl = document.createElement("style");
    stageStyleEl.id = "rytmLyricsStyle";
    stageStyleEl.textContent = `
      .lyrics-scroller .lyric-item { font-size: calc(20px * var(--lyric-scale, 1)); }
      .lyrics-scroller .lyric-item.active { font-size: calc(23px * var(--lyric-scale, 1)); }
      .lyrics-scroller .lyric-translation { font-size: calc(13px * var(--lyric-scale, 1)); }
      .lyrics-scroller .lyrics-plain { font-size: calc(15px * var(--lyric-scale, 1)); }
      .lyrics-scroller.lyrics-focus-on .lyric-item:not(.active) { opacity: 0.35; }
      .lyrics-header-title { font-size: 14px; font-weight: 700; white-space: nowrap; flex-shrink: 0; }
      .lyrics-header-actions { display: flex; gap: 6px; align-items: center; flex-wrap: wrap; justify-content: flex-end; min-width: 0; margin-left: auto; }
      .lyrics-header .chip.lyric-ctl { font-size: 11px; padding: 2px 7px; line-height: 1.5; }
      .lyrics-loading { animation: rytmLyricsPulse 1.2s ease-in-out infinite; }
      @keyframes rytmLyricsPulse { 0%, 100% { opacity: 0.4; } 50% { opacity: 0.9; } }
      @media (prefers-reduced-motion: reduce) {
        .lyrics-loading { animation: none; }
      }
    `;
    (document.head || document.documentElement).appendChild(stageStyleEl);
  }

  class LyricsStage {
    constructor() {
      this.container = null;
      this.bundle = null;
      this.activeIndex = -1;
      this.currentTrackId = null;
      this.userScrollUntil = 0;
      this.onSeek = null;
      this.onToggleFocus = null;
      this.fontScale = loadStoredScale();
      this.offsetMs = 0;
      this.offsetsByTrack = new Map();
      this.focusMode = loadStoredFocus();
      this.loading = false;
      this.lastPositionMs = 0;
    }

    mount(container, { onSeek, onToggleFocus, focusMode } = {}) {
      this.container = container;
      if (typeof onSeek === "function") this.onSeek = onSeek;
      if (typeof onToggleFocus === "function") this.onToggleFocus = onToggleFocus;
      if (focusMode !== undefined) {
        this.focusMode = Boolean(focusMode);
        storeFocus(this.focusMode);
      }
      this.render();
    }

    async loadForTrack(track) {
      if (!track || !track.id) {
        this.currentTrackId = null;
        this.bundle = null;
        this.loading = false;
        this.activeIndex = -1;
        this.lastPositionMs = 0;
        this.offsetMs = 0;
        this.render();
        return;
      }
      if (this.currentTrackId === track.id && (this.bundle || this.loading)) return;
      this.lastPositionMs = 0;
      this.setLoading(track);
      try {
        const bundle = await RYTM.api.getLyrics(track.id, track.title, track.artist, track.duration_ms);
        if (this.currentTrackId !== track.id) return;
        this.bundle = bundle;
      } catch (_) {
        if (this.currentTrackId !== track.id) return;
        this.bundle = { track_id: track.id, synced: false, source: "none", lines: [], plain: null };
      }
      this.loading = false;
      this.render();
    }

    setLoading(track) {
      const id = track && track.id ? track.id : null;
      this.loading = Boolean(id);
      this.currentTrackId = id;
      this.bundle = null;
      this.activeIndex = -1;
      this.lastPositionMs = 0;
      this.offsetMs = id ? (this.offsetsByTrack.get(id) ?? 0) : 0;
      this.render();
    }

    setFontScale(value) {
      this.fontScale = clampScale(value);
      storeScale(this.fontScale);
      const scroller = this.container && this.container.querySelector(".lyrics-scroller");
      if (scroller) scroller.style.setProperty("--lyric-scale", String(this.fontScale));
    }

    setOffset(ms) {
      this.offsetMs = clampOffsetMs(ms);
      if (this.currentTrackId) {
        if (this.offsetMs === 0) this.offsetsByTrack.delete(this.currentTrackId);
        else this.offsetsByTrack.set(this.currentTrackId, this.offsetMs);
      }
      this.refreshHeader();
      if (!this.container || !this.bundle || !this.bundle.synced || !this.bundle.lines.length) return;
      const idx = this.recomputeActiveIndex(this.lastPositionMs);
      if (idx !== this.activeIndex) this.activeIndex = idx;
      this.syncActive(true);
    }

    setFocusMode(flag) {
      this.focusMode = Boolean(flag);
      storeFocus(this.focusMode);
      const scroller = this.container && this.container.querySelector(".lyrics-scroller");
      if (scroller) scroller.classList.toggle("lyrics-focus-on", this.focusMode);
      this.refreshHeader();
    }

    formatSourceLabel(rawSource) {
      const s = String(rawSource || "").trim();
      if (!s || s.toLowerCase() === "none") return "";
      const low = s.toLowerCase();
      if (low === "lrclib" || low.startsWith("lrclib:")) return "LRCLIB";
      if (low === "ytmusic" || low === "yt_music" || low === "youtube_music" || low === "youtube-music") return "YT Music";
      if (low === "lyrics.ovh" || low === "lyrics_ovh" || low === "lyricsovh") return "Lyrics.ovh";
      if (low.startsWith("youtube:captions")) {
        const isJa = RYTM.i18n?.getLocale?.() === "ja";
        const base = isJa ? "YouTube 字幕" : "YouTube Captions";
        const parts = s.split(":");
        const lang = parts[2] ? parts.slice(2).join(":") : "";
        return lang ? `${base} (${lang})` : base;
      }
      return s.toUpperCase();
    }

    formatOffset(ms) {
      const sign = ms > 0 ? "+" : "-";
      return `${sign}${(Math.abs(ms) / 1000).toFixed(2)}s`;
    }

    renderHeaderHtml({ headerLabel, isSynced, sourceLabel, isLoading }) {
      const t = (key, fallback) => {
        const translated = RYTM.i18n?.t?.(key);
        return translated && translated !== key ? translated : (fallback ?? key);
      };
      const offsetLabel = t("lyrics_offset");
      const ja = RYTM.i18n?.getLocale?.() === "ja";
      const offsetStep = OFFSET_STEP_MS / 1000;
      const smallerLabel = t("lyrics_font_decrease", ja ? "歌詞の文字を小さく" : "Decrease lyrics font size");
      const largerLabel = t("lyrics_font_increase", ja ? "歌詞の文字を大きく" : "Increase lyrics font size");
      const delayLabel = t("lyrics_delay", ja ? `歌詞を${offsetStep}秒遅らせる` : `Delay lyrics by ${offsetStep} seconds`);
      const advanceLabel = t("lyrics_advance", ja ? `歌詞を${offsetStep}秒早める` : `Advance lyrics by ${offsetStep} seconds`);
      const focusLabel = t("stage_lyrics_focus");
      const syncedLabel = t("lyrics_badge_synced", "SYNCED");
      const textLabel = t("lyrics_badge_text", "TEXT");
      const offsetBadge = this.offsetMs !== 0
        ? `<button class="chip lyric-ctl mono active" data-lyric-ctl="offset-reset" type="button" title="${escapeHtml(offsetLabel)}" aria-label="${escapeHtml(offsetLabel)}">${escapeHtml(this.formatOffset(this.offsetMs))}</button>`
        : "";
      const pills = isLoading
        ? ""
        : `<span class="tag-pill ${isSynced ? "accent" : ""}">${escapeHtml(isSynced ? syncedLabel : textLabel)}</span>
          ${sourceLabel ? `<span class="tag-pill">${escapeHtml(sourceLabel)}</span>` : ""}`;
      return `
        <div class="lyrics-header">
          <strong class="lyrics-header-title">${escapeHtml(headerLabel)}</strong>
          <div class="lyrics-header-actions">
            <button class="chip lyric-ctl" data-lyric-ctl="scale-down" type="button" aria-label="${escapeHtml(smallerLabel)}">A-</button>
            <button class="chip lyric-ctl" data-lyric-ctl="scale-up" type="button" aria-label="${escapeHtml(largerLabel)}">A+</button>
            <button class="chip lyric-ctl mono" data-lyric-ctl="offset-down" type="button" aria-label="${escapeHtml(delayLabel)}">-${offsetStep}s</button>
            <button class="chip lyric-ctl mono" data-lyric-ctl="offset-up" type="button" aria-label="${escapeHtml(advanceLabel)}">+${offsetStep}s</button>
            ${offsetBadge}
            <button class="chip lyric-ctl ${this.focusMode ? "active" : ""}" data-lyric-ctl="focus" type="button" aria-pressed="${this.focusMode ? "true" : "false"}">${escapeHtml(focusLabel)}</button>
            ${pills}
          </div>
        </div>
      `;
    }

    refreshHeader() {
      if (!this.container) return;
      const header = this.container.querySelector(".lyrics-header");
      if (!header) return;
      const b = this.bundle;
      const isLoading = this.loading && !b;
      const isSynced = Boolean(b && b.synced && Array.isArray(b.lines) && b.lines.length > 0);
      const sourceLabel = this.formatSourceLabel(b && b.source);
      const headerLabel = isLoading
        ? RYTM.i18n.t("lyrics_loading")
        : (isSynced ? RYTM.i18n.t("lyrics_title") : RYTM.i18n.t("lyrics_unsynced"));
      const holder = document.createElement("div");
      holder.innerHTML = this.renderHeaderHtml({ headerLabel, isSynced, sourceLabel, isLoading }).trim();
      const fresh = holder.firstElementChild;
      if (fresh) {
        header.replaceWith(fresh);
        this.bindHeaderEvents();
      }
    }

    bindHeaderEvents() {
      const header = this.container.querySelector(".lyrics-header");
      if (!header) return;
      header.querySelectorAll("[data-lyric-ctl]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const action = btn.dataset.lyricCtl;
          if (action === "scale-down") this.setFontScale(this.fontScale - SCALE_STEP);
          else if (action === "scale-up") this.setFontScale(this.fontScale + SCALE_STEP);
          else if (action === "offset-down") this.setOffset(this.offsetMs - OFFSET_STEP_MS);
          else if (action === "offset-up") this.setOffset(this.offsetMs + OFFSET_STEP_MS);
          else if (action === "offset-reset") this.setOffset(0);
          else if (action === "focus") {
            this.setFocusMode(!this.focusMode);
            if (typeof this.onToggleFocus === "function") this.onToggleFocus(this.focusMode);
          }
        });
      });
    }

    recomputeActiveIndex(positionMs) {
      const lines = this.bundle && this.bundle.synced && Array.isArray(this.bundle.lines) ? this.bundle.lines : null;
      if (!lines || !lines.length) return -1;
      const effective = Number(positionMs) + this.offsetMs;
      if (!Number.isFinite(effective)) return -1;
      let idx = -1;
      for (let i = 0; i < lines.length; i++) {
        if (effective >= lines[i].time_ms) idx = i;
        else break;
      }
      return idx;
    }

    render() {
      if (!this.container) return;
      ensureStageStyle();
      const t = RYTM.i18n.t;
      const b = this.bundle;
      const isLoading = this.loading && !b;
      const isSynced = Boolean(b && b.synced && Array.isArray(b.lines) && b.lines.length > 0);
      const hasPlain = Boolean(b && b.plain && b.plain.trim().length > 0);

      const headerLabel = isLoading ? t("lyrics_loading") : (isSynced ? t("lyrics_title") : t("lyrics_unsynced"));
      const sourceLabel = this.formatSourceLabel(b && b.source);

      this.container.innerHTML = `
        ${this.renderHeaderHtml({ headerLabel, isSynced, sourceLabel, isLoading })}
        <div class="lyrics-scroller" id="lyricsScrollerEl"></div>
      `;

      const scroller = this.container.querySelector("#lyricsScrollerEl");
      scroller.style.setProperty("--lyric-scale", String(this.fontScale));
      if (this.focusMode) scroller.classList.add("lyrics-focus-on");
      scroller.addEventListener("wheel", () => {
        this.userScrollUntil = Date.now() + 4200;
      }, { passive: true });

      if (isLoading) {
        const loading = document.createElement("div");
        loading.className = "section-sub lyrics-loading";
        loading.style.padding = "28px 6px";
        loading.textContent = t("lyrics_loading");
        scroller.appendChild(loading);
      } else if (isSynced) {
        b.lines.forEach((line, idx) => {
          const item = document.createElement("button");
          item.type = "button";
          item.className = "lyric-item";
          item.dataset.index = String(idx);
          item.innerHTML = `${escapeHtml(line.text || "♪")}${line.translation ? `<span class="lyric-translation">${escapeHtml(line.translation)}</span>` : ""}`;
          item.addEventListener("click", () => {
            if (typeof this.onSeek === "function") {
              const target = Math.max(0, (line.time_ms || 0) - this.offsetMs);
              this.onSeek(target);
            }
          });
          scroller.appendChild(item);
        });
      } else if (hasPlain) {
        const pre = document.createElement("div");
        pre.className = "lyrics-plain selectable";
        pre.textContent = b.plain;
        scroller.appendChild(pre);
      } else {
        const empty = document.createElement("div");
        empty.className = "section-sub";
        empty.style.padding = "28px 6px";
        empty.textContent = this.currentTrackId ? t("lyrics_empty") : t("lyrics_idle");
        scroller.appendChild(empty);
      }

      this.bindHeaderEvents();

      if (isSynced) {
        const idx = this.recomputeActiveIndex(this.lastPositionMs);
        if (idx !== this.activeIndex) this.activeIndex = idx;
      }
      this.syncActive(true);
    }

    syncActive(instant) {
      if (!this.container) return;
      const scroller = this.container.querySelector("#lyricsScrollerEl");
      if (!scroller) return;
      const nodes = scroller.querySelectorAll(".lyric-item");
      nodes.forEach((el, i) => {
        el.classList.toggle("active", i === this.activeIndex);
        el.classList.toggle("past", this.activeIndex >= 0 && i < this.activeIndex);
      });

      const scrollBehavior = (instant || window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches)
        ? "instant"
        : "smooth";

      if (this.activeIndex < 0) {
        if (scroller.scrollTop > 2) {
          try {
            scroller.scrollTo({ top: 0, behavior: scrollBehavior });
          } catch (_) {
            scroller.scrollTop = 0;
          }
        }
        return;
      }

      const target = nodes[this.activeIndex];
      if (!target || Date.now() <= this.userScrollUntil) return;
      const scrollerTop = scroller.getBoundingClientRect().top;
      const targetTop = target.getBoundingClientRect().top - scrollerTop + scroller.scrollTop;
      const scrollTop = Math.max(0, targetTop - scroller.clientHeight * 0.36);
      try {
        scroller.scrollTo({ top: scrollTop, behavior: scrollBehavior });
      } catch (_) {
        scroller.scrollTop = scrollTop;
      }
    }

    updateTime(positionMs) {
      const pos = Number(positionMs);
      if (Number.isFinite(pos)) this.lastPositionMs = pos;
      if (!this.container || !this.bundle || !this.bundle.synced || !this.bundle.lines.length) return;
      const idx = this.recomputeActiveIndex(pos);
      if (idx === this.activeIndex) return;
      this.activeIndex = idx;
      this.syncActive(false);
    }
  }

  RYTM.lyrics = new LyricsStage();
})();
