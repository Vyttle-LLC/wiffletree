//! A resume needs a key in force, as a check does, and tells of itself only when it moves one.
use super::*;

/// Edits that leave the device's key not in force, though nothing was taken from it.
fn edits(phone: &Phone) -> [(&'static str, String); 4] {
    let other = pairing::KeyPair::generate().unwrap();
    let hex: String = (other.public_key().iter())
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let id = phone.id();
    [
        ("a deleted row", "DELETE FROM control_keys".into()),
        (
            "an edited pairing key",
            format!("UPDATE devices SET public_key = x'{hex}' WHERE id = '{id}'"),
        ),
        (
            "an edited tag",
            "UPDATE control_keys SET tag = x'00'".into(),
        ),
        (
            "a deleted row beside an exemption",
            "DELETE FROM control_keys".into(),
        ),
    ]
}

#[test]
fn a_resume_without_a_key_in_force_moves_nothing_and_ends_nothing() {
    for at in 0..4 {
        let mut rig = Rig::new();
        rig.require();
        let phone = Phone::enrolled(&mut rig, 1);
        let (what, edit) = edits(&phone)[at].clone();
        if what.ends_with("exemption") {
            rig.exempt(&phone, true).unwrap();
        }
        let token = phone.check(&mut rig, &phone.line.clone());
        rig.store()
            .execute_batch("CREATE TABLE kept AS SELECT * FROM control_keys")
            .unwrap();
        rig.store()
            .execute_batch("CREATE TABLE kept_devices AS SELECT * FROM devices")
            .unwrap();
        rig.store().execute_batch(&edit).unwrap();
        let line = phone.another(2);
        let needed = json!({"face_id_needed": {}});
        // The edit is noted the first time it is looked at, which announces the state by itself.
        rig.answer(&line, json!({"type": "control_status"}));
        rig.actor.save_terminals();
        rig.actor.changes.state = false;
        assert_eq!(phone.resume(&mut rig, &line, &token), needed, "{what}");
        assert!(!rig.actor.changes.state, "{what}: no `state` event");
        let checks = &rig.actor.remote.control.checks;
        let now = rig.actor.terminals.now();
        assert!(
            checks.left(1, &phone.id(), now).is_some(),
            "{what}: it stays"
        );
        assert!(checks.left(2, &phone.id(), now).is_none(), "{what}");
        // The key back in force, the token is as good as it was.
        let mend = "UPDATE devices SET public_key =
                        (SELECT public_key FROM kept_devices WHERE kept_devices.id = devices.id);
                    DELETE FROM control_keys; INSERT INTO control_keys SELECT * FROM kept;";
        rig.store().execute_batch(mend).unwrap();
        let resumed = phone.resume(&mut rig, &line, &token);
        assert_eq!(resumed["checked"]["resume_token"], token, "{what}");
    }
}

#[test]
fn only_a_resume_that_moves_a_check_announces_the_state() {
    let mut rig = Rig::new();
    rig.require();
    let phone = Phone::enrolled(&mut rig, 1);
    let token = phone.check(&mut rig, &phone.line.clone());
    let line = phone.another(2);
    let announces = |rig: &mut Rig, token: &str| {
        rig.actor.changes.state = false;
        phone.resume(rig, &line, token);
        rig.actor.changes.state
    };
    assert!(!announces(&mut rig, ""), "a wrong token");
    assert!(announces(&mut rig, &token));
    rig.pass(CHECK_LIFE);
    assert!(!announces(&mut rig, &token), "late");
}
