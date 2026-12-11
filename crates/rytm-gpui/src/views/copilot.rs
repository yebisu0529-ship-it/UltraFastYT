use gpui::prelude::FluentBuilder as _;
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use gpui::{
    Animation, AnimationExt, AppContext, ClipboardItem, Context, Div, Entity, Focusable,
    InteractiveElement, IntoElement, ObjectFit, ParentElement, ScrollHandle,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, img, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable, StyledExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    spinner::Spinner,
    text::TextView,
};
use rytm_core::{ApprovePlaylistProposalRequest, PlaylistProposalTarget};
use serde_json::{Value, json};

use crate::{
    app::{ControlAction, UltraFastApp},
    components::loading,
    http_client::track_cover_url,
    icons::{IconName, icon},
    state::{AiUiMessage, CopilotTab, MusicView, ProposalUiState, ProposalUiStatus},
};

type AppCx<'a> = Context<'a, UltraFastApp>;

const PROVIDERS: &[(&str, &str)] = &[
    ("codex_cli", "Codex CLI"),
    ("openai_api", "OpenAI"),
    ("ollama", "Ollama"),
    ("custom_openai_compatible", "Custom"),
];

static RUN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct Drawer {
    scroll: ScrollHandle,
    last_message: Option<(usize, String)>,
    expanded: HashSet<String>,
}

#[derive(Default)]
struct Connection {
    requested: bool,
    loaded_provider: Option<String>,
    busy: bool,
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn run_id(message: &AiUiMessage) -> Option<&str> {
    field(message.step.as_ref()?, "run_id")
}

fn latest_run(app: &UltraFastApp) -> Option<&str> {
    app.store
        .ai_messages
        .iter()
        .rev()
        .find(|msg| msg.role == "user")
        .and_then(run_id)
}

fn send(app: &mut UltraFastApp, prompt: String, cx: &mut AppCx<'_>) {
    if prompt.trim().is_empty() || app.store.ai_busy {
        return;
    }
    let id = format!(
        "gpui-{}-{}",
        std::process::id(),
        RUN_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    if app.store.ai_messages.len() >= 256 {
        app.store.ai_messages.remove(0);
    }
    app.store.ai_messages.push(AiUiMessage {
        role: "user".into(),
        text: prompt.clone(),
        step: Some(json!({ "run_id": id })),
    });
    app.store.ai_busy = true;
    let request_id = id.clone();
    let cancelled = app.store.t("AI run cancelled", "AI の処理を中止しました");
    app.run_backend(
        move |backend| async move { Ok(backend.ai_run(prompt, Some(request_id), None).await) },
        move |app, result, _| {
            if latest_run(app) != Some(&id) {
                return;
            }
            app.store.ai_busy = false;
            let text = match result {
                Ok(result) if result["cancelled"] == true => cancelled.to_owned(),
                Ok(result) => field(&result, "reply").unwrap_or_default().to_owned(),
                Err(error) => error.to_string(),
            };
            if !text.is_empty() {
                if let Some(existing) = app.store.ai_messages.iter_mut().find(|msg| {
                    run_id(msg) == Some(&id)
                        && msg.step.as_ref().and_then(|step| field(step, "kind")) == Some("final")
                }) {
                    existing.text = text;
                } else {
                    if app.store.ai_messages.len() >= 256 {
                        app.store.ai_messages.remove(0);
                    }
                    app.store.ai_messages.push(AiUiMessage {
                        role: "assistant".into(),
                        text,
                        step: Some(json!({ "run_id": id, "kind": "final", "full_reply": true })),
                    });
                }
            }
        },
        cx,
    );
    cx.notify();
}

fn send_draft(
    app: &mut UltraFastApp,
    input: &Entity<TextareaState>,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) {
    let state = input.read(cx);
    let prompt = state.value().trim().to_owned();
    if state.is_composing() || prompt.is_empty() || app.store.ai_busy {
        return;
    }
    input.update(cx, |input, cx| input.set_value("", window, cx));
    send(app, prompt, cx);
}

fn chat_input(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) -> Entity<TextareaState> {
    if let Some(input) = &app.store.copilot_input {
        return input.clone();
    }
    let placeholder = app.store.t(
        "Ask about music or playback…",
        "音楽や再生について聞いてみる…",
    );
    let input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(2, 5)
            .submit_on_enter(true)
            .placeholder(placeholder)
    });
    cx.subscribe_in(&input, window, |app, input, event, window, cx| {
        if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
            send_draft(app, input, window, cx);
        }
    })
    .detach();
    app.store.copilot_input = Some(input.clone());
    input
}

fn tool_key(step: &Value) -> String {
    let run = field(step, "run_id").unwrap_or_default();
    let call = field(step, "call_id")
        .map(str::to_owned)
        .unwrap_or_else(|| step["step"].as_u64().unwrap_or_default().to_string());
    format!("{run}/{call}")
}

fn approve_proposal(
    app: &mut UltraFastApp,
    proposal_id: String,
    start_playback: bool,
    cx: &mut AppCx<'_>,
) {
    let Some(entry) = app.store.ai_proposals.get_mut(&proposal_id) else {
        return;
    };
    if matches!(
        entry.status,
        ProposalUiStatus::Applying | ProposalUiStatus::Approved { .. } | ProposalUiStatus::Dismissed
    ) || entry.proposal.tracks.is_empty()
    {
        return;
    }
    let proposal = entry.proposal.clone();
    entry.status = ProposalUiStatus::Applying;
    cx.notify();

    let req = ApprovePlaylistProposalRequest {
        proposal_id: Some(proposal.proposal_id.clone()),
        name: proposal.name,
        description: proposal.description,
        target: proposal.target,
        privacy: Some(proposal.privacy),
        tracks: proposal.tracks,
        start_playback,
    };
    app.run_backend(
        move |backend| async move {
            match backend.ai_approve_playlist(req).await {
                Ok(res) => {
                    let playlists = backend.list_playlists().await.ok();
                    Ok(Ok((res, playlists)))
                }
                Err(err) => Ok(Err(err.to_string())),
            }
        },
        move |app, outcome, cx| {
            match outcome {
                Ok((res, playlists)) => {
                    if let Some(playlists) = playlists {
                        app.store.playlists = playlists;
                    }
                    if let Some(snap) = res.snapshot.clone() {
                        app.store.set_playback(snap);
                    }
                    if let Some(entry) = app.store.ai_proposals.get_mut(&proposal_id) {
                        entry.status = ProposalUiStatus::Approved {
                            playlist_id: res.playlist_id,
                            started_playback: res.started_playback,
                        };
                    }
                    app.store.toast(
                        "success",
                        if start_playback {
                            app.store.t(
                                "Playlist created and playback started",
                                "プレイリストを作成して再生を開始しました",
                            )
                        } else {
                            app.store
                                .t("Playlist saved to library", "プレイリストを保存しました")
                        },
                    );
                }
                Err(err) => {
                    if let Some(entry) = app.store.ai_proposals.get_mut(&proposal_id) {
                        entry.status = ProposalUiStatus::Error(err.clone());
                    }
                    app.store.toast("error", err);
                }
            }
            cx.notify();
        },
        cx,
    );
}

fn render_proposal_card(
    app: &UltraFastApp,
    entry: &ProposalUiState,
    index: usize,
    scale_factor: f32,
    cx: &AppCx<'_>,
) -> Div {
    let theme = cx.theme();
    let proposal = &entry.proposal;
    let proposal_id = proposal.proposal_id.clone();
    let is_pending = matches!(
        entry.status,
        ProposalUiStatus::Pending | ProposalUiStatus::Error(_)
    );
    let can_remove = is_pending && proposal.tracks.len() > 1;
    let target_badge = match proposal.target {
        PlaylistProposalTarget::Local => app.store.t("Local Playlist", "ローカルプレイリスト"),
        PlaylistProposalTarget::YoutubeCloud => app.store.t("YouTube Music", "YouTube Music"),
    };
    let track_count_label = format!(
        "{} {}",
        proposal.tracks.len(),
        app.store.t("tracks", "曲")
    );

    let mut card = div()
        .rounded_lg()
        .border_1()
        .border_color(theme.accent)
        .bg(theme.popover)
        .p_3()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .flex_1()
                        .child(icon(IconName::ListMusic).small().text_color(theme.accent))
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .truncate()
                                .child(proposal.name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(theme.muted)
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(target_badge),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(track_count_label),
                        ),
                ),
        );

    let subtitle = proposal
        .rationale
        .as_deref()
        .or(proposal.description.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(sub) = subtitle {
        card = card.child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(sub.to_owned()),
        );
    }

    card = card.child(
        div()
            .id(("proposal-list", index))
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(220.))
            .overflow_y_scroll()
            .children(proposal.tracks.iter().enumerate().map(|(t_idx, track)| {
                let rm_pid = proposal_id.clone();
                let rm_tid = track.id.clone();
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1p5()
                    .py_1()
                    .rounded_sm()
                    .hover(|v| v.bg(theme.muted));
                if let Some(url) = track_cover_url(track, 28.0, scale_factor) {
                    row = row.child(
                        img(url)
                            .w(px(28.))
                            .h(px(28.))
                            .rounded_sm()
                            .object_fit(ObjectFit::Cover)
                            .flex_shrink_0(),
                    );
                } else {
                    row = row.child(
                        div()
                            .w(px(28.))
                            .h(px(28.))
                            .rounded_sm()
                            .bg(theme.muted)
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(icon(IconName::Music).small()),
                    );
                }
                row = row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_xs().truncate().child(track.title.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(track.artist.clone()),
                        ),
                );
                if can_remove {
                    row = row.child(
                        Button::new(("rm-proposal-track", index * 1000 + t_idx))
                            .xsmall()
                            .ghost()
                            .label("×")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if let Some(entry) = app.store.ai_proposals.get_mut(&rm_pid)
                                    && entry.proposal.tracks.len() > 1
                                {
                                    entry.proposal.tracks.retain(|t| t.id != rm_tid);
                                    cx.notify();
                                }
                            })),
                    );
                }
                row
            })),
    );

    if let ProposalUiStatus::Error(err) = &entry.status {
        card = card.child(div().text_xs().text_color(theme.danger).child(err.clone()));
    }

    let footer = match &entry.status {
        ProposalUiStatus::Pending | ProposalUiStatus::Error(_) => {
            let play_pid = proposal_id.clone();
            let save_pid = proposal_id.clone();
            let dismiss_pid = proposal_id;
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Button::new(("approve-play-proposal", index))
                        .small()
                        .primary()
                        .icon(IconName::Play)
                        .label(app.store.t("Approve & Play", "承認して再生開始"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            approve_proposal(app, play_pid.clone(), true, cx);
                        })),
                )
                .child(
                    Button::new(("save-only-proposal", index))
                        .small()
                        .label(app.store.t("Save Only", "保存のみ"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            approve_proposal(app, save_pid.clone(), false, cx);
                        })),
                )
                .child(
                    Button::new(("dismiss-proposal", index))
                        .small()
                        .ghost()
                        .label(app.store.t("Dismiss", "却下"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(entry) = app.store.ai_proposals.get_mut(&dismiss_pid) {
                                entry.status = ProposalUiStatus::Dismissed;
                                cx.notify();
                            }
                        })),
                )
        }
        ProposalUiStatus::Applying => div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(Spinner::new().small())
            .child(
                app.store
                    .t("Creating playlist…", "プレイリストを作成中…"),
            ),
        ProposalUiStatus::Approved {
            started_playback, ..
        } => {
            let label = if *started_playback {
                app.store.t("Saved & Playing", "作成して再生中")
            } else {
                app.store.t("Saved to Library", "保存完了")
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .text_color(theme.primary)
                        .child(icon(IconName::Check).small())
                        .child(label),
                )
                .child(
                    Button::new(("open-player-proposal", index))
                        .small()
                        .label(app.store.t("Open Player", "プレイヤーを開く"))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.dispatch(ControlAction::Music(MusicView::Stage), window, cx);
                        })),
                )
        }
        ProposalUiStatus::Dismissed => div()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(app.store.t("Dismissed", "却下済み")),
    };

    card.child(footer)
}

fn message_stack(
    app: &UltraFastApp,
    drawer: &Entity<Drawer>,
    scale_factor: f32,
    cx: &AppCx<'_>,
) -> Div {
    let theme = cx.theme();
    let messages = &app.store.ai_messages;
    let mut last_tools = HashMap::new();
    let mut full_replies = HashSet::new();
    for (index, msg) in messages.iter().enumerate() {
        if let Some(step) = &msg.step {
            if matches!(field(step, "kind"), Some("tool_start" | "tool_result")) {
                last_tools.insert(tool_key(step), index);
            }
            if step["full_reply"] == true {
                full_replies.insert(run_id(msg));
            }
        }
    }
    let text_color = theme.muted_foreground;
    let muted = theme.muted;
    let user_bg = theme.accent;
    let border = theme.border;
    let primary = theme.primary;
    let danger = theme.danger;
    div()
        .flex()
        .flex_col()
        .gap_3()
        .children(messages.iter().enumerate().filter_map(|(index, msg)| {
            let kind = msg.step.as_ref().and_then(|step| field(step, "kind"));
            if kind == Some("playlist_proposal") {
                let proposal_id = msg
                    .step
                    .as_ref()
                    .and_then(|step| step.get("proposal"))
                    .and_then(|proposal| field(proposal, "proposal_id"));
                if let Some(id) = proposal_id
                    && let Some(entry) = app.store.ai_proposals.get(id)
                {
                    return Some(render_proposal_card(app, entry, index, scale_factor, cx));
                }
                return None;
            }
            if let Some(step) = &msg.step
                && matches!(kind, Some("tool_start" | "tool_result"))
            {
                let key = tool_key(step);
                if last_tools.get(&key) != Some(&index) {
                    return None;
                }
                let expanded = drawer.read(cx).expanded.contains(&key);
                let card = drawer.clone();
                let pending = kind == Some("tool_start") && app.store.ai_busy;
                let failed = step["detail"]["ok"] == false;
                let detail = step.get("detail").filter(|value| !value.is_null());
                let blocked = detail
                    .and_then(|value| field(value, "error"))
                    .is_some_and(|error| error.starts_with("AI Settings blocks this action"));
                let badge = match (pending, failed, kind) {
                    (true, _, _) => Spinner::new().small().into_any_element(),
                    (_, true, _) => icon(IconName::CircleAlert)
                        .small()
                        .text_color(danger)
                        .into_any_element(),
                    (_, _, Some("tool_result")) => icon(IconName::Check)
                        .small()
                        .text_color(primary)
                        .into_any_element(),
                    _ => icon(IconName::Minus).small().into_any_element(),
                };
                let name = field(step, "tool_name").unwrap_or("Tool").to_owned();
                return Some(
                    div()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .child(
                            div()
                                .id(("tool-card", index))
                                .px_3()
                                .py_2()
                                .flex()
                                .items_center()
                                .gap_2()
                                .cursor_pointer()
                                .hover(|view| view.bg(muted))
                                .child(badge)
                                .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
                                .child(
                                    icon(if expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .small(),
                                )
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    card.update(cx, |state, cx| {
                                        if !state.expanded.remove(&key) {
                                            state.expanded.insert(key.clone());
                                        }
                                        cx.notify();
                                    })
                                })),
                        )
                        .when(blocked, |view| {
                            view.child(div().px_3().pb_2().text_xs().text_color(danger).child(
                                app.store.t(
                                    "AI safety settings blocked this action.",
                                    "AI の安全設定により、この操作は実行されませんでした。",
                                ),
                            ))
                        })
                        .when(expanded, |view| {
                            view.child(
                                div()
                                    .px_3()
                                    .pb_3()
                                    .text_xs()
                                    .text_color(text_color)
                                    .child(msg.text.clone())
                                    .when_some(detail, |view, detail| {
                                        view.child(
                                            div().pt_2().child(
                                                serde_json::to_string_pretty(detail)
                                                    .unwrap_or_default(),
                                            ),
                                        )
                                    }),
                            )
                        }),
                );
            }
            if msg.text.is_empty()
                || (kind == Some("final")
                    && msg
                        .step
                        .as_ref()
                        .is_some_and(|step| step["full_reply"] != true)
                    && full_replies.contains(&run_id(msg)))
            {
                return None;
            }
            let user = msg.role == "user";
            Some(
                div().flex().when(user, |view| view.justify_end()).child(
                    div()
                        .max_w(gpui::relative(0.94))
                        .min_w_0()
                        .rounded_lg()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .bg(if user { user_bg } else { muted })
                        .when(user, |view| view.child(msg.text.clone()))
                        .when(!user, |view| {
                            view.child(
                                TextView::markdown(("copilot-reply", index), msg.text.clone())
                                    .link(|_, _| None)
                                    .image_source(|_| {
                                        gpui::ImageSource::Custom(Arc::new(|_, _| None))
                                    }),
                            )
                        }),
                ),
            )
        }))
}

fn chat(
    app: &UltraFastApp,
    input: &Entity<TextareaState>,
    drawer: &Entity<Drawer>,
    window: &Window,
    cx: &mut AppCx<'_>,
) -> Div {
    let last_message = app
        .store
        .ai_messages
        .last()
        .map(|msg| (app.store.ai_messages.len(), msg.text.clone()));
    let scroll = drawer.update(cx, |drawer, _| {
        if drawer.last_message != last_message {
            if drawer.scroll.max_offset().y + drawer.scroll.offset().y <= px(36.) {
                drawer.scroll.scroll_to_bottom();
            }
            drawer.last_message = last_message;
        }
        drawer.scroll.clone()
    });
    let border = cx.theme().border;
    let send_input = input.clone();
    let starters = [
        (
            "Recommend chill night synthwave",
            "夜に聴く落ち着いたシンセウェーブをおすすめして",
        ),
        ("Boost bass +3dB in EQ", "EQ で低音を 3 dB 上げて"),
        ("Create a workout queue", "運動用の再生キューを作って"),
    ];
    let pending = app
        .store
        .pending_ai_confirm
        .as_ref()
        .and_then(|step| field(step, "summary").or_else(|| field(step, "message")));
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div()
                .id("copilot-messages")
                .track_scroll(&scroll)
                .overflow_y_scroll()
                .flex_1()
                .min_h_0()
                .p_4()
                .when(app.store.ai_messages.is_empty(), |view| {
                    view.child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(app.store.t(
                                "Ask for a recommendation, adjust the EQ, or build a queue.",
                                "音楽のおすすめ、EQ の調整、再生キューの作成を頼めます。",
                            )),
                    )
                })
                .child(message_stack(app, drawer, window.scale_factor(), cx))
                .when(app.store.ai_busy, |view| {
                    let palette = app.active_palette();
                    view.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .py_3()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(loading::music_wave_indicator(
                                app.store.anim_phase,
                                palette.accent,
                                44.0,
                                16.0,
                            ))
                            .child(app.store.t("Thinking up ideas…", "アイデアを組み立て中…")),
                    )
                }),
        )
        .when_some(pending, |view, message| {
            view.child(
                div()
                    .p_3()
                    .border_t_1()
                    .border_color(border)
                    .child(message.to_owned())
                    .child(
                        Button::new("dismiss-ai-confirm")
                            .small()
                            .label(app.store.t("Cancel", "キャンセル"))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.store.pending_ai_confirm = None;
                                cx.notify();
                            })),
                    ),
            )
        })
        .child(
            div()
                .p_3()
                .border_t_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap_2()
                .when(app.store.ai_messages.is_empty(), |view| {
                    view.child(div().flex().flex_wrap().gap_1().children(
                        starters.into_iter().enumerate().map(|(index, (en, ja))| {
                            let prompt = app.store.t(en, ja);
                            Button::new(("copilot-starter", index))
                                .small()
                                .label(prompt)
                                .disabled(app.store.ai_busy)
                                .on_click(
                                    cx.listener(move |app, _, _, cx| send(app, prompt.into(), cx)),
                                )
                        }),
                    ))
                })
                .child(
                    Textarea::new(input).aria_label(
                        app.store
                            .t("Message AI Copilot", "AI Copilot へのメッセージ"),
                    ),
                )
                .child(div().flex().justify_end().child(if app.store.ai_busy {
                    Button::new("copilot-stop")
                        .small()
                        .danger()
                        .label(app.store.t("Stop", "停止"))
                        .on_click(cx.listener(|app, _, _, cx| {
                            let Some(id) = latest_run(app).map(str::to_owned) else {
                                return;
                            };
                            app.run_backend(
                                move |backend| async move { backend.ai_cancel(Some(id)).await },
                                |_, _, _| {},
                                cx,
                            );
                        }))
                } else {
                    Button::new("copilot-send")
                        .small()
                        .primary()
                        .label(app.store.t("Send", "送信"))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            send_draft(app, &send_input, window, cx)
                        }))
                })),
        )
}

fn update_ai(
    app: &UltraFastApp,
    patch: Value,
    save_key: bool,
    ui: &Entity<Connection>,
    cx: &mut AppCx<'_>,
) {
    if ui.read(cx).busy {
        return;
    }
    ui.update(cx, |ui, cx| {
        ui.busy = true;
        cx.notify();
    });
    let ui = ui.clone();
    app.run_backend(
        move |backend| async move {
            Ok(if save_key {
                backend.ai_save_credentials(patch).await
            } else {
                backend.ai_update_config(patch).await
            })
        },
        move |app, result, cx| {
            ui.update(cx, |ui, cx| {
                ui.busy = false;
                cx.notify();
            });
            match result {
                Ok(config) => app.store.ai_settings = Some(config),
                Err(error) => app.store.toast("error", error.to_string()),
            }
        },
        cx,
    );
}

fn connection(app: &mut UltraFastApp, window: &mut Window, cx: &mut AppCx<'_>) -> Div {
    let ui = window.use_keyed_state("copilot-connection", cx, |_, _| Connection::default());
    if !ui.read(cx).requested {
        ui.update(cx, |ui, _| ui.requested = true);
        app.run_backend(
            |backend| async move { backend.ai_get_config().await },
            |app, config, _| app.store.ai_settings = Some(config),
            cx,
        );
    }
    let settings = app.store.ai_settings.as_ref().unwrap_or(&Value::Null);
    let provider = field(settings, "provider")
        .unwrap_or("codex_cli")
        .to_owned();
    let model = field(settings, "model").unwrap_or("").to_owned();
    let base_url = field(settings, "base_url").unwrap_or("").to_owned();
    let provider_changed = ui.read(cx).loaded_provider.as_ref() != Some(&provider);
    let connected = settings["connected"].as_bool();
    let secret_saved = settings["has_api_key"] == true;
    let confirm = settings["confirm_destructive"].as_bool().unwrap_or(true);
    let status = field(settings, "codex_status")
        .or_else(|| field(settings, "account_label"))
        .map(str::to_owned);
    let editable_url = matches!(provider.as_str(), "ollama" | "custom_openai_compatible");
    let editable_secret = matches!(provider.as_str(), "openai_api" | "custom_openai_compatible");
    let model_input = app
        .store
        .copilot_model_input
        .get_or_insert_with(|| {
            cx.new(|cx| InputState::new(window, cx).default_value(model.clone()))
        })
        .clone();
    let base_input = app
        .store
        .copilot_base_url_input
        .get_or_insert_with(|| {
            cx.new(|cx| InputState::new(window, cx).default_value(base_url.clone()))
        })
        .clone();
    let key_input = app
        .store
        .copilot_api_key_input
        .get_or_insert_with(|| cx.new(|cx| InputState::new(window, cx).masked(true)))
        .clone();
    if provider_changed && app.store.ai_settings.is_some() {
        model_input.update(cx, |input, cx| input.set_value(model, window, cx));
        base_input.update(cx, |input, cx| input.set_value(base_url, window, cx));
        key_input.update(cx, |input, cx| input.set_value("", window, cx));
        ui.update(cx, |ui, _| ui.loaded_provider = Some(provider.clone()));
    }
    let busy = ui.read(cx).busy;
    let border = cx.theme().border;
    let muted = cx.theme().muted_foreground;
    let providers = div()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(PROVIDERS.iter().copied().map(|(id, label)| {
            let ui = ui.clone();
            Button::new(format!("ai-provider-{id}"))
                .small()
                .selected(provider == id)
                .label(label)
                .disabled(busy)
                .on_click(cx.listener(move |app, _, _, cx| {
                    update_ai(app, json!({ "provider": id }), false, &ui, cx)
                }))
        }));
    let save_model = model_input.clone();
    let save_base = base_input.clone();
    let save_key = key_input.clone();
    let (save, safety, test) = (ui.clone(), ui.clone(), ui);
    let endpoint = format!("{}/mcp", app.store.local_base_url.trim_end_matches('/'));
    let snippet = if app.store.ai_mcp_snippet.is_empty() {
        json!({ "mcpServers": { "ultrafastyt": { "command": if cfg!(windows) { "UltraFastYT.exe" } else { "UltraFastYT" }, "args": ["mcp"] } } }).to_string()
    } else {
        app.store.ai_mcp_snippet.clone()
    };
    let copy = snippet.clone();
    let model_label = app.store.t("Model", "モデル");
    let endpoint_label = app.store.t("Endpoint", "エンドポイント");
    let key_label = app.store.t("API key", "API キー");
    div().flex_1().min_h_0().flex().flex_col().child(div().id("copilot-connection-scroll").flex_1().min_h_0().overflow_y_scroll().p_4().child(
        div().flex().flex_col().gap_3()
            .child(providers)
            .when_some(connected, |view, connected| view.child(div().text_sm().text_color(muted)
                .child(if connected { app.store.t("Connected", "接続済み") } else { app.store.t("Connection unverified", "接続未確認") })
                .when_some(status, |view, status| view.child(format!(" · {status}")))))
            .child(div().text_sm().child(model_label).child(Input::new(&model_input).aria_label(model_label)))
            .when(editable_url, |view| view.child(div().text_sm().child(endpoint_label)
                .child(Input::new(&base_input).aria_label(endpoint_label))))
            .when(editable_secret, |view| view.child(div().text_sm().child(key_label)
                .when(secret_saved, |view| view.child(div().text_xs().text_color(muted)
                    .child(app.store.t("A key is saved. Enter a new key to replace it.", "キーを保存済みです。変更する場合は新しいキーを入力してください。"))))
                .child(Input::new(&key_input).aria_label(key_label))))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(Button::new("copilot-config-save").small().primary().disabled(busy).label(app.store.t("Save connection", "接続設定を保存"))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        let mut patch = json!({ "model": save_model.read(cx).value().trim() });
                        if editable_url { patch["base_url"] = json!(save_base.read(cx).value().trim()); }
                        let secret = save_key.read(cx).value();
                        let replace_key = editable_secret && !secret.trim().is_empty();
                        if replace_key {
                            patch["api_key"] = json!(secret.trim());
                            save_key.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        update_ai(app, patch, replace_key, &save, cx);
                    })))
                .child(Button::new("copilot-test").small().disabled(busy).label(app.store.t("Test connection", "接続テスト"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if test.read(cx).busy { return; }
                        test.update(cx, |ui, cx| { ui.busy = true; cx.notify(); });
                        let test = test.clone();
                        app.run_backend(
                            |backend| async move { Ok(backend.ai_test_connection().await) },
                            move |app, result, cx| {
                                test.update(cx, |ui, cx| { ui.busy = false; cx.notify(); });
                                match result {
                                    Ok(value) => {
                                        let (level, fallback) = if value["ok"] == true {
                                            ("info", app.store.t("Connection succeeded", "接続に成功しました"))
                                        } else {
                                            ("error", app.store.t("Connection failed", "接続に失敗しました"))
                                        };
                                        app.store.toast(level, field(&value, "message").unwrap_or(fallback));
                                    }
                                    Err(error) => app.store.toast("error", error.to_string()),
                                }
                            },
                            cx,
                        );
                    }))))
            .child(div().flex().flex_wrap().gap_2().items_center().justify_between().py_2().border_t_1().border_color(border)
                .child(app.store.t("Require confirmation for destructive actions", "破壊的な操作に確認を求める"))
                .child(Button::new("copilot-safety").small().selected(confirm).disabled(busy)
                    .label(if confirm { app.store.t("On", "オン") } else { app.store.t("Off", "オフ") })
                    .on_click(cx.listener(move |app, _, _, cx| update_ai(app, json!({ "confirm_destructive": !confirm }), false, &safety, cx)))))
            .child(div().py_3().border_t_1().border_color(border).flex().flex_col().gap_2()
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(app.store.t("MCP server", "MCP サーバー")))
                .child(div().text_xs().text_color(muted).child(endpoint))
                .child(div().text_xs().child(snippet))
                .child(Button::new("mcp-copy").small().label(app.store.t("Copy MCP JSON", "MCP JSON をコピー"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                        app.store.toast("info", app.store.t("MCP configuration copied", "MCP 設定をコピーしました"));
                        cx.notify();
                    })))),
    ))
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let input = chat_input(app, window, cx);
    let focus = input.read(cx).focus_handle(cx);
    let chat_open = app.store.copilot_tab == CopilotTab::Chat;
    let drawer = window.use_keyed_state("copilot-drawer-open", cx, |window, cx| {
        if chat_open {
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        Drawer::default()
    });
    let border = cx.theme().border;
    let surface = super::settings::panel_surface(app, cx);
    let text_muted = cx.theme().muted_foreground;
    let provider = app
        .store
        .ai_settings
        .as_ref()
        .and_then(|settings| field(settings, "provider"))
        .unwrap_or("codex_cli");
    let badge = PROVIDERS
        .iter()
        .find(|(id, _)| *id == provider)
        .map_or("AI", |(_, name)| *name);
    let body = if chat_open {
        chat(app, &input, &drawer, window, cx)
    } else {
        connection(app, window, cx)
    };
    div()
        .absolute()
        .inset_0()
        .flex()
        .justify_end()
        .overflow_hidden()
        .child(super::settings::scrim("copilot-scrim", cx))
        .child(
            div()
                .relative()
                .occlude()
                .w(px(420.))
                .max_w_full()
                .h_full()
                .min_h_0()
                .flex()
                .flex_col()
                .bg(surface)
                .border_l_1()
                .border_color(border)
                .child(
                    div()
                        .p_3()
                        .flex()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            icon(IconName::Sparkles)
                                .small()
                                .text_color(cx.theme().primary),
                        )
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child("AI Copilot"),
                        )
                        .child(div().text_xs().text_color(text_muted).child(badge))
                        .child(div().flex_1())
                        .child(
                            Button::new("copilot-history-clear")
                                .ghost()
                                .small()
                                .label(app.store.t("Clear history", "履歴を消去"))
                                .disabled(app.store.ai_busy || app.store.ai_messages.is_empty())
                                .on_click(cx.listener(|app, _, _, cx| {
                                    if !app.store.ai_busy {
                                        app.store.ai_messages.clear();
                                        app.store.ai_proposals.clear();
                                        app.store.pending_ai_confirm = None;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(super::settings::close_button("copilot-close", app, cx)),
                )
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .flex()
                        .gap_2()
                        .border_b_1()
                        .border_color(border)
                        .children(
                            [
                                (CopilotTab::Chat, "Chat", "チャット"),
                                (CopilotTab::Connection, "Connection & MCP", "接続と MCP"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(index, (tab, en, ja))| {
                                Button::new(("copilot-tab", index))
                                    .ghost()
                                    .small()
                                    .selected(tab == app.store.copilot_tab)
                                    .label(app.store.t(en, ja))
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        app.store.copilot_tab = tab;
                                        cx.notify();
                                    }))
                            }),
                        ),
                )
                .child(body)
                .with_animation(
                    "copilot-slide",
                    Animation::new(Duration::from_millis(180))
                        .with_easing(|progress| 1. - (1. - progress).powi(3)),
                    |panel, progress| panel.left(px(420. * (1. - progress))),
                ),
        )
}
