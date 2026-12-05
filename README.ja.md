<p align="center"><img src="assets/cover.png" alt="UltraFastYT Early Alpha。軽量で高音質な YouTube Music、4K同期の YouTube Cinema" width="100%"></p>

**[UltraFastYT のダウンロード](https://yebisu0529-ship-it.github.io/UltraFastYT/)**

# UltraFastYT (`YT & YTM UltraFast`)

**軽量で高音質な YouTube Music、4K同期の YouTube Cinema。** Windows、macOS、Linux に対応します。[アイコン](assets/icon-512.png) · [機能](#ultrafastyt-とは)

> [!WARNING]
> **Early Alpha（`v0.1.0-alpha.1`）** は開発中のプレリリース版です。不具合や互換性を損なう変更が生じることがあります。不具合報告やご意見は [GitHub Issues](https://github.com/yebisu0529-ship-it/UltraFastYT/issues) へお寄せください。

English README: [README.md](README.md)

## UltraFastYT とは

UltraFastYT（`rytm`）は YouTube Music と YouTube を再生できるデスクトップアプリです。Rust 製の音声エンジンは WSOLA を使い、音程を保ったまま再生速度を変えられます。YouTube Cinema は最大 4K の映像とネイティブ音声を同期し、同じ画面で再生操作や動画の閲覧ができます。AI Copilot の操作は履歴で確認できます。3 列の Lyrics Stage には、再生に合わせて進む歌詞と再生順のキューが表示されます。Official MV（公式 MV）再生も有効にできます。

- **コンソールポップアップ無しのネイティブ GUI & 単一インスタンス制御**: `UltraFastYT.exe` は 256px 対応アイコン (`ultrafastyt.ico`) と Windows GUI サブシステム (`windows_subsystem = "windows"`) を採用し、GUI 起動時に黒いコンソール画面を開きません。`--help` / `--version` / `--web` / `--print-url` やサブコマンド (`play` / `pause` / `next` / `prev` / `status` / `search` / `yt`) 実行時のみ親コンソールへアタッチします（`rytm.cmd` / `ryt.cmd` からも利用可能）。すでに起動中の場合は重複起動せず既存ウィンドウを前面に表示します（`--web` サーバーは併用可能）。
- **高音質なネイティブ音声エンジン**: `symphonia` + `rusty-opus` SIMD による 48 kHz Opus デコード（48 kHz `1:1` パススルーおよび `Rubato` FFT64 リサンプリング）、5 Hz DC ブロッカー付き10バンド `f64` パラメトリック EQ、BS2B クロスフィード、ITU-R BS.1770-4 Annex 2 準拠 48タップ (12x4 ポリフェーズ) FIR 4倍オーバーサンプリング True-Peak リミッター (`-1.0 dBTP`)、Momentary/Short-Term LUFS + True-Peak メーター、60 dB 聴感対数ボリュームカーブ、ライブ Signal Path インスペクター、フェードアウト付きスリープタイマー、ローカル音声ファイルのドラッグ&ドロップ再生、リピート切替 (`off -> all -> one`)、ギャップレス / 等パワー・クロスフェード再生。
- **WASAPI Exclusive + ライブ出力デバイス切替**: オプトインのイベント駆動 Windows WASAPI Exclusive モード (`IAudioClient`、非対応・使用中時は WASAPI Shared へ自動フォールバック) と、アプリ再起動不要のリアルタイム出力デバイス切替に対応。
- **Discovery Lab・Explore チャート・プレイリスト**: 未知の楽曲発掘に特化した Discovery Lab（`Unheard Radar` / `New Artists Only` / `Taste Bridge`、8種のムードピル、ワンクリック「Dive Into Unknown」、未聴率バッジ付き Popular Mixes、60秒 TTL フィードキャッシュ）、Explore & Global Charts（`Top Tracks`・急上昇 MV・ジャンル）、Quick Picks・注目プレイリスト・ローカル/クラウドプレイリストを搭載。
- **高速同期 HD/4K YouTube シネマ**: 独立した YouTube 動画シネマ軸 (`ryt` / `UltraFastYT.exe --youtube`) を搭載。ホバー/フォーカス時の事前プリフェッチ、最大 2160p (H.264 / VP9 / AV1) の高速画質・コーデック切替、字幕 (`WEBVTT`)、無限スクロール対応ホームフィード (`continuation`)、`Shift+L` 単曲動画ループ、自動レジューム進捗バー、YouTube コメントドロワー、チャンネル動画一覧ページ、Music 閲覧中も動画を止めずに浮かべる Corner Mini-Cinema PiP、`SyncedNative` オーディオ同期により、`M` キー1つで再生位置・キュー・A-B ループを保ったまま Music <-> YouTube を音切れなく引き継げます。
- **Shorts 既定オフ**: `hide_shorts = true` を既定とし、検索・ホームフィード・関連動画・チャンネル動画・登録チャンネルフィードから Shorts を標準で除外します（設定でいつでも切替可能）。
- **12 WCAG準拠テーマ + カスタム壁紙スタジオ**: `studio-noir`（既定）、`kyoto-washi`、`oled-ink`、`braun-atelier`、`mcintosh-blue`、`nord-frost`、`tokyo-rain`、`sakura-dusk`、`matcha-zen`、`amber-tape`、`swiss-gallery`、`catppuccin-mocha` の12テーマと `compact | standard | comfortable` の UI 密度 (`ui_density`) に対応（旧テーマ ID からの自動マイグレーション、既定オフの `album_art_adaptive_tint` に対応）。さらに `カスタム & 壁紙` タブ (`CustomThemeConfig`) で透過カスタム壁紙（`/api/theme/wallpaper` で最大 15 MiB までアップロード、または URL/パス指定）、ぼかし、パネル不透明度、16進カラー上書き、カスタム CSS、JSON 入出力を利用できます。
- **YouTube Music 公式ログイン & Premium 判定フィルタ**: 外部ブラウザの Cookie には一切触れず、アプリ専用の分離 WebView2 ウィンドウ (`accounts.google.com` -> `music.youtube.com`) から安全にサインインし、Google `AccountChooser` によるアカウント切替にも対応。セッションは Windows DPAPI でローカル暗号化保存 (`session.dpapi`) し、`SAPISIDHASH` 認証でクラウドライブラリ取得、双方向いいね同期、Premium アカウント判定 (`is_premium`) を行い、未ログイン・非 Premium 時には Premium 限定/再生不可アイテムを自動除外します。
- **Lyrics Stage & SponsorBlock**: Lyrics Stage での LRCLIB 同期/プレーン歌詞表示（文字サイズ調整・タイミングオフセット `±0.25s`・歌詞フォーカス）、`rytm-innertube` の YouTube Music ネイティブ歌詞 (`MPLYt`) パーサー、SponsorBlock セグメント自動スキップに対応。
- **オフラインキャッシュ・コマンドパレット・Windows 統合**: SQLite WAL + LRU キャッシュ、`Ctrl+K` / `/` コマンドパレット（URL タイムスタンプ再生、キュー/リピート/アカウント/テーマ操作）、SMTC メディアコントロール、システムトレイ、グローバルホットキー、WebView2 トレイ休止、Discord RPC、360x112 ミニプレイヤーを搭載。
- **内蔵 AI Copilot（`Ctrl+J`）**。サイドバーに固定された **AI Copilot** またはタイトルバーの同名ボタンで開けます。検索画面を開かずに選曲やキューの整理ができ、ローカル・クラウドプレイリストの作成や EQ・テーマの切り替えにも対応します。
- **MCP サーバー & AI フレンドリー CLI (`--json`)**: 改行区切り JSON-RPC 2.0 stdio MCP サーバー (`UltraFastYT.exe mcp`、プロトコル `2025-03-26` / `2024-11-05`) および認証付き HTTP JSON-RPC (`POST /mcp`) を提供し、19種のツールと4種の `ultrafastyt://` リソース (`state` / `queue` / `playlists` / `ui/tree`) を公開。`--json` 対応 CLI (`mcp` / `ai` / `playlist` / `queue` / `axis` / `ui`) からも操作可能。

## YouTube Cinema (`ryt`)

`ryt`（`ryt.cmd`）または `UltraFastYT --youtube` で、動画再生専用の YouTube Cinema を起動できます。

- cargo フィーチャ `rustyoutube` (`--features rustyoutube`) が既定で有効です。
- 実行時には `youtube_axis_enabled` で切り替えられます。
- `rytm --youtube` でも開けます。
- ネイティブ 48 kHz Opus 音声と最大 4K 映像の同期再生 (`SyncedNative`)、`MuxedBrowser` 自動フォールバック、画質・コーデックピッカー、CC 字幕、チャプタータイムライン、SponsorBlock セグメントスキップ、Shorts 既定オフフィルター、サブスクリプション RSS を利用できます。
- `M` キー1つで Music と YouTube の間でタイムスタンプ・キュー・A-B ループを引き継げます。

## ビルド

Rust stable を使用します。Windows 10/11 では MSVC ツールチェーンと WebView2 が必要です。Debian・Ubuntu では、先にデスクトップと音声の開発用ライブラリを入れてください。

```sh
sudo apt-get install pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libasound2-dev libdbus-1-dev
```

```sh
cargo build --release --workspace
cargo build --release --no-default-features --features desktop -p rytm-app --bin UltraFastYT
```

1 行目は Music と YouTube の両方、2 行目は Music 単体をビルドします。

## インストールとアンインストール

### Windows

**Early Alpha を 1 行でインストール**

```powershell
& ([scriptblock]::Create((irm 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.ps1'))) -Version v0.1.0-alpha.1
```

手元でビルドした成果物、ダウンロード済みの ZIP、単体の実行ファイルからもインストールできます。

```powershell
.\install.ps1 -Local
.\install.ps1 -Archive .\UltraFastYT-v0.1.0-alpha.1-windows-x86_64.zip
.\UltraFastYT.exe install
```

`-Local` は `target\release` を使います。別のビルドフォルダーは `-SourceDir <DIR>` で指定できます。単体の実行ファイルも `install` サブコマンドで導入できます。PowerShell 版では `-MusicOnly`、`-Version`、`-InstallDir`、`-NoPath`、`-NoStartup`、`-NoDesktop` を指定できます。リリースの ZIP は `SHA256SUMS.txt` で検証します。

Windows の「インストールされているアプリ」から **UltraFastYT** を削除するか、`& "$env:LOCALAPPDATA\RustYouTubeMusic\uninstall.ps1"` を実行します。インストール先を変更した場合は `uninstall.ps1` に `-InstallDir <DIR>` を渡してください。設定とライブラリは保持されます。

### macOS と Linux

**Early Alpha を 1 行でインストール**

```sh
curl -fsSL https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.sh | bash -s -- --version v0.1.0-alpha.1
```

手元でビルドした成果物や、ダウンロード済みのアーカイブからもインストールできます。

```sh
bash install.sh --local
bash install.sh --archive ./UltraFastYT-v0.1.0-alpha.1-x86_64-unknown-linux-gnu.tar.gz
```

`--local` はリポジトリの `target/release` を使います。ビルド先や展開済みパッケージは `--local DIR` で指定できます。アーカイブは OS と CPU に合うものを選んでください。ダウンロードしたファイルは `SHA256SUMS.txt` で検証します。`--version`、`--install-dir`、`--musiconly`、`--no-startup`、`--no-path` も指定できます。

macOS では `~/Applications`、Linux ではアプリケーションメニューから起動できます。どちらの環境でも、CLI の起動用スクリプト `rytm` と、両軸版に付属する `ryt` は、既定で `~/.local/bin` に入ります。

アンインストールは `bash "${XDG_DATA_HOME:-$HOME/.local/share}/ultrafastyt/uninstall.sh"` を実行します。`--install-dir` を使った場合は `bash <DIR>/uninstall.sh` を実行するか、`bash install.sh --uninstall --install-dir <DIR>` に同じ場所を渡してください。設定とライブラリは保持されます。

## CLI コマンド

（`UltraFastYT`、`rytm`、`ryt` は同じ CLI フラグを共有し、`ryt` は既定で YouTube 軸を開きます。）

| コマンド | 内容 |
| --- | --- |
| `UltraFastYT` / `rytm` | Music アプリを開く |
| `rytm --youtube` | YouTube シネマ軸を開く |
| `rytm --axis <music\|youtube>` | 起動軸を明示指定 (`music` または `youtube`) |
| `rytm --mini` | 360x112 ミニプレイヤーを開く |
| `rytm --web [--port <PORT>]` | ヘッドレス Web UI を提供（`--port <PORT>` 既定値は `0`） |
| `rytm --portable` | バイナリ隣の `rytm-portable` に設定・DB・キャッシュを保存 |
| `rytm --no-tray` | システムトレイのアイコンを無効化 |
| `rytm --print-url` | 認証済みローカル URL (`http://127.0.0.1:<port>/?token=<token>`) を出力 |
| `rytm --json <SUBCOMMAND>` | CLI サブコマンドの出力を機械可読な JSON で出力（グローバルフラグ） |
| `rytm play [QUERY_OR_URL]` | 再生再開、または検索語・URL を再生 |
| `rytm pause` | 再生を一時停止 |
| `rytm next` | 次の曲へ |
| `rytm prev` | 前の曲へ |
| `rytm status` | 再生状態を表示 |
| `rytm search <QUERY>` | 起動中インスタンス経由で YouTube Music を検索 |
| `rytm yt [QUERY_OR_URL]` | YouTube 軸へ切替（検索語を指定可能） |
| `rytm mcp [--url <URL>] [--token <TOKEN>]` | MCP stdio JSON-RPC 2.0 サーバーを起動 |
| `rytm ai <PROMPT>...` | 内蔵 AI アシスタントで自然言語タスクを実行 |
| `rytm playlist list` | ローカルおよび YouTube Music クラウドプレイリストを一覧表示 |
| `rytm playlist create <NAME> [--description <TEXT>] [--cloud] [--privacy <private\|unlisted\|public>] [--video-id <ID>] [--query <QUERY>]` | ローカルまたは YouTube Music クラウドプレイリストを作成 |
| `rytm playlist add <PLAYLIST_ID> [--cloud] [--video-id <ID>] [--query <QUERY>]` | video ID または検索語からプレイリストへ楽曲を追加 |
| `rytm playlist remove <PLAYLIST_ID> <TRACK_ID> [--cloud] [--set-video-id <ID>]` | ローカルまたはクラウドプレイリストから楽曲を削除 |
| `rytm playlist delete <PLAYLIST_ID>` | ローカルプレイリストを削除 |
| `rytm queue list` | 現在の再生キューを表示 |
| `rytm queue clear` | 再生キューを全消去 |
| `rytm axis <music\|youtube>` | アクティブなアプリケーション軸を切替 |
| `rytm ui snapshot [--max-elements <N>]` | 数値 `data-ai-ref` ID 付きで対話可能 DOM スナップショットを取得 |
| `rytm ui click [--ref <N>] [--selector <CSS>]` | `ref` または CSS セレクタで表示中の UI 要素をクリック |
| `rytm ui type [--ref <N>] [--selector <CSS>] <TEXT> [--submit]` | 入力欄へテキストを入力（`--submit` で Enter 送信） |
| `rytm ui select [--ref <N>] [--selector <CSS>] <VALUE>` | `<select>` 要素の選択肢を選択 |
| `rytm ui scroll [--delta-y <PX>] [--selector <CSS>]` | アクティブビューまたは指定コンテナを縦スクロール |
| `rytm ui navigate [--view <VIEW>] [--axis <music\|youtube>]` | UI ビュー遷移および/または軸の切替 |
| `ryt [QUERY_OR_URL]` | YouTube シネマを直接起動 |

## AI Copilot & MCP サーバー

### 内蔵 AI Copilot (`Ctrl+J`)

サイドバーに固定された **AI Copilot**、タイトルバーの **AI Copilot** ボタン、または `Ctrl+J`（macOS は `Cmd+J`）でドロワーを開けます。コマンドパレット（`Ctrl+K`）の **Open AI Copilot** からも開けます。

- **迷わず選べる安全な接続方式**:
  - **OpenRouter ワンクリック OAuth PKCE (`openrouter`)**: Client ID の入力不要でブラウザからログイン（手動の API キー指定にも対応）。
  - **ローカル Ollama (`ollama`)**: `http://127.0.0.1:11434/v1` で完全ローカル・無料実行し、`GET /api/ai/ollama/models` で導入済みモデルを自動検出。
  - **OpenAI 公式 API キー (`openai_api`)**: Windows DPAPI (`ai-secrets.dpapi`) でローカル暗号化保存。
  - **ローカル / カスタム互換サーバー (`custom_openai_compatible`)**: LM Studio / `llama.cpp` サーバー / vLLM などの互換エンドポイントに接続。
  - **Zero-Auth MCP (`UltraFastYT.exe mcp` / `POST /mcp`)**: Claude Desktop・Cursor・VS Code・Codex CLI からアプリ内のキー設定なしで直接操作。
- **接続テスト & DPAPI セキュリティ**: `POST /api/ai/test` で保存済み設定をその場で検証できます。OAuth フローは OS CSPRNG + SHA-256 `S256` PKCE + CSRF `state` と一時的な `127.0.0.1` `/callback` リスナーを使用し、認証情報は Windows DPAPI (`ai-secrets.dpapi`) でローカル暗号化保存されます（バックエンドの既存設定・DPAPI 互換性は維持しつつ、レガシーなキー入力フォームはセットアップ UI から非表示にしています）。外部 CLI やブラウザの認証キャッシュは一切参照しません。
- **ヘッドレス DJ**。AI Copilot は直接ツールを使って検索、選曲、再生を行います。Codex CLI 連携では MCP を `mcp --no-ui-tools` で起動して UI 自動操作を無効にし、選曲中に検索画面が開くのを防ぎます。プレイリストの作成、再生軸の切り替え、10バンド EQ やテーマの変更にも対応します。

### MCP サーバー (`UltraFastYT.exe mcp` & `POST /mcp`)

改行区切り JSON-RPC 2.0 over stdio (`UltraFastYT.exe mcp` / `rytm mcp`、プロトコル `2025-03-26` および `2024-11-05`) と認証付き HTTP (`POST /mcp`、`X-Rytm-Token` または `?token=`) の両方で接続できます。stdio モードは `--url` / `--token` 省略時に `instance.json` から起動中インスタンスを自動検出します。

- **19種の MCP ツール**: `get_player_state`、`control_playback`、`search_music`、`play_music`、`enqueue_tracks`、`search_youtube`、`play_youtube_video`、`get_charts`、`get_lyrics`、`list_playlists`、`create_playlist`、`add_to_playlist`、`remove_from_playlist`、`delete_playlist`、`set_eq`、`set_theme`、`ui_snapshot`、`ui_act`、`run_ai_task`。
- `enqueue_tracks` は複数の曲をまとめてキューに追加します。`play_music` の `append_queue: true` は、再生中の曲を切り替えずに指定した曲をキューへ追加します。
- **4種の `ultrafastyt://` リソース**: `ultrafastyt://state`、`ultrafastyt://queue`、`ultrafastyt://playlists`、`ultrafastyt://ui/tree`。

Claude Desktop / Cursor (`mcpServers`) 設定例:

```json
{
  "mcpServers": {
    "ultrafastyt": {
      "command": "UltraFastYT.exe",
      "args": ["mcp"]
    }
  }
}
```

VS Code (`.vscode/mcp.json`) 設定例:

```json
{
  "servers": {
    "ultrafastyt": {
      "type": "stdio",
      "command": "UltraFastYT.exe",
      "args": ["mcp"]
    }
  }
}
```

## キーボードショートカット

| キー | 操作 |
| --- | --- |
| `Space` | 再生 / 一時停止（YouTube 軸ではシネマ操作） |
| `Ctrl+K` または `/` | コマンドパレット |
| `Ctrl+J` / `Cmd+J` | AI Copilot のドロワーを開閉 |
| `M` | Music / YouTube シームレス引き継ぎ |
| `L` | Lyrics Stage (Music) / 10秒進む (シネマ) |
| `Shift+L` | 単曲動画ループ (シネマ) |
| `E` | EQ Studio (Music) |
| `Q` | キュードロワー |
| `J` / `K` / `Left` / `Right` | 10秒戻る / 再生・停止 / 5秒戻る / 5秒進む (シネマ) |
| `F` | ミニプレイヤー (Music) / フルスクリーン (シネマ) |
| `T` / `C` / `0-9` | シアター / CC 字幕 / 位置ジャンプ (シネマ) |
| `Shift+M` | ミュート |
| `Ctrl+Alt+Space` | グローバル再生 / 一時停止 |
| `Ctrl+Alt+Left` | グローバルで前の曲 |
| `Ctrl+Alt+Right` | グローバルで次の曲 |
| `Ctrl+Alt+M` | グローバルでミニプレイヤー |
| `?` | ヘルプオーバーレイ |

## アーキテクチャ

```mermaid
flowchart LR
    UI["UltraFastYT UI<br>WebView2"] <--> SRV["rytm-server<br>Axum + WS"]
    SRV <--> AUD["rytm-audio<br>Symphonia + rusty-opus + Rubato + WASAPI"]
    SRV <--> ITB["rytm-innertube<br>InnerTube / yt-dlp / Invidious"]
    SRV <--> DB["rytm-db<br>SQLite WAL + LRU Cache"]
    SRV <--> SVC["rytm-services<br>LRCLIB / SponsorBlock / Discord RPC"]
    SRV <--> WIN["rytm-win<br>SMTC / Tray / DWM / Hotkeys"]
```

- `rytm-core`: ドメイン型 (`PlaybackSnapshot`、`SignalPath`、`LoudnessMeterSnapshot`、`VideoStreamCatalog`、`AppConfig`)、状態リデューサ、Oklab パレット抽出、設定、i18n。
- `rytm-server`: Axum HTTP + WebSocket サーバー、Range / 403 自動修復対応メディアプロキシ、デバイス・ストリーム・字幕 API。
- `rytm-audio`: Symphonia + `rusty-opus` デコード、Rubato FFT64 リサンプラー、10バンド `f64` EQ、BS2B クロスフィード、4倍 True-Peak リミッター、ITU-R BS.1770-4 ラウドネスメーター、ギャップレス/クロスフェード、cpal / WASAPI Exclusive 出力。
- `rytm-innertube`: マルチクライアント InnerTube リゾルバー（ストリーム、カタログ、VTT 字幕、ホームフィード）、yt-dlp、Invidious。
- `rytm-db`: WAL モードの SQLite と LRU オフラインキャッシュ。
- `rytm-services`: LRCLIB 歌詞、SponsorBlock セグメント、Discord RPC、PKCE S256 OAuth + DPAPI (`ai-secrets.dpapi`) 対応マルチプロバイダー AI クライアント (`ai`)。
- `rytm-win`: SMTC、トレイ、DWM、グローバルホットキー。
- `rytm-app`: デスクトップ WebView2 シェル、`LiveBackend`、AI Copilot のツール実行ループ (`ai_agent`)、MCP JSON-RPC 2.0 サーバー (`mcp`)、CLI (`cli`)。

CLI と IPC の詳細は [docs/API_CONTRACT.md](docs/API_CONTRACT.md) を参照してください。

## パッケージングとリリース

Windows では `scripts/package.ps1`、macOS と Linux では `bash scripts/package-unix.sh` を使います。アーカイブと `SHA256SUMS.txt` は `dist/` に出力されます。Music 単体版は `-MusicOnly` または `--musiconly` を指定します。

`v*` タグを push すると、Windows x64、macOS の Apple silicon と Intel、Linux x64 向けに両軸版と Music 単体版をビルドします。リリースにはアーカイブ、統合したチェックサム、単体のインストール用スクリプトが公開されます。

## ライセンス・著作権・非公式クライアントについて

Copyright © 2026 yebisu0529-ship-it / UltraFastYT Contributors — MIT License。詳細は [LICENSE](LICENSE) を参照してください。

UltraFastYT は独立して開発されている非公式クライアントです。YouTube、YouTube Music、Google LLC との提携関係はありません。
