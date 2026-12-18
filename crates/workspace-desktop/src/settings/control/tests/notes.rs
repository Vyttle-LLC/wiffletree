//! The Inbox's notes about Face ID for Control: each is drawn with Dismiss, so that nothing is
//! counted that has no card.
use super::*;
use crate::{HostWindow, Panel};

/// The main window with its Inbox open, on a Mac with a project.
fn inbox<'a>(
    mac: &Mac,
    home: &tempfile::TempDir,
    cx: &'a mut TestAppContext,
) -> (Entity<HostWindow>, &'a mut VisualTestContext) {
    let (shell, cx) = crate::terminal_access::tests::main_window(mac, home.path(), cx);
    cx.simulate_resize(gpui::size(gpui::px(1600.), gpui::px(4000.)));
    until("the conversation", cx, |cx| {
        cx.update(|_, cx| {
            shell
                .read(cx)
                .workspace
                .read(cx)
                .shared
                .selected_session()
                .is_some()
        })
    });
    let workspace = cx.update(|_, cx| shell.read(cx).workspace.clone());
    cx.update(|window, cx| {
        let show = crate::Intent::ShowPanel(Panel::Attention);
        workspace.update(cx, |view, cx| view.handle(&show, window, cx))
    });
    draw(cx);
    (shell, cx)
}
fn with_a_project() -> Mac {
    Mac::start_with(|host| {
        let project = host.create_project("Tide alerts").unwrap();
        host.set_live(&project.id, false).unwrap();
    })
}
/// Puts a note in the store, as the host does.
fn put(mac: &Mac, kind: &str) {
    mac.sql(&format!(
        "INSERT INTO control_notes (id, at, kind, device_id, device_name, more)
         VALUES ('{kind}:x', 1796000000000, '{kind}', '{}', 'iPhone', NULL)",
        "6d23aaa2".repeat(8)
    ));
}
fn note(start: &str, kind: &str) -> &'static str {
    format!("{start}-{kind}:x").leak()
}
fn refresh(shell: &Entity<HostWindow>, cx: &mut VisualTestContext) {
    let workspace = cx.update(|_, cx| shell.read(cx).workspace.clone());
    cx.update(|window, cx| workspace.update(cx, |view, cx| view.refresh(window, cx)));
    // A refresh close behind another waits out the pace.
    cx.executor().advance_clock(crate::activity::REFRESH_PACE);
    cx.run_until_parked();
}
const KINDS: [&str; 7] = [
    "recovered",
    "key_allowed",
    "exempted",
    "required_off",
    "switch_lost",
    "not_allowed",
    "not_saved",
];

/// A host of a later version sends kinds this app does not know, and counts them.
#[gpui::test]
fn a_note_of_a_later_kind_is_drawn_as_a_line_with_dismiss_and_counted(cx: &mut TestAppContext) {
    let (mac, home) = (with_a_project(), tempfile::tempdir().unwrap());
    put(&mac, "key_allowed");
    let (shell, cx) = inbox(&mac, &home, cx);
    await_shown(note("note", "key_allowed"), cx);
    let later: ControlNote = serde_json::from_value(serde_json::json!({
        "note": "control", "id": "of_a_later_version:x", "kind": "of_a_later_version",
        "device_name": "iPhone", "short_id": "6d23aaa2", "at": 1, "more": null,
    }))
    .unwrap();
    assert_eq!(later.kind, ControlChangeKind::Unknown);
    let later = WorkspaceNote::Control(later);
    assert!(later.needs_you() && later.is_for("any project"));
    let workspace = cx.update(|_, cx| shell.read(cx).workspace.clone());
    cx.update(|window, cx| {
        workspace.update(cx, |view, cx| {
            view.amend_snapshot(|snapshot| snapshot.workspace_notes.push(later));
            view.share(window, cx);
        })
    });
    await_shown(note("note", "of_a_later_version"), cx);
    assert!(shows(note("seen", "of_a_later_version"), cx));
    let counted = cx.update(|_, cx| {
        let shared = &workspace.read(cx).shared;
        crate::hosts::counts(shared.snapshot().unwrap()).1
    });
    let without = crate::hosts::counts(&mac.ask(ask::snapshot())).1;
    assert_eq!(counted, without + 1);
    let dismissed = |command: &Command| {
        matches!(command, Command::ControlDismissNote { note_id }
            if note_id == "of_a_later_version:x")
    };
    assert_eq!(mac.bridge.sent(dismissed), 0);
    click(note("seen", "of_a_later_version"), cx);
    cx.run_until_parked();
    assert_eq!(mac.bridge.sent(dismissed), 1);
}

#[gpui::test]
fn each_note_is_drawn_counted_and_dismissed(cx: &mut TestAppContext) {
    let (mac, home) = (with_a_project(), tempfile::tempdir().unwrap());
    let count = |mac: &Mac| crate::hosts::counts(&mac.ask(ask::snapshot())).1;
    let before = count(&mac);
    for kind in KINDS {
        put(&mac, kind);
    }
    let (shell, cx) = inbox(&mac, &home, cx);
    for kind in KINDS {
        await_shown(note("note", kind), cx);
        assert!(
            shows(note("seen", kind), cx) && shows(note("remote", kind), cx),
            "{kind}"
        );
    }
    assert_eq!(count(&mac), before + KINDS.len());
    for (at, kind) in KINDS.into_iter().enumerate() {
        click(note("seen", kind), cx);
        until("it to be dismissed", cx, |_| {
            mac.count("SELECT count(*) FROM control_notes") == (KINDS.len() - at - 1) as i64
        });
        until("its card to go", cx, |cx| {
            refresh(&shell, cx);
            !shows(note("note", kind), cx)
        });
    }
    assert_eq!(count(&mac), before);
}

/// What could not be saved is noted by each with the device's id.
#[gpui::test]
fn two_notes_of_one_id_are_dismissed_each_by_its_own_button(cx: &mut TestAppContext) {
    let (mac, home) = (with_a_project(), tempfile::tempdir().unwrap());
    put(&mac, "not_saved");
    mac.sql(
        "INSERT INTO terminal_notes (id, at, kind, device_id, device_name, more, unsaved)
         VALUES ('not_saved:x', 1796000000000, 'not_saved', '6d23aaa2', 'iPhone', NULL, 1)",
    );
    let (shell, cx) = inbox(&mac, &home, cx);
    let left = |mac: &Mac| {
        let count = |table| {
            let query = format!("SELECT count(*) FROM {table} WHERE id = 'not_saved:x'");
            mac.count(&query)
        };
        (count("terminal_notes"), count("control_notes"))
    };
    await_shown(note("seen", "not_saved"), cx);
    assert_eq!(left(&mac), (1, 1));
    // The one that is drawn last, and then the other.
    for after in [1, 0] {
        click(note("seen", "not_saved"), cx);
        until("one to be dismissed", cx, |_| {
            let (terminal, control) = left(&mac);
            terminal + control == after
        });
        until("its card to go", cx, |cx| {
            refresh(&shell, cx);
            shows(note("note", "not_saved"), cx) == (after > 0)
        });
        for _ in 0..5 {
            refresh(&shell, cx);
            draw(cx);
        }
    }
}

#[gpui::test]
fn remote_access_opens_that_section_and_a_lost_switch_opens_at_the_switch(cx: &mut TestAppContext) {
    use gpui_component::WindowExt as _;
    let (mac, home) = (with_a_project(), tempfile::tempdir().unwrap());
    put(&mac, "key_allowed");
    put(&mac, "switch_lost");
    let (_, cx) = inbox(&mac, &home, cx);
    for (kind, at) in [
        ("key_allowed", super::super::Block::RemoteAccess),
        ("switch_lost", super::super::Block::FaceId),
    ] {
        await_shown(note("remote", kind), cx);
        click(note("remote", kind), cx);
        cx.run_until_parked();
        let held = cx.update(|_, cx| Settings::shown(cx).map(|view| view.read(cx).holding));
        assert_eq!(held, Some(Some(at)), "{kind}");
        cx.update(|window, cx| window.close_all_dialogs(cx));
        for _ in 0..4 {
            cx.executor().advance_clock(Duration::from_millis(250));
            cx.run_until_parked();
            draw(cx);
        }
    }
}

/// The switch as the Inbox leads to it: on, and drawn in the window.
#[gpui::test]
fn from_a_lost_switch_s_note_it_is_turned_off(cx: &mut TestAppContext) {
    let (mut mac, home) = (with_a_project(), tempfile::tempdir().unwrap());
    ready(&mac, "iPhone");
    mac.restart(|mac| mac.sql("UPDATE control_switch SET tag = zeroblob(32)"));
    until_noted(&mac);
    let (_, cx) = inbox(&mac, &home, cx);
    await_shown("note-switch_lost", cx);
    click("remote-switch_lost", cx);
    await_shown("control-switch-on", cx);
    let view = cx.update(|_, cx| Settings::shown(cx)).unwrap();
    do_click(&view, "control-switch-on", cx);
    do_click(&view, "control-sheet-act", cx);
    assert!(!required(&mac));
}
/// What was not saved as the Inbox leads to it.
#[gpui::test]
fn the_note_of_what_was_not_saved_leads_to_its_card(cx: &mut TestAppContext) {
    let (mac, home) = (with_a_project(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    fail(&mac, "DELETE", "control_keys");
    let refused = mac.bridge.ask_now(ask::control_disable(phone.device.id()));
    assert_eq!(refused, Err(ACCESS_NOT_SAVED.into()));
    let (_, cx) = inbox(&mac, &home, cx);
    let notes = mac.ask(ask::snapshot()).workspace_notes;
    let id = notes.iter().find_map(|note| match note {
        WorkspaceNote::Control(note) if note.kind == ControlChangeKind::NotSaved => Some(&note.id),
        _ => None,
    });
    let remote: &'static str = format!("remote-{}", id.expect("its note")).leak();
    await_shown(remote, cx);
    click(remote, cx);
    await_shown(named("control-unsaved", &phone), cx);
    let view = cx.update(|_, cx| Settings::shown(cx)).unwrap();
    let held = view.read_with(cx, |view, _| view.holding);
    assert_eq!(held, Some(super::super::Block::FaceId));
}
fn until_noted(mac: &Mac) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while mac.count("SELECT count(*) FROM control_notes WHERE kind = 'switch_lost'") == 0 {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(20));
        mac.ask(ask::control_access());
    }
}
