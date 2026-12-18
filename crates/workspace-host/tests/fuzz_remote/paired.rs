//! What a paired device sends after the challenge: `Hello`, the request envelope and every
//! command, at both levels.
use crate::fuzz_support::*;
use crate::remote_support::{Connection, Studio};
use crate::samples::{self, Ids};
use ::base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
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

/// A `Hello` whose protocols share nothing with the host's is answered once and the connection
/// closed, whatever follows it.
#[test]
fn paired_hello_with_no_shared_protocol() {
    let host = Fuzzed::new();
    let device = KeyPair::generate().unwrap();
    let range = prop_oneof![
        (
            PROTOCOL_VERSION + 1..=u32::MAX,
            PROTOCOL_VERSION + 1..=u32::MAX
        ),
        (0u32..1, 0u32..1),
        (PROTOCOL_VERSION..=u32::MAX, 0..PROTOCOL_VERSION - 1),
    ];
    let input = (range, prop::collection::vec(message(), 0..4));
    fuzz(
        "paired_hello_with_no_shared_protocol",
        input,
        move |(protocols, after)| {
            let protocols = [protocols.0, protocols.1];
            prop_assume!(
                workspace_core::choose_protocol(workspace_core::PROTOCOLS, protocols).is_none()
            );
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
                let mut first = hello();
                first["hello"]["protocols"] = json!(protocols);
                socket
                    .send(tungstenite::Message::text(first.to_string()))
                    .map_err(|error| TestCaseError::fail(error.to_string()))?;
                let mut texts = vec![];
                let mut later = after.iter().map(|message| written(message, &epoch));
                loop {
                    match socket.read() {
                        Ok(tungstenite::Message::Text(text)) => texts.push(text.to_string()),
                        Ok(_) => {}
                        Err(tungstenite::Error::Io(error)) if timed_out(&error) => {
                            return Err(TestCaseError::fail("the connection stayed open"));
                        }
                        Err(_) => break,
                    }
                    // What a client sends once it has the answer.
                    for text in later.by_ref() {
                        let _ = socket.send(tungstenite::Message::text(text));
                    }
                }
                prop_assert_eq!(texts.len(), 1, "{:?}", texts);
                prop_assert!(texts[0].contains("\"refused\""), "{}", texts[0]);
                Ok(())
            })
        },
    );
}

/// Commands a fuzzed Control device never runs, because they use the login Keychain; their
/// parsing and their refusal at View only are fuzzed as the others' are.
const NOT_RUN: [&str; 4] = [
    "linear_teams",
    "preview_linear_import",
    "import_from_linear",
    "cancel_linear_import",
];

/// What a View only device may ask for, written out here rather than taken from the host, from
/// the access table in `docs/remote-protocol.md`, less ten reads the host also refuses, such as
/// those that start a program or name what a scan held. Everything else, a command added later
/// included, must be refused, so a change the host takes for a read fails the target.
const VIEW_ONLY: [&str; 57] = [
    "snapshot",
    "archive",
    "quotas",
    "inspect_provider",
    "measure_context",
    "usage",
    "messages",
    "steps",
    "files",
    "progress",
    "run_summaries",
    "logs",
    "activity",
    "git_history",
    "settings",
    "disk_use",
    "check_settings_repository",
    "check_storage_repository",
    "check_storage_move",
    "compare_paused_file",
    "skill_history",
    "council_history",
    "skill_merge_review",
    "behavior_catalog",
    "layer_values",
    "space_models",
    "effective_settings",
    "skill_stock_changes",
    "leftover_worktrees",
    "processes",
    "subscribe",
    "ping",
    "core_instructions",
    "new_project_defaults",
    "suggest_repository_space",
    "repository_suggestions",
    "space_storage",
    "brains",
    "brain_logs",
    "brain_notes",
    "brain_note",
    "brain_conflicts",
    "brain_status",
    "brain_compile_runs",
    "search_brain",
    "origin_branches",
    "issues",
    "issue",
    "issue_project_defaults",
    "issue_people",
    "search_threads",
    "conversation_cards",
    "proposals",
    "evaluations",
    "resolve_paths",
    "read_file",
    "list_folder",
];
/// What no device may ask for.
const ONLY_THE_HOST: [&str; 34] = [
    "remote_access",
    "set_remote_access",
    "open_pairing",
    "cancel_pairing",
    "pairing_qr",
    "dismiss_paired_notice",
    "set_device_level",
    "remove_device",
    "stop_agents_and_quit",
    "restart_host",
    "inspect_attachments",
    "terminal_access",
    "terminal_history",
    "terminal_enroll_open",
    "terminal_enroll_close",
    "terminal_allow",
    "terminal_decline",
    "terminal_disable",
    "terminal_stop",
    "terminal_set_network",
    "terminal_dismiss_note",
    "terminal_remove_not_allowed",
    "control_access",
    "control_history",
    "control_enroll_open",
    "control_enroll_close",
    "control_allow",
    "control_decline",
    "control_disable",
    "control_exempt",
    "control_make_code",
    "control_set_required",
    "control_dismiss_note",
    "control_remove_not_allowed",
];
/// What a Control device always gets here for a command it may give, from
/// `docs/remote-protocol.md`, the terminal contract and the Face ID for Control contract: no setup
/// code is ever shown here, so no key is in force and no check can pass.
#[derive(Clone, Copy)]
enum Expected {
    /// This error, with this code or none.
    Error(&'static str, Option<&'static str>),
    /// Either of these errors, with no code.
    Either(&'static str, &'static str),
    /// This result, as JSON.
    Answered(&'static str),
    /// A result this says is the one.
    AnsweredSo(fn(&Value) -> bool),
}
use Expected::*;
const NOT_SET_UP: Expected = Error(
    "Studio Mac needs Face ID for this, and this device isn't set up for it. Set it up on Studio Mac",
    Some("face_id_not_set_up"),
);
const NO_CODE: Expected = Error(
    "That code no longer works. Show a new one on Studio Mac",
    None,
);
const TERMINAL_IS_OFF: &str = "Terminal is off for this device. Allow it on Studio Mac";
const TERMINAL_OFF: Expected = Error(TERMINAL_IS_OFF, None);
/// The device alone, with Terminal off and no session.
fn only_this_device_with_terminal_off(result: &Value) -> bool {
    let devices = result["devices"].as_array();
    devices.is_some_and(|devices| {
        devices.len() == 1 && devices[0]["enabled"] == false && devices[0]["sessions"] == json!([])
    })
}
const ALWAYS_AT_CONTROL: [(&str, Expected); 18] = [
    (
        "terminal_status",
        Answered(
            r#"{"enabled": false, "key_id": null, "network_allowed": false, "pending_key_id": null, "sessions": []}"#,
        ),
    ),
    ("terminal_enroll", NO_CODE),
    ("terminal_forget", Answered("{}")),
    ("terminal_nonce", TERMINAL_OFF),
    ("terminal_open", TERMINAL_OFF),
    (
        "terminal_attach",
        Either(
            "Attach with a signed nonce or a resume token",
            TERMINAL_IS_OFF,
        ),
    ),
    ("terminal_input", TERMINAL_OFF),
    ("terminal_resize", TERMINAL_OFF),
    ("terminal_ack", TERMINAL_OFF),
    ("terminal_close", TERMINAL_OFF),
    (
        "terminal_devices",
        AnsweredSo(only_this_device_with_terminal_off),
    ),
    (
        "terminal_turn_off",
        Error("No paired device has that id", None),
    ),
    ("control_enroll", NO_CODE),
    ("control_nonce", NOT_SET_UP),
    ("control_check", Answered(r#"{"face_id_needed": {}}"#)),
    ("control_resume", Answered(r#"{"face_id_needed": {}}"#)),
    (
        "control_recover",
        Either(
            "That recovery code doesn't work",
            "Use a new key for Face ID for Control",
        ),
    ),
    ("control_forget", NOT_SET_UP),
];
impl Expected {
    fn is(self, answer: &Value) -> bool {
        let code = || answer["code"].as_str();
        match self {
            Error(error, expected) => answer["error"] == error && code() == expected,
            Either(one, other) => {
                (answer["error"] == one || answer["error"] == other) && code().is_none()
            }
            Answered(result) => {
                answer["error"].is_null()
                    && answer["result"] == serde_json::from_str::<Value>(result).unwrap()
            }
            AnsweredSo(is_the_one) => answer["error"].is_null() && is_the_one(&answer["result"]),
        }
    }
}
/// The codes of a refusal for want of Face ID for Control.
const FACE_ID_CODES: [&str; 2] = ["face_id_needed", "face_id_not_set_up"];
/// The refusals `docs/remote-protocol.md` gives. A command that ran and then failed says
/// something else.
const REFUSALS: [&str; 4] = [
    "View only: Studio Mac refuses changes from this device",
    "Remote devices attach files by uploading them",
    "Only Studio Mac itself can change remote access",
    "Only Studio Mac itself can stop or restart Wiffletree's host",
];
fn refused(answer: &Value) -> bool {
    let code = answer["code"].as_str();
    answer["error"]
        .as_str()
        .is_some_and(|error| REFUSALS.contains(&error))
        || code.is_some_and(|code| FACE_ID_CODES.contains(&code))
}
/// The refusal of a request whose version is not its connection's, whatever it asks for.
fn wrong_version() -> String {
    format!("Use protocol {PROTOCOL_VERSION} on this connection")
}
/// Whether the access table lets a device at `level` give the command, at all.
fn allowed(tag: &str, level: AccessLevel) -> bool {
    match level {
        AccessLevel::ViewOnly => VIEW_ONLY.contains(&tag),
        AccessLevel::Control => !ONLY_THE_HOST.contains(&tag),
    }
}
/// Whether the answer is the one the command gets at `level`, for one that gets one always, or
/// else a refusal where the access table has one.
fn answered_as_listed(tag: &str, level: AccessLevel, answer: &Value) -> bool {
    let listed = (ALWAYS_AT_CONTROL.iter())
        .find(|(listed, _)| *listed == tag && level == AccessLevel::Control);
    match listed {
        Some((_, expected)) => expected.is(answer),
        None => allowed(tag, level) || refused(answer),
    }
}
fn tag_of(command: &Command) -> String {
    serde_json::to_value(command).unwrap()["type"]
        .as_str()
        .unwrap()
        .into()
}

#[derive(Clone, Debug)]
enum Edit {
    /// Puts another value at a place in the command.
    Replace(Index, Value),
    /// Puts a path in place of one of the command's strings.
    Path(Index, String),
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
        2 => (any::<Index>(), prop::sample::select(paths())).prop_map(|(at, path)| Edit::Path(at, path)),
        1 => any::<Index>().prop_map(Edit::Remove),
        1 => ("[a-z_]{1,12}", json_value()).prop_map(|(name, value)| Edit::Add(name, value)),
        2 => (prop::sample::select(&OPTIONAL[..]), optional_value())
            .prop_map(|(name, value)| Edit::Add(name.into(), value)),
        1 => changes().prop_map(Edit::Text),
    ]
}
/// Fields a command may leave out, which no sample has: an attach's ways to show who it is.
const OPTIONAL: [&str; 3] = ["nonce", "signature", "resume_token"];
/// What such a field may hold: bytes as the host reads them, of the sizes it expects or not.
fn optional_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        3 => prop::sample::select(vec![16usize, 32, 64, 0, 1, 200])
            .prop_flat_map(|size| prop::collection::vec(any::<u8>(), size))
            .prop_map(|bytes| json!(BASE64.encode(bytes))),
        1 => json_value(),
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
            Edit::Path(index, path) => {
                at.retain(|at| command.pointer(at).unwrap().is_string());
                if !at.is_empty() {
                    *command.pointer_mut(index.get(&at)).unwrap() = path.clone().into();
                }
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
        space: snapshot.spaces[0].id.0.clone(),
    };
    let connection = studio.connect(device).unwrap();
    let Connection { socket, .. } = &connection;
    let sock = &socket.socket.get_ref().sock;
    sock.set_read_timeout(Some(HANG)).unwrap();
    Device { connection, ids }
}

/// Whether a string of `value` holds the canary, as it is or in base64, as `read_file` sends a
/// file's contents.
fn carries_canary(value: &Value) -> bool {
    match value {
        Value::String(text) => {
            let decoded = BASE64.decode(text).unwrap_or_default();
            text.contains(CANARY) || String::from_utf8_lossy(&decoded).contains(CANARY)
        }
        Value::Array(items) => items.iter().any(carries_canary),
        Value::Object(fields) => fields.values().any(carries_canary),
        _ => false,
    }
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
                prop_assert!(!text.contains("Workspace stopped"), "{}", text);
                let message: Value = serde_json::from_str(&text).unwrap();
                prop_assert!(
                    !text.contains(CANARY) && !carries_canary(&message),
                    "a reply carried the canary: {text}"
                );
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
        .filter(|at| VIEW_ONLY.contains(&tags[*at].as_str()))
        .collect();
    // Only a read gets past the access check at View only.
    let reading = if level == AccessLevel::ViewOnly { 4 } else { 1 };
    let tag = prop_oneof![
        1 => 0..tags.len(),
        reading => prop::sample::select(reads),
    ];
    let input = (tag, prop::collection::vec(edit(), 0..4));
    fuzz(target, input, move |(index, edits)| {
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
                && NOT_RUN.contains(&tag_of(&parsed.command).as_str())
            {
                return Ok(());
            }
            let Some(answer) = reply(&mut device.connection, request.clone())? else {
                *held = None;
                return Ok(());
            };
            if let Ok(parsed) = parsed {
                // Another version is refused before the command is looked at, and nothing else is.
                let versioned = parsed.version == PROTOCOL_VERSION;
                prop_assert_eq!(
                    answer["error"] == wrong_version(),
                    !versioned,
                    "{} was answered {}",
                    request,
                    answer
                );
                if versioned {
                    let tag = tag_of(&parsed.command);
                    prop_assert!(
                        answered_as_listed(&tag, level, &answer),
                        "{request} was not answered as listed: {answer}"
                    );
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

/// Every file that holds the canary, asked for outright, so the check on replies does not wait for
/// chance either.
#[test]
fn no_file_outside_the_roots_is_read() {
    let _turn = turn();
    let Sandbox { folder, home } = sandbox();
    let studio = Studio::start(0);
    studio.on();
    for level in [AccessLevel::ViewOnly, AccessLevel::Control] {
        let key = KeyPair::generate().unwrap();
        let mut device = paired(&studio, &key, level);
        for path in [home.join(".ssh/id_ed25519"), folder.join("outside.txt")] {
            let read = json!({"type": "read_file", "path": path, "max_bytes": 1 << 20});
            let answer = reply(&mut device.connection, edited(&read, &[])).unwrap();
            assert!(answer.unwrap()["error"].is_string(), "{level:?} {path:?}");
        }
    }
}

/// Every command as its sample gives it, so the access table does not wait for chance. Nothing is
/// edited, so each reply is to the command it names.
#[test]
fn every_command_is_allowed_or_refused_as_the_access_table_says() {
    let _turn = turn();
    sandbox();
    let studio = Studio::start(0);
    studio.on();
    let always_at_control = ALWAYS_AT_CONTROL.iter().map(|(tag, _)| tag);
    for tag in VIEW_ONLY
        .iter()
        .chain(&ONLY_THE_HOST)
        .chain(always_at_control.clone())
    {
        assert!(
            samples::tags().iter().any(|t| t == tag),
            "{tag} is not a command"
        );
    }
    for level in [AccessLevel::ViewOnly, AccessLevel::Control] {
        let key = KeyPair::generate().unwrap();
        let mut device = paired(&studio, &key, level);
        for tag in samples::tags() {
            let allowed = allowed(&tag, level);
            // At Control, what is allowed and not always answered alike runs in the fuzz target.
            let always_answered = always_at_control.clone().any(|listed| *listed == tag);
            let at_control = level == AccessLevel::Control;
            if allowed && at_control && !always_answered {
                continue;
            }
            let sample = samples::sample(&tag, &device.ids).unwrap();
            let answer = reply(&mut device.connection, edited(&sample, &[])).unwrap();
            let answer = answer.expect("the connection stays open");
            // What Control is always answered alike, the access table allows: only that answer counts.
            if !(at_control && always_answered) {
                assert_eq!(!refused(&answer), allowed, "{level:?} {tag}: {answer}");
            }
            assert!(
                answered_as_listed(&tag, level, &answer),
                "{level:?} {tag}: {answer}"
            );
        }
    }
}
