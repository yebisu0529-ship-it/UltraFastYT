use std::collections::{HashMap, HashSet};

use rytm_core::{PlaybackStatus, VideoItem};

pub(super) const SHELF_GAP: f32 = 12.0;
pub(super) const SHELF_LIMIT: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Saved,
    Playing,
    Paused,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Entry<'a> {
    pub video: &'a VideoItem,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub kind: Kind,
}

/// Choosing the player's video again only returns to it while it is live;
/// a stopped or failed one starts over.
pub(super) fn live_kind(status: &PlaybackStatus) -> Option<Kind> {
    match status {
        PlaybackStatus::Playing | PlaybackStatus::Loading => Some(Kind::Playing),
        PlaybackStatus::Paused => Some(Kind::Paused),
        PlaybackStatus::Stopped | PlaybackStatus::Error(_) => None,
    }
}

pub(super) fn entries<'a>(
    live: Option<Entry<'a>>,
    saved: &'a [(VideoItem, u64)],
    progress: &HashMap<String, (u64, u64)>,
    hide_shorts: bool,
) -> Vec<Entry<'a>> {
    let mut seen = HashSet::new();
    live.into_iter()
        .chain(saved.iter().map(|(video, position_ms)| {
            Entry {
                video,
                position_ms: *position_ms,
                duration_ms: progress
                    .get(&video.id)
                    .map_or(video.duration_ms, |(_, duration)| {
                        video.duration_ms.max(*duration)
                    }),
                kind: Kind::Saved,
            }
        }))
        .filter(|entry| !(hide_shorts && entry.video.is_short))
        .filter(|entry| {
            entry.kind != Kind::Saved
                || (entry.position_ms > 0
                    && (entry.duration_ms == 0 || entry.position_ms < entry.duration_ms))
        })
        .filter(|entry| seen.insert(entry.video.id.as_str()))
        .take(SHELF_LIMIT)
        .collect()
}

/// Older resume points were saved without a title. They are shown only when
/// another list already describes the same video.
pub(super) fn with_details<'a>(
    saved: Vec<(VideoItem, u64)>,
    mut listed: impl FnMut(&str) -> Option<&'a VideoItem>,
) -> Vec<(VideoItem, u64)> {
    saved
        .into_iter()
        .filter_map(|(video, position)| {
            let title = video.title.trim();
            if !title.is_empty() && title != video.id {
                return Some((video, position));
            }
            let mut known = listed(&video.id)?.clone();
            known.duration_ms = known.duration_ms.max(video.duration_ms);
            Some((known, position))
        })
        .collect()
}

/// Cards in one collapsed shelf row, and the width that lets them fill it.
pub(super) fn shelf_columns(available: f32) -> (usize, f32) {
    let columns = ((available + SHELF_GAP) / (280.0 + SHELF_GAP))
        .floor()
        .max(1.0);
    let width = ((available - SHELF_GAP * (columns - 1.0)) / columns).floor();
    (columns as usize, width)
}

pub(super) fn time_hint(entry: &Entry<'_>, ja: bool) -> Option<String> {
    if entry.duration_ms > entry.position_ms {
        let left = super::time(entry.duration_ms - entry.position_ms);
        return Some(if ja {
            format!("残り {left}")
        } else {
            format!("{left} left")
        });
    }
    (entry.kind == Kind::Saved && entry.duration_ms == 0 && entry.position_ms > 0).then(|| {
        let at = super::time(entry.position_ms);
        if ja {
            format!("{at} から")
        } else {
            format!("from {at}")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, duration_ms: u64) -> VideoItem {
        VideoItem {
            id: id.into(),
            title: format!("Title {id}"),
            channel: "Channel".into(),
            channel_id: None,
            channel_avatar: None,
            duration_ms,
            view_count_text: None,
            published_text: None,
            thumbnail_url: format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"),
            description: None,
            is_short: false,
            chapters: Vec::new(),
        }
    }

    fn ids<'a>(entries: &[Entry<'a>]) -> Vec<(&'a str, Kind)> {
        entries
            .iter()
            .map(|entry| (entry.video.id.as_str(), entry.kind))
            .collect()
    }

    #[test]
    fn only_a_live_video_is_rejoined_when_chosen_again() {
        assert_eq!(live_kind(&PlaybackStatus::Playing), Some(Kind::Playing));
        assert_eq!(live_kind(&PlaybackStatus::Loading), Some(Kind::Playing));
        assert_eq!(live_kind(&PlaybackStatus::Paused), Some(Kind::Paused));
        assert_eq!(live_kind(&PlaybackStatus::Stopped), None);
        assert_eq!(live_kind(&PlaybackStatus::Error("gone".into())), None);
    }

    #[test]
    fn the_live_video_leads_and_its_saved_copy_is_dropped() {
        let playing = video("a", 600_000);
        let saved = vec![
            (video("b", 300_000), 60_000),
            (video("a", 600_000), 120_000),
            (video("b", 300_000), 90_000),
            (video("c", 400_000), 10_000),
        ];
        let live = Entry {
            video: &playing,
            position_ms: 200_000,
            duration_ms: 600_000,
            kind: Kind::Paused,
        };
        let shelf = entries(Some(live), &saved, &HashMap::new(), false);
        assert_eq!(
            ids(&shelf),
            [("a", Kind::Paused), ("b", Kind::Saved), ("c", Kind::Saved)]
        );
        assert_eq!(shelf[0].position_ms, 200_000);
        assert_eq!(shelf[1].position_ms, 60_000);
    }

    #[test]
    fn hidden_shorts_and_unresumable_points_stay_off_the_shelf() {
        let mut short = video("short", 50_000);
        short.is_short = true;
        let saved = vec![
            (short, 20_000),
            (video("done", 300_000), 300_000),
            (video("zero", 300_000), 0),
            (video("open", 0), 30_000),
            (video("half", 300_000), 150_000),
        ];
        let progress = HashMap::new();
        assert_eq!(
            ids(&entries(None, &saved, &progress, true)),
            [("open", Kind::Saved), ("half", Kind::Saved)]
        );
        assert_eq!(
            ids(&entries(None, &saved, &progress, false))[0],
            ("short", Kind::Saved)
        );
    }

    #[test]
    fn listed_progress_supplies_a_missing_length() {
        let saved = vec![(video("a", 0), 30_000)];
        let progress = HashMap::from([("a".to_owned(), (30_000, 90_000))]);
        let shelf = entries(None, &saved, &progress, false);
        assert_eq!(shelf[0].duration_ms, 90_000);
        assert_eq!(time_hint(&shelf[0], false).as_deref(), Some("1:00 left"));
    }

    #[test]
    fn the_shelf_keeps_its_most_recent_points_only() {
        let saved = (0..SHELF_LIMIT + 5)
            .map(|index| (video(&format!("v{index}"), 300_000), 60_000))
            .collect::<Vec<_>>();
        let shelf = entries(None, &saved, &HashMap::new(), false);
        assert_eq!(shelf.len(), SHELF_LIMIT);
        assert_eq!(shelf[0].video.id, "v0");
    }

    #[test]
    fn untitled_points_borrow_listed_details_or_are_left_out() {
        let listed = VideoItem {
            title: "Known video".into(),
            channel: "Somebody".into(),
            ..video("known", 0)
        };
        let untitled = |id: &str| VideoItem {
            title: id.into(),
            channel: String::new(),
            ..video(id, 240_000)
        };
        let saved = vec![
            (video("titled", 100_000), 10_000),
            (untitled("known"), 20_000),
            (untitled("unknown"), 30_000),
        ];
        let kept = with_details(saved, |id| (id == listed.id).then_some(&listed));
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].0.title, "Title titled");
        assert_eq!(kept[1].0.title, "Known video");
        assert_eq!(kept[1].0.channel, "Somebody");
        assert_eq!(kept[1].0.duration_ms, 240_000);
        assert_eq!(kept[1].1, 20_000);
    }

    #[test]
    fn the_shelf_fills_its_row_and_keeps_one_card_when_narrow() {
        assert_eq!(shelf_columns(894.0), (3, 290.0));
        assert_eq!(shelf_columns(1664.0), (5, 323.0));
        assert_eq!(shelf_columns(240.0), (1, 240.0));
    }

    #[test]
    fn time_hints_read_naturally_in_english_and_japanese() {
        let item = video("a", 0);
        let entry = |position_ms, duration_ms, kind| Entry {
            video: &item,
            position_ms,
            duration_ms,
            kind,
        };
        let left = entry(65_000, 819_000, Kind::Saved);
        assert_eq!(time_hint(&left, false).as_deref(), Some("12:34 left"));
        assert_eq!(time_hint(&left, true).as_deref(), Some("残り 12:34"));
        let unknown = entry(65_000, 0, Kind::Saved);
        assert_eq!(time_hint(&unknown, false).as_deref(), Some("from 1:05"));
        assert_eq!(time_hint(&unknown, true).as_deref(), Some("1:05 から"));
        assert_eq!(time_hint(&entry(65_000, 0, Kind::Playing), true), None);
        assert_eq!(
            time_hint(&entry(819_000, 819_000, Kind::Paused), false),
            None
        );
    }
}
