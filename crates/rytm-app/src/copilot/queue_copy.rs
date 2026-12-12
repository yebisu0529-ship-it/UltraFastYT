use super::{LiveBackend, mix, tr};
use rytm_core::{
    ApprovePlaylistProposalRequest, PlaylistProposalTarget, QueueCopySummary, Track, i18n::Locale,
};
use rytm_server::{BackendError, BackendResult};
use sha2::{Digest, Sha256};

const PREFIX: &str = "queue-copy:";

fn fingerprint(tracks: &[&Track]) -> String {
    let mut hash = Sha256::new();
    for track in tracks {
        hash.update((track.id.len() as u64).to_le_bytes());
        hash.update(track.id.as_bytes());
    }
    use std::fmt::Write;
    let mut id = String::with_capacity(64);
    for byte in hash.finalize() {
        write!(id, "{byte:02x}").expect("writing to String");
    }
    id
}

pub(super) fn preview(queue: &[Track]) -> (String, Option<QueueCopySummary>, Vec<Track>) {
    let tracks = mix::queue_unique(queue);
    let proposal_id = format!("{PREFIX}{}:{}", uuid::Uuid::new_v4(), fingerprint(&tracks));
    let duration_ms = tracks.iter().try_fold(0u64, |total, track| {
        if track.duration_ms == 0 {
            None
        } else {
            total.checked_add(track.duration_ms)
        }
    });
    let summary = QueueCopySummary {
        track_count: tracks.len(),
        duration_ms,
    };
    (
        proposal_id,
        Some(summary),
        tracks.into_iter().take(mix::MAX_TRACKS).cloned().collect(),
    )
}

impl LiveBackend {
    pub(in crate::backend) fn expand_queue_copy(
        &self,
        request: &mut ApprovePlaylistProposalRequest,
    ) -> BackendResult<()> {
        let Some(id) = request
            .proposal_id
            .as_deref()
            .and_then(|id| id.strip_prefix(PREFIX))
        else {
            return Ok(());
        };
        let ja = Locale::resolve(&self.inner.config.read().locale) == Locale::Ja;
        if request.start_playback || request.target != PlaylistProposalTarget::Local {
            return Err(BackendError::bad_request(tr(
                ja,
                "Save this copy to your device without replacing the queue.",
                "このコピーはキューを変更せず、端末に保存できます。",
            )));
        }
        let state = self.inner.player.read();
        let tracks = mix::queue_unique(&state.snapshot.queue.items);
        if !id
            .split_once(':')
            .is_some_and(|(_, key)| key == fingerprint(&tracks))
            || !tracks
                .iter()
                .take(mix::MAX_TRACKS)
                .map(|t| &t.id)
                .eq(request.tracks.iter().map(|t| &t.id))
        {
            return Err(BackendError::bad_request(tr(
                ja,
                "The queue changed. Create a fresh copy to review it before saving.",
                "キューが変わりました。もう一度「重複なしのキューを作る」を選んで内容を確認してください。",
            )));
        }
        request.tracks = tracks.into_iter().cloned().collect();
        Ok(())
    }
}
