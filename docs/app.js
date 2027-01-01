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
    'win-x64': { os: 'Windows', name: 'Windows x64', triple: 'windows-x86_64', altArch: 'x86_64-pc-windows-msvc', ext: 'zip', install: 'powershell' },
    'mac-arm64': { os: 'Mac', chip: 'Apple Silicon', name: 'macOS Apple Silicon', triple: 'aarch64-apple-darwin', altArch: 'macos-arm64', ext: 'tar.gz', install: 'unix' },
    'mac-x64': { os: 'Mac', chip: 'Intel', name: 'macOS Intel', triple: 'x86_64-apple-darwin', altArch: 'macos-x86_64', ext: 'tar.gz', install: 'unix' },
    'linux-x64': { os: 'Linux', name: 'Linux x64', triple: 'x86_64-unknown-linux-gnu', altArch: 'linux-x86_64', ext: 'tar.gz', install: 'unix' },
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
    stage: { src: 'assets/screen-stage.png', english: 'assets/screen-stage-en.webp', alt: 'galStageAlt', text: 'galStageDesc' },
    eq: { src: 'assets/screen-eq.png', alt: 'galEqAlt', text: 'galEqDesc' },
    copilot: { src: 'assets/screen-copilot.png', alt: 'galCopilotAlt', text: 'galCopilotDesc' },
    home: { src: 'assets/screen-home.png', alt: 'galHomeAlt', text: 'galHomeDesc' },
  });

  // The hero and the V demo show the player, and the EQ demo sits right above. Copilot is the screen not seen yet.
  const OPENING_SCREEN = 'copilot';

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

  // Idle working set of v0.2.5 in MB, with a new library and with 1,808 plays in the history.
  const IDLE_MB = Object.freeze({ fresh: 106.4, library: 124 });

  const TAPE = Object.freeze({
    seconds: 139,
    shown: { ja: 43, en: 47 },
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
      heroPlatforms: 'Windows · macOS · Linux · 日本語 / English',
      heroTitle: 'YouTube Music を、軽く、いい音で。',
      heroLead: '停止時のメモリは Chrome の約3分の1。10バンド EQ で音を整え、V キーで続きから映像へ。非公式のデスクトップアプリです。',
      copyPageUrl: 'PC で開く URL をコピー',
      downloadFor: '{os} 版をダウンロード',
      getFor: '{os} 版を入手',
      platformLabel: '対象の OS を選ぶ',
      portable: 'ポータブル {kind}',
      trustStart: '解凍してすぐ再生',
      trustLogin: 'ログイン / Premium 不要',
      trustAds: 'アプリ内広告枠なし',
      trustAccount: '任意の Google ログインで高評価・プレイリスト・履歴が加わります。ブラウザの Cookie には触れません。',
      trustFree: '無料',
      trustSource: 'MIT 公開（GitHub Actions ビルド）',
      trustAlpha: '初期アルファ版',
      allFiles: '全 OS・映像エンジン・初回起動 ↓',
      modeKeyLabel: '映像モード（V キー）',
      modeMusic: '音楽',
      modeCinema: '映像',
      coverLabel: '紹介動画を音つきで最初から再生',
      demoTitle: '67秒で見る UltraFastYT',
      promoSoundBtn: '音を出して最初から再生',
      promoDisclosure: 'v0.2.4 の実機画面を収録（待ち時間や速度は一部編集）。デモ曲・ジャケット・MV は AI制作、再生数などは架空です。',
      proofLabel: 'v0.2.5 の実測値と音の仕様',
      idleRange: '106〜124 MB',
      proofMemory: '停止時メモリ（実再生 194 MB / Chrome 停止時 325 MB）',
      startTime: '0.59 秒',
      proofStart: 'v0.2.5 起動中央値（10回・7950X3D）',
      proofSound: '音割れ防止リミッター・排他出力対応',
      memoryTitle: 'Web ページではないから、軽い。',
      memoryBody: '純 Rust のネイティブアプリです。画面は DirectX 11 / Metal / Vulkan で GPU に直接描きます。',
      methodPc: '測定環境',
      methodPcText: 'Ryzen 9 7950X3D・Windows 11、Working Set の値。Chrome は同じ PC の全プロセス合計（2026年12月）。',
      methodPlaying: '再生中',
      methodPlayingText: 'Nujabes - Feather を HTTPS 再生し、ベースブーストと歌詞画面をオン（194.3 MB）。ローカル 48 kHz 音源時は 172.1 MB。Chrome の同曲ストリーミングは自動再生制限のため未計測。',
      methodStart: '起動',
      methodStartText: 'ウィンドウが見えるまで 0.59 秒。一度起動したあとに10回測った中央値（0.34〜0.86 秒）。',
      meterTitle: 'メモリ使用量（v0.2.5 実測）',
      meterPickLabel: '停止時のライブラリ',
      meterFresh: '入れたばかり',
      meterLibrary: '再生履歴 1,808件',
      meterAlt: 'メモリの比較。UltraFastYT は停止時 106.4 から 124.0 MB、YouTube Music の実再生中 194.3 MB。Chrome の YouTube Music は停止時 325 から 352 MB',
      meterIdle: 'UltraFastYT 停止時',
      meterIdleNote: 'v0.2.5・ホーム画面',
      meterPlaying: 'UltraFastYT 再生中',
      meterPlayingNote: '実 YouTube Music 再生 + 10バンド EQ + 歌詞',
      meterChrome: 'Chrome の YouTube Music',
      meterChromeNote: '停止時・1タブ・拡張機能なし',
      chromeRange: '325〜352 MB',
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
      soundTitle: '低音を上げても、音が割れない。',
      soundBody: 'アプリの 10バンド EQ を、ここで試せます。再生して点を上下に動かすと、紹介動画の音がその場で変わります。',
      eqPlay: 'EQ を通して再生',
      eqPause: '一時停止',
      eqOn: 'EQ を効かせる',
      eqGroupLabel: '10バンド EQ',
      eqBand: '{hz} のゲイン',
      eqPresetsLabel: 'プリセット',
      eqFlat: 'フラット',
      eqBass: 'ベースブースト',
      eqVocal: 'ボーカル',
      eqAcoustic: 'アコースティック',
      eqElectronic: 'エレクトロニック',
      eqNight: 'ナイトモード',
      eqNote: 'プリセットの値、計算式（RBJ ピーキング、Q 1.1）、曲線の描き方は、アプリの EQ スタジオと同じです。',
      gainBass: '音割れしない重低音',
      gainBassText: 'True-Peak リミッターが -1 dBTP で抑えます。',
      gainPhones: 'ヘッドホンで聴き疲れしにくい',
      gainPhonesText: 'BS2B クロスフィードが左右の音をなじませます。',
      gainMixer: 'OS のミキサーを回避',
      gainMixerText: '設定で WASAPI 排他出力に切り替えられます（Windows）。',
      techTitle: 'オーディオエンジンと GPU 描画の技術仕様（48 kHz パススルー・True-Peak FIR・WASAPI 排他）',
      pathBody: '48 kHz の曲はリサンプリングをせず、ビット一致で次の段へ渡します。いま何を通っているかは、アプリの中でいつでも確かめられます。',
      route1: 'symphonia と rusty-opus（SIMD）で、その場でデコード',
      route2: '必要なときだけ変換。EQ には 5 Hz の DC ブロッカー付き',
      route3: 'ヘッドホンの左右をなじませ、音の大きさを LUFS で測る',
      route4: '48 タップ、4 倍で見張る True-Peak リミッターが音割れを防ぐ',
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
      specDrawVal: '純 Rust。DirectX 11 / Metal / Vulkan で GPU に直接',
      specStore: '保存',
      specStoreVal: 'SQLite WAL とオフラインキャッシュ',
      specDesk: 'OS 連携',
      specDeskVal: 'メディアキー（SMTC）、トレイ、ミニプレイヤー',
      specTheme: '見た目',
      specThemeVal: '20 テーマ、壁紙、公式 MV のミュート再生',
      gallerySectionTitle: '実際の画面',
      gallerySectionLead: 'デスクトップ版の実機画面です。曲と歌詞は架空です。',
      galleryTabsLabel: '画面を選ぶ',
      galStageTab: 'プレイヤーと歌詞',
      galStageAlt: '左にジャケット、中央に今の行を強調した歌詞、右に再生キュー',
      galStageDesc: '歌詞を追いながら、タイミングを調整したり好きな区間を繰り返したりできます。右のキューでは曲の検索や並べ替えができます。',
      galEqTab: 'EQ スタジオ',
      galEqAlt: '低音と高音を持ち上げた EQ のゲインカーブと、その下に並ぶ10個の帯域別コントロール',
      galEqDesc: 'カーブ上の点をドラッグして調整します。「この曲に合わせる」を選ぶと、再生中の曲を測って EQ を提案します。',
      galCopilotTab: 'AI Copilot',
      galCopilotAlt: '曲別 EQ や集中ミックスなど端末内で使える操作と、AI に送る質問を分けて表示した Copilot',
      galCopilotDesc: '25分の集中ミックスや、直前の10秒のリピート。選ぶだけで使えて、44種は AI 接続なしで動きます。',
      galHomeTab: 'ホーム',
      galHomeAlt: 'ホームに、再生中の曲とクイックピック、下にもう一度聴きたい曲を表示',
      galHomeDesc: '前回の続きから再開できます。クイックピックの行にカーソルを合わせると、次に再生、キューへの追加、高評価を選べます。',
      galFull: '原寸で見る（1536 × 864）',
      keysTitle: 'よく使うキー',
      keyPlay: '再生 / 一時停止',
      keyPalette: '曲や操作を検索',
      keyLyrics: '歌詞の画面',
      keyEq: 'EQ スタジオ',
      downloadSectionTitle: 'ダウンロード',
      releaseStatus: '{date} 公開',
      filesTitle: '解凍してすぐ使えるポータブル版',
      colPlatform: 'OS',
      colFullArchive: '推奨ダウンロード（Full: 音楽 + 映像）',
      otherBuilds: 'Music 専用版・SHA-256 検証コマンド',
      musicOnlyTitle: 'Music 専用版（映像の機能なし）',
      verifyTitle: 'SHA-256 で確かめる',
      viewAllReleases: '過去のリリース',
      openTitle: '初回の開き方',
      openText: '解凍したフォルダーから開きます。未署名のため、初回だけ OS の確認が出ます。',
      openWin: 'SmartScreen の「詳細情報」→「実行」',
      openMac: '「プライバシーとセキュリティ」→「このまま開く」',
      openLinux: '実行権限を付けてから開く',
      videoTitle: '映像切替（V）の追加エンジン',
      videoText: '音楽・歌詞・EQ だけなら不要。入れたあとはアプリを開き直してください。',
      video1440: '最大 1440p',
      video2160: '最大 4K',
      videoWinNote: '4K は libmpv-2.dll を exe 横に配置',
      privacyTitle: '公開ビルドとプライバシー',
      buildText: 'MIT のソースを公開の GitHub Actions でビルドし、SHA256SUMS.txt を添えています。',
      buildLink: 'ビルド手順を見る',
      adsTitle: '広告',
      adsText: 'アプリ独自の広告枠なし（SponsorBlock 対応）',
      cookieTitle: 'Cookie',
      cookieText: 'ブラウザの Cookie には触れません',
      signInTitle: 'ログイン',
      signInText: '任意。高評価・プレイリスト・履歴が加わります',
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
      mcpSectionLead: 'Claude、Cursor、VS Code、Codex CLI から、再生も選曲も EQ も操作できます。UltraFastYT 側に AI の API キーは要りません。内蔵 Copilot にある44種の端末内操作は、AI 接続なしで動きます。',
      toolsTitle: '全 21 ツール・4 リソースの一覧',
      toolsPlay: '再生とキュー',
      toolsFind: '検索と発見',
      toolsLists: 'プレイリスト',
      toolsSet: '設定',
      toolsUi: '画面と AI',
      toolsRes: 'リソース',
      noUiTools: '画面を触る操作を外す',
      snippetTabsLabel: 'つなぎ方の例',
      snippetNoteClaude: '起動中のアプリは instance.json から自動で見つかります。',
      snippetNoteVscode: 'macOS と Linux では、command を "rytm" に置き換えてください。',
      snippetNoteCodex: '内蔵の AI Copilot は Codex CLI、ローカルの Ollama、OpenRouter（OAuth）、OpenAI API キー（DPAPI で暗号化）に対応します。',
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
      closingTitle: 'いつもの曲を、軽いデスクトップで。',
      closingBody: '解凍して開くだけ。ログインも、インストールもいりません。',
      closingSource: 'MIT のソースと全リリースを GitHub で見る',
      footerLabel: 'フッターのリンク',
      footerDisclaimer: '非公式クライアントです。YouTube、YouTube Music、Google LLC とは関係ありません。',
      footerContributors: '外部レビュー・不具合報告',
    },
    en: {
      pageTitle: 'UltraFastYT · YouTube Music, light and hi-fi',
      skipToMain: 'Skip to main content',
      homeLabel: 'UltraFastYT home',
      navLabel: 'On this page',
      langLabel: 'Switch language (日本語 / English)',
      navMemory: 'Memory',
      navHandoff: 'Video switch',
      navSound: 'Sound & EQ',
      navDownload: 'Download',
      navFeedback: 'Feedback',
      heroPlatforms: 'Windows · macOS · Linux · English / 日本語',
      heroTitle: 'YouTube Music, light and hi-fi.',
      heroLead: 'Idle memory is about a third of Chrome\'s. Shape the sound with a 10-band EQ, then press V to carry on in the video. An unofficial desktop app for YouTube Music.',
      copyPageUrl: 'Copy link for your PC',
      downloadFor: 'Download for {os}',
      getFor: 'Get for {os}',
      platformLabel: 'Choose an operating system',
      portable: 'Portable {kind}',
      trustStart: 'Unzip and play',
      trustLogin: 'No sign-in or Premium',
      trustAds: 'No app ad slots',
      trustAccount: 'Optional Google sign-in adds your likes, playlists and history. Browser cookies stay untouched.',
      trustFree: 'Free',
      trustSource: 'MIT source, built by GitHub Actions',
      trustAlpha: 'Early alpha',
      allFiles: 'All systems, video engine, first launch ↓',
      modeKeyLabel: 'Video mode (V key)',
      modeMusic: 'Music',
      modeCinema: 'Video',
      coverLabel: 'Play the film from the start with sound',
      demoTitle: 'UltraFastYT in 67 seconds',
      promoSoundBtn: 'Play from start with sound',
      promoDisclosure: 'Recorded on the v0.2.4 desktop app with edited waits and speeds. Demo songs, cover art and MV are AI-made, and play counts are fictional.',
      proofLabel: 'v0.2.5 measurements and audio specs',
      idleRange: '106 to 124 MB',
      proofMemory: 'Idle memory (194 MB streaming / Chrome 325 MB idle)',
      startTime: '0.59 s',
      proofStart: 'v0.2.5 startup median (10 runs, 7950X3D)',
      proofSound: 'True-Peak limiter & exclusive output',
      memoryTitle: 'Not a web page, so it stays light.',
      memoryBody: 'A native app in pure Rust. It draws straight to the GPU through DirectX 11 / Metal / Vulkan.',
      methodPc: 'Test PC',
      methodPcText: 'Ryzen 9 7950X3D, Windows 11, working set. Chrome on the same PC, all processes added up (December 2026).',
      methodPlaying: 'Playing',
      methodPlayingText: 'Nujabes - Feather over HTTPS, with Bass Boost and the lyrics screen on (194.3 MB). A local 48 kHz file: 172.1 MB. Not measured in Chrome, where autoplay limits kept the song paused.',
      methodStart: 'Startup',
      methodStartText: '0.59 s until the window is visible. Median of 10 runs after one warm-up (0.34 to 0.86 s).',
      meterTitle: 'Memory in use (v0.2.5, measured)',
      meterPickLabel: 'Library while idle',
      meterFresh: 'Fresh install',
      meterLibrary: '1,808 plays in history',
      meterAlt: 'Memory compared. UltraFastYT uses 106.4 to 124.0 MB idle and 194.3 MB while streaming YouTube Music. YouTube Music in Chrome uses 325 to 352 MB idle',
      meterIdle: 'UltraFastYT, idle',
      meterIdleNote: 'v0.2.5, Home screen',
      meterPlaying: 'UltraFastYT, playing',
      meterPlayingNote: 'Real YouTube Music stream + 10-band EQ + lyrics',
      meterChrome: 'YouTube Music in Chrome',
      meterChromeNote: 'Idle, one tab, no extensions',
      chromeRange: '325 to 352 MB',
      handoffTitle: 'Press V mid-song. Video picks up right there.',
      handoffBody: 'Press V at any point in a song, and the app carries on in its video. Drag the waveform to pick the moment.',
      carryState: 'Position, queue and A-B repeat carry over',
      carryBack: 'Shift+M takes you back to music anytime',
      carryShorts: 'Shorts stay hidden by default',
      carryEngine: 'Video needs mpv (up to 4K) or FFmpeg (up to 1440p)',
      handoffNote: 'Re-created with real app screenshots. Carry-over works when the native audio stream continues. Songs and video are AI-made.',
      tapeKeyLabel: 'Switch between music and video (V key)',
      tapeLabel: 'Where to press V',
      tapeValue: 'Video from {time}',
      soundTitle: 'Turn up the bass without clipping.',
      soundBody: 'Try the app\'s 10-band EQ right here. Press play, move a point up or down, and the sound of the demo film changes as you do it.',
      eqPlay: 'Play through the EQ',
      eqPause: 'Pause',
      eqOn: 'EQ on',
      eqGroupLabel: '10-band EQ',
      eqBand: '{hz} gain',
      eqPresetsLabel: 'Presets',
      eqFlat: 'Flat',
      eqBass: 'Bass Boost',
      eqVocal: 'Vocal',
      eqAcoustic: 'Acoustic',
      eqElectronic: 'Electronic',
      eqNight: 'Night Mode',
      eqNote: 'Preset values, filter math (RBJ peaking, Q 1.1) and the way the curve is drawn all match EQ Studio in the app.',
      gainBass: 'Deep bass, no clipping',
      gainBassText: 'A True-Peak limiter holds the output at -1 dBTP.',
      gainPhones: 'Easier on headphones',
      gainPhonesText: 'BS2B crossfeed blends left and right.',
      gainMixer: 'Past the system mixer',
      gainMixerText: 'Switch to WASAPI Exclusive in Settings (Windows).',
      techTitle: 'Audio engine and GPU rendering specs (48 kHz passthrough, True-Peak FIR, WASAPI Exclusive)',
      pathBody: 'Tracks at 48 kHz skip the resampler and go through bit-exact. The app shows you what your music is passing through at any moment.',
      route1: 'Decoded on the spot by symphonia and rusty-opus (SIMD)',
      route2: 'Resamples only when it has to. The EQ comes with a 5 Hz DC blocker',
      route3: 'Blends left and right for headphones, and meters loudness in LUFS',
      route4: 'A 48-tap True-Peak limiter watches at 4x and prevents clipping',
      route5: 'Optional exclusive output on Windows, with automatic Shared fallback',
      specSpeed: 'Speed',
      specSpeedVal: 'WSOLA, pitch stays put',
      specLoud: 'Loudness',
      specLoudVal: 'LUFS and True-Peak, metered live',
      specVideo: 'Video',
      specVideoVal: 'Up to 2160p in H.264 / VP9 / AV1. FFmpeg shows up to 1440p',
      specLyrics: 'Lyrics',
      specLyricsVal: 'LRCLIB and YouTube Music. Nudge by 0.1 s, or 0.5 s with Shift',
      specChords: 'Chords',
      specChordsVal: 'For songs without lyrics (optional engine that runs on your PC)',
      specSkip: 'Skipping',
      specSkipVal: 'SponsorBlock support. Shorts hidden by default',
      specDraw: 'Drawing',
      specDrawVal: 'Pure Rust, straight to the GPU on DirectX 11 / Metal / Vulkan',
      specStore: 'Storage',
      specStoreVal: 'SQLite WAL and an offline cache',
      specDesk: 'Desktop',
      specDeskVal: 'Media keys (SMTC), tray, mini player',
      specTheme: 'Looks',
      specThemeVal: '20 themes, wallpapers, muted official video beside the lyrics',
      gallerySectionTitle: 'The real screens',
      gallerySectionLead: 'Screens from the real desktop app, most of them in its Japanese UI. Songs and lyrics are fictional.',
      galleryTabsLabel: 'Choose a screen',
      galStageTab: 'Player and lyrics',
      galStageAlt: 'Album art on the left, the current lyric highlighted in the middle and the queue on the right',
      galStageDesc: 'Follow the highlighted line, nudge its timing or loop a passage. Search the queue and reorder it without leaving the song.',
      galEqTab: 'EQ Studio',
      galEqAlt: 'Ten-band gain curve with bass and treble raised, and the gain of every band under it',
      galEqDesc: 'Drag the points on the curve. Or pick Match this track, and the app measures the song that is playing and suggests an EQ.',
      galCopilotTab: 'AI Copilot',
      galCopilotAlt: 'AI Copilot showing on-device EQ, focus mix and replay actions above a prompt for AI',
      galCopilotDesc: 'A 25-minute focus mix, a replay of the last 10 seconds. Pick one and it runs. 44 of them work without any AI connection.',
      galHomeTab: 'Home',
      galHomeAlt: 'Home with the song that is playing, Quick Picks beside it and songs to hear again below',
      galHomeDesc: 'Resume where you stopped. Hover over a Quick Pick to play it next, add it to the queue or like it.',
      galFull: 'Open at full size (1536 × 864)',
      keysTitle: 'Handy keys',
      keyPlay: 'Play / pause',
      keyPalette: 'Search everything',
      keyLyrics: 'Lyrics screen',
      keyEq: 'EQ Studio',
      downloadSectionTitle: 'Download',
      releaseStatus: 'Released {date}',
      filesTitle: 'Portable, ready once unzipped',
      colPlatform: 'System',
      colFullArchive: 'Recommended download (Full: music + video)',
      otherBuilds: 'Music-Only edition & SHA-256 verification',
      musicOnlyTitle: 'Music-Only edition (no video features)',
      verifyTitle: 'Check the SHA-256',
      viewAllReleases: 'Earlier releases',
      openTitle: 'Opening it the first time',
      openText: 'Open it from the unzipped folder. It is unsigned, so your OS asks once.',
      openWin: 'On SmartScreen: More info, then Run anyway',
      openMac: 'Privacy & Security, then Open Anyway',
      openLinux: 'Make it executable, then open it',
      videoTitle: 'Optional video engine (V key)',
      videoText: 'Not needed for music, lyrics, or EQ. Restart the app after installing.',
      video1440: 'Max 1440p',
      video2160: 'Max 4K',
      videoWinNote: 'For 4K, put libmpv-2.dll next to the exe',
      privacyTitle: 'Verifiable build & privacy',
      buildText: 'MIT source, built by public GitHub Actions and shipped with SHA256SUMS.txt.',
      buildLink: 'See the build steps',
      adsTitle: 'Ads',
      adsText: 'No app ad slots (SponsorBlock supported)',
      cookieTitle: 'Cookies',
      cookieText: 'Your browser cookies stay untouched',
      signInTitle: 'Sign-in',
      signInText: 'Optional. Adds likes, playlists and history',
      quickInstallTitle: 'Install from the command line (PowerShell / curl / Cargo)',
      installTabsLabel: 'Install method',
      installMusicOnly: 'Music-Only edition',
      installNoStartup: 'Do not add autostart',
      installHintWin: 'Verifies SHA256SUMS.txt by itself. A Run registry entry for autostart is added only if you turn the switch off.',
      installHintUnix: 'Installs to ~/.local/bin and verifies SHA256SUMS.txt by itself. Autostart is added only if you turn the switch off. Linux needs glibc 2.35 or later.',
      installHintSource: 'Builds with stable Rust. Debian and Ubuntu need development packages for GTK3, WebKit2GTK 4.1, ALSA, Vulkan and more. The README lists them.',
      copy: 'Copy',
      copied: 'Copied',
      copyFailed: 'Copy failed',
      mcpSectionTitle: 'Drive it from your AI, or from a shell.',
      mcpSectionLead: 'Run playback, playlists and EQ from Claude, Cursor, VS Code or Codex CLI. UltraFastYT itself needs no AI provider key, and 44 built-in Copilot actions run on your device with no AI connection.',
      toolsTitle: 'All 21 tools and 4 resources',
      toolsPlay: 'Playback and queue',
      toolsFind: 'Search and discovery',
      toolsLists: 'Playlists',
      toolsSet: 'Settings',
      toolsUi: 'Screen and AI',
      toolsRes: 'Resources',
      noUiTools: 'Leave out the screen tools',
      snippetTabsLabel: 'Connection examples',
      snippetNoteClaude: 'The running app is found through instance.json.',
      snippetNoteVscode: 'On macOS and Linux, use "rytm" as the command.',
      snippetNoteCodex: 'The built-in AI Copilot works with Codex CLI, local Ollama, OpenRouter (OAuth) and an OpenAI API key (encrypted with DPAPI).',
      snippetNoteCli: 'UltraFastYT, rytm and ryt share the same commands and talk to the app that is already running.',
      readApiContract: 'API and MCP contract',
      alphaSectionTitle: 'State of the alpha',
      alphaSectionLead: 'Here is what works, and what does not yet.',
      alphaNowTitle: 'Works today',
      alphaNow1: 'Native playback, with similar songs to follow',
      alphaNow2: 'V for video, Shift+M back to the music',
      alphaNow3: 'Self-update that checks SHA-256 first',
      alphaWipTitle: 'Being fixed',
      alphaWip1: 'Small faults tied to one OS, DAC or output device',
      alphaWip2: 'Layout, shortcuts, wording in both languages',
      alphaCaveatTitle: 'Good to know first',
      alphaCaveat1: 'Settings, CLI flags and MCP tools may change',
      alphaCaveat2: 'Files are unsigned, so your OS asks on first run',
      feedbackTitle: 'Bugs and requests',
      feedbackDrawer: 'Send a bug or request without a GitHub account (posted to public Issues)',
      feedbackPrivacyNote: 'No GitHub account required. Submissions are posted publicly to GitHub Issues and read with AI assistance during fixes. Do not include names, emails or contact details.',
      feedbackKind: 'Type',
      feedbackBug: 'Bug',
      feedbackWish: 'Feature request',
      feedbackOther: 'Other',
      feedbackBody: 'Details (5 to 4000 characters)',
      feedbackSetupLabel: 'System details (optional)',
      feedbackSetupPlaceholder: 'e.g. v0.2.5, Windows 11, WASAPI Exclusive',
      feedbackBugPlaceholder: 'What did you do? What did you expect, and what happened instead?',
      feedbackWishPlaceholder: 'What would you like to do, and when would it help?',
      feedbackOtherPlaceholder: 'Share your experience or anything else you noticed.',
      feedbackSubmit: 'Post publicly',
      alphaReportIssueBtn: 'Write on GitHub Issues instead',
      feedbackSending: 'Posting your feedback.',
      feedbackSuccess: 'Posted to GitHub Issues.',
      feedbackSlow: 'Please wait a moment before trying again.',
      feedbackFull: 'The submission limit has been reached. Please try again later.',
      feedbackTooShort: 'Please enter at least 5 non-space characters.',
      feedbackError: 'We could not confirm your submission. Check GitHub Issues before trying again.',
      closingTitle: 'Your music, out of the browser.',
      closingBody: 'Unzip and open. No sign-in, no installer.',
      closingSource: 'MIT source and every release on GitHub',
      footerLabel: 'Footer links',
      footerDisclaimer: 'Unofficial desktop client. Not affiliated with YouTube, YouTube Music, or Google LLC.',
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
    headless: false,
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
  // This keeps a number with its unit, a Latin word with its particle or noun, and "10-band" whole,
  // and no line ends on the mark between two items or on the first word of an English sentence.
  function glue(text) {
    return text
      .replace(/(\d) (?=(?:[kM]?Hz|MB|dB|dBTP|s|秒|項目)(?![a-z]))/g, '$1\u00a0')
      .replace(/(DirectX|Windows|バンド|10-band) (?=\d|EQ)/g, '$1\u00a0')
      .replace(/([\w)]) (?=[ぁ-ん])/g, '$1\u00a0')
      .replace(/\b(\w{1,3}) (?=[ァ-ヶ一-龠])/g, '$1\u00a0')
      .replace(/（V）/g, '\u2060$&\u2060')
      .replace(/[・→]/g, '\u2060$&\u2060')
      .replace(/ \/ /g, '\u00a0/\u00a0')
      .replace(/ \+ /g, ' +\u00a0')
      .replace(/([.!?]) ([A-Z]\w*) (?=\w)/g, '$1 $2\u00a0')
      .replace(/（[^（）]{1,24}）/g, group => group.replace(/ /g, '\u00a0'))
      .replace(/(\d|\b(?:A|SHA|Music|True|sign))-(?=\w)/g, '$1-\u2060');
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
      const next = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[event.key];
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
    patch('snippetCodeBlock', { textContent: state.headless ? snippet.code.replace('["mcp"]', '["mcp", "--no-ui-tools"]') : snippet.code });
    patch('snippetFileLabel', { textContent: snippet.file });
    patch('snippetProtoLabel', { textContent: snippet.proto });
    patch('snippetNote', { textContent: t(snippet.note) });
  }

  function initTools() {
    const headless = byId('noUiTools');
    if (!headless) return;
    headless.addEventListener('change', () => {
      state.headless = headless.checked;
      byId('tools').dataset.headless = String(state.headless);
      renderSnippet();
    });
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

    for (const row of all('[data-dl-platform]')) {
      const { dlPlatform, dlEdition } = row.dataset;
      const { name, ext } = PLATFORMS[dlPlatform];
      const listed = resolveDownload(dlPlatform, dlEdition);
      const size = document.createElement('span');
      size.textContent = listed.size;
      row.href = listed.url;
      row.title = listed.name;
      row.textContent = `${name} (.${ext})`;
      row.append(' ', size);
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

  function initDownloads() {
    const pickInstaller = initTabs('installTabs', name => {
      state.installer = name;
      renderInstaller();
    });
    const platform = byId('platformSelect');
    platform?.addEventListener('change', () => {
      state.platform = platform.value;
      state.platformChosen = true;
      pickInstaller?.(PLATFORMS[state.platform].install);
      renderRelease();
    });
    for (const [id, option] of [['optMusicOnly', 'musicOnly'], ['optNoStartup', 'quiet']]) {
      const input = byId(id);
      input?.addEventListener('change', () => {
        state[option] = input.checked;
        renderInstaller();
      });
    }
    pickInstaller?.(PLATFORMS[state.platform].install);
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
      // Until someone drags, the video picture is the screenshot itself, at the time it was taken.
      if (box.dataset.live === undefined) range.value = TAPE.shown[state.lang];
      const second = Number(range.value);
      const frame = Math.floor(second / TAPE.frameEvery);
      box.style.setProperty('--at', second / TAPE.seconds);
      range.setAttribute('aria-valuetext', t('tapeValue', { time: clock(second) }));
      patch('tapeTime', { textContent: clock(second) });
      patch('tapeClock', { textContent: clock(second) });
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

  function initMeter() {
    const meter = byId('meter');
    if (!meter) return;
    const buttons = [...meter.querySelectorAll('[data-meter]')];
    for (const button of buttons) {
      button.addEventListener('click', () => {
        const used = IDLE_MB[button.dataset.meter];
        byId('meterIdle').style.setProperty('--mb', used);
        patch('meterIdleValue', { textContent: `${used.toFixed(1)} MB` });
        for (const other of buttons) other.setAttribute('aria-pressed', String(other === button));
      });
    }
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
  if (pickScreen && state.screen !== 'stage') pickScreen(state.screen);
  initEq();
  initMeter();
  initTools();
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
