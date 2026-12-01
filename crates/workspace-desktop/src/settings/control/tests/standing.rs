//! Allow takes a press only where it has stood, with nothing over it, for as long as a person
//! needs to see what it is for.
use super::pressing::{down, press, up};
use super::*;
use gpui::{Pixels, Point, point, px, size};
use gpui_component::WindowExt as _;
use workspace_core::pairing::KeyPair;

/// Two requests of phones of one name, both past `allow_at`, as the page draws them.
fn asked_by_two<'a>(
    mac: &Mac,
    home: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<Settings>, [Phone; 2], &'a mut VisualTestContext) {
    let mut phones = [mac.paired("iPhone"), mac.paired("iPhone")];
    for phone in &mut phones {
        phone.offer_control(mac);
    }
    let (view, cx) = page(mac, home, cx);
    mac.settle();
    follow("both questions", &view, cx, |cx| {
        phones.iter().all(|phone| shows(allow(phone), cx))
    });
    if at(&phones[0], cx).y > at(&phones[1], cx).y {
        phones.swap(0, 1);
    }
    (view, phones, cx)
}
fn asked_by_one<'a>(
    mac: &Mac,
    home: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<Settings>, Phone, &'a mut VisualTestContext) {
    let mut phone = mac.paired("iPhone");
    phone.offer_control(mac);
    let (view, cx) = page(mac, home, cx);
    mac.settle();
    follow("the question", &view, cx, |cx| shows(allow(&phone), cx));
    (view, phone, cx)
}
fn allow(phone: &Phone) -> &'static str {
    named("control-allow", phone)
}
fn at(phone: &Phone, cx: &mut VisualTestContext) -> Point<Pixels> {
    place(allow(phone), cx)
}
fn allows(mac: &Mac) -> usize {
    mac.bridge
        .sent(|command| matches!(command, Command::ControlAllow { .. }))
}
/// The page draws itself anew, and what follows from that.
fn drawn(view: &Entity<Settings>, cx: &mut VisualTestContext) {
    view.update(cx, |_, cx| cx.notify());
    draw(cx);
    cx.run_until_parked();
    draw(cx);
}
fn wait(millis: u64, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
    draw(cx);
}
/// Nothing is allowed by a press there, until 2 seconds later.
fn takes_none_until_it_stood(
    mac: &Mac,
    phone: &Phone,
    view: &Entity<Settings>,
    cx: &mut VisualTestContext,
) {
    let (before, here) = (allows(mac), at(phone, cx));
    press(here, 1, cx);
    wait(1900, cx);
    press(here, 1, cx);
    assert_eq!(allows(mac), before, "before 2 seconds");
    wait(200, cx);
    press(at(phone, cx), 1, cx);
    assert_eq!(allows(mac), before + 1, "after them");
    settled(view, cx);
    assert_eq!(listed(mac, phone).key_id, Some(phone.face.id()));
}

#[gpui::test]
fn a_request_alone_takes_its_first_press_after_allow_at_and_2_seconds(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (view, phone, cx) = asked_by_one(&mac, &home, cx);
    takes_none_until_it_stood(&mac, &phone, &view, cx);
}

#[gpui::test]
fn a_double_click_on_one_phone_s_allow_allows_one_key(cx: &mut TestAppContext) {
    for second in [1, 2] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (view, [upper, lower], window) = asked_by_two(&mac, &home, cx);
        read_it(window);
        let here = at(&upper, window);
        press(here, 1, window);
        until("the upper's key", window, |_| {
            listed(&mac, &upper).key_id.is_some()
        });
        until("its card to go", window, |cx| !shows(allow(&upper), cx));
        settled(&view, window);
        assert_eq!(at(&lower, window), here, "the other comes to its place");
        press(here, second, window);
        assert_eq!((allows(&mac), listed(&mac, &lower).key_id), (1, None));
        takes_none_until_it_stood(&mac, &lower, &view, window);
    }
}

#[gpui::test]
fn after_decline_of_the_upper_a_click_where_its_allow_was_allows_none(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (view, [upper, lower], cx) = asked_by_two(&mac, &home, cx);
    read_it(cx);
    let here = at(&upper, cx);
    do_click(&view, named("control-decline", &upper), cx);
    assert_eq!(at(&lower, cx), here);
    takes_none_until_it_stood(&mac, &lower, &view, cx);
}

/// The sheet's Cancel is over Allow, and is clicked twice.
#[gpui::test]
fn cancel_of_a_sheet_by_a_double_click_allows_nothing_under_it(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (view, phone, cx) = asked_by_one(&mac, &home, cx);
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    let question = |cx: &mut VisualTestContext| {
        view.update(cx, |view, cx| {
            let take = crate::control_words::Take::Remove;
            view.ask_first(take, device.clone(), cx)
        });
        draw(cx);
    };
    // The window and the scroll in which Cancel is over Allow, all of which is in view.
    question(cx);
    let mut found = None;
    for width in (600..1000).rev().step_by(10) {
        cx.simulate_resize(size(px(width as f32), px(700.)));
        draw(cx);
        let cancel = place("control-sheet-close", cx);
        view.update(cx, |view, cx| {
            view.holding = None;
            view.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
        });
        let below = at(&phone, cx).y - cancel.y;
        view.update(cx, |view, cx| {
            view.scroll.set_offset(point(px(0.), -below));
            cx.notify();
        });
        draw(cx);
        let button = cx.debug_bounds(allow(&phone)).unwrap();
        if button.contains(&cancel) {
            found = Some(cancel);
            break;
        }
    }
    let here = found.expect("a layout with Cancel over Allow");
    do_click(&view, "control-sheet-close", cx);
    wait(2100, cx);
    question(cx);
    wait(2100, cx);
    for second in [2, 1] {
        assert_eq!(place("control-sheet-close", cx), here);
        press(here, 1, cx);
        assert!(view.read_with(cx, |view, _| view.control.sheet.is_none()));
        press(here, second, cx);
        assert_eq!(allows(&mac), 0, "{second}");
        question(cx);
        wait(2100, cx);
    }
    press(here, 1, cx);
    wait(2100, cx);
    press(here, 1, cx);
    assert_eq!(allows(&mac), 1, "it stood there by then");
}

/// Whatever moved it: an error line that comes above, a scroll, or the window's size.
#[gpui::test]
fn an_allow_that_moved_stands_anew(cx: &mut TestAppContext) {
    for moved in ["error", "scroll", "width"] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (view, phone, window) = asked_by_one(&mac, &home, cx);
        if moved == "scroll" {
            window.simulate_resize(size(px(900.), px(900.)));
            view.update(window, |view, cx| {
                view.scroll_to(super::super::Block::RemoteAccess, cx)
            });
            drawn(&view, window);
            view.update(window, |view, _| view.holding = None);
        }
        wait(2100, window);
        let before = at(&phone, window);
        // It began on the button that was there, and ends once that has moved.
        down(before, 1, window);
        view.update(window, |view, cx| {
            match moved {
                "error" => view.remote_error = Some("It could not be done.".into()),
                "scroll" => {
                    let offset = view.scroll.offset();
                    view.scroll.set_offset(point(offset.x, offset.y + px(40.)));
                }
                _ => {}
            }
            cx.notify();
        });
        if moved == "width" {
            window.simulate_resize(size(px(1000.), px(6000.)));
        }
        drawn(&view, window);
        assert_ne!(at(&phone, window), before, "{moved}");
        up(at(&phone, window), 1, window);
        press(before, 1, window);
        assert_eq!(allows(&mac), 0, "{moved}");
        takes_none_until_it_stood(&mac, &phone, &view, window);
    }
}

#[gpui::test]
fn a_press_that_began_before_it_stood_is_none(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (view, phone, cx) = asked_by_one(&mac, &home, cx);
    wait(1900, cx);
    let here = at(&phone, cx);
    down(here, 1, cx);
    wait(200, cx);
    up(here, 1, cx);
    assert_eq!(allows(&mac), 0);
    press(here, 2, cx);
    assert_eq!(allows(&mac), 0, "a double click's second");
    press(here, 1, cx);
    assert_eq!(allows(&mac), 1);
    settled(&view, cx);
}

/// It began on one stand and ends on another of the same place.
#[gpui::test]
fn a_press_that_was_held_while_it_stood_anew_is_none(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (view, phone, cx) = asked_by_one(&mac, &home, cx);
    wait(2100, cx);
    let here = at(&phone, cx);
    down(here, 1, cx);
    let sheet = |sheet: Option<Sheet>, cx: &mut VisualTestContext| {
        view.update(cx, |view, _| view.control.sheet = sheet);
        drawn(&view, cx);
    };
    sheet(Some(Sheet::TurnOff), cx);
    sheet(None, cx);
    wait(2100, cx);
    up(here, 1, cx);
    assert_eq!(allows(&mac), 0);
}

/// Its stand has ended, and the window has not been drawn since: the button drawn is still the one
/// that took presses.
#[gpui::test]
fn a_press_before_the_next_frame_is_none_once_its_stand_has_ended(cx: &mut TestAppContext) {
    for ended in [true, false] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let (view, phone, window) = asked_by_one(&mac, &home, cx);
        wait(2100, window);
        let here = at(&phone, window);
        window.update(|window, cx| {
            if ended {
                // As two frames without it do.
                view.read(cx).control.standing.next_frame();
                view.read(cx).control.standing.next_frame();
            }
            let modifiers = Modifiers::default();
            let button = gpui::MouseButton::Left;
            for event in [
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position: here,
                    button,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position: here,
                    button,
                    modifiers,
                    click_count: 1,
                }),
            ] {
                window.dispatch_event(event, cx);
            }
        });
        assert_eq!(allows(&mac), usize::from(!ended));
    }
}

#[gpui::test]
fn an_allow_whose_key_is_another_stands_anew(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (view, phone, cx) = asked_by_one(&mac, &home, cx);
    wait(2100, cx);
    let here = at(&phone, cx);
    view.update(cx, |view, _| {
        let access = view.control.access.as_mut().unwrap();
        let setup = access.devices[0].setup.as_mut().unwrap();
        setup.request.as_mut().unwrap().key_id = KeyPair::generate().unwrap().id();
    });
    drawn(&view, cx);
    assert_eq!(at(&phone, cx), here);
    press(here, 1, cx);
    assert_eq!(allows(&mac), 0);
}

#[gpui::test]
fn an_allow_that_was_gone_for_a_frame_stands_anew(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (view, phone, cx) = asked_by_one(&mac, &home, cx);
    wait(2100, cx);
    let access = view.update(cx, |view, _| view.control.access.take());
    drawn(&view, cx);
    assert!(!shows(allow(&phone), cx));
    view.update(cx, |view, _| view.control.access = access);
    drawn(&view, cx);
    takes_none_until_it_stood(&mac, &phone, &view, cx);
}

/// Nothing lists what can be over it.
#[gpui::test]
fn an_allow_that_another_dialog_was_over_stands_anew(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    phone.offer_control(&mac);
    let (view, cx) = super::unsaved::over_the_window(&mac, &home, cx);
    mac.settle();
    follow("the question", &view, cx, |cx| shows(allow(&phone), cx));
    wait(2100, cx);
    cx.update(|window, cx| window.open_dialog(cx, |dialog, _, _| dialog.title("Over it")));
    drawn(&view, cx);
    wait(2100, cx);
    cx.update(|window, cx| window.close_dialog(cx));
    drawn(&view, cx);
    let here = at(&phone, cx);
    press(here, 1, cx);
    assert_eq!(allows(&mac), 0);
    wait(2100, cx);
    press(at(&phone, cx), 1, cx);
    assert_eq!(allows(&mac), 1);
}

/// One that is only partly in view does not stand.
#[gpui::test]
fn an_allow_that_is_cut_off_does_not_stand(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (view, phone, cx) = asked_by_one(&mac, &home, cx);
    let button = cx.debug_bounds(allow(&phone)).unwrap();
    // The window ends in the middle of it.
    cx.simulate_resize(size(px(900.), button.center().y));
    drawn(&view, cx);
    wait(2100, cx);
    let here = cx.debug_bounds(allow(&phone)).unwrap();
    press(point(here.center().x, here.origin.y + px(2.)), 1, cx);
    assert_eq!(allows(&mac), 0);
}
