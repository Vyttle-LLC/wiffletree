//! The switch: what stands where it is, turning it on and off, and why it is on.
use super::*;
use crate::control_words::{NeedsFirst, Next, WithoutCode};
use ControlSwitchProblem::{Missing, NotSaved, NotSealed, Unreadable};

const PROBLEMS: [ControlSwitchProblem; 3] = [Missing, NotSealed, Unreadable];

/// Puts the stored switch, of a host that does not run, into the state.
fn spoil(mac: &Mac, problem: ControlSwitchProblem) {
    mac.sql(match problem {
        Missing => "DELETE FROM control_switch",
        NotSealed | NotSaved => "UPDATE control_switch SET tag = zeroblob(32)",
        Unreadable => "DROP TABLE control_switch; CREATE TABLE control_switch (other TEXT)",
    });
}
fn turn_off_by_the_page(view: &Entity<Settings>, cx: &mut VisualTestContext) {
    click_switch(true, view, cx);
    assert!(view.read_with(cx, |view, _| matches!(
        view.control.sheet,
        Some(Sheet::TurnOff)
    )));
    do_click(view, "control-sheet-act", cx);
}
fn click_switch(on: bool, view: &Entity<Settings>, cx: &mut VisualTestContext) {
    let selector = match on {
        true => "control-switch-on",
        false => "control-switch-off",
    };
    do_click(view, selector, cx);
}
fn turn_on_by_the_page(view: &Entity<Settings>, cx: &mut VisualTestContext) {
    click_switch(false, view, cx);
    assert!(view.read_with(cx, |view, _| matches!(
        view.control.sheet,
        Some(Sheet::TurnOn(_))
    )));
    do_click(view, "control-sheet-act", cx);
}

#[gpui::test]
fn the_switch_is_there_only_once_it_can_go_on_and_the_next_step_before(cx: &mut TestAppContext) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let Shown::Next(Next::SetUp(devices)) = shown(&view, cx) else {
        panic!("{:?}", shown(&view, cx));
    };
    assert_eq!(devices.len(), 1);
    assert!(!shows("control-switch-off", cx) && shows("control-switch-off-word", cx));
    do_click(&view, named("control-first", &phone), cx);
    assert!(shows("control-code", cx));
    // With remote access off there is nothing to set up.
    mac.turn_remote_access(false);
    view.update(cx, |view, cx| view.ask_remote(ask::remote_access(), cx));
    until("the words", cx, |cx| shows("control-remote-first", cx));
    mac.turn_remote_access(true);
    view.update(cx, |view, cx| view.ask_remote(ask::remote_access(), cx));
    phone.drop_line(&mac);
    phone.offer_control(&mac);
    mac.settle();
    mac.ask(ask::control_allow(phone.device.id(), phone.face.id()));
    look(&mac, &view, cx);
    let wanted = |shown| matches!(shown, Shown::Next(Next::MakeCode(_)));
    assert!(wanted(shown(&view, cx)));
    assert!(!shows("control-switch-off", cx));
    do_click(&view, named("control-first-code", &phone), cx);
    assert!(code_shown(&view, cx).is_some());
    do_click(&view, named("control-saved-code", &phone), cx);
    look(&mac, &view, cx);
    assert_eq!(shown(&view, cx), Shown::Off);
    assert!(shows("control-switch-off", cx) && !required(&mac));
}

#[gpui::test]
fn with_several_devices_one_is_chosen(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phones = [mac.paired("iPhone"), mac.paired("iPad")];
    let (view, cx) = page(&mac, &home, cx);
    assert!(!shows(named("control-first", &phones[0]), cx));
    do_click(&view, "control-choose", cx);
    for phone in &phones {
        assert!(shows(named("control-first", phone), cx));
    }
    do_click(&view, named("control-first", &phones[1]), cx);
    assert!(listed(&mac, &phones[1]).setup.is_some());
    assert!(listed(&mac, &phones[0]).setup.is_none());
}

#[gpui::test]
fn an_exempt_device_counts_only_for_a_key_and_code_of_its_own(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let bare = mac.paired("MacBook Air");
    exempt(&mac, &phone, true);
    exempt(&mac, &bare, true);
    let (view, cx) = page(&mac, &home, cx);
    let Shown::Next(Next::MakeCode(WithoutCode { by_face, exempt })) = shown(&view, cx) else {
        panic!("{:?}", shown(&view, cx));
    };
    assert!(by_face.is_empty());
    assert_eq!(
        exempt.iter().map(|d| d.id.clone()).collect::<Vec<_>>(),
        [phone.device.id()]
    );
    do_click(&view, named("control-line-code", &phone), cx);
    assert!(code_shown(&view, cx).is_some());
    look(&mac, &view, cx);
    assert_eq!(shown(&view, cx), Shown::Off);
}

#[gpui::test]
fn the_switch_is_stored_first_and_each_not_required_after_it(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (laptop, old) = (mac.paired("MacBook Air"), mac.paired("Old iPhone"));
    let (view, cx) = page(&mac, &home, cx);
    click_switch(false, &view, cx);
    assert!(!required(&mac), "it asks first");
    do_click(&view, named("control-exempts", &old), cx);
    do_click(&view, named("control-exempts", &laptop), cx);
    do_click(&view, named("control-reads", &old), cx);
    assert!(!shows(named("control-exempts", &phone), cx), "it has a key");
    do_click(&view, "control-sheet-act", cx);
    look(&mac, &view, cx);
    assert!(required(&mac));
    assert_eq!(listed(&mac, &laptop).standing, ControlStanding::NotRequired);
    assert_eq!(listed(&mac, &old).standing, ControlStanding::NoKey);
    let (first, second) = (
        mac.count("SELECT min(rowid) FROM control_changes WHERE kind = 'required_on'"),
        mac.count("SELECT min(rowid) FROM control_changes WHERE kind = 'exempted'"),
    );
    assert!(first < second, "{first} {second}");
    assert_eq!(shown(&view, cx), Shown::On);
    assert!(shows("control-exempt-devices", cx));
    assert!(view.read_with(cx, |view, _| view.control.sheet.is_none()));
}

/// Each way the switch fails leaves every device as it was.
#[gpui::test]
fn a_switch_that_could_not_be_saved_is_still_off_and_nothing_else_is_stored(
    cx: &mut TestAppContext,
) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    ready(&mac, "iPhone");
    let laptop = mac.paired("MacBook Air");
    let (view, cx) = page(&mac, &home, cx);
    let lock = mac.lock_store();
    click_switch(false, &view, cx);
    do_click(&view, named("control-exempts", &laptop), cx);
    do_click(&view, "control-sheet-act", cx);
    let still_off = |view: &Entity<Settings>, cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| match &view.control.sheet {
            Some(Sheet::StillOff(chosen)) => Some(chosen.clone()),
            _ => None,
        })
    };
    assert_eq!(still_off(&view, cx), Some([laptop.device.id()].into()));
    assert_eq!((required(&mac), shown(&view, cx)), (false, Shown::Off));
    drop(lock);
    assert_eq!(listed(&mac, &laptop).standing, ControlStanding::NoKey);
    assert_eq!(mac.count("SELECT count(*) FROM control_exempt"), 0);
    // Try again has what was chosen.
    do_click(&view, "control-sheet-act", cx);
    look(&mac, &view, cx);
    assert!(required(&mac));
    assert_eq!(listed(&mac, &laptop).standing, ControlStanding::NotRequired);
}

#[gpui::test]
fn a_switch_refused_at_the_click_says_why_and_stores_no_not_required(cx: &mut TestAppContext) {
    for (gone, why) in [
        ("code", NeedsFirst::RecoveryCode),
        ("key", NeedsFirst::FaceId),
    ] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = mac.control_phone("iPhone");
        let code = make_code(&mac, &phone);
        let laptop = mac.paired("MacBook Air");
        let (view, window) = page(&mac, &home, cx);
        click_switch(false, &view, window);
        do_click(&view, named("control-exempts", &laptop), window);
        match gone {
            "code" => phone.recover(&code),
            _ => drop(mac.ask(ask::control_disable(phone.device.id()))),
        }
        do_click(&view, "control-sheet-act", window);
        let said = view.read_with(window, |view, _| match &view.control.sheet {
            Some(Sheet::Refused(why)) => Some(*why),
            _ => None,
        });
        assert_eq!(said, Some(why));
        assert!(!required(&mac));
        assert_eq!(listed(&mac, &laptop).standing, ControlStanding::NoKey);
        do_click(&view, "control-sheet-act", window);
        match gone {
            "code" => assert!(code_shown(&view, window).is_some()),
            _ => assert!(shows("control-code", window)),
        }
        assert!(!required(&mac), "its way on does not turn it on");
    }
}

#[gpui::test]
fn an_exemption_that_was_not_saved_says_so_on_its_row_until_it_is(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    ready(&mac, "iPhone");
    let laptop = mac.paired("MacBook Air");
    fail(&mac, "INSERT", "control_exempt");
    let (view, cx) = page(&mac, &home, cx);
    click_switch(false, &view, cx);
    do_click(&view, named("control-exempts", &laptop), cx);
    do_click(&view, "control-sheet-act", cx);
    look(&mac, &view, cx);
    assert!(required(&mac), "the switch was saved first");
    let row = cell(&view, &laptop, cx);
    assert_eq!(row.text, "Not required was not saved");
    assert_eq!(acts(&row), [Act::ExemptAgain]);
    do_click(&view, named("control-exempt", &laptop), cx);
    assert_eq!(cell(&view, &laptop, cx).text, "Not required was not saved");
    assert_eq!(error(&view, cx), None, "the row says it");
    mend(&mac, "INSERT", "control_exempt");
    do_click(&view, named("control-exempt", &laptop), cx);
    assert!(
        view.read_with(cx, |view, _| view.control.sheet.is_none()),
        "it asks nothing"
    );
    assert_eq!(cell(&view, &laptop, cx).text, "Not required");
}

fn exempts(mac: &Mac) -> usize {
    (mac.bridge).sent(|command| matches!(command, Command::ControlExempt { .. }))
}

/// The switch is stored, and its answer lost with the connection.
#[gpui::test]
fn no_not_required_is_sent_on_a_connection_that_came_back(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    ready(&mac, "iPhone");
    let (laptop, old) = (mac.paired("MacBook Air"), mac.paired("Old iPhone"));
    let (view, cx) = page(&mac, &home, cx);
    click_switch(false, &view, cx);
    do_click(&view, named("control-exempts", &laptop), cx);
    do_click(&view, named("control-exempts", &old), cx);
    mac.lose(false, true);
    click("control-sheet-act", cx);
    until("the switch", cx, |_| {
        mac.count("SELECT count(*) FROM control_changes WHERE kind = 'required_on'") == 1
    });
    mac.cut();
    settled(&view, cx);
    follow("the page", &view, cx, |cx| {
        view.read_with(cx, |view, _| {
            view.mac().current && view.control.access.is_some()
        })
    });
    assert!(required(&mac));
    assert_eq!(exempts(&mac), 0);
    for device in [&laptop, &old] {
        let row = cell(&view, device, cx);
        assert_eq!(row.text, "Not required was not saved");
        assert_eq!(acts(&row), [Act::ExemptAgain]);
    }
    // Given by a click of now.
    do_click(&view, named("control-exempt", &laptop), cx);
    assert_eq!(cell(&view, &laptop, cx).text, "Not required");
    assert_eq!(exempts(&mac), 1);
}

/// Some were sent before the loss.
#[gpui::test]
fn no_further_not_required_is_sent_once_the_connection_is_lost(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let chosen = (0..200).map(|number| format!("device {number}")).collect();
    let before = mac.bridge.drops();
    view.update(cx, |view, cx| view.require_control(chosen, cx));
    while exempts(&mac) == 0 {
        cx.run_until_parked();
    }
    mac.cut();
    while mac.bridge.drops() == before {
        std::thread::sleep(Duration::from_millis(1));
    }
    let sent = exempts(&mac);
    assert!(sent < 200);
    settled(&view, cx);
    assert_eq!(exempts(&mac), sent);
}

#[gpui::test]
fn a_code_gone_says_which_device_has_none_and_leaves_the_switch_on(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.control_phone("iPhone");
    let code = make_code(&mac, &phone);
    let mut second = mac.control_phone("Work iPhone");
    let other = make_code(&mac, &second);
    require(&mac, true);
    let (view, cx) = page(&mac, &home, cx);
    assert_eq!(codes(&view, cx), Codes::AllMade);
    phone.recover(&code);
    look(&mac, &view, cx);
    let Codes::Lacking(lacking) = codes(&view, cx) else {
        panic!("{:?}", codes(&view, cx));
    };
    assert_eq!(lacking.by_face.len(), 1);
    assert!(shows("control-no-code", cx) && !shows("control-no-codes", cx));
    second.recover(&other);
    look(&mac, &view, cx);
    assert!(shows("control-no-codes", cx) && shows("control-switch-on", cx) && required(&mac));
    for phone in [&phone, &second] {
        assert!(shows(named("control-line-code", phone), cx));
    }
    do_click(&view, named("control-line-code", &phone), cx);
    assert!(code_shown(&view, cx).is_some());
    do_click(&view, named("control-saved-code", &phone), cx);
    // With no key in force either, it offers to set one up.
    for phone in [&phone, &second] {
        mac.ask(ask::control_disable(phone.device.id()));
    }
    look(&mac, &view, cx);
    assert!(matches!(codes(&view, cx), Codes::None { ref set_up, .. } if set_up.len() == 2));
    assert!(shows(named("control-first", &phone), cx) && required(&mac));
    // It is never said of a View only device.
    for phone in [&phone, &second] {
        mac.ask(ask::set_device_level(
            phone.device.id(),
            AccessLevel::ViewOnly,
        ));
    }
    look(&mac, &view, cx);
    assert_eq!(codes(&view, cx), Codes::AllMade);
}

#[gpui::test]
fn turning_it_off_asks_once_and_keeps_keys_and_codes(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    require(&mac, true);
    let (view, cx) = page(&mac, &home, cx);
    click_switch(true, &view, cx);
    assert!(required(&mac), "it asks");
    do_click(&view, "control-sheet-close", cx);
    assert!(required(&mac));
    turn_off_by_the_page(&view, cx);
    assert_eq!((required(&mac), shown(&view, cx)), (false, Shown::Off));
    let now = listed(&mac, &phone);
    assert_eq!((now.key_id, now.code_made), (Some(phone.face.id()), true));
    assert_eq!(error(&view, cx), None);
}

#[gpui::test]
fn an_off_that_was_not_saved_is_drawn_off_until_the_restart_and_not_as_failed(
    cx: &mut TestAppContext,
) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let code = make_code(&mac, &phone);
    require(&mac, true);
    let (view, cx) = page(&mac, &home, cx);
    let lock = mac.lock_store();
    turn_off_by_the_page(&view, cx);
    let off = |switch, next| Shown::OffForNow {
        switch,
        retry: true,
        next,
    };
    assert_eq!(shown(&view, cx), off(true, None));
    assert!(shows("control-off-for-now", cx) && shows("control-switch-off", cx));
    assert!(!shows("control-switch-on", cx) && !shows("control-error", cx));
    assert_eq!(error(&view, cx), None);
    assert!(!required(&mac));
    // It is not tried again by itself.
    for _ in 0..5 {
        mac.settle();
        tick(&view, cx);
    }
    do_click(&view, "control-save-off", cx);
    assert_eq!(shown(&view, cx), off(true, None));
    assert_eq!(error(&view, cx), None);
    drop(lock);
    // Where it can't go on there is no switch, and what comes next instead.
    let mut phone = phone;
    phone.recover(&code);
    look(&mac, &view, cx);
    let Shown::OffForNow { switch, next, .. } = shown(&view, cx) else {
        panic!("{:?}", shown(&view, cx));
    };
    assert!(!switch && matches!(next, Some(Next::MakeCode(_))));
    assert!(!shows("control-switch-off", cx) && shows(named("control-first-code", &phone), cx));
    // What is stored counts again after a restart.
    mac.restart(|_| {});
    follow("the host", &view, cx, |cx| {
        view.read_with(cx, |view, _| {
            view.control.access.as_ref().is_some_and(|a| a.required)
        })
    });
    assert_eq!(shown(&view, cx), Shown::On);
    turn_off_by_the_page(&view, cx);
    assert_eq!((required(&mac), access(&mac).switch_problem), (false, None));
}

#[gpui::test]
fn trying_again_to_save_an_off_saves_it(cx: &mut TestAppContext) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    ready(&mac, "iPhone");
    require(&mac, true);
    let (view, cx) = page(&mac, &home, cx);
    let lock = mac.lock_store();
    turn_off_by_the_page(&view, cx);
    drop(lock);
    do_click(&view, "control-save-off", cx);
    assert_eq!(shown(&view, cx), Shown::Off);
    mac.restart(|_| {});
    assert!(!required(&mac));
}

#[gpui::test]
fn each_problem_turns_off_with_a_device_and_remote_access_on(cx: &mut TestAppContext) {
    turns_off_from_each_problem(true, true, true, cx);
}
#[gpui::test]
fn each_problem_turns_off_with_a_device_and_remote_access_off(cx: &mut TestAppContext) {
    turns_off_from_each_problem(true, true, false, cx);
}
#[gpui::test]
fn each_problem_turns_off_with_no_device_and_remote_access_on(cx: &mut TestAppContext) {
    turns_off_from_each_problem(true, false, true, cx);
}
#[gpui::test]
fn each_problem_turns_off_with_no_device_and_remote_access_off(cx: &mut TestAppContext) {
    turns_off_from_each_problem(true, false, false, cx);
}
#[gpui::test]
fn with_the_gate_closed_each_problem_turns_off_with_a_device_and_remote_access_on(
    cx: &mut TestAppContext,
) {
    turns_off_from_each_problem(false, true, true, cx);
}
#[gpui::test]
fn with_the_gate_closed_each_problem_turns_off_with_a_device_and_remote_access_off(
    cx: &mut TestAppContext,
) {
    turns_off_from_each_problem(false, true, false, cx);
}
#[gpui::test]
fn with_the_gate_closed_each_problem_turns_off_with_no_device_and_remote_access_on(
    cx: &mut TestAppContext,
) {
    turns_off_from_each_problem(false, false, true, cx);
}
#[gpui::test]
fn with_the_gate_closed_each_problem_turns_off_with_no_device_and_remote_access_off(
    cx: &mut TestAppContext,
) {
    turns_off_from_each_problem(false, false, false, cx);
}

/// Each way a stored switch counts as on is drawn with a switch, and turned off there.
fn turns_off_from_each_problem(gate: bool, device: bool, remote: bool, cx: &mut TestAppContext) {
    // Without a key or an exemption a missing setting is none at all.
    let problems = PROBLEMS
        .into_iter()
        .filter(|problem| device || *problem != Missing);
    for problem in problems {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = ready(&mac, "iPhone");
        if !device {
            mac.ask(ask::remove_device(phone.device.id()));
        }
        mac.ask(ask::set_remote_access(remote));
        mac.gate = gate;
        mac.restart(|mac| spoil(mac, problem));
        let (view, window) = page(&mac, &home, cx);
        assert_eq!(shown(&view, window), Shown::OnBecause(problem));
        assert!(shows("control-problem", window), "{problem:?}");
        assert!(shows("control-switch-on", window), "{problem:?}");
        turn_off_by_the_page(&view, window);
        let now = access(&mac);
        assert_eq!(
            (now.required, now.switch_problem),
            (false, None),
            "{problem:?}"
        );
        assert!(!shows("control-switch-on", window), "{problem:?}");
        mac.restart(|_| {});
        assert!(!required(&mac), "{problem:?}: after a restart");
    }
}

const ROW: &str = "UPDATE devices SET name = x'ff' WHERE name = 'iPad'";
const COLUMN: &str = "ALTER TABLE devices RENAME COLUMN name TO was_name";

#[gpui::test]
fn with_a_device_unreadable_it_is_drawn_and_turned_off(cx: &mut TestAppContext) {
    turns_off_with_devices_unreadable(ROW, Shown::On, cx);
}
#[gpui::test]
fn with_a_device_unreadable_and_no_setting_it_is_drawn_and_turned_off(cx: &mut TestAppContext) {
    turns_off_with_devices_unreadable(ROW, Shown::OnBecause(Missing), cx);
}
#[gpui::test]
fn with_the_devices_unreadable_it_is_drawn_and_turned_off(cx: &mut TestAppContext) {
    turns_off_with_devices_unreadable(COLUMN, Shown::OnBecause(Missing), cx);
}

/// Then remote access itself can't be told, and the switch is turned off all the same, for good.
fn turns_off_with_devices_unreadable(damage: &str, why: Shown, cx: &mut TestAppContext) {
    for gate in [true, false] {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        ready(&mac, "iPhone");
        mac.paired("iPad");
        require(&mac, true);
        mac.gate = gate;
        mac.stop();
        mac.sql(damage);
        if why != Shown::On {
            spoil(&mac, Missing);
        }
        mac.serve();
        until_answered(&mac);
        set_up(&mac, home.path(), cx);
        let mut shown_page = None;
        let (_, window) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Settings::new(window, cx));
            shown_page = Some(view.clone());
            gpui_component::Root::new(view, window, cx)
        });
        window.simulate_resize(gpui::size(gpui::px(900.), gpui::px(6000.)));
        let view = shown_page.unwrap();
        await_shown("control-switch-on", window);
        assert!(view.read_with(window, |view, _| view.remote.is_none()));
        assert_eq!(shown(&view, window), why, "gate {gate}");
        // A paired device may well be refused by the switch alone.
        let asks = view.read_with(window, |view, _| {
            let access = view.control.access.as_ref().unwrap();
            crate::control_words::turn_off(access, view.mac()).explains[0]
                .0
                .clone()
        });
        assert!(asks.starts_with("Every Control device"), "{asks}");
        turn_off_by_the_page(&view, window);
        assert!(!required(&mac), "gate {gate}");
        assert!(!shows("control-switch-on", window));
        let off = match gate {
            true => Shown::Off,
            false => Shown::Unavailable,
        };
        assert_eq!(shown(&view, window), off);
        assert!(shows("control-required-card", window));
        mac.stop();
        mac.serve();
        until_answered(&mac);
        let now = access(&mac);
        assert_eq!((now.required, now.switch_problem), (false, None));
    }
}
fn until_answered(mac: &Mac) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while mac.bridge.ask_now(ask::control_access()).is_err() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[gpui::test]
fn an_unreadable_setting_offers_nothing_for_a_device_whose_key_was_not_found(
    cx: &mut TestAppContext,
) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (found, none) = (ready(&mac, "iPhone"), mac.paired("iPad"));
    mac.restart(|mac| spoil(mac, Unreadable));
    let (view, cx) = page(&mac, &home, cx);
    let row = cell(&view, &none, cx);
    assert_eq!((row.text.as_str(), acts(&row)), ("No key found", vec![]));
    let row = cell(&view, &found, cx);
    assert!(row.text.starts_with("Key ") && acts(&row).contains(&Act::Forget));
}

/// Remote access is on, and the key fails each time.
#[gpui::test]
fn a_key_that_keeps_failing_is_read_once_at_the_start_and_then_only_for_a_click(
    cx: &mut TestAppContext,
) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    // Terminal has something the key is for too.
    let phone = mac.phone("iPhone");
    let mut phone_for_control = mac.paired("iPad");
    phone_for_control.offer_control(&mac);
    mac.settle();
    mac.ask(ask::control_allow(
        phone_for_control.device.id(),
        phone_for_control.face.id(),
    ));
    make_code(&mac, &phone_for_control);
    require(&mac, true);
    mac.key_fails.store(true, Ordering::SeqCst);
    mac.restart(|_| {});
    let (view, cx) = page(&mac, &home, cx);
    // What the page's opening asked has been answered.
    for _ in 0..5 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(50));
    }
    let reads = |mac: &Mac| mac.key_reads.load(Ordering::SeqCst);
    let opened = reads(&mac);
    assert!(shows("control-key-unread", cx) && shows("control-problem", cx));
    for phone in [&phone, &phone_for_control] {
        assert_eq!(cell(&view, phone, cx).text, "Can't be told now");
    }
    // A minute of the page's own timers, and of the host's word that something changed.
    for _ in 0..60 {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        tick(&view, cx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(reads(&mac), opened, "nothing asks for it by itself");
    // M9c, then M10c.
    let question = view.read_with(cx, |view, _| {
        let access = view.control.access.as_ref().unwrap();
        crate::control_words::turn_off(access, view.mac())
    });
    assert_eq!(
        question.explains[0].0,
        "If this Mac's key still can't be read, it is off only until Wiffletree restarts. Once remote access works, every Control device, and anyone with a copy of its pairing key, can then change things here with no face."
    );
    turn_off_by_the_page(&view, cx);
    let after = Shown::OffForNow {
        switch: false,
        retry: false,
        next: None,
    };
    assert_eq!(shown(&view, cx), after);
    assert!(!shows("control-save-off", cx) && !shows("control-switch-off", cx));
    for _ in 0..5 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(20));
    }
    let clicked = reads(&mac);
    assert!(
        clicked > opened && clicked <= opened + 4,
        "{opened} {clicked}"
    );
    for _ in 0..30 {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        tick(&view, cx);
    }
    assert_eq!(reads(&mac), clicked);
    // It can be read again: off and on, which the human clicks.
    mac.key_fails.store(false, Ordering::SeqCst);
    view.update(cx, |view, cx| {
        view.ask_remote(ask::set_remote_access(false), cx)
    });
    view.update(cx, |view, cx| {
        view.ask_remote(ask::set_remote_access(true), cx)
    });
    until("remote access", cx, |cx| !shows("control-key-unread", cx));
    look(&mac, &view, cx);
    assert!(shows("control-off-for-now", cx) && shows("control-save-off", cx));
}

/// Its own asking is not what it asks again for, whatever the host has.
#[gpui::test]
fn an_open_page_at_rest_asks_nothing(cx: &mut TestAppContext) {
    for set_up in [false, true] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        if set_up {
            ready(&mac, "iPhone");
            require(&mac, true);
        }
        let (view, window) = page(&mac, &home, cx);
        let ticks = |count: usize, window: &mut VisualTestContext| {
            for _ in 0..count {
                tick(&view, window);
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        // What was announced before it opened is answered first.
        ticks(20, window);
        let asked = |mac: &Mac| mac.bridge.sent(|c| matches!(c, Command::ControlAccess));
        let before = asked(&mac);
        ticks(40, window);
        assert_eq!(asked(&mac), before, "set up: {set_up}");
        require(&mac, false);
        mac.ask(ask::set_remote_access(false));
        follow("what changed", &view, window, |_| asked(&mac) > before);
    }
}

/// The host went on running, so the app's events go on and it is not told that any were lost.
#[gpui::test]
fn the_switch_is_drawn_again_once_the_connection_is_back(cx: &mut TestAppContext) {
    for (key_fails, remote_on) in [(true, true), (false, false), (false, true)] {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        ready(&mac, "iPhone");
        require(&mac, true);
        if !remote_on {
            mac.ask(ask::set_remote_access(false));
        }
        mac.key_fails.store(key_fails, Ordering::SeqCst);
        mac.restart(|_| {});
        let (view, window) = page(&mac, &home, cx);
        follow("the switch", &view, window, |cx| {
            shows("control-switch-on", cx)
        });
        for _ in 0..10 {
            tick(&view, window);
            std::thread::sleep(Duration::from_millis(50));
        }
        mac.cut();
        follow("the loss", &view, window, |cx| {
            view.read_with(cx, |view, _| view.control.access.is_none())
        });
        follow("the switch again", &view, window, |cx| {
            shows("control-switch-on", cx)
        });
        let reads = mac.key_reads.load(Ordering::SeqCst);
        for _ in 0..20 {
            tick(&view, window);
            std::thread::sleep(Duration::from_millis(50));
        }
        let after = mac.key_reads.load(Ordering::SeqCst);
        assert!(after <= reads + 2, "it is asked once: {reads} {after}");
        turn_off_by_the_page(&view, window);
        assert!(!required(&mac), "key fails: {key_fails}, on: {remote_on}");
    }
}

#[gpui::test]
fn with_nothing_of_face_id_a_key_that_fails_shows_only_that(cx: &mut TestAppContext) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.paired("iPhone");
    mac.key_fails.store(true, Ordering::SeqCst);
    mac.restart(|_| {});
    let (view, cx) = page(&mac, &home, cx);
    assert!(shows("control-key-unread", cx));
    assert_eq!(shown(&view, cx), Shown::Nothing);
    assert!(!shows("control-required-card", cx) && !shows("control-column", cx));
    assert!(shows(named("remove", &phone), cx), "what takes away stays");
}

#[gpui::test]
fn turning_it_on_keeps_to_the_question_and_to_one_click(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    click_switch(false, &view, cx);
    do_click(&view, "control-sheet-close", cx);
    assert!(!required(&mac));
    click_switch(false, &view, cx);
    view.update(cx, |view, cx| assert!(view.dismiss_confirmation(cx)));
    assert!(!required(&mac));
    turn_on_by_the_page(&view, cx);
    assert!(required(&mac));
    assert_eq!(shown(&view, cx), Shown::On);
}
