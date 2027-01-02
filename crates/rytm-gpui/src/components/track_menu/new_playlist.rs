//! The small dialog that makes a playlist for a song at hand.

use gpui::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Styled, Window, div, px, rgb,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use rytm_core::Track;

use crate::{
    app::{ControlAction, UltraFastApp},
    glass::{self, Surface},
    i18n::Locale,
};

pub(crate) struct NewPlaylist {
    tracks: Vec<Track>,
    name: Entity<InputState>,
}

pub(crate) fn open(
    app: &mut UltraFastApp,
    tracks: Vec<Track>,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let placeholder = app.store.t("Playlist name", "プレイリストの名前");
    let name = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    cx.subscribe_in(&name, window, |app, _, event, window, cx| match event {
        InputEvent::PressEnter { .. } => create(app, window, cx),
        InputEvent::Change => cx.notify(),
        _ => {}
    })
    .detach();
    let field = name.clone();
    window.defer(cx, move |window, cx| {
        field.update(cx, |field, cx| field.focus(window, cx));
    });
    app.show_new_playlist(NewPlaylist { tracks, name });
    cx.notify();
}

fn create(app: &mut UltraFastApp, window: &mut Window, cx: &mut Context<UltraFastApp>) {
    let Some(dialog) = &app.new_playlist else {
        return;
    };
    let field = dialog.name.read(cx);
    let name = field.value().trim().to_owned();
    if name.is_empty() || field.is_composing() {
        return;
    }
    let tracks = dialog.tracks.clone();
    app.dispatch(ControlAction::CloseOverlay, window, cx);
    app.run_backend(
        move |backend| async move { backend.create_playlist(name, None, tracks).await },
        |app, playlist, _| {
            let message = match app.store.locale {
                Locale::En => format!("Added to the new playlist {}", playlist.name),
                Locale::Ja => format!("「{}」を作って追加しました", playlist.name),
            };
            app.store.playlists.push(playlist);
            app.store.toast("success", message);
        },
        cx,
    );
}

pub(crate) fn render(
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> Option<impl IntoElement + use<>> {
    let dialog = app.new_playlist.as_ref()?;
    let store = &app.store;
    let palette = app.active_palette();
    let mode = store.config.glass_mode;
    let empty = dialog.name.read(cx).value().trim().is_empty();
    let title = store.t("New playlist", "新しいプレイリスト");
    let songs = match (&dialog.tracks[..], store.locale) {
        ([song], Locale::En) => format!("Starts with {}", song.title),
        ([song], Locale::Ja) => format!("「{}」を入れて作ります", song.title),
        (songs, Locale::En) => format!("Starts with {} songs", songs.len()),
        (songs, Locale::Ja) => format!("{}曲を入れて作ります", songs.len()),
    };
    let panel = div()
        .id("new-playlist")
        .w(px(400.0))
        .max_w_full()
        .p_5()
        .flex()
        .flex_col()
        .gap_4()
        .rounded(px(f32::from(palette.radius_large)))
        .border_1()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    let panel = if mode.is_glass() {
        glass::glass_plate(panel, mode, &palette, Surface::Overlay)
    } else {
        panel.border_color(cx.theme().border).bg(cx.theme().popover)
    };
    Some(
        div()
            .id("new-playlist-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .p_4()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000077))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::CloseOverlay, window, cx);
                }),
            )
            .child(
                panel
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(palette.secondary_text))
                                    .child(songs),
                            ),
                    )
                    .child(Input::new(&dialog.name).aria_label(title))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("new-playlist-cancel")
                                    .ghost()
                                    .small()
                                    .label(store.t("Cancel", "キャンセル"))
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        app.dispatch(ControlAction::CloseOverlay, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("new-playlist-create")
                                    .primary()
                                    .small()
                                    .label(store.t("Create", "作成"))
                                    .disabled(empty)
                                    .on_click(
                                        cx.listener(|app, _, window, cx| create(app, window, cx)),
                                    ),
                            ),
                    ),
            ),
    )
}
