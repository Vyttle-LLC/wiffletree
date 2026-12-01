//! Each sentence as the screens that were approved on 30 November 2026 have it, written out here
//! again from them, and which of the states each stands for.
use super::*;
use AccessLevel::{Control, ViewOnly};
use ControlStanding::{FaceId, NoKey, NotRequired};
use ControlSwitchProblem::{Missing, NotSaved, NotSealed, Unreadable};

fn device(id: &str, name: &str, standing: ControlStanding, key: bool, code: bool) -> ControlDevice {
    ControlDevice {
        device_id: id.repeat(8),
        short_id: id.into(),
        name: name.into(),
        level: Control,
        standing,
        key_id: key.then(|| "3f2a91c0".repeat(8)),
        code_made: code,
        ends_in_ms: None,
        setup: None,
        not_saved: vec![],
    }
}
fn robin(code: bool) -> ControlDevice {
    device("6d23aaa2", "Robin's iPhone", FaceId, true, code)
}
fn work(code: bool) -> ControlDevice {
    device("b81f04c9", "Work iPhone", FaceId, true, code)
}
fn travel(code: bool) -> ControlDevice {
    device("e07b52c4", "Travel iPhone", NotRequired, true, code)
}
fn laptop() -> ControlDevice {
    device("a7c35d18", "MacBook Air", NotRequired, false, false)
}
fn old() -> ControlDevice {
    device("2e90d7a5", "Old iPhone", NoKey, false, false)
}
fn spare() -> ControlDevice {
    ControlDevice {
        level: ViewOnly,
        ..device("94c6e1f8", "Spare iPhone", NoKey, false, false)
    }
}
fn access(required: bool, devices: &[ControlDevice]) -> ControlAccess {
    ControlAccess {
        required,
        switch_problem: None,
        available: true,
        devices: devices.into(),
        not_allowed: vec![],
        not_allowed_more: 0,
    }
}
fn problem(
    required: bool,
    problem: ControlSwitchProblem,
    devices: &[ControlDevice],
) -> ControlAccess {
    ControlAccess {
        switch_problem: Some(problem),
        ..access(required, devices)
    }
}
fn gated(access: ControlAccess) -> ControlAccess {
    ControlAccess {
        available: false,
        ..access
    }
}
const ON_MAC: Mac = Mac {
    known: true,
    current: true,
    remote_on: true,
    key_unread: false,
    key_known: true,
    has_devices: true,
};
const OFF_MAC: Mac = Mac {
    remote_on: false,
    ..ON_MAC
};
const UNREAD: Mac = Mac {
    key_unread: true,
    key_known: false,
    ..ON_MAC
};
fn said(runs: &Runs) -> String {
    joined(runs).0
}
fn bold_of(runs: &Runs) -> Vec<String> {
    let (text, bold) = joined(runs);
    bold.into_iter()
        .map(|range| text[range].to_owned())
        .collect()
}
fn of(device: &ControlDevice) -> Named {
    Named::of(device)
}

#[test]
fn the_switch_says_what_it_does_and_what_it_does_not_stop() {
    assert_eq!(
        ON,
        "On. Messages, answers, approvals and changes need a Face ID check, which covers 5 minutes, or a device set to Not required. Reading doesn't."
    );
    assert_eq!(
        OFF,
        "Off. Every Control device, and anyone with a copy of its pairing key, can message agents, which is the same as running commands on this Mac."
    );
    assert_eq!(
        said(&what_it_stops()),
        "It is for someone with your unlocked iPhone, or a copy of its pairing key. It doesn't stop a program on this Mac. A program running as you, an agent included, can act without it and can turn it off, and nothing here may show that it did."
    );
    assert_eq!(
        bold_of(&what_it_stops()),
        ["It doesn't stop a program on this Mac."]
    );
    assert_eq!(
        said(&off_for_now()),
        "Require Face ID could not be saved, so it is off only until Wiffletree restarts. Then what is stored counts again, and it may be on."
    );
    assert_eq!(RETRY, "Wiffletree doesn't try again by itself.");
    assert_eq!(
        said(&key_unread()),
        "Remote access isn't working: this Mac's key can't be read. Turn it off and on to try again, or restart Wiffletree. If macOS asks whether Wiffletree may use its key, answer it on this screen."
    );
    assert_eq!(
        REMOTE_ACCESS_THEN,
        "Turn on remote access first. Then set up Face ID for a device."
    );
    assert_eq!(
        CANNOT_TURN_ON,
        "This version of Wiffletree can't turn it on."
    );
}

/// Nothing the page or the Inbox says has it protect from a program on the Mac, or be safe.
#[test]
fn no_words_say_that_the_switch_protects_from_a_program_on_this_mac() {
    let sources = [
        include_str!("../control_words.rs"),
        include_str!("../settings/control.rs"),
        include_str!("../settings/control/cards.rs"),
        include_str!("../settings/control/rows.rs"),
        include_str!("../settings/control/sheets.rs"),
    ];
    for source in sources {
        let drawn = source
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"));
        for line in drawn {
            let low = line.to_lowercase();
            for word in [
                "secure",
                "safe ",
                "safely",
                "guarantee",
                "malware",
                "attacker",
                "hacker",
            ] {
                assert!(!low.contains(word), "{word}: {line}");
            }
            // The one use of it says how little it does.
            let protects = low.replace("the iphone's check protects little", "");
            assert!(!protects.contains("protect"), "{line}");
            if low.contains("program on this mac") || low.contains("program running") {
                let known = [
                    "doesn't stop a program on this mac",
                    "and so can a program on this mac",
                    "can act without it and can turn it off",
                ];
                assert!(known.iter().any(|known| low.contains(known)), "{line}");
            }
        }
    }
}

#[test]
fn why_it_is_on_is_said_for_each_problem() {
    for (problem, why) in [
        (Missing, "its saved setting is missing"),
        (
            NotSealed,
            "its saved setting is damaged, or doesn't fit this Mac",
        ),
        (Unreadable, "its saved setting can't be read"),
    ] {
        assert_eq!(
            said(&on_because(problem)),
            format!(
                "On because {why}. You may not have turned it on. Damage can do this, and so can a program on this Mac."
            )
        );
    }
    assert_eq!(
        what_works(true),
        "Paired devices can read. Changes need Face ID, or a device set to Not required. This Mac's own app works as always."
    );
    assert_eq!(what_works(false), "This Mac's own app works as always.");
    let anew = "Didn't want it? Turn it off here. That writes the setting anew.";
    let again = " To have it on with the setting written anew, turn it off and then on again, which needs a recovery code.";
    for problem in [Missing, NotSealed] {
        assert_eq!(turn_it_off(problem, true), format!("{anew}{again}"));
        assert_eq!(turn_it_off(problem, false), anew);
    }
    for available in [true, false] {
        assert_eq!(
            turn_it_off(Unreadable, available),
            "Didn't want it? Turn it off here. If that can't be saved, it is off only until Wiffletree restarts."
        );
    }
}

#[test]
fn what_stands_where_the_switch_is_follows_from_what_the_host_says() {
    let cases: Vec<(&str, ControlAccess, Mac, Shown)> = vec![
        ("M2d", access(false, &[robin(true)]), ON_MAC, Shown::Off),
        (
            "M2d, remote access off",
            access(false, &[robin(true)]),
            OFF_MAC,
            Shown::Off,
        ),
        ("M3", access(true, &[robin(true)]), ON_MAC, Shown::On),
        (
            "M7",
            access(false, &[old(), spare()]),
            ON_MAC,
            Shown::Next(Next::SetUp(vec![of(&old())])),
        ),
        (
            "M7d",
            access(false, &[old()]),
            OFF_MAC,
            Shown::Next(Next::RemoteAccess),
        ),
        (
            "M7b",
            access(false, &[robin(false), travel(false)]),
            ON_MAC,
            Shown::Next(Next::MakeCode(WithoutCode {
                by_face: vec![of(&robin(false))],
                exempt: vec![of(&travel(false))],
            })),
        ),
        (
            "M11",
            problem(true, Missing, &[]),
            ON_MAC,
            Shown::OnBecause(Missing),
        ),
        (
            "M11b",
            problem(true, NotSealed, &[]),
            ON_MAC,
            Shown::OnBecause(NotSealed),
        ),
        (
            "M11d",
            problem(true, NotSealed, &[]),
            OFF_MAC,
            Shown::OnBecause(NotSealed),
        ),
        (
            "M12",
            problem(true, Unreadable, &[old()]),
            UNREAD,
            Shown::OnBecause(Unreadable),
        ),
        (
            "M12, with nothing",
            access(false, &[old()]),
            UNREAD,
            Shown::Nothing,
        ),
        (
            "M10",
            problem(false, NotSaved, &[robin(true)]),
            ON_MAC,
            Shown::OffForNow {
                switch: true,
                retry: true,
                next: None,
            },
        ),
        (
            "M10c",
            problem(false, NotSaved, &[old()]),
            UNREAD,
            Shown::OffForNow {
                switch: false,
                retry: false,
                next: None,
            },
        ),
        (
            "M10b, remote access off",
            problem(false, NotSaved, &[old()]),
            OFF_MAC,
            Shown::OffForNow {
                switch: false,
                retry: true,
                next: Some(Next::RemoteAccess),
            },
        ),
        (
            "M10 in a release",
            gated(problem(false, NotSaved, &[robin(true)])),
            ON_MAC,
            Shown::OffForNow {
                switch: false,
                retry: true,
                next: None,
            },
        ),
        (
            "M18",
            gated(access(true, &[robin(true)])),
            ON_MAC,
            Shown::On,
        ),
        (
            "M18b",
            gated(access(false, &[robin(true)])),
            ON_MAC,
            Shown::Unavailable,
        ),
        (
            "M18b, exempt",
            gated(access(false, &[laptop()])),
            ON_MAC,
            Shown::Unavailable,
        ),
        (
            "a release with nothing",
            gated(access(false, &[old()])),
            ON_MAC,
            Shown::Nothing,
        ),
        (
            "a release on because",
            gated(problem(true, Missing, &[])),
            OFF_MAC,
            Shown::OnBecause(Missing),
        ),
    ];
    for (name, access, mac, expected) in cases {
        assert_eq!(shown(&access, mac), expected, "{name}");
    }
    let bare = Mac {
        has_devices: false,
        ..OFF_MAC
    };
    assert_eq!(shown(&access(false, &[]), bare), Shown::Nothing);
    // A View only device's key and code are no key and code.
    let lowered = ControlDevice {
        level: ViewOnly,
        ..robin(true)
    };
    let shown = shown(&access(false, &[lowered]), ON_MAC);
    assert_eq!(shown, Shown::Next(Next::SetUp(vec![])));
}

fn denied(what: ControlUnsaved) -> ControlDevice {
    ControlDevice {
        not_saved: vec![what],
        ..old()
    }
}

/// Whatever of it was not saved, it is not offered as one to set up or to choose for.
#[test]
fn a_denied_device_is_offered_nothing_that_gives() {
    use ControlUnsaved::{Exemption, Key, Level, Row};
    for what in [Key, Exemption, Level, Row] {
        let off = access(false, &[denied(what)]);
        let next = shown(&off, ON_MAC);
        assert_eq!(next, Shown::Next(Next::SetUp(vec![])), "{what:?}");
        assert_eq!(choices(&off, |_| false), [], "{what:?}");
        let on = access(true, &[denied(what)]);
        assert!(
            matches!(codes(&on, ON_MAC), Codes::None { set_up, .. } if set_up.is_empty()),
            "{what:?}"
        );
        let around = Around {
            access: &on,
            mac: ON_MAC,
            exempt_unsaved: true,
            code_unseen: true,
            left: None,
        };
        let cell = cell(on.devices.first(), &around);
        let reads_only = [Line::Text("Reads only".into())];
        assert_eq!(cell.text, "No key", "{what:?}");
        assert_eq!(cell.lines, reads_only, "{what:?}");
    }
}

#[test]
fn the_row_says_what_a_device_has_and_offers_what_is_not_refused() {
    struct Row {
        name: &'static str,
        access: ControlAccess,
        mac: Mac,
        text: &'static str,
        lines: Vec<Line>,
    }
    let text = |text: &str| Line::Text(text.into());
    let made = || text("Recovery code made");
    let key = "Key 3f2a·91c0";
    let no_code = || Line::Bold("No recovery code");
    let rows = vec![
        Row {
            name: "robinReady",
            access: access(false, &[robin(true)]),
            mac: ON_MAC,
            text: key,
            lines: vec![
                made(),
                Line::Acts(vec![Act::MakeNewCode]),
                Line::Acts(vec![Act::SetUpAgain]),
                Line::Acts(vec![Act::Exempt, Act::Forget]),
            ],
        },
        Row {
            name: "robinNoCode",
            access: access(true, &[robin(false)]),
            mac: ON_MAC,
            text: key,
            lines: vec![
                no_code(),
                Line::Acts(vec![Act::MakeCode]),
                Line::Acts(vec![Act::SetUpAgain]),
                Line::Acts(vec![Act::Exempt, Act::Forget]),
            ],
        },
        Row {
            name: "robinNone",
            access: access(false, &[old()]),
            mac: ON_MAC,
            text: "No key",
            lines: vec![Line::Acts(vec![Act::SetUp])],
        },
        Row {
            name: "robinUnreachable",
            access: access(false, &[old()]),
            mac: OFF_MAC,
            text: "No key",
            lines: vec![],
        },
        Row {
            name: "old",
            access: access(true, &[old()]),
            mac: ON_MAC,
            text: "No key",
            lines: vec![
                text("Reads only"),
                Line::Acts(vec![Act::SetUp, Act::Exempt]),
            ],
        },
        Row {
            name: "laptop",
            access: access(true, &[laptop()]),
            mac: ON_MAC,
            text: "Not required",
            lines: vec![
                text("Full Control with no face"),
                Line::Acts(vec![Act::Require]),
            ],
        },
        Row {
            name: "exemptCode",
            access: access(true, &[travel(true)]),
            mac: ON_MAC,
            text: "Not required",
            lines: vec![
                text(key),
                text("Full Control with no face"),
                made(),
                Line::Acts(vec![Act::MakeNewCode]),
                Line::Acts(vec![Act::SetUpAgain]),
                Line::Acts(vec![Act::Require, Act::Forget]),
            ],
        },
        Row {
            name: "exemptOffNoCode",
            access: access(false, &[travel(false)]),
            mac: ON_MAC,
            text: "Not required",
            lines: vec![
                text(key),
                no_code(),
                Line::Acts(vec![Act::MakeCode]),
                Line::Acts(vec![Act::SetUpAgain]),
                Line::Acts(vec![Act::Require, Act::Forget]),
            ],
        },
        Row {
            name: "tablet",
            access: access(true, &[spare()]),
            mac: ON_MAC,
            text: "View only",
            lines: vec![],
        },
        Row {
            name: "M11c",
            access: problem(true, Unreadable, &[old()]),
            mac: ON_MAC,
            text: "No key found",
            lines: vec![],
        },
        Row {
            name: "M12",
            access: problem(true, Unreadable, &[robin(true)]),
            mac: UNREAD,
            text: "Can't be told now",
            lines: vec![],
        },
        Row {
            name: "M18",
            access: gated(access(true, &[robin(true)])),
            mac: ON_MAC,
            text: key,
            lines: vec![made(), Line::Acts(vec![Act::Forget])],
        },
    ];
    for row in rows {
        let around = Around {
            access: &row.access,
            mac: row.mac,
            exempt_unsaved: false,
            code_unseen: false,
            left: None,
        };
        let cell = cell(row.access.devices.first(), &around);
        assert_eq!(
            (cell.text.as_str(), cell.lines),
            (row.text, row.lines),
            "{}",
            row.name
        );
    }
}

#[test]
fn the_row_says_what_is_left_of_a_check_and_what_was_not_saved() {
    let access = access(true, &[robin(true), old()]);
    let row = |device: usize, exempt_unsaved, left| {
        let around = Around {
            access: &access,
            mac: ON_MAC,
            exempt_unsaved,
            code_unseen: false,
            left,
        };
        cell(access.devices.get(device), &around)
    };
    for (left, text) in [
        (150_000, "Checked, 3 min left"),
        (1, "Checked, 1 min left"),
        (300_000, "Checked, 5 min left"),
    ] {
        let line = Line::Text(text.into());
        assert_eq!(row(0, false, Some(left)).lines[0], line);
    }
    let over = row(0, false, Some(0));
    assert_eq!(over.lines[0], Line::Text("Recovery code made".into()));
    let unsaved = row(1, true, None);
    assert_eq!(unsaved.text, "Not required was not saved");
    assert_eq!(
        unsaved.lines,
        [
            Line::Text("No key".into()),
            Line::Text("Reads only".into()),
            Line::Acts(vec![Act::ExemptAgain]),
        ]
    );
    let labels = [
        (Act::SetUp, "Set up Face ID…"),
        (Act::SetUpAgain, "Set up again…"),
        (Act::MakeCode, "Make a recovery code…"),
        (Act::MakeNewCode, "Make a new code…"),
        (Act::Exempt, "Not required…"),
        (Act::ExemptAgain, "Try again"),
        (Act::Require, "Require it again"),
        (Act::Forget, "Forget key…"),
    ];
    for (act, label) in labels {
        assert_eq!(act.label(), label);
    }
}

#[test]
fn what_is_said_of_recovery_codes_while_it_is_on() {
    let codes = |access: &ControlAccess| codes(access, ON_MAC);
    let lacking = |by_face: &[ControlDevice], exempt: &[ControlDevice]| WithoutCode {
        by_face: by_face.iter().map(of).collect(),
        exempt: exempt.iter().map(of).collect(),
    };
    assert_eq!(codes(&access(true, &[robin(true), old()])), Codes::AllMade);
    assert_eq!(
        codes(&access(true, &[robin(false), travel(false), work(true)])),
        Codes::Lacking(lacking(&[robin(false)], &[travel(false)]))
    );
    assert_eq!(
        codes(&access(true, &[robin(false), travel(false)])),
        Codes::None {
            lacking: lacking(&[robin(false)], &[travel(false)]),
            set_up: vec![],
        }
    );
    assert_eq!(
        codes(&access(true, &[old()])),
        Codes::None {
            lacking: WithoutCode::default(),
            set_up: vec![of(&old())],
        }
    );
    let quiet = [
        access(true, &[spare()]),
        access(false, &[robin(false)]),
        gated(access(true, &[robin(false)])),
        problem(true, Missing, &[robin(false)]),
    ];
    for access in quiet {
        assert_eq!(codes(&access), Codes::AllMade, "{access:?}");
    }
    assert_eq!(
        said(&no_code(&of(&robin(false)), false)),
        "Robin's iPhone (6d23aaa2) has no recovery code. Face ID works as before. If its faces change, only Screen Sharing brings its Control back."
    );
    assert_eq!(
        said(&no_code(&of(&travel(false)), true)),
        "Travel iPhone (e07b52c4) has no recovery code. It is set to Not required, so it needs no face. A recovery code is for its Face ID key."
    );
    assert_eq!(NO_CODE_TITLE, "No device has a recovery code");
    assert_eq!(
        NO_CODE,
        "Face ID works as before. If you turn Require Face ID off, it needs a code to go on again."
    );
    assert_eq!(
        said(&none_has_code(&of(&robin(false)), false)),
        "Robin's iPhone (6d23aaa2). If its faces change, only Screen Sharing brings its Control back."
    );
    assert_eq!(
        said(&needs_no_face(&of(&travel(false)))),
        "Travel iPhone (e07b52c4). It is set to Not required, so it needs no face. A recovery code is for its Face ID key."
    );
}

#[test]
fn who_has_control_with_no_face_is_named() {
    let said_of =
        |devices: &[ControlDevice]| exempt_devices(&access(true, devices)).map(|r| said(&r));
    assert_eq!(said_of(&[robin(true), old()]), None);
    assert_eq!(
        said_of(&[travel(true), laptop()]).unwrap(),
        "Travel iPhone (e07b52c4) and MacBook Air (a7c35d18) have Control with no face. Anyone using one of them, or with a copy of its pairing key, has it too."
    );
    assert_eq!(
        said_of(&[laptop()]).unwrap(),
        "MacBook Air (a7c35d18) has Control with no face. Anyone using it, or with a copy of its pairing key, has it too."
    );
}

#[test]
fn turning_it_off_asks_by_what_is_so() {
    let asks = |access: &ControlAccess, mac| {
        let question = turn_off(access, mac);
        assert_eq!(
            question.asks.text().0,
            "Turn off Require Face ID for Control?"
        );
        assert_eq!(question.act, "Turn off");
        said(&question.explains)
    };
    let on = access(true, &[robin(true)]);
    assert_eq!(
        asks(&on, ON_MAC),
        "Every Control device, and anyone with a copy of its pairing key, can then change things here with no face. Keys and recovery codes stay. To turn it on again needs at least one device with a key and a recovery code."
    );
    assert_eq!(
        asks(&on, OFF_MAC),
        "Once remote access works, every Control device, and anyone with a copy of its pairing key, can then change things here with no face. Keys and recovery codes stay. To turn it on again needs at least one device with a key and a recovery code."
    );
    assert_eq!(
        asks(&on, UNREAD),
        "If this Mac's key still can't be read, it is off only until Wiffletree restarts. Once remote access works, every Control device, and anyone with a copy of its pairing key, can then change things here with no face."
    );
    assert_eq!(
        asks(&gated(on), ON_MAC),
        "Every Control device, and anyone with a copy of its pairing key, can then change things here with no face. Keys and recovery codes stay. This version of Wiffletree can't turn it on again."
    );
}

#[test]
fn turning_it_on_lists_each_device_and_says_what_it_does_not_stop() {
    let devices = [
        robin(true),
        work(false),
        travel(false),
        laptop(),
        old(),
        spare(),
    ];
    let listed: Vec<_> = choices(&access(false, &devices), |_| false)
        .into_iter()
        .map(|choice| {
            (
                choice.device.name.name.clone(),
                choice.caption,
                choice.standing,
            )
        })
        .collect();
    let row = |name: &str, caption: &str, standing| (name.into(), caption.into(), standing);
    assert_eq!(
        listed,
        [
            row(
                "Robin's iPhone",
                "Key 3f2a·91c0 · recovery code made",
                FaceId
            ),
            row("Work iPhone", "Key 3f2a·91c0 · no recovery code", FaceId),
            row(
                "Travel iPhone",
                "Key 3f2a·91c0 · no recovery code",
                NotRequired
            ),
            row("MacBook Air", "Control · no key", NotRequired),
            row("Old iPhone", "Control · no key", NoKey),
        ]
    );
    assert_eq!(TURN_ON, "Require Face ID for Control?");
    assert_eq!(
        TURN_ON_CHOOSE,
        "Devices without an allowed key can only read until you allow one here. Choose any that shouldn't need it."
    );
    let warned: Vec<_> = turn_on_warnings(&access(false, &devices))
        .iter()
        .map(said)
        .collect();
    assert_eq!(
        warned,
        [
            "What it doesn't stop. It is for someone with your unlocked iPhone, or a copy of its pairing key. It doesn't stop a program on this Mac. A program running as you, an agent included, can act without it and can turn it off, and nothing here may show that it did.",
            "Not required leaves the door open. Anyone using that device, or with a copy of its pairing key, can run agents here with no face.",
            "Work iPhone (b81f04c9) has no recovery code. If its faces change while this is on, only Screen Sharing brings its Control back.",
            "Travel iPhone (e07b52c4) has no recovery code. It is set to Not required, so it needs no face. A recovery code is for its Face ID key.",
            "Keep this session open until the iPhone has sent one message.",
        ]
    );
    let off = still_off();
    assert_eq!(
        (
            off.asks.text().0.as_str(),
            said(&off.explains).as_str(),
            off.act
        ),
        (
            "Require Face ID could not be saved, so it is still off",
            "Nothing changed for any device.",
            "Try again"
        )
    );
    assert_eq!(
        REFUSED_AT_THE_CLICK,
        "The code was used, or went with its key, while this page was open. Require Face ID is still off. Nothing else changed for any device."
    );
}

#[test]
fn what_takes_away_asks_in_its_own_words() {
    let name = "Robin's iPhone 6d23aaa2";
    for (take, asks, explains, act) in [
        (
            Take::Forget,
            format!("Forget the Face ID key of {name}?"),
            "Its recovery code goes with it, and Screen Sharing is then the only way back: set up Face ID again here. While Require Face ID is on, the iPhone can then only read, unless it is set to Not required. It stays paired, and Terminal isn't changed.",
            "Forget key",
        ),
        (
            Take::ViewOnly,
            format!("Change {name} to View only?"),
            "Its key goes, and its recovery code if it has one. Not required goes too, if it was set. It can then only read. To undo it, set Control and set up Face ID again.",
            "View only",
        ),
        (
            Take::Remove,
            format!("Remove {name}?"),
            "Its pairing and key go, and its recovery code if it has one. To undo it, pair again and set up Face ID again.",
            "Remove",
        ),
        (
            Take::Exempt,
            format!("Set {name} to Not required?"),
            "Anyone using it, or with a copy of its pairing key, can run agents here with no face, so the iPhone's check protects little. The Inbox then says that this was done.",
            "Not required",
        ),
    ] {
        let question = question(take, &of(&robin(true)));
        assert_eq!(question.asks.text().0, asks);
        assert_eq!(
            (said(&question.explains).as_str(), question.act),
            (explains, act)
        );
    }
    assert_eq!(
        NOTHING_CHANGED,
        "Nothing was changed. It could not be saved."
    );
}

#[test]
fn what_was_not_saved_says_what_is_so_until_the_restart_and_after_it() {
    let name = "Robin's iPhone 6d23aaa2";
    let key_kept = "Its key could not be deleted: it is refused only until Wiffletree restarts.";
    let no_face = "After a restart Not required may count again, with no face.";
    let lowered = |key: bool, exemption: bool| {
        let mut lines = vec![
            "It counts as View only, but only until Wiffletree restarts. It keeps trying to save it.",
            "After a restart it may have Control again.",
        ];
        lines.extend(key.then_some(key_kept));
        lines.extend(exemption.then_some(no_face));
        (
            Unsaved::ViewOnly { key, exemption },
            format!("Changing {name} to View only was not saved"),
            lines,
            "View only again",
            None,
        )
    };
    let kept = |key, exemption| {
        let of_key = [
            key_kept,
            "The key may still be stored. It counts again only if you set Control.",
        ];
        let of_exemption = [
            "Not required could not be deleted: it counts for nothing, but only until Wiffletree restarts.",
            "Not required may still be stored. If you set Control after a restart, it needs no face.",
        ];
        let mut lines = vec![];
        lines.extend(of_key.into_iter().filter(|_| key));
        lines.extend(of_exemption.into_iter().filter(|_| exemption));
        (
            Unsaved::Kept { key, exemption },
            format!("{name} is View only."),
            lines,
            "View only again",
            None,
        )
    };
    let removed = |exemption: bool| {
        let mut lines = vec![
            "It counts as unpaired, but only until Wiffletree restarts. It keeps trying to save it.",
            "After a restart it may be paired again, with what it had.",
        ];
        lines.extend(exemption.then_some(no_face));
        (
            Unsaved::Remove { exemption },
            format!("Removing {name} was not saved"),
            lines,
            "Remove again",
            None,
        )
    };
    for (what, title, lines, again, remove) in [
        (
            Unsaved::Forget,
            format!("Forgetting the key of {name} was not saved"),
            vec![
                "The key is refused only until Wiffletree restarts. It keeps trying to save it.",
                "After a restart it may count again, with its face.",
            ],
            "Forget it again",
            Some("Remove this iPhone…"),
        ),
        (
            Unsaved::Exemption,
            format!("Requiring Face ID again for {name} was not saved"),
            vec![
                "Not required doesn't count for it, and a key it has doesn't either, but only until Wiffletree restarts. It keeps trying to save it.",
                no_face,
            ],
            "Require it again",
            Some("Remove this device…"),
        ),
        lowered(false, false),
        lowered(true, false),
        lowered(false, true),
        lowered(true, true),
        kept(true, false),
        kept(false, true),
        kept(true, true),
        removed(false),
        removed(true),
    ] {
        assert_eq!(what.title(&of(&robin(true))).text().0, title);
        assert_eq!(what.lines(), lines);
        assert_eq!((what.again(), what.remove()), (again, remove));
    }
    // The host's own word is not true of a forgotten key while the switch is off.
    let key_kept = Unsaved::Kept {
        key: true,
        exemption: true,
    };
    for what in [Unsaved::Forget, key_kept] {
        assert!(!what.lines().join(" ").contains("access is refused"));
    }
}

/// What could not be read is not told as off, or as nothing.
#[test]
fn unknown_is_not_drawn_as_off() {
    let unknown = Mac {
        known: false,
        current: true,
        remote_on: false,
        key_unread: false,
        key_known: false,
        has_devices: false,
    };
    for on in [access(true, &[]), problem(true, Missing, &[])] {
        for on in [on.clone(), gated(on)] {
            assert_eq!(turn_off(&on, unknown), turn_off(&on, ON_MAC));
        }
    }
    assert!(unknown.may_be_reached() && ON_MAC.may_be_reached());
    assert!(!OFF_MAC.may_be_reached() && !UNREAD.may_be_reached());
    let off = access(false, &[]);
    assert_eq!(shown(&off, unknown), Shown::Off);
    assert_eq!(shown(&gated(off), unknown), Shown::Unavailable);
    let for_now = Shown::OffForNow {
        switch: false,
        retry: true,
        next: None,
    };
    assert_eq!(shown(&problem(false, NotSaved, &[]), unknown), for_now);
}

#[test]
fn a_code_that_was_not_seen_is_said_on_its_device_s_row_with_the_way_to_another() {
    for device in [robin(true), robin(false), travel(true), travel(false)] {
        let access = access(true, &[device]);
        let around = Around {
            access: &access,
            mac: ON_MAC,
            exempt_unsaved: false,
            code_unseen: true,
            left: None,
        };
        let lines = cell(access.devices.first(), &around).lines;
        // Where the host says that none was made, none was.
        let made = access.devices[0].code_made;
        let lost = lines.contains(&Line::Text(CODE_LOST.into()));
        assert_eq!(lost, made, "{lines:?}");
        assert_eq!(lines.contains(&Line::Bold("No recovery code")), !made);
        assert_eq!(lines.contains(&Line::Acts(vec![Act::MakeNewCode])), made);
        assert_eq!(lines.contains(&Line::Acts(vec![Act::MakeCode])), !made);
        assert!(!lines.contains(&Line::Text("Recovery code made".into())));
        let chosen = choices(&access, |id| id == access.devices[0].device_id);
        let code = if made { CODE_LOST } else { "no recovery code" };
        let name = key_name(access.devices[0].key_id.as_deref().unwrap());
        assert_eq!(chosen[0].caption, format!("{name} · {code}"));
    }
}

/// The host's key tells a device's, whatever remote access and the switch are. A host that has
/// read none because it keeps nothing has none to tell.
#[test]
fn a_key_that_can_t_be_told_is_not_told_as_none() {
    let cell = |access: &ControlAccess, mac| {
        let around = Around {
            access,
            mac,
            exempt_unsaved: false,
            code_unseen: false,
            left: None,
        };
        cell(access.devices.first(), &around).text
    };
    for remote_on in [false, true] {
        let read = Mac {
            remote_on,
            ..ON_MAC
        };
        let unread = Mac {
            key_unread: remote_on,
            key_known: false,
            ..read
        };
        for (what, required, text) in [
            (NotSaved, false, "No key"),
            (Unreadable, true, "No key found"),
        ] {
            let access = problem(required, what, &[old()]);
            assert_eq!(cell(&access, unread), "Can't be told now", "{what:?}");
            assert_eq!(cell(&access, read), text, "{what:?}");
            assert!(read.tells_keys(&access) && !unread.tells_keys(&access));
        }
        let not_saved = problem(false, NotSaved, &[old()]);
        let shown = shown(&not_saved, unread);
        assert!(matches!(
            shown,
            Shown::OffForNow {
                switch: false,
                next: None,
                ..
            }
        ));
        let asks = said(&turn_off(&problem(true, Unreadable, &[old()]), unread).explains);
        assert!(
            asks.starts_with("If this Mac's key still can't be read"),
            "{asks}"
        );
    }
    let nothing = Mac {
        key_known: false,
        ..OFF_MAC
    };
    let off = access(false, &[old()]);
    assert_eq!(cell(&off, nothing), "No key");
    assert_eq!(shown(&off, nothing), Shown::Next(Next::RemoteAccess));
}

/// Every combination of what the host can list, with and without the row saying View only.
#[test]
fn the_cards_follow_from_exactly_what_the_host_lists() {
    use ControlUnsaved::{Exemption, Key, Level, Row};
    let all = [Key, Exemption, Level, Row];
    for picked in 0..16 {
        let listed: Vec<_> = (0..4)
            .filter(|at| picked >> at & 1 == 1)
            .map(|at| all[at])
            .collect();
        let has = |what| listed.contains(&what);
        let (key, exemption) = (has(Key), has(Exemption));
        for view_only in [false, true] {
            let expected = match (has(Row), has(Level), view_only, key, exemption) {
                (true, ..) => vec![Unsaved::Remove { exemption }],
                (_, true, ..) => vec![Unsaved::ViewOnly { key, exemption }],
                (.., false, false) => vec![],
                (_, _, true, ..) => vec![Unsaved::Kept { key, exemption }],
                (.., true, false) => vec![Unsaved::Forget],
                (.., false, true) => vec![Unsaved::Exemption],
                (.., true, true) => vec![Unsaved::Forget, Unsaved::Exemption],
            };
            let cards = Unsaved::of(&listed, view_only);
            assert_eq!(cards, expected, "{listed:?}, view only: {view_only}");
        }
    }
}

#[test]
fn the_titles_and_buttons_of_the_page() {
    let name = "Robin's iPhone 6d23aaa2";
    let device = of(&robin(true));
    for (title, words) in [
        (set_up_title(&device), format!("Set up Face ID for {name}")),
        (code_used(&device), format!("The code was used for {name}")),
        (
            what_does_it_say(&device),
            format!("The code was used for {name}. What does the iPhone in your hand say?"),
        ),
        (
            another_key_title(&device),
            format!("Another key was offered with the code for {name}"),
        ),
        (is_set_up(&device), format!("Face ID is set up for {name}")),
        (face_id_for(&device), format!("Face ID for {name}")),
        (
            nothing_allowed(&device),
            format!("Nothing was allowed for {name}"),
        ),
        (
            no_code_made(&device),
            format!("No recovery code was made for {name}"),
        ),
    ] {
        assert_eq!(title.text().0, words);
    }
    assert_eq!(allow("Studio Mac"), "It says Studio Mac has its key, Allow");
    for (drawn, words) in [
        (TITLE, "Require Face ID for Control"),
        (REMOTE_TITLE, "Let other devices use this Mac's Wiffletree"),
        (CHOOSE_DEVICE, "Choose a device…"),
        (SAVE_AS_OFF, "Try to save it as off"),
        (OFF_WORD, "Off"),
        (REMOVE, "Remove"),
        (REMOVE_IPHONE, "Remove this iPhone…"),
        (DECLINE, "Decline"),
        (CANCEL, "Cancel"),
        (CLOSE, "Close"),
        (NEW_CODE, "New code"),
        (SHOW_NEW_CODE, "Show a new code"),
        (SCAN, "Scan this with that iPhone"),
        (REQUIRE, "Require Face ID"),
        (READ_ONLY, "Read only"),
        (NOT_REQUIRED, "Not required"),
        (FACE_ID, "Face ID"),
        (SAVED_IT, "I saved it"),
        (NOT_PAIRED, "Not paired"),
        (
            HIDDEN,
            "The code is hidden while this app is driven for testing.",
        ),
        (
            CODE_LOST,
            "A recovery code may have been made, and can't be shown. Make a new code.",
        ),
    ] {
        assert_eq!(drawn, words);
    }
}

#[test]
fn what_keeps_the_switch_off_is_told_by_the_host_s_whole_sentence() {
    let device = of(&robin(true));
    for (first, title, label) in [
        (
            NeedsFirst::FaceId,
            "Set up Face ID for a device first",
            "Set up Robin's iPhone (6d23aaa2)…",
        ),
        (
            NeedsFirst::RecoveryCode,
            "Make a recovery code for a device first",
            "Make one for Robin's iPhone (6d23aaa2)…",
        ),
    ] {
        assert_eq!(
            (first.title(), first.label(&device).as_str()),
            (title, label)
        );
        assert_eq!(NeedsFirst::of(title), Some(first));
        assert_eq!(NeedsFirst::of(&format!("{title}: full")), None);
    }
    assert_eq!(NeedsFirst::of(SWITCH_STILL_OFF), None);
}

/// A sentence, or a button's word, that a view has of its own is in no test here.
#[test]
fn the_views_have_no_words_of_their_own() {
    let views = [
        include_str!("../settings/control.rs"),
        include_str!("../settings/control/cards.rs"),
        include_str!("../settings/control/rows.rs"),
        include_str!("../settings/control/sheets.rs"),
    ];
    for line in views.into_iter().flat_map(str::lines) {
        let code = line.trim_start();
        if code.starts_with("//") {
            continue;
        }
        for text in code.split('"').skip(1).step_by(2) {
            let word = text.trim_start_matches(['{', '}', ' ']);
            assert!(!word.starts_with(char::is_uppercase), "{line}");
        }
    }
}

#[test]
fn the_setup_card_s_words() {
    assert_eq!(
        scan_where("Studio Mac"),
        "In Wiffletree on the iPhone: Settings › Studio Mac › Set up Face ID. The code works once, only for that iPhone, and only while this shows. Anyone who sees this screen can scan it."
    );
    assert_eq!(
        OWN_SCREEN,
        "A phone can't scan its own screen. If that iPhone shows this Mac, show it on another screen too."
    );
    assert_eq!(
        CANNOT_TELL,
        "This Mac can't tell whether the key needs a face. It trusts the app you set up."
    );
    assert_eq!(
        said(&replaces()),
        "Allowing a new key replaces this iPhone's key and ends its recovery code. Until you allow it, the key and the code stay as they are."
    );
    assert_eq!(
        wait(4),
        "Read what the iPhone in your hand says. In 4 seconds you're asked about it here."
    );
    assert_eq!(
        wait(1),
        "Read what the iPhone in your hand says. In 1 second you're asked about it here."
    );
    let used_up = "something else may have this iPhone's pairing key: remove the iPhone, pair it again, and treat this Mac as possibly compromised.";
    let [yes, no] = phone_says("Studio Mac");
    assert_eq!(said(&yes), "\"Studio Mac has this iPhone's key\"\nAllow.");
    assert_eq!(
        said(&no),
        format!(
            "\"This code was already used\", or anything else\nDecline. If it says already used, {used_up}"
        )
    );
    assert_eq!(
        another_key(),
        format!(
            "Nothing can be allowed with this code. Decline. If the iPhone says already used, {used_up}"
        )
    );
    let request = TerminalRequest {
        key_id: "3f2a91c0".repeat(8),
        address: "192.0.2.14".into(),
        asked_at: 10_000,
        allow_at: 16_000,
        another_key: false,
    };
    assert_eq!(
        used(&request, 20_000),
        "Used 10 seconds ago from 192.0.2.14. Its key is 3f2a·91c0…"
    );
    assert_eq!(
        NOT_ALLOWED_UNSAVED,
        "It could not be saved. A key and a recovery code this iPhone already had are as they were. The request is gone."
    );
    assert_eq!(
        NEXT_CODE,
        "Next, make its recovery code. Without one, after a change of faces it is set up again here."
    );
}

#[test]
fn the_recovery_code_s_words() {
    let device = of(&robin(false));
    assert_eq!(
        save_code(&device).text().0,
        "Save the recovery code for Robin's iPhone 6d23aaa2"
    );
    assert_eq!(
        CODE_IS_FOR,
        "If this iPhone's faces change, this gives it a new Face ID key here, from anywhere, once. It's shown only now."
    );
    assert_eq!(
        keep_code().each_ref().map(said),
        [
            "Keep it where your iPhone's passcode alone doesn't open it, such as on paper. Someone with this code and your iPhone, or a copy of its pairing key, can control your agents.",
            "Anyone who sees this screen can read it. It is for this iPhone on this Mac, and stops working if you forget its key, set it up again, change it to View only or remove it. It doesn't help with a replaced iPhone, and it doesn't restore Terminal.",
            "Once used, destroy it.",
        ]
    );
    assert_eq!(
        code_lines("7QK4-M2XD-9TVB-R0HC-W3NE-6YPA-ZG"),
        ["7QK4-M2XD-9TVB-R0HC", "W3NE-6YPA-ZG"]
    );
    let again = new_code(&device);
    assert_eq!(
        again.asks.text().0,
        "Make a new recovery code for Robin's iPhone 6d23aaa2?"
    );
    assert_eq!(
        said(&again.explains),
        "The code it has now stops working. Destroy it."
    );
    assert_eq!(again.act, "Make a new code");
    let failed = code_not_made(&device);
    assert_eq!(
        failed.asks.text().0,
        "No recovery code was made for Robin's iPhone 6d23aaa2"
    );
    assert_eq!(
        said(&failed.explains),
        "It could not be saved. A code made before is as it was."
    );
    assert_eq!(failed.act, "Try again");
}

#[test]
fn the_host_s_words_are_told_apart_and_shown_as_sentences() {
    assert_eq!(
        sentence("Turn on remote access first"),
        "Turn on remote access first."
    );
    assert_eq!(sentence("That is so."), "That is so.");
    assert_eq!(sentence(HOST_KEY_UNREAD), "This Mac's key can't be read.");
    assert!(was_not_stored(CONTROL_NOT_STORED) && is_not_saved(ACCESS_NOT_SAVED));
    assert!(a_new_code_helps(REQUEST_GONE));
    // An answer that holds one, as a device's name or another version of the host could have it.
    for whole in [
        CONTROL_NOT_STORED,
        ACCESS_NOT_SAVED,
        HOST_KEY_UNREAD,
        REQUEST_GONE,
    ] {
        for other in [
            format!("{whole}: full"),
            format!("{whole} needs Control to use Face ID for Control"),
            format!("No, {whole}"),
        ] {
            assert!(!was_not_stored(&other) && !is_not_saved(&other), "{other}");
            assert!(!a_new_code_helps(&other), "{other}");
            assert_eq!(sentence(&other), format!("{other}."));
        }
    }
    for refused in [
        "Turn on remote access first",
        "Taking access from this device was not saved. Do that again on Studio Mac first",
        "Face ID for Control is not available in this version of Wiffletree",
        "Robin's iPhone needs Control to use Face ID for Control",
    ] {
        assert!(!a_new_code_helps(refused), "{refused}");
    }
}

#[test]
fn what_is_not_allowed_is_said_and_counted() {
    assert_eq!(NOT_ALLOWED_TITLE, "Not allowed on this Mac");
    assert_eq!(
        NOT_ALLOWED,
        "They don't fit this Mac: it didn't allow them, they were damaged, or its key was made anew. They give nothing."
    );
    assert_eq!(more_not_allowed(0), None);
    assert_eq!(
        more_not_allowed(1).unwrap(),
        "1 more isn't listed. Remove these to see them."
    );
    assert_eq!(
        more_not_allowed(3).unwrap(),
        "3 more aren't listed. Remove these to see them."
    );
}

#[test]
fn each_of_the_seven_notes_has_its_own_words() {
    use chrono::TimeZone as _;
    let at = |d, h, m| {
        let local = chrono::Local
            .with_ymd_and_hms(2026, 11, d, h, m, 0)
            .unwrap();
        local.timestamp_millis()
    };
    let noted = |kind, name: &str, id: &str, at, more| {
        note(&ControlNote {
            id: "n".into(),
            kind,
            device_name: name.into(),
            short_id: id.into(),
            at,
            more,
        })
    };
    let robin = |kind| noted(kind, "Robin's\n iPhone\u{202e}", "6d23aaa2", 0, None);
    let recovered = robin(ControlChangeKind::Recovered);
    assert_eq!(
        said(&recovered),
        "A recovery code was used for Robin's iPhone (6d23aaa2), and gave it a new Face ID key. Destroy this code: if an older copy of Wiffletree's store came back, it would work again. Not you? Remove the device in Remote access."
    );
    assert_eq!(bold_of(&recovered), ["Destroy this code:"]);
    assert_eq!(
        said(&robin(ControlChangeKind::KeyAllowed)),
        "Face ID for Control was allowed on Robin's iPhone (6d23aaa2). Not you? Forget its key in Remote access."
    );
    assert_eq!(
        said(&noted(
            ControlChangeKind::Exempted,
            "MacBook Air",
            "a7c35d18",
            0,
            None
        )),
        "MacBook Air (a7c35d18) was set to Not required. While that is so, it needs no Face ID for Control. Not you? Look in Remote access."
    );
    assert_eq!(
        said(&noted(
            ControlChangeKind::RequiredOff,
            "",
            "",
            at(29, 14, 20),
            None
        )),
        "Require Face ID for Control was turned off at 14:20 on 29 Nov. If you didn't expect this, look in Remote access."
    );
    assert_eq!(
        said(&noted(
            ControlChangeKind::SwitchLost,
            "",
            "",
            at(30, 9, 38),
            None
        )),
        "Face ID was needed for Control from 09:38 on 30 Nov, because its setting was missing, damaged, didn't fit this Mac, or couldn't be read. You may not have turned it on. Remote access says what is so now, and turns it off."
    );
    let not_allowed = ControlChangeKind::NotAllowed;
    assert_eq!(
        said(&noted(not_allowed, "Old iPhone", "2e90d7a5", 0, None)),
        "Something in Wiffletree's store about Face ID for Old iPhone (2e90d7a5) is not allowed on this Mac, and gives it nothing. Damage, or this Mac's key made anew, can do this too."
    );
    assert_eq!(
        said(&noted(not_allowed, "", "", 0, Some(3))),
        "3 more entries in Wiffletree's store about Face ID are not allowed on this Mac, and give nothing."
    );
    assert_eq!(
        said(&noted(not_allowed, "", "", 0, Some(1))),
        "1 more entry in Wiffletree's store about Face ID is not allowed on this Mac, and gives nothing."
    );
    assert_eq!(
        said(&robin(ControlChangeKind::NotSaved)),
        "Taking Face ID for Control away from Robin's iPhone (6d23aaa2) was not saved. After Wiffletree restarts it may count again, and an exemption needs no face. Do it again in Remote access, or remove the device."
    );
    assert_eq!(
        said(&robin(ControlChangeKind::Unknown)),
        "Something about Face ID for Control changed. Look in Remote access."
    );
}
