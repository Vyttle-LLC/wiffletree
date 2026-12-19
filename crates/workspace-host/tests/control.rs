//! Face ID for Control: setup, what the host seals in the store, the recovery code, the check and
//! the switch. Every host here has a key of its own, and none reads the Keychain.
#[path = "control/check.rs"]
mod check;
mod remote_support;
#[path = "control/switch.rs"]
mod switch;
#[path = "control/taking_away.rs"]
mod taking_away;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use remote_support::*;
use rusqlite::{Connection as Store, OptionalExtension as _, params};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Duration,
};
use workspace_core::{
    face_id,
    pairing::{KeyPair, hex, unhex},
    *,
};
use workspace_host::{Host, control, socket};

const MOMENT: Duration = Duration::from_millis(1);
/// How old a request must be to be allowed.
const SETTLE: Duration = Duration::from_secs(6);
const LABEL: &str = "wiffletree-control-store-v1";
const TERMINAL_LABEL: &str = "wiffletree-terminal-store-v1";
const NOT_SAVED: &str = "refused only until Wiffletree restarts";
const FIRST: &str =
    "Taking access from this device was not saved. Do that again on Studio Mac first";
const WRONG_CODE: &str = "That code no longer works. Show a new one on Studio Mac";
const VIEW_ONLY: &str = "View only: Studio Mac refuses changes from this device";
const ONLY_THE_HOST: &str = "Only Studio Mac itself can change remote access";
const VECTORS: &str = include_str!("../../workspace-core/tests/fixtures/control_vectors.json");

fn command(json: Value) -> Command {
    serde_json::from_value(json).unwrap()
}

/// A paired device with a Face ID key, and its connection.
struct Phone {
    device: KeyPair,
    face: KeyPair,
    line: Connection,
}
impl Phone {
    fn pair(studio: &Studio, name: &str) -> Self {
        let device = KeyPair::generate().unwrap();
        studio.pair(&device, name);
        let line = studio.connect(&device).unwrap();
        let face = KeyPair::generate().unwrap();
        Self { device, face, line }
    }
    fn enrolled(studio: &Studio, name: &str) -> Self {
        let mut phone = Self::pair(studio, name);
        phone.enrol(studio);
        phone
    }
    fn id(&self) -> String {
        self.device.id()
    }
    fn enrol(&mut self, studio: &Studio) {
        self.request(studio);
        studio.pass(SETTLE);
        allow(studio, &self.id(), &self.face.id()).unwrap();
    }
    /// Offers its key with a new code's proof.
    fn request(&mut self, studio: &Studio) -> Vec<u8> {
        let secret = setup_code(studio, &self.id());
        let offered = self.offer(studio, &secret, &self.face.public_key());
        assert_eq!(offered, Ok(json!({"waiting": {}})));
        secret
    }
    fn offer(&mut self, studio: &Studio, secret: &[u8], key: &[u8]) -> Result<Value, String> {
        self.offer_under(CONTROL_SETUP_LABEL, studio, secret, key)
    }
    fn offer_under(
        &mut self,
        label: &str,
        studio: &Studio,
        secret: &[u8],
        key: &[u8],
    ) -> Result<Value, String> {
        let message = face_id::setup_message(label, key, &studio.key.id(), &self.id()).unwrap();
        let proof = BASE64.encode(face_id::setup_proof(secret, &message));
        self.call(json!({
            "type": "control_enroll", "public_key": BASE64.encode(key), "proof": proof,
        }))
    }
    fn call(&mut self, json: Value) -> Result<Value, String> {
        self.line.call(command(json))
    }
    fn status(&mut self) -> ControlStatus {
        let status = self.call(json!({"type": "control_status"})).unwrap();
        serde_json::from_value(status).unwrap()
    }
    /// The whole answer, as it comes.
    fn raw(&mut self, command: Value) -> Value {
        let request = json!({"version": 2, "id": "raw", "command": command});
        self.line.socket.send(&request).unwrap();
        loop {
            let answer: Value = self.line.socket.receive().unwrap();
            if answer["id"] == "raw" {
                return answer;
            }
        }
    }
    fn nonce(&mut self) -> Vec<u8> {
        let nonce = self.call(json!({"type": "control_nonce"})).unwrap();
        BASE64.decode(nonce["nonce"].as_str().unwrap()).unwrap()
    }
    /// The check of its own key over the nonce.
    fn signed(&self, studio: &Studio, nonce: &[u8]) -> Value {
        let (host, id) = (studio.key.id(), self.id());
        let label = CONTROL_SIGNATURE_LABEL;
        let message = face_id::signed_message(label, CONTROL_CHECK, nonce, &host, &id, "");
        json!({"type": "control_check", "nonce": BASE64.encode(nonce),
               "signature": BASE64.encode(self.face.sign(&message.unwrap()))})
    }
    /// Checks its connection, and returns the token.
    fn check(&mut self, studio: &Studio) -> String {
        let nonce = self.nonce();
        let checked = self.call(self.signed(studio, &nonce)).unwrap();
        let token = checked["checked"]["resume_token"].as_str();
        token.unwrap_or_else(|| panic!("{checked}")).into()
    }
    fn resume(&mut self, token: &str) -> bool {
        let resume = json!({"type": "control_resume", "resume_token": token});
        let answer = self.call(resume).unwrap();
        assert_eq!(
            answer.get("checked").is_none(),
            answer == json!({"face_id_needed": {}})
        );
        answer.get("checked").is_some()
    }
    fn reconnect(&mut self, studio: &Studio) {
        self.line = studio.connect(&self.device).unwrap();
    }
    /// The device as the store has it.
    fn fields<'a>(&'a self, kind: &'a str, id: &'a str, public: &'a [u8]) -> [&'a [u8]; 3] {
        [kind.as_bytes(), id.as_bytes(), public]
    }
    fn key_tag(&self, host: &KeyPair, key: &[u8]) -> Vec<u8> {
        let (id, public) = (self.id(), self.device.public_key());
        let fields = self.fields("key", &id, &public);
        host.tag(LABEL, &[&fields[..], &[key]].concat())
    }
    fn exempt_tag(&self, host: &KeyPair) -> Vec<u8> {
        let (id, public) = (self.id(), self.device.public_key());
        host.tag(LABEL, &self.fields("exempt", &id, &public))
    }
}

fn studio() -> Studio {
    let studio = Studio::start(0);
    studio.on();
    studio
}
/// A host that does not set Face ID up, with everything else as `studio` has it.
fn closed(studio: Studio) -> Studio {
    restarted(studio, false)
}
fn restarted(studio: Studio, available: bool) -> Studio {
    let key = studio.key.clone();
    restarted_as(studio, key, available)
}
/// The same data under another start, whose own key is `key`.
fn restarted_as(studio: Studio, key: KeyPair, available: bool) -> Studio {
    let studio = started_again(studio, key, available);
    studio.on();
    studio
}
/// The same data and key under another start, with remote access as it was left.
fn restarted_off(studio: Studio) -> Studio {
    let key = studio.key.clone();
    started_again(studio, key, true)
}
fn started_again(studio: Studio, key: KeyPair, available: bool) -> Studio {
    let Studio {
        data,
        service,
        coordinator,
        ..
    } = studio;
    service.shutdown();
    drop(service);
    let options = control::Options { available };
    Studio::with_key(data, 0, coordinator, LIMITS, true, key, options)
}
fn host(studio: &Studio, json: Value) -> Result<Value, String> {
    studio.host(command(json))
}
fn setup_code(studio: &Studio, device: &str) -> Vec<u8> {
    let open = json!({"type": "control_enroll_open", "device_id": device});
    let qr: ControlQr = serde_json::from_value(host(studio, open).unwrap()).unwrap();
    assert_eq!(qr.payload.host_id, studio.key.id());
    assert_eq!(qr.payload.device_id, device);
    BASE64.decode(qr.payload.control_secret).unwrap()
}
fn allow(studio: &Studio, device: &str, key_id: &str) -> Result<Value, String> {
    host(
        studio,
        json!({"type": "control_allow", "device_id": device, "key_id": key_id}),
    )
}
fn exempt(studio: &Studio, device: &str, exempt: bool) -> Result<Value, String> {
    let exempt = json!({"type": "control_exempt", "device_id": device, "exempt": exempt});
    host(studio, exempt)
}
fn forget(studio: &Studio, device: &str) -> Result<Value, String> {
    host(
        studio,
        json!({"type": "control_disable", "device_id": device}),
    )
}
fn remove(studio: &Studio, device: &str) -> Result<Value, String> {
    host(
        studio,
        json!({"type": "remove_device", "device_id": device}),
    )
}
fn level(studio: &Studio, device: &str, level: &str) -> Result<Value, String> {
    let set = json!({"type": "set_device_level", "device_id": device, "level": level});
    host(studio, set)
}
fn make_code(studio: &Studio, device: &str) -> Result<[u8; 16], String> {
    let make = json!({"type": "control_make_code", "device_id": device});
    let made = host(studio, make)?;
    Ok(read_recovery_code(made["code"].as_str().unwrap()).unwrap())
}
fn access(studio: &Studio) -> ControlAccess {
    let access = host(studio, json!({"type": "control_access"})).unwrap();
    serde_json::from_value(access).unwrap()
}
fn device(studio: &Studio, id: &str) -> ControlDevice {
    let mut found = access(studio).devices.into_iter();
    found.find(|device| device.device_id == id).unwrap()
}
fn history(studio: &Studio) -> Vec<ControlChangeKind> {
    let history = host(studio, json!({"type": "control_history"})).unwrap();
    let history: ControlHistory = serde_json::from_value(history).unwrap();
    history.changes.iter().map(|change| change.kind).collect()
}
fn recorded(studio: &Studio, kind: ControlChangeKind) -> usize {
    let history = history(studio);
    history.into_iter().filter(|it| *it == kind).count()
}
fn notes(studio: &Studio) -> Vec<ControlNote> {
    let snapshot = host(studio, json!({"type": "snapshot"})).unwrap();
    let snapshot: Snapshot = serde_json::from_value(snapshot).unwrap();
    (snapshot.workspace_notes.into_iter())
        .filter_map(|note| match note {
            WorkspaceNote::Control(note) => Some(note),
            _ => None,
        })
        .collect()
}
fn noted(studio: &Studio, kind: ControlChangeKind) -> usize {
    (notes(studio).iter())
        .filter(|note| note.kind == kind)
        .count()
}
fn store(studio: &Studio) -> Store {
    let store = Store::open(studio.data.path().join("workspace.sqlite3"));
    let store = store.unwrap();
    store.busy_timeout(Duration::from_secs(5)).unwrap();
    store
}
fn count(studio: &Studio, table: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM {table}");
    store(studio).query_row(&sql, [], |row| row.get(0)).unwrap()
}
/// What a program does to the store, with no regard for the references.
fn tamper(studio: &Studio, sql: &str) {
    let store = store(studio);
    let sql = format!("PRAGMA foreign_keys = OFF; {sql}");
    store.execute_batch(&sql).unwrap();
}
fn plant_key(studio: &Studio, device: &str, key: &[u8], tag: Option<&[u8]>, code: Option<&[u8]>) {
    let sql = "INSERT OR REPLACE INTO control_keys (device_id, public_key, tag, code_tag)
               VALUES (?1, ?2, ?3, ?4)";
    let store = store(studio);
    store.execute(sql, params![device, key, tag, code]).unwrap();
}
fn plant_exemption(studio: &Studio, device: &str, tag: Option<&[u8]>) {
    let sql = "INSERT OR REPLACE INTO control_exempt (device_id, tag) VALUES (?1, ?2)";
    store(studio).execute(sql, params![device, tag]).unwrap();
}
/// Plants as many rows without a tag, before any other.
fn plant_many(studio: &Studio, table: &str, count: usize) {
    let (columns, values) = match table {
        "control_keys" => ("device_id, public_key", "'planted ' || i, x'00'"),
        _ => ("device_id", "'planted ' || i"),
    };
    tamper(
        studio,
        &format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count})
             INSERT INTO {table} (rowid, {columns}) SELECT i - 100000, {values} FROM n"
        ),
    );
}

fn device_commands() -> Vec<Value> {
    vec![
        json!({"type": "control_status"}),
        json!({"type": "control_enroll", "public_key": "", "proof": ""}),
        json!({"type": "control_nonce"}),
        json!({"type": "control_check", "nonce": "", "signature": ""}),
        json!({"type": "control_resume", "resume_token": ""}),
        json!({"type": "control_recover", "code": "", "public_key": ""}),
        json!({"type": "control_forget"}),
    ]
}
fn admin_commands() -> Vec<Value> {
    vec![
        json!({"type": "control_access"}),
        json!({"type": "control_history"}),
        json!({"type": "control_enroll_open", "device_id": "d"}),
        json!({"type": "control_enroll_close", "device_id": "d"}),
        json!({"type": "control_allow", "device_id": "d", "key_id": "k"}),
        json!({"type": "control_decline", "device_id": "d", "key_id": "k"}),
        json!({"type": "control_disable", "device_id": "d"}),
        json!({"type": "control_exempt", "device_id": "d", "exempt": true}),
        json!({"type": "control_make_code", "device_id": "d"}),
        json!({"type": "control_set_required", "required": true}),
        json!({"type": "control_dismiss_note", "note_id": "n"}),
        json!({"type": "control_remove_not_allowed", "id": "key:1"}),
    ]
}

/// Every command, as the wire names it, read from the enum's source.
fn every_command() -> Vec<String> {
    let source = include_str!("../../workspace-core/src/lib.rs");
    let start = source.find("pub enum Command {").unwrap();
    let end = start + source[start..].find("\nimpl Command {").unwrap();
    let snake = |name: &str| {
        let mut snake = String::new();
        for letter in name.chars() {
            if letter.is_ascii_uppercase() && !snake.is_empty() {
                snake.push('_');
            }
            snake.push(letter.to_ascii_lowercase());
        }
        snake
    };
    source[start..end]
        .lines()
        .filter(|line| line.starts_with("    ") && !line.starts_with("     "))
        .map(str::trim)
        .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(|line| snake(line.trim_end_matches([',', '{', ' '])))
        .collect()
}
fn control_commands() -> Vec<String> {
    let mut commands = every_command();
    commands.retain(|name| name.starts_with("control_"));
    commands
}

/// A client on the host's own socket.
struct Local {
    reader: BufReader<UnixStream>,
    asked: u64,
    received: String,
}
impl Local {
    fn connect(studio: &Studio, credential: Option<&str>, capabilities: &[&str]) -> Self {
        let path = socket::socket_path(studio.data.path()).unwrap();
        let mut local = Self {
            reader: BufReader::new(UnixStream::connect(path).unwrap()),
            asked: 0,
            received: String::new(),
        };
        let welcome = local.say(&json!({"hello": {
            "protocols": [2, 2], "app_version": "t", "client": {"name": "t", "kind": "script"},
            "capabilities": capabilities, "credential": credential,
        }}));
        let listed = welcome["welcome"]["capabilities"].as_array().unwrap();
        assert!(!listed.contains(&json!("control-check")));
        local
    }
    fn say(&mut self, value: &Value) -> Value {
        writeln!(self.reader.get_mut(), "{value}").unwrap();
        self.line()
    }
    fn line(&mut self) -> Value {
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        self.received.push_str(&line);
        serde_json::from_str(&line).unwrap()
    }
    fn call(&mut self, command: Value) -> Result<Value, String> {
        self.asked += 1;
        let id = format!("l{}", self.asked);
        let mut answer = self.say(&json!({"version": 2, "id": id, "command": command}));
        while answer["id"] != id.as_str() {
            answer = self.line();
        }
        match answer["error"].as_str() {
            Some(error) => Err(error.into()),
            None => Ok(answer["result"].clone()),
        }
    }
}
fn listen(studio: &Studio) -> socket::Listener {
    let options = socket::Options {
        credential: "secret".into(),
        // SAFETY: getuid cannot fail.
        owner: unsafe { libc::getuid() },
        binary: env!("CARGO_BIN_EXE_wiffletree-host").into(),
    };
    socket::listen(studio.service.clone(), studio.data.path(), options).unwrap()
}
fn has_control_note(snapshot: &Value) -> bool {
    let notes = snapshot["workspace_notes"].as_array().unwrap();
    notes.iter().any(|note| note["note"] == "control")
}

// Who may.

#[test]
fn the_hosts_own_socket_refuses_a_devices_commands_and_the_hosts_own_need_the_credential() {
    let studio = studio();
    let _listener = listen(&studio);
    for credential in [None, Some("secret")] {
        let mut local = Local::connect(&studio, credential, &[]);
        for command in device_commands() {
            let refused = local.call(command.clone()).unwrap_err();
            assert_eq!(refused, CONTROL_ONLY_FROM_A_DEVICE, "{command}");
        }
        for command in admin_commands() {
            let answer = local.call(command.clone());
            let human = answer.is_err_and(|error| error.contains("client credential is missing"));
            assert_eq!(human, credential.is_none(), "{command}");
        }
    }
    // Anything that reaches the service without a connection, such as a script's standard input.
    for command in device_commands() {
        let refused = host(&studio, command).unwrap_err();
        assert_eq!(refused, CONTROL_ONLY_FROM_A_DEVICE);
    }
    let mut tried: Vec<_> = (device_commands().iter().chain(&admin_commands()))
        .map(|command| command["type"].as_str().unwrap().to_owned())
        .collect();
    tried.sort();
    let mut all = control_commands();
    all.sort();
    assert_eq!(tried, all, "every command of Control's is tried");
}

#[test]
fn a_device_gives_none_of_the_hosts_own_commands_and_view_only_none_of_its_own() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    for command in admin_commands() {
        let refused = phone.call(command.clone()).unwrap_err();
        assert_eq!(refused, ONLY_THE_HOST, "{command}");
    }
    level(&studio, &phone.id(), "view_only").unwrap();
    phone.reconnect(&studio);
    for command in admin_commands() {
        let refused = phone.call(command.clone()).unwrap_err();
        assert_eq!(refused, ONLY_THE_HOST, "{command}");
    }
    for command in device_commands() {
        let refused = phone.call(command.clone()).unwrap_err();
        assert_eq!(refused, VIEW_ONLY, "{command}");
    }
}

#[test]
fn what_is_not_a_command_is_refused_without_quoting_it() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    for command in [
        json!({"type": "control_recover", "code": 1, "public_key": "marker"}),
        json!({"type": "control_of_a_later_version", "code": "marker"}),
    ] {
        let garbled = json!({"version": 2, "id": "x", "command": command});
        phone.line.socket.send(&garbled).unwrap();
        let answer: Value = phone.line.socket.receive().unwrap();
        assert_eq!(answer["error"], "Invalid Face ID command");
    }
    let garbled = json!({"version": 2, "id": "y", "command": {"type": "terminal_input"}});
    phone.line.socket.send(&garbled).unwrap();
    let answer: Value = phone.line.socket.receive().unwrap();
    assert_eq!(answer["error"], "Invalid terminal command");
}

// The gate, and what every build has.

#[test]
fn a_host_that_does_not_set_it_up_refuses_what_gives_and_runs_the_rest() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    let mut other = Phone::pair(&studio, "iPad");
    exempt(&studio, &other.id(), true).unwrap();
    make_code(&studio, &phone.id()).unwrap();
    plant_key(&studio, &other.id(), b"planted", None, None);
    let studio = closed(studio);
    phone.reconnect(&studio);
    other.reconnect(&studio);
    let dump = |studio: &Studio| {
        ["control_keys", "control_exempt", "control_switch"].map(|table| dump(studio, table))
    };
    let before = dump(&studio);
    let (id, key_id) = (phone.id(), phone.face.id());
    for command in [
        json!({"type": "control_enroll_open", "device_id": id}),
        json!({"type": "control_allow", "device_id": id, "key_id": key_id}),
        json!({"type": "control_make_code", "device_id": id}),
        json!({"type": "control_exempt", "device_id": id, "exempt": true}),
        json!({"type": "control_set_required", "required": true}),
    ] {
        let refused = host(&studio, command.clone()).unwrap_err();
        assert_eq!(refused, CONTROL_UNAVAILABLE, "{command}");
    }
    let enroll = json!({"type": "control_enroll", "public_key": "", "proof": ""});
    assert_eq!(phone.call(enroll).unwrap_err(), CONTROL_UNAVAILABLE);
    assert_eq!(dump(&studio), before);

    // What was allowed already counts as with the gate open.
    let status = phone.status();
    assert!(!status.available && !access(&studio).available);
    assert_eq!(status.standing, ControlStanding::FaceId);
    assert_eq!(status.key_id, Some(key_id.clone()));
    assert!(status.code_made);
    assert_eq!(other.status().standing, ControlStanding::NotRequired);

    assert!(!history(&studio).is_empty());
    let close = json!({"type": "control_enroll_close", "device_id": id});
    host(&studio, close).unwrap();
    let decline = json!({"type": "control_decline", "device_id": id, "key_id": key_id});
    let gone = "That request is no longer waiting";
    assert_eq!(host(&studio, decline).unwrap_err(), gone);
    let note = notes(&studio)[0].id.clone();
    let dismiss = json!({"type": "control_dismiss_note", "note_id": note});
    host(&studio, dismiss).unwrap();
    assert!(notes(&studio).iter().all(|it| it.id != note));
    let planted = access(&studio).not_allowed[0].id.clone();
    let remove = json!({"type": "control_remove_not_allowed", "id": planted});
    host(&studio, remove).unwrap();
    assert!(access(&studio).not_allowed.is_empty());
    exempt(&studio, &other.id(), false).unwrap();
    forget(&studio, &phone.id()).unwrap();
    assert_eq!(phone.status().standing, ControlStanding::NoKey);
    assert_eq!(other.status().standing, ControlStanding::NoKey);
    assert_eq!(
        (
            count(&studio, "control_keys"),
            count(&studio, "control_exempt")
        ),
        (0, 0)
    );
}

#[test]
fn every_build_offers_the_check_to_a_control_device_and_to_no_other() {
    for available in [true, false] {
        let mut studio = studio();
        if !available {
            studio = closed(studio);
        }
        let mut phone = Phone::pair(&studio, "iPhone");
        assert!(phone.line.capabilities.contains(&"control-check".into()));
        let raw = phone.call(json!({"type": "control_status"})).unwrap();
        let null = Value::Null;
        for (field, value) in [
            ("required", &json!(false)),
            ("switch_number", &json!(0)),
            ("switch_change", &null),
            ("available", &json!(available)),
            ("ends_in_ms", &null),
        ] {
            assert_eq!(raw.get(field), Some(value), "{field}");
        }
        let raw = host(&studio, json!({"type": "control_access"})).unwrap();
        assert_eq!(raw.get("switch_problem"), Some(&null));
        level(&studio, &phone.id(), "view_only").unwrap();
        phone.reconnect(&studio);
        assert!(!phone.line.capabilities.contains(&"control-check".into()));
    }
}

/// The one test that stands between the switch and the check: in raw JSON, so that it compiles
/// without either.
#[test]
fn the_switch_goes_on_only_with_the_check() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    make_code(&studio, &phone.id()).unwrap();
    let before = dump(&studio, "control_switch");
    let set = json!({"type": "control_set_required", "required": true});
    let answer = host(&studio, set);
    phone.reconnect(&studio);
    let raw_send = |studio: &Studio, phone: &mut Phone| {
        let send = json!({"version": 2, "id": "send", "command": {
            "type": "send", "id": "m", "sender": null, "recipient": studio.coordinator,
            "body": "Look", "attachments": [], "uploads": []}});
        phone.line.socket.send(&send).unwrap();
        loop {
            let answer: Value = phone.line.socket.receive().unwrap();
            if answer["id"] == "send" {
                return answer;
            }
        }
    };
    match answer {
        Err(_) => {
            assert_eq!(dump(&studio, "control_switch"), before);
            assert_eq!(
                phone.call(json!({"type": "control_status"})).unwrap()["required"],
                false
            );
            assert!(!phone.line.capabilities.contains(&"control-check".into()));
        }
        Ok(_) => {
            let refused = raw_send(&studio, &mut phone);
            assert_eq!(refused["code"], "face_id_needed");
            let studio = restarted(studio, true);
            phone.reconnect(&studio);
            assert_eq!(raw_send(&studio, &mut phone)["code"], "face_id_needed");
        }
    }
}

/// Run in CI, and by the release workflow built as a release and as the beta are. A host that has
/// terminals as a release would have them must check a device's change, or this fails. Whether
/// releases have terminals is a decision of its own, which does not compile on while they do not
/// set Face ID for Control up; that says nothing of whether the check is made, which this does.
#[test]
fn a_release_with_terminals_checks_control() {
    // As a release has them, and forced on, so that there is always something to look at.
    assert_eq!(
        offers_terminals_and_checks(terminals_on(true)),
        TERMINALS_IN_RELEASES
    );
    assert!(offers_terminals_and_checks(true));
}
/// Whether the host offers terminals. If it does, it must check.
fn offers_terminals_and_checks(on: bool) -> bool {
    let vectors: Value = serde_json::from_str(VECTORS).unwrap();
    let secret = vectors["keys"]["host_secret"].as_str().unwrap();
    let key = KeyPair::from_secret(&unhex(secret).unwrap()).unwrap();
    let data = tempfile::tempdir().unwrap();
    let mut set_up = Host::open_set_up(data.path()).unwrap();
    let project = set_up.create_project("Tide alerts").unwrap();
    set_up.set_live(&project.id, false).unwrap();
    let coordinator = set_up.sessions().unwrap().remove(0).id;
    drop(set_up);
    no_providers();
    let options = control::Options::default();
    let studio = Studio::with_key(data, 0, coordinator, LIMITS, on, key.clone(), options);
    studio.on();
    let mut phone = Phone::pair(&studio, "iPhone");
    if !phone.line.capabilities.contains(&"terminal".into()) {
        return false;
    }
    assert!(phone.line.capabilities.contains(&"control-check".into()));
    let switch = &vectors["switch"];
    let bytes = |value: &Value| unhex(value.as_str().unwrap()).unwrap();
    store(&studio)
        .execute(
            "INSERT OR REPLACE INTO control_switch (id, state, number, change, tag)
             VALUES (1, 'required', ?1, ?2, ?3)",
            params![
                bytes(&switch["number"]),
                bytes(&switch["change"]),
                bytes(&switch["required"]["tag"])
            ],
        )
        .unwrap();
    let studio = restarted_as(studio, key, control::Options::default().available);
    phone.reconnect(&studio);
    let send = json!({"version": 2, "id": "send", "command": {
        "type": "send", "id": "m", "sender": null, "recipient": studio.coordinator,
        "body": "Look", "attachments": [], "uploads": []}});
    phone.line.socket.send(&send).unwrap();
    loop {
        let answer: Value = phone.line.socket.receive().unwrap();
        if answer["id"] == "send" {
            let code = answer["code"].as_str().unwrap_or_default();
            assert!(
                ["face_id_needed", "face_id_not_set_up"].contains(&code),
                "{answer}"
            );
            return true;
        }
    }
}

#[test]
fn no_control_module_names_the_keychain() {
    fn rust_files(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            match path.is_dir() {
                true => rust_files(&path, found),
                false if path.extension().is_some_and(|end| end == "rs") => found.push(path),
                false => {}
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = vec![];
    for source in ["workspace-core/src", "workspace-host/src"] {
        rust_files(&crates.join(source), &mut found);
    }
    // A module of Control's is a file or a folder of that name, whatever its parent.
    let of_control = |path: &&PathBuf| {
        let parts = path.strip_prefix(crates).unwrap().components();
        parts
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .any(|part| {
                part.trim_end_matches(".rs")
                    .split('_')
                    .any(|it| it == "control")
            })
    };
    let modules: Vec<_> = found.iter().filter(of_control).collect();
    let named = |end: &str| modules.iter().any(|path| path.ends_with(end));
    assert!(named("workspace-core/src/control.rs"));
    assert!(named("workspace-host/src/control.rs"));
    assert!(named("workspace-host/src/control/store.rs"));
    assert!(named("workspace-host/src/service/control.rs"));
    for module in modules {
        let source = std::fs::read_to_string(module).unwrap().to_lowercase();
        for name in ["keychain", "host_key_service", "security_framework"] {
            assert!(!source.contains(name), "{} names {name}", module.display());
        }
    }
}

// Setup.

#[test]
fn setup_allows_the_key_the_human_saw_once_it_settled() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    phone.request(&studio);
    let (id, key_id) = (phone.id(), phone.face.id());
    assert_eq!(phone.status().pending_key_id, Some(key_id.clone()));
    assert_eq!(phone.status().key_id, None);
    let setup = device(&studio, &id).setup.unwrap();
    let request = setup.request.unwrap();
    assert_eq!(request.key_id, key_id);
    assert_eq!(
        request.allow_at - request.asked_at,
        SETTLE.as_millis() as i64
    );
    studio.pass(SETTLE - MOMENT);
    assert!(
        allow(&studio, &id, &key_id)
            .unwrap_err()
            .contains("only just came")
    );
    studio.pass(MOMENT);
    allow(&studio, &id, &key_id).unwrap();
    let status = phone.status();
    assert_eq!(status.standing, ControlStanding::FaceId);
    assert_eq!(
        (status.key_id, status.pending_key_id),
        (Some(key_id.clone()), None)
    );
    assert!(!status.code_made);
    let listed = device(&studio, &id);
    assert_eq!(
        (listed.standing, listed.key_id),
        (ControlStanding::FaceId, Some(key_id))
    );
    assert_eq!(listed.short_id, id[..8]);
}

#[test]
fn another_key_with_a_right_proof_refuses_allow_for_good() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let secret = phone.request(&studio);
    let other = KeyPair::generate().unwrap();
    let offered = phone.offer(&studio, &secret, &other.public_key());
    assert_eq!(offered, Ok(json!({"already_used": {}})));
    let face = phone.face.public_key();
    let again = phone.offer(&studio, &secret, &face);
    assert_eq!(
        again,
        Ok(json!({"waiting": {}})),
        "the first key still waits"
    );
    studio.pass(SETTLE * 2);
    for key in [phone.face.id(), other.id()] {
        assert!(allow(&studio, &phone.id(), &key).is_err());
    }
    assert_eq!(phone.status().standing, ControlStanding::NoKey);
    let (device_id, key_id) = (phone.id(), phone.face.id());
    let decline = json!({"type": "control_decline", "device_id": device_id, "key_id": key_id});
    host(&studio, decline).unwrap();
    assert_eq!(recorded(&studio, ControlChangeKind::Declined), 1);
}

#[test]
fn allow_is_refused_for_a_swapped_key_remote_access_off_view_only_and_after_a_restart() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    phone.request(&studio);
    let seen = phone.face.id();
    phone.face = KeyPair::generate().unwrap();
    phone.request(&studio);
    studio.pass(SETTLE);
    let gone = "That request is no longer waiting";
    assert_eq!(allow(&studio, &phone.id(), &seen).unwrap_err(), gone);

    host(
        &studio,
        json!({"type": "set_remote_access", "enabled": false}),
    )
    .unwrap();
    let off = "Turn on remote access first";
    assert_eq!(
        allow(&studio, &phone.id(), &phone.face.id()).unwrap_err(),
        off
    );
    let open = json!({"type": "control_enroll_open", "device_id": phone.id()});
    assert_eq!(host(&studio, open.clone()).unwrap_err(), off);
    studio.on();
    assert_eq!(
        allow(&studio, &phone.id(), &phone.face.id()).unwrap_err(),
        gone,
        "remote access off voided it"
    );
    phone.reconnect(&studio);

    phone.request(&studio);
    studio.pass(SETTLE);
    level(&studio, &phone.id(), "view_only").unwrap();
    let needs = "iPhone needs Control to use Face ID for Control";
    assert_eq!(
        allow(&studio, &phone.id(), &phone.face.id()).unwrap_err(),
        needs
    );
    assert_eq!(host(&studio, open).unwrap_err(), needs);
    assert_eq!(exempt(&studio, &phone.id(), true).unwrap_err(), needs);
    level(&studio, &phone.id(), "control").unwrap();
    assert_eq!(
        allow(&studio, &phone.id(), &phone.face.id()).unwrap_err(),
        gone,
        "View only voided it"
    );
    phone.reconnect(&studio);

    phone.request(&studio);
    let studio = restarted(studio, true);
    studio.pass(SETTLE);
    assert_eq!(
        allow(&studio, &phone.id(), &phone.face.id()).unwrap_err(),
        gone
    );
    assert_eq!(count(&studio, "control_keys"), 0);
}

#[test]
fn a_code_and_a_request_expire_and_are_recorded() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let secret = setup_code(&studio, &phone.id());
    studio.pass(Duration::from_secs(120));
    let face = phone.face.public_key();
    assert_eq!(
        phone.offer(&studio, &secret, &face).unwrap_err(),
        WRONG_CODE
    );
    phone.request(&studio);
    studio.pass(Duration::from_secs(600));
    until("the tick to expire it", || {
        recorded(&studio, ControlChangeKind::Expired) == 1
    });
    assert!(device(&studio, &phone.id()).setup.is_none());
    phone.request(&studio);
    let close = json!({"type": "control_enroll_close", "device_id": phone.id()});
    host(&studio, close).unwrap();
    assert_eq!(recorded(&studio, ControlChangeKind::Withdrawn), 1);
    assert_eq!(phone.status().pending_key_id, None);
}

#[test]
fn the_pairing_key_and_the_terminal_key_are_refused_after_the_proof() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let terminal = KeyPair::generate().unwrap();
    allow_terminal(&studio, &mut phone, &terminal);
    let used = "Use a new key for Face ID for Control";
    let secret = setup_code(&studio, &phone.id());
    for key in [phone.device.public_key(), terminal.public_key()] {
        let refused = phone.offer(&studio, b"another secret 1", &key).unwrap_err();
        assert_eq!(refused, WRONG_CODE, "a wrong proof learns nothing");
        assert_eq!(phone.offer(&studio, &secret, &key).unwrap_err(), used);
        assert_eq!(phone.status().pending_key_id, None);
    }
    let face = phone.face.public_key();
    assert_eq!(
        phone.offer(&studio, &secret, &face),
        Ok(json!({"waiting": {}}))
    );
}

/// Sets Terminal up for the phone, and returns the secret of its code.
fn allow_terminal(studio: &Studio, phone: &mut Phone, key: &KeyPair) -> Vec<u8> {
    let open = json!({"type": "terminal_enroll_open", "device_id": phone.id()});
    let qr: TerminalQr = serde_json::from_value(host(studio, open).unwrap()).unwrap();
    let secret = BASE64.decode(qr.payload.terminal_secret).unwrap();
    offer_terminal(studio, phone, TERMINAL_SETUP_LABEL, &secret, key).unwrap();
    studio.pass(SETTLE);
    let (device_id, key_id) = (phone.id(), key.id());
    let allow = json!({"type": "terminal_allow", "device_id": device_id, "key_id": key_id});
    host(studio, allow).unwrap();
    secret
}
fn offer_terminal(
    studio: &Studio,
    phone: &mut Phone,
    label: &str,
    secret: &[u8],
    key: &KeyPair,
) -> Result<Value, String> {
    let (host, public) = (studio.key.id(), key.public_key());
    let message = face_id::setup_message(label, &public, &host, &phone.id()).unwrap();
    phone.call(json!({
        "type": "terminal_enroll", "public_key": BASE64.encode(&public),
        "proof": BASE64.encode(face_id::setup_proof(secret, &message)),
    }))
}

#[test]
fn nothing_of_terminals_setup_is_valid_for_control_or_the_reverse() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let face = phone.face.clone();
    let key = face.public_key();
    let open = json!({"type": "terminal_enroll_open", "device_id": phone.id()});
    let qr: TerminalQr = serde_json::from_value(host(&studio, open).unwrap()).unwrap();
    let terminal = BASE64.decode(qr.payload.terminal_secret).unwrap();
    let control = setup_code(&studio, &phone.id());
    for (label, secret) in [
        (TERMINAL_SETUP_LABEL, &control),
        (CONTROL_SETUP_LABEL, &terminal),
        (TERMINAL_SETUP_LABEL, &terminal),
    ] {
        let refused = phone.offer_under(label, &studio, secret, &key).unwrap_err();
        assert_eq!(refused, WRONG_CODE, "{label}");
    }
    for (label, secret) in [
        (CONTROL_SETUP_LABEL, &terminal),
        (TERMINAL_SETUP_LABEL, &control),
        (CONTROL_SETUP_LABEL, &control),
    ] {
        assert!(
            offer_terminal(&studio, &mut phone, label, secret, &face).is_err(),
            "{label}"
        );
    }
    assert_eq!(phone.status().pending_key_id, None);
    let status = phone.call(json!({"type": "terminal_status"})).unwrap();
    assert_eq!(status["pending_key_id"], Value::Null);
    // Each takes its own, and one request is not the other's.
    assert!(phone.offer(&studio, &control, &key).is_ok());
    let status = phone.call(json!({"type": "terminal_status"})).unwrap();
    assert_eq!(status["pending_key_id"], Value::Null);
    let (device_id, key_id) = (phone.id(), face.id());
    let decline = json!({"type": "terminal_decline", "device_id": device_id, "key_id": key_id});
    assert!(host(&studio, decline).is_err());
    assert_eq!(phone.status().pending_key_id, Some(face.id()));
}

/// The same key for both, as a modified app could have it, so that the label alone tells them
/// apart.
#[test]
fn a_signature_for_control_opens_no_terminal() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    let network = json!({"type": "terminal_set_network", "network": "127.0.0.1", "allowed": true});
    host(&studio, network).unwrap();
    let face = phone.face.clone();
    allow_terminal(&studio, &mut phone, &face);
    for (label, action, opens) in [
        (CONTROL_SIGNATURE_LABEL, CONTROL_CHECK, false),
        (CONTROL_SIGNATURE_LABEL, TERMINAL_OPEN, false),
        (TERMINAL_SIGNATURE_LABEL, CONTROL_CHECK, false),
        (TERMINAL_SIGNATURE_LABEL, TERMINAL_OPEN, true),
    ] {
        let reply = phone.call(json!({"type": "terminal_nonce"})).unwrap();
        let nonce = BASE64.decode(reply["nonce"].as_str().unwrap()).unwrap();
        let host = studio.key.id();
        let message =
            face_id::signed_message(label, action, &nonce, &host, &phone.id(), "").unwrap();
        let answer = phone.call(json!({
            "type": "terminal_open", "nonce": BASE64.encode(nonce),
            "signature": BASE64.encode(face.sign(&message)), "cols": 80, "rows": 24,
        }));
        let refused = answer.unwrap() == json!({"face_id_needed": {}});
        assert_eq!(!refused, opens, "{label}, {action}");
    }
}

/// One that was planted is not an exemption already, so exempting the device is a change.
#[test]
fn exempting_a_device_whose_row_was_planted_is_noted() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let wrong = phone.exempt_tag(&KeyPair::generate().unwrap());
    for (at, tag) in [None, Some(wrong.as_slice())].into_iter().enumerate() {
        plant_exemption(&studio, &phone.id(), tag);
        assert_eq!(phone.status().standing, ControlStanding::NoKey);
        exempt(&studio, &phone.id(), true).unwrap();
        assert_eq!(phone.status().standing, ControlStanding::NotRequired);
        let kind = ControlChangeKind::Exempted;
        assert_eq!(noted(&studio, kind), 1);
        assert_eq!(recorded(&studio, kind), at + 1, "each is a change");
    }
}

#[test]
fn a_key_of_one_use_is_none_of_the_others_in_the_store() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let (id, public) = (phone.id(), phone.device.public_key());
    let key = phone.face.public_key();
    let fields: [&[u8]; 4] = [b"key", id.as_bytes(), &public, &key];
    let control_tag = studio.key.tag(LABEL, &fields);
    let terminal_tag = studio.key.tag(TERMINAL_LABEL, &fields);
    plant_key(&studio, &id, &key, Some(&terminal_tag), None);
    let sql = "INSERT INTO terminal_keys (device_id, public_key, tag) VALUES (?1, ?2, ?3)";
    store(&studio)
        .execute(sql, params![id, key, control_tag])
        .unwrap();
    assert_eq!(phone.status().standing, ControlStanding::NoKey);
    let status = phone.call(json!({"type": "terminal_status"})).unwrap();
    assert_eq!(status["enabled"], false);
    // Put the right way round, both count.
    plant_key(&studio, &id, &key, Some(&control_tag), None);
    let sql = "UPDATE terminal_keys SET tag = ?1";
    store(&studio).execute(sql, [terminal_tag]).unwrap();
    assert_eq!(phone.status().standing, ControlStanding::FaceId);
    let status = phone.call(json!({"type": "terminal_status"})).unwrap();
    assert_eq!(status["enabled"], true);
}

#[test]
fn an_allow_the_store_refuses_leaves_the_old_key_and_its_code_and_denies_nothing() {
    let trigger =
        "CREATE TRIGGER no BEFORE INSERT ON control_keys BEGIN SELECT RAISE(ABORT, 'no'); END";
    for (damage, mend) in [
        (trigger, "DROP TRIGGER no"),
        ("BEGIN IMMEDIATE", "ROLLBACK"),
        (
            "ALTER TABLE control_keys RENAME COLUMN tag TO other",
            "ALTER TABLE control_keys RENAME COLUMN other TO tag",
        ),
        (
            "ALTER TABLE control_keys RENAME TO gone",
            "ALTER TABLE gone RENAME TO control_keys",
        ),
    ] {
        let studio = studio();
        let mut phone = Phone::enrolled(&studio, "iPhone");
        make_code(&studio, &phone.id()).unwrap();
        let before = rows_of(&studio, "control_keys");
        let old = phone.face.id();
        phone.face = KeyPair::generate().unwrap();
        phone.request(&studio);
        studio.pass(SETTLE);
        let damaged = store(&studio);
        damaged.execute_batch(damage).unwrap();
        let refused = allow(&studio, &phone.id(), &phone.face.id()).unwrap_err();
        assert!(!refused.contains(NOT_SAVED), "{refused}");
        damaged.execute_batch(mend).unwrap();
        assert_eq!(rows_of(&studio, "control_keys"), before, "{damage}");
        let status = phone.status();
        assert_eq!(status.standing, ControlStanding::FaceId, "{damage}");
        assert_eq!(status.key_id, Some(old), "{damage}");
        assert!(
            status.code_made && status.pending_key_id.is_none(),
            "{damage}"
        );
        assert_eq!(noted(&studio, ControlChangeKind::NotSaved), 0);
        // It can be set up again at once.
        phone.enrol(&studio);
        let status = phone.status();
        assert_eq!(status.key_id, Some(phone.face.id()));
        assert!(!status.code_made, "a new key has no code");
    }
}

// What the store holds.

#[test]
fn a_planted_key_counts_only_with_its_own_tag() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let other = Phone::pair(&studio, "iPad");
    let (id, public) = (phone.id(), phone.device.public_key());
    let key = phone.face.public_key();
    let stranger = KeyPair::generate().unwrap();
    let tag = |fields: &[&[u8]]| studio.key.tag(LABEL, fields);
    let exempt: [&[u8]; 4] = [b"exempt", id.as_bytes(), &public, &key];
    let without_the_kind: [&[u8]; 3] = [id.as_bytes(), &public, &key];
    let without_the_id: [&[u8]; 3] = [b"key", &public, &key];
    let without_the_pairing_key: [&[u8]; 3] = [b"key", id.as_bytes(), &key];
    let without_the_key: [&[u8]; 3] = [b"key", id.as_bytes(), &public];
    let own: [&[u8]; 4] = [b"key", id.as_bytes(), &public, &key];
    for (name, wrong) in [
        ("none", None),
        ("empty", Some(vec![])),
        ("another device's", Some(other.key_tag(&studio.key, &key))),
        ("another kind's", Some(tag(&exempt))),
        ("an exemption's", Some(phone.exempt_tag(&studio.key))),
        (
            "another key's",
            Some(phone.key_tag(&studio.key, &stranger.public_key())),
        ),
        ("another host's", Some(phone.key_tag(&stranger, &key))),
        ("Terminal's", Some(studio.key.tag(TERMINAL_LABEL, &own))),
        ("one without the kind", Some(tag(&without_the_kind))),
        ("one without the device", Some(tag(&without_the_id))),
        (
            "one without the pairing key",
            Some(tag(&without_the_pairing_key)),
        ),
        ("one without the key", Some(tag(&without_the_key))),
    ] {
        plant_key(&studio, &id, &key, wrong.as_deref(), None);
        let status = phone.status();
        assert_eq!(status.standing, ControlStanding::NoKey, "{name}");
        assert_eq!((status.key_id, status.code_made), (None, false), "{name}");
        let listed = access(&studio);
        assert_eq!(listed.not_allowed.len(), 1, "{name}");
        assert_eq!(listed.not_allowed[0].device_id, id, "{name}");
    }
    let right = phone.key_tag(&studio.key, &key);
    assert_eq!(right, tag(&own));
    plant_key(&studio, &id, &key, Some(&right), None);
    assert_eq!(phone.status().standing, ControlStanding::FaceId);
    assert!(access(&studio).not_allowed.is_empty());
    // The same bytes as another type are another value.
    for column in [
        "device_id = CAST(device_id AS BLOB)",
        "tag = CAST(tag AS TEXT)",
    ] {
        tamper(&studio, &format!("UPDATE control_keys SET {column}"));
        assert_eq!(phone.status().standing, ControlStanding::NoKey, "{column}");
        let listed = access(&studio).not_allowed;
        assert_eq!(listed.len(), 1, "{column}");
        let id = listed[0].id.clone();
        let remove = json!({"type": "control_remove_not_allowed", "id": id});
        host(&studio, remove).unwrap();
        assert!(access(&studio).not_allowed.is_empty(), "{column}");
        plant_key(&studio, &phone.id(), &key, Some(&right), None);
    }
}

#[test]
fn a_planted_exemption_counts_only_with_its_own_tag() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let other = Phone::pair(&studio, "iPad");
    let (id, public) = (phone.id(), phone.device.public_key());
    let stranger = KeyPair::generate().unwrap();
    let tag = |fields: &[&[u8]]| studio.key.tag(LABEL, fields);
    let own: [&[u8]; 3] = [b"exempt", id.as_bytes(), &public];
    let key: [&[u8]; 3] = [b"key", id.as_bytes(), &public];
    for (name, wrong) in [
        ("none", None),
        ("another device's", Some(other.exempt_tag(&studio.key))),
        ("another kind's", Some(tag(&key))),
        ("a key's", Some(phone.key_tag(&studio.key, &public))),
        ("another host's", Some(phone.exempt_tag(&stranger))),
        ("Terminal's", Some(studio.key.tag(TERMINAL_LABEL, &own))),
        ("one without the kind", Some(tag(&own[1..]))),
        ("one without the pairing key", Some(tag(&own[..2]))),
        ("one without the device", Some(tag(&[own[0], own[2]]))),
    ] {
        plant_exemption(&studio, &id, wrong.as_deref());
        assert_eq!(phone.status().standing, ControlStanding::NoKey, "{name}");
        assert_eq!(access(&studio).not_allowed.len(), 1, "{name}");
    }
    plant_exemption(&studio, &id, Some(&tag(&own)));
    assert_eq!(phone.status().standing, ControlStanding::NotRequired);
    tamper(
        &studio,
        "UPDATE control_exempt SET device_id = CAST(device_id AS BLOB)",
    );
    assert_eq!(phone.status().standing, ControlStanding::NoKey);
}

#[test]
fn what_was_not_allowed_is_noted_once_and_more_than_is_listed_as_one_count() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    let other = Phone::pair(&studio, "iPad");
    plant_key(&studio, &other.id(), b"planted", None, None);
    let kind = ControlChangeKind::NotAllowed;
    for _ in 0..3 {
        phone.status();
        assert_eq!((recorded(&studio, kind), noted(&studio, kind)), (1, 1));
    }
    plant_many(&studio, "control_keys", 1001);
    let listed = access(&studio);
    assert_eq!(listed.not_allowed.len(), 50);
    // 950 of the 1,000 looked at, and 3 that were not, the phone's own among them.
    assert_eq!(listed.not_allowed_more, 953);
    assert_eq!(
        phone.status().standing,
        ControlStanding::FaceId,
        "its own row is found"
    );
    let more = |note: &ControlNote| note.more == Some(953) && note.id == "not_allowed";
    assert!(notes(&studio).iter().any(more));
    let more: Vec<_> = notes(&studio).into_iter().filter(more).collect();
    assert_eq!(
        (more[0].device_name.as_str(), more[0].short_id.as_str()),
        ("", "")
    );
    plant_many(&studio, "control_exempt", 1001);
    assert_eq!(phone.status().standing, ControlStanding::FaceId);
    assert_eq!(access(&studio).not_allowed_more, 1954);
}

/// A key or exemption this host allowed is never taken for one it did not, so that it cannot be
/// removed as one.
#[test]
fn what_cannot_be_told_is_neither_listed_nor_removed() {
    type Damage = (&'static str, fn(&Studio), fn(&Studio));
    let cases: [Damage; 3] = [
        (
            "the host's key",
            |studio| studio.keyless.store(true, Ordering::SeqCst),
            |studio| studio.keyless.store(false, Ordering::SeqCst),
        ),
        (
            "the device's row",
            |studio| {
                tamper(
                    studio,
                    "CREATE TABLE kept AS SELECT * FROM devices;
                     UPDATE devices SET public_key = 'text'",
                )
            },
            |studio| {
                let kept = "SELECT public_key FROM kept WHERE kept.id = devices.id";
                tamper(studio, &format!("UPDATE devices SET public_key = ({kept})"))
            },
        ),
        (
            "every device's",
            |studio| tamper(studio, "ALTER TABLE devices RENAME COLUMN level TO other"),
            |studio| tamper(studio, "ALTER TABLE devices RENAME COLUMN other TO level"),
        ),
    ];
    for (what, damage, mend) in cases {
        let studio = studio();
        let phone = Phone::enrolled(&studio, "iPhone");
        exempt(&studio, &phone.id(), true).unwrap();
        // One that is for no device, which no damage makes allowed.
        plant_many(&studio, "control_keys", 1);
        let off = json!({"type": "set_remote_access", "enabled": false});
        host(&studio, off).unwrap();
        let studio = restarted_off(studio);
        damage(&studio);
        let listed = access(&studio);
        let of_the_phone = |it: &ControlNotAllowed| it.device_id == phone.id();
        assert!(!listed.not_allowed.iter().any(of_the_phone), "{what}");
        assert_eq!(listed.not_allowed_more, 0, "{what}");
        let before = ["control_keys", "control_exempt"].map(|table| dump(&studio, table));
        for (table, id) in [("control_keys", "key"), ("control_exempt", "exempt")] {
            let sql = format!("SELECT rowid FROM {table} WHERE device_id = ?1");
            let rowid: i64 = (store(&studio))
                .query_row(&sql, [phone.id()], |row| row.get(0))
                .unwrap();
            let remove =
                json!({"type": "control_remove_not_allowed", "id": format!("{id}:{rowid}")});
            let refused = host(&studio, remove).unwrap_err();
            assert_eq!(
                refused, "Whether that was allowed could not be read",
                "{what}"
            );
        }
        let after = ["control_keys", "control_exempt"].map(|table| dump(&studio, table));
        assert_eq!(after, before, "{what}");
        let noted = format!("control_notes WHERE id = 'not_allowed:{}'", phone.id());
        assert_eq!(count(&studio, &noted), 0, "{what}: nor noted");
        mend(&studio);
        let listed = access(&studio).not_allowed;
        assert_eq!(listed.len(), 1, "{what}: the one that is for no device");
        let remove = json!({"type": "control_remove_not_allowed", "id": listed[0].id});
        host(&studio, remove).unwrap();
        assert_eq!(given(&studio), (1, 1), "{what}");
    }
}

// The recovery code.

#[test]
fn a_code_goes_with_forget_view_only_remove_pairing_again_and_a_new_key() {
    type Take = fn(&Studio, &mut Phone);
    let ways: [(&str, Take); 5] = [
        ("Forget", |studio, phone| {
            drop(forget(studio, &phone.id()).unwrap())
        }),
        ("View only", |studio, phone| {
            level(studio, &phone.id(), "view_only").unwrap();
            level(studio, &phone.id(), "control").unwrap();
        }),
        ("Remove", |studio, phone| {
            remove(studio, &phone.id()).unwrap();
            studio.pair(&phone.device, "iPhone");
        }),
        ("paired again", |studio, phone| {
            drop(studio.pair(&phone.device, "iPhone"))
        }),
        ("Allow", |studio, phone| {
            phone.face = KeyPair::generate().unwrap();
            phone.enrol(studio);
        }),
    ];
    for (name, take) in ways {
        let studio = studio();
        let mut phone = Phone::enrolled(&studio, "iPhone");
        let mut other = Phone::enrolled(&studio, "iPad");
        let code = make_code(&studio, &phone.id()).unwrap();
        make_code(&studio, &other.id()).unwrap();
        assert!(phone.status().code_made && other.status().code_made);
        take(&studio, &mut phone);
        phone.reconnect(&studio);
        assert!(!phone.status().code_made, "{name}");
        assert!(!device(&studio, &phone.id()).code_made, "{name}");
        assert!(other.status().code_made, "{name}: each device has its own");
        let (data, key) = stopped(studio);
        let new = KeyPair::generate().unwrap();
        let opened = Host::open(data.path()).unwrap();
        let spent = recover(&opened, &key, &phone.id(), &code, &new);
        assert_eq!(
            spent.unwrap_err(),
            "That recovery code doesn't work",
            "{name}"
        );
    }
}

/// Stops the host, for the store's own functions.
fn stopped(studio: Studio) -> (tempfile::TempDir, KeyPair) {
    let Studio {
        data, service, key, ..
    } = studio;
    service.shutdown();
    drop(service);
    (data, key)
}
fn recover(
    host: &Host,
    key: &KeyPair,
    device: &str,
    code: &[u8],
    new: &KeyPair,
) -> Result<String, String> {
    let (off, new) = (control::switch::Switch::default(), new.public_key());
    host.recover_control(key, device, code, &new, None, 1_000, &off)
        .map(|(key_id, _)| key_id)
        .map_err(|error| format!("{error:#}"))
}
/// The key, its tag and its code's tag.
type KeyRow = (Vec<u8>, Vec<u8>, Option<Vec<u8>>);
fn key_row(data: &Path, device: &str) -> Option<KeyRow> {
    let store = Store::open(data.join("workspace.sqlite3")).unwrap();
    let sql = "SELECT public_key, tag, code_tag FROM control_keys WHERE device_id = ?1";
    let row = store.query_row(sql, [device], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    });
    row.optional().unwrap()
}

#[test]
fn a_code_is_made_for_a_key_in_force_and_stored_only_as_its_tag() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let refused = make_code(&studio, &phone.id()).unwrap_err();
    assert_eq!(refused, "Set up Face ID for iPhone first");
    exempt(&studio, &phone.id(), true).unwrap();
    assert!(
        make_code(&studio, &phone.id()).is_err(),
        "an exemption is no key"
    );
    phone.enrol(&studio);
    let first = make_code(&studio, &phone.id()).unwrap();
    let second = make_code(&studio, &phone.id()).unwrap();
    assert_ne!(first, second);
    assert_eq!(recorded(&studio, ControlChangeKind::CodeMade), 2);
    let (id, public, face) = (
        phone.id(),
        phone.device.public_key(),
        phone.face.public_key(),
    );
    let fields: [&[u8]; 5] = [b"code", id.as_bytes(), &public, &face, &second];
    let expected = studio.key.tag(LABEL, &fields);
    let (_, _, stored) = key_row(studio.data.path(), &id).unwrap();
    assert_eq!(stored, Some(expected));
    // A key that does not count takes no code.
    tamper(&studio, "UPDATE control_keys SET tag = x'00'");
    assert!(make_code(&studio, &phone.id()).is_err());

    let (_data, key) = stopped(studio);
    let opened = Host::open(_data.path()).unwrap();
    let new = KeyPair::generate().unwrap();
    assert!(
        recover(&opened, &key, &id, &second, &new).is_err(),
        "nor a code"
    );
}

#[test]
fn a_code_that_the_store_does_not_take_is_not_shown_and_the_last_one_stays() {
    for damage in [
        "CREATE TRIGGER no BEFORE UPDATE ON control_keys BEGIN SELECT RAISE(ABORT, 'no'); END",
        "BEGIN IMMEDIATE",
        "ALTER TABLE control_keys RENAME COLUMN code_tag TO other",
    ] {
        let studio = studio();
        let phone = Phone::enrolled(&studio, "iPhone");
        make_code(&studio, &phone.id()).unwrap();
        let before = key_row(studio.data.path(), &phone.id());
        let damaged = store(&studio);
        damaged.execute_batch(damage).unwrap();
        assert!(make_code(&studio, &phone.id()).is_err(), "{damage}");
        let _ = damaged.execute_batch("ROLLBACK");
        let mend = "ALTER TABLE control_keys RENAME COLUMN other TO code_tag";
        let _ = damaged.execute_batch(mend);
        assert_eq!(key_row(studio.data.path(), &phone.id()), before, "{damage}");
    }
}

#[test]
fn a_code_is_spent_once_with_its_note_and_for_its_own_device_and_key() {
    let studio = studio();
    let phone = Phone::enrolled(&studio, "iPhone");
    let other = Phone::enrolled(&studio, "iPad");
    let code = make_code(&studio, &phone.id()).unwrap();
    let others = make_code(&studio, &other.id()).unwrap();
    let key_notes = noted(&studio, ControlChangeKind::KeyAllowed);
    let (data, key) = stopped(studio);
    let opened = Host::open(data.path()).unwrap();
    let wrong = "That recovery code doesn't work";
    let used = "Use a new key for Face ID for Control";
    let new = KeyPair::generate().unwrap();
    let before = key_row(data.path(), &phone.id()).unwrap();
    for (device, code) in [
        (phone.id(), vec![0; 16]),
        (phone.id(), others.to_vec()),
        (other.id(), code.to_vec()),
        (phone.id(), code[..15].to_vec()),
        ("no such device".into(), code.to_vec()),
    ] {
        assert_eq!(
            recover(&opened, &key, &device, &code, &new).unwrap_err(),
            wrong
        );
    }
    // A key that may not be one is refused before the code is looked at, which spends nothing.
    let terminal = KeyPair::generate().unwrap().public_key();
    let refused = |public: &[u8], code: &[u8]| {
        let id = phone.id();
        let off = control::switch::Switch::default();
        let given = opened.recover_control(&key, &id, code, public, Some(&terminal), 1_000, &off);
        given.map(drop).unwrap_err().to_string()
    };
    for public in [
        phone.device.public_key(),
        phone.face.public_key(),
        terminal.clone(),
        b"no key".to_vec(),
    ] {
        assert_eq!(refused(&public, &code), used);
        assert_eq!(refused(&public, &[0; 16]), used);
    }
    // Another host's key fits nothing.
    let stranger = KeyPair::generate().unwrap();
    assert_eq!(
        recover(&opened, &stranger, &phone.id(), &code, &new).unwrap_err(),
        wrong
    );
    assert_eq!(key_row(data.path(), &phone.id()).unwrap(), before);

    assert_eq!(
        recover(&opened, &key, &phone.id(), &code, &new),
        Ok(new.id())
    );
    let (public, tag, spent) = key_row(data.path(), &phone.id()).unwrap();
    assert_eq!(public, new.public_key());
    assert_eq!(tag, phone.key_tag(&key, &new.public_key()));
    assert_eq!(spent, None, "the code went with it");
    let another = KeyPair::generate().unwrap();
    assert_eq!(
        recover(&opened, &key, &phone.id(), &code, &another).unwrap_err(),
        wrong
    );
    // A note says so, and no other kind does.
    let notes = opened.snapshot().unwrap().workspace_notes;
    let control: Vec<_> = (notes.iter())
        .filter_map(|note| match note {
            WorkspaceNote::Control(note) => Some(note),
            _ => None,
        })
        .collect();
    let recovered: Vec<_> = (control.iter())
        .filter(|note| note.kind == ControlChangeKind::Recovered)
        .collect();
    assert_eq!(recovered.len(), 1);
    let id = phone.id();
    let expected = json!({
        "note": "control", "id": format!("recovered:{id}"), "kind": "recovered",
        "device_name": "iPhone", "short_id": &id[..8], "at": 1000, "more": null,
    });
    let note = WorkspaceNote::Control((**recovered[0]).clone());
    assert_eq!(serde_json::to_value(&note).unwrap(), expected);
    let allowed = control
        .iter()
        .filter(|it| it.kind == ControlChangeKind::KeyAllowed);
    assert_eq!(allowed.count(), key_notes);

    // The limit it is: the row from before, put back, recovers again with the spent code.
    let store = Store::open(data.path().join("workspace.sqlite3")).unwrap();
    let sql = "UPDATE control_keys SET public_key = ?2, tag = ?3, code_tag = ?4
               WHERE device_id = ?1";
    let row = params![phone.id(), before.0, before.1, before.2];
    store.execute(sql, row).unwrap();
    assert_eq!(
        recover(&opened, &key, &phone.id(), &code, &another),
        Ok(another.id())
    );
}

#[test]
fn a_view_only_device_recovers_nothing() {
    let studio = studio();
    let phone = Phone::enrolled(&studio, "iPhone");
    let code = make_code(&studio, &phone.id()).unwrap();
    let (data, key) = stopped(studio);
    let opened = Host::open(data.path()).unwrap();
    let store = Store::open(data.path().join("workspace.sqlite3")).unwrap();
    store
        .execute("UPDATE devices SET level = 'view_only'", [])
        .unwrap();
    let new = KeyPair::generate().unwrap();
    let wrong = "That recovery code doesn't work";
    assert_eq!(
        recover(&opened, &key, &phone.id(), &code, &new).unwrap_err(),
        wrong
    );
    store
        .execute("UPDATE devices SET level = 'control'", [])
        .unwrap();
    assert_eq!(
        recover(&opened, &key, &phone.id(), &code, &new),
        Ok(new.id())
    );
}

#[test]
fn a_spending_is_all_or_nothing_whichever_write_fails() {
    let trigger = |table: &str| {
        format!("CREATE TRIGGER no BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT, 'no'); END")
    };
    let cases = [
        trigger("control_keys"),
        trigger("control_changes"),
        trigger("control_notes"),
        "ALTER TABLE control_changes RENAME TO gone".into(),
        "ALTER TABLE control_notes RENAME TO gone".into(),
        "ALTER TABLE control_keys RENAME TO gone".into(),
        "BEGIN IMMEDIATE".into(),
        failing_commit("control_notes"),
    ];
    for damage in cases {
        let studio = studio();
        let phone = Phone::enrolled(&studio, "iPhone");
        let code = make_code(&studio, &phone.id()).unwrap();
        let (data, key) = stopped(studio);
        let before = key_row(data.path(), &phone.id()).unwrap();
        let opened = Host::open(data.path()).unwrap();
        let store = Store::open(data.path().join("workspace.sqlite3")).unwrap();
        let tables = ["control_changes", "control_notes"];
        // Renaming a table and back leaves its name in quotes.
        let rows = |store: &Store| tables.map(|table| dump_of(store, table).replace("\\\"", ""));
        let told = rows(&store);
        store.execute_batch(&damage).unwrap();
        let new = KeyPair::generate().unwrap();
        assert!(
            recover(&opened, &key, &phone.id(), &code, &new).is_err(),
            "{damage}"
        );
        let _ = store.execute_batch("ROLLBACK");
        store.execute_batch("DROP TRIGGER IF EXISTS no").unwrap();
        for table in ["control_changes", "control_notes", "control_keys"] {
            let there = "SELECT count(*) FROM sqlite_schema WHERE name = ?1";
            let there: i64 = store.query_row(there, [table], |row| row.get(0)).unwrap();
            if there == 0 {
                let mend = format!("ALTER TABLE gone RENAME TO {table}");
                store.execute_batch(&mend).unwrap();
            }
        }
        assert_eq!(
            key_row(data.path(), &phone.id()).unwrap(),
            before,
            "{damage}"
        );
        assert_eq!(rows(&store), told, "{damage}");
        let recovered = recover(&opened, &key, &phone.id(), &code, &new);
        assert_eq!(recovered, Ok(new.id()), "{damage}: the code still works");
    }
}

/// A trigger whose effect shows only when the transaction commits.
fn failing_commit(table: &str) -> String {
    format!(
        "CREATE TABLE late (id TEXT REFERENCES devices(id) DEFERRABLE INITIALLY DEFERRED);
         CREATE TRIGGER no AFTER INSERT ON {table} BEGIN INSERT INTO late VALUES ('none'); END"
    )
}

#[test]
fn a_planted_code_makes_code_made_true_and_recovers_nothing() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    let (id, public, face) = (
        phone.id(),
        phone.device.public_key(),
        phone.face.public_key(),
    );
    let (key, other) = (studio.key.clone(), KeyPair::generate().unwrap());
    let code = [7; 16];
    let own: [&[u8]; 5] = [b"code", id.as_bytes(), &public, &face, &code];
    let without_the_key: [&[u8]; 4] = [b"code", id.as_bytes(), &public, &code];
    let another_key = other.public_key();
    let of_another_key: [&[u8]; 5] = [b"code", id.as_bytes(), &public, &another_key, &code];
    let of_a_key: [&[u8]; 5] = [b"key", id.as_bytes(), &public, &face, &code];
    let without_the_device: [&[u8]; 4] = [b"code", &public, &face, &code];
    let without_the_pairing_key: [&[u8]; 4] = [b"code", id.as_bytes(), &face, &code];
    let wrong = [
        vec![1; 32],
        key.tag(LABEL, &without_the_key),
        key.tag(LABEL, &of_another_key),
        key.tag(LABEL, &of_a_key),
        key.tag(LABEL, &without_the_device),
        key.tag(LABEL, &without_the_pairing_key),
        key.tag(LABEL, &own[..4]),
        key.tag(TERMINAL_LABEL, &own),
        other.tag(LABEL, &own),
    ];
    let tag = phone.key_tag(&key, &face);
    plant_key(&studio, &id, &face, Some(&tag), Some(&wrong[0]));
    assert!(phone.status().code_made, "the limit it is");
    assert!(device(&studio, &id).code_made);
    for other in ["x'00'", "'text'", "NULL", "7"] {
        tamper(
            &studio,
            &format!("UPDATE control_keys SET code_tag = {other}"),
        );
        assert!(!phone.status().code_made, "{other}");
    }
    let (data, key) = stopped(studio);
    let opened = Host::open(data.path()).unwrap();
    let store = Store::open(data.path().join("workspace.sqlite3")).unwrap();
    let new = KeyPair::generate().unwrap();
    let plant = |tag: &[u8]| {
        let sql = "UPDATE control_keys SET code_tag = ?1";
        store.execute(sql, [tag]).unwrap();
    };
    for planted in &wrong {
        plant(planted);
        assert!(
            recover(&opened, &key, &id, &code, &new).is_err(),
            "{}",
            hex(planted)
        );
    }
    plant(&key.tag(LABEL, &own));
    assert_eq!(
        recover(&opened, &key, &id, &code, &new),
        Ok(new.id()),
        "its own does"
    );
}

// Taking away.

type Way = fn(&Studio, &str) -> Result<Value, String>;

fn ways() -> [(&'static str, &'static [&'static str], Way); 5] {
    [
        ("Forget", &["control_keys"], forget),
        ("exemption ended", &["control_exempt"], |studio, id| {
            exempt(studio, id, false)
        }),
        (
            "View only",
            &["control_keys", "control_exempt"],
            |studio, id| level(studio, id, "view_only"),
        ),
        ("Remove", &["control_keys", "control_exempt"], remove),
        (
            "paired again",
            &["control_keys", "control_exempt"],
            pair_again,
        ),
    ]
}
fn pair_again(studio: &Studio, id: &str) -> Result<Value, String> {
    let device = DEVICES.with(|devices| {
        let devices = devices.borrow();
        (devices.iter().find(|device| device.id() == id))
            .unwrap()
            .clone()
    });
    let code = studio.open_pairing();
    let paired = workspace_core::remote_client::pair(&studio.address(), &code, &device, "iPhone");
    paired
        .map(|_| Value::Null)
        .map_err(|error| error.to_string())
}
thread_local! {
    /// The devices' own keys, for `pair_again`, which is given only an id.
    static DEVICES: std::cell::RefCell<Vec<KeyPair>> = const { std::cell::RefCell::new(vec![]) };
}

#[test]
fn every_way_of_taking_away_deletes_the_rows_and_ends_the_setup() {
    for (name, tables, take) in ways() {
        let studio = studio();
        let mut phone = Phone::enrolled(&studio, "iPhone");
        let mut other = Phone::enrolled(&studio, "iPad");
        DEVICES.with(|devices| devices.borrow_mut().push(phone.device.clone()));
        exempt(&studio, &phone.id(), true).unwrap();
        exempt(&studio, &other.id(), true).unwrap();
        make_code(&studio, &phone.id()).unwrap();
        phone.face = KeyPair::generate().unwrap();
        phone.request(&studio);
        take(&studio, &phone.id()).unwrap();
        for table in ["control_keys", "control_exempt"] {
            let left = if tables.contains(&table) { 1 } else { 2 };
            assert_eq!(count(&studio, table), left, "{name}: {table}");
        }
        assert_eq!(
            other.status().standing,
            ControlStanding::NotRequired,
            "{name}"
        );
        assert_eq!(other.status().key_id, Some(other.face.id()), "{name}");
        studio.pass(SETTLE);
        let late = allow(&studio, &phone.id(), &phone.face.id());
        assert!(late.is_err(), "{name}: the request went with it");
        // Pressed again, with nothing to take, it is fine, and a device that is not there is not.
        if matches!(name, "Forget" | "exemption ended") {
            take(&studio, &phone.id()).unwrap();
            assert!(take(&studio, "no such device").is_err());
        }
    }
}

/// It may be someone else's key, and nothing else would tell of it.
#[test]
fn a_waiting_request_that_a_take_away_ends_is_recorded() {
    for (name, _, take) in ways() {
        for waits in [true, false] {
            let studio = studio();
            let mut phone = Phone::pair(&studio, "iPhone");
            DEVICES.with(|devices| devices.borrow_mut().push(phone.device.clone()));
            match waits {
                true => drop(phone.request(&studio)),
                false => drop(setup_code(&studio, &phone.id())),
            }
            take(&studio, &phone.id()).unwrap();
            let expected = if waits { 1 } else { 0 };
            let withdrawn = recorded(&studio, ControlChangeKind::Withdrawn);
            assert_eq!(withdrawn, expected, "{name}, a request: {waits}");
        }
    }
}

#[test]
fn what_was_taken_and_not_saved_is_denied_until_it_is() {
    // Each waits for the host's own next try, so they run side by side.
    std::thread::scope(|scope| {
        for (name, tables, take) in ways() {
            for table in tables {
                for locked in [false, true] {
                    scope.spawn(move || denied_until_it_is_saved(name, table, locked, take));
                }
            }
        }
    });
}
fn denied_until_it_is_saved(name: &str, table: &str, locked: bool, take: Way) {
    let trigger =
        format!("CREATE TRIGGER no BEFORE DELETE ON {table} BEGIN SELECT RAISE(ABORT, 'no'); END");
    let damage = match locked {
        true => "BEGIN IMMEDIATE",
        false => &trigger,
    };
    let what = format!("{name}, {damage}");
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    DEVICES.with(|devices| devices.borrow_mut().push(phone.device.clone()));
    exempt(&studio, &phone.id(), true).unwrap();
    make_code(&studio, &phone.id()).unwrap();
    let damaged = store(&studio);
    damaged.execute_batch(damage).unwrap();
    let refused = take(&studio, &phone.id()).unwrap_err();
    assert!(refused.contains(NOT_SAVED), "{what}: {refused}");
    let listed = device(&studio, &phone.id());
    assert_eq!(listed.standing, ControlStanding::NoKey, "{what}");
    assert_eq!((listed.key_id, listed.code_made), (None, false), "{what}");
    let expected = if locked { 0 } else { 1 };
    let raised = noted(&studio, ControlChangeKind::NotSaved);
    assert_eq!(raised, expected, "{what}: noted once the store takes it");

    let _ = damaged.execute_batch("ROLLBACK");
    damaged.execute_batch("DROP TRIGGER IF EXISTS no").unwrap();
    // The store may be well again, and it is denied all the same.
    if !matches!(name, "View only" | "Remove") {
        phone.reconnect(&studio);
        let status = phone.status();
        assert_eq!(status.standing, ControlStanding::NoKey, "{what}");
        assert_eq!((status.key_id, status.code_made), (None, false), "{what}");
        let enroll = phone.offer(&studio, b"secret", &phone.face.public_key());
        assert_eq!(enroll.unwrap_err(), FIRST, "{what}");
        for refused in [
            exempt(&studio, &phone.id(), true),
            make_code(&studio, &phone.id()).map(|_| Value::Null),
            host(
                &studio,
                json!({"type": "control_enroll_open", "device_id": phone.id()}),
            ),
            allow(&studio, &phone.id(), &phone.face.id()),
        ] {
            assert_eq!(refused.unwrap_err(), FIRST, "{what}");
        }
    }
    until_within(Duration::from_secs(20), "the host to save it", || {
        count(&studio, table) == 0
    });
    until_within(Duration::from_secs(20), "its note to go", || {
        noted(&studio, ControlChangeKind::NotSaved) == 0
    });
    assert_eq!(recorded(&studio, ControlChangeKind::NotSaved), 1, "{what}");
}

#[test]
fn every_way_of_taking_away_acts_in_memory_when_a_table_cannot_be_read() {
    for (name, tables, take) in ways() {
        for table in tables {
            let what = format!("{name}, {table}");
            let studio = studio();
            let mut phone = Phone::enrolled(&studio, "iPhone");
            DEVICES.with(|devices| devices.borrow_mut().push(phone.device.clone()));
            exempt(&studio, &phone.id(), true).unwrap();
            let damage = format!("ALTER TABLE {table} RENAME COLUMN device_id TO other");
            store(&studio).execute_batch(&damage).unwrap();
            let taken = take(&studio, &phone.id());
            let told = access(&studio).devices;
            let mend = format!("ALTER TABLE {table} RENAME COLUMN other TO device_id");
            store(&studio).execute_batch(&mend).unwrap();
            if name == "Remove" {
                // The device's row went, and everything with it by the cascade. What could not be
                // looked for is denied, and told, though its device is gone.
                taken.unwrap();
                assert_eq!((count(&studio, table), count(&studio, "devices")), (0, 0));
                let not_saved = match *table {
                    "control_keys" => ControlUnsaved::Key,
                    _ => ControlUnsaved::Exemption,
                };
                let [told] = told.as_slice() else {
                    panic!("{what}: {told:?}");
                };
                assert_eq!(told.short_id, phone.id()[..8], "{what}");
                assert_eq!(told.not_saved, [not_saved], "{what}");
                continue;
            }
            assert!(taken.unwrap_err().contains(NOT_SAVED), "{what}");
            let listed = device(&studio, &phone.id());
            assert_eq!(listed.standing, ControlStanding::NoKey, "{what}: denied");
            assert_eq!(listed.key_id, None, "{what}");
            if name != "View only" {
                phone.reconnect(&studio);
                assert_eq!(phone.status().standing, ControlStanding::NoKey, "{what}");
            }
        }
    }
}

#[test]
fn a_table_that_cannot_be_read_keeps_nothing_in_force_and_a_take_away_is_denied() {
    for (table, take) in [
        ("control_keys", forget as Way),
        ("control_exempt", |studio: &Studio, id: &str| {
            exempt(studio, id, false)
        }),
    ] {
        let studio = studio();
        let mut phone = Phone::enrolled(&studio, "iPhone");
        exempt(&studio, &phone.id(), true).unwrap();
        let damage = format!("ALTER TABLE {table} RENAME TO gone");
        store(&studio).execute_batch(&damage).unwrap();
        let unread = phone.call(json!({"type": "control_status"})).unwrap_err();
        assert!(unread.contains("no such table"), "{unread}");
        let listed = device(&studio, &phone.id());
        assert_eq!(listed.standing, ControlStanding::NoKey);
        assert!(take(&studio, &phone.id()).unwrap_err().contains(NOT_SAVED));
        let mend = format!("ALTER TABLE gone RENAME TO {table}");
        store(&studio).execute_batch(&mend).unwrap();
        assert_eq!(
            phone.status().standing,
            ControlStanding::NoKey,
            "denied, not gone"
        );
        take(&studio, &phone.id()).unwrap();
        let left = match table {
            "control_keys" => ControlStanding::NotRequired,
            _ => ControlStanding::FaceId,
        };
        assert_eq!(
            phone.status().standing,
            left,
            "what it did not name counts again"
        );
    }
}

#[test]
fn a_denied_exemption_denies_the_key_beside_it_and_a_denied_level_and_row_both() {
    for (write, take) in [
        (
            "DELETE ON control_exempt",
            (|studio: &Studio, id: &str| exempt(studio, id, false)) as Way,
        ),
        ("UPDATE OF level ON devices", |studio: &Studio, id: &str| {
            level(studio, id, "view_only")
        }),
        ("DELETE ON devices", remove),
    ] {
        let studio = studio();
        let mut phone = Phone::enrolled(&studio, "iPhone");
        exempt(&studio, &phone.id(), true).unwrap();
        phone.request(&studio);
        let rows = |studio: &Studio| {
            (
                count(studio, "control_keys"),
                count(studio, "control_exempt"),
            )
        };
        let damaged = store(&studio);
        let trigger =
            format!("CREATE TRIGGER no BEFORE {write} BEGIN SELECT RAISE(ABORT, 'no'); END");
        damaged.execute_batch(&trigger).unwrap();
        assert!(
            take(&studio, &phone.id()).unwrap_err().contains(NOT_SAVED),
            "{write}"
        );
        let setup = device(&studio, &phone.id()).setup;
        assert_eq!(
            setup, None,
            "{write}: ended in memory, whatever the store does"
        );
        let expected = match write {
            "DELETE ON control_exempt" => (1, 1),
            // Each delete is tried by itself, so neither waits for the row.
            _ => (0, 0),
        };
        assert_eq!(rows(&studio), expected, "{write}");
        // Put back, the rows this host sealed count for nothing while it is denied.
        let (key, tag) = (
            phone.face.public_key(),
            phone.key_tag(&studio.key, &phone.face.public_key()),
        );
        plant_key(&studio, &phone.id(), &key, Some(&tag), Some(&[1; 32]));
        let listed = device(&studio, &phone.id());
        assert_eq!(listed.standing, ControlStanding::NoKey, "{write}");
        assert_eq!((listed.key_id, listed.code_made), (None, false), "{write}");
        assert_eq!(
            exempt(&studio, &phone.id(), true).unwrap_err(),
            FIRST,
            "{write}"
        );
    }
}

#[test]
fn control_set_after_a_removal_that_failed_brings_nothing_back() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    exempt(&studio, &phone.id(), true).unwrap();
    make_code(&studio, &phone.id()).unwrap();
    for trigger in [
        "CREATE TRIGGER a BEFORE DELETE ON devices BEGIN SELECT RAISE(ABORT, 'no'); END",
        "CREATE TRIGGER b BEFORE DELETE ON control_keys BEGIN SELECT RAISE(ABORT, 'no'); END",
    ] {
        store(&studio).execute_batch(trigger).unwrap();
    }
    assert!(
        remove(&studio, &phone.id())
            .unwrap_err()
            .contains(NOT_SAVED)
    );
    assert_eq!(count(&studio, "control_exempt"), 0);
    level(&studio, &phone.id(), "control").unwrap();
    phone.reconnect(&studio);
    let status = phone.status();
    assert_eq!(
        status.standing,
        ControlStanding::NoKey,
        "the key is denied all the same"
    );
    assert!(!status.code_made);
    assert_eq!(exempt(&studio, &phone.id(), true).unwrap_err(), FIRST);
    store(&studio)
        .execute_batch("DROP TRIGGER a; DROP TRIGGER b")
        .unwrap();
    forget(&studio, &phone.id()).unwrap();
    exempt(&studio, &phone.id(), true).unwrap();
}

#[test]
fn what_is_denied_of_one_use_leaves_the_other_alone() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    let terminal = KeyPair::generate().unwrap();
    allow_terminal(&studio, &mut phone, &terminal);
    let enabled = |phone: &mut Phone| {
        phone.call(json!({"type": "terminal_status"})).unwrap()["enabled"] == true
    };
    assert!(enabled(&mut phone));
    let trigger = |table: &str| {
        let sql = format!(
            "CREATE TRIGGER no BEFORE DELETE ON {table} BEGIN SELECT RAISE(ABORT, 'no'); END"
        );
        store(&studio).execute_batch(&sql).unwrap();
    };
    let mend = || store(&studio).execute_batch("DROP TRIGGER no").unwrap();
    trigger("control_keys");
    assert!(forget(&studio, &phone.id()).is_err());
    assert_eq!(phone.status().standing, ControlStanding::NoKey);
    assert!(enabled(&mut phone), "Terminal works as before");
    let send = send("m1", &studio.coordinator);
    phone.line.call(send).unwrap();
    mend();
    forget(&studio, &phone.id()).unwrap();
    phone.enrol(&studio);

    trigger("terminal_keys");
    let disable = json!({"type": "terminal_disable", "device_id": phone.id()});
    assert!(host(&studio, disable).is_err());
    assert!(!enabled(&mut phone));
    assert_eq!(
        phone.status().standing,
        ControlStanding::FaceId,
        "and the reverse"
    );
    make_code(&studio, &phone.id()).unwrap();
}

#[test]
fn remote_access_off_ends_setup() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    phone.request(&studio);
    host(
        &studio,
        json!({"type": "set_remote_access", "enabled": false}),
    )
    .unwrap();
    assert_eq!(recorded(&studio, ControlChangeKind::Withdrawn), 1);
    assert!(device(&studio, &phone.id()).setup.is_none());
}

// Notes.

#[test]
fn each_change_raises_its_note_once_and_only_the_host_dismisses_it() {
    use ControlChangeKind::{Exempted, KeyAllowed, RequiredOff, SwitchLost};
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    assert_eq!(
        (noted(&studio, KeyAllowed), recorded(&studio, KeyAllowed)),
        (1, 1)
    );
    phone.face = KeyPair::generate().unwrap();
    phone.enrol(&studio);
    assert_eq!(
        (noted(&studio, KeyAllowed), recorded(&studio, KeyAllowed)),
        (1, 2)
    );
    for _ in 0..2 {
        exempt(&studio, &phone.id(), true).unwrap();
        assert_eq!(
            (noted(&studio, Exempted), recorded(&studio, Exempted)),
            (1, 1)
        );
    }
    exempt(&studio, &phone.id(), false).unwrap();
    exempt(&studio, &phone.id(), true).unwrap();
    assert_eq!(
        (noted(&studio, Exempted), recorded(&studio, Exempted)),
        (1, 2)
    );
    for kind in [RequiredOff, SwitchLost] {
        assert_eq!((noted(&studio, kind), recorded(&studio, kind)), (0, 0));
    }
    let listed = notes(&studio);
    let mut ids: Vec<_> = listed.iter().map(|note| note.id.as_str()).collect();
    ids.sort();
    let id = phone.id();
    assert_eq!(ids, [format!("exempted:{id}"), format!("key_allowed:{id}")]);
    for note in &listed {
        assert_eq!(
            (note.device_name.as_str(), note.short_id.as_str()),
            ("iPhone", &id[..8])
        );
        assert_eq!(note.more, None);
    }
    // No device dismisses one, at either level.
    let dismiss = json!({"type": "control_dismiss_note", "note_id": ids[0]});
    assert_eq!(phone.call(dismiss.clone()).unwrap_err(), ONLY_THE_HOST);
    level(&studio, &id, "view_only").unwrap();
    phone.reconnect(&studio);
    assert_eq!(phone.call(dismiss.clone()).unwrap_err(), ONLY_THE_HOST);
    remove(&studio, &id).unwrap();
    assert_eq!(notes(&studio).len(), 2, "they outlive the device");
    host(&studio, dismiss).unwrap();
    assert_eq!(notes(&studio).len(), 1);
}

#[test]
fn a_note_the_store_refuses_undoes_nothing_and_comes_once_it_takes_it() {
    let no = |table| {
        format!(
            "CREATE TRIGGER no_{table} BEFORE INSERT ON {table}
             BEGIN SELECT RAISE(ABORT, 'no'); END;"
        )
    };
    let triggers = no("control_notes") + &no("control_changes");
    for (damage, mend) in [
        (
            triggers.as_str(),
            "DROP TRIGGER no_control_notes; DROP TRIGGER no_control_changes",
        ),
        (
            "ALTER TABLE control_notes RENAME COLUMN kind TO other",
            "ALTER TABLE control_notes RENAME COLUMN other TO kind",
        ),
        (
            "ALTER TABLE control_changes RENAME COLUMN kind TO other",
            "ALTER TABLE control_changes RENAME COLUMN other TO kind",
        ),
    ] {
        let studio = studio();
        let mut phone = Phone::pair(&studio, "iPhone");
        store(&studio).execute_batch(damage).unwrap();
        phone.enrol(&studio);
        exempt(&studio, &phone.id(), true).unwrap();
        let status = phone.status();
        let stands = ControlStanding::NotRequired;
        assert_eq!(status.standing, stands, "{damage}: the change stands");
        assert_eq!(status.key_id, Some(phone.face.id()), "{damage}");
        let told = (
            count(&studio, "control_notes"),
            count(&studio, "control_changes"),
        );
        assert_eq!(told, (0, 0), "{damage}: all of it, or none");
        store(&studio).execute_batch(mend).unwrap();
        until_within(Duration::from_secs(20), "the notes", || {
            notes(&studio).len() == 2
        });
        assert_eq!(history(&studio).len(), 2, "{damage}");
    }
}

/// A lock keeps the change itself from being made, so its note is tried under one that comes
/// after it: a trigger that only fails what the note writes holds it back till then.
#[test]
fn a_note_that_meets_a_locked_store_comes_once_the_lock_is_gone() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let locked = store(&studio);
    locked
        .execute_batch(
            "CREATE TRIGGER no BEFORE INSERT ON control_changes
             BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();
    phone.enrol(&studio);
    // The lock is taken before the trigger goes, so the note never has a moment to be written.
    locked
        .execute_batch("BEGIN IMMEDIATE; DROP TRIGGER no")
        .unwrap();
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(noted(&studio, ControlChangeKind::KeyAllowed), 0);
    assert_eq!(phone.status().standing, ControlStanding::FaceId);
    locked.execute_batch("COMMIT").unwrap();
    until_within(Duration::from_secs(20), "the note", || {
        noted(&studio, ControlChangeKind::KeyAllowed) == 1
    });
    assert_eq!(recorded(&studio, ControlChangeKind::KeyAllowed), 1);
}

#[test]
fn a_note_is_in_the_snapshot_of_a_client_that_knows_it_alone_and_of_no_script() {
    let studio = studio();
    let phone = Phone::enrolled(&studio, "iPhone");
    let _listener = listen(&studio);
    let snapshot = || json!({"type": "snapshot"});
    for (capabilities, has) in [
        (&[][..], false),
        (&["terminal"][..], false),
        (&["control-check"][..], true),
        (&["terminal", "control-check"][..], true),
    ] {
        for credential in [None, Some("secret")] {
            let mut local = Local::connect(&studio, credential, capabilities);
            let read = local.call(snapshot()).unwrap();
            assert_eq!(has_control_note(&read), has, "{capabilities:?}");
        }
        let mut line = studio.connect_listing(&phone.device, capabilities).unwrap();
        let read = line.call(command(snapshot())).unwrap();
        assert_eq!(has_control_note(&read), has, "{capabilities:?}");
    }
    // What a script's snapshot goes through, which the program that answers scripts calls.
    let mut scripts = host(&studio, snapshot()).unwrap();
    assert!(has_control_note(&scripts));
    socket::leave_out_what_scripts_may_not_know(&mut scripts);
    assert!(!has_control_note(&scripts));
    let program = include_str!("../src/main.rs");
    assert!(program.contains("leave_out_what_scripts_may_not_know(value)"));
}

#[test]
fn the_macs_own_client_is_sent_the_notes_and_reads_them() {
    struct Running(PathBuf);
    impl Launch for Running {
        fn endpoint(&mut self, _: &std::sync::atomic::AtomicBool) -> std::io::Result<Endpoint> {
            let path = socket::socket_path(&self.0).map_err(std::io::Error::other)?;
            Ok(Endpoint {
                socket: path,
                credential: Some("secret".into()),
            })
        }
    }
    let studio = studio();
    let phone = Phone::enrolled(&studio, "iPhone");
    let _listener = listen(&studio);
    let launch = Box::new(Running(studio.data.path().into()));
    let client = workspace_core::Client {
        name: "Wiffletree".into(),
        kind: "desktop".into(),
    };
    let client = HostClient::connect(launch, client, Box::new(|_| {})).unwrap();
    let reply = client.request(Command::Snapshot).unwrap();
    let snapshot = reply.recv_blocking().unwrap().unwrap();
    let snapshot: Snapshot = serde_json::from_value(snapshot).unwrap();
    let id = format!("key_allowed:{}", phone.id());
    let has = |note: &WorkspaceNote| matches!(note, WorkspaceNote::Control(it) if it.id == id);
    assert!(snapshot.workspace_notes.iter().any(has));
}

// The switch's row beside what is given and taken.

/// A table as the store has it: how it was made, and every value with its type.
fn dump(studio: &Studio, table: &str) -> String {
    dump_of(&store(studio), table)
}
fn dump_of(store: &Store, table: &str) -> String {
    let made = "SELECT type || ' ' || sql FROM sqlite_schema WHERE name = ?1";
    let made: Option<String> = (store.query_row(made, [table], |row| row.get(0)))
        .optional()
        .unwrap();
    format!("{made:?} {}", rows_in(store, table))
}
/// The values alone, with their types, however the table is made by now.
fn rows_of(studio: &Studio, table: &str) -> String {
    rows_in(&store(studio), table)
}
fn rows_in(store: &Store, table: &str) -> String {
    let sql = format!("SELECT * FROM {table}");
    let rows = store.prepare(&sql).and_then(|mut statement| {
        let columns = statement.column_count();
        let rows = statement.query_map([], |row| {
            (0..columns)
                .map(|at| row.get_ref(at).map(|value| format!("{value:?}")))
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    });
    format!("{rows:?}")
}
/// The one row, if there is one, with the tag that is stored.
type SwitchRow = (i64, String, Vec<u8>, Vec<u8>, Vec<u8>);
fn switch_row(studio: &Studio) -> Option<SwitchRow> {
    let sql = "SELECT id, state, number, change, tag FROM control_switch";
    let store = store(studio);
    let row = store.query_row(sql, [], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
        ))
    });
    row.optional().unwrap()
}
fn assert_sealed_not_required(studio: &Studio, what: &str) {
    let (id, state, number, change, tag) = switch_row(studio).expect(what);
    assert_eq!((id, state.as_str()), (1, "not_required"), "{what}");
    assert_eq!(number, 1_u64.to_be_bytes(), "{what}");
    assert_eq!(change.len(), 16, "{what}");
    let fields: [&[u8]; 4] = [b"switch", b"not_required", &number, &change];
    assert_eq!(tag, studio.key.tag(LABEL, &fields), "{what}");
    assert_eq!(count(studio, "control_switch"), 1, "{what}");
    let types = "SELECT typeof(id) || typeof(state) || typeof(number) || typeof(change)
                 || typeof(tag) FROM control_switch";
    let types: String = store(studio)
        .query_row(types, [], |row| row.get(0))
        .unwrap();
    assert_eq!(types, "integertextblobblobblob", "{what}");
}

/// Gives the phone the key or the exemption.
fn give(studio: &Studio, phone: &mut Phone, what: &str) -> Result<Value, String> {
    match what {
        "Allow" => {
            phone.face = KeyPair::generate().unwrap();
            phone.request(studio);
            studio.pass(SETTLE);
            allow(studio, &phone.id(), &phone.face.id())
        }
        _ => exempt(studio, &phone.id(), true),
    }
}
fn given(studio: &Studio) -> (i64, i64) {
    (
        count(studio, "control_keys"),
        count(studio, "control_exempt"),
    )
}

#[test]
fn the_first_allow_or_exemption_writes_the_sealed_row_and_no_later_one_does() {
    let mut changes = vec![];
    for what in ["Allow", "exemption"] {
        let studio = studio();
        let mut phone = Phone::pair(&studio, "iPhone");
        assert_eq!(switch_row(&studio), None, "pairing writes none");
        setup_code(&studio, &phone.id());
        assert_eq!(switch_row(&studio), None, "nor does a code");
        give(&studio, &mut phone, what).unwrap();
        assert_sealed_not_required(&studio, what);
        changes.push(switch_row(&studio).unwrap().3);
        let first = dump(&studio, "control_switch");
        for later in ["Allow", "exemption", "Allow"] {
            give(&studio, &mut phone, later).unwrap();
            assert_eq!(
                dump(&studio, "control_switch"),
                first,
                "{what}, then {later}"
            );
        }
    }
    assert_ne!(changes[0], changes[1], "a new change id each time");
}

#[test]
fn neither_the_row_nor_what_comes_with_it_is_written_if_either_fails() {
    for (what, table) in [("Allow", "control_keys"), ("exemption", "control_exempt")] {
        let trigger = |table: &str| {
            format!(
                "CREATE TRIGGER no BEFORE INSERT ON {table}
                 BEGIN SELECT RAISE(ABORT, 'no'); END"
            )
        };
        for damage in [
            trigger("control_switch"),
            trigger(table),
            failing_commit("control_switch"),
            failing_commit(table),
            "BEGIN IMMEDIATE".into(),
        ] {
            let case = format!("{what}, {damage}");
            let studio = studio();
            let mut phone = Phone::pair(&studio, "iPhone");
            phone.request(&studio);
            studio.pass(SETTLE);
            let damaged = store(&studio);
            damaged.execute_batch(&damage).unwrap();
            let answer = match what {
                "Allow" => allow(&studio, &phone.id(), &phone.face.id()),
                _ => exempt(&studio, &phone.id(), true),
            };
            assert!(answer.is_err(), "{case}");
            let _ = damaged.execute_batch("ROLLBACK");
            assert_eq!(
                (given(&studio), switch_row(&studio)),
                ((0, 0), None),
                "{case}"
            );
            assert_eq!(phone.status().standing, ControlStanding::NoKey, "{case}");
            damaged.execute_batch("DROP TRIGGER IF EXISTS no").unwrap();
            assert_eq!(notes(&studio), [], "{case}");
            give(&studio, &mut phone, what).unwrap();
            assert_sealed_not_required(&studio, &case);
        }
    }
}

#[test]
fn the_row_is_written_whatever_is_beside_it_and_only_with_what_is_given() {
    /// What is there, and which of the two works beside it.
    type Case = (&'static str, fn(&Studio, &Phone), bool, bool);
    let cases: [Case; 8] = [
        (
            "a tagged key",
            |studio, other| {
                let key = other.face.public_key();
                let tag = other.key_tag(&studio.key, &key);
                plant_key(studio, &other.id(), &key, Some(&tag), None);
            },
            true,
            true,
        ),
        (
            "a tagged exemption",
            |studio, other| {
                plant_exemption(studio, &other.id(), Some(&other.exempt_tag(&studio.key)));
            },
            true,
            true,
        ),
        (
            "1,001 planted keys",
            |studio, _| plant_many(studio, "control_keys", 1001),
            true,
            true,
        ),
        (
            "1,001 planted exemptions",
            |studio, _| {
                plant_many(studio, "control_exempt", 1001);
            },
            true,
            true,
        ),
        (
            "another device's row unreadable",
            |studio, other| {
                let id = other.id();
                tamper(
                    studio,
                    &format!("UPDATE devices SET name = x'ff' WHERE id = '{id}'"),
                );
            },
            true,
            true,
        ),
        (
            "the keys unreadable",
            |studio, _| {
                tamper(
                    studio,
                    "ALTER TABLE control_keys RENAME COLUMN tag TO other",
                );
            },
            false,
            true,
        ),
        (
            "the exemptions unreadable",
            |studio, _| {
                tamper(
                    studio,
                    "ALTER TABLE control_exempt RENAME COLUMN tag TO other",
                );
            },
            true,
            false,
        ),
        (
            "the devices unreadable",
            |studio, _| {
                tamper(studio, "ALTER TABLE devices RENAME COLUMN level TO other");
            },
            false,
            false,
        ),
    ];
    for (name, damage, allows, exempts) in cases {
        for (what, works) in [("Allow", allows), ("exemption", exempts)] {
            let case = format!("{what} with {name}");
            let studio = studio();
            let other = Phone::pair(&studio, "iPad");
            let mut phone = Phone::pair(&studio, "iPhone");
            if what == "Allow" {
                phone.request(&studio);
                studio.pass(SETTLE);
            }
            damage(&studio, &other);
            let tables = ["control_keys", "control_exempt", "control_switch"];
            let before = tables.map(|table| dump(&studio, table));
            let answer = match what {
                "Allow" => allow(&studio, &phone.id(), &phone.face.id()),
                _ => exempt(&studio, &phone.id(), true),
            };
            assert_eq!(answer.is_ok(), works, "{case}: {answer:?}");
            if works {
                // In the state held, which what was planted since does not change.
                assert_sealed_not_required(&studio, &case);
            } else {
                assert_eq!(switch_row(&studio), None, "{case}");
                assert_eq!(tables.map(|table| dump(&studio, table)), before, "{case}");
            }
        }
    }
}

#[test]
fn the_devices_own_row_unreadable_gives_nothing() {
    for what in ["Allow", "exemption"] {
        let studio = studio();
        let mut phone = Phone::pair(&studio, "iPhone");
        phone.request(&studio);
        studio.pass(SETTLE);
        tamper(&studio, "UPDATE devices SET public_key = 'text'");
        let answer = match what {
            "Allow" => allow(&studio, &phone.id(), &phone.face.id()),
            _ => exempt(&studio, &phone.id(), true),
        };
        assert!(answer.is_err(), "{what}");
        assert_eq!(
            (given(&studio), switch_row(&studio)),
            ((0, 0), None),
            "{what}"
        );
    }
}

#[test]
fn an_untagged_row_is_not_something_allowed() {
    for what in ["Allow", "exemption"] {
        let studio = studio();
        let other = Phone::pair(&studio, "iPad");
        let mut phone = Phone::pair(&studio, "iPhone");
        plant_key(&studio, &other.id(), b"planted", None, None);
        plant_exemption(&studio, &other.id(), Some(b"planted"));
        give(&studio, &mut phone, what).unwrap();
        assert_sealed_not_required(&studio, what);
    }
}

/// What is there in place of the row, each by name.
fn rows() -> Vec<(&'static str, String)> {
    let columns = "id INTEGER PRIMARY KEY, state TEXT NOT NULL, number BLOB NOT NULL,
                   change BLOB NOT NULL, tag BLOB NOT NULL";
    let one = |state: &str, number: &str, change: &str, tag: &str| {
        format!("INSERT INTO control_switch VALUES (1, {state}, {number}, {change}, {tag});")
    };
    let (number, change) = ("x'0000000000000007'", "x'000102030405060708090a0b0c0d0e0f'");
    let tag = format!("x'{}'", "ab".repeat(32));
    let remade = |columns: &str| {
        format!("DROP TABLE control_switch; CREATE TABLE control_switch ({columns});")
    };
    vec![
        ("untagged", one("'required'", number, change, "x''")),
        ("damaged", one("'requ'", "x'07'", "x'00'", &tag)),
        ("of other types", one("x'00'", "7", "'change'", "1.5")),
        (
            "two rows",
            one("'required'", number, change, &tag)
                + "INSERT INTO control_switch VALUES (2, 'not_required', x'00', x'00', x'00');",
        ),
        (
            "other columns",
            remade("id, state, number, change, tag, more")
                + "INSERT INTO control_switch VALUES (1, 2, 3, 4, 5, 6);",
        ),
        ("other columns and no row", remade("id, other")),
        (
            "columns it cannot read",
            remade("id, state, number, change")
                + "INSERT INTO control_switch VALUES (1, 'no json', 3, 4);
                   ALTER TABLE control_switch ADD COLUMN tag AS (json(state));",
        ),
        (
            "a view",
            "DROP TABLE control_switch; CREATE VIEW control_switch AS
            SELECT 1 AS id, 'required' AS state, x'00' AS number, x'00' AS change, x'00' AS tag;"
                .into(),
        ),
        (
            "a view of none",
            "DROP TABLE control_switch; CREATE VIEW control_switch AS
            SELECT 1 AS id, 'required' AS state, x'00' AS number, x'00' AS change, x'00' AS tag
            WHERE 0;"
                .into(),
        ),
        (
            "a view it cannot read",
            "DROP TABLE control_switch;
            CREATE VIEW control_switch AS SELECT * FROM no_such_table;"
                .into(),
        ),
        (
            "a trigger and no row",
            format!(
                "{} CREATE TRIGGER kept BEFORE DELETE ON control_switch
            BEGIN SELECT RAISE(ABORT, 'no'); END; {}",
                remade(columns),
                one("'required'", number, change, &tag)
            ),
        ),
    ]
}
fn good_row(studio: &Studio, state: &str) -> String {
    let (number, change) = (9_u64.to_be_bytes(), [9; 16]);
    let fields: [&[u8]; 4] = [b"switch", state.as_bytes(), &number, &change];
    let tag = hex(&studio.key.tag(LABEL, &fields));
    format!(
        "INSERT INTO control_switch VALUES (1, '{state}', x'{}', x'{}', x'{tag}');",
        hex(&number),
        hex(&change)
    )
}

#[test]
fn a_row_that_is_there_is_left_byte_for_byte_and_nothing_is_read_from_it_while_the_host_runs() {
    let mut cases: Vec<(&str, Option<String>)> = rows()
        .into_iter()
        .map(|(name, sql)| (name, Some(sql)))
        .collect();
    cases.extend([("good, required", None), ("good, not required", None)]);
    for (name, sql) in cases {
        let studio = studio();
        let version = |studio: &Studio| -> i64 {
            (store(studio).query_row("PRAGMA user_version", [], |row| row.get(0))).unwrap()
        };
        let made = version(&studio);
        let sql = sql.unwrap_or_else(|| match name {
            "good, required" => good_row(&studio, "required"),
            _ => good_row(&studio, "not_required"),
        });
        tamper(&studio, &sql);
        let before = dump(&studio, "control_switch");
        let same = |studio: &Studio, what: &str| {
            assert_eq!(dump(studio, "control_switch"), before, "{name}: {what}");
        };
        let mut phone = Phone::pair(&studio, "iPhone");
        let mut other = Phone::pair(&studio, "iPad");
        DEVICES.with(|devices| devices.borrow_mut().push(other.device.clone()));
        give(&studio, &mut phone, "Allow").unwrap();
        same(&studio, "Allow");
        give(&studio, &mut phone, "Allow").unwrap();
        same(&studio, "a replacement");
        make_code(&studio, &phone.id()).unwrap();
        same(&studio, "a code");
        forget(&studio, &phone.id()).unwrap();
        same(&studio, "Forget");
        give(&studio, &mut phone, "exemption").unwrap();
        same(&studio, "an exemption");
        exempt(&studio, &phone.id(), false).unwrap();
        same(&studio, "the exemption's end");
        give(&studio, &mut other, "Allow").unwrap();
        give(&studio, &mut other, "exemption").unwrap();
        level(&studio, &other.id(), "view_only").unwrap();
        same(&studio, "View only");
        level(&studio, &other.id(), "control").unwrap();
        same(&studio, "Control set");
        other.reconnect(&studio);
        give(&studio, &mut other, "Allow").unwrap();
        pair_again(&studio, &other.id()).unwrap();
        same(&studio, "paired again");
        other.reconnect(&studio);
        give(&studio, &mut other, "Allow").unwrap();
        give(&studio, &mut other, "exemption").unwrap();
        plant_key(&studio, &phone.id(), b"planted", None, None);
        let planted = access(&studio).not_allowed[0].id.clone();
        let take = json!({"type": "control_remove_not_allowed", "id": planted});
        host(&studio, take).unwrap();
        same(&studio, "removing what is not allowed");
        let off = json!({"type": "control_set_required", "required": false});
        host(&studio, off).unwrap();
        same(&studio, "off when it is off already");
        // The cascade alone, where the key's own delete is refused.
        let trigger = "CREATE TRIGGER first BEFORE DELETE ON control_keys
                       WHEN (SELECT count(*) FROM devices WHERE id = OLD.device_id) > 0
                       BEGIN SELECT RAISE(ABORT, 'no'); END";
        store(&studio).execute_batch(trigger).unwrap();
        remove(&studio, &other.id()).unwrap();
        assert_eq!(given(&studio), (0, 0), "{name}");
        same(&studio, "Remove");
        store(&studio).execute_batch("DROP TRIGGER first").unwrap();

        // Nothing is asked of it: no device is refused, lowered, closed or told of.
        assert!(
            !phone.status().required && !access(&studio).required,
            "{name}"
        );
        phone.line.call(send("m", &studio.coordinator)).unwrap();
        assert_eq!(studio.devices()[0].level, AccessLevel::Control, "{name}");
        for kind in [
            ControlChangeKind::RequiredOff,
            ControlChangeKind::SwitchLost,
        ] {
            assert_eq!(
                (noted(&studio, kind), recorded(&studio, kind)),
                (0, 0),
                "{name}"
            );
        }
        give(&studio, &mut phone, "Allow").unwrap();
        let code = make_code(&studio, &phone.id()).unwrap();
        let studio = restarted(studio, true);
        assert_eq!(version(&studio), made, "{name}");
        phone.reconnect(&studio);
        // The next start reads it.
        let required = phone.status().required;
        assert_eq!(required, name != "good, not required", "{name}");
        same(&studio, "a stop and start");
        let (data, key) = stopped(studio);
        let opened = Host::open(data.path()).unwrap();
        let new = KeyPair::generate().unwrap();
        recover(&opened, &key, &phone.id(), &code, &new).unwrap();
        let store = Store::open(data.path().join("workspace.sqlite3")).unwrap();
        assert_eq!(
            dump_of(&store, "control_switch"),
            before,
            "{name}: a recovery"
        );
    }
}

#[test]
fn a_host_key_made_anew_leaves_the_row_sealed_with_the_old_one_so_it_is_on_until_turned_off() {
    let studio = studio();
    let mut phone = Phone::enrolled(&studio, "iPhone");
    let before = dump(&studio, "control_switch");
    let studio = restarted_as(studio, KeyPair::generate().unwrap(), true);
    studio.pair(&phone.device, "iPhone");
    phone.reconnect(&studio);
    assert_eq!(phone.status().standing, ControlStanding::NoKey);
    phone.enrol(&studio);
    assert_eq!(phone.status().standing, ControlStanding::FaceId);
    assert_eq!(dump(&studio, "control_switch"), before);
    assert!(phone.status().required);
    let not_sealed = Some(ControlSwitchProblem::NotSealed);
    assert_eq!(access(&studio).switch_problem, not_sealed);
    let off = json!({"type": "control_set_required", "required": false});
    host(&studio, off).unwrap();
    assert!(!phone.status().required);
    let studio = restarted(studio, true);
    assert!(!access(&studio).required);
    assert_eq!(access(&studio).switch_problem, None);
}

#[test]
fn a_store_from_before_gains_empty_tables_and_keeps_its_version() {
    let studio = studio();
    let phone = Phone::pair(&studio, "iPhone");
    let version: i64 = (store(&studio))
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    tamper(
        &studio,
        "DROP TABLE control_keys; DROP TABLE control_exempt; DROP TABLE control_switch;
         DROP TABLE control_changes; DROP TABLE control_notes;",
    );
    let studio = restarted(studio, true);
    let after: i64 = (store(&studio))
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(after, version);
    assert_eq!((given(&studio), switch_row(&studio)), ((0, 0), None));
    assert_eq!(
        device(&studio, &phone.id()).standing,
        ControlStanding::NoKey
    );
    assert!(history(&studio).is_empty() && notes(&studio).is_empty());
}

// What it leaves behind.

#[test]
fn no_secret_proof_tag_or_code_is_in_any_event_snapshot_log_history_note_or_error() {
    let log = tempfile::NamedTempFile::new().unwrap();
    // The host's log is this process's standard error, which nextest gives each test alone.
    // SAFETY: both descriptors are open.
    let kept = unsafe { libc::dup(2) };
    unsafe { libc::dup2(std::os::fd::AsRawFd::as_raw_fd(log.as_file()), 2) };
    let studio = studio();
    let _listener = listen(&studio);
    let mut app = Local::connect(&studio, Some("secret"), &["terminal", "control-check"]);
    app.call(json!({"type": "subscribe", "after": null}))
        .unwrap();
    std::thread::spawn(|| eprintln!("a line of the host's log"))
        .join()
        .unwrap();
    let mut phone = Phone::pair(&studio, "iPhone");
    phone
        .call(json!({"type": "subscribe", "after": null}))
        .unwrap();
    let secret = phone.request(&studio);
    let key = phone.face.public_key();
    let message =
        face_id::setup_message(CONTROL_SETUP_LABEL, &key, &studio.key.id(), &phone.id()).unwrap();
    let proof = face_id::setup_proof(&secret, &message);
    studio.pass(SETTLE);
    allow(&studio, &phone.id(), &phone.face.id()).unwrap();
    let code = make_code(&studio, &phone.id()).unwrap();
    exempt(&studio, &phone.id(), true).unwrap();
    let (_, key_tag, code_tag) = key_row(studio.data.path(), &phone.id()).unwrap();
    let exempt_tag = phone.exempt_tag(&studio.key);
    let switch_tag = switch_row(&studio).unwrap().4;
    // Errors of every kind, with a secret where they could quote it.
    let shown = show_recovery_code(&code);
    for command in [
        json!({"type": "control_recover", "code": BASE64.encode(code), "public_key": ""}),
        json!({"type": "control_enroll", "public_key": "", "proof": BASE64.encode(&proof)}),
    ] {
        assert!(phone.call(command).is_err());
    }
    // What a check is made of is in the answers to who made it, and nowhere else. Those are the
    // only ones this connection is not asked about.
    let mut watched = studio.connect(&phone.device).unwrap();
    let subscribe = json!({"type": "subscribe", "after": null});
    watched.call(command(subscribe)).unwrap();
    let before = phone.line.received.len();
    let nonce = phone.call(json!({"type": "control_nonce"})).unwrap();
    let nonce = BASE64.decode(nonce["nonce"].as_str().unwrap()).unwrap();
    let signed = face_id::signed_message(
        CONTROL_SIGNATURE_LABEL,
        CONTROL_CHECK,
        &nonce,
        &studio.key.id(),
        &phone.id(),
        "",
    );
    let signature = phone.face.sign(&signed.unwrap());
    let checked = phone
        .call(
            json!({"type": "control_check", "nonce": BASE64.encode(&nonce),
                     "signature": BASE64.encode(&signature)}),
        )
        .unwrap();
    let token = checked["checked"]["resume_token"].as_str().unwrap();
    let token = BASE64.decode(token).unwrap();
    let resume = json!({"type": "control_resume", "resume_token": BASE64.encode(&token)});
    assert!(phone.call(resume).unwrap().get("checked").is_some());
    phone.line.received.truncate(before);
    for wrong in [
        json!({"type": "control_check", "nonce": BASE64.encode(&secret),
               "signature": BASE64.encode(&signature)}),
        json!({"type": "control_check", "nonce": BASE64.encode(&nonce),
               "signature": BASE64.encode(&signature)}),
        json!({"type": "control_resume", "resume_token": BASE64.encode(&secret)}),
    ] {
        let refused = phone.call(wrong).unwrap();
        assert_eq!(refused, json!({"face_id_needed": {}}));
    }
    watched.call(command(json!({"type": "snapshot"}))).unwrap();
    for required in [true, false] {
        let set = json!({"type": "control_set_required", "required": required});
        app.call(set).unwrap();
    }
    let switch_tags = [switch_tag, switch_row(&studio).unwrap().4];
    let garbled = json!({"version": 2, "id": "x", "command": {
        "type": "control_recover", "code": [shown], "public_key": 1}});
    phone.line.socket.send(&garbled).unwrap();
    let answer: Value = phone.line.socket.receive().unwrap();
    phone.line.received.push(answer.to_string());
    tamper(&studio, "UPDATE control_exempt SET tag = x'00'");
    store(&studio)
        .execute_batch(
            "CREATE TRIGGER no BEFORE DELETE ON control_keys
             BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();
    assert!(forget(&studio, &phone.id()).is_err());
    for command in [
        json!({"type": "snapshot"}),
        json!({"type": "control_access"}),
        json!({"type": "control_history"}),
    ] {
        app.call(command).unwrap();
    }
    phone.call(json!({"type": "control_status"})).unwrap();
    phone.call(json!({"type": "snapshot"})).unwrap();
    app.call(json!({"type": "ping"})).unwrap();
    let told = ["control_changes", "control_notes"].map(|table| dump(&studio, table));
    studio.service.shutdown();
    unsafe { libc::dup2(kept, 2) };

    let mut secrets = vec![shown.clone(), shown.replace('-', "")];
    for bytes in [
        &secret,
        &proof,
        &code.to_vec(),
        &key_tag,
        &code_tag.unwrap(),
        &exempt_tag,
        &switch_tags[0],
        &switch_tags[1],
        &nonce,
        &signature,
        &token,
    ] {
        secrets.extend([BASE64.encode(bytes), hex(bytes), format!("{bytes:?}")]);
    }
    let log = std::fs::read_to_string(log.path()).unwrap();
    assert!(
        log.contains("a line of the host's log"),
        "run it with nextest"
    );
    assert!(
        app.received.contains("\"event\""),
        "the app is told of changes"
    );
    let device = phone.line.received.join("\n");
    for (what, text) in [
        ("the log", &log),
        ("the app's connection", &app.received),
        ("the device's connection", &device),
        ("its other connection", &watched.received.join("\n")),
        ("the history", &told[0]),
        ("the notes", &told[1]),
    ] {
        for secret in &secrets {
            assert!(!text.contains(secret), "{what} holds {secret}");
        }
    }
}
