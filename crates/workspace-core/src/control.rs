//! Face ID for Control: what a paired device proves and is told, and what the human sees of it at
//! the host, as `openspec/changes/control-face-id/contract.md` describes.
use crate::{AccessLevel, TerminalSetup};
use serde::{Deserialize, Serialize};

/// The label of what a check's Face ID key signs.
pub const CONTROL_SIGNATURE_LABEL: &str = "wiffletree-control-v1";
/// The label of what setup's proof covers.
pub const CONTROL_SETUP_LABEL: &str = "wiffletree-control-enroll-v1";
/// The signed action.
pub const CONTROL_CHECK: &str = "check";
/// Whether a build sets Face ID for Control up. It decides nothing about the check.
pub const fn control_available(release: bool) -> bool {
    !release || crate::face_id::FACE_ID_IN_RELEASES
}
/// Whether this build does.
pub const CONTROL_AVAILABLE: bool = control_available(crate::terminal::RELEASE);
/// What a host that does not set it up answers a command that gives.
pub const CONTROL_UNAVAILABLE: &str =
    "Face ID for Control is not available in this version of Wiffletree";
/// The code of a refusal for want of a check, which alone has a device ask for a face.
pub const FACE_ID_NEEDED: &str = "face_id_needed";
/// That of one to a device with nothing it could be checked by.
pub const FACE_ID_NOT_SET_UP: &str = "face_id_not_set_up";
/// The answer to a device's command that no device's connection gave.
pub const CONTROL_ONLY_FROM_A_DEVICE: &str =
    "Face ID can only be checked on a paired device's own connection";

// The host's sentences that both sides name. What the app tells from its other answers it compares
// whole: an answer may hold a device's name, which is the device's to choose. Terminal's answers
// only start with ACCESS_NOT_SAVED.
/// What gives was not stored, and what there was is as it was.
pub const CONTROL_NOT_STORED: &str = "It could not be saved";
/// What was taken away was not stored, so it stays away only while the host runs.
pub const ACCESS_NOT_SAVED: &str = "The change could not be saved, so access is refused only until Wiffletree restarts. It keeps trying to save it";
/// The host's own key could not be read.
pub const HOST_KEY_UNREAD: &str = "Read the host's key";
pub const REMOTE_ACCESS_FIRST: &str = "Turn on remote access first";
/// The request that was to be allowed or declined is gone, or another is in its place.
pub const REQUEST_GONE: &str = "That request is no longer waiting";
/// Why the switch is not turned on: no device's key is in force.
pub const FACE_ID_FIRST: &str = "Set up Face ID for a device first";
/// Or none of those has a recovery code.
pub const RECOVERY_CODE_FIRST: &str = "Make a recovery code for a device first";
/// Or it was not stored.
pub const SWITCH_STILL_OFF: &str = "Require Face ID could not be saved, so it is still off";
/// The switch was turned off, and that was not stored.
pub const SWITCH_OFF_FOR_NOW: &str =
    "Require Face ID could not be saved, so it is off only until Wiffletree restarts";

/// Which of the two a device has in force, if either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlStanding {
    /// Its key is in force.
    FaceId,
    NoKey,
    /// It is exempt.
    NotRequired,
}

/// `ControlStatus`'s reply, about the asking device only.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlStatus {
    pub required: bool,
    /// The number of the switch's row, for the device to compare. It is 0 while the host holds
    /// none, and from a host from before the switch, which sends neither this nor the next.
    #[serde(default)]
    pub switch_number: u64,
    /// That row's change id, as hex.
    #[serde(default)]
    pub switch_change: Option<String>,
    pub available: bool,
    pub standing: ControlStanding,
    /// The key in force, never the pending one.
    pub key_id: Option<String>,
    /// The key of this device's request that waits for the human at the host.
    pub pending_key_id: Option<String>,
    /// The milliseconds left of this connection's check.
    pub ends_in_ms: Option<u64>,
    pub code_made: bool,
}

/// `ControlEnroll`'s reply to a right proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlEnrolled {
    /// The host has this key, and its human may allow it.
    Waiting {},
    /// The secret was spent on another key.
    AlreadyUsed {},
}

/// `ControlNonce`'s reply.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlNonce {
    /// Base64, for one signature on this connection.
    pub nonce: String,
}
impl std::fmt::Debug for ControlNonce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ControlNonce")
    }
}

/// `ControlCheck`'s and `ControlResume`'s reply. Every failure is the one.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlChecked {
    Checked {
        /// Base64.
        resume_token: String,
        ends_in_ms: u64,
    },
    FaceIdNeeded {},
}
impl std::fmt::Debug for ControlChecked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Checked { .. } => "Checked",
            Self::FaceIdNeeded {} => "FaceIdNeeded",
        })
    }
}

/// `ControlRecover`'s reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlRecovered {
    Recovered { key_id: String },
}

/// Why the switch is on although no one may have turned it on, or off only for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlSwitchProblem {
    /// Its row is gone beside a key or an exemption.
    Missing,
    /// Its row is not one this host sealed.
    NotSealed,
    Unreadable,
    /// It is off only until the host restarts.
    NotSaved,
}

/// What the QR code of Set up Face ID holds, as one JSON value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlQrPayload {
    /// Base64.
    pub control_secret: String,
    /// Hex.
    pub host_id: String,
    pub device_id: String,
}
impl std::fmt::Debug for ControlQrPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ControlQrPayload")
    }
}
/// `ControlEnrollOpen`'s reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlQr {
    pub payload: ControlQrPayload,
    /// In Unix milliseconds.
    pub expires_at: i64,
}

/// `ControlMakeCode`'s reply: the code as the human writes it down, shown this once.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlCode {
    pub code: String,
}
impl std::fmt::Debug for ControlCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ControlCode")
    }
}

/// `ControlAccess`'s reply, and that of every command that changes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlAccess {
    pub required: bool,
    #[serde(default)]
    pub switch_problem: Option<ControlSwitchProblem>,
    pub available: bool,
    pub devices: Vec<ControlDevice>,
    /// What the store holds that this host did not allow, and treats as absent.
    pub not_allowed: Vec<ControlNotAllowed>,
    /// How many more there are than are listed.
    pub not_allowed_more: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlDevice {
    pub device_id: String,
    /// The first 8 characters of the id, to show beside the name.
    pub short_id: String,
    pub name: String,
    pub level: AccessLevel,
    pub standing: ControlStanding,
    pub key_id: Option<String>,
    pub code_made: bool,
    /// The milliseconds left of the device's checked connection.
    pub ends_in_ms: Option<u64>,
    pub setup: Option<TerminalSetup>,
    /// What was taken from the device and not saved, which the host denies it only until it
    /// restarts. A host from before this sends none.
    #[serde(
        default,
        deserialize_with = "known_unsaved",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub not_saved: Vec<ControlUnsaved>,
}
/// One thing that was taken from a device and not saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlUnsaved {
    /// Its Control key was to be forgotten.
    Key,
    /// Its exemption was to end.
    Exemption,
    /// Its level was to be View only.
    Level,
    /// It was to be removed.
    Row,
}
/// Those this version knows.
fn known_unsaved<'de, D: serde::Deserializer<'de>>(
    list: D,
) -> Result<Vec<ControlUnsaved>, D::Error> {
    let list = Option::<Vec<serde_json::Value>>::deserialize(list)?.unwrap_or_default();
    let known = list.into_iter();
    Ok(known.flat_map(serde_json::from_value).collect())
}
/// A key or an exemption the store holds that this host did not put there.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlNotAllowed {
    /// What `ControlRemoveNotAllowed` names it by.
    pub id: String,
    /// The device it is for, as the store says.
    pub device_id: String,
    pub short_id: String,
    pub device_name: String,
}

/// `ControlHistory`'s reply, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlHistory {
    pub changes: Vec<ControlChange>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlChange {
    /// In Unix milliseconds.
    pub at: i64,
    pub kind: ControlChangeKind,
    pub device_id: Option<String>,
    pub short_id: Option<String>,
    pub device_name: Option<String>,
    /// For `NotAllowed` about more rows than are listed, and for `NotRecorded`, how many.
    pub more: Option<u64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlChangeKind {
    KeyAllowed,
    Declined,
    /// A request no one answered in time.
    Expired,
    /// A request forgotten because its code was closed or replaced.
    Withdrawn,
    Forgotten,
    Recovered,
    CodeMade,
    Exempted,
    ExemptionEnded,
    RequiredOn,
    RequiredOff,
    SwitchLost,
    /// The store held a key or exemption this host did not allow.
    NotAllowed,
    /// One that was removed.
    NotAllowedRemoved,
    /// What was taken away could not be saved, so it is refused only until the host restarts.
    NotSaved,
    /// The store took nothing for so long that some records were lost; `more` says how many.
    NotRecorded,
    /// One of a later version.
    #[serde(other)]
    Unknown,
}

/// An Inbox note about Face ID for Control, which only the host itself dismisses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlNote {
    /// What it is dismissed by.
    pub id: String,
    pub kind: ControlChangeKind,
    /// The device it is about; both empty when it is about no one device.
    pub device_name: String,
    pub short_id: String,
    /// In Unix milliseconds.
    pub at: i64,
    /// For `NotAllowed` about more rows than are listed, how many.
    pub more: Option<u64>,
}

/// The length of a recovery code.
pub const RECOVERY_CODE_BYTES: usize = 16;
/// Its letters, each 5 bits.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// How many show it: 128 bits, and two that are zero.
const SHOWN_LETTERS: usize = 26;

/// A recovery code as the human writes it down, in groups of four.
pub fn show_recovery_code(code: &[u8; RECOVERY_CODE_BYTES]) -> String {
    let bits = u128::from_be_bytes(*code);
    let letters: Vec<u8> = (0..SHOWN_LETTERS)
        .map(|at| {
            let five = match at {
                25 => bits << 2,
                at => bits >> (123 - 5 * at),
            };
            LETTERS[(five & 31) as usize]
        })
        .collect();
    let groups: Vec<_> = (letters.chunks(4))
        .map(|group| String::from_utf8_lossy(group).into_owned())
        .collect();
    groups.join("-")
}

/// The recovery code a person typed, in any case, with spaces and hyphens anywhere, `O` for `0`
/// and `I` or `L` for `1`. `None` for anything else: a letter that is not one is never dropped.
pub fn read_recovery_code(typed: &str) -> Option<[u8; RECOVERY_CODE_BYTES]> {
    let mut bits: u128 = 0;
    let mut count = 0;
    for letter in typed.chars().filter(|letter| !matches!(letter, ' ' | '-')) {
        let letter = match letter.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            letter => letter,
        };
        let five = (LETTERS.iter()).position(|known| char::from(*known) == letter)? as u128;
        count += 1;
        match count {
            1..SHOWN_LETTERS => bits = bits << 5 | five,
            SHOWN_LETTERS if five & 3 == 0 => bits = bits << 3 | five >> 2,
            _ => return None,
        }
    }
    (count == SHOWN_LETTERS).then(|| bits.to_be_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        TERMINAL_ATTACH, TERMINAL_OPEN, TERMINAL_SETUP_LABEL, TERMINAL_SIGNATURE_LABEL,
        TerminalQrPayload, WorkspaceNote, face_id,
        pairing::{KeyPair, hex, unhex, verify},
    };
    use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    const STORE_LABEL: &str = "wiffletree-control-store-v1";
    const TERMINAL_STORE_LABEL: &str = "wiffletree-terminal-store-v1";
    const VECTORS: &str = include_str!("../tests/fixtures/control_vectors.json");

    fn sha(text: &str) -> Vec<u8> {
        Sha256::digest(text.as_bytes()).to_vec()
    }
    fn vectors() -> Value {
        serde_json::from_str(VECTORS).unwrap()
    }

    /// Only who decides that releases set Face ID for Control up changes this.
    #[test]
    fn a_release_does_not_set_face_id_up_and_a_local_build_does() {
        assert!(!control_available(true));
        assert!(control_available(false));
    }

    /// What a host from before the switch answers, as 0.27.0 does.
    #[test]
    fn a_status_and_an_access_from_before_the_switch_are_read_as_having_none() {
        let status = r#"{"required":false,"available":false,"standing":"face_id","key_id":"0a",
                         "pending_key_id":null,"ends_in_ms":null,"code_made":true}"#;
        let status: ControlStatus = serde_json::from_str(status).unwrap();
        assert_eq!((status.switch_number, status.switch_change), (0, None));
        let access = r#"{"required":false,"available":false,"devices":[],"not_allowed":[],
                         "not_allowed_more":0}"#;
        let access: ControlAccess = serde_json::from_str(access).unwrap();
        assert_eq!(access.switch_problem, None);
        let refused = r#"{"version":2,"id":"r","result":null,"error":"No"}"#;
        let refused: crate::Response = serde_json::from_str(refused).unwrap();
        assert_eq!(refused.code, None);
    }

    /// Absent, null and words of another version are nothing.
    #[test]
    fn what_was_not_saved_is_read_as_far_as_it_is_known() {
        use ControlUnsaved::{Exemption, Key, Level, Row};
        let read = |not_saved: Option<Value>| {
            let mut device = json!({
                "device_id": "d", "short_id": "d", "name": "iPhone", "level": "control",
                "standing": "no_key", "key_id": null, "code_made": false, "ends_in_ms": null,
                "setup": null,
            });
            let bare = device.clone();
            if let Some(list) = not_saved {
                device["not_saved"] = list;
            }
            let device: ControlDevice = serde_json::from_value(device).unwrap();
            if device.not_saved.is_empty() {
                assert_eq!(serde_json::to_value(&device).unwrap(), bare);
            }
            device.not_saved
        };
        let all = json!(["key", "exemption", "level", "row"]);
        assert_eq!(read(Some(all.clone())), [Key, Exemption, Level, Row]);
        assert_eq!(
            serde_json::to_value([Key, Exemption, Level, Row]).unwrap(),
            all
        );
        for nothing in [None, Some(json!(null)), Some(json!([]))] {
            assert_eq!(read(nothing), []);
        }
        assert_eq!(read(Some(json!(["network", "row", 7, {}]))), [Row]);
    }

    #[test]
    fn the_vectors_are_the_contracts_byte_for_byte() {
        let digest = "0339dd362d684c2948cd3fb7ddc97c4338423d0dc42da06e60e9520214a20efe";
        assert_eq!(hex(&sha(VECTORS)), digest);
    }

    /// Computes every value of the fixture with what the host uses, from the contract's inputs.
    #[test]
    fn the_control_test_vectors_hold() {
        let key =
            |name: &str| KeyPair::from_secret(&sha(&format!("wiffletree {name} key"))).unwrap();
        let (host, device, control) = (key("host"), key("device"), key("control"));
        let (second, terminal) = (key("second control"), key("terminal"));
        let mut keys = serde_json::Map::new();
        for (name, key) in [
            ("host", &host),
            ("device", &device),
            ("control", &control),
            ("second_control", &second),
            ("terminal", &terminal),
        ] {
            keys.insert(format!("{name}_secret"), hex(&key.secret()).into());
            keys.insert(format!("{name}_public"), hex(&key.public_key()).into());
            keys.insert(format!("{name}_id"), key.id().into());
        }

        let secret = sha("wiffletree control secret")[..16].to_vec();
        let setup = |label: &str, key: &KeyPair| {
            face_id::setup_message(label, &key.public_key(), &host.id(), &device.id()).unwrap()
        };
        let proof = |label: &str, key: &KeyPair| {
            let message = setup(label, key);
            let proof = face_id::setup_proof(&secret, &message);
            assert!(face_id::setup_proves(&secret, &message, &proof));
            hex(&proof)
        };
        let qr = ControlQrPayload {
            control_secret: BASE64.encode(&secret),
            host_id: host.id(),
            device_id: device.id(),
        };

        let nonce = sha("wiffletree check nonce");
        let message = |label: &str, action: &str, nonce: &[u8], host: &str, device: &str| {
            face_id::signed_message(label, action, nonce, host, device, "").unwrap()
        };
        let check = message(
            CONTROL_SIGNATURE_LABEL,
            CONTROL_CHECK,
            &nonce,
            &host.id(),
            &device.id(),
        );
        let recorded = vectors();
        let other_s = unhex(
            recorded["check"]["signature_with_the_other_s"]
                .as_str()
                .unwrap(),
        );
        assert!(verify(&control.public_key(), &check, &other_s.unwrap()));
        let signed = |signer: &KeyPair, message: &[u8]| {
            let signature = signer.sign(message);
            assert!(verify(&signer.public_key(), message, &signature));
            json!({"message": hex(message), "signature": hex(&signature)})
        };
        let other = |nonce: &[u8], host: &str, device: &str| {
            let message = message(CONTROL_SIGNATURE_LABEL, CONTROL_CHECK, nonce, host, device);
            signed(&control, &message)
        };
        let of_terminal = |action: &str| {
            let message = message(
                TERMINAL_SIGNATURE_LABEL,
                action,
                &nonce,
                &host.id(),
                &device.id(),
            );
            signed(&control, &message)
        };

        let code = sha("wiffletree control code")[..16].to_vec();
        let id = device.id();
        let (paired, public) = (device.public_key(), control.public_key());
        let key_fields: [&[u8]; 4] = [b"key", id.as_bytes(), &paired, &public];
        let exempt_fields: [&[u8]; 3] = [b"exempt", id.as_bytes(), &paired];
        let code_fields: [&[u8]; 5] = [b"code", id.as_bytes(), &paired, &public, &code];
        let sealed = |fields: &[&[u8]]| {
            json!({
                "message": hex(&face_id::framed("", fields)),
                "tag": hex(&host.tag(STORE_LABEL, fields)),
            })
        };
        // What `tag` derives is an HMAC key no one else sees, so it is recovered here as RFC
        // 5869 has it: extract with no salt, then the one block of expand.
        let derived = |label: &str| {
            let extracted = face_id::setup_proof(&[0; 32], &host.secret());
            face_id::setup_proof(&extracted, &[label.as_bytes(), &[1]].concat())
        };
        let message = face_id::framed("", &key_fields);
        for label in [STORE_LABEL, TERMINAL_STORE_LABEL] {
            let tag = face_id::setup_proof(&derived(label), &message);
            assert_eq!(tag, host.tag(label, &key_fields));
        }

        let (number, earlier) = (7u64.to_be_bytes(), 6u64.to_be_bytes());
        let change = sha("wiffletree switch change")[..16].to_vec();
        let earlier_change = sha("wiffletree earlier switch change")[..16].to_vec();
        let required: [&[u8]; 4] = [b"switch", b"required", &number, &change];
        let tag = |fields: &[&[u8]]| hex(&host.tag(STORE_LABEL, fields));
        let unframed = face_id::setup_proof(&derived(STORE_LABEL), &required.concat());
        let of_another_host = second.tag(STORE_LABEL, &required);
        let of_terminals = host.tag(TERMINAL_STORE_LABEL, &required);
        let switch = json!({
            "change": hex(&change),
            "earlier_change": hex(&earlier_change),
            "number": hex(&number),
            "earlier_number": hex(&earlier),
            "required": sealed(&required),
            "not_required": sealed(&[b"switch", b"not_required", &earlier, &earlier_change]),
            "tags_that_must_not_count": {
                "under_the_terminal_label": hex(&of_terminals),
                "of_another_host": hex(&of_another_host),
                "of_the_other_state": tag(&[b"switch", b"not_required", &number, &change]),
                "of_another_number": tag(&[b"switch", b"required", &earlier, &change]),
                "of_another_change": tag(&[b"switch", b"required", &number, &earlier_change]),
                "of_an_exemption": tag(&[b"exempt", b"required", &number, &change]),
                "without_the_number": tag(&[b"switch", b"required", &change]),
                "without_the_change": tag(&[b"switch", b"required", &number]),
                "with_the_number_as_text": tag(&[b"switch", b"required", b"7", &change]),
                "with_lengths_left_out": hex(&unframed),
            },
        });

        let shown = |bytes: &[u8]| show_recovery_code(bytes.try_into().unwrap());
        let ones = [0x08, 0x42, 0x10, 0x84, 0x21].repeat(4)[..16].to_vec();
        let typed = &recorded["recovery_code"];
        let mut recovery = json!({
            "bytes": hex(&code),
            "base64": BASE64.encode(&code),
            "shown": shown(&code),
            "all_ones_shown": shown(&[255; 16]),
            "all_zero_shown": shown(&[0; 16]),
            "ones_bytes": hex(&ones),
            "ones_shown": shown(&ones),
        });
        for (name, text) in typed.as_object().unwrap() {
            let text = text.as_str().unwrap();
            let read = read_recovery_code(text).map(|bytes| bytes.to_vec());
            let expected = match name.as_str() {
                "typed_the_same" => Some(code.clone()),
                name if name.starts_with("ones_typed_") => Some(ones.clone()),
                name if name.starts_with("refused_") || name == "wrong_last_bits" => None,
                _ => continue,
            };
            assert_eq!(read, expected, "{name}: {text}");
            recovery[name] = text.into();
        }
        for bytes in [&code[..], &ones, &[0; 16], &[255; 16]] {
            let letters = shown(bytes);
            assert_eq!(read_recovery_code(&letters).unwrap()[..], bytes[..]);
            // One more letter makes it another text, whether or not the letter is known.
            for more in ["U", "!", "é", "0", "\t"] {
                assert_eq!(read_recovery_code(&format!("{letters}{more}")), None);
                assert_eq!(read_recovery_code(&format!("{more}{letters}")), None);
            }
        }

        let computed = json!({
            "keys": keys,
            "setup": {
                "secret": hex(&secret),
                "qr": serde_json::to_string(&qr).unwrap(),
                "message": hex(&setup(CONTROL_SETUP_LABEL, &control)),
                "proof": proof(CONTROL_SETUP_LABEL, &control),
                "second_key_message": hex(&setup(CONTROL_SETUP_LABEL, &second)),
                "second_key_proof": proof(CONTROL_SETUP_LABEL, &second),
                "wrong_proof_under_the_terminal_label": proof(TERMINAL_SETUP_LABEL, &control),
            },
            "check": {
                "nonce": hex(&nonce),
                "message": hex(&check),
                "signature": hex(&control.sign(&check)),
                "signature_with_the_other_s": recorded["check"]["signature_with_the_other_s"],
            },
            "signatures_that_must_not_check": {
                "another_host": other(&nonce, &hex(&sha("another host")), &device.id()),
                "another_device": other(&nonce, &host.id(), &hex(&sha("another device"))),
                "another_nonce": other(&sha("wiffletree another nonce"), &host.id(), &device.id()),
                "signed_by_the_pairing_key": signed(&device, &check),
                "signed_by_the_terminal_key": signed(&terminal, &check),
                "terminal_label_with_the_action_check": of_terminal(CONTROL_CHECK),
                "terminal_open_signed_by_the_control_key": of_terminal(TERMINAL_OPEN),
            },
            "store": {
                "derived_key": hex(&derived(STORE_LABEL)),
                "terminal_derived_key": hex(&derived(TERMINAL_STORE_LABEL)),
                "key": sealed(&key_fields),
                "exempt": sealed(&exempt_fields),
                "code": sealed(&code_fields),
                "wrong_key_tag_under_the_terminal_label":
                    hex(&host.tag(TERMINAL_STORE_LABEL, &key_fields)),
            },
            "switch": switch,
            "recovery_code": recovery,
        });
        for (section, values) in recorded.as_object().unwrap() {
            assert_eq!(&computed[section], values, "{section}");
        }
        assert_eq!(computed, recorded);

        // No one's signature over another message checks, and neither does another's over this.
        for (name, wrong) in recorded["signatures_that_must_not_check"]
            .as_object()
            .unwrap()
        {
            let signature = unhex(wrong["signature"].as_str().unwrap()).unwrap();
            assert!(!verify(&control.public_key(), &check, &signature), "{name}");
        }
        // Nor is a check's signature, or the one with its other `s`, one over a Terminal message.
        for action in [TERMINAL_OPEN, TERMINAL_ATTACH, CONTROL_CHECK] {
            let (host, device) = (host.id(), device.id());
            let label = TERMINAL_SIGNATURE_LABEL;
            let terminal = face_id::signed_message(label, action, &nonce, &host, &device, "");
            let terminal = terminal.unwrap();
            for signature in ["signature", "signature_with_the_other_s"] {
                let signature = unhex(recorded["check"][signature].as_str().unwrap()).unwrap();
                let public = control.public_key();
                assert!(!verify(&public, &terminal, &signature), "{action}");
            }
        }
        let tags = &recorded["switch"]["tags_that_must_not_count"];
        for (name, wrong) in tags.as_object().unwrap() {
            assert_ne!(wrong, &recorded["switch"]["required"]["tag"], "{name}");
        }
    }

    #[test]
    fn each_sides_qr_code_is_refused_by_the_other() {
        let control = vectors()["setup"]["qr"].as_str().unwrap().to_owned();
        assert!(serde_json::from_str::<ControlQrPayload>(&control).is_ok());
        assert!(serde_json::from_str::<TerminalQrPayload>(&control).is_err());
        let terminal = control.replace("control_secret", "terminal_secret");
        assert!(serde_json::from_str::<ControlQrPayload>(&terminal).is_err());
    }

    #[test]
    fn a_note_is_the_contracts_json_and_one_of_a_later_version_still_reads() {
        // As the contract's section 10 prints it.
        let example = r#"{"note": "control", "id": "recovered:6d23aaa2769b03ede587f79616627e40ba12f88ef0d9033a767195266ce007c2", "kind": "recovered", "device_name": "iPhone", "short_id": "6d23aaa2", "at": 1795980000000, "more": null}"#;
        let note: WorkspaceNote = serde_json::from_str(example).unwrap();
        let WorkspaceNote::Control(read) = &note else {
            panic!("{note:?}")
        };
        assert_eq!(read.kind, ControlChangeKind::Recovered);
        let spaced = serde_json::to_string(&note).unwrap();
        let spaced = spaced.replace("\":", "\": ").replace(",\"", ", \"");
        assert_eq!(spaced, example);

        let kinds = [
            "recovered",
            "key_allowed",
            "exempted",
            "required_off",
            "switch_lost",
            "not_allowed",
            "not_saved",
        ];
        for kind in kinds.into_iter().chain(["of_a_later_version"]) {
            let mut value: Value = serde_json::from_str(example).unwrap();
            value["kind"] = kind.into();
            value["of a later version"] = 1.into();
            let note: WorkspaceNote = serde_json::from_value(value).unwrap();
            // Each is drawn, one that is not known too.
            assert!(note.needs_you() && note.is_for("p"), "{kind}");
        }
    }

    #[test]
    fn a_secret_is_not_in_what_is_printed_for_debugging() {
        let qr: ControlQrPayload =
            serde_json::from_str(vectors()["setup"]["qr"].as_str().unwrap()).unwrap();
        assert_eq!(format!("{qr:?}"), "ControlQrPayload");
        let code = ControlCode {
            code: "TMTP".into(),
        };
        assert_eq!(format!("{code:?}"), "ControlCode");
    }
}
