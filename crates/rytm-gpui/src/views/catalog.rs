//! What artist and album pages are built from: the bar with the way back, pictures, songs and
//! cards. They follow the radii, type sizes and hover of Home.

use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, StyledImage, Window,
    div, img, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    tooltip::Tooltip,
};
use rytm_core::{CatalogCard, GlassMode, PlaybackStatus, Track};

use super::{
    library::{render_active_waveform_pill, resolve_active_track_pill, set_liked},
    palette, stage,
};
use crate::{
    app::UltraFastApp,
    components::{
        cover_flow::missing_cover,
        loading, names,
        page::{PageFrame, space},
        parts::{self, LENGTH, ROW, ROW_COVER, ROW_TOOL, SLIM_COVER, SLIM_ROW},
        track_menu::{self, TrackPlace, track_menu_button, with_track_menu},
    },
    glass::{self, Surface, jacket_shadow},
    http_client::{portrait_url, sized_cover_url, track_cover_url},
    i18n::Locale,
    icons::{IconName, heart, icon},
    navigation::{self, Failure, card_id},
    state::{AppStore, PlaybackCommand},
    theme::RytmThemePalette,
};

/// About as wide as a card on Home.
const CARD_WIDTH: f32 = 176.0;
const ACTION_HEIGHT: f32 = parts::CONTROL;

/// The theme and the room a page is drawn with.
#[derive(Clone, Copy)]
pub(super) struct Look {
    pub(super) palette: RytmThemePalette,
    pub(super) frame: PageFrame,
    glass: Option<GlassMode>,
    scale: f32,
    /// Width of the page, without the sidebar.
    width: f32,
    height: f32,
}

impl Look {
    pub(super) fn new(app: &UltraFastApp, window: &Window) -> Self {
        let width = app.content_width(window);
        Self {
            palette: app.active_palette(),
            frame: PageFrame::new(width),
            glass: glass::glass_mode(app),
            scale: window.scale_factor(),
            width,
            height: window.viewport_size().height.into(),
        }
    }

    /// Side of the large picture at the top.
    pub(super) fn picture(&self) -> f32 {
        let widest: f32 = if self.width >= 1500.0 {
            272.0
        } else if self.width >= 900.0 {
            216.0
        } else if self.width >= 584.0 {
            168.0
        } else if self.width >= 520.0 {
            144.0
        } else {
            112.0
        };
        // In a low window it leaves room for what is under it.
        let lowest = ((self.height - 640.0) / space::S).floor() * space::S;
        widest.min(lowest.max(112.0))
    }

    /// Whether four actions with their words fit next to the picture, on two rows if need be.
    pub(super) fn has_room_for_labels(&self) -> bool {
        self.width >= 560.0
    }

    /// How many cards stand next to each other, and how wide each is to fill the row.
    fn card_row(&self) -> (usize, f32) {
        self.frame.cards(CARD_WIDTH)
    }

    /// How many lists of songs stand next to each other. In one across a wide page the name of a
    /// song would lose sight of its length.
    pub(super) fn song_columns(&self) -> usize {
        if self.width >= 1000.0 { 2 } else { 1 }
    }

    /// Width of one of these lists.
    fn song_list(&self) -> f32 {
        let gaps = (self.song_columns() - 1) as f32 * self.frame.section;
        (self.frame.column - gaps) / self.song_columns() as f32
    }

    /// Whether the album has a column of its own. Otherwise it stands under the title.
    pub(super) fn album_column(&self) -> bool {
        self.song_list() >= 680.0 && self.song_columns() > 1
    }

    fn album_width(&self) -> f32 {
        (self.song_list() * 0.28).clamp(144.0, 224.0).round()
    }

    fn title_size(&self) -> f32 {
        if self.width >= 900.0 {
            40.0
        } else if self.width >= 640.0 {
            32.0
        } else {
            24.0
        }
    }
}

/// A page under its bar. The bar stays while the page scrolls, so the way back is always there,
/// and it takes over the name once the large one has left the screen.
pub(super) fn page(
    id: &'static str,
    name: &str,
    look: &Look,
    content: Div,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Div {
    let scroll = navigation::page_scroll(app);
    let scrolled = -f32::from(scroll.offset().y);
    let past_name = scrolled > look.picture() * 0.45;
    let edge = match look.glass {
        Some(mode) => glass::edge(mode),
        None => rgb(look.palette.border),
    };
    let back = app.store.t("Back", "戻る");
    let keys = if cfg!(target_os = "macos") {
        "Cmd+["
    } else {
        "Alt+←"
    };
    div()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_none()
                .h(px(48.0))
                .px(px(look.frame.margin - 6.0))
                .border_b_1()
                .border_color(edge.alpha(if scrolled > 0.0 { edge.a } else { 0.0 }))
                .flex()
                .items_center()
                .gap(px(space::S))
                .child(
                    Button::new("page-back")
                        .ghost()
                        .icon(icon(IconName::ArrowLeft))
                        .accessibility_label(back)
                        .tooltip(format!("{back} ({keys})"))
                        .on_click(cx.listener(|app, _, window, cx| {
                            navigation::go_back(app, window, cx);
                        })),
                )
                .when(past_name, |bar| {
                    bar.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(look.palette.foreground))
                            .child(name.to_owned()),
                    )
                }),
        )
        .child(
            div()
                .id(id)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .child(
                    content
                        .px(px(look.frame.margin))
                        .pt(px(space::XS))
                        .pb(px(space::XXL))
                        .flex()
                        .flex_col()
                        .gap(px(look.frame.section)),
                ),
        )
}

/// The picture of a page with its name, what is known about it, and what to do with it.
/// `actions` is `None` while the page loads. Their place stays free then, so the name does not
/// move when they arrive.
pub(super) fn hero(
    picture: Div,
    name: &str,
    facts: impl IntoIterator<Item = AnyElement>,
    actions: Option<Vec<Button>>,
    look: &Look,
) -> Div {
    let size = look.title_size();
    let no_actions = actions.as_ref().is_some_and(Vec::is_empty);
    div()
        .flex()
        .items_center()
        .gap(px(look.frame.gutter))
        .child(picture)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::S))
                .child(
                    div()
                        .text_size(px(size))
                        .line_height(px((size * 1.25).round()))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(look.palette.foreground))
                        .overflow_hidden()
                        .text_ellipsis()
                        .line_clamp(2)
                        .child(name.to_owned()),
                )
                .children(facts)
                .when(!no_actions, |text| {
                    text.child(
                        div()
                            .mt(px(space::S))
                            .min_h(px(ACTION_HEIGHT))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S))
                            .children(actions.into_iter().flatten()),
                    )
                }),
        )
}

/// One line of facts under a name. Facts that are not known leave no gap.
pub(super) fn fact(text: impl Into<SharedString>, look: &Look) -> AnyElement {
    div()
        .text_xs()
        .line_height(px(space::L))
        .text_color(rgb(look.palette.secondary_text))
        .child(text.into())
        .into_any_element()
}

/// What YouTube Music says under an artist or a playlist, without the word for what it is. The
/// place it is shown in tells that already.
pub(super) fn subtitle(text: &str) -> String {
    const KINDS: [&str; 4] = ["Artist", "アーティスト", "Playlist", "プレイリスト"];
    let facts: Vec<_> = text
        .split('•')
        .map(str::trim)
        .filter(|fact| !fact.is_empty() && !KINDS.contains(fact))
        .map(|fact| fact.replace("万 人", "万人").replace(" 曲", "曲"))
        .collect();
    facts.join(" · ")
}

pub(super) fn main_action(id: &'static str, glyph: IconName, label: &'static str) -> Button {
    Button::new(id)
        .primary()
        .rounded_full()
        .h(px(ACTION_HEIGHT))
        .px_4()
        .icon(icon(glyph))
        .label(label)
}

pub(super) fn action(id: &'static str, glyph: IconName, label: &'static str) -> Button {
    Button::new(id)
        .rounded_full()
        .h(px(ACTION_HEIGHT))
        .px(px(14.0))
        .icon(icon(glyph))
        .label(label)
}

/// An action that tells its name when the pointer is on it.
pub(super) fn icon_action(id: &'static str, glyph: IconName, label: &'static str) -> Button {
    Button::new(id)
        .rounded_full()
        .size(px(ACTION_HEIGHT))
        .icon(icon(glyph))
        .accessibility_label(label)
        .tooltip(label)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Cover,
    Portrait,
}

/// A cover or a round portrait. A quiet glyph holds the place until the picture is there.
pub(super) fn picture(url: &str, id: &str, side: f32, shape: Shape, look: &Look) -> Div {
    let (radius, glyph, url) = match shape {
        Shape::Cover => (
            (side * 0.05).clamp(5.0, 12.0),
            IconName::Disc3,
            sized_cover_url(url, side, look.scale),
        ),
        Shape::Portrait => (
            side / 2.0,
            IconName::UserRound,
            portrait_url(url, side, look.scale),
        ),
    };
    let palette = &look.palette;
    let frame = div()
        .relative()
        .flex_none()
        .size(px(side))
        .rounded(px(radius))
        .overflow_hidden()
        .bg(rgb(palette.well))
        .flex()
        .items_center()
        .justify_center()
        .when_some(look.glass, |frame, mode| {
            frame
                .border_1()
                .border_color(glass::edge(mode))
                .shadow(jacket_shadow(mode))
        })
        .child(
            icon(glyph)
                .size(px((side * 0.3).clamp(14.0, 48.0).round()))
                .text_color(rgb(palette.muted_text).alpha(0.55)),
        );
    let sleeve = (shape == Shape::Cover).then(|| id.to_owned());
    match url {
        Some(url) => {
            let image = img(url)
                .absolute()
                .inset_0()
                .size_full()
                .rounded(px(radius))
                .object_fit(ObjectFit::Cover);
            frame.child(match sleeve {
                Some(id) => image.with_fallback(move || missing_cover(&id)),
                None => image,
            })
        }
        None => frame.children(sleeve.map(|id| missing_cover(&id))),
    }
}

/// The heading of a part of the page, with what else there is to see.
pub(super) fn heading(title: impl Into<SharedString>, more: Option<Button>, look: &Look) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(space::M))
        .child(parts::heading(title, None, &look.palette))
        .children(more)
}

/// What a song row starts with.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lead {
    /// Its place on the album.
    Number(u32),
    Cover,
}

pub(super) struct SongRow<'a> {
    pub(super) index: usize,
    pub(super) track: &'a Track,
    pub(super) lead: Lead,
    /// The line under the title, when it says something the page does not say already.
    pub(super) line: Option<AnyElement>,
    /// On a wide artist page the album gets a column between the name and the length.
    pub(super) album: Option<AnyElement>,
    /// A song this account cannot play stays in its place, but quiet.
    pub(super) playable: bool,
}

/// Songs under each other, filling the column of the page.
/// Songs under each other. In two lists the order runs down the first and goes on in the second;
/// a handful stays together in the first.
pub(super) fn songs(look: &Look, songs: Vec<AnyElement>) -> Div {
    let columns = look.song_columns();
    let each = songs_per_column(songs.len(), columns);
    let mut songs = songs.into_iter();
    div()
        .flex()
        .items_start()
        .gap(px(look.frame.section))
        .children((0..columns).map(|_| {
            div()
                .flex_1()
                .min_w_0()
                .child(parts::rows().children(songs.by_ref().take(each)))
        }))
}

fn songs_per_column(songs: usize, columns: usize) -> usize {
    if songs < 4 {
        songs
    } else {
        songs.div_ceil(columns)
    }
}

/// A press on the loaded song continues or pauses it. Any other song runs `play`.
pub(super) fn song(
    row: SongRow<'_>,
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
    play: impl Fn(&mut UltraFastApp, &mut Context<UltraFastApp>) + 'static,
) -> AnyElement {
    let SongRow {
        index,
        track,
        lead,
        line,
        album,
        playable,
    } = row;
    let store = &app.store;
    let palette = &look.palette;
    let accent = rgb(palette.accent);
    let muted = rgb(palette.muted_text);
    let loaded = playable && is_loaded(store, track);
    let playing = loaded
        && matches!(
            store.playback.status,
            PlaybackStatus::Playing | PlaybackStatus::Loading
        );
    let height = match lead {
        Lead::Number(_) => SLIM_ROW,
        Lead::Cover => ROW,
    };
    let base = parts::row(("song", index), height, loaded, palette)
        .group("song")
        .border_1()
        .border_color(gpui::transparent_black())
        .role(gpui::accesskit::Role::Button)
        .aria_label(format!("{} · {}", track.title, track.artist));
    let base = if playable {
        let id = track.id.clone();
        focusable(base, look, cx).on_click(cx.listener(move |app, _, _, cx| {
            if app
                .store
                .playback
                .current_track
                .as_ref()
                .is_some_and(|current| current.id == id)
            {
                app.playback(PlaybackCommand::Toggle, cx);
            } else {
                play(app, cx);
            }
        }))
    } else {
        let why = store.t(
            "This account cannot play this song",
            "このアカウントでは再生できない曲です",
        );
        base.opacity(0.45)
            .tooltip(move |window, cx| Tooltip::new(why).build(window, cx))
    };
    let glyph = if playing {
        IconName::Pause
    } else {
        IconName::Play
    };
    let liked = track_menu::is_liked(store, track);
    let row = base
        .child(match lead {
            Lead::Number(number) => number_cell(number, glyph, loaded, playable, look),
            Lead::Cover => cover_cell(track, glyph, playable, look),
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::M))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(14.0))
                                .line_height(px(20.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if loaded {
                                    accent
                                } else {
                                    rgb(palette.foreground)
                                })
                                .child(track.title.clone()),
                        )
                        .children(line.map(|line| {
                            div()
                                .flex()
                                .min_w_0()
                                .text_size(px(12.0))
                                .line_height(px(16.0))
                                .text_color(muted)
                                .child(line)
                        })),
                )
                .when(playing && look.width >= 460.0, |names| {
                    let pill = resolve_active_track_pill(
                        &track.id,
                        track.duration_ms,
                        app,
                        cx.reduce_motion(),
                    );
                    names.child(render_active_waveform_pill(
                        ("song-meter", index),
                        "song-sparkline",
                        "song-micro-bars",
                        pill,
                        palette,
                    ))
                }),
        )
        .when_some(album, |row, album| {
            row.child(
                div()
                    .w(px(look.album_width()))
                    .flex_none()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(album),
            )
        })
        .child(
            div()
                .w(px(LENGTH))
                .flex_none()
                .text_right()
                .text_xs()
                .font_features(stage::tabular_nums())
                .text_color(muted)
                .children((track.duration_ms > 0).then(|| palette::format_mmss(track.duration_ms))),
        )
        .when(playable, |row| {
            row.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .when(look.width >= 460.0, |actions| {
                        actions.child(
                            div()
                                .when(!liked, |heart| {
                                    heart
                                        .opacity(0.0)
                                        .group_hover("song", |heart| heart.opacity(1.0))
                                })
                                .child(like_button(index, track, liked, look, app, cx)),
                        )
                    })
                    .child(track_menu_button(
                        ("song-more", index),
                        track,
                        TrackPlace::List,
                        app,
                        cx,
                    )),
            )
        });
    if playable {
        with_track_menu(row, track, TrackPlace::List, cx)
    } else {
        row.into_any_element()
    }
}

pub(super) fn is_loaded(store: &AppStore, track: &Track) -> bool {
    store
        .playback
        .current_track
        .as_ref()
        .is_some_and(|current| current.id == track.id)
}

fn like_button(
    index: usize,
    track: &Track,
    liked: bool,
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Button {
    let label = if liked {
        app.store.t("Remove like", "高評価を取り消す")
    } else {
        app.store.t("Like", "高評価")
    };
    let color = rgb(if liked {
        look.palette.accent
    } else {
        look.palette.muted_text
    });
    let track = track.clone();
    Button::new(("song-like", index))
        .ghost()
        .small()
        .size(px(ROW_TOOL))
        .icon(heart(liked).text_color(color))
        .accessibility_label(label)
        .tooltip(label)
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |app, _, _, cx| {
            cx.stop_propagation();
            set_liked(app, track.clone(), !liked, cx);
        }))
}

/// The number of a song. The pointer turns it into what a press does.
fn number_cell(number: u32, glyph: IconName, loaded: bool, playable: bool, look: &Look) -> Div {
    let palette = &look.palette;
    let cell = div()
        .relative()
        .flex_none()
        .w(px(SLIM_COVER))
        .flex()
        .items_center()
        .justify_center();
    if loaded {
        return cell.child(icon(glyph).size(px(14.0)).text_color(rgb(palette.accent)));
    }
    let digits = div()
        .text_sm()
        .font_features(stage::tabular_nums())
        .text_color(rgb(palette.muted_text))
        .child(number.to_string());
    if !playable {
        return cell.child(digits);
    }
    cell.child(digits.group_hover("song", |digits| digits.opacity(0.0)))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(0.0)
                .group_hover("song", |glyph| glyph.opacity(1.0))
                .child(
                    icon(glyph)
                        .size(px(14.0))
                        .text_color(rgb(palette.foreground)),
                ),
        )
}

fn cover_cell(track: &Track, glyph: IconName, playable: bool, look: &Look) -> Div {
    let url = track_cover_url(track, ROW_COVER, look.scale).unwrap_or_default();
    picture(&url, &track.id, ROW_COVER, Shape::Cover, look).when(playable, |cover| {
        cover.child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(5.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::black().alpha(0.45))
                .text_color(gpui::white())
                .opacity(0.0)
                .group_hover("song", |glyph| glyph.opacity(1.0))
                .child(icon(glyph).size(px(14.0))),
        )
    })
}

/// Cards next to each other, filling the row from edge to edge.
pub(super) fn cards(
    shelf: usize,
    cards: &[CatalogCard],
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap(px(look.frame.gutter))
        .children(cards.iter().map(|item| card(shelf, item, look, app, cx)))
}

fn card(
    shelf: usize,
    item: &CatalogCard,
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> AnyElement {
    let locale = app.store.locale;
    let (title, line, url, shape) = match item {
        CatalogCard::Album(album) => {
            let facts = [album.year.as_deref(), album.release_kind.as_deref()];
            let facts: Vec<_> = facts.into_iter().flatten().collect();
            (
                &album.title,
                facts.join(" · "),
                &album.thumbnail_url,
                Shape::Cover,
            )
        }
        CatalogCard::Artist(artist) => (
            &artist.name,
            artist.subtitle.as_deref().map(subtitle).unwrap_or_default(),
            &artist.thumbnail_url,
            Shape::Portrait,
        ),
        CatalogCard::Playlist(list) => (
            &list.title,
            list.subtitle.as_deref().map(subtitle).unwrap_or_default(),
            &list.thumbnail_url,
            Shape::Cover,
        ),
        CatalogCard::Track(track) => (
            &track.title,
            track.artist.clone(),
            &track.thumbnail_url,
            Shape::Cover,
        ),
    };
    let palette = &look.palette;
    let (_, width) = look.card_row();
    let label = match item {
        CatalogCard::Track(_) | CatalogCard::Playlist(_) => match locale {
            Locale::En => format!("Play {title}"),
            Locale::Ja => format!("{title} を再生"),
        },
        CatalogCard::Album(_) | CatalogCard::Artist(_) => title.clone(),
    };
    let id = ElementId::Name(format!("card-{shelf}-{}", card_id(item)).into());
    let opened = item.clone();
    let song_names = match item {
        CatalogCard::Track(track) if !names::Credit::from(&**track).is_empty() => {
            Some(names::artist_names("card-artists", &**track, cx).into_any_element())
        }
        _ => None,
    };
    let card = parts::card(id, "catalog-card", width, false, palette, look.glass)
        .when(look.glass.is_none(), |card| {
            card.border_1().border_color(gpui::transparent_black())
        });
    let frame = focusable(card, look, cx)
        .role(gpui::accesskit::Role::Button)
        .aria_label(label)
        .on_click(cx.listener(move |app, _, window, cx| open(app, &opened, window, cx)))
        .child(picture(
            url,
            card_id(item),
            width - 2.0 * parts::card_padding(look.glass) - 2.0,
            shape,
            look,
        ))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::HAIR))
                .when(shape == Shape::Portrait, |text| text.items_center())
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.foreground))
                        .child(title.clone()),
                )
                .child(
                    div()
                        .max_w_full()
                        .min_h(px(16.0))
                        .truncate()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(rgb(palette.muted_text))
                        .child(song_names.unwrap_or_else(|| line.into_any_element())),
                ),
        );
    match item {
        CatalogCard::Track(track) => with_track_menu(frame, track, TrackPlace::List, cx),
        _ => frame.into_any_element(),
    }
}

fn open(
    app: &mut UltraFastApp,
    card: &CatalogCard,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    match card {
        CatalogCard::Album(album) => navigation::open_album_card(app, album.clone(), window, cx),
        CatalogCard::Artist(artist) => {
            navigation::open_artist_card(app, artist.clone(), window, cx);
        }
        CatalogCard::Playlist(list) => palette::play_cloud_playlist(app, list.id.clone(), cx),
        CatalogCard::Track(track) => palette::play_track(app, (**track).clone(), cx),
    }
}

/// Reached with Tab and pressed with Enter. A mouse press leaves the keyboard with the window,
/// or Space would press the same thing again instead of pausing the music.
fn focusable(element: Stateful<Div>, look: &Look, cx: &Context<UltraFastApp>) -> Stateful<Div> {
    let accent = rgb(look.palette.accent);
    element
        .tab_index(0)
        .cursor_pointer()
        .focus_visible(move |element| element.border_color(accent).bg(accent.alpha(0.22)))
        .on_any_mouse_down(cx.listener(|app, _, window, cx| {
            app.window_focus.focus(window, cx);
            window.prevent_default();
        }))
}

/// Says what went wrong and offers to try again.
pub(super) fn failed(
    failure: Failure,
    missing: &'static str,
    look: &Look,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Div {
    let store = &app.store;
    let (glyph, title, hint) = match failure {
        Failure::NotFound => (
            IconName::SearchX,
            missing,
            store.t(
                "YouTube Music may have removed it, or does not offer it here.",
                "YouTube Music から消えたか、この地域では公開されていないようです。",
            ),
        ),
        Failure::Unavailable => (
            IconName::CloudOff,
            store.t("Couldn't load this page", "ページを読み込めませんでした"),
            store.t(
                "Check your connection and try again.",
                "接続を確認して、もう一度お試しください。",
            ),
        ),
    };
    notice(glyph, title, hint, look).child(
        main_action(
            "page-retry",
            IconName::RefreshCw,
            store.t("Try again", "再試行"),
        )
        .on_click(cx.listener(|app, _, _, cx| navigation::retry_page(app, cx))),
    )
}

/// A quiet panel for a page that has nothing else to show.
pub(super) fn notice(glyph: IconName, title: &'static str, hint: &'static str, look: &Look) -> Div {
    let palette = &look.palette;
    let radius = parts::corners(palette).panel;
    glass::plate(
        div().p_8().rounded(px(radius)).border_1(),
        look.glass,
        palette,
        Surface::Card,
        rgb(palette.elevated),
        rgb(palette.border),
    )
    .flex()
    .flex_col()
    .items_center()
    .gap_3()
    .text_center()
    .child(icon(glyph).size(px(28.0)).text_color(rgb(palette.accent)))
    .child(
        div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.foreground))
            .child(title),
    )
    .child(
        div()
            .text_xs()
            .text_color(rgb(palette.secondary_text))
            .child(hint),
    )
}

fn bar(phase: f32, look: &Look, width: Option<f32>, height: f32, radius: f32) -> impl IntoElement {
    let color = look.palette.panel;
    loading::shimmer_rect(phase, 0.0, color, color, width, height, radius)
}

/// A line of text that has not arrived yet.
pub(super) fn awaited_line(
    app: &UltraFastApp,
    look: &Look,
    width: f32,
    line_height: f32,
) -> AnyElement {
    div()
        .h(px(line_height))
        .flex()
        .items_center()
        .child(bar(app.store.anim_phase, look, Some(width), 12.0, 4.0))
        .into_any_element()
}

/// Songs that have not arrived yet, at the size they will have.
pub(super) fn awaited_songs(app: &UltraFastApp, look: &Look, count: usize, height: f32) -> Div {
    let phase = app.store.anim_phase;
    let line = || {
        div()
            .h(px(height))
            .flex()
            .items_center()
            .child(bar(phase, look, None, height - 10.0, 6.0))
            .into_any_element()
    };
    songs(look, (0..count).map(|_| line()).collect())
}

/// A shelf that has not arrived yet, one row of cards high.
pub(super) fn awaited_cards(app: &UltraFastApp, look: &Look) -> Div {
    let phase = app.store.anim_phase;
    let (count, width) = look.card_row();
    div()
        .flex()
        .gap(px(look.frame.gutter))
        .children((0..count).map(|_| {
            div().w(px(width)).child(bar(
                phase,
                look,
                None,
                width + 44.0,
                parts::corners(&look.palette).panel,
            ))
        }))
}

/// A button that shows it is waiting for its answer.
pub(super) fn waiting(button: Button, waiting: bool) -> Button {
    button.loading(waiting).disabled(waiting)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subtitle_leaves_out_what_the_place_already_tells() {
        for (sent, shown) in [
            (
                "アーティスト • 月間視聴者数: 2780万 人",
                "月間視聴者数: 2780万人",
            ),
            ("Artist • 27.8M monthly audience", "27.8M monthly audience"),
            (
                "プレイリスト • YouTube Music • 47 曲",
                "YouTube Music · 47曲",
            ),
            ("アーティスト", ""),
        ] {
            assert_eq!(subtitle(sent), shown);
        }
    }

    fn page_of(width: f32) -> Look {
        Look {
            palette: RytmThemePalette::resolve(&rytm_core::AppConfig::default(), None),
            frame: PageFrame::new(width),
            glass: None,
            scale: 1.0,
            width,
            height: 1_040.0,
        }
    }

    #[test]
    fn the_large_picture_gets_smaller_in_a_low_window_and_never_vanishes() {
        for width in [400.0, 560.0, 700.0, 1_056.0, 1_696.0] {
            let mut before = 0.0;
            for height in (300..=1_600).step_by(20) {
                let look = Look {
                    height: height as f32,
                    ..page_of(width)
                };
                let side = look.picture();
                assert!((112.0..=272.0).contains(&side), "{width}x{height}: {side}");
                assert!(side >= before, "{width}x{height}: {side} after {before}");
                before = side;
            }
            assert_eq!(before, page_of(width).picture(), "{width}");
        }
        let first_start = Look {
            height: 820.0,
            ..page_of(1_056.0)
        };
        assert_eq!(first_start.picture(), 176.0);
    }

    #[test]
    fn actions_keep_their_words_down_to_the_width_that_holds_two_rows_of_them() {
        /// "Add to end of queue" beside "Save as playlist", as measured on screen.
        const WIDEST_PAIR: f32 = 340.0;
        assert!(!page_of(559.0).has_room_for_labels());
        for width in 560..2600 {
            let look = page_of(width as f32);
            assert!(look.has_room_for_labels(), "{width}px");
            let beside = look.frame.column - look.picture() - look.frame.gutter;
            assert!(beside >= WIDEST_PAIR, "{width}px leaves {beside}px");
        }
    }

    #[test]
    fn cards_fill_the_row_at_every_width() {
        for width in 280..=3_000 {
            let look = page_of(width as f32);
            let (count, card) = look.card_row();
            let used = count as f32 * (card + look.frame.gutter) - look.frame.gutter;
            assert!(used <= look.frame.column, "{width}: {used}");
            assert!(look.frame.column - used < count as f32, "{width}: {used}");
        }
    }

    #[test]
    fn the_name_of_a_song_never_loses_sight_of_its_length() {
        for width in 280..=3_000 {
            let look = page_of(width as f32);
            let list = look.song_list();
            let album = if look.album_column() {
                look.album_width() + space::M
            } else {
                0.0
            };
            let picture = ROW_COVER + space::M;
            let names = list - picture - album - LENGTH - space::M;
            assert!(names <= 850.0, "{width}px: {names}");
            assert!(width < 1000 || names <= 600.0, "{width}px: {names}");
        }
    }

    #[test]
    fn songs_run_down_the_first_list_and_on_in_the_second() {
        assert_eq!(songs_per_column(3, 2), 3);
        assert_eq!(songs_per_column(5, 2), 3);
        assert_eq!(songs_per_column(12, 2), 6);
        assert_eq!(songs_per_column(12, 1), 12);
    }
}
