//! What a press was meant for: a sheet comes up under the pointer, and takes only a press of its
//! own.
use super::*;
use crate::control_words::{Named, Take};
use gpui::{MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, px, size};

pub(super) fn down(at: Point<Pixels>, click_count: usize, cx: &mut VisualTestContext) {
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count,
        first_mouse: false,
    });
}
pub(super) fn up(at: Point<Pixels>, click_count: usize, cx: &mut VisualTestContext) {
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::default(),
        click_count,
    });
}
pub(super) fn press(at: Point<Pixels>, click_count: usize, cx: &mut VisualTestContext) {
    down(at, click_count, cx);
    up(at, click_count, cx);
    cx.run_until_parked();
    draw(cx);
}

/// The second click of a double click, at the very place of the first, over every part of the
/// sheet that the code comes up in.
#[gpui::test]
fn a_double_click_on_make_a_code_leaves_the_code(cx: &mut TestAppContext) {
    for (width, height) in [(900., 900.), (1200., 900.), (760., 700.)] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.control_phone("iPhone");
        let (view, window) = page(&mac, &home, cx);
        window.simulate_resize(size(px(width), px(height)));
        let saved = named("control-saved-code", &phone);
        let device = view.read_with(window, |view, _| view.control.named(&phone.device.id()));
        view.update(window, |view, cx| view.make_control_code(device, cx));
        until("the code", window, |cx| code_shown(&view, cx).is_some());
        let button = {
            draw(window);
            window.debug_bounds(saved).expect("its button")
        };
        for x in [0.1, 0.5, 0.9] {
            let at = button.origin + gpui::point(button.size.width * x, button.size.height * 0.5);
            press(at, 2, window);
            press(at, 1, window);
            assert!(code_shown(&view, window).is_some(), "{width}, {x}");
        }
        // A press that began while it waited is not one of it, nor a key's.
        let at = button.center();
        for key in ["enter", "space"] {
            window.simulate_keystrokes(key);
        }
        window.executor().advance_clock(Duration::from_millis(1900));
        draw(window);
        press(at, 1, window);
        assert!(code_shown(&view, window).is_some(), "before 2 seconds");
        down(at, 1, window);
        window.executor().advance_clock(Duration::from_millis(200));
        window.run_until_parked();
        draw(window);
        up(at, 1, window);
        assert!(code_shown(&view, window).is_some(), "it began before");
        press(at, 2, window);
        assert!(code_shown(&view, window).is_some(), "a second click");
        press(at, 1, window);
        assert!(code_shown(&view, window).is_none());
    }
}

/// At the smallest size the app's window has.
#[gpui::test]
fn the_code_s_button_is_in_reach_in_the_lowest_window(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = super::unsaved::over_the_window(&mac, &home, cx);
    cx.simulate_resize(size(px(960.), px(600.)));
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    view.update(cx, |view, cx| view.make_control_code(device, cx));
    until("the code", cx, |cx| code_shown(&view, cx).is_some());
    do_click(&view, named("control-saved-code", &phone), cx);
    assert!(code_shown(&view, cx).is_none());
}

/// Wherever the window's size has the sheet's button come up.
#[gpui::test]
fn no_layout_has_a_second_click_take_the_code(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let saved = named("control-saved-code", &phone);
    for width in [600., 700., 820., 900., 1200.] {
        for height in [800., 900., 1400.] {
            cx.simulate_resize(size(px(width), px(height)));
            let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
            view.update(cx, |view, cx| view.make_control_code(device, cx));
            until("the code", cx, |cx| code_shown(&view, cx).is_some());
            let at = place(saved, cx);
            press(at, 2, cx);
            assert!(code_shown(&view, cx).is_some(), "{width} {height}");
            do_click(&view, saved, cx);
            assert!(code_shown(&view, cx).is_none(), "{width} {height}");
        }
    }
}

fn sheets(phone: &Named) -> Vec<Sheet> {
    let mut all = vec![
        Sheet::TurnOn(Default::default()),
        Sheet::TurnOff,
        Sheet::StillOff(Default::default()),
        Sheet::Refused(crate::control_words::NeedsFirst::RecoveryCode),
        Sheet::NewCode(phone.clone()),
        Sheet::CodeNotMade(phone.clone()),
    ];
    let takes = [Take::Forget, Take::ViewOnly, Take::Remove, Take::Exempt];
    all.extend(takes.map(|take| Sheet::Take(take, phone.clone())));
    all
}

/// Each sheet's own button, by whether the sheet it is of went with the press.
#[gpui::test]
fn no_sheet_takes_a_double_click_s_second_or_a_press_from_before_it(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    let show = |at: usize, cx: &mut VisualTestContext| {
        view.update(cx, |view, cx| {
            let sheet = sheets(&device).into_iter().nth(at).unwrap();
            view.control.show(sheet);
            cx.notify();
        });
        draw(cx);
        view.read_with(cx, |view, _| view.control.sheets)
    };
    let sent = |mac: &Mac| mac.bridge.sent(|command| !command.is_read());
    for at in 0..sheets(&device).len() {
        let before = sent(&mac);
        let number = show(at, cx);
        let act = place("control-sheet-act", cx);
        press(act, 2, cx);
        press(act, 3, cx);
        // One that began on this sheet, and ends on another of the same button.
        down(act, 1, cx);
        assert!(show(at, cx) > number);
        up(act, 1, cx);
        cx.run_until_parked();
        // One that began where there was no sheet.
        view.update(cx, |view, cx| {
            view.control.sheet = None;
            cx.notify();
        });
        draw(cx);
        down(act, 1, cx);
        show(at, cx);
        up(act, 1, cx);
        cx.run_until_parked();
        assert_eq!(sent(&mac), before, "sheet {at}");
        let open = view.read_with(cx, |view, _| view.control.sheet.is_some());
        assert!(open, "sheet {at}");
        // A press of its own is one.
        press(act, 1, cx);
        until("it to be taken", cx, |cx| {
            view.read_with(cx, |view, _| {
                let same = view.control.sheets == number + 2;
                !view.control.busy && !(same && view.control.sheet.is_some())
            })
        });
        view.update(cx, |view, cx| {
            view.control.sheet = None;
            view.control.qr = None;
            cx.notify();
        });
        settled(&view, cx);
        // What it did is undone, so that the next has its device.
        if access(&mac).devices.is_empty() {
            assert_eq!(at + 2, sheets(&device).len(), "Remove is the last but one");
            break;
        }
    }
}

/// The choice in the sheet that turns it on is one too.
#[gpui::test]
fn no_choice_is_made_by_a_double_click_s_second(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    ready(&mac, "iPhone");
    let laptop = mac.paired("MacBook Air");
    let (view, cx) = page(&mac, &home, cx);
    do_click(&view, "control-switch-off", cx);
    let at = place(named("control-exempts", &laptop), cx);
    let chosen = |view: &Entity<Settings>, cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| match &view.control.sheet {
            Some(Sheet::TurnOn(chosen)) => chosen.len(),
            _ => panic!("the sheet"),
        })
    };
    press(at, 2, cx);
    assert_eq!(chosen(&view, cx), 0);
    press(at, 1, cx);
    assert_eq!(chosen(&view, cx), 1);
}
