//! Which controls the dock shows at a window width, and how its single row is shared out.
//!
//! The row is built around the middle of the window. As soon as there is room for it both sides
//! are equally wide, so the play button stands mid-window and the waveform is centred under it.

use crate::components::{page::space, volume::RailSize};

pub(super) const EDGE: f32 = space::L;
pub(super) const STACKED_EDGE: f32 = space::S;
pub(super) const ZONE_GAP: f32 = space::L;
pub(super) const COVER: f32 = 48.0;
/// From the cover to the title.
pub(super) const COVER_GAP: f32 = space::M;
/// From the title to its buttons.
pub(super) const TRACK_GAP: f32 = space::S;
pub(super) const TOOL_GAP: f32 = space::XS;
/// What the buttons for pages and the volume stand apart from what comes before them, on top of
/// [`TOOL_GAP`].
pub(super) const GROUP_GAP: f32 = space::S;
pub(super) const ICON_BUTTON: f32 = 28.0;
pub(super) const STEP_BUTTON: f32 = 32.0;
pub(super) const PLAY_BUTTON: f32 = 36.0;

/// Eight full-width glyphs at the 14px title size.
const TITLE_MIN: f32 = 112.0;
/// The clocks at both ends of the waveform, with their gaps.
#[cfg(test)]
const CLOCKS: f32 = 100.0;
/// Below this a longer waveform matters more than two even sides.
const CENTER_COMFORT: f32 = 400.0;
/// The badge that names the output, with its longest label.
const OUTPUT_LABEL: f32 = 132.0;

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

    pub(super) fn video_button(self) -> Option<VideoButton> {
        if self >= Self::Wide {
            Some(VideoButton::Labelled)
        } else if self >= Self::Volume {
            Some(VideoButton::Glyph)
        } else {
            None
        }
    }

    pub(super) fn navigation(self) -> bool {
        self >= Self::Navigation
    }

    /// What the buttons for pages stand apart from speed and sleep.
    pub(super) fn page_gap(self) -> f32 {
        if self >= Self::Wide { GROUP_GAP } else { 0.0 }
    }

    pub(super) fn volume_rail(self) -> Option<RailSize> {
        if self >= Self::Full {
            Some(RailSize::Dock)
        } else if self >= Self::Volume {
            Some(RailSize::Compact)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum VideoButton {
    Glyph,
    Labelled,
}

impl VideoButton {
    pub(super) fn width(self) -> f32 {
        match self {
            Self::Glyph => ICON_BUTTON,
            Self::Labelled => 64.0,
        }
    }
}

/// Everything of the left side but the title.
fn track_chrome(video: Option<VideoButton>) -> f32 {
    let video = video.map_or(0.0, |button| TOOL_GAP + button.width());
    COVER + COVER_GAP + TRACK_GAP + ICON_BUTTON + video
}

/// Usual width of the right-hand controls. The waveform gives way when the speed label or the
/// sleep countdown runs wider.
fn tools_width(layout: DockLayout) -> f32 {
    const SPEED: f32 = 36.0;

    let (mut items, mut width) = (4.0, SPEED + 3.0 * ICON_BUTTON);
    if layout.navigation() {
        items += 2.0;
        width += layout.page_gap() + 2.0 * ICON_BUTTON;
    }
    if let Some(rail) = layout.volume_rail() {
        items += 1.0;
        width += GROUP_GAP + rail.width();
    }
    width + (items - 1.0) * TOOL_GAP
}

/// How the single-row dock shares its width at one window size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DockRow {
    /// Cover, title and the track buttons.
    pub(super) left: f32,
    /// Transport and waveform, while the right-hand controls are at their usual width.
    pub(super) center: f32,
    /// What the right side keeps free before its controls.
    spare: f32,
}

impl DockRow {
    pub(super) fn plan(viewport_w: f32, layout: DockLayout, video: Option<VideoButton>) -> Self {
        let avail = viewport_w - 2.0 * (EDGE + ZONE_GAP);
        let tools = tools_width(layout);
        let least = track_chrome(video) + TITLE_MIN;
        // A bit less than half of the row up to 592, two fifths of it in a wide window.
        let wish = (avail * 0.46).min(592.0).max(avail * 0.4).min(720.0);
        let even = ((avail - wish) / 2.0).max(tools);
        let left = even.min(avail - tools - CENTER_COMFORT).max(least);
        let right = left.min(avail - left - CENTER_COMFORT).max(tools);
        Self {
            left,
            center: avail - left - right,
            spare: right - tools,
        }
    }

    /// Room for the output badge with its label.
    pub(super) fn output_label(self) -> Option<f32> {
        let room = self.spare - TOOL_GAP;
        (room >= OUTPUT_LABEL).then_some(room)
    }
}

/// How the transport row fits into the middle. The buttons for the next chorus and for the A-B
/// loop stand at its two ends, so the play button keeps its place when they come and go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Transport {
    pub(super) gap: f32,
    /// Whether the buttons at the ends can say what they do.
    pub(super) labels: bool,
}

impl Transport {
    pub(super) fn plan(center: f32) -> Self {
        const LABELLED: f32 = 96.0;
        let gap = if center < CENTER_COMFORT {
            space::XS
        } else {
            space::S
        };
        Self {
            gap,
            labels: Self { gap, labels: true }.end(center) >= LABELLED,
        }
    }

    fn width(self) -> f32 {
        2.0 * (ICON_BUTTON + STEP_BUTTON + 2.0 * self.gap) + PLAY_BUTTON
    }

    /// Free width at either end of the row.
    fn end(self, center: f32) -> f32 {
        (center - self.width()) / 2.0 - space::XS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight full-width glyphs at the 14px title size. The audit measured 36px at 760-919px.
    const READABLE_TITLE: f32 = 8.0 * 14.0;
    /// From here on both sides are even.
    const EVEN_FROM: u32 = 1056;

    #[derive(Debug)]
    struct Case {
        width: f32,
        video: Option<VideoButton>,
        row: DockRow,
    }

    impl Case {
        fn avail(&self) -> f32 {
            self.width - 2.0 * (EDGE + ZONE_GAP)
        }

        fn title(&self) -> f32 {
            self.row.left - track_chrome(self.video)
        }

        fn tools(&self) -> f32 {
            tools_width(DockLayout::for_width(self.width))
        }

        fn transport_offset(&self) -> f32 {
            self.row.left + self.row.center / 2.0 - self.avail() / 2.0
        }
    }

    /// The single row at `width`, with the video button and without it.
    fn cases(width: f32) -> Vec<Case> {
        let layout = DockLayout::for_width(width);
        let mut videos = vec![None];
        videos.extend(layout.video_button().map(Some));
        videos
            .into_iter()
            .map(|video| Case {
                width,
                video,
                row: DockRow::plan(width, layout, video),
            })
            .collect()
    }

    fn single_row_cases() -> impl Iterator<Item = Case> {
        (640..=2560).flat_map(|width| cases(width as f32))
    }

    #[test]
    fn each_tier_adds_controls_as_width_allows() {
        use DockLayout::*;

        let (short, long) = (Some(RailSize::Compact), Some(RailSize::Dock));
        let (glyph, labelled) = (Some(VideoButton::Glyph), Some(VideoButton::Labelled));
        for (width, layout, volume_rail, navigation, video) in [
            (360.0, Stacked, None, false, None),
            (639.0, Stacked, None, false, None),
            (640.0, Compact, None, false, None),
            (759.0, Compact, None, false, None),
            (760.0, Volume, short, false, glyph),
            (819.0, Volume, short, false, glyph),
            (820.0, Navigation, short, true, glyph),
            (919.0, Navigation, short, true, glyph),
            (920.0, Full, long, true, glyph),
            (1199.0, Full, long, true, glyph),
            (1200.0, Wide, long, true, labelled),
            (1920.0, Wide, long, true, labelled),
        ] {
            let actual = DockLayout::for_width(width);
            assert_eq!(actual, layout, "{width}px");
            assert_eq!(actual.volume_rail(), volume_rail, "{width}px");
            assert_eq!(actual.video_button(), video, "{width}px");
            assert_eq!(actual.navigation(), navigation, "{width}px");
        }
    }

    #[test]
    fn the_title_stays_readable_at_every_single_row_width() {
        for case in single_row_cases() {
            assert!(case.title() >= READABLE_TITLE, "{case:?}");
        }
    }

    #[test]
    fn the_row_is_filled_and_never_overflows() {
        for case in single_row_cases() {
            let rest = case.avail() - case.row.left - case.row.center - case.row.spare;
            assert!((rest - case.tools()).abs() < 0.01, "{case:?}");
            assert!(case.row.spare >= 0.0, "{case:?}");
        }
    }

    #[test]
    fn a_wider_window_never_shortens_the_waveform_or_the_title() {
        for width in 641..=2560 {
            let layout = DockLayout::for_width(width as f32);
            if layout != DockLayout::for_width((width - 1) as f32) {
                continue;
            }
            for (narrower, wider) in cases((width - 1) as f32)
                .iter()
                .zip(cases(width as f32).iter())
            {
                assert!(wider.row.center >= narrower.row.center - 0.01, "{wider:?}");
                assert!(wider.title() >= narrower.title() - 0.01, "{wider:?}");
            }
        }
    }

    #[test]
    fn the_play_button_stands_in_the_middle_of_the_window() {
        for case in single_row_cases() {
            let reach = Transport::plan(case.row.center).width() / 2.0;
            assert!(
                case.transport_offset().abs() <= reach,
                "{}px off centre: {case:?}",
                case.transport_offset()
            );
        }
        for case in (EVEN_FROM..=2560).flat_map(|width| cases(width as f32)) {
            assert!(case.transport_offset().abs() < 0.01, "{case:?}");
        }
    }

    #[test]
    fn the_waveform_keeps_room_between_its_clocks() {
        for case in single_row_cases() {
            assert!(case.row.center - CLOCKS >= 128.0, "{case:?}");
        }
        for case in cases(1280.0) {
            assert!(case.row.center - CLOCKS >= 440.0, "{case:?}");
            assert!(case.title() >= 160.0, "{case:?}");
        }
    }

    #[test]
    fn the_output_badge_waits_for_its_label_to_fit() {
        for (width, shown) in [(1280.0, false), (1535.0, false), (1536.0, true)] {
            for case in cases(width) {
                assert_eq!(case.row.output_label().is_some(), shown, "{case:?}");
            }
        }
    }

    #[test]
    fn the_ends_of_the_transport_row_never_reach_its_buttons() {
        for case in single_row_cases() {
            let transport = Transport::plan(case.row.center);
            assert!(transport.end(case.row.center) >= ICON_BUTTON, "{case:?}");
        }
        for width in 360..640 {
            let center = width as f32 - 2.0 * STACKED_EDGE;
            assert!(Transport::plan(center).end(center) >= ICON_BUTTON);
        }
        assert!(!Transport::plan(236.0).labels);
        assert!(Transport::plan(559.0).labels);
    }
}
