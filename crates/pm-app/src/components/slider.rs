//! Interactive horizontal slider built natively on GPUI bounds and mouse events.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Bounds, CursorStyle, Div, ElementId, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Stateful, Styled, Window, canvas, div, fill, point, px, relative, rgba,
    size,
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

fn slider_hit_box(
    id: impl Into<ElementId>,
    state: SliderState,
    height_px: f32,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let callback = Rc::new(on_change);
    let state_down = state.clone();
    let cb_down = callback.clone();
    let state_move = state.clone();
    let cb_move = callback;
    let state_up = state.clone();

    div()
        .id(id)
        .relative()
        .w_full()
        .h(px(height_px))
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
    let bounds_cell = state.bounds.clone();

    slider_hit_box(id, state, 20.0, on_change).child(
        div()
            .relative()
            .w_full()
            .h(px(4.))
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

/// Renders YouTube Music's full-width top-edge hairline progress slider with active scrubber knob.
pub fn top_progress_slider(
    id: impl Into<ElementId>,
    state: SliderState,
    value: f32,
    palette: ThemePalette,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let clamped = value.clamp(0.0, 1.0);
    let bounds_cell = state.bounds.clone();
    let accent = palette.accent;
    let track_bg = rgba(0xffffff38);

    slider_hit_box(id, state, 10.0, on_change).child(
        canvas(
            move |bounds, _window, _cx| {
                bounds_cell.set(Some(bounds));
                bounds
            },
            move |bounds, _, window, _| {
                let line_h = px(2.5);
                let line_y = bounds.top();
                let total_w = bounds.size.width;
                let filled_w = total_w * clamped;

                window.paint_quad(fill(
                    Bounds::new(point(bounds.left(), line_y), size(total_w, line_h)),
                    track_bg,
                ));
                if filled_w > px(0.5) {
                    window.paint_quad(fill(
                        Bounds::new(point(bounds.left(), line_y), size(filled_w, line_h)),
                        accent,
                    ));
                }

                let knob_d = px(10.0);
                let knob_x = (bounds.left() + filled_w - knob_d * 0.5)
                    .clamp(bounds.left(), bounds.right() - knob_d);
                let knob_y = line_y + line_h * 0.5 - knob_d * 0.5;
                window.paint_quad(
                    fill(
                        Bounds::new(point(knob_x, knob_y), size(knob_d, knob_d)),
                        accent,
                    )
                    .corner_radii(gpui::Corners::all(knob_d * 0.5)),
                );
            },
        )
        .size_full(),
    )
}
