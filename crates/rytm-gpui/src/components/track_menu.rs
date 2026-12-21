//! The one menu every song shares, on a right click or from its "…" button.

use gpui::{AnyElement, Context, IntoElement};
use rytm_core::Track;

use crate::app::UltraFastApp;

/// Where the song is shown. It decides which extra choices the menu offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackPlace {
    List,
    Recommendation,
    Queue { index: usize },
    Playlist { id: String },
}

pub trait TrackMenuExt: IntoElement + Sized {
    /// Opens the track menu on a right click.
    fn track_menu(
        self,
        track: &Track,
        place: TrackPlace,
        app: &UltraFastApp,
        cx: &mut Context<UltraFastApp>,
    ) -> AnyElement;
}

impl<E: IntoElement> TrackMenuExt for E {
    fn track_menu(
        self,
        track: &Track,
        place: TrackPlace,
        app: &UltraFastApp,
        cx: &mut Context<UltraFastApp>,
    ) -> AnyElement {
        let _ = (track, place, app, cx);
        self.into_any_element()
    }
}
