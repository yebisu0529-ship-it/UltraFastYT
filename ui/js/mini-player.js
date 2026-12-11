(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  function tr(key, fallback) {
    const val = RYTM.i18n?.t?.(key);
    if (val && val !== key) return val;
    return fallback;
  }

  function clamp01(value) {
    const n = Number(value);
    if (!Number.isFinite(n)) return 0;
    return Math.min(1, Math.max(0, n));
  }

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
    if (nextEpoch && nextEpoch !== curEpoch) {
      if (curEpoch && isPlaybackEpochOlder(nextEpoch, curEpoch)) return false;
      return true;
    }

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

  function normalizeBinArray(raw) {
    if (!raw) return null;
    if (Array.isArray(raw) || ArrayBuffer.isView(raw)) {
      const len = raw.length >>> 0;
      if (!len) return null;
      return raw;
    }
    return null;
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
      this.isVideoAxis = false;
      this.isPlaying = false;
      this.playbackRate = 1;
      this.bars = new Array(32).fill(0.35).map((_, i) => 0.25 + 0.65 * Math.abs(Math.sin(i * 0.45) * Math.cos(i * 0.19)));
      this.liveBands = new Float32Array(32);
      this.liveSpectrumAt = 0;
      this.hooks = {};
      this.lastSnapshot = null;
      this.unsubI18n = null;
      this.unsubWaveformApi = null;
      this.waveResizeObserver = null;
      this.reducedMotionQuery = null;
      this.waveformOverride = null;
      this.waveformMap = null;
      this.waveformTrackId = null;
      this.waveformEpoch = null;
      this.waveformFetchSeq = 0;
      this.resampledKey = "";
      this.resampledPeaks = null;
      this.resampledLow = null;
      this.lastStaticDrawKey = "";
      this.lastCssWidth = 190;
      this.lastCssHeight = 18;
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
        this.drawWave({ force: true });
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
        this.drawWave({ force: true });
        hooks.seek(nextMs);
      });

      if (this.canvas && typeof ResizeObserver !== "undefined") {
        if (this.waveResizeObserver) {
          try { this.waveResizeObserver.disconnect(); } catch (_) {}
        }
        this.waveResizeObserver = new ResizeObserver(() => {
          if (this.enabled && !document.hidden && this.syncCanvasSize()) {
            this.drawWave({ force: true });
          }
        });
        this.waveResizeObserver.observe(this.canvas);
      }

      if (typeof window.matchMedia === "function" && !this.reducedMotionQuery) {
        try {
          this.reducedMotionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
          const onMotionPref = () => {
            this.lastStaticDrawKey = "";
            if (this.enabled && !document.hidden) this.drawWave({ force: true });
          };
          if (typeof this.reducedMotionQuery.addEventListener === "function") {
            this.reducedMotionQuery.addEventListener("change", onMotionPref);
          } else if (typeof this.reducedMotionQuery.addListener === "function") {
            this.reducedMotionQuery.addListener(onMotionPref);
          }
        } catch (_) {}
      }

      document.addEventListener("visibilitychange", () => {
        if (!document.hidden && this.enabled) {
          this.ensureTrackWaveform(this.currentMediaId);
          this.drawWave({ force: true });
        }
      });

      this.ensureWaveformApiListener();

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

    isReducedMotion() {
      if (this.reducedMotionQuery) return Boolean(this.reducedMotionQuery.matches);
      return Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches);
    }

    readWaveformFxMode() {
      let globalMode = "";
      try {
        const ws = window.__rytmWaveformState;
        if (ws && typeof ws === "object") {
          globalMode = ws.fxMode || ws.fx_mode || ws.mode || "";
        }
      } catch (_) {}
      const attr =
        document.body?.getAttribute?.("data-waveform-fx")
        || document.getElementById("appShell")?.getAttribute?.("data-waveform-fx")
        || document.documentElement?.getAttribute?.("data-waveform-fx")
        || "";
      const norm = String(globalMode || attr || "dynamic").trim().toLowerCase();
      return norm === "off" || norm === "subtle" ? norm : "dynamic";
    }

    applyWaveformMap(trackId, rawMap, playbackEpoch = null) {
      if (!trackId || !rawMap || typeof rawMap !== "object") return false;
      if (!normalizeBinArray(rawMap.peaks || rawMap.bins)) return false;
      const incomingEpoch = normalizePlaybackEpoch(
        playbackEpoch ?? rawMap.playback_epoch ?? rawMap.playbackEpoch ?? null
      );
      rememberSharedWaveform(trackId, rawMap, incomingEpoch);
      if (trackId !== this.currentMediaId || this.isVideoAxis) return false;
      if (this.waveformTrackId === trackId && this.waveformMap) {
        if (!shouldAcceptWaveformMap(this.waveformMap, this.waveformEpoch, rawMap, incomingEpoch)) {
          return false;
        }
      }
      const prevEpoch = this.waveformTrackId === trackId ? this.waveformEpoch : null;
      this.waveformMap = rawMap;
      this.waveformTrackId = trackId;
      this.waveformEpoch = incomingEpoch ?? prevEpoch;
      if (this.waveformOverride && typeof this.waveformOverride === "object" && !normalizeBinArray(this.waveformOverride)) {
        const ovrMap = (this.waveformOverride.map && typeof this.waveformOverride.map === "object")
          ? this.waveformOverride.map
          : ((this.waveformOverride.waveform && typeof this.waveformOverride.waveform === "object")
            ? this.waveformOverride.waveform
            : this.waveformOverride);
        const ovrEpoch = normalizePlaybackEpoch(
          this.waveformOverride.playback_epoch ?? this.waveformOverride.playbackEpoch ?? ovrMap.playback_epoch ?? ovrMap.playbackEpoch ?? null
        );
        if (!shouldAcceptWaveformMap(this.waveformMap, this.waveformEpoch, ovrMap, ovrEpoch)) {
          this.waveformOverride = null;
        }
      }
      this.lastStaticDrawKey = "";
      if (this.enabled && !document.hidden) {
        this.drawWave({ force: true });
      }
      return true;
    }

    ensureWaveformApiListener() {
      if (this.unsubWaveformApi || typeof RYTM.api?.on !== "function") return;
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

    ensureTrackWaveform(trackId) {
      this.ensureWaveformApiListener();
      if (!trackId || this.isVideoAxis) {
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
        if (cached.is_complete === true) return;
      }
      if (this.waveformTrackId === trackId && this.waveformMap && this.waveformMap.is_complete === true) {
        return;
      }
      if (!this.enabled || document.hidden) return;
      if (typeof RYTM.api?.getTrackWaveform !== "function") return;
      const seq = ++this.waveformFetchSeq;
      Promise.resolve()
        .then(() => RYTM.api.getTrackWaveform(trackId))
        .then((res) => {
          if (seq !== this.waveformFetchSeq || this.currentMediaId !== trackId || this.isVideoAxis) return;
          const map = res && res.map && typeof res.map === "object" ? res.map : res;
          const epoch = res && typeof res === "object" ? (res.playback_epoch ?? res.playbackEpoch ?? null) : null;
          if (map && typeof map === "object") {
            this.applyWaveformMap(trackId, map, epoch);
          }
        })
        .catch(() => {});
    }

    setWaveform(waveformOrBins, trackId = null, playbackEpoch = null) {
      if (!waveformOrBins) {
        this.waveformOverride = null;
      } else if (normalizeBinArray(waveformOrBins)) {
        this.waveformOverride = { peaks: waveformOrBins, trackId };
      } else if (typeof waveformOrBins === "object") {
        const targetTrackId = trackId || waveformOrBins.trackId || waveformOrBins.track_id || this.currentMediaId;
        const candMap = (waveformOrBins.map && typeof waveformOrBins.map === "object")
          ? waveformOrBins.map
          : ((waveformOrBins.waveform && typeof waveformOrBins.waveform === "object")
            ? waveformOrBins.waveform
            : waveformOrBins);
        const candEpoch = playbackEpoch
          ?? waveformOrBins.playback_epoch
          ?? waveformOrBins.playbackEpoch
          ?? candMap.playback_epoch
          ?? candMap.playbackEpoch
          ?? null;
        if (targetTrackId && this.waveformTrackId === targetTrackId && this.waveformMap) {
          if (!shouldAcceptWaveformMap(this.waveformMap, this.waveformEpoch, candMap, candEpoch)) {
            return false;
          }
        }
        if (targetTrackId) {
          this.applyWaveformMap(targetTrackId, candMap, candEpoch);
        }
        const normEpoch = normalizePlaybackEpoch(candEpoch);
        this.waveformOverride = (trackId && !waveformOrBins.trackId && !waveformOrBins.track_id) || (normEpoch && !waveformOrBins.playback_epoch)
          ? {
            ...waveformOrBins,
            ...(trackId && !waveformOrBins.trackId && !waveformOrBins.track_id ? { trackId } : {}),
            ...(normEpoch && !waveformOrBins.playback_epoch ? { playback_epoch: normEpoch } : {})
          }
          : waveformOrBins;
      }
      this.lastStaticDrawKey = "";
      if (this.enabled && !document.hidden) {
        this.drawWave({ force: true });
      }
    }

    syncCanvasSize() {
      if (!this.canvas) return false;
      const rect = this.canvas.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return false;
      this.lastCssWidth = rect.width;
      this.lastCssHeight = rect.height;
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
        this.ensureTrackWaveform(this.currentMediaId);
        this.drawWave({ force: true });
      } else {
        this.lastStaticDrawKey = "";
      }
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

      const mediaChanged = mediaId !== this.currentMediaId || useVideo !== this.isVideoAxis;
      this.currentMediaId = mediaId;
      this.isVideoAxis = useVideo;
      this.lastSyncEpoch = syncEpoch;
      this.isPlaying = playing;
      this.positionMs = resolvedPosMs;
      this.lastSyncAt = Date.now();
      this.updateTimeDisplay(resolvedPosMs);

      if (mediaChanged) {
        this.waveformOverride = null;
        this.lastStaticDrawKey = "";
      }
      const inlineWf = !useVideo && (snapshot.waveform || (track && track.waveform)) || null;
      if (inlineWf && typeof inlineWf === "object" && mediaId) {
        const inlineMap = inlineWf.map && typeof inlineWf.map === "object" ? inlineWf.map : inlineWf;
        const inlineEpoch = inlineWf.playback_epoch ?? inlineWf.playbackEpoch ?? snapshot.playback_epoch ?? null;
        this.applyWaveformMap(mediaId, inlineMap, inlineEpoch);
      } else {
        this.ensureTrackWaveform(mediaId);
      }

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
      if (this.enabled && !document.hidden) {
        this.drawWave();
      }
    }

    pushSpectrum(payload) {
      if (
        !this.enabled
        || document.hidden
        || !this.isPlaying
        || this.isReducedMotion()
        || this.readWaveformFxMode() === "off"
        || !payload
        || !Array.isArray(payload.bands)
      ) {
        return;
      }
      for (let i = 0; i < 32; i++) {
        this.liveBands[i] = payload.bands[i * 2] || 0;
      }
      this.liveSpectrumAt = Date.now();
      this.drawWave({ fromSpectrum: true });
    }

    resolveWaveformDescriptor() {
      if (this.isVideoAxis) return null;
      const trackId = this.currentMediaId;

      const extract = (src, tag) => {
        if (!src) return null;
        const directArr = normalizeBinArray(src);
        if (directArr) {
          return {
            key: `${tag}:arr:${directArr.length}:${directArr[0] || 0}:${directArr[directArr.length - 1] || 0}`,
            peaks: directArr,
            low: null,
            coveredRatio: 1,
            isComplete: true
          };
        }
        if (typeof src !== "object") return null;
        const srcTrackId = src.trackId ?? src.track_id ?? src.currentTrackId ?? null;
        if (trackId && srcTrackId && String(srcTrackId) !== String(trackId)) {
          return null;
        }
        const mapObj = (src.map && typeof src.map === "object")
          ? src.map
          : ((src.waveform && typeof src.waveform === "object") ? src.waveform : src);
        const peaks = normalizeBinArray(mapObj.peaks || mapObj.bins || src.bins || src.peaks);
        if (!peaks) return null;
        const low = normalizeBinArray(mapObj.low);
        const dur = Number(mapObj.duration_ms) || this.durationMs || 0;
        const cov = Number(mapObj.covered_ms);
        const isComplete = mapObj.is_complete !== undefined ? Boolean(mapObj.is_complete) : true;
        const coveredRatio = isComplete
          ? 1
          : (dur > 0 && Number.isFinite(cov) ? clamp01(cov / dur) : 1);
        const rev = Number.isFinite(Number(mapObj.revision)) ? Math.floor(Number(mapObj.revision)) : 0;
        return {
          key: `${tag}:${srcTrackId || trackId || "wf"}:${rev}:${peaks.length}:${coveredRatio.toFixed(3)}:${isComplete ? 1 : 0}`,
          peaks,
          low: low && low.length === peaks.length ? low : null,
          coveredRatio,
          isComplete,
          revision: rev
        };
      };

      let globalState = null;
      try {
        globalState = window.__rytmWaveformState || null;
      } catch (_) {}

      const candidates = [
        extract(this.waveformOverride, "ovr"),
        extract(globalState, "win"),
        this.waveformTrackId && (!trackId || this.waveformTrackId === trackId)
          ? extract(this.waveformMap, "api")
          : null
      ].filter(Boolean);
      if (!candidates.length) return null;
      let best = candidates[0];
      for (let i = 1; i < candidates.length; i++) {
        const cand = candidates[i];
        if (!best.isComplete && cand.isComplete) {
          best = cand;
        } else if (best.isComplete === cand.isComplete) {
          const bestRev = Number(best.revision) || 0;
          const candRev = Number(cand.revision) || 0;
          if (candRev > bestRev || (candRev === bestRev && cand.coveredRatio > best.coveredRatio)) {
            best = cand;
          }
        }
      }
      return best;
    }

    getResampledWaveform(descriptor, barCount) {
      const cacheKey = `${descriptor.key}|${barCount}`;
      if (this.resampledKey === cacheKey && this.resampledPeaks && this.resampledPeaks.length === barCount) {
        return { peaks: this.resampledPeaks, low: this.resampledLow };
      }
      const srcPeaks = descriptor.peaks;
      const srcLow = descriptor.low;
      const binCount = srcPeaks.length;
      let isByteScale = false;
      for (let i = 0; i < binCount; i++) {
        if ((Number(srcPeaks[i]) || 0) > 1.001) {
          isByteScale = true;
          break;
        }
      }
      const scale = isByteScale ? 1 / 255 : 1;
      const outPeaks = new Float32Array(barCount);
      const outLow = srcLow ? new Float32Array(barCount) : null;

      for (let i = 0; i < barCount; i++) {
        const b0 = Math.floor((i * binCount) / barCount);
        const b1 = Math.max(b0 + 1, Math.floor(((i + 1) * binCount) / barCount));
        let maxPeak = 0;
        let lowSum = 0;
        for (let b = b0; b < b1; b++) {
          const pv = clamp01((Number(srcPeaks[b]) || 0) * scale);
          if (pv > maxPeak) maxPeak = pv;
          if (outLow) {
            lowSum += clamp01((Number(srcLow[b]) || 0) * scale);
          }
        }
        outPeaks[i] = maxPeak;
        if (outLow) {
          outLow[i] = lowSum / Math.max(1, b1 - b0);
        }
      }

      this.resampledKey = cacheKey;
      this.resampledPeaks = outPeaks;
      this.resampledLow = outLow;
      return { peaks: outPeaks, low: outLow };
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
            secondary: c.accentSecondary || c.secondary || null,
            text: c.textPrimary || c.text || null,
            idle: c.borderStrong || c.border || null
          };
        } catch (_) {}
      }
      const rootStyle = getComputedStyle(document.documentElement);
      return {
        played: rootStyle.getPropertyValue("--accent-luminous").trim() || null,
        secondary: rootStyle.getPropertyValue("--accent-secondary").trim() || null,
        text: rootStyle.getPropertyValue("--text-primary").trim() || null,
        idle: rootStyle.getPropertyValue("--border-strong").trim() || null
      };
    }

    drawWave(opts = {}) {
      if (!this.canvas || !this.enabled || document.hidden) return;
      const force = Boolean(opts && opts.force);
      const reduced = this.isReducedMotion();
      const fxMode = this.readWaveformFxMode();
      const fxOff = reduced || fxMode === "off";
      const liveActive = this.isPlaying && !fxOff && (Date.now() - this.liveSpectrumAt < 260);
      const descriptor = this.resolveWaveformDescriptor();

      const progressRatio = clamp01(this.progress);
      const pixelBucket = Math.round(progressRatio * Math.max(190, Math.round(this.lastCssWidth * 2)));
      const themeKey = `${document.documentElement.getAttribute("data-theme") || ""}:${document.documentElement.style.cssText.length}`;
      const staticKey = `${descriptor ? descriptor.key : "flat"}|${pixelBucket}|${this.isPlaying ? 1 : 0}|${fxOff ? 1 : 0}|${themeKey}|${this.canvas.width}x${this.canvas.height}`;

      if (!force && !liveActive && staticKey === this.lastStaticDrawKey) {
        return;
      }

      if (!this.syncCanvasSize()) return;
      const ctx = this.canvas.getContext("2d");
      if (!ctx) return;
      const w = this.canvas.width;
      const h = this.canvas.height;
      if (w <= 0 || h <= 0) return;

      this.lastStaticDrawKey = `${descriptor ? descriptor.key : "flat"}|${pixelBucket}|${this.isPlaying ? 1 : 0}|${fxOff ? 1 : 0}|${themeKey}|${w}x${h}`;
      ctx.clearRect(0, 0, w, h);

      const colors = this.readThemeColors();
      const playedColor = colors.played || "#e8b66c";
      const secondaryColor = colors.secondary || playedColor;
      const textColor = colors.text || playedColor;
      const idleColor = colors.idle || "rgba(255,255,255,0.22)";
      const dpr = Math.max(1, w / Math.max(1, this.lastCssWidth));

      if (!descriptor) {
        // Graceful fallback to a crisp centered flat progress bar when waveform bins are unavailable.
        const trackH = Math.max(2, Math.round(3 * dpr));
        const trackY = Math.round((h - trackH) * 0.5);
        const radius = trackH * 0.5;
        ctx.fillStyle = idleColor;
        this.fillRoundedBar(ctx, 0, trackY, w, trackH, radius);
        const fillW = Math.round(w * progressRatio);
        if (fillW > 0) {
          ctx.fillStyle = playedColor;
          this.fillRoundedBar(ctx, 0, trackY, Math.max(trackH, fillW), trackH, radius);
        }
        return;
      }

      const barCount = Math.max(24, Math.min(48, Math.floor(this.lastCssWidth / 4)));
      const { peaks, low } = this.getResampledWaveform(descriptor, barCount);
      const step = w / barCount;
      const gap = Math.max(1, Math.round(1.1 * dpr));
      const barW = Math.max(1.5 * dpr, step - gap);
      const xOffset = (step - barW) * 0.5;
      const minBarH = Math.max(2 * dpr, 2);
      const maxBarH = Math.max(minBarH, h - 2 * dpr);
      const liveWeight = liveActive ? (fxMode === "subtle" ? 0.06 : 0.16) : 0;

      for (let i = 0; i < barCount; i++) {
        const barRatio = (i + 0.5) / barCount;
        const x = i * step + xOffset;

        if (!descriptor.isComplete && barRatio > descriptor.coveredRatio) {
          ctx.fillStyle = idleColor;
          ctx.globalAlpha = 0.45;
          ctx.fillRect(x, (h - minBarH) * 0.5, barW, minBarH);
          ctx.globalAlpha = 1;
          continue;
        }

        let amp = peaks[i];
        if (liveWeight > 0) {
          const bandIdx = Math.min(31, Math.floor((i * 32) / barCount));
          amp = clamp01(amp * (1 - liveWeight * 0.35) + (this.liveBands[bandIdx] || 0) * liveWeight);
        }
        const bh = Math.max(minBarH, amp * maxBarH);
        const played = barRatio <= progressRatio;

        ctx.fillStyle = played ? playedColor : idleColor;
        ctx.globalAlpha = played ? 0.94 : 0.52;
        ctx.fillRect(x, (h - bh) * 0.5, barW, bh);

        if (played && low) {
          const lowH = Math.max(minBarH * 0.75, Math.min(bh * 0.78, low[i] * maxBarH * 0.78));
          ctx.fillStyle = secondaryColor;
          ctx.globalAlpha = 0.55;
          ctx.fillRect(x, (h - lowH) * 0.5, barW, lowH);
        }
      }
      ctx.globalAlpha = 1;

      if (progressRatio > 0 && progressRatio < 1) {
        const cursorW = Math.max(1, Math.round(1.4 * dpr));
        const cursorX = Math.max(0, Math.min(w - cursorW, Math.round(progressRatio * w - cursorW * 0.5)));
        ctx.fillStyle = textColor;
        ctx.globalAlpha = 0.9;
        ctx.fillRect(cursorX, Math.round(1 * dpr), cursorW, Math.max(2, h - Math.round(2 * dpr)));
        ctx.globalAlpha = 1;
      }
    }

    fillRoundedBar(ctx, x, y, w, h, r) {
      if (typeof ctx.roundRect === "function") {
        ctx.beginPath();
        ctx.roundRect(x, y, w, h, Math.min(r, w * 0.5, h * 0.5));
        ctx.fill();
      } else {
        ctx.fillRect(x, y, w, h);
      }
    }
  }

  function formatTime(ms) {
    const s = Math.max(0, Math.floor((ms || 0) / 1000));
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
  }

  RYTM.miniPlayer = new MiniPlayerController();
})();
