(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const SPEED_CHIPS = [1, 1.25, 1.5, 2, 3];
  const SPEED_MIN = 0.25;
  const SPEED_STEP_MAX = 2;
  const CAPTION_SIZES = [50, 75, 100, 150, 200, 300, 400];
  const SLEEP_MINUTES = [10, 15, 20, 30, 45, 60];
  const VIDEO_ID = /^[A-Za-z0-9_-]{11}$/;
  // Timings measured on the live youtube.com player (see the wave-2 parity spec).
  const HOLD_MS = 500;
  const HOLD_SLOP_PX = 10;
  const HOLD_RATE = 2;
  const CLICK_TOGGLE_MS = 200;
  const TAP_WINDOW_MS = 350;
  const TAP_SEEK_SECONDS = 10;
  const CONTROLS_IDLE_MS = 3000;
  const BEZEL_MS = 1000;
  const SEEK_FADE_MS = 180;
  const SEEK_LINGER_MS = 1000;
  const AUTONAV_MS = 8000;
  const AUTONAV_FULLSCREEN_MS = 3000;
  const SEND_RETRY_MS = [250, 500, 1000];
  const SEND_TIMEOUT_MS = 3000;
  // How long the backend's reports may take to show a play or pause request the backend already answered.
  const REPORT_WAIT_MS = 1000;
  const PREFS_KEY = "rytm_youtube_player";
  const IS_MAC = /Mac|iPhone|iPad/.test(String(globalThis.navigator?.platform || ""));
  const QUALITY_OPTIONS = ["auto", "2160p", "1440p", "1080p", "720p", "480p", "360p"];
  const MAX_STREAM_RETRIES = 3;
  const STREAM_STALL_MS = 9000;
  const CANVAS_CLICK_EXCLUSIONS = "#ytPlayerControls, #ytSettingsMenu, #ytContextMenu, #ytChaptersPopover, #ytAutonavOverlay, #ytMoreVideos, #ytTopBar, #ytStatsOverlay, #ytErrorOverlay, button, select, input, a";
  const MORE_VIDEOS_MAX = 12;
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

  function svgNextIcon() {
    return '<svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M5 4l10 8-10 8V4zm12 0h2v16h-2V4z"/></svg>';
  }

  function svgPreviousIcon() {
    return '<svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M19 4 9 12l10 8V4zM5 4h2v16H5z"/></svg>';
  }

  function svgReplayIcon() {
    return '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 12a8 8 0 1 0 2.6-5.9"/><path d="M4 4v4.5h4.5"/></svg>';
  }

  function svgCaptionsIcon(on) {
    const slash = on ? "" : '<line x1="3" y1="3" x2="21" y2="21"/>';
    return `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="2"/><path d="M10 10.2a2.2 2.2 0 1 0 0 3.6M16.5 10.2a2.2 2.2 0 1 0 0 3.6" stroke-linecap="round"/>${slash}</svg>`;
  }

  function svgMiniplayerIcon() {
    return '<svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" aria-hidden="true"><rect x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="11" width="7" height="5" rx="1" fill="currentColor" stroke="none"/></svg>';
  }

  function svgFastForwardIcon() {
    return '<svg width="24" height="24" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M4 6.5v11l7.5-5.5zm8 0v11l7.5-5.5z"/></svg>';
  }

  function svgCloseIcon() {
    return '<svg width="12" height="12" viewBox="0 0 24 24" stroke="currentColor" stroke-width="2.2" aria-hidden="true"><line x1="6" y1="6" x2="18" y2="18"/><line x1="18" y1="6" x2="6" y2="18"/></svg>';
  }

  function svgHeartIcon() {
    return '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78l1.06 1.06L12 21.23l7.78-7.78 1.06-1.06a5.5 5.5 0 0 0 0-7.78Z"/></svg>';
  }

  function clampNumber(value, min, max) {
    return Math.max(min, Math.min(max, value));
  }

  function roundRate(rate) {
    return Math.round(rate * 100) / 100;
  }

  // "1.25", "2": what the bezel and readouts show before the "x".
  function rateText(rate) {
    return String(Number(roundRate(rate).toFixed(2)));
  }

  function loadPlayerPrefs() {
    let raw = {};
    try {
      raw = JSON.parse(localStorage.getItem(PREFS_KEY) || "{}") || {};
    } catch (_) {}
    return {
      autoplay: raw.autoplay !== false,
      ambient: raw.ambient !== false,
      captionSize: CAPTION_SIZES.includes(raw.captionSize) ? raw.captionSize : 100
    };
  }

  function savePlayerPrefs(prefs) {
    try {
      localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
    } catch (_) {}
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
    if (VIDEO_ID.test(text)) return { id: text, startMs: null };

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
    if (!id || !VIDEO_ID.test(id)) return null;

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
    const bitrate = Math.max(100000, Number(fmt.bitrate) || 2500000);
    const cacheKey = `${contentType}|${width}x${height}@${fps}|${bitrate}`;
    const cached = MEDIA_CAPABILITY_CACHE.get(cacheKey);
    if (cached) return cached;

    const result = await probeMediaCapabilityUncached(fam, contentType, width, height, fps, bitrate);
    MEDIA_CAPABILITY_CACHE.set(cacheKey, result);
    while (MEDIA_CAPABILITY_CACHE.size > MEDIA_CAPABILITY_CACHE_MAX) {
      const oldest = MEDIA_CAPABILITY_CACHE.keys().next().value;
      MEDIA_CAPABILITY_CACHE.delete(oldest);
    }
    return result;
  }

  async function probeMediaCapabilityUncached(fam, contentType, width, height, fps, bitrate) {
    if (navigator.mediaCapabilities && typeof navigator.mediaCapabilities.decodingInfo === "function") {
      try {
        const res = await navigator.mediaCapabilities.decodingInfo({
          type: "file",
          video: {
            contentType,
            width,
            height,
            bitrate,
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

  // One per input source (the pointer on the video, the Space key):
  // idle -> pressed -> released early (a click) or holding (2x) -> idle. A press that reaches 500 ms while
  // the other source already holds 2x is consumed: its release neither clicks nor ends that hold.
  class PressGesture {
    constructor({ startHold, endHold }) {
      this.startHold = startHold;
      this.endHold = endHold;
      this.state = { phase: "idle" };
      this.lastRelease = null;
      this.generation = 0;
    }

    get holding() {
      return this.state.phase === "holding";
    }

    get active() {
      return this.state.phase !== "idle";
    }

    owns(pointerId) {
      return this.active && this.state.origin?.pointerId === pointerId;
    }

    press(origin = null) {
      this.cancel();
      const generation = ++this.generation;
      const timer = setTimeout(() => this.engage(generation), HOLD_MS);
      this.state = { phase: "pressed", origin, timer, generation };
    }

    // A press that travels 10 px stops being a hold candidate but still clicks.
    move(x, y) {
      const { state } = this;
      if (state.phase !== "pressed" || state.timer === null || !state.origin) return;
      if (Math.hypot(x - state.origin.x, y - state.origin.y) < HOLD_SLOP_PX) return;
      clearTimeout(state.timer);
      this.state = { ...state, timer: null };
    }

    engage(generation) {
      const { state } = this;
      if (state.phase !== "pressed" || state.generation !== generation) return;
      const hold = this.startHold();
      if (hold === "busy") this.state = { phase: "consumed", origin: state.origin, generation };
      else if (hold) this.state = { phase: "holding", origin: state.origin, generation };
      else this.state = { ...state, timer: null };
    }

    release() {
      const { state } = this;
      this.state = { phase: "idle" };
      if (state.phase === "pressed") clearTimeout(state.timer);
      if (state.phase === "holding") this.endHold();
      const result = { pressed: "click", holding: "held", consumed: "consumed" }[state.phase] || null;
      this.lastRelease = result && { result, pointerType: state.origin?.pointerType || null };
      return result;
    }

    // Returns true when a hold was undone.
    cancel() {
      const { state } = this;
      this.state = { phase: "idle" };
      this.lastRelease = null;
      if (state.phase === "pressed") clearTimeout(state.timer);
      if (state.phase === "holding") this.endHold();
      return state.phase === "holding";
    }

    takeRelease() {
      const release = this.lastRelease;
      this.lastRelease = null;
      return release;
    }
  }

  // Settles like `promise`, or rejects after `ms`. A later answer is dropped.
  function withinMs(promise, ms) {
    let timer = null;
    const late = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("timed out")), ms); });
    return Promise.race([promise, late]).finally(() => clearTimeout(timer));
  }

  // Sends only the newest value: while one request is in flight, later values replace each other. A request
  // that fails or has not answered within 3 s is retried after 250 ms, 500 ms and 1 s unless a newer value
  // replaced it or shouldRetry() refuses; shouldSend() drops a value that no longer applies. Each attempt ends in
  // onAnswer() or onFail(). `inFlight` stays true until nothing is left to send; onIdle(failed) runs then, with
  // failed true when the last value never got through.
  class LatestSender {
    constructor(send, { shouldSend = () => true, shouldRetry = () => true, onAnswer = () => {}, onFail = () => {}, onIdle = () => {} } = {}) {
      this.send = send;
      this.shouldSend = shouldSend;
      this.shouldRetry = shouldRetry;
      this.onAnswer = onAnswer;
      this.onFail = onFail;
      this.onIdle = onIdle;
      this.queued = null;
      this.inFlight = false;
    }

    push(value) {
      this.queued = value;
      this.flush();
    }

    async flush() {
      if (this.inFlight) return;
      this.inFlight = true;
      let failures = 0;
      let failed = false;
      while (this.queued !== null) {
        const value = this.queued;
        this.queued = null;
        if (!this.shouldSend(value)) continue;
        try {
          const answer = await withinMs(this.send(value), SEND_TIMEOUT_MS);
          failures = 0;
          failed = false;
          this.onAnswer(value, answer);
        } catch (_) {
          failed = true;
          this.onFail(value);
          if (this.queued !== null || failures >= SEND_RETRY_MS.length || !this.shouldRetry(value)) {
            failures = 0;
            continue;
          }
          await new Promise((resolve) => setTimeout(resolve, SEND_RETRY_MS[failures++]));
          if (this.queued === null && this.shouldRetry(value)) this.queued = value;
        }
      }
      this.inFlight = false;
      this.onIdle(failed);
    }
  }

  // Three independent slots, so a seek overlay, a bezel and the 2x pill can show together.
  // Every timer is one-shot and checks the generation it was armed with.
  class PlayerFeedback {
    constructor(getRoot) {
      this.getRoot = getRoot;
      this.generation = 0;
      this.bezel = null;
      this.seek = null;
    }

    el(id) {
      return this.getRoot()?.querySelector(`#${id}`) || null;
    }

    restartAnimation(el, className) {
      if (!el) return;
      el.classList.remove(className);
      void el.offsetWidth;
      el.classList.add(className);
    }

    // icon: SVG markup for the 78 px circle; text: the label near the top; label: what a screen reader hears.
    showBezel({ icon = "", text = "", label = text } = {}) {
      const circle = this.el("ytBezelCircle");
      const top = this.el("ytBezelText");
      const status = this.el("ytBezelLabel");
      if (!circle || !top) return;
      if (this.bezel) clearTimeout(this.bezel.timer);
      circle.innerHTML = icon;
      circle.classList.toggle("hidden", !icon);
      top.textContent = text;
      top.classList.toggle("hidden", !text);
      if (status) status.textContent = label;
      if (icon) this.restartAnimation(circle, "is-pulsing");
      if (text) this.restartAnimation(top, "is-pulsing");
      const generation = ++this.generation;
      this.bezel = { generation, timer: setTimeout(() => this.bezel?.generation === generation && this.hideBezel(), BEZEL_MS) };
    }

    hideBezel() {
      if (this.bezel) clearTimeout(this.bezel.timer);
      this.bezel = null;
      this.el("ytBezelCircle")?.classList.add("hidden");
      this.el("ytBezelText")?.classList.add("hidden");
    }

    // side: -1 backward, 1 forward. Presses in the same direction while it shows add up.
    showSeek(side, seconds) {
      const seek = this.seek;
      const total = seek && seek.title === null && seek.side === side ? seek.seconds + seconds : seconds;
      this.renderSeek({ side, seconds: total, title: null }, Boolean(seek && total !== seconds));
    }

    showChapter(side, title) {
      this.renderSeek({ side, seconds: 0, title }, false);
    }

    renderSeek(next, accumulated) {
      const overlay = this.el("ytSeekOverlay");
      const text = this.el("ytSeekText");
      if (!overlay || !text) return;
      if (this.seek) clearTimeout(this.seek.timer);
      overlay.dataset.side = next.side < 0 ? "back" : "forward";
      overlay.classList.toggle("is-chapter", next.title !== null);
      text.textContent = next.title ?? `${next.side < 0 ? "\u2212" : "+"} ${next.seconds}`;
      const wasVisible = Boolean(this.seek) && !overlay.classList.contains("hidden");
      overlay.classList.remove("hidden", "is-leaving");
      if (!wasVisible) this.restartAnimation(overlay, "is-entering");
      if (accumulated) this.restartAnimation(text, "is-bumped");
      const generation = ++this.generation;
      const leave = () => {
        if (this.seek?.generation !== generation) return;
        overlay.classList.add("is-leaving");
        this.seek.timer = setTimeout(() => this.seek?.generation === generation && this.hideSeek(), SEEK_FADE_MS);
      };
      this.seek = { ...next, generation, timer: setTimeout(leave, SEEK_FADE_MS + SEEK_LINGER_MS) };
    }

    hideSeek() {
      if (this.seek) clearTimeout(this.seek.timer);
      this.seek = null;
      this.el("ytSeekOverlay")?.classList.add("hidden");
    }

    setSpeedmaster(on) {
      this.el("ytSpeedmasterPill")?.classList.toggle("hidden", !on);
    }

    reset() {
      this.hideBezel();
      this.hideSeek();
      this.setSpeedmaster(false);
    }
  }

  // Keys typed here belong to the field, never to the player.
  function isTextEntry(el) {
    return Boolean(el && (["INPUT", "TEXTAREA", "SELECT"].includes(el.tagName) || el.isContentEditable));
  }

  // Characters typed with Shift on US and JIS keyboards match without the Shift.
  const SHIFTED_SYMBOLS = new Set(["?", "<", ">", "+", "="]);

  function keyChord(e) {
    const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
    const shift = e.shiftKey && !SHIFTED_SYMBOLS.has(e.key);
    return [e.ctrlKey && "Ctrl", e.metaKey && "Meta", e.altKey && "Alt", shift && "Shift", key].filter(Boolean).join("+");
  }

  // YouTube's player keys (digits seek to tenths and are handled beside this table). An action that
  // returns false declines the key, so app.js and the browser keep it.
  const PLAYER_KEYS = new Map(Object.entries({
    " ": (player, e) => player.pressSpace(e),
    k: (player) => player.togglePlaybackWithBezel(),
    m: (player) => {
      player.toggleMute();
      player.showVolumeBezel();
    },
    j: (player) => player.keySeek(-10),
    l: (player) => player.keySeek(10),
    ArrowLeft: (player) => player.keySeek(-5),
    ArrowRight: (player) => player.keySeek(5),
    ArrowUp: (player) => player.stepVolume(1),
    ArrowDown: (player) => player.stepVolume(-1),
    Home: (player) => player.seekToMs(0),
    End: (player) => player.seekToEnd(),
    ",": (player) => player.stepFrame(-1),
    ".": (player) => player.stepFrame(1),
    "<": (player) => player.stepPlaybackRate(-1),
    ">": (player) => player.stepPlaybackRate(1),
    "Shift+,": (player) => player.stepPlaybackRate(-1),
    "Shift+.": (player) => player.stepPlaybackRate(1),
    f: (player) => player.toggleFullscreen(),
    t: (player) => player.toggleTheater(),
    i: (player) => player.toggleMiniplayer(),
    c: (player) => player.keyToggleCaptions(),
    "+": (player) => player.stepCaptionSize(1),
    "=": (player) => player.stepCaptionSize(1),
    "-": (player) => player.stepCaptionSize(-1),
    "Shift+n": (player, e) => player.keyNextVideo(e),
    "Shift+p": (player, e) => player.keyPreviousVideo(e),
    "Shift+l": (player) => player.keyToggleLoop(),
    "?": (player) => player.keyShortcuts(),
    "Ctrl+ArrowLeft": (player, e) => player.keyChapter(e, -1),
    "Ctrl+ArrowRight": (player, e) => player.keyChapter(e, 1),
    "Alt+ArrowLeft": (player, e) => player.keyChapter(e, -1),
    "Alt+ArrowRight": (player, e) => player.keyChapter(e, 1),
    "Ctrl+Shift+l": (player, e) => player.keyTalk(e),
    "Meta+Shift+l": (player, e) => player.keyTalk(e)
  }));

  class YouTubeCinemaAxis {
    constructor() {
      this.root = null;
      this.hooks = {};
      this.eventsBound = false;
      this.prefs = loadPlayerPrefs();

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
      this.watchHistoryStack = [];
      // null while the video has not ended; otherwise the end screen and its Up next countdown, if any.
      this.endScreen = null;
      // The fullscreen drawer of more videos the wheel pulls up (the ended video shows them by itself).
      this.moreVideosOpen = false;
      this.moreVideosHtml = "";
      this.sleep = { status: null, armedEndOfVideo: false, firedSeq: null };

      this.sponsorSegments = [];
      this.skippedUuids = new Set();
      this.sponsorCategories = new Set(["sponsor", "selfpromo", "interaction", "intro", "outro"]);
      this.abLoop = null;
      this.pendingA = null;
      this.abLoopInFlight = 0;
      this.playbackRate = 1.0;
      // The 2x hold in progress, if any: { savedRate, wasPaused }.
      this.hold = null;
      // Every command this player sends (play, pause, speed, volume) carries the owner it was made under. Music
      // taking playback over starts a new owner, so nothing still queued or retrying reaches the Music track.
      this.backendOwner = 0;
      const owned = ({ owner, seq = this.loadSeq }) => owner === this.backendOwner && seq === this.loadSeq;
      // A failed rate change is retried for the video it was asked for, so a lost 2x restore cannot let the
      // next snapshot bring 2x back.
      this.rateSender = new LatestSender(({ rate }) => RYTM.api.setVolume({ playback_rate: rate }), {
        shouldSend: ({ owner }) => owner === this.backendOwner,
        shouldRetry: owned
      });
      this.volumeSender = new LatestSender(({ volume, muted }) => RYTM.api.setVolume({ volume, muted }), {
        shouldSend: ({ owner }) => owner === this.backendOwner,
        shouldRetry: ({ owner }) => owner === this.backendOwner
      });
      // Native audio plays in the backend. Play and pause requests go out one at a time, and `playIntent`
      // ({ playing, restart, unseen, timer, since }) is the state the player shows and the element follows until
      // the backend has answered every request and its own reports have caught up. `unseen` holds the requests
      // sent whose effect no report has shown yet: the backend reports each request in a sync frame and a state,
      // in order, so until then a report that still shows what a request changes was sent before it (see
      // reportPredatesRequests). `restart` marks a play request that reopens the video from its end.
      this.playIntent = null;
      this.playSender = new LatestSender((request) => {
        this.playIntent?.unseen.push(request);
        return request.playing ? RYTM.api.resume() : RYTM.api.pause();
      }, {
        shouldSend: owned,
        shouldRetry: owned,
        onAnswer: (request, snap) => this.onPlayAnswer(request, snap),
        onFail: (request) => this.forgetPlayRequest(request),
        onIdle: (failed) => (failed ? this.reconcilePlayIntent() : this.awaitPlayReports())
      });

      this.volumeState = { volume: 0.85, muted: false };
      this.latestSnapshot = null;
      this.acceptedStateSeq = 0;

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
      this.deactivated = false;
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
      this.reducedMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)");
      this.glowRaf = null;
      this.lastGlowAt = 0;
      this.lastGlowFrame = -1;
      this.settingsOpen = false;
      this.settingsPage = "home";
      this.settingsHtml = "";
      this.contextMenuOpen = false;
      this.chaptersOpen = false;
      this.statsOpen = false;
      this.statsTimer = null;
      this.idleTimer = null;
      this.pointerInControls = false;
      this.controlsPointerDown = false;
      this.hasPlayed = false;
      this.timeRemaining = false;
      this.volumeWheelRemainder = 0;
      this.resetHudCache();

      this.feedback = new PlayerFeedback(() => this.root);
      const hold = { startHold: () => this.startHold(), endHold: (state) => this.endHold(state) };
      this.pointerPress = new PressGesture(hold);
      this.spacePress = new PressGesture(hold);
      this.gestureGeneration = 0;
      // A click on the video toggles 200 ms later unless a second click cancels it.
      this.clickToggle = null;
      // Consecutive clicks that started and ended on the video surface; a dblclick needs two.
      this.surfaceClicks = 0;
      // idle | single (toggle waits out the double-tap window) | seeking (side double taps add up)
      this.touchTaps = { phase: "idle" };
    }

    // The axis is live exactly while app.js shows its root (setAxisUI toggles .hidden).
    get axisActive() {
      return Boolean(this.root && !this.root.classList.contains("hidden"));
    }

    resetHudCache() {
      this._hudCache = {
        scrubberEl: null,
        bufEl: null,
        captionEl: null,
        progressPct: null,
        ariaNow: null,
        ariaText: null,
        timeText: null,
        stampText: null,
        bufWidth: null,
        chapterTitle: null,
        chapterAria: null,
        chapterHidden: null,
        railIdx: null,
        railCount: -1,
        popoverIdx: null,
        captionText: null,
        captionHidden: null
      };
    }

    mount(root, hooks = {}) {
      this.root = root;
      this.hooks = hooks || {};
      this.resetHudCache();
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
        const active = this.isPlayerFullscreen();
        RYTM.api?.ipc?.("fullscreen", { enabled: Boolean(fullscreenElement()) });
        const frame = this.root?.querySelector("#ytPlayerFrame");
        if (frame) frame.classList.toggle("is-fullscreen", active);
        this.closeMenus();
        if (!active) this.setMoreVideosOpen(false);
        this.wakePlayerControls();
        this.syncFullscreenUi(active);
      };
      document.addEventListener("fullscreenchange", onFullscreenChange);
      document.addEventListener("webkitfullscreenchange", onFullscreenChange);

      // The press is followed wherever the pointer goes, so dragging out of the player still cancels the hold.
      window.addEventListener("pointermove", (e) => {
        if (this.pointerPress.owns(e.pointerId)) this.pointerPress.move(e.clientX, e.clientY);
      }, true);
      window.addEventListener("pointerup", (e) => {
        if (this.pointerPress.owns(e.pointerId)) this.releasePointerPress(e);
        this.controlsPointerDown = false;
      }, true);
      window.addEventListener("pointercancel", (e) => {
        if (this.pointerPress.owns(e.pointerId)) {
          this.pointerPress.cancel();
          this.clearTouchTaps();
          this.surfaceClicks = 0;
          this.syncControlsAutoHide();
        }
        this.controlsPointerDown = false;
      }, true);
      window.addEventListener("blur", () => this.endHolds());
      document.addEventListener("visibilitychange", () => {
        this.endHolds();
        this.syncAmbientMode();
      });
      this.reducedMotion?.addEventListener?.("change", () => this.syncAmbientMode());
      RYTM.themes?.onChange?.(() => this.syncAmbientMode());

      // Presses inside the player dismiss its menus in the frame's own pointerdown handler.
      document.addEventListener("pointerdown", (e) => {
        if (this.root?.querySelector("#ytPlayerFrame")?.contains(e.target)) return;
        this.dismissMenusFor(e.target);
        this.surfaceClicks = 0;
      }, true);

      // Space pressed before a text field takes focus belongs to the text: the armed press neither holds nor toggles.
      document.addEventListener("focusin", (e) => {
        if (isTextEntry(e.target) && this.spacePress.state.phase === "pressed") this.spacePress.cancel();
      });

      document.addEventListener("keydown", (e) => {
        if (e.key !== "Escape" || e.isComposing || e.keyCode === 229 || e.ctrlKey || e.metaKey || e.altKey) return;
        if (document.querySelector("#setupModal.open, #settingsModal.open, #shortcutsModal.open, dialog[open]") || RYTM.commandPalette?.isOpen?.()) return;
        if (!this.escapeTopLayer()) return;
        e.preventDefault();
        e.stopPropagation();
      }, true);

      // Space toggles on keyup; its keydown (routed through app.js to handleMediaKey) only arms the 2x hold.
      // In a text field or an IME composition the keyup only ends a 2x hold that is already playing.
      document.addEventListener("keyup", (e) => {
        if (e.key !== " ") return;
        if (e.isComposing || e.keyCode === 229 || isTextEntry(document.activeElement)) {
          if (this.spacePress.holding) this.spacePress.release();
          else this.spacePress.cancel();
          return;
        }
        const result = this.spacePress.release();
        if (!result) return;
        e.preventDefault();
        if (result === "click") this.togglePlaybackWithBezel();
      });
    }

    // One Escape closes one layer: an open menu (and a 2x hold under it), the hold, the countdown, stats,
    // then fullscreen. Menus go first whatever has focus, so the next click cannot land on a stale menu item.
    escapeTopLayer() {
      if (this.settingsOpen || this.contextMenuOpen || this.chaptersOpen) {
        this.endHolds();
        this.closeMenus({ restoreFocus: true });
        return true;
      }
      if (this.endHolds()) return true;
      if (this.endScreen?.countdown) this.cancelCountdown({ restoreFocus: true });
      else if (this.statsOpen) this.toggleStatsForNerds(false);
      else if (this.moreVideosMode() === "drawer") this.setMoreVideosOpen(false);
      else if (this.isPlayerFullscreen()) this.toggleFullscreen();
      else return false;
      return true;
    }

    dismissMenusFor(target) {
      const settings = this.settingsOpen && !target?.closest?.("#ytSettingsMenu, #ytSettingsBtn, #ytRatePill, #ytAbPill");
      const context = this.contextMenuOpen && !target?.closest?.("#ytContextMenu");
      const chapters = this.chaptersOpen && !target?.closest?.("#ytChaptersPopover, #ytCurrentChapter");
      if (settings) this.closeSettingsMenu();
      if (context) this.closeContextMenu();
      if (chapters) this.closeChaptersPopover();
      return settings || context || chapters;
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
      // The server's copy wins: localStorage is per origin, and the desktop app gets a new port each launch.
      if (cfg.cinema && typeof cfg.cinema === "object") {
        const size = Number(cfg.cinema.caption_size_percent);
        this.prefs = {
          autoplay: cfg.cinema.autoplay !== false,
          ambient: cfg.cinema.ambient_mode !== false,
          captionSize: CAPTION_SIZES.includes(size) ? size : 100
        };
        savePlayerPrefs(this.prefs);
        this.syncAutoplayUi();
        this.syncCaptionSize();
        this.syncAmbientMode();
        this.renderSettingsMenuIfOpen();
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

    // The player keeps its DOM while another tab shows, so its lists and pick follow the filter from any tab.
    onHideShortsUpdated() {
      if (this.currentVideo) {
        this.renderDrawerBody();
        this.syncNextPick();
      }
      if (this.activeTab === "search" && this.lastSearchQuery) this.runSearch(this.lastSearchQuery);
      else if (this.activeTab === "home") this.loadHomeFeed(true);
      else if (this.activeTab !== "cinema") this.renderActiveTab();
    }

    setTab(tab) {
      this.activeTab = tab || "home";
      if (this.activeTab === "cinema" && this.cornerMiniActive) this.hooks.setMiniplayer?.(false);
      if (this.activeTab !== "cinema") {
        this.resetGestures();
        this.cancelCountdown();
        this.closeMenus();
      }
      this.syncAmbientMode();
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
      if (this.deactivated) this.lastMirroredMuxedState = null;
      this.deactivated = false;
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
          this.syncAmbientMode();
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
          } else if (!opts.deferPlayback && !RYTM.api.previewMode && videoEl && videoEl.paused && this.isBackendOrLocalPlaying()) {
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

      this.syncAmbientMode();
    }

    deactivate() {
      this.resetGestures();
      this.cancelCountdown();
      this.disconnectHomeObserver();
      this.closeMenus();
      this.toggleStatsForNerds(false);
      ++this.qualitySeq;
      this.cancelQualityStage?.();
      clearTimeout(this.idleTimer);
      this.saveCurrentProgress(true);
      const videoEl = this.getVideoEl();
      if (videoEl && !videoEl.paused && !this.cornerMiniActive) {
        videoEl.pause();
      }
      this.previewPlaying = false;
      clearInterval(this.previewTick);
      if (!this.cornerMiniActive) {
        this.deactivated = true;
        this.releaseBackend();
        if (this.recovery.retryTimer !== null && videoEl) this.releaseMediaSource(videoEl);
        this.clearStreamRecovery();
        this.stopSyncLoop();
        this.stopAudioTap();
        this.stopCompanionAudio({ clearSrc: false });
      }
      this.syncAmbientMode();
    }

    getVideoEl() {
      if (this.videoElRef && this.videoElRef.isConnected) return this.videoElRef;
      return this.root?.querySelector("#ytVideoEl") || document.getElementById("ytVideoEl") || null;
    }

    attachCornerMini(containerEl) {
      const slot = containerEl?.querySelector?.("#cornerMiniVideoSlot") || containerEl;
      const videoEl = this.getVideoEl();
      if (!slot || !videoEl || !this.currentVideo) return false;
      this.deactivated = false;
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
      // The corner player closing over Music leaves playback to Music.
      if (!this.axisActive) this.releaseBackend();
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
      if (this.isSyncedNative()) return this.playIntent ? this.playIntent.playing : this.backendRunning();
      const videoEl = this.getVideoEl();
      return Boolean(videoEl && !videoEl.paused);
    }

    // What the backend last reported for this video's native audio.
    backendRunning() {
      if (this.sync.anchor && this.sync.anchor.media_id === this.currentVideo?.id) {
        return this.sync.anchor.running;
      }
      return this.latestSnapshot?.current_video?.id === this.currentVideo?.id && isPlayingState(this.latestSnapshot);
    }

    // The muted element runs with the backend's audio, and never while a pending request asks for a pause.
    nativeElementShouldRun() {
      return this.backendRunning() && this.playIntent?.playing !== false;
    }

    syncNativeElement() {
      if (!this.isSyncedNative() || !this.currentVideo || this.stream.audioOnly || this.recovery.retryTimer !== null) return;
      const run = this.nativeElementShouldRun();
      // Latched, so media load events start the element as soon as data is available.
      this.stream.pendingAutoplay = run;
      const videoEl = this.getVideoEl();
      if (this.deactivated || !this.isCurrentMedia(videoEl)) return;
      if (run && videoEl.paused) {
        if (videoEl.readyState >= 1) videoEl.play().catch(() => {});
      } else if (!run && !videoEl.paused) {
        videoEl.pause();
      }
    }

    // `restart` reopens a video the backend stopped at its end (Replay, Loop).
    requestPlaying(playing, { restart = false } = {}) {
      const previous = this.playIntent;
      clearTimeout(previous?.timer);
      restart = playing && restart;
      // `since` is the report a restart answers: a newer one that still shows the end means it did not take.
      this.playIntent = { playing, restart, unseen: previous?.unseen || [], timer: null, since: restart ? this.latestSnapshot : null };
      this.playSender.push({ playing, restart, seq: this.loadSeq, owner: this.backendOwner });
      this.syncNativeElement();
      this.syncPlayPauseUi();
    }

    // A report sent before the oldest unseen request took effect still shows what that request changes: the
    // playback a pause stops, the pause a resume ends, the end a restart leaves. The first report that shows the
    // change marks the request seen; reports before it are dropped. An end after an ordinary resume is news.
    reportPredatesRequests(running, atEnd) {
      const unseen = this.playIntent?.unseen;
      while (unseen?.length) {
        const { playing, restart } = unseen[0];
        const before = restart ? atEnd : (playing ? !running && !atEnd : running);
        if (before) return true;
        unseen.shift();
      }
      return false;
    }

    // An answer is the newest state the player has, unless the reports already showed the request.
    onPlayAnswer(request, snap) {
      if (snap && this.playIntent?.unseen.includes(request)) this.onBackendState(snap, { answer: true });
    }

    forgetPlayRequest(request) {
      const unseen = this.playIntent?.unseen;
      if (unseen?.includes(request)) unseen.splice(unseen.indexOf(request), 1);
    }

    // Every request is answered: the intent settles once the reports show them all, or REPORT_WAIT_MS later.
    awaitPlayReports() {
      const intent = this.playIntent;
      if (!intent) return;
      if (!intent.unseen.length) {
        this.settlePlayIntent();
        return;
      }
      clearTimeout(intent.timer);
      intent.timer = setTimeout(() => this.playIntent === intent && this.settlePlayIntent(), REPORT_WAIT_MS);
    }

    settleIfCaughtUp() {
      const intent = this.playIntent;
      if (intent && !intent.unseen.length && !this.playSender.inFlight) this.settlePlayIntent();
    }

    // The last request never got through: the backend's own state decides what the player shows.
    reconcilePlayIntent() {
      const intent = this.playIntent;
      if (!intent) return;
      withinMs(Promise.resolve(RYTM.api.getPlayerState?.()), SEND_TIMEOUT_MS).then((snap) => {
        if (this.playIntent !== intent || !snap) return;
        intent.unseen.length = 0;
        this.onBackendState(snap, { answer: true });
      }).catch(() => {}).finally(() => {
        if (this.playIntent === intent) this.settlePlayIntent({ failed: true });
      });
    }

    // Snapshots and frames drive the element and the button again. A restart the backend did not take shows the
    // end instead of trying again: every request failed, or a report newer than the restarted end still shows it.
    settlePlayIntent({ failed = false } = {}) {
      const intent = this.playIntent;
      if (!intent) return;
      clearTimeout(intent.timer);
      this.playIntent = null;
      this.syncNativeElement();
      this.syncPlayPauseUi();
      if (intent.restart && (failed || this.latestSnapshot !== intent.since) && this.nativeStoppedAtEnd()) this.markEnded();
    }

    dropPlayIntent() {
      clearTimeout(this.playIntent?.timer);
      this.playIntent = null;
    }

    // Music took playback over: nothing this player still has queued or retrying may reach the backend.
    releaseBackend() {
      this.backendOwner += 1;
      this.dropPlayIntent();
    }

    nativeStoppedAtEnd(snap = this.latestSnapshot) {
      if (!snap || snap.current_video?.id !== this.currentVideo?.id) return false;
      const duration = Number(snap.duration_ms || this.currentVideo?.duration_ms);
      return normalizeSnapState(snap) === "stopped" && duration > 0 && Number(snap.position_ms) >= duration;
    }

    frameAtEnd(frame) {
      const duration = Number(this.latestSnapshot?.duration_ms || this.currentVideo?.duration_ms);
      return !frame.running && duration > 0 && Number(frame.media_pts_ms) >= duration;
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

    async loadVideoById(id, startPositionMs = null, { notifyBackend = true, videoHint = null, abLoop = null, fromHistory = false } = {}) {
      this.deactivated = false;
      // Picking a video while the miniplayer shows (from the home feed behind it) expands it, as on YouTube.
      if (this.cornerMiniActive) this.hooks.setMiniplayer?.(false);
      this.resetGestures();
      this.clearEndScreen();
      this.hasPlayed = false;
      this.dropPlayIntent();
      const previousSeq = this.loadSeq;
      const seq = ++this.loadSeq;
      ++this.qualitySeq;
      this.cancelQualityStage?.();
      if (this.currentVideo?.id !== id) {
        this.saveCurrentProgress(true, previousSeq);
        if (this.currentVideo && !fromHistory) {
          this.watchHistoryStack.push(this.currentVideo);
          if (this.watchHistoryStack.length > 30) this.watchHistoryStack.shift();
        }
      }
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
      this.related = [];
      this.moreVideosOpen = false;
      this.syncMoreVideos();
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
      this.syncAmbientMode();

      if (notifyBackend) {
        const command = { video: seed, video_id: id, axis: "youtube", position_ms: Math.round(initialPosMs) };
        const stateSeq = this.acceptedStateSeq;
        const promise = (this.backendPlay?.promise ?? Promise.resolve()).then(async () => {
          if (seq !== this.loadSeq) return;
          const snap = await RYTM.api.play(command);
          if (seq === this.loadSeq && stateSeq === this.acceptedStateSeq && snap) this.onBackendState(snap);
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
      const next = this.nextVideoHint();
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
      const fromCache = Boolean(catalog);
      let ranked = [];
      try {
        if (!catalog) catalog = await RYTM.api.getYoutubeStreams(id);
        if (seq !== this.loadSeq) return;
        if (!fromCache) this.cacheStreamCatalog(id, catalog);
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
        this.bindCandidateAt(0, position, seq, this.stream.pendingAutoplay);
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
      this.previewPlaying = Boolean(this.stream.pendingAutoplay);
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
          this.previewPosMs = this.loopSingle ? 0 : dur;
          if (!this.loopSingle) {
            this.previewPlaying = false;
            this.markEnded();
          }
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
      this.showTextBezel(tr("yt_quality_switching", ja ? "{quality} に切替中..." : "Switching to {quality}...", { quality: label }));
      const swapped = await this.stageQualitySwap(candidates, normalized, seq, qualitySeq);
      if (!swapped && seq === this.loadSeq && qualitySeq === this.qualitySeq) {
        this.showTextBezel(tr("yt_quality_switch_error", ja ? "画質を切り替えられませんでした" : "Could not switch quality"));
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

    // `answer`: the snapshot answers this player's own play or pause request, so it cannot predate it.
    onBackendState(snap, { answer = false, resync = false } = {}) {
      if (!snap) return;
      if (resync && (snap.sync_epoch || 0) < this.sync.syncEpoch) {
        this.releaseBackend();
        this.sync.syncEpoch = 0;
        this.sync.anchor = null;
        this.sync.driftStreak = 0;
        this.sync.endedReportedEpoch = null;
        this.lastMirroredMuxedState = null;
      }
      const axis = RYTM.api.normalizeAxis(snap.axis);
      if (axis === "youtube" && this.currentVideo && snap.current_video?.id !== this.currentVideo.id) return;
      if (snap.sync_epoch && snap.sync_epoch < this.sync.syncEpoch) return;
      if (!answer && axis === "youtube" && this.currentVideo &&
          this.reportPredatesRequests(isPlayingState(snap), this.nativeStoppedAtEnd(snap))) return;
      this.acceptedStateSeq++;
      this.latestSnapshot = snap;

      if (typeof snap.volume === "number") {
        this.volumeState.volume = Math.max(0, Math.min(1, snap.volume));
      }
      if (typeof snap.muted === "boolean") {
        this.volumeState.muted = snap.muted;
      }
      if (!this.rateSender.inFlight && !this.activeHold() &&
          typeof snap.playback_rate === "number" && snap.playback_rate > 0) {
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
          const nextEpoch = snap.sync_epoch || this.sync.syncEpoch;
          const nextRunning = isPlayingState(snap);
          const nextRate = Number(snap.playback_rate) || this.playbackRate || 1.0;
          const snapPosMs = Number(snap.position_ms) || 0;
          const nowPerf = performance.now();
          const prevAnchor = this.sync.anchor;
          const sameStreamAnchor = Boolean(
            prevAnchor
            && prevAnchor.media_id === snap.current_video.id
            && prevAnchor.sync_epoch === nextEpoch
          );
          const expectedPtsMs = sameStreamAnchor
            ? (prevAnchor.running
              ? prevAnchor.media_pts_ms + (nowPerf - prevAnchor.receivedPerfMs) * (prevAnchor.rate || 1.0)
              : prevAnchor.media_pts_ms)
            : 0;
          const keepHighPrecisionAnchor = Boolean(
            sameStreamAnchor
            && prevAnchor.seq > 0
            && prevAnchor.running === nextRunning
            && Math.abs((prevAnchor.rate || 1.0) - nextRate) <= 0.001
            && Math.abs(snapPosMs - expectedPtsMs) <= 600
          );
          if (!keepHighPrecisionAnchor) {
            this.sync.anchor = {
              media_id: snap.current_video.id,
              sync_epoch: nextEpoch,
              seq: sameStreamAnchor ? prevAnchor.seq : 0,
              media_pts_ms: snapPosMs,
              rate: nextRate,
              running: nextRunning,
              receivedPerfMs: nowPerf
            };
          }
        }

        const videoEl = this.getVideoEl();
        if (!RYTM.api.previewMode) {
          if (videoEl) this.applyAudioOwnershipToElement(videoEl);
          const readyForStream = !this.stream.audioOnly && this.recovery.retryTimer === null;
          const canPlay = !this.deactivated && Boolean(videoEl) && this.isCurrentMedia(videoEl) && readyForStream;
          if (this.isSyncedNative()) {
            this.lastMirroredMuxedState = null;
            this.syncNativeElement();
          } else if (!this.stream.audioOnly && nextMode !== "audio_only") {
            const snapState = normalizeSnapState(snap);
            if (snapState && snapState !== this.lastMirroredMuxedState) {
              this.lastMirroredMuxedState = snapState;
              if (snapState === "paused" || snapState === "stopped") {
                this.stream.pendingAutoplay = false;
                if (canPlay && !videoEl.paused) videoEl.pause();
              } else if (isPlayingState(snap)) {
                this.stream.pendingAutoplay = true;
                if (canPlay && videoEl.readyState >= 2) this.maybeAutoplayVideo(videoEl);
              }
            }
          }
          if (modeChanged && nextMode === "audio_only") {
            this.stream.audioOnly = true;
            this.stream.pendingAutoplay = false;
            this.setOverlayState({
              loading: false,
              error: tr("yt_audio_only_synced", "Audio-only fallback active — Native Rust audio playing.")
            });
          } else if (modeChanged && this.stream.catalog?.formats?.length && this.currentVideo && nextMode !== "audio_only") {
            const seq = this.loadSeq;
            const qualitySeq = this.qualitySeq;
            const curItag = this.stream.activeFormat?.itag;
            const resumeMs = this.getCurrentPositionMs();
            rankStreamCandidates(this.stream.catalog.formats, this.stream.preferredQuality, nextMode).then((ranked) => {
              if (seq !== this.loadSeq || qualitySeq !== this.qualitySeq || !ranked.length ||
                  !videoEl || !this.isCurrentMedia(videoEl) || this.recovery.retryTimer !== null) return;
              this.stream.candidates = ranked;
              if (ranked[0]?.format?.itag && ranked[0].format.itag !== curItag) {
                this.bindCandidateAt(0, resumeMs, seq, this.stream.pendingAutoplay);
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
      if (axis === "youtube" && this.isSyncedNative()) {
        if (this.nativeStoppedAtEnd(snap)) this.onPlaybackComplete("backend");
        else if (isPlayingState(snap) && this.endScreen) this.clearEndScreen();
      }
      this.settleIfCaughtUp();
    }

    onVideoSyncFrame(frame) {
      if (!frame || !this.currentVideo || frame.media_id !== this.currentVideo.id) return;
      if (this.sync.syncEpoch && frame.sync_epoch && frame.sync_epoch < this.sync.syncEpoch) return;
      const epoch = frame.sync_epoch || this.sync.syncEpoch;
      const seq = Number(frame.seq) || 0;
      const previous = this.sync.anchor;
      if (previous?.media_id === frame.media_id && previous.sync_epoch === epoch
          && previous.seq > 0 && seq <= previous.seq) return;
      if (this.reportPredatesRequests(Boolean(frame.running), this.frameAtEnd(frame))) return;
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
        this.syncNativeElement();
        this.syncPlayPauseUi();
        this.updateTimelineHud();
      }
      this.settleIfCaughtUp();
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

      if (native && !this.nativeElementShouldRun()) {
        if (!videoEl.paused) videoEl.pause();
        // While a request is pending the anchor predates it, so the frame holds until the backend answers.
        if (!this.playIntent && Math.abs(driftMs) > deadbandMs && now - this.sync.lastHardSeekAt >= SYNC_CFG.hardSeekCooldownMs) {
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
      const replay = Boolean(this.endScreen);
      this.clearEndScreen();
      if (RYTM.api.previewMode) {
        if (replay || this.previewPosMs >= this.getDurationMs()) this.previewPosMs = 0;
        this.previewPlaying = !this.previewPlaying;
        this.syncPlayPauseUi();
        return;
      }
      if (this.isSyncedNative()) {
        // A replay needs no seek: the backend reopens a video stopped at its end from the start.
        if (replay) this.requestPlaying(true, { restart: true });
        else this.requestPlaying(!this.isBackendOrLocalPlaying());
        return;
      }
      const videoEl = this.getVideoEl();
      if (!videoEl) return;
      if (videoEl.paused) {
        if (replay) this.seekToMs(0, { notifyBackend: false });
        this.stream.pendingAutoplay = true;
        this.maybeAutoplayVideo(videoEl);
        this.resumeBackend();
      } else {
        this.stream.pendingAutoplay = false;
        videoEl.pause();
        RYTM.api.pause().catch(() => {});
      }
    }

    // Browser playback: the backend follows the element. Once the backend has heard this video end, playing it
    // again is a new playback with its own sync epoch, so the backend hears that end too.
    resumeBackend() {
      if (this.sync.endedReportedEpoch !== this.sync.syncEpoch) {
        RYTM.api.resume().catch(() => {});
        return;
      }
      this.sync.endedReportedEpoch = null;
      const seq = this.loadSeq;
      const video = this.currentVideo;
      RYTM.api.play({ video, video_id: video.id, axis: "youtube", position_ms: Math.round(this.getCurrentPositionMs()) })
        .then((snap) => { if (seq === this.loadSeq && snap) this.onBackendState(snap); })
        .catch(() => {});
    }

    setPlaying(playing) {
      if (playing !== this.isBackendOrLocalPlaying()) this.togglePlayPause();
    }

    playPauseBezel(willPlay) {
      return willPlay
        ? { icon: svgPlayIcon(), label: tr("yt_bezel_play", "Play") }
        : { icon: svgPauseIcon(), label: tr("yt_bezel_pause", "Pause") };
    }

    // `k`, the Space keyup and a touch tap: the center bezel shows the action as it happens.
    togglePlaybackWithBezel() {
      const willPlay = !this.isBackendOrLocalPlaying();
      this.togglePlayPause();
      this.feedback.showBezel(this.playPauseBezel(willPlay));
    }

    seekToMs(ms, { notifyBackend = true } = {}) {
      this.clearEndScreen();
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

    // Seeks and shows the side overlay; a seek that cannot move (already at the start or end) shows nothing.
    seekWithOverlay(deltaMs, side, seconds) {
      const from = this.getCurrentPositionMs();
      const duration = this.getDurationMs();
      const to = clampNumber(from + deltaMs, 0, duration > 0 ? duration : Math.max(0, from + deltaMs));
      if (Math.abs(to - from) < 1) return;
      this.seekToMs(to);
      this.feedback.showSeek(side, seconds);
    }

    // Arrow keys and J/L scale with the playback rate, as on YouTube; the overlay shows the nominal seconds.
    keySeek(seconds) {
      this.seekWithOverlay(seconds * 1000 * this.playbackRate, Math.sign(seconds), Math.abs(seconds));
    }

    seekToTenth(tenth) {
      const duration = this.getDurationMs();
      if (duration > 0) this.seekToMs((tenth / 10) * duration);
    }

    seekToEnd() {
      const duration = this.getDurationMs();
      if (duration > 0) this.seekToMs(Math.max(0, duration - 2000));
    }

    // `,` and `.` step one frame, only while paused.
    stepFrame(direction) {
      if (this.isBackendOrLocalPlaying()) return false;
      const fps = Number(this.stream.activeFormat?.fps) || 30;
      this.seekToMs(this.getCurrentPositionMs() + (direction * 1000) / fps);
      return true;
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
      this.volumeSender.push({ volume: this.volumeState.volume, muted: this.volumeState.muted, owner: this.backendOwner });
    }

    toggleMute() {
      this.setVolume(this.volumeState.volume, !this.volumeState.muted);
      this.wakePlayerControls();
    }

    // `m`, Up and Down: the speaker in the circle and the level near the top ("0%" while muted).
    showVolumeBezel() {
      const muted = this.volumeState.muted || this.volumeState.volume === 0;
      const text = `${muted ? 0 : Math.round(this.volumeState.volume * 100)}%`;
      this.feedback.showBezel({ icon: svgVolumeIcon(muted, this.volumeState.volume), text });
    }

    // Up and Down change the level without unmuting, as on YouTube.
    stepVolume(direction) {
      const level = clampNumber(Math.round(this.volumeState.volume * 100) + 5 * direction, 0, 100);
      this.setVolume(level / 100, this.volumeState.muted);
      this.showVolumeBezel();
    }

    // About 10% per wheel notch. Pixel deltas carry their remainder, so 4 px touchpad bursts add up.
    onVolumeWheel(e) {
      e.preventDefault();
      const raw = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : -e.deltaY;
      if (!raw) return;
      let points;
      if (e.deltaMode) {
        points = Math.sign(raw) * 10;
      } else {
        const total = this.volumeWheelRemainder + clampNumber(raw, -100, 100);
        points = Math.trunc(total / 10);
        this.volumeWheelRemainder = total - points * 10;
      }
      if (!points) return;
      const level = clampNumber(Math.round(this.volumeState.volume * 100) + points, 0, 100);
      this.setVolume(level / 100, this.volumeState.muted);
      // The slider usually keeps its value while focused, so a drag is never overwritten; the wheel moved it.
      this.syncVolumeUi({ force: true });
      this.wakePlayerControls();
    }

    toggleLoopSingle() {
      this.loopSingle = !this.loopSingle;
      this.syncLoopUi();
      if (!this.loopSingle || !this.currentVideo) return;
      this.cancelCountdown();
      if (RYTM.api.previewMode && this.previewPosMs >= this.getDurationMs()) {
        this.previewPosMs = 0;
        this.previewPlaying = true;
        this.clearEndScreen();
        this.syncPlayPauseUi();
        return;
      }
      const videoEl = this.getVideoEl();
      if (!videoEl || !videoEl.ended) return;
      // Loop was enabled while the video had already finished, so restart it at once.
      this.stream.pendingAutoplay = true;
      this.seekToMs(0);
      this.maybeAutoplayVideo(videoEl);
      if (!RYTM.api.previewMode && !this.isBackendOrLocalPlaying()) {
        RYTM.api.resume().then((snap) => snap && this.onBackendState(snap)).catch(() => {});
      }
    }

    // An explicit change ends a 2x hold first, so it applies to the rate the hold restored.
    setPlaybackRate(rate) {
      this.endHolds();
      this.applyPlaybackRate(clampNumber(roundRate(Number(rate) || 1), SPEED_MIN, 4));
    }

    applyPlaybackRate(next) {
      this.playbackRate = next;
      const videoEl = this.getVideoEl();
      if (videoEl) setMediaPlaybackRate(videoEl, next);
      if (this.companionAudioEl && this.shouldUseCompanionAudio()) {
        setMediaPlaybackRate(this.companionAudioEl, next);
      }
      this.syncRateUi();
      this.syncQualityUi();
      this.syncStatsHud();
      this.rateSender.push({ rate: next, seq: this.loadSeq, owner: this.backendOwner });
    }

    // The speed panel's - and + move 0.05 from the rate a 2x hold would restore, so the hold ends first.
    stepFineSpeed(direction) {
      this.endHolds();
      this.setPlaybackRate(clampNumber(roundRate(this.playbackRate + 0.05 * direction), SPEED_MIN, SPEED_STEP_MAX));
    }

    // `<` and `>` step 0.25 inside 0.25-2x. Above 2x (the 3x chip), `>` does nothing and `<` returns to 2x.
    stepPlaybackRate(direction) {
      this.endHolds();
      const current = this.playbackRate;
      if (direction > 0 && current >= SPEED_STEP_MAX) return;
      const next = clampNumber(roundRate(current + 0.25 * direction), SPEED_MIN, SPEED_STEP_MAX);
      if (next === current) return;
      this.applyPlaybackRate(next);
      this.feedback.showBezel({ text: `${rateText(next)}x`, label: tr("yt_speed_is", "Speed is {rate}", { rate: rateText(next) }) });
    }

    activeHold() {
      return [this.pointerPress, this.spacePress].find((press) => press.holding) || null;
    }

    isLive() {
      return Boolean(this.videoMeta?.is_live || this.currentVideo?.is_live || this.currentVideo?.live);
    }

    // PressGesture calls this when a press reaches 500 ms. Returns the hold, "busy" while the other source
    // already holds 2x, or null when 2x does not apply (the press then still clicks).
    startHold() {
      if (this.activeHold()) return "busy";
      if (!this.currentVideo || this.stream.audioOnly || this.endScreen || this.isLive()) return null;
      this.hold = { savedRate: this.playbackRate, wasPaused: !this.isBackendOrLocalPlaying() };
      this.cancelClickToggle();
      if (this.hold.wasPaused) this.setPlaying(true);
      this.applyPlaybackRate(HOLD_RATE);
      this.feedback.setSpeedmaster(true);
      clearTimeout(this.idleTimer);
      this.idleTimer = null;
      this.setControlsHidden(true);
      return this.hold;
    }

    endHold() {
      const { savedRate, wasPaused } = this.hold;
      this.hold = null;
      this.applyPlaybackRate(savedRate);
      if (wasPaused) this.setPlaying(false);
      this.feedback.setSpeedmaster(false);
      this.surfaceClicks = 0;
      this.wakePlayerControls();
    }

    // The rate the viewer chose: during a 2x hold, the one the hold gives back.
    chosenRate() {
      return this.hold?.savedRate ?? this.playbackRate;
    }

    // Returns true when a 2x hold was undone.
    endHolds() {
      const pointer = this.pointerPress.cancel();
      const space = this.spacePress.cancel();
      return pointer || space;
    }

    cancelClickToggle() {
      if (this.clickToggle) clearTimeout(this.clickToggle.timer);
      this.clickToggle = null;
    }

    clearTouchTaps() {
      if (this.touchTaps.timer) clearTimeout(this.touchTaps.timer);
      this.touchTaps = { phase: "idle" };
    }

    // Ends holds and forgets half-finished clicks and taps: on a video change and when the player leaves view.
    resetGestures() {
      this.endHolds();
      this.cancelClickToggle();
      this.clearTouchTaps();
      this.surfaceClicks = 0;
      this.feedback.reset();
    }

    onFramePointerDown(e) {
      this.wakePlayerControls();
      const dismissed = this.dismissMenusFor(e.target);
      const onSurface = !dismissed && e.isPrimary !== false && e.button === 0 && !e.target.closest(CANVAS_CLICK_EXCLUSIONS);
      // A double click pairs two mouse or pen clicks on the video; a touch or any other press breaks the pair.
      if (!onSurface || e.pointerType === "touch") this.surfaceClicks = 0;
      if (!onSurface) return;
      if (e.pointerType === "touch") this.touchDown();
      this.pointerPress.press({ x: e.clientX, y: e.clientY, pointerId: e.pointerId, pointerType: e.pointerType });
    }

    // From the window's pointerup, so a press released outside the player still ends its hold.
    releasePointerPress(e) {
      const result = this.pointerPress.release();
      if (result !== "click") this.surfaceClicks = 0;
      // A held press kept the controls up; the idle clock starts now.
      this.syncControlsAutoHide();
      if (e.pointerType !== "touch") return;
      this.pointerPress.takeRelease();
      if (result === "click") this.touchTap(e.clientX);
      else this.clearTouchTaps();
    }

    // Mouse and pen: a click on the video toggles 200 ms later; a second click inside that time cancels it.
    onFrameClick(e) {
      if (e.button !== 0) return;
      const release = this.pointerPress.takeRelease();
      if (release?.result !== "click" || e.target.closest(CANVAS_CLICK_EXCLUSIONS)) return;
      this.surfaceClicks += 1;
      if (this.clickToggle) {
        this.cancelClickToggle();
        this.feedback.hideBezel();
        return;
      }
      this.feedback.showBezel(this.playPauseBezel(!this.isBackendOrLocalPlaying()));
      const generation = ++this.gestureGeneration;
      const timer = setTimeout(() => {
        if (this.clickToggle?.generation !== generation) return;
        this.clickToggle = null;
        this.togglePlayPause();
      }, CLICK_TOGGLE_MS);
      this.clickToggle = { generation, timer };
    }

    // Only a double click whose two clicks both landed on the video toggles fullscreen.
    onFrameDoubleClick(e) {
      if (e.target.closest(CANVAS_CLICK_EXCLUSIONS) || this.surfaceClicks < 2) return;
      this.surfaceClicks = 0;
      this.toggleFullscreen();
    }

    // A touch inside the double-tap window holds back the pending single-tap toggle.
    touchDown() {
      const taps = this.touchTaps;
      if (taps.phase === "idle" || performance.now() - taps.at > TAP_WINDOW_MS) return;
      if (taps.timer) clearTimeout(taps.timer);
      this.touchTaps = { ...taps, timer: null, continued: true };
    }

    // A single tap toggles once the window closes. A double tap on the left or right third seeks 10 s,
    // and each further tap on that side inside the window adds 10 s more.
    touchTap(clientX) {
      const at = performance.now();
      const side = this.tapSide(clientX);
      if (this.touchTaps.continued) {
        this.touchTaps = side ? { phase: "seeking", side, at } : { phase: "idle" };
        if (side) this.seekWithOverlay(side * TAP_SEEK_SECONDS * 1000, side, TAP_SEEK_SECONDS);
        return;
      }
      const generation = ++this.gestureGeneration;
      const timer = setTimeout(() => {
        if (this.touchTaps.generation !== generation) return;
        this.touchTaps = { phase: "idle" };
        this.togglePlaybackWithBezel();
      }, TAP_WINDOW_MS);
      this.touchTaps = { phase: "single", at, timer, generation };
    }

    tapSide(clientX) {
      const rect = this.root?.querySelector("#ytPlayerFrame")?.getBoundingClientRect();
      if (!rect?.width) return 0;
      const x = (clientX - rect.left) / rect.width;
      if (x < 1 / 3) return -1;
      return x > 2 / 3 ? 1 : 0;
    }

    // Touch and pen long presses fire contextmenu too; those must not open the player menu.
    onFrameContextMenu(e) {
      if (e.target.closest("input, textarea, select, #ytContextMenu, #ytAutonavOverlay, #ytMoreVideos")) return;
      e.preventDefault();
      const pointerType = e.pointerType || this.pointerPress.state.origin?.pointerType;
      if (pointerType === "touch" || pointerType === "pen") return;
      this.openContextMenu(e.clientX, e.clientY);
    }

    playNextRelated() {
      const next = this.nextVideoHint();
      if (!next || !next.id) return false;
      this.loadVideoById(next.id, null, { videoHint: next });
      return true;
    }

    playPreviousVideo() {
      const previous = this.watchHistoryStack.pop();
      if (!previous) return false;
      this.loadVideoById(previous.id, null, { videoHint: previous, fromHistory: true });
      return true;
    }

    updatePrefs(patch) {
      this.prefs = { ...this.prefs, ...patch };
      savePlayerPrefs(this.prefs);
      this.hooks.onPlayerPrefsChange?.(this.prefs);
    }

    setAutoplay(on) {
      this.updatePrefs({ autoplay: Boolean(on) });
      if (!on) this.cancelCountdown();
      this.syncAutoplayUi();
    }

    syncAutoplayUi() {
      const button = this.root?.querySelector("#ytAutoplayBtn");
      if (!button) return;
      const on = this.prefs.autoplay;
      const label = on ? tr("yt_autoplay_on", "Autoplay is on") : tr("yt_autoplay_off", "Autoplay is off");
      button.setAttribute("aria-pressed", String(on));
      button.setAttribute("aria-label", label);
      button.title = label;
      button.classList.toggle("active", on);
    }

    // The video reached its end: the element's ended event, or with native audio the backend stopping at the
    // duration. Several signals can report one end; the first one counts, and while a restart is under way the
    // end is the one it restarts (settlePlayIntent decides whether it took). An end-of-video sleep timer wins
    // over Loop.
    onPlaybackComplete(source) {
      if (this.endScreen || this.playIntent?.restart) return;
      const loopStart = this.sleepStopsAtThisEnd() ? null : (this.abLoop?.[0] ?? (this.loopSingle ? 0 : null));
      if (loopStart !== null) {
        // With native audio the backend repeats an A-B loop itself, and Loop waits for the backend's own stop.
        if (this.isSyncedNative() && (this.abLoop || source !== "backend")) return;
        this.restartAt(loopStart);
        return;
      }
      this.saveCurrentProgress(true);
      this.reportVideoEnded();
      this.markEnded();
    }

    restartAt(ms) {
      this.endHolds();
      if (this.isSyncedNative()) {
        // Resume reopens a video the backend stopped at its end from the start (or A); the element moves now.
        this.seekToMs(ms, { notifyBackend: false });
        this.requestPlaying(true, { restart: true });
        return;
      }
      const videoEl = this.getVideoEl();
      this.stream.pendingAutoplay = true;
      this.seekToMs(ms);
      this.maybeAutoplayVideo(videoEl);
      if (!RYTM.api.previewMode && !this.isBackendOrLocalPlaying()) {
        const seq = this.loadSeq;
        RYTM.api.resume().then((snap) => { if (seq === this.loadSeq && snap) this.onBackendState(snap); }).catch(() => {});
      }
    }

    // Once per sync epoch: the backend fires an end-of-video sleep timer and finishes native audio on it.
    reportVideoEnded() {
      if (this.sync.endedReportedEpoch === this.sync.syncEpoch) return;
      this.sync.endedReportedEpoch = this.sync.syncEpoch;
      RYTM.api.videoEnded(this.currentVideo.id, this.sync.syncEpoch).catch(() => {});
    }

    // The video reached its end. With autoplay on, count down to the next pick unless a loop, an
    // end-of-video sleep timer or a player out of view means playback should stop here.
    markEnded() {
      if (this.endScreen) return;
      this.endHolds();
      this.cancelClickToggle();
      this.clearTouchTaps();
      this.endScreen = { countdown: null };
      this.syncPlayPauseUi();
      const next = this.autoplayAllowed() ? this.nextVideoHint() : null;
      if (next) this.startCountdown(next);
      this.syncMoreVideos();
    }

    autoplayAllowed() {
      return this.prefs.autoplay && this.axisActive && this.activeTab === "cinema" && !this.cornerMiniActive &&
        !this.abLoop && !this.loopSingle && !this.sleepStopsAtThisEnd();
    }

    countdownHtml(next, durationMs) {
      const thumbnail = safeImageUrl(next.thumbnail_url);
      const seconds = Math.ceil(durationMs / 1000);
      const [before, after = ""] = tr("yt_up_next_countdown", "Up next in {seconds}").split("{seconds}");
      return `
        <div class="yt-autonav-card">
          <div class="yt-autonav-header" id="ytAutonavHeader" role="timer">${escapeHtml(before)}<span class="yt-autonav-seconds" id="ytAutonavSeconds">${escapeHtml(seconds)}</span>${escapeHtml(after)}</div>
          <div class="yt-autonav-media">
            <div class="yt-autonav-thumb">
              ${thumbnail ? `<img src="${escapeAttr(thumbnail)}" alt="">` : ""}
              <svg class="yt-autonav-ring" viewBox="0 0 72 72" aria-hidden="true">
                <circle class="yt-autonav-ring-track" cx="36" cy="36" r="32"></circle>
                <circle class="yt-autonav-ring-progress" cx="36" cy="36" r="32" style="animation-duration:${escapeAttr(durationMs)}ms"></circle>
                <path class="yt-autonav-ring-play" d="M30 24v24l18-12z"></path>
              </svg>
            </div>
            <div class="yt-autonav-text">
              <div class="yt-autonav-title" id="ytAutonavTitle">${escapeHtml(next.title || next.id)}</div>
              <div class="yt-autonav-channel">${escapeHtml(next.channel || "")}</div>
            </div>
          </div>
          <div class="yt-autonav-actions">
            <button class="yt-autonav-button" id="ytAutonavCancel" type="button" aria-label="${escapeAttr(tr("yt_autonav_cancel_label", "Cancel autoplay"))}">${escapeHtml(tr("yt_autonav_cancel", "Cancel"))}</button>
            <button class="yt-autonav-button yt-autonav-play" id="ytAutonavPlay" type="button" aria-label="${escapeAttr(tr("yt_autonav_play_label", "Play next video"))}">${escapeHtml(tr("yt_autonav_play", "Play Now"))}</button>
          </div>
        </div>`;
    }

    // Up next: 8 s, or 3 s in fullscreen, then the next pick plays. The control bar stays usable meanwhile.
    startCountdown(next) {
      const overlay = this.root?.querySelector("#ytAutonavOverlay");
      if (!overlay || !this.endScreen) return;
      const durationMs = this.isPlayerFullscreen() ? AUTONAV_FULLSCREEN_MS : AUTONAV_MS;
      const generation = ++this.gestureGeneration;
      const countdown = { next, generation, endsAt: performance.now() + durationMs, timer: null };
      this.endScreen.countdown = countdown;
      this.closeMenus();
      overlay.innerHTML = this.countdownHtml(next, durationMs);
      overlay.classList.remove("hidden");
      overlay.querySelector("#ytAutonavPlay")?.addEventListener("click", () => this.playCountdownNext(generation, { now: true }));
      overlay.querySelector("#ytAutonavCancel")?.addEventListener("click", () => this.cancelCountdown({ restoreFocus: true }));
      const number = overlay.querySelector("#ytAutonavSeconds");
      const tick = () => {
        if (this.endScreen?.countdown?.generation !== generation) return;
        const remaining = countdown.endsAt - performance.now();
        if (remaining <= 0) {
          this.playCountdownNext(generation);
          return;
        }
        const seconds = Math.ceil(remaining / 1000);
        if (number) number.textContent = String(seconds);
        countdown.timer = setTimeout(tick, remaining - (seconds - 1) * 1000);
      };
      tick();
    }

    // Everything that shows the autoplay pick: the Next button, Up next while it counts down, and the grid of more
    // videos. Runs whenever the pick's inputs change (related videos, watch history, the Shorts filter) and when
    // the countdown runs out, so a video found to be watched or hidden never plays by itself.
    syncNextPick() {
      const next = this.nextVideoHint();
      const nextBtn = this.root?.querySelector("#ytNextBtn");
      if (nextBtn) nextBtn.disabled = !next;
      const countdown = this.endScreen?.countdown;
      if (countdown && countdown.next.id !== next?.id) {
        this.cancelCountdown();
        if (next && this.autoplayAllowed()) this.startCountdown(next);
      }
      this.syncMoreVideos();
    }

    // Play Now plays the video on the card; the countdown running out plays the pick as it stands then.
    playCountdownNext(generation, { now = false } = {}) {
      if (!now) this.syncNextPick();
      const countdown = this.endScreen?.countdown;
      if (countdown?.generation !== generation) return;
      if (!now && !this.autoplayAllowed()) {
        this.cancelCountdown();
        return;
      }
      this.loadVideoById(countdown.next.id, 0, { videoHint: countdown.next });
    }

    // After Cancel the overlay goes away and the video stays ended.
    cancelCountdown({ restoreFocus = false } = {}) {
      const countdown = this.endScreen?.countdown;
      if (!countdown) return;
      clearTimeout(countdown.timer);
      this.endScreen.countdown = null;
      const overlay = this.root?.querySelector("#ytAutonavOverlay");
      const hadFocus = Boolean(overlay?.contains(document.activeElement));
      overlay?.classList.add("hidden");
      if (overlay) overlay.innerHTML = "";
      if (restoreFocus && hadFocus) this.root?.querySelector("#ytPlayPauseBtn")?.focus();
      this.syncMoreVideos();
    }

    clearEndScreen() {
      if (!this.endScreen) return;
      this.cancelCountdown();
      this.endScreen = null;
      // A replay may end again with no timer armed; that end should autoplay.
      this.sleep.firedSeq = null;
      this.syncPlayPauseUi();
      this.syncMoreVideos();
    }

    // Related videos over the player, as in the native app: over all of a video that ended with nothing
    // counting down (autoplay off, Cancel, no unwatched pick), and in fullscreen as a drawer the wheel pulls up.
    moreVideosMode() {
      if (this.endScreen && !this.endScreen.countdown) return "endscreen";
      return this.moreVideosOpen ? "drawer" : null;
    }

    moreVideosList() {
      return this.filterShorts(this.related).filter((video) => video?.id && video.id !== this.currentVideo?.id).slice(0, MORE_VIDEOS_MAX);
    }

    // The drawer belongs to a video that plays in fullscreen and has more videos to offer. The end of the video,
    // Up next, leaving fullscreen or an empty list closes it, so it never sits unseen over the player.
    moreVideosDrawerFits() {
      return Boolean(this.currentVideo) && !this.endScreen && this.isPlayerFullscreen() && this.moreVideosList().length > 0;
    }

    syncMoreVideos() {
      const region = this.root?.querySelector("#ytMoreVideos");
      if (!region) return;
      if (this.moreVideosOpen && !this.moreVideosDrawerFits()) this.moreVideosOpen = false;
      const mode = this.moreVideosMode();
      const videos = mode ? this.moreVideosList() : [];
      region.classList.toggle("hidden", !videos.length);
      region.dataset.mode = videos.length ? mode : "";
      const html = videos.length ? `
        <div class="yt-more-heading">${escapeHtml(tr("yt_more_videos", "More videos"))}</div>
        <div class="yt-more-grid">${videos.map((video) => {
          const thumbnail = safeImageUrl(video.thumbnail_url);
          const durationMs = Number(video.duration_ms);
          return `
          <button class="yt-more-tile" type="button" data-more-video="${escapeAttr(video.id)}">
            <span class="yt-more-thumb">${thumbnail ? `<img src="${escapeAttr(thumbnail)}" alt="">` : ""}${durationMs >= 1000 ? `<span class="yt-more-duration">${escapeHtml(fmtTime(durationMs))}</span>` : ""}</span>
            <span class="yt-more-title">${escapeHtml(video.title || video.id)}</span>
            <span class="yt-more-channel">${escapeHtml(video.channel || "")}</span>
          </button>`;
        }).join("")}</div>` : "";
      // Repainting only on change keeps the list's scroll position while snapshots arrive.
      if (html !== this.moreVideosHtml) {
        this.moreVideosHtml = html;
        region.innerHTML = html;
      }
      this.syncControlsAutoHide();
    }

    setMoreVideosOpen(open) {
      if (this.moreVideosOpen === open) return;
      this.moreVideosOpen = open;
      this.syncMoreVideos();
    }

    // In fullscreen the wheel down over the video pulls more videos up, and up from the top of the list puts
    // them away (the video counts as the top). The normal view leaves the wheel over the video to the page.
    onFrameWheel(e) {
      if (!this.isPlayerFullscreen() || !this.currentVideo || !e.deltaY ||
          e.target.closest("#ytPlayerControls, #ytSettingsMenu, #ytContextMenu, #ytChaptersPopover")) return;
      const region = this.root.querySelector("#ytMoreVideos");
      const onList = Boolean(region?.contains(e.target));
      const atTop = !onList || (region.scrollTop || 0) <= 0;
      if (!onList) e.preventDefault();
      this.setMoreVideosOpen(e.deltaY > 0 || (this.moreVideosOpen && !atTop));
      this.wakePlayerControls();
    }

    // app.js forwards every sleep-timer status. An end-of-video timer switches itself off when it fires,
    // so remember that it fired at this video's end: Up next must not restart playback.
    onSleepTimer(status) {
      const armed = Boolean(status?.active) && status.mode === "end_of_track";
      if (this.sleep.armedEndOfVideo && !armed && this.isAtVideoEnd()) this.sleep.firedSeq = this.loadSeq;
      this.sleep = { ...this.sleep, status: status || null, receivedAt: performance.now(), armedEndOfVideo: armed };
      if (this.sleepStopsAtThisEnd()) this.cancelCountdown();
      this.renderSettingsMenuIfOpen();
    }

    sleepStopsAtThisEnd() {
      return this.sleep.armedEndOfVideo || this.sleep.firedSeq === this.loadSeq;
    }

    isAtVideoEnd() {
      const duration = this.getDurationMs();
      return Boolean(this.endScreen) || (duration > 0 && this.getCurrentPositionMs() >= duration - 1500);
    }

    // `i`, the Miniplayer button and the context menu: the video moves to the corner while the axis
    // shows its home feed; again returns to the full player.
    toggleMiniplayer() {
      if (this.cornerMiniActive) {
        this.setTab("cinema");
        return true;
      }
      if (!this.currentVideo) return false;
      if (this.isPlayerFullscreen()) {
        this.exitPlayerFullscreen().then((exited) => exited && this.toggleMiniplayer());
        return true;
      }
      if (!this.hooks.setMiniplayer?.(true)) return false;
      this.setTab("home");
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
      const cache = this._hudCache;
      if (cache.captionEl !== overlay) {
        cache.captionEl = overlay;
        cache.captionText = null;
        cache.captionHidden = null;
      }
      const cue = (this.captions.enabled && this.captions.cues.length)
        ? this.captions.cues.find((c) => posMs >= c.startMs && posMs <= c.endMs)
        : null;
      const nextText = cue ? cue.text : "";
      const nextHidden = !cue;
      if (cache.captionText !== nextText) {
        cache.captionText = nextText;
        overlay.textContent = nextText;
      }
      if (cache.captionHidden !== nextHidden) {
        cache.captionHidden = nextHidden;
        overlay.classList.toggle("hidden", nextHidden);
      }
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

    // Controls over the video hide after 3 s without input while playing, and while paused once the
    // video has played; never over the controls, with a button held (on them or on the video), a menu open
    // or the video ended.
    controlsMayHide() {
      return Boolean(this.activeTab === "cinema" && this.currentVideo && this.hasPlayed && !this.endScreen &&
        !this.scrubbing && !this.pointerInControls && !this.controlsPointerDown && !this.pointerPress.active &&
        !this.settingsOpen && !this.contextMenuOpen && !this.chaptersOpen && !this.moreVideosOpen);
    }

    setControlsHidden(hidden) {
      this.root?.querySelector("#ytPlayerFrame")?.classList.toggle("yt-controls-hidden", Boolean(hidden));
    }

    // Pointer and key input: show the controls and restart the idle clock.
    wakePlayerControls() {
      clearTimeout(this.idleTimer);
      this.idleTimer = null;
      if (this.activeHold()) return;
      this.setControlsHidden(false);
      if (!this.controlsMayHide()) return;
      this.idleTimer = setTimeout(() => {
        this.idleTimer = null;
        if (this.controlsMayHide() && !this.activeHold()) this.setControlsHidden(true);
      }, CONTROLS_IDLE_MS);
    }

    // Playback or menu state changed without input: keep the controls up when they may not hide,
    // otherwise start the idle clock if it is not already running.
    syncControlsAutoHide() {
      if (this.activeHold()) return;
      if (!this.controlsMayHide()) {
        clearTimeout(this.idleTimer);
        this.idleTimer = null;
        this.setControlsHidden(false);
      } else if (this.idleTimer === null && !this.root?.querySelector("#ytPlayerFrame")?.classList.contains("yt-controls-hidden")) {
        this.wakePlayerControls();
      }
    }

    // App extras without a YouTube bezel of their own (loop, A-B loop, quality) use the text label.
    showTextBezel(text) {
      this.feedback.showBezel({ text });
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

    playbackDebugInfo() {
      const videoEl = this.getVideoEl();
      const fmt = this.stream.activeFormat;
      const resolution = videoEl?.videoWidth > 0
        ? `${videoEl.videoWidth}x${videoEl.videoHeight}${fmt?.fps ? `@${Math.round(fmt.fps)}` : ""}`
        : (fmt?.height ? `${fmt.height}p` : "auto");
      const pipeline = this.stream.audioOnly ? "Native Audio Only" : this.isSyncedNative()
        ? "Synced Native Rust (WSOLA)"
        : (this.shouldUseCompanionAudio() ? "Dual Companion" : "Browser Muxed");
      const currentTime = this.getCurrentPositionMs() / 1000;
      let buffered = 0;
      const mediaTime = videoEl?.currentTime || 0;
      for (let i = 0; i < (videoEl?.buffered?.length || 0); i++) {
        const start = videoEl.buffered.start(i);
        const end = videoEl.buffered.end(i);
        if (start <= mediaTime && mediaTime <= end) {
          buffered = end - mediaTime;
          break;
        }
      }
      const videoId = this.currentVideo?.id;
      const audio = this.companionAudioEl;
      let drift = null;
      if (this.shouldUseCompanionAudio() && videoEl && this.isCurrentMedia(audio)) {
        drift = Math.round((audio.currentTime - mediaTime) * 1000);
      } else if (videoEl && videoId && this.isSyncedNative() && this.sync.anchor?.media_id === videoId) {
        drift = Math.round((currentTime - mediaTime) * 1000);
      }
      const round = (value) => Math.round(value * 100) / 100;
      return {
        videoId, resolution, pipeline, speed: round(this.playbackRate),
        volume: round(this.volumeState.volume), muted: this.volumeState.muted,
        buffered: round(buffered), drift, currentTime: round(currentTime)
      };
    }

    syncStatsHud() {
      const body = this.root?.querySelector("#ytStatsBody");
      if (!body || !this.statsOpen || !this.currentVideo) return;
      const info = this.playbackDebugInfo();
      const rows = [
        ["Video ID", info.videoId || "-"],
        ["Viewport / Resolution", info.resolution],
        ["Audio Pipeline", info.pipeline],
        ["Speed", info.speed === 1 ? tr("yt_speed_normal", "Normal") : `${info.speed}x`],
        ["Volume", info.muted ? tr("yt_muted", "Muted") : `${Math.round(info.volume * 100)}%`],
        ["Buffer Ahead", `${info.buffered.toFixed(1)} s`],
        ["A/V Sync Drift", info.drift === null ? "n/a" : `${info.drift} ms`]
      ];
      body.innerHTML = rows.map(([k, val]) => (
        `<span class="yt-stats-k">${escapeHtml(k)}</span><span class="yt-stats-v">${escapeHtml(val)}</span>`
      )).join("");
    }

    activeChapterIndex(position = this.getCurrentPositionMs()) {
      return (this.currentVideo?.chapters || []).findLastIndex((chapter) => position >= Number(chapter.start_ms));
    }

    // Ctrl+Left always goes to the start of the chapter before the current one, never the current one's start.
    jumpChapter(direction) {
      const chapter = this.currentVideo?.chapters?.[this.activeChapterIndex() + direction];
      if (!chapter) return false;
      const startMs = Number(chapter.start_ms);
      this.seekToMs(startMs);
      this.feedback.showChapter(direction, chapter.title || fmtTime(startMs));
      return true;
    }

    openChaptersPopover() {
      const chapters = this.currentVideo?.chapters || [];
      const popover = this.root?.querySelector("#ytChaptersPopover");
      if (!chapters.length || !popover) return;
      this.closeMenus();
      this.chaptersOpen = true;
      popover.innerHTML = `<div class="yt-chapters-heading">${escapeHtml(tr("yt_chapters", "Chapters"))}</div>` + chapters.map((chapter, index) => `
        <button class="yt-menu-item" type="button" data-yt-chapter="${escapeAttr(index)}">
          <span class="yt-chapter-title">${escapeHtml(chapter.title)}</span>
          <span class="yt-menu-val mono">${escapeHtml(fmtTime(Number(chapter.start_ms)))}</span>
        </button>`).join("");
      popover.classList.remove("hidden");
      this.root.querySelector("#ytCurrentChapter")?.setAttribute("aria-expanded", "true");
      const active = this.activeChapterIndex();
      const buttons = popover.querySelectorAll("[data-yt-chapter]");
      buttons.forEach((button, index) => {
        button.setAttribute("aria-current", String(index === active));
        button.addEventListener("click", () => {
          this.seekToMs(Number(chapters[index].start_ms));
          this.closeChaptersPopover({ restoreFocus: true });
        });
      });
      (buttons[active] || buttons[0])?.focus();
      this.wakePlayerControls();
    }

    closeChaptersPopover({ restoreFocus = false } = {}) {
      if (!this.chaptersOpen) return;
      this.chaptersOpen = false;
      this.root?.querySelector("#ytChaptersPopover")?.classList.add("hidden");
      const button = this.root?.querySelector("#ytCurrentChapter");
      button?.setAttribute("aria-expanded", "false");
      if (restoreFocus) button?.focus();
      this.wakePlayerControls();
    }

    // The YouTube font-size ladder; `+` and `-` move one step and stop at either end.
    setCaptionSize(size) {
      if (!CAPTION_SIZES.includes(size)) return;
      this.updatePrefs({ captionSize: size });
      this.syncCaptionSize();
      this.feedback.showBezel({ icon: svgCaptionsIcon(true), text: `${size}%`, label: `${tr("yt_caption_size", "Font size")} ${size}%` });
      this.renderSettingsMenuIfOpen();
    }

    stepCaptionSize(direction) {
      const size = CAPTION_SIZES[CAPTION_SIZES.indexOf(this.prefs.captionSize) + direction];
      if (size) this.setCaptionSize(size);
    }

    syncCaptionSize() {
      this.root?.querySelector("#ytCaptionOverlay")?.style.setProperty("--yt-caption-scale", String(this.prefs.captionSize / 100));
    }

    // The player's keys, for app.js's shortcuts dialog and the in-player list shown in fullscreen.
    shortcutRows() {
      return [
        [tr("shortcut_play_pause", "Play / pause"), "Space / K"],
        [tr("yt_key_hold", "Hold for 2x speed"), tr("yt_key_hold_keys", "Hold Space or the video")],
        [tr("yt_key_seek_5", "Back / forward 5 seconds"), "← / →"],
        [tr("yt_key_seek_10", "Back / forward 10 seconds"), "J / L"],
        [tr("yt_key_volume", "Volume up / down 5%"), "↑ / ↓"],
        [tr("shortcut_mute", "Mute"), "M"],
        [tr("yt_key_seek_percent", "Seek to 0% to 90%"), "0-9"],
        [tr("yt_key_start_end", "Start / end of the video"), "Home / End"],
        [tr("yt_key_frame", "Previous / next frame while paused"), ", / ."],
        [tr("yt_playback_speed", "Playback speed"), "< / >"],
        [tr("yt_key_chapter", "Previous / next chapter"), IS_MAC ? "Option+← / Option+→" : "Ctrl+← / Ctrl+→"],
        [tr("yt_fullscreen", "Fullscreen"), "F"],
        [tr("yt_theater_mode", "Theater mode"), "T"],
        [tr("yt_miniplayer", "Miniplayer"), "I"],
        [tr("yt_captions", "Captions"), "C"],
        [tr("yt_key_caption_size", "Subtitle font size"), "+ / -"],
        [tr("yt_video_navigation", "Previous / next video"), "Shift+P / Shift+N"],
        [tr("yt_key_escape", "Close a menu or exit fullscreen"), "Esc"]
      ];
    }

    openSettingsMenu(page = "home") {
      this.closeContextMenu();
      this.closeChaptersPopover();
      this.settingsPage = page || "home";
      this.settingsOpen = true;
      this.renderSettingsMenu();
      this.wakePlayerControls();
      const btn = this.root?.querySelector("#ytSettingsBtn");
      if (btn) btn.setAttribute("aria-expanded", "true");
      requestAnimationFrame(() => {
        this.root?.querySelector("#ytSettingsMenu button:not(:disabled)")?.focus();
      });
    }

    closeSettingsMenu({ restoreFocus = false } = {}) {
      if (!this.settingsOpen) return;
      this.settingsOpen = false;
      this.settingsHtml = "";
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

    // State updates arrive often; the speed panel updates in place and other pages repaint only on change.
    renderSettingsMenuIfOpen() {
      if (!this.settingsOpen) return;
      if (this.settingsPage === "speed" && this.root?.querySelector("#ytSpeedSlider")) this.syncSpeedPanel();
      else this.renderSettingsMenu();
    }

    // The panel sets the viewer's rate, so a 2x hold leaves it showing (and stepping from) the rate it gives back.
    syncSpeedPanel() {
      const menu = this.root?.querySelector("#ytSettingsMenu");
      const slider = menu?.querySelector("#ytSpeedSlider");
      if (!slider) return;
      const rate = this.chosenRate();
      const readout = `${rate.toFixed(2)}x`;
      menu.querySelector("#ytSpeedReadout").textContent = readout;
      slider.value = String(Math.min(SPEED_STEP_MAX, rate));
      slider.setAttribute("aria-valuetext", readout);
      menu.querySelector('[data-speed-step="-1"]').disabled = rate <= SPEED_MIN;
      menu.querySelector('[data-speed-step="1"]').disabled = rate >= SPEED_STEP_MAX;
      menu.querySelectorAll("[data-speed-chip]").forEach((chip) => {
        chip.setAttribute("aria-pressed", String(Math.abs(Number(chip.dataset.speedChip) - rate) <= 0.001));
      });
    }

    sleepRemainingMs() {
      const status = this.sleep.status;
      if (!status?.active) return 0;
      return Math.max(0, Number(status.remaining_ms || 0) - (performance.now() - (this.sleep.receivedAt || 0)));
    }

    sleepValueLabel() {
      const status = this.sleep.status;
      if (!status?.active) return tr("yt_off", "Off");
      if (status.mode === "end_of_track") return tr("yt_sleep_end_of_video", "End of video");
      return tr("yt_sleep_minutes_left", "{minutes} min", { minutes: Math.max(1, Math.ceil(this.sleepRemainingMs() / 60000)) });
    }

    settingsPageHtml(page) {
      const chevronRight = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><polyline points="9 6 15 12 9 18"/></svg>';
      const chevronLeft = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><polyline points="15 18 9 12 15 6"/></svg>';
      const header = (title, back = "home") => `<button class="yt-menu-header" type="button" data-menu-nav="${escapeAttr(back)}" data-menu-key="back" aria-label="${escapeAttr(`${tr("yt_back_menu", "Back to previous menu")}: ${title}`)}">${chevronLeft}<span>${escapeHtml(title)}</span></button>`;
      const nav = (key, label, value, target, disabled = false) => `<button class="yt-menu-item" type="button" role="menuitem" data-menu-key="${escapeAttr(key)}" data-menu-nav="${escapeAttr(target)}" ${disabled ? "disabled" : ""}><span>${escapeHtml(label)}</span><span class="yt-menu-val">${escapeHtml(value)} ${disabled ? "" : chevronRight}</span></button>`;
      const radio = (key, label, checked, data, secondary = "") => `<button class="yt-menu-item" type="button" role="menuitemradio" aria-checked="${checked}" data-menu-key="${escapeAttr(key)}" ${data}><span>${escapeHtml(label)}</span><span class="yt-menu-val">${escapeHtml(secondary)}${checked ? " ✓" : ""}</span></button>`;
      const action = (key, label, value, data) => `<button class="yt-menu-item" type="button" role="menuitem" data-menu-key="${escapeAttr(key)}" ${data}><span>${escapeHtml(label)}</span><span class="yt-menu-val">${escapeHtml(value)}</span></button>`;

      if (page === "speed") {
        const chips = SPEED_CHIPS.map((rate) => {
          const sub = rate === 1 ? `<span class="yt-speed-chip-sub">${escapeHtml(tr("yt_speed_normal", "Normal"))}</span>` : "";
          return `<button class="yt-speed-chip" type="button" data-menu-key="chip-${escapeAttr(rate)}" data-speed-chip="${escapeAttr(rate)}" aria-pressed="false"><span>${escapeHtml(Number.isInteger(rate) ? rate.toFixed(1) : String(rate))}</span>${sub}</button>`;
        }).join("");
        return `
          ${header(tr("yt_playback_speed", "Playback speed"))}
          <div class="yt-speed-panel">
            <output class="yt-speed-readout" id="ytSpeedReadout"></output>
            <div class="yt-speed-slider-row">
              <button class="yt-speed-step" type="button" data-menu-key="speed-down" data-speed-step="-1" aria-label="${escapeAttr(tr("yt_speed_decrease", "Decrease playback speed 0.05"))}">\u2212</button>
              <input class="yt-speed-slider" id="ytSpeedSlider" type="range" min="${SPEED_MIN}" max="${SPEED_STEP_MAX}" step="0.05" data-menu-key="speed-slider" aria-label="${escapeAttr(tr("yt_playback_speed", "Playback speed"))}">
              <button class="yt-speed-step" type="button" data-menu-key="speed-up" data-speed-step="1" aria-label="${escapeAttr(tr("yt_speed_increase", "Increase playback speed 0.05"))}">+</button>
            </div>
            <div class="yt-speed-chips">${chips}</div>
          </div>`;
      }

      if (page === "captions") {
        const activeCode = this.captions.enabled ? this.captions.activeLang : null;
        return `
          ${header(tr("yt_subtitles_cc", "Subtitles/CC"))}
          ${radio("cc-off", tr("yt_subtitles_off", "Off"), !this.captions.enabled, 'data-menu-cc="off"')}
          ${this.captions.tracks.map((track, index) => radio(`cc-${index}`, captionTrackLabel(track), activeCode === track.lang_code, `data-menu-cc="${escapeAttr(track.lang_code)}"`)).join("")}
          <div class="yt-menu-separator" role="separator"></div>
          ${nav("caption-size", tr("yt_caption_size", "Font size"), `${this.prefs.captionSize}%`, "caption-size")}`;
      }

      if (page === "caption-size") {
        return `
          ${header(tr("yt_caption_size", "Font size"), "captions")}
          ${CAPTION_SIZES.map((size) => radio(`size-${size}`, `${size}%`, size === this.prefs.captionSize, `data-menu-caption-size="${escapeAttr(size)}"`)).join("")}`;
      }

      if (page === "sleep") {
        const status = this.sleep.status;
        const countdown = Boolean(status?.active) && status.mode !== "end_of_track";
        const remainingMs = Math.max(0, this.getDurationMs() - this.getCurrentPositionMs());
        const videoLeft = remainingMs > 0
          ? tr("yt_sleep_minutes_left", "{minutes} min", { minutes: Math.max(1, Math.ceil(remainingMs / 60000)) })
          : "";
        return `
          ${header(tr("yt_sleep_timer", "Sleep timer"))}
          ${radio("sleep-off", tr("yt_off", "Off"), !status?.active, 'data-menu-sleep="off"')}
          ${SLEEP_MINUTES.map((minutes) => radio(`sleep-${minutes}`, tr("yt_sleep_minutes", "{minutes} minutes", { minutes }), countdown && Number(status.minutes) === minutes, `data-menu-sleep="${escapeAttr(minutes)}"`)).join("")}
          ${radio("sleep-end", tr("yt_sleep_end_of_video", "End of video"), Boolean(status?.active) && status.mode === "end_of_track", 'data-menu-sleep="end"', videoLeft)}`;
      }

      if (page === "quality") {
        const activeFmt = this.stream.activeFormat;
        return `
          ${header(tr("yt_quality", "Quality"))}
          ${QUALITY_OPTIONS.map((q) => {
            const suffix = q === "auto" && activeFmt?.height ? ` (${activeFmt.height}p)` : "";
            return radio(`quality-${q}`, formatQualityLabel(q) + suffix, this.stream.activeQuality === q, `data-menu-quality="${escapeAttr(q)}"`);
          }).join("")}`;
      }

      if (page === "shortcuts") {
        return `
          ${header(tr("yt_keyboard_shortcuts", "Keyboard shortcuts"))}
          ${this.shortcutRows().map(([label, key]) => `<div class="yt-shortcut-row"><span>${escapeHtml(label)}</span><kbd>${escapeHtml(key)}</kbd></div>`).join("")}`;
      }

      const activeFmt = this.stream.activeFormat;
      const qualVal = this.stream.activeQuality === "auto" && activeFmt?.height
        ? `${formatQualityLabel("auto")} (${activeFmt.height}p)`
        : formatQualityLabel(this.stream.activeQuality);
      const activeTrack = this.captions.tracks.find((c) => c.lang_code === this.captions.activeLang);
      const ccVal = !this.captions.tracks.length
        ? tr("yt_subtitles_none", "Unavailable")
        : (this.captions.enabled ? (activeTrack ? captionTrackLabel(activeTrack) : tr("yt_on", "On")) : tr("yt_subtitles_off", "Off"));
      const speedVal = Math.abs(this.chosenRate() - 1) <= 0.001 ? tr("yt_speed_normal", "Normal") : rateText(this.chosenRate());
      const abVal = this.abLoop
        ? `${fmtTime(this.abLoop[0])}-${fmtTime(this.abLoop[1])}`
        : (this.pendingA !== null ? `A ${fmtTime(this.pendingA)}` : tr("yt_ab_off", "Off"));
      const abActionLabel = this.abLoop
        ? tr("yt_ab_clear", "Clear A-B")
        : (this.pendingA !== null ? `${tr("yt_ab_loop", "A-B Loop")} · ${tr("yt_ab_set_b", "Set B")}` : `${tr("yt_ab_loop", "A-B Loop")} · ${tr("yt_ab_set_a", "Set A")}`);
      return `
        <button class="yt-menu-item" type="button" role="menuitemcheckbox" aria-checked="${this.prefs.ambient}" data-menu-key="ambient" data-menu-action="ambient"><span>${escapeHtml(tr("yt_ambient_mode", "Ambient mode"))}</span><span class="yt-menu-switch" aria-hidden="true"></span></button>
        ${nav("captions", tr("yt_subtitles_cc", "Subtitles/CC"), ccVal, "captions", !this.captions.tracks.length)}
        ${nav("sleep", tr("yt_sleep_timer", "Sleep timer"), this.sleepValueLabel(), "sleep")}
        ${nav("speed", tr("yt_playback_speed", "Playback speed"), speedVal, "speed")}
        ${nav("quality", tr("yt_quality", "Quality"), qualVal, "quality")}
        <div class="yt-menu-separator" role="separator"></div>
        ${action("ab", abActionLabel, abVal, 'data-menu-action="ab"')}
        ${this.pendingA !== null ? action("ab-cancel", tr("ab_cancel", "Cancel A"), "", 'data-menu-action="ab-cancel"') : ""}
        ${action("shortcuts", tr("yt_keyboard_shortcuts", "Keyboard shortcuts"), "?", 'data-menu-action="shortcuts"')}`;
    }

    renderSettingsMenu() {
      const menu = this.root?.querySelector("#ytSettingsMenu");
      if (!menu) return;
      if (!this.settingsOpen) {
        menu.classList.add("hidden");
        return;
      }
      const html = this.settingsPageHtml(this.settingsPage);
      if (html !== this.settingsHtml) {
        const focused = menu.contains(document.activeElement) ? document.activeElement.closest?.("[data-menu-key]")?.dataset.menuKey : null;
        this.settingsHtml = html;
        menu.innerHTML = html;
        if (focused) menu.querySelector(`[data-menu-key="${focused}"]`)?.focus();
      }
      menu.classList.remove("hidden");
      if (this.settingsPage === "speed") this.syncSpeedPanel();
    }

    showSettingsPage(page) {
      this.settingsPage = page || "home";
      this.renderSettingsMenu();
      requestAnimationFrame(() => this.root?.querySelector("#ytSettingsMenu button:not(:disabled)")?.focus());
    }

    // One delegated listener for every page, since pages repaint their markup.
    onSettingsMenuClick(e) {
      const item = e.target.closest("[data-menu-nav], [data-menu-action], [data-menu-quality], [data-menu-cc], [data-menu-caption-size], [data-menu-sleep], [data-speed-step], [data-speed-chip]");
      if (!item || item.disabled) return;
      const data = item.dataset;
      if (data.menuNav) {
        this.showSettingsPage(data.menuNav);
      } else if (data.speedStep) {
        this.stepFineSpeed(Number(data.speedStep));
      } else if (data.speedChip) {
        this.setPlaybackRate(Number(data.speedChip));
      } else if (data.menuQuality) {
        this.changeQuality(data.menuQuality);
        this.closeSettingsMenu({ restoreFocus: true });
      } else if (data.menuCc) {
        if (data.menuCc === "off") {
          if (this.captions.enabled) this.toggleCaptions();
        } else {
          this.toggleCaptions(data.menuCc);
        }
        this.closeSettingsMenu({ restoreFocus: true });
      } else if (data.menuCaptionSize) {
        this.setCaptionSize(Number(data.menuCaptionSize));
        this.showSettingsPage("captions");
      } else if (data.menuSleep) {
        const choice = data.menuSleep;
        const payload = choice === "off" ? { mode: "off" }
          : (choice === "end" ? { mode: "end_of_track" } : { mode: "countdown", minutes: Number(choice) });
        this.hooks.setSleepTimer?.(payload);
        this.closeSettingsMenu({ restoreFocus: true });
      } else if (data.menuAction === "ambient") {
        this.updatePrefs({ ambient: !this.prefs.ambient });
        this.syncAmbientMode();
        this.renderSettingsMenu();
      } else if (data.menuAction === "ab") {
        this.cycleAbLoop();
      } else if (data.menuAction === "ab-cancel") {
        this.cancelPendingAbLoop();
      } else if (data.menuAction === "shortcuts") {
        this.openShortcuts();
      }
    }

    // In fullscreen only the player is visible, so the list opens inside it; otherwise app.js's dialog shows it.
    openShortcuts() {
      if (this.isPlayerFullscreen() || !this.hooks.openShortcuts) {
        this.openSettingsMenu("shortcuts");
        return;
      }
      this.closeMenus();
      this.hooks.openShortcuts();
    }

    openContextMenu(clientX, clientY) {
      const frame = this.root?.querySelector("#ytPlayerFrame");
      const menu = this.root?.querySelector("#ytContextMenu");
      if (!frame || !menu || !this.currentVideo) return;
      this.closeSettingsMenu();
      this.closeChaptersPopover();
      this.contextMenuOpen = true;
      const shareable = VIDEO_ID.test(this.currentVideo.id) ? "" : "disabled";
      const item = (action, label, extra = "", attrs = "") => `<button class="yt-menu-item" type="button" role="menuitem" data-ctx-action="${action}" ${attrs}><span>${escapeHtml(label)}</span>${extra}</button>`;
      const key = (text) => `<kbd class="yt-menu-val">${escapeHtml(text)}</kbd>`;

      menu.innerHTML = `
        <button class="yt-menu-item" type="button" role="menuitemcheckbox" aria-checked="${this.loopSingle}" data-ctx-action="loop"><span>${escapeHtml(tr("yt_loop", "Loop"))}</span><span class="yt-menu-switch" aria-hidden="true"></span></button>
        ${item("miniplayer", tr("yt_miniplayer", "Miniplayer"), key("i"))}
        ${item("copy-url", tr("yt_copy_url", "Copy video URL"), "", shareable)}
        ${item("copy-url-time", tr("yt_copy_url_time", "Copy video URL at current time"), "", shareable)}
        ${item("copy-embed", tr("yt_copy_embed", "Copy embed code"), "", shareable)}
        ${item("copy-debug", tr("yt_copy_debug", "Copy debug info"))}
        ${item("stats", tr("yt_stats_for_nerds", "Stats for nerds"))}
        <div class="yt-menu-separator" role="separator"></div>
        ${item("handoff", tr("yt_play_in_music", "Play in Music"), key("Shift+M"))}
        ${item("pip", tr("yt_pip", "Picture-in-picture"))}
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
      requestAnimationFrame(() => menu.querySelector("button")?.focus());
    }

    async onContextMenuClick(e) {
      const btn = e.target.closest("[data-ctx-action]");
      if (!btn || btn.disabled) return;
      const act = btn.dataset.ctxAction;
      const id = this.currentVideo?.id;
      const vId = VIDEO_ID.test(id) ? id : null;
      this.closeContextMenu();
      if (act === "loop") {
        this.toggleLoopSingle();
      } else if (act === "miniplayer") {
        this.toggleMiniplayer();
      } else if (act === "copy-url" && vId) {
        await this.copyShareUrl(`https://youtu.be/${vId}`);
      } else if (act === "copy-url-time" && vId) {
        const sec = Math.max(0, Math.floor(this.getCurrentPositionMs() / 1000));
        await this.copyShareUrl(`https://youtu.be/${vId}?t=${sec}`);
      } else if (act === "copy-embed" && vId) {
        await this.copyShareUrl(`<iframe width="560" height="315" src="https://www.youtube.com/embed/${escapeAttr(vId)}" title="YouTube video player" allow="accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture; web-share" allowfullscreen></iframe>`);
      } else if (act === "copy-debug") {
        await this.copyShareUrl(JSON.stringify(this.playbackDebugInfo(), null, 2));
      } else if (act === "stats") {
        this.toggleStatsForNerds();
      } else if (act === "handoff") {
        this.triggerHandoffToMusic();
      } else if (act === "pip") {
        this.togglePip();
      }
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
      this.closeChaptersPopover({ restoreFocus });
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
        label = "A-B: " + fmtTime(a) + "-" + fmtTime(b);
        this.cancelCountdown();
      }
      const nextRange = this.abLoop;
      this.closeSettingsMenu({ restoreFocus: true });
      this.syncAbLoopUi();
      this.renderScrubMarkers();
      this.showTextBezel(label);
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
      this.showTextBezel(tr("yt_ab_loop", "A-B Loop") + " " + tr("yt_ab_off", "Off"));
    }

    pressSpace(e) {
      if (!e.repeat) this.spacePress.press();
    }

    keyToggleCaptions() {
      this.toggleCaptions();
      if (!this.captions.tracks.length) return;
      const on = this.captions.enabled;
      this.feedback.showBezel({
        icon: svgCaptionsIcon(on),
        label: on ? tr("yt_captions_on_bezel", "Subtitles/closed captions on") : tr("yt_captions_off_bezel", "Subtitles/closed captions off")
      });
    }

    keyNextVideo(e) {
      if (!e.repeat && this.playNextRelated()) this.feedback.showBezel({ icon: svgNextIcon(), label: tr("yt_bezel_next", "Next") });
    }

    keyPreviousVideo(e) {
      if (!e.repeat && this.playPreviousVideo()) this.feedback.showBezel({ icon: svgPreviousIcon(), label: tr("yt_bezel_previous", "Previous") });
    }

    keyToggleLoop() {
      this.toggleLoopSingle();
      this.showTextBezel(this.loopSingle ? tr("yt_loop_on", "Loop On") : tr("yt_loop_off", "Loop Off"));
    }

    // `?` opens app.js's shortcuts dialog, except in fullscreen where only the player is on screen.
    keyShortcuts() {
      if (!this.isPlayerFullscreen()) return false;
      if (this.settingsOpen && this.settingsPage === "shortcuts") this.closeSettingsMenu({ restoreFocus: true });
      else this.openSettingsMenu("shortcuts");
      return true;
    }

    // Ctrl+arrows on Windows and Linux, Option+arrows on macOS (where Ctrl+arrows switch spaces).
    keyChapter(e, direction) {
      if ((IS_MAC ? !e.altKey : !e.ctrlKey) || !this.currentVideo.chapters?.length) return false;
      return this.jumpChapter(direction);
    }

    keyTalk(e) {
      if (!e.repeat) this.toggleTalkTranslate();
    }

    // `/` goes to the search box, as on YouTube. In fullscreen only the player is on screen, so it does nothing.
    focusSearch() {
      const input = this.root?.querySelector("#ytSearchInput");
      if (!input || this.isPlayerFullscreen()) return false;
      input.focus();
      return true;
    }

    // app.js routes every player key here after its own global shortcuts; Escape and the Space keyup
    // have document listeners of their own (see bindApiEventsOnce).
    handleMediaKey(e) {
      if (!e?.key || e.isComposing || e.keyCode === 229 || isTextEntry(document.activeElement)) return false;
      const chord = keyChord(e);
      const miniplayerKey = chord === "i" && this.cornerMiniActive;
      if (!miniplayerKey && (this.activeTab !== "cinema" || !this.currentVideo)) return false;
      const action = PLAYER_KEYS.get(chord) || (/^[0-9]$/.test(chord) ? (player) => player.seekToTenth(Number(chord)) : null);
      if (!action || action(this, e) === false) return false;
      e.preventDefault();
      this.wakePlayerControls();
      return true;
    }

    renderShell() {
      if (!this.root) return;
      const existing = this.root.querySelector(".yt-axis");
      if (existing) {
        this.refreshShellI18n();
        return;
      }

      const searchLabel = tr("yt_search_placeholder", "Search YouTube videos or paste URL...");
      this.resetHudCache();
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
      this.resetHudCache();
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
          this.resetHudCache();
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
      const settingsLabel = tr("yt_settings", "Settings");
      const statsTitle = tr("yt_stats_for_nerds", "Stats for nerds");
      const closeLabel = tr("ai_close_title", "Close");
      container.innerHTML = `
        <div class="yt-cinema-grid ${this.drawerOpen ? "" : "drawer-collapsed"} ${this.theater ? "theater" : ""} ${this.talkTranslate.open ? "talk-open" : ""}">
          <div class="yt-stage-card ${this.theater ? "theater" : ""}">
            <div class="yt-player-shell">
            <div class="yt-ambient hidden" id="ytAmbient" aria-hidden="true">
              <canvas class="yt-glow-canvas" id="ytGlowCanvas" width="32" height="18"></canvas>
            </div>
            <div class="yt-player-frame ${this.theater ? "theater" : ""}" id="ytPlayerFrame">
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

              <div class="yt-bezel" id="ytBezel" role="status">
                <div class="yt-bezel-circle hidden" id="ytBezelCircle" aria-hidden="true"></div>
                <div class="yt-bezel-text hidden" id="ytBezelText" aria-hidden="true"></div>
                <span class="sr-only" id="ytBezelLabel"></span>
              </div>
              <div class="yt-seek-overlay hidden" id="ytSeekOverlay" data-side="forward" aria-hidden="true">
                <span class="yt-seek-arrows"><span></span><span></span><span></span></span>
                <span class="yt-seek-text" id="ytSeekText"></span>
              </div>
              <div class="yt-speedmaster hidden" id="ytSpeedmasterPill" role="status">
                <span class="yt-speedmaster-label">2x</span>
                <span class="yt-speedmaster-icon">${svgFastForwardIcon()}</span>
              </div>

              <div class="yt-stats-overlay hidden" id="ytStatsOverlay" role="region" aria-label="${escapeAttr(statsTitle)}">
                <div class="yt-stats-head">
                  <span id="ytStatsTitle">${escapeHtml(statsTitle)}</span>
                  <button class="yt-stats-close" id="ytStatsCloseBtn" type="button" aria-label="${escapeAttr(closeLabel)}" title="${escapeAttr(closeLabel)}">
                    ${svgCloseIcon()}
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

              <div class="yt-autonav-overlay hidden" id="ytAutonavOverlay" role="region" aria-label="${escapeAttr(tr("yt_up_next", "Up next"))}"></div>
              <div class="yt-more-videos hidden" id="ytMoreVideos" role="region" aria-label="${escapeAttr(tr("yt_more_videos", "More videos"))}"></div>
              <div class="yt-settings-menu hidden" id="ytSettingsMenu" role="menu" aria-label="${escapeAttr(settingsLabel)}"></div>
              <div class="yt-context-menu hidden" id="ytContextMenu" role="menu" aria-label="${escapeAttr(contextMenuLabel())}"></div>
              <div class="yt-chapters-popover hidden" id="ytChaptersPopover" role="region" aria-label="${escapeAttr(tr("yt_chapters", "Chapters"))}"></div>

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
                  <div class="yt-controls-group yt-controls-left">
                    <button class="yt-ctrl-btn" id="ytPlayPauseBtn" type="button"></button>
                    <button class="yt-ctrl-btn" id="ytNextBtn" type="button">${svgNextIcon()}</button>
                    <div class="yt-vol-group" id="ytVolumeGroup">
                      <button class="yt-ctrl-btn" id="ytMuteBtn" type="button"></button>
                      <input class="vol-slider yt-vol-slider" id="ytVolumeSlider" type="range" min="0" max="100" value="85" aria-label="Video Volume">
                    </div>
                    <button class="yt-time-display mono" id="ytTimeDisplay" type="button">0:00 / 0:00</button>
                    <div class="yt-controls-extras" id="ytControlsExtras">
                      <button class="yt-status-chip hidden" id="ytRatePill" type="button"></button>
                      <button class="yt-status-chip hidden" id="ytAbPill" type="button"></button>
                      <button class="yt-current-chapter truncate hidden" id="ytCurrentChapter" type="button" aria-controls="ytChaptersPopover" aria-expanded="false"></button>
                    </div>
                  </div>

                  <div class="yt-controls-group yt-controls-right">
                    <button class="yt-ctrl-btn" id="ytAutoplayBtn" type="button" aria-pressed="false">
                      <svg class="yt-autoplay-icon" width="26" height="16" viewBox="0 0 26 16" aria-hidden="true"><rect x="1" y="3" width="24" height="10" rx="5" fill="currentColor" opacity=".45"/><circle class="yt-autoplay-thumb" cx="8" cy="8" r="6.5" fill="currentColor"/><path class="yt-autoplay-mark" d="M6.5 5v6m3-6v6" stroke="var(--yt-autoplay-ink, #101218)" stroke-width="1.3" stroke-linecap="round"/><path class="yt-autoplay-play-mark" d="m17 5 4 3-4 3z" fill="var(--yt-autoplay-ink, #101218)"/></svg>
                    </button>
                    <button class="yt-ctrl-btn yt-cc-btn" id="ytCcBtn" type="button" aria-pressed="false">${svgCaptionsIcon(true)}</button>
                    <button class="yt-ctrl-btn yt-settings-btn" id="ytSettingsBtn" type="button" aria-haspopup="menu" aria-expanded="false">
                      <svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l-.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51h.01a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>
                      <span class="yt-settings-badge hidden" id="ytSettingsBadge"></span>
                    </button>
                    <button class="yt-ctrl-btn" id="ytMiniplayerBtn" type="button">${svgMiniplayerIcon()}</button>
                    <button class="yt-ctrl-btn" id="ytTheaterBtn" type="button" aria-pressed="${this.theater}">
                      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" aria-hidden="true"><rect x="3" y="6" width="18" height="12" rx="1.5"/></svg>
                    </button>
                    <button class="yt-ctrl-btn" id="ytFullscreenBtn" type="button"></button>
                  </div>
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

      this.resetHudCache();
      this.videoElRef = container.querySelector("#ytVideoEl");
      this.bindCinemaEvents();
      this.syncControlLabels();
      this.syncPlayPauseUi();
      this.syncVolumeUi();
      this.syncTheaterUi();
      this.syncFullscreenUi();
      this.syncRateUi();
      this.syncCaptionSize();
      this.syncAutoplayUi();
      this.syncAmbientMode();
    }

    // Tooltips name the control and its key, as YouTube's do (Full screen (F)).
    syncControlLabels() {
      const label = (id, text) => {
        const button = this.root?.querySelector(`#${id}`);
        if (!button) return;
        button.title = text;
        button.setAttribute("aria-label", text);
      };
      label("ytNextBtn", tr("yt_next_video", "Next (Shift+N)"));
      label("ytCcBtn", tr("yt_subtitles_key", "Subtitles/closed captions (C)"));
      label("ytSettingsBtn", tr("yt_settings", "Settings"));
      label("ytMiniplayerBtn", tr("yt_miniplayer_key", "Miniplayer (I)"));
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
        if (this.videoMeta?.like_count_text) metaParts.push(`${svgHeartIcon()} ${escapeHtml(this.videoMeta.like_count_text)}`);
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
      this.syncControlLabels();
      const statsTitle = this.root.querySelector("#ytStatsTitle");
      if (statsTitle) statsTitle.textContent = tr("yt_stats_for_nerds", "Stats for nerds");
      const retryBtn = this.root.querySelector("#ytRetryBtn");
      if (retryBtn) retryBtn.textContent = tr("yt_retry", "Retry Video");
      const loadLbl = this.root.querySelector("#ytLoadingLabel");
      if (loadLbl) loadLbl.textContent = this.recovery.label || tr("yt_buffering", "Buffering stream...");
      this.root.querySelector("#ytContextMenu")?.setAttribute("aria-label", contextMenuLabel());
      this.root.querySelector("#ytChaptersPopover")?.setAttribute("aria-label", tr("yt_chapters", "Chapters"));
      this.root.querySelector("#ytAutonavOverlay")?.setAttribute("aria-label", tr("yt_up_next", "Up next"));
      this.root.querySelector("#ytMoreVideos")?.setAttribute("aria-label", tr("yt_more_videos", "More videos"));
      this.syncNextPick();

      const drawerRel = this.root.querySelector('[data-drawer="related"]');
      const drawerCmt = this.root.querySelector('[data-drawer="comments"]');
      const drawerInfo = this.root.querySelector('[data-drawer="info"]');
      if (drawerRel) drawerRel.textContent = tr("yt_related", "Related Videos");
      if (drawerCmt) drawerCmt.textContent = tr("yt_comments", "Comments");
      if (drawerInfo) drawerInfo.textContent = tr("yt_transcript", "Description & Chapters");

      const rail = this.root.querySelector("#ytChapterRail");
      const chapters = Array.isArray(v.chapters) ? v.chapters : [];
      this._hudCache.railIdx = null;
      this._hudCache.railCount = -1;
      this._hudCache.chapterTitle = null;
      this._hudCache.chapterAria = null;
      this._hudCache.chapterHidden = null;
      if (rail) {
        if (!chapters.length) {
          rail.classList.add("hidden");
          rail.innerHTML = "";
        } else {
          rail.classList.remove("hidden");
          rail.innerHTML = chapters.map((ch, idx) => `
            <button class="chapter-pill" data-ch-idx="${escapeAttr(idx)}" data-ch-ms="${escapeAttr(ch.start_ms)}" type="button">
              <span class="mono" style="color:var(--accent-luminous)">${escapeHtml(fmtTime(ch.start_ms))}</span>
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
      this.syncAutoplayUi();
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
      if (playing) this.hasPlayed = true;
      if (btn) {
        const ended = Boolean(this.endScreen);
        const label = ended ? tr("yt_replay", "Replay")
          : (playing ? tr("yt_pause_key", "Pause (K)") : tr("yt_play_key", "Play (K)"));
        btn.innerHTML = ended ? svgReplayIcon() : (playing ? svgPauseIcon() : svgPlayIcon());
        btn.title = label;
        btn.setAttribute("aria-label", label);
      }
      this.syncControlsAutoHide();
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
      const lbl = this.theater ? tr("yt_default_view_key", "Default view (T)") : tr("yt_theater_key", "Theater mode (T)");
      btn.title = lbl;
      btn.setAttribute("aria-label", lbl);
    }

    syncFullscreenUi(active = this.isPlayerFullscreen()) {
      const btn = this.root?.querySelector("#ytFullscreenBtn");
      if (!btn) return;
      btn.classList.toggle("active", active);
      btn.innerHTML = svgFullscreenIcon(active);
      const lbl = active ? tr("yt_exit_fullscreen_key", "Exit full screen (F)") : tr("yt_fullscreen_key", "Full screen (F)");
      btn.title = lbl;
      btn.setAttribute("aria-label", lbl);
    }

    syncRateUi() {
      const pill = this.root?.querySelector("#ytRatePill");
      if (pill) {
        const isNormal = Math.abs(this.playbackRate - 1.0) <= 0.001;
        pill.classList.toggle("hidden", isNormal);
        if (!isNormal) {
          const text = `${rateText(this.playbackRate)}x`;
          pill.textContent = text;
          const lbl = `${tr("yt_playback_speed", "Playback speed")} ${text}`;
          pill.title = lbl;
          pill.setAttribute("aria-label", lbl);
        }
      }
      this.renderSettingsMenuIfOpen();
    }

    syncVolumeUi({ force = false } = {}) {
      const slider = this.root?.querySelector("#ytVolumeSlider");
      const muteBtn = this.root?.querySelector("#ytMuteBtn");
      const effVol = this.volumeState.muted ? 0 : Math.round((this.volumeState.volume ?? 0.85) * 100);
      if (slider && (force || document.activeElement !== slider)) {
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
          badge.textContent = `${rateText(this.playbackRate)}x`;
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

      // A chip or the chapter title that does not fit the bar drops to its clipped second row. There it leaves the
      // tab order and the accessibility tree, until the row has room for it again.
      const extras = this.root.querySelector("#ytControlsExtras");
      if (extras && typeof IntersectionObserver === "function") {
        const fit = new IntersectionObserver((entries) => {
          for (const entry of entries) entry.target.inert = entry.intersectionRatio < 0.99;
        }, { root: extras, threshold: [0, 0.99] });
        for (const item of extras.children) fit.observe(item);
      }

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
        frame.addEventListener("pointerdown", (e) => this.onFramePointerDown(e));
        frame.addEventListener("focusin", () => this.wakePlayerControls());
        // Leaving the player hides its controls at once.
        frame.addEventListener("mouseleave", () => {
          this.pointerInControls = false;
          clearTimeout(this.idleTimer);
          this.idleTimer = null;
          if (this.controlsMayHide()) this.setControlsHidden(true);
        });
        frame.addEventListener("click", (e) => this.onFrameClick(e));
        frame.addEventListener("dblclick", (e) => this.onFrameDoubleClick(e));
        frame.addEventListener("contextmenu", (e) => this.onFrameContextMenu(e));
        frame.addEventListener("wheel", (e) => this.onFrameWheel(e), { passive: false });
      }
      this.root.querySelector("#ytMoreVideos")?.addEventListener("click", (e) => {
        const tile = e.target.closest("[data-more-video]");
        if (!tile) return;
        const id = tile.dataset.moreVideo;
        this.loadVideoById(id, null, { videoHint: this.related.find((video) => video.id === id) || null });
      });

      this.root.querySelector("#ytSettingsMenu")?.addEventListener("click", (e) => this.onSettingsMenuClick(e));
      this.root.querySelector("#ytSettingsMenu")?.addEventListener("input", (e) => {
        if (e.target.id === "ytSpeedSlider") this.setPlaybackRate(e.target.value);
      });
      this.root.querySelector("#ytContextMenu")?.addEventListener("click", (e) => this.onContextMenuClick(e));

      this.root.querySelector("#ytRetryBtn")?.addEventListener("click", () => {
        if (!this.currentVideo) return;
        STREAM_CATALOG_CACHE.delete(this.currentVideo.id);
        const pos = this.getCurrentPositionMs();
        this.loadVideoById(this.currentVideo.id, pos, { notifyBackend: true, videoHint: this.currentVideo });
      });

      this.root.querySelector("#ytPlayPauseBtn")?.addEventListener("click", () => {
        this.togglePlayPause();
        this.wakePlayerControls();
      });
      this.root.querySelector("#ytNextBtn")?.addEventListener("click", () => this.playNextRelated());
      this.root.querySelector("#ytAutoplayBtn")?.addEventListener("click", () => this.setAutoplay(!this.prefs.autoplay));
      this.root.querySelector("#ytTimeDisplay")?.addEventListener("click", () => {
        if (this.isLive()) return;
        this.timeRemaining = !this.timeRemaining;
        this.updateTimelineHud();
      });
      this.root.querySelector("#ytCurrentChapter")?.addEventListener("click", () => {
        if (this.chaptersOpen) this.closeChaptersPopover({ restoreFocus: true });
        else this.openChaptersPopover();
      });
      this.root.querySelector("#ytMuteBtn")?.addEventListener("click", () => this.toggleMute());
      this.root.querySelector("#ytVolumeSlider")?.addEventListener("input", (e) => {
        this.setVolume(Number(e.target.value) / 100);
      });
      this.root.querySelector("#ytVolumeGroup")?.addEventListener("wheel", (e) => this.onVolumeWheel(e), { passive: false });
      this.root.querySelector("#ytPlayerControls")?.addEventListener("pointerdown", () => {
        this.controlsPointerDown = true;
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
            const scrubPct = `${ratio * 100}%`;
            const scrubTime = `${fmtTime(targetMs)} / ${fmtTime(dur)}`;
            if (this._hudCache.progressPct !== scrubPct) {
              this._hudCache.progressPct = scrubPct;
              if (fill) fill.style.width = scrubPct;
              if (thumb) thumb.style.left = scrubPct;
            }
            if (timeEl && this._hudCache.timeText !== scrubTime) {
              this._hudCache.timeText = scrubTime;
              timeEl.textContent = scrubTime;
            }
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
          this._hudCache.progressPct = null;
          this._hudCache.timeText = null;
          this._hudCache.ariaNow = null;
          this._hudCache.ariaText = null;
          const dur = this.getDurationMs();
          if (dur > 0) this.seekToMs(computeRatio(e.clientX) * dur);
          else this.updateTimelineHud();
          this.wakePlayerControls();
        };
        scrubber.addEventListener("pointerup", commitScrub);
        scrubber.addEventListener("pointercancel", commitScrub);
        scrubber.addEventListener("pointerleave", () => hoverTip && hoverTip.classList.add("hidden"));
        scrubber.addEventListener("keydown", (e) => {
          if (e.isComposing || e.keyCode === 229) return;
          const key = e.key;
          if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(key)) return;
          if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
          e.preventDefault();
          e.stopPropagation();
          if (key === "ArrowLeft" || key === "ArrowRight") this.keySeek(key === "ArrowLeft" ? -5 : 5);
          else if (key === "Home") this.seekToMs(0);
          else this.seekToEnd();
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
      this.root.querySelector("#ytMiniplayerBtn")?.addEventListener("click", () => this.toggleMiniplayer());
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
        this.lastGlowFrame = -1;
        this.maybeAutoplayVideo(videoEl);
        this.syncAmbientMode();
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
        this.syncAmbientMode();
        this.syncCompanionAudioState(videoEl);
        this.syncBufferingOverlay(videoEl);
      });
      on("seeked", () => {
        this.lastGlowFrame = -1;
        this.syncAmbientMode();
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
        this.clearEndScreen();
        this.stream.pendingAutoplay = true;
        this.syncPlayPauseUi();
        this.ensureAudioTap();
        this.syncAmbientMode();
        this.syncCompanionAudioState(videoEl);
      });
      on("pause", () => {
        this.clearStallWatchdog(videoEl);
        this.syncPlayPauseUi();
        this.stopAudioTap();
        this.syncAmbientMode();
        this.syncCompanionAudioState(videoEl);
        this.syncBufferingOverlay(videoEl);
        this.saveCurrentProgress(true);
      });
      on("ended", () => {
        this.syncAmbientMode();
        this.onPlaybackComplete("element");
      });
      on("error", () => this.handleVideoLoadError(videoEl));
    }

    maybeAutoplayVideo(videoEl) {
      if (this.deactivated || !this.isCurrentMedia(videoEl) || this.stream.audioOnly || this.recovery.retryTimer !== null ||
          !this.stream.pendingAutoplay || !videoEl.paused || videoEl.readyState < 2) return;
      if (this.isSyncedNative() && !this.nativeElementShouldRun()) return;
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

    // Autoplay's pick: the first related video that is neither this one nor already watched (this session's
    // history or saved progress). With everything watched there is no pick, so nothing watched plays again.
    nextVideoHint() {
      const watched = new Set([...this.watchHistoryStack.map((video) => video.id), ...this.progressMap.keys()]);
      return this.filterShorts(this.related).find((video) => video?.id && video.id !== this.currentVideo?.id && !watched.has(video.id)) || null;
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
            ${escapeHtml(this.homeLoadingMore ? tr("yt_loading_more", "Loading more...") : tr("yt_load_more", "Load more"))}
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
      this.setTab("channel");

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
        if (this.currentVideo) {
          this.renderDrawerBody();
          this.syncNextPick();
        }
        if (this.activeTab !== "cinema") this.renderActiveTab();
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
      this.setTab("search");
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
        btn.textContent = tr("yt_loading_more", "Loading more...");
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
      if (this._hudCache.bufEl !== bufEl) {
        this._hudCache.bufEl = bufEl;
        this._hudCache.bufWidth = null;
      }
      if (RYTM.api.previewMode || !videoEl || !videoEl.buffered || !videoEl.buffered.length) {
        const nextWidth = RYTM.api.previewMode ? "100%" : "0%";
        if (this._hudCache.bufWidth !== nextWidth) {
          this._hudCache.bufWidth = nextWidth;
          bufEl.style.width = nextWidth;
        }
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
      const nextWidth = `${Math.max(0, Math.min(100, (bufEnd / durSec) * 100))}%`;
      if (this._hudCache.bufWidth !== nextWidth) {
        this._hudCache.bufWidth = nextWidth;
        bufEl.style.width = nextWidth;
      }
    }

    updateTimelineHud() {
      const v = this.currentVideo;
      if (!v) return;
      const scrubber = this.root?.querySelector("#ytScrubber") || null;
      if (scrubber !== this._hudCache.scrubberEl) {
        this.resetHudCache();
        this._hudCache.scrubberEl = scrubber;
      }
      const cache = this._hudCache;
      const posMs = this.getCurrentPositionMs();
      const dur = this.getDurationMs() || 1;
      const pct = Math.max(0, Math.min(100, (posMs / dur) * 100));
      const curTimeStr = fmtTime(posMs);
      const durTimeStr = fmtTime(dur);

      if (!this.scrubbing) {
        const pctStr = `${pct}%`;
        if (cache.progressPct !== pctStr) {
          const fill = this.root?.querySelector("#ytScrubFill");
          const thumb = this.root?.querySelector("#ytScrubThumb");
          if (fill) fill.style.width = pctStr;
          if (thumb) thumb.style.left = pctStr;
          if (fill || thumb) cache.progressPct = pctStr;
        }
        if (scrubber) {
          const ariaNow = String(Math.round(pct));
          const ariaText = `${curTimeStr} / ${durTimeStr}`;
          if (cache.ariaNow !== ariaNow) {
            cache.ariaNow = ariaNow;
            scrubber.setAttribute("aria-valuenow", ariaNow);
          }
          if (cache.ariaText !== ariaText) {
            cache.ariaText = ariaText;
            scrubber.setAttribute("aria-valuetext", ariaText);
          }
        }
        // Clicking the time toggles elapsed and remaining ("-49:43 / 1:00:06"), as on YouTube.
        const shown = this.timeRemaining && !this.isLive() ? `-${fmtTime(Math.max(0, dur - posMs))}` : curTimeStr;
        const timeText = `${shown} / ${durTimeStr}`;
        if (cache.timeText !== timeText) {
          const timeEl = this.root?.querySelector("#ytTimeDisplay");
          if (timeEl) {
            timeEl.textContent = timeText;
            cache.timeText = timeText;
          }
        }
      }

      if (cache.stampText !== curTimeStr) {
        const stampEl = this.root?.querySelector("#ytHandoffStamp");
        if (stampEl) {
          stampEl.textContent = curTimeStr;
          cache.stampText = curTimeStr;
        }
      }

      const chapters = v.chapters || [];
      const activeIdx = chapters.length ? this.activeChapterIndex(posMs) : -1;
      const chBadge = this.root?.querySelector("#ytCurrentChapter");
      if (chBadge) {
        const label = tr("yt_chapters", "Chapters");
        const title = chapters[activeIdx]?.title || label;
        const ariaLabel = `${label} · ${title}`;
        const isHidden = !chapters.length;
        if (cache.chapterTitle !== title) {
          cache.chapterTitle = title;
          if (chBadge.textContent !== title) chBadge.textContent = title;
          chBadge.title = title;
        }
        if (cache.chapterAria !== ariaLabel) {
          cache.chapterAria = ariaLabel;
          chBadge.setAttribute("aria-label", ariaLabel);
        }
        if (cache.chapterHidden !== isHidden) {
          cache.chapterHidden = isHidden;
          chBadge.classList.toggle("hidden", isHidden);
        }
      }
      if (cache.railIdx !== activeIdx || cache.railCount !== chapters.length) {
        const pills = this.root?.querySelectorAll("#ytChapterRail .chapter-pill");
        if (pills) {
          pills.forEach((pill, i) => {
            pill.classList.toggle("active", i === activeIdx);
          });
          cache.railIdx = activeIdx;
          cache.railCount = chapters.length;
        }
      }
      if (this.chaptersOpen && cache.popoverIdx !== activeIdx) {
        const popBtns = this.root?.querySelectorAll("#ytChaptersPopover [data-yt-chapter]");
        if (popBtns) {
          popBtns.forEach((button, index) => {
            button.setAttribute("aria-current", String(index === activeIdx));
          });
          cache.popoverIdx = activeIdx;
        }
      } else if (!this.chaptersOpen) {
        cache.popoverIdx = null;
      }

      this.renderCaptionCue(posMs);
      this.saveCurrentProgress(false);
    }

    isDarkTheme() {
      const meta = RYTM.themes?.getMeta?.(document.documentElement?.getAttribute?.("data-theme"));
      return meta ? meta.isDark !== false : true;
    }

    // A soft glow sampled from the video, drawn only in the band around the player (never behind the
    // title or buttons), on dark themes, and not at all under reduced motion.
    syncAmbientMode() {
      const ambient = this.root?.querySelector("#ytAmbient");
      const canvas = ambient?.querySelector("#ytGlowCanvas");
      const active = Boolean(canvas && this.axisActive && this.activeTab === "cinema" && this.prefs.ambient &&
        !this.cornerMiniActive && !this.reducedMotion?.matches && this.isDarkTheme());
      ambient?.classList.toggle("hidden", !active);
      if (!active) {
        if (this.glowRaf !== null) {
          cancelAnimationFrame(this.glowRaf);
          this.glowRaf = null;
        }
        return;
      }
      if (document.hidden) {
        if (this.glowRaf !== null) {
          cancelAnimationFrame(this.glowRaf);
          this.glowRaf = null;
        }
        return;
      }
      const videoEl = this.getVideoEl();
      const playing = Boolean(videoEl && !videoEl.paused && !videoEl.ended);
      const needsStaticSample = Boolean(
        videoEl
        && (videoEl.paused || videoEl.ended)
        && videoEl.readyState >= 2
        && videoEl.videoWidth > 0
        && videoEl.currentTime !== this.lastGlowFrame
      );
      if (playing || needsStaticSample) {
        if (this.glowRaf === null) this.startGlowLoop(canvas);
      } else if (this.glowRaf !== null) {
        cancelAnimationFrame(this.glowRaf);
        this.glowRaf = null;
      }
    }

    startGlowLoop(canvas) {
      const ctx = canvas.getContext("2d");
      const step = (ts) => {
        this.glowRaf = null;
        const videoEl = this.getVideoEl();
        const halted = !videoEl || videoEl.paused || videoEl.ended;
        if (ctx && !document.hidden && (halted || ts - this.lastGlowAt >= 120)) {
          this.lastGlowAt = ts;
          if (videoEl && videoEl.readyState >= 2 && videoEl.videoWidth && videoEl.currentTime !== this.lastGlowFrame) {
            this.lastGlowFrame = videoEl.currentTime;
            try {
              ctx.globalAlpha = 0.35;
              ctx.drawImage(videoEl, 0, 0, canvas.width, canvas.height);
              ctx.globalAlpha = 1;
            } catch (_) {}
          }
        }
        if (!halted) {
          this.glowRaf = requestAnimationFrame(step);
        }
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
            <button class="yt-talk-close" id="ytTalkCloseBtn" type="button" aria-label="Close">${svgCloseIcon()}</button>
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

  // Thumbnails from the server land in src attributes; only web and inline image URLs get through.
  function safeImageUrl(url) {
    return /^(https?:\/\/|data:image\/(?:png|jpeg|webp|gif|svg\+xml)[;,])/i.test(url || "") ? url : "";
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
