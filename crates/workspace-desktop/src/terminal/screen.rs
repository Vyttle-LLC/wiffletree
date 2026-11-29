//! Draws a frame's cells, and turns the pointer into what the engine is asked.
use super::{
    engine::{Frame, Request, Row},
    limits,
    pane::{Pane, colors},
};
use crate::palette::mono_font;
use ghostty_vt::{Attributes, Cell, CursorShape, Rgb, Size as Grid, Underline, Width};
use gpui::{prelude::*, *};
use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, Instant},
};

const PADDING: Point<Pixels> = point(px(14.), px(8.));
const LINE_HEIGHT: f32 = 1.42;

pub(super) fn rgb(Rgb(r, g, b): Rgb) -> Hsla {
    let [r, g, b] = [r, g, b].map(|part| f32::from(part) / 255.);
    Rgba { r, g, b, a: 1. }.into()
}

/// The size of one cell on screen, and of the one the engine is told, which is whole pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cells {
    width: Pixels,
    height: Pixels,
}

impl Cells {
    pub(super) fn measure(font_size: Pixels, window: &Window) -> Self {
        let text = window.text_system();
        let font = text.resolve_font(&font(mono_font()));
        let width = text.advance(font, font_size, 'm');
        Self {
            width: width.map_or(font_size * 0.6, |size| size.width),
            height: (font_size * LINE_HEIGHT).round(),
        }
    }

    /// The grid that fits, within the pane's limits.
    fn grid(self, space: Size<Pixels>) -> Grid {
        let fits = |space: Pixels, cell: Pixels| (space / cell).floor().clamp(1., 10_000.) as u16;
        Grid {
            columns: fits(space.width - PADDING.x * 2., self.width).clamp(2, limits::COLUMNS),
            rows: fits(space.height - PADDING.y * 2., self.height).clamp(1, limits::ROWS),
            cell_width: self.width.round().as_f32().max(1.) as u32,
            cell_height: self.height.as_f32().max(1.) as u32,
        }
    }

    fn origin(self, bounds: Bounds<Pixels>, column: u16, row: u16) -> Point<Pixels> {
        let x = self.width * f32::from(column);
        let y = self.height * f32::from(row);
        bounds.origin + PADDING + point(x, y)
    }
}

/// Where the pointer is, in the engine's pixels, and over which cell.
pub(super) struct Pointed {
    pub(super) at: (f64, f64),
    pub(super) cell: Option<(u16, u16)>,
}

/// How a screen was last laid out, for what happens between its draws.
#[derive(Clone, Copy, Debug)]
pub(super) struct Layout {
    pub(super) bounds: Bounds<Pixels>,
    cells: Cells,
    grid: Grid,
}

impl Layout {
    pub(super) fn pointed(&self, position: Point<Pixels>) -> Pointed {
        let inside = position - self.bounds.origin - PADDING;
        let (column, row) = (inside.x / self.cells.width, inside.y / self.cells.height);
        let scale = |cells: f32, size: u32| f64::from(cells) * f64::from(size);
        let within = |cells: f32, most: u16| cells >= 0. && cells < f32::from(most);
        let visible = within(column, self.grid.columns) && within(row, self.grid.rows);
        Pointed {
            at: (
                scale(column, self.grid.cell_width),
                scale(row, self.grid.cell_height),
            ),
            cell: visible.then_some((column as u16, row as u16)),
        }
    }

    pub(super) fn rows(&self, delta: ScrollDelta) -> f32 {
        match delta {
            ScrollDelta::Pixels(delta) => delta.y / self.cells.height,
            ScrollDelta::Lines(delta) => delta.y,
        }
    }

    pub(super) fn cursor(&self, frame: &Frame) -> Bounds<Pixels> {
        let (column, row) = frame.cursor.map_or((0, 0), |c| (c.column, c.row));
        let cell = size(self.cells.width, self.cells.height);
        Bounds::new(self.cells.origin(self.bounds, column, row), cell)
    }
}

/// Text that is shaped together: cells next to each other that each take one column, whatever
/// their styles. Shaping costs far more than a change of color does.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Segment {
    pub(super) column: u16,
    pub(super) text: String,
    /// The styles of its text, each with the bytes it covers.
    pub(super) styles: Vec<(usize, Style)>,
    /// Its characters are held to the grid; one that is wide or combined is drawn as it comes.
    pub(super) gridded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Style {
    pub(super) foreground: Rgb,
    pub(super) underline_color: Option<Rgb>,
    pub(super) attributes: Attributes,
    pub(super) linked: bool,
}

/// A cell's colors once inverse video is applied. No background means the screen's.
fn cell_colors(cell: &Cell, frame: &Frame) -> (Rgb, Option<Rgb>) {
    let foreground = cell.foreground.unwrap_or(frame.foreground);
    if cell.attributes.inverse {
        let background = cell.background.unwrap_or(frame.background);
        return (background, Some(foreground));
    }
    (foreground, cell.background)
}

pub(super) fn segments(row: &Row, frame: &Frame) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    // The column that goes on from the last segment.
    let mut next = 0;
    let most = row.cells.len() * limits::STACKED;
    let mut stacked = 0;
    for (column, cell) in (0u16..).zip(&row.cells) {
        let text = &row.text[cell.text.clone()];
        let blank = text.is_empty() || cell.attributes.invisible;
        let decorated = cell.attributes.underline != Underline::None
            || cell.attributes.strikethrough
            || cell.linked;
        if cell.width == Width::Spacer || (blank && !decorated) {
            continue;
        }
        let style = Style {
            foreground: cell_colors(cell, frame).0,
            underline_color: cell.underline_color,
            attributes: Attributes {
                // Drawn as backgrounds, and not at all.
                inverse: false,
                invisible: false,
                ..cell.attributes
            },
            linked: cell.linked,
        };
        let gridded = cell.width == Width::Narrow && text.chars().nth(1).is_none();
        let text = if blank { " " } else { text };
        // A cell stacks as many characters as a program likes, and each costs a glyph.
        stacked += text.chars().count() - 1;
        let first = text.chars().next().map_or(0, char::len_utf8);
        let text = if stacked > most { &text[..first] } else { text };
        if let Some(last) = segments.last_mut()
            && last.gridded
            && gridded
            && next == column
        {
            last.text.push_str(text);
            match last.styles.last_mut() {
                Some((length, same)) if *same == style => *length += text.len(),
                _ => last.styles.push((text.len(), style)),
            }
        } else {
            segments.push(Segment {
                column,
                text: text.into(),
                styles: vec![(text.len(), style)],
                gridded,
            });
        }
        next = column + 1;
    }
    segments
}

/// The spans of a row with a background of their own.
pub(super) fn backgrounds(row: &Row, frame: &Frame) -> Vec<(Range<u16>, Rgb)> {
    let mut spans: Vec<(Range<u16>, Rgb)> = Vec::new();
    for (column, cell) in (0u16..).zip(&row.cells) {
        let Some(color) = cell_colors(cell, frame).1 else {
            continue;
        };
        match spans.last_mut() {
            Some((span, last)) if span.end == column && *last == color => span.end += 1,
            _ => spans.push((column..column + 1, color)),
        }
    }
    spans
}

fn text_run(style: &Style, length: usize) -> TextRun {
    let mut font = font(mono_font());
    if style.attributes.bold {
        font = font.bold();
    }
    if style.attributes.italic {
        font = font.italic();
    }
    let mut color = rgb(style.foreground);
    if style.attributes.faint {
        color.a = 0.6;
    }
    let underlined = style.attributes.underline != Underline::None || style.linked;
    TextRun {
        len: length,
        font,
        color,
        background_color: None,
        underline: underlined.then(|| UnderlineStyle {
            thickness: px(1.),
            color: Some(style.underline_color.map_or(color, rgb)),
            wavy: style.attributes.underline == Underline::Curly,
        }),
        strikethrough: (style.attributes.strikethrough).then_some(StrikethroughStyle {
            thickness: px(1.),
            color: Some(color),
        }),
    }
}

/// A row as it was last drawn, kept while the engine gives the same one.
struct Drawn {
    row: Arc<Row>,
    segments: Vec<(u16, ShapedLine)>,
    backgrounds: Vec<(Range<u16>, Rgb)>,
}

/// The shaped rows of one tab.
#[derive(Default)]
pub(super) struct Shapes {
    /// `None` until a row is first shaped.
    rows: Vec<Option<Drawn>>,
    font_size: Pixels,
    font: SharedString,
    /// Where the next draw starts, so that every row has its turn.
    next: usize,
    /// Rows are left that this draw had no time to shape. It shows them as they were.
    pub(super) behind: bool,
}

impl Shapes {
    fn update(
        &mut self,
        frame: &Frame,
        font_size: Pixels,
        cells: Cells,
        patience: Duration,
        window: &Window,
    ) {
        if self.font_size != font_size || self.font != mono_font() {
            self.rows.clear();
            (self.font_size, self.font) = (font_size, mono_font());
        }
        self.rows.resize_with(frame.rows.len(), || None);
        self.behind = false;
        let began = Instant::now();
        let count = frame.rows.len();
        for index in (0..count).map(|step| (self.next + step) % count) {
            let row = &frame.rows[index];
            let kept = self.rows[index].as_ref();
            if kept.is_some_and(|drawn| Arc::ptr_eq(&drawn.row, row)) {
                continue;
            }
            if began.elapsed() >= patience {
                (self.next, self.behind) = (index, true);
                return;
            }
            self.rows[index] = Some(Drawn {
                row: row.clone(),
                segments: segments(row, frame)
                    .into_iter()
                    .map(|segment| {
                        let styles = segment.styles.iter();
                        let runs: Vec<_> = styles
                            .map(|(length, style)| text_run(style, *length))
                            .collect();
                        let width = segment.gridded.then_some(cells.width);
                        let text = SharedString::from(segment.text);
                        let shaped = window
                            .text_system()
                            .shape_line(text, font_size, &runs, width);
                        (segment.column, shaped)
                    })
                    .collect(),
                backgrounds: backgrounds(row, frame),
            });
        }
    }
}

/// The active tab's screen.
pub(super) struct Screen {
    pub(super) pane: Entity<Pane>,
    pub(super) frame: Option<Arc<Frame>>,
    pub(super) font_size: Pixels,
    pub(super) focus: FocusHandle,
    pub(super) marked: Option<String>,
}

pub(super) struct Painted {
    layout: Layout,
    shapes: Shapes,
    hitbox: Hitbox,
    cursor_glyph: Option<ShapedLine>,
    marked: Option<ShapedLine>,
    /// What laying it out cost, which its painting adds to.
    took: Duration,
}

impl IntoElement for Screen {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}

impl Element for Screen {
    type RequestLayoutState = ();
    type PrepaintState = Painted;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = gpui::Style {
            size: size(relative(1.).into(), relative(1.).into()),
            ..gpui::Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Painted {
        let cells = Cells::measure(self.font_size, window);
        let layout = Layout {
            bounds,
            cells,
            grid: cells.grid(bounds.size),
        };
        let began = Instant::now();
        // It never waits: a size is only left for the engine thread to find.
        let mut shapes = self.pane.update(cx, |pane, _| pane.laid_out(layout));
        if let Some(frame) = &self.frame {
            shapes.update(frame, self.font_size, cells, limits::SHAPING, window);
        }
        let shape = |text: String, color: Hsla, underlined: bool| {
            let run = TextRun {
                len: text.len(),
                font: font(mono_font()),
                color,
                background_color: None,
                underline: underlined.then(|| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(color),
                    wavy: false,
                }),
                strikethrough: None,
            };
            let text = SharedString::from(text);
            (window.text_system()).shape_line(text, self.font_size, &[run], None)
        };
        let cursor_glyph = self.frame.as_ref().and_then(|frame| {
            let cursor = frame.cursor?;
            let row = frame.rows.get(usize::from(cursor.row))?;
            let cell = row.cells.get(usize::from(cursor.column))?;
            let text = row.text[cell.text.clone()].chars();
            let text: String = text.take(limits::UNDER_CURSOR).collect();
            (!text.is_empty()).then(|| shape(text, rgb(frame.background), false))
        });
        let marked = (self.marked.clone())
            .filter(|text| !text.is_empty())
            .map(|text| shape(text.replace(['\n', '\r'], " "), colors::text(), true));
        Painted {
            layout,
            shapes,
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
            cursor_glyph,
            marked,
            took: began.elapsed(),
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        painted: &mut Painted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let began = Instant::now();
        let handler = ElementInputHandler::new(bounds, self.pane.clone());
        window.handle_input(&self.focus, handler, cx);
        let over_link = (self.frame.as_ref()).is_some_and(|frame| frame.link.is_some());
        let style = if over_link {
            CursorStyle::PointingHand
        } else {
            CursorStyle::IBeam
        };
        window.set_cursor_style(style, &painted.hitbox);
        if let Some(frame) = self.frame.clone() {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                self.paint_frame(&frame, bounds, painted, window, cx);
            });
        }
        let shapes = std::mem::take(&mut painted.shapes);
        self.listen(&painted.hitbox, window);
        let took = painted.took + began.elapsed();
        crate::render_counts::took("terminal draw", took);
        self.pane
            .update(cx, |pane, cx| pane.drawn(shapes, took, cx));
    }
}

impl Screen {
    fn paint_frame(
        &self,
        frame: &Frame,
        bounds: Bounds<Pixels>,
        painted: &Painted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let cells = painted.layout.cells;
        // A program that changes the screen's background changes it here too.
        window.paint_quad(fill(bounds, rgb(frame.background)));
        let span = |columns: &Range<u16>, row: u16| {
            let width = cells.width * f32::from(columns.end.saturating_sub(columns.start));
            let origin = cells.origin(bounds, columns.start, row);
            Bounds::new(origin, size(width, cells.height))
        };
        for (row, drawn) in (0u16..).zip(&painted.shapes.rows) {
            let Some(drawn) = drawn else {
                continue;
            };
            for (columns, color) in &drawn.backgrounds {
                window.paint_quad(fill(span(columns, row), rgb(*color)));
            }
            if let Some(selected) = &drawn.row.selected {
                window.paint_quad(fill(span(selected, row), colors::selection()));
            }
            for (column, text) in &drawn.segments {
                let origin = cells.origin(bounds, *column, row);
                let _ = text.paint(origin, cells.height, TextAlign::Left, None, window, cx);
            }
        }
        if let Some(link) = &frame.link {
            let (column, row) = link.at;
            let mut line = span(&(column..column + 1), row);
            line.origin.y += cells.height - px(2.);
            line.size.height = px(1.);
            window.paint_quad(fill(line, colors::link()));
        }
        self.paint_cursor(frame, bounds, painted, window, cx);
    }

    fn paint_cursor(
        &self,
        frame: &Frame,
        bounds: Bounds<Pixels>,
        painted: &Painted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let cells = painted.layout.cells;
        let cell = painted.layout.cursor(frame);
        if let Some(marked) = &painted.marked {
            let around = Bounds::new(cell.origin, size(marked.width(), cells.height));
            window.paint_quad(fill(around, colors::tabs()));
            let _ = marked.paint(cell.origin, cells.height, TextAlign::Left, None, window, cx);
            return;
        }
        let Some(cursor) = frame.cursor else {
            return;
        };
        let color = frame.cursor_color.map_or_else(colors::text, rgb);
        let focused = self.focus.is_focused(window) && window.is_window_active();
        let mut mark = cell;
        match cursor.shape {
            _ if !focused => {
                window.paint_quad(outline(cell, color, BorderStyle::Solid));
                return;
            }
            CursorShape::HollowBlock => {
                window.paint_quad(outline(cell, color, BorderStyle::Solid));
                return;
            }
            CursorShape::Bar => mark.size.width = px(2.),
            CursorShape::Underline => {
                mark.origin.y += cells.height - px(2.);
                mark.size.height = px(2.);
            }
            CursorShape::Block => {}
        }
        window.paint_quad(fill(mark, color));
        if let (CursorShape::Block, Some(glyph)) = (cursor.shape, &painted.cursor_glyph) {
            let origin = cells.origin(bounds, cursor.column, cursor.row);
            let _ = glyph.paint(origin, cells.height, TextAlign::Left, None, window, cx);
        }
    }

    fn listen(&self, hitbox: &Hitbox, window: &mut Window) {
        let (pane, hit) = (self.pane.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase.bubble() && hit.is_hovered(window) {
                pane.update(cx, |pane, cx| pane.mouse_down(event, window, cx));
            }
        });
        let pane = self.pane.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase.bubble() {
                pane.update(cx, |pane, cx| pane.mouse_up(event, cx));
            }
        });
        let (pane, hit) = (self.pane.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.bubble() {
                let over = hit.is_hovered(window);
                pane.update(cx, |pane, cx| pane.mouse_moved(event, over, cx));
            }
        });
        let (pane, hit) = (self.pane.clone(), hitbox.clone());
        window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
            if phase.bubble() && hit.should_handle_scroll(window) {
                pane.update(cx, |pane, _| pane.scrolled(event));
                cx.stop_propagation();
            }
        });
    }
}

impl Layout {
    pub(super) fn grid(&self) -> Grid {
        self.grid
    }

    #[cfg(test)]
    pub(super) fn middle(&self, column: u16, row: u16) -> Point<Pixels> {
        let half = point(self.cells.width / 2., self.cells.height / 2.);
        self.cells.origin(self.bounds, column, row) + half
    }
}

/// The modifiers a key or the pointer was used with, as the engine knows them.
pub(super) fn modifiers(modifiers: Modifiers) -> ghostty_vt::Modifiers {
    ghostty_vt::Modifiers {
        shift: modifiers.shift,
        control: modifiers.control,
        option: modifiers.alt,
        command: modifiers.platform,
    }
}

/// A keystroke as a request, or nothing for a key that only types, which the system's text input
/// turns into text, and for ⌘, whose shortcuts are the app's.
pub(super) fn key_request(event: &KeyDownEvent) -> Option<Request> {
    let stroke = &event.keystroke;
    let held = stroke.modifiers;
    if held.platform {
        return None;
    }
    let types = stroke
        .key_char
        .as_ref()
        .is_some_and(|text| !text.is_empty() && !text.contains(char::is_control));
    if types && !held.control {
        return None;
    }
    Some(Request::Key(super::engine::Press {
        action: if event.is_held {
            ghostty_vt::KeyAction::Repeat
        } else {
            ghostty_vt::KeyAction::Press
        },
        key: stroke.key.clone(),
        modifiers: modifiers(held),
        text: String::new(),
    }))
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui's `test` attribute would shadow the standard one.
    use super::{
        Arc, Bounds, Cells, Duration, FontStyle, FontWeight, Frame, Grid, KeyDownEvent, Keystroke,
        Layout, Request, Rgb, Segment, Shapes, backgrounds, key_request, limits, point, px,
        segments, size, text_run,
    };
    use crate::terminal::engine::{Engine, Ghostty};
    use ghostty_vt::Theme;

    const GRID: Grid = Grid {
        columns: 12,
        rows: 3,
        cell_width: 8,
        cell_height: 16,
    };
    const RED: Rgb = Rgb(200, 0, 0);
    const WHITE: Rgb = Rgb(250, 250, 250);
    const DARK: Rgb = Rgb(5, 5, 5);

    /// The frame after a recorded stream.
    fn frame(output: &str) -> Frame {
        let theme = Theme {
            foreground: WHITE,
            background: DARK,
            cursor: WHITE,
            ansi: [RED; 16],
        };
        let mut engine = Ghostty::new(GRID, &theme).unwrap();
        engine.feed(output.as_bytes()).unwrap();
        engine.frame().unwrap()
    }

    fn texts(output: &str) -> Vec<(u16, String, bool)> {
        let frame = frame(output);
        let segments = segments(&frame.rows[0], &frame);
        let parts = |s: Segment| (s.column, s.text, s.gridded);
        segments.into_iter().map(parts).collect()
    }

    #[test]
    fn cells_next_to_each_other_are_shaped_together_and_wide_or_combined_ones_alone() {
        let drawn = |parts: &[(u16, &str, bool)]| -> Vec<_> {
            let part = |(column, text, gridded): &(u16, &str, bool)| {
                (*column, (*text).to_owned(), *gridded)
            };
            parts.iter().map(part).collect()
        };
        assert_eq!(texts("abc"), drawn(&[(0, "abc", true)]));
        assert_eq!(texts("ab\x1b[31mçd\x1b[0me"), drawn(&[(0, "abçde", true)]));
        let styled = frame("ab\x1b[31mçd\x1b[0me");
        let styles = &segments(&styled.rows[0], &styled)[0].styles;
        let bytes: Vec<_> = styles.iter().map(|(bytes, _)| *bytes).collect();
        assert_eq!(bytes, [2, 3, 1]);
        assert_eq!(styles[1].1.foreground, RED);
        assert_eq!(
            texts("a界b"),
            drawn(&[(0, "a", true), (1, "界", false), (3, "b", true)])
        );
        assert_eq!(
            texts("ae\u{301}b"),
            drawn(&[(0, "a", true), (1, "e\u{301}", false), (2, "b", true)])
        );
        // Cells never written to are left out, and text after them keeps its column.
        assert_eq!(texts("a\x1b[5Gb"), drawn(&[(0, "a", true), (4, "b", true)]));
    }

    #[gpui::test]
    fn a_draw_out_of_time_leaves_rows_for_the_next_which_goes_on_there(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            let frame = frame("a\r\nb\r\nc");
            let cells = Cells::measure(px(12.), window);
            let mut shapes = Shapes::default();
            let mut update = |next, patience| {
                shapes.next = next;
                shapes.update(&frame, px(12.), cells, patience, window);
                let drawn: Vec<_> = shapes.rows.iter().map(Option::is_some).collect();
                (drawn, shapes.behind, shapes.next)
            };
            let (none, all) = (vec![false; 3], vec![true; 3]);
            assert_eq!(update(1, Duration::ZERO), (none, true, 1));
            assert_eq!(update(1, Duration::MAX), (all.clone(), false, 1));
            // Rows that did not change need no time.
            assert_eq!(update(2, Duration::ZERO), (all, false, 2));
            let changed = self::frame("a\r\nb\r\nd");
            let rows = [&frame.rows[0], &frame.rows[1], &changed.rows[2]];
            let frame = Frame {
                rows: rows.map(Arc::clone).to_vec(),
                ..changed
            };
            shapes.next = 0;
            shapes.update(&frame, px(12.), cells, Duration::ZERO, window);
            assert_eq!((shapes.next, shapes.behind), (2, true));
        });
    }

    #[test]
    fn a_row_draws_only_so_many_stacked_characters() {
        let marks = "\u{301}".repeat(10);
        let row = format!("a{marks}").repeat(12);
        let drawn = texts(&row);
        let stacked = drawn.iter().map(|(_, text, _)| text.chars().count() - 1);
        assert!(stacked.sum::<usize>() <= 12 * limits::STACKED + 12);
        assert_eq!(drawn.first().unwrap().1, format!("a{marks}"));
        assert!(drawn.last().unwrap().1.starts_with('a'));
        // Every cell of ordinary text keeps its own.
        let ordinary = "e\u{301}".repeat(12);
        let drawn = texts(&ordinary);
        assert!(drawn.len() == 12 && drawn.iter().all(|(_, text, _)| text == "e\u{301}"));
        let family = "👩\u{200d}👩\u{200d}👧\u{200d}👦";
        let drawn = texts(&format!("\x1b[?2027h{family}"));
        assert_eq!(drawn[0].1, family);
    }

    #[test]
    fn styles_reach_what_is_drawn() {
        let frame = frame("\x1b[1;3;4;9;31mx\x1b[0;8my\x1b[0;7mz");
        let drawn = segments(&frame.rows[0], &frame);
        let style = drawn[0].styles[0].1;
        assert_eq!(style.foreground, RED);
        let run = text_run(&style, 1);
        assert_eq!(run.font.weight, FontWeight::BOLD);
        assert_eq!(run.font.style, FontStyle::Italic);
        assert!(run.underline.is_some() && run.strikethrough.is_some());
        // Concealed text is not drawn.
        assert_eq!(drawn[1].column, 2);
        assert_eq!(drawn[1].styles[0].1.foreground, DARK);
        assert_eq!(backgrounds(&frame.rows[0], &frame), [(2..3, WHITE)]);
    }

    #[test]
    fn backgrounds_next_to_each_other_are_one_span() {
        let frame = frame("\x1b[41mab\x1b[0mc\x1b[48;2;1;2;3md");
        assert_eq!(
            backgrounds(&frame.rows[0], &frame),
            [(0..2, RED), (3..4, Rgb(1, 2, 3))]
        );
    }

    #[test]
    fn unchanged_rows_are_the_same_rows_in_the_next_frame() {
        let mut engine = Ghostty::new(
            GRID,
            &Theme {
                foreground: WHITE,
                background: DARK,
                cursor: WHITE,
                ansi: [RED; 16],
            },
        )
        .unwrap();
        engine.feed(b"one\r\ntwo").unwrap();
        let before = engine.frame().unwrap();
        engine.feed(b"!").unwrap();
        let after = engine.frame().unwrap();
        assert!(Arc::ptr_eq(&before.rows[0], &after.rows[0]));
        assert!(!Arc::ptr_eq(&before.rows[1], &after.rows[1]));
        // A change of the screen's own colors draws every row again.
        engine.feed(b"\x1b]11;#ff0000\x07").unwrap();
        let recolored = engine.frame().unwrap();
        assert_eq!(recolored.background, Rgb(255, 0, 0));
        assert!(!Arc::ptr_eq(&after.rows[0], &recolored.rows[0]));
    }

    fn pressed(key: &str, text: Option<&str>) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: Keystroke {
                key_char: text.map(Into::into),
                ..Keystroke::parse(key).unwrap()
            },
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[test]
    fn keys_that_type_go_through_text_input_and_the_rest_to_the_engine() {
        for (key, text) in [("a", "a"), ("shift-a", "A"), ("/", "/"), ("alt-a", "å")] {
            assert_eq!(key_request(&pressed(key, Some(text))), None, "{key}");
        }
        assert_eq!(key_request(&pressed("cmd-k", None)), None);
        let mut held = pressed("up", None);
        held.is_held = true;
        let action = |event: &KeyDownEvent| match key_request(event) {
            Some(Request::Key(press)) => press.action,
            other => panic!("{other:?}"),
        };
        assert_eq!(action(&held), ghostty_vt::KeyAction::Repeat);
        held.is_held = false;
        assert_eq!(action(&held), ghostty_vt::KeyAction::Press);
        for (key, text) in [
            ("enter", Some("\n")),
            ("tab", Some("\t")),
            ("up", None),
            ("escape", None),
            ("ctrl-k", Some("k")),
            ("ctrl-[", Some("[")),
            ("backspace", None),
        ] {
            assert!(key_request(&pressed(key, text)).is_some(), "{key}");
        }
    }

    #[test]
    fn the_keys_reach_the_shell_as_it_expects_them() {
        let theme = Theme {
            foreground: WHITE,
            background: DARK,
            cursor: WHITE,
            ansi: [RED; 16],
        };
        let mut engine = Ghostty::new(GRID, &theme).unwrap();
        for (key, text, expected) in [
            ("ctrl-k", Some("k"), &b"\x0b"[..]),
            ("ctrl-[", Some("["), b"\x1b"),
            ("ctrl-c", Some("c"), b"\x03"),
            ("enter", Some("\n"), b"\r"),
            ("tab", Some("\t"), b"\t"),
            ("shift-tab", Some("\t"), b"\x1b[Z"),
            ("up", None, b"\x1b[A"),
            ("backspace", None, b"\x7f"),
            ("escape", None, b"\x1b"),
        ] {
            let request = key_request(&pressed(key, text)).unwrap();
            assert_eq!(engine.apply(request).unwrap().input, expected, "{key}");
        }
        let typed = Request::Text("/å日".into());
        assert_eq!(engine.apply(typed).unwrap().input, "/å日".as_bytes());
    }

    #[test]
    fn the_grid_fits_the_pane_and_keeps_its_limits() {
        let cells = Cells {
            width: px(7.5),
            height: px(18.),
        };
        let grid = |width, height| {
            let grid = cells.grid(size(px(width), px(height)));
            (grid.columns, grid.rows)
        };
        assert_eq!(grid(7.5 * 80. + 28., 18. * 24. + 16.), (80, 24));
        assert_eq!(grid(7.5 * 80. + 27., 18. * 24. + 15.), (79, 23));
        assert_eq!(grid(100_000., 100_000.), (limits::COLUMNS, limits::ROWS));
        assert_eq!(grid(0., 0.), (2, 1));
    }

    #[test]
    fn the_pointer_is_scaled_to_the_engines_whole_pixels() {
        let cells = Cells {
            width: px(7.5),
            height: px(18.),
        };
        let layout = Layout {
            bounds: Bounds::new(point(px(100.), px(50.)), size(px(328.), px(106.))),
            cells,
            grid: cells.grid(size(px(328.), px(106.))),
        };
        let pointed = layout.pointed(point(px(100. + 14. + 7.5 * 3.5), px(50. + 8. + 18. * 1.5)));
        assert_eq!(pointed.cell, Some((3, 1)));
        assert_eq!(pointed.at, (3.5 * 8., 1.5 * 18.));
        assert_eq!(layout.pointed(point(px(0.), px(0.))).cell, None);
        let beyond = layout.pointed(point(px(5000.), px(60.)));
        assert_eq!(beyond.cell, None);
    }
}
