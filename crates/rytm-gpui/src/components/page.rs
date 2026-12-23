//! What all pages have in common: one measure for distances, one place for the name of the page,
//! one left and one right edge.
//!
//! A page asks [`PageFrame`] how much room it leaves at its sides, and puts its name into a
//! [`PageHeader`]. Title, text, covers and lists then start on the same line on every page, so
//! nothing jumps when the listener goes from one to the next.

use gpui::{
    AnyElement, Div, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels,
    RenderOnce, SharedString, Size, Stateful, Styled, div, px, rgb,
};
use rytm_core::GlassMode;

use super::{SHORTCUT_CONTEXT, dock, titlebar::TITLEBAR_HEIGHT};
use crate::{
    glass::{self, Surface},
    icons::{IconName, icon},
    state::AppStore,
    theme::RytmThemePalette,
};

/// The distances of the interface. Small ones hold the parts of one thing together, middle ones
/// stand between things, large ones between the parts of a page.
pub(crate) mod space {
    pub const HAIR: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
    pub const XXXL: f32 = 40.0;
}

/// What the title bar and the dock take from the window. A dialog stands between the two and cuts
/// through neither.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bars {
    pub top: f32,
    pub bottom: f32,
}

impl Bars {
    /// A window that leaves less than this between its bars gives the dialog the dock's place too.
    const LOWEST_ROOM: f32 = 320.0;

    pub(crate) fn around(store: &AppStore, window: Size<Pixels>) -> Self {
        if store.fullscreen || store.focus_mode {
            Self {
                top: 0.0,
                bottom: 0.0,
            }
        } else {
            Self::in_window(window.width.into(), window.height.into())
        }
    }

    fn in_window(width: f32, height: f32) -> Self {
        let bars = Self {
            top: TITLEBAR_HEIGHT,
            bottom: dock::height(width),
        };
        if bars.room(height) < Self::LOWEST_ROOM {
            Self {
                bottom: 0.0,
                ..bars
            }
        } else {
            bars
        }
    }

    /// How high a dialog can be with some air above and below it.
    pub(crate) fn room(&self, window_height: f32) -> f32 {
        (window_height - self.top - self.bottom - 2.0 * space::L).max(0.0)
    }
}

/// How a page divides the width it is given. The sidebar is not part of that width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PageFrame {
    /// Free room on both sides of everything on the page.
    pub margin: f32,
    /// What is left for the page between the two. In a very wide window it stops growing and stays
    /// in the middle.
    pub column: f32,
    /// Free room above the name of the page.
    pub top: f32,
    /// Between the name of the page and what comes first on it.
    pub lead: f32,
    /// Between cards that stand next to each other, and between panes.
    pub gutter: f32,
    /// Between two parts of the page.
    pub section: f32,
}

impl PageFrame {
    const MEDIUM: f32 = 600.0;
    const LARGE: f32 = 1200.0;
    /// Just what a full HD window leaves beside the sidebar and the margins.
    pub(crate) const WIDEST: f32 = 1632.0;

    pub(crate) fn new(content_width: f32) -> Self {
        let (margin, gutter, section) = if content_width < Self::MEDIUM {
            (space::L, space::L, space::XL)
        } else if content_width < Self::LARGE {
            (space::XL, space::L, space::XXL)
        } else {
            (space::XXL, space::XL, space::XXXL)
        };
        let column = (content_width - 2.0 * margin).clamp(0.0, Self::WIDEST);
        Self {
            margin: ((content_width - column) / 2.0).floor().max(margin),
            column,
            top: margin.min(space::XL),
            lead: gutter,
            gutter,
            section,
        }
    }

    /// Lays out a page that scrolls as a whole: its name, and under it the parts that are added as
    /// children. The name belongs to what comes first, so the two stand closer than two parts.
    pub(crate) fn begin<E: Styled + ParentElement>(&self, page: E, header: PageHeader) -> E {
        page.px(px(self.margin))
            .pt(px(self.top))
            .pb(px(space::XXL))
            .flex()
            .flex_col()
            .gap(px(self.section))
            .child(div().mb(px(self.lead - self.section)).child(header))
    }

    /// How many equal cards of at least `smallest` stand in a row, and how wide each one is so
    /// that the last ends where the page ends.
    pub(crate) fn cards(&self, smallest: f32) -> (usize, f32) {
        let count = ((self.column + self.gutter) / (smallest + self.gutter))
            .floor()
            .max(1.0);
        (
            count as usize,
            ((self.column + self.gutter) / count - self.gutter).floor(),
        )
    }

    const LARGEST_CARD: f32 = 320.0;

    /// Like [`Self::cards`], for the only cards of a page. When there are fewer than would fit, they
    /// share the row, but none becomes larger than a cover should be.
    pub(crate) fn few_cards(&self, smallest: f32, shown: usize) -> (usize, f32) {
        let (most, _) = self.cards(smallest);
        let room = self.column + self.gutter;
        let fewest = (room / (Self::LARGEST_CARD + self.gutter)).ceil().max(1.0) as usize;
        let columns = shown.clamp(1, most).max(fewest.min(most));
        let width = (room / columns as f32 - self.gutter).floor();
        (columns, width.min(Self::LARGEST_CARD))
    }
}

/// The height of a page's name. What can be done with the whole page stands beside it.
pub(crate) const TITLE_LINE: f32 = 32.0;
const TITLE: f32 = 24.0;
const LINE: f32 = 14.0;
const LINE_HEIGHT: f32 = 20.0;

/// The name of a page, what there is to say about it in one quiet line, and what can be done with
/// the whole page. It stands in the same place on every page.
#[derive(IntoElement)]
pub(crate) struct PageHeader {
    title: SharedString,
    palette: RytmThemePalette,
    beside: Option<AnyElement>,
    line: Option<AnyElement>,
    actions: Vec<AnyElement>,
}

impl PageHeader {
    pub(crate) fn new(title: impl Into<SharedString>, palette: &RytmThemePalette) -> Self {
        Self {
            title: title.into(),
            palette: *palette,
            beside: None,
            line: None,
            actions: Vec::new(),
        }
    }

    /// A short remark right behind the name.
    pub(crate) fn beside(mut self, remark: Option<impl IntoElement>) -> Self {
        self.beside = remark.map(IntoElement::into_any_element);
        self
    }

    /// The quiet line under the name.
    pub(crate) fn line(mut self, line: Option<impl IntoElement>) -> Self {
        self.line = line.map(IntoElement::into_any_element);
        self
    }

    /// Something to press at the right end, as high as the name.
    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for PageHeader {
    fn render(self, _: &mut gpui::Window, _: &mut gpui::App) -> impl IntoElement {
        let palette = self.palette;
        div()
            .w_full()
            .flex()
            .items_start()
            .gap(px(space::L))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::XS))
                    .child(
                        div()
                            .min_h(px(TITLE_LINE))
                            .flex()
                            .items_center()
                            .gap(px(space::M))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(TITLE))
                                    .line_height(px(TITLE_LINE))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.foreground))
                                    .child(self.title),
                            )
                            .children(self.beside.map(|remark| div().flex_none().child(remark))),
                    )
                    .children(self.line.map(|line| {
                        div()
                            .truncate()
                            .text_size(px(LINE))
                            .line_height(px(LINE_HEIGHT))
                            .text_color(rgb(palette.secondary_text))
                            .child(line)
                    })),
            )
            .children((!self.actions.is_empty()).then(|| {
                div()
                    .flex_none()
                    .min_h(px(TITLE_LINE))
                    .flex()
                    .items_center()
                    .gap(px(space::S))
                    .children(self.actions)
            }))
    }
}

/// Something to do with the whole page: quiet, and as high as the name it stands beside. While
/// `busy` it can be seen, not pressed.
pub(crate) fn page_button(
    id: impl Into<ElementId>,
    glyph: IconName,
    label: impl Into<SharedString>,
    busy: bool,
    palette: &RytmThemePalette,
    glass: Option<GlassMode>,
) -> Stateful<Div> {
    let button = glass::plate(
        div()
            .id(id)
            .key_context(SHORTCUT_CONTEXT)
            .flex_none()
            .h(px(TITLE_LINE))
            .px(px(space::M))
            .rounded(px(f32::from(palette.radius.max(6))))
            .border_1(),
        glass,
        palette,
        Surface::Card,
        rgb(palette.panel),
        rgb(palette.border),
    )
    .flex()
    .items_center()
    .gap(px(space::S))
    .text_xs()
    .font_weight(FontWeight::MEDIUM)
    .text_color(rgb(palette.secondary_text))
    .child(icon(glyph).size(px(14.0)))
    .child(label.into());
    if busy {
        return button.opacity(0.6);
    }
    let bright = rgb(palette.foreground);
    let over = glass.map(|mode| glass::surface(palette, mode, Surface::Overlay));
    let hover = rgb(palette.hover);
    button.cursor_pointer().hover(move |s| match over {
        Some(frosted) => s.bg(frosted).text_color(bright),
        None => s.bg(hover).text_color(bright),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dialog_stays_off_the_dock_as_long_as_it_fits_above_it() {
        for width in [480.0, 639.0, 640.0, 1280.0, 2560.0] {
            for height in 400..=1_600 {
                let height = height as f32;
                let bars = Bars::in_window(width, height);
                let room = bars.room(height);
                let above_the_dock =
                    height - TITLEBAR_HEIGHT - dock::height(width) - 2.0 * space::L;
                if above_the_dock >= Bars::LOWEST_ROOM {
                    assert_eq!(room, above_the_dock, "{width}x{height}");
                } else {
                    assert_eq!(bars.bottom, 0.0, "{width}x{height}");
                }
                assert!(bars.top + room + bars.bottom < height, "{width}x{height}");
            }
        }
    }

    #[test]
    fn a_few_cards_share_the_row_without_growing_into_posters() {
        for width in 280..=3_000 {
            let frame = PageFrame::new(width as f32);
            for shown in 1..=12 {
                let (columns, card) = frame.few_cards(176.0, shown);
                assert!(
                    card <= PageFrame::LARGEST_CARD,
                    "{width}px, {shown} cards: {card}"
                );
                assert!(
                    columns <= frame.cards(176.0).0.max(1),
                    "{width}px, {shown} cards"
                );
                let row = columns as f32 * (card + frame.gutter) - frame.gutter;
                assert!(row <= frame.column, "{width}px, {shown} cards");
            }
        }
    }

    #[test]
    fn a_wider_page_never_has_less_room_at_its_sides_or_for_itself() {
        let mut before = PageFrame::new(280.0);
        for width in 281..=4_000 {
            let frame = PageFrame::new(width as f32);
            assert!(frame.margin >= before.margin, "{width}px");
            assert!(frame.gutter >= before.gutter, "{width}px");
            assert!(frame.section >= before.section, "{width}px");
            assert!(
                2.0 * frame.margin + frame.column <= width as f32 + 1.0,
                "{width}px"
            );
            // At a step the margins take at most what they grow by.
            assert!(frame.column >= before.column - 16.0, "{width}px");
            before = frame;
        }
    }

    #[test]
    fn parts_of_a_page_stand_further_apart_than_the_things_in_one_part() {
        for width in 280..=3_000 {
            let frame = PageFrame::new(width as f32);
            assert!(frame.section > frame.gutter, "{width}px");
            assert!(frame.section > frame.lead, "{width}px");
        }
    }

    #[test]
    fn a_full_hd_window_is_used_from_edge_to_edge_and_a_wider_one_keeps_the_page_in_its_middle() {
        let full_hd = PageFrame::new(1_920.0 - super::super::sidebar::SIDEBAR_WIDTH);
        assert_eq!((full_hd.margin, full_hd.column), (32.0, PageFrame::WIDEST));
        let wide = PageFrame::new(2_560.0 - super::super::sidebar::SIDEBAR_WIDTH);
        assert_eq!((wide.margin, wide.column), (352.0, PageFrame::WIDEST));
    }

    #[test]
    fn a_row_of_cards_ends_where_the_page_ends() {
        for width in 280..=3_000 {
            let frame = PageFrame::new(width as f32);
            for smallest in [132.0, 176.0, 240.0] {
                let (count, card) = frame.cards(smallest);
                let row = count as f32 * (card + frame.gutter) - frame.gutter;
                assert!(row <= frame.column, "{width}px: {row} of {}", frame.column);
                assert!(
                    frame.column - row < count as f32,
                    "{width}px leaves {} beside {count} cards",
                    frame.column - row
                );
                assert!(card >= smallest.min(frame.column).floor(), "{width}px");
            }
        }
    }
}
