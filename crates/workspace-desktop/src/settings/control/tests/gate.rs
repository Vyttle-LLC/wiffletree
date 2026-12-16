//! In a build that does not set Face ID for Control up: what is stored can be taken away, and the
//! switch turned off. The host here has no terminals either, as a release's has none.
use super::*;

/// Everything on the page that gives.
fn gives(phone: &Phone) -> Vec<&'static str> {
    let of_device = [
        "control-set-up",
        "control-code",
        "control-exempt",
        "control-first",
        "control-first-code",
        "control-line-code",
        "control-next-code",
    ];
    let mut all: Vec<_> = of_device.iter().map(|name| named(name, phone)).collect();
    all.extend(["control-switch-off", "control-choose", "control-save-off"]);
    all
}
/// A host that set things up and then runs a build that does not.
fn closed(prepare: impl FnOnce(&Mac)) -> Mac {
    let mut mac = Mac::without_terminals();
    prepare(&mac);
    mac.gate = false;
    mac.restart(|_| {});
    mac
}

#[gpui::test]
fn with_nothing_stored_the_whole_section_is_absent(cx: &mut TestAppContext) {
    let mut phone = None;
    let mac = closed(|mac| phone = Some(mac.paired("iPhone")));
    let (phone, home) = (phone.unwrap(), tempfile::tempdir().unwrap());
    let (view, cx) = page(&mac, &home, cx);
    assert_eq!(shown(&view, cx), Shown::Nothing);
    for part in [
        "control-required-card",
        "control-column",
        "control-not-allowed",
        "control-no-codes",
        "control-refused",
        "terminal-column",
    ] {
        assert!(!shows(part, cx), "{part}");
    }
    for given in gives(&phone) {
        assert!(!shows(given, cx), "{given}");
    }
    assert!(shows(named("remove", &phone), cx));
}

#[gpui::test]
fn on_it_offers_only_off_and_what_takes_away(cx: &mut TestAppContext) {
    let mut phones = vec![];
    let mac = closed(|mac| {
        phones = vec![
            ready(mac, "iPhone"),
            mac.paired("MacBook Air"),
            mac.paired("Old iPhone"),
        ];
        exempt(mac, &phones[1], true);
        require(mac, true);
    });
    let home = tempfile::tempdir().unwrap();
    let (view, cx) = page(&mac, &home, cx);
    assert_eq!(
        (shown(&view, cx), codes(&view, cx)),
        (Shown::On, Codes::AllMade)
    );
    assert!(shows("control-switch-on", cx) && shows("control-column", cx));
    assert!(!shows("control-exempt-devices", cx));
    for phone in &phones {
        for given in gives(phone) {
            assert!(!shows(given, cx), "{given}");
        }
    }
    let row = cell(&view, &phones[0], cx);
    assert!(row.lines.contains(&Line::Text("Recovery code made".into())));
    assert_eq!(acts(&row), [Act::Forget]);
    let row = cell(&view, &phones[1], cx);
    assert!(
        row.lines
            .contains(&Line::Text("Full Control with no face".into()))
    );
    assert_eq!(acts(&row), [Act::Require]);
    assert_eq!(acts(&cell(&view, &phones[2], cx)), []);
    let question = view.read_with(cx, |view, _| {
        let access = view.control.access.as_ref().unwrap();
        crate::control_words::turn_off(access, view.mac())
    });
    assert!(question.explains[0].0.ends_with(
        "Keys and recovery codes stay. This version of Wiffletree can't turn it on again."
    ));
    do_click(&view, "control-switch-on", cx);
    do_click(&view, "control-sheet-act", cx);
    assert!(!required(&mac));
    assert_eq!(shown(&view, cx), Shown::Unavailable);
    assert!(!shows("control-switch-on", cx) && !shows("control-switch-off", cx));
    // What is stored can be taken away.
    do_click(&view, named("control-require", &phones[1]), cx);
    do_click(&view, named("control-forget", &phones[0]), cx);
    do_click(&view, "control-sheet-act", cx);
    assert_eq!(mac.count("SELECT count(*) FROM control_keys"), 0);
    assert_eq!(mac.count("SELECT count(*) FROM control_exempt"), 0);
    assert_eq!(shown(&view, cx), Shown::Nothing);
    until("the column to go", cx, |cx| !shows("control-column", cx));
}

/// The host could not save it. It is off all the same, and a try to save it is no giving.
#[gpui::test]
fn an_off_that_was_not_saved_offers_only_to_save_it(cx: &mut TestAppContext) {
    let mut phone = None;
    let mac = closed(|mac| {
        phone = Some(ready(mac, "iPhone"));
        require(mac, true);
    });
    let (phone, home) = (phone.unwrap(), tempfile::tempdir().unwrap());
    let (view, cx) = page(&mac, &home, cx);
    let lock = mac.lock_store();
    do_click(&view, "control-switch-on", cx);
    do_click(&view, "control-sheet-act", cx);
    let off = Shown::OffForNow {
        switch: false,
        retry: true,
        next: None,
    };
    assert_eq!(shown(&view, cx), off);
    for given in gives(&phone) {
        assert_eq!(shows(given, cx), given == "control-save-off", "{given}");
    }
    drop(lock);
    do_click(&view, "control-save-off", cx);
    assert_eq!(shown(&view, cx), Shown::Unavailable);
}

/// The host's key fails: it says so, why the switch is on, and turns it off until the restart.
#[gpui::test]
fn with_the_key_unread_it_is_turned_off_too(cx: &mut TestAppContext) {
    let mut mac = closed(|mac| {
        ready(mac, "iPhone");
        require(mac, true);
    });
    mac.key_fails.store(true, Ordering::SeqCst);
    mac.restart(|_| {});
    let home = tempfile::tempdir().unwrap();
    let (view, cx) = page(&mac, &home, cx);
    let unreadable = Shown::OnBecause(ControlSwitchProblem::Unreadable);
    assert_eq!(shown(&view, cx), unreadable);
    assert!(shows("control-key-unread", cx) && shows("control-problem", cx));
    do_click(&view, "control-switch-on", cx);
    do_click(&view, "control-sheet-act", cx);
    assert!(shows("control-off-for-now", cx) && !shows("control-save-off", cx));
    assert!(!required(&mac));
}

/// The host's refusal is the page's word if one comes all the same.
#[gpui::test]
fn what_is_refused_all_the_same_is_said_in_the_host_s_words(cx: &mut TestAppContext) {
    let mut phone = None;
    let mac = closed(|mac| phone = Some(mac.control_phone("iPhone")));
    let (phone, home) = (phone.unwrap(), tempfile::tempdir().unwrap());
    let (view, cx) = page(&mac, &home, cx);
    let device = view.read_with(cx, |view, _| view.control.named(&phone.device.id()));
    view.update(cx, |view, cx| view.make_control_code(device, cx));
    until("the refusal", cx, |cx| refusal(&view, cx).is_some());
    let words = refusal(&view, cx).unwrap().1;
    assert_eq!(
        words,
        "Face ID for Control is not available in this version of Wiffletree."
    );
    assert!(!listed(&mac, &phone).code_made);
}

#[test]
fn neither_is_in_releases() {
    assert!(!control_available(true) && !terminals_on(true));
}
