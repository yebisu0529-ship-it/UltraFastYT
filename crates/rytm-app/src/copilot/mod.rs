mod insights;
mod mix;
mod queue_copy;
mod studio;
#[cfg(test)]
mod tests;

pub(super) use studio::Studio;

use super::{LiveBackend, map_db_err};
use chrono::Utc;
use rytm_core::{
    PlaybackSnapshot, PlaybackStatus, PlaylistProposal, PlaylistProposalTarget, WsEvent,
    copilot::{ActionReply, ActionRequest, Group, LocalizedSample, sample},
    i18n::Locale,
};
use rytm_server::{BackendError, BackendResult, RytmBackend};

fn tr<T>(ja: bool, en: T, jp: T) -> T {
    if ja { jp } else { en }
}

use rytm_core::copilot::duration_label as clock;

fn loop_bounds(action: &str, snap: &PlaybackSnapshot, ja: bool) -> BackendResult<(u64, u64)> {
    let duration = snap.duration_ms;
    if !matches!(
        snap.status,
        PlaybackStatus::Playing | PlaybackStatus::Paused
    ) || (snap.current_track.is_none() && snap.current_video.is_none())
        || duration == 0
    {
        return Err(BackendError::bad_request(tr(
            ja,
            "Play a track or video with a known length first.",
            "長さの分かる曲か動画を再生してから試してください。",
        )));
    }
    let here = snap.position_ms.min(duration);
    let (a, b) = match action {
        "loop_last_10" => (here.saturating_sub(10_000), here),
        "loop_next_15" => (here, here.saturating_add(15_000).min(duration)),
        "loop_next_30" => (here, here.saturating_add(30_000).min(duration)),
        "loop_track" => (0, duration),
        _ => return Err(BackendError::bad_request("Unknown loop")),
    };
    if b - a < 1_000 {
        return Err(BackendError::bad_request(tr(
            ja,
            "Choose a position with at least one second to loop.",
            "繰り返す区間が1秒以上になる位置で試してください。",
        )));
    }
    Ok((a, b))
}

impl LiveBackend {
    pub(super) fn copilot_readings(&self) -> serde_json::Value {
        use crate::mcp;
        use serde_json::json;

        let (mut data, axis) = {
            let player = self.inner.player.read();
            let snap = &player.snapshot;
            let queue = &snap.queue;
            let total = queue.items.len();
            let window = mcp::context_window(queue.current_index.unwrap_or_default(), total);
            let first = window.start;
            let prev = player.peek_prev_index();
            let next = player.peek_next_index();
            let track_id = |idx: Option<usize>| idx.and_then(|i| queue.items.get(i)).map(|t| &t.id);
            (
                json!({
                    "axis": snap.axis, "status": snap.status,
                    "current_track": snap.current_track, "current_video": snap.current_video,
                    "position_ms": snap.position_ms, "duration_ms": snap.duration_ms,
                    "playback_rate": snap.playback_rate, "ab_loop": snap.ab_loop,
                    "eq": snap.eq, "volume": snap.volume, "muted": snap.muted,
                    "codec_info": snap.codec_info, "temporary_eq": false,
                    "prev_queue_index": prev, "next_queue_index": next,
                    "prev_track_id": track_id(prev), "next_track_id": track_id(next),
                    "queue": {
                        "items": &queue.items[window], "total_items": total, "first_visible_index": first,
                        "shuffle": queue.shuffle, "repeat": queue.repeat, "current_index": queue.current_index,
                    }
                }),
                snap.axis,
            )
        };
        if self.is_native_playback_active(axis) {
            let studio = self.inner.eq_studio.lock();
            data["eq"] = json!(self.inner.audio.eq());
            data["temporary_eq"] = json!(studio.is_auditioning());
            drop(studio);
            data["audio_engine"] = json!("rust-cpal-symphonia");
            data["loudness"] = json!(self.inner.audio.loudness());
            let path = self.inner.audio.signal_path();
            let stages: Vec<_> = path.stages.iter().map(|s| json!({"name":s.name})).collect();
            data["signal_path"] = json!({"overall_tier":path.overall_tier,"stages":stages});
        } else {
            data["audio_engine"] = json!("browser-html5");
        }
        mcp::compact_player_context(&mut data);
        mcp::strip_local_paths(&mut data);
        data
    }

    pub(super) async fn run_local_action(
        &self,
        request: ActionRequest,
    ) -> BackendResult<ActionReply> {
        let locale = request
            .locale
            .as_deref()
            .and_then(Locale::from_code)
            .unwrap_or_else(|| Locale::resolve(&self.inner.config.read().locale));
        let ja = locale == Locale::Ja;
        let entry = sample(&request.action)
            .filter(|s| s.prompt.is_none())
            .ok_or_else(|| {
                BackendError::bad_request(tr(
                    ja,
                    "Unknown on-device action.",
                    "この端末内操作は利用できません。",
                ))
            })?
            .localized(locale);
        let mut answer = ActionReply {
            action: request.action,
            reply: String::new(),
            eq: None,
            proposal: None,
        };
        match entry.group {
            Group::Sound => {
                let (offer, explanation) = self.offer_eq(entry, ja)?;
                answer.eq = Some(offer);
                answer.reply = explanation;
            }
            Group::Mix => {
                let backend = self.clone();
                let proposal = tokio::task::spawn_blocking(move || backend.draft_mix(entry, ja))
                    .await
                    .map_err(|e| BackendError::internal(e.to_string()))??;
                let count = proposal.track_count();
                let duration = proposal
                    .duration_label()
                    .map(|label| format!(" · {label}"))
                    .unwrap_or_default();
                answer.reply = tr(
                    ja,
                    format!(
                        "{} · {count} tracks{duration}. Review before saving.",
                        proposal.name
                    ),
                    format!(
                        "{} · {count}曲{duration}。保存前に確認できます。",
                        proposal.name
                    ),
                );
                answer.proposal = Some(proposal);
            }
            Group::Insights => answer.reply = self.listening_insight(entry.id, ja)?,
            Group::Playback if request.suggest_only => {
                answer.reply = tr(
                    ja,
                    format!(
                        "Suggested “{}”. Playback has not changed. Select Apply in Copilot to run it.",
                        entry.title
                    ),
                    format!(
                        "「{}」を提案しました。まだ実行していません。Copilot で「適用」を選ぶと実行します。",
                        entry.title
                    ),
                );
                if request.publish {
                    self.emit_ws(WsEvent::AiStep(serde_json::json!({
                        "kind":"playback_offer", "action":entry.id, "title":entry.title,
                        "summary":answer.reply, "run_id":request.run_id,
                        "id":uuid::Uuid::new_v4().to_string()
                    })));
                }
                return Ok(answer);
            }
            Group::Playback => answer.reply = self.playback_action(entry.id, ja).await?,
            _ => return Err(BackendError::bad_request("Unsupported local action")),
        }
        if request.publish
            && let Some(mut card) = answer.card()
        {
            if let Some(id) = request.run_id {
                card["run_id"] = id.into();
            }
            self.emit_ws(WsEvent::AiStep(card));
        }
        Ok(answer)
    }

    fn draft_mix(&self, entry: LocalizedSample, ja: bool) -> BackendResult<PlaylistProposal> {
        let (proposal_id, queue_copy, tracks) = if entry.id == "queue_unique" {
            let player = self.inner.player.read();
            queue_copy::preview(&player.snapshot.queue.items)
        } else {
            let liked = self.inner.db.list_liked().map_err(map_db_err)?;
            let plays = self.inner.db.recent_plays(200).map_err(map_db_err)?;
            let history: Vec<_> = plays.into_iter().map(|play| play.track).collect();
            let (current, queue) = {
                let player = self.inner.player.read();
                let snap = &player.snapshot;
                let items = if entry.id == "rediscover" {
                    vec![]
                } else {
                    snap.queue.items.clone()
                };
                (snap.current_track.clone(), items)
            };
            (
                format!("prop-{}", uuid::Uuid::new_v4()),
                None,
                mix::plan(entry.id, current.as_ref(), &queue, &liked, &history),
            )
        };
        if tracks.is_empty() {
            let message = match entry.id {
                "queue_unique" => tr(
                    ja,
                    "Add tracks to your queue first.",
                    "先にキューに曲を追加してください。",
                ),
                "rediscover" => tr(
                    ja,
                    "No other favorites yet. Like a few more tracks to get started.",
                    "今の曲以外に高評価の曲がありません。好きな曲をもう少し追加してください。",
                ),
                "artist_mix" => tr(
                    ja,
                    "No other tracks by this artist in your queue, likes or recent history. Try another artist.",
                    "同じアーティストの別の曲がキュー、高評価、最近の履歴に見つかりませんでした。",
                ),
                "album_mix" => tr(
                    ja,
                    "No other tracks from this album on hand. Try a track from a different album.",
                    "同じアルバムの別の曲が見つかりませんでした。ほかのアルバムの曲で試してください。",
                ),
                _ => tr(
                    ja,
                    "No matches in your queue, likes or recent history. Try a different mix.",
                    "キュー、高評価、最近の履歴に合う曲がありません。別の選曲を試してください。",
                ),
            };
            return Err(BackendError::bad_request(message));
        }
        let context = match entry.id {
            "artist_mix" => Some(tracks[0].artist.as_str()),
            "album_mix" => tracks[0].album.as_deref(),
            _ => None,
        };
        let name = context.filter(|s| !s.trim().is_empty()).map_or_else(
            || entry.title.to_owned(),
            |name| format!("{} · {name}", entry.title),
        );
        Ok(PlaylistProposal {
            proposal_id,
            queue_copy,
            name,
            description: None,
            target: PlaylistProposalTarget::Local,
            privacy: "private".into(),
            tracks,
            unresolved_queries: vec![],
            rationale: Some(entry.detail.to_owned()),
            created_at_ms: Utc::now().timestamp_millis().max(0) as u64,
        })
    }

    async fn playback_action(&self, id: &str, ja: bool) -> BackendResult<String> {
        match id {
            "sleep_end" => {
                {
                    let player = self.inner.player.read();
                    let snap = &player.snapshot;
                    if !matches!(
                        snap.status,
                        PlaybackStatus::Playing | PlaybackStatus::Paused
                    ) || snap.duration_ms == 0
                    {
                        return Err(BackendError::bad_request(tr(
                            ja,
                            "Play a track or video with a known length first.",
                            "長さの分かる曲か動画を再生してから試してください。",
                        )));
                    }
                    if snap
                        .ab_loop
                        .is_some_and(|(a, b)| a != 0 || b != snap.duration_ms)
                    {
                        return Err(BackendError::bad_request(tr(
                            ja,
                            "End the section loop before setting this timer.",
                            "区間リピートを解除してからタイマーを設定してください。",
                        )));
                    }
                }
                self.set_sleep_timer("end_of_track".into(), None).await?;
                Ok(tr(
                    ja,
                    "Playback will stop at the end of this track or video.",
                    "今の曲や動画が終わると再生を停止します。",
                )
                .into())
            }
            "sleep_off" => {
                self.set_sleep_timer("off".into(), None).await?;
                Ok(tr(
                    ja,
                    "Sleep timer is off.",
                    "スリープタイマーを解除しました。",
                )
                .into())
            }
            "sleep_15" | "sleep_25" | "sleep_45" => {
                let minutes = match id {
                    "sleep_15" => 15,
                    "sleep_25" => 25,
                    _ => 45,
                };
                self.set_sleep_timer("minutes".into(), Some(minutes))
                    .await?;
                Ok(tr(
                    ja,
                    format!("Playback will stop in {minutes} minutes."),
                    format!("{minutes}分後に再生を停止します。"),
                ))
            }
            "rate_slow" | "rate_normal" | "rate_fast" => {
                let rate = match id {
                    "rate_slow" => 0.85,
                    "rate_fast" => 1.25,
                    _ => 1.0,
                };
                let actual = self.set_volume(None, None, Some(rate)).await?.playback_rate;
                Ok(tr(
                    ja,
                    format!("Playback speed is now {actual}×."),
                    format!("再生速度を{actual}倍にしました。"),
                ))
            }
            "loop_off" => {
                self.set_ab_loop(None, None, true).await?;
                Ok(tr(ja, "Section loop is off.", "区間リピートを解除しました。").into())
            }
            _ => {
                let (a, b) = {
                    let mut player = self.inner.player.write();
                    let bounds = loop_bounds(id, &player.snapshot, ja)?;
                    if id != "loop_track"
                        && matches!(
                            self.inner.sleep_timer.lock().mode,
                            super::SleepTimerMode::EndOfTrack
                        )
                    {
                        return Err(BackendError::bad_request(tr(
                            ja,
                            "Cancel the end-of-track timer before looping a section.",
                            "曲末で停止するタイマーを解除してから区間を指定してください。",
                        )));
                    }
                    player.set_ab_loop(Some(bounds));
                    bounds
                };
                self.invalidate_gapless_standby();
                self.emit_ws(WsEvent::State(self.current_snapshot()));
                let range = format!("{} – {}", clock(a), clock(b));
                Ok(tr(
                    ja,
                    format!("Looping {range}."),
                    format!("{range} を繰り返します。"),
                ))
            }
        }
    }
}
