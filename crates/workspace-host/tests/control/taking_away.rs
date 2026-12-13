//! Every way of taking Control's access away, while the switch is on: it acts on memory first, and
//! what the store refused is denied until it is saved.
use super::switch::{edited, required, send_code};
use super::*;

fn no(write: &str) -> String {
    format!("CREATE TRIGGER no BEFORE {write} BEGIN SELECT RAISE(ABORT, 'no'); END")
}
fn recover_with(code: &[u8], key: &KeyPair) -> Value {
    json!({"type": "control_recover", "code": BASE64.encode(code),
           "public_key": BASE64.encode(key.public_key())})
}
const FACE_ID_NEEDED_ANSWER: &str = r#"{"face_id_needed":{}}"#;

/// A phone that is checked, with a nonce, a code and a request that waits.
struct Ready {
    phone: Phone,
    token: String,
    of_the_nonce: Value,
    code: [u8; 16],
}
fn ready(studio: &Studio) -> Ready {
    let mut phone = Phone::enrolled(studio, "iPhone");
    DEVICES.with(|devices| devices.borrow_mut().push(phone.device.clone()));
    let code = make_code(studio, &phone.id()).unwrap();
    let secret = setup_code(studio, &phone.id());
    let new = KeyPair::generate().unwrap().public_key();
    phone.offer(studio, &secret, &new).unwrap();
    let token = phone.check(studio);
    let nonce = phone.nonce();
    let of_the_nonce = phone.signed(studio, &nonce);
    Ready {
        phone,
        token,
        of_the_nonce,
        code,
    }
}

/// What every way ends in memory: the mark, the token, the nonce, the setup code and its request.
#[test]
fn each_way_ends_the_mark_the_token_the_nonce_and_the_request() {
    for (name, _, take) in ways() {
        let studio = studio();
        required(&studio, "iPad");
        let Ready {
            mut phone,
            token,
            of_the_nonce,
            ..
        } = ready(&studio);
        if name == "exemption ended" {
            exempt(&studio, &phone.id(), true).unwrap();
        }
        assert_eq!(send_code(&studio, &mut phone), "runs", "{name}");
        take(&studio, &phone.id()).unwrap();
        assert_eq!(device_setup(&studio, &phone.id()), None, "{name}");
        if matches!(name, "Forget" | "exemption ended") {
            // Its connection stays, and is no longer checked.
            let expected = match name {
                "Forget" => "face_id_not_set_up",
                _ => "face_id_needed",
            };
            assert_eq!(send_code(&studio, &mut phone), expected, "{name}");
            let late = phone.call(of_the_nonce).unwrap();
            assert_eq!(late.to_string(), FACE_ID_NEEDED_ANSWER, "{name}");
            assert!(!phone.resume(&token), "{name}");
        }
        if matches!(name, "View only" | "Remove") {
            level(&studio, &phone.id(), "control").map(drop).ok();
        }
        if name == "Remove" {
            studio.pair(&phone.device, "iPhone");
        }
        phone.reconnect(&studio);
        assert!(!phone.resume(&token), "{name}: nor on a new connection");
        assert_eq!(phone.status().ends_in_ms, None, "{name}");
    }
}
fn device_setup(studio: &Studio, id: &str) -> Option<TerminalSetup> {
    let found = access(studio).devices.into_iter();
    found
        .filter(|device| device.device_id == id)
        .find_map(|device| device.setup)
}

#[test]
fn remote_access_off_ends_every_devices() {
    let studio = studio();
    required(&studio, "iPad");
    let Ready {
        mut phone,
        token,
        of_the_nonce,
        ..
    } = ready(&studio);
    for enabled in [false, true] {
        host(
            &studio,
            json!({"type": "set_remote_access", "enabled": enabled}),
        )
        .unwrap();
    }
    assert_eq!(device_setup(&studio, &phone.id()), None);
    phone.reconnect(&studio);
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
    assert!(!phone.resume(&token));
    let late = phone.call(of_the_nonce).unwrap();
    assert_eq!(late.to_string(), FACE_ID_NEEDED_ANSWER);
    phone.check(&studio);
    assert_eq!(
        send_code(&studio, &mut phone),
        "runs",
        "its key is as it was"
    );
}

/// Each way, with each write of it failing by a trigger, by a lock, and by a table no one can
/// read: what is in memory is gone, the answer says so, a new connection gets nothing, and a later
/// try clears it.
#[test]
fn what_a_failing_store_did_not_take_is_denied_in_memory_until_it_is_saved() {
    std::thread::scope(|scope| {
        for (name, tables, take) in ways() {
            for table in tables {
                for how in ["trigger", "lock", "unreadable"] {
                    scope.spawn(move || denied(name, table, how, take));
                }
            }
        }
    });
}
fn denied(name: &str, table: &str, how: &str, take: Way) {
    let what = format!("{name}, {table}, {how}");
    let studio = studio();
    required(&studio, "iPad");
    let Ready {
        mut phone,
        token,
        of_the_nonce,
        code,
    } = ready(&studio);
    if table == "control_exempt" {
        exempt(&studio, &phone.id(), true).unwrap();
        assert_eq!(send_code(&studio, &mut phone), "runs");
    }
    let (damage, mend) = match how {
        "trigger" => (
            no(&format!("DELETE ON {table}")),
            "DROP TRIGGER no".to_owned(),
        ),
        "lock" => ("BEGIN IMMEDIATE".into(), "ROLLBACK".into()),
        _ => (
            format!("ALTER TABLE {table} RENAME COLUMN device_id TO other"),
            format!("ALTER TABLE {table} RENAME COLUMN other TO device_id"),
        ),
    };
    let damaged = store(&studio);
    damaged.execute_batch(&damage).unwrap();
    let answer = take(&studio, &phone.id());
    // The trigger fails the cascade as it fails the delete, and the lock every write.
    let removed = name == "Remove" && how == "unreadable";
    if removed {
        // The device's row went, and by it what did not go by itself.
        answer.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(
            studio.devices().iter().all(|it| it.id != phone.id()),
            "{what}"
        );
        damaged.execute_batch(&mend).unwrap();
        return;
    }
    let refused = answer.unwrap_err();
    assert!(refused.contains(NOT_SAVED), "{what}: {refused}");
    damaged.execute_batch(&mend).unwrap();
    if name == "Remove" {
        let signed_in = studio.connect(&phone.device);
        let unpaired = matches!(
            signed_in.map(drop),
            Err(workspace_core::remote_client::RemoteError::Unpaired)
        );
        assert!(unpaired, "{what}: its row is denied, at sign-in too");
    } else if name != "View only" || how != "lock" {
        // Were it View only, every command of its would be refused for that.
        if name == "View only" {
            tamper(&studio, "UPDATE devices SET level = 'control'");
        }
        phone.reconnect(&studio);
        if name != "View only" {
            assert!(
                phone.line.capabilities.contains(&"control-check".into()),
                "{what}"
            );
        }
        let status = phone.status();
        assert_eq!(status.standing, ControlStanding::NoKey, "{what}");
        assert_eq!(
            send_code(&studio, &mut phone),
            "face_id_not_set_up",
            "{what}"
        );
        let new = KeyPair::generate().unwrap();
        let wrong = "That recovery code doesn't work";
        assert_eq!(
            phone.call(recover_with(&code, &new)).unwrap_err(),
            wrong,
            "{what}"
        );
        assert!(!phone.resume(&token), "{what}");
        let late = phone.call(of_the_nonce).unwrap();
        assert_eq!(late.to_string(), FACE_ID_NEEDED_ANSWER, "{what}");
        let nonce = phone.raw(json!({"type": "control_nonce"}));
        assert_eq!(nonce["code"], "face_id_not_set_up", "{what}");
        let forget = phone.raw(json!({"type": "control_forget"}));
        assert_eq!(forget["code"], "face_id_not_set_up", "{what}");
        let enroll = phone.offer(&studio, b"secret", &new.public_key());
        assert_eq!(enroll.unwrap_err(), FIRST, "{what}");
        assert_eq!(
            exempt(&studio, &phone.id(), true).unwrap_err(),
            FIRST,
            "{what}"
        );
        assert!(
            phone.call(json!({"type": "snapshot"})).is_ok(),
            "{what}: it reads"
        );
    } else {
        phone.reconnect(&studio);
        assert_eq!(send_code(&studio, &mut phone), VIEW_ONLY, "{what}");
        assert!(
            !phone.line.capabilities.contains(&"control-check".into()),
            "{what}"
        );
    }
    until_within(Duration::from_secs(20), "the host to save it", || {
        let of = format!("{table} WHERE device_id = '{}'", phone.id());
        count(&studio, &of) == 0
    });
    until_within(Duration::from_secs(20), "what was not saved to be", || {
        noted(&studio, ControlChangeKind::NotSaved) == 0
    });
}

/// Were only the row denied, setting Control after a failed Remove would bring the exemption and
/// the code back, at once or after a restart.
#[test]
fn remove_of_an_exempt_device_whose_row_alone_fails_leaves_no_key_code_or_exemption() {
    for restart in [false, true] {
        let studio = studio();
        required(&studio, "iPad");
        let mut phone = Phone::enrolled(&studio, "iPhone");
        make_code(&studio, &phone.id()).unwrap();
        exempt(&studio, &phone.id(), true).unwrap();
        tamper(&studio, &no("DELETE ON devices"));
        assert!(
            remove(&studio, &phone.id())
                .unwrap_err()
                .contains(NOT_SAVED)
        );
        let studio = match restart {
            true => edited(studio, |_| {}),
            false => studio,
        };
        level(&studio, &phone.id(), "control").unwrap();
        phone.reconnect(&studio);
        let status = phone.status();
        assert_eq!(
            status.standing,
            ControlStanding::NoKey,
            "after a restart: {restart}"
        );
        assert_eq!((status.key_id, status.code_made), (None, false));
        assert_eq!(send_code(&studio, &mut phone), "face_id_not_set_up");
    }
}

/// With each other delete failing alone, the row's success takes all along and drops every denial.
#[test]
fn remove_tries_each_of_its_three_writes_whatever_the_one_before_did() {
    for failing in [
        &["control_keys"][..],
        &["control_exempt"],
        &["control_keys", "control_exempt"],
    ] {
        let studio = studio();
        let mut phone = Phone::enrolled(&studio, "iPhone");
        exempt(&studio, &phone.id(), true).unwrap();
        for table in failing {
            // Fails by itself, and not when the device's row takes it along.
            tamper(
                &studio,
                &format!(
                    "CREATE TRIGGER no_{table} BEFORE DELETE ON {table}
                     WHEN (SELECT count(*) FROM devices WHERE id = OLD.device_id) > 0
                     BEGIN SELECT RAISE(ABORT, 'no'); END"
                ),
            );
        }
        remove(&studio, &phone.id()).unwrap();
        assert_eq!(given(&studio), (0, 0), "{failing:?}");
        assert_eq!(
            noted(&studio, ControlChangeKind::NotSaved),
            0,
            "{failing:?}"
        );
        studio.pair(&phone.device, "iPhone");
        phone.reconnect(&studio);
        phone.enrol(&studio);
        assert_eq!(
            phone.status().standing,
            ControlStanding::FaceId,
            "{failing:?}"
        );
    }
}

#[test]
fn setting_control_drops_a_denied_level_and_row_and_not_a_denied_key_or_exemption() {
    for (what, table) in [("key", "control_keys"), ("exemption", "control_exempt")] {
        let studio = studio();
        required(&studio, "iPad");
        let mut phone = Phone::enrolled(&studio, "iPhone");
        exempt(&studio, &phone.id(), true).unwrap();
        tamper(&studio, &no(&format!("DELETE ON {table}")));
        assert!(level(&studio, &phone.id(), "view_only").is_err());
        level(&studio, &phone.id(), "control").unwrap();
        phone.reconnect(&studio);
        assert_eq!(
            phone.status().standing,
            ControlStanding::NoKey,
            "a denied {what}"
        );
        assert_eq!(
            send_code(&studio, &mut phone),
            "face_id_not_set_up",
            "a denied {what}"
        );
        assert_eq!(exempt(&studio, &phone.id(), true).unwrap_err(), FIRST);
        tamper(&studio, "DROP TRIGGER no");
        // Forget it, or end the exemption, again first.
        match what {
            "key" => drop(forget(&studio, &phone.id()).unwrap()),
            _ => drop(exempt(&studio, &phone.id(), false).unwrap()),
        }
        phone.enrol(&studio);
        phone.check(&studio);
        assert_eq!(
            send_code(&studio, &mut phone),
            "runs",
            "a denied {what}, saved"
        );
    }
}

#[test]
fn an_exempt_device_with_a_key_whose_exemption_could_not_be_deleted_has_nothing_also_once_control_is_set()
 {
    let studio = studio();
    required(&studio, "iPad");
    let Ready {
        mut phone, code, ..
    } = ready(&studio);
    exempt(&studio, &phone.id(), true).unwrap();
    tamper(&studio, &no("DELETE ON control_exempt"));
    assert!(
        exempt(&studio, &phone.id(), false)
            .unwrap_err()
            .contains(NOT_SAVED)
    );
    for control_set in [false, true] {
        if control_set {
            level(&studio, &phone.id(), "control").unwrap();
            phone.reconnect(&studio);
        }
        assert_eq!(send_code(&studio, &mut phone), "face_id_not_set_up");
        assert_eq!(phone.status().standing, ControlStanding::NoKey);
        let nonce = phone.raw(json!({"type": "control_nonce"}));
        assert_eq!(nonce["code"], "face_id_not_set_up");
        let new = KeyPair::generate().unwrap();
        assert!(phone.call(recover_with(&code, &new)).is_err());
        assert_eq!(
            phone.offer(&studio, b"s", &new.public_key()).unwrap_err(),
            FIRST
        );
        assert_eq!(allow(&studio, &phone.id(), &new.id()).unwrap_err(), FIRST);
        assert_eq!(make_code(&studio, &phone.id()).unwrap_err(), FIRST);
    }
    // It signs in, reads, and has Terminal.
    phone.reconnect(&studio);
    assert!(phone.call(json!({"type": "snapshot"})).is_ok());
    let terminal = KeyPair::generate().unwrap();
    allow_terminal(&studio, &mut phone, &terminal);
    let status = phone.call(json!({"type": "terminal_status"})).unwrap();
    assert_eq!(status["enabled"], true);
    // After a restart the stored row decides, and an exemption needs no face: a limit.
    let studio = edited(studio, |_| {});
    phone.reconnect(&studio);
    assert_eq!(phone.status().standing, ControlStanding::NotRequired);
    assert_eq!(send_code(&studio, &mut phone), "runs");
}

/// A write that reports success is believed: the check and the token end, and the row counts again
/// at once. A limit, pinned as it is.
#[test]
fn a_limit_a_trigger_that_puts_the_deleted_row_back_or_ignores_the_delete() {
    for (table, undone) in [
        (
            "control_keys",
            "CREATE TRIGGER back AFTER DELETE ON control_keys BEGIN
             INSERT INTO control_keys VALUES (OLD.device_id, OLD.public_key, OLD.tag, OLD.code_tag);
             END",
        ),
        (
            "control_keys",
            "CREATE TRIGGER back BEFORE DELETE ON control_keys BEGIN SELECT RAISE(IGNORE); END",
        ),
        (
            "control_exempt",
            "CREATE TRIGGER back BEFORE DELETE ON control_exempt BEGIN SELECT RAISE(IGNORE); END",
        ),
    ] {
        let studio = studio();
        required(&studio, "iPad");
        let mut phone = Phone::enrolled(&studio, "iPhone");
        let token = phone.check(&studio);
        if table == "control_exempt" {
            exempt(&studio, &phone.id(), true).unwrap();
        }
        tamper(&studio, undone);
        match table {
            "control_keys" => drop(forget(&studio, &phone.id()).unwrap()),
            _ => drop(exempt(&studio, &phone.id(), false).unwrap()),
        }
        assert_eq!(noted(&studio, ControlChangeKind::NotSaved), 0);
        assert!(!phone.resume(&token), "what is in memory ended");
        assert_eq!(phone.status().ends_in_ms, None);
        let counts_again = match table {
            "control_keys" => "face_id_needed",
            _ => "runs",
        };
        assert_eq!(send_code(&studio, &mut phone), counts_again, "{undone}");
    }
}

#[test]
fn pairing_again_drops_every_denial_by_having_deleted_what_was_denied() {
    let studio = studio();
    required(&studio, "iPad");
    let mut phone = Phone::enrolled(&studio, "iPhone");
    DEVICES.with(|devices| devices.borrow_mut().push(phone.device.clone()));
    exempt(&studio, &phone.id(), true).unwrap();
    for table in ["control_keys", "control_exempt"] {
        let trigger =
            no(&format!("DELETE ON {table}")).replace("TRIGGER no", &format!("TRIGGER no_{table}"));
        tamper(&studio, &trigger);
    }
    assert!(forget(&studio, &phone.id()).is_err());
    assert!(exempt(&studio, &phone.id(), false).is_err());
    let refused = pair_again(&studio, &phone.id()).unwrap_err();
    assert!(!refused.is_empty(), "refused while they cannot be deleted");
    assert_eq!(given(&studio), (2, 1));
    tamper(
        &studio,
        "DROP TRIGGER no_control_keys; DROP TRIGGER no_control_exempt",
    );
    pair_again(&studio, &phone.id()).unwrap();
    assert_eq!(given(&studio), (1, 0));
    phone.reconnect(&studio);
    assert_eq!(phone.status().standing, ControlStanding::NoKey);
    phone.enrol(&studio);
    phone.check(&studio);
    assert_eq!(send_code(&studio, &mut phone), "runs");
}

/// What is denied of one use is none of the other's.
#[test]
fn a_terminal_key_whose_deletion_failed_leaves_control_alone_and_the_reverse() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let terminal = KeyPair::generate().unwrap();
    allow_terminal(&studio, &mut phone, &terminal);
    let token = phone.check(&studio);
    tamper(&studio, &no("DELETE ON terminal_keys"));
    let off = json!({"type": "terminal_disable", "device_id": phone.id()});
    assert!(host(&studio, off).unwrap_err().contains(NOT_SAVED));
    assert_eq!(send_code(&studio, &mut phone), "runs", "its check goes on");
    phone.reconnect(&studio);
    assert!(phone.resume(&token));
    phone.check(&studio);
    assert_eq!(phone.status().standing, ControlStanding::FaceId);

    let studio = self::studio();
    let mut phone = required(&studio, "iPhone");
    allow_terminal(&studio, &mut phone, &terminal);
    tamper(&studio, &no("DELETE ON control_keys"));
    assert!(
        forget(&studio, &phone.id())
            .unwrap_err()
            .contains(NOT_SAVED)
    );
    let status = phone.call(json!({"type": "terminal_status"})).unwrap();
    assert_eq!(status["enabled"], true);
    assert!(
        phone
            .call(json!({"type": "terminal_nonce"}))
            .is_err_and(|e| e.contains("VPN"))
    );
}
