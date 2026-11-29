//! What an engine thread does with its terminal: a trait, so that tests can stand in an engine
//! that blocks or fails, and Ghostty's engine behind it.
use super::limits;
use ghostty_vt::{
    Autoscroll, Cell, Cursor, Damage, Error, Key, KeyAction, KeyInput, Modifiers, MouseAction,
    MouseButton, MouseInput, Pasted, Rgb, Screen, Scroll, Size, Terminal, Theme,
};
use std::{ops::Range, sync::Arc, time::Duration};

/// One row as it is drawn. Rows that did not change are shared between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Row {
    pub(crate) text: String,
    pub(crate) cells: Vec<Cell>,
    pub(crate) selected: Option<Range<u16>>,
}

/// A finished copy of the screen, all the window ever draws from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Frame {
    pub(crate) rows: Vec<Arc<Row>>,
    pub(crate) size: Size,
    pub(crate) cursor: Option<Cursor>,
    pub(crate) cursor_color: Option<Rgb>,
    pub(crate) foreground: Rgb,
    pub(crate) background: Rgb,
    /// The program takes the mouse, so a click goes to it and Shift selects.
    pub(crate) wants_mouse: bool,
    /// The link under the cell the pointer was last asked about.
    pub(crate) link: Option<Link>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) at: (u16, u16),
    pub(crate) destination: String,
}

/// A key the human pressed.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Press {
    pub(crate) action: KeyAction,
    /// GPUI's name for it.
    pub(crate) key: String,
    pub(crate) modifiers: Modifiers,
    pub(crate) text: String,
}

/// What the window asks of the engine, in the order asked.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Request {
    Key(Press),
    /// Text an input method settled on.
    Text(String),
    Paste {
        text: String,
        confirmed: bool,
    },
    Mouse {
        action: MouseAction,
        button: Option<MouseButton>,
        held: bool,
        modifiers: Modifiers,
        at: (f32, f32),
    },
    /// Rows, up when negative, at a point for a program that takes the mouse.
    Wheel {
        rows: i32,
        modifiers: Modifiers,
        at: (f32, f32),
    },
    Select {
        at: (f64, f64),
        time: Duration,
    },
    EndSelection,
    SelectAll,
    Copy,
    Focus(bool),
}

/// What the engine tells the window besides the frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Event {
    Copied(String),
    /// The paste could run a command; ask the human before sending it again, confirmed.
    ConfirmPaste(String),
    /// The shell is not reading what is typed.
    InputRefused,
    /// The shell ended by itself.
    Exited,
    /// The engine failed, so its terminal was dropped.
    Failed,
}

/// What a request led to: bytes for the shell, and news for the window.
#[derive(Default)]
pub(crate) struct Outcome {
    pub(crate) input: Vec<u8>,
    pub(crate) event: Option<Event>,
}

impl From<Vec<u8>> for Outcome {
    fn from(input: Vec<u8>) -> Self {
        Self { input, event: None }
    }
}

pub(crate) trait Engine: Send {
    /// Parses output, returning what the engine answers to it.
    fn feed(&mut self, output: &[u8]) -> Result<Vec<u8>, Error>;
    fn apply(&mut self, request: Request) -> Result<Outcome, Error>;
    fn resize(&mut self, size: Size) -> Result<(Size, Vec<u8>), Error>;
    /// Extends the selection, which the pointer does more often than the engine needs to hear.
    fn drag(&mut self, at: (f64, f64)) -> Result<(), Error>;
    /// The pointer is over a cell with ⌘ held, or no longer.
    fn point(&mut self, at: Option<(u16, u16)>) -> Result<(), Error>;
    fn frame(&mut self) -> Result<Frame, Error>;
}

impl Engine for Box<dyn Engine> {
    fn feed(&mut self, output: &[u8]) -> Result<Vec<u8>, Error> {
        (**self).feed(output)
    }
    fn apply(&mut self, request: Request) -> Result<Outcome, Error> {
        (**self).apply(request)
    }
    fn resize(&mut self, size: Size) -> Result<(Size, Vec<u8>), Error> {
        (**self).resize(size)
    }
    fn drag(&mut self, at: (f64, f64)) -> Result<(), Error> {
        (**self).drag(at)
    }
    fn point(&mut self, at: Option<(u16, u16)>) -> Result<(), Error> {
        (**self).point(at)
    }
    fn frame(&mut self) -> Result<Frame, Error> {
        (**self).frame()
    }
}

/// Ghostty's engine, with the rows it last drew.
pub(crate) struct Ghostty {
    terminal: Terminal,
    screen: Screen,
    rows: Vec<Arc<Row>>,
    pointed: Option<(u16, u16)>,
}

impl Ghostty {
    pub(crate) fn new(size: Size, theme: &Theme) -> Result<Self, Error> {
        let mut terminal = Terminal::new(bounded(size))?;
        terminal.set_theme(theme)?;
        Ok(Self {
            terminal,
            screen: Screen::new()?,
            rows: Vec::new(),
            pointed: None,
        })
    }

    fn key(&mut self, press: &Press) -> Result<Vec<u8>, Error> {
        // GPUI gives Control with a shifted symbol as that symbol, and no Shift.
        let symbol = single(&press.key).filter(|_| press.modifiers.control);
        let shifted = symbol.and_then(unshifted);
        let unshifted = shifted.or_else(|| single(&press.key));
        let name = shifted.map_or_else(|| press.key.clone(), String::from);
        let text = if shifted.is_some() {
            &press.key
        } else {
            &press.text
        };
        let shift = press.modifiers.shift || shifted.is_some();
        let typed = !text.is_empty();
        let sent = self.terminal.key(&KeyInput {
            action: press.action,
            key: Key::named(&name),
            modifiers: Modifiers {
                shift,
                ..press.modifiers
            },
            // The layout used these up to make the text.
            consumed: Modifiers {
                shift: shift && typed,
                option: press.modifiers.option && typed && !press.modifiers.control,
                ..Modifiers::default()
            },
            text,
            unshifted,
            composing: false,
        })?;
        if !sent.is_empty() {
            self.terminal.scroll(Scroll::ToBottom)?;
        }
        Ok(sent)
    }

    fn wheel(
        &mut self,
        rows: i32,
        modifiers: Modifiers,
        (x, y): (f32, f32),
    ) -> Result<Vec<u8>, Error> {
        let up = rows < 0;
        let times = rows.unsigned_abs().min(u32::from(limits::ROWS));
        let mut sent = Vec::new();
        if self.terminal.wants_mouse()? && !modifiers.shift {
            let button = if up {
                MouseButton::WheelUp
            } else {
                MouseButton::WheelDown
            };
            let turn = MouseInput {
                action: MouseAction::Press,
                button: Some(button),
                held: false,
                modifiers,
                x,
                y,
            };
            for _ in 0..times {
                sent.extend(self.terminal.mouse(&turn)?);
            }
        } else if self.terminal.wheel_sends_arrows()? {
            let key = KeyInput {
                key: Key::named(if up { "up" } else { "down" }),
                ..KeyInput::default()
            };
            for _ in 0..times {
                sent.extend(self.terminal.key(&key)?);
            }
        } else {
            self.terminal.scroll(Scroll::By(rows as isize))?;
        }
        Ok(sent)
    }

    fn link(&self) -> Option<Link> {
        let (column, row) = self.pointed?;
        let destination = (self.terminal.link_at(column, row))
            .or_else(|| self.screen.printed_link(column, row))?;
        let at = (column, row);
        Some(Link { at, destination })
    }
}

impl Engine for Ghostty {
    fn feed(&mut self, output: &[u8]) -> Result<Vec<u8>, Error> {
        self.terminal.feed(output)
    }

    fn apply(&mut self, request: Request) -> Result<Outcome, Error> {
        Ok(match request {
            Request::Key(press) => self.key(&press)?.into(),
            Request::Text(text) => self
                .key(&Press {
                    text,
                    ..Press::default()
                })?
                .into(),
            Request::Paste { text, confirmed } if !confirmed => match self.terminal.paste(&text)? {
                Pasted::Bytes(bytes) => bytes.into(),
                Pasted::NeedsConfirmation => Outcome {
                    event: Some(Event::ConfirmPaste(text)),
                    ..Outcome::default()
                },
            },
            Request::Paste { text, .. } => self.terminal.paste_anyway(&text)?.into(),
            Request::Mouse {
                action,
                button,
                held,
                modifiers,
                at: (x, y),
            } => (self.terminal)
                .mouse(&MouseInput {
                    action,
                    button,
                    held,
                    modifiers,
                    x,
                    y,
                })?
                .into(),
            Request::Wheel {
                rows,
                modifiers,
                at,
            } => self.wheel(rows, modifiers, at)?.into(),
            Request::Select { at: (x, y), time } => {
                self.terminal.press_selection(x, y, time)?;
                Outcome::default()
            }
            Request::EndSelection => {
                self.terminal.release_selection()?;
                Outcome::default()
            }
            Request::SelectAll => {
                self.terminal.select_all()?;
                Outcome::default()
            }
            Request::Copy => Outcome {
                event: (self.terminal.selected_text()?)
                    .filter(|text| !text.is_empty())
                    .map(Event::Copied),
                ..Outcome::default()
            },
            Request::Focus(gained) => self.terminal.focus(gained)?.into(),
        })
    }

    fn resize(&mut self, size: Size) -> Result<(Size, Vec<u8>), Error> {
        let used = self.terminal.resize(bounded(size))?;
        Ok((used, self.terminal.take_replies()))
    }

    fn drag(&mut self, (x, y): (f64, f64)) -> Result<(), Error> {
        match self.terminal.drag_selection(x, y)? {
            Autoscroll::None => Ok(()),
            Autoscroll::Up => self.terminal.scroll(Scroll::By(-1)),
            Autoscroll::Down => self.terminal.scroll(Scroll::By(1)),
        }
    }

    fn point(&mut self, at: Option<(u16, u16)>) -> Result<(), Error> {
        self.pointed = at;
        Ok(())
    }

    fn frame(&mut self) -> Result<Frame, Error> {
        let damage = self.screen.update(&mut self.terminal)?;
        self.rows.resize_with(self.screen.rows.len(), Arc::default);
        if damage != Damage::Nothing {
            for (kept, row) in self.rows.iter_mut().zip(&self.screen.rows) {
                if row.changed {
                    *kept = Arc::new(Row {
                        text: row.text.clone(),
                        cells: row.cells.clone(),
                        selected: row.selected.clone(),
                    });
                }
            }
        }
        Ok(Frame {
            rows: self.rows.clone(),
            size: self.terminal.size(),
            cursor: self.screen.cursor,
            cursor_color: self.screen.cursor_color,
            foreground: self.screen.foreground,
            background: self.screen.background,
            wants_mouse: self.terminal.wants_mouse()?,
            link: self.link(),
        })
    }
}

fn single(key: &str) -> Option<char> {
    let mut characters = key.chars();
    characters.next().filter(|_| characters.next().is_none())
}

/// The key of a US keyboard that types with Shift one of the symbols Control means something with.
fn unshifted(symbol: char) -> Option<char> {
    const SHIFTED: &str = "~@^_{}|?";
    const PLAIN: &str = "`26-[]\\/";
    let index = SHIFTED.find(symbol)?;
    PLAIN[index..].chars().next()
}

/// A size within the pane's own limits, which are tighter than the engine's.
pub(crate) fn bounded(size: Size) -> Size {
    Size {
        columns: size.columns.clamp(2, limits::COLUMNS),
        rows: size.rows.clamp(1, limits::ROWS),
        ..size
    }
}
