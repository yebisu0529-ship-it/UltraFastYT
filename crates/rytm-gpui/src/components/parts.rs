//! The small parts every page is made of: headings, chips, rows of songs and cards. A part that
//! means the same looks the same wherever it stands.
//!
//! Space and alignment do the work of boxes and lines here. Covers and text stand on the line on
//! which the page begins; only what is under the pointer or plays now gets a surface, and that
//! surface reaches [`OUTSET`] beyond them.

use gpui::{
    App, Div, ElementId, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    RenderOnce, Rgba, SharedString, Stateful, Styled, StyledImage as _, Window, div, img,
    prelude::FluentBuilder as _, px, rgb,
};
use rytm_core::GlassMode;

use super::{SHORTCUT_CONTEXT, page::space};
use crate::{
    glass::{self, Surface, cast, glass_hover},
    icons::{IconName, icon},
    theme::{RytmThemePalette, mix_accent},
};

/// Buttons, chips and fields on a page are all this high, so a row of them has one middle.
pub(crate) const CONTROL: f32 = 32.0;
/// A song in a list that has the page for itself.
pub(crate) const ROW: f32 = 56.0;
pub(crate) const ROW_COVER: f32 = 40.0;
/// A song in a narrow list: search, the queue, a ranking beside another.
pub(crate) const SLIM_ROW: f32 = 48.0;
pub(crate) const SLIM_COVER: f32 = 32.0;
/// How far the surface under a row or a card reaches beyond what stands on it.
pub(crate) const OUTSET: f32 = space::S;
/// What can be pressed at the end of a row is this large, so a hand finds it without aiming.
pub(crate) const ROW_TOOL: f32 = 28.0;
/// Room for a length such as 12:34, so that all of them end on one line.
pub(crate) const LENGTH: f32 = 48.0;

/// The corners of a theme. A thing that lies in another has the smaller ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Corners {
    pub thumb: f32,
    pub control: f32,
    pub panel: f32,
}

pub(crate) fn corners(palette: &RytmThemePalette) -> Corners {
    let control = f32::from(palette.radius.clamp(4, 10));
    Corners {
        thumb: (control - 2.0).max(2.0),
        control,
        panel: f32::from(palette.radius_large.clamp(8, 16)).max(control + 4.0),
    }
}

/// The heading of a part of a page.
pub(crate) fn heading(
    title: impl Into<SharedString>,
    glyph: Option<IconName>,
    palette: &RytmThemePalette,
) -> Div {
    div()
        .min_h(px(space::XL))
        .flex()
        .items_center()
        .gap(px(space::S))
        .when_some(glyph, |heading, glyph| {
            heading.child(
                icon(glyph)
                    .size(px(16.0))
                    .flex_none()
                    .text_color(rgb(palette.accent)),
            )
        })
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(16.0))
                .line_height(px(space::XL))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.foreground))
                .child(title.into()),
        )
}

/// One of several things to filter by. `tint` marks the chosen one.
pub(crate) fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: bool,
    tint: Rgba,
    palette: &RytmThemePalette,
) -> Stateful<Div> {
    let bright = rgb(palette.foreground);
    let hover = rgb(palette.hover);
    div()
        .id(id)
        .key_context(SHORTCUT_CONTEXT)
        .flex_none()
        .h(px(CONTROL))
        .px(px(space::M))
        .rounded(px(corners(palette).control))
        .border_1()
        .border_color(if chosen {
            tint.alpha(0.7)
        } else {
            rgb(palette.border)
        })
        .bg(if chosen {
            tint.alpha(0.16)
        } else {
            rgb(palette.panel).alpha(0.45)
        })
        .flex()
        .items_center()
        .gap(px(space::S))
        .text_xs()
        .font_weight(if chosen {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if chosen {
            tint
        } else {
            rgb(palette.secondary_text)
        })
        .cursor_pointer()
        .when(!chosen, |chip| {
            chip.hover(move |s| s.bg(hover).text_color(bright))
        })
        .child(label.into())
}

/// Holds [`segment`]s: a few views of the same thing, of which one is always chosen.
pub(crate) fn segments(palette: &RytmThemePalette) -> Div {
    div()
        .flex_none()
        .h(px(CONTROL))
        .p(px(2.0))
        .rounded(px(corners(palette).control))
        .border_1()
        .border_color(rgb(palette.border))
        .bg(rgb(palette.well))
        .flex()
        .items_center()
        .gap(px(2.0))
}

pub(crate) fn segment(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: bool,
    palette: &RytmThemePalette,
) -> Stateful<Div> {
    bare_segment(id, chosen, palette).child(label.into())
}

/// A [`segment`] that is still empty, for one that holds more than its name.
pub(crate) fn bare_segment(
    id: impl Into<ElementId>,
    chosen: bool,
    palette: &RytmThemePalette,
) -> Stateful<Div> {
    let accent = rgb(palette.accent);
    let bright = rgb(palette.foreground);
    div()
        .id(id)
        .key_context(SHORTCUT_CONTEXT)
        .h_full()
        .px(px(space::M))
        .rounded(px(corners(palette).thumb))
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .gap(px(space::S))
        .text_xs()
        .font_weight(if chosen {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if chosen {
            accent
        } else {
            rgb(palette.secondary_text)
        })
        .when(chosen, |segment| segment.bg(accent.alpha(0.16)))
        .cursor_pointer()
        .when(!chosen, |segment| {
            segment.hover(move |s| s.text_color(bright))
        })
}

/// The one thing a page or a part of it is there for.
pub(crate) fn main_button(
    id: impl Into<ElementId>,
    glyph: IconName,
    label: impl Into<SharedString>,
    palette: &RytmThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .key_context(SHORTCUT_CONTEXT)
        .flex_none()
        .h(px(CONTROL))
        .px(px(space::L))
        .rounded(px(corners(palette).control))
        .bg(rgb(palette.accent))
        .text_color(rgb(palette.on_accent))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .gap(px(space::S))
        .cursor_pointer()
        .hover(|s| s.opacity(0.9))
        .child(icon(glyph).size(px(14.0)))
        .child(label.into())
}

/// A list whose rows are made with [`row`]. It reaches beyond the page on both sides by what the
/// rows keep free inside, so their covers stand under the name of the page.
pub(crate) fn rows() -> Div {
    div().mx(px(-OUTSET)).flex().flex_col().gap(px(space::HAIR))
}

/// The surface a song stands on in a list.
pub(crate) fn row(
    id: impl Into<ElementId>,
    height: f32,
    current: bool,
    palette: &RytmThemePalette,
) -> Stateful<Div> {
    let hover = rgb(palette.hover).alpha(0.75);
    div()
        .id(id)
        .key_context(SHORTCUT_CONTEXT)
        .h(px(height))
        .w_full()
        .px(px(OUTSET))
        .rounded(px(corners(palette).control))
        .flex()
        .items_center()
        .gap(px(space::M))
        .cursor_pointer()
        .map(|row| {
            if current {
                row.bg(rgb(palette.accent).alpha(0.12))
            } else {
                row.hover(move |s| s.bg(hover))
            }
        })
}

/// A square picture that fills the width of its card.
pub(crate) fn picture(url: Option<String>, glyph: IconName, palette: &RytmThemePalette) -> Div {
    div()
        .relative()
        .w_full()
        .aspect_square()
        .rounded(px(corners(palette).control))
        .overflow_hidden()
        .bg(rgb(palette.well))
        .flex()
        .items_center()
        .justify_center()
        .map(|frame| match url {
            Some(url) => frame.child(img(url).size_full().object_fit(ObjectFit::Cover)),
            None => frame.child(
                icon(glyph)
                    .size(px(space::XL))
                    .text_color(rgb(palette.muted_text)),
            ),
        })
}

/// The round sign on a picture that says: press, and it plays.
pub(crate) fn play_disc(palette: &RytmThemePalette) -> Div {
    div()
        .absolute()
        .bottom(px(space::S))
        .right(px(space::S))
        .size(px(space::XXL))
        .rounded_full()
        .bg(rgb(palette.accent))
        .text_color(rgb(palette.on_accent))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(IconName::Play).size(px(14.0)))
}

/// The words under a picture: its name, and one quiet line.
pub(crate) fn caption(
    title: impl Into<SharedString>,
    line: Option<SharedString>,
    palette: &RytmThemePalette,
) -> Div {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.foreground))
                .truncate()
                .child(title.into()),
        )
        .children(line.map(|line| {
            div()
                .text_xs()
                .line_height(px(space::L))
                .text_color(rgb(palette.secondary_text))
                .truncate()
                .child(line)
        }))
}

/// What a card keeps free around its cover. On glass every card is a pane with an edge. Elsewhere
/// the cover itself is the edge and stands on the line of the page.
pub(crate) fn card_padding(glass: Option<GlassMode>) -> f32 {
    if glass.is_some() { 10.0 } else { 0.0 }
}

/// What a cover with its caption stands on. `group` names the card for the parts that only show
/// under the pointer.
pub(crate) fn card(
    id: impl Into<ElementId>,
    group: &'static str,
    width: f32,
    current: bool,
    palette: &RytmThemePalette,
    glass: Option<GlassMode>,
) -> Stateful<Div> {
    let accent = rgb(palette.accent);
    let panel = corners(palette).panel;
    let card = div()
        .id(id)
        .key_context(SHORTCUT_CONTEXT)
        .group(group)
        .relative()
        .flex_none()
        .w(px(width))
        .flex()
        .flex_col()
        .gap(px(space::S))
        .cursor_pointer();
    match glass {
        Some(mode) => card
            .p(px(card_padding(glass)))
            .rounded(px(panel))
            .border_1()
            .bg(glass::surface(palette, mode, Surface::Card))
            .border_color(if current {
                accent.alpha(0.7)
            } else {
                glass::edge(mode)
            })
            .when(current, |card| {
                card.shadow(vec![cast(accent, 0.34, 10.0, 28.0, -8.0)])
            })
            .hover(move |s| {
                s.border_color(accent.alpha(0.6))
                    .shadow(glass_hover(mode, accent))
            }),
        None => {
            let hover = rgb(mix_accent(palette.elevated, palette.hover, 0.5));
            card.child(
                div()
                    .absolute()
                    .inset(px(-OUTSET))
                    .rounded(px(panel))
                    .when(current, |surface| surface.bg(accent.alpha(0.1)))
                    .when(!current, |surface| {
                        surface.group_hover(group, move |s| s.bg(hover))
                    }),
            )
        }
    }
}

/// A picture in the shape of a video, 16 to 9, that fills the width of its card.
pub(crate) fn wide_picture(
    source: Option<impl Into<gpui::ImageSource>>,
    glyph: IconName,
    palette: &RytmThemePalette,
) -> Div {
    use super::loading;

    let (well, border, accent) = (palette.well, palette.border, palette.accent);
    div()
        .relative()
        .w_full()
        .aspect_ratio(16.0 / 9.0)
        .rounded(px(corners(palette).control))
        .overflow_hidden()
        .bg(rgb(well))
        .flex()
        .items_center()
        .justify_center()
        .map(|frame| match source {
            Some(source) => frame.child(
                img(source)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .with_loading(move || loading::thumb_placeholder(well, border, accent, glyph)),
            ),
            None => frame.child(
                icon(glyph)
                    .size(px(space::XL))
                    .text_color(rgb(palette.muted_text)),
            ),
        })
}

/// What has the keyboard while a part made into a button with [`pressable`] is focused. It is
/// not [`SHORTCUT_CONTEXT`], so Space and Enter press the part and nothing else.
const PRESSABLE_CONTEXT: &str = "UltraFastYTPressable";

/// Gives a part what a button of the interface library has: a stop for the Tab key, a press with
/// Enter or Space, and a name for screen readers. For a part that stands where such a button
/// stood. A press with the mouse leaves the keyboard where it was.
pub(crate) fn pressable(
    part: Stateful<Div>,
    name: impl Into<SharedString>,
    palette: &RytmThemePalette,
) -> Stateful<Div> {
    use gpui::StatefulInteractiveElement as _;

    let ring = rgb(palette.accent);
    part.key_context(PRESSABLE_CONTEXT)
        .tab_index(0)
        .role(gpui::accesskit::Role::Button)
        .aria_label(name)
        // A spread shadow fills an element without a background, so the mark is an edge and a
        // tint.
        .focus_visible(move |s| s.border_color(ring).bg(ring.alpha(0.25)))
        .on_any_mouse_down(|_, window, _| window.prevent_default())
}

/// A title on one line or on two. Where the second would hold only the last letters, the two share
/// the words evenly. It takes the font of what it stands in.
#[derive(IntoElement)]
pub(crate) struct Title {
    text: SharedString,
    /// The width it can have.
    room: f32,
}

impl Title {
    pub(crate) fn new(text: impl Into<SharedString>, room: f32) -> Self {
        let text = text.into();
        // Names come from outside, and a line cannot be measured with a break in it.
        let text = if text.contains(['\n', '\r']) {
            text.split_whitespace().collect::<Vec<_>>().join(" ").into()
        } else {
            text
        };
        Self { text, room }
    }
}

impl RenderOnce for Title {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let style = window.text_style();
        let size = style.font_size.to_pixels(window.rem_size());
        let run = style.to_run(self.text.len());
        let system = window.text_system();
        let whole = system
            .shape_line(self.text.clone(), size, std::slice::from_ref(&run), None)
            .width;
        let width = even_width(whole.into(), self.room, |width| {
            system
                .shape_text(
                    self.text.clone(),
                    size,
                    std::slice::from_ref(&run),
                    Some(px(width)),
                    None,
                )
                .map_or(0, |lines| {
                    lines
                        .iter()
                        .map(|line| line.wrap_boundaries().len() + 1)
                        .sum()
                })
        });
        div()
            .max_w(px(width))
            .overflow_hidden()
            .text_ellipsis()
            .line_clamp(2)
            .child(self.text)
    }
}

/// How wide a text of the length `whole` should be in `room`. `lines` says how many lines it needs
/// at a width.
fn even_width(whole: f32, room: f32, lines: impl Fn(f32) -> usize) -> f32 {
    const SHORT: f32 = 0.4;
    let tail = whole - room;
    if tail <= 0.0 || tail >= room * SHORT || lines(room) != 2 {
        return room;
    }
    let (mut narrow, mut wide) = (whole / 2.0, room);
    while wide - narrow > 4.0 {
        let middle = (narrow + wide) / 2.0;
        if lines(middle) == 2 {
            wide = middle;
        } else {
            narrow = middle;
        }
    }
    wide
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{components::page::PageFrame, theme::THEME_REGISTRY};

    /// Letters of one width that can break anywhere, as in Japanese.
    fn even(letters: usize, room: f32) -> f32 {
        even_width(letters as f32 * 14.0, room, |width| {
            letters.div_ceil((width / 14.0).floor().max(1.0) as usize)
        })
    }

    #[test]
    fn two_lines_share_a_title_that_would_leave_a_letter_behind() {
        // 17 letters fit into the room, and the 18th would stand alone.
        let width = even(18, 240.0);
        assert!((126.0..=140.0).contains(&width), "{width}");
        // One line, and two lines that are both well filled, stay as they are.
        for letters in [1, 17, 26, 34, 60] {
            assert_eq!(even(letters, 240.0), 240.0, "{letters} letters");
        }
    }

    #[test]
    fn what_lies_inside_has_smaller_corners_in_every_theme() {
        for palette in THEME_REGISTRY {
            let corners = corners(palette);
            assert!(corners.thumb < corners.control, "{}", palette.id);
            assert!(corners.control < corners.panel, "{}", palette.id);
        }
    }

    #[test]
    fn the_surfaces_of_two_neighbours_never_overlap() {
        for width in 280..=3_000 {
            assert!(PageFrame::new(width as f32).gutter >= 2.0 * OUTSET);
            assert!(PageFrame::new(width as f32).margin >= OUTSET);
        }
    }

    #[test]
    fn a_cover_leaves_the_same_room_above_and_beside_it() {
        assert_eq!((ROW - ROW_COVER) / 2.0, OUTSET);
        assert_eq!((SLIM_ROW - SLIM_COVER) / 2.0, OUTSET);
    }
}
