//! When a host listens: never before the switch's row was read, with the key it listens with.
use super::*;
use ControlSwitchProblem::{NotSaved, Unreadable};

const STATES: [&str; 2] = ["not_required", "required"];
/// More than the steps of `steps` read the key, each with the start before them.
const MOST_READS: usize = 10;

fn turn_on() -> Value {
    json!({"type": "set_remote_access", "enabled": true})
}
fn access() -> Value {
    json!({"type": "control_access"})
}
fn listens(rig: &Rig) -> bool {
    rig.actor.remote.port().is_some()
}
fn required_and_why(rig: &Rig) -> (bool, Option<ControlSwitchProblem>) {
    let switch = &rig.actor.remote.control.switch;
    (switch.required, switch.problem)
}

/// A host that has a device with a key, and its switch's row in `state`.
fn stored(state: &str) -> (Rig, Phone) {
    let mut rig = Rig::new();
    let phone = rig.require();
    put_row(&rig, state, 7);
    (rig, phone)
}
/// Puts a good row in the store, as a program that kept one does.
fn put_row(rig: &Rig, state: &str, number: u64) {
    let change = [7; 16];
    let tag = crate::control::switch_tag(&rig.key, state, number, &change);
    let number = number.to_be_bytes();
    rig.store()
        .execute(
            "INSERT OR REPLACE INTO control_switch (id, state, number, change, tag)
             VALUES (1, ?1, ?2, ?3, ?4)",
            params![state, number, change, tag],
        )
        .unwrap();
}
/// Takes everything of Control's out of the store, kept aside in it, and puts it back.
fn take_out(rig: &Rig) {
    for table in ["control_keys", "control_switch"] {
        let sql =
            format!("CREATE TABLE kept_{table} AS SELECT * FROM {table}; DELETE FROM {table}");
        rig.store().execute_batch(&sql).unwrap();
    }
}
fn put_back(rig: &Rig) {
    for table in ["control_keys", "control_switch"] {
        let sql = format!("INSERT INTO {table} SELECT * FROM kept_{table}");
        rig.store().execute_batch(&sql).unwrap();
    }
}

/// What the host is asked after its start. Once the key was read it is kept, so every order of
/// reads that fail and succeed is a number of reads that fail first, which end at any step.
fn steps(other: &Phone) -> [Value; 8] {
    [
        turn_on(),
        access(),
        turn_on(),
        json!({"type": "set_device_level", "device_id": other.id(), "level": "view_only"}),
        turn_on(),
        json!({"type": "terminal_access"}),
        turn_on(),
        turn_on(),
    ]
}

#[test]
fn a_host_listens_only_once_the_row_was_read_whichever_read_of_the_key_fails() {
    for state in [Some("not_required"), Some("required"), None] {
        let mut listened = 0;
        for unreadable in 0..=MOST_READS {
            let (rig, phone) = stored(state.unwrap_or("required"));
            let other = Phone::pair(&rig, 2);
            if state.is_none() {
                take_out(&rig);
            }
            let mut rig = rig.restart(unreadable);
            for step in steps(&other) {
                let what = format!("{state:?}, {unreadable} unreadable: {step}");
                let _ = rig.host(step);
                if !listens(&rig) {
                    continue;
                }
                let switch = &rig.actor.remote.control.switch;
                assert!(switch.settled, "{what}");
                let required = state == Some("required");
                assert_eq!(required_and_why(&rig), (required, None), "{what}");
                let outcome = match required {
                    true => needed(),
                    false => runs(),
                };
                assert_eq!(phone.change(&mut rig), outcome, "{what}");
            }
            listened += usize::from(listens(&rig));
        }
        // Both were tried: the start and five of the steps read the key, whatever is stored.
        assert!(listened > 5 && listened <= MOST_READS, "{listened}");
    }
}

/// Nothing was stored when the read failed, so the switch was not on for want of it. What is put
/// back before the host listens counts, as at a start.
#[test]
fn keys_and_a_row_put_back_after_a_read_that_failed_are_read_before_the_host_listens() {
    for state in STATES {
        for unreadable in 1..=MOST_READS {
            let (rig, phone) = stored(state);
            let other = Phone::pair(&rig, 2);
            take_out(&rig);
            let mut rig = rig.restart(unreadable);
            assert!(!listens(&rig));
            assert_eq!(required_and_why(&rig), (false, None));
            put_back(&rig);
            for step in steps(&other) {
                let what = format!("{state}, {unreadable} unreadable: {step}");
                let _ = rig.host(step);
                if listens(&rig) {
                    let required = state == "required";
                    assert_eq!(required_and_why(&rig), (required, None), "{what}");
                    let outcome = match required {
                        true => needed(),
                        false => runs(),
                    };
                    assert_eq!(phone.change(&mut rig), outcome, "{what}");
                }
            }
        }
    }
}

#[test]
fn nothing_put_in_the_store_changes_the_switch_once_the_host_has_listened() {
    for state in STATES {
        let (rig, phone) = stored(state);
        let other = Phone::pair(&rig, 2);
        let mut rig = rig.restart(1);
        assert_eq!(required_and_why(&rig), (true, Some(Unreadable)));
        if !listens(&rig) {
            rig.host(turn_on()).unwrap();
        }
        assert!(listens(&rig));
        let held = required_and_why(&rig);
        let outcome = phone.change(&mut rig);
        for older in STATES {
            put_row(&rig, older, 3);
            for step in steps(&other).into_iter().chain([
                json!({"type": "set_remote_access", "enabled": false}),
                turn_on(),
            ]) {
                let what = format!("{state}, an older {older} put back: {step}");
                let _ = rig.host(step);
                assert_eq!(required_and_why(&rig), held, "{what}");
            }
            assert_eq!(phone.change(&mut rig), outcome, "{state}, {older}");
        }
    }
}

/// Who hears that something changed asks again, and each ask reads the key.
#[test]
fn a_read_of_the_key_is_announced_only_when_it_changes_what_is_told() {
    for (state, off_first) in [
        ("required", false),
        ("required", true),
        ("not_required", false),
    ] {
        let what = format!("{state}, off first: {off_first}");
        let (rig, _) = stored(state);
        const UNREADABLE: usize = 10;
        let mut rig = rig.restart(UNREADABLE);
        if off_first {
            let off = json!({"type": "control_set_required", "required": false});
            assert!(rig.host(off).is_err());
        }
        let announced = |rig: &mut Rig| std::mem::take(&mut rig.actor.changes.state);
        let reads = |rig: &mut Rig, times| {
            for _ in 0..times {
                let _ = rig.actor.read_host_key();
            }
        };
        reads(&mut rig, 1);
        announced(&mut rig);
        // The start read it once, and each of these once.
        let asked = if off_first { 3 } else { 2 };
        reads(&mut rig, UNREADABLE - asked);
        assert!(!announced(&mut rig), "nothing changed: {what}");
        assert!(rig.actor.read_host_key().is_ok(), "{what}");
        assert!(announced(&mut rig), "who has what can be told: {what}");
        reads(&mut rig, 3);
        assert!(!announced(&mut rig), "{what}");
    }
}

/// An answer without the host's key and with neither of these problems comes only where nothing of
/// Control is stored: a Mac's page tells by it that no device has a key.
fn says_so_without_its_key_wherever_anything_is_stored(settled_by_off: bool, later: bool) {
    const TABLES: [&str; 3] = ["control_keys", "control_exempt", "control_switch"];
    let off = json!({"type": "control_set_required", "required": false});
    let on_off = |enabled| json!({"type": "set_remote_access", "enabled": enabled});
    let (mut silent, mut unread) = (0, 0);
    // Each table alone and with the others, as a program may leave them too.
    for kept in 0..8 {
        for remote_on in [false, true] {
            for failing in [0, 1, 2, 4, usize::MAX] {
                let (mut rig, phone) = stored("required");
                let other = Phone::pair(&rig, 2);
                rig.exempt(&other, true).unwrap();
                rig.host(on_off(remote_on)).unwrap();
                let take = |rig: &Rig, kept: u8| {
                    for (at, table) in TABLES.iter().enumerate() {
                        if kept >> at & 1 == 0 {
                            let sql = format!(
                                "CREATE TABLE IF NOT EXISTS was_{table} AS SELECT * FROM {table};
                                         DELETE FROM {table};"
                            );
                            rig.store().execute_batch(&sql).unwrap();
                        }
                    }
                };
                // Stored from the start, or put there by a program once the host runs.
                take(&rig, if later { 0 } else { kept });
                let mut rig = rig.restart_with(failing, remote_on);
                let mut check = |rig: &mut Rig, what: &str| {
                    let answer = rig.host(access()).unwrap();
                    let answer: ControlAccess = serde_json::from_value(answer).unwrap();
                    let stored = TABLES.iter().any(|table| {
                        let sql = format!("SELECT count(*) FROM {table}");
                        let count: i64 = rig.store().query_row(&sql, [], |row| row.get(0)).unwrap();
                        count > 0
                    });
                    let key_known = !rig.actor.remote.host_id().is_empty();
                    let said = matches!(answer.switch_problem, Some(NotSaved | Unreadable));
                    if !key_known && !said {
                        assert!(!stored, "{kept} {what}, {failing}, {remote_on}");
                        assert!(answer.devices.iter().all(|d| d.key_id.is_none()));
                        silent += 1;
                    }
                    unread += usize::from(!key_known && stored);
                };
                check(&mut rig, "at the start");
                if settled_by_off {
                    let _ = rig.host(off.clone());
                    check(&mut rig, "off");
                }
                if later {
                    for (at, table) in TABLES.iter().enumerate() {
                        if kept >> at & 1 == 1 {
                            let sql =
                                format!("INSERT OR REPLACE INTO {table} SELECT * FROM was_{table}");
                            rig.store().execute_batch(&sql).unwrap();
                        }
                    }
                    check(&mut rig, "put there later");
                    let _ = rig.host(off.clone());
                    check(&mut rig, "off after that");
                }
                for turned in [true, false] {
                    let _ = rig.host(on_off(turned));
                    check(&mut rig, "remote access turned");
                }
                let forget = json!({"type": "control_disable", "device_id": phone.id()});
                let _ = rig.host(forget);
                check(&mut rig, "a key forgotten");
            }
        }
    }
    assert!(silent > 0 && unread > 0, "{silent} {unread}");
}
#[test]
fn without_its_key_the_host_says_so_wherever_anything_is_stored() {
    says_so_without_its_key_wherever_anything_is_stored(false, false);
}
#[test]
fn without_its_key_and_settled_by_an_off_it_says_so_too() {
    says_so_without_its_key_wherever_anything_is_stored(true, false);
}
#[test]
fn without_its_key_it_says_so_where_something_is_stored_later() {
    says_so_without_its_key_wherever_anything_is_stored(false, true);
}
#[test]
fn without_its_key_and_after_an_off_it_says_so_where_something_is_stored_later() {
    says_so_without_its_key_wherever_anything_is_stored(true, true);
}

/// A page that asks when something is announced would otherwise ask for ever.
#[test]
fn what_a_mac_s_read_is_answered_is_not_announced() {
    for failing in [0, usize::MAX] {
        let (rig, _) = stored("required");
        let mut rig = rig.restart(failing);
        let announced = |rig: &mut Rig, json: Value| {
            let (reply, answer) = async_channel::bounded(1);
            let dirty = rig.actor.handle(Event::Command(command(json), reply));
            rig.actor.save_terminals();
            answer.recv_blocking().unwrap().unwrap();
            std::mem::take(&mut rig.actor.changes.state) | dirty
        };
        for read in [
            "control_access",
            "control_history",
            "terminal_access",
            "terminal_history",
            "remote_access",
        ] {
            let read = json!({"type": read});
            // The first may find the key, or write what waited.
            announced(&mut rig, read.clone());
            for _ in 0..3 {
                assert!(!announced(&mut rig, read.clone()), "{read}, {failing}");
            }
        }
        let change = json!({"type": "dismiss_paired_notice", "device_id": "none"});
        assert!(announced(&mut rig, change), "a change is");
    }
}

#[test]
fn off_while_the_row_is_not_read_stays_off_and_not_saved_once_it_could_be() {
    let (rig, phone) = stored("required");
    let other = Phone::pair(&rig, 2);
    let mut rig = rig.restart(2);
    let off = json!({"type": "control_set_required", "required": false});
    assert!(rig.host(off).is_err());
    for step in steps(&other) {
        let _ = rig.host(step.clone());
        assert_eq!(required_and_why(&rig), (false, Some(NotSaved)), "{step}");
    }
    assert!(listens(&rig));
    assert_eq!(phone.change(&mut rig), runs());
    let rig = rig.restart(0);
    assert_eq!(required_and_why(&rig), (true, None));
}
