use super::*;

#[cfg(target_os = "windows")]
#[test]
fn default_wasapi_is_bound_to_the_current_endpoint_before_starting_the_stream() {
    let host = cpal::default_host();
    let Some(following) = host.default_output_device() else {
        return;
    };
    let id = following.id().unwrap();
    let Some(specific) = host.device_by_id(&id) else {
        return;
    };
    let (chosen, resolved, _) = find_cpal_output_device(&host, None).unwrap();
    assert_eq!(resolved, id.to_string());
    assert!(
        chosen != following,
        "a virtual stream can bypass our Bluetooth pause gate"
    );
    assert!(chosen == specific);
}

#[test]
fn scheduling_warnings_do_not_trigger_a_reopen_loop() {
    let engine = machine();
    for kind in [cpal::ErrorKind::RealtimeDenied, cpal::ErrorKind::Xrun] {
        report_shared_stream_error(&engine.inner, kind.into());
        assert_eq!(engine.take_stream_error(), None);
    }
    report_shared_stream_error(&engine.inner, cpal::ErrorKind::DeviceNotAvailable.into());
    report_shared_stream_error(&engine.inner, cpal::ErrorKind::RealtimeDenied.into());
    assert!(engine.take_stream_error().is_some());
}

fn stereo() -> OutputFormat {
    OutputFormat {
        sample_rate_hz: 48000,
        channels: 2,
        bluetooth: true,
        ..OutputFormat::default()
    }
}

fn machine() -> AudioEngine {
    let engine = AudioEngine::without_output();
    engine.inner.publish_output_format(Some(stereo()));
    engine
        .inner
        .output_switching
        .store(false, Ordering::Release);
    engine
}

#[test]
fn lossless_file_does_not_imply_lossless_wireless_transport() {
    let engine = machine();
    let inner = &engine.inner;
    *inner.active_decoder_desc.write() = Some(DecoderDescription {
        codec: "flac".into(),
        source_rate: engine.output_sample_rate(),
        target_rate: engine.output_sample_rate(),
        source_channels: 2,
        bit_note: "Lossless".into(),
        buffered_frames: 256,
        resampler_mode: ResamplerKind::PassThrough1To1,
    });
    engine.set_eq(EqSettings {
        pure_direct: true,
        ..EqSettings::default()
    });
    inner.wasapi_exclusive_active.store(true, Ordering::Release);
    for bluetooth in [false, true] {
        inner.publish_output_format(Some(OutputFormat {
            bluetooth,
            exclusive: true,
            ..stereo()
        }));
        let path = engine.signal_path();
        assert_eq!(path.stages[0].quality_tier, "lossless");
        assert_eq!(path.overall_tier == "lossless", !bluetooth);
        assert_eq!(
            path.stages.last().unwrap().quality_tier == "lossless",
            !bluetooth
        );
        assert_eq!(path.output_summary.contains("Bluetooth PCM"), bluetooth);
        assert!(!path.output.unwrap().bluetooth_headroom);
    }
}

#[test]
fn in_place_changes_preserve_manual_eq_volume_mute_and_limiter_bypasses() {
    let engine = machine();
    engine.set_volume(0.21);
    engine.set_muted(true);
    for (enabled, pure_direct, true_peak_limiter, expected) in [
        (true, false, true, true),
        (false, false, true, false),
        (true, true, true, false),
        (true, false, false, false),
    ] {
        let settings = EqSettings {
            enabled,
            pure_direct,
            true_peak_limiter,
            bass_boost: 1.5,
            bands_db: [-1.5; 10],
            ..EqSettings::default()
        };
        engine.set_eq(settings.clone());
        for on in [false, true] {
            assert!(!engine.set_bluetooth_music_mode(on));
            let path = engine.signal_path();
            assert_eq!(path.output.unwrap().bluetooth_headroom, on && expected);
            assert_eq!(
                path.stages.iter().any(|s| s.name.contains("-2.0 dBTP")),
                on && expected
            );
            assert_eq!(engine.eq(), settings);
            let m = engine.snapshot_metrics();
            assert_eq!(m.volume, 0.21);
            assert!(m.muted);
        }
    }
}

#[test]
fn routing_changes_reopen_only_a_default_that_may_have_a_stereo_sibling() {
    let engine = machine();
    engine.inner.publish_output_format(Some(OutputFormat {
        stereo_preferred: true,
        ..stereo()
    }));
    assert!(engine.set_bluetooth_music_mode(false));
    assert!(!engine.set_bluetooth_music_mode(false));
    engine.inner.publish_output_format(Some(OutputFormat {
        channels: 1,
        sample_rate_hz: 16000,
        voice: true,
        ..stereo()
    }));
    assert!(engine.set_bluetooth_music_mode(true));
    assert!(!engine.signal_path().output.unwrap().bluetooth_headroom);
    engine.inner.publish_output_format(None);
    assert!(engine.signal_path().output.is_none());
    assert!(!engine.set_bluetooth_music_mode(false));
}

#[test]
fn a_late_shared_fallback_pauses_even_while_loading_but_the_same_output_does_not() {
    for status in [STATUS_PLAYING, STATUS_LOADING] {
        let engine = machine();
        *engine.inner.active_device_id.write() = Some("headphones".into());
        engine.inner.status.store(status, Ordering::Release);
        assert!(!engine.pause_on_wireless_handoff(Some("headphones")));
        assert_eq!(engine.inner.status.load(Ordering::Acquire), status);
        assert!(
            engine
                .refresh_output_device(Some("wireless-output-no-longer-available".into()), false)
                .unwrap()
        );
        assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);
        assert_eq!(engine.inner.pause_fade_total.load(Ordering::Acquire), 0);
    }
}

#[test]
fn explicit_selection_does_not_authorize_a_different_fallback_output() {
    let engine = machine();
    *engine.inner.active_device_id.write() = Some("headphones".into());
    engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
    engine
        .set_output_device(Some("missing-selected-device".into()), false)
        .unwrap();
    assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);
    assert_eq!(engine.inner.pause_fade_total.load(Ordering::Acquire), 0);
}

#[test]
fn a_wired_handoff_does_not_force_a_pause() {
    let engine = machine();
    engine.inner.publish_output_format(Some(OutputFormat {
        bluetooth: false,
        ..stereo()
    }));
    engine.inner.status.store(STATUS_PLAYING, Ordering::Release);
    assert!(!engine.pause_on_wireless_handoff(Some("speakers")));
    assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Playing);
}

#[test]
fn recovery_cannot_play_a_lost_bluetooth_route_on_the_default_speakers() {
    let mut engine = machine();
    engine.allow_silent_clock = false;
    let inner = &engine.inner;
    *inner.active_device_id.write() = Some("wireless-output-no-longer-available".into());
    inner.last_sample_bits[0].store(f32_bits(0.8), Ordering::Relaxed);
    inner.status.store(STATUS_PLAYING, Ordering::Release);
    let _ = engine.recover_output_stream();
    assert_eq!(engine.snapshot_metrics().status, PlaybackStatus::Paused);
    assert_eq!(inner.pause_fade_total.load(Ordering::Acquire), 0);
    let mut block = [0.9; 64];
    assert_eq!(render_stereo(inner, &mut block), 0);
    assert_eq!(block, [0.0; 64]);
}

#[test]
fn desktop_fallback_never_runs_a_silent_clock() {
    let mut engine = machine();
    engine.allow_silent_clock = false;
    let clone = engine.clone();
    engine.install_headless_output();
    assert!(clone.output_unavailable());
    assert!(!clone.inner.clock_enabled.load(Ordering::Acquire));
    assert!(!clone.inner.headless_thread_started.load(Ordering::Acquire));
    assert!(clone.signal_path().output.is_none());
    assert!(
        !clone
            .signal_path()
            .stages
            .iter()
            .any(|s| s.name.contains("-2.0 dBTP"))
    );
    let silent = AudioEngine::new_headless();
    assert!(!silent.output_unavailable());
    assert!(silent.inner.clock_enabled.load(Ordering::Acquire));
}

#[test]
fn render_enforces_wireless_limit_after_reconfiguration() {
    for rate in [44_100, 48_000, 96_000] {
        let engine = machine();
        let inner = &engine.inner;
        engine.set_eq(EqSettings {
            loudness_norm: false,
            ..EqSettings::default()
        });
        commit_output_rate_change(inner, rate);
        let tap = SourceTap::new(65_536, 1_000, "pcm".into(), None, None, 1, true);
        let loud = (0..32_000)
            .flat_map(|i| {
                let x = (std::f32::consts::TAU * 1_000.0 * i as f32 / rate as f32).sin();
                [x, x * 0.5]
            })
            .collect::<Vec<_>>();
        tap.ring.push(&loud);
        inner.pipeline.lock().gapless.set_active(Some(tap));
        inner.status.store(STATUS_PLAYING, Ordering::Release);
        let mut block = [0.0f32; 1024];
        for on in [true, false, true] {
            engine.set_bluetooth_music_mode(on);
            let mut peak = 0.0f32;
            for _ in 0..20 {
                assert_eq!(render_stereo(inner, &mut block), 512);
                peak = block.iter().map(|x| x.abs()).fold(peak, f32::max);
                assert!(
                    block
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .all(|s| (s[0] * 0.5 - s[1]).abs() < 1e-6)
                );
            }
            if on {
                assert!((0.6..=0.794_329).contains(&peak), "{rate} on: {peak}");
            } else {
                assert!((0.795..=0.891_252).contains(&peak), "{rate} off: {peak}");
            }
        }
    }
}
