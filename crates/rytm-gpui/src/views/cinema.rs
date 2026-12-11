use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    future::Future,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext, Bounds, Context, Div, ElementId, Entity, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Subscription, Window, canvas,
    div, img, px, relative, rgb, rgba, size,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};
use rytm_core::{
    AppAxis, CinemaVideoMode, PlaybackStatus, SponsorSegment, VideoDetails, VideoItem,
};
use rytm_server::{BackendResult, PlayRequest, RytmBackend};

use crate::{
    WindowAction,
    app::{ControlAction, UltraFastApp},
    components::loading,
    http_client::{hero_cover_url, image_url, video_thumb_url},
    i18n::Text,
    icons::{IconName, icon},
    state::YtView,
    theme::RytmThemePalette,
    video::{
        StubVideoEngine, VideoBackendKind, create_native_video_engine, next_sponsor_skip_target,
        select_video_format_for_quality, stream_endpoint,
    },
};

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

const QUALITIES: [&str; 7] = ["auto", "2160p", "1440p", "1080p", "720p", "480p", "360p"];
const SPEEDS: [f32; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Quality,
    Speed,
    Captions,
}

#[derive(Default)]
struct CinemaState {
    _shortcuts: Option<Subscription>,
    initialized: bool,
    watcher: bool,
    last_view: Option<YtView>,
    progress_loaded: bool,
    progress: HashMap<String, (u64, u64)>,
    continuation_attempted: Option<String>,
    channel: Option<String>,
    engine_key: Option<(String, String)>,
    engine_error: Option<String>,
    streams_error: Option<String>,
    menu: Option<Menu>,
    scrub_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    audio_anchor: Option<(u64, u64, Instant)>,
    pending_seek: bool,
    seek_override: Option<(u64, u64, Instant)>,
    sponsor_retry_after: Option<Instant>,
    search_loading: bool,
    subs_loading: bool,
    watch_later_loading: bool,
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let app_ref = cx.weak_entity();
    let ui = window.use_keyed_state("youtube-cinema-state", cx, |window, cx| {
        let window_id = window.window_handle().window_id();
        let mut last_mute = None::<Instant>;
        let shortcuts = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() != window_id
                || event.input_preference == gpui::InputPreference::CharacterInput
                || window.focused_input(cx).is_some()
            {
                return;
            }
            let key = &event.keystroke;
            let modifiers = key.modifiers;
            if modifiers.control
                || modifiers.alt
                || modifiers.platform
                || modifiers.function
                || !matches!(key.key.as_str(), "m" | "escape")
            {
                return;
            }
            let _ = app_ref.update(cx, |app, cx| {
                if !in_cinema(app) || current_id(app).is_none() || overlay_open(app) {
                    return;
                }
                match (key.key.as_str(), modifiers.shift) {
                    ("m", true) => handoff(app, cx),
                    ("m", false) => {
                        let now = Instant::now();
                        let new_press = last_mute.is_none_or(|previous| {
                            now.duration_since(previous) > Duration::from_millis(250)
                        });
                        last_mute = Some(now);
                        if new_press {
                            toggle_mute(app, cx);
                        }
                    }
                    ("escape", false) if window.is_fullscreen() => {
                        app.window_action(WindowAction::ToggleFullscreen, window, cx)
                    }
                    _ => return,
                }
                cx.stop_propagation();
            });
        });
        CinemaState {
            _shortcuts: Some(shortcuts),
            ..CinemaState::default()
        }
    });
    if !ui.read(cx).initialized {
        if app.video_engine.label() == StubVideoEngine::LABEL {
            app.video_engine = create_native_video_engine();
            app.video_engine
                .set_caption_vtt(app.store.cinema_caption_vtt.as_deref());
        }
        app.store.video_engine_label = app.video_engine.label().into();
        ui.update(cx, |ui, _| ui.initialized = true);
    }

    if ui.read(cx).last_view != Some(app.store.yt_view) {
        ui.update(cx, |ui, _| {
            ui.last_view = Some(app.store.yt_view);
            ui.menu = None;
        });
        match app.store.yt_view {
            YtView::Home if app.store.yt_home.is_none() => load_home(app, &ui, None, cx),
            YtView::Subscriptions => load_subscriptions(app, &ui, cx),
            YtView::WatchLater => load_watch_later(app, &ui, cx),
            YtView::Cinema => {
                load_subscriptions(app, &ui, cx);
                load_watch_later(app, &ui, cx);
            }
            _ => {}
        }
    }
    if !ui.read(cx).progress_loaded {
        ui.update(cx, |ui, _| ui.progress_loaded = true);
        let state = ui.downgrade();
        app.run_backend(
            |backend| async move { backend.youtube_list_progress().await },
            move |_, progress, cx| {
                let _ = state.update(cx, |ui, _| {
                    ui.progress = progress
                        .into_iter()
                        .map(|item| (item.video_id, (item.position_ms, item.duration_ms)))
                        .collect();
                });
            },
            cx,
        );
    }

    let view = app.store.yt_view;
    let fullscreen = view == YtView::Cinema && window.is_fullscreen();
    let mut root = div().size_full().min_h_0().flex().flex_col();
    if !fullscreen {
        root = root.child(navigation(app, &ui, window, cx));
    }
    if view != YtView::Cinema {
        ensure_stopped(app, &ui, window, cx);
    }
    let body = match view {
        YtView::Home => home(app, &ui, window, cx).into_any_element(),
        YtView::Subscriptions => subscriptions(app, &ui, window, cx).into_any_element(),
        YtView::WatchLater => watch_later(app, &ui, window, cx).into_any_element(),
        YtView::Search => search_results(app, &ui, window, cx).into_any_element(),
        YtView::Cinema => watch(app, &ui, window, cx).into_any_element(),
    };
    root.child(body)
}

fn navigation(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Div {
    let input = if let Some(input) = &app.store.cinema_search_input {
        input.clone()
    } else {
        let placeholder = app.store.t("Search YouTube", "YouTube を検索");
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let submit_state = ui.clone();
        cx.subscribe_in(&input, window, move |app, input, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && !input.read(cx).is_composing() {
                submit_search(
                    app,
                    &submit_state,
                    input.read(cx).value().to_string(),
                    window,
                    cx,
                );
            }
        })
        .detach();
        app.store.cinema_search_input = Some(input.clone());
        input
    };
    let search_input = input.clone();
    let search_state = ui.clone();
    let tabs = [
        (YtView::Home, Text::Home),
        (YtView::Subscriptions, Text::Subscriptions),
        (YtView::WatchLater, Text::WatchLater),
        (YtView::Search, Text::Search),
        (YtView::Cinema, Text::Cinema),
    ];
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(tabs.into_iter().enumerate().map(|(index, (view, label))| {
                    pill(
                        ("youtube-tab", index),
                        app.store.tr(label),
                        view == app.store.yt_view,
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.dispatch(ControlAction::YouTube(view), window, cx);
                        app.window_focus.focus(window, cx);
                    }))
                })),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .min_w(px(235.0))
                .items_center()
                .gap_2()
                .child(
                    div().flex_1().child(
                        Input::new(&input)
                            .cleanable(true)
                            .aria_label(app.store.t("Search YouTube", "YouTube を検索")),
                    ),
                )
                .child(
                    pill("yt-search-submit", app.store.tr(Text::Search), false).on_click(
                        cx.listener(move |app, _, window, cx| {
                            submit_search(
                                app,
                                &search_state,
                                search_input.read(cx).value().to_string(),
                                window,
                                cx,
                            )
                        }),
                    ),
                ),
        )
}

fn submit_search(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    query: String,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let query = query.trim().to_owned();
    app.store.cinema_search_query.clone_from(&query);
    app.store.yt_search_results.clear();
    ui.update(cx, |ui, _| ui.search_loading = !query.is_empty());
    app.dispatch(ControlAction::YouTube(YtView::Search), window, cx);
    if query.is_empty() {
        return;
    }
    let requested = query.clone();
    let hide = app.store.cinema_hide_shorts;
    let state = ui.downgrade();
    app.run_backend(
        move |backend| async move { backend.youtube_search(query, hide).await },
        move |app, results, cx| {
            if app.store.cinema_search_query == requested && app.store.cinema_hide_shorts == hide {
                app.store.yt_search_results = results;
                if let Some(state) = state.upgrade() {
                    state.update(cx, |ui, _| ui.search_loading = false);
                }
            }
        },
        cx,
    );
}

fn pill(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .when(selected, |button| button.primary())
}

fn scroll(id: &'static str) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .px_4()
        .py_3()
}

fn title(label: impl Into<SharedString>) -> Div {
    div()
        .text_lg()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(label.into())
}

fn load_home(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    continuation: Option<String>,
    cx: &mut Context<UltraFastApp>,
) {
    if app.store.yt_home_loading {
        return;
    }
    app.store.yt_home_loading = true;
    let hide = app.store.cinema_hide_shorts;
    let token = continuation.clone();
    ui.update(cx, |ui, _| ui.continuation_attempted = token.clone());
    app.run_backend(
        move |backend| async move {
            Ok(match continuation {
                Some(token) => backend.youtube_home_continuation(token, hide).await,
                None => backend.youtube_home(hide).await,
            })
        },
        move |app, result, cx| {
            if app.store.cinema_hide_shorts != hide {
                return;
            }
            app.store.yt_home_loading = false;
            let mut page = match result {
                Ok(page) => page,
                Err(error) => {
                    app.store.toast("error", error.to_string());
                    return;
                }
            };
            if let Some(token) = token {
                let Some(home) = &mut app.store.yt_home else {
                    return;
                };
                if home.continuation.as_deref() != Some(&token) {
                    return;
                }
                let mut seen = home
                    .sections
                    .iter()
                    .flat_map(|section| section.items.iter().map(|item| item.id.clone()))
                    .collect::<HashSet<_>>();
                for mut section in page.sections.drain(..) {
                    section.items.retain(|item| seen.insert(item.id.clone()));
                    if section.items.is_empty() {
                        continue;
                    }
                    if let Some(previous) = home
                        .sections
                        .iter_mut()
                        .find(|previous| previous.title == section.title)
                    {
                        previous.items.extend(section.items);
                    } else {
                        home.sections.push(section);
                    }
                }
                home.continuation = page.continuation.filter(|next| *next != token);
            } else {
                app.store.yt_home = Some(page);
            }
            cx.notify();
        },
        cx,
    );
}

fn home(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let hide = app.store.cinema_hide_shorts;
    let change = ui.clone();
    let mut content = scroll("youtube-home").child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(title(app.store.tr(Text::Home)))
            .child(
                pill(
                    "hide-shorts",
                    app.store.t("Hide Shorts", "ショートを隠す"),
                    hide,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.store.cinema_hide_shorts = !app.store.cinema_hide_shorts;
                    app.store.yt_home = None;
                    app.store.yt_home_loading = false;
                    load_home(app, &change, None, cx);
                    cx.notify();
                })),
            ),
    );
    if let Some(home) = &app.store.yt_home {
        for (index, section) in home.sections.iter().enumerate() {
            content = content.child(
                div()
                    .pt_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children((!section.title.is_empty()).then(|| title(section.title.clone())))
                    .child(grid(
                        app,
                        ui,
                        section.items.iter(),
                        index,
                        false,
                        window,
                        cx,
                    )),
            );
        }
        if let Some(token) = home.continuation.clone() {
            let button_state = ui.clone();
            let button_token = token.clone();
            content = content.child(
                div().py_3().child(
                    pill(
                        "youtube-load-more",
                        app.store.t("Load more", "さらに表示"),
                        false,
                    )
                    .disabled(app.store.yt_home_loading)
                    .on_click(cx.listener(move |app, _, _, cx| {
                        load_home(app, &button_state, Some(button_token.clone()), cx)
                    })),
                ),
            );
            if !app.store.yt_home_loading
                && ui.read(cx).continuation_attempted.as_ref() != Some(&token)
            {
                let entity = cx.weak_entity();
                let state = ui.downgrade();
                content = content.child(
                    canvas(
                        move |bounds, window, cx| {
                            let clip = window.content_mask().bounds;
                            if bounds.origin.y < clip.bottom() && bounds.bottom() > clip.origin.y {
                                window.defer(cx, move |_, cx| {
                                    let Some(state) = state.upgrade() else { return };
                                    let _ = entity.update(cx, |app, cx| {
                                        if app.store.axis == AppAxis::YouTube
                                            && app.store.yt_view == YtView::Home
                                            && app
                                                .store
                                                .yt_home
                                                .as_ref()
                                                .and_then(|home| home.continuation.as_ref())
                                                == Some(&token)
                                            && state.read(cx).continuation_attempted.as_ref()
                                                != Some(&token)
                                        {
                                            load_home(app, &state, Some(token), cx);
                                            cx.notify();
                                        }
                                    });
                                });
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .w_full()
                    .h(px(1.0)),
                );
            }
        }
    } else if !app.store.yt_home_loading {
        let state = ui.clone();
        content = content.child(
            pill(
                "youtube-home-retry",
                app.store.t("Reload", "再読み込み"),
                false,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                load_home(app, &state, None, cx);
                cx.notify();
            })),
        );
    }
    let palette = current_palette(app);
    let is_ja = app.store.t("", "1") == "1";
    if app.store.yt_home_loading && app.store.yt_home.is_none() {
        return content.child(loading::youtube_skeleton_grid(
            app.store.anim_phase,
            &palette,
            is_ja,
            app.store
                .t("Tuning up YouTube Home", "YouTube ホームを準備中"),
            8,
            grid_card_width(app, window),
        ));
    }
    content.when(app.store.yt_home_loading, |content| {
        content.child(
            div().py_3().flex().items_center().child(
                div()
                    .px_3()
                    .py_2()
                    .rounded_full()
                    .bg(rgb(palette.elevated))
                    .border_1()
                    .border_color(rgb(palette.border))
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(loading::cinema_dots_indicator(
                        app.store.anim_phase,
                        palette.secondary_text,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.secondary_text))
                            .child(app.store.t("Loading more", "さらに読み込み中")),
                    ),
            ),
        )
    })
}

fn grid_card_width(app: &UltraFastApp, window: &Window) -> f32 {
    let sidebar = if app.store.focus_mode || app.store.fullscreen || window.is_fullscreen() {
        0.0
    } else {
        crate::components::sidebar::SIDEBAR_WIDTH
    };
    let avail = (f32::from(window.viewport_size().width) - sidebar - 32.0).max(240.0);
    let n = ((avail + 16.0) / 240.0).floor().max(1.0);
    ((avail - 16.0 * (n - 1.0)) / n).floor().max(180.0)
}

fn grid<'a>(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    videos: impl Iterator<Item = &'a VideoItem>,
    section: usize,
    removable: bool,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> Div {
    let palette = current_palette(app);
    let card_w = grid_card_width(app, window);
    let inner_w = (card_w - 12.0).max(120.0);
    let thumb_h = (inner_w * 9.0 / 16.0).round();
    let r_card = (u16::from(palette.radius_large) + 6).clamp(8, 14) as f32;
    let r_thumb = r_card - 4.0;
    let scale_factor = window.scale_factor();
    div().flex().flex_wrap().gap(px(16.0)).children(
        videos
            .filter(|video| !app.store.cinema_hide_shorts || !video.is_short)
            .enumerate()
            .map(|(index, video)| {
                let item = video.clone();
                let progress = ui.read(cx).progress.get(&video.id).copied();
                let thumbnail = video_thumb_url(&video.thumbnail_url, scale_factor);
                let channel = video.channel.clone();
                let duration = time(video.duration_ms);
                let thumb_bg = palette.well;
                let thumb_border = palette.border;
                let thumb_accent = palette.accent;
                let hover_bg = palette.elevated;
                let hover_border = palette.border_strong;
                let card_group: SharedString = format!("youtube-card-{section}-{index}").into();
                let card = div()
                    .id(card_group.clone())
                    .group(card_group.clone())
                    .cursor_pointer()
                    .p(px(6.0))
                    .rounded(px(r_card))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .hover(move |card| card.bg(rgb(hover_bg)).border_color(rgb(hover_border)))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        play_video(
                            app,
                            item.clone(),
                            progress.map(|(position, _)| position),
                            window,
                            cx,
                        )
                    }))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(thumb_h))
                            .rounded(px(r_thumb))
                            .overflow_hidden()
                            .bg(rgb(palette.well))
                            .children(thumbnail.map(|source| {
                                img(source)
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .with_loading(move || {
                                        loading::thumb_placeholder(
                                            thumb_bg,
                                            thumb_border,
                                            thumb_accent,
                                            IconName::Clapperboard,
                                        )
                                    })
                            }))
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .rounded(px(r_thumb))
                                    .border_1()
                                    .border_color(gpui::white().alpha(0.06)),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .bg(gpui::black().alpha(0.18))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .opacity(0.0)
                                    .group_hover(card_group, |style| style.opacity(1.0))
                                    .child(
                                        div()
                                            .size(px(44.0))
                                            .rounded_full()
                                            .bg(gpui::black().alpha(0.55))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                icon(IconName::Play)
                                                    .size(px(18.0))
                                                    .text_color(gpui::white()),
                                            ),
                                    ),
                            )
                            .when(video.duration_ms > 0, |thumb| {
                                thumb.child(
                                    div()
                                        .absolute()
                                        .bottom(px(6.0))
                                        .right(px(6.0))
                                        .h(px(18.0))
                                        .px(px(5.0))
                                        .rounded(px(4.0))
                                        .bg(gpui::black().alpha(0.78))
                                        .flex()
                                        .items_center()
                                        .text_size(px(11.0))
                                        .text_color(gpui::white())
                                        .child(duration),
                                )
                            })
                            .children(progress.filter(|(_, duration)| *duration > 0).map(
                                |(position, duration)| {
                                    div()
                                        .absolute()
                                        .bottom_0()
                                        .left_0()
                                        .right_0()
                                        .h(px(3.0))
                                        .bg(gpui::white().alpha(0.20))
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(ratio(position, duration)))
                                                .bg(rgb(palette.accent)),
                                        )
                                },
                            )),
                    )
                    .child(
                        div()
                            .pt(px(8.0))
                            .px(px(2.0))
                            .pb(px(2.0))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .h(px(36.0))
                                    .text_size(px(13.0))
                                    .line_height(px(18.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.foreground))
                                    .overflow_hidden()
                                    .line_clamp(2)
                                    .child(video.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(16.0))
                                    .truncate()
                                    .text_color(rgb(palette.muted_text))
                                    .child(channel),
                            ),
                    );
                div()
                    .w(px(card_w))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(card)
                    .when(removable, |tile| {
                        let id = video.id.clone();
                        tile.child(
                            pill(
                                ("remove-saved-video", index),
                                app.store.t("Remove", "削除"),
                                false,
                            )
                            .on_click(cx.listener(
                                move |app, _, _, cx| toggle_watch_later(app, id.clone(), None, cx),
                            )),
                        )
                    })
            }),
    )
}

fn load_subscriptions(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    cx: &mut Context<UltraFastApp>,
) {
    app.run_backend(
        |backend| async move { backend.youtube_subscriptions().await },
        |app, channels, _| app.store.yt_subs = channels,
        cx,
    );
    if app.store.yt_view == YtView::Subscriptions {
        ui.update(cx, |ui, _| ui.subs_loading = true);
        let state = ui.downgrade();
        app.run_backend(
            |backend| async move { backend.youtube_feed().await },
            move |app, feed, cx| {
                app.store.yt_feed = feed;
                if let Some(state) = state.upgrade() {
                    state.update(cx, |ui, _| ui.subs_loading = false);
                }
            },
            cx,
        );
    }
}

fn subscriptions(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let all = ui.clone();
    let selected = ui.read(cx).channel.as_deref();
    let subs_loading = ui.read(cx).subs_loading;
    let palette = current_palette(app);
    let is_ja = app.store.t("", "1") == "1";
    scroll("youtube-subscriptions").child(
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(title(app.store.tr(Text::Subscriptions)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        pill(
                            "yt-channel-all",
                            app.store.t("All channels", "すべてのチャンネル"),
                            selected.is_none(),
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            all.update(cx, |ui, cx| {
                                ui.channel = None;
                                cx.notify();
                            })
                        })),
                    )
                    .children(app.store.yt_subs.iter().enumerate().map(|(index, sub)| {
                        let id = sub.channel_id.clone();
                        let remove = sub.channel_id.clone();
                        let state = ui.clone();
                        let is_selected = selected == Some(&id);
                        div()
                            .flex()
                            .gap_1()
                            .items_center()
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded_md()
                            .p_1()
                            .children(
                                sub.avatar_url
                                    .as_deref()
                                    .and_then(image_url)
                                    .map(|source| img(source).size(px(20.0)).rounded_full()),
                            )
                            .child(
                                pill(("yt-channel", index), sub.name.clone(), is_selected)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        state.update(cx, |ui, cx| {
                                            ui.channel = Some(id.clone());
                                            cx.notify();
                                        })
                                    })),
                            )
                            .child(
                                pill(
                                    ("yt-unsubscribe", index),
                                    app.store.t("Unsubscribe", "登録解除"),
                                    false,
                                )
                                .on_click(cx.listener(
                                    move |app, _, _, cx| {
                                        toggle_subscription(app, remove.clone(), None, None, cx)
                                    },
                                )),
                            )
                    })),
            )
            .when(subs_loading && app.store.yt_feed.is_empty(), |content| {
                content.child(loading::youtube_skeleton_grid(
                    app.store.anim_phase,
                    &palette,
                    is_ja,
                    app.store
                        .t("Loading subscriptions", "登録チャンネルを読み込み中"),
                    8,
                    grid_card_width(app, window),
                ))
            })
            .when(!(subs_loading && app.store.yt_feed.is_empty()), |content| {
                content
                    .child(grid(
                        app,
                        ui,
                        app.store.yt_feed.iter().filter(|video| {
                            selected.is_none() || video.channel_id.as_deref() == selected
                        }),
                        0,
                        false,
                        window,
                        cx,
                    ))
                    .when(app.store.yt_feed.is_empty(), |content| {
                        content.child(
                            app.store
                                .t("No subscription videos", "登録チャンネルの動画はありません"),
                        )
                    })
            }),
    )
}

fn load_watch_later(app: &UltraFastApp, ui: &Entity<CinemaState>, cx: &mut Context<UltraFastApp>) {
    ui.update(cx, |ui, _| ui.watch_later_loading = true);
    let state = ui.downgrade();
    app.run_backend(
        |backend| async move { backend.youtube_watch_later().await },
        move |app, videos, cx| {
            app.store.yt_watch_later = videos;
            if let Some(state) = state.upgrade() {
                state.update(cx, |ui, _| ui.watch_later_loading = false);
            }
        },
        cx,
    );
}

fn watch_later(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let watch_later_loading = ui.read(cx).watch_later_loading;
    let palette = current_palette(app);
    let is_ja = app.store.t("", "1") == "1";
    scroll("youtube-watch-later").child(
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(title(app.store.tr(Text::WatchLater)))
            .when(
                watch_later_loading && app.store.yt_watch_later.is_empty(),
                |content| {
                    content.child(loading::youtube_skeleton_grid(
                        app.store.anim_phase,
                        &palette,
                        is_ja,
                        app.store.t("Loading Watch later", "後で見るを読み込み中"),
                        8,
                        grid_card_width(app, window),
                    ))
                },
            )
            .when(
                !(watch_later_loading && app.store.yt_watch_later.is_empty()),
                |content| {
                    content
                        .child(grid(
                            app,
                            ui,
                            app.store.yt_watch_later.iter(),
                            0,
                            true,
                            window,
                            cx,
                        ))
                        .when(app.store.yt_watch_later.is_empty(), |content| {
                            content
                                .child(app.store.t("No saved videos", "保存済みの動画はありません"))
                        })
                },
            ),
    )
}

fn search_results(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let search_loading = ui.read(cx).search_loading;
    let palette = current_palette(app);
    let is_ja = app.store.t("", "1") == "1";
    scroll("youtube-search-results").child(
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(title(if app.store.cinema_search_query.is_empty() {
                app.store.tr(Text::Search).to_owned()
            } else {
                app.store.cinema_search_query.clone()
            }))
            .when(
                search_loading && app.store.yt_search_results.is_empty(),
                |content| {
                    content.child(loading::youtube_skeleton_grid(
                        app.store.anim_phase,
                        &palette,
                        is_ja,
                        app.store.t("Searching YouTube", "YouTube を検索中"),
                        8,
                        grid_card_width(app, window),
                    ))
                },
            )
            .when(
                !(search_loading && app.store.yt_search_results.is_empty()),
                |content| {
                    content.child(grid(
                        app,
                        ui,
                        app.store.yt_search_results.iter(),
                        0,
                        false,
                        window,
                        cx,
                    ))
                },
            ),
    )
}

fn play_video(
    app: &mut UltraFastApp,
    video: VideoItem,
    progress: Option<u64>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if current_id(app) == Some(video.id.as_str()) {
        app.dispatch(ControlAction::YouTube(YtView::Cinema), window, cx);
        if app.store.playback.status == PlaybackStatus::Paused {
            app.run_backend(
                |backend| async move { backend.resume().await },
                |app, snapshot, _| app.store.set_playback(snapshot),
                cx,
            );
        }
        return;
    }
    let requested_id = video.id.clone();
    // Transition optimistically so Cinema opens immediately with cute loading feedback.
    app.store.axis = AppAxis::YouTube;
    app.store.yt_view = YtView::Cinema;
    app.store.playback.axis = AppAxis::YouTube;
    app.store.playback.current_video = Some(video.clone());
    app.store.playback.status = PlaybackStatus::Loading;
    app.store.playback.position_ms = progress.unwrap_or(0);
    app.store.reset_clock(progress.unwrap_or(0));
    app.store.playback.duration_ms = video.duration_ms;
    app.store.yt_watch_loading = true;
    cx.notify();
    app.run_backend(
        move |backend| {
            let request = PlayRequest {
                axis: Some(AppAxis::YouTube),
                video: Some(video),
                position_ms: progress,
                ..Default::default()
            };
            async move { backend.play(request).await }
        },
        move |app, snapshot, _| {
            if current_id(app) == Some(requested_id.as_str()) {
                app.store.set_playback(snapshot);
                app.store.yt_view = YtView::Cinema;
            }
        },
        cx,
    );
    app.window_focus.focus(window, cx);
}

fn toggle_watch_later(
    app: &UltraFastApp,
    id: String,
    item: Option<VideoItem>,
    cx: &mut Context<UltraFastApp>,
) {
    app.run_backend(
        move |backend| async move {
            if let Some(item) = item {
                backend.youtube_add_watch_later(item).await?;
            } else {
                backend.youtube_remove_watch_later(id).await?;
            }
            backend.youtube_watch_later().await
        },
        |app, items, _| app.store.yt_watch_later = items,
        cx,
    );
}

fn toggle_subscription(
    app: &UltraFastApp,
    id: String,
    name: Option<String>,
    avatar: Option<String>,
    cx: &mut Context<UltraFastApp>,
) {
    app.run_backend(
        move |backend| async move {
            if let Some(name) = name {
                backend.youtube_subscribe(id, name, avatar).await?;
            } else {
                backend.youtube_unsubscribe(id).await?;
            }
            tokio::try_join!(backend.youtube_subscriptions(), backend.youtube_feed())
        },
        |app, (channels, videos), _| {
            app.store.yt_subs = channels;
            app.store.yt_feed = videos;
        },
        cx,
    );
}

fn current_id(app: &UltraFastApp) -> Option<&str> {
    app.store
        .playback
        .current_video
        .as_ref()
        .map(|video| video.id.as_str())
}

fn watch_result<T: Send + 'static, F, Fut>(
    app: &UltraFastApp,
    id: &str,
    operation: F,
    complete: impl FnOnce(&mut UltraFastApp, BackendResult<T>, &mut Context<UltraFastApp>) + 'static,
    cx: &mut Context<UltraFastApp>,
) where
    F: FnOnce(Arc<dyn RytmBackend>, String) -> Fut + Send + 'static,
    Fut: Future<Output = BackendResult<T>> + Send + 'static,
{
    let requested = id.to_owned();
    let id = requested.clone();
    app.run_backend(
        move |backend| async move { Ok(operation(backend, id).await) },
        move |app, result, cx| {
            if current_id(app) == Some(requested.as_str()) {
                complete(app, result, cx);
            }
        },
        cx,
    );
}

fn load_watch(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    id: &str,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    app.video_engine.stop(Some(window));
    app.video_engine.set_caption_vtt(None);
    app.store.last_watch_video_id = Some(id.into());
    app.store.yt_watch = None;
    app.store.yt_streams = None;
    app.store.yt_comments.clear();
    app.store.sponsor_segments.clear();
    app.store.cinema_caption_lang = None;
    app.store.cinema_caption_vtt = None;
    app.store.scrub_dragging = false;
    app.store.scrub_hover_ratio = None;
    ui.update(cx, |ui, _| {
        ui.engine_key = None;
        ui.engine_error = None;
        ui.streams_error = None;
        ui.audio_anchor = None;
        ui.pending_seek = false;
        ui.seek_override = None;
        ui.sponsor_retry_after = None;
        ui.menu = None;
    });

    watch_result(
        app,
        id,
        |backend, id| async move { backend.youtube_video(id).await },
        |app, result, _| match result {
            Ok(details) => app.store.yt_watch = Some(details),
            Err(error) => app.store.toast("error", error.to_string()),
        },
        cx,
    );
    load_streams(app, ui, id, cx);
    watch_result(
        app,
        id,
        |backend, id| async move { backend.youtube_comments(id, 30).await },
        |app, result, _| app.store.yt_comments = result.unwrap_or_default(),
        cx,
    );
    watch_result(
        app,
        id,
        |backend, id| async move { backend.sponsorblock(id, Some(AppAxis::YouTube)).await },
        |app, result, _| app.store.sponsor_segments = result.unwrap_or_default(),
        cx,
    );
}

fn load_streams(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    id: &str,
    cx: &mut Context<UltraFastApp>,
) {
    app.store.yt_watch_loading = true;
    let state = ui.clone();
    watch_result(
        app,
        id,
        |backend, id| async move { backend.youtube_streams(id).await },
        move |app, result, cx| {
            app.store.yt_watch_loading = false;
            match result {
                Ok(streams) => app.store.yt_streams = Some(streams),
                Err(error) => state.update(cx, |ui, _| ui.streams_error = Some(error.to_string())),
            }
        },
        cx,
    );
}

fn ensure_stopped(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if ui.read(cx).engine_key.is_some() {
        app.video_engine.stop(Some(window));
        ui.update(cx, |ui, _| ui.engine_key = None);
    }
}

fn in_cinema(app: &UltraFastApp) -> bool {
    app.visible
        && !app.store.mini_mode
        && app.store.axis == AppAxis::YouTube
        && app.store.yt_view == YtView::Cinema
}

fn start_watcher(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &Window,
    cx: &mut Context<UltraFastApp>,
) {
    if !app.visible || ui.read(cx).watcher {
        return;
    }
    ui.update(cx, |ui, _| ui.watcher = true);
    let state = ui.downgrade();
    cx.spawn_in(window, async move |view, cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(70))
                .await;
            let keep_going = cx.update(|window, cx| {
                view.update(cx, |app, cx| {
                    if !in_cinema(app) || crate::app::is_window_minimized(window) {
                        app.video_engine.stop(Some(window));
                        if let Some(state) = state.upgrade() {
                            state.update(cx, |ui, _| {
                                ui.engine_key = None;
                                ui.watcher = false;
                            });
                        }
                        return false;
                    }
                    if app.store.playback.status != PlaybackStatus::Playing
                        && app
                            .video_engine
                            .status()
                            .is_some_and(|status| status.ends_with('…'))
                    {
                        cx.notify();
                    }
                    true
                })
            });
            if !matches!(keep_going, Ok(Ok(true))) {
                break;
            }
        }
    })
    .detach();
}

fn clock_position(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    cx: &mut Context<UltraFastApp>,
) -> u64 {
    let fallback = app.store.playback_position_ms();
    let playing = app.store.playback.status == PlaybackStatus::Playing;
    let duration = app.store.playback.duration_ms;
    let bound = |position: u64| {
        if duration == 0 {
            position
        } else {
            position.min(duration)
        }
    };
    let rate = app.store.playback.playback_rate;
    let sync = app
        .store
        .video_sync
        .as_ref()
        .filter(|frame| Some(frame.media_id.as_str()) == current_id(app));
    let now = Instant::now();
    let clock = ui.read(cx);
    if let Some((position, epoch, when)) = clock.seek_override {
        if now.duration_since(when) < Duration::from_secs(1)
            && sync.is_none_or(|frame| frame.sync_epoch == epoch)
        {
            return bound(position.saturating_add(if playing {
                elapsed_ms(when, rate)
            } else {
                0
            }));
        }
        ui.update(cx, |ui, _| ui.seek_override = None);
    }
    let Some(frame) = sync.filter(|frame| playing && frame.running) else {
        return fallback;
    };
    let when = match ui.read(cx).audio_anchor {
        Some((epoch, seq, when)) if epoch == frame.sync_epoch && seq == frame.seq => when,
        _ => {
            ui.update(cx, |ui, _| {
                ui.audio_anchor = Some((frame.sync_epoch, frame.seq, now))
            });
            now
        }
    };
    if when.elapsed() > Duration::from_secs(1) {
        return fallback;
    }
    bound(
        frame
            .media_pts_ms
            .saturating_add(elapsed_ms(when, frame.rate)),
    )
}

fn elapsed_ms(since: Instant, rate: f32) -> u64 {
    (since.elapsed().as_secs_f64() * 1000.0 * f64::from(rate)) as u64
}

fn seek(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    position: u64,
    sponsor: bool,
    cx: &mut Context<UltraFastApp>,
) {
    let Some(id) = current_id(app).map(str::to_owned) else {
        return;
    };
    if ui.read(cx).pending_seek {
        return;
    }
    let epoch = app
        .store
        .video_sync
        .as_ref()
        .map_or(0, |frame| frame.sync_epoch);
    ui.update(cx, |ui, _| {
        ui.pending_seek = true;
        if sponsor {
            ui.sponsor_retry_after = Some(Instant::now() + Duration::from_secs(2));
        }
    });
    let state = ui.clone();
    watch_result(
        app,
        &id,
        move |backend, _| async move { backend.seek(position).await },
        move |app, result, cx| {
            state.update(cx, |ui, _| ui.pending_seek = false);
            match result {
                Ok(snapshot) => {
                    let position = snapshot.position_ms;
                    app.store.set_playback(snapshot);
                    state.update(cx, |ui, _| {
                        ui.seek_override = Some((position, epoch, Instant::now()));
                    });
                    let _ = app.video_engine.seek(position);
                    if sponsor {
                        app.store.toast("info", app.store.tr(Text::SponsorSkipped));
                    }
                }
                Err(error) => app.store.toast("error", error.to_string()),
            }
        },
        cx,
    );
}

fn load_engine(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    id: &str,
    position: u64,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if app.store.cinema_audio_only
        || app.store.playback.video_mode == Some(CinemaVideoMode::MuxedBrowser)
        || matches!(app.store.playback.status, PlaybackStatus::Error(_))
    {
        ensure_stopped(app, ui, window, cx);
        return;
    }
    let Some(streams) = app
        .store
        .yt_streams
        .as_ref()
        .filter(|streams| streams.video_id == id)
    else {
        return;
    };
    let quality = app.store.cinema_quality.clone();
    let key = (id.to_owned(), quality.clone());
    if ui.read(cx).engine_key.as_ref() == Some(&key) && app.video_engine.is_loaded() {
        return;
    }
    ui.update(cx, |ui, _| {
        ui.engine_key = Some(key);
        ui.engine_error = None;
    });
    app.video_engine.stop(Some(window));
    let selected = select_video_format_for_quality(&streams.formats, &quality);
    if let Some(format) = selected
        && stream_endpoint(
            &app.store.local_base_url,
            id,
            &app.store.api_token,
            format.itag,
        )
        .is_none()
    {
        ui.update(cx, |ui, _| {
            ui.engine_error = Some(
                app.store
                    .t(
                        "Guarded video stream proxy is unavailable.",
                        "保護された動画ストリームプロキシが利用できません。",
                    )
                    .to_owned(),
            );
        });
        return;
    }
    let result = app.video_engine.load_preferred(
        streams,
        &app.store.local_base_url,
        &app.store.api_token,
        position,
        &quality,
        None,
    );
    ui.update(cx, |ui, _| {
        ui.engine_error = result.err().map(|error| error.to_string())
    });
}

fn watch(
    app: &mut UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let Some(id) = current_id(app).map(str::to_owned) else {
        ensure_stopped(app, ui, window, cx);
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(app.store.tr(Text::NothingPlaying));
    };
    if app.store.last_watch_video_id.as_deref() != Some(id.as_str()) {
        load_watch(app, ui, &id, window, cx);
    }
    start_watcher(app, ui, window, cx);
    let fullscreen = window.is_fullscreen();
    let position = clock_position(app, ui, cx);
    let playing = app.store.playback.status == PlaybackStatus::Playing;
    if !app.visible || crate::app::is_window_minimized(window) {
        ensure_stopped(app, ui, window, cx);
    } else if in_cinema(app) {
        load_engine(app, ui, &id, position, window, cx);
        app.video_engine
            .sync_clock(position, playing, app.store.playback.playback_rate, window);
        let label = app.video_engine.label();
        if app.store.video_engine_label != label {
            app.store.video_engine_label = label.into();
        }
        let sponsor_ready = !app.store.scrub_dragging
            && !ui.read(cx).pending_seek
            && ui
                .read(cx)
                .sponsor_retry_after
                .is_none_or(|until| Instant::now() >= until);
        if playing
            && sponsor_ready
            && let Some(target) = next_sponsor_skip_target(
                position,
                &app.store.sponsor_segments,
                &app.store.config.sponsorblock_video_categories,
            )
        {
            let duration = app.store.playback.duration_ms.max(
                app.store
                    .playback
                    .current_video
                    .as_ref()
                    .map_or(0, |video| video.duration_ms),
            );
            let target = if duration > 0 {
                target.min(duration)
            } else {
                target
            };
            if target > position {
                seek(app, ui, target, true, cx);
            }
        }
    }

    let video = app
        .store
        .playback
        .current_video
        .as_ref()
        .expect("active video");
    let details = app
        .store
        .yt_watch
        .as_ref()
        .filter(|details| details.video.id == id);
    let display_video = details.map_or(video, |details| &details.video);
    let stage = stage(app, ui, display_video, position, fullscreen, window, cx);
    let hud = controls(app, ui, display_video, position, fullscreen, cx);
    let mut body = div()
        .flex()
        .flex_1()
        .flex_col()
        .min_h_0()
        .w_full()
        .child(stage)
        .child(hud);
    if !fullscreen {
        body = body.child(metadata(app, ui, display_video, details, window, cx));
    }
    if app.store.talk_translate_open {
        return div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(body.flex_1().min_w_0())
            .child(super::talk_translate::render(app, &id, position, window, cx));
    }
    body
}

fn stage(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    position: u64,
    fullscreen: bool,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> Div {
    let engine = &app.video_engine;
    let audio_only = app.store.cinema_audio_only;
    let native_child = !audio_only && engine.backend_kind() == VideoBackendKind::Mpv;
    let mut content = div()
        .relative()
        .w_full()
        .min_h_0()
        .bg(rgb(0x080b12))
        .overflow_hidden();
    content = if fullscreen {
        content.flex_1()
    } else {
        let height = f32::from(window.viewport_size().height)
            * if app.store.cinema_theater { 0.62 } else { 0.45 };
        content.h(px(height.clamp(130.0, 720.0))).flex_shrink_0()
    };
    let error = ui
        .read(cx)
        .engine_error
        .as_deref()
        .or(ui.read(cx).streams_error.as_deref());
    let playback_error = match &app.store.playback.status {
        PlaybackStatus::Error(message) if !message.trim().is_empty() => Some(message.as_str()),
        _ => None,
    };
    let video_frame = engine.current_frame();
    let has_frame = video_frame.is_some();
    let status = if audio_only {
        Some(app.store.t("Audio only", "音声のみ"))
    } else if let Some(message) = playback_error {
        Some(message)
    } else if app.store.playback.video_mode == Some(CinemaVideoMode::MuxedBrowser) {
        Some(app.store.t(
            "Native Cinema audio is unavailable for this video.",
            "この動画のネイティブ音声を開始できませんでした。",
        ))
    } else {
        error.or(engine.status()).or_else(|| {
            if app.store.yt_watch_loading {
                return Some(app.store.tr(Text::Loading));
            }
            (!has_frame && !native_child).then_some(app.store.tr(Text::Loading))
        })
    };
    if !audio_only {
        if let Some(frame) = video_frame {
            content = content.child(
                img(frame.image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            );
        } else {
            content = content.children(hero_cover_url(&video.thumbnail_url).map(|source| {
                img(source)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .opacity(0.35)
            }));
        }
    } else {
        content = content.children(hero_cover_url(&video.thumbnail_url).map(|source| {
            img(source)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Contain)
                .opacity(0.52)
        }));
    }
    let palette = current_palette(app);
    let show_viewfinder = !audio_only
        && error.is_none()
        && playback_error.is_none()
        && app.store.playback.video_mode != Some(CinemaVideoMode::MuxedBrowser)
        && !has_frame
        && status.is_some();
    if show_viewfinder {
        let status_line = if app.store.yt_watch_loading || app.store.yt_streams.is_none() {
            app.store.t("Resolving streams…", "ストリーム準備中…")
        } else {
            engine
                .status()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    app.store
                        .t("Buffering video frames…", "映像フレームをバッファ中…")
                })
        };
        content = content.child(div().absolute().inset_0().child(
            loading::cinema_viewfinder_overlay(
                app.store.anim_phase,
                &palette,
                video.title.clone(),
                status_line,
            ),
        ));
    } else if let Some(status) = status {
        content = content.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .text_sm()
                        .bg(rgba(0x121826e8))
                        .text_color(gpui::white())
                        .child(status.to_owned()),
                ),
        );
    }
    let view = cx.weak_entity();
    let show_native = !overlay_open(app);
    content = content.child(
        canvas(
            move |mut bounds, window, cx| {
                let clip = window.content_mask().bounds;
                let visible = bounds.intersect(&clip);
                let clipped = if native_child {
                    visible.size.width <= Pixels::ZERO
                        || visible.size.height <= Pixels::ZERO
                        || (f32::from(bounds.size.width) - f32::from(visible.size.width)).abs()
                            > 2.0
                        || (f32::from(bounds.size.height) - f32::from(visible.size.height)).abs()
                            > 2.0
                } else {
                    visible.size.width <= Pixels::ZERO || visible.size.height <= Pixels::ZERO
                };
                if !show_native || clipped {
                    bounds.size = size(Pixels::ZERO, Pixels::ZERO);
                } else if native_child {
                    bounds = visible;
                }
                let _ = view.update(cx, |app, _| {
                    app.video_engine.set_viewport_rect(bounds, window)
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .size_full(),
    );
    let caption = engine.active_caption(position);
    let caption_text = |text: String| {
        div()
            .rounded_sm()
            .px_3()
            .py_1()
            .bg(rgba(0x05070ce8))
            .text_color(gpui::white())
            .text_lg()
            .text_center()
            .whitespace_normal()
            .child(text)
    };
    if native_child && app.store.cinema_caption_lang.is_some() {
        // The Win32 child paints above GPUI, so its viewport ends above the caption band.
        div()
            .when(fullscreen, |stage| stage.flex_1())
            .flex()
            .flex_col()
            .min_h_0()
            .w_full()
            .child(content)
            .child(
                div()
                    .min_h(px(50.0))
                    .max_h(px(112.0))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(0x080b12))
                    .children(caption.map(caption_text)),
            )
    } else {
        content.children(caption.map(|text| {
            div()
                .absolute()
                .bottom_3()
                .left_3()
                .right_3()
                .flex()
                .justify_center()
                .child(caption_text(text))
        }))
    }
}

fn overlay_open(app: &UltraFastApp) -> bool {
    app.store.copilot_open
        || app.store.palette_open
        || app.store.settings_open
        || app.store.shortcuts_open
        || app.store.queue_open
        || app.store.theme_popover_open
        || app.store.account_popover_open
        || app.store.speed_popover_open
        || app.store.sleep_popover_open
}

fn handoff(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let id = current_id(app).map(str::to_owned);
    let position = app.store.playback_position_ms();
    app.run_backend(
        move |backend| async move { backend.handoff(AppAxis::Music, id, Some(position)).await },
        |app, snapshot, _| app.store.set_playback(snapshot),
        cx,
    );
}

fn toggle_mute(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let mute = !app.store.playback.muted;
    app.run_backend(
        move |backend| async move { backend.set_volume(None, Some(mute), None).await },
        |app, snapshot, _| app.store.set_playback(snapshot),
        cx,
    );
}

fn set_caption(app: &mut UltraFastApp, language: Option<String>, cx: &mut Context<UltraFastApp>) {
    app.store.cinema_caption_lang.clone_from(&language);
    app.store.cinema_caption_vtt = None;
    app.video_engine.set_caption_vtt(None);
    let (Some(id), Some(language)) = (current_id(app), language) else {
        cx.notify();
        return;
    };
    let requested = language.clone();
    watch_result(
        app,
        id,
        move |backend, id| async move { backend.youtube_captions(id, Some(language)).await },
        move |app, result, _| {
            if app.store.cinema_caption_lang.as_ref() != Some(&requested) {
                return;
            }
            match result {
                Ok(vtt) => {
                    app.video_engine.set_caption_vtt(Some(&vtt));
                    app.store.cinema_caption_vtt = Some(vtt);
                }
                Err(error) => {
                    app.store.cinema_caption_lang = None;
                    app.store.toast("error", error.to_string());
                }
            }
        },
        cx,
    );
}

fn controls(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    position: u64,
    fullscreen: bool,
    cx: &Context<UltraFastApp>,
) -> Div {
    let playing = matches!(
        app.store.playback.status,
        PlaybackStatus::Playing | PlaybackStatus::Loading
    );
    let label = if playing { Text::Pause } else { Text::Play };
    let mute = if app.store.playback.muted {
        Text::Unmute
    } else {
        Text::Mute
    };
    let audio_only = app.store.cinema_audio_only;
    let theater = app.store.cinema_theater;
    let duration = if app.store.playback.duration_ms > 0 {
        app.store.playback.duration_ms
    } else {
        video.duration_ms
    };
    let menu = ui.read(cx).menu;
    let captions = app
        .store
        .yt_streams
        .as_ref()
        .map(|streams| streams.captions.as_slice())
        .filter(|tracks| !tracks.is_empty())
        .or_else(|| {
            app.store
                .yt_watch
                .as_ref()
                .map(|details| details.captions.as_slice())
        })
        .unwrap_or_default();

    let mut bar = div()
        .flex()
        .flex_col()
        .gap_1()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background);
    if app.store.cinema_hud_visible {
        bar = bar.child(scrub_bar(app, ui, video, position, duration, cx));
    }
    let mut actions = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(
            pill("yt-play-pause", app.store.tr(label), true).on_click(cx.listener(
                move |app, _, window, cx| {
                    app.window_focus.focus(window, cx);
                    app.run_backend(
                        move |backend| async move {
                            if playing {
                                backend.pause().await
                            } else {
                                backend.resume().await
                            }
                        },
                        |app, snapshot, _| app.store.set_playback(snapshot),
                        cx,
                    );
                },
            )),
        )
        .child(
            pill("yt-mute", app.store.tr(mute), app.store.playback.muted).on_click(cx.listener(
                |app, _, window, cx| {
                    app.window_focus.focus(window, cx);
                    toggle_mute(app, cx);
                },
            )),
        )
        .child(
            div()
                .px_2()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(format!("{} / {}", time(position), time(duration))),
        );
    for (item, id, label) in [
        (
            Menu::Quality,
            "yt-quality",
            format!(
                "{} · {}",
                app.store.t("Quality", "画質"),
                quality_label(app, &app.store.cinema_quality)
            ),
        ),
        (
            Menu::Speed,
            "yt-speed",
            format!("{}×", app.store.playback.playback_rate),
        ),
        (
            Menu::Captions,
            "yt-captions",
            app.store.t("Captions", "字幕").to_owned(),
        ),
    ] {
        let state = ui.clone();
        actions = actions.child(
            pill(
                id,
                label,
                menu == Some(item)
                    || (item == Menu::Captions && app.store.cinema_caption_lang.is_some()),
            )
            .disabled(item == Menu::Captions && captions.is_empty())
            .on_click(cx.listener(move |_, _, _, cx| {
                state.update(cx, |ui, cx| {
                    ui.menu = (ui.menu != Some(item)).then_some(item);
                    cx.notify();
                })
            })),
        );
    }
    let state = ui.clone();
    actions = actions
        .child(
            pill(
                "yt-audio-only",
                app.store.t("Audio only", "音声のみ"),
                audio_only,
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                app.store.cinema_audio_only = !app.store.cinema_audio_only;
                if app.store.cinema_audio_only {
                    ensure_stopped(app, &state, window, cx);
                }
                cx.notify();
            })),
        )
        .child(
            pill("yt-theater", app.store.t("Theater", "シアター"), theater)
                .disabled(fullscreen)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.store.cinema_theater = !app.store.cinema_theater;
                    cx.notify();
                })),
        )
        .child(
            pill("yt-fullscreen", app.store.tr(Text::Fullscreen), fullscreen).on_click(
                cx.listener(|app, _, window, cx| {
                    app.window_action(WindowAction::ToggleFullscreen, window, cx)
                }),
            ),
        )
        .child(
            pill("yt-handoff", app.store.tr(Text::Music), false)
                .on_click(cx.listener(|app, _, _, cx| handoff(app, cx))),
        )
        .child(
            pill(
                "yt-timeline-toggle",
                app.store.t("Timeline", "タイムライン"),
                app.store.cinema_hud_visible,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.store.cinema_hud_visible = !app.store.cinema_hud_visible;
                cx.notify();
            })),
        );
    if app.store.config.talk_translate.enabled || app.store.talk_translate_open {
        actions = actions.child(
            pill(
                "yt-talk-translate",
                app.store.t("Talk", "Talk翻訳"),
                app.store.talk_translate_open,
            )
            .on_click(cx.listener(|app, _, window, cx| {
                app.dispatch(ControlAction::ToggleTalkTranslate, window, cx);
            })),
        );
    }
    if ui.read(cx).streams_error.is_some()
        || ui.read(cx).engine_error.is_some()
        || app
            .video_engine
            .status()
            .is_some_and(|status| !status.ends_with('…'))
    {
        let state = ui.clone();
        actions = actions.child(
            pill(
                "yt-video-retry",
                app.store.t("Retry video", "動画を再試行"),
                false,
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                ensure_stopped(app, &state, window, cx);
                state.update(cx, |ui, _| {
                    ui.engine_error = None;
                    ui.streams_error = None;
                });
                if app.store.yt_streams.is_none()
                    && let Some(id) = current_id(app).map(str::to_owned)
                {
                    load_streams(app, &state, &id, cx);
                }
                cx.notify();
            })),
        );
    }
    bar = bar.child(actions);
    if let Some(menu) = menu {
        let mut choices = div().flex().flex_wrap().gap_1().pb_1();
        match menu {
            Menu::Quality => {
                choices =
                    choices.children(QUALITIES.into_iter().enumerate().map(|(index, quality)| {
                        let state = ui.clone();
                        pill(
                            ("yt-quality-option", index),
                            quality_label(app, quality),
                            app.store.cinema_quality == quality,
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.store.cinema_quality = quality.into();
                            state.update(cx, |ui, _| ui.menu = None);
                            cx.notify();
                        }))
                    }));
            }
            Menu::Speed => {
                choices = choices.children(SPEEDS.into_iter().enumerate().map(|(index, speed)| {
                    let state = ui.clone();
                    pill(
                        ("yt-speed-option", index),
                        format!("{speed}×"),
                        app.store.playback.playback_rate == speed,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        state.update(cx, |ui, _| ui.menu = None);
                        app.run_backend(
                            move |backend| async move {
                                backend.set_volume(None, None, Some(speed)).await
                            },
                            |app, snapshot, _| app.store.set_playback(snapshot),
                            cx,
                        );
                        cx.notify();
                    }))
                }));
            }
            Menu::Captions => {
                let state = ui.clone();
                let mut seen = HashSet::new();
                choices = choices
                    .child(
                        pill(
                            "yt-captions-off",
                            app.store.t("Off", "オフ"),
                            app.store.cinema_caption_lang.is_none(),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            state.update(cx, |ui, _| ui.menu = None);
                            set_caption(app, None, cx);
                        })),
                    )
                    .children(
                        captions
                            .iter()
                            .filter(|track| seen.insert(track.lang_code.as_str()))
                            .enumerate()
                            .map(|(index, track)| {
                                let state = ui.clone();
                                let locale = track.lang_code.clone();
                                let label = if track.is_asr {
                                    format!("{} ({})", track.name, app.store.t("auto", "自動"))
                                } else {
                                    track.name.clone()
                                };
                                pill(
                                    ("yt-caption-option", index),
                                    label,
                                    app.store.cinema_caption_lang.as_ref() == Some(&locale),
                                )
                                .on_click(cx.listener(
                                    move |app, _, _, cx| {
                                        state.update(cx, |ui, _| ui.menu = None);
                                        set_caption(app, Some(locale.clone()), cx);
                                    },
                                ))
                            }),
                    );
            }
        }
        bar = bar.child(choices);
    }
    bar
}

fn quality_label(app: &UltraFastApp, quality: &str) -> SharedString {
    match quality {
        "auto" => app.store.t("Auto", "自動").into(),
        "2160p" => "2160p 4K".into(),
        value => value.to_owned().into(),
    }
}

fn ratio(position: u64, duration: u64) -> f32 {
    if duration == 0 {
        0.0
    } else {
        (position.min(duration) as f64 / duration as f64) as f32
    }
}

fn time(position: u64) -> String {
    let seconds = position / 1000;
    let minutes = seconds / 60;
    if minutes < 60 {
        format!("{}:{:02}", minutes, seconds % 60)
    } else {
        format!("{}:{:02}:{:02}", minutes / 60, minutes % 60, seconds % 60)
    }
}

fn mouse_ratio(bounds: &Cell<Option<Bounds<Pixels>>>, x: Pixels) -> Option<f32> {
    let bounds = bounds.get()?;
    if bounds.size.width <= Pixels::ZERO {
        return None;
    }
    Some(((x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0))
}

fn scrub_bar(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    position: u64,
    duration: u64,
    cx: &Context<UltraFastApp>,
) -> Div {
    if duration == 0 {
        return div();
    }
    let marks = ui.read(cx).scrub_bounds.clone();
    let down = marks.clone();
    let moved = marks.clone();
    let ended = marks.clone();
    let out = marks.clone();
    let inside_state = ui.clone();
    let outside_state = ui.clone();
    let display = app
        .store
        .scrub_hover_ratio
        .filter(|_| app.store.scrub_dragging)
        .unwrap_or(ratio(position, duration));
    let release = move |app: &mut UltraFastApp,
                        position: Option<f32>,
                        window: &mut Window,
                        cx: &mut Context<UltraFastApp>,
                        state: &Entity<CinemaState>| {
        if !app.store.scrub_dragging {
            return;
        }
        app.store.scrub_dragging = false;
        app.store.scrub_hover_ratio = None;
        if let Some(position) = position {
            seek(
                app,
                state,
                (position as f64 * duration as f64).round() as u64,
                false,
                cx,
            );
        }
        app.window_focus.focus(window, cx);
        cx.notify();
    };
    let palette = current_palette(app);
    let accent = palette.accent;
    div()
        .group("cinema-scrub-bar")
        .relative()
        .flex()
        .items_center()
        .h(px(23.0))
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                app.store.scrub_dragging = true;
                app.store.scrub_hover_ratio = mouse_ratio(&down, event.position.x);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |app, event: &MouseMoveEvent, _, cx| {
            if app.store.scrub_dragging {
                app.store.scrub_hover_ratio = mouse_ratio(&moved, event.position.x);
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseUpEvent, window, cx| {
                release(
                    app,
                    mouse_ratio(&ended, event.position.x),
                    window,
                    cx,
                    &inside_state,
                );
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseUpEvent, window, cx| {
                release(
                    app,
                    mouse_ratio(&out, event.position.x),
                    window,
                    cx,
                    &outside_state,
                );
            }),
        )
        .child(
            canvas(move |bounds, _, _| marks.set(Some(bounds)), |_, _, _, _| {})
                .absolute()
                .inset_0()
                .size_full(),
        )
        .child(
            div()
                .relative()
                .h(px(4.0))
                .group_hover("cinema-scrub-bar", |style| style.h(px(6.0)))
                .w_full()
                .bg(cx.theme().muted)
                .rounded_full()
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(display))
                        .bg(rgb(accent))
                        .rounded_full(),
                )
                .children(
                    app.store
                        .sponsor_segments
                        .iter()
                        .filter(|segment| {
                            segment.end_ms > segment.start_ms && segment.start_ms < duration
                        })
                        .map(|segment| {
                            let start = ratio(segment.start_ms, duration);
                            let span = ratio(segment.end_ms, duration) - start;
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(relative(start))
                                .w(relative(span))
                                .bg(segment_color(segment))
                        }),
                )
                .children(
                    video
                        .chapters
                        .iter()
                        .filter(|chapter| chapter.start_ms < duration)
                        .map(|chapter| {
                            div()
                                .absolute()
                                .left(relative(ratio(chapter.start_ms, duration)))
                                .top_0()
                                .bottom_0()
                                .w(px(1.5))
                                .bg(gpui::white().alpha(0.85))
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(display))
                        .top(px(-3.0))
                        .ml(px(-6.0))
                        .size(px(12.0))
                        .rounded_full()
                        .bg(rgb(accent))
                        .opacity(0.0)
                        .when(app.store.scrub_dragging, |thumb| thumb.opacity(1.0))
                        .group_hover("cinema-scrub-bar", |style| style.opacity(1.0)),
                ),
        )
}

fn segment_color(segment: &SponsorSegment) -> gpui::Rgba {
    rgb(match segment.category.as_str() {
        "sponsor" => 0x36be79,
        "intro" | "outro" => 0x46bdf0,
        "selfpromo" | "interaction" => 0xe1b547,
        _ => 0xa78af5,
    })
}

fn metadata(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    details: Option<&VideoDetails>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let mut actions = div().flex().flex_wrap().gap_1();
    if let Some(id) = &video.channel_id {
        let subscribed = app
            .store
            .yt_subs
            .iter()
            .any(|channel| channel.channel_id == *id);
        let id = id.clone();
        let name = (!subscribed).then(|| video.channel.clone());
        let avatar = video.channel_avatar.clone();
        actions = actions.child(
            pill(
                "yt-subscribe-current",
                if subscribed {
                    app.store.t("Unsubscribe", "登録解除")
                } else {
                    app.store.t("Subscribe", "登録")
                },
                subscribed,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                toggle_subscription(app, id.clone(), name.clone(), avatar.clone(), cx)
            })),
        );
    }
    let saved = app
        .store
        .yt_watch_later
        .iter()
        .any(|item| item.id == video.id);
    let id = video.id.clone();
    let item = (!saved).then(|| video.clone());
    actions = actions.child(
        pill(
            "yt-save-current",
            if saved {
                app.store.t("Remove from Watch later", "後で見るから削除")
            } else {
                app.store.tr(Text::WatchLater)
            },
            saved,
        )
        .on_click(
            cx.listener(move |app, _, _, cx| toggle_watch_later(app, id.clone(), item.clone(), cx)),
        ),
    );
    let mut info = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(title(video.title.clone()))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .children(
                    video
                        .channel_avatar
                        .as_deref()
                        .and_then(image_url)
                        .map(|source| img(source).size(px(30.0)).rounded_full()),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(video.channel.clone()),
                )
                .children(
                    details
                        .and_then(|details| details.subscriber_count_text.clone())
                        .map(|subscribers| div().text_xs().child(subscribers)),
                )
                .child(actions),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .children(
                    video
                        .view_count_text
                        .clone()
                        .map(|views| div().child(views)),
                )
                .children(
                    video
                        .published_text
                        .clone()
                        .map(|published| div().child(published)),
                )
                .children(
                    details
                        .and_then(|details| details.like_count_text.as_ref())
                        .filter(|text| !text.is_empty())
                        .map(|likes| div().child(format!("{} {likes}", app.store.tr(Text::Liked)))),
                ),
        )
        .children(
            video
                .description
                .clone()
                .filter(|text| !text.is_empty())
                .map(|description| {
                    div()
                        .text_sm()
                        .bg(cx.theme().secondary)
                        .rounded_md()
                        .p_3()
                        .whitespace_normal()
                        .child(description)
                }),
        );
    if !video.chapters.is_empty() {
        info = info.child(
            pill(
                "yt-chapters",
                app.store.t("Chapters", "チャプター"),
                app.store.cinema_chapters_open,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.store.cinema_chapters_open = !app.store.cinema_chapters_open;
                cx.notify();
            })),
        );
        if app.store.cinema_chapters_open {
            info = info.child(div().flex().flex_wrap().gap_1().children(
                video.chapters.iter().enumerate().map(|(index, chapter)| {
                    let position = chapter.start_ms;
                    let state = ui.clone();
                    pill(
                        ("yt-chapter", index),
                        format!("{}  {}", time(position), chapter.title),
                        false,
                    )
                    .on_click(
                        cx.listener(move |app, _, _, cx| seek(app, &state, position, false, cx)),
                    )
                }),
            ));
        }
    }
    info = info.child(
        pill(
            "yt-comments",
            format!(
                "{} ({})",
                app.store.t("Comments", "コメント"),
                app.store.yt_comments.len()
            ),
            app.store.cinema_comments_open,
        )
        .on_click(cx.listener(|app, _, _, cx| {
            app.store.cinema_comments_open = !app.store.cinema_comments_open;
            cx.notify();
        })),
    );
    if app.store.cinema_comments_open {
        info = info.child(div().flex().flex_col().gap_2().children(
            app.store.yt_comments.iter().map(|comment| {
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .children(
                        comment
                            .avatar_url
                            .as_deref()
                            .and_then(image_url)
                            .map(|source| img(source).size(px(28.0)).rounded_full()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .items_center()
                                    .text_xs()
                                    .child(comment.author.clone())
                                    .child(
                                        div()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(comment.published_text.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .whitespace_normal()
                                    .child(comment.text.clone()),
                            ),
                    )
            }),
        ));
    }
    if let Some(details) = details.filter(|details| !details.related.is_empty()) {
        info = info
            .child(title(app.store.t("Related videos", "関連動画")))
            .child(grid(app, ui, details.related.iter(), 0, false, window, cx));
    }
    scroll("youtube-video-details").child(info)
}
