//! Who is signed in, and at what level.
use super::*;

#[derive(Debug, PartialEq)]
enum Verdict {
    Accepted(AccessLevel),
    Unpaired,
    /// The connection closes, and the device tries again.
    None,
}

/// What a connection that says it is `device` and signs with `key` is told.
fn sign_in(rig: &mut Rig, device: &str, key: &pairing::KeyPair) -> Verdict {
    let signed = pairing::challenge_message(&[3; 32], &rig.key.id(), device).unwrap();
    let (reply, verdict) = async_channel::bounded(1);
    rig.actor.remote_message(ToActor::Authenticate {
        device: device.into(),
        signature: key.sign(&signed),
        signed,
        reply,
    });
    match verdict.try_recv() {
        Ok(Some(level)) => Verdict::Accepted(level),
        Ok(None) => Verdict::Unpaired,
        Err(_) => Verdict::None,
    }
}

/// A program puts its own key in an exempt device's row, signs in as it, and puts the right key
/// back, so that the exemption's tag would hold for a connection it never belonged to.
#[test]
fn a_pairing_key_swapped_in_the_store_signs_no_one_in_and_nothing_it_sends_runs() {
    let mut rig = Rig::new();
    rig.require();
    let mac = Phone::pair(&rig, 1);
    rig.exempt(&mac, true).unwrap();
    let own = mac.device.clone();
    let program = pairing::KeyPair::generate().unwrap();
    let control = Verdict::Accepted(AccessLevel::Control);
    assert_eq!(sign_in(&mut rig, &mac.id(), &own), control);
    let swap = |rig: &Rig, key: &pairing::KeyPair| {
        let sql = "UPDATE devices SET public_key = ?1 WHERE id = ?2";
        rig.store()
            .execute(sql, params![key.public_key(), mac.id()])
            .unwrap();
    };
    swap(&rig, &program);
    assert_eq!(sign_in(&mut rig, &mac.id(), &program), Verdict::None);
    assert_eq!(sign_in(&mut rig, &mac.id(), &own), Verdict::None);
    // Were it signed in all the same, its exemption would not hold meanwhile.
    assert_eq!(mac.change(&mut rig), not_set_up());
    swap(&rig, &own);
    assert_eq!(sign_in(&mut rig, &mac.id(), &own), control);
    assert_eq!(sign_in(&mut rig, &mac.id(), &program), Verdict::Unpaired);
    // A key that is none, or of another device.
    let other = Phone::pair(&rig, 2);
    swap(&rig, &other.device);
    assert_eq!(sign_in(&mut rig, &mac.id(), &other.device), Verdict::None);
}

#[test]
fn a_removal_that_was_not_saved_is_unpaired_at_sign_in_and_for_every_command() {
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::enrolled(&mut rig, 1);
    phone.check(&mut rig, &phone.line.clone());
    rig.store()
        .execute_batch(
            "CREATE TRIGGER no BEFORE DELETE ON devices BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();
    let remove = json!({"type": "remove_device", "device_id": phone.id()});
    let refused_so = rig.host(remove.clone()).unwrap_err();
    assert!(refused_so.contains("refused only until Wiffletree restarts"));
    let own = phone.device.clone();
    assert_eq!(sign_in(&mut rig, &phone.id(), &own), Verdict::Unpaired);
    for command in [
        change(),
        json!({"type": "snapshot"}),
        json!({"type": "control_status"}),
        json!({"type": "terminal_status"}),
        json!({"type": "list_folder", "path": "~"}),
        json!({"type": "open_pairing"}),
    ] {
        let answer = rig.ask(&phone.line, command.clone());
        assert_eq!(answer, refused(UNPAIRED), "{command}");
    }
    // Asked about in memory, before the store is, which may not be readable.
    let damage = |from, to| format!("ALTER TABLE devices RENAME COLUMN {from} TO {to}");
    let store = rig.store();
    store.execute_batch(&damage("level", "other")).unwrap();
    assert_eq!(sign_in(&mut rig, &phone.id(), &own), Verdict::Unpaired);
    assert_eq!(phone.change(&mut rig), refused(UNPAIRED));
    store.execute_batch(&damage("other", "level")).unwrap();
    // Setting Control, once stored, drops it.
    let set = json!({"type": "set_device_level", "device_id": phone.id(), "level": "control"});
    rig.host(set).unwrap();
    let control = Verdict::Accepted(AccessLevel::Control);
    assert_eq!(sign_in(&mut rig, &phone.id(), &own), control);
    assert_eq!(phone.change(&mut rig), not_set_up(), "its key is gone");
}

#[test]
fn a_lowering_that_was_not_saved_is_view_only_at_sign_in_and_for_every_command() {
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    rig.exempt(&phone, true).unwrap();
    rig.store()
        .execute_batch(
            "CREATE TRIGGER no BEFORE UPDATE OF level ON devices
             BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();
    let lower = json!({"type": "set_device_level", "device_id": phone.id(), "level": "view_only"});
    assert!(rig.host(lower).is_err());
    let own = phone.device.clone();
    let view_only = Verdict::Accepted(AccessLevel::ViewOnly);
    assert_eq!(sign_in(&mut rig, &phone.id(), &own), view_only);
    for required in [false, true] {
        if required {
            rig.store().execute_batch("DROP TRIGGER no").unwrap();
            rig.require();
        }
        for refused_to_it in [
            change(),
            json!({"type": "control_status"}),
            json!({"type": "terminal_status"}),
        ] {
            let answer = rig.ask(&phone.line, refused_to_it.clone());
            assert_eq!(answer, refused(VIEW_ONLY), "{refused_to_it}");
        }
        let read = json!({"type": "snapshot"});
        assert_eq!(rig.ask(&phone.line, read.clone()), Outcome::Runs(read));
        let list = rig.ask(&phone.line, json!({"type": "list_folder", "path": "~"}));
        let words = "View only lists folders within what the host serves, not its home folder";
        assert_eq!(list, refused(words));
    }
    let other = Phone::pair(&rig, 2);
    assert_eq!(
        sign_in(&mut rig, &other.id(), &other.device.clone()),
        Verdict::Accepted(AccessLevel::Control),
        "another's is as it was"
    );
}

/// A key or an exemption that was not deleted denies Control, and neither signing in, reading nor
/// Terminal.
#[test]
fn a_denied_key_or_exemption_signs_in_and_reads() {
    for (table, take) in [
        (
            "control_keys",
            (|id| json!({"type": "control_disable", "device_id": id})) as fn(String) -> Value,
        ),
        (
            "control_exempt",
            |id| json!({"type": "control_exempt", "device_id": id, "exempt": false}),
        ),
    ] {
        let mut rig = Rig::new();
        rig.require();
        let phone = Phone::enrolled(&mut rig, 1);
        rig.exempt(&phone, true).unwrap();
        let trigger = format!(
            "CREATE TRIGGER no BEFORE DELETE ON {table} BEGIN SELECT RAISE(ABORT, 'no'); END"
        );
        rig.store().execute_batch(&trigger).unwrap();
        assert!(rig.host(take(phone.id())).is_err());
        let own = phone.device.clone();
        let control = Verdict::Accepted(AccessLevel::Control);
        assert_eq!(sign_in(&mut rig, &phone.id(), &own), control, "{table}");
        let read = json!({"type": "snapshot"});
        assert_eq!(rig.ask(&phone.line, read.clone()), Outcome::Runs(read));
        let status = rig.answer(&phone.line, json!({"type": "terminal_status"}));
        assert_eq!(status["enabled"], false, "answered by Terminal's own rules");
        assert_eq!(
            phone.change(&mut rig),
            not_set_up(),
            "{table}: and never asked for a face"
        );
        assert_eq!(
            rig.ask(&phone.line, json!({"type": "control_nonce"})),
            not_set_up()
        );
        assert_eq!(
            rig.ask(&phone.line, json!({"type": "control_forget"})),
            not_set_up()
        );
        // The denial is asked about before the key is read: a table no one can read says the same.
        rig.store()
            .execute_batch("ALTER TABLE control_keys RENAME COLUMN tag TO other")
            .unwrap();
        assert_eq!(phone.change(&mut rig), not_set_up(), "{table}");
        assert_eq!(
            rig.ask(&phone.line, json!({"type": "control_nonce"})),
            not_set_up()
        );
        let check = json!({"type": "control_check", "nonce": "", "signature": ""});
        assert_eq!(
            rig.answer(&phone.line, check),
            json!({"face_id_needed": {}})
        );
    }
}
