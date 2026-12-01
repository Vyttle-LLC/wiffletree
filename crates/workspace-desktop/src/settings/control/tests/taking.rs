//! Taking away: what asks first, and what is said of what was not saved.
use super::*;

/// What the sheet asks, without its Heading's marks.
fn asks(view: &Entity<Settings>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |view, _| match &view.control.sheet {
        Some(Sheet::Take(take, device)) => {
            Some(crate::control_words::question(*take, device).asks.text().0)
        }
        _ => None,
    })
}
/// The main window over `mac` with Settings open, whose Inbox the page reads.
pub(super) fn over_the_window<'a>(
    mac: &Mac,
    home: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<Settings>, &'a mut VisualTestContext) {
    let (_, cx) = crate::terminal_access::tests::main_window(mac, home.path(), cx);
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(6000.)));
    cx.update(|_, cx| Settings::open_at_face_id(cx));
    until("Settings", cx, |cx| {
        cx.update(|_, cx| {
            Settings::shown(cx).is_some_and(|view| view.read(cx).control.access.is_some())
        })
    });
    let view = cx.update(|_, cx| Settings::shown(cx)).unwrap();
    (view, cx)
}

#[gpui::test]
fn forget_view_only_and_remove_ask_first_for_a_device_with_a_key(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let name = format!("iPhone {}", short(&phone));
    let (forget, remove) = (named("control-forget", &phone), named("remove", &phone));
    let view_only: &'static str = format!("level-{}-ViewOnly", phone.device.id()).leak();
    for (selector, question) in [
        (forget, format!("Forget the Face ID key of {name}?")),
        (view_only, format!("Change {name} to View only?")),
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
    let view_only: &'static str = format!("level-{}-ViewOnly", phone.device.id()).leak();
    do_click(&view, view_only, cx);
    until("the level", cx, |_| {
        listed(&mac, &phone).level == AccessLevel::ViewOnly
    });
    assert_eq!(asks(&view, cx), None);
    do_click(&view, named("remove", &laptop), cx);
    until("the removal", cx, |_| access(&mac).devices.len() == 1);
    assert_eq!(asks(&view, cx), None);
}

#[gpui::test]
fn view_only_and_remove_after_their_question_do_what_they_say(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let view_only: &'static str = format!("level-{}-ViewOnly", phone.device.id()).leak();
    do_click(&view, view_only, cx);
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
fn forgetting_that_was_not_saved_is_said_in_this_page_s_words_and_offers_nothing_that_gives(
    cx: &mut TestAppContext,
) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = over_the_window(&mac, &home, cx);
    fail(&mac, "DELETE", "control_keys");
    let forget = |view: &Entity<Settings>, cx: &mut VisualTestContext| {
        let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
        view.update(cx, |view, cx| view.forget_control(device, cx));
        settled(view, cx);
    };
    forget(&view, cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::Forget]);
    assert!(shows(named("control-unsaved", &phone), cx));
    // The host's own words are not true of it while the switch is off, and are not shown.
    assert_eq!(error(&view, cx), None);
    assert_eq!(
        view.read_with(cx, |view, _| view.remote_error.clone()),
        None
    );
    let row = cell(&view, &phone, cx);
    assert_eq!((row.text.as_str(), acts(&row)), ("No key", vec![]));
    // The same device is not offered as one to set up.
    assert!(!shows(named("control-first", &phone), cx));
    do_click(&view, named("control-again", &phone), cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::Forget]);
    // It is saved later by the host itself, whose note says so and then goes.
    follow("the note", &view, cx, |cx| {
        view.read_with(cx, |view, _| {
            view.control.unsaved.iter().any(|unsaved| unsaved.noted)
        })
    });
    mend(&mac, "DELETE", "control_keys");
    follow("it to be saved", &view, cx, |cx| {
        mac.settle();
        mac.ask(ask::control_access());
        unsaved(&view, cx).is_empty()
    });
    assert_eq!(mac.count("SELECT count(*) FROM control_keys"), 0);
}

#[gpui::test]
fn again_saves_what_was_not_saved_and_its_remove_asks_nothing_then(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    fail(&mac, "DELETE", "control_keys");
    do_click(&view, named("control-forget", &phone), cx);
    do_click(&view, "control-sheet-act", cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::Forget]);
    mend(&mac, "DELETE", "control_keys");
    do_click(&view, named("control-again", &phone), cx);
    assert!(unsaved(&view, cx).is_empty());
    assert_eq!(mac.count("SELECT count(*) FROM control_keys"), 0);
    let row = cell(&view, &phone, cx);
    assert_eq!(acts(&row), [Act::SetUp], "it is refused no more");
}

/// Which of the two it is, is told from the list read afterwards.
#[gpui::test]
fn view_only_that_was_not_saved_says_whether_the_level_or_the_key_was_kept(
    cx: &mut TestAppContext,
) {
    for (write, table, what) in [
        ("UPDATE", "devices", Unsaved::ViewOnly),
        ("DELETE", "control_keys", Unsaved::KeyKept),
    ] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = ready(&mac, "iPhone");
        let (view, window) = page(&mac, &home, cx);
        fail(&mac, write, table);
        let view_only: &'static str = format!("level-{}-ViewOnly", phone.device.id()).leak();
        do_click(&view, view_only, window);
        do_click(&view, "control-sheet-act", window);
        assert_eq!(unsaved(&view, window), [what]);
        assert_eq!(
            view.read_with(window, |view, _| view.remote_error.clone()),
            None
        );
        do_click(&view, named("control-again", &phone), window);
        assert_eq!(unsaved(&view, window), [what]);
        mend(&mac, write, table);
        do_click(&view, named("control-again", &phone), window);
        assert!(unsaved(&view, window).is_empty());
        assert_eq!(listed(&mac, &phone).level, AccessLevel::ViewOnly);
        assert_eq!(mac.count("SELECT count(*) FROM control_keys"), 0);
    }
}

/// Closes Settings and opens it again, as a person who goes to the Inbox and back does.
fn reopen(cx: &mut VisualTestContext) -> Entity<Settings> {
    use gpui_component::WindowExt as _;
    cx.update(|window, cx| window.close_all_dialogs(cx));
    until("Settings to close", cx, |cx| {
        cx.executor().advance_clock(Duration::from_millis(250));
        draw(cx);
        cx.update(|_, cx| Settings::shown(cx).is_none())
    });
    cx.update(|_, cx| Settings::open_at_face_id(cx));
    until("Settings", cx, |cx| {
        cx.update(|_, cx| {
            Settings::shown(cx).is_some_and(|view| view.read(cx).control.access.is_some())
        })
    });
    draw(cx);
    cx.update(|_, cx| Settings::shown(cx)).unwrap()
}
fn forget_what_the_app_kept(cx: &mut VisualTestContext) {
    cx.update(|_, cx| cx.set_global(super::super::Kept::default()));
}

#[gpui::test]
fn what_was_not_saved_is_there_when_settings_is_opened_again(cx: &mut TestAppContext) {
    for what in [Unsaved::Forget, Unsaved::Exemption { had_key: true }] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = ready(&mac, "iPhone");
        let table = match what {
            Unsaved::Forget => "control_keys",
            _ => "control_exempt",
        };
        exempt(&mac, &phone, what != Unsaved::Forget);
        let (view, window) = over_the_window(&mac, &home, cx);
        fail(&mac, "DELETE", table);
        let device = view.read_with(window, |view, _| view.control.named(&phone.device.id()));
        view.update(window, |view, cx| match what {
            Unsaved::Forget => view.forget_control(device, cx),
            _ => view.require_again(device, cx),
        });
        until("the card", window, |cx| unsaved(&view, cx) == [what]);
        drop(view);
        let view = reopen(window);
        assert_eq!(unsaved(&view, window), [what]);
        assert!(shows(named("control-unsaved", &phone), window));
        assert_eq!(acts(&cell(&view, &phone, window)), []);
        assert!(!shows(named("control-first", &phone), window));
        mend(&mac, "DELETE", table);
        do_click(&view, named("control-again", &phone), window);
        assert!(unsaved(&view, window).is_empty());
        window.update(|window, cx| {
            use gpui_component::WindowExt as _;
            window.close_all_dialogs(cx)
        });
    }
}

/// As after the app alone was started again: only the Inbox's note is there to tell of it.
#[gpui::test]
fn with_only_the_note_the_page_offers_to_do_it_again_and_nothing_that_gives(
    cx: &mut TestAppContext,
) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    exempt(&mac, &phone, true);
    let (view, cx) = over_the_window(&mac, &home, cx);
    fail(&mac, "DELETE", "control_exempt");
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    view.update(cx, |view, cx| view.require_again(device, cx));
    follow("the note", &view, cx, |cx| {
        view.read_with(cx, |view, _| view.control.unsaved.iter().any(|u| u.noted))
    });
    view.update(cx, |view, _| view.control.unsaved.clear());
    drop(view);
    forget_what_the_app_kept(cx);
    let view = reopen(cx);
    follow("the card", &view, cx, |cx| {
        shows(named("control-noted", &phone), cx)
    });
    assert_eq!(acts(&cell(&view, &phone, cx)), []);
    assert!(!shows(named("control-first", &phone), cx));
    assert!(shows(named("control-remove", &phone), cx));
    // Forgetting asks, as its key may be meant to stay.
    do_click(&view, named("control-forget-noted", &phone), cx);
    assert!(asks(&view, cx).is_some_and(|asks| asks.starts_with("Forget the Face ID key")));
    do_click(&view, "control-sheet-close", cx);
    // Again, and it fails: the page knows now what it was.
    do_click(&view, named("control-require-noted", &phone), cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::Exemption { had_key: false }]);
    mend(&mac, "DELETE", "control_exempt");
    do_click(&view, named("control-again", &phone), cx);
    follow("it to be saved", &view, cx, |cx| {
        !shows(named("control-noted", &phone), cx)
    });
    let now = listed(&mac, &phone);
    assert_eq!(
        (now.standing, now.code_made),
        (ControlStanding::FaceId, true)
    );
    // A note from before a restart tells of nothing that is denied now.
    fail(&mac, "DELETE", "control_keys");
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    view.update(cx, |view, cx| view.forget_control(device, cx));
    follow("the note", &view, cx, |cx| {
        view.read_with(cx, |view, _| view.control.unsaved.iter().any(|u| u.noted))
    });
    mac.restart(|_| {});
    follow("the host", &view, cx, |cx| {
        unsaved(&view, cx).is_empty() && view.read_with(cx, |view, _| view.control.access.is_some())
    });
    for _ in 0..10 {
        tick(&view, cx);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!shows(named("control-noted", &phone), cx));
    assert!(cell(&view, &phone, cx).text.starts_with("Key "));
}

/// The store takes no note either, and then both at once, so that the page never sees a note.
#[gpui::test]
fn the_card_goes_once_it_is_saved_though_no_note_was_ever_there(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = over_the_window(&mac, &home, cx);
    let lock = mac.lock_store();
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    view.update(cx, |view, cx| view.forget_control(device, cx));
    until("the card", cx, |cx| unsaved(&view, cx) == [Unsaved::Forget]);
    for _ in 0..5 {
        tick(&view, cx);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(unsaved(&view, cx), [Unsaved::Forget], "it is not saved");
    drop(lock);
    follow("the card to go", &view, cx, |cx| {
        std::thread::sleep(Duration::from_millis(20));
        unsaved(&view, cx).is_empty() && !shows(named("control-noted", &phone), cx)
    });
    assert_eq!(mac.count("SELECT count(*) FROM control_keys"), 0);
}

/// Both keys were kept: what is said is of the one for Control.
#[gpui::test]
fn view_only_that_kept_both_keys_is_said_in_the_page_s_words(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.phone("iPhone").with_control_key(&mac);
    let (view, cx) = page(&mac, &home, cx);
    fail(&mac, "DELETE", "terminal_keys");
    fail(&mac, "DELETE", "control_keys");
    let view_only: &'static str = format!("level-{}-ViewOnly", phone.device.id()).leak();
    do_click(&view, view_only, cx);
    do_click(&view, "control-sheet-act", cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::KeyKept]);
}

/// Only Terminal's key was kept, so the page says nothing of the Face ID key for Control.
#[gpui::test]
fn view_only_that_kept_only_terminal_s_key_is_said_in_the_host_s_words(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.phone("iPhone");
    let mut second = Phone::with_control_key(phone, &mac);
    second.drop_line(&mac);
    let (view, cx) = page(&mac, &home, cx);
    fail(&mac, "DELETE", "terminal_keys");
    let view_only: &'static str = format!("level-{}-ViewOnly", second.device.id()).leak();
    do_click(&view, view_only, cx);
    do_click(&view, "control-sheet-act", cx);
    assert!(unsaved(&view, cx).is_empty());
    let said = view.read_with(cx, |view, _| view.remote_error.clone());
    assert!(
        said.as_ref()
            .is_some_and(|said| said.starts_with(ACCESS_NOT_SAVED)),
        "{said:?}"
    );
    assert_eq!(mac.count("SELECT count(*) FROM control_keys"), 0);
}

#[gpui::test]
fn a_removal_that_was_not_saved_says_so_and_again_removes(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    fail(&mac, "DELETE", "devices");
    do_click(&view, named("remove", &phone), cx);
    do_click(&view, "control-sheet-act", cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::Remove]);
    mend(&mac, "DELETE", "devices");
    do_click(&view, named("control-again", &phone), cx);
    assert!(unsaved(&view, cx).is_empty() && access(&mac).devices.is_empty());
}

#[gpui::test]
fn ending_not_required_asks_nothing_and_says_what_was_not_saved(cx: &mut TestAppContext) {
    for had_key in [true, false] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = match had_key {
            true => ready(&mac, "iPhone"),
            false => mac.paired("iPhone"),
        };
        exempt(&mac, &phone, true);
        let (view, window) = page(&mac, &home, cx);
        fail(&mac, "DELETE", "control_exempt");
        do_click(&view, named("control-require", &phone), window);
        assert_eq!(asks(&view, window), None);
        let what = Unsaved::Exemption { had_key };
        assert_eq!(unsaved(&view, window), [what]);
        assert_eq!(
            listed(&mac, &phone).standing,
            ControlStanding::NoKey,
            "denied"
        );
        do_click(&view, named("control-again", &phone), window);
        assert_eq!(unsaved(&view, window), [what], "told of as the first was");
        mend(&mac, "DELETE", "control_exempt");
        do_click(&view, named("control-again", &phone), window);
        assert!(unsaved(&view, window).is_empty());
        assert_eq!(listed(&mac, &phone).key_id.is_some(), had_key);
    }
}

#[gpui::test]
fn a_restart_takes_what_was_not_saved_off_the_page(cx: &mut TestAppContext) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    fail(&mac, "DELETE", "control_keys");
    do_click(&view, named("control-forget", &phone), cx);
    do_click(&view, "control-sheet-act", cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::Forget]);
    mac.restart(|_| {});
    follow("the page to hear of it", &view, cx, |cx| {
        unsaved(&view, cx).is_empty() && view.read_with(cx, |view, _| view.control.access.is_some())
    });
    let row = cell(&view, &phone, cx);
    assert!(
        row.text.starts_with("Key "),
        "what is stored counts again: {row:?}"
    );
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
