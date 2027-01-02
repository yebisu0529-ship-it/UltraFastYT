//! The dock's short note on what the app is sending to the output device.

use rytm_core::OutputFormat;

use crate::{
    i18n::{Locale, tr_pair},
    icons::IconName,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    CallQuality,
    Bluetooth,
    Exclusive,
    Shared,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OutputBadge {
    route: Route,
    format: OutputFormat,
}

impl OutputBadge {
    /// `None` when there is neither a route nor a rate worth a badge.
    pub(super) fn of(format: &OutputFormat) -> Option<Self> {
        let route = if format.voice {
            Route::CallQuality
        } else if format.bluetooth {
            Route::Bluetooth
        } else if format.exclusive {
            Route::Exclusive
        } else {
            Route::Shared
        };
        (route != Route::Shared || format.sample_rate_hz > 0).then_some(Self {
            route,
            format: *format,
        })
    }

    pub(super) fn call_quality(self) -> bool {
        self.route == Route::CallQuality
    }

    pub(super) fn icon(self) -> IconName {
        match self.route {
            Route::CallQuality => IconName::Phone,
            Route::Bluetooth => IconName::Bluetooth,
            Route::Exclusive => IconName::Lock,
            Route::Shared => IconName::AudioLines,
        }
    }

    pub(super) fn label(self, locale: Locale) -> String {
        let route = match self.route {
            Route::CallQuality => Some(tr_pair(locale, "Call quality", "通話音質")),
            Route::Bluetooth => Some("Bluetooth"),
            Route::Exclusive => Some(tr_pair(locale, "Exclusive", "排他")),
            Route::Shared => None,
        };
        join([route.map(str::to_owned), self.rate()])
    }

    pub(super) fn hint(self, locale: Locale) -> String {
        let format = self.format;
        let channels = match format.channels {
            0 => None,
            1 => Some(tr_pair(locale, "Mono", "モノラル").to_owned()),
            2 => Some(tr_pair(locale, "Stereo", "ステレオ").to_owned()),
            count => Some(format!("{count} ch")),
        };
        let sharing = if format.exclusive {
            tr_pair(locale, "Exclusive", "排他")
        } else {
            tr_pair(locale, "Shared", "共有")
        };
        let detail = join([
            format.bluetooth.then(|| "Bluetooth".to_owned()),
            self.rate(),
            channels,
            Some(sharing.to_owned()),
        ]);
        match (self.call_quality(), locale) {
            (true, Locale::En) => format!("Call-quality output: {detail}. Open audio settings"),
            (true, Locale::Ja) => format!("通話音質の出力: {detail}。音声設定を開く"),
            (false, Locale::En) => format!("Output: {detail}. Open audio settings"),
            (false, Locale::Ja) => format!("出力: {detail}。音声設定を開く"),
        }
    }

    fn rate(self) -> Option<String> {
        let hz = self.format.sample_rate_hz;
        (hz > 0).then(|| format!("{} kHz", f64::from(hz) / 1000.0))
    }
}

fn join<const N: usize>(parts: [Option<String>; N]) -> String {
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use gpui::AssetSource as _;
    use gpui_kit_assets::AllAssets;

    use super::*;

    fn badge(format: OutputFormat) -> OutputBadge {
        OutputBadge::of(&format).expect("a badge for this format")
    }

    fn pcm(sample_rate_hz: u32, channels: u16) -> OutputFormat {
        OutputFormat {
            sample_rate_hz,
            channels,
            ..OutputFormat::default()
        }
    }

    #[test]
    fn the_badge_names_the_route_and_rate_in_both_languages() {
        let bluetooth = badge(OutputFormat {
            bluetooth: true,
            ..pcm(48_000, 2)
        });
        let exclusive = badge(OutputFormat {
            exclusive: true,
            ..pcm(96_000, 2)
        });
        let shared = badge(pcm(44_100, 2));
        for (badge, en, ja) in [
            (bluetooth, "Bluetooth · 48 kHz", "Bluetooth · 48 kHz"),
            (exclusive, "Exclusive · 96 kHz", "排他 · 96 kHz"),
            (shared, "44.1 kHz", "44.1 kHz"),
        ] {
            assert_eq!(badge.label(Locale::En), en);
            assert_eq!(badge.label(Locale::Ja), ja);
            assert!(!badge.call_quality(), "{en}");
        }
        assert_eq!(
            bluetooth.hint(Locale::En),
            "Output: Bluetooth · 48 kHz · Stereo · Shared. Open audio settings"
        );
        assert_eq!(
            exclusive.hint(Locale::Ja),
            "出力: 96 kHz · ステレオ · 排他。音声設定を開く"
        );
    }

    #[test]
    fn call_quality_is_told_apart_by_words_and_icon_as_well_as_colour() {
        let music = badge(OutputFormat {
            bluetooth: true,
            ..pcm(48_000, 2)
        });
        let call = badge(OutputFormat {
            bluetooth: true,
            voice: true,
            ..pcm(16_000, 1)
        });
        assert!(call.call_quality());
        assert_ne!(call.icon(), music.icon());
        assert_eq!(call.label(Locale::En), "Call quality · 16 kHz");
        assert_eq!(call.label(Locale::Ja), "通話音質 · 16 kHz");
        assert_eq!(
            call.hint(Locale::En),
            "Call-quality output: Bluetooth · 16 kHz · Mono · Shared. Open audio settings"
        );
        assert_eq!(
            call.hint(Locale::Ja),
            "通話音質の出力: Bluetooth · 16 kHz · モノラル · 共有。音声設定を開く"
        );
    }

    #[test]
    fn an_output_with_nothing_to_report_has_no_badge() {
        assert_eq!(OutputBadge::of(&OutputFormat::default()), None);
        assert_eq!(OutputBadge::of(&pcm(0, 2)), None);
        let rateless = badge(OutputFormat {
            bluetooth: true,
            ..OutputFormat::default()
        });
        assert_eq!(rateless.label(Locale::Ja), "Bluetooth");
        assert_eq!(badge(pcm(22_050, 6)).label(Locale::En), "22.05 kHz");
        assert!(badge(pcm(22_050, 6)).hint(Locale::En).contains("6 ch"));
    }

    #[test]
    fn every_badge_icon_is_bundled() {
        for format in [
            pcm(48_000, 2),
            OutputFormat {
                exclusive: true,
                ..pcm(48_000, 2)
            },
            OutputFormat {
                bluetooth: true,
                ..pcm(48_000, 2)
            },
            OutputFormat {
                bluetooth: true,
                voice: true,
                ..pcm(16_000, 1)
            },
        ] {
            let name = badge(format).icon();
            let asset = AllAssets.load(&name.path()).expect("asset lookup");
            assert!(asset.is_some(), "missing bundled SVG asset for {name:?}");
        }
    }
}
