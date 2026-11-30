//! A command held back for a checkout: it was decided that it may run, so only a revocation of its
//! device meanwhile keeps it from running, however long it waits.
use super::*;

/// A command that waits while any checkout is reserved, what it did, and its answer.
struct Held {
    answer: async_channel::Receiver<std::result::Result<Value, String>>,
}
const TICKET: &str = "some ticket";

fn held(rig: &mut Rig, line: &Arc<DeviceConnection>, owner: &str) -> Held {
    assert!(rig.actor.host.checkout_reservations.acquire(TICKET));
    let (reply, answer) = async_channel::bounded(1);
    rig.actor.process(Event::Remote(ToActor::Command {
        connection: line.clone(),
        command: command(json!({"type": "set_owner_allowed", "entry": owner, "allowed": true})),
        reply,
        sent: async_channel::bounded(1).1,
        code: RefusalCode::default(),
    }));
    assert!(answer.is_empty(), "it waits for the checkout");
    assert_eq!(rig.actor.checkout_deferred.len(), 1);
    Held { answer }
}
/// Ends the checkout and returns what the command got.
fn released(rig: &mut Rig, held: &Held) -> std::result::Result<Value, String> {
    rig.actor.host.checkout_reservations.release(TICKET);
    rig.actor.resume_checkout_commands();
    held.answer.try_recv().expect("it is answered")
}
fn allowed(rig: &Rig) -> bool {
    !rig.actor.host.settings().allowed_owners.is_empty()
}

fn checked(rig: &mut Rig) -> Phone {
    checked_while(rig, true)
}
fn checked_while(rig: &mut Rig, required: bool) -> Phone {
    if required {
        rig.require();
    }
    let phone = Phone::enrolled(rig, 1);
    phone.check(rig, &phone.line.clone());
    phone
}

#[test]
fn it_runs_when_nothing_was_taken_away_though_its_time_or_its_connection_ended() {
    type Meanwhile = (&'static str, fn(&mut Rig, &Phone));
    let cases: [Meanwhile; 7] = [
        ("nothing", |_, _| {}),
        ("the five minutes", |rig, _| rig.pass(CHECK_LIFE)),
        ("an hour", |rig, _| rig.pass(Duration::from_secs(60 * 60))),
        (
            "closed, by the device, a drop or to make room",
            |rig, phone| {
                phone.line.close();
                let connection = phone.line.id;
                rig.actor.remote_message(ToActor::Closed { connection });
            },
        ),
        ("the mark moved to another connection", |rig, phone| {
            let other = phone.another(2);
            phone.check(rig, &other);
        }),
        ("a wrong check and a wrong recovery", |rig, phone| {
            let line = phone.another(2);
            let check = json!({"type": "control_check", "nonce": "", "signature": ""});
            rig.answer(&line, check);
            let new = pairing::KeyPair::generate().unwrap().public_key();
            let recover = json!({"type": "control_recover", "code": "",
                                 "public_key": BASE64.encode(new)});
            let answer = rig.ask(&line, recover);
            assert_eq!(answer, refused(WRONG_RECOVERY_CODE));
        }),
        ("another device's removal", |rig, _| {
            let other = Phone::enrolled(rig, 9);
            let remove = json!({"type": "remove_device", "device_id": other.id()});
            rig.host(remove).unwrap();
        }),
    ];
    for (what, meanwhile) in cases {
        let mut rig = Rig::new();
        let phone = checked(&mut rig);
        let held = held(&mut rig, &phone.line, "octo");
        meanwhile(&mut rig, &phone);
        let answer = released(&mut rig, &held);
        assert!(answer.is_ok(), "{what}: {answer:?}");
        assert!(allowed(&rig), "{what}");
    }
}

#[test]
fn it_does_not_run_once_its_device_was_revoked() {
    type Meanwhile = (&'static str, fn(&mut Rig, &Phone));
    let cases: [Meanwhile; 10] = [
        ("Remove", |rig, phone| {
            let remove = json!({"type": "remove_device", "device_id": phone.id()});
            rig.host(remove).unwrap();
        }),
        ("View only", |rig, phone| {
            let set = json!({"type": "set_device_level", "device_id": phone.id(),
                             "level": "view_only"});
            rig.host(set).unwrap();
        }),
        ("View only and Control again", |rig, phone| {
            for level in ["view_only", "control"] {
                let set = json!({"type": "set_device_level", "device_id": phone.id(),
                                 "level": level});
                rig.host(set).unwrap();
            }
        }),
        ("Forget at the Mac", |rig, phone| {
            let forget = json!({"type": "control_disable", "device_id": phone.id()});
            rig.host(forget).unwrap();
        }),
        ("Forget by the phone", |rig, phone| {
            rig.answer(&phone.line, json!({"type": "control_forget"}));
        }),
        ("an exemption ended", |rig, phone| {
            rig.exempt(phone, false).unwrap();
        }),
        ("paired again", |rig, phone| {
            let (reply, stored) = async_channel::bounded(1);
            rig.actor.remote_message(ToActor::Paired {
                key: phone.device.public_key(),
                name: "iPhone".into(),
                by_qr: false,
                reply,
            });
            stored.try_recv().unwrap().unwrap();
        }),
        ("remote access off and on", |rig, _| {
            for enabled in [false, true] {
                let set = json!({"type": "set_remote_access", "enabled": enabled});
                rig.host(set).unwrap();
            }
        }),
        ("a key allowed in place of the old one", |rig, phone| {
            let id = phone.id();
            let new = pairing::KeyPair::generate().unwrap();
            let host_id = rig.key.id();
            let now = rig.actor.terminals.now();
            let setups = &mut rig.actor.remote.control.setups;
            let secret = setups.open(&id, now).unwrap();
            let (label, public) = (CONTROL_SETUP_LABEL, new.public_key());
            let message = face_id::setup_message(label, &public, &host_id, &id).unwrap();
            let proof = face_id::setup_proof(&secret, &message);
            let here = std::net::Ipv4Addr::LOCALHOST;
            setups.offer(&host_id, &id, &public, &proof, here, now);
            rig.pass(Duration::from_secs(6));
            let allow = json!({"type": "control_allow", "device_id": id, "key_id": new.id()});
            rig.host(allow).unwrap();
        }),
        ("a recovery", |rig, phone| {
            let make = json!({"type": "control_make_code", "device_id": phone.id()});
            let made = rig.host(make).unwrap();
            let code = read_recovery_code(made["code"].as_str().unwrap()).unwrap();
            let new = pairing::KeyPair::generate().unwrap().public_key();
            let recover = json!({"type": "control_recover", "code": BASE64.encode(code),
                                 "public_key": BASE64.encode(new)});
            let line = phone.another(2);
            rig.answer(&line, recover);
        }),
    ];
    for (what, meanwhile) in cases {
        for required in [true, false] {
            let what = format!("{what}, on: {required}");
            let mut rig = Rig::new();
            let phone = checked_while(&mut rig, required);
            let held = held(&mut rig, &phone.line, "octo");
            let before = rig.revocations(&phone);
            meanwhile(&mut rig, &phone);
            assert!(rig.revocations(&phone) > before, "{what}");
            assert_eq!(released(&mut rig, &held), Err(CLOSED.into()), "{what}");
            assert!(!allowed(&rig), "{what}: nothing was done");
        }
    }
}

/// Today's answer, that of a device that was never set up and may give anything.
#[test]
fn with_the_switch_off_it_runs_unless_its_device_was_revoked() {
    for removed in [false, true] {
        let mut rig = Rig::new();
        let phone = Phone::pair(&rig, 1);
        let held = held(&mut rig, &phone.line, "octo");
        phone.line.close();
        if removed {
            let remove = json!({"type": "remove_device", "device_id": phone.id()});
            rig.host(remove).unwrap();
        }
        assert_eq!(released(&mut rig, &held).is_ok(), !removed);
        assert_eq!(allowed(&rig), !removed);
    }
}

#[test]
fn it_does_not_run_either_when_the_store_refused_to_take_it_away() {
    for (what, trigger, json) in [
        (
            "Forget",
            "DELETE ON control_keys",
            (|id| json!({"type": "control_disable", "device_id": id})) as fn(String) -> Value,
        ),
        (
            "View only",
            "UPDATE OF level ON devices",
            |id| json!({"type": "set_device_level", "device_id": id, "level": "view_only"}),
        ),
        (
            "Remove",
            "DELETE ON devices",
            |id| json!({"type": "remove_device", "device_id": id}),
        ),
    ] {
        for required in [true, false] {
            let mut rig = Rig::new();
            let phone = checked_while(&mut rig, required);
            let held = held(&mut rig, &phone.line, "octo");
            let trigger =
                format!("CREATE TRIGGER no BEFORE {trigger} BEGIN SELECT RAISE(ABORT, 'no'); END");
            rig.store().execute_batch(&trigger).unwrap();
            assert!(rig.host(json(phone.id())).is_err(), "{what}");
            assert_eq!(released(&mut rig, &held), Err(CLOSED.into()), "{what}");
            assert!(!allowed(&rig), "{what}");
        }
    }
}

/// Held back again by a second checkout, it is still the device's.
#[test]
fn held_back_twice_it_is_still_its_devices() {
    let mut rig = Rig::new();
    let phone = checked(&mut rig);
    let held = held(&mut rig, &phone.line, "octo");
    rig.actor.host.checkout_reservations.acquire("another");
    rig.actor.host.checkout_reservations.release(TICKET);
    rig.actor.resume_checkout_commands();
    assert!(held.answer.is_empty(), "it waits for the other");
    let remove = json!({"type": "remove_device", "device_id": phone.id()});
    rig.host(remove).unwrap();
    rig.actor.host.checkout_reservations.release("another");
    rig.actor.resume_checkout_commands();
    assert_eq!(held.answer.try_recv().unwrap(), Err(CLOSED.into()));
    assert!(!allowed(&rig));
}

/// Turning the switch on takes back what was given without a check and waits.
#[test]
fn the_switch_going_on_revokes_what_waits_and_ends_no_check() {
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    phone.check(&mut rig, &phone.line.clone());
    let held = held(&mut rig, &phone.line, "octo");
    let before = rig.revocations(&phone);
    rig.require();
    assert!(rig.revocations(&phone) > before);
    assert_eq!(released(&mut rig, &held), Err(CLOSED.into()));
    assert_eq!(phone.change(&mut rig), runs(), "it is still checked");
    let off = json!({"type": "control_set_required", "required": false});
    let before = rig.revocations(&phone);
    rig.host(off).unwrap();
    assert_eq!(rig.revocations(&phone), before, "off takes nothing away");
    let status = rig.answer(&phone.line, json!({"type": "control_status"}));
    assert_eq!(status["ends_in_ms"], 300_000, "nor ends a check");
}

#[test]
fn the_switch_that_could_not_be_written_on_revokes_nothing() {
    let mut rig = Rig::new();
    let phone = Phone::enrolled(&mut rig, 1);
    let make = json!({"type": "control_make_code", "device_id": phone.id()});
    rig.host(make).unwrap();
    phone.check(&mut rig, &phone.line.clone());
    let held = held(&mut rig, &phone.line, "octo");
    let before = rig.revocations(&phone);
    let locked = rig.store();
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    let on = json!({"type": "control_set_required", "required": true});
    assert!(rig.host(on).is_err());
    locked.execute_batch("ROLLBACK").unwrap();
    assert_eq!(rig.revocations(&phone), before);
    assert!(released(&mut rig, &held).is_ok());
}

/// One that the host itself gave is no device's.
#[test]
fn the_hosts_own_runs_whatever_becomes_of_the_devices() {
    let mut rig = Rig::new();
    let phone = checked(&mut rig);
    assert!(rig.actor.host.checkout_reservations.acquire(TICKET));
    let (reply, answer) = async_channel::bounded(1);
    let own = command(json!({"type": "set_owner_allowed", "entry": "octo", "allowed": true}));
    rig.actor.process(Event::Command(own, reply));
    assert!(answer.is_empty());
    let remove = json!({"type": "remove_device", "device_id": phone.id()});
    rig.host(remove).unwrap();
    let held = Held { answer };
    assert!(released(&mut rig, &held).is_ok());
}
