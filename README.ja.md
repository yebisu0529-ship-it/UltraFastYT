<div align="center">

<img src="assets/cover.png" alt="UltraFastYT Early Alpha" width="100%">

# UltraFastYT

**軽量で高音質な YouTube Music、4K同期の YouTube Cinema。**

[ダウンロードサイト](https://yebisu0529-ship-it.github.io/UltraFastYT/) · [リリース](https://github.com/yebisu0529-ship-it/UltraFastYT/releases) · [English](README.md) · [報告・要望（アカウント不要）](https://yebisu0529-ship-it.github.io/UltraFastYT/#feedback) · [GitHub Issues](https://github.com/yebisu0529-ship-it/UltraFastYT/issues) · [アイコン](assets/icon-512.png)

</div>

> [!WARNING]
> **Early Alpha（`v0.2.5`）** は開発中の版です。不具合や互換性を損なう変更が生じることがあります。不具合やご要望は[報告フォーム（アカウント不要）](https://yebisu0529-ship-it.github.io/UltraFastYT/#feedback)または [GitHub Issues](https://github.com/yebisu0529-ship-it/UltraFastYT/issues) へお寄せください。どちらも内容が公開されるため、個人情報は書かないでください。

## UltraFastYT とは

UltraFastYT（`YT & YTM UltraFast`）は Windows、macOS、Linux 向けのデスクトップアプリで、Rust 製の音声エンジン（`rytm`）と 4K 同期再生の YouTube Cinema（`ryt`）を搭載しています。
Lyrics Stage はウィンドウの幅に合わせて、歌詞の横に再生キューを並べます。集中モードでは歌詞を広く表示し、必要なときに `Q` でキューを開けます。
AI Copilot では目的からサンプルを選べます。曲に合わせた EQ や選曲など、44 項目は AI 接続なしで使えます。

### 主な特徴

| 分野 | 機能 |
| --- | --- |
| オーディオ | 48 kHz Opus、音程を保つ速度調整、10 バンド EQ、WASAPI Exclusive |
| 4K シネマ | ネイティブ音声同期、字幕、チャプター、Music / YouTube のシームレス切替 |
| 歌詞・楽曲発掘 | 3 列の Lyrics Stage、Discovery Lab、グローバルチャート |
| UI・OS 連携 | 20 種のテーマ、カスタム壁紙、オフラインキャッシュ、ミニプレイヤー |
| AI・MCP | [Copilot の 68 サンプル](docs/COPILOT.md)、21 種の MCP ツール、ヘッドレス DJ |

### オーディオエンジン

- **デコード・リサンプリング** · `symphonia` + `rusty-opus` SIMD で 48 kHz Opus をデコードし、48 kHz ではビット一致の `1:1` パススルー、変換時は `Rubato` FFT64 を使用。
- **EQ とクロスフィード** · 5 Hz DC ブロッカー付き 10 バンド `f64` パラメトリック EQ と BS2B クロスフィード。
- **再生速度** · WSOLA で音程を保ったまま速度を調整。
- **True-Peak リミッター** · ITU-R BS.1770-4 Annex 2 準拠。48 タップ（12x4 ポリフェーズ）FIR で 4 倍オーバーサンプリングし、通常の上限は `−1 dBTP` です。Bluetooth 音楽モードでステレオの Bluetooth 出力を検出すると、リミッターの上限を `−2 dBTP` に下げます。
- **計測と音量** · Momentary/Short-Term LUFS と True-Peak メーター、60 dB の聴感対数ボリュームカーブ、ライブ Signal Path インスペクター。
- **再生オプション** · 滑らかにフェードアウトするスリープタイマー、ローカル音声ファイルのドラッグ＆ドロップ再生、リピート切替（`off -> all -> one`）。
- **曲間処理** · ギャップレス再生と等パワー・クロスフェード。
- **前回の続き** · 曲とキュー、再生位置、アプリの音量とミュートを端末に保存します。起動時は停止したままです。ホームの「再開」または `Space` で続きを聴けます。
- **自動再生** · 選んだ曲を聴き終えると、似た曲が続きます。キューには自動で追加された曲の先頭が表示されます。選んだ曲だけ聴くには、キューの「自動再生」をオフにします。
- **音量の微調整** · 音楽の再生バーと動画の音量スライダーにマウスを重ねると、音量が数字で見えます。ホイールの一目盛りで1%ずつ変えられます。ミュート中にホイールを回しても音は出ません。
- **キュー内を検索** · `Ctrl+F` で曲名・アーティスト・アルバムを絞り込みます。元の曲順と番号は変わりません。`↑` `↓` で選び、`Enter` で再生します。`Esc` で絞り込みを終了します。
- **共有リンク** · `Ctrl+K` に YouTube または YouTube Music のリンクを貼り、音楽か動画を選んで `Enter` を押します。`?t=1m23s` なら1分23秒から再生します。YouTube の検索欄でも時刻を指定できます。配信曲や動画の再生中は `Ctrl+Shift+C` で今の位置のリンクをコピーできます。
- **まとめて検索** · `Ctrl+K` または `/` で検索します。楽曲と動画は届いた順に表示され、矢印キーで選んだ行は、後から結果が増えても変わりません。ネイティブ版では、検索語で始まる名前の自分のプレイリストが先頭に出ます。`Ctrl+Tab` で「音楽」「動画」「プレイリスト」などの絞り込みを切り替えられます。「次に再生」は今の曲の直後に、「キューの末尾に追加」は最後の曲のあとに入ります。
- **削除を取り消す** · 1曲削除したあと「元に戻す」を押すと、再生位置を変えずに元の場所へ戻せます。キューをさらに編集すると、前の削除は取り消せなくなります。
- **ライブラリ** · ネイティブ版では曲名・アーティスト・長さで表示を並べ替えられます。再生順は変わりません。絞り込むと曲数と合計時間も更新されます。
- **Windows 出力** · イベント駆動の WASAPI Exclusive（`IAudioClient`）を設定で有効化。非対応・使用中の場合は WASAPI Shared に自動切替。
- **音声と出力** · 設定から、現在の機器、PCM のサンプルレート、チャンネル数、排他モードの状態を確認できます。ネイティブ版で画面に余裕があるときは、再生バーの出力表示からも開けます。別のアプリが機器を使い終えたら、「再生」か「機器を再検出」を押してください。

### Bluetooth 音楽モード

ネイティブ再生で初期状態から有効です。Windows の既定出力が低いサンプルレートのモノラルで、同じヘッドセットにステレオ出力が一つだけ見つかる場合は、そちらを優先します。「設定 → 音声と出力」で機器を指定すると、再接続後もその選択を優先します。Bluetooth 切断などで意図せず別の機器に音が移るときは一時停止します。出力先を確かめてから再生してください。

表示するのはアプリから出す PCM の形式です。無線区間の圧縮方式は OS と機器が決めます。通話中に音がこもる場合は、別のマイクを使ってみてください。[Windows が通話用に切り替わる条件](https://learn.microsoft.com/en-us/windows-hardware/drivers/bluetooth/bluetooth-classic-audio)も参考になります。Pure Direct ではリミッターを通りません。

### 歌詞を読み返す

小さなウィンドウで `L` を押すと、ネイティブ版では歌詞を優先して表示します。ジャケットを押すと演出を広げられます。文字サイズ、歌詞の表示方法、ビジュアライザーの選択は次の起動時も残ります。Web 版では、歌詞をスクロールして読み返したあと「現在の行へ戻る」か `Esc` で追従を再開できます。

### 4K YouTube Cinema（`ryt`）

- **動画専用の再生軸** · `ryt`（`ryt.cmd`）、`UltraFastYT --youtube`（Windows は `UltraFastYT.exe --youtube`）、または `rytm --youtube` で起動。
- **有効化** · Cargo の `rustyoutube` フィーチャ（`--features rustyoutube`）が既定で有効。実行時は `youtube_axis_enabled` で切替。
- **動画ストリーム** · ホバーやフォーカスで先読み。最大 2160p（H.264 / VP9 / AV1）までの HD/4K 画質とコーデックを高速に切替。
- **音声同期** · `SyncedNative` でネイティブ 48 kHz Opus 音声と映像を同期。自動の `MuxedBrowser` フォールバックと画質・コーデック選択に対応。
- **音楽と動画の切り替え** · 配信曲の再生中に `V` を押すと同じ曲を動画で開きます。`Shift+M` で音楽に戻ります。ネイティブ音声を引き継げる場合は再生位置と一時停止状態、キュー、A-B リピートを維持します。
- **動画の続き** · YouTube ホームの「続きを見る」から、前回止めた位置に戻れます。再生位置が5秒以上、動画全体の95％未満のときに、この端末に保存します。ライブ配信と長さが不明な動画は自動保存の対象外です。カードの「×」で端末上の再開位置を消せます。
- **再生操作** · 字幕（`WEBVTT`）、チャプター、動画のリピート、SponsorBlock に対応。動画を開いて `?` を押すと、その画面で使えるキーを確認できます。
- **再生中の閲覧** · 再生操作と動画の閲覧は同じ画面から。Music 閲覧中は Corner Mini-Cinema PiP で動画を再生。
- **動画フィード** · ホームフィードの無限スクロール（`continuation`）、YouTube コメントドロワー、チャンネル動画一覧、登録チャンネルの RSS。
- **Shorts 既定オフ** · `hide_shorts = true` で検索、ホーム、関連動画、チャンネル、登録フィードの Shorts を除外。設定でいつでも切替可能。

### Lyrics Stage・楽曲発掘・アカウント

- **Quick Picks** · 曲の上にポインターを合わせ、斜線の入った目のアイコンを押すと、この端末のホームとディスカバリーのおすすめから外せます。すぐに「元に戻す」を押すか、設定の「アカウントと非表示の曲」から1曲ずつ戻せます。高評価・履歴・キュー・プレイリストはそのままです。
- **歌詞** · `L` でプレイヤーを開くと、同期歌詞は「スクロール」と「キネティック」を切り替えられます。表示のずれは曲ごとに0.1秒ずつ、`Shift` を押しながらなら0.5秒ずつ調整できます。
- **サビへの移動** · 繰り返しから推定したサビの頭に移動します。曲末や区間リピートの終点までにサビがない場合は、そこまでにあるドロップの頭を使います。波形は表示区間ごとの音のエネルギーを集計して、持続音と一瞬の強い音の差を表します。
- **波形と粒子** · ジャケットは静止したまま、周囲の光の粒が曲に合わせて動きます。設定で「ダイナミック」「さりげなく」「オフ」から選べます。デスクトップ版では `Ctrl+K` で「粒子」を検索して切り替えられます。
- **再生キュー** · 曲番号を選んでその位置から再生できます。同じ曲が複数回あっても順番を保ちます。スクロールした後は、見出しの曲数表示を押すと現在の曲に戻れます。
- **Music 再生** · `rytm-innertube` による YouTube Music ネイティブ歌詞（`MPLYt`）、切替可能な Official MV（公式 MV）再生、SponsorBlock セグメントの自動スキップ。
- **Discovery Lab** · `Unheard Radar`、`New Artists Only`、`Taste Bridge`、8 種のムードピル、ワンクリックの **Dive Into Unknown**。
- **Popular Mixes** · 未聴率バッジとフィードキャッシュ（TTL 60s）。
- **Explore & Global Charts** · `Top Tracks`、急上昇 MV、ジャンル。
- **ホームとライブラリ** · この端末で聴いた曲をもとに、聴き返す曲や好みに近い曲がホームに並びます。ライブラリでは「端末」と「YT Music」を切り替えられます。
- **アーティストとアルバム** · 音楽の検索結果や曲のそばに出る名前から開けます。アーティストの人気曲や作品を探せます。アルバムは再生、シャッフル、キューへの追加、プレイリストへの保存ができます。
- **曲のメニュー** · 曲を右クリックするか「…」を押します。次に再生したり、キューやプレイリストに追加したりできます。その曲のラジオを始める、高評価を付ける、アーティストやアルバムを開く、リンクをコピーする操作もここから選べます。
- **YouTube Music 公式ログイン** · 独立した `--auth-window` サインイン用サブプロセスで `accounts.google.com` から `music.youtube.com` にサインイン。Google `AccountChooser` でアカウントを切替。
- **セッションとライブラリ** · Windows DPAPI（プロセス間ロック保護付き）で `session.dpapi` を暗号化保存。`SAPISIDHASH` でクラウドライブラリ（**Liked**、**Playlists**、**History**）を取得し、いいねを双方向同期。
- **Premium 判定** · `is_premium` で判定し、未ログイン時や非 Premium アカウントでは Premium 限定・再生不可の項目を自動除外。
- **Cookie の分離** · YouTube Music の Cookie は暗号化セッションストア内に分離して保持し、外部ブラウザの Cookie にはアクセスしません。

### ネイティブ GPU UI・テーマ・キャッシュ・Windows 連携

- **ネイティブ GPU デスクトップ UI** · `rytm-gpui`（`gpui-fast` + `gpui-component`）により DirectX 11 / Metal / Vulkan でネイティブ描画し、`libmpv` / `ffmpeg` の 4K Cinema エンジンと連携。WebView フォールバックには `--legacy-webview`、ブラウザ配信には `--web` を使用可能。

- **20 種のテーマ** · 既定の `studio-noir` から `kyoto-washi`、`aurora-glass` まで、テーマを選んで色を調整できます。
- **ガラスモード** · テーマメニューか設定で、クリアガラスとダークガラスを選べます。オフにすると元の配色に戻ります。背景の光はアプリ内で描画し、OS の「視覚効果」でアニメーションを無効にすると動きを止めます。
- **外観設定** · `ui_density` は `compact`、`standard`、`comfortable` の 3 段階。旧テーマ ID は自動移行し、`album_art_adaptive_tint` は既定でオフ。
- **カスタムと壁紙** · 端末の画像を選ぶか、画像の URL を入力して壁紙にできます。
- **壁紙の調整** · ぼかし、パネル不透明度、16 進カラーの上書き、カスタム CSS、JSON の入出力に対応。
- **オフラインキャッシュ** · SQLite WAL と LRU でストリームとアートワークをキャッシュ。
- **コマンドパレット** · `Ctrl+K` または `/` で開き、URL の指定時刻から再生したり、キュー、リピート、アカウント、テーマを操作したりできます。
- **Windows GUI** · `UltraFastYT.exe` に 256px を含むマルチ解像度の `ultrafastyt.ico` を内蔵。リリース版は `windows_subsystem = "windows"` により GUI 起動時のコンソール表示を抑えます。
- **コンソール接続** · `--help`、`--version`、`--web`、`--print-url` や `play`、`pause`、`next`、`prev`、`status`、`search`、`yt` などの実行時は親コンソールに接続。`rytm.cmd` / `ryt.cmd` からも実行可能。
- **単一インスタンス** · 再起動操作で既存のウィンドウを前面に表示。`--web` サーバーは並行して起動できます。
- **デスクトップ操作** · SMTC メディアコントロール、システムトレイ、グローバルホットキー、Discord RPC、360x112 ミニプレイヤー。
- **トレイ休止** · トレイに格納すると、音楽を再生したまま画面のキャッシュを解放できます。
- **初回起動** · デスクトップ版は設定画面を挟まずに開きます。ホームのカードで音の設定を確認できます。ほかのアプリの音を止める排他出力は、確認してから有効にします。
- **ログ** · 最近のログは `logs/ultrafastyt.log` とその過去分に保存します。設定の「更新とサポート」からログの場所を開けます。

### AI Copilot（`Ctrl+J`）と MCP サーバー

- **選ぶだけで始める** · `Ctrl+J` またはタイトルバーの **AI Copilot** から「サンプル」を開きます。音質・選曲・再生・記録・発見・動画の 6 分野から選ぶか、キーワードで探せます。
- **曲に合わせる** · デスクトップ版で曲を数秒再生し、「この曲に合わせてEQを調整」を選びます。補正前の音を解析した 10 バンドの候補を、20 秒試聴するか、その曲だけに適用できます。「全曲に適用して保存」は全体の設定を変更します。
- **選曲と相談** · 「25分の集中ミックス」は端末内で曲を並べて候補を表示します。「AI に依頼」の例はそのまま送るか、文面を編集できます。回答を選んで追加質問もできます。[一覧と使い方](docs/COPILOT.md)

| プロバイダー | 接続方法 |
| --- | --- |
| Codex CLI（`codex_cli`） | 「接続と MCP」で自動選択か GPT-6.3 Astra などのモデルを指定。使えるモデルは接続先のアカウントに依存します |
| OpenRouter（`openrouter`） | ブラウザでワンクリック OAuth PKCE。Client ID の設定は不要で、API キーの手動入力にも対応 |
| ローカル Ollama（`ollama`） | `http://127.0.0.1:11434/v1` で完全オフライン・無料実行。`GET /api/ai/ollama/models` で導入済みモデルを自動検出 |
| OpenAI（`openai_api`） | 公式 API キーを Windows DPAPI で暗号化し、`ai-secrets.dpapi` に保存 |
| OpenAI 互換（`custom_openai_compatible`） | LM Studio、`llama.cpp` サーバー、vLLM などの互換エンドポイントに接続 |

- **接続テスト** · `POST /api/ai/test` で設定済みのプロバイダーを確認。
- **OAuth** · OS CSPRNG、SHA-256 `S256` PKCE、CSRF 対策の `state`、一時的な `127.0.0.1` の `/callback` リスナーを使用。
- **認証情報** · Windows DPAPI で `ai-secrets.dpapi` を暗号化。既存設定との互換性を保ち、設定画面では旧式のキー入力欄を非表示にします。外部 CLI やブラウザの認証キャッシュにはアクセスしません。

#### MCP の接続方法

Claude Desktop、Cursor、VS Code、Codex CLI から接続できます。UltraFastYT 内での AI プロバイダーのキー設定は不要です。

- **stdio** · `UltraFastYT.exe mcp` / `rytm mcp` で改行区切りの JSON-RPC 2.0 を使用。MCP プロトコルは `2025-03-26` と `2024-11-05` に対応。
- **インスタンス検出** · stdio は既定で `instance.json` を参照。`--url` と `--token` で接続先を明示できます。
- **HTTP** · `POST /mcp` の JSON-RPC を `X-Rytm-Token` または `?token=` で認証。
- **CLI の自動化** · `mcp`、`ai`、`playlist`、`queue`、`axis`、`ui` などにグローバルフラグ `--json` を指定できます。

#### 21 種の MCP ツール

| 分野 | ツール |
| --- | --- |
| 再生とキュー | `get_player_state`、`control_playback`、`play_music`、`enqueue_tracks` |
| 検索と楽曲発掘 | `search_music`、`search_youtube`、`play_youtube_video`、`get_charts`、`get_lyrics` |
| プレイリスト | `list_playlists`、`propose_playlist`、`create_playlist`、`add_to_playlist`、`remove_from_playlist`、`delete_playlist` |
| 設定 | `set_eq`、`set_theme` |
| UI と AI | `ui_snapshot`、`ui_act`、`copilot_action`、`run_ai_task` |

`mcp --no-ui-tools` では 19 ツール・3 リソースを利用できます。`copilot_action` は端末内の操作 ID を 1 つ受け取ります。EQ の保存やプレイリストの承認は画面で行います。

- `enqueue_tracks` は複数の曲を 1 回でキューに追加します。
- `play_music` に `append_queue: true` を指定すると、再生中の曲を切り替えずに指定曲をキューに追加できます。
- **4 種の MCP リソース** · `ultrafastyt://state`、`ultrafastyt://queue`、`ultrafastyt://playlists`、`ultrafastyt://ui/tree`。

#### MCP クライアントの設定

**Claude Desktop / Cursor（`mcpServers`）**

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

**VS Code（`.vscode/mcp.json`）**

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

## インストールとアンインストール

### Windows

**GitHub から Early Alpha をインストール**

```powershell
& ([scriptblock]::Create((irm 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.ps1'))) -Version v0.2.5
```

Music 専用版をインストールする場合は `-MusicOnly` を指定します。

```powershell
& ([scriptblock]::Create((irm 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.ps1'))) -MusicOnly
```

`install.ps1` は既定で現在のユーザーの `Run` レジストリキーに登録し、Windows サインイン時に UltraFastYT を起動します。自動起動を無効にするには `-NoStartup` を指定します。既存の UltraFastYT の登録も削除されます。

```powershell
& ([scriptblock]::Create((irm 'https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.ps1'))) -NoStartup
```

**ローカルビルド・ダウンロード済み ZIP・単体実行ファイルからインストール**

```powershell
.\install.ps1 -Local
.\install.ps1 -Archive .\UltraFastYT-v0.2.5-windows-x86_64.zip
.\UltraFastYT.exe install
```

- `-Local` は `target\release` を使用。別のビルドフォルダーは `-SourceDir <DIR>` で指定できます。
- その他のオプションは `-Version`、`-InstallDir`、`-NoPath`、`-NoDesktop`。
- リリースの ZIP は `SHA256SUMS.txt` で検証します。
- Windows で更新が失敗すると、インストーラーは以前のファイルの復元を試みます。登録に失敗したときは、再実行前に PATH、ショートカット、レジストリを確認してください。復元が不完全なときは、エラーに表示された場所のバックアップを保管してください。

**アンインストール**

- Windows の「インストールされているアプリ」から **UltraFastYT** を削除するか、`%LOCALAPPDATA%\RustYouTubeMusic\uninstall.ps1` を実行します。
- インストール先を変更した場合は、`uninstall.ps1` に `-InstallDir <DIR>` を渡してください。
- 設定とライブラリは保持されます。

```powershell
& "$env:LOCALAPPDATA\RustYouTubeMusic\uninstall.ps1"
```

### macOS / Linux

**GitHub から Early Alpha をインストール**

```sh
curl -fsSL https://raw.githubusercontent.com/yebisu0529-ship-it/UltraFastYT/main/install.sh | bash -s -- --version v0.2.5
```

**ローカルビルド・ダウンロード済みアーカイブからインストール**

```sh
bash install.sh --local
bash install.sh --archive ./UltraFastYT-v0.2.5-x86_64-unknown-linux-gnu.tar.gz
```

- `--local` はリポジトリの `target/release` を使用。ビルド先や展開済みパッケージは `--local DIR` で指定できます。
- OS と CPU に合うアーカイブを選んでください。ダウンロードしたファイルは `SHA256SUMS.txt` で検証します。
- Linux では glibc 2.35 以降が必要です（Ubuntu 22.04 や Debian 12 以降）。`ldd` がある場合は、実行ファイルの交換前に必要な glibc の版を確認し、不足している共有ライブラリも知らせます。`ldd` がない場合は両方の検査を省略します。Debian / Ubuntu では、たいてい `sudo apt install libwebkit2gtk-4.1-0 libxkbcommon-x11-0` でそろいます。トレイアイコンには `libayatana-appindicator3-1` も必要です。
- その他のオプションは `--version`、`--install-dir`、`--musiconly`、`--no-startup`、`--no-path`。
- macOS は `~/Applications`、Linux はアプリケーションメニューから起動できます。CLI の起動用スクリプトは既定で `~/.local/bin` に入ります（`rytm` と、両軸版の `ryt`）。

**アンインストール**

```sh
bash "${XDG_DATA_HOME:-$HOME/.local/share}/ultrafastyt/uninstall.sh"
```

- `--install-dir` で場所を指定した場合は、`bash <DIR>/uninstall.sh` を実行するか、`bash install.sh --uninstall --install-dir <DIR>` に同じ場所を渡してください。
- 設定とライブラリは保持されます。

### アプリと CLI からの自己更新

**設定 > アップデート確認**を開くか、タイトルバーの更新バッジをクリックします。アプリは GitHub Releases で更新を確認し、取得したアーカイブの SHA-256 チェックサムを `SHA256SUMS.txt` と照合します。検証に成功すると、実行ファイルを安全に差し替えて自動で再起動します。設定とライブラリは保持されます。

既定では、プレリリースも更新対象に含まれます。設定から変更できます。

ターミナルでは、1 行目で更新の有無を確認し、2 行目で利用可能な更新を適用します。

```sh
rytm update --check
rytm update
```

## ビルド

どの OS でも Rust の安定版を使用します。

- **Windows 10/11** · MSVC ツールチェーンを導入します（Windows 11 標準の WebView2 ランタイムは `--auth-window` と `--legacy-webview` で利用）。
- **Debian / Ubuntu** · デスクトップ・Vulkan/Wayland/X11・音声の開発用ライブラリをインストールします。

```sh
sudo apt-get install pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev libasound2-dev libdbus-1-dev libxkbcommon-dev libxkbcommon-x11-dev libfontconfig1-dev libxcb1-dev libxcb-shape0-dev libxcb-xfixes0-dev libwayland-dev libvulkan-dev
```

```sh
cargo build --release --workspace
cargo build --release --no-default-features --features desktop -p rytm-app --bin UltraFastYT
```

1 行目は Music と YouTube の両方、2 行目は Music 単体をビルドします。

## CLI コマンド

`UltraFastYT`、`rytm`、`ryt` は同じ CLI フラグを使います。`ryt` は既定で YouTube 軸を開きます。

| コマンド | 内容 |
| --- | --- |
| `UltraFastYT` / `rytm` | Music アプリを開く |
| `rytm --youtube` | YouTube シネマ軸を開く |
| `rytm --mini` | 360x112 ミニプレイヤーを開く |
| `rytm --web [--port <PORT>]` | ヘッドレス Web UI を提供（`--port <PORT>` 既定値は `0`） |
| `rytm --legacy-webview` | レガシーの WebView2 / WebKit シェルで起動 |
| `rytm play [QUERY_OR_URL]` | 再生再開、または検索語・URL を再生 |
| `rytm pause` | 再生を一時停止 |
| `rytm next` | 次の曲へ |
| `rytm prev` | 前の曲へ |
| `rytm status` | 再生状態を表示 |
| `rytm update [--check]` | 更新を適用。更新の有無を確認するには `--check` を指定 |
| `rytm search <QUERY>` | 起動中インスタンス経由で YouTube Music を検索 |
| `rytm yt [QUERY_OR_URL]` | YouTube 軸へ切替（検索語を指定可能） |
| `rytm mcp [--url <URL>] [--token <TOKEN>]` | MCP stdio JSON-RPC 2.0 サーバーを起動 |
| `rytm ai --samples --lang ja` | 日本語でサンプルと ID を表示（アプリの起動不要） |
| `rytm ai --sample focus_25` | 25 分以内の選曲案を作成 |
| `rytm ai <PROMPT>...` | 内蔵 AI アシスタントで自然言語タスクを実行 |
| `ryt [QUERY_OR_URL]` | YouTube シネマを開きます。動画の URL、または引用符で囲んだ検索語を指定すると再生できます。 |

<details>
<summary>CLI の詳細と自動化</summary>

| コマンド | 内容 |
| --- | --- |
| `rytm --axis <music\|youtube>` | 起動軸を明示指定 (`music` または `youtube`) |
| `rytm --portable` | バイナリ隣の `rytm-portable` に設定・DB・キャッシュを保存 |
| `rytm --no-tray` | システムトレイのアイコンを無効化 |
| `rytm --print-url` | 認証済みローカル URL (`http://127.0.0.1:<port>/?token=<token>`) を出力 |
| `rytm --json <SUBCOMMAND>` | CLI サブコマンドの出力を機械可読な JSON で出力（グローバルフラグ） |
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
| `rytm ui type [--ref <N>] [--selector <CSS>] <TEXT> [--submit]` | 入力欄へ入力。`--submit` で送信（Web 表示のみ） |
| `rytm ui select [--ref <N>] [--selector <CSS>] <VALUE>` | `<select>` の選択肢を選ぶ（Web 表示のみ） |
| `rytm ui scroll [--delta-y <PX>] [--selector <CSS>]` | 表示中の画面や指定した領域をスクロール（Web 表示のみ） |
| `rytm ui navigate [--view <VIEW>] [--axis <music\|youtube>]` | UI ビュー遷移および/または軸の切替 |

</details>

## キーボードショートカット

macOSのネイティブ版では、コマンドパレット、Copilot、キュー内検索、ガラス切替、トーク翻訳、時刻付きリンクのコピーで `Ctrl` の代わりに `Cmd` も使えます。Web版の音楽画面では `F` で全画面表示、`Shift+F` でミニプレイヤーを切り替えます。

| キー | 操作 |
| --- | --- |
| `Space` | 再生 / 一時停止（YouTube 軸ではシネマ操作） |
| `Ctrl+K` または `/` | コマンドパレット |
| `Ctrl+F` | 再生キュー内を検索 |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | 検索の絞り込みを次へ / 前へ（ネイティブ版） |
| `Alt+←` / `Alt+→`、マウスの戻る・進むボタン | 前・次のページ（ネイティブ版）。macOS では `Cmd+[` / `Cmd+]` も使えます。 |
| `Shift+P` / `Shift+N` | 音楽では前の曲 / 次の曲、シネマでは前の動画 / 次の動画 |
| `←` / `→` | 戻る / 進む。シネマ（両版）とネイティブ版の音楽では5秒、Web版の音楽では10秒 |
| `Ctrl+←` / `Ctrl+→` | 前のチャプター / 次のチャプター（シネマ）。macOSでは `Option+←` / `Option+→` を使います。 |
| `Ctrl+Shift+G` | ネイティブ版でガラスモードを切り替える（標準 → クリアガラス → ダークガラス）。macOSでは `Cmd+Shift+G` も使えます。 |
| `Ctrl+Shift+C` | 現在の再生位置のリンクをコピー |
| `Ctrl+J` / `Cmd+J` | AI Copilot のドロワーを開閉 |
| `M` | ミュート |
| `Shift+M` | 動画の続きを音楽で聴く |
| `V` | 配信曲を動画で開く、またはシネマへ移動 |
| `L` | Lyrics Stage (Music) / 10秒進む (シネマ) |
| `Shift+L` | この動画をリピート（シネマ） |
| `Ctrl+Shift+L` | トーク翻訳を切り替える（シネマ） |
| `E` | EQ Studio (Music) |
| `Q` | 再生キューを開く・閉じる |
| `J` / `K` | 10秒戻る / 再生・一時停止（シネマ） |
| `F` | 全画面表示を切り替え |
| `Esc` | 手前のパネルを閉じる、または全画面・シアター・集中モードを終了 |
| `T` / `C` / `0-9` | シアター / 字幕 / 動画の0〜90％の位置へ移動 |
| `Ctrl+Alt+Space` | グローバル再生 / 一時停止 |
| `Ctrl+Alt+Left` | グローバルで前の曲 |
| `Ctrl+Alt+Right` | グローバルで次の曲 |
| `Ctrl+Alt+M` | グローバルでミニプレイヤー |
| `?` | ヘルプオーバーレイ |

## アーキテクチャ

```mermaid
flowchart LR
    UI["UltraFastYT Native UI<br>rytm-gpui (GPUI · DX11/Metal/Vulkan)"] <--> SRV["rytm-server<br>Axum + WS"]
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
- `rytm-win`: SMTC、トレイ、DWM、DPAPI セッション保存、グローバルホットキー。
- `rytm-gpui`: ネイティブ GPU デスクトップシェル (`gpui-fast` + `gpui-component`)、2 層構成のネイティブ 4K Cinema エンジン (`libmpv` + `ffmpeg`)。
- `rytm-app`: デスクトップホスト（ネイティブ GPUI 既定、`--legacy-webview` フォールバック、`--auth-window` ログイン用サブプロセス）、`LiveBackend`、AI Copilot のツール実行ループ (`ai_agent`)、MCP JSON-RPC 2.0 サーバー (`mcp`)、CLI (`cli`)。

CLI と IPC の詳細は [docs/API_CONTRACT.md](docs/API_CONTRACT.md) を参照してください。

画面のレイアウトの決まりは [docs/LAYOUT.md](docs/LAYOUT.md)(英語)にあります。

## パッケージングとリリース

Windows では `scripts/package.ps1`、macOS と Linux では `bash scripts/package-unix.sh` を使います。アーカイブと `SHA256SUMS.txt` は `dist/` に出力されます。Music 単体版は `-MusicOnly` または `--musiconly` を指定します。

`v*` タグを push すると、Windows x64、macOS の Apple silicon と Intel、Linux x64 向けに両軸版と Music 単体版をビルドします。リリースにはアーカイブ、統合したチェックサム、単体のインストール用スクリプトが公開されます。

## コントリビューター

[@MaryCache](https://github.com/MaryCache) さんが[ネイティブプレイヤー](https://github.com/yebisu0529-ship-it/UltraFastYT/issues/1)、[音声エンジンとストレージ](https://github.com/yebisu0529-ship-it/UltraFastYT/issues/2)、[Web UIとドキュメント](https://github.com/yebisu0529-ship-it/UltraFastYT/issues/3)をレビューし、再生や同期、操作性の問題を報告してくれました。

## ライセンス・著作権・商標・非公式クライアントについて

Copyright © 2026-2027 Studio Yebisu / Yebisu (yebisu0529-ship-it) and UltraFastYT Contributors · ソースコードは GNU General Public License v3.0 のみ (`GPL-3.0-only`) で公開しています。詳細は [LICENSE](LICENSE) を参照してください。

`UltraFastYT` と `Studio Yebisu` の名称、ロゴ、アプリアイコンは Studio Yebisu のブランド表示です。`GPL-3.0-only` はソフトウェアに対する著作権上の許諾 (GPL-3.0 に従った無改変での再配布を含む) を与えるものであり、適用法で認められる範囲を超えて改変フォークを公式の `UltraFastYT` または `Studio Yebisu` 製品として配布・表示する商標権を許諾するものではありません。

UltraFastYT は独立して開発されている非公式クライアントです。YouTube、YouTube Music、Google LLC との提携関係はありません。
