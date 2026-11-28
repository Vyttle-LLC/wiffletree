//! Selecting with the mouse: a click and drag by cell, a double click by word, a triple by line.

use crate::{Error, Terminal, check, ffi, input, limits};
use std::ptr::{null, null_mut};
use std::time::Duration;

/// The longest time between the clicks of a double click, macOS's default.
const REPEAT_INTERVAL: Duration = Duration::from_millis(500);

/// Which way the view should scroll while the pointer is held past the edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Autoscroll {
    None,
    Up,
    Down,
}

pub(crate) struct Gesture {
    raw: ffi::GhosttySelectionGesture,
    press: ffi::GhosttySelectionGestureEvent,
    drag: ffi::GhosttySelectionGestureEvent,
    release: ffi::GhosttySelectionGestureEvent,
}

impl Gesture {
    pub(crate) fn new() -> Result<Self, Error> {
        use ffi::*;
        let mut gesture = Gesture {
            raw: null_mut(),
            press: null_mut(),
            drag: null_mut(),
            release: null_mut(),
        };
        // SAFETY: a null allocator means the default one, and each pointer receives its handle.
        // When a later call fails, dropping `gesture` frees the earlier handles; null is allowed.
        unsafe {
            check(ghostty_selection_gesture_new(null(), &mut gesture.raw))?;
            for (event, kind) in [
                (
                    &mut gesture.press,
                    GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_PRESS,
                ),
                (&mut gesture.drag, GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_DRAG),
                (
                    &mut gesture.release,
                    GHOSTTY_SELECTION_GESTURE_EVENT_TYPE_RELEASE,
                ),
            ] {
                check(ghostty_selection_gesture_event_new(null(), event, kind))?;
            }
        }
        Ok(gesture)
    }

    /// Frees what the gesture tracks in `terminal`, which must be live.
    pub(crate) fn release(&mut self, terminal: ffi::GhosttyTerminal) {
        // SAFETY: the gesture is owned here, and is null afterwards so it is freed only once.
        unsafe { ffi::ghostty_selection_gesture_free(self.raw, terminal) };
        self.raw = null_mut();
    }
}

impl Drop for Gesture {
    fn drop(&mut self) {
        // SAFETY: each handle is owned here or null. A gesture still held was never used with a
        // terminal, because a terminal releases its gesture before it is freed.
        unsafe {
            ffi::ghostty_selection_gesture_event_free(self.press);
            ffi::ghostty_selection_gesture_event_free(self.drag);
            ffi::ghostty_selection_gesture_event_free(self.release);
            ffi::ghostty_selection_gesture_free(self.raw, null_mut());
        }
    }
}

impl Terminal {
    /// A press at a point in pixels from the grid's top left. `at` is a monotonic time, which
    /// tells a double click from two clicks.
    pub fn press_selection(&mut self, x: f64, y: f64, at: Duration) -> Result<(), Error> {
        use ffi::*;
        let event = self.gesture.press;
        let at = u64::try_from(at.as_nanos()).unwrap_or(u64::MAX);
        let distance = f64::from(self.size().cell_width);
        let interval = REPEAT_INTERVAL.as_nanos() as u64;
        set_event(
            event,
            GHOSTTY_SELECTION_GESTURE_EVENT_OPT_REPEAT_INTERVAL_NS,
            &interval,
        )?;
        set_event(event, GHOSTTY_SELECTION_GESTURE_EVENT_OPT_TIME_NS, &at)?;
        set_event(
            event,
            GHOSTTY_SELECTION_GESTURE_EVENT_OPT_REPEAT_DISTANCE,
            &distance,
        )?;
        self.point_event(event, x, y)?;
        let selection = self.apply_event(event)?;
        self.install(selection.as_ref())
    }

    /// Extends the selection to a point, and says whether the view should scroll.
    pub fn drag_selection(&mut self, x: f64, y: f64) -> Result<Autoscroll, Error> {
        use ffi::*;
        let event = self.gesture.drag;
        let size = self.size();
        let geometry = GhosttySelectionGestureGeometry {
            columns: u32::from(size.columns),
            cell_width: size.cell_width,
            padding_left: 0,
            screen_height: u32::from(size.rows) * size.cell_height,
        };
        set_event(
            event,
            GHOSTTY_SELECTION_GESTURE_EVENT_OPT_GEOMETRY,
            &geometry,
        )?;
        self.point_event(event, x, y)?;
        let selection = self.apply_event(event)?;
        self.install(selection.as_ref())?;
        self.autoscroll()
    }

    /// Ends the drag. The selection stays.
    pub fn release_selection(&mut self) -> Result<(), Error> {
        self.apply_event(self.gesture.release).map(|_| ())
    }

    pub fn clear_selection(&mut self) -> Result<(), Error> {
        // SAFETY: both handles are live.
        unsafe { ffi::ghostty_selection_gesture_reset(self.gesture.raw, self.raw()) };
        self.install(None)
    }

    /// Selects everything, scrollback included.
    pub fn select_all(&mut self) -> Result<(), Error> {
        let mut selection = no_selection();
        // SAFETY: the terminal is live and `selection` receives the result.
        let result = unsafe { ffi::ghostty_terminal_select_all(self.raw(), &mut selection) };
        if result == ffi::GHOSTTY_NO_VALUE {
            return Ok(());
        }
        check(result)?;
        self.install(Some(&selection))
    }

    /// The selected text as it should be copied: wrapped lines joined, trailing blanks dropped.
    pub fn selected_text(&self) -> Result<Option<String>, Error> {
        use ffi::*;
        let mut selection = no_selection();
        let data = GHOSTTY_TERMINAL_DATA_SELECTION;
        // SAFETY: the terminal is live and this data is a selection.
        let result = unsafe { ghostty_terminal_get(self.raw(), data, (&raw mut selection).cast()) };
        if result == GHOSTTY_NO_VALUE {
            return Ok(None);
        }
        check(result)?;
        let mut formatter = null_mut();
        // SAFETY: the terminal is live and outlives the formatter, which is freed below.
        check(unsafe { ghostty_formatter_terminal_new(null(), &mut formatter, self.raw()) })?;
        let (plain, yes) = (GHOSTTY_FORMATTER_FORMAT_PLAIN, true);
        let (mut text, mut length) = (null_mut(), 0);
        // SAFETY: the formatter is live, each option is given its documented type and copies it,
        // and the terminal has not changed since the selection was read.
        let result = unsafe {
            let set = |option, value| check(ghostty_formatter_set(formatter, option, value));
            set(GHOSTTY_FORMATTER_OPT_EMIT, (&raw const plain).cast())
                .and_then(|()| set(GHOSTTY_FORMATTER_OPT_UNWRAP, (&raw const yes).cast()))
                .and_then(|()| set(GHOSTTY_FORMATTER_OPT_TRIM, (&raw const yes).cast()))
                .and_then(|()| {
                    set(
                        GHOSTTY_FORMATTER_OPT_SELECTION,
                        (&raw const selection).cast(),
                    )
                })
                .and_then(|()| {
                    let (text, length) = (&mut text, &mut length);
                    check(ghostty_formatter_format_alloc(
                        formatter,
                        null(),
                        text,
                        length,
                    ))
                })
        };
        // SAFETY: the formatter is freed once, and nothing uses it afterwards.
        unsafe { ghostty_formatter_free(formatter) };
        result?;
        if text.is_null() {
            return Ok(Some(String::new()));
        }
        // SAFETY: the library allocated `length` bytes at `text` for us. They are copied, then
        // freed once with the allocator and length they came with.
        unsafe {
            let copied = String::from_utf8_lossy(std::slice::from_raw_parts(text, length)).into();
            ghostty_free(null(), text, length);
            Ok(Some(copied))
        }
    }

    /// Gives an event its position, and the visible cell nearest to it.
    fn point_event(
        &self,
        event: ffi::GhosttySelectionGestureEvent,
        x: f64,
        y: f64,
    ) -> Result<(), Error> {
        let size = self.size();
        let [x, y] = [x, y].map(|position| input::bounded(position as f32).into());
        // A cast from a float saturates, so a point outside the grid gives its edge.
        let column = ((x / f64::from(size.cell_width)) as u16).min(size.columns - 1);
        let row = ((y / f64::from(size.cell_height)) as u16).min(size.rows - 1);
        let cell = self.visible_cell(column, row).ok_or(Error::Refused(0))?;
        let position = ffi::GhosttySurfacePosition { x, y };
        set_event(event, ffi::GHOSTTY_SELECTION_GESTURE_EVENT_OPT_REF, &cell)?;
        set_event(
            event,
            ffi::GHOSTTY_SELECTION_GESTURE_EVENT_OPT_POSITION,
            &position,
        )
    }

    fn apply_event(
        &mut self,
        event: ffi::GhosttySelectionGestureEvent,
    ) -> Result<Option<ffi::GhosttySelection>, Error> {
        let mut selection = no_selection();
        // SAFETY: the handles are live, and the cell in the event was taken from this terminal
        // with no change to it since. A release event holds no cell.
        let result = unsafe {
            ffi::ghostty_selection_gesture_event(
                self.gesture.raw,
                self.raw(),
                event,
                &mut selection,
            )
        };
        if result == ffi::GHOSTTY_NO_VALUE {
            return Ok(None);
        }
        check(result)?;
        Ok(Some(selection))
    }

    /// Makes a selection the terminal's own, which the engine then keeps in place as text scrolls.
    fn install(&mut self, selection: Option<&ffi::GhosttySelection>) -> Result<(), Error> {
        let selection = selection.map_or(null(), std::ptr::from_ref);
        limits::set(self.raw(), ffi::GHOSTTY_TERMINAL_OPT_SELECTION, selection)
    }

    fn autoscroll(&self) -> Result<Autoscroll, Error> {
        let mut direction = ffi::GHOSTTY_SELECTION_GESTURE_AUTOSCROLL_NONE;
        // SAFETY: the handles are live and this data is an autoscroll direction.
        check(unsafe {
            ffi::ghostty_selection_gesture_get(
                self.gesture.raw,
                self.raw(),
                ffi::GHOSTTY_SELECTION_GESTURE_DATA_AUTOSCROLL,
                (&raw mut direction).cast(),
            )
        })?;
        Ok(match direction {
            ffi::GHOSTTY_SELECTION_GESTURE_AUTOSCROLL_UP => Autoscroll::Up,
            ffi::GHOSTTY_SELECTION_GESTURE_AUTOSCROLL_DOWN => Autoscroll::Down,
            _ => Autoscroll::None,
        })
    }
}

fn no_selection() -> ffi::GhosttySelection {
    // SAFETY: the struct is pointers, integers and a bool, and zero is its documented initial value.
    unsafe { std::mem::zeroed() }
}

/// Sets one event option. Every caller passes the option's documented type.
fn set_event<T>(
    event: ffi::GhosttySelectionGestureEvent,
    option: ffi::GhosttySelectionGestureEventOption,
    value: &T,
) -> Result<(), Error> {
    let value = std::ptr::from_ref(value).cast();
    // SAFETY: the event is live and copies the value.
    check(unsafe { ffi::ghostty_selection_gesture_event_set(event, option, value) })
}
