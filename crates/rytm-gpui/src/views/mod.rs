pub mod album;
pub mod artist;
mod catalog;
pub mod cinema;
pub mod copilot;
pub mod discover;
pub mod eq;
pub mod explore;
mod facts;
pub mod hardware_setup;
pub mod home;
pub(super) mod kinetic_pv;
pub mod library;
pub mod mini_player;
pub mod palette;
pub(crate) mod recommendations;
pub mod settings;
pub mod stage;
pub mod talk_translate;

use gpui::{Context, IntoElement, ParentElement, Styled, Window, div, px};

use crate::{
    app::UltraFastApp,
    components::page::space,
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
        MusicView::Artist => artist::render(app, window, cx).into_any_element(),
        MusicView::Album => album::render(app, window, cx).into_any_element(),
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

/// All keys at once: in two lists where the window has room for them.
pub fn shortcuts(
    app: &UltraFastApp,
    lists: usize,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement + use<> {
    use gpui_component::ActiveTheme;
    let store = &app.store;
    let video = app.watching_video() && !store.mini_mode;
    let mut rows = Vec::new();
    if video {
        rows.extend([
            (
                store.t("Back / forward 10 seconds", "10秒戻る・進む"),
                "J  /  L",
            ),
            (store.t("Jump to 0-90%", "0〜90％の位置へ移動"), "0 - 9"),
            (store.t("Start / near end", "先頭・終了2秒前"), "Home / End"),
            (
                store.t("Previous / next chapter", "前・次のチャプター"),
                if cfg!(target_os = "macos") {
                    "Option + ← / →"
                } else {
                    "Ctrl + ← / →"
                },
            ),
            (
                store.t("Previous / next video", "前・次の動画"),
                "Shift+P / Shift+N",
            ),
            (
                store.t("Step frame while paused", "一時停止中にコマ送り・戻し"),
                ",  /  .",
            ),
            (
                store.t("Slower / faster", "再生速度を下げる・上げる"),
                "<  /  >",
            ),
            (
                store.t("Play at 2x while held", "押している間は2倍速"),
                store.t("Hold Space or left click", "Space か左クリックを長押し"),
            ),
            (
                store.t("Toggle fullscreen", "全画面切替"),
                store.t("Double-click", "ダブルクリック"),
            ),
            (
                store.t("Player menu", "プレーヤーメニュー"),
                store.t("Right-click", "右クリック"),
            ),
            (store.t("Captions", "字幕"), "C"),
            (store.t("Caption size", "字幕サイズ"), "+ / = / -"),
            (store.tr(Text::MiniPlayer), "I"),
            (store.t("Talk translation", "トーク翻訳"), "Ctrl+Shift+L"),
            (store.t("Theater mode", "シアターモード"), "T"),
            (store.t("Loop this video", "この動画をリピート"), "Shift+L"),
            (store.t("Continue in Music", "音楽で続きを聴く"), "Shift+M"),
        ]);
    }
    for shortcut in crate::app::SHORTCUTS {
        let row = match shortcut.keys {
            "L" | "Shift+M" | "Shift+P" | "Shift+N" if video => continue,
            "V" if !store.config.youtube_axis_enabled || video => continue,
            "Space" => (
                store.t("Play / pause", "再生・一時停止"),
                if video { "Space  /  K" } else { "Space" },
            ),
            "Ctrl+K" => (
                store.t("Search and commands", "検索とコマンド"),
                store.t("Ctrl+K or /", "Ctrl+K または /"),
            ),
            _ => (store.tr(shortcut.label), shortcut.keys),
        };
        rows.push(row);
    }
    let page_navigation = store.t("Previous / next page", "前・次のページ");
    rows.push((page_navigation, "Alt + ← / →"));
    if cfg!(target_os = "macos") {
        rows.push((page_navigation, "Cmd + [ / ]"));
    }
    rows.push((
        page_navigation,
        store.t("Mouse back / forward", "マウスの戻る・進むボタン"),
    ));
    rows.push((
        store.t("Filter search results", "検索結果の絞り込みを切替"),
        "Ctrl+Tab / Ctrl+Shift+Tab",
    ));
    rows.push((store.t("Find in queue", "キュー内を検索"), "Ctrl+F"));
    rows.push((
        store.t("Cycle glass mode", "ガラスモード切替"),
        "Ctrl+Shift+G",
    ));
    rows.push((
        store.t("Copy link at current time", "現在の位置のリンクをコピー"),
        "Ctrl+Shift+C",
    ));
    let muted = cx.theme().muted;
    let row = |(label, keys): &(&'static str, &'static str)| {
        div()
            .min_h(px(28.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S))
            .child(*label)
            .child(
                div()
                    .flex_none()
                    .bg(muted)
                    .rounded_md()
                    .px_2()
                    .py_0p5()
                    .text_xs()
                    .child(crate::app::shortcut_label(keys)),
            )
    };
    div().flex().gap(px(space::XXXL)).text_sm().children(
        rows.chunks(rows.len().div_ceil(lists.max(1))).map(|list| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .children(list.iter().map(row))
        }),
    )
}
