use std::rc::Rc;

use gpui::{
    BoxShadow, Context, FontWeight, Hsla, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, rgb,
};
use rytm_core::{
    AppAxis, GlassMode, MusicHomeData, MusicShelfPlaylist, PlaybackStatus, Track, VideoItem,
};
use rytm_server::{EnqueueRequest, PlayRequest};

use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    components::{SHORTCUT_CONTEXT, cover_sparks, loading},
    glass::{
        self, Surface, cast, glass_bevel, glass_flare, glass_hover, glass_mode, glass_plate,
        jacket_shadow, plate,
    },
    http_client::{sized_cover_url, video_thumb_url},
    icons::{IconName, icon},
    state::{AppStore, MusicView, PlaybackCommand, YtView},
    theme::{RytmThemePalette, mix_accent, selected_fill},
};

use super::{
    library::{ActiveTrackPill, render_active_waveform_pill, resolve_active_track_pill},
    recommendations,
};

fn card_radii(palette: &RytmThemePalette) -> (f32, f32) {
    let r_card = (u16::from(palette.radius_large) + 6).clamp(8, 14) as f32;
    let r_thumb = (r_card - 4.0).max(4.0);
    (r_card, r_thumb)
}

fn card_hover_shadow(dark: bool) -> BoxShadow {
    BoxShadow::new(
        px(0.0),
        px(8.0),
        gpui::black().alpha(if dark { 0.36 } else { 0.14 }),
    )
    .blur_radius(px(24.0))
    .spread_radius(px(-8.0))
}

fn play_disc_shadow() -> BoxShadow {
    BoxShadow::new(px(0.0), px(6.0), gpui::black().alpha(0.35)).blur_radius(px(14.0))
}

fn three_bar_level_glyph(color: Hsla) -> impl IntoElement {
    div()
        .flex()
        .items_end()
        .justify_center()
        .gap(px(2.0))
        .h(px(12.0))
        .child(div().w(px(2.5)).h(px(7.0)).rounded_full().bg(color))
        .child(div().w(px(2.5)).h(px(12.0)).rounded_full().bg(color))
        .child(div().w(px(2.5)).h(px(9.0)).rounded_full().bg(color))
}

fn art_color(css: &str, fallback: u32) -> Hsla {
    let parsed = (|| {
        if let Some(hex) = css.strip_prefix('#').filter(|hex| hex.len() == 6) {
            return u32::from_str_radix(hex, 16).ok();
        }
        let mut parts = css
            .strip_prefix("oklch(")?
            .strip_suffix(')')?
            .split_whitespace();
        let light: f32 = parts.next()?.parse().ok()?;
        let chroma: f32 = parts.next()?.parse().ok()?;
        let hue: f32 = parts.next()?.parse().ok()?;
        if ![light, chroma, hue].into_iter().all(f32::is_finite) {
            return None;
        }
        let (sin, cos) = hue.to_radians().sin_cos();
        let (a, b) = (chroma * cos, chroma * sin);
        let l = (light + 0.39633778 * a + 0.21580376 * b).powi(3);
        let m = (light - 0.105561346 * a - 0.06385417 * b).powi(3);
        let s = (light - 0.08948418 * a - 1.2914855 * b).powi(3);
        let srgb = [
            4.0767417 * l - 3.3077116 * m + 0.23096994 * s,
            -1.268438 * l + 2.6097574 * m - 0.3413194 * s,
            -0.0041960863 * l - 0.7034186 * m + 1.7076147 * s,
        ];
        Some(srgb.into_iter().fold(0u32, |packed, linear| {
            let clamped = linear.clamp(0.0, 1.0);
            let encoded = if clamped <= 0.0031308 {
                12.92 * clamped
            } else {
                1.055 * clamped.powf(1.0 / 2.4) - 0.055
            };
            (packed << 8) | (encoded * 255.0).round() as u32
        }))
    })();
    rgb(parsed.unwrap_or(fallback)).into()
}

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    app.active_palette()
}

fn format_duration(ms: u64) -> String {
    if ms == 0 {
        return String::new();
    }
    let total = ms / 1000;
    format!("{}:{:02}", total / 60, total % 60)
}

fn quick_pick_subtitle(artist: &str, ms: u64) -> String {
    let artist = artist.trim();
    if ms == 0 {
        artist.to_owned()
    } else if artist.is_empty() {
        format_duration(ms)
    } else {
        format!("{artist} · {}", format_duration(ms))
    }
}

fn fetch_home(app: &mut UltraFastApp, cx: &mut Context<UltraFastApp>) {
    if app.store.home_loading {
        return;
    }
    app.store.home_loading = true;
    let requested_at = app.store.recommendation_generation;
    app.run_backend(
        |backend| async move { Ok(backend.music_home().await.map_err(|e| e.to_string())) },
        move |app, outcome, cx| {
            if finish_home(&mut app.store, requested_at, outcome) {
                fetch_home(app, cx);
            }
        },
        cx,
    );
}

/// Applies a finished Home request. Returns true when a song was hidden or shown again while it
/// was in flight: the answer may predate that change, so Home has to be asked again.
fn finish_home(
    store: &mut AppStore,
    requested_at: u64,
    outcome: Result<MusicHomeData, String>,
) -> bool {
    store.home_loading = false;
    if store.recommendation_generation != requested_at {
        return true;
    }
    store.home_visibility.refresh = false;
    match outcome {
        Ok(data) => {
            store.home_visibility = Default::default();
            store.home = Some(data);
        }
        Err(_) => {
            store.home.get_or_insert_with(MusicHomeData::default);
            let message = store.t(
                "Couldn't refresh Home. Try again later.",
                "ホームを更新できませんでした。時間をおいてもう一度お試しください。",
            );
            store.toast("error", message);
        }
    }
    false
}

fn hero_transport(current: Option<&PlaybackStatus>) -> Option<PlaybackCommand> {
    current.map(|status| match status {
        PlaybackStatus::Playing | PlaybackStatus::Loading => PlaybackCommand::Pause,
        PlaybackStatus::Paused | PlaybackStatus::Stopped | PlaybackStatus::Error(_) => {
            PlaybackCommand::Play
        }
    })
}

fn resume_time(status: Option<&PlaybackStatus>, position: u64, duration: u64) -> Option<String> {
    if !matches!(
        status,
        Some(PlaybackStatus::Stopped | PlaybackStatus::Paused)
    ) || position < 1_000
        || (duration != 0 && position >= duration)
    {
        return None;
    }
    let elapsed = format_duration(position);
    Some(if duration == 0 {
        elapsed
    } else {
        format!("{elapsed} / {}", format_duration(duration))
    })
}

fn play_track(app: &UltraFastApp, track: Track, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        move |backend| async move {
            backend
                .play(PlayRequest {
                    track: Some(track),
                    axis: Some(AppAxis::Music),
                    ..Default::default()
                })
                .await
        },
        |app, snap, _| app.store.set_playback(snap),
        cx,
    );
}

fn play_next_track(app: &UltraFastApp, track: Track, cx: &mut Context<UltraFastApp>) {
    let title = track.title.clone();
    let msg = format!("{}: {title}", app.store.t("Up next", "次に再生"));
    app.run_backend(
        move |backend| async move { backend.play_next(track).await },
        move |app, q, _| {
            app.store.playback.queue = q;
            app.store.toast("info", msg);
        },
        cx,
    );
}

fn enqueue_track(app: &UltraFastApp, track: Track, cx: &mut Context<UltraFastApp>) {
    let title = track.title.clone();
    let msg = format!("{}: {title}", app.store.t("Added to queue", "キューに追加"));
    app.run_backend(
        move |backend| async move {
            backend
                .enqueue(EnqueueRequest {
                    tracks: vec![track],
                    play_now: Some(false),
                    ..Default::default()
                })
                .await
        },
        move |app, q, _| {
            app.store.playback.queue = q;
            app.store.toast("info", msg);
        },
        cx,
    );
}

fn toggle_like_track(app: &UltraFastApp, track: Track, cx: &mut Context<UltraFastApp>) {
    let tid = track.id.clone();
    app.run_backend(
        move |backend| async move { backend.toggle_like(track).await },
        move |app, liked, _| {
            if let Some(cur) = app.store.playback.current_track.as_mut()
                && cur.id == tid
            {
                cur.is_liked = liked;
            }
            if let Some(home) = app.store.home.as_mut() {
                for t in &mut home.quick_picks {
                    if t.id == tid {
                        t.is_liked = liked;
                    }
                }
                for sec in &mut home.sections {
                    for t in &mut sec.items {
                        if t.id == tid {
                            t.is_liked = liked;
                        }
                    }
                }
            }
        },
        cx,
    );
}

fn play_playlist(app: &UltraFastApp, playlist_id: String, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        move |backend| async move {
            let pl = backend.music_playlist(playlist_id).await?;
            if pl.tracks.is_empty() {
                return Ok(None);
            }
            let queue = backend
                .enqueue(EnqueueRequest {
                    tracks: pl.tracks,
                    play_now: Some(true),
                    ..Default::default()
                })
                .await?;
            Ok(Some(queue))
        },
        |app, maybe_q, _| {
            if let Some(q) = maybe_q {
                app.store.playback.queue = q;
            }
        },
        cx,
    );
}

fn play_video(app: &UltraFastApp, video: VideoItem, cx: &mut Context<UltraFastApp>) {
    app.run_backend(
        move |backend| async move {
            backend
                .play(PlayRequest {
                    video: Some(video),
                    axis: Some(AppAxis::YouTube),
                    ..Default::default()
                })
                .await
        },
        |app, snap, _| {
            app.store.set_playback(snap);
            app.store.yt_view = YtView::Cinema;
        },
        cx,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_quick_pick_row(
    idx: usize,
    track: Track,
    portrait: bool,
    active_pill: Option<ActiveTrackPill>,
    scale: f32,
    palette: &RytmThemePalette,
    glass: Option<GlassMode>,
    hide_label: &'static str,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let is_current = active_pill.is_some();
    let accent = rgb(palette.accent);
    let bg_panel = rgb(palette.panel);
    let bg_well = rgb(palette.well);
    let chip_hover = glass.map_or(bg_well, |_| bg_well.alpha(0.6));
    let bg_hover = rgb(palette.hover);
    let border = rgb(palette.border);
    let fg = rgb(palette.foreground);
    let fg_muted = rgb(palette.muted_text);
    let (_, r_thumb) = card_radii(palette);

    let art = sized_cover_url(&track.thumbnail_url, 40.0, scale);
    let liked = track.is_liked;
    let title = track.title.clone();
    let subtitle = quick_pick_subtitle(&track.artist, track.duration_ms);
    let hide = recommendations::hide_button(("home-qp-hide", idx), &track, hide_label, 12.0, cx);
    let track = Rc::new(track);
    let t_play = track.clone();
    let t_next = track.clone();
    let t_queue = track.clone();
    let t_like = track;

    div()
        .id(("home-qp-row", idx))
        .key_context(SHORTCUT_CONTEXT)
        .group("home-qp-row")
        .relative()
        .h(px(52.0))
        .when(portrait, |row| row.h(px(80.0)).pb(px(28.0)))
        .px_2()
        .rounded(px(r_thumb))
        .border_1()
        .map(|row| match glass {
            Some(mode) => {
                let hover_bg = glass::surface(palette, mode, Surface::Card);
                row.border_color(if is_current {
                    accent.alpha(0.6)
                } else {
                    glass::edge(mode).alpha(0.0)
                })
                .when(is_current, |row| row.bg(selected_fill(accent, mode, 0.12)))
                .hover(move |s| {
                    if is_current {
                        s
                    } else {
                        s.bg(hover_bg).border_color(glass::edge(mode))
                    }
                })
            }
            None => row
                .border_color(if is_current {
                    accent.alpha(0.55)
                } else {
                    border.alpha(0.55)
                })
                .bg(if is_current {
                    accent.alpha(0.12)
                } else {
                    bg_panel.alpha(0.75)
                })
                .hover(|s| s.bg(bg_hover)),
        })
        .flex()
        .items_center()
        .gap_2p5()
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| {
            play_track(app, (*t_play).clone(), cx);
        }))
        .when(is_current, |row| {
            row.child(
                div()
                    .w(px(3.0))
                    .h(px(28.0))
                    .flex_none()
                    .rounded(px(2.0))
                    .bg(accent),
            )
        })
        .child(
            div()
                .w(px(40.0))
                .h(px(40.0))
                .flex_none()
                .rounded(px(6.0))
                .overflow_hidden()
                .bg(bg_well)
                .flex()
                .items_center()
                .justify_center()
                .when_some(glass, |el, mode| {
                    el.border_1()
                        .border_color(glass::edge(mode))
                        .shadow(jacket_shadow(mode))
                })
                .map(|el| {
                    if let Some(url) = art {
                        let w = palette.well;
                        let b = palette.border;
                        let a = palette.accent;
                        el.child(
                            img(url)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .with_loading(move || {
                                    loading::thumb_placeholder(w, b, a, IconName::Music)
                                }),
                        )
                    } else {
                        el.child(icon(IconName::Music).size(px(15.0)).text_color(fg_muted))
                    }
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_current { accent } else { fg })
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(fg_muted)
                        .truncate()
                        .child(subtitle),
                ),
        )
        .when_some(active_pill, |row, pill| {
            let meter = render_active_waveform_pill(
                ("home-qp-wf-pill", idx),
                "home-qp-sparkline",
                "home-qp-micro-bars",
                pill,
                palette,
            );
            if portrait {
                row.child(div().absolute().left(px(12.0)).bottom(px(8.0)).child(meter))
            } else {
                row.child(meter)
            }
        })
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .when(portrait, |buttons| {
                    buttons.absolute().right(px(8.0)).bottom(px(4.0)).gap_2()
                })
                .when(!portrait, |buttons| {
                    buttons
                        .opacity(0.0)
                        .group_hover("home-qp-row", |s| s.opacity(1.0))
                })
                .child(
                    div()
                        .id(("home-qp-next", idx))
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(fg_muted)
                        .hover(move |s| s.bg(chip_hover).text_color(fg))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            play_next_track(app, (*t_next).clone(), cx);
                        }))
                        .child(icon(IconName::CornerDownRight).size(px(12.0))),
                )
                .child(
                    div()
                        .id(("home-qp-queue", idx))
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(fg_muted)
                        .hover(move |s| s.bg(chip_hover).text_color(fg))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            enqueue_track(app, (*t_queue).clone(), cx);
                        }))
                        .child(icon(IconName::ListPlus).size(px(12.0))),
                )
                .child(
                    div()
                        .id(("home-qp-like", idx))
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(5.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(if liked { accent } else { fg_muted })
                        .hover(move |s| s.bg(chip_hover).text_color(accent))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            toggle_like_track(app, (*t_like).clone(), cx);
                        }))
                        .child(icon(IconName::Heart).size(px(12.0))),
                )
                .when_some(hide, |chips, hide| {
                    chips.child(
                        hide.w(px(24.0))
                            .h(px(24.0))
                            .rounded(px(5.0))
                            .text_color(fg_muted)
                            .hover(move |s| s.bg(chip_hover).text_color(fg)),
                    )
                }),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_track_card(
    key: String,
    track: Track,
    active_pill: Option<ActiveTrackPill>,
    scale: f32,
    palette: &RytmThemePalette,
    glass: Option<GlassMode>,
    hide_label: &'static str,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let is_current = active_pill.is_some();
    let accent = rgb(palette.accent);
    let on_accent = rgb(palette.on_accent);
    let bg_elevated = rgb(palette.elevated);
    let card_hover_bg = rgb(mix_accent(palette.elevated, palette.hover, 0.5));
    let bg_well = rgb(palette.well);
    let border = rgb(palette.border);
    let border_strong = rgb(palette.border_strong);
    let fg = rgb(palette.foreground);
    let fg_muted = rgb(palette.muted_text);
    let (r_card, r_thumb) = card_radii(palette);
    let dark = palette.dark;

    let art = sized_cover_url(&track.thumbnail_url, 164.0, scale);
    let liked = track.is_liked;
    let title = track.title.clone();
    let artist = track.artist.clone();
    let dur = format_duration(track.duration_ms);
    let hide = recommendations::hide_button(
        gpui::ElementId::Name(format!("hc-hide-{key}").into()),
        &track,
        hide_label,
        12.0,
        cx,
    );
    let track = Rc::new(track);
    let t_play = track.clone();
    let t_next = track.clone();
    let t_queue = track.clone();
    let t_like = track;

    div()
        .id(gpui::ElementId::Name(format!("home-card-{key}").into()))
        .key_context(SHORTCUT_CONTEXT)
        .group("home-track-card")
        .w(px(184.0))
        .p(px(10.0))
        .rounded(px(r_card))
        .border_1()
        .map(|card| match glass {
            Some(mode) => card
                .bg(glass::surface(palette, mode, Surface::Card))
                .border_color(if is_current {
                    accent.alpha(0.7)
                } else {
                    glass::edge(mode)
                })
                .when(is_current, |el| {
                    el.shadow(vec![cast(accent, 0.34, 10.0, 28.0, -8.0)])
                })
                .hover(move |s| {
                    s.border_color(accent.alpha(0.6))
                        .shadow(glass_hover(mode, accent))
                }),
            None => card
                .bg(bg_elevated)
                .border_color(if is_current {
                    accent.alpha(0.55)
                } else {
                    border
                })
                .when(is_current, |el| el.shadow(vec![card_hover_shadow(dark)]))
                .hover(move |s| {
                    s.bg(card_hover_bg)
                        .border_color(border_strong)
                        .shadow(vec![card_hover_shadow(dark)])
                }),
        })
        .flex()
        .flex_col()
        .gap_2()
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| {
            play_track(app, (*t_play).clone(), cx);
        }))
        .child(
            div()
                .relative()
                .w_full()
                .aspect_square()
                .rounded(px(r_thumb))
                .overflow_hidden()
                .bg(bg_well)
                .flex()
                .items_center()
                .justify_center()
                .when_some(glass, |el, mode| {
                    el.border_1()
                        .border_color(glass::edge(mode))
                        .shadow(jacket_shadow(mode))
                })
                .map(|el| {
                    if let Some(url) = art {
                        let w = palette.well;
                        let b = palette.border;
                        let a = palette.accent;
                        el.child(
                            img(url)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .with_loading(move || {
                                    loading::thumb_placeholder(w, b, a, IconName::Disc3)
                                }),
                        )
                    } else {
                        el.child(icon(IconName::Disc3).size(px(28.0)).text_color(fg_muted))
                    }
                })
                .child(if is_current {
                    div()
                        .absolute()
                        .bottom_2()
                        .right_2()
                        .w(px(36.0))
                        .h(px(36.0))
                        .rounded_full()
                        .bg(accent)
                        .shadow(vec![play_disc_shadow()])
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(three_bar_level_glyph(on_accent.into()))
                } else {
                    div()
                        .absolute()
                        .bottom_2()
                        .right_2()
                        .w(px(36.0))
                        .h(px(36.0))
                        .rounded_full()
                        .bg(accent)
                        .text_color(on_accent)
                        .shadow(vec![play_disc_shadow()])
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(0.0)
                        .group_hover("home-track-card", |s| s.opacity(1.0))
                        .child(icon(IconName::Play).size(px(14.0)))
                })
                .when_some(hide, |cover, hide| {
                    cover.child(
                        hide.absolute()
                            .top(px(6.0))
                            .right(px(6.0))
                            .size(px(26.0))
                            .rounded_full()
                            .bg(gpui::black().alpha(0.55))
                            .border_1()
                            .border_color(gpui::white().alpha(0.18))
                            .text_color(gpui::white())
                            .opacity(0.0)
                            .group_hover("home-track-card", |s| s.opacity(1.0))
                            .hover(|s| s.bg(gpui::black().alpha(0.78))),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if is_current { accent } else { fg })
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(fg_muted)
                        .truncate()
                        .child(artist),
                ),
        )
        .child(
            div()
                .h(px(24.0))
                .flex()
                .items_center()
                .justify_between()
                .child(if let Some(pill) = active_pill {
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().text_size(px(11.0)).text_color(fg_muted).child(dur))
                        .child(render_active_waveform_pill(
                            "home-card-wf-pill",
                            "home-card-sparkline",
                            "home-card-micro-bars",
                            pill,
                            palette,
                        ))
                } else {
                    div().text_size(px(11.0)).text_color(fg_muted).child(dur)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(gpui::ElementId::Name(format!("hc-next-{key}").into()))
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(fg_muted)
                                .opacity(0.0)
                                .group_hover("home-track-card", |s| s.opacity(1.0))
                                .hover(|s| s.text_color(fg))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    play_next_track(app, (*t_next).clone(), cx);
                                }))
                                .child(icon(IconName::CornerDownRight).size(px(11.0))),
                        )
                        .child(
                            div()
                                .id(gpui::ElementId::Name(format!("hc-q-{key}").into()))
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(fg_muted)
                                .opacity(0.0)
                                .group_hover("home-track-card", |s| s.opacity(1.0))
                                .hover(|s| s.text_color(fg))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    enqueue_track(app, (*t_queue).clone(), cx);
                                }))
                                .child(icon(IconName::ListPlus).size(px(11.0))),
                        )
                        .child(
                            div()
                                .id(gpui::ElementId::Name(format!("hc-like-{key}").into()))
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded(px(4.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(if liked { accent } else { fg_muted })
                                .opacity(if liked { 1.0 } else { 0.0 })
                                .group_hover("home-track-card", |s| s.opacity(1.0))
                                .hover(|s| s.text_color(accent))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    toggle_like_track(app, (*t_like).clone(), cx);
                                }))
                                .child(icon(IconName::Heart).size(px(11.0))),
                        ),
                ),
        )
}

fn render_playlist_card(
    idx: usize,
    pl: MusicShelfPlaylist,
    scale: f32,
    palette: &RytmThemePalette,
    glass: Option<GlassMode>,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let accent = rgb(palette.accent);
    let bg_elevated = rgb(palette.elevated);
    let card_hover_bg = rgb(mix_accent(palette.elevated, palette.hover, 0.5));
    let bg_well = rgb(palette.well);
    let border = rgb(palette.border);
    let border_strong = rgb(palette.border_strong);
    let fg = rgb(palette.foreground);
    let fg_muted = rgb(palette.muted_text);
    let (r_card, r_thumb) = card_radii(palette);
    let dark = palette.dark;

    let art = sized_cover_url(&pl.thumbnail_url, 156.0, scale);
    let pid = pl.id.clone();

    div()
        .id(("home-pl-card", idx))
        .key_context(SHORTCUT_CONTEXT)
        .w(px(176.0))
        .p(px(10.0))
        .rounded(px(r_card))
        .border_1()
        .map(|card| match glass {
            Some(mode) => glass_plate(card, mode, palette, Surface::Card).hover(move |s| {
                s.border_color(accent.alpha(0.6))
                    .shadow(glass_hover(mode, accent))
            }),
            None => card.bg(bg_elevated).border_color(border).hover(move |s| {
                s.bg(card_hover_bg)
                    .border_color(border_strong)
                    .shadow(vec![card_hover_shadow(dark)])
            }),
        })
        .flex()
        .flex_col()
        .gap_2()
        .cursor_pointer()
        .on_click(cx.listener(move |app, _, _, cx| {
            play_playlist(app, pid.clone(), cx);
        }))
        .child(
            div()
                .w_full()
                .aspect_square()
                .rounded(px(r_thumb))
                .overflow_hidden()
                .bg(bg_well)
                .flex()
                .items_center()
                .justify_center()
                .when_some(glass, |el, mode| {
                    el.border_1()
                        .border_color(glass::edge(mode))
                        .shadow(jacket_shadow(mode))
                })
                .map(|el| {
                    if let Some(url) = art {
                        let w = palette.well;
                        let b = palette.border;
                        let a = palette.accent;
                        el.child(
                            img(url)
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                                .with_loading(move || {
                                    loading::thumb_placeholder(w, b, a, IconName::ListMusic)
                                }),
                        )
                    } else {
                        el.child(
                            icon(IconName::ListMusic)
                                .size(px(26.0))
                                .text_color(fg_muted),
                        )
                    }
                }),
        )
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .truncate()
                .child(pl.title),
        )
        .when_some(pl.subtitle, |card, sub| {
            card.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(fg_muted)
                    .truncate()
                    .child(sub),
            )
        })
}

fn hidden_songs_button(
    id: &'static str,
    label: &'static str,
    radius: gpui::Pixels,
    palette: &RytmThemePalette,
    glass: Option<GlassMode>,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let fg = rgb(palette.foreground);
    let bg_hover = rgb(palette.hover);
    let overlay = glass.map(|mode| glass::surface(palette, mode, Surface::Overlay));
    div()
        .id(id)
        .h(px(32.0))
        .px_3()
        .rounded(radius)
        .border_1()
        .map(|button| {
            plate(
                button,
                glass,
                palette,
                Surface::Card,
                rgb(palette.panel),
                rgb(palette.border),
            )
        })
        .text_color(fg)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .flex()
        .items_center()
        .gap_1p5()
        .cursor_pointer()
        .hover(move |s| match overlay {
            Some(frosted) => s.bg(frosted),
            None => s.bg(bg_hover),
        })
        .on_click(cx.listener(|app, _, window, cx| {
            recommendations::open_hidden_songs(app, window, cx);
        }))
        .child(icon(IconName::EyeOff).size(px(13.0)))
        .child(label)
}

pub fn render(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    if (app.store.home.is_none() || app.store.home_visibility.refresh) && !app.store.home_loading {
        fetch_home(app, cx);
    }

    let scale = window.scale_factor();
    let palette = current_palette(app);
    let glass = glass_mode(app);
    let overlay = glass.map(|mode| glass::surface(&palette, mode, Surface::Overlay));
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let on_accent = rgb(palette.on_accent);
    let bg_elevated = rgb(palette.elevated);
    let bg_panel = rgb(palette.panel);
    let bg_well = rgb(palette.well);
    let bg_hover = rgb(palette.hover);
    let border = rgb(palette.border);
    let border_strong = rgb(palette.border_strong);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let radius_sm = px(palette.radius.max(6) as f32);
    let (r_card, r_thumb) = card_radii(&palette);
    let radius_lg = px(r_card);
    let dark = palette.dark;
    let card_hover_bg = rgb(mix_accent(palette.elevated, palette.hover, 0.5));
    let luminous = art_color(&app.store.playback.palette.accent_luminous, palette.accent);
    let ambient_primary = art_color(&app.store.playback.palette.ambient_primary, palette.accent);

    let hide_label = recommendations::hide_label(&app.store);
    let hidden_label = app.store.t("Hidden songs", "非表示にした曲");
    let loading = app.store.home_loading;
    let home = app.store.home.as_ref();
    let yt_home = app.store.yt_home.as_ref();
    let current_track = app.store.playback.current_track.as_ref();
    let current_id = current_track.map(|t| t.id.as_str());
    let current_status = current_track.map(|_| &app.store.playback.status);
    let active_pill = current_track
        .filter(|_| current_status == Some(&PlaybackStatus::Playing))
        .map(|t| resolve_active_track_pill(t.id.as_str(), t.duration_ms, app, cx.reduce_motion()));

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .map(|title| {
                            if glass.is_some() {
                                title.text_size(px(26.0)).line_height(px(32.0))
                            } else {
                                title.text_xl()
                            }
                        })
                        .font_weight(FontWeight::BOLD)
                        .text_color(fg)
                        .child(app.store.t("Home", "ホーム")),
                )
                .when_some(
                    current_track.and_then(|_| {
                        crate::components::dock::next_queued_track(&app.store.playback)
                    }),
                    |header, next| {
                        header.child(div().truncate().text_xs().text_color(fg_sec).child(format!(
                            "{}  {} · {}",
                            app.store.t("Up next", "次の曲"),
                            next.title,
                            next.artist
                        )))
                    },
                ),
        )
        .child(
            div()
                .id("home-refresh-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(30.0))
                .px_3()
                .rounded(radius_sm)
                .border_1()
                .map(|button| plate(button, glass, &palette, Surface::Card, bg_panel, border))
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg_sec)
                .cursor_pointer()
                .hover(move |s| match overlay {
                    Some(frosted) => s.bg(frosted).text_color(fg),
                    None => s.bg(bg_hover).text_color(fg),
                })
                .on_click(cx.listener(|app, _, _, cx| {
                    if !app.store.home_loading {
                        fetch_home(app, cx);
                        cx.notify();
                    }
                }))
                .child(icon(IconName::RefreshCw).size(px(13.0)))
                .child(if loading {
                    app.store.t("Refreshing…", "更新中…")
                } else {
                    app.store.t("Refresh", "更新")
                }),
        );

    let mut content = div()
        .id("home-scroll")
        .size_full()
        .overflow_y_scroll()
        .p(px(24.0))
        .flex()
        .flex_col()
        .gap(px(28.0))
        .child(header);

    if loading && home.is_none() && current_track.is_none() {
        let phase = app.store.anim_phase;
        let is_ja = app.store.t("", "1") == "1";
        let sub = loading::rotating_message(
            phase,
            is_ja,
            &[
                (
                    "Spinning up your Quick Picks & mixes…",
                    "今日のサウンドをセレクト中…",
                ),
                (
                    "Warming up hi-fi 48 kHz studio feeds…",
                    "高音質スタジオフィードを準備中…",
                ),
                ("Almost ready to play", "まもなく再生の準備が整います"),
            ],
        );
        let skeleton_bento = div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .child(loading::music_loading_card(
                phase,
                &palette,
                app.store
                    .t("Curating Music Studio", "ミュージック・スタジオを準備中"),
                sub,
            ))
            .child(
                div()
                    .w_full()
                    .p_4()
                    .rounded(radius_lg)
                    .border_1()
                    .map(|panel| plate(panel, glass, &palette, Surface::Card, bg_elevated, border))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children((0..4).map(|_| {
                        loading::shimmer_rect(
                            phase,
                            0.0,
                            palette.panel,
                            palette.panel,
                            None,
                            44.0,
                            r_thumb,
                        )
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(16.0))
                    .children((0..5).map(|_| {
                        div()
                            .w(px(184.0))
                            .p(px(10.0))
                            .rounded(radius_lg)
                            .border_1()
                            .map(|card| {
                                plate(card, glass, &palette, Surface::Card, bg_elevated, border)
                            })
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(loading::shimmer_rect(
                                phase,
                                0.0,
                                palette.well,
                                palette.well,
                                None,
                                164.0,
                                r_thumb,
                            ))
                            .child(loading::shimmer_rect(
                                phase,
                                0.0,
                                palette.panel,
                                palette.panel,
                                Some(132.0),
                                12.0,
                                4.0,
                            ))
                    })),
            );
        return content.child(skeleton_bento);
    }

    let empty = MusicHomeData::default();
    let data = home.unwrap_or(&empty);
    let visibility = &app.store.home_visibility;
    let picks = visibility.tracks(&data.quick_picks);
    let pick_count = visibility.count(&data.quick_picks);
    let is_empty = pick_count == 0
        && data.featured_playlists.is_empty()
        && data
            .sections
            .iter()
            .all(|s| visibility.tracks(&s.items).next().is_none());

    if is_empty && current_track.is_none() {
        content = content.child(
            div()
                .p_8()
                .rounded(radius_lg)
                .border_1()
                .map(|panel| plate(panel, glass, &palette, Surface::Card, bg_elevated, border))
                .flex()
                .flex_col()
                .items_center()
                .gap_3()
                .child(icon(IconName::Music).size(px(28.0)).text_color(accent))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(app.store.t(
                            "No recommendations to show",
                            "表示できるおすすめがありません",
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(
                            div()
                                .id("home-retry-btn")
                                .h(px(32.0))
                                .px_4()
                                .rounded(radius_sm)
                                .bg(accent)
                                .text_color(on_accent)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    fetch_home(app, cx);
                                    cx.notify();
                                }))
                                .child(icon(IconName::RefreshCw).size(px(13.0)))
                                .child(app.store.t("Retry", "再試行")),
                        )
                        .child(hidden_songs_button(
                            "home-empty-hidden",
                            hidden_label,
                            radius_sm,
                            &palette,
                            glass,
                            cx,
                        )),
                ),
        );
    } else {
        let hero_track = current_track
            .cloned()
            .or_else(|| picks.clone().next().cloned())
            .or_else(|| {
                data.sections
                    .iter()
                    .find_map(|s| visibility.tracks(&s.items).next().cloned())
            });
        let transport = hero_transport(current_status);
        let available = app.content_width(window) - 48.0;
        let portrait = available < 374.0;
        let stack_picks = available < 470.0 + 16.0 + 380.0;
        let art_size = if available < 480.0 { 96.0 } else { 148.0 };

        let hero_left = div()
            .when(stack_picks, |el| el.flex_none().w_full())
            .when(!stack_picks, |el| el.flex_1().min_w_0())
            .p_5()
            .rounded(radius_lg)
            .border_1()
            .map(|card| match glass {
                Some(mode) => {
                    let dark_glass = mode == GlassMode::Dark;
                    let mut shadows = vec![
                        cast(luminous, 0.28, 22.0, 60.0, -20.0),
                        cast(
                            gpui::black(),
                            if dark_glass { 0.4 } else { 0.12 },
                            14.0,
                            34.0,
                            -14.0,
                        ),
                    ];
                    shadows.extend(glass_bevel(mode));
                    shadows.extend(glass_flare(mode, 1.0));
                    glass_plate(card, mode, &palette, Surface::Hero).shadow(shadows)
                }
                None => card.border_color(border_strong).bg(linear_gradient(
                    135.0,
                    linear_color_stop(ambient_primary.alpha(0.22), 0.0),
                    linear_color_stop(bg_elevated, 0.72),
                )),
            })
            .flex()
            .items_center()
            .when(portrait, |el| el.flex_col())
            .gap_5()
            .map(|card| {
                let Some(track) = hero_track else {
                    return card.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon(IconName::Music).size(px(16.0)).text_color(accent))
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child(app.store.t(
                                                "No recommended songs right now",
                                                "今表示できるおすすめ曲はありません",
                                            )),
                                    ),
                            )
                            .child(div().text_xs().text_color(fg_sec).child(app.store.t(
                                "Songs you've hidden stay out of Home. You can show them again from Settings.",
                                "非表示にした曲はホームに表示されません。設定から再表示できます。",
                            )))
                            .child(div().flex().pt_1().child(hidden_songs_button(
                                "home-hero-hidden",
                                hidden_label,
                                px(16.0),
                                &palette,
                                glass,
                                cx,
                            ))),
                    );
                };
                let art = sized_cover_url(&track.thumbnail_url, art_size, scale);
                let title = track.title.clone();
                let artist = track.artist.clone();
                let album = track.album.clone().unwrap_or_default();
                let play_t = track.clone();
                let queue_t = track;
                let elapsed = resume_time(
                    current_status,
                    app.store.playback.position_ms,
                    app.store.playback.duration_ms,
                );
                let (badge_text, play_label) = match current_status {
                    Some(PlaybackStatus::Playing) => (
                        app.store.t("Now playing", "再生中"),
                        app.store.t("Pause", "一時停止"),
                    ),
                    Some(PlaybackStatus::Paused) => (
                        app.store.t("Paused", "一時停止中"),
                        app.store.t("Resume", "再開"),
                    ),
                    Some(PlaybackStatus::Loading) => (
                        app.store.t("Loading", "読み込み中"),
                        app.store.t("Pause", "一時停止"),
                    ),
                    Some(PlaybackStatus::Stopped) if elapsed.is_some() => (
                        app.store.t("Continue listening", "前回の続き"),
                        app.store.t("Resume", "再開"),
                    ),
                    Some(PlaybackStatus::Stopped) => (
                        app.store.t("In queue", "再生待ち"),
                        app.store.t("Play", "再生"),
                    ),
                    Some(PlaybackStatus::Error(_)) => (
                        app.store.t("Playback failed", "再生できませんでした"),
                        app.store.t("Retry", "再試行"),
                    ),
                    None => (
                        app.store.t("Featured pick", "注目トラック"),
                        app.store.t("Play now", "今すぐ再生"),
                    ),
                };
                let (queue_icon, queue_label) = if transport.is_some() {
                    (IconName::ListMusic, app.store.t("Queue", "再生キュー"))
                } else {
                    (
                        IconName::ListPlus,
                        app.store.t("Add to queue", "キューに追加"),
                    )
                };
                let stage_label = app.store.t("Open Player", "プレイヤーへ");
                let (hero_shadows, art_border): (Vec<BoxShadow>, Hsla) = match glass {
                    Some(mode) => {
                        let dark_glass = mode == GlassMode::Dark;
                        (
                            vec![
                                cast(
                                    luminous,
                                    if dark_glass { 0.5 } else { 0.42 },
                                    16.0,
                                    38.0,
                                    -10.0,
                                ),
                                cast(
                                    gpui::black(),
                                    if dark_glass { 0.5 } else { 0.2 },
                                    6.0,
                                    16.0,
                                    -4.0,
                                ),
                            ],
                            glass::edge(mode).into(),
                        )
                    }
                    None => (
                        vec![
                            BoxShadow::new(
                                px(0.0),
                                px(18.0),
                                gpui::black().alpha(if dark { 0.30 } else { 0.132 }),
                            )
                            .blur_radius(px(44.0))
                            .spread_radius(px(-10.0)),
                            BoxShadow::new(
                                px(0.0),
                                px(4.0),
                                gpui::black().alpha(if dark { 0.21 } else { 0.084 }),
                            )
                            .blur_radius(px(12.0))
                            .spread_radius(px(-2.0)),
                        ],
                        luminous.opacity(0.28),
                    ),
                };
                let title_size = if art_size > 100.0 { 26.0 } else { 20.0 };

                card.when(glass.is_some(), |card| {
                    card.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius_lg)
                            .bg(linear_gradient(
                                120.0,
                                linear_color_stop(ambient_primary.alpha(0.18), 0.0),
                                linear_color_stop(ambient_primary.alpha(0.0), 0.75),
                            )),
                    )
                })
                .child(
                    div()
                        .size(px(art_size))
                        .flex_none()
                        .rounded(px(10.0))
                        .overflow_hidden()
                        .bg(bg_well)
                        .border_1()
                        .border_color(art_border)
                        .shadow(hero_shadows)
                        .flex()
                        .items_center()
                        .justify_center()
                        .map(|el| {
                            if let Some(url) = art {
                                el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                            } else {
                                el.child(crate::components::cover_flow::missing_cover(&queue_t.id))
                            }
                        })
                        .when_some(
                            cover_sparks::render(
                                &app.store,
                                cx.reduce_motion(),
                                &palette,
                                cover_sparks::Layout::Home,
                            ),
                            |art, particles| {
                                div()
                                    .relative()
                                    .size(px(art_size))
                                    .flex_none()
                                    .child(art)
                                    .child(particles)
                            },
                        ),
                )
                .child(
                    div()
                        .when(portrait, |el| el.w_full().flex_none())
                        .when(!portrait, |el| el.flex_1())
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(2.0))
                                        .rounded_full()
                                        .bg(accent.alpha(0.2))
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(accent)
                                        .when(glass.is_some(), |badge| {
                                            badge
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .px(px(10.0))
                                                .border_1()
                                                .border_color(accent.alpha(0.4))
                                                .child(
                                                    div()
                                                        .size(px(6.0))
                                                        .rounded_full()
                                                        .bg(accent)
                                                        .shadow(vec![cast(
                                                            accent, 0.9, 0.0, 8.0, 0.0,
                                                        )]),
                                                )
                                        })
                                        .child(badge_text),
                                )
                                .when_some(elapsed, |row, time| {
                                    row.child(
                                        div()
                                            .text_xs()
                                            .text_color(fg_sec)
                                            .when(glass.is_some(), |label| {
                                                label.font_features(super::stage::tabular_nums())
                                            })
                                            .child(time),
                                    )
                                })
                                .when_some(active_pill, |row, pill| {
                                    row.child(render_active_waveform_pill(
                                        "home-hero-wf-pill",
                                        "home-hero-sparkline",
                                        "home-hero-micro-bars",
                                        pill,
                                        &palette,
                                    ))
                                }),
                        )
                        .child(
                            div()
                                .map(|text| {
                                    if glass.is_some() {
                                        text.text_size(px(title_size))
                                            .line_height(px(title_size + 6.0))
                                    } else {
                                        text.text_lg()
                                    }
                                })
                                .font_weight(FontWeight::BOLD)
                                .text_color(fg)
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .map(|text| {
                                    if glass.is_some() {
                                        text.text_size(px(13.0)).line_height(px(18.0))
                                    } else {
                                        text.text_xs()
                                    }
                                })
                                .text_color(fg_sec)
                                .truncate()
                                .child(if album.is_empty() {
                                    artist
                                } else {
                                    format!("{artist} · {album}")
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .pt_1()
                                .child(
                                    div()
                                        .id("home-hero-play")
                                        .h(px(32.0))
                                        .px_3p5()
                                        .rounded_full()
                                        .bg(accent)
                                        .when(glass.is_some(), |button| {
                                            button.h(px(34.0)).px_4().shadow(vec![
                                                cast(accent, 0.5, 6.0, 18.0, -4.0),
                                                BoxShadow::new(
                                                    px(0.0),
                                                    px(1.0),
                                                    gpui::white().alpha(0.5),
                                                )
                                                .inset(),
                                            ])
                                        })
                                        .text_color(on_accent)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            if let Some(command) = transport {
                                                app.playback(command, cx);
                                            } else {
                                                play_track(app, play_t.clone(), cx);
                                            }
                                        }))
                                        .child(
                                            icon(if transport == Some(PlaybackCommand::Pause) {
                                                IconName::Pause
                                            } else {
                                                IconName::Play
                                            })
                                            .size(px(13.0)),
                                        )
                                        .child(play_label),
                                )
                                .child(
                                    div()
                                        .id("home-hero-queue")
                                        .h(px(32.0))
                                        .px_3()
                                        .rounded_full()
                                        .border_1()
                                        .map(|button| {
                                            plate(
                                                button,
                                                glass,
                                                &palette,
                                                Surface::Card,
                                                bg_panel,
                                                border,
                                            )
                                        })
                                        .text_color(fg)
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .cursor_pointer()
                                        .hover(move |s| match overlay {
                                            Some(frosted) => s.bg(frosted),
                                            None => s.bg(bg_hover),
                                        })
                                        .on_click(cx.listener(move |app, _, window, cx| {
                                            if transport.is_some() {
                                                app.dispatch(
                                                    ControlAction::Toggle(Overlay::Queue),
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                enqueue_track(app, queue_t.clone(), cx);
                                            }
                                        }))
                                        .child(icon(queue_icon).size(px(13.0)))
                                        .child(queue_label),
                                )
                                .child(
                                    div()
                                        .id("home-hero-stage")
                                        .h(px(32.0))
                                        .px_3()
                                        .rounded_full()
                                        .border_1()
                                        .map(|button| {
                                            plate(
                                                button,
                                                glass,
                                                &palette,
                                                Surface::Card,
                                                bg_panel.alpha(0.65),
                                                border,
                                            )
                                        })
                                        .text_color(fg_sec)
                                        .text_xs()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .cursor_pointer()
                                        .hover(move |s| match overlay {
                                            Some(frosted) => s.bg(frosted).text_color(fg),
                                            None => s.bg(bg_hover).text_color(fg),
                                        })
                                        .on_click(cx.listener(|app, _, window, cx| {
                                            app.dispatch(
                                                ControlAction::Music(MusicView::Stage),
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            icon(IconName::Mic).size(px(12.0)).text_color(accent2),
                                        )
                                        .child(stage_label),
                                ),
                        ),
                )
            });

        let qp_panel = div()
            .when(stack_picks, |el| el.w_full())
            .when(!stack_picks, |el| el.w(px(380.0)))
            .flex_none()
            .p_4()
            .rounded(radius_lg)
            .border_1()
            .map(|panel| match glass {
                Some(mode) => {
                    let mut shadows = vec![cast(
                        gpui::black(),
                        if mode == GlassMode::Dark { 0.34 } else { 0.1 },
                        12.0,
                        32.0,
                        -12.0,
                    )];
                    shadows.extend(glass_bevel(mode));
                    shadows.extend(glass_flare(mode, 0.8));
                    glass_plate(panel, mode, &palette, Surface::Card).shadow(shadows)
                }
                None => panel.bg(bg_elevated).border_color(border),
            })
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(icon(IconName::Zap).size(px(14.0)).text_color(accent))
                            .child(
                                div()
                                    .map(|text| {
                                        if glass.is_some() {
                                            text.text_size(px(15.0)).line_height(px(20.0))
                                        } else {
                                            text.text_sm()
                                        }
                                    })
                                    .font_weight(if glass.is_some() {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::SEMIBOLD
                                    })
                                    .text_color(fg)
                                    .child(app.store.t("Quick Picks", "クイックピック")),
                            ),
                    )
                    .child(div().text_xs().text_color(fg_muted).child(format!(
                        "{} {}",
                        pick_count,
                        app.store.t("tracks", "曲")
                    ))),
            )
            .children(picks.clone().take(4).enumerate().map(|(i, t)| {
                let row_pill = active_pill.filter(|_| current_id == Some(t.id.as_str()));
                render_quick_pick_row(
                    i,
                    t.clone(),
                    portrait,
                    row_pill,
                    scale,
                    &palette,
                    glass,
                    hide_label,
                    cx,
                )
            }));

        content = content.child(
            div()
                .flex()
                .when(stack_picks, |el| el.flex_col())
                .gap(px(16.0))
                .child(hero_left)
                .when(pick_count > 0, |row| row.child(qp_panel)),
        );

        // Remaining Quick Picks grid if more than 4
        if pick_count > 4 {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(app.store.t("More Quick Picks", "その他のクイックピック")),
                    )
                    .child(div().flex().flex_wrap().gap(px(16.0)).children(
                        picks.skip(4).take(12).enumerate().map(|(i, t)| {
                            let card_pill =
                                active_pill.filter(|_| current_id == Some(t.id.as_str()));
                            render_track_card(
                                format!("qp-{i}"),
                                t.clone(),
                                card_pill,
                                scale,
                                &palette,
                                glass,
                                hide_label,
                                cx,
                            )
                        }),
                    )),
            );
        }

        // Featured Playlists shelf
        if !data.featured_playlists.is_empty() {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(IconName::ListMusic).size(px(16.0)).text_color(accent))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(app.store.t("Featured Playlists", "注目プレイリスト")),
                            ),
                    )
                    .child(
                        div().flex().flex_wrap().gap(px(16.0)).children(
                            data.featured_playlists
                                .iter()
                                .take(10)
                                .enumerate()
                                .map(|(i, pl)| {
                                    render_playlist_card(i, pl.clone(), scale, &palette, glass, cx)
                                }),
                        ),
                    ),
            );
        }

        // Scrollable Music Home Sections
        for (sec_idx, section) in data.sections.iter().enumerate() {
            let count = visibility.count(&section.items);
            if count == 0 {
                continue;
            }
            content =
                content.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(section.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(fg_muted)
                                        .child(count.to_string()),
                                ),
                        )
                        .child(
                            div().flex().flex_wrap().gap(px(16.0)).children(
                                visibility.tracks(&section.items).take(12).enumerate().map(
                                    |(i, t)| {
                                        let card_pill = active_pill
                                            .filter(|_| current_id == Some(t.id.as_str()));
                                        render_track_card(
                                            format!("sec-{sec_idx}-{i}"),
                                            t.clone(),
                                            card_pill,
                                            scale,
                                            &palette,
                                            glass,
                                            hide_label,
                                            cx,
                                        )
                                    },
                                ),
                            ),
                        ),
                );
        }
    }

    // YouTube Home fallback shelf if available
    if let Some(yt) = yt_home
        && !yt.sections.is_empty()
    {
        for (s_idx, sec) in yt.sections.iter().take(2).enumerate() {
            if sec.items.is_empty() {
                continue;
            }
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(IconName::Monitor).size(px(15.0)).text_color(accent))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(sec.title.clone()),
                            ),
                    )
                    .child(div().flex().flex_wrap().gap(px(16.0)).children(
                        sec.items.iter().take(8).enumerate().map(|(i, vid)| {
                            let v_play = vid.clone();
                            let art = video_thumb_url(&vid.thumbnail_url, scale);
                            let w = palette.well;
                            let b = palette.border;
                            let a = palette.accent;
                            div()
                                .id(gpui::ElementId::Name(format!("home-yt-{s_idx}-{i}").into()))
                                .w(px(220.0))
                                .p(px(10.0))
                                .rounded(radius_lg)
                                .border_1()
                                .map(|card| match glass {
                                    Some(mode) => glass_plate(card, mode, &palette, Surface::Card)
                                        .hover(move |s| {
                                            s.border_color(accent.alpha(0.6))
                                                .shadow(glass_hover(mode, accent))
                                        }),
                                    None => {
                                        card.bg(bg_elevated).border_color(border).hover(move |s| {
                                            s.bg(card_hover_bg)
                                                .border_color(border_strong)
                                                .shadow(vec![card_hover_shadow(dark)])
                                        })
                                    }
                                })
                                .flex()
                                .flex_col()
                                .gap_2()
                                .cursor_pointer()
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    play_video(app, v_play.clone(), cx);
                                }))
                                .child(
                                    div()
                                        .w_full()
                                        .aspect_ratio(16.0 / 9.0)
                                        .rounded(px(r_thumb))
                                        .overflow_hidden()
                                        .bg(bg_well)
                                        .when_some(glass, |el, mode| {
                                            el.border_1()
                                                .border_color(glass::edge(mode))
                                                .shadow(jacket_shadow(mode))
                                        })
                                        .map(|el| {
                                            if let Some(url) = art {
                                                el.child(
                                                    img(url)
                                                        .size_full()
                                                        .object_fit(ObjectFit::Cover)
                                                        .with_loading(move || {
                                                            loading::thumb_placeholder(
                                                                w,
                                                                b,
                                                                a,
                                                                IconName::Clapperboard,
                                                            )
                                                        }),
                                                )
                                            } else {
                                                el
                                            }
                                        }),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .truncate()
                                        .child(vid.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(fg_muted)
                                        .truncate()
                                        .child(vid.channel.clone()),
                                )
                        }),
                    )),
            );
        }
    }

    content
}

#[cfg(test)]
mod tests {
    use super::*;
    use rytm_core::WsEvent;

    fn song(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Song {id}"),
            artist: "Artist".into(),
            ..Default::default()
        }
    }

    fn picks(ids: &[&str]) -> MusicHomeData {
        MusicHomeData {
            quick_picks: ids.iter().map(|id| song(id)).collect(),
            ..Default::default()
        }
    }

    fn quick_pick_ids(store: &AppStore) -> Option<Vec<&str>> {
        let home = store.home.as_ref()?;
        Some(
            store
                .home_visibility
                .tracks(&home.quick_picks)
                .map(|t| t.id.as_str())
                .collect(),
        )
    }

    fn visibility(id: &str, hidden: bool) -> WsEvent {
        WsEvent::RecommendationChanged {
            track: recommendations::hide_target(&song(id)).unwrap(),
            hidden,
        }
    }

    #[test]
    fn a_home_answer_older_than_a_hide_is_fetched_again_instead_of_bringing_the_song_back() {
        let (_runtime, mut store) = recommendations::test_store();
        store.home = Some(picks(&["a", "b"]));
        store.home_loading = true;
        let requested_at = store.recommendation_generation;
        store.apply_ws_event(visibility("a", true));

        assert!(finish_home(
            &mut store,
            requested_at,
            Ok(picks(&["a", "b"]))
        ));
        assert_eq!(quick_pick_ids(&store), Some(vec!["b"]));

        let current = store.recommendation_generation;
        assert!(!finish_home(&mut store, current, Ok(picks(&["b", "c"]))));
        assert_eq!(quick_pick_ids(&store), Some(vec!["b", "c"]));
        assert!(!store.home_loading);
    }

    #[test]
    fn a_home_answer_older_than_a_restore_is_fetched_again_so_the_song_returns() {
        let (_runtime, mut store) = recommendations::test_store();
        store.home = Some(picks(&["b"]));
        let requested_at = store.recommendation_generation;
        store.apply_ws_event(visibility("a", false));

        assert!(finish_home(&mut store, requested_at, Ok(picks(&["b"]))));
        assert!(store.home_visibility.refresh);
        assert_eq!(quick_pick_ids(&store), Some(vec!["b"]));
        let generation = store.recommendation_generation;
        assert!(!finish_home(&mut store, generation, Err("offline".into())));
        assert_eq!(quick_pick_ids(&store), Some(vec!["b"]));
        assert!(!store.home_visibility.refresh);
    }

    #[test]
    fn undo_recovers_the_original_order_without_fetching_or_changing_other_likes() {
        let (_runtime, mut store) = recommendations::test_store();
        store.home = Some(picks(&["a", "b", "c", "d", "b"]));
        store.apply_ws_event(visibility("b", true));
        store.apply_ws_event(visibility("c", true));
        store.home.as_mut().unwrap().quick_picks[3].is_liked = true;
        assert_eq!(quick_pick_ids(&store), Some(vec!["a", "d"]));
        store.apply_ws_event(visibility("b", false));
        assert_eq!(quick_pick_ids(&store), Some(vec!["a", "b", "d", "b"]));
        store.apply_ws_event(visibility("c", false));
        assert_eq!(quick_pick_ids(&store), Some(vec!["a", "b", "c", "d", "b"]));
        assert!(store.home.as_ref().unwrap().quick_picks[3].is_liked);
        assert!(!store.home_visibility.refresh);
    }

    #[test]
    fn a_failed_home_refresh_keeps_the_songs_on_screen_and_says_so() {
        let (_runtime, mut store) = recommendations::test_store();
        let generation = store.recommendation_generation;
        assert!(!finish_home(&mut store, generation, Err("offline".into())));
        assert_eq!(quick_pick_ids(&store), Some(vec![]));

        store.home = Some(picks(&["a"]));
        assert!(!finish_home(&mut store, generation, Err("offline".into())));
        assert_eq!(quick_pick_ids(&store), Some(vec!["a"]));
        assert!(store.toasts.iter().all(|toast| toast.level == "error"));
        assert_eq!(store.toasts.len(), 2);
    }

    #[test]
    fn quick_picks_hide_missing_metadata_without_leaving_separators() {
        assert_eq!(quick_pick_subtitle("夜明け", 0), "夜明け");
        assert_eq!(quick_pick_subtitle(" ", 135_000), "2:15");
        assert_eq!(quick_pick_subtitle("夜明け", 135_000), "夜明け · 2:15");
        assert_eq!(quick_pick_subtitle("", 0), "");
        assert_eq!(format_duration(0), "");
    }

    #[test]
    fn resume_time_is_only_shown_for_an_unfinished_current_song() {
        for status in [PlaybackStatus::Stopped, PlaybackStatus::Paused] {
            assert_eq!(resume_time(Some(&status), 0, 180_000), None);
            assert_eq!(resume_time(Some(&status), 180_000, 180_000), None);
            assert_eq!(
                resume_time(Some(&status), 65_000, 180_000).as_deref(),
                Some("1:05 / 3:00")
            );
            assert_eq!(
                resume_time(Some(&status), 65_000, 0).as_deref(),
                Some("1:05")
            );
        }
        assert_eq!(resume_time(None, 65_000, 180_000), None);
        assert_eq!(
            resume_time(Some(&PlaybackStatus::Playing), 65_000, 180_000),
            None
        );
    }

    #[test]
    fn home_controls_current_session_and_only_starts_featured_picks_from_scratch() {
        assert_eq!(hero_transport(None), None);
        for status in [PlaybackStatus::Playing, PlaybackStatus::Loading] {
            assert_eq!(hero_transport(Some(&status)), Some(PlaybackCommand::Pause));
        }
        for status in [
            PlaybackStatus::Paused,
            PlaybackStatus::Stopped,
            PlaybackStatus::Error("retry".into()),
        ] {
            assert_eq!(hero_transport(Some(&status)), Some(PlaybackCommand::Play));
        }
    }
}
