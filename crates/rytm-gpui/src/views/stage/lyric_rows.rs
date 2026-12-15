//! How the calm lyric list draws its rows.
//!
//! Every row shares one set of type metrics, so a line keeps its wrap points and height when it
//! starts or stops playing. The current line is picked out by ink, an accent band and the
//! progress bar instead, and each palette spends as much contrast on that as it can while every
//! row stays readable.

use gpui::{Rgba, rgb};
use rytm_core::palette::{wcag_contrast, wcag_luminance};

use super::{LYRIC_PANEL_ALPHA, LYRIC_READABLE_ALPHA};
use crate::theme::RytmThemePalette;

/// WCAG AA. No row draws below it on any lyric surface, the current line's band included.
const ROW_CONTRAST_MIN: f32 = 4.5;
/// What far rows aim for: quiet beside the current line, still comfortable to read.
const FAR_CONTRAST: f32 = 5.5;
/// The most ink a far row shows. Palettes that cannot reach `FAR_CONTRAST` below it keep it.
const FAR_ALPHA_MAX: f32 = 0.76;
const NEXT_ALPHA: f32 = 0.90;
/// The current line's own text keeps WCAG AAA on its band.
const BAND_TEXT_CONTRAST: f32 = 7.0;
const BAND_ALPHA_STEPS: [f32; 5] = [0.17, 0.155, 0.14, 0.125, 0.11];
const BAND_ALPHA_MIN: f32 = 0.105;
pub(super) const ROW_HOVER_ALPHA: f32 = 0.32;

/// Type metrics shared by every row of the calm list. They follow the listener's font scale and
/// the column width only, never which line is playing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LyricRowMetrics {
    pub text_px: f32,
    pub line_px: f32,
    pub sub_text_px: f32,
    pub sub_line_px: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    pub gap: f32,
}

impl LyricRowMetrics {
    pub(super) fn new(scale: f32, narrow: bool) -> Self {
        Self {
            text_px: 18.0 * scale,
            line_px: 26.0 * scale,
            sub_text_px: 13.0 * scale,
            sub_line_px: 18.0 * scale,
            pad_x: if narrow { 8.0 } else { 12.0 },
            pad_y: 8.0,
            gap: if narrow { 6.0 } else { 10.0 },
        }
    }

    /// Half a one-line row. The list's end spacers leave it out so the first and last lines rest
    /// on the follow anchor without a scroll.
    pub(super) fn half_row_h(self) -> f32 {
        self.line_px * 0.5 + self.pad_y
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LyricRowRole {
    Current,
    /// Starts next. Every row takes this role while the listener scrolls the list by hand.
    Next,
    /// One line from the current one.
    Adjacent,
    /// Two lines away, where the ink eases toward `Far`.
    Nearby,
    Far,
}

impl LyricRowRole {
    pub(super) fn of(
        index: usize,
        active: Option<usize>,
        next_index: usize,
        browsing: bool,
    ) -> Self {
        if active == Some(index) {
            Self::Current
        } else if next_index == index || browsing {
            Self::Next
        } else {
            match active.unwrap_or(next_index).abs_diff(index) {
                ..=1 => Self::Adjacent,
                2 => Self::Nearby,
                _ => Self::Far,
            }
        }
    }
}

/// How far one palette can separate the current line from the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LyricEmphasis {
    far_alpha: f32,
    /// Accent wash behind the current line.
    pub band_alpha: f32,
}

impl LyricEmphasis {
    pub(super) fn for_palette(p: &RytmThemePalette) -> Self {
        let ink = rgb(p.foreground);
        let panel = panel_surface(p);
        let band = |alpha: f32| panel.blend(rgb(p.accent).alpha(alpha));
        let band_alpha = BAND_ALPHA_STEPS
            .into_iter()
            .find(|&alpha| {
                contrast(band(alpha), ink) >= BAND_TEXT_CONTRAST
                    && contrast(band(alpha), ink.alpha(FAR_ALPHA_MAX)) >= ROW_CONTRAST_MIN
            })
            .unwrap_or(BAND_ALPHA_MIN);

        let band = band(band_alpha);
        let rests = [
            panel,
            panel.blend(rgb(p.hover).alpha(ROW_HOVER_ALPHA)),
            rgb(p.canvas),
            rgb(p.well),
        ];
        let readable = |alpha: f32| {
            let ink = ink.alpha(alpha);
            contrast(band, ink) >= ROW_CONTRAST_MIN
                && rests
                    .iter()
                    .all(|&surface| contrast(surface, ink) >= FAR_CONTRAST)
        };
        let far_alpha = if readable(FAR_ALPHA_MAX) {
            let (mut too_faint, mut quiet) = (0.0_f32, FAR_ALPHA_MAX);
            for _ in 0..10 {
                let mid = (too_faint + quiet) * 0.5;
                if readable(mid) {
                    quiet = mid;
                } else {
                    too_faint = mid;
                }
            }
            quiet
        } else {
            FAR_ALPHA_MAX
        };
        Self {
            far_alpha,
            band_alpha,
        }
    }

    pub(super) fn ink_alpha(self, role: LyricRowRole) -> f32 {
        match role {
            LyricRowRole::Current => 1.0,
            LyricRowRole::Next => NEXT_ALPHA,
            LyricRowRole::Adjacent => LYRIC_READABLE_ALPHA,
            LyricRowRole::Nearby => (LYRIC_READABLE_ALPHA + self.far_alpha) * 0.5,
            LyricRowRole::Far => self.far_alpha,
        }
    }
}

/// The lyrics panel over the backdrop that shows through it worst: white under a dark panel,
/// black under a light one.
fn panel_surface(p: &RytmThemePalette) -> Rgba {
    let adverse = rgb(if p.dark { 0xffffff } else { 0x000000 });
    adverse.blend(rgb(p.panel).alpha(LYRIC_PANEL_ALPHA))
}

fn luminance(color: Rgba) -> f32 {
    let linear = |v: f32| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    wcag_luminance([linear(color.r), linear(color.g), linear(color.b)])
}

/// WCAG contrast of `ink` painted over the opaque `surface`.
fn contrast(surface: Rgba, ink: Rgba) -> f32 {
    wcag_contrast(luminance(surface), luminance(surface.blend(ink)))
}

#[cfg(test)]
mod tests {
    use rytm_core::GlassMode;

    use super::*;

    const ROLES: [LyricRowRole; 5] = [
        LyricRowRole::Current,
        LyricRowRole::Next,
        LyricRowRole::Adjacent,
        LyricRowRole::Nearby,
        LyricRowRole::Far,
    ];

    fn palettes() -> impl Iterator<Item = RytmThemePalette> {
        crate::theme::THEME_REGISTRY.iter().flat_map(|theme| {
            [GlassMode::Off, GlassMode::Clear, GlassMode::Dark].map(|mode| {
                RytmThemePalette::resolve(
                    &rytm_core::AppConfig {
                        theme: theme.id.to_owned(),
                        glass_mode: mode,
                        ..Default::default()
                    },
                    None,
                )
            })
        })
    }

    fn palette(id: &str) -> RytmThemePalette {
        RytmThemePalette::resolve(
            &rytm_core::AppConfig {
                theme: id.to_owned(),
                ..Default::default()
            },
            None,
        )
    }

    #[test]
    fn ink_steps_down_from_the_current_line_on_every_palette() {
        for p in palettes() {
            let emphasis = LyricEmphasis::for_palette(&p);
            let ladder = ROLES.map(|role| emphasis.ink_alpha(role));
            assert_eq!(ladder[0], 1.0, "{}", p.id);
            assert!(
                ladder.windows(2).all(|step| step[0] > step[1]),
                "{}: {ladder:?}",
                p.id
            );
        }
    }

    #[test]
    fn no_palette_draws_far_rows_or_the_band_flatter_than_the_fixed_values_did() {
        for p in palettes() {
            let emphasis = LyricEmphasis::for_palette(&p);
            assert!(
                emphasis.ink_alpha(LyricRowRole::Far) <= 0.76,
                "{}: {emphasis:?}",
                p.id
            );
            assert!(emphasis.band_alpha >= 0.105, "{}: {emphasis:?}", p.id);
        }
    }

    #[test]
    fn a_palette_with_headroom_spends_it_on_the_current_line() {
        let p = palette("studio-noir");
        let emphasis = LyricEmphasis::for_palette(&p);
        let far = rgb(p.foreground).alpha(emphasis.ink_alpha(LyricRowRole::Far));
        let far_contrast = contrast(panel_surface(&p), far);
        assert!(emphasis.ink_alpha(LyricRowRole::Far) < 0.68, "{emphasis:?}");
        assert!(far_contrast >= 5.5, "{far_contrast}");
        assert_eq!(emphasis.band_alpha, 0.17);
    }

    #[test]
    fn a_palette_without_headroom_keeps_its_rows_as_readable_as_before() {
        let frost = LyricEmphasis::for_palette(&palette("nord-frost"));
        assert_eq!(frost.ink_alpha(LyricRowRole::Far), 0.76);

        let mocha = palette("catppuccin-mocha");
        let band = LyricEmphasis::for_palette(&mocha).band_alpha;
        assert!(band < 0.13, "{band}");
        let on_band = contrast(
            panel_surface(&mocha).blend(rgb(mocha.accent).alpha(band)),
            rgb(mocha.foreground),
        );
        assert!(on_band >= 7.0, "{on_band}");
    }

    #[test]
    fn row_roles_ease_away_from_the_current_and_the_next_line() {
        use LyricRowRole::{Adjacent, Current, Far, Nearby, Next};
        let roles =
            |active, next| [0, 1, 2, 3, 4, 5].map(|i| LyricRowRole::of(i, active, next, false));
        assert_eq!(
            roles(Some(2), 3),
            [Nearby, Adjacent, Current, Next, Nearby, Far]
        );
        assert_eq!(roles(None, 0), [Next, Adjacent, Nearby, Far, Far, Far]);
        // Between two lines nothing is current and the line about to start leads.
        assert_eq!(
            roles(None, 3),
            [Far, Nearby, Adjacent, Next, Adjacent, Nearby]
        );
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(|i| LyricRowRole::of(i, Some(2), 3, true)),
            [Next, Next, Current, Next, Next, Next],
            "every row stays readable while the listener scrolls"
        );
    }
}
