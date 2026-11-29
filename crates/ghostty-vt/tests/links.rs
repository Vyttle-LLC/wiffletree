//! Links printed as plain text, as the pane finds them under the pointer.
#![cfg(target_os = "macos")]

use ghostty_vt::{Screen, Scroll, Size, Terminal};

const SIZE: Size = Size {
    columns: 20,
    rows: 5,
    cell_width: 10,
    cell_height: 20,
};
const WIDE: Size = Size {
    columns: 40,
    ..SIZE
};

fn terminal(size: Size, output: &str) -> Terminal {
    let mut terminal = Terminal::new(size).unwrap();
    terminal.feed(output.as_bytes()).unwrap();
    terminal
}

fn screen(terminal: &mut Terminal) -> Screen {
    let mut screen = Screen::new().unwrap();
    screen.update(terminal).unwrap();
    screen
}

fn link(size: Size, output: &str, column: u16, row: u16) -> Option<String> {
    screen(&mut terminal(size, output)).printed_link(column, row)
}

#[test]
fn a_link_is_found_across_the_rows_it_wraps_over() {
    let link = "https://device.example/start?code=ABCD-EFGH";
    let screen = screen(&mut terminal(SIZE, &format!("open {link}. Then")));
    for (column, row) in [(5, 0), (19, 0), (0, 1), (19, 1), (0, 2), (7, 2)] {
        assert_eq!(screen.printed_link(column, row).as_deref(), Some(link));
    }
    for (column, row) in [(0, 0), (4, 0), (8, 2), (10, 2), (0, 4), (0, 5), (20, 0)] {
        assert_eq!(screen.printed_link(column, row), None, "{column} {row}");
    }
}

#[test]
fn every_cell_of_a_link_gives_all_of_it_and_no_other_cell_gives_any() {
    for (text, expected) in [
        ("(http://a.example)", "http://a.example"),
        ("see:http://a.ex/b.", "http://a.ex/b"),
        ("\"http://a.ex/b,c\"", "http://a.ex/b,c"),
        ("http://a.ex/?to=http://b.ex", "http://a.ex/?to=http://b.ex"),
        ("http://a.ex/http://b.ex/c.", "http://a.ex/http://b.ex/c"),
        ("http://a.exhttp://b.ex", "http://a.exhttp://b.ex"),
        ("http://a.ex/(http://b.ex)", "http://a.ex/(http://b.ex)"),
        ("http://a.ex/x_(y)", "http://a.ex/x_(y)"),
        ("[t](http://a.ex/x_(y))", "http://a.ex/x_(y)"),
        ("http://a.ex/'http://b.ex'/", "http://a.ex/'http://b.ex'/"),
        ("'http://a.ex/b',", "http://a.ex/b"),
        ("'http://a.ex/b'c", "http://a.ex/b"),
        ("'http://a.ex/http://b.ex'/c", "http://a.ex/http://b.ex"),
        ("[http://[::1]:3000/a]", "http://[::1]:3000/a"),
        ("HTTPS://A.ex/b", "HTTPS://A.ex/b"),
    ] {
        let screen = screen(&mut terminal(WIDE, text));
        let start = text.find(expected).unwrap() as u16;
        for column in 0..40 {
            let inside = (start..start + expected.len() as u16).contains(&column);
            let found = screen.printed_link(column, 0);
            assert_eq!(
                found.as_deref(),
                inside.then_some(expected),
                "{text} {column}"
            );
        }
    }
}

#[test]
fn a_cell_of_several_characters_keeps_their_order() {
    let text = "http://a.ex/e\u{301}x";
    for column in [0, 12, 13] {
        assert_eq!(link(SIZE, text, column, 0).as_deref(), Some(text));
    }
}

#[test]
fn only_a_safe_web_link_is_one() {
    for text in [
        "http://u@evil.ex",
        "file://a.example/etc",
        "http://",
        "ssh://a.example/",
        "http://a.ex\\.evil.com",
    ] {
        for column in 0..20 {
            assert_eq!(link(SIZE, text, column, 0), None, "{text}");
        }
    }
}

#[test]
fn a_blank_cell_or_a_delimiter_ends_a_link() {
    for (text, column) in [
        ("http://a.ex\x1b[C.evil.com", 11),
        ("http://a.ex .evil.com", 11),
        ("http://a.ex)bar", 11),
        ("http://a.ex<foo", 11),
        ("<a href=\"http://a.ex\">", 20),
    ] {
        assert_eq!(link(WIDE, text, column, 0), None, "{text}");
        assert_eq!(
            link(WIDE, text, column - 1, 0).as_deref(),
            Some("http://a.ex")
        );
    }
}

#[test]
fn a_link_after_one_that_ended_is_its_own() {
    let found = |column| link(WIDE, "(http://a.ex)(http://b.ex)", column, 0);
    assert_eq!(found(5).as_deref(), Some("http://a.ex"));
    assert_eq!(found(12), None);
    assert_eq!(found(18).as_deref(), Some("http://b.ex"));
}

#[test]
fn both_cells_of_a_wide_character_are_in_its_link() {
    for column in 12..16 {
        let found = link(SIZE, "http://a.ex/日本", column, 0);
        assert_eq!(found.as_deref(), Some("http://a.ex/日本"));
    }
    assert_eq!(link(SIZE, "http://a.ex/日本", 16, 0), None);
    // The blank cell a wide character was wrapped at.
    let wrapped = |column| link(SIZE, "http://a.example/xx界", column, 0);
    assert_eq!(wrapped(19), None);
    assert_eq!(wrapped(18).as_deref(), Some("http://a.example/xx界"));
}

#[test]
fn a_link_that_goes_on_out_of_view_is_not_one() {
    let mut above = terminal(SIZE, "http://aa.example/?tohttp://b.ex/ x");
    let whole = "http://aa.example/?tohttp://b.ex/";
    assert_eq!(
        screen(&mut above).printed_link(5, 1).as_deref(),
        Some(whole)
    );
    above.feed(b"\r\n\r\n\r\n\r\n").unwrap();
    let cut = screen(&mut above);
    assert!(cut.rows[0].text.ends_with("ttp://b.ex/ x") && cut.rows[0].continues);
    assert_eq!(cut.printed_link(5, 0), None);

    let mut below = terminal(SIZE, "\r\n\r\n\r\nhttp://aaa.example.evil.test/ x\r\n\r\n");
    below.resize(Size { rows: 4, ..SIZE }).unwrap();
    below.scroll(Scroll::ToTop).unwrap();
    let cut = screen(&mut below);
    assert_eq!(cut.rows[3].text, "http://aaa.example.e");
    assert_eq!(cut.printed_link(0, 3), None);
}

#[test]
fn a_word_too_long_to_read_whole_gives_no_link_inside_it() {
    let tall = Size {
        columns: 100,
        rows: 50,
        ..SIZE
    };
    let text = format!("http://a.ex/{}http://b.ex/", "x".repeat(2088));
    assert_eq!(link(tall, &text, 5, 21), None);
}

#[test]
fn a_link_does_not_reach_into_a_new_line() {
    let found = |row| link(SIZE, "http://a.example/abc\r\ndef", 0, row);
    assert_eq!(found(0).as_deref(), Some("http://a.example/abc"));
    assert_eq!(found(1), None);
}
