//! Terminals from a paired device: a host in this process, devices over the network on this Mac,
//! a plain shell in a scratch home folder, and a clock the test moves.
mod remote_support;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use remote_support::*;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};
use workspace_core::{face_id, pairing::KeyPair, remote_client, *};
use workspace_host::socket;

const MIB: usize = 1024 * 1024;
const WINDOW: usize = 256 * 1024;
const MINUTE: Duration = Duration::from_secs(60);
const MOMENT: Duration = Duration::from_millis(1);
/// How old a request must be to be allowed.
const SETTLE: Duration = Duration::from_secs(6);
const GONE: &str = "That terminal has ended";

/// A command as its JSON, so the tests use the wire's own names.
fn command(json: Value) -> Command {
    serde_json::from_value(json).unwrap()
}

/// A paired device with a Face ID key, and its connection.
struct Phone {
    device: KeyPair,
    face: KeyPair,
    line: Connection,
    /// How many of the received messages were looked at for terminal ones.
    seen: usize,
}
impl Phone {
    /// Paired, with nothing set up.
    fn pair(studio: &Studio, name: &str) -> Self {
        let device = KeyPair::generate().unwrap();
        studio.pair(&device, name);
        let line = studio.connect(&device).unwrap();
        Self {
            device,
            face: KeyPair::generate().unwrap(),
            line,
            seen: 0,
        }
    }
    /// Paired and allowed, from this Mac's own network.
    fn allowed(studio: &Studio, name: &str) -> Self {
        let mut phone = Self::pair(studio, name);
        network(studio, "127.0.0.1/32", true);
        phone.enrol(studio);
        phone
    }
    fn enrol(&mut self, studio: &Studio) {
        let secret = setup_code(studio, &self.device);
        let face = self.face.public_key();
        assert_eq!(self.offer(studio, &secret, &face), json!({"waiting": {}}));
        allow(studio, &self.device, &self.face.id()).unwrap();
    }
    /// Another connection of the same device.
    fn another(&self, studio: &Studio) -> Self {
        Self {
            device: self.device.clone(),
            face: self.face.clone(),
            line: studio.connect(&self.device).unwrap(),
            seen: 0,
        }
    }
    /// Drops the connection, waits until the host has noticed, and connects again.
    fn drop_line(&mut self, studio: &Studio, terminal: &str) {
        let fresh = studio.connect(&self.device).unwrap();
        self.line = fresh;
        self.seen = 0;
        until("the host to notice", || {
            let status = self.ok(json!({"type": "terminal_status"}));
            let sessions = status["sessions"].as_array().unwrap();
            (sessions.iter()).any(|s| s["terminal_id"] == terminal && s["attached"] == false)
        });
    }
    fn call(&mut self, json: Value) -> Result<Value, String> {
        self.line.call(command(json))
    }
    /// The answer to a request sent before. Each has a thread of its own, so one sent later may
    /// have been answered first.
    fn answer(&mut self, id: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let found = (self.line.received.iter())
                .map(|message| serde_json::from_str::<Value>(message).unwrap())
                .find(|message| message["id"] == id);
            if let Some(answer) = found {
                return answer;
            }
            assert!(Instant::now() < deadline, "{id} is answered");
            self.ok(json!({"type": "ping"}));
        }
    }
    fn ok(&mut self, json: Value) -> Value {
        let asked = json["type"].clone();
        self.call(json)
            .unwrap_or_else(|error| panic!("{asked}: {error}"))
    }
    fn offer(&mut self, studio: &Studio, secret: &[u8], key: &[u8]) -> Value {
        self.try_offer(studio, secret, key).unwrap()
    }
    /// Offers a key with the proof of the secret.
    fn try_offer(&mut self, studio: &Studio, secret: &[u8], key: &[u8]) -> Result<Value, String> {
        let message = face_id::setup_message(
            TERMINAL_SETUP_LABEL,
            key,
            &studio.key.id(),
            &self.device.id(),
        );
        let proof = face_id::setup_proof(secret, &message.unwrap());
        self.call(json!({
            "type": "terminal_enroll", "public_key": BASE64.encode(key),
            "proof": BASE64.encode(proof),
        }))
    }
    fn nonce(&mut self) -> Vec<u8> {
        let reply = self.ok(json!({"type": "terminal_nonce"}));
        BASE64.decode(reply["nonce"].as_str().unwrap()).unwrap()
    }
    fn signature(&self, studio: &Studio, action: &str, nonce: &[u8], terminal: &str) -> String {
        let message = face_id::signed_message(
            TERMINAL_SIGNATURE_LABEL,
            action,
            nonce,
            &studio.key.id(),
            &self.device.id(),
            terminal,
        );
        BASE64.encode(self.face.sign(&message.unwrap()))
    }
    fn open_with(&mut self, nonce: &[u8], signature: &str) -> Result<Value, String> {
        self.call(json!({
            "type": "terminal_open", "nonce": BASE64.encode(nonce), "signature": signature,
            "cols": 80, "rows": 24,
        }))
    }
    fn try_open(&mut self, studio: &Studio) -> Result<Value, String> {
        let nonce = self.nonce();
        let signature = self.signature(studio, "open", &nonce, "");
        self.open_with(&nonce, &signature)
    }
    /// Opens a terminal whose shell is ready, and returns its id and resume token.
    fn open(&mut self, studio: &Studio) -> (String, String) {
        let reply = self.try_open(studio).unwrap();
        let text = |field: &str| reply["opened"][field].as_str().unwrap().to_owned();
        (text("terminal_id"), text("resume_token"))
    }
    fn attach_signed(
        &mut self,
        studio: &Studio,
        terminal: &str,
        from: u64,
    ) -> Result<Value, String> {
        let nonce = self.nonce();
        let signature = self.signature(studio, "attach", &nonce, terminal);
        self.call(json!({
            "type": "terminal_attach", "terminal_id": terminal, "from": from, "cols": 80,
            "rows": 24, "nonce": BASE64.encode(nonce), "signature": signature,
        }))
    }
    fn attach(&mut self, terminal: &str, from: u64, token: &str) -> Result<Value, String> {
        self.call(json!({
            "type": "terminal_attach", "terminal_id": terminal, "from": from, "cols": 80,
            "rows": 24, "resume_token": token,
        }))
    }
    fn input(&mut self, terminal: &str, seq: u64, bytes: &[u8]) -> Result<Value, String> {
        self.call(json!({
            "type": "terminal_input", "terminal_id": terminal, "seq": seq,
            "bytes": BASE64.encode(bytes),
        }))
    }
    fn typed(&mut self, terminal: &str, seq: u64, text: &str) {
        let reply = self.input(terminal, seq, text.as_bytes()).unwrap();
        assert_eq!(reply, json!({"next_input": seq + 1, "full": false}));
    }
    fn ack(&mut self, terminal: &str, offset: u64) -> Result<Value, String> {
        self.call(json!({"type": "terminal_ack", "terminal_id": terminal, "offset": offset}))
    }
    /// The next message about a terminal, or `None` when none comes within the time.
    fn next_within(&mut self, time: Duration) -> Option<TerminalMessage> {
        let deadline = Instant::now() + time;
        loop {
            while self.seen < self.line.received.len() {
                self.seen += 1;
                let message = &self.line.received[self.seen - 1];
                if let Ok(message) = serde_json::from_str(message) {
                    return Some(message);
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            // Not set on a connection the host has shut down, which waits for nothing: what came
            // before is still read.
            self.line.set_read_timeout(Some(left));
            let message = self.line.socket.receive::<Value>();
            self.line.set_read_timeout(None);
            self.line.received.push(message.ok()?.to_string());
        }
    }
    fn next(&mut self) -> TerminalMessage {
        self.next_within(Duration::from_secs(20))
            .expect("the host to say something of a terminal")
    }
    /// Reads output from `at` on, gapless, until `done`.
    fn read(&mut self, at: u64, mut done: impl FnMut(&[u8]) -> bool) -> Vec<u8> {
        let mut read = vec![];
        while !done(&read) {
            let TerminalMessage::TerminalOutput { offset, bytes, .. } = self.next() else {
                panic!("it ended after {:?}", String::from_utf8_lossy(&read));
            };
            assert_eq!(offset, at + read.len() as u64, "output with no gap");
            let bytes = BASE64.decode(bytes).unwrap();
            assert!(bytes.len() <= TERMINAL_PIECE_BYTES);
            read.extend(bytes);
        }
        read
    }
    fn read_until(&mut self, at: u64, text: &str) -> Vec<u8> {
        self.read(at, |read| holds(read, text.as_bytes()))
    }
    /// Waits for the terminal to be closed, past any output.
    fn closed(&mut self, terminal: &str) -> (TerminalEndReason, Option<i32>) {
        loop {
            if let TerminalMessage::TerminalClosed {
                terminal_id,
                reason,
                exit_status,
            } = self.next()
            {
                assert_eq!(terminal_id, terminal);
                return (reason, exit_status);
            }
        }
    }
    /// Waits until the host has read `end` from the shell, printed after more than `printed`
    /// bytes, and leaves this connection attached.
    fn await_end(&mut self, terminal: &str, printed: usize, token: &str) {
        let from = printed as u64;
        until("the host to read that much", || {
            self.attach(terminal, from, token).is_ok()
        });
        self.seen = self.line.received.len();
        self.read_until(from, "end");
    }
    fn status(&mut self) -> TerminalStatus {
        serde_json::from_value(self.ok(json!({"type": "terminal_status"}))).unwrap()
    }
}

fn holds(bytes: &[u8], text: &[u8]) -> bool {
    bytes.windows(text.len()).any(|window| window == text)
}

fn network(studio: &Studio, network: &str, allowed: bool) {
    let set = json!({"type": "terminal_set_network", "network": network, "allowed": allowed});
    studio.host(command(set)).unwrap();
}

/// Shows a setup code for the device, and returns its secret.
fn setup_code(studio: &Studio, device: &KeyPair) -> Vec<u8> {
    let open = json!({"type": "terminal_enroll_open", "device_id": device.id()});
    let qr: TerminalQr = serde_json::from_value(studio.host(command(open)).unwrap()).unwrap();
    assert_eq!(qr.payload.device_id, device.id());
    assert_eq!(qr.payload.host_id, studio.key.id());
    let secret = BASE64.decode(qr.payload.terminal_secret).unwrap();
    assert_eq!(secret.len(), 16);
    secret
}

/// Allows a key once the request for it has settled.
fn allow(studio: &Studio, device: &KeyPair, key_id: &str) -> Result<Value, String> {
    studio.pass(SETTLE);
    allow_now(studio, device, key_id)
}

fn allow_now(studio: &Studio, device: &KeyPair, key_id: &str) -> Result<Value, String> {
    let allow = json!({"type": "terminal_allow", "device_id": device.id(), "key_id": key_id});
    studio.host(command(allow))
}

fn access(studio: &Studio) -> TerminalAccess {
    let access = studio.host(Command::TerminalAccess).unwrap();
    serde_json::from_value(access).unwrap()
}

fn history(studio: &Studio) -> TerminalHistory {
    let history = studio.host(Command::TerminalHistory).unwrap();
    serde_json::from_value(history).unwrap()
}

fn notes(studio: &Studio) -> Vec<TerminalNote> {
    let snapshot = studio.host(Command::Snapshot).unwrap();
    let snapshot: Snapshot = serde_json::from_value(snapshot).unwrap();
    (snapshot.workspace_notes.into_iter())
        .filter_map(|note| match note {
            WorkspaceNote::Terminal(note) => Some(note),
            _ => None,
        })
        .collect()
}

fn dismiss_notes(studio: &Studio) {
    for note in notes(studio) {
        let dismiss = json!({"type": "terminal_dismiss_note", "note_id": note.id});
        studio.host(command(dismiss)).unwrap();
    }
}

fn studio() -> Studio {
    let studio = Studio::start(0);
    studio.on();
    studio
}

fn face_id_needed() -> Result<Value, String> {
    Ok(json!({"face_id_needed": {}}))
}

/// Every terminal command a device gives, with fields that would do.
fn device_commands() -> Vec<Value> {
    vec![
        json!({"type": "terminal_status"}),
        json!({"type": "terminal_enroll", "public_key": "", "proof": ""}),
        json!({"type": "terminal_forget"}),
        json!({"type": "terminal_nonce"}),
        json!({"type": "terminal_open", "nonce": "", "signature": "", "cols": 80, "rows": 24}),
        json!({"type": "terminal_attach", "terminal_id": "t", "from": 0, "cols": 80, "rows": 24,
               "resume_token": ""}),
        json!({"type": "terminal_input", "terminal_id": "t", "seq": 1, "bytes": "YQ=="}),
        json!({"type": "terminal_resize", "terminal_id": "t", "cols": 80, "rows": 24}),
        json!({"type": "terminal_ack", "terminal_id": "t", "offset": 0}),
        json!({"type": "terminal_close", "terminal_id": "t"}),
        json!({"type": "terminal_devices"}),
        json!({"type": "terminal_turn_off", "device_id": "d", "terminal_id": null}),
    ]
}

fn admin_commands() -> Vec<Value> {
    vec![
        json!({"type": "terminal_access"}),
        json!({"type": "terminal_history"}),
        json!({"type": "terminal_enroll_open", "device_id": "d"}),
        json!({"type": "terminal_enroll_close", "device_id": "d"}),
        json!({"type": "terminal_allow", "device_id": "d", "key_id": "k"}),
        json!({"type": "terminal_decline", "device_id": "d", "key_id": "k"}),
        json!({"type": "terminal_disable", "device_id": "d"}),
        json!({"type": "terminal_stop", "terminal_id": "t"}),
        json!({"type": "terminal_set_network", "network": "10.0.0.0/8", "allowed": true}),
        json!({"type": "terminal_dismiss_note", "note_id": "n"}),
        json!({"type": "terminal_remove_not_allowed", "id": "key:1"}),
    ]
}

/// A client on the host's own socket.
struct Local {
    reader: BufReader<UnixStream>,
    asked: u64,
    received: String,
}
impl Local {
    fn connect(studio: &Studio, credential: Option<&str>, capabilities: &[&str]) -> Self {
        let stream = UnixStream::connect(socket::socket_path(studio.data.path()).unwrap()).unwrap();
        let mut local = Self {
            reader: BufReader::new(stream),
            asked: 0,
            received: String::new(),
        };
        let welcome = local.say(&json!({"hello": {
            "protocols": [2, 2], "app_version": "t", "client": {"name": "t", "kind": "script"},
            "capabilities": capabilities, "credential": credential,
        }}));
        let listed = &welcome["welcome"]["capabilities"];
        assert!(!listed.as_array().unwrap().contains(&json!("terminal")));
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
    /// The kinds of the events that come until none has for the time.
    fn events_within(&mut self, time: Duration) -> Vec<String> {
        self.reader.get_ref().set_read_timeout(Some(time)).unwrap();
        let mut kinds = vec![];
        let mut line = String::new();
        while self
            .reader
            .read_line(&mut line)
            .is_ok_and(|count| count > 0)
        {
            let message: Value = serde_json::from_str(&line).unwrap();
            if let Some(kind) = message["event"]["kind"].as_str() {
                kinds.push(kind.into());
            }
            self.received.push_str(&std::mem::take(&mut line));
        }
        self.reader.get_ref().set_read_timeout(None).unwrap();
        kinds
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

// Who may.

#[test]
fn the_hosts_own_socket_refuses_every_terminal_command_and_the_hosts_own_need_the_credential() {
    let studio = studio();
    let _listener = listen(&studio);
    for credential in [None, Some("secret")] {
        let mut local = Local::connect(&studio, credential, &["terminal"]);
        for command in device_commands() {
            assert_eq!(
                local.call(command.clone()).unwrap_err(),
                "A terminal can only be used from a paired device",
                "{command} with {credential:?}"
            );
        }
    }
    for command in device_commands() {
        let refused = studio.host(serde_json::from_value(command.clone()).unwrap());
        assert!(
            refused.unwrap_err().contains("paired device"),
            "{command} past the socket"
        );
    }
    let mut stranger = Local::connect(&studio, None, &["terminal"]);
    for command in admin_commands() {
        let refused = stranger.call(command.clone()).unwrap_err();
        assert!(
            refused.contains("credential is missing"),
            "{command}: {refused}"
        );
    }
    let mut app = Local::connect(&studio, Some("secret"), &[]);
    app.call(json!({"type": "terminal_access"})).unwrap();
    // What cannot be read as a command is not quoted back, as it may be what was typed.
    let garbled = json!({"type": "terminal_input", "terminal_id": "t", "seq": "hunter2"});
    let refused = app.call(garbled).unwrap_err();
    assert_eq!(refused, "Invalid terminal command");
}

#[test]
fn no_device_may_give_the_hosts_own_commands() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    for command in admin_commands() {
        assert_eq!(
            phone.call(command.clone()).unwrap_err(),
            "Only Studio Mac itself can change remote access",
            "{command}"
        );
    }
}

#[test]
fn no_agents_tool_reaches_a_terminal() {
    use workspace_host::mcp;
    let roles = [
        Role::ProjectOrchestrator,
        Role::Implementer,
        Role::Tester,
        Role::Reviewer,
    ];
    let lists = (roles.map(|role| mcp::tools_for(Some(role))).into_iter()).chain([
        mcp::tools_for(None),
        mcp::assistant_tools(),
        mcp::issue_thread_tools(),
        mcp::compile_tools(),
        mcp::job_run_tools(),
    ]);
    for tools in lists {
        for tool in tools.as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            assert!(!name.contains("terminal"), "{name}");
        }
    }
}

#[test]
fn a_view_only_device_is_refused_and_offered_nothing() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    assert!(phone.line.capabilities.contains(&"terminal".to_owned()));
    studio.level(&phone.device, AccessLevel::ViewOnly);
    phone.line = studio.connect(&phone.device).unwrap();
    assert!(!phone.line.capabilities.contains(&"terminal".to_owned()));
    for command in device_commands() {
        assert_eq!(
            phone.call(command.clone()).unwrap_err(),
            "View only: Studio Mac refuses changes from this device",
            "{command}"
        );
    }
    // Its Terminal stays off when it gets Control again.
    studio.level(&phone.device, AccessLevel::Control);
    phone.line = studio.connect(&phone.device).unwrap();
    assert!(!phone.status().enabled);
}

#[test]
fn a_host_without_terminals_offers_none_and_refuses_what_gives_access() {
    let studio = Studio::without_terminals();
    studio.on();
    let mut phone = Phone::pair(&studio, "iPhone");
    assert!(!phone.line.capabilities.contains(&"terminal".to_owned()));
    // What the store holds is neither read nor written for these: without its tables they are
    // refused in the same words.
    store(&studio)
        .execute_batch("DROP TABLE terminal_keys; DROP TABLE terminal_networks")
        .unwrap();
    let device_works = [
        "terminal_status",
        "terminal_forget",
        "terminal_close",
        "terminal_devices",
        "terminal_turn_off",
    ];
    let mut refused = 0;
    for json in device_commands() {
        let off = phone.call(json.clone()) == Err(TERMINALS_OFF.into());
        let works = device_works.contains(&json["type"].as_str().unwrap());
        assert_eq!(off, !works, "{json}");
        refused += usize::from(off);
    }
    let gives = [
        "terminal_enroll_open",
        "terminal_allow",
        "terminal_set_network",
    ];
    for json in admin_commands() {
        let off = studio.host(command(json.clone())) == Err(TERMINALS_OFF.into());
        let gives = gives.contains(&json["type"].as_str().unwrap());
        assert_eq!(off, gives, "{json}");
        refused += usize::from(off);
    }
    assert_eq!(refused, 10);
}

/// The release workflow runs it built as a release is.
#[test]
fn this_builds_host_offers_terminals_as_its_kind_of_build_does() {
    let (version, channel) = (
        option_env!("WIFFLETREE_VERSION"),
        option_env!("WIFFLETREE_CHANNEL"),
    );
    let local = version.is_none() && channel.is_none();
    let studio = Studio::as_built();
    studio.on();
    let phone = Phone::pair(&studio, "iPhone");
    let offered = phone.line.capabilities.contains(&"terminal".to_owned());
    assert_eq!(offered, local || TERMINALS_IN_RELEASES);
}

#[test]
fn a_device_not_set_up_or_turned_off_is_refused() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    network(&studio, "127.0.0.1/32", true);
    let refused_all = |phone: &mut Phone| {
        for command in device_commands().into_iter().skip(3).take(7) {
            assert_eq!(
                phone.call(command.clone()).unwrap_err(),
                "Terminal is off for this device. Allow it on Studio Mac",
                "{command}"
            );
        }
    };
    refused_all(&mut phone);
    phone.enrol(&studio);
    phone.nonce();
    let off = json!({"type": "terminal_disable", "device_id": phone.device.id()});
    studio.host(command(off)).unwrap();
    refused_all(&mut phone);
    // It may still ask how things are.
    let status = phone.status();
    assert!(!status.enabled && status.key_id.is_none() && status.network_allowed);
}

#[test]
fn terminals_work_only_from_allowed_networks() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    network(&studio, "10.0.0.0/8", true);
    network(&studio, "127.0.0.1/32", false);
    assert_eq!(
        phone.closed(&terminal),
        (TerminalEndReason::Revoked, None),
        "removing a network ends what is attached from it"
    );
    assert!(!phone.status().network_allowed);
    for command in device_commands().into_iter().skip(3).take(7) {
        assert_eq!(
            phone.call(command.clone()).unwrap_err(),
            "Connect to your VPN to use Terminal on Studio Mac",
            "{command}"
        );
    }
    // Cutting off works from any network.
    phone.ok(json!({"type": "terminal_devices"}));
    phone.ok(json!({"type": "terminal_forget"}));
    let everything =
        json!({"type": "terminal_set_network", "network": "0.0.0.0/0", "allowed": true});
    assert!(studio.host(command(everything)).is_err());
    assert_eq!(access(&studio).networks, ["10.0.0.0/8"]);
}

#[test]
fn a_program_on_the_mac_is_not_on_the_network_of_its_address() {
    let studio = studio();
    let phone = Phone::pair(&studio, "iPhone");
    // The address this machine would send from; nothing is sent.
    let route = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    let own = (route.connect("192.0.2.1:9")).and_then(|()| route.local_addr());
    let Ok(std::net::IpAddr::V4(own)) = own.map(|address| address.ip()) else {
        eprintln!("Skipped: this machine has no network");
        return;
    };
    let allowed = format!("{own}/32");
    let set = json!({"type": "terminal_set_network", "network": allowed, "allowed": true});
    if studio.host(command(set)).is_err() {
        eprintln!("Skipped: this machine's own address is public");
        return;
    }
    let port = studio.state().port.unwrap();
    let address = format!("{own}:{port}");
    let key = studio.key.public_key();
    let socket = remote_client::connect(&address, &key, &phone.device).unwrap();
    let mut line = Connection::over(socket);
    let status = line.call(Command::TerminalStatus).unwrap();
    assert_eq!(status["network_allowed"], false);
    network(&studio, "127.0.0.1/32", true);
    let status = line.call(Command::TerminalStatus).unwrap();
    assert_eq!(status["network_allowed"], true, "it counts as loopback");
}

// Setting up.

#[test]
fn keys_and_networks_changed_are_recorded_and_noted() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    for _ in 0..2 {
        network(&studio, "127.0.0.1/32", true);
    }
    phone.enrol(&studio);
    network(&studio, "10.0.0.0/8", true);
    network(&studio, "10.0.0.0/8", false);
    network(&studio, "10.0.0.0/8", false);
    use TerminalChangeKind::*;
    let short = phone.device.id()[..8].to_owned();
    let changes = history(&studio).changes;
    let told: Vec<_> = (changes.iter().rev())
        .map(|c| (c.kind, c.network.as_deref(), c.device_name.as_deref()))
        .collect();
    let expected = [
        (NetworkAdded, Some("127.0.0.1/32"), None),
        (KeyAllowed, None, Some("iPhone")),
        (NetworkAdded, Some("10.0.0.0/8"), None),
        (NetworkRemoved, Some("10.0.0.0/8"), None),
    ];
    assert_eq!(told, expected, "each once, and only what changed");
    assert_eq!(changes[2].short_id.as_ref(), Some(&short));
    assert!(changes.iter().all(|c| c.by.is_none()), "by the host");
    let noted = |studio: &Studio| -> Vec<_> {
        let notes = notes(studio).into_iter();
        notes.map(|n| (n.kind, n.network, n.short_id)).collect()
    };
    let network_note = |network: &str| (NetworkAdded, Some(network.into()), String::new());
    let mut expected = [
        network_note("10.0.0.0/8"),
        network_note("127.0.0.1/32"),
        (KeyAllowed, None, short.clone()),
    ];
    let mut told = noted(&studio);
    let order = |note: &(_, Option<String>, String)| (note.1.clone(), note.2.clone());
    told.sort_by_key(order);
    expected.sort_by_key(order);
    assert_eq!(told, expected);

    dismiss_notes(&studio);
    // A live code alone is something to turn off.
    let mut mac = Phone::pair(&studio, "MacBook");
    phone.ok(json!({"type": "terminal_forget"}));
    let turn_off = json!({"type": "terminal_turn_off", "device_id": phone.device.id(),
                          "terminal_id": null});
    mac.ok(turn_off.clone());
    assert!(notes(&studio).is_empty(), "there was nothing left");
    let secret = setup_code(&studio, &phone.device);
    mac.ok(turn_off);
    let face = phone.face.public_key();
    assert!(phone.try_offer(&studio, &secret, &face).is_err());
    assert_eq!(history(&studio).changes[0].kind, TurnedOff);
    let [note] = &notes(&studio)[..] else {
        panic!("one note")
    };
    assert_eq!(note.kind, TurnedOff);
    assert_eq!(note.turned_off_by.as_deref(), Some("MacBook"));
    assert_eq!(note.by_short_id.as_deref(), Some(&mac.device.id()[..8]));
}

// What the store holds that the host did not allow.

/// The store, opened past the host as another program opens it.
fn store(studio: &Studio) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(studio.data.path().join("workspace.sqlite3")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db
}

fn plant_key(studio: &Studio, device: &str, key: &[u8], tag: Option<&[u8]>) {
    store(studio)
        .execute(
            "INSERT OR REPLACE INTO terminal_keys (device_id, public_key, tag) VALUES (?1, ?2, ?3)",
            rusqlite::params![device, key, tag],
        )
        .unwrap();
}

fn plant_network(studio: &Studio, network: &str, tag: Option<&[u8]>) {
    store(studio)
        .execute(
            "INSERT OR REPLACE INTO terminal_networks (network, tag) VALUES (?1, ?2)",
            rusqlite::params![network, tag],
        )
        .unwrap();
}

/// The tag a host with `host` as its key makes.
fn tag(host: &KeyPair, fields: &[&[u8]]) -> Vec<u8> {
    host.tag("wiffletree-terminal-store-v1", fields)
}

fn not_allowed_records(studio: &Studio) -> (usize, usize) {
    let changes = history(studio).changes.into_iter();
    let notes = notes(studio).into_iter();
    (
        notes
            .filter(|note| note.kind == TerminalChangeKind::NotAllowed)
            .count(),
        changes
            .filter(|change| change.kind == TerminalChangeKind::NotAllowed)
            .count(),
    )
}

fn remove_not_allowed(studio: &Studio, id: &str) -> Result<Value, String> {
    let remove = json!({"type": "terminal_remove_not_allowed", "id": id});
    studio.host(command(remove))
}

#[test]
fn a_key_put_in_the_store_is_refused_listed_noted_once_and_removable() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    let nonce = phone.nonce();
    let signature = phone.signature(&studio, TERMINAL_OPEN, &nonce, "");
    let key = phone.face.public_key();
    plant_key(&studio, &phone.device.id(), &key, None);
    dismiss_notes(&studio);

    let off = "Terminal is off for this device. Allow it on Studio Mac";
    assert_eq!(phone.open_with(&nonce, &signature), Err(off.into()));
    assert_eq!(phone.attach(&terminal, 0, &token), Err(off.into()));
    assert_eq!(phone.input(&terminal, 1, b"x"), Err(off.into()));
    assert!(phone.call(json!({"type": "terminal_nonce"})).is_err());
    let status = phone.status();
    assert!(!status.enabled && status.key_id.is_none() && status.network_allowed);
    let devices = phone.ok(json!({"type": "terminal_devices"}));
    assert_eq!(devices["devices"][0]["enabled"], false);

    let listed = access(&studio);
    assert!(!listed.devices[0].enabled && listed.devices[0].key_id.is_none());
    let [found] = &listed.not_allowed[..] else {
        panic!("one, not {:?}", listed.not_allowed)
    };
    assert_eq!(found.device_id, Some(phone.device.id()));
    assert_eq!(found.short_id.as_deref(), Some(&phone.device.id()[..8]));
    assert_eq!(found.device_name.as_deref(), Some("iPhone"));
    assert_eq!(found.network, None);
    for _ in 0..3 {
        phone.status();
        access(&studio);
    }
    assert_eq!(not_allowed_records(&studio), (1, 1), "once");
    dismiss_notes(&studio);
    phone.status();
    assert_eq!(not_allowed_records(&studio), (0, 1), "dismissed for good");

    remove_not_allowed(&studio, &found.id).unwrap();
    assert!(access(&studio).not_allowed.is_empty());
    assert_eq!(
        history(&studio).changes[0].kind,
        TerminalChangeKind::NotAllowedRemoved
    );
    assert!(remove_not_allowed(&studio, &found.id).is_err());
    // What the host allows, even over it, is in force and cannot be removed this way.
    plant_key(&studio, &phone.device.id(), &key, None);
    phone.enrol(&studio);
    assert!(phone.status().enabled);
    let id: i64 = store(&studio)
        .query_row("SELECT rowid FROM terminal_keys", [], |row| row.get(0))
        .unwrap();
    assert!(remove_not_allowed(&studio, &format!("key:{id}")).is_err());
    assert!(phone.status().enabled);
}

#[test]
fn a_network_put_in_the_store_is_refused_listed_noted_once_and_removable() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    let nonce = phone.nonce();
    let signature = phone.signature(&studio, TERMINAL_OPEN, &nonce, "");
    plant_network(&studio, "127.0.0.1/32", None);
    dismiss_notes(&studio);

    let refused = "Connect to your VPN to use Terminal on Studio Mac";
    assert_eq!(phone.open_with(&nonce, &signature), Err(refused.into()));
    assert_eq!(phone.attach(&terminal, 0, &token), Err(refused.into()));
    let status = phone.status();
    assert!(status.enabled && !status.network_allowed);
    let listed = access(&studio);
    assert!(listed.networks.is_empty());
    let [found] = &listed.not_allowed[..] else {
        panic!("one, not {:?}", listed.not_allowed)
    };
    assert_eq!(found.network.as_deref(), Some("127.0.0.1/32"));
    assert!(found.device_id.is_none() && found.device_name.is_none());
    phone.status();
    assert_eq!(not_allowed_records(&studio), (1, 1), "once");
    remove_not_allowed(&studio, &found.id).unwrap();
    assert!(access(&studio).not_allowed.is_empty());

    plant_network(&studio, "127.0.0.1/32", None);
    network(&studio, "127.0.0.1/32", true);
    assert_eq!(access(&studio).networks, ["127.0.0.1/32"]);
    assert!(phone.status().network_allowed, "allowed over it");
    assert_eq!(
        history(&studio).changes[0].kind,
        TerminalChangeKind::NetworkAdded
    );
}

#[test]
fn a_tag_counts_only_for_its_own_device_key_kind_and_host() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let other = Phone::pair(&studio, "iPad");
    network(&studio, "127.0.0.1/32", true);
    let (id, paired) = (phone.device.id(), phone.device.public_key());
    let key = phone.face.public_key();
    let (other_id, other_paired) = (other.device.id(), other.device.public_key());
    let other_key = other.face.public_key();
    let stranger = KeyPair::generate().unwrap();
    let of = |host: &KeyPair, kind: &[u8], id: &str, paired: &[u8], key: &[u8]| {
        tag(host, &[kind, id.as_bytes(), paired, key])
    };
    let wrong = [
        (
            "device",
            of(&studio.key, b"key", &other_id, &other_paired, &key),
        ),
        (
            "device id",
            of(&studio.key, b"key", &other_id, &paired, &key),
        ),
        (
            "pairing key",
            of(&studio.key, b"key", &id, &other_paired, &key),
        ),
        ("key", of(&studio.key, b"key", &id, &paired, &other_key)),
        ("kind", of(&studio.key, b"network", &id, &paired, &key)),
        ("host", of(&stranger, b"key", &id, &paired, &key)),
        ("label", {
            let fields: [&[u8]; 4] = [b"key", id.as_bytes(), &paired, &key];
            studio.key.tag("wiffletree-terminal-store-v2", &fields)
        }),
        (
            "length",
            of(&studio.key, b"key", &id, &paired, &key)[..31].into(),
        ),
        ("nothing", vec![]),
    ];
    for (what, tag) in wrong {
        plant_key(&studio, &id, &key, Some(&tag));
        assert!(!phone.status().enabled, "another {what}");
        assert_eq!(access(&studio).not_allowed.len(), 1, "another {what}");
    }
    let right = of(&studio.key, b"key", &id, &paired, &key);
    plant_key(&studio, &id, &key, Some(&right));
    assert!(phone.status().enabled, "its own tag counts");
    phone.open(&studio);
    // A row's tag follows the device's pairing key, which something may have changed.
    let set = "UPDATE devices SET public_key = ?2 WHERE id = ?1";
    let set = |key: &[u8]| store(&studio).execute(set, rusqlite::params![id, key]);
    set(&other_paired).unwrap();
    assert_eq!(access(&studio).not_allowed.len(), 1);
    set(&paired).unwrap();

    let of = |host: &KeyPair, kind: &[u8], network: &str| tag(host, &[kind, network.as_bytes()]);
    for (what, tag) in [
        ("network", of(&studio.key, b"network", "10.0.0.0/8")),
        ("kind", of(&studio.key, b"key", "127.0.0.1/32")),
        ("host", of(&stranger, b"network", "127.0.0.1/32")),
    ] {
        plant_network(&studio, "127.0.0.1/32", Some(&tag));
        assert!(!phone.status().network_allowed, "another {what}");
    }
    let right = of(&studio.key, b"network", "127.0.0.1/32");
    plant_network(&studio, "127.0.0.1/32", Some(&right));
    assert!(phone.status().network_allowed);
}

#[test]
fn a_copy_of_an_allowed_row_does_not_outlast_turning_it_off() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    // The same bytes of another type, and the same network written another way.
    let copy = "PRAGMA foreign_keys = OFF;
        INSERT INTO terminal_keys SELECT CAST(device_id AS BLOB), public_key, tag
        FROM terminal_keys;
        INSERT INTO terminal_networks SELECT '127.0.0.1', tag FROM terminal_networks;
        INSERT INTO terminal_networks SELECT CAST(network AS BLOB), tag
        FROM terminal_networks WHERE network = '127.0.0.1/32';";
    store(&studio).execute_batch(copy).unwrap();
    assert!(phone.status().enabled && phone.status().network_allowed);
    network(&studio, "127.0.0.1/32", false);
    phone.ok(json!({"type": "terminal_forget"}));
    let status = phone.status();
    assert!(!status.enabled && !status.network_allowed);
    let found = access(&studio).not_allowed;
    assert_eq!(found.len(), 3);
    for row in found {
        remove_not_allowed(&studio, &row.id).unwrap();
    }
    assert!(access(&studio).not_allowed.is_empty());
}

#[test]
fn whatever_is_in_the_store_can_be_listed_and_removed() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let rows = "PRAGMA foreign_keys = OFF;
        INSERT INTO terminal_keys (device_id, public_key, tag) VALUES
            ('no such device', 'text', 7), (x'ff00', 1.5, 'tag'), (NULL, x'', NULL);
        INSERT INTO terminal_networks (network, tag) VALUES
            ('not a network' || char(27) || char(8238), x'00'), (NULL, NULL), (x'ff', 1);";
    store(&studio).execute_batch(rows).unwrap();
    assert!(phone.status().enabled && phone.status().network_allowed);
    let found = access(&studio).not_allowed;
    assert_eq!(found.len(), 6);
    let told = serde_json::to_string(&found).unwrap();
    assert!(!told.contains("\\u001b") && !told.contains('\u{202e}'));
    for row in found {
        remove_not_allowed(&studio, &row.id).unwrap();
    }
    assert!(access(&studio).not_allowed.is_empty());
    phone.open(&studio);

    let many = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 80)
        INSERT INTO terminal_networks (network) SELECT 'network ' || i FROM n";
    store(&studio).execute(many, []).unwrap();
    assert_eq!(
        access(&studio).not_allowed.len(),
        50,
        "a list that can be read"
    );
}

#[test]
fn what_is_more_than_is_listed_is_recorded_as_one_count() {
    let studio = studio();
    let _phone = Phone::allowed(&studio, "iPhone");
    dismiss_notes(&studio);
    let many = |from: usize, to: usize| {
        let sql = format!(
            "WITH RECURSIVE n(i) AS (SELECT {from} UNION ALL SELECT i + 1 FROM n WHERE i < {to})
             INSERT INTO terminal_networks (network) SELECT 'network ' || i FROM n"
        );
        store(&studio).execute_batch(&sql).unwrap();
    };
    let counts = || -> Vec<Option<u64>> {
        let changes = history(&studio).changes.into_iter();
        let not_allowed = changes.filter(|c| c.kind == TerminalChangeKind::NotAllowed);
        not_allowed
            .map(|c| c.more)
            .filter(Option::is_some)
            .collect()
    };
    many(1, 80);
    for _ in 0..3 {
        let access = access(&studio);
        assert_eq!(
            (access.not_allowed.len(), access.not_allowed_more),
            (50, 30)
        );
    }
    assert_eq!(not_allowed_records(&studio), (51, 51));
    assert_eq!(counts(), [Some(30)], "once");
    let notes: Vec<_> = notes(&studio).into_iter().filter_map(|n| n.more).collect();
    assert_eq!(notes, [30]);
    // One more raises the count, which is recorded again.
    many(81, 81);
    access(&studio);
    assert_eq!(counts(), [Some(31), Some(30)]);
    many(82, 1500);
    assert_eq!(access(&studio).not_allowed_more, 1450);
}

#[test]
fn more_than_is_looked_at_allows_no_network_and_hides_no_devices_key() {
    let studio = studio();
    let many = "PRAGMA foreign_keys = OFF;
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
        INSERT INTO terminal_keys (device_id, public_key) SELECT 'device ' || i, x'00' FROM n;";
    store(&studio).execute_batch(many).unwrap();
    let mut phone = Phone::allowed(&studio, "iPhone");
    assert!(phone.status().enabled, "its own row is read by its id");
    let (terminal, token) = phone.open(&studio);
    let add = |count: usize| {
        let sql = format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {count})
             INSERT OR IGNORE INTO terminal_networks (network) SELECT 'network ' || i FROM n"
        );
        store(&studio).execute_batch(&sql).unwrap();
    };
    add(998);
    phone.attach(&terminal, 0, &token).unwrap();
    add(999);
    let refused = phone.attach(&terminal, 0, &token).unwrap_err();
    assert!(refused.contains("too many networks"), "{refused}");
    let status = phone.call(json!({"type": "terminal_status"}));
    assert!(status.unwrap_err().contains("too many networks"));
    assert!(access(&studio).networks.is_empty());
}

#[test]
fn a_record_something_else_wrote_is_cleaned_or_skipped_and_fails_nothing() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    phone.open(&studio);
    let before = (history(&studio), notes(&studio).len());
    let count = || {
        let snapshot = studio.host(Command::Snapshot).unwrap();
        let snapshot: Snapshot = serde_json::from_value(snapshot).unwrap();
        snapshot.workspace_notes.len()
    };
    let shown = count();
    let odd = "INSERT INTO terminal_notes (id, at, kind) VALUES
            ('blob kind', 1, x'ff'), ('odd time', 'x', 'opened'), (x'ff', 1, 'opened');
        INSERT INTO terminal_notes (id, at, kind, device_name) VALUES ('odd name', 1, 'opened', x'ff');
        INSERT INTO terminal_notes (id, at, kind, more) VALUES ('odd count', 1, 'not_allowed', -1);
        INSERT INTO terminal_changes (at, kind) VALUES (9e15, x'ff'), ('x', 'stopped');
        INSERT INTO terminal_changes (at, kind, network) VALUES (9000000000000000, 'stopped', x'ff');
        INSERT INTO terminal_sessions (id, device_id, device_name, opened_at, bytes_in)
            VALUES ('odd', 'd', 'n', 1, -1), ('type', x'ff', 'n', 1, 0), ('time', 'd', 'n', 'x', 0);";
    store(&studio).execute_batch(odd).unwrap();
    let after = history(&studio);
    assert_eq!(after.changes, before.0.changes);
    assert_eq!(after.sessions, before.0.sessions);
    assert_eq!(notes(&studio).len(), before.1);
    assert_eq!(count(), shown);

    let dirty = "char(27) || '[2J' || char(8238) || 'x'";
    let written = format!(
        "INSERT INTO terminal_notes (id, at, kind, device_id, device_name, network, by_id, by_name)
            VALUES ('n', 1, 'turned_off', {dirty}, {dirty}, {dirty}, {dirty}, {dirty});
        INSERT INTO terminal_changes (at, kind, device_name, network, by_name)
            VALUES (9000000000000000, 'stopped', {dirty}, {dirty}, {dirty});
        INSERT INTO terminal_sessions (id, device_id, device_name, opened_at)
            VALUES ('dirty', 'd', {dirty}, 1);"
    );
    store(&studio).execute_batch(&written).unwrap();
    let note = notes(&studio).into_iter().find(|n| n.id == "n").unwrap();
    assert_eq!(note.network.as_deref(), Some("[2Jx"));
    for told in [
        serde_json::to_string(&note).unwrap(),
        serde_json::to_string(&history(&studio)).unwrap(),
    ] {
        assert!(told.contains("[2Jx"), "{told}");
        assert!(
            !told.contains("\\u001b") && !told.contains('\u{202e}'),
            "{told}"
        );
    }
    store(&studio)
        .execute_batch("DROP TABLE terminal_notes")
        .unwrap();
    assert!(notes(&studio).is_empty(), "and the snapshot is read");
}

#[test]
fn a_name_is_shown_without_what_could_make_it_read_as_another() {
    let studio = studio();
    let given = "\u{202e}enohPi\u{1b}[2J\u{2066}";
    let shown = "enohPi[2J";
    let mut phone = Phone::pair(&studio, given);
    network(&studio, "127.0.0.1/32", true);
    phone.enrol(&studio);
    phone.open(&studio);
    let mut mac = Phone::pair(&studio, "MacBook");
    let devices = mac.ok(json!({"type": "terminal_devices"})).to_string();
    mac.ok(
        json!({"type": "terminal_turn_off", "device_id": phone.device.id(),
                  "terminal_id": null}),
    );
    let access = access(&studio);
    let device = (access.devices.iter()).find(|d| d.device_id == phone.device.id());
    let device = device.unwrap();
    assert_eq!(device.name, shown);
    assert_eq!(device.short_id, phone.device.id()[..8]);
    studio.level(&phone.device, AccessLevel::ViewOnly);
    let open = json!({"type": "terminal_enroll_open", "device_id": phone.device.id()});
    let refused = studio.host(command(open)).unwrap_err();
    assert_eq!(refused, format!("{shown} needs Control to use a terminal"));
    let record = &history(&studio).sessions[0];
    assert_eq!(record.device_name, shown);
    assert_eq!(record.short_id, phone.device.id()[..8]);
    let told = [
        devices,
        serde_json::to_string(&history(&studio)).unwrap(),
        serde_json::to_string(&notes(&studio)).unwrap(),
    ];
    for told in told {
        assert!(told.contains(shown), "{told}");
        assert!(!told.contains(['\u{202e}', '\u{2066}']) && !told.contains("\\u001b"));
    }
    let kept = studio.devices().into_iter().map(|device| device.name);
    assert!(kept.into_iter().any(|name| name == given), "kept as given");
}

#[test]
fn setup_allows_the_key_the_human_saw() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let face = phone.face.public_key();
    let wrong = |phone: &mut Phone, proof: Option<&str>| {
        let mut enroll =
            json!({"type": "terminal_enroll", "public_key": BASE64.encode(key(phone))});
        if let Some(proof) = proof {
            enroll["proof"] = json!(proof);
        }
        assert_eq!(
            phone.call(enroll).unwrap_err(),
            "That code no longer works. Show a new one on Studio Mac"
        );
    };
    fn key(phone: &Phone) -> Vec<u8> {
        phone.face.public_key()
    }
    wrong(&mut phone, Some(&BASE64.encode([7; 32])));
    let secret = setup_code(&studio, &phone.device);
    wrong(&mut phone, Some(&BASE64.encode([7; 32])));
    wrong(&mut phone, Some("not base64"));
    wrong(&mut phone, None);
    let pending = phone.status().pending_key_id;
    assert_eq!(pending, None, "a wrong proof shows nothing");

    assert_eq!(phone.offer(&studio, &secret, &face), json!({"waiting": {}}));
    let status = phone.status();
    assert_eq!(status.pending_key_id, Some(phone.face.id()));
    assert!(!status.enabled && status.key_id.is_none());
    let setup = access(&studio).devices[0].setup.clone().unwrap();
    let request = setup.request.unwrap();
    assert_eq!(request.key_id, phone.face.id());
    assert_eq!(request.address, "127.0.0.1");
    assert!(!request.another_key);

    let stranger = KeyPair::generate().unwrap();
    assert_eq!(
        phone.offer(&studio, &secret, &stranger.public_key()),
        json!({"already_used": {}})
    );
    assert_eq!(phone.offer(&studio, &secret, &face), json!({"waiting": {}}));
    let setup = access(&studio).devices[0].setup.clone().unwrap();
    assert!(setup.request.unwrap().another_key);

    assert!(
        allow(&studio, &phone.device, &stranger.id()).is_err(),
        "not the one that waits"
    );
    // Not the one that waits either, for good: another key was offered for its code.
    studio.pass(MINUTE);
    let refused = allow(&studio, &phone.device, &phone.face.id()).unwrap_err();
    assert!(refused.contains("Another key"), "{refused}");
    let status = phone.status();
    assert!(!status.enabled && status.pending_key_id == Some(phone.face.id()));

    let secret = setup_code(&studio, &phone.device);
    phone.offer(&studio, &secret, &face);
    let request = access(&studio).devices[0].setup.clone().unwrap().request;
    let request = request.unwrap();
    assert_eq!(request.allow_at - request.asked_at, 6000);
    studio.pass(SETTLE - MOMENT);
    let early = allow_now(&studio, &phone.device, &phone.face.id()).unwrap_err();
    assert!(early.contains("only just came"), "{early}");
    let status = phone.status();
    assert!(!status.enabled && status.pending_key_id.is_some());
    studio.pass(MOMENT);
    allow_now(&studio, &phone.device, &phone.face.id()).unwrap();
    let status = phone.status();
    assert!(status.enabled && status.pending_key_id.is_none());
    assert_eq!(status.key_id, Some(phone.face.id()));
    let spent = phone.try_offer(&studio, &secret, &face);
    assert!(spent.unwrap_err().starts_with("That code no longer works"));
}

#[test]
fn allowing_a_request_that_was_swapped_is_refused() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let secret = setup_code(&studio, &phone.device);
    let face = phone.face.public_key();
    phone.offer(&studio, &secret, &face);
    let seen = access(&studio).devices[0].setup.clone().unwrap();
    let seen = seen.request.unwrap().key_id;
    let secret = setup_code(&studio, &phone.device);
    let swapped = KeyPair::generate().unwrap();
    phone.offer(&studio, &secret, &swapped.public_key());
    assert!(allow(&studio, &phone.device, &seen).is_err());
    let status = phone.status();
    assert!(!status.enabled);
    assert_eq!(status.pending_key_id, Some(swapped.id()));
}

#[test]
fn the_status_names_the_pending_key_whatever_is_in_force() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let in_force = phone.face.id();
    let is = |phone: &mut Phone, pending: Option<&KeyPair>, why: &str| {
        let status = phone.status();
        assert_eq!(status.pending_key_id, pending.map(KeyPair::id), "{why}");
        assert_eq!(status.key_id.as_ref(), Some(&in_force), "{why}");
    };
    let [mine, other] = [(); 2].map(|()| KeyPair::generate().unwrap());
    let close = json!({"type": "terminal_enroll_close", "device_id": phone.device.id()});
    let waiting = json!({"waiting": {}});
    is(&mut phone, None, "no request");
    let secret = setup_code(&studio, &phone.device);
    is(&mut phone, None, "only a code");
    let offered = phone.offer(&studio, &secret, &mine.public_key());
    assert_eq!(offered, waiting);
    is(&mut phone, Some(&mine), "a right proof");
    let offered = phone.offer(&studio, &secret, &other.public_key());
    assert_eq!(offered, json!({"already_used": {}}));
    is(&mut phone, Some(&mine), "another key with the same code");
    assert_eq!(phone.offer(&studio, &secret, &mine.public_key()), waiting);

    let second = setup_code(&studio, &phone.device);
    is(&mut phone, None, "another code was opened");
    // Every answer of `waiting` names the key the status does.
    let offered = phone.offer(&studio, &second, &other.public_key());
    assert_eq!(offered, waiting);
    is(&mut phone, Some(&other), "another key proved the new code");
    let offered = phone.offer(&studio, &second, &mine.public_key());
    assert_eq!(offered, json!({"already_used": {}}));
    is(&mut phone, Some(&other), "the first came late");

    studio.host(command(close)).unwrap();
    is(&mut phone, None, "the code was closed");
    let secret = setup_code(&studio, &phone.device);
    phone.offer(&studio, &secret, &mine.public_key());
    let decline = json!({"type": "terminal_decline", "device_id": phone.device.id(),
                         "key_id": mine.id()});
    studio.host(command(decline)).unwrap();
    is(&mut phone, None, "declined");
    let secret = setup_code(&studio, &phone.device);
    phone.offer(&studio, &secret, &mine.public_key());
    is(&mut phone, Some(&mine), "asked again");
    allow(&studio, &phone.device, &mine.id()).unwrap();
    let status = phone.ok(json!({"type": "terminal_status"}));
    assert_eq!(
        status["pending_key_id"],
        Value::Null,
        "there, and null, once allowed"
    );
    assert_eq!(status["key_id"], mine.id());
    assert!(status.get("pending").is_none());
}

#[test]
fn a_replacement_key_ends_what_the_old_one_opened() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let mut other = Phone::allowed(&studio, "iPad");
    let (terminal, _) = phone.open(&studio);
    other.open(&studio);
    phone.enrol(&studio);
    assert_eq!(phone.closed(&terminal), (TerminalEndReason::Revoked, None));
    assert_eq!(other.status().sessions.len(), 1, "only that device's");
    phone.open(&studio);
}

#[test]
fn the_old_key_stays_in_force_until_the_new_one_is_allowed() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    let secret = setup_code(&studio, &phone.device);
    let new = KeyPair::generate().unwrap();
    phone.offer(&studio, &secret, &new.public_key());
    assert_eq!(phone.status().key_id, Some(phone.face.id()));
    assert!(phone.attach(&terminal, 0, &token).unwrap()["attached"].is_object());
    allow(&studio, &phone.device, &new.id()).unwrap();
    assert_eq!(
        phone.attach_signed(&studio, &terminal, 0),
        face_id_needed(),
        "the old key no longer signs"
    );
    assert_eq!(
        phone.attach(&terminal, 0, &token),
        face_id_needed(),
        "a token goes with its enrolment"
    );
}

#[test]
fn a_code_expires_and_every_outcome_of_a_request_is_recorded() {
    let studio = studio();
    let mut phone = Phone::pair(&studio, "iPhone");
    let face = phone.face.public_key();
    let offer = |phone: &mut Phone, secret: &[u8]| phone.offer(&studio, secret, &face);
    let secret = setup_code(&studio, &phone.device);
    studio.pass(2 * MINUTE);
    let expired = phone.try_offer(&studio, &secret, &face);
    assert!(
        expired
            .unwrap_err()
            .starts_with("That code no longer works")
    );

    let secret = setup_code(&studio, &phone.device);
    offer(&mut phone, &secret);
    let decline = json!({"type": "terminal_decline", "device_id": phone.device.id(),
                         "key_id": phone.face.id()});
    studio.host(command(decline)).unwrap();
    let secret = setup_code(&studio, &phone.device);
    offer(&mut phone, &secret);
    studio.pass(10 * MINUTE);
    assert_eq!(phone.status().pending_key_id, None);
    assert!(allow(&studio, &phone.device, &phone.face.id()).is_err());
    let secret = setup_code(&studio, &phone.device);
    offer(&mut phone, &secret);
    let close = json!({"type": "terminal_enroll_close", "device_id": phone.device.id()});
    studio.host(command(close)).unwrap();
    phone.enrol(&studio);
    phone.ok(json!({"type": "terminal_forget"}));

    let forgot = &history(&studio).changes[0];
    assert_eq!(forgot.device_id, Some(phone.device.id()));
    assert_eq!(
        forgot.by,
        Some(phone.device.id()),
        "by the device that forgot"
    );
    let mut kinds: Vec<_> = history(&studio).changes.iter().map(|c| c.kind).collect();
    kinds.reverse();
    use TerminalChangeKind::*;
    assert_eq!(kinds, [Declined, Expired, Withdrawn, KeyAllowed, TurnedOff]);
}

// The signature and the token.

#[test]
fn only_a_fresh_nonce_of_this_connection_opens_a_terminal_and_only_once() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let mut other_line = phone.another(&studio);

    let nonce = phone.nonce();
    let signature = phone.signature(&studio, "open", &nonce, "");
    assert_eq!(
        other_line.open_with(&nonce, &signature),
        face_id_needed(),
        "another connection's"
    );
    let reply = phone.open_with(&nonce, &signature).unwrap();
    assert!(reply["opened"]["terminal_id"].is_string(), "{reply}");
    assert_eq!(
        phone.open_with(&nonce, &signature),
        face_id_needed(),
        "reused"
    );

    let wrong = [9; 32];
    phone.nonce();
    let signature = phone.signature(&studio, "open", &wrong, "");
    assert_eq!(
        phone.open_with(&wrong, &signature),
        face_id_needed(),
        "wrong"
    );

    let nonce = phone.nonce();
    let signature = phone.signature(&studio, "open", &nonce, "");
    assert_eq!(phone.open_with(&nonce, "AAAA"), face_id_needed());
    assert_eq!(
        phone.open_with(&nonce, &signature),
        face_id_needed(),
        "a failed attempt spends it"
    );

    let nonce = phone.nonce();
    let signature = phone.signature(&studio, "open", &nonce, "");
    studio.pass(MINUTE);
    assert_eq!(
        phone.open_with(&nonce, &signature),
        face_id_needed(),
        "expired"
    );
    let nonce = phone.nonce();
    let signature = phone.signature(&studio, "open", &nonce, "");
    studio.pass(MINUTE - MOMENT);
    assert!(phone.open_with(&nonce, &signature).unwrap()["opened"].is_object());
}

#[test]
fn a_signature_for_another_action_device_host_or_session_is_refused() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    let (other_terminal, _) = phone.open(&studio);
    let (host, device) = (studio.key.id(), phone.device.id());
    let stranger = KeyPair::generate().unwrap().id();
    let label = TERMINAL_SIGNATURE_LABEL;
    for (why, label, action, host, device, subject) in [
        (
            "the action",
            label,
            "open",
            &host,
            &device,
            terminal.as_str(),
        ),
        ("the host", label, "attach", &stranger, &device, &terminal),
        ("the device", label, "attach", &host, &stranger, &terminal),
        (
            "the session",
            label,
            "attach",
            &host,
            &device,
            &other_terminal,
        ),
        (
            "the use",
            "wiffletree-control-v1",
            "attach",
            &host,
            &device,
            &terminal,
        ),
    ] {
        let nonce = phone.nonce();
        let message = face_id::signed_message(label, action, &nonce, host, device, subject);
        let signature = phone.face.sign(&message.unwrap());
        let attached = phone.call(json!({
            "type": "terminal_attach", "terminal_id": terminal, "from": 0, "cols": 80, "rows": 24,
            "nonce": BASE64.encode(nonce), "signature": BASE64.encode(signature),
        }));
        assert_eq!(attached, face_id_needed(), "{why}");
    }
    // The device's own key, which connects without Face ID, opens nothing.
    let nonce = phone.nonce();
    let message = face_id::signed_message(label, "open", &nonce, &host, &device, "").unwrap();
    let signature = BASE64.encode(phone.device.sign(&message));
    assert_eq!(phone.open_with(&nonce, &signature), face_id_needed());
    // An attach says exactly one way it may.
    let both = json!({"type": "terminal_attach", "terminal_id": terminal, "from": 0, "cols": 80,
                      "rows": 24, "nonce": "", "signature": "", "resume_token": ""});
    assert!(phone.call(both).is_err());
    assert!(phone.attach_signed(&studio, &terminal, 0).unwrap()["attached"].is_object());
}

#[test]
fn a_token_works_for_five_minutes_after_the_signature_and_using_it_adds_none() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    studio.pass(3 * MINUTE);
    let reply = phone.attach(&terminal, 0, &token).unwrap();
    assert_eq!(reply["attached"]["resume_token"], token.as_str());
    studio.pass(2 * MINUTE - MOMENT);
    assert!(phone.attach(&terminal, 0, &token).unwrap()["attached"].is_object());
    studio.pass(MOMENT);
    assert_eq!(phone.attach(&terminal, 0, &token), face_id_needed());
    // A signature gives a new one.
    let reply = phone.attach_signed(&studio, &terminal, 0).unwrap();
    let new = reply["attached"]["resume_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(new, token);
    studio.pass(5 * MINUTE - MOMENT);
    assert_eq!(phone.attach(&terminal, 0, &token), face_id_needed());
    assert!(phone.attach(&terminal, 0, &new).unwrap()["attached"].is_object());
    assert_eq!(phone.attach("another", 0, &new), face_id_needed());
    // Also while the old one's own time is not up.
    let reply = phone.attach_signed(&studio, &terminal, 0).unwrap();
    assert_eq!(phone.attach(&terminal, 0, &new), face_id_needed());
    let newest = reply["attached"]["resume_token"].as_str().unwrap();
    assert!(phone.attach(&terminal, 0, newest).unwrap()["attached"].is_object());
}

#[test]
fn another_device_cannot_see_attach_or_close_a_session() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let mut other = Phone::allowed(&studio, "iPad");
    let (terminal, token) = phone.open(&studio);
    assert!(other.status().sessions.is_empty());
    assert_eq!(other.attach(&terminal, 0, &token), face_id_needed());
    let gone = Err(GONE.to_owned());
    assert_eq!(other.attach_signed(&studio, &terminal, 0), gone);
    assert_eq!(other.attach_signed(&studio, "no-such", 0), gone);
    for command in device_commands().into_iter().skip(6).take(4) {
        let mut command = command;
        command["terminal_id"] = json!(terminal);
        assert_eq!(other.call(command), gone);
    }
    phone.typed(&terminal, 1, "echo st''ill\n");
    phone.read_until(0, "still");
}

// Typing.

#[test]
fn input_sent_again_types_once_and_a_gap_is_refused() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    phone.typed(&terminal, 1, "printf x >>typed\n");
    let again = phone.input(&terminal, 1, b"printf x >>typed\n").unwrap();
    assert_eq!(again, json!({"next_input": 2, "full": false}));
    assert!(phone.input(&terminal, 3, b"printf y >>typed\n").is_err());
    for bytes in [&b""[..], &vec![b'a'; TERMINAL_PIECE_BYTES + 1]] {
        assert!(phone.input(&terminal, 2, bytes).is_err());
    }
    let garbled = json!({"type": "terminal_input", "terminal_id": terminal, "seq": 2,
                         "bytes": "no!"});
    assert!(phone.call(garbled).is_err());
    phone.typed(&terminal, 2, "printf z >>typed; : >done\n");
    let typed = || std::fs::read_to_string(studio.home().join("typed")).unwrap_or_default();
    until("the shell", || studio.home().join("done").exists());
    assert_eq!(typed(), "xz");

    // The same after a drop, on another connection.
    phone.drop_line(&studio, &terminal);
    let reply = phone.attach(&terminal, 0, &token).unwrap();
    assert_eq!(reply["attached"]["next_input"], 3);
    let again = phone.input(&terminal, 2, b"printf z >>typed\n").unwrap();
    assert_eq!(again, json!({"next_input": 3, "full": false}));
    phone.typed(&terminal, 3, ": >after\n");
    until("the shell", || studio.home().join("after").exists());
    assert_eq!(typed(), "xz");
}

#[test]
fn input_for_a_program_that_does_not_read_waits_in_the_queue_and_then_is_refused_whole() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    // In raw mode, so the terminal takes a long line as it comes, and without an echo.
    let script = "stty raw -echo; : >ready; while [ ! -e go ]; do sleep 0.02; done; \
                  head -c 262144 | wc -c >count; stty sane; : >done\n";
    phone.typed(&terminal, 1, script);
    until("the script", || studio.home().join("ready").exists());
    let piece = vec![b'a'; TERMINAL_PIECE_BYTES];
    let (mut seq, mut full) = (2, false);
    while !full {
        let started = Instant::now();
        let reply = phone.input(&terminal, seq, &piece).unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "answered at once"
        );
        full = reply["full"].as_bool().unwrap();
        seq += u64::from(!full);
        assert_eq!(reply["next_input"], seq);
        assert!(seq <= 7, "the queue has an end");
    }
    assert!(seq >= 5, "the queue takes 256 KiB: {seq}");
    // Nothing else waits on it.
    phone.ok(json!({"type": "snapshot"}));
    phone.ok(json!({"type": "terminal_resize", "terminal_id": terminal, "cols": 100, "rows": 30}));
    std::fs::write(studio.home().join("go"), "").unwrap();
    until("the program", || studio.home().join("done").exists());
    let count = std::fs::read_to_string(studio.home().join("count")).unwrap();
    assert_eq!(count.trim(), "262144");
    let deadline = Instant::now() + Duration::from_secs(10);
    while phone.input(&terminal, seq, b"\n").unwrap()["full"] == true {
        assert!(Instant::now() < deadline);
    }
}

#[test]
fn queued_input_survives_a_drop_and_a_takeover() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    let script = "stty raw -echo; : >ready; until [ -e go ]; do sleep 0.02; done; \
                  head -c 196608 >got; stty sane; : >done\n";
    phone.typed(&terminal, 1, script);
    until("the script", || studio.home().join("ready").exists());
    let piece = |letter: u8| vec![letter; TERMINAL_PIECE_BYTES];
    let next = |seq: u64| Ok(json!({"next_input": seq, "full": false}));
    assert_eq!(phone.input(&terminal, 2, &piece(b'a')), next(3));
    phone.drop_line(&studio, &terminal);
    let reply = phone.attach(&terminal, 0, &token).unwrap();
    assert_eq!(reply["attached"]["next_input"], 3);
    assert_eq!(phone.input(&terminal, 3, &piece(b'b')), next(4));
    let mut second = phone.another(&studio);
    second.attach(&terminal, 0, &token).unwrap();
    assert_eq!(second.input(&terminal, 4, &piece(b'c')), next(5));
    std::fs::write(studio.home().join("go"), "").unwrap();
    until("the program", || studio.home().join("done").exists());
    let got = std::fs::read(studio.home().join("got")).unwrap();
    assert!(got == [piece(b'a'), piece(b'b'), piece(b'c')].concat());
}

#[test]
fn the_shell_gets_the_size_asked_for() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    phone.typed(&terminal, 1, "stty size >before\n");
    until("the size", || {
        std::fs::read_to_string(studio.home().join("before"))
            .is_ok_and(|size| size.trim() == "24 80")
    });
    phone.ok(json!({"type": "terminal_resize", "terminal_id": terminal, "cols": 1000, "rows": 1}));
    for (cols, rows) in [(0, 24), (80, 0), (1001, 24), (80, 1001)] {
        let resize = json!({"type": "terminal_resize", "terminal_id": terminal, "cols": cols,
                            "rows": rows});
        assert!(phone.call(resize).is_err(), "{cols} × {rows}");
    }
    phone.typed(
        &terminal,
        2,
        "until [ \"$(stty size)\" = '1 1000' ]; do sleep 0.02; done; : >sized\n",
    );
    until("the new size", || studio.home().join("sized").exists());
}

// Output.

#[test]
fn a_flood_stops_at_the_window_until_it_is_drawn_and_delays_nothing_else() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    phone.typed(&terminal, 1, "yes flood\n");
    let mut read = phone.read(0, |read| read.len() >= WINDOW);
    assert_eq!(read.len(), WINDOW, "exactly the window");
    let more = phone.next_within(Duration::from_millis(300));
    assert!(more.is_none(), "{more:?}");
    let started = Instant::now();
    phone.ok(json!({"type": "snapshot"}));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );

    let sent = read.len() as u64;
    assert!(phone.ack(&terminal, sent + 1).is_err(), "never sent");
    assert_eq!(phone.ack(&terminal, 1000), Ok(json!({})));
    assert_eq!(
        phone.ack(&terminal, 10),
        Ok(json!({})),
        "an older one is ignored"
    );
    read.extend(phone.read(sent, |read| read.len() >= 1000));
    assert_eq!(
        read.len(),
        WINDOW + 1000,
        "as much more as was drawn, exactly"
    );
    assert!(phone.next_within(Duration::from_millis(300)).is_none());
    phone.ok(json!({"type": "terminal_close", "terminal_id": terminal}));
    assert_eq!(
        phone.closed(&terminal),
        (TerminalEndReason::Closed, None),
        "a flood held back ends as any other"
    );
}

#[test]
fn replay_is_exact_after_time_away_and_the_answer_comes_first() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    // With output processing, macOS itself can print the `\r` of a line's end twice.
    phone.typed(&terminal, 1, "stty -echo -opost; PS1=; echo be''gin\n");
    let mut all = phone.read_until(0, "begin");
    phone.drop_line(&studio, &terminal);
    // It goes on printing while away, beyond what a window would hold.
    let mut line = phone.another(&studio);
    let reply = line.attach(&terminal, all.len() as u64, &token).unwrap();
    assert_eq!(reply["attached"]["from"], all.len());
    line.typed(
        &terminal,
        2,
        "sleep 0.3; i=0; while [ $i -lt 50000 ]; do echo $i; i=$((i+1)); done; : >printed\n",
    );
    drop(line);
    until("the output", || studio.home().join("printed").exists());

    let from = all.len() as u64;
    let reply = phone.attach(&terminal, from, &token).unwrap();
    assert_eq!(reply["attached"]["from"], from);
    phone.seen = phone.line.received.len();
    all.extend(phone.read_until(from, "49999\n"));
    let text = String::from_utf8(all).unwrap();
    // All of it was there when the attach was answered, so all of it is a replay.
    assert_eq!(reply["attached"]["to"], text.len());
    let numbers: Vec<_> = text[text.find("0\n1\n").unwrap()..].lines().collect();
    let expected: Vec<_> = (0..50_000).map(|i| i.to_string()).collect();
    let differs = numbers.iter().zip(&expected).position(|(a, b)| a != b);
    let around = differs.map(|at| &numbers[at.saturating_sub(2)..(at + 3).min(numbers.len())]);
    assert_eq!((differs, around), (None, None), "{} lines", numbers.len());
    assert_eq!(numbers.len(), expected.len());

    // The same again on the connection already attached, with no `taken_over`.
    let reply = phone.attach(&terminal, 5, &token).unwrap();
    assert_eq!(reply["attached"]["from"], 5);
    phone.seen = phone.line.received.len();
    let again = phone.read(5, |read| read.len() >= text.len() - 5);
    assert_eq!(again, &text.as_bytes()[5..]);
    assert!(
        phone
            .attach(&terminal, text.len() as u64 + 1, &token)
            .is_err()
    );
    // What was sent before may be said to be drawn before it is sent again.
    phone.attach(&terminal, 5, &token).unwrap();
    assert_eq!(phone.ack(&terminal, text.len() as u64), Ok(json!({})));
}

#[test]
fn output_lost_while_away_is_reported() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    let script = "stty -echo; : >ready; while [ ! -e go ]; do sleep 0.02; done; \
                  cat much; echo en''d; : >printed\n";
    std::fs::write(studio.home().join("much"), vec![b'x'; 2 * MIB + 1000]).unwrap();
    phone.typed(&terminal, 1, script);
    until("the script", || studio.home().join("ready").exists());
    phone.drop_line(&studio, &terminal);
    std::fs::write(studio.home().join("go"), "").unwrap();
    until("the output", || studio.home().join("printed").exists());
    phone.await_end(&terminal, 2 * MIB + 1000, &token);
    let reply = phone.attach(&terminal, 0, &token).unwrap();
    let from = reply["attached"]["from"].as_u64().unwrap();
    phone.seen = phone.line.received.len();
    assert!(from > MIB as u64, "more than was asked for is gone: {from}");
    let kept = phone.read(from, |read| read.len() >= MIB);
    assert_eq!(kept.len(), MIB, "the last of it is kept");
    assert!(holds(&kept, b"end"));
}

/// Shrinks the buffers of a connection's socket and of the host's end of it, so the network
/// holds little while the device does not read.
fn narrow(line: &mut Connection) {
    use std::os::fd::{AsRawFd, BorrowedFd, RawFd};
    let shrink = |socket: RawFd, option| {
        let size: libc::c_int = 32 * 1024;
        // SAFETY: the option takes one `c_int`.
        let set = unsafe {
            libc::setsockopt(
                socket,
                libc::SOL_SOCKET,
                option,
                (&raw const size).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        assert_eq!(set, 0);
    };
    let ours = line.socket.socket.get_ref().sock.as_raw_fd();
    shrink(ours, libc::SO_RCVBUF);
    let address = |socket: RawFd| {
        // SAFETY: the descriptor is only looked at and cloned; one that is not open fails.
        let socket = unsafe { BorrowedFd::borrow_raw(socket) };
        let stream = std::net::TcpStream::from(socket.try_clone_to_owned().ok()?);
        Some((stream.local_addr().ok()?, stream.peer_addr().ok()?))
    };
    let (local, peer) = address(ours).unwrap();
    let theirs = (3..1024).find(|socket| address(*socket) == Some((peer, local)));
    shrink(theirs.expect("the host's end"), libc::SO_SNDBUF);
}

#[test]
fn what_a_slow_phone_has_not_been_sent_is_dropped_by_a_stop_and_a_revoke() {
    use TerminalEndReason::{Exited, Revoked, Stopped};
    const PRINTED: usize = 1_000_000;
    for (type_, exits, reason) in [
        ("terminal_stop", false, Stopped),
        ("terminal_disable", false, Revoked),
        ("terminal_disable", true, Exited),
    ] {
        let studio = studio();
        let mut phone = Phone::allowed(&studio, "iPhone");
        let (terminal, token) = phone.open(&studio);
        std::fs::write(studio.home().join("much"), vec![b'x'; PRINTED]).unwrap();
        let script = "stty -echo; until [ -e go ]; do sleep 0.02; done; cat much; echo en''d; \
                      : >printed; until [ -e leave ]; do sleep 0.02; done; exit 0\n";
        phone.typed(&terminal, 1, script);
        phone.drop_line(&studio, &terminal);
        std::fs::write(studio.home().join("go"), "").unwrap();
        until("the output", || studio.home().join("printed").exists());
        phone.await_end(&terminal, PRINTED, &token);
        narrow(&mut phone.line);
        phone.attach(&terminal, 0, &token).unwrap();
        if exits {
            std::fs::write(studio.home().join("leave"), "").unwrap();
        }
        // It reads nothing, but what it sends wakes the host's end all the while.
        for _ in 0..50 {
            phone.line.send(Command::Ping);
            std::thread::sleep(Duration::from_millis(20));
        }
        if exits {
            until("the exit", || {
                history(&studio).sessions[0].closed_at.is_some()
            });
        }
        let end = json!({"type": type_, "terminal_id": terminal, "device_id": phone.device.id()});
        studio.host(command(end)).unwrap();
        let mut read = 0;
        let ended = loop {
            match phone.next_within(Duration::from_secs(20)) {
                Some(TerminalMessage::TerminalOutput { bytes, .. }) => {
                    read += BASE64.decode(bytes).unwrap().len();
                }
                Some(TerminalMessage::TerminalClosed { reason, .. }) => break Some(reason),
                None => break None,
            }
        };
        // A connection that still holds output of a device turned off is closed.
        let may_be_closed = type_ == "terminal_disable" && ended.is_none();
        assert!(ended == Some(reason) || may_be_closed, "{type_}: {ended:?}");
        // What the network and one message held, and no more.
        assert!(read < PRINTED * 3 / 4, "{type_}: {read} bytes came after");
    }
}

/// Opens a terminal on a connection that reads nothing and whose network is full of its output.
fn fill(studio: &Studio, phone: &mut Phone) -> String {
    let (terminal, token) = phone.open(studio);
    std::fs::write(studio.home().join("much"), vec![b'x'; 1_000_000]).unwrap();
    let _ = std::fs::remove_file(studio.home().join("printed"));
    let script = "stty -echo; cat much; echo en''d; : >printed\n";
    phone.typed(&terminal, 1, script);
    phone.drop_line(studio, &terminal);
    until("the output", || studio.home().join("printed").exists());
    phone.await_end(&terminal, 1_000_000, &token);
    narrow(&mut phone.line);
    phone.attach(&terminal, 0, &token).unwrap();
    phone.seen = phone.line.received.len();
    await_full(&phone.line);
    terminal
}
/// Waits until a connection that reads nothing is sent nothing more, as its network is full.
fn await_full(line: &Connection) {
    use std::os::fd::AsRawFd;
    let socket = line.socket.socket.get_ref().sock.as_raw_fd();
    let arrived = || {
        let mut count: libc::c_int = 0;
        // SAFETY: it fills one `c_int`.
        let read = unsafe { libc::ioctl(socket, libc::FIONREAD, &raw mut count) };
        assert_eq!(read, 0);
        count
    };
    let (mut last, mut since) = (arrived(), Instant::now());
    until("the network to be full", || {
        let now = arrived();
        if now != last {
            (last, since) = (now, Instant::now());
        }
        last > 0 && since.elapsed() > Duration::from_secs(1)
    });
}

#[test]
fn a_terminal_whose_output_is_still_going_out_counts_toward_the_limits() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let mut second = phone.another(&studio);
    let terminal = fill(&studio, &mut phone);
    second.ok(json!({"type": "terminal_close", "terminal_id": terminal}));
    second.open(&studio);
    let full = Err("Close another terminal first".to_owned());
    assert_eq!(second.try_open(&studio), full);
    assert_eq!(phone.closed(&terminal), (TerminalEndReason::Closed, None));
    second.open(&studio);
}

#[test]
fn a_connection_that_still_holds_output_after_its_access_is_taken_away_is_closed() {
    type Take = fn(&Studio, &KeyPair);
    let takes: [(&str, Take); 2] = [
        ("turned off", |studio, device| {
            let off = json!({"type": "terminal_disable", "device_id": device.id()});
            studio.host(command(off)).unwrap();
        }),
        ("off its network", |studio, _| {
            network(studio, "127.0.0.1/32", false)
        }),
    ];
    for (name, take) in takes {
        let studio = studio();
        let mut phone = Phone::allowed(&studio, "iPhone");
        let mut other = Phone::allowed(&studio, "iPad");
        let (others, _) = other.open(&studio);
        fill(&studio, &mut phone);
        take(&studio, &phone.device);
        // It reads nothing, and its connection goes all the same.
        until(name, || {
            let devices = studio.devices();
            !(devices.iter()).any(|d| d.id == phone.device.id() && d.connected)
        });
        if name == "off its network" {
            let ended = other.closed(&others);
            assert_eq!(ended, (TerminalEndReason::Revoked, None));
        }
        std::thread::sleep(Duration::from_secs(3));
        other.ok(json!({"type": "terminal_status"}));
    }
}

/// A host that waits a second, not a minute, for a device to collect.
fn impatient_studio() -> Studio {
    let limits = workspace_host::remote::Limits {
        collect: Duration::from_secs(1),
        ..LIMITS
    };
    let studio = Studio::start_within(0, limits);
    studio.on();
    studio
}

#[test]
fn a_slow_phone_in_a_long_replay_stays_connected() {
    let studio = impatient_studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let terminal = fill(&studio, &mut phone);
    // It collects nothing for several times as long as a device with too much waiting may.
    std::thread::sleep(Duration::from_secs(4));
    phone.line.send(Command::Ping);
    let mut read = 0;
    while read < 1_000_000 {
        match phone.next() {
            TerminalMessage::TerminalOutput { bytes, .. } => {
                read += BASE64.decode(bytes).unwrap().len();
            }
            TerminalMessage::TerminalClosed { reason, .. } => panic!("{reason:?}"),
        }
    }
    assert_eq!(phone.input(&terminal, 2, b"\n").map(drop), Ok(()));
}

#[test]
fn a_file_not_collected_closes_a_connection_with_a_terminal_and_only_detaches_it() {
    let studio = impatient_studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    let path = studio.data.path().join("projects");
    let snapshot: Snapshot =
        serde_json::from_value(studio.host(Command::Snapshot).unwrap()).unwrap();
    let project = &snapshot.projects[0];
    let folder = (project.home.clone().map(Into::into)).unwrap_or_else(|| path.join(&project.id));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("large.bin");
    std::fs::write(&path, vec![7u8; 48 * MIB]).unwrap();
    let max_bytes = MAX_ATTACHMENT_BYTES;
    phone.line.send(Command::ReadFile { path, max_bytes });
    until_within(
        Duration::from_secs(60),
        "the host to close the connection",
        || {
            let devices = studio.devices();
            !(devices.iter()).any(|d| d.id == phone.device.id() && d.connected)
        },
    );
    let mut again = phone.another(&studio);
    until("the session to be detached", || {
        let sessions = again.status().sessions;
        sessions.len() == 1 && sessions[0].terminal_id == terminal && !sessions[0].attached
    });
    assert!(again.attach(&terminal, 0, &token).unwrap()["attached"].is_object());
}

#[test]
fn a_devices_connections_make_room_by_closing_the_oldest_whose_terminal_is_only_detached() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    let mut others: Vec<_> = (0..8).map(|_| phone.another(&studio)).collect();
    assert!(phone.line.closed(), "a device has eight connections");
    let other = others.last_mut().unwrap();
    until("the session to be detached", || {
        let sessions = other.status().sessions;
        sessions.len() == 1 && sessions[0].terminal_id == terminal && !sessions[0].attached
    });
    assert!(other.attach(&terminal, 0, &token).unwrap()["attached"].is_object());
}

#[test]
fn a_takeover_tells_the_old_connection_and_nothing_more_reaches_it() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    let mut second = phone.another(&studio);
    second.attach(&terminal, 0, &token).unwrap();
    assert_eq!(
        phone.closed(&terminal),
        (TerminalEndReason::TakenOver, None)
    );
    assert_eq!(phone.input(&terminal, 1, b"x"), Err(GONE.into()));
    assert_eq!(phone.ack(&terminal, 0), Err(GONE.into()));
    let resize = json!({"type": "terminal_resize", "terminal_id": terminal, "cols": 90,
                        "rows": 30});
    assert_eq!(phone.call(resize), Err(GONE.into()));
    second.typed(&terminal, 1, "echo sec''ond\n");
    second.read_until(0, "second");
    assert!(phone.next_within(Duration::from_millis(200)).is_none());
    // And back again, with the old one's `taken_over` before the answer.
    phone.attach(&terminal, 0, &token).unwrap();
    phone.seen = phone.line.received.len();
    assert_eq!(
        second.closed(&terminal),
        (TerminalEndReason::TakenOver, None)
    );
    phone.read_until(0, "second");
    // Closing works on any connection of the device.
    second.ok(json!({"type": "terminal_close", "terminal_id": terminal}));
    assert_eq!(phone.closed(&terminal), (TerminalEndReason::Closed, None));
}

// Ending.

#[test]
fn an_exit_gives_its_status_and_what_was_printed_before() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    phone.typed(&terminal, 1, "echo las''t words; sleep 0.2; exit 3\n");
    phone.read_until(0, "last words");
    assert_eq!(
        phone.closed(&terminal),
        (TerminalEndReason::Exited, Some(3))
    );
    assert_eq!(phone.input(&terminal, 2, b"x"), Err(GONE.into()));
    let record = &history(&studio).sessions[0];
    assert_eq!(record.terminal_id, terminal);
    assert_eq!(record.reason, Some(TerminalEndReason::Exited));
    assert_eq!(record.exit_status, Some(3));
    assert_eq!(record.bytes_in, 37);
    assert!(record.closed_at.is_some() && record.bytes_out > 10);
    // One attached when it ended is not remembered.
    assert_eq!(phone.attach_signed(&studio, &terminal, 0), Err(GONE.into()));
}

#[test]
fn an_ending_while_away_is_remembered_for_ten_minutes() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    let script = "while [ ! -e go ]; do sleep 0.02; done; exit 4\n";
    phone.typed(&terminal, 1, script);
    phone.drop_line(&studio, &terminal);
    std::fs::write(studio.home().join("go"), "").unwrap();
    until("the exit", || phone.status().sessions.is_empty());
    let ended = Ok(json!({"ended": {"reason": "exited", "exit_status": 4}}));
    assert_eq!(phone.attach(&terminal, 0, &token), ended);
    let mut other = Phone::allowed(&studio, "iPad");
    assert_eq!(other.attach_signed(&studio, &terminal, 0), Err(GONE.into()));
    studio.pass(5 * MINUTE);
    assert_eq!(phone.attach(&terminal, 0, &token), face_id_needed());
    assert_eq!(phone.attach_signed(&studio, &terminal, 0), ended);
    assert!(phone.next_within(Duration::from_millis(200)).is_none());
    studio.pass(5 * MINUTE);
    assert_eq!(phone.attach_signed(&studio, &terminal, 0), Err(GONE.into()));
}

#[test]
fn a_terminal_away_too_long_ends_and_nothing_attaches_to_it() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (first, _) = phone.open(&studio);
    let (second, _) = phone.open(&studio);
    phone.drop_line(&studio, &first);
    phone.drop_line(&studio, &second);
    let ends_at = phone.status().sessions[0].ends_at.unwrap();
    let now = studio.clock.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(ends_at - now, 10 * 60 * 1000);
    studio.pass(10 * MINUTE - MOMENT);
    phone.attach_signed(&studio, &first, 0).unwrap();
    studio.pass(MOMENT);
    // No tick has come since, perhaps: the attach itself ends it first.
    let ended = Ok(json!({"ended": {"reason": "away_too_long", "exit_status": null}}));
    assert_eq!(phone.attach_signed(&studio, &second, 0), ended);
    studio.pass(60 * MINUTE);
    let status = phone.status();
    assert_eq!(status.sessions.len(), 1, "an attached one lives on");
    assert!(status.sessions[0].attached && status.sessions[0].ends_at.is_none());
}

#[test]
fn a_detached_terminal_outlives_its_network_but_not_its_ten_minutes() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, token) = phone.open(&studio);
    phone.drop_line(&studio, &terminal);
    network(&studio, "127.0.0.1/32", false);
    studio.pass(10 * MINUTE - MOMENT);
    let sessions = phone.status().sessions;
    assert_eq!(sessions.len(), 1, "it lives on");
    assert_eq!(sessions[0].terminal_id, terminal);
    let refused = Err("Connect to your VPN to use Terminal on Studio Mac".to_owned());
    assert_eq!(phone.attach(&terminal, 0, &token), refused);
    studio.pass(MOMENT);
    assert!(phone.status().sessions.is_empty());
    let ended = history(&studio).sessions[0].reason;
    assert_eq!(ended, Some(TerminalEndReason::AwayTooLong));
}

#[test]
fn a_shell_killed_by_a_signal_gives_128_and_the_signal() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    phone.typed(&terminal, 1, "kill -KILL $$\n");
    let ended = phone.closed(&terminal);
    assert_eq!(ended, (TerminalEndReason::Exited, Some(128 + 9)));
}

#[test]
fn a_tick_alone_ends_a_terminal_away_too_long() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    phone.drop_line(&studio, &terminal);
    studio.pass(10 * MINUTE);
    until("a tick", || {
        history_in_store(&studio) == Some("away_too_long".into())
    });
}

/// How the last terminal ended, read past the host so that asking does not end it.
fn history_in_store(studio: &Studio) -> Option<String> {
    let store = studio.data.path().join("workspace.sqlite3");
    let db = rusqlite::Connection::open(store).unwrap();
    db.query_row("SELECT reason FROM terminal_sessions", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn the_host_stopping_tells_every_terminal_and_ends_its_shell() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    phone.typed(&terminal, 1, "echo $$ >pid; mv pid shell\n");
    let file = studio.home().join("shell");
    until("the shell", || file.exists());
    studio.service.shutdown();
    assert_eq!(phone.closed(&terminal), (TerminalEndReason::HostQuit, None));
    assert_ended(&file);
    assert_eq!(history_in_store(&studio), Some("host_quit".into()));
}

/// Waits until the process whose id the file holds is gone.
fn assert_ended(file: &Path) {
    let pid = std::fs::read_to_string(file).unwrap().trim().parse();
    let pid: libc::pid_t = pid.unwrap();
    // SAFETY: signal 0 only asks whether it is there.
    until("the shell to end", || unsafe { libc::kill(pid, 0) } != 0);
}

/// What the human at the host, or at another device, does to end a device's terminals.
#[test]
fn every_revoke_ends_the_running_session() {
    type Revoke = fn(&Studio, &KeyPair);
    let revokes: [(&str, Revoke); 4] = [
        ("off", |studio, device| {
            let off = json!({"type": "terminal_disable", "device_id": device.id()});
            studio.host(command(off)).unwrap();
        }),
        ("View only", |studio, device| {
            studio.level(device, AccessLevel::ViewOnly);
        }),
        ("Remove", |studio, device| {
            let remove = json!({"type": "remove_device", "device_id": device.id()});
            studio.host(command(remove)).unwrap();
        }),
        ("remote access off", |studio, _| {
            let off = json!({"type": "set_remote_access", "enabled": false});
            studio.host(command(off)).unwrap();
        }),
    ];
    for (name, revoke) in revokes {
        let studio = studio();
        let mut phone = Phone::allowed(&studio, "iPhone");
        let (terminal, _) = phone.open(&studio);
        phone.typed(&terminal, 1, "echo $$ >pid; mv pid shell\n");
        let file = studio.home().join("shell");
        until("the shell", || file.exists());
        revoke(&studio, &phone.device);
        assert_ended(&file);
        let record = history(&studio).sessions.remove(0);
        assert_eq!(record.reason, Some(TerminalEndReason::Revoked), "{name}");
        if name == "off" {
            assert_eq!(phone.closed(&terminal), (TerminalEndReason::Revoked, None));
        } else {
            assert!(phone.line.closed(), "{name}");
        }
    }
}

/// A damaged store, as something else may have left it.
const DAMAGES: [(&str, &str); 4] = [
    (
        "tables dropped",
        "DROP TABLE terminal_keys; DROP TABLE terminal_networks;",
    ),
    (
        "columns renamed",
        "ALTER TABLE terminal_keys RENAME COLUMN tag TO was_tag;
         ALTER TABLE terminal_networks RENAME COLUMN tag TO was_tag;",
    ),
    (
        "row removed",
        "PRAGMA foreign_keys = OFF; CREATE TABLE moved AS SELECT * FROM devices;
         DELETE FROM devices WHERE name = 'iPhone';",
    ),
    (
        "row unreadable",
        "UPDATE devices SET paired_at = 'x' WHERE name = 'iPhone';",
    ),
];

#[test]
fn a_damaged_store_does_not_keep_access_from_being_taken_away() {
    type Take = fn(&Studio, &mut Phone, &mut Phone, &str) -> Result<Value, String>;
    let takes: [(&str, Take); 8] = [
        ("stop", |studio, _, _, terminal| {
            let stop = json!({"type": "terminal_stop", "terminal_id": terminal});
            studio.host(command(stop))
        }),
        ("disable", |studio, phone, _, _| {
            let id = phone.device.id();
            studio.host(command(
                json!({"type": "terminal_disable", "device_id": id}),
            ))
        }),
        ("View only", |studio, phone, _, _| {
            let (device_id, level) = (phone.device.id(), AccessLevel::ViewOnly);
            studio.host(Command::SetDeviceLevel { device_id, level })
        }),
        ("Remove", |studio, phone, _, _| {
            let device_id = phone.device.id();
            studio.host(Command::RemoveDevice { device_id })
        }),
        ("network", |studio, _, _, _| {
            let (network, allowed) = ("127.0.0.1/32".into(), false);
            studio.host(Command::TerminalSetNetwork { network, allowed })
        }),
        ("another device", |_, phone, mac, _| {
            let id = phone.device.id();
            mac.call(json!({"type": "terminal_turn_off", "device_id": id, "terminal_id": null}))
        }),
        ("forget", |_, phone, _, _| {
            phone.call(json!({"type": "terminal_forget"}))
        }),
        ("close", |_, phone, _, terminal| {
            phone.call(json!({"type": "terminal_close", "terminal_id": terminal}))
        }),
    ];
    for (damage, sql) in DAMAGES {
        for (name, take) in takes {
            let what = format!("{name}, {damage}");
            let studio = studio();
            let mut phone = Phone::allowed(&studio, "iPhone");
            let mut mac = Phone::pair(&studio, "MacBook");
            let (terminal, _) = phone.open(&studio);
            phone.typed(&terminal, 1, "echo $$ >pid; mv pid shell\n");
            let file = studio.home().join("shell");
            until("the shell", || file.exists());
            store(&studio).execute_batch(sql).unwrap();
            let id = phone.device.id();
            let listed = access(&studio).devices;
            let listed = listed.iter().find(|device| device.device_id == id);
            let listed = listed.unwrap_or_else(|| panic!("{what}: not listed"));
            assert_eq!(listed.sessions.len(), 1, "{what}");
            assert_eq!(listed.sessions[0].summary.terminal_id, terminal, "{what}");
            let devices = mac.ok(json!({"type": "terminal_devices"})).to_string();
            assert!(devices.contains(&terminal), "{what}: {devices}");

            let answer = take(&studio, &mut phone, &mut mac, &terminal);

            let open = access(&studio).devices;
            assert!(
                open.iter().all(|device| device.sessions.is_empty()),
                "{what}: {answer:?}"
            );
            assert_ended(&file);
            let keys_gone = damage == "tables dropped";
            let deletes_key = ["disable", "another device", "forget"].contains(&name);
            let error = answer.err();
            match (name, damage) {
                // With its row goes any key it had, so Remove has nothing to report.
                _ if keys_gone && (deletes_key || name == "View only") => {
                    let error = error.unwrap_or_else(|| panic!("{what}: says nothing"));
                    assert!(error.contains("terminal_keys"), "{what}: {error}");
                }
                ("network", "tables dropped") => assert!(error.is_some(), "{what}"),
                ("stop" | "another device" | "network", _) | (_, "columns renamed") => {
                    assert_eq!(error, None, "{what}");
                }
                _ => {}
            }
            let stored: Option<String> = store(&studio)
                .query_row("SELECT level FROM devices WHERE id = ?1", [&id], |row| {
                    row.get(0)
                })
                .ok();
            if damage != "row removed" && name == "View only" {
                assert_eq!(stored.as_deref(), Some("view_only"), "{what}");
            }
            if name == "Remove" {
                assert_eq!(stored, None, "{what}");
            }
            if ["View only", "Remove"].contains(&name) {
                assert!(phone.line.closed(), "{what}");
            }
        }
    }
}

#[test]
fn a_terminal_of_a_device_that_is_gone_is_ended_by_its_name_on_record() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    store(&studio).execute_batch(DAMAGES[2].1).unwrap();
    let short = &phone.device.id()[..8];
    let listed = access(&studio).devices;
    assert_eq!((listed[0].name.as_str(), listed[0].enabled), (short, false));
    assert_eq!(listed[0].level, AccessLevel::ViewOnly);
    let stop = json!({"type": "terminal_stop", "terminal_id": terminal});
    studio.host(command(stop)).unwrap();
    let change = history(&studio).changes.remove(0);
    assert_eq!(change.kind, TerminalChangeKind::Stopped);
    assert_eq!(change.device_name.as_deref(), Some(short));
    let disable = json!({"type": "terminal_disable", "device_id": "no such device"});
    let refused = studio.host(command(disable));
    assert_eq!(refused, Err("No paired device has that id".into()));
}

#[test]
fn a_network_that_cannot_be_read_ends_a_terminal_still_starting() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let hold = studio.home().join("hold");
    std::fs::write(&hold, "").unwrap();
    let nonce = phone.nonce();
    let signature = phone.signature(&studio, TERMINAL_OPEN, &nonce, "");
    let id = phone.line.send(command(
        json!({"type": "terminal_open", "nonce": BASE64.encode(nonce),
                       "signature": signature, "cols": 80, "rows": 24}),
    ));
    let holding = studio.home().join("holding");
    until("the shell to start", || holding.exists());
    store(&studio).execute_batch(DAMAGES[1].1).unwrap();
    network(&studio, "10.0.0.0/8", false);
    std::fs::remove_file(hold).unwrap();
    assert_eq!(phone.answer(&id)["error"], GONE);
}

#[test]
fn view_only_under_a_lock_ends_the_shell_and_holds_no_one_else() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let mut mac = Phone::pair(&studio, "MacBook");
    let (terminal, _) = phone.open(&studio);
    phone.typed(&terminal, 1, "echo $$ >pid; mv pid shell\n");
    let file = studio.home().join("shell");
    until("the shell", || file.exists());
    let locked = store(&studio);
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    let (device_id, level) = (phone.device.id(), AccessLevel::ViewOnly);
    let sent = Instant::now();
    let answer = (studio.service)
        .request(Command::SetDeviceLevel { device_id, level })
        .unwrap();
    mac.ok(json!({"type": "terminal_status"}));
    let answered = sent.elapsed();
    assert!(answered < Duration::from_millis(1500), "{answered:?}");
    assert_ended(&file);
    let ended = sent.elapsed();
    assert!(ended < Duration::from_millis(1800), "{ended:?}");
    assert!(answer.recv_blocking().unwrap().is_err());

    // It connects again under the level it still has, until the host's own next try lowers it.
    phone.line = studio
        .connect(&phone.device)
        .unwrap_or_else(|e| panic!("{e}"));
    locked.execute_batch("ROLLBACK").unwrap();
    let lowered = || {
        let devices = studio.devices();
        let device = devices.iter().find(|d| d.id == phone.device.id());
        device.unwrap().level == AccessLevel::ViewOnly
    };
    until("the next try", lowered);
    assert!(sent.elapsed() > Duration::from_secs(4), "every 5 seconds");
    assert!(phone.line.closed());
    let record = &history(&studio).sessions[0];
    assert_eq!(record.reason, Some(TerminalEndReason::Revoked));
}

#[test]
fn remote_access_off_voids_every_code_and_request() {
    let studio = studio();
    let mut asked = Phone::pair(&studio, "iPhone");
    let mut shown = Phone::pair(&studio, "iPad");
    let secret = setup_code(&studio, &asked.device);
    let key = asked.face.public_key();
    asked.offer(&studio, &secret, &key);
    let unused = setup_code(&studio, &shown.device);
    studio.pass(SETTLE);
    let off = || Command::SetRemoteAccess { enabled: false };
    studio.host(off()).unwrap();
    assert!(access(&studio).devices.iter().all(|d| d.setup.is_none()));
    let allow = |phone: &Phone| allow_now(&studio, &phone.device, &phone.face.id());
    let refused = Err("Turn on remote access first".to_owned());
    assert_eq!(allow(&asked), refused);
    let open = json!({"type": "terminal_enroll_open", "device_id": asked.device.id()});
    assert_eq!(studio.host(command(open)), refused);
    let kinds: Vec<_> = history(&studio).changes.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [TerminalChangeKind::Withdrawn], "the one that asked");

    studio.on();
    assert!(allow(&asked).unwrap_err().contains("no longer waiting"));
    for (phone, secret) in [(&mut asked, secret), (&mut shown, unused)] {
        phone.line = studio.connect(&phone.device).unwrap();
        let key = phone.face.public_key();
        let refused = phone.try_offer(&studio, &secret, &key).unwrap_err();
        assert!(refused.contains("no longer works"), "{refused}");
        assert!(allow_now(&studio, &phone.device, &phone.face.id()).is_err());
        assert!(!phone.status().enabled);
    }
}

#[test]
fn a_revoke_beats_an_open_and_an_attach_on_their_way() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let off = || command(json!({"type": "terminal_disable", "device_id": phone.device.id()}));
    let off = off();
    std::fs::write(studio.home().join("hold"), "").unwrap();
    let nonce = phone.nonce();
    let signature = phone.signature(&studio, "open", &nonce, "");
    let open = command(json!({
        "type": "terminal_open", "nonce": BASE64.encode(&nonce), "signature": signature,
        "cols": 80, "rows": 24,
    }));
    let asked = phone.line.send(open);
    until("the shell to be starting", || {
        studio.home().join("holding").exists()
    });
    // Nothing waits for the shell to start.
    studio.host(off.clone()).unwrap();
    std::fs::remove_file(studio.home().join("hold")).unwrap();
    let reply = loop {
        let message: Value = phone.line.socket.receive().unwrap();
        if message["id"] == asked.as_str() {
            break message;
        }
    };
    assert_eq!(reply["error"], GONE, "{reply}");
    assert!(access(&studio).devices[0].sessions.is_empty());
    assert!(
        history(&studio).sessions.is_empty(),
        "it was never a terminal"
    );

    // An attach sent before a revoke and one after: neither finds anything once it ran.
    let _ = std::fs::remove_file(studio.home().join("holding"));
    phone.enrol(&studio);
    let (terminal, token) = phone.open(&studio);
    phone.drop_line(&studio, &terminal);
    let attach = json!({"type": "terminal_attach", "terminal_id": terminal, "from": 0,
                        "cols": 80, "rows": 24, "resume_token": token});
    let before = phone.line.send(command(attach.clone()));
    studio.host(off).unwrap();
    let off = "Terminal is off for this device. Allow it on Studio Mac";
    assert_eq!(phone.call(attach), Err(off.to_owned()));
    assert!(access(&studio).devices[0].sessions.is_empty());
    let answer = phone.answer(&before);
    if answer["result"]["attached"].is_object() {
        // It came first, and was then revoked.
        assert_eq!(phone.closed(&terminal), (TerminalEndReason::Revoked, None));
    } else {
        assert_eq!(answer["error"], off, "{answer}");
    }
}

#[test]
fn a_command_from_before_remote_access_went_off_does_not_run_once_it_is_on_again() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let nonce = phone.nonce();
    let signature = phone.signature(&studio, "open", &nonce, "");
    let store = studio.data.path().join("workspace.sqlite3");
    let db = rusqlite::Connection::open(store).unwrap();
    // The host waits for the store, so what comes meanwhile queues behind.
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let message = send("m", &studio.coordinator);
    let mut waiting = vec![studio.service.request(message).unwrap()];
    for enabled in [false, true] {
        let set = json!({"type": "set_remote_access", "enabled": enabled});
        waiting.push(studio.service.request(command(set)).unwrap());
    }
    phone.line.send(command(json!({
        "type": "terminal_open", "nonce": BASE64.encode(&nonce), "signature": signature,
        "cols": 80, "rows": 24,
    })));
    std::thread::sleep(Duration::from_millis(500));
    assert!(waiting.iter().all(|reply| reply.is_empty()), "all of it");
    db.execute_batch("COMMIT").unwrap();
    for reply in waiting {
        reply.recv_blocking().unwrap().unwrap();
    }
    phone.line = studio.connect(&phone.device).unwrap();
    phone.seen = 0;
    // It would have started by now: this one does.
    let (terminal, _) = phone.open(&studio);
    let opened: Vec<_> = (history(&studio).sessions.into_iter())
        .map(|session| session.terminal_id)
        .collect();
    assert_eq!(opened, [terminal]);
}

#[test]
fn a_turn_off_already_read_runs_though_its_connection_has_closed_since() {
    let studio = studio();
    let phone = Phone::allowed(&studio, "iPhone");
    let mut mac = Phone::pair(&studio, "MacBook");
    let store = studio.data.path().join("workspace.sqlite3");
    let db = rusqlite::Connection::open(store).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let waiting = (studio.service)
        .request(send("m", &studio.coordinator))
        .unwrap();
    mac.line.send(command(json!({
        "type": "terminal_turn_off", "device_id": phone.device.id(), "terminal_id": null,
    })));
    // Its request is read, and then its connection goes, while the host waits for the store.
    std::thread::sleep(Duration::from_millis(250));
    drop(mac);
    std::thread::sleep(Duration::from_millis(250));
    assert!(waiting.is_empty(), "the host waits");
    db.execute_batch("COMMIT").unwrap();
    until("the turn-off", || {
        !access(&studio).devices.iter().any(|device| device.enabled)
    });
}

#[test]
fn a_terminal_still_starting_ends_with_its_network_and_counts_toward_the_limits() {
    let studio = studio();
    let mut phones: Vec<_> = ["a", "b", "c"]
        .map(|name| Phone::allowed(&studio, name))
        .into();
    let full = Err("Close another terminal first".to_owned());
    std::fs::write(studio.home().join("hold"), "").unwrap();
    let start = |phone: &mut Phone| {
        let nonce = phone.nonce();
        let signature = phone.signature(&studio, "open", &nonce, "");
        phone.line.send(command(json!({
            "type": "terminal_open", "nonce": BASE64.encode(nonce), "signature": signature,
            "cols": 80, "rows": 24,
        })))
    };
    let mut asked = vec![];
    for (phone, count) in [(0, 2), (1, 2)] {
        for _ in 0..count {
            asked.push((phone, start(&mut phones[phone])));
        }
        assert_eq!(phones[phone].try_open(&studio), full, "two on a device");
    }
    assert_eq!(phones[2].try_open(&studio), full, "four on the host");

    network(&studio, "10.0.0.0/8", true);
    network(&studio, "127.0.0.1/32", false);
    std::fs::remove_file(studio.home().join("hold")).unwrap();
    for (phone, id) in asked {
        let reply = phones[phone].answer(&id);
        assert_eq!(reply["error"], GONE, "{reply}");
    }
    assert!(history(&studio).sessions.is_empty());
}

#[test]
fn a_stop_at_the_host_ends_one_terminal() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    let (kept, _) = phone.open(&studio);
    let [device] = &access(&studio).devices[..] else {
        panic!("one device")
    };
    assert_eq!(device.sessions.len(), 2);
    assert_eq!(device.sessions[0].address.as_deref(), Some("127.0.0.1"));
    let stop = json!({"type": "terminal_stop", "terminal_id": terminal});
    studio.host(command(stop.clone())).unwrap();
    assert_eq!(phone.closed(&terminal), (TerminalEndReason::Stopped, None));
    assert_eq!(studio.host(command(stop)), Err(GONE.into()));
    assert_eq!(phone.status().sessions[0].terminal_id, kept);
    let change = &history(&studio).changes[0];
    assert_eq!(
        (change.kind, &change.by),
        (TerminalChangeKind::Stopped, &None)
    );
}

#[test]
fn another_control_device_may_cut_one_off_and_the_inbox_says_so() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let mut mac = Phone::pair(&studio, "MacBook");
    dismiss_notes(&studio);
    assert!(notes(&studio).is_empty());
    let (terminal, token) = phone.open(&studio);
    let (second, _) = phone.open(&studio);
    let [opened] = &notes(&studio)[..] else {
        panic!("one note, the last in place of the first")
    };
    assert_eq!(
        (opened.device_name.as_str(), &opened.turned_off_by),
        ("iPhone", &None)
    );
    assert_eq!(opened.kind, TerminalChangeKind::Opened);
    assert_eq!(opened.short_id, phone.device.id()[..8]);

    let devices = mac.ok(json!({"type": "terminal_devices"}));
    let devices: TerminalDevices = serde_json::from_value(devices).unwrap();
    let listed = devices.devices.iter().find(|d| d.name == "iPhone").unwrap();
    assert!(listed.enabled && listed.sessions.len() == 2);
    let stop = |terminal: Value| json!({"type": "terminal_turn_off", "device_id": phone.device.id(), "terminal_id": terminal});
    let (stop_one, turn_off) = (stop(json!(terminal)), stop(Value::Null));
    let of_another = json!({"type": "terminal_turn_off", "device_id": mac.device.id(),
                            "terminal_id": terminal});
    assert_eq!(mac.call(of_another), Err(GONE.into()));
    mac.ok(stop_one);
    assert_eq!(phone.closed(&terminal), (TerminalEndReason::Stopped, None));
    mac.ok(turn_off.clone());
    assert_eq!(phone.closed(&second), (TerminalEndReason::Revoked, None));
    assert!(phone.attach(&second, 0, &token).is_err());
    let status = phone.status();
    assert!(!status.enabled && status.key_id.is_none());

    let turned_off: Vec<_> = (notes(&studio).into_iter())
        .filter_map(|note| Some((note.turned_off_by?, note.device_name)))
        .collect();
    assert_eq!(turned_off, [("MacBook".to_owned(), "iPhone".to_owned())]);
    let changes = history(&studio).changes;
    let by: Vec<_> = changes
        .iter()
        .map(|c| (c.kind, c.by_name.as_deref()))
        .collect();
    use TerminalChangeKind::*;
    assert_eq!(
        by,
        [
            (TurnedOff, Some("MacBook")),
            (Stopped, Some("MacBook")),
            (KeyAllowed, None),
            (NetworkAdded, None)
        ]
    );
    // Again, with nothing to turn off, records nothing.
    mac.ok(turn_off);
    assert_eq!(history(&studio).changes.len(), 4);
    dismiss_notes(&studio);
    assert!(notes(&studio).is_empty());
}

#[test]
fn a_device_has_two_terminals_and_the_host_four() {
    let studio = studio();
    let mut phones: Vec<_> = ["a", "b", "c"]
        .map(|name| Phone::allowed(&studio, name))
        .into();
    let full = Err("Close another terminal first".to_owned());
    let (first, _) = phones[0].open(&studio);
    phones[0].open(&studio);
    assert_eq!(phones[0].try_open(&studio), full);
    phones[1].open(&studio);
    phones[1].open(&studio);
    assert_eq!(phones[2].try_open(&studio), full);
    phones[0].ok(json!({"type": "terminal_close", "terminal_id": first}));
    until("its shell to end", || phones[2].try_open(&studio).is_ok());
    assert_eq!(phones[0].try_open(&studio), full);
}

#[test]
fn a_terminal_whose_shell_is_still_ending_counts_toward_the_limits() {
    let studio = studio();
    std::fs::create_dir_all(studio.home()).unwrap();
    std::fs::write(
        studio.home().join(".profile"),
        "trap '' HUP; exec /bin/sleep 60\n",
    )
    .unwrap();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (first, _) = phone.open(&studio);
    phone.open(&studio);
    phone.ok(json!({"type": "terminal_close", "terminal_id": first}));
    let full = Err("Close another terminal first".to_owned());
    assert_eq!(phone.try_open(&studio), full, "its shell has not ended");
    let ended = Duration::from_secs(20);
    until_within(ended, "its shell to be ended", || {
        phone.try_open(&studio).is_ok()
    });
}

#[test]
fn pairing_a_device_again_takes_its_terminal_away() {
    let studio = studio();
    let mut phone = Phone::allowed(&studio, "iPhone");
    let (terminal, _) = phone.open(&studio);
    studio.pair(&phone.device, "iPhone");
    assert_eq!(phone.closed(&terminal), (TerminalEndReason::Revoked, None));
    assert!(!phone.status().enabled);
}

// What it leaves behind.

/// How `text` shows in the base64 of something it starts at an offset that leaves `at` when
/// divided by 3, whatever is around it.
fn base64_within(text: &str, at: usize) -> Vec<u8> {
    let encoded = BASE64.encode([vec![0; at], text.into()].concat());
    // The characters that also hold what is before or after it are left off.
    let first = (at * 8).div_ceil(6);
    let last = (at + text.len()) * 8 / 6;
    encoded.as_bytes()[first..last].to_vec()
}

#[test]
fn what_is_typed_and_printed_is_in_no_event_snapshot_store_or_log() {
    let log = tempfile::NamedTempFile::new().unwrap();
    // The host's log is this process's standard error, which nextest gives each test alone.
    // SAFETY: both descriptors are open.
    let kept = unsafe { libc::dup(2) };
    unsafe { libc::dup2(std::os::fd::AsRawFd::as_raw_fd(log.as_file()), 2) };
    let studio = studio();
    let listener = listen(&studio);
    let mut app = Local::connect(&studio, Some("secret"), &["terminal"]);
    app.call(json!({"type": "subscribe", "after": null}))
        .unwrap();
    // Nothing would be found in a log that is not caught, as under plain `cargo test`.
    std::thread::spawn(|| eprintln!("a line of the host's log"))
        .join()
        .unwrap();
    let mut phone = Phone::pair(&studio, "iPhone");
    let mut watcher = Phone::pair(&studio, "MacBook");
    watcher.ok(json!({"type": "subscribe", "after": null}));
    network(&studio, "127.0.0.1/32", true);
    let setup_secret = setup_code(&studio, &phone.device);
    let face = phone.face.public_key();
    phone.offer(&studio, &setup_secret, &face);
    allow(&studio, &phone.device, &phone.face.id()).unwrap();
    let nonce = phone.nonce();
    let signature = phone.signature(&studio, "open", &nonce, "");
    let opened = phone.open_with(&nonce, &signature).unwrap();
    let [terminal, token] = ["terminal_id", "resume_token"]
        .map(|field| opened["opened"][field].as_str().unwrap().to_owned());
    let typed = "stty -echo; echo typed-mar''ker; nosuchmar''ker\n";
    phone.typed(&terminal, 1, typed);
    phone.read_until(0, "typed-marker");
    // Errors of every kind, with the marker where they could quote it.
    let gap = phone.input(&terminal, 9, b"typed-marker");
    assert_eq!(gap, Err("Input before that is missing".into()));
    let unknown = phone.input("typed-marker", 1, b"typed-marker");
    assert_eq!(unknown, Err(GONE.into()));
    let garbled = json!({"version": 2, "id": "x", "command": {
        "type": "terminal_input", "terminal_id": terminal, "seq": "typed-marker", "bytes": 1}});
    phone.line.socket.send(&garbled).unwrap();
    let answer: Value = phone.line.socket.receive().unwrap();
    assert_eq!(answer["error"], "Invalid terminal command");
    phone.ok(json!({"type": "terminal_close", "terminal_id": terminal}));
    phone.closed(&terminal);
    watcher.ok(json!({"type": "snapshot"}));
    watcher.ok(json!({"type": "terminal_devices"}));
    for command in [
        json!({"type": "snapshot"}),
        json!({"type": "terminal_access"}),
        json!({"type": "terminal_history"}),
    ] {
        app.call(command).unwrap();
    }
    let events = app.events_within(Duration::from_millis(300));
    drop(listener);
    studio.service.shutdown();
    unsafe { libc::dup2(kept, 2) };

    assert!(
        app.received.contains("\"kind\":\"terminal\"") || events.contains(&"terminal".into()),
        "the app is told of changes"
    );
    let mut secrets = vec![token.clone().into_bytes(), signature.clone().into_bytes()];
    secrets.extend([&token, &signature].map(|text| BASE64.decode(text).unwrap()));
    for bytes in [&nonce, &setup_secret] {
        let hex = workspace_core::pairing::hex(bytes);
        secrets.extend([
            bytes.clone(),
            BASE64.encode(bytes).into_bytes(),
            hex.into_bytes(),
        ]);
    }
    for marker in [
        "typed-marker",
        "nosuchmarker",
        "typed-mar''ker",
        "nosuchmar''ker",
    ] {
        secrets.push(marker.into());
        secrets.extend((0..3).map(|at| base64_within(marker, at)));
    }
    // The way to find it has to find it: in what was typed, as the request line held it.
    let line = BASE64.encode(typed).into_bytes();
    assert!(secrets.iter().any(|secret| holds(&line, secret)));
    let nowhere = |what: &str, bytes: &[u8]| {
        for secret in &secrets {
            assert!(
                !holds(bytes, secret),
                "{what} holds {}",
                String::from_utf8_lossy(secret)
            );
        }
    };
    let log = std::fs::read(log.path()).unwrap();
    assert!(
        holds(&log, b"a line of the host's log"),
        "run it with nextest"
    );
    nowhere("the app's connection", app.received.as_bytes());
    nowhere(
        "another device's connection",
        watcher.line.received.join("\n").as_bytes(),
    );
    nowhere("the log", &log);
    let mut folders = vec![studio.data.path().to_path_buf()];
    let mut files = 0;
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path == studio.home() {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.is_file() {
                files += 1;
                nowhere(&path.display().to_string(), &std::fs::read(&path).unwrap());
            }
        }
    }
    assert!(files > 1);
}

/// The notes and events a client from before terminals can read, as it had them.
#[derive(Debug, serde::Deserialize)]
#[serde(tag = "note", rename_all = "snake_case")]
enum OlderNote {
    Paused,
    SkillQuestion,
    Held,
    HeldEntry,
    Alert,
    ScanStopped,
    Issue,
    Conflict,
    DevicePaired,
}
#[derive(Debug, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum OlderEvent {
    State,
    Steps,
    Progress,
    Usage,
    Attention,
    Resync,
}

/// Reads every message as a client from before terminals does.
fn read_as_older<'a>(messages: impl IntoIterator<Item = &'a str>) {
    let (mut snapshots, mut events) = (0, 0);
    for message in messages {
        let value: Value = serde_json::from_str(message).unwrap();
        if let Some(event) = value.get("event") {
            events += 1;
            serde_json::from_value::<OlderEvent>(event.clone())
                .unwrap_or_else(|error| panic!("{error}: {message}"));
        }
        if let Some(notes) = value["result"].get("workspace_notes") {
            snapshots += 1;
            serde_json::from_value::<Vec<OlderNote>>(notes.clone())
                .unwrap_or_else(|error| panic!("{error}: {notes}"));
        }
    }
    assert!(snapshots > 0 && events > 0, "there was something to read");
}

#[test]
fn a_client_from_before_terminals_reads_everything_it_is_sent() {
    let studio = studio();
    let _listener = listen(&studio);
    let mut older = Local::connect(&studio, Some("secret"), &[]);
    let mut app = Local::connect(&studio, Some("secret"), &["terminal"]);
    let mut phone = Phone::allowed(&studio, "iPhone");
    let mut mac = Phone::pair(&studio, "MacBook");
    let subscribe = || json!({"type": "subscribe", "after": null});
    older.call(subscribe()).unwrap();
    mac.ok(subscribe());
    let snapshot = || json!({"type": "snapshot"});
    let (_, _) = phone.open(&studio);
    mac.ok(
        json!({"type": "terminal_turn_off", "device_id": phone.device.id(),
                  "terminal_id": null}),
    );
    assert_eq!(notes(&studio).len(), 4, "there are notes to leave out");

    older.call(snapshot()).unwrap();
    older.events_within(Duration::from_millis(300));
    read_as_older(older.received.lines());
    mac.ok(snapshot());
    mac.next_within(Duration::from_millis(300));
    read_as_older(mac.line.received.iter().map(String::as_str));
    // One that says it knows them gets them, at the host and from a device.
    let held = |snapshot: Value| {
        let notes = snapshot["workspace_notes"].as_array().unwrap().clone();
        notes.iter().filter(|n| n["note"] == "terminal").count()
    };
    assert_eq!(held(app.call(snapshot()).unwrap()), 4);
    mac.line = studio.connect_listing(&mac.device, &["terminal"]).unwrap();
    assert_eq!(held(mac.ok(snapshot())), 4);
}

#[test]
fn only_the_app_that_knows_the_event_is_told_a_terminal_changed() {
    let studio = studio();
    let _listener = listen(&studio);
    let mut app = Local::connect(&studio, Some("secret"), &["terminal"]);
    let mut older = Local::connect(&studio, Some("secret"), &[]);
    let mut stranger = Local::connect(&studio, None, &["terminal"]);
    for local in [&mut app, &mut older, &mut stranger] {
        local
            .call(json!({"type": "subscribe", "after": null}))
            .unwrap();
    }
    let mut phone = Phone::pair(&studio, "iPhone");
    phone.ok(json!({"type": "subscribe", "after": null}));
    network(&studio, "127.0.0.1/32", true);
    phone.enrol(&studio);
    phone.open(&studio);
    let time = Duration::from_millis(300);
    assert!(app.events_within(time).contains(&"terminal".into()));
    let noted = |received: &str| -> Vec<Value> {
        let events = received.lines().map(|line| -> Value {
            let message: Value = serde_json::from_str(line).unwrap();
            message["event"]["noted"].clone()
        });
        let noted = events.filter_map(|noted| noted.as_array().cloned());
        noted.flatten().collect()
    };
    let expected = ["network_added", "key_allowed", "opened"];
    assert_eq!(noted(&app.received), expected, "each note, by kind, once");
    app.received.clear();
    let mut mac = Phone::pair(&studio, "MacBook");
    mac.ok(
        json!({"type": "terminal_turn_off", "device_id": phone.device.id(),
                  "terminal_id": null}),
    );
    plant_key(&studio, &phone.device.id(), &phone.face.public_key(), None);
    access(&studio);
    app.events_within(time);
    assert_eq!(noted(&app.received), ["turned_off", "not_allowed"]);
    for local in [&mut older, &mut stranger] {
        assert!(!local.events_within(time).contains(&"terminal".into()));
    }
    let kind = "\"kind\":\"terminal\"";
    assert!(!phone.line.received.iter().any(|m| m.contains(kind)));
}
