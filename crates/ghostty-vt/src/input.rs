//! Keys, the mouse and focus, as the bytes the running program expects.

use crate::{Error, Size, Terminal, check, ffi};
use std::ptr::{null, null_mut};

/// A physical key, by the name GPUI gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key(ffi::GhosttyKey);

impl Key {
    /// A letter, digit or punctuation key by its unshifted character, or a key such as `enter`,
    /// `left` or `f5`.
    pub fn named(name: &str) -> Option<Self> {
        use ffi::*;
        let mut characters = name.chars();
        if let (Some(character), None) = (characters.next(), characters.next()) {
            return Self::character(character);
        }
        let function = name.strip_prefix('f').and_then(|n| n.parse::<u32>().ok());
        Some(Key(match name {
            "backspace" => GHOSTTY_KEY_BACKSPACE,
            "delete" => GHOSTTY_KEY_DELETE,
            "down" => GHOSTTY_KEY_ARROW_DOWN,
            "end" => GHOSTTY_KEY_END,
            "enter" => GHOSTTY_KEY_ENTER,
            "escape" => GHOSTTY_KEY_ESCAPE,
            "home" => GHOSTTY_KEY_HOME,
            "insert" => GHOSTTY_KEY_INSERT,
            "left" => GHOSTTY_KEY_ARROW_LEFT,
            "pagedown" => GHOSTTY_KEY_PAGE_DOWN,
            "pageup" => GHOSTTY_KEY_PAGE_UP,
            "right" => GHOSTTY_KEY_ARROW_RIGHT,
            "space" => GHOSTTY_KEY_SPACE,
            "tab" => GHOSTTY_KEY_TAB,
            "up" => GHOSTTY_KEY_ARROW_UP,
            _ => match function? {
                number @ 1..=20 => GHOSTTY_KEY_F1 + number - 1,
                _ => return None,
            },
        }))
    }

    fn character(character: char) -> Option<Self> {
        use ffi::*;
        Some(Key(match character {
            'a'..='z' => GHOSTTY_KEY_A + (character as u32 - 'a' as u32),
            '0'..='9' => GHOSTTY_KEY_DIGIT_0 + (character as u32 - '0' as u32),
            ' ' => GHOSTTY_KEY_SPACE,
            '`' => GHOSTTY_KEY_BACKQUOTE,
            '\\' => GHOSTTY_KEY_BACKSLASH,
            '[' => GHOSTTY_KEY_BRACKET_LEFT,
            ']' => GHOSTTY_KEY_BRACKET_RIGHT,
            ',' => GHOSTTY_KEY_COMMA,
            '=' => GHOSTTY_KEY_EQUAL,
            '-' => GHOSTTY_KEY_MINUS,
            '.' => GHOSTTY_KEY_PERIOD,
            '\'' => GHOSTTY_KEY_QUOTE,
            ';' => GHOSTTY_KEY_SEMICOLON,
            '/' => GHOSTTY_KEY_SLASH,
            _ => return None,
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub option: bool,
    pub command: bool,
}

impl Modifiers {
    fn bits(self) -> ffi::GhosttyMods {
        let bit = |on, bit: u32| if on { bit as ffi::GhosttyMods } else { 0 };
        bit(self.shift, ffi::GHOSTTY_MODS_SHIFT)
            | bit(self.control, ffi::GHOSTTY_MODS_CTRL)
            | bit(self.option, ffi::GHOSTTY_MODS_ALT)
            | bit(self.command, ffi::GHOSTTY_MODS_SUPER)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyAction {
    #[default]
    Press,
    Repeat,
    Release,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct KeyInput<'a> {
    pub action: KeyAction,
    /// `None` for a key the engine does not know, which then only types its text.
    pub key: Option<Key>,
    pub modifiers: Modifiers,
    /// Modifiers the keyboard layout used up to produce `text`.
    pub consumed: Modifiers,
    /// What the key types, if anything.
    pub text: &'a str,
    /// What the key types with no modifier.
    pub unshifted: Option<char>,
    /// An input method is composing, so the key is its own business.
    pub composing: bool,
}

impl KeyInput<'_> {
    /// The control character of a key the engine sends none for: the ones that Tab, Return and
    /// Escape send too, and those of symbols that take Shift.
    fn missing_control(&self) -> Option<u8> {
        let mut typed = self.text.chars();
        let typed = (typed.next()).filter(|c| typed.next().is_none() && !c.is_control());
        let bracket = self.key.is_some() && self.key == Key::named("[");
        let typed = bracket.then_some('[').or(typed);
        let code = match typed.or(self.unshifted)? {
            'i' if !self.modifiers.shift => 0x09,
            'm' if !self.modifiers.shift => 0x0d,
            '[' | '{' => 0x1b,
            '@' => 0x00,
            '|' => 0x1c,
            '}' => 0x1d,
            '~' => 0x1e,
            '?' => 0x7f,
            _ => return None,
        };
        self.modifiers.control.then_some(code)
    }
}

const CONTROL_X: u8 = 0x18;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Move,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
}

#[derive(Debug, Clone, Copy)]
pub struct MouseInput {
    pub action: MouseAction,
    pub button: Option<MouseButton>,
    /// Whether any button is held, which some programs need for a move.
    pub held: bool,
    pub modifiers: Modifiers,
    /// Pixels from the grid's top left.
    pub x: f32,
    pub y: f32,
}

/// The engine's encoders and the event values they are given, reused for every event.
pub(crate) struct Encoders {
    key: ffi::GhosttyKeyEncoder,
    key_event: ffi::GhosttyKeyEvent,
    mouse: ffi::GhosttyMouseEncoder,
    mouse_event: ffi::GhosttyMouseEvent,
}

impl Encoders {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut encoders = Encoders {
            key: null_mut(),
            key_event: null_mut(),
            mouse: null_mut(),
            mouse_event: null_mut(),
        };
        // SAFETY: a null allocator means the default one, and each pointer receives its handle.
        // When a later call fails, dropping `encoders` frees the earlier handles; null is allowed.
        unsafe {
            check(ffi::ghostty_key_encoder_new(null(), &mut encoders.key))?;
            check(ffi::ghostty_key_event_new(null(), &mut encoders.key_event))?;
            check(ffi::ghostty_mouse_encoder_new(null(), &mut encoders.mouse))?;
            check(ffi::ghostty_mouse_event_new(
                null(),
                &mut encoders.mouse_event,
            ))?;
        }
        let option = ffi::GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL;
        let once_per_cell = true;
        // SAFETY: the encoder is live and this option takes a bool, which is copied.
        unsafe {
            ffi::ghostty_mouse_encoder_set(
                encoders.mouse,
                option,
                (&raw const once_per_cell).cast(),
            );
        }
        Ok(encoders)
    }

    pub(crate) fn resize(&mut self, size: Size) {
        let size = ffi::GhosttyMouseEncoderSize {
            size: size_of::<ffi::GhosttyMouseEncoderSize>(),
            screen_width: u32::from(size.columns) * size.cell_width,
            screen_height: u32::from(size.rows) * size.cell_height,
            cell_width: size.cell_width,
            cell_height: size.cell_height,
            padding_top: 0,
            padding_bottom: 0,
            padding_right: 0,
            padding_left: 0,
        };
        let option = ffi::GHOSTTY_MOUSE_ENCODER_OPT_SIZE;
        // SAFETY: the encoder is live and this option takes the sized struct, which is copied.
        unsafe { ffi::ghostty_mouse_encoder_set(self.mouse, option, (&raw const size).cast()) };
    }
}

impl Drop for Encoders {
    fn drop(&mut self) {
        // SAFETY: each handle is owned here or null, which these accept.
        unsafe {
            ffi::ghostty_mouse_event_free(self.mouse_event);
            ffi::ghostty_mouse_encoder_free(self.mouse);
            ffi::ghostty_key_event_free(self.key_event);
            ffi::ghostty_key_encoder_free(self.key);
        }
    }
}

impl Terminal {
    /// The bytes for a key, empty when it sends nothing.
    pub fn key(&mut self, input: &KeyInput<'_>) -> Result<Vec<u8>, Error> {
        // Ctrl-X stands in for such a key, so that the engine's modes and the other modifiers still
        // decide, and where that sends a control character, the key's own takes its place.
        if let Some(code) = input.missing_control() {
            let mut bytes = self.encode_key(&KeyInput {
                key: Key::named("x"),
                text: "x",
                unshifted: Some('x'),
                consumed: Modifiers::default(),
                ..*input
            })?;
            if bytes.pop() == Some(CONTROL_X) {
                bytes.push(code);
                return Ok(bytes);
            }
        }
        self.encode_key(input)
    }

    fn encode_key(&mut self, input: &KeyInput<'_>) -> Result<Vec<u8>, Error> {
        let Encoders {
            key,
            key_event: event,
            ..
        } = self.encoders;
        // The engine wants typed text only; a control character comes from the key itself.
        let text = if input.text.chars().any(char::is_control) {
            ""
        } else {
            input.text
        };
        let text = ffi::GhosttyString {
            ptr: text.as_ptr(),
            len: text.len(),
        };
        let action = match input.action {
            KeyAction::Press => ffi::GHOSTTY_KEY_ACTION_PRESS,
            KeyAction::Repeat => ffi::GHOSTTY_KEY_ACTION_REPEAT,
            KeyAction::Release => ffi::GHOSTTY_KEY_ACTION_RELEASE,
        };
        let code = input.key.map_or(ffi::GHOSTTY_KEY_UNIDENTIFIED, |key| key.0);
        let unshifted = input.unshifted.map_or(0, u32::from);
        // SAFETY: the handles are live, and the event's borrowed text outlives the encoding below.
        unsafe {
            ffi::ghostty_key_encoder_set_from_terminal(key, self.raw());
            check(ffi::ghostty_key_event_set_action(event, action))?;
            check(ffi::ghostty_key_event_set_key(event, code))?;
            check(ffi::ghostty_key_event_set_mods(
                event,
                input.modifiers.bits(),
            ))?;
            check(ffi::ghostty_key_event_set_consumed_mods(
                event,
                input.consumed.bits(),
            ))?;
            check(ffi::ghostty_key_event_set_unshifted_codepoint(
                event, unshifted,
            ))?;
            check(ffi::ghostty_key_event_set_composing(event, input.composing))?;
            check(ffi::ghostty_key_event_set_utf8(event, text))?;
        }
        encoded(|buffer, capacity, length| {
            // SAFETY: the handles are live and the buffer is valid for its capacity.
            unsafe { ffi::ghostty_key_encoder_encode(key, event, buffer, capacity, length) }
        })
    }

    /// The bytes for a mouse event, empty when the program does not want it.
    pub fn mouse(&mut self, input: &MouseInput) -> Result<Vec<u8>, Error> {
        use ffi::*;
        let Encoders {
            mouse,
            mouse_event: event,
            ..
        } = self.encoders;
        let action = match input.action {
            MouseAction::Press => GHOSTTY_MOUSE_ACTION_PRESS,
            MouseAction::Release => GHOSTTY_MOUSE_ACTION_RELEASE,
            MouseAction::Move => GHOSTTY_MOUSE_ACTION_MOTION,
        };
        let button = input.button.map(|button| match button {
            MouseButton::Left => GHOSTTY_MOUSE_BUTTON_LEFT,
            MouseButton::Right => GHOSTTY_MOUSE_BUTTON_RIGHT,
            MouseButton::Middle => GHOSTTY_MOUSE_BUTTON_MIDDLE,
            MouseButton::WheelUp => GHOSTTY_MOUSE_BUTTON_FOUR,
            MouseButton::WheelDown => GHOSTTY_MOUSE_BUTTON_FIVE,
            MouseButton::WheelLeft => GHOSTTY_MOUSE_BUTTON_SIX,
            MouseButton::WheelRight => GHOSTTY_MOUSE_BUTTON_SEVEN,
        });
        let position = GhosttyMousePosition {
            x: bounded(input.x),
            y: bounded(input.y),
        };
        let held = (&raw const input.held).cast();
        // SAFETY: the handles are live, and the held option takes a bool, which is copied.
        unsafe {
            ghostty_mouse_encoder_set_from_terminal(mouse, self.raw());
            ghostty_mouse_encoder_set(mouse, GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED, held);
            check(ghostty_mouse_event_set_action(event, action))?;
            check(match button {
                Some(button) => ghostty_mouse_event_set_button(event, button),
                None => ghostty_mouse_event_clear_button(event),
            })?;
            check(ghostty_mouse_event_set_mods(event, input.modifiers.bits()))?;
            check(ghostty_mouse_event_set_position(event, position))?;
        }
        encoded(|buffer, capacity, length| {
            // SAFETY: the handles are live and the buffer is valid for its capacity.
            unsafe { ghostty_mouse_encoder_encode(mouse, event, buffer, capacity, length) }
        })
    }

    /// The bytes that tell the program its terminal gained or lost focus, empty when it did not ask.
    pub fn focus(&mut self, gained: bool) -> Result<Vec<u8>, Error> {
        if !self.wants_focus()? {
            return Ok(Vec::new());
        }
        let event = if gained {
            ffi::GHOSTTY_FOCUS_GAINED
        } else {
            ffi::GHOSTTY_FOCUS_LOST
        };
        encoded(|buffer, capacity, length| {
            // SAFETY: the buffer is valid for its capacity.
            unsafe { ffi::ghostty_focus_encode(event, buffer, capacity, length) }
        })
    }
}

/// A pointer position the engine can convert to an integer: the release library does not check.
pub(crate) fn bounded(position: f32) -> f32 {
    const FURTHEST: f32 = 1_000_000.0;
    if position.is_nan() {
        return 0.0;
    }
    position.clamp(-FURTHEST, FURTHEST)
}

/// Runs an encoder with a buffer that fits nearly everything, and again with the size it asks for.
fn encoded(
    encode: impl Fn(*mut u8, usize, *mut usize) -> ffi::GhosttyResult,
) -> Result<Vec<u8>, Error> {
    let mut bytes = vec![0; 128];
    let mut length = 0;
    let mut result = encode(bytes.as_mut_ptr(), bytes.len(), &mut length);
    if result == ffi::GHOSTTY_OUT_OF_SPACE {
        bytes.resize(length, 0);
        result = encode(bytes.as_mut_ptr(), bytes.len(), &mut length);
    }
    check(result)?;
    bytes.truncate(length);
    Ok(bytes)
}
