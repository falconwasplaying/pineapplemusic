//! Interactive horizontal slider built natively on GPUI bounds and mouse events.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, CursorStyle, ElementId, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Styled, Window, canvas, div, px, relative,
};

use crate::theme::ThemePalette;

/// Mutable pointer-tracking state held by a view for one slider instance.
#[derive(Clone, Default)]
pub struct SliderState {
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    dragging: Rc<Cell<bool>>,
}

impl SliderState {
    pub fn new() -> Self {
        Self::default()
    }

    fn normalized_at(&self, x: Pixels) -> Option<f32> {
        let bounds = self.bounds.get()?;
        let width = f32::from(bounds.size.width);
        if width <= 1.0 {
            return None;
        }
        let rel = (f32::from(x - bounds.left()) / width).clamp(0.0, 1.0);
        Some(rel)
    }
}

/// Renders a horizontal draggable slider bar with normalized `value` in `0.0..=1.0`.
pub fn horizontal_slider(
    id: impl Into<ElementId>,
    state: SliderState,
    value: f32,
    palette: ThemePalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let clamped = value.clamp(0.0, 1.0);
    let callback = Rc::new(on_change);
    let bounds_cell = state.bounds.clone();

    let state_down = state.clone();
    let cb_down = callback.clone();
    let state_move = state.clone();
    let cb_move = callback;
    let state_up = state.clone();

    div()
        .id(id)
        .relative()
        .w_full()
        .h(px(20.))
        .flex()
        .items_center()
        .cursor(CursorStyle::PointingHand)
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            state_down.dragging.set(true);
            if let Some(ratio) = state_down.normalized_at(ev.position.x) {
                cb_down(ratio, window, cx);
            }
        })
        .on_mouse_move(move |ev, window, cx| {
            if state_move.dragging.get() && ev.pressed_button == Some(MouseButton::Left) {
                if let Some(ratio) = state_move.normalized_at(ev.position.x) {
                    cb_move(ratio, window, cx);
                }
            } else if ev.pressed_button.is_none() {
                state_move.dragging.set(false);
            }
        })
        .on_mouse_up(MouseButton::Left, move |_, _, _| {
            state_up.dragging.set(false);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, _| {
            state.dragging.set(false);
        })
        .child(
            div()
                .relative()
                .w_full()
                .h(px(6.))
                .rounded_full()
                .bg(palette.surface_active)
                .child(
                    div()
                        .h_full()
                        .w(relative(clamped))
                        .rounded_full()
                        .bg(palette.accent),
                )
                .child(
                    canvas(
                        move |bounds, _window, _cx| {
                            bounds_cell.set(Some(bounds));
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
}
