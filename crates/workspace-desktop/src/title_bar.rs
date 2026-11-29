//! What the main window is moved and zoomed by. gpui-component's own title bar sees a drag only
//! while the pointer is over it: a fast one is missed, and the press it left behind makes a later
//! hover move the window. It is also under dialogs, whose backdrop takes the press.
use super::*;
use gpui_component::TITLE_BAR_HEIGHT;
use std::cell::Cell;

/// Drawn as nothing over the title bar that is seen, and over dialogs.
#[derive(Clone)]
pub(crate) struct TitleBarDrag {
    /// The left button went down in the bar and has not moved or come up.
    pressed: Rc<Cell<bool>>,
    /// Starts moving the window, which a test replaces: its window cannot move.
    start: Rc<dyn Fn(&Window)>,
}
impl Default for TitleBarDrag {
    fn default() -> Self {
        Self {
            pressed: Rc::default(),
            start: Rc::new(|window| window.start_window_move()),
        }
    }
}
impl TitleBarDrag {
    #[cfg(test)]
    pub(crate) fn starting(start: impl Fn(&Window) + 'static) -> Self {
        Self {
            pressed: Rc::default(),
            start: Rc::new(start),
        }
    }
    pub(crate) fn element(&self) -> impl IntoElement {
        let pressed = self.pressed.clone();
        let bar = div()
            .id("window-title-bar")
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .h(TITLE_BAR_HEIGHT)
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, _, _| pressed.set(true))
            .on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
            .child(self.watch());
        deferred(bar).with_priority(terminal_mark::ABOVE_ALL - 1)
    }
    /// Follows a press that began in the bar wherever the pointer goes.
    fn watch(&self) -> impl IntoElement {
        let held = self.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let released = held.pressed.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
                    if phase.capture() {
                        released.set(false);
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                    let moves = phase.capture() && held.pressed.replace(false);
                    if moves && event.pressed_button == Some(MouseButton::Left) {
                        (held.start)(window);
                    }
                });
            },
        )
        .absolute()
    }
}
