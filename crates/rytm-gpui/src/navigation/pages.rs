//! What an artist or album page knows: first only what the clicked name or card said, then the
//! page itself.

use std::{collections::HashMap, rc::Rc};

use rytm_core::{
    AlbumCard, AlbumPage, ArtistCard, ArtistPage, CatalogCard, CatalogMore, MusicShelfPlaylist,
    Track,
};
use rytm_server::BackendError;

/// Something a page asked for.
pub(crate) enum Load<T> {
    Loading,
    Ready(Rc<T>),
    Failed(Failure),
}

impl<T> Clone for Load<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Loading => Self::Loading,
            Self::Ready(value) => Self::Ready(value.clone()),
            Self::Failed(failure) => Self::Failed(*failure),
        }
    }
}

impl<T> Load<T> {
    pub(crate) fn ready(&self) -> Option<&Rc<T>> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    pub(super) fn settle(result: Result<T, BackendError>) -> Self {
        match result {
            Ok(value) => Self::Ready(Rc::new(value)),
            Err(error) => {
                tracing::debug!(%error, "catalog page failed");
                Self::Failed(Failure::from(&error))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// YouTube Music has no such page.
    NotFound,
    /// It could not be asked, or its answer made no sense.
    Unavailable,
}

impl From<&BackendError> for Failure {
    fn from(error: &BackendError) -> Self {
        match error {
            BackendError::NotFound(_) => Self::NotFound,
            _ => Self::Unavailable,
        }
    }
}

/// Popular songs shown before the listener asks for more.
const FEW_SONGS: usize = 5;
/// Songs each press of もっと見る adds.
const MORE_SONGS: usize = 20;

#[derive(Clone)]
pub(crate) struct ArtistVisit {
    pub(super) request: u64,
    /// `id` is empty when only the name was known.
    pub(crate) known: ArtistCard,
    pub(crate) page: Load<ArtistPage>,
    songs_shown: usize,
    /// The whole list of popular songs, once the listener asks for more than the page has.
    pub(super) all_songs: Option<Load<Vec<Track>>>,
    /// The rest of a shelf, by its position on the page.
    pub(super) rest: HashMap<usize, Load<Vec<CatalogCard>>>,
}

impl ArtistVisit {
    pub(super) fn new(request: u64, known: ArtistCard) -> Self {
        Self {
            request,
            known,
            page: Load::Loading,
            songs_shown: FEW_SONGS,
            all_songs: None,
            rest: HashMap::new(),
        }
    }

    pub(super) fn reload(&mut self, request: u64) {
        if self.known.id.is_empty()
            && let Some(page) = self.page.ready()
        {
            self.known.id.clone_from(&page.id);
        }
        self.request = request;
        self.page = Load::Loading;
        self.all_songs = None;
        self.rest.clear();
    }

    pub(crate) fn name(&self) -> &str {
        match self.page.ready() {
            Some(page) if !page.name.is_empty() => &page.name,
            _ => &self.known.name,
        }
    }

    pub(crate) fn picture(&self) -> &str {
        match self.page.ready() {
            Some(page) if !page.thumbnail_url.is_empty() => &page.thumbnail_url,
            _ => &self.known.thumbnail_url,
        }
    }

    pub(super) fn is(&self, id: Option<&str>, name: &str) -> bool {
        match id {
            Some(id) => self.known.id == id || self.page.ready().is_some_and(|page| page.id == id),
            None => self.name() == name || self.known.name == name,
        }
    }

    pub(super) fn is_loading(&self) -> bool {
        matches!(self.page, Load::Loading)
            || matches!(self.all_songs, Some(Load::Loading))
            || self.rest.values().any(|rest| matches!(rest, Load::Loading))
    }

    /// Every popular song known so far.
    pub(crate) fn songs(&self) -> &[Track] {
        let whole = self.all_songs.as_ref().and_then(Load::ready);
        match (whole, self.page.ready()) {
            (Some(all), _) => all,
            (None, Some(page)) => &page.top_tracks,
            (None, None) => &[],
        }
    }

    /// The popular songs on screen.
    pub(crate) fn shown_songs(&self) -> &[Track] {
        let songs = self.songs();
        &songs[..songs.len().min(self.songs_shown)]
    }

    pub(crate) fn all_songs(&self) -> Option<&Load<Vec<Track>>> {
        self.all_songs.as_ref()
    }

    /// The list behind the popular songs, while it has not been read.
    pub(crate) fn unread_songs(&self) -> Option<&str> {
        let page = self.page.ready()?;
        match self.all_songs {
            None | Some(Load::Failed(_)) => page.top_tracks_id.as_deref(),
            Some(Load::Loading | Load::Ready(_)) => None,
        }
    }

    pub(crate) fn has_more_songs(&self) -> bool {
        self.songs().len() > self.songs_shown || self.unread_songs().is_some()
    }

    pub(crate) fn shows_extra_songs(&self) -> bool {
        self.songs_shown > FEW_SONGS
    }

    pub(super) fn show_more_songs(&mut self) {
        self.songs_shown += MORE_SONGS;
    }

    pub(super) fn show_few_songs(&mut self) {
        self.songs_shown = FEW_SONGS;
    }

    pub(super) fn mark_liked(&mut self, id: &str, liked: bool) {
        let stale = |track: &Track| track.id == id && track.is_liked != liked;
        if let Load::Ready(page) = &mut self.page
            && page.top_tracks.iter().any(stale)
        {
            mark(&mut Rc::make_mut(page).top_tracks, id, liked);
        }
        if let Some(Load::Ready(songs)) = &mut self.all_songs
            && songs.iter().any(stale)
        {
            mark(Rc::make_mut(songs), id, liked);
        }
    }

    /// The cards of a shelf, with the rest of it once that was read.
    pub(crate) fn shelf(&self, index: usize) -> &[CatalogCard] {
        if let Some(all) = self.rest.get(&index).and_then(Load::ready) {
            return all;
        }
        self.page
            .ready()
            .and_then(|page| page.shelves.get(index))
            .map_or(&[], |shelf| &shelf.items)
    }

    pub(crate) fn reads_shelf(&self, index: usize) -> bool {
        matches!(self.rest.get(&index), Some(Load::Loading))
    }

    /// Where the rest of a shelf is, while it has not been read.
    pub(crate) fn unread_shelf(&self, index: usize) -> Option<&CatalogMore> {
        if matches!(self.rest.get(&index), Some(Load::Loading | Load::Ready(_))) {
            return None;
        }
        self.page.ready()?.shelves.get(index)?.more.as_ref()
    }
}

fn mark<'a>(songs: impl IntoIterator<Item = &'a mut Track>, id: &str, liked: bool) {
    for song in songs {
        if song.id == id {
            song.is_liked = liked;
        }
    }
}

/// The rest of a shelf holds the shelf again. Cards on screen keep their places.
pub(super) fn whole_shelf(shown: &[CatalogCard], all: Vec<CatalogCard>) -> Vec<CatalogCard> {
    let mut cards = shown.to_vec();
    for card in all {
        if !cards.iter().any(|kept| card_id(kept) == card_id(&card)) {
            cards.push(card);
        }
    }
    cards
}

pub(crate) fn card_id(card: &CatalogCard) -> &str {
    match card {
        CatalogCard::Album(AlbumCard { id, .. })
        | CatalogCard::Artist(ArtistCard { id, .. })
        | CatalogCard::Playlist(MusicShelfPlaylist { id, .. }) => id,
        CatalogCard::Track(track) => &track.id,
    }
}

/// Whether the album was saved as a playlist on this visit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Saved {
    #[default]
    No,
    Saving,
    Yes,
}

#[derive(Clone)]
pub(crate) struct AlbumVisit {
    pub(super) request: u64,
    pub(crate) known: AlbumCard,
    pub(crate) page: Load<AlbumPage>,
    pub(crate) saved: Saved,
}

impl AlbumVisit {
    pub(super) fn new(request: u64, known: AlbumCard) -> Self {
        Self {
            request,
            known,
            page: Load::Loading,
            saved: Saved::No,
        }
    }

    pub(super) fn is_loading(&self) -> bool {
        matches!(self.page, Load::Loading)
    }

    pub(super) fn mark_liked(&mut self, id: &str, liked: bool) {
        if let Load::Ready(page) = &mut self.page
            && page
                .tracks
                .iter()
                .any(|row| row.track.id == id && row.track.is_liked != liked)
        {
            let rows = &mut Rc::make_mut(page).tracks;
            mark(rows.iter_mut().map(|row| &mut row.track), id, liked);
        }
    }
}

#[cfg(test)]
mod tests {
    use rytm_core::ArtistShelf;

    use super::*;

    fn song(id: &str) -> Track {
        Track {
            id: id.into(),
            ..Default::default()
        }
    }

    fn songs(count: usize) -> Vec<Track> {
        (0..count).map(|index| song(&format!("s{index}"))).collect()
    }

    fn album(id: &str) -> CatalogCard {
        CatalogCard::Album(AlbumCard {
            id: id.into(),
            ..Default::default()
        })
    }

    fn visit(page: ArtistPage) -> ArtistVisit {
        ArtistVisit {
            page: Load::Ready(Rc::new(page)),
            ..ArtistVisit::new(
                1,
                ArtistCard {
                    id: "UC_known".into(),
                    name: "ヨルシカ".into(),
                    ..Default::default()
                },
            )
        }
    }

    #[test]
    fn a_page_is_named_before_it_has_loaded() {
        let mut visit = ArtistVisit::new(
            1,
            ArtistCard {
                name: "ヨルシカ".into(),
                ..Default::default()
            },
        );
        assert_eq!(visit.name(), "ヨルシカ");
        assert!(visit.is_loading() && visit.shown_songs().is_empty());
        visit.page = Load::Ready(Rc::new(ArtistPage {
            name: "ヨルシカ / n-buna Official".into(),
            ..Default::default()
        }));
        assert_eq!(visit.name(), "ヨルシカ / n-buna Official");
        assert!(!visit.is_loading());
    }

    #[test]
    fn five_popular_songs_grow_into_the_whole_list_on_request() {
        let mut visit = visit(ArtistPage {
            top_tracks: songs(5),
            top_tracks_id: Some("VLOLAK".into()),
            ..Default::default()
        });
        assert_eq!(visit.shown_songs().len(), 5);
        assert!(visit.has_more_songs());
        assert_eq!(visit.unread_songs(), Some("VLOLAK"));

        visit.show_more_songs();
        visit.all_songs = Some(Load::Loading);
        assert_eq!(
            visit.shown_songs().len(),
            5,
            "the first five stay meanwhile"
        );
        assert!(visit.is_loading() && visit.unread_songs().is_none());

        visit.all_songs = Some(Load::Ready(Rc::new(songs(30))));
        assert_eq!(visit.shown_songs().len(), 25);
        assert!(visit.has_more_songs());
        visit.show_more_songs();
        assert_eq!(visit.shown_songs().len(), 30);
        assert!(!visit.has_more_songs());
        visit.show_few_songs();
        assert_eq!(visit.shown_songs().len(), 5);
    }

    #[test]
    fn an_artist_without_a_longer_list_offers_no_more() {
        let visit = visit(ArtistPage {
            top_tracks: songs(3),
            ..Default::default()
        });
        assert_eq!(visit.shown_songs().len(), 3);
        assert!(!visit.has_more_songs());
    }

    #[test]
    fn the_rest_of_a_shelf_follows_the_cards_already_on_screen() {
        let mut visit = visit(ArtistPage {
            shelves: vec![ArtistShelf {
                title: "シングルと EP".into(),
                items: vec![album("b"), album("a")],
                more: Some(CatalogMore {
                    id: "MPADUC".into(),
                    params: None,
                }),
            }],
            ..Default::default()
        });
        assert!(visit.unread_shelf(0).is_some());
        let whole = whole_shelf(visit.shelf(0), vec![album("a"), album("b"), album("c")]);
        visit.rest.insert(0, Load::Ready(Rc::new(whole)));
        let ids: Vec<_> = visit.shelf(0).iter().map(card_id).collect();
        assert_eq!(ids, ["b", "a", "c"]);
        assert!(visit.unread_shelf(0).is_none());

        visit.rest.insert(0, Load::Failed(Failure::Unavailable));
        assert_eq!(visit.shelf(0).len(), 2);
        assert!(
            visit.unread_shelf(0).is_some(),
            "a failed shelf can be asked again"
        );
    }

    #[test]
    fn an_artist_is_recognised_by_either_id_or_by_name_alone() {
        let visit = visit(ArtistPage {
            id: "UC_official".into(),
            name: "ヨルシカ".into(),
            ..Default::default()
        });
        assert!(visit.is(Some("UC_known"), ""));
        assert!(visit.is(Some("UC_official"), ""));
        assert!(!visit.is(Some("UC_other"), "ヨルシカ"));
        assert!(visit.is(None, "ヨルシカ"));
        assert!(!visit.is(None, "n-buna"));
    }
}
