pub mod cinema;
pub mod copilot;
pub mod discover;
pub mod eq;
pub mod explore;
pub mod home;
pub(super) mod kinetic_pv;
pub mod library;
pub mod mini_player;
pub mod palette;
pub mod settings;
pub mod stage;
pub mod talk_translate;

use gpui::{Context, IntoElement, ParentElement, Styled, Window, div};

use crate::{
    app::UltraFastApp,
    i18n::Text,
    state::{MusicView, YtView},
};

pub fn page(title: Text, app: &UltraFastApp) -> gpui::Div {
    div()
        .size_full()
        .p_6()
        .child(div().text_xl().child(app.store.tr(title)))
}

pub fn music_view(
    view: MusicView,
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> gpui::AnyElement {
    match view {
        MusicView::Home => home::render(app, window, cx).into_any_element(),
        MusicView::Explore => explore::render(app, window, cx).into_any_element(),
        MusicView::Discover => discover::render(app, window, cx).into_any_element(),
        MusicView::Library => library::render(app, window, cx).into_any_element(),
        MusicView::Stage => stage::render(app, window, cx).into_any_element(),
        MusicView::Eq => eq::render(app, window, cx).into_any_element(),
        MusicView::Search => palette::render_inline_search(app, window, cx).into_any_element(),
    }
}

pub fn yt_view(
    _view: YtView,
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> gpui::AnyElement {
    cinema::render(app, window, cx).into_any_element()
}

pub fn shortcuts(app: &UltraFastApp) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .children(crate::app::SHORTCUTS.iter().map(|shortcut| {
            div()
                .flex()
                .justify_between()
                .gap_2()
                .child(app.store.tr(shortcut.label))
                .child(shortcut.keys)
        }))
}
