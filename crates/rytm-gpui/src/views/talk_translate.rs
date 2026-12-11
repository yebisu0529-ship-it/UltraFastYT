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
    AppConfig, CaptionParagraph, PLAMO_CREDIT_LINE, TalkTranslateRequest, TalkTranslateStatus,
    format_talk_export, group_vtt_into_paragraphs,
};

use crate::{
    app::{ControlAction, UltraFastApp},
    icons::{IconName, icon},
    state::PlaybackCommand,
};

type AppCx<'a> = Context<'a, UltraFastApp>;

#[derive(Default)]
struct TalkTranslateState {
    video_id: Option<String>,
    paragraphs: Vec<CaptionParagraph>,
    translations: HashMap<(usize, bool), Vec<String>>,
    in_flight: HashSet<(usize, bool)>,
    errors: HashMap<(usize, bool), String>,
    expanded_orig: HashSet<usize>,
    status: Option<TalkTranslateStatus>,
    status_checked_at: Option<Instant>,
    status_loading: bool,
    starting: bool,
    captions_loading: bool,
    captions_error: Option<String>,
    scroll: ScrollHandle,
    last_translated_count: usize,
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
    let next = app.store.config.clone();
    cx.notify();
    app.run_backend(
        move |backend| async move { backend.update_config(next).await },
        |app, config, cx| {
            app.store.config = config;
            cx.notify();
        },
        cx,
    );
}

fn trigger_status_refresh(
    app: &UltraFastApp,
    ui: &Entity<TalkTranslateState>,
    cx: &mut AppCx<'_>,
) {
    let stale = {
        let st = ui.read(cx);
        !st.status_loading
            && st
                .status_checked_at
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(5))
    };
    if !stale {
        return;
    }
    ui.update(cx, |st, _| {
        st.status_loading = true;
    });
    let state = ui.downgrade();
    app.run_backend(
        |backend| async move { backend.youtube_talk_translate_status().await },
        move |_, status, cx| {
            let _ = state.update(cx, |st, cx| {
                st.status = Some(status);
                st.status_checked_at = Some(Instant::now());
                st.status_loading = false;
                cx.notify();
            });
        },
        cx,
    );
}

fn ensure_captions_loaded(
    app: &UltraFastApp,
    ui: &Entity<TalkTranslateState>,
    video_id: &str,
    cx: &mut AppCx<'_>,
) {
    let needs_load = ui.read(cx).video_id.as_deref() != Some(video_id);
    if !needs_load {
        return;
    }
    let existing_vtt = app.store.cinema_caption_vtt.clone();
    ui.update(cx, |st, _| {
        st.video_id = Some(video_id.to_owned());
        st.paragraphs.clear();
        st.translations.clear();
        st.in_flight.clear();
        st.errors.clear();
        st.expanded_orig.clear();
        st.captions_error = None;
        st.last_translated_count = 0;
        if let Some(vtt) = existing_vtt.as_deref().filter(|v| !v.trim().is_empty()) {
            st.paragraphs = group_vtt_into_paragraphs(vtt);
            st.captions_loading = false;
        } else {
            st.captions_loading = true;
        }
    });
    if !ui.read(cx).captions_loading {
        return;
    }
    let state = ui.downgrade();
    let vid = video_id.to_owned();
    app.run_backend(
        move |backend| async move {
            Ok(backend
                .youtube_captions(vid, None)
                .await
                .map_err(|e| e.to_string()))
        },
        move |_, outcome, cx| {
            let _ = state.update(cx, |st, cx| {
                st.captions_loading = false;
                match outcome {
                    Ok(vtt) => {
                        st.paragraphs = group_vtt_into_paragraphs(&vtt);
                        if st.paragraphs.is_empty() {
                            st.captions_error = Some("No caption cues found for this video.".into());
                        }
                    }
                    Err(err) => st.captions_error = Some(err),
                }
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
    let easy_jp = app.store.config.talk_translate.easy_japanese;
    let target_lang = app.store.config.talk_translate.target_lang.clone();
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
            if st.in_flight.len() + out.len() >= 2 {
                break;
            }
            let key = (idx, easy_jp);
            if st.translations.contains_key(&key)
                || st.in_flight.contains(&key)
                || st.errors.contains_key(&key)
            {
                continue;
            }
            st.in_flight.insert(key);
            out.push((idx, st.paragraphs[idx].text.clone()));
        }
        out
    });

    for (idx, text) in jobs {
        let state = ui.downgrade();
        let target = target_lang.clone();
        app.run_backend(
            move |backend| async move {
                Ok(backend
                    .youtube_talk_translate(TalkTranslateRequest {
                        text,
                        source_lang: Some("auto".to_string()),
                        target_lang: Some(target),
                        easy_japanese: easy_jp,
                        endpoint: None,
                    })
                    .await
                    .map_err(|e| e.to_string()))
            },
            move |_, outcome, cx| {
                let _ = state.update(cx, |st, cx| {
                    let key = (idx, easy_jp);
                    st.in_flight.remove(&key);
                    match outcome {
                        Ok(res) => {
                            let bubbles = if res.bubbles.is_empty() {
                                vec![res.translated]
                            } else {
                                res.bubbles
                            };
                            st.translations.insert(key, bubbles);
                        }
                        Err(err) => {
                            st.errors.insert(key, err);
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }
}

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
    let installed = status.is_some_and(|s| s.installed);
    let running = status.is_some_and(|s| s.running);
    let starting = st.starting;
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
        .filter(|p| translations.contains_key(&(p.index, easy_jp)))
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
    let copy_items: Vec<(u64, String)> = paragraphs
        .iter()
        .filter_map(|p| {
            translations
                .get(&(p.index, easy_jp))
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
                        .child(
                            div()
                                .w(px(8.))
                                .h(px(8.))
                                .rounded_full()
                                .bg(rgb(if running { 0x35C759 } else { 0x9CA3AF })),
                        )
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
                .when(installed && !running, |bar| {
                    let s_ui = start_ui.clone();
                    bar.child(
                        Button::new("talk-start-plamo")
                            .xsmall()
                            .primary()
                            .disabled(starting)
                            .label(if starting {
                                app.store.t("Starting…", "起動中…")
                            } else {
                                app.store.t("Start PLaMo", "PLaMo起動")
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                s_ui.update(cx, |s, _| s.starting = true);
                                let weak = s_ui.downgrade();
                                app.run_backend(
                                    |backend| async move {
                                        Ok(backend
                                            .youtube_talk_translate_start()
                                            .await
                                            .map_err(|e| e.to_string()))
                                    },
                                    move |app, res, cx| {
                                        let _ = weak.update(cx, |s, cx| {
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
                        .on_click(cx.listener(|app, _, _, cx| {
                            update_talk_config(app, cx, |c| {
                                c.talk_translate.easy_japanese = !c.talk_translate.easy_japanese;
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
                                app.store.t("Copied talk transcript", "翻訳トークをコピーしました"),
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
                                s.translations.clear();
                                s.errors.clear();
                                s.expanded_orig.clear();
                                s.last_translated_count = 0;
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
                .child(app.store.t("Loading video captions…", "動画の字幕を読み込み中…")),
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
                .t("No captions available for this video.", "この動画には利用可能な字幕がありません。")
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
            let key = (p.index, easy_jp);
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

            let bubble_texts = bubbles.cloned().unwrap_or_else(|| {
                vec![err.cloned().unwrap_or_else(|| "…".to_string())]
            });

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
        .w(px(340.))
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
