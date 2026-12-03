//! Sequences of challenge answers: only a stored device that signed this connection's challenge
//! is accepted, at the level the host holds for it then.
use crate::fuzz_support::*;
use crate::remote_support::{Studio, base64};
use ::base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use proptest::{prelude::*, test_runner::TestCaseError};
use serde_json::{Value, json};
use workspace_core::{
    AccessLevel, Command, V1_PATH,
    pairing::{self, KeyPair},
};

#[derive(Clone, Debug)]
enum Signed {
    Right,
    /// With another paired device's key.
    ByAnother,
    /// The challenge of the connection before.
    EarlierChallenge,
    AnotherHost,
    /// For the other paired device's id.
    AnotherId,
    /// Without the label, or without an id.
    Unlabelled,
    Changed(Vec<Change>),
    Text(String),
}
#[derive(Clone, Debug)]
enum Named {
    Own,
    Another,
    Upper,
    Unknown,
    Changed(Vec<Change>),
}
#[derive(Clone, Debug)]
enum Between {
    Nothing,
    Remove,
    Level(bool),
}
#[derive(Clone, Debug)]
enum Step {
    /// Pairs the device again, if it was removed.
    Pair,
    Answer(Signed, Named, Between),
    /// An answer that is not one, or one with changes.
    Message(Vec<Change>),
    /// Anything, accepted or not, before an answer.
    Json(Value),
}
fn step() -> impl Strategy<Value = Step> {
    let signed = prop_oneof![
        5 => Just(Signed::Right),
        1 => Just(Signed::ByAnother),
        1 => Just(Signed::EarlierChallenge),
        1 => Just(Signed::AnotherHost),
        1 => Just(Signed::AnotherId),
        1 => Just(Signed::Unlabelled),
        2 => changes().prop_map(Signed::Changed),
        1 => any::<String>().prop_map(Signed::Text),
    ];
    let named = prop_oneof![
        5 => Just(Named::Own),
        1 => Just(Named::Another),
        1 => Just(Named::Upper),
        1 => Just(Named::Unknown),
        2 => changes().prop_map(Named::Changed),
    ];
    let between = prop_oneof![
        6 => Just(Between::Nothing),
        1 => Just(Between::Remove),
        2 => any::<bool>().prop_map(Between::Level),
    ];
    prop_oneof![
        2 => Just(Step::Pair),
        8 => (signed, named, between).prop_map(|(s, n, b)| Step::Answer(s, n, b)),
        2 => changes().prop_map(Step::Message),
        1 => json_value().prop_map(Step::Json),
    ]
}

struct Devices {
    device: KeyPair,
    another: KeyPair,
    /// The level the host holds for `device`, while it is paired.
    level: Option<AccessLevel>,
    earlier: Vec<u8>,
}

fn run(
    studio: &Studio,
    port: u16,
    devices: &mut Devices,
    step: &Step,
) -> Result<(), TestCaseError> {
    let (signed, named, between) = match step {
        Step::Pair => {
            if devices.level.is_none() {
                studio.pair(&devices.device, "iPhone");
                devices.level = Some(AccessLevel::Control);
            }
            return Ok(());
        }
        Step::Answer(signed, named, between) => (signed, named, between),
        Step::Message(changes) => {
            let answer = json!({"device_id": devices.device.id(), "signature": base64(&[7; 64])});
            return refused(port, &changed_json(&answer, changes));
        }
        Step::Json(value) => return refused(port, &value.to_string()),
    };
    let (mut socket, challenge) = challenged(port)?;
    let (device, another) = (&devices.device, &devices.another);
    let host_id = studio.key.id();
    let id = match named {
        Named::Own => device.id(),
        Named::Another => another.id(),
        Named::Upper => device.id().to_uppercase(),
        Named::Unknown => KeyPair::generate().unwrap().id(),
        Named::Changed(changes) => {
            String::from_utf8_lossy(&changed(device.id().as_bytes(), changes)).into_owned()
        }
    };
    let over = |challenge: &[u8], host: &str, id: &str| {
        pairing::challenge_message(challenge, host, id).unwrap_or_default()
    };
    let genuine = device.sign(&over(&challenge, &host_id, &device.id()));
    let signature = match signed {
        Signed::Right => base64(&genuine),
        Signed::ByAnother => base64(&another.sign(&over(&challenge, &host_id, &device.id()))),
        Signed::EarlierChallenge => {
            base64(&device.sign(&over(&devices.earlier, &host_id, &device.id())))
        }
        Signed::AnotherHost => base64(&device.sign(&over(&challenge, &another.id(), &device.id()))),
        Signed::AnotherId => base64(&device.sign(&over(&challenge, &host_id, &another.id()))),
        Signed::Unlabelled => {
            let message = over(&challenge, &host_id, &device.id());
            base64(&device.sign(&message["wiffletree-challenge-v1".len()..]))
        }
        Signed::Changed(changes) => base64(&changed(&genuine, changes)),
        Signed::Text(text) => text.clone(),
    };
    match between {
        Between::Nothing => {}
        Between::Remove if devices.level.take().is_some() => {
            let device_id = device.id();
            studio.host(Command::RemoveDevice { device_id }).unwrap();
        }
        Between::Remove => {}
        Between::Level(control) if devices.level.is_some() => {
            let level = match control {
                true => AccessLevel::Control,
                false => AccessLevel::ViewOnly,
            };
            studio.level(device, level);
            devices.level = Some(level);
        }
        Between::Level(_) => {}
    }
    devices.earlier = challenge;
    let right = BASE64
        .decode(&signature)
        .is_ok_and(|given| given == genuine);
    let expected = devices.level.filter(|_| right && id == device.id());
    put(
        &mut socket,
        &json!({"device_id": id, "signature": signature}).to_string(),
    );
    let verdict = match take(&mut socket) {
        Got::Text(verdict) => verdict,
        Got::Closed => Value::Null,
        Got::Nothing => return Err(TestCaseError::fail("no verdict")),
    };
    match expected {
        Some(level) => {
            let level = serde_json::to_value(level).unwrap();
            prop_assert_eq!(&verdict["accepted"]["level"], &level, "{}", verdict);
        }
        None => prop_assert_eq!(verdict, json!("unpaired")),
    }
    Ok(())
}

fn challenged(port: u16) -> Result<(Socket, Vec<u8>), TestCaseError> {
    let Some(mut socket) = web_socket(port, V1_PATH) else {
        return Err(TestCaseError::fail("a genuine upgrade failed"));
    };
    let Got::Text(challenge) = take(&mut socket) else {
        return Err(TestCaseError::fail("no challenge"));
    };
    let challenge = challenge["challenge"].as_str().unwrap_or_default();
    Ok((socket, BASE64.decode(challenge).unwrap()))
}

/// `answer` opens nothing, and no later message on its connection is answered.
fn refused(port: u16, answer: &str) -> Result<(), TestCaseError> {
    let (mut socket, _) = challenged(port)?;
    put(&mut socket, answer);
    put(
        &mut socket,
        r#"{"version":2,"id":"a","command":{"type":"snapshot"}}"#,
    );
    loop {
        match take(&mut socket) {
            Got::Text(message) => prop_assert_eq!(message, json!("unpaired")),
            Got::Closed => return Ok(()),
            Got::Nothing => return Err(TestCaseError::fail("the connection stays open")),
        }
    }
}

#[test]
fn open_challenge_sequences() {
    let host = Fuzzed::new();
    let steps = prop::collection::vec(step(), 1..12);
    fuzz("open_challenge_sequences", steps, move |steps| {
        host.case(|studio, port| {
            let mut devices = Devices {
                device: KeyPair::generate().unwrap(),
                another: KeyPair::generate().unwrap(),
                level: Some(AccessLevel::Control),
                earlier: vec![7; 64],
            };
            studio.pair(&devices.device, "iPhone");
            studio.pair(&devices.another, "Another");
            for step in &steps {
                run(studio, port, &mut devices, step)?;
            }
            for device in studio.devices() {
                let device_id = device.id;
                studio.host(Command::RemoveDevice { device_id }).unwrap();
            }
            Ok(())
        })
    });
}
