//! The page against a real host in this process, whose key is the test's own: nothing here reads
//! the Keychain. What is drawn is asked of the window, and clicked there.
// Not `super::*`: GPUI's own `test` attribute would shadow the standard one.
mod another_mac;
mod gate;
mod leaving;
mod notes;
mod pressing;
mod setup;
mod standing;
mod switch;
mod taking;
mod unsaved;

use super::{Settings, Sheet};
use crate::control_words::{Act, Cell, Codes, Line, Shown, Unsaved};
use crate::terminal_access::tests::{Mac, Phone, click, draw, set_up, until};
use gpui::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext};
use std::sync::atomic::Ordering;
use std::time::Duration;
use workspace_core::*;

/// Settings as its window shows it, tall enough to draw its whole page, once the host answered.
fn page<'a>(
    mac: &Mac,
    home: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<Settings>, &'a mut VisualTestContext) {
    set_up(mac, home.path(), cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Settings::new(window, cx));
        shown = Some(view.clone());
        gpui_component::Root::new(view, window, cx)
    });
    cx.simulate_resize(gpui::size(gpui::px(900.), gpui::px(6000.)));
    let view = shown.unwrap();
    settled(&view, cx);
    (view, cx)
}

/// Waits until the page holds what the host says now, and draws it.
fn settled(view: &Entity<Settings>, cx: &mut VisualTestContext) {
    until("the page", cx, |cx| {
        view.read_with(cx, |view, _| {
            view.remote.is_some() && view.control.access.is_some() && !view.control.busy
        })
    });
    draw(cx);
}
/// Has the page look at the host as it does once a second when the host says that it changed.
fn tick(view: &Entity<Settings>, cx: &mut VisualTestContext) {
    view.update(cx, |view, cx| view.tick_control(cx));
    cx.run_until_parked();
}
/// Ticks until `done`.
fn follow(
    what: &str,
    view: &Entity<Settings>,
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    until(what, cx, |cx| {
        tick(view, cx);
        done(cx)
    });
}
/// Has the page ask the host once more, as a click does, and hold the answer.
fn look(mac: &Mac, view: &Entity<Settings>, cx: &mut VisualTestContext) {
    let now = mac.ask(ask::control_access());
    view.update(cx, |view, cx| view.refresh_control(cx));
    until("the access", cx, |cx| {
        view.read_with(cx, |view, _| {
            view.control.access.as_ref().is_some_and(|held| {
                let bare = |access: &ControlAccess| {
                    let mut access = access.clone();
                    access.devices.iter_mut().for_each(|device| {
                        device.ends_in_ms = None;
                        device.setup = None;
                    });
                    access
                };
                bare(held) == bare(&now)
            })
        })
    });
    draw(cx);
}

fn shows(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    draw(cx);
    cx.debug_bounds(selector).is_some()
}
fn await_shown(selector: &'static str, cx: &mut VisualTestContext) {
    until(selector, cx, |cx| shows(selector, cx));
}
fn named(start: &str, phone: &Phone) -> &'static str {
    format!("{start}-{}", phone.device.id()).leak()
}
/// The centre of what is drawn as `selector`.
fn place(selector: &'static str, cx: &mut VisualTestContext) -> gpui::Point<gpui::Pixels> {
    draw(cx);
    let bounds = cx.debug_bounds(selector);
    bounds
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center()
}
/// Clicks, and waits for what it sent to be answered.
fn do_click(view: &Entity<Settings>, selector: &'static str, cx: &mut VisualTestContext) {
    if selector.starts_with("control-saved-code") || selector.starts_with("control-allow-") {
        read_it(cx);
    }
    click(selector, cx);
    cx.run_until_parked();
    until(selector, cx, |cx| {
        view.read_with(cx, |view, _| {
            !view.control.busy && view.control.opening.is_none()
        })
    });
    draw(cx);
}

/// Lets the code, or Allow, be drawn for as long as its button waits.
fn read_it(cx: &mut VisualTestContext) {
    draw(cx);
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    draw(cx);
}

/// The host's access, asked without the page.
fn access(mac: &Mac) -> ControlAccess {
    mac.ask(ask::control_access())
}
fn required(mac: &Mac) -> bool {
    access(mac).required
}
fn listed(mac: &Mac, phone: &Phone) -> ControlDevice {
    let devices = access(mac).devices.into_iter();
    let mut devices = devices.filter(|device| device.device_id == phone.device.id());
    devices.next().expect("listed")
}
fn make_code(mac: &Mac, phone: &Phone) -> String {
    mac.ask(ask::control_make_code(phone.device.id())).code
}
/// A paired device with a key and a recovery code.
fn ready(mac: &Mac, name: &str) -> Phone {
    let phone = mac.control_phone(name);
    make_code(mac, &phone);
    phone
}
fn require(mac: &Mac, on: bool) {
    mac.ask(ask::control_set_required(on));
}
fn exempt(mac: &Mac, phone: &Phone, exempt: bool) {
    mac.ask(ask::control_exempt(phone.device.id(), exempt));
}

/// Has each write of this kind on the table fail.
fn fail(mac: &Mac, write: &str, table: &str) {
    mac.sql(&format!(
        "CREATE TRIGGER fail_{write}_{table} BEFORE {write} ON {table} BEGIN SELECT RAISE(ABORT, 'full'); END"
    ));
}
fn mend(mac: &Mac, write: &str, table: &str) {
    mac.sql(&format!("DROP TRIGGER fail_{write}_{table}"));
}

fn error(view: &Entity<Settings>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, _| view.control.error.clone())
}
fn shown(view: &Entity<Settings>, cx: &mut VisualTestContext) -> Shown {
    view.read_with(cx, |view, _| view.shown_switch())
}
fn codes(view: &Entity<Settings>, cx: &mut VisualTestContext) -> Codes {
    view.read_with(cx, |view, _| view.shown_codes())
}
fn cell(view: &Entity<Settings>, phone: &Phone, cx: &mut VisualTestContext) -> Cell {
    view.read_with(cx, |view, cx| view.cell_of(&phone.device.id(), cx))
        .expect("the column is drawn")
}
fn acts(cell: &Cell) -> Vec<Act> {
    let acts = cell.lines.iter().filter_map(|line| match line {
        Line::Acts(acts) => Some(acts.clone()),
        Line::Text(_) | Line::Bold(_) => None,
    });
    acts.flatten().collect()
}
fn refusal(view: &Entity<Settings>, cx: &mut VisualTestContext) -> Option<(String, String)> {
    view.read_with(cx, |view, _| {
        let refused = view.control.refused.as_ref()?;
        Some((refused.title.text().0, refused.words.clone()))
    })
}
/// The code a sheet shows, if it shows one.
fn code_shown(view: &Entity<Settings>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, _| match &view.control.sheet {
        Some(Sheet::Code(_, code)) => Some(code.code.clone()),
        _ => None,
    })
}
fn unsaved(view: &Entity<Settings>, cx: &mut VisualTestContext) -> Vec<Unsaved> {
    view.read_with(cx, |view, _| {
        let unsaved = view.unsaved().into_iter();
        unsaved.map(|(_, what)| what).collect()
    })
}
fn view_only(phone: &Phone) -> &'static str {
    format!("level-{}-ViewOnly", phone.device.id()).leak()
}
fn short(phone: &Phone) -> String {
    phone.device.id()[..8].into()
}

/// The names of what these modules must not call, of the sources that hold a code.
#[test]
fn no_code_is_written_to_a_log_a_pasteboard_a_title_or_a_file() {
    let sources = [
        include_str!("../control.rs"),
        include_str!("cards.rs"),
        include_str!("rows.rs"),
        include_str!("sheets.rs"),
        include_str!("../../control_words.rs"),
        include_str!("../remote_access.rs"),
    ];
    for source in sources {
        let source = source.split("#[cfg(test)]\nmod tests {").next().unwrap();
        for word in [
            "println!",
            "eprint",
            "dbg!",
            "log::",
            "clipboard",
            "Clipboard",
            "set_window_title",
            "set_title",
            "fs::write",
            "File::create",
            "aria_",
            ".tooltip(",
            "panic!",
            "unwrap()",
        ] {
            assert!(!source.contains(word), "{word}");
        }
    }
    let shown = format!(
        "{:?}",
        ControlCode {
            code: "7QK4".into()
        }
    );
    assert!(!shown.contains("7QK4"), "{shown}");
}
