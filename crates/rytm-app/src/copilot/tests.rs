use super::*;
use rytm_core::{
    AppAxis, ApprovePlaylistProposalRequest, DailyListenCount, EqSettings, ListeningStats, Track,
    config::ConfigManager,
    copilot::{EqOperation, EqRequest, EqStatus, PREVIEW_SECS, SAMPLES},
};
use rytm_server::ServerState;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn player(native: bool) -> (Fixture, LiveBackend) {
    let dir = std::env::temp_dir().join(format!("rytm-copilot-{}", uuid::Uuid::new_v4()));
    let backend = LiveBackend::new(
        ConfigManager::from_dir(&dir),
        dir.clone(),
        AppAxis::Music,
        !native,
    )
    .unwrap();
    {
        let mut config = backend.inner.config.write();
        config.audio_engine = "native".into();
        config.locale = "ja".into();
    }
    (Fixture(dir), backend)
}

fn track(id: &str, duration_ms: u64) -> Track {
    Track {
        id: id.into(),
        title: format!("Track {id}"),
        artist: "Field Notes".into(),
        album: Some("Moss".into()),
        duration_ms,
        ..Default::default()
    }
}

fn seed(backend: &LiveBackend) {
    let a = track("a", 90_000);
    let mut b = track("b", 150_000);
    let mut c = track("c", 360_000);
    c.artist = "Clouds".into();
    backend.inner.db.record_play(&a, 60_000).unwrap();
    backend.inner.db.toggle_like(&b).unwrap();
    b.is_liked = true;
    let mut state = backend.inner.player.write();
    state.replace_queue(vec![a, b.clone(), c, b], 0);
    state.set_status(PlaybackStatus::Playing);
    state.set_position(15_000);
}

fn ask(action: &str) -> ActionRequest {
    ActionRequest {
        action: action.into(),
        locale: Some("en".into()),
        publish: false,
        run_id: None,
        suggest_only: false,
    }
}

fn operate(id: &str, operation: EqOperation) -> EqRequest {
    EqRequest {
        id: id.into(),
        operation,
    }
}

#[tokio::test]
async fn copilot_state_scales_with_the_visible_window_not_the_entire_queue() {
    let (_dir, backend) = player(false);
    let tracks = (0..20_000)
        .map(|n| Track {
            local_path: Some(format!("D:/private/music/song-{n}.wav")),
            ..track(&n.to_string(), 150_000)
        })
        .collect();
    backend.inner.player.write().replace_queue(tracks, 18_234);
    let mut context = backend.copilot_snapshot().await.unwrap();
    crate::mcp::compact_player_context(&mut context);
    assert_eq!(context["current_track"]["id"], "18234");
    assert_eq!(context["prev_track_id"], "18233");
    assert_eq!(context["next_track_id"], "18235");
    assert_eq!(context["queue"]["current_index"], 18_234);
    assert_eq!(context["queue"]["total_items"], 20_000);
    assert_eq!(context["queue"]["first_visible_index"], 18_232);
    assert_eq!(context["queue"]["items"][2]["id"], "18234");
    assert_eq!(context["queue"]["items"].as_array().unwrap().len(), 12);
    let text = context.to_string();
    assert!(!text.contains("private") && !text.contains("local_path"));
    assert!(text.len() < 8192, "{}", text.len());
    assert_eq!(
        backend.inner.player.read().snapshot.queue.items.len(),
        20_000
    );
}

#[tokio::test]
async fn every_local_sample_has_a_working_route_and_ai_prompts_are_never_local_actions() {
    let (_dir, backend) = player(false);
    seed(&backend);
    let original = backend.current_snapshot();
    for loc in ["en", "ja"] {
        for sample in SAMPLES {
            backend.set_sleep_timer("off".into(), None).await.unwrap();
            backend.set_ab_loop(None, None, true).await.unwrap();
            let result = backend
                .ai_action(ActionRequest {
                    locale: Some(loc.into()),
                    ..ask(sample.id)
                })
                .await;
            if sample.prompt.is_some() || sample.id == "eq_balance" {
                assert!(
                    matches!(result, Err(BackendError::BadRequest(_))),
                    "{} {result:?}",
                    sample.id
                );
                continue;
            }
            let answer = result.unwrap_or_else(|e| panic!("{} {loc}: {e}", sample.id));
            assert_eq!(answer.action, sample.id);
            assert!(
                !answer.reply.trim().is_empty(),
                "empty reply for {}",
                sample.id
            );
            assert_eq!(answer.eq.is_some(), sample.group == Group::Sound);
            assert_eq!(answer.proposal.is_some(), sample.group == Group::Mix);
            if let Some(eq) = answer.eq {
                assert!(
                    eq.bands_db
                        .iter()
                        .all(|gain| gain.is_finite() && gain.abs() <= 3.)
                );
                assert!(!eq.native);
                assert!(eq.media_id.is_none());
                assert_eq!(eq.analyzed_ms, 0);
            }
            if let Some(proposal) = answer.proposal {
                assert_eq!(proposal.target, PlaylistProposalTarget::Local);
                assert_eq!(proposal.privacy, "private");
                assert!(!proposal.tracks.is_empty());
                assert!(
                    proposal
                        .tracks
                        .iter()
                        .all(|track| original.queue.items.contains(track))
                );
            }
        }
    }
    assert!(backend.ai_action(ask("delete")).await.is_err());
    let after = backend.current_snapshot();
    assert_eq!(after.queue.items, original.queue.items);
    assert_eq!(after.eq, original.eq);
    assert_eq!(backend.inner.audio.eq(), original.eq);
    assert!(backend.inner.db.list_playlists().unwrap().is_empty());
    assert!(backend.inner.ai_runs.lock().is_empty());
}

#[tokio::test]
async fn local_playlist_is_only_saved_when_approved_and_keeps_order() {
    let (_dir, backend) = player(false);
    seed(&backend);
    let proposed = backend
        .ai_action(ask("queue_unique"))
        .await
        .unwrap()
        .proposal
        .unwrap();
    assert!(backend.inner.db.list_playlists().unwrap().is_empty());
    let tracks = proposed.tracks.clone();
    assert_eq!(
        tracks.iter().map(|track| &*track.id).collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    let request: ApprovePlaylistProposalRequest =
        serde_json::from_value(serde_json::to_value(proposed).unwrap()).unwrap();
    let response = backend.ai_approve_playlist(request).await.unwrap();
    assert_eq!(response.track_count, 3);
    let playlists = backend.inner.db.list_playlists().unwrap();
    assert_eq!(playlists.len(), 1);
    assert_eq!(playlists[0].tracks, tracks);
    assert_eq!(backend.get_queue().await.unwrap().items.len(), 4);
}

#[tokio::test]
async fn queue_copy_saves_beyond_the_preview_without_losing_the_current_item_or_position() {
    let (_dir, backend) = player(false);
    let mut tracks = (0..120)
        .map(|i| track(&format!("q{i}"), 60_000))
        .collect::<Vec<_>>();
    let unique = tracks.clone();
    tracks.insert(0, tracks[0].clone());
    tracks.push(tracks[90].clone());
    {
        let mut state = backend.inner.player.write();
        state.replace_queue(tracks, 40);
        state.set_status(PlaybackStatus::Paused);
        state.set_position(12_345);
    }
    let draft = backend
        .ai_action(ask("queue_unique"))
        .await
        .unwrap()
        .proposal
        .unwrap();
    assert_eq!(draft.tracks.len(), 50);
    assert_eq!(draft.track_count(), 120);
    assert_eq!(draft.duration_label().as_deref(), Some("2:00:00"));
    let req: ApprovePlaylistProposalRequest =
        serde_json::from_value(serde_json::to_value(&draft).unwrap()).unwrap();
    for (start_playback, target) in [
        (true, PlaylistProposalTarget::Local),
        (false, PlaylistProposalTarget::YoutubeCloud),
    ] {
        assert!(
            backend
                .ai_approve_playlist(ApprovePlaylistProposalRequest {
                    start_playback,
                    target,
                    ..req.clone()
                })
                .await
                .is_err()
        );
    }
    let mut edited = req.clone();
    edited.tracks.pop();
    assert!(backend.ai_approve_playlist(edited).await.is_err());
    backend
        .inner
        .player
        .write()
        .snapshot
        .queue
        .items
        .swap(110, 111);
    assert!(backend.ai_approve_playlist(req.clone()).await.is_err());
    assert!(backend.inner.db.list_playlists().unwrap().is_empty());
    backend
        .inner
        .player
        .write()
        .snapshot
        .queue
        .items
        .swap(110, 111);
    backend.inner.player.write().set_position(25_000);
    let before = backend.inner.player.read().snapshot.clone();
    let result = backend.ai_approve_playlist(req).await.unwrap();
    assert!(!result.started_playback);
    assert_eq!(result.track_count, 120);
    assert_eq!(backend.inner.db.list_playlists().unwrap()[0].tracks, unique);
    assert_eq!(backend.inner.player.read().snapshot, before);
}

#[tokio::test]
async fn preview_and_approval_are_bound_to_offers_and_undo_respects_manual_changes() {
    let (dir, backend) = player(false);
    let original = EqSettings {
        pure_direct: true,
        enabled: false,
        bass_boost: 1.5,
        crossfade_secs: 2.5,
        loudness_norm: false,
        ..Default::default()
    };
    backend.set_eq(original.clone()).await.unwrap();
    let request = backend
        .ai_action(ask("eq_vocal"))
        .await
        .unwrap()
        .eq
        .unwrap();
    let id = &request.id;
    assert!(
        backend
            .ai_eq(operate("not-issued", EqOperation::Save))
            .await
            .is_err()
    );
    assert!(
        backend
            .ai_eq(operate(id, EqOperation::Preview))
            .await
            .is_err()
    );
    assert!(backend.ai_eq(operate(id, EqOperation::Undo)).await.is_err());
    assert_eq!(backend.inner.audio.eq(), original);
    assert_eq!(
        backend
            .ai_eq(operate(id, EqOperation::Save))
            .await
            .unwrap()
            .status,
        EqStatus::Saved
    );
    let applied = backend.current_snapshot().eq;
    assert_eq!(applied.bands_db, request.bands_db);
    assert!(
        applied.enabled
            && !applied.pure_direct
            && applied.true_peak_limiter
            && applied.auto_headroom
    );
    assert!(!applied.loudness_norm);
    assert_eq!(applied.crossfade_secs, 2.5);
    assert_eq!(applied.bass_boost, 0.);
    assert_eq!(ConfigManager::from_dir(&dir.0).load().unwrap().eq, applied);
    assert!(backend.ai_eq(operate(id, EqOperation::Save)).await.is_err());
    assert_eq!(
        backend
            .ai_eq(operate(id, EqOperation::Undo))
            .await
            .unwrap()
            .status,
        EqStatus::Undone
    );
    assert_eq!(ConfigManager::from_dir(&dir.0).load().unwrap().eq, original);
    assert_eq!(backend.inner.audio.eq(), original);
    assert!(backend.ai_eq(operate(id, EqOperation::Undo)).await.is_err());

    let id = backend
        .ai_action(ask("eq_night"))
        .await
        .unwrap()
        .eq
        .unwrap()
        .id;
    backend
        .ai_eq(operate(&id, EqOperation::Save))
        .await
        .unwrap();
    let manual = EqSettings {
        preset: "New".into(),
        bands_db: [0.25; 10],
        ..Default::default()
    };
    backend.set_eq(manual.clone()).await.unwrap();
    assert!(
        backend
            .ai_eq(operate(&id, EqOperation::Undo))
            .await
            .is_err()
    );
    assert_eq!(backend.current_snapshot().eq, manual);
}

#[tokio::test]
async fn manual_eq_stays_audible_on_read_only_storage_and_warns_once_per_outage() {
    let (dir, backend) = player(false);
    let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
    backend.attach_server_state(&state);
    let mut events = state.ws.subscribe();
    let path = dir.0.join("config.toml");
    std::fs::create_dir(&path).unwrap();
    let mut settings = backend.current_snapshot().eq;
    settings.enabled = true;
    for gain in [1.0, 1.5, 2.0] {
        settings.bands_db[2] = gain;
        let result = backend.set_eq(settings.clone()).await.unwrap();
        assert_eq!(result.eq, settings);
        assert_eq!(backend.inner.audio.eq(), settings);
        assert_eq!(backend.inner.config.read().eq, settings);
    }
    let warnings = std::iter::from_fn(|| events.try_recv().ok())
        .filter(|event| matches!(event, WsEvent::Toast{level,..} if level=="warning"))
        .count();
    assert_eq!(warnings, 1);
    std::fs::remove_dir(&path).unwrap();
    backend.set_eq(settings).await.unwrap();
    assert!(path.is_file());
}

#[tokio::test]
async fn failed_eq_persistence_is_atomic_and_retryable() {
    let (dir, backend) = player(false);
    let before = backend.current_snapshot().eq;
    let id = backend
        .ai_action(ask("eq_speech"))
        .await
        .unwrap()
        .eq
        .unwrap()
        .id;
    let path = dir.0.join("config.toml");
    assert!(!path.exists());
    std::fs::create_dir(&path).unwrap();
    assert!(
        backend
            .ai_eq(operate(&id, EqOperation::Save))
            .await
            .is_err()
    );
    assert_eq!(backend.inner.audio.eq(), before);
    assert_eq!(backend.current_snapshot().eq, before);
    assert_eq!(backend.inner.config.read().eq, before);
    std::fs::remove_dir(path).unwrap();
    assert_eq!(
        backend
            .ai_eq(operate(&id, EqOperation::Save))
            .await
            .unwrap()
            .status,
        EqStatus::Saved
    );
}

#[tokio::test]
async fn model_playback_requests_publish_choices_without_changing_the_player() {
    let (_dir, backend) = player(false);
    seed(&backend);
    let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
    backend.attach_server_state(&state);
    let mut events = state.ws.subscribe();
    let playback = || serde_json::to_value(&backend.inner.player.read().snapshot).unwrap();
    let before = playback();
    let mut ids = std::collections::HashSet::new();
    for item in SAMPLES
        .iter()
        .filter(|s| s.group == Group::Playback && s.prompt.is_none())
    {
        let answer = backend
            .ai_action(ActionRequest {
                publish: true,
                suggest_only: true,
                run_id: Some("question".into()),
                ..ask(item.id)
            })
            .await
            .unwrap();
        assert!(answer.reply.contains("has not changed"));
        let WsEvent::AiStep(step) = events.try_recv().unwrap() else {
            panic!("missing offer")
        };
        assert_eq!(step["run_id"], "question");
        assert_eq!(step["kind"], "playback_offer");
        assert_eq!(step["action"], item.id);
        assert!(ids.insert(step["id"].as_str().unwrap().to_owned()));
        assert!(!backend.compute_sleep_status().active);
        assert_eq!(playback(), before);
    }
    assert!(ids.len() >= 13);
    backend.ai_action(ask("sleep_25")).await.unwrap();
    assert!(backend.compute_sleep_status().active);
    backend.ai_action(ask("sleep_off")).await.unwrap();
}

#[tokio::test]
async fn only_registered_cards_are_published_and_old_offers_expire() {
    let (_dir, backend) = player(false);
    seed(&backend);
    let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
    backend.attach_server_state(&state);
    let mut events = state.ws.subscribe();
    let first = backend
        .ai_action(ask("eq_flat"))
        .await
        .unwrap()
        .eq
        .unwrap()
        .id;
    assert!(events.try_recv().is_err());
    for (action, kind) in [("eq_vocal", "eq_offer"), ("variety", "playlist_proposal")] {
        let result = backend
            .ai_action(ActionRequest {
                publish: true,
                ..ask(action)
            })
            .await
            .unwrap();
        let WsEvent::AiStep(card) = events.try_recv().unwrap() else {
            panic!("missing card")
        };
        assert_eq!(card["kind"], kind);
        assert_eq!(card, result.card().unwrap());
        assert!(events.try_recv().is_err());
    }
    for _ in 0..15 {
        backend.ai_action(ask("eq_soft")).await.unwrap();
    }
    let WsEvent::AiStep(expired) = events.try_recv().unwrap() else {
        panic!("missing expiration")
    };
    assert_eq!(expired["status"], "expired");
    assert_eq!(expired["id"], first);
    assert!(
        backend
            .ai_eq(operate(&first, EqOperation::Save))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn loops_are_trimmed_to_media_and_reject_conflicting_end_timers() {
    let (_dir, backend) = player(false);
    assert!(backend.ai_action(ask("sleep_end")).await.is_err());
    assert!(backend.ai_action(ask("loop_track")).await.is_err());
    seed(&backend);
    backend.ai_action(ask("loop_last_10")).await.unwrap();
    assert_eq!(backend.current_snapshot().ab_loop, Some((5_000, 15_000)));
    assert!(backend.ai_action(ask("sleep_end")).await.is_err());
    assert!(!backend.compute_sleep_status().active);
    backend.ai_action(ask("loop_off")).await.unwrap();
    backend.ai_action(ask("sleep_end")).await.unwrap();
    assert!(backend.ai_action(ask("loop_next_30")).await.is_err());
    assert!(backend.current_snapshot().ab_loop.is_none());
    backend.ai_action(ask("sleep_off")).await.unwrap();
    for (pos, id, expected) in [
        (85_000, "loop_next_15", Some((85_000, 90_000))),
        (89_001, "loop_next_30", None),
        (42, "loop_last_10", None),
        (3_000, "loop_last_10", Some((0, 3_000))),
        (88_000, "loop_track", Some((0, 90_000))),
    ] {
        backend.ai_action(ask("loop_off")).await.unwrap();
        backend.inner.player.write().set_position(pos);
        let res = backend.ai_action(ask(id)).await;
        assert_eq!(res.is_ok(), expected.is_some());
        assert_eq!(backend.current_snapshot().ab_loop, expected);
    }
}

#[tokio::test]
async fn sleep_timer_and_rate_change_only_the_intended_settings() {
    let (_dir, backend) = player(false);
    seed(&backend);
    backend
        .set_volume(Some(0.23), Some(true), None)
        .await
        .unwrap();
    for (action, multiplier) in [
        ("rate_fast", 1.25),
        ("rate_slow", 0.85),
        ("rate_normal", 1.),
    ] {
        backend.ai_action(ask(action)).await.unwrap();
        let snapshot = backend.current_snapshot();
        assert_eq!(snapshot.playback_rate, multiplier);
        assert_eq!(snapshot.volume, 0.23);
        assert!(snapshot.muted);
    }
    for minutes in [15, 25, 45] {
        backend
            .ai_action(ask(&format!("sleep_{minutes}")))
            .await
            .unwrap();
        let timer = backend.compute_sleep_status();
        assert!(timer.active);
        assert!(timer.remaining_ms.abs_diff(minutes * 60_000) < 1_000);
        backend.ai_action(ask("sleep_off")).await.unwrap();
        assert!(!backend.compute_sleep_status().active);
    }
}

#[tokio::test]
async fn insights_follow_shuffle_rate_and_missing_metadata_without_consuming_queue() {
    let (_dir, backend) = player(false);
    seed(&backend);
    backend.set_volume(None, None, Some(1.25)).await.unwrap();
    assert!(
        backend
            .ai_action(ask("queue_report"))
            .await
            .unwrap()
            .reply
            .contains("9:48")
    );
    backend.inner.player.write().enqueue(track("d", 0));
    let message = backend.ai_action(ask("queue_report")).await.unwrap().reply;
    assert!(
        message.contains("1 repeat\n") && message.contains("unknown length"),
        "{message}"
    );
    backend.inner.player.write().set_shuffle(true);
    let before = backend.inner.player.read().queue_tail().to_vec();
    let text = backend.ai_action(ask("up_next")).await.unwrap().reply;
    let state = backend.inner.player.read();
    assert_eq!(state.queue_tail(), before);
    assert_eq!(state.snapshot.position_ms, 15_000);
    for (line, index) in text.lines().zip(&before[1..]) {
        assert!(line.contains(&state.snapshot.queue.items[*index].title));
    }
    assert_eq!(text.lines().count(), before.len() - 1);
}

#[test]
fn weekly_report_uses_seven_calendar_days_including_silent_days_across_new_year() {
    let stats = ListeningStats {
        total_plays: 10,
        daily_counts: vec![
            DailyListenCount {
                date: "2025-12-31".into(),
                play_count: 3,
                total_ms: 78_000,
            },
            DailyListenCount {
                date: "2025-12-26".into(),
                play_count: 7,
                total_ms: 90_000,
            },
        ],
        ..Default::default()
    };
    let report = insights::stats_report(
        "listening_week",
        &stats,
        true,
        chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap(),
    );
    assert_eq!(report.lines().count(), 8);
    assert!(report.contains("12/31   3回 · 1:18"));
    assert!(report.contains("12/27") && !report.contains("12/26"));
    assert!(report.ends_with("01/02   —"));
}

fn write_ensemble(path: &std::path::Path) {
    crate::backend::tests::write_vocal_sine_wav(path, 18.);
    let mut wav = std::fs::read(path).unwrap();
    for (i, frame) in wav[44..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let phase = std::f32::consts::TAU * i as f32 / 48_000.;
        let source = i16::from_le_bytes([frame[0], frame[1]]) as f32;
        let chord = (250. * phase).sin() + (510. * phase).sin() + (4000. * phase).sin();
        let sample = ((source + chord * 1400.) as i16).to_le_bytes();
        frame[..2].copy_from_slice(&sample);
        frame[2..].copy_from_slice(&sample);
    }
    std::fs::write(path, wav).unwrap();
}

#[tokio::test]
async fn natural_music_eof_respects_loop_start_until_the_sleep_timer_takes_priority() {
    let (dir, backend) = player(true);
    let path = dir.0.join("loop.wav");
    write_ensemble(&path);
    backend.set_volume(None, Some(true), None).await.unwrap();
    let mut local = track("local:first", 18_000);
    local.local_path = Some(path.to_string_lossy().into_owned());
    local.source = rytm_core::MediaSource::Local;
    let last = Track {
        id: "local:last".into(),
        ..local.clone()
    };
    {
        let mut player = backend.inner.player.write();
        player.replace_queue(vec![local, last], 0);
        player.set_position(12_000);
        player.set_status(PlaybackStatus::Playing);
    }
    backend.ai_action(ask("loop_next_15")).await.unwrap();
    backend.handle_track_eof().await;
    let snap = backend.current_snapshot();
    assert_eq!(snap.queue.current_index, Some(0));
    assert_eq!(snap.ab_loop, Some((12_000, 18_000)));
    assert_eq!(snap.position_ms, 12_000);
    backend
        .inner
        .player
        .write()
        .set_status(PlaybackStatus::Playing);
    backend.ai_action(ask("loop_track")).await.unwrap();
    backend.inner.audio.stop();
    backend.handle_track_eof().await;
    assert_eq!(backend.current_snapshot().queue.current_index, Some(0));
    assert_eq!(backend.current_snapshot().position_ms, 0);
    backend
        .inner
        .player
        .write()
        .set_status(PlaybackStatus::Playing);
    backend.ai_action(ask("sleep_end")).await.unwrap();
    backend.inner.audio.stop();
    backend.handle_track_eof().await;
    assert_eq!(backend.current_snapshot().status, PlaybackStatus::Paused);
    assert_eq!(backend.current_snapshot().queue.current_index, Some(0));
    assert!(!backend.compute_sleep_status().active);
    backend.stop_playback();
}

#[tokio::test]
async fn decoded_track_advice_is_transient_undoable_and_bound_to_the_measured_song() {
    let (dir, backend) = player(true);
    let source = dir.0.join("Private test song.wav");
    write_ensemble(&source);
    backend.set_volume(None, Some(true), None).await.unwrap();
    assert!(backend.ai_action(ask("eq_balance")).await.is_err());
    backend
        .play_local_file(source.to_string_lossy().into_owned())
        .await
        .unwrap();
    let before = backend.current_snapshot().eq;
    let start = Instant::now();
    let mut tick = 0;
    let offer = loop {
        backend.ticker_step(tick).await;
        tick += 1;
        match backend.ai_action(ask("eq_balance")).await {
            Ok(result) => break result.eq.unwrap(),
            Err(e) => assert!(
                start.elapsed() < Duration::from_secs(12),
                "No usable measurement ({e})"
            ),
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    let id = &offer.id;
    assert!(offer.analyzed_ms >= 3000);
    assert!(offer.native && offer.dominant_band.is_some() && offer.media_id.is_some());
    assert!(
        offer
            .bands_db
            .iter()
            .all(|band| band.is_finite() && band.abs() <= 3.)
    );
    assert!(offer.bands_db.iter().any(|band| *band != 0.));
    assert_eq!(backend.inner.audio.eq(), before);
    assert_eq!(
        backend
            .ai_eq(operate(id, EqOperation::Preview))
            .await
            .unwrap()
            .status,
        EqStatus::Preview
    );
    assert_eq!(backend.inner.audio.eq().bands_db, offer.bands_db);
    let heard = backend.copilot_snapshot().await.unwrap();
    assert_eq!(heard["temporary_eq"], true);
    assert_eq!(heard["eq"]["bands_db"], serde_json::json!(offer.bands_db));
    let mut cfg = backend.get_config().await.unwrap();
    cfg.glass_mode = rytm_core::GlassMode::Dark;
    backend.update_config(cfg).await.unwrap();
    assert_eq!(backend.current_snapshot().eq, before);
    assert_eq!(ConfigManager::from_dir(&dir.0).load().unwrap().eq, before);
    assert_eq!(backend.inner.audio.eq().bands_db, offer.bands_db);
    backend.expire_eq_preview(Instant::now() + Duration::from_secs(PREVIEW_SECS + 1));
    assert_eq!(backend.inner.audio.eq(), before);
    let restored = backend.copilot_snapshot().await.unwrap();
    assert_eq!(restored["temporary_eq"], false);
    assert_eq!(
        restored["eq"]["bands_db"],
        serde_json::json!(before.bands_db)
    );
    backend
        .ai_eq(operate(id, EqOperation::Preview))
        .await
        .unwrap();
    assert_eq!(
        backend
            .ai_eq(operate(id, EqOperation::Restore))
            .await
            .unwrap()
            .status,
        EqStatus::Restored
    );
    assert_eq!(backend.inner.audio.eq(), before);
    let old_id = backend
        .ai_action(ask("eq_balance"))
        .await
        .unwrap()
        .eq
        .unwrap()
        .id;
    backend
        .ai_eq(operate(id, EqOperation::Preview))
        .await
        .unwrap();
    backend.ai_eq(operate(id, EqOperation::Save)).await.unwrap();
    backend.expire_eq_preview(Instant::now() + Duration::from_secs(PREVIEW_SECS + 1));
    assert_eq!(backend.inner.audio.eq().bands_db, offer.bands_db);
    assert!(!backend.inner.audio.eq().preset.contains("Private"));
    backend.ai_eq(operate(id, EqOperation::Undo)).await.unwrap();
    assert_eq!(backend.inner.audio.eq(), before);
    assert!(backend.current_snapshot().muted);
    backend
        .ai_eq(operate(&old_id, EqOperation::Preview))
        .await
        .unwrap();
    assert_eq!(
        backend
            .ai_eq(operate(&old_id, EqOperation::Track))
            .await
            .unwrap()
            .status,
        EqStatus::Track
    );
    let one_track = backend.inner.audio.eq();
    backend.expire_eq_preview(Instant::now() + Duration::from_secs(3600));
    assert_eq!(backend.inner.audio.eq(), one_track);
    assert_ne!(one_track, before);
    assert_eq!(backend.current_snapshot().eq, before);
    assert_eq!(ConfigManager::from_dir(&dir.0).load().unwrap().eq, before);
    let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
    backend.attach_server_state(&state);
    let mut events = state.ws.subscribe();
    let pending = backend
        .ai_action(ask("eq_balance"))
        .await
        .unwrap()
        .eq
        .unwrap();
    let preset = backend.ai_action(ask("eq_warm")).await.unwrap().eq.unwrap();
    backend.expire_eq_preview(Instant::now());
    assert!(events.try_recv().is_err());
    backend
        .inner
        .player
        .write()
        .replace_queue(vec![track("other", 200_000)], 0);
    backend.expire_eq_preview(Instant::now());
    assert_eq!(backend.inner.audio.eq(), before);
    for id in [&old_id, &pending.id] {
        let WsEvent::AiStep(step) = events.try_recv().unwrap() else {
            panic!("missing expiration for the previous track");
        };
        assert_eq!(step["id"], *id);
        assert_eq!(step["status"], "expired");
    }
    backend.expire_eq_preview(Instant::now());
    assert!(events.try_recv().is_err());
    assert!(
        backend
            .ai_eq(operate(&preset.id, EqOperation::Save))
            .await
            .is_ok()
    );
    assert!(
        backend
            .ai_eq(operate(&old_id, EqOperation::Save))
            .await
            .is_err()
    );
    assert!(
        backend
            .ai_eq(operate(&old_id, EqOperation::Preview))
            .await
            .is_err()
    );
    backend.stop_playback();
}

#[tokio::test]
async fn agent_round_trip_renders_each_card_once_and_never_sends_offer_handles_or_local_paths() {
    use axum::{Json, routing::post};
    use rytm_services::{AiProviderKind, AiProviderSettings};
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (_dir, backend) = player(false);
    seed(&backend);
    backend.inner.player.write().snapshot.queue.items[1].local_path =
        Some("private-path.wav".into());
    let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
    backend.attach_server_state(&state);
    let mut events = state.ws.subscribe();
    let calls = Arc::new(AtomicUsize::new(0));
    let router=rytm_server::build_router(state).route("/v1/chat/completions",post({
        let calls=calls.clone();
        move |Json(request):Json<Value>| {
            let calls=calls.clone();
            async move {
                assert_eq!(request["model"],"loopback-copilot");
                assert!(!request.to_string().contains("private-path"));
                assert!(request["tools"].as_array().unwrap().iter().any(|tool|tool["function"]["name"]=="copilot_action"));
                let expected=["eq_speech","queue_unique","sleep_25","timer_status"];
                let results:Vec<_>=request["messages"].as_array().unwrap().iter().filter(|m|m["role"]=="tool").collect();
                let turn=calls.fetch_add(1,Ordering::SeqCst);
                assert_eq!(results.len(),turn);
                for (i,result) in results.iter().enumerate(){
                    let content=result["content"].as_str().unwrap();
                    let data:Value=serde_json::from_str(content).unwrap();
                    assert_eq!(data["action"],expected[i],"{data}");
                    assert!(!content.contains("local_path")&&!content.contains("proposal_id")&&!content.contains("media_id"));
                    if i==0 {
                        assert!(data["eq"].get("id").is_none());
                        assert_eq!(data["eq"]["bands_db"].as_array().unwrap().len(),10);
                    }
                    if i==1 {
                        assert_eq!(data["proposal"]["track_count"],3);
                        assert!(data["proposal"].get("tracks").is_none());
                    }
                }
                let message=if let Some(action)=expected.get(turn) {
                    json!({"role":"assistant","content":null,"tool_calls":[{
                        "id":format!("call-{turn}"),"type":"function",
                        "function":{"name":"copilot_action","arguments":json!({"action":action}).to_string()}
                    }]})
                } else {json!({"role":"assistant","content":"候補を確認してください。"})};
                Json(json!({"choices":[{"message":message}]}))
            }
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    backend.set_local_endpoint(url.clone(), "test".into());
    *backend.inner.ai_settings.write() = AiProviderSettings {
        provider: AiProviderKind::CustomOpenAiCompatible,
        model: "loopback-copilot".into(),
        base_url: Some(format!("{url}/v1")),
        max_steps: 6,
        ..Default::default()
    };
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let before = backend.current_snapshot().eq;
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        backend.ai_run(
            "音質と選曲を提案して、25分で止めて".into(),
            Some("trial".into()),
            None,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 5);
    assert_eq!(result["reply"], "候補を確認してください。");
    let mut cards = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let WsEvent::AiStep(data) = event {
            assert_eq!(data["run_id"], "trial");
            if matches!(
                data["kind"].as_str(),
                Some("eq_offer" | "playlist_proposal" | "playback_offer")
            ) {
                cards.push(data);
            }
        }
    }
    assert_eq!(cards.len(), 3);
    assert_eq!(cards[0]["kind"], "eq_offer");
    assert_eq!(cards[1]["kind"], "playlist_proposal");
    assert_eq!(cards[2]["kind"], "playback_offer");
    assert_eq!(cards[2]["action"], "sleep_25");
    assert_eq!(backend.current_snapshot().eq, before);
    assert!(backend.inner.db.list_playlists().unwrap().is_empty());
    assert!(!backend.compute_sleep_status().active);
    server.abort();
}

#[tokio::test]
async fn every_guided_sample_reaches_the_configured_provider_via_cli_in_both_languages() {
    use crate::cli::{CliArgs, execute_subcommand_with_format};
    use axum::{Json, routing::post};
    use clap::Parser;
    use rytm_core::i18n::Locale;
    use rytm_services::{AiProviderKind, AiProviderSettings};
    use rytm_win::ipc::{InstanceInfo, write_instance_info};
    use serde_json::{Value, json};

    let (dir, backend) = player(false);
    seed(&backend);
    backend
        .inner
        .db
        .put_cached_lyrics(&rytm_core::LyricsBundle {
            track_id: crate::backend::lyrics_cache_key("a"),
            synced: false,
            source: "fixture".into(),
            plain: Some("Local fixture line".into()),
            lines: vec![],
        })
        .unwrap();
    let state = Arc::new(ServerState::new(Arc::new(backend.clone()), "test"));
    backend.attach_server_state(&state);
    let mut events = state.ws.subscribe();
    let router = rytm_server::build_router(state).route(
        "/v1/chat/completions",
        post(|Json(request):Json<Value>| async move {
            assert_eq!(request["model"], "loopback-copilot");
            let inputs: Vec<_> = request["messages"].as_array().unwrap().iter()
                .filter(|m|m["role"]=="user").collect();
            assert_eq!(inputs.len(),1);
            Json(json!({"choices":[{"message":{"role":"assistant","content":inputs[0]["content"]}}]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    write_instance_info(
        &dir.0,
        &InstanceInfo {
            port: addr.port(),
            token: "test".into(),
            pid: std::process::id(),
        },
    )
    .unwrap();
    backend.set_local_endpoint(format!("http://{addr}"), "test".into());
    *backend.inner.ai_settings.write() = AiProviderSettings {
        provider: AiProviderKind::CustomOpenAiCompatible,
        model: "loopback-copilot".into(),
        base_url: Some(format!("http://{addr}/v1")),
        ..Default::default()
    };
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let before = backend.inner.player.read().snapshot.clone();
    for locale in [Locale::Ja, Locale::En] {
        for item in SAMPLES {
            let Some(prompt) = item.localized(locale).prompt else {
                continue;
            };
            let command = CliArgs::try_parse_from([
                "rytm",
                "ai",
                "--sample",
                item.id,
                "--lang",
                locale.code(),
            ])
            .unwrap()
            .command
            .unwrap();
            let output = tokio::time::timeout(
                Duration::from_secs(4),
                execute_subcommand_with_format(&dir.0, &command, true),
            )
            .await
            .unwrap()
            .unwrap_or_else(|err| panic!("{}: {err}", item.id));
            let reply: Value = serde_json::from_str(&output).unwrap();
            let message = reply["reply"].as_str().unwrap();
            assert!(message.ends_with(prompt), "{}: {message}", item.id);
            let final_message = std::iter::from_fn(|| events.try_recv().ok())
                .find_map(|event| match event {
                    WsEvent::AiStep(step) if step["kind"] == "final" => Some(step),
                    _ => None,
                })
                .unwrap();
            assert_eq!(final_message["summary"], message, "{}", item.id);
            if item.id == "ask_lyrics" {
                assert!(message.contains("Local fixture line"));
                assert!(!message.contains("track_id") && !message.contains("Track a"));
                assert_eq!(reply["steps"][0]["tool_name"], "get_lyrics");
                assert!(
                    !reply["steps"][0]["detail"]
                        .to_string()
                        .contains("Local fixture line")
                );
            }
            if item.id == "ask_sound" || item.id == "ask_mixdown" {
                assert!(message.contains("bands_db") && !message.contains("Track a"));
            }
            if item.id == "ask_queue" {
                let evidence = message.strip_suffix(prompt).unwrap();
                assert!(
                    evidence.contains("重複1件") || evidence.contains("1 repeat"),
                    "{evidence}"
                );
                assert!(!message.contains("Track a"));
            }
        }
    }
    assert_eq!(backend.inner.player.read().snapshot, before);
    assert!(backend.inner.db.list_playlists().unwrap().is_empty());
    server.abort();
}
