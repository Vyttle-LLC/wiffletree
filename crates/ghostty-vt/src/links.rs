//! Links printed as plain text.

use crate::untrusted::{LONGEST_LINK, web_link};
use crate::{Row, Screen, Width};

/// What ends a printed link, which no URL may hold. `link_end` decides on brackets and quotes.
const DELIMITERS: [char; 7] = ['"', '<', '>', '`', '|', '{', '}'];
/// What a sentence puts after a link.
const TRAILING: [char; 7] = ['.', ',', ';', ':', '!', '?', '\''];

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    Back,
    Forward,
}

impl Screen {
    /// The `http` or `https` link printed as plain text under a cell, if any. It is followed across
    /// the rows it wraps over, and is `None` when some of them are out of view. A link is returned
    /// whole: one inside another, as in `https://a.example/?to=https://b.example`, is part of it.
    pub fn printed_link(&self, column: u16, row: u16) -> Option<String> {
        let (mut column, row) = (usize::from(column), usize::from(row));
        let cells = &self.rows.get(row)?.cells;
        // A wide character's second cell stands for its first.
        if cells.get(column)?.width == Width::Spacer
            && column > 0
            && cells[column - 1].width == Width::Wide
        {
            column -= 1;
        }
        let own = text(&self.rows[row], column);
        if own.is_empty() || own.contains(ends_word) {
            return None;
        }
        let mut word = word_end(&self.rows, column, row, Direction::Back)?;
        word.reverse();
        let under = word.len();
        word.extend(own.chars());
        word.extend(word_end(&self.rows, column, row, Direction::Forward)?);
        let mut start = 0;
        while start <= under {
            if !starts_link(&word[start..]) {
                start += 1;
                continue;
            }
            let end = link_end(&word, start);
            if under < end {
                return web_link(&word[start..end].iter().collect::<String>());
            }
            start = end;
        }
        None
    }
}

fn text(row: &Row, column: usize) -> &str {
    &row.text[row.cells[column].text.clone()]
}

fn ends_word(c: char) -> bool {
    c.is_whitespace() || DELIMITERS.contains(&c)
}

fn starts_link(word: &[char]) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        let length = scheme.len();
        word.len() >= length
            && (scheme.chars().zip(word)).all(|(expected, c)| expected == c.to_ascii_lowercase())
    })
}

/// Where a link that starts in a word ends: before a bracket that closes one opened before the
/// link, before the quote it is in, and before any punctuation after it.
fn link_end(word: &[char], start: usize) -> usize {
    let quoted = start > 0 && word[start - 1] == '\'';
    let mut open = Vec::new();
    let mut end = start;
    for &c in &word[start..] {
        match c {
            '(' => open.push(')'),
            '[' => open.push(']'),
            ')' | ']' => match open.iter().rposition(|&closer| closer == c) {
                Some(matching) => open.truncate(matching),
                None => break,
            },
            '\'' if quoted => break,
            _ => {}
        }
        end += 1;
    }
    while end > start && TRAILING.contains(&word[end - 1]) {
        end -= 1;
    }
    end
}

/// The characters from a cell to the end of its word, not the cell's own, nearest first. `None`
/// when the word goes on out of view or is longer than a link may be, because a link cut there
/// could name another host.
fn word_end(
    rows: &[Row],
    mut column: usize,
    mut row: usize,
    direction: Direction,
) -> Option<Vec<char>> {
    let mut found = Vec::new();
    while found.len() < LONGEST_LINK {
        let last = rows[row].cells.len() - 1;
        match direction {
            Direction::Forward if column < last => column += 1,
            Direction::Back if column > 0 => column -= 1,
            Direction::Forward if !rows[row].wraps => return Some(found),
            Direction::Back if !rows[row].continues => return Some(found),
            Direction::Forward => {
                row += 1;
                column = 0;
                rows.get(row)?.cells.first()?;
            }
            Direction::Back => {
                row = row.checked_sub(1)?;
                column = rows[row].cells.len().checked_sub(1)?;
            }
        }
        if rows[row].cells[column].width == Width::Spacer {
            continue;
        }
        let text = text(&rows[row], column);
        if text.is_empty() || text.contains(ends_word) {
            return Some(found);
        }
        match direction {
            Direction::Forward => found.extend(text.chars()),
            Direction::Back => found.extend(text.chars().rev()),
        }
    }
    None
}
