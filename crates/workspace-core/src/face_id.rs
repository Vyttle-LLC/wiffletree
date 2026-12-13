//! What Terminal's setup and Face ID checks sign and prove, under a label, so that another use
//! of the same method has labels of its own: no proof or signature made for one fits another.
use crate::pairing::unhex;
use anyhow::Result;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// Whether releases set Face ID for Control up. It never decides whether a device's change is
/// checked, nor whether releases have terminals, which they may only once this is so.
pub const FACE_ID_IN_RELEASES: bool = false;

/// The length of a nonce and of a resume token.
pub const NONCE_BYTES: usize = 32;

/// `label`, then each field behind its length as 4 bytes big-endian.
pub(crate) fn framed(label: &str, fields: &[&[u8]]) -> Vec<u8> {
    let mut message = label.as_bytes().to_vec();
    for field in fields {
        message.extend((field.len() as u32).to_be_bytes());
        message.extend(*field);
    }
    message
}

/// What a device's Face ID key signs to do `action` with `subject`, such as a terminal's id,
/// which is empty for something not made yet. The ids are hex, and signed as raw bytes.
pub fn signed_message(
    label: &str,
    action: &str,
    nonce: &[u8],
    host_id: &str,
    device_id: &str,
    subject: &str,
) -> Result<Vec<u8>> {
    let (host, device) = (unhex(host_id)?, unhex(device_id)?);
    let fields = [action.as_bytes(), nonce, &host, &device, subject.as_bytes()];
    Ok(framed(label, &fields))
}

/// What setup's proof covers: the key the device offers, and whose host and device it is for.
pub fn setup_message(
    label: &str,
    public_key: &[u8],
    host_id: &str,
    device_id: &str,
) -> Result<Vec<u8>> {
    let fields = [public_key, &unhex(host_id)?, &unhex(device_id)?];
    Ok(framed(label, &fields))
}

fn mac(secret: &[u8], message: &[u8]) -> Hmac<Sha256> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret).expect("HMAC takes any key");
    mac.update(message);
    mac
}
/// The proof of having scanned `secret`.
pub fn setup_proof(secret: &[u8], message: &[u8]) -> Vec<u8> {
    mac(secret, message).finalize().into_bytes().to_vec()
}
/// Checks a proof in time that does not depend on where it differs.
pub fn setup_proves(secret: &[u8], message: &[u8], proof: &[u8]) -> bool {
    mac(secret, message).verify_slice(proof).is_ok()
}

/// Compares in time that does not depend on where the two differ.
pub fn same_bytes(given: &[u8], expected: &[u8]) -> bool {
    given.len() == expected.len()
        && given
            .iter()
            .zip(expected)
            .fold(0, |difference, (a, b)| difference | (a ^ b))
            == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        TERMINAL_ATTACH, TERMINAL_OPEN, TERMINAL_SETUP_LABEL, TERMINAL_SIGNATURE_LABEL,
        TerminalQrPayload,
        pairing::{KeyPair, hex, verify},
    };
    use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
    use sha2::Digest;

    /// The vectors `docs/remote-protocol.md` names, with the keys of pairing's.
    /// `UPDATE_TERMINAL_VECTORS=1` rewrites the fixture.
    #[test]
    fn the_terminal_test_vectors_hold() {
        let key = |name: &str| KeyPair::from_secret(&Sha256::digest(name.as_bytes())).unwrap();
        let (device, host) = (key("wiffletree device key"), key("wiffletree host key"));
        let terminal = key("wiffletree terminal key");
        let secret = Sha256::digest(b"wiffletree terminal secret")[..16].to_vec();
        let setup = setup_message(
            TERMINAL_SETUP_LABEL,
            &terminal.public_key(),
            &host.id(),
            &device.id(),
        )
        .unwrap();
        let proof = setup_proof(&secret, &setup);
        assert!(setup_proves(&secret, &setup, &proof));
        let code = TerminalQrPayload {
            terminal_secret: BASE64.encode(&secret),
            host_id: host.id(),
            device_id: device.id(),
        };
        let signed = |action: &str, terminal_id: &str| {
            let nonce = Sha256::digest(format!("wiffletree {action} nonce").as_bytes());
            let message = signed_message(
                TERMINAL_SIGNATURE_LABEL,
                action,
                &nonce,
                &host.id(),
                &device.id(),
                terminal_id,
            )
            .unwrap();
            let signature = terminal.sign(&message);
            assert!(verify(&terminal.public_key(), &message, &signature));
            serde_json::json!({
                "nonce": hex(&nonce),
                "terminal_id": terminal_id,
                "message": hex(&message),
                "signature": hex(&signature),
            })
        };
        let vectors = serde_json::json!({
            "keys": {
                "device_secret": hex(&device.secret()),
                "device_public": hex(&device.public_key()),
                "device_id": device.id(),
                "host_secret": hex(&host.secret()),
                "host_public": hex(&host.public_key()),
                "host_id": host.id(),
                "terminal_secret": hex(&terminal.secret()),
                "terminal_public": hex(&terminal.public_key()),
                "terminal_key_id": terminal.id(),
            },
            "setup": {
                "secret": hex(&secret),
                "qr": serde_json::to_string(&code).unwrap(),
                "message": hex(&setup),
                "proof": hex(&proof),
            },
            "open": signed(TERMINAL_OPEN, ""),
            "attach": signed(TERMINAL_ATTACH, "0b6f2c1e-5f0a-4c8e-9d57-3f2a91c07e44"),
        });
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/terminal_vectors.json"
        );
        if std::env::var_os("UPDATE_TERMINAL_VECTORS").is_some() {
            std::fs::write(path, serde_json::to_string_pretty(&vectors).unwrap() + "\n").unwrap();
        }
        let recorded: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(recorded, vectors);
    }

    #[test]
    fn only_the_same_bytes_are_the_same() {
        assert!(same_bytes(b"abc", b"abc"));
        assert!(!same_bytes(b"abd", b"abc"));
        assert!(!same_bytes(b"ab", b"abc"));
    }
}
