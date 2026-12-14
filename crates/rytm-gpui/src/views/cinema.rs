use std::{
    cell::{Cell, RefCell},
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
    SharedString, SharedUri, StatefulInteractiveElement, Styled, StyledImage, Subscription, Window,
    canvas, div, img, px, relative, rgb, rgba, size,
};
use gpui_component::{
    ActiveTheme, Disableable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    tooltip::Tooltip,
};
use rytm_core::{
    AppAxis, CinemaVideoMode, GlassMode, PlaybackStatus, SponsorSegment, VideoDetails, VideoItem,
};
use rytm_server::{BackendResult, PlayRequest, RytmBackend};

use crate::{
    WindowAction,
    app::{ControlAction, UltraFastApp},
    components::{loading, volume},
    glass::{self, Surface, cast, glass_hover, glass_mode, glass_plate, jacket_shadow, plate},
    http_client::{card_thumbnail_url, hero_cover_url, image_url},
    i18n::{Locale, Text},
    icons::{IconName, icon},
    state::{YtSearchStatus, YtView},
    theme::RytmThemePalette,
    video::{
        StubVideoEngine, VideoBackendKind, create_native_video_engine, next_sponsor_skip_target,
        select_video_format_for_quality, stream_endpoint,
    },
};

mod resume;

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

/// Thumbnail URLs are parsed and validated once instead of on every frame.
#[derive(Default)]
struct ThumbCache(RefCell<HashMap<String, Option<SharedUri>>>);

impl ThumbCache {
    fn get(&self, raw: &str) -> Option<SharedUri> {
        let mut cache = self.0.borrow_mut();
        if let Some(uri) = cache.get(raw) {
            return uri.clone();
        }
        if cache.len() >= 4096 {
            cache.clear();
        }
        let uri = card_thumbnail_url(raw).map(SharedUri::from);
        cache.insert(raw.to_owned(), uri.clone());
        uri
    }
}

#[derive(Default)]
struct CinemaState {
    _shortcuts: Option<Subscription>,
    initialized: bool,
    watcher: bool,
    last_view: Option<YtView>,
    progress: HashMap<String, (u64, u64)>,
    resume: Vec<(VideoItem, u64)>,
    resume_generation: u64,
    resume_expanded: bool,
    live_seen: Option<String>,
    thumbs: ThumbCache,
    continuation_attempted: Option<String>,
    channel: Option<String>,
    engine_key: Option<EngineLoadKey>,
    engine_error: Option<String>,
    streams_error: Option<String>,
    menu: Option<Menu>,
    scrub_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    audio_anchor: Option<(u64, u64, Instant)>,
    pending_seek: bool,
    seek_override: Option<(u64, u64, Instant)>,
    sponsor_retry_after: Option<Instant>,
    subs_loading: Option<u64>,
    watch_later_loading: Option<u64>,
}

#[derive(PartialEq, Eq)]
struct EngineLoadKey {
    video_id: String,
    quality: String,
    itag: Option<u32>,
    proxy_available: bool,
    decoder: VideoBackendKind,
}

impl EngineLoadKey {
    fn needs_load(&self, previous: Option<&Self>, loaded: bool, failed: bool) -> bool {
        previous.is_none_or(|previous| {
            if loaded {
                self.video_id != previous.video_id
                    || self.quality != previous.quality
                    || self.itag != previous.itag
                    || self.proxy_available != previous.proxy_available
            } else {
                !failed || self != previous
            }
        })
    }
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let app_ref = cx.weak_entity();
    let ui = window.use_keyed_state("youtube-cinema-state", cx, |window, cx| {
        let window_id = window.window_handle().window_id();
        let cinema = cx.weak_entity();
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
                    ("escape", false) => {
                        if cinema
                            .update(cx, |ui: &mut CinemaState, _| ui.menu.take().is_some())
                            .unwrap_or(false)
                        {
                            cx.notify();
                        } else if window.is_fullscreen() {
                            app.window_action(WindowAction::ToggleFullscreen, window, cx)
                        } else {
                            return;
                        }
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

    let view = app.store.yt_view;
    let previous = ui.read(cx).last_view;
    if previous != Some(view) {
        ui.update(cx, |ui, _| {
            ui.last_view = Some(view);
            ui.menu = None;
        });
        match view {
            YtView::Home if app.store.yt_home.is_none() => load_home(app, &ui, None, cx),
            YtView::Subscriptions => load_subscriptions(app, &ui, cx),
            YtView::WatchLater => load_watch_later(app, &ui, cx),
            YtView::Cinema => {
                load_subscriptions(app, &ui, cx);
                load_watch_later(app, &ui, cx);
            }
            _ => {}
        }
        if previous.is_none_or(|previous| previous == YtView::Cinema) {
            refresh_resume(app, &ui, cx);
        }
    }
    let live = live_entry(app).map(|entry| entry.video.id.as_str());
    if ui.read(cx).live_seen.as_deref() != live {
        let replaced = ui
            .update(cx, |ui, _| {
                std::mem::replace(&mut ui.live_seen, live.map(str::to_owned))
            })
            .is_some();
        if replaced && view != YtView::Cinema {
            refresh_resume(app, &ui, cx);
        }
    }

    let fullscreen = view == YtView::Cinema && window.is_fullscreen();
    let watching = view == YtView::Cinema && current_id(app).is_some();
    let mut root = div().size_full().min_h_0().flex().flex_col();
    if !(fullscreen || watching) {
        root = root.child(navigation(app, window, cx));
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
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> Div {
    let input = if let Some(input) = &app.store.cinema_search_input {
        input.clone()
    } else {
        let placeholder = app.store.tr(Text::SearchYouTube);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        cx.subscribe_in(&input, window, move |app, input, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) && !input.read(cx).is_composing() {
                submit_search(
                    app,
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
    let tabs = (!app.show_sidebar()).then(|| {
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
            }))
    });
    let border = cx.theme().border;
    let palette = current_palette(app);
    let glass = glass_mode(app);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .px_4()
        .py_3()
        .border_b_1()
        .map(|bar| match glass {
            Some(mode) => glass_plate(bar, mode, &palette, Surface::Chrome),
            None => bar.border_color(border),
        })
        .children(tabs)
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
    query: String,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let query = query.trim().to_owned();
    if super::palette::open_link_from_video_search(app, &query, window, cx) {
        return;
    }
    let generation = app.store.begin_video_search(&query);
    app.dispatch(ControlAction::YouTube(YtView::Search), window, cx);
    if query.is_empty() {
        return;
    }
    let hide = app.store.cinema_hide_shorts;
    app.run_backend(
        move |backend| async move { Ok(backend.youtube_search(query, hide).await) },
        move |app, result, _| match result {
            Ok(results) => {
                app.store.finish_video_search(generation, Some(results));
            }
            Err(error) if app.store.finish_video_search(generation, None) => {
                app.store.toast("error", error.to_string());
            }
            Err(_) => {}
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

fn refresh_resume(app: &UltraFastApp, ui: &Entity<CinemaState>, cx: &mut Context<UltraFastApp>) {
    let generation = ui.update(cx, |ui, _| {
        ui.resume_generation += 1;
        ui.resume_generation
    });
    let state = ui.downgrade();
    app.run_backend(
        |backend| async move {
            Ok(tokio::join!(
                backend.youtube_continue_watching(),
                backend.youtube_list_progress()
            ))
        },
        move |app, (saved, progress), cx| {
            let Some(state) = state.upgrade() else { return };
            if state.read(cx).resume_generation != generation {
                return;
            }
            let listed: &UltraFastApp = app;
            let saved =
                saved.map(|saved| resume::with_details(saved, |id| listed_video(listed, id)));
            state.update(cx, |ui, _| {
                match progress {
                    Ok(progress) => {
                        ui.progress = progress
                            .into_iter()
                            .map(|item| (item.video_id, (item.position_ms, item.duration_ms)))
                            .collect();
                    }
                    Err(error) => tracing::debug!(%error, "video progress is unavailable"),
                }
                match saved {
                    Ok(saved) => ui.resume = saved,
                    Err(error) => tracing::debug!(%error, "continue watching is unavailable"),
                }
            });
        },
        cx,
    );
}

/// Clears only the resume point kept on this device; YouTube history is untouched.
fn clear_resume(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    id: String,
    duration_ms: u64,
    cx: &mut Context<UltraFastApp>,
) {
    ui.update(cx, |ui, cx| {
        ui.resume.retain(|(video, _)| video.id != id);
        ui.progress.remove(&id);
        ui.resume_generation += 1;
        cx.notify();
    });
    let state = ui.downgrade();
    app.run_backend(
        move |backend| async move { Ok(backend.youtube_save_progress(id, 0, duration_ms).await) },
        move |app, result, cx| {
            if let Err(error) = result {
                app.store.toast("error", error.to_string());
                if let Some(state) = state.upgrade() {
                    refresh_resume(app, &state, cx);
                }
            }
        },
        cx,
    );
}

fn live_entry(app: &UltraFastApp) -> Option<resume::Entry<'_>> {
    let playback = &app.store.playback;
    let kind = resume::live_kind(&playback.status)?;
    let video = playback
        .current_video
        .as_ref()
        .filter(|_| playback.axis == AppAxis::YouTube)?;
    Some(resume::Entry {
        video,
        position_ms: app.store.playback_position_ms(),
        duration_ms: playback.duration_ms.max(video.duration_ms),
        kind,
    })
}

fn listed_video<'a>(app: &'a UltraFastApp, id: &str) -> Option<&'a VideoItem> {
    let store = &app.store;
    store
        .yt_home
        .iter()
        .flat_map(|home| home.sections.iter().flat_map(|section| &section.items))
        .chain(&store.yt_feed)
        .chain(&store.yt_watch_later)
        .chain(&store.yt_search_results)
        .chain(
            store
                .yt_watch
                .iter()
                .flat_map(|details| std::iter::once(&details.video).chain(&details.related)),
        )
        .chain(&store.playback.current_video)
        .find(|video| video.id == id)
}

fn shelf_title(title: &str, locale: Locale) -> &str {
    match (locale, title) {
        (Locale::Ja, "Music Live & 4K") => "ライブ映像・4K",
        (Locale::Ja, "Acoustic Sessions") => "アコースティックセッション",
        (Locale::Ja, "Tech Documentaries") => "テクノロジーのドキュメンタリー",
        _ => title,
    }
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
    content = content.children(continue_shelf(app, ui, window, cx));
    if let Some(home) = &app.store.yt_home {
        for (index, section) in home.sections.iter().enumerate() {
            content =
                content.child(
                    div()
                        .pt_4()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .children((!section.title.is_empty()).then(|| {
                            title(shelf_title(&section.title, app.store.locale).to_owned())
                        }))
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
    let glass = glass_mode(app);
    let is_ja = app.store.locale == Locale::Ja;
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
                    .border_1()
                    .map(|pill| {
                        plate(
                            pill,
                            glass,
                            &palette,
                            Surface::Card,
                            rgb(palette.elevated),
                            rgb(palette.border),
                        )
                    })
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

fn continue_shelf(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> Option<Div> {
    let state = ui.read(cx);
    let entries = resume::entries(
        live_entry(app),
        &state.resume,
        &state.progress,
        app.store.cinema_hide_shorts,
    );
    if entries.is_empty() {
        return None;
    }
    let (columns, card_w) = resume::shelf_columns(content_width(app, window));
    let overflow = entries.len() > columns;
    let expanded = overflow && state.resume_expanded;
    let toggle = overflow.then(|| {
        let state = ui.clone();
        Button::new("youtube-continue-toggle")
            .ghost()
            .xsmall()
            .label(if expanded {
                app.store.t("Show less", "折りたたむ").to_owned()
            } else {
                format!(
                    "{} ({})",
                    app.store.t("Show all", "すべて表示"),
                    entries.len()
                )
            })
            .on_click(cx.listener(move |_, _, _, cx| {
                state.update(cx, |ui, cx| {
                    ui.resume_expanded = !ui.resume_expanded;
                    cx.notify();
                })
            }))
    });
    let shown = if expanded { entries.len() } else { columns };
    Some(
        div()
            .pt_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(current_palette(app).foreground))
                            .child(app.store.t("Continue watching", "続きを見る")),
                    )
                    .children(toggle),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(resume::SHELF_GAP))
                    .children(
                        entries
                            .iter()
                            .take(shown)
                            .enumerate()
                            .map(|(index, entry)| continue_card(app, ui, entry, index, card_w, cx)),
                    ),
            ),
    )
}

fn continue_card(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    entry: &resume::Entry<'_>,
    index: usize,
    card_w: f32,
    cx: &Context<UltraFastApp>,
) -> gpui::Stateful<Div> {
    let palette = current_palette(app);
    let glass = glass_mode(app);
    let accent = rgb(palette.accent);
    let video = entry.video;
    let live = entry.kind != resume::Kind::Saved;
    let (action, badge) = match entry.kind {
        resume::Kind::Saved => (app.store.t("Resume", "続きから"), IconName::Play),
        resume::Kind::Playing => (
            app.store.t("Now playing", "再生中"),
            IconName::AudioWaveform,
        ),
        resume::Kind::Paused => (app.store.t("Paused", "一時停止中"), IconName::Play),
    };
    let hint = resume::time_hint(entry, app.store.locale == Locale::Ja);
    let thumb_w = (card_w * 0.4).floor().min(136.0);
    let thumb_h = (thumb_w * 9.0 / 16.0).round();
    let r_card = (u16::from(palette.radius_large) + 6).clamp(8, 14) as f32;
    let (hover_bg, hover_border) = (palette.hover, palette.border_strong);
    let (thumb_bg, thumb_border, thumb_accent) = (palette.well, palette.border, palette.accent);
    let group: SharedString = format!("youtube-continue-{index}").into();
    let clear = (!live).then(|| clear_button(app, ui, entry, index, group.clone(), cx));
    let item = video.clone();
    let position = entry.position_ms;
    div()
        .id(("youtube-continue", index))
        .group(group)
        .w(px(card_w))
        .flex()
        .items_center()
        .gap(px(10.0))
        .p(px(8.0))
        .rounded(px(r_card))
        .border_1()
        .map(|card| match glass {
            Some(mode) => card
                .bg(glass::surface(&palette, mode, Surface::Card))
                .border_color(if live {
                    accent.alpha(0.7)
                } else {
                    glass::edge(mode)
                })
                .when(live, |card| {
                    card.shadow(vec![cast(accent, 0.3, 8.0, 24.0, -8.0)])
                })
                .hover(move |card| {
                    card.border_color(accent.alpha(0.6))
                        .shadow(glass_hover(mode, accent))
                }),
            None => card
                .border_color(if live {
                    accent.alpha(0.5)
                } else {
                    rgb(palette.border)
                })
                .bg(rgb(palette.panel))
                .hover(move |card| card.bg(rgb(hover_bg)).border_color(rgb(hover_border))),
        })
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, window, cx| {
            play_video(app, item.clone(), Some(position), window, cx)
        }))
        .child(
            div()
                .relative()
                .flex_none()
                .w(px(thumb_w))
                .h(px(thumb_h))
                .rounded(px(r_card - 4.0))
                .overflow_hidden()
                .bg(rgb(thumb_bg))
                .when_some(glass, |thumb, mode| thumb.shadow(jacket_shadow(mode)))
                .children(ui.read(cx).thumbs.get(&video.thumbnail_url).map(|source| {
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
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(26.0))
                                .rounded_full()
                                .bg(gpui::black().alpha(0.55))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(badge).size(px(12.0)).text_color(gpui::white())),
                        ),
                )
                .when(entry.duration_ms > 0, |thumb| {
                    thumb.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(3.0))
                            .bg(gpui::white().alpha(0.22))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(ratio(entry.position_ms, entry.duration_ms)))
                                    .bg(rgb(palette.accent)),
                            ),
                    )
                })
                .children(clear),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(17.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.foreground))
                        .overflow_hidden()
                        .text_ellipsis()
                        .line_clamp(2)
                        .child(video.title.clone()),
                )
                .when(!video.channel.is_empty(), |text| {
                    text.child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .truncate()
                            .text_color(rgb(palette.muted_text))
                            .child(video.channel.clone()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .min_w_0()
                        .text_size(px(11.5))
                        .line_height(px(16.0))
                        .child(
                            div()
                                .flex_none()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.accent))
                                .child(action),
                        )
                        .children(hint.map(|hint| {
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(palette.secondary_text))
                                .child(format!("· {hint}"))
                        })),
                ),
        )
}

fn clear_button(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    entry: &resume::Entry<'_>,
    index: usize,
    card_group: SharedString,
    cx: &Context<UltraFastApp>,
) -> gpui::Stateful<Div> {
    let label = app.store.t(
        "Clear resume point (this device only)",
        "再開位置を消去（この端末のみ）",
    );
    let state = ui.clone();
    let id = entry.video.id.clone();
    let duration = entry.duration_ms;
    div()
        .id(("youtube-continue-clear", index))
        .absolute()
        .top(px(4.0))
        .right(px(4.0))
        .size(px(20.0))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::black().alpha(0.6))
        .opacity(0.0)
        .group_hover(card_group, |style| style.opacity(1.0))
        .hover(|style| style.bg(gpui::black().alpha(0.85)))
        .role(gpui::accesskit::Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(
            cx.listener(move |app, _, _, cx| clear_resume(app, &state, id.clone(), duration, cx)),
        )
        .child(icon(IconName::X).size(px(11.0)).text_color(gpui::white()))
}

fn content_width(app: &UltraFastApp, window: &Window) -> f32 {
    (app.content_width(window) - 32.0).max(240.0)
}

fn grid_card_width(app: &UltraFastApp, window: &Window) -> f32 {
    let avail = content_width(app, window);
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
    let glass = glass_mode(app);
    let accent = rgb(palette.accent);
    let card_w = grid_card_width(app, window);
    let inner_w = (card_w - 12.0).max(120.0);
    let thumb_h = (inner_w * 9.0 / 16.0).round();
    let r_card = (u16::from(palette.radius_large) + 6).clamp(8, 14) as f32;
    let r_thumb = r_card - 4.0;
    let state = ui.read(cx);
    let live = live_entry(app);
    div().flex().flex_wrap().gap(px(16.0)).children(
        videos
            .filter(|video| !app.store.cinema_hide_shorts || !video.is_short)
            .enumerate()
            .map(|(index, video)| {
                let item = video.clone();
                let live = live.filter(|live| live.video.id == video.id);
                let progress = live
                    .map(|live| (live.position_ms, live.duration_ms))
                    .or_else(|| state.progress.get(&video.id).copied());
                let thumbnail = state.thumbs.get(&video.thumbnail_url);
                let channel = video.channel.clone();
                let badge: Option<SharedString> = match live.map(|live| live.kind) {
                    Some(resume::Kind::Paused) => Some(app.store.t("Paused", "一時停止中").into()),
                    Some(_) => Some(app.store.t("Now playing", "再生中").into()),
                    None => (video.duration_ms > 0).then(|| time(video.duration_ms).into()),
                };
                let (badge_bg, badge_fg): (gpui::Hsla, gpui::Hsla) = if live.is_some() {
                    (rgb(palette.accent).into(), rgb(palette.on_accent).into())
                } else {
                    (gpui::black().alpha(0.78), gpui::white())
                };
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
                    .map(|card| match glass {
                        Some(mode) => {
                            glass_plate(card, mode, &palette, Surface::Card).hover(move |card| {
                                card.border_color(accent.alpha(0.6))
                                    .shadow(glass_hover(mode, accent))
                            })
                        }
                        None => card
                            .border_color(gpui::transparent_black())
                            .hover(move |card| {
                                card.bg(rgb(hover_bg)).border_color(rgb(hover_border))
                            }),
                    })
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
                            .when_some(glass, |thumb, mode| thumb.shadow(jacket_shadow(mode)))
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
                            .children(badge.map(|badge| {
                                div()
                                    .absolute()
                                    .bottom(px(6.0))
                                    .right(px(6.0))
                                    .h(px(18.0))
                                    .px(px(5.0))
                                    .rounded(px(4.0))
                                    .bg(badge_bg)
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.0))
                                    .text_color(badge_fg)
                                    .child(badge)
                            }))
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
                                    .text_ellipsis()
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

fn auth_list_request<T: Send + 'static, F, Fut>(
    app: &UltraFastApp,
    operation: F,
    complete: impl FnOnce(&mut UltraFastApp, BackendResult<T>, &mut Context<UltraFastApp>) + 'static,
    cx: &mut Context<UltraFastApp>,
) where
    F: FnOnce(Arc<dyn RytmBackend>) -> Fut + Send + 'static,
    Fut: Future<Output = BackendResult<T>> + Send + 'static,
{
    let generation = app.store.auth_generation;
    app.run_backend(
        move |backend| async move { Ok(operation(backend).await) },
        move |app, result, cx| {
            if generation == app.store.auth_generation {
                complete(app, result, cx);
            }
        },
        cx,
    );
}

fn load_subscriptions(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    cx: &mut Context<UltraFastApp>,
) {
    let auth_generation = app.store.auth_generation;
    auth_list_request(
        app,
        |backend| async move { backend.youtube_subscriptions().await },
        |app, result, _| match result {
            Ok(channels) => app.store.yt_subs = channels,
            Err(error) => app.store.toast("error", error.to_string()),
        },
        cx,
    );
    if app.store.yt_view == YtView::Subscriptions {
        ui.update(cx, |ui, _| ui.subs_loading = Some(auth_generation));
        let state = ui.downgrade();
        auth_list_request(
            app,
            |backend| async move { backend.youtube_feed().await },
            move |app, feed, cx| {
                match feed {
                    Ok(feed) => app.store.yt_feed = feed,
                    Err(error) => app.store.toast("error", error.to_string()),
                }
                if let Some(state) = state.upgrade() {
                    state.update(cx, |ui, _| ui.subs_loading = None);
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
    let subs_loading = ui.read(cx).subs_loading == Some(app.store.auth_generation);
    let palette = current_palette(app);
    let glass = glass_mode(app);
    let is_ja = app.store.locale == Locale::Ja;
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
                            .map(|chip| match glass {
                                Some(mode) => glass_plate(chip, mode, &palette, Surface::Card),
                                None => chip.border_color(cx.theme().border),
                            })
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
    let auth_generation = app.store.auth_generation;
    ui.update(cx, |ui, _| ui.watch_later_loading = Some(auth_generation));
    let state = ui.downgrade();
    auth_list_request(
        app,
        |backend| async move { backend.youtube_watch_later().await },
        move |app, videos, cx| {
            match videos {
                Ok(videos) => app.store.yt_watch_later = videos,
                Err(error) => app.store.toast("error", error.to_string()),
            }
            if let Some(state) = state.upgrade() {
                state.update(cx, |ui, _| ui.watch_later_loading = None);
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
    let watch_later_loading = ui.read(cx).watch_later_loading == Some(app.store.auth_generation);
    let palette = current_palette(app);
    let is_ja = app.store.locale == Locale::Ja;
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
    let status = app.store.cinema_search_status;
    let palette = current_palette(app);
    let is_ja = app.store.locale == Locale::Ja;
    let query = &app.store.cinema_search_query;
    let hide = app.store.cinema_hide_shorts;
    let found = app
        .store
        .yt_search_results
        .iter()
        .any(|video| !hide || !video.is_short);
    let muted = rgb(palette.secondary_text);
    let note = |text: SharedString| div().text_sm().text_color(muted).child(text);
    let content = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(title(if query.is_empty() {
            app.store.tr(Text::Search).to_owned()
        } else {
            query.clone()
        }));
    let content = if query.is_empty() {
        content.child(note(
            app.store
                .t(
                    "Search for videos with the box above.",
                    "上の検索欄から動画を検索できます。",
                )
                .into(),
        ))
    } else if status == YtSearchStatus::Loading && !found {
        content.child(loading::youtube_skeleton_grid(
            app.store.anim_phase,
            &palette,
            is_ja,
            app.store.t("Searching YouTube", "YouTube を検索中"),
            8,
            grid_card_width(app, window),
        ))
    } else if status == YtSearchStatus::Failed {
        content.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(note(
                    app.store
                        .t(
                            "Couldn't load search results.",
                            "検索結果を読み込めませんでした。",
                        )
                        .into(),
                ))
                .child(
                    pill(
                        "youtube-search-retry",
                        app.store.t("Retry", "再試行"),
                        false,
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        let query = app.store.cinema_search_query.clone();
                        submit_search(app, query, window, cx)
                    })),
                ),
        )
    } else if !found {
        content.child(note(
            if is_ja {
                format!("「{query}」に一致する動画は見つかりませんでした。")
            } else {
                format!("No videos found for “{query}”.")
            }
            .into(),
        ))
    } else {
        content.child(grid(
            app,
            ui,
            app.store.yt_search_results.iter(),
            0,
            false,
            window,
            cx,
        ))
    };
    scroll("youtube-search-results").child(content)
}

pub(super) fn play_video(
    app: &mut UltraFastApp,
    video: VideoItem,
    progress: Option<u64>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    if current_id(app) == Some(video.id.as_str())
        && resume::live_kind(&app.store.playback.status).is_some()
    {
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
    app.store.axis = AppAxis::YouTube;
    app.store.yt_view = YtView::Cinema;
    app.store.last_watch_video_id = None;
    app.store.playback.axis = AppAxis::YouTube;
    app.store.playback.current_track = None;
    app.store.playback.current_video = Some(video.clone());
    app.store.playback.status = PlaybackStatus::Loading;
    app.store.playback.position_ms = progress.unwrap_or(0);
    app.store.reset_clock(progress.unwrap_or(0));
    app.store.playback.duration_ms = video.duration_ms;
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
    auth_list_request(
        app,
        move |backend| async move {
            if let Some(item) = item {
                backend.youtube_add_watch_later(item).await?;
            } else {
                backend.youtube_remove_watch_later(id).await?;
            }
            backend.youtube_watch_later().await
        },
        |app, result, _| match result {
            Ok(items) => app.store.yt_watch_later = items,
            Err(error) => app.store.toast("error", error.to_string()),
        },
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
    auth_list_request(
        app,
        move |backend| async move {
            if let Some(name) = name {
                backend.youtube_subscribe(id, name, avatar).await?;
            } else {
                backend.youtube_unsubscribe(id).await?;
            }
            tokio::try_join!(backend.youtube_subscriptions(), backend.youtube_feed())
        },
        |app, result, _| match result {
            Ok((channels, videos)) => {
                app.store.yt_subs = channels;
                app.store.yt_feed = videos;
            }
            Err(error) => app.store.toast("error", error.to_string()),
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
    app.store.cinema_caption_generation = app.store.cinema_caption_generation.wrapping_add(1);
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
                    if app.store.scrub_dragging && (!in_cinema(app) || !window.is_window_active()) {
                        app.store.scrub_dragging = false;
                        app.store.scrub_hover_ratio = None;
                        cx.notify();
                    }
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
                    if app.video_engine.needs_frame_poll()
                        && (app.store.playback.status != PlaybackStatus::Playing
                            || app.video_engine.status().is_some())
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
    let quality = &app.store.cinema_quality;
    let itag = select_video_format_for_quality(&streams.formats, quality).map(|format| format.itag);
    let proxy_available = itag.is_some_and(|itag| {
        stream_endpoint(&app.store.local_base_url, id, &app.store.api_token, itag).is_some()
    });
    let key = EngineLoadKey {
        video_id: id.to_owned(),
        quality: quality.clone(),
        itag,
        proxy_available,
        decoder: app.video_engine.backend_kind(),
    };
    let state = ui.read(cx);
    if !key.needs_load(
        state.engine_key.as_ref(),
        app.video_engine.is_loaded(),
        state.engine_error.is_some(),
    ) {
        return;
    }
    ui.update(cx, |ui, _| {
        ui.engine_key = Some(key);
        ui.engine_error = None;
    });
    app.video_engine.stop(Some(window));
    if itag.is_some() && !proxy_available {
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
        quality,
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
    let layout = WatchLayout::of(fullscreen, app.store.cinema_theater);
    let stage = stage(app, ui, display_video, position, layout, window, cx);
    let hud = controls(app, ui, display_video, position, layout, cx);
    let mut body = div()
        .flex()
        .flex_1()
        .flex_col()
        .min_h_0()
        .w_full()
        .child(stage)
        .children(caption_band(app, position))
        .child(hud);
    if let Some(min_height) = layout.details_min_height() {
        body =
            body.child(metadata(app, ui, display_video, details, window, cx).min_h(px(min_height)));
    }
    if app.store.talk_translate_open {
        return div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(body.flex_1().min_w_0())
            .child(super::talk_translate::render(
                app, &id, position, window, cx,
            ));
    }
    body
}

/// How the watch page shares the window between the video and everything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WatchLayout {
    Default,
    Theater,
    Fullscreen,
}

impl WatchLayout {
    fn of(fullscreen: bool, theater: bool) -> Self {
        match (fullscreen, theater) {
            (true, _) => Self::Fullscreen,
            (false, true) => Self::Theater,
            (false, false) => Self::Default,
        }
    }

    /// Room kept under the controls so the title stays in view. Fullscreen has no details.
    fn details_min_height(self) -> Option<f32> {
        match self {
            Self::Default => Some(120.0),
            Self::Theater => Some(72.0),
            Self::Fullscreen => None,
        }
    }
}

const STAGE_BACKGROUND: u32 = 0x080b12;
const STAGE_MIN_HEIGHT: f32 = 160.0;
const DEFAULT_STAGE_SHARE: f32 = 0.62;

/// The libmpv player is a Win32 child window that paints above GPUI, so nothing may overlap it.
fn native_video(app: &UltraFastApp) -> bool {
    !app.store.cinema_audio_only && app.video_engine.backend_kind() == VideoBackendKind::Mpv
}

fn stage(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    position: u64,
    layout: WatchLayout,
    window: &Window,
    cx: &Context<UltraFastApp>,
) -> Div {
    let engine = &app.video_engine;
    let audio_only = app.store.cinema_audio_only;
    let native_child = native_video(app);
    let locale = app.store.locale;
    let content = div()
        .relative()
        .w_full()
        .bg(rgb(STAGE_BACKGROUND))
        .overflow_hidden();
    // The in-flow 16:9 spacer gives the stage the video's natural height for the current width.
    // The cap keeps the controls and title on screen; flex shrink covers short windows.
    let video_spacer = || div().w_full().aspect_ratio(16.0 / 9.0);
    let mut content = match layout {
        WatchLayout::Fullscreen => content.flex_1().min_h_0(),
        WatchLayout::Theater => content.min_h(px(STAGE_MIN_HEIGHT)).child(video_spacer()),
        WatchLayout::Default => content
            .min_h(px(STAGE_MIN_HEIGHT))
            .max_h(px((f32::from(window.viewport_size().height)
                * DEFAULT_STAGE_SHARE)
                .max(STAGE_MIN_HEIGHT)))
            .child(video_spacer()),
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
        error
            .or(engine.status())
            .map(|message| engine_message(locale, message))
            .or_else(|| {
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
                .map_or_else(
                    || {
                        app.store
                            .t("Buffering video frames…", "映像フレームをバッファ中…")
                    },
                    |message| engine_message(locale, message),
                )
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
    if native_child {
        return content;
    }
    content.children(engine.active_caption(position).map(|text| {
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

/// Native-player captions sit in a band under the video, because nothing can overlap the player.
fn caption_band(app: &UltraFastApp, position: u64) -> Option<Div> {
    (native_video(app) && app.store.cinema_caption_lang.is_some()).then(|| {
        div()
            .flex_shrink_0()
            .min_h(px(50.0))
            .max_h(px(112.0))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(STAGE_BACKGROUND))
            .children(app.video_engine.active_caption(position).map(caption_text))
    })
}

fn caption_text(text: String) -> Div {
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
}

/// Japanese text for the English status lines `video.rs` reports. Unknown text passes through.
const ENGINE_MESSAGES_JA: [(&str, &str); 8] = [
    ("Buffering video…", "映像をバッファ中…"),
    ("Starting FFmpeg video…", "FFmpeg で映像を準備中…"),
    ("Detecting native video decoder…", "映像デコーダーを確認中…"),
    (
        "FFmpeg could not decode this stream.",
        "FFmpeg でこのストリームをデコードできませんでした。",
    ),
    (
        "libmpv could not open the video. Install FFmpeg for fallback playback.",
        "libmpv で動画を開けませんでした。代わりに再生するには FFmpeg をインストールしてください。",
    ),
    (
        "No playable video formats are available.",
        "再生できる動画形式がありません。",
    ),
    (
        "The video stream endpoint is unavailable.",
        "動画ストリームに接続できません。",
    ),
    (
        "Install libmpv or an FFmpeg build with HTTP input to enable native video playback.",
        "動画を再生するには libmpv か、HTTP 入力に対応した FFmpeg をインストールしてください。",
    ),
];

fn engine_message(locale: crate::i18n::Locale, message: &str) -> &str {
    match locale {
        crate::i18n::Locale::En => message,
        crate::i18n::Locale::Ja => ENGINE_MESSAGES_JA
            .iter()
            .find(|(english, _)| *english == message)
            .map_or(message, |(_, japanese)| japanese),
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
    app.store.cinema_caption_generation = app.store.cinema_caption_generation.wrapping_add(1);
    let generation = app.store.cinema_caption_generation;
    app.store.cinema_caption_lang.clone_from(&language);
    app.store.cinema_caption_vtt = None;
    app.video_engine.set_caption_vtt(None);
    cx.notify();
    let (Some(id), Some(language)) = (current_id(app), language) else {
        return;
    };
    watch_result(
        app,
        id,
        move |backend, id| async move { backend.youtube_captions(id, Some(language)).await },
        move |app, result, _| {
            if app.store.cinema_caption_generation != generation {
                return;
            }
            match result {
                Ok(vtt) => {
                    app.video_engine.set_caption_vtt(Some(&vtt));
                    app.store.cinema_caption_vtt = Some(vtt);
                }
                Err(error) => {
                    app.store.toast("error", error.to_string());
                }
            }
        },
        cx,
    );
}

fn caption_tracks(app: &UltraFastApp) -> &[rytm_core::CaptionTrack] {
    app.store
        .yt_streams
        .as_ref()
        .map(|streams| streams.captions.as_slice())
        .filter(|tracks| !tracks.is_empty())
        .or_else(|| {
            app.store
                .yt_watch
                .as_ref()
                .filter(|details| Some(details.video.id.as_str()) == current_id(app))
                .map(|details| details.captions.as_slice())
        })
        .unwrap_or_default()
}

fn caption_language<'a>(tracks: &'a [rytm_core::CaptionTrack], preferred: &str) -> Option<&'a str> {
    tracks
        .iter()
        .filter(|track| !track.lang_code.trim().is_empty())
        .min_by_key(|track| {
            let base = track.lang_code.split('-').next().unwrap_or_default();
            (!base.eq_ignore_ascii_case(preferred), track.is_asr)
        })
        .map(|track| track.lang_code.as_str())
}

fn watch_command(key: &str, duration: u64) -> Option<crate::state::PlaybackCommand> {
    use crate::state::PlaybackCommand::{Seek, SeekBy, Toggle};
    match key {
        "j" => Some(SeekBy(-10_000)),
        "k" => Some(Toggle),
        "l" => Some(SeekBy(10_000)),
        _ => match key.as_bytes() {
            [digit @ b'0'..=b'9'] if duration > 0 => Some(Seek(
                ((duration as u128 * u128::from(digit - b'0')) / 10) as u64,
            )),
            _ => None,
        },
    }
}

fn toggle_video_loop(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let duration = app.store.playback.duration_ms;
    let current = app.store.playback.ab_loop;
    if duration == 0 || current_id(app).is_none() {
        app.store.toast(
            "info",
            app.store.t(
                "Loop unavailable for this video",
                "この動画はリピートできません",
            ),
        );
        cx.notify();
        return;
    }
    if current.is_some_and(|range| range != (0, duration)) {
        app.store.toast(
            "info",
            app.store.t(
                "Turn off A–B repeat in Music first",
                "先に音楽プレイヤーで区間リピートを解除してください",
            ),
        );
        cx.notify();
        return;
    }
    let clear = current.is_some();
    app.run_backend(
        move |backend| async move { backend.set_ab_loop(Some(0), Some(duration), clear).await },
        move |app, snapshot, _| {
            app.store.set_playback(snapshot);
            let label = if clear {
                app.store
                    .t("Video loop off", "動画のリピートを解除しました")
            } else {
                app.store.t("Video loop on", "この動画をリピートします")
            };
            app.store.toast("info", label);
        },
        cx,
    );
}

pub(crate) fn handle_watch_key(
    app: &mut UltraFastApp,
    event: &gpui::KeyDownEvent,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    if !in_cinema(app) || current_id(app).is_none() || overlay_open(app) {
        return false;
    }
    let key = event.keystroke.key.as_str();
    if event.keystroke.modifiers.shift {
        if !key.eq_ignore_ascii_case("l") {
            return false;
        }
        if !event.is_held {
            toggle_video_loop(app, cx);
        }
        return true;
    }
    if let Some(command) = watch_command(key, app.store.playback.duration_ms) {
        if !event.is_held || matches!(command, crate::state::PlaybackCommand::SeekBy(_)) {
            app.playback(command, cx);
        }
        return true;
    }
    match key {
        "t" | "c" if event.is_held => return true,
        "t" if !app.store.fullscreen => {
            app.store.cinema_theater = !app.store.cinema_theater;
        }
        "c" if app.store.cinema_caption_lang.is_some() => set_caption(app, None, cx),
        "c" => {
            if let Some(lang) = caption_language(caption_tracks(app), app.store.t("en", "ja")) {
                set_caption(app, Some(lang.to_owned()), cx);
            } else {
                app.store.toast(
                    "info",
                    app.store.t("No captions available", "字幕はありません"),
                );
            }
        }
        _ => return false,
    }
    cx.notify();
    true
}

fn controls(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    position: u64,
    layout: WatchLayout,
    cx: &Context<UltraFastApp>,
) -> Div {
    use gpui_component::Selectable as _;

    let store = &app.store;
    let palette = current_palette(app);
    let accent: gpui::Hsla = rgb(palette.accent).into();
    let muted_text = cx.theme().muted_foreground;
    let fullscreen = layout == WatchLayout::Fullscreen;
    let glass = glass_mode(app).filter(|_| !fullscreen);
    let playing = matches!(
        store.playback.status,
        PlaybackStatus::Playing | PlaybackStatus::Loading
    );
    let duration = if store.playback.duration_ms > 0 {
        store.playback.duration_ms
    } else {
        video.duration_ms
    };
    let menu = ui.read(cx).menu;
    let toggle_menu = |item: Menu| {
        let state = ui.clone();
        cx.listener(move |_, _: &gpui::ClickEvent, _, cx| {
            state.update(cx, |ui, cx| {
                ui.menu = (ui.menu != Some(item)).then_some(item);
                cx.notify();
            })
        })
    };

    let play_label = store.tr(if playing { Text::Pause } else { Text::Play });
    let play = control_button(
        "yt-play-pause",
        if playing {
            IconName::Pause
        } else {
            IconName::Play
        },
        format!("{play_label} (k)"),
        None,
    )
    .on_click(cx.listener(move |app, _, window, cx| {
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
    }));
    let muted = store.playback.muted;
    let mute_label = store.tr(if muted { Text::Unmute } else { Text::Mute });
    let volume_icon = volume::icon_for(volume::shown_for(cx, &store.playback));
    let mute = control_button(
        "yt-mute",
        volume_icon,
        format!("{mute_label} (m)"),
        muted.then(|| rgb(palette.danger).into()),
    )
    .on_click(cx.listener(|app, _, window, cx| {
        app.window_focus.focus(window, cx);
        toggle_mute(app, cx);
    }));
    let clock = div()
        .flex()
        .flex_shrink_0()
        .gap_1()
        .pl_1()
        .text_xs()
        .whitespace_nowrap()
        .child(time(position))
        .when(duration > 0, |clock| {
            clock.child(
                div()
                    .text_color(muted_text)
                    .child(format!("/ {}", time(duration))),
            )
        });
    let left =
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_0p5()
            .child(play)
            .child(mute)
            .child(div().flex_shrink_0().mr_1().child(
                crate::components::dock::render_volume_canvas(app, &palette, cx),
            ))
            .child(clock);
    let chapter = div()
        .flex_1()
        .min_w_0()
        .text_xs()
        .text_color(muted_text)
        .truncate()
        .children(
            chapter_at(&video.chapters, position).map(|chapter| format!("· {}", chapter.title)),
        );

    let mut right = div()
        .flex()
        .flex_shrink_0()
        .ml_auto()
        .items_center()
        .gap_0p5();
    let failed = {
        let ui = ui.read(cx);
        ui.streams_error.is_some() || ui.engine_error.is_some()
    } || app
        .video_engine
        .status()
        .is_some_and(|status| !status.ends_with('…'));
    if failed {
        let state = ui.clone();
        right = right.child(
            Button::new("yt-video-retry")
                .small()
                .warning()
                .mr_1()
                .icon(icon(IconName::RotateCcw))
                .label(store.t("Retry video", "動画を再試行"))
                .on_click(cx.listener(move |app, _, window, cx| {
                    ensure_stopped(app, &state, window, cx);
                    app.video_engine.retry_decoder_discovery();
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
    if store.config.talk_translate.enabled || store.talk_translate_open {
        let open = store.talk_translate_open;
        right = right.child(
            control_button(
                "yt-talk-translate",
                IconName::Languages,
                store.t("Talk translation", "Talk翻訳"),
                open.then_some(accent),
            )
            .selected(open)
            .on_click(cx.listener(|app, _, window, cx| {
                app.dispatch(ControlAction::ToggleTalkTranslate, window, cx);
            })),
        );
    }
    let captions_on = store.cinema_caption_lang.is_some();
    let rate = store.playback.playback_rate;
    let theater = store.cinema_theater;
    right = right
        .child(
            control_button(
                "yt-captions",
                IconName::Captions,
                store.t("Captions (c)", "字幕 (c)"),
                captions_on.then_some(accent),
            )
            .selected(menu == Some(Menu::Captions))
            .disabled(caption_tracks(app).is_empty())
            .on_click(toggle_menu(Menu::Captions)),
        )
        .child(
            Button::new("yt-speed")
                .ghost()
                .small()
                .compact()
                .h(px(32.0))
                .min_w(px(40.0))
                .rounded_full()
                .label(format!("{rate}×"))
                .when(rate != 1.0, |button| button.text_color(accent))
                .selected(menu == Some(Menu::Speed))
                .tooltip(store.t("Playback speed", "再生速度"))
                .tooltip_placement(gpui_component::Placement::Bottom)
                .on_click(toggle_menu(Menu::Speed)),
        )
        .child(
            control_button(
                "yt-settings",
                IconName::Settings,
                store.t("Quality and more", "画質・その他"),
                None,
            )
            .selected(menu == Some(Menu::Quality))
            .on_click(toggle_menu(Menu::Quality)),
        )
        .child(
            control_button(
                "yt-theater",
                IconName::RectangleHorizontal,
                if theater {
                    store.t("Default view (t)", "通常表示 (t)")
                } else {
                    store.t("Theater mode (t)", "シアターモード (t)")
                },
                theater.then_some(accent),
            )
            .disabled(fullscreen)
            .on_click(cx.listener(|app, _, _, cx| {
                app.store.cinema_theater = !app.store.cinema_theater;
                cx.notify();
            })),
        )
        .child(
            control_button(
                "yt-fullscreen",
                if fullscreen {
                    IconName::Minimize
                } else {
                    IconName::Maximize
                },
                if fullscreen {
                    store.t("Exit fullscreen (f)", "全画面を終了 (f)")
                } else {
                    store.t("Fullscreen (f)", "全画面表示 (f)")
                },
                None,
            )
            .on_click(cx.listener(|app, _, window, cx| {
                app.window_action(WindowAction::ToggleFullscreen, window, cx)
            })),
        );

    let row = div()
        .relative()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .min_h(px(36.0))
        .child(left)
        .child(chapter)
        .child(right)
        .children(scrub_preview(app, ui, video, duration, cx));
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .px_3()
        .pb_1()
        .when(!store.cinema_hud_visible, |bar| bar.pt_1())
        .when(fullscreen, |bar| bar.pb_2())
        .border_b_1()
        .map(|bar| match glass {
            Some(mode) => glass_plate(bar, mode, &palette, Surface::Chrome),
            None => bar
                .border_color(cx.theme().border)
                .bg(cx.theme().background),
        })
        .children(
            store
                .cinema_hud_visible
                .then(|| scrub_bar(app, ui, video, position, duration, cx))
                .flatten(),
        )
        .child(row)
        .children(menu.map(|menu| menu_sheet(app, ui, menu, glass, cx)))
}

/// A round icon button for the watch controls. `lit` tints the icon while its mode is on.
fn control_button(
    id: impl Into<ElementId>,
    glyph: IconName,
    tooltip: impl Into<SharedString>,
    lit: Option<gpui::Hsla>,
) -> Button {
    let tooltip = tooltip.into();
    Button::new(id)
        .ghost()
        .compact()
        .size(px(32.0))
        .rounded_full()
        .icon(icon(glyph).when_some(lit, |glyph, color| glyph.text_color(color)))
        .accessibility_label(tooltip.clone())
        .tooltip(tooltip)
        // Below the button, because the native player paints over anything above the controls.
        .tooltip_placement(gpui_component::Placement::Bottom)
}

fn chapter_at(chapters: &[rytm_core::Chapter], position: u64) -> Option<&rytm_core::Chapter> {
    chapters
        .iter()
        .filter(|chapter| chapter.start_ms <= position)
        .max_by_key(|chapter| chapter.start_ms)
}

/// Time and chapter under the pointer. It sits over the control row because the native player
/// would hide anything drawn over the video.
fn scrub_preview(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    video: &VideoItem,
    duration: u64,
    cx: &Context<UltraFastApp>,
) -> Option<Div> {
    let hover = app
        .store
        .scrub_hover_ratio
        .filter(|_| app.store.cinema_hud_visible && duration > 0)?;
    let at = (f64::from(hover) * duration as f64).round() as u64;
    let chapter = chapter_at(&video.chapters, at);
    // Keep the centered tag inside the bar: its widest form is the time plus a capped title.
    let half_width = if chapter.is_some() { 130.0 } else { 36.0 };
    let anchor = match ui.read(cx).scrub_bounds.get() {
        Some(bounds) if f32::from(bounds.size.width) > half_width * 2.0 => {
            let width = f32::from(bounds.size.width);
            (hover * width).clamp(half_width, width - half_width) / width
        }
        _ => hover,
    };
    let tag = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap_1p5()
        .px_2()
        .py_0p5()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
        .text_color(cx.theme().popover_foreground)
        .shadow_md()
        .text_xs()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(time(at)),
        )
        .children(chapter.map(|chapter| {
            div()
                .flex_shrink_0()
                .max_w(px(200.0))
                .truncate()
                .text_color(cx.theme().muted_foreground)
                .child(chapter.title.clone())
        }));
    Some(
        div()
            .absolute()
            .top(px(2.0))
            .left(relative(anchor))
            .w(px(0.0))
            .flex()
            .justify_center()
            .child(tag),
    )
}

fn menu_sheet(
    app: &UltraFastApp,
    ui: &Entity<CinemaState>,
    menu: Menu,
    glass: Option<GlassMode>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let store = &app.store;
    let palette = current_palette(app);
    let sheet = div()
        .flex()
        .flex_col()
        .gap_2()
        .mb_1()
        .p_2()
        .rounded_lg()
        .map(|sheet| match glass {
            Some(mode) => glass_plate(sheet, mode, &palette, Surface::Overlay).border_1(),
            None => sheet.bg(cx.theme().secondary),
        });
    let row = |label: &'static str, choices: Vec<Button>| {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(76.0))
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .gap_1()
                    .children(choices),
            )
    };
    let close = |state: &Entity<CinemaState>, cx: &mut Context<UltraFastApp>| {
        state.update(cx, |ui, _| ui.menu = None);
    };
    match menu {
        Menu::Captions => {
            let state = ui.clone();
            let mut choices = vec![
                pill(
                    "yt-captions-off",
                    store.t("Off", "オフ"),
                    store.cinema_caption_lang.is_none(),
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    close(&state, cx);
                    set_caption(app, None, cx);
                })),
            ];
            let mut seen = HashSet::new();
            choices.extend(
                caption_tracks(app)
                    .iter()
                    .filter(|track| seen.insert(track.lang_code.as_str()))
                    .enumerate()
                    .map(|(index, track)| {
                        let state = ui.clone();
                        let language = track.lang_code.clone();
                        let label = if track.is_asr {
                            format!("{} ({})", track.name, store.t("auto", "自動"))
                        } else {
                            track.name.clone()
                        };
                        pill(
                            ("yt-caption-option", index),
                            label,
                            store.cinema_caption_lang.as_ref() == Some(&language),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            close(&state, cx);
                            set_caption(app, Some(language.clone()), cx);
                        }))
                    }),
            );
            sheet.child(row(store.t("Captions", "字幕"), choices))
        }
        Menu::Speed => sheet.child(row(
            store.t("Speed", "再生速度"),
            SPEEDS
                .into_iter()
                .enumerate()
                .map(|(index, speed)| {
                    let state = ui.clone();
                    pill(
                        ("yt-speed-option", index),
                        format!("{speed}×"),
                        store.playback.playback_rate == speed,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        close(&state, cx);
                        app.run_backend(
                            move |backend| async move {
                                backend.set_volume(None, None, Some(speed)).await
                            },
                            |app, snapshot, _| app.store.set_playback(snapshot),
                            cx,
                        );
                        cx.notify();
                    }))
                })
                .collect(),
        )),
        Menu::Quality => {
            let qualities = QUALITIES
                .into_iter()
                .enumerate()
                .map(|(index, quality)| {
                    let state = ui.clone();
                    pill(
                        ("yt-quality-option", index),
                        quality_label(app, quality),
                        store.cinema_quality == quality,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.store.cinema_quality = quality.into();
                        close(&state, cx);
                        cx.notify();
                    }))
                })
                .collect();
            let state = ui.clone();
            let mut playback = vec![
                pill(
                    "yt-audio-only",
                    store.t("Audio only", "音声のみ"),
                    store.cinema_audio_only,
                )
                .icon(icon(IconName::Headphones))
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.store.cinema_audio_only = !app.store.cinema_audio_only;
                    if app.store.cinema_audio_only {
                        ensure_stopped(app, &state, window, cx);
                    }
                    cx.notify();
                })),
            ];
            let loop_length = store.playback.duration_ms;
            if loop_length > 0 {
                playback.push(
                    pill(
                        "yt-video-loop",
                        store.t("Loop video (Shift+L)", "この動画をリピート (Shift+L)"),
                        store.playback.ab_loop == Some((0, loop_length)),
                    )
                    .icon(icon(IconName::Repeat))
                    .on_click(cx.listener(|app, _, _, cx| toggle_video_loop(app, cx))),
                );
            }
            playback.extend([
                pill(
                    "yt-timeline-toggle",
                    store.t("Timeline", "タイムライン"),
                    store.cinema_hud_visible,
                )
                .icon(icon(IconName::PanelBottom))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.store.cinema_hud_visible = !app.store.cinema_hud_visible;
                    cx.notify();
                })),
                pill(
                    "yt-handoff",
                    store.t("Play in Music (Shift+M)", "音楽で再生 (Shift+M)"),
                    false,
                )
                .icon(icon(IconName::Music))
                .on_click(cx.listener(|app, _, _, cx| handoff(app, cx))),
            ]);
            sheet
                .child(row(store.t("Quality", "画質"), qualities))
                .child(row(store.t("Playback", "再生"), playback))
        }
    }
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
) -> Option<gpui::Stateful<Div>> {
    if duration == 0 {
        return None;
    }
    let marks = ui.read(cx).scrub_bounds.clone();
    let down = marks.clone();
    let moved = marks.clone();
    let ended = marks.clone();
    let out = marks.clone();
    let inside_state = ui.clone();
    let outside_state = ui.clone();
    let dragging = app.store.scrub_dragging;
    let hover = app.store.scrub_hover_ratio;
    let display = hover
        .filter(|_| dragging)
        .unwrap_or(ratio(position, duration));
    let view = cx.weak_entity();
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
    let bar = div()
        .id("cinema-scrub-bar")
        .group("cinema-scrub-bar")
        .relative()
        .flex()
        .items_center()
        .h(px(18.0))
        .cursor_pointer()
        .on_hover(cx.listener(|app, hovered: &bool, _, cx| {
            if !*hovered
                && !app.store.scrub_dragging
                && app.store.scrub_hover_ratio.take().is_some()
            {
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, _, cx| {
                app.store.scrub_dragging = true;
                app.store.scrub_hover_ratio = mouse_ratio(&down, event.position.x);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |app, event: &MouseMoveEvent, _, cx| {
            let hover = mouse_ratio(&moved, event.position.x);
            if !app.store.scrub_dragging && hover != app.store.scrub_hover_ratio {
                app.store.scrub_hover_ratio = hover;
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
            canvas(
                move |bounds, _, _| marks.set(Some(bounds)),
                move |bounds, _, window, _| {
                    if !dragging || bounds.size.width <= Pixels::ZERO {
                        return;
                    }
                    // A drag keeps following the pointer after it leaves the thin bar.
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase != gpui::DispatchPhase::Bubble {
                            return;
                        }
                        let hover = ((event.position.x - bounds.origin.x) / bounds.size.width)
                            .clamp(0.0, 1.0);
                        let _ = view.update(cx, |app, cx| {
                            if app.store.scrub_dragging {
                                app.store.scrub_dragging =
                                    event.pressed_button == Some(MouseButton::Left);
                                app.store.scrub_hover_ratio =
                                    app.store.scrub_dragging.then_some(hover);
                                cx.notify();
                            }
                        });
                    });
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .child(
            div()
                .relative()
                .h(px(4.0))
                .group_hover("cinema-scrub-bar", |style| style.h(px(6.0)))
                .when(dragging, |rail| rail.h(px(6.0)))
                .w_full()
                .bg(cx.theme().muted)
                .rounded_full()
                .children(hover.filter(|_| !dragging).map(|hover| {
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(hover))
                        .bg(cx.theme().muted_foreground.opacity(0.3))
                        .rounded_full()
                }))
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
                        .filter(|chapter| chapter.start_ms > 0 && chapter.start_ms < duration)
                        .map(|chapter| {
                            // A gap in the bar's own color splits the rail into chapters.
                            div()
                                .absolute()
                                .left(relative(ratio(chapter.start_ms, duration)))
                                .ml(px(-1.0))
                                .top_0()
                                .bottom_0()
                                .w(px(2.0))
                                .bg(cx.theme().background)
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
                        .when(dragging, |thumb| thumb.opacity(1.0))
                        .group_hover("cinema-scrub-bar", |style| style.opacity(1.0)),
                ),
        );
    Some(bar)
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
) -> gpui::Stateful<Div> {
    let locale = app.store.locale;
    let palette = current_palette(app);
    let glass = glass_mode(app);
    let facts = [
        video
            .view_count_text
            .as_deref()
            .map(|views| views_label(locale, views)),
        video
            .published_text
            .as_deref()
            .map(|published| published_label(locale, published)),
        details
            .and_then(|details| details.like_count_text.as_deref())
            .filter(|likes| !likes.trim().is_empty())
            .map(|likes| format!("{} {likes}", app.store.tr(Text::Liked))),
    ]
    .into_iter()
    .flatten()
    .filter(|fact| !fact.trim().is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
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
        .when(!facts.is_empty(), |info| {
            info.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(facts),
            )
        })
        .children(
            video
                .description
                .clone()
                .filter(|text| !text.is_empty())
                .map(|description| {
                    div()
                        .text_sm()
                        .map(|text| match glass {
                            Some(mode) => {
                                glass_plate(text, mode, &palette, Surface::Card).border_1()
                            }
                            None => text.bg(cx.theme().secondary),
                        })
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

/// The watch page reports the upload day as ISO `YYYY-MM-DD`, sometimes followed by a time.
/// Relative text such as "2 days ago" passes through.
fn published_label(locale: crate::i18n::Locale, text: &str) -> String {
    let text = text.trim();
    let day = text
        .get(..10)
        .and_then(|day| chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok());
    let rest = text.get(10..).unwrap_or_default();
    match day {
        Some(day) if rest.is_empty() || rest.starts_with(['T', ' ']) => match locale {
            crate::i18n::Locale::Ja => day.format("%Y年%-m月%-d日").to_string(),
            crate::i18n::Locale::En => day.format("%b %-d, %Y").to_string(),
        },
        _ => text.to_owned(),
    }
}

/// The player reports a bare view count. YouTube's own text such as "1.2M views" passes through.
fn views_label(locale: crate::i18n::Locale, text: &str) -> String {
    let text = text.trim();
    let Some(count) = text
        .parse::<u64>()
        .ok()
        .filter(|_| text.bytes().all(|byte| byte.is_ascii_digit()))
    else {
        return text.to_owned();
    };
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match locale {
        crate::i18n::Locale::Ja => format!("{grouped} 回視聴"),
        crate::i18n::Locale::En if count == 1 => "1 view".to_owned(),
        crate::i18n::Locale::En => format!("{grouped} views"),
    }
}

#[cfg(test)]
mod watch_view_tests {
    use super::{
        ENGINE_MESSAGES_JA, EngineLoadKey, VideoBackendKind, chapter_at, engine_message,
        published_label, views_label,
    };

    #[test]
    fn a_synchronous_startup_failure_waits_for_retry_or_changed_inputs() {
        let failed = EngineLoadKey {
            video_id: "video".into(),
            quality: "auto".into(),
            itag: Some(137),
            proxy_available: true,
            decoder: VideoBackendKind::Stub,
        };
        assert!(failed.needs_load(None, false, false));
        for _ in 0..5 {
            assert!(!failed.needs_load(Some(&failed), false, true));
        }
        let changed = EngineLoadKey {
            video_id: failed.video_id.clone(),
            quality: failed.quality.clone(),
            decoder: VideoBackendKind::FfmpegNative,
            ..failed
        };
        assert!(changed.needs_load(Some(&failed), false, true));
        assert!(!changed.needs_load(Some(&failed), true, false));
        assert!(failed.needs_load(None, false, true));
        assert!(failed.needs_load(Some(&failed), false, false));
    }
    use crate::i18n::Locale;
    use rytm_core::Chapter;

    #[test]
    fn iso_upload_days_read_naturally_in_both_locales() {
        assert_eq!(published_label(Locale::Ja, "2020-01-02"), "2020年1月2日");
        assert_eq!(published_label(Locale::En, "2020-01-02"), "Jan 2, 2020");
        assert_eq!(
            published_label(Locale::Ja, "2024-05-12T03:00:11-07:00"),
            "2024年5月12日"
        );
        assert_eq!(published_label(Locale::En, "2 days ago"), "2 days ago");
        assert_eq!(published_label(Locale::Ja, "3 年前"), "3 年前");
        assert_eq!(published_label(Locale::En, "2024-13-01"), "2024-13-01");
        assert_eq!(published_label(Locale::En, "2024-05-123"), "2024-05-123");
    }

    #[test]
    fn bare_view_counts_are_grouped_and_labelled() {
        assert_eq!(views_label(Locale::Ja, "123456"), "123,456 回視聴");
        assert_eq!(views_label(Locale::En, "1234567"), "1,234,567 views");
        assert_eq!(views_label(Locale::En, "999"), "999 views");
        assert_eq!(views_label(Locale::En, "1"), "1 view");
        assert_eq!(views_label(Locale::En, "1.2M views"), "1.2M views");
        assert_eq!(views_label(Locale::Ja, "+12"), "+12");
    }

    #[test]
    fn chapter_at_finds_the_chapter_playing_at_a_position() {
        let chapter = |title: &str, start_ms| Chapter {
            title: title.into(),
            start_ms,
            end_ms: None,
            thumbnail_url: None,
        };
        let chapters = [
            chapter("Main", 60_000),
            chapter("Intro", 0),
            chapter("Outro", 90_000),
        ];
        let title_at =
            |position| chapter_at(&chapters, position).map(|chapter| chapter.title.as_str());
        assert_eq!(title_at(0), Some("Intro"));
        assert_eq!(title_at(59_999), Some("Intro"));
        assert_eq!(title_at(60_000), Some("Main"));
        assert_eq!(title_at(600_000), Some("Outro"));
        assert_eq!(chapter_at(&chapters[..1], 1_000), None);
    }

    #[test]
    fn engine_status_lines_are_japanese_in_the_japanese_ui() {
        assert_eq!(
            engine_message(Locale::Ja, "Buffering video…"),
            "映像をバッファ中…"
        );
        assert_eq!(
            engine_message(Locale::En, "Buffering video…"),
            "Buffering video…"
        );
        assert_eq!(
            engine_message(Locale::Ja, "backend error: 503"),
            "backend error: 503"
        );
    }

    #[test]
    fn every_translated_engine_status_is_still_emitted_by_the_video_engine() {
        let engine = include_str!("../video.rs");
        for (english, _) in ENGINE_MESSAGES_JA {
            assert!(
                engine.contains(&format!("\"{english}\"")),
                "video.rs no longer reports {english:?}; update ENGINE_MESSAGES_JA"
            );
        }
    }
}

#[cfg(test)]
mod watch_key_tests {
    use super::{Locale, caption_language, shelf_title, watch_command};
    use crate::state::PlaybackCommand::{Seek, SeekBy, Toggle};
    use rytm_core::CaptionTrack;

    #[test]
    fn fallback_titles_follow_the_ui_language_without_reloading_the_feed() {
        for key in ["Music Live & 4K", "Acoustic Sessions", "Tech Documentaries"] {
            assert_ne!(shelf_title(key, Locale::Ja), key);
            assert_eq!(shelf_title(key, Locale::En), key);
        }
        assert_eq!(shelf_title("My channel", Locale::Ja), "My channel");
    }

    #[test]
    fn video_transport_and_digit_keys_have_distinct_actions() {
        assert_eq!(watch_command("j", 0), Some(SeekBy(-10_000)));
        assert_eq!(watch_command("k", 0), Some(Toggle));
        assert_eq!(watch_command("l", 0), Some(SeekBy(10_000)));
        assert_eq!(watch_command("0", 123_456), Some(Seek(0)));
        assert_eq!(watch_command("9", 123_456), Some(Seek(111_110)));
        assert_eq!(watch_command("5", 0), None);
        assert_eq!(watch_command("f", 123_456), None);
        assert_eq!(watch_command("10", 123_456), None);
    }

    #[test]
    fn caption_shortcut_prefers_localized_human_tracks_with_regional_codes() {
        let tracks = [
            CaptionTrack::default(),
            CaptionTrack {
                lang_code: "en".into(),
                ..Default::default()
            },
            CaptionTrack {
                lang_code: "ja".into(),
                is_asr: true,
                ..Default::default()
            },
            CaptionTrack {
                lang_code: "ja-JP".into(),
                ..Default::default()
            },
        ];
        assert_eq!(caption_language(&tracks, "ja"), Some("ja-JP"));
        assert_eq!(caption_language(&tracks[..3], "ja"), Some("ja"));
        assert_eq!(caption_language(&tracks, "en"), Some("en"));
        assert_eq!(caption_language(&tracks[..1], "en"), None);
    }
}
