//! What a row puts on the screen, and the glyphs it is drawn with. Each cell's text is shaped once
//! and kept, so a row that changes costs lookups, and a program's colors cost nothing to shape.
use super::{
    engine::{Frame, Row},
    limits,
    screen::rgb,
};
use crate::palette::mono_font;
use ghostty_vt::{Cell, Rgb, Underline, Width};
use gpui::*;
use std::{cell::Cell as Flag, collections::HashMap, ops::Range, rc::Rc, sync::Arc, time::Instant};

/// Fonts looked in for a prompt's icons, which the terminal's own font may lack.
const ICON_FONTS: [&str; 3] = [
    "Symbols Nerd Font Mono",
    "Symbols Nerd Font",
    "JetBrainsMono Nerd Font Mono",
];

pub(super) fn face(bold: bool, italic: bool) -> Font {
    let mut face = font(mono_font());
    face.fallbacks = Some(FontFallbacks::from_fonts(
        ICON_FONTS.map(String::from).to_vec(),
    ));
    if bold {
        face = face.bold();
    }
    if italic {
        face = face.italic();
    }
    face
}

/// The text of one cell.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ink {
    pub(super) column: u16,
    /// Where it is in the row's text.
    pub(super) text: Range<usize>,
    pub(super) color: Rgb,
    pub(super) faint: bool,
    bold: bool,
    italic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stroke {
    Under,
    Double,
    Wavy,
    Through,
    Over,
}

/// A line drawn along cells next to each other.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub(super) columns: Range<u16>,
    pub(super) stroke: Stroke,
    pub(super) color: Rgb,
    pub(super) faint: bool,
}

/// What a row draws.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Plan {
    pub(super) backgrounds: Vec<(Range<u16>, Rgb)>,
    pub(super) inks: Vec<Ink>,
    pub(super) lines: Vec<Line>,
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

fn strokes(cell: &Cell) -> impl Iterator<Item = Stroke> {
    let under = match cell.attributes.underline {
        Underline::None => cell.linked.then_some(Stroke::Under),
        Underline::Double => Some(Stroke::Double),
        Underline::Curly => Some(Stroke::Wavy),
        Underline::Single | Underline::Dotted | Underline::Dashed => Some(Stroke::Under),
    };
    let through = cell.attributes.strikethrough.then_some(Stroke::Through);
    let over = cell.attributes.overline.then_some(Stroke::Over);
    [under, through, over].into_iter().flatten()
}

impl Plan {
    /// Every cell keeps its first character and its background. What else it draws, characters on
    /// top of others and lines, is drawn until `extras` are.
    pub(super) fn new(row: &Row, frame: &Frame, extras: usize) -> Self {
        let mut plan = Self::default();
        let mut spent = 0;
        for (column, cell) in (0u16..).zip(&row.cells) {
            let (color, background) = cell_colors(cell, frame);
            if let Some(background) = background {
                match plan.backgrounds.last_mut() {
                    Some((span, last)) if span.end == column && *last == background => {
                        span.end += 1;
                    }
                    _ => plan.backgrounds.push((column..column + 1, background)),
                }
            }
            if cell.width != Width::Spacer {
                for stroke in strokes(cell) {
                    let color = match stroke {
                        Stroke::Through | Stroke::Over => color,
                        _ => cell.underline_color.unwrap_or(color),
                    };
                    plan.draw_line(column, cell, stroke, color, &mut spent, extras);
                }
            }
            let text = &row.text[cell.text.clone()];
            if text.is_empty() || text == " " || cell.attributes.invisible {
                continue;
            }
            spent += text.chars().count() - 1;
            let first = text.chars().next().map_or(0, char::len_utf8);
            let length = if spent > extras { first } else { text.len() };
            plan.inks.push(Ink {
                column,
                text: cell.text.start..cell.text.start + length,
                color,
                faint: cell.attributes.faint,
                bold: cell.attributes.bold,
                italic: cell.attributes.italic,
            });
        }
        plan
    }

    fn draw_line(
        &mut self,
        column: u16,
        cell: &Cell,
        stroke: Stroke,
        color: Rgb,
        spent: &mut usize,
        extras: usize,
    ) {
        let faint = cell.attributes.faint;
        let end = column + if cell.width == Width::Wide { 2 } else { 1 };
        let goes_on = |line: &&mut Line| {
            (line.stroke, line.color, line.faint) == (stroke, color, faint)
                && line.columns.end == column
        };
        // A cell has at most three, so the line that goes on is one of the last three.
        match self.lines.iter_mut().rev().take(3).find(goes_on) {
            Some(line) => line.columns.end = end,
            None if *spent < extras => {
                *spent += 1;
                self.lines.push(Line {
                    columns: column..end,
                    stroke,
                    color,
                    faint,
                });
            }
            None => {}
        }
    }
}

pub(super) fn ink(color: Rgb, faint: bool) -> Hsla {
    let color = rgb(color);
    if faint { color.opacity(0.6) } else { color }
}

struct Mark {
    font: FontId,
    glyph: GlyphId,
    emoji: bool,
    offset: Point<Pixels>,
}

/// One cell's text, shaped.
pub(super) struct Shaped {
    marks: Vec<Mark>,
    /// The kinds of raster that were made, by how bright the text is: the system draws five.
    made: Flag<u8>,
}

/// The time one draw has for what it has not done before: shaping text and making rasters.
pub(super) struct Budget {
    until: Option<Instant>,
    pub(super) spent: bool,
}

impl Budget {
    pub(super) fn new(time: std::time::Duration) -> Self {
        Self {
            until: Instant::now().checked_add(time),
            spent: false,
        }
    }

    pub(super) fn is_left(&mut self) -> bool {
        self.spent |= self.until.is_some_and(|until| Instant::now() >= until);
        !self.spent
    }
}

impl Shaped {
    /// Whether its raster was made before, or there is time to make it now.
    fn has_raster(&self, color: Hsla, budget: &mut Budget) -> bool {
        let light = Rgba::from(color);
        let luminance = 0.2126 * light.r + 0.7152 * light.g + 0.0722 * light.b;
        let kind = 1 << (4. * luminance + 0.5).clamp(0., 4.) as u8;
        if self.made.get() & kind == 0 {
            if !budget.is_left() {
                return false;
            }
            self.made.set(self.made.get() | kind);
        }
        true
    }

    /// Draws it with its baseline's left end at `origin`, unless there is no time to.
    pub(super) fn paint(
        &self,
        origin: Point<Pixels>,
        size: Pixels,
        color: Hsla,
        budget: &mut Budget,
        window: &mut Window,
    ) {
        if !self.has_raster(color, budget) {
            return;
        }
        for mark in &self.marks {
            let at = origin + mark.offset;
            // A glyph the system cannot draw leaves its cell blank.
            let _ = if mark.emoji {
                window.paint_emoji(at, mark.font, mark.glyph, size)
            } else {
                window.paint_glyph(at, mark.font, mark.glyph, size, color)
            };
        }
    }
}

/// The shaped texts of every tab, at one size of one font.
#[derive(Default)]
pub(super) struct Glyphs {
    /// By whether they are bold and italic.
    texts: [HashMap<Box<str>, Rc<Shaped>>; 4],
    count: usize,
    size: Pixels,
    scale: f32,
    font: SharedString,
    /// Changes when rows shaped before no longer go.
    generation: usize,
}

impl Glyphs {
    /// Forgets what was shaped for another font or size, and everything once there is too much.
    fn prepare(&mut self, size: Pixels, window: &Window) {
        let font = mono_font();
        let scale = window.scale_factor();
        let same = self.size == size && self.scale == scale && self.font == font;
        if !same {
            self.generation += 1;
        }
        if !same || self.count >= limits::TEXTS {
            self.texts = Default::default();
            self.count = 0;
        }
        (self.size, self.scale, self.font) = (size, scale, font);
    }

    fn shape(
        &mut self,
        text: &str,
        ink: &Ink,
        budget: &mut Budget,
        window: &Window,
    ) -> Option<Rc<Shaped>> {
        let style = usize::from(ink.bold) | usize::from(ink.italic) << 1;
        if let Some(shaped) = self.texts[style].get(text) {
            return Some(shaped.clone());
        }
        if !budget.is_left() {
            return None;
        }
        let run = TextRun {
            len: text.len(),
            font: face(ink.bold, ink.italic),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let layout = (window.text_system()).layout_line(text, self.size, &[run], None);
        let marks = (layout.runs.iter()).flat_map(|run| {
            run.glyphs.iter().map(|glyph| Mark {
                font: run.font_id,
                glyph: glyph.id,
                emoji: glyph.is_emoji,
                offset: glyph.position,
            })
        });
        let shaped = Rc::new(Shaped {
            marks: marks.collect(),
            made: Flag::new(0),
        });
        self.texts[style].insert(text.into(), shaped.clone());
        self.count += 1;
        Some(shaped)
    }
}

/// A row as it was last drawn, kept while the engine gives the same one.
pub(super) struct Drawn {
    pub(super) row: Arc<Row>,
    pub(super) plan: Plan,
    /// The shaped texts of its inks, as far as the time went.
    pub(super) shaped: Vec<Rc<Shaped>>,
    colors: (Rgb, Rgb),
}

impl Drawn {
    /// The text of a cell, when it has any that is drawn.
    pub(super) fn at(&self, column: u16) -> Option<&Shaped> {
        let index = self.plan.inks.iter().position(|ink| ink.column == column)?;
        self.shaped.get(index).map(Rc::as_ref)
    }

    fn is_whole(&self) -> bool {
        self.shaped.len() == self.plan.inks.len()
    }
}

/// The drawn rows of one tab.
#[derive(Default)]
pub(super) struct Shapes {
    /// `None` until a row is first planned.
    pub(super) rows: Vec<Option<Drawn>>,
    generation: usize,
    /// Where the next draw starts, so that every row has its turn.
    pub(super) next: usize,
    /// Something is left that this draw had no time for.
    pub(super) behind: bool,
}

impl Shapes {
    pub(super) fn update(
        &mut self,
        frame: &Frame,
        size: Pixels,
        glyphs: &mut Glyphs,
        budget: &mut Budget,
        window: &Window,
    ) {
        glyphs.prepare(size, window);
        if self.generation != glyphs.generation {
            self.rows.clear();
            self.generation = glyphs.generation;
        }
        self.rows.resize_with(frame.rows.len(), || None);
        self.behind = false;
        let count = frame.rows.len();
        let extras = limits::EXTRAS / count.max(1);
        let colors = (frame.foreground, frame.background);
        for index in (0..count).map(|step| (self.next + step) % count) {
            let row = &frame.rows[index];
            let same = |drawn: &&mut Drawn| Arc::ptr_eq(&drawn.row, row) && drawn.colors == colors;
            let kept = self.rows[index].as_mut().filter(same);
            if kept.as_ref().is_some_and(|drawn| drawn.is_whole()) {
                continue;
            }
            if !budget.is_left() {
                (self.next, self.behind) = (index, true);
                return;
            }
            let drawn = match kept {
                Some(drawn) => drawn,
                None => self.rows[index].insert(Drawn {
                    row: row.clone(),
                    plan: Plan::new(row, frame, extras.min(row.cells.len())),
                    shaped: Vec::new(),
                    colors,
                }),
            };
            for ink in &drawn.plan.inks[drawn.shaped.len()..] {
                let text = &row.text[ink.text.clone()];
                let Some(shaped) = glyphs.shape(text, ink, budget, window) else {
                    (self.next, self.behind) = (index, true);
                    return;
                };
                drawn.shaped.push(shaped);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    // Not a glob: gpui's `test` attribute would shadow the standard one.
    use super::{Arc, Budget, Frame, Glyphs, Ink, Line, Plan, Rgb, Shapes, Stroke, limits, px};
    use crate::terminal::engine::{Engine, Ghostty};
    use ghostty_vt::{Size as Grid, Theme};
    use std::time::Duration;

    const RED: Rgb = Rgb(200, 0, 0);
    const WHITE: Rgb = Rgb(250, 250, 250);
    const DARK: Rgb = Rgb(5, 5, 5);

    /// The frame after a recorded stream.
    fn frame_of(output: &str, columns: u16, rows: u16) -> Frame {
        let theme = Theme {
            foreground: WHITE,
            background: DARK,
            cursor: WHITE,
            ansi: [RED; 16],
        };
        let grid = Grid {
            columns,
            rows,
            cell_width: 8,
            cell_height: 16,
        };
        let mut engine = Ghostty::new(grid, &theme).unwrap();
        engine.feed(output.as_bytes()).unwrap();
        engine.frame().unwrap()
    }

    fn frame(output: &str) -> Frame {
        frame_of(output, 12, 3)
    }

    fn plan(output: &str) -> Plan {
        let frame = frame(output);
        Plan::new(&frame.rows[0], &frame, 12)
    }

    fn texts(output: &str) -> Vec<(u16, String)> {
        let frame = frame(output);
        let row = &frame.rows[0];
        let inks = Plan::new(row, &frame, 12).inks;
        let text = |ink: Ink| (ink.column, row.text[ink.text].to_owned());
        inks.into_iter().map(text).collect()
    }

    #[test]
    fn each_cell_with_text_is_drawn_in_its_column_and_blank_ones_are_not() {
        let drawn = |parts: &[(u16, &str)]| -> Vec<_> {
            let part = |(column, text): &(u16, &str)| (*column, (*text).to_owned());
            parts.iter().map(part).collect()
        };
        assert_eq!(texts("ab"), drawn(&[(0, "a"), (1, "b")]));
        assert_eq!(texts("a界b"), drawn(&[(0, "a"), (1, "界"), (3, "b")]));
        assert_eq!(
            texts("ae\u{301} b"),
            drawn(&[(0, "a"), (1, "e\u{301}"), (3, "b")])
        );
        assert_eq!(texts("a\x1b[5Gb"), drawn(&[(0, "a"), (4, "b")]));
        let family = "👩\u{200d}👩\u{200d}👧\u{200d}👦";
        assert_eq!(
            texts(&format!("\x1b[?2027h{family}")),
            drawn(&[(0, family)])
        );
        assert_eq!(texts("a\x1b[8mb"), drawn(&[(0, "a")]), "concealed");
    }

    #[test]
    fn styles_reach_what_is_drawn() {
        let inks = plan("a\x1b[1;3mb\x1b[0;2;31mc\x1b[0;7md\x1b[0;38;2;9;8;7me").inks;
        assert_eq!(
            (inks[0].bold, inks[0].italic, inks[0].color),
            (false, false, WHITE)
        );
        assert_eq!((inks[1].bold, inks[1].italic), (true, true));
        assert_eq!((inks[2].faint, inks[2].color), (true, RED));
        assert_eq!(inks[3].color, DARK);
        assert_eq!(inks[4].color, Rgb(9, 8, 7));
        let faint = super::ink(RED, true);
        assert_eq!((super::rgb(RED).a, faint.a), (1., 0.6));
    }

    #[test]
    fn backgrounds_next_to_each_other_are_drawn_as_one() {
        let backgrounds = plan("a\x1b[41mbc\x1b[7md\x1b[0m \x1b[48;2;9;8;7me").backgrounds;
        assert_eq!(
            backgrounds,
            [(1..3, RED), (3..4, WHITE), (5..6, Rgb(9, 8, 7))]
        );
    }

    #[test]
    fn lines_go_under_through_and_over_and_join() {
        let line = |columns, stroke, color| Line {
            columns,
            stroke,
            color,
            faint: false,
        };
        assert_eq!(
            plan("\x1b[4;9;53mab\x1b[0mc\x1b[4:2md\x1b[4:3;58:2::9:8:7me").lines,
            [
                line(0..2, Stroke::Under, WHITE),
                line(0..2, Stroke::Through, WHITE),
                line(0..2, Stroke::Over, WHITE),
                line(3..4, Stroke::Double, WHITE),
                line(4..5, Stroke::Wavy, Rgb(9, 8, 7)),
            ]
        );
        let link = plan("\x1b]8;;https://a.example\x1b\\ab\x1b]8;;\x1b\\c").lines;
        assert_eq!(link, [line(0..2, Stroke::Under, WHITE)]);
        assert_eq!(plan("\x1b[4m界").lines, [line(0..2, Stroke::Under, WHITE)]);
    }

    #[test]
    fn a_row_draws_only_so_much_besides_each_cells_first_character() {
        let marks = "\u{301}".repeat(10);
        let frame = frame(&format!("a{marks}").repeat(12));
        let row = &frame.rows[0];
        let inks = Plan::new(row, &frame, 12).inks;
        assert_eq!(inks.len(), 12, "every cell is drawn");
        let drawn: usize = (inks.iter())
            .map(|ink| row.text[ink.text.clone()].chars().count())
            .sum();
        assert!(drawn <= 12 + 12, "{drawn}");
        assert_eq!(row.text[inks[0].text.clone()], format!("a{marks}"));
        // A line of its own color under every cell.
        let lined: String = (0..12).map(|n| format!("\x1b[4;58:2::{n}:0:0ma")).collect();
        let lined = super::tests::frame(&lined);
        assert_eq!(Plan::new(&lined.rows[0], &lined, 12).lines.len(), 12);
        assert_eq!(Plan::new(&lined.rows[0], &lined, 5).lines.len(), 5);
        // Ordinary accents keep theirs.
        let accents = texts(&"e\u{301}".repeat(12));
        assert!(accents.iter().all(|(_, text)| text == "e\u{301}"));
    }

    #[gpui::test]
    fn the_largest_screen_draws_no_more_than_its_limit_whatever_it_shows(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            let (columns, rows) = (limits::COLUMNS, limits::ROWS);
            let cells = usize::from(columns) * usize::from(rows);
            let cell = |n: usize| {
                let (a, b) = (n % 2, n % 251);
                format!("\x1b[4;9;53;38;2;{b};0;{a};48;2;{a};{b};0;58:2::{b}:{a}:0mx\u{301}\u{302}")
            };
            let output: String = (0..cells).map(cell).collect();
            let frame = frame_of(&output, columns, rows);
            let mut shapes = Shapes::default();
            let mut budget = Budget::new(Duration::MAX);
            shapes.update(&frame, px(12.), &mut Glyphs::default(), &mut budget, window);
            let primitives: usize = (shapes.rows.iter().flatten())
                .map(|drawn| {
                    let marks: usize = drawn.shaped.iter().map(|shaped| shaped.marks.len()).sum();
                    drawn.plan.backgrounds.len() + drawn.plan.lines.len() + marks
                })
                .sum();
            let drawn = shapes.rows.iter().flatten().count();
            assert_eq!(drawn, usize::from(rows));
            assert!(primitives <= 2 * cells + limits::EXTRAS, "{primitives}");
        });
    }

    #[gpui::test]
    fn a_draw_out_of_time_leaves_rows_for_the_next_which_goes_on_there(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            let frame = frame("a\r\nb\r\nc");
            let mut glyphs = Glyphs::default();
            let mut shapes = Shapes::default();
            let mut update = |shapes: &mut Shapes, frame: &Frame, time| {
                let mut budget = Budget::new(time);
                shapes.update(frame, px(12.), &mut glyphs, &mut budget, window);
                let drawn: Vec<_> = shapes.rows.iter().map(Option::is_some).collect();
                (drawn, shapes.behind, shapes.next)
            };
            let (none, all) = (vec![false; 3], vec![true; 3]);
            shapes.next = 1;
            assert_eq!(update(&mut shapes, &frame, Duration::ZERO), (none, true, 1));
            assert_eq!(
                update(&mut shapes, &frame, Duration::MAX),
                (all.clone(), false, 1)
            );
            // Rows that did not change need no time.
            shapes.next = 2;
            assert_eq!(update(&mut shapes, &frame, Duration::ZERO), (all, false, 2));
            let changed = super::tests::frame("a\r\nb\r\nd");
            let rows = [&frame.rows[0], &frame.rows[1], &changed.rows[2]];
            let changed = Frame {
                rows: rows.map(Arc::clone).to_vec(),
                ..changed
            };
            shapes.next = 0;
            update(&mut shapes, &changed, Duration::ZERO);
            assert_eq!((shapes.next, shapes.behind), (2, true));
        });
    }

    #[gpui::test]
    fn texts_shaped_before_need_no_time_and_there_are_only_so_many(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            let plan = plan("ab");
            let mut glyphs = Glyphs::default();
            glyphs.prepare(px(12.), window);
            let (mut none, mut all) = (Budget::new(Duration::ZERO), Budget::new(Duration::MAX));
            let ink = &plan.inks[0];
            assert!(glyphs.shape("a", ink, &mut none, window).is_none());
            assert!(glyphs.shape("a", ink, &mut all, window).is_some());
            assert!(glyphs.shape("a", ink, &mut none, window).is_some());
            glyphs.count = limits::TEXTS;
            glyphs.prepare(px(12.), window);
            assert!(glyphs.shape("a", ink, &mut none, window).is_none());
        });
    }

    #[gpui::test]
    fn a_raster_is_made_only_while_there_is_time_and_once_for_each_brightness(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            let plan = plan("a");
            let mut glyphs = Glyphs::default();
            glyphs.prepare(px(12.), window);
            let (mut none, mut all) = (Budget::new(Duration::ZERO), Budget::new(Duration::MAX));
            let text = glyphs.shape("a", &plan.inks[0], &mut all, window).unwrap();
            let (light, dark) = (super::rgb(WHITE), super::rgb(DARK));
            assert!(!text.has_raster(light, &mut none));
            assert!(none.spent, "and the draw is behind");
            assert!(text.has_raster(light, &mut all));
            assert!(text.has_raster(light, &mut none));
            assert!(!text.has_raster(dark, &mut none));
        });
    }

    #[gpui::test]
    fn rows_are_drawn_anew_for_another_size_or_color_and_gone_on_with_when_partly_drawn(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            let frame = frame("abc");
            let (mut glyphs, mut shapes) = (Glyphs::default(), Shapes::default());
            let mut update = |shapes: &mut Shapes, frame: &Frame, size, time| {
                let mut budget = Budget::new(time);
                shapes.update(frame, px(size), &mut glyphs, &mut budget, window);
            };
            update(&mut shapes, &frame, 12., Duration::MAX);
            // As a draw leaves it that ran out of time in the row.
            shapes.rows[0].as_mut().unwrap().shaped.truncate(1);
            update(&mut shapes, &frame, 12., Duration::MAX);
            assert_eq!(shapes.rows[0].as_ref().unwrap().shaped.len(), 3);
            let recolored = Frame {
                foreground: RED,
                ..frame.clone()
            };
            update(&mut shapes, &recolored, 12., Duration::MAX);
            let drawn = shapes.rows[0].as_ref().unwrap();
            assert_eq!(drawn.plan.inks[0].color, RED);
            update(&mut shapes, &recolored, 13., Duration::ZERO);
            assert!(shapes.rows.iter().all(Option::is_none));
        });
    }
}
