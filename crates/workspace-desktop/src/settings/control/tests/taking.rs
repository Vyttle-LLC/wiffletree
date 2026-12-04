//! Taking away: what asks first, and what is not allowed. What was not saved is in `unsaved.rs`.
use super::*;

/// What the sheet asks, without its Heading's marks.
pub(super) fn asks(view: &Entity<Settings>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, _| match &view.control.sheet {
        Some(Sheet::Take(take, device)) => {
            Some(crate::control_words::question(*take, device).asks.text().0)
        }
        _ => None,
    })
}

#[gpui::test]
fn forget_view_only_and_remove_ask_first_for_a_device_with_a_key(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let name = format!("iPhone {}", short(&phone));
    let (forget, remove) = (named("control-forget", &phone), named("remove", &phone));
    for (selector, question) in [
        (forget, format!("Forget the Face ID key of {name}?")),
        (view_only(&phone), format!("Change {name} to View only?")),
        (remove, format!("Remove {name}?")),
    ] {
        do_click(&view, selector, cx);
        assert_eq!(asks(&view, cx), Some(question));
        let now = listed(&mac, &phone);
        assert_eq!(now.key_id, Some(phone.face.id()), "nothing was done yet");
        assert_eq!(now.level, AccessLevel::Control);
        do_click(&view, "control-sheet-close", cx);
        assert_eq!(asks(&view, cx), None);
    }
    do_click(&view, forget, cx);
    do_click(&view, "control-sheet-act", cx);
    let now = listed(&mac, &phone);
    assert_eq!(
        (now.key_id, now.code_made, now.level),
        (None, false, AccessLevel::Control)
    );
    assert!(unsaved(&view, cx).is_empty());
}

#[gpui::test]
fn view_only_and_remove_act_at_once_for_a_device_without_a_key(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (phone, laptop) = (mac.paired("iPhone"), mac.paired("MacBook Air"));
    exempt(&mac, &laptop, true);
    let (view, cx) = page(&mac, &home, cx);
    do_click(&view, view_only(&phone), cx);
    until("the level", cx, |_| {
        listed(&mac, &phone).level == AccessLevel::ViewOnly
    });
    assert_eq!(asks(&view, cx), None);
    do_click(&view, named("remove", &laptop), cx);
    until("the removal", cx, |_| access(&mac).devices.len() == 1);
    assert_eq!(asks(&view, cx), None);
}

/// Remote access is off and the host can't read its key. The off that was not saved hides that.
#[gpui::test]
fn view_only_and_remove_ask_where_the_key_can_t_be_read_and_remote_access_is_off(
    cx: &mut TestAppContext,
) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    require(&mac, true);
    mac.ask(ask::set_remote_access(false));
    mac.key_fails.store(true, Ordering::SeqCst);
    mac.restart(|_| {});
    let (view, cx) = page(&mac, &home, cx);
    let name = format!("iPhone {}", short(&phone));
    for off in [false, true] {
        if off {
            do_click(&view, "control-switch-on", cx);
            do_click(&view, "control-sheet-act", cx);
            assert!(shows("control-off-for-now", cx) && !shows("control-remote-first", cx));
        }
        assert_eq!(cell(&view, &phone, cx).text, "Can't be told now");
        do_click(&view, view_only(&phone), cx);
        assert_eq!(
            asks(&view, cx),
            Some(format!("Change {name} to View only?"))
        );
        do_click(&view, "control-sheet-close", cx);
        do_click(&view, named("remove", &phone), cx);
        assert_eq!(asks(&view, cx), Some(format!("Remove {name}?")));
        do_click(&view, "control-sheet-close", cx);
    }
    assert_eq!(mac.count("SELECT count(*) FROM control_keys"), 1);
}

/// M7d: a host that keeps nothing of Face ID reads no key, and has none to tell.
#[gpui::test]
fn with_remote_access_off_and_nothing_kept_there_is_no_key_and_nothing_asks(
    cx: &mut TestAppContext,
) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (phone, second) = (mac.paired("iPhone"), mac.paired("iPad"));
    mac.ask(ask::terminal_set_network("127.0.0.1/32".into(), false));
    mac.ask(ask::set_remote_access(false));
    mac.restart(|_| {});
    let (view, cx) = page(&mac, &home, cx);
    assert!(view.read_with(cx, |view, _| !view.host_key_known()));
    assert!(shows("control-remote-first", cx));
    assert_eq!(cell(&view, &phone, cx).text, "No key");
    do_click(&view, view_only(&phone), cx);
    assert_eq!(asks(&view, cx), None);
    do_click(&view, named("remove", &second), cx);
    assert_eq!(asks(&view, cx), None);
    until("both", cx, |_| {
        let devices = access(&mac).devices;
        devices.len() == 1 && devices[0].level == AccessLevel::ViewOnly
    });
}

/// Settings over a host that answers as one from before Face ID for Control.
fn over_a_host_of_before<'a>(
    mac: &Mac,
    home: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<Settings>, &'a mut VisualTestContext) {
    let (view, cx) = page(mac, home, cx);
    mac.be_before_face_id(true);
    mac.cut();
    until("the connection", cx, |_| {
        mac.bridge.ask_now(ask::remote_access()).is_ok()
    });
    follow("that it knows none of it", &view, cx, |cx| {
        view.read_with(cx, |view, _| {
            view.control.without_face_id == Some(view.bridge.drops())
        })
    });
    (view, cx)
}

/// It has no key to lose.
#[gpui::test]
fn view_only_and_remove_act_at_once_on_a_host_from_before_face_id(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (phone, laptop) = (mac.paired("iPhone"), mac.paired("MacBook Air"));
    let (view, cx) = over_a_host_of_before(&mac, &home, cx);
    assert!(view.read_with(cx, |view, _| view.control.access.is_none()));
    do_click(&view, view_only(&phone), cx);
    assert_eq!(asks(&view, cx), None);
    do_click(&view, named("remove", &laptop), cx);
    assert_eq!(asks(&view, cx), None);
    until("both", cx, |_| {
        let devices = mac.ask(ask::remote_access()).devices;
        devices.len() == 1 && devices[0].level == AccessLevel::ViewOnly
    });
}

/// The host that starts after it may have keys, and has not answered yet.
#[gpui::test]
fn view_only_and_remove_ask_until_the_host_has_answered(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = over_a_host_of_before(&mac, &home, cx);
    mac.be_before_face_id(false);
    let asks_first = |what: &str, view: &Entity<Settings>, cx: &mut VisualTestContext| {
        for remove in [false, true] {
            view.update(cx, |view, cx| match remove {
                true => view.remove(&phone.device.id(), cx),
                false => view.set_level(&phone.device.id(), AccessLevel::ViewOnly, cx),
            });
            assert!(asks(view, cx).is_some(), "{what}");
            view.update(cx, |view, _| view.control.sheet = None);
        }
    };
    mac.cut();
    while mac.bridge.connected() {
        std::thread::sleep(Duration::from_millis(1));
    }
    asks_first("not connected", &view, cx);
    until("the connection", cx, |_| {
        mac.bridge.ask_now(ask::remote_access()).is_ok()
    });
    assert!(view.read_with(cx, |view, _| view.control.access.is_none()));
    asks_first("not answered yet", &view, cx);
    follow("its answer", &view, cx, |cx| {
        view.read_with(cx, |view, _| view.control.access.is_some())
    });
    asks_first("answered", &view, cx);
}

/// Any other failure tells nothing of the device's key.
#[gpui::test]
fn view_only_and_remove_ask_where_the_host_s_answer_is_another_error(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    for error in [
        "Invalid Face ID command",
        "Invalid command: unknown variant `control_disable`",
        "It could not be read: Invalid command: unknown variant `control_access`",
        "Not connected to the host",
    ] {
        assert!(!crate::control_words::is_before_face_id(error), "{error}");
    }
    view.update(cx, |view, cx| {
        view.control.access = None;
        view.ask_control(
            ask::control_disable("none".into()),
            cx,
            |view, result, _| {
                assert!(result.is_err());
                view.control.error = Some("Answered".into());
            },
        );
    });
    until("the error", cx, |cx| error(&view, cx).is_some());
    view.update(cx, |view, cx| view.remove(&phone.device.id(), cx));
    assert!(asks(&view, cx).is_some());
}

/// What a host said is not told of the one that started after it, whatever the page still holds of
/// it: that it has no key, that nothing was kept, or both.
#[gpui::test]
fn what_was_answered_before_a_restart_tells_no_key(cx: &mut TestAppContext) {
    for remote_on in [true, false] {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.paired("iPhone");
        mac.ask(ask::set_remote_access(remote_on));
        mac.restart(|_| {});
        let (view, window) = page(&mac, &home, cx);
        assert_eq!(cell(&view, &phone, window).text, "No key");
        // Between two of the page's ticks.
        mac.restart(|mac| mac.key_fails.store(true, Ordering::SeqCst));
        let held = view.read_with(window, |view, _| {
            view.control.access.is_some() && view.remote.is_some()
        });
        assert!(held && mac.bridge.connected());
        assert_eq!(cell(&view, &phone, window).text, "Can't be told now");
        for remove in [false, true] {
            view.update(window, |view, cx| match remove {
                true => view.remove(&phone.device.id(), cx),
                false => view.set_level(&phone.device.id(), AccessLevel::ViewOnly, cx),
            });
            assert!(
                asks(&view, window).is_some(),
                "remote access on: {remote_on}"
            );
            view.update(window, |view, _| view.control.sheet = None);
        }
        // One of the two answers alone does not tell it either.
        let (access, remote) =
            view.read_with(window, |view, _| (view.control.access_of, view.remote_of));
        let now = mac.bridge.drops();
        for (access_of, remote_of) in [(access, now), (now, remote)] {
            view.update(window, |view, _| {
                (view.control.access_of, view.remote_of) = (access_of, remote_of);
                assert!(view.may_have_control_key(&phone.device.id()));
            });
        }
        view.update(window, |view, _| {
            (view.control.access_of, view.remote_of) = (access, remote);
        });
        // The page asks by itself.
        let text = if remote_on {
            "Can't be told now"
        } else {
            "No key"
        };
        follow("the new host's answers", &view, window, |cx| {
            cell_if_any(&view, &phone, cx).as_deref() == Some(text)
                && view.read_with(cx, |view, _| view.mac().current)
        });
    }
}
fn cell_if_any(
    view: &Entity<Settings>,
    phone: &Phone,
    cx: &mut VisualTestContext,
) -> Option<String> {
    view.read_with(cx, |view, cx| {
        Some(view.cell_of(&phone.device.id(), cx)?.text)
    })
}

/// A connection lost and back between two ticks, to the same host, which sends no resync.
#[gpui::test]
fn the_page_asks_again_after_a_drop_it_did_not_see(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.paired("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    mac.cut();
    until("the connection", cx, |_| {
        mac.bridge.ask_now(ask::control_access()).is_ok()
    });
    assert!(view.read_with(cx, |view, _| !view.control.lost && !view.mac().current));
    follow("its answers", &view, cx, |cx| {
        view.read_with(cx, |view, _| view.mac().current)
    });
    assert_eq!(cell(&view, &phone, cx).text, "No key");
}

/// The new host's remote access can't be read, so the old one's is let go.
#[gpui::test]
fn remote_access_of_before_a_restart_is_let_go_where_it_can_t_be_read(cx: &mut TestAppContext) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    mac.paired("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    mac.stop();
    mac.sql("UPDATE devices SET name = x'ff'");
    mac.serve();
    follow("the new host's error", &view, cx, |cx| {
        view.read_with(cx, |view, _| {
            view.remote.is_none() && view.control.access.is_some()
        })
    });
}

/// Where Terminal's keys and networks can be removed, what became of that is said.
#[gpui::test]
fn with_the_key_unread_what_terminal_s_remove_is_refused_is_said(cx: &mut TestAppContext) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    mac.phone("iPhone");
    mac.key_fails.store(true, Ordering::SeqCst);
    mac.restart(|_| {});
    let (view, cx) = super::unsaved::over_the_window(&mac, &home, cx);
    assert!(shows("control-key-unread", cx) && !shows("terminal-error", cx));
    fail(&mac, "DELETE", "terminal_keys");
    let found = mac.ask(ask::terminal_access()).not_allowed;
    let key = found.iter().find(|found| found.network.is_none()).unwrap();
    let remove: &'static str = format!("remove-not-allowed-{}", key.id).leak();
    await_shown(remove, cx);
    click(remove, cx);
    await_shown("terminal-error", cx);
    // What was taken away and may count again is said there too.
    let refused = mac
        .bridge
        .ask_now(ask::terminal_disable(key.device_id.clone().unwrap()));
    assert!(refused.is_err());
    follow("the note", &view, cx, |cx| {
        shows("terminal-not-saved-0", cx)
    });
}

/// What can't be told now may be a key.
#[gpui::test]
fn view_only_and_remove_ask_where_it_is_not_known_whether_there_is_a_key(cx: &mut TestAppContext) {
    for unknown in ["access", "device", "setting", "key"] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.paired("iPhone");
        let (view, window) = page(&mac, &home, cx);
        let id = phone.device.id();
        for remove in [false, true] {
            view.update(window, |view, cx| {
                let form = &mut view.control;
                let mut access = access(&mac);
                match unknown {
                    "device" => access.devices.clear(),
                    "setting" => access.switch_problem = Some(ControlSwitchProblem::Unreadable),
                    "key" => view.remote.as_mut().unwrap().host_id.clear(),
                    _ => {}
                }
                form.access = (unknown != "access").then_some(access);
                match remove {
                    true => view.remove(&id, cx),
                    false => view.set_level(&id, AccessLevel::ViewOnly, cx),
                }
            });
            let question = match remove {
                true => format!("Remove iPhone {}?", short(&phone)),
                false => format!("Change iPhone {} to View only?", short(&phone)),
            };
            assert_eq!(asks(&view, window), Some(question), "{unknown}");
            view.update(window, |view, _| view.control.sheet = None);
        }
        window.run_until_parked();
        assert_eq!(listed(&mac, &phone).level, AccessLevel::Control);
    }
}

#[gpui::test]
fn view_only_and_remove_after_their_question_do_what_they_say(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    do_click(&view, view_only(&phone), cx);
    do_click(&view, "control-sheet-act", cx);
    let now = listed(&mac, &phone);
    assert_eq!((now.level, now.key_id), (AccessLevel::ViewOnly, None));
    assert_eq!(cell(&view, &phone, cx).text, "View only");
    let second = ready(&mac, "Work iPhone");
    view.update(cx, |view, cx| view.ask_remote(ask::remote_access(), cx));
    until("its row", cx, |cx| shows(named("remove", &second), cx));
    look(&mac, &view, cx);
    do_click(&view, named("remove", &second), cx);
    do_click(&view, "control-sheet-act", cx);
    assert_eq!(access(&mac).devices.len(), 1);
    assert!(unsaved(&view, cx).is_empty());
}

#[gpui::test]
fn not_required_asks_first_and_says_when_it_was_not_saved(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    fail(&mac, "INSERT", "control_exempt");
    let not_required = named("control-exempt", &phone);
    do_click(&view, not_required, cx);
    assert_eq!(
        asks(&view, cx),
        Some(format!("Set iPhone {} to Not required?", short(&phone)))
    );
    assert_eq!(listed(&mac, &phone).standing, ControlStanding::FaceId);
    do_click(&view, "control-sheet-act", cx);
    let said = Some("Nothing was changed. It could not be saved.".to_owned());
    assert_eq!(error(&view, cx), said);
    assert!(shows("control-error", cx));
    mend(&mac, "INSERT", "control_exempt");
    do_click(&view, not_required, cx);
    do_click(&view, "control-sheet-act", cx);
    assert_eq!(error(&view, cx), None);
    let now = listed(&mac, &phone);
    assert_eq!(now.standing, ControlStanding::NotRequired);
    assert_eq!(
        (now.key_id, now.code_made),
        (Some(phone.face.id()), true),
        "both stay"
    );
}

#[gpui::test]
fn what_this_mac_did_not_allow_is_listed_whatever_the_switch_and_removed(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.paired("iPhone");
    let stranger = "5be10f37".repeat(8);
    for id in [phone.device.id(), stranger] {
        mac.sql(&format!(
            "INSERT INTO control_keys (device_id, public_key) VALUES ('{id}', x'04')"
        ));
    }
    mac.ask(ask::set_remote_access(false));
    let (view, cx) = page(&mac, &home, cx);
    assert!(shows("control-not-allowed", cx));
    let found = access(&mac).not_allowed;
    assert_eq!(found.len(), 2);
    for found in found {
        let remove = format!("control-remove-not-allowed-{}", found.id).leak();
        do_click(&view, remove, cx);
        until("it to go", cx, |cx| !shows(remove, cx));
    }
    assert!(!shows("control-not-allowed", cx));
    assert_eq!(error(&view, cx), None);
}

#[gpui::test]
fn how_many_more_are_not_listed_is_said(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    for at in 0..53 {
        mac.sql(&format!(
            "INSERT INTO control_keys (device_id, public_key) VALUES ('{at:064x}', x'04')"
        ));
    }
    let (_, cx) = page(&mac, &home, cx);
    assert!(shows("control-not-allowed-more", cx));
    assert_eq!(access(&mac).not_allowed_more, 3);
}

#[gpui::test]
fn the_device_asked_about_is_removed_from_its_card_at_once_without_a_key(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.paired("iPhone");
    phone.offer_control(&mac);
    let (view, cx) = page(&mac, &home, cx);
    mac.settle();
    follow("the question", &view, cx, |cx| shows("control-request", cx));
    do_click(&view, named("control-remove", &phone), cx);
    assert_eq!(asks(&view, cx), None);
    assert!(access(&mac).devices.is_empty());
}
