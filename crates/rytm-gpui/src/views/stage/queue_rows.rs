//! Which line of the queue list shows what.
//!
//! The list holds the songs of the queue in order. Where the app's own additions start there is
//! one more line, and one at the end when similar music will follow. A search lists its hits
//! only. Positions in the list and indexes in the queue are therefore not the same numbers.

use std::rc::Rc;

use rytm_core::{MediaSource, QueueState, RepeatMode, Track};
use rytm_server::{BackendResult, RytmBackend};

use super::queue_filter;
use crate::state::PlaybackCommand;

/// A song's place in the queue as a row showed it. Once the queue has changed, the same index
/// may be another song, so the index never leaves here without the revision it was read at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QueuePlace {
    index: usize,
    revision: u64,
}

impl QueuePlace {
    pub(crate) fn new(queue: &QueueState, index: usize) -> Self {
        Self {
            index,
            revision: queue.revision,
        }
    }

    pub(crate) fn index(self) -> usize {
        self.index
    }

    /// The song in this place, or nothing once the queue has changed.
    pub(super) fn song(self, queue: &QueueState) -> Option<&Track> {
        queue
            .items
            .get(self.index)
            .filter(|_| queue.revision == self.revision)
    }

    /// Whether `queue` is the one of this place after exactly one change.
    pub(super) fn is_one_change_before(self, queue: &QueueState) -> bool {
        self.revision.wrapping_add(1) == queue.revision
    }

    pub(super) fn jump(self) -> PlaybackCommand {
        PlaybackCommand::JumpQueue(self.index, self.revision)
    }

    pub(super) async fn remove(self, backend: &dyn RytmBackend) -> BackendResult<QueueState> {
        backend
            .remove_queue_item_at(self.index, Some(self.revision))
            .await
    }

    pub(crate) async fn move_to(
        self,
        index: usize,
        backend: &dyn RytmBackend,
    ) -> BackendResult<QueueState> {
        backend
            .reorder_queue_at(self.index, index, Some(self.revision))
            .await
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Line {
    /// The song at this index of the queue.
    Song(usize),
    /// The songs below were added by the app.
    RadioStart,
    /// Similar music follows once the songs above run out.
    RadioAhead,
}

#[derive(Clone)]
pub(super) struct QueueRows {
    songs: usize,
    hits: Option<Rc<[u32]>>,
    radio_from: Option<usize>,
    radio_ahead: bool,
}

impl QueueRows {
    pub(super) fn new(queue: &QueueState, hits: Option<Rc<[u32]>>) -> Self {
        let whole = hits.is_none();
        let radio_from = queue
            .radio_from
            .filter(|&from| whole && from < queue.items.len());
        Self {
            songs: queue.items.len(),
            hits,
            radio_from,
            radio_ahead: whole
                && radio_from.is_none()
                && queue.autoplay_radio
                && queue.repeat == RepeatMode::Off
                // YouTube Music knows nothing similar to a file on this device.
                && queue
                    .items
                    .last()
                    .is_some_and(|last| last.source != MediaSource::Local),
        }
    }

    pub(super) fn len(&self) -> usize {
        let songs = self.hits.as_ref().map_or(self.songs, |hits| hits.len());
        songs + usize::from(self.radio_from.is_some()) + usize::from(self.radio_ahead)
    }

    pub(super) fn line_at(&self, position: usize) -> Option<Line> {
        if let Some(hits) = &self.hits {
            return hits.get(position).map(|&index| Line::Song(index as usize));
        }
        match self.radio_from {
            Some(from) if position == from => Some(Line::RadioStart),
            Some(from) if position > from => {
                (position <= self.songs).then(|| Line::Song(position - 1))
            }
            _ if position < self.songs => Some(Line::Song(position)),
            _ => (self.radio_ahead && position == self.songs).then_some(Line::RadioAhead),
        }
    }

    /// Where the song at queue index `index` is listed. `None` when a search leaves it out.
    pub(super) fn position_of(&self, index: usize) -> Option<usize> {
        let position = queue_filter::position_of(self.hits.as_deref(), index)?;
        Some(position + usize::from(self.radio_from.is_some_and(|from| index >= from)))
    }
}

#[cfg(test)]
mod tests {
    use rytm_server::EnqueueRequest;

    use super::*;
    use crate::state::tests::test_store;

    #[test]
    fn a_row_drawn_before_the_queue_changed_never_touches_another_song() {
        let (runtime, store) = test_store();
        let backend = store.server_state.backend.clone();
        let ids = |queue: &QueueState| -> Vec<String> {
            queue.items.iter().map(|track| track.id.clone()).collect()
        };
        runtime.block_on(async {
            let request = EnqueueRequest {
                tracks: queue(4, None).items,
                play_now: Some(true),
                ..Default::default()
            };
            let drawn = backend.enqueue(request).await.unwrap();
            let now = backend.remove_queue_item(1).await.unwrap();
            assert_eq!(ids(&now), ["s0", "s2", "s3"]);

            // On screen the third row is still "s2". By now it is "s3".
            let row = QueuePlace::new(&drawn, 2);
            let _ = row.remove(&*backend).await;
            let _ = row.move_to(0, &*backend).await;
            let _ = row.jump().execute(&*backend).await;
            let after = backend.get_queue().await.unwrap();
            assert_eq!((ids(&after), after.current_index), (ids(&now), Some(0)));
            assert_eq!(row.song(&now), None);
            assert_eq!(row.song(&drawn).map(|track| track.id.as_str()), Some("s2"));

            let row = QueuePlace::new(&now, 1);
            let after = row.remove(&*backend).await.unwrap();
            assert_eq!(ids(&after), ["s0", "s3"]);
            assert!(row.is_one_change_before(&after));
        });
    }

    fn queue(songs: usize, radio_from: Option<usize>) -> QueueState {
        QueueState {
            items: (0..songs)
                .map(|index| Track {
                    id: format!("s{index}"),
                    ..Default::default()
                })
                .collect(),
            current_index: (songs > 0).then_some(0),
            radio_from,
            autoplay_radio: true,
            ..Default::default()
        }
    }

    fn lines(rows: &QueueRows) -> Vec<Line> {
        (0..rows.len())
            .map(|position| rows.line_at(position).expect("every line shows something"))
            .collect()
    }

    #[test]
    fn a_line_marks_where_the_app_took_over_whatever_order_the_songs_play_in() {
        use Line::{RadioStart, Song};
        for shuffle in [false, true] {
            let queue = QueueState {
                shuffle,
                current_index: Some(3),
                ..queue(4, Some(2))
            };
            let rows = QueueRows::new(&queue, None);
            assert_eq!(
                lines(&rows),
                [Song(0), Song(1), RadioStart, Song(2), Song(3)],
                "shuffle {shuffle}"
            );
        }
    }

    #[test]
    fn every_song_is_found_at_the_line_that_shows_it() {
        for radio_from in [None, Some(0), Some(2), Some(4)] {
            let rows = QueueRows::new(&queue(5, radio_from), None);
            for index in 0..5 {
                let position = rows.position_of(index).unwrap();
                assert_eq!(
                    rows.line_at(position),
                    Some(Line::Song(index)),
                    "{radio_from:?}"
                );
            }
        }
    }

    #[test]
    fn a_queue_without_additions_says_that_music_follows_only_when_it_will() {
        use Line::{RadioAhead, Song};
        let one = queue(1, None);
        assert_eq!(lines(&QueueRows::new(&one, None)), [Song(0), RadioAhead]);
        for silent in [
            QueueState {
                autoplay_radio: false,
                ..one.clone()
            },
            QueueState {
                repeat: RepeatMode::All,
                ..one.clone()
            },
            QueueState {
                repeat: RepeatMode::One,
                ..one.clone()
            },
            QueueState {
                items: vec![Track {
                    source: MediaSource::Local,
                    ..Default::default()
                }],
                ..one
            },
        ] {
            assert_eq!(lines(&QueueRows::new(&silent, None)), [Song(0)]);
        }
        assert_eq!(QueueRows::new(&queue(0, None), None).len(), 0);
    }

    #[test]
    fn a_start_beyond_the_queue_is_no_start() {
        let rows = QueueRows::new(&queue(2, Some(2)), None);
        assert_eq!(
            lines(&rows),
            [Line::Song(0), Line::Song(1), Line::RadioAhead]
        );
    }

    #[test]
    fn a_search_lists_its_hits_and_nothing_else() {
        let hits: Rc<[u32]> = [1, 3].into();
        let rows = QueueRows::new(&queue(4, Some(2)), Some(hits));
        assert_eq!(lines(&rows), [Line::Song(1), Line::Song(3)]);
        assert_eq!(rows.position_of(3), Some(1));
        assert_eq!(rows.position_of(2), None);
    }
}
