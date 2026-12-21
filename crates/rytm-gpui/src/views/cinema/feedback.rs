//! What the player shows in answer to a key or a click: the round bezel in the middle with its
//! text label near the top, and the seek overlay at the side. They live in separate slots so
//! that one does not replace another. The 2x pill is the third slot. It follows the hold itself,
//! so it is drawn here and kept nowhere.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, Div, FontWeight, IntoElement, ParentElement,
    SharedString, Styled, div, px, relative, rgba,
};

use crate::icons::{IconName, icon};

pub(super) const BEZEL_LIFETIME: Duration = Duration::from_millis(1000);
const SEEK_FADE_MS: f32 = 180.0;
const SEEK_LINGER_MS: f32 = 1000.0;
const SEEK_BUMP_MS: f32 = 184.0;
pub(super) const SEEK_LIFETIME: Duration =
    Duration::from_millis((SEEK_FADE_MS + SEEK_LINGER_MS + SEEK_FADE_MS) as u64);
/// Black at 60%, the plate behind every overlay.
const PLATE: u32 = 0x00000099;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BezelIcon {
    Play,
    Pause,
    CaptionsOn,
    CaptionsOff,
    Next,
    Previous,
    Volume,
    VolumeLow,
    Muted,
}

impl BezelIcon {
    fn glyph(self) -> IconName {
        match self {
            Self::Play => IconName::Play,
            Self::Pause => IconName::Pause,
            Self::CaptionsOn => IconName::Captions,
            Self::CaptionsOff => IconName::CaptionsOff,
            Self::Next => IconName::SkipForward,
            Self::Previous => IconName::SkipBack,
            Self::Volume => IconName::Volume2,
            Self::VolumeLow => IconName::Volume1,
            Self::Muted => IconName::VolumeX,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Bezel {
    pub icon: Option<BezelIcon>,
    pub text: Option<SharedString>,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Back,
    Forward,
}

#[derive(Clone, Debug, PartialEq)]
enum SeekLabel {
    Seconds(u32),
    Chapter(SharedString),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct SeekOverlay {
    pub side: Side,
    label: SeekLabel,
    generation: u64,
    /// False once a press has added to an overlay that was already on screen.
    fresh: bool,
}

impl SeekOverlay {
    pub(super) fn text(&self) -> SharedString {
        match &self.label {
            SeekLabel::Seconds(seconds) => {
                let sign = match self.side {
                    Side::Back => '\u{2212}',
                    Side::Forward => '+',
                };
                format!("{sign} {seconds}").into()
            }
            SeekLabel::Chapter(title) => title.clone(),
        }
    }
}

/// Each `show` returns the generation its one-shot timer hands back to `expire`, so a timer
/// that an even newer overlay has outlived clears nothing.
#[derive(Default)]
pub(super) struct Feedback {
    bezel: Option<Bezel>,
    seek: Option<SeekOverlay>,
    generation: u64,
}

impl Feedback {
    fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    pub(super) fn bezel(&self) -> Option<&Bezel> {
        self.bezel.as_ref()
    }

    pub(super) fn seek(&self) -> Option<&SeekOverlay> {
        self.seek.as_ref()
    }

    pub(super) fn show_bezel(
        &mut self,
        icon: Option<BezelIcon>,
        text: Option<SharedString>,
    ) -> u64 {
        let generation = self.next_generation();
        self.bezel = Some(Bezel {
            icon,
            text,
            generation,
        });
        generation
    }

    pub(super) fn hide_bezel(&mut self) {
        self.bezel = None;
    }

    pub(super) fn expire_bezel(&mut self, generation: u64) -> bool {
        self.bezel
            .take_if(|bezel| bezel.generation == generation)
            .is_some()
    }

    /// A seek of `seconds` was issued. Seeks to the same side add up while the overlay shows.
    pub(super) fn show_seek(&mut self, side: Side, seconds: u32) -> u64 {
        let generation = self.next_generation();
        let shown = match &self.seek {
            Some(SeekOverlay {
                side: shown,
                label: SeekLabel::Seconds(total),
                ..
            }) if *shown == side => Some(*total),
            _ => None,
        };
        self.seek = Some(SeekOverlay {
            side,
            label: SeekLabel::Seconds(shown.unwrap_or(0).saturating_add(seconds)),
            generation,
            fresh: shown.is_none(),
        });
        generation
    }

    pub(super) fn show_chapter(&mut self, side: Side, title: SharedString) -> u64 {
        let generation = self.next_generation();
        self.seek = Some(SeekOverlay {
            side,
            label: SeekLabel::Chapter(title),
            generation,
            fresh: true,
        });
        generation
    }

    pub(super) fn expire_seek(&mut self, generation: u64) -> bool {
        self.seek
            .take_if(|seek| seek.generation == generation)
            .is_some()
    }

    /// A seek total belongs to the video it was counted on.
    pub(super) fn clear_seek(&mut self) {
        self.seek = None;
    }

    pub(super) fn clear(&mut self) {
        self.bezel = None;
        self.seek = None;
    }
}

/// Opacity and scale of the round bezel at `progress` through its second on screen. It fades
/// in while it grows, holds, then fades out.
fn bezel_frame(progress: f32) -> (f32, f32) {
    const GROWN: f32 = 1.33;
    let progress = progress.clamp(0.0, 1.0);
    if progress < 0.25 {
        let rise = progress / 0.25;
        (rise, 1.0 + (GROWN - 1.0) * rise)
    } else if progress <= 0.75 {
        (1.0, GROWN)
    } else {
        ((1.0 - progress) / 0.25, GROWN)
    }
}

/// Opacity and number scale of the seek overlay `elapsed_ms` after its latest press. Only a
/// fresh overlay fades in. A press that adds to it makes the number dip instead.
fn seek_frame(elapsed_ms: f32, fresh: bool) -> (f32, f32) {
    let fade_out = ((SEEK_FADE_MS + SEEK_LINGER_MS + SEEK_FADE_MS - elapsed_ms) / SEEK_FADE_MS)
        .clamp(0.0, 1.0);
    if fresh {
        (
            (elapsed_ms / SEEK_FADE_MS).clamp(0.0, 1.0).min(fade_out),
            1.0,
        )
    } else {
        let bump = (elapsed_ms / SEEK_BUMP_MS).clamp(0.0, 1.0);
        (fade_out, 0.9 + 0.1 * bump)
    }
}

/// A one-shot animation for an overlay. A fade does not need more than 60 frames a second,
/// whatever the display refreshes at.
fn overlay_animation(lifetime: Duration) -> Animation {
    Animation::new(lifetime).with_max_fps(60.0)
}

fn layer() -> Div {
    div().absolute().inset_0().flex().justify_center()
}

fn round_bezel(glyph: IconName, opacity: f32, scale: f32) -> Div {
    div()
        .size(px(78.0 * scale))
        .rounded_full()
        .bg(rgba(PLATE))
        .flex()
        .items_center()
        .justify_center()
        .opacity(opacity)
        .child(icon(glyph).size(px(34.0 * scale)).text_color(gpui::white()))
}

fn text_bezel(text: SharedString, opacity: f32) -> Div {
    div()
        .px(px(20.0))
        .py(px(10.0))
        .rounded(px(8.0))
        .bg(rgba(PLATE))
        .text_size(px(28.0))
        .text_color(gpui::white())
        .opacity(opacity)
        .child(text)
}

/// The bezel over the video. `animate` is off under reduced motion, where it shows unchanged
/// until its timer removes it.
pub(super) fn bezel_layers(bezel: &Bezel, animate: bool) -> Vec<AnyElement> {
    let generation = bezel.generation;
    let fade = || overlay_animation(BEZEL_LIFETIME);
    let mut layers = Vec::new();
    if let Some(glyph) = bezel.icon.map(BezelIcon::glyph) {
        let middle = layer().items_center();
        layers.push(if animate {
            middle
                .child(div().with_animation(
                    ("yt-bezel-icon", generation),
                    fade(),
                    move |_, progress| {
                        let (opacity, scale) = bezel_frame(progress);
                        round_bezel(glyph, opacity, scale)
                    },
                ))
                .into_any_element()
        } else {
            middle
                .child(round_bezel(glyph, 1.0, 1.0))
                .into_any_element()
        });
    }
    if let Some(text) = bezel.text.clone() {
        let top = layer().items_start().top(relative(0.1));
        layers.push(if animate {
            top.child(div().with_animation(
                ("yt-bezel-text", generation),
                fade(),
                move |_, progress| text_bezel(text.clone(), bezel_frame(progress).0),
            ))
            .into_any_element()
        } else {
            top.child(text_bezel(text, 1.0)).into_any_element()
        });
    }
    layers
}

fn seek_plate(side: Side, text: SharedString, opacity: f32, scale: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(2.0))
        .px(px(16.0))
        .py(px(10.0))
        .rounded(px(12.0))
        .bg(rgba(PLATE))
        .max_w(px(280.0))
        .opacity(opacity)
        .child(
            icon(match side {
                Side::Back => IconName::ChevronsLeft,
                Side::Forward => IconName::ChevronsRight,
            })
            .size(px(28.0))
            .text_color(gpui::white()),
        )
        .child(
            div()
                .max_w_full()
                .truncate()
                .text_size(px(24.0 * scale))
                .line_height(px(30.0))
                .font_weight(FontWeight::BOLD)
                .text_color(gpui::white())
                .child(text),
        )
}

/// The seek overlay, 48 px in from the edge it seeks toward.
pub(super) fn seek_layer(seek: &SeekOverlay, animate: bool) -> AnyElement {
    let (side, text, fresh) = (seek.side, seek.text(), seek.fresh);
    let edge = div().absolute().top_0().bottom_0().flex().items_center();
    let edge = match side {
        Side::Back => edge.left(px(48.0)),
        Side::Forward => edge.right(px(48.0)),
    };
    if !animate {
        return edge
            .child(seek_plate(side, text, 1.0, 1.0))
            .into_any_element();
    }
    let total_ms = SEEK_LIFETIME.as_secs_f32() * 1000.0;
    edge.child(div().with_animation(
        ("yt-seek", seek.generation),
        overlay_animation(SEEK_LIFETIME),
        move |_, progress| {
            let (opacity, scale) = seek_frame(progress * total_ms, fresh);
            seek_plate(side, text.clone(), opacity, scale)
        },
    ))
    .into_any_element()
}

/// The pill at the top center while a hold plays at 2x.
pub(super) fn speedmaster_layer() -> Div {
    layer().items_start().top(px(20.0)).child(
        div()
            .h(px(32.0))
            .px(px(16.0))
            .rounded(px(18.0))
            .bg(rgba(PLATE))
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(14.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(gpui::white())
            .child("2x")
            .child(
                icon(IconName::FastForward)
                    .size(px(18.0))
                    .text_color(gpui::white()),
            ),
    )
}

/// The same feedback as one short line, for the control row of the libmpv player, whose
/// window paints over anything drawn on the video.
pub(super) fn inline(feedback: &Feedback, holding: bool) -> Option<Div> {
    let (glyph, text): (Option<IconName>, Option<SharedString>) = if holding {
        (Some(IconName::FastForward), Some("2x".into()))
    } else if let Some(seek) = feedback.seek() {
        (None, Some(seek.text()))
    } else {
        let bezel = feedback.bezel()?;
        (bezel.icon.map(BezelIcon::glyph), bezel.text.clone())
    };
    Some(
        div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(24.0))
            .rounded_full()
            .bg(rgba(0x090a10de))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(gpui::white())
            .whitespace_nowrap()
            .children(glyph.map(|glyph| icon(glyph).size(px(14.0)).text_color(gpui::white())))
            .children(text),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(feedback: &Feedback) -> String {
        feedback.seek().map(SeekOverlay::text).unwrap().to_string()
    }

    #[test]
    fn seeks_to_the_same_side_add_up_while_the_overlay_shows() {
        let mut feedback = Feedback::default();
        let mut texts = Vec::new();
        for _ in 0..3 {
            feedback.show_seek(Side::Back, 5);
            texts.push(shown(&feedback));
        }
        assert_eq!(texts, ["\u{2212} 5", "\u{2212} 10", "\u{2212} 15"]);
        feedback.show_seek(Side::Back, 10);
        assert_eq!(shown(&feedback), "\u{2212} 25");
    }

    #[test]
    fn the_other_side_or_an_expired_overlay_starts_the_count_again() {
        let mut feedback = Feedback::default();
        feedback.show_seek(Side::Back, 5);
        feedback.show_seek(Side::Forward, 10);
        assert_eq!(shown(&feedback), "+ 10");
        let last = feedback.show_seek(Side::Forward, 10);
        assert_eq!(shown(&feedback), "+ 20");
        assert!(feedback.expire_seek(last));
        assert!(feedback.seek().is_none());
        feedback.show_seek(Side::Forward, 5);
        assert_eq!(shown(&feedback), "+ 5");
    }

    #[test]
    fn a_chapter_title_takes_the_overlay_and_seconds_do_not_add_to_it() {
        let mut feedback = Feedback::default();
        feedback.show_seek(Side::Forward, 5);
        feedback.show_chapter(Side::Forward, "Your First Python Program".into());
        assert_eq!(shown(&feedback), "Your First Python Program");
        feedback.show_seek(Side::Forward, 5);
        assert_eq!(shown(&feedback), "+ 5");
    }

    #[test]
    fn a_stale_timer_cannot_clear_a_newer_overlay() {
        let mut feedback = Feedback::default();
        let first = feedback.show_seek(Side::Back, 5);
        let second = feedback.show_seek(Side::Back, 5);
        assert!(!feedback.expire_seek(first));
        assert_eq!(shown(&feedback), "\u{2212} 10");
        assert!(feedback.expire_seek(second));

        let play = feedback.show_bezel(Some(BezelIcon::Play), None);
        let volume = feedback.show_bezel(Some(BezelIcon::Volume), Some("95%".into()));
        assert!(!feedback.expire_bezel(play));
        assert_eq!(
            feedback.bezel().and_then(|bezel| bezel.text.as_deref()),
            Some("95%")
        );
        assert!(feedback.expire_bezel(volume));
        assert!(feedback.bezel().is_none());
    }

    #[test]
    fn the_bezel_and_the_seek_overlay_do_not_replace_each_other() {
        let mut feedback = Feedback::default();
        let seek = feedback.show_seek(Side::Forward, 10);
        let bezel = feedback.show_bezel(Some(BezelIcon::Pause), None);
        assert_eq!(shown(&feedback), "+ 10");
        assert_eq!(
            feedback.bezel().and_then(|bezel| bezel.icon),
            Some(BezelIcon::Pause)
        );
        feedback.hide_bezel();
        assert!(!feedback.expire_bezel(bezel));
        assert!(feedback.expire_seek(seek));
    }

    #[test]
    fn the_bezel_fades_in_while_growing_then_holds_then_fades_out() {
        assert_eq!(bezel_frame(0.0), (0.0, 1.0));
        assert_eq!(bezel_frame(0.25), (1.0, 1.33));
        assert_eq!(bezel_frame(0.5), (1.0, 1.33));
        assert_eq!(bezel_frame(0.75), (1.0, 1.33));
        assert_eq!(bezel_frame(1.0), (0.0, 1.33));
        let (opacity, scale) = bezel_frame(0.125);
        assert!((opacity - 0.5).abs() < 1e-6 && (scale - 1.165).abs() < 1e-6);
    }

    #[test]
    fn only_a_fresh_seek_overlay_fades_in_and_only_an_added_press_dips() {
        assert_eq!(seek_frame(0.0, true), (0.0, 1.0));
        assert_eq!(seek_frame(90.0, true), (0.5, 1.0));
        assert_eq!(seek_frame(180.0, true), (1.0, 1.0));
        assert_eq!(seek_frame(1180.0, true), (1.0, 1.0));
        assert_eq!(seek_frame(1270.0, true), (0.5, 1.0));
        assert_eq!(seek_frame(1360.0, true), (0.0, 1.0));
        assert_eq!(seek_frame(0.0, false), (1.0, 0.9));
        assert_eq!(seek_frame(184.0, false), (1.0, 1.0));
        assert_eq!(seek_frame(1360.0, false).0, 0.0);
    }
}
