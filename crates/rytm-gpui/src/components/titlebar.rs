use gpui::{
    Anchor, Context, InteractiveElement, IntoElement, MouseButton, ObjectFit, ParentElement,
    StatefulInteractiveElement, Styled, StyledImage, Window, anchored, deferred, div, img,
    linear_color_stop, linear_gradient, point, prelude::FluentBuilder as _, px, rgb,
};
use gpui_component::{ActiveTheme as _, TitleBar};
use rytm_core::AppAxis;

use crate::{
    WindowAction,
    app::{ControlAction, Overlay, UltraFastApp},
    components::SHORTCUT_CONTEXT,
    http_client::image_url,
    i18n::{Locale, Text},
    icons::{IconName, icon},
    state::{LibraryTab, SettingsTab},
    theme::{RytmThemePalette, THEME_REGISTRY},
};

fn current_palette(app: &UltraFastApp) -> RytmThemePalette {
    let state = &app.store.playback;
    let art = (state.current_track.is_some() || state.current_video.is_some())
        .then_some(&state.palette);
    RytmThemePalette::resolve(&app.store.config, art)
}

fn swallow_titlebar_drag(_: &gpui::MouseDownEvent, window: &mut Window, cx: &mut gpui::App) {
    window.prevent_default();
    cx.stop_propagation();
}

pub fn render(
    app: &mut UltraFastApp,
    _window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> impl IntoElement {
    let palette = current_palette(app);
    let accent = rgb(palette.accent);
    let accent2 = rgb(palette.secondary_accent);
    let on_accent = rgb(palette.on_accent);
    let bg_elevated = rgb(palette.elevated);
    let bg_panel = rgb(palette.panel);
    let bg_well = rgb(palette.well);
    let bg_hover = rgb(palette.hover);
    let border = rgb(palette.border);
    let border_strong = rgb(palette.border_strong);
    let fg = rgb(palette.foreground);
    let fg_sec = rgb(palette.secondary_text);
    let fg_muted = rgb(palette.muted_text);

    let axis = app.store.axis;
    let music_view = app.store.music_view;
    let yt_view = app.store.yt_view;
    let yt_enabled = app.store.config.youtube_axis_enabled;
    let update_available = app.store.update_status.available;
    let latest_version = app.store.update_status.latest_version.clone();
    let copilot_open = app.store.copilot_open;
    let settings_open = app.store.settings_open;
    let theme_open = app.store.theme_popover_open;
    let account_open = app.store.account_popover_open;
    let locale = app.store.locale;
    let current_theme_id = app.store.config.theme.clone();
    let tray_available = app.tray_available;

    let account = app.store.account.clone();
    let avatar_url = account.avatar_url.as_deref().and_then(image_url);
    let account_initial = account
        .name
        .as_deref()
        .or(account.handle.as_deref())
        .and_then(|s| s.chars().next())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "U".to_string());

    let search_placeholder = app.store.t(
        "Search tracks, artists, videos…",
        "曲・アーティスト・動画を検索…",
    );
    let music_label = app.store.tr(Text::Music);
    let yt_label = app.store.tr(Text::YouTube);
    let copilot_label = app.store.tr(Text::Copilot);
    let update_label = if update_available {
        latest_version
            .as_deref()
            .map(|v| format!("v{}", v.trim_start_matches('v')))
            .unwrap_or_else(|| app.store.t("UPDATE", "更新あり").to_string())
    } else {
        "ALPHA".to_string()
    };
    let lang_badge = match locale {
        Locale::En => "EN",
        Locale::Ja => "JA",
    };

    let radius_sm = px(palette.radius.max(4) as f32);
    let radius_lg = px(palette.radius_large.max(8) as f32);

    // Left: Logo badge + brand + ALPHA / Update pill
    let left_zone = div()
        .flex()
        .items_center()
        .gap_2()
        .flex_none()
        .child(
            div()
                .id("brand-logo-badge")
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Music(crate::state::MusicView::Home), window, cx);
                }))
                .child(
                    div()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(7.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(linear_gradient(
                            135.0,
                            linear_color_stop(accent, 0.0),
                            linear_color_stop(accent2, 1.0),
                        ))
                        .text_color(on_accent)
                        .child(icon(IconName::AudioWaveform).size(px(14.0))),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(app.store.tr(Text::App)),
                ),
        )
        .child(
            div()
                .id("titlebar-update-pill")
                .key_context(SHORTCUT_CONTEXT)
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .h(px(20.0))
                .rounded_full()
                .cursor_pointer()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .border_1()
                .when(update_available, |el| {
                    el.bg(accent.alpha(0.18))
                        .border_color(accent.alpha(0.65))
                        .text_color(accent)
                        .hover(|s| s.bg(accent.alpha(0.28)))
                })
                .when(!update_available, |el| {
                    el.bg(bg_panel)
                        .border_color(border)
                        .text_color(fg_muted)
                        .hover(|s| s.bg(bg_hover).text_color(fg_sec))
                })
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::SettingsTab(SettingsTab::Updates), window, cx);
                }))
                .when(update_available, |el| {
                    el.child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(accent))
                })
                .child(update_label),
        );

    // Center: Interactive Ctrl+K quick search bar + Dual-axis underlined tabs
    let center_zone = div()
        .flex()
        .items_center()
        .gap_3()
        .min_w_0()
        .child(
            div()
                .id("titlebar-quick-search")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(260.0))
                .h(px(28.0))
                .px_2p5()
                .rounded(radius_sm)
                .bg(bg_well)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .cursor_pointer()
                .hover(|s| s.bg(bg_panel).border_color(border_strong))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.store.close_popovers();
                    app.dispatch(ControlAction::Toggle(Overlay::Palette), window, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .min_w_0()
                        .text_color(fg_muted)
                        .child(icon(IconName::Search).size(px(13.0)))
                        .child(
                            div()
                                .text_xs()
                                .truncate()
                                .child(search_placeholder),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(bg_elevated)
                        .border_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(fg_muted)
                        .child("Ctrl+K"),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .h(px(44.0))
                .gap_1()
                .child({
                    let active = axis == AppAxis::Music;
                    div()
                        .id("axis-tab-music")
                        .key_context(SHORTCUT_CONTEXT)
                        .relative()
                        .h_full()
                        .px_3()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(if active {
                            gpui::FontWeight::SEMIBOLD
                        } else {
                            gpui::FontWeight::MEDIUM
                        })
                        .text_color(if active { fg } else { fg_sec })
                        .hover(|s| s.text_color(fg).bg(bg_hover.alpha(0.45)))
                        .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                        .on_click(cx.listener(move |app, _, window, cx| {
                            app.dispatch(ControlAction::Music(music_view), window, cx);
                        }))
                        .child(
                            icon(IconName::Music)
                                .size(px(13.0))
                                .text_color(if active { accent } else { fg_muted }),
                        )
                        .child(music_label)
                        .when(active, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .left_2()
                                    .right_2()
                                    .bottom_0()
                                    .h(px(2.0))
                                    .rounded_full()
                                    .bg(accent),
                            )
                        })
                })
                .when(yt_enabled, |tabs| {
                    let active = axis == AppAxis::YouTube;
                    tabs.child(
                        div()
                            .id("axis-tab-youtube")
                            .key_context(SHORTCUT_CONTEXT)
                            .relative()
                            .h_full()
                            .px_3()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(if active {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .text_color(if active { fg } else { fg_sec })
                            .hover(|s| s.text_color(fg).bg(bg_hover.alpha(0.45)))
                            .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                            .on_click(cx.listener(move |app, _, window, cx| {
                                app.dispatch(ControlAction::YouTube(yt_view), window, cx);
                            }))
                            .child(
                                icon(IconName::Monitor)
                                    .size(px(13.0))
                                    .text_color(if active { accent } else { fg_muted }),
                            )
                            .child(yt_label)
                            .when(active, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .left_2()
                                        .right_2()
                                        .bottom_0()
                                        .h(px(2.0))
                                        .rounded_full()
                                        .bg(accent),
                                )
                            }),
                    )
                }),
        );

    // Theme 20-swatch popover
    let theme_popover_title = app.store.t("Themes (20 Studio Palettes)", "テーマ (全20種)");
    let theme_trigger = div()
        .relative()
        .child(
            div()
                .id("titlebar-theme-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(28.0))
                .px_2()
                .rounded(radius_sm)
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .border_1()
                .border_color(if theme_open { accent } else { border })
                .bg(if theme_open {
                    accent.alpha(0.14)
                } else {
                    bg_panel.alpha(0.7)
                })
                .text_color(if theme_open { accent } else { fg_sec })
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, _, cx| {
                    let next = !app.store.theme_popover_open;
                    app.store.close_popovers();
                    app.store.theme_popover_open = next;
                    cx.notify();
                }))
                .child(icon(IconName::Palette).size(px(13.0)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(accent))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(accent2)),
                ),
        )
        .when(theme_open, |wrap| {
            let active_id = current_theme_id.clone();
            wrap.child(
                div()
                    .absolute()
                    .top_full()
                    .right_0()
                    .child(
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .offset(point(px(0.0), px(6.0)))
                                .snap_to_window_with_margin(px(10.0))
                                .child(
                                    div()
                                        .id("theme-swatch-popover")
                                        .w(px(408.0))
                                        .max_h(px(440.0))
                                        .overflow_y_scroll()
                                        .p_3()
                                        .rounded(radius_lg)
                                        .bg(bg_elevated)
                                        .border_1()
                                        .border_color(border_strong)
                                        .shadow_lg()
                                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                        })
                                        .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                                            app.store.theme_popover_open = false;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .pb_2()
                                                .mb_2()
                                                .border_b_1()
                                                .border_color(border)
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(fg)
                                                        .child(theme_popover_title),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(fg_muted)
                                                        .child(palette.name(locale)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap_1p5()
                                                .children(THEME_REGISTRY.iter().enumerate().map(|(idx, entry)| {
                                                    let is_selected = entry.id == active_id
                                                        || entry.id == palette.id;
                                                    let entry_id = entry.id;
                                                    let entry_name = entry.name(locale);
                                                    div()
                                                        .id(("theme-swatch", idx))
                                                        .w(px(186.0))
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .rounded(radius_sm)
                                                        .border_1()
                                                        .border_color(if is_selected {
                                                            rgb(entry.accent)
                                                        } else {
                                                            border
                                                        })
                                                        .bg(if is_selected {
                                                            rgb(entry.accent).alpha(0.14)
                                                        } else {
                                                            bg_panel.alpha(0.65)
                                                        })
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_2()
                                                        .cursor_pointer()
                                                        .hover(|s| {
                                                            s.bg(bg_hover)
                                                                .border_color(border_strong)
                                                        })
                                                        .on_click(cx.listener(
                                                            move |app, _, _, cx| {
                                                                let mut next_cfg =
                                                                    app.store.config.clone();
                                                                next_cfg.theme =
                                                                    entry_id.to_string();
                                                                app.apply_config(
                                                                    next_cfg.clone(),
                                                                    cx,
                                                                );
                                                                app.store.theme_popover_open =
                                                                    false;
                                                                app.run_backend(
                                                                    move |backend| async move {
                                                                        backend
                                                                            .update_config(next_cfg)
                                                                            .await
                                                                    },
                                                                    |app, saved, cx| {
                                                                        app.apply_config(saved, cx);
                                                                    },
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .p(px(2.0))
                                                                        .rounded_full()
                                                                        .bg(rgb(entry.canvas))
                                                                        .border_1()
                                                                        .border_color(rgb(
                                                                            entry.border_strong,
                                                                        ))
                                                                        .gap(px(2.0))
                                                                        .child(
                                                                            div()
                                                                                .w(px(7.0))
                                                                                .h(px(7.0))
                                                                                .rounded_full()
                                                                                .bg(rgb(
                                                                                    entry.accent,
                                                                                )),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .w(px(7.0))
                                                                                .h(px(7.0))
                                                                                .rounded_full()
                                                                                .bg(rgb(
                                                                                    entry.secondary_accent,
                                                                                )),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .truncate()
                                                                        .text_color(if is_selected {
                                                                            fg
                                                                        } else {
                                                                            fg_sec
                                                                        })
                                                                        .child(entry_name),
                                                                ),
                                                        )
                                                        .when(is_selected, |cell| {
                                                            cell.child(
                                                                icon(IconName::Check)
                                                                    .size(px(12.0))
                                                                    .text_color(rgb(entry.accent)),
                                                            )
                                                        })
                                                })),
                                        ),
                                ),
                        )
                        .with_priority(20),
                    ),
            )
        });

    // Account popover
    let signed_in = account.signed_in;
    let account_name = account
        .name
        .clone()
        .or_else(|| account.handle.clone())
        .unwrap_or_else(|| app.store.t("Not signed in", "未ログイン").to_string());
    let account_sub = account
        .handle
        .clone()
        .or_else(|| account.email.clone())
        .unwrap_or_else(|| {
            app.store
                .t("Sign in to sync YT Music Cloud", "YT Music クラウドと同期")
                .to_string()
        });
    let sign_in_label = app.store.tr(Text::SignIn);
    let switch_label = app.store.tr(Text::SwitchAccount);
    let sign_out_label = app.store.t("Sign out", "サインアウト");
    let cloud_jump_heading = app.store.t("YT Music Cloud", "YT Music クラウド");
    let cloud_liked_label = app.store.t("Cloud Liked", "クラウド高評価");
    let cloud_playlists_label = app.store.t("Cloud Playlists", "クラウドプレイリスト");
    let cloud_history_label = app.store.t("Cloud History", "クラウド再生履歴");
    let premium_badge = app.store.t("PREMIUM", "PREMIUM");

    let account_trigger = div()
        .relative()
        .child(
            div()
                .id("titlebar-account-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(28.0))
                .px_1p5()
                .rounded_full()
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .border_1()
                .border_color(if account_open { accent } else { border })
                .bg(if account_open {
                    accent.alpha(0.14)
                } else {
                    bg_panel.alpha(0.7)
                })
                .hover(|s| s.bg(bg_hover))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, _, cx| {
                    let next = !app.store.account_popover_open;
                    app.store.close_popovers();
                    app.store.account_popover_open = next;
                    cx.notify();
                }))
                .child(
                    div()
                        .relative()
                        .w(px(20.0))
                        .h(px(20.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(if signed_in { accent } else { bg_well })
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(if signed_in { on_accent } else { fg_muted })
                        .map(|el| {
                            if let Some(url) = avatar_url.clone() {
                                el.child(img(url).size_full().object_fit(ObjectFit::Cover))
                            } else if signed_in {
                                el.child(account_initial.clone())
                            } else {
                                el.child(icon(IconName::CircleUser).size(px(14.0)))
                            }
                        }),
                )
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(if signed_in { accent2 } else { fg_muted }),
                ),
        )
        .when(account_open, |wrap| {
            wrap.child(
                div()
                    .absolute()
                    .top_full()
                    .right_0()
                    .child(
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .offset(point(px(0.0), px(6.0)))
                                .snap_to_window_with_margin(px(10.0))
                                .child(
                                    div()
                                        .id("account-status-popover")
                                        .w(px(268.0))
                                        .p_3()
                                        .rounded(radius_lg)
                                        .bg(bg_elevated)
                                        .border_1()
                                        .border_color(border_strong)
                                        .shadow_lg()
                                        .flex()
                                        .flex_col()
                                        .gap_2p5()
                                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                            window.prevent_default();
                                            cx.stop_propagation();
                                        })
                                        .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                                            app.store.account_popover_open = false;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2p5()
                                                .pb_2p5()
                                                .border_b_1()
                                                .border_color(border)
                                                .child(
                                                    div()
                                                        .w(px(36.0))
                                                        .h(px(36.0))
                                                        .rounded_full()
                                                        .overflow_hidden()
                                                        .flex_none()
                                                        .bg(if signed_in { accent } else { bg_well })
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(if signed_in {
                                                            on_accent
                                                        } else {
                                                            fg_muted
                                                        })
                                                        .map(|el| {
                                                            if let Some(url) = avatar_url.clone() {
                                                                el.child(
                                                                    img(url)
                                                                        .size_full()
                                                                        .object_fit(ObjectFit::Cover),
                                                                )
                                                            } else if signed_in {
                                                                el.child(account_initial.clone())
                                                            } else {
                                                                el.child(
                                                                    icon(IconName::CircleUser)
                                                                        .size(px(18.0)),
                                                                )
                                                            }
                                                        }),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_0p5()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_1p5()
                                                                .child(
                                                                    div()
                                                                        .text_sm()
                                                                        .font_weight(
                                                                            gpui::FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(fg)
                                                                        .truncate()
                                                                        .child(account_name.clone()),
                                                                )
                                                                .when(account.is_premium, |r| {
                                                                    r.child(
                                                                        div()
                                                                            .px_1p5()
                                                                            .py(px(1.0))
                                                                            .rounded_full()
                                                                            .bg(accent.alpha(0.18))
                                                                            .text_xs()
                                                                            .text_color(accent)
                                                                            .child(premium_badge),
                                                                    )
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(fg_muted)
                                                                .truncate()
                                                                .child(account_sub.clone()),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .when(!signed_in, |col| {
                                                    col.child(
                                                        div()
                                                            .id("popover-sign-in")
                                                            .px_2p5()
                                                            .py_1p5()
                                                            .rounded(radius_sm)
                                                            .bg(accent)
                                                            .text_color(on_accent)
                                                            .text_xs()
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .gap_1p5()
                                                            .cursor_pointer()
                                                            .hover(|s| s.opacity(0.9))
                                                            .on_click(cx.listener(
                                                                |app, _, window, cx| {
                                                                    app.store.account_popover_open =
                                                                        false;
                                                                    app.dispatch(
                                                                        ControlAction::Auth(false),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                icon(IconName::LogIn)
                                                                    .size(px(13.0)),
                                                            )
                                                            .child(sign_in_label),
                                                    )
                                                })
                                                .when(signed_in, |col| {
                                                    col.child(
                                                        div()
                                                            .id("popover-switch-account")
                                                            .px_2p5()
                                                            .py_1p5()
                                                            .rounded(radius_sm)
                                                            .bg(bg_panel)
                                                            .border_1()
                                                            .border_color(border)
                                                            .text_color(fg)
                                                            .text_xs()
                                                            .flex()
                                                            .items_center()
                                                            .gap_2()
                                                            .cursor_pointer()
                                                            .hover(|s| s.bg(bg_hover))
                                                            .on_click(cx.listener(
                                                                |app, _, window, cx| {
                                                                    app.store.account_popover_open =
                                                                        false;
                                                                    app.dispatch(
                                                                        ControlAction::Auth(true),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                icon(IconName::Users)
                                                                    .size(px(13.0)),
                                                            )
                                                            .child(switch_label),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("popover-sign-out")
                                                            .px_2p5()
                                                            .py_1p5()
                                                            .rounded(radius_sm)
                                                            .text_color(rgb(palette.danger))
                                                            .text_xs()
                                                            .flex()
                                                            .items_center()
                                                            .gap_2()
                                                            .cursor_pointer()
                                                            .hover(|s| {
                                                                s.bg(rgb(palette.danger)
                                                                    .alpha(0.12))
                                                            })
                                                            .on_click(cx.listener(
                                                                |app, _, _, cx| {
                                                                    app.store.account_popover_open =
                                                                        false;
                                                                    app.run_backend(
                                                                        |backend| async move {
                                                                            backend
                                                                                .auth_sign_out()
                                                                                .await
                                                                        },
                                                                        |app, status, _| {
                                                                            app.store.account =
                                                                                status;
                                                                            app.store
                                                                                .cloud_liked
                                                                                .clear();
                                                                            app.store
                                                                                .cloud_playlists
                                                                                .clear();
                                                                            app.store
                                                                                .cloud_history
                                                                                .clear();
                                                                        },
                                                                        cx,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(
                                                                icon(IconName::LogOut)
                                                                    .size(px(13.0)),
                                                            )
                                                            .child(sign_out_label),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .pt_2()
                                                .border_t_1()
                                                .border_color(border)
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                                        .text_color(fg_muted)
                                                        .px_1()
                                                        .child(cloud_jump_heading),
                                                )
                                                .children([
                                                    (
                                                        "cloud-jump-liked",
                                                        cloud_liked_label,
                                                        IconName::Heart,
                                                        LibraryTab::CloudLiked,
                                                    ),
                                                    (
                                                        "cloud-jump-playlists",
                                                        cloud_playlists_label,
                                                        IconName::ListMusic,
                                                        LibraryTab::CloudPlaylists,
                                                    ),
                                                    (
                                                        "cloud-jump-history",
                                                        cloud_history_label,
                                                        IconName::Clock,
                                                        LibraryTab::CloudHistory,
                                                    ),
                                                ]
                                                .into_iter()
                                                .map(|(id, label, ic, tab)| {
                                                    div()
                                                        .id(id)
                                                        .px_2()
                                                        .py_1()
                                                        .rounded(radius_sm)
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .text_xs()
                                                        .text_color(fg_sec)
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(bg_hover).text_color(fg))
                                                        .on_click(cx.listener(
                                                            move |app, _, window, cx| {
                                                                app.dispatch(
                                                                    ControlAction::LibraryTab(tab),
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_2()
                                                                .child(
                                                                    icon(ic)
                                                                        .size(px(13.0))
                                                                        .text_color(accent),
                                                                )
                                                                .child(label),
                                                        )
                                                        .child(
                                                            icon(IconName::ChevronRight)
                                                                .size(px(12.0))
                                                                .text_color(fg_muted),
                                                        )
                                                })),
                                        ),
                                ),
                        )
                        .with_priority(20),
                    ),
            )
        });

    // Right zone: AI Copilot, Theme swatch popover, JA/EN toggle, Account, Mini-Player, Tray Hibernate, Settings
    let right_zone = div()
        .flex()
        .items_center()
        .gap_1p5()
        .flex_none()
        .child(
            div()
                .id("titlebar-copilot-btn")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(28.0))
                .px_2p5()
                .rounded(radius_sm)
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .border_1()
                .text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .when(copilot_open, |el| {
                    el.bg(accent.alpha(0.18))
                        .border_color(accent)
                        .text_color(accent)
                })
                .when(!copilot_open, |el| {
                    el.bg(bg_panel.alpha(0.75))
                        .border_color(border)
                        .text_color(fg)
                        .hover(|s| s.bg(bg_hover).border_color(border_strong))
                })
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.store.close_popovers();
                    app.dispatch(ControlAction::Toggle(Overlay::Copilot), window, cx);
                }))
                .child(icon(IconName::Bot).size(px(13.0)).text_color(accent))
                .child(copilot_label),
        )
        .child(theme_trigger)
        .child(
            div()
                .id("titlebar-locale-toggle")
                .key_context(SHORTCUT_CONTEXT)
                .h(px(28.0))
                .px_2()
                .rounded(radius_sm)
                .border_1()
                .border_color(border)
                .bg(bg_panel.alpha(0.7))
                .flex()
                .items_center()
                .gap_1()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(fg_sec)
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(move |app, _, _, cx| {
                    let next_locale = match locale {
                        Locale::En => "ja",
                        Locale::Ja => "en",
                    };
                    let mut next_cfg = app.store.config.clone();
                    next_cfg.locale = next_locale.to_string();
                    app.apply_config(next_cfg.clone(), cx);
                    app.run_backend(
                        move |backend| async move { backend.update_config(next_cfg).await },
                        |app, saved, cx| {
                            app.apply_config(saved, cx);
                        },
                        cx,
                    );
                    cx.notify();
                }))
                .child(icon(IconName::Globe).size(px(12.0)).text_color(fg_muted))
                .child(lang_badge),
        )
        .child(account_trigger)
        .child(div().w(px(1.0)).h(px(16.0)).bg(border))
        .child(
            div()
                .id("titlebar-mini-player")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .text_color(fg_sec)
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.dispatch(ControlAction::Window(WindowAction::ToggleMini), window, cx);
                }))
                .child(icon(IconName::Minimize2).size(px(14.0))),
        )
        .child(
            div()
                .id("titlebar-tray-hibernate")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .text_color(fg_sec)
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(move |app, _, window, cx| {
                    let action = if tray_available {
                        WindowAction::Hide
                    } else {
                        WindowAction::Minimize
                    };
                    app.dispatch(ControlAction::Window(action), window, cx);
                }))
                .child(icon(IconName::PanelBottomClose).size(px(14.0))),
        )
        .child(
            div()
                .id("titlebar-settings")
                .key_context(SHORTCUT_CONTEXT)
                .w(px(28.0))
                .h(px(28.0))
                .rounded(radius_sm)
                .flex()
                .items_center()
                .justify_center()
                .text_color(if settings_open { accent } else { fg_sec })
                .bg(if settings_open {
                    accent.alpha(0.16)
                } else {
                    gpui::transparent_black().into()
                })
                .cursor_pointer()
                .hover(|s| s.bg(bg_hover).text_color(fg))
                .on_mouse_down(MouseButton::Left, swallow_titlebar_drag)
                .on_click(cx.listener(|app, _, window, cx| {
                    app.store.close_popovers();
                    app.dispatch(ControlAction::Toggle(Overlay::Settings), window, cx);
                }))
                .child(icon(IconName::Settings).size(px(14.0))),
        );

    TitleBar::new()
        .h(px(44.0))
        .bg(bg_elevated)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .items_center()
                .justify_between()
                .gap_3()
                .pr_2()
                .child(left_zone)
                .child(center_zone)
                .child(right_zone),
        )
        .on_close_window(cx.listener(|app, _, window, cx| {
            app.dispatch(ControlAction::Window(WindowAction::Close), window, cx);
        }))
}
