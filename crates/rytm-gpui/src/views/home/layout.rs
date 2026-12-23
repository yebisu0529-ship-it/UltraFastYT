//! How Home shares the width it is given between the cover, the text, Quick Picks and the cards.

use crate::components::page::PageFrame;

/// Quick Picks keep this width while they sit beside the hero in one column.
pub(super) const PICKS_WIDTH: f32 = 380.0;
/// Quick Picks fill their columns from top to bottom.
pub(super) const PICKS_PER_COLUMN: usize = 4;
/// Room on every side of the hero cover. The particles around the cover reach this far, so it
/// stays the same in every window.
pub(super) const HERO_PADDING: f32 = 20.0;
pub(super) const HERO_GAP: f32 = 20.0;

/// The hero keeps at least this much before Quick Picks move under it.
const HERO_MIN_WIDTH: f32 = 470.0;
/// The hero gives way to another column of Quick Picks down to this width. A song to press is
/// worth more than an empty card.
const HERO_BESIDE_COLUMNS: f32 = 480.0;
const HERO_MAX_WIDTH: f32 = 760.0;
const LARGE_HERO_FROM: f32 = 600.0;
const MAX_PICK_COLUMNS: usize = 4;
const PICK_COLUMN_MIN: f32 = 300.0;
/// Padding and border of the Quick Picks on glass, both sides together.
const PICKS_FRAME: f32 = 34.0;
const CARD_MIN_WIDTH: f32 = 176.0;
const NARROW_CARD_MIN_WIDTH: f32 = 132.0;
/// Narrower than this, a cover beside the title leaves the title no readable line.
const PORTRAIT_BELOW: f32 = 374.0;
const LARGE_COVER_FROM: f32 = 480.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct HomeLayout {
    pub frame: PageFrame,
    /// The hero puts its cover above its text, and Quick Pick actions get a line of their own.
    pub portrait: bool,
    /// Quick Picks sit under the hero instead of beside it.
    pub stack_picks: bool,
    pub pick_columns: usize,
    /// Set once Quick Picks have several columns beside it. They take the rest of the row.
    pub hero_width: Option<f32>,
    pub cover: f32,
    pub title_size: f32,
    /// Cards fill the row from edge to edge.
    pub card_columns: usize,
    pub card_width: f32,
}

impl HomeLayout {
    pub(super) fn new(content_width: f32, picks: usize) -> Self {
        let frame = PageFrame::new(content_width);
        let available = frame.column;
        let beside = |columns: usize| available - frame.gutter - picks_width(columns, &frame);
        let stack_picks = available < HERO_MIN_WIDTH + frame.gutter + PICKS_WIDTH;
        let columns = 2..=MAX_PICK_COLUMNS.min(picks.div_ceil(PICKS_PER_COLUMN));
        let pick_columns = columns
            .rev()
            .find(|&columns| {
                if stack_picks {
                    available >= picks_width(columns, &frame)
                } else {
                    beside(columns) >= HERO_BESIDE_COLUMNS
                }
            })
            .unwrap_or(1);
        let hero_width =
            (!stack_picks && pick_columns > 1).then(|| beside(pick_columns).min(HERO_MAX_WIDTH));
        let (cover, title_size) = if hero_width.is_some_and(|width| width >= LARGE_HERO_FROM) {
            (212.0, 32.0)
        } else if available >= LARGE_COVER_FROM {
            (148.0, 26.0)
        } else {
            (96.0, 20.0)
        };
        let card_min = if available < LARGE_COVER_FROM {
            NARROW_CARD_MIN_WIDTH
        } else {
            CARD_MIN_WIDTH
        };
        let (card_columns, card_width) = frame.cards(card_min);
        Self {
            frame,
            portrait: available < PORTRAIT_BELOW,
            stack_picks,
            pick_columns,
            hero_width,
            cover,
            title_size,
            card_columns,
            card_width,
        }
    }

    /// How many of `cards` a shelf shows. It leaves out a last row that would be mostly empty.
    pub(super) fn shelf_len(&self, cards: usize) -> usize {
        let last_row = cards % self.card_columns;
        if cards > self.card_columns && last_row * 2 < self.card_columns {
            cards - last_row
        } else {
            cards
        }
    }

    /// What decides how tall a shelf with this many cards is.
    pub(super) fn shape(&self, cards: usize) -> super::offscreen::Shape {
        (cards, self.card_columns, self.card_width as u32)
    }
}

fn picks_width(columns: usize, frame: &PageFrame) -> f32 {
    PICKS_FRAME + columns as f32 * (PICK_COLUMN_MIN + frame.gutter) - frame.gutter
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::MINI_SIZE, components::sidebar};

    /// The narrowest Home there is: the smallest window, with the sidebar folded to its rail.
    fn narrowest() -> f32 {
        let window = f32::from(MINI_SIZE.width);
        window - sidebar::width_for(window)
    }

    fn widths() -> impl Iterator<Item = f32> {
        (narrowest() as usize..=2_400).map(|width| width as f32)
    }

    fn hero_text_width(content_width: f32, picks: usize) -> f32 {
        let layout = HomeLayout::new(content_width, picks);
        let available = layout.frame.column;
        let hero = match layout.hero_width {
            Some(width) => width,
            None if layout.stack_picks => available,
            None => available - layout.frame.gutter - PICKS_WIDTH,
        };
        let inner = hero - 2.0 * HERO_PADDING;
        if layout.portrait {
            inner
        } else {
            inner - layout.cover - HERO_GAP
        }
    }

    #[test]
    fn the_hero_title_keeps_a_readable_column_in_every_window() {
        for width in widths() {
            for picks in [0, 5, 12, 20] {
                let text = hero_text_width(width, picks);
                assert!(text >= 216.0, "{width}px leaves the title {text}px");
            }
        }
    }

    #[test]
    fn widening_the_window_never_brings_a_stacked_layout_back() {
        let mut previous = HomeLayout::new(narrowest(), 12);
        assert!(previous.portrait && previous.stack_picks);
        for width in widths() {
            let layout = HomeLayout::new(width, 12);
            assert!(previous.portrait || !layout.portrait, "{width}px");
            assert!(previous.stack_picks || !layout.stack_picks, "{width}px");
            assert!(layout.cover >= previous.cover || layout.pick_columns > previous.pick_columns);
            assert!(!layout.portrait || layout.stack_picks, "{width}px");
            previous = layout;
        }
        assert!(!previous.portrait && !previous.stack_picks);
    }

    #[test]
    fn a_wide_window_shows_more_songs_to_press_instead_of_a_wider_hero() {
        let sidebar = sidebar::SIDEBAR_WIDTH;
        let usual = HomeLayout::new(1_280.0 - sidebar, 12);
        assert_eq!((usual.pick_columns, usual.hero_width), (1, None));

        let full_hd = HomeLayout::new(1_920.0 - sidebar, 12);
        assert_eq!(full_hd.pick_columns, 3, "all twelve picks are in reach");
        assert!(full_hd.hero_width >= Some(LARGE_HERO_FROM));
        assert_eq!(HomeLayout::new(1_536.0 - sidebar, 12).pick_columns, 2);
        assert_eq!(HomeLayout::new(1_920.0 - sidebar, 3).pick_columns, 1);

        let half_of_full_hd = HomeLayout::new(960.0 - sidebar, 12);
        assert!(half_of_full_hd.stack_picks);
        assert_eq!(
            half_of_full_hd.pick_columns, 2,
            "eight picks under the hero"
        );

        for width in widths() {
            let layout = HomeLayout::new(width, 20);
            let Some(hero) = layout.hero_width else {
                continue;
            };
            let panel = layout.frame.column - layout.frame.gutter - hero;
            assert!(
                panel >= picks_width(layout.pick_columns, &layout.frame),
                "{width}px"
            );
        }
    }

    #[test]
    fn cards_fill_the_row_and_no_shelf_ends_in_a_mostly_empty_one() {
        for width in widths() {
            let layout = HomeLayout::new(width, 12);
            let available = layout.frame.column;
            let columns = layout.card_columns as f32;
            let row = columns * layout.card_width + (columns - 1.0) * layout.frame.gutter;
            assert!(row <= available && available - row < columns, "{width}px");
            for cards in 0..=12 {
                let shown = layout.shelf_len(cards);
                let last_row = shown % layout.card_columns;
                assert!(shown <= cards && (shown > 0 || cards == 0));
                assert!(
                    shown <= layout.card_columns
                        || last_row == 0
                        || last_row * 2 >= layout.card_columns,
                    "{width}px, {cards} cards"
                );
            }
        }
    }
}
