//! Home is several screens long, and it is drawn again ten times a second while music plays. A
//! shelf far from the screen keeps its place and its height there, but not its cards.

use std::{cell::Cell, rc::Rc};

use gpui::{
    Bounds, Context, Div, ElementId, IntoElement, ParentElement, Pixels, Styled, Window, canvas,
    div, prelude::FluentBuilder as _, px,
};

use crate::app::UltraFastApp;

/// What decides the height of a shelf: how many cards it has, in how many columns, how wide.
pub(super) type Shape = (usize, usize, u32);

/// Where a shelf was drawn last, and in which shape.
type Place = Rc<Cell<Option<(Bounds<Pixels>, Shape)>>>;

/// Whether a shelf is more than half a screen away from the part of the page on screen.
fn is_far(shelf: Bounds<Pixels>, screen: Pixels) -> bool {
    let reach = screen * 0.5;
    shelf.bottom() < -reach || shelf.top() > screen + reach
}

pub(super) fn shelf<E: IntoElement>(
    id: ElementId,
    shape: Shape,
    window: &mut Window,
    cx: &mut Context<UltraFastApp>,
    draw: impl FnOnce(&mut Context<UltraFastApp>) -> E,
) -> Div {
    let place = window
        .use_keyed_state(id, cx, |_, _| Place::default())
        .read(cx)
        .clone();
    let screen = window.viewport_size().height;
    let skipped = place
        .get()
        .filter(|&(bounds, drawn)| drawn == shape && is_far(bounds, screen))
        .map(|(bounds, _)| bounds.size.height);
    div()
        .relative()
        .map(|slot| match skipped {
            Some(height) => slot.h(height),
            None => slot.child(draw(cx)),
        })
        .child(
            canvas(
                move |bounds, window, _| {
                    place.set(Some((bounds, shape)));
                    // A long jump can bring a shelf on screen that was skipped for this frame.
                    if skipped.is_some() && !is_far(bounds, window.viewport_size().height) {
                        window.request_animation_frame();
                    }
                },
                |_, (), _, _| (),
            )
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn a_shelf_is_drawn_before_it_scrolls_into_view_from_either_side() {
        let far = |top: f32| {
            let shelf = Bounds::new(point(px(0.0), px(top)), size(px(1_000.0), px(300.0)));
            is_far(shelf, px(800.0))
        };
        for on_screen in [-299.0, 0.0, 500.0, 799.0] {
            assert!(!far(on_screen));
        }
        assert!(!far(1_199.0) && !far(-699.0), "close enough to come next");
        assert!(far(1_201.0) && far(-701.0));
    }
}
