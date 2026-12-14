use super::tr;
use crate::backend::{LiveBackend, sanitize_crossfade};
use rytm_core::{
    EQ_FREQUENCIES_HZ, EqSettings, PlaybackStatus, WsEvent,
    copilot::{
        EqOffer, EqOperation, EqReceipt, EqRequest, EqStatus, LocalizedSample, PREVIEW_SECS,
    },
    i18n::Locale,
};
use rytm_server::{BackendError, BackendResult};
use std::{
    collections::VecDeque,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(in crate::backend) struct Studio {
    offers: VecDeque<EqOffer>,
    audition: Option<Audition>,
    undo: Option<Undo>,
    warned_unsaved: bool,
}

enum SaveMode<'a> {
    Manual(&'a mut bool),
    Required,
}

struct Audition {
    id: String,
    media_id: String,
    generation: u64,
    until: Option<Instant>,
}

struct Undo {
    id: String,
    before: EqSettings,
    after: EqSettings,
}

impl Studio {
    pub(super) fn is_auditioning(&self) -> bool {
        self.audition.is_some()
    }

    fn expire_measurements(&mut self, backend: &LiveBackend) {
        self.offers.retain(|offer| {
            let Some(source) = &offer.media_id else {
                return true;
            };
            if backend.carries_eq_source(source) {
                return true;
            }
            if self.audition.take_if(|a| a.id == offer.id).is_some() {
                backend.restore_saved_eq();
            }
            backend.eq_receipt(offer.id.clone(), EqStatus::Expired);
            false
        });
    }

    pub(in crate::backend) fn reset(&mut self, backend: &LiveBackend) {
        if let Some(preview) = self.audition.take() {
            backend.eq_receipt(preview.id, EqStatus::Restored);
        }
        if let Some(undo) = self.undo.take() {
            backend.eq_receipt(undo.id, EqStatus::Expired);
        }
    }

    fn insert(&mut self, backend: &LiveBackend, offer: EqOffer) {
        while self.offers.len() >= 16 {
            let Some(index) = self
                .offers
                .iter()
                .position(|o| self.audition.as_ref().is_none_or(|a| a.id != o.id))
            else {
                break;
            };
            if let Some(old) = self.offers.remove(index) {
                backend.eq_receipt(old.id, EqStatus::Expired);
            }
        }
        self.offers.push_back(offer);
    }
}

fn voicing(id: &str) -> Option<[f32; 10]> {
    Some(match id {
        "eq_vocal" => [-1.5, -1.0, -0.5, -0.75, 0.0, 0.75, 1.75, 1.25, 0.25, 0.0],
        "eq_warm" => [0.0, 0.5, 1.25, 1.0, 0.5, 0.0, -0.25, -0.5, -0.5, -0.25],
        "eq_sub" => [1.25, 2.25, 1.5, -0.5, -0.75, 0.0, 0.25, 0.25, 0.0, 0.0],
        "eq_soft" => [0.0, 0.0, 0.25, 0.25, 0.0, 0.0, -0.25, -1.5, -2.25, -0.75],
        "eq_air" => [0.0, 0.0, -0.25, -0.5, -0.5, 0.0, 0.5, 0.75, 1.25, 1.5],
        "eq_night" => [-3.0, -2.5, -1.5, -0.5, 0.25, 0.75, 1.0, 0.5, -0.5, -0.75],
        "eq_speech" => [-3.0, -2.75, -2.0, -1.25, 0.25, 1.25, 2.0, 1.25, -0.25, -1.0],
        "eq_flat" => [0.0; 10],
        _ => return None,
    })
}

fn blend_track_eq(correction: [f32; 10], dominant: usize, preference: [f32; 10]) -> [f32; 10] {
    let boost_ceiling = [1.0, 2.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 2.0, 1.0];
    std::array::from_fn(|band| {
        let correction = correction[band];
        let preference = preference[band].clamp(-3.0, 3.0) * 0.75;
        let adjustment = if preference > 0.0 && correction <= 0.0 {
            if band == dominant || correction < 0.0 {
                preference.min(-0.5 * correction)
            } else {
                preference * 0.5
            }
        } else {
            preference
        };
        let gain = (correction + adjustment).clamp(-3.0, boost_ceiling[band]);
        (gain * 4.0).round() / 4.0 + 0.0
    })
}

fn proposed_eq(base: &EqSettings, offer: &EqOffer) -> EqSettings {
    EqSettings {
        enabled: true,
        pure_direct: false,
        auto_headroom: true,
        true_peak_limiter: true,
        bass_boost: offer.bass_boost,
        preset: if offer.media_id.is_some() {
            "Copilot · Track EQ".to_owned()
        } else {
            format!("Copilot · {}", offer.title)
        },
        bands_db: offer.bands_db,
        ..base.clone()
    }
}

fn stale(ja: bool) -> BackendError {
    BackendError::bad_request(tr(
        ja,
        "This EQ is out of date. Choose a sound again.",
        "この提案は期限切れです。もう一度音質を選んでください。",
    ))
}

impl LiveBackend {
    fn carries_eq_source(&self, id: &str) -> bool {
        let player = self.inner.player.read();
        let snap = &player.snapshot;
        matches!(
            snap.status,
            PlaybackStatus::Playing | PlaybackStatus::Paused
        ) && (snap.current_track.as_ref().is_some_and(|t| t.id == id)
            || snap.current_video.as_ref().is_some_and(|v| v.id == id))
            && self.inner.audio_media_id.read().as_deref() == Some(id)
            && self.inner.audio.is_carrying(id)
    }

    pub(super) fn offer_eq(
        &self,
        entry: LocalizedSample,
        ja: bool,
    ) -> BackendResult<(EqOffer, String)> {
        let native = self.is_native_playback_active(self.current_axis());
        let mut offer = EqOffer {
            id: uuid::Uuid::new_v4().to_string(),
            title: entry.title.into(),
            media_id: None,
            bands_db: [0.; 10],
            bass_boost: 0.0,
            analyzed_ms: 0,
            dominant_band: None,
            native,
        };
        let mut explanation = entry.detail.to_owned();
        let matched = entry.id.strip_prefix("eq_match_");
        if entry.id == "eq_balance" || matched.is_some() {
            if !native {
                return Err(BackendError::bad_request(tr(
                    ja,
                    "Track analysis needs native playback. Open the desktop player or choose a sound preset.",
                    "原音の解析にはデスクトップ版のネイティブ再生が必要です。ほかの音質も試せます。",
                )));
            }
            let generation = self.inner.play_generation.load(Ordering::Acquire);
            let id = self.inner.audio.sync_clock().media_id;
            if !self.carries_eq_source(&id) {
                return Err(BackendError::bad_request(tr(
                    ja,
                    "Play a track or video first, then try the analysis again.",
                    "曲か動画を再生してから、もう一度解析してください。",
                )));
            }
            let advice = self.inner.audio.eq_advice_for_media(&id).ok_or_else(||BackendError::bad_request(tr(ja,
                "There is not enough audio to measure yet. Let a few seconds of music play and retry.",
                "解析できる音がまだ足りません。音のある部分を数秒再生して、もう一度試してください。")))?;
            if !self.carries_eq_source(&id)
                || self.inner.play_generation.load(Ordering::Acquire) != generation
            {
                return Err(stale(ja));
            }
            let title = {
                let player = self.inner.player.read();
                let snap = &player.snapshot;
                snap.current_track
                    .as_ref()
                    .filter(|t| t.id == id)
                    .map(|t| &t.title)
                    .or_else(|| {
                        snap.current_video
                            .as_ref()
                            .filter(|v| v.id == id)
                            .map(|v| &v.title)
                    })
                    .filter(|s| !s.trim().is_empty())
                    .cloned()
            };
            if let Some(title) = title {
                let title: String = title.chars().take(80).collect();
                offer.title = if matched.is_some() {
                    format!("{} · {title}", entry.title)
                } else {
                    title
                };
            }
            let seconds = advice.analyzed_ms as f32 / 1000.;
            let hz = EQ_FREQUENCIES_HZ[advice.dominant_band];
            explanation = tr(
                ja,
                format!(
                    "Analyzed {seconds:.1} s before EQ. The band near {hz} Hz stood out most against the reference."
                ),
                format!(
                    "補正前の音を計{seconds:.1}秒解析。基準と比べて{hz} Hz付近が最も目立ちます。"
                ),
            );
            offer.media_id = Some(id);
            offer.analyzed_ms = advice.analyzed_ms;
            offer.dominant_band = Some(advice.dominant_band);
            offer.bands_db = advice.bands_db;
            if let Some(style) = matched {
                let preference = if style == "personal" {
                    let (saved, boost) = {
                        let config = self.inner.config.read();
                        (config.eq.bands_db, config.eq.bass_boost)
                    };
                    offer.bass_boost = boost;
                    if boost > 0.0 {
                        explanation.push_str(&tr(
                            ja,
                            format!("\nKept your saved bass boost of +{boost} dB."),
                            format!("\n保存済みの低音ブースト（+{boost} dB）を維持します。"),
                        ));
                    }
                    let flat = saved.iter().all(|gain| *gain == saved[0]);
                    if flat && boost == 0.0 {
                        explanation.push_str(tr(
                            ja,
                            "\nYour saved EQ curve is flat, so this suggestion uses only the track analysis.",
                            "\n保存済みのEQカーブがフラットなので、今回は原音の解析結果だけを使います。",
                        ));
                    }
                    if flat {
                        [0.0; 10]
                    } else {
                        let average = saved.iter().sum::<f32>() / saved.len() as f32;
                        explanation.push_str(tr(
                            ja,
                            "\nUsed the shape of your saved EQ as your preference.",
                            "\n保存済みEQの音色の傾向を好みとして反映しました。",
                        ));
                        saved.map(|gain| gain - average)
                    }
                } else {
                    explanation.push('\n');
                    explanation.push_str(entry.detail);
                    voicing(&format!("eq_{style}"))
                        .ok_or_else(|| BackendError::bad_request("Unknown EQ preset"))?
                };
                offer.bands_db = blend_track_eq(advice.bands_db, advice.dominant_band, preference);
                explanation.push_str(tr(
                    ja,
                    "\nAudition for 20 seconds, apply for this track, or save for all tracks. Choose an option to apply the suggestion.",
                    "\n20秒試聴、この曲だけに適用、全曲に保存から選べます。選んだときに提案が反映されます。",
                ));
            }
        } else {
            offer.bands_db =
                voicing(entry.id).ok_or_else(|| BackendError::bad_request("Unknown EQ preset"))?;
        }
        self.inner.eq_studio.lock().insert(self, offer.clone());
        Ok((offer, explanation))
    }

    fn eq_receipt(&self, id: String, status: EqStatus) -> EqReceipt {
        self.emit_ws(WsEvent::AiStep(serde_json::json!({
            "kind":"eq_status", "id":id, "status":status,
        })));
        EqReceipt { id, status }
    }

    fn restore_saved_eq(&self) {
        let base = self.inner.player.read().snapshot.eq.clone();
        self.inner.audio.set_eq(base);
    }

    fn restore_eq(&self, preview: Audition) -> EqReceipt {
        self.restore_saved_eq();
        self.eq_receipt(preview.id, EqStatus::Restored)
    }

    pub(in crate::backend) fn expire_eq_preview(&self, now: Instant) {
        let Some(mut studio) = self.inner.eq_studio.try_lock() else {
            return;
        };
        studio.expire_measurements(self);
        if studio.audition.as_ref().is_some_and(|a| {
            a.until.is_some_and(|end| end <= now)
                || a.generation != self.inner.play_generation.load(Ordering::Acquire)
                || !self.carries_eq_source(&a.media_id)
        }) && let Some(preview) = studio.audition.take()
        {
            self.restore_eq(preview);
        }
    }

    pub(in crate::backend) fn operate_eq(&self, request: EqRequest) -> BackendResult<EqReceipt> {
        let mut studio = self.inner.eq_studio.lock();
        let ja = Locale::resolve(&self.inner.config.read().locale) == Locale::Ja;
        let id = request.id;
        let current = self.inner.player.read().snapshot.eq.clone();
        match request.operation {
            EqOperation::Restore => {
                let preview = studio
                    .audition
                    .take_if(|p| p.id == id)
                    .ok_or_else(|| stale(ja))?;
                Ok(self.restore_eq(preview))
            }
            EqOperation::Undo => {
                let saved = studio
                    .undo
                    .as_ref()
                    .filter(|undo| undo.id == id && undo.after == current)
                    .ok_or_else(|| stale(ja))?;
                self.persist_eq(saved.before.clone(), SaveMode::Required)?;
                studio.undo = None;
                studio.reset(self);
                Ok(self.eq_receipt(id, EqStatus::Undone))
            }
            EqOperation::Preview | EqOperation::Track | EqOperation::Save => {
                let index = studio
                    .offers
                    .iter()
                    .position(|offer| offer.id == id)
                    .ok_or_else(|| stale(ja))?;
                let offer = &studio.offers[index];
                if offer
                    .media_id
                    .as_ref()
                    .is_some_and(|song| !self.carries_eq_source(song))
                {
                    return Err(stale(ja));
                }
                let settings = proposed_eq(&current, offer);
                if request.operation != EqOperation::Save {
                    let clock = self.inner.audio.sync_clock();
                    let media_id = clock.media_id;
                    let generation = self.inner.play_generation.load(Ordering::Acquire);
                    if offer
                        .media_id
                        .as_ref()
                        .is_some_and(|song| *song != media_id)
                    {
                        return Err(stale(ja));
                    }
                    let preview = request.operation == EqOperation::Preview;
                    if !self.carries_eq_source(&media_id)
                        || !clock.running && preview
                        || !self.is_native_playback_active(self.current_axis())
                    {
                        return Err(BackendError::bad_request(tr(
                            ja,
                            "Start playback in the desktop player to listen first.",
                            "デスクトップ版で曲か動画を再生してから試聴してください。",
                        )));
                    }
                    if let Some(old) = studio.audition.take().filter(|p| p.id != id) {
                        self.eq_receipt(old.id, EqStatus::Restored);
                    }
                    self.inner.audio.set_eq(settings);
                    studio.audition = Some(Audition {
                        id: id.clone(),
                        media_id,
                        generation,
                        until: preview.then(|| Instant::now() + Duration::from_secs(PREVIEW_SECS)),
                    });
                    return Ok(self.eq_receipt(
                        id,
                        if preview {
                            EqStatus::Preview
                        } else {
                            EqStatus::Track
                        },
                    ));
                }
                self.persist_eq(settings.clone(), SaveMode::Required)?;
                studio.offers.remove(index);
                studio.audition.take_if(|a| a.id == id);
                studio.reset(self);
                studio.undo = Some(Undo {
                    id: id.clone(),
                    before: current,
                    after: settings,
                });
                Ok(self.eq_receipt(id, EqStatus::Saved))
            }
        }
    }

    pub(in crate::backend) fn manual_eq(
        &self,
        eq: EqSettings,
    ) -> BackendResult<rytm_core::PlaybackSnapshot> {
        let mut studio = self.inner.eq_studio.lock();
        let snapshot = self.persist_eq(eq, SaveMode::Manual(&mut studio.warned_unsaved))?;
        studio.reset(self);
        Ok(snapshot)
    }

    fn persist_eq(
        &self,
        mut eq: EqSettings,
        mode: SaveMode<'_>,
    ) -> BackendResult<rytm_core::PlaybackSnapshot> {
        eq.crossfade_secs = sanitize_crossfade(eq.crossfade_secs);
        let mut warning = None;
        {
            let mut cfg = self.inner.config.write();
            let mut next = cfg.clone();
            next.eq = eq;
            rytm_core::config::sanitize_config_floats(&mut next);
            let saved = self.inner.config_manager.save(&next);
            match mode {
                SaveMode::Required => saved.map_err(|e| {
                    BackendError::internal(format!("Could not save EQ settings ({e})"))
                })?,
                SaveMode::Manual(warned) => {
                    if saved.is_err() && !*warned {
                        warning = Some(tr(
                            Locale::resolve(&next.locale) == Locale::Ja,
                            "EQ applied for this session. Could not save settings.",
                            "EQを今回の再生に反映しました。設定ファイルには保存できませんでした。",
                        ));
                    }
                    *warned = saved.is_err();
                }
            }
            if cfg.eq != next.eq {
                let mut baselines = self.inner.stale_eq_baselines.lock();
                if !baselines.contains(&cfg.eq) {
                    if baselines.len() >= 16 {
                        baselines.remove(0);
                    }
                    baselines.push(cfg.eq.clone());
                }
            }
            self.inner.eq_from_set_eq.store(true, Ordering::Release);
            eq = next.eq;
            cfg.eq = eq.clone();
        }
        self.inner.audio.set_eq(eq.clone());
        self.inner.player.write().apply_eq(eq);
        if let Some(message) = warning {
            self.emit_ws(WsEvent::Toast {
                level: "warning".into(),
                message: message.into(),
            });
        }
        let snap = self.current_snapshot();
        if self.should_use_native_audio() {
            self.emit_ws(WsEvent::SignalPath(self.inner.audio.signal_path()));
        }
        self.emit_ws(WsEvent::State(snap.clone()));
        Ok(snap)
    }
}
