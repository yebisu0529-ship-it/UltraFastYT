(() => {
  const RYTM = (window.RYTM = window.RYTM || {});

  const DICT = {
    en: {
      axis_music: "Music",
      axis_youtube: "YouTube",
      search_prompt: "Search or paste URL...",
      nav_discover: "Discover",
      nav_home: "Listen Now",
      nav_explore: "Explore & Charts",
      nav_stage: "Immersive Stage",
      nav_eq: "10-Band EQ",
      nav_library: "Library",
      nav_liked: "Liked Songs",
      nav_playlists: "Playlists",
      nav_history: "History",
      nav_stats: "Stats Heatmap",
      nav_cache: "LRU Cache",
      yt_cinema: "Cinema Player",
      yt_subs: "Subscriptions",
      yt_watch_later: "Watch Later",
      queue_title: "Up Next Queue",
      queue_drag_hint: "Drag tracks to reorder",
      smart_radio: "Infinite Smart Radio",
      smart_radio_desc: "Auto-append similar tracks",
      settings_title: "Settings",
      shortcuts_title: "Shortcuts",
      play_now: "Play Now",
      start_radio: "Smart Radio",
      quick_picks: "Quick Picks",
      featured_playlists: "Featured Playlists",
      charts_title: "Explore & Global Charts",
      top_tracks: "Top Tracks",
      trending_videos: "Trending Music Videos",
      genres: "Genres",
      stage_title: "Immersive Stage",
      lyrics_title: "Synced Lyrics",
      lyrics_unsynced: "Plain Lyrics",
      lyrics_empty: "No lyrics found for this track yet.",
      viz_silk: "Silk Ribbon",
      viz_bars: "Harmonic Bars",
      viz_vinyl: "Radial Vinyl",
      viz_off: "Off",
      eq_title: "10-Band Parametric EQ Studio",
      eq_enable: "DSP Equalizer",
      eq_loudness: "Loudness Normalization (-14 LUFS)",
      eq_crossfade: "Gapless / Crossfade",
      eq_bass: "Sub Bass Boost",
      eq_reset: "Reset Flat",
      liked_title: "Liked Songs",
      playlists_title: "Local Playlists",
      create_playlist: "New Playlist",
      playlist_name_placeholder: "Playlist name...",
      export_m3u8: "Export M3U8",
      export_json: "Export JSON",
      delete: "Delete",
      history_title: "Listening History",
      stats_title: "Listening Telemetry & Heatmap",
      stats_total_plays: "Total Plays",
      stats_total_time: "Listening Time",
      stats_top_artists: "Top Artists",
      stats_top_tracks: "Top Tracks",
      stats_heatmap: "Daily Listening Activity",
      cache_title: "Offline LRU Audio Cache",
      cache_entries: "Cached Tracks",
      cache_used: "Storage Used",
      cache_limit: "Cache Cap",
      cache_dir: "Cache Directory",
      cache_clear: "Purge Cache",
      cache_cleared: "Audio cache cleared.",
      yt_search_placeholder: "Search YouTube videos or paste URL...",
      yt_hide_shorts: "Hide Shorts",
      yt_handoff_music: "Switch to Music (M)",
      yt_chapters: "Chapters",
      yt_related: "Related Videos",
      yt_transcript: "Description & Chapters",
      yt_subscribe: "Subscribe",
      yt_subscribed: "Subscribed",
      yt_save_later: "Watch Later",
      yt_saved: "Saved",
      yt_ab_set_a: "Set A",
      yt_ab_set_b: "Set B",
      yt_ab_clear: "Clear A-B",
      yt_toggle_drawer: "Drawer",
      yt_empty_subs: "No channel subscriptions yet. Subscribe from any video.",
      yt_empty_later: "Watch Later queue is empty.",
      yt_disabled_msg: "RustYoutube axis is disabled in settings or build flags.",
      cmd_placeholder: "Search Music, Library, YouTube, actions, or paste URL...",
      cmd_url_play: "Play pasted URL directly",
      cmd_group_actions: "Quick Actions",
      cmd_group_themes: "KODAMA Themes",
      cmd_group_music: "YouTube Music",
      cmd_group_library: "Local Library",
      cmd_group_youtube: "RustYoutube",
      sponsor_skipped: "SponsorBlock skipped {cat} (saved {sec}s)",
      handoff_done: "Handed off to {axis} at {time}",
      setting_theme: "KODAMA Theme",
      setting_locale: "Language",
      setting_youtube_axis: "Enable RustYoutube Cinema Axis",
      setting_audio_engine: "Audio Engine",
      setting_audio_quality: "Stream Quality",
      setting_sb_music: "SponsorBlock Auto-Skip (Music Non-Music Sections)",
      setting_sb_video: "SponsorBlock Video Categories",
      setting_discord: "Discord Rich Presence",
      setting_tray: "Hibernate WebView on Tray Minimize (~12 MB RAM)",
      setting_hide_shorts: "Hide YouTube Shorts by Default",
      setting_cache_max: "Max Audio Cache (MB)",
      setting_invidious: "Invidious Fallback URL (optional)",
      setting_ytdlp: "yt-dlp Binary Path (optional)",
      setting_cookies: "Cookies File Path (optional)",
      save_settings: "Save Settings",
      settings_saved: "Settings saved.",
      preview_mode_badge: "Standalone Preview",
      empty_queue: "Queue is empty. Play any track to begin.",
      add_to_queue: "Queue",
      add_to_playlist: "Add to Playlist",
      play_video_axis: "Watch Video (V)"
    },
    ja: {
      axis_music: "Music",
      axis_youtube: "YouTube",
      search_prompt: "楽曲・動画を検索、またはURLを貼付...",
      nav_discover: "ディスカバー",
      nav_home: "今すぐ聴く",
      nav_explore: "エクスプローラー",
      nav_stage: "没入ステージ",
      nav_eq: "10バンドEQ",
      nav_library: "ライブラリ",
      nav_liked: "高評価した曲",
      nav_playlists: "プレイリスト",
      nav_history: "再生履歴",
      nav_stats: "再生統計",
      nav_cache: "LRUキャッシュ",
      yt_cinema: "シネマ再生",
      yt_subs: "登録チャンネル",
      yt_watch_later: "後で見る",
      queue_title: "再生キュー",
      queue_drag_hint: "ドラッグで曲順を並べ替え",
      smart_radio: "無限スマートラジオ",
      smart_radio_desc: "関連トラックを自動追加",
      settings_title: "設定",
      shortcuts_title: "ショートカット",
      play_now: "今すぐ再生",
      start_radio: "スマートラジオ",
      quick_picks: "クイックピック",
      featured_playlists: "注目プレイリスト",
      charts_title: "エクスプローラー & チャート",
      top_tracks: "トップトラック",
      trending_videos: "急上昇ミュージックビデオ",
      genres: "ジャンル",
      stage_title: "没入ステージ",
      lyrics_title: "同期歌詞",
      lyrics_unsynced: "プレーン歌詞",
      lyrics_empty: "この曲の歌詞はまだ見つかりませんでした。",
      viz_silk: "シルクリボン",
      viz_bars: "ハーモニックバー",
      viz_vinyl: "ラジアルレコード",
      viz_off: "オフ",
      eq_title: "10バンド パラメトリックEQスタジオ",
      eq_enable: "DSPイコライザー",
      eq_loudness: "ラウドネス正規化 (-14 LUFS)",
      eq_crossfade: "クロスフェード",
      eq_bass: "サブベースブースト",
      eq_reset: "フラットに戻す",
      liked_title: "高評価した曲",
      playlists_title: "ローカルプレイリスト",
      create_playlist: "新規作成",
      playlist_name_placeholder: "プレイリスト名...",
      export_m3u8: "M3U8出力",
      export_json: "JSON出力",
      delete: "削除",
      history_title: "再生履歴",
      stats_title: "リスニング統計 & ヒートマップ",
      stats_total_plays: "累計再生回数",
      stats_total_time: "累計再生時間",
      stats_top_artists: "トップアーティスト",
      stats_top_tracks: "よく聴く曲",
      stats_heatmap: "日別リスニング活動",
      cache_title: "オフラインLRUオーディオキャッシュ",
      cache_entries: "キャッシュ曲数",
      cache_used: "使用容量",
      cache_limit: "容量上限",
      cache_dir: "保存ディレクトリ",
      cache_clear: "キャッシュ消去",
      cache_cleared: "オーディオキャッシュを消去しました。",
      yt_search_placeholder: "YouTube動画を検索、またはURLを貼付...",
      yt_hide_shorts: "ショートを非表示",
      yt_handoff_music: "Musicへ引継ぎ (M)",
      yt_chapters: "チャプター",
      yt_related: "関連動画",
      yt_transcript: "概要・チャプター",
      yt_subscribe: "チャンネル登録",
      yt_subscribed: "登録済み",
      yt_save_later: "後で見る",
      yt_saved: "保存済み",
      yt_ab_set_a: "A点設定",
      yt_ab_set_b: "B点設定",
      yt_ab_clear: "A-B解除",
      yt_toggle_drawer: "ドロワー",
      yt_empty_subs: "登録チャンネルはまだありません。動画から登録できます。",
      yt_empty_later: "「後で見る」は空です。",
      yt_disabled_msg: "RustYoutube軸は設定またはビルドオプションで無効化されています。",
      cmd_placeholder: "Music・ライブラリ・YouTube・操作を検索、URL貼付で即再生...",
      cmd_url_play: "貼り付けたURLを再生",
      cmd_group_actions: "クイック操作",
      cmd_group_themes: "KODAMAテーマ",
      cmd_group_music: "YouTube Music",
      cmd_group_library: "ローカルライブラリ",
      cmd_group_youtube: "RustYoutube",
      sponsor_skipped: "SponsorBlockが{cat}をスキップ ({sec}秒節約)",
      handoff_done: "{axis}へ {time} からシームレス引継ぎ",
      setting_theme: "KODAMAテーマ",
      setting_locale: "表示言語",
      setting_youtube_axis: "RustYoutubeシネマ軸を有効化",
      setting_audio_engine: "オーディオエンジン",
      setting_audio_quality: "ストリーム音質",
      setting_sb_music: "SponsorBlock自動スキップ (音楽の非楽曲区間)",
      setting_sb_video: "SponsorBlock対象カテゴリ (動画)",
      setting_discord: "Discord Rich Presence",
      setting_tray: "トレイ格納時にWebViewを休止 (~12MB RAM)",
      setting_hide_shorts: "デフォルトでYouTubeショートを非表示",
      setting_cache_max: "キャッシュ上限 (MB)",
      setting_invidious: "InvidiousフォールバックURL (任意)",
      setting_ytdlp: "yt-dlpパス (任意)",
      setting_cookies: "Cookiesファイルパス (任意)",
      save_settings: "設定を保存",
      settings_saved: "設定を保存しました。",
      preview_mode_badge: "スタンドアロンプレビュー",
      empty_queue: "再生キューは空です。曲を選んで再生してください。",
      add_to_queue: "キュー追加",
      add_to_playlist: "プレイリスト追加",
      play_video_axis: "動画で見る (V)"
    }
  };

  function detectLocale(pref) {
    if (pref === "en" || pref === "ja") return pref;
    const nav = (navigator.language || "en").toLowerCase();
    return nav.startsWith("ja") ? "ja" : "en";
  }

  let currentLocale = detectLocale("auto");
  const listeners = new Set();

  function t(key, vars) {
    const table = DICT[currentLocale] || DICT.en;
    let str = table[key] ?? DICT.en[key] ?? key;
    if (vars) {
      for (const [k, v] of Object.entries(vars)) {
        str = str.replaceAll(`{${k}}`, String(v));
      }
    }
    return str;
  }

  function applyDom(root = document) {
    root.querySelectorAll("[data-i18n]").forEach((el) => {
      el.textContent = t(el.dataset.i18n);
    });
    root.querySelectorAll("[data-i18n-placeholder]").forEach((el) => {
      el.setAttribute("placeholder", t(el.dataset.i18nPlaceholder));
    });
  }

  function setLocale(pref) {
    const next = detectLocale(pref);
    currentLocale = next;
    document.documentElement.lang = next;
    applyDom(document);
    listeners.forEach((fn) => fn(next));
    return next;
  }

  function toggleLocale() {
    return setLocale(currentLocale === "ja" ? "en" : "ja");
  }

  RYTM.i18n = {
    t,
    applyDom,
    setLocale,
    toggleLocale,
    getLocale: () => currentLocale,
    onChange: (fn) => {
      listeners.add(fn);
      return () => listeners.delete(fn);
    }
  };
})();
