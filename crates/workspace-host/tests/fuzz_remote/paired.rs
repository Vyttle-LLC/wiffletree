//! What a paired device sends after the challenge: `Hello`, the request envelope and every
//! command, at both levels.
use crate::fuzz_support::*;
use crate::remote_support::{Connection, Studio};
use crate::samples::{self, Ids};
use proptest::{prelude::*, sample::Index, test_runner::TestCaseError};
use serde_json::{Value, json};
use std::cell::RefCell;
use workspace_core::{
    AccessLevel, Command, PROTOCOL_VERSION, Snapshot, pairing::KeyPair, remote_client,
};

#[derive(Clone, Debug)]
enum Message {
    Hello(Vec<Change>),
    Ping(Vec<Change>),
    Subscribe(Value, Value, Vec<Change>),
    /// An envelope whose parts are each any JSON.
    Envelope(Value, Value, Value),
    Json(Value),
    Text(String),
    Deep(usize),
}
fn message() -> impl Strategy<Value = Message> {
    let cursor = prop_oneof![
        Just(Value::Null),
        (any::<bool>(), any::<u64>())
            .prop_map(|(ours, seq)| json!({"epoch": if ours { "EPOCH" } else { "e" }, "seq": seq})),
        (0u64..40).prop_map(|seq| json!({"epoch": "EPOCH", "seq": seq})),
        json_value(),
    ];
    let kinds = prop_oneof![
        Just(Value::Null),
        Just(json!([])),
        Just(json!(["state", "state", "attention"])),
        json_value(),
    ];
    prop_oneof![
        3 => changes().prop_map(Message::Hello),
        3 => changes().prop_map(Message::Ping),
        4 => (cursor, kinds, changes()).prop_map(|(c, k, changes)| Message::Subscribe(c, k, changes)),
        2 => (json_value(), json_value(), json_value()).prop_map(|(v, i, c)| Message::Envelope(v, i, c)),
        1 => json_value().prop_map(Message::Json),
        1 => any::<String>().prop_map(Message::Text),
        1 => (1usize..100_000).prop_map(Message::Deep),
    ]
}
fn hello() -> Value {
    json!({"hello": {"protocols": [PROTOCOL_VERSION, PROTOCOL_VERSION], "app_version": "fuzz", "client": {"name": "fuzz", "kind": "script"}, "capabilities": [], "credential": null}})
}
fn written(message: &Message, epoch: &str) -> String {
    let envelope =
        |command: Value| json!({"version": PROTOCOL_VERSION, "id": "m", "command": command});
    match message {
        Message::Hello(changes) => changed_json(&hello(), changes),
        Message::Ping(changes) => changed_json(&envelope(json!({"type": "ping"})), changes),
        Message::Subscribe(after, kinds, changes) => {
            let mut after = after.clone();
            if after["epoch"] == "EPOCH" {
                after["epoch"] = epoch.into();
            }
            let command = json!({"type": "subscribe", "after": after, "kinds": kinds});
            changed_json(&envelope(command), changes)
        }
        Message::Envelope(version, id, command) => {
            json!({"version": version, "id": id, "command": command}).to_string()
        }
        Message::Json(value) => value.to_string(),
        Message::Text(text) => text.clone(),
        Message::Deep(depth) => "[".repeat(*depth),
    }
}

/// `Hello` and the request envelope, in any order: the connection answers or closes, and the
/// host goes on.
#[test]
fn paired_session_messages() {
    let host = Fuzzed::new();
    let device = KeyPair::generate().unwrap();
    let input = prop::collection::vec(message(), 1..16);
    fuzz("paired_session_messages", input, move |messages| {
        host.case(|studio, _| {
            if studio.devices().is_empty() {
                studio.pair(&device, "iPhone");
                studio.level(&device, AccessLevel::ViewOnly);
            }
            let key = studio.key.public_key();
            let mut socket = remote_client::connect(&studio.address(), &key, &device)
                .map_err(|error| TestCaseError::fail(error.to_string()))?
                .socket;
            socket.get_mut().sock.set_read_timeout(Some(HANG)).unwrap();
            let epoch = studio.service.epoch();
            for message in &messages {
                let text = tungstenite::Message::text(written(message, &epoch));
                if socket.send(text).is_err() {
                    break;
                }
            }
            // A session that has not had its Hello gets it, and one that has answers the ping.
            let last =
                json!({"version": PROTOCOL_VERSION, "id": "last", "command": {"type": "ping"}});
            for text in [hello(), last] {
                let _ = socket.send(tungstenite::Message::text(text.to_string()));
            }
            loop {
                match socket.read() {
                    Ok(tungstenite::Message::Text(text)) => {
                        let answer: Value = serde_json::from_str(&text).unwrap();
                        prop_assert!(!text.contains("\"human\""), "{}", text);
                        if answer["id"] == "last" {
                            return Ok(());
                        }
                    }
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(error)) if timed_out(&error) => {
                        return Err(TestCaseError::fail("the last ping was not answered"));
                    }
                    Err(_) => return Ok(()),
                }
            }
        })
    });
}

/// Commands a fuzzed Control device never runs, because they use the login Keychain; their
/// parsing and their refusal at View only are fuzzed as the others' are.
const NOT_RUN: [&str; 4] = [
    "linear_teams",
    "preview_linear_import",
    "import_from_linear",
    "cancel_linear_import",
];

#[derive(Clone, Debug)]
enum Edit {
    /// Puts another value at a place in the command.
    Replace(Index, Value),
    /// Puts a number at a limit of its type in place of one of the command's numbers.
    Number(Index, Value),
    Remove(Index),
    /// Adds a field, or one the command already has.
    Add(String, Value),
    Text(Vec<Change>),
}
fn edit() -> impl Strategy<Value = Edit> {
    prop_oneof![
        6 => (any::<Index>(), json_value()).prop_map(|(at, value)| Edit::Replace(at, value)),
        4 => (any::<Index>(), extreme()).prop_map(|(at, number)| Edit::Number(at, number)),
        1 => any::<Index>().prop_map(Edit::Remove),
        1 => ("[a-z_]{1,12}", json_value()).prop_map(|(name, value)| Edit::Add(name, value)),
        1 => changes().prop_map(Edit::Text),
    ]
}
/// Every place in `value` but its `type`, outermost first.
fn places(value: &Value, at: String, found: &mut Vec<String>) {
    match value {
        Value::Object(fields) => fields.iter().for_each(|(name, inner)| {
            let at = format!("{at}/{}", name.replace('~', "~0").replace('/', "~1"));
            if at != "/type" {
                found.push(at.clone());
                places(inner, at, found);
            }
        }),
        Value::Array(items) => items.iter().enumerate().for_each(|(i, inner)| {
            let at = format!("{at}/{i}");
            found.push(at.clone());
            places(inner, at, found);
        }),
        _ => {}
    }
}
fn edited(sample: &Value, edits: &[Edit]) -> String {
    let mut command = sample.clone();
    let mut text = vec![];
    for edit in edits {
        let mut at = vec![];
        places(&command, String::new(), &mut at);
        match edit {
            Edit::Replace(index, value) if !at.is_empty() => {
                *command.pointer_mut(index.get(&at)).unwrap() = value.clone();
            }
            Edit::Number(index, number) => {
                at.retain(|at| command.pointer(at).unwrap().is_number());
                if !at.is_empty() {
                    *command.pointer_mut(index.get(&at)).unwrap() = number.clone();
                }
            }
            Edit::Remove(index) if !at.is_empty() => {
                let place = index.get(&at);
                let (parent, name) = place.rsplit_once('/').unwrap();
                match command.pointer_mut(parent) {
                    Some(Value::Object(fields)) => {
                        fields.remove(name);
                    }
                    Some(Value::Array(items)) => {
                        items.remove(name.parse().unwrap());
                    }
                    _ => {}
                }
            }
            Edit::Replace(..) | Edit::Remove(_) => {}
            Edit::Add(name, value) => command[name] = value.clone(),
            Edit::Text(changes) => text.extend(changes.clone()),
        }
    }
    let request = json!({"version": PROTOCOL_VERSION, "id": "c", "command": command});
    changed_json(&request, &text)
}

struct Device {
    connection: Connection,
    ids: Ids,
}
fn paired(studio: &Studio, device: &KeyPair, level: AccessLevel) -> Device {
    studio.pair(device, "iPhone");
    studio.level(device, level);
    let snapshot: Snapshot =
        serde_json::from_value(studio.host(Command::Snapshot).unwrap()).unwrap();
    let ids = Ids {
        project: snapshot.projects[0].id.clone(),
        session: studio.coordinator.clone(),
        space: serde_json::to_value(&snapshot.spaces)
            .ok()
            .and_then(|spaces| spaces[0]["space"]["id"].as_str().map(String::from))
            .unwrap_or_else(|| "s".into()),
    };
    let connection = studio.connect(device).unwrap();
    let Connection { socket, .. } = &connection;
    let sock = &socket.socket.get_ref().sock;
    sock.set_read_timeout(Some(HANG * 4)).unwrap();
    Device { connection, ids }
}

/// Sends the command and returns its reply; `None` when the host closed the connection.
fn reply(connection: &mut Connection, text: String) -> Result<Option<Value>, TestCaseError> {
    let socket = &mut connection.socket.socket;
    if socket.send(tungstenite::Message::text(text)).is_err() {
        return Ok(None);
    }
    // The envelope's own id may be one of the things changed, so a second request marks the end
    // of what the connection answers itself; a command is answered when its own reply comes.
    let mark = json!({"version": PROTOCOL_VERSION, "id": "mark", "command": {"type": "settings"}});
    let _ = socket.send(tungstenite::Message::text(mark.to_string()));
    let (mut marked, mut answered) = (false, None);
    loop {
        match socket.read() {
            Ok(tungstenite::Message::Text(text)) => {
                prop_assert!(!text.contains(CANARY), "a reply carried the canary: {text}");
                prop_assert!(!text.contains("Workspace stopped"), "{}", text);
                let message: Value = serde_json::from_str(&text).unwrap();
                match message["id"].as_str() {
                    Some("mark") => marked = true,
                    Some(_) => answered = Some(message),
                    None => {}
                }
                if marked && answered.is_some() {
                    return Ok(answered);
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(error)) if timed_out(&error) => {
                return Err(TestCaseError::fail("no reply"));
            }
            Err(_) => return Ok(None),
        }
    }
}

fn commands(target: &str, level: AccessLevel) {
    let host = Fuzzed::new();
    let device = KeyPair::generate().unwrap();
    let tags = samples::tags();
    let held: RefCell<Option<Device>> = RefCell::new(None);
    let cases = std::cell::Cell::new(0u32);
    let reads: Vec<usize> = (0..tags.len())
        .filter(|at| {
            let sample = samples::sample(&tags[*at], &Ids::default());
            let command = sample
                .ok()
                .and_then(|s| serde_json::from_value::<Command>(s).ok());
            command.is_some_and(|command| command.is_read())
        })
        .collect();
    // Only a read gets past the access check at View only.
    let reading = if level == AccessLevel::ViewOnly { 4 } else { 1 };
    let tag = prop_oneof![
        1 => 0..tags.len(),
        reading => prop::sample::select(reads),
    ];
    let input = (tag, prop::collection::vec(edit(), 0..4));
    fuzz(target, input, |(index, edits)| {
        let tag = &tags[index];
        // A long run starts over now and then, so one case's leftovers do not slow the rest.
        cases.set(cases.get() + 1);
        if cases.get().is_multiple_of(1000) {
            held.take();
            host.restart();
        }
        let ran = host.case(|studio, _| {
            let mut held = held.borrow_mut();
            if studio.devices().is_empty() {
                *held = None;
            }
            let device = held.get_or_insert_with(|| {
                for stale in studio.devices() {
                    let device_id = stale.id;
                    studio.host(Command::RemoveDevice { device_id }).unwrap();
                }
                paired(studio, &device, level)
            });
            let sample = samples::sample(tag, &device.ids).map_err(TestCaseError::fail)?;
            let request = edited(&sample, &edits);
            let parsed = serde_json::from_str::<workspace_core::Request>(&request);
            if level == AccessLevel::Control
                && let Ok(parsed) = &parsed
            {
                let command = serde_json::to_value(&parsed.command).unwrap();
                if NOT_RUN.contains(&command["type"].as_str().unwrap()) {
                    return Ok(());
                }
            }
            let Some(answer) = reply(&mut device.connection, request.clone())? else {
                *held = None;
                return Ok(());
            };
            if let Ok(parsed) = parsed {
                let only_the_host = matches!(
                    parsed.command,
                    Command::RemoteAccess
                        | Command::SetRemoteAccess { .. }
                        | Command::OpenPairing
                        | Command::CancelPairing
                        | Command::PairingQr
                        | Command::DismissPairedNotice { .. }
                        | Command::SetDeviceLevel { .. }
                        | Command::RemoveDevice { .. }
                        | Command::StopAgentsAndQuit
                        | Command::RestartHost { .. }
                        | Command::InspectAttachments { .. }
                );
                let changes = level == AccessLevel::ViewOnly && !parsed.command.is_read();
                if only_the_host || changes {
                    prop_assert!(answer["error"].is_string(), "{request} ran: {answer}");
                }
            }
            // Reading the state starts programs, so most cases leave it to a later one.
            if cases.get().is_multiple_of(8) {
                let state = studio.state();
                prop_assert!(state.enabled && state.pairing.is_none(), "{:?}", state);
                prop_assert_eq!(state.devices.len(), 1);
                prop_assert_eq!(state.devices[0].level, level);
            }
            Ok(())
        });
        if ran.is_err() {
            held.take();
        }
        ran
    });
}

#[test]
fn paired_view_only_commands() {
    commands("paired_view_only_commands", AccessLevel::ViewOnly);
}

#[test]
fn paired_control_commands() {
    commands("paired_control_commands", AccessLevel::Control);
}
