//! How Home shares the width it is given between the cover, the text and Quick Picks.

/// Quick Picks keep this width while they sit beside the hero.
pub(super) const PICKS_WIDTH: f32 = 380.0;
/// Space between the hero and Quick Picks, and between cards.
pub(super) const GAP: f32 = 16.0;
/// Room on every side of the hero cover. The particles around the cover reach this far, so it
/// stays the same in every window.
pub(super) const HERO_PADDING: f32 = 20.0;
pub(super) const HERO_GAP: f32 = 20.0;

/// The hero keeps at least this much before Quick Picks move under it.
const HERO_MIN_WIDTH: f32 = 470.0;
const PADDING: f32 = 24.0;
const NARROW_PADDING: f32 = 16.0;
/// Narrower than this, a cover beside the title leaves the title no readable line.
const PORTRAIT_BELOW: f32 = 374.0;
const LARGE_COVER_FROM: f32 = 480.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct HomeLayout {
    /// Page padding on each side.
    pub padding: f32,
    /// The hero puts its cover above its text, and Quick Pick actions get a line of their own.
    pub portrait: bool,
    /// Quick Picks sit under the hero instead of beside it.
    pub stack_picks: bool,
    pub cover: f32,
    pub title_size: f32,
}

impl HomeLayout {
    pub(super) fn new(content_width: f32) -> Self {
        // The page gives up padding only where the hero would otherwise have to stack.
        let padding = if content_width - 2.0 * PADDING < PORTRAIT_BELOW {
            NARROW_PADDING
        } else {
            PADDING
        };
        let available = content_width - 2.0 * padding;
        let large_cover = available >= LARGE_COVER_FROM;
        Self {
            padding,
            portrait: available < PORTRAIT_BELOW,
            stack_picks: available < HERO_MIN_WIDTH + GAP + PICKS_WIDTH,
            cover: if large_cover { 148.0 } else { 96.0 },
            title_size: if large_cover { 26.0 } else { 20.0 },
        }
    }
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

    fn hero_text_width(content_width: f32) -> f32 {
        let layout = HomeLayout::new(content_width);
        let available = content_width - 2.0 * layout.padding;
        let hero = if layout.stack_picks {
            available
        } else {
            available - GAP - PICKS_WIDTH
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
            let text = hero_text_width(width);
            assert!(text >= 216.0, "{width}px leaves the title {text}px");
        }
    }

    #[test]
    fn widening_the_window_never_brings_a_stacked_layout_back() {
        let mut previous = HomeLayout::new(narrowest());
        assert!(previous.portrait && previous.stack_picks);
        for width in widths() {
            let layout = HomeLayout::new(width);
            assert!(previous.portrait || !layout.portrait, "{width}px");
            assert!(previous.stack_picks || !layout.stack_picks, "{width}px");
            assert!(layout.cover >= previous.cover, "{width}px");
            assert!(!layout.portrait || layout.stack_picks, "{width}px");
            previous = layout;
        }
        assert!(!previous.portrait && !previous.stack_picks);
    }
}
