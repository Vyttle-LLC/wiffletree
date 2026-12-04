//! What was taken away and not saved: the page draws what the host says it denies, however it got
//! to be open, and nothing else tells it.
use super::taking::asks;
use super::*;
use crate::{HostChoice, control_words::Named};
use gpui_component::WindowExt as _;

/// Waits until Settings is open over the main window and holds an answer of the host's.
fn opened(cx: &mut VisualTestContext) -> Entity<Settings> {
    cx.update(|_, cx| Settings::open_at_face_id(cx));
    until("Settings", cx, |cx| {
        cx.update(|_, cx| {
            Settings::shown(cx).is_some_and(|view| view.read(cx).control.access.is_some())
        })
    });
    draw(cx);
    cx.update(|_, cx| Settings::shown(cx)).unwrap()
}
pub(super) fn over_the_window<'a>(
    mac: &Mac,
    home: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<Settings>, &'a mut VisualTestContext) {
    let (_, cx) = crate::terminal_access::tests::main_window(mac, home.path(), cx);
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(6000.)));
    (opened(cx), cx)
}
/// Closes Settings and opens it anew, as a person who goes to the Inbox and back does.
fn reopened(view: Entity<Settings>, cx: &mut VisualTestContext) -> Entity<Settings> {
    drop(view);
    cx.update(|window, cx| window.close_all_dialogs(cx));
    until("Settings to close", cx, |cx| {
        cx.executor().advance_clock(Duration::from_millis(250));
        draw(cx);
        cx.update(|_, cx| Settings::shown(cx).is_none())
    });
    opened(cx)
}

/// One way a change is not saved, and the cards it makes.
struct Case {
    /// The writes that fail.
    fails: &'static [(&'static str, &'static str)],
    exempt: bool,
    act: fn(&mut Settings, Named, &mut gpui::Context<Settings>),
    cards: &'static [Unsaved],
}
const KEY: (&str, &str) = ("DELETE", "control_keys");
const EXEMPTION: (&str, &str) = ("DELETE", "control_exempt");
const LEVEL: (&str, &str) = ("UPDATE", "devices");
const ROW: (&str, &str) = ("DELETE", "devices");

fn dismiss_every_note(mac: &Mac) {
    for note in mac.ask(ask::snapshot()).workspace_notes {
        let dismissed = match note {
            WorkspaceNote::Control(note) => Command::ControlDismissNote { note_id: note.id },
            WorkspaceNote::Terminal(note) => Command::TerminalDismissNote { note_id: note.id },
            _ => continue,
        };
        let answer = mac.bridge.request(dismissed).unwrap();
        answer.recv_blocking().unwrap().unwrap();
    }
}

/// Has the change fail, and looks at the page by each path by which it can come to be open.
fn by_every_path(case: &Case, cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    exempt(&mac, &phone, case.exempt);
    require_with_another(&mac);
    let (view, cx) = over_the_window(&mac, &home, cx);
    for (write, table) in case.fails {
        fail(&mac, write, table);
    }
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    view.update(cx, |view, cx| (case.act)(view, device, cx));
    let drawn = |what: &str, view: &Entity<Settings>, cx: &mut VisualTestContext| {
        follow(what, view, cx, |cx| unsaved(view, cx) == case.cards);
        // What the click says comes with its own answer.
        settled(view, cx);
        assert!(shows(named("control-unsaved", &phone), cx), "{what}");
        // Nothing that gives is offered for it.
        assert_eq!(acts(&cell(view, &phone, cx)), [], "{what}");
        for given in [
            "control-first",
            "control-set-up",
            "control-exempt",
            "control-code",
        ] {
            assert!(!shows(named(given, &phone), cx), "{what}: {given}");
        }
        // The host's own words would not be true of it.
        assert_eq!(error(view, cx), None, "{what}");
        let remote = view.read_with(cx, |view, _| view.remote_error.clone());
        assert_eq!(remote, None, "{what}");
    };
    drawn("its own click", &view, cx);
    let view = reopened(view, cx);
    drawn("opened anew", &view, cx);
    dismiss_every_note(&mac);
    drawn("its note dismissed", &view, cx);
    let view = reopened(view, cx);
    drawn("opened anew after that", &view, cx);
    for choice in [HostChoice::Remote("away".into()), HostChoice::ThisMac] {
        let this = choice == HostChoice::ThisMac;
        cx.update(|window, cx| crate::select_host(choice, window, cx));
        until("the other Mac", cx, |cx| {
            draw(cx);
            this || !shows(named("control-unsaved", &phone), cx)
        });
    }
    until("this Mac", cx, |cx| {
        view.read_with(cx, |view, _| view.control.access.is_some())
    });
    drawn("another Mac and back", &view, cx);
    // The connection drops and comes back, the host as it was: as after the app restarted too,
    // which has nothing of its own to tell by.
    mac.cut();
    until("the connection", cx, |cx| {
        tick(&view, cx);
        mac.bridge.ask_now(ask::control_access()).is_ok()
    });
    drawn("the connection lost and back", &view, cx);
    // Saved by the host's own try.
    for (write, table) in case.fails {
        mend(&mac, write, table);
    }
    follow("the host to save it", &view, cx, |cx| {
        unsaved(&view, cx).is_empty()
    });
    assert!(!shows(named("control-unsaved", &phone), cx));
}
/// Has the switch on, by another device that has what it takes.
fn require_with_another(mac: &Mac) {
    ready(mac, "Work iPhone");
    require(mac, true);
}

/// Has the change fail, and then the host restart, or Again save it.
fn until_again_or_a_restart(case: &Case, cx: &mut TestAppContext) {
    for restarts in [true, false] {
        let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = ready(&mac, "iPhone");
        exempt(&mac, &phone, case.exempt);
        let (view, window) = page(&mac, &home, cx);
        for (write, table) in case.fails {
            fail(&mac, write, table);
        }
        let device = view.read_with(window, |view, _| view.control.named(&phone.device.id()));
        view.update(window, |view, cx| (case.act)(view, device, cx));
        follow("the cards", &view, window, |cx| {
            unsaved(&view, cx) == case.cards
        });
        settled(&view, window);
        // Not with the host's words, which are not true of it, though the switch is off.
        assert!(!required(&mac));
        assert_eq!(error(&view, window), None);
        let remote = view.read_with(window, |view, _| view.remote_error.clone());
        assert_eq!(remote, None);
        if restarts {
            mac.restart(|_| {});
            follow("the host", &view, window, |cx| {
                unsaved(&view, cx).is_empty()
                    && view.read_with(cx, |view, _| view.control.access.is_some())
            });
            continue;
        }
        for card in case.cards {
            let again = named(card.name(), &phone);
            do_click(&view, again, window);
            assert_eq!(unsaved(&view, window), case.cards, "it failed again");
        }
        for (write, table) in case.fails {
            mend(&mac, write, table);
        }
        for card in case.cards {
            let again = named(card.name(), &phone);
            assert_eq!(asks(&view, window), None, "Again asks nothing");
            do_click(&view, again, window);
        }
        assert!(unsaved(&view, window).is_empty());
        assert!(
            access(&mac)
                .devices
                .iter()
                .all(|device| device.not_saved.is_empty())
        );
    }
}

fn forget(view: &mut Settings, device: Named, cx: &mut gpui::Context<Settings>) {
    view.forget_control(device, cx)
}
fn end_exemption(view: &mut Settings, device: Named, cx: &mut gpui::Context<Settings>) {
    view.require_again(device, cx)
}
fn lower(view: &mut Settings, device: Named, cx: &mut gpui::Context<Settings>) {
    view.lower_device(device, cx)
}
fn remove(view: &mut Settings, device: Named, cx: &mut gpui::Context<Settings>) {
    view.remove_device(device, cx)
}
const FORGET: Case = Case {
    fails: &[KEY],
    exempt: false,
    act: forget,
    cards: &[Unsaved::Forget],
};
const END: Case = Case {
    fails: &[EXEMPTION],
    exempt: true,
    act: end_exemption,
    cards: &[Unsaved::Exemption],
};
const LOWER: Case = Case {
    fails: &[LEVEL],
    exempt: false,
    act: lower,
    cards: &[Unsaved::ViewOnly {
        key: false,
        exemption: false,
    }],
};
const LOWER_ALL: Case = Case {
    fails: &[KEY, EXEMPTION, LEVEL],
    exempt: true,
    act: lower,
    cards: &[Unsaved::ViewOnly {
        key: true,
        exemption: true,
    }],
};
const KEY_KEPT: Case = Case {
    fails: &[KEY],
    exempt: true,
    act: lower,
    cards: &[Unsaved::Kept {
        key: true,
        exemption: false,
    }],
};
const EXEMPTION_KEPT: Case = Case {
    fails: &[EXEMPTION],
    exempt: true,
    act: lower,
    cards: &[Unsaved::Kept {
        key: false,
        exemption: true,
    }],
};
const BOTH_KEPT: Case = Case {
    fails: &[KEY, EXEMPTION],
    exempt: true,
    act: lower,
    cards: &[Unsaved::Kept {
        key: true,
        exemption: true,
    }],
};
const REMOVE: Case = Case {
    fails: &[ROW],
    exempt: false,
    act: remove,
    cards: &[Unsaved::Remove { exemption: false }],
};
const REMOVE_ALL: Case = Case {
    fails: &[KEY, EXEMPTION, ROW],
    exempt: true,
    act: remove,
    cards: &[Unsaved::Remove { exemption: true }],
};

#[gpui::test]
fn forgetting_is_said_by_every_path(cx: &mut TestAppContext) {
    by_every_path(&FORGET, cx);
}
#[gpui::test]
fn an_ended_exemption_is_said_by_every_path(cx: &mut TestAppContext) {
    by_every_path(&END, cx);
}
#[gpui::test]
fn view_only_is_said_by_every_path(cx: &mut TestAppContext) {
    by_every_path(&LOWER, cx);
}
#[gpui::test]
fn view_only_with_a_kept_key_is_said_by_every_path(cx: &mut TestAppContext) {
    by_every_path(&KEY_KEPT, cx);
}
#[gpui::test]
fn view_only_with_a_kept_exemption_is_said_by_every_path(cx: &mut TestAppContext) {
    by_every_path(&EXEMPTION_KEPT, cx);
}
#[gpui::test]
fn a_removal_is_said_by_every_path(cx: &mut TestAppContext) {
    by_every_path(&REMOVE, cx);
}
#[gpui::test]
fn forgetting_goes_with_again_or_a_restart(cx: &mut TestAppContext) {
    until_again_or_a_restart(&FORGET, cx);
}
#[gpui::test]
fn an_ended_exemption_goes_with_again_or_a_restart(cx: &mut TestAppContext) {
    until_again_or_a_restart(&END, cx);
}
#[gpui::test]
fn view_only_goes_with_again_or_a_restart(cx: &mut TestAppContext) {
    until_again_or_a_restart(&LOWER, cx);
}
#[gpui::test]
fn view_only_of_which_nothing_was_saved_goes_with_again_or_a_restart(cx: &mut TestAppContext) {
    until_again_or_a_restart(&LOWER_ALL, cx);
}
#[gpui::test]
fn a_kept_key_goes_with_again_or_a_restart(cx: &mut TestAppContext) {
    until_again_or_a_restart(&KEY_KEPT, cx);
}
#[gpui::test]
fn a_kept_exemption_goes_with_again_or_a_restart(cx: &mut TestAppContext) {
    until_again_or_a_restart(&EXEMPTION_KEPT, cx);
}
#[gpui::test]
fn both_kept_go_with_again_or_a_restart(cx: &mut TestAppContext) {
    until_again_or_a_restart(&BOTH_KEPT, cx);
}
#[gpui::test]
fn a_removal_goes_with_again_or_a_restart(cx: &mut TestAppContext) {
    until_again_or_a_restart(&REMOVE, cx);
}
#[gpui::test]
fn a_removal_of_which_nothing_was_saved_goes_with_again_or_a_restart(cx: &mut TestAppContext) {
    until_again_or_a_restart(&REMOVE_ALL, cx);
}

/// Both were taken, each by itself: each has its card, and Again is for what its card says.
#[gpui::test]
fn a_forgotten_key_and_an_ended_exemption_have_a_card_each(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    exempt(&mac, &phone, true);
    let (view, cx) = page(&mac, &home, cx);
    fail(&mac, "DELETE", "control_keys");
    fail(&mac, "DELETE", "control_exempt");
    do_click(&view, named("control-forget", &phone), cx);
    do_click(&view, "control-sheet-act", cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::Forget]);
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    view.update(cx, |view, cx| view.require_again(device, cx));
    follow("both", &view, cx, |cx| {
        unsaved(&view, cx) == [Unsaved::Forget, Unsaved::Exemption]
    });
    mend(&mac, "DELETE", "control_keys");
    do_click(&view, named(Unsaved::Forget.name(), &phone), cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::Exemption]);
    assert_eq!(mac.count("SELECT count(*) FROM control_keys"), 0);
    assert_eq!(mac.count("SELECT count(*) FROM control_exempt"), 1);
}

#[gpui::test]
fn a_device_that_is_gone_has_its_card_and_no_row(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    fail(&mac, "DELETE", "control_keys");
    let refused = mac.bridge.ask_now(ask::control_disable(phone.device.id()));
    assert_eq!(refused, Err(ACCESS_NOT_SAVED.into()));
    mac.sql("DELETE FROM devices");
    let (view, cx) = page(&mac, &home, cx);
    assert_eq!(unsaved(&view, cx), [Unsaved::Forget]);
    assert!(shows(named("control-unsaved", &phone), cx));
    assert!(!shows(named("remove", &phone), cx), "it has no row");
    mend(&mac, "DELETE", "control_keys");
    do_click(&view, named(Unsaved::Forget.name(), &phone), cx);
    assert!(unsaved(&view, cx).is_empty());
}

/// Only Terminal's key was kept, so nothing is said of Control's, and the host says what it is.
#[gpui::test]
fn view_only_that_kept_only_terminal_s_key_is_said_in_the_host_s_words(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.phone("iPhone").with_control_key(&mac);
    let (view, cx) = page(&mac, &home, cx);
    fail(&mac, "DELETE", "terminal_keys");
    do_click(&view, view_only(&phone), cx);
    do_click(&view, "control-sheet-act", cx);
    assert!(unsaved(&view, cx).is_empty());
    let said = view.read_with(cx, |view, _| view.remote_error.clone());
    let said = said.expect("the host's words");
    assert!(said.starts_with(ACCESS_NOT_SAVED), "{said}");
    assert_eq!(mac.count("SELECT count(*) FROM control_keys"), 0);
}

/// A host from before it tells what it denies: the page says what its click was answered, and no
/// more.
#[gpui::test]
fn an_older_host_s_answer_is_said_in_its_own_words(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    assert!(unsaved(&view, cx).is_empty());
    view.update(cx, |view, _| {
        view.said_of_taking(&phone.device.id(), Some(ACCESS_NOT_SAVED.into()))
    });
    let said = error(&view, cx);
    assert_eq!(said, Some(format!("{ACCESS_NOT_SAVED}.")));
}

/// A device that is denied something has no choice to make when the switch is turned on.
#[gpui::test]
fn a_denied_device_is_not_offered_not_required_with_the_switch(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    ready(&mac, "Work iPhone");
    let laptop = mac.paired("MacBook Air");
    fail(&mac, "DELETE", "control_keys");
    let refused = mac.bridge.ask_now(ask::control_disable(phone.device.id()));
    assert!(refused.is_err());
    let (view, cx) = page(&mac, &home, cx);
    do_click(&view, "control-switch-off", cx);
    assert!(shows(named("control-exempts", &laptop), cx));
    assert!(!shows(named("control-exempts", &phone), cx));
}
