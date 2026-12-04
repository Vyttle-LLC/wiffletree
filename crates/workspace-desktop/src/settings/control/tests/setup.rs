//! Setting a device up, and its recovery code.
use super::*;
use workspace_core::pairing::KeyPair;

/// Has the request stand until it may be allowed, and the page draw its question.
fn let_it_settle(mac: &Mac, view: &Entity<Settings>, cx: &mut VisualTestContext) {
    mac.settle();
    follow("the question", view, cx, |cx| shows("control-request", cx));
    read_it(cx);
}
/// A page that draws the question about a phone's request.
fn asked<'a>(
    mac: &Mac,
    home: &tempfile::TempDir,
    phone: &mut Phone,
    cx: &'a mut TestAppContext,
) -> (Entity<Settings>, &'a mut VisualTestContext) {
    phone.offer_control(mac);
    let (view, cx) = page(mac, home, cx);
    let_it_settle(mac, &view, cx);
    (view, cx)
}

#[gpui::test]
fn the_card_asks_nothing_and_allows_nothing_before_allow_at(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    // Once the page is open, so that its 6 seconds are not spent on that.
    phone.offer_control(&mac);
    follow("the card", &view, cx, |cx| shows("control-waiting", cx));
    let allow = named("control-allow", &phone);
    assert!(!shows(allow, cx) && !shows("control-request", cx));
    assert!(!shows(named("control-remove", &phone), cx));
    // Where Allow will be, before its time.
    assert!(shows("control-waiting", cx) && !shows(allow, cx));
    let waiting = cx.debug_bounds("control-waiting").unwrap();
    for x in [0.5, 0.8, 0.95] {
        let at = waiting.origin + gpui::point(waiting.size.width * x, waiting.size.height * 0.85);
        let decline = cx.debug_bounds(named("control-decline", &phone)).unwrap();
        if !decline.contains(&at) {
            cx.simulate_click(at, Modifiers::default());
        }
    }
    cx.run_until_parked();
    assert_eq!(listed(&mac, &phone).key_id, None);
    let_it_settle(&mac, &view, cx);
    assert!(shows(allow, cx) && !shows("control-waiting", cx));
    do_click(&view, allow, cx);
    assert_eq!(listed(&mac, &phone).key_id, Some(phone.face.id()));
    assert!(shows("control-allowed", cx));
}

#[gpui::test]
fn no_key_allows_after_a_press_on_allow_that_was_let_go_elsewhere(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let (_view, cx) = asked(&mac, &home, &mut phone, cx);
    let allow = named("control-allow", &phone);
    // With the pointer over it, and after a press on it that was not released there.
    let at = place(allow, cx);
    let (left, none) = (gpui::MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_down(at, left, none);
    cx.simulate_mouse_up(gpui::point(gpui::px(1.), gpui::px(1.)), left, none);
    for key in ["enter", "space", "cmd-enter", "y", "a"] {
        cx.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        cx.simulate_event(gpui::KeyUpEvent { keystroke });
    }
    cx.run_until_parked();
    assert_eq!(listed(&mac, &phone).key_id, None);
}

/// The question's card with nothing else in its window, so that Tab reaches only its buttons.
struct OnlyTheCard(Entity<Settings>);
impl gpui::Render for OnlyTheCard {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement as _, Styled as _};
        let p = crate::palette::palette(true);
        let card = self.0.update(cx, |view, cx| {
            let device = view.control.access.clone()?.devices.into_iter().next()?;
            let request = device.setup.clone()?.request?;
            Some(view.control_request_card(&device, &request, p, cx))
        });
        gpui::div().size_full().children(card)
    }
}

#[gpui::test]
fn no_key_reaches_allow_whatever_tab_reaches(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    // With a key, so that Remove only asks.
    let mut phone = ready(&mac, "iPhone");
    let (key, device) = (phone.face.id(), phone.device.id());
    phone.face = KeyPair::generate().unwrap();
    set_up(&mac, home.path(), cx);
    let mut shown = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let view = cx.new(|cx| Settings::new(window, cx));
        shown = Some(view.clone());
        let card = cx.new(|_| OnlyTheCard(view));
        gpui_component::Root::new(card, window, cx)
    });
    let view = shown.unwrap();
    settled(&view, cx);
    let mut declined = 0;
    for press in ["enter", "space"] {
        for tabs in 0..6 {
            phone.offer_control(&mac);
            mac.settle();
            follow("the card", &view, cx, |cx| {
                shows(named("control-allow", &phone), cx)
            });
            read_it(cx);
            cx.update(|window, cx| window.blur(cx));
            for _ in 0..tabs {
                draw(cx);
                cx.simulate_keystrokes("tab");
            }
            draw(cx);
            cx.simulate_keystrokes(press);
            let keystroke = gpui::Keystroke::parse(press).unwrap();
            cx.simulate_event(gpui::KeyUpEvent { keystroke });
            settled(&view, cx);
            let now = listed(&mac, &phone);
            assert_eq!(now.key_id, Some(key.clone()), "{press} after {tabs} tabs");
            declined += usize::from(now.setup.is_none());
            view.update(cx, |view, _| view.control.sheet = None);
            mac.ask(ask::control_enroll_close(device.clone()));
        }
    }
    assert!(declined > 0, "the keys do reach a button");
}

#[gpui::test]
fn another_key_takes_allow_away_for_good(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let secret = phone.offer_control(&mac);
    let (view, cx) = page(&mac, &home, cx);
    let_it_settle(&mac, &view, cx);
    let at = place(named("control-allow", &phone), cx);
    let key = std::mem::replace(&mut phone.face, KeyPair::generate().unwrap());
    let second = phone.offer_control_with(&mac, &secret);
    assert_eq!(second, serde_json::json!({"already_used": {}}));
    // Before the page has heard of it the host refuses.
    cx.simulate_click(at, Modifiers::default());
    until("the refusal", cx, |cx| refusal(&view, cx).is_some());
    assert_eq!(listed(&mac, &phone).key_id, None);
    follow("the card", &view, cx, |cx| shows("control-another-key", cx));
    assert!(!shows(named("control-allow", &phone), cx));
    mac.settle();
    tick(&view, cx);
    assert!(shows("control-another-key", cx));
    do_click(&view, named("control-decline", &phone), cx);
    assert!(!shows("control-another-key", cx));
    assert_ne!(listed(&mac, &phone).key_id, Some(key.id()));
}

#[gpui::test]
fn another_key_is_said_while_the_card_still_waits(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let secret = phone.offer_control(&mac);
    let (view, cx) = page(&mac, &home, cx);
    await_shown("control-waiting", cx);
    phone.face = KeyPair::generate().unwrap();
    phone.offer_control_with(&mac, &secret);
    follow("the card", &view, cx, |cx| shows("control-another-key", cx));
    assert!(!shows(named("control-allow", &phone), cx));
}

/// The click is on the card drawn, and the host has another request by then.
#[gpui::test]
fn allow_names_the_key_that_was_drawn_and_no_newer_one(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let (view, cx) = asked(&mac, &home, &mut phone, cx);
    let at = place(named("control-allow", &phone), cx);
    phone.face = KeyPair::generate().unwrap();
    phone.offer_control(&mac);
    mac.settle();
    // The page holds the newer request and has not drawn it.
    view.update(cx, |view, _| {
        let newer = access(&mac);
        view.control.access = Some(newer);
    });
    let (left, none) = (gpui::MouseButton::Left, Modifiers::default());
    cx.update(|window, cx| {
        for event in [
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                position: at,
                button: left,
                modifiers: none,
                click_count: 1,
                first_mouse: false,
            }),
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                position: at,
                button: left,
                modifiers: none,
                click_count: 1,
            }),
        ] {
            window.dispatch_event(event, cx);
        }
    });
    until("the refusal", cx, |cx| refusal(&view, cx).is_some());
    let (title, words) = refusal(&view, cx).unwrap();
    assert_eq!(
        title,
        format!("Nothing was allowed for iPhone {}", short(&phone))
    );
    assert_eq!(words, "That request is no longer waiting.");
    assert_eq!(
        listed(&mac, &phone).key_id,
        None,
        "the newer key was not seen"
    );
    assert!(shows("control-show-new-code", cx));
}

#[gpui::test]
fn a_request_of_ten_minutes_goes_with_the_card_open(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let (view, cx) = asked(&mac, &home, &mut phone, cx);
    let at = place(named("control-allow", &phone), cx);
    mac.pass(Duration::from_secs(10 * 60));
    cx.simulate_click(at, Modifiers::default());
    until("the refusal", cx, |cx| refusal(&view, cx).is_some());
    let words = refusal(&view, cx).unwrap().1;
    assert_eq!(words, "That request is no longer waiting.");
    follow("the card to go", &view, cx, |cx| {
        !shows("control-request", cx)
    });
    assert_eq!(listed(&mac, &phone).key_id, None);
}

#[gpui::test]
fn an_allow_that_was_not_saved_says_what_is_so_now(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = ready(&mac, "iPhone");
    let key = phone.face.id();
    phone.face = KeyPair::generate().unwrap();
    let (view, cx) = asked(&mac, &home, &mut phone, cx);
    for write in ["INSERT", "UPDATE", "DELETE"] {
        fail(&mac, write, "control_keys");
    }
    do_click(&view, named("control-allow", &phone), cx);
    let (title, words) = refusal(&view, cx).unwrap();
    assert_eq!(
        title,
        format!("Nothing was allowed for iPhone {}", short(&phone))
    );
    assert_eq!(
        words,
        "It could not be saved. A key and a recovery code this iPhone already had are as they were. The request is gone."
    );
    let now = listed(&mac, &phone);
    assert_eq!(
        (now.key_id, now.code_made, now.setup),
        (Some(key), true, None)
    );
    assert!(shows("control-refused", cx) && shows("control-show-new-code", cx));
    do_click(&view, "control-show-new-code", cx);
    assert!(shows("control-code", cx) && !shows("control-refused", cx));
}

#[gpui::test]
fn an_allow_that_was_refused_is_said_in_the_host_s_words_and_offers_no_code_then(
    cx: &mut TestAppContext,
) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let (view, cx) = asked(&mac, &home, &mut phone, cx);
    let at = place(named("control-allow", &phone), cx);
    mac.ask(ask::set_remote_access(false));
    cx.simulate_click(at, Modifiers::default());
    until("the refusal", cx, |cx| refusal(&view, cx).is_some());
    draw(cx);
    assert_eq!(
        refusal(&view, cx).unwrap().1,
        "Turn on remote access first."
    );
    assert!(shows("control-close", cx) && !shows("control-show-new-code", cx));
    do_click(&view, "control-close", cx);
    assert!(!shows("control-refused", cx));
}

#[gpui::test]
fn a_view_only_device_s_allow_is_refused_without_a_new_code(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let (view, cx) = asked(&mac, &home, &mut phone, cx);
    let at = place(named("control-allow", &phone), cx);
    mac.ask(ask::set_device_level(
        phone.device.id(),
        AccessLevel::ViewOnly,
    ));
    cx.simulate_click(at, Modifiers::default());
    until("the refusal", cx, |cx| refusal(&view, cx).is_some());
    let words = refusal(&view, cx).unwrap().1;
    assert_eq!(words, "iPhone needs Control to use Face ID for Control.");
    assert!(shows("control-close", cx) && !shows("control-show-new-code", cx));
}

/// The device chooses its name, and the host's refusal starts with it.
#[gpui::test]
fn a_device_named_as_an_answer_of_the_host_s_is_refused_in_the_host_s_words(
    cx: &mut TestAppContext,
) {
    for name in [CONTROL_NOT_STORED, HOST_KEY_UNREAD, REQUEST_GONE] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired(name);
        let (view, window) = asked(&mac, &home, &mut phone, cx);
        let at = place(named("control-allow", &phone), window);
        mac.ask(ask::set_device_level(
            phone.device.id(),
            AccessLevel::ViewOnly,
        ));
        window.simulate_click(at, Modifiers::default());
        until("the refusal", window, |cx| refusal(&view, cx).is_some());
        let words = refusal(&view, window).unwrap().1;
        let refused = format!("{name} needs Control to use Face ID for Control.");
        assert_eq!(words, refused);
        assert!(!shows("control-show-new-code", window));
    }
}

/// The host did it, and the answer never came.
#[gpui::test]
fn an_allow_whose_answer_was_lost_is_told_by_what_the_host_lists(cx: &mut TestAppContext) {
    for reaches in [true, false] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.paired("iPhone");
        phone.offer_control(&mac);
        let (view, window) = page(&mac, &home, cx);
        let_it_settle(&mac, &view, window);
        mac.lose(!reaches, true);
        click(named("control-allow", &phone), window);
        window.run_until_parked();
        if reaches {
            until("the host to allow it", window, |_| {
                mac.count("SELECT count(*) FROM control_keys") == 1
            });
        }
        mac.cut();
        until("what is so now", window, |cx| {
            view.read_with(cx, |view, _| !view.control.busy)
        });
        match reaches {
            true => assert!(shows("control-allowed", window)),
            false => {
                let said = refusal(&view, window).unwrap().1;
                assert!(
                    said.contains("this Mac does not list this key as allowed"),
                    "{said}"
                );
                assert!(!said.contains("Nothing was allowed"), "{said}");
            }
        }
    }
}

#[gpui::test]
fn the_code_is_drawn_only_while_it_is_in_force(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let set_up = named("control-set-up", &phone);
    do_click(&view, set_up, cx);
    assert!(shows("control-code", cx) && !shows("control-replaces", cx));
    assert!(cx.read_from_clipboard().is_none());
    // Another code opened for it, such as by a second app, is not this page's to show.
    std::thread::sleep(Duration::from_millis(1100));
    mac.ask(ask::control_enroll_open(phone.device.id()));
    follow("the code to go", &view, cx, |cx| !shows("control-code", cx));
    do_click(&view, set_up, cx);
    assert!(shows("control-code", cx));
    do_click(&view, named("control-cancel", &phone), cx);
    assert!(!shows("control-code", cx));
    assert_eq!(listed(&mac, &phone).setup, None);
    // Its two minutes pass.
    do_click(&view, set_up, cx);
    mac.pass(Duration::from_secs(2 * 60));
    follow("the code to go", &view, cx, |cx| !shows("control-code", cx));
    // It was scanned.
    do_click(&view, set_up, cx);
    assert!(shows("control-code", cx));
    phone.offer_control(&mac);
    follow("the request", &view, cx, |cx| shows("control-waiting", cx));
    assert!(!shows("control-code", cx));
    assert!(view.read_with(cx, |view, _| view.control.qr.is_none()));
}

/// Each code voids the one before it, so only the last is drawn.
#[gpui::test]
fn of_two_codes_opened_at_once_the_last_is_drawn(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.paired("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let open = |cx: &mut VisualTestContext| {
        view.update(cx, |view, cx| view.open_control_code(phone.device.id(), cx));
        // The host has answered, and the page has not heard it.
        mac.ask(ask::control_access());
    };
    open(cx);
    mac.pass(Duration::from_millis(113));
    open(cx);
    until("the code", cx, |cx| shows("control-code", cx));
    let ends = listed(&mac, &phone).setup.unwrap().expires_at;
    let drawn = view.read_with(cx, |view, _| view.control.qr.as_ref().unwrap().1.expires_at);
    assert!((ends - drawn).abs() < 50, "{ends} {drawn}");
}

#[gpui::test]
fn a_code_another_app_opened_a_moment_later_takes_this_one_away(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.paired("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    do_click(&view, named("control-set-up", &phone), cx);
    assert!(shows("control-code", cx));
    let ends = listed(&mac, &phone).setup.unwrap().expires_at;
    mac.ask(ask::control_enroll_open(phone.device.id()));
    let later = listed(&mac, &phone).setup.unwrap().expires_at;
    mac.pass(Duration::from_millis(
        (113 - (later - ends).min(113)) as u64,
    ));
    mac.ask(ask::control_enroll_open(phone.device.id()));
    follow("the code to go", &view, cx, |cx| !shows("control-code", cx));
}

#[gpui::test]
fn cancel_voids_the_code_whatever_else_is_on_its_way(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.paired("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    do_click(&view, named("control-set-up", &phone), cx);
    view.update(cx, |view, _| view.control.busy = true);
    click(named("control-cancel", &phone), cx);
    until("the code to be closed", cx, |_| {
        listed(&mac, &phone).setup.is_none()
    });
    assert!(!shows("control-code", cx));
}

#[gpui::test]
fn the_page_s_own_clock_takes_the_code_away_too(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.paired("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    do_click(&view, named("control-set-up", &phone), cx);
    assert!(shows("control-code", cx));
    let device = listed(&mac, &phone);
    view.update(cx, |view, _| {
        let (_, qr) = view.control.qr.as_ref().unwrap();
        let ends = qr.expires_at.min(device.setup.as_ref().unwrap().expires_at);
        assert!(view.control.code_for(&device, ends - 1).is_some());
        assert!(view.control.code_for(&device, ends).is_none());
    });
}

#[gpui::test]
fn closing_the_page_and_turning_to_another_mac_void_the_code(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.paired("iPhone");
    use gpui_component::WindowExt as _;
    let (view, cx) = super::unsaved::over_the_window(&mac, &home, cx);
    do_click(&view, named("control-set-up", &phone), cx);
    assert!(shows("control-code", cx));
    let away = crate::HostChoice::Remote("away".into());
    cx.update(|window, cx| crate::select_host(away, window, cx));
    until("the code to be closed", cx, |_| {
        listed(&mac, &phone).setup.is_none()
    });
    assert!(view.read_with(cx, |view, _| view.control.qr.is_none()));
    cx.update(|window, cx| crate::select_host(crate::HostChoice::ThisMac, window, cx));
    await_shown(named("control-set-up", &phone), cx);
    do_click(&view, named("control-set-up", &phone), cx);
    assert!(listed(&mac, &phone).setup.is_some());
    drop(view);
    cx.update(|window, cx| window.close_all_dialogs(cx));
    until("the code to be closed", cx, |cx| {
        cx.executor().advance_clock(Duration::from_millis(250));
        draw(cx);
        listed(&mac, &phone).setup.is_none()
    });
}

/// What drives the window can capture it.
#[gpui::test]
fn no_code_is_drawn_while_the_app_is_driven(cx: &mut TestAppContext) {
    for driven in [false, true] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.control_phone("iPhone");
        let _driven = driven.then(crate::automation::drive_for_test);
        let (view, window) = page(&mac, &home, cx);
        do_click(&view, named("control-set-up", &phone), window);
        assert!(shows("control-code", window));
        assert_eq!(shows("secret-qr", window), !driven);
        do_click(&view, named("control-cancel", &phone), window);
        do_click(&view, named("control-code", &phone), window);
        assert!(code_shown(&view, window).is_some());
        assert_eq!(shows("control-code-drawn", window), !driven);
        do_click(&view, named("control-saved-code", &phone), window);
    }
}

/// In the dialog that Settings is, as the keyboard has it.
#[gpui::test]
fn no_key_takes_the_recovery_code_away_before_it_was_saved(cx: &mut TestAppContext) {
    use gpui_component::WindowExt as _;
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    // Another device's code could be made below the sheet.
    let phone = mac.control_phone("iPhone");
    ready(&mac, "Work iPhone");
    let (view, cx) = super::unsaved::over_the_window(&mac, &home, cx);
    // A question is not answered by Enter, nor Settings closed with it.
    do_click(&view, "control-switch-off", cx);
    press("enter", cx);
    assert!(view.read_with(cx, |view, _| view.control_sheet_is_open()));
    view.update(cx, |view, _| view.control.sheet = None);
    do_click(&view, named("control-code", &phone), cx);
    let code = code_shown(&view, cx).expect("the code");
    for key in ["enter", "escape", "space"] {
        press(key, cx);
        assert_eq!(code_shown(&view, cx), Some(code.clone()), "{key}");
    }
    read_it(cx);
    // At each place Tab reaches, from the start: only its one button closes it.
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    let mut closed = 0;
    for tabs in 1..20 {
        view.update(cx, |view, cx| {
            let code = ControlCode { code: code.clone() };
            view.control.sheet = Some(Sheet::Code(device.clone(), code));
            cx.notify();
        });
        draw(cx);
        cx.update(|window, cx| window.blur(cx));
        for _ in 0..tabs {
            cx.simulate_keystrokes("tab");
        }
        draw(cx);
        press("space", cx);
        match code_shown(&view, cx) {
            Some(shown) => assert_eq!(shown, code, "{tabs}"),
            None => {
                assert!(!view.read_with(cx, |view, _| view.control_sheet_is_open()));
                closed += 1;
            }
        }
        assert!(view.read_with(cx, |view, _| !view.control.busy), "{tabs}");
        let open = cx.update(|window, cx| window.has_active_dialog(cx));
        assert!(open, "Settings closed after {tabs}");
    }
    assert!(closed > 0, "the keys do reach its button");
    assert!(!required(&mac));
    assert!(listed(&mac, &phone).code_made);
}
fn press(key: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
    cx.run_until_parked();
    draw(cx);
}

#[gpui::test]
fn a_code_for_a_device_with_a_key_says_what_a_new_key_ends(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    do_click(&view, named("control-set-up", &phone), cx);
    assert!(shows("control-code", cx) && shows("control-replaces", cx));
    let now = listed(&mac, &phone);
    assert_eq!((now.key_id, now.code_made), (Some(phone.face.id()), true));
}

#[gpui::test]
fn after_allow_the_next_step_is_the_code_and_the_switch_stays_off(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let (view, cx) = asked(&mac, &home, &mut phone, cx);
    do_click(&view, named("control-allow", &phone), cx);
    assert!(shows("control-allowed", cx) && !shows("control-request", cx));
    do_click(&view, named("control-next-code", &phone), cx);
    let code = code_shown(&view, cx).expect("the code");
    assert!(read_recovery_code(&code).is_some());
    assert!(listed(&mac, &phone).code_made, "stored before it is shown");
    assert!(cx.read_from_clipboard().is_none());
    // Nothing but its one button closes it, and nothing turns the switch on.
    cx.simulate_keystrokes("escape");
    cx.simulate_click(
        gpui::point(gpui::px(880.), gpui::px(5900.)),
        Modifiers::default(),
    );
    view.update(cx, |view, cx| assert!(view.dismiss_confirmation(cx)));
    assert_eq!(code_shown(&view, cx), Some(code));
    assert!(!required(&mac));
    do_click(&view, named("control-saved-code", &phone), cx);
    assert_eq!(code_shown(&view, cx), None);
    settled(&view, cx);
    until("the card to go", cx, |cx| !shows("control-allowed", cx));
    assert!(!required(&mac));
    assert!(shows("control-switch-off", cx), "now it can go on");
}

#[gpui::test]
fn a_new_code_asks_first_and_one_that_was_not_saved_shows_none(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let old = make_code(&mac, &phone);
    let (view, cx) = page(&mac, &home, cx);
    do_click(&view, named("control-code", &phone), cx);
    assert!(view.read_with(cx, |view, _| matches!(
        view.control.sheet,
        Some(Sheet::NewCode(_))
    )));
    do_click(&view, "control-sheet-close", cx);
    for write in ["INSERT", "UPDATE"] {
        fail(&mac, write, "control_keys");
    }
    do_click(&view, named("control-code", &phone), cx);
    do_click(&view, "control-sheet-act", cx);
    assert!(view.read_with(cx, |view, _| matches!(
        view.control.sheet,
        Some(Sheet::CodeNotMade(_))
    )));
    for write in ["INSERT", "UPDATE"] {
        mend(&mac, write, "control_keys");
    }
    let mut phone = phone;
    do_click(&view, "control-sheet-close", cx);
    phone.recover(&old);
    look(&mac, &view, cx);
    assert!(!listed(&mac, &phone).code_made, "the old one was as it was");
    do_click(&view, named("control-code", &phone), cx);
    assert!(code_shown(&view, cx).is_some(), "the first asks nothing");
}

#[gpui::test]
fn a_code_that_is_refused_is_said_in_the_host_s_words(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let at = place(named("control-code", &phone), cx);
    mac.ask(ask::control_disable(phone.device.id()));
    cx.simulate_click(at, Modifiers::default());
    until("the refusal", cx, |cx| refusal(&view, cx).is_some());
    let (title, words) = refusal(&view, cx).unwrap();
    assert_eq!(
        title,
        format!("No recovery code was made for iPhone {}", short(&phone))
    );
    assert_eq!(words, "Set up Face ID for iPhone first.");
    assert!(code_shown(&view, cx).is_none() && shows("control-close", cx));
}

#[gpui::test]
fn a_code_whose_answer_was_lost_is_not_said_to_have_failed(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    mac.lose(false, true);
    click(named("control-code", &phone), cx);
    until("the code to be stored", cx, |_| {
        mac.count("SELECT count(*) FROM control_keys WHERE code_tag IS NOT NULL") == 1
    });
    mac.cut();
    until("what is said", cx, |cx| error(&view, cx).is_some());
    let said = error(&view, cx).unwrap();
    assert!(said.ends_with(crate::control_words::CODE_LOST), "{said}");
    assert!(code_shown(&view, cx).is_none() && refusal(&view, cx).is_none());
}

#[gpui::test]
fn names_are_drawn_without_what_hides_or_turns_text_and_with_the_short_id(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("Robin's\n \u{202e}iPhone\u{200b}");
    let (view, cx) = asked(&mac, &home, &mut phone, cx);
    let named = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    assert_eq!(named.text(), format!("Robin's iPhone ({})", short(&phone)));
    let heading = crate::control_words::Heading::of("Set up Face ID for ", &named, "");
    let (text, id) = heading.text();
    assert_eq!(
        text,
        format!("Set up Face ID for Robin's iPhone {}", short(&phone))
    );
    assert_eq!(&text[id], short(&phone));
    assert_eq!(
        view.read_with(cx, |view, _| view.host_shown()),
        "Studio Mac"
    );
}

#[gpui::test]
fn nothing_is_set_up_while_remote_access_is_off(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (phone, none) = (ready(&mac, "iPhone"), mac.paired("iPad"));
    mac.ask(ask::set_remote_access(false));
    let (view, cx) = page(&mac, &home, cx);
    let offered = acts(&cell(&view, &phone, cx));
    assert_eq!(offered, [Act::MakeNewCode, Act::Exempt, Act::Forget]);
    assert_eq!(acts(&cell(&view, &none, cx)), []);
    assert!(!shows(named("control-set-up", &none), cx));
}
