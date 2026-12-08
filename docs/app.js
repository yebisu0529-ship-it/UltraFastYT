(() => {
  'use strict';

  const REPO = Object.freeze({
    owner: 'yebisu0529-ship-it',
    name: 'UltraFastYT',
    repoUrl: 'https://github.com/yebisu0529-ship-it/UltraFastYT',
    pagesUrl: 'https://yebisu0529-ship-it.github.io/UltraFastYT/',
    releasesUrl: 'https://github.com/yebisu0529-ship-it/UltraFastYT/releases',
    issuesUrl: 'https://github.com/yebisu0529-ship-it/UltraFastYT/issues',
    releasesApi: 'https://api.github.com/repos/yebisu0529-ship-it/UltraFastYT/releases?per_page=1',
    fallbackVersion: 'v0.1.0-alpha.1',
    fallbackCover: 'assets/cover.png',
    storageLangKey: 'ultrafastyt_docs_lang',
  });

  const PLATFORMS = Object.freeze({
    'win-x64': {
      id: 'win-x64',
      triple: 'windows-x86_64',
      altArch: 'x86_64-pc-windows-msvc',
      ext: 'zip',
      installTab: 'powershell',
      matchTokens: ['windows', 'x86_64'],
      label: { en: 'Windows (x64)', ja: 'Windows (x64)' },
      shortLabel: 'Windows x64',
    },
    'mac-arm64': {
      id: 'mac-arm64',
      triple: 'aarch64-apple-darwin',
      altArch: 'macos-arm64',
      ext: 'tar.gz',
      installTab: 'unix',
      matchTokens: ['darwin', 'aarch64'],
      altTokens: ['macos', 'arm64'],
      label: { en: 'macOS (Apple Silicon)', ja: 'macOS (Apple Silicon)' },
      shortLabel: 'macOS Apple Silicon',
    },
    'mac-x64': {
      id: 'mac-x64',
      triple: 'x86_64-apple-darwin',
      altArch: 'macos-x86_64',
      ext: 'tar.gz',
      installTab: 'unix',
      matchTokens: ['darwin', 'x86_64'],
      altTokens: ['macos', 'x86_64'],
      label: { en: 'macOS (Intel)', ja: 'macOS (Intel)' },
      shortLabel: 'macOS Intel',
    },
    'linux-x64': {
      id: 'linux-x64',
      triple: 'x86_64-unknown-linux-gnu',
      altArch: 'linux-x86_64',
      ext: 'tar.gz',
      installTab: 'unix',
      matchTokens: ['linux', 'x86_64'],
      label: { en: 'Linux (x64)', ja: 'Linux (x64)' },
      shortLabel: 'Linux x64',
    },
  });

  const INSTALL_TABS = Object.freeze({
    powershell: {
      sigil: 'PS>',
      command: "& ([scriptblock]::Create((irm 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.ps1')))",
      hintKey: 'installHintWin',
    },
    unix: {
      sigil: '$',
      command: 'curl -fsSL https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.sh | bash',
      hintKey: 'installHintUnix',
    },
    source: {
      sigil: '$',
      command: 'git clone https://github.com/yebisu0529-ship-it/UltraFastYT.git && cd UltraFastYT && cargo build --release',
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
        title: '3-Column Synced Lyrics & Official MV',
        alt: 'UltraFastYT 3-Column Synced Lyrics Stage and Official MV viewport',
        desc: 'Three-column view pairing album art or an opt-in muted Official MV with synchronized LRCLIB / native lyrics, timing offset, and the live playback queue.',
      },
      ja: {
        title: '3カラム同期歌詞 & 公式 MV',
        alt: 'UltraFastYT の 3カラム同期歌詞ステージと公式 MV 表示',
        desc: 'ジャケットやミュート公式 MV、タイミング調整できる同期歌詞（LRCLIB / ネイティブ歌詞）、再生順キューを 3 カラムで見やすく並べて表示します。',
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
        title: 'AI Copilot & MCP Headless Control',
        alt: 'UltraFastYT AI Copilot slide-over drawer and MCP headless control',
        desc: 'Slide-over AI Copilot drawer with compact action traces, DPAPI-encrypted provider credentials, local Ollama discovery, OpenRouter PKCE OAuth, and 19 MCP tools.',
      },
      ja: {
        title: 'AI Copilot & MCP ヘッドレス制御',
        alt: 'UltraFastYT の AI Copilot ドロワーと MCP ヘッドレス制御画面',
        desc: '簡潔な実行ログを確認できるスライド式 AI Copilot ドロワー。DPAPI 暗号化保存、ローカル Ollama 自動検出、OpenRouter PKCE OAuth、19 種の MCP ツールに対応します。',
      },
    },
    home: {
      id: 'home',
      index: 'VIEW 03',
      src: 'assets/screen-home.png',
      shortcut: 'Ctrl+K',
      tone: 'crimson',
      tags: ['Discovery Lab', '4K Cinema', 'Shorts Off'],
      en: {
        title: 'Home & Discovery Lab',
        alt: 'UltraFastYT Home feed, Discovery Lab, and Quick Picks',
        desc: 'Browse Quick Picks, Explore charts, and Discovery Lab (Unheard Radar, Taste Bridge, mood pills), then press V anytime to jump into 4K synced YouTube Cinema (Shift+M returns to Music; M toggles mute).',
      },
      ja: {
        title: 'ホーム & Discovery Lab',
        alt: 'UltraFastYT のホームフィードと Discovery Lab 画面',
        desc: 'Quick Picks、Explore チャート、まだ聴いたことのない曲を探す Discovery Lab を搭載。V キーで 4K YouTube Cinema へ、Shift+M で Music 軸へ音切れなく切り替えられます（M はミュート）。',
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
        title: '10-Band EQ & Audio Shaping',
        alt: 'UltraFastYT 10-band parametric EQ and real-time loudness meter',
        desc: 'Fine-tune sound with a 64-bit 10-band parametric EQ, 5 Hz DC blocker, BS2B crossfeed, pitch-preserving WSOLA speed control, live Signal Path, and ITU-R BS.1770-4 LUFS metering.',
      },
      ja: {
        title: '10バンド EQ & 音質調整',
        alt: 'UltraFastYT の 10バンドパラメトリック EQ とラウドネス計測画面',
        desc: '5 Hz DC ブロッカー付きの 64-bit 10バンド PEQ、ヘッドホン向け BS2B クロスフィード、音程を保つ WSOLA 速度調整、ライブ Signal Path、ITU-R BS.1770-4 LUFS メーターをまとめて操作できます。',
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
      file: 'Headless MCP & AI CLI',
      proto: '19 Tools · --no-ui-tools',
      noteKey: 'snippetNoteCodex',
      code: `# Start MCP stdio in headless mode (audio, queue, playlist & EQ only)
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
      code: `# Control YouTube Music (rytm) or launch 4K YouTube Cinema (ryt)
rytm play "Nujabes Feather"
ryt "4K Tokyo night walk"

# Machine-readable status and playlist automation
rytm --json status
rytm playlist create "Late Night Studio" --query "ambient dub techno"
rytm axis youtube`,
    },
  });

  const I18N = Object.freeze({
    ja: {
      pageTitle: 'UltraFastYT (Early Alpha) · 軽量で高音質な YouTube Music、4K同期の YouTube Cinema',
      skipToMain: 'メインコンテンツへスキップ',
      alphaBannerCopy: 'は仕様変更や不具合が残る初期アルファ版です。バグ報告や要望は',
      alphaBannerLink: 'GitHub Issues',
      alphaBannerSuffix: 'へお寄せください。',
      navAlpha: '開発状況',
      navGallery: '画面',
      navFeatures: '機能',
      navDownload: 'ダウンロード',
      navMcpCli: 'MCP・CLI',
      releaseFallbackMeta: '初期アルファ版 (Pre-release)',
      releaseAlphaLivePrefix: '初期アルファ版',
      releaseStableLivePrefix: '公開日',
      heroTitleLine1Prefix: '軽量で高音質な ',
      heroTitleLine1Phrase: 'YouTube Music',
      heroTitleLine1Suffix: '、',
      heroTitleLine2Prefix: '4K同期の ',
      heroTitleLine2Phrase: 'YouTube Cinema',
      heroTitleLine2Suffix: '。',
      heroSubtitleLine1: 'ブラウザを開かず、軽快なネイティブ動作で快適に再生。',
      heroSubtitleLine2:
        '高音質な音楽再生・4K 同期視聴・同期歌詞・10バンド EQ・MCP 制御をひとつにまとめた初期アルファ版です。',
      editionFull: 'Full（Music + 4K Cinema）',
      editionMusicOnly: 'Music 専用版',
      detectedAuto: 'OS 自動判定済み',
      detectedManual: '選択中のプラットフォーム',
      allBuildsBtn: '全 OS 一覧・SHA-256',
      editionNoteFull:
        'Full 版は YouTube Music（rytm）と 4K YouTube Cinema（ryt）の両方を収録しています。動画再生が不要な場合は Music 専用版を選べます。',
      editionNoteMusicOnly:
        'Music 専用版は 4K 動画機能を省いた、軽量な YouTube Music 単体ビルド（rytm）です。',
      downloadPrefix: 'アルファ版をダウンロード ·',
      quickInstallTitle: 'ワンラインインストール（ALPHA）',
      installTabSource: 'Cargo ビルド',
      installHintWin:
        'SHA256SUMS.txt を自動検証します。既定では Windows サインイン時の自動起動を Run レジストリキーに登録します。自動起動を無効にするには -NoStartup を指定します。',
      installWindowsOptions: 'Windows インストールのオプション',
      installMusicOnly: 'Music 専用版をインストール',
      installNoStartup: '自動起動を無効にしてインストール',
      installHintUnix:
        '~/.local/bin に導入し SHA256SUMS.txt を自動検証します。--musiconly にも対応します。',
      installHintSource:
        '安定版 Rust が必要です。Debian / Ubuntu では GTK3・WebKit2GTK 4.1・ALSA・D-Bus 開発パッケージを先に導入してください。',
      copy: 'コピー',
      copied: 'コピー済み',
      copyFailed: 'コピー失敗',
      specAudioLabel: '高音質オーディオ',
      specCinemaLabel: '4K 同期シネマ',
      specMcpLabel: 'ヘッドレス制御',
      specFootprintLabel: 'ホーム動作メモリ',
      alphaSectionTitle: '現在の開発状況と注意点',
      alphaSectionLead:
        'UltraFastYT は開発初期のアルファ版です。現在使える機能と、改善中の領域・注意点をまとめています。',
      alphaNowTitle: '現在できること',
      alphaNow1:
        '高音質な YouTube Music ネイティブ再生（48 kHz Opus・WASAPI Exclusive・10バンド EQ）',
      alphaNow2:
        '4K 同期 YouTube Cinema 視聴（V で Cinema・Shift+M で Music へ瞬時切替、M はミュート、Shorts は既定オフ）',
      alphaNow3:
        'AI Copilot と 19 ツール MCP サーバーによるヘッドレス制御（--no-ui-tools・CLI）',
      alphaNow4:
        'SHA-256 検証付きの自己更新（設定 > アップデート確認、または rytm update）',
      alphaWipTitle: '開発中・改善中',
      alphaWip1:
        '各 OS・DAC・出力デバイス固有のエッジケース検証と安定性の向上',
      alphaWip2:
        'UI レイアウト、ショートカット操作、日英ローカライズの継続改善',
      alphaWip3:
        '各 OS のパッケージングとインストーラーの改善、設定マイグレーションの検証',
      alphaCaveatTitle: '既知の注意点（Alpha）',
      alphaCaveat1:
        '初期アルファ版のため、更新時に設定・CLI・MCP の仕様が変わる場合があります',
      alphaCaveat2:
        '配布バイナリは未署名のため、SmartScreen や Gatekeeper の確認が表示されます',
      alphaCaveat3:
        '未修正の不具合が残っています。再現手順は GitHub Issues へご報告ください',
      alphaReportIssueBtn: 'GitHub Issues で不具合・要望を報告 →',
      gallerySectionTitle: '画面プレビュー',
      gallerySectionLead:
        '同期歌詞ステージ、AI Copilot ドロワー、ホーム＆楽曲発掘、10バンド EQ の主要画面を切り替えて確認できます。',
      galStageTab: '3カラム同期歌詞 & 公式 MV',
      galStageSub: '同期 LRC · 再生キュー · オプトイン MV',
      galCopilotTab: 'AI Copilot & MCP ヘッドレス制御',
      galCopilotSub: 'Ctrl+J · 19 ツール · Ollama / OAuth',
      galHomeTab: 'ホーム & Discovery Lab',
      galHomeSub: '未知楽曲発掘 · チャート · Quick Picks',
      galEqTab: '10バンド EQ & 音質調整',
      galEqSub: 'f64 PEQ · WSOLA · True-Peak LUFS',
      featuresSectionTitle: '軽快さと高音質にこだわった設計',
      featuresSectionLead:
        'ブラウザの重さをなくし、高音質な音楽再生・4K 同期視聴・ヘッドレス制御をひとつの軽量アプリに統合しました。',
      feat1Title: '純 Rust の高音質オーディオ',
      feat1Desc:
        'rusty-opus SIMD と symphonia で 48 kHz Opus をネイティブにデコードします。64-bit Rubato リサンプリングと WASAPI Exclusive（Shared 自動切替・デバイス追従）でクリアな再生を実現します。',
      feat2Title: '4K 同期 YouTube Cinema',
      feat2Desc:
        'YouTube Music（rytm）と最大 2160p（H.264 / VP9 / AV1）の YouTube Cinema（ryt）を V（Cinema）／Shift+M（Music）で瞬時に切り替えられます（M はミュート）。再生位置・キュー・A-B ループを保ったまま移行でき、Shorts は既定で非表示です。',
      feat3Title: '3カラム同期歌詞 & 公式 MV',
      feat3Desc:
        'LRCLIB とネイティブ歌詞、再生キュー、ミュート公式 MV を 3 カラムで見やすく並べます。±0.25 秒のタイミング調整、文字サイズ変更、SponsorBlock スキップにも対応します。',
      feat4Title: '10バンド EQ & 速度・音圧制御',
      feat4Desc:
        '音程を保つ WSOLA 速度変更と、5 Hz DC ブロッカー付きの 64-bit 10バンド PEQ を内蔵しています。BS2B クロスフィード、EBU R128 LUFS メーター、-1.0 dBTP リミッターも備えます。',
      feat5Title: 'AI Copilot & MCP ヘッドレス制御',
      feat5Desc:
        'Ctrl+J の AI Copilot や JSON-RPC 2.0 MCP サーバー（19 ツール・4 リソース）から再生・検索・EQ を操作できます。--no-ui-tools ヘッドレス制御に加え、Codex CLI・Ollama・OpenRouter OAuth に対応します。',
      feat6Title: '軽快な単一バイナリ（Win / Mac / Linux）',
      feat6Desc:
        'DirectX 11 / Metal / Vulkan 描画のネイティブ GPU デスクトップアプリとして動作します。ホーム画面は 127.4 MB（WebView 子プロセス 0、従来 WebView2 比 72% 削減）で、SQLite WAL キャッシュやメディアキー（SMTC）にも対応します。',
      downloadSectionTitle: '全 OS バイナリ & SHA-256',
      downloadSectionLead:
        'Full 版（Music + 4K Cinema）と Music 専用版のビルド済みアーカイブ、検証用 SHA256SUMS.txt を GitHub Pre-release で公開しています。',
      matrixVersionLabel: 'アルファタグ',
      matrixStatusFallback: 'GitHub Releases（Pre-release）へリンクします',
      matrixStatusLive: 'GitHub Release の直接ダウンロード URL を取得済み',
      viewAllReleases: 'すべてのリリースを見る',
      colPlatform: 'プラットフォーム',
      colTarget: 'ターゲット',
      colFullArchive: 'Full（Music + 4K Cinema）',
      colMusicOnly: 'Music 専用版',
      mcpSectionTitle: 'MCP サーバー & CLI 制御',
      mcpSectionLead:
        'Claude Desktop、Cursor、VS Code、Codex CLI、シェルスクリプトから stdio JSON-RPC 2.0 や --json 対応 CLI で直接操作できます。',
      snipTabCodex: 'Codex CLI & ヘッドレス制御',
      snippetNoteClaude:
        'instance.json により設定不要でローカル接続できます。args に "--no-ui-tools" を渡すとヘッドレス制御用の再生・ライブラリ操作のみに限定できます。',
      snippetNoteVscode:
        'VS Code の標準 MCP stdio サーバーとして動作します。macOS / Linux では command を "rytm" に置き換えてください。',
      snippetNoteCodex:
        '内蔵 AI Copilot は Codex CLI、ローカル Ollama モデル自動検出、OpenRouter ワンクリック PKCE OAuth、DPAPI 保護 OpenAI API キーに対応します。',
      snippetNoteCli:
        'UltraFastYT・rytm・ryt は共通の CLI フラグを持ち、起動中の単一インスタンスへそのままコマンドを送れます。',
      mcpSpecTitle: 'プロトコル & ツール仕様',
      mcpSpecTools:
        '再生操作、音楽・YouTube 検索、歌詞、チャート、ローカル／クラウドプレイリスト、10バンド EQ、テーマ切替、オプトイン UI 操作に対応。',
      mcpSpecHeadless:
        'ヘッドレス制御モードでは画面 DOM 操作を無効化し、音声・キュー・プレイリスト・EQ 系ツールのみを有効化します。',
      mcpSpecTransports:
        '改行区切り stdio（2025-03-26 / 2024-11-05）およびトークン認証付き HTTP POST /mcp。',
      readApiContract: 'API & MCP 仕様書を読む',
      footerDisclaimer:
        '本プロジェクトは非公式クライアントです。YouTube、YouTube Music および Google LLC とは一切関係ありません。',
    },
    en: {
      pageTitle: 'UltraFastYT (Early Alpha) · Lightweight, Hi-Fi YouTube Music & 4K Synced YouTube Cinema',
      skipToMain: 'Skip to main content',
      alphaBannerCopy: 'is an early alpha build with active changes and rough edges. Report issues on',
      alphaBannerLink: 'GitHub Issues',
      alphaBannerSuffix: '.',
      navAlpha: 'Alpha Status',
      navGallery: 'Preview',
      navFeatures: 'Features',
      navDownload: 'Download',
      navMcpCli: 'MCP & CLI',
      releaseFallbackMeta: 'Early Alpha · Pre-release',
      releaseAlphaLivePrefix: 'Early Alpha',
      releaseStableLivePrefix: 'Released',
      heroTitleLine1Prefix: 'Lightweight, Hi-Fi ',
      heroTitleLine1Phrase: 'YouTube Music',
      heroTitleLine1Suffix: '',
      heroTitleLine2Prefix: '& 4K Synced ',
      heroTitleLine2Phrase: 'YouTube Cinema',
      heroTitleLine2Suffix: '.',
      heroSubtitleLine1: 'Skip heavy browser tabs with a fast native Rust desktop player.',
      heroSubtitleLine2:
        'Hi-fi YouTube Music, 4K synced YouTube Cinema, synced lyrics, 10-band EQ, and 19-tool MCP control in one early-alpha binary.',
      editionFull: 'Full (Music + 4K Cinema)',
      editionMusicOnly: 'Music-Only',
      detectedAuto: 'Auto-detected',
      detectedManual: 'Selected platform',
      allBuildsBtn: 'All Platforms & SHA-256',
      editionNoteFull:
        'Full includes both YouTube Music (rytm) and 4K YouTube Cinema (ryt). Switch to Music-Only for an audio-only build without video.',
      editionNoteMusicOnly:
        'Music-Only ships the standalone native YouTube Music player (rytm) without the 4K YouTube Cinema video player.',
      downloadPrefix: 'Download Early Alpha ·',
      quickInstallTitle: 'QUICK INSTALL (ALPHA)',
      installTabSource: 'Cargo Source',
      installHintWin:
        'Verifies SHA256SUMS.txt automatically. By default, the installer adds a Run registry entry to start UltraFastYT when you sign in to Windows. Pass -NoStartup to disable auto-start.',
      installWindowsOptions: 'Windows installer options',
      installMusicOnly: 'Install the Music-Only edition',
      installNoStartup: 'Install with auto-start disabled',
      installHintUnix:
        'Installs binaries to ~/.local/bin and verifies SHA256SUMS.txt. Supports --musiconly.',
      installHintSource:
        'Requires stable Rust. On Debian/Ubuntu install GTK3, WebKit2GTK 4.1, ALSA, and D-Bus dev packages.',
      copy: 'Copy',
      copied: 'Copied',
      copyFailed: 'Copy failed',
      specAudioLabel: 'HI-FI AUDIO',
      specCinemaLabel: '4K SYNCED CINEMA',
      specMcpLabel: 'HEADLESS CONTROL',
      specFootprintLabel: 'HOME MEMORY',
      alphaSectionTitle: 'Early Alpha Status & Caveats',
      alphaSectionLead:
        'UltraFastYT is in early alpha. Here is a clear snapshot of what works today, what is being polished, and current caveats.',
      alphaNowTitle: 'Working Now',
      alphaNow1:
        'Hi-fi native YouTube Music playback (48 kHz Opus, WASAPI Exclusive, 10-band EQ)',
      alphaNow2:
        '4K synced YouTube Cinema with instant V (Cinema) / Shift+M (Music) handoff (M mutes) and Shorts hidden by default',
      alphaNow3:
        'AI Copilot drawer and 19-tool MCP server for headless control (--no-ui-tools, JSON CLI)',
      alphaNow4:
        'Built-in self-update with SHA-256 verification (Settings > Check for Updates or rytm update)',
      alphaWipTitle: 'In Progress',
      alphaWip1:
        'Cross-OS DAC and audio endpoint edge-case testing for steadier playback',
      alphaWip2:
        'Ongoing UI polish, keyboard ergonomics, and bilingual JA/EN refinement',
      alphaWip3:
        'Packaging and installer improvements and settings migration testing across operating systems',
      alphaCaveatTitle: 'Known Alpha Caveats',
      alphaCaveat1:
        'Config formats, CLI flags, and MCP tool schemas may change between alpha builds',
      alphaCaveat2:
        'Pre-release binaries are unsigned, so Windows SmartScreen or macOS Gatekeeper prompts appear',
      alphaCaveat3:
        'Rough edges and bugs remain across platforms. Please file repro steps on GitHub Issues',
      alphaReportIssueBtn: 'Report a bug or idea on GitHub Issues →',
      gallerySectionTitle: 'Interface Preview',
      gallerySectionLead:
        'Switch between the synced Lyrics Stage, built-in AI Copilot drawer, Home & Discovery Lab, and 10-band EQ studio.',
      galStageTab: '3-Column Synced Lyrics & MV',
      galStageSub: 'Synced LRC · Queue · Opt-In MV',
      galCopilotTab: 'AI Copilot & Headless MCP',
      galCopilotSub: 'Ctrl+J · 19 Tools · Local & OAuth',
      galHomeTab: 'Home & Discovery Lab',
      galHomeSub: 'Discovery Lab · Charts · Quick Picks',
      galEqTab: '10-Band EQ & Audio Shaping',
      galEqSub: 'f64 PEQ · WSOLA · True-Peak LUFS',
      featuresSectionTitle: 'Native Speed, Zero Browser Bloat',
      featuresSectionLead:
        'Built from the ground up for responsive playback, hi-fi audio clarity, 4K synced viewing, and clean headless automation.',
      feat1Title: 'Pure Rust Hi-Fi Audio',
      feat1Desc:
        'Decodes 48 kHz Opus natively using rusty-opus SIMD and symphonia. Pairs 64-bit Rubato resampling with WASAPI Exclusive mode, automatic Shared fallback, and live device switching.',
      feat2Title: '4K Synced YouTube Cinema',
      feat2Desc:
        'Switch between YouTube Music (rytm) and 2160p H.264 / VP9 / AV1 YouTube Cinema (ryt) with V (Cinema) and Shift+M (Music), while M toggles mute. Playback position, queue, and A-B loops stay synced while Shorts remain hidden by default.',
      feat3Title: '3-Column Synced Lyrics & MV',
      feat3Desc:
        'Pairs synchronized LRCLIB and native lyrics beside the playback queue and an opt-in muted Official MV. Includes ±0.25s offset tuning, font scaling, Focus mode, and SponsorBlock skipping.',
      feat4Title: '10-Band EQ, Tempo & Loudness',
      feat4Desc:
        'Changes playback speed without pitch drift via WSOLA alongside a 64-bit 10-band PEQ and 5 Hz DC blocker. Also includes BS2B crossfeed, EBU R128 LUFS metering, and a -1.0 dBTP True-Peak limiter.',
      feat5Title: 'AI Copilot & Headless MCP',
      feat5Desc:
        'Control playback, search, playlists, and EQ from the Ctrl+J AI Copilot or the 19-tool MCP server. Supports --no-ui-tools headless mode alongside Codex CLI, local Ollama, and OpenRouter PKCE OAuth.',
      feat6Title: 'Lightweight Binary (Win / Mac / Linux)',
      feat6Desc:
        'Renders natively on DirectX 11, Metal, and Vulkan inside a single binary. Settles at 127.4 MB RAM on Music Home with zero WebView child processes (down 72% from 454.8 MB on legacy WebView2), with SQLite WAL caching and SMTC.',
      downloadSectionTitle: 'All-OS Binaries & SHA-256',
      downloadSectionLead:
        'Prebuilt Full (Music + 4K Cinema) and Music-Only archives with unified SHA256SUMS.txt checksums on GitHub Pre-releases.',
      matrixVersionLabel: 'ALPHA TAG',
      matrixStatusFallback: 'Links route to GitHub Pre-releases',
      matrixStatusLive: 'Direct GitHub Release assets verified',
      viewAllReleases: 'View All Releases',
      colPlatform: 'Platform',
      colTarget: 'Target',
      colFullArchive: 'Full (Music + 4K Cinema)',
      colMusicOnly: 'Music-Only',
      mcpSectionTitle: 'MCP Server & CLI Control',
      mcpSectionLead:
        'Connect UltraFastYT directly to Claude Desktop, Cursor, VS Code, Codex CLI, or shell scripts via stdio JSON-RPC 2.0 and --json CLI commands.',
      snipTabCodex: 'Codex CLI & Headless Control',
      snippetNoteClaude:
        'Zero-auth local discovery via instance.json. Pass "--no-ui-tools" in args to restrict the agent to headless playback, queue, playlist, and EQ tools.',
      snippetNoteVscode:
        'Works natively with VS Code MCP servers using stdio transport. Replace UltraFastYT.exe with rytm on macOS or Linux.',
      snippetNoteCodex:
        'Built-in AI Copilot supports Codex CLI, local Ollama auto-discovery, OpenRouter one-click PKCE OAuth, and DPAPI-encrypted OpenAI API keys.',
      snippetNoteCli:
        'UltraFastYT, rytm, and ryt share the same CLI surface and attach cleanly to the running single-instance desktop process.',
      mcpSpecTitle: 'Protocol & Tool Surface',
      mcpSpecTools:
        'Playback transport, music & YouTube search, lyrics, charts, local/cloud playlists, 10-band EQ, themes, and optional UI automation.',
      mcpSpecHeadless:
        'Headless mode disables UI DOM actions while keeping audio, queue, playlist, and EQ tools active.',
      mcpSpecTransports:
        'Newline-delimited stdio (2025-03-26 & 2024-11-05) and authenticated HTTP POST /mcp.',
      readApiContract: 'Read API & MCP Contract',
      footerDisclaimer:
        'Unofficial desktop client. Not affiliated with YouTube, YouTube Music, or Google LLC.',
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
      prerelease: true,
      version: REPO.fallbackVersion,
      publishedAt: null,
      htmlUrl: REPO.releasesUrl,
      assetsByName: new Map(),
    },
  };

  state.activeInstallTab = PLATFORMS[state.platformId].installTab;

  function resolveInitialLang() {
    try {
      const params = new URLSearchParams(window.location.search);
      const queryLang = (params.get('lang') || '').toLowerCase();
      if (queryLang === 'en' || queryLang === 'ja') {
        return queryLang;
      }
    } catch (_) {
      // Ignore invalid location search values.
    }
    try {
      const saved = window.localStorage.getItem(REPO.storageLangKey);
      if (saved === 'en' || saved === 'ja') {
        return saved;
      }
    } catch (_) {
      // Ignore storage failures in restricted browsing modes.
    }
    return 'ja';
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
    return `${REPO.name}-${normalized}-${plat.triple}${suffix}.${plat.ext}`;
  }

  function findLiveReleaseAsset(version, platformId, edition) {
    const plat = PLATFORMS[platformId];
    const normalized = version.startsWith('v') ? version : `v${version}`;
    const suffix = edition === 'musiconly' ? '-musiconly' : '';
    const candidates = [
      `${REPO.name}-${normalized}-${plat.triple}${suffix}.${plat.ext}`,
      `${REPO.name}-${normalized}-${plat.altArch}${suffix}.${plat.ext}`,
    ];

    for (const candidate of candidates) {
      const direct = state.release.assetsByName.get(candidate);
      if (direct && direct.browser_download_url) {
        return direct;
      }
    }

    const wantMusicOnly = edition === 'musiconly';
    const extSuffix = `.${plat.ext}`;
    for (const asset of state.release.assetsByName.values()) {
      if (!asset || !asset.browser_download_url || typeof asset.name !== 'string') {
        continue;
      }
      const lower = asset.name.toLowerCase();
      if (!lower.endsWith(extSuffix)) {
        continue;
      }
      const isMusicOnly = lower.includes('musiconly');
      if (isMusicOnly !== wantMusicOnly) {
        continue;
      }
      const primaryMatch = plat.matchTokens.every((token) => lower.includes(token));
      const altMatch = Array.isArray(plat.altTokens)
        && plat.altTokens.every((token) => lower.includes(token));
      if (primaryMatch || altMatch) {
        return asset;
      }
    }

    return null;
  }

  function resolveAssetDownload(platformId, edition) {
    const fallbackName = buildAssetFilename(state.release.version, platformId, edition);
    const asset = findLiveReleaseAsset(state.release.version, platformId, edition);
    if (asset && asset.browser_download_url) {
      return {
        fileName: asset.name || fallbackName,
        url: asset.browser_download_url,
        size: formatBytes(asset.size),
        isDirect: true,
      };
    }
    return {
      fileName: fallbackName,
      url: state.release.live ? state.release.htmlUrl : REPO.releasesUrl,
      size: '',
      isDirect: false,
    };
  }

  function t(key) {
    const pack = I18N[state.lang] || I18N.ja;
    return pack[key] !== undefined ? pack[key] : I18N.ja[key] || '';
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
      if (key === 'heroSubtitle') {
        renderHeroSubtitle(el);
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

  function appendHeroLine(container, className, prefix, phrase, suffix) {
    const line = document.createElement('span');
    line.className = className;
    if (prefix) {
      line.appendChild(document.createTextNode(prefix));
    }
    if (phrase) {
      const nowrap = document.createElement('span');
      nowrap.className = 'nowrap-phrase';
      nowrap.textContent = phrase;
      line.appendChild(nowrap);
    }
    if (suffix) {
      line.appendChild(document.createTextNode(suffix));
    }
    container.appendChild(line);
  }

  function renderHeroTitle(container) {
    container.textContent = '';
    appendHeroLine(
      container,
      'hero-line',
      t('heroTitleLine1Prefix'),
      t('heroTitleLine1Phrase'),
      t('heroTitleLine1Suffix'),
    );
    appendHeroLine(
      container,
      'hero-line accent-amber',
      t('heroTitleLine2Prefix'),
      t('heroTitleLine2Phrase'),
      t('heroTitleLine2Suffix'),
    );
  }

  function renderHeroSubtitle(container) {
    container.textContent = '';
    const line1 = t('heroSubtitleLine1');
    const line2 = t('heroSubtitleLine2');
    if (line1) {
      container.appendChild(document.createTextNode(line1));
    }
    if (line1 && line2) {
      container.appendChild(document.createElement('br'));
    }
    if (line2) {
      container.appendChild(document.createTextNode(line2));
    }
  }

  function renderReleaseBadge() {
    const bannerVerEl = document.getElementById('alphaBannerVersion');
    const versionEl = document.getElementById('releaseVersionBadge');
    const metaEl = document.getElementById('releaseMetaText');
    const linkEl = document.getElementById('releaseBadgeLink');
    const statusDotEl = document.getElementById('releaseStatusDot');
    const matrixVerEl = document.getElementById('matrixVersionTag');
    const matrixStatusEl = document.getElementById('matrixReleaseStatus');
    const shaLinkEl = document.getElementById('sha256Link');
    const verifyWinEl = document.getElementById('verifyWinCode');

    if (bannerVerEl) {
      bannerVerEl.textContent = state.release.version;
    }
    if (versionEl) {
      versionEl.textContent = state.release.version;
    }
    if (matrixVerEl) {
      matrixVerEl.textContent = state.release.version;
    }
    if (linkEl) {
      linkEl.href = state.release.htmlUrl;
      linkEl.classList.toggle('is-alpha', state.release.prerelease);
    }
    if (statusDotEl) {
      statusDotEl.classList.toggle('status-dot-alpha', state.release.prerelease);
    }

    if (metaEl) {
      if (state.release.live && state.release.publishedAt) {
        const formatted = formatReleaseDate(state.release.publishedAt, state.lang);
        const prefix = state.release.prerelease
          ? t('releaseAlphaLivePrefix')
          : t('releaseStableLivePrefix');
        metaEl.textContent = `${prefix} · ${formatted}`;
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
        : (state.release.live ? state.release.htmlUrl : REPO.releasesUrl);
    }

    if (verifyWinEl) {
      const winResolved = resolveAssetDownload('win-x64', 'full');
      verifyWinEl.textContent = `Get-FileHash .\\${winResolved.fileName} -Algorithm SHA256`;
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
      const osText = activePlatform.label[state.lang] || activePlatform.label.ja;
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

  function renderCommandWithWbr(codeEl, command) {
    codeEl.textContent = '';
    const segments = command.split(/(?<!\/)\/(?!\/)/);
    segments.forEach((seg, idx) => {
      if (idx > 0) {
        codeEl.appendChild(document.createTextNode('/'));
        codeEl.appendChild(document.createElement('wbr'));
      }
      if (seg) {
        codeEl.appendChild(document.createTextNode(seg));
      }
    });
  }

  function renderInstallCard() {
    const config = INSTALL_TABS[state.activeInstallTab] || INSTALL_TABS.powershell;
    const sigilEl = document.getElementById('installPromptSigil');
    const codeEl = document.getElementById('installCommandCode');
    const hintEl = document.getElementById('installHint');
    const windowsOptions = document.getElementById('installWindowsOptions');

    if (sigilEl) {
      sigilEl.textContent = config.sigil;
    }
    if (codeEl) {
      renderCommandWithWbr(codeEl, config.command);
    }
    if (hintEl) {
      hintEl.textContent = t(config.hintKey);
    }
    if (windowsOptions) {
      windowsOptions.hidden = config !== INSTALL_TABS.powershell;
      if (!windowsOptions.hidden) {
        windowsOptions.querySelectorAll('[data-install-option]').forEach((option) => {
          renderCommandWithWbr(option, `${config.command} ${option.dataset.installOption}`);
        });
      }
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
    const localized = slide[state.lang] || slide.ja;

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
      const response = await fetch(REPO.releasesApi, {
        headers: { Accept: 'application/vnd.github+json' },
        signal: controller.signal,
      });
      window.clearTimeout(timeoutId);

      if (!response.ok) {
        return;
      }
      const payload = await response.json();
      const release = Array.isArray(payload) ? payload[0] : payload;
      if (!release || typeof release.tag_name !== 'string' || !release.tag_name.trim()) {
        return;
      }

      const tag = release.tag_name.trim();
      const assetsMap = new Map();
      if (Array.isArray(release.assets)) {
        release.assets.forEach((asset) => {
          if (asset && typeof asset.name === 'string') {
            assetsMap.set(asset.name, asset);
          }
        });
      }

      state.release = {
        live: true,
        prerelease: Boolean(release.prerelease) || /alpha|beta|rc/i.test(tag),
        version: tag,
        publishedAt: release.published_at || null,
        htmlUrl: typeof release.html_url === 'string' ? release.html_url : REPO.releasesUrl,
        assetsByName: assetsMap,
      };

      renderReleaseBadge();
      renderDownloads();
    } catch (_) {
      // Keep clean v0.1.0-alpha.1 fallback when offline, rate-limited, or before first release.
    }
  }

  function bindEvents() {
    const langToggle = document.getElementById('langToggle');
    if (langToggle) {
      langToggle.addEventListener('click', () => {
        state.lang = state.lang === 'ja' ? 'en' : 'ja';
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
