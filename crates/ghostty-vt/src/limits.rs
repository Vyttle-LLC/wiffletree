//! What a program running in the terminal can make the engine hold, do or answer.

use crate::{Error, check, ffi};
use std::ffi::c_void;
use std::ops::RangeInclusive;
use std::ptr::null;

/// Scrollback the engine keeps, in bytes of its own pages.
pub const SCROLLBACK_BYTES: usize = 10 << 20;
/// Above this, the history is dropped, to limit the memory a program's output can hold. It is not a
/// hard cap, because the visible rows stay.
pub const MEMORY_CEILING: u64 = 24 << 20;
/// Answers waiting for the shell. A program that asks and never reads loses the later answers.
pub const REPLY_BYTES: usize = 64 << 10;
/// Grid sizes. Memory for the visible rows follows the grid.
pub const COLUMNS: RangeInclusive<u16> = 2..=500;
pub const ROWS: RangeInclusive<u16> = 1..=300;

/// Bytes of an APC sequence the engine buffers.
const SEQUENCE_BYTES: usize = 1 << 10;
const NONE: usize = 0;

/// Sets every limit on a new terminal. Options that are off by default are set too, so that a
/// later release cannot turn one on.
pub(crate) fn apply(terminal: ffi::GhosttyTerminal) -> Result<(), Error> {
    use ffi::*;
    set(
        terminal,
        GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES,
        &SCROLLBACK_BYTES,
    )?;
    // No images, so no image memory and no reading files or shared memory for them.
    set(
        terminal,
        GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT,
        &0u64,
    )?;
    set(
        terminal,
        GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_FILE,
        &false,
    )?;
    set(
        terminal,
        GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_SHARED_MEM,
        &false,
    )?;
    set(
        terminal,
        GHOSTTY_TERMINAL_OPT_APC_MAX_BYTES,
        &SEQUENCE_BYTES,
    )?;
    set(
        terminal,
        GHOSTTY_TERMINAL_OPT_APC_MAX_BYTES_KITTY,
        &SEQUENCE_BYTES,
    )?;
    set(terminal, GHOSTTY_TERMINAL_OPT_GLYPH_PROTOCOL, &false)?;
    set(
        terminal,
        GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE_MAX_BYTES,
        &NONE,
    )?;
    set(terminal, GHOSTTY_TERMINAL_OPT_UNKNOWN_MAX_BYTES, &NONE)?;
    set(terminal, GHOSTTY_TERMINAL_OPT_CONTINUATION_MAX_BYTES, &NONE)?;
    // A title or the screen read back as input could type a command.
    set(terminal, GHOSTTY_TERMINAL_OPT_TITLE_REPORT, &false)?;
    set(terminal, GHOSTTY_TERMINAL_OPT_XT_CHECKSUM_REPORT, &false)?;
    // With no callback, the engine ignores the request.
    for option in [
        GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_TEMP_FILE,
        GHOSTTY_TERMINAL_OPT_CLIPBOARD_READ,
        GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE,
        GHOSTTY_TERMINAL_OPT_DESKTOP_NOTIFICATION,
        GHOSTTY_TERMINAL_OPT_ENQUIRY,
        GHOSTTY_TERMINAL_OPT_PROGRAM_STATUS,
        GHOSTTY_TERMINAL_OPT_RESIZE_WINDOW,
        GHOSTTY_TERMINAL_OPT_SIZE,
        GHOSTTY_TERMINAL_OPT_UNKNOWN_SEQUENCE,
    ] {
        set::<c_void>(terminal, option, null())?;
    }
    Ok(())
}

/// Drops the history when the engine's pages outgrow the ceiling. Looking costs one pass over the
/// page list, so feed calls it per piece and not per byte.
pub(crate) fn enforce_memory(terminal: ffi::GhosttyTerminal) -> Result<(), Error> {
    if resident(terminal)? <= MEMORY_CEILING {
        return Ok(());
    }
    drop_history(terminal)
}

pub(crate) fn drop_history(terminal: ffi::GhosttyTerminal) -> Result<(), Error> {
    let option = ffi::GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES;
    set(terminal, option, &NONE)?;
    set(terminal, option, &SCROLLBACK_BYTES)
}

pub(crate) fn resident(terminal: ffi::GhosttyTerminal) -> Result<u64, Error> {
    let mut usage = ffi::GhosttyTerminalMemoryUsage {
        size: size_of::<ffi::GhosttyTerminalMemoryUsage>(),
        // SAFETY: the struct is plain integers and bools, for which zero is valid.
        ..unsafe { std::mem::zeroed() }
    };
    let data = ffi::GHOSTTY_TERMINAL_DATA_MEMORY_USAGE;
    // SAFETY: the terminal is live, and this data's type is the sized struct passed.
    check(unsafe { ffi::ghostty_terminal_get(terminal, data, (&raw mut usage).cast()) })?;
    Ok(usage.primary_resident_bytes + usage.alternate_resident_bytes)
}

/// Sets one option. Every caller passes the option's documented type.
pub(crate) fn set<T>(
    terminal: ffi::GhosttyTerminal,
    option: ffi::GhosttyTerminalOption,
    value: *const T,
) -> Result<(), Error> {
    // SAFETY: the terminal is live, `value` is null or valid for the call, and the engine copies it.
    check(unsafe { ffi::ghostty_terminal_set(terminal, option, value.cast()) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Scroll, Size, Terminal};

    const SIZE: Size = Size {
        columns: 80,
        rows: 24,
        cell_width: 8,
        cell_height: 16,
    };

    fn read<T>(terminal: &Terminal, data: ffi::GhosttyTerminalData) -> T {
        // SAFETY: each test asks for an integer, a bool or a string, for which zero is valid.
        let mut value: T = unsafe { std::mem::zeroed() };
        // SAFETY: the terminal is live and each test asks for the data's documented type.
        let result =
            unsafe { ffi::ghostty_terminal_get(terminal.raw(), data, (&raw mut value).cast()) };
        assert_eq!(check(result), Ok(()));
        value
    }

    #[test]
    fn a_new_terminal_has_every_limit_that_can_be_read_back() {
        use ffi::*;
        let terminal = Terminal::new(SIZE).unwrap();
        let t = &terminal;
        let bytes: usize = read(t, GHOSTTY_TERMINAL_DATA_SCROLLBACK_MAX_BYTES);
        assert_eq!(bytes, SCROLLBACK_BYTES);
        let images: u64 = read(t, GHOSTTY_TERMINAL_DATA_KITTY_IMAGE_STORAGE_LIMIT);
        assert_eq!(images, 0);
        assert!(!read::<bool>(
            t,
            GHOSTTY_TERMINAL_DATA_KITTY_IMAGE_MEDIUM_FILE
        ));
        assert!(!read::<bool>(
            t,
            GHOSTTY_TERMINAL_DATA_KITTY_IMAGE_MEDIUM_SHARED_MEM
        ));
        let folder: GhosttyString = read(t, GHOSTTY_TERMINAL_DATA_KITTY_IMAGE_MEDIUM_TEMP_FILE);
        assert_eq!(folder.len, 0);
        let writes: usize = read(t, GHOSTTY_TERMINAL_DATA_CLIPBOARD_WRITE_MAX_BYTES);
        assert_eq!(writes, 0);
        let continuation: usize = read(t, GHOSTTY_TERMINAL_DATA_CONTINUATION_MAX_BYTES);
        assert_eq!(continuation, 0);
    }

    #[test]
    fn scrollback_stays_within_its_bytes() {
        let mut terminal = Terminal::new(SIZE).unwrap();
        terminal
            .feed("0123456789\r\n".repeat(400_000).as_bytes())
            .unwrap();
        let held = resident(terminal.raw()).unwrap();
        assert!(held < SCROLLBACK_BYTES as u64 * 3 / 2, "{held}");
        terminal.scroll(Scroll::ToTop).unwrap();
        assert!(terminal.scrollbar().unwrap().total_rows > 1000);
    }

    #[test]
    fn history_is_dropped_above_the_memory_ceiling() {
        let mut terminal = Terminal::new(SIZE).unwrap();
        let mut most = 0;
        for _ in 0..100 {
            terminal
                .feed(format!("a{}", "\u{301}".repeat(64)).repeat(1000).as_bytes())
                .unwrap();
            most = most.max(resident(terminal.raw()).unwrap());
        }
        // The visible rows stay, so the ceiling can be passed.
        assert!(most < 2 * MEMORY_CEILING, "{most}");
        // Scrollback works again afterwards.
        terminal.feed("\x1bc".as_bytes()).unwrap();
        terminal.feed("line\r\n".repeat(500).as_bytes()).unwrap();
        assert!(terminal.scrollbar().unwrap().total_rows > 400);
    }
}
