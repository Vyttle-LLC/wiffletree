//! What becomes of what was asked when the person, the connection or Settings goes before it is
//! answered.
use super::unsaved::over_the_window;
use super::*;
use crate::{HostChoice, control_words::CODE_LOST};
use gpui_component::WindowExt as _;

const NOT_CONNECTED: &str = "Not connected to the host.";

fn codes(mac: &Mac) -> i64 {
    mac.count("SELECT count(*) FROM control_keys WHERE code_tag IS NOT NULL")
}
fn away(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        crate::select_host(HostChoice::Remote("away".into()), window, cx);
    });
    cx.run_until_parked();
}
fn back(view: &Entity<Settings>, cx: &mut VisualTestContext) {
    cx.update(|window, cx| crate::select_host(HostChoice::ThisMac, window, cx));
    until("this Mac", cx, |cx| {
        view.read_with(cx, |view, _| {
            view.driving.remote.is_none() && view.control.access.is_some()
        })
    });
    draw(cx);
}
fn is_this_mac(view: &Entity<Settings>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, _| view.driving.remote.is_none())
}
fn makes(view: &Entity<Settings>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, _| {
        matches!(view.control.sheet, Some(Sheet::Making(_)))
    })
}
fn says_lost(view: &Entity<Settings>, phone: &Phone, cx: &mut VisualTestContext) -> bool {
    let lines = cell(view, phone, cx).lines;
    lines.contains(&Line::Text(CODE_LOST.into()))
}
/// Opens Settings anew once it was closed, by its close button as the person has it.
fn closed_and_opened(
    view: Entity<Settings>,
    cx: &mut VisualTestContext,
    between: impl FnOnce(),
) -> Entity<Settings> {
    drop(view);
    cx.update(|window, cx| window.close_dialog(cx));
    until("Settings to close", cx, |cx| {
        cx.executor().advance_clock(Duration::from_millis(250));
        draw(cx);
        cx.update(|_, cx| Settings::shown(cx).is_none())
    });
    between();
    cx.update(|_, cx| Settings::open_at_face_id(cx));
    until("Settings", cx, |cx| {
        cx.update(|_, cx| {
            Settings::shown(cx).is_some_and(|view| view.read(cx).control.access.is_some())
        })
    });
    cx.update(|_, cx| Settings::shown(cx)).unwrap()
}
fn make(view: &Entity<Settings>, phone: &Phone, cx: &mut VisualTestContext) {
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    view.update(cx, |view, cx| view.make_control_code(device, cx));
    draw(cx);
}

type Give = fn(&mut Settings, String, String, &mut gpui::Context<Settings>);
const GIVES: [(&str, Give); 5] = [
    ("code", |view, device, _, cx| {
        let device = view.control.named(&device);
        view.make_control_code(device, cx)
    }),
    ("setup", |view, device, _, cx| {
        view.open_control_code(device, cx)
    }),
    ("allow", |view, device, key, cx| {
        view.allow_control(device, key, cx)
    }),
    ("exempt", |view, device, _, cx| {
        let device = view.control.named(&device);
        view.exempt_control(device, cx)
    }),
    ("switch", |view, _, _, cx| {
        view.require_control(Default::default(), cx)
    }),
];

#[gpui::test]
fn a_code_is_not_made_for_a_connection_that_comes_back(cx: &mut TestAppContext) {
    is_refused_at_once_and_never_given_later(0, cx);
}
#[gpui::test]
fn no_setup_is_opened_for_a_connection_that_comes_back(cx: &mut TestAppContext) {
    is_refused_at_once_and_never_given_later(1, cx);
}
#[gpui::test]
fn no_key_is_allowed_for_a_connection_that_comes_back(cx: &mut TestAppContext) {
    is_refused_at_once_and_never_given_later(2, cx);
}
#[gpui::test]
fn no_device_is_exempted_for_a_connection_that_comes_back(cx: &mut TestAppContext) {
    is_refused_at_once_and_never_given_later(3, cx);
}
#[gpui::test]
fn it_is_not_required_for_a_connection_that_comes_back(cx: &mut TestAppContext) {
    is_refused_at_once_and_never_given_later(4, cx);
}

/// The connection is lost, whether the page has seen it or not, and comes back.
fn is_refused_at_once_and_never_given_later(which: usize, cx: &mut TestAppContext) {
    let (what, give) = GIVES[which];
    for seen in [false, true] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let mut phone = ready(&mac, "iPhone");
        let held = mac.count("SELECT count(*) FROM control_keys");
        let old = listed(&mac, &phone).key_id;
        phone.face = workspace_core::pairing::KeyPair::generate().unwrap();
        if what == "allow" {
            phone.offer_control(&mac);
            mac.settle();
        }
        let (view, window) = page(&mac, &home, cx);
        let code = listed(&mac, &phone);
        mac.cut();
        while mac.bridge.connected() {
            std::thread::sleep(Duration::from_millis(1));
        }
        if seen {
            tick(&view, window);
        }
        let (device, key) = (phone.device.id(), phone.face.id());
        view.update(window, |view, cx| give(view, device, key, cx));
        let said = error(&view, window);
        assert_eq!(said.as_deref(), Some(NOT_CONNECTED), "{what}, {seen}");
        let waits = view.read_with(window, |view, _| {
            view.control.busy || view.control.opening.is_some() || view.control.sheet.is_some()
        });
        assert!(!waits, "{what}");
        until("the connection", window, |_| {
            mac.bridge.ask_now(ask::control_access()).is_ok()
        });
        let now = listed(&mac, &phone);
        assert_eq!((now.key_id, now.code_made), (old, true), "{what}");
        assert_eq!(now.standing, code.standing, "{what}");
        assert_eq!(now.setup.is_some(), what == "allow");
        assert!(!required(&mac), "{what}");
        assert_eq!(mac.count("SELECT count(*) FROM control_keys"), held);
        assert!(!says_lost_now(&view, &phone, window), "{what}");
    }
}
/// The same once the page has the host's answer again.
fn says_lost_now(view: &Entity<Settings>, phone: &Phone, cx: &mut VisualTestContext) -> bool {
    follow("the access", view, cx, |cx| {
        view.read_with(cx, |view, _| {
            view.control.access.is_some() && view.mac().current
        })
    });
    says_lost(view, phone, cx)
}

/// View only was sent before the loss. What is read after it comes before or after what the page
/// asked itself on the new connection.
#[gpui::test]
fn view_only_confirmed_as_the_connection_drops_leaves_the_page_current(cx: &mut TestAppContext) {
    for page_first in [true, false] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = ready(&mac, "iPhone");
        let (view, window) = page(&mac, &home, cx);
        let device = view.read_with(window, |view, _| view.control.named(&phone.device.id()));
        let before = mac.bridge.drops();
        view.update(window, |view, cx| view.lower_device(device, cx));
        window.run_until_parked();
        mac.cut();
        while mac.bridge.drops() == before || mac.bridge.ask_now(ask::control_access()).is_err() {
            std::thread::sleep(Duration::from_millis(1));
        }
        if page_first {
            // Nothing of the page ran since, so this is sent before what View only reads.
            view.update(window, |view, cx| view.tick_control(cx));
        }
        until("View only", window, |cx| {
            view.read_with(cx, |view, _| !view.control.busy)
        });
        // The answers that are on their way.
        std::thread::sleep(Duration::from_millis(200));
        window.run_until_parked();
        if !page_first {
            follow("the page", &view, window, |cx| {
                view.read_with(cx, |view, _| view.mac().current)
            });
        }
        assert!(
            view.read_with(window, |view, _| view.mac().current),
            "{page_first}"
        );
        assert!(view.read_with(window, |view, _| view.remote.is_some()));
    }
}

/// One of an earlier connection changes nothing once there is one of a later.
#[gpui::test]
fn an_answer_of_an_earlier_connection_is_refused(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (view, cx) = page(&mac, &home, cx);
    view.update(cx, |view, _| {
        let answer = view.remote.clone().unwrap();
        let of = |name: &str| RemoteAccess {
            host_name: name.into(),
            ..answer.clone()
        };
        view.keep_remote(of("Later"), 5);
        view.keep_remote(of("Earlier"), 4);
        assert_eq!((view.host_shown().as_str(), view.remote_of), ("Later", 5));
        view.keep_remote(of("The same"), 5);
        assert_eq!(view.host_shown(), "The same");
        // With none, as when the page turned to another Mac, any is kept.
        view.remote = None;
        view.keep_remote(of("Another"), 0);
        assert_eq!((view.host_shown().as_str(), view.remote_of), ("Another", 0));
        view.keep_remote(of("Later"), 5);
    });
    // Nor does an error of an earlier one take the later one's answer.
    view.update(cx, |view, cx| {
        view.ask_remote(
            ask::set_device_level("none".into(), AccessLevel::ViewOnly),
            cx,
        )
    });
    until("the error", cx, |cx| {
        view.read_with(cx, |view, _| view.remote_error.is_some())
    });
    let held = view.read_with(cx, |view, _| view.host_shown());
    assert_eq!(held, "Later");
}

/// Seen lost and back within a tick, it is asked anew before anything is given.
#[gpui::test]
fn what_gives_is_refused_until_the_page_has_asked_after_a_lost_connection(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    view.update(cx, |view, _| view.control.lost = true);
    make(&view, &phone, cx);
    assert_eq!(error(&view, cx).as_deref(), Some(NOT_CONNECTED));
    assert_eq!(codes(&mac), 0);
}

/// Written on a connection that is gone without the client's knowing yet.
#[gpui::test]
fn a_code_asked_for_on_a_dead_connection_is_not_asked_for_again(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    mac.lose(true, true);
    make(&view, &phone, cx);
    assert!(makes(&view, cx));
    mac.cut();
    until("the loss", cx, |cx| !makes(&view, cx));
    until("the connection", cx, |_| {
        mac.bridge.ask_now(ask::control_access()).is_ok()
    });
    assert_eq!(codes(&mac), 0);
    assert!(!says_lost_now(&view, &phone, cx), "the host says none was");
    let row = cell(&view, &phone, cx);
    assert!(row.lines.contains(&Line::Bold("No recovery code")));
}

/// A device whose key can't be told for a moment has it all the same, and one that is gone or has
/// another has not.
#[gpui::test]
fn a_code_that_was_not_seen_is_said_until_its_key_or_its_device_is_another(
    cx: &mut TestAppContext,
) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    let id = phone.device.id();
    let unseen = |cx: &mut VisualTestContext| {
        let key = Some(phone.face.id());
        cx.update(|_, cx| {
            let unseen = cx.default_global::<super::super::CodesUnseen>();
            unseen.0.insert(phone.device.id(), key);
        });
    };
    let told = |change: &dyn Fn(&mut Settings), cx: &mut VisualTestContext| {
        unseen(cx);
        view.update(cx, |view, cx| {
            let (access, remote) = (view.control.access.clone(), view.remote.clone());
            change(view);
            view.forget_unseen_codes(cx);
            (view.control.access, view.remote) = (access, remote);
            super::super::CodesUnseen::of(&id, cx)
        })
    };
    let devices = |view: &mut Settings| view.control.access.as_mut().unwrap().devices.clone();
    assert!(told(&|_| {}, cx));
    let set = |view: &mut Settings, key: Option<String>| {
        let mut devices = devices(view);
        devices[0].key_id = key;
        view.control.access.as_mut().unwrap().devices = devices;
    };
    assert!(told(&|view| set(view, None), cx), "for a moment");
    assert!(!told(&|view| set(view, Some("3f2a91c0".repeat(8))), cx));
    let unlisted = |view: &mut Settings| view.control.access.as_mut().unwrap().devices.clear();
    assert!(told(&unlisted, cx), "it is paired");
    let gone = |view: &mut Settings| {
        unlisted(view);
        view.remote.as_mut().unwrap().devices.clear();
    };
    assert!(!told(&gone, cx));
    let untold = |view: &mut Settings| {
        unlisted(view);
        view.remote = None;
    };
    assert!(told(&untold, cx));
}

/// What was written down is not voided unasked.
#[gpui::test]
fn a_new_code_in_place_of_one_that_was_not_seen_asks_first(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = page(&mac, &home, cx);
    cx.update(|_, cx| {
        let unseen = cx.default_global::<super::super::CodesUnseen>();
        unseen.0.insert(phone.device.id(), Some(phone.face.id()));
    });
    assert!(says_lost(&view, &phone, cx));
    do_click(&view, named("control-code", &phone), cx);
    assert!(view.read_with(cx, |view, _| matches!(
        view.control.sheet,
        Some(Sheet::NewCode(_))
    )));
}

#[gpui::test]
fn not_connected_is_said_until_the_connection_is_back(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    mac.cut();
    while mac.bridge.connected() {
        std::thread::sleep(Duration::from_millis(1));
    }
    make(&view, &phone, cx);
    tick(&view, cx);
    assert_eq!(error(&view, cx).as_deref(), Some(NOT_CONNECTED));
    follow("the connection", &view, cx, |_| mac.bridge.connected());
    tick(&view, cx);
    assert_eq!(error(&view, cx), None);
    // Another error is not its to take away.
    view.update(cx, |view, _| view.control.error = Some("Other.".into()));
    tick(&view, cx);
    assert_eq!(error(&view, cx).as_deref(), Some("Other."));
}

#[gpui::test]
fn a_code_on_its_way_is_waited_for_by_esc_enter_and_another_mac(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = over_the_window(&mac, &home, cx);
    mac.lose(false, true);
    make(&view, &phone, cx);
    assert!(shows("control-making", cx));
    for key in ["escape", "enter", "space", "tab"] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        draw(cx);
        assert!(makes(&view, cx), "{key}");
        assert!(cx.update(|_, cx| Settings::shown(cx).is_some()), "{key}");
    }
    view.update(cx, |view, cx| assert!(view.dismiss_confirmation(cx)));
    away(cx);
    assert!(makes(&view, cx) && is_this_mac(&view, cx));
    mac.cut();
    until("the loss, and the other Mac", cx, |cx| {
        !makes(&view, cx) && !is_this_mac(&view, cx)
    });
    back(&view, cx);
    until("the connection", cx, |_| {
        mac.bridge.ask_now(ask::control_access()).is_ok()
    });
    assert!(says_lost_now(&view, &phone, cx));
    assert_eq!(codes(&mac), 1, "it was made");
    // A new one, seen, is the end of it.
    do_click(&view, named("control-code", &phone), cx);
    do_click(&view, "control-sheet-act", cx);
    assert!(code_shown(&view, cx).is_some());
    do_click(&view, named("control-saved-code", &phone), cx);
    until("the row", cx, |cx| {
        tick(&view, cx);
        view.read_with(cx, |view, _| view.control.access.is_some())
    });
    assert!(!says_lost(&view, &phone, cx));
}

/// The answer comes though another Mac was selected, and is shown before Settings turns to it.
#[gpui::test]
fn a_code_is_shown_before_settings_turns_to_another_mac(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = over_the_window(&mac, &home, cx);
    make(&view, &phone, cx);
    away(cx);
    until("the code", cx, |cx| code_shown(&view, cx).is_some());
    assert!(is_this_mac(&view, cx) && shows("control-code-drawn", cx));
    // Selected while it shows, it is the same.
    cx.update(|window, cx| crate::select_host(HostChoice::ThisMac, window, cx));
    away(cx);
    assert!(code_shown(&view, cx).is_some() && is_this_mac(&view, cx));
    read_it(cx);
    click(named("control-saved-code", &phone), cx);
    until("the other Mac", cx, |cx| !is_this_mac(&view, cx));
    back(&view, cx);
    assert!(!says_lost(&view, &phone, cx), "it was seen");
}

/// The close button leaves it, and what it left is said.
#[gpui::test]
fn a_code_left_by_closing_settings_is_said_until_its_key_is_forgotten(cx: &mut TestAppContext) {
    for answered in [false, true] {
        let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
        let phone = mac.control_phone("iPhone");
        let (view, window) = over_the_window(&mac, &home, cx);
        mac.lose(false, !answered);
        make(&view, &phone, window);
        if answered {
            until("the code", window, |cx| code_shown(&view, cx).is_some());
        }
        let view = closed_and_opened(view, window, || {
            until_stored(&mac);
            mac.cut();
            while mac.bridge.ask_now(ask::control_access()).is_err() {
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        assert!(says_lost(&view, &phone, window), "answered: {answered}");
        do_click(&view, named("control-forget", &phone), window);
        do_click(&view, "control-sheet-act", window);
        assert!(!says_lost(&view, &phone, window));
        let mut phone = phone;
        phone.face = workspace_core::pairing::KeyPair::generate().unwrap();
        phone.offer_control(&mac);
        mac.settle();
        mac.ask(ask::control_allow(phone.device.id(), phone.face.id()));
        look(&mac, &view, window);
        make_code(&mac, &phone);
        look(&mac, &view, window);
        assert!(listed(&mac, &phone).code_made);
        assert!(!says_lost(&view, &phone, window), "another key's");
        window.update(|window, cx| window.close_all_dialogs(cx));
    }
}
fn until_stored(mac: &Mac) {
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while codes(mac) == 0 {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// None was made, so nothing is said of one.
#[gpui::test]
fn a_code_that_was_refused_is_not_one_that_may_have_been_made(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (view, cx) = page(&mac, &home, cx);
    for write in ["INSERT", "UPDATE"] {
        fail(&mac, write, "control_keys");
    }
    make(&view, &phone, cx);
    until("the answer", cx, |cx| {
        view.read_with(cx, |view, _| {
            matches!(view.control.sheet, Some(Sheet::CodeNotMade(_)))
        })
    });
    assert!(!says_lost(&view, &phone, cx));
}

/// A dialog that was closed meanwhile, whose answer comes while the code shows.
#[gpui::test]
fn no_other_dialog_s_answer_closes_settings_with_the_code(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = mac.control_phone("iPhone");
    let (shell, window) = crate::terminal_access::tests::main_window(&mac, home.path(), cx);
    let workspace = window.update(|_, cx| shell.read(cx).workspace.clone());
    window.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(6000.)));
    window.update(|_, cx| Settings::open_at_face_id(cx));
    until("Settings", window, |cx| {
        cx.update(|_, cx| {
            Settings::shown(cx).is_some_and(|view| view.read(cx).control.access.is_some())
        })
    });
    let view = window.update(|_, cx| Settings::shown(cx)).unwrap();
    // A form that was closed, whose answer is still awaited.
    let answered = |window: &mut VisualTestContext| {
        window.update(|window, cx| {
            workspace.update(cx, |view, cx| {
                view.open_creation(crate::Creation::Import, None, window, cx)
            });
            window.close_dialog(cx);
            workspace.update(cx, |view, cx| {
                assert!(view.creation.is_some());
                let done = Ok(serde_json::Value::Null);
                view.accept_creation(Command::Snapshot, done, window, cx)
            });
            window.has_active_dialog(cx)
        })
    };
    make(&view, &phone, window);
    assert!(makes(&view, window) && answered(window), "on its way");
    until("the code", window, |cx| code_shown(&view, cx).is_some());
    assert!(answered(window), "shown");
    let closes = |window: &mut VisualTestContext| {
        window.update(|window, cx| {
            Settings::close_answered_dialog(window, cx);
            window.has_active_dialog(cx)
        })
    };
    assert!(closes(window));
    assert!(code_shown(&view, window).is_some());
    do_click(&view, named("control-saved-code", &phone), window);
    assert!(!closes(window), "without one it closes what is topmost");
}

#[gpui::test]
fn settings_does_not_open_over_another_dialog(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (_, cx) = crate::terminal_access::tests::main_window(&mac, home.path(), cx);
    cx.update(|window, cx| window.open_dialog(cx, |dialog, _, _| dialog.title("Busy")));
    cx.update(|_, cx| Settings::open_at_face_id(cx));
    cx.run_until_parked();
    assert!(cx.update(|_, cx| Settings::shown(cx).is_none()));
    cx.update(|window, cx| window.close_all_dialogs(cx));
    cx.update(|_, cx| Settings::open_at_face_id(cx));
    cx.run_until_parked();
    assert!(cx.update(|_, cx| Settings::shown(cx).is_some()));
}

/// What was asked of one Mac says nothing of another.
#[gpui::test]
fn another_mac_s_settings_take_nothing_of_this_one_s(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let phone = ready(&mac, "iPhone");
    let (view, cx) = over_the_window(&mac, &home, cx);
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    view.update(cx, |view, cx| {
        view.ask_remote(ask::remote_access(), cx);
        view.refresh_control(cx);
        view.lower_device(device.clone(), cx);
    });
    // The host has answered them, and the page has not heard it.
    mac.ask(ask::control_access());
    cx.update(|window, cx| {
        crate::select_host(HostChoice::Remote("away".into()), window, cx);
    });
    let bare = |view: &Entity<Settings>, cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| {
            view.remote.is_none() && view.control.access.is_none() && !view.control.busy
        })
    };
    assert!(bare(&view, cx));
    for _ in 0..20 {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
        assert!(bare(&view, cx));
    }
    back(&view, cx);
    assert_eq!(listed(&mac, &phone).level, AccessLevel::ViewOnly);
    until("the devices", cx, |cx| {
        view.read_with(cx, |view, _| view.remote.is_some())
    });
}
