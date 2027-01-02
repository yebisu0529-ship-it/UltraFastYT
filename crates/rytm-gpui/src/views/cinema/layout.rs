//! How the YouTube pages share the room they are given: the lists of videos, and the page of one
//! video.

use crate::components::page::{PageFrame, space};

/// The picture of a video in a list is at least this wide.
const CARD: f32 = 240.0;
/// What the name of a page keeps of its line. The longest names, "登録チャンネル" and
/// "Subscriptions", need about 170.
const NAME_ROOM: f32 = 200.0;
/// From this width on the search stands in the line of the page's name.
const SEARCH_BESIDE_FROM: f32 = 720.0;
const SEARCH_WIDEST: f32 = 480.0;
/// A search field shorter than this cuts most of what people look for.
const SEARCH_NARROWEST: f32 = 280.0;
/// The Shorts switch in either language, and the gap before it.
const SHORTS_ROOM: f32 = 128.0;
/// The five lists side by side as one switch, in either language.
const TABS_IN_ONE_PIECE: f32 = 420.0;

/// Videos as cards in rows that end where their column ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cards {
    pub columns: usize,
    pub width: f32,
    /// Between two cards beside each other.
    pub gutter: f32,
}

impl Cards {
    /// Between two rows. It is wider than anything inside a card, so the words under a picture do
    /// not seem to belong to the picture that follows.
    pub(super) fn row_gap(&self) -> f32 {
        self.gutter + space::XS
    }

    fn of(frame: &PageFrame) -> Self {
        let (columns, width) = frame.cards(CARD);
        Self {
            columns,
            width,
            gutter: frame.gutter,
        }
    }
}

/// A list of videos: Home, Subscriptions, Watch later and Search.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ListLayout {
    pub frame: PageFrame,
    /// The search stands beside the name of the page. Otherwise it has the line under it.
    pub search_beside: bool,
    /// The search field together with its button.
    pub search: f32,
    /// The Shorts switch stands beside the search. Otherwise it stands in the line of the first
    /// heading, because the search needs all of its own.
    pub shorts_beside: bool,
    /// The lists to go to, which a window without its sidebar shows on the page, fit in one
    /// switch. Otherwise they are chips, which wrap.
    pub tabs_in_one_piece: bool,
    pub cards: Cards,
}

impl ListLayout {
    /// `shorts` says whether the page has a Shorts switch to place.
    pub(super) fn new(content_width: f32, shorts: bool) -> Self {
        let frame = PageFrame::new(content_width);
        let search_beside = content_width >= SEARCH_BESIDE_FROM;
        let room = if search_beside {
            frame.column - NAME_ROOM - space::L
        } else {
            frame.column
        };
        let shorts_beside = shorts && room - SHORTS_ROOM >= SEARCH_NARROWEST;
        let search = if shorts_beside {
            room - SHORTS_ROOM
        } else {
            room
        };
        Self {
            frame,
            search_beside,
            search: search.clamp(0.0, SEARCH_WIDEST),
            shorts_beside,
            tabs_in_one_piece: frame.column >= TABS_IN_ONE_PIECE,
            cards: Cards::of(&frame),
        }
    }
}

/// From this width on a second pane stands beside the video.
const PANE_FROM: f32 = 1_200.0;
const PANE_NARROWEST: f32 = 360.0;
const PANE_WIDEST: f32 = 412.0;
/// The pane's share of the page between those two.
const PANE_SHARE: f32 = 0.25;
/// A video is never lower than this, however low the window is.
pub(super) const VIDEO_LOWEST: f32 = 160.0;
/// The controls stand in one row from this width on. In a low window the video is narrower than
/// that, and its controls are not.
const CONTROLS_ROW: f32 = 560.0;

/// The page of one video in its usual view. Theater mode and fullscreen give the video the whole
/// width instead.
///
/// The video is as large as the window allows and keeps its shape: its width follows from the
/// height that is left for it, so no bars stand beside the picture. A page that is narrower than
/// the window for that reason stays in the middle. Unlike the other pages, this one does not
/// stop growing at [`PageFrame::WIDEST`]: a larger window shows a larger video.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WatchPlan {
    /// Free room on both sides of the page.
    pub margin: f32,
    /// Free room above the video.
    pub top: f32,
    /// Between the video and the pane.
    pub gutter: f32,
    /// The width of the video, its controls and what is said about it. Only in a low window
    /// something is left free beside the picture.
    pub video: f32,
    /// The pane beside the video with what comes next and the comments. `None` puts them under
    /// the video.
    pub pane: Option<f32>,
}

/// What a page keeps free at its sides when it does not stop growing in a wide window.
fn side(frame: &PageFrame) -> f32 {
    frame.margin.min(space::XXL)
}

impl WatchPlan {
    /// `height` is what the page has from its top to its bottom, and `under` what has to stay in
    /// view under the video: its controls, and its name.
    pub(super) fn new(content_width: f32, height: f32, under: f32) -> Self {
        let frame = PageFrame::new(content_width);
        let side = side(&frame);
        let widest = (content_width - 2.0 * side).max(0.0);
        let pane = (content_width >= PANE_FROM).then(|| {
            (widest * PANE_SHARE)
                .clamp(PANE_NARROWEST, PANE_WIDEST)
                .floor()
        });
        let beside = pane.map_or(0.0, |pane| frame.gutter + pane);
        // Without a pane beside it the video starts higher, and more is seen of what is under it.
        let top = if pane.is_some() { frame.top } else { space::M };
        let tallest = (height - top - under).max(VIDEO_LOWEST);
        let room = widest - beside;
        let video = room.min((tallest * 16.0 / 9.0).floor().max(CONTROLS_ROW));
        let page = video + beside;
        Self {
            margin: ((content_width - page) / 2.0).floor().max(side),
            top,
            gutter: frame.gutter,
            video,
            pane,
        }
    }

    /// The related videos under the video, as cards in its width.
    pub(super) fn cards(&self, content_width: f32) -> Cards {
        Cards::of(&PageFrame {
            column: self.video,
            ..PageFrame::new(content_width)
        })
    }
}

/// The page of one video in theater mode: the video has the whole width, and what stands under
/// it is as wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TheaterPlan {
    /// Free room on both sides of the controls and of what is said about the video.
    pub margin: f32,
    /// The related videos under the video.
    pub cards: Cards,
}

impl TheaterPlan {
    pub(super) fn new(content_width: f32) -> Self {
        let frame = PageFrame::new(content_width);
        let margin = side(&frame);
        let cards = Cards::of(&PageFrame {
            column: (content_width - 2.0 * margin).max(0.0),
            ..frame
        });
        Self { margin, cards }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::MINI_SIZE,
        components::{sidebar, titlebar::TITLEBAR_HEIGHT},
    };

    /// What stays in view under the video: its controls, its name and who made it.
    const UNDER: f32 = super::super::CONTROLS_HEIGHT + super::super::ABOUT_IN_VIEW;
    const TITLE_BAR: f32 = TITLEBAR_HEIGHT;

    /// The narrowest page there is: the smallest window, with the sidebar folded to its rail.
    fn narrowest() -> usize {
        let window = f32::from(MINI_SIZE.width);
        (window - sidebar::width_for(window)) as usize
    }

    fn content(window: f32) -> f32 {
        window - sidebar::width_for(window)
    }

    /// The page of a video in a window of this size, with the sidebar and the title bar.
    fn in_window(width: f32, height: f32) -> WatchPlan {
        WatchPlan::new(content(width), height - TITLE_BAR, UNDER)
    }

    fn heights() -> impl Iterator<Item = f32> {
        (300..=1_600).step_by(20).map(|height| height as f32)
    }

    #[test]
    fn the_search_never_takes_the_room_of_the_pages_name_or_leaves_the_page() {
        for width in narrowest()..=3_000 {
            for shorts in [false, true] {
                let list = ListLayout::new(width as f32, shorts);
                assert!(list.search <= SEARCH_WIDEST, "{width}px");
                assert!(
                    list.search >= SEARCH_NARROWEST,
                    "{width}px: {}",
                    list.search
                );
                let beside = if list.shorts_beside {
                    list.search + SHORTS_ROOM
                } else {
                    list.search
                };
                assert!(beside <= list.frame.column, "{width}px");
                if list.search_beside {
                    assert!(
                        list.frame.column - beside - space::L >= NAME_ROOM,
                        "{width}px leaves the name {}",
                        list.frame.column - beside
                    );
                }
                assert!(shorts || !list.shorts_beside, "{width}px");
            }
        }
    }

    #[test]
    fn a_wider_window_never_sends_the_search_or_the_shorts_switch_back_down() {
        let mut before = ListLayout::new(narrowest() as f32, true);
        assert!(!before.search_beside && !before.shorts_beside);
        for width in narrowest()..=3_000 {
            let list = ListLayout::new(width as f32, true);
            assert!(list.search_beside || !before.search_beside, "{width}px");
            assert!(list.shorts_beside || !before.shorts_beside, "{width}px");
            assert!(list.cards.columns >= before.cards.columns, "{width}px");
            before = list;
        }
        assert!(before.search_beside && before.shorts_beside);
    }

    #[test]
    fn the_lists_in_the_windows_the_pages_are_judged_at() {
        let at = |window: f32| ListLayout::new(content(window), true);
        // 480 and 640 wide: the search has the line under the name for itself.
        for window in [480.0, 640.0] {
            let list = at(window);
            assert!(!list.search_beside && !list.shorts_beside, "{window}px");
            assert_eq!((list.search, list.cards.columns), (list.frame.column, 1));
        }
        let small = at(960.0);
        assert!(small.search_beside && small.shorts_beside);
        assert_eq!((small.cards.columns, small.cards.width), (2, 336.0));
        let first_start = at(1_280.0);
        assert_eq!(first_start.search, SEARCH_WIDEST);
        assert_eq!(
            (first_start.cards.columns, first_start.cards.width),
            (4, 240.0)
        );
        assert_eq!(at(1_536.0).cards.columns, 4);
        // No more videos in a row at 2560 than at 1920, and never nine.
        assert_eq!(at(1_920.0).cards.columns, 6);
        assert_eq!(at(2_560.0).cards, at(1_920.0).cards);
    }

    #[test]
    fn a_second_pane_stands_beside_the_video_from_1200_on() {
        for width in narrowest()..=3_000 {
            for height in heights() {
                let plan = WatchPlan::new(width as f32, height, UNDER);
                assert_eq!(plan.pane.is_some(), width >= 1_200, "{width}x{height}");
                let beside = plan.pane.map_or(0.0, |pane| {
                    assert!(
                        (PANE_NARROWEST..=PANE_WIDEST).contains(&pane),
                        "{width}x{height}"
                    );
                    plan.gutter + pane
                });
                let page = 2.0 * plan.margin + plan.video + beside;
                assert!(
                    page <= width as f32 && width as f32 - page < 2.0,
                    "{width}x{height}: the page is {page} wide"
                );
            }
        }
    }

    #[test]
    fn no_bars_stand_beside_the_picture_and_no_room_for_it_is_left_unused() {
        for width in narrowest()..=3_000 {
            for height in heights() {
                let plan = WatchPlan::new(width as f32, height, UNDER);
                let room = (height - plan.top - UNDER).max(VIDEO_LOWEST);
                let tall = plan.video * 9.0 / 16.0;
                assert!(
                    tall <= room || plan.video <= CONTROLS_ROW,
                    "{width}x{height}: {tall} of {room}"
                );
                // Either the height or the width is used up.
                let side = side(&PageFrame::new(width as f32));
                assert!(
                    room - tall < 1.0 || plan.margin == side,
                    "{width}x{height}: {} beside a video {tall} high in {room}",
                    plan.margin
                );
            }
        }
    }

    #[test]
    fn a_low_window_makes_the_picture_smaller_and_keeps_its_controls_in_one_row() {
        for width in [736.0, 1_056.0, 1_312.0, 1_696.0, 2_336.0] {
            for height in (240..=600).step_by(20) {
                let plan = WatchPlan::new(width, height as f32, UNDER);
                assert!(
                    plan.video >= CONTROLS_ROW,
                    "{width}x{height}: {}",
                    plan.video
                );
            }
        }
    }

    #[test]
    fn a_larger_window_never_shows_a_smaller_video_in_the_same_layout() {
        for height in [500.0, 776.0, 996.0, 1_356.0] {
            let mut before = WatchPlan::new(narrowest() as f32, height, UNDER);
            for width in narrowest()..=3_000 {
                let plan = WatchPlan::new(width as f32, height, UNDER);
                if plan.pane.is_some() == before.pane.is_some() {
                    // At a step the margins take at most what they grow by.
                    assert!(plan.video >= before.video - 16.0, "{width}x{height}");
                }
                assert!(plan.pane >= before.pane, "{width}x{height}");
                before = plan;
            }
        }
        for width in [436.0, 736.0, 1_056.0, 1_312.0, 1_696.0, 2_336.0] {
            let mut before = WatchPlan::new(width, 300.0, UNDER);
            for height in heights() {
                let plan = WatchPlan::new(width, height, UNDER);
                assert!(plan.video >= before.video, "{width}x{height}");
                before = plan;
            }
        }
    }

    #[test]
    fn the_video_in_the_windows_the_pages_are_judged_at() {
        // The page begins on the line of the other pages, and the video takes all it is given.
        for (window, height, video, pane) in [
            (960.0, 1_000.0, 688.0, None),
            (1_280.0, 820.0, 1_008.0, None),
            (1_536.0, 864.0, 864.0, Some(360.0)),
            (1_920.0, 1_040.0, 1_200.0, Some(408.0)),
        ] {
            let plan = in_window(window, height);
            assert_eq!((plan.video, plan.pane), (video, pane), "{window}px");
            assert_eq!(
                plan.margin,
                PageFrame::new(content(window)).margin,
                "{window}px"
            );
        }
        // A window larger than the other pages grow to shows a larger video.
        let largest = in_window(2_560.0, 1_400.0);
        assert_eq!(
            (largest.margin, largest.video, largest.pane),
            (32.0, 1_836.0, Some(412.0))
        );
        // 480 and 640 wide.
        assert_eq!(in_window(480.0, 760.0).video, 404.0);
        assert_eq!(in_window(640.0, 760.0).video, 384.0);
    }

    #[test]
    fn a_window_too_low_for_its_width_keeps_the_page_in_its_middle() {
        // Full HD wide and 700 high: the height decides how large the video is.
        let low = in_window(1_920.0, 700.0);
        let room = 700.0 - TITLE_BAR - low.top - UNDER;
        assert_eq!(low.video, (room * 16.0 / 9.0).floor());
        assert_eq!(low.pane, Some(408.0));
        assert!(low.margin > 200.0, "{}", low.margin);
        // A laptop screen: one column, and still no bars.
        let laptop = in_window(1_366.0, 768.0);
        assert_eq!(laptop.pane, None);
        assert!(laptop.video * 9.0 / 16.0 <= 768.0 - TITLE_BAR - laptop.top - UNDER);
        assert!(laptop.margin > 24.0);
    }

    #[test]
    fn theater_mode_uses_the_whole_width_under_the_video_too() {
        for width in narrowest()..=3_000 {
            let theater = TheaterPlan::new(width as f32);
            assert!(theater.margin <= space::XXL, "{width}px");
            let room = width as f32 - 2.0 * theater.margin;
            let cards = theater.cards;
            let row = cards.columns as f32 * (cards.width + cards.gutter) - cards.gutter;
            assert!(
                row <= room && room - row < cards.columns as f32,
                "{width}px: {row} of {room}"
            );
        }
        // A window without the sidebar, as wide as a 2560 screen.
        assert_eq!(TheaterPlan::new(2_560.0).cards.columns, 9);
    }

    #[test]
    fn the_related_videos_under_the_video_fill_its_width() {
        for width in narrowest()..1_200 {
            for height in [500.0, 776.0, 996.0] {
                let plan = WatchPlan::new(width as f32, height, UNDER);
                let cards = plan.cards(width as f32);
                let row = cards.columns as f32 * (cards.width + cards.gutter) - cards.gutter;
                assert!(
                    row <= plan.video && plan.video - row < cards.columns as f32,
                    "{width}x{height}: {row} of {}",
                    plan.video
                );
            }
        }
    }
}
