//! A command that was on its way when its time, its connection or its device's access ended, and
//! every deadline to the millisecond.
use super::*;

#[test]
fn a_command_is_in_time_until_five_minutes_after_the_check_and_decided_when_it_is_run() {
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::enrolled(&mut rig, 1);
    assert_eq!(phone.change(&mut rig), needed());
    phone.check(&mut rig, &phone.line.clone());
    // It was sent in time, and time passes before the actor looks at it.
    rig.pass(CHECK_LIFE - MOMENT);
    assert_eq!(phone.change(&mut rig), runs());
    rig.pass(MOMENT);
    assert_eq!(phone.change(&mut rig), needed(), "late at five minutes");
}

/// Nothing ticks here, as nothing does while the Mac sleeps.
#[test]
fn a_check_ends_with_no_timer_to_end_it() {
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::enrolled(&mut rig, 1);
    let token = phone.check(&mut rig, &phone.line.clone());
    rig.pass(CHECK_LIFE);
    assert_eq!(phone.change(&mut rig), needed());
    let resumed = phone.resume(&mut rig, &phone.another(2), &token);
    assert_eq!(resumed, json!({"face_id_needed": {}}));
    let access = rig.host(json!({"type": "control_access"})).unwrap();
    let shown = |device: &&Value| device["device_id"] == phone.id().as_str();
    let devices = access["devices"].as_array().unwrap();
    assert_eq!(
        devices.iter().find(shown).unwrap()["ends_in_ms"],
        Value::Null
    );
}

#[test]
fn a_nonce_lives_sixty_seconds_for_one_check_on_its_own_connection() {
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    let needed = json!({"face_id_needed": {}});
    let line = phone.line.clone();
    let other = phone.another(2);
    let life = Duration::from_secs(60);
    for (what, wait, on, checks) in [
        ("in time", life - MOMENT, &line, true),
        ("late at 60 seconds", life, &line, false),
        ("on another connection", MOMENT, &other, false),
    ] {
        let nonce = phone.nonce(&mut rig, &line);
        let check = phone.signed(&rig, &nonce);
        rig.pass(wait);
        let answer = rig.answer(on, check.clone());
        assert_eq!(answer != needed, checks, "{what}: {answer}");
        if checks {
            assert_eq!(answer["checked"]["ends_in_ms"], 300_000);
            assert_eq!(rig.answer(on, check), needed, "{what}: sent again");
        }
    }
    // One at a time: the last takes the place of the one before.
    let first = phone.nonce(&mut rig, &line);
    let second = phone.nonce(&mut rig, &line);
    let check = phone.signed(&rig, &first);
    assert_eq!(rig.answer(&line, check), needed);
    let check = phone.signed(&rig, &second);
    assert_eq!(rig.answer(&line, check), needed, "any attempt spends it");
}

/// Any command that could be read as a check spends the nonce, also one the host does not get to.
#[test]
fn a_check_whose_fields_are_anything_spends_the_nonce() {
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    let line = phone.line.clone();
    for wrong in [
        json!({"type": "control_check", "nonce": "", "signature": ""}),
        json!({"type": "control_check", "nonce": "not base64!", "signature": "nor this!"}),
        json!({"type": "control_check", "nonce": BASE64.encode([1; 32]), "signature": "!"}),
    ] {
        let nonce = phone.nonce(&mut rig, &line);
        let check = phone.signed(&rig, &nonce);
        let refused = rig.answer(&line, wrong.clone());
        assert_eq!(refused, json!({"face_id_needed": {}}), "{wrong}");
        let late = rig.answer(&line, check);
        assert_eq!(late, json!({"face_id_needed": {}}), "{wrong}");
    }
    // The device's row cannot be read when the check comes.
    let nonce = phone.nonce(&mut rig, &line);
    let check = phone.signed(&rig, &nonce);
    let store = rig.store();
    let damage = |from, to| format!("ALTER TABLE devices RENAME COLUMN {from} TO {to}");
    store.execute_batch(&damage("level", "other")).unwrap();
    assert!(matches!(
        rig.ask(&line, check.clone()),
        Outcome::Refused(_, None)
    ));
    store.execute_batch(&damage("other", "level")).unwrap();
    assert_eq!(rig.answer(&line, check), json!({"face_id_needed": {}}));
    // Only a check does.
    let nonce = phone.nonce(&mut rig, &line);
    rig.answer(&line, json!({"type": "control_status"}));
    let resume = json!({"type": "control_resume", "resume_token": ""});
    rig.answer(&line, resume);
    rig.answer(&line, json!({"type": "terminal_status"}));
    let check = phone.signed(&rig, &nonce);
    let checked = rig.answer(&line, check);
    assert!(checked.get("checked").is_some(), "{checked}");
}

#[test]
fn one_connection_of_a_device_is_checked_and_a_resume_moves_it_and_extends_nothing() {
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::enrolled(&mut rig, 1);
    let (first, second) = (phone.line.clone(), phone.another(2));
    let on = |rig: &mut Rig, line: &Arc<DeviceConnection>| rig.ask(line, change());
    let token = phone.check(&mut rig, &first);
    assert_eq!(on(&mut rig, &first), runs());
    assert_eq!(on(&mut rig, &second), needed());
    rig.pass(Duration::from_secs(60));
    let resumed = phone.resume(&mut rig, &second, &token);
    assert_eq!(resumed["checked"]["resume_token"], token, "the same token");
    assert_eq!(resumed["checked"]["ends_in_ms"], 240_000);
    assert_eq!(on(&mut rig, &second), runs());
    assert_eq!(on(&mut rig, &first), needed(), "it moved");
    // The old connection's end comes after the resume.
    let closed = ToActor::Closed { connection: 1 };
    assert!(rig.actor.remote_message(closed).is_none());
    assert_eq!(on(&mut rig, &second), runs());
    let closed = ToActor::Closed { connection: 2 };
    assert!(rig.actor.remote_message(closed).is_none());
    assert_eq!(on(&mut rig, &second), needed(), "its own does end it");
    let third = phone.another(3);
    assert!(
        phone
            .resume(&mut rig, &third, &token)
            .get("checked")
            .is_some()
    );
    rig.pass(Duration::from_secs(240) - MOMENT);
    assert_eq!(on(&mut rig, &third), runs());
    let resumed = phone.resume(&mut rig, &third, &token);
    assert_eq!(resumed["checked"]["ends_in_ms"], 1);
    rig.pass(MOMENT);
    let late = phone.resume(&mut rig, &third, &token);
    assert_eq!(late, json!({"face_id_needed": {}}), "late at five minutes");
    assert_eq!(on(&mut rig, &third), needed());
    // A new check has a token of its own, which the last one's is not any more.
    let new = phone.check(&mut rig, &first);
    assert_ne!(new, token);
    let old = phone.resume(&mut rig, &second, &token);
    assert_eq!(old, json!({"face_id_needed": {}}));
    assert_eq!(on(&mut rig, &first), runs(), "and a wrong one ends nothing");
    phone.check(&mut rig, &second);
    assert_eq!(on(&mut rig, &first), needed(), "a check moves it too");
}

/// Resume and a command that follows without waiting: the actor takes them in order.
#[test]
fn a_token_is_no_other_devices_and_a_wrong_check_ends_no_right_one() {
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::enrolled(&mut rig, 1);
    let other = Phone::enrolled(&mut rig, 2);
    let token = phone.check(&mut rig, &phone.line.clone());
    let stolen = other.resume(&mut rig, &other.line.clone(), &token);
    assert_eq!(stolen, json!({"face_id_needed": {}}));
    assert_eq!(other.change(&mut rig), needed());
    let stranger = phone.another(3);
    for wrong in [
        json!({"type": "control_check", "nonce": "", "signature": ""}),
        json!({"type": "control_resume", "resume_token": ""}),
        json!({"type": "control_resume", "resume_token": BASE64.encode([0; 32])}),
    ] {
        rig.answer(&stranger, wrong.clone());
        rig.answer(&phone.line, wrong);
        assert_eq!(phone.change(&mut rig), runs());
    }
    let nonce = phone.nonce(&mut rig, &stranger);
    let check = other.signed(&rig, &nonce);
    assert_eq!(
        rig.answer(&stranger, check),
        json!({"face_id_needed": {}}),
        "another's signature"
    );
    assert_eq!(phone.change(&mut rig), runs());
    other.check(&mut rig, &other.line.clone());
    assert_eq!(phone.change(&mut rig), runs(), "each has its own");
    assert_eq!(other.change(&mut rig), runs());
}

#[test]
fn a_signature_is_for_its_own_label_action_nonce_host_and_device() {
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    let other = Phone::enrolled(&mut rig, 2);
    let line = phone.line.clone();
    let elsewhere = pairing::KeyPair::generate().unwrap();
    let (host, device) = (rig.key.id(), phone.id());
    let (c, t) = (CONTROL_SIGNATURE_LABEL, TERMINAL_SIGNATURE_LABEL);
    let (elsewhere, others) = (elsewhere.id(), other.id());
    for (what, label, action, host, device, subject, checks) in [
        ("right", c, "check", &host, &device, "", true),
        ("Terminal's label", t, "check", &host, &device, "", false),
        ("Terminal's open", t, "open", &host, &device, "", false),
        ("another action", c, "open", &host, &device, "", false),
        ("another host", c, "check", &elsewhere, &device, "", false),
        ("another device", c, "check", &host, &others, "", false),
        ("a subject", c, "check", &host, &device, "t", false),
    ] {
        let nonce = phone.nonce(&mut rig, &line);
        let message = face_id::signed_message(label, action, &nonce, host, device, subject);
        let signature = BASE64.encode(phone.face.sign(&message.unwrap()));
        let check = json!({"type": "control_check", "nonce": BASE64.encode(&nonce),
                           "signature": signature});
        let answer = rig.answer(&line, check);
        assert_eq!(answer.get("checked").is_some(), checks, "{what}");
    }
    // Over a nonce of its own making.
    phone.nonce(&mut rig, &line);
    let check = phone.signed(&rig, &[7; 32]);
    assert_eq!(rig.answer(&line, check), json!({"face_id_needed": {}}));
}

/// The same key for both, and both signed right: each nonce and token is in a place of its own.
#[test]
fn a_nonce_and_a_token_of_terminals_are_none_of_controls_or_the_reverse() {
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::enrolled(&mut rig, 1);
    let line = phone.line.clone();
    let now = rig.actor.terminals.now();
    let of_terminal = line.nonce.issue(now).unwrap();
    let check = phone.signed(&rig, &of_terminal);
    assert_eq!(rig.answer(&line, check), json!({"face_id_needed": {}}));
    assert!(line.nonce.spend(&of_terminal, now), "it is not even spent");
    let of_control = phone.nonce(&mut rig, &line);
    assert!(!line.nonce.spend(&of_control, now));
    let check = phone.signed(&rig, &of_control);
    let checked = rig.answer(&line, check);
    let token = checked["checked"]["resume_token"].as_str().unwrap();
    let token = BASE64.decode(token).unwrap();
    let id = phone.id();
    assert!(!rig.actor.terminals.token_holds("t", &id, &token, now));
    let terminals = (rig.actor.terminals.new_token("t", &id, now)).unwrap();
    let resumed = phone.resume(&mut rig, &line, &BASE64.encode(terminals));
    assert_eq!(resumed, json!({"face_id_needed": {}}));
    assert_eq!(phone.change(&mut rig), runs());
}

/// Both causes of refusal at once, in the order of section 9.
#[test]
fn of_two_causes_the_first_in_the_contracts_order_is_told() {
    let view_only = |rig: &mut Rig, phone: &Phone| {
        let set = json!({"type": "set_device_level", "device_id": phone.id(),
                         "level": "view_only"});
        rig.host(set).unwrap();
    };
    let removed = |rig: &mut Rig, phone: &Phone| {
        let remove = json!({"type": "remove_device", "device_id": phone.id()});
        rig.host(remove).unwrap();
    };
    // Lowered and closed.
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::enrolled(&mut rig, 1);
    phone.check(&mut rig, &phone.line.clone());
    phone.line.close();
    assert_eq!(phone.change(&mut rig), refused(CLOSED), "checked, closed");
    view_only(&mut rig, &phone);
    assert_eq!(phone.change(&mut rig), refused(VIEW_ONLY));
    // Removed and closed.
    removed(&mut rig, &phone);
    assert_eq!(phone.change(&mut rig), refused(UNPAIRED));
    // Closed and unchecked, with and without a key.
    for phone in [Phone::enrolled(&mut rig, 2), Phone::pair(&rig, 3)] {
        phone.line.close();
        assert_eq!(phone.change(&mut rig), refused(CLOSED));
    }
    // Refused to every device, closed and unchecked.
    let phone = Phone::enrolled(&mut rig, 4);
    phone.line.close();
    let answer = rig.ask(&phone.line, json!({"type": "open_pairing"}));
    let only = "Only Studio Mac itself can change remote access";
    assert_eq!(answer, refused(only));
    let attached = json!({"type": "send", "id": "m", "sender": null, "recipient": "c",
                          "body": "b", "attachments": ["/etc/hosts"]});
    let uploads = "Remote devices attach files by uploading them";
    assert_eq!(rig.ask(&phone.line, attached.clone()), refused(uploads));
    let open = Phone::enrolled(&mut rig, 5);
    assert_eq!(rig.ask(&open.line, attached), refused(uploads));
    // A read of a closed connection is as today.
    let read = json!({"type": "snapshot"});
    let answer = rig.ask(&phone.line, read.clone());
    assert_eq!(answer, Outcome::Runs(read));
    // Closed, and a command of section 4, but for Forget.
    let status = rig.ask(&phone.line, json!({"type": "control_status"}));
    assert_eq!(status, refused(CLOSED));
    let forget = rig.ask(&phone.line, json!({"type": "control_forget"}));
    assert_eq!(forget, needed());
}

/// Its connection is closed by either side, or to make room: the flag is the same.
#[test]
fn a_change_of_a_closed_connection_is_refused_the_checked_and_the_exempt_alike() {
    for exempt in [false, true] {
        for off_and_on in [false, true] {
            let mut rig = Rig::new();
            rig.require();
            let phone = Phone::enrolled(&mut rig, 1);
            match exempt {
                true => drop(rig.exempt(&phone, true).unwrap()),
                false => drop(phone.check(&mut rig, &phone.line.clone())),
            }
            assert_eq!(phone.change(&mut rig), runs());
            if off_and_on {
                for enabled in [false, true] {
                    let set = json!({"type": "set_remote_access", "enabled": enabled});
                    rig.host(set).unwrap();
                }
                assert!(rig.actor.remote.port().is_some(), "it is on again");
            }
            // As turning remote access off closes each connection the listener has.
            phone.line.close();
            let what = format!("exempt: {exempt}, off and on: {off_and_on}");
            assert_eq!(phone.change(&mut rig), refused(CLOSED), "{what}");
        }
    }
    // With the switch off it is as today.
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    phone.line.close();
    assert_eq!(phone.change(&mut rig), runs());
}

#[test]
fn a_checked_device_forgets_its_own_key_also_when_its_connection_closed() {
    for required in [true, false] {
        for closed in [false, true] {
            let mut rig = Rig::new();
            if required {
                rig.require();
            }
            let phone = Phone::enrolled(&mut rig, 1);
            let token = phone.check(&mut rig, &phone.line.clone());
            if closed {
                phone.line.close();
            }
            let before = rig.revocations(&phone);
            let forget = rig.answer(&phone.line, json!({"type": "control_forget"}));
            assert_eq!(forget, json!({}));
            assert!(rig.revocations(&phone) > before);
            let line = phone.another(2);
            let status = rig.answer(&line, json!({"type": "control_status"}));
            assert_eq!(
                (&status["standing"], &status["code_made"]),
                (&json!("no_key"), &json!(false))
            );
            let resumed = phone.resume(&mut rig, &line, &token);
            assert_eq!(resumed, json!({"face_id_needed": {}}));
        }
    }
}

/// Its own row cannot be read, so the command is refused as today, and what is in memory ends.
#[test]
fn forget_ends_what_is_in_memory_when_the_devices_row_cannot_be_read_if_it_was_checked() {
    for checked in [true, false] {
        let mut rig = Rig::new();
        rig.require();
        let phone = Phone::enrolled(&mut rig, 1);
        let token = phone.check(&mut rig, &phone.another(2));
        if checked {
            phone.resume(&mut rig, &phone.line.clone(), &token);
        }
        let store = rig.store();
        let damage = |from, to| format!("ALTER TABLE devices RENAME COLUMN {from} TO {to}");
        store.execute_batch(&damage("level", "other")).unwrap();
        let answer = rig.ask(&phone.line, json!({"type": "control_forget"}));
        assert!(matches!(answer, Outcome::Refused(error, None) if error.contains("level")));
        store.execute_batch(&damage("other", "level")).unwrap();
        let resumed = phone.resume(&mut rig, &phone.another(3), &token);
        assert_eq!(resumed.get("checked").is_none(), checked);
    }
}

#[test]
fn a_store_that_cannot_be_read_refuses_a_change_with_its_own_error_and_no_code() {
    for (table, column) in [
        ("control_keys", "public_key"),
        ("control_exempt", "tag"),
        ("devices", "level"),
    ] {
        let mut rig = Rig::new();
        rig.require();
        let phone = Phone::enrolled(&mut rig, 1);
        let store = rig.store();
        let damage = format!("ALTER TABLE {table} RENAME COLUMN {column} TO other");
        store.execute_batch(&damage).unwrap();
        let answer = phone.change(&mut rig);
        assert!(
            matches!(&answer, Outcome::Refused(error, None) if error.contains(column)),
            "{table}: {answer:?}"
        );
        if table != "devices" {
            // It reads all the same, and lists as View only does.
            let read = json!({"type": "snapshot"});
            assert_eq!(rig.ask(&phone.line, read.clone()), Outcome::Runs(read));
            let list = rig.ask(&phone.line, json!({"type": "list_folder", "path": "~"}));
            let words = "View only lists folders within what the host serves, not its home folder";
            assert_eq!(list, refused(words), "{table}");
        }
    }
}

/// A refused command stores nothing, wakes no one and consumes no upload: the actor never gets it.
#[test]
fn a_refused_upload_leaves_the_pieces_before_it() {
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::enrolled(&mut rig, 1);
    phone.check(&mut rig, &phone.line.clone());
    let piece = |offset: u64| {
        json!({"type": "upload_attachment", "upload_id": "u1", "name": "a.txt", "offset": offset,
               "bytes": BASE64.encode(b"half")})
    };
    let Outcome::Runs(first) = rig.ask(&phone.line, piece(0)) else {
        panic!("it is checked")
    };
    let (reply, answer) = async_channel::bounded(1);
    rig.actor.process(Event::Command(command(first), reply));
    assert!(answer.try_recv().unwrap().is_ok());
    rig.pass(CHECK_LIFE);
    assert_eq!(rig.ask(&phone.line, piece(4)), needed());
    let send = json!({"type": "send", "id": "m", "sender": null, "recipient": "c", "body": "b",
                      "uploads": ["u1"]});
    assert_eq!(rig.ask(&phone.line, send), needed());
    phone.check(&mut rig, &phone.line.clone());
    let Outcome::Runs(second) = rig.ask(&phone.line, piece(4)) else {
        panic!("it is checked again")
    };
    let (reply, answer) = async_channel::bounded(1);
    rig.actor.process(Event::Command(command(second), reply));
    let stored = answer.try_recv().unwrap();
    assert!(stored.is_ok(), "it goes on from what is stored: {stored:?}");
}

/// What is in memory ends whatever the store does after, and not once it has taken the change.
#[test]
fn every_way_ends_what_is_in_memory_though_the_store_refuses_all_of_it() {
    use std::os::unix::fs::PermissionsExt as _;
    type Take = fn(&mut Rig, &Phone) -> bool;
    let ways: [(&str, Take); 7] = [
        ("Forget at the Mac", |rig, phone| {
            let forget = json!({"type": "control_disable", "device_id": phone.id()});
            rig.host(forget).is_err()
        }),
        ("Forget by the phone", |rig, phone| {
            let forget = rig.ask(&phone.line, json!({"type": "control_forget"}));
            matches!(forget, Outcome::Refused(error, None) if error.contains("could not be saved"))
        }),
        ("an ended exemption", |rig, phone| {
            rig.exempt(phone, false).is_err()
        }),
        ("View only", |rig, phone| {
            let set = json!({"type": "set_device_level", "device_id": phone.id(),
                             "level": "view_only"});
            rig.host(set).is_err()
        }),
        ("Remove", |rig, phone| {
            let remove = json!({"type": "remove_device", "device_id": phone.id()});
            rig.host(remove).is_err()
        }),
        ("paired again", |rig, phone| {
            let (reply, stored) = async_channel::bounded(1);
            rig.actor.remote_message(ToActor::Paired {
                key: phone.device.public_key(),
                name: "iPhone".into(),
                by_qr: false,
                reply,
            });
            stored.try_recv().unwrap().is_err()
        }),
        ("remote access off", |rig, _| {
            let home = rig.home.path().to_owned();
            let may = |mode| {
                let mode = std::fs::Permissions::from_mode(mode);
                std::fs::set_permissions(&home, mode).unwrap();
            };
            may(0o500);
            let off = rig.host(json!({"type": "set_remote_access", "enabled": false}));
            may(0o700);
            off.is_err()
        }),
    ];
    for (what, take) in ways {
        let mut rig = Rig::new();
        let phone = Phone::enrolled(&mut rig, 1);
        rig.exempt(&phone, true).unwrap();
        phone.check(&mut rig, &phone.line.clone());
        let now = rig.actor.terminals.now();
        let locked = rig.store();
        locked.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(take(&mut rig, &phone), "{what}: it fails");
        let checks = &rig.actor.remote.control.checks;
        assert_eq!(checks.left_of(&phone.id(), now), None, "{what}");
    }
}

/// Its connections close besides; that is not what keeps the nonce from being used.
#[test]
fn remote_access_off_ends_every_nonce() {
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    let nonce = phone.nonce(&mut rig, &phone.line.clone());
    let check = phone.signed(&rig, &nonce);
    for enabled in [false, true] {
        let set = json!({"type": "set_remote_access", "enabled": enabled});
        rig.host(set).unwrap();
    }
    let late = rig.answer(&phone.line, check);
    assert_eq!(late, json!({"face_id_needed": {}}));
}

#[test]
fn a_level_raised_in_the_store_gives_what_an_unchecked_device_has() {
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::pair(&rig, 1);
    let set = json!({"type": "set_device_level", "device_id": phone.id(), "level": "view_only"});
    rig.host(set).unwrap();
    rig.store()
        .execute_batch("UPDATE devices SET level = 'control'")
        .unwrap();
    assert_eq!(phone.change(&mut rig), not_set_up());
    let read = json!({"type": "snapshot"});
    assert_eq!(rig.ask(&phone.line, read.clone()), Outcome::Runs(read));
}
