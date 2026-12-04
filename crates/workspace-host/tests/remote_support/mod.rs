//! A host in this process with remote access, and paired devices that drive it over the
//! network on this Mac, for the remote-access tests.
#![allow(dead_code)]
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use workspace_core::{
    login_shell::LoginShell,
    pairing::KeyPair,
    remote_client::{self, PairedHost, RemoteError, RemoteSocket},
    *,
};
use workspace_host::{Host, control, remote, service::Service, terminal};

/// Points both providers at a missing binary, so a message the host delivers starts no real
/// agent, whatever this Mac has signed in.
pub fn no_providers() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: every test sets the same values here before its host starts, and the first holds
    // the others back until it has.
    ONCE.call_once(|| unsafe {
        std::env::set_var("WORKSPACE_CLAUDE_BIN", "/nonexistent/claude");
        std::env::set_var("WORKSPACE_CODEX_BIN", "/nonexistent/codex");
    });
}

/// The host's own limits, with no wait between wrong pairing tries, so tests do not wait it out.
pub const LIMITS: remote::Limits = remote::Limits {
    hello: Duration::from_secs(30),
    collect: Duration::from_secs(60),
    wrong_try: Duration::ZERO,
    turn: Duration::from_secs(30),
};

/// What the host advertises: its name, port and TXT fields, while it advertises.
pub type Advertised = Arc<Mutex<Option<(String, u16, Vec<(String, String)>)>>>;

pub struct Recorder(Advertised);
impl remote::Advertiser for Recorder {
    fn advertise(&mut self, name: &str, port: u16, txt: &[(&str, &str)]) -> anyhow::Result<()> {
        let txt = txt.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        *self.0.lock().unwrap() = Some((name.into(), port, txt.collect()));
        Ok(())
    }
    fn withdraw(&mut self) {
        *self.0.lock().unwrap() = None;
    }
}

/// A plain shell in a home folder of its own. While the folder has a file `hold`, it waits.
fn test_shell(home: &Path) -> anyhow::Result<LoginShell> {
    if home.join("hold").exists() {
        std::fs::write(home.join("holding"), "")?;
        while home.join("hold").exists() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    Ok(LoginShell::new("/bin/dash", home, "tester"))
}

/// A host named Studio Mac with a fixed key, a clock the test moves and a recorded
/// advertisement, and one project whose coordinator takes no turns and has asked the human one
/// question.
pub struct Studio {
    pub data: tempfile::TempDir,
    pub service: Service,
    pub key: KeyPair,
    pub clock: Arc<AtomicI64>,
    /// In milliseconds.
    pub uptime: Arc<AtomicU64>,
    pub advertised: Advertised,
    pub coordinator: String,
    /// While set, the host's own key cannot be read.
    pub keyless: Arc<AtomicBool>,
    /// How often that was asked for.
    pub key_reads: Arc<AtomicU64>,
}
impl Studio {
    pub fn start(port: u16) -> Self {
        Self::start_within(port, LIMITS)
    }
    pub fn start_within(port: u16, limits: remote::Limits) -> Self {
        Self::start_with(port, limits, true)
    }
    /// A host without terminals, as a release is.
    pub fn without_terminals() -> Self {
        Self::start_with(0, LIMITS, false)
    }
    /// A host with terminals if this build has them.
    pub fn as_built() -> Self {
        let options = remote::Options::default();
        Self::start_with(0, LIMITS, options.terminal.on)
    }
    fn start_with(port: u16, limits: remote::Limits, terminals: bool) -> Self {
        no_providers();
        let data = tempfile::tempdir().unwrap();
        let mut host = Host::open_set_up(data.path()).unwrap();
        host.set_workspaces_dir(data.path().join("workspaces").to_str().unwrap())
            .unwrap();
        let project = host.create_project("Tide alerts").unwrap();
        host.set_live(&project.id, false).unwrap();
        let coordinator = (host.sessions().unwrap().into_iter())
            .find(|s| s.project_id == project.id)
            .unwrap()
            .id;
        host.request_attention(&coordinator, "host", "Merge", "Merge the alerts PR?", &[])
            .unwrap();
        drop(host);
        Self::within(data, port, coordinator, limits, terminals)
    }
    pub fn from(data: tempfile::TempDir, port: u16, coordinator: String) -> Self {
        Self::within(data, port, coordinator, LIMITS, true)
    }
    fn within(
        data: tempfile::TempDir,
        port: u16,
        coordinator: String,
        limits: remote::Limits,
        terminals: bool,
    ) -> Self {
        let key = KeyPair::generate().unwrap();
        let control = control::Options::default();
        Self::with_key(data, port, coordinator, limits, terminals, key, control)
    }
    /// A host whose own key is `key`.
    pub fn with_key(
        data: tempfile::TempDir,
        port: u16,
        coordinator: String,
        limits: remote::Limits,
        terminals: bool,
        key: KeyPair,
        control: control::Options,
    ) -> Self {
        let keyless = (Arc::default(), u64::MAX);
        Self::with_key_unless(
            data,
            port,
            coordinator,
            limits,
            terminals,
            key,
            control,
            keyless,
        )
    }
    /// `with_key`, whose key cannot be read while `keyless` is set, the first so many times.
    #[allow(clippy::too_many_arguments)]
    pub fn with_key_unless(
        data: tempfile::TempDir,
        port: u16,
        coordinator: String,
        limits: remote::Limits,
        terminals: bool,
        key: KeyPair,
        control: control::Options,
        (keyless, times): (Arc<AtomicBool>, u64),
    ) -> Self {
        let clock = Arc::new(AtomicI64::new(workspace_host::now()));
        let advertised = Advertised::default();
        let key_reads = Arc::new(AtomicU64::new(0));
        let uptime = Arc::new(AtomicU64::new(1_000_000));
        std::fs::create_dir_all(data.path().join("home")).unwrap();
        let options = remote::Options {
            port,
            key: Box::new({
                let (key, keyless) = (key.clone(), keyless.clone());
                let key_reads = key_reads.clone();
                move || {
                    let before = key_reads.fetch_add(1, Ordering::SeqCst);
                    let unreadable = keyless.load(Ordering::SeqCst) && before < times;
                    anyhow::ensure!(!unreadable, "The key cannot be read");
                    Ok(key.clone())
                }
            }),
            advertiser: Box::new(Recorder(advertised.clone())),
            name: Some("Studio Mac".into()),
            clock: Arc::new({
                let clock = clock.clone();
                move || clock.load(Ordering::Relaxed)
            }),
            binary: env!("CARGO_BIN_EXE_wiffletree-host").into(),
            limits,
            terminal: terminal::Options {
                on: terminals,
                uptime: Arc::new({
                    let uptime = uptime.clone();
                    move || Duration::from_millis(uptime.load(Ordering::SeqCst))
                }),
                shell: Arc::new({
                    let home = data.path().join("home");
                    move || test_shell(&home)
                }),
            },
            control,
        };
        let service = Service::start_with_disk(
            data.path().into(),
            env!("CARGO_BIN_EXE_wiffletree-host").into(),
            options,
            workspace_host::DiskRoots::isolated(data.path()),
        )
        .unwrap();
        Self {
            data,
            service,
            key,
            clock,
            uptime,
            advertised,
            coordinator,
            keyless,
            key_reads,
        }
    }
    /// Moves the clock deadlines are on.
    pub fn pass(&self, time: Duration) {
        (self.uptime).fetch_add(time.as_millis() as u64, Ordering::SeqCst);
    }
    /// The home folder of the terminals' shell.
    pub fn home(&self) -> PathBuf {
        self.data.path().join("home")
    }
    /// A command from the host itself.
    pub fn host(&self, command: Command) -> Result<Value, String> {
        let reply = self.service.request(command)?;
        reply.recv_blocking().map_err(|e| e.to_string())?
    }
    pub fn state(&self) -> RemoteAccess {
        serde_json::from_value(self.host(Command::RemoteAccess).unwrap()).unwrap()
    }
    /// Turns remote access on and returns the port.
    pub fn on(&self) -> u16 {
        self.host(Command::SetRemoteAccess { enabled: true })
            .unwrap();
        let state = self.state();
        state
            .port
            .unwrap_or_else(|| panic!("not listening: {:?}", state.error))
    }
    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.state().port.unwrap())
    }
    pub fn open_pairing(&self) -> String {
        let state: RemoteAccess =
            serde_json::from_value(self.host(Command::OpenPairing).unwrap()).unwrap();
        state.pairing.unwrap().code
    }
    /// Opens pairing mode and reads its QR code, pointed at this Mac's loopback address: the
    /// listener serves it as it serves the LAN addresses the code lists.
    pub fn open_qr(&self) -> PairingQr {
        self.open_pairing();
        self.qr()
    }
    pub fn qr(&self) -> PairingQr {
        let mut qr: PairingQr =
            serde_json::from_value(self.host(Command::PairingQr).unwrap()).unwrap();
        qr.payload.addresses = vec!["127.0.0.1".into()];
        qr
    }
    /// Pairs `device` through pairing mode opened at the host.
    pub fn pair(&self, device: &KeyPair, name: &str) -> PairedHost {
        let code = self.open_pairing();
        remote_client::pair(&self.address(), &code, device, name).unwrap()
    }
    pub fn connect(&self, device: &KeyPair) -> Result<Connection, RemoteError> {
        self.connect_listing(device, &[])
    }
    /// Connects as a client whose `Hello` lists `capabilities`.
    pub fn connect_listing(
        &self,
        device: &KeyPair,
        capabilities: &[&str],
    ) -> Result<Connection, RemoteError> {
        let mut client = self.connect_silently(device)?;
        client.hello(capabilities);
        Ok(client)
    }
    /// A connection that has not sent `Hello`.
    pub fn connect_silently(&self, device: &KeyPair) -> Result<Connection, RemoteError> {
        let socket = remote_client::connect(&self.address(), &self.key.public_key(), device)?;
        Ok(Connection {
            socket,
            asked: 0,
            received: vec![],
            capabilities: vec![],
        })
    }
    pub fn devices(&self) -> Vec<PairedDevice> {
        self.state().devices
    }
    pub fn level(&self, device: &KeyPair, level: AccessLevel) {
        self.host(Command::SetDeviceLevel {
            device_id: device.id(),
            level,
        })
        .unwrap();
    }
}

/// A paired device's connection after the challenge.
pub struct Connection {
    pub socket: RemoteSocket,
    asked: u64,
    /// Every message the host sent, as received.
    pub received: Vec<String>,
    /// What `Welcome` listed.
    pub capabilities: Vec<String>,
}
impl Connection {
    /// A connection over a socket past the challenge.
    pub fn over(socket: RemoteSocket) -> Self {
        let mut client = Self {
            socket,
            asked: 0,
            received: vec![],
            capabilities: vec![],
        };
        client.hello(&[]);
        client
    }
    fn hello(&mut self, capabilities: &[&str]) {
        self.try_hello_listing(capabilities).unwrap();
    }
    pub fn try_hello(&mut self) -> Result<(), RemoteError> {
        self.try_hello_listing(&[])
    }
    fn try_hello_listing(&mut self, capabilities: &[&str]) -> Result<(), RemoteError> {
        let hello = HelloLine {
            hello: Hello {
                protocols: [PROTOCOL_VERSION, PROTOCOL_VERSION],
                app_version: "test".into(),
                client: workspace_core::Client {
                    name: "Wiffletree".into(),
                    kind: "desktop".into(),
                },
                capabilities: capabilities.iter().map(|c| c.to_string()).collect(),
                credential: None,
            },
        };
        self.socket.send(&hello)?;
        let answer: HelloAnswer = self.socket.receive()?;
        let HelloAnswer::Welcome(welcome) = answer else {
            panic!("{answer:?}")
        };
        self.capabilities = welcome.capabilities;
        Ok(())
    }
    pub fn send(&mut self, command: Command) -> String {
        self.asked += 1;
        let id = format!("r{}", self.asked);
        let request = Request {
            version: PROTOCOL_VERSION,
            id: id.clone(),
            command,
        };
        self.socket.send(&request).unwrap();
        id
    }
    /// The reply to `command`, skipping events.
    pub fn call(&mut self, command: Command) -> Result<Value, String> {
        let id = self.send(command);
        loop {
            let message: Value = self.socket.receive().map_err(|e| e.to_string())?;
            self.received.push(message.to_string());
            if message["id"] == id.as_str() {
                let response: Response = serde_json::from_value(message).unwrap();
                assert!(response.host_ms.is_some(), "every reply carries host_ms");
                return match response.error {
                    Some(error) => Err(error),
                    None => Ok(response.result.unwrap_or(Value::Null)),
                };
            }
        }
    }
    /// Whether a read waits for `time` at most: macOS refuses that for a socket its peer has
    /// shut down, where a read waits for nothing.
    pub fn set_read_timeout(&mut self, time: Option<Duration>) -> bool {
        let stream = &self.socket.socket.get_mut().sock;
        match stream.set_read_timeout(time) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => false,
            Err(e) => panic!("{e}"),
        }
    }
    /// Whether the host has closed the connection.
    pub fn closed(&mut self) -> bool {
        if !self.set_read_timeout(Some(Duration::from_secs(5))) {
            return true;
        }
        loop {
            match self.socket.socket.read() {
                Ok(tungstenite::Message::Close(_)) => return true,
                Ok(_) => continue,
                Err(tungstenite::Error::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    return false;
                }
                Err(_) => return true,
            }
        }
    }
}

pub fn send(id: &str, recipient: &str) -> Command {
    Command::Send {
        id: id.into(),
        sender: None,
        recipient: recipient.into(),
        body: "Look at the alerts".into(),
        attachments: vec![],
        uploads: vec![],
    }
}

pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    until_within(Duration::from_secs(10), what, &mut done)
}
pub fn until_within(limit: Duration, what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
