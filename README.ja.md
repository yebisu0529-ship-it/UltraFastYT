# RustYouTubeMusic

Rust製の軽量ネイティブWindows向けYouTube Musicクライアント。オーディオファイル志向の高音質再生、日英両対応のKODAMA UI、オプションのYouTube動画シネマ軸を備えます。

English README: [README.md](README.md)

## `rytm` とは

`rytm` はネイティブなWindowsデスクトップ向けYouTube Musicクライアントです。音声パイプラインはネイティブRustで、UIはWebView2シェル上で動きます。

- **音声エンジン**: `symphonia` でデコードし `cpal` で出力。10バンドのパラメトリックEQと64バンドのFFTビジュアライザー。
- **YouTube Music 公式ログイン**: 外部ブラウザの Cookie には一切触れず、アプリ専用の分離 WebView2 ウィンドウ (`accounts.google.com` -> `music.youtube.com`) から安全にサインイン。セッションは Windows DPAPI でローカル暗号化保存 (`session.dpapi`) し、`SAPISIDHASH` 認証でクラウドライブラリ取得と双方向いいね同期に対応します。
- **同期歌詞**: Lyrics StageでLRCLIBの歌詞を行単位で表示します。
- **SponsorBlock**: `music_offtopic` セグメントを自動スキップします。
- **オフラインキャッシュ**: ストリームとカバー画像をLRU方式でキャッシュします。
- **Windows統合**: SMTCメディアコントロール、システムトレイ、グローバルホットキー、WebView2トレイ休止。
- **KODAMA UI**: 日英両対応のインターフェイス、4テーマ、360x112のミニプレイヤー。
- **Discord RPC**: 再生中の曲がRich Presenceとして表示されます。

Windows 11 x86_64 MSVC 環境での実測値:

| 項目 | 値 |
| --- | --- |
| `rytm.exe` サイズ | 15.61 MiB (16,364,544 bytes) |
| `ryt.exe` サイズ | 15.61 MiB (16,364,544 bytes) |
| ヘッドレス `--web` RAM | 起動時 19.37 MiB、ライブ E2E 後 25.40 MiB |
| デスクトップ Rust 本体 RAM | 49.95 MiB (`rytm.exe` 本体、WebView2 子プロセス 135.39 MiB) |
| コールドスタート | デスクトップ 347 ms、`--web` 257 ms |
| テスト数 | 8 クレート合計 262 passed / 0 failed |

## YouTube シネマ軸 (`ryt`)

`ryt` は独立したオプションのYouTube動画シネマ軸です。

- cargoフィーチャ `rustyoutube` (`--features rustyoutube`) が既定で有効です。
- 実行時には `youtube_axis_enabled` で切り替えられます。
- `ryt.exe` で直接起動、または `rytm --youtube` で開けます。
- Ambient Cinema Glow、チャプタータイムライン、SponsorBlockセグメントスキップ、Shortsフィルター、サブスクリプションRSS。
- `M` キー1つでMusicとVideoの間でタイムスタンプを引き継げます。

## ビルド

要件: Windows 10または11、MSVCツールチェーンのRust stable、WebView2ランタイム。

Music単体ビルド:

```powershell
cargo build --release --no-default-features -p rytm-app --bin rytm
```

両軸フルビルド。`rytm.exe` と `ryt.exe` を生成します:

```powershell
cargo build --release --workspace
```

## インストール

GitHub Releasesからのワンラインインストール:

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

バイナリは `%LOCALAPPDATA%\RustYouTubeMusic\bin` に置かれます。`install.ps1` はリリースの `SHA256SUMS.txt` でダウンロードを検証します。`uninstall.ps1` はバイナリ、PATH設定、スタートアップのレジストリキーを削除します。

## CLIコマンド

| コマンド | 内容 |
| --- | --- |
| `rytm` | Musicアプリを開く |
| `rytm --youtube` | YouTubeシネマ軸を開く |
| `rytm --mini` | 360x112ミニプレイヤーを開く |
| `rytm --web [--port <PORT>]` | Web UIを提供。`--port <PORT>` は省略可 |
| `rytm --portable` | ポータブルモードで実行 |
| `rytm --no-tray` | システムトレイのアイコンを無効化 |
| `rytm play <QUERY_OR_URL>` | 検索語またはURLを再生 |
| `rytm pause` | 再生を一時停止 |
| `rytm next` | 次の曲へ |
| `rytm prev` | 前の曲へ |
| `rytm status` | 再生状態を表示 |
| `rytm yt <QUERY_OR_URL>` | 検索語またはURLをYouTube軸に引き継ぐ |
| `ryt [QUERY_OR_URL]` | YouTubeシネマを直接起動 |

## キーボードショートカット

| キー | 操作 |
| --- | --- |
| `Space` | 再生 / 一時停止 |
| `Ctrl+K` または `/` | コマンドパレット |
| `M` | Music / YouTube の引き継ぎ |
| `L` | Lyrics Stage |
| `E` | EQ Studio |
| `J` / `K` | 10秒戻る / 10秒進む |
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
    UI["KODAMA UI<br>WebView2"] <--> SRV["rytm-server<br>Axum + WS"]
    SRV <--> AUD["rytm-audio<br>Symphonia + cpal + FFT"]
    SRV <--> ITB["rytm-innertube<br>InnerTube / yt-dlp / Invidious"]
    SRV <--> DB["rytm-db<br>SQLite WAL + LRU Cache"]
    SRV <--> SVC["rytm-services<br>LRCLIB / SponsorBlock / Discord RPC"]
    SRV <--> WIN["rytm-win<br>SMTC / Tray / DWM / Hotkeys"]
```

- `rytm-server`: KODAMA UIが話すAxumのHTTP + WebSocketサーバー。
- `rytm-audio`: Symphoniaデコード、cpal出力、EQ、FFT。
- `rytm-innertube`: InnerTube、yt-dlp、InvidiousをYouTubeデータソースとして使用。
- `rytm-db`: WALモードのSQLiteとLRUオフラインキャッシュ。
- `rytm-services`: LRCLIB歌詞、SponsorBlockセグメント、Discord RPC。
- `rytm-win`: SMTC、トレイ、DWM、グローバルホットキー。

CLIとIPCの詳細は [docs/API_CONTRACT.md](docs/API_CONTRACT.md) を参照してください。

## パッケージングとリリース

`scripts/package.ps1` がリリースバイナリをビルドし、`README.md`、`README.ja.md`、`LICENSE`、`install.ps1`、`uninstall.ps1` をステージして、`dist/RustYouTubeMusic-v0.1.0-x86_64-pc-windows-msvc.zip` と `dist/SHA256SUMS.txt` を作ります。`-MusicOnly` を付けるとMusic単体ビルドをパッケージします。`-SkipBuild` で既存の `target\release` バイナリを再利用します。

`v*` タグのpushで `.github/workflows/release.yml` が `windows-latest` 上で走ります。`cargo test --workspace`、`scripts/package.ps1` の順に実行し、リリースZIPと `SHA256SUMS.txt` をアップロードします。

## ライセンス

MIT。詳細は [LICENSE](LICENSE) を参照してください。
