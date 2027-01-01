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

  const STORAGE = Object.freeze({ lang: 'ultrafastyt_docs_lang', keys: 'ultrafastyt_docs_keys' });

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
    stage: { src: 'assets/screen-stage.png', alt: 'galStageAlt', text: 'galStageDesc' },
    eq: { src: 'assets/screen-eq.png', alt: 'galEqAlt', text: 'galEqDesc' },
    copilot: { src: 'assets/screen-copilot.png', alt: 'galCopilotAlt', text: 'galCopilotDesc' },
    home: { src: 'assets/screen-home.png', alt: 'galHomeAlt', text: 'galHomeDesc' },
  });

  const SNIPPETS = Object.freeze({
    claude: {
      file: 'claude_desktop_config.json / .cursor/mcp.json',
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

# Machine-readable status, and a playlist from a search
rytm --json status
rytm playlist create "Late Night Studio" --query "ambient dub techno"
rytm axis youtube`,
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

  const MEMORY = Object.freeze({ fresh: 51, library: 135, chrome: 325, scale: 400 });

  const TAPE = Object.freeze({
    seconds: 139,
    shown: { ja: 43, en: 62 },
    frameEvery: 2,
    columns: 10,
    rows: 7,
    levels: '08cieceilcbkffeikffmeegkledmbaakledkdhdrspmrghdmiljoqnklmmlqmlhrpkgb9ffqutrwtqswuusutsqwuvtuutrvturutswwwuswtttwtwqutsrvtuowrnmoruptvpnvtvrswtpuquqvvqmtmsnormmlgacd979dbbb89aelhjcokbeqjnhnc8775ffrvvrxxvsxuwvxwttxwxuuvutwvxswuuxwxysvwxuzwytwxxxxttqxwvuvnqgqqmmgbab977977432110000',
  });

  const I18N = Object.freeze({
    ja: {
      pageTitle: 'UltraFastYT · YouTube Music を、Chrome の半分以下のメモリで',
      skipToMain: 'メインコンテンツへスキップ',
      homeLabel: 'UltraFastYT ホーム',
      navLabel: 'ページ内の移動',
      langLabel: '言語を切り替える（日本語 / English）',
      navMemory: '軽さ',
      navSound: '音',
      navHandoff: '映像切替',
      navGallery: '画面',
      navDownload: 'ダウンロード',
      navMcpCli: 'MCP・CLI',
      navFeedback: '不具合・要望',
      heroPlatforms: 'Windows · macOS · Linux 対応ネイティブアプリ',
      heroTitle: 'YouTube Music を、Chrome の半分以下のメモリで。',
      leadMusic: '純 Rust と GPU 直接描画で軽快に動く高音質デスクトッププレイヤー。64-bit 10バンド EQ と WASAPI 排他出力を備え、V キーひとつで聴いていた続きから 4K 映像へ切り替わります。',
      leadCinema: '映像モードでは、最大 4K の MV や動画をネイティブ 48 kHz 音声と同期して再生。Shorts は既定で非表示になり、Shift+M でいつでも音楽画面へ戻れます。',
      copyPageUrl: 'PCで開く用にURLをコピー',
      downloadFor: '{os} 版をダウンロード',
      getFor: '{os} 版を入手',
      platformLabel: '対象の OS を選ぶ',
      dlMore: 'Music 専用版・他の OS・SHA-256',
      editionLabel: 'ビルドの種類',
      editionFull: 'Full（音楽と映像）',
      editionMusicOnly: 'Music 専用（映像なし）',
      editionNote: 'Music 専用版は、映像エンジンと動画の画面を省いた、音楽だけを聴く方向けの版です。',
      otherPlatforms: '全 OS のファイルと SHA-256 を見る',
      trustStart: 'Google ログイン不要ですぐ再生。解凍して動くポータブル版（ブラウザの Cookie には触れません）。',
      trustTerms: '無料 · MIT · 非公式クライアント · 未署名初期アルファ版（初回のみ SmartScreen / Gatekeeper 確認あり）',
      modeKeyLabel: '映像モード（V キー）',
      modeMusic: '音楽',
      modeCinema: '4K 映像',
      uiLangs: '日本語 / English UI 対応',
      coverLabel: '紹介動画を音つきで最初から再生',
      demoTitle: '67秒で見る UltraFastYT',
      promoSoundBtn: '音を出して最初から再生',
      promoDisclosure: 'v0.2.4 の実機画面を収録（待ち時間や速度は一部編集）。デモ曲・ジャケット・MVはAI制作、再生数等は架空です。',
      proofLabel: '実測値と音の仕様',
      proofMemory: '停止時メモリ（同じ PC の Chrome は 325 MB）',
      startTime: '0.60 秒',
      proofStart: '起動時間の中央値（7950X3D・v0.2.0 実測）',
      proofSound: 'True-Peak 防歪・WASAPI 排他出力',
      memoryTitle: '曲が多くても、Chrome の半分以下。',
      memoryBody: '画面は Web ページではありません。DirectX 11、Metal、Vulkan で GPU に直接描くネイティブアプリです。ライブラリとキャッシュは SQLite（WAL）に保存します。',
      meterTitle: '停止時のメモリ',
      meterPickLabel: 'ライブラリの大きさ',
      meterFresh: '入れたばかり',
      meterLibrary: '曲の多いライブラリ',
      meterAlt: 'メモリの比較。UltraFastYT は 51 から 135 MB、Chrome の YouTube Music は 325 から 352 MB',
      meterHalf: 'Chrome の半分',
      meterChrome: 'Chrome の YouTube Music',
      meterShare: 'Chrome の約 {share}%',
      meterShareNote: '325 MB と比べた割合',
      meterStart: '起動 0.60 秒',
      meterStartNote: '中央値',
      methodMemory: 'メモリの条件',
      methodMemoryText: 'ホーム画面を開き、再生を止めた状態。Chrome は1タブ・拡張機能なし、全プロセスの合計。同じ Windows PC で 2026年12月に測定。',
      methodStart: '起動の条件',
      methodStartText: 'v0.2.0 を 10 回起動した中央値。Ryzen 9 7950X3D で測定。',
      soundTitle: '低音を上げても、音が割れない。',
      soundBody: 'アプリの 10バンド EQ を、ここで試せます。再生して点を上下に動かすと、紹介動画の音声がその場で変わります。',
      eqPlay: 'EQ を通して再生',
      eqPause: '一時停止',
      eqOn: 'EQ を効かせる',
      gainBass: '音割れしない重低音',
      gainBassText: 'True-Peak リミッターが -1 dBTP で抑えます。',
      gainPhones: 'ヘッドホンで聴き疲れしにくい',
      gainPhonesText: 'BS2B クロスフィードが左右の音をなじませます。',
      gainMixer: 'OS のミキサーを回避',
      gainMixerText: '設定で WASAPI 排他出力に切り替えられます（Windows）。',
      eqGroupLabel: '10バンド EQ',
      eqBand: '{hz} のゲイン',
      eqPresetsLabel: 'プリセット',
      eqFlat: 'フラット',
      eqBass: 'ベースブースト',
      eqVocal: 'ボーカル',
      eqAcoustic: 'アコースティック',
      eqElectronic: 'エレクトロニック',
      eqNight: 'ナイトモード',
      eqNote: '線は実際の周波数特性です。プリセットの値も計算式（RBJ ピーキング、Q 1.1）もアプリと同じです。',
      pathTitle: '音の通り道',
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
      specVideoVal: '最大 2160p、H.264 / VP9 / AV1。音声と同期（SyncedNative）',
      specLyrics: '歌詞',
      specLyricsVal: 'LRCLIB と YouTube Music。0.1 秒ずつ調整、Shift で 0.5 秒',
      specChords: 'コード譜',
      specChordsVal: '歌詞のない曲に表示（PC 内で動く解析エンジンを別途導入）',
      specSkip: 'スキップ',
      specSkipVal: 'SponsorBlock 対応。Shorts は既定で非表示',
      specDraw: '描画',
      specDrawVal: 'DirectX 11 / Metal / Vulkan で GPU に直接',
      specStore: '保存',
      specStoreVal: 'SQLite WAL とオフラインキャッシュ',
      specDesk: 'OS 連携',
      specDeskVal: 'メディアキー（SMTC）、トレイ、ミニプレイヤー',
      specTheme: '見た目',
      specThemeVal: '20 テーマ、壁紙、公式 MV のミュート再生',
      handoffTitle: 'どこで押しても、そこから映像。',
      handoffBody: 'V を曲の好きなところへ動かしてみてください。線の左が音楽の画面、右が同じ曲の映像の画面です。',
      carryState: '再生位置、キュー、A-B リピートをそのまま引き継ぎ',
      carryShorts: 'Shorts は既定で非表示。設定でいつでも戻せます',
      carrySponsor: 'SponsorBlock の区間は自動でスキップ',
      carryEngine: '映像の再生には libmpv か FFmpeg が別途必要です',
      tapeFrom: 'から映像',
      tapeLabel: 'V を押す位置',
      tapeValue: '{time} から映像',
      handoffNote: 'アプリの画面写真を使った再現です。位置などを引き継ぐのは、ネイティブ音声のまま映像へ切り替わったときです。曲と MV は AI 制作のデモ素材です。',
      gallerySectionTitle: '実際の画面',
      gallerySectionLead: 'デスクトップ版をそのまま撮影しました。曲と歌詞は架空です。',
      galleryTabsLabel: '画面を選ぶ',
      galStageTab: 'プレイヤーと同期歌詞',
      galStageAlt: '左にジャケット、中央に今の行を強調した歌詞、右に再生キュー',
      galStageDesc: '歌詞を追いながら、タイミングを調整したり好きな区間を繰り返したりできます。右のキューでは曲の検索や並べ替えができます。',
      galEqTab: '10バンド EQ',
      galEqAlt: '低音と高音を持ち上げたEQのゲインカーブと、その下に並ぶ10個の帯域別コントロール',
      galEqDesc: 'カーブ上の点をドラッグして調整します。「この曲に合わせる」を選ぶと、再生中の曲を測って EQ を提案します。',
      galCopilotTab: 'AI Copilot',
      galCopilotAlt: '曲別EQや集中ミックスなど端末内で使える操作と、AIに送る質問を分けて表示したCopilot',
      galCopilotDesc: '68 個のサンプルから選ぶだけ。25 分の集中ミックスや直前 10 秒のリピートなど、44 項目は AI につながなくても使えます。',
      galHomeTab: 'ホーム',
      galHomeAlt: 'ホームに、再生中の曲とクイックピック、下にもう一度聴きたい曲を表示',
      galHomeDesc: '前回の続きから再開できます。クイックピックの行にカーソルを合わせると、次に再生、キューへの追加、高評価を選べます。',
      keysSwitch: 'このページでも V・L・E キーを使う',
      galFull: '原寸で見る（1536 × 864）',
      keysTitle: 'ほかのショートカット',
      keyPlay: '再生 / 一時停止',
      keyPalette: '曲や操作を検索',
      keyFind: 'キューの中を検索',
      keyQueue: '再生キューを開閉',
      keyFull: '全画面',
      keyGlobal: 'どの画面でも再生 / 停止',
      keyMini: 'ミニプレイヤー',
      keyHelp: 'キーの一覧',
      downloadSectionTitle: 'ダウンロード',
      releaseStatus: '{date} 公開 · 初期アルファ版',
      quickInstallTitle: '1行で入れる',
      installTabsLabel: 'インストール方法',
      installMusicOnly: 'Music 専用版にする',
      installNoStartup: '自動で起動しない',
      installHintWin: 'SHA256SUMS.txt を自動で検証します。何も選ばないと、サインイン時に自動で起動するよう Run レジストリに登録します。',
      installHintUnix: '~/.local/bin に入れ、SHA256SUMS.txt を自動で検証します。Linux は glibc 2.35 以降が必要です。',
      installHintSource: '安定版の Rust でビルドします。Debian / Ubuntu では GTK3、WebKit2GTK 4.1、ALSA、Vulkan などの開発パッケージが必要です。一覧は README にあります。',
      filesTitle: 'ファイルで入れる',
      colPlatform: 'OS',
      colFullArchive: 'Full（音楽 + 4K 映像）',
      colMusicOnly: 'Music 専用',
      fileFull: '{name} (.{ext})',
      fileMusicOnly: '{name} Music 専用 (.{ext})',
      openTitle: '開き方',
      openText: '解凍して、Windows は bin フォルダーの UltraFastYT.exe、macOS は UltraFastYT.app、Linux は bin/UltraFastYT を開きます。',
      videoTitle: '映像',
      videoText: 'Full 版の映像には libmpv か FFmpeg が必要です。なくても音楽は聴けます。',
      signInTitle: 'ログイン',
      signInText: '任意です。Google にログインすると、高評価・プレイリスト・履歴も使えます。',
      viewAllReleases: '過去のリリース',
      verifyTitle: 'SHA-256 で確かめる',
      copy: 'コピー',
      copied: 'コピーしました',
      copyFailed: 'コピーできませんでした',
      mcpSectionTitle: 'AI とコマンドで操作する。',
      mcpSectionLead: 'Claude Desktop、Cursor、VS Code、Codex CLI から、再生も選曲も EQ も操作できます。UltraFastYT 側に AI の API キーは要りません。内蔵 Copilot の 44 項目は、AI につながなくても動きます。',
      toolsUnit: 'ツール',
      resourcesUnit: 'リソース',
      noUiTools: '画面を触る操作を外す',
      toolsPlay: '再生とキュー',
      toolsFind: '検索と発見',
      toolsLists: 'プレイリスト',
      toolsSet: '設定',
      toolsUi: '画面と AI',
      toolsRes: 'リソース',
      snippetTabsLabel: 'つなぎ方の例',
      snippetNoteClaude: '起動中のアプリは instance.json から自動で見つかります。"--no-ui-tools" を足すと、再生とライブラリの操作だけに絞れます。',
      snippetNoteVscode: 'macOS と Linux では、command を "rytm" に置き換えてください。',
      snippetNoteCodex: '内蔵の AI Copilot は Codex CLI、ローカルの Ollama、OpenRouter（OAuth）、OpenAI API キー（DPAPI で暗号化）に対応します。',
      snippetNoteCli: 'UltraFastYT、rytm、ryt は同じコマンドを持ち、起動中のアプリにそのまま届きます。',
      readApiContract: 'API と MCP の仕様書',
      alphaSectionTitle: 'アルファ版の状態',
      alphaSectionLead: '動くところと、まだのところを、そのまま書いておきます。',
      alphaNowTitle: 'いま使える',
      alphaNow1: 'YouTube Music のネイティブ再生。聴き終えると似た曲が続き、アーティストやアルバムのページも開けます',
      alphaNow2: '4K 同期の YouTube Cinema。V で映像、Shift+M で音楽、M でミュート',
      alphaNow3: 'AI Copilot と、21 ツールの MCP サーバー',
      alphaNow4: 'SHA-256 を確かめてからの自己更新（設定の「アップデート確認」か rytm update）',
      alphaWipTitle: '直している途中',
      alphaWip1: 'OS、DAC、出力デバイスごとの細かな不具合',
      alphaWip2: '画面の配置、ショートカット、日本語と英語の表現',
      alphaWip3: 'インストーラーと、古い設定の引き継ぎ',
      alphaCaveatTitle: '先に知っておいてほしいこと',
      alphaCaveat1: '更新で、設定や CLI、MCP の仕様が変わることがあります',
      alphaCaveat2: '配布ファイルは未署名です。SmartScreen や Gatekeeper の確認が出ます',
      feedbackTitle: '不具合の報告と要望',
      feedbackPrivacyNote: 'GitHubアカウントなしで送れます。送信内容は公開の GitHub Issues に登録され、修正時にAIも参照します。本名・メールアドレス・連絡先などの個人情報は書かないでください。',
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
      closingTitle: '今すぐ試す',
      closingBody: '無料で、ログインもいりません。解凍して開けば、そのまま聴けます。',
      closingSource: 'GitHub でソースを見る',
      footerLabel: 'フッターのリンク',
      footerDisclaimer: '本プロジェクトは非公式クライアントです。YouTube、YouTube Music および Google LLC とは一切関係ありません。',
      footerContributors: 'レビューと不具合の報告',
    },
    en: {
      pageTitle: 'UltraFastYT · YouTube Music in under half of Chrome\'s memory',
      skipToMain: 'Skip to main content',
      homeLabel: 'UltraFastYT home',
      navLabel: 'On this page',
      langLabel: 'Switch language (日本語 / English)',
      navMemory: 'Memory',
      navSound: 'Sound',
      navHandoff: 'Video switch',
      navGallery: 'Screens',
      navDownload: 'Download',
      navMcpCli: 'MCP & CLI',
      navFeedback: 'Feedback',
      heroPlatforms: 'Native desktop app · Windows · macOS · Linux',
      heroTitle: 'YouTube Music, in under half of Chrome\'s memory.',
      leadMusic: 'A pure-Rust, direct-GPU desktop player built for light, hi-fi listening. Shape sound with a 64-bit 10-band EQ and WASAPI Exclusive output, then press V to carry the same song straight into 4K video.',
      leadCinema: 'Cinema mode plays up to 4K video synced to native 48 kHz audio, hides Shorts by default, and returns to music anytime with Shift+M.',
      copyPageUrl: 'Copy link for your PC',
      downloadFor: 'Download for {os}',
      getFor: 'Get for {os}',
      platformLabel: 'Choose an operating system',
      dlMore: 'Music-Only edition, other OS, SHA-256',
      editionLabel: 'Edition',
      editionFull: 'Full (music and video)',
      editionMusicOnly: 'Music-Only (no video)',
      editionNote: 'Music-Only leaves out the video engine and the video pages, for people who only listen.',
      otherPlatforms: 'See every file and its SHA-256',
      trustStart: 'No Google sign-in needed to start. Portable archive: unzip and run, never touches browser cookies.',
      trustTerms: 'Free · MIT · Unofficial client · Unsigned early alpha (SmartScreen / Gatekeeper prompt on first run)',
      modeKeyLabel: 'Cinema mode (V key)',
      modeMusic: 'Music',
      modeCinema: '4K video',
      uiLangs: 'English & Japanese UI built in',
      coverLabel: 'Play the film from the start with sound',
      demoTitle: 'UltraFastYT in 67 seconds',
      promoSoundBtn: 'Play from start with sound',
      promoDisclosure: 'Recorded on the v0.2.4 desktop app with edited waits and speeds. Demo song, cover art, and MV are AI-made, and play counts are fictional.',
      proofLabel: 'Measured figures and audio specs',
      proofMemory: 'Idle memory (Chrome on the same PC: 325 MB)',
      startTime: '0.60 s',
      proofStart: 'Median startup (7950X3D, v0.2.0)',
      proofSound: 'True-Peak limiter & WASAPI Exclusive',
      memoryTitle: 'Under half of Chrome, even with a big library.',
      memoryBody: 'The window is not a web page. It is a native app that draws straight to the GPU through DirectX 11, Metal or Vulkan. Library and cache live in SQLite (WAL).',
      meterTitle: 'Idle memory',
      meterPickLabel: 'Library size',
      meterFresh: 'Fresh install',
      meterLibrary: 'Large library',
      meterAlt: 'Memory compared. UltraFastYT uses 51 to 135 MB, YouTube Music in Chrome 325 to 352 MB',
      meterHalf: 'Half of Chrome',
      meterChrome: 'YouTube Music in Chrome',
      meterShare: 'About {share}% of Chrome',
      meterShareNote: 'measured against its 325 MB',
      meterStart: '0.60 s to start',
      meterStartNote: 'median',
      methodMemory: 'Memory test',
      methodMemoryText: 'Home screen open, nothing playing. Chrome with one tab and no extensions, all processes added up. Same Windows PC, December 2026.',
      methodStart: 'Startup test',
      methodStartText: 'Median of 10 starts of v0.2.0 on a Ryzen 9 7950X3D.',
      soundTitle: 'Turn up the bass without clipping.',
      soundBody: 'Try the app\'s 10-band EQ right here. Press play, move a point up or down, and the sound of the demo video changes as you do it.',
      eqPlay: 'Play through the EQ',
      eqPause: 'Pause',
      eqOn: 'EQ on',
      gainBass: 'Deep bass, no clipping',
      gainBassText: 'A True-Peak limiter holds the output at -1 dBTP.',
      gainPhones: 'Easier on headphones',
      gainPhonesText: 'BS2B crossfeed blends left and right.',
      gainMixer: 'Past the system mixer',
      gainMixerText: 'Switch to WASAPI Exclusive in Settings (Windows).',
      eqGroupLabel: '10-band EQ',
      eqBand: '{hz} gain',
      eqPresetsLabel: 'Presets',
      eqFlat: 'Flat',
      eqBass: 'Bass Boost',
      eqVocal: 'Vocal',
      eqAcoustic: 'Acoustic',
      eqElectronic: 'Electronic',
      eqNight: 'Night Mode',
      eqNote: 'The line is the true frequency response. Preset values and filter math (RBJ peaking, Q 1.1) are the same as in the app.',
      pathTitle: 'The signal path',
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
      specVideoVal: 'Up to 2160p in H.264 / VP9 / AV1, synced to native audio (SyncedNative)',
      specLyrics: 'Lyrics',
      specLyricsVal: 'LRCLIB and YouTube Music. Nudge by 0.1 s, or 0.5 s with Shift',
      specChords: 'Chords',
      specChordsVal: 'For songs without lyrics (optional engine that runs on your PC)',
      specSkip: 'Skipping',
      specSkipVal: 'SponsorBlock support. Shorts hidden by default',
      specDraw: 'Drawing',
      specDrawVal: 'Straight to the GPU on DirectX 11 / Metal / Vulkan',
      specStore: 'Storage',
      specStoreVal: 'SQLite WAL and an offline cache',
      specDesk: 'Desktop',
      specDeskVal: 'Media keys (SMTC), tray, mini player',
      specTheme: 'Looks',
      specThemeVal: '20 themes, wallpapers, muted official video beside the lyrics',
      handoffTitle: 'Press V anywhere. Video starts there.',
      handoffBody: 'Slide V along the song. Left of the line is the music screen, right of it the same song as a video.',
      carryState: 'Position, queue and A-B repeat carry over',
      carryShorts: 'Shorts are hidden by default, one setting brings them back',
      carrySponsor: 'SponsorBlock segments are skipped for you',
      carryEngine: 'Video playback needs libmpv or FFmpeg, installed separately',
      tapeFrom: 'onward in video',
      tapeLabel: 'Where to press V',
      tapeValue: 'Video from {time}',
      handoffNote: 'Re-created with real app screenshots. Position and queue carry over when the native audio stream continues. Song and video are AI-made demo media.',
      gallerySectionTitle: 'The real screens',
      gallerySectionLead: 'Captured straight from the desktop app, here in its Japanese UI. Songs and lyrics are fictional.',
      galleryTabsLabel: 'Choose a screen',
      galStageTab: 'Player and synced lyrics',
      galStageAlt: 'Album art on the left, the current lyric highlighted in the middle and the queue on the right',
      galStageDesc: 'Follow the highlighted line, nudge its timing or loop a passage. Search the queue and reorder it without leaving the song.',
      galEqTab: '10-band EQ',
      galEqAlt: 'Ten-band gain curve with bass and treble raised, and the gain of every band under it',
      galEqDesc: 'Drag the points on the curve. Or pick Match this track, and the app measures the song that is playing and suggests an EQ.',
      galCopilotTab: 'AI Copilot',
      galCopilotAlt: 'AI Copilot showing on-device EQ, focus mix and replay actions above a prompt for AI',
      galCopilotDesc: 'Pick from 68 samples. A 25-minute focus mix, a replay of the last 10 seconds: 44 of them work without any AI connection.',
      galHomeTab: 'Home',
      galHomeAlt: 'Home with the song that is playing, Quick Picks beside it and songs to hear again below',
      galHomeDesc: 'Resume where you stopped. Hover over a Quick Pick to play it next, add it to the queue or like it.',
      keysSwitch: 'Use the V, L and E keys on this page too',
      galFull: 'Open at full size (1536 × 864)',
      keysTitle: 'More shortcuts',
      keyPlay: 'Play / pause',
      keyPalette: 'Command palette',
      keyFind: 'Search the queue',
      keyQueue: 'Show or hide the queue',
      keyFull: 'Full screen',
      keyGlobal: 'Play / pause from any app',
      keyMini: 'Mini player',
      keyHelp: 'All shortcuts',
      downloadSectionTitle: 'Download',
      releaseStatus: 'released {date} · early alpha',
      quickInstallTitle: 'Install in one line',
      installTabsLabel: 'Install method',
      installMusicOnly: 'Music-Only edition',
      installNoStartup: 'Do not start with the computer',
      installHintWin: 'Verifies SHA256SUMS.txt by itself. Unless you opt out, it adds a Run registry entry that starts the app when you sign in.',
      installHintUnix: 'Installs to ~/.local/bin and verifies SHA256SUMS.txt by itself. Linux needs glibc 2.35 or later.',
      installHintSource: 'Builds with stable Rust. Debian and Ubuntu need development packages for GTK3, WebKit2GTK 4.1, ALSA, Vulkan and more. The README lists them.',
      filesTitle: 'Or download the file',
      colPlatform: 'System',
      colFullArchive: 'Full (music + 4K video)',
      colMusicOnly: 'Music-Only',
      fileFull: '{name} (.{ext})',
      fileMusicOnly: '{name} Music-Only (.{ext})',
      openTitle: 'Opening it',
      openText: 'Unpack it, then open UltraFastYT.exe in the bin folder (Windows), UltraFastYT.app (macOS) or bin/UltraFastYT (Linux).',
      videoTitle: 'Video',
      videoText: 'Video in the Full edition needs libmpv or FFmpeg. Music plays without them.',
      signInTitle: 'Signing in',
      signInText: 'Optional. Sign in with Google, and your likes, playlists and history are there too.',
      viewAllReleases: 'Earlier releases',
      verifyTitle: 'Check the SHA-256',
      copy: 'Copy',
      copied: 'Copied',
      copyFailed: 'Copy failed',
      mcpSectionTitle: 'Drive it from your AI, or from a shell.',
      mcpSectionLead: 'Run playback, playlists and EQ from Claude Desktop, Cursor, VS Code or Codex CLI. UltraFastYT itself needs no AI provider key for that, and 44 built-in Copilot actions work with no AI at all.',
      toolsUnit: 'tools',
      resourcesUnit: 'resources',
      noUiTools: 'leave the screen alone',
      toolsPlay: 'Playback and queue',
      toolsFind: 'Search and discovery',
      toolsLists: 'Playlists',
      toolsSet: 'Settings',
      toolsUi: 'Screen and AI',
      toolsRes: 'Resources',
      snippetTabsLabel: 'Connection examples',
      snippetNoteClaude: 'The running app is found through instance.json. Add "--no-ui-tools" to keep an agent to playback and library control.',
      snippetNoteVscode: 'On macOS and Linux, use "rytm" as the command.',
      snippetNoteCodex: 'The built-in AI Copilot works with Codex CLI, local Ollama, OpenRouter (OAuth) and an OpenAI API key (encrypted with DPAPI).',
      snippetNoteCli: 'UltraFastYT, rytm and ryt share the same commands and talk to the app that is already running.',
      readApiContract: 'API and MCP contract',
      alphaSectionTitle: 'State of the alpha',
      alphaSectionLead: 'Here is what works, and what does not yet.',
      alphaNowTitle: 'Works today',
      alphaNow1: 'Native YouTube Music playback. Similar songs follow your picks, and artists and albums have their own pages',
      alphaNow2: '4K synced YouTube Cinema. V for video, Shift+M for music, M to mute',
      alphaNow3: 'AI Copilot and an MCP server with 21 tools',
      alphaNow4: 'Self-update that checks SHA-256 first (Settings > Check for Updates, or rytm update)',
      alphaWipTitle: 'Being fixed',
      alphaWip1: 'Small faults tied to one OS, DAC or output device',
      alphaWip2: 'Page layout, shortcuts, and wording in both languages',
      alphaWip3: 'Installers, and carrying old settings forward',
      alphaCaveatTitle: 'Good to know first',
      alphaCaveat1: 'Settings, CLI flags and MCP tools may change between builds',
      alphaCaveat2: 'Files are unsigned, so SmartScreen and Gatekeeper will ask',
      feedbackTitle: 'Bugs and requests',
      feedbackPrivacyNote: 'No GitHub account required. Submissions are posted publicly to GitHub Issues and read with AI assistance during fixes. Do not include personal names, emails, or contact details.',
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
      closingTitle: 'Try UltraFastYT free',
      closingBody: 'No sign-in needed. Unzip it, open it and listen.',
      closingSource: 'View the source on GitHub',
      footerLabel: 'Footer links',
      footerDisclaimer: 'Unofficial desktop client. Not affiliated with YouTube, YouTube Music, or Google LLC.',
      footerContributors: 'Review and bug reports',
    },
  });

  const root = document.documentElement;
  const byId = id => document.getElementById(id);
  const all = selector => document.querySelectorAll(selector);
  const patch = (id, props) => Object.assign(byId(id) ?? {}, props);
  const clamp = (value, low, high) => Math.min(high, Math.max(low, value));

  const agent = `${navigator.userAgentData?.platform || navigator.platform || ''} ${navigator.userAgent || ''}`.toLowerCase();
  const handheld = /android|iphone|ipad|mobile/.test(agent);

  const state = {
    lang: initialLang(),
    mode: initialMode(),
    platform: detectPlatform(),
    platformChosen: false,
    edition: 'full',
    installer: null,
    quiet: false,
    screen: initialScreen(),
    snippet: 'claude',
    headless: false,
    keys: recall(STORAGE.keys) !== 'off',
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
    const asked = [new URLSearchParams(window.location.search).get('lang'), recall(STORAGE.lang)];
    return asked.find(lang => lang === 'ja' || lang === 'en') || 'ja';
  }

  function initialMode() {
    return new URLSearchParams(window.location.search).get('axis') === 'cinema' ? 'cinema' : 'music';
  }

  function initialScreen() {
    const shot = new URLSearchParams(window.location.search).get('shot');
    return shot && Object.hasOwn(SCREENS, shot) ? shot : 'stage';
  }

  function syncUrl() {
    if (!window.history?.replaceState) return;
    const query = new URLSearchParams(window.location.search);
    if (query.has('lang')) query.set('lang', state.lang);
    if (state.mode === 'cinema') query.set('axis', 'cinema');
    else query.delete('axis');
    if (state.screen !== 'stage') query.set('shot', state.screen);
    else query.delete('shot');
    const search = query.toString();
    const target = `${search ? '?' + search : (window.location.pathname || './')}${window.location.hash || ''}`;
    window.history.replaceState(null, '', target);
  }

  function t(key, values = {}) {
    return I18N[state.lang][key].replace(/\{(\w+)\}/g, (_, name) => values[name]);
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
    remember(STORAGE.lang, state.lang);
    syncUrl();
    renderLocale();
  }

  function setMode(mode, updateUrl = true) {
    state.mode = mode;
    root.dataset.mode = mode;
    byId('modeKey')?.setAttribute('aria-pressed', String(mode === 'cinema'));
    for (const part of all('[data-side]')) part.hidden = part.dataset.side !== mode;
    if (byId('promoVideo').paused) showFilm(false);
    if (updateUrl) syncUrl();
  }

  function initMode() {
    const key = byId('modeKey');
    if (!key) return;
    const flip = () => setMode(state.mode === 'music' ? 'cinema' : 'music');
    key.addEventListener('click', flip);

    const shortcuts = {
      v: flip,
      M: () => setMode('music'),
      l: () => pickScreen?.('stage'),
      e: () => pickScreen?.('eq'),
    };
    const typing = target => target.closest?.('textarea, select, video, [contenteditable], input:not([type="range"], [type="checkbox"], [type="radio"])');
    document.addEventListener('keydown', event => {
      if (!state.keys || event.repeat || event.ctrlKey || event.metaKey || event.altKey || typing(event.target)) return;
      if (event.key === 'v') key.dataset.down = '';
      if (Object.hasOwn(shortcuts, event.key)) shortcuts[event.key]();
    });
    document.addEventListener('keyup', () => delete key.dataset.down);
    window.addEventListener('blur', () => delete key.dataset.down);

    const keys = byId('keysSwitch');
    if (!keys) return;
    keys.checked = state.keys;
    keys.addEventListener('change', () => {
      state.keys = keys.checked;
      remember(STORAGE.keys, state.keys ? 'on' : 'off');
    });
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

  let pickScreen = null;

  function renderScreen() {
    const image = byId('galleryImage');
    if (!image) return;
    const screen = SCREENS[state.screen];
    if (image.getAttribute('src') !== screen.src) image.src = screen.src;
    image.alt = t(screen.alt);
    patch('galleryFull', { href: screen.src });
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
      patch('toolsCount', { textContent: state.headless ? '19' : '21' });
      patch('resourcesCount', { textContent: state.headless ? '3' : '4' });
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
    const { os, chip, ext, name } = PLATFORMS[state.platform];
    const file = resolveDownload(state.platform, state.edition);
    const link = { href: file.url, title: file.name };
    const label = t('downloadFor', { os });
    const meta = [version, chip, state.edition === 'musiconly' && t('colMusicOnly'), ext, file.size].filter(Boolean).join(' · ');

    patch('primaryDownloadBtn', link);
    patch('primaryDownloadLabel', { textContent: label });
    patch('primaryDownloadMeta', { textContent: meta });
    patch('footerDownloadBtn', link);
    patch('footerDownloadLabel', { textContent: label });
    patch('footerDownloadMeta', { textContent: meta });
    patch('headerDownloadBtn', handheld ? { href: '#download' } : link);
    patch('headerDownloadLabel', { textContent: t('getFor', { os }) });
    patch('platformName', { textContent: name });
    patch('platformSelect', { value: state.platform });
    for (const radio of all('input[name="edition"]')) radio.checked = radio.value === state.edition;

    patch('matrixVersionTag', { textContent: version });
    patch('matrixReleaseStatus', { textContent: t('releaseStatus', { date: formatDate(publishedAt) }) });
    patch('sha256Link', { href: assets.get('SHA256SUMS.txt')?.browser_download_url ?? url });
    patch('verifyWinCode', { textContent: `Get-FileHash .\\${resolveDownload('win-x64', 'full').name} -Algorithm SHA256` });

    for (const row of all('[data-dl-platform]')) {
      const { dlPlatform, dlEdition } = row.dataset;
      const listed = resolveDownload(dlPlatform, dlEdition);
      const size = document.createElement('span');
      size.textContent = listed.size;
      row.href = listed.url;
      row.title = listed.name;
      row.textContent = t(dlEdition === 'musiconly' ? 'fileMusicOnly' : 'fileFull', PLATFORMS[dlPlatform]);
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
    const music = state.edition === 'musiconly';
    const flags = [music && installer.musicFlag, state.quiet && installer.quietFlag].filter(Boolean);
    patch('installCommandCode', { textContent: installer.command(flags) });
    patch('installHint', { textContent: t(installer.hint) });
    patch('optMusicOnly', { checked: music });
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
    const setEdition = edition => {
      state.edition = edition;
      renderRelease();
      renderInstaller();
    };
    const platform = byId('platformSelect');
    platform?.addEventListener('change', () => {
      state.platform = platform.value;
      state.platformChosen = true;
      pickInstaller?.(PLATFORMS[state.platform].install);
      renderRelease();
    });
    for (const radio of all('input[name="edition"]')) radio.addEventListener('change', () => setEdition(radio.value));
    byId('optMusicOnly')?.addEventListener('change', event => setEdition(event.target.checked ? 'musiconly' : 'full'));
    byId('optNoStartup')?.addEventListener('change', event => {
      state.quiet = event.target.checked;
      renderInstaller();
    });
    pickInstaller?.(PLATFORMS[state.platform].install);

    const menu = byId('dlMore');
    if (!menu) return;
    document.addEventListener('click', event => {
      if (!menu.contains(event.target) || event.target.closest('a')) menu.open = false;
    });
    menu.addEventListener('keydown', event => {
      if (event.key !== 'Escape') return;
      menu.open = false;
      menu.querySelector('summary').focus();
    });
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
    const tape = byId('tape');
    if (!tape) return;
    const range = byId('tapeRange');
    byId('tapeWave').setAttribute('d', [...TAPE.levels].map((level, index) => {
      const half = 1 + parseInt(level, 36) / 35 * 47;
      return `M${index + 0.2} ${(50 - half).toFixed(1)}h.6v${(half * 2).toFixed(1)}h-.6z`;
    }).join(''));
    const render = () => {
      if (tape.dataset.live === undefined) range.value = TAPE.shown[state.lang];
      const second = Number(range.value);
      const frame = Math.floor(second / TAPE.frameEvery);
      tape.style.setProperty('--at', second / TAPE.seconds);
      range.setAttribute('aria-valuetext', t('tapeValue', { time: clock(second) }));
      patch('tapeTime', { textContent: clock(second) });
      patch('tapeClock', { textContent: clock(second) });
      byId('tapeFrame').style.backgroundPosition = `${frame % TAPE.columns / (TAPE.columns - 1) * 100}% ${Math.floor(frame / TAPE.columns) / (TAPE.rows - 1) * 100}%`;
    };
    range.addEventListener('input', () => {
      tape.dataset.live = '';
      render();
    });
    localeListeners.push(render);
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

  function responseDb(hz, gains) {
    return gains.reduce((sum, gain, index) => sum + peakingDb(hz, EQ.hz[index], gain), 0);
  }

  function initEq() {
    const bands = byId('eqBands');
    if (!bands) return;
    const video = byId('promoVideo');
    const play = byId('eqPlay');
    const on = byId('eqOn');
    const canvas = byId('eqSpectrum');
    const octaves = Math.log2(EQ.hz.at(-1) / EQ.hz[0]);
    const points = Array.from({ length: 181 }, (_, index) => {
      const x = index / 180;
      return { x, hz: EQ.hz[0] * 2 ** ((x - 0.05) / 0.9 * octaves) };
    });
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
      const curve = points.map(({ x, hz }) => ({ x: x * 1000, db: responseDb(hz, gains) }));
      const line = curve.map(({ x, db }, index) => `${index ? 'L' : 'M'}${x.toFixed(1)} ${(200 - clamp(db, -EQ.view, EQ.view) / EQ.view * 200).toFixed(1)}`).join('');
      byId('eqLine').setAttribute('d', line);
      byId('eqFill').setAttribute('d', `${line}L1000 200L0 200Z`);
      byId('eqGraph').dataset.on = String(on.checked);
      inputs.forEach(({ input, value, hz }, index) => {
        const text = `${gains[index] < 0 ? '' : '+'}${gains[index].toFixed(1)}`;
        input.value = gains[index];
        input.setAttribute('aria-label', t('eqBand', { hz: label(hz) }));
        input.setAttribute('aria-valuetext', `${text} dB`);
        value.textContent = text;
        input.parentElement.style.setProperty('--gain', gains[index] / EQ.view);
      });
      for (const button of all('[data-preset]')) {
        button.setAttribute('aria-pressed', String(EQ.presets[button.dataset.preset].every((gain, index) => gain === gains[index])));
      }
      if (audio) {
        const now = audio.context.currentTime;
        const boost = on.checked ? Math.max(0, ...curve.map(point => point.db)) : 0;
        audio.headroom.gain.setTargetAtTime(10 ** (-boost / 20), now, 0.03);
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
    let library = 'library';
    const render = () => {
      const used = MEMORY[library];
      meter.style.setProperty('--used', used / MEMORY.scale);
      patch('meterValue', { textContent: `${used} MB` });
      patch('meterShare', { textContent: t('meterShare', { share: Math.round(used / MEMORY.chrome * 100) }) });
      for (const button of buttons) button.setAttribute('aria-pressed', String(button.dataset.meter === library));
    };
    for (const button of buttons) {
      button.addEventListener('click', () => {
        library = button.dataset.meter;
        render();
      });
    }
    localeListeners.push(render);
  }

  function initHeader() {
    const header = byId('siteHeader');
    if (!header) return;
    const settle = () => header.toggleAttribute('data-stuck', window.scrollY > 32);
    window.addEventListener('scroll', settle, { passive: true });
    settle();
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
  initHeader();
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
