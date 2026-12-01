//! What was taken and not saved stays denied while any of it is still stored, whatever becomes of
//! the device's row: a program that takes that row away can put it back.
use super::*;
use std::time::Instant;

fn retry(rig: &mut Rig) {
    rig.actor.terminals.retry = Instant::now();
    rig.actor.save_terminals();
}

/// Every delete of a host that runs fails.
fn fail_deletes(rig: &Rig, tables: &[&str]) {
    for table in tables {
        let sql = format!(
            "CREATE TRIGGER no_{table} BEFORE DELETE ON {table}
             BEGIN SELECT RAISE(ABORT, 'no'); END"
        );
        rig.store().execute_batch(&sql).unwrap();
    }
}
/// A program takes the device's row alone, past the trigger and the cascade.
fn take_row(rig: &Rig) {
    let sql = "PRAGMA foreign_keys = OFF; DROP TRIGGER IF EXISTS no_devices;
               CREATE TABLE kept_devices AS SELECT * FROM devices; DELETE FROM devices;";
    rig.store().execute_batch(sql).unwrap();
}
fn put_row_back(rig: &Rig) {
    let sql = "PRAGMA foreign_keys = OFF; INSERT INTO devices SELECT * FROM kept_devices;";
    rig.store().execute_batch(sql).unwrap();
}

type Step = (&'static str, fn(&mut Rig, &Phone));

/// What the host tells its human it denies the device, and whether it lists it at all.
fn told(rig: &mut Rig, phone: &Phone) -> Option<Vec<ControlUnsaved>> {
    let access = rig.host(json!({"type": "control_access"})).unwrap();
    let access: ControlAccess = serde_json::from_value(access).unwrap();
    let mut devices = access.devices.into_iter();
    let listed = devices.find(|device| device.device_id == phone.id())?;
    assert_eq!(listed.short_id, phone.id()[..8]);
    if !listed.not_saved.is_empty() {
        assert_eq!(
            (listed.standing, listed.key_id),
            (ControlStanding::NoKey, None)
        );
    }
    Some(listed.not_saved)
}

/// Each thing that is taken and not saved is told, by itself and beside others, until the store
/// has taken it or the host is another one.
#[test]
fn what_was_not_saved_is_told_until_it_is_or_the_host_restarts() {
    use ControlUnsaved::{Exemption, Key, Level, Row};
    let disable = |phone: &Phone| json!({"type": "control_disable", "device_id": phone.id()});
    let require =
        |phone: &Phone| json!({"type": "control_exempt", "device_id": phone.id(), "exempt": false});
    let lower = |phone: &Phone| json!({"type": "set_device_level", "device_id": phone.id(), "level": "view_only"});
    let remove = |phone: &Phone| json!({"type": "remove_device", "device_id": phone.id()});
    let (keys, exempt, row) = (
        "DELETE ON control_keys",
        "DELETE ON control_exempt",
        "DELETE ON devices",
    );
    let level = "UPDATE ON devices";
    type Give<'a> = &'a dyn Fn(&Phone) -> Value;
    let cases: [(&[&str], &[Give], &[ControlUnsaved]); 8] = [
        (&[keys], &[&disable], &[Key]),
        (&[exempt], &[&require], &[Exemption]),
        (&[level], &[&lower], &[Level]),
        (&[row], &[&remove], &[Row]),
        (&[keys, exempt], &[&disable, &require], &[Key, Exemption]),
        (&[exempt], &[&lower], &[Exemption]),
        (&[exempt, level], &[&lower], &[Exemption, Level]),
        (&[keys, exempt, row], &[&remove], &[Key, Exemption, Row]),
    ];
    for restarts in [false, true] {
        for (fails, given, expected) in cases {
            let what = format!("{expected:?}, restarts: {restarts}");
            let mut rig = Rig::new();
            let phone = Phone::enrolled(&mut rig, 1);
            let other = Phone::enrolled(&mut rig, 2);
            rig.exempt(&phone, true).unwrap();
            assert_eq!(told(&mut rig, &phone), Some(vec![]), "{what}");
            for (at, write) in fails.iter().enumerate() {
                let sql = format!(
                    "CREATE TRIGGER no_{at} BEFORE {write} BEGIN SELECT RAISE(ABORT, 'no'); END"
                );
                rig.store().execute_batch(&sql).unwrap();
            }
            for give in given {
                rig.host(give(&phone)).unwrap_err();
            }
            assert_eq!(told(&mut rig, &phone).as_deref(), Some(expected), "{what}");
            assert_eq!(told(&mut rig, &other), Some(vec![]), "{what}");
            retry(&mut rig);
            assert_eq!(told(&mut rig, &phone).as_deref(), Some(expected), "{what}");
            if restarts {
                rig = rig.restart(0);
                assert_eq!(told(&mut rig, &phone), Some(vec![]), "{what}");
                continue;
            }
            for at in 0..fails.len() {
                let sql = format!("DROP TRIGGER no_{at}");
                rig.store().execute_batch(&sql).unwrap();
            }
            // No record is taken, which would be announced too.
            let spoil = "ALTER TABLE control_notes RENAME TO was_control_notes;
                         ALTER TABLE terminal_notes RENAME TO was_terminal_notes;";
            rig.store().execute_batch(spoil).unwrap();
            rig.actor.terminals.records.clear();
            std::mem::take(&mut rig.actor.changes.state);
            retry(&mut rig);
            assert!(rig.actor.changes.state, "it is announced: {what}");
            let after = match expected.contains(&Row) {
                true => None,
                false => Some(vec![]),
            };
            assert_eq!(told(&mut rig, &phone), after, "{what}");
        }
    }
}

/// A key that is Terminal's is not Control's to tell.
#[test]
fn what_is_kept_from_terminal_alone_is_not_told() {
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    rig.actor.saved(Unsaved::Key(phone.id()), false);
    assert_eq!(told(&mut rig, &phone), Some(vec![]));
}

/// The row can be put back, so what is denied is told without it.
#[test]
fn a_device_that_is_gone_is_told_of_while_something_of_it_is_denied() {
    use ControlUnsaved::{Exemption, Key, Row};
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    rig.exempt(&phone, true).unwrap();
    fail_deletes(&rig, &["control_keys", "control_exempt", "devices"]);
    let remove = json!({"type": "remove_device", "device_id": phone.id()});
    rig.host(remove).unwrap_err();
    assert_eq!(told(&mut rig, &phone), Some(vec![Key, Exemption, Row]));
    take_row(&rig);
    assert_eq!(told(&mut rig, &phone), Some(vec![Key, Exemption, Row]));
    let access = rig.host(json!({"type": "control_access"})).unwrap();
    let devices = access["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["name"], "A device");
    retry(&mut rig);
    assert_eq!(told(&mut rig, &phone), Some(vec![Key, Exemption]));
    put_row_back(&rig);
    assert_eq!(told(&mut rig, &phone), Some(vec![Key, Exemption]));
}

#[test]
fn a_row_that_is_gone_drops_no_denial_of_what_is_still_stored() {
    let remove: fn(&mut Rig, &Phone) = |rig, phone| {
        let remove = json!({"type": "remove_device", "device_id": phone.id()});
        let _ = rig.host(remove);
    };
    let steps: [Step; 3] = [
        ("tried again by itself", |rig, _| retry(rig)),
        ("Remove again", remove),
        ("both", |rig, phone| {
            retry(rig);
            let remove = json!({"type": "remove_device", "device_id": phone.id()});
            let _ = rig.host(remove);
        }),
    ];
    for (table, key_too) in [
        ("control_exempt", false),
        ("control_exempt", true),
        ("control_keys", true),
    ] {
        for (step, meanwhile) in &steps {
            let what = format!("{table}, a key: {key_too}, {step}");
            let mut rig = Rig::new();
            rig.require();
            let phone = match key_too {
                true => Phone::enrolled(&mut rig, 1),
                false => Phone::pair(&rig, 1),
            };
            let exempt = table == "control_exempt";
            if exempt {
                rig.exempt(&phone, true).unwrap();
                assert_eq!(phone.change(&mut rig), runs(), "{what}: exempt");
            }
            fail_deletes(&rig, &["devices", "control_exempt", "control_keys"]);
            remove(&mut rig, &phone);
            take_row(&rig);
            meanwhile(&mut rig, &phone);
            put_row_back(&rig);
            assert!(rig.actor.terminals.denies_control(&phone.id()), "{what}");
            assert_eq!(phone.change(&mut rig), not_set_up(), "{what}");
            let nonce = rig.ask(&phone.line, json!({"type": "control_nonce"}));
            assert_eq!(nonce, not_set_up(), "{what}");
            // Once the store takes it, it is gone and nothing is denied any more.
            let mend = "DROP TRIGGER no_control_exempt; DROP TRIGGER no_control_keys;";
            rig.store().execute_batch(mend).unwrap();
            retry(&mut rig);
            assert!(!rig.actor.terminals.denies_control(&phone.id()), "{what}");
            let id = phone.id();
            for table in ["control_keys", "control_exempt"] {
                let sql = format!("SELECT count(*) FROM {table} WHERE device_id = ?1");
                let left: i64 = (rig.store())
                    .query_row(&sql, [&id], |row| row.get(0))
                    .unwrap();
                assert_eq!(left, 0, "{what}: {table}");
            }
        }
    }
}

/// Nothing says that a device had what the store could not be asked about.
#[test]
fn a_take_from_a_table_that_cannot_be_read_is_denied_and_noted_and_not_recorded_as_one() {
    let takes: [Step; 3] = [
        ("Forget", |rig, phone| {
            let forget = json!({"type": "control_disable", "device_id": phone.id()});
            rig.host(forget).unwrap_err();
        }),
        ("an exemption ended", |rig, phone| {
            drop(rig.exempt(phone, false).unwrap_err())
        }),
        ("pairing", |rig, phone| {
            let (reply, stored) = async_channel::bounded(1);
            rig.actor.remote_message(ToActor::Paired {
                key: phone.device.public_key(),
                name: "iPhone".into(),
                by_qr: false,
                reply,
            });
            stored.try_recv().unwrap().unwrap_err();
        }),
    ];
    for (what, take) in &takes {
        // A device the host does not know: the id is made up.
        let mut rig = Rig::new();
        let unknown = {
            let elsewhere = Rig::new();
            Phone::pair(&elsewhere, 1)
        };
        let damage = "ALTER TABLE control_keys RENAME TO gone_keys;
                      ALTER TABLE control_exempt RENAME TO gone_exempt;";
        rig.store().execute_batch(damage).unwrap();
        take(&mut rig, &unknown);
        assert!(
            rig.actor.terminals.denies_control(&unknown.id()),
            "{what}: it may have had it"
        );
        let history = rig.host(json!({"type": "control_history"})).unwrap();
        let kinds: Vec<_> = (history["changes"].as_array().unwrap().iter())
            .map(|change| change["kind"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(kinds, ["not_saved"], "{what}");
        let notes = "SELECT count(*) FROM control_notes WHERE kind = 'not_saved'";
        let notes: i64 = (rig.store())
            .query_row(notes, [], |row| row.get(0))
            .unwrap();
        assert_eq!(notes, 1, "{what}");
    }
}

/// Where it is known that there was one, that is recorded though it is not saved.
#[test]
fn a_take_of_a_row_that_was_there_is_recorded_though_the_store_refused_it() {
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    fail_deletes(&rig, &["control_keys"]);
    let forget = json!({"type": "control_disable", "device_id": phone.id()});
    rig.host(forget).unwrap_err();
    let history = rig.host(json!({"type": "control_history"})).unwrap();
    let changes = history["changes"].as_array().unwrap();
    assert!(changes.iter().any(|change| change["kind"] == "forgotten"));
}

/// The row is gone before anything is taken, so nothing was denied with it.
#[test]
fn what_could_not_be_taken_while_the_row_is_gone_is_denied_once_it_is_back() {
    let takes: [Step; 4] = [
        ("an exemption ended", |rig, phone| {
            drop(rig.exempt(phone, false).unwrap_err())
        }),
        ("Remove", |rig, phone| {
            let remove = json!({"type": "remove_device", "device_id": phone.id()});
            let refused = rig.host(remove).unwrap_err();
            assert!(refused.contains(ACCESS_NOT_SAVED), "Remove: {refused}");
        }),
        ("View only", |rig, phone| {
            let set = json!({"type": "set_device_level", "device_id": phone.id(),
                             "level": "view_only"});
            let refused = rig.host(set).unwrap_err();
            assert!(refused.contains(ACCESS_NOT_SAVED), "View only: {refused}");
        }),
        ("paired again", |rig, phone| {
            let (reply, stored) = async_channel::bounded(1);
            rig.actor.remote_message(ToActor::Paired {
                key: phone.device.public_key(),
                name: "iPhone".into(),
                by_qr: false,
                reply,
            });
            stored.try_recv().unwrap().unwrap_err();
        }),
    ];
    for (damage, mend) in [
        (
            "CREATE TRIGGER no BEFORE DELETE ON control_exempt BEGIN SELECT RAISE(ABORT, 'no'); END",
            "DROP TRIGGER no",
        ),
        (
            "ALTER TABLE control_exempt RENAME TO gone",
            "ALTER TABLE gone RENAME TO control_exempt",
        ),
    ] {
        for (what, take) in &takes {
            let mut rig = Rig::new();
            rig.require();
            let mac = Phone::pair(&rig, 1);
            rig.exempt(&mac, true).unwrap();
            rig.store().execute_batch(damage).unwrap();
            take_row(&rig);
            take(&mut rig, &mac);
            put_row_back(&rig);
            rig.store().execute_batch(mend).unwrap();
            assert!(
                rig.actor.terminals.denies_control(&mac.id()),
                "{what}, {damage}"
            );
            assert_eq!(mac.change(&mut rig), not_set_up(), "{what}, {damage}");
        }
    }
}
