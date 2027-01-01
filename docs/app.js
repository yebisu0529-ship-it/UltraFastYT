(() => {
  'use strict';

  const REPO = Object.freeze({
    name: 'UltraFastYT',
    releasesUrl: 'https://github.com/yebisu0529-ship-it/UltraFastYT/releases',
    issuesUrl: 'https://github.com/yebisu0529-ship-it/UltraFastYT/issues',
    issueRelayUrl: 'https://ultrafastyt-post.studioyebisu.workers.dev/',
    releasesApi: 'https://api.github.com/repos/yebisu0529-ship-it/UltraFastYT/releases?per_page=1',
  });

  // The newest release when this page was published. GitHub answers 60 anonymous calls per hour and
  // address, so a refused call must still leave a direct download with its real size.
  const SHIPPED = Object.freeze({
    version: 'v0.2.5',
    publishedAt: '2027-01-01T07:19:44Z',
    bytes: {
      'UltraFastYT-v0.2.5-windows-x86_64.zip': 20822926,
      'UltraFastYT-v0.2.5-windows-x86_64-musiconly.zip': 20716168,
      'UltraFastYT-v0.2.5-aarch64-apple-darwin.tar.gz': 20450966,
      'UltraFastYT-v0.2.5-aarch64-apple-darwin-musiconly.tar.gz': 20348470,
      'UltraFastYT-v0.2.5-x86_64-apple-darwin.tar.gz': 21977675,
      'UltraFastYT-v0.2.5-x86_64-apple-darwin-musiconly.tar.gz': 21865445,
      'UltraFastYT-v0.2.5-x86_64-unknown-linux-gnu.tar.gz': 26860351,
      'UltraFastYT-v0.2.5-x86_64-unknown-linux-gnu-musiconly.tar.gz': 26742528,
      'SHA256SUMS.txt': 932,
    },
  });

  const LANG_KEY = 'ultrafastyt_docs_lang';

  const PLATFORMS = Object.freeze({
    'win-x64': { os: 'Windows', triple: 'windows-x86_64', altArch: 'x86_64-pc-windows-msvc', ext: 'zip', install: 'powershell' },
    'mac-arm64': { os: 'Mac', chip: 'Apple Silicon', triple: 'aarch64-apple-darwin', altArch: 'macos-arm64', ext: 'tar.gz', install: 'unix' },
    'mac-x64': { os: 'Mac', chip: 'Intel', triple: 'x86_64-apple-darwin', altArch: 'macos-x86_64', ext: 'tar.gz', install: 'unix' },
    'linux-x64': { os: 'Linux', triple: 'x86_64-unknown-linux-gnu', altArch: 'linux-x86_64', ext: 'tar.gz', install: 'unix' },
  });

  const RAW = 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/';
  const INSTALLERS = Object.freeze({
    powershell: {
      hint: 'installHintWin',
      musicFlag: '-MusicOnly',
      quietFlag: '-NoStartup',
      command: flags => [`& ([scriptblock]::Create((irm '${RAW}install.ps1')))`, ...flags].join(' '),
    },
    unix: {
      hint: 'installHintUnix',
      musicFlag: '--musiconly',
      quietFlag: '--no-startup',
      command: flags => `curl -fsSL ${RAW}install.sh | bash${flags.length ? ' -s -- ' + flags.join(' ') : ''}`,
    },
    source: {
      hint: 'installHintSource',
      musicFlag: '--no-default-features',
      quietFlag: '',
      command: flags => 'git clone https://github.com/yebisu0529-ship-it/UltraFastYT.git && cd UltraFastYT && cargo build --release'
        + (flags.length ? ' --no-default-features --features desktop -p rytm-app --bin UltraFastYT' : ''),
    },
  });

  const SCREENS = Object.freeze({
    home: { src: 'assets/screen-home.png', alt: 'galHomeAlt', text: 'galHomeDesc' },
    stage: { src: 'assets/screen-stage.png', english: 'assets/screen-stage-en.webp', alt: 'galStageAlt', text: 'galStageDesc' },
    eq: { src: 'assets/screen-eq.png', alt: 'galEqAlt', text: 'galEqDesc' },
    copilot: { src: 'assets/screen-copilot.png', alt: 'galCopilotAlt', text: 'galCopilotDesc' },
  });

  // The hero and the V demo already show the player, and the EQ demo sits right above.
  const OPENING_SCREEN = 'home';

  const SNIPPETS = Object.freeze({
    claude: {
      file: 'claude_desktop_config.json /\u00a0.cursor/mcp.json',
      proto: 'MCP stdio · JSON-RPC 2.0',
      note: 'snippetNoteClaude',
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
      note: 'snippetNoteVscode',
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
      file: 'MCP / AI CLI / Web',
      proto: 'stdio · HTTP POST /mcp',
      note: 'snippetNoteCodex',
      code: `# MCP over stdio, without the two screen tools
rytm mcp --no-ui-tools

# Ask the built-in AI Copilot from a shell
rytm ai "Build a 90-minute focus playlist and switch to flat EQ"

# Headless web UI plus authenticated HTTP POST /mcp
rytm --web --print-url`,
    },
    cli: {
      file: 'rytm / ryt',
      proto: '--json',
      note: 'snippetNoteCli',
      code: `# rytm plays music, ryt opens 4K YouTube Cinema
rytm play "Nujabes Feather"
ryt "4K Tokyo night walk"

# Status as JSON, and a playlist from a search
rytm --json status
rytm playlist create "Late Night Studio" --query "ambient dub techno"`,
    },
  });

  const EQ = Object.freeze({
    hz: [32, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000],
    q: 1.1,
    limit: 12,
    view: 15,
    rate: 48000,
    presets: {
      flat: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
      bass: [6, 5, 3, 1.5, 0, 0, 0, 0, 0, 0],
      vocal: [-1, -0.5, 0.2, 1.4, 2.8, 3.4, 2.6, 1.2, 0.4, 0],
      acoustic: [2.5, 2, 1.5, 0.6, 0, 1, 2, 2.5, 2, 1.2],
      electronic: [4.5, 4, 2, 0, -1.5, -0.7, 1, 2.5, 3, 2.5],
      night: [-5, -4, -2.5, -1, 0, 1.5, 2, 0.7, -1.5, -2.5],
    },
  });

  const TAPE = Object.freeze({
    seconds: 139,
    shown: { ja: 43, en: 42 },
    frameEvery: 2,
    columns: 10,
    rows: 7,
    levels: '08cieceilcbkffeikffmeegkledmbaakledkdhdrspmrghdmiljoqnklmmlqmlhrpkgb9ffqutrwtqswuusutsqwuvtuutrvturutswwwuswtttwtwqutsrvtuowrnmoruptvpnvtvrswtpuquqvvqmtmsnormmlgacd979dbbb89aelhjcokbeqjnhnc8775ffrvvrxxvsxuwvxwttxwxuuvutwvxswuuxwxysvwxuzwytwxxxxttqxwvuvnqgqqmmgbab977977432110000',
  });

  const I18N = Object.freeze({
    ja: {
      pageTitle: 'UltraFastYT · YouTube Music を、軽く、いい音で',
      skipToMain: 'メインコンテンツへスキップ',
      homeLabel: 'UltraFastYT ホーム',
      navLabel: 'ページ内の移動',
      langLabel: '言語を切り替える（日本語 / English）',
      navMemory: '軽さ',
      navHandoff: '映像切替',
      navSound: '音と EQ',
      navDownload: 'ダウンロード',
      navFeedback: '不具合・要望',
      heroPlatforms: 'Windows · macOS · Linux · Pure Rust + Direct GPU',
      heroTitle: 'YouTube Music を、軽く、いい音で。',
      heroLead: '同じ曲を再生しても Chrome の約5分の1のメモリ（194 MB 対 964 MB）。大きな同期歌詞と 10バンド EQ、V キーの映像切替を、ログイン・Premium 不要で。',
      copyPageUrl: 'PC で開く URL をコピー',
      downloadFor: '{os} 版をダウンロード',
      getFor: '{os} 版を入手',
      platformLabel: '対象の OS を選ぶ',
      portable: 'ポータブル {kind}',
      trustReady: '音楽・同期歌詞・EQ は解凍してすぐ単体動作',
      trustFree: '無料・MIT 公開（Studio Yebisu）',
      trustVideo: '映像切替（V）のみ FFmpeg / mpv を別導入',
      trustAlpha: '未署名アルファ版',
      trustMore: 'SHA-256・ビルド証明・初回起動 ↓',
      modeKeyLabel: '映像モード（V キー）',
      modeMusic: '音楽',
      modeCinema: '映像',
      coverLabel: '紹介動画を音つきで最初から再生',
      demoTitle: '67秒で見る UltraFastYT',
      promoSoundBtn: '音を出して最初から再生',
      promoDisclosure: '紹介動画は v0.2.4 の実機収録（待ち時間や速度は一部編集）。デモ曲・ジャケット・MV は AI制作、再生数などは架空です。',
      proofLabel: 'v0.2.5 の実測値と音の仕様',
      proofMemory: '194 MB',
      proofMemoryNote: '実再生メモリ（Chrome 同曲 964 MB）',
      proofStart: '0.59 秒',
      proofStartNote: '起動中央値（v0.2.5・10回実測）',
      proofAudio: '48 kHz / -1 dBTP',
      proofAudioNote: 'Opus 直接デコード・True-Peak 保護',
      memoryTitle: 'Web ページではないから、軽い。',
      memoryBody: '純 Rust のネイティブアプリです。画面は DirectX 11、Metal、Vulkan で GPU に直接描きます。',
      meterTitle: 'メモリ使用量（v0.2.5 実測）',
      meterAlt: 'メモリの比較。UltraFastYT は停止時 124.0 MB、Nujabes - Feather の再生中 194.3 MB。新規プロファイルの Chrome は広告終了後に同じ曲を再生中、1タブの全 11プロセス合計で 963.9 MB',
      meterIdle: 'UltraFastYT 停止時',
      meterIdleNote: 'ホーム画面・1プロセス（新規 106.4 MB）',
      meterPlaying: 'UltraFastYT 再生中',
      meterPlayingNote: 'Nujabes - Feather・EQ + 歌詞・1プロセス',
      meterChrome: 'Chrome 再生中',
      meterChromeNote: '同曲・広告終了後・新規 1タブ全 11プロセス',
      methodText: 'Ryzen 9 7950X3D・Windows 11、Working Set。停止時は再生履歴 1,808件。Private Bytes は UltraFastYT 194.0 MB 対 Chrome 670.0 MB。ローカル 48 kHz 音源時は 172.1 MB。Chrome 停止時（2026年12月）は 325〜352 MB。起動 0.59 秒（0.34〜0.86 秒）。',
      handoffTitle: '聴いている途中で V。続きから映像へ。',
      handoffBody: '曲の好きなところで V を押すと、同じ曲の映像に切り替わります。波形を動かして、切り替える場所を選んでみてください。',
      carryState: '再生位置、キュー、A-B リピートを引き継ぎ',
      carryBack: 'Shift+M で、いつでも音楽の画面へ',
      carryShorts: 'Shorts は既定で非表示',
      carryEngine: '映像には mpv（4K）か FFmpeg（1440p）を追加',
      handoffNote: 'アプリの画面写真を使った再現です。引き継ぎは、ネイティブ音声のまま映像へ切り替わったときに働きます。曲と MV は AI で作ったデモです。',
      tapeKeyLabel: '音楽と映像を切り替える（V キー）',
      tapeLabel: 'V を押す位置',
      tapeValue: '{time} から映像',
      soundTitle: '低音を持ち上げても、音割れを抑える。',
      soundBody: 'アプリの 10バンド EQ を、ここで試せます。再生して点を上下に動かすと、紹介動画の音がその場で変わります。',
      eqPlay: 'デモを再生',
      eqPause: '一時停止',
      eqOn: 'EQ を効かせる',
      eqBypass: 'バイパス',
      eqBypassed: 'バイパス中',
      eqActive: 'EQ 有効',
      eqGroupLabel: '10バンド EQ',
      eqBand: '{hz} のゲイン',
      eqPresetsLabel: 'プリセット',
      eqFlat: 'フラット',
      eqBass: 'ベースブースト',
      eqVocal: 'ボーカル',
      eqAcoustic: 'アコースティック',
      eqElectronic: 'エレクトロニック',
      eqNight: 'ナイトモード',
      eqNote: '再生中に切り替えると、原音と聴き比べられます。プリセットと計算式は、アプリの EQ スタジオと同じです。',
      gainBass: '音割れを抑える重低音',
      gainBassText: 'True-Peak リミッターが、ピークを -1 dBTP で抑えます。',
      gainPhones: 'ヘッドホンで聴き疲れしにくい',
      gainPhonesText: 'BS2B クロスフィードが左右の音をなじませます。',
      gainMixer: 'OS のミキサーを回避',
      gainMixerText: '設定で WASAPI 排他出力に切り替えられます（Windows）。',
      techTitle: 'オーディオエンジンと GPU 描画の技術仕様（48 kHz パススルー・True-Peak FIR・WASAPI 排他）',
      pathBody: '48 kHz の曲はリサンプリングをせず、ビット一致で次の段へ渡します。いま何を通っているかは、アプリの中でいつでも確かめられます。',
      route1: 'symphonia と rusty-opus（SIMD）で、その場でデコード',
      route2: '必要なときだけ変換。EQ は RBJ ピーキング（Q 1.1）、5 Hz の DC ブロッカー付き',
      route3: 'ヘッドホンの左右をなじませ、音の大きさを LUFS で測る',
      route4: '48 タップ、4 倍で見張る True-Peak リミッターが音割れを抑える',
      route5: '設定で選べる Windows の排他出力。使えないときは Shared に自動で切替',
      specSpeed: '再生速度',
      specSpeedVal: 'WSOLA。音程はそのまま',
      specLoud: '音量',
      specLoudVal: 'LUFS と True-Peak を常時計測',
      specVideo: '映像',
      specVideoVal: '最大 2160p、H.264 / VP9 / AV1。FFmpeg での表示は最大 1440p',
      specLyrics: '歌詞',
      specLyricsVal: 'LRCLIB と YouTube Music。0.1 秒ずつ調整、Shift で 0.5 秒',
      specChords: 'コード譜',
      specChordsVal: '歌詞のない曲に表示（PC 内で動く解析エンジンを別途導入）',
      specSkip: 'スキップ',
      specSkipVal: 'SponsorBlock 対応。Shorts は既定で非表示',
      specDraw: '描画',
      specDrawVal: '純 Rust。DirectX 11、Metal、Vulkan で GPU に直接',
      specStore: '保存',
      specStoreVal: 'SQLite WAL とオフラインキャッシュ',
      specDesk: 'OS 連携',
      specDeskVal: 'メディアキー（SMTC）、トレイ、ミニプレイヤー',
      specTheme: '見た目',
      specThemeVal: '20 テーマ、壁紙、公式 MV のミュート再生',
      gallerySectionTitle: '実際の画面',
      gallerySectionLead: 'デスクトップ版の実機画面です。曲と歌詞は架空です。',
      galleryTabsLabel: '画面を選ぶ',
      galHomeTab: 'ホーム',
      galHomeAlt: 'ホームに、再生中の曲とクイックピック、下にもう一度聴きたい曲を表示',
      galHomeDesc: '前回の続きからすぐ再開できます。再生中の曲の横にクイックピック、下にはもう一度聴きたい曲が並び、Ctrl+K で曲や操作をまとめて検索できます。',
      galStageTab: 'プレイヤーと歌詞',
      galStageAlt: '上に曲名とジャケット、中央に今の行を強調した大きな同期歌詞、下に波形つきの再生バー',
      galStageDesc: '今の行が、歌に合わせて色づいていきます。ずれは 0.1 秒ずつ直せて、好きな区間は A-B リピートで繰り返せます。文字の大きさもその場で変えられます。',
      galEqTab: 'EQ スタジオ',
      galEqAlt: '低音を持ち上げた EQ のゲインカーブ、その下に10個の帯域別コントロール、右に音割れ対策のスイッチ',
      galEqDesc: 'カーブの点をドラッグして音を整えます。「この曲に合わせる」なら、再生中の曲を測って EQ を提案します。自動ヘッドルームと True-Peak リミッターが音割れを抑えます。',
      galCopilotTab: 'クイック操作・Copilot',
      galCopilotAlt: '曲別 EQ や集中ミックスなど端末内で使える操作と、AI に送る質問を分けて表示した Copilot',
      galCopilotDesc: '曲に合わせた EQ 調整、25分の集中ミックス、直前の10秒リピートを、選ぶだけで実行できます。44種は端末内で動くので、AI に接続しなくても使えます。',
      galFull: '原寸で見る',
      downloadSectionTitle: 'ダウンロード',
      releaseStatus: '{date} 公開',
      releaseStage: '初期アルファ版',
      filesTitle: 'ポータブル版（音楽・歌詞・EQ 収録 / 映像は外部エンジン）',
      colPlatform: 'OS',
      colContents: '収録内容',
      colSize: 'サイズ',
      colDownload: 'ダウンロード',
      filesInside: '音楽・同期歌詞・10バンド EQ',
      filesVideoEither: '映像は FFmpeg か mpv を追加',
      filesVideoMpv: '映像は mpv を追加',
      otherBuilds: 'Music 専用版・SHA-256 検証コマンド',
      musicOnlyTitle: 'Music 専用版（映像の機能なし）',
      verifyTitle: 'SHA-256 で確かめる',
      viewAllReleases: '過去のリリース',
      setupTitle: '初回セットアップ',
      setupTabsLabel: 'セットアップする OS',
      setupOpen: '解凍して開く',
      setupVideo: '映像（V）も使う',
      openWin: 'SmartScreen が出たら「詳細情報」→「実行」。',
      openMac: '「プライバシーとセキュリティ」→「このまま開く」。',
      openLinux: '実行権限を付けてから開きます。',
      videoWin: '最大 1440p。4K は libmpv-2.dll を exe と同じフォルダーに置きます。',
      videoMac: '最大 4K で再生できます。',
      videoLinux: 'mpv は最大 4K、FFmpeg は最大 1440p。',
      setupNote: '未署名のため、初回だけ OS の確認が出ます。映像エンジンを入れたあとは、アプリを開き直してください。',
      trustTitle: '公開ビルドとプライバシー',
      madeByTitle: '開発元',
      buildTitle: 'ビルド',
      buildRun: 'v0.2.5 の GitHub Actions 実行記録 #53101402888',
      adsTitle: '広告',
      adsText: 'アプリ独自の広告枠なし・SponsorBlock 対応。YouTube 側の配信仕様は変更される場合があります。',
      signInTitle: 'Google ログイン',
      signInText: '任意。別ウィンドウで認証し、端末内に暗号化して保存します（Windows は DPAPI）。ブラウザの Cookie には触れません。慎重な方は未ログインでの利用をおすすめします。',
      quickInstallTitle: 'コマンドラインで入れる（PowerShell / curl / Cargo）',
      installTabsLabel: 'インストール方法',
      installMusicOnly: 'Music 専用版にする',
      installNoStartup: '自動起動を登録しない',
      installHintWin: 'SHA256SUMS.txt を自動で検証します。自動起動は、スイッチを切ったときだけ Run レジストリに登録します。',
      installHintUnix: '~/.local/bin に入れ、SHA256SUMS.txt を自動で検証します。自動起動は、スイッチを切ったときだけ登録します。Linux は glibc 2.35 以降が必要です。',
      installHintSource: '安定版の Rust でビルドします。Debian / Ubuntu では GTK3、WebKit2GTK 4.1、ALSA、Vulkan などの開発パッケージが必要です。一覧は README にあります。',
      copy: 'コピー',
      copied: 'コピーしました',
      copyFailed: 'コピーできませんでした',
      mcpSectionTitle: 'AI とコマンドで操作する。',
      mcpSectionLead: 'Claude、Cursor、VS Code、Codex CLI から、再生も選曲も EQ も操作できます。UltraFastYT 側に AI の API キーは要りません。',
      toolsTitle: '全 21 ツール・4 リソースの一覧',
      toolsPlay: '再生とキュー',
      toolsFind: '検索と発見',
      toolsLists: 'プレイリスト',
      toolsSet: '設定',
      toolsUi: '画面と AI',
      toolsRes: 'リソース',
      toolsNote: '枠だけの項目は画面を操作します。mcp --no-ui-tools で外せます。',
      snippetTabsLabel: 'つなぎ方の例',
      snippetNoteClaude: '起動中のアプリは instance.json から自動で見つかります。',
      snippetNoteVscode: 'macOS と Linux では、command を "rytm" に置き換えてください。',
      snippetNoteCodex: '内蔵の AI Copilot は Codex CLI、ローカルの Ollama、OpenRouter（OAuth）、OpenAI API キー（端末内で暗号化）に対応します。',
      snippetNoteCli: 'UltraFastYT、rytm、ryt は同じコマンドを持ち、起動中のアプリにそのまま届きます。',
      readApiContract: 'API と MCP の仕様書',
      alphaSectionTitle: 'アルファ版の状態',
      alphaSectionLead: '動くところと、まだのところを、そのまま書いておきます。',
      alphaNowTitle: 'いま使える',
      alphaNow1: 'ネイティブ再生と、似た曲の自動再生',
      alphaNow2: 'V で映像、Shift+M で音楽。続きから切り替え',
      alphaNow3: 'SHA-256 を確かめてからの自己更新',
      alphaWipTitle: '直している途中',
      alphaWip1: 'OS、DAC、出力デバイスごとの細かな不具合',
      alphaWip2: '画面の配置、ショートカット、日英の表現',
      alphaCaveatTitle: '先に知っておいてほしいこと',
      alphaCaveat1: '設定や CLI、MCP の仕様は変わることがあります',
      alphaCaveat2: '未署名のため、初回に OS の確認が出ます',
      feedbackTitle: '不具合の報告と要望',
      feedbackDrawer: 'GitHub アカウントなしで不具合・要望を送る（公開 Issues に登録）',
      feedbackPrivacyNote: 'GitHub アカウントなしで送れます。内容は公開の GitHub Issues に登録され、修正時に AI も参照します。本名や連絡先などの個人情報は書かないでください。',
      feedbackKind: '種類',
      feedbackBug: '不具合',
      feedbackWish: '要望',
      feedbackOther: 'そのほか',
      feedbackBody: '内容（5〜4000文字）',
      feedbackSetupLabel: '動作環境（任意）',
      feedbackSetupPlaceholder: 'v0.2.5、Windows 11、WASAPI排他 など',
      feedbackBugPlaceholder: 'どんな操作をしましたか？ 期待した動作と実際に起きたことを教えてください。',
      feedbackWishPlaceholder: 'どんな場面で、何ができるようになると便利ですか？',
      feedbackOtherPlaceholder: '使ってみた感想や気づいたことをお書きください。',
      feedbackSubmit: '公開して送信',
      alphaReportIssueBtn: 'GitHub Issues に直接書く',
      feedbackSending: '送信中です。',
      feedbackSuccess: 'GitHub Issues に登録しました。',
      feedbackSlow: '送信間隔が短すぎます。少し待ってから再度お試しください。',
      feedbackFull: '現在、受付上限に達しています。時間をおいて再度お試しください。',
      feedbackTooShort: '内容は空白を除いて5文字以上で入力してください。',
      feedbackError: '送信を確認できませんでした。GitHub Issues に掲載されていなければ、再度お試しください。',
      closingTitle: 'いつもの曲を、軽いネイティブアプリで。',
      closingBody: '音楽・歌詞・EQ は解凍してすぐ再生。ログインは不要です。',
      closingSource: 'ソースコードと全リリースを GitHub で見る',
      footerLabel: 'フッターのリンク',
      footerDisclaimer: '非公式クライアントです。YouTube、YouTube Music、Google LLC とは関係ありません。',
      footerContributors: '外部レビュー・不具合報告',
    },
    en: {
      pageTitle: 'UltraFastYT · YouTube Music, lighter and sharper',
      skipToMain: 'Skip to main content',
      homeLabel: 'UltraFastYT home',
      navLabel: 'On this page',
      langLabel: 'Switch language (日本語 / English)',
      navMemory: 'Memory',
      navHandoff: 'Video handoff',
      navSound: 'Sound & EQ',
      navDownload: 'Download',
      navFeedback: 'Feedback',
      heroPlatforms: 'Windows · macOS · Linux · Pure Rust + Direct GPU',
      heroTitle: 'YouTube Music, lighter and sharper.',
      heroLead: 'About a fifth of Chrome\'s memory while streaming the same song (194 MB vs 964 MB). Synced lyrics, a 10-band EQ, and V-key video switching with no sign-in or Premium.',
      copyPageUrl: 'Copy the link for your PC',
      downloadFor: 'Download for {os}',
      getFor: 'Get it for {os}',
      platformLabel: 'Choose your system',
      portable: 'Portable {kind}',
      trustReady: 'Just unzip for music, synced lyrics and EQ',
      trustFree: 'Free, MIT-licensed, by Studio Yebisu',
      trustVideo: 'Add FFmpeg or mpv for video (V)',
      trustAlpha: 'Unsigned alpha',
      trustMore: 'Checksums, build log, first launch ↓',
      modeKeyLabel: 'Video mode (V key)',
      modeMusic: 'Music',
      modeCinema: 'Video',
      coverLabel: 'Play the intro film from the start, with sound',
      demoTitle: 'UltraFastYT in 67 seconds',
      promoSoundBtn: 'Play from start with sound',
      promoDisclosure: 'Filmed in v0.2.4, with waits cut and some shots retimed. Songs, covers and video are AI-made, and play counts are fictional.',
      proofLabel: 'Measured on v0.2.5, plus audio specs',
      proofMemory: '194 MB',
      proofMemoryNote: 'Playing a song (Chrome, same song: 964 MB)',
      proofStart: '0.59 s',
      proofStartNote: 'Median startup (v0.2.5, 10 runs)',
      proofAudio: '48 kHz / -1 dBTP',
      proofAudioNote: 'Direct Opus decoding, True-Peak protection',
      memoryTitle: 'Light, because it isn\'t a web page.',
      memoryBody: 'UltraFastYT is a native app written in pure Rust. It draws straight to the GPU through DirectX 11, Metal or Vulkan.',
      meterTitle: 'Memory use (measured on v0.2.5)',
      meterAlt: 'Memory compared. UltraFastYT uses 124.0 MB idle and 194.3 MB while playing Nujabes - Feather. A fresh Chrome profile playing the same song after the ads uses 963.9 MB across all 11 processes of one tab',
      meterIdle: 'UltraFastYT, idle',
      meterIdleNote: 'Home screen, 1 process (fresh install 106.4 MB)',
      meterPlaying: 'UltraFastYT, playing',
      meterPlayingNote: 'Nujabes - Feather, EQ and lyrics on, 1 process',
      meterChrome: 'Chrome, playing',
      meterChromeNote: 'Same song after the ads, 1 fresh tab, all 11 processes',
      methodText: 'Ryzen 9 7950X3D, Windows 11, working set. Idle is with 1,808 plays in the history. Private bytes are 194.0 MB for UltraFastYT and 670.0 MB for Chrome. A local 48 kHz file plays in 172.1 MB. Chrome sat at 325 to 352 MB when idle (December 2026). Startup takes 0.59 s (0.34 to 0.86 s).',
      handoffTitle: 'Press V mid-song. Pick up in the video.',
      handoffBody: 'Press V whenever you like, and the same song continues as its video. Drag the waveform to pick the moment.',
      carryState: 'Keeps your position, queue and A-B repeat',
      carryBack: 'Shift+M takes you back to the music',
      carryShorts: 'Shorts are hidden by default',
      carryEngine: 'Video needs mpv (up to 4K) or FFmpeg (up to 1440p)',
      handoffNote: 'A re-creation built from real app screenshots. Your position carries over when the video keeps the native audio. The song and its video are AI-made demos.',
      tapeKeyLabel: 'Switch between music and video (V key)',
      tapeLabel: 'Where to press V',
      tapeValue: 'Video from {time}',
      soundTitle: 'Push the bass. True-Peak holds the ceiling.',
      soundBody: 'Try the app\'s 10-band EQ right here. Play the demo, drag a point, and hear the sound change as you go.',
      eqPlay: 'Play the demo',
      eqPause: 'Pause',
      eqOn: 'Apply the EQ',
      eqBypass: 'Bypass',
      eqBypassed: 'Bypassed',
      eqActive: 'EQ on',
      eqGroupLabel: '10-band EQ',
      eqBand: '{hz} gain',
      eqPresetsLabel: 'Presets',
      eqFlat: 'Flat',
      eqBass: 'Bass Boost',
      eqVocal: 'Vocal',
      eqAcoustic: 'Acoustic',
      eqElectronic: 'Electronic',
      eqNight: 'Night Mode',
      eqNote: 'Flip it while the demo plays to compare with the original. Presets and filter math match EQ Studio in the app.',
      gainBass: 'Deep bass, kept in check',
      gainBassText: 'A True-Peak limiter holds peaks at -1 dBTP.',
      gainPhones: 'Easier on the ears',
      gainPhonesText: 'BS2B crossfeed blends left and right on headphones.',
      gainMixer: 'Skips the system mixer',
      gainMixerText: 'Turn on WASAPI Exclusive output in Settings (Windows).',
      techTitle: 'Audio engine and GPU rendering specs (48 kHz passthrough, True-Peak FIR, WASAPI Exclusive)',
      pathBody: '48 kHz tracks skip the resampler and pass through bit-exact. The app shows what your music goes through at any moment.',
      route1: 'Decoded on the fly by symphonia and rusty-opus (SIMD)',
      route2: 'Resamples only when needed. The EQ uses RBJ peaking filters (Q 1.1) and a 5 Hz DC blocker',
      route3: 'Blends left and right for headphones and meters loudness in LUFS',
      route4: 'A 48-tap True-Peak limiter watches at 4x and keeps clipping in check',
      route5: 'Optional exclusive output on Windows, with automatic fallback to Shared',
      specSpeed: 'Speed',
      specSpeedVal: 'WSOLA, pitch unchanged',
      specLoud: 'Loudness',
      specLoudVal: 'LUFS and True-Peak, metered live',
      specVideo: 'Video',
      specVideoVal: 'Up to 2160p in H.264 / VP9 / AV1. FFmpeg displays up to 1440p',
      specLyrics: 'Lyrics',
      specLyricsVal: 'LRCLIB and YouTube Music. Nudge by 0.1 s, or 0.5 s with Shift',
      specChords: 'Chords',
      specChordsVal: 'For songs without lyrics (optional engine that runs on your PC)',
      specSkip: 'Skipping',
      specSkipVal: 'SponsorBlock support. Shorts hidden by default',
      specDraw: 'Rendering',
      specDrawVal: 'Pure Rust, straight to the GPU with DirectX 11, Metal or Vulkan',
      specStore: 'Storage',
      specStoreVal: 'SQLite WAL and an offline cache',
      specDesk: 'Desktop',
      specDeskVal: 'Media keys (SMTC), tray and mini player',
      specTheme: 'Themes',
      specThemeVal: '20 themes, custom wallpapers, muted official videos beside the lyrics',
      gallerySectionTitle: 'Inside the app',
      gallerySectionLead: 'Real screens from the desktop app, most of them in Japanese. Songs and lyrics are fictional.',
      galleryTabsLabel: 'Choose a screen',
      galHomeTab: 'Home',
      galHomeAlt: 'Home with the current song, Quick Picks beside it and songs to hear again below',
      galHomeDesc: 'Pick up right where you left off. Quick Picks sit beside the current song, songs to hear again wait below, and Ctrl+K searches music and commands in one place.',
      galStageTab: 'Player & lyrics',
      galStageAlt: 'Cover and title at the top, large synced lyrics with the current line highlighted, and a waveform player along the bottom',
      galStageDesc: 'The current line fills with color as it is sung. Nudge the timing by 0.1 s when a song runs early or late, loop any passage with A-B repeat, and resize the text on the spot.',
      galEqTab: 'EQ Studio',
      galEqAlt: 'Gain curve with the bass raised, controls for ten bands under it, and the headroom and limiter switches on the right',
      galEqDesc: 'Drag the points to shape the sound, or choose Match this track to get a curve suggested for the current song. Auto headroom and the True-Peak limiter keep clipping in check.',
      galCopilotTab: 'Quick actions & Copilot',
      galCopilotAlt: 'Copilot drawer with on-device EQ, focus mix and replay actions above a prompt for AI',
      galCopilotDesc: 'Fit the EQ to the current song, build a 25-minute focus mix or replay the last 10 seconds in one click. 44 of these actions run on your device, with no AI connection.',
      galFull: 'Open full size',
      downloadSectionTitle: 'Download',
      releaseStatus: 'Released {date}',
      releaseStage: 'Early alpha',
      filesTitle: 'Portable build (music, lyrics and EQ included / video uses an external engine)',
      colPlatform: 'System',
      colContents: 'Included',
      colSize: 'Size',
      colDownload: 'Download',
      filesInside: 'Music, synced lyrics, 10-band EQ',
      filesVideoEither: 'Add FFmpeg or mpv for video',
      filesVideoMpv: 'Add mpv for video',
      otherBuilds: 'Music-only builds and SHA-256 commands',
      musicOnlyTitle: 'Music-only builds (no video features)',
      verifyTitle: 'Check the SHA-256',
      viewAllReleases: 'Earlier releases',
      setupTitle: 'First launch',
      setupTabsLabel: 'System to set up',
      setupOpen: 'Unzip and open',
      setupVideo: 'Add video (V)',
      openWin: 'If SmartScreen steps in, choose More info, then Run anyway.',
      openMac: 'In Privacy & Security, choose Open Anyway.',
      openLinux: 'Make it executable, then open it.',
      videoWin: 'Up to 1440p. For 4K, put libmpv-2.dll in the same folder as the exe.',
      videoMac: 'Plays up to 4K.',
      videoLinux: 'mpv plays up to 4K, FFmpeg up to 1440p.',
      setupNote: 'The files are unsigned, so your system asks once on first launch. Restart the app after adding a video engine.',
      trustTitle: 'Public builds and privacy',
      madeByTitle: 'Made by',
      buildTitle: 'Build',
      buildRun: 'GitHub Actions run #53101402888 for v0.2.5',
      adsTitle: 'Ads',
      adsText: 'The app adds no ads of its own and supports SponsorBlock. YouTube may change how it serves its streams.',
      signInTitle: 'Google sign-in',
      signInText: 'Optional. It opens in its own window, and your session is stored encrypted on your device (DPAPI on Windows). Your browser cookies are never touched. If in doubt, stay signed out.',
      quickInstallTitle: 'Install from the command line (PowerShell / curl / Cargo)',
      installTabsLabel: 'Install method',
      installMusicOnly: 'Music-only build',
      installNoStartup: 'Don\'t launch at sign-in',
      installHintWin: 'Checks the download against SHA256SUMS.txt. It only adds a Run registry entry for startup if you turn the switch off.',
      installHintUnix: 'Installs to ~/.local/bin and checks the download against SHA256SUMS.txt. It only starts at login if you turn the switch off. Linux needs glibc 2.35 or later.',
      installHintSource: 'Builds with stable Rust. Debian and Ubuntu need development packages for GTK3, WebKit2GTK 4.1, ALSA, Vulkan and a few more, all listed in the README.',
      copy: 'Copy',
      copied: 'Copied',
      copyFailed: 'Copy failed',
      mcpSectionTitle: 'Control it from AI tools or your shell.',
      mcpSectionLead: 'Run playback, pick songs and set the EQ from Claude, Cursor, VS Code or Codex CLI. UltraFastYT needs no AI API key of its own.',
      toolsTitle: 'All 21 tools and 4 resources',
      toolsPlay: 'Playback and queue',
      toolsFind: 'Search and discovery',
      toolsLists: 'Playlists',
      toolsSet: 'Settings',
      toolsUi: 'Screen and AI',
      toolsRes: 'Resources',
      toolsNote: 'Outlined items operate the screen. Leave them out with mcp --no-ui-tools.',
      snippetTabsLabel: 'Connection examples',
      snippetNoteClaude: 'Finds the running app on its own through instance.json.',
      snippetNoteVscode: 'On macOS and Linux, use "rytm" as the command.',
      snippetNoteCodex: 'The built-in AI Copilot works with Codex CLI, local Ollama, OpenRouter (OAuth) or an OpenAI API key, encrypted on your device.',
      snippetNoteCli: 'UltraFastYT, rytm and ryt take the same commands and talk to the app that is already running.',
      readApiContract: 'API and MCP reference',
      alphaSectionTitle: 'Where the alpha stands',
      alphaSectionLead: 'What works today, and what still needs work.',
      alphaNowTitle: 'Works today',
      alphaNow1: 'Native playback, with similar songs on autoplay',
      alphaNow2: 'V for video, Shift+M back to music, at the same spot',
      alphaNow3: 'Self-updates that verify SHA-256 first',
      alphaWipTitle: 'Being fixed',
      alphaWip1: 'Small bugs on certain systems, DACs and output devices',
      alphaWip2: 'Layout, shortcuts and wording in both languages',
      alphaCaveatTitle: 'Good to know',
      alphaCaveat1: 'Settings, CLI flags and MCP tools may still change',
      alphaCaveat2: 'The files are unsigned, so your system asks on first launch',
      feedbackTitle: 'Bugs and requests',
      feedbackDrawer: 'Report a bug or request a feature without a GitHub account (posted to public Issues)',
      feedbackPrivacyNote: 'No GitHub account needed. Your message is posted publicly to GitHub Issues, and AI may read it while we fix things. Please leave out names, email addresses and other personal details.',
      feedbackKind: 'Type',
      feedbackBug: 'Bug',
      feedbackWish: 'Feature request',
      feedbackOther: 'Other',
      feedbackBody: 'Details (5 to 4000 characters)',
      feedbackSetupLabel: 'Your setup (optional)',
      feedbackSetupPlaceholder: 'e.g. v0.2.5, Windows 11, WASAPI Exclusive',
      feedbackBugPlaceholder: 'What did you do, what did you expect, and what happened instead?',
      feedbackWishPlaceholder: 'What would you like to do, and when would it help?',
      feedbackOtherPlaceholder: 'Share your experience, or anything else you noticed.',
      feedbackSubmit: 'Post publicly',
      alphaReportIssueBtn: 'Or open an issue on GitHub',
      feedbackSending: 'Posting your feedback.',
      feedbackSuccess: 'Posted to GitHub Issues.',
      feedbackSlow: 'Please wait a moment before trying again.',
      feedbackFull: 'The submission limit has been reached. Please try again later.',
      feedbackTooShort: 'Please enter at least 5 non-space characters.',
      feedbackError: 'We could not confirm your submission. Check GitHub Issues before trying again.',
      closingTitle: 'Your music, without the browser tab.',
      closingBody: 'Unzip it, and music, lyrics and EQ are ready to go. No sign-in needed.',
      closingSource: 'Source code and every release on GitHub',
      footerLabel: 'Footer links',
      footerDisclaimer: 'Unofficial client. Not affiliated with YouTube, YouTube Music or Google LLC.',
      footerContributors: 'External review and bug reports',
    },
  });

  const root = document.documentElement;
  const byId = id => document.getElementById(id);
  const all = selector => document.querySelectorAll(selector);
  const patch = (id, props) => Object.assign(byId(id) ?? {}, props);

  const agent = `${navigator.userAgentData?.platform || navigator.platform || ''} ${navigator.userAgent || ''}`.toLowerCase();
  const handheld = /android|iphone|ipad|mobile/.test(agent);

  const state = {
    lang: initialLang(),
    mode: initialMode(),
    platform: detectPlatform(),
    platformChosen: false,
    installer: null,
    musicOnly: false,
    quiet: true,
    screen: initialScreen(),
    snippet: 'claude',
    feedback: null,
    release: shippedRelease(),
  };

  function recall(key) {
    try {
      return window.localStorage.getItem(key);
    } catch {
      return null;
    }
  }

  function remember(key, value) {
    try {
      window.localStorage.setItem(key, value);
    } catch {
      return;
    }
  }

  function initialLang() {
    const asked = [new URLSearchParams(window.location.search).get('lang'), recall(LANG_KEY)];
    return asked.find(lang => lang === 'ja' || lang === 'en') || 'ja';
  }

  function initialMode() {
    return new URLSearchParams(window.location.search).get('axis') === 'cinema' ? 'cinema' : 'music';
  }

  function initialScreen() {
    const shot = new URLSearchParams(window.location.search).get('shot');
    if (shot === null) return OPENING_SCREEN;
    return Object.hasOwn(SCREENS, shot) ? shot : 'stage';
  }

  function syncUrl() {
    if (!window.history?.replaceState) return;
    const query = new URLSearchParams(window.location.search);
    if (query.has('lang')) query.set('lang', state.lang);
    if (state.mode === 'cinema') query.set('axis', 'cinema');
    else query.delete('axis');
    if (state.screen !== OPENING_SCREEN) query.set('shot', state.screen);
    else query.delete('shot');
    const search = query.toString();
    const target = `${search ? '?' + search : (window.location.pathname || './')}${window.location.hash || ''}`;
    window.history.replaceState(null, '', target);
  }

  // Every space in Japanese text is a place to break the line, and so is every hyphen in English.
  // This keeps a number with its unit, a Latin word with its particle or noun, and "10-band" whole.
  // No line starts with a short note in brackets, or ends on the first word of an English sentence.
  // Two names joined by a middle dot stay together, and a longer list may break after one.
  function glue(text) {
    return text
      .replace(/(\d) (?=(?:[kM]?Hz|MB|dB|dBTP|s|秒|項目)(?![a-z]))/g, '$1\u00a0')
      .replace(/(DirectX|Windows|VS|Codex|バンド|10-band) (?=\d|C|EQ)/g, '$1\u00a0')
      .replace(/([\w)]) (?=[ぁ-ん])/g, '$1\u00a0')
      .replace(/\b(\w{1,12}) (?=[ァ-ヶ一-龠])/g, '$1\u00a0')
      .replace(/([ぁ-んァ-ヶ一-龠]) (?=\d)/g, '$1\u00a0')
      .replace(/ ([/+-]) /g, '\u00a0$1\u00a0')
      .replace(/[^、。（）「」]+/g, part => part.split('・').length === 2 ? part.replace('・', '\u2060・\u2060') : part)
      .replace(/([.!?]) ([A-Z]\w*) (?=\w)/g, '$1 $2\u00a0')
      .replace(/(\d|\b(?:A|AI|V|MIT|SHA|Music|True|sign))-(?=\w)/g, '$1-\u2060')
      .replace(/（[^（）]{1,24}）/g, group => '\u2060' + group.replace(/ /g, '\u00a0'))
      .replace(/（V）|→|切り(?=替)/g, '$&\u2060')
      .replace(/(\d)分の(\d)/g, '\u2060$1\u2060分の\u2060$2\u2060')
      .replace(/〜/g, '\u2060$&\u2060');
  }

  function t(key, values = {}) {
    return glue(I18N[state.lang][key].replace(/\{(\w+)\}/g, (_, name) => values[name]));
  }

  function announce(message) {
    patch('liveAnnouncer', { textContent: message });
  }

  const localeListeners = [];

  function renderLocale() {
    root.lang = state.lang;
    root.dataset.lang = state.lang;
    document.title = t('pageTitle');
    for (const node of all('[data-i18n]')) node.textContent = t(node.dataset.i18n);
    for (const node of all('[data-i18n-label]')) node.setAttribute('aria-label', t(node.dataset.i18nLabel));
    for (const node of all('[data-lang-opt]')) node.dataset.on = String(node.dataset.langOpt === state.lang);

    renderRelease();
    renderInstaller();
    renderScreen();
    renderSnippet();
    renderFeedbackFields();
    renderFeedbackStatus();
    for (const render of localeListeners) render();

    const captions = byId('promoVideo').textTracks[0];
    if (captions) captions.mode = state.lang === 'en' ? 'showing' : 'disabled';
  }

  function switchLang() {
    state.lang = state.lang === 'ja' ? 'en' : 'ja';
    remember(LANG_KEY, state.lang);
    syncUrl();
    renderLocale();
  }

  function setMode(mode, updateUrl = true) {
    state.mode = mode;
    root.dataset.mode = mode;
    byId('modeKey')?.setAttribute('aria-pressed', String(mode === 'cinema'));
    if (byId('promoVideo').paused) showFilm(false);
    if (updateUrl) syncUrl();
  }

  let pickScreen = null;
  let tape = null;

  function initMode() {
    const key = byId('modeKey');
    if (!key) return;
    const flip = () => setMode(state.mode === 'music' ? 'cinema' : 'music');
    key.addEventListener('click', flip);

    const shortcuts = {
      v: () => (tape?.onScreen() ? tape.flip() : flip()),
      M: () => {
        setMode('music');
        tape?.show('music');
      },
      l: () => pickScreen?.('stage'),
      e: () => pickScreen?.('eq'),
    };
    const typing = target => target.closest?.('textarea, select, video, [contenteditable], input:not([type="range"], [type="checkbox"], [type="radio"])');
    const release = () => delete root.dataset.down;
    document.addEventListener('keydown', event => {
      if (event.repeat || event.ctrlKey || event.metaKey || event.altKey || typing(event.target)) return;
      if (event.key === 'v') root.dataset.down = '';
      if (Object.hasOwn(shortcuts, event.key)) shortcuts[event.key]();
    });
    document.addEventListener('keyup', release);
    window.addEventListener('blur', release);
  }

  function initTabs(id, onPick) {
    const list = byId(id);
    if (!list) return null;
    const tabs = [...list.querySelectorAll('[role="tab"]')];
    const panel = byId(tabs[0].getAttribute('aria-controls'));
    const pick = (name, focus) => {
      for (const tab of tabs) {
        const on = tab.dataset.tab === name;
        tab.setAttribute('aria-selected', String(on));
        tab.tabIndex = on ? 0 : -1;
        if (on) panel.setAttribute('aria-labelledby', tab.id);
        if (on && focus) tab.focus();
      }
      onPick(name);
    };
    list.addEventListener('click', event => {
      const tab = event.target.closest('[role="tab"]');
      if (tab) pick(tab.dataset.tab);
    });
    list.addEventListener('keydown', event => {
      const at = tabs.indexOf(event.target.closest('[role="tab"]'));
      const down = list.ariaOrientation === 'vertical' && { ArrowDown: at + 1, ArrowUp: at - 1 };
      const next = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1, ...down }[event.key];
      if (at < 0 || next === undefined) return;
      event.preventDefault();
      pick(tabs[(next + tabs.length) % tabs.length].dataset.tab, true);
    });
    return pick;
  }

  function renderScreen() {
    const image = byId('galleryImage');
    if (!image) return;
    const screen = SCREENS[state.screen];
    const src = (state.lang === 'en' && screen.english) || screen.src;
    if (image.getAttribute('src') !== src) image.src = src;
    image.alt = t(screen.alt);
    patch('galleryFull', { href: src });
    patch('galleryDesc', { textContent: t(screen.text) });
  }

  function renderSnippet() {
    const snippet = SNIPPETS[state.snippet];
    patch('snippetCodeBlock', { textContent: snippet.code });
    patch('snippetFileLabel', { textContent: snippet.file });
    patch('snippetProtoLabel', { textContent: snippet.proto });
    patch('snippetNote', { textContent: t(snippet.note) });
  }

  function detectPlatform() {
    if (handheld || agent.includes('win')) return 'win-x64';
    if (agent.includes('mac')) return 'mac-arm64';
    return /linux|x11/.test(agent) ? 'linux-x64' : 'win-x64';
  }

  async function refinePlatform() {
    try {
      const { architecture } = await navigator.userAgentData.getHighEntropyValues(['architecture']);
      if (state.platformChosen || state.platform !== 'mac-arm64' || architecture !== 'x86') return;
      state.platform = 'mac-x64';
      renderRelease();
    } catch {
      return;
    }
  }

  function shippedRelease() {
    const { version, publishedAt, bytes } = SHIPPED;
    const assets = Object.entries(bytes).map(([name, size]) =>
      [name, { name, size, browser_download_url: `${REPO.releasesUrl}/download/${version}/${name}` }]);
    return { version, publishedAt, url: `${REPO.releasesUrl}/tag/${version}`, assets: new Map(assets) };
  }

  function formatSize(bytes) {
    return Number.isFinite(bytes) && bytes > 0 ? `${(bytes / 1048576).toFixed(1)} MB` : '';
  }

  function formatDate(iso) {
    return new Intl.DateTimeFormat(state.lang === 'ja' ? 'ja-JP' : 'en-US', { year: 'numeric', month: 'short', day: 'numeric' }).format(new Date(iso));
  }

  function resolveDownload(platformId, edition) {
    const { triple, altArch, ext } = PLATFORMS[platformId];
    const { version, assets, url } = state.release;
    const suffix = edition === 'musiconly' ? '-musiconly' : '';
    const names = [triple, altArch].map(arch => `${REPO.name}-${version}-${arch}${suffix}.${ext}`);
    const asset = names.map(name => assets.get(name)).find(found => found?.browser_download_url);
    return { name: asset?.name ?? names[0], url: asset?.browser_download_url ?? url, size: formatSize(asset?.size) };
  }

  function renderRelease() {
    const { version, publishedAt, assets, url } = state.release;
    const { os, chip, ext } = PLATFORMS[state.platform];
    const file = resolveDownload(state.platform, 'full');
    const link = { href: file.url, title: file.name };
    const label = t('downloadFor', { os });
    const meta = [version, chip, t('portable', { kind: ext === 'zip' ? 'ZIP' : ext }), file.size].filter(Boolean).join(' · ');

    patch('primaryDownloadBtn', link);
    patch('primaryDownloadLabel', { textContent: label });
    patch('primaryDownloadMeta', { textContent: meta });
    patch('footerDownloadBtn', link);
    patch('footerDownloadLabel', { textContent: label });
    patch('footerDownloadMeta', { textContent: meta });
    patch('headerDownloadBtn', handheld ? { href: '#download' } : link);
    patch('headerDownloadLabel', { textContent: t('getFor', { os }) });
    patch('platformSelect', { value: state.platform });

    patch('matrixVersionTag', { textContent: version });
    patch('matrixReleaseStatus', { textContent: t('releaseStatus', { date: formatDate(publishedAt) }) });
    patch('sha256Link', { href: assets.get('SHA256SUMS.txt')?.browser_download_url ?? url });
    patch('verifyWinCode', { textContent: `Get-FileHash .\\${resolveDownload('win-x64', 'full').name} -Algorithm SHA256` });

    for (const link of all('[data-dl-platform]')) {
      const listed = resolveDownload(link.dataset.dlPlatform, link.dataset.dlEdition);
      link.href = listed.url;
      link.title = listed.name;
      link.closest('tr, li').querySelector('[data-dl-size]').textContent = listed.size;
    }
    for (const row of all('[data-row-platform]')) row.dataset.on = String(row.dataset.rowPlatform === state.platform);
  }

  async function fetchRelease() {
    try {
      const controller = new AbortController();
      const timer = window.setTimeout(() => controller.abort(), 7000);
      const response = await fetch(REPO.releasesApi, { headers: { Accept: 'application/vnd.github+json' }, signal: controller.signal });
      window.clearTimeout(timer);
      if (!response.ok) return;
      const [release] = await response.json();
      if (!release.tag_name || !release.assets?.length) return;
      state.release = {
        version: release.tag_name.trim(),
        publishedAt: release.published_at,
        url: release.html_url || REPO.releasesUrl,
        assets: new Map(release.assets.map(asset => [asset.name, asset])),
      };
      renderRelease();
    } catch {
      return;
    }
  }

  function renderInstaller() {
    const installer = INSTALLERS[state.installer];
    if (!installer) return;
    const flags = [state.musicOnly && installer.musicFlag, state.quiet && installer.quietFlag].filter(Boolean);
    patch('installCommandCode', { textContent: installer.command(flags) });
    patch('installHint', { textContent: t(installer.hint) });
    patch('optMusicOnly', { checked: state.musicOnly });
    patch('optMusicOnlyFlag', { textContent: installer.musicFlag });
    patch('optNoStartup', { checked: state.quiet });
    patch('optNoStartupFlag', { textContent: installer.quietFlag });
    patch('optNoStartupRow', { hidden: !installer.quietFlag });
  }

  let pickInstaller = null;
  let pickSetup = null;

  // The buttons, the file table, the setup steps and the install command all show one platform.
  function followPlatform() {
    const { os, install } = PLATFORMS[state.platform];
    pickInstaller?.(install);
    pickSetup?.(os);
    renderRelease();
  }

  function choosePlatform(id) {
    state.platform = id;
    state.platformChosen = true;
    followPlatform();
  }

  function initDownloads() {
    pickInstaller = initTabs('installTabs', name => {
      state.installer = name;
      renderInstaller();
    });
    pickSetup = initTabs('setupTabs', os => {
      for (const steps of all('[data-setup]')) steps.hidden = steps.dataset.setup !== os;
      if (PLATFORMS[state.platform].os !== os) choosePlatform(Object.keys(PLATFORMS).find(id => PLATFORMS[id].os === os));
    });
    const platform = byId('platformSelect');
    platform?.addEventListener('change', () => choosePlatform(platform.value));
    for (const [id, option] of [['optMusicOnly', 'musicOnly'], ['optNoStartup', 'quiet']]) {
      const input = byId(id);
      input?.addEventListener('change', () => {
        state[option] = input.checked;
        renderInstaller();
      });
    }
    followPlatform();
  }

  async function copyText(text) {
    if (navigator.clipboard) return navigator.clipboard.writeText(text);
    const helper = document.createElement('textarea');
    helper.value = text;
    helper.className = 'sr-only';
    document.body.append(helper);
    helper.select();
    const done = document.execCommand('copy');
    helper.remove();
    if (!done) throw new Error('clipboard unavailable');
  }

  function wireCopy(button, label, read) {
    let timer = 0;
    button.addEventListener('click', async () => {
      window.clearTimeout(timer);
      const result = await copyText(read()).then(() => 'copied', () => 'copyFailed');
      label.textContent = t(result);
      announce(t(result));
      timer = window.setTimeout(() => { label.textContent = t(label.dataset.i18n); }, 1800);
    });
  }

  function initCopy() {
    for (const button of all('[data-copy-target]')) wireCopy(button, button, () => byId(button.dataset.copyTarget).textContent);
    const page = byId('copyPageUrlBtn');
    if (page) wireCopy(page, page.querySelector('[data-i18n]'), () => window.location.href.split('#')[0]);
  }

  function showFilm(open) {
    if (open) root.dataset.film = 'open';
    else delete root.dataset.film;
    byId('promoVideo').inert = !open;
  }

  function initFilm() {
    const video = byId('promoVideo');
    const start = () => {
      showFilm(true);
      video.muted = false;
      video.currentTime = 0;
      video.play().catch(() => {});
      video.focus?.({ preventScroll: true });
    };
    byId('promoSoundBtn').addEventListener('click', start);
    byId('filmCover')?.addEventListener('click', start);
    video.addEventListener('ended', () => showFilm(false));
  }

  function clock(seconds) {
    return `${Math.floor(seconds / 60)}:${String(Math.floor(seconds % 60)).padStart(2, '0')}`;
  }

  function initTape() {
    const box = byId('tape');
    if (!box) return;
    const range = byId('tapeRange');
    const key = byId('tapeKey');
    // One outline of the song. The stylesheet cuts it into bars that sit on whole pixels at any width.
    const half = [...TAPE.levels].map(level => 1 + parseInt(level, 36) / 35 * 47);
    const side = sign => half.map((size, index) => `${index + 0.5} ${(50 + sign * size).toFixed(1)}`);
    byId('tapeWave').setAttribute('d', `M${[...side(-1), ...side(1).reverse()].join('L')}Z`);

    const show = mode => {
      box.dataset.mode = mode;
      key.setAttribute('aria-pressed', String(mode === 'cinema'));
    };
    const flip = () => show(box.dataset.mode === 'cinema' ? 'music' : 'cinema');
    const render = () => {
      // Until someone drags, the picture is the screenshot's own, and its clock shows where the music
      // screen stands, because that is the position V hands over.
      if (box.dataset.live === undefined) range.value = TAPE.shown[state.lang];
      const second = Number(range.value);
      const frame = Math.floor(second / TAPE.frameEvery);
      box.style.setProperty('--at', second / TAPE.seconds);
      range.setAttribute('aria-valuetext', t('tapeValue', { time: clock(second) }));
      patch('tapeTime', { textContent: clock(second) });
      patch('tapeClock', { textContent: clock(second) });
      patch('dockClock', { textContent: clock(second) });
      byId('tapeFrame').style.backgroundPosition = `${frame % TAPE.columns / (TAPE.columns - 1) * 100}% ${Math.floor(frame / TAPE.columns) / (TAPE.rows - 1) * 100}%, center`;
    };
    key.addEventListener('click', flip);
    range.addEventListener('input', () => {
      box.dataset.live = '';
      show('cinema');
      render();
    });
    const onScreen = () => {
      const { top, bottom } = box.getBoundingClientRect();
      return top < window.innerHeight * 0.6 && bottom > window.innerHeight * 0.4;
    };
    tape = { flip, show, onScreen };
    localeListeners.push(render);
  }

  // EQ Studio in the app runs a monotone cubic through the ten gains (Fritsch-Carlson), so the line
  // meets every knob and never overshoots. Half a band at each end levels out to the edge.
  function gainPath(gains) {
    const y = gain => (200 - gain / EQ.view * 200).toFixed(1);
    const rise = gains.slice(1).map((gain, index) => gain - gains[index]);
    const slope = gains.map((_, index) => {
      const before = rise[index - 1] ?? rise[index];
      const after = rise[index] ?? rise[index - 1];
      return before * after > 0 ? (before + after) / 2 : 0;
    });
    rise.forEach((step, index) => {
      const reach = step ? Math.hypot(slope[index], slope[index + 1]) / Math.abs(step) : Infinity;
      if (reach <= 3) return;
      slope[index] *= 3 / reach;
      slope[index + 1] *= 3 / reach;
    });
    const curve = rise.map((_, index) => {
      const x = 50 + index * 100;
      return `C${(x + 100 / 3).toFixed(1)} ${y(gains[index] + slope[index] / 3)} ${(x + 200 / 3).toFixed(1)} ${y(gains[index + 1] - slope[index + 1] / 3)} ${x + 100} ${y(gains[index + 1])}`;
    });
    const left = y(gains[0] - slope[0] / 4);
    const right = y(gains.at(-1) + slope.at(-1) / 4);
    return `M0 ${left}Q25 ${left} 50 ${y(gains[0])}${curve.join('')}Q975 ${right} 1000 ${right}`;
  }

  function peakingDb(hz, center, gain) {
    if (!gain) return 0;
    const a = 10 ** (gain / 40);
    const w0 = 2 * Math.PI * center / EQ.rate;
    const alpha = Math.sin(w0) / (2 * EQ.q);
    const w = 2 * Math.PI * hz / EQ.rate;
    const power = (b0, b1, b2) => ((b0 + b2) * Math.cos(w) + b1) ** 2 + ((b0 - b2) * Math.sin(w)) ** 2;
    const middle = -2 * Math.cos(w0);
    return 10 * Math.log10(power(1 + alpha * a, middle, 1 - alpha * a) / power(1 + alpha / a, middle, 1 - alpha / a));
  }

  // The loudest point of all ten filters together, which is more than the highest knob.
  function peakBoost(gains) {
    const sweep = Array.from({ length: 121 }, (_, index) => 20 * 2 ** (index / 12));
    return Math.max(0, ...sweep.map(hz => gains.reduce((sum, gain, index) => sum + peakingDb(hz, EQ.hz[index], gain), 0)));
  }

  function initEq() {
    const bands = byId('eqBands');
    if (!bands) return;
    const video = byId('promoVideo');
    const play = byId('eqPlay');
    const on = byId('eqOn');
    const canvas = byId('eqSpectrum');
    const octaves = Math.log2(EQ.hz.at(-1) / EQ.hz[0]);
    const gains = [...EQ.presets.bass];
    const label = hz => hz < 1000 ? `${hz} Hz` : `${hz / 1000} kHz`;
    let audio = null;

    const inputs = EQ.hz.map((hz, index) => {
      const band = document.createElement('label');
      const input = document.createElement('input');
      const value = document.createElement('b');
      const name = document.createElement('span');
      Object.assign(input, { type: 'range', min: -EQ.limit, max: EQ.limit, step: 0.1 });
      name.textContent = label(hz);
      band.append(input, name, value);
      bands.append(band);
      input.addEventListener('input', () => {
        gains[index] = Number(input.value);
        render();
      });
      return { input, value, hz };
    });

    function render() {
      const line = gainPath(gains);
      byId('eqLine').setAttribute('d', line);
      byId('eqFill').setAttribute('d', `${line}V200H0Z`);
      byId('eqGraph').dataset.on = String(on.checked);
      patch('eqOffLabel', { textContent: t(on.checked ? 'eqBypass' : 'eqBypassed') });
      inputs.forEach(({ input, value, hz }, index) => {
        const text = `${gains[index] < 0 ? '' : '+'}${gains[index].toFixed(1)}`;
        input.value = gains[index];
        input.setAttribute('aria-label', t('eqBand', { hz: label(hz) }));
        input.setAttribute('aria-valuetext', `${text} dB`);
        value.textContent = text;
      });
      for (const button of all('[data-preset]')) {
        button.setAttribute('aria-pressed', String(EQ.presets[button.dataset.preset].every((gain, index) => gain === gains[index])));
      }
      if (audio) {
        const now = audio.context.currentTime;
        audio.headroom.gain.setTargetAtTime(on.checked ? 10 ** (-peakBoost(gains) / 20) : 1, now, 0.03);
        audio.filters.forEach((filter, index) => filter.gain.setTargetAtTime(on.checked ? gains[index] : 0, now, 0.03));
      }
    }

    function connect() {
      const context = new AudioContext();
      const headroom = context.createGain();
      const filters = EQ.hz.map(frequency => new BiquadFilterNode(context, { type: 'peaking', frequency, Q: EQ.q, gain: 0 }));
      const analyser = new AnalyserNode(context, { fftSize: 4096, smoothingTimeConstant: 0.78 });
      [context.createMediaElementSource(video), headroom, ...filters, analyser, context.destination].reduce((from, to) => from.connect(to));
      audio = { context, headroom, filters, analyser, bins: new Uint8Array(analyser.frequencyBinCount) };
      render();
    }

    function drawSpectrum() {
      const { width, height } = canvas.getBoundingClientRect();
      const ratio = window.devicePixelRatio || 1;
      if (canvas.width !== Math.round(width * ratio)) Object.assign(canvas, { width: Math.round(width * ratio), height: Math.round(height * ratio) });
      const pen = canvas.getContext('2d');
      pen.clearRect(0, 0, canvas.width, canvas.height);
      if (video.paused) return;
      audio.analyser.getByteFrequencyData(audio.bins);
      pen.fillStyle = getComputedStyle(canvas).color;
      const binHz = audio.context.sampleRate / audio.analyser.fftSize;
      const count = Math.floor(width / 7);
      for (let index = 0; index < count; index++) {
        const hz = EQ.hz[0] * 2 ** (((index + 0.5) / count - 0.05) / 0.9 * octaves);
        const level = audio.bins[Math.min(audio.bins.length - 1, Math.round(hz / binHz))] / 255;
        const tall = level ** 1.6 * canvas.height;
        pen.fillRect(Math.round(index * 7 * ratio), canvas.height - tall, Math.max(1, Math.round(2 * ratio)), tall);
      }
      if (!window.matchMedia('(prefers-reduced-motion: reduce)').matches) window.requestAnimationFrame(drawSpectrum);
    }

    const renderPlay = () => {
      play.setAttribute('aria-pressed', String(!video.paused));
      byId('eqPlayLabel').textContent = t(video.paused ? 'eqPlay' : 'eqPause');
    };
    play.addEventListener('click', () => {
      if (!video.paused) {
        video.pause();
        return;
      }
      showFilm(true);
      if (!audio) connect();
      video.muted = false;
      video.play().catch(() => {});
    });
    video.addEventListener('play', () => {
      renderPlay();
      if (!audio && typeof AudioContext === 'function') {
        try {
          connect();
        } catch {
          return;
        }
      }
      if (!audio) return;
      audio.context.resume();
      drawSpectrum();
    });
    video.addEventListener('pause', renderPlay);
    on.addEventListener('change', render);
    for (const button of all('[data-preset]')) {
      button.addEventListener('click', () => {
        gains.splice(0, gains.length, ...EQ.presets[button.dataset.preset]);
        render();
      });
    }
    localeListeners.push(render, renderPlay);
  }

  function renderFeedbackFields() {
    const { kind, text, setup } = byId('feedbackForm').elements;
    const hints = { bug: 'feedbackBugPlaceholder', wish: 'feedbackWishPlaceholder', other: 'feedbackOtherPlaceholder' };
    byId('feedbackSetupGroup').hidden = kind.value !== 'bug';
    text.placeholder = t(hints[kind.value]);
    setup.placeholder = t('feedbackSetupPlaceholder');
  }

  function renderFeedbackStatus() {
    if (!state.feedback) return;
    const { key, number } = state.feedback;
    const status = byId('feedbackStatus');
    status.textContent = t(key);
    if (key === 'feedbackSending' || key === 'feedbackTooShort') return;

    const link = document.createElement('a');
    link.target = '_blank';
    link.rel = 'noopener noreferrer';
    link.href = number ? `${REPO.issuesUrl}/${number}` : REPO.issuesUrl;
    link.textContent = number ? `#${number}` : 'GitHub Issues';
    status.append(' ', link);
  }

  function cleanFeedbackText(value) {
    return value.replace(/\r\n?/g, '\n').replace(/[\0-\x08\x0b-\x1f\x7f\u00ad\u200b\u200e\u200f\u2028-\u202e\u2060-\u206f\ufeff\u{e0000}-\u{e007f}]/gu, '').trim();
  }

  function issueNumber(data) {
    if (Number.isSafeInteger(data.number) && data.number > 0) return data.number;
    const prefix = REPO.issuesUrl + '/';
    if (typeof data.url !== 'string' || !data.url.startsWith(prefix)) return null;
    const id = data.url.slice(prefix.length);
    return /^[1-9]\d*$/.test(id) && Number.isSafeInteger(Number(id)) ? Number(id) : null;
  }

  async function submitFeedback(event) {
    event.preventDefault();
    const form = event.currentTarget;
    const submit = byId('feedbackSubmitBtn');
    if (submit.disabled) return;

    const { kind, text, setup, site } = form.elements;
    if (!site.value && cleanFeedbackText(text.value).replace(/\s+/g, '').length < 5) {
      state.feedback = { key: 'feedbackTooShort' };
      renderFeedbackStatus();
      text.focus?.();
      return;
    }
    const payload = {
      kind: kind.value,
      text: text.value,
      setup: kind.value === 'bug' ? setup.value : '',
      site: site.value,
    };
    submit.disabled = true;
    text.readOnly = setup.readOnly = true;
    for (const radio of kind) radio.disabled = true;
    state.feedback = { key: 'feedbackSending' };
    renderFeedbackStatus();
    try {
      const response = await fetch(REPO.issueRelayUrl, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        signal: AbortSignal.timeout(20000),
        body: JSON.stringify(payload),
      });
      const data = await response.json();
      const number = response.status === 201 && issueNumber(data);
      if (number) {
        state.feedback = { key: 'feedbackSuccess', number };
        form.reset();
        renderFeedbackFields();
      } else if (response.status === 400 && data.why === 'form') {
        state.feedback = { key: 'feedbackTooShort' };
      } else if (response.status === 429 && data.why === 'slow') {
        state.feedback = { key: 'feedbackSlow' };
      } else if (response.status === 429 && data.why === 'full') {
        state.feedback = { key: 'feedbackFull' };
      } else {
        state.feedback = { key: 'feedbackError' };
      }
    } catch {
      state.feedback = { key: 'feedbackError' };
    } finally {
      submit.disabled = false;
      text.readOnly = setup.readOnly = false;
      for (const radio of kind) radio.disabled = false;
      renderFeedbackStatus();
    }
  }

  function initFeedback() {
    const form = byId('feedbackForm');
    for (const radio of form.elements.kind) radio.addEventListener('change', renderFeedbackFields);
    form.addEventListener('submit', submitFeedback);
    byId('feedbackSubmitBtn').disabled = false;
  }

  byId('langToggle').addEventListener('click', switchLang);
  initMode();
  initFilm();
  setMode(state.mode, false);
  initTape();
  pickScreen = initTabs('deckTabs', name => {
    state.screen = name;
    renderScreen();
    syncUrl();
  });
  if (pickScreen && state.screen !== OPENING_SCREEN) pickScreen(state.screen);
  initEq();
  initTabs('snippetTabs', name => {
    state.snippet = name;
    renderSnippet();
  });
  initDownloads();
  initCopy();
  initFeedback();
  renderLocale();
  refinePlatform();
  fetchRelease();
})();
