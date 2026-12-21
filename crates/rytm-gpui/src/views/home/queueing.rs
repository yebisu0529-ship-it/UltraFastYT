//! Putting a song in the queue without starting it, and saying where it went.
//!
//! "Play next" and "add to end" differ only in where the song lands. Each control names its
//! place before it is used, and the confirmation names the place the player really gave the
//! song.

use rytm_core::{QueueState, Track};
use rytm_server::{BackendResult, EnqueueRequest, RytmBackend};

use crate::{
    i18n::{Locale, tr_pair},
    icons::IconName,
    state::AppStore,
};

/// A confirmation shows this much of a title. The song's own row shows the rest.
const TITLE_CHARS: usize = 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::views) enum QueueAction {
    /// Right after the song that is playing.
    PlayNext,
    /// Behind everything already waiting.
    AddToEnd,
}

impl QueueAction {
    pub(in crate::views) fn label(self, locale: Locale) -> &'static str {
        match self {
            Self::PlayNext => tr_pair(locale, "Play next", "次に再生"),
            Self::AddToEnd => tr_pair(locale, "Add to end of queue", "キューの末尾に追加"),
        }
    }

    pub(in crate::views) fn glyph(self) -> IconName {
        match self {
            Self::PlayNext => IconName::CornerDownRight,
            Self::AddToEnd => IconName::ListPlus,
        }
    }

    pub(super) async fn send(
        self,
        backend: &dyn RytmBackend,
        track: Track,
    ) -> BackendResult<QueueState> {
        match self {
            Self::PlayNext => backend.play_next(track).await,
            Self::AddToEnd => {
                backend
                    .enqueue(EnqueueRequest {
                        tracks: vec![track],
                        play_now: Some(false),
                        ..Default::default()
                    })
                    .await
            }
        }
    }
}

/// When a song just queued gets its turn, read from the queue the player answered with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    /// As soon as the current song ends.
    Next,
    /// After this many other songs.
    After(usize),
    /// Shuffle is on, so the queue does not show when.
    Shuffled,
}

impl Turn {
    fn of(action: QueueAction, queue: &QueueState) -> Self {
        if action == QueueAction::PlayNext {
            return Self::Next;
        }
        let first_waiting = queue.current_index.map_or(0, |current| current + 1);
        match queue.items.len().saturating_sub(first_waiting + 1) {
            0 => Self::Next,
            _ if queue.shuffle => Self::Shuffled,
            ahead => Self::After(ahead),
        }
    }
}

/// Takes the player's answer to a queue action: the queue has the song at once, and the
/// listener is told where it went.
pub(super) fn confirm(store: &mut AppStore, action: QueueAction, queue: QueueState, title: &str) {
    let message = confirmation(store.locale, action, Turn::of(action, &queue), title);
    store.playback.queue = queue;
    store.toast("success", message);
}

/// The outcome comes first, so a long title cannot push it out of the notification.
fn confirmation(locale: Locale, action: QueueAction, turn: Turn, title: &str) -> String {
    let outcome = match (locale, action, turn) {
        (Locale::En, QueueAction::PlayNext, _) => "Playing next".to_owned(),
        (Locale::Ja, QueueAction::PlayNext, _) => "次に再生します".to_owned(),
        (Locale::En, QueueAction::AddToEnd, Turn::Next) => {
            "Added to the end of the queue (plays next)".to_owned()
        }
        (Locale::Ja, QueueAction::AddToEnd, Turn::Next) => {
            "キューの末尾に追加しました（次に再生）".to_owned()
        }
        (Locale::En, QueueAction::AddToEnd, Turn::After(1)) => {
            "Added to the end of the queue (after 1 song)".to_owned()
        }
        (Locale::En, QueueAction::AddToEnd, Turn::After(ahead)) => {
            format!("Added to the end of the queue (after {ahead} songs)")
        }
        (Locale::Ja, QueueAction::AddToEnd, Turn::After(ahead)) => {
            format!("キューの末尾に追加しました（{ahead}曲あとに再生）")
        }
        (Locale::En, QueueAction::AddToEnd, Turn::Shuffled) => {
            "Added to the queue (shuffle decides when it plays)".to_owned()
        }
        (Locale::Ja, QueueAction::AddToEnd, Turn::Shuffled) => {
            "キューに追加しました（順番はシャッフルで決まります）".to_owned()
        }
    };
    format!("{outcome}: {}", clip(title))
}

fn clip(title: &str) -> String {
    let title = title.trim();
    match title.char_indices().nth(TITLE_CHARS) {
        Some((end, _)) => format!("{}…", title[..end].trim_end()),
        None => title.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use tokio::runtime::Runtime;

    use super::*;
    use crate::views::recommendations::test_store;

    fn song(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Song {id}"),
            ..Default::default()
        }
    }

    fn start(runtime: &Runtime, store: &AppStore, request: EnqueueRequest) {
        let job = store.spawn_backend(move |backend| async move { backend.enqueue(request).await });
        runtime.block_on(job).unwrap().unwrap();
    }

    /// What a click on a queue control does: ask the player, then take its answer.
    fn press(runtime: &Runtime, store: &mut AppStore, action: QueueAction, id: &str) -> String {
        let track = song(id);
        let title = track.title.clone();
        let job =
            store.spawn_backend(move |backend| async move { action.send(&*backend, track).await });
        let queue = runtime.block_on(job).unwrap().unwrap();
        confirm(store, action, queue, &title);
        let toast = store.toasts.back().unwrap();
        assert_eq!(toast.level, "success");
        toast.message.clone()
    }

    fn queued(store: &AppStore) -> Vec<&str> {
        let queue = &store.playback.queue;
        queue.items.iter().map(|track| track.id.as_str()).collect()
    }

    #[test]
    fn play_next_and_add_to_end_land_where_their_confirmations_say() {
        let (runtime, mut store) = test_store();
        store.locale = Locale::En;
        start(
            &runtime,
            &store,
            EnqueueRequest {
                tracks: vec![song("a"), song("b"), song("c")],
                play_now: Some(true),
                ..Default::default()
            },
        );

        let next = press(&runtime, &mut store, QueueAction::PlayNext, "n");
        assert_eq!(queued(&store), ["a", "n", "b", "c"]);
        assert_eq!(next, "Playing next: Song n");

        let end = press(&runtime, &mut store, QueueAction::AddToEnd, "z");
        assert_eq!(queued(&store), ["a", "n", "b", "c", "z"]);
        assert_eq!(end, "Added to the end of the queue (after 3 songs): Song z");

        store.locale = Locale::Ja;
        let end = press(&runtime, &mut store, QueueAction::AddToEnd, "y");
        assert_eq!(queued(&store), ["a", "n", "b", "c", "z", "y"]);
        assert_eq!(end, "キューの末尾に追加しました（4曲あとに再生）: Song y");
        let next = press(&runtime, &mut store, QueueAction::PlayNext, "m");
        assert_eq!(queued(&store), ["a", "m", "n", "b", "c", "z", "y"]);
        assert_eq!(next, "次に再生します: Song m");
    }

    #[test]
    fn the_end_of_a_queue_with_nothing_waiting_is_the_next_song() {
        let (runtime, mut store) = test_store();
        store.locale = Locale::En;
        let first = press(&runtime, &mut store, QueueAction::AddToEnd, "a");
        assert_eq!(queued(&store), ["a"]);
        assert!(first.contains("plays next"), "{first}");
        let second = press(&runtime, &mut store, QueueAction::AddToEnd, "b");
        assert!(second.contains("after 1 song)"), "{second}");

        let (runtime, mut store) = test_store();
        store.locale = Locale::En;
        start(
            &runtime,
            &store,
            EnqueueRequest {
                tracks: vec![song("a")],
                play_now: Some(true),
                ..Default::default()
            },
        );
        let only = press(&runtime, &mut store, QueueAction::AddToEnd, "b");
        assert_eq!(queued(&store), ["a", "b"]);
        assert!(only.contains("plays next"), "{only}");
    }

    #[test]
    fn shuffle_is_not_promised_a_position_it_will_not_keep() {
        let (runtime, mut store) = test_store();
        store.locale = Locale::En;
        start(
            &runtime,
            &store,
            EnqueueRequest {
                tracks: vec![song("a"), song("b"), song("c")],
                play_now: Some(true),
                shuffle: Some(true),
                ..Default::default()
            },
        );
        let end = press(&runtime, &mut store, QueueAction::AddToEnd, "z");
        assert!(store.playback.queue.shuffle);
        assert!(end.contains("shuffle") && !end.contains("after"), "{end}");
        let next = press(&runtime, &mut store, QueueAction::PlayNext, "n");
        assert_eq!(next, "Playing next: Song n");
    }

    #[test]
    fn a_long_title_never_pushes_the_outcome_out_of_the_notification() {
        let title = "  夜明けのプラットフォームで君を待つあいだに書いた長い長い手紙のつづき（Remastered 2026）";
        for locale in Locale::all() {
            for (action, turn) in [
                (QueueAction::PlayNext, Turn::Next),
                (QueueAction::AddToEnd, Turn::After(12)),
                (QueueAction::AddToEnd, Turn::Shuffled),
            ] {
                let message = confirmation(locale, action, turn, title);
                let (outcome, shown) = message.split_once(": ").expect("outcome, then title");
                assert!(!outcome.is_empty() && !outcome.contains('夜'), "{message}");
                assert!(shown.starts_with("夜明けのプラットフォーム"), "{message}");
                assert_eq!(shown.chars().count(), TITLE_CHARS + 1, "{message}");
                assert!(shown.ends_with('…'), "{message}");
            }
            assert_eq!(
                confirmation(locale, QueueAction::PlayNext, Turn::Next, " 夜に駆ける ")
                    .split_once(": ")
                    .map(|(_, shown)| shown),
                Some("夜に駆ける")
            );
            assert_ne!(
                QueueAction::PlayNext.label(locale),
                QueueAction::AddToEnd.label(locale)
            );
        }
    }
}
