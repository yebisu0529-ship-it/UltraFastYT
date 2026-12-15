use cpal::traits::{DeviceTrait, HostTrait};
use rytm_core::OutputFormat;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Mix {
    pub rate: u32,
    pub channels: u16,
    pub bluetooth: bool,
}

pub(super) fn is_bluetooth(device: &cpal::Device, id: &str) -> bool {
    device
        .description()
        .is_ok_and(|d| d.interface_type() == cpal::InterfaceType::Bluetooth)
        || crate::endpoint::is_bluetooth(id)
}

impl Mix {
    pub fn for_device(id: &str, device: &cpal::Device, mix: &cpal::SupportedStreamConfig) -> Self {
        Self {
            rate: mix.sample_rate(),
            channels: mix.channels(),
            bluetooth: is_bluetooth(device, id),
        }
    }

    pub fn voice(self) -> bool {
        self.bluetooth && self.channels == 1 && (8_000..=24_000).contains(&self.rate)
    }

    pub fn try_music_output(self, enabled: bool, fixed: bool) -> bool {
        enabled && !fixed && self.voice()
    }

    pub fn changed(self, active: OutputFormat) -> bool {
        (self.bluetooth || active.bluetooth)
            && (self.bluetooth != active.bluetooth
                || self.rate != active.sample_rate_hz
                || self.voice() != active.voice)
    }

    pub fn shared_rate(self, recovery_rate: Option<u32>) -> u32 {
        if self.bluetooth {
            self.rate
        } else {
            recovery_rate.unwrap_or(self.rate)
        }
    }

    pub fn shared_output(self, rate: u32, channels: u16) -> OutputFormat {
        OutputFormat {
            sample_rate_hz: rate,
            channels,
            bluetooth: self.bluetooth,
            voice: self.voice(),
            ..OutputFormat::default()
        }
    }
}

// Never authorize a device switch from a display name or from a list of
// supported rates. WASAPI can accept a stereo stream on a mono endpoint.
fn unique_stereo(
    candidates: impl Iterator<Item = (String, Mix)>,
    same_device: impl Fn(&str) -> bool,
) -> Option<(String, Mix)> {
    let mut matches = candidates.filter(|(id, mix)| {
        !id.is_empty()
            && mix.bluetooth
            && mix.channels == 2
            && mix.rate >= 44_100
            && same_device(id)
    });
    let candidate = matches.next()?;
    matches.next().is_none().then_some(candidate)
}

pub(super) fn stereo_sibling(host: &cpal::Host, default_id: &str) -> Option<(String, Mix)> {
    if default_id.is_empty() {
        return None;
    }
    let candidates = host.output_devices().ok()?.filter_map(|device| {
        let id = device.id().ok()?.to_string();
        if id == default_id {
            return None;
        }
        let config = device.default_output_config().ok()?;
        Some((id.clone(), Mix::for_device(&id, &device, &config)))
    });
    unique_stereo(candidates, |id| {
        crate::endpoint::same_physical_device(default_id, id)
    })
}

pub(super) fn resolve_preference<T>(
    pin: Option<&str>,
    mut find: impl FnMut(Option<&str>) -> Option<T>,
) -> Option<(T, bool)> {
    if let Some(id) = pin
        && let Some(device) = find(Some(id))
    {
        return Some((device, true));
    }
    find(None).map(|device| (device, false))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputRefresh {
    Keep,
    Reopen,
    PauseAndReopen,
}

pub(super) fn refresh_plan(
    current: Option<&str>,
    wanted: Option<&str>,
    force: bool,
    detached_bluetooth: bool,
) -> OutputRefresh {
    if detached_bluetooth || (current.is_some() && wanted.is_none()) {
        OutputRefresh::PauseAndReopen
    } else if force || current != wanted {
        OutputRefresh::Reopen
    } else {
        OutputRefresh::Keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VOICE: Mix = Mix {
        rate: 16_000,
        channels: 1,
        bluetooth: true,
    };
    const STEREO: Mix = Mix {
        rate: 48_000,
        channels: 2,
        bluetooth: true,
    };

    #[test]
    fn only_low_rate_mono_bluetooth_defaults_can_be_redirected() {
        for rate in [8_000, 16_000, 24_000] {
            let call = Mix { rate, ..VOICE };
            assert!(call.try_music_output(true, false));
            assert!(!call.try_music_output(false, false));
            assert!(!call.try_music_output(true, true));
        }
        for route in [
            STEREO,
            Mix {
                bluetooth: false,
                ..VOICE
            },
            Mix {
                channels: 2,
                ..VOICE
            },
            Mix { rate: 0, ..VOICE },
            Mix {
                rate: 44_100,
                ..VOICE
            },
        ] {
            assert!(!route.try_music_output(true, false));
            assert!(!route.voice());
        }
    }

    #[test]
    fn choice_needs_one_verified_stereo_sibling() {
        let choose = |rows: &[(&str, Mix)]| {
            unique_stereo(rows.iter().map(|(id, m)| (id.to_string(), *m)), |id| {
                id == "same" || id == "duplicate"
            })
        };
        let usb = Mix {
            bluetooth: false,
            ..STEREO
        };
        let low = Mix {
            rate: 32_000,
            ..STEREO
        };
        assert_eq!(choose(&[("other", STEREO), ("same", usb)]), None);
        assert_eq!(choose(&[("same", low), ("same", VOICE)]), None);
        assert_eq!(choose(&[("duplicate", STEREO), ("same", STEREO)]), None);
        assert_eq!(
            choose(&[("other", STEREO), ("same", STEREO)]),
            Some(("same".into(), STEREO))
        );
        assert!(choose(&[]).is_none());
    }

    #[test]
    fn hotplug_distinguishes_unplugging_from_an_intentional_switch() {
        use OutputRefresh::*;
        let bt = Some("headphones");
        let speakers = Some("speakers");
        assert_eq!(refresh_plan(bt, bt, false, false), Keep);
        assert_eq!(refresh_plan(bt, bt, true, false), Reopen);
        assert_eq!(refresh_plan(bt, speakers, false, false), Reopen);
        assert_eq!(refresh_plan(bt, speakers, true, true), PauseAndReopen);
        assert_eq!(refresh_plan(bt, None, false, true), PauseAndReopen);
        assert_eq!(refresh_plan(speakers, None, false, false), PauseAndReopen);
        assert_eq!(refresh_plan(None, None, false, false), Keep);
        assert_eq!(refresh_plan(None, bt, false, false), Reopen);
        assert_eq!(refresh_plan(speakers, bt, false, false), Reopen);
    }

    #[test]
    fn disconnected_pin_uses_the_same_default_stereo_selection_as_stream_open() {
        let active = STEREO.shared_output(48_000, 2);
        for pin in [Some("missing-dac"), None] {
            let (mix, fixed) = resolve_preference(pin, |id| id.is_none().then_some(VOICE)).unwrap();
            let wanted = if mix.try_music_output(true, fixed) {
                STEREO
            } else {
                mix
            };
            assert!(!wanted.changed(active));
            assert!(
                Mix {
                    rate: 44_100,
                    ..wanted
                }
                .changed(active)
            );
        }
        let (mix, fixed) = resolve_preference(Some("call"), |_| Some(VOICE)).unwrap();
        assert!(!mix.try_music_output(true, fixed));
        assert!(mix.changed(active));
        assert!(resolve_preference::<Mix>(Some("missing"), |_| None).is_none());
    }

    #[test]
    fn recovery_never_reuses_the_call_rate_for_music() {
        assert_eq!(STEREO.shared_rate(Some(VOICE.rate)), 48_000);
        let cd = Mix {
            rate: 44_100,
            ..STEREO
        };
        assert_eq!(cd.shared_rate(Some(96_000)), 44_100);
        assert_eq!(VOICE.shared_rate(Some(48_000)), 16_000);
        let wired = Mix {
            bluetooth: false,
            ..STEREO
        };
        assert_eq!(wired.shared_rate(Some(44_100)), 44_100);
        assert_eq!(wired.shared_rate(None), 48_000);
    }

    #[test]
    fn voice_hint_comes_from_mix_not_the_requested_pcm_layout() {
        assert!(VOICE.shared_output(16_000, 2).voice);
        assert!(!STEREO.shared_output(48_000, 2).voice);
    }
}
