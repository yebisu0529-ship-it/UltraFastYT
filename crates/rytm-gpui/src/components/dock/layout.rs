//! Which controls the dock shows at a window width, and how its single row is shared out.

use crate::components::volume::RailSize;

pub(super) const EDGE: f32 = 16.0;
pub(super) const STACKED_EDGE: f32 = 8.0;
pub(super) const ZONE_GAP: f32 = 16.0;
pub(super) const COVER: f32 = 48.0;
pub(super) const TRACK_GAP: f32 = 10.0;
pub(super) const ICON_BUTTON: f32 = 28.0;
pub(super) const VIDEO_BUTTON: f32 = 58.0;
pub(super) const CENTER_MAX: f32 = 620.0;
pub(super) const TOOL_GAP: f32 = 4.0;
/// Fixed, so a change of output format relabels the badge without moving the scrubber.
pub(super) const OUTPUT_SLOT: f32 = 156.0;

/// Eight full-width glyphs at the 14px title size.
const TITLE_MIN: f32 = 112.0;
/// Past this the scrubber gains more from the width than the title does.
const TITLE_MAX: f32 = 240.0;
/// Scrubber width above which evening out the two sides matters more than a longer scrubber.
const CENTER_COMFORT: f32 = 400.0;

/// Each tier keeps what the one before it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum DockLayout {
    Stacked,
    Compact,
    /// The volume can be set. The buttons that open pages wait for more room, because the
    /// sidebar beside them opens the same pages.
    Volume,
    Navigation,
    Full,
    Wide,
}

impl DockLayout {
    pub(super) fn for_width(width: f32) -> Self {
        if width < 640.0 {
            Self::Stacked
        } else if width < 760.0 {
            Self::Compact
        } else if width < 820.0 {
            Self::Volume
        } else if width < 920.0 {
            Self::Navigation
        } else if width < 1200.0 {
            Self::Full
        } else {
            Self::Wide
        }
    }

    pub(super) fn video_button(self) -> bool {
        self >= Self::Volume
    }

    pub(super) fn navigation(self) -> bool {
        self >= Self::Navigation
    }

    pub(super) fn volume_rail(self) -> Option<RailSize> {
        if self >= Self::Full {
            Some(RailSize::Regular)
        } else if self >= Self::Volume {
            Some(RailSize::Compact)
        } else {
            None
        }
    }

    pub(super) fn output_badge(self) -> bool {
        self >= Self::Wide
    }
}

fn track_chrome(video_button: bool) -> f32 {
    let video = if video_button {
        TRACK_GAP + VIDEO_BUTTON
    } else {
        0.0
    };
    COVER + 2.0 * TRACK_GAP + ICON_BUTTON + video
}

/// Usual width of the right-hand controls. The scrubber takes up the difference when the speed
/// label or the sleep countdown runs wider.
fn tools_width(layout: DockLayout, output_slot: bool) -> f32 {
    const SPEED: f32 = 36.0;
    const SLEEP: f32 = 27.0;
    const DIVIDER: f32 = 5.0;

    let (mut items, mut width) = (4.0, SPEED + SLEEP + 2.0 * ICON_BUTTON);
    if layout.navigation() {
        items += 2.0;
        width += 2.0 * ICON_BUTTON;
    }
    if let Some(rail) = layout.volume_rail() {
        items += 1.0;
        width += rail.width();
        if rail == RailSize::Regular {
            items += 1.0;
            width += DIVIDER;
        }
    }
    if output_slot {
        items += 1.0;
        width += OUTPUT_SLOT;
    }
    width + (items - 1.0) * TOOL_GAP
}

/// How the single-row dock shares its width at one window size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DockRow {
    /// Cover, title and the track buttons.
    pub(super) left: f32,
    /// Transport and scrubber, while the right-hand controls are at their usual width.
    pub(super) center: f32,
}

impl DockRow {
    pub(super) fn plan(
        viewport_w: f32,
        layout: DockLayout,
        video_button: bool,
        output_slot: bool,
    ) -> Self {
        let avail = viewport_w - 2.0 * (EDGE + ZONE_GAP);
        let chrome = track_chrome(video_button);
        let tools = tools_width(layout, output_slot);
        let title = ((avail - chrome - tools) / 3.0).clamp(TITLE_MIN, TITLE_MAX);
        // The transport sits mid-window when the left zone is as wide as the tools, or wider
        // still once the scrubber has reached its cap.
        let mirrored = tools.max((avail - CENTER_MAX) / 2.0);
        let scrubber = if output_slot { 340.0 } else { CENTER_COMFORT };
        let left = (chrome + title).max(mirrored.min(avail - tools - scrubber));
        Self {
            left,
            center: (avail - left - tools).min(CENTER_MAX),
        }
    }
}

/// Whether the jump pill can keep its text without squeezing the scrubber.
pub(super) fn jump_label_fits(center: f32) -> bool {
    const CLOCKS: f32 = 100.0;
    const LABELLED_PILL: f32 = 96.0;
    const SCRUBBER_MIN: f32 = 140.0;
    center - CLOCKS - LABELLED_PILL >= SCRUBBER_MIN
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRANSPORT_GROUP: f32 = 182.0;
    /// Eight full-width glyphs at the 14px title size. The audit measured 36px at 760-919px.
    const READABLE_TITLE: f32 = 8.0 * 14.0;
    /// Where the audit saw the title stop growing in wide windows.
    const AUDITED_WIDE_TITLE: f32 = 132.0;

    #[derive(Debug)]
    struct Case {
        width: f32,
        video_button: bool,
        output_slot: bool,
        row: DockRow,
    }

    impl Case {
        fn avail(&self) -> f32 {
            self.width - 2.0 * (EDGE + ZONE_GAP)
        }

        fn title(&self) -> f32 {
            self.row.left - track_chrome(self.video_button)
        }

        fn tools(&self) -> f32 {
            tools_width(DockLayout::for_width(self.width), self.output_slot)
        }

        fn transport_offset(&self) -> f32 {
            self.row.left + self.row.center / 2.0 - self.avail() / 2.0
        }
    }

    /// Every way the single row can be dressed at `width`.
    fn cases(width: f32) -> Vec<Case> {
        let layout = DockLayout::for_width(width);
        let mut cases = Vec::new();
        for video_button in [false, true] {
            for output_slot in [false, true] {
                if (video_button && !layout.video_button())
                    || (output_slot && !layout.output_badge())
                {
                    continue;
                }
                cases.push(Case {
                    width,
                    video_button,
                    output_slot,
                    row: DockRow::plan(width, layout, video_button, output_slot),
                });
            }
        }
        cases
    }

    fn single_row_cases() -> impl Iterator<Item = Case> {
        (640..=2560).flat_map(|width| cases(width as f32))
    }

    #[test]
    fn each_tier_adds_controls_as_width_allows() {
        use DockLayout::*;

        let (short, full) = (Some(RailSize::Compact), Some(RailSize::Regular));
        for (width, layout, volume_rail, navigation, output_badge) in [
            (360.0, Stacked, None, false, false),
            (639.0, Stacked, None, false, false),
            (640.0, Compact, None, false, false),
            (759.0, Compact, None, false, false),
            (760.0, Volume, short, false, false),
            (819.0, Volume, short, false, false),
            (820.0, Navigation, short, true, false),
            (919.0, Navigation, short, true, false),
            (920.0, Full, full, true, false),
            (1199.0, Full, full, true, false),
            (1200.0, Wide, full, true, true),
            (1920.0, Wide, full, true, true),
        ] {
            let actual = DockLayout::for_width(width);
            assert_eq!(actual, layout, "{width}px");
            assert_eq!(actual.volume_rail(), volume_rail, "{width}px");
            assert_eq!(actual.video_button(), volume_rail.is_some(), "{width}px");
            assert_eq!(actual.navigation(), navigation, "{width}px");
            assert_eq!(actual.output_badge(), output_badge, "{width}px");
        }
    }

    #[test]
    fn the_title_stays_readable_at_every_single_row_width() {
        for case in single_row_cases() {
            assert!(case.title() >= READABLE_TITLE, "{case:?}");
        }
    }

    #[test]
    fn spare_width_reaches_the_title_instead_of_sitting_empty() {
        for case in single_row_cases() {
            let spare = case.avail() - case.row.left - case.row.center - case.tools();
            assert!(spare > -0.01, "the row overflows: {case:?}");
            if case.row.center < CENTER_MAX {
                assert!(spare < 0.01, "{spare}px left unused: {case:?}");
            } else {
                assert!(case.row.left >= case.tools(), "{case:?}");
            }
        }
        for width in 1200..=2560 {
            for (narrower, wider) in cases((width - 1).max(1200) as f32)
                .iter()
                .zip(cases(width as f32).iter())
            {
                assert!(wider.title() > AUDITED_WIDE_TITLE, "{wider:?}");
                assert!(wider.title() >= narrower.title(), "{wider:?}");
            }
        }
        for case in cases(1920.0) {
            assert!(case.title() >= 2.0 * AUDITED_WIDE_TITLE, "{case:?}");
        }
    }

    #[test]
    fn mid_window_always_falls_inside_the_transport_buttons() {
        for case in single_row_cases() {
            assert!(
                case.transport_offset().abs() <= TRANSPORT_GROUP / 2.0,
                "{}px off centre: {case:?}",
                case.transport_offset()
            );
        }
        let centred = [1600.0, 1920.0, 2560.0]
            .into_iter()
            .flat_map(cases)
            .chain(cases(1440.0).into_iter().filter(|case| case.output_slot));
        for case in centred {
            assert!(case.transport_offset().abs() < 0.01, "{case:?}");
        }
    }

    #[test]
    fn the_scrubber_keeps_room_between_its_clocks() {
        const CLOCKS: f32 = 100.0;
        const SHORTEST_SCRUBBER: f32 = 120.0;
        for case in single_row_cases() {
            assert!(case.row.center >= TRANSPORT_GROUP, "{case:?}");
            assert!(case.row.center - CLOCKS >= SHORTEST_SCRUBBER, "{case:?}");
            assert!(case.row.center <= CENTER_MAX, "{case:?}");
        }
    }

    #[test]
    fn the_jump_label_yields_to_the_scrubber_in_tight_rows() {
        let tight = DockRow::plan(640.0, DockLayout::Compact, false, false);
        let roomy = DockRow::plan(1600.0, DockLayout::Wide, true, true);
        assert!(!jump_label_fits(tight.center));
        assert!(jump_label_fits(roomy.center));
        assert!(jump_label_fits(360.0 - 2.0 * STACKED_EDGE));
    }
}
