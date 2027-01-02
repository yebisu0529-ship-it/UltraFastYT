//! What the mini window calls its controls, in both languages.

use gpui::SharedString;
use rytm_core::AppAxis;

use crate::{
    app::{SHORTCUTS, shortcut_label},
    i18n::{Locale, Text, tr_pair},
    state::{MusicView, YtView},
};

/// The page the full window shows once the mini window is left.
pub(super) fn return_target(axis: AppAxis, music: MusicView, video: YtView) -> Text {
    match axis {
        AppAxis::Music => match music {
            MusicView::Home => Text::Home,
            MusicView::Explore => Text::Explore,
            MusicView::Discover => Text::Discover,
            MusicView::Library => Text::Library,
            MusicView::Stage => Text::Stage,
            MusicView::Eq => Text::Eq,
            MusicView::Search => Text::Search,
            MusicView::Artist => Text::Artist,
            MusicView::Album => Text::Album,
        },
        // Both axes have a Home, so the video one goes by the name of its axis.
        AppAxis::YouTube => match video {
            YtView::Home => Text::YouTube,
            YtView::Cinema => Text::Cinema,
            YtView::Subscriptions => Text::Subscriptions,
            YtView::WatchLater => Text::WatchLater,
            YtView::Search => Text::Search,
        },
    }
}

pub(super) fn return_tooltip(locale: Locale, target: Text) -> String {
    let page = target.in_locale(locale);
    match locale {
        Locale::En => format!("Back to {page}"),
        Locale::Ja => {
            let gap = if page.ends_with(|last: char| last.is_ascii_alphanumeric()) {
                " "
            } else {
                ""
            };
            format!("{page}{gap}に戻る")
        }
    }
}

/// Closing hides the window when there is a tray to bring it back from, and quits otherwise.
pub(super) fn close_tooltip(locale: Locale, to_tray: bool) -> String {
    if to_tray {
        tr_pair(
            locale,
            "Hide to tray (keeps playing)",
            "トレイに格納（再生は続きます）",
        )
        .to_string()
    } else {
        let app = Text::App.in_locale(locale);
        match locale {
            Locale::En => format!("Quit {app}"),
            Locale::Ja => format!("{app} を終了"),
        }
    }
}

/// The key bound to the shortcut listed under `label`, so a tooltip cannot name a key that
/// does something else.
fn key_for(label: Text) -> Option<SharedString> {
    SHORTCUTS
        .iter()
        .find(|shortcut| shortcut.label == label)
        .map(|shortcut| shortcut_label(shortcut.keys))
}

fn with_key(name: Text, bound_as: Text, locale: Locale) -> String {
    let name = name.in_locale(locale);
    match key_for(bound_as) {
        Some(key) => format!("{name} ({key})"),
        None => name.to_string(),
    }
}

pub(super) fn play_tooltip(locale: Locale, playing: bool) -> String {
    let name = if playing { Text::Pause } else { Text::Play };
    with_key(name, Text::Play, locale)
}

pub(super) fn mute_tooltip(locale: Locale, muted: bool) -> String {
    let name = if muted { Text::Unmute } else { Text::Mute };
    let toggle = with_key(name, Text::Mute, locale);
    match (key_for(Text::VolumeUp), key_for(Text::VolumeDown)) {
        (Some(up), Some(down)) => match locale {
            Locale::En => format!("{toggle} · Volume {up} / {down}"),
            Locale::Ja => format!("{toggle}・音量 {up} / {down}"),
        },
        _ => toggle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MUSIC_VIEWS: [MusicView; 9] = [
        MusicView::Home,
        MusicView::Explore,
        MusicView::Discover,
        MusicView::Library,
        MusicView::Stage,
        MusicView::Eq,
        MusicView::Search,
        MusicView::Artist,
        MusicView::Album,
    ];
    const VIDEO_VIEWS: [YtView; 5] = [
        YtView::Home,
        YtView::Cinema,
        YtView::Subscriptions,
        YtView::WatchLater,
        YtView::Search,
    ];

    #[test]
    fn the_return_button_names_the_page_of_the_axis_in_use() {
        for video in VIDEO_VIEWS {
            assert_eq!(
                return_target(AppAxis::Music, MusicView::Stage, video),
                Text::Stage
            );
        }
        for music in MUSIC_VIEWS {
            assert_eq!(
                return_target(AppAxis::YouTube, music, YtView::Cinema),
                Text::Cinema
            );
        }
        assert_eq!(
            return_target(AppAxis::Music, MusicView::Home, YtView::Home),
            Text::Home
        );
        assert_eq!(
            return_target(AppAxis::YouTube, MusicView::Home, YtView::Home),
            Text::YouTube
        );
    }

    #[test]
    fn every_page_has_its_own_return_name_within_an_axis() {
        let music: Vec<Text> = MUSIC_VIEWS
            .into_iter()
            .map(|view| return_target(AppAxis::Music, view, YtView::Home))
            .collect();
        let video: Vec<Text> = VIDEO_VIEWS
            .into_iter()
            .map(|view| return_target(AppAxis::YouTube, MusicView::Home, view))
            .collect();
        for names in [music, video] {
            for (index, name) in names.iter().enumerate() {
                assert!(!names[..index].contains(name), "{name:?}");
            }
        }
    }

    #[test]
    fn the_return_tooltip_reads_as_a_sentence_in_both_languages() {
        assert_eq!(return_tooltip(Locale::En, Text::Stage), "Back to Player");
        assert_eq!(return_tooltip(Locale::Ja, Text::Stage), "プレイヤーに戻る");
        assert_eq!(
            return_tooltip(Locale::En, Text::Explore),
            "Back to Explore & Charts"
        );
        assert_eq!(
            return_tooltip(Locale::Ja, Text::Explore),
            "探索・チャートに戻る"
        );
        assert_eq!(return_tooltip(Locale::En, Text::YouTube), "Back to YouTube");
        assert_eq!(return_tooltip(Locale::Ja, Text::YouTube), "YouTube に戻る");
    }

    #[test]
    fn the_close_tooltip_says_whether_the_music_stops() {
        assert_eq!(
            close_tooltip(Locale::En, true),
            "Hide to tray (keeps playing)"
        );
        assert_eq!(
            close_tooltip(Locale::Ja, true),
            "トレイに格納（再生は続きます）"
        );
        assert_eq!(close_tooltip(Locale::En, false), "Quit UltraFastYT");
        assert_eq!(close_tooltip(Locale::Ja, false), "UltraFastYT を終了");
    }

    #[test]
    fn tooltips_name_the_keys_the_shortcut_table_binds() {
        assert_eq!(play_tooltip(Locale::En, false), "Play (Space)");
        assert_eq!(play_tooltip(Locale::En, true), "Pause (Space)");
        assert_eq!(play_tooltip(Locale::Ja, false), "再生 (Space)");
        assert_eq!(play_tooltip(Locale::Ja, true), "一時停止 (Space)");

        assert_eq!(mute_tooltip(Locale::En, false), "Mute (M) · Volume ↑ / ↓");
        assert_eq!(mute_tooltip(Locale::En, true), "Unmute (M) · Volume ↑ / ↓");
        assert_eq!(mute_tooltip(Locale::Ja, false), "ミュート (M)・音量 ↑ / ↓");
        assert_eq!(
            mute_tooltip(Locale::Ja, true),
            "ミュート解除 (M)・音量 ↑ / ↓"
        );
    }
}
