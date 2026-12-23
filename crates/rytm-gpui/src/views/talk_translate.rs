use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use gpui::{
    ClipboardItem, Context, Div, Entity, FontWeight, InteractiveElement, ParentElement,
    ScrollHandle, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _, px,
    rgb,
};
use gpui_component::{
    Disableable, Selectable, Sizable,
    button::{Button, ButtonVariants},
    spinner::Spinner,
};
use rytm_core::{
    AppConfig, CaptionParagraph, PLAMO_CREDIT_LINE, TalkTranslateConfig, TalkTranslateRequest,
    TalkTranslateResponse, TalkTranslateStatus, format_talk_export, group_vtt_into_paragraphs,
};

use crate::{
    app::{ControlAction, UltraFastApp},
    icons::{IconName, icon},
    state::PlaybackCommand,
};

type AppCx<'a> = Context<'a, UltraFastApp>;

#[derive(Clone, PartialEq, Eq)]
struct CaptionSelection {
    video_id: String,
    language: Option<String>,
    generation: u64,
}

impl CaptionSelection {
    fn matches(&self, app: &UltraFastApp) -> bool {
        app.store
            .playback
            .current_video
            .as_ref()
            .is_some_and(|video| video.id == self.video_id)
            && app.store.cinema_caption_lang == self.language
            && app.store.cinema_caption_generation == self.generation
    }
}

#[derive(Clone, PartialEq, Eq)]
struct TranslationSettings {
    endpoint: String,
    target_lang: String,
    easy_japanese: bool,
    generation: u64,
}

impl TranslationSettings {
    fn new(config: &TalkTranslateConfig, generation: u64) -> Self {
        Self {
            endpoint: config.endpoint.clone(),
            target_lang: config.target_lang.clone(),
            easy_japanese: config.easy_japanese,
            generation,
        }
    }

    fn current(app: &UltraFastApp) -> Self {
        Self::new(
            &app.store.config.talk_translate,
            app.store.talk_translate_generation,
        )
    }
}

#[derive(Default)]
struct TalkTranslateState {
    caption_selection: Option<CaptionSelection>,
    translation_settings: Option<TranslationSettings>,
    translation_generation: u64,
    paragraphs: Vec<CaptionParagraph>,
    translations: HashMap<usize, Vec<String>>,
    in_flight: HashSet<usize>,
    errors: HashMap<usize, String>,
    expanded_orig: HashSet<usize>,
    status: Option<TalkTranslateStatus>,
    status_generation: u64,
    status_checked_at: Option<Instant>,
    status_loading: bool,
    status_error: Option<String>,
    starting: bool,
    captions_loading: bool,
    captions_error: Option<String>,
    scroll: ScrollHandle,
    last_translated_count: usize,
}

impl TalkTranslateState {
    fn invalidate_translations(&mut self) {
        self.translation_generation = self.translation_generation.wrapping_add(1);
        self.translations.clear();
        self.in_flight.clear();
        self.errors.clear();
        self.last_translated_count = 0;
    }

    fn set_translation_settings(&mut self, settings: TranslationSettings) {
        if self.translation_settings.as_ref() == Some(&settings) {
            return;
        }
        if self
            .translation_settings
            .as_ref()
            .is_some_and(|previous| previous.endpoint != settings.endpoint)
        {
            self.status_generation = self.status_generation.wrapping_add(1);
            self.status = None;
            self.status_checked_at = None;
            self.status_loading = false;
            self.status_error = None;
            self.starting = false;
        }
        self.translation_settings = Some(settings);
        self.invalidate_translations();
    }

    fn begin_captions(&mut self, selection: CaptionSelection) {
        self.caption_selection = Some(selection);
        self.invalidate_translations();
        self.paragraphs.clear();
        self.expanded_orig.clear();
        self.captions_error = None;
        self.captions_loading = true;
    }

    fn finish_captions(&mut self, selection: &CaptionSelection, outcome: Result<&str, String>) {
        if self.caption_selection.as_ref() != Some(selection) {
            return;
        }
        self.captions_loading = false;
        match outcome {
            Ok(vtt) => {
                self.paragraphs = group_vtt_into_paragraphs(vtt);
                if self.paragraphs.is_empty() {
                    self.captions_error = Some("No caption cues found for this video.".into());
                }
            }
            Err(error) => self.captions_error = Some(error),
        }
    }

    fn finish_translation(
        &mut self,
        generation: u64,
        index: usize,
        outcome: Result<TalkTranslateResponse, String>,
    ) {
        if self.translation_generation != generation || !self.in_flight.remove(&index) {
            return;
        }
        match outcome {
            Ok(response) => {
                let bubbles = if response.bubbles.is_empty() {
                    vec![response.translated]
                } else {
                    response.bubbles
                };
                self.translations.insert(index, bubbles);
            }
            Err(error) => {
                self.errors.insert(index, error);
            }
        }
    }

    fn status_refresh_due(&self) -> bool {
        !self.starting
            && !self.status_loading
            && self.status_error.is_none()
            && self
                .status_checked_at
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(5))
    }

    fn finish_status_refresh(&mut self, outcome: Result<TalkTranslateStatus, String>) {
        self.status_loading = false;
        self.status_checked_at = Some(Instant::now());
        match outcome {
            Ok(status) => self.status = Some(status),
            Err(error) => self.status_error = Some(error),
        }
    }

    fn retry_status_refresh(&mut self) {
        self.status_error = None;
        self.status_checked_at = None;
    }
}

fn format_mm_ss(ms: u64) -> String {
    let total_secs = ms / 1000;
    format!("{:02}:{:02}", total_secs / 60, total_secs % 60)
}

fn update_talk_config(
    app: &mut UltraFastApp,
    cx: &mut AppCx<'_>,
    mutate: impl FnOnce(&mut AppConfig),
) {
    mutate(&mut app.store.config);
    let next = app.store.config.talk_translate.clone();
    cx.notify();
    super::settings::change_config(app, cx, move |config| config.talk_translate = next);
}

fn trigger_status_refresh(app: &UltraFastApp, ui: &Entity<TalkTranslateState>, cx: &mut AppCx<'_>) {
    if !ui.read(cx).status_refresh_due() {
        return;
    }
    let generation = ui.update(cx, |st, _| {
        st.status_loading = true;
        st.status_generation
    });
    let endpoint = app.store.config.talk_translate.endpoint.clone();
    let state = ui.downgrade();
    let job = app.store.spawn_backend(|backend| async move {
        backend
            .youtube_talk_translate_status()
            .await
            .map_err(|error| error.to_string())
    });
    cx.spawn(async move |view, cx| {
        let outcome = job
            .await
            .map_err(|error| error.to_string())
            .and_then(|result| result);
        let _ = view.update(cx, |app, cx| {
            if app.store.config.talk_translate.endpoint != endpoint {
                return;
            }
            let _ = state.update(cx, |st, cx| {
                if st.status_generation == generation {
                    st.finish_status_refresh(outcome);
                    cx.notify();
                }
            });
            cx.notify();
        });
    })
    .detach();
}

fn ensure_captions_loaded(
    app: &UltraFastApp,
    ui: &Entity<TalkTranslateState>,
    video_id: &str,
    cx: &mut AppCx<'_>,
) {
    let selection = CaptionSelection {
        video_id: video_id.to_owned(),
        language: app.store.cinema_caption_lang.clone(),
        generation: app.store.cinema_caption_generation,
    };
    if ui.read(cx).caption_selection.as_ref() == Some(&selection) {
        return;
    }
    ui.update(cx, |st, _| {
        st.begin_captions(selection.clone());
        if let Some(vtt) = app
            .store
            .cinema_caption_vtt
            .as_ref()
            .filter(|vtt| !vtt.trim().is_empty())
        {
            st.finish_captions(&selection, Ok(vtt));
        }
    });
    if !ui.read(cx).captions_loading {
        return;
    }
    let state = ui.downgrade();
    let vid = selection.video_id.clone();
    let language = selection.language.clone();
    app.run_backend(
        move |backend| async move {
            Ok(backend
                .youtube_captions(vid, language)
                .await
                .map_err(|e| e.to_string()))
        },
        move |app, outcome, cx| {
            if !selection.matches(app) {
                return;
            }
            let _ = state.update(cx, |st, cx| {
                st.finish_captions(&selection, outcome.as_deref().map_err(Clone::clone));
                cx.notify();
            });
        },
        cx,
    );
}

fn schedule_translations(
    app: &UltraFastApp,
    ui: &Entity<TalkTranslateState>,
    position_ms: u64,
    cx: &mut AppCx<'_>,
) {
    let state = ui.read(cx);
    let (Some(selection), Some(settings)) = (&state.caption_selection, &state.translation_settings)
    else {
        return;
    };
    let selection = selection.clone();
    let settings = settings.clone();
    let generation = state.translation_generation;
    let jobs: Vec<(usize, String)> = ui.update(cx, |st, _| {
        if !st.status.as_ref().is_some_and(|s| s.running) || st.paragraphs.is_empty() {
            return Vec::new();
        }
        let active_idx = st
            .paragraphs
            .iter()
            .position(|p| position_ms <= p.end_ms)
            .unwrap_or_else(|| st.paragraphs.len().saturating_sub(1));
        let start_idx = active_idx.saturating_sub(1);
        let end_idx = (active_idx + 2).min(st.paragraphs.len().saturating_sub(1));
        let mut out = Vec::new();
        for idx in start_idx..=end_idx {
            if st.in_flight.len() >= 2 {
                break;
            }
            if st.translations.contains_key(&idx)
                || st.in_flight.contains(&idx)
                || st.errors.contains_key(&idx)
            {
                continue;
            }
            st.in_flight.insert(idx);
            out.push((idx, st.paragraphs[idx].text.clone()));
        }
        out
    });

    for (idx, text) in jobs {
        let state = ui.downgrade();
        let selection = selection.clone();
        let settings = settings.clone();
        let request = TalkTranslateRequest {
            text,
            source_lang: Some("auto".to_string()),
            target_lang: Some(settings.target_lang.clone()),
            easy_japanese: settings.easy_japanese,
            endpoint: Some(settings.endpoint.clone()),
        };
        app.run_backend(
            move |backend| async move {
                Ok(backend
                    .youtube_talk_translate(request)
                    .await
                    .map_err(|e| e.to_string()))
            },
            move |app, outcome, cx| {
                if !selection.matches(app)
                    || settings.generation != app.store.talk_translate_generation
                {
                    return;
                }
                let _ = state.update(cx, |st, cx| {
                    st.finish_translation(generation, idx, outcome);
                    cx.notify();
                });
            },
            cx,
        );
    }
}

/// The pane is this wide. The page of the video shares what it leaves.
pub(crate) const WIDTH: f32 = 340.0;

pub(crate) fn render(
    app: &UltraFastApp,
    video_id: &str,
    position_ms: u64,
    window: &mut Window,
    cx: &mut AppCx<'_>,
) -> Div {
    let ui = window.use_keyed_state("youtube-talk-translate-state", cx, |_, _| {
        TalkTranslateState::default()
    });
    ui.update(cx, |st, _| {
        st.set_translation_settings(TranslationSettings::current(app));
    });
    trigger_status_refresh(app, &ui, cx);
    ensure_captions_loaded(app, &ui, video_id, cx);
    schedule_translations(app, &ui, position_ms, cx);

    let cfg = &app.store.config.talk_translate;
    let easy_jp = cfg.easy_japanese;
    let is_dark = cfg.theme == "dark";
    let bg = rgb(if is_dark { 0x060709 } else { 0xA9BCD6 });
    let header_bg = rgb(if is_dark { 0x121419 } else { 0x95ABC8 });
    let bubble_bg = rgb(if is_dark { 0x2C2E33 } else { 0xFFFFFF });
    let text_fg = rgb(if is_dark { 0xF2F4F8 } else { 0x1A1E24 });
    let muted_fg = rgb(if is_dark { 0x8C93A3 } else { 0x516078 });
    let border_c = rgb(if is_dark { 0x222632 } else { 0x879EB9 });
    let active_ring = rgb(if is_dark { 0xE5A94C } else { 0x4C7BD9 });

    let st = ui.read(cx);
    let status = st.status.as_ref();
    let initial_status_loading = st.status_loading && status.is_none();
    let installed = status.is_some_and(|s| s.installed);
    let running = status.is_some_and(|s| s.running);
    let starting = st.starting;
    let status_loading = st.status_loading;
    let status_error = st.status_error.clone();
    let captions_loading = st.captions_loading;
    let captions_error = st.captions_error.clone();
    let paragraphs = st.paragraphs.clone();
    let translations = st.translations.clone();
    let errors = st.errors.clone();
    let expanded_orig = st.expanded_orig.clone();
    let endpoint = status
        .map(|s| s.endpoint.as_str())
        .unwrap_or("http://127.0.0.1:17860")
        .to_owned();

    let translated_count = paragraphs
        .iter()
        .filter(|p| translations.contains_key(&p.index))
        .count();
    let scroll = ui.update(cx, |state, _| {
        if state.last_translated_count != translated_count {
            if state.scroll.max_offset().y + state.scroll.offset().y <= px(48.) {
                state.scroll.scroll_to_bottom();
            }
            state.last_translated_count = translated_count;
        }
        state.scroll.clone()
    });

    let start_ui = ui.clone();
    let status_retry_ui = ui.clone();
    let caption_retry_ui = ui.clone();
    let settings_ui = ui.clone();
    let copy_items: Vec<(u64, String)> = paragraphs
        .iter()
        .filter_map(|p| {
            translations
                .get(&p.index)
                .map(|b| (p.start_ms, b.join(" ")))
        })
        .collect();
    let clear_ui = ui.clone();

    let header = div()
        .px_3()
        .py_2()
        .bg(header_bg)
        .border_b_1()
        .border_color(border_c)
        .flex()
        .flex_col()
        .gap_1p5()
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
                        .gap_1p5()
                        .min_w_0()
                        .child(div().w(px(8.)).h(px(8.)).rounded_full().bg(rgb(if running {
                            0x35C759
                        } else {
                            0x9CA3AF
                        })))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_fg)
                                .child("Talk風Live翻訳"),
                        ),
                )
                .child(
                    Button::new("talk-translate-close")
                        .xsmall()
                        .ghost()
                        .icon(IconName::X)
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.dispatch(ControlAction::ToggleTalkTranslate, window, cx);
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .when_some(status_error, |bar, error| {
                    bar.child(div().text_xs().text_color(muted_fg).child(error))
                        .child(
                            Button::new("talk-retry-status")
                                .xsmall()
                                .label(app.store.t("Retry status check", "状態確認を再試行"))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    status_retry_ui.update(cx, |st, _| st.retry_status_refresh());
                                    trigger_status_refresh(app, &status_retry_ui, cx);
                                    cx.notify();
                                })),
                        )
                })
                .when(captions_error.is_some(), |bar| {
                    bar.child(
                        Button::new("talk-retry-captions")
                            .xsmall()
                            .label(app.store.t("Retry captions", "字幕を再試行"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                caption_retry_ui.update(cx, |st, _| st.caption_selection = None);
                                cx.notify();
                            })),
                    )
                })
                .when(installed && !running, |bar| {
                    let s_ui = start_ui.clone();
                    bar.child(
                        Button::new("talk-start-plamo")
                            .xsmall()
                            .primary()
                            .disabled(starting || status_loading)
                            .label(if starting {
                                app.store.t("Starting…", "起動中…")
                            } else {
                                app.store.t("Start PLaMo", "PLaMo起動")
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let generation = s_ui.update(cx, |st, _| {
                                    st.starting = true;
                                    st.status_generation
                                });
                                let endpoint = app.store.config.talk_translate.endpoint.clone();
                                let weak = s_ui.downgrade();
                                app.run_backend(
                                    |backend| async move {
                                        Ok(backend
                                            .youtube_talk_translate_start()
                                            .await
                                            .map_err(|e| e.to_string()))
                                    },
                                    move |app, res, cx| {
                                        if app.store.config.talk_translate.endpoint != endpoint {
                                            return;
                                        }
                                        let _ = weak.update(cx, |s, cx| {
                                            if s.status_generation != generation {
                                                return;
                                            }
                                            s.starting = false;
                                            s.status_checked_at = Some(Instant::now());
                                            match res {
                                                Ok(st) => s.status = Some(st),
                                                Err(err) => app.store.toast("error", err),
                                            }
                                            cx.notify();
                                        });
                                    },
                                    cx,
                                );
                            })),
                    )
                })
                .child(
                    Button::new("talk-easy-jp")
                        .xsmall()
                        .selected(easy_jp)
                        .label(app.store.t("Easy JP", "やさしい"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.store.talk_translate_generation =
                                app.store.talk_translate_generation.wrapping_add(1);
                            update_talk_config(app, cx, |c| {
                                c.talk_translate.easy_japanese = !c.talk_translate.easy_japanese;
                            });
                            settings_ui.update(cx, |st, _| {
                                st.set_translation_settings(TranslationSettings::current(app));
                            });
                        })),
                )
                .child(
                    Button::new("talk-theme-toggle")
                        .xsmall()
                        .label(if is_dark {
                            app.store.t("Light", "ライト")
                        } else {
                            app.store.t("Dark", "ダーク")
                        })
                        .on_click(cx.listener(|app, _, _, cx| {
                            update_talk_config(app, cx, |c| {
                                c.talk_translate.theme = if c.talk_translate.theme == "dark" {
                                    "light".into()
                                } else {
                                    "dark".into()
                                };
                            });
                        })),
                )
                .child(
                    Button::new("talk-copy-all")
                        .xsmall()
                        .label(app.store.t("Copy", "コピー"))
                        .disabled(copy_items.is_empty())
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let text = format_talk_export(&copy_items);
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            app.store.toast(
                                "success",
                                app.store
                                    .t("Copied talk transcript", "翻訳トークをコピーしました"),
                            );
                        })),
                )
                .child(
                    Button::new("talk-clear-all")
                        .xsmall()
                        .ghost()
                        .label(app.store.t("Clear", "消去"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            clear_ui.update(cx, |s, cx| {
                                s.invalidate_translations();
                                s.expanded_orig.clear();
                                cx.notify();
                            });
                        })),
                ),
        );

    let mut feed = div()
        .id("talk-translate-feed")
        .track_scroll(&scroll)
        .overflow_y_scroll()
        .flex_1()
        .min_h_0()
        .p_3()
        .flex()
        .flex_col()
        .gap_2p5();

    if captions_loading {
        feed = feed.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(muted_fg)
                .child(Spinner::new().small())
                .child(
                    app.store
                        .t("Loading video captions…", "動画の字幕を読み込み中…"),
                ),
        );
    } else if initial_status_loading {
        feed = feed.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(muted_fg)
                .child(Spinner::new().small())
                .child(
                    app.store
                        .t("Checking PLaMo status…", "PLaMoの状態を確認中…"),
                ),
        );
    } else if !running {
        let msg = if installed {
            app.store.t(
                "Local PLaMo server is stopped. Click Start PLaMo above.",
                "ローカル PLaMo サーバーが停止中です。上の「PLaMo起動」を押してください。",
            )
        } else {
            app.store.t(
                "Local PLaMo engine was not found on this device.",
                "ローカル PLaMo エンジンが検出されませんでした。",
            )
        };
        feed = feed.child(
            div()
                .rounded_lg()
                .p_3()
                .bg(bubble_bg)
                .text_xs()
                .text_color(text_fg)
                .flex()
                .flex_col()
                .gap_1()
                .child(msg)
                .child(div().text_color(muted_fg).child(endpoint)),
        );
    } else if paragraphs.is_empty() {
        let msg = captions_error.unwrap_or_else(|| {
            app.store
                .t(
                    "No captions available for this video.",
                    "この動画には利用可能な字幕がありません。",
                )
                .to_owned()
        });
        feed = feed.child(
            div()
                .rounded_lg()
                .p_3()
                .bg(bubble_bg)
                .text_xs()
                .text_color(muted_fg)
                .child(msg),
        );
    } else {
        for p in &paragraphs {
            let key = p.index;
            let bubbles = translations.get(&key);
            let err = errors.get(&key);
            let is_active = position_ms >= p.start_ms && position_ms <= p.end_ms;
            let show_orig = expanded_orig.contains(&p.index);
            if bubbles.is_none() && err.is_none() && !is_active {
                continue;
            }
            let seek_ms = p.start_ms;
            let orig_idx = p.index;
            let toggle_ui = ui.clone();

            let bubble_texts = bubbles
                .cloned()
                .unwrap_or_else(|| vec![err.cloned().unwrap_or_else(|| "…".to_string())]);

            for (b_i, line) in bubble_texts.into_iter().enumerate() {
                let is_first = b_i == 0;
                let bubble_ui = toggle_ui.clone();
                feed = feed.child(
                    div()
                        .flex()
                        .items_end()
                        .gap_1p5()
                        .child(
                            div()
                                .id(("talk-bubble", p.index * 100 + b_i))
                                .max_w(gpui::relative(0.84))
                                .rounded_xl()
                                .px_3()
                                .py_2()
                                .bg(bubble_bg)
                                .border_1()
                                .border_color(if is_active { active_ring } else { bubble_bg })
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    bubble_ui.update(cx, |st, cx| {
                                        if !st.expanded_orig.remove(&orig_idx) {
                                            st.expanded_orig.insert(orig_idx);
                                        }
                                        cx.notify();
                                    });
                                }))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(text_fg)
                                        .whitespace_normal()
                                        .child(line),
                                )
                                .when(is_first && show_orig, |box_div| {
                                    box_div.child(
                                        div()
                                            .pt_1()
                                            .border_t_1()
                                            .border_color(border_c)
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .whitespace_normal()
                                            .child(p.text.clone()),
                                    )
                                }),
                        )
                        .when(is_first, |row| {
                            row.child(
                                div()
                                    .id(("talk-time", p.index))
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .cursor_pointer()
                                    .hover(|v| v.text_color(text_fg))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.dispatch(
                                            ControlAction::Playback(PlaybackCommand::Seek(seek_ms)),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(format_mm_ss(seek_ms)),
                            )
                        }),
                );
            }
        }
    }

    let footer = div()
        .px_3()
        .py_1p5()
        .bg(header_bg)
        .border_t_1()
        .border_color(border_c)
        .flex()
        .items_center()
        .justify_between()
        .text_xs()
        .text_color(muted_fg)
        .child(format!("{PLAMO_CREDIT_LINE} · Built with PLaMo"))
        .child(icon(IconName::Sparkles).xsmall());

    div()
        .w(px(WIDTH))
        .h_full()
        .min_h_0()
        .flex()
        .flex_col()
        .bg(bg)
        .border_l_1()
        .border_color(border_c)
        .child(header)
        .child(feed)
        .child(footer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_status_failure_ends_loading_and_can_be_retried() {
        let mut state = TalkTranslateState {
            status_loading: true,
            ..Default::default()
        };
        state.finish_status_refresh(Err("backend unavailable".into()));
        assert!(!state.status_loading);
        assert_eq!(state.status_error.as_deref(), Some("backend unavailable"));
        assert!(!state.status_refresh_due());

        state.retry_status_refresh();
        assert!(state.status_refresh_due());
        let status = TalkTranslateStatus {
            installed: true,
            running: true,
            managed_by_app: true,
            endpoint: "http://127.0.0.1:17860".into(),
            model_name: None,
            engine_label: "PLaMo".into(),
            credit: String::new(),
            error: None,
        };
        state.finish_status_refresh(Ok(status));
        assert!(state.status.as_ref().unwrap().running);
        assert!(state.status_error.is_none());
    }

    #[test]
    fn late_captions_cannot_replace_the_selected_track_after_switching_back() {
        let first = CaptionSelection {
            video_id: "first".into(),
            language: Some("en".into()),
            generation: 1,
        };
        let selected = CaptionSelection {
            generation: 3,
            ..first.clone()
        };
        let mut state = TalkTranslateState::default();
        state.begin_captions(first.clone());
        state.begin_captions(CaptionSelection {
            video_id: "other".into(),
            language: Some("ja".into()),
            generation: 2,
        });
        state.begin_captions(selected.clone());
        state.finish_captions(&first, Err("old request failed".into()));
        assert!(state.captions_loading);
        assert!(state.captions_error.is_none());

        state.finish_captions(
            &selected,
            Ok("WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nSelected track\n"),
        );
        assert!(!state.captions_loading);
        assert_eq!(state.paragraphs[0].text, "Selected track");
    }

    #[test]
    fn late_translations_leave_current_jobs_and_results_intact() {
        let mut state = TalkTranslateState::default();
        let config = TalkTranslateConfig::default();
        state.set_translation_settings(TranslationSettings::new(&config, 1));
        let old_generation = state.translation_generation;
        state.in_flight.insert(0);

        state.set_translation_settings(TranslationSettings::new(&config, 3));
        let generation = state.translation_generation;
        state.in_flight.insert(0);
        state.finish_translation(old_generation, 0, Err("old error".into()));
        assert!(state.in_flight.contains(&0));
        assert!(state.errors.is_empty());
        let response = TalkTranslateResponse {
            ok: true,
            translated: "current".into(),
            bubbles: Vec::new(),
            source_text: String::new(),
            engine: String::new(),
            credit: String::new(),
        };
        state.finish_translation(generation, 0, Ok(response));
        assert_eq!(state.translations.get(&0).unwrap(), &["current"]);
        assert!(state.in_flight.is_empty());
    }
}
