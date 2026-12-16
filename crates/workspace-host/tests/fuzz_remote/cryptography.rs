//! The parsing and checks an unauthenticated peer's messages meet, called directly, so millions
//! of inputs reach them.
use crate::fuzz_support::*;
use crate::remote_support::base64;
use ::base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use proptest::prelude::*;
use serde_json::json;
use workspace_core::{
    ChallengeAnswer, HelloLine, PairConfirm, PairStart, Request,
    pairing::{self, CodeExchange, KeyPair, Side},
};

/// Keys and messages an attacker would choose: the identity, the curves' edges and small points.
fn points() -> impl Strategy<Value = Vec<u8>> {
    let device = KeyPair::generate().unwrap().public_key();
    let compressed = [&[2 | (device[64] & 1)], &device[1..33]].concat();
    let spake = |side: u8, point: [u8; 32]| [&[side][..], &point].concat();
    let mut one = [0u8; 32];
    one[0] = 1;
    let mut minus_one = [0xffu8; 32];
    minus_one[0] = 0xec;
    minus_one[31] = 0x7f;
    let chosen = vec![
        vec![],
        vec![0],
        vec![0; 65],
        vec![4; 65],
        [vec![4], vec![0xff; 64]].concat(),
        [vec![4], vec![0; 64]].concat(),
        compressed,
        device,
        spake(0x41, [0; 32]),
        spake(0x41, one),
        spake(0x41, minus_one),
        spake(0x41, [0xff; 32]),
        spake(0x42, one),
        spake(0x53, one),
    ];
    prop_oneof![
        3 => (prop::sample::select(chosen), changes()).prop_map(|(b, c)| changed(&b, &c)),
        1 => prop::collection::vec(any::<u8>(), 0..80),
        1 => prop::array::uniform32(any::<u8>()).prop_map(|p| [&[0x41][..], &p].concat()),
    ]
}

#[test]
fn open_pairing_keys_and_messages() {
    let input = (points(), points(), any::<String>(), "[0-9]{4}");
    fuzz(
        "open_pairing_keys_and_messages",
        input,
        |(key, message, name, code)| {
            let name = pairing::device_name(&name);
            prop_assert!(name.chars().count() <= pairing::MAX_DEVICE_NAME);
            if pairing::is_public_key(&key) {
                prop_assert_eq!(key[0], 4);
                prop_assert_eq!(pairing::key_id(&key).len(), 64);
                prop_assert!(!pairing::verify(&key, b"", &message));
            }
            let (host, sent) = CodeExchange::start(Side::Host, &code).unwrap();
            prop_assert_eq!(sent.len(), 33);
            let Ok(shared) = host.finish(&message) else {
                return Ok(());
            };
            // Whatever point the device sent, its message alone never confirms.
            let transcript = pairing::transcript(b"host", &key, &name, "Studio Mac");
            let host_side = pairing::confirmation(&shared, Side::Host, &transcript);
            for given in [&key[..], &message, &sent, &[], &[0; 32], &host_side] {
                prop_assert!(!pairing::confirms(
                    &shared,
                    Side::Device,
                    &transcript,
                    given
                ));
            }
            Ok(())
        },
    );
}

#[test]
fn open_messages_parse() {
    let device = KeyPair::generate().unwrap();
    let key = base64(&device.public_key());
    let frames = vec![
        json!({"method": "code", "device_name": "iPhone", "device_key": key, "spake": base64(&[0x41; 33])}),
        json!({"method": "qr", "device_name": "iPhone", "device_key": key, "proof": base64(&[7; 32])}),
        json!({"confirm": base64(&[7; 32])}),
        json!({"device_id": device.id(), "signature": base64(&[7; 64])}),
        json!({"hello": {"protocols": [1, 2], "app_version": "1", "client": {"name": "a", "kind": "b"}, "capabilities": ["events"], "credential": null}}),
        json!({"version": 2, "id": "r1", "command": {"type": "ping"}}),
        json!({"version": 2, "id": "r1", "command": {"type": "subscribe", "after": {"epoch": "e", "seq": 4}, "kinds": ["state"]}}),
    ];
    let text = prop_oneof![
        4 => (prop::sample::select(frames), changes()).prop_map(|(f, c)| changed_json(&f, &c)),
        1 => json_value().prop_map(|value| value.to_string()),
        1 => any::<String>(),
        // Far deeper than any parser's stack could follow.
        1 => (1usize..60_000, prop::sample::select(vec!["[", "{\"a\":", "{\"hello\":["]))
            .prop_map(|(depth, open)| open.repeat(depth)),
    ];
    fuzz("open_messages_parse", text, move |text| {
        if let Ok(start) = serde_json::from_str::<PairStart>(&text)
            && let Ok(key) = BASE64.decode(&start.device_key)
            && pairing::is_public_key(&key)
        {
            let again = serde_json::to_string(&start).unwrap();
            prop_assert_eq!(serde_json::from_str::<PairStart>(&again).unwrap(), start);
        }
        if let Ok(confirm) = serde_json::from_str::<PairConfirm>(&text) {
            let given = BASE64.decode(confirm.confirm).unwrap_or_default();
            prop_assert!(!pairing::confirms(b"key", Side::Device, b"", &given));
        }
        if let Ok(answer) = serde_json::from_str::<ChallengeAnswer>(&text)
            && let Ok(signed) =
                pairing::challenge_message(&[7; 32], &device.id(), &answer.device_id)
            && let Ok(signature) = BASE64.decode(answer.signature)
        {
            prop_assert!(!pairing::verify(&device.public_key(), &signed, &signature));
        }
        let _ = serde_json::from_str::<HelloLine>(&text);
        let _ = serde_json::from_str::<Request>(&text);
        Ok(())
    });
}

#[test]
fn open_challenge_signatures() {
    let (device, other) = (KeyPair::generate().unwrap(), KeyPair::generate().unwrap());
    let host = KeyPair::generate().unwrap();
    let input = (
        changes(),
        changes(),
        changes(),
        prop::array::uniform32(any::<u8>()),
    );
    fuzz(
        "open_challenge_signatures",
        input,
        move |(to_id, to_message, to_signature, challenge)| {
            let id = changed(device.id().as_bytes(), &to_id);
            let id = String::from_utf8_lossy(&id).into_owned();
            let asked = pairing::challenge_message(&challenge, &host.id(), &id);
            let genuine = pairing::challenge_message(&challenge, &host.id(), &device.id()).unwrap();
            if let Ok(asked) = asked {
                // Two ids sign alike only when they are one id, whatever its letters' case.
                prop_assert_eq!(asked == genuine, id.to_lowercase() == device.id());
            }
            let signature = device.sign(&genuine);
            prop_assert!(pairing::verify(&device.public_key(), &genuine, &signature));
            prop_assert!(!pairing::verify(&other.public_key(), &genuine, &signature));
            let message = changed(&genuine, &to_message);
            if message != genuine {
                prop_assert!(!pairing::verify(&device.public_key(), &message, &signature));
            }
            let given = changed(&signature, &to_signature);
            if given != signature {
                prop_assert!(!pairing::verify(&device.public_key(), &genuine, &given));
            }
            Ok(())
        },
    );
}
