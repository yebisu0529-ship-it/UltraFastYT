use super::{AiUiMessage, AppCx, Drawer, UltraFastApp, run_backend_result, send};
use crate::{
    components::{
        page::space,
        parts::{OUTSET, SLIM_COVER, corners},
    },
    icons::{IconName, icon},
    state::{AppStore, CopilotTab},
};
use gpui::{
    AppContext, Div, Entity, Focusable, InteractiveElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{
    Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use rytm_core::{
    WsEvent,
    copilot::{ActionReply, ActionRequest, Group, LocalizedSample, SAMPLES, sample},
    i18n::Locale,
};
use rytm_server::{BackendError, BackendResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const PICKS: &[&str] = &[
    "eq_balance",
    "focus_25",
    "loop_last_10",
    "queue_report",
    "rediscover",
    "night_drive",
    "official_mv",
    "ask_lyrics",
];

fn key(query: &str) -> String {
    crate::views::stage::queue_filter::fold(query).replace(['-', '_'], "")
}

fn search_terms(index: usize) -> &'static str {
    static INDEX: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        SAMPLES
            .iter()
            .map(|entry| {
                let ja = entry.localized(Locale::Ja);
                let en = entry.localized(Locale::En);
                let aliases = match entry.group {
                    Group::Sound => "EQ イコライザー 音質",
                    Group::Mix => "プレイリスト ミックス playlist mix",
                    Group::Playback if entry.id.starts_with("rate_") => "倍速 speed",
                    Group::Playback if entry.id.starts_with("sleep_") => {
                        "スリープタイマー おやすみ timer"
                    }
                    Group::Playback => "リピート ループ repeat loop",
                    Group::Insights => "統計 レポート stats",
                    Group::Video => "動画 YouTube",
                    _ => "",
                };
                [
                    entry.id,
                    ja.title,
                    ja.detail,
                    en.title,
                    en.detail,
                    ja.group.label(Locale::Ja),
                    en.group.label(Locale::En),
                    aliases,
                ]
                .map(key)
                .join(" ")
            })
            .collect()
    });
    &INDEX[index]
}

fn items(group: Option<Group>, locale: Locale, video: bool, query: &str) -> Vec<LocalizedSample> {
    if group.is_none() && query.trim().is_empty() {
        return PICKS
            .iter()
            .filter_map(|id| sample(id))
            .filter(|entry| video || entry.group != Group::Video)
            .map(|entry| entry.localized(locale))
            .collect();
    }
    let query = query
        .split_whitespace()
        .map(key)
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>();
    let mut found: Vec<_> = SAMPLES
        .iter()
        .enumerate()
        .filter(|(_, entry)| video || entry.group != Group::Video)
        .filter(|(_, entry)| !query.is_empty() || group == Some(entry.group))
        .filter(|(index, _)| query.iter().all(|term| search_terms(*index).contains(term)))
        .map(|(_, entry)| entry.localized(locale))
        .collect();
    found.sort_by_key(|row| row.prompt.is_some());
    found
}

fn glyph(item: LocalizedSample) -> IconName {
    match item.group {
        Group::Sound => match item.id {
            "eq_speech" | "eq_vocal" => IconName::Mic,
            "eq_balance" => IconName::AudioWaveform,
            _ => IconName::SlidersHorizontal,
        },
        Group::Mix => match item.id {
            "rediscover" => IconName::Heart,
            "focus_25" => IconName::Timer,
            "variety" => IconName::Shuffle,
            _ => IconName::ListMusic,
        },
        Group::Playback if item.id.starts_with("sleep_") => IconName::Timer,
        Group::Playback if item.id.starts_with("rate_") => IconName::Zap,
        Group::Playback => IconName::Repeat,
        Group::Insights => IconName::ChartBar,
        Group::Discover => IconName::Compass,
        Group::Video => IconName::Clapperboard,
    }
}

fn playback_choice(step: &serde_json::Value, locale: Locale) -> Option<LocalizedSample> {
    if step["kind"] != "playback_offer" || step["id"].as_str()?.is_empty() {
        return None;
    }
    let item = sample(step["action"].as_str()?)?;
    (item.group == Group::Playback && item.prompt.is_none()).then(|| item.localized(locale))
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "status", content = "detail", rename_all = "snake_case")]
enum PlaybackExecution {
    Applying,
    Applied(String),
    Rejected(String),
    Unconfirmed(String),
}

#[derive(Clone, Copy)]
enum OfferDecision {
    Apply,
    Dismiss,
    Retry,
}

fn playback_execution(step: &Value) -> Option<PlaybackExecution> {
    serde_json::from_value(step["execution"].clone()).ok()
}

fn offer_step<'a>(messages: &'a mut [AiUiMessage], id: &str) -> Option<&'a mut Value> {
    messages
        .iter_mut()
        .rev()
        .filter_map(|m| m.step.as_mut())
        .find(|step| step["id"] == id && step["kind"] == "playback_offer")
}

fn resolve_playback(
    step: &mut Value,
    locale: Locale,
    decision: OfferDecision,
) -> Option<LocalizedSample> {
    let item = playback_choice(step, locale)?;
    let undecided = step["accepted"].is_null();
    let rejected = matches!(
        playback_execution(step),
        Some(PlaybackExecution::Rejected(_))
    );
    match decision {
        OfferDecision::Apply if undecided => {
            step["accepted"] = true.into();
        }
        OfferDecision::Dismiss if undecided || rejected => {
            step["accepted"] = false.into();
            step["execution"] = Value::Null;
            return None;
        }
        OfferDecision::Retry if rejected => {}
        _ => return None,
    }
    step["execution"] = json!(PlaybackExecution::Applying);
    Some(item)
}

fn settle_playback(step: &mut Value, result: BackendResult<ActionReply>) {
    if !matches!(playback_execution(step), Some(PlaybackExecution::Applying)) {
        return;
    }
    let outcome = match result {
        Ok(reply) => PlaybackExecution::Applied(reply.reply),
        Err(BackendError::BadRequest(reason)) => PlaybackExecution::Rejected(reason),
        Err(error) => PlaybackExecution::Unconfirmed(super::action_error(error)),
    };
    step["execution"] = json!(outcome);
}

/// The line under the title of a card, in English and Japanese. Once the action has been sent,
/// its result speaks instead.
fn offer_note(step: &Value) -> Option<(&'static str, &'static str)> {
    if playback_execution(step).is_some() {
        return None;
    }
    Some(match step["accepted"].as_bool() {
        Some(true) => ("Approved", "承認済み"),
        Some(false) => ("Dismissed", "見送りました"),
        None => (
            "Applies to playback when you select Apply.",
            "「適用」を押した時点の再生に反映します。",
        ),
    })
}

fn local_busy(store: &AppStore) -> bool {
    store.ai_busy || store.ai_eq_busy || store.ai_local_busy
}

fn decide_playback(app: &mut UltraFastApp, id: &str, decision: OfferDecision, cx: &mut AppCx<'_>) {
    if local_busy(&app.store) && !matches!(decision, OfferDecision::Dismiss) {
        return;
    }
    let locale = app.store.locale;
    let Some(step) = offer_step(&mut app.store.ai_messages, id) else {
        return;
    };
    let item = resolve_playback(step, locale, decision);
    cx.notify();
    if let Some(item) = item {
        execute(app, item.id, Some(id.to_owned()), cx);
    }
}

pub(super) fn playback_offer(
    app: &UltraFastApp,
    msg: &AiUiMessage,
    index: usize,
    cx: &AppCx<'_>,
) -> Option<Div> {
    let step = msg.step.as_ref()?;
    let item = playback_choice(step, app.store.locale)?;
    let id = step["id"].as_str()?.to_owned();
    let p = app.active_palette();
    let busy = local_busy(&app.store);
    let undecided = step["accepted"].is_null();
    let note = offer_note(step).map(|(en, ja)| app.store.t(en, ja));
    let execution = playback_execution(step);
    let retry = matches!(execution, Some(PlaybackExecution::Rejected(_)));
    let follow_up = matches!(execution, Some(PlaybackExecution::Applied(_)))
        .then(|| super::local_follow_up(item.id).and_then(sample))
        .flatten()
        .map(|entry| entry.localized(app.store.locale));
    let status = match execution {
        Some(PlaybackExecution::Applying) => Some((app.store.t("Applying…", "適用中…"), None)),
        Some(PlaybackExecution::Applied(reply)) => {
            Some((app.store.t("Applied", "適用済み"), Some(reply)))
        }
        Some(PlaybackExecution::Rejected(reason)) => Some((
            app.store.t("Could not apply", "適用できませんでした"),
            Some(reason),
        )),
        Some(PlaybackExecution::Unconfirmed(reason)) => Some((
            app.store.t(
                "Result unconfirmed. Check playback before applying this action again.",
                "実行結果を確認できませんでした。再度適用する前に再生状態を確認してください。",
            ),
            Some(reason),
        )),
        None => None,
    };
    let dismiss = || {
        let id = id.clone();
        Button::new(("dismiss-playback-offer", index))
            .small()
            .ghost()
            .label(app.store.t("Dismiss", "見送る"))
            .on_click(cx.listener(move |app, _, _, cx| {
                decide_playback(app, &id, OfferDecision::Dismiss, cx);
            }))
    };
    Some(
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.accent).alpha(0.38))
            .bg(rgb(p.accent).alpha(0.08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_color(rgb(p.foreground))
                    .child(icon(glyph(item)).small())
                    .child(item.title),
            )
            .when_some(note, |card, note| {
                card.child(
                    div()
                        .text_xs()
                        .text_color(rgb(p.secondary_text))
                        .child(note),
                )
            })
            .when_some(status, |card, (label, details)| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_sm()
                        .child(label)
                        .when_some(details, |status, details| {
                            status.child(div().text_xs().child(details))
                        }),
                )
            })
            .when(retry, |card| {
                let id = id.clone();
                card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new(("retry-playback-offer", index))
                                .small()
                                .label(app.store.t("Retry this action", "この操作を再試行"))
                                .disabled(busy)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    decide_playback(app, &id, OfferDecision::Retry, cx);
                                })),
                        )
                        .child(dismiss()),
                )
            })
            .when_some(follow_up, |card, action| {
                card.child(
                    div().flex().flex_wrap().child(
                        Button::new(("playback-offer-follow-up", index))
                            .small()
                            .label(action.title)
                            .disabled(busy)
                            .on_click(cx.listener(move |app, _, _, cx| choose(app, action, cx))),
                    ),
                )
            })
            .when(undecided, |card| {
                let id = id.clone();
                card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new(("apply-playback-offer", index))
                                .small()
                                .primary()
                                .label(app.store.t("Apply", "適用"))
                                .disabled(busy)
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    decide_playback(app, &id, OfferDecision::Apply, cx);
                                })),
                        )
                        .child(dismiss()),
                )
            }),
    )
}

pub(super) fn choose(app: &mut UltraFastApp, item: LocalizedSample, cx: &mut AppCx<'_>) {
    if local_busy(&app.store) {
        return;
    }
    app.store.copilot_tab = CopilotTab::Chat;
    if let Some(prompt) = item.prompt {
        return send(app, prompt.into(), cx);
    }
    let id = item.id;
    app.store.push_ai(AiUiMessage {
        role: "user".into(),
        text: item.title.into(),
        step: Some(json!({"kind":"local_request","action":id})),
    });
    execute(app, id, None, cx);
}

fn execute(app: &mut UltraFastApp, id: &'static str, offer: Option<String>, cx: &mut AppCx<'_>) {
    let request = ActionRequest {
        action: id.into(),
        locale: Some(app.store.locale.code().into()),
        publish: false,
        run_id: None,
        suggest_only: false,
    };
    app.store.ai_local_busy = true;
    run_backend_result(
        app,
        move |backend| async move { backend.ai_action(request).await },
        move |app, result, cx| {
            app.store.ai_local_busy = false;
            if let Some(offer) = offer {
                if let Some(step) = offer_step(&mut app.store.ai_messages, &offer) {
                    settle_playback(step, result);
                }
                return;
            }
            match result {
                Ok(reply) => {
                    if let Some(card) = reply.card() {
                        app.store.apply_ws_event(WsEvent::AiStep(card));
                    } else {
                        app.store.push_ai(AiUiMessage {
                            role: "assistant".into(),
                            text: reply.reply,
                            step: Some(json!({"kind":"local_result","action":id})),
                        });
                    }
                }
                Err(error) => app.store.push_ai(AiUiMessage {
                    role: "assistant".into(),
                    text: super::action_error(error),
                    step: Some(json!({"kind":"local_error","action":id})),
                }),
            }
            cx.notify();
        },
        cx,
    );
    cx.notify();
}

pub(super) fn edit_prompt(
    app: &mut UltraFastApp,
    text: &str,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) {
    let input = super::chat_input(app, window, cx);
    if !input.read(cx).value().trim().is_empty() {
        app.store.toast(
            "info",
            app.store.t(
                "Finish your draft before editing another prompt.",
                "入力中のメッセージを送信するか消去してから編集してください。",
            ),
        );
    } else {
        app.store.ai_reply_context = None;
        input.update(cx, |s, cx| s.set_value(text.to_owned(), window, cx));
    }
    app.store.copilot_tab = CopilotTab::Chat;
    let focus = input.read(cx).focus_handle(cx);
    window.defer(cx, move |window, cx| focus.focus(window, cx));
    cx.notify();
}

fn highlight(app: &UltraFastApp, item: LocalizedSample, cx: &AppCx<'_>) -> Div {
    let p = app.active_palette();
    let color = rgb(p.accent);
    let secondary = rgb(p.secondary_accent);
    let snap = &app.store.playback;
    let track = snap
        .current_track
        .as_ref()
        .map(|t| &t.title)
        .or_else(|| snap.current_video.as_ref().map(|v| &v.title))
        .filter(|s| !s.trim().is_empty());
    let title = track.map_or_else(
        || {
            app.store
                .t(
                    "Play a song to measure its sound",
                    "曲を再生すると原音を解析できます",
                )
                .to_owned()
        },
        Clone::clone,
    );
    let bars = div()
        .flex()
        .items_center()
        .gap(px(3.))
        .flex_shrink_0()
        .children(
            [10., 17., 30., 21., 44., 27., 37., 17., 25., 12.]
                .into_iter()
                .enumerate()
                .map(|(i, h)| {
                    div().rounded_full().w(px(4.)).h(px(h)).bg(if i < 5 {
                        color
                    } else {
                        secondary
                    }
                    .alpha(0.88))
                }),
        );
    let disabled = busy(&app.store);
    div().flex_shrink_0().pb_2().child(
        div()
            .id("copilot-track-eq")
            .w_full()
            .flex()
            .items_center()
            .gap_3()
            .rounded(px(corners(&p).panel))
            .bg(linear_gradient(
                118.,
                linear_color_stop(color.alpha(0.16), 0.),
                linear_color_stop(secondary.alpha(0.11), 1.),
            ))
            .px_4()
            .py_3()
            .border_1()
            .border_color(color.alpha(0.38))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().text_color(color).truncate().child(title))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(p.foreground))
                            .child(
                                app.store
                                    .t("Tailor EQ to this track", "この曲に合わせてEQを調整"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(p.secondary_text))
                            .child(app.store.t(
                                "Measure locally, then listen for 20 seconds.",
                                "端末内で解析して、20秒間聴き比べられます。",
                            )),
                    ),
            )
            .child(bars)
            .child(icon(IconName::ChevronRight).small().text_color(color))
            .when(!disabled, |row| {
                row.cursor_pointer()
                    .hover(move |el| el.border_color(color).bg(color.alpha(0.22)))
                    .on_click(cx.listener(move |app, _, _, cx| choose(app, item, cx)))
            }),
    )
}

fn busy(store: &AppStore) -> bool {
    store.ai_busy || store.ai_local_busy || store.ai_eq_busy
}

fn row(app: &UltraFastApp, item: LocalizedSample, cx: &AppCx<'_>) -> Div {
    let p = app.active_palette();
    let ai = item.prompt.is_some();
    let hue = rgb(if ai { p.secondary_accent } else { p.accent });
    div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .mx(px(-OUTSET))
        .child(
            div()
                .id(format!("pilot-{}", item.id))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap_3()
                .rounded(px(corners(&p).control))
                .px(px(OUTSET))
                .py(px(space::S))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(SLIM_COVER))
                        .rounded(px(corners(&p).thumb))
                        .bg(hue.alpha(0.11))
                        .flex_shrink_0()
                        .child(icon(glyph(item)).small().text_color(hue)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .truncate()
                                .text_sm()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(rgb(p.foreground))
                                .child(item.title),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(rgb(p.secondary_text))
                                .child(item.detail),
                        ),
                )
                .child(
                    icon(if ai {
                        IconName::Sparkles
                    } else {
                        IconName::ChevronRight
                    })
                    .small()
                    .text_color(hue),
                )
                .when(!busy(&app.store), |row| {
                    row.cursor_pointer()
                        .hover(move |e| e.bg(hue.alpha(0.10)))
                        .on_click(cx.listener(move |app, _, _, cx| choose(app, item, cx)))
                }),
        )
        .when_some(item.prompt, |el, text| {
            el.child(
                Button::new(format!("edit-{}", item.id))
                    .small()
                    .ghost()
                    .label(app.store.t("Edit", "編集"))
                    .disabled(busy(&app.store))
                    .on_click(
                        cx.listener(move |app, _, window, cx| edit_prompt(app, text, window, cx)),
                    ),
            )
        })
}

fn find(
    drawer: &Entity<Drawer>,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) {
    if drawer.read(cx).finder.is_some() {
        drawer.update(cx, |ui, _| {
            ui.finder = None;
            ui.gallery_scroll.set_offset(Default::default())
        });
    } else {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let weak = drawer.downgrade();
        cx.subscribe_in(
            &input,
            window,
            move |app, input, event: &InputEvent, window, cx| {
                let Some(ui) = weak.upgrade() else { return };
                match event {
                    InputEvent::Change => {
                        ui.read(cx).gallery_scroll.set_offset(Default::default());
                        cx.notify();
                    }
                    InputEvent::PressEnter { shift: false, .. }
                        if !busy(&app.store) && !input.read(cx).is_composing() =>
                    {
                        let query = input.read(cx).value();
                        if query.trim().is_empty() {
                            return;
                        }
                        let matches = items(
                            ui.read(cx).group,
                            app.store.locale,
                            app.store.config.youtube_axis_enabled,
                            &query,
                        );
                        if let [only] = matches.as_slice() {
                            if let Some(prompt) = only.prompt {
                                edit_prompt(app, prompt, window, cx)
                            } else {
                                choose(app, *only, cx)
                            }
                        }
                    }
                    _ => {}
                }
            },
        )
        .detach();
        input.read(cx).focus_handle(cx).focus(window, cx);
        drawer.update(cx, |ui, _| ui.finder = Some(input));
    }
    cx.notify();
}

pub(super) fn render(app: &UltraFastApp, drawer: &Entity<Drawer>, cx: &AppCx<'_>) -> Div {
    let p = app.active_palette();
    let state = drawer.read(cx);
    let group = state.group;
    let finder = state.finder.clone();
    let text = finder
        .as_ref()
        .map(|q| q.read(cx).value().to_string())
        .unwrap_or_default();
    let video = app.store.config.youtube_axis_enabled;
    let locale = app.store.locale;
    let rows = items(group, locale, video, &text);
    let scroll = state.gallery_scroll.clone();
    let placeholder = app.store.t("Find a sample…", "サンプルを検索…");
    let find_ui = drawer.clone();
    let mut list = div().flex().flex_col().gap(px(2.));
    let mut previous = None;
    for item in rows.iter().copied() {
        let ai = item.prompt.is_some();
        if previous != Some(ai) {
            let (color, label) = if ai {
                (
                    p.secondary_accent,
                    app.store.t(
                        "Ask AI  ·  Select to send, or edit first",
                        "AI に依頼  ·  選んで送信、または先に編集",
                    ),
                )
            } else {
                (
                    p.accent,
                    app.store.t(
                        "On this device  ·  No AI connection needed",
                        "端末内  ·  AI 接続なしで使えます",
                    ),
                )
            };
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt(px(space::S))
                    .pb(px(space::XS))
                    .text_xs()
                    .text_color(rgb(p.secondary_text))
                    .child(div().rounded_full().size(px(6.)).bg(rgb(color)))
                    .child(label),
            );
            previous = Some(ai);
        }
        list = list.child(if item.id == "eq_balance" {
            highlight(app, item, cx)
        } else {
            row(app, item, cx)
        });
    }
    if rows.is_empty() {
        list = list.child(
            div()
                .p_4()
                .text_sm()
                .text_color(rgb(p.secondary_text))
                .child(app.store.t(
                    "No matches. Try a shorter phrase.",
                    "見つかりません。短い言葉で試してください。",
                )),
        );
    }
    let controls = div()
        .flex()
        .px(px(space::L))
        .py(px(space::XS))
        .items_center()
        .gap(px(space::XS))
        .flex_shrink_0()
        .when_some(finder.clone(), |el, input| {
            el.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&input).small().aria_label(placeholder)),
            )
            .when(!text.is_empty(), |v| {
                v.child(div().text_xs().text_color(rgb(p.secondary_text)).child(
                    if let [only] = rows.as_slice() {
                        if only.prompt.is_some() {
                            app.store.t("Enter to edit", "Enter で編集").to_owned()
                        } else {
                            app.store.t("Enter to run", "Enter で実行").to_owned()
                        }
                    } else {
                        rows.len().to_string()
                    },
                ))
            })
        })
        .when(finder.is_none(), |el| {
            el.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .ml(px(-space::S))
                    .gap(px(space::HAIR))
                    .items_center()
                    .children(
                        std::iter::once(None)
                            .chain(
                                Group::ALL
                                    .into_iter()
                                    .filter(|&g| g != Group::Video || video)
                                    .map(Some),
                            )
                            .enumerate()
                            .map(|(i, section)| {
                                let drawer = drawer.clone();
                                let selected = group == section;
                                let accent = rgb(p.accent);
                                div()
                                    .id(("copilot-group", i))
                                    .h(px(28.))
                                    .px(px(space::S))
                                    .flex()
                                    .items_center()
                                    .rounded(px(corners(&p).control))
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .text_color(if selected {
                                        accent
                                    } else {
                                        rgb(p.secondary_text)
                                    })
                                    .when(selected, |v| {
                                        v.bg(accent.alpha(0.14))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                    })
                                    .hover(move |s| s.bg(accent.alpha(0.1)))
                                    .child(section.map_or_else(
                                        || app.store.t("Picks", "おすすめ"),
                                        |s| s.label(locale),
                                    ))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        drawer.update(cx, |state, _| {
                                            state.group = section;
                                            state.gallery_scroll.set_offset(Default::default())
                                        });
                                        cx.notify();
                                    }))
                            }),
                    ),
            )
        })
        .child(
            Button::new("copilot-find")
                .small()
                .ghost()
                .selected(finder.is_some())
                .icon(icon(if finder.is_some() {
                    IconName::X
                } else {
                    IconName::Search
                }))
                .tooltip(if finder.is_some() {
                    app.store.t("Close search", "検索を閉じる")
                } else {
                    placeholder
                })
                .on_click(
                    cx.listener(move |_, _, window, cx| find(&find_ui, placeholder, window, cx)),
                ),
        );
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(controls)
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(
                    div()
                        .id("copilot-samples")
                        .track_scroll(&scroll)
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(space::L))
                        .pb(px(space::XL))
                        .child(list),
                )
                // What goes on below fades instead of being cut in two. Glass has no colour of
                // its own to fade to.
                .when(crate::glass::glass_mode(app).is_none(), |pane| {
                    let surface = crate::views::settings::panel_surface(app, cx);
                    pane.child(div().absolute().bottom_0().w_full().h(px(space::XL)).bg(
                        linear_gradient(
                            180.,
                            linear_color_stop(surface.opacity(0.), 0.),
                            linear_color_stop(surface, 1.),
                        ),
                    ))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_sample_has_a_page_and_the_featured_mix_needs_no_model() {
        for lang in Locale::all() {
            for item in SAMPLES {
                let page = items(Some(item.group), lang, true, "");
                assert!(page.iter().any(|row| row.id == item.id));
                assert!(
                    page.windows(2)
                        .all(|pair| pair[0].prompt.is_none() || pair[1].prompt.is_some())
                );
            }
            let picks = items(None, lang, true, "");
            assert_eq!(picks.len(), PICKS.len());
            assert_eq!(picks[0].id, "eq_balance");
            assert!(
                picks
                    .iter()
                    .any(|s| s.id == "focus_25" && s.prompt.is_none())
            );
        }
    }

    #[test]
    fn picks_feature_one_track_match_and_leave_dock_actions_in_playback() {
        let picks = items(None, Locale::Ja, true, "");
        assert_eq!(
            picks
                .iter()
                .filter(|item| super::super::TRACK_MATCHES
                    .iter()
                    .any(|(id, _, _)| *id == item.id))
                .count(),
            1
        );
        let playback = items(Some(Group::Playback), Locale::Ja, true, "");
        for id in [
            "loop_off",
            "rate_normal",
            "rate_fast",
            "sleep_off",
            "sleep_end",
            "sleep_15",
        ] {
            assert!(!picks.iter().any(|item| item.id == id));
            assert!(playback.iter().any(|item| item.id == id));
        }
    }

    #[test]
    fn playback_cards_use_the_catalog_and_resolve_only_once_by_offer_id() {
        let message = |id: &str, action: &str| AiUiMessage {
            role: "assistant".into(),
            text: String::new(),
            step: Some(json!({"kind":"playback_offer","id":id,"action":action,"title":"forged"})),
        };
        let mut messages = [message("one", "sleep_25"), message("two", "rate_fast")];
        assert!(offer_step(&mut messages, "missing").is_none());
        let two = offer_step(&mut messages, "two").unwrap();
        assert!(resolve_playback(two, Locale::Ja, OfferDecision::Dismiss).is_none());
        assert!(resolve_playback(two, Locale::Ja, OfferDecision::Apply).is_none());
        assert_eq!(two["accepted"], false);
        let one = offer_step(&mut messages, "one").unwrap();
        let item = resolve_playback(one, Locale::Ja, OfferDecision::Apply).unwrap();
        assert_eq!(item.title, "25分で止める");
        assert_eq!(one["accepted"], true);
        assert!(resolve_playback(one, Locale::Ja, OfferDecision::Apply).is_none());
        for bad in ["ask_practice", "eq_vocal", "unknown", "focus_25"] {
            let mut bad_message = message("x", bad);
            let step = bad_message.step.as_mut().unwrap();
            assert!(resolve_playback(step, Locale::En, OfferDecision::Apply).is_none());
        }
    }

    #[test]
    fn rejected_playback_requires_a_retry_and_keeps_its_approval() {
        let mut step = json!({"kind":"playback_offer","id":"offer","action":"sleep_25"});
        resolve_playback(&mut step, Locale::En, OfferDecision::Apply).unwrap();
        assert!(resolve_playback(&mut step, Locale::En, OfferDecision::Retry).is_none());
        settle_playback(&mut step, Err(BackendError::bad_request("precondition")));
        assert_eq!(step["accepted"], true);
        assert!(matches!(
            playback_execution(&step),
            Some(PlaybackExecution::Rejected(reason)) if reason == "precondition"
        ));
        assert!(resolve_playback(&mut step, Locale::En, OfferDecision::Apply).is_none());
        let action = resolve_playback(&mut step, Locale::En, OfferDecision::Retry).unwrap();
        assert_eq!(action.id, "sleep_25");
        settle_playback(
            &mut step,
            Ok(ActionReply {
                action: action.id.into(),
                reply: "Timer set".into(),
                eq: None,
                proposal: None,
            }),
        );
        assert!(matches!(
            playback_execution(&step),
            Some(PlaybackExecution::Applied(reply)) if reply == "Timer set"
        ));
        assert!(resolve_playback(&mut step, Locale::En, OfferDecision::Retry).is_none());
    }

    #[test]
    fn a_failed_playback_card_is_not_called_approved_and_can_be_dismissed() {
        let note = |step: &Value| offer_note(step).map(|(en, _)| en);
        let mut step = json!({"kind":"playback_offer","id":"offer","action":"sleep_25"});
        assert!(note(&step).is_some_and(|note| note.contains("select Apply")));
        resolve_playback(&mut step, Locale::En, OfferDecision::Apply).unwrap();
        assert_eq!(note(&step), None);
        settle_playback(&mut step, Err(BackendError::bad_request("precondition")));
        assert_eq!(note(&step), None);

        assert!(resolve_playback(&mut step, Locale::En, OfferDecision::Dismiss).is_none());
        assert_eq!(note(&step), Some("Dismissed"));
        assert!(playback_execution(&step).is_none());
        assert!(resolve_playback(&mut step, Locale::En, OfferDecision::Retry).is_none());
    }

    #[test]
    fn unconfirmed_playback_cannot_be_resent_from_the_same_card() {
        let mut step = json!({"kind":"playback_offer","id":"offer","action":"sleep_25"});
        resolve_playback(&mut step, Locale::En, OfferDecision::Apply).unwrap();
        settle_playback(&mut step, Err(BackendError::internal("response lost")));
        assert_eq!(step["accepted"], true);
        assert!(matches!(
            playback_execution(&step),
            Some(PlaybackExecution::Unconfirmed(_))
        ));
        for decision in [
            OfferDecision::Retry,
            OfferDecision::Apply,
            OfferDecision::Dismiss,
        ] {
            assert!(resolve_playback(&mut step, Locale::En, decision).is_none());
        }
        assert_eq!(step["accepted"], true);
    }

    #[test]
    fn bilingual_search_understands_width_kana_and_cli_ids() {
        for (term, want) in [
            ("ＥＱ ＶＯＣＡＬ", "eq_vocal"),
            ("たいまー ２５", "sleep_25"),
            ("Loop-Last-10", "loop_last_10"),
            ("歌声", "eq_vocal"),
            ("ﾌﾟﾚｲﾘｽﾄ", "focus_25"),
        ] {
            for lang in Locale::all() {
                let result = items(None, lang, true, term);
                assert!(result.iter().any(|s| s.id == want), "{term}");
            }
        }
        assert_eq!(items(None, Locale::Ja, true, "sleep_25").len(), 1);
    }

    #[test]
    fn search_crosses_categories_but_honors_video_setting() {
        assert!(
            items(Some(Group::Video), Locale::Ja, true, "歌声")
                .iter()
                .any(|s| s.id == "eq_vocal")
        );
        assert!(
            items(None, Locale::En, true, "SLEEP 25")
                .iter()
                .any(|s| s.id == "sleep_25")
        );
        for query in ["", "video", "official_mv"] {
            assert!(
                items(None, Locale::En, false, query)
                    .iter()
                    .all(|s| s.group != Group::Video)
            );
        }
    }
}
