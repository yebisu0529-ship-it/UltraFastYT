use crate::{PlaylistProposal, i18n::Locale};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Sound,
    Mix,
    Playback,
    Insights,
    Discover,
    Video,
}

impl Group {
    pub const ALL: [Self; 6] = [
        Self::Sound,
        Self::Mix,
        Self::Playback,
        Self::Insights,
        Self::Discover,
        Self::Video,
    ];

    pub fn label(self, locale: Locale) -> &'static str {
        localized(
            match self {
                Self::Sound => ("Sound", "音質"),
                Self::Mix => ("Mixes", "選曲"),
                Self::Playback => ("Playback", "再生"),
                Self::Insights => ("Insights", "記録"),
                Self::Discover => ("Discover", "発見"),
                Self::Video => ("Video", "動画"),
            },
            locale,
        )
    }
}

type Pair = (&'static str, &'static str);

fn localized(pair: Pair, locale: Locale) -> &'static str {
    match locale {
        Locale::Ja => pair.1,
        Locale::En => pair.0,
    }
}

#[derive(Debug)]
pub struct Sample {
    pub id: &'static str,
    pub group: Group,
    title: Pair,
    detail: Pair,
    pub prompt: Option<Pair>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct LocalizedSample {
    pub id: &'static str,
    pub group: Group,
    pub title: &'static str,
    pub detail: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<&'static str>,
}

impl Sample {
    pub fn localized(&self, locale: Locale) -> LocalizedSample {
        LocalizedSample {
            id: self.id,
            group: self.group,
            title: localized(self.title, locale),
            detail: localized(self.detail, locale),
            prompt: self.prompt.map(|prompt| localized(prompt, locale)),
        }
    }
}

pub fn sample(id: &str) -> Option<&'static Sample> {
    SAMPLES.iter().find(|item| item.id == id)
}

const fn local(id: &'static str, group: Group, title: Pair, detail: Pair) -> Sample {
    Sample {
        id,
        group,
        title,
        detail,
        prompt: None,
    }
}

const fn ask(id: &'static str, group: Group, title: Pair, prompt: Pair) -> Sample {
    Sample {
        id,
        group,
        title,
        detail: prompt,
        prompt: Some(prompt),
    }
}

pub const SAMPLES: &[Sample] = &[
    local(
        "eq_balance",
        Group::Sound,
        ("Match this track", "この曲に合わせる"),
        (
            "Measure the original sound and suggest a 10-band EQ.",
            "原音を解析して10バンドのEQを提案",
        ),
    ),
    local(
        "eq_match_vocal",
        Group::Sound,
        ("Clearer vocals for this track", "この曲の歌声を聴きやすく"),
        (
            "Measure this track and adjust the bands that bring out the words.",
            "原音を測り、言葉の輪郭が聴き取りやすくなるよう調整",
        ),
    ),
    local(
        "eq_match_sub",
        Group::Sound,
        ("Deeper bass for this track", "この曲の低音に深みを"),
        (
            "Give kick and bass more weight where the recording has room.",
            "原音の低域に余裕があるところでキックやベースに深みを足す",
        ),
    ),
    local(
        "eq_match_warm",
        Group::Sound,
        ("More warmth for this track", "この曲の響きを温かく"),
        (
            "Use the measured balance to give instruments some low-mid body.",
            "原音のバランスに合わせて楽器の中低域の響きに厚みを足す",
        ),
    ),
    local(
        "eq_match_air",
        Group::Sound,
        ("More air for this track", "この曲の高音に抜けを"),
        (
            "Open up high-frequency detail according to the measured balance.",
            "原音のバランスを見ながら高域の抜けを整える",
        ),
    ),
    local(
        "eq_match_soft",
        Group::Sound,
        ("Softer highs for this track", "この曲の高音をやわらかく"),
        (
            "Use the measured balance to soften sharp cymbals and sibilance.",
            "原音のバランスを見ながらシンバルやサ行の鋭さを和らげる",
        ),
    ),
    local(
        "eq_match_personal",
        Group::Sound,
        ("My EQ for this track", "この曲を自分の好みに"),
        (
            "Adapt the tonal shape of your saved EQ to this track.",
            "保存済みEQの音色の傾向を、この曲の原音に合わせて調整",
        ),
    ),
    local(
        "eq_vocal",
        Group::Sound,
        ("Bring vocals forward", "歌声を近くに"),
        (
            "Clear space for voices and the ends of words.",
            "言葉の輪郭を出し、伴奏のこもりを軽くする",
        ),
    ),
    local(
        "eq_warm",
        Group::Sound,
        ("Warm up the mix", "温かい音に"),
        (
            "Add body to piano, strings and guitars.",
            "ピアノや弦の響きに厚みを足す",
        ),
    ),
    local(
        "eq_sub",
        Group::Sound,
        ("Feel the bass", "低音に弾みを"),
        (
            "Lift kick and bass without muddying the mids.",
            "中音を濁らせず、キックとベースに厚みを足す",
        ),
    ),
    local(
        "eq_soft",
        Group::Sound,
        ("Tame sharp highs", "高音の刺さりを抑える"),
        (
            "Soften cymbals and sibilance.",
            "シンバルやサ行の鋭さを和らげる",
        ),
    ),
    local(
        "eq_air",
        Group::Sound,
        ("Add a little air", "音の広がりを出す"),
        (
            "Brighten overtones and room ambience.",
            "倍音や残響の余韻を聴き取りやすくする",
        ),
    ),
    local(
        "eq_night",
        Group::Sound,
        ("Late-night listening", "夜の小さな音で"),
        (
            "Ease deep bass and keep voices clear.",
            "重低音を抑えて声の聞きやすさを保つ",
        ),
    ),
    local(
        "eq_speech",
        Group::Sound,
        ("Clearer dialogue", "動画の会話をくっきり"),
        (
            "Reduce rumble and bring out speech.",
            "低い雑音を抑え、話し声を際立たせる",
        ),
    ),
    local(
        "eq_flat",
        Group::Sound,
        ("Compare with flat", "フラットと聴き比べる"),
        (
            "Set all ten bands to zero for comparison.",
            "10バンドの補正をゼロにして比べる",
        ),
    ),
    ask(
        "ask_sound",
        Group::Sound,
        ("Explain this EQ", "今のEQを読み解く"),
        (
            "Explain my current EQ in plain terms. Check bypass, bass boost, limiter and headroom. Do not change settings.",
            "今のEQを調べて、どんな音になるかをやさしく説明して。バイパス、低音ブースト、リミッター、ヘッドルームを確認して。設定は変えないで。",
        ),
    ),
    ask(
        "ask_match",
        Group::Sound,
        ("Why this curve?", "この曲の補正理由を聞く"),
        (
            "Suggest a 10-band EQ using eq_balance for the current track. Explain the two biggest changes using the measured bands. Leave it for me to audition, and say if no analysis is available.",
            "再生中の原音をeq_balanceで解析し、提案カードを出して。補正幅が大きい2か所の狙いを教えて。試聴と保存は自分でする。解析できない場合はその旨を教えて。",
        ),
    ),
    ask(
        "ask_mixdown",
        Group::Sound,
        ("Why is it quiet?", "音が小さい原因を探す"),
        (
            "Check playback level, mute, loudness, headroom and signal path. Give up to three likely causes of low volume based only on the available readings. Do not raise volume or change settings.",
            "今の音が小さい原因を、音量、ミュート、ラウドネス、ヘッドルーム、信号経路の実測情報から3つまで絞って。勝手に音量や設定を変えないで。",
        ),
    ),
    local(
        "focus_25",
        Group::Mix,
        ("25-minute focus mix", "25分の集中ミックス"),
        (
            "Fit a set of complete tracks into 25 minutes.",
            "25分以内に収まるように曲を選ぶ",
        ),
    ),
    local(
        "rediscover",
        Group::Mix,
        ("Old favorites", "久しぶりのお気に入り"),
        (
            "Revisit likes outside your recent rotation.",
            "高評価から最近聴いていない曲を優先",
        ),
    ),
    local(
        "variety",
        Group::Mix,
        ("A different artist each time", "いろんな歌手を交互に"),
        (
            "Space out tracks by the same artist.",
            "同じ歌手が続きにくい順に並べる",
        ),
    ),
    local(
        "queue_unique",
        Group::Mix,
        ("Queue without repeats", "重複なしのキューを作る"),
        (
            "Save one copy of each track in order. Your queue and playback stay as they are.",
            "同じ曲を1曲にまとめてプレイリストに保存。元のキューと再生位置はそのまま",
        ),
    ),
    local(
        "artist_mix",
        Group::Mix,
        ("More by this artist", "今のアーティスト特集"),
        (
            "Find tracks by the current artist on this device.",
            "この端末から同じ歌手の曲を集める",
        ),
    ),
    local(
        "album_mix",
        Group::Mix,
        ("From this album", "同じアルバムから"),
        (
            "Gather tracks you have from the current album.",
            "今のアルバムから手元にある曲を集める",
        ),
    ),
    local(
        "short_mix",
        Group::Mix,
        ("Three minutes or less", "3分以内の曲で"),
        (
            "A quick mix of short tracks.",
            "すき間時間に聴ける短い曲を集める",
        ),
    ),
    local(
        "long_mix",
        Group::Mix,
        ("Five minutes or more", "5分以上の曲で"),
        (
            "Make room for longer pieces.",
            "じっくり浸れる長めの曲を集める",
        ),
    ),
    ask(
        "night_drive",
        Group::Mix,
        ("Night drive", "深夜のドライブ"),
        (
            "Draft a six-track night drive mix that moves from city pop to synthwave and finishes quietly. Check titles and artists. Wait for approval.",
            "シティポップからシンセウェーブへ移り、静かに終わる夜のドライブ用6曲を探して。曲名と歌手を確かめて、保存前に候補を見せて。",
        ),
    ),
    ask(
        "slow_morning",
        Group::Mix,
        ("Slow morning", "朝のコーヒーに"),
        (
            "Find five relaxed acoustic and jazz tracks for a slow morning. Alternate vocal and instrumental tracks if you can verify them. Present a playlist for approval.",
            "ゆっくりした朝に合うアコースティックとジャズを5曲探して。確認できる範囲で歌ものとインストを交互に並べ、プレイリスト案を見せて。",
        ),
    ),
    ask(
        "focus_piano",
        Group::Mix,
        ("Piano for reading", "読書のためのピアノ"),
        (
            "Build a playlist proposal for quiet reading with six instrumental piano pieces by different artists. Exclude long compilations.",
            "静かな読書に合うピアノのインスト曲を歌手や演奏者が重ならないよう6曲探して。長時間のまとめ動画を除いてプレイリスト案にして。",
        ),
    ),
    ask(
        "training",
        Group::Mix,
        ("A workout arc", "運動のペースに合わせる"),
        (
            "Propose an eight-track workout playlist. Start with an easy warm-up, build energy in the middle and finish with a cooldown. Do not invent BPM values.",
            "ウォーミングアップから徐々に勢いを上げて、最後はクールダウンする運動用の8曲を提案して。未確認のBPMは書かないで。",
        ),
    ),
    ask(
        "same_scene",
        Group::Mix,
        ("From this song to jazz", "今の曲からジャズへ"),
        (
            "Find the current song and propose a five-song bridge from its style to instrumental jazz. Give one transition note. Keep playback as is.",
            "今の曲を起点に、インストジャズまで自然に移る5曲のプレイリストを提案して。つなぎのポイントも1つ教えて。今の再生は続けて。",
        ),
    ),
    local(
        "loop_last_10",
        Group::Playback,
        ("Repeat the last 10s", "直前の10秒をリピート"),
        (
            "Loop the phrase you just heard.",
            "聞き逃したフレーズを繰り返す",
        ),
    ),
    local(
        "loop_next_15",
        Group::Playback,
        ("Loop the next 15s", "ここから15秒ループ"),
        (
            "Practice a phrase from this point.",
            "今の位置から短い区間を練習",
        ),
    ),
    local(
        "loop_next_30",
        Group::Playback,
        ("Loop the next 30s", "ここから30秒ループ"),
        (
            "Repeat a longer section from here.",
            "今の位置から少し長めに繰り返す",
        ),
    ),
    local(
        "loop_track",
        Group::Playback,
        ("Repeat this track or video", "この曲・動画をリピート"),
        ("Loop from start to finish.", "先頭から終わりまで繰り返す"),
    ),
    local(
        "loop_off",
        Group::Playback,
        ("End loop", "ループを解除"),
        (
            "Resume normal playback through the loop end.",
            "区間リピートを終了して先へ進む",
        ),
    ),
    local(
        "rate_slow",
        Group::Playback,
        ("Listen at 0.85×", "0.85倍で聴く"),
        (
            "Slow down a tricky passage.",
            "難しいフレーズをゆっくり聴く",
        ),
    ),
    local(
        "rate_normal",
        Group::Playback,
        ("Back to 1×", "等速に戻す"),
        ("Return to the original speed.", "元の再生速度に戻す"),
    ),
    local(
        "rate_fast",
        Group::Playback,
        ("Listen at 1.25×", "1.25倍で聴く"),
        ("Speed up a talk or video.", "トークや解説を少し速く聴く"),
    ),
    local(
        "sleep_end",
        Group::Playback,
        ("Stop after this one", "この曲・動画で止める"),
        (
            "Stop playback when this track or video ends.",
            "再生中の曲や動画が終わったら停止",
        ),
    ),
    local(
        "sleep_15",
        Group::Playback,
        ("Stop in 15 minutes", "15分で止める"),
        (
            "Set a short sleep timer.",
            "短い休憩に合わせてタイマーを設定",
        ),
    ),
    local(
        "sleep_25",
        Group::Playback,
        ("Stop in 25 minutes", "25分で止める"),
        (
            "Set a timer for one focus session.",
            "集中する時間の区切りにタイマーを設定",
        ),
    ),
    local(
        "sleep_45",
        Group::Playback,
        ("Stop in 45 minutes", "45分で止める"),
        (
            "Set a longer sleep timer.",
            "ゆっくり眠りたいときのタイマー",
        ),
    ),
    local(
        "sleep_off",
        Group::Playback,
        ("Cancel sleep timer", "タイマーを解除"),
        (
            "Keep listening without a time limit.",
            "タイマーによる自動停止を解除",
        ),
    ),
    ask(
        "ask_practice",
        Group::Playback,
        ("Plan a listening exercise", "聞き取りの練習を相談"),
        (
            "Using the current loop and speed, suggest a three-step listening exercise with the 10-second loop and 0.85× speed samples. Include how to return to normal. Don't change playback.",
            "今のリピートと再生速度を確認して、直前10秒のリピートと0.85倍速のサンプルを使った聞き取り練習を3段階で提案して。元に戻す手順も含め、再生状態は変えないで。",
        ),
    ),
    local(
        "queue_report",
        Group::Insights,
        ("How long is the queue?", "あとどれくらい？"),
        (
            "See remaining time and repeated tracks.",
            "残り時間と重複している曲数を確認",
        ),
    ),
    local(
        "up_next",
        Group::Insights,
        ("Coming up", "この後の曲順"),
        (
            "See the next tracks and their lengths.",
            "次に流れる曲と長さを一覧で確認",
        ),
    ),
    local(
        "signal_report",
        Group::Insights,
        ("Check my audio", "今の音質を確認"),
        (
            "See output, loudness and active processing.",
            "音の出力先、ラウドネス、補正を確認",
        ),
    ),
    local(
        "listening_report",
        Group::Insights,
        ("My listening recap", "リスニングの記録"),
        (
            "See play counts and listening time on this device.",
            "端末に残っている再生回数と合計時間",
        ),
    ),
    local(
        "top_artists",
        Group::Insights,
        ("My top artists", "よく聴くアーティスト"),
        (
            "See the five artists you play most.",
            "再生回数の多いアーティストを5組まで表示",
        ),
    ),
    local(
        "top_tracks",
        Group::Insights,
        ("My most played", "いちばん聴いた曲"),
        (
            "See your top five tracks and play counts.",
            "上位5曲を再生回数と一緒に表示",
        ),
    ),
    local(
        "listening_week",
        Group::Insights,
        ("My last seven days", "最近7日間の聴き方"),
        (
            "See daily activity in the last week.",
            "日ごとの再生回数と時間を振り返る",
        ),
    ),
    local(
        "timer_status",
        Group::Insights,
        ("When will playback stop?", "いつ止まる？"),
        (
            "Check the timer and active loop.",
            "タイマーの残り時間とループ区間を確認",
        ),
    ),
    ask(
        "taste_map",
        Group::Insights,
        ("Map my taste", "好きな音楽の傾向"),
        (
            "Look at top_artists and top_tracks from my local listening stats. Describe three patterns grounded in my actual plays, separating facts from guesses. Do not change anything.",
            "この端末の再生統計から、よく聴く歌手と曲を調べて。実際の再生に基づいて好みの特徴を3つまで、事実と推測を分けて教えて。変更はしないで。",
        ),
    ),
    ask(
        "week_recap",
        Group::Insights,
        ("Weekly highlights", "今週を振り返る"),
        (
            "Read listening_week. Summarize the busiest day and changes over the last seven days. Mention missing data and do not infer what I was doing.",
            "最近7日間の再生集計を確認して、一番よく聴いた日と日ごとの変化を短く教えて。記録のない日は明示して、生活パターンは推測しないで。",
        ),
    ),
    ask(
        "ask_queue",
        Group::Insights,
        ("Check the queue", "キューの偏りをチェック"),
        (
            "Inspect the current queue for repetitions, time remaining and runs of the same artist. Explain two ways to improve the order. Do not edit it.",
            "今のキューに重複や同じ歌手の連続があるか、残り時間と合わせて調べて。並びを良くする案を2つ出して。キューは変更しないで。",
        ),
    ),
    ask(
        "ask_lyrics",
        Group::Insights,
        ("Read the story", "歌詞の物語を知る"),
        (
            "Get the current song's lyrics if available. In three short sentences explain the narrator, imagery and emotional change without quoting the lyrics. Say if lyrics are unavailable.",
            "再生中の歌詞を取得できたら、語り手、情景、気持ちの変化を歌詞の引用なしで3文にまとめて。取得できなければその旨を教えて。",
        ),
    ),
    ask(
        "related",
        Group::Discover,
        ("Three new artists", "今の曲から新しい歌手へ"),
        (
            "Use the current song as a starting point. Search for three different artists with a related sound and propose one real track by each. Explain the connection. Keep playback unchanged.",
            "今の曲の雰囲気から、別のアーティストを3組発掘して。実際に検索できた曲を1曲ずつ提案し、共通点を教えて。再生は変えないで。",
        ),
    ),
    ask(
        "jp_charts",
        Group::Discover,
        ("Japan chart picks", "日本のチャートから"),
        (
            "Fetch the Japanese music chart and propose five picks from different artists. Include rankings only if verified by the chart.",
            "日本のチャートを取得して、歌手の違う注目曲を5曲提案して。順位は確認できた場合だけ添えて。",
        ),
    ),
    ask(
        "across_borders",
        Group::Discover,
        ("Japan meets Korea", "日本と韓国の今"),
        (
            "Check JP and KR song charts. Draft a six-track playlist alternating between the two charts. Do not guess unavailable chart entries.",
            "日本と韓国の楽曲チャートを調べて、交互に並べた6曲のプレイリスト案を作って。取得できないチャートは推測しないで。",
        ),
    ),
    ask(
        "time_machine",
        Group::Discover,
        ("A trip to the 1990s", "90年代にタイムスリップ"),
        (
            "Search for five classic 1990s Japanese pop songs. Prefer official recordings over covers. Propose a playlist without starting playback.",
            "90年代のJ-POPの名曲を5曲検索して。カバーを避け、公式音源を優先して、再生前にプレイリストを提案して。",
        ),
    ),
    ask(
        "versions",
        Group::Discover,
        ("Find another version", "別バージョンを探す"),
        (
            "Find a live, acoustic or unplugged performance of the current song by the same artist. Show verified alternatives with links and durations. Do not autoplay.",
            "今の曲の本人によるライブ版かアコースティック版を探して。見つかった候補のリンクと長さを出して。自動再生はしないで。",
        ),
    ),
    ask(
        "album_intro",
        Group::Discover,
        ("Meet this artist", "この歌手の入門編"),
        (
            "Find the current artist and search for five representative tracks other than this one. Present them as a playlist for a first-time listener and explain the opener.",
            "再生中の歌手を調べて、今の曲を除く代表曲を5曲検索して。初めて聴く人向けのプレイリストにして、1曲目の理由を添えて。",
        ),
    ),
    ask(
        "official_mv",
        Group::Video,
        ("Watch the music video", "公式MVを探す"),
        (
            "Search YouTube for the official music video of the current song. Exclude Shorts, karaoke and reaction videos. Show likely matches with channel and link. Do not start playback.",
            "再生中の曲の公式MVをYouTubeで検索して。ショート、カラオケ、リアクションを除外し、チャンネルとリンク付きで候補を見せて。再生は変えないで。",
        ),
    ),
    ask(
        "live_session",
        Group::Video,
        ("A live set", "ライブ映像を観たい"),
        (
            "Find three full performances by the current artist on YouTube, excluding Shorts. Give channels, available runtimes and links. Keep the current track playing.",
            "今の歌手のフル演奏の映像をYouTubeで3本探して。ショートを除き、チャンネル、確認できる長さ、リンクを教えて。今の曲は止めないで。",
        ),
    ),
    ask(
        "learn_song",
        Group::Video,
        ("Learn it on piano", "今の曲をピアノで弾く"),
        (
            "Look up piano tutorials for the current track on YouTube, excluding Shorts. Show two or three verified links and identify beginner-friendly titles if possible.",
            "今の曲のピアノ解説をYouTubeで探して。ショートを除いてリンクを2〜3本、タイトルから初心者向けと判断できるものがあれば教えて。",
        ),
    ),
    ask(
        "behind_scenes",
        Group::Video,
        ("Behind the recording", "制作の舞台裏"),
        (
            "Look up studio footage or interviews with the current artist on YouTube. Return up to three links, channel names and reasons for choosing them. Do not claim you watched them.",
            "今の歌手のレコーディング風景やインタビューをYouTubeで探して。チャンネルとリンク、選んだ理由を3本まで教えて。映像の内容は推測しないで。",
        ),
    ),
    ask(
        "video_charts",
        Group::Video,
        ("Trending music videos", "急上昇の音楽動画"),
        (
            "Use the Japanese chart to find trending music videos. Show up to five verified titles and links, without playback. If only songs are available, say so.",
            "日本のチャートから急上昇の音楽動画を調べて、タイトルとリンクを5本まで教えて。楽曲しか取れない場合はそう伝えて。再生はしないで。",
        ),
    ),
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionRequest {
    pub action: String,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub publish: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default)]
    pub suggest_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionReply {
    pub action: String,
    pub reply: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eq: Option<EqOffer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal: Option<PlaylistProposal>,
}

impl ActionReply {
    pub fn card(&self) -> Option<serde_json::Value> {
        if let Some(eq) = &self.eq {
            return Some(serde_json::json!({
                "kind": "eq_offer", "summary": self.reply, "eq": eq, "action": self.action,
            }));
        }
        self.proposal.as_ref().map(|proposal| {
            serde_json::json!({
                "kind": "playlist_proposal", "summary": self.reply, "proposal": proposal,
            })
        })
    }
}

pub const PREVIEW_SECS: u64 = 20;

pub fn duration_label(ms: u64) -> String {
    let s = ms / 1_000;
    if s >= 3_600 {
        format!("{}:{:02}:{:02}", s / 3_600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn mix_duration(tracks: &[crate::Track]) -> Option<String> {
    let total = tracks.iter().try_fold(0u64, |sum, item| {
        if item.duration_ms == 0 {
            None
        } else {
            sum.checked_add(item.duration_ms)
        }
    })?;
    (total > 0).then(|| duration_label(total))
}

impl crate::PlaylistProposal {
    pub fn track_count(&self) -> usize {
        self.queue_copy
            .as_ref()
            .map_or(self.tracks.len(), |copy| copy.track_count)
    }

    pub fn duration_label(&self) -> Option<String> {
        match &self.queue_copy {
            Some(copy) => copy.duration_ms.map(duration_label),
            None => mix_duration(&self.tracks),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EqOffer {
    pub id: String,
    pub title: String,
    pub media_id: Option<String>,
    pub bands_db: [f32; 10],
    #[serde(default)]
    pub bass_boost: f32,
    pub analyzed_ms: u64,
    pub dominant_band: Option<usize>,
    pub native: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqOperation {
    Preview,
    Track,
    Restore,
    Save,
    Undo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EqRequest {
    pub id: String,
    pub operation: EqOperation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqStatus {
    Preview,
    Track,
    Restored,
    Saved,
    Undone,
    Expired,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EqReceipt {
    pub id: String,
    pub status: EqStatus,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_is_addressable_in_both_languages_and_offline_items_never_prompt() {
        let mut ids = HashSet::new();
        for item in SAMPLES {
            assert!(ids.insert(item.id) && !item.id.is_empty());
            assert!(
                item.id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            );
            assert_eq!(sample(item.id).unwrap().group, item.group);
            let en = item.localized(Locale::En);
            let ja = item.localized(Locale::Ja);
            assert_ne!(en.title, ja.title);
            assert_ne!(en.detail, ja.detail);
            for row in [en, ja] {
                assert!(!row.title.trim().is_empty() && !row.detail.trim().is_empty());
                assert_eq!(
                    serde_json::to_value(row).unwrap().get("prompt").is_some(),
                    item.prompt.is_some()
                );
                if let Some(prompt) = row.prompt {
                    assert!(!prompt.trim().is_empty());
                }
            }
        }
        for group in Group::ALL {
            assert!(SAMPLES.iter().any(|s| s.group == group));
        }
        assert!(sample("delete_playlist").is_none());
        assert!(sample("eq_balance").unwrap().prompt.is_none());
        assert!(sample("night_drive").unwrap().prompt.is_some());
    }

    #[test]
    fn actions_never_take_arbitrary_settings_or_a_prompt() {
        assert!(
            serde_json::from_str::<ActionRequest>(r#"{"action":"eq_balance","prompt":"other"}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<EqRequest>(r#"{"id":"1","operation":"save","bands_db":[8]}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<EqRequest>(r#"{"id":"1","operation":"auto_save"}"#).is_err()
        );
    }
}
