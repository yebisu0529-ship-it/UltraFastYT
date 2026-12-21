use std::rc::Rc;

use gpui::{
    AnyElement, BoxShadow, Context, Div, ElementId, FontWeight, Hsla, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, Rgba, SharedString, Stateful,
    StatefulInteractiveElement, Styled, StyledImage, WeakEntity, Window, div, img,
    linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::tooltip::Tooltip;
use rytm_core::{
    AppAxis, GlassMode, MusicHomeData, MusicShelfPlaylist, QueueState, Track, VideoItem,
};
use rytm_server::{BackendResult, EnqueueRequest, PlayRequest, RytmBackend};

use crate::{
    app::{ControlAction, Overlay, UltraFastApp},
    components::{
        SHORTCUT_CONTEXT,
        cover_flow::missing_cover,
        cover_sparks, loading,
        names::{album_name, artist_names},
        track_menu::{TrackMenuExt as _, TrackPlace},
    },
    glass::{
        self, Surface, cast, glass_bevel, glass_flare, glass_hover, glass_mode, glass_plate,
        jacket_shadow, plate,
    },
    http_client::{sized_cover_url, video_thumb_url},
    i18n::{Locale, tr_pair},
    icons::{IconName, icon},
    navigation,
    state::{AppStore, MusicView, YtView},
    theme::{RytmThemePalette, mix_accent, selected_fill},
};

use super::{
    library::{
        ActiveTrackPill, render_active_waveform_pill, resolve_active_track_pill, toggle_like,
    },
    recommendations,
};

pub(crate) mod first_run;
mod layout;
mod offscreen;
pub(crate) mod queueing;
pub(in crate::views) mod session;
mod shelves;

use layout::HomeLayout;
use queueing::QueueAction;
use session::{Lineup, Session, Standing};

const CARD_PADDING: f32 = 10.0;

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

/// Joins what is known about a song with " · " and leaves out what is not.
fn song_line(parts: &[&str]) -> String {
    let known: Vec<_> = parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect();
    known.join(" · ")
}

/// How a Home request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fetched {
    /// A song was hidden or shown again while the request was in flight. The answer may predate
    /// that change, so Home has to be asked again.
    Outdated,
    Fresh,
    /// What was on screen stays there.
    Failed,
}

/// `failed` remembers, while Home stays on screen, that the last request failed.
fn fetch_home(app: &mut UltraFastApp, failed: WeakEntity<bool>, cx: &mut Context<UltraFastApp>) {
    if app.store.home_loading {
        return;
    }
    app.store.home_loading = true;
    let requested_at = app.store.recommendation_generation;
    app.run_backend(
        |backend| async move { Ok(backend.music_home().await.map_err(|e| e.to_string())) },
        move |app, outcome, cx| match finish_home(&mut app.store, requested_at, outcome) {
            Fetched::Outdated => fetch_home(app, failed, cx),
            fetched => {
                let _ = failed.update(cx, |failed, _| *failed = fetched == Fetched::Failed);
                fetch_personal(app, cx);
            }
        },
        cx,
    );
}

/// Asks for the shelves built from what was heard on this device. Home is already on screen and
/// does without them when they fail.
fn fetch_personal(app: &UltraFastApp, cx: &mut Context<UltraFastApp>) {
    let requested_at = app.store.recommendation_generation;
    let job = app
        .store
        .spawn_backend(|backend| async move { backend.music_home_personal().await });
    cx.spawn(async move |view, cx| {
        let shelves = match job.await {
            Ok(Ok(shelves)) => shelves,
            Ok(Err(error)) => return tracing::debug!(%error, "no personal shelves"),
            Err(error) => return tracing::debug!(%error, "no personal shelves"),
        };
        let _ = view.update(cx, |app, cx| {
            if app.store.recommendation_generation == requested_at {
                app.store.home_personal_next = Some(shelves);
                cx.notify();
            } else {
                fetch_personal(app, cx);
            }
        });
    })
    .detach();
}

fn finish_home(
    store: &mut AppStore,
    requested_at: u64,
    outcome: Result<MusicHomeData, String>,
) -> Fetched {
    store.home_loading = false;
    if store.recommendation_generation != requested_at {
        return Fetched::Outdated;
    }
    store.home_visibility.refresh = false;
    match outcome {
        Ok(data) => {
            shelves::take_feed(store, data);
            Fetched::Fresh
        }
        Err(_) => {
            store.home.get_or_insert_with(MusicHomeData::default);
            let message = store.t(
                "Couldn't refresh Home. Try again later.",
                "ホームを更新できませんでした。時間をおいてもう一度お試しください。",
            );
            store.toast("error", message);
            Fetched::Failed
        }
    }
}

/// A click on a song. The loaded song continues or pauses. Any other song starts now.
pub(super) fn activate(app: &UltraFastApp, track: &Track, cx: &mut Context<UltraFastApp>) {
    match session::click_command(&app.store.playback, &track.id) {
        Some(command) => app.playback(command, cx),
        None => play_track(app, track.clone(), cx),
    }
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

pub(super) fn queue_track(
    app: &UltraFastApp,
    track: Track,
    action: QueueAction,
    cx: &mut Context<UltraFastApp>,
) {
    let title = track.title.clone();
    app.run_backend(
        move |backend| async move { action.send(&*backend, track).await },
        move |app, queue, _| queueing::confirm(&mut app.store, action, queue, &title),
        cx,
    );
}

/// Loads a playlist and plays it, unless the listener picked something else after `pick`.
async fn start_playlist(
    backend: &dyn RytmBackend,
    id: String,
    pick: u64,
) -> BackendResult<Option<QueueState>> {
    let playlist = backend.music_playlist(id).await?;
    if playlist.tracks.is_empty() {
        return Ok(None);
    }
    let queue = backend
        .enqueue(EnqueueRequest {
            tracks: playlist.tracks,
            play_now: Some(true),
            pick: Some(pick),
            ..Default::default()
        })
        .await?;
    Ok(Some(queue))
}

fn play_playlist(app: &UltraFastApp, playlist_id: String, cx: &mut Context<UltraFastApp>) {
    let pick = app.store.server_state.backend.begin_pick();
    app.run_backend(
        move |backend| async move { start_playlist(&*backend, playlist_id, pick).await },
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

/// What every recommended song is drawn with.
#[derive(Clone, Copy)]
pub(super) struct SongStyle<'a> {
    pub palette: &'a RytmThemePalette,
    pub glass: Option<GlassMode>,
    pub scale: f32,
    pub locale: Locale,
    pub hide_label: &'static str,
}

/// How a song stands with the player, with its live meter while it plays.
#[derive(Clone, Copy)]
struct SongState {
    standing: Standing,
    pill: Option<ActiveTrackPill>,
}

/// Fills a cover frame so it is never left empty: a quiet glyph while the picture is on its way,
/// the picture once it is there, and the song's own sleeve when there is none to show.
fn cover(
    frame: Div,
    picture: Option<String>,
    sleeve: &str,
    glyph: IconName,
    glyph_size: f32,
    tone: Rgba,
) -> Div {
    let Some(url) = picture else {
        return frame.child(missing_cover(sleeve));
    };
    let sleeve = sleeve.to_owned();
    frame
        .child(
            icon(glyph)
                .size(px(glyph_size))
                .text_color(tone.alpha(0.55)),
        )
        .child(
            img(url)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Cover)
                .with_fallback(move || missing_cover(&sleeve)),
        )
}

/// A small icon button on a song. It names itself, and its click stays off the song behind it.
fn song_action(
    id: impl Into<ElementId>,
    glyph: IconName,
    label: &'static str,
    side: f32,
    cx: &Context<UltraFastApp>,
    act: impl Fn(&mut UltraFastApp, &mut Context<UltraFastApp>) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(side))
        .flex_none()
        .rounded(px((side * 0.2).round()))
        .flex()
        .items_center()
        .justify_center()
        .role(gpui::accesskit::Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |app, _, _, cx| {
            cx.stop_propagation();
            act(app, cx);
        }))
        .child(icon(glyph).size(px(side * 0.5)))
}

fn like_label(locale: Locale, liked: bool) -> &'static str {
    if liked {
        tr_pair(locale, "Remove like", "高評価を取り消す")
    } else {
        tr_pair(locale, "Like", "高評価")
    }
}

/// The small buttons of a recommended song. Every page keeps their order: play next, add to the
/// end of the queue, like, hide.
pub(super) fn song_actions(
    page: &'static str,
    idx: usize,
    track: &Rc<Track>,
    style: SongStyle<'_>,
    cx: &Context<UltraFastApp>,
) -> Div {
    let palette = style.palette;
    let accent = rgb(palette.accent);
    let fg = rgb(palette.foreground);
    let fg_muted = rgb(palette.muted_text);
    let bg_well = rgb(palette.well);
    let chip_hover = style.glass.map_or(bg_well, |_| bg_well.alpha(0.6));
    let id = |name: &str| ElementId::Name(format!("{page}-{name}-{idx}").into());
    let queue_chip = |name: &str, action: QueueAction| {
        let track = track.clone();
        song_action(
            id(name),
            action.glyph(),
            action.label(style.locale),
            24.0,
            cx,
            move |app, cx| queue_track(app, (*track).clone(), action, cx),
        )
        .text_color(fg_muted)
        .hover(move |s| s.bg(chip_hover).text_color(fg))
    };
    let like_chip = {
        let liked = track.is_liked;
        let track = track.clone();
        song_action(
            id("like"),
            IconName::Heart,
            like_label(style.locale, liked),
            24.0,
            cx,
            move |app, cx| toggle_like(app, (*track).clone(), cx),
        )
        .text_color(if liked { accent } else { fg_muted })
        .hover(move |s| s.bg(chip_hover).text_color(accent))
    };
    div()
        .flex()
        .items_center()
        .child(queue_chip("next", QueueAction::PlayNext))
        .child(queue_chip("queue", QueueAction::AddToEnd))
        .child(like_chip)
        .children(
            recommendations::hide_button(id("hide"), track, style.hide_label, 12.0, cx).map(
                |hide| {
                    hide.size(px(24.0))
                        .rounded(px(5.0))
                        .text_color(fg_muted)
                        .hover(move |s| s.bg(chip_hover).text_color(fg))
                },
            ),
        )
}

/// Lays a song's buttons over its text instead of beside it, so the title keeps the whole width
/// until the pointer asks for them. The caller places the result.
pub(super) fn over_the_text(actions: Div, group: &'static str, style: SongStyle<'_>) -> Div {
    div()
        .absolute()
        .flex()
        .items_center()
        .opacity(0.0)
        .group_hover(group, |s| s.opacity(1.0))
        .child(actions.gap_0p5().p(px(2.0)).rounded(px(7.0)).map(|bar| {
            match style.glass {
                Some(mode) => bar
                    .border_1()
                    .border_color(glass::edge(mode))
                    .bg(glass::surface(style.palette, mode, Surface::Overlay)),
                None => bar.bg(rgb(style.palette.hover)),
            }
        }))
}

/// What the line under a song's title says.
#[derive(Debug, PartialEq, Eq)]
enum Fact {
    Artist,
    /// What the player will do with the song.
    Status(&'static str),
    Length(String),
}

/// The facts known about a song, in the order they are read.
fn song_facts(track: &Track, status: Option<&'static str>, with_length: bool) -> Vec<Fact> {
    let artist = (!track.artist.trim().is_empty()).then_some(Fact::Artist);
    let length = Some(format_duration(track.duration_ms)).filter(|l| with_length && !l.is_empty());
    let facts = [artist, status.map(Fact::Status), length.map(Fact::Length)];
    facts.into_iter().flatten().collect()
}

/// The line under a song's title. Every artist is a door to their page. A narrow line cuts the
/// status, and the artist only where the line itself ends.
fn song_meta(
    id: impl Into<ElementId>,
    track: &Track,
    status: Option<&'static str>,
    with_length: bool,
    strong: Rgba,
    quiet: Rgba,
    cx: &Context<UltraFastApp>,
) -> Div {
    let id = id.into();
    let facts = song_facts(track, status, with_length).into_iter();
    div()
        .flex()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(12.0))
        .line_height(px(16.0))
        .text_color(quiet)
        .children(facts.enumerate().flat_map(|(index, fact)| {
            let separator = (index > 0).then(|| div().flex_none().child(" · "));
            let fact = match fact {
                Fact::Artist => {
                    div()
                        .flex_none()
                        .max_w_full()
                        .child(artist_names(id.clone(), track, cx))
                }
                Fact::Status(status) => div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(strong)
                    .child(status),
                Fact::Length(length) => div().flex_none().child(length),
            };
            separator.into_iter().chain([fact])
        }))
}

/// What the large card at the top of Home is about.
#[derive(Debug, PartialEq)]
enum HeroCard<'a> {
    Song(&'a Track),
    /// The listener hid every song that was here, so the card says how to get them back.
    SongsHidden,
    /// There is nothing to say, so there is no card and the shelves move up.
    Absent,
}

impl<'a> HeroCard<'a> {
    fn of(store: &'a AppStore) -> Self {
        let feed = store.home.as_ref();
        let shelves = store
            .home_personal
            .iter()
            .chain(feed.iter().flat_map(|home| &home.sections));
        let mut lists = feed
            .iter()
            .map(|home| &home.quick_picks)
            .chain(shelves.map(|shelf| &shelf.items));
        let mut visible = lists
            .clone()
            .flat_map(|songs| store.home_visibility.tracks(songs));
        let loaded = store.playback.current_track.as_ref();
        match loaded.or_else(|| visible.next()) {
            Some(track) => Self::Song(track),
            None if lists.any(|songs| !songs.is_empty()) => Self::SongsHidden,
            None => Self::Absent,
        }
    }
}

fn render_quick_pick_row(
    idx: usize,
    track: Track,
    state: SongState,
    portrait: bool,
    style: SongStyle<'_>,
    app: &UltraFastApp,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
    let SongStyle {
        palette,
        glass,
        scale,
        locale,
        ..
    } = style;
    let session = state.standing.session();
    let is_current = session.is_some();
    let accent = rgb(palette.accent);
    let bg_panel = rgb(palette.panel);
    let bg_well = rgb(palette.well);
    let bg_hover = rgb(palette.hover);
    let border = rgb(palette.border);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let (_, r_thumb) = card_radii(palette);

    let art = sized_cover_url(&track.thumbnail_url, 40.0, scale);
    let title = track.title.clone();
    let meta = song_meta(
        ("home-qp-artist", idx),
        &track,
        state.standing.mark(locale),
        true,
        fg_sec,
        fg_muted,
        cx,
    );
    let track = Rc::new(track);

    let actions = song_actions("home-qp", idx, &track, style, cx);
    let actions = if portrait {
        actions.absolute().right(px(8.0)).bottom(px(4.0)).gap_2()
    } else {
        over_the_text(actions, "home-qp-row", style)
            .top_0()
            .bottom_0()
            .right(px(6.0))
    };

    let t_play = track.clone();
    div()
        .id(("home-qp-row", idx))
        .key_context(SHORTCUT_CONTEXT)
        .group("home-qp-row")
        .relative()
        .w_full()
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
        .on_click(cx.listener(move |app, _, _, cx| activate(app, &t_play, cx)))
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
            cover(
                div()
                    .relative()
                    .size(px(40.0))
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
                    }),
                art,
                &track.id,
                IconName::Music,
                15.0,
                fg_muted,
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::black().alpha(0.45))
                    .text_color(gpui::white())
                    .opacity(0.0)
                    .group_hover("home-qp-row", |s| s.opacity(1.0))
                    .child(icon(session::press_glyph(session)).size(px(14.0))),
            ),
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
                .child(meta),
        )
        .when_some(state.pill, |row, pill| {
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
        .child(actions)
        .track_menu(&track, TrackPlace::Recommendation, app, cx)
}

fn render_track_card(
    key: String,
    track: Track,
    state: SongState,
    width: f32,
    style: SongStyle<'_>,
    app: &UltraFastApp,
    cx: &mut Context<UltraFastApp>,
) -> AnyElement {
    let SongStyle {
        palette,
        glass,
        scale,
        locale,
        hide_label,
    } = style;
    let session = state.standing.session();
    let is_current = session.is_some();
    let accent = rgb(palette.accent);
    let on_accent = rgb(palette.on_accent);
    let bg_elevated = rgb(palette.elevated);
    let card_hover_bg = rgb(mix_accent(palette.elevated, palette.hover, 0.5));
    let bg_well = rgb(palette.well);
    let border = rgb(palette.border);
    let border_strong = rgb(palette.border_strong);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);
    let (r_card, r_thumb) = card_radii(palette);
    let dark = palette.dark;

    let art = sized_cover_url(&track.thumbnail_url, width - 2.0 * CARD_PADDING, scale);
    let liked = track.is_liked;
    let title = track.title.clone();
    let meta = song_meta(
        ElementId::Name(format!("hc-artist-{key}").into()),
        &track,
        state.standing.mark(locale),
        false,
        fg_sec,
        fg_muted,
        cx,
    );
    let dur = format_duration(track.duration_ms);
    let hide = recommendations::hide_button(
        ElementId::Name(format!("hc-hide-{key}").into()),
        &track,
        hide_label,
        12.0,
        cx,
    );
    let track = Rc::new(track);

    let queue_chip = |name: &'static str, action: QueueAction| {
        let track = track.clone();
        song_action(
            ElementId::Name(format!("{name}-{key}").into()),
            action.glyph(),
            action.label(locale),
            22.0,
            cx,
            move |app, cx| queue_track(app, (*track).clone(), action, cx),
        )
        .text_color(fg_muted)
        .opacity(0.0)
        .group_hover("home-track-card", |s| s.opacity(1.0))
        .hover(move |s| s.text_color(fg))
    };
    let like_chip = {
        let track = track.clone();
        song_action(
            ElementId::Name(format!("hc-like-{key}").into()),
            IconName::Heart,
            like_label(locale, liked),
            22.0,
            cx,
            move |app, cx| toggle_like(app, (*track).clone(), cx),
        )
        .text_color(if liked { accent } else { fg_muted })
        .opacity(if liked { 1.0 } else { 0.0 })
        .group_hover("home-track-card", |s| s.opacity(1.0))
        .hover(move |s| s.text_color(accent))
    };
    let disc = div()
        .absolute()
        .bottom_2()
        .right_2()
        .size(px(36.0))
        .rounded_full()
        .bg(accent)
        .text_color(on_accent)
        .shadow(vec![play_disc_shadow()])
        .flex()
        .items_center()
        .justify_center();
    let disc = match session {
        Some(Session::Playing) => disc.child(three_bar_level_glyph(on_accent.into())),
        // The loaded song keeps its control in view, so it is found again among the others.
        Some(_) => disc.child(icon(session::press_glyph(session)).size(px(14.0))),
        None => disc
            .opacity(0.0)
            .group_hover("home-track-card", |s| s.opacity(1.0))
            .child(icon(IconName::Play).size(px(14.0))),
    };

    let t_play = track.clone();
    div()
        .id(ElementId::Name(format!("home-card-{key}").into()))
        .key_context(SHORTCUT_CONTEXT)
        .group("home-track-card")
        .w(px(width))
        .p(px(CARD_PADDING))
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
        .on_click(cx.listener(move |app, _, _, cx| activate(app, &t_play, cx)))
        .child(
            cover(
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
                    }),
                art,
                &track.id,
                IconName::Disc3,
                28.0,
                fg_muted,
            )
            .child(disc)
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
                .child(meta),
        )
        .child(
            div()
                .h(px(24.0))
                .flex()
                .items_center()
                .justify_between()
                .child(if let Some(pill) = state.pill {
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
                        .child(queue_chip("hc-next", QueueAction::PlayNext))
                        .child(queue_chip("hc-q", QueueAction::AddToEnd))
                        .child(like_chip),
                ),
        )
        .track_menu(&track, TrackPlace::Recommendation, app, cx)
}

/// A titled row of song cards. `key` keeps the elements of one shelf apart from the others.
struct SongShelf<'a> {
    key: String,
    title: SharedString,
    songs: Vec<&'a Track>,
}

impl SongShelf<'_> {
    fn render(
        self,
        page: &HomeLayout,
        song_state: &impl Fn(&Track) -> SongState,
        style: SongStyle<'_>,
        app: &UltraFastApp,
        window: &mut Window,
        cx: &mut Context<UltraFastApp>,
    ) -> Option<Div> {
        let shown = page.shelf_len(self.songs.len());
        if shown == 0 {
            return None;
        }
        let id = ElementId::Name(format!("home-shelf-{}", self.key).into());
        Some(offscreen::shelf(id, page.shape(shown), window, cx, |cx| {
            let cards: Vec<_> = self.songs[..shown]
                .iter()
                .enumerate()
                .map(|(i, &track)| {
                    render_track_card(
                        format!("{}-{i}", self.key),
                        track.clone(),
                        song_state(track),
                        page.card_width,
                        style,
                        app,
                        cx,
                    )
                })
                .collect();
            shelf(shelf_heading(self.title, None, style.palette), cards)
        }))
    }
}

fn shelf(heading: Div, cards: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div().flex().flex_col().gap(px(12.0)).child(heading).child(
        div()
            .flex()
            .flex_wrap()
            .gap(px(layout::GAP))
            .children(cards),
    )
}

/// YouTube Music lists albums among its featured playlists.
fn is_album(id: &str) -> bool {
    id.starts_with("MPREb_")
}

fn render_playlist_card(
    idx: usize,
    pl: MusicShelfPlaylist,
    width: f32,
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

    let art = sized_cover_url(&pl.thumbnail_url, width - 2.0 * CARD_PADDING, scale);
    let (id, title) = (pl.id.clone(), pl.title.clone());

    div()
        .id(("home-pl-card", idx))
        .key_context(SHORTCUT_CONTEXT)
        .w(px(width))
        .p(px(CARD_PADDING))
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
        .on_click(cx.listener(move |app, _, window, cx| {
            if is_album(&id) {
                navigation::open_album(app, id.clone(), title.clone(), window, cx);
            } else {
                play_playlist(app, id.clone(), cx);
            }
        }))
        .child(cover(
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
                }),
            art,
            &pl.id,
            IconName::ListMusic,
            26.0,
            fg_muted,
        ))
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

fn shelf_heading(
    title: impl Into<SharedString>,
    glyph: Option<IconName>,
    palette: &RytmThemePalette,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .when_some(glyph, |heading, glyph| {
            heading.child(icon(glyph).size(px(16.0)).text_color(rgb(palette.accent)))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_base()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.foreground))
                .child(title.into()),
        )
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
    let load_failed = window.use_keyed_state("home-load-failed", cx, |_, _| false);
    if (app.store.home.is_none() || app.store.home_visibility.refresh) && !app.store.home_loading {
        fetch_home(app, load_failed.downgrade(), cx);
    }
    let failed = *load_failed.read(cx);
    let retry = load_failed.downgrade();
    let scroll = crate::navigation::page_scroll(app);
    // They push the feed down, so they wait while the listener is further down the page.
    if scroll.offset().y > px(-1.0)
        && let Some(personal) = app.store.home_personal_next.take()
    {
        shelves::take_personal(&mut app.store, personal);
    }
    first_run::follow_output(app, window, cx);

    let app = &*app;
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

    let locale = app.store.locale;
    let hidden_label = app.store.t("Hidden songs", "非表示にした曲");
    let loading = app.store.home_loading;
    let home = app.store.home.as_ref();
    let yt_home = app.store.yt_home.as_ref();
    let current_track = app.store.playback.current_track.as_ref();
    let lineup = Lineup::of(&app.store.playback);
    let session = lineup.session();
    let active_pill = current_track
        .filter(|_| session == Some(Session::Playing))
        .map(|t| resolve_active_track_pill(t.id.as_str(), t.duration_ms, app, cx.reduce_motion()));
    let song_style = SongStyle {
        palette: &palette,
        glass,
        scale,
        locale,
        hide_label: recommendations::hide_label(&app.store),
    };
    let song_state = |track: &Track| {
        let standing = lineup.standing(&track.id);
        SongState {
            standing,
            pill: active_pill.filter(|_| standing == Standing::Current(Session::Playing)),
        }
    };

    let empty = MusicHomeData::default();
    let data = home.unwrap_or(&empty);
    let visibility = &app.store.home_visibility;
    let picks = visibility.tracks(&data.quick_picks);
    let pick_count = visibility.count(&data.quick_picks);
    let page = HomeLayout::new(app.content_width(window), pick_count);
    let about = HeroCard::of(&app.store);
    let nothing_to_show = data.featured_playlists.is_empty() && !matches!(about, HeroCard::Song(_));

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
                            "{}  {}",
                            app.store.t("Up next", "次の曲"),
                            song_line(&[&next.title, &next.artist])
                        )))
                    },
                )
                // With nothing on screen, the empty state says it instead.
                .when(failed && !loading && !nothing_to_show, |header| {
                    header.child(div().text_xs().text_color(fg_sec).child(app.store.t(
                        "Couldn't load new recommendations. Check your connection, then choose Retry.",
                        "新しいおすすめを取得できませんでした。接続を確認して「再試行」を押してください。",
                    )))
                }),
        )
        .child(
            div()
                .id("home-refresh-btn")
                .key_context(SHORTCUT_CONTEXT)
                .flex_none()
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
                .map(|button| {
                    if loading {
                        button.opacity(0.6)
                    } else {
                        button.cursor_pointer().hover(move |s| match overlay {
                            Some(frosted) => s.bg(frosted).text_color(fg),
                            None => s.bg(bg_hover).text_color(fg),
                        })
                    }
                })
                .on_click(cx.listener({
                    let retry = retry.clone();
                    move |app, _, _, cx| {
                        if !app.store.home_loading {
                            fetch_home(app, retry.clone(), cx);
                            cx.notify();
                        }
                    }
                }))
                .child(icon(IconName::RefreshCw).size(px(13.0)))
                .child(if loading {
                    app.store.t("Refreshing…", "更新中…")
                } else if failed {
                    app.store.t("Retry", "再試行")
                } else {
                    app.store.t("Refresh", "更新")
                }),
        );

    let mut content = div()
        .id("home-scroll")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .p(px(page.padding))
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
                ("Picking songs for today…", "今日の曲を選んでいます…"),
                ("Almost ready to play", "もうすぐ表示します…"),
            ],
        );
        let skeleton_bento =
            div()
                .flex()
                .flex_col()
                .gap(px(28.0))
                .child(loading::music_loading_card(
                    phase,
                    &palette,
                    app.store.t("Loading Home", "ホームを読み込んでいます"),
                    sub,
                ))
                .child(
                    div()
                        .w_full()
                        .p_4()
                        .rounded(radius_lg)
                        .border_1()
                        .map(|panel| {
                            plate(panel, glass, &palette, Surface::Card, bg_elevated, border)
                        })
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
                .child(div().flex().flex_wrap().gap(px(16.0)).children(
                    (0..page.card_columns).map(|_| {
                        div()
                            .w(px(page.card_width))
                            .p(px(CARD_PADDING))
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
                                page.card_width - 2.0 * CARD_PADDING,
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
                    }),
                ));
        return content.child(skeleton_bento);
    }

    if nothing_to_show {
        // A failed request and a Home with nothing to recommend are told apart, so the listener
        // is not sent to look for hidden songs when the connection is the problem.
        let (glyph, headline, hint) = if failed {
            (
                IconName::CloudOff,
                app.store.t(
                    "Couldn't load recommendations",
                    "おすすめを取得できませんでした",
                ),
                Some(app.store.t(
                    "Check your connection and try again.",
                    "接続を確認して、もう一度お試しください。",
                )),
            )
        } else {
            (
                IconName::Music,
                app.store.t(
                    "No recommendations to show",
                    "表示できるおすすめがありません",
                ),
                None,
            )
        };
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
                .child(icon(glyph).size(px(28.0)).text_color(accent))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .text_center()
                        .child(headline),
                )
                .when_some(hint, |panel, hint| {
                    panel.child(div().text_xs().text_color(fg_sec).text_center().child(hint))
                })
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
                                .flex_none()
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
                                .map(|button| {
                                    if loading {
                                        button.opacity(0.6)
                                    } else {
                                        button.cursor_pointer().hover(|s| s.opacity(0.9))
                                    }
                                })
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    fetch_home(app, retry.clone(), cx);
                                    cx.notify();
                                }))
                                .child(icon(IconName::RefreshCw).size(px(13.0)))
                                .child(if loading {
                                    app.store.t("Refreshing…", "更新中…")
                                } else {
                                    app.store.t("Retry", "再試行")
                                }),
                        )
                        .when(!failed || about == HeroCard::SongsHidden, |actions| {
                            actions.child(hidden_songs_button(
                                "home-empty-hidden",
                                hidden_label,
                                radius_sm,
                                &palette,
                                glass,
                                cx,
                            ))
                        }),
                ),
        );
    } else {
        let hero_track = match about {
            HeroCard::Song(track) => Some(track.clone()),
            HeroCard::SongsHidden | HeroCard::Absent => None,
        };
        let hero_menu = hero_track.clone();
        let portrait = page.portrait;
        let stack_picks = page.stack_picks;
        let art_size = page.cover;

        let hero_card = div()
            .size_full()
            .p(px(layout::HERO_PADDING))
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
            .gap(px(layout::HERO_GAP))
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
                let credited = !track.artist.trim().is_empty();
                let album = album_name("home-hero-album", &track, cx);
                let credit = div()
                    .flex()
                    .min_w_0()
                    .when(credited, |line| {
                        line.child(artist_names("home-hero-artist", &track, cx))
                    })
                    .when(credited && album.is_some(), |line| {
                        line.child(div().flex_none().child(" · "))
                    })
                    .children(album);
                let play_t = track.clone();
                let queue_t = track;
                let badge_text = session.map_or(
                    app.store.t("Featured pick", "注目トラック"),
                    |session| session.label(locale),
                );
                let play_label = session::main_action(session, locale);
                let elapsed =
                    session.and_then(|session| session.progress(app.store.playback.duration_ms));
                let (queue_icon, queue_label) = if session.is_some() {
                    (IconName::ListMusic, app.store.t("Queue", "再生キュー"))
                } else {
                    (
                        QueueAction::AddToEnd.glyph(),
                        QueueAction::AddToEnd.label(locale),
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
                    cover(
                        div()
                            .relative()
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
                            .justify_center(),
                        art,
                        &queue_t.id,
                        IconName::Music,
                        28.0,
                        fg_muted,
                    )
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
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex_none()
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
                                            .flex_none()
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
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    // Two lines, so a long title is not cut to its first words.
                                    div()
                                        .text_size(px(page.title_size))
                                        .line_height(px(page.title_size + 6.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(fg)
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .line_clamp(2)
                                        .child(title),
                                )
                                .child(
                                    credit
                                        .text_size(px(13.0))
                                        .line_height(px(18.0))
                                        .text_color(fg_sec),
                                ),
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
                                        .flex_none()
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
                                            activate(app, &play_t, cx);
                                        }))
                                        .child(
                                            icon(session::press_glyph(session)).size(px(13.0)),
                                        )
                                        .child(play_label),
                                )
                                .child(
                                    div()
                                        .id("home-hero-queue")
                                        .flex_none()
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
                                            if session.is_some() {
                                                app.dispatch(
                                                    ControlAction::Toggle(Overlay::Queue),
                                                    window,
                                                    cx,
                                                );
                                            } else {
                                                queue_track(
                                                    app,
                                                    queue_t.clone(),
                                                    QueueAction::AddToEnd,
                                                    cx,
                                                );
                                            }
                                        }))
                                        .child(icon(queue_icon).size(px(13.0)))
                                        .child(queue_label),
                                )
                                // With nothing loaded, the player has nothing to show yet.
                                .when(session.is_some(), |actions| {
                                    actions.child(
                                        div()
                                            .id("home-hero-stage")
                                            .flex_none()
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
                                                icon(IconName::Mic)
                                                    .size(px(12.0))
                                                    .text_color(accent2),
                                            )
                                            .child(stage_label),
                                    )
                                }),
                        ),
                )
            });

        let hero_card = match hero_menu {
            Some(track) => {
                let place = if session.is_some() {
                    TrackPlace::List
                } else {
                    TrackPlace::Recommendation
                };
                hero_card.track_menu(&track, place, app, cx)
            }
            None => hero_card.into_any_element(),
        };
        let hero = div()
            .map(|slot| match page.hero_width {
                Some(width) => slot.flex_none().w(px(width)),
                None if stack_picks => slot.flex_none().w_full(),
                None => slot.flex_1().min_w_0(),
            })
            .child(hero_card);

        let in_panel = page.pick_columns * layout::PICKS_PER_COLUMN;
        let beside_hero: Vec<_> = picks.clone().take(in_panel).collect();
        let pick_columns: Vec<_> = beside_hero
            .chunks(layout::PICKS_PER_COLUMN)
            .enumerate()
            .map(|(column, songs)| {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(layout::PICKS_GAP))
                    .children(songs.iter().enumerate().map(|(row, &track)| {
                        render_quick_pick_row(
                            column * layout::PICKS_PER_COLUMN + row,
                            track.clone(),
                            song_state(track),
                            portrait,
                            song_style,
                            app,
                            cx,
                        )
                    }))
            })
            .collect();
        let qp_panel = div()
            .map(|panel| {
                if stack_picks {
                    panel.w_full().flex_none()
                } else if page.hero_width.is_some() {
                    panel.flex_1().min_w_0()
                } else {
                    panel.w(px(layout::PICKS_WIDTH)).flex_none()
                }
            })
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
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(icon(IconName::Zap).size(px(14.0)).text_color(accent))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .line_height(px(20.0))
                                    .font_weight(if glass.is_some() {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::SEMIBOLD
                                    })
                                    .text_color(fg)
                                    .child(app.store.t("Quick Picks", "クイックピック")),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(fg_muted)
                            .child(format!("{} {}", pick_count, app.store.t("tracks", "曲"))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(layout::PICKS_GAP))
                    .children(pick_columns),
            );

        if about != HeroCard::Absent {
            content = content.child(
                div()
                    .flex()
                    .when(stack_picks, |el| el.flex_col())
                    .gap(px(layout::GAP))
                    .child(hero)
                    .when(pick_count > 0, |row| row.child(qp_panel)),
            );
        }
        // Below the music, so nothing the listener is about to press moves when it appears.
        content = content.children(first_run::card(&app.store, &palette, glass, radius_lg, cx));

        let more_picks = SongShelf {
            key: "qp".into(),
            title: app
                .store
                .t("More Quick Picks", "その他のクイックピック")
                .into(),
            songs: picks.take(shelves::QUICK_PICKS).skip(in_panel).collect(),
        };
        let own_shelves = app.store.home_personal.iter().enumerate();
        let above_playlists: Vec<_> = own_shelves
            .map(|(i, own)| SongShelf {
                key: format!("own-{i}"),
                title: own.title.clone().into(),
                songs: visibility
                    .tracks(&own.items)
                    .take(shelves::SHELF_SONGS)
                    .collect(),
            })
            .chain([more_picks])
            .collect();
        for songs in above_playlists {
            content =
                content.children(songs.render(&page, &song_state, song_style, app, window, cx));
        }

        let playlists = &data.featured_playlists;
        if !playlists.is_empty() {
            let shown = page.shelf_len(playlists.len().min(shelves::SHELF_SONGS));
            let shape = page.shape(shown);
            let playlist_shelf =
                offscreen::shelf("home-shelf-playlists".into(), shape, window, cx, |cx| {
                    let heading = shelf_heading(
                        app.store.t("Featured Playlists", "注目プレイリスト"),
                        Some(IconName::ListMusic),
                        &palette,
                    );
                    let cards = playlists[..shown].iter().enumerate().map(|(i, playlist)| {
                        let playlist = playlist.clone();
                        render_playlist_card(
                            i,
                            playlist,
                            page.card_width,
                            scale,
                            &palette,
                            glass,
                            cx,
                        )
                    });
                    shelf(heading, cards)
                });
            content = content.child(playlist_shelf);
        }

        for (i, section) in data.sections.iter().enumerate() {
            let songs = SongShelf {
                key: format!("sec-{i}"),
                title: section.title.clone().into(),
                songs: visibility
                    .tracks(&section.items)
                    .take(shelves::SHELF_SONGS)
                    .collect(),
            };
            content =
                content.children(songs.render(&page, &song_state, song_style, app, window, cx));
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
                    .child(shelf_heading(
                        sec.title.clone(),
                        Some(IconName::Monitor),
                        &palette,
                    ))
                    .child(div().flex().flex_wrap().gap(px(layout::GAP)).children(
                        sec.items.iter().take(8).enumerate().map(|(i, vid)| {
                            let v_play = vid.clone();
                            let art = video_thumb_url(&vid.thumbnail_url, scale);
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
                                .child(cover(
                                    div()
                                        .relative()
                                        .w_full()
                                        .aspect_ratio(16.0 / 9.0)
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
                                        }),
                                    art,
                                    &vid.id,
                                    IconName::Clapperboard,
                                    22.0,
                                    fg_muted,
                                ))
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

        assert_eq!(
            finish_home(&mut store, requested_at, Ok(picks(&["a", "b"]))),
            Fetched::Outdated
        );
        assert_eq!(quick_pick_ids(&store), Some(vec!["b"]));

        let current = store.recommendation_generation;
        assert_eq!(
            finish_home(&mut store, current, Ok(picks(&["b", "c"]))),
            Fetched::Fresh
        );
        assert_eq!(quick_pick_ids(&store), Some(vec!["b", "c"]));
        assert!(!store.home_loading);
    }

    #[test]
    fn a_home_answer_older_than_a_restore_is_fetched_again_so_the_song_returns() {
        let (_runtime, mut store) = recommendations::test_store();
        store.home = Some(picks(&["b"]));
        let requested_at = store.recommendation_generation;
        store.apply_ws_event(visibility("a", false));

        assert_eq!(
            finish_home(&mut store, requested_at, Ok(picks(&["b"]))),
            Fetched::Outdated
        );
        assert!(store.home_visibility.refresh);
        assert_eq!(quick_pick_ids(&store), Some(vec!["b"]));
        let generation = store.recommendation_generation;
        assert_eq!(
            finish_home(&mut store, generation, Err("offline".into())),
            Fetched::Failed
        );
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
        let offline = || Err("offline".into());
        assert_eq!(
            finish_home(&mut store, generation, offline()),
            Fetched::Failed
        );
        assert_eq!(quick_pick_ids(&store), Some(vec![]));

        store.home = Some(picks(&["a"]));
        assert_eq!(
            finish_home(&mut store, generation, offline()),
            Fetched::Failed
        );
        assert_eq!(quick_pick_ids(&store), Some(vec!["a"]));
        assert!(store.toasts.iter().all(|toast| toast.level == "error"));
        assert_eq!(store.toasts.len(), 2);

        assert_eq!(
            finish_home(&mut store, generation, Ok(picks(&["b"]))),
            Fetched::Fresh
        );
        assert_eq!(quick_pick_ids(&store), Some(vec!["b"]));
        assert_eq!(store.toasts.len(), 2);
    }

    #[test]
    fn a_page_without_songs_speaks_of_hidden_ones_only_when_some_are_hidden() {
        let (_runtime, mut store) = recommendations::test_store();
        assert_eq!(HeroCard::of(&store), HeroCard::Absent);
        let only_playlists = MusicHomeData {
            featured_playlists: vec![MusicShelfPlaylist {
                id: "RDCLAK".into(),
                title: "J-Pop".into(),
                subtitle: None,
                thumbnail_url: String::new(),
            }],
            ..Default::default()
        };
        store.home = Some(only_playlists);
        assert_eq!(HeroCard::of(&store), HeroCard::Absent);

        store.home = Some(picks(&["a", "b"]));
        assert_eq!(HeroCard::of(&store), HeroCard::Song(&song("a")));
        store.apply_ws_event(visibility("a", true));
        assert_eq!(HeroCard::of(&store), HeroCard::Song(&song("b")));
        store.apply_ws_event(visibility("b", true));
        assert_eq!(HeroCard::of(&store), HeroCard::SongsHidden);

        store.playback.current_track = Some(song("a"));
        assert_eq!(HeroCard::of(&store), HeroCard::Song(&song("a")));
    }

    #[test]
    fn a_playlist_that_loads_slowly_does_not_replace_a_song_picked_after_it() {
        let (runtime, store) = recommendations::test_store();
        let backend = store.server_state.backend.clone();
        runtime.block_on(async {
            let click = backend.begin_pick();
            let later = PlayRequest {
                track: Some(song("later")),
                axis: Some(AppAxis::Music),
                ..Default::default()
            };
            backend.play(later).await.unwrap();
            let queue = start_playlist(&*backend, "pl".into(), click).await.unwrap();
            assert!(queue.unwrap().items.iter().map(|t| &t.id).eq(["later"]));

            let click = backend.begin_pick();
            let queue = start_playlist(&*backend, "pl".into(), click).await.unwrap();
            assert!(queue.unwrap().items.iter().all(|t| t.id != "later"));
        });
    }

    #[test]
    fn the_artist_comes_first_and_the_players_status_after_it() {
        let casiopea = Track {
            artist: "CASIOPEA".into(),
            duration_ms: 258_000,
            ..Default::default()
        };
        let resumed = Some("前回の続き");
        let length = || Fact::Length("4:18".into());
        for (status, with_length, facts) in [
            (
                resumed,
                false,
                vec![Fact::Artist, Fact::Status("前回の続き")],
            ),
            (
                resumed,
                true,
                vec![Fact::Artist, Fact::Status("前回の続き"), length()],
            ),
            (None, true, vec![Fact::Artist, length()]),
        ] {
            assert_eq!(song_facts(&casiopea, status, with_length), facts);
        }
        let unknown = Track {
            artist: " ".into(),
            ..Default::default()
        };
        assert_eq!(
            song_facts(&unknown, resumed, true),
            [Fact::Status("前回の続き")]
        );
    }

    #[test]
    fn song_lines_hide_missing_metadata_without_leaving_separators() {
        let row = |artist: &str, ms: u64| song_line(&[artist, &format_duration(ms)]);
        assert_eq!(row("夜明け", 0), "夜明け");
        assert_eq!(row(" ", 135_000), "2:15");
        assert_eq!(row("夜明け", 135_000), "夜明け · 2:15");
        assert_eq!(row("", 0), "");
        assert_eq!(format_duration(0), "");
        assert_eq!(song_line(&["", " アルバム "]), "アルバム");
        assert_eq!(song_line(&["歌手", ""]), "歌手");
    }
}
