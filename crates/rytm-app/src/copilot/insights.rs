use super::{LiveBackend, clock, map_db_err, tr};
use chrono::{Days, NaiveDate, Utc};
use rytm_core::{ListeningStats, PlaybackSnapshot, RepeatMode, state::PlayerEngineState};
use rytm_server::{BackendError, BackendResult};
use std::collections::HashSet;

pub(super) fn stats_report(id: &str, stats: &ListeningStats, ja: bool, today: NaiveDate) -> String {
    if stats.total_plays == 0 {
        return tr(
            ja,
            "Play a few tracks to start your listening history.",
            "曲を聴くと、ここに再生の記録がたまります。",
        )
        .into();
    }
    let plays = |n: u64| tr(ja, format!("{n} plays"), format!("{n}回"));
    match id {
        "top_artists" => stats
            .top_artists
            .iter()
            .take(5)
            .enumerate()
            .map(|(i, a)| format!("{}. {} · {}", i + 1, a.artist, plays(a.play_count)))
            .collect::<Vec<_>>()
            .join("\n"),
        "top_tracks" => stats
            .top_tracks
            .iter()
            .take(5)
            .enumerate()
            .map(|(i, t)| {
                format!(
                    "{}. {} · {} · {}",
                    i + 1,
                    t.track.title,
                    t.track.artist,
                    plays(t.play_count)
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "listening_week" => {
            let mut rows = vec![tr(ja, "Last 7 days · UTC", "直近7日間 · UTC").to_string()];
            for day in (0..7).rev() {
                let Some(date) = today.checked_sub_days(Days::new(day)) else {
                    continue;
                };
                let label = date.format("%m/%d");
                let date = date.to_string();
                let counts = stats.daily_counts.iter().find(|d| d.date == date);
                rows.push(match counts {
                    Some(d) => format!("{label}   {} · {}", plays(d.play_count), clock(d.total_ms)),
                    None => format!("{label}   —"),
                });
            }
            rows.join("\n")
        }
        _ => {
            let total = clock(stats.total_listen_ms);
            let days = stats.daily_counts.len();
            let n = plays(stats.total_plays);
            tr(
                ja,
                format!("{n} on this device · {total} listened across {days} days."),
                format!("この端末で{n}再生 · 合計 {total}\n再生の記録がある日数は{days}日です。"),
            )
        }
    }
}

fn queue_report(player: &PlayerEngineState, ja: bool) -> String {
    let snap = &player.snapshot;
    let queue = &snap.queue;
    if queue.items.is_empty() {
        return tr(ja, "Your music queue is empty.", "音楽のキューは空です。").into();
    }
    let playing = snap.current_track.is_some();
    let mut duration = 0_u64;
    let mut missing = 0;
    let mut seen = HashSet::new();
    let mut repeats = 0;
    for item in &queue.items {
        if !item.id.is_empty() && !seen.insert(&item.id) {
            repeats += 1;
        }
    }
    let tail = player.queue_tail();
    let pairs = tail
        .windows(2)
        .filter(|pair| {
            let (Some(a), Some(b)) = (queue.items.get(pair[0]), queue.items.get(pair[1])) else {
                return false;
            };
            match (a.artist_id.as_deref(), b.artist_id.as_deref()) {
                (Some(x), Some(y)) if !x.is_empty() && !y.is_empty() => x == y,
                _ => {
                    !a.artist.trim().is_empty()
                        && a.artist.trim().eq_ignore_ascii_case(b.artist.trim())
                }
            }
        })
        .count();
    for &index in tail {
        let Some(item) = queue.items.get(index) else {
            continue;
        };
        let current = playing && Some(index) == queue.current_index;
        let length = if current && snap.duration_ms > 0 {
            snap.duration_ms
        } else {
            item.duration_ms
        };
        if length == 0 {
            missing += 1;
        }
        duration = duration.saturating_add(if current {
            length.saturating_sub(snap.position_ms)
        } else {
            length
        });
    }
    let ratio = f64::from(rytm_core::state::clamp_playback_rate(snap.playback_rate));
    let left = clock((duration as f64 / ratio).round() as u64);
    let n = tail.len();
    let count = queue.items.len();
    let unit = |n| if n == 1 { "track" } else { "tracks" };
    let repeat_unit = if repeats == 1 { "repeat" } else { "repeats" };
    let mut msg = tr(
        ja,
        format!(
            "Music queue · {count} {}, {repeats} {repeat_unit}\nThis pass · {n} {}, about {left} left at {ratio:.2}×",
            unit(count),
            unit(n)
        ),
        format!(
            "音楽キュー · 全{count}曲、重複{repeats}件\nこの周回の残り{n}曲 · 約{left}（{ratio:.2}倍速）"
        ),
    );
    if n > 1 {
        msg.push_str(&tr(
            ja,
            format!("\nAdjacent pairs by the same artist: {pairs}."),
            format!("\nこの先で同じアーティストが続く箇所は{pairs}件です。"),
        ));
    }
    if missing > 0 {
        msg.push_str(&tr(
            ja,
            format!("\nExcludes {missing} tracks of unknown length."),
            format!("\n長さが不明な{missing}曲を時間から除いています。"),
        ));
    }
    if queue.repeat != RepeatMode::Off || snap.ab_loop.is_some() || queue.autoplay_radio {
        msg.push_str(tr(
            ja,
            "\nLoops and radio can extend playback.",
            "\nリピートやラジオで再生が続くことがあります。",
        ));
    }
    msg
}

fn upcoming(mut player: PlayerEngineState, ja: bool) -> String {
    if player.snapshot.ab_loop.is_some()
        || player.snapshot.queue.repeat == RepeatMode::One
            && player.snapshot.current_track.is_some()
    {
        return tr(
            ja,
            "The current selection is looping.",
            "今の曲や区間を繰り返しています。",
        )
        .into();
    }
    if player.snapshot.current_video.is_some() && player.snapshot.current_track.is_none() {
        return tr(
            ja,
            "The music queue is on hold while watching a video.",
            "動画の再生中は音楽キューが待機します。",
        )
        .into();
    }
    let mut lines = Vec::new();
    for _ in 0..player.queue_len().min(5) {
        let Some(index) = player.peek_next_index() else {
            break;
        };
        let track = &player.snapshot.queue.items[index];
        let duration = if track.duration_ms > 0 {
            clock(track.duration_ms)
        } else {
            "—".into()
        };
        lines.push(format!(
            "{}. {} · {} · {duration}",
            lines.len() + 1,
            track.title,
            track.artist
        ));
        player.next();
    }
    if lines.is_empty() {
        return tr(
            ja,
            "There are no more tracks in the current queue.",
            "今のキューに続きの曲はありません。",
        )
        .into();
    }
    lines.join("\n")
}

fn signal(snap: &PlaybackSnapshot, ja: bool) -> String {
    let level = if snap.muted {
        tr(ja, "Muted", "ミュート").into()
    } else {
        format!("{:.0}%", snap.volume * 100.)
    };
    let eq = if snap.eq.pure_direct {
        "Pure Direct"
    } else if snap.eq.enabled {
        &snap.eq.preset
    } else {
        tr(ja, "Off", "オフ")
    };
    let mut lines = vec![
        format!(
            "{} · {level}",
            snap.output_device
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&snap.audio_engine)
        ),
        format!("EQ · {eq}"),
    ];
    if !snap.codec_info.is_empty() {
        lines.push(snap.codec_info.clone());
    }
    if let Some(m) = snap.loudness.filter(|m| {
        m.short_term_lufs.is_finite() && m.true_peak_dbtp.is_finite() && m.short_term_lufs > -100.
    }) {
        lines.push(format!(
            "{}  {:.1} LUFS · {:.1} dBTP",
            tr(ja, "Short-term", "短時間"),
            m.short_term_lufs,
            m.true_peak_dbtp
        ));
    }
    lines.join("\n")
}

impl LiveBackend {
    pub(super) fn listening_insight(&self, id: &str, ja: bool) -> BackendResult<String> {
        match id {
            "queue_report" => Ok(queue_report(&self.inner.player.read(), ja)),
            "up_next" => {
                let copy = self.inner.player.read().clone();
                Ok(upcoming(copy, ja))
            }
            "top_artists" | "top_tracks" | "listening_report" | "listening_week" => {
                let stats = self.inner.db.listening_stats().map_err(map_db_err)?;
                Ok(stats_report(id, &stats, ja, Utc::now().date_naive()))
            }
            "signal_report" => {
                let mut snap = self.current_snapshot();
                if self.should_use_native_audio() {
                    snap.eq = self.inner.audio.eq();
                }
                Ok(signal(&snap, ja))
            }
            "timer_status" => {
                let status = self.compute_sleep_status();
                let timer = if !status.active {
                    tr(ja, "No sleep timer", "タイマーなし").to_owned()
                } else if status.mode == "end_of_track" {
                    tr(
                        ja,
                        "Stop after this track or video",
                        "曲や動画の終わりで停止",
                    )
                    .to_owned()
                } else {
                    format!(
                        "{} {}",
                        tr(ja, "Time to stop", "停止まで"),
                        clock(status.remaining_ms)
                    )
                };
                let looping = self.inner.player.read().snapshot.ab_loop.map_or_else(
                    || tr(ja, "No section loop", "区間リピートなし").to_owned(),
                    |(a, b)| {
                        format!(
                            "{} {} – {}",
                            tr(ja, "Loop", "区間リピート"),
                            clock(a),
                            clock(b)
                        )
                    },
                );
                Ok(format!("{timer}\n{looping}"))
            }
            _ => Err(BackendError::bad_request("Unknown listening insight")),
        }
    }
}
