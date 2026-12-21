//! Playable search results shown directly under a Copilot answer.
//!
//! The agent returns them as `detail.media` on its `final` step, once on the WebSocket and once in
//! the HTTP result of the same run. This module is the only reader of that list. It never looks at
//! the answer text, drops every row it cannot play, and draws one list per run.

use std::{borrow::Cow, collections::HashSet};

use gpui::{
    Div, Entity, FontWeight, InteractiveElement, ParentElement, Rgba, Styled, Window, div,
    prelude::FluentBuilder as _, px, relative, rgb,
};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
};
use rytm_core::{AppAxis, GlassMode, copilot::duration_label, i18n::Locale};
use rytm_server::PlayRequest;
use serde_json::{Value, json};

use super::{AiUiMessage, AppCx, Drawer, UltraFastApp, field};
use crate::{
    app::ControlAction,
    components::names::{self, Credit},
    glass::glass_mode,
    icons::{IconName, icon},
    theme::selected_fill,
    views::palette,
};

/// Rows the server sends for one answer.
const LIMIT: usize = 6;
/// Raw rows read at most, so a malformed list stays cheap to inspect on every frame.
const SCAN: usize = 3 * LIMIT;
/// Rows shown before the rest folds behind a "show more" button.
const FOLDED: usize = 3;
const TITLE_CHARS: usize = 120;
const BYLINE_CHARS: usize = 80;

/// One search result the agent returned, checked and ready to play.
#[derive(Debug, PartialEq, Eq)]
struct Candidate<'a> {
    axis: AppAxis,
    id: &'a str,
    title: Cow<'a, str>,
    byline: Cow<'a, str>,
    duration_ms: u64,
}

/// A YouTube video ID: exactly 11 ASCII letters, digits, `-` or `_`.
fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// One trimmed line of at most `max` characters. Control characters become spaces.
fn line(raw: &str, max: usize) -> Cow<'_, str> {
    let raw = raw.trim();
    let cut = raw.char_indices().nth(max).map(|(at, _)| at);
    let head = &raw[..cut.unwrap_or(raw.len())];
    if cut.is_none() && !head.contains(char::is_control) {
        return Cow::Borrowed(head);
    }
    let mut out = head
        .split(char::is_control)
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if cut.is_some() && !out.is_empty() {
        out.push('…');
    }
    Cow::Owned(out)
}

fn candidate(row: &Value) -> Option<Candidate<'_>> {
    let axis = match field(row, "axis")? {
        "music" => AppAxis::Music,
        "youtube" => AppAxis::YouTube,
        _ => return None,
    };
    let id = field(row, "id").filter(|id| is_video_id(id))?;
    let title = line(field(row, "title")?, TITLE_CHARS);
    if title.is_empty() {
        return None;
    }
    Some(Candidate {
        axis,
        id,
        title,
        byline: line(field(row, "byline").unwrap_or_default(), BYLINE_CHARS),
        duration_ms: row["duration_ms"].as_u64().unwrap_or(0),
    })
}

/// The playable rows of a step in server order, without repeats and at most [`LIMIT`] of them.
/// Videos are left out while YouTube playback is off, before the limit is applied.
fn candidates(step: &Value, youtube: bool) -> Vec<Candidate<'_>> {
    let Some(rows) = step["detail"]["media"].as_array() else {
        return Vec::new();
    };
    let mut list: Vec<Candidate<'_>> = Vec::with_capacity(LIMIT);
    for item in rows.iter().take(SCAN).filter_map(candidate) {
        if list.len() == LIMIT {
            break;
        }
        let hidden = item.axis == AppAxis::YouTube && !youtube;
        let repeat = list
            .iter()
            .any(|seen| seen.axis == item.axis && seen.id == item.id);
        if !hidden && !repeat {
            list.push(item);
        }
    }
    list
}

/// A `final` step also reports errors and cancellations. Those are not answers.
fn answered(step: &Value) -> bool {
    step["failed"] != true
        && step["cancelled"] != true
        && step["detail"]["ok"] != false
        && step["detail"]["cancelled"] != true
}

/// The list this message owns, if any. Only the answer of a run can own it, and a run owns it once:
/// `shown` holds the runs whose list is already drawn, so a repeated `final` of the same run, or a
/// later run, never repeats or inherits it.
fn offer<'a>(
    msg: &'a AiUiMessage,
    youtube: bool,
    shown: &mut HashSet<&'a str>,
) -> Option<(&'a str, Vec<Candidate<'a>>)> {
    let step = msg.step.as_ref().filter(|_| msg.role == "assistant")?;
    let run = field(step, "run_id").filter(|run| !run.is_empty())?;
    if field(step, "kind") != Some("final") || !answered(step) || shown.contains(run) {
        return None;
    }
    let list = candidates(step, youtube);
    if list.is_empty() {
        return None;
    }
    shown.insert(run);
    Some((run, list))
}

/// The rows of `run` in its HTTP result: `detail.media` of the result's last `final` step.
/// Steps of another run are ignored.
pub(super) fn from_result(result: &Value, run: &str) -> Option<Value> {
    let step = result.get("steps")?.as_array()?.iter().rev().find(|step| {
        field(step, "kind") == Some("final") && field(step, "run_id").is_none_or(|id| id == run)
    })?;
    let rows = step["detail"]["media"].as_array()?;
    Some(Value::Array(rows.iter().take(SCAN).cloned().collect()))
}

/// Stores the HTTP result's rows on the answer it completes. Without rows the answer keeps what
/// the stream gave it.
pub(super) fn adopt(step: &mut Value, rows: Option<Value>) {
    let Some(rows) = rows else {
        return;
    };
    let Some(step) = step.as_object_mut() else {
        return;
    };
    let detail = step.entry("detail").or_insert(Value::Null);
    if detail.is_null() {
        *detail = json!({});
    }
    if let Some(detail) = detail.as_object_mut() {
        detail.insert("media".into(), rows);
    }
}

/// The same request a pasted link without a time makes: a bare ID on an explicit axis.
fn request(axis: AppAxis, id: &str) -> PlayRequest {
    PlayRequest {
        video_id: Some(id.to_owned()),
        axis: Some(axis),
        ..Default::default()
    }
}

fn play(app: &mut UltraFastApp, axis: AppAxis, id: &str, window: &mut Window, cx: &mut AppCx<'_>) {
    if axis == AppAxis::YouTube && !app.store.config.youtube_axis_enabled {
        return;
    }
    if app.store.copilot_open {
        app.dispatch(ControlAction::CloseOverlay, window, cx);
    }
    palette::play_link(app, request(axis, id), window, cx);
}

/// The grey line under a title: the kind for a video, its channel, how long it runs. The artist
/// of a song stands before it as a name of its own.
fn meta_line(item: &Candidate<'_>, ja: bool) -> String {
    let (kind, maker) = match (item.axis, ja) {
        (AppAxis::Music, _) => ("", ""),
        (AppAxis::YouTube, true) => ("動画", item.byline.as_ref()),
        (AppAxis::YouTube, false) => ("Video", item.byline.as_ref()),
    };
    let time = if item.duration_ms > 0 {
        duration_label(item.duration_ms)
    } else {
        String::new()
    };
    [kind, maker, time.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Colors of one list. The palette is already re-based for glass, and the washes get stronger
/// there because a glass panel is lighter than an opaque one.
struct Tones {
    mode: GlassMode,
    ink: Rgba,
    soft: Rgba,
    faint: Rgba,
    music: Rgba,
    video: Rgba,
    wash: Rgba,
    edge: Rgba,
    hover: Rgba,
}

impl Tones {
    fn new(app: &UltraFastApp) -> Self {
        let p = app.active_palette();
        let mode = glass_mode(app).unwrap_or(GlassMode::Off);
        Self {
            mode,
            ink: rgb(p.foreground),
            soft: rgb(p.secondary_text),
            faint: rgb(p.muted_text),
            music: rgb(p.accent),
            video: rgb(p.secondary_accent),
            wash: selected_fill(rgb(p.accent), mode, 0.06),
            edge: rgb(p.accent).alpha(0.30),
            hover: selected_fill(rgb(p.accent), mode, 0.10),
        }
    }

    fn hue(&self, axis: AppAxis) -> Rgba {
        match axis {
            AppAxis::Music => self.music,
            AppAxis::YouTube => self.video,
        }
    }
}

fn row(
    app: &UltraFastApp,
    tone: &Tones,
    item: &Candidate<'_>,
    button: usize,
    cx: &AppCx<'_>,
) -> Div {
    let ja = app.store.locale == Locale::Ja;
    let video = item.axis == AppAxis::YouTube;
    let hue = tone.hue(item.axis);
    let hover = tone.hover;
    let meta = meta_line(item, ja);
    let (axis, id) = (item.axis, item.id.to_owned());
    let tip = match (ja, video) {
        (true, false) => format!("{} を再生", item.title),
        (true, true) => format!("動画 {} を再生", item.title),
        (false, false) => format!("Play {}", item.title),
        (false, true) => format!("Play video {}", item.title),
    };
    let artist = (item.axis == AppAxis::Music && !item.byline.is_empty()).then(|| {
        let id = ("copilot-artists", button);
        names::artist_names(id, Credit::named(&item.byline, None), cx)
    });
    div()
        .flex()
        .items_center()
        .gap_2()
        .px_1p5()
        .py_1()
        .rounded_md()
        .hover(move |style| style.bg(hover))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .size(px(32.))
                .rounded_md()
                .bg(selected_fill(hue, tone.mode, 0.12))
                .child(
                    icon(if video {
                        IconName::Clapperboard
                    } else {
                        IconName::Music
                    })
                    .small()
                    .text_color(hue),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tone.ink)
                        .child(item.title.to_string()),
                )
                .when(artist.is_some() || !meta.is_empty(), |col| {
                    let gap = if artist.is_some() && !meta.is_empty() {
                        " · "
                    } else {
                        ""
                    };
                    col.child(
                        div()
                            .flex()
                            .min_w_0()
                            .text_xs()
                            .text_color(tone.soft)
                            .children(artist)
                            .child(
                                div()
                                    .flex_none()
                                    .max_w_full()
                                    .truncate()
                                    .child(format!("{gap}{meta}")),
                            ),
                    )
                }),
        )
        .child(
            div().flex_shrink_0().child(
                Button::new(("copilot-media-play", button))
                    .small()
                    .primary()
                    .outline()
                    .icon(IconName::Play)
                    .label(app.store.t("Play", "再生"))
                    .tooltip(tip.clone())
                    .accessibility_label(tip)
                    .on_click(
                        cx.listener(move |app, _, window, cx| play(app, axis, &id, window, cx)),
                    ),
            ),
        )
}

fn card(
    app: &UltraFastApp,
    drawer: &Entity<Drawer>,
    run: &str,
    list: &[Candidate<'_>],
    index: usize,
    cx: &AppCx<'_>,
) -> Div {
    let tone = Tones::new(app);
    let ja = app.store.locale == Locale::Ja;
    let open = drawer.read(cx).media_open.contains(run);
    let shown = if open {
        list.len()
    } else {
        list.len().min(FOLDED)
    };
    let more = list.len() - shown;
    let count = match (ja, list.len()) {
        (true, n) => format!("{n}件"),
        (false, 1) => "1 result".to_owned(),
        (false, n) => format!("{n} results"),
    };
    let fold = if open {
        app.store.t("Show fewer", "閉じる").to_owned()
    } else if ja {
        format!("残り{more}件を表示")
    } else {
        format!("Show {more} more")
    };
    let toggle = drawer.clone();
    let key = run.to_owned();
    div()
        .max_w(relative(0.94))
        .flex()
        .flex_col()
        .gap(px(2.))
        .p_2()
        .rounded_lg()
        .border_1()
        .border_color(tone.edge)
        .bg(tone.wash)
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .px_1()
                .pb_1()
                .child(icon(IconName::Search).small().text_color(tone.music))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tone.ink)
                        .child(app.store.t("Found in search", "検索で見つかった候補")),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(tone.faint)
                        .child(count),
                ),
        )
        .children(
            list.iter()
                .take(shown)
                .enumerate()
                .map(|(n, item)| row(app, &tone, item, index * LIMIT + n, cx)),
        )
        .when(list.len() > FOLDED, |card| {
            card.child(
                div().flex().justify_center().child(
                    Button::new(("copilot-media-fold", index))
                        .small()
                        .ghost()
                        .icon(if open {
                            IconName::ChevronUp
                        } else {
                            IconName::ChevronDown
                        })
                        .label(fold)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            toggle.update(cx, |drawer, cx| {
                                if !drawer.media_open.remove(&key) {
                                    drawer.media_open.insert(key.clone());
                                    if drawer.near_bottom() {
                                        drawer.scroll.scroll_to_bottom();
                                    }
                                }
                                cx.notify();
                            });
                            cx.notify();
                        })),
                ),
            )
        })
}

/// The list for this message, or `None` when the message is not the answer that owns one.
pub(super) fn list_for<'a>(
    app: &'a UltraFastApp,
    drawer: &Entity<Drawer>,
    msg: &'a AiUiMessage,
    index: usize,
    shown: &mut HashSet<&'a str>,
    cx: &AppCx<'_>,
) -> Option<Div> {
    let (run, list) = offer(msg, app.store.config.youtube_axis_enabled, shown)?;
    Some(card(app, drawer, run, &list, index, cx))
}

/// The answer bubble with its list directly below it.
pub(super) fn with_list(bubble: Div, list: Option<Div>) -> Div {
    match list {
        Some(list) => div().flex().flex_col().gap_2().child(bubble).child(list),
        None => bubble,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rytm_core::{AppConfig, WsEvent};
    use rytm_server::BackendError;

    use super::super::settle;
    use super::*;
    use crate::{GpuiDesktopConfig, state::AppStore};

    const MUSIC: &str = "dQw4w9WgXcQ";
    const VIDEO: &str = "AbC-dEf_123";

    fn music(id: &str, title: &str) -> Value {
        json!({"axis":"music","id":id,"title":title,"byline":"Artist","duration_ms":215_000})
    }

    fn video(id: &str, title: &str) -> Value {
        json!({"axis":"youtube","id":id,"title":title,"byline":"Channel","duration_ms":61_000})
    }

    fn final_step(run: &str, rows: Value) -> Value {
        json!({"run_id":run,"kind":"final","summary":"Here you go","detail":{"media":rows}})
    }

    fn answer(step: Value) -> AiUiMessage {
        AiUiMessage {
            role: "assistant".into(),
            text: "Here you go".into(),
            step: Some(step),
        }
    }

    fn ids(step: &Value, youtube: bool) -> Vec<String> {
        candidates(step, youtube)
            .iter()
            .map(|item| format!("{:?}:{}", item.axis, item.id))
            .collect()
    }

    #[test]
    fn rows_follow_the_server_contract_in_server_order() {
        let step = final_step("r", json!([music(MUSIC, "Song"), video(VIDEO, "Clip")]));
        let list = candidates(&step, true);
        assert_eq!(
            list,
            [
                Candidate {
                    axis: AppAxis::Music,
                    id: MUSIC,
                    title: "Song".into(),
                    byline: "Artist".into(),
                    duration_ms: 215_000,
                },
                Candidate {
                    axis: AppAxis::YouTube,
                    id: VIDEO,
                    title: "Clip".into(),
                    byline: "Channel".into(),
                    duration_ms: 61_000,
                },
            ]
        );
    }

    #[test]
    fn rows_that_cannot_be_played_are_dropped_and_good_rows_survive() {
        let bad = [
            json!(null),
            json!(5),
            json!("dQw4w9WgXcQ"),
            json!([MUSIC]),
            json!({"id":MUSIC,"title":"No axis"}),
            json!({"axis":"podcast","id":MUSIC,"title":"Unknown axis"}),
            json!({"axis":"YouTube","id":MUSIC,"title":"Wrong case"}),
            json!({"axis":"music ","id":MUSIC,"title":"Padded axis"}),
            json!({"axis":"music","title":"No id"}),
            json!({"axis":"music","id":42,"title":"Numeric id"}),
            music("", "Empty id"),
            music("dQw4w9WgXc", "Ten characters"),
            music("dQw4w9WgXcQQ", "Twelve characters"),
            music("dQw4w9 gXcQ", "Space"),
            music("dQw4w9WgXc/", "Slash"),
            music("dQw4w9WgXc?", "Query"),
            music("dQw4w9WgXé", "Not ASCII"),
            music("ＤＱｗ４ｗ９ＷｇＸｃ", "Full width"),
            music(" dQw4w9WgXcQ", "Leading space"),
            music(MUSIC, ""),
            music(MUSIC, "  \u{3000} "),
            music(MUSIC, "\n\t\u{7}"),
            json!({"axis":"music","id":MUSIC}),
            json!({"axis":"music","id":MUSIC,"title":7}),
        ];
        for row in &bad {
            assert!(
                candidates(&final_step("r", json!([row])), true).is_empty(),
                "{row}"
            );
        }
        let mut rows = bad.to_vec();
        rows.insert(3, music(MUSIC, "Keeper"));
        assert_eq!(
            ids(&final_step("r", json!(rows)), true),
            [format!("Music:{MUSIC}")]
        );
    }

    #[test]
    fn anything_but_a_list_of_rows_is_no_list() {
        for detail in [
            json!(null),
            json!({}),
            json!({"media":null}),
            json!({"media":{}}),
            json!({"media":"x"}),
            json!({"media":[]}),
            json!("text"),
        ] {
            let step = json!({"run_id":"r","kind":"final","detail":detail});
            assert!(candidates(&step, true).is_empty());
        }
        assert!(candidates(&json!({"run_id":"r","kind":"final"}), true).is_empty());
    }

    #[test]
    fn ids_keep_their_case_and_allow_dash_and_underscore() {
        for id in ["AbC-dEf_123", "___________", "-----------", "0123456789a"] {
            assert!(is_video_id(id), "{id}");
        }
        let step = final_step("r", json!([music(VIDEO, "Mixed")]));
        assert_eq!(candidates(&step, true)[0].id, VIDEO);
    }

    #[test]
    fn at_most_six_rows_and_repeats_collapse() {
        let many: Vec<_> = (0..10)
            .map(|n| music(&format!("track{n:06}"), &format!("Song {n}")))
            .collect();
        let step = final_step("r", json!(many));
        let list = candidates(&step, true);
        assert_eq!(list.len(), LIMIT);
        assert_eq!(list[5].title, "Song 5");

        let step = final_step(
            "r",
            json!([
                music(MUSIC, "First"),
                music(MUSIC, "Again"),
                video(MUSIC, "Same ID as a video"),
                video(MUSIC, "Video again"),
            ]),
        );
        let list = candidates(&step, true);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "First");
        assert_eq!(list[1].axis, AppAxis::YouTube);
    }

    #[test]
    fn a_huge_malformed_list_is_only_read_up_to_the_scan_limit() {
        let mut rows = vec![json!(null); SCAN];
        rows.push(music(MUSIC, "Too far down"));
        assert!(candidates(&final_step("r", json!(rows)), true).is_empty());
    }

    #[test]
    fn videos_vanish_while_youtube_is_off_and_music_fills_the_limit() {
        let mut rows: Vec<_> = (0..4)
            .map(|n| video(&format!("video{n:06}"), "Clip"))
            .collect();
        rows.extend((0..4).map(|n| music(&format!("music{n:06}"), "Song")));
        let step = final_step("r", json!(rows));
        assert_eq!(ids(&step, false).len(), 4);
        assert!(ids(&step, false).iter().all(|id| id.starts_with("Music:")));
        assert_eq!(ids(&step, true).len(), LIMIT);
        let only_video = final_step("r", json!([video(VIDEO, "Clip")]));
        assert!(candidates(&only_video, false).is_empty());
    }

    #[test]
    fn titles_and_bylines_are_one_clipped_line() {
        let step = final_step(
            "r",
            json!([{
                "axis":"music","id":MUSIC,
                "title":"  Two\nLines\tand\u{7}more  ","byline":"A\r\nB"
            }]),
        );
        let item = &candidates(&step, true)[0];
        assert_eq!(item.title, "Two Lines and more");
        assert_eq!(item.byline, "A B");
        assert_eq!(item.id, MUSIC);

        let long = "あ".repeat(TITLE_CHARS + 30);
        let step = final_step("r", json!([music(MUSIC, &long)]));
        let title = &candidates(&step, true)[0].title;
        assert_eq!(title.chars().count(), TITLE_CHARS + 1);
        assert!(title.ends_with('…'));

        let exact = "x".repeat(TITLE_CHARS);
        assert_eq!(line(&exact, TITLE_CHARS), exact.as_str());
        assert!(matches!(line("plain", TITLE_CHARS), Cow::Borrowed("plain")));
        assert_eq!(line("ab\ncd", 3), "ab…");
        assert_eq!(line("ta il", 2), "ta…");
    }

    #[test]
    fn byline_and_time_are_optional() {
        for duration in [json!(null), json!(-5), json!(1.5), json!("3:00"), json!(0)] {
            let step = final_step(
                "r",
                json!([{"axis":"music","id":MUSIC,"title":"Song","duration_ms":duration}]),
            );
            let item = &candidates(&step, true)[0];
            assert_eq!((item.duration_ms, item.byline.as_ref()), (0, ""));
            assert_eq!(meta_line(item, false), "");
        }
    }

    #[test]
    fn the_grey_line_joins_kind_channel_and_time_and_leaves_the_artist_to_its_own_name() {
        let step = final_step("r", json!([music(MUSIC, "Song"), video(VIDEO, "Clip")]));
        let list = candidates(&step, true);
        assert_eq!(list[0].byline, "Artist");
        assert_eq!(meta_line(&list[0], true), "3:35");
        assert_eq!(meta_line(&list[0], false), "3:35");
        assert_eq!(meta_line(&list[1], true), "動画 · Channel · 1:01");
        assert_eq!(meta_line(&list[1], false), "Video · Channel · 1:01");
        let long = json!([{"axis":"youtube","id":VIDEO,"title":"Long","duration_ms":3_725_000}]);
        let step = final_step("r", long);
        assert_eq!(
            meta_line(&candidates(&step, true)[0], false),
            "Video · 1:02:05"
        );
    }

    #[test]
    fn only_a_settled_final_answer_of_a_run_offers_a_list() {
        let rows = json!([music(MUSIC, "Song")]);
        let offered = |msg: &AiUiMessage| offer(msg, true, &mut HashSet::new()).is_some();
        assert!(offered(&answer(final_step("r", rows.clone()))));

        let mut tool = final_step("r", rows.clone());
        tool["kind"] = "tool_result".into();
        assert!(!offered(&answer(tool)));
        for kind in [
            "tool_start",
            "playlist_proposal",
            "eq_offer",
            "error",
            "cancelled",
        ] {
            let mut step = final_step("r", rows.clone());
            step["kind"] = kind.into();
            assert!(!offered(&answer(step)), "{kind}");
        }

        let mut user = answer(final_step("r", rows.clone()));
        user.role = "user".into();
        assert!(!offered(&user));

        assert!(!offered(&answer(
            json!({"kind":"final","detail":{"media":rows.clone()}})
        )));
        assert!(!offered(&answer(final_step("", rows.clone()))));
        assert!(!offered(&AiUiMessage {
            role: "assistant".into(),
            text: "x".into(),
            step: None,
        }));

        for (key, value) in [("failed", true), ("cancelled", true)] {
            let mut step = final_step("r", rows.clone());
            step[key] = value.into();
            assert!(!offered(&answer(step)), "{key}");
        }
        for detail in [json!({"ok":false}), json!({"cancelled":true})] {
            let mut step = final_step("r", rows.clone());
            step["detail"] = detail;
            step["detail"]["media"] = rows.clone();
            assert!(!offered(&answer(step)));
        }
    }

    #[test]
    fn a_run_owns_its_list_once_and_never_lends_it_to_another_run() {
        let a = json!([music(MUSIC, "Song A")]);
        let b = json!([video(VIDEO, "Clip B")]);
        let messages = [
            answer(final_step("one", a.clone())),
            answer(final_step("one", a.clone())),
            answer(final_step("two", json!([]))),
            answer(final_step("three", b)),
        ];
        let mut shown = HashSet::new();
        let owners: Vec<_> = messages
            .iter()
            .map(|msg| offer(msg, true, &mut shown).map(|(run, list)| (run, list.len())))
            .collect();
        assert_eq!(owners, [Some(("one", 1)), None, None, Some(("three", 1))]);

        let messages = [
            answer(final_step("one", json!([]))),
            answer(final_step("one", a)),
        ];
        let mut shown = HashSet::new();
        assert!(offer(&messages[0], true, &mut shown).is_none());
        assert!(offer(&messages[1], true, &mut shown).is_some());
    }

    #[test]
    fn the_http_result_supplies_the_rows_of_its_own_run_only() {
        let mine = json!([music(MUSIC, "Mine")]);
        let theirs = json!([music("zzzzzzzzzzz", "Theirs")]);
        let result = json!({"reply":"full","steps":[
            {"run_id":"mine","kind":"tool_result","detail":{"media":theirs.clone()}},
            final_step("other", theirs.clone()),
            final_step("mine", mine.clone()),
        ]});
        assert_eq!(from_result(&result, "mine"), Some(mine.clone()));
        assert_eq!(from_result(&result, "other"), Some(theirs.clone()));
        assert_eq!(from_result(&result, "missing"), None);

        let anonymous = json!({"steps":[{"kind":"final","detail":{"media":mine.clone()}}]});
        assert_eq!(from_result(&anonymous, "mine"), Some(mine.clone()));

        for result in [
            json!({"reply":"x"}),
            json!({"steps":null}),
            json!({"steps":[]}),
            json!({"steps":[{"run_id":"mine","kind":"tool_result","detail":{"media":mine.clone()}}]}),
            json!({"steps":[{"run_id":"mine","kind":"final"}]}),
            json!({"steps":[{"run_id":"mine","kind":"final","detail":{"media":"x"}}]}),
            json!({"ok":false,"cancelled":true,"run_id":"mine"}),
        ] {
            assert_eq!(from_result(&result, "mine"), None, "{result}");
        }

        let oversize = json!({"steps":[final_step("mine", json!(vec![json!(null); 400]))]});
        let rows = from_result(&oversize, "mine").unwrap();
        assert_eq!(rows.as_array().unwrap().len(), SCAN);
    }

    #[test]
    fn adopting_rows_keeps_the_rest_of_the_step_and_survives_odd_shapes() {
        let rows = json!([music(MUSIC, "Song")]);
        let mut step = json!({"run_id":"r","kind":"final","detail":{"ok":true}});
        adopt(&mut step, Some(rows.clone()));
        assert_eq!(step["detail"]["media"], rows);
        assert_eq!(step["detail"]["ok"], true);

        let newer = json!([video(VIDEO, "Clip")]);
        adopt(&mut step, Some(newer.clone()));
        assert_eq!(step["detail"]["media"], newer);
        adopt(&mut step, None);
        assert_eq!(step["detail"]["media"], newer);

        let mut empty = json!({"kind":"final","detail":null});
        adopt(&mut empty, Some(rows.clone()));
        assert_eq!(empty["detail"]["media"], rows);
        let mut bare = json!({"kind":"final"});
        adopt(&mut bare, Some(rows.clone()));
        assert_eq!(bare["detail"]["media"], rows);

        let mut odd = json!({"kind":"final","detail":"text"});
        adopt(&mut odd, Some(rows.clone()));
        assert_eq!(odd["detail"], "text");
        let mut not_an_object = json!([1, 2]);
        adopt(&mut not_an_object, Some(rows));
        assert_eq!(not_an_object, json!([1, 2]));
    }

    fn store() -> (tokio::runtime::Runtime, AppStore) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let backend = Arc::new(rytm_server::MockBackend::new(std::env::temp_dir()));
        let config = GpuiDesktopConfig {
            runtime: rt.handle().clone(),
            server_state: Arc::new(rytm_server::ServerState::new(backend, "tok")),
            data_dir: std::env::temp_dir(),
            local_base_url: "http://127.0.0.1:0".into(),
            initial_axis: AppAxis::Music,
            initial_config: AppConfig::default(),
            initial_mini: false,
            no_tray: true,
            on_open_auth: Arc::new(|_| {}),
            on_window_action: Arc::new(|_| {}),
            on_drop_files: Arc::new(|_| {}),
            stop_playback: Arc::new(|| {}),
        };
        (rt, AppStore::new(&config))
    }

    fn ask(store: &mut AppStore, run: &str) {
        store.push_ai(AiUiMessage {
            role: "user".into(),
            text: "find songs".into(),
            step: Some(json!({"run_id":run,"quoted":false})),
        });
        store.ai_run_id = Some(run.into());
        store.ai_busy = true;
    }

    fn streamed_final(run: &str, rows: Option<Value>) -> Value {
        let mut step = json!({"run_id":run,"kind":"final","summary":"Summary…"});
        if let Some(rows) = rows {
            step["detail"] = json!({"media":rows});
        }
        step
    }

    fn stream(store: &mut AppStore, run: &str, rows: Option<Value>) {
        store.apply_ws_event(WsEvent::AiStep(streamed_final(run, rows)));
    }

    fn finish(store: &mut AppStore, run: &str, rows: Option<Value>) {
        let result = json!({"reply":"Full reply","steps":[
            {"run_id":run,"kind":"tool_start","tool_name":"search_music"},
            {"run_id":run,"kind":"tool_result","tool_name":"search_music","detail":{"ok":true}},
            streamed_final(run, rows),
        ]});
        settle(store, run, "AI run cancelled", Ok(result));
    }

    /// Where the panel draws a list: message index, run and row count, in message order.
    fn drawn(store: &AppStore) -> Vec<(usize, String, usize)> {
        let mut shown = HashSet::new();
        store
            .ai_messages
            .iter()
            .enumerate()
            .filter_map(|(index, msg)| {
                let (run, list) = offer(msg, true, &mut shown)?;
                Some((index, run.to_owned(), list.len()))
            })
            .collect()
    }

    fn two_rows(tag: &str) -> Value {
        json!([
            music(MUSIC, &format!("Song {tag}")),
            video(VIDEO, &format!("Clip {tag}"))
        ])
    }

    fn owner(store: &AppStore, index: usize) -> &Value {
        store.ai_messages[index].step.as_ref().unwrap()
    }

    #[test]
    fn a_streamed_answer_completed_by_http_draws_one_list_on_the_full_reply() {
        let (_rt, mut store) = store();
        ask(&mut store, "r1");
        stream(&mut store, "r1", Some(two_rows("a")));
        assert_eq!(drawn(&store), [(1, "r1".to_owned(), 2)]);
        finish(&mut store, "r1", Some(two_rows("a")));
        assert_eq!(store.ai_messages.len(), 2);
        assert_eq!(drawn(&store), [(1, "r1".to_owned(), 2)]);
        assert_eq!(store.ai_messages[1].text, "Full reply");
        assert_eq!(owner(&store, 1)["full_reply"], true);
        assert!(!store.ai_busy && store.ai_run_id.is_none());
    }

    #[test]
    fn an_http_result_that_arrives_first_draws_one_list_and_the_late_stream_adds_none() {
        let (_rt, mut store) = store();
        ask(&mut store, "r1");
        finish(&mut store, "r1", Some(two_rows("a")));
        assert_eq!(drawn(&store), [(1, "r1".to_owned(), 2)]);
        stream(&mut store, "r1", Some(two_rows("a")));
        stream(&mut store, "r1", Some(two_rows("b")));
        assert_eq!(store.ai_messages.len(), 2);
        assert_eq!(drawn(&store), [(1, "r1".to_owned(), 2)]);
        assert_eq!(owner(&store, 1)["detail"]["media"], two_rows("a"));
    }

    #[test]
    fn the_two_sources_fill_in_for_each_other() {
        let (_rt, mut store) = store();
        ask(&mut store, "r1");
        stream(&mut store, "r1", None);
        assert!(drawn(&store).is_empty());
        finish(&mut store, "r1", Some(two_rows("http")));
        assert_eq!(drawn(&store), [(1, "r1".to_owned(), 2)]);
        assert_eq!(owner(&store, 1)["detail"]["media"], two_rows("http"));

        ask(&mut store, "r2");
        stream(&mut store, "r2", Some(two_rows("stream")));
        finish(&mut store, "r2", None);
        assert_eq!(drawn(&store).len(), 2);
        assert_eq!(owner(&store, 3)["detail"]["media"], two_rows("stream"));
    }

    #[test]
    fn a_retried_run_with_the_same_id_still_draws_one_list_on_the_surviving_answer() {
        let (_rt, mut store) = store();
        ask(&mut store, "r1");
        stream(&mut store, "r1", Some(two_rows("first")));
        stream(&mut store, "r1", Some(two_rows("retry")));
        assert_eq!(store.ai_messages.len(), 3);
        assert_eq!(drawn(&store), [(1, "r1".to_owned(), 2)]);

        finish(&mut store, "r1", Some(two_rows("retry")));
        assert_eq!(drawn(&store), [(1, "r1".to_owned(), 2)]);
        assert_eq!(owner(&store, 1)["full_reply"], true);
        assert_eq!(owner(&store, 1)["detail"]["media"], two_rows("retry"));
        assert!(owner(&store, 2)["full_reply"].is_null());
    }

    #[test]
    fn a_later_answer_never_inherits_an_earlier_list() {
        let (_rt, mut store) = store();
        ask(&mut store, "r1");
        stream(&mut store, "r1", Some(two_rows("a")));
        finish(&mut store, "r1", Some(two_rows("a")));
        ask(&mut store, "r2");
        stream(&mut store, "r2", None);
        finish(&mut store, "r2", None);
        assert_eq!(drawn(&store), [(1, "r1".to_owned(), 2)]);

        ask(&mut store, "r3");
        finish(
            &mut store,
            "r3",
            Some(json!([music("zzzzzzzzzzz", "Third")])),
        );
        assert_eq!(
            drawn(&store),
            [(1, "r1".to_owned(), 2), (5, "r3".to_owned(), 1)]
        );
    }

    #[test]
    fn failed_or_cancelled_runs_draw_nothing_even_after_a_streamed_list() {
        for cancelled in [false, true] {
            let (_rt, mut store) = store();
            ask(&mut store, "r1");
            stream(&mut store, "r1", Some(two_rows("a")));
            assert_eq!(drawn(&store).len(), 1);
            let result = if cancelled {
                Ok(json!({"ok":false,"cancelled":true,"run_id":"r1"}))
            } else {
                Err(BackendError::bad_request("offline"))
            };
            settle(&mut store, "r1", "AI run cancelled", result);
            assert!(drawn(&store).is_empty(), "cancelled: {cancelled}");
        }
    }

    #[test]
    fn tool_results_and_cancelled_finals_never_draw_a_list() {
        let (_rt, mut store) = store();
        ask(&mut store, "r1");
        store.apply_ws_event(WsEvent::AiStep(json!({
            "run_id":"r1","kind":"tool_result","tool_name":"search_music","summary":"3 tracks",
            "detail":{"ok":true,"media":two_rows("tool")}
        })));
        assert!(drawn(&store).is_empty());
        store.apply_ws_event(WsEvent::AiStep(json!({
            "run_id":"r1","kind":"final","summary":"AI run cancelled",
            "detail":{"cancelled":true,"media":two_rows("cancelled")}
        })));
        assert!(drawn(&store).is_empty());
    }

    #[test]
    fn another_clients_answer_keeps_its_own_list_and_does_not_disturb_ours() {
        let (_rt, mut store) = store();
        stream(&mut store, "external", Some(two_rows("ext")));
        assert_eq!(drawn(&store), [(0, "external".to_owned(), 2)]);
        ask(&mut store, "r1");
        stream(&mut store, "external", Some(two_rows("late")));
        finish(&mut store, "r1", None);
        assert_eq!(drawn(&store), [(0, "external".to_owned(), 2)]);
    }

    #[test]
    fn playing_a_row_requests_a_bare_id_on_its_own_axis_without_a_start_time() {
        for axis in [AppAxis::Music, AppAxis::YouTube] {
            let play = request(axis, VIDEO);
            assert_eq!(play.video_id.as_deref(), Some(VIDEO));
            assert_eq!(play.axis, Some(axis));
            assert_eq!(play.position_ms, None);
            assert!(play.track.is_none() && play.video.is_none());
            assert_eq!(play.append_queue, None);
        }
    }
}
