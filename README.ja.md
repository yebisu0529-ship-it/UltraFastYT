# UltraFastYT (`YT & YTM UltraFast`)

Rust製の軽量ネイティブWindows向け YouTube Music & YouTube シネマクライアント (`UltraFastYT.exe` / `rytm.exe` / `ryt.exe`)。オーディオファイル志向の高音質再生、ゼロギャップ同期 HD/4K シネマ、12テーマスタジオ、日英両対応の WebView2 UI を備えます。

English README: [README.md](README.md)

## UltraFastYT とは

UltraFastYT (`rytm`) はネイティブな Windows デスクトップ向け YouTube Music & YouTube シネマクライアントです。音声パイプラインはネイティブ Rust で、UI は軽量な WebView2 シェル上で動作します。

- **オーディオファイル向けネイティブ音声エンジン**: `symphonia` + `rusty-opus` SIMD による 48 kHz Opus デコード（48 kHz `1:1` パススルーおよび `Rubato` FFT64 リサンプリング）、5 Hz DC ブロッカー付き10バンド `f64` パラメトリック EQ、BS2B クロスフィード、ITU-R BS.1770-4 Annex 2 準拠 48タップ (12x4 ポリフェーズ) FIR 4倍オーバーサンプリング True-Peak リミッター (`-1.0 dBTP`)、Momentary/Short-Term LUFS + True-Peak メーター、60 dB 聴感対数ボリュームカーブ、ライブ Signal Path インスペクター、フェードアウト付きスリープタイマー、ローカル音声ファイルのドラッグ&ドロップ再生、ギャップレス / 等パワー・クロスフェード再生。
- **WASAPI Exclusive + ライブ出力デバイス切替**: オプトインのイベント駆動 Windows WASAPI Exclusive モード (`IAudioClient`、非対応・使用中時は WASAPI Shared へ自動フォールバック) と、アプリ再起動不要のリアルタイム出力デバイス切替に対応。
- **Discovery Lab & Popular Mixes**: 未知の楽曲発掘に特化した Discovery Lab（`Unheard Radar` / `New Artists Only` / `Taste Bridge`、8種のムードピル、ワンクリック「Dive Into Unknown」、未聴率バッジ付き Popular Mixes）を搭載。
- **ゼロギャップ同期 HD/4K シネマ**: 独立した YouTube 動画シネマ軸 (`ryt.exe` / `--youtube`) を搭載。最大 2160p (H.264 / VP9 / AV1) の画質・コーデック選択、字幕 (`WEBVTT`)、ホームフィード、自動レジューム進捗バー、YouTube コメントドロワー、チャンネル動画一覧ページ、Music 閲覧中も動画を止めずに浮かべる Corner Mini-Cinema PiP、`SyncedNative` オーディオ同期により、`M` キー1つで再生位置・キュー・A-B ループを保ったまま Music <-> YouTube を音切れなく引き継げます。
- **Shorts 既定オフ**: `hide_shorts = true` を既定とし、検索・ホームフィード・関連動画・チャンネル動画・登録チャンネルフィードから Shorts を標準で除外します（設定でいつでも切替可能）。
- **12 WCAG準拠テーマ + UI 密度設定**: `studio-noir`（既定）、`kyoto-washi`、`oled-ink`、`braun-atelier`、`mcintosh-blue`、`nord-frost`、`tokyo-rain`、`sakura-dusk`、`matcha-zen`、`amber-tape`、`swiss-gallery`、`catppuccin-mocha` の12テーマと `compact | standard | comfortable` の UI 密度 (`ui_density`) に対応（旧テーマ ID からの自動マイグレーション、および既定オフの `album_art_adaptive_tint` に対応）。
- **YouTube Music 公式ログイン**: 外部ブラウザの Cookie には一切触れず、アプリ専用の分離 WebView2 ウィンドウ (`accounts.google.com` -> `music.youtube.com`) から安全にサインイン。セッションは Windows DPAPI でローカル暗号化保存 (`session.dpapi`) し、`SAPISIDHASH` 認証でクラウドライブラリ取得と双方向いいね同期に対応します。
- **同期歌詞 & SponsorBlock**: Lyrics Stage での LRCLIB 行単位歌詞表示と、SponsorBlock セグメントの自動スキップに対応。
- **オフラインキャッシュ & Windows 統合**: SQLite WAL + LRU キャッシュ、SMTC メディアコントロール、システムトレイ、グローバルホットキー、WebView2 トレイ休止、Discord RPC、360x112 ミニプレイヤーを搭載。

## YouTube シネマ軸 (`ryt`)

`ryt.exe` / `UltraFastYT --youtube` は独立した YouTube 動画シネマ軸を起動します:

- cargo フィーチャ `rustyoutube` (`--features rustyoutube`) が既定で有効です。
- 実行時には `youtube_axis_enabled` で切り替えられます。
- `ryt.exe` で直接起動、または `UltraFastYT --youtube` / `rytm --youtube` で開けます。
- ネイティブ 48 kHz Opus 音声と最大 4K 映像の同期再生 (`SyncedNative`)、`MuxedBrowser` 自動フォールバック、画質・コーデックピッカー、CC 字幕、チャプタータイムライン、SponsorBlock セグメントスキップ、Shorts 既定オフフィルター、サブスクリプション RSS を利用できます。
- `M` キー1つで Music と YouTube の間でタイムスタンプ・キュー・A-B ループを引き継げます。

## ビルド

要件: Windows 10 または 11、MSVC ツールチェーンの Rust stable、WebView2 ランタイム。

Music 単体ビルド:

```powershell
cargo build --release --no-default-features -p rytm-app --bin rytm
```

両軸フルビルド (`rytm.exe` と `ryt.exe` を生成):

```powershell
cargo build --release --workspace
```

## インストール

GitHub Releases からのワンラインインストール:

```powershell
irm https://github.com/yebisu0529-ship-it/RustYouTubeMusic/releases/latest/download/install.ps1 | iex
```

`install.ps1` をダウンロードしてオプション付きで実行する方法もあります:

```powershell
.\install.ps1                        # PATHとスタートアップ登録つきの通常インストール
.\install.ps1 -MusicOnly             # Music単体バイナリ
.\install.ps1 -NoPath -NoStartup     # PATH編集もスタートアップ登録もしない
.\install.ps1 -InstallDir D:\Apps\rytm
.\install.ps1 -Version 0.1.0
.\install.ps1 -Uninstall             # 既存インストールを削除
```

バイナリは `%LOCALAPPDATA%\RustYouTubeMusic\bin` に置かれます（ユーザー設定・DB・キャッシュは互換性維持のため `%APPDATA%\RustYouTubeMusic` を継続利用します）。`install.ps1` はリリースの `SHA256SUMS.txt` でダウンロードを検証します。`uninstall.ps1` はバイナリ、PATH 設定、スタートアップのレジストリキーを削除します。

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
| `rytm play [QUERY_OR_URL]` | 再生再開、または検索語・URL を再生 |
| `rytm pause` | 再生を一時停止 |
| `rytm next` | 次の曲へ |
| `rytm prev` | 前の曲へ |
| `rytm status` | 再生状態を表示 |
| `rytm search <QUERY>` | 起動中インスタンス経由で YouTube Music を検索 |
| `rytm yt [QUERY_OR_URL]` | YouTube 軸へ切替（検索語を指定可能） |
| `ryt [QUERY_OR_URL]` | YouTube シネマを直接起動 |

## キーボードショートカット

| キー | 操作 |
| --- | --- |
| `Space` | 再生 / 一時停止（YouTube 軸ではシネマ操作） |
| `Ctrl+K` または `/` | コマンドパレット |
| `M` | Music / YouTube シームレス引き継ぎ |
| `L` | Lyrics Stage |
| `E` | EQ Studio |
| `J` / `L`（または `Left` / `Right`） | 10秒戻る / 10秒進む（シネマ） |
| `F` / `C` | フルスクリーン / CC 字幕切替（シネマ） |
| `[` / `]` | 速度 -0.25x / +0.25x |
| `Alt+M` | ミニプレイヤー |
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
- `rytm-services`: LRCLIB 歌詞、SponsorBlock セグメント、Discord RPC。
- `rytm-win`: SMTC、トレイ、DWM、グローバルホットキー。

CLI と IPC の詳細は [docs/API_CONTRACT.md](docs/API_CONTRACT.md) を参照してください。

## パッケージングとリリース

`scripts/package.ps1` がリリースバイナリをビルドし、`README.md`、`README.ja.md`、`LICENSE`、`install.ps1`、`uninstall.ps1` をステージして、`dist/RustYouTubeMusic-v0.1.0-x86_64-pc-windows-msvc.zip` と `dist/SHA256SUMS.txt` を作ります。`-MusicOnly` を付けると Music 単体ビルドをパッケージします。`-SkipBuild` で既存の `target\release` バイナリを再利用します。

`v*` タグの push で `.github/workflows/release.yml` が `windows-latest` 上で走ります。`cargo test --workspace`、`scripts/package.ps1` の順に実行し、リリース ZIP と `SHA256SUMS.txt` をアップロードします。

## ライセンス

MIT。詳細は [LICENSE](LICENSE) を参照してください。
