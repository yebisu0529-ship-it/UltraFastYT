//! What fits in the mini window.
//!
//! The window cannot shrink below [`crate::app::MINI_SIZE`], so that size has to hold the title,
//! every control and a stretch of header to move the window by. Narrower sizes are planned too,
//! because the minimum is set elsewhere and may change.

/// Outer border of the window, each side.
const FRAME: f32 = 1.0;

/// The bar that moves the window, divider included.
pub(super) const HEADER_H: f32 = 24.0;
pub(super) const HEADER_PAD_X: f32 = 6.0;
pub(super) const RETURN_PAD_X: f32 = 4.0;
pub(super) const RETURN_CHIP: f32 = 16.0;
pub(super) const RETURN_GAP: f32 = 6.0;
pub(super) const CLOSE_W: f32 = 30.0;
const RETURN_ICON_W: f32 = 2.0 * RETURN_PAD_X + RETURN_CHIP;
const RETURN_LABEL_MAX_W: f32 = 104.0;
/// A page name cut shorter than this says nothing, so the button falls back to its icon.
const RETURN_LABEL_MIN_W: f32 = 28.0;
/// Header width that stays free to grab beside the return and close buttons.
const MIN_DRAG_W: f32 = 120.0;

pub(super) const BODY_PAD_X: f32 = 10.0;
pub(super) const BODY_GAP: f32 = 10.0;
/// `cover_sparks` keeps its particles within this distance of the cover block. With less room
/// beside the cover they would be cut at the window edge or drift over the title.
const PARTICLE_REACH: f32 = 9.0;
const _: () = assert!(BODY_PAD_X >= PARTICLE_REACH && BODY_GAP >= PARTICLE_REACH);
pub(super) const COVER: f32 = 58.0;
pub(super) const PEEK_W: f32 = 16.0;
const COVER_MIN_W: f32 = 196.0;
const PEEK_MIN_W: f32 = 250.0;
pub(super) const TITLE_LINE_H: f32 = 18.0;
pub(super) const SUB_LINE_H: f32 = 16.0;
pub(super) const TEXT_ROW_GAP: f32 = 4.0;

pub(super) const SIDE_BTN: f32 = 30.0;
pub(super) const PLAY_BTN: f32 = 34.0;
pub(super) const TRANSPORT_GAP: f32 = 2.0;
pub(super) const MUTE_BTN: f32 = 28.0;
/// Keeps a press meant for the mute button off the silent end of the rail.
pub(super) const VOLUME_GAP: f32 = 4.0;
/// Least air between the transport buttons and the volume.
const CLUSTER_GAP: f32 = 8.0;
const RAIL_ROW_W: f32 = 2.0 * SIDE_BTN
    + PLAY_BTN
    + 2.0 * TRANSPORT_GAP
    + CLUSTER_GAP
    + MUTE_BTN
    + VOLUME_GAP
    + crate::components::volume::CANVAS_WIDTH;

const STRIP_H: f32 = 12.0;
const SHORT_STRIP_H: f32 = 6.0;
const SHORT_WINDOW_H: f32 = 84.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CoverBlock {
    Hidden,
    Plain,
    /// With a sliver of the next cover behind it.
    Peek,
}

impl CoverBlock {
    pub(super) fn width(self) -> f32 {
        match self {
            Self::Hidden => 0.0,
            Self::Plain => COVER,
            Self::Peek => COVER + PEEK_W,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MiniLayout {
    pub(super) cover: CoverBlock,
    /// Whether the shared volume rail sits beside the mute button.
    pub(super) volume_rail: bool,
    /// Widest the page name on the return button may run. `None` leaves the button as its icon.
    pub(super) return_label_w: Option<f32>,
    pub(super) strip_h: f32,
}

/// Width left for the title and the controls beside the cover.
fn text_column_w(viewport_w: f32, cover: CoverBlock) -> f32 {
    let inner = viewport_w - 2.0 * FRAME - 2.0 * BODY_PAD_X;
    match cover {
        CoverBlock::Hidden => inner,
        shown => inner - shown.width() - BODY_GAP,
    }
}

impl MiniLayout {
    pub(super) fn plan(viewport_w: f32, viewport_h: f32, has_next: bool) -> Self {
        let fits_rail = |cover| text_column_w(viewport_w, cover) >= RAIL_ROW_W;
        let shows_cover = viewport_w >= COVER_MIN_W;
        let peek = shows_cover && has_next && viewport_w >= PEEK_MIN_W;
        // Volume is an operation and the sliver a preview, so the rail gets the room first.
        let (cover, volume_rail) = if !shows_cover {
            (CoverBlock::Hidden, fits_rail(CoverBlock::Hidden))
        } else if peek && fits_rail(CoverBlock::Peek) {
            (CoverBlock::Peek, true)
        } else if fits_rail(CoverBlock::Plain) {
            (CoverBlock::Plain, true)
        } else if peek {
            (CoverBlock::Peek, false)
        } else {
            (CoverBlock::Plain, false)
        };

        let label_room =
            viewport_w - 2.0 * FRAME - RETURN_ICON_W - RETURN_GAP - CLOSE_W - MIN_DRAG_W;
        let return_label_w =
            (label_room >= RETURN_LABEL_MIN_W).then(|| label_room.min(RETURN_LABEL_MAX_W));

        Self {
            cover,
            volume_rail,
            return_label_w,
            strip_h: if viewport_h < SHORT_WINDOW_H {
                SHORT_STRIP_H
            } else {
                STRIP_H
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::MINI_SIZE;

    fn smallest() -> (f32, f32) {
        (f32::from(MINI_SIZE.width), f32::from(MINI_SIZE.height))
    }

    /// Header width that moves the window however long the page name is: everything beside the
    /// return and close buttons.
    fn drag_w(layout: MiniLayout, viewport_w: f32) -> f32 {
        let label = layout.return_label_w.map_or(0.0, |w| RETURN_GAP + w);
        viewport_w - 2.0 * FRAME - RETURN_ICON_W - label - CLOSE_W
    }

    #[test]
    fn the_smallest_window_holds_every_control_and_names_where_it_returns_to() {
        let (w, h) = smallest();
        for has_next in [true, false] {
            let layout = MiniLayout::plan(w, h, has_next);
            assert!(layout.volume_rail);
            assert_eq!(layout.return_label_w, Some(RETURN_LABEL_MAX_W));
            assert_eq!(layout.strip_h, STRIP_H);
            assert_eq!(
                layout.cover,
                if has_next {
                    CoverBlock::Peek
                } else {
                    CoverBlock::Plain
                }
            );
        }
    }

    #[test]
    fn the_smallest_window_is_tall_enough_for_the_title_and_the_controls() {
        let (_, h) = smallest();
        let body = h - 2.0 * FRAME - HEADER_H - STRIP_H;
        assert!(body >= TITLE_LINE_H + SUB_LINE_H + TEXT_ROW_GAP + PLAY_BTN);
    }

    #[test]
    fn the_smallest_window_keeps_the_room_above_and_below_the_cover_for_its_particles() {
        // The body has always clipped the last pixel of their halo there.
        let (_, h) = smallest();
        let body = h - 2.0 * FRAME - HEADER_H - STRIP_H;
        assert!(body >= COVER + 2.0 * (PARTICLE_REACH - 1.0));
    }

    #[test]
    fn the_header_always_leaves_room_to_grab_the_window() {
        let (w, h) = smallest();
        for extra in 0..=600 {
            let w = w + extra as f32;
            let layout = MiniLayout::plan(w, h, true);
            assert!(drag_w(layout, w) >= MIN_DRAG_W, "{w}");
        }
        // Below the size the window can reach, the page name goes before the grab area does.
        let cramped = MiniLayout::plan(200.0, h, true);
        assert_eq!(cramped.return_label_w, None);
        assert!(drag_w(cramped, 200.0) >= MIN_DRAG_W);
    }

    #[test]
    fn a_narrower_window_gives_up_the_next_cover_before_the_volume_rail() {
        let (w, h) = smallest();
        let squeezed = MiniLayout::plan(w - 10.0, h, true);
        assert_eq!(
            (squeezed.cover, squeezed.volume_rail),
            (CoverBlock::Plain, true)
        );

        let no_rail = MiniLayout::plan(w - 30.0, h, true);
        assert_eq!(
            (no_rail.cover, no_rail.volume_rail),
            (CoverBlock::Peek, false)
        );
        assert_eq!(
            MiniLayout::plan(w - 30.0, h, false).cover,
            CoverBlock::Plain
        );

        let bare = MiniLayout::plan(180.0, h, true);
        assert_eq!((bare.cover, bare.volume_rail), (CoverBlock::Hidden, false));
    }

    #[test]
    fn a_rail_is_never_planned_into_a_row_it_would_overflow() {
        let (_, h) = smallest();
        for w in 0..=720 {
            let w = w as f32;
            for has_next in [true, false] {
                let layout = MiniLayout::plan(w, h, has_next);
                if layout.volume_rail {
                    assert!(text_column_w(w, layout.cover) >= RAIL_ROW_W, "{w}");
                }
            }
        }
    }

    #[test]
    fn a_short_window_thins_the_seek_strip() {
        let (w, _) = smallest();
        assert_eq!(MiniLayout::plan(w, 83.0, true).strip_h, SHORT_STRIP_H);
        assert_eq!(MiniLayout::plan(w, 84.0, true).strip_h, STRIP_H);
    }

    #[test]
    fn degenerate_sizes_plan_the_barest_window_without_panicking() {
        for size in [f32::NAN, f32::NEG_INFINITY, -20.0, 0.0, 0.5] {
            let layout = MiniLayout::plan(size, size, true);
            assert_eq!(layout.cover, CoverBlock::Hidden);
            assert!(!layout.volume_rail);
            assert_eq!(layout.return_label_w, None);
        }
        let endless = MiniLayout::plan(f32::INFINITY, f32::INFINITY, true);
        assert_eq!(
            (endless.cover, endless.volume_rail),
            (CoverBlock::Peek, true)
        );
        assert_eq!(endless.return_label_w, Some(RETURN_LABEL_MAX_W));
    }
}
