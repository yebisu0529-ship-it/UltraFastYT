//! The filter chips of a normal keyword search.
//!
//! A chip narrows the rows a search has already collected. Only albums and artists are asked for
//! again, because the general search names just a few of them. Only a keyword search has chips: an
//! empty box and a pasted link list all they have.

use gpui::{
    Context, Focusable as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{scroll::ScrollableElement as _, tooltip::Tooltip};

use super::{
    choose_filter,
    rows::{ResultRow, Section, albums, artists},
};
use crate::{
    app::UltraFastApp,
    components::{
        page::space,
        parts::{chip, pressable},
    },
    i18n::Locale,
    state::AppStore,
};

pub(super) const FILTER_HEIGHT: f32 = 48.0;

/// Which results of a keyword search are listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ResultFilter {
    #[default]
    All,
    Songs,
    Albums,
    Artists,
    Playlists,
    Videos,
    /// Quick actions and themes.
    Commands,
}

impl ResultFilter {
    /// Chips in display order, which is also the order of the sections they list.
    const ORDER: [Self; 7] = [
        Self::All,
        Self::Songs,
        Self::Albums,
        Self::Artists,
        Self::Playlists,
        Self::Videos,
        Self::Commands,
    ];

    /// The filter a keyword search lists under. A choice of videos falls back to everything while
    /// video playback is switched off, so a chip that is not on screen never hides the results.
    pub(super) fn applied(store: &AppStore) -> Self {
        let chosen = store.palette_search.filter;
        if chosen.available(store) {
            chosen
        } else {
            Self::All
        }
    }

    fn available(self, store: &AppStore) -> bool {
        self != Self::Videos || store.config.youtube_axis_enabled
    }

    pub(super) fn shows(self, section: Section) -> bool {
        match self {
            Self::All => true,
            Self::Songs => section == Section::Songs,
            Self::Albums => section == Section::Albums,
            Self::Artists => section == Section::Artists,
            Self::Playlists => section == Section::Playlists,
            Self::Videos => section == Section::Videos,
            Self::Commands => matches!(section, Section::Quick | Section::Themes),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::All => "filter-all",
            Self::Songs => "filter-songs",
            Self::Albums => "filter-albums",
            Self::Artists => "filter-artists",
            Self::Playlists => "filter-playlists",
            Self::Videos => "filter-videos",
            Self::Commands => "filter-commands",
        }
    }

    fn label(self, store: &AppStore) -> &'static str {
        match self {
            Self::All => store.t("All", "すべて"),
            Self::Songs => store.t("Songs", "曲"),
            Self::Albums => store.t("Albums", "アルバム"),
            Self::Artists => store.t("Artists", "アーティスト"),
            Self::Playlists => store.t("Playlists", "プレイリスト"),
            Self::Videos => store.t("Videos", "動画"),
            Self::Commands => store.t("Commands", "コマンド"),
        }
    }

    /// What the list says once the filter has settled with nothing to show.
    pub(super) fn empty_message(self, store: &AppStore) -> &'static str {
        match self {
            Self::All => store.t("No matches", "一致する結果がありません"),
            Self::Songs => store.t("No songs match", "一致する曲がありません"),
            Self::Albums => store.t("No albums match", "一致するアルバムがありません"),
            Self::Artists => store.t("No artists match", "一致するアーティストがいません"),
            Self::Playlists => store.t("No playlists match", "一致するプレイリストがありません"),
            Self::Videos => store.t("No videos match", "一致する動画がありません"),
            Self::Commands => store.t("No commands match", "一致するコマンドがありません"),
        }
    }
}

/// One chip of the filter row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Chip {
    pub(super) filter: ResultFilter,
    /// Rows the filter lists. `None` while a search it draws from is still running.
    pub(super) count: Option<usize>,
    pub(super) active: bool,
}

impl Chip {
    /// The name a screen reader announces: the label and, once known, how many rows it lists.
    pub(super) fn name(&self, store: &AppStore) -> String {
        let label = self.filter.label(store);
        match (self.count, store.locale) {
            (None, _) => label.to_owned(),
            (Some(1), Locale::En) => format!("{label}, 1 result"),
            (Some(count), Locale::En) => format!("{label}, {count} results"),
            (Some(count), Locale::Ja) => format!("{label}、{count} 件"),
        }
    }
}

/// The chips for the unfiltered `rows` of a keyword search. Videos are offered while video
/// playback is on, and commands only when some match, so a media search keeps a short row.
pub(super) fn chips(store: &AppStore, rows: &[ResultRow]) -> Vec<Chip> {
    let active = ResultFilter::applied(store);
    ResultFilter::ORDER
        .into_iter()
        .filter(|filter| filter.available(store))
        .filter_map(|filter| {
            let listed = match filter {
                ResultFilter::Albums => albums(store, true).count(),
                ResultFilter::Artists => artists(store, true).count(),
                _ => rows
                    .iter()
                    .filter(|row| filter.shows(row.action.section()))
                    .count(),
            };
            let offered = filter != ResultFilter::Commands || listed > 0 || filter == active;
            offered.then(|| Chip {
                filter,
                count: (!store.palette_search.is_searching(filter)).then_some(listed),
                active: filter == active,
            })
        })
        .collect()
}

/// The filter one chip after the active one, or one before it. The row wraps around.
pub(super) fn neighbor(chips: &[Chip], forward: bool) -> Option<ResultFilter> {
    let active = chips.iter().position(|chip| chip.active)?;
    let step = if forward { 1 } else { chips.len() - 1 };
    Some(chips[(active + step) % chips.len()].filter)
}

/// The chip row. A click narrows the list and hands the keyboard back to the search box.
pub(super) fn bar(
    app: &UltraFastApp,
    chips: &[Chip],
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    let store = &app.store;
    let palette = app.active_palette();
    let hint = store.t(
        "Ctrl+Tab switches filters",
        "Ctrl+Tab でフィルターを切り替え",
    );
    div()
        .w_full()
        .h(px(FILTER_HEIGHT))
        .flex_none()
        .overflow_x_scrollbar()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(space::S))
                .px(px(space::S + space::M))
                .py(px(space::S))
                .children(chips.iter().map(|entry| {
                    let Chip {
                        filter,
                        count,
                        active,
                    } = *entry;
                    let shown = chip(
                        filter.id(),
                        filter.label(store),
                        active,
                        rgb(palette.accent),
                        &palette,
                    );
                    pressable(shown, entry.name(store), &palette)
                        .when(count == Some(0) && !active, |chip| {
                            chip.opacity(0.55).border_color(gpui::transparent_black())
                        })
                        .aria_toggled(if active {
                            gpui::accesskit::Toggled::True
                        } else {
                            gpui::accesskit::Toggled::False
                        })
                        .children(
                            count
                                .map(|count| div().text_xs().opacity(0.7).child(count.to_string())),
                        )
                        .tooltip(move |window, cx| Tooltip::new(hint).build(window, cx))
                        .on_click(cx.listener(move |app, _, window, cx| {
                            choose_filter(app, filter, cx);
                            if let Some(input) = &app.store.palette_input {
                                input.read(cx).focus_handle(cx).focus(window, cx);
                            }
                        }))
                })),
        )
}

#[cfg(test)]
mod tests {
    use gpui::Keystroke;
    use rytm_core::{
        AlbumCard, MusicSearchResults, MusicShelfPlaylist, Playlist, Track, VideoItem,
    };
    use rytm_server::BackendError;

    use super::{
        super::{
            Action, Listing, SearchKey, SearchResponse, SearchScope, SelectionStep, Source,
            apply_search_response, is_current_search, rows_for_store, submitted_action,
            tests::{draw_highlight, music_response, search_status, test_store, video_response},
        },
        ResultFilter::{Albums, All, Artists, Commands, Playlists, Songs, Videos},
        *,
    };
    use crate::{app::ControlAction, state::MusicView, theme::THEME_REGISTRY};

    /// Types `query` into the command palette, or into the search page when `inline`, and
    /// starts its search.
    fn searching(store: &mut AppStore, query: &str, inline: bool) -> u64 {
        store.palette_open = !inline;
        if inline {
            store.music_view = MusicView::Search;
        }
        store.palette_query = query.into();
        let scope = SearchScope::active(store).unwrap();
        store.palette_search.begin(scope, true)
    }

    fn counts(store: &AppStore) -> Vec<(ResultFilter, Option<usize>)> {
        Listing::of(store)
            .chips
            .iter()
            .map(|chip| (chip.filter, chip.count))
            .collect()
    }

    fn names(store: &AppStore) -> Vec<String> {
        Listing::of(store)
            .chips
            .iter()
            .map(|chip| chip.name(store))
            .collect()
    }

    fn active(store: &AppStore) -> Option<ResultFilter> {
        Listing::of(store)
            .chips
            .iter()
            .find(|chip| chip.active)
            .map(|chip| chip.filter)
    }

    fn actions(store: &AppStore) -> Vec<Action> {
        rows_for_store(store)
            .into_iter()
            .map(|row| row.action)
            .collect()
    }

    fn videos(ids: &[&str]) -> SearchResponse {
        let SearchResponse::Videos(Ok(items)) = video_response() else {
            unreachable!()
        };
        SearchResponse::Videos(Ok(ids
            .iter()
            .map(|id| VideoItem {
                id: (*id).into(),
                ..items[0].clone()
            })
            .collect()))
    }

    fn song_and_playlist() -> SearchResponse {
        SearchResponse::music(Ok(MusicSearchResults {
            tracks: vec![Track {
                id: "song".into(),
                title: "A song".into(),
                ..Default::default()
            }],
            playlists: vec![MusicShelfPlaylist {
                id: "cloud-list".into(),
                title: "Cloud mix".into(),
                subtitle: None,
                thumbnail_url: String::new(),
            }],
            ..Default::default()
        }))
    }

    fn add_local_matches(store: &mut AppStore) {
        store.liked.push(Track {
            id: "local-song".into(),
            title: "Test123 live".into(),
            ..Default::default()
        });
        store.playlists.push(Playlist {
            id: "local-list".into(),
            name: "Test123 mix".into(),
            description: None,
            cover_url: None,
            tracks: Vec::new(),
            created_at: String::new(),
            updated_at: String::new(),
        });
    }

    #[test]
    fn chips_name_and_count_what_each_filter_lists_in_both_languages() {
        for inline in [false, true] {
            let (_rt, mut store) = test_store();
            store.config.youtube_axis_enabled = true;
            add_local_matches(&mut store);
            let generation = searching(&mut store, "test123", inline);
            assert_eq!(
                counts(&store),
                [
                    (All, None),
                    (Songs, None),
                    (Albums, None),
                    (Artists, None),
                    (Playlists, None),
                    (Videos, None)
                ],
                "a count waits for the searches its filter lists"
            );

            assert!(apply_search_response(
                &mut store,
                generation,
                song_and_playlist()
            ));
            assert_eq!(
                counts(&store),
                [
                    (All, None),
                    (Songs, Some(2)),
                    (Albums, Some(0)),
                    (Artists, Some(0)),
                    (Playlists, Some(2)),
                    (Videos, None)
                ]
            );

            assert!(apply_search_response(
                &mut store,
                generation,
                videos(&["video"])
            ));
            assert_eq!(
                counts(&store),
                [
                    (All, Some(5)),
                    (Songs, Some(2)),
                    (Albums, Some(0)),
                    (Artists, Some(0)),
                    (Playlists, Some(2)),
                    (Videos, Some(1))
                ]
            );
            store.locale = Locale::En;
            assert_eq!(
                names(&store),
                [
                    "All, 5 results",
                    "Songs, 2 results",
                    "Albums, 0 results",
                    "Artists, 0 results",
                    "Playlists, 2 results",
                    "Videos, 1 result"
                ]
            );
            store.locale = Locale::Ja;
            assert_eq!(
                names(&store),
                [
                    "すべて、5 件",
                    "曲、2 件",
                    "アルバム、0 件",
                    "アーティスト、0 件",
                    "プレイリスト、2 件",
                    "動画、1 件"
                ]
            );

            for chip in Listing::of(&store).chips {
                store.palette_search.set_filter(chip.filter);
                assert_eq!(
                    Some(rows_for_store(&store).len()),
                    chip.count,
                    "{:?} lists as many rows as its chip says",
                    chip.filter
                );
            }
        }
    }

    #[test]
    fn choosing_a_filter_narrows_the_collected_results_without_searching_again() {
        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;
        let generation = searching(&mut store, "test123", false);
        assert!(apply_search_response(
            &mut store,
            generation,
            music_response()
        ));
        assert!(apply_search_response(
            &mut store,
            generation,
            video_response()
        ));
        let everything = actions(&store);
        assert_eq!(everything.len(), 2);

        assert_eq!(store.palette_search.set_filter(Videos), None);
        assert!(matches!(actions(&store)[..], [Action::Video(_)]));
        assert_eq!(store.palette_search.set_filter(Songs), None);
        assert!(matches!(actions(&store)[..], [Action::Track(_)]));

        assert!(
            is_current_search(&store, generation),
            "a filter must not start another search"
        );
        assert_eq!(search_status(&store, false), None);
        assert_eq!(
            counts(&store),
            [
                (All, Some(2)),
                (Songs, Some(1)),
                (Albums, Some(0)),
                (Artists, Some(0)),
                (Playlists, Some(0)),
                (Videos, Some(1))
            ]
        );
        store.palette_search.set_filter(All);
        assert!(actions(&store) == everything);
    }

    #[test]
    fn the_chosen_filter_stays_through_more_typing_and_only_filters_keyword_searches() {
        let (_rt, mut store) = test_store();
        store.locale = Locale::En;
        store.config.youtube_axis_enabled = true;
        let first = searching(&mut store, "test", false);
        store.palette_search.set_filter(Videos);
        assert_eq!(search_status(&store, true), Some("Searching YouTube…"));

        let second = searching(&mut store, "test123", false);
        assert!(!apply_search_response(&mut store, first, video_response()));
        assert!(apply_search_response(&mut store, second, music_response()));
        assert!(rows_for_store(&store).is_empty());
        assert_eq!(search_status(&store, true), Some("Searching YouTube…"));
        assert!(apply_search_response(&mut store, second, video_response()));
        assert!(matches!(actions(&store)[..], [Action::Video(_)]));
        assert_eq!(active(&store), Some(Videos));

        let scope = SearchScope::active(&store).unwrap();
        store.palette_query.clear();
        store.palette_search.begin(scope, false);
        let emptied = Listing::of(&store);
        assert!(emptied.chips.is_empty());
        assert!(
            emptied
                .rows
                .iter()
                .any(|row| matches!(row.action, Action::Control(_))),
            "an empty box lists its commands whatever the filter was"
        );

        store.palette_query = "https://youtu.be/dQw4w9WgXcQ?t=83".into();
        store.palette_search.begin(scope, false);
        let link = Listing::of(&store);
        assert!(link.chips.is_empty());
        assert_eq!(link.rows.len(), 2);
        assert!(
            link.rows
                .iter()
                .all(|row| matches!(row.action, Action::Link(..)))
        );

        let third = searching(&mut store, "test123", false);
        assert_eq!(active(&store), Some(Videos));
        assert!(apply_search_response(&mut store, third, music_response()));
        assert!(apply_search_response(&mut store, third, video_response()));
        assert!(matches!(actions(&store)[..], [Action::Video(_)]));
    }

    #[test]
    fn enter_runs_the_row_the_filtered_list_highlights() {
        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;
        let generation = searching(&mut store, "test123", false);
        assert!(apply_search_response(
            &mut store,
            generation,
            music_response()
        ));
        assert!(apply_search_response(
            &mut store,
            generation,
            videos(&["video", "second"])
        ));

        draw_highlight(&mut store);
        assert_eq!(
            submitted_action(&store, "test123"),
            Some(Action::Track("song".into()))
        );

        store.palette_search.set_filter(Videos);
        assert_eq!(submitted_action(&store, "test123"), None);
        draw_highlight(&mut store);
        assert_eq!(
            submitted_action(&store, "test123"),
            Some(Action::Video("video".into()))
        );

        let rows = rows_for_store(&store);
        store.palette_search.steer_to(rows[1].action.clone(), 1);
        draw_highlight(&mut store);
        assert_eq!(
            submitted_action(&store, "test123"),
            Some(Action::Video("second".into()))
        );

        store.palette_search.set_filter(All);
        draw_highlight(&mut store);
        assert!(
            submitted_action(&store, "test123") == Some(Action::Track("song".into())),
            "another filter starts again from its first row"
        );
    }

    #[test]
    fn videos_are_neither_offered_nor_applied_while_video_playback_is_off() {
        let (_rt, mut store) = test_store();
        store.locale = Locale::En;
        store.config.youtube_axis_enabled = true;
        searching(&mut store, "test123", true);
        store.palette_search.set_filter(Videos);

        store.config.youtube_axis_enabled = false;
        let generation = searching(&mut store, "test123", true);
        assert!(apply_search_response(
            &mut store,
            generation,
            music_response()
        ));
        assert_eq!(
            counts(&store),
            [
                (All, Some(1)),
                (Songs, Some(1)),
                (Albums, Some(0)),
                (Artists, Some(0)),
                (Playlists, Some(0))
            ]
        );
        assert_eq!(active(&store), Some(All));
        assert!(matches!(actions(&store)[..], [Action::Track(_)]));
        assert_eq!(search_status(&store, false), None);

        let chips = Listing::of(&store).chips;
        assert_eq!(neighbor(&chips, true), Some(Songs));
        assert_eq!(neighbor(&chips, false), Some(Playlists));
    }

    #[test]
    fn a_settled_filter_with_no_rows_says_what_is_missing_in_both_languages() {
        let (_rt, mut store) = test_store();
        store.locale = Locale::En;
        store.config.youtube_axis_enabled = true;
        let generation = searching(&mut store, "test123", false);

        store.palette_search.set_filter(Commands);
        assert_eq!(
            search_status(&store, true),
            Some("No commands match"),
            "commands are local and never wait for a provider"
        );
        assert!(Listing::of(&store).chips.contains(&Chip {
            filter: Commands,
            count: Some(0),
            active: true,
        }));

        store.palette_search.set_filter(Videos);
        assert_eq!(search_status(&store, true), Some("Searching YouTube…"));
        assert!(apply_search_response(
            &mut store,
            generation,
            SearchResponse::music(Ok(MusicSearchResults::default())),
        ));
        assert!(apply_search_response(&mut store, generation, videos(&[])));

        for (filter, english, japanese) in [
            (All, "No matches", "一致する結果がありません"),
            (Songs, "No songs match", "一致する曲がありません"),
            (Videos, "No videos match", "一致する動画がありません"),
            (
                Playlists,
                "No playlists match",
                "一致するプレイリストがありません",
            ),
            (
                Commands,
                "No commands match",
                "一致するコマンドがありません",
            ),
        ] {
            store.palette_search.set_filter(filter);
            let empty = rows_for_store(&store).is_empty();
            assert!(empty, "{filter:?}");
            store.locale = Locale::En;
            assert_eq!(search_status(&store, empty), Some(english));
            store.locale = Locale::Ja;
            assert_eq!(search_status(&store, empty), Some(japanese));
        }
    }

    #[test]
    fn local_matches_stay_listed_and_counted_when_a_search_fails() {
        let (_rt, mut store) = test_store();
        store.locale = Locale::En;
        store.config.youtube_axis_enabled = true;
        add_local_matches(&mut store);
        let generation = searching(&mut store, "test123", false);
        for failed in [
            SearchResponse::music(Err(BackendError::internal("offline"))),
            SearchResponse::Videos(Err(BackendError::internal("offline"))),
        ] {
            assert!(apply_search_response(&mut store, generation, failed));
        }
        assert_eq!(
            counts(&store),
            [
                (All, Some(2)),
                (Songs, Some(1)),
                (Albums, Some(0)),
                (Artists, Some(0)),
                (Playlists, Some(1)),
                (Videos, Some(0))
            ]
        );

        store.palette_search.set_filter(Songs);
        assert!(actions(&store) == [Action::Track("local-song".into())]);
        assert_eq!(
            search_status(&store, false),
            Some("Music search is unavailable")
        );
        store.palette_search.set_filter(Playlists);
        assert!(actions(&store) == [Action::LocalPlaylist("local-list".into())]);
        store.palette_search.set_filter(Videos);
        assert!(rows_for_store(&store).is_empty());
        assert_eq!(
            search_status(&store, true),
            Some("YouTube search is unavailable")
        );
    }

    fn album(id: &str) -> AlbumCard {
        AlbumCard {
            id: id.into(),
            title: id.to_uppercase(),
            ..Default::default()
        }
    }

    #[test]
    fn the_album_chip_searches_for_albums_alone_once_and_keeps_the_ones_shown_in_place() {
        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = false;
        let generation = searching(&mut store, "test123", false);
        let few = MusicSearchResults {
            albums: vec![album("b"), album("a")],
            ..Default::default()
        };
        apply_search_response(&mut store, generation, SearchResponse::music(Ok(few)));
        let everything = actions(&store);

        assert_eq!(
            store.palette_search.set_filter(Albums),
            Some(Source::Albums)
        );
        let shown = [Action::Album("b".into()), Action::Album("a".into())];
        assert_eq!(
            actions(&store),
            shown,
            "the first albums show while more load"
        );
        assert!(counts(&store).contains(&(Albums, None)));
        assert_eq!(
            store.palette_search.set_filter(Albums),
            None,
            "the search is already on its way"
        );

        let found = vec![album("a"), album("c"), album("b")];
        assert!(apply_search_response(
            &mut store,
            generation,
            SearchResponse::Albums(Ok(found))
        ));
        assert_eq!(
            actions(&store),
            [
                Action::Album("b".into()),
                Action::Album("a".into()),
                Action::Album("c".into())
            ]
        );
        assert!(counts(&store).contains(&(Albums, Some(3))));

        store.palette_search.set_filter(All);
        assert_eq!(
            actions(&store),
            everything,
            "the first view stays as it was"
        );
        assert_eq!(store.palette_search.set_filter(Albums), None);
    }

    #[test]
    fn typing_on_under_the_artist_chip_keeps_searching_for_artists_alone() {
        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = false;
        searching(&mut store, "test", false);
        store.palette_search.set_filter(Artists);
        searching(&mut store, "test123", false);
        assert_eq!(
            store.palette_search.pending(),
            [Source::Music, Source::Artists]
        );
        assert!(counts(&store).contains(&(Artists, None)));
    }

    #[test]
    fn commands_get_a_chip_only_while_a_command_or_theme_matches() {
        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;

        searching(&mut store, "test123", false);
        assert!(counts(&store).iter().all(|(filter, _)| *filter != Commands));

        searching(&mut store, "open eq", false);
        assert!(
            Listing::of(&store).chips.contains(&Chip {
                filter: Commands,
                count: Some(1),
                active: false,
            }),
            "a matching command is counted before any provider answers"
        );
        store.palette_search.set_filter(Commands);
        draw_highlight(&mut store);
        assert!(
            submitted_action(&store, "open eq")
                == Some(Action::Control(ControlAction::Music(MusicView::Eq)))
        );

        let generation = searching(&mut store, "theme", false);
        assert!(apply_search_response(
            &mut store,
            generation,
            music_response()
        ));
        assert!(apply_search_response(
            &mut store,
            generation,
            video_response()
        ));
        let themes = rows_for_store(&store);
        assert_eq!(themes.len(), THEME_REGISTRY.len());
        assert!(
            themes
                .iter()
                .all(|row| matches!(row.action, Action::Theme(_)))
        );
        store.palette_search.set_filter(All);
        assert!(matches!(rows_for_store(&store)[0].action, Action::Track(_)));
    }

    #[test]
    fn ctrl_tab_steps_through_the_chips_and_other_keys_stay_with_the_search_box() {
        let key = |source: &'static str| SearchKey::of(&Keystroke::parse(source).unwrap());
        assert_eq!(key("ctrl-tab"), Some(SearchKey::Filter { forward: true }));
        assert_eq!(
            key("ctrl-shift-tab"),
            Some(SearchKey::Filter { forward: false })
        );
        assert_eq!(key("down"), Some(SearchKey::Select(SelectionStep::Down)));
        assert_eq!(key("up"), Some(SearchKey::Select(SelectionStep::Up)));
        for other in [
            "tab",
            "shift-tab",
            "alt-tab",
            "ctrl-alt-tab",
            "enter",
            "escape",
            "space",
            "backspace",
            "left",
            "right",
            "shift-up",
            "shift-down",
            "ctrl-up",
            "ctrl-down",
            "alt-down",
            "a",
            "ctrl-a",
            "ctrl-k",
        ] {
            assert_eq!(key(other), None, "{other}");
        }

        let (_rt, mut store) = test_store();
        store.config.youtube_axis_enabled = true;
        searching(&mut store, "test123", false);
        let mut step = |forward| {
            let next = neighbor(&Listing::of(&store).chips, forward).unwrap();
            store.palette_search.set_filter(next);
            ResultFilter::applied(&store)
        };
        let forward: Vec<_> = (0..6).map(|_| step(true)).collect();
        assert_eq!(forward, [Songs, Albums, Artists, Playlists, Videos, All]);
        assert_eq!([step(false), step(false)], [Videos, Playlists]);

        store.palette_query.clear();
        assert_eq!(neighbor(&Listing::of(&store).chips, true), None);
    }
}
