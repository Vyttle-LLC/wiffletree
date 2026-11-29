//! Draws a frame's cells, and turns the pointer into what the engine is asked.
use super::{
    engine::{Frame, Request},
    glyphs::{self, Budget, Glyphs, Line, Shapes, Stroke},
    limits,
    pane::{Pane, colors},
};
use crate::palette::mono_font;
use ghostty_vt::{CursorShape, Rgb, Size as Grid};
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

    fn span(self, bounds: Bounds<Pixels>, columns: &Range<u16>, row: u16) -> Bounds<Pixels> {
        let width = self.width * f32::from(columns.end.saturating_sub(columns.start));
        Bounds::new(
            self.origin(bounds, columns.start, row),
            size(width, self.height),
        )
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

    pub(super) fn grid(&self) -> Grid {
        self.grid
    }

    #[cfg(test)]
    pub(super) fn middle(&self, column: u16, row: u16) -> Point<Pixels> {
        let half = point(self.cells.width / 2., self.cells.height / 2.);
        self.cells.origin(self.bounds, column, row) + half
    }
}

/// The active tab's screen.
pub(super) struct Screen {
    pub(super) pane: Entity<Pane>,
    pub(super) tab: u64,
    /// The human gave the keyboard to this tab.
    pub(super) held: bool,
    pub(super) frame: Option<Arc<Frame>>,
    pub(super) font_size: Pixels,
    pub(super) focus: FocusHandle,
    pub(super) marked: Option<String>,
}

pub(super) struct Painted {
    layout: Layout,
    shapes: Shapes,
    glyphs: Glyphs,
    budget: Budget,
    /// How far below a cell's top its text stands.
    baseline: Pixels,
    hitbox: Hitbox,
    marked: Option<ShapedLine>,
    /// What laying it out cost and took, which its painting adds to.
    cost: Duration,
    took: Duration,
}

/// What a piece of work costs the thread. A process that was stopped, or a thread that had to wait
/// for a processor, takes longer and costs no more.
struct Cost(Duration);

impl Cost {
    fn begin() -> Self {
        Self(crate::render_counts::thread_cpu())
    }

    fn so_far(&self) -> Duration {
        crate::render_counts::thread_cpu().saturating_sub(self.0)
    }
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
        let (began, cost) = (Instant::now(), Cost::begin());
        let cells = Cells::measure(self.font_size, window);
        let layout = Layout {
            bounds,
            cells,
            grid: cells.grid(bounds.size),
        };
        // It never waits: a size is only left for the engine thread to find.
        let tab = self.tab;
        let (mut shapes, mut glyphs) = (self.pane).update(cx, |pane, _| pane.laid_out(tab, layout));
        let mut budget = Budget::new(limits::SHAPING);
        if let Some(frame) = &self.frame {
            shapes.update(frame, self.font_size, &mut glyphs, &mut budget, window);
        }
        let text = window.text_system();
        let font = text.resolve_font(&glyphs::face(false, false));
        let ascent = text.ascent(font, self.font_size);
        let descent = text.descent(font, self.font_size).abs();
        let marked = (self.marked.clone())
            .filter(|text| !text.is_empty())
            .map(|text| {
                let text = SharedString::from(text.replace(['\n', '\r'], " "));
                let run = TextRun {
                    len: text.len(),
                    font: glyphs::face(false, false),
                    color: colors::text(),
                    background_color: None,
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(colors::text()),
                        wavy: false,
                    }),
                    strikethrough: None,
                };
                (window.text_system()).shape_line(text, self.font_size, &[run], None)
            });
        Painted {
            layout,
            shapes,
            glyphs,
            budget,
            baseline: (cells.height - ascent - descent) / 2. + ascent,
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
            marked,
            cost: cost.so_far(),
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
        let (began, cost) = (Instant::now(), Cost::begin());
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
        let mut shapes = std::mem::take(&mut painted.shapes);
        shapes.behind |= painted.budget.spent;
        let glyphs = std::mem::take(&mut painted.glyphs);
        self.listen(&painted.hitbox, window);
        crate::render_counts::took("terminal draw", painted.took + began.elapsed());
        let cost = painted.cost + cost.so_far();
        let tab = self.tab;
        let frame = self.frame.clone();
        self.pane.update(cx, |pane, cx| {
            pane.drawn(tab, shapes, glyphs, frame, cost, cx);
        });
    }
}

impl Screen {
    fn paint_frame(
        &self,
        frame: &Frame,
        bounds: Bounds<Pixels>,
        painted: &mut Painted,
        window: &mut Window,
        cx: &mut App,
    ) {
        let cells = painted.layout.cells;
        // A program that changes the screen's background changes it here too.
        window.paint_quad(fill(bounds, rgb(frame.background)));
        // One layer each for what is below and above, not one for every row or run.
        window.paint_layer(bounds, |window| {
            for (row, drawn) in (0u16..).zip(&painted.shapes.rows) {
                let Some(drawn) = drawn else {
                    continue;
                };
                for (columns, color) in &drawn.plan.backgrounds {
                    window.paint_quad(fill(cells.span(bounds, columns, row), rgb(*color)));
                }
                if let Some(selected) = &drawn.row.selected {
                    let span = cells.span(bounds, selected, row);
                    window.paint_quad(fill(span, colors::selection()));
                }
            }
        });
        let (baseline, budget) = (painted.baseline, &mut painted.budget);
        window.paint_layer(bounds, |window| {
            for (row, drawn) in (0u16..).zip(&painted.shapes.rows) {
                let Some(drawn) = drawn else {
                    continue;
                };
                for (ink, shaped) in drawn.plan.inks.iter().zip(&drawn.shaped) {
                    let origin = snapped(cells.origin(bounds, ink.column, row), baseline, window);
                    let color = glyphs::ink(ink.color, ink.faint);
                    shaped.paint(origin, self.font_size, color, budget, window);
                }
                for line in &drawn.plan.lines {
                    paint_line(line, cells.span(bounds, &line.columns, row), window);
                }
            }
            if let Some(link) = &frame.link {
                let (column, row) = link.at;
                let mut line = cells.span(bounds, &(column..column + 1), row);
                line.origin.y += cells.height - px(2.);
                line.size.height = px(1.);
                window.paint_quad(fill(line, colors::link()));
            }
        });
        self.paint_cursor(frame, bounds, painted, window, cx);
    }

    /// Whether what is typed now goes to this tab, which its cursor says.
    fn takes_keys(&self, window: &Window) -> bool {
        self.held && self.focus.is_focused(window) && window.is_window_active()
    }

    fn paint_cursor(
        &self,
        frame: &Frame,
        bounds: Bounds<Pixels>,
        painted: &mut Painted,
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
        let active = self.takes_keys(window);
        #[cfg(test)]
        self.pane
            .update(cx, |pane, _| pane.drew_active_cursor = active);
        let mut mark = cell;
        match cursor.shape {
            _ if !active => {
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
        // Its text again, in the screen's color. Concealed text is among none of the row's.
        let drawn = (painted.shapes.rows.get(usize::from(cursor.row))).and_then(Option::as_ref);
        if let (CursorShape::Block, Some(drawn)) = (cursor.shape, drawn)
            && let Some(shaped) = drawn.at(cursor.column)
        {
            let origin = cells.origin(bounds, cursor.column, cursor.row);
            let origin = snapped(origin, painted.baseline, window);
            let color = rgb(frame.background);
            shaped.paint(origin, self.font_size, color, &mut painted.budget, window);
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
                pane.update(cx, |pane, cx| pane.scrolled(event, cx));
                cx.stop_propagation();
            }
        });
    }
}

/// Where a cell's text stands, on a whole device pixel, so that each text has one raster.
fn snapped(cell: Point<Pixels>, baseline: Pixels, window: &Window) -> Point<Pixels> {
    let scale = window.scale_factor();
    let snap = |at: Pixels| px((at.as_f32() * scale).round() / scale);
    point(snap(cell.x), snap(cell.y + baseline))
}

fn paint_line(line: &Line, span: Bounds<Pixels>, window: &mut Window) {
    let color = glyphs::ink(line.color, line.faint);
    let at = |y: Pixels| point(span.origin.x, span.origin.y + y);
    let flat = |y: Pixels, window: &mut Window| {
        let line = Bounds::new(at(y), size(span.size.width, px(1.)));
        window.paint_quad(fill(line, color));
    };
    let height = span.size.height;
    match line.stroke {
        Stroke::Under => flat(height - px(3.), window),
        Stroke::Double => {
            flat(height - px(4.), window);
            flat(height - px(2.), window);
        }
        Stroke::Through => flat(height * 0.55, window),
        Stroke::Over => flat(px(1.), window),
        Stroke::Wavy => {
            let style = UnderlineStyle {
                thickness: px(1.),
                color: Some(color),
                wavy: true,
            };
            window.paint_underline(at(height - px(4.)), span.size.width, &style);
        }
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
        Arc, Bounds, Cells, Duration, Grid, KeyDownEvent, Keystroke, Layout, Request, Rgb,
        key_request, limits, point, px, size,
    };
    use crate::terminal::engine::{Engine, Ghostty};
    use ghostty_vt::Theme;

    const GRID: Grid = Grid {
        columns: 12,
        rows: 3,
        cell_width: 8,
        cell_height: 16,
    };
    const THEME: Theme = Theme {
        foreground: Rgb(250, 250, 250),
        background: Rgb(5, 5, 5),
        cursor: Rgb(250, 250, 250),
        ansi: [Rgb(200, 0, 0); 16],
    };

    #[test]
    fn time_in_which_the_thread_does_nothing_costs_nothing() {
        let cost = super::Cost::begin();
        std::thread::sleep(Duration::from_millis(300));
        assert!(cost.so_far() < Duration::from_millis(100));
        // And what it does costs what it takes of the processor.
        let cost = super::Cost::begin();
        let began = std::time::Instant::now();
        let mut sum = 0u64;
        while cost.so_far() < Duration::from_millis(20) {
            sum = std::hint::black_box(sum.wrapping_add(1));
            assert!(began.elapsed() < Duration::from_secs(20));
        }
    }

    #[test]
    fn unchanged_rows_are_the_same_rows_in_the_next_frame() {
        let mut engine = Ghostty::new(GRID, &THEME).unwrap();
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
        let mut engine = Ghostty::new(GRID, &THEME).unwrap();
        for (key, text, expected) in [
            ("enter", Some("\n"), &b"\r"[..]),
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

    /// Every key of a US keyboard with Control, with and without Shift, as GPUI gives them: a
    /// shifted symbol comes as that symbol, without Shift and without text.
    #[test]
    fn every_control_key_of_a_us_keyboard_sends_what_a_terminal_does() {
        let mut engine = Ghostty::new(GRID, &THEME).unwrap();
        let mut sent = |key: &str| {
            let request = key_request(&pressed(key, None)).unwrap();
            engine.apply(request).unwrap().input
        };
        for letter in 'a'..='z' {
            let expected = [letter as u8 - b'a' + 1];
            assert_eq!(sent(&format!("ctrl-{letter}")), expected, "{letter}");
        }
        for (key, expected) in [
            ("space", 0x00),
            ("@", 0x00),
            ("2", 0x00),
            ("[", 0x1b),
            ("3", 0x1b),
            ("\\", 0x1c),
            ("4", 0x1c),
            ("|", 0x1c),
            ("]", 0x1d),
            ("5", 0x1d),
            ("^", 0x1e),
            ("6", 0x1e),
            ("~", 0x1e),
            ("{", 0x1b),
            ("}", 0x1d),
            ("_", 0x1f),
            ("/", 0x1f),
            ("7", 0x1f),
            ("8", 0x7f),
            ("?", 0x7f),
        ] {
            assert_eq!(sent(&format!("ctrl-{key}")), [expected], "{key}");
        }
        // The others have no control character: a digit is sent as it is, and a symbol not at all.
        for digit in ["0", "1", "9"] {
            assert_eq!(sent(&format!("ctrl-{digit}")), digit.as_bytes());
        }
        for symbol in "-=;',.`!#$%&*()+:\"<>".chars() {
            let key = match symbol {
                '-' => "ctrl--".into(),
                symbol => format!("ctrl-{symbol}"),
            };
            assert_eq!(sent(&key), b"", "{key}");
        }
        // A program that asks for every key is told the real one, with its Shift.
        engine.feed(b"\x1b[>1u").unwrap();
        let request = key_request(&pressed("ctrl-_", None)).unwrap();
        assert_eq!(engine.apply(request).unwrap().input, b"\x1b[45;6u");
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
