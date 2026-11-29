use crate::input::Encoders;
use crate::selection::Gesture;
use crate::{Error, check, ffi, limits, untrusted};
use std::ffi::c_void;
use std::ptr::null;

/// Output is parsed in pieces of this size, with the memory ceiling checked after each.
const PIECE: usize = 16 << 10;
const KITTY_CLIPBOARD_REPLY: &[u8] = b"\x1b]5522;";
/// The longest link or title the engine is asked for.
const LONGEST_STRING: usize = 4096;
// The release library is built without overflow checks, so sizes and distances are bounded before
// they reach it.
const LARGEST_CELL: u32 = 1000;
const FURTHEST_SCROLL: isize = 10_000_000;

const FOCUS_EVENTS: ffi::GhosttyMode = 1004;
const ALTERNATE_SCROLL: ffi::GhosttyMode = 1007;
/// Lets mode 3 change the number of columns.
const ALLOW_COLUMN_MODE: ffi::GhosttyMode = 40;
const BRACKETED_PASTE: ffi::GhosttyMode = 2004;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
    pub cell_width: u32,
    pub cell_height: u32,
}

impl Size {
    fn clamped(self) -> Self {
        Size {
            columns: self
                .columns
                .clamp(*limits::COLUMNS.start(), *limits::COLUMNS.end()),
            rows: self.rows.clamp(*limits::ROWS.start(), *limits::ROWS.end()),
            cell_width: self.cell_width.clamp(1, LARGEST_CELL),
            cell_height: self.cell_height.clamp(1, LARGEST_CELL),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl From<Rgb> for ffi::GhosttyColorRgb {
    fn from(Rgb(r, g, b): Rgb) -> Self {
        ffi::GhosttyColorRgb { r, g, b }
    }
}

/// The colors a program starts with. It can change them for its own output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    pub ansi: [Rgb; 16],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    /// Rows, up when negative.
    By(isize),
    ToRow(usize),
    ToTop,
    ToBottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scrollbar {
    pub total_rows: u64,
    pub first_row: u64,
    pub visible_rows: u64,
}

/// One terminal: its screen, its scrollback and the modes programs set.
pub struct Terminal {
    raw: ffi::GhosttyTerminal,
    /// Written by the engine's callback while it parses. A raw pointer, because the engine holds
    /// a copy of it for the terminal's lifetime.
    replies: *mut Vec<u8>,
    size: Size,
    pub(crate) encoders: Encoders,
    pub(crate) gesture: Gesture,
}

// SAFETY: libghostty-vt has no thread affinity; it only forbids concurrent calls on one handle.
// Every handle here is owned by this value, and no method takes `&self` while another can run,
// because the raw pointers keep the type from being `Sync`.
unsafe impl Send for Terminal {}

impl Terminal {
    pub fn new(size: Size) -> Result<Self, Error> {
        let size = size.clamped();
        let encoders = Encoders::new()?;
        let gesture = Gesture::new()?;
        let mut raw = std::ptr::null_mut();
        // SAFETY: a null allocator means the default one, and `raw` receives the handle.
        check(unsafe { ffi::ghostty_terminal_new(null(), &mut raw, size.columns, size.rows) })?;
        let mut terminal = Terminal {
            raw,
            replies: Box::into_raw(Box::default()),
            size,
            encoders,
            gesture,
        };
        limits::apply(raw)?;
        let callback: ffi::GhosttyTerminalWritePtyFn = Some(keep_reply);
        let callback = callback.map_or(null(), |function| function as *const c_void);
        limits::set(raw, ffi::GHOSTTY_TERMINAL_OPT_USERDATA, terminal.replies)?;
        limits::set(raw, ffi::GHOSTTY_TERMINAL_OPT_WRITE_PTY, callback)?;
        terminal.resize(size)?;
        Ok(terminal)
    }

    /// Parses output from the shell, and returns what the engine answers to it, such as a cursor
    /// position report, for the caller to write to the shell. The caller must not wait for that
    /// write: a program that asks may never read.
    ///
    /// The time is proportional to `output`, so keep it small and off the main thread.
    pub fn feed(&mut self, output: &[u8]) -> Result<Vec<u8>, Error> {
        for piece in output.chunks(PIECE) {
            // A program can turn column mode on only with a sequence that ends in `h`.
            for part in piece.split_inclusive(|&byte| byte == b'h') {
                // SAFETY: the terminal is live and `part` is valid for the call. The callback this
                // may run only touches `replies`, which nothing borrows here.
                unsafe { ffi::ghostty_terminal_vt_write(self.raw, part.as_ptr(), part.len()) };
                if part.ends_with(b"h") {
                    self.refuse_column_mode()?;
                }
            }
            limits::enforce_memory(self.raw)?;
        }
        self.restore_size()?;
        Ok(self.take_replies())
    }

    /// Answers waiting for the shell. [`Terminal::feed`] returns its own; a resize can leave one,
    /// because a program can ask to be told of it.
    pub fn take_replies(&mut self) -> Vec<u8> {
        // SAFETY: `replies` is the live box made in `new`; the engine writes to it only in a call.
        std::mem::take(unsafe { &mut *self.replies })
    }

    /// Resizes the grid, to a size within the limits. Returns the size used, for the shell. The
    /// shell is then due [`Terminal::take_replies`].
    pub fn resize(&mut self, size: Size) -> Result<Size, Error> {
        let size = size.clamped();
        let Size {
            columns,
            rows,
            cell_width,
            cell_height,
        } = size;
        check(
            // SAFETY: the terminal is live and the sizes are within bounds and not zero.
            unsafe {
                ffi::ghostty_terminal_resize(self.raw, columns, rows, cell_width, cell_height)
            },
        )?;
        self.size = size;
        self.encoders.resize(size);
        limits::enforce_memory(self.raw)?;
        Ok(size)
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// The window decides the size, so a program cannot allow itself to set the columns (DECCOLM).
    fn refuse_column_mode(&mut self) -> Result<(), Error> {
        if !self.mode(ALLOW_COLUMN_MODE)? {
            return Ok(());
        }
        let off = ffi::GhosttyTerminalModeConfig {
            mode: ALLOW_COLUMN_MODE,
            value: false,
        };
        limits::set(self.raw, ffi::GHOSTTY_TERMINAL_OPT_MODE, &off)
    }

    /// One sequence can allow and set the columns at once. The history is then dropped, so that
    /// repeating it does not reflow it each time.
    fn restore_size(&mut self) -> Result<(), Error> {
        let columns: u16 = self.get(ffi::GHOSTTY_TERMINAL_DATA_COLS, 0)?;
        let rows: u16 = self.get(ffi::GHOSTTY_TERMINAL_DATA_ROWS, 0)?;
        if (columns, rows) != (self.size.columns, self.size.rows) {
            limits::drop_history(self.raw)?;
            self.resize(self.size)?;
        }
        Ok(())
    }

    pub fn set_theme(&mut self, theme: &Theme) -> Result<(), Error> {
        let rgb = ffi::GhosttyColorRgb { r: 0, g: 0, b: 0 };
        let mut palette = [rgb; 256];
        // SAFETY: the function fills exactly 256 entries.
        unsafe { ffi::ghostty_color_palette_default(palette.as_mut_ptr()) };
        for (entry, color) in palette.iter_mut().zip(theme.ansi) {
            *entry = color.into();
        }
        for (option, color) in [
            (ffi::GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, theme.foreground),
            (ffi::GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, theme.background),
            (ffi::GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, theme.cursor),
        ] {
            limits::set(self.raw, option, &ffi::GhosttyColorRgb::from(color))?;
        }
        let option = ffi::GHOSTTY_TERMINAL_OPT_COLOR_PALETTE;
        limits::set(self.raw, option, palette.as_ptr())
    }

    pub fn scroll(&mut self, scroll: Scroll) -> Result<(), Error> {
        use ffi::*;
        // The whole union is set before the field in use, so none of it is uninitialized.
        let mut value = GhosttyTerminalScrollViewportValue { _padding: [0; 2] };
        let tag = match scroll {
            Scroll::By(delta) => {
                value.delta = delta.clamp(-FURTHEST_SCROLL, FURTHEST_SCROLL);
                GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA
            }
            Scroll::ToRow(row) => {
                value.row = row;
                GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW
            }
            Scroll::ToTop => GHOSTTY_TERMINAL_SCROLL_VIEWPORT_TOP,
            Scroll::ToBottom => GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM,
        };
        let behavior = GhosttyTerminalScrollViewport { tag, value };
        // SAFETY: the terminal is live and the tag matches the field that was set.
        check(unsafe { ghostty_terminal_scroll_viewport(self.raw, behavior) })
    }

    pub fn scrollbar(&self) -> Result<Scrollbar, Error> {
        let empty = ffi::GhosttyTerminalScrollbar {
            total: 0,
            offset: 0,
            len: 0,
        };
        let bar = self.get(ffi::GHOSTTY_TERMINAL_DATA_SCROLLBAR, empty)?;
        Ok(Scrollbar {
            total_rows: bar.total,
            first_row: bar.offset,
            visible_rows: bar.len,
        })
    }

    /// The title the program set, made safe to show. Empty when it set none.
    pub fn title(&self) -> Result<String, Error> {
        let empty = ffi::GhosttyString {
            ptr: null(),
            len: 0,
        };
        let title = self.get(ffi::GHOSTTY_TERMINAL_DATA_TITLE, empty)?;
        if title.ptr.is_null() {
            return Ok(String::new());
        }
        // SAFETY: the string is valid until the terminal changes, and it is copied before that.
        let bytes = unsafe { std::slice::from_raw_parts(title.ptr, title.len) };
        Ok(untrusted::title(&String::from_utf8_lossy(bytes)))
    }

    /// The `http` or `https` link (OSC 8) under a visible cell, if any.
    pub fn link_at(&self, column: u16, row: u16) -> Option<String> {
        let cell = self.visible_cell(column, row)?;
        let mut uri = vec![0; LONGEST_STRING];
        let mut length = 0;
        // SAFETY: the reference was just taken and nothing changed the terminal since; the buffer
        // and its length match.
        let result = unsafe {
            ffi::ghostty_grid_ref_hyperlink_uri(&cell, uri.as_mut_ptr(), uri.len(), &mut length)
        };
        check(result).ok()?;
        untrusted::web_link(std::str::from_utf8(uri.get(..length)?).ok()?)
    }

    /// A reference to a visible cell. It is valid only until the terminal next changes.
    pub(crate) fn visible_cell(&self, column: u16, row: u16) -> Option<ffi::GhosttyGridRef> {
        let mut value = ffi::GhosttyPointValue { _padding: [0; 2] };
        value.coordinate = ffi::GhosttyPointCoordinate {
            x: column,
            y: u32::from(row),
        };
        let point = ffi::GhosttyPoint {
            tag: ffi::GHOSTTY_POINT_TAG_VIEWPORT,
            value,
        };
        // SAFETY: the struct is a pointer and integers, and zero is its documented initial value.
        let mut cell = unsafe { std::mem::zeroed() };
        // SAFETY: the terminal is live; a point outside the grid is refused, not read.
        check(unsafe { ffi::ghostty_terminal_grid_ref(self.raw, point, &mut cell) }).ok()?;
        Some(cell)
    }

    /// Whether the program asked for mouse events, which then go to it instead of selecting.
    pub fn wants_mouse(&self) -> Result<bool, Error> {
        self.get(ffi::GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING, false)
    }

    /// Whether the wheel sends arrow keys, as in a pager on the alternate screen.
    pub fn wheel_sends_arrows(&self) -> Result<bool, Error> {
        let primary = ffi::GHOSTTY_TERMINAL_SCREEN_PRIMARY;
        let screen = self.get(ffi::GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, primary)?;
        Ok(screen == ffi::GHOSTTY_TERMINAL_SCREEN_ALTERNATE && self.mode(ALTERNATE_SCROLL)?)
    }

    pub(crate) fn brackets_paste(&self) -> Result<bool, Error> {
        self.mode(BRACKETED_PASTE)
    }

    pub(crate) fn wants_focus(&self) -> Result<bool, Error> {
        self.mode(FOCUS_EVENTS)
    }

    fn mode(&self, mode: ffi::GhosttyMode) -> Result<bool, Error> {
        let query = ffi::GhosttyTerminalModeConfig { mode, value: false };
        Ok(self.get(ffi::GHOSTTY_TERMINAL_DATA_MODE, query)?.value)
    }

    /// Reads one value. Every caller passes the type the data is documented to have, with
    /// `initial` as the query when the data takes one.
    fn get<T>(&self, data: ffi::GhosttyTerminalData, initial: T) -> Result<T, Error> {
        let mut value = initial;
        // SAFETY: the terminal is live and `value` has the documented type, as above.
        let result = unsafe { ffi::ghostty_terminal_get(self.raw, data, (&raw mut value).cast()) };
        if result != ffi::GHOSTTY_NO_VALUE {
            check(result)?;
        }
        Ok(value)
    }

    pub(crate) fn raw(&self) -> ffi::GhosttyTerminal {
        self.raw
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.gesture.release(self.raw);
        // SAFETY: both are live and owned here, and the engine calls back no more once freed.
        unsafe {
            ffi::ghostty_terminal_free(self.raw);
            drop(Box::from_raw(self.replies));
        }
    }
}

/// Keeps an answer for the shell, up to the limit. An answer to a clipboard request is dropped,
/// even the refusal the engine writes, so that asking tells a program nothing.
unsafe extern "C" fn keep_reply(
    _terminal: ffi::GhosttyTerminal,
    replies: *mut c_void,
    bytes: *const u8,
    length: usize,
) {
    if bytes.is_null() {
        return;
    }
    // SAFETY: `replies` is the box the terminal owns, unborrowed while the engine parses, and
    // the engine's bytes are valid for this call.
    let (replies, bytes) = unsafe {
        (
            &mut *replies.cast::<Vec<u8>>(),
            std::slice::from_raw_parts(bytes, length),
        )
    };
    if !bytes.starts_with(KITTY_CLIPBOARD_REPLY) && replies.len() + length <= limits::REPLY_BYTES {
        replies.extend_from_slice(bytes);
    }
}
