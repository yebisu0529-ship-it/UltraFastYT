# AI Copilot

[日本語](#サンプルから始める) · [English](#start-with-a-sample) · [全項目とコマンド名 / Sample IDs](#sample-ids)

## サンプルから始める

`Ctrl+J` で Copilot を開き、**サンプル**を選びます。日英の名前やキーワードで検索できます。チャット中でもこのタブに戻れます。

- **端末内**の44項目はAI接続なしで使えます。再生を変える項目は選んだ時点で実行します。音質やプレイリストの候補は内容を確認してから適用できます。
- **AIに依頼**する24項目は設定した接続先に質問を送ります。「編集」で文面を変えてから送ることもできます。動画関連の項目はYouTube機能を有効にして使います。

### まず試すなら

| やりたいこと | 選ぶ項目と操作 |
| --- | --- |
| 歌声が楽器に埋もれる | 曲を再生して「この曲に合わせてEQを調整」（音質一覧では「この曲に合わせる」）を選び、20秒間試聴します。歌声をもう少し強調したい場合は「歌声を近くに」も試せます。 |
| 補正の理由を知る | 「この曲の補正理由を聞く」で、補正量の大きい帯域をAIに解説してもらえます。 |
| 25分だけ集中する | 「25分の集中ミックス」で選曲を確認し、必要なら候補から曲を外します。「保存して再生」はキューを置き換えます。今の曲を止めずに続けたいときは「キューに追加」を選びます。 |
| 聞き逃した部分を練習する | 「直前の10秒をリピート」→「0.85倍で聴く」。終わったら「ループを解除」→「等速に戻す」。 |
| 今の順番を残す | 「重複なしのキューを作る」→「コピーを保存」。同じ曲は最初の1件だけ残します。先頭50曲をプレビューし、全件を端末に保存します。元のキューと再生位置は変わりません。 |
| 動画を探して観る | 「急上昇の音楽動画」を選び、回答の下に並ぶ候補を確認します。観たい動画を選ぶと再生が始まります。 |
| もう少し掘り下げる | AIの回答にある「この回答に質問」を押します。選んだ回答の先頭1,800文字までを新しい質問に添えます。引用を外すには入力欄の上の引用を閉じます。 |

### EQの聴き比べ

EQ画面の**この曲に合わせる**で「バランス」「歌声」「低音」「温かみ」「抜け」「やわらかい高音」「自分の好み」から選びます。どれも曲ごとの原音を測ります。「自分の好み」は保存済みのEQカーブの傾向を足し、低音ブーストも維持します。カーブがフラットでブーストが0なら、測定結果だけを使います。選んだ時点では音は変わりません。

デスクトップのネイティブ再生で、無音以外の音が3秒以上たまると原音から10帯域の補正案を作れます。冒頭に無音があるときは少し進めて再試行してください。解析対象はデコードした音の最長約10分です。マイクは使いません。調整幅は各帯域で最大±3 dBです。曲の一部分からの推定なので、気に入った音を選んでください。

- **試聴**は20秒で元に戻ります。途中で戻して比較できます。
- **この曲だけ**は曲や動画の切り替え、停止で終了します。
- 曲が変わると、前の曲を解析して作った提案は使えなくなります。元のカードで**今の曲を解析**を選ぶと、新しい曲で測り直せます。
- **全曲に適用して保存**は今後の再生にも反映します。保存後にほかのEQ変更をするまでは、直前の保存を取り消せます。
- 試聴・適用時はEQ、リミッター、自動ヘッドルームが有効になり、Pure Directが外れます。低音ブーストを残すのは「自分の好み」だけです。ブラウザ再生では「音の好みから選ぶ」に7つの音色が並びます。保存前にカーブを確認できます。Web Audio対応ブラウザでは音楽の再生に10バンドEQ、80 Hzの低音ブースト、自動ヘッドルームが効きます。フラットで低音ブーストが0のとき、EQをオフにしたとき、Pure Directのときは補正を通しません。原音解析、20秒試聴、リミッターなどの音響処理はネイティブ再生で使えます。

### AIを使うとき

デスクトップ版は「接続と MCP」、Web版は「AI接続」で接続先を選びます。どちらも Codex CLI、OpenAI OAuth、OpenAI API、OpenRouter、Gemini、Anthropic、Ollama、OpenAI 互換のカスタム接続に対応します。Codex CLIは「自動」でCLIの既定モデルを使用します。アカウントで利用できる場合は **GPT-6.3 Astra** を選び、保存すると切り替わります。

組み込みの質問では必要な情報だけを用意します。たとえば、音質の相談には帯域の数値、歌詞の解説には取得できた歌詞本文の一部または全部、週間の振り返りには集計結果を渡します。クラウドのAIを選ぶと、その情報と質問が接続先に送られます。編集した文面と追加質問は自由入力として扱われます。チャット経由でタイマー、ループ、速度のサンプルを提案されたら、カードの「適用」を押すまで再生は変わりません。

操作が拒否された場合は、原因を確認してから同じカードで再試行できます。通信が途切れて結果を確認できない場合は、自動で再実行しません。二重に適用しないよう、まず現在の再生状態を確認してください。

## Start with a sample

Open **AI Copilot** with `Ctrl+J` and select **Samples**. Search by name or browse the six categories. The gallery stays available after you start chatting.

- **44 on-device actions** work without an AI connection. Selecting a timer, speed or loop applies it immediately. Selecting an EQ or mix opens a draft.
- **24 AI prompts** use the provider you configure. Select one to send it or use *Edit* to change the wording first. Enable the YouTube option for video features.

### Four ways to try it

1. **Compare EQs.** During native playback, open EQ and select *Balance*, *Vocals*, *Bass*, *Warmth*, *Air*, *Softer highs* or *My EQ* under *Match this track* after at least three seconds of audible material. *My EQ* adapts your saved curve to the recording and retains your saved bass boost. If the saved curve is flat with no bass boost, it uses the measured balance alone. Selecting a suggestion leaves playback unchanged. Try a 20-second preview, apply it to this track only, or save it for all tracks. Undo is available for the last unchanged save. The analyzer uses decoded audio before your volume and EQ, up to about ten minutes. It suggests changes of at most 3 dB per band. No microphone is involved. Auditioning and applying use the limiter and automatic headroom and bypass Pure Direct. Only *My EQ* retains the bass boost. During browser playback, *Explore EQ profiles* lets you review seven preset curves before saving. Web Audio applies the 10-band EQ, 80 Hz bass shelf and automatic headroom to browser music playback. A flat curve with zero bass boost, EQ off and Pure Direct each bypass the filters. Track analysis, timed previews and effects such as the true-peak limiter require native playback.
2. **Make a mix.** Try `focus_25` to stay within 25 minutes of known track lengths. Remove individual tracks from the draft. *Save & play* replaces your music queue. *Save only* leaves playback alone. *Add to queue* appends the tracks without saving. *Queue without repeats* previews up to 50 tracks and saves a full local copy in order, keeping the first occurrence of each track. If the queue changes, request a new copy.
3. **Practice a phrase.** Choose `loop_last_10` and `rate_slow`, then `loop_off` and `rate_normal` when you finish. A timer, speed or loop suggested through the Copilot action tool waits for you to select *Apply*.
4. **Watch a video.** Choose *Trending music videos* and select a result below the answer to start playback. Copilot shows up to six choices from the player's search or chart results. The model can rank those choices, but it cannot add a play button for a made-up ID.

When the track changes, suggestions measured from the previous track expire. On the original card, select *Analyze the current track* to get a fresh measurement.

### AI and your data

Open **Connection & MCP** on desktop or the AI connection tab on the web. Both offer Codex CLI, OpenAI OAuth, OpenAI API, OpenRouter, Gemini, Anthropic, Ollama and a custom OpenAI-compatible endpoint. With Codex CLI, *Auto* uses the CLI default. If available on your account, select **GPT-6.3 Astra** and save. A built-in question supplies relevant readings to the configured provider. Depending on the question, this can include song details, up to 8 KiB of retrieved lyrics, EQ measurements or listening summaries. Edited prompts and follow-ups use the general assistant. *Ask a follow-up* includes up to 1,800 characters of the selected answer. Close the quote to send a new question on its own.

If the player rejects a playback action, you can retry it from the same card. If the connection drops before the result arrives, check playback before trying again. Copilot does not repeat the action automatically.

## CLI

一覧はアプリを起動せずに取得できます。ほかの操作には起動中のプレイヤーを使います。下の例は実行ファイルのあるフォルダーでPowerShellから実行します。

Listing samples works offline without a running player. For actions, start the player first. Run these examples in PowerShell from the directory containing the executable.

```powershell
.\UltraFastYT.exe ai --samples --lang ja
.\UltraFastYT.exe --json ai --samples --lang en
.\UltraFastYT.exe ai --sample queue_report --lang ja
.\UltraFastYT.exe ai --sample focus_25 --lang en
```

ネイティブ再生中に20秒だけ試聴する例です。An audition needs native playback. It restores the previous EQ automatically.

```powershell
$draft = .\UltraFastYT.exe --json ai --sample eq_balance --lang ja | ConvertFrom-Json
if ($draft.eq.id) {
    .\UltraFastYT.exe ai --eq preview --offer $draft.eq.id
}
```

`--eq` supports `preview`, `track`, `restore`, `save` and `undo`. Offer IDs are temporary. See the [HTTP and MCP contract](API_CONTRACT.md) for application integrations.

### ローカルでの検証 / Local testing

リポジトリのルートで次のテストを実行できます。標準のテストは、端末内の模擬APIでチャット、検索、候補の選択、接続エラーを再現します。

From the repository root, run the following tests against loopback fixtures. They require no AI account or running player.

```powershell
cargo test --offline -p rytm-app --lib -- ai_agent:: mcp:: copilot
cargo test --offline -p rytm-audio --lib eq_advice
cargo test --offline -p rytm-services --lib ai::
cargo test --offline -p rytm-gpui --lib copilot
node --test scripts/ui-tests/ai-agent.test.js
```

任意で、起動済みのローカルモデルに日本語の検索サンプルを順に送れます。ポートとモデル名は自分の環境に合わせてください。曲・動画・再生履歴はテスト用のデータです。

To try all 16 Japanese discovery prompts against a running local OpenAI-compatible server, set its port and model ID. This optional test uses a synthetic catalog and a test player. It calls the model at `127.0.0.1` and requires a tool-capable model.

```powershell
$env:RYTM_TEST_AI_PORT = '8080'
$env:RYTM_TEST_AI_MODEL = 'qwen4-35b-a3b'
cargo test --offline -p rytm-app --no-default-features --features rustyoutube --lib local_model_with_synthetic_catalog -- --ignored --nocapture
```

## Sample IDs

コマンドでは左端のIDを `ai --sample` に渡します。Use the first column as the argument to `ai --sample`.

### 音質 / Sound

| ID | 日本語 | English | 実行 / Mode |
| --- | --- | --- | --- |
| `eq_balance` | この曲に合わせる | Match this track | 端末内 / Device |
| `eq_match_vocal` | この曲の歌声を聴きやすく | Clearer vocals for this track | 端末内 / Device |
| `eq_match_sub` | この曲の低音に深みを | Deeper bass for this track | 端末内 / Device |
| `eq_match_warm` | この曲の響きを温かく | More warmth for this track | 端末内 / Device |
| `eq_match_air` | この曲の高音に抜けを | More air for this track | 端末内 / Device |
| `eq_match_soft` | この曲の高音をやわらかく | Softer highs for this track | 端末内 / Device |
| `eq_match_personal` | この曲を自分の好みに | My EQ for this track | 端末内 / Device |
| `eq_vocal` | 歌声を近くに | Bring vocals forward | 端末内 / Device |
| `eq_warm` | 温かい音に | Warm up the mix | 端末内 / Device |
| `eq_sub` | 低音に弾みを | Feel the bass | 端末内 / Device |
| `eq_soft` | 高音の刺さりを抑える | Tame sharp highs | 端末内 / Device |
| `eq_air` | 音の広がりを出す | Add a little air | 端末内 / Device |
| `eq_night` | 夜の小さな音で | Late-night listening | 端末内 / Device |
| `eq_speech` | 動画の会話をくっきり | Clearer dialogue | 端末内 / Device |
| `eq_flat` | フラットと聴き比べる | Compare with flat | 端末内 / Device |
| `ask_sound` | 今のEQを読み解く | Explain this EQ | AI |
| `ask_match` | この曲の補正理由を聞く | Why this curve? | AI |
| `ask_mixdown` | 音が小さい原因を探す | Why is it quiet? | AI |

### 選曲 / Mixes

| ID | 日本語 | English | 実行 / Mode |
| --- | --- | --- | --- |
| `focus_25` | 25分の集中ミックス | 25-minute focus mix | 端末内 / Device |
| `rediscover` | 久しぶりのお気に入り | Old favorites | 端末内 / Device |
| `variety` | いろんな歌手を交互に | A different artist each time | 端末内 / Device |
| `queue_unique` | 重複なしのキューを作る | Queue without repeats | 端末内 / Device |
| `artist_mix` | 今のアーティスト特集 | More by this artist | 端末内 / Device |
| `album_mix` | 同じアルバムから | From this album | 端末内 / Device |
| `short_mix` | 3分以内の曲で | Three minutes or less | 端末内 / Device |
| `long_mix` | 5分以上の曲で | Five minutes or more | 端末内 / Device |
| `night_drive` | 深夜のドライブ | Night drive | AI |
| `slow_morning` | 朝のコーヒーに | Slow morning | AI |
| `focus_piano` | 読書のためのピアノ | Piano for reading | AI |
| `training` | 運動のペースに合わせる | A workout arc | AI |
| `same_scene` | 今の曲からジャズへ | From this song to jazz | AI |

### 再生 / Playback

| ID | 日本語 | English | 実行 / Mode |
| --- | --- | --- | --- |
| `loop_last_10` | 直前の10秒をリピート | Repeat the last 10s | 端末内 / Device |
| `loop_next_15` | ここから15秒ループ | Loop the next 15s | 端末内 / Device |
| `loop_next_30` | ここから30秒ループ | Loop the next 30s | 端末内 / Device |
| `loop_track` | この曲・動画をリピート | Repeat this track or video | 端末内 / Device |
| `loop_off` | ループを解除 | End loop | 端末内 / Device |
| `rate_slow` | 0.85倍で聴く | Listen at 0.85× | 端末内 / Device |
| `rate_normal` | 等速に戻す | Back to 1× | 端末内 / Device |
| `rate_fast` | 1.25倍で聴く | Listen at 1.25× | 端末内 / Device |
| `sleep_end` | この曲・動画で止める | Stop after this one | 端末内 / Device |
| `sleep_15` | 15分で止める | Stop in 15 minutes | 端末内 / Device |
| `sleep_25` | 25分で止める | Stop in 25 minutes | 端末内 / Device |
| `sleep_45` | 45分で止める | Stop in 45 minutes | 端末内 / Device |
| `sleep_off` | タイマーを解除 | Cancel sleep timer | 端末内 / Device |
| `ask_practice` | 聞き取りの練習を相談 | Plan a listening exercise | AI |

### 記録 / Insights

| ID | 日本語 | English | 実行 / Mode |
| --- | --- | --- | --- |
| `queue_report` | あとどれくらい？ | How long is the queue? | 端末内 / Device |
| `up_next` | この後の曲順 | Coming up | 端末内 / Device |
| `signal_report` | 今の音質を確認 | Check my audio | 端末内 / Device |
| `listening_report` | リスニングの記録 | My listening recap | 端末内 / Device |
| `top_artists` | よく聴くアーティスト | My top artists | 端末内 / Device |
| `top_tracks` | いちばん聴いた曲 | My most played | 端末内 / Device |
| `listening_week` | 最近7日間の聴き方 | My last seven days | 端末内 / Device |
| `timer_status` | いつ止まる？ | When will playback stop? | 端末内 / Device |
| `taste_map` | 好きな音楽の傾向 | Map my taste | AI |
| `week_recap` | 今週を振り返る | Weekly highlights | AI |
| `ask_queue` | キューの偏りをチェック | Check the queue | AI |
| `ask_lyrics` | 歌詞の物語を知る | Read the story | AI |

### 発見 / Discover

| ID | 日本語 | English | 実行 / Mode |
| --- | --- | --- | --- |
| `related` | 今の曲から新しい歌手へ | Three new artists | AI |
| `jp_charts` | 日本のチャートから | Japan chart picks | AI |
| `across_borders` | 日本と韓国の今 | Japan meets Korea | AI |
| `time_machine` | 90年代にタイムスリップ | A trip to the 1990s | AI |
| `versions` | 別バージョンを探す | Find another version | AI |
| `album_intro` | この歌手の入門編 | Meet this artist | AI |

### 動画 / Video

| ID | 日本語 | English | 実行 / Mode |
| --- | --- | --- | --- |
| `official_mv` | 公式MVを探す | Watch the music video | AI |
| `live_session` | ライブ映像を観たい | A live set | AI |
| `learn_song` | 今の曲をピアノで弾く | Learn it on piano | AI |
| `behind_scenes` | 制作の舞台裏 | Behind the recording | AI |
| `video_charts` | 急上昇の音楽動画 | Trending music videos | AI |
