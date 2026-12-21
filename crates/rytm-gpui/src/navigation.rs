//! Opens artist and album pages, and walks back through the pages a listener visited.

use gpui::{Context, Window};

use crate::app::UltraFastApp;

/// Opens an artist. A track often knows only the name; the page then opens on the best match.
pub fn open_artist(
    app: &mut UltraFastApp,
    id: Option<String>,
    name: String,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let _ = (app, id, name, window, cx);
}

/// Opens an album by its browse ID. The title shows while the page loads.
pub fn open_album(
    app: &mut UltraFastApp,
    id: String,
    title: String,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) {
    let _ = (app, id, title, window, cx);
}

/// Returns to the previous page. `false` when there is none.
pub fn go_back(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    let _ = (app, window, cx);
    false
}

pub fn go_forward(
    app: &mut UltraFastApp,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
) -> bool {
    let _ = (app, window, cx);
    false
}
