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
