//! The check on the wire, what a refusal looks like, recovery, and signing in.
use super::switch::{edited, required, send_code, sends, set};
use super::*;

const NEEDED: &str = "Face ID is needed for this on Studio Mac";
const NOT_SET_UP: &str = "Studio Mac needs Face ID for this, and this device isn't set up for it. Set it up on Studio Mac";
const WRONG: &str = "That recovery code doesn't work";

/// What the human has sent. A message that is run wakes its recipient, and with no provider
/// that turn stores its own failure as a reply, whenever it runs; that reply is not counted.
fn messages(studio: &Studio) -> i64 {
    let sql = "SELECT count(*) FROM messages WHERE sender IS NULL AND quiet = 0";
    store(studio).query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn an_unchecked_send_is_the_contracts_refusal_stores_nothing_and_wakes_no_one() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let mut bare = Phone::pair(&studio, "iPad");
    let before = messages(&studio);
    for (phone, error, code) in [
        (&mut phone, NEEDED, "face_id_needed"),
        (&mut bare, NOT_SET_UP, "face_id_not_set_up"),
    ] {
        let mut answer = sends(&studio, phone);
        assert!(answer["host_ms"].is_u64());
        answer["host_ms"] = 1.into();
        let expected = json!({"version": 2, "id": "raw", "result": null, "error": error,
                              "code": code, "host_ms": 1});
        assert_eq!(answer, expected);
    }
    assert_eq!(messages(&studio), before);
    phone.check(&studio);
    let answer = sends(&studio, &mut phone);
    assert_eq!(answer.get("code"), None, "left out when there is none");
    assert_eq!(answer["error"], Value::Null);
    assert_eq!(messages(&studio), before + 1);
    // A refusal that has no code has none.
    let answer = phone.raw(json!({"type": "open_pairing"}));
    assert_eq!(answer.get("code"), None);
}

/// A file a device sends the Assistant is a change: refused unchecked, and its upload is kept.
#[test]
fn an_unchecked_send_to_the_assistant_spends_no_upload() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    phone.check(&studio);
    let piece = json!({"type": "upload_attachment", "upload_id": "u1", "name": "shot.png",
                       "offset": 0, "bytes": BASE64.encode(b"png")});
    assert_eq!(phone.raw(piece)["error"], Value::Null);
    let uploaded = studio.data.path().join("uploads/u1/shot.png");
    assert!(uploaded.exists());
    let send = json!({"type": "send_to_assistant", "id": "m1", "body": "",
                      "uploads": ["u1"]});
    phone.reconnect(&studio);
    let refused = phone.raw(send.clone());
    assert_eq!(refused["code"], "face_id_needed", "{refused}");
    assert!(uploaded.exists(), "kept");
    phone.check(&studio);
    let sent = phone.raw(send);
    assert_eq!(sent.get("code"), None, "{sent}");
}

#[test]
fn a_check_lasts_its_five_minutes_on_one_connection_and_is_shown() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    assert_eq!(phone.status().ends_in_ms, None);
    let token = phone.check(&studio);
    assert_eq!(phone.status().ends_in_ms, Some(300_000));
    assert_eq!(device(&studio, &phone.id()).ends_in_ms, Some(300_000));
    studio.pass(Duration::from_secs(100));
    assert_eq!(phone.status().ends_in_ms, Some(200_000));
    let mut second = studio.connect(&phone.device).unwrap();
    let status = second
        .call(command(json!({"type": "control_status"})))
        .unwrap();
    assert_eq!(status["ends_in_ms"], Value::Null, "of this connection only");
    phone.reconnect(&studio);
    until("the connection's end", || {
        device(&studio, &phone.id()).ends_in_ms.is_none()
    });
    // The token, and a command that does not wait for its answer.
    let resume = json!({"version": 2, "id": "resume", "command":
        {"type": "control_resume", "resume_token": token}});
    phone.line.socket.send(&resume).unwrap();
    assert_eq!(send_code(&studio, &mut phone), "runs", "taken in order");
    studio.pass(Duration::from_secs(200) - MOMENT);
    assert_eq!(send_code(&studio, &mut phone), "runs");
    studio.pass(MOMENT);
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
    assert_eq!(phone.status().ends_in_ms, None);
    assert!(!phone.resume(&token));
}

/// It was sent in time, and the host was busy until its five minutes had passed.
#[test]
fn a_command_queued_in_time_whose_five_minutes_end_before_it_is_run_is_refused() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    phone.check(&studio);
    let before = messages(&studio);
    // Opening pairing mode advertises it, for which the host waits here.
    let busy = studio.advertised.lock().unwrap();
    let pairing = studio.service.request(Command::OpenPairing).unwrap();
    let send = json!({"version": 2, "id": "queued", "command": {"type": "send", "id": "late",
        "sender": null, "recipient": studio.coordinator, "body": "Look"}});
    phone.line.socket.send(&send).unwrap();
    // The connection answers this itself, so what was sent before it is in the host's queue.
    let ping = json!({"version": 2, "id": "ping", "command": {"type": "ping"}});
    phone.line.socket.send(&ping).unwrap();
    let answer: Value = phone.line.socket.receive().unwrap();
    assert_eq!(answer["id"], "ping", "the host is busy");
    studio.pass(Duration::from_secs(300));
    drop(busy);
    pairing.recv_blocking().unwrap().unwrap();
    let answer: Value = phone.line.socket.receive().unwrap();
    assert_eq!(
        (&answer["id"], &answer["code"]),
        (&json!("queued"), &json!("face_id_needed"))
    );
    assert_eq!(messages(&studio), before);
}

#[test]
fn no_token_and_no_mark_outlives_the_host() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let token = phone.check(&studio);
    let nonce = phone.nonce();
    let studio = restarted(studio, true);
    phone.reconnect(&studio);
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
    assert!(!phone.resume(&token));
    let check = phone.signed(&studio, &nonce);
    assert_eq!(phone.call(check), Ok(json!({"face_id_needed": {}})));
}

/// A signature made for another host, by a device that is paired with both under one key.
#[test]
fn a_check_relayed_to_or_from_another_host_checks_nothing() {
    let studio = studio();
    let elsewhere = self::studio();
    let mut phone = required(&studio, "iPhone");
    elsewhere.pair(&phone.device, "iPhone");
    let mut there = elsewhere.connect(&phone.device).unwrap();
    let mut of_both = Phone::pair(&elsewhere, "other");
    of_both.device = phone.device.clone();
    of_both.face = phone.face.clone();
    std::mem::swap(&mut of_both.line, &mut there);
    of_both.enrol(&elsewhere);
    let nonce = phone.nonce();
    let check = phone.signed(&studio, &nonce);
    let refused = json!({"face_id_needed": {}});
    of_both.nonce();
    assert_eq!(of_both.call(check), Ok(refused.clone()));
    let nonce = phone.nonce();
    let relayed = of_both.signed(&elsewhere, &nonce);
    assert_eq!(phone.call(relayed), Ok(refused));
}

#[test]
fn a_check_works_with_either_s_and_a_planted_key_checks_nothing() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let mut planted = KeyPair::generate().unwrap();
    let key = planted.public_key();
    for tag in [None, Some(vec![7; 32])] {
        plant_key(&studio, &phone.id(), &key, tag.as_deref(), None);
        let answer = phone.call(json!({"type": "control_nonce"}));
        assert_eq!(answer.unwrap_err(), NOT_SET_UP);
        assert_eq!(send_code(&studio, &mut phone), "face_id_not_set_up");
    }
    // The nonce was given while its own key was there, and the key is another's when it signs.
    let (own, tag) = (
        phone.face.public_key(),
        phone.key_tag(&studio.key, &phone.face.public_key()),
    );
    plant_key(&studio, &phone.id(), &own, Some(&tag), None);
    let nonce = phone.nonce();
    plant_key(&studio, &phone.id(), &key, Some(&tag), None);
    std::mem::swap(&mut phone.face, &mut planted);
    let check = phone.signed(&studio, &nonce);
    assert_eq!(phone.call(check), Ok(json!({"face_id_needed": {}})));
}

// Recovery.

fn recover_with(code: &[u8], key: &KeyPair) -> Value {
    json!({"type": "control_recover", "code": BASE64.encode(code),
           "public_key": BASE64.encode(key.public_key())})
}

#[test]
fn a_recovery_puts_the_new_key_in_the_old_ones_place_and_checks_nothing() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let code = make_code(&studio, &phone.id()).unwrap();
    let token = phone.check(&studio);
    let nonce = phone.nonce();
    let of_the_old = phone.signed(&studio, &nonce);
    let old = phone.face.clone();
    phone.face = KeyPair::generate().unwrap();
    let answer = phone.call(recover_with(&code, &phone.face)).unwrap();
    assert_eq!(answer, json!({"recovered": {"key_id": phone.face.id()}}));
    assert_eq!(phone.status().key_id, Some(phone.face.id()));
    assert_eq!(phone.status().ends_in_ms, None);
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
    assert!(!phone.resume(&token), "the token went with the old key");
    assert_eq!(
        phone.call(of_the_old),
        Ok(json!({"face_id_needed": {}})),
        "and so did the nonce"
    );
    assert_eq!(noted(&studio, ControlChangeKind::Recovered), 1);
    assert_eq!(recorded(&studio, ControlChangeKind::Recovered), 1);
    assert_eq!(
        noted(&studio, ControlChangeKind::KeyAllowed),
        1,
        "a recovery allows none"
    );
    assert!(!phone.status().code_made);
    let new = KeyPair::generate().unwrap();
    assert_eq!(
        phone.call(recover_with(&code, &new)).unwrap_err(),
        WRONG,
        "it is spent"
    );
    phone.check(&studio);
    assert_eq!(send_code(&studio, &mut phone), "runs");
    phone.face = old;
    let nonce = phone.nonce();
    let check = phone.signed(&studio, &nonce);
    assert_eq!(phone.call(check), Ok(json!({"face_id_needed": {}})));
    assert_eq!(
        send_code(&studio, &mut phone),
        "runs",
        "a wrong one ends nothing"
    );
}

#[test]
fn every_wrong_recovery_is_answered_alike_and_ends_nothing() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let mut other = Phone::enrolled(&studio, "iPad");
    let others = make_code(&studio, &other.id()).unwrap();
    let code = make_code(&studio, &phone.id()).unwrap();
    phone.check(&studio);
    let new = KeyPair::generate().unwrap();
    let public = BASE64.encode(new.public_key());
    for wrong in [
        recover_with(&[0; 16], &new),
        recover_with(&others, &new),
        recover_with(&code[..15], &new),
        recover_with(&[code.as_slice(), &[0]].concat(), &new),
        json!({"type": "control_recover", "code": "not base64!", "public_key": public}),
    ] {
        let answer = phone.raw(wrong.clone());
        assert_eq!(answer["error"], WRONG, "{wrong}");
        assert_eq!(answer.get("code"), None);
        assert_eq!(send_code(&studio, &mut phone), "runs", "{wrong}");
    }
    let mut bare = Phone::pair(&studio, "Bare");
    assert_eq!(
        bare.call(recover_with(&code, &new)).unwrap_err(),
        WRONG,
        "no key"
    );
    let terminal = KeyPair::generate().unwrap();
    allow_terminal(&studio, &mut phone, &terminal);
    for used in [&phone.device.clone(), &terminal, &phone.face.clone()] {
        let used_key = "Use a new key for Face ID for Control";
        assert_eq!(phone.call(recover_with(&code, used)).unwrap_err(), used_key);
        assert_eq!(
            phone.call(recover_with(&[0; 16], used)).unwrap_err(),
            used_key
        );
    }
    assert!(phone.status().code_made, "nothing of it was spent");
    // Another's new key is as good as any.
    other.reconnect(&studio);
    phone.call(recover_with(&code, &new)).unwrap();
}

#[test]
fn a_recovery_the_store_refuses_spends_nothing_and_the_old_key_checks() {
    for (damage, mend) in [
        (
            "CREATE TRIGGER no BEFORE INSERT ON control_keys BEGIN SELECT RAISE(ABORT, 'no'); END",
            "DROP TRIGGER no",
        ),
        (
            "CREATE TRIGGER no BEFORE INSERT ON control_notes BEGIN SELECT RAISE(ABORT, 'no'); END",
            "DROP TRIGGER no",
        ),
        (
            "CREATE TRIGGER no BEFORE INSERT ON control_changes BEGIN SELECT RAISE(ABORT, 'no'); END",
            "DROP TRIGGER no",
        ),
        ("BEGIN IMMEDIATE", "ROLLBACK"),
    ] {
        let studio = studio();
        let mut phone = required(&studio, "iPhone");
        let code = make_code(&studio, &phone.id()).unwrap();
        let token = phone.check(&studio);
        let new = KeyPair::generate().unwrap();
        let damaged = store(&studio);
        damaged.execute_batch(damage).unwrap();
        let refused = phone.call(recover_with(&code, &new)).unwrap_err();
        assert_ne!(refused, WRONG, "{damage}");
        damaged.execute_batch(mend).unwrap();
        assert!(!phone.resume(&token), "{damage}: it ended in memory first");
        assert_eq!(send_code(&studio, &mut phone), "face_id_needed", "{damage}");
        assert_eq!(phone.status().key_id, Some(phone.face.id()), "{damage}");
        assert_eq!(noted(&studio, ControlChangeKind::NotSaved), 0, "{damage}");
        phone.check(&studio);
        assert_eq!(
            send_code(&studio, &mut phone),
            "runs",
            "{damage}: the old key checks"
        );
        phone.call(recover_with(&code, &new)).unwrap();
        assert_eq!(noted(&studio, ControlChangeKind::Recovered), 1, "{damage}");
    }
}

/// An old row put back, code and all, is a limit: the code works again.
#[test]
fn a_limit_a_row_from_before_the_code_was_spent_put_back() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let code = make_code(&studio, &phone.id()).unwrap();
    tamper(&studio, "CREATE TABLE kept AS SELECT * FROM control_keys");
    phone
        .call(recover_with(&code, &KeyPair::generate().unwrap()))
        .unwrap();
    let back = "DELETE FROM control_keys; INSERT INTO control_keys SELECT * FROM kept;";
    tamper(&studio, back);
    let new = KeyPair::generate().unwrap();
    assert!(phone.call(recover_with(&code, &new)).is_ok());
}

#[test]
fn an_allow_the_store_refuses_leaves_the_old_key_checking() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let code = make_code(&studio, &phone.id()).unwrap();
    let old = phone.face.clone();
    let token = phone.check(&studio);
    let nonce = phone.nonce();
    let of_before = phone.signed(&studio, &nonce);
    phone.face = KeyPair::generate().unwrap();
    phone.request(&studio);
    studio.pass(SETTLE);
    tamper(
        &studio,
        "CREATE TRIGGER no BEFORE INSERT ON control_keys BEGIN SELECT RAISE(ABORT, 'no'); END",
    );
    assert!(allow(&studio, &phone.id(), &phone.face.id()).is_err());
    tamper(&studio, "DROP TRIGGER no");
    assert_eq!(
        send_code(&studio, &mut phone),
        "face_id_needed",
        "the check ended first"
    );
    assert!(!phone.resume(&token));
    assert_eq!(phone.call(of_before), Ok(json!({"face_id_needed": {}})));
    phone.face = old;
    phone.check(&studio);
    assert_eq!(send_code(&studio, &mut phone), "runs");
    phone
        .call(recover_with(&code, &KeyPair::generate().unwrap()))
        .unwrap();
}

#[test]
fn an_allowed_key_takes_the_old_ones_check_token_and_nonce_with_it() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let token = phone.check(&studio);
    let nonce = phone.nonce();
    phone.face = KeyPair::generate().unwrap();
    phone.request(&studio);
    studio.pass(SETTLE);
    let check = phone.signed(&studio, &nonce);
    allow(&studio, &phone.id(), &phone.face.id()).unwrap();
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
    assert!(!phone.resume(&token));
    assert_eq!(phone.call(check), Ok(json!({"face_id_needed": {}})));
    phone.check(&studio);
    assert_eq!(send_code(&studio, &mut phone), "runs");
}

// Signing in.

/// What the device itself sees of a program that puts its own key in its row: no verdict, so that
/// it does not forget the host. That the program is not signed in either is tested at the actor.
#[test]
fn a_device_whose_stored_key_was_swapped_gets_no_verdict_until_it_is_put_back() {
    let studio = studio();
    required(&studio, "iPhone");
    let mut mac = Phone::pair(&studio, "Mac");
    exempt(&studio, &mac.id(), true).unwrap();
    let program = KeyPair::generate().unwrap();
    tamper(&studio, "CREATE TABLE kept AS SELECT * FROM devices");
    let swap = format!(
        "UPDATE devices SET public_key = x'{}' WHERE id = '{}'",
        hex(&program.public_key()),
        mac.id()
    );
    tamper(&studio, &swap);
    let refused = studio.connect(&mac.device).map(drop).unwrap_err();
    let unpaired = matches!(
        refused,
        workspace_core::remote_client::RemoteError::Unpaired
    );
    assert!(!unpaired, "it would forget the host");
    tamper(
        &studio,
        "UPDATE devices SET public_key =
         (SELECT public_key FROM kept WHERE kept.id = devices.id)",
    );
    mac.reconnect(&studio);
    assert_eq!(send_code(&studio, &mut mac), "runs");
}

#[test]
fn the_switch_on_leaves_terminals_own_rules_alone() {
    let studio = studio();
    let mut phone = required(&studio, "iPhone");
    let terminal = KeyPair::generate().unwrap();
    let network = json!({"type": "terminal_set_network", "network": "127.0.0.1", "allowed": true});
    host(&studio, network).unwrap();
    allow_terminal(&studio, &mut phone, &terminal);
    let nonce = phone.call(json!({"type": "terminal_nonce"})).unwrap();
    let nonce = BASE64.decode(nonce["nonce"].as_str().unwrap()).unwrap();
    let (label, host) = (TERMINAL_SIGNATURE_LABEL, studio.key.id());
    let message = face_id::signed_message(label, TERMINAL_OPEN, &nonce, &host, &phone.id(), "");
    let open = json!({"type": "terminal_open", "nonce": BASE64.encode(&nonce),
        "signature": BASE64.encode(terminal.sign(&message.unwrap())), "cols": 80, "rows": 24});
    let opened = phone.call(open).unwrap();
    assert!(opened.get("opened").is_some(), "unchecked: {opened}");
    assert_eq!(send_code(&studio, &mut phone), "face_id_needed");
    let token = &opened["opened"]["resume_token"];
    assert!(
        !phone.resume(token.as_str().unwrap()),
        "its token is none of Control's"
    );
    let control = phone.check(&studio);
    let attach = json!({"type": "terminal_attach", "cols": 80, "rows": 24, "from": 0,
        "terminal_id": opened["opened"]["terminal_id"], "resume_token": control});
    assert_eq!(phone.call(attach).unwrap(), json!({"face_id_needed": {}}));
    // Any Control device may take Terminal away, checked or not.
    let mut bare = Phone::pair(&studio, "iPad");
    let off = json!({"type": "terminal_turn_off", "device_id": phone.id(), "terminal_id": null});
    assert_eq!(bare.call(off), Ok(json!({})));
}

/// Two devices take turns, one of them new to the switch.
#[test]
fn allow_before_the_switch_and_after_it() {
    let studio = studio();
    let mut before = required(&studio, "iPhone");
    let mut after = Phone::pair(&studio, "iPad");
    assert_eq!(send_code(&studio, &mut after), "face_id_not_set_up");
    after.enrol(&studio);
    assert_eq!(send_code(&studio, &mut after), "face_id_needed");
    for phone in [&mut before, &mut after] {
        phone.check(&studio);
        assert_eq!(send_code(&studio, phone), "runs");
    }
    set(&studio, false).unwrap();
    let studio = edited(studio, |_| {});
    for phone in [&mut before, &mut after] {
        phone.reconnect(&studio);
        assert_eq!(send_code(&studio, phone), "runs", "off");
        let forget = phone.raw(json!({"type": "control_forget"}));
        assert_eq!(
            forget["code"], "face_id_needed",
            "needs a check with the switch off too"
        );
        assert_eq!(
            phone.status().standing,
            ControlStanding::FaceId,
            "the key stays"
        );
        phone.check(&studio);
        assert_eq!(phone.call(json!({"type": "control_forget"})), Ok(json!({})));
        assert_eq!(phone.status().standing, ControlStanding::NoKey);
    }
}
