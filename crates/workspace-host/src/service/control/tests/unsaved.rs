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

/// The row is gone before anything is taken, so nothing was denied with it.
#[test]
fn what_could_not_be_taken_while_the_row_is_gone_is_denied_once_it_is_back() {
    let takes: [Step; 4] = [
        ("an exemption ended", |rig, phone| {
            drop(rig.exempt(phone, false).unwrap_err())
        }),
        ("Remove", |rig, phone| {
            let remove = json!({"type": "remove_device", "device_id": phone.id()});
            let _ = rig.host(remove);
        }),
        ("View only", |rig, phone| {
            let set = json!({"type": "set_device_level", "device_id": phone.id(),
                             "level": "view_only"});
            rig.host(set).unwrap_err();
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
