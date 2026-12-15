(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const SCALE_STORAGE_KEY = "rytm_lyrics_scale";
  const FOCUS_STORAGE_KEY = "rytm_lyrics_focus";
  const SCALE_MIN = 0.85;
  const SCALE_MAX = 1.55;
  const SCALE_STEP = 0.1;
  const OFFSET_LIMIT_MS = 30000;
  const OFFSET_STEP_MS = 100;
  const OFFSET_SHIFT_STEP_MS = 500;
  const OFFSET_PREVIEW_PREFIX = "rytm_preview_lyrics_offset:";
  const FOLLOW_ANCHOR = 0.36;
  // The share of the list's height where a line reads comfortably. Keyboard focus is kept inside it,
  // and with reduced motion the list only jumps once the current line leaves it.
  const READING_BAND = [0.08, 0.8];
  const REJOIN_SLACK_PX = 12;
  const GESTURE_HOLD_MS = 1200;
  const POINTER_HOLD_MS = 4200;
  const SCROLL_TAIL_MS = 400;
  const SEEK_SETTLE_MS = 350;
  // Scroll events inside this window after our own scrollTo are not the user's.
  const OWN_SCROLL_MS = { smooth: 1000, instant: 150 };
  const VALID_SECTION_KINDS = new Set(["intro", "verse", "chorus", "drop", "bridge", "outro"]);
  const SECTION_FALLBACK_EN = {
    intro: "Intro",
    verse: "Verse",
    chorus: "Chorus",
    drop: "Drop",
    bridge: "Bridge",
    outro: "Outro"
  };
  const SECTION_FALLBACK_JA = {
    intro: "イントロ",
    verse: "Aメロ",
    chorus: "サビ",
    drop: "ドロップ",
    bridge: "ブリッジ",
    outro: "アウトロ"
  };

  function getSharedWaveformCache() {
    if (!(RYTM._waveformMapCache instanceof Map)) {
      RYTM._waveformMapCache = new Map();
    }
    return RYTM._waveformMapCache;
  }

  function getSharedWaveformEpochCache() {
    if (!(RYTM._waveformEpochCache instanceof Map)) {
      RYTM._waveformEpochCache = new Map();
    }
    return RYTM._waveformEpochCache;
  }

  function normalizePlaybackEpoch(raw) {
    if (typeof raw !== "string") return null;
    const trimmed = raw.trim();
    return trimmed ? trimmed : null;
  }

  function splitPlaybackEpochNumber(epoch) {
    let idx = epoch.length;
    while (idx > 0) {
      const code = epoch.charCodeAt(idx - 1);
      if (code < 48 || code > 57) break;
      idx--;
    }
    if (idx >= epoch.length) return null;
    const num = Number(epoch.slice(idx));
    if (!Number.isFinite(num)) return null;
    return { prefix: epoch.slice(0, idx), num };
  }

  function isPlaybackEpochOlder(candidate, current) {
    if (!candidate || !current || candidate === current) return false;
    const candParts = splitPlaybackEpochNumber(candidate);
    const curParts = splitPlaybackEpochNumber(current);
    if (candParts && curParts && candParts.prefix === curParts.prefix) {
      return candParts.num < curParts.num;
    }
    return false;
  }

  function shouldAcceptWaveformMap(currentMap, currentEpoch, incomingMap, incomingEpoch) {
    if (!currentMap || typeof currentMap !== "object") return true;
    const curComplete = currentMap.is_complete === true;
    const nextComplete = incomingMap.is_complete === true;
    if (curComplete && !nextComplete) return false;

    const curEpoch = normalizePlaybackEpoch(currentEpoch);
    const nextEpoch = normalizePlaybackEpoch(incomingEpoch);
    if (nextEpoch && curEpoch && isPlaybackEpochOlder(nextEpoch, curEpoch)) return false;

    const curVersion = Number(currentMap.version) || 1;
    const nextVersion = Number(incomingMap.version) || 1;
    if (nextVersion !== curVersion) return nextVersion > curVersion;
    if (nextEpoch && nextEpoch !== curEpoch) return true;

    if (!curComplete && nextComplete) return true;

    const curRev = Number.isFinite(Number(currentMap.revision))
      ? Math.max(0, Math.floor(Number(currentMap.revision)))
      : 0;
    const nextRev = Number.isFinite(Number(incomingMap.revision))
      ? Math.max(0, Math.floor(Number(incomingMap.revision)))
      : 0;
    if (nextRev < curRev) return false;
    if (nextRev === curRev) {
      const prevCov = Number(currentMap.covered_ms) || 0;
      const nextCov = Number(incomingMap.covered_ms) || 0;
      if (nextCov <= prevCov) return false;
    }
    return true;
  }

  function rememberSharedWaveform(trackId, map, playbackEpoch = null) {
    if (!trackId || !map || typeof map !== "object") return false;
    const cache = getSharedWaveformCache();
    const epochCache = getSharedWaveformEpochCache();
    const incomingEpoch = normalizePlaybackEpoch(
      playbackEpoch ?? map.playback_epoch ?? map.playbackEpoch ?? null
    );
    const existing = cache.get(trackId) || null;
    const existingEpoch = epochCache.get(trackId) || null;
    if (existing && !shouldAcceptWaveformMap(existing, existingEpoch, map, incomingEpoch)) {
      return false;
    }
    const effectiveEpoch = incomingEpoch ?? existingEpoch;
    cache.delete(trackId);
    cache.set(trackId, map);
    epochCache.delete(trackId);
    if (effectiveEpoch) epochCache.set(trackId, effectiveEpoch);
    while (cache.size > 12) {
      const oldest = cache.keys().next().value;
      if (oldest === undefined) break;
      cache.delete(oldest);
      epochCache.delete(oldest);
    }
    return true;
  }

  function normalizeSectionKind(raw) {
    const k = String(raw || "").trim().toLowerCase();
    return VALID_SECTION_KINDS.has(k) ? k : "";
  }

  function formatSectionLabel(kind, customLabel) {
    const cleanCustom = typeof customLabel === "string" ? customLabel.trim() : "";
    if (cleanCustom) return cleanCustom;
    const norm = normalizeSectionKind(kind);
    if (!norm) return "";
    const i18nKey = `waveform_sec_${norm}`;
    const translated = RYTM.i18n?.t?.(i18nKey);
    if (translated && translated !== i18nKey) return String(translated);
    const isJa = RYTM.i18n?.getLocale?.() === "ja";
    return (isJa ? SECTION_FALLBACK_JA[norm] : SECTION_FALLBACK_EN[norm]) || SECTION_FALLBACK_EN[norm] || "";
  }

  let reducedMotionQuery;
  function isReducedMotionActive() {
    if (reducedMotionQuery === undefined) {
      reducedMotionQuery = window.matchMedia?.("(prefers-reduced-motion: reduce)") ?? null;
    }
    return Boolean(reducedMotionQuery?.matches);
  }

  function readActiveWaveformFxMode(sourceObj) {
    const direct = sourceObj && (sourceObj.fxMode || sourceObj.fx_mode || sourceObj.mode);
    const attr =
      document.body?.getAttribute?.("data-waveform-fx")
      || document.getElementById("appShell")?.getAttribute?.("data-waveform-fx")
      || document.documentElement?.getAttribute?.("data-waveform-fx")
      || "";
    const raw = String(direct || attr || "dynamic").trim().toLowerCase();
    return raw === "off" || raw === "subtle" ? raw : "dynamic";
  }

  function extractMapCandidate(source, expectedTrackId) {
    if (!source || typeof source !== "object") return null;
    const srcTrackId = source.trackId ?? source.track_id ?? source.currentTrackId ?? null;
    if (expectedTrackId && srcTrackId && String(srcTrackId) !== String(expectedTrackId)) {
      return null;
    }
    const candidate = (source.map && typeof source.map === "object")
      ? source.map
      : ((source.waveform && typeof source.waveform === "object") ? source.waveform : source);
    if (
      Array.isArray(candidate.sections)
      || Array.isArray(candidate.peaks)
      || Array.isArray(candidate.bins)
    ) {
      return candidate;
    }
    return null;
  }

  function findSectionAt(sections, posMs) {
    if (!Array.isArray(sections) || !Number.isFinite(posMs) || posMs < 0) return null;
    for (let i = 0; i < sections.length; i++) {
      const sec = sections[i];
      if (!sec || typeof sec !== "object" || sec.start_ms == null || sec.end_ms == null) continue;
      const start = Number(sec.start_ms);
      const end = Number(sec.end_ms);
      if (Number.isFinite(start) && Number.isFinite(end) && posMs >= start && posMs < end) {
        return sec;
      }
    }
    return null;
  }

  function sampleMapEnergy(map, posMs) {
    if (!map || !Number.isFinite(posMs) || posMs < 0) return null;
    const peaks = Array.isArray(map.peaks) ? map.peaks : (Array.isArray(map.bins) ? map.bins : null);
    if (!peaks || !peaks.length) return null;
    const dur = Number(map.duration_ms) || 0;
    const binWidth = Number(map.bin_width_ms) || 0;
    let idx = -1;
    if (dur > 0) {
      idx = Math.floor(clamp(posMs / dur, 0, 1) * peaks.length);
    } else if (binWidth > 0) {
      idx = Math.floor(posMs / binWidth);
    }
    if (idx < 0) return null;
    idx = Math.max(0, Math.min(peaks.length - 1, idx));
    const rawPeak = Number(peaks[idx]);
    if (!Number.isFinite(rawPeak)) return null;
    const peakNorm = rawPeak > 1.001 ? clamp(rawPeak / 255, 0, 1) : clamp(rawPeak, 0, 1);
    const vocalArr = Array.isArray(map.vocal) ? map.vocal : null;
    if (vocalArr && vocalArr.length > idx) {
      const rawVocal = Number(vocalArr[idx]);
      if (Number.isFinite(rawVocal)) {
        const vocalNorm = rawVocal > 1.001 ? clamp(rawVocal / 255, 0, 1) : clamp(rawVocal, 0, 1);
        return clamp(peakNorm * 0.72 + vocalNorm * 0.28, 0, 1);
      }
    }
    return peakNorm;
  }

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
    return Math.min(OFFSET_LIMIT_MS, Math.max(-OFFSET_LIMIT_MS, Number.isFinite(n) ? Math.round(n) : 0));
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

  function localized(key, en, ja) {
    const translated = RYTM.i18n?.t?.(key);
    if (translated && translated !== key) return translated;
    return RYTM.i18n?.getLocale?.() === "ja" ? ja : en;
  }

  // Where a row sits in the list's viewport, and the scroll position that puts it on the anchor.
  function followGeometry(scroller, row) {
    const height = scroller.clientHeight;
    const rect = row.getBoundingClientRect();
    const top = rect.top - scroller.getBoundingClientRect().top;
    const limit = Number.isFinite(scroller.scrollHeight) ? Math.max(0, scroller.scrollHeight - height) : Infinity;
    return {
      height,
      top,
      bottom: top + (rect.height || 0),
      limit,
      target: clamp(scroller.scrollTop + top - height * FOLLOW_ANCHOR, 0, limit)
    };
  }

  function lyricSegments(line, nextStart) {
    const text = line.text || "♪";
    const end = line.end_ms > line.time_ms ? line.end_ms : nextStart;
    const timed = [];
    let cursor = 0;
    for (const [i, word] of (line.words || []).entries()) {
      const token = word.text.trim();
      const at = text.indexOf(token, cursor);
      if (!token || at < 0 || /[^\s\p{P}]/u.test(text.slice(cursor, at))) break;
      const start = word.start_ms;
      const until = word.end_ms ?? line.words[i + 1]?.start_ms ?? Math.min(end ?? Infinity, start + 1500);
      cursor = at + token.length;
      timed.push({ endIndex: cursor, start, end: Math.max(start + 1, until) });
    }
    if (timed.length && !/[^\s\p{P}]/u.test(text.slice(cursor))) {
      timed.at(-1).endIndex = text.length;
      return timed;
    }
    const estimatedMs = clamp(Array.from(text.replace(/\s/g, "")).length * 280, 2400, 7200);
    const lineEnd = line.end_ms > line.time_ms ? line.end_ms
      : Math.min(end ?? Infinity, line.time_ms + estimatedMs);
    return [{ endIndex: text.length, start: line.time_ms, end: Math.max(line.time_ms + 1, lineEnd),
      curve: line.vocal_curve_ms }];
  }

  function segmentProgress(segment, clock) {
    const elapsed = clock - segment.start;
    const curve = segment.curve;
    if (!curve || curve.length < 2) return clamp(elapsed / (segment.end - segment.start), 0, 1);
    if (elapsed <= curve[0]) return 0;
    for (let i = 1; i < curve.length; i++) {
      if (elapsed <= curve[i]) {
        const fraction = (elapsed - curve[i - 1]) / Math.max(1, curve[i] - curve[i - 1]);
        return (i - 1 + fraction) / (curve.length - 1);
      }
    }
    return 1;
  }

  let stageStyleEl = null;
  function ensureStageStyle() {
    if (stageStyleEl && stageStyleEl.isConnected) return;
    stageStyleEl = document.createElement("style");
    stageStyleEl.id = "rytmLyricsStyle";
    stageStyleEl.textContent = `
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
      this.toast = null;
      this.fontScale = loadStoredScale();
      this.offsetMs = 0;
      this.offsetLoad = null;
      this.offsetWrites = new Map();
      this.focusMode = loadStoredFocus();
      this.loading = false;
      this.lastPositionMs = 0;
      this.waveformContextOverride = null;
      this.waveformMap = null;
      this.waveformTrackId = null;
      this.waveformEpoch = null;
      this.waveformFetchSeq = 0;
      this.unsubWaveformApi = null;
      this.unsubLocale = null;
      this.lastSectionRenderKey = "";
      this.lastEnergyTier = "none";
      this.lastClimaxFlag = false;
      this.energizedLineEl = null;
      this.lineSegments = [];
      this.lineEls = [];
      // "live" keeps the current line on the anchor; "reading" leaves the list where the user put it.
      this.follow = "live";
      this.alignPending = false;
      this.ownScrollUntil = 0;
      this.tabStopEl = null;
      this.returnBtn = null;
      this.resizeObserver = null;
    }

    applyWaveformMap(trackId, rawMap, playbackEpoch = null) {
      if (!trackId || !rawMap || typeof rawMap !== "object") return false;
      if (
        !Array.isArray(rawMap.sections)
        && !Array.isArray(rawMap.peaks)
        && !Array.isArray(rawMap.bins)
      ) {
        return false;
      }
      const incomingEpoch = normalizePlaybackEpoch(
        playbackEpoch ?? rawMap.playback_epoch ?? rawMap.playbackEpoch ?? null
      );
      rememberSharedWaveform(trackId, rawMap, incomingEpoch);
      if (trackId !== this.currentTrackId) return false;
      if (this.waveformTrackId === trackId && this.waveformMap) {
        if (!shouldAcceptWaveformMap(this.waveformMap, this.waveformEpoch, rawMap, incomingEpoch)) {
          return false;
        }
      }
      const prevEpoch = this.waveformTrackId === trackId ? this.waveformEpoch : null;
      this.waveformMap = rawMap;
      this.waveformTrackId = trackId;
      this.waveformEpoch = incomingEpoch ?? prevEpoch;
      this.syncWaveformUi(this.lastPositionMs);
      return true;
    }

    ensureWaveformListeners() {
      if (!this.unsubWaveformApi && typeof RYTM.api?.on === "function") {
        try {
          this.unsubWaveformApi = RYTM.api.on("waveform_updated", (payload) => {
            if (!payload || typeof payload !== "object") return;
            const trackId = typeof payload.track_id === "string" ? payload.track_id : null;
            const map = payload.map && typeof payload.map === "object" ? payload.map : null;
            if (!trackId || !map) return;
            const epoch = payload.playback_epoch ?? payload.playbackEpoch ?? null;
            this.applyWaveformMap(trackId, map, epoch);
          });
        } catch (_) {}
      }
      if (!this.unsubLocale && typeof RYTM.i18n?.onChange === "function") {
        try {
          this.unsubLocale = RYTM.i18n.onChange(() => {
            this.lastSectionRenderKey = "";
            this.syncWaveformUi(this.lastPositionMs);
            this.labelReturnControl();
          });
        } catch (_) {}
      }
    }

    loadWaveformForTrack(trackId) {
      this.ensureWaveformListeners();
      if (!trackId) {
        this.waveformMap = null;
        this.waveformTrackId = null;
        this.waveformEpoch = null;
        this.waveformFetchSeq++;
        return;
      }
      if (this.waveformTrackId !== trackId) {
        this.waveformMap = null;
        this.waveformTrackId = trackId;
        this.waveformEpoch = null;
      }
      const cached = getSharedWaveformCache().get(trackId) || null;
      if (cached) {
        this.applyWaveformMap(trackId, cached, getSharedWaveformEpochCache().get(trackId) || null);
      }
      const sharedState = typeof window !== "undefined" ? window.__rytmWaveformState : null;
      const sharedMap = extractMapCandidate(sharedState, trackId);
      if (sharedMap) {
        const sharedEpoch = sharedState && (sharedState.playback_epoch ?? sharedState.playbackEpoch ?? null);
        this.applyWaveformMap(trackId, sharedMap, sharedEpoch);
        return;
      }
      if (typeof RYTM.api?.getTrackWaveform !== "function") return;
      const seq = ++this.waveformFetchSeq;
      Promise.resolve()
        .then(() => RYTM.api.getTrackWaveform(trackId))
        .then((res) => {
          if (seq !== this.waveformFetchSeq || this.currentTrackId !== trackId) return;
          const map = res && res.map && typeof res.map === "object" ? res.map : res;
          const epoch = res && typeof res === "object" ? (res.playback_epoch ?? res.playbackEpoch ?? null) : null;
          if (map && typeof map === "object") {
            this.applyWaveformMap(trackId, map, epoch);
          }
        })
        .catch(() => {});
    }

    setWaveformContext(context = null) {
      this.waveformContextOverride = context && typeof context === "object" ? context : null;
      const map = extractMapCandidate(this.waveformContextOverride, this.currentTrackId);
      if (map && this.currentTrackId) {
        const epoch = this.waveformContextOverride
          && (this.waveformContextOverride.playback_epoch ?? this.waveformContextOverride.playbackEpoch ?? null);
        this.applyWaveformMap(this.currentTrackId, map, epoch);
      }
      this.syncWaveformUi(this.lastPositionMs, this.waveformContextOverride);
    }

    mount(container, { onSeek, onToggleFocus, focusMode, toast } = {}) {
      this.container = container;
      this.ensureWaveformListeners();
      if (typeof onSeek === "function") this.onSeek = onSeek;
      if (typeof onToggleFocus === "function") this.onToggleFocus = onToggleFocus;
      if (typeof toast === "function") this.toast = toast;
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
        this.offsetLoad = null;
        this.waveformContextOverride = null;
        this.loadWaveformForTrack(null);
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
      const trackChanged = id !== this.currentTrackId;
      this.loading = Boolean(id);
      this.currentTrackId = id;
      this.bundle = null;
      this.activeIndex = -1;
      this.lastPositionMs = 0;
      if (trackChanged) {
        this.offsetMs = 0;
        this.waveformContextOverride = null;
        this.lastSectionRenderKey = "";
        this.lastEnergyTier = "none";
        this.lastClimaxFlag = false;
      }
      this.loadWaveformForTrack(id);
      if (id) this.loadOffset(id);
      else this.offsetLoad = null;
      this.render();
    }

    setFontScale(value) {
      this.fontScale = clampScale(value);
      storeScale(this.fontScale);
      const scroller = this.container && this.container.querySelector(".lyrics-scroller");
      if (scroller) scroller.style.setProperty("--lyric-scale", String(this.fontScale));
      if (this.follow === "live") this.followActiveLine({ instant: true });
    }

    async loadOffset(id) {
      const load = {};
      this.offsetLoad = load;
      const path = `/api/lyrics/${encodeURIComponent(id)}/offset`;
      try {
        await this.offsetWrites.get(id);
        if (this.offsetLoad !== load) return;
        const saved = RYTM.api.previewMode
          ? localStorage.getItem(OFFSET_PREVIEW_PREFIX + id)
          : (await RYTM.api.request("GET", path)).offset_ms;
        if (this.offsetLoad === load && this.currentTrackId === id) {
          this.offsetLoad = null;
          this.applyOffset(clampOffsetMs(saved));
        }
      } catch (_) {
        if (this.offsetLoad === load && this.currentTrackId === id) {
          this.offsetLoad = null;
          this.refreshHeader();
          this.toast?.("error", RYTM.i18n.t("lyrics_offset_load_failed"));
        }
      }
    }

    setOffset(ms) {
      const id = this.currentTrackId;
      if (!id) return;
      this.offsetLoad = null;
      const offset = clampOffsetMs(ms);
      this.applyOffset(offset);
      const write = Promise.resolve(this.offsetWrites.get(id))
        .then(() => {
          if (RYTM.api.previewMode) {
            if (offset) localStorage.setItem(OFFSET_PREVIEW_PREFIX + id, String(offset));
            else localStorage.removeItem(OFFSET_PREVIEW_PREFIX + id);
            return;
          }
          return RYTM.api.request("PUT", `/api/lyrics/${encodeURIComponent(id)}/offset`, { offset_ms: offset });
        })
        .catch(() => {
          if (this.offsetWrites.get(id) === write) {
            this.toast?.("error", RYTM.i18n.t("lyrics_offset_save_failed"));
          }
        })
        .finally(() => {
          if (this.offsetWrites.get(id) === write) this.offsetWrites.delete(id);
        });
      this.offsetWrites.set(id, write);
      return write;
    }

    applyOffset(offset) {
      const changed = this.offsetMs !== offset;
      this.offsetMs = offset;
      this.refreshHeader();
      if (!changed || !this.container || !this.bundle || !this.bundle.synced || !this.bundle.lines.length) return;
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
      return `${sign}${(Math.abs(ms) / 1000).toFixed(ms % OFFSET_STEP_MS === 0 ? 1 : 3)}s`;
    }

    renderHeaderHtml({ headerLabel, isSynced, sourceLabel, isLoading }) {
      const t = (key, fallback) => {
        const translated = RYTM.i18n?.t?.(key);
        return translated && translated !== key ? translated : (fallback ?? key);
      };
      const ja = RYTM.i18n?.getLocale?.() === "ja";
      const offsetStep = OFFSET_STEP_MS / 1000;
      const smallerLabel = t("lyrics_font_decrease", ja ? "歌詞の文字を小さく" : "Decrease lyrics font size");
      const largerLabel = t("lyrics_font_increase", ja ? "歌詞の文字を大きく" : "Increase lyrics font size");
      const delayLabel = t("lyrics_delay");
      const advanceLabel = t("lyrics_advance");
      const focusLabel = t("stage_lyrics_focus");
      const syncedLabel = t("lyrics_badge_synced", "SYNCED");
      const textLabel = t("lyrics_badge_text", "TEXT");
      const offset = this.formatOffset(this.offsetMs);
      const resetLabel = RYTM.i18n.t("lyrics_reset_offset", { offset });
      const offsetEnabled = isSynced && !this.offsetLoad;
      const offsetBadge = offsetEnabled && this.offsetMs !== 0
        ? `<button class="chip lyric-ctl mono active" data-lyric-ctl="offset-reset" type="button" title="${escapeHtml(resetLabel)}" aria-label="${escapeHtml(resetLabel)}">${escapeHtml(offset)}</button>`
        : "";
      const pills = isLoading
        ? ""
        : `<span class="tag-pill ${isSynced ? "accent" : ""}">${escapeHtml(isSynced ? syncedLabel : textLabel)}</span>
          ${sourceLabel ? `<span class="tag-pill">${escapeHtml(sourceLabel)}</span>` : ""}`;
      return `
        <div class="lyrics-header">
          <strong class="lyrics-header-title" id="lyricsHeaderTitle">${escapeHtml(headerLabel)}</strong>
          <div class="lyrics-header-actions">
            <button class="chip lyric-ctl" data-lyric-ctl="scale-down" type="button" aria-label="${escapeHtml(smallerLabel)}">A-</button>
            <button class="chip lyric-ctl" data-lyric-ctl="scale-up" type="button" aria-label="${escapeHtml(largerLabel)}">A+</button>
            <button class="chip lyric-ctl mono" data-lyric-ctl="offset-down" type="button" title="${escapeHtml(delayLabel)}" aria-label="${escapeHtml(delayLabel)}" ${offsetEnabled ? "" : "disabled"}>-${offsetStep}s</button>
            <button class="chip lyric-ctl mono" data-lyric-ctl="offset-up" type="button" title="${escapeHtml(advanceLabel)}" aria-label="${escapeHtml(advanceLabel)}" ${offsetEnabled ? "" : "disabled"}>+${offsetStep}s</button>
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
        const active = header.contains(document.activeElement) ? document.activeElement.dataset.lyricCtl : null;
        header.replaceWith(fresh);
        this.bindHeaderEvents();
        if (active) {
          (fresh.querySelector(`[data-lyric-ctl="${active}"]`) || fresh.querySelector('[data-lyric-ctl="offset-up"]'))?.focus();
        }
        this.lastSectionRenderKey = "";
        this.syncWaveformUi(this.lastPositionMs);
      }
    }

    bindHeaderEvents() {
      const header = this.container.querySelector(".lyrics-header");
      if (!header) return;
      header.querySelectorAll("[data-lyric-ctl]").forEach((btn) => {
        btn.addEventListener("click", (e) => {
          const action = btn.dataset.lyricCtl;
          const step = e.shiftKey ? OFFSET_SHIFT_STEP_MS : OFFSET_STEP_MS;
          if (action === "scale-down") this.setFontScale(this.fontScale - SCALE_STEP);
          else if (action === "scale-up") this.setFontScale(this.fontScale + SCALE_STEP);
          else if (action === "offset-down") this.setOffset(this.offsetMs - step);
          else if (action === "offset-up") this.setOffset(this.offsetMs + step);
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

      this.resizeObserver?.disconnect();
      this.resizeObserver = null;
      this.container.classList?.add("lyrics-host");
      this.container.innerHTML = `
        ${this.renderHeaderHtml({ headerLabel, isSynced, sourceLabel, isLoading })}
        <div class="lyrics-scroller" id="lyricsScrollerEl"></div>
        <button class="lyrics-return" data-lyric-return type="button" aria-keyshortcuts="Escape" hidden></button>
      `;

      const scroller = this.container.querySelector("#lyricsScrollerEl");
      this.returnBtn = this.container.querySelector("[data-lyric-return]");
      this.lineSegments = [];
      this.lineEls = [];
      this.tabStopEl = null;
      this.follow = "live";
      this.alignPending = false;
      this.userScrollUntil = 0;
      this.ownScrollUntil = 0;
      scroller.style.setProperty("--lyric-scale", String(this.fontScale));
      if (this.focusMode) scroller.classList.add("lyrics-focus-on");
      this.bindListEvents(scroller);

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
          item.tabIndex = -1;
          item.dataset.index = String(idx);
          const text = line.text || "♪";
          const main = document.createElement("span");
          main.className = "lyric-text";
          main.dir = "auto";
          let cursor = 0;
          this.lineSegments[idx] = lyricSegments(line, b.lines[idx + 1]?.time_ms).map((segment) => {
            const el = document.createElement("span");
            el.className = "lyric-segment";
            el.textContent = text.slice(cursor, segment.endIndex);
            cursor = segment.endIndex;
            main.appendChild(el);
            return { ...segment, el, progress: 0 };
          });
          item.appendChild(main);
          if (line.translation) {
            const translation = document.createElement("span");
            translation.className = "lyric-translation";
            translation.textContent = line.translation;
            item.appendChild(translation);
          }
          item.addEventListener("click", () => {
            if (typeof this.onSeek === "function") {
              const target = Math.max(0, (line.time_ms || 0) - this.offsetMs);
              this.onSeek(target);
            }
            this.setFollow("live");
            this.userScrollUntil = Date.now() + SEEK_SETTLE_MS;
            this.alignPending = true;
          });
          scroller.appendChild(item);
          this.lineEls.push(item);
        });
        scroller.classList.add("lyrics-synced");
        scroller.setAttribute("role", "group");
        scroller.setAttribute("aria-labelledby", "lyricsHeaderTitle");
        this.watchListSize(scroller);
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
      this.labelReturnControl();

      if (isSynced) {
        const idx = this.recomputeActiveIndex(this.lastPositionMs);
        if (idx !== this.activeIndex) this.activeIndex = idx;
      }
      this.lastSectionRenderKey = "";
      this.energizedLineEl = null;
      this.syncActive(true);
      this.syncWaveformUi(this.lastPositionMs);
    }

    ensureSectionPill() {
      if (!this.container) return null;
      const actions = this.container.querySelector(".lyrics-header-actions");
      if (!actions) return null;
      let pill = actions.querySelector("[data-lyric-section-pill]");
      if (!pill) {
        pill = document.createElement("span");
        pill.className = "tag-pill lyrics-section-pill hidden";
        pill.dataset.lyricSectionPill = "1";
        pill.setAttribute("role", "status");
        pill.setAttribute("aria-live", "polite");
        pill.hidden = true;
        actions.prepend(pill);
      }
      return pill;
    }

    resolveWaveformContext(positionMs, explicitCtx = null) {
      let globalState = null;
      try {
        globalState = window.__rytmWaveformState || null;
      } catch (_) {}
      const source = (explicitCtx && typeof explicitCtx === "object")
        ? explicitCtx
        : ((this.waveformContextOverride && typeof this.waveformContextOverride === "object")
          ? this.waveformContextOverride
          : (globalState && typeof globalState === "object" ? globalState : null));

      const trackId = this.currentTrackId;
      if (source) {
        const sourceTrackId = source.trackId ?? source.track_id ?? source.currentTrackId ?? null;
        if (trackId && sourceTrackId && String(sourceTrackId) !== String(trackId)) {
          return { sectionKind: "", sectionLabel: "", energyTier: "none", isClimax: false };
        }
      }

      const sourceMap = extractMapCandidate(source, trackId);
      const ownMap = this.waveformTrackId && (!trackId || this.waveformTrackId === trackId)
        ? this.waveformMap
        : null;
      const sourceEpoch = source
        && (source.playback_epoch ?? source.playbackEpoch ?? sourceMap?.playback_epoch ?? sourceMap?.playbackEpoch ?? null);
      const map = (sourceMap && ownMap && sourceMap !== ownMap)
        ? (shouldAcceptWaveformMap(ownMap, this.waveformEpoch, sourceMap, sourceEpoch) ? sourceMap : ownMap)
        : (sourceMap || ownMap);

      const pos = Number.isFinite(Number(positionMs)) ? Math.max(0, Number(positionMs)) : 0;
      let sectionKind = "";
      let customLabel = "";
      let activeSecObj = null;

      if (source) {
        const rawSec = source.activeSection ?? source.section ?? null;
        if (typeof rawSec === "string") {
          sectionKind = normalizeSectionKind(rawSec);
          if (!sectionKind) customLabel = rawSec.trim();
        } else if (rawSec && typeof rawSec === "object") {
          const inBounds = (
            (!Number.isFinite(Number(rawSec.start_ms)) || pos >= Number(rawSec.start_ms))
            && (!Number.isFinite(Number(rawSec.end_ms)) || pos < Number(rawSec.end_ms))
          );
          if (inBounds) {
            activeSecObj = rawSec;
            sectionKind = normalizeSectionKind(rawSec.kind || rawSec.type || rawSec.name);
            if (typeof rawSec.label === "string") customLabel = rawSec.label;
          }
        }
        if (!customLabel && (activeSecObj || !rawSec || typeof rawSec !== "object")
          && typeof (source.sectionLabel ?? source.activeSectionLabel) === "string") {
          customLabel = (source.sectionLabel ?? source.activeSectionLabel).trim();
        }
      }

      if (!sectionKind && !customLabel && map && Array.isArray(map.sections)) {
        activeSecObj = findSectionAt(map.sections, pos);
        if (activeSecObj) {
          sectionKind = normalizeSectionKind(activeSecObj.kind);
          if (typeof activeSecObj.label === "string") customLabel = activeSecObj.label;
        }
      }

      const isLoadingWithoutBundle = Boolean(this.loading && !this.bundle);
      const sectionLabel = (!trackId || isLoadingWithoutBundle)
        ? ""
        : formatSectionLabel(sectionKind, customLabel);

      const fxMode = readActiveWaveformFxMode(source);
      if (fxMode === "off" || isReducedMotionActive() || !trackId) {
        return { sectionKind, sectionLabel, energyTier: "none", isClimax: false };
      }

      let energy = null;
      if (source && Number.isFinite(Number(source.energy))) {
        energy = clamp(Number(source.energy), 0, 1);
      } else if (map) {
        energy = sampleMapEnergy(map, pos);
      }
      if (energy === null) energy = 0;

      let isClimax = false;
      if (source) {
        if (typeof source.isClimax === "boolean") isClimax = source.isClimax;
        else if (typeof source.climaxActive === "boolean") isClimax = source.climaxActive;
        else if (Number.isFinite(Number(source.climax))) isClimax = Number(source.climax) >= 0.55;
      }
      if (!isClimax && map) {
        if (sectionKind === "drop") {
          isClimax = true;
        } else if (sectionKind === "chorus" && Number(activeSecObj?.intensity ?? 200) >= 200) {
          isClimax = true;
        } else if (map.climax_ms != null && Number.isFinite(Number(map.climax_ms)) && Math.abs(pos - Number(map.climax_ms)) < 4500) {
          isClimax = true;
        } else if (map.peak_drop_ms != null && Number.isFinite(Number(map.peak_drop_ms))) {
          const dt = pos - Number(map.peak_drop_ms);
          if (dt >= 0 && dt < 3000) isClimax = true;
        }
      }

      let energyTier = "none";
      const prevTier = this.lastEnergyTier;
      const peakEnter = 0.72;
      const peakKeep = 0.64;
      const warmEnter = 0.45;
      const warmKeep = 0.37;

      if (isClimax || energy >= (prevTier === "peak" ? peakKeep : peakEnter)) {
        energyTier = "peak";
      } else if (energy >= (prevTier === "warm" || prevTier === "peak" ? warmKeep : warmEnter)) {
        energyTier = "warm";
      }

      return { sectionKind, sectionLabel, energyTier, isClimax };
    }

    applyActiveLineEnergyClass(tier) {
      if (!this.container) return;
      const scroller = this.container.querySelector("#lyricsScrollerEl");
      const activeEl = (scroller && this.activeIndex >= 0)
        ? scroller.querySelector(`.lyric-item[data-index="${this.activeIndex}"], .lyric-item.active`)
        : null;

      if (this.energizedLineEl && this.energizedLineEl !== activeEl) {
        this.energizedLineEl.classList.remove("lyric-energy-warm", "lyric-energy-peak");
        this.energizedLineEl = null;
      }
      if (!activeEl) return;
      activeEl.classList.toggle("lyric-energy-warm", tier === "warm");
      activeEl.classList.toggle("lyric-energy-peak", tier === "peak");
      this.energizedLineEl = tier === "none" ? null : activeEl;
    }

    syncWaveformUi(positionMs, explicitCtx = null) {
      if (!this.container) return;
      let ctx;
      try {
        ctx = this.resolveWaveformContext(positionMs, explicitCtx);
      } catch (_) {
        ctx = { sectionKind: "", sectionLabel: "", energyTier: "none", isClimax: false };
      }

      const sectionKey = `${ctx.sectionKind}|${ctx.sectionLabel}`;
      if (sectionKey !== this.lastSectionRenderKey) {
        const pill = this.ensureSectionPill();
        if (pill) {
          if (ctx.sectionLabel) {
            pill.textContent = ctx.sectionLabel;
            pill.dataset.sectionKind = ctx.sectionKind || "section";
            pill.hidden = false;
            pill.classList.remove("hidden");
          } else {
            pill.textContent = "";
            delete pill.dataset.sectionKind;
            pill.hidden = true;
            pill.classList.add("hidden");
          }
        }
        this.lastSectionRenderKey = sectionKey;
      }

      if (ctx.isClimax !== this.lastClimaxFlag) {
        if (ctx.isClimax) {
          this.container.setAttribute("data-waveform-climax", "1");
        } else {
          this.container.removeAttribute("data-waveform-climax");
        }
        this.lastClimaxFlag = ctx.isClimax;
      }

      this.lastEnergyTier = ctx.energyTier;
      this.applyActiveLineEnergyClass(ctx.energyTier);
    }

    get listEl() {
      return this.container ? this.container.querySelector("#lyricsScrollerEl") : null;
    }

    bindListEvents(scroller) {
      const passive = { passive: true };
      scroller.addEventListener("wheel", () => this.noteGesture(), passive);
      scroller.addEventListener("touchmove", () => this.noteGesture(), passive);
      scroller.addEventListener("pointerdown", () => {
        this.userScrollUntil = Math.max(this.userScrollUntil, Date.now() + POINTER_HOLD_MS);
      }, passive);
      scroller.addEventListener("scroll", () => this.onListScroll(scroller), passive);
      scroller.addEventListener("scrollend", () => this.onListScrollEnd(), passive);
      scroller.addEventListener("keydown", (e) => this.onListKeydown(e));
      scroller.addEventListener("focusin", (e) => this.setTabStop(e.target?.closest?.(".lyric-item")));
      this.returnBtn?.addEventListener("click", () => this.returnToCurrent());
    }

    watchListSize(scroller) {
      const fit = () => {
        const height = scroller.clientHeight;
        if (!(height > 0)) return;
        const lead = Math.round(height * FOLLOW_ANCHOR);
        scroller.style.setProperty("--lyric-lead", `${lead}px`);
        scroller.style.setProperty("--lyric-tail", `${height - lead}px`);
      };
      fit();
      if (typeof ResizeObserver !== "function") return;
      this.resizeObserver = new ResizeObserver(() => {
        fit();
        if (this.follow === "live") this.followActiveLine({ instant: true });
      });
      this.resizeObserver.observe(scroller, { box: "border-box" });
    }

    noteGesture() {
      this.userScrollUntil = Math.max(this.userScrollUntil, Date.now() + GESTURE_HOLD_MS);
      this.ownScrollUntil = 0;
    }

    onListScroll(scroller) {
      const now = Date.now();
      if (!this.lineEls.length || now <= this.ownScrollUntil || now > this.userScrollUntil) return;
      this.userScrollUntil = Math.max(this.userScrollUntil, now + SCROLL_TAIL_MS);
      if (this.follow === "reading") this.syncReturnControl();
      else if (!this.isAtLivePosition(scroller)) this.setFollow("reading");
    }

    onListScrollEnd() {
      const now = Date.now();
      if (now <= this.ownScrollUntil) {
        this.ownScrollUntil = 0;
        return;
      }
      if (this.follow !== "reading") return;
      this.userScrollUntil = Math.min(this.userScrollUntil, now - 1);
      this.followActiveLine();
    }

    onListKeydown(e) {
      if (e.isComposing || e.keyCode === 229 || e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key === "Escape") {
        if (this.follow !== "reading") return;
        e.preventDefault();
        e.stopPropagation();
        this.returnToCurrent();
      } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        const from = this.lineEls.indexOf(e.target?.closest?.(".lyric-item"));
        if (from < 0) return;
        e.preventDefault();
        this.focusLine(clamp(from + (e.key === "ArrowDown" ? 1 : -1), 0, this.lineEls.length - 1));
      } else if (e.key === "PageDown" || e.key === "PageUp") {
        this.noteGesture();
      }
    }

    focusLine(index) {
      const scroller = this.listEl;
      const row = this.lineEls[index];
      if (!scroller || !row) return;
      this.noteGesture();
      this.setTabStop(row);
      row.focus?.({ preventScroll: true });
      const { height, top, bottom, limit } = followGeometry(scroller, row);
      const shift = top < height * READING_BAND[0]
        ? top - height * READING_BAND[0]
        : Math.max(0, bottom - height * READING_BAND[1]);
      const next = clamp(scroller.scrollTop + shift, 0, limit);
      if (next === scroller.scrollTop) return;
      this.scrollList(scroller, next, "instant");
      this.setFollow("reading");
    }

    setTabStop(row) {
      if (!row || row === this.tabStopEl) return;
      if (this.tabStopEl) this.tabStopEl.tabIndex = -1;
      row.tabIndex = 0;
      this.tabStopEl = row;
    }

    focusCurrentLine() {
      const row = this.lineEls[Math.max(0, this.activeIndex)];
      this.setTabStop(row);
      row?.focus?.({ preventScroll: true });
    }

    setFollow(mode) {
      if (this.follow === mode) return;
      const controlHadFocus = Boolean(this.returnBtn) && document.activeElement === this.returnBtn;
      this.follow = mode;
      this.syncReturnControl();
      if (mode === "live" && controlHadFocus) this.focusCurrentLine();
    }

    syncReturnControl() {
      const btn = this.returnBtn;
      if (!btn) return;
      const reading = this.follow === "reading";
      btn.hidden = !reading;
      if (!reading) return;
      const scroller = this.listEl;
      const row = this.lineEls[this.activeIndex];
      const below = Boolean(scroller && row) && followGeometry(scroller, row).target > scroller.scrollTop;
      btn.dataset.direction = below ? "down" : "up";
    }

    labelReturnControl() {
      const btn = this.returnBtn;
      if (!btn) return;
      btn.textContent = localized("lyrics_follow_return", "Back to current line", "現在の行へ戻る");
      btn.title = localized(
        "lyrics_follow_return_hint",
        "Back to the current line and follow it again (Esc)",
        "現在の行へ戻り、自動追従を再開 (Esc)"
      );
    }

    returnToCurrent() {
      const focusInList = Boolean(this.listEl?.contains?.(document.activeElement));
      this.userScrollUntil = 0;
      this.setFollow("live");
      this.followActiveLine({ force: true });
      if (focusInList) this.focusCurrentLine();
    }

    isAtLivePosition(scroller) {
      const row = this.lineEls[this.activeIndex];
      if (!row) return !(scroller.scrollTop > 2);
      const { top, bottom, target } = followGeometry(scroller, row);
      const shift = target - scroller.scrollTop;
      return shift <= REJOIN_SLACK_PX && shift >= top - bottom - REJOIN_SLACK_PX;
    }

    followActiveLine({ instant = false, force = false } = {}) {
      const scroller = this.listEl;
      if (!scroller) return;
      if (this.follow === "reading") {
        if (Date.now() <= this.userScrollUntil || !this.isAtLivePosition(scroller)) {
          this.syncReturnControl();
          return;
        }
        this.setFollow("live");
      }
      if (Date.now() <= this.userScrollUntil) {
        this.alignPending = true;
        return;
      }
      this.alignPending = false;
      const reduced = isReducedMotionActive();
      const row = this.lineEls[this.activeIndex];
      let target = 0;
      if (row) {
        const box = followGeometry(scroller, row);
        const inBand = box.top >= box.height * READING_BAND[0] && box.bottom <= box.height * READING_BAND[1];
        if (reduced && inBand && !force) return;
        target = box.target;
      } else if (!(scroller.scrollTop > 2)) {
        return;
      }
      this.scrollList(scroller, target, instant || reduced ? "instant" : "smooth");
    }

    scrollList(scroller, top, behavior) {
      this.ownScrollUntil = Date.now() + OWN_SCROLL_MS[behavior];
      try {
        scroller.scrollTo({ top, behavior });
      } catch (_) {
        scroller.scrollTop = top;
      }
    }

    syncActive(instant) {
      const scroller = this.listEl;
      if (!scroller) return;
      this.lineEls.forEach((el, i) => {
        const isActive = i === this.activeIndex;
        el.classList.toggle("active", isActive);
        el.classList.toggle("past", this.activeIndex >= 0 && i < this.activeIndex);
        el.classList.toggle("upnext", this.activeIndex < 0 && i === 0);
        if (isActive) el.setAttribute("aria-current", "true");
        else el.removeAttribute("aria-current");
        if (!isActive) {
          el.classList.remove("lyric-energy-warm", "lyric-energy-peak");
        } else if (this.lastEnergyTier !== "none") {
          el.classList.toggle("lyric-energy-warm", this.lastEnergyTier === "warm");
          el.classList.toggle("lyric-energy-peak", this.lastEnergyTier === "peak");
          this.energizedLineEl = el;
        }
      });
      if (!scroller.contains?.(document.activeElement)) {
        this.setTabStop(this.lineEls[Math.max(0, this.activeIndex)]);
      }
      this.syncLineProgress();
      this.followActiveLine({ instant });
    }

    syncLineProgress() {
      const segments = this.lineSegments[this.activeIndex];
      if (!segments) return;
      const clock = this.lastPositionMs + this.offsetMs;
      for (const segment of segments) {
        const percent = Math.floor(segmentProgress(segment, clock) * 100);
        if (percent === segment.progress) continue;
        segment.progress = percent;
        segment.el.style.setProperty("--lyric-sung", `${percent}%`);
        segment.el.classList.toggle("sung", percent === 100);
      }
    }

    updateTime(positionMs, wfContext = null) {
      const pos = Number(positionMs);
      if (Number.isFinite(pos)) this.lastPositionMs = pos;
      if (wfContext && typeof wfContext === "object") {
        this.waveformContextOverride = wfContext;
      }
      if (!this.container) return;
      if (this.bundle && this.bundle.synced && Array.isArray(this.bundle.lines) && this.bundle.lines.length) {
        const idx = this.recomputeActiveIndex(this.lastPositionMs);
        if (idx !== this.activeIndex) {
          this.activeIndex = idx;
          this.syncActive(false);
        } else {
          this.syncLineProgress();
          if (this.alignPending) this.followActiveLine();
        }
      }
      this.syncWaveformUi(this.lastPositionMs, wfContext);
    }
  }

  RYTM.lyrics = new LyricsStage();
})();
