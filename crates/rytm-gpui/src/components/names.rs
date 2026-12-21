//! Names of artists and albums, each a door to its page.
//!
//! Every place that shows such a name draws it with this module, so they all look and answer
//! alike: a pointer, a line under the name, and never a song that starts by accident.

use gpui::{
    AnyElement, Context, Div, ElementId, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
};
use rytm_core::{AlbumPage, ArtistRef, MediaSource, Track};

use crate::{app::UltraFastApp, navigation, views::palette::ResultFilter};

/// Who made something: the line the source wrote, and the artists it names one by one.
#[derive(Clone, Copy)]
pub(crate) struct Credit<'a> {
    line: &'a str,
    artists: &'a [ArtistRef],
    /// The artist behind the whole line, for sources that name only one.
    id: Option<&'a str>,
    /// A file on this device may say anything; without an artist ID its text is no door.
    on_device: bool,
}

impl<'a> From<&'a Track> for Credit<'a> {
    fn from(track: &'a Track) -> Self {
        Self {
            line: &track.artist,
            artists: &track.artists,
            id: track.artist_id.as_deref(),
            on_device: track.source == MediaSource::Local,
        }
    }
}

impl<'a> From<&'a AlbumPage> for Credit<'a> {
    fn from(page: &'a AlbumPage) -> Self {
        Self {
            line: &page.artist,
            artists: &page.artists,
            id: page.artist_id.as_deref(),
            on_device: false,
        }
    }
}

impl<'a> Credit<'a> {
    pub(crate) fn named(line: &'a str, id: Option<&'a str>) -> Self {
        Self {
            line,
            artists: &[],
            id,
            on_device: false,
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        self.line.trim().is_empty() && self.artists.is_empty()
    }

    /// The artists this line leads to, in order.
    pub(crate) fn doors(self) -> Vec<ArtistRef> {
        self.parts()
            .into_iter()
            .filter_map(|part| match part {
                Part::Artist(artist) => Some(artist),
                Part::Text(_) => None,
            })
            .collect()
    }

    /// The line cut into its artists and what stands between them. Nothing is guessed from the
    /// text: "Tyler, The Creator" is one name.
    fn parts(self) -> Vec<Part> {
        let line = self.line.trim();
        if self.artists.is_empty() {
            if line.is_empty() {
                return Vec::new();
            }
            return vec![if self.on_device && self.id.is_none() {
                Part::Text(line.to_owned())
            } else {
                Part::Artist(ArtistRef {
                    name: line.to_owned(),
                    id: self.id.map(str::to_owned),
                })
            }];
        }
        let mut parts = Vec::with_capacity(self.artists.len() * 2);
        let mut rest = line;
        for artist in self.artists {
            match rest.split_once(artist.name.as_str()) {
                Some((between, after)) => {
                    if !between.is_empty() {
                        parts.push(Part::Text(between.to_owned()));
                    }
                    rest = after;
                }
                None if !parts.is_empty() => parts.push(Part::Text(", ".to_owned())),
                None => {}
            }
            parts.push(Part::Artist(artist.clone()));
        }
        // After a name the line does not have, what is left of it belongs to nothing on screen.
        if !rest.is_empty() && rest.len() < line.len() {
            parts.push(Part::Text(rest.to_owned()));
        }
        parts
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Artist(ArtistRef),
    Text(String),
}

/// The credited artists on one line. The text size and colour come from around it.
pub(crate) fn artist_names<'a>(
    id: impl Into<ElementId>,
    credit: impl Into<Credit<'a>>,
    cx: &Context<UltraFastApp>,
) -> Stateful<Div> {
    div()
        .id(id)
        .min_w_0()
        .flex()
        .overflow_hidden()
        .whitespace_nowrap()
        .children(
            credit
                .into()
                .parts()
                .into_iter()
                .enumerate()
                .map(|(index, part)| match part {
                    Part::Artist(artist) => artist_name(("artist", index), artist, cx),
                    Part::Text(text) => div().flex_none().child(text).into_any_element(),
                }),
        )
}

fn artist_name(
    id: impl Into<ElementId>,
    artist: ArtistRef,
    cx: &Context<UltraFastApp>,
) -> AnyElement {
    door(id, artist.name.clone(), cx, move |app, window, cx| {
        navigation::open_artist(app, artist.id.clone(), artist.name.clone(), window, cx);
    })
    .into_any_element()
}

/// The album of a song, or `None` when the song has none.
pub(crate) fn album_name(
    id: impl Into<ElementId>,
    track: &Track,
    cx: &Context<UltraFastApp>,
) -> Option<AnyElement> {
    let title = track.album.as_deref().map(str::trim)?;
    if title.is_empty() {
        return None;
    }
    if track.source == MediaSource::Local && track.album_id.is_none() {
        return Some(div().truncate().child(title.to_owned()).into_any_element());
    }
    let title = title.to_owned();
    let (album, artist) = (track.album_id.clone(), track.artist.clone());
    Some(
        door(id, title.clone(), cx, move |app, window, cx| {
            open_album(app, album.clone(), &title, &artist, window, cx);
        })
        .into_any_element(),
    )
}

/// Opens an album by its ID, or looks for it when a song knows only its title.
pub(crate) fn open_album(
    app: &mut UltraFastApp,
    id: Option<String>,
    title: &str,
    artist: &str,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    match id {
        Some(id) => navigation::open_album(app, id, title.to_owned(), window, cx),
        None => navigation::search_for(
            app,
            &format!("{title} {artist}"),
            ResultFilter::Albums,
            window,
            cx,
        ),
    }
}

/// A name that opens a page. The press stops here, so the row or card behind it stays quiet.
fn door(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    cx: &Context<UltraFastApp>,
    open: impl Fn(&mut UltraFastApp, &mut Window, &mut Context<UltraFastApp>) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .cursor_pointer()
        .hover(|name| name.underline())
        .role(gpui::accesskit::Role::Link)
        .aria_label(label.clone())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |app, _, window, cx| {
            cx.stop_propagation();
            open(app, window, cx);
        }))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artist(name: &str, id: Option<&str>) -> ArtistRef {
        ArtistRef {
            name: name.into(),
            id: id.map(str::to_owned),
        }
    }

    fn track(line: &str, artists: Vec<ArtistRef>, id: Option<&str>) -> Track {
        Track {
            artist: line.into(),
            artists,
            artist_id: id.map(str::to_owned),
            ..Default::default()
        }
    }

    /// The line as a listener reads it, with each door in brackets.
    fn read(track: &Track) -> String {
        Credit::from(track)
            .parts()
            .into_iter()
            .map(|part| match part {
                Part::Artist(artist) => {
                    format!("[{}|{}]", artist.name, artist.id.unwrap_or_default())
                }
                Part::Text(text) => text,
            })
            .collect()
    }

    #[test]
    fn each_credited_artist_is_a_door_and_the_line_reads_as_it_was_written() {
        let pair = || {
            vec![
                artist("米津玄師", Some("UCa")),
                artist("宇多田ヒカル", Some("UCb")),
            ]
        };
        for (line, shown) in [
            (
                "米津玄師、宇多田ヒカル",
                "[米津玄師|UCa]、[宇多田ヒカル|UCb]",
            ),
            (
                "米津玄師 & 宇多田ヒカル",
                "[米津玄師|UCa] & [宇多田ヒカル|UCb]",
            ),
            (
                "米津玄師 & 宇多田ヒカル (Live)",
                "[米津玄師|UCa] & [宇多田ヒカル|UCb] (Live)",
            ),
        ] {
            assert_eq!(read(&track(line, pair(), None)), shown);
        }
    }

    #[test]
    fn a_line_without_a_list_of_artists_is_never_split() {
        assert_eq!(
            read(&track("Tyler, The Creator", Vec::new(), Some("UCt"))),
            "[Tyler, The Creator|UCt]"
        );
        assert_eq!(
            read(&track("back number", Vec::new(), None)),
            "[back number|]",
            "a name without an ID still leads somewhere"
        );
        assert_eq!(read(&track("  ", Vec::new(), None)), "");
    }

    #[test]
    fn artists_the_line_leaves_out_are_still_shown() {
        let artists = vec![
            artist("A", Some("UCa")),
            artist("B", Some("UCb")),
            artist("C", None),
        ];
        assert_eq!(
            read(&track("A & C", artists.clone(), None)),
            "[A|UCa], [B|UCb] & [C|]"
        );
        assert_eq!(read(&track("", artists, None)), "[A|UCa], [B|UCb], [C|]");
    }

    #[test]
    fn a_file_on_this_device_is_only_text_unless_it_knows_its_artist() {
        let mut file = track("Local File", Vec::new(), None);
        file.source = MediaSource::Local;
        assert_eq!(read(&file), "Local File");
        assert!(Credit::from(&file).doors().is_empty());
        file.artist_id = Some("UCa".into());
        assert_eq!(read(&file), "[Local File|UCa]");
    }
}
