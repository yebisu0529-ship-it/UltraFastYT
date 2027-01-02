pub mod cover_flow;
pub(crate) mod cover_sparks;
pub mod dock;
pub mod loading;
pub mod motion;
pub(crate) mod names;
pub(crate) mod page;
pub(crate) mod parts;
pub mod sidebar;
pub mod titlebar;
pub mod track_menu;
pub(crate) mod visualizer;
pub mod volume;
pub mod waveform;

use gpui::{Context, InteractiveElement, IntoElement, ParentElement, div};
use gpui_component::button::{Button, ButtonVariants as _};

use crate::{
    app::{Control, UltraFastApp},
    icons::icon,
};

pub const SHORTCUT_CONTEXT: &str = "UltraFastYTControl";

pub fn control_button(
    control: Control,
    app: &UltraFastApp,
    cx: &Context<UltraFastApp>,
) -> impl IntoElement {
    div().key_context(SHORTCUT_CONTEXT).child(
        Button::new(control.id)
            .ghost()
            .icon(icon(control.icon))
            .label(app.store.tr(control.label))
            .on_click(
                cx.listener(move |app, _, window, cx| app.dispatch(control.action, window, cx)),
            ),
    )
}
