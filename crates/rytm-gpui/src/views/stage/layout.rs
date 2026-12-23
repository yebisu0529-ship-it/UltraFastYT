//! How the stage shares its window between the track panel and the lyrics.
//!
//! Side by side, the lyrics always get a full-height column. Stacked, the cover flow, A-B loop,
//! song arc and analyzer come first, so a short window pushes the lyrics off screen. A stage that
//! short opens on one row of still art and title instead, and that row brings the full panel
//! back.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Global, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, div, img, px, rgb,
};
use gpui_component::{
    Sizable, StyledExt,
    button::{Button, ButtonVariants},
    tooltip::Tooltip,
};
use rytm_core::Track;

use super::active_palette;
use crate::{
    app::UltraFastApp,
    components::{
        names::{self, Credit},
        page::{PageFrame, space},
    },
    i18n::Text,
    icons::{IconName, icon},
};

/// Below this content width the lyrics sit under the track panel instead of beside it.
const STACKED_BELOW_W: f32 = 740.0;
/// Title bar and dock, which focus mode and fullscreen hide.
const CHROME_H: f32 = crate::components::titlebar::TITLEBAR_HEIGHT + 74.0;
pub(super) const QUEUE_MIN_WIDTH: f32 = 1200.0;
/// Cover flow with its reflection, title block, A-B loop, song arc, analyzer and mode pills.
const FULL_HERO_H: f32 = 640.0;
/// Toolbar and about six lyric rows: what the full panel must leave free to stay the default.
const LYRICS_COMFORT_H: f32 = 300.0;
const STACKED_LYRICS_H: f32 = 360.0;
const LYRICS_TOOLBAR_H: f32 = 40.0;
/// The still art takes this share of the stage height, within the limits below.
const COMPACT_ART_SHARE: f32 = 0.13;
const COMPACT_ART_MIN: f32 = 64.0;
const COMPACT_ART_MAX: f32 = 96.0;
const COMPACT_TRANSPORT_H: f32 = 38.0;
const COMPACT_ROW_GAP: f32 = space::S;

/// Toolbar and about three lyric rows. A stage shorter than this scrolls instead of squeezing.
const COMPACT_LYRICS_MIN_H: f32 = 220.0;
/// Narrower headers keep the switch as an icon so the title has room.
const SWITCH_LABEL_MIN_W: f32 = 420.0;

/// The window space the stage lays itself out in.
#[derive(Clone, Copy, Debug)]
pub(super) struct StageSpace {
    /// Window width left of the sidebar.
    pub content_w: f32,
    pub viewport_h: f32,
    /// Focus mode and fullscreen hide the title bar and the dock.
    pub chrome_hidden: bool,
    pub inline_queue: bool,
    /// Kinetic lyrics are selected and the track has timed lines.
    pub kinetic_timed: bool,
    /// Height of the side-by-side track pane as last painted, 0 before that.
    pub measured_pane_h: f32,
    pub full_hero_requested: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum HeroDensity {
    /// Cover flow, A-B loop, song arc, analyzer and visualizer modes.
    Full,
    /// One row of still art and title, `art` pixels tall.
    Compact { art: f32 },
}

/// How the lyrics panel takes its size from the stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum LyricsFit {
    /// A fixed-width column beside the track panel.
    Column,
    /// The whole stage, for kinetic lyrics in focus mode.
    Stage,
    /// A fixed height under the full track panel. The stage scrolls to reach it.
    Below { height: f32 },
    /// Whatever the compact header leaves, down to `min_h`.
    Rest { min_h: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct StagePlan {
    pub stacked: bool,
    pub full_kinetic_focus: bool,
    pub stage_pad: f32,
    pub margin: f32,
    pub queue_w: f32,
    gutter: f32,
    pub container_w: f32,
    pub hero_col_w: f32,
    pub pane_h: f32,
    pub hero: HeroDensity,
    /// The stacked stage is too short for the full track panel above readable lyrics, so it
    /// offers the switch between the two.
    pub cramped: bool,
    pub lyrics_fit: LyricsFit,
    pub lyrics_col_w: f32,
    /// Planned height of the lyrics body, for sizing kinetic type and the list before its first
    /// paint.
    pub lyrics_col_h: f32,
    compact_header_h: f32,
}

impl StagePlan {
    pub(super) fn new(space: StageSpace) -> Self {
        let width = space.content_w.max(280.0);
        let stage_h = space.viewport_h.max(360.0);
        let stacked = width < STACKED_BELOW_W;
        let frame = PageFrame::new(width);
        let full_kinetic_focus = !stacked && space.chrome_hidden && space.kinetic_timed;
        let (stage_pad, margin, gutter) = if full_kinetic_focus {
            (0.0, 0.0, 0.0)
        } else {
            (frame.margin.min(space::XXL), frame.margin, frame.gutter)
        };
        let queue_w = if space.inline_queue && width >= QUEUE_MIN_WIDTH && !space.chrome_hidden {
            (frame.column * 0.25).clamp(320.0, 384.0).round()
        } else {
            0.0
        };
        let container_w = if full_kinetic_focus {
            width
        } else if queue_w > 0.0 {
            frame.column - queue_w - gutter
        } else {
            frame.column
        };
        let hero_col_w = if stacked {
            container_w
        } else if full_kinetic_focus {
            0.0
        } else if queue_w > 0.0 {
            (frame.column * 0.25 + 136.0).round()
        } else {
            ((container_w - gutter) * 0.5).round().min(680.0)
        };
        let lyrics_col_w = if stacked {
            container_w
        } else {
            container_w - hero_col_w - gutter
        };
        let chrome_h = if space.chrome_hidden { 0.0 } else { CHROME_H };
        // The pane is only painted side by side, so a stacked stage would read a stale height.
        let pane_h = if !stacked && space.measured_pane_h > 64.0 {
            space.measured_pane_h
        } else {
            (stage_h - chrome_h - 2.0 * stage_pad).max(320.0)
        };

        let cramped = stacked && pane_h < FULL_HERO_H + gutter + LYRICS_COMFORT_H;
        let compact_art = (pane_h * COMPACT_ART_SHARE)
            .clamp(COMPACT_ART_MIN, COMPACT_ART_MAX)
            .round();
        let compact_header_h = compact_art
            + if space.chrome_hidden {
                COMPACT_ROW_GAP + COMPACT_TRANSPORT_H
            } else {
                0.0
            };
        let hero = if cramped && !space.full_hero_requested {
            HeroDensity::Compact { art: compact_art }
        } else {
            HeroDensity::Full
        };
        let (lyrics_fit, lyrics_col_h) = if full_kinetic_focus {
            (LyricsFit::Stage, stage_h.max(280.0))
        } else if !stacked {
            (LyricsFit::Column, pane_h.max(280.0))
        } else if hero == HeroDensity::Full {
            (
                LyricsFit::Below {
                    height: STACKED_LYRICS_H,
                },
                STACKED_LYRICS_H - LYRICS_TOOLBAR_H,
            )
        } else {
            let rest = (pane_h - compact_header_h - gutter).max(COMPACT_LYRICS_MIN_H);
            (
                LyricsFit::Rest {
                    min_h: COMPACT_LYRICS_MIN_H,
                },
                rest - LYRICS_TOOLBAR_H,
            )
        };

        Self {
            stacked,
            full_kinetic_focus,
            stage_pad,
            margin,
            queue_w,
            gutter,
            container_w,
            hero_col_w,
            pane_h,
            hero,
            cramped,
            lyrics_fit,
            lyrics_col_w,
            lyrics_col_h,
            compact_header_h,
        }
    }

    /// Space between the track panel and the lyrics.
    pub(super) fn gap(&self) -> f32 {
        self.gutter
    }

    /// Height the compact stage needs. A shorter window scrolls instead of squeezing the lyrics.
    pub(super) fn compact_min_h(&self) -> f32 {
        self.compact_header_h + self.gutter + COMPACT_LYRICS_MIN_H
    }
}

/// Whether the listener opened the full track panel on a cramped stage. It lasts for the session
/// and is not saved.
#[derive(Default)]
struct FullHeroChoice(bool);

impl Global for FullHeroChoice {}

pub(super) fn full_hero_requested(cx: &Context<UltraFastApp>) -> bool {
    cx.try_global::<FullHeroChoice>()
        .is_some_and(|choice| choice.0)
}

fn choose_full_hero(open: bool, cx: &mut Context<UltraFastApp>) {
    cx.default_global::<FullHeroChoice>().0 = open;
    cx.notify();
}

fn hero_switch(
    id: &'static str,
    glyph: IconName,
    label: &'static str,
    tip: SharedString,
    labelled: bool,
) -> Button {
    Button::new(id)
        .small()
        .compact()
        .rounded_full()
        .icon(icon(glyph))
        .map(|button| {
            if labelled {
                button.label(label)
            } else {
                button.ghost()
            }
        })
        .accessibility_label(tip.clone())
        .tooltip(tip)
}

/// The way back from the full track panel to the lyrics, shown on a cramped stage.
pub(super) fn render_lyrics_first_switch(
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    let store = &app.store;
    let tip = store.t(
        "Shrink the art so the lyrics fill the stage",
        "アートを小さくして歌詞を広く表示",
    );
    div().w_full().flex().justify_end().child(
        hero_switch(
            "stage-hero-collapse",
            IconName::ChevronUp,
            store.t("Lyrics first", "歌詞を優先"),
            tip.into(),
            true,
        )
        .on_click(cx.listener(|_, _, _, cx| choose_full_hero(false, cx))),
    )
}

pub(super) struct CompactTrack<'a> {
    pub track: Option<&'a Track>,
    pub art: Option<String>,
    /// Edge of the still art, from `HeroDensity::Compact`.
    pub art_px: f32,
    /// Playback controls for when the dock is hidden.
    pub transport: Option<AnyElement>,
    pub width: f32,
}

pub(super) fn render_compact_track(
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
    compact: CompactTrack<'_>,
) -> AnyElement {
    let CompactTrack {
        track,
        art,
        art_px,
        transport,
        width,
    } = compact;
    let p = active_palette(app);
    let store = &app.store;
    let title = track.map_or_else(
        || store.tr(Text::NothingPlaying).to_owned(),
        |track| track.title.clone(),
    );
    let byline = track.map(|track| {
        let artists = names::artist_names("stage-artists", track, cx);
        let album = names::album_name("stage-album", track, cx);
        let separated = album.is_some() && !Credit::from(track).is_empty();
        div()
            .flex()
            .child(artists)
            .when(separated, |line| line.child(div().flex_none().child(" · ")))
            .children(album)
    });
    let tip: SharedString = store
        .t(
            "Show the full art, A-B loop and visualizer",
            "フルアート・A-Bループ・ビジュアライザーを表示",
        )
        .into();
    let art_tip = tip.clone();
    let sleeve = div()
        .id("stage-compact-art")
        .flex_none()
        .size(px(art_px))
        .rounded(px(10.0))
        .overflow_hidden()
        .bg(rgb(p.well))
        .border_1()
        .border_color(rgb(p.border))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.border_color(rgb(p.accent)))
        .tooltip(move |window, cx| Tooltip::new(art_tip.clone()).build(window, cx))
        .on_click(cx.listener(|_, _, _, cx| choose_full_hero(true, cx)))
        .map(|sleeve| match (art, track) {
            (Some(url), _) => sleeve.child(
                img(url)
                    .size_full()
                    .rounded(px(9.0))
                    .object_fit(ObjectFit::Cover),
            ),
            (None, Some(track)) => {
                sleeve.child(crate::components::cover_flow::missing_cover(&track.id))
            }
            (None, None) => sleeve.child(
                icon(IconName::Disc3)
                    .size(px(22.0))
                    .text_color(rgb(p.muted_text)),
            ),
        });
    let expand = hero_switch(
        "stage-hero-expand",
        IconName::ChevronDown,
        store.t("Art & effects", "アートと演出"),
        tip,
        width >= SWITCH_LABEL_MIN_W,
    )
    .on_click(cx.listener(|_, _, _, cx| choose_full_hero(true, cx)));

    div()
        .id("stage-track")
        .flex()
        .flex_col()
        .flex_none()
        .w_full()
        .gap(px(COMPACT_ROW_GAP))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(12.0))
                .w_full()
                .h(px(art_px))
                .child(sleeve)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(if art_px >= 80.0 { 24.0 } else { 16.0 }))
                                .line_height(px(if art_px >= 80.0 { 32.0 } else { 24.0 }))
                                .font_semibold()
                                .truncate()
                                .child(title),
                        )
                        .when_some(byline, |text, byline| {
                            text.child(
                                div()
                                    .text_size(px(14.0))
                                    .line_height(px(18.0))
                                    .text_color(rgb(p.secondary_text))
                                    .child(byline),
                            )
                        }),
                )
                .child(expand),
        )
        .when_some(transport, |header, transport| {
            header.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .w_full()
                    .h(px(COMPACT_TRANSPORT_H))
                    .child(transport),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window with the sidebar, title bar and dock showing.
    fn window(width: f32, height: f32) -> StageSpace {
        StageSpace {
            content_w: width - crate::components::sidebar::width_for(width),
            viewport_h: height,
            chrome_hidden: false,
            inline_queue: false,
            kinetic_timed: false,
            measured_pane_h: 0.0,
            full_hero_requested: false,
        }
    }

    fn compact_art(plan: &StagePlan) -> Option<f32> {
        match plan.hero {
            HeroDensity::Compact { art } => Some(art),
            HeroDensity::Full => None,
        }
    }

    /// How much of the lyrics panel a compact stage shows without scrolling.
    fn lyrics_on_screen(plan: &StagePlan) -> f32 {
        plan.pane_h - (plan.compact_min_h() - COMPACT_LYRICS_MIN_H)
    }

    #[test]
    fn a_900_by_700_window_opens_on_the_lyrics() {
        let plan = StagePlan::new(window(900.0, 700.0));
        assert!(plan.stacked && plan.cramped);
        assert!(compact_art(&plan).is_some(), "{:?}", plan.hero);
        assert!(matches!(plan.lyrics_fit, LyricsFit::Rest { .. }));
        // 700 less the title bar, dock and padding leaves 530 for the stage.
        assert_eq!(plan.pane_h, 530.0);
        assert!(
            lyrics_on_screen(&plan) >= 440.0,
            "{}",
            lyrics_on_screen(&plan)
        );
        assert!(
            plan.compact_min_h() <= plan.pane_h,
            "fits without scrolling"
        );
        assert!(plan.lyrics_col_h >= 400.0, "{}", plan.lyrics_col_h);
    }

    #[test]
    fn every_short_stacked_window_keeps_the_lyrics_on_screen() {
        for width in [330.0, 480.0, 640.0, 900.0, 960.0] {
            for height in [480.0, 560.0, 700.0, 820.0, 1_040.0] {
                let plan = StagePlan::new(window(width, height));
                assert!(plan.stacked, "{width}x{height}");
                assert!(compact_art(&plan).is_some(), "{width}x{height}");
                let shown = lyrics_on_screen(&plan);
                assert!(shown >= 0.7 * plan.pane_h, "{width}x{height}: {shown}");
                assert!(shown >= COMPACT_LYRICS_MIN_H, "{width}x{height}: {shown}");
            }
        }
    }

    #[test]
    fn the_still_art_grows_with_the_stage_but_stays_a_header() {
        let art = |height: f32| compact_art(&StagePlan::new(window(900.0, height))).unwrap();
        assert_eq!(art(480.0), 64.0);
        assert_eq!(art(1_040.0), 96.0);
        let sizes = [480.0, 560.0, 700.0, 820.0, 1_040.0].map(art);
        assert!(sizes.windows(2).all(|pair| pair[0] <= pair[1]), "{sizes:?}");
    }

    #[test]
    fn the_listener_can_open_the_full_panel_and_return() {
        let opened = StagePlan::new(StageSpace {
            full_hero_requested: true,
            ..window(900.0, 700.0)
        });
        assert_eq!(opened.hero, HeroDensity::Full);
        assert!(opened.cramped, "the way back to the lyrics stays on screen");
        assert_eq!(opened.lyrics_fit, LyricsFit::Below { height: 360.0 });
        assert_eq!(opened.lyrics_col_h, 320.0);

        let closed = StagePlan::new(window(900.0, 700.0));
        assert!(compact_art(&closed).is_some());
    }

    #[test]
    fn roomy_stages_show_the_full_panel_without_a_switch() {
        for requested in [false, true] {
            let tall = StagePlan::new(StageSpace {
                full_hero_requested: requested,
                ..window(900.0, 1_300.0)
            });
            assert!(tall.stacked && !tall.cramped);
            assert_eq!(tall.hero, HeroDensity::Full);

            let wide = StagePlan::new(StageSpace {
                full_hero_requested: requested,
                ..window(1_280.0, 820.0)
            });
            assert!(!wide.stacked && !wide.cramped);
            assert_eq!(wide.hero, HeroDensity::Full);
            assert_eq!(wide.lyrics_fit, LyricsFit::Column);
        }
    }

    #[test]
    fn panes_fill_the_frame_at_every_width() {
        for width in 480..=4000 {
            for open in [false, true] {
                let mut space = window(width as f32, 820.0);
                space.inline_queue = open && space.content_w >= QUEUE_MIN_WIDTH;
                let frame = PageFrame::new(space.content_w);
                let plan = StagePlan::new(space);
                assert_eq!(plan.gap(), frame.gutter);
                assert_eq!(plan.margin, frame.margin);
                assert_eq!(plan.stage_pad, frame.margin.min(space::XXL));
                assert_eq!(plan.queue_w > 0.0, space.inline_queue);
                let queue = if space.inline_queue {
                    plan.queue_w + frame.gutter
                } else {
                    0.0
                };
                assert_eq!(plan.container_w + queue, frame.column);
                if !plan.stacked {
                    assert!(plan.hero_col_w >= 338.0 && plan.lyrics_col_w >= 338.0);
                    assert_eq!(
                        plan.hero_col_w + plan.lyrics_col_w + frame.gutter,
                        plan.container_w
                    );
                }
            }
        }
    }

    #[test]
    fn side_by_side_columns_keep_their_widths() {
        // 1280 less the 224 sidebar and 24 padding each side leaves 1008.
        let plan = StagePlan::new(window(1_280.0, 820.0));
        assert_eq!(plan.stage_pad, 24.0);
        assert_eq!(plan.container_w, 1_008.0);
        assert_eq!(plan.lyrics_col_w, 496.0);
        assert_eq!(plan.hero_col_w, 496.0);
        assert_eq!(plan.pane_h, 820.0 - CHROME_H - 48.0);
        assert_eq!(plan.lyrics_col_h, plan.pane_h);

        let measured = StagePlan::new(StageSpace {
            measured_pane_h: 640.0,
            ..window(1_280.0, 820.0)
        });
        assert_eq!(measured.pane_h, 640.0);

        let ultrawide = StagePlan::new(window(2_560.0, 1_200.0));
        assert_eq!(ultrawide.container_w, PageFrame::WIDEST);
        assert_eq!(ultrawide.lyrics_col_w, 928.0);
        assert_eq!(ultrawide.hero_col_w, 680.0);
    }

    #[test]
    fn a_stacked_stage_ignores_the_height_of_the_pane_it_no_longer_paints() {
        let plan = StagePlan::new(StageSpace {
            measured_pane_h: 1_200.0,
            ..window(900.0, 700.0)
        });
        assert_eq!(plan.pane_h, 530.0);
        assert!(compact_art(&plan).is_some());
    }

    #[test]
    fn a_hidden_dock_puts_playback_controls_in_the_compact_header() {
        let docked = StagePlan::new(StageSpace {
            content_w: 700.0,
            ..window(700.0, 700.0 + CHROME_H)
        });
        let focus = StagePlan::new(StageSpace {
            content_w: 700.0,
            chrome_hidden: true,
            ..window(700.0, 700.0)
        });
        assert_eq!(docked.pane_h, focus.pane_h);
        assert!(compact_art(&focus).is_some());
        assert_eq!(
            focus.compact_min_h() - docked.compact_min_h(),
            COMPACT_ROW_GAP + COMPACT_TRANSPORT_H
        );
        assert!(lyrics_on_screen(&focus) >= 440.0);
    }

    #[test]
    fn kinetic_focus_gives_the_whole_stage_to_the_lyrics_only_side_by_side() {
        let focus = |width: f32| {
            StagePlan::new(StageSpace {
                content_w: width,
                chrome_hidden: true,
                kinetic_timed: true,
                ..window(width, 800.0)
            })
        };
        let wide = focus(1_280.0);
        assert!(wide.full_kinetic_focus);
        assert_eq!(wide.lyrics_fit, LyricsFit::Stage);
        assert_eq!((wide.stage_pad, wide.gap()), (0.0, 0.0));
        assert_eq!(wide.lyrics_col_w, 1_280.0);
        assert_eq!(wide.lyrics_col_h, 800.0);

        let narrow = focus(700.0);
        assert!(!narrow.full_kinetic_focus);
        assert!(compact_art(&narrow).is_some());
    }
}
