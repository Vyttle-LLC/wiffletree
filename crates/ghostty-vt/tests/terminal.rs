#![cfg(target_os = "macos")]

use ghostty_vt::*;
use std::time::Duration;

const SIZE: Size = Size {
    columns: 20,
    rows: 5,
    cell_width: 10,
    cell_height: 20,
};

fn terminal(output: &str) -> Terminal {
    let mut terminal = Terminal::new(SIZE).unwrap();
    terminal.feed(output.as_bytes()).unwrap();
    terminal
}

fn screen(terminal: &mut Terminal) -> Screen {
    let mut screen = Screen::new().unwrap();
    screen.update(terminal).unwrap();
    screen
}

fn lines(terminal: &mut Terminal) -> Vec<String> {
    let screen = screen(terminal);
    screen.rows.iter().map(|row| row.text.clone()).collect()
}

fn texts(row: &Row) -> Vec<&str> {
    let cells = row.cells.iter();
    cells.map(|cell| &row.text[cell.text.clone()]).collect()
}

#[test]
fn it_links_the_pinned_version_and_can_move_between_threads() {
    fn sendable<T: Send>() {}
    sendable::<Terminal>();
    sendable::<Screen>();
    assert_eq!(version(), "1.0.2");
}

#[test]
fn a_recorded_stream_draws_the_expected_cells() {
    let mut terminal = terminal(
        "a\x1b[1;3;4:3;58;2;1;2;3;38;2;255;128;0;48;5;1mB\x1b[0m界e\u{301}👩\u{200d}💻\r\n\x1b[2;5;7;8;9;53mx",
    );
    let theme = Theme {
        foreground: Rgb(1, 1, 1),
        background: Rgb(2, 2, 2),
        cursor: Rgb(3, 3, 3),
        ansi: [Rgb(9, 8, 7); 16],
    };
    terminal.set_theme(&theme).unwrap();
    let screen = screen(&mut terminal);
    assert_eq!(
        (screen.foreground, screen.background),
        (theme.foreground, theme.background)
    );
    assert_eq!(screen.cursor_color, Some(theme.cursor));
    let row = &screen.rows[0];
    assert_eq!(row.cells.len(), 20);
    assert_eq!(texts(row)[..5], ["a", "B", "界", "", "e\u{301}"]);
    assert_eq!(
        (row.cells[2].width, row.cells[3].width),
        (Width::Wide, Width::Spacer)
    );
    let (plain, styled) = (&row.cells[0], &row.cells[1]);
    assert_eq!((plain.foreground, plain.background), (None, None));
    assert_eq!(styled.foreground, Some(Rgb(255, 128, 0)));
    assert_eq!(styled.background, Some(Rgb(9, 8, 7)));
    assert_eq!(styled.underline_color, Some(Rgb(1, 2, 3)));
    let attributes = styled.attributes;
    assert!(attributes.bold && attributes.italic && !attributes.faint && !attributes.inverse);
    assert_eq!(attributes.underline, Underline::Curly);
    let other = screen.rows[1].cells[0].attributes;
    assert!(other.faint && other.blink && other.inverse && other.invisible);
    assert!(other.strikethrough && other.overline && !other.bold);
}

#[test]
fn the_cursor_has_a_place_and_shape_and_can_hide() {
    let mut t = terminal("ab\r\nc\x1b[6 q");
    let cursor = screen(&mut t).cursor.unwrap();
    assert_eq!(
        (cursor.column, cursor.row, cursor.shape),
        (1, 1, CursorShape::Bar)
    );
    assert!(!cursor.blinking);
    t.feed(b"\x1b[?25l").unwrap();
    assert_eq!(screen(&mut t).cursor, None);
}

#[test]
fn an_update_reads_again_only_the_rows_that_changed() {
    let mut t = terminal("one\r\ntwo\r\n");
    let mut screen = Screen::new().unwrap();
    assert_eq!(screen.update(&mut t), Ok(Damage::Everything));
    assert_eq!(screen.update(&mut t), Ok(Damage::Nothing));
    assert!(screen.rows.iter().all(|row| !row.changed));
    t.feed(b"three").unwrap();
    assert_eq!(screen.update(&mut t), Ok(Damage::Rows));
    let changed: Vec<bool> = screen.rows.iter().map(|row| row.changed).collect();
    assert_eq!(changed, [false, false, true, false, false]);
    assert_eq!(screen.rows[2].text, "three");
    assert_eq!(screen.rows[0].text, "one");
}

#[test]
fn a_cells_text_is_drawn_up_to_a_limit() {
    let mut t = terminal(&format!("a{}b", "\u{301}".repeat(5000)));
    let screen = screen(&mut t);
    let cells = texts(&screen.rows[0]);
    assert_eq!((cells[0].chars().count(), cells[1]), (16, "b"));
}

#[test]
fn resizing_reflows_and_stays_within_the_grid_limits() {
    let mut t = terminal("0123456789");
    let narrow = Size { columns: 5, ..SIZE };
    assert_eq!(t.resize(narrow), Ok(narrow));
    assert_eq!(lines(&mut t)[..2], ["01234", "56789"]);
    for asked in [0, 1, u16::MAX] {
        let size = Size {
            columns: asked,
            rows: asked,
            cell_width: 0,
            cell_height: 0,
        };
        let used = t.resize(size).unwrap();
        assert!(COLUMNS.contains(&used.columns) && ROWS.contains(&used.rows));
        assert_eq!(screen(&mut t).rows.len(), usize::from(used.rows));
    }
}

#[test]
fn a_program_cannot_change_the_size() {
    for sequence in [
        "\x1b[?40h\x1b[?3h",
        "\x1b[8;50;100t",
        "\x1b[?40h\x1b[?3h\x1b[?3l",
        "\x1b[?40;3h",
        "\x1b[?1049h\x1b[?40;3h",
    ] {
        let mut t = terminal(sequence);
        let screen = screen(&mut t);
        assert_eq!(
            (screen.rows.len(), screen.rows[0].cells.len()),
            (5, 20),
            "{sequence:?}"
        );
    }
}

#[test]
fn column_mode_stays_refused() {
    let history = |t: &Terminal| t.scrollbar().unwrap().total_rows;
    let mut t = terminal(&"line\r\n".repeat(500));
    let held = history(&t);
    // Saved and restored, and in bytes that arrive separately.
    for byte in b"\x1b[?40h\x1b[?3h\x1b[?3l\x1b[?40s\x1b[?40r\x1b[?3h" {
        t.feed(&[*byte]).unwrap();
    }
    assert_eq!(history(&t), held);
    for (start, end) in [("", ""), ("\x1b[?1049h", "\x1b[?1049l")] {
        let mut t = terminal(&"line\r\n".repeat(500));
        t.feed(format!("{start}\x1b[?40;3h{end}").as_bytes())
            .unwrap();
        assert_eq!(history(&t), 5);
    }
}

#[test]
fn the_view_scrolls_through_history_and_back() {
    let mut t = terminal(&(0..50).map(|n| format!("\r\n{n}")).collect::<String>());
    assert_eq!(lines(&mut t), ["45", "46", "47", "48", "49"]);
    t.scroll(Scroll::By(-3)).unwrap();
    assert_eq!(lines(&mut t)[0], "42");
    t.scroll(Scroll::ToRow(11)).unwrap();
    assert_eq!(lines(&mut t)[0], "10");
    let bar = t.scrollbar().unwrap();
    assert_eq!(
        (bar.total_rows, bar.first_row, bar.visible_rows),
        (51, 11, 5)
    );
    t.scroll(Scroll::ToTop).unwrap();
    assert_eq!(lines(&mut t)[1], "0");
    assert_eq!(screen(&mut t).cursor, None);
    t.scroll(Scroll::ToBottom).unwrap();
    assert_eq!(lines(&mut t)[4], "49");
}

fn press(name: &str) -> KeyInput<'_> {
    KeyInput {
        key: Key::named(name),
        ..KeyInput::default()
    }
}

#[test]
fn keys_encode_as_the_shell_expects() {
    let mut t = terminal("");
    let control = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    let option = Modifiers {
        option: true,
        ..Modifiers::default()
    };
    let typed = |text, unshifted| KeyInput {
        text,
        unshifted,
        ..press("a")
    };
    let cases = [
        (typed("a", Some('a')), "a"),
        (
            KeyInput {
                modifiers: shift,
                consumed: shift,
                ..typed("A", Some('a'))
            },
            "A",
        ),
        (
            KeyInput {
                modifiers: control,
                ..typed("a", Some('a'))
            },
            "\x01",
        ),
        (
            KeyInput {
                modifiers: control,
                text: "\u{3}",
                unshifted: Some('c'),
                ..press("c")
            },
            "\x03",
        ),
        (
            KeyInput {
                modifiers: option,
                consumed: option,
                ..typed("å", Some('a'))
            },
            "å",
        ),
        (
            KeyInput {
                text: "日本",
                ..KeyInput::default()
            },
            "日本",
        ),
        (
            KeyInput {
                composing: true,
                ..typed("a", Some('a'))
            },
            "",
        ),
        (
            KeyInput {
                action: KeyAction::Release,
                ..typed("a", Some('a'))
            },
            "",
        ),
        (
            KeyInput {
                action: KeyAction::Repeat,
                ..typed("a", Some('a'))
            },
            "a",
        ),
        (press("enter"), "\r"),
        (press("tab"), "\t"),
        (
            KeyInput {
                modifiers: shift,
                ..press("tab")
            },
            "\x1b[Z",
        ),
        (press("escape"), "\x1b"),
        (press("backspace"), "\x7f"),
        (press("delete"), "\x1b[3~"),
        (press("up"), "\x1b[A"),
        (press("left"), "\x1b[D"),
        (
            KeyInput {
                modifiers: control,
                ..press("right")
            },
            "\x1b[1;5C",
        ),
        (press("home"), "\x1b[H"),
        (press("pageup"), "\x1b[5~"),
        (press("f1"), "\x1bOP"),
        (press("f12"), "\x1b[24~"),
    ];
    for (input, expected) in cases {
        let bytes = t.key(&input).unwrap();
        assert_eq!(String::from_utf8_lossy(&bytes), expected, "{input:?}");
    }
    t.feed(b"\x1b[?1h").unwrap();
    assert_eq!(t.key(&press("up")).unwrap(), b"\x1bOA");
    t.feed(b"\x1b[>1u").unwrap();
    let interrupt = KeyInput {
        modifiers: control,
        unshifted: Some('c'),
        ..press("c")
    };
    assert_eq!(t.key(&interrupt).unwrap(), b"\x1b[99;5u");
    assert_eq!(
        Key::named("f21").or(Key::named("f0")).or(Key::named("é")),
        None
    );
}

#[test]
fn control_bracket_is_escape_whatever_its_text() {
    let mut t = terminal("");
    let held = |shift, option| Modifiers {
        control: true,
        shift,
        option,
        ..Modifiers::default()
    };
    for (modifiers, expected) in [
        (held(false, false), "\x1b"),
        (held(true, false), "\x1b"),
        (held(false, true), "\x1b\x1b"),
        (held(true, true), "\x1b\x1b"),
    ] {
        for text in ["", "[", "{", "\x1b", "x", "å"] {
            for unshifted in [Some('['), None] {
                let press = KeyInput {
                    modifiers,
                    text,
                    unshifted,
                    ..press("[")
                };
                let mut sent =
                    |input: KeyInput<'_>| String::from_utf8(t.key(&input).unwrap()).unwrap();
                assert_eq!(sent(press), expected, "{press:?}");
                let action = KeyAction::Repeat;
                assert_eq!(sent(KeyInput { action, ..press }), expected);
                let action = KeyAction::Release;
                assert_eq!(sent(KeyInput { action, ..press }), "");
                let composing = true;
                assert_eq!(sent(KeyInput { composing, ..press }), "");
            }
        }
    }
    let typed = KeyInput {
        text: "[",
        ..press("[")
    };
    assert_eq!(t.key(&typed).unwrap(), b"[");
    let without_key = KeyInput {
        key: None,
        modifiers: held(false, false),
        ..typed
    };
    assert_eq!(t.key(&without_key).unwrap(), b"\x1b");
    let another = KeyInput {
        text: "c",
        ..without_key
    };
    assert_ne!(t.key(&another).unwrap(), b"\x1b");
}

#[test]
fn control_bracket_is_told_apart_from_escape_for_a_program_that_asks() {
    let input = KeyInput {
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
        text: "[",
        unshifted: Some('['),
        ..press("[")
    };
    for (mode, expected) in [("\x1b[>1u", "\x1b[91;5u"), ("\x1b[>4;2m", "\x1b[27;5;91~")] {
        let bytes = terminal(mode).key(&input).unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap(), expected);
    }
}

#[test]
fn a_change_of_the_screens_own_colors_changes_every_row() {
    let theme = Theme {
        foreground: Rgb(1, 1, 1),
        background: Rgb(2, 2, 2),
        cursor: Rgb(3, 3, 3),
        ansi: [Rgb(9, 9, 9); 16],
    };
    for sequence in ["\x1b]10;#00ff00\x07", "\x1b]11;#ff0000\x07", "\x1b[?5h"] {
        let mut t = terminal("");
        t.set_theme(&theme).unwrap();
        t.feed(b"text").unwrap();
        let mut screen = Screen::new().unwrap();
        screen.update(&mut t).unwrap();
        // Set, and set back.
        for step in [sequence, "\x1b]110\x07\x1b]111\x07\x1b[?5l"] {
            t.feed(step.as_bytes()).unwrap();
            assert_eq!(screen.update(&mut t), Ok(Damage::Everything), "{step:?}");
            assert!(screen.rows.iter().all(|row| row.changed));
            assert_eq!(screen.rows[0].text, "text");
            assert_eq!(screen.update(&mut t), Ok(Damage::Nothing));
        }
        assert_eq!(screen.foreground, theme.foreground);
        assert_eq!(screen.background, theme.background);
        // Set to what it is already.
        t.feed(b"\x1b]11;#020202\x07").unwrap();
        assert_eq!(screen.update(&mut t), Ok(Damage::Nothing));
    }
}

#[test]
fn a_long_text_key_is_not_cut() {
    let text = "日".repeat(500);
    let input = KeyInput {
        text: &text,
        ..KeyInput::default()
    };
    assert_eq!(terminal("").key(&input).unwrap(), text.as_bytes());
}

#[test]
fn the_mouse_is_sent_only_to_programs_that_ask() {
    let at = |action, button, x, y| MouseInput {
        action,
        button,
        held: button.is_some(),
        modifiers: Modifiers::default(),
        x,
        y,
    };
    let click = at(MouseAction::Press, Some(MouseButton::Left), 55.0, 45.0);
    let mut t = terminal("");
    assert!(!t.wants_mouse().unwrap());
    assert_eq!(t.mouse(&click).unwrap(), b"");
    t.feed(b"\x1b[?1002h\x1b[?1006h").unwrap();
    assert!(t.wants_mouse().unwrap());
    assert_eq!(t.mouse(&click).unwrap(), b"\x1b[<0;6;3M");
    let drag = |x| at(MouseAction::Move, Some(MouseButton::Left), x, 45.0);
    assert_eq!(t.mouse(&drag(65.0)).unwrap(), b"\x1b[<32;7;3M");
    assert_eq!(
        t.mouse(&drag(66.0)).unwrap(),
        b"",
        "one report for each cell"
    );
    let wheel = at(MouseAction::Press, Some(MouseButton::WheelUp), 0.0, 0.0);
    assert_eq!(t.mouse(&wheel).unwrap(), b"\x1b[<64;1;1M");
    let release = at(MouseAction::Release, Some(MouseButton::Left), 55.0, 45.0);
    assert_eq!(t.mouse(&release).unwrap(), b"\x1b[<0;6;3m");
}

#[test]
fn focus_and_the_wheel_follow_the_programs_modes() {
    let mut t = terminal("");
    assert_eq!(t.focus(true).unwrap(), b"");
    assert!(!t.wheel_sends_arrows().unwrap());
    t.feed(b"\x1b[?1004h\x1b[?1049h\x1b[?1007h").unwrap();
    assert_eq!(t.focus(true).unwrap(), b"\x1b[I");
    assert_eq!(t.focus(false).unwrap(), b"\x1b[O");
    assert!(t.wheel_sends_arrows().unwrap());
}

#[test]
fn pasted_text_cannot_end_bracketed_paste_or_send_a_key() {
    let mut t = terminal("\x1b[?2004h");
    for ending in [
        "\x1b[201~",
        "\u{9b}201~",
        "\x1b\x1b[201~",
        "\x1b[20\x001~",
        "\u{1b}\u{5b}201~",
    ] {
        let Pasted::Bytes(bytes) = t
            .paste(&format!("a{ending}\nrm -rf\x03\x04\x7f\u{85}"))
            .unwrap()
        else {
            panic!("a bracketed paste needs no confirmation");
        };
        let text = String::from_utf8(bytes).unwrap();
        let inside = text
            .strip_prefix("\x1b[200~")
            .unwrap()
            .strip_suffix("\x1b[201~")
            .unwrap();
        let controls: String = inside.chars().filter(|c| c.is_control()).collect();
        assert_eq!(controls, "\n", "{inside:?}");
    }
}

#[test]
fn an_unbracketed_paste_of_several_lines_asks_first() {
    let mut t = terminal("");
    assert_eq!(t.paste("ls é").unwrap(), Pasted::Bytes("ls é".into()));
    for text in ["ls\nrm", "ls\r", "ls\r\n"] {
        assert_eq!(t.paste(text).unwrap(), Pasted::NeedsConfirmation);
    }
    assert_eq!(
        t.paste_anyway("ls\nrm\x1b[A\u{9b}A").unwrap(),
        b"ls\rrm [A A"
    );
    assert_eq!(t.paste("").unwrap(), Pasted::Bytes(vec![]));
    let long = "x".repeat(100_000);
    assert_eq!(t.paste(&long).unwrap(), Pasted::Bytes(long.into_bytes()));
}

fn millis(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn dragging_selects_text_that_stays_selected_as_it_scrolls() {
    let mut t = terminal("hello world\r\nsecond");
    t.press_selection(1.0, 5.0, millis(0)).unwrap();
    assert_eq!(t.selected_text().unwrap(), None);
    assert_eq!(t.drag_selection(49.0, 5.0), Ok(Autoscroll::None));
    t.release_selection().unwrap();
    assert_eq!(t.selected_text().unwrap().as_deref(), Some("hello"));
    assert_eq!(screen(&mut t).rows[0].selected, Some(0..5));
    t.feed(b"\r\n\r\n\r\n\r\nmore").unwrap();
    assert_eq!(t.selected_text().unwrap().as_deref(), Some("hello"));
    t.clear_selection().unwrap();
    assert_eq!(t.selected_text().unwrap(), None);
}

#[test]
fn a_double_click_selects_a_word_and_a_triple_a_line() {
    let mut t = terminal("hello world");
    for (at, expected) in [(0, None), (100, Some("world")), (200, Some("hello world"))] {
        t.press_selection(75.0, 5.0, millis(at)).unwrap();
        t.release_selection().unwrap();
        assert_eq!(t.selected_text().unwrap().as_deref(), expected);
    }
    t.press_selection(75.0, 5.0, millis(5000)).unwrap();
    assert_eq!(
        t.selected_text().unwrap(),
        None,
        "a later click starts over"
    );
}

#[test]
fn a_selection_joins_wrapped_lines_and_reaches_the_scrollback() {
    let mut t = terminal(&format!("{}\r\nb", "a".repeat(30)));
    t.select_all().unwrap();
    let expected = format!("{}\nb", "a".repeat(30));
    assert_eq!(t.selected_text().unwrap(), Some(expected));
    let mut t = terminal(&"line\r\n".repeat(50));
    t.select_all().unwrap();
    assert_eq!(t.selected_text().unwrap().unwrap().lines().count(), 50);
}

#[test]
fn a_drag_outside_the_grid_uses_its_edge_and_asks_to_scroll() {
    let mut t = terminal(&"line\r\n".repeat(50));
    t.press_selection(5.0, 50.0, millis(0)).unwrap();
    assert_eq!(t.drag_selection(-500.0, -500.0), Ok(Autoscroll::Up));
    assert_eq!(t.drag_selection(1e9, 1e9), Ok(Autoscroll::Down));
    assert!(t.drag_selection(f64::NAN, f64::INFINITY).is_ok());
}

#[test]
fn a_drag_survives_its_start_being_erased_or_the_screen_replaced() {
    for sequence in ["\x1bc", "\x1b[?1049h", "\x1b[3J\x1b[2J", "\r\n"] {
        let mut t = terminal("hello");
        t.press_selection(1.0, 5.0, millis(0)).unwrap();
        t.feed(sequence.repeat(3).as_bytes()).unwrap();
        t.resize(Size { columns: 3, ..SIZE }).unwrap();
        t.drag_selection(25.0, 45.0).unwrap();
        t.release_selection().unwrap();
        t.selected_text().unwrap();
        t.resize(SIZE).unwrap();
        t.press_selection(1.0, 5.0, millis(9000)).unwrap();
    }
}

#[test]
fn a_freed_terminal_takes_its_selection_with_it() {
    for _ in 0..200 {
        let mut t = terminal("hello world");
        t.press_selection(1.0, 5.0, millis(0)).unwrap();
        t.drag_selection(49.0, 5.0).unwrap();
    }
}

#[test]
fn only_web_links_are_reported() {
    let link = |uri: &str| format!("\x1b]8;;{uri}\x1b\\L\x1b]8;;\x1b\\");
    let bad = [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "https://bank.example@evil.example",
    ];
    let output: String = bad.iter().map(|uri| link(uri)).collect();
    let mut t = terminal(&format!("{}{output}x", link("https://example.com/a")));
    assert_eq!(t.link_at(0, 0).as_deref(), Some("https://example.com/a"));
    for column in 1..20 {
        assert_eq!(t.link_at(column, 0), None);
    }
    assert_eq!(t.link_at(0, 99), None);
    let row = &screen(&mut t).rows[0];
    assert!(row.cells[0].linked && row.cells[1].linked && !row.cells[4].linked);
}

#[test]
fn titles_are_safe_to_show() {
    assert_eq!(terminal("").title().unwrap(), "");
    let t = terminal("\x1b]2;vim\u{202e} a\u{200b}b\x07");
    assert_eq!(t.title().unwrap(), "vim ab");
    assert!(
        terminal(&format!("\x1b]2;{}\x07", "x".repeat(1500)))
            .title()
            .unwrap()
            .len()
            <= 200
    );
}

/// Sequences that would read or write something outside the terminal, or put the program's own
/// words into the shell's input.
#[test]
fn hostile_sequences_get_no_answer() {
    for sequence in [
        "\x1b]52;c;aGVsbG8=\x07",
        "\x1b]52;c;?\x07",
        "\x1b]52;p;?\x1b\\",
        "\x1b]5522;type=read;Lg==\x1b\\",
        "\x1b]5522;type=read:id=EVIL;dGV4dC9wbGFpbg==\x1b\\",
        "\x1b]5522;type=write:id=EVIL\x1b\\\x1b]5522;type=wdata:mime=dGV4dC9wbGFpbg==;aGk=\x1b\\\x1b]5522;type=wdata\x1b\\",
        "\x1b]1337;Copy=:aGk=\x07",
        "\x1b]1337;ReportVariable=aGk=\x07",
        "\x1b]2;EVIL\x07\x1b[21t",
        "\x1b]2;EVIL\x07\x1b[20t",
        "\x1b[14t\x1b[16t\x1b[18t\x1b[19t",
        "EVIL\x1b[1;1;1;1;1;10*y",
        "\x1b]7501;?\x1b\\",
        "\x1b]99;i=EVIL:p=?;\x1b\\",
        "\x1b]72;t=o:x=1;EVIL\x1b\\",
        "\x05",
        "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\",
        "\x1b_Gi=1,a=t,t=f;L2V0Yy9wYXNzd2Q=\x1b\\",
        "\x1b_25a1;s\x1b\\",
    ] {
        let mut t = Terminal::new(SIZE).unwrap();
        let reply = t.feed(sequence.as_bytes()).unwrap();
        assert_eq!(String::from_utf8_lossy(&reply), "", "{sequence:?}");
        // The same a byte at a time.
        let mut t = Terminal::new(SIZE).unwrap();
        for byte in sequence.as_bytes() {
            assert_eq!(t.feed(&[*byte]).unwrap(), b"", "{sequence:?}");
        }
    }
}

/// Every answer that is left is a fixed form that cannot hold a line end, so that nothing a
/// program prints runs as a command.
#[test]
fn no_answer_can_type_a_command() {
    for sequence in [
        "\x1b[c",
        "\x1b[>c",
        "\x1b[=c",
        "\x1b[5n",
        "\x1b[6n",
        "\x1b[?6n",
        "\x1b[>q",
        "\x1b[?996n",
        "\x1b[?2026$p",
        "\x1b[?u",
        "\x1bP$qm\x1b\\",
        "\x1bP$qEVIL\r\x1b\\",
        "\x1bP+q4556494c\x1b\\",
        "\x1bP+qEVIL\r\x1b\\",
        "\x1b]4;1;?\x07",
        "\x1b]4;1;EVIL\r\x07",
        "\x1b]10;?\x07",
        "\x1b]11;?\x07",
        "\x1b]12;?\x07",
        "\x1b]21;EVIL=?\x07",
        "\x1b[?4m",
        "\x1b[>4;2m",
        "\x1b]66;s=2;EVIL\r\x07",
        "\x1b[?2048h",
        "\x1b[?2031h",
    ] {
        let mut t = Terminal::new(SIZE).unwrap();
        let reply = t.feed(sequence.as_bytes()).unwrap();
        let text = String::from_utf8(reply).unwrap();
        assert!(
            !text.contains(['\r', '\n', '\x03', '\x04']),
            "{sequence:?} {text:?}"
        );
        assert!(!text.contains("EVIL"), "{sequence:?} {text:?}");
    }
}

#[test]
fn answers_to_a_program_that_never_reads_are_bounded() {
    let mut t = terminal("");
    let replies = t.feed("\x1b[6n".repeat(500_000).as_bytes()).unwrap();
    assert!(replies.len() <= REPLY_BYTES && replies.ends_with(b"R"));
    assert_eq!(t.feed(b"\x1b[6n").unwrap(), b"\x1b[1;1R");
}

#[test]
fn a_program_that_asked_is_told_of_a_resize() {
    let mut t = terminal("\x1b[?2048h");
    let wide = Size {
        columns: 40,
        ..SIZE
    };
    t.resize(wide).unwrap();
    assert_eq!(t.take_replies(), b"\x1b[48;5;40;100;400t");
    assert_eq!(t.take_replies(), b"");
}

#[test]
fn extreme_numbers_from_the_window_are_bounded() {
    let mut t = terminal(&"line\r\n".repeat(50));
    for delta in [isize::MIN, isize::MAX] {
        t.scroll(Scroll::By(delta)).unwrap();
    }
    t.scroll(Scroll::ToRow(usize::MAX)).unwrap();
    let used = t
        .resize(Size {
            cell_width: u32::MAX,
            cell_height: u32::MAX,
            ..SIZE
        })
        .unwrap();
    assert_eq!((used.cell_width, used.cell_height), (1000, 1000));
    t.feed(b"\x1b[?1003h\x1b[?1016h").unwrap();
    for (x, y) in [
        (f32::NAN, f32::NAN),
        (f32::INFINITY, f32::NEG_INFINITY),
        (f32::MIN, f32::MAX),
    ] {
        let input = MouseInput {
            action: MouseAction::Move,
            button: Some(MouseButton::Left),
            held: true,
            modifiers: Modifiers::default(),
            x,
            y,
        };
        t.mouse(&input).unwrap();
        t.press_selection(x.into(), y.into(), Duration::MAX)
            .unwrap();
        t.drag_selection(y.into(), x.into()).unwrap();
    }
}

#[test]
fn oversized_and_unfinished_sequences_leave_a_working_terminal() {
    for start in [
        "\x1b]2;",
        "\x1b]8;;http://",
        "\x1b]52;c;",
        "\x1b]5522;",
        "\x1b_G",
        "\x1bP+q",
        "\x1bPq",
        "\x1b[",
    ] {
        let mut t = terminal("");
        t.feed(start.as_bytes()).unwrap();
        t.feed(&vec![b'9'; 4 << 20]).unwrap();
        t.feed(b"\x1b\\\x18\x1bc\x1b[HZ").unwrap();
        assert_eq!(lines(&mut t)[0], "Z", "{start:?}");
    }
}
