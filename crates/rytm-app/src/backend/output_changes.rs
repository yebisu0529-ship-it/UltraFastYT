use super::{LiveBackend, Locale, OUTPUT_RECOVERY_COOLDOWN, PlaybackStatus, WsEvent};
use rytm_audio::engine::OutputRefresh;
use rytm_win::AudioOutputEvent;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Changes {
    first: Option<Instant>,
    last: Option<Instant>,
    default_changed: bool,
    busy: bool,
}

impl Changes {
    #[cfg(test)]
    pub(super) fn in_flight(&self) -> bool {
        self.busy
    }

    fn observe(&mut self, now: Instant, events: &[AudioOutputEvent]) {
        if events.is_empty() {
            return;
        }
        self.first.get_or_insert(now);
        self.last = Some(now);
        self.default_changed |= events
            .iter()
            .any(|e| matches!(e, AudioOutputEvent::DefaultChanged(_)));
    }

    fn take_ready(&mut self, now: Instant, failed: bool) -> Option<bool> {
        if self.busy {
            return None;
        }
        // Windows reports a headset's input, output and default changes separately.
        if !failed
            && now.saturating_duration_since(self.last?) < Duration::from_millis(200)
            && now.saturating_duration_since(self.first?) < Duration::from_millis(750)
        {
            return None;
        }
        self.first = None;
        self.last = None;
        self.busy = true;
        Some(std::mem::take(&mut self.default_changed))
    }
}

impl LiveBackend {
    pub(super) fn poll_audio_outputs(&self, native: bool) {
        let events = self.inner.audio_watcher.lock().poll();
        if !native {
            return;
        }
        let now = Instant::now();
        let mut pending = self.inner.output_events.lock();
        pending.observe(now, &events);
        if pending.busy {
            return;
        }
        let error = {
            let mut last = self.inner.last_output_recovery.lock();
            if last.is_none_or(|at| now.saturating_duration_since(at) >= OUTPUT_RECOVERY_COOLDOWN) {
                let error = self.inner.audio.take_stream_error();
                if error.is_some() {
                    *last = Some(now);
                }
                error
            } else {
                None
            }
        };
        // Starting playback is a fresh retry request even if Windows never
        // announced that another app released exclusive access.
        let retry = self.inner.audio.output_unavailable() && self.playback_needs_output();
        let Some(default_changed) = pending.take_ready(now, error.is_some() || retry) else {
            return;
        };
        drop(pending);
        let bg = self.clone();
        tokio::task::spawn_blocking(move || {
            bg.refresh_audio_route(default_changed, error);
            bg.inner.output_events.lock().busy = false;
        });
    }

    fn refresh_audio_route(&self, default_changed: bool, error: Option<String>) {
        let _change = self.inner.output_change.lock();
        if !self.should_use_native_audio() {
            return;
        }
        let (pin, exclusive) = {
            let cfg = self.inner.config.read();
            (cfg.audio_output_device.clone(), cfg.wasapi_exclusive)
        };
        let audio = &self.inner.audio;
        let plan = audio.output_refresh(
            pin.as_deref(),
            default_changed,
            error.is_some() || audio.output_unavailable(),
        );
        if let Some(error) = error {
            tracing::warn!(%error, "audio output interrupted");
        }
        if plan != OutputRefresh::Keep {
            let paused = plan == OutputRefresh::PauseAndReopen && self.pause_for_output_loss();
            let handoff = audio
                .refresh_output_device(pin, exclusive)
                .unwrap_or_else(|err| {
                    tracing::warn!(%err, "could not reopen audio output");
                    false
                });
            let unavailable = audio.is_headless();
            if paused {
                self.notify_output_loss(unavailable);
            } else {
                self.finish_output_switch(handoff);
            }
        }
        self.publish_output_change();
    }

    pub(super) fn finish_output_switch(&self, handoff: bool) {
        let missing = self.inner.audio.output_unavailable();
        if (handoff || missing) && (self.pause_for_output_loss() || handoff) {
            self.notify_output_loss(missing);
        }
    }

    pub(super) fn retry_current_output(&self) {
        let _change = self.inner.output_change.lock();
        if self.should_use_native_audio() && self.inner.audio.output_unavailable() {
            let (pin, exclusive) = {
                let cfg = self.inner.config.read();
                (cfg.audio_output_device.clone(), cfg.wasapi_exclusive)
            };
            if let Err(error) = self.apply_audio_choice(pin, exclusive, false) {
                tracing::warn!(%error, "could not reconnect to audio output");
            }
            self.publish_output_change();
        }
    }

    pub(super) fn apply_audio_choice(
        &self,
        pin: Option<String>,
        exclusive: bool,
        selected: bool,
    ) -> Result<(), rytm_audio::AudioError> {
        let handoff = self
            .inner
            .audio
            .apply_output_preference(pin, exclusive, selected)?;
        self.finish_output_switch(handoff);
        Ok(())
    }

    pub(super) fn publish_output_change(&self) {
        self.emit_ws(WsEvent::SignalPath(self.inner.audio.signal_path()));
        self.inner
            .output_revision
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.emit_ws(WsEvent::State(self.current_snapshot()));
    }

    pub(super) fn notify_output_loss(&self, unavailable: bool) {
        self.emit_ws(WsEvent::Toast {
            level: "warn".to_string(),
            message: match (self.resolved_locale(), unavailable) {
                (Locale::Ja, true) => {
                    "音声出力がありません。機器を接続し、音声と出力で確認してください。"
                }
                (Locale::Ja, false) => "Bluetooth の出力先が変わったため、一時停止しました。",
                (Locale::En, true) => "No audio output. Connect a device and check Audio & output.",
                (Locale::En, false) => "Playback paused because the Bluetooth output changed.",
            }
            .to_string(),
        });
    }

    fn playback_needs_output(&self) -> bool {
        let (axis, active) = {
            let player = self.inner.player.read();
            (
                player.snapshot.axis,
                matches!(
                    player.snapshot.status,
                    PlaybackStatus::Playing | PlaybackStatus::Loading
                ),
            )
        };
        active && self.is_native_playback_active(axis)
    }

    pub(super) fn pause_for_output_loss(&self) -> bool {
        if self.playback_needs_output() {
            self.pause_playback(None);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotplug_burst_merges_and_events_during_a_rebind_are_retained() {
        let mut changes = Changes::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(changes.take_ready(start, false), None);
        changes.observe(start, &[AudioOutputEvent::DefaultChanged(None)]);
        changes.observe(at(140), &[AudioOutputEvent::DevicesChanged]);
        assert!(changes.take_ready(at(250), false).is_none());
        assert_eq!(changes.take_ready(at(340), false), Some(true));
        changes.observe(at(360), &[AudioOutputEvent::DevicesChanged]);
        assert!(changes.take_ready(at(600), false).is_none());
        changes.busy = false;
        assert_eq!(changes.take_ready(at(601), false), Some(false));
        changes.busy = false;
        assert!(changes.take_ready(at(900), false).is_none());
        assert_eq!(changes.take_ready(at(901), true), Some(false));
    }

    #[test]
    fn a_burst_of_device_notifications_cannot_defer_refresh_forever() {
        let mut changes = Changes::default();
        let start = Instant::now();
        for ms in (0..=750).step_by(50) {
            let now = start + Duration::from_millis(ms);
            changes.observe(now, &[AudioOutputEvent::DevicesChanged]);
            assert_eq!(changes.take_ready(now, false), (ms == 750).then_some(false));
        }
    }
}
