//! What to draw: a copy of the visible rows, taken from a terminal and read without it.

use crate::{Error, Rgb, Terminal, check, ffi};
use std::ops::Range;
use std::ptr::{null, null_mut};

/// Codepoints kept of one cell. The engine keeps more, but they only cost drawing time.
const CODEPOINTS: usize = 16;

/// What changed since the last update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Damage {
    Nothing,
    /// The rows marked as changed.
    Rows,
    Everything,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Narrow,
    /// The first of a wide character's two cells, which holds its text.
    Wide,
    /// A cell that holds nothing: a wide character's second, or the end of a row one was wrapped at.
    Spacer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Underline {
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attributes {
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub blink: bool,
    pub inverse: bool,
    pub invisible: bool,
    pub strikethrough: bool,
    pub overline: bool,
    pub underline: Underline,
}

impl Attributes {
    fn new(flags: ffi::GhosttyStyleFlags) -> Self {
        let on = |bit: u32| flags & (1 << bit) != 0;
        let underline = (flags >> ffi::GHOSTTY_STYLE_UNDERLINE_SHIFT) & 0x7;
        Attributes {
            bold: on(0),
            italic: on(1),
            faint: on(2),
            blink: on(3),
            inverse: on(4),
            invisible: on(5),
            strikethrough: on(6),
            overline: on(7),
            underline: match u32::from(underline) {
                ffi::GHOSTTY_SGR_UNDERLINE_SINGLE => Underline::Single,
                ffi::GHOSTTY_SGR_UNDERLINE_DOUBLE => Underline::Double,
                ffi::GHOSTTY_SGR_UNDERLINE_CURLY => Underline::Curly,
                ffi::GHOSTTY_SGR_UNDERLINE_DOTTED => Underline::Dotted,
                ffi::GHOSTTY_SGR_UNDERLINE_DASHED => Underline::Dashed,
                _ => Underline::None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// Where the cell's text is in its row's `text`. Empty for a blank cell.
    pub text: Range<usize>,
    pub width: Width,
    pub attributes: Attributes,
    /// `None` for the screen's own color.
    pub foreground: Option<Rgb>,
    pub background: Option<Rgb>,
    pub underline_color: Option<Rgb>,
    /// Whether the cell is part of an OSC 8 link; ask [`Terminal::link_at`] for it.
    pub linked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    pub cells: Vec<Cell>,
    /// The selected columns.
    pub selected: Option<Range<u16>>,
    /// Whether the line goes on in the next row.
    pub wraps: bool,
    /// Whether the line began in an earlier row.
    pub continues: bool,
    /// Whether the last update changed it.
    pub changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    HollowBlock,
    Bar,
    Underline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub column: u16,
    pub row: u16,
    pub shape: CursorShape,
    pub blinking: bool,
    /// Whether it is on the second cell of a wide character.
    pub on_wide_tail: bool,
}

/// The visible rows, kept between updates so that only changed rows are read again.
pub struct Screen {
    raw: ffi::GhosttyRenderState,
    rows_iterator: ffi::GhosttyRenderStateRowIterator,
    cells_iterator: ffi::GhosttyRenderStateRowCells,
    pub rows: Vec<Row>,
    /// `None` while hidden or scrolled out of view.
    pub cursor: Option<Cursor>,
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor_color: Option<Rgb>,
}

// SAFETY: libghostty-vt has no thread affinity, and every handle here is owned by this value. The
// terminal is used only during `update`, which borrows it.
unsafe impl Send for Screen {}

impl Screen {
    pub fn new() -> Result<Self, Error> {
        let mut screen = Screen {
            raw: null_mut(),
            rows_iterator: null_mut(),
            cells_iterator: null_mut(),
            rows: Vec::new(),
            cursor: None,
            foreground: Rgb(255, 255, 255),
            background: Rgb(0, 0, 0),
            cursor_color: None,
        };
        // SAFETY: a null allocator means the default one, and each pointer receives its handle.
        // When a later call fails, dropping `screen` frees the earlier handles; null is allowed.
        unsafe {
            check(ffi::ghostty_render_state_new(null(), &mut screen.raw))?;
            let rows = &mut screen.rows_iterator;
            check(ffi::ghostty_render_state_row_iterator_new(null(), rows))?;
            let cells = &mut screen.cells_iterator;
            check(ffi::ghostty_render_state_row_cells_new(null(), cells))?;
        }
        Ok(screen)
    }

    /// Copies what changed in the terminal since this screen's last update. A terminal belongs to
    /// one screen: an update takes its changes, so a second screen would miss them.
    pub fn update(&mut self, terminal: &mut Terminal) -> Result<Damage, Error> {
        // SAFETY: both handles are live, and the terminal is borrowed for the call.
        check(unsafe { ffi::ghostty_render_state_update(self.raw, terminal.raw()) })?;
        let mut dirty = ffi::GHOSTTY_RENDER_STATE_DIRTY_FULL;
        self.get(ffi::GHOSTTY_RENDER_STATE_DATA_DIRTY, &mut dirty)?;
        let mut damage = match dirty {
            ffi::GHOSTTY_RENDER_STATE_DIRTY_FALSE => Damage::Nothing,
            ffi::GHOSTTY_RENDER_STATE_DIRTY_PARTIAL => Damage::Rows,
            _ => Damage::Everything,
        };
        let colors = (self.foreground, self.background);
        let palette = self.read_colors()?;
        // The engine marks no row for these, but every cell with no color of its own shows them.
        if colors != (self.foreground, self.background) {
            damage = Damage::Everything;
        }
        self.read_cursor()?;
        self.read_rows(damage, &palette)?;
        // SAFETY: the render state is live.
        check(unsafe { ffi::ghostty_render_state_clean(self.raw) })?;
        Ok(damage)
    }

    fn read_colors(&mut self) -> Result<[ffi::GhosttyColorRgb; 256], Error> {
        // SAFETY: the struct is integers and bools, for which zero is valid.
        let mut colors: ffi::GhosttyRenderStateColors = unsafe { std::mem::zeroed() };
        colors.size = size_of_val(&colors);
        self.get(ffi::GHOSTTY_RENDER_STATE_DATA_COLORS, &mut colors)?;
        self.foreground = rgb(colors.foreground);
        self.background = rgb(colors.background);
        self.cursor_color = colors.cursor_has_value.then(|| rgb(colors.cursor));
        Ok(colors.palette)
    }

    fn read_cursor(&mut self) -> Result<(), Error> {
        // SAFETY: the struct is integers and bools, for which zero is valid.
        let mut cursor: ffi::GhosttyRenderStateCursor = unsafe { std::mem::zeroed() };
        cursor.size = size_of_val(&cursor);
        self.get(ffi::GHOSTTY_RENDER_STATE_DATA_CURSOR, &mut cursor)?;
        self.cursor = (cursor.visible && cursor.viewport_has_value).then_some(Cursor {
            column: cursor.viewport_x,
            row: cursor.viewport_y,
            shape: match cursor.visual_style {
                ffi::GHOSTTY_CURSOR_STYLE_BAR => CursorShape::Bar,
                ffi::GHOSTTY_CURSOR_STYLE_UNDERLINE => CursorShape::Underline,
                ffi::GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW => CursorShape::HollowBlock,
                _ => CursorShape::Block,
            },
            blinking: cursor.blinking,
            on_wide_tail: cursor.wide_tail,
        });
        Ok(())
    }

    fn read_rows(
        &mut self,
        damage: Damage,
        palette: &[ffi::GhosttyColorRgb; 256],
    ) -> Result<(), Error> {
        let mut height = 0u16;
        self.get(ffi::GHOSTTY_RENDER_STATE_DATA_ROWS, &mut height)?;
        let mut iterator = self.rows_iterator;
        self.get(ffi::GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &mut iterator)?;
        self.rows.resize_with(usize::from(height), Row::default);
        let mut rows = std::mem::take(&mut self.rows);
        let mut result = Ok(());
        for row in &mut rows {
            // SAFETY: the iterator is live and was filled from this state, which has not changed.
            if !unsafe { ffi::ghostty_render_state_row_iterator_next(iterator) } {
                break;
            }
            result = result.and_then(|()| self.read_row(row, damage, palette));
        }
        self.rows = rows;
        result
    }

    fn read_row(
        &self,
        row: &mut Row,
        damage: Damage,
        palette: &[ffi::GhosttyColorRgb; 256],
    ) -> Result<(), Error> {
        let mut dirty = false;
        self.row_get(ffi::GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY, &mut dirty)?;
        row.changed = match damage {
            Damage::Nothing => false,
            Damage::Rows => dirty,
            Damage::Everything => true,
        };
        if !row.changed {
            return Ok(());
        }
        let mut selected = ffi::GhosttyRenderStateRowSelection {
            size: size_of::<ffi::GhosttyRenderStateRowSelection>(),
            start_x: 0,
            end_x: 0,
        };
        let has_selection =
            self.row_get(ffi::GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION, &mut selected)?;
        row.selected = has_selection.then(|| selected.start_x..selected.end_x.saturating_add(1));
        let mut raw: ffi::GhosttyRow = 0;
        self.row_get(ffi::GHOSTTY_RENDER_STATE_ROW_DATA_RAW, &mut raw)?;
        row.wraps = raw_row(raw, ffi::GHOSTTY_ROW_DATA_WRAP)?;
        row.continues = raw_row(raw, ffi::GHOSTTY_ROW_DATA_WRAP_CONTINUATION)?;
        let mut cells = self.cells_iterator;
        self.row_get(ffi::GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &mut cells)?;
        row.text.clear();
        row.cells.clear();
        // SAFETY: the cells were just filled from the current row, which has not changed.
        while unsafe { ffi::ghostty_render_state_row_cells_next(cells) } {
            let cell = self.read_cell(&mut row.text, palette)?;
            row.cells.push(cell);
        }
        Ok(())
    }

    fn read_cell(
        &self,
        text: &mut String,
        palette: &[ffi::GhosttyColorRgb; 256],
    ) -> Result<Cell, Error> {
        use ffi::*;
        let mut raw: GhosttyCell = 0;
        self.cell_get(GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, &mut raw)?;
        // SAFETY: the struct is integers, for which zero is valid.
        let mut style: GhosttyStyle = unsafe { std::mem::zeroed() };
        self.cell_get(GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &mut style)?;
        let start = text.len();
        self.read_text(text)?;
        Ok(Cell {
            text: start..text.len(),
            width: match raw_cell(raw, GHOSTTY_CELL_DATA_WIDE, GHOSTTY_CELL_WIDE_NARROW)? {
                GHOSTTY_CELL_WIDE_WIDE => Width::Wide,
                GHOSTTY_CELL_WIDE_NARROW => Width::Narrow,
                _ => Width::Spacer,
            },
            attributes: Attributes::new(style.flags),
            foreground: self.cell_color(GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR)?,
            background: self.cell_color(GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR)?,
            underline_color: style_color(style.underline_color, palette),
            linked: raw_cell(raw, GHOSTTY_CELL_DATA_HAS_HYPERLINK, false)?,
        })
    }

    fn read_text(&self, text: &mut String) -> Result<(), Error> {
        let mut codepoints = [0u32; CODEPOINTS];
        let mut buffer = ffi::GhosttyCodepointBuffer {
            ptr: codepoints.as_mut_ptr(),
            cap: CODEPOINTS,
            len: 0,
        };
        let data = ffi::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF;
        let out = (&raw mut buffer).cast();
        // SAFETY: the cells are positioned on a cell, and the buffer is valid for its capacity.
        let result =
            unsafe { ffi::ghostty_render_state_row_cells_get(self.cells_iterator, data, out) };
        // Too many codepoints fill the buffer with the first of them, which is all that is wanted.
        if result != ffi::GHOSTTY_OUT_OF_SPACE {
            check(result)?;
        }
        let written = buffer.len.min(CODEPOINTS);
        text.extend(
            codepoints[..written]
                .iter()
                .filter_map(|c| char::from_u32(*c)),
        );
        Ok(())
    }

    fn cell_color(&self, data: ffi::GhosttyRenderStateRowCellsData) -> Result<Option<Rgb>, Error> {
        let mut color = ffi::GhosttyColorRgb { r: 0, g: 0, b: 0 };
        let has_color = self.cell_get(data, &mut color)?;
        Ok(has_color.then(|| rgb(color)))
    }

    /// Reads one value, saying whether there was one. Every caller passes the documented type.
    fn get<T>(&self, data: ffi::GhosttyRenderStateData, out: &mut T) -> Result<bool, Error> {
        // SAFETY: the state is live and `out` has the documented type, as above.
        has_value(unsafe {
            ffi::ghostty_render_state_get(self.raw, data, std::ptr::from_mut(out).cast())
        })
    }

    fn row_get<T>(&self, data: ffi::GhosttyRenderStateRowData, out: &mut T) -> Result<bool, Error> {
        let out = std::ptr::from_mut(out).cast();
        // SAFETY: the iterator is on a row and `out` has the documented type, as above.
        has_value(unsafe { ffi::ghostty_render_state_row_get(self.rows_iterator, data, out) })
    }

    fn cell_get<T>(
        &self,
        data: ffi::GhosttyRenderStateRowCellsData,
        out: &mut T,
    ) -> Result<bool, Error> {
        let out = std::ptr::from_mut(out).cast();
        // SAFETY: the cells are on a cell and `out` has the documented type, as above.
        has_value(unsafe {
            ffi::ghostty_render_state_row_cells_get(self.cells_iterator, data, out)
        })
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        // SAFETY: each handle is owned here or null, which these accept.
        unsafe {
            ffi::ghostty_render_state_row_cells_free(self.cells_iterator);
            ffi::ghostty_render_state_row_iterator_free(self.rows_iterator);
            ffi::ghostty_render_state_free(self.raw);
        }
    }
}

fn has_value(result: ffi::GhosttyResult) -> Result<bool, Error> {
    match result {
        ffi::GHOSTTY_NO_VALUE => Ok(false),
        other => check(other).map(|()| true),
    }
}

/// Reads one value of a raw cell. Every caller passes the documented type.
fn raw_cell<T>(cell: ffi::GhosttyCell, data: ffi::GhosttyCellData, initial: T) -> Result<T, Error> {
    let mut value = initial;
    // SAFETY: a raw cell is a plain value, and `value` has the documented type, as above.
    has_value(unsafe { ffi::ghostty_cell_get(cell, data, (&raw mut value).cast()) })?;
    Ok(value)
}

/// Reads one of a raw row's two wrapping flags.
fn raw_row(row: ffi::GhosttyRow, data: ffi::GhosttyRowData) -> Result<bool, Error> {
    let mut value = false;
    // SAFETY: a raw row is a plain value, and both flags are documented as a bool.
    check(unsafe { ffi::ghostty_row_get(row, data, (&raw mut value).cast()) })?;
    Ok(value)
}

fn rgb(color: ffi::GhosttyColorRgb) -> Rgb {
    Rgb(color.r, color.g, color.b)
}

fn style_color(
    color: ffi::GhosttyStyleColor,
    palette: &[ffi::GhosttyColorRgb; 256],
) -> Option<Rgb> {
    match u32::from(color.tag) {
        ffi::GHOSTTY_STYLE_COLOR_PALETTE => {
            // SAFETY: the tag says the value is a palette index.
            let index = unsafe { color.value.palette };
            Some(rgb(palette[usize::from(index)]))
        }
        // SAFETY: the tag says the value is a color.
        ffi::GHOSTTY_STYLE_COLOR_RGB => Some(rgb(unsafe { color.value.rgb })),
        _ => None,
    }
}
