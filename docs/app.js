(() => {
  'use strict';

  const REPO = Object.freeze({
    owner: 'yebisu0529-ship-it',
    name: 'RustYouTubeMusic',
    repoUrl: 'https://github.com/yebisu0529-ship-it/RustYouTubeMusic',
    releasesUrl: 'https://github.com/yebisu0529-ship-it/RustYouTubeMusic/releases',
    latestReleaseUrl: 'https://github.com/yebisu0529-ship-it/RustYouTubeMusic/releases/latest',
    apiLatestUrl: 'https://api.github.com/repos/yebisu0529-ship-it/RustYouTubeMusic/releases/latest',
    fallbackVersion: 'v0.1.0',
    fallbackCover: 'assets/cover.png',
    storageLangKey: 'ultrafastyt_docs_lang',
  });

  const PLATFORMS = Object.freeze({
    'win-x64': {
      id: 'win-x64',
      triple: 'x86_64-pc-windows-msvc',
      ext: 'zip',
      installTab: 'powershell',
      label: { en: 'Windows (x64)', ja: 'Windows (x64)' },
      shortLabel: 'Windows x64',
    },
    'mac-arm64': {
      id: 'mac-arm64',
      triple: 'aarch64-apple-darwin',
      ext: 'tar.gz',
      installTab: 'unix',
      label: { en: 'macOS (Apple Silicon)', ja: 'macOS (Apple Silicon)' },
      shortLabel: 'macOS Apple Silicon',
    },
    'mac-x64': {
      id: 'mac-x64',
      triple: 'x86_64-apple-darwin',
      ext: 'tar.gz',
      installTab: 'unix',
      label: { en: 'macOS (Intel)', ja: 'macOS (Intel)' },
      shortLabel: 'macOS Intel',
    },
    'linux-x64': {
      id: 'linux-x64',
      triple: 'x86_64-unknown-linux-gnu',
      ext: 'tar.gz',
      installTab: 'unix',
      label: { en: 'Linux (x64)', ja: 'Linux (x64)' },
      shortLabel: 'Linux x64',
    },
  });

  const INSTALL_TABS = Object.freeze({
    powershell: {
      sigil: 'PS>',
      command: 'irm https://raw.githubusercontent.com/yebisu0529-ship-it/RustYouTubeMusic/main/install.ps1 | iex',
      hintKey: 'installHintWin',
    },
    unix: {
      sigil: '$',
      command: 'curl -fsSL https://raw.githubusercontent.com/yebisu0529-ship-it/RustYouTubeMusic/main/install.sh | bash',
      hintKey: 'installHintUnix',
    },
    source: {
      sigil: '$',
      command: 'git clone https://github.com/yebisu0529-ship-it/RustYouTubeMusic.git && cd RustYouTubeMusic && cargo build --release',
      hintKey: 'installHintSource',
    },
  });

  const GALLERY_SLIDES = Object.freeze({
    stage: {
      id: 'stage',
      index: 'VIEW 01',
      src: 'assets/screen-stage.png',
      shortcut: 'L',
      tone: 'amber',
      tags: ['LRCLIB + MPLYt', '±0.25s Offset', 'Opt-In MV'],
      en: {
        title: '3-Column Lyrics Stage & MV',
        alt: 'UltraFastYT 3-Column Lyrics Stage and Official MV viewport',
        desc: 'Three-column stage combining album art or opt-in muted Official MV, synchronized LRCLIB and native lyrics with timing offset, and the playback-order queue.',
      },
      ja: {
        title: '3カラム Lyrics Stage & Official MV',
        alt: 'UltraFastYT の 3カラム Lyrics Stage と Official MV 表示',
        desc: 'アートワークまたはオプトインのミュート Official MV、タイミング調整対応の LRCLIB / ネイティブ同期歌詞、再生順キューを 3 カラムで一覧できます。',
      },
    },
    copilot: {
      id: 'copilot',
      index: 'VIEW 02',
      src: 'assets/screen-copilot.png',
      shortcut: 'Ctrl+J',
      tone: 'emerald',
      tags: ['19 MCP Tools', '--no-ui-tools', 'Ollama / OAuth'],
      en: {
        title: 'AI Copilot & Headless MCP',
        alt: 'UltraFastYT AI Copilot slide-over drawer and MCP integration',
        desc: 'Slide-over AI Copilot drawer with compact action traces, DPAPI-encrypted provider credentials, local Ollama discovery, OpenRouter PKCE OAuth, and 19 MCP tools.',
      },
      ja: {
        title: 'AI Copilot & ヘッドレス MCP',
        alt: 'UltraFastYT の AI Copilot ドロワーと MCP 連携画面',
        desc: '簡潔な実行トレースを表示するスライド式 AI Copilot ドロワー。DPAPI 暗号化保存、ローカル Ollama 自動検出、OpenRouter PKCE OAuth、19 種の MCP ツールに対応します。',
      },
    },
    home: {
      id: 'home',
      index: 'VIEW 03',
      src: 'assets/screen-home.png',
      shortcut: 'Ctrl+K',
      tone: 'crimson',
      tags: ['Discovery Lab', '4K Cinema Axis', 'Shorts Off'],
      en: {
        title: 'Home & Discovery',
        alt: 'UltraFastYT Home feed, Discovery Lab, and Quick Picks',
        desc: 'Curated Quick Picks, Explore charts, and Discovery Lab (Unheard Radar, Taste Bridge, mood pills) paired with 1-key M handoff into 4K YouTube Cinema.',
      },
      ja: {
        title: 'Home & Discovery Lab',
        alt: 'UltraFastYT のホームフィードと Discovery Lab 画面',
        desc: 'Quick Picks、Explore チャート、未知楽曲発掘に特化した Discovery Lab を搭載。M キーひとつで 4K YouTube シネマ軸へ音切れなく引き継げます。',
      },
    },
    eq: {
      id: 'eq',
      index: 'VIEW 04',
      src: 'assets/screen-eq.png',
      shortcut: 'E',
      tone: 'emerald',
      tags: ['10-Band f64 PEQ', 'WSOLA Tempo', '-1.0 dBTP FIR'],
      en: {
        title: '10-Band Audiophile EQ & DSP',
        alt: 'UltraFastYT 10-band parametric EQ and real-time loudness inspector',
        desc: '64-bit 10-band parametric EQ with 5 Hz DC blocker, BS2B crossfeed, zero-alloc joint-stereo WSOLA speed control, live Signal Path, and ITU-R BS.1770-4 LUFS metering.',
      },
      ja: {
        title: '10バンド オーディオファイル EQ & DSP',
        alt: 'UltraFastYT の 10バンドパラメトリック EQ とラウドネス解析画面',
        desc: '5 Hz DC ブロッカー付き 64-bit 10バンド PEQ、BS2B クロスフィード、ゼロアロケーション WSOLA 速度変更、ライブ Signal Path、ITU-R BS.1770-4 LUFS メーターを統合します。',
      },
    },
  });

  const SNIPPET_TABS = Object.freeze({
    claude: {
      file: 'claude_desktop_config.json / .cursor/mcp.json',
      proto: 'MCP stdio · JSON-RPC 2.0',
      noteKey: 'snippetNoteClaude',
      code: `{
  "mcpServers": {
    "ultrafastyt": {
      "command": "UltraFastYT.exe",
      "args": ["mcp"]
    }
  }
}`,
    },
    vscode: {
      file: '.vscode/mcp.json',
      proto: 'VS Code MCP · stdio',
      noteKey: 'snippetNoteVscode',
      code: `{
  "servers": {
    "ultrafastyt": {
      "type": "stdio",
      "command": "UltraFastYT.exe",
      "args": ["mcp"]
    }
  }
}`,
    },
    codex: {
      file: 'Headless DJ MCP & AI CLI',
      proto: '19 Tools · --no-ui-tools',
      noteKey: 'snippetNoteCodex',
      code: `# Start MCP stdio in headless DJ mode (audio, queue, playlist & EQ only)
rytm mcp --no-ui-tools

# Run natural-language tasks via built-in AI Copilot (Ollama / OpenRouter / OpenAI)
rytm ai "Build a 90-minute focus playlist and switch to flat EQ"

# Serve authenticated headless Web UI + HTTP POST /mcp endpoint
rytm --web --print-url`,
    },
    cli: {
      file: 'rytm / ryt CLI',
      proto: 'Single-Instance · --json',
      noteKey: 'snippetNoteCli',
      code: `# Control Music axis (rytm) or launch 4K YouTube Cinema (ryt)
rytm play "Nujabes Feather"
ryt "4K Tokyo night walk"

# Machine-readable status and playlist automation
rytm --json status
rytm playlist create "Late Night Studio" --query "ambient dub techno"
rytm axis youtube`,
    },
  });

  const I18N = Object.freeze({
    en: {
      pageTitle: 'UltraFastYT — Dual-Axis Rust YouTube Music & 4K Cinema Player',
      skipToMain: 'Skip to main content',
      navDownload: 'Download',
      navFeatures: 'Features',
      navGallery: 'Gallery',
      navMcpCli: 'MCP & CLI',
      releaseFallbackMeta: 'Latest GitHub Release',
      releaseLiveMetaPrefix: 'Released',
      heroTitlePrefix: 'Dual-Axis Rust Audio & ',
      heroTitleAccent: '4K Synced Cinema',
      heroTitleSuffix: '',
      heroSubtitle:
        'UltraFastYT unites a pure Rust YouTube Music audiophile DSP engine with an instant 4K YouTube Cinema axis, synchronized Lyrics Stage, AI Copilot, and a 19-tool MCP server in a single native binary.',
      editionFull: 'Full Dual-Axis',
      editionMusicOnly: 'Music-Only',
      detectedAuto: 'Auto-detected',
      detectedManual: 'Selected platform',
      allBuildsBtn: 'All Platforms & SHA-256',
      editionNoteFull:
        'Full Dual-Axis includes both Music (rytm) and 4K YouTube Cinema (ryt). Switch to Music-Only for an audio-only build without the video axis.',
      editionNoteMusicOnly:
        'Music-Only ships the standalone native Rust YouTube Music player (rytm) without the YouTube video cinema axis.',
      downloadPrefix: 'Download for',
      quickInstallTitle: 'QUICK INSTALL',
      installHintWin:
        'Verifies SHA256SUMS.txt automatically. Pass -MusicOnly for audio-only installs.',
      installHintUnix:
        'Installs binaries to ~/.local/bin and verifies SHA256SUMS.txt. Supports --musiconly.',
      installHintSource:
        'Requires stable Rust. On Debian/Ubuntu install GTK3, WebKit2GTK 4.1, ALSA, and D-Bus dev packages.',
      copy: 'Copy',
      copied: 'Copied',
      copyFailed: 'Copy failed',
      specAudioLabel: 'AUDIO PATH',
      specCinemaLabel: 'VIDEO AXIS',
      specMcpLabel: 'MCP SERVER',
      specFootprintLabel: 'HIBERNATED RAM',
      gallerySectionTitle: 'Studio Noir Workspace',
      gallerySectionLead:
        'Inspect the dual-axis player across its Lyrics Stage, built-in AI Copilot drawer, Discovery Lab, and 10-band audiophile DSP studio.',
      galStageTab: '3-Column Lyrics Stage & MV',
      galStageSub: 'Synced LRC · Queue · Opt-In MV',
      galCopilotTab: 'AI Copilot & Headless MCP',
      galCopilotSub: 'Ctrl+J · 19 Tools · Local & OAuth',
      galHomeTab: 'Home & Discovery',
      galHomeSub: 'Discovery Lab · Charts · Quick Picks',
      galEqTab: '10-Band Audiophile EQ & DSP',
      galEqSub: 'f64 PEQ · WSOLA · True-Peak LUFS',
      featuresSectionTitle: 'Precision Rust Engine, Zero Bloat',
      featuresSectionLead:
        'Every subsystem is built in Rust for deterministic playback, low memory overhead, and direct automation.',
      feat1Title: 'Pure Rust Symphonia, SIMD Opus & WASAPI Exclusive',
      feat1Desc:
        'Decodes 48 kHz Opus streams with rusty-opus SIMD and symphonia for 1:1 bit-exact pass-through, backed by 64-bit Rubato FFT resampling and event-driven Windows WASAPI Exclusive Mode with seamless Shared fallback and live device switching.',
      feat2Title: 'Music Audio Axis + 4K Synced YouTube Cinema',
      feat2Desc:
        'Switch between YouTube Music (rytm) and the dedicated 2160p H.264 / VP9 / AV1 YouTube Cinema axis (ryt) with a single press of M. Keeps timestamp, queue, and A-B loop synchronized while filtering Shorts off by default.',
      feat3Title: '3-Column Lyrics Stage & Opt-In Official MV',
      feat3Desc:
        'Follow synchronized LRC lyrics from LRCLIB and native YouTube Music feeds alongside the live playback-order queue and an opt-in muted Official MV viewport, with timing offset, font scaling, Focus mode, and SponsorBlock skipping.',
      feat4Title: 'Zero-Alloc Joint-Stereo WSOLA, 10-Band PEQ & EBU R128',
      feat4Desc:
        'Change playback tempo without pitch drift using zero-allocation joint-stereo WSOLA. Shape sound with a 10-band f64 parametric EQ, 5 Hz DC blocker, BS2B crossfeed, real-time EBU R128 LUFS metering, and a 4x FIR True-Peak limiter at -1.0 dBTP.',
      feat5Title: 'Headless AI Copilot & 19-Tool MCP Server',
      feat5Desc:
        'Automate playback, cloud playlists, EQ, and search through the Ctrl+J AI Copilot drawer or JSON-RPC 2.0 MCP server (19 tools, 4 resources, --no-ui-tools headless DJ mode). Works with Codex CLI, Ollama, OpenRouter PKCE OAuth, and OpenAI-compatible endpoints.',
      feat6Title: 'Lightweight Single Binary Across Desktop OSes',
      feat6Desc:
        'Ships as a self-contained native binary for Windows, macOS, and Linux. Tray hibernation drops memory usage to ~12 MB while native audio continues uninterrupted, backed by SQLite WAL + LRU stream caching and SMTC / global hotkeys.',
      downloadSectionTitle: 'All-Platform Binaries & SHA-256 Matrix',
      downloadSectionLead:
        'Prebuilt archives for Full Dual-Axis and Music-Only editions, published with unified SHA-256 checksums on every tagged release.',
      matrixVersionLabel: 'RELEASE TAG',
      matrixStatusFallback: 'Links route to GitHub Releases',
      matrixStatusLive: 'Direct GitHub Release assets verified',
      viewAllReleases: 'View All Releases',
      colPlatform: 'Platform',
      colTarget: 'Target Triple',
      colFullArchive: 'Full Dual-Axis',
      colMusicOnly: 'Music-Only',
      mcpSectionTitle: 'MCP Server & CLI Integration',
      mcpSectionLead:
        'Connect UltraFastYT directly to Claude Desktop, Cursor, VS Code, Codex CLI, or shell scripts via stdio JSON-RPC 2.0 and --json CLI commands.',
      snippetNoteClaude:
        'Zero-auth local discovery via instance.json. Pass "--no-ui-tools" in args to restrict the agent to headless DJ and library tools.',
      snippetNoteVscode:
        'Works natively with VS Code MCP servers using stdio transport. Replace UltraFastYT.exe with rytm on macOS or Linux.',
      snippetNoteCodex:
        'Built-in AI Copilot supports Codex CLI, local Ollama auto-discovery, OpenRouter one-click PKCE OAuth, and DPAPI-encrypted OpenAI API keys.',
      snippetNoteCli:
        'UltraFastYT, rytm, and ryt share the same CLI surface and attach cleanly to the running single-instance desktop process.',
      mcpSpecTitle: 'Protocol & Tool Surface',
      mcpSpecTools:
        'Playback transport, music & YouTube search, lyrics, charts, local/cloud playlists, 10-band EQ, themes, and optional DOM automation.',
      mcpSpecHeadless:
        'Headless DJ mode disables UI DOM actions while keeping audio, queue, playlist, and EQ tools active.',
      mcpSpecTransports:
        'Newline-delimited stdio (2025-03-26 & 2024-11-05) and authenticated HTTP POST /mcp.',
      readApiContract: 'Read API & MCP Contract',
    },
    ja: {
      pageTitle: 'UltraFastYT — デュアル軸 Rust YouTube Music & 4K シネマプレイヤー',
      skipToMain: 'メインコンテンツへスキップ',
      navDownload: 'ダウンロード',
      navFeatures: '機能',
      navGallery: 'ギャラリー',
      navMcpCli: 'MCP・CLI',
      releaseFallbackMeta: '最新 GitHub リリース',
      releaseLiveMetaPrefix: '公開日',
      heroTitlePrefix: 'デュアル軸 Rust 音声エンジン & ',
      heroTitleAccent: '4K 同期 YouTube シネマ',
      heroTitleSuffix: '',
      heroSubtitle:
        'UltraFastYT は純 Rust 製 YouTube Music オーディオファイル DSP エンジンと、4K 同期 YouTube シネマ軸、3カラム Lyrics Stage、AI Copilot、19 ツール対応 MCP サーバーを単一ネイティブバイナリに統合します。',
      editionFull: 'Full デュアル軸版',
      editionMusicOnly: 'Music 単体版',
      detectedAuto: 'OS 自動判定済み',
      detectedManual: '選択中のプラットフォーム',
      allBuildsBtn: '全 OS 一覧・SHA-256',
      editionNoteFull:
        'Full デュアル軸版は Music (rytm) と 4K YouTube シネマ (ryt) の両方を含みます。動画軸を省いた音楽専用ビルドは Music 単体版を選択してください。',
      editionNoteMusicOnly:
        'Music 単体版は YouTube 動画シネマ軸を含まない、純 Rust 製 YouTube Music 専用ビルド (rytm) です。',
      downloadPrefix: 'ダウンロード:',
      quickInstallTitle: 'クイックインストール',
      installHintWin:
        'SHA256SUMS.txt を自動検証します。音楽専用にする場合は -MusicOnly を指定してください。',
      installHintUnix:
        '~/.local/bin へ導入し SHA256SUMS.txt を自動検証します。--musiconly に対応します。',
      installHintSource:
        '安定版 Rust が必要です。Debian / Ubuntu では GTK3・WebKit2GTK 4.1・ALSA・D-Bus 開発ライブラリを先に導入してください。',
      copy: 'コピー',
      copied: 'コピー済み',
      copyFailed: 'コピー失敗',
      specAudioLabel: 'オーディオ経路',
      specCinemaLabel: 'シネマ動画軸',
      specMcpLabel: 'MCP サーバー',
      specFootprintLabel: '休止時メモリ',
      gallerySectionTitle: 'Studio Noir ワークスペース',
      gallerySectionLead:
        '3カラム Lyrics Stage、内蔵 AI Copilot ドロワー、Discovery Lab、10バンド DSP スタジオの主要ビューを切り替えて確認できます。',
      galStageTab: '3カラム Lyrics Stage & MV',
      galStageSub: '同期 LRC · キュー · オプトイン MV',
      galCopilotTab: 'AI Copilot & ヘッドレス MCP',
      galCopilotSub: 'Ctrl+J · 19 ツール · Ollama / OAuth',
      galHomeTab: 'Home & Discovery Lab',
      galHomeSub: '未知発掘 · チャート · Quick Picks',
      galEqTab: '10バンド EQ & DSP スタジオ',
      galEqSub: 'f64 PEQ · WSOLA · True-Peak LUFS',
      featuresSectionTitle: '信号純度と軽量性を極めた Rust 設計',
      featuresSectionLead:
        'デコードから DSP、4K 同期再生、AI Copilot・MCP 自動化まで全サブシステムをネイティブ Rust で構築しています。',
      feat1Title: '純 Rust Symphonia・SIMD Opus・WASAPI Exclusive',
      feat1Desc:
        'rusty-opus SIMD と symphonia による 48 kHz Opus の 1:1 ビット等倍パススルー、64-bit Rubato FFT リサンプリング、イベント駆動 Windows WASAPI Exclusive モード（Shared 自動フォールバック・動的デバイス切替）を搭載します。',
      feat2Title: 'デュアル軸アーキテクチャ（Music + 4K YouTube シネマ）',
      feat2Desc:
        'YouTube Music (rytm) と最大 2160p H.264 / VP9 / AV1 対応の YouTube シネマ軸 (ryt) を M キーひとつでシームレスに引き継ぎ。再生位置・キュー・A-B ループを維持し、Shorts は既定オフで除外します。',
      feat3Title: '3カラム Lyrics Stage & オプトイン公式 MV',
      feat3Desc:
        'LRCLIB 同期歌詞および YouTube Music ネイティブ歌詞 (MPLYt)、再生順キュー、オプトインのミュート Official MV を 3 列で同時表示。±0.25s タイミング補正、フォーカスモード、SponsorBlock 自動スキップに対応します。',
      feat4Title: 'ゼロアロケーション WSOLA・10バンド PEQ・EBU R128',
      feat4Desc:
        'ゼロアロケーション Joint-Stereo WSOLA で音程を保ったまま再生速度を変更。5 Hz DC ブロッカー付き 10バンド f64 PEQ、BS2B クロスフィード、ITU-R BS.1770-4 Annex 2 準拠 4倍 FIR True-Peak リミッター (-1.0 dBTP) と LUFS メーターを内蔵します。',
      feat5Title: 'ヘッドレス AI Copilot & 19 ツール MCP サーバー',
      feat5Desc:
        'Ctrl+J の AI Copilot ドロワーと JSON-RPC 2.0 MCP サーバー（19 ツール、4 リソース、--no-ui-tools ヘッドレス DJ モード）を搭載。Codex CLI、ローカル Ollama、OpenRouter PKCE OAuth、OpenAI 互換エンドポイントと DPAPI 暗号化に対応します。',
      feat6Title: '軽量単一バイナリ（Windows / macOS / Linux）',
      feat6Desc:
        'クロスプラットフォームの単一ネイティブ実行ファイルとして動作。トレイ休止時は約 12 MB の省メモリでネイティブ音声を継続再生し、SQLite WAL + LRU オフラインキャッシュと SMTC / グローバルホットキーを備えます。',
      downloadSectionTitle: '全プラットフォーム バイナリ & SHA-256 マトリクス',
      downloadSectionLead:
        'Full デュアル軸版と Music 単体版のビルド済みアーカイブ、および統合チェックサム SHA256SUMS.txt をタグリリースごとに公開しています。',
      matrixVersionLabel: 'リリースタグ',
      matrixStatusFallback: 'GitHub Releases ページへ遷移します',
      matrixStatusLive: 'GitHub Release の直接ダウンロード URL を取得済み',
      viewAllReleases: 'すべてのリリースを見る',
      colPlatform: 'プラットフォーム',
      colTarget: 'ターゲットトリプル',
      colFullArchive: 'Full デュアル軸版',
      colMusicOnly: 'Music 単体版',
      mcpSectionTitle: 'MCP サーバー & CLI 自動化',
      mcpSectionLead:
        'Claude Desktop、Cursor、VS Code、Codex CLI、シェルスクリプトから stdio JSON-RPC 2.0 および --json 対応 CLI で直接制御できます。',
      snippetNoteClaude:
        'instance.json による設定不要のローカル検出に対応。args に "--no-ui-tools" を渡すとヘッドレス DJ・ライブラリ操作のみに限定できます。',
      snippetNoteVscode:
        'VS Code の標準 MCP stdio サーバーとして動作します。macOS / Linux では command を "rytm" に置き換えてください。',
      snippetNoteCodex:
        '内蔵 AI Copilot は Codex CLI、ローカル Ollama モデル自動検出、OpenRouter ワンクリック PKCE OAuth、DPAPI 保護 OpenAI API キーに対応します。',
      snippetNoteCli:
        'UltraFastYT・rytm・ryt は共通 CLI フラグを持ち、起動中の単一インスタンスへコンソール経由で安全にコマンドを送信します。',
      mcpSpecTitle: 'プロトコル & ツール仕様',
      mcpSpecTools:
        '再生制御、音楽・YouTube 検索、歌詞、チャート、ローカル/クラウドプレイリスト、10バンド EQ、テーマ切替、オプトイン DOM 操作を提供。',
      mcpSpecHeadless:
        'ヘッドレス DJ モードでは UI DOM ツールを無効化し、音声・キュー・プレイリスト・EQ 系ツールのみを有効化します。',
      mcpSpecTransports:
        '改行区切り stdio (2025-03-26 / 2024-11-05) およびトークン認証付き HTTP POST /mcp。',
      readApiContract: 'API & MCP 仕様書を読む',
    },
  });

  const state = {
    lang: resolveInitialLang(),
    platformId: detectPlatformSync(),
    platformManuallySelected: false,
    edition: 'full',
    activeInstallTab: 'powershell',
    installTabManuallySelected: false,
    activeGalleryId: 'stage',
    activeSnippetTab: 'claude',
    release: {
      live: false,
      version: REPO.fallbackVersion,
      publishedAt: null,
      htmlUrl: REPO.releasesUrl,
      assetsByName: new Map(),
    },
  };

  state.activeInstallTab = PLATFORMS[state.platformId].installTab;

  function resolveInitialLang() {
    try {
      const saved = window.localStorage.getItem(REPO.storageLangKey);
      if (saved === 'en' || saved === 'ja') {
        return saved;
      }
    } catch (_) {
      // Ignore storage failures in restricted browsing modes.
    }
    const candidates = Array.isArray(navigator.languages) && navigator.languages.length
      ? navigator.languages
      : [navigator.language || 'en'];
    return candidates.some((code) => String(code).toLowerCase().startsWith('ja')) ? 'ja' : 'en';
  }

  function detectPlatformSync() {
    const uaPlatform = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || '';
    const ua = navigator.userAgent || '';
    const combined = `${uaPlatform} ${ua}`.toLowerCase();

    if (combined.includes('win')) {
      return 'win-x64';
    }
    if (combined.includes('mac') || combined.includes('darwin')) {
      return 'mac-arm64';
    }
    if (combined.includes('linux') || combined.includes('x11')) {
      return 'linux-x64';
    }
    return 'win-x64';
  }

  async function refinePlatformDetection() {
    if (!navigator.userAgentData || typeof navigator.userAgentData.getHighEntropyValues !== 'function') {
      return;
    }
    try {
      const hints = await navigator.userAgentData.getHighEntropyValues(['platform', 'architecture']);
      if (state.platformManuallySelected) {
        return;
      }
      const platform = String(hints.platform || '').toLowerCase();
      const arch = String(hints.architecture || '').toLowerCase();
      let resolved = state.platformId;

      if (platform.includes('win')) {
        resolved = 'win-x64';
      } else if (platform.includes('mac')) {
        resolved = arch === 'x86' ? 'mac-x64' : 'mac-arm64';
      } else if (platform.includes('linux')) {
        resolved = 'linux-x64';
      }

      if (resolved !== state.platformId) {
        state.platformId = resolved;
        if (!state.installTabManuallySelected) {
          state.activeInstallTab = PLATFORMS[resolved].installTab;
          renderInstallCard();
        }
        renderDownloads();
      }
    } catch (_) {
      // Keep synchronous detection result when client hints are unavailable.
    }
  }

  function formatBytes(bytes) {
    if (!Number.isFinite(bytes) || bytes <= 0) {
      return '';
    }
    const mb = bytes / (1024 * 1024);
    return mb >= 10 ? `${mb.toFixed(1)} MB` : `${mb.toFixed(2)} MB`;
  }

  function formatReleaseDate(isoDate, lang) {
    if (!isoDate) {
      return '';
    }
    const parsed = new Date(isoDate);
    if (Number.isNaN(parsed.getTime())) {
      return '';
    }
    try {
      return new Intl.DateTimeFormat(lang === 'ja' ? 'ja-JP' : 'en-US', {
        year: 'numeric',
        month: 'short',
        day: 'numeric',
      }).format(parsed);
    } catch (_) {
      return parsed.toISOString().slice(0, 10);
    }
  }

  function buildAssetFilename(version, platformId, edition) {
    const plat = PLATFORMS[platformId];
    const normalized = version.startsWith('v') ? version : `v${version}`;
    const suffix = edition === 'musiconly' ? '-musiconly' : '';
    return `RustYouTubeMusic-${normalized}-${plat.triple}${suffix}.${plat.ext}`;
  }

  function resolveAssetDownload(platformId, edition) {
    const fileName = buildAssetFilename(state.release.version, platformId, edition);
    const asset = state.release.assetsByName.get(fileName);
    if (asset && asset.browser_download_url) {
      return {
        fileName,
        url: asset.browser_download_url,
        size: formatBytes(asset.size),
        isDirect: true,
      };
    }
    return {
      fileName,
      url: state.release.live ? state.release.htmlUrl : REPO.latestReleaseUrl,
      size: '',
      isDirect: false,
    };
  }

  function t(key) {
    const pack = I18N[state.lang] || I18N.en;
    return pack[key] !== undefined ? pack[key] : I18N.en[key] || '';
  }

  function announce(message) {
    const el = document.getElementById('liveAnnouncer');
    if (el) {
      el.textContent = message;
    }
  }

  function renderLocale() {
    document.documentElement.lang = state.lang;
    document.documentElement.dataset.lang = state.lang;
    document.title = t('pageTitle');

    document.querySelectorAll('[data-lang-opt]').forEach((el) => {
      el.classList.toggle('is-active', el.dataset.langOpt === state.lang);
    });

    document.querySelectorAll('[data-i18n]').forEach((el) => {
      const key = el.dataset.i18n;
      if (key === 'heroTitle') {
        renderHeroTitle(el);
        return;
      }
      const value = t(key);
      if (value) {
        el.textContent = value;
      }
    });

    renderReleaseBadge();
    renderDownloads();
    renderInstallCard();
    renderGallery();
    renderSnippets();
  }

  function renderHeroTitle(container) {
    container.textContent = '';
    const prefix = t('heroTitlePrefix');
    const accent = t('heroTitleAccent');
    const suffix = t('heroTitleSuffix');

    if (prefix) {
      container.appendChild(document.createTextNode(prefix));
    }
    const span = document.createElement('span');
    span.className = 'accent-amber';
    span.textContent = accent;
    container.appendChild(span);
    if (suffix) {
      container.appendChild(document.createTextNode(suffix));
    }
  }

  function renderReleaseBadge() {
    const versionEl = document.getElementById('releaseVersionBadge');
    const metaEl = document.getElementById('releaseMetaText');
    const linkEl = document.getElementById('releaseBadgeLink');
    const matrixVerEl = document.getElementById('matrixVersionTag');
    const matrixStatusEl = document.getElementById('matrixReleaseStatus');
    const shaLinkEl = document.getElementById('sha256Link');
    const verifyWinEl = document.getElementById('verifyWinCode');

    if (versionEl) {
      versionEl.textContent = state.release.version;
    }
    if (matrixVerEl) {
      matrixVerEl.textContent = state.release.version;
    }
    if (linkEl) {
      linkEl.href = state.release.htmlUrl;
    }

    if (metaEl) {
      if (state.release.live && state.release.publishedAt) {
        const formatted = formatReleaseDate(state.release.publishedAt, state.lang);
        metaEl.textContent = `${t('releaseLiveMetaPrefix')} ${formatted}`;
      } else {
        metaEl.textContent = t('releaseFallbackMeta');
      }
    }

    if (matrixStatusEl) {
      matrixStatusEl.textContent = state.release.live
        ? t('matrixStatusLive')
        : t('matrixStatusFallback');
    }

    if (shaLinkEl) {
      const shaAsset = state.release.assetsByName.get('SHA256SUMS.txt');
      shaLinkEl.href = shaAsset && shaAsset.browser_download_url
        ? shaAsset.browser_download_url
        : `${REPO.latestReleaseUrl}/download/SHA256SUMS.txt`;
    }

    if (verifyWinEl) {
      const winZip = buildAssetFilename(state.release.version, 'win-x64', 'full');
      verifyWinEl.textContent = `Get-FileHash .\\${winZip} -Algorithm SHA256`;
    }
  }

  function renderDownloads() {
    const activePlatform = PLATFORMS[state.platformId];
    const resolved = resolveAssetDownload(state.platformId, state.edition);

    const primaryBtn = document.getElementById('primaryDownloadBtn');
    const primaryLabel = document.getElementById('primaryDownloadLabel');
    const primaryMeta = document.getElementById('primaryDownloadMeta');
    const detectedBadge = document.getElementById('detectedOsBadge');
    const editionNote = document.getElementById('editionNote');

    if (primaryBtn) {
      primaryBtn.href = resolved.url;
    }
    if (primaryLabel) {
      const osText = activePlatform.label[state.lang] || activePlatform.label.en;
      primaryLabel.textContent = `${t('downloadPrefix')} ${osText}`;
    }
    if (primaryMeta) {
      primaryMeta.textContent = resolved.size
        ? `${resolved.fileName} (${resolved.size})`
        : resolved.fileName;
    }
    if (detectedBadge) {
      detectedBadge.textContent = state.platformManuallySelected
        ? t('detectedManual')
        : t('detectedAuto');
    }
    if (editionNote) {
      editionNote.textContent = state.edition === 'musiconly'
        ? t('editionNoteMusicOnly')
        : t('editionNoteFull');
    }

    document.querySelectorAll('[data-edition]').forEach((btn) => {
      const isSelected = btn.dataset.edition === state.edition;
      btn.classList.toggle('is-active', isSelected);
      btn.setAttribute('aria-pressed', String(isSelected));
    });

    document.querySelectorAll('[data-platform]').forEach((btn) => {
      const isSelected = btn.dataset.platform === state.platformId;
      btn.classList.toggle('is-active', isSelected);
      btn.setAttribute('aria-pressed', String(isSelected));
    });

    document.querySelectorAll('[data-row-platform]').forEach((row) => {
      row.classList.toggle('is-detected', row.dataset.rowPlatform === state.platformId);
    });

    document.querySelectorAll('[data-dl-platform]').forEach((link) => {
      const platId = link.dataset.dlPlatform;
      const edition = link.dataset.dlEdition;
      const info = resolveAssetDownload(platId, edition);
      link.href = info.url;
      link.title = info.fileName;

      const sizeEl = document.querySelector(`[data-dl-size="${platId}-${edition}"]`);
      if (sizeEl) {
        sizeEl.textContent = info.size;
      }
    });
  }

  function renderInstallCard() {
    const config = INSTALL_TABS[state.activeInstallTab] || INSTALL_TABS.powershell;
    const sigilEl = document.getElementById('installPromptSigil');
    const codeEl = document.getElementById('installCommandCode');
    const hintEl = document.getElementById('installHint');

    if (sigilEl) {
      sigilEl.textContent = config.sigil;
    }
    if (codeEl) {
      codeEl.textContent = config.command;
    }
    if (hintEl) {
      hintEl.textContent = t(config.hintKey);
    }

    document.querySelectorAll('[data-install-tab]').forEach((tab) => {
      const active = tab.dataset.installTab === state.activeInstallTab;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-selected', String(active));
    });
  }

  function setSafeImageSource(imgEl, src, alt) {
    if (!imgEl) {
      return;
    }
    imgEl.alt = alt;
    imgEl.onerror = () => {
      imgEl.onerror = null;
      if (!imgEl.src.endsWith(REPO.fallbackCover)) {
        imgEl.src = REPO.fallbackCover;
      }
    };
    imgEl.src = src;
  }

  function renderGallery() {
    const slide = GALLERY_SLIDES[state.activeGalleryId] || GALLERY_SLIDES.stage;
    const localized = slide[state.lang] || slide.en;

    const imgEl = document.getElementById('galleryImage');
    const axisDot = document.getElementById('galleryAxisDot');
    const indexBadge = document.getElementById('galleryIndexBadge');
    const pathEl = document.getElementById('galleryAssetPath');
    const shortcutEl = document.getElementById('galleryShortcut');
    const titleEl = document.getElementById('galleryCaptionTitle');
    const descEl = document.getElementById('galleryCaptionDesc');
    const tagsEl = document.getElementById('galleryTags');

    setSafeImageSource(imgEl, slide.src, localized.alt);

    if (axisDot) {
      axisDot.dataset.tone = slide.tone;
    }
    if (indexBadge) {
      indexBadge.textContent = slide.index;
    }
    if (pathEl) {
      pathEl.textContent = slide.src;
    }
    if (shortcutEl) {
      shortcutEl.textContent = slide.shortcut;
    }
    if (titleEl) {
      titleEl.textContent = localized.title;
    }
    if (descEl) {
      descEl.textContent = localized.desc;
    }
    if (tagsEl) {
      tagsEl.textContent = '';
      slide.tags.forEach((tagText) => {
        const span = document.createElement('span');
        span.className = 'mono-tag';
        span.textContent = tagText;
        tagsEl.appendChild(span);
      });
    }

    document.querySelectorAll('[data-gallery-id]').forEach((tab) => {
      const active = tab.dataset.galleryId === state.activeGalleryId;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-selected', String(active));
    });
  }

  function renderSnippets() {
    const snippet = SNIPPET_TABS[state.activeSnippetTab] || SNIPPET_TABS.claude;
    const fileEl = document.getElementById('snippetFileLabel');
    const protoEl = document.getElementById('snippetProtoLabel');
    const codeEl = document.getElementById('snippetCodeBlock');
    const noteEl = document.getElementById('snippetNote');

    if (fileEl) {
      fileEl.textContent = snippet.file;
    }
    if (protoEl) {
      protoEl.textContent = snippet.proto;
    }
    if (codeEl) {
      codeEl.textContent = snippet.code;
    }
    if (noteEl) {
      noteEl.textContent = t(snippet.noteKey);
    }

    document.querySelectorAll('[data-snippet-tab]').forEach((tab) => {
      const active = tab.dataset.snippetTab === state.activeSnippetTab;
      tab.classList.toggle('is-active', active);
      tab.setAttribute('aria-selected', String(active));
    });
  }

  async function copyText(text) {
    if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
      await navigator.clipboard.writeText(text);
      return;
    }
    const helper = document.createElement('textarea');
    helper.value = text;
    helper.setAttribute('readonly', '');
    helper.style.position = 'fixed';
    helper.style.opacity = '0';
    document.body.appendChild(helper);
    helper.select();
    const ok = document.execCommand('copy');
    document.body.removeChild(helper);
    if (!ok) {
      throw new Error('Clipboard copy unavailable');
    }
  }

  const copyResetTimers = new WeakMap();

  async function handleCopyButtonClick(button) {
    const targetId = button.dataset.copyTarget;
    const targetEl = targetId ? document.getElementById(targetId) : null;
    if (!targetEl) {
      return;
    }
    const labelEl = button.querySelector('.copy-label');
    const previousTimer = copyResetTimers.get(button);
    if (previousTimer) {
      window.clearTimeout(previousTimer);
    }

    try {
      await copyText(targetEl.textContent.trim());
      button.classList.add('is-copied');
      if (labelEl) {
        labelEl.textContent = t('copied');
      }
      announce(t('copied'));
    } catch (_) {
      if (labelEl) {
        labelEl.textContent = t('copyFailed');
      }
      announce(t('copyFailed'));
    }

    const timer = window.setTimeout(() => {
      button.classList.remove('is-copied');
      if (labelEl) {
        labelEl.textContent = t('copy');
      }
    }, 1800);
    copyResetTimers.set(button, timer);
  }

  async function fetchLatestRelease() {
    try {
      const controller = new AbortController();
      const timeoutId = window.setTimeout(() => controller.abort(), 7000);
      const response = await fetch(REPO.apiLatestUrl, {
        headers: { Accept: 'application/vnd.github+json' },
        signal: controller.signal,
      });
      window.clearTimeout(timeoutId);

      if (!response.ok) {
        return;
      }
      const data = await response.json();
      if (!data || typeof data.tag_name !== 'string' || !data.tag_name.trim()) {
        return;
      }

      const assetsMap = new Map();
      if (Array.isArray(data.assets)) {
        data.assets.forEach((asset) => {
          if (asset && typeof asset.name === 'string') {
            assetsMap.set(asset.name, asset);
          }
        });
      }

      state.release = {
        live: true,
        version: data.tag_name.trim(),
        publishedAt: data.published_at || null,
        htmlUrl: typeof data.html_url === 'string' ? data.html_url : REPO.latestReleaseUrl,
        assetsByName: assetsMap,
      };

      renderReleaseBadge();
      renderDownloads();
    } catch (_) {
      // Keep clean v0.1.0 fallback when offline, rate-limited, or before first release.
    }
  }

  function bindEvents() {
    const langToggle = document.getElementById('langToggle');
    if (langToggle) {
      langToggle.addEventListener('click', () => {
        state.lang = state.lang === 'en' ? 'ja' : 'en';
        try {
          window.localStorage.setItem(REPO.storageLangKey, state.lang);
        } catch (_) {
          // Ignore storage failures.
        }
        renderLocale();
      });
    }

    document.querySelectorAll('[data-edition]').forEach((btn) => {
      btn.addEventListener('click', () => {
        const nextEdition = btn.dataset.edition;
        if (nextEdition === 'full' || nextEdition === 'musiconly') {
          state.edition = nextEdition;
          renderDownloads();
        }
      });
    });

    document.querySelectorAll('[data-platform]').forEach((btn) => {
      btn.addEventListener('click', () => {
        const nextPlat = btn.dataset.platform;
        if (!PLATFORMS[nextPlat]) {
          return;
        }
        state.platformId = nextPlat;
        state.platformManuallySelected = true;
        if (!state.installTabManuallySelected) {
          state.activeInstallTab = PLATFORMS[nextPlat].installTab;
          renderInstallCard();
        }
        renderDownloads();
      });
    });

    document.querySelectorAll('[data-install-tab]').forEach((tab) => {
      tab.addEventListener('click', () => {
        const nextTab = tab.dataset.installTab;
        if (INSTALL_TABS[nextTab]) {
          state.activeInstallTab = nextTab;
          state.installTabManuallySelected = true;
          renderInstallCard();
        }
      });
    });

    document.querySelectorAll('[data-gallery-id]').forEach((tab) => {
      tab.addEventListener('click', () => {
        const nextId = tab.dataset.galleryId;
        if (GALLERY_SLIDES[nextId]) {
          state.activeGalleryId = nextId;
          renderGallery();
        }
      });
    });

    document.querySelectorAll('[data-snippet-tab]').forEach((tab) => {
      tab.addEventListener('click', () => {
        const nextTab = tab.dataset.snippetTab;
        if (SNIPPET_TABS[nextTab]) {
          state.activeSnippetTab = nextTab;
          renderSnippets();
        }
      });
    });

    document.querySelectorAll('[data-copy-target]').forEach((button) => {
      button.addEventListener('click', () => {
        handleCopyButtonClick(button);
      });
    });
  }

  function init() {
    bindEvents();
    renderLocale();
    refinePlatformDetection();
    fetchLatestRelease();
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
