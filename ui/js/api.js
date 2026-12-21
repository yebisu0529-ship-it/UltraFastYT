(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  function svgArt(c1, c2, label) {
    const svg = `<svg xmlns='http://www.w3.org/2000/svg' width='320' height='320' viewBox='0 0 320 320'>
      <defs>
        <linearGradient id='g' x1='0' y1='0' x2='1' y2='1'>
          <stop offset='0%' stop-color='${c1}'/>
          <stop offset='100%' stop-color='${c2}'/>
        </linearGradient>
        <radialGradient id='r' cx='30%' cy='25%' r='65%'>
          <stop offset='0%' stop-color='rgba(255,255,255,0.28)'/>
          <stop offset='100%' stop-color='rgba(0,0,0,0)'/>
        </radialGradient>
      </defs>
      <rect width='320' height='320' fill='url(#g)'/>
      <rect width='320' height='320' fill='url(#r)'/>
      <circle cx='160' cy='160' r='96' fill='none' stroke='rgba(255,255,255,0.16)' stroke-width='1.5'/>
      <circle cx='160' cy='160' r='34' fill='rgba(0,0,0,0.28)' stroke='rgba(255,255,255,0.24)'/>
      <text x='22' y='294' fill='rgba(255,255,255,0.78)' font-family='monospace' font-size='14' letter-spacing='2'>${label}</text>
    </svg>`;
    return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
  }

  function previewChordChart(durationMs) {
    const barMs = 3200;
    const downbeats = [];
    for (let ms = 0; ms < durationMs; ms += barMs) downbeats.push(ms);
    const progression = [["E♭M7"], ["Fm7"], ["B♭7"], ["E♭M7"], ["Cm7"], ["F7"], ["Fm7", "B♭7"], ["B♭7sus4", "B♭7", "E♭/G"]];
    const chords = downbeats.flatMap((start, bar) => {
      const names = progression[bar % progression.length];
      const step = Math.floor(barMs / names.length);
      return names.map((label, i) => ({ start_ms: start + i * step, end_ms: start + (i + 1) * step, label }));
    });
    const scale = [63, 65, 67, 70, 72];
    const melody = downbeats.flatMap((start, bar) => [0, 800, 1600, 2400].map((offset, beat) => (
      { start_ms: start + offset, end_ms: start + offset + 560, pitch: scale[(bar * 3 + beat) % scale.length] }
    )));
    const plan = [["intro", 4], ["verse", 8], ["prechorus", 4], ["chorus", 8], ["interlude", 4], ["chorus", 8], ["outro", 4]];
    const sections = [];
    for (let bar = 0, part = 0; bar < downbeats.length; bar += plan[part % plan.length][1], part++) {
      const [label, bars] = plan[part % plan.length];
      sections.push({ label, start_ms: downbeats[bar], end_ms: Math.min(durationMs, downbeats[bar] + bars * barMs) });
    }
    return {
      version: 1,
      duration_ms: durationMs,
      bpm: 75,
      key_label: "E♭ major",
      meter_label: "4/4",
      downbeats_ms: downbeats,
      chords: chords.filter((chord) => chord.start_ms < durationMs),
      melody: melody.filter((note) => note.end_ms <= durationMs),
      sections
    };
  }

  function makePreviewState() {
    const tracks = [
      {
        id: "rytm_01_shibuya",
        title: "Midnight Shibuya (Modal Tape)",
        artist: "Nujabes & Uyama Hiroto",
        artist_id: "ar_nujabes",
        album: "Modal Soul Sessions",
        album_id: "al_modal",
        duration_ms: 258000,
        thumbnail_url: svgArt("#4b32b8", "#e59a50", "MODAL SOUL"),
        is_explicit: false,
        is_liked: true,
        is_cached: true,
        source: "youtube_music"
      },
      {
        id: "rytm_02_kyoto",
        title: "Kyoto Rain on Cedar",
        artist: "Haruka Nakamura",
        artist_id: "ar_haruka",
        album: "Still Life",
        album_id: "al_still",
        duration_ms: 234000,
        thumbnail_url: svgArt("#14697c", "#47d4a5", "STILL LIFE"),
        is_explicit: false,
        is_liked: true,
        is_cached: true,
        source: "youtube_music"
      },
      {
        id: "rytm_03_crimson",
        title: "Yume Utsutsu (Acoustic Cut)",
        artist: "Lamp",
        artist_id: "ar_lamp",
        album: "For Lovers",
        album_id: "al_lovers",
        duration_ms: 291000,
        thumbnail_url: svgArt("#b8352c", "#f19357", "FOR LOVERS"),
        is_explicit: false,
        is_liked: false,
        is_cached: false,
        source: "youtube_music"
      },
      {
        id: "rytm_04_nocturne",
        title: "Aqua — Piano Solo 2026",
        artist: "Ryuichi Sakamoto",
        artist_id: "ar_sakamoto",
        album: "Playing the Piano",
        album_id: "al_aqua",
        duration_ms: 267000,
        thumbnail_url: svgArt("#23478f", "#7eb7eb", "NOCTURNE"),
        is_explicit: false,
        is_liked: true,
        is_cached: true,
        source: "youtube_music"
      },
      {
        id: "rytm_05_tokyo",
        title: "Plastic Love (Studio Remaster)",
        artist: "Mariya Takeuchi",
        artist_id: "ar_mariya",
        album: "Variety",
        album_id: "al_variety",
        duration_ms: 294000,
        thumbnail_url: svgArt("#7a277d", "#e36488", "CITY POP"),
        is_explicit: false,
        is_liked: false,
        is_cached: false,
        source: "youtube_music"
      },
      {
        id: "rytm_06_drift",
        title: "Aruarian Dance",
        artist: "Nujabes",
        artist_id: "ar_nujabes",
        album: "Samurai Champloo Music Record",
        album_id: "al_champloo",
        duration_ms: 250000,
        thumbnail_url: svgArt("#314a3e", "#c9a857", "CHAMPLOO"),
        is_explicit: false,
        is_liked: true,
        is_cached: true,
        source: "youtube_music"
      }
    ];

    const videos = [
      {
        id: "rytm_01_shibuya",
        title: "Midnight Shibuya — Live Analog Vinyl Set (4K 60fps)",
        channel: "UltraFastYT Studio",
        channel_id: "ch_ultrafast",
        channel_avatar: svgArt("#4b32b8", "#e59a50", "UF"),
        duration_ms: 258000,
        view_count_text: "1.4M views",
        published_text: "2 weeks ago",
        like_count_text: "42K",
        subscriber_count_text: "180K",
        is_live: false,
        thumbnail_url: svgArt("#37228a", "#d9843b", "4K CINEMA"),
        description: "Live studio session recorded direct to two-track tape in Shibuya. Switch to Music Axis (Shift+M) or Cinema (V) to keep your playback position and listen with native Rust DSP (M toggles mute).",
        is_short: false,
        chapters: [
          { title: "00:00 Warmup & Tape Hiss", start_ms: 0, end_ms: 38000, thumbnail_url: null },
          { title: "00:38 Rhodes Intro", start_ms: 38000, end_ms: 96000, thumbnail_url: null },
          { title: "01:36 Saxophone Solo", start_ms: 96000, end_ms: 174000, thumbnail_url: null },
          { title: "02:54 Late Night Outro", start_ms: 174000, end_ms: 258000, thumbnail_url: null }
        ]
      },
      {
        id: "yt_rust_dsp_02",
        title: "Building a 34 MB Native Rust Audio Client (cpal + symphonia)",
        channel: "Systems Audio Tokyo",
        channel_id: "ch_sysaudio",
        channel_avatar: svgArt("#14697c", "#47d4a5", "SA"),
        duration_ms: 742000,
        view_count_text: "328K views",
        published_text: "5 days ago",
        like_count_text: "18K",
        subscriber_count_text: "95K",
        is_live: false,
        thumbnail_url: svgArt("#114b59", "#37c797", "RUST DSP"),
        description: "Deep dive into zero-Electron desktop audio architecture, lock-free FFT ring buffers, and WebView2 hibernation.",
        is_short: false,
        chapters: [
          { title: "Intro & RAM Benchmarks", start_ms: 0, end_ms: 120000, thumbnail_url: null },
          { title: "Symphonia Decoding", start_ms: 120000, end_ms: 360000, thumbnail_url: null },
          { title: "10-Band Biquad EQ", start_ms: 360000, end_ms: 560000, thumbnail_url: null },
          { title: "Live Demo", start_ms: 560000, end_ms: 742000, thumbnail_url: null }
        ]
      },
      {
        id: "yt_ambient_04",
        title: "Tokyo Rain 4K HDR — Late Night Acoustic Session",
        channel: "UltraFastYT Studio",
        channel_id: "ch_ultrafast",
        channel_avatar: svgArt("#4b32b8", "#e59a50", "UF"),
        duration_ms: 480000,
        view_count_text: "612K views",
        published_text: "1 week ago",
        like_count_text: "27K",
        subscriber_count_text: "180K",
        is_live: false,
        thumbnail_url: svgArt("#1f3557", "#5ea4e6", "TOKYO RAIN"),
        description: "Binaural field recording blended with analog electric piano and tape delay in 4K 60fps.",
        is_short: false,
        chapters: [
          { title: "00:00 Rain Ambience", start_ms: 0, end_ms: 140000, thumbnail_url: null },
          { title: "02:20 Electric Piano Improv", start_ms: 140000, end_ms: 340000, thumbnail_url: null },
          { title: "05:40 Tape Fadeout", start_ms: 340000, end_ms: 480000, thumbnail_url: null }
        ]
      },
      {
        id: "yt_mastering_05",
        title: "Pure Direct vs 4x True-Peak Limiter — Mastering Chain",
        channel: "Systems Audio Tokyo",
        channel_id: "ch_sysaudio",
        channel_avatar: svgArt("#14697c", "#47d4a5", "SA"),
        duration_ms: 615000,
        view_count_text: "194K views",
        published_text: "3 days ago",
        like_count_text: "11K",
        subscriber_count_text: "95K",
        is_live: false,
        thumbnail_url: svgArt("#302845", "#d4854a", "MASTERING"),
        description: "Measuring intersample peaks with ITU-R BS.1770-4 K-weighted LUFS metering and BS2B headphone crossfeed.",
        is_short: false,
        chapters: []
      },
      {
        id: "yt_short_03",
        title: "Quick 30s Vinyl Drop #shorts",
        channel: "Beat Snippets",
        channel_id: "ch_snippets",
        channel_avatar: svgArt("#b8352c", "#f19357", "BS"),
        duration_ms: 34000,
        view_count_text: "89K views",
        published_text: "1 day ago",
        like_count_text: "4.1K",
        subscriber_count_text: "22K",
        is_live: false,
        thumbnail_url: svgArt("#8f2424", "#e07a3d", "SHORT"),
        description: "Short vertical beat clip.",
        is_short: true,
        chapters: []
      }
    ];

    const palettes = {
      rytm_01_shibuya: { ambient_primary: "oklch(0.34 0.13 285)", ambient_secondary: "oklch(0.28 0.11 38)", accent_luminous: "oklch(0.78 0.15 68)", surface_tint: "oklch(0.16 0.03 280)", is_light_art: false },
      rytm_02_kyoto: { ambient_primary: "oklch(0.34 0.12 198)", ambient_secondary: "oklch(0.24 0.08 152)", accent_luminous: "oklch(0.80 0.14 176)", surface_tint: "oklch(0.15 0.03 195)", is_light_art: false },
      rytm_03_crimson: { ambient_primary: "oklch(0.35 0.14 22)", ambient_secondary: "oklch(0.24 0.10 340)", accent_luminous: "oklch(0.76 0.17 28)", surface_tint: "oklch(0.16 0.03 22)", is_light_art: false },
      rytm_04_nocturne: { ambient_primary: "oklch(0.32 0.11 255)", ambient_secondary: "oklch(0.25 0.09 215)", accent_luminous: "oklch(0.80 0.11 230)", surface_tint: "oklch(0.15 0.03 245)", is_light_art: false }
    };

    const dailyCounts = [];
    const now = new Date();
    for (let i = 83; i >= 0; i--) {
      const d = new Date(now.getTime() - i * 86400000);
      const iso = d.toISOString().slice(0, 10);
      const count = (i * 7 + d.getDay() * 3) % 14;
      dailyCounts.push({ date: iso, play_count: count, total_ms: count * 240000 });
    }

    const audioPlatform = RYTM.i18n?.platform || (typeof navigator !== "undefined" && /Mac/.test(navigator.platform || navigator.userAgent || "")
      ? "mac"
      : (typeof navigator !== "undefined" && /Linux|X11|BSD/.test(navigator.platform || navigator.userAgent || "") ? "linux" : "windows"));
    const audioStackLabel = audioPlatform === "mac" ? "CoreAudio" : (audioPlatform === "linux" ? "ALSA" : "WASAPI");
    const audioDevices = [
      { id: "default", name: `System Default Output (${audioStackLabel})`, is_default: true, supported_rates: [44100, 48000, 96000, 192000], supports_exclusive: audioPlatform === "windows" },
      { id: "wasapi_usb_dac", name: "USB-C Audiophile DAC (32-bit/384kHz)", is_default: false, supported_rates: [44100, 48000, 88200, 96000, 176400, 192000], supports_exclusive: audioPlatform === "windows" },
      { id: "wasapi_hdmi", name: "DisplayPort Studio Monitor", is_default: false, supported_rates: [48000, 96000], supports_exclusive: false }
    ];

    return {
      tracks,
      videos,
      palettes,
      audioDevices,
      instrumentalTracks: new Set(),
      chordCharts: new Set(),
      sheetsageRunning: false,
      config: {
        locale: "auto",
        theme: "studio-noir",
        ui_density: "standard",
        album_art_adaptive_tint: false,
        youtube_axis_enabled: true,
        audio_engine: "native",
        audio_quality: "high",
        audio_output_device: null,
        wasapi_exclusive: false,
        video_preferred_quality: "1080p",
        video_sync_native_audio: true,
        invidious_url: null,
        yt_dlp_path: null,
        cookies_path: null,
        sponsorblock_music_skip: true,
        sponsorblock_video_categories: ["sponsor", "selfpromo", "interaction", "intro", "outro"],
        discord_rpc_enabled: true,
        tray_hibernate_webview: true,
        cache_max_mb: 2048,
        eq: {
          enabled: true,
          preset: "Audiophile Warm",
          bands_db: [2.2, 2.8, 1.6, 0.4, -0.4, 0.2, 1.2, 1.8, 1.4, 0.8],
          loudness_norm: true,
          crossfade_secs: 3.0,
          bass_boost: 1.5,
          pure_direct: false,
          true_peak_limiter: true,
          auto_headroom: true,
          crossfeed: "off"
        },
        hide_shorts: true,
        waveform_fx_mode: "dynamic",
        auto_check_updates: true,
        update_include_prereleases: true,
        sheetsage: {
          enabled: false,
          endpoint: "http://127.0.0.1:17862",
          auto_start: true,
          auto_switch_no_lyrics: true,
          prefetch_next: true,
          threads: 0
        },
        stage: { visualizer: "aurora", lyrics: "calm", focus_lyrics: "kinetic", font_scale: 1.0 }
      },
      snapshot: {
        axis: "music",
        status: { state: "playing" },
        current_track: tracks[0],
        current_video: videos[0],
        position_ms: 48000,
        duration_ms: tracks[0].duration_ms,
        buffered_ms: tracks[0].duration_ms,
        volume: 0.85,
        muted: false,
        playback_rate: 1.0,
        ab_loop: null,
        audio_engine: "rust-cpal-symphonia",
        codec_info: "OPUS 256k · 48kHz",
        cache_hit: true,
        ram_mb: 28.6,
        palette: palettes.rytm_01_shibuya,
        eq: {
          enabled: true,
          preset: "Audiophile Warm",
          bands_db: [2.2, 2.8, 1.6, 0.4, -0.4, 0.2, 1.2, 1.8, 1.4, 0.8],
          loudness_norm: true,
          crossfade_secs: 3.0,
          bass_boost: 1.5,
          pure_direct: false,
          true_peak_limiter: true,
          auto_headroom: true,
          crossfeed: "off"
        },
        signal_path: {
          overall_tier: "enhanced",
          source_summary: "OPUS 256k · 48kHz",
          output_summary: `${audioStackLabel} Shared · 48kHz`,
          stages: [
            { name: "Source", detail: "Opus 256 kbps 48kHz", quality_tier: "high" },
            { name: "Resampler", detail: "PassThrough 1:1", quality_tier: "lossless" },
            { name: "DSP", detail: "f64 Biquad · -14 LUFS · -1.0 dBTP Limiter", quality_tier: "enhanced" },
            { name: "Output", detail: `${audioStackLabel} Shared 48kHz f32`, quality_tier: "high" }
          ]
        },
        loudness: {
          momentary_lufs: -14.2,
          short_term_lufs: -14.0,
          true_peak_dbtp: -1.1,
          headroom_db: 2.8,
          track_lkfs: -13.8
        },
        video_mode: null,
        sync_epoch: 1,
        audio_media_id: tracks[0].id,
        output_device: null,
        wasapi_exclusive_active: false,
        queue: {
          revision: 0,
          items: tracks.slice(),
          current_index: 0,
          shuffle: false,
          repeat: "off",
          autoplay_radio: true
        }
      },
      playlists: [
        {
          id: "pl_midnight",
          name: "Midnight Tokyo Vinyl",
          description: "Warm acoustic jazz-hop & ambient piano cuts",
          cover_url: tracks[0].thumbnail_url,
          tracks: [tracks[0], tracks[1], tracks[3], tracks[5]],
          created_at: "2026-11-28T10:00:00Z",
          updated_at: "2026-12-03T18:00:00Z"
        },
        {
          id: "pl_focus",
          name: "Deep Rust Coding Flow",
          description: "Zero-distraction nocturnal instrumentals",
          cover_url: tracks[1].thumbnail_url,
          tracks: [tracks[1], tracks[3], tracks[2]],
          created_at: "2026-12-01T09:00:00Z",
          updated_at: "2026-12-03T14:00:00Z"
        }
      ],
      subscriptions: [
        { channel_id: "ch_ultrafast", name: "UltraFastYT Studio", avatar_url: videos[0].channel_avatar, subscribed_at: "2026-11-20T00:00:00Z" },
        { channel_id: "ch_sysaudio", name: "Systems Audio Tokyo", avatar_url: videos[1].channel_avatar, subscribed_at: "2026-12-01T00:00:00Z" }
      ],
      watchLater: [videos[1]],
      videoProgress: [
        {
          video_id: "yt_rust_dsp_02",
          position_ms: 185000,
          duration_ms: 742000,
          updated_at: "2026-12-04T07:30:00Z"
        }
      ],
      sleepTimer: {
        active: false,
        mode: "off",
        remaining_ms: 0,
        fading: false
      },
      dailyCounts,
      auth: {
        signed_in: false,
        name: null,
        handle: null,
        email: null,
        avatar_url: null,
        is_premium: false,
        auth_source: "none"
      },
      cloudPlaylists: [
        {
          id: "cloud_pl_late_tokyo",
          title: "Tokyo Midnight Analog",
          subtitle: "YouTube Music · 4 tracks",
          thumbnail_url: tracks[0].thumbnail_url
        },
        {
          id: "cloud_pl_focus_keys",
          title: "Rainy Cedar & Piano",
          subtitle: "YouTube Music · 3 tracks",
          thumbnail_url: tracks[1].thumbnail_url
        },
        {
          id: "cloud_pl_citypop",
          title: "Shibuya City Pop Vault",
          subtitle: "YouTube Music · 3 tracks",
          thumbnail_url: tracks[4].thumbnail_url
        }
      ],
      cloudPlaylistTracks: {
        cloud_pl_late_tokyo: [tracks[0], tracks[5], tracks[1], tracks[3]],
        cloud_pl_focus_keys: [tracks[1], tracks[3], tracks[2]],
        cloud_pl_citypop: [tracks[4], tracks[2], tracks[0]]
      },
      aiConfig: {
        provider: "codex_cli",
        model: "auto",
        base_url: "",
        connected: false,
        has_credentials: false
      },
      updateStatus: {
        current_version: "0.1.0-alpha.1",
        edition: "full",
        platform: audioPlatform === "mac" ? "macos-aarch64" : (audioPlatform === "linux" ? "linux-x86_64" : "windows-x86_64"),
        state: "idle",
        available: false,
        latest_version: null,
        release_name: null,
        release_url: null,
        release_notes: null,
        published_at: null,
        prerelease: false,
        asset_name: null,
        asset_size: null,
        checked_at: null,
        can_self_update: false,
        cannot_self_update_reason: "Standalone preview mode has no native executable to update.",
        message: null,
        error: null
      }
    };
  }

  class RytmClient {
    constructor() {
      const boot = window.__RYTM_BOOTSTRAP__ || {};
      const params = new URLSearchParams(window.location.search);
      this.token = boot.token || params.get("token") || sessionStorage.getItem("rytm_token") || "";
      if (this.token) {
        try { sessionStorage.setItem("rytm_token", this.token); } catch (_) {}
      }
      if (params.has("token") && window.location.protocol !== "file:") {
        params.delete("token");
        const remainingQuery = params.toString();
        const nextUrl = `${window.location.pathname}${remainingQuery ? `?${remainingQuery}` : ""}${window.location.hash || ""}`;
        try {
          window.history.replaceState(null, "", nextUrl);
        } catch (_) {}
      }
      this.bootstrap = {
        token: this.token,
        port: boot.port || null,
        axis: this.normalizeAxis(boot.axis || params.get("axis") || "music"),
        rustyoutube_compiled: boot.rustyoutube_compiled !== false,
        mini: Boolean(boot.mini || params.get("mini") === "1")
      };

      if (window.location.protocol === "file:") {
        this.baseUrl = this.bootstrap.port ? `http://127.0.0.1:${this.bootstrap.port}` : "";
      } else {
        this.baseUrl = "";
      }

      // Canonical wire format for AppAxis::YouTube is "youtube" (with serde alias "you_tube").
      this.youtubeWireAxis = boot.axis === "you_tube" ? "you_tube" : "youtube";
      this.previewMode = false;
      this.preview = null;
      this.ws = null;
      this.wsBackoffMs = 600;
      this.wsTimer = null;
      this.wsHadConnected = false;
      this.wsDisconnected = false;
      this.previewTimer = null;
      this.listeners = new Map();
    }

    normalizeAxis(raw) {
      if (raw === "youtube" || raw === "you_tube") return "youtube";
      return "music";
    }

    toWireAxis(axis) {
      return this.normalizeAxis(axis) === "youtube" ? this.youtubeWireAxis : "music";
    }

    on(event, fn) {
      if (!this.listeners.has(event)) this.listeners.set(event, new Set());
      this.listeners.get(event).add(fn);
      return () => this.listeners.get(event)?.delete(fn);
    }

    emit(event, payload) {
      this.listeners.get(event)?.forEach((fn) => {
        try { fn(payload); } catch (err) { console.error("RYTM event listener error", event, err); }
      });
    }

    withTokenQuery(path) {
      const sep = path.includes("?") ? "&" : "?";
      const q = this.token ? `${sep}token=${encodeURIComponent(this.token)}` : "";
      return `${this.baseUrl}${path}${q}`;
    }

    audioStreamUrl(id) {
      return this.withTokenQuery(`/api/stream/audio/${encodeURIComponent(id)}`);
    }

    videoStreamUrl(id, { itag, quality } = {}) {
      const qs = new URLSearchParams();
      if (this.token) qs.set("token", this.token);
      if (itag !== undefined && itag !== null && itag !== "") qs.set("itag", String(itag));
      if (quality) qs.set("quality", String(quality));
      const q = qs.toString();
      return `${this.baseUrl}/api/stream/video/${encodeURIComponent(id)}${q ? `?${q}` : ""}`;
    }

    captionsUrl(id, lang) {
      const qs = new URLSearchParams();
      if (this.token) qs.set("token", this.token);
      if (lang) qs.set("lang", String(lang));
      const q = qs.toString();
      return `${this.baseUrl}/api/youtube/captions/${encodeURIComponent(id)}${q ? `?${q}` : ""}`;
    }

    playlistExportUrl(id, format) {
      return this.withTokenQuery(`/api/library/playlists/${encodeURIComponent(id)}/export?format=${encodeURIComponent(format)}`);
    }

    ipc(cmd, extra = {}) {
      if (window.ipc && typeof window.ipc.postMessage === "function") {
        window.ipc.postMessage(JSON.stringify({ cmd, ...extra }));
        return true;
      }
      return false;
    }

    async init() {
      const isFileProto = window.location.protocol === "file:";
      const canTryBackend = !isFileProto || Boolean(this.bootstrap.port);
      if (canTryBackend) {
        // Fable P1-28: over http/https a real desktop app must never silently
        // swap to mock data — retry the health check with a short backoff and
        // surface a connection error instead. 401 is never retried.
        const attempts = isFileProto ? 1 : 3;
        let lastErr = null;
        for (let attempt = 0; attempt < attempts; attempt++) {
          try {
            const health = await this.rawRequest("GET", "/api/health");
            if (health && health.axis === "youtube") this.youtubeWireAxis = "youtube";
            if (health && health.axis === "you_tube") this.youtubeWireAxis = "you_tube";
            this.previewMode = false;
            this.emit("connection", { mode: "live", health });
            this.connectWs();
            return { mode: "live", health };
          } catch (err) {
            if (err && err.status === 401) {
              this.emit("connection", { mode: "unauthorized", error: err });
              this.emit("toast", { level: "error", message: "401 Unauthorized — missing or invalid session token." });
              throw err;
            }
            lastErr = err;
            if (attempt < attempts - 1) {
              await new Promise((resolve) => setTimeout(resolve, 300 * (attempt + 1)));
            }
          }
        }
        if (!isFileProto) {
          this.emit("connection", { mode: "error", error: lastErr });
          const detail = lastErr && lastErr.message ? lastErr.message : "connection failed";
          this.emit("toast", { level: "error", message: `Backend unreachable after ${attempts} attempts — staying offline. (${detail})` });
          throw lastErr || new Error("Backend unreachable");
        }
      }
      this.enablePreviewMode();
      const health = await this.getHealth();
      return { mode: "preview", health };
    }

    enablePreviewMode() {
      if (this.previewMode) return;
      this.previewMode = true;
      this.preview = makePreviewState();
      this.emit("connection", { mode: "preview" });
      let phase = 0;
      let syncTick = 0;
      this.previewTimer = setInterval(() => {
        const snap = this.preview.snapshot;
        const playing = snap.status && snap.status.state === "playing";
        if (playing && snap.axis === "music") {
          snap.position_ms += 50;
          if (snap.duration_ms > 0 && snap.position_ms >= snap.duration_ms) {
            snap.position_ms = 0;
          }
        } else if (playing && snap.axis === "youtube" && snap.video_mode === "synced_native") {
          snap.position_ms += Math.round(50 * (snap.playback_rate || 1.0));
          if (snap.duration_ms > 0 && snap.position_ms >= snap.duration_ms) {
            snap.position_ms = 0;
          }
          syncTick = (syncTick + 1) % 4;
          if (syncTick === 0 && snap.current_video) {
            this.emit("video_sync", {
              media_id: snap.current_video.id,
              sync_epoch: snap.sync_epoch || 1,
              seq: Math.floor(Date.now() / 50),
              media_pts_ms: snap.position_ms,
              rate: snap.playback_rate || 1.0,
              running: true
            });
          }
        }
        phase += playing ? 0.14 : 0.03;
        const bands = new Array(64);
        let peak = 0;
        for (let i = 0; i < 64; i++) {
          const base = playing ? 0.14 : 0.02;
          const amp = playing ? 0.72 * Math.exp(-i * 0.025) : 0.03;
          const v = Math.min(1, Math.max(0, base + amp * Math.abs(Math.sin(phase + i * 0.22) * Math.cos(phase * 0.55 - i * 0.09))));
          bands[i] = v;
          if (v > peak) peak = v;
        }
        this.emit("spectrum", { bands, peak, position_ms: snap.position_ms });
      }, 50);
    }

    connectWs() {
      if (this.previewMode) return;
      clearTimeout(this.wsTimer);
      this.wsTimer = null;
      if (this.ws) {
        const prev = this.ws;
        this.ws = null;
        prev.onopen = null;
        prev.onmessage = null;
        prev.onerror = null;
        prev.onclose = null;
        try { prev.close(); } catch (_) {}
      }
      const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
      const host = this.baseUrl ? this.baseUrl.replace(/^https?:\/\//, "") : window.location.host;
      const url = `${proto}//${host}/ws${this.token ? `?token=${encodeURIComponent(this.token)}` : ""}`;
      const ws = new WebSocket(url);
      this.ws = ws;

      ws.onopen = () => {
        if (ws !== this.ws) return;
        clearTimeout(this.wsTimer);
        this.wsTimer = null;
        this.wsBackoffMs = 600;
        const wasDisconnected = this.wsHadConnected && this.wsDisconnected;
        this.wsHadConnected = true;
        this.wsDisconnected = false;
        this.emit("connection", { mode: "live", reconnected: wasDisconnected });
        if (wasDisconnected) {
          this.emit("ws_reconnected", { mode: "live" });
        }
      };

      ws.onmessage = (ev) => {
        if (ws !== this.ws) return;
        try {
          const msg = JSON.parse(ev.data);
          if (!msg || !msg.type) return;
          if (msg.type === "state" && msg.payload) {
            if (msg.payload.axis === "youtube" || msg.payload.axis === "you_tube") {
              this.youtubeWireAxis = msg.payload.axis;
            }
            this.emit("state", msg.payload);
          } else if (msg.type === "ui_command" || msg.type === "ai_step") {
            this.emit(msg.type, msg.payload);
          } else {
            this.emit(msg.type, msg.payload);
          }
        } catch (err) {
          console.warn("Invalid WS message", err);
        }
      };

      ws.onerror = () => {
        if (ws !== this.ws) return;
      };

      ws.onclose = () => {
        if (ws !== this.ws) return;
        this.ws = null;
        if (this.previewMode) return;
        this.wsDisconnected = true;
        this.emit("connection", { mode: "reconnecting" });
        this.emit("ws_reconnecting", { backoffMs: this.wsBackoffMs });
        clearTimeout(this.wsTimer);
        this.wsTimer = setTimeout(() => {
          this.wsTimer = null;
          this.connectWs();
        }, this.wsBackoffMs);
        this.wsBackoffMs = Math.min(8000, Math.round(this.wsBackoffMs * 1.6));
      };
    }

    async rawRequest(method, path, body, options = {}) {
      const headers = {};
      if (this.token) headers["X-Rytm-Token"] = this.token;
      if (body !== undefined) headers["Content-Type"] = "application/json";
      const res = await fetch(`${this.baseUrl}${path}`, {
        method,
        headers,
        body: body !== undefined ? JSON.stringify(body) : undefined,
        signal: options.signal
      });
      if (!res.ok) {
        let data = null;
        try { data = await res.json(); } catch (_) {}
        const err = new Error((data && data.error) || `HTTP ${res.status}`);
        err.status = res.status;
        err.data = data;
        throw err;
      }
      const ct = res.headers.get("content-type") || "";
      if (ct.includes("application/json")) return res.json();
      return res.text();
    }

    async request(method, path, body, options = {}) {
      if (this.previewMode) return this.mockRequest(method, path, body, options);
      try {
        return await this.rawRequest(method, path, body, options);
      } catch (err) {
        if ((err.status === 400 || err.status === 422) && body && (body.to_axis || body.axis)) {
          const alt = this.youtubeWireAxis === "you_tube" ? "youtube" : "you_tube";
          const patched = { ...body };
          if (patched.to_axis && patched.to_axis !== "music") patched.to_axis = alt;
          if (patched.axis && patched.axis !== "music") patched.axis = alt;
          const retryRes = await this.rawRequest(method, path, patched, options);
          this.youtubeWireAxis = alt;
          return retryRes;
        }
        throw err;
      }
    }

    // ---- Health & Settings ----
    getHealth() { return this.request("GET", "/api/health"); }
    getSettings() { return this.request("GET", "/api/settings"); }
    getHardwareDiagnosis() { return this.request("GET", "/api/system/hardware"); }
    applyHardwareSetup(body) { return this.request("POST", "/api/system/hardware/apply", body); }
    putSettings(cfg) { return this.request("PUT", "/api/settings", cfg); }

    // ---- Auto-Update ----
    getUpdateStatus() { return this.request("GET", "/api/update/status"); }
    checkForUpdates(opts = {}) { return this.request("POST", "/api/update/check", opts); }
    applyUpdate(opts = {}) { return this.request("POST", "/api/update/apply", opts); }

    // ---- Theme & Wallpaper ----
    wallpaperUrl(bust = null) {
      if (this.previewMode) {
        try {
          const dataUrl = localStorage.getItem("rytm_preview_wallpaper");
          if (dataUrl) return dataUrl;
        } catch (_) {}
        return "";
      }
      return this.withTokenQuery(bust ? `/api/theme/wallpaper?v=${encodeURIComponent(bust)}` : "/api/theme/wallpaper");
    }

    inferWallpaperMime(file) {
      const direct = String(file?.type || "").trim();
      if (direct) return direct;
      const name = String(file?.name || "").toLowerCase();
      const dot = name.lastIndexOf(".");
      const ext = dot >= 0 ? name.slice(dot + 1) : "";
      switch (ext) {
        case "png":
          return "image/png";
        case "jpg":
        case "jpeg":
          return "image/jpeg";
        case "webp":
          return "image/webp";
        case "gif":
          return "image/gif";
        case "avif":
          return "image/avif";
        default:
          return "application/octet-stream";
      }
    }

    async uploadWallpaperFile(file) {
      if (this.previewMode) {
        const dataUrl = await new Promise((resolve, reject) => {
          const reader = new FileReader();
          reader.onload = () => resolve(String(reader.result || ""));
          reader.onerror = () => reject(reader.error || new Error("Failed to read wallpaper file"));
          reader.readAsDataURL(file);
        });
        try {
          localStorage.setItem("rytm_preview_wallpaper", dataUrl);
        } catch (err) {
          throw new Error("Preview wallpaper is too large for localStorage");
        }
        return { ok: true, preview: true };
      }
      const headers = { "Content-Type": this.inferWallpaperMime(file) };
      if (this.token) headers["X-Rytm-Token"] = this.token;
      const res = await fetch(this.withTokenQuery("/api/theme/wallpaper"), {
        method: "POST",
        headers,
        body: file
      });
      if (!res.ok) {
        let data = null;
        try { data = await res.json(); } catch (_) {}
        const err = new Error((data && data.error) || `HTTP ${res.status}`);
        err.status = res.status;
        err.data = data;
        throw err;
      }
      return res.json();
    }

    deleteWallpaper() {
      if (this.previewMode) {
        try { localStorage.removeItem("rytm_preview_wallpaper"); } catch (_) {}
        return Promise.resolve({ ok: true, preview: true });
      }
      return this.request("DELETE", "/api/theme/wallpaper");
    }

    // ---- Official YouTube Music Auth & Cloud Library ----
    authStatus() { return this.request("GET", "/api/auth/status"); }
    signIn() { return this.request("POST", "/api/auth/sign-in"); }
    signOut() { return this.request("POST", "/api/auth/sign-out"); }
    cloudLiked() { return this.request("GET", "/api/music/cloud/liked"); }
    cloudPlaylists() { return this.request("GET", "/api/music/cloud/playlists"); }
    cloudHistory() { return this.request("GET", "/api/music/cloud/history"); }

    // ---- Music Axis ----
    getMusicHome() { return this.request("GET", "/api/music/home"); }
    getMusicCharts(country = "JP", genre = null, genreParams = null) {
      const qs = new URLSearchParams();
      qs.set("country", country || "JP");
      if (genre) qs.set("genre", String(genre));
      if (genreParams) qs.set("genre_params", String(genreParams));
      return this.request("GET", `/api/music/charts?${qs.toString()}`);
    }
    searchMusic(q, filter = "all", options = {}) {
      return this.request("GET", `/api/music/search?q=${encodeURIComponent(q)}&filter=${encodeURIComponent(filter)}`, undefined, options);
    }
    getMusicRadio(id) { return this.request("GET", `/api/music/radio/${encodeURIComponent(id)}`); }
    getMusicPlaylist(id) { return this.request("GET", `/api/music/playlist/${encodeURIComponent(id)}`); }
    getPalette(id, thumbUrl) {
      const q = thumbUrl ? `?url=${encodeURIComponent(thumbUrl)}` : "";
      return this.request("GET", `/api/music/palette/${encodeURIComponent(id)}${q}`);
    }
    getMusicDiscover(params = {}) {
      const qs = new URLSearchParams();
      if (params.mode) qs.set("mode", String(params.mode));
      if (params.mood) qs.set("mood", String(params.mood));
      if (params.new_artists_only !== undefined) qs.set("new_artists_only", params.new_artists_only ? "true" : "false");
      if (params.reroll !== undefined) qs.set("reroll", String(params.reroll));
      const q = qs.toString();
      return this.request("GET", `/api/music/discover${q ? `?${q}` : ""}`);
    }
    getMusicMixes(params = {}) {
      const qs = new URLSearchParams();
      if (params.mood) qs.set("mood", String(params.mood));
      if (params.country) qs.set("country", String(params.country));
      const q = qs.toString();
      return this.request("GET", `/api/music/mixes${q ? `?${q}` : ""}`);
    }

    // ---- Audio Devices & Output ----
    getAudioDevices() { return this.request("GET", "/api/audio/devices"); }
    retryAudioOutput() { return this.request("POST", "/api/audio/retry", {}); }
    setAudioOutput(payload) { return this.request("POST", "/api/audio/output", payload); }

    // ---- UltraFastYT Cinema Axis ----
    getYoutubeHome(hideShorts, continuation = null) {
      const qs = new URLSearchParams();
      if (hideShorts !== undefined && hideShorts !== null) qs.set("hide_shorts", hideShorts ? "true" : "false");
      if (continuation) qs.set("continuation", String(continuation));
      const q = qs.toString();
      return this.request("GET", `/api/youtube/home${q ? `?${q}` : ""}`);
    }
    searchYoutube(q, hideShorts = true, options = {}) {
      return this.request("GET", `/api/youtube/search?q=${encodeURIComponent(q)}&hide_shorts=${hideShorts ? "true" : "false"}`, undefined, options);
    }
    getYoutubeVideo(id) { return this.request("GET", `/api/youtube/video/${encodeURIComponent(id)}`); }
    getYoutubeStreams(id) { return this.request("GET", `/api/youtube/streams/${encodeURIComponent(id)}`); }
    getSubscriptions() { return this.request("GET", "/api/youtube/subscriptions"); }
    subscribeChannel(payload) { return this.request("POST", "/api/youtube/subscriptions", payload); }
    unsubscribeChannel(channelId) { return this.request("DELETE", `/api/youtube/subscriptions/${encodeURIComponent(channelId)}`); }
    getSubscriptionFeed() { return this.request("GET", "/api/youtube/subscriptions/feed"); }
    getWatchLater() { return this.request("GET", "/api/youtube/watch-later"); }
    addWatchLater(videoItem) { return this.request("POST", "/api/youtube/watch-later", videoItem); }
    removeWatchLater(id) { return this.request("DELETE", `/api/youtube/watch-later/${encodeURIComponent(id)}`); }
    getYoutubeComments(id, limit = 20) {
      return this.request("GET", `/api/youtube/comments/${encodeURIComponent(id)}?limit=${encodeURIComponent(String(limit))}`);
    }
    getYoutubeChannelVideos(channelId) {
      return this.request("GET", `/api/youtube/channel/${encodeURIComponent(channelId)}/videos`);
    }
    getYoutubeProgress() { return this.request("GET", "/api/youtube/progress"); }
    saveYoutubeProgress(video_id, position_ms, duration_ms) {
      return this.request("POST", "/api/youtube/progress", {
        video_id,
        position_ms: Math.max(0, Math.round(position_ms || 0)),
        duration_ms: Math.max(0, Math.round(duration_ms || 0))
      });
    }

    // ---- Player, Queue & Handoff ----
    getPlayerState() { return this.request("GET", "/api/player/state"); }
    play(payload) {
      const body = { ...payload };
      if (body.axis) body.axis = this.toWireAxis(body.axis);
      return this.request("POST", "/api/player/play", body);
    }
    pause() { return this.request("POST", "/api/player/pause"); }
    resume() { return this.request("POST", "/api/player/resume"); }
    next() { return this.request("POST", "/api/player/next"); }
    prev() { return this.request("POST", "/api/player/prev"); }
    seek(position_ms) { return this.request("POST", "/api/player/seek", { position_ms: Math.max(0, Math.round(position_ms)) }); }
    syncPosition(payload) { return this.request("POST", "/api/player/sync-position", payload || {}); }
    setVolume(payload) { return this.request("POST", "/api/player/volume", payload); }
    setEq(eqSettings) { return this.request("POST", "/api/player/eq", eqSettings); }
    setAbLoop(payload) { return this.request("POST", "/api/player/ab-loop", payload); }
    prefetchMedia(id, isVideo = false, signal = undefined) {
      return this.request(
        "POST",
        "/api/player/prefetch",
        { id, is_video: Boolean(isVideo) },
        signal ? { signal } : {}
      );
    }
    videoEnded(mediaId, syncEpoch) {
      return this.request("POST", "/api/player/video-ended", {
        media_id: mediaId,
        sync_epoch: Number(syncEpoch) || 0
      });
    }
    getSleepTimer() { return this.request("GET", "/api/player/sleep-timer"); }
    setSleepTimer(payload) { return this.request("POST", "/api/player/sleep-timer", payload); }
    playLocalFile(path) { return this.request("POST", "/api/player/play-file", { path }); }
    getQueue() { return this.request("GET", "/api/player/queue"); }
    updateQueue(payload) { return this.request("POST", "/api/player/queue", payload); }
    setAutoplay(on) { return this.request("PUT", "/api/player/autoplay", { on: Boolean(on) }); }
    startRadio(track) { return this.request("POST", "/api/player/radio", { track }); }
    playNext(track) {
      const body = track && typeof track === "object" && "track" in track ? track : { track };
      return this.request("POST", "/api/queue/play-next", body);
    }
    clearQueue() { return this.request("DELETE", "/api/player/queue"); }
    playQueueIndex(index, revision) {
      return this.request("POST", "/api/player/queue/jump", { index, revision });
    }
    reorderQueue(from_index, to_index, revision) {
      return this.request("PUT", "/api/player/queue", { from_index, to_index, revision });
    }
    removeQueueIndex(index, revision) {
      const suffix = Number.isSafeInteger(revision) ? `?revision=${revision}` : "";
      return this.request("DELETE", `/api/player/queue/${index}${suffix}`);
    }
    undoQueueRemoval(revision) { return this.request("POST", "/api/player/queue/undo", { revision }); }
    handoff(toAxis, media_id, position_ms) {
      return this.request("POST", "/api/handoff", {
        to_axis: this.toWireAxis(toAxis),
        media_id: media_id || null,
        position_ms: typeof position_ms === "number" ? Math.max(0, Math.round(position_ms)) : null
      });
    }
    switchAxis(axis) { return this.request("POST", "/api/axis", { axis: this.toWireAxis(axis) }); }

    // ---- Library & External Services ----
    getLiked() { return this.request("GET", "/api/library/liked"); }
    toggleLike(track) { return this.request("POST", "/api/library/liked", { track }); }
    getPlaylists() { return this.request("GET", "/api/library/playlists"); }
    createPlaylist(name, description = null, tracks = null) {
      return this.request("POST", "/api/library/playlists", { name, description, tracks });
    }
    addPlaylistTrack(playlistId, track) {
      return this.request("POST", `/api/library/playlists/${encodeURIComponent(playlistId)}/tracks`, { track });
    }
    deletePlaylist(playlistId) {
      return this.request("DELETE", `/api/library/playlists/${encodeURIComponent(playlistId)}`);
    }
    removePlaylistTrack(playlistId, trackId) {
      return this.request("DELETE", `/api/library/playlists/${encodeURIComponent(playlistId)}/tracks/${encodeURIComponent(trackId)}`);
    }
    getHistory() { return this.request("GET", "/api/library/history"); }
    getStats() { return this.request("GET", "/api/library/stats"); }
    getCache() { return this.request("GET", "/api/library/cache"); }
    clearCache() { return this.request("DELETE", "/api/library/cache"); }
    getLyrics(id, meta = {}, opts = {}) {
      const qs = new URLSearchParams();
      if (meta.title) qs.set("title", meta.title);
      if (meta.artist) qs.set("artist", meta.artist);
      if (meta.duration_ms) qs.set("duration_ms", String(meta.duration_ms));
      if (opts.refresh) qs.set("refresh", "true");
      return this.request("GET", `/api/lyrics/${encodeURIComponent(id)}?${qs.toString()}`);
    }
    setLyricsInstrumental(id, instrumental) {
      return this.request("PUT", `/api/lyrics/${encodeURIComponent(id)}/instrumental`, { instrumental: Boolean(instrumental) });
    }
    getTrackChordChart(id, transcribe = false) {
      return this.request("GET", `/api/tracks/${encodeURIComponent(id)}/chord-chart${transcribe ? "?transcribe=true" : ""}`);
    }
    getSheetSageStatus() { return this.request("GET", "/api/sheetsage/status"); }
    startSheetSage() { return this.request("POST", "/api/sheetsage/start"); }
    stopSheetSage() { return this.request("POST", "/api/sheetsage/stop"); }
    getSponsorBlock(id, axis = "music") {
      return this.request("GET", `/api/sponsorblock/${encodeURIComponent(id)}?axis=${encodeURIComponent(this.normalizeAxis(axis))}`);
    }
    getTrackWaveform(trackId) {
      return this.request("GET", `/api/tracks/${encodeURIComponent(trackId)}/waveform`);
    }

    // ---- AI Copilot & DOM Automation ----
    getAiConfig() { return this.request("GET", "/api/ai/config"); }
    putAiConfig(cfg) { return this.request("PUT", "/api/ai/config", cfg); }
    saveAiCredentials(body) { return this.request("POST", "/api/ai/credentials", body); }
    clearAiCredentials(provider = null) {
      const qs = provider ? `?provider=${encodeURIComponent(provider)}` : "";
      return this.request("DELETE", `/api/ai/credentials${qs}`);
    }
    startAiOAuth(body = {}) { return this.request("POST", "/api/ai/oauth/start", body); }
    testAiConnection() { return this.request("POST", "/api/ai/test"); }
    listOllamaModels(baseUrl = null) {
      const qs = baseUrl ? `?base_url=${encodeURIComponent(baseUrl)}` : "";
      return this.request("GET", `/api/ai/ollama/models${qs}`);
    }
    runAi(prompt, opts = {}) {
      const options = opts && typeof opts === "object" ? opts : {};
      let body;
      let signal = options.signal;
      if (typeof prompt === "string") {
        body = { prompt };
        if (options.run_id !== undefined) body.run_id = options.run_id;
        if (options.provider !== undefined) body.provider = options.provider;
        if (options.snapshot !== undefined) body.snapshot = options.snapshot;
      } else {
        const src = prompt && typeof prompt === "object" ? prompt : {};
        const { signal: promptSignal, ...rest } = src;
        if (!signal && promptSignal) signal = promptSignal;
        body = { ...rest };
        if (options.run_id !== undefined && body.run_id === undefined) body.run_id = options.run_id;
        if (options.provider !== undefined && body.provider === undefined) body.provider = options.provider;
        if (options.snapshot !== undefined && body.snapshot === undefined) body.snapshot = options.snapshot;
      }
      return this.request("POST", "/api/ai/run", body, signal ? { signal } : {});
    }
    cancelAiRun(runId) {
      return this.request("POST", "/api/ai/cancel", { run_id: runId || null });
    }
    sendUiCommand(action) { return this.request("POST", "/api/ui/command", action); }
    submitUiCommandResult(payload) { return this.request("POST", "/api/ui/command-result", payload); }

    // ---- Cloud Playlist Mutations ----
    createCloudPlaylist(payload) {
      return this.request("POST", "/api/library/cloud-playlists", payload);
    }
    addCloudPlaylistTracks(playlistId, videoIds) {
      const body = Array.isArray(videoIds)
        ? { video_ids: videoIds }
        : (typeof videoIds === "string" ? { video_ids: [videoIds] } : (videoIds || { video_ids: [] }));
      return this.request(
        "POST",
        `/api/library/cloud-playlists/${encodeURIComponent(playlistId)}/tracks`,
        body
      );
    }
    removeCloudPlaylistTrack(playlistId, videoId, setVideoId = null) {
      const qs = setVideoId ? `?set_video_id=${encodeURIComponent(setVideoId)}` : "";
      return this.request(
        "DELETE",
        `/api/library/cloud-playlists/${encodeURIComponent(playlistId)}/tracks/${encodeURIComponent(videoId)}${qs}`
      );
    }

    // ---- Standalone Preview Mock Router ----
    async mockRequest(method, path, body) {
      const p = this.preview;
      const snap = p.snapshot;
      const url = new URL(`http://local${path}`);
      const pn = url.pathname;

      if (pn === "/api/health") {
        return {
          ok: true,
          version: "0.1.0-alpha.1",
          ram_mb: 28.6,
          rustyoutube_compiled: true,
          youtube_axis_enabled: p.config.youtube_axis_enabled,
          axis: snap.axis,
          audio_engine: "rust-cpal-symphonia"
        };
      }
      if (pn === "/api/settings") {
        if (method === "PUT" && body) p.config = { ...p.config, ...body };
        return p.config;
      }
      if (pn === "/api/system/hardware" && method === "GET") {
        const devices = [{
          id: "preview-speakers", name: "Preview speakers", interface_kind: "built_in",
          mix_rate_hz: 48000, mix_channels: 2, supports_exclusive: true
        }, {
          id: "preview-bluetooth", name: "Preview Bluetooth headphones", interface_kind: "bluetooth",
          mix_rate_hz: 48000, mix_channels: 2, supports_exclusive: false
        }];
        const active = devices.find(({ id }) => id === p.config.audio_output_device) || devices[0];
        const install = "powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install-sheetsage2.ps1 -Backend";
        return {
          os: "windows", arch: "x86_64", cpu_brand: "AMD Ryzen 7 7700", logical_cores: 16,
          total_ram_mb: 32768, free_disk_mb: 245760,
          gpus: [{ name: "NVIDIA GeForce RTX 4070", vendor: "nvidia", vram_mb: 12288, compute_capability: [8, 9] }],
          audio_devices: devices, active_audio_device: active,
          recommended_audio_profile: active.interface_kind === "bluetooth" ? "wireless_safe" : "studio_balanced",
          recommended_sheetsage_tier: "cuda126",
          sheetsage_install_commands: { cuda128: `${install} cu128`, cuda126: `${install} cu126`, cpu: `${install} cpu` },
          sheetsage_status: { installed: false }
        };
      }
      if (pn === "/api/system/hardware/apply" && method === "POST") {
        const config = { ...p.config, hardware_setup_completed: true };
        if (!body.dismiss_only) {
          if (body.audio_profile) {
            const direct = body.audio_profile === "bit_perfect";
            config.audio_profile = body.audio_profile;
            config.wasapi_exclusive = direct;
            config.bluetooth_music_mode = true;
            config.eq = { ...config.eq, pure_direct: direct };
            if (!direct) {
              Object.assign(config.eq, { enabled: true, loudness_norm: true, true_peak_limiter: true, auto_headroom: true });
            }
            snap.eq = config.eq;
          }
          if (body.set_audio_output_device) config.audio_output_device = body.audio_output_device;
          config.sheetsage = { ...config.sheetsage };
          if (body.sheetsage_tier) config.sheetsage.preferred_tier = body.sheetsage_tier;
          if (body.sheetsage_tier === "skip_lightweight") config.sheetsage.enabled = false;
          else if (typeof body.enable_sheetsage === "boolean") config.sheetsage.enabled = body.enable_sheetsage;
          if (body.sheetsage_idle_unload_secs != null) config.sheetsage.idle_unload_secs = body.sheetsage_idle_unload_secs;
        }
        p.config = config;
        return config;
      }
      if (pn === "/api/update/status") {
        return { ...p.updateStatus };
      }
      if (pn === "/api/update/check" && method === "POST") {
        const includePre = body && typeof body.include_prereleases === "boolean"
          ? body.include_prereleases
          : (p.config.update_include_prereleases !== false);
        const checkedAt = new Date().toISOString();
        if (includePre) {
          p.updateStatus = {
            ...p.updateStatus,
            state: "available",
            available: true,
            latest_version: "0.1.0-alpha.2",
            release_name: "UltraFastYT v0.1.0-alpha.2",
            release_url: "https://github.com/yebisu0529-ship-it/UltraFastYT/releases/tag/v0.1.0-alpha.2",
            release_notes: "- In-app auto-updater with SHA-256 verification\n- Lower idle memory usage and smoother timeline seek\n- Improved YouTube Cinema caption synchronization",
            published_at: checkedAt,
            prerelease: true,
            asset_name: `UltraFastYT-v0.1.0-alpha.2-${p.updateStatus.platform}.zip`,
            asset_size: 18454937,
            checked_at: checkedAt,
            message: "Update 0.1.0-alpha.2 is available.",
            error: null
          };
        } else {
          p.updateStatus = {
            ...p.updateStatus,
            state: "up_to_date",
            available: false,
            latest_version: p.updateStatus.current_version,
            release_name: null,
            release_url: null,
            release_notes: null,
            published_at: null,
            prerelease: false,
            asset_name: null,
            asset_size: null,
            checked_at: checkedAt,
            message: "Already on the latest stable release.",
            error: null
          };
        }
        return { ...p.updateStatus };
      }
      if (pn === "/api/update/apply" && method === "POST") {
        if (!p.updateStatus.can_self_update) {
          p.updateStatus = {
            ...p.updateStatus,
            state: "error",
            error: p.updateStatus.cannot_self_update_reason || "Self-update is unavailable in standalone preview mode."
          };
          return { ...p.updateStatus };
        }
        p.updateStatus = {
          ...p.updateStatus,
          state: "downloading",
          message: "Downloading update package...",
          error: null
        };
        setTimeout(() => {
          if (this.preview && this.preview.updateStatus.state === "downloading") {
            this.preview.updateStatus = {
              ...this.preview.updateStatus,
              state: "verifying",
              message: "Verifying package checksum..."
            };
          }
        }, 700);
        setTimeout(() => {
          if (this.preview && this.preview.updateStatus.state === "verifying") {
            this.preview.updateStatus = {
              ...this.preview.updateStatus,
              state: "restarting",
              message: "Restarting UltraFastYT..."
            };
          }
        }, 1500);
        return { ...p.updateStatus };
      }
      if (pn === "/api/theme/wallpaper") {
        if (method === "DELETE") {
          try { localStorage.removeItem("rytm_preview_wallpaper"); } catch (_) {}
          return { ok: true, preview: true };
        }
        if (method === "POST") {
          const stored = svgArt("#2b3a67", "#c96f4a", "WALLPAPER");
          try { localStorage.setItem("rytm_preview_wallpaper", stored); } catch (_) {}
          this.emit("toast", { level: "info", message: "Preview mode: wallpaper stored as a local sample gradient." });
          return { ok: true, preview: true };
        }
        let hasWallpaper = false;
        try { hasWallpaper = Boolean(localStorage.getItem("rytm_preview_wallpaper")); } catch (_) {}
        return { ok: true, preview: true, has_wallpaper: hasWallpaper };
      }
      if (pn === "/api/auth/status") {
        return { ...p.auth };
      }
      if (pn === "/api/auth/sign-in" && method === "POST") {
        p.auth = {
          signed_in: true,
          name: "Yebisu",
          handle: "@yebisu",
          email: "yebisu@music.youtube.com",
          avatar_url: null,
          is_premium: true,
          auth_source: "webview_dpapi"
        };
        this.emit("auth", { ...p.auth });
        return {
          ok: true,
          mode: "preview",
          message: "Preview mode: signed in as Yebisu (Premium). Desktop app opens an isolated WebView2 window encrypted via DPAPI."
        };
      }
      if (pn === "/api/auth/sign-out" && method === "POST") {
        p.auth = {
          signed_in: false,
          name: null,
          handle: null,
          email: null,
          avatar_url: null,
          is_premium: false,
          auth_source: "none"
        };
        this.emit("auth", { ...p.auth });
        return { ...p.auth };
      }
      if (pn === "/api/music/cloud/liked") {
        return { tracks: p.auth.signed_in ? p.tracks.filter((t) => t.is_liked) : [] };
      }
      if (pn === "/api/music/cloud/playlists") {
        return { playlists: p.auth.signed_in ? p.cloudPlaylists : [] };
      }
      if (pn === "/api/music/cloud/history") {
        return { tracks: p.auth.signed_in ? p.tracks.slice().reverse() : [] };
      }
      if (pn.startsWith("/api/music/playlist/")) {
        const pid = decodeURIComponent(pn.split("/").pop());
        const cloudMeta = p.cloudPlaylists.find((pl) => pl.id === pid);
        if (cloudMeta) {
          return {
            id: cloudMeta.id,
            name: cloudMeta.title,
            description: cloudMeta.subtitle || null,
            cover_url: cloudMeta.thumbnail_url,
            tracks: p.cloudPlaylistTracks[pid] || p.tracks.slice(0, 3),
            created_at: "2026-12-01T00:00:00Z",
            updated_at: "2026-12-04T00:00:00Z"
          };
        }
        return p.playlists.find((pl) => pl.id === pid) || p.playlists[0];
      }
      if (pn === "/api/music/home") {
        return {
          quick_picks: p.tracks,
          sections: [
            { title: "Late Night Tokyo Vinyl", items: [p.tracks[0], p.tracks[1], p.tracks[3], p.tracks[5]] },
            { title: "City Pop & Acoustic Gems", items: [p.tracks[2], p.tracks[4], p.tracks[0], p.tracks[1]] }
          ],
          featured_playlists: p.playlists.map((pl) => ({
            id: pl.id,
            title: pl.name,
            subtitle: pl.description,
            thumbnail_url: pl.cover_url || p.tracks[0].thumbnail_url
          }))
        };
      }
      if (pn === "/api/music/charts") {
        const genre = url.searchParams.get("genre");
        const genres = ["Jazz Hop", "Ambient Piano", "City Pop", "Acoustic", "Lo-Fi", "Electronic"];
        const ranked = genre ? p.tracks.slice().reverse() : p.tracks;
        return {
          country: url.searchParams.get("country") || "JP",
          genre: genre || null,
          top_tracks: ranked,
          trending_videos: [p.tracks[4], p.tracks[2], p.tracks[0]],
          genres,
          genre_items: genres.map((label) => ({ label, params: `preview_${label.toLowerCase().replace(/\s+/g, "_")}` }))
        };
      }
      if (pn === "/api/music/search") {
        const q = (url.searchParams.get("q") || "").toLowerCase();
        return {
          query: q,
          tracks: p.tracks.filter((t) => !q || `${t.title} ${t.artist} ${t.album || ""}`.toLowerCase().includes(q)),
          playlists: p.playlists.map((pl) => ({ id: pl.id, title: pl.name, subtitle: pl.description, thumbnail_url: pl.cover_url }))
        };
      }
      if (pn.startsWith("/api/music/radio/")) {
        return { tracks: p.tracks.slice().reverse() };
      }
      if (pn.startsWith("/api/music/palette/")) {
        const id = decodeURIComponent(pn.split("/").pop());
        return p.palettes[id] || p.palettes.rytm_01_shibuya;
      }
      if (pn === "/api/music/discover" || pn === "/api/music/mixes") {
        const mode = url.searchParams.get("mode") || "unheard";
        const mood = url.searchParams.get("mood") || "";
        const newArtistsOnly = url.searchParams.get("new_artists_only") === "true";
        const reroll = Number(url.searchParams.get("reroll") || 0) || 0;
        const mixPool = [
          {
            id: "mix_night_drive",
            title: "Tokyo Midnight Drive Mix",
            subtitle: "UltraFastYT Mix · 4 tracks",
            thumbnail_url: p.tracks[0].thumbnail_url,
            mood: "night-drive",
            track_count_hint: 24,
            unheard_ratio: 0.85,
            tracks: [p.tracks[2], p.tracks[4], p.tracks[5], p.tracks[1]]
          },
          {
            id: "mix_deep_focus",
            title: "Analog Tape & Focus Mix",
            subtitle: "UltraFastYT Mix · 3 tracks",
            thumbnail_url: p.tracks[1].thumbnail_url,
            mood: "deep-focus",
            track_count_hint: 18,
            unheard_ratio: 0.72,
            tracks: [p.tracks[3], p.tracks[1], p.tracks[2]]
          },
          {
            id: "mix_city_pop",
            title: "Shibuya City Pop Archive",
            subtitle: "UltraFastYT Mix · 3 tracks",
            thumbnail_url: p.tracks[4].thumbnail_url,
            mood: "city-pop",
            track_count_hint: 30,
            unheard_ratio: 0.9,
            tracks: [p.tracks[4], p.tracks[2], p.tracks[5]]
          }
        ];
        const mixes = mood && mood !== "all" ? mixPool.filter((m) => m.mood === mood) : mixPool;
        if (pn === "/api/music/mixes") {
          return { mixes };
        }
        const discoverTracks = [
          { track: p.tracks[2], reason: "Warm acoustic match · Unheard", is_new_artist: true, seed_label: "Still Life" },
          { track: p.tracks[4], reason: "Tokyo analog harmonic neighbor", is_new_artist: true, seed_label: "City Pop" },
          { track: p.tracks[5], reason: "Same era, deeper catalog cut", is_new_artist: false, seed_label: "Modal Soul" },
          { track: p.tracks[1], reason: "Acoustic piano resonance", is_new_artist: false, seed_label: "Nocturne" }
        ].filter((d) => !newArtistsOnly || d.is_new_artist);
        const shift = discoverTracks.length ? (reroll % discoverTracks.length) : 0;
        const rotated = shift ? [...discoverTracks.slice(shift), ...discoverTracks.slice(0, shift)] : discoverTracks;
        return {
          mode,
          mood: mood || null,
          excluded_known_count: 14 + (reroll % 5),
          tracks: rotated,
          mixes
        };
      }
      if (pn === "/api/audio/devices" || (pn === "/api/audio/retry" && method === "POST")) {
        return {
          active_device: p.config.audio_output_device || "default",
          exclusive_active: Boolean(p.config.wasapi_exclusive),
          devices: p.audioDevices
        };
      }
      if (pn === "/api/audio/output" && method === "POST") {
        p.config.audio_output_device = body && body.device_id !== undefined ? body.device_id : null;
        p.config.wasapi_exclusive = Boolean(body && body.exclusive);
        const chosen = p.audioDevices.find((d) => d.id === p.config.audio_output_device);
        const exclusiveActive = Boolean(p.config.wasapi_exclusive && (!chosen || chosen.supports_exclusive));
        snap.output_device = p.config.audio_output_device;
        snap.wasapi_exclusive_active = exclusiveActive;
        this.emit("state", snap);
        return {
          active_device: p.config.audio_output_device || "default",
          exclusive_active: exclusiveActive,
          devices: p.audioDevices
        };
      }
      if (pn === "/api/youtube/home") {
        const hideShorts = p.config.hide_shorts !== false;
        const visible = p.videos.filter((v) => !hideShorts || !v.is_short);
        return {
          sections: [
            { title: "Studio Sessions & 4K Live", items: visible.filter((v) => v.channel_id === "ch_ultrafast") },
            { title: "Systems & Mastering", items: visible.filter((v) => v.channel_id !== "ch_ultrafast") }
          ].filter((s) => s.items.length > 0)
        };
      }
      if (pn === "/api/youtube/search") {
        const q = (url.searchParams.get("q") || "").toLowerCase();
        const hsParam = url.searchParams.get("hide_shorts");
        const hideShorts = hsParam === null ? (p.config.hide_shorts !== false) : hsParam !== "false";
        const items = p.videos.filter((v) => (!hideShorts || !v.is_short) && (!q || `${v.title} ${v.channel}`.toLowerCase().includes(q)));
        return { query: q, items };
      }
      if (pn.startsWith("/api/youtube/streams/")) {
        const id = decodeURIComponent(pn.split("/").pop());
        return {
          video_id: id,
          formats: [
            { itag: 313, height: 2160, width: 3840, fps: 60, bitrate: 18500000, mime_type: 'video/webm; codecs="vp9"', codec: "vp9", is_muxed: false, content_length: 420000000 },
            { itag: 271, height: 1440, width: 2560, fps: 60, bitrate: 9800000, mime_type: 'video/webm; codecs="vp9"', codec: "vp9", is_muxed: false, content_length: 220000000 },
            { itag: 299, height: 1080, width: 1920, fps: 60, bitrate: 4800000, mime_type: 'video/mp4; codecs="avc1.64002a"', codec: "avc1.64002a", is_muxed: false, content_length: 110000000 },
            { itag: 137, height: 1080, width: 1920, fps: 30, bitrate: 3400000, mime_type: 'video/mp4; codecs="avc1.640028"', codec: "avc1.640028", is_muxed: false, content_length: 78000000 },
            { itag: 136, height: 720, width: 1280, fps: 30, bitrate: 1800000, mime_type: 'video/mp4; codecs="avc1.4d401f"', codec: "avc1.4d401f", is_muxed: false, content_length: 42000000 },
            { itag: 135, height: 480, width: 854, fps: 30, bitrate: 950000, mime_type: 'video/mp4; codecs="avc1.4d401e"', codec: "avc1.4d401e", is_muxed: false, content_length: 22000000 },
            { itag: 18, height: 360, width: 640, fps: 30, bitrate: 520000, mime_type: 'video/mp4; codecs="avc1.42001E, mp4a.40.2"', codec: "avc1.42001E", is_muxed: true, content_length: 14000000 }
          ],
          best_audio_itag: 251,
          captions: [
            { lang_code: "en", name: "English", is_asr: false, base_url: this.captionsUrl(id, "en") },
            { lang_code: "ja", name: "日本語", is_asr: false, base_url: this.captionsUrl(id, "ja") }
          ],
          expires_in_secs: 21600
        };
      }
      if (pn.startsWith("/api/youtube/captions/")) {
        const lang = url.searchParams.get("lang") || "en";
        if (lang.startsWith("ja")) {
          return "WEBVTT\n\n00:00.000 --> 00:15.000\nUltraFastYT スタジオへようこそ\n\n00:15.000 --> 00:45.000\nゼロギャップ同期 4K シネマ & 64-bit DSP オーディオ\n\n00:45.000 --> 01:30.000\nネイティブオーディオと完全同期中\n";
        }
        return "WEBVTT\n\n00:00.000 --> 00:15.000\nWelcome to UltraFastYT Studio\n\n00:15.000 --> 00:45.000\nZero-Gap Synced 4K Cinema & 64-bit DSP Audio\n\n00:45.000 --> 01:30.000\nClock-locked to Native Rust Audio Engine\n";
      }
      if (pn.startsWith("/api/youtube/video/")) {
        const id = decodeURIComponent(pn.split("/").pop());
        const video = p.videos.find((v) => v.id === id) || p.videos[0];
        return {
          video,
          related: p.videos.filter((v) => v.id !== video.id),
          has_music_counterpart: true,
          captions: [
            { lang_code: "en", name: "English", is_asr: false, base_url: this.captionsUrl(video.id, "en") },
            { lang_code: "ja", name: "日本語", is_asr: false, base_url: this.captionsUrl(video.id, "ja") }
          ],
          like_count_text: video.like_count_text || "42K",
          subscriber_count_text: video.subscriber_count_text || "180K",
          is_live: Boolean(video.is_live)
        };
      }
      if (pn === "/api/youtube/subscriptions") {
        if (method === "POST" && body) {
          const sub = { channel_id: body.channel_id, name: body.name, avatar_url: body.avatar_url || null, subscribed_at: new Date().toISOString() };
          if (!p.subscriptions.some((s) => s.channel_id === sub.channel_id)) p.subscriptions.push(sub);
          return sub;
        }
        return { subscriptions: p.subscriptions };
      }
      if (pn.startsWith("/api/youtube/subscriptions/") && method === "DELETE") {
        const cid = decodeURIComponent(pn.split("/").pop());
        p.subscriptions = p.subscriptions.filter((s) => s.channel_id !== cid);
        return { ok: true };
      }
      if (pn === "/api/youtube/subscriptions/feed") {
        const hideShorts = p.config.hide_shorts !== false;
        return { items: p.videos.filter((v) => !hideShorts || !v.is_short) };
      }
      if (pn === "/api/youtube/watch-later") {
        if (method === "POST" && body) {
          if (!p.watchLater.some((v) => v.id === body.id)) p.watchLater.unshift(body);
          return { ok: true };
        }
        return { items: p.watchLater };
      }
      if (pn.startsWith("/api/youtube/watch-later/") && method === "DELETE") {
        const vid = decodeURIComponent(pn.split("/").pop());
        p.watchLater = p.watchLater.filter((v) => v.id !== vid);
        return { ok: true };
      }
      if (pn.startsWith("/api/youtube/comments/")) {
        const id = decodeURIComponent(pn.split("/").pop());
        const limit = Math.max(1, Number(url.searchParams.get("limit") || 20));
        const base = [
          {
            id: `cmt_${id}_1`,
            author: "UltraFastYT Studio",
            author_channel_id: "ch_ultrafast",
            avatar_url: p.videos[0].channel_avatar,
            text: "Recorded direct to 2-track analog tape at 48 kHz. Switch between Cinema (V) and Music (Shift+M) anytime without losing a single sample (M mutes).",
            like_count_text: "428",
            published_text: "1 week ago",
            reply_count_text: "12",
            is_creator: true,
            is_verified: true
          },
          {
            id: `cmt_${id}_2`,
            author: "ShibuyaListener",
            author_channel_id: "ch_listener_1",
            avatar_url: null,
            text: "Zero-gap handoff in Synced Native mode with WASAPI Exclusive + BS2B crossfeed sounds super clean.",
            like_count_text: "94",
            published_text: "3 days ago",
            reply_count_text: "2",
            is_creator: false,
            is_verified: false
          }
        ];
        return { comments: base.slice(0, limit) };
      }
      if (pn.startsWith("/api/youtube/channel/") && pn.endsWith("/videos")) {
        const parts = pn.split("/");
        const cid = decodeURIComponent(parts[4] || "");
        const hideShorts = p.config.hide_shorts !== false;
        const items = p.videos.filter((v) => (!cid || v.channel_id === cid) && (!hideShorts || !v.is_short));
        const sub = p.subscriptions.find((s) => s.channel_id === cid);
        const cname = (items[0] && items[0].channel) || (sub && sub.name) || cid || "Channel";
        return { channel_id: cid, channel_name: cname, items };
      }
      if (pn === "/api/youtube/progress") {
        if (method === "POST" && body && body.video_id) {
          const item = {
            video_id: body.video_id,
            position_ms: Math.max(0, Number(body.position_ms) || 0),
            duration_ms: Math.max(0, Number(body.duration_ms) || 0),
            updated_at: new Date().toISOString()
          };
          p.videoProgress = [item, ...p.videoProgress.filter((x) => x.video_id !== item.video_id)].slice(0, 60);
          return { ok: true, item };
        }
        return { items: p.videoProgress };
      }
      if (pn === "/api/player/state") return snap;
      if (pn === "/api/player/play") {
        if (body && body.track) {
          snap.current_track = body.track;
          snap.duration_ms = body.track.duration_ms || 240000;
          snap.palette = p.palettes[body.track.id] || snap.palette;
          const idx = snap.queue.items.findIndex((t) => t.id === body.track.id);
          if (idx >= 0) snap.queue.current_index = idx;
          else {
            snap.queue.items.unshift(body.track);
            snap.queue.current_index = 0;
            snap.queue.revision++;
          }
        }
        if (body && body.video) {
          snap.current_video = body.video;
          snap.duration_ms = body.video.duration_ms || 258000;
        } else if (body && body.video_id && this.normalizeAxis(body.axis) === "youtube") {
          const vid = p.videos.find((v) => v.id === body.video_id) || p.videos[0];
          snap.current_video = vid;
          snap.duration_ms = vid.duration_ms || 258000;
        } else if (body && body.video_id && this.normalizeAxis(body.axis) !== "youtube") {
          const tr = p.tracks.find((t) => t.id === body.video_id) || p.tracks[0];
          snap.current_track = tr;
          snap.duration_ms = tr.duration_ms || 240000;
          snap.palette = p.palettes[tr.id] || snap.palette;
        }
        if (body && body.axis) snap.axis = body.axis;
        if (this.normalizeAxis(snap.axis) === "youtube") {
          snap.sync_epoch = (snap.sync_epoch || 0) + 1;
          snap.video_mode = p.config.video_sync_native_audio ? "synced_native" : "muxed_browser";
          snap.audio_media_id = snap.current_video ? snap.current_video.id : null;
        } else {
          snap.video_mode = null;
          snap.audio_media_id = snap.current_track ? snap.current_track.id : null;
        }
        snap.position_ms = (body && typeof body.position_ms === "number") ? body.position_ms : 0;
        snap.status = { state: "playing" };
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/player/prefetch") {
        return { ok: true, id: (body && body.id) || null, is_video: Boolean(body && body.is_video) };
      }
      if (pn === "/api/player/video-ended") {
        const epoch = body && body.sync_epoch;
        if (this.normalizeAxis(snap.axis) === "youtube" && (!epoch || epoch === snap.sync_epoch)) {
          snap.status = { state: "paused" };
          this.emit("state", snap);
        }
        return snap;
      }
      if (pn === "/api/player/sleep-timer") {
        if (method === "POST" && body) {
          const mode = body.mode || "off";
          if (mode === "off") {
            p.sleepTimer = { active: false, mode: "off", remaining_ms: 0, fading: false };
          } else if (mode === "end_of_track") {
            const rem = Math.max(0, (snap.duration_ms || 0) - (snap.position_ms || 0));
            p.sleepTimer = { active: true, mode: "end_of_track", remaining_ms: rem, fading: false };
          } else {
            const mins = Math.max(1, Number(body.minutes) || 15);
            p.sleepTimer = { active: true, mode: "countdown", remaining_ms: mins * 60000, fading: false };
          }
        }
        return { ...p.sleepTimer };
      }
      if (pn === "/api/player/play-file" && method === "POST" && body && body.path) {
        const rawPath = String(body.path);
        const fileName = rawPath.split(/[\\/]/).pop() || "Local Audio";
        const title = fileName.replace(/\.[^.]+$/, "");
        const localTrack = {
          id: `local_${Date.now()}`,
          title,
          artist: "Local File",
          artist_id: null,
          album: rawPath,
          album_id: null,
          duration_ms: 240000,
          thumbnail_url: svgArt("#23478f", "#7eb7eb", "LOCAL"),
          is_explicit: false,
          is_liked: false,
          is_cached: true,
          source: "local"
        };
        snap.axis = "music";
        snap.video_mode = null;
        snap.current_track = localTrack;
        snap.audio_media_id = localTrack.id;
        snap.duration_ms = localTrack.duration_ms;
        snap.position_ms = 0;
        snap.status = { state: "playing" };
        snap.queue.items.unshift(localTrack);
        snap.queue.revision++;
        snap.queue.current_index = 0;
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/player/pause") { snap.status = { state: "paused" }; this.emit("state", snap); return snap; }
      if (pn === "/api/player/resume") { snap.status = { state: "playing" }; this.emit("state", snap); return snap; }
      if (pn === "/api/player/next" || pn === "/api/player/prev") {
        const len = snap.queue.items.length;
        if (!len) return snap;
        const cur = snap.queue.current_index ?? 0;
        const nextIdx = pn.endsWith("next") ? (cur + 1) % len : (cur - 1 + len) % len;
        snap.queue.current_index = nextIdx;
        snap.current_track = snap.queue.items[nextIdx];
        snap.duration_ms = snap.current_track.duration_ms;
        snap.position_ms = 0;
        snap.palette = p.palettes[snap.current_track.id] || snap.palette;
        snap.status = { state: "playing" };
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/player/seek") {
        snap.position_ms = body.position_ms || 0;
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/player/volume") {
        if (typeof body.volume === "number") snap.volume = body.volume;
        if (typeof body.muted === "boolean") snap.muted = body.muted;
        if (typeof body.playback_rate === "number") snap.playback_rate = body.playback_rate;
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/player/eq") {
        snap.eq = { ...snap.eq, ...body };
        p.config.eq = snap.eq;
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/player/ab-loop") {
        if (body.clear) snap.ab_loop = null;
        else if (typeof body.a_ms === "number" && typeof body.b_ms === "number") snap.ab_loop = [body.a_ms, body.b_ms];
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/player/sync-position" && method === "POST") {
        if (body && typeof body.position_ms === "number") {
          snap.position_ms = Math.max(0, Math.round(body.position_ms));
        }
        return { ok: true, position_ms: snap.position_ms };
      }
      if (pn === "/api/player/autoplay" && method === "PUT") {
        const queue = snap.queue;
        queue.autoplay_radio = Boolean(body?.on);
        p.config.autoplay_radio = queue.autoplay_radio;
        if (!queue.autoplay_radio && queue.radio_from != null) {
          queue.items.length = Math.max(queue.radio_from, (queue.current_index ?? -1) + 1);
          if (queue.radio_from >= queue.items.length) queue.radio_from = null;
          queue.revision++;
        }
        this.emit("state", snap);
        return queue;
      }
      if (pn === "/api/player/radio" && method === "POST") {
        const track = body.track;
        const similar = p.tracks.filter((item) => item.id !== track.id);
        snap.axis = "music";
        snap.current_video = null;
        snap.current_track = track;
        snap.audio_media_id = track.id;
        snap.duration_ms = track.duration_ms || 0;
        snap.position_ms = 0;
        snap.status = { state: "playing" };
        snap.palette = p.palettes[track.id] || snap.palette;
        Object.assign(snap.queue, { items: [track, ...similar], current_index: 0, radio_from: similar.length ? 1 : null });
        snap.queue.revision++;
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/queue/play-next" && method === "POST") {
        const tr = body && (body.track || body);
        if (tr && tr.id) {
          const insertAt = (snap.queue.current_index ?? -1) + 1;
          snap.queue.revision++;
          snap.queue.items.splice(insertAt, 0, tr);
          this.emit("state", snap);
        }
        return snap.queue;
      }
      if (pn === "/api/player/queue/jump" && method === "POST") {
        const { index, revision } = body;
        const q = snap.queue;
        if (!Number.isInteger(index) || !q.items[index] ||
            (revision != null && q.revision !== revision)) throw new Error("queue_changed");
        q.current_index = index;
        snap.axis = "music";
        snap.current_video = null;
        snap.video_mode = null;
        snap.current_track = q.items[index];
        snap.audio_media_id = snap.current_track.id;
        snap.duration_ms = snap.current_track.duration_ms || 0;
        snap.palette = p.palettes[snap.current_track.id] || snap.palette;
        snap.position_ms = 0;
        snap.status = { state: "playing" };
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/player/queue") {
        if (method === "DELETE") {
          snap.queue.items = [];
          snap.queue.current_index = null;
          snap.queue.revision++;
          this.emit("state", snap);
          return snap.queue;
        }
        if (method === "POST" && body) {
          if (typeof body.shuffle === "boolean" && snap.queue.shuffle !== body.shuffle) {
            snap.queue.shuffle = body.shuffle;
            snap.queue.revision++;
          }
          if (body.repeat) snap.queue.repeat = body.repeat;
          if (typeof body.autoplay_radio === "boolean") snap.queue.autoplay_radio = body.autoplay_radio;
          if (Array.isArray(body.tracks) && body.tracks.length > 0) {
            snap.queue.revision += body.play_now ? 1 : body.tracks.length;
            if (body.play_now) {
              const first = body.tracks[0];
              snap.current_track = first;
              snap.duration_ms = first.duration_ms || 240000;
              snap.position_ms = 0;
              snap.status = { state: "playing" };
              snap.palette = p.palettes[first.id] || snap.palette;
              snap.queue.items = body.tracks.slice();
              snap.queue.current_index = 0;
            } else {
              snap.queue.items.push(...body.tracks);
            }
          }
        } else if (method === "PUT" && body) {
          const { from_index: from, to_index: to, revision } = body;
          const q = snap.queue;
          if (![from, to].every(i => Number.isInteger(i) && q.items[i]) ||
              (revision != null && q.revision !== revision)) throw new Error("queue_changed");
          if (from !== to) {
            const [moved] = q.items.splice(from, 1);
            q.items.splice(to, 0, moved);
            if (q.current_index === from) q.current_index = to;
            else if (from < q.current_index && to >= q.current_index) q.current_index--;
            else if (from > q.current_index && to <= q.current_index && q.current_index != null) q.current_index++;
            q.revision++;
          }
        }
        this.emit("state", snap);
        return snap.queue;
      }
      if (pn === "/api/player/queue/undo" && method === "POST") {
        const q = snap.queue, removed = p.lastRemoval;
        if (!removed || removed.revision !== q.revision || body?.revision !== q.revision) throw new Error("queue_changed");
        p.lastRemoval = null;
        q.items.splice(removed.index, 0, removed.track);
        q.revision++;
        if (q.current_index != null && q.current_index >= removed.index) q.current_index++;
        if (q.items.length === 1 && removed.wasCurrent) {
          q.current_index = 0;
          snap.current_track = removed.track;
          snap.duration_ms = removed.track.duration_ms;
        }
        this.emit("state", snap);
        return q;
      }
      if (pn.startsWith("/api/player/queue/") && method === "DELETE") {
        const q = snap.queue;
        const index = Number(pn.split("/").pop());
        if (!Number.isInteger(index) || !q.items[index] ||
            (url.searchParams.has("revision") && q.revision !== Number(url.searchParams.get("revision")))) {
          throw new Error("queue_changed");
        }
        const wasCurrent = index === q.current_index;
        const [track] = q.items.splice(index, 1);
        p.lastRemoval = { index, track, wasCurrent, revision: ++q.revision };
        if (wasCurrent) {
          q.current_index = q.items.length ? Math.min(index, q.items.length - 1) : null;
          snap.current_track = q.items[q.current_index] || null;
          snap.position_ms = 0;
          snap.duration_ms = snap.current_track?.duration_ms || 0;
          if (!snap.current_track) snap.status = { state: "stopped" };
        } else if (q.current_index > index) q.current_index--;
        this.emit("state", snap);
        return q;
      }
      if (pn === "/api/axis" && method === "POST" && body && body.axis) {
        snap.axis = this.normalizeAxis(body.axis);
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/handoff") {
        const fromAxis = snap.axis;
        snap.axis = body.to_axis;
        if (typeof body.position_ms === "number") snap.position_ms = body.position_ms;
        if (this.normalizeAxis(body.to_axis) === "youtube") {
          const vid = p.videos.find((v) => v.id === body.media_id) || p.videos[0];
          snap.current_video = vid;
          snap.duration_ms = vid.duration_ms;
          snap.sync_epoch = (snap.sync_epoch || 0) + 1;
          snap.video_mode = p.config.video_sync_native_audio ? "synced_native" : "muxed_browser";
          snap.audio_media_id = vid.id;
        } else {
          const tr = p.tracks.find((t) => t.id === body.media_id) || snap.current_track || p.tracks[0];
          snap.current_track = tr;
          snap.duration_ms = tr.duration_ms;
          snap.status = { state: "playing" };
          snap.video_mode = null;
          snap.audio_media_id = tr.id;
        }
        this.emit("handoff", { from_axis: fromAxis, to_axis: snap.axis, media_id: body.media_id || "", position_ms: snap.position_ms, was_playing: true });
        this.emit("state", snap);
        return snap;
      }
      if (pn === "/api/library/liked") {
        if (method === "POST" && body && body.track) {
          const tr = p.tracks.find((t) => t.id === body.track.id);
          let liked;
          if (tr) {
            liked = tr.is_liked = !tr.is_liked;
          } else {
            p.tracks.unshift({ ...body.track, is_liked: true });
            liked = true;
          }
          if (snap.current_track && snap.current_track.id === body.track.id) snap.current_track.is_liked = liked;
          return { liked };
        }
        return { tracks: p.tracks.filter((t) => t.is_liked) };
      }
      if (pn === "/api/library/playlists") {
        if (method === "POST" && body) {
          const pl = {
            id: `pl_${Date.now()}`,
            name: body.name,
            description: body.description || null,
            cover_url: p.tracks[0].thumbnail_url,
            tracks: body.tracks || [],
            created_at: new Date().toISOString(),
            updated_at: new Date().toISOString()
          };
          p.playlists.unshift(pl);
          return pl;
        }
        return { playlists: p.playlists };
      }
      if (pn.startsWith("/api/library/playlists/") && pn.endsWith("/tracks") && method === "POST") {
        const pid = pn.split("/")[4];
        const pl = p.playlists.find((x) => x.id === pid);
        if (pl && body && body.track) pl.tracks.push(body.track);
        return pl || p.playlists[0];
      }
      if (pn.startsWith("/api/library/playlists/") && pn.includes("/tracks/") && method === "DELETE") {
        const parts = pn.split("/");
        const pid = decodeURIComponent(parts[4] || "");
        const tid = decodeURIComponent(parts[6] || "");
        const pl = p.playlists.find((x) => x.id === pid);
        if (pl && Array.isArray(pl.tracks)) {
          const idx = pl.tracks.findIndex((t) => t && t.id === tid);
          if (idx >= 0) pl.tracks.splice(idx, 1);
        }
        return pl || { ok: true };
      }
      if (pn.startsWith("/api/library/playlists/") && method === "DELETE") {
        const pid = pn.split("/")[4];
        p.playlists = p.playlists.filter((x) => x.id !== pid);
        return { ok: true };
      }
      if (pn === "/api/library/history") return { tracks: p.tracks };
      if (pn === "/api/library/stats") {
        return {
          total_plays: 428,
          total_listen_ms: 428 * 246000,
          top_artists: [
            { artist: "Nujabes", play_count: 142, total_ms: 142 * 252000 },
            { artist: "Haruka Nakamura", play_count: 96, total_ms: 96 * 234000 },
            { artist: "Ryuichi Sakamoto", play_count: 74, total_ms: 74 * 267000 },
            { artist: "Lamp", play_count: 58, total_ms: 58 * 291000 }
          ],
          top_tracks: p.tracks.slice(0, 4).map((track, idx) => ({ track, play_count: 68 - idx * 14 })),
          daily_counts: p.dailyCounts
        };
      }
      if (pn === "/api/library/cache") {
        if (method === "DELETE") {
          return { entry_count: 0, total_bytes: 0, max_bytes: p.config.cache_max_mb * 1024 * 1024, cache_dir: "%LOCALAPPDATA%\\rytm\\cache" };
        }
        return { entry_count: 42, total_bytes: 348 * 1024 * 1024, max_bytes: p.config.cache_max_mb * 1024 * 1024, cache_dir: "%LOCALAPPDATA%\\rytm\\cache" };
      }
      if (pn === "/api/sheetsage/status" || (method === "POST" && (pn === "/api/sheetsage/start" || pn === "/api/sheetsage/stop"))) {
        if (method === "POST") p.sheetsageRunning = pn.endsWith("/start");
        return {
          installed: true,
          running: p.sheetsageRunning,
          busy: false,
          managed_by_app: true,
          endpoint: p.config.sheetsage.endpoint,
          device: p.sheetsageRunning ? "Preview" : null,
          model_name: "SheetSage2 (preview data)",
          engine_label: "SheetSage2 (Local)",
          license: "CC BY-NC 4.0 (Non-Commercial)",
          install_hint: "scripts/install-sheetsage2.ps1"
        };
      }
      if (pn.startsWith("/api/tracks/") && pn.endsWith("/chord-chart") && method === "GET") {
        const trackId = decodeURIComponent(pn.slice("/api/tracks/".length, -"/chord-chart".length));
        if (url.searchParams.get("transcribe") === "true") p.chordCharts.add(trackId);
        if (!p.chordCharts.has(trackId)) return null;
        const track = p.tracks.find((t) => t.id === trackId) || snap.current_track;
        return { track_id: trackId, stage: "ready", chart: previewChordChart(Math.max(30000, Number(track?.duration_ms) || 240000)) };
      }
      if (pn.startsWith("/api/lyrics/")) {
        const segments = pn.split("/");
        const id = decodeURIComponent(segments[3]);
        if (segments[4] === "instrumental" && method === "PUT") {
          if (body?.instrumental) p.instrumentalTracks.add(id);
          else p.instrumentalTracks.delete(id);
        }
        if (p.instrumentalTracks.has(id)) {
          return { track_id: id, synced: false, instrumental: true, source: "manual", lines: [], plain: null };
        }
        return {
          track_id: id,
          synced: true,
          instrumental: false,
          source: "LRCLIB",
          lines: [
            { time_ms: 0, end_ms: 14000, text: "Neon reflections soften on midnight rain", translation: "真夜中の雨にネオンの残光が滲む" },
            { time_ms: 14000, end_ms: 28000, text: "Needle drops gently onto smoked obsidian", translation: "黒曜石の盤面に静かに針が落ちる" },
            { time_ms: 28000, end_ms: 44000, text: "Forty-eight kilohertz of quiet Tokyo air", translation: "48kHzの澄み渡る東京の夜の空気" },
            { time_ms: 44000, end_ms: 62000, text: "Warm vinyl chords drifting through glass", translation: "温かなレコードの和音がガラス越しに漂う" },
            { time_ms: 62000, end_ms: 82000, text: "No heavy engines, only pure acoustic light", translation: "重さのないエンジン、ただ純粋な音の響きだけ" },
            { time_ms: 82000, end_ms: 108000, text: "Every harmonic rings clear till dawn arrives", translation: "夜明けまで、すべての倍音が澄んで響く" }
          ],
          plain: null
        };
      }
      if (pn.startsWith("/api/tracks/") && pn.endsWith("/waveform") && method === "GET") {
        const trackId = decodeURIComponent(pn.slice("/api/tracks/".length, -"/waveform".length));
        const tr = p.tracks.find((t) => t.id === trackId) || snap.current_track;
        const dur = Math.max(30000, Number(tr && tr.duration_ms) || 240000);
        let seed = 2166136261;
        for (let i = 0; i < trackId.length; i++) {
          seed = Math.imul(seed ^ trackId.charCodeAt(i), 16777619) >>> 0;
        }
        const binCount = 140;
        const binWidthMs = Math.max(1, Math.round(dur / binCount));
        const sections = [
          { start_ms: 0, end_ms: Math.round(dur * 0.12), kind: "intro", intensity: 92 },
          { start_ms: Math.round(dur * 0.12), end_ms: Math.round(dur * 0.34), kind: "verse", intensity: 146 },
          { start_ms: Math.round(dur * 0.34), end_ms: Math.round(dur * 0.56), kind: "chorus", intensity: 228 },
          { start_ms: Math.round(dur * 0.56), end_ms: Math.round(dur * 0.68), kind: "bridge", intensity: 134 },
          { start_ms: Math.round(dur * 0.68), end_ms: Math.round(dur * 0.88), kind: "drop", intensity: 248 },
          { start_ms: Math.round(dur * 0.88), end_ms: dur, kind: "outro", intensity: 88 }
        ];
        const peaks = new Array(binCount);
        const low = new Array(binCount);
        const mid = new Array(binCount);
        const high = new Array(binCount);
        const vocal = new Array(binCount);
        for (let i = 0; i < binCount; i++) {
          const tMs = (i + 0.5) * binWidthMs;
          const sec = sections.find((s) => tMs >= s.start_ms && tMs <= s.end_ms) || sections[1];
          const secGain = sec.intensity / 255;
          const phase = i * 0.37 + (seed % 97) * 0.11;
          const mod = 0.55 + 0.45 * Math.abs(Math.sin(phase) * Math.cos(phase * 0.43));
          const pVal = Math.max(18, Math.min(255, Math.round(255 * secGain * (0.45 + 0.55 * mod))));
          const lVal = Math.max(12, Math.min(255, Math.round(pVal * (0.72 + 0.28 * Math.abs(Math.sin(i * 0.29 + 0.4))))));
          const mVal = Math.max(12, Math.min(255, Math.round(pVal * (0.68 + 0.32 * Math.abs(Math.cos(i * 0.41 + 1.1))))));
          const hVal = Math.max(8, Math.min(255, Math.round(pVal * (0.42 + 0.52 * Math.abs(Math.sin(i * 0.73 + 2.0))))));
          const vVal = sec.kind === "verse" || sec.kind === "chorus" ? Math.round(mVal * 0.88) : Math.round(mVal * 0.35);
          peaks[i] = pVal;
          low[i] = lVal;
          mid[i] = mVal;
          high[i] = hVal;
          vocal[i] = Math.min(255, vVal);
        }
        const bpm = 92 + (seed % 38);
        const beatOffsetMs = 120 + (seed % 180);
        const beatStepMs = 60000 / bpm;
        const beatTimesMs = [];
        for (let ms = beatOffsetMs; ms <= dur; ms += beatStepMs) {
          beatTimesMs.push(Math.round(ms));
        }
        return {
          version: 1,
          revision: 1,
          duration_ms: dur,
          covered_ms: dur,
          bin_width_ms: binWidthMs,
          is_complete: true,
          peaks,
          low,
          mid,
          high,
          vocal,
          bpm,
          beat_offset_ms: beatOffsetMs,
          beat_times_ms: beatTimesMs,
          sections,
          peak_drop_ms: sections[4].start_ms,
          climax_ms: Math.round((sections[4].start_ms + sections[4].end_ms) / 2),
          dynamic_range_db: 9.2
        };
      }
      if (pn.startsWith("/api/sponsorblock/")) {
        return {
          segments: [
            { uuid: "sb_intro", category: "intro", start_ms: 0, end_ms: 12000, action_type: "skip" },
            { uuid: "sb_sponsor", category: "sponsor", start_ms: 128000, end_ms: 152000, action_type: "skip" },
            { uuid: "sb_outro", category: "outro", start_ms: 236000, end_ms: 258000, action_type: "skip" }
          ]
        };
      }
      if (pn === "/api/ai/config") {
        if (method === "PUT" && body) {
          p.aiConfig = { ...p.aiConfig, ...body };
        }
        return { ...p.aiConfig };
      }
      if (pn === "/api/ai/credentials") {
        if (method === "POST" && body) {
          p.aiConfig = {
            ...p.aiConfig,
            provider: body.provider || p.aiConfig.provider,
            model: body.model !== undefined ? body.model : p.aiConfig.model,
            base_url: body.base_url !== undefined ? body.base_url : p.aiConfig.base_url,
            has_credentials: true,
            connected: true
          };
          return { ok: true, ...p.aiConfig };
        }
        if (method === "DELETE") {
          p.aiConfig = { ...p.aiConfig, has_credentials: false, connected: false };
          return { ok: true, ...p.aiConfig };
        }
      }
      if (pn === "/api/ai/oauth/start" && method === "POST") {
        const targetProvider = (body && body.provider) || "codex_cli";
        p.aiConfig = {
          ...p.aiConfig,
          provider: targetProvider,
          model: (body && body.model) || p.aiConfig.model,
          has_credentials: true,
          connected: true
        };
        return {
          ok: true,
          mode: "preview",
          provider: targetProvider,
          connected: true,
          already_logged_in: targetProvider === "codex_cli",
          message:
            targetProvider === "codex_cli"
              ? "Preview mode: Codex CLI authenticated."
              : "Preview mode: simulated OAuth PKCE flow.",
          config: { ...p.aiConfig }
        };
      }
      if (pn === "/api/ai/test" && method === "POST") {
        return {
          ok: true,
          mode: "preview",
          provider: (body && body.provider) || p.aiConfig.provider,
          model: (body && body.model) || p.aiConfig.model,
          message: "Preview mode: connection test succeeded."
        };
      }
      if (pn === "/api/ai/ollama/models" && method === "GET") {
        return {
          ok: true,
          mode: "preview",
          reachable: true,
          base_url: url.searchParams.get("base_url") || "http://127.0.0.1:11434/v1",
          models: ["gpt-oss:20b", "llama3.2", "qwen2.5:7b", "gemma3:4b"]
        };
      }
      if (pn === "/api/ai/cancel" && method === "POST") {
        return { ok: true, mode: "preview", run_id: body ? (body.run_id ?? null) : null };
      }
      if (pn === "/api/ai/run" && method === "POST") {
        return {
          ok: true,
          mode: "preview",
          reply: "Preview mode: AI Copilot ran locally without a live backend.",
          steps: [
            {
              id: `preview_step_${Date.now()}`,
              tool: "ui_snapshot",
              status: "ok",
              detail: "Preview mock response"
            }
          ]
        };
      }
      if (pn === "/api/ui/command" && method === "POST") {
        return { ok: true, preview: true, action: body || null };
      }
      if (pn === "/api/ui/command-result" && method === "POST") {
        return { ok: true, preview: true, request_id: body ? (body.request_id ?? null) : null };
      }
      if (pn === "/api/library/cloud-playlists") {
        if (method === "POST" && body) {
          const id = `cloud_pl_${Date.now()}`;
          const title = body.title || body.name || "New Cloud Playlist";
          const videoIds = Array.isArray(body.video_ids) ? body.video_ids : [];
          const initialTracks = videoIds
            .map((vid) => p.tracks.find((t) => t.id === vid))
            .filter(Boolean);
          const pl = {
            id,
            title,
            subtitle: `YouTube Music · ${initialTracks.length} tracks`,
            thumbnail_url: (initialTracks[0] && initialTracks[0].thumbnail_url) || p.tracks[0].thumbnail_url
          };
          p.cloudPlaylists.unshift(pl);
          p.cloudPlaylistTracks[id] = initialTracks;
          return { ok: true, playlist: pl, ...pl };
        }
        return { playlists: p.auth.signed_in ? p.cloudPlaylists : [] };
      }
      if (pn.startsWith("/api/library/cloud-playlists/") && pn.endsWith("/tracks") && method === "POST") {
        const pid = decodeURIComponent(pn.split("/")[4] || "");
        const list = (p.cloudPlaylistTracks[pid] = p.cloudPlaylistTracks[pid] || []);
        const videoIds = Array.isArray(body && body.video_ids)
          ? body.video_ids
          : (body && body.video_id ? [body.video_id] : []);
        for (const vid of videoIds) {
          const tr = p.tracks.find((t) => t.id === vid) || {
            id: String(vid),
            title: `Track ${vid}`,
            artist: "YouTube Music",
            duration_ms: 210000,
            thumbnail_url: p.tracks[0].thumbnail_url,
            source: "youtube_music"
          };
          if (!list.some((t) => t.id === tr.id)) list.push(tr);
        }
        const meta = p.cloudPlaylists.find((pl) => pl.id === pid);
        if (meta) meta.subtitle = `YouTube Music · ${list.length} tracks`;
        return { ok: true, playlist_id: pid, tracks: list };
      }
      if (pn.startsWith("/api/library/cloud-playlists/") && pn.includes("/tracks/") && method === "DELETE") {
        const parts = pn.split("/");
        const pid = decodeURIComponent(parts[4] || "");
        const vid = decodeURIComponent(parts[6] || "");
        if (Array.isArray(p.cloudPlaylistTracks[pid])) {
          p.cloudPlaylistTracks[pid] = p.cloudPlaylistTracks[pid].filter((t) => t && t.id !== vid);
        }
        const meta = p.cloudPlaylists.find((pl) => pl.id === pid);
        if (meta) {
          const count = (p.cloudPlaylistTracks[pid] || []).length;
          meta.subtitle = `YouTube Music · ${count} tracks`;
        }
        return { ok: true, playlist_id: pid, removed_video_id: vid };
      }
      return {};
    }
  }

  RYTM.api = new RytmClient();
  RYTM.svgArt = svgArt;
})();
