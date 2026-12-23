//! What the controls of the bars say when the pointer rests on them.

use gpui::{SharedString, StatefulInteractiveElement};
use gpui_component::tooltip::Tooltip;
use rytm_core::RepeatMode;

use crate::{
    app::{SHORTCUTS, shortcut_label},
    i18n::{Locale, Text, tr_pair},
};

pub(crate) trait Hinted: StatefulInteractiveElement + Sized {
    fn hint(self, hint: impl Into<SharedString>) -> Self {
        let hint = hint.into();
        self.tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
    }
}

impl<E: StatefulInteractiveElement> Hinted for E {}

/// `label` with the key bound to `shortcut`, read from the binding table so the two cannot drift.
pub(crate) fn keyed(label: &str, shortcut: Text) -> SharedString {
    match SHORTCUTS.iter().find(|item| item.label == shortcut) {
        Some(item) => format!("{label} ({})", shortcut_label(item.keys)).into(),
        None => SharedString::new(label),
    }
}

pub(super) fn shuffle(on: bool, locale: Locale) -> &'static str {
    if on {
        tr_pair(locale, "Shuffle: on", "シャッフル: オン")
    } else {
        tr_pair(locale, "Shuffle: off", "シャッフル: オフ")
    }
}

pub(super) fn repeat(mode: RepeatMode, locale: Locale) -> &'static str {
    match mode {
        RepeatMode::Off => tr_pair(locale, "Repeat: off", "リピート: オフ"),
        RepeatMode::All => tr_pair(locale, "Repeat: all tracks", "リピート: 全曲"),
        RepeatMode::One => tr_pair(locale, "Repeat: this track", "リピート: この曲"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shuffle_and_repeat_name_their_state_in_both_languages() {
        assert_eq!(shuffle(true, Locale::En), "Shuffle: on");
        assert_eq!(shuffle(false, Locale::En), "Shuffle: off");
        assert_eq!(shuffle(true, Locale::Ja), "シャッフル: オン");
        assert_eq!(shuffle(false, Locale::Ja), "シャッフル: オフ");
        assert_eq!(repeat(RepeatMode::One, Locale::En), "Repeat: this track");
        assert_eq!(repeat(RepeatMode::One, Locale::Ja), "リピート: この曲");
        for locale in Locale::all() {
            let [off, all, one] = [RepeatMode::Off, RepeatMode::All, RepeatMode::One]
                .map(|mode| repeat(mode, locale));
            assert!(off != all && all != one && off != one, "{locale:?}");
        }
    }

    #[test]
    fn keyed_hints_show_the_key_that_is_bound() {
        assert_eq!(keyed("Show queue", Text::Queue), "Show queue (Q)");
        assert_eq!(keyed("一時停止", Text::Play), "一時停止 (Space)");
        assert_eq!(keyed("前の曲", Text::Previous), "前の曲 (Shift+P)");
        assert_eq!(keyed("Next", Text::Next), "Next (Shift+N)");
        assert_eq!(keyed("ミュート解除", Text::Mute), "ミュート解除 (M)");
        for shortcut in [
            Text::Play,
            Text::Mute,
            Text::Stage,
            Text::Eq,
            Text::Queue,
            Text::Cinema,
        ] {
            assert_ne!(keyed("x", shortcut), "x", "{shortcut:?} lost its key");
        }
        assert_eq!(keyed("History", Text::History), "History");
    }
}
