mod eq_card;
mod gallery;
mod media;
mod replies;

use gpui::prelude::FluentBuilder as _;
use std::{
    collections::{HashMap, HashSet},
    future::Future,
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
use rytm_core::{ApprovePlaylistProposalRequest, PlaylistProposalTarget, WsEvent};
use rytm_server::{BackendError, BackendResult, RytmBackend};
use serde_json::{Value, json};

use crate::{
    app::{ControlAction, UltraFastApp},
    components::loading,
    http_client::track_cover_url,
    icons::{IconName, icon},
    state::{AiUiMessage, AppStore, CopilotTab, MusicView, ProposalUiState, ProposalUiStatus},
};

type AppCx<'a> = Context<'a, UltraFastApp>;

const PROVIDERS: &[(&str, &str)] = &[
    ("codex_cli", "Codex CLI"),
    ("openai_oauth", "OpenAI OAuth"),
    ("openai_api", "OpenAI API"),
    ("openrouter", "OpenRouter"),
    ("gemini_api", "Gemini"),
    ("anthropic_api", "Anthropic"),
    ("ollama", "Ollama"),
    ("custom_openai_compatible", "Custom"),
];

const OAUTH_FIELDS: [(&str, &str, &str); 4] = [
    (
        "oauth_client_id",
        "OAuth client ID (required)",
        "OAuth クライアント ID（必須）",
    ),
    (
        "oauth_scopes",
        "OAuth scopes (optional)",
        "OAuth スコープ（任意）",
    ),
    (
        "oauth_authorize_url",
        "Authorization URL (optional)",
        "認可 URL（任意）",
    ),
    (
        "oauth_token_url",
        "Token URL (optional)",
        "トークン URL（任意）",
    ),
];

static RUN_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct Drawer {
    scroll: ScrollHandle,
    group: Option<rytm_core::copilot::Group>,
    finder: Option<Entity<InputState>>,
    gallery_scroll: ScrollHandle,
    last_message: Option<(u64, usize)>,
    history_extra: usize,
    expanded: HashSet<String>,
    media_open: HashSet<String>,
}

impl Drawer {
    fn near_bottom(&self) -> bool {
        self.scroll.max_offset().y + self.scroll.offset().y <= px(36.)
    }
}

#[derive(Default)]
struct Connection {
    load: ConfigLoad,
    draft_provider: Option<&'static str>,
    loaded_provider: Option<String>,
    busy: bool,
    oauth_pending: bool,
    oauth_inputs: Option<[Entity<InputState>; 4]>,
    test_result: Option<Value>,
}

#[derive(Default)]
enum ConfigLoad {
    #[default]
    Initial,
    Loading,
    Ready,
    Failed(String),
}

impl Connection {
    fn begin_load(&mut self) -> bool {
        if self.busy || matches!(self.load, ConfigLoad::Loading) {
            return false;
        }
        self.load = ConfigLoad::Loading;
        true
    }

    fn finish_load(&mut self, result: BackendResult<Value>) -> Option<Value> {
        match result {
            Ok(config) => {
                self.load = ConfigLoad::Ready;
                Some(config)
            }
            Err(error) => {
                self.load = ConfigLoad::Failed(action_error(error));
                None
            }
        }
    }
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn run_id(message: &AiUiMessage) -> Option<&str> {
    field(message.step.as_ref()?, "run_id")
}

fn action_error(error: rytm_server::BackendError) -> String {
    match error {
        rytm_server::BackendError::BadRequest(reason) => reason,
        other => other.to_string(),
    }
}

fn run_backend_result<F, Fut, T>(
    app: &UltraFastApp,
    operation: F,
    complete: impl FnOnce(&mut UltraFastApp, BackendResult<T>, &mut AppCx<'_>) + 'static,
    cx: &mut AppCx<'_>,
) where
    F: FnOnce(Arc<dyn RytmBackend>) -> Fut + Send + 'static,
    Fut: Future<Output = BackendResult<T>> + Send + 'static,
    T: Send + 'static,
{
    let job = app.store.spawn_backend(operation);
    cx.spawn(async move |view, cx| {
        let result = job
            .await
            .unwrap_or_else(|error| Err(BackendError::internal(error.to_string())));
        let _ = view.update(cx, |app, cx| {
            complete(app, result, cx);
            cx.notify();
        });
    })
    .detach();
}

pub(super) const TRACK_MATCHES: [(&str, &str, &str); 7] = [
    ("eq_balance", "Balance", "バランス"),
    ("eq_match_vocal", "Vocals", "歌声"),
    ("eq_match_sub", "Bass", "低音"),
    ("eq_match_warm", "Warmth", "温かみ"),
    ("eq_match_air", "Air", "抜け"),
    ("eq_match_soft", "Softer highs", "やわらかい高音"),
    ("eq_match_personal", "My EQ", "自分の好み"),
];

fn track_match_action(action: Option<&str>) -> &'static str {
    TRACK_MATCHES
        .iter()
        .find(|(id, _, _)| Some(*id) == action)
        .map_or("eq_balance", |item| item.0)
}

pub(super) fn suggest_eq(
    app: &mut UltraFastApp,
    action: &'static str,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) {
    if let Some(item) = rytm_core::copilot::sample(track_match_action(Some(action))) {
        if !app.store.copilot_open {
            app.dispatch(
                ControlAction::Toggle(crate::app::Overlay::Copilot),
                window,
                cx,
            );
        }
        gallery::choose(app, item.localized(app.store.locale), cx);
    }
}

fn send(app: &mut UltraFastApp, prompt: String, cx: &mut AppCx<'_>) {
    send_message(app, prompt, None, cx);
}

fn send_message(app: &mut UltraFastApp, prompt: String, quote: Option<String>, cx: &mut AppCx<'_>) {
    if prompt.trim().is_empty()
        || app.store.ai_busy
        || app.store.ai_local_busy
        || app.store.ai_eq_busy
    {
        return;
    }
    let id = format!(
        "gpui-{}-{}",
        std::process::id(),
        RUN_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    app.store.copilot_tab = CopilotTab::Chat;
    app.store.ai_run_id = Some(id.clone());
    app.store.push_ai(AiUiMessage {
        role: "user".into(),
        text: prompt.clone(),
        step: Some(json!({ "run_id": id, "quoted":quote.is_some() })),
    });
    let prompt = replies::question(prompt, quote.as_deref(), app.store.locale);
    app.store.ai_busy = true;
    let request_id = id.clone();
    let cancelled = app.store.t("AI run cancelled", "AI の処理を中止しました");
    app.run_backend(
        move |backend| async move { Ok(backend.ai_run(prompt, Some(request_id), None).await) },
        move |app, result, _| settle(&mut app.store, &id, cancelled, result),
        cx,
    );
    cx.notify();
}

/// Completes the run `id` with the result of its HTTP call. The full reply replaces the streamed
/// summary, and the search results the result carries join the answer they belong to.
fn settle(
    store: &mut AppStore,
    id: &str,
    cancelled: &str,
    result: rytm_server::BackendResult<Value>,
) {
    if store.ai_run_id.as_ref().is_some_and(|active| active != id)
        || !store
            .ai_messages
            .iter()
            .rev()
            .any(|message| run_id(message) == Some(id))
    {
        return;
    }
    store.ai_busy = false;
    store.ai_run_id = None;
    let failed = result.is_err();
    let was_cancelled = result.as_ref().is_ok_and(|r| r["cancelled"] == true);
    let rows = result.as_ref().ok().and_then(|r| media::from_result(r, id));
    let text = match result {
        Ok(result) if result["cancelled"] == true => cancelled.to_owned(),
        Ok(result) => field(&result, "reply").unwrap_or_default().to_owned(),
        Err(error) => action_error(error),
    };
    if text.is_empty() {
        return;
    }
    if let Some(existing) = store.ai_messages.iter_mut().find(|msg| {
        run_id(msg) == Some(id)
            && msg.step.as_ref().and_then(|step| field(step, "kind")) == Some("final")
    }) {
        if let Some(step) = existing.step.as_mut() {
            step["full_reply"] = true.into();
            step["failed"] = failed.into();
            step["cancelled"] = was_cancelled.into();
            media::adopt(step, rows);
        }
        existing.text = text;
    } else {
        let mut step = json!({ "run_id": id, "kind": "final", "full_reply": true,
            "failed":failed,"cancelled":was_cancelled });
        media::adopt(&mut step, rows);
        store.push_ai(AiUiMessage {
            role: "assistant".into(),
            text,
            step: Some(step),
        });
    }
}

fn send_draft(
    app: &mut UltraFastApp,
    input: &Entity<TextareaState>,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) {
    let state = input.read(cx);
    let prompt = state.value().trim().to_owned();
    if state.is_composing()
        || prompt.is_empty()
        || app.store.ai_busy
        || app.store.ai_local_busy
        || app.store.ai_eq_busy
    {
        return;
    }
    input.update(cx, |input, cx| input.set_value("", window, cx));
    let quote = app.store.ai_reply_context.take();
    send_message(app, prompt, quote, cx);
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

fn queue_proposal(app: &mut UltraFastApp, proposal_id: String, cx: &mut AppCx<'_>) {
    let Some(entry) = app.store.ai_proposals.get_mut(&proposal_id) else {
        return;
    };
    if !entry.editable() || entry.proposal.queue_copy.is_some() || entry.proposal.tracks.is_empty()
    {
        return;
    }
    let request = rytm_server::EnqueueRequest {
        tracks: entry.proposal.tracks.clone(),
        play_now: Some(false),
        ..Default::default()
    };
    entry.status = ProposalUiStatus::Queuing;
    app.run_backend(
        move |backend| async move { Ok(backend.enqueue(request).await.map(|_| ())) },
        move |app, result, cx| {
            if let Some(entry) = app.store.ai_proposals.get_mut(&proposal_id) {
                entry.status = match result {
                    Ok(()) => ProposalUiStatus::Queued,
                    Err(e) => ProposalUiStatus::Error(action_error(e)),
                };
            }
            cx.notify();
        },
        cx,
    );
    cx.notify();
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
    if !entry.editable()
        || (start_playback && entry.proposal.queue_copy.is_some())
        || entry.proposal.tracks.is_empty()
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
    let is_pending = entry.editable();
    let copy = proposal.queue_copy.is_some();
    let can_remove = is_pending && !copy && proposal.tracks.len() > 1;
    let target_badge = match proposal.target {
        PlaylistProposalTarget::Local => app.store.t("Local Playlist", "ローカルプレイリスト"),
        PlaylistProposalTarget::YoutubeCloud => app.store.t("YouTube Music", "YouTube Music"),
    };
    let count = proposal.track_count();
    let mut track_count_label = format!(
        "{count}{}",
        if count == 1 {
            app.store.t(" track", "曲")
        } else {
            app.store.t(" tracks", "曲")
        }
    );
    if let Some(time) = proposal.duration_label() {
        track_count_label.push_str(" · ");
        track_count_label.push_str(&time);
    }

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
                        .child(icon(IconName::ListMusic).small().text_color(theme.primary))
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

    if count > proposal.tracks.len() {
        let shown = proposal.tracks.len();
        let preview = if app.store.locale == rytm_core::i18n::Locale::Ja {
            format!("先頭{shown}曲を表示中。保存対象は全{count}曲です。")
        } else {
            format!("Showing the first {shown} tracks. All {count} will be saved.")
        };
        card = card.child(div().text_xs().text_color(theme.primary).child(preview));
    }
    card = card.child(
        div()
            .id(("proposal-list", index))
            .flex()
            .flex_col()
            .gap(px(4.))
            .max_h(px(196.))
            .overflow_y_scroll()
            .children(proposal.tracks.iter().enumerate().map(|(t_idx, track)| {
                let rm_pid = proposal_id.clone();
                let rm_tid = track.id.clone();
                let mut row = div()
                    .flex()
                    .h(px(46.))
                    .flex_shrink_0()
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
                if track.duration_ms > 0 {
                    row = row.child(
                        div()
                            .text_xs()
                            .flex_shrink_0()
                            .text_color(theme.muted_foreground)
                            .child(rytm_core::copilot::duration_label(track.duration_ms)),
                    );
                }
                if can_remove {
                    row = row.child(
                        Button::new(("rm-proposal-track", index * 1000 + t_idx))
                            .xsmall()
                            .ghost()
                            .label("×")
                            .tooltip(app.store.t("Remove from this draft", "候補から外す"))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if let Some(entry) = app.store.ai_proposals.get_mut(&rm_pid) {
                                    entry.remove_at(t_idx, &rm_tid);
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
            let queue_pid = proposal_id.clone();
            let save_pid = proposal_id.clone();
            let dismiss_pid = proposal_id;
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .when(!copy, |row| {
                    row.child(
                        Button::new(("approve-play-proposal", index))
                            .small()
                            .primary()
                            .icon(IconName::Play)
                            .label(app.store.t("Save & play", "保存して再生"))
                            .tooltip(app.store.t(
                                "Save this playlist and replace the music queue.",
                                "プレイリストを保存し、現在の音楽キューを置き換えます。",
                            ))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                approve_proposal(app, play_pid.clone(), true, cx);
                            })),
                    )
                })
                .child(
                    Button::new(("save-only-proposal", index))
                        .small()
                        .when(copy, |btn| btn.primary())
                        .label(if copy {
                            app.store.t("Save a copy", "コピーを保存")
                        } else {
                            app.store.t("Save only", "保存のみ")
                        })
                        .on_click(cx.listener(move |app, _, _, cx| {
                            approve_proposal(app, save_pid.clone(), false, cx);
                        })),
                )
                .when(!copy, |row| {
                    row.child(
                        Button::new(("queue-proposal", index))
                            .small()
                            .label(app.store.t("Add to queue", "キューに追加"))
                            .tooltip(app.store.t(
                                "Append the tracks without saving or interrupting playback.",
                                "再生を中断せず、保存せずにキューの最後に追加します。",
                            ))
                            .on_click(cx.listener(move |app, _, _, cx| {
                                queue_proposal(app, queue_pid.clone(), cx)
                            })),
                    )
                })
                .child(
                    Button::new(("dismiss-proposal", index))
                        .small()
                        .ghost()
                        .label(app.store.t("Dismiss", "見送る"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(entry) = app.store.ai_proposals.get_mut(&dismiss_pid) {
                                entry.status = ProposalUiStatus::Dismissed;
                                cx.notify();
                            }
                        })),
                )
        }
        ProposalUiStatus::Queued => div()
            .flex()
            .gap_2()
            .items_center()
            .child(icon(IconName::Check).small())
            .child(
                div().flex_1().text_sm().child(
                    app.store
                        .t("Added to music queue", "音楽キューに追加しました"),
                ),
            )
            .child(
                Button::new(("save-queued-proposal", index))
                    .small()
                    .label(app.store.t("Save playlist", "プレイリストに保存"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        approve_proposal(app, proposal_id.clone(), false, cx)
                    })),
            ),
        ProposalUiStatus::Queuing | ProposalUiStatus::Applying => div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(Spinner::new().small())
            .child(if entry.status == ProposalUiStatus::Queuing {
                app.store.t("Adding to queue…", "キューに追加中…")
            } else {
                app.store.t("Creating playlist…", "プレイリストを作成中…")
            }),
        ProposalUiStatus::Approved {
            started_playback,
            playlist_id,
        } => {
            let saved_id = playlist_id.clone();
            let cloud = matches!(proposal.target, PlaylistProposalTarget::YoutubeCloud);
            let playing = *started_playback;
            let open_label = if playing {
                app.store.t("Open player", "プレイヤーを開く")
            } else if cloud {
                app.store.t("YouTube Music playlists", "YouTube Music のプレイリスト")
            } else {
                app.store.t("Open playlist", "プレイリストを開く")
            };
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
                        .label(open_label)
                        .on_click(cx.listener(move |app, _, window, cx| {
                            use crate::state::LibraryTab;
                            app.dispatch(ControlAction::CloseOverlay, window, cx);
                            let action = if playing {
                                ControlAction::Music(MusicView::Stage)
                            } else if cloud {
                                ControlAction::LibraryTab(LibraryTab::CloudPlaylists)
                            } else {
                                app.store.selected_playlist = app
                                    .store
                                    .playlists
                                    .iter()
                                    .find(|p| p.id == saved_id)
                                    .cloned();
                                app.store.selected_playlist_id = Some(saved_id.clone());
                                ControlAction::LibraryTab(LibraryTab::Playlists)
                            };
                            app.dispatch(action, window, cx);
                        })),
                )
        }
        ProposalUiStatus::Dismissed => div()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(app.store.t("Dismissed", "見送りました")),
    };

    card.child(footer)
}

fn local_follow_up(id: &str) -> Option<&'static str> {
    if id.starts_with("loop_") && id != "loop_off" {
        Some("loop_off")
    } else if id.starts_with("sleep_") && id != "sleep_off" {
        Some("sleep_off")
    } else if id.starts_with("rate_") && id != "rate_normal" {
        Some("rate_normal")
    } else if id == "queue_report" {
        Some("up_next")
    } else {
        None
    }
}

fn local_result(app: &UltraFastApp, message: &AiUiMessage, index: usize, cx: &AppCx<'_>) -> Div {
    let step = message.step.as_ref().unwrap_or(&Value::Null);
    let failed = step["kind"] == "local_error";
    let id = field(step, "action").unwrap_or_default();
    let follow = if failed {
        Some(id)
    } else {
        local_follow_up(id)
    };
    let action = follow
        .and_then(rytm_core::copilot::sample)
        .map(|s| s.localized(app.store.locale));
    let hue = if failed {
        cx.theme().danger
    } else {
        cx.theme().primary
    };
    div()
        .rounded_lg()
        .bg(cx.theme().muted)
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(hue)
                .child(
                    icon(if failed {
                        IconName::CircleAlert
                    } else {
                        IconName::Monitor
                    })
                    .small(),
                )
                .child(app.store.t("On this device", "端末内")),
        )
        .child(div().text_sm().child(message.text.clone()))
        .when_some(action, |el, action| {
            el.child(
                div().flex().child(
                    Button::new(("local-again", index))
                        .small()
                        .label(if failed {
                            app.store.t("Try again", "もう一度試す")
                        } else {
                            action.title
                        })
                        .disabled(app.store.ai_busy || app.store.ai_local_busy)
                        .on_click(
                            cx.listener(move |app, _, _, cx| gallery::choose(app, action, cx)),
                        ),
                ),
            )
        })
}

fn tool_label(step: &Value, locale: rytm_core::i18n::Locale) -> String {
    let tool = field(step, "tool_name").unwrap_or("");
    if tool == "copilot_action"
        && let Some(entry) = field(&step["detail"], "action").and_then(rytm_core::copilot::sample)
    {
        return entry.localized(locale).title.into();
    }
    let (en, ja) = match tool {
        "search_music" => ("Search music", "楽曲を検索"),
        "search_youtube" => ("Search YouTube", "動画を検索"),
        "get_player_state" => ("Check playback", "再生状態を確認"),
        "get_lyrics" => ("Look up lyrics", "歌詞を取得"),
        "get_charts" => ("Check charts", "チャートを確認"),
        "list_playlists" => ("Check playlists", "プレイリストを確認"),
        "propose_playlist" => ("Draft a playlist", "プレイリストを提案"),
        "create_playlist" => ("Create playlist", "プレイリストを作成"),
        "add_to_playlist" => ("Add to playlist", "プレイリストに追加"),
        "remove_from_playlist" => ("Remove from playlist", "プレイリストから削除"),
        "delete_playlist" => ("Delete playlist", "プレイリストを削除"),
        "enqueue_tracks" => ("Queue tracks", "キューに追加"),
        "play_music" => ("Play music", "音楽を再生"),
        "play_youtube_video" => ("Play video", "動画を再生"),
        "control_playback" => ("Playback control", "再生を操作"),
        "set_eq" => ("Adjust EQ", "EQを調整"),
        "set_theme" => ("Change appearance", "外観を変更"),
        "copilot_action" | "" => ("On this device", "端末内で実行"),
        _ => return tool.to_string(),
    };
    match locale {
        rytm_core::i18n::Locale::Ja => ja,
        rytm_core::i18n::Locale::En => en,
    }
    .into()
}

fn message_stack(
    app: &UltraFastApp,
    drawer: &Entity<Drawer>,
    scale_factor: f32,
    cx: &AppCx<'_>,
) -> Div {
    let theme = cx.theme();
    let messages = &app.store.ai_messages;
    let first = messages
        .len()
        .saturating_sub(12 + drawer.read(cx).history_extra);
    let mut last_tools = HashMap::new();
    let mut full_replies = HashSet::new();
    for (index, msg) in messages.iter().enumerate().skip(first) {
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
    let mut media_runs = HashSet::new();
    div()
        .flex()
        .flex_col()
        .gap_3()
        .when(first > 0, |view| {
            let pager = drawer.clone();
            view.child(
                Button::new("copilot-older")
                    .small()
                    .ghost()
                    .label(app.store.t("Show older messages", "以前のメッセージを表示"))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        pager.update(cx, |d, _| d.history_extra += first.min(12));
                        cx.notify();
                    })),
            )
        })
        .children(
            messages
                .iter()
                .enumerate()
                .skip(first)
                .filter_map(|(index, msg)| {
                    let kind = msg.step.as_ref().and_then(|step| field(step, "kind"));
                    if kind == Some("eq_offer") {
                        return eq_card::render(app, msg, index, cx);
                    }
                    if kind == Some("playback_offer") {
                        return gallery::playback_offer(app, msg, index, cx);
                    }
                    if matches!(kind, Some("local_result" | "local_error")) {
                        return Some(local_result(app, msg, index, cx));
                    }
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
                        let pending = kind == Some("tool_start")
                            && app.store.ai_busy
                            && run_id(msg) == app.store.ai_run_id.as_deref();
                        let failed = step["detail"]["ok"] == false;
                        let detail = step.get("detail").filter(|value| !value.is_null());
                        let blocked =
                            detail
                                .and_then(|value| field(value, "error"))
                                .is_some_and(|error| {
                                    error.starts_with("AI Settings blocks this action")
                                });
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
                        let name = tool_label(step, app.store.locale);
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
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_sm()
                                                .child(name),
                                        )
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
                                    view.child(
                                        div()
                                            .px_3()
                                            .pb_2()
                                            .text_xs()
                                            .text_color(danger)
                                            .child(app.store.t(
                                            "AI safety settings blocked this action.",
                                            "AI の安全設定により、この操作は実行されませんでした。",
                                        )),
                                    )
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
                    Some(media::with_list(
                        div().flex().when(user, |view| view.justify_end()).child(
                            div()
                                .max_w(gpui::relative(0.94))
                                .min_w_0()
                                .rounded_lg()
                                .px_3()
                                .py_2()
                                .text_sm()
                                .bg(if user { user_bg } else { muted })
                                .when(user, |view| {
                                    view.when(
                                        msg.step
                                            .as_ref()
                                            .is_some_and(|step| step["quoted"] == true),
                                        |v| {
                                            v.child(
                                                div().text_xs().child(
                                                    app.store.t("Follow-up", "回答への質問"),
                                                ),
                                            )
                                        },
                                    )
                                    .child(msg.text.clone())
                                })
                                .when(!user, |view| {
                                    view.child(
                                        TextView::markdown(
                                            ("copilot-reply", index),
                                            msg.text.clone(),
                                        )
                                        .link(|_, _| None)
                                        .image_source(
                                            |_| gpui::ImageSource::Custom(Arc::new(|_, _| None)),
                                        ),
                                    )
                                    .when(kind == Some("final") || msg.role == "assistant", |v| {
                                        v.child(replies::actions(app, msg, index, cx))
                                    })
                                }),
                        ),
                        media::list_for(app, drawer, msg, index, &mut media_runs, cx),
                    ))
                }),
        )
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
        .map(|msg| (app.store.ai_message_seq, msg.text.len()));
    let scroll = drawer.update(cx, |drawer, _| {
        if last_message.is_none() {
            drawer.history_extra = 0;
            drawer.expanded.clear();
            drawer.media_open.clear();
        }
        if drawer.last_message != last_message {
            if app
                .store
                .ai_messages
                .last()
                .is_some_and(|msg| msg.role == "user")
                || drawer.near_bottom()
            {
                drawer.scroll.scroll_to_bottom();
            }
            drawer.last_message = last_message;
        }
        drawer.scroll.clone()
    });
    let border = cx.theme().border;
    let send_input = input.clone();
    let samples = app.store.copilot_tab == CopilotTab::Samples;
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
        .child(if samples {
            gallery::render(app, drawer, cx).into_any_element()
        } else {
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
                })
                .into_any_element()
        })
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
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .when_some(app.store.ai_reply_context.as_deref(), |v, text| {
                            v.child(replies::citation(app, text, cx))
                        })
                        .child(
                            Textarea::new(input).aria_label(
                                app.store
                                    .t("Message AI Copilot", "AI Copilot へのメッセージ"),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(if samples {
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(
                                    app.store.t(
                                        "Or ask AI in your own words",
                                        "自由入力は AI に送信します",
                                    ),
                                )
                                .into_any_element()
                        } else {
                            Button::new("pilot-return")
                                .ghost()
                                .small()
                                .icon(icon(IconName::Layers))
                                .label(app.store.t("Choose another", "別のサンプルを選ぶ"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.store.copilot_tab = CopilotTab::Samples;
                                    cx.notify();
                                }))
                                .into_any_element()
                        })
                        .child(if app.store.ai_busy {
                            Button::new("copilot-stop")
                                .small()
                                .danger()
                                .label(app.store.t("Stop", "停止"))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    let Some(id) = app.store.ai_run_id.clone() else {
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
                                .disabled(app.store.ai_local_busy || app.store.ai_eq_busy)
                                .label(app.store.t("Send", "送信"))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    send_draft(app, &send_input, window, cx)
                                }))
                        }),
                ),
        )
}

fn load_connection(app: &UltraFastApp, ui: &Entity<Connection>, cx: &mut AppCx<'_>) {
    if !ui.update(cx, |ui, _| ui.begin_load()) {
        return;
    }
    let ui = ui.clone();
    run_backend_result(
        app,
        |backend| async move { backend.ai_get_config().await },
        move |app, result, cx| {
            if let Some(config) = ui.update(cx, |ui, _| ui.finish_load(result)) {
                ui.update(cx, |ui, _| ui.test_result = None);
                app.store.ai_settings = Some(config);
            }
        },
        cx,
    );
    cx.notify();
}

fn oauth_outcome(step: &Value, provider: &str) -> Option<BackendResult<()>> {
    if field(step, "provider") != Some(provider) {
        return None;
    }
    match field(step, "kind") {
        Some("oauth_connected") => Some(Ok(())),
        Some("oauth_error") => Some(Err(BackendError::bad_request(
            field(step, "error").unwrap_or("OAuth sign-in failed"),
        ))),
        _ => None,
    }
}

fn start_oauth(app: &UltraFastApp, provider: String, ui: &Entity<Connection>, cx: &mut AppCx<'_>) {
    if ui.read(cx).busy || !matches!(ui.read(cx).load, ConfigLoad::Ready) {
        return;
    }
    ui.update(cx, |ui, _| {
        ui.busy = true;
        ui.oauth_pending = true;
        ui.test_result = None;
    });
    let mut events = app.store.subscribe();
    let ui = ui.clone();
    let timeout = app.store.t(
        "Sign-in could not be confirmed. Check the connection status before trying again.",
        "ログインを確認できませんでした。再試行の前に接続状態を確認してください。",
    );
    run_backend_result(
        app,
        move |backend| async move {
            let start = backend.ai_start_oauth(json!({"provider":provider})).await?;
            if start["provider"] == provider
                && (start["connected"] == true || start["already_logged_in"] == true)
            {
                return Ok(());
            }
            use tokio::sync::broadcast::error::RecvError;
            tokio::time::timeout(Duration::from_secs(305), async {
                loop {
                    match events.recv().await {
                        Ok(WsEvent::AiStep(step)) => {
                            if let Some(result) = oauth_outcome(&step, &provider) {
                                return result;
                            }
                        }
                        Err(RecvError::Closed) => return Err(BackendError::bad_request(timeout)),
                        Ok(_) | Err(RecvError::Lagged(_)) => {}
                    }
                }
            })
            .await
            .map_err(|_| BackendError::bad_request(timeout))?
        },
        move |app, result, cx| {
            ui.update(cx, |ui, _| {
                ui.busy = false;
                ui.oauth_pending = false;
            });
            if let Err(error) = result {
                app.store.toast("error", action_error(error));
            }
            load_connection(app, &ui, cx);
        },
        cx,
    );
    cx.notify();
}

fn update_ai(
    app: &UltraFastApp,
    patch: Value,
    save_key: bool,
    ui: &Entity<Connection>,
    cx: &mut AppCx<'_>,
) {
    if ui.read(cx).busy || !matches!(ui.read(cx).load, ConfigLoad::Ready) {
        return;
    }
    ui.update(cx, |ui, cx| {
        ui.busy = true;
        cx.notify();
    });
    let ui = ui.clone();
    run_backend_result(
        app,
        move |backend| async move {
            if save_key {
                backend.ai_save_credentials(patch).await
            } else {
                backend.ai_update_config(patch).await
            }
        },
        move |app, result, cx| {
            ui.update(cx, |ui, cx| {
                ui.busy = false;
                cx.notify();
            });
            match result {
                Ok(config) => {
                    ui.update(cx, |ui, _| {
                        ui.test_result = None;
                        ui.draft_provider = None;
                        ui.loaded_provider = None;
                    });
                    app.store.ai_settings = Some(config);
                    app.store.ai_reply_context = None;
                    app.store.toast(
                        "info",
                        app.store
                            .t("Copilot settings saved", "Copilot の設定を保存しました"),
                    );
                }
                Err(error) => {
                    app.store.toast("error", action_error(error));
                    load_connection(app, &ui, cx);
                }
            }
        },
        cx,
    );
}

fn connection_draft(settings: &Value, draft: Option<&str>) -> (String, String, String) {
    let saved = field(settings, "provider").unwrap_or("codex_cli");
    let provider = draft.unwrap_or(saved);
    let model = if saved == provider {
        field(settings, "model")
    } else {
        field(&settings["provider_default_models"], provider)
    }
    .unwrap_or("");
    let url = if saved == provider {
        field(settings, "base_url").unwrap_or("")
    } else {
        ""
    };
    (provider.into(), model.into(), url.into())
}

fn connection_input(input: Entity<InputState>, cx: &mut AppCx<'_>) -> Entity<InputState> {
    cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
    .detach();
    input
}

fn supports_api_key(provider: &str) -> bool {
    matches!(
        provider,
        "openai_api" | "openrouter" | "gemini_api" | "anthropic_api" | "custom_openai_compatible"
    )
}

fn oauth_draft_value<'a>(settings: &'a Value, key: &str, selected_saved: bool) -> &'a str {
    if selected_saved || matches!(key, "oauth_client_id" | "oauth_scopes") {
        field(settings, key).unwrap_or_default()
    } else {
        ""
    }
}

fn connection_result(
    app: &UltraFastApp,
    result: &Value,
    input: &Entity<InputState>,
    model: &str,
    busy: bool,
    cx: &AppCx<'_>,
) -> Div {
    let muted = cx.theme().muted_foreground;
    let view = div().flex().flex_col().gap_2().text_xs().text_color(muted);
    if result["ok"] != true {
        return view.child(
            field(result, "message")
                .unwrap_or(app.store.t("Connection failed", "接続に失敗しました"))
                .to_owned(),
        );
    }
    if result["provider"] == "codex_cli" {
        return view.child(app.store.t(
            "Signed in. Codex checks access to this model when you send a request.",
            "ログインを確認しました。このモデルが使えるかは最初の送信時に分かります。",
        ));
    }
    let models: Vec<_> = result["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| !name.trim().is_empty() && name.chars().count() < 48)
        .collect();
    let n = models.len();
    let latency = result["latency_ms"].as_u64().unwrap_or(0);
    let ready = models.iter().any(|name| {
        *name == model
            || (result["provider"] == "ollama"
                && name.split_once(':').is_some_and(|(base, _)| base == model))
    });
    let description = if n == 0 {
        app.store.t(
            "Endpoint reached. No model list returned.",
            "接続できました。モデル一覧は取得できませんでした。",
        )
    } else if ready {
        app.store.t("Model found", "指定モデルを確認しました")
    } else {
        app.store.t(
            "Model not listed. Pick one below or enter a model name.",
            "一覧にないモデルです。下の候補を選ぶか、名前を入力してください。",
        )
    };
    let mut names = models.into_iter().enumerate().collect::<Vec<_>>();
    names.sort_by_key(|(_, name)| *name != model);
    view.child(format!("{description} · {latency} ms"))
        .when(n > 0, |v| {
            v.child(
                div()
                    .flex()
                    .gap_1()
                    .flex_wrap()
                    .children(names.into_iter().take(8).map(|(i, name)| {
                        let input = input.clone();
                        let name = name.to_owned();
                        Button::new(("copilot-found-model", i))
                            .small()
                            .selected(model == name)
                            .label(name.clone())
                            .disabled(busy)
                            .on_click(cx.listener(move |_, _, window, cx| {
                                input.update(cx, |state, cx| {
                                    state.set_value(name.clone(), window, cx)
                                });
                                cx.notify();
                            }))
                    })),
            )
        })
}

fn connection(app: &mut UltraFastApp, window: &mut Window, cx: &mut AppCx<'_>) -> Div {
    let ui = window.use_keyed_state("copilot-connection", cx, |_, _| Connection::default());
    if matches!(ui.read(cx).load, ConfigLoad::Initial) {
        load_connection(app, &ui, cx);
    }
    let settings = app.store.ai_settings.as_ref().unwrap_or(&Value::Null);
    let (provider, model, base_url) = connection_draft(settings, ui.read(cx).draft_provider);
    let selected_saved = field(settings, "provider") == Some(provider.as_str());
    let provider_changed = ui.read(cx).loaded_provider.as_ref() != Some(&provider);
    let connected = settings["connected"].as_bool().filter(|_| selected_saved);
    let secret_saved = selected_saved && settings["has_api_key"] == true;
    let confirm = settings["confirm_destructive"].as_bool().unwrap_or(true);
    let editable_url = matches!(provider.as_str(), "ollama" | "custom_openai_compatible");
    let editable_secret = supports_api_key(&provider);
    let openai_oauth = provider == "openai_oauth";
    let has_browser_oauth = openai_oauth || provider == "openrouter";
    let oauth_inputs = openai_oauth.then(|| {
        let mut inputs = ui.read(cx).oauth_inputs.clone();
        let inputs = inputs.get_or_insert_with(|| {
            let inputs = OAUTH_FIELDS.map(|(key, _, _)| {
                let value = oauth_draft_value(settings, key, selected_saved);
                let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
                connection_input(input, cx)
            });
            ui.update(cx, |ui, _| ui.oauth_inputs = Some(inputs.clone()));
            inputs
        });
        for ((key, _, _), input) in OAUTH_FIELDS.iter().zip(inputs.iter()) {
            if provider_changed {
                let value = oauth_draft_value(settings, key, selected_saved);
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        inputs.clone()
    });
    let model_input = app
        .store
        .copilot_model_input
        .get_or_insert_with(|| {
            let state = cx.new(|cx| InputState::new(window, cx).default_value(model.clone()));
            connection_input(state, cx)
        })
        .clone();
    let base_input = app
        .store
        .copilot_base_url_input
        .get_or_insert_with(|| {
            let state = cx.new(|cx| InputState::new(window, cx).default_value(base_url.clone()));
            connection_input(state, cx)
        })
        .clone();
    let key_input = app
        .store
        .copilot_api_key_input
        .get_or_insert_with(|| {
            let state = cx.new(|cx| InputState::new(window, cx).masked(true));
            connection_input(state, cx)
        })
        .clone();
    if provider_changed && app.store.ai_settings.is_some() {
        model_input.update(cx, |input, cx| input.set_value(model, window, cx));
        base_input.update(cx, |input, cx| input.set_value(base_url, window, cx));
        key_input.update(cx, |input, cx| input.set_value("", window, cx));
        ui.update(cx, |ui, _| ui.loaded_provider = Some(provider.clone()));
    }
    let oauth_pending = ui.read(cx).oauth_pending;
    let loading = matches!(ui.read(cx).load, ConfigLoad::Loading);
    let load_error = match &ui.read(cx).load {
        ConfigLoad::Failed(error) => Some(error.clone()),
        _ => None,
    };
    let busy = ui.read(cx).busy || !matches!(ui.read(cx).load, ConfigLoad::Ready);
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
                .on_click(cx.listener(move |_, _, _, cx| {
                    ui.update(cx, |ui, _| ui.draft_provider = Some(id));
                    cx.notify();
                }))
        }));
    let save_model = model_input.clone();
    let save_base = base_input.clone();
    let save_key = key_input.clone();
    let save_provider = provider.clone();
    let oauth_provider = provider.clone();
    let oauth_save = oauth_inputs.clone();
    let model_choice = model_input.read(cx).value().trim().to_owned();
    let unsaved = !selected_saved
        || model_choice != field(settings, "model").unwrap_or("")
        || editable_url
            && base_input.read(cx).value().trim() != field(settings, "base_url").unwrap_or("")
        || editable_secret && !key_input.read(cx).value().trim().is_empty()
        || oauth_inputs.as_ref().is_some_and(|inputs| {
            OAUTH_FIELDS.iter().zip(inputs).any(|((key, _, _), input)| {
                input.read(cx).value().trim() != field(settings, key).unwrap_or("")
            })
        });
    let verified = ui.read(cx).test_result.clone().filter(|_| selected_saved);
    let refresh = ui.clone();
    let oauth = ui.clone();
    let (save, safety, test) = (ui.clone(), ui.clone(), ui);
    let endpoint = format!("{}/mcp", app.store.local_base_url.trim_end_matches('/'));
    let snippet = if app.store.ai_mcp_snippet.is_empty() {
        json!({ "mcpServers": { "ultrafastyt": { "command": if cfg!(windows) { "UltraFastYT.exe" } else { "UltraFastYT" }, "args": ["mcp","--no-ui-tools"] } } }).to_string()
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
            .when(loading, |view|view.child(div().text_sm().text_color(muted)
                .child(app.store.t("Loading settings…","設定を読み込み中…"))))
            .when_some(load_error.clone(), |view, error| view.child(div().text_sm().text_color(cx.theme().danger)
                .child(app.store.t("Could not load settings", "設定を読み込めませんでした"))
                .child(div().text_xs().child(error))))
            .when_some(connected, |view, connected| view.child(div().text_sm().text_color(muted)
                .child(if provider=="codex_cli" {
                    if connected { app.store.t("Codex CLI signed in", "Codex CLI にログイン済み") } else { app.store.t("Check your Codex CLI login", "Codex CLI のログインを確認してください") }
                } else if openai_oauth || settings["oauth_connected"] == true {
                    if settings["oauth_connected"] == true { app.store.t("OAuth connected", "OAuth 接続済み") } else { app.store.t("OAuth sign-in required", "OAuth ログインが必要です") }
                } else if settings["has_credentials"]==true { app.store.t("Credentials saved", "認証情報を保存済み") } else { app.store.t("No credentials saved", "認証情報は未設定です") })))
            .when(oauth_pending, |view| view.child(div().text_sm().text_color(muted)
                .child(app.store.t("Complete sign-in in your browser.", "ブラウザーでログインを完了してください。"))))
            .child(div().text_sm().child(model_label).child(Input::new(&model_input).aria_label(model_label)))
            .when(provider=="codex_cli",|el|el.child(div().flex().flex_col().gap_1()
                .child(div().flex().gap_2().flex_wrap().children([("auto",app.store.t("Auto","自動")),("gpt-6.3-astra","GPT-6.3 Astra"),("gpt-6.2-sol","GPT-6.2 Sol")].into_iter().map(|(id,name)|{
                    let input=model_input.clone();
                    Button::new(format!("copilot-model-{id}")).small().label(name).selected(model_choice==id).disabled(busy)
                        .on_click(cx.listener(move|_,_,window,cx|{input.update(cx,|s,cx|s.set_value(id,window,cx));cx.notify();}))
                })))
                .child(div().text_xs().text_color(muted).child(app.store.t("Choose a model available to your Codex account, then save. Auto uses the CLI default.","Codex で使えるモデルを選んで保存してください。自動では CLI の既定値を使います。")))))
            .when(editable_url, |view| view.child(div().text_sm().child(endpoint_label)
                .child(Input::new(&base_input).aria_label(endpoint_label))))
            .when(editable_secret, |view| view.child(div().text_sm().child(key_label)
                .when(secret_saved, |view| view.child(div().text_xs().text_color(muted)
                    .child(app.store.t("A key is saved. Enter a new key to replace it.", "キーを保存済みです。変更する場合は新しいキーを入力してください。"))))
                .child(Input::new(&key_input).aria_label(key_label))))
            .when_some(oauth_inputs, |view, inputs| {
                view.children(OAUTH_FIELDS.into_iter().zip(inputs).map(|((_, en, ja), input)| {
                    let label = app.store.t(en, ja);
                    div().text_sm().child(label).child(Input::new(&input).aria_label(label))
                }))
            })
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(Button::new("copilot-config-save").small().primary().disabled(busy).label(app.store.t("Save connection", "接続設定を保存"))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let model=save_model.read(cx).value();
                        if model.trim().is_empty() {
                            app.store.toast("error",app.store.t("Enter a model first.", "モデル名を入力してください。"));
                            return;
                        }
                        let mut patch = json!({ "provider":save_provider,"model": model.trim() });
                        if editable_url { patch["base_url"] = json!(save_base.read(cx).value().trim()); }
                        if let Some(inputs) = &oauth_save {
                            for ((key, _, _), input) in OAUTH_FIELDS.iter().zip(inputs) {
                                patch[*key] = json!(input.read(cx).value().trim());
                            }
                        }
                        let secret = save_key.read(cx).value();
                        let replace_key = editable_secret && !secret.trim().is_empty();
                        if replace_key {
                            patch["api_key"] = json!(secret.trim());
                        }
                        update_ai(app, patch, replace_key, &save, cx);
                    })))
                .child(Button::new("copilot-test").small().disabled(busy||unsaved).label(if provider=="codex_cli" {app.store.t("Check sign-in","ログイン確認")} else { app.store.t("Test connection", "接続テスト") })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if test.read(cx).busy || !matches!(test.read(cx).load, ConfigLoad::Ready) { return; }
                        test.update(cx, |ui, cx| { ui.busy = true; cx.notify(); });
                        let test = test.clone();
                        run_backend_result(
                            app,
                            |backend| async move { backend.ai_test_connection().await },
                            move |app, result, cx| {
                                test.update(cx, |ui, cx| { ui.busy = false; cx.notify(); });
                                match result {
                                    Ok(value) => {
                                        test.update(cx,|ui,_|ui.test_result=Some(value.clone()));
                                        let (level, fallback) = if value["ok"] == true {
                                            ("info", app.store.t("Connection succeeded", "接続に成功しました"))
                                        } else {
                                            ("error", app.store.t("Connection failed", "接続に失敗しました"))
                                        };
                                        app.store.toast(level, if value["ok"]==true {fallback} else {field(&value, "message").unwrap_or(fallback)});
                                    }
                                    Err(error) => {
                                        let error = action_error(error);
                                        test.update(cx, |ui, _| {
                                            ui.test_result = Some(json!({"ok":false, "message":error}));
                                        });
                                        app.store.toast("error", error);
                                    }
                                }
                            },
                            cx,
                        );
                    })))
                .when(has_browser_oauth, |row| {
                    row.child(Button::new("copilot-oauth").small()
                        .disabled(busy || unsaved || openai_oauth && field(settings, "oauth_client_id").is_none_or(str::is_empty))
                        .label(app.store.t("Connect in browser", "ブラウザーで接続"))
                        .on_click(cx.listener(move |app, _, _, cx| start_oauth(app, oauth_provider.clone(), &oauth, cx))))
                })
                .child(Button::new("copilot-config-refresh").small()
                    .disabled(loading || oauth_pending || refresh.read(cx).busy)
                    .label(if load_error.is_some() {
                        app.store.t("Retry loading settings", "設定を再読込")
                    } else {
                        app.store.t("Refresh status", "状態を更新")
                    })
                    .on_click(cx.listener(move |app, _, _, cx| load_connection(app, &refresh, cx)))))
            .when(unsaved && app.store.ai_settings.is_some(), |v|v.child(div().text_xs().text_color(muted)
                .child(app.store.t("Save changes before testing. The saved connection stays active until then.","保存後に接続を確認できます。保存するまでは現在の接続を使います。"))))
            .when(unsaved && settings["has_credentials"]==true && settings["base_url"].is_string()
                && (!selected_saved || base_input.read(cx).value().trim()!=field(settings,"base_url").unwrap_or("")),
                |v|v.child(div().text_xs().text_color(cx.theme().warning)
                .child(app.store.t("Changing this endpoint clears its stored credentials.","接続先を変えて保存すると、以前の接続先の認証情報が消去されます。"))))
            .when_some(verified,|v,result|v.child(connection_result(app,&result,&model_input,&model_choice,busy,cx)))
            .child(div().flex().flex_wrap().gap_2().items_center().justify_between().py_2().border_t_1().border_color(border)
                .child(app.store.t("Require confirmation for destructive actions", "破壊的な操作に確認を求める"))
                .child(Button::new("copilot-safety").small().selected(confirm).disabled(busy||unsaved)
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
    let chat_open = app.store.copilot_tab != CopilotTab::Connection;
    let drawer = window.use_keyed_state("copilot-drawer-open", cx, |window, cx| {
        if chat_open {
            window.defer(cx, move |window, cx| focus.focus(window, cx));
        }
        Drawer::default()
    });
    let border = cx.theme().border;
    let surface = super::settings::panel_surface(app, cx);
    let text_muted = cx.theme().muted_foreground;
    let badge = app
        .store
        .ai_settings
        .as_ref()
        .and_then(|settings| field(settings, "provider"))
        .and_then(|provider| {
            PROVIDERS
                .iter()
                .find(|(id, _)| *id == provider)
                .map(|(_, name)| *name)
        });
    let width = f32::from(window.viewport_size().width).min(504.);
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
                .w(px(width))
                .max_w_full()
                .h_full()
                .min_h_0()
                .flex()
                .flex_col()
                .bg(surface)
                .when_some(crate::glass::glass_mode(app), |el, mode| {
                    el.bg(crate::glass::surface(
                        &app.active_palette(),
                        mode,
                        crate::glass::Surface::Overlay,
                    ))
                })
                .border_l_1()
                .border_color(border)
                .child(
                    div()
                        .p_3()
                        .flex()
                        .flex_wrap()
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
                        .when_some(badge, |el, badge| {
                            el.child(div().text_xs().text_color(text_muted).child(badge))
                        })
                        .child(div().flex_1())
                        .when(app.store.ai_listening.is_some(), |el| {
                            el.child(
                                Button::new("pilot-restore-active")
                                    .small()
                                    .label(app.store.t("Restore EQ", "EQ を戻す"))
                                    .disabled(app.store.ai_eq_busy)
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        eq_card::stop_if_listening(app, cx)
                                    })),
                            )
                        })
                        .when(!app.store.ai_messages.is_empty(), |el| {
                            el.child(
                                Button::new("copilot-history-clear")
                                    .ghost()
                                    .small()
                                    .label(app.store.t("Clear history", "履歴を消去"))
                                    .disabled(
                                        app.store.ai_busy
                                            || app.store.ai_local_busy
                                            || app.store.ai_eq_busy,
                                    )
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        if !app.store.ai_busy
                                            && !app.store.ai_local_busy
                                            && !app.store.ai_eq_busy
                                        {
                                            eq_card::stop_if_listening(app, cx);
                                            app.store.ai_messages.clear();
                                            app.store.ai_reply_context = None;
                                            app.store.ai_proposals.clear();
                                            app.store.pending_ai_confirm = None;
                                            app.store.copilot_tab = CopilotTab::Samples;
                                        }
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(super::settings::close_button("copilot-close", app, cx)),
                )
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .border_b_1()
                        .border_color(border)
                        .children(
                            [
                                (CopilotTab::Samples, "Samples", "サンプル"),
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
                    move |panel, progress| panel.left(px(width * (1. - progress))),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_rows_use_action_titles_and_preserve_unknown_tool_names() {
        use rytm_core::i18n::Locale;
        let event = json!({"tool_name":"copilot_action","detail":{"action":"eq_balance"}});
        for locale in [Locale::Ja, Locale::En] {
            assert_eq!(
                tool_label(&event, locale),
                rytm_core::copilot::sample("eq_balance")
                    .unwrap()
                    .localized(locale)
                    .title
            );
        }
        assert_eq!(
            tool_label(&json!({"tool_name":"get_lyrics"}), Locale::Ja),
            "歌詞を取得"
        );
        assert_eq!(
            tool_label(&json!({"tool_name":"future_tool"}), Locale::En),
            "future_tool"
        );
    }

    #[test]
    fn switching_to_codex_does_not_reuse_a_custom_endpoint_or_change_saved_settings() {
        let settings = json!({"provider":"custom_openai_compatible","base_url":"http://127.0.0.1:8080/v1","model":"local","provider_default_models":{"codex_cli":"auto","ollama":"local-tag"}});
        for (provider, expected) in [("codex_cli", "auto"), ("ollama", "local-tag")] {
            assert_eq!(
                connection_draft(&settings, Some(provider)),
                (provider.into(), expected.into(), String::new())
            );
        }
        assert_eq!(
            connection_draft(&settings, None),
            (
                "custom_openai_compatible".into(),
                "local".into(),
                "http://127.0.0.1:8080/v1".into()
            )
        );
    }

    #[test]
    fn config_read_failure_clears_loading_and_allows_explicit_retry() {
        let mut connection = Connection::default();
        assert!(connection.begin_load());
        assert!(!connection.begin_load());
        let result = connection.finish_load(Err(BackendError::internal("mock config failure")));
        assert!(result.is_none());
        assert!(
            matches!(&connection.load, ConfigLoad::Failed(error) if error.contains("mock config failure"))
        );

        assert!(connection.begin_load());
        let config = json!({"provider":"gemini_api", "model":"gemini-2.5-flash"});
        assert_eq!(connection.finish_load(Ok(config.clone())), Some(config));
        assert!(matches!(connection.load, ConfigLoad::Ready));
    }

    #[test]
    fn connection_choices_include_every_provider_and_its_credential_mode() {
        for (provider, accepts_api_key) in [
            ("codex_cli", false),
            ("openai_oauth", false),
            ("openai_api", true),
            ("openrouter", true),
            ("gemini_api", true),
            ("anthropic_api", true),
            ("ollama", false),
            ("custom_openai_compatible", true),
        ] {
            assert_eq!(
                PROVIDERS.iter().filter(|(id, _)| *id == provider).count(),
                1
            );
            assert_eq!(supports_api_key(provider), accepts_api_key);
        }
        assert_eq!(PROVIDERS.len(), 8);
    }

    #[test]
    fn oauth_uses_saved_metadata_and_matches_only_its_provider_event() {
        let settings = json!({
            "oauth_client_id":"fixture-client", "oauth_scopes":"fixture-scope",
            "oauth_authorize_url":"https://example.invalid/authorize",
            "oauth_token_url":"https://example.invalid/token",
        });
        for (key, _, _) in OAUTH_FIELDS {
            assert_eq!(oauth_draft_value(&settings, key, true), settings[key]);
        }
        assert_eq!(
            oauth_draft_value(&settings, "oauth_client_id", false),
            "fixture-client"
        );
        assert_eq!(
            oauth_draft_value(&settings, "oauth_authorize_url", false),
            ""
        );
        assert!(
            oauth_outcome(
                &json!({"kind":"oauth_connected","provider":"openrouter"}),
                "openai_oauth"
            )
            .is_none()
        );
        assert!(matches!(
            oauth_outcome(
                &json!({"kind":"oauth_connected","provider":"openai_oauth"}),
                "openai_oauth"
            ),
            Some(Ok(()))
        ));
        assert!(matches!(
            oauth_outcome(&json!({"kind":"oauth_error","provider":"openai_oauth","error":"denied"}), "openai_oauth"),
            Some(Err(BackendError::BadRequest(reason))) if reason == "denied"
        ));
    }
}

#[cfg(test)]
mod track_match_tests {
    use super::*;

    #[test]
    fn remeasuring_keeps_the_selected_sound_and_never_runs_an_unrelated_action() {
        let mut ids = std::collections::HashSet::new();
        for (id, en, ja) in TRACK_MATCHES {
            assert!(ids.insert(id) && !en.is_empty() && !ja.is_empty());
            assert_eq!(track_match_action(Some(id)), id);
            let sample = rytm_core::copilot::sample(id).unwrap();
            assert!(sample.prompt.is_none());
            assert_eq!(sample.group, rytm_core::copilot::Group::Sound);
        }
        for value in [
            None,
            Some("sleep_25"),
            Some("ask_lyrics"),
            Some("eq_match_arbitrary"),
        ] {
            assert_eq!(track_match_action(value), "eq_balance");
        }
    }
}
