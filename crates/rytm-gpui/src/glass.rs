use std::sync::Arc;

use gpui::{
    App, Background, BoxShadow, Context, Div, Hsla, ObjectFit, ParentElement, RenderImage, Rgba,
    Styled, StyledImage, div, img, linear_color_stop, linear_gradient, px, relative, rgb,
};
use rytm_core::{AppAxis, GlassMode, WaveformFxMode};

use crate::{app::UltraFastApp, state::AppStore, theme::RytmThemePalette};

#[derive(Clone, Copy)]
pub(crate) enum Surface {
    Hero,
    Card,
    Chrome,
    Overlay,
}

pub(crate) fn surface(p: &RytmThemePalette, mode: GlassMode, role: Surface) -> Background {
    let (top, bottom, alpha) = match (mode, role) {
        (GlassMode::Off, _) => return rgb(p.elevated).into(),
        (GlassMode::Clear, Surface::Hero) => (0xffffff, 0xe1edff, (0.76, 0.30)),
        (GlassMode::Clear, Surface::Card) => (0xffffff, 0xeef7ff, (0.61, 0.39)),
        (GlassMode::Clear, Surface::Chrome) => (0xffffff, 0xebf3ff, (0.76, 0.51)),
        (GlassMode::Clear, Surface::Overlay) => (0xffffff, 0xf0f5ff, (0.97, 0.94)),
        (GlassMode::Dark, Surface::Hero) => (0x383b61, 0x0a1025, (0.44, 0.60)),
        (GlassMode::Dark, Surface::Card) => (0x35365b, 0x0b1025, (0.50, 0.72)),
        (GlassMode::Dark, Surface::Chrome) => (0x1a1d35, 0x070a17, (0.65, 0.75)),
        (GlassMode::Dark, Surface::Overlay) => (0x22243c, 0x0c0e1c, (0.97, 0.96)),
    };
    linear_gradient(
        147.,
        linear_color_stop(rgb(top).alpha(alpha.0), 0.),
        linear_color_stop(rgb(bottom).alpha(alpha.1), 1.),
    )
}

pub(crate) fn edge(mode: GlassMode) -> Rgba {
    match mode {
        GlassMode::Off => rgb(0xffffff).alpha(0.0),
        GlassMode::Clear => rgb(0xffffff).alpha(0.86),
        GlassMode::Dark => rgb(0xd8e3ff).alpha(0.23),
    }
}

pub(crate) fn glass_mode(app: &UltraFastApp) -> Option<GlassMode> {
    let mode = app.store.config.glass_mode;
    let fullscreen_player = app.store.fullscreen
        && (app.watching_video()
            || (app.store.axis == AppAxis::Music
                && app.store.music_view == crate::state::MusicView::Stage));
    active_mode(
        mode,
        app.store.mini_mode,
        app.store.focus_mode || fullscreen_player,
    )
}

fn active_mode(mode: GlassMode, mini: bool, immersive: bool) -> Option<GlassMode> {
    (mode.is_glass() && (mini || !immersive)).then_some(mode)
}

pub(crate) fn glass_plate<E: Styled>(
    el: E,
    mode: GlassMode,
    palette: &RytmThemePalette,
    surface: Surface,
) -> E {
    el.bg(self::surface(palette, mode, surface))
        .border_color(edge(mode))
}

pub(crate) fn plate<E: Styled>(
    el: E,
    glass: Option<GlassMode>,
    palette: &RytmThemePalette,
    surface: Surface,
    solid: Rgba,
    border: Rgba,
) -> E {
    match glass {
        Some(mode) => glass_plate(el, mode, palette, surface),
        None => el.bg(solid).border_color(border),
    }
}

pub(crate) fn cast(
    color: impl Into<Hsla>,
    alpha: f32,
    drop: f32,
    blur: f32,
    spread: f32,
) -> BoxShadow {
    BoxShadow::new(px(0.0), px(drop), color.into().alpha(alpha))
        .blur_radius(px(blur))
        .spread_radius(px(spread))
}

pub(crate) fn glass_bevel(mode: GlassMode) -> [BoxShadow; 2] {
    let (lit, back) = if mode == GlassMode::Dark {
        (rgb(0xf2f6ff).alpha(0.5), rgb(0xa9bcff).alpha(0.2))
    } else {
        (rgb(0xffffff).alpha(0.98), rgb(0xffffff).alpha(0.8))
    };
    [
        BoxShadow::new(px(2.0), px(2.0), lit.into()).inset(),
        BoxShadow::new(px(-2.0), px(-2.0), back.into()).inset(),
    ]
}

pub(crate) fn glass_flare(mode: GlassMode, strength: f32) -> [BoxShadow; 2] {
    let (lit, back) = if mode == GlassMode::Dark {
        (rgb(0xc3d1ff).alpha(0.3), rgb(0x8fa6ff).alpha(0.16))
    } else {
        (rgb(0xffffff).alpha(0.7), rgb(0xffffff).alpha(0.55))
    };
    [
        BoxShadow::new(px(10.0), px(10.0), lit.alpha(lit.a * strength).into())
            .blur_radius(px(26.0))
            .spread_radius(px(4.0))
            .inset(),
        BoxShadow::new(px(-8.0), px(-8.0), back.alpha(back.a * strength).into())
            .blur_radius(px(22.0))
            .spread_radius(px(4.0))
            .inset(),
    ]
}

pub(crate) fn jacket_shadow(mode: GlassMode) -> Vec<BoxShadow> {
    let black = gpui::black();
    vec![if mode == GlassMode::Dark {
        cast(black, 0.5, 6.0, 14.0, -3.0)
    } else {
        cast(black, 0.2, 5.0, 12.0, -3.0)
    }]
}

pub(crate) fn glass_hover(mode: GlassMode, accent: Rgba) -> Vec<BoxShadow> {
    let black = gpui::black();
    let mut shadows = vec![
        cast(accent, 0.28, 12.0, 30.0, -8.0),
        cast(
            black,
            if mode == GlassMode::Dark { 0.4 } else { 0.12 },
            8.0,
            20.0,
            -8.0,
        ),
    ];
    shadows.extend(glass_bevel(mode));
    shadows
}

#[derive(Default)]
pub(crate) struct Backdrop {
    mode: GlassMode,
    phase: f32,
    image: Option<Arc<RenderImage>>,
    task: Option<gpui::Task<()>>,
}

impl Backdrop {
    pub(crate) fn clear(&mut self, cx: &mut App) {
        self.mode = GlassMode::Off;
        self.phase = 0.;
        self.task = None;
        if let Some(image) = self.image.take() {
            cx.drop_image(image, None);
        }
    }

    pub(crate) fn set_mode(&mut self, mode: GlassMode, cx: &mut Context<UltraFastApp>) {
        if self.mode == mode {
            return;
        }
        self.clear(cx);
        if mode == GlassMode::Off {
            return;
        }
        self.mode = mode;
        self.task = Some(cx.spawn(async move |view, cx| {
            let image = cx
                .background_executor()
                .spawn(async move { crate::image_hq::rgba_to_render_image(make_texture(mode)) })
                .await;
            let _ = view.update(cx, |app, cx| {
                if app.glass.mode == mode {
                    app.glass.image = Some(image);
                    cx.notify();
                }
            });
        }));
    }

    pub(crate) fn advance(&mut self, dt: f32, fx: WaveformFxMode) {
        if self.mode == GlassMode::Off {
            return;
        }
        let speed = match fx {
            WaveformFxMode::Off => return,
            WaveformFxMode::Subtle => 0.42,
            WaveformFxMode::Dynamic => 1.0,
        };
        self.phase = (self.phase + dt * speed) % (std::f32::consts::TAU * 100.);
    }

    pub(crate) fn render(
        &self,
        store: &AppStore,
        p: &RytmThemePalette,
        reduce_motion: bool,
    ) -> Div {
        let phase = self.phase;
        let dynamic = store.axis == AppAxis::Music
            && store.effective_waveform_fx(reduce_motion) != WaveformFxMode::Off;
        let pulse = if dynamic {
            let sample = &store.waveform_frame;
            (sample.beat_pulse * 0.55 + sample.drop_impact * 0.45).clamp(0., 1.)
        } else {
            0.
        };
        let tint = if p.dark { 0.075 } else { 0.05 };
        div()
            .absolute()
            .inset_0()
            .size_full()
            .overflow_hidden()
            .bg(rgb(p.canvas))
            .children(self.image.as_ref().map(|image| {
                img(Arc::clone(image))
                    .absolute()
                    .w(relative(1.06))
                    .h(relative(1.06))
                    .left(relative(-0.03 + 0.026 * (phase * 0.13).sin()))
                    .top(relative(-0.03 + 0.025 * (phase * 0.17).cos()))
                    .object_fit(ObjectFit::Fill)
            }))
            .child(div().absolute().inset_0().bg(linear_gradient(
                125. + (phase * 0.16).sin() * 28.,
                linear_color_stop(rgb(p.accent).alpha(tint + 0.045 * pulse), 0.),
                linear_color_stop(rgb(p.secondary_accent).alpha(0.012), 0.90),
            )))
    }
}

const TEXTURE_WIDTH: u32 = 896;
const TEXTURE_HEIGHT: u32 = 560;

fn make_texture(mode: GlassMode) -> image::RgbaImage {
    let dark = mode == GlassMode::Dark;
    let mut image = image::RgbaImage::new(TEXTURE_WIDTH, TEXTURE_HEIGHT);
    let color = |day: u32, night: u32| {
        let c = if dark { night } else { day };
        [(c >> 16) as f32, ((c >> 8) & 255) as f32, (c & 255) as f32]
    };
    let ink = color(0xc8e3ff, 0x090c1b);
    let azure = color(0x69cdff, 0x126bd2);
    let iris = color(0xb8a0ff, 0x743ded);
    let rose = color(0xff94ce, 0xd61b9d);
    let ice = color(0x8df9f0, 0x04ccea);
    let light = color(0xffffff, 0xb5edff);
    let pearl = color(0xfff9f0, 0x4852ae);
    let shadow = color(0x5a95ee, 0x000212);
    let glow = |d: f32| 1. / (1. + d * d);
    for ix in 0..TEXTURE_WIDTH {
        let x = ix as f32 / TEXTURE_WIDTH as f32;
        let primary = 0.51 + 0.30 * (x * 4.48 + 0.48).sin() - 0.08 * x;
        let secondary = 0.025 + 0.68 * (x - 0.18).powi(2) + 0.11 * x;
        let lower = 0.70 + 0.37 * (x * 4.40 - 0.55).sin();
        let prism = blend(ice, iris, (x * 6.2 - 0.4).sin() * 0.5 + 0.5);
        let warm = glow((x - 0.73) * 4.7);
        let cool = glow((x - 0.12) * 5.3);
        let flare = glow((x - 0.88) * 13.) + 0.75 * glow((x - 0.36) * 12.);
        let sheen = blend(light, rose, 0.65 * warm);
        let magenta = glow((x - 0.74) * 7.8);
        let teal = glow((x - 0.16) * 7.0);
        let mut y = 0.;
        for iy in 0..TEXTURE_HEIGHT {
            let a = y - primary;
            let b = y - secondary;
            let c = y - lower;
            let mut field = blend(ink, azure, cool * glow((y - 0.38) * 3.2) * 0.85);
            field = blend(field, rose, warm * glow((y - 0.16) * 4.5) * 0.67);
            field = blend(
                field,
                iris,
                glow((x - 0.52) * 3.6) * glow((y - 0.85) * 3.6) * 0.8,
            );
            field = blend(
                field,
                pearl,
                glow((x - 0.44) * 5.2) * glow((y - 0.45) * 4.5) * 0.7,
            );
            field = blend(field, prism, glow(a * 7.) * 0.78);
            field = blend(field, shadow, glow((a - 0.035) * 18.) * 0.74);
            field = blend(field, ice, glow((b + 0.045) * 10.) * 0.24);
            field = blend(field, shadow, glow((b - 0.065) * 9.) * 0.36);
            field = blend(field, iris, glow((c - 0.09) * 5.) * 0.58);
            field = blend(field, rose, magenta * glow((y - 0.14) * 8.) * 0.62);
            field = blend(field, ice, teal * glow((y - 0.78) * 7.) * 0.50);
            field = blend(field, azure, glow(c * 23.) * 0.54);
            field = blend(field, light, glow(c * 200.) * 0.43);
            field = blend(field, sheen, glow(a * 44.) * (0.47 + 0.42 * flare));
            field = blend(field, light, glow(a * 330.) * 0.84);
            field = blend(field, prism, glow((a - 0.009) * 220.) * 0.49);
            field = blend(field, sheen, glow(b * 96.) * (0.17 + 0.33 * flare));
            field = blend(field, light, glow(b * 460.) * 0.54);
            image.put_pixel(
                ix,
                iy,
                image::Rgba([field[0] as u8, field[1] as u8, field[2] as u8, 255]),
            );
            y += 1. / TEXTURE_HEIGHT as f32;
        }
    }
    image
}

fn blend(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_has_its_own_backdrop_while_focus_mode_waits_for_restore() {
        for mode in [GlassMode::Clear, GlassMode::Dark] {
            assert_eq!(active_mode(mode, false, true), None);
            assert_eq!(active_mode(mode, true, true), Some(mode));
            assert_eq!(active_mode(mode, false, false), Some(mode));
        }
        assert_eq!(active_mode(GlassMode::Off, true, true), None);
    }

    #[test]
    fn stationary_glass_keeps_its_position_without_needing_a_frame_timer() {
        let mut backdrop = Backdrop::default();
        backdrop.advance(1., WaveformFxMode::Dynamic);
        assert_eq!(backdrop.phase, 0.);
        assert!(backdrop.image.is_none() && backdrop.task.is_none());
        backdrop.mode = GlassMode::Dark;
        backdrop.advance(1., WaveformFxMode::Subtle);
        let subtle = backdrop.phase;
        backdrop.advance(10., WaveformFxMode::Off);
        assert_eq!(backdrop.phase, subtle);
        backdrop.advance(1., WaveformFxMode::Dynamic);
        assert!(subtle > 0. && backdrop.phase - subtle > subtle);
    }

    #[test]
    fn backdrops_have_distinct_brightness_and_fit_in_two_mib_each() {
        for mode in [GlassMode::Clear, GlassMode::Dark] {
            let texture = make_texture(mode);
            assert!(texture.as_raw().len() <= 2 * 1024 * 1024);
            let mut luma = 0.;
            let mut brightest = 0_f32;
            for pixel in texture.pixels() {
                let [r, g, b, a] = pixel.0;
                assert_eq!(a, 255);
                let value = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
                luma += value;
                brightest = brightest.max(value);
            }
            let mean = luma / (texture.width() * texture.height()) as f32;
            if mode == GlassMode::Dark {
                assert!(mean < 85.);
            } else {
                assert!(mean > 165.);
            }
            assert!(brightest > mean + 20.);
        }
    }
}
