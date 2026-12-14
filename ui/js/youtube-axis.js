(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const RATES = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
  const QUALITY_OPTIONS = ["auto", "2160p", "1440p", "1080p", "720p", "480p", "360p"];
  const MAX_STREAM_RETRIES = 3;
  const STREAM_STALL_MS = 9000;
  const CANVAS_CLICK_EXCLUSIONS = "#ytPlayerControls, #ytSettingsMenu, #ytContextMenu, #ytTopBar, #ytStatsOverlay, #ytErrorOverlay, button, select, input, a";
  const SYNC_CFG = {
    deadbandMinMs: 25,
    softMaxMs: 150,
    nudgeMax: 0.04,
    nudgeIntervalMs: 100,
    hardSeekFrames: 3,
    hardSeekCooldownMs: 500
  };

  function setMediaPlaybackRate(el, rate) {
    if (!el) return;
    if ("preservesPitch" in el) el.preservesPitch = true;
    if ("mozPreservesPitch" in el) el.mozPreservesPitch = true;
    if ("webkitPreservesPitch" in el) el.webkitPreservesPitch = true;
    el.playbackRate = rate;
  }

  function svgPlayIcon() {
    return '<svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M8 5v14l11-7z"/></svg>';
  }

  function svgPauseIcon() {
    return '<svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="5" width="4" height="14"/><rect x="14" y="5" width="4" height="14"/></svg>';
  }

  function svgVolumeIcon(muted, volume) {
    if (muted || volume === 0) {
      return '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><line x1="22" y1="9" x2="16" y2="15"/><line x1="16" y1="9" x2="22" y2="15"/></svg>';
    }
    if (volume < 0.5) {
      return '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/></svg>';
    }
    return '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5" fill="currentColor" stroke="none"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/><path d="M19 5a9.5 9.5 0 0 1 0 14"/></svg>';
  }

  function svgFullscreenIcon(active) {
    if (active) {
      return '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/></svg>';
    }
    return '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 9V5h4M20 9V5h-4M4 15v4h4M20 15v4h-4"/></svg>';
  }

  function fullscreenElement() {
    return document.fullscreenElement || document.webkitFullscreenElement || null;
  }

  // Unshifted M toggles mute; Shift+M hands off to Music Axis.
  function muteButtonLabel(muted) {
    const ja = RYTM.i18n?.getLocale?.() === "ja";
    if (muted) return ja ? "ミュート解除 (M)" : "Unmute (M)";
    return ja ? "ミュート (M)" : "Mute (M)";
  }

  function tr(key, fallback, vars) {
    const fn = RYTM.i18n && RYTM.i18n.t;
    if (typeof fn === "function") {
      const out = fn(key, vars);
      if (out && out !== key) return out;
    }
    let text = fallback;
    if (vars) {
      for (const [k, v] of Object.entries(vars)) {
        text = text.replaceAll(`{${k}}`, String(v));
      }
    }
    return text;
  }

  function parseYouTubeInput(raw) {
    const text = String(raw || "").trim();
    const videoId = /^[A-Za-z0-9_-]{11}$/;
    if (videoId.test(text)) return { id: text, startMs: null };

    let url;
    try {
      url = new URL(/^https?:\/\//i.test(text) ? text : 'https://' + text);
    } catch (_) {
      return null;
    }
    const host = url.hostname.replace(/^www\./, "");
    const [route, pathId] = url.pathname.split("/").slice(1);
    let id;
    if (host === "youtu.be") {
      id = route;
    } else if (["youtube.com", "m.youtube.com", "music.youtube.com"].includes(host)) {
      if (route === "watch") id = url.searchParams.get("v");
      else if (["shorts", "embed", "live"].includes(route)) id = pathId;
    }
    if (!id || !videoId.test(id)) return null;

    const time = url.searchParams.get("t") ?? url.searchParams.get("start")
      ?? new URLSearchParams(url.hash.slice(1)).get("t");
    const parts = time?.trim().match(/^(?:(\d+(?:\.\d+)?)h)?(?:(\d+(?:\.\d+)?)m)?(?:(\d+(?:\.\d+)?)s?)?$/i);
    if (!parts?.slice(1).some(Boolean)) return { id, startMs: null };
    const [, hours = 0, minutes = 0, seconds = 0] = parts;
    const startMs = Math.round((Number(hours) * 3600 + Number(minutes) * 60 + Number(seconds)) * 1000);
    return { id, startMs: Number.isSafeInteger(startMs) ? startMs : null };
  }

  function formatPublishedDate(text) {
    if (!/^\d{4}-\d{2}-\d{2}(?:T|$)/.test(text) || !Number.isFinite(Date.parse(text))) return text;
    const date = new Date(text.slice(0, 10) + "T00:00:00Z");
    return new Intl.DateTimeFormat(RYTM.i18n?.getLocale?.(), { dateStyle: "medium", timeZone: "UTC" }).format(date);
  }

  function uniqueCaptionTracks(tracks) {
    const byLanguage = new Map();
    for (const track of tracks) {
      const lang = track.lang_code.toLowerCase();
      const previous = byLanguage.get(lang);
      if (!previous || (previous.is_asr && !track.is_asr)) byLanguage.set(lang, track);
    }
    return [...byLanguage.values()];
  }

  function captionTrackLabel(track) {
    const name = track.name || track.lang_code;
    return track.is_asr && !/(自動生成|auto[- ]generated|\(auto\))/i.test(name)
      ? name + " (Auto)"
      : name;
  }

  function abLoopRange(pendingA, position, duration) {
    let a = Math.min(pendingA, position);
    let b = Math.max(a + 1000, pendingA, position);
    if (duration > 0) {
      b = Math.min(b, duration);
      a = Math.max(0, Math.min(a, b - Math.min(1000, duration)));
    }
    return [a, b];
  }

  function normalizeAbLoop(raw) {
    if (!raw) return null;
    let a;
    let b;
    if (Array.isArray(raw) && raw.length >= 2) {
      a = Number(raw[0]);
      b = Number(raw[1]);
    } else if (typeof raw === "object") {
      a = Number(raw.a_ms);
      b = Number(raw.b_ms);
    } else {
      return null;
    }
    if (!Number.isFinite(a) || !Number.isFinite(b) || b <= a) return null;
    return [Math.max(0, Math.round(a)), Math.round(b)];
  }

  function contextMenuLabel() {
    return tr("yt_context_menu", RYTM.i18n?.getLocale?.() === "ja" ? "プレイヤーメニュー" : "Player menu");
  }

  function normalizeQuality(raw) {
    const s = String(raw || "1080p").trim().toLowerCase();
    return QUALITY_OPTIONS.includes(s) ? s : "1080p";
  }

  function qualityTargetHeight(q) {
    if (q === "auto") return 1080;
    const n = parseInt(q, 10);
    return Number.isFinite(n) && n > 0 ? n : 1080;
  }

  function formatQualityLabel(q) {
    if (q === "auto") return tr("yt_quality_auto", "Auto");
    if (q === "2160p") return "2160p 4K";
    if (q === "1440p") return "1440p QHD";
    if (q === "1080p") return "1080p HD";
    return q;
  }

  // Bounded memoization: repeat capability probes (quality re-ranking, prefetched loads) cost 0ms.
  const MEDIA_CAPABILITY_CACHE = new Map();
  const MEDIA_CAPABILITY_CACHE_MAX = 48;

  // Client-side stream catalog cache for instant video binding on prefetched/hovered cards.
  const STREAM_CATALOG_CACHE = new Map();
  const STREAM_CATALOG_CACHE_MAX = 24;
  const STREAM_CATALOG_CACHE_TTL_MS = 5 * 60 * 1000;

  function codecFamily(fmt) {
    const c = String((fmt && (fmt.codec || fmt.mime_type)) || "").toLowerCase();
    if (c.includes("avc1") || c.includes("h264")) return "avc1";
    if (c.includes("vp9") || c.includes("vp09")) return "vp9";
    if (c.includes("av01") || c.includes("av1")) return "av01";
    return "other";
  }

  async function probeMediaCapability(fmt) {
    const fam = codecFamily(fmt);
    const height = Math.max(16, Number(fmt.height) || 1080);
    const defaultMime = fam === "vp9"
      ? 'video/webm; codecs="vp9"'
      : fam === "av01"
        ? 'video/mp4; codecs="av01.0.08M.08"'
        : 'video/mp4; codecs="avc1.640028"';

    // Build a proper contentType: append "; codecs=..." when the mime type lacks it
    // but the format carries a concrete codec string.
    let mime = String(fmt.mime_type || "").trim();
    const codec = String(fmt.codec || "").trim();
    if (mime && !/codecs\s*=/i.test(mime) && codec) {
      mime = `${mime}; codecs="${codec}"`;
    }
    const vp9 = height > 1080 ? "vp09.00.51.08" : "vp09.00.41.08";
    const contentType = (mime || defaultMime).replace(/(codecs\s*=\s*["']?(?:[^"';]*,\s*)?)vp9(?=\s*["',;]|$)/i, (_match, prefix) => prefix + vp9);

    const width = Math.max(16, Number(fmt.width) || 1920);
    const fps = Math.max(1, Number(fmt.fps) || 30);
    const cacheKey = `${contentType}|${width}x${height}@${fps}`;
    const cached = MEDIA_CAPABILITY_CACHE.get(cacheKey);
    if (cached) return cached;

    const result = await probeMediaCapabilityUncached(fam, contentType, fmt, width, height, fps);
    MEDIA_CAPABILITY_CACHE.set(cacheKey, result);
    while (MEDIA_CAPABILITY_CACHE.size > MEDIA_CAPABILITY_CACHE_MAX) {
      const oldest = MEDIA_CAPABILITY_CACHE.keys().next().value;
      MEDIA_CAPABILITY_CACHE.delete(oldest);
    }
    return result;
  }

  async function probeMediaCapabilityUncached(fam, contentType, fmt, width, height, fps) {
    if (navigator.mediaCapabilities && typeof navigator.mediaCapabilities.decodingInfo === "function") {
      try {
        const res = await navigator.mediaCapabilities.decodingInfo({
          type: "file",
          video: {
            contentType,
            width,
            height,
            bitrate: Math.max(100000, Number(fmt.bitrate) || 2500000),
            framerate: fps
          }
        });
        return {
          supported: Boolean(res.supported),
          smooth: Boolean(res.smooth),
          powerEfficient: Boolean(res.powerEfficient)
        };
      } catch (_) {}
    }

    const probe = document.createElement("video");
    const can = probe.canPlayType ? probe.canPlayType(contentType) : "maybe";
    return {
      supported: can !== "",
      smooth: true,
      powerEfficient: fam === "avc1"
    };
  }

  function scoreFormatCandidate(fmt, cap, targetHeight, videoMode) {
    const h = Number(fmt.height) || 0;
    const fam = codecFamily(fmt);
    const isSynced = videoMode === "synced_native";
    let score = 0;

    if (!cap.supported) score -= 10000;
    if (cap.smooth) score += 250;
    if (cap.powerEfficient) score += 120;

    if (!isSynced) {
      // Muxed browser playback needs an embedded audio track when available.
      score += fmt.is_muxed ? 900 : -400;
    } else {
      score += fmt.is_muxed ? -50 : 120;
    }

    if (h <= targetHeight) {
      score += 500 - (targetHeight - h) * 0.4;
    } else {
      score -= (h - targetHeight) * 0.8;
    }

    if (h <= 1080) {
      if (fam === "avc1") score += cap.supported ? 240 : -5000;
      else if (fam === "vp9") score += cap.supported ? 120 : -5000;
      else if (fam === "av01") score += cap.supported ? 30 : -5000;
    } else {
      if (fam === "vp9") score += 180;
      else if (fam === "av01") score += 160;
      else if (fam === "avc1") score += 80;
    }

    if ((Number(fmt.fps) || 30) >= 50 && cap.smooth) score += 45;
    return score;
  }

  async function rankStreamCandidates(formats, preferredQuality, videoMode) {
    const list = Array.isArray(formats) ? formats.filter((f) => Number(f.height) > 0 || f.is_muxed) : [];
    if (!list.length) return [];

    const targetHeight = qualityTargetHeight(preferredQuality);
    const probed = await Promise.all(
      list.map(async (fmt) => ({
        format: fmt,
        capability: await probeMediaCapability(fmt)
      }))
    );

    const supported = probed.filter((entry) => entry.capability.supported);
    const pool = supported.length ? supported : probed;
    pool.sort((a, b) => (
      scoreFormatCandidate(b.format, b.capability, targetHeight, videoMode) -
      scoreFormatCandidate(a.format, a.capability, targetHeight, videoMode)
    ));

    // Deduplicate by itag while ensuring muxed progressive fallback trails at the end.
    const seen = new Set();
    const ordered = [];
    for (const item of pool) {
      const key = item.format.itag ?? `${item.format.height}_${item.format.codec}_${item.format.is_muxed}`;
      if (seen.has(key)) continue;
      seen.add(key);
      ordered.push(item);
    }
    return ordered;
  }

  function parseVttTimestamp(raw) {
    const clean = String(raw || "").trim().replace(",", ".");
    const parts = clean.split(":").map((p) => Number(p));
    if (parts.some((n) => !Number.isFinite(n))) return 0;
    if (parts.length === 3) return Math.round((parts[0] * 3600 + parts[1] * 60 + parts[2]) * 1000);
    if (parts.length === 2) return Math.round((parts[0] * 60 + parts[1]) * 1000);
    return 0;
  }

  function parseVttCues(vttText) {
    const lines = String(vttText || "").replace(/\r\n/g, "\n").split("\n");
    const cues = [];
    let i = 0;
    while (i < lines.length) {
      const line = lines[i].trim();
      if (!line || line === "WEBVTT" || line.startsWith("NOTE") || line.startsWith("STYLE")) {
        i++;
        continue;
      }
      let timeLine = line;
      if (!timeLine.includes("-->") && i + 1 < lines.length && lines[i + 1].includes("-->")) {
        i++;
        timeLine = lines[i].trim();
      }
      if (!timeLine.includes("-->")) {
        i++;
        continue;
      }
      const [startRaw, endRawPart] = timeLine.split("-->");
      const endRaw = (endRawPart || "").trim().split(/\s+/)[0];
      const startMs = parseVttTimestamp(startRaw);
      const endMs = parseVttTimestamp(endRaw);
      i++;
      const textLines = [];
      while (i < lines.length && lines[i].trim() !== "") {
        textLines.push(lines[i].replace(/<[^>]+>/g, "").trim());
        i++;
      }
      const text = textLines.filter(Boolean).join("\n");
      if (text && endMs > startMs) cues.push({ startMs, endMs, text });
    }
    return cues;
  }

  function groupVttIntoParagraphs(vttText) {
    const cues = parseVttCues(vttText);
    const paragraphs = [];
    let prevLines = [];
    let curStart = 0;
    let curEnd = 0;
    let curText = "";

    for (const cue of cues) {
      const cueLines = String(cue.text || "").split("\n").map((s) => s.trim()).filter(Boolean);
      if (!cueLines.length) continue;
      let keepFrom = 0;
      const maxOverlap = Math.min(prevLines.length, cueLines.length);
      for (let k = maxOverlap; k >= 1; k--) {
        if (prevLines.slice(-k).join("\n") === cueLines.slice(0, k).join("\n")) {
          keepFrom = k;
          break;
        }
      }
      prevLines = cueLines;
      const piece = cueLines.slice(keepFrom).join(" ").trim();
      if (!piece) {
        if (curText) curEnd = Math.max(curEnd, cue.endMs);
        continue;
      }
      if (curText && cue.startMs - curEnd >= 1800) {
        paragraphs.push({ index: paragraphs.length, startMs: curStart, endMs: curEnd, text: curText });
        curText = "";
      }
      if (!curText) {
        curStart = cue.startMs;
        curEnd = cue.endMs;
        curText = piece;
      } else {
        if (!curText.endsWith(piece)) curText += (curText.endsWith(" ") ? "" : " ") + piece;
        curEnd = Math.max(curEnd, cue.endMs);
      }
      if ((/[.!?。！？]$/.test(curText) && curText.length >= 40) || curText.length >= 180) {
        paragraphs.push({ index: paragraphs.length, startMs: curStart, endMs: curEnd, text: curText });
        curText = "";
      }
    }
    if (curText) {
      paragraphs.push({ index: paragraphs.length, startMs: curStart, endMs: curEnd, text: curText });
    }
    return paragraphs;
  }

  function formatMmSs(ms) {
    const secs = Math.max(0, Math.floor((ms || 0) / 1000));
    return `${String(Math.floor(secs / 60)).padStart(2, "0")}:${String(secs % 60).padStart(2, "0")}`;
  }

  function normalizeSnapState(snap) {
    if (!snap) return "";
    if (typeof snap.status === "string") return snap.status.toLowerCase();
    if (snap.status && typeof snap.status.state === "string") return snap.status.state.toLowerCase();
    if (typeof snap.state === "string") return snap.state.toLowerCase();
    return "";
  }

  function isPlayingState(snap) {
    return normalizeSnapState(snap) === "playing";
  }

  class YouTubeCinemaAxis {
    constructor() {
      this.root = null;
      this.hooks = {};
      this.eventsBound = false;

      this.activeTab = "home";
      this.drawerOpen = true;
      this.drawerMode = "related";
      this.theater = false;
      this.hideShorts = true;

      this.currentVideo = null;
      this.videoMeta = null;
      this.loadingVideoId = null;
      this.loadSeq = 0;
      this.qualitySeq = 0;
      this.cancelQualityStage = null;
      this.searchSeq = 0;
      this.backendPlay = null;
      this.recovery = { attempts: 0, retryTimer: null, label: null, stallTimers: new Map() };

      this.homeSections = [];
      this.homeLoaded = false;
      this.homeLoading = false;
      this.homeContinuation = null;
      this.homeLoadingMore = false;
      this.homeObserver = null;
      this.homeFeedSeq = 0;
      this.lastMirroredMuxedState = null;
      this.related = [];
      this.searchResults = [];
      this.lastSearchQuery = "";
      this.subscriptions = [];
      this.subFeed = [];
      this.watchLater = [];

      this.sponsorSegments = [];
      this.skippedUuids = new Set();
      this.sponsorCategories = new Set(["sponsor", "selfpromo", "interaction", "intro", "outro"]);
      this.abLoop = null;
      this.pendingA = null;
      this.abLoopInFlight = 0;
      this.playbackRate = 1.0;

      this.volumeState = { volume: 0.85, muted: false };
      this.latestSnapshot = null;

      this.stream = {
        catalog: null,
        candidates: [],
        candidateIdx: 0,
        activeFormat: null,
        activeQuality: "1080p",
        preferredQuality: "1080p",
        videoMode: "muxed_browser",
        audioOnly: false,
        pendingSeekMs: null,
        pendingAutoplay: true
      };

      this.sync = {
        anchor: null,
        syncEpoch: 0,
        driftStreak: 0,
        lastNudgeAt: 0,
        lastHardSeekAt: 0,
        rvfcId: null,
        fallbackTimer: null,
        endedReportedEpoch: null
      };

      this.captions = {
        tracks: [],
        enabled: false,
        activeLang: null,
        requestSeq: 0,
        cues: [],
        vttBlobUrl: null,
        lastText: ""
      };

      this.talkTranslate = {
        enabled: false,
        open: false,
        theme: "light",
        easyJa: false,
        targetLang: "Japanese",
        status: null,
        statusCheckedAt: 0,
        statusLoading: false,
        starting: false,
        videoId: null,
        captionsLoading: false,
        captionsError: null,
        paragraphs: [],
        translations: new Map(),
        inFlight: new Set(),
        errors: new Map(),
        expandedOrig: new Set()
      };

      this.audioTap = {
        ctx: null,
        analyser: null,
        source: null,
        bins: null,
        rafId: null
      };

      this.prefetchAbort = null;
      this.progressMap = new Map();
      this.progressLoaded = false;
      this.lastProgressSaveAt = 0;
      this.commentsCache = new Map();
      this.commentsLoadingId = null;
      this.channelPage = { id: null, name: "", items: [], loading: false };
      this.cornerMiniActive = false;
      this.cornerMiniSlot = null;
      this.videoElRef = null;
      this.companionAudioEl = null;
      this.companionVideoId = null;
      this.handoffPending = false;
      this.loopSingle = false;
      this.streamPrefetchInflight = new Set();
      this.scrubbing = false;
      this.previewPosMs = 0;
      this.previewPlaying = false;
      this.previewTick = null;
      this.glowRaf = null;
      this.lastGlowAt = 0;
      this.settingsOpen = false;
      this.settingsPage = "home";
      this.contextMenuOpen = false;
      this.statsOpen = false;
      this.statsTimer = null;
      this.idleTimer = null;
      this.controlsIdle = false;
      this.pointerInControls = false;
      this.bezelTimer = null;
      this.clickPlayTimer = null;
      this.suppressNextCanvasClick = false;
      this.sampleCanvas = document.createElement("canvas");
      this.sampleCanvas.width = 24;
      this.sampleCanvas.height = 14;
    }

    mount(root, hooks = {}) {
      this.root = root;
      this.hooks = hooks || {};
      this.bindApiEventsOnce();
      this.renderShell();
    }

    bindApiEventsOnce() {
      if (this.eventsBound) return;
      this.eventsBound = true;

      if (RYTM.api && typeof RYTM.api.on === "function") {
        RYTM.api.on("state", (snap) => this.onBackendState(snap));
        RYTM.api.on("video_sync", (frame) => this.onVideoSyncFrame(frame));
      }

      const onFullscreenChange = () => {
        const active = Boolean(fullscreenElement());
        RYTM.api?.ipc?.("fullscreen", { enabled: active });
        const frame = this.root?.querySelector("#ytPlayerFrame");
        if (frame) frame.classList.toggle("is-fullscreen", active);
        this.closeMenus();
        this.wakePlayerControls();
        this.syncFullscreenUi(active);
      };
      document.addEventListener("fullscreenchange", onFullscreenChange);
      document.addEventListener("webkitfullscreenchange", onFullscreenChange);

      document.addEventListener("pointerdown", (e) => {
        this.suppressNextCanvasClick = false;
        const settingsDismissed = this.settingsOpen &&
          !e.target?.closest?.("#ytSettingsMenu, #ytSettingsBtn, #ytRatePill, #ytAbPill");
        const contextDismissed = this.contextMenuOpen && !e.target?.closest?.("#ytContextMenu");
        if (settingsDismissed) this.closeSettingsMenu();
        if (contextDismissed) this.closeContextMenu();
        const frame = this.root?.querySelector("#ytPlayerFrame");
        if ((settingsDismissed || contextDismissed) && e.button === 0 && frame?.contains(e.target) &&
            !e.target?.closest?.(CANVAS_CLICK_EXCLUSIONS)) {
          this.suppressNextCanvasClick = true;
          clearTimeout(this.clickPlayTimer);
        }
      }, true);

      document.addEventListener("keydown", (e) => {
        if (e.isComposing || e.keyCode === 229) return;
        if (e.key !== "Escape") return;
        if (this.settingsOpen) this.closeSettingsMenu({ restoreFocus: true });
        else if (this.contextMenuOpen) this.closeContextMenu();
        else if (this.statsOpen) this.toggleStatsForNerds(false);
        else if (this.isPlayerFullscreen()) this.toggleFullscreen();
        else return;
        e.preventDefault();
        e.stopPropagation();
      }, true);
    }

    setConfig(cfg) {
      if (!cfg) return;
      const prevHideShorts = this.hideShorts;
      if (typeof cfg.hide_shorts === "boolean") {
        this.hideShorts = cfg.hide_shorts;
      }
      if (cfg.video_preferred_quality) {
        this.stream.preferredQuality = normalizeQuality(cfg.video_preferred_quality);
      }
      if (!this.latestSnapshot?.video_mode && typeof cfg.video_sync_native_audio === "boolean") {
        this.stream.videoMode = cfg.video_sync_native_audio ? "synced_native" : "muxed_browser";
      }
      this.sponsorCategories = new Set(
        Array.isArray(cfg.sponsorblock_video_categories)
          ? cfg.sponsorblock_video_categories
          : ["sponsor", "selfpromo", "interaction", "intro", "outro"]
      );
      if (cfg.talk_translate && typeof cfg.talk_translate === "object") {
        this.talkTranslate.enabled = Boolean(cfg.talk_translate.enabled);
        this.talkTranslate.easyJa = Boolean(cfg.talk_translate.easy_japanese);
        this.talkTranslate.theme = cfg.talk_translate.theme === "dark" ? "dark" : "light";
        if (cfg.talk_translate.target_lang) {
          this.talkTranslate.targetLang = cfg.talk_translate.target_lang;
        }
        const talkBtn = this.root?.querySelector("#ytTalkBtn");
        if (talkBtn) {
          talkBtn.classList.toggle("hidden", !(this.talkTranslate.enabled || this.talkTranslate.open));
        }
        this.renderTalkTranslatePanel();
      }

      const hsBtn = this.root?.querySelector("#ytHideShortsBtn");
      if (hsBtn) {
        hsBtn.classList.toggle("on", this.hideShorts);
        hsBtn.setAttribute("aria-checked", String(this.hideShorts));
      }

      this.syncQualityUi();

      if (prevHideShorts !== this.hideShorts) {
        this.onHideShortsUpdated();
      }
    }

    filterShorts(items) {
      if (!Array.isArray(items)) return [];
      return this.hideShorts ? items.filter((item) => item && !item.is_short) : items.slice();
    }

    onHideShortsUpdated() {
      if (this.activeTab === "cinema" && this.currentVideo) {
        this.renderDrawerBody();
      } else if (this.activeTab === "search" && this.lastSearchQuery) {
        this.runSearch(this.lastSearchQuery);
        return;
      } else if (this.activeTab === "home") {
        this.loadHomeFeed(true);
        return;
      }
      if (this.activeTab !== "cinema") {
        this.renderActiveTab();
      }
    }

    setTab(tab) {
      this.activeTab = tab || "home";
      this.syncTabButtons();
      this.renderActiveTab();
      if (this.activeTab === "home" && !this.homeLoaded) this.loadHomeFeed();
      if (this.activeTab === "subscriptions") this.loadSubscriptions();
      if (this.activeTab === "watch-later") this.loadWatchLater();
    }

    syncTabButtons() {
      document.querySelectorAll("#youtubeNav [data-yt-tab]").forEach((btn) => {
        btn.classList.toggle("active", btn.dataset.ytTab === this.activeTab);
      });
      this.root?.querySelectorAll("[data-yt-sub]").forEach((btn) => {
        btn.classList.toggle("active", btn.dataset.ytSub === this.activeTab);
        if (btn.dataset.ytSub === "search") {
          const hasSearch = Boolean(this.lastSearchQuery || this.searchResults.length || this.activeTab === "search");
          btn.classList.toggle("hidden", !hasSearch);
        } else if (btn.dataset.ytSub === "channel") {
          const hasChannel = Boolean(this.channelPage.id || this.activeTab === "channel");
          btn.classList.toggle("hidden", !hasChannel);
          if (this.channelPage.name) btn.textContent = this.channelPage.name;
        }
      });
    }

    async activate(initialVideoId, startPositionMs = null, opts = {}) {
      if (!this.root) return;
      if (opts.notifyBackend === false && initialVideoId && this.backendPlay?.seq === this.loadSeq &&
          initialVideoId !== this.currentVideo?.id) return;
      this.bindApiEventsOnce();
      if (!this.root.querySelector(".yt-axis")) {
        this.renderShell();
      }

      // Never await subs/watch-later/progress before painting Cinema & binding video.
      this.loadSubscriptions();
      this.loadWatchLater();
      if (!this.progressLoaded) this.loadProgressMap();
      if (this.cornerMiniActive) this.detachCornerMini();

      if (initialVideoId) {
        const hasAbLoopOpt = Object.prototype.hasOwnProperty.call(opts, "abLoop") && opts.abLoop !== undefined;
        const handoffAb = normalizeAbLoop(opts.abLoop);
        const applyHandoffAbLoop = () => {
          if (handoffAb) {
            this.pendingA = null;
            this.abLoop = handoffAb;
            this.syncAbLoopUi();
            this.renderScrubMarkers();
          } else if (hasAbLoopOpt && this.abLoop !== null && this.pendingA === null) {
            this.abLoop = null;
            this.syncAbLoopUi();
            this.renderScrubMarkers();
          }
        };
        if (this.loadingVideoId === initialVideoId) {
          applyHandoffAbLoop();
          if (typeof startPositionMs === "number") {
            this.stream.pendingSeekMs = startPositionMs;
          }
          this.startGlowLoop();
          return;
        }
        if (this.currentVideo && this.currentVideo.id === initialVideoId) {
          applyHandoffAbLoop();
          this.setTab("cinema");
          const videoEl = this.getVideoEl();
          if (!RYTM.api.previewMode && videoEl && !videoEl.hasAttribute("src") && !this.stream.audioOnly) {
            this.loadingVideoId = initialVideoId;
            this.resolveAndBindVideo(initialVideoId, startPositionMs, this.loadSeq);
          } else if (typeof startPositionMs === "number" && Math.abs(this.getCurrentPositionMs() - startPositionMs) > 350) {
            this.seekToMs(startPositionMs, { notifyBackend: false });
          } else if (!RYTM.api.previewMode && videoEl && videoEl.paused && this.isBackendOrLocalPlaying()) {
            videoEl.play().catch(() => {});
          }
        } else {
          this.loadVideoById(initialVideoId, startPositionMs, opts);
        }
      } else if (!this.currentVideo) {
        this.setTab("home");
      } else {
        this.setTab("cinema");
        if (typeof startPositionMs === "number" && Math.abs(this.getCurrentPositionMs() - startPositionMs) > 350) {
          this.seekToMs(startPositionMs, { notifyBackend: false });
        }
      }

      this.startGlowLoop();
    }

    deactivate() {
      this.disconnectHomeObserver();
      this.closeMenus();
      this.toggleStatsForNerds(false);
      ++this.qualitySeq;
      this.cancelQualityStage?.();
      clearTimeout(this.idleTimer);
      clearTimeout(this.bezelTimer);
      clearTimeout(this.clickPlayTimer);
      this.saveCurrentProgress(true);
      const videoEl = this.getVideoEl();
      if (videoEl && !videoEl.paused && !this.cornerMiniActive) {
        videoEl.pause();
      }
      this.previewPlaying = false;
      clearInterval(this.previewTick);
      if (!this.cornerMiniActive) {
        if (this.recovery.retryTimer !== null && videoEl) this.releaseMediaSource(videoEl);
        this.clearStreamRecovery();
        this.stopSyncLoop();
        this.stopAudioTap();
        this.stopCompanionAudio({ clearSrc: false });
      }
      cancelAnimationFrame(this.glowRaf);
      this.glowRaf = null;
    }

    getVideoEl() {
      if (this.videoElRef && this.videoElRef.isConnected) return this.videoElRef;
      return this.root?.querySelector("#ytVideoEl") || document.getElementById("ytVideoEl") || null;
    }

    attachCornerMini(containerEl) {
      const slot = containerEl?.querySelector?.("#cornerMiniVideoSlot") || containerEl;
      const videoEl = this.getVideoEl();
      if (!slot || !videoEl || !this.currentVideo) return false;
      if (this.cornerMiniSlot === slot && videoEl.parentElement === slot) {
        this.cornerMiniActive = true;
        return true;
      }
      const shouldResume = !videoEl.paused || this.isBackendOrLocalPlaying();
      if (typeof slot.moveBefore === "function") {
        try { slot.moveBefore(videoEl, null); } catch (_) { slot.appendChild(videoEl); }
      } else {
        slot.appendChild(videoEl);
      }
      this.videoElRef = videoEl;
      this.cornerMiniSlot = slot;
      this.cornerMiniActive = true;
      if (shouldResume && videoEl.paused && !RYTM.api.previewMode) {
        videoEl.play().catch(() => {});
      }
      if (this.isSyncedNative()) this.startSyncLoop();
      return true;
    }

    detachCornerMini() {
      const videoEl = this.getVideoEl();
      const frame = this.root?.querySelector("#ytPlayerFrame");
      const poster = this.root?.querySelector("#ytPreviewPoster");
      this.cornerMiniActive = false;
      this.cornerMiniSlot = null;
      if (videoEl && frame && videoEl.parentElement !== frame) {
        const shouldResume = !videoEl.paused || this.isBackendOrLocalPlaying();
        if (typeof frame.moveBefore === "function") {
          try { frame.moveBefore(videoEl, poster || null); } catch (_) { frame.insertBefore(videoEl, poster || null); }
        } else {
          frame.insertBefore(videoEl, poster || null);
        }
        if (shouldResume && videoEl.paused && !RYTM.api.previewMode) {
          videoEl.play().catch(() => {});
        }
      }
      return true;
    }

    isSyncedNative() {
      return !RYTM.api.previewMode && this.stream.videoMode === "synced_native";
    }

    isBackendOrLocalPlaying() {
      if (RYTM.api.previewMode) return this.previewPlaying;
      if (this.isSyncedNative()) {
        if (this.sync.anchor && this.sync.anchor.media_id === this.currentVideo?.id) {
          return this.sync.anchor.running;
        }
        return this.latestSnapshot?.current_video?.id === this.currentVideo?.id && isPlayingState(this.latestSnapshot);
      }
      const videoEl = this.getVideoEl();
      return Boolean(videoEl && !videoEl.paused);
    }

    getCurrentPositionMs() {
      if (RYTM.api.previewMode) {
        return Math.floor(this.previewPosMs);
      }
      if (this.stream.pendingSeekMs !== null) return this.stream.pendingSeekMs;
      if (this.isSyncedNative() && this.sync.anchor && this.sync.anchor.media_id === this.currentVideo?.id) {
        const a = this.sync.anchor;
        if (a.running) {
          const elapsed = (performance.now() - a.receivedPerfMs) * (a.rate || this.playbackRate || 1.0);
          const dur = this.currentVideo?.duration_ms || 0;
          const est = a.media_pts_ms + elapsed;
          return Math.floor(dur > 0 ? Math.min(dur, est) : est);
        }
        return Math.floor(a.media_pts_ms);
      }
      const videoEl = this.getVideoEl();
      if (videoEl && Number.isFinite(videoEl.currentTime)) {
        return Math.floor(videoEl.currentTime * 1000);
      }
      return Math.floor(this.previewPosMs);
    }

    getDurationMs() {
      const videoEl = this.getVideoEl();
      if (!RYTM.api.previewMode && this.isCurrentMedia(videoEl) && Number.isFinite(videoEl.duration) && videoEl.duration > 0) {
        return Math.floor(videoEl.duration * 1000);
      }
      return this.currentVideo?.duration_ms || 0;
    }

    findKnownVideo(id) {
      if (!id) return null;
      const pools = [
        this.related,
        this.searchResults,
        this.subFeed,
        this.watchLater,
        ...this.homeSections.map((s) => s.items || [])
      ];
      for (const pool of pools) {
        const hit = (pool || []).find((v) => v && v.id === id);
        if (hit) return hit;
      }
      const snapVid = this.latestSnapshot?.current_video;
      if (snapVid && snapVid.id === id) return snapVid;
      const snapTr = this.latestSnapshot?.current_track;
      if (snapTr && snapTr.id === id) {
        return {
          id: snapTr.id,
          title: snapTr.title,
          channel: snapTr.artist,
          channel_id: snapTr.artist_id || null,
          channel_avatar: null,
          duration_ms: snapTr.duration_ms || 0,
          view_count_text: null,
          published_text: null,
          thumbnail_url: snapTr.thumbnail_url,
          description: null,
          is_short: false,
          chapters: []
        };
      }
      return null;
    }

    async loadVideoById(id, startPositionMs = null, { notifyBackend = true, videoHint = null, abLoop = null } = {}) {
      const previousSeq = this.loadSeq;
      const seq = ++this.loadSeq;
      ++this.qualitySeq;
      this.cancelQualityStage?.();
      if (this.currentVideo?.id !== id) this.saveCurrentProgress(true, previousSeq);
      this.clearStreamRecovery();
      this.recovery.attempts = 0;
      this.stopSyncLoop();
      const oldEl = this.getVideoEl();
      if (oldEl) {
        this.releaseMediaSource(oldEl);
        delete oldEl.dataset.videoId;
        oldEl.dataset.loadSeq = String(seq);
        oldEl.querySelectorAll("track").forEach((track) => track.remove());
      }
      this.stopCompanionAudio({ clearSrc: true });
      if (this.captions.vttBlobUrl) URL.revokeObjectURL(this.captions.vttBlobUrl);
      this.captions.vttBlobUrl = null;
      clearInterval(this.previewTick);
      this.previewPlaying = false;
      clearTimeout(this.clickPlayTimer);
      this.suppressNextCanvasClick = false;
      this.loadingVideoId = id;
      this.closeMenus();
      this.skippedUuids.clear();
      this.pendingA = null;
      this.abLoop = normalizeAbLoop(abLoop);
      this.sponsorSegments = [];
      this.sync.anchor = null;
      this.sync.driftStreak = 0;
      this.sync.endedReportedEpoch = null;
      this.stream.catalog = null;
      this.stream.candidates = [];
      this.stream.candidateIdx = 0;
      this.stream.activeFormat = null;
      this.stream.audioOnly = false;
      this.lastProgressSaveAt = 0;
      const resumedMs = (startPositionMs === null || startPositionMs === undefined)
        ? this.getResumeMs(id)
        : null;
      const initialPosMs = typeof startPositionMs === "number"
        ? Math.max(0, startPositionMs)
        : (resumedMs || 0);
      this.stream.pendingSeekMs = initialPosMs;
      this.stream.pendingAutoplay = true;
      this.captions.tracks = [];
      this.captions.cues = [];
      this.captions.lastText = "";
      this.videoMeta = null;

      if (resumedMs && resumedMs > 5000) {
        this.hooks.toast && this.hooks.toast("info", tr("yt_resume_from", "Resuming from {time}", { time: fmtTime(resumedMs) }));
      }

      if (this.prefetchAbort) {
        try { this.prefetchAbort.abort(); } catch (_) {}
        this.prefetchAbort = null;
      }

      const seed = (videoHint?.id === id ? videoHint : this.findKnownVideo(id)) || {
        id,
        title: tr("yt_loading_video", "Loading video..."),
        channel: "",
        channel_id: null,
        channel_avatar: null,
        duration_ms: 0,
        view_count_text: null,
        published_text: null,
        thumbnail_url: RYTM.svgArt ? RYTM.svgArt("#1b2130", "#4b7be5", "CINEMA") : "",
        description: "",
        is_short: false,
        chapters: []
      };

      this.currentVideo = seed;
      this.lastMirroredMuxedState = null;
      this.previewPosMs = this.stream.pendingSeekMs;
      this.activeTab = "cinema";
      this.disconnectHomeObserver();
      // Bug fix: renderShell() mounts #ytCinemaContainer hidden while cinema is not the
      // active tab. Flip visibility explicitly here so a fresh load paints the Cinema
      // stage immediately (existing #ytVideoEl DOM is preserved by ensureCinemaDom()).
      const cinemaWrap = this.root?.querySelector("#ytCinemaContainer");
      const tabWrap = this.root?.querySelector("#ytTabContainer");
      if (cinemaWrap) cinemaWrap.classList.remove("hidden");
      if (tabWrap) tabWrap.classList.add("hidden");
      const mainContent = document.getElementById("mainContent");
      if (mainContent) mainContent.scrollTop = 0;
      if (this.root) this.root.scrollTop = 0;
      this.syncTabButtons();
      this.ensureCinemaDom();
      this.syncCinemaMetaDom();
      this.syncAbLoopUi();
      this.renderScrubMarkers();
      this.renderDrawerBody();
      this.setOverlayState({ loading: true, error: null });
      this.updateTimelineHud();
      this.startGlowLoop();

      if (notifyBackend) {
        const command = { video: seed, video_id: id, axis: "youtube", position_ms: Math.round(initialPosMs) };
        const promise = (this.backendPlay?.promise ?? Promise.resolve()).then(async () => {
          if (seq !== this.loadSeq) return;
          const snap = await RYTM.api.play(command);
          if (seq === this.loadSeq && snap) this.onBackendState(snap);
        }).catch(() => {}).finally(() => {
          if (this.backendPlay?.seq === seq) this.backendPlay = null;
        });
        this.backendPlay = { seq, promise };
      }

      // Launch stream binding, video details, and SponsorBlock concurrently.
      this.resolveAndBindVideo(id, initialPosMs, seq);

      RYTM.api.getYoutubeVideo(id).then((details) => {
        if (seq !== this.loadSeq || !details || !details.video) return;
        if (details.video.id !== id) return;
        this.currentVideo = details.video;
        this.related = Array.isArray(details.related) ? details.related : [];
        this.videoMeta = {
          like_count_text: details.like_count_text || details.video.like_count_text || null,
          subscriber_count_text: details.subscriber_count_text || details.video.subscriber_count_text || null,
          is_live: Boolean(details.is_live || details.video.is_live)
        };
        if (Array.isArray(details.captions) && details.captions.length && !this.captions.tracks.length) {
          this.setCaptionTracks(details.captions);
        }
        this.syncCinemaMetaDom();
        this.renderScrubMarkers();
        this.renderDrawerBody();
        this.updateTimelineHud();
        this.prefetchTopRelated();
      }).catch((err) => {
        if (seq !== this.loadSeq) return;
        this.hooks.toast && this.hooks.toast("error", err?.message || "Failed to load video details");
      });

      RYTM.api.getSponsorBlock(id, "youtube").then((sb) => {
        if (seq !== this.loadSeq) return;
        this.sponsorSegments = (sb && sb.segments) || [];
        this.renderScrubMarkers();
      }).catch(() => {
        if (seq !== this.loadSeq) return;
        this.sponsorSegments = [];
        this.renderScrubMarkers();
      });
    }

    prefetchTopRelated() {
      const next = this.filterShorts(this.related)[0];
      if (!next || !next.id || !RYTM.api.prefetchMedia) return;
      if (this.prefetchAbort) {
        try { this.prefetchAbort.abort(); } catch (_) {}
      }
      this.prefetchAbort = new AbortController();
      RYTM.api.prefetchMedia(next.id, true, this.prefetchAbort.signal).catch(() => {});
    }

    getCachedStreamCatalog(id) {
      if (!id) return null;
      const entry = STREAM_CATALOG_CACHE.get(id);
      if (!entry) return null;
      if (Date.now() - entry.at > STREAM_CATALOG_CACHE_TTL_MS) {
        STREAM_CATALOG_CACHE.delete(id);
        return null;
      }
      return entry.catalog;
    }

    cacheStreamCatalog(id, catalog) {
      if (!id || !catalog || !Array.isArray(catalog.formats) || !catalog.formats.length) return;
      STREAM_CATALOG_CACHE.delete(id);
      STREAM_CATALOG_CACHE.set(id, { catalog, at: Date.now() });
      while (STREAM_CATALOG_CACHE.size > STREAM_CATALOG_CACHE_MAX) {
        const oldest = STREAM_CATALOG_CACHE.keys().next().value;
        STREAM_CATALOG_CACHE.delete(oldest);
      }
    }

    prefetchVideo(id) {
      if (!id || typeof RYTM.api?.getYoutubeStreams !== "function") return;
      if (this.getCachedStreamCatalog(id) || this.streamPrefetchInflight.has(id)) return;
      this.streamPrefetchInflight.add(id);
      const jobs = [
        RYTM.api.getYoutubeStreams(id)
          .then((catalog) => this.cacheStreamCatalog(id, catalog))
          .catch(() => {})
      ];
      if (typeof RYTM.api?.prefetchMedia === "function") {
        jobs.push(RYTM.api.prefetchMedia(id, true).catch(() => {}));
      }
      Promise.all(jobs).finally(() => this.streamPrefetchInflight.delete(id));
    }

    async resolveAndBindVideo(id, startPositionMs, seq) {
      let catalog = this.getCachedStreamCatalog(id);
      let ranked = [];
      try {
        if (!catalog) catalog = await RYTM.api.getYoutubeStreams(id);
        if (seq !== this.loadSeq) return;
        this.cacheStreamCatalog(id, catalog);
        this.stream.catalog = catalog;
        if (catalog?.captions?.length) this.setCaptionTracks(catalog.captions);

        let quality;
        let mode;
        do {
          quality = this.stream.preferredQuality;
          mode = this.stream.videoMode;
          ranked = await rankStreamCandidates(catalog?.formats, quality, mode);
          if (seq !== this.loadSeq) return;
        } while (quality !== this.stream.preferredQuality || mode !== this.stream.videoMode);
      } catch (_) {
        if (seq !== this.loadSeq) return;
      }

      this.stream.candidates = ranked;
      this.stream.activeQuality = this.stream.preferredQuality;
      this.loadingVideoId = null;
      const position = this.stream.pendingSeekMs ?? startPositionMs;
      if (RYTM.api.previewMode) {
        this.stream.activeFormat = ranked[0]?.format || null;
        this.bindPreviewStream(position);
      } else {
        this.bindCandidateAt(0, position, seq);
      }
    }

    bindPreviewStream(startPositionMs) {
      const videoEl = this.getVideoEl();
      const previewPoster = this.root?.querySelector("#ytPreviewPoster");
      if (!videoEl || !this.currentVideo) return;

      clearInterval(this.previewTick);
      this.stopSyncLoop();
      this.stopAudioTap();
      videoEl.dataset.videoId = this.currentVideo.id;
      videoEl.dataset.loadSeq = String(this.loadSeq);
      this.stream.pendingSeekMs = null;
      if (previewPoster) previewPoster.classList.remove("hidden");
      this.setOverlayState({ loading: false, error: null });

      this.previewPosMs = typeof startPositionMs === "number" ? Math.max(0, startPositionMs) : 0;
      this.previewPlaying = true;
      this.syncPlayPauseUi();
      this.syncVolumeUi();
      this.syncQualityUi();

      this.previewTick = setInterval(() => {
        if (!this.previewPlaying || !this.currentVideo) return;
        this.previewPosMs += Math.round(120 * this.playbackRate);
        const dur = this.currentVideo.duration_ms || 258000;
        if (this.abLoop && this.previewPosMs >= this.abLoop[1]) {
          this.previewPosMs = this.abLoop[0];
        } else if (this.previewPosMs >= dur) {
          this.previewPosMs = 0;
        }
        this.checkSponsorBlock(this.previewPosMs);
        this.updateTimelineHud();
      }, 120);
      this.updateTimelineHud();
    }

    isCurrentMedia(el, seq = this.loadSeq) {
      return Boolean(this.currentVideo && el?.dataset.loadSeq === String(seq) &&
        el.dataset.videoId === this.currentVideo.id &&
        (el === this.getVideoEl() || el === this.companionAudioEl));
    }

    releaseMediaSource(el) {
      this.clearStallWatchdog(el);
      el.pause();
      if (el.hasAttribute("src")) {
        el.removeAttribute("src");
        el.load();
      }
    }

    replaceVideoElement(oldEl, nextEl, seq, keepTracks = false) {
      const parent = oldEl.parentNode;
      if (!parent) return false;
      this.stopSyncLoop();
      this.stopAudioTap();
      this.audioTap.source?.disconnect();
      this.audioTap.source = null;
      if (keepTracks) {
        oldEl.querySelectorAll("track").forEach((track) => nextEl.appendChild(track));
      }
      nextEl.dataset.loadSeq = String(seq);
      nextEl.dataset.videoId = this.currentVideo.id;
      nextEl.id = oldEl.id;
      parent.replaceChild(nextEl, oldEl);
      this.videoElRef = nextEl;
      this.releaseMediaSource(oldEl);
      nextEl.querySelectorAll("track").forEach((track) => { track.track.mode = "hidden"; });
      this.bindVideoElementEvents(nextEl);
      return true;
    }

    bindCandidateAt(idx, startPositionMs, seq, preservePlayState = true) {
      if (seq !== this.loadSeq || !this.currentVideo) return;
      const oldEl = this.getVideoEl();
      if (!oldEl) return;
      // Separate elements keep queued media events tied to their original source.
      const videoEl = document.createElement("video");
      videoEl.className = oldEl.className;
      videoEl.playsInline = true;
      videoEl.preload = "auto";
      if (!this.replaceVideoElement(oldEl, videoEl, seq, true)) return;

      this.root?.querySelector("#ytPreviewPoster")?.classList.add("hidden");
      clearInterval(this.previewTick);

      const candidate = this.stream.candidates[idx] || null;
      const genericQuality = this.recovery.attempts > 0 ? "360p" : this.stream.preferredQuality;
      const genericHeight = qualityTargetHeight(genericQuality);
      this.stream.candidateIdx = idx;
      this.stream.activeFormat = candidate?.format || (this.stream.catalog?.formats?.length
        ? { is_muxed: genericHeight <= 360 && this.stream.catalog.formats.some((format) => format.is_muxed && format.height <= genericHeight) }
        : null);
      this.stream.audioOnly = false;
      this.stream.pendingSeekMs = typeof startPositionMs === "number" ? Math.max(0, startPositionMs) : 0;
      this.stream.pendingAutoplay = preservePlayState;

      this.applyAudioOwnershipToElement(videoEl);
      this.setOverlayState({ loading: true });
      this.syncQualityUi();
      this.syncModeBadgeUi();
      this.syncVolumeUi();

      setMediaPlaybackRate(videoEl, this.playbackRate);
      videoEl.src = this.buildCandidateStreamUrl(candidate, genericQuality);
      videoEl.load();
      if (this.stream.pendingAutoplay) this.watchForStall(videoEl);
      this.syncCompanionAudioForFormat(videoEl, this.stream.pendingSeekMs);
      this.seekCompanionAudio(this.stream.pendingSeekMs / 1000);
      this.startSyncLoop();
    }

    shouldUseCompanionAudio() {
      return (
        !RYTM.api.previewMode &&
        !this.isSyncedNative() &&
        Boolean(this.currentVideo?.id) &&
        Boolean(this.stream.activeFormat && this.stream.activeFormat.is_muxed === false)
      );
    }

    ensureCompanionAudioEl(startPositionMs) {
      if (this.companionAudioEl?.isConnected) return this.companionAudioEl;
      const audio = document.createElement("audio");
      audio.id = "ytCompanionAudio";
      audio.preload = "auto";
      audio.style.display = "none";
      audio.dataset.loadSeq = String(this.loadSeq);
      audio.dataset.videoId = this.currentVideo.id;
      document.body.appendChild(audio);
      this.companionAudioEl = audio;
      this.companionVideoId = this.currentVideo.id;

      const on = (event, handler) => audio.addEventListener(event, () => {
        if (this.isCurrentMedia(audio) && this.companionVideoId === this.currentVideo.id &&
            !this.stream.audioOnly && this.recovery.retryTimer === null) handler();
      });
      on("loadedmetadata", () => {
        const videoEl = this.getVideoEl();
        const positionMs = this.stream.pendingSeekMs;
        const seconds = positionMs != null ? positionMs / 1000
          : videoEl?.readyState >= 1 ? videoEl.currentTime : startPositionMs / 1000;
        this.seekCompanionAudio(seconds);
        this.syncCompanionAudioState(videoEl);
      });
      on("canplay", () => {
        this.clearStallWatchdog(audio);
        const videoEl = this.getVideoEl();
        if (videoEl?.readyState >= 2) this.stream.pendingSeekMs = null;
        this.maybeAutoplayVideo(videoEl);
        this.syncCompanionAudioState(videoEl);
        this.syncBufferingOverlay(videoEl);
      });
      on("playing", () => {
        this.clearStallWatchdog(audio);
        this.syncBufferingOverlay(this.getVideoEl());
      });
      on("waiting", () => this.watchForStall(audio));
      on("stalled", () => this.watchForStall(audio));
      on("timeupdate", () => this.noteMediaProgress(audio));
      on("error", () => this.handleVideoLoadError(audio));
      audio.addEventListener("pause", () => this.clearStallWatchdog(audio));
      return audio;
    }

    stopCompanionAudio({ clearSrc = true } = {}) {
      const audio = this.companionAudioEl;
      if (!audio) return;
      this.clearStallWatchdog(audio);
      if (clearSrc) {
        this.companionVideoId = null;
        this.companionAudioEl = null;
        this.releaseMediaSource(audio);
        audio.remove();
      } else {
        audio.pause();
      }
    }

    syncCompanionAudioForFormat(videoEl, startPositionMs = 0) {
      if (!this.shouldUseCompanionAudio()) {
        this.stopCompanionAudio({ clearSrc: true });
        return;
      }
      const audio = this.ensureCompanionAudioEl(startPositionMs);
      audio.muted = Boolean(this.volumeState.muted);
      audio.volume = this.volumeState.volume;
      setMediaPlaybackRate(audio, this.playbackRate);
      if (!audio.hasAttribute("src")) {
        audio.src = RYTM.api.audioStreamUrl(this.currentVideo.id);
        audio.load();
      }
      if (this.stream.pendingAutoplay && audio.readyState < 3) this.watchForStall(audio);
      this.syncCompanionAudioState(videoEl);
    }

    seekCompanionAudio(seconds) {
      const audio = this.companionAudioEl;
      if (!this.shouldUseCompanionAudio() || !this.isCurrentMedia(audio) || audio.readyState < 1 ||
          !Number.isFinite(seconds)) return;
      audio.currentTime = Math.max(0, Number.isFinite(audio.duration) ? Math.min(audio.duration, seconds) : seconds);
    }

    syncCompanionAudioState(videoEl) {
      const audio = this.companionAudioEl;
      if (!videoEl || !this.shouldUseCompanionAudio() || !this.isCurrentMedia(audio)) return;
      const shouldPlay = this.recovery.retryTimer === null && !this.stream.audioOnly &&
        !videoEl.paused && !videoEl.ended && videoEl.readyState >= 2;
      if (shouldPlay && audio.paused) {
        audio.play().catch((err) => {
          if (err?.name !== "AbortError" && !videoEl.paused) this.handleVideoLoadError(audio);
        });
      } else if (!shouldPlay && !audio.paused) {
        audio.pause();
      }
    }

    applyAudioOwnershipToElement(videoEl) {
      if (!videoEl) return;
      if (this.isSyncedNative()) {
        videoEl.defaultMuted = true;
        videoEl.muted = true;
        this.stopAudioTap();
        this.stopCompanionAudio({ clearSrc: true });
      } else if (this.shouldUseCompanionAudio()) {
        videoEl.defaultMuted = true;
        videoEl.muted = true;
        this.stopAudioTap();
        const audio = this.companionAudioEl;
        if (this.isCurrentMedia(audio)) {
          audio.muted = this.volumeState.muted;
          audio.volume = this.volumeState.volume;
          setMediaPlaybackRate(audio, this.playbackRate);
        }
      } else {
        videoEl.defaultMuted = false;
        videoEl.muted = Boolean(this.volumeState.muted);
        videoEl.volume = Math.max(0, Math.min(1, Number(this.volumeState.volume ?? 0.85)));
        this.stopCompanionAudio({ clearSrc: true });
      }
    }

    async changeQuality(nextQuality) {
      const qualitySeq = ++this.qualitySeq;
      this.cancelQualityStage?.();
      const normalized = normalizeQuality(nextQuality);
      this.stream.preferredQuality = normalized;
      this.hooks.onQualityChange?.(normalized);
      if (!this.currentVideo || !this.stream.catalog?.formats?.length) return;

      const seq = this.loadSeq;
      const candidates = await rankStreamCandidates(this.stream.catalog.formats, normalized, this.stream.videoMode);
      if (seq !== this.loadSeq || qualitySeq !== this.qualitySeq || !candidates.length) return;

      const desired = candidates[0].format;
      if (RYTM.api.previewMode || desired.itag === this.stream.activeFormat?.itag) {
        this.stream.candidates = candidates;
        this.stream.candidateIdx = 0;
        this.stream.activeQuality = normalized;
        this.stream.activeFormat = desired;
        this.syncQualityUi();
        this.syncModeBadgeUi();
        return;
      }

      const videoEl = this.getVideoEl();
      if (!this.isCurrentMedia(videoEl) || this.stream.audioOnly || this.recovery.retryTimer !== null) return;
      const label = formatQualityLabel(normalized);
      const ja = RYTM.i18n?.getLocale?.() === "ja";
      this.showBezel(tr("yt_quality_switching", ja ? "{quality} に切替中..." : "Switching to {quality}...", { quality: label }));
      const swapped = await this.stageQualitySwap(candidates, normalized, seq, qualitySeq);
      if (!swapped && seq === this.loadSeq && qualitySeq === this.qualitySeq) {
        this.showBezel(tr("yt_quality_switch_error", ja ? "画質を切り替えられませんでした" : "Could not switch quality"));
      }
    }

    buildCandidateStreamUrl(candidate, genericQuality = this.stream.preferredQuality) {
      const fmt = candidate?.format || null;
      if (fmt?.itag) {
        return RYTM.api.videoStreamUrl(this.currentVideo.id, {
          itag: fmt.itag,
          quality: fmt.height ? `${fmt.height}p` : this.stream.preferredQuality
        });
      }
      return RYTM.api.videoStreamUrl(this.currentVideo.id, { quality: genericQuality });
    }

    async stageQualitySwap(candidates, quality, seq, qualitySeq) {
      const oldEl = this.getVideoEl();
      const parent = oldEl?.parentNode;
      const candidate = candidates[0];
      if (!parent || !candidate?.format?.itag) return false;

      const stage = document.createElement("video");
      stage.className = oldEl.className;
      stage.playsInline = true;
      stage.preload = "auto";
      stage.muted = true;

      const usable = () => stage.readyState >= 2 && stage.videoWidth > 0 && !stage.seeking;
      const ready = await new Promise((resolve) => {
        const events = ["loadeddata", "canplay", "seeked"];
        const onReady = () => { if (usable()) finish(true); };
        const onError = () => finish(false);
        const onMeta = () => {
          if (Number.isFinite(stage.duration)) {
            stage.currentTime = Math.min(stage.duration, this.getCurrentPositionMs() / 1000);
          }
        };
        const finish = (ok) => {
          clearTimeout(timer);
          stage.removeEventListener("loadedmetadata", onMeta);
          stage.removeEventListener("error", onError);
          events.forEach((event) => stage.removeEventListener(event, onReady));
          this.cancelQualityStage = null;
          if (!ok) this.releaseMediaSource(stage);
          resolve(ok);
        };
        const timer = setTimeout(() => finish(usable()), 4500);
        this.cancelQualityStage = onError;
        stage.addEventListener("loadedmetadata", onMeta);
        stage.addEventListener("error", onError);
        events.forEach((event) => stage.addEventListener(event, onReady));
        stage.src = this.buildCandidateStreamUrl(candidate);
        stage.load();
      });

      if (!ready || seq !== this.loadSeq || qualitySeq !== this.qualitySeq ||
          oldEl !== this.getVideoEl() || oldEl.parentNode !== parent || this.scrubbing) {
        this.releaseMediaSource(stage);
        return false;
      }

      const positionMs = this.getCurrentPositionMs();
      const wasPlaying = !oldEl.paused || (oldEl.readyState < 2 && this.stream.pendingAutoplay);
      if (Number.isFinite(stage.duration)) stage.currentTime = Math.min(stage.duration, positionMs / 1000);
      setMediaPlaybackRate(stage, this.playbackRate);

      if (!this.replaceVideoElement(oldEl, stage, seq, true)) {
        this.releaseMediaSource(stage);
        return false;
      }
      this.stream.candidates = candidates;
      this.stream.candidateIdx = 0;
      this.stream.activeFormat = candidate.format;
      this.stream.activeQuality = quality;
      this.stream.pendingSeekMs = null;
      this.stream.pendingAutoplay = wasPlaying;
      this.sync.driftStreak = 0;
      this.applyAudioOwnershipToElement(stage);
      this.syncCompanionAudioForFormat(stage, positionMs);
      this.startSyncLoop();
      this.maybeAutoplayVideo(stage);
      this.syncBufferingOverlay(stage);
      this.syncQualityUi();
      this.syncVolumeUi();
      this.syncPlayPauseUi();
      this.syncModeBadgeUi();
      this.updateBufferedHud();
      this.updateTimelineHud();
      return true;
    }

    clearStallWatchdog(el) {
      clearTimeout(this.recovery.stallTimers.get(el)?.timer);
      this.recovery.stallTimers.delete(el);
    }

    clearStreamRecovery() {
      for (const el of this.recovery.stallTimers.keys()) this.clearStallWatchdog(el);
      clearTimeout(this.recovery.retryTimer);
      this.recovery.retryTimer = null;
      this.recovery.label = null;
    }

    watchForStall(el) {
      if ((!this.stream.pendingAutoplay && el.paused) || el.ended || this.recovery.stallTimers.has(el)) return;
      const position = el.currentTime;
      const timer = setTimeout(() => {
        this.clearStallWatchdog(el);
        if (this.isCurrentMedia(el) && (this.stream.pendingAutoplay || !el.paused) && !el.ended &&
            (el.paused || Math.abs(el.currentTime - position) < 0.05)) {
          this.handleVideoLoadError(el, { stalled: true });
        }
      }, STREAM_STALL_MS);
      this.recovery.stallTimers.set(el, { timer, position });
      if (el.readyState < 3) this.setOverlayState({ loading: true });
    }

    noteMediaProgress(el) {
      const stall = this.recovery.stallTimers.get(el);
      if (!stall || el.paused || Math.abs(el.currentTime - stall.position) < 0.05) return;
      this.clearStallWatchdog(el);
      this.syncBufferingOverlay(this.getVideoEl());
    }

    syncBufferingOverlay(videoEl) {
      if (this.stream.audioOnly || this.recovery.retryTimer !== null) return;
      const audio = this.shouldUseCompanionAudio() ? this.companionAudioEl : null;
      const loading = videoEl?.readyState < 2 || Boolean(audio && audio.readyState < 2) ||
        [...this.recovery.stallTimers.keys()].some((el) => el.readyState < 3);
      if (!loading) this.recovery.label = null;
      this.setOverlayState({ loading });
    }

    handleVideoLoadError(el, { stalled = false } = {}) {
      const videoEl = this.getVideoEl();
      if (!this.isCurrentMedia(el) || !videoEl || this.stream.audioOnly || this.recovery.retryTimer !== null) return;

      const seq = this.loadSeq;
      const resumeMs = this.stream.pendingSeekMs ?? this.getCurrentPositionMs();
      const wasPlaying = this.stream.pendingAutoplay || !videoEl.paused;
      this.clearStreamRecovery();
      ++this.qualitySeq;
      this.cancelQualityStage?.();
      this.stream.pendingSeekMs = resumeMs;
      this.stream.pendingAutoplay = wasPlaying;
      videoEl.pause();
      this.stopCompanionAudio({ clearSrc: false });

      if (this.recovery.attempts >= MAX_STREAM_RETRIES) {
        this.stream.audioOnly = true;
        this.stream.pendingAutoplay = false;
        this.stopSyncLoop();
        this.releaseMediaSource(videoEl);
        this.stopCompanionAudio({ clearSrc: true });
        const msg = this.isSyncedNative()
          ? tr("yt_audio_only_synced", "Video stream unavailable. Native audio continues playing.")
          : tr("yt_video_error", "Video stream failed to load.");
        this.setOverlayState({ error: msg });
        this.syncPlayPauseUi();
        return;
      }

      const attempt = ++this.recovery.attempts;
      const ja = RYTM.i18n?.getLocale?.() === "ja";
      this.recovery.label = tr("yt_retry_progress", ja ? "ストリームを再試行中 ({attempt}/{max})..." : "Retrying stream ({attempt}/{max})...", {
        attempt, max: MAX_STREAM_RETRIES
      });
      this.setOverlayState({ loading: true });
      const companionFailed = el === this.companionAudioEl;
      this.recovery.retryTimer = setTimeout(() => {
        if (seq !== this.loadSeq) return;
        this.recovery.retryTimer = null;
        const position = this.stream.pendingSeekMs ?? resumeMs;
        if (companionFailed) {
          this.stopCompanionAudio({ clearSrc: true });
          if (!videoEl.error) {
            if (this.stream.pendingAutoplay && videoEl.readyState < 3) this.watchForStall(videoEl);
            this.syncCompanionAudioForFormat(videoEl, position);
            return;
          }
        }

        let idx = this.stream.candidateIdx;
        if (!stalled && !companionFailed) {
          if (idx + 1 < this.stream.candidates.length && attempt < MAX_STREAM_RETRIES) idx++;
          else if (this.stream.candidates[idx]?.format?.itag) idx = this.stream.candidates.length;
        }
        this.bindCandidateAt(idx, position, seq, this.stream.pendingAutoplay);
      }, 250 * (2 ** (attempt - 1)));
    }

    onBackendState(snap) {
      if (!snap) return;
      const axis = RYTM.api.normalizeAxis(snap.axis);
      if (axis === "youtube" && this.currentVideo && snap.current_video?.id !== this.currentVideo.id) return;
      if (snap.sync_epoch && snap.sync_epoch < this.sync.syncEpoch) return;
      this.latestSnapshot = snap;

      if (typeof snap.volume === "number") {
        this.volumeState.volume = Math.max(0, Math.min(1, snap.volume));
      }
      if (typeof snap.muted === "boolean") {
        this.volumeState.muted = snap.muted;
      }
      if (typeof snap.playback_rate === "number" && snap.playback_rate > 0) {
        this.playbackRate = snap.playback_rate;
      }
      if (typeof snap.sync_epoch === "number" && snap.sync_epoch > 0) {
        this.sync.syncEpoch = snap.sync_epoch;
      }

      if (axis === "youtube" && this.currentVideo) {
        const nextMode = snap.video_mode || this.stream.videoMode || "muxed_browser";
        const modeChanged = nextMode !== this.stream.videoMode;
        this.stream.videoMode = nextMode;

        if (snap.current_video && this.currentVideo && snap.current_video.id === this.currentVideo.id) {
          const snapAb = normalizeAbLoop(snap.ab_loop);
          if (snapAb && this.pendingA === null && (!this.abLoop || this.abLoop[0] !== snapAb[0] || this.abLoop[1] !== snapAb[1])) {
            this.abLoop = snapAb;
            this.syncAbLoopUi();
            this.renderScrubMarkers();
          } else if (
            Object.prototype.hasOwnProperty.call(snap, "ab_loop")
            && snap.ab_loop === null
            && this.abLoop !== null
            && this.pendingA === null
            && !this.abLoopInFlight
          ) {
            this.abLoop = null;
            this.syncAbLoopUi();
            this.renderScrubMarkers();
          }
          this.sync.anchor = {
            media_id: snap.current_video.id,
            sync_epoch: snap.sync_epoch || this.sync.syncEpoch,
            seq: this.sync.anchor?.media_id === snap.current_video.id
              && this.sync.anchor.sync_epoch === this.sync.syncEpoch ? this.sync.anchor.seq : 0,
            media_pts_ms: Number(snap.position_ms) || 0,
            rate: Number(snap.playback_rate) || this.playbackRate || 1.0,
            running: isPlayingState(snap),
            receivedPerfMs: performance.now()
          };
        }

        const videoEl = this.getVideoEl();
        if (videoEl && !RYTM.api.previewMode) {
          this.applyAudioOwnershipToElement(videoEl);
          const canPlay = this.isCurrentMedia(videoEl) && !this.stream.audioOnly && this.recovery.retryTimer === null;
          if (this.isSyncedNative() && canPlay) {
            const shouldPlay = isPlayingState(snap);
            if (shouldPlay && videoEl.paused) {
              // Latch autoplay so media load events resume as soon as data is available.
              this.stream.pendingAutoplay = true;
              if (videoEl.readyState >= 1) videoEl.play().catch(() => {});
            } else if (!shouldPlay && !videoEl.paused) {
              videoEl.pause();
              this.stream.pendingAutoplay = false;
            }
          } else if (canPlay) {
            const snapState = normalizeSnapState(snap);
            if (snapState && snapState !== this.lastMirroredMuxedState) {
              this.lastMirroredMuxedState = snapState;
              if (snapState === "paused" || snapState === "stopped") {
                this.stream.pendingAutoplay = false;
                if (!videoEl.paused) videoEl.pause();
              } else if (isPlayingState(snap)) {
                this.stream.pendingAutoplay = true;
                if (videoEl.readyState >= 2) this.maybeAutoplayVideo(videoEl);
              }
            }
          }
          if (modeChanged && nextMode === "audio_only") {
            this.stream.audioOnly = true;
            this.setOverlayState({
              loading: false,
              error: tr("yt_audio_only_synced", "Audio-only fallback active — Native Rust audio playing.")
            });
          } else if (modeChanged && this.stream.catalog?.formats?.length && this.currentVideo && nextMode !== "audio_only") {
            const seq = this.loadSeq;
            const qualitySeq = this.qualitySeq;
            const curItag = this.stream.activeFormat?.itag;
            const resumeMs = this.getCurrentPositionMs();
            const playing = isPlayingState(snap);
            rankStreamCandidates(this.stream.catalog.formats, this.stream.preferredQuality, nextMode).then((ranked) => {
              if (seq !== this.loadSeq || qualitySeq !== this.qualitySeq || !ranked.length ||
                  !this.isCurrentMedia(videoEl) || this.recovery.retryTimer !== null) return;
              this.stream.candidates = ranked;
              if (ranked[0]?.format?.itag && ranked[0].format.itag !== curItag) {
                this.bindCandidateAt(0, resumeMs, seq, playing);
              } else {
                this.stream.candidateIdx = 0;
                this.syncCompanionAudioForFormat(videoEl, resumeMs);
              }
            }).catch(() => {});
          }
        }
      }

      if (this.activeTab === "cinema") {
        this.syncVolumeUi();
        this.syncPlayPauseUi();
        this.syncModeBadgeUi();
        this.syncRateUi();
        this.syncStatsHud();
      }
    }

    onVideoSyncFrame(frame) {
      if (!frame || !this.currentVideo || frame.media_id !== this.currentVideo.id) return;
      if (this.sync.syncEpoch && frame.sync_epoch && frame.sync_epoch < this.sync.syncEpoch) return;
      const epoch = frame.sync_epoch || this.sync.syncEpoch;
      const seq = Number(frame.seq) || 0;
      const previous = this.sync.anchor;
      if (previous?.media_id === frame.media_id && previous.sync_epoch === epoch
          && previous.seq > 0 && seq <= previous.seq) return;
      this.sync.syncEpoch = epoch;

      this.sync.anchor = {
        media_id: frame.media_id,
        sync_epoch: epoch,
        seq,
        media_pts_ms: Number(frame.media_pts_ms) || 0,
        rate: Number(frame.rate) || this.playbackRate || 1.0,
        running: Boolean(frame.running),
        receivedPerfMs: performance.now()
      };

      if (this.isSyncedNative()) {
        const videoEl = this.getVideoEl();
        if (this.isCurrentMedia(videoEl) && !this.stream.audioOnly && this.recovery.retryTimer === null) {
          if (frame.running && videoEl.paused) {
            // Latch autoplay so media load events resume as soon as data is available.
            this.stream.pendingAutoplay = true;
            if (videoEl.readyState >= 1) videoEl.play().catch(() => {});
          } else if (!frame.running && !videoEl.paused) {
            videoEl.pause();
            this.stream.pendingAutoplay = false;
          }
        }
        this.syncPlayPauseUi();
        this.updateTimelineHud();
      }
    }

    startSyncLoop() {
      this.stopSyncLoop();
      const videoEl = this.getVideoEl();
      if (!this.isCurrentMedia(videoEl) || RYTM.api.previewMode) return;

      if (typeof videoEl.requestVideoFrameCallback === "function") {
        const onFrame = () => {
          if (!this.isCurrentMedia(videoEl)) return;
          this.sync.rvfcId = videoEl.requestVideoFrameCallback(onFrame);
          this.runSyncStep(videoEl);
        };
        this.sync.rvfcId = videoEl.requestVideoFrameCallback(onFrame);
      }

      // Lightweight fallback / paused-state reconciler.
      this.sync.fallbackTimer = setInterval(() => {
        if (typeof videoEl.requestVideoFrameCallback !== "function" || (this.isSyncedNative() && videoEl.paused)) {
          this.runSyncStep(videoEl);
        }
      }, 120);
    }

    stopSyncLoop() {
      const videoEl = this.getVideoEl();
      if (this.sync.rvfcId !== null && videoEl && typeof videoEl.cancelVideoFrameCallback === "function") {
        try { videoEl.cancelVideoFrameCallback(this.sync.rvfcId); } catch (_) {}
      }
      this.sync.rvfcId = null;
      clearInterval(this.sync.fallbackTimer);
      this.sync.fallbackTimer = null;
    }

    runSyncStep(videoEl) {
      if (!this.isCurrentMedia(videoEl) || videoEl.readyState < 2 || videoEl.seeking || this.scrubbing ||
          this.stream.audioOnly || this.recovery.retryTimer !== null) return;

      const native = this.isSyncedNative();
      const anchor = this.sync.anchor;
      const audio = this.companionAudioEl;
      const now = performance.now();
      let targetMs;
      if (native) {
        if (anchor?.media_id !== this.currentVideo.id) return;
        targetMs = anchor.media_pts_ms;
        if (anchor.running) targetMs += (now - anchor.receivedPerfMs) * (anchor.rate || this.playbackRate);
        if (this.abLoop && targetMs >= this.abLoop[1]) {
          this.seekToMs(this.abLoop[0]);
          return;
        }
        if (this.checkSponsorBlock(targetMs)) return;
      } else {
        if (!this.shouldUseCompanionAudio() || !this.isCurrentMedia(audio) ||
            audio.readyState < 2 || audio.paused || audio.seeking || videoEl.paused) return;
        targetMs = audio.currentTime * 1000;
      }

      const videoMs = (videoEl.currentTime || 0) * 1000;
      const driftMs = targetMs - videoMs;
      const fps = Math.max(15, Number(this.stream.activeFormat?.fps) || 30);
      const deadbandMs = Math.max(SYNC_CFG.deadbandMinMs, 500 / fps);

      if (native && !anchor.running) {
        if (!videoEl.paused) videoEl.pause();
        if (Math.abs(driftMs) > deadbandMs && now - this.sync.lastHardSeekAt >= SYNC_CFG.hardSeekCooldownMs) {
          videoEl.currentTime = Math.max(0, targetMs / 1000);
          this.sync.lastHardSeekAt = now;
        }
        if (Math.abs(videoEl.playbackRate - this.playbackRate) > 0.001) {
          setMediaPlaybackRate(videoEl, this.playbackRate);
        }
        this.sync.driftStreak = 0;
        return;
      }

      if (videoEl.paused) {
        videoEl.play().catch(() => {});
      }

      if (Math.abs(driftMs) <= deadbandMs) {
        this.sync.driftStreak = 0;
        if (Math.abs(videoEl.playbackRate - this.playbackRate) > 0.001) {
          setMediaPlaybackRate(videoEl, this.playbackRate);
        }
      } else if (Math.abs(driftMs) < (native ? SYNC_CFG.softMaxMs : 200)) {
        this.sync.driftStreak = 0;
        if (now - this.sync.lastNudgeAt >= SYNC_CFG.nudgeIntervalMs) {
          const factor = 1 + Math.max(-SYNC_CFG.nudgeMax, Math.min(SYNC_CFG.nudgeMax, driftMs / 1200));
          setMediaPlaybackRate(videoEl, Number((this.playbackRate * factor).toFixed(4)));
          this.sync.lastNudgeAt = now;
        }
      } else {
        this.sync.driftStreak++;
        if (this.sync.driftStreak >= SYNC_CFG.hardSeekFrames && now - this.sync.lastHardSeekAt >= SYNC_CFG.hardSeekCooldownMs) {
          videoEl.currentTime = Math.max(0, targetMs / 1000);
          setMediaPlaybackRate(videoEl, this.playbackRate);
          this.sync.driftStreak = 0;
          this.sync.lastHardSeekAt = now;
        }
      }
      if (native) this.updateTimelineHud();
    }

    ensureAudioTap() {
      if (RYTM.api.previewMode || this.isSyncedNative() || this.shouldUseCompanionAudio()) return;
      const videoEl = this.getVideoEl();
      if (!videoEl || videoEl.paused) return;

      const AudioCtx = window.AudioContext || window.webkitAudioContext;
      if (!AudioCtx) return;

      try {
        if (!this.audioTap.ctx) {
          this.audioTap.ctx = new AudioCtx();
          this.audioTap.analyser = this.audioTap.ctx.createAnalyser();
          this.audioTap.analyser.fftSize = 128;
          this.audioTap.analyser.smoothingTimeConstant = 0.72;
          this.audioTap.bins = new Uint8Array(this.audioTap.analyser.frequencyBinCount);
          this.audioTap.analyser.connect(this.audioTap.ctx.destination);
        }
        if (!this.audioTap.source) {
          this.audioTap.source = this.audioTap.ctx.createMediaElementSource(videoEl);
          this.audioTap.source.connect(this.audioTap.analyser);
        }
        if (this.audioTap.ctx.state === "suspended") {
          this.audioTap.ctx.resume().catch(() => {});
        }
      } catch (_) {
        return;
      }

      if (this.audioTap.rafId) return;
      const pump = () => {
        if (this.isSyncedNative() || RYTM.api.previewMode || videoEl.paused) {
          this.audioTap.rafId = null;
          return;
        }
        this.audioTap.rafId = requestAnimationFrame(pump);
        if (document.hidden || !this.audioTap.analyser) return;

        this.audioTap.analyser.getByteFrequencyData(this.audioTap.bins);
        const len = this.audioTap.bins.length;
        const bands = new Array(64);
        let peak = 0;
        for (let i = 0; i < 64; i++) {
          const srcIdx = Math.min(len - 1, Math.floor((i / 64) * len));
          const val = this.audioTap.bins[srcIdx] / 255;
          bands[i] = val;
          if (val > peak) peak = val;
        }
        const payload = { bands, peak, position_ms: this.getCurrentPositionMs() };
        RYTM.visualizer && RYTM.visualizer.pushSpectrum(payload);
        RYTM.miniPlayer && RYTM.miniPlayer.pushSpectrum(payload);
      };
      this.audioTap.rafId = requestAnimationFrame(pump);
    }

    stopAudioTap() {
      if (this.audioTap.rafId) {
        cancelAnimationFrame(this.audioTap.rafId);
        this.audioTap.rafId = null;
      }
    }

    togglePlayPause() {
      if (!this.currentVideo || this.stream.audioOnly) return;
      if (RYTM.api.previewMode) {
        this.previewPlaying = !this.previewPlaying;
        this.syncPlayPauseUi();
        return;
      }
      if (this.isSyncedNative()) {
        const playing = this.isBackendOrLocalPlaying();
        const seq = this.loadSeq;
        this.stream.pendingAutoplay = !playing;
        (playing ? RYTM.api.pause() : RYTM.api.resume())
          .then((snap) => { if (seq === this.loadSeq && snap) this.onBackendState(snap); })
          .catch(() => {});
        const videoEl = this.getVideoEl();
        if (videoEl) {
          if (playing && !videoEl.paused) videoEl.pause();
          else if (!playing && videoEl.paused) this.maybeAutoplayVideo(videoEl);
        }
        return;
      }
      const videoEl = this.getVideoEl();
      if (!videoEl) return;
      if (videoEl.paused) {
        this.stream.pendingAutoplay = true;
        this.maybeAutoplayVideo(videoEl);
        RYTM.api.resume().catch(() => {});
      } else {
        this.stream.pendingAutoplay = false;
        videoEl.pause();
        RYTM.api.pause().catch(() => {});
      }
    }

    seekToMs(ms, { notifyBackend = true } = {}) {
      const dur = this.getDurationMs() || 1;
      const clamped = Math.max(0, Math.min(dur, Math.round(ms)));
      const videoEl = this.getVideoEl();

      if (this.isCurrentMedia(videoEl) && !RYTM.api.previewMode && Number.isFinite(videoEl.duration)) {
        videoEl.currentTime = clamped / 1000;
        this.seekCompanionAudio(clamped / 1000);
      }
      if (this.stream.pendingSeekMs !== null) this.stream.pendingSeekMs = clamped;
      this.previewPosMs = clamped;

      if (this.isSyncedNative()) {
        if (this.sync.anchor && this.sync.anchor.media_id === this.currentVideo?.id) {
          this.sync.anchor.media_pts_ms = clamped;
          this.sync.anchor.receivedPerfMs = performance.now();
        }
        if (notifyBackend) {
          RYTM.api.seek(clamped).then((snap) => snap && this.onBackendState(snap)).catch(() => {});
        }
      } else if (notifyBackend && !RYTM.api.previewMode) {
        RYTM.api.seek(clamped).catch(() => {});
      }

      this.updateTimelineHud();
    }

    seekByMs(deltaMs) {
      this.seekToMs(this.getCurrentPositionMs() + deltaMs);
    }

    setVolume(volume, muted = undefined) {
      const clamped = Math.max(0, Math.min(1, Number(volume)));
      this.volumeState.volume = clamped;
      if (typeof muted === "boolean") this.volumeState.muted = muted;
      else if (clamped > 0 && this.volumeState.muted) this.volumeState.muted = false;

      const videoEl = this.getVideoEl();
      if (videoEl && !RYTM.api.previewMode && !this.isSyncedNative()) {
        if (!this.shouldUseCompanionAudio()) {
          videoEl.muted = Boolean(this.volumeState.muted);
          videoEl.volume = this.volumeState.volume;
        }
        if (this.companionAudioEl && this.shouldUseCompanionAudio()) {
          this.companionAudioEl.muted = Boolean(this.volumeState.muted);
          this.companionAudioEl.volume = this.volumeState.volume;
        }
      }
      this.syncVolumeUi();
      RYTM.api.setVolume({
        volume: this.volumeState.volume,
        muted: this.volumeState.muted
      }).catch(() => {});
    }

    toggleMute() {
      this.setVolume(this.volumeState.volume, !this.volumeState.muted);
      const ja = RYTM.i18n?.getLocale?.() === "ja";
      this.showBezel(this.volumeState.muted
        ? tr("yt_muted", ja ? "ミュート" : "Muted")
        : tr("yt_unmuted", ja ? "ミュート解除" : "Unmuted"));
      this.wakePlayerControls();
    }

    toggleLoopSingle() {
      this.loopSingle = !this.loopSingle;
      this.syncLoopUi();
      if (!this.loopSingle || !this.currentVideo) return;
      const videoEl = this.getVideoEl();
      if (!videoEl || !videoEl.ended) return;
      // Loop was enabled while the video had already finished — restart it immediately.
      this.stream.pendingAutoplay = true;
      this.seekToMs(0);
      this.maybeAutoplayVideo(videoEl);
      if (!RYTM.api.previewMode && !this.isBackendOrLocalPlaying()) {
        RYTM.api.resume().then((snap) => snap && this.onBackendState(snap)).catch(() => {});
      }
    }

    setPlaybackRate(rate) {
      const next = Math.max(0.25, Math.min(4.0, Number(rate) || 1.0));
      this.playbackRate = next;
      const videoEl = this.getVideoEl();
      if (videoEl) setMediaPlaybackRate(videoEl, next);
      if (this.companionAudioEl && this.shouldUseCompanionAudio()) {
        setMediaPlaybackRate(this.companionAudioEl, next);
      }
      this.syncRateUi();
      this.syncQualityUi();
      this.syncStatsHud();
      RYTM.api.setVolume({ playback_rate: next }).catch(() => {});
    }

    stepPlaybackRate(dir) {
      let bestIdx = 0;
      let bestDist = Infinity;
      RATES.forEach((r, idx) => {
        const d = Math.abs(r - this.playbackRate);
        if (d < bestDist) {
          bestDist = d;
          bestIdx = idx;
        }
      });
      const nextIdx = Math.max(0, Math.min(RATES.length - 1, bestIdx + dir));
      const nextRate = RATES[nextIdx];
      this.setPlaybackRate(nextRate);
      const label = Math.abs(nextRate - 1.0) <= 0.001 ? tr("yt_speed_normal", "Normal") : `${nextRate}×`;
      this.showBezel(label);
    }

    playNextRelated() {
      const next = this.nextVideoHint();
      if (!next || !next.id) return false;
      this.loadVideoById(next.id, null, { videoHint: next });
      return true;
    }

    toggleTheater() {
      this.theater = !this.theater;
      this.root?.querySelector(".yt-cinema-grid")?.classList.toggle("theater", this.theater);
      this.root?.querySelector(".yt-stage-card")?.classList.toggle("theater", this.theater);
      this.root?.querySelector("#ytPlayerFrame")?.classList.toggle("theater", this.theater);
      this.syncTheaterUi();
    }

    isPlayerFullscreen() {
      const frame = this.root?.querySelector("#ytPlayerFrame");
      return Boolean(frame && fullscreenElement() === frame);
    }

    async exitPlayerFullscreen() {
      if (!this.isPlayerFullscreen()) return true;
      const exit = document.exitFullscreen || document.webkitExitFullscreen;
      try {
        if (!exit) throw new Error("Fullscreen exit unavailable");
        const result = exit.call(document);
        if (result?.then) {
          await result;
        } else if (this.isPlayerFullscreen()) {
          await new Promise((resolve) => {
            const finish = () => {
              clearTimeout(timer);
              document.removeEventListener("webkitfullscreenchange", finish);
              resolve();
            };
            const timer = setTimeout(finish, 1000);
            document.addEventListener("webkitfullscreenchange", finish, { once: true });
          });
        }
      } catch (err) {
        this.hooks.toast?.("warn", err?.message || "Fullscreen exit unavailable");
      }
      return !this.isPlayerFullscreen();
    }

    toggleFullscreen() {
      const frame = this.root?.querySelector("#ytPlayerFrame");
      if (!frame) return;
      if (this.isPlayerFullscreen()) return this.exitPlayerFullscreen();
      const request = frame.requestFullscreen || frame.webkitRequestFullscreen;
      if (request) {
        RYTM.api?.ipc?.("fullscreen", { enabled: true });
        Promise.resolve(request.call(frame)).catch((err) => {
          this.hooks.toast?.("warn", err?.message || (RYTM.i18n?.getLocale?.() === "ja" ? "フルスクリーンに切り替えできません" : "Fullscreen is unavailable here"));
        });
      } else {
        this.hooks.toast?.("info", RYTM.i18n?.getLocale?.() === "ja" ? "フルスクリーンに対応していません" : "Fullscreen API unavailable");
      }
    }

    async togglePip() {
      const isJa = RYTM.i18n?.getLocale?.() === "ja";
      const videoEl = this.getVideoEl();
      if (!videoEl || RYTM.api.previewMode) {
        this.hooks.toast?.("info", isJa ? "プレビューモードではピクチャインピクチャを利用できません" : "Picture-in-Picture is unavailable in preview mode");
        return;
      }
      try {
        if (document.pictureInPictureElement) {
          await document.exitPictureInPicture();
        } else if (!document.pictureInPictureEnabled || !videoEl.requestPictureInPicture) {
          this.hooks.toast?.("info", isJa ? "この環境ではピクチャインピクチャに対応していません" : "Picture-in-Picture is not supported here");
        } else if (videoEl.readyState < 1) {
          this.hooks.toast?.("info", isJa ? "動画ストリームを読み込み中です" : "Video stream is still loading");
        } else {
          await videoEl.requestPictureInPicture();
        }
      } catch (err) {
        this.hooks.toast?.("warn", err?.message || (isJa ? "ピクチャインピクチャを開けませんでした" : "Could not enter Picture-in-Picture"));
      }
    }

    setCaptionTracks(tracks) {
      const previousLang = this.captions.activeLang;
      this.captions.tracks = uniqueCaptionTracks(tracks);
      this.selectCaptionLanguage();
      this.syncCaptionControls();
      if (this.captions.enabled && (!this.captions.cues.length || this.captions.activeLang !== previousLang)) {
        this.loadActiveCaptions();
      }
    }

    selectCaptionLanguage() {
      const { tracks, activeLang } = this.captions;
      const locale = (RYTM.i18n?.getLocale?.() || "en").slice(0, 2);
      const selected = tracks.find((track) => track.lang_code === activeLang)
        || tracks.find((track) => track.lang_code.startsWith(locale)) || tracks[0];
      this.captions.activeLang = selected?.lang_code || null;
    }

    async toggleCaptions(forceLang = null) {
      this.captions.enabled = forceLang !== null || !this.captions.enabled;
      if (forceLang !== null) this.captions.activeLang = forceLang;
      ++this.captions.requestSeq;
      if (this.captions.enabled && !this.captions.tracks.length) {
        this.captions.enabled = false;
        const ja = RYTM.i18n?.getLocale?.() === "ja";
        this.hooks.toast?.("info", ja ? "この動画には利用可能な字幕がありません" : "No captions available for this video");
      }
      this.selectCaptionLanguage();
      this.syncCaptionControls();
      if (this.captions.enabled) {
        await this.loadActiveCaptions();
      } else {
        this.renderCaptionCue(this.getCurrentPositionMs());
      }
    }

    async loadActiveCaptions() {
      const id = this.currentVideo?.id;
      const lang = this.captions.activeLang;
      if (!id || !lang) return;
      const seq = this.loadSeq;
      const requestSeq = ++this.captions.requestSeq;
      const isCurrent = () => seq === this.loadSeq && requestSeq === this.captions.requestSeq;
      this.captions.cues = [];
      this.renderCaptionCue(0);
      try {
        const vtt = await RYTM.api.request(
          "GET",
          "/api/youtube/captions/" + encodeURIComponent(id) + "?lang=" + encodeURIComponent(lang)
        );
        if (!isCurrent()) return;
        this.captions.cues = parseVttCues(vtt);
        this.attachVttTrackToVideo(vtt, lang);
        this.renderCaptionCue(this.getCurrentPositionMs());
      } catch (_) {}
    }

    attachVttTrackToVideo(vttText, lang) {
      const videoEl = this.getVideoEl();
      if (!videoEl || RYTM.api.previewMode) return;
      if (this.captions.vttBlobUrl) {
        try { URL.revokeObjectURL(this.captions.vttBlobUrl); } catch (_) {}
        this.captions.vttBlobUrl = null;
      }
      videoEl.querySelectorAll("track").forEach((t) => t.remove());
      const blob = new Blob([String(vttText || "")], { type: "text/vtt" });
      const url = URL.createObjectURL(blob);
      this.captions.vttBlobUrl = url;
      const track = document.createElement("track");
      track.kind = "captions";
      track.srclang = lang;
      track.label = lang;
      track.src = url;
      track.default = true;
      videoEl.appendChild(track);
      // Keep native rendering hidden so our themed #ytCaptionOverlay displays cleanly without duplication.
      if (track.track) track.track.mode = "hidden";
    }

    renderCaptionCue(posMs) {
      const overlay = this.root?.querySelector("#ytCaptionOverlay");
      if (this.talkTranslate.open) {
        this.syncTalkTranslate(posMs);
      }
      if (!overlay) return;
      if (!this.captions.enabled || !this.captions.cues.length) {
        overlay.classList.add("hidden");
        overlay.textContent = "";
        return;
      }
      const cue = this.captions.cues.find((c) => posMs >= c.startMs && posMs <= c.endMs);
      if (!cue) {
        overlay.classList.add("hidden");
        overlay.textContent = "";
        return;
      }
      overlay.textContent = cue.text;
      overlay.classList.remove("hidden");
    }

    checkSponsorBlock(posMs) {
      for (const seg of this.sponsorSegments) {
        if (this.skippedUuids.has(seg.uuid)) continue;
        if (this.sponsorCategories && !this.sponsorCategories.has(seg.category)) continue;
        if (posMs >= seg.start_ms && posMs < seg.end_ms - 400) {
          this.skippedUuids.add(seg.uuid);
          const savedSec = Math.max(1, Math.round((seg.end_ms - posMs) / 1000));
          this.seekToMs(seg.end_ms);
          const msg = tr("sponsor_skipped", "SponsorBlock skipped {cat} (saved {sec}s)", {
            cat: seg.category,
            sec: savedSec
          });
          this.hooks.toast && this.hooks.toast("sponsor", msg);
          return true;
        }
      }
      return false;
    }

    async triggerHandoffToMusic() {
      const id = this.currentVideo?.id;
      if (!id || this.handoffPending) return;
      const seq = this.loadSeq;
      const posMs = this.getCurrentPositionMs();
      const activeAb = this.abLoop ? { a_ms: this.abLoop[0], b_ms: this.abLoop[1] } : null;
      this.handoffPending = true;
      try {
        if (this.isPlayerFullscreen() && !(await this.exitPlayerFullscreen())) return;
        if (this.backendPlay) await this.backendPlay.promise;
        if (seq !== this.loadSeq) return;
        this.deactivate();
        await this.hooks.onHandoffToMusic?.(id, posMs, activeAb);
      } finally {
        this.handoffPending = false;
      }
    }

    setControlsIdle(idle) {
      const next = Boolean(
        idle &&
        this.isBackendOrLocalPlaying() &&
        !this.scrubbing &&
        !this.settingsOpen &&
        !this.contextMenuOpen &&
        !this.pointerInControls
      );
      this.controlsIdle = next;
      this.root?.querySelector("#ytPlayerFrame")?.classList.toggle("yt-controls-hidden", next);
    }

    wakePlayerControls(hideDelayMs = 2600) {
      clearTimeout(this.idleTimer);
      this.setControlsIdle(false);
      if (
        this.activeTab === "cinema" &&
        this.currentVideo &&
        this.isBackendOrLocalPlaying() &&
        !this.settingsOpen &&
        !this.contextMenuOpen &&
        !this.scrubbing &&
        !this.pointerInControls
      ) {
        this.idleTimer = setTimeout(() => this.setControlsIdle(true), hideDelayMs);
      }
    }

    showBezel(label) {
      const bezel = this.root?.querySelector("#ytBezel");
      if (!bezel || !label) return;
      clearTimeout(this.bezelTimer);
      bezel.textContent = label;
      bezel.classList.remove("hidden");
      this.bezelTimer = setTimeout(() => {
        bezel.classList.add("hidden");
      }, 650);
    }

    toggleStatsForNerds(force = undefined) {
      this.statsOpen = typeof force === "boolean" ? force : !this.statsOpen;
      const overlay = this.root?.querySelector("#ytStatsOverlay");
      if (overlay) overlay.classList.toggle("hidden", !this.statsOpen);
      if (this.statsOpen) {
        this.syncStatsHud();
        this.startStatsLoop();
      } else {
        this.stopStatsLoop();
      }
      this.renderSettingsMenuIfOpen();
    }

    startStatsLoop() {
      this.stopStatsLoop();
      this.statsTimer = setInterval(() => {
        if (!this.statsOpen || this.activeTab !== "cinema") {
          this.stopStatsLoop();
          return;
        }
        this.syncStatsHud();
      }, 500);
    }

    stopStatsLoop() {
      clearInterval(this.statsTimer);
      this.statsTimer = null;
    }

    syncStatsHud() {
      const body = this.root?.querySelector("#ytStatsBody");
      const v = this.currentVideo;
      if (!body || !this.statsOpen || !v) return;
      const videoEl = this.getVideoEl();
      const fmt = this.stream.activeFormat;
      const resText = videoEl && videoEl.videoWidth > 0
        ? `${videoEl.videoWidth}x${videoEl.videoHeight}${fmt?.fps ? `@${Math.round(fmt.fps)}` : ""}`
        : (fmt?.height ? `${fmt.height}p` : "auto");
      const modeText = this.isSyncedNative()
        ? "Synced Native Rust (WSOLA)"
        : (this.shouldUseCompanionAudio() ? "Dual Companion" : "Browser Muxed");
      const volPct = this.volumeState.muted ? "Muted" : `${Math.round((this.volumeState.volume ?? 0.85) * 100)}%`;
      const speedText = Math.abs(this.playbackRate - 1.0) <= 0.001
        ? tr("yt_speed_normal", "Normal")
        : `${Number(this.playbackRate.toFixed(2))}x`;

      let bufAhead = "0.0 s";
      if (videoEl && videoEl.buffered && videoEl.buffered.length) {
        const cur = videoEl.currentTime || 0;
        let end = cur;
        for (let i = 0; i < videoEl.buffered.length; i++) {
          const s = videoEl.buffered.start(i);
          const e = videoEl.buffered.end(i);
          if (cur >= s - 0.5 && cur <= e + 0.5) {
            end = e;
            break;
          }
          if (e > end) end = e;
        }
        bufAhead = `${Math.max(0, end - cur).toFixed(1)} s`;
      }

      const audio = this.companionAudioEl;
      let driftText = "n/a";
      if (this.shouldUseCompanionAudio() && videoEl && this.isCurrentMedia(audio)) {
        driftText = Math.round((audio.currentTime - videoEl.currentTime) * 1000) + " ms";
      } else if (this.isSyncedNative() && this.sync.anchor?.media_id === v.id && videoEl) {
        driftText = Math.round(this.getCurrentPositionMs() - videoEl.currentTime * 1000) + " ms";
      }

      const rows = [
        ["Video ID", v.id || "-"],
        ["Viewport / Resolution", resText],
        ["Audio Pipeline", modeText],
        ["Speed", speedText],
        ["Volume", volPct],
        ["Buffer Ahead", bufAhead],
        ["A/V Sync Drift", driftText]
      ];
      body.innerHTML = rows.map(([k, val]) => (
        `<span class="yt-stats-k">${escapeHtml(k)}</span><span class="yt-stats-v">${escapeHtml(val)}</span>`
      )).join("");
    }

    openSettingsMenu(page = "home") {
      this.closeContextMenu();
      this.settingsPage = page || "home";
      this.settingsOpen = true;
      this.renderSettingsMenu();
      this.wakePlayerControls();
      const btn = this.root?.querySelector("#ytSettingsBtn");
      if (btn) btn.setAttribute("aria-expanded", "true");
      requestAnimationFrame(() => {
        this.root?.querySelector("#ytSettingsMenu button")?.focus();
      });
    }

    closeSettingsMenu({ restoreFocus = false } = {}) {
      if (!this.settingsOpen) return;
      this.settingsOpen = false;
      const menu = this.root?.querySelector("#ytSettingsMenu");
      if (menu) menu.classList.add("hidden");
      const btn = this.root?.querySelector("#ytSettingsBtn");
      if (btn) {
        btn.setAttribute("aria-expanded", "false");
        if (restoreFocus) btn.focus();
      }
      this.wakePlayerControls();
    }

    toggleSettingsMenu() {
      if (this.settingsOpen) this.closeSettingsMenu({ restoreFocus: true });
      else this.openSettingsMenu("home");
    }

    renderSettingsMenuIfOpen() {
      if (this.settingsOpen) this.renderSettingsMenu();
    }

    renderSettingsMenu() {
      const menu = this.root?.querySelector("#ytSettingsMenu");
      if (!menu) return;
      if (!this.settingsOpen) {
        menu.classList.add("hidden");
        return;
      }

      const chevronRight = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><polyline points="9 6 15 12 9 18"/></svg>';
      const chevronLeft = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><polyline points="15 18 9 12 15 6"/></svg>';

      let html = "";
      if (this.settingsPage === "speed") {
        html = `
          <button class="yt-menu-header" type="button" data-menu-nav="home">${chevronLeft}<span>${escapeHtml(tr("yt_playback_speed", "Playback speed"))}</span></button>
          ${RATES.map((r) => {
            const active = Math.abs(r - this.playbackRate) <= 0.001;
            const lbl = Math.abs(r - 1.0) <= 0.001 ? tr("yt_speed_normal", "Normal") : `${r}×`;
            return `<button class="yt-menu-item" type="button" role="menuitemradio" aria-checked="${active}" data-menu-rate="${r}"><span>${escapeHtml(lbl)}</span><span class="yt-menu-val">${active ? "✓" : ""}</span></button>`;
          }).join("")}
        `;
      } else if (this.settingsPage === "quality") {
        const activeFmt = this.stream.activeFormat;
        html = `
          <button class="yt-menu-header" type="button" data-menu-nav="home">${chevronLeft}<span>${escapeHtml(tr("yt_quality", "Quality"))}</span></button>
          ${QUALITY_OPTIONS.map((q) => {
            const active = this.stream.activeQuality === q;
            const suffix = q === "auto" && activeFmt?.height ? ` (${activeFmt.height}p)` : "";
            return `<button class="yt-menu-item" type="button" role="menuitemradio" aria-checked="${active}" data-menu-quality="${q}"><span>${escapeHtml(formatQualityLabel(q) + suffix)}</span><span class="yt-menu-val">${active ? "✓" : ""}</span></button>`;
          }).join("")}
        `;
      } else if (this.settingsPage === "captions") {
        const activeCode = this.captions.enabled ? this.captions.activeLang : null;
        html = `
          <button class="yt-menu-header" type="button" data-menu-nav="home">${chevronLeft}<span>${escapeHtml(tr("yt_captions", "Captions"))}</span></button>
          <button class="yt-menu-item" type="button" role="menuitemradio" aria-checked="${!this.captions.enabled}" data-menu-cc="off"><span>${escapeHtml(tr("yt_subtitles_off", "Off"))}</span><span class="yt-menu-val">${!this.captions.enabled ? "✓" : ""}</span></button>
          ${this.captions.tracks.map((c) => {
            const active = this.captions.enabled && activeCode === c.lang_code;
            const name = captionTrackLabel(c);
            return `<button class="yt-menu-item" type="button" role="menuitemradio" aria-checked="${active}" data-menu-cc="${escapeAttr(c.lang_code)}"><span>${escapeHtml(name)}</span><span class="yt-menu-val">${active ? "✓" : ""}</span></button>`;
          }).join("")}
        `;
      } else {
        const speedVal = Math.abs(this.playbackRate - 1.0) <= 0.001
          ? tr("yt_speed_normal", "Normal")
          : `${Number(this.playbackRate.toFixed(2))}×`;
        const activeFmt = this.stream.activeFormat;
        const qualVal = this.stream.activeQuality === "auto" && activeFmt?.height
          ? `${formatQualityLabel("auto")} (${activeFmt.height}p)`
          : formatQualityLabel(this.stream.activeQuality);
        const activeTrack = this.captions.tracks.find((c) => c.lang_code === this.captions.activeLang);
        const ccVal = !this.captions.tracks.length
          ? tr("yt_subtitles_none", "Unavailable")
          : (this.captions.enabled ? (activeTrack ? captionTrackLabel(activeTrack) : tr("yt_on", "On")) : tr("yt_subtitles_off", "Off"));
        const abVal = this.abLoop
          ? `${fmtTime(this.abLoop[0])}-${fmtTime(this.abLoop[1])}`
          : (this.pendingA !== null ? `A ${fmtTime(this.pendingA)}` : tr("yt_ab_off", "Off"));
        const abActionLabel = this.abLoop
          ? tr("yt_ab_clear", "Clear A-B")
          : (this.pendingA !== null ? `${tr("yt_ab_loop", "A-B Loop")} · ${tr("yt_ab_set_b", "Set B")}` : `${tr("yt_ab_loop", "A-B Loop")} · ${tr("yt_ab_set_a", "Set A")}`);

        html = `
          <button class="yt-menu-item" type="button" role="menuitem" data-menu-nav="speed"><span>${escapeHtml(tr("yt_playback_speed", "Playback speed"))}</span><span class="yt-menu-val">${escapeHtml(speedVal)} ${chevronRight}</span></button>
          <button class="yt-menu-item" type="button" role="menuitem" data-menu-nav="quality"><span>${escapeHtml(tr("yt_quality", "Quality"))}</span><span class="yt-menu-val">${escapeHtml(qualVal)} ${chevronRight}</span></button>
          <button class="yt-menu-item" type="button" role="menuitem" data-menu-nav="captions" ${!this.captions.tracks.length ? "disabled" : ""}><span>${escapeHtml(tr("yt_captions", "Captions"))}</span><span class="yt-menu-val">${escapeHtml(ccVal)} ${this.captions.tracks.length ? chevronRight : ""}</span></button>
          <button class="yt-menu-item" type="button" role="menuitemcheckbox" aria-checked="${Boolean(this.loopSingle)}" data-menu-action="loop"><span>${escapeHtml(tr("yt_loop", "Loop"))}</span><span class="yt-menu-val">${escapeHtml(this.loopSingle ? tr("yt_on", "On") : tr("yt_off", "Off"))}</span></button>
          <button class="yt-menu-item" type="button" role="menuitem" data-menu-action="ab"><span>${escapeHtml(abActionLabel)}</span><span class="yt-menu-val">${escapeHtml(abVal)}</span></button>
          ${this.pendingA !== null ? `<button class="yt-menu-item" type="button" role="menuitem" data-menu-action="ab-cancel"><span>${escapeHtml(tr("ab_cancel", "Cancel A"))}</span></button>` : ""}
          <button class="yt-menu-item" type="button" role="menuitemcheckbox" aria-checked="${Boolean(this.statsOpen)}" data-menu-action="stats"><span>${escapeHtml(tr("yt_stats_for_nerds", "Stats for nerds"))}</span><span class="yt-menu-val">${escapeHtml(this.statsOpen ? tr("yt_on", "On") : tr("yt_off", "Off"))}</span></button>
        `;
      }

      menu.innerHTML = html;
      menu.classList.remove("hidden");

      menu.querySelectorAll("[data-menu-nav]").forEach((btn) => {
        btn.addEventListener("click", () => {
          this.settingsPage = btn.dataset.menuNav || "home";
          this.renderSettingsMenu();
          requestAnimationFrame(() => menu.querySelector("button:not(:disabled)")?.focus());
        });
      });

      menu.querySelectorAll("[data-menu-rate]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const next = Number(btn.dataset.menuRate) || 1.0;
          this.setPlaybackRate(next);
          this.showBezel(Math.abs(next - 1.0) <= 0.001 ? tr("yt_speed_normal", "Normal") : `${next}×`);
          this.settingsPage = "home";
          this.closeSettingsMenu({ restoreFocus: true });
        });
      });

      menu.querySelectorAll("[data-menu-quality]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const q = btn.dataset.menuQuality || "auto";
          this.changeQuality(q);
          this.settingsPage = "home";
          this.closeSettingsMenu({ restoreFocus: true });
        });
      });

      menu.querySelectorAll("[data-menu-cc]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const cc = btn.dataset.menuCc;
          if (cc === "off") {
            if (this.captions.enabled) this.toggleCaptions();
          } else {
            this.toggleCaptions(cc);
          }
          this.settingsPage = "home";
          this.closeSettingsMenu({ restoreFocus: true });
        });
      });

      menu.querySelectorAll("[data-menu-action]").forEach((btn) => {
        btn.addEventListener("click", () => {
          const act = btn.dataset.menuAction;
          if (act === "loop") {
            this.toggleLoopSingle();
            this.showBezel(this.loopSingle ? tr("yt_loop_on", "Loop On") : tr("yt_loop_off", "Loop Off"));
          } else if (act === "ab") {
            this.cycleAbLoop();
          } else if (act === "ab-cancel") {
            this.cancelPendingAbLoop();
          } else if (act === "stats") {
            this.toggleStatsForNerds();
            this.closeSettingsMenu({ restoreFocus: true });
          }
        });
      });
    }

    openContextMenu(clientX, clientY) {
      const frame = this.root?.querySelector("#ytPlayerFrame");
      const menu = this.root?.querySelector("#ytContextMenu");
      if (!frame || !menu || !this.currentVideo) return;
      this.closeSettingsMenu();
      this.contextMenuOpen = true;

      menu.innerHTML = `
        <button class="yt-menu-item" type="button" role="menuitemcheckbox" aria-checked="${Boolean(this.loopSingle)}" data-ctx-action="loop"><span>${escapeHtml(tr("yt_loop", "Loop"))}</span><span class="yt-menu-val">${this.loopSingle ? "✓" : ""}</span></button>
        <button class="yt-menu-item" type="button" role="menuitem" data-ctx-action="copy-url"><span>${escapeHtml(tr("yt_copy_url", "Copy video URL"))}</span></button>
        <button class="yt-menu-item" type="button" role="menuitem" data-ctx-action="copy-url-time"><span>${escapeHtml(tr("yt_copy_url_time", "Copy video URL at current time"))}</span></button>
        <button class="yt-menu-item" type="button" role="menuitem" data-ctx-action="pip"><span>${escapeHtml(tr("yt_pip", "Picture-in-Picture"))}</span></button>
        <button class="yt-menu-item" type="button" role="menuitem" data-ctx-action="handoff"><span>${escapeHtml(tr("yt_handoff_music", "Switch to Music Axis (Shift+M)"))}</span></button>
        <button class="yt-menu-item" type="button" role="menuitemcheckbox" aria-checked="${Boolean(this.statsOpen)}" data-ctx-action="stats"><span>${escapeHtml(tr("yt_stats_for_nerds", "Stats for nerds"))}</span><span class="yt-menu-val">${this.statsOpen ? "✓" : ""}</span></button>
      `;

      menu.style.left = "12px";
      menu.style.top = "12px";
      menu.classList.remove("hidden");
      this.wakePlayerControls();

      const frameRect = frame.getBoundingClientRect();
      const menuRect = menu.getBoundingClientRect();
      const maxX = Math.max(8, frameRect.width - menuRect.width - 8);
      const maxY = Math.max(8, frameRect.height - menuRect.height - 8);
      const relX = Math.max(8, Math.min(maxX, clientX - frameRect.left));
      const relY = Math.max(8, Math.min(maxY, clientY - frameRect.top));
      menu.style.left = `${Math.round(relX)}px`;
      menu.style.top = `${Math.round(relY)}px`;

      menu.querySelectorAll("[data-ctx-action]").forEach((btn) => {
        btn.addEventListener("click", async () => {
          const act = btn.dataset.ctxAction;
          const vId = this.currentVideo?.id;
          this.closeContextMenu();
          if (act === "loop") {
            this.toggleLoopSingle();
            this.showBezel(this.loopSingle ? tr("yt_loop_on", "Loop On") : tr("yt_loop_off", "Loop Off"));
          } else if (act === "copy-url" && vId) {
            await this.copyShareUrl(`https://youtu.be/${vId}`);
          } else if (act === "copy-url-time" && vId) {
            const sec = Math.max(0, Math.floor(this.getCurrentPositionMs() / 1000));
            await this.copyShareUrl(`https://youtu.be/${vId}?t=${sec}`);
          } else if (act === "pip") {
            this.togglePip();
          } else if (act === "handoff") {
            this.triggerHandoffToMusic();
          } else if (act === "stats") {
            this.toggleStatsForNerds();
          }
        });
      });

      requestAnimationFrame(() => menu.querySelector("button")?.focus());
    }

    async copyShareUrl(url) {
      try {
        if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
          await navigator.clipboard.writeText(url);
        } else {
          const ta = document.createElement("textarea");
          ta.value = url;
          ta.setAttribute("readonly", "");
          ta.style.position = "fixed";
          ta.style.opacity = "0";
          document.body.appendChild(ta);
          ta.select();
          document.execCommand("copy");
          ta.remove();
        }
        this.showBezel(tr("yt_copied", "Copied to clipboard"));
        this.hooks.toast?.("info", tr("yt_copied", "Copied to clipboard"));
      } catch (_) {}
    }

    closeContextMenu() {
      if (!this.contextMenuOpen) return;
      this.contextMenuOpen = false;
      const menu = this.root?.querySelector("#ytContextMenu");
      if (menu) menu.classList.add("hidden");
      this.wakePlayerControls();
    }

    closeMenus({ restoreFocus = false } = {}) {
      this.closeSettingsMenu({ restoreFocus });
      this.closeContextMenu();
    }

    async cycleAbLoop() {
      const position = this.getCurrentPositionMs();
      const previousRange = this.abLoop;
      const previousA = this.pendingA;
      const seq = this.loadSeq;
      let command;
      let label;
      if (previousRange) {
        this.abLoop = null;
        command = { clear: true };
        label = tr("yt_ab_loop", "A-B Loop") + " " + tr("yt_ab_off", "Off");
      } else if (previousA === null) {
        this.pendingA = position;
        label = "A: " + fmtTime(position);
      } else {
        const [a, b] = abLoopRange(previousA, position, this.getDurationMs());
        if (b <= a) return;
        this.abLoop = [a, b];
        this.pendingA = null;
        command = { a_ms: a, b_ms: b };
        label = "A-B: " + fmtTime(a) + "–" + fmtTime(b);
      }
      const nextRange = this.abLoop;
      this.closeSettingsMenu({ restoreFocus: true });
      this.syncAbLoopUi();
      this.renderScrubMarkers();
      this.showBezel(label);
      if (!command) return;
      this.abLoopInFlight += 1;
      try {
        await RYTM.api.setAbLoop(command);
      } catch (err) {
        if (seq !== this.loadSeq || this.abLoop !== nextRange || this.pendingA !== null) return;
        this.abLoop = previousRange;
        this.pendingA = previousA;
        this.syncAbLoopUi();
        this.renderScrubMarkers();
        this.hooks.toast?.("error", err?.message || String(err));
      } finally {
        this.abLoopInFlight = Math.max(0, this.abLoopInFlight - 1);
      }
    }

    cancelPendingAbLoop() {
      if (this.pendingA === null) return;
      this.pendingA = null;
      this.closeSettingsMenu({ restoreFocus: true });
      this.syncAbLoopUi();
      this.renderScrubMarkers();
      this.showBezel(tr("yt_ab_loop", "A-B Loop") + " " + tr("yt_ab_off", "Off"));
    }

    handleMediaKey(e) {
      if (!e || e.isComposing || e.keyCode === 229) return false;
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && !e.altKey && String(e.key || "").toLowerCase() === "l") {
        if (this.activeTab === "cinema" && this.currentVideo) {
          e.preventDefault();
          if (!e.repeat) this.toggleTalkTranslate();
          return true;
        }
      }
      if (e.ctrlKey || e.metaKey || e.altKey) return false;
      const activeTag = document.activeElement?.tagName;
      if (["INPUT", "TEXTAREA", "SELECT"].includes(activeTag)) return false;
      if (this.activeTab !== "cinema" || !this.currentVideo) return false;

      const key = e.key;
      const lower = key.toLowerCase();

      if (key === " " || lower === "k") {
        e.preventDefault();
        const willPlay = !this.isBackendOrLocalPlaying();
        this.togglePlayPause();
        this.showBezel(willPlay ? "▶" : "❚❚");
        this.wakePlayerControls();
        return true;
      }
      if (lower === "j") {
        e.preventDefault();
        this.seekByMs(-10000);
        this.showBezel("-10s");
        this.wakePlayerControls();
        return true;
      }
      if (lower === "l" && e.shiftKey) {
        e.preventDefault();
        this.toggleLoopSingle();
        this.showBezel(this.loopSingle ? tr("yt_loop_on", "Loop On") : tr("yt_loop_off", "Loop Off"));
        return true;
      }
      if (lower === "l") {
        e.preventDefault();
        this.seekByMs(10000);
        this.showBezel("+10s");
        this.wakePlayerControls();
        return true;
      }
      if (key === "ArrowLeft") {
        e.preventDefault();
        this.seekByMs(-5000);
        this.showBezel("-5s");
        this.wakePlayerControls();
        return true;
      }
      if (key === "ArrowRight") {
        e.preventDefault();
        this.seekByMs(5000);
        this.showBezel("+5s");
        this.wakePlayerControls();
        return true;
      }
      if (key === "ArrowUp") {
        e.preventDefault();
        this.setVolume(this.volumeState.volume + 0.05);
        this.showBezel(`${Math.round(this.volumeState.volume * 100)}%`);
        return true;
      }
      if (key === "ArrowDown") {
        e.preventDefault();
        this.setVolume(this.volumeState.volume - 0.05);
        this.showBezel(`${Math.round(this.volumeState.volume * 100)}%`);
        return true;
      }
      if (key === ">" || (key === "." && e.shiftKey)) {
        e.preventDefault();
        this.stepPlaybackRate(1);
        return true;
      }
      if (key === "<" || (key === "," && e.shiftKey)) {
        e.preventDefault();
        this.stepPlaybackRate(-1);
        return true;
      }
      if (key === "." && !e.shiftKey && !this.isBackendOrLocalPlaying()) {
        e.preventDefault();
        this.seekByMs(33);
        this.showBezel("+1 frame");
        return true;
      }
      if (key === "," && !e.shiftKey && !this.isBackendOrLocalPlaying()) {
        e.preventDefault();
        this.seekByMs(-33);
        this.showBezel("-1 frame");
        return true;
      }
      if (lower === "n" && e.shiftKey) {
        e.preventDefault();
        this.playNextRelated();
        return true;
      }
      if (lower === "i" && !e.shiftKey) {
        e.preventDefault();
        this.togglePip();
        return true;
      }
      if (key === "Home") {
        e.preventDefault();
        this.seekToMs(0);
        this.showBezel("0:00");
        this.wakePlayerControls();
        return true;
      }
      if (key === "End") {
        e.preventDefault();
        const dur = this.getDurationMs();
        if (dur > 0) this.seekToMs(Math.max(0, dur - 2000));
        this.wakePlayerControls();
        return true;
      }
      if (lower === "f") {
        e.preventDefault();
        this.toggleFullscreen();
        return true;
      }
      if (lower === "t") {
        e.preventDefault();
        this.toggleTheater();
        return true;
      }
      if (lower === "c") {
        e.preventDefault();
        this.toggleCaptions();
        this.showBezel(this.captions.enabled ? `${tr("yt_captions", "Captions")}: ${tr("yt_on", "On")}` : `${tr("yt_captions", "Captions")}: ${tr("yt_off", "Off")}`);
        return true;
      }
      if (lower === "m" && !e.shiftKey) {
        e.preventDefault();
        this.toggleMute();
        return true;
      }
      if (key >= "0" && key <= "9") {
        e.preventDefault();
        const dur = this.getDurationMs();
        if (dur > 0) {
          const target = (Number(key) / 10) * dur;
          this.seekToMs(target);
          this.showBezel(fmtTime(target));
          this.wakePlayerControls();
        }
        return true;
      }
      return false;
    }

    renderShell() {
      if (!this.root) return;
      const existing = this.root.querySelector(".yt-axis");
      if (existing) {
        this.refreshShellI18n();
        return;
      }

      const searchLabel = tr("yt_search_placeholder", "Search YouTube videos or paste URL...");
      this.root.innerHTML = `
        <div class="yt-axis">
          <div class="yt-topbar">
            <form class="yt-search-form" id="ytSearchForm">
              <label class="sr-only" for="ytSearchInput">${escapeHtml(searchLabel)}</label>
              <input class="text-input" id="ytSearchInput" type="text" value="${escapeAttr(this.lastSearchQuery)}" aria-label="${escapeAttr(searchLabel)}" placeholder="${escapeAttr(searchLabel)}">
              <button class="btn btn-accent btn-sm" id="ytSearchSubmitBtn" type="submit">${escapeHtml(tr("yt_search_btn", "Search"))}</button>
            </form>
            <label style="display:flex;align-items:center;gap:7px;font-size:12px;color:var(--text-secondary)">
              <span id="ytHideShortsLabel">${escapeHtml(tr("yt_hide_shorts", "Hide Shorts"))}</span>
              <button class="switch ${this.hideShorts ? "on" : ""}" id="ytHideShortsBtn" type="button" role="switch" aria-checked="${this.hideShorts}" aria-labelledby="ytHideShortsLabel"></button>
            </label>
            <div class="chip-row" id="ytTopTabRow">
              <button class="chip ${this.activeTab === "home" ? "active" : ""}" data-yt-sub="home" type="button">${escapeHtml(tr("yt_home", "Home"))}</button>
              <button class="chip ${this.activeTab === "cinema" ? "active" : ""}" data-yt-sub="cinema" type="button">${escapeHtml(tr("yt_cinema", "Cinema Player"))}</button>
              <button class="chip ${this.activeTab === "subscriptions" ? "active" : ""}" data-yt-sub="subscriptions" type="button">${escapeHtml(tr("yt_subs", "Subscriptions"))}</button>
              <button class="chip ${this.activeTab === "watch-later" ? "active" : ""}" data-yt-sub="watch-later" type="button">${escapeHtml(tr("yt_watch_later", "Watch Later"))}</button>
              <button class="chip ${this.activeTab === "search" ? "active" : ""} ${(this.lastSearchQuery || this.searchResults.length || this.activeTab === "search") ? "" : "hidden"}" data-yt-sub="search" type="button">${escapeHtml(tr("yt_search_tab", "Search"))}</button>
              <button class="chip ${this.activeTab === "channel" ? "active" : ""} ${(this.channelPage.id || this.activeTab === "channel") ? "" : "hidden"}" data-yt-sub="channel" type="button">${escapeHtml(this.channelPage.name || tr("yt_channel", "Channel"))}</button>
            </div>
          </div>
          <div id="ytBodyMount">
            <div id="ytCinemaContainer" class="${this.activeTab === "cinema" ? "" : "hidden"}"></div>
            <div id="ytTabContainer" class="${this.activeTab === "cinema" ? "hidden" : ""}"></div>
          </div>
        </div>
      `;

      this.root.querySelector("#ytSearchInput")?.addEventListener("keydown", (e) => {
        if ((e.isComposing || e.keyCode === 229) && e.key === "Enter") {
          e.preventDefault();
        }
      });

      this.root.querySelector("#ytSearchForm").addEventListener("submit", async (e) => {
        e.preventDefault();
        const q = this.root.querySelector("#ytSearchInput").value.trim();
        if (!q) return;
        await this.runSearch(q);
      });

      this.root.querySelector("#ytHideShortsBtn").addEventListener("click", (e) => {
        this.hideShorts = !this.hideShorts;
        e.currentTarget.classList.toggle("on", this.hideShorts);
        e.currentTarget.setAttribute("aria-checked", String(this.hideShorts));
        if (this.hooks.onHideShortsChange) this.hooks.onHideShortsChange(this.hideShorts);
        this.onHideShortsUpdated();
      });

      this.root.querySelectorAll("[data-yt-sub]").forEach((btn) => {
        btn.addEventListener("click", () => this.setTab(btn.dataset.ytSub));
      });

      if (this.currentVideo) {
        this.ensureCinemaDom();
        this.syncCinemaMetaDom();
      }
      this.renderActiveTab();
    }

    refreshShellI18n() {
      const searchInput = this.root.querySelector("#ytSearchInput");
      const searchLabel = this.root.querySelector('label[for="ytSearchInput"]');
      if (searchInput && searchLabel) {
        searchInput.placeholder = tr("yt_search_placeholder", "Search YouTube videos or paste URL...");
        searchInput.setAttribute("aria-label", searchInput.placeholder);
        searchLabel.textContent = searchInput.placeholder;
      }
      const submitBtn = this.root.querySelector("#ytSearchSubmitBtn");
      if (submitBtn) submitBtn.textContent = tr("yt_search_btn", "Search");
      const hsLabel = this.root.querySelector("#ytHideShortsLabel");
      if (hsLabel) hsLabel.textContent = tr("yt_hide_shorts", "Hide Shorts");

      const tabLabels = {
        home: tr("yt_home", "Home"),
        cinema: tr("yt_cinema", "Cinema Player"),
        subscriptions: tr("yt_subs", "Subscriptions"),
        "watch-later": tr("yt_watch_later", "Watch Later"),
        search: tr("yt_search_tab", "Search")
      };
      this.root.querySelectorAll("[data-yt-sub]").forEach((btn) => {
        const lbl = tabLabels[btn.dataset.ytSub];
        if (lbl) btn.textContent = lbl;
      });

      if (this.currentVideo) {
        this.syncCinemaMetaDom();
      }
      if (this.activeTab !== "cinema" || !this.currentVideo) {
        this.renderActiveTab();
      }
    }

    renderActiveTab() {
      const cinemaWrap = this.root?.querySelector("#ytCinemaContainer");
      const tabWrap = this.root?.querySelector("#ytTabContainer");
      if (!cinemaWrap || !tabWrap) return;

      this.syncTabButtons();
      const isCinema = this.activeTab === "cinema";
      if (isCinema || this.activeTab !== "home") {
        this.disconnectHomeObserver();
      }
      cinemaWrap.classList.toggle("hidden", !isCinema);
      tabWrap.classList.toggle("hidden", isCinema);

      if (isCinema) {
        if (this.currentVideo) {
          this.ensureCinemaDom();
        } else {
          cinemaWrap.innerHTML = `<div class="section-sub" style="padding:30px">${escapeHtml(tr("yt_empty_cinema", "Choose any video from Home or Search to launch Cinema."))}</div>`;
        }
        return;
      }

      if (this.activeTab === "subscriptions") {
        this.renderSubscriptionsTab(tabWrap);
      } else if (this.activeTab === "watch-later") {
        this.renderWatchLaterTab(tabWrap);
      } else if (this.activeTab === "search") {
        this.renderSearchTab(tabWrap);
      } else if (this.activeTab === "channel") {
        this.renderChannelTab(tabWrap);
      } else {
        this.renderHomeTab(tabWrap);
      }
    }

    ensureCinemaDom() {
      const container = this.root?.querySelector("#ytCinemaContainer");
      if (!container || !this.currentVideo) return;
      if (container.querySelector("#ytVideoEl")) return;

      const handoffLabel = tr("yt_handoff_music", "Switch to Music Axis (Shift+M)");
      const captionsLabel = `${tr("yt_captions", "Captions")} (C)`;
      const fullscreenLabel = `${tr("yt_fullscreen", "Fullscreen")} (F)`;
      const pipLabel = `${tr("yt_pip", "Picture-in-Picture")} (I)`;
      const theaterLabel = `${this.theater ? tr("yt_theater_exit", "Default view") : tr("yt_theater", "Theater")} (T)`;
      const settingsLabel = tr("yt_settings", "Settings");
      const nextLabel = tr("yt_next_video", "Next (Shift+N)");
      const muteLabel = muteButtonLabel(Boolean(this.volumeState.muted));
      const statsTitle = tr("yt_stats_for_nerds", "Stats for nerds");
      const closeLabel = tr("ai_close_title", "Close");
      container.innerHTML = `
        <div class="yt-cinema-grid ${this.drawerOpen ? "" : "drawer-collapsed"} ${this.theater ? "theater" : ""} ${this.talkTranslate.open ? "talk-open" : ""}">
          <div class="yt-stage-card ${this.theater ? "theater" : ""}">
            <canvas class="yt-glow-canvas" id="ytGlowCanvas" width="320" height="180"></canvas>
            <div class="yt-player-frame ${this.theater ? "theater" : ""} ${fullscreenElement() ? "is-fullscreen" : ""}" id="ytPlayerFrame">
              <video class="yt-video" id="ytVideoEl" playsinline preload="auto"></video>
              <div class="yt-preview-poster hidden" id="ytPreviewPoster">
                <img id="ytPosterImg" src="" alt="" style="width:160px;border-radius:12px;border:1px solid var(--border-strong)">
                <div id="ytPosterTitle" style="font-weight:650;font-size:15px"></div>
                <div id="ytPosterSub" class="mono" style="font-size:11px;color:var(--accent-secondary)"></div>
              </div>

              <div class="yt-top-bar" id="ytTopBar">
                <div class="yt-top-meta">
                  <div class="yt-fs-title truncate" id="ytFsTitle"></div>
                  <div class="yt-fs-channel truncate" id="ytFsChannel"></div>
                </div>
                <button class="yt-top-handoff" id="ytFsHandoffBtn" type="button" title="${escapeAttr(handoffLabel)}" aria-label="${escapeAttr(handoffLabel)}">
                  <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>
                  <span id="ytFsHandoffLabel">${escapeHtml(handoffLabel)}</span>
                </button>
              </div>

              <div class="yt-bezel-feedback hidden" id="ytBezel" aria-live="polite"></div>

              <div class="yt-stats-overlay hidden" id="ytStatsOverlay" role="region" aria-label="${escapeAttr(statsTitle)}">
                <div class="yt-stats-head">
                  <span id="ytStatsTitle">${escapeHtml(statsTitle)}</span>
                  <button class="yt-stats-close" id="ytStatsCloseBtn" type="button" aria-label="${escapeAttr(closeLabel)}" title="${escapeAttr(closeLabel)}">
                    <svg width="12" height="12" viewBox="0 0 24 24" stroke="currentColor" stroke-width="2.2" aria-hidden="true"><line x1="6" y1="6" x2="18" y2="18"/><line x1="18" y1="6" x2="6" y2="18"/></svg>
                  </button>
                </div>
                <div class="yt-stats-body" id="ytStatsBody"></div>
              </div>

              <div class="yt-caption-overlay hidden" id="ytCaptionOverlay" aria-live="polite"></div>
              <div class="yt-loading-overlay hidden" id="ytLoadingOverlay">
                <div class="yt-spinner" aria-hidden="true"></div>
                <span class="mono" id="ytLoadingLabel" style="font-size:11.5px">${escapeHtml(tr("yt_buffering", "Buffering stream..."))}</span>
              </div>
              <div class="yt-error-overlay hidden" id="ytErrorOverlay">
                <div id="ytErrorMsg" style="font-size:13px;font-weight:600"></div>
                <button class="btn btn-accent btn-sm" id="ytRetryBtn" type="button">${escapeHtml(tr("yt_retry", "Retry Video"))}</button>
              </div>

              <div class="yt-settings-menu hidden" id="ytSettingsMenu" role="menu" aria-label="${escapeAttr(settingsLabel)}"></div>
              <div class="yt-context-menu hidden" id="ytContextMenu" role="menu" aria-label="${escapeAttr(contextMenuLabel())}"></div>

              <div class="yt-player-controls" id="ytPlayerControls">
                <div class="yt-scrubber" id="ytScrubber" role="slider" tabindex="0" aria-label="Seek timeline" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0">
                  <div class="yt-scrub-track">
                    <div class="yt-scrub-buf" id="ytScrubBuf" style="width:0%"></div>
                    <div class="yt-scrub-fill" id="ytScrubFill" style="width:0%"></div>
                    <div id="ytScrubMarkers"></div>
                  </div>
                  <div class="yt-scrub-thumb" id="ytScrubThumb" style="left:0%"></div>
                  <div class="yt-hover-preview hidden" id="ytHoverPreview">0:00</div>
                </div>

                <div class="yt-player-bar">
                  <div class="yt-controls-group">
                    <button class="yt-ctrl-btn" id="ytPlayPauseBtn" type="button"></button>
                    <button class="yt-ctrl-btn" id="ytNextBtn" type="button" title="${escapeAttr(nextLabel)}" aria-label="${escapeAttr(nextLabel)}">
                      <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M5 4l10 8-10 8V4zm12 0h2v16h-2V4z"/></svg>
                    </button>
                    <div class="yt-vol-group">
                      <button class="yt-ctrl-btn" id="ytMuteBtn" type="button" title="${escapeAttr(muteLabel)}" aria-label="${escapeAttr(muteLabel)}"></button>
                      <input class="vol-slider yt-vol-slider" id="ytVolumeSlider" type="range" min="0" max="100" value="85" aria-label="Video Volume">
                    </div>
                    <span class="yt-time-display mono" id="ytTimeDisplay">0:00 / 0:00</span>
                    <span class="yt-current-chapter truncate hidden" id="ytCurrentChapter"></span>
                    <button class="yt-status-chip hidden" id="ytRatePill" type="button"></button>
                    <button class="yt-status-chip hidden" id="ytAbPill" type="button"></button>
                  </div>

                  <div class="yt-controls-group">
                    <button class="yt-ctrl-btn yt-cc-btn" id="ytCcBtn" type="button" aria-pressed="false" title="${escapeAttr(captionsLabel)}" aria-label="${escapeAttr(captionsLabel)}">
                      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="2"/><path d="M10 10.2a2.2 2.2 0 1 0 0 3.6M16.5 10.2a2.2 2.2 0 1 0 0 3.6" stroke-linecap="round"/></svg>
                    </button>
                    <button class="yt-ctrl-btn yt-settings-btn" id="ytSettingsBtn" type="button" title="${escapeAttr(settingsLabel)}" aria-label="${escapeAttr(settingsLabel)}" aria-haspopup="menu" aria-expanded="false">
                      <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l-.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51h.01a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>
                      <span class="yt-settings-badge hidden" id="ytSettingsBadge"></span>
                    </button>
                    <button class="yt-ctrl-btn" id="ytPipBtn" type="button" title="${escapeAttr(pipLabel)}" aria-label="${escapeAttr(pipLabel)}">
                      <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="11" width="7" height="5" rx="1" fill="currentColor" stroke="none"/></svg>
                    </button>
                    <button class="yt-ctrl-btn" id="ytTheaterBtn" type="button" aria-pressed="${this.theater}" title="${escapeAttr(theaterLabel)}" aria-label="${escapeAttr(theaterLabel)}">
                      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" aria-hidden="true"><rect x="3" y="6" width="18" height="12" rx="1.5"/></svg>
                    </button>
                    <button class="yt-ctrl-btn" id="ytFullscreenBtn" type="button" title="${escapeAttr(fullscreenLabel)}" aria-label="${escapeAttr(fullscreenLabel)}"></button>
                  </div>
                </div>
              </div>
            </div>

            <div class="yt-watch-meta">
              <div class="chapter-rail hidden" id="ytChapterRail"></div>

              <div class="section-bar" style="padding-top:6px;border-top:1px solid var(--border-hairline)">
                <div style="min-width:0">
                  <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
                    <div id="ytTitleText" style="font-size:16px;font-weight:650"></div>
                    <span class="tag-pill hidden" id="ytSyncBadge"></span>
                  </div>
                  <div class="section-sub" id="ytMetaSubText"></div>
                </div>
                <div class="yt-controls-group">
                  <button class="btn btn-sm" id="ytSubBtn" type="button"></button>
                  <button class="btn btn-sm" id="ytWatchLaterBtn" type="button"></button>
                  <button class="handoff-cta" id="ytHandoffBtn" type="button" title="${escapeAttr(handoffLabel)}" aria-label="${escapeAttr(handoffLabel)}">
                    <svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2"><path d="M9 18V5l12-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="16" r="3"/></svg>
                    <span id="ytHandoffLabel">${escapeHtml(handoffLabel)}</span>
                    <span class="mono" id="ytHandoffStamp" style="opacity:0.85">0:00</span>
                  </button>
                  <button class="btn btn-sm ${this.talkTranslate.enabled || this.talkTranslate.open ? "" : "hidden"} ${this.talkTranslate.open ? "btn-accent" : ""}" id="ytTalkBtn" type="button">${escapeHtml(RYTM.i18n?.getLocale?.() === "ja" ? "Talk翻訳" : "Talk")}</button>
                  <button class="btn btn-sm" id="ytDrawerToggleBtn" type="button">${escapeHtml(tr("yt_toggle_drawer", "Drawer"))}</button>
                </div>
              </div>
            </div>
          </div>

          <aside class="yt-drawer ${this.drawerOpen ? "" : "hidden"}" id="ytDrawerAside">
            <div class="chip-row">
              <button class="chip ${this.drawerMode === "related" ? "active" : ""}" data-drawer="related" type="button">${escapeHtml(tr("yt_related", "Related Videos"))}</button>
              <button class="chip ${this.drawerMode === "comments" ? "active" : ""}" data-drawer="comments" type="button">${escapeHtml(tr("yt_comments", "Comments"))}</button>
              <button class="chip ${this.drawerMode === "info" ? "active" : ""}" data-drawer="info" type="button">${escapeHtml(tr("yt_transcript", "Description & Chapters"))}</button>
            </div>
            <div id="ytDrawerBody"></div>
          </aside>

          <aside class="yt-talk-drawer ${this.talkTranslate.theme === "dark" ? "dark" : "light"} ${this.talkTranslate.open ? "" : "hidden"}" id="ytTalkDrawer"></aside>
        </div>
      `;

      this.videoElRef = container.querySelector("#ytVideoEl");
      this.bindCinemaEvents();
      this.syncPlayPauseUi();
      this.syncVolumeUi();
      this.syncTheaterUi();
      this.syncFullscreenUi();
      this.syncRateUi();
    }

    syncCinemaMetaDom() {
      const v = this.currentVideo;
      if (!v || !this.root) return;

      const posterImg = this.root.querySelector("#ytPosterImg");
      const posterTitle = this.root.querySelector("#ytPosterTitle");
      const posterSub = this.root.querySelector("#ytPosterSub");
      if (posterImg && v.thumbnail_url) posterImg.src = v.thumbnail_url;
      if (posterTitle) posterTitle.textContent = v.title || "";
      if (posterSub) posterSub.textContent = `ULTRAFASTYT CINEMA PREVIEW · /api/stream/video/${v.id}`;

      const fsTitle = this.root.querySelector("#ytFsTitle");
      const fsChannel = this.root.querySelector("#ytFsChannel");
      if (fsTitle) fsTitle.textContent = v.title || "";
      if (fsChannel) fsChannel.textContent = v.channel || "";

      const titleEl = this.root.querySelector("#ytTitleText");
      const subEl = this.root.querySelector("#ytMetaSubText");
      if (titleEl) titleEl.textContent = v.title || "";
      if (subEl) {
        const metaParts = [];
        if (v.view_count_text) metaParts.push(escapeHtml(v.view_count_text));
        if (v.published_text) metaParts.push(escapeHtml(formatPublishedDate(v.published_text)));
        if (this.videoMeta?.like_count_text) metaParts.push(`♥ ${escapeHtml(this.videoMeta.like_count_text)}`);
        if (this.videoMeta?.is_live) metaParts.push("LIVE");
        const chanId = v.channel_id || null;
        const chanHtml = v.channel
          ? (chanId
            ? `<button class="yt-channel-link" id="ytOpenChannelBtn" type="button" style="color:var(--text-primary);font-weight:600;padding:0;background:none;border:none;cursor:pointer;text-decoration:underline;text-underline-offset:2px">${escapeHtml(v.channel)}</button>`
            : `<span style="color:var(--text-primary);font-weight:600">${escapeHtml(v.channel)}</span>`)
          : "";
        subEl.innerHTML = [chanHtml, ...metaParts].filter(Boolean).join(" · ");
        subEl.querySelector("#ytOpenChannelBtn")?.addEventListener("click", () => {
          if (chanId) this.openChannel(chanId, v.channel);
        });
      }

      const subBtn = this.root.querySelector("#ytSubBtn");
      const wlBtn = this.root.querySelector("#ytWatchLaterBtn");
      const channelId = v.channel_id || null;
      const isSub = Boolean(channelId && this.subscriptions.some((s) => s.channel_id === channelId));
      const isSaved = this.watchLater.some((w) => w.id === v.id);
      if (subBtn) {
        subBtn.classList.toggle("hidden", !channelId);
        subBtn.disabled = !channelId;
        subBtn.classList.toggle("btn-accent", isSub);
        subBtn.textContent = isSub ? tr("yt_subscribed", "Subscribed") : tr("yt_subscribe", "Subscribe");
      }
      if (wlBtn) {
        wlBtn.classList.toggle("btn-accent", isSaved);
        wlBtn.textContent = isSaved ? tr("yt_saved", "Saved") : tr("yt_save_later", "Watch Later");
      }

      const handoffLbl = this.root.querySelector("#ytHandoffLabel");
      if (handoffLbl) {
        handoffLbl.textContent = tr("yt_handoff_music", "Switch to Music Axis (Shift+M)");
        const handoffBtn = handoffLbl.closest("button");
        handoffBtn.title = handoffLbl.textContent;
        handoffBtn.setAttribute("aria-label", handoffBtn.title);
      }
      const fsHandoffBtn = this.root.querySelector("#ytFsHandoffBtn");
      const fsHandoffLbl = this.root.querySelector("#ytFsHandoffLabel");
      if (fsHandoffBtn && fsHandoffLbl) {
        const hl = tr("yt_handoff_music", "Switch to Music Axis (Shift+M)");
        fsHandoffLbl.textContent = hl;
        fsHandoffBtn.title = hl;
        fsHandoffBtn.setAttribute("aria-label", hl);
      }

      const drawerBtn = this.root.querySelector("#ytDrawerToggleBtn");
      if (drawerBtn) drawerBtn.textContent = tr("yt_toggle_drawer", "Drawer");
      const nextBtn = this.root.querySelector("#ytNextBtn");
      if (nextBtn) {
        const hasNext = Boolean(this.nextVideoHint()?.id);
        nextBtn.disabled = !hasNext;
        const nl = tr("yt_next_video", "Next (Shift+N)");
        nextBtn.title = nl;
        nextBtn.setAttribute("aria-label", nl);
      }
      const pipBtn = this.root.querySelector("#ytPipBtn");
      if (pipBtn) {
        const pl = `${tr("yt_pip", "Picture-in-Picture")} (I)`;
        pipBtn.title = pl;
        pipBtn.setAttribute("aria-label", pl);
      }
      const ccBtn = this.root.querySelector("#ytCcBtn");
      if (ccBtn) {
        ccBtn.title = `${tr("yt_captions", "Captions")} (C)`;
        ccBtn.setAttribute("aria-label", ccBtn.title);
      }
      const settingsBtn = this.root.querySelector("#ytSettingsBtn");
      if (settingsBtn) {
        const sl = tr("yt_settings", "Settings");
        settingsBtn.title = sl;
        settingsBtn.setAttribute("aria-label", sl);
      }
      const statsTitle = this.root.querySelector("#ytStatsTitle");
      if (statsTitle) statsTitle.textContent = tr("yt_stats_for_nerds", "Stats for nerds");
      const retryBtn = this.root.querySelector("#ytRetryBtn");
      if (retryBtn) retryBtn.textContent = tr("yt_retry", "Retry Video");
      const loadLbl = this.root.querySelector("#ytLoadingLabel");
      if (loadLbl) loadLbl.textContent = this.recovery.label || tr("yt_buffering", "Buffering stream...");
      this.root.querySelector("#ytContextMenu")?.setAttribute("aria-label", contextMenuLabel());

      const drawerRel = this.root.querySelector('[data-drawer="related"]');
      const drawerCmt = this.root.querySelector('[data-drawer="comments"]');
      const drawerInfo = this.root.querySelector('[data-drawer="info"]');
      if (drawerRel) drawerRel.textContent = tr("yt_related", "Related Videos");
      if (drawerCmt) drawerCmt.textContent = tr("yt_comments", "Comments");
      if (drawerInfo) drawerInfo.textContent = tr("yt_transcript", "Description & Chapters");

      const rail = this.root.querySelector("#ytChapterRail");
      const chapters = Array.isArray(v.chapters) ? v.chapters : [];
      if (rail) {
        if (!chapters.length) {
          rail.classList.add("hidden");
          rail.innerHTML = "";
        } else {
          rail.classList.remove("hidden");
          rail.innerHTML = chapters.map((ch, idx) => `
            <button class="chapter-pill" data-ch-idx="${idx}" data-ch-ms="${ch.start_ms}" type="button">
              <span class="mono" style="color:var(--accent-luminous)">${fmtTime(ch.start_ms)}</span>
              <span>${escapeHtml(ch.title)}</span>
            </button>
          `).join("");
          rail.querySelectorAll("[data-ch-ms]").forEach((pill) => {
            pill.addEventListener("click", () => this.seekToMs(Number(pill.dataset.chMs) || 0));
          });
        }
      }

      this.syncAbLoopUi();
      this.syncQualityUi();
      this.syncRateUi();
      this.syncVolumeUi();
      this.syncPlayPauseUi();
      this.syncTheaterUi();
      this.syncFullscreenUi();
      this.syncModeBadgeUi();
      this.syncCaptionControls();
      this.syncStatsHud();
      this.renderTalkTranslatePanel();
    }

    setOverlayState({ loading = false, error = null } = {}) {
      const loadEl = this.root?.querySelector("#ytLoadingOverlay");
      const errEl = this.root?.querySelector("#ytErrorOverlay");
      const errMsg = this.root?.querySelector("#ytErrorMsg");
      const loadLabel = this.root?.querySelector("#ytLoadingLabel");
      if (loadLabel) loadLabel.textContent = this.recovery.label || tr("yt_buffering", "Buffering stream...");
      if (loadEl) loadEl.classList.toggle("hidden", !loading);
      if (errEl) errEl.classList.toggle("hidden", !error);
      if (errMsg && error) errMsg.textContent = error;
    }

    syncPlayPauseUi() {
      const btn = this.root?.querySelector("#ytPlayPauseBtn");
      const playing = this.isBackendOrLocalPlaying();
      if (btn) {
        const ja = RYTM.i18n?.getLocale?.() === "ja";
        btn.innerHTML = playing ? svgPauseIcon() : svgPlayIcon();
        btn.title = playing ? (ja ? "一時停止 (Space / K)" : "Pause (Space / K)") : (ja ? "再生 (Space / K)" : "Play (Space / K)");
        btn.setAttribute("aria-label", btn.title);
      }
      if (!playing) this.setControlsIdle(false);
      else this.wakePlayerControls();
      this.syncLoopUi();
    }

    syncAbLoopUi() {
      const pill = this.root?.querySelector("#ytAbPill");
      if (pill) {
        const active = Boolean(this.abLoop);
        const pending = this.pendingA !== null && !active;
        pill.classList.toggle("hidden", !active && !pending);
        if (active) {
          pill.textContent = `A-B ${fmtTime(this.abLoop[0])}-${fmtTime(this.abLoop[1])}`;
          pill.setAttribute("aria-label", pill.textContent);
        } else if (pending) {
          pill.textContent = `A ${fmtTime(this.pendingA)}`;
          pill.setAttribute("aria-label", pill.textContent);
        }
      }
      this.renderSettingsMenuIfOpen();
    }

    syncLoopUi() {
      this.renderSettingsMenuIfOpen();
    }

    syncTheaterUi() {
      const btn = this.root?.querySelector("#ytTheaterBtn");
      if (!btn) return;
      btn.classList.toggle("active", this.theater);
      btn.setAttribute("aria-pressed", String(this.theater));
      const lbl = `${this.theater ? tr("yt_theater_exit", "Default view") : tr("yt_theater", "Theater")} (T)`;
      btn.title = lbl;
      btn.setAttribute("aria-label", lbl);
    }

    syncFullscreenUi(active = Boolean(fullscreenElement())) {
      const btn = this.root?.querySelector("#ytFullscreenBtn");
      if (!btn) return;
      btn.classList.toggle("active", active);
      btn.innerHTML = svgFullscreenIcon(active);
      const lbl = `${active ? tr("yt_exit_fullscreen", "Exit Fullscreen") : tr("yt_fullscreen", "Fullscreen")} (F)`;
      btn.title = lbl;
      btn.setAttribute("aria-label", lbl);
    }

    syncRateUi() {
      const pill = this.root?.querySelector("#ytRatePill");
      if (pill) {
        const isNormal = Math.abs(this.playbackRate - 1.0) <= 0.001;
        pill.classList.toggle("hidden", isNormal);
        if (!isNormal) {
          const text = `${Number(this.playbackRate.toFixed(2))}×`;
          pill.textContent = text;
          const lbl = `${tr("yt_playback_speed", "Playback speed")} ${text}`;
          pill.title = lbl;
          pill.setAttribute("aria-label", lbl);
        }
      }
      this.renderSettingsMenuIfOpen();
    }

    syncVolumeUi() {
      const slider = this.root?.querySelector("#ytVolumeSlider");
      const muteBtn = this.root?.querySelector("#ytMuteBtn");
      const effVol = this.volumeState.muted ? 0 : Math.round((this.volumeState.volume ?? 0.85) * 100);
      if (slider && document.activeElement !== slider) {
        slider.value = String(effVol);
      }
      if (muteBtn) {
        const muted = this.volumeState.muted || effVol === 0;
        muteBtn.classList.toggle("active", muted);
        muteBtn.innerHTML = svgVolumeIcon(muted, this.volumeState.volume ?? 0.85);
        muteBtn.title = muteButtonLabel(muted);
        muteBtn.setAttribute("aria-label", muteBtn.title);
      }
    }

    syncQualityUi() {
      const badge = this.root?.querySelector("#ytSettingsBadge");
      const activeFmt = this.stream.activeFormat;
      if (badge) {
        const h = activeFmt?.height || 0;
        if (h >= 2160) {
          badge.textContent = "4K";
          badge.classList.remove("hidden");
        } else if (h >= 1440) {
          badge.textContent = "QHD";
          badge.classList.remove("hidden");
        } else if (h >= 720) {
          badge.textContent = "HD";
          badge.classList.remove("hidden");
        } else if (Math.abs(this.playbackRate - 1.0) > 0.001) {
          badge.textContent = `${Number(this.playbackRate.toFixed(2))}×`;
          badge.classList.remove("hidden");
        } else {
          badge.classList.add("hidden");
        }
      }
      this.renderSettingsMenuIfOpen();
    }

    syncModeBadgeUi() {
      const badge = this.root?.querySelector("#ytSyncBadge");
      if (!badge) return;
      if (this.stream.videoMode === "synced_native") {
        badge.textContent = tr("yt_synced_native", "Synced Native Audio");
        badge.classList.remove("hidden");
      } else if (this.stream.activeFormat && this.stream.activeFormat.height) {
        badge.textContent = `${this.stream.activeFormat.height}p`;
        badge.classList.remove("hidden");
      } else {
        badge.classList.add("hidden");
      }
      this.syncLoopUi();
    }

    syncCaptionControls() {
      const ccBtn = this.root?.querySelector("#ytCcBtn");
      if (ccBtn) {
        const enabled = Boolean(this.captions.enabled);
        ccBtn.classList.toggle("active", enabled);
        ccBtn.setAttribute("aria-pressed", String(enabled));
      }
      this.renderSettingsMenuIfOpen();
    }

    bindCinemaEvents() {
      const videoEl = this.getVideoEl();
      const frame = this.root.querySelector("#ytPlayerFrame");
      const controls = this.root.querySelector("#ytPlayerControls");
      const scrubber = this.root.querySelector("#ytScrubber");

      this.bindVideoElementEvents(videoEl);

      if (controls) {
        controls.addEventListener("pointerenter", () => {
          this.pointerInControls = true;
          this.wakePlayerControls();
        });
        controls.addEventListener("pointerleave", () => {
          this.pointerInControls = false;
          this.wakePlayerControls();
        });
      }

      if (frame) {
        frame.addEventListener("pointermove", () => this.wakePlayerControls());
        frame.addEventListener("pointerdown", () => this.wakePlayerControls());
        frame.addEventListener("focusin", () => this.wakePlayerControls());
        frame.addEventListener("mouseleave", () => {
          this.pointerInControls = false;
          if (this.isBackendOrLocalPlaying() && !this.settingsOpen && !this.contextMenuOpen && !this.scrubbing) {
            clearTimeout(this.idleTimer);
            this.idleTimer = setTimeout(() => this.setControlsIdle(true), 500);
          }
        });

        frame.addEventListener("click", (e) => {
          if (e.button !== 0) return;
          if (this.suppressNextCanvasClick) {
            this.suppressNextCanvasClick = false;
            return;
          }
          if (e.target.closest(CANVAS_CLICK_EXCLUSIONS)) {
            return;
          }
          if (this.settingsOpen || this.contextMenuOpen) {
            this.closeMenus();
            return;
          }
          clearTimeout(this.clickPlayTimer);
          this.clickPlayTimer = setTimeout(() => {
            this.clickPlayTimer = null;
            const willPlay = !this.isBackendOrLocalPlaying();
            this.togglePlayPause();
            this.showBezel(willPlay ? "▶" : "❚❚");
            this.wakePlayerControls();
          }, 250);
        });

        frame.addEventListener("dblclick", (e) => {
          if (e.target.closest(CANVAS_CLICK_EXCLUSIONS)) {
            return;
          }
          clearTimeout(this.clickPlayTimer);
          this.clickPlayTimer = null;
          const rect = frame.getBoundingClientRect();
          const relX = rect.width ? (e.clientX - rect.left) / rect.width : 0.5;
          if (relX < 0.3) {
            this.seekByMs(-10000);
            this.showBezel("-10s");
          } else if (relX > 0.7) {
            this.seekByMs(10000);
            this.showBezel("+10s");
          } else {
            this.toggleFullscreen();
          }
          this.wakePlayerControls();
        });

        frame.addEventListener("contextmenu", (e) => {
          if (e.target.closest("input, textarea, select")) return;
          e.preventDefault();
          this.openContextMenu(e.clientX, e.clientY);
        });
      }

      this.root.querySelector("#ytRetryBtn")?.addEventListener("click", () => {
        if (!this.currentVideo) return;
        STREAM_CATALOG_CACHE.delete(this.currentVideo.id);
        const pos = this.getCurrentPositionMs();
        this.loadVideoById(this.currentVideo.id, pos, { notifyBackend: true, videoHint: this.currentVideo });
      });

      this.root.querySelector("#ytPlayPauseBtn")?.addEventListener("click", () => {
        const willPlay = !this.isBackendOrLocalPlaying();
        this.togglePlayPause();
        this.showBezel(willPlay ? "▶" : "❚❚");
        this.wakePlayerControls();
      });
      this.root.querySelector("#ytNextBtn")?.addEventListener("click", () => this.playNextRelated());
      this.root.querySelector("#ytMuteBtn")?.addEventListener("click", () => this.toggleMute());
      this.root.querySelector("#ytVolumeSlider")?.addEventListener("input", (e) => {
        this.setVolume(Number(e.target.value) / 100);
      });

      if (scrubber) {
        const hoverTip = this.root.querySelector("#ytHoverPreview");
        const computeRatio = (clientX) => {
          const rect = scrubber.getBoundingClientRect();
          if (!rect.width) return 0;
          return Math.max(0, Math.min(1, (clientX - rect.left) / rect.width));
        };
        const updateHover = (clientX) => {
          const rect = scrubber.getBoundingClientRect();
          const ratio = computeRatio(clientX);
          const dur = this.getDurationMs();
          const targetMs = ratio * dur;
          if (hoverTip && dur > 0) {
            const ch = (this.currentVideo?.chapters || []).reduce((acc, item) => (
              targetMs >= item.start_ms ? item : acc
            ), null);
            hoverTip.textContent = ch ? `${fmtTime(targetMs)} · ${ch.title}` : fmtTime(targetMs);
            const tipX = Math.max(28, Math.min(rect.width - 28, Math.round(ratio * rect.width)));
            hoverTip.style.left = `${tipX}px`;
            hoverTip.classList.remove("hidden");
          }
          if (this.scrubbing && dur > 0) {
            const fill = this.root.querySelector("#ytScrubFill");
            const thumb = this.root.querySelector("#ytScrubThumb");
            const timeEl = this.root.querySelector("#ytTimeDisplay");
            if (fill) fill.style.width = `${ratio * 100}%`;
            if (thumb) thumb.style.left = `${ratio * 100}%`;
            if (timeEl) timeEl.textContent = `${fmtTime(targetMs)} / ${fmtTime(dur)}`;
          }
        };

        scrubber.addEventListener("pointerdown", (e) => {
          this.scrubbing = true;
          scrubber.classList.add("dragging");
          this.wakePlayerControls();
          try { scrubber.setPointerCapture(e.pointerId); } catch (_) {}
          updateHover(e.clientX);
        });
        scrubber.addEventListener("pointermove", (e) => updateHover(e.clientX));
        const commitScrub = (e) => {
          if (!this.scrubbing) return;
          this.scrubbing = false;
          scrubber.classList.remove("dragging");
          try { scrubber.releasePointerCapture(e.pointerId); } catch (_) {}
          const dur = this.getDurationMs();
          if (dur > 0) this.seekToMs(computeRatio(e.clientX) * dur);
          this.wakePlayerControls();
        };
        scrubber.addEventListener("pointerup", commitScrub);
        scrubber.addEventListener("pointercancel", commitScrub);
        scrubber.addEventListener("pointerleave", () => hoverTip && hoverTip.classList.add("hidden"));
        scrubber.addEventListener("keydown", (e) => {
          if (e.isComposing || e.keyCode === 229) return;
          const key = e.key;
          if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(key)) return;
          e.preventDefault();
          e.stopPropagation();
          if (key === "ArrowLeft" || key === "ArrowRight") {
            const delta = key === "ArrowLeft" ? -5000 : 5000;
            this.seekByMs(delta);
            this.showBezel(delta < 0 ? "-5s" : "+5s");
          } else {
            this.seekToMs(key === "Home" ? 0 : Math.max(0, this.getDurationMs() - 2000));
            this.showBezel(fmtTime(this.getCurrentPositionMs()));
          }
          this.wakePlayerControls();
        });
      }

      this.root.querySelector("#ytCcBtn")?.addEventListener("click", () => {
        this.toggleCaptions();
        this.wakePlayerControls();
      });
      this.root.querySelector("#ytSettingsBtn")?.addEventListener("click", (e) => {
        e.stopPropagation();
        this.toggleSettingsMenu();
      });
      this.root.querySelector("#ytRatePill")?.addEventListener("click", (e) => {
        e.stopPropagation();
        this.openSettingsMenu("speed");
      });
      this.root.querySelector("#ytAbPill")?.addEventListener("click", (e) => {
        e.stopPropagation();
        this.openSettingsMenu("home");
      });
      this.root.querySelector("#ytStatsCloseBtn")?.addEventListener("click", () => this.toggleStatsForNerds(false));
      this.root.querySelector("#ytPipBtn")?.addEventListener("click", () => this.togglePip());
      this.root.querySelector("#ytTheaterBtn")?.addEventListener("click", () => this.toggleTheater());
      this.root.querySelector("#ytFullscreenBtn")?.addEventListener("click", () => this.toggleFullscreen());
      this.root.querySelector("#ytFsHandoffBtn")?.addEventListener("click", () => this.triggerHandoffToMusic());
      this.root.querySelector("#ytHandoffBtn")?.addEventListener("click", () => this.triggerHandoffToMusic());
      this.root.querySelector("#ytTalkBtn")?.addEventListener("click", () => this.toggleTalkTranslate());
      this.root.querySelector("#ytDrawerToggleBtn")?.addEventListener("click", () => {
        this.drawerOpen = !this.drawerOpen;
        if (this.drawerOpen && this.talkTranslate.open) {
          this.talkTranslate.open = false;
          this.root.querySelector(".yt-cinema-grid")?.classList.remove("talk-open");
          this.root.querySelector("#ytTalkDrawer")?.classList.add("hidden");
        }
        this.root.querySelector(".yt-cinema-grid")?.classList.toggle("drawer-collapsed", !this.drawerOpen);
        this.root.querySelector("#ytDrawerAside")?.classList.toggle("hidden", !this.drawerOpen);
      });

      this.root.querySelectorAll("[data-drawer]").forEach((btn) => {
        btn.addEventListener("click", () => {
          this.drawerMode = btn.dataset.drawer;
          this.root.querySelectorAll("[data-drawer]").forEach((b) => b.classList.toggle("active", b === btn));
          this.renderDrawerBody();
        });
      });

      this.root.querySelector("#ytSubBtn")?.addEventListener("click", async (e) => {
        const v = this.currentVideo;
        const cid = v?.channel_id || null;
        if (!cid) {
          this.hooks.toast?.("info", RYTM.i18n?.getLocale?.() === "ja" ? "チャンネル情報がありません" : "Channel information unavailable");
          return;
        }
        const btn = e.currentTarget;
        const exists = this.subscriptions.some((s) => s.channel_id === cid);
        try {
          if (exists) await RYTM.api.unsubscribeChannel(cid);
          else await RYTM.api.subscribeChannel({ channel_id: cid, name: v.channel || cid, avatar_url: v.channel_avatar || null });
          await this.loadSubscriptions();
          const nowSub = this.subscriptions.some((s) => s.channel_id === cid);
          btn.classList.toggle("btn-accent", nowSub);
          btn.textContent = nowSub ? tr("yt_subscribed", "Subscribed") : tr("yt_subscribe", "Subscribe");
        } catch (err) {
          this.hooks.toast?.("error", err?.message || String(err));
        }
      });

      this.root.querySelector("#ytWatchLaterBtn")?.addEventListener("click", async (e) => {
        const v = this.currentVideo;
        if (!v) return;
        const btn = e.currentTarget;
        const exists = this.watchLater.some((w) => w.id === v.id);
        try {
          if (exists) await RYTM.api.removeWatchLater(v.id);
          else await RYTM.api.addWatchLater(v);
          await this.loadWatchLater();
          const nowSaved = this.watchLater.some((w) => w.id === v.id);
          btn.classList.toggle("btn-accent", nowSaved);
          btn.textContent = nowSaved ? tr("yt_saved", "Saved") : tr("yt_save_later", "Watch Later");
        } catch (err) {
          this.hooks.toast?.("error", err?.message || String(err));
        }
      });
    }

    bindVideoElementEvents(videoEl) {
      if (!videoEl) return;
      const on = (event, handler) => videoEl.addEventListener(event, () => {
        if (this.isCurrentMedia(videoEl) && !this.stream.audioOnly && this.recovery.retryTimer === null) handler();
      });

      on("loadedmetadata", () => {
        const seekMs = this.stream.pendingSeekMs;
        this.stream.pendingSeekMs = null;
        if (seekMs > 0 && Number.isFinite(videoEl.duration)) {
          videoEl.currentTime = Math.min(videoEl.duration, seekMs / 1000);
        }
        this.renderScrubMarkers();
        this.updateBufferedHud();
        this.updateTimelineHud();
      });
      on("loadeddata", () => {
        this.maybeAutoplayVideo(videoEl);
        this.syncBufferingOverlay(videoEl);
        this.updateBufferedHud();
      });
      on("canplay", () => {
        this.clearStallWatchdog(videoEl);
        this.maybeAutoplayVideo(videoEl);
        this.syncCompanionAudioState(videoEl);
        this.syncBufferingOverlay(videoEl);
      });
      on("playing", () => {
        this.clearStallWatchdog(videoEl);
        this.syncPlayPauseUi();
        this.ensureAudioTap();
        this.syncCompanionAudioState(videoEl);
        this.syncBufferingOverlay(videoEl);
      });
      on("waiting", () => this.watchForStall(videoEl));
      on("stalled", () => this.watchForStall(videoEl));
      on("progress", () => this.updateBufferedHud());
      on("timeupdate", () => {
        this.noteMediaProgress(videoEl);
        if (this.isSyncedNative()) return;
        const posMs = Math.floor(videoEl.currentTime * 1000);
        if (this.abLoop && posMs >= this.abLoop[1] && !videoEl.paused) {
          this.seekToMs(this.abLoop[0]);
          return;
        }
        this.checkSponsorBlock(posMs);
        this.updateTimelineHud();
      });
      on("play", () => {
        this.stream.pendingAutoplay = true;
        this.syncPlayPauseUi();
        this.ensureAudioTap();
        this.syncCompanionAudioState(videoEl);
      });
      on("pause", () => {
        this.clearStallWatchdog(videoEl);
        this.syncPlayPauseUi();
        this.stopAudioTap();
        this.syncCompanionAudioState(videoEl);
        this.syncBufferingOverlay(videoEl);
        this.saveCurrentProgress(true);
      });
      on("ended", () => {
        if (this.abLoop || this.loopSingle) {
          if (!this.stream.pendingAutoplay) return;
          this.seekToMs(this.abLoop?.[0] ?? 0);
          const seq = this.loadSeq;
          this.maybeAutoplayVideo(videoEl);
          if (!this.isBackendOrLocalPlaying()) {
            RYTM.api.resume().then((snap) => { if (seq === this.loadSeq && snap) this.onBackendState(snap); }).catch(() => {});
          }
          return;
        }
        this.saveCurrentProgress(true);
        if (this.sync.endedReportedEpoch !== this.sync.syncEpoch) {
          this.sync.endedReportedEpoch = this.sync.syncEpoch;
          RYTM.api.videoEnded(this.currentVideo.id, this.sync.syncEpoch).catch(() => {});
        }
      });
      on("error", () => this.handleVideoLoadError(videoEl));
    }

    maybeAutoplayVideo(videoEl) {
      if (!this.isCurrentMedia(videoEl) || this.stream.audioOnly || this.recovery.retryTimer !== null ||
          !this.stream.pendingAutoplay || !videoEl.paused || videoEl.readyState < 2) return;
      if (this.isSyncedNative() && !this.isBackendOrLocalPlaying()) return;
      if (this.shouldUseCompanionAudio() && !(this.companionAudioEl?.readyState >= 2)) return;
      videoEl.play().catch(() => {});
    }

    renderScrubMarkers() {
      const container = this.root?.querySelector("#ytScrubMarkers");
      const v = this.currentVideo;
      const dur = this.getDurationMs() || v?.duration_ms || 0;
      if (!container || !v || !dur) {
        if (container) container.innerHTML = "";
        return;
      }
      let html = "";
      this.sponsorSegments.forEach((seg) => {
        const left = (seg.start_ms / dur) * 100;
        const width = Math.max(0.6, ((seg.end_ms - seg.start_ms) / dur) * 100);
        html += `<span class="sb-seg" data-cat="${escapeAttr(seg.category)}" title="SponsorBlock: ${escapeAttr(seg.category)}" style="left:${left}%;width:${width}%"></span>`;
      });
      (v.chapters || []).forEach((ch) => {
        if (ch.start_ms > 0) {
          const left = (ch.start_ms / dur) * 100;
          html += `<span class="chapter-tick" style="left:${left}%"></span>`;
        }
      });
      if (this.abLoop) {
        const left = (this.abLoop[0] / dur) * 100;
        const width = Math.max(0.8, ((this.abLoop[1] - this.abLoop[0]) / dur) * 100);
        html += `<span class="ab-range" style="left:${left}%;width:${width}%"></span>`;
      }
      if (this.pendingA !== null) {
        const left = Math.max(0, Math.min(99.5, (this.pendingA / dur) * 100));
        html += `<span class="ab-range" role="img" aria-label="A: ${fmtTime(this.pendingA)}" style="left:${left}%;width:0"></span>`;
      }
      container.innerHTML = html;
    }

    renderDrawerBody() {
      const body = this.root?.querySelector("#ytDrawerBody");
      const v = this.currentVideo;
      if (!body || !v) return;
      if (this.drawerMode === "info") {
        body.innerHTML = `
          <div class="selectable" style="font-size:12.5px;color:var(--text-secondary);white-space:pre-wrap;line-height:1.65">${escapeHtml(v.description || "No description provided.")}</div>
          ${(v.chapters || []).length ? `
            <div style="margin-top:12px;display:flex;flex-direction:column;gap:5px">
              ${v.chapters.map((c) => `
                <button class="shortcut-row" data-jump-ms="${c.start_ms}" type="button">
                  <span class="truncate">${escapeHtml(c.title)}</span>
                  <span class="mono" style="color:var(--accent-luminous)">${fmtTime(c.start_ms)}</span>
                </button>
              `).join("")}
            </div>
          ` : ""}
        `;
        body.querySelectorAll("[data-jump-ms]").forEach((btn) => {
          btn.addEventListener("click", () => this.seekToMs(Number(btn.dataset.jumpMs) || 0));
        });
        return;
      }

      if (this.drawerMode === "comments") {
        this.renderCommentsDrawer(body, v);
        return;
      }

      const visibleRelated = this.filterShorts(this.related);
      body.innerHTML = visibleRelated.map((item) => {
        const prog = this.progressMap.get(item.id);
        const progPct = progressPercent(prog);
        const isLive = Boolean(item.is_live || item.live);
        const durMs = Number(item.duration_ms);
        const durHtml = isLive ? "LIVE" : (durMs >= 1000 ? fmtTime(durMs) : "");
        return `
        <button class="yt-related-item" data-rel-id="${escapeAttr(item.id)}" type="button" style="width:100%;text-align:left">
          <span style="position:relative;overflow:hidden;border-radius:7px">
            <img class="yt-related-thumb" src="${escapeAttr(item.thumbnail_url)}" alt="">
            ${progPct > 0 ? `<span class="video-progress-bar"><span style="width:${progPct}%"></span></span>` : ""}
          </span>
          <span style="min-width:0">
            <span style="display:block;font-size:12.5px;font-weight:600;line-height:1.3">${escapeHtml(item.title)}</span>
            <span class="section-sub truncate" style="display:block;margin-top:3px">${escapeHtml(item.channel)}</span>
            ${durHtml ? `<span class="mono" style="display:block;font-size:10px;color:var(--text-muted);margin-top:2px">${durHtml}</span>` : ""}
          </span>
        </button>
      `;
      }).join("");

      const relMap = new Map(visibleRelated.map((r) => [r.id, r]));
      body.querySelectorAll("[data-rel-id]").forEach((el) => {
        const id = el.dataset.relId;
        RYTM.app?.attachPrefetchHandlers?.(el, () => id, true);
        el.addEventListener("pointerenter", () => this.prefetchVideo(id));
        el.addEventListener("focus", () => this.prefetchVideo(id));
        el.addEventListener("pointerdown", () => this.prefetchVideo(id));
        el.addEventListener("click", () => {
          this.loadVideoById(id, null, { videoHint: relMap.get(id) || null });
        });
      });
    }

    nextVideoHint() {
      return this.filterShorts(this.related)[0] || null;
    }

    bindVideoCardEvents(mount, itemMap) {
      mount.querySelectorAll("[data-vid-id]").forEach((el) => {
        const id = el.dataset.vidId;
        RYTM.app?.attachPrefetchHandlers?.(el, () => id, true);
        el.addEventListener("pointerenter", () => this.prefetchVideo(id));
        el.addEventListener("focusin", () => this.prefetchVideo(id));
        el.addEventListener("pointerdown", () => this.prefetchVideo(id));
        el.querySelector(".media-card-trigger").addEventListener("click", () => {
          this.loadVideoById(id, null, { videoHint: itemMap.get(id) || null });
        });
      });
    }

    renderCommentsDrawer(body, v) {
      if (this.commentsCache.has(v.id)) {
        const list = this.commentsCache.get(v.id) || [];
        if (!list.length) {
          body.innerHTML = `<div class="section-sub" style="padding:12px 4px">${escapeHtml(tr("yt_comments_empty", "No comments available."))}</div>`;
          return;
        }
        body.innerHTML = `<div class="yt-comments-list">${list.map((c) => {
          const initial = escapeHtml((c.author || "?").trim().charAt(0).toUpperCase() || "?");
          return `
            <div class="yt-comment-item">
              <div style="display:flex;align-items:center;gap:8px;margin-bottom:4px">
                ${c.avatar_url
                  ? `<img src="${escapeAttr(c.avatar_url)}" alt="" style="width:24px;height:24px;border-radius:50%;object-fit:cover">`
                  : `<span style="width:24px;height:24px;border-radius:50%;background:var(--bg-well);display:inline-flex;align-items:center;justify-content:center;font-size:11px;font-weight:700">${initial}</span>`}
                <span style="font-size:12px;font-weight:600;min-width:0" class="truncate" ${c.author_channel_id ? `data-cmt-chan="${escapeAttr(c.author_channel_id)}" data-cmt-name="${escapeAttr(c.author)}"` : ""}>
                  ${escapeHtml(c.author)}
                  ${c.is_creator ? `<span class="tag-pill accent" style="margin-left:4px">Creator</span>` : (c.is_verified ? ` ✓` : "")}
                </span>
                <span class="section-sub" style="margin-left:auto;font-size:10.5px">${escapeHtml(c.published_text || "")}</span>
              </div>
              <div class="selectable" style="font-size:12px;color:var(--text-secondary);line-height:1.5;white-space:pre-wrap">${escapeHtml(c.text)}</div>
              <div class="mono" style="font-size:10.5px;color:var(--text-muted);margin-top:4px;display:flex;gap:12px">
                <span>👍 ${escapeHtml(c.like_count_text || "0")}</span>
                ${c.reply_count_text ? `<span>💬 ${escapeHtml(c.reply_count_text)}</span>` : ""}
              </div>
            </div>
          `;
        }).join("")}</div>`;
        body.querySelectorAll("[data-cmt-chan]").forEach((el) => {
          el.style.cursor = "pointer";
          el.addEventListener("click", () => this.openChannel(el.dataset.cmtChan, el.dataset.cmtName || ""));
        });
        return;
      }

      body.innerHTML = `<div class="section-sub" style="padding:12px 4px">${escapeHtml(tr("yt_comments_loading", "Loading comments..."))}</div>`;
      if (this.commentsLoadingId === v.id || !RYTM.api.getYoutubeComments) return;
      this.commentsLoadingId = v.id;
      const vid = v.id;
      RYTM.api.getYoutubeComments(vid, 20).then((res) => {
        if (this.commentsLoadingId === vid) this.commentsLoadingId = null;
        const comments = Array.isArray(res) ? res : (res?.comments || []);
        this.commentsCache.set(vid, comments);
        if (this.currentVideo?.id === vid && this.drawerMode === "comments") {
          this.renderDrawerBody();
        }
      }).catch(() => {
        if (this.commentsLoadingId === vid) this.commentsLoadingId = null;
        if (this.currentVideo?.id === vid && this.drawerMode === "comments") {
          const curBody = this.root?.querySelector("#ytDrawerBody");
          if (curBody) {
            curBody.innerHTML = `
              <div class="section-sub" style="padding:12px 4px;display:flex;flex-direction:column;gap:8px;align-items:flex-start">
                <span>${escapeHtml(tr("yt_comments_error", "Failed to load comments."))}</span>
                <button class="btn btn-sm" id="ytCommentsRetryBtn" type="button">${escapeHtml(tr("yt_retry", "Retry"))}</button>
              </div>
            `;
            curBody.querySelector("#ytCommentsRetryBtn")?.addEventListener("click", () => {
              if (this.currentVideo?.id === vid && this.drawerMode === "comments") {
                this.renderCommentsDrawer(curBody, this.currentVideo);
              }
            });
          }
        }
      });
    }

    disconnectHomeObserver() {
      if (this.homeObserver) {
        try { this.homeObserver.disconnect(); } catch (_) {}
        this.homeObserver = null;
      }
    }

    renderHomeTab(mount) {
      this.disconnectHomeObserver();
      if (this.homeLoading && !this.homeSections.length) {
        mount.innerHTML = `<div class="section-sub" style="padding:24px">${escapeHtml(tr("yt_loading_home", "Loading YouTube feed..."))}</div>`;
        return;
      }
      const sections = this.homeSections
        .map((sec) => ({ title: sec.title, items: this.filterShorts(sec.items || []) }))
        .filter((sec) => sec.items.length > 0);

      if (!sections.length) {
        mount.innerHTML = `<div class="section-sub" style="padding:24px">${escapeHtml(tr("yt_empty_home", "Search YouTube above or subscribe to channels to populate your Home Feed."))}</div>`;
        return;
      }

      const allItems = new Map();
      sections.forEach((s) => s.items.forEach((v) => allItems.set(v.id, v)));

      const loadMoreHtml = this.homeContinuation ? `
        <div id="ytHomeLoadMoreWrap" style="display:flex;justify-content:center;padding:18px 0 8px">
          <button class="btn btn-sm" id="ytHomeLoadMoreBtn" type="button"${this.homeLoadingMore ? " disabled" : ""}>
            ${escapeHtml(this.homeLoadingMore ? tr("yt_loading", "Loading...") : tr("yt_load_more", "Load more"))}
          </button>
        </div>
      ` : "";

      mount.innerHTML = `
        <div style="display:flex;flex-direction:column;gap:20px">
          ${sections.map((sec) => `
            <div>
              <div class="section-bar" style="margin-bottom:10px">
                <h2 class="section-title">${escapeHtml(sec.title)}</h2>
              </div>
              <div class="card-grid">${sec.items.map((v) => videoCardHtml(v, this.progressMap.get(v.id))).join("")}</div>
            </div>
          `).join("")}
        </div>
        ${loadMoreHtml}
      `;
      this.bindVideoCardEvents(mount, allItems);

      const loadMoreWrap = mount.querySelector("#ytHomeLoadMoreWrap");
      const loadMoreBtn = mount.querySelector("#ytHomeLoadMoreBtn");
      if (loadMoreBtn) {
        loadMoreBtn.addEventListener("click", () => this.loadMoreHomeFeed());
      }
      if (loadMoreWrap && this.homeContinuation && typeof IntersectionObserver === "function") {
        this.homeObserver = new IntersectionObserver((entries) => {
          if (this.activeTab !== "home") return;
          if (entries.some((entry) => entry.isIntersecting)) {
            this.loadMoreHomeFeed();
          }
        }, {
          root: document.getElementById("mainContent") || null,
          rootMargin: "320px"
        });
        this.homeObserver.observe(loadMoreWrap);
      }
    }

    renderSearchTab(mount) {
      const visible = this.filterShorts(this.searchResults);
      if (!visible.length) {
        mount.innerHTML = `<div class="section-sub" style="padding:24px">${escapeHtml(tr("yt_empty_search", "No videos found for this query."))}</div>`;
        return;
      }
      const map = new Map(visible.map((v) => [v.id, v]));
      mount.innerHTML = `<div class="card-grid">${visible.map((v) => videoCardHtml(v, this.progressMap.get(v.id))).join("")}</div>`;
      this.bindVideoCardEvents(mount, map);
    }

    renderSubscriptionsTab(mount) {
      const visibleFeed = this.filterShorts(this.subFeed);
      const map = new Map(visibleFeed.map((v) => [v.id, v]));
      mount.innerHTML = `
        <div style="display:flex;flex-direction:column;gap:14px">
          <div class="chip-row">
            ${this.subscriptions.length
              ? this.subscriptions.map((s) => `<button class="chip active" data-sub-chan="${escapeAttr(s.channel_id)}" data-sub-name="${escapeAttr(s.name)}" type="button">${escapeHtml(s.name)}</button>`).join("")
              : `<span class="section-sub">${escapeHtml(tr("yt_empty_subs", "No channel subscriptions yet. Subscribe from any video."))}</span>`}
          </div>
          <div class="card-grid">
            ${visibleFeed.map((v) => videoCardHtml(v, this.progressMap.get(v.id))).join("")}
          </div>
        </div>
      `;
      mount.querySelectorAll("[data-sub-chan]").forEach((btn) => {
        btn.addEventListener("click", () => this.openChannel(btn.dataset.subChan, btn.dataset.subName || ""));
      });
      this.bindVideoCardEvents(mount, map);
    }

    renderWatchLaterTab(mount) {
      const visible = this.filterShorts(this.watchLater);
      if (!visible.length) {
        mount.innerHTML = `<div class="section-sub" style="padding:24px">${escapeHtml(tr("yt_empty_later", "Watch Later queue is empty."))}</div>`;
        return;
      }
      const map = new Map(visible.map((v) => [v.id, v]));
      mount.innerHTML = `<div class="card-grid">${visible.map((v) => videoCardHtml(v, this.progressMap.get(v.id))).join("")}</div>`;
      this.bindVideoCardEvents(mount, map);
    }

    async openChannel(channelId, channelName = "") {
      if (!channelId) return;
      this.channelPage = {
        id: channelId,
        name: channelName || channelId,
        items: [],
        loading: true
      };
      this.activeTab = "channel";
      this.syncTabButtons();
      this.renderActiveTab();

      try {
        const res = await RYTM.api.getYoutubeChannelVideos(channelId);
        if (this.channelPage.id !== channelId) return;
        this.channelPage.name = res?.channel_name || channelName || channelId;
        this.channelPage.items = Array.isArray(res?.items) ? res.items : [];
      } catch (_) {
        if (this.channelPage.id !== channelId) return;
        this.channelPage.items = [];
      } finally {
        if (this.channelPage.id === channelId) {
          this.channelPage.loading = false;
          this.syncTabButtons();
          if (this.activeTab === "channel") this.renderActiveTab();
        }
      }
    }

    renderChannelTab(mount) {
      const ch = this.channelPage;
      const visible = this.filterShorts(ch.items);
      const isSub = this.subscriptions.some((s) => s.channel_id === ch.id);
      const map = new Map(visible.map((v) => [v.id, v]));

      mount.innerHTML = `
        <div style="display:flex;flex-direction:column;gap:16px">
          <div class="yt-channel-banner">
            <div style="min-width:0">
              <div class="hero-kicker">${escapeHtml(tr("yt_channel", "Channel"))}</div>
              <h2 class="section-title truncate">${escapeHtml(ch.name || ch.id || "Channel")}</h2>
              <div class="section-sub">${ch.loading ? escapeHtml(tr("yt_loading_home", "Loading...")) : `${visible.length} videos`}</div>
            </div>
            <div class="yt-controls-group">
              ${this.currentVideo ? `<button class="btn btn-sm" id="ytBackCinemaBtn" type="button">${escapeHtml(tr("yt_cinema", "Cinema Player"))}</button>` : ""}
              <button class="btn btn-sm ${isSub ? "btn-accent" : ""}" id="ytChannelSubBtn" type="button">${escapeHtml(isSub ? tr("yt_subscribed", "Subscribed") : tr("yt_subscribe", "Subscribe"))}</button>
            </div>
          </div>
          ${ch.loading
            ? `<div class="section-sub" style="padding:16px">${escapeHtml(tr("yt_loading_home", "Loading channel videos..."))}</div>`
            : `<div class="card-grid">${visible.map((v) => videoCardHtml(v, this.progressMap.get(v.id))).join("")}</div>`}
        </div>
      `;

      mount.querySelector("#ytBackCinemaBtn")?.addEventListener("click", () => this.setTab("cinema"));
      mount.querySelector("#ytChannelSubBtn")?.addEventListener("click", async (e) => {
        const btn = e.currentTarget;
        const exists = this.subscriptions.some((s) => s.channel_id === ch.id);
        try {
          if (exists) await RYTM.api.unsubscribeChannel(ch.id);
          else await RYTM.api.subscribeChannel({ channel_id: ch.id, name: ch.name || ch.id, avatar_url: null });
          await this.loadSubscriptions();
          const nowSub = this.subscriptions.some((s) => s.channel_id === ch.id);
          btn.classList.toggle("btn-accent", nowSub);
          btn.textContent = nowSub ? tr("yt_subscribed", "Subscribed") : tr("yt_subscribe", "Subscribe");
        } catch (err) {
          this.hooks.toast?.("error", err?.message || String(err));
        }
      });
      this.bindVideoCardEvents(mount, map);
    }

    async loadProgressMap() {
      if (!RYTM.api.getYoutubeProgress) return;
      try {
        const res = await RYTM.api.getYoutubeProgress();
        const items = Array.isArray(res) ? res : (res?.items || []);
        this.progressMap.clear();
        for (const item of items) {
          if (item && item.video_id) this.progressMap.set(item.video_id, item);
        }
        this.progressLoaded = true;
        if (this.activeTab === "cinema" && this.currentVideo) {
          this.renderDrawerBody();
        } else if (this.activeTab !== "cinema") {
          this.renderActiveTab();
        }
      } catch (_) {}
    }

    getResumeMs(videoId) {
      const entry = this.progressMap.get(videoId);
      if (!entry || typeof entry.position_ms !== "number") return null;
      if (entry.position_ms <= 5000) return null;
      if (entry.duration_ms > 0 && entry.position_ms >= entry.duration_ms - 10000) return null;
      return entry.position_ms;
    }

    saveCurrentProgress(force = false, seq = this.loadSeq) {
      const v = this.currentVideo;
      const videoEl = this.getVideoEl();
      if (!RYTM.api.saveYoutubeProgress || !this.isCurrentMedia(videoEl, seq) ||
          (!RYTM.api.previewMode && videoEl.readyState < 2 && !(force && videoEl.currentTime > 0))) return;
      const now = Date.now();
      if (!force && now - this.lastProgressSaveAt < 5000) return;
      const posMs = this.getCurrentPositionMs();
      const durMs = this.getDurationMs() || v.duration_ms || 0;
      if (!force && posMs <= 0) return;
      this.lastProgressSaveAt = now;
      this.progressMap.set(v.id, {
        video_id: v.id,
        position_ms: posMs,
        duration_ms: durMs,
        updated_at: new Date().toISOString()
      });
      RYTM.api.saveYoutubeProgress(v.id, posMs, durMs).catch(() => {});
    }

    async runSearch(q) {
      const searchSeq = ++this.searchSeq;
      const direct = parseYouTubeInput(q);
      if (direct) {
        await this.loadVideoById(direct.id, direct.startMs);
        return;
      }

      const loadSeq = this.loadSeq;
      this.lastSearchQuery = q;
      try {
        const res = await RYTM.api.searchYoutube(q, this.hideShorts);
        if (searchSeq !== this.searchSeq || loadSeq !== this.loadSeq) return;
        this.searchResults = res?.items || [];
      } catch (err) {
        if (searchSeq !== this.searchSeq || loadSeq !== this.loadSeq) return;
        this.searchResults = [];
        this.hooks.toast?.("error", err?.message || String(err));
      }
      this.activeTab = "search";
      this.renderActiveTab();
    }

    async loadHomeFeed(force = false) {
      if (this.homeLoading && !force) return;
      const seq = ++this.homeFeedSeq;
      this.homeLoading = true;
      this.homeContinuation = null;
      this.homeLoadingMore = false;
      if (this.activeTab === "home") this.renderActiveTab();
      try {
        const res = await RYTM.api.getYoutubeHome(this.hideShorts);
        if (seq !== this.homeFeedSeq) return;
        this.homeSections = (res && Array.isArray(res.sections)) ? res.sections : [];
        this.homeContinuation = (res && typeof res.continuation === "string" && res.continuation) ? res.continuation : null;
        this.homeLoaded = true;
      } catch (_) {
        if (seq !== this.homeFeedSeq) return;
        this.homeSections = [];
        this.homeContinuation = null;
      } finally {
        if (seq === this.homeFeedSeq) {
          this.homeLoading = false;
          if (this.activeTab === "home") this.renderActiveTab();
        }
      }
    }

    async loadMoreHomeFeed() {
      if (!this.homeContinuation || this.homeLoadingMore) return;
      const prevToken = this.homeContinuation;
      const seq = this.homeFeedSeq;
      this.homeLoadingMore = true;
      const btn = this.root?.querySelector("#ytHomeLoadMoreBtn");
      if (btn) {
        btn.disabled = true;
        btn.textContent = tr("yt_loading", "Loading...");
      }
      try {
        const res = await RYTM.api.getYoutubeHome(this.hideShorts, prevToken);
        if (seq !== this.homeFeedSeq) return;
        const seenIds = new Set();
        this.homeSections.forEach((sec) => {
          (sec.items || []).forEach((item) => {
            if (item && item.id) seenIds.add(item.id);
          });
        });
        let addedCount = 0;
        const nextSections = (res && Array.isArray(res.sections)) ? res.sections : [];
        for (const sec of nextSections) {
          if (!sec || !Array.isArray(sec.items)) continue;
          const freshItems = [];
          for (const v of sec.items) {
            if (v && v.id && !seenIds.has(v.id)) {
              seenIds.add(v.id);
              freshItems.push(v);
            }
          }
          if (!freshItems.length) continue;
          addedCount += freshItems.length;
          const existingSec = this.homeSections.find((s) => (s.title || "") === (sec.title || ""));
          if (existingSec) {
            existingSec.items = [...(existingSec.items || []), ...freshItems];
          } else {
            this.homeSections.push({ ...sec, items: freshItems });
          }
        }
        this.homeContinuation = (addedCount > 0 && typeof res?.continuation === "string" && res.continuation && res.continuation !== prevToken)
          ? res.continuation
          : null;
      } catch (_) {
        if (seq !== this.homeFeedSeq) return;
        this.homeContinuation = null;
      } finally {
        if (seq === this.homeFeedSeq) {
          this.homeLoadingMore = false;
          if (this.activeTab === "home") this.renderActiveTab();
        }
      }
    }

    async loadSubscriptions() {
      const [subsRes, feedRes] = await Promise.all([
        RYTM.api.getSubscriptions().catch(() => ({ subscriptions: [] })),
        RYTM.api.getSubscriptionFeed().catch(() => ({ items: [] }))
      ]);
      this.subscriptions = subsRes.subscriptions || [];
      this.subFeed = feedRes.items || [];
      if (this.activeTab === "subscriptions") this.renderActiveTab();
      if (this.activeTab === "cinema" && this.currentVideo) this.syncCinemaMetaDom();
    }

    async loadWatchLater() {
      const res = await RYTM.api.getWatchLater().catch(() => ({ items: [] }));
      this.watchLater = res.items || [];
      if (this.activeTab === "watch-later") this.renderActiveTab();
      if (this.activeTab === "cinema" && this.currentVideo) this.syncCinemaMetaDom();
    }

    updateBufferedHud() {
      const bufEl = this.root?.querySelector("#ytScrubBuf");
      const videoEl = this.getVideoEl();
      if (!bufEl) return;
      if (RYTM.api.previewMode || !videoEl || !videoEl.buffered || !videoEl.buffered.length) {
        bufEl.style.width = RYTM.api.previewMode ? "100%" : "0%";
        return;
      }
      const durSec = Number.isFinite(videoEl.duration) && videoEl.duration > 0
        ? videoEl.duration
        : ((this.currentVideo?.duration_ms || 0) / 1000);
      if (!durSec) return;
      const cur = videoEl.currentTime || 0;
      let bufEnd = 0;
      for (let i = 0; i < videoEl.buffered.length; i++) {
        const s = videoEl.buffered.start(i);
        const e = videoEl.buffered.end(i);
        if (cur >= s - 0.5 && cur <= e + 0.5) {
          bufEnd = e;
          break;
        }
        if (e > bufEnd) bufEnd = e;
      }
      bufEl.style.width = `${Math.max(0, Math.min(100, (bufEnd / durSec) * 100))}%`;
    }

    updateTimelineHud() {
      const v = this.currentVideo;
      if (!v) return;
      const posMs = this.getCurrentPositionMs();
      const dur = this.getDurationMs() || 1;
      const pct = Math.max(0, Math.min(100, (posMs / dur) * 100));

      if (!this.scrubbing) {
        const fill = this.root?.querySelector("#ytScrubFill");
        const thumb = this.root?.querySelector("#ytScrubThumb");
        const scrubber = this.root?.querySelector("#ytScrubber");
        const timeEl = this.root?.querySelector("#ytTimeDisplay");
        if (fill) fill.style.width = `${pct}%`;
        if (thumb) thumb.style.left = `${pct}%`;
        if (scrubber) {
          scrubber.setAttribute("aria-valuenow", String(Math.round(pct)));
          scrubber.setAttribute("aria-valuetext", `${fmtTime(posMs)} / ${fmtTime(dur)}`);
        }
        if (timeEl) timeEl.textContent = `${fmtTime(posMs)} / ${fmtTime(dur)}`;
      }

      const stampEl = this.root?.querySelector("#ytHandoffStamp");
      if (stampEl) stampEl.textContent = fmtTime(posMs);

      const chapters = v.chapters || [];
      let activeIdx = -1;
      for (let i = 0; i < chapters.length; i++) {
        if (posMs >= chapters[i].start_ms) activeIdx = i;
      }
      const chBadge = this.root?.querySelector("#ytCurrentChapter");
      if (chBadge) {
        if (activeIdx >= 0 && chapters[activeIdx]?.title) {
          chBadge.textContent = `· ${chapters[activeIdx].title}`;
          chBadge.classList.remove("hidden");
        } else {
          chBadge.textContent = "";
          chBadge.classList.add("hidden");
        }
      }
      this.root?.querySelectorAll("#ytChapterRail .chapter-pill").forEach((pill, i) => {
        pill.classList.toggle("active", i === activeIdx);
      });

      this.renderCaptionCue(posMs);
      this.saveCurrentProgress(false);
    }

    startGlowLoop() {
      if (this.glowRaf) return;
      const step = (ts) => {
        this.glowRaf = requestAnimationFrame(step);
        if (document.hidden || ts - this.lastGlowAt < 60) return;
        this.lastGlowAt = ts;

        const glowCanvas = this.root?.querySelector("#ytGlowCanvas");
        const videoEl = this.getVideoEl();
        if (!glowCanvas) return;
        const style = getComputedStyle(glowCanvas);
        if (style.display === "none") return;
        const gctx = glowCanvas.getContext("2d");
        if (!gctx) return;

        if (videoEl && !videoEl.paused && videoEl.readyState >= 2 && videoEl.videoWidth > 0) {
          try {
            const sctx = this.sampleCanvas.getContext("2d");
            sctx.drawImage(videoEl, 0, 0, 24, 14);
            gctx.globalAlpha = 0.25;
            gctx.drawImage(this.sampleCanvas, 0, 0, glowCanvas.width, glowCanvas.height);
            gctx.globalAlpha = 1;
            return;
          } catch (_) {}
        }

        const grad = gctx.createLinearGradient(0, 0, 0, glowCanvas.height);
        grad.addColorStop(0, style.getPropertyValue("--bg-panel").trim() || "#202129");
        grad.addColorStop(1, style.getPropertyValue("--bg-canvas").trim() || "#0e0f12");
        gctx.clearRect(0, 0, glowCanvas.width, glowCanvas.height);
        gctx.fillStyle = grad;
        gctx.fillRect(0, 0, glowCanvas.width, glowCanvas.height);
      };
      this.glowRaf = requestAnimationFrame(step);
    }

    async toggleTalkTranslate(force = null) {
      const next = force === null ? !this.talkTranslate.open : Boolean(force);
      this.talkTranslate.open = next;
      if (next && this.drawerOpen) {
        this.drawerOpen = false;
      }
      const grid = this.root?.querySelector(".yt-cinema-grid");
      const aside = this.root?.querySelector("#ytDrawerAside");
      const talkDrawer = this.root?.querySelector("#ytTalkDrawer");
      const talkBtn = this.root?.querySelector("#ytTalkBtn");
      if (grid) {
        grid.classList.toggle("drawer-collapsed", !this.drawerOpen);
        grid.classList.toggle("talk-open", next);
      }
      if (aside) aside.classList.toggle("hidden", !this.drawerOpen);
      if (talkDrawer) talkDrawer.classList.toggle("hidden", !next);
      if (talkBtn) {
        talkBtn.classList.toggle("hidden", !(this.talkTranslate.enabled || next));
        talkBtn.classList.toggle("btn-accent", next);
      }
      if (next) {
        await this.refreshTalkStatus(true);
        await this.ensureTalkCaptionsLoaded();
        await this.syncTalkTranslate(this.getCurrentPositionMs());
      }
      this.renderTalkTranslatePanel();
    }

    async refreshTalkStatus(force = false) {
      const tt = this.talkTranslate;
      const now = Date.now();
      if (tt.statusLoading || (!force && tt.statusCheckedAt && now - tt.statusCheckedAt < 5000)) {
        return tt.status;
      }
      tt.statusLoading = true;
      try {
        tt.status = await RYTM.api.request("GET", "/api/youtube/talk-translate/status");
        tt.statusCheckedAt = Date.now();
      } catch (err) {
        tt.status = {
          installed: false,
          running: false,
          endpoint: "http://127.0.0.1:17860",
          credit: "translated by PLaMo",
          error: err?.message || String(err)
        };
      } finally {
        tt.statusLoading = false;
        this.renderTalkTranslatePanel();
      }
      return tt.status;
    }

    async startTalkPlamo() {
      const tt = this.talkTranslate;
      if (tt.starting) return;
      tt.starting = true;
      this.renderTalkTranslatePanel();
      try {
        tt.status = await RYTM.api.request("POST", "/api/youtube/talk-translate/start", {});
        tt.statusCheckedAt = Date.now();
        await this.syncTalkTranslate(this.getCurrentPositionMs());
      } catch (err) {
        this.hooks.toast?.("error", err?.message || String(err));
      } finally {
        tt.starting = false;
        this.renderTalkTranslatePanel();
      }
    }

    async ensureTalkCaptionsLoaded() {
      const tt = this.talkTranslate;
      const vid = this.currentVideo?.id || null;
      if (!vid) return;
      if (tt.videoId === vid && (tt.paragraphs.length || tt.captionsLoading)) return;
      tt.videoId = vid;
      tt.paragraphs = [];
      tt.translations.clear();
      tt.inFlight.clear();
      tt.errors.clear();
      tt.expandedOrig.clear();
      tt.captionsError = null;
      tt.captionsLoading = true;
      this.renderTalkTranslatePanel();
      try {
        const vtt = await RYTM.api.request("GET", `/api/youtube/captions/${encodeURIComponent(vid)}`);
        if (this.currentVideo?.id !== vid) return;
        tt.paragraphs = groupVttIntoParagraphs(vtt);
        if (!tt.paragraphs.length) {
          tt.captionsError = RYTM.i18n?.getLocale?.() === "ja"
            ? "この動画には利用可能な字幕がありません。"
            : "No captions available for this video.";
        }
      } catch (err) {
        tt.captionsError = err?.message || String(err);
      } finally {
        tt.captionsLoading = false;
        this.renderTalkTranslatePanel();
      }
    }

    async syncTalkTranslate(posMs) {
      const tt = this.talkTranslate;
      if (!tt.open || !this.currentVideo?.id) return;
      if (tt.videoId !== this.currentVideo.id) {
        await this.ensureTalkCaptionsLoaded();
      }
      await this.refreshTalkStatus(false);
      if (!tt.status?.running || !tt.paragraphs.length) return;

      let activeIdx = tt.paragraphs.findIndex((p) => posMs <= p.endMs);
      if (activeIdx < 0) activeIdx = tt.paragraphs.length - 1;
      const start = Math.max(0, activeIdx - 1);
      const end = Math.min(tt.paragraphs.length - 1, activeIdx + 2);

      for (let i = start; i <= end; i++) {
        if (tt.inFlight.size >= 2) break;
        const key = `${i}:${tt.easyJa ? 1 : 0}`;
        if (tt.translations.has(key) || tt.inFlight.has(key) || tt.errors.has(key)) continue;
        tt.inFlight.add(key);
        const paragraph = tt.paragraphs[i];
        const easyFlag = tt.easyJa;
        RYTM.api
          .request("POST", "/api/youtube/talk-translate/translate", {
            text: paragraph.text,
            source_lang: "auto",
            target_lang: tt.targetLang || "Japanese",
            easy_japanese: easyFlag
          })
          .then((res) => {
            const bubbles = Array.isArray(res?.bubbles) && res.bubbles.length ? res.bubbles : [res?.translated || ""];
            tt.translations.set(key, bubbles.filter(Boolean));
          })
          .catch((err) => {
            tt.errors.set(key, err?.message || String(err));
          })
          .finally(() => {
            tt.inFlight.delete(key);
            if (this.talkTranslate.open) this.renderTalkTranslatePanel();
          });
      }
      this.renderTalkTranslatePanel();
    }

    renderTalkTranslatePanel() {
      const drawer = this.root?.querySelector("#ytTalkDrawer");
      if (!drawer) return;
      const tt = this.talkTranslate;
      drawer.classList.toggle("dark", tt.theme === "dark");
      drawer.classList.toggle("light", tt.theme !== "dark");
      drawer.classList.toggle("hidden", !tt.open);
      if (!tt.open) return;

      const isJa = RYTM.i18n?.getLocale?.() === "ja";
      const running = Boolean(tt.status?.running);
      const installed = Boolean(tt.status?.installed);
      const posMs = this.getCurrentPositionMs();
      const keySuffix = tt.easyJa ? 1 : 0;

      const copyLines = [];
      for (const p of tt.paragraphs) {
        const b = tt.translations.get(`${p.index}:${keySuffix}`);
        if (b && b.length) copyLines.push(`[${formatMmSs(p.startMs)}] ${b.join(" ")}`);
      }

      let bodyHtml = "";
      if (tt.captionsLoading) {
        bodyHtml = `<div class="yt-talk-notice">${escapeHtml(isJa ? "動画の字幕を読み込み中…" : "Loading video captions…")}</div>`;
      } else if (!running) {
        const msg = installed
          ? (isJa ? "ローカル PLaMo サーバーが停止中です。上の「PLaMo起動」を押してください。" : "Local PLaMo server is stopped. Click Start PLaMo above.")
          : (isJa ? "ローカル PLaMo エンジンが検出されませんでした。" : "Local PLaMo engine was not found on this device.");
        bodyHtml = `<div class="yt-talk-notice"><div>${escapeHtml(msg)}</div><div class="yt-talk-endpoint">${escapeHtml(tt.status?.endpoint || "http://127.0.0.1:17860")}</div></div>`;
      } else if (!tt.paragraphs.length) {
        bodyHtml = `<div class="yt-talk-notice">${escapeHtml(tt.captionsError || (isJa ? "この動画には利用可能な字幕がありません。" : "No captions available for this video."))}</div>`;
      } else {
        const rows = [];
        for (const p of tt.paragraphs) {
          const key = `${p.index}:${keySuffix}`;
          const bubbles = tt.translations.get(key);
          const err = tt.errors.get(key);
          const isActive = posMs >= p.startMs && posMs <= p.endMs;
          if (!bubbles && !err && !isActive) continue;
          const lines = bubbles && bubbles.length ? bubbles : [err || "…"];
          const showOrig = tt.expandedOrig.has(p.index);
          lines.forEach((line, bIdx) => {
            const origHtml = bIdx === 0 && showOrig
              ? `<div class="yt-talk-orig">${escapeHtml(p.text)}</div>`
              : "";
            const timeHtml = bIdx === 0
              ? `<button class="yt-talk-time" type="button" data-talk-seek="${p.startMs}">${escapeHtml(formatMmSs(p.startMs))}</button>`
              : "";
            rows.push(`
              <div class="yt-talk-row">
                <div class="yt-talk-bubble ${isActive ? "active" : ""}" data-talk-idx="${p.index}">
                  <div>${escapeHtml(line)}</div>
                  ${origHtml}
                </div>
                ${timeHtml}
              </div>
            `);
          });
        }
        bodyHtml = rows.join("") || `<div class="yt-talk-notice">${escapeHtml(isJa ? "翻訳準備中…" : "Preparing translation…")}</div>`;
      }

      drawer.innerHTML = `
        <div class="yt-talk-header">
          <div class="yt-talk-title-row">
            <span class="yt-talk-title-left">
              <span class="yt-talk-dot ${running ? "running" : ""}"></span>
              <span>Talk風Live翻訳</span>
            </span>
            <button class="yt-talk-close" id="ytTalkCloseBtn" type="button" aria-label="Close">×</button>
          </div>
          <div class="yt-talk-toolbar">
            ${installed && !running ? `<button class="btn btn-xs btn-accent" id="ytTalkStartBtn" type="button"${tt.starting ? " disabled" : ""}>${escapeHtml(tt.starting ? (isJa ? "起動中…" : "Starting…") : (isJa ? "PLaMo起動" : "Start PLaMo"))}</button>` : ""}
            <button class="btn btn-xs ${tt.easyJa ? "btn-accent" : ""}" id="ytTalkEasyBtn" type="button">${escapeHtml(isJa ? "やさしい" : "Easy JP")}</button>
            <button class="btn btn-xs" id="ytTalkThemeBtn" type="button">${escapeHtml(tt.theme === "dark" ? (isJa ? "ライト" : "Light") : (isJa ? "ダーク" : "Dark"))}</button>
            <button class="btn btn-xs" id="ytTalkCopyBtn" type="button"${copyLines.length ? "" : " disabled"}>${escapeHtml(isJa ? "コピー" : "Copy")}</button>
            <button class="btn btn-xs btn-ghost" id="ytTalkClearBtn" type="button">${escapeHtml(isJa ? "消去" : "Clear")}</button>
          </div>
        </div>
        <div class="yt-talk-feed" id="ytTalkFeed">${bodyHtml}</div>
        <div class="yt-talk-footer">translated by PLaMo · Built with PLaMo</div>
      `;

      drawer.querySelector("#ytTalkCloseBtn")?.addEventListener("click", () => this.toggleTalkTranslate(false));
      drawer.querySelector("#ytTalkStartBtn")?.addEventListener("click", () => this.startTalkPlamo());
      drawer.querySelector("#ytTalkEasyBtn")?.addEventListener("click", () => {
        tt.easyJa = !tt.easyJa;
        this.syncTalkTranslate(this.getCurrentPositionMs());
        this.renderTalkTranslatePanel();
      });
      drawer.querySelector("#ytTalkThemeBtn")?.addEventListener("click", () => {
        tt.theme = tt.theme === "dark" ? "light" : "dark";
        this.renderTalkTranslatePanel();
      });
      drawer.querySelector("#ytTalkCopyBtn")?.addEventListener("click", () => {
        const text = `${copyLines.join("\n")}\n\ntranslated by PLaMo\nBuilt with PLaMo`;
        navigator.clipboard?.writeText(text).catch(() => {});
        this.hooks.toast?.("success", isJa ? "翻訳トークをコピーしました" : "Copied talk transcript");
      });
      drawer.querySelector("#ytTalkClearBtn")?.addEventListener("click", () => {
        tt.translations.clear();
        tt.errors.clear();
        tt.expandedOrig.clear();
        this.renderTalkTranslatePanel();
      });
      drawer.querySelectorAll("[data-talk-idx]").forEach((el) => {
        el.addEventListener("click", () => {
          const idx = Number(el.dataset.talkIdx);
          if (tt.expandedOrig.has(idx)) tt.expandedOrig.delete(idx);
          else tt.expandedOrig.add(idx);
          this.renderTalkTranslatePanel();
        });
      });
      drawer.querySelectorAll("[data-talk-seek]").forEach((btn) => {
        btn.addEventListener("click", (ev) => {
          ev.stopPropagation();
          this.seekToMs(Number(btn.dataset.talkSeek) || 0);
        });
      });
    }
  }

  function progressPercent(prog) {
    if (!prog || !prog.duration_ms || !prog.position_ms || prog.position_ms <= 1000) return 0;
    return Math.max(0, Math.min(100, Math.round((prog.position_ms / prog.duration_ms) * 100)));
  }

  function videoCardHtml(v, progress = null) {
    const progPct = progressPercent(progress);
    const isLive = Boolean(v.is_live || v.live);
    const durMs = Number(v.duration_ms);
    const badgeHtml = isLive
      ? `<span class="thumb-badge live">LIVE</span>`
      : (durMs >= 1000 ? `<span class="thumb-badge">${fmtTime(durMs)}</span>` : "");
    return `
      <div class="media-card" data-vid-id="${escapeAttr(v.id)}">
        <div class="media-thumb-wrap wide">
          <img class="media-thumb" src="${escapeAttr(v.thumbnail_url)}" alt="">
          ${badgeHtml}
          ${progPct > 0 ? `<div class="video-progress-bar"><span style="width:${progPct}%"></span></div>` : ""}
        </div>
        <button class="media-card-trigger media-title truncate" type="button" aria-label="${escapeAttr(v.channel ? `${v.title} - ${v.channel}` : v.title)}">${escapeHtml(v.title)}</button>
        <div class="media-sub truncate">${escapeHtml(v.channel)}${v.view_count_text ? ` · ${escapeHtml(v.view_count_text)}` : ""}</div>
      </div>
    `;
  }

  function fmtTime(ms) {
    const total = Math.max(0, Math.floor((ms || 0) / 1000));
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = total % 60;
    const ss = String(s).padStart(2, "0");
    return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
  }

  function escapeHtml(s) {
    return String(s ?? "").replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");
  }

  function escapeAttr(s) {
    return escapeHtml(s).replaceAll("'", "&#39;");
  }

  RYTM.youtubeAxis = new YouTubeCinemaAxis();
})();
