//! Remote access: other paired devices drive this host over TLS and WebSocket while "Let other
//! devices use this Mac's Wiffletree" is on. The actor owns `Remote`; the listener's threads
//! reach the store only through the actor, with `ToActor`.
pub(crate) mod access;
#[cfg(target_os = "macos")]
pub mod bonjour;
pub(crate) mod devices;
mod held;
mod listener;
pub(crate) mod nonce;
mod pairing;
pub(crate) mod setup;
mod slots;
pub(crate) mod uploads;
pub mod uptime;
mod websocket;

use crate::control::{self, Control};
use crate::service::Requests;
use crate::socket::Outbox;
use crate::terminal;
use anyhow::{Context, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::{
    collections::HashSet,
    io::Read,
    net::{IpAddr, Ipv4Addr, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use workspace_core::{
    AccessLevel, Command, PAIRING_MS, Pairing, PairingQr, QR_SECRET_BYTES, QrPayload,
    login_shell::ShellSession, pairing::KeyPair,
};

type Reply = async_channel::Sender<std::result::Result<serde_json::Value, String>>;
/// The code of a refusal, set before the reply is sent, for the few that have one.
pub(crate) type RefusalCode = Arc<OnceLock<&'static str>>;
/// Milliseconds since the epoch, as the host's clock or a test's says.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// Publishes the host on the local network while remote access is on.
pub trait Advertiser: Send {
    /// Advertises `name` at `port` with `txt`, or replaces the TXT fields of the advertisement
    /// already made.
    fn advertise(&mut self, name: &str, port: u16, txt: &[(&str, &str)]) -> Result<()>;
    fn withdraw(&mut self);
}

/// The system's DNS-SD service.
#[cfg(target_os = "macos")]
#[derive(Default)]
pub struct Bonjour(Option<(u16, bonjour::Advertisement)>);
#[cfg(target_os = "macos")]
impl Advertiser for Bonjour {
    fn advertise(&mut self, name: &str, port: u16, txt: &[(&str, &str)]) -> Result<()> {
        let record = bonjour::txt_record(txt)?;
        match &self.0 {
            Some((advertised, advertisement)) if *advertised == port => {
                advertisement.update(&record)
            }
            _ => {
                self.0 = None;
                self.0 = Some((port, bonjour::Advertisement::register(name, port, &record)?));
                Ok(())
            }
        }
    }
    fn withdraw(&mut self) {
        self.0 = None;
    }
}

/// How this host's remote access runs.
pub struct Options {
    /// 47821, or `0` for any free port.
    pub port: u16,
    /// The host's long-term key, read the first time remote access is on.
    pub key: Box<dyn Fn() -> Result<KeyPair> + Send>,
    pub advertiser: Box<dyn Advertiser>,
    /// The name devices see; this Mac's computer name when `None`.
    pub name: Option<String>,
    pub clock: Clock,
    /// What `Welcome` names as the host's binary.
    pub binary: PathBuf,
    pub limits: Limits,
    pub terminal: terminal::Options,
    pub control: control::Options,
}
/// How long the host waits for a peer, and makes one wait.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// From the challenge to `Hello`.
    pub hello: Duration,
    /// How long a device that collects too little may keep replies waiting.
    pub collect: Duration,
    /// From an address's wrong pairing try to the next one checked from it.
    pub wrong_try: Duration,
    /// How long one request whose reply can be large may keep its device's others waiting.
    pub turn: Duration,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            hello: Duration::from_secs(30),
            collect: Duration::from_secs(60),
            wrong_try: Duration::from_secs(5),
            turn: Duration::from_secs(30),
        }
    }
}
impl Default for Options {
    /// A host whose key and advertising are not set up: turning remote access on fails.
    fn default() -> Self {
        Self {
            port: workspace_core::REMOTE_PORT,
            key: Box::new(|| anyhow::bail!("This host has no key for remote access")),
            advertiser: Box::new(NoAdvertiser),
            name: None,
            clock: Arc::new(crate::now),
            binary: PathBuf::new(),
            limits: Limits::default(),
            terminal: terminal::Options::default(),
            control: control::Options::default(),
        }
    }
}
/// Advertises nothing.
pub struct NoAdvertiser;
impl Advertiser for NoAdvertiser {
    fn advertise(&mut self, _: &str, _: u16, _: &[(&str, &str)]) -> Result<()> {
        Ok(())
    }
    fn withdraw(&mut self) {}
}

/// The connection of a device that signed the challenge on it.
pub(crate) struct DeviceConnection {
    pub(crate) id: u64,
    pub(crate) device: String,
    /// Where the connection comes from, as TCP has it.
    pub(crate) address: Ipv4Addr,
    pub(crate) outbox: Arc<dyn Outbox>,
    pub(crate) nonce: nonce::NonceSlot,
    /// Also set by the host's closing it, before its thread knows.
    closed: Arc<AtomicBool>,
}
impl DeviceConnection {
    pub(crate) fn new(id: u64, device: String, address: Ipv4Addr, outbox: Arc<dyn Outbox>) -> Self {
        Self {
            id,
            device,
            address,
            outbox,
            nonce: nonce::NonceSlot::default(),
            closed: Arc::default(),
        }
    }
    /// One whose messages go nowhere.
    #[cfg(test)]
    pub(crate) fn for_tests(id: u64, device: &str) -> Arc<Self> {
        struct Nowhere;
        impl Outbox for Nowhere {
            fn send(&self, _: Vec<u8>) -> Result<()> {
                Ok(())
            }
        }
        let outbox = Arc::new(Nowhere);
        Arc::new(Self::new(id, device.into(), Ipv4Addr::LOCALHOST, outbox))
    }
    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }
    /// Called before the actor is told, so a command of it still waiting there attaches nothing.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

/// Where a connection counts as coming from. One from any of this machine's `own` addresses was
/// made by a program on it, which is not on their networks, and so may any be while those cannot
/// be read.
fn caller(peer: Ipv4Addr, local: IpAddr, own: Option<Vec<Ipv4Addr>>) -> Ipv4Addr {
    let here = peer.is_loopback()
        || IpAddr::V4(peer) == local
        || own.is_none_or(|own| own.contains(&peer));
    match here {
        true => Ipv4Addr::LOCALHOST,
        false => peer,
    }
}

/// Where a connection just accepted counts as coming from.
fn caller_of(stream: &TcpStream) -> Result<Ipv4Addr> {
    let IpAddr::V4(peer) = stream.peer_addr()?.ip() else {
        anyhow::bail!("The listener accepts only IPv4 connections");
    };
    Ok(caller(peer, stream.local_addr()?.ip(), own_addresses()))
}

/// What the listener's threads tell the actor, which owns the store.
pub(crate) enum ToActor {
    /// A command from a paired device, run if its access level allows it.
    Command {
        connection: Arc<DeviceConnection>,
        command: Command,
        reply: Reply,
        /// Closes once the reply has been sent.
        sent: async_channel::Receiver<()>,
        code: RefusalCode,
    },
    /// The connection of a device closed.
    Closed { connection: u64 },
    /// A terminal's shell started, or did not.
    TerminalStarted {
        terminal: String,
        shell: Result<ShellSession>,
    },
    /// A terminal's shell ended by itself.
    TerminalExited {
        terminal: String,
        exit_status: Option<i32>,
    },
    /// Time passed while there were terminals.
    TerminalTick,
    /// A device answered the challenge: the actor checks the signature against the stored key
    /// and answers with the device's level, or `None` when the device is unknown or removed.
    Authenticate {
        device: String,
        signed: Vec<u8>,
        signature: Vec<u8>,
        reply: async_channel::Sender<Option<AccessLevel>>,
    },
    /// A pairing exchange confirmed: store the device with Control, and note in the Inbox that
    /// it paired when it did so by QR code.
    Paired {
        key: Vec<u8>,
        name: String,
        by_qr: bool,
        reply: async_channel::Sender<std::result::Result<(), String>>,
    },
    /// Pairing mode or the open connections changed on their own.
    Changed,
    /// A minute passed while listening, so the actor deletes uploads unused for an hour even
    /// when nothing else happens.
    Tick,
}

impl ToActor {
    /// The device that gave it, if it is a command.
    pub(crate) fn given_by(&self) -> Option<&str> {
        match self {
            Self::Command { connection, .. } => Some(&connection.device),
            _ => None,
        }
    }
}

/// Pairing mode while it is open. Exchanges run side by side, and their checks one at a time.
struct Mode {
    /// Tells this pairing mode from one opened after it, so an exchange begun under one can only
    /// complete under it.
    generation: u64,
    code: String,
    /// The QR code's one-time secret.
    secret: Vec<u8>,
    expires_at: i64,
    /// Each wrong try: the address it came from, and when.
    wrong: Vec<(IpAddr, Instant)>,
}

/// What the actor and the listener's threads share.
pub(crate) struct Shared {
    requests: Requests,
    binary: PathBuf,
    clock: Clock,
    pairing: Mutex<Option<Mode>>,
    connections: Mutex<slots::Slots>,
    held: held::Devices,
    limits: Limits,
    terminals_on: bool,
    next: AtomicU64,
    replying: Arc<AtomicUsize>,
    /// When a failed connection was last logged.
    logged: Mutex<Option<Instant>>,
}
/// How often a failed connection is logged, and how much of why.
const LOG_EVERY: Duration = Duration::from_secs(1);
const LOG_CHARACTERS: usize = 200;
impl Shared {
    fn now(&self) -> i64 {
        (self.clock)()
    }
    fn pairing(&self) -> std::sync::MutexGuard<'_, Option<Mode>> {
        self.pairing.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn connections(&self) -> std::sync::MutexGuard<'_, slots::Slots> {
        self.connections.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Logs why a connection failed, which can hold what the device sent.
    fn log_failure(&self, error: &anyhow::Error) {
        let mut logged = self.logged.lock().unwrap_or_else(|e| e.into_inner());
        if logged.is_some_and(|at| at.elapsed() < LOG_EVERY) {
            return;
        }
        *logged = Some(Instant::now());
        eprintln!("Remote connection: {}", loggable(error));
    }
    /// The tracked connection as a device's, which the host's closing it also closes.
    fn of_device(
        &self,
        id: u64,
        device: String,
        address: Ipv4Addr,
        outbox: Arc<dyn Outbox>,
    ) -> Result<DeviceConnection> {
        let mut connections = self.connections();
        let open = connections.get_mut(id).context("The connection closed")?;
        Ok(DeviceConnection {
            closed: open.closed.clone(),
            ..DeviceConnection::new(id, device, address, outbox)
        })
    }
    /// Names the device a connection says it is; see `slots::Open` for what that may decide.
    fn claim(&self, connection: u64, device: &str) {
        if let Some(open) = self.connections().get_mut(connection) {
            open.device = Some(device.into());
        }
    }
    /// Closes the connections `which` picks.
    fn close(&self, which: impl Fn(&slots::Open) -> bool) {
        for open in self.connections().values_mut().filter(|open| which(open)) {
            open.close();
        }
    }
    /// The devices shown as connected: those signed in.
    fn connected(&self) -> HashSet<String> {
        let connections = self.connections();
        connections
            .values()
            .filter_map(|open| open.signed_in().map(Into::into))
            .collect()
    }
    /// Pairing mode, closed first if its time is up.
    fn open_pairing(&self) -> std::sync::MutexGuard<'_, Option<Mode>> {
        let mut pairing = self.pairing();
        if pairing
            .as_ref()
            .is_some_and(|mode| self.now() >= mode.expires_at)
        {
            *pairing = None;
        }
        pairing
    }
}

/// The start of `error` on one line, with nothing a terminal would act on.
fn loggable(error: &anyhow::Error) -> String {
    let text: String = format!("{error:#}").chars().take(LOG_CHARACTERS).collect();
    text.escape_debug().to_string()
}

/// The key, name and port a listening host serves with.
pub(crate) struct Identity {
    pub key: KeyPair,
    pub name: String,
}

/// Remote access as the actor runs it.
pub(crate) struct Remote {
    options: Options,
    shared: Arc<Shared>,
    key: Option<KeyPair>,
    name: String,
    listening: Option<listener::Listening>,
    /// Why the host is not listening although remote access is on.
    error: Option<String>,
    /// The `pairing` TXT field last advertised.
    advertised_pairing: Option<bool>,
    tailscale: TailscaleName,
    pub(crate) control: Control,
}
impl Remote {
    pub(crate) fn new(options: Options, requests: Requests) -> Self {
        let name = options.name.clone().unwrap_or_else(computer_name);
        let shared = Arc::new(Shared {
            requests,
            binary: options.binary.clone(),
            clock: options.clock.clone(),
            pairing: Mutex::default(),
            connections: Mutex::default(),
            held: held::Devices::new(options.limits.turn),
            limits: options.limits,
            terminals_on: options.terminal.on,
            next: AtomicU64::new(1),
            replying: Arc::default(),
            logged: Mutex::default(),
        });
        Self {
            control: Control::new(options.control.clone()),
            options,
            shared,
            key: None,
            name,
            listening: None,
            error: None,
            advertised_pairing: None,
            tailscale: TailscaleName::default(),
        }
    }
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
    /// Listens and advertises while `enabled`; otherwise closes the listener, every remote
    /// connection and the advertisement, and pairing mode.
    pub(crate) fn apply(&mut self, enabled: bool) {
        if !enabled {
            self.listening = None;
            self.shared.close(|_| true);
            *self.shared.pairing() = None;
            self.options.advertiser.withdraw();
            self.advertised_pairing = None;
            self.error = None;
            return;
        }
        if self.listening.is_some() {
            return;
        }
        self.error = self.listen().err().map(|error| format!("{error:#}"));
    }
    /// The host does not listen, for want of its key, although remote access is on.
    pub(crate) fn cannot_listen(&mut self, error: &anyhow::Error) {
        self.error = Some(format!("{error:#}"));
    }
    /// Listens with the key that was read. To read it here would be to listen without having read
    /// the switch of Face ID for Control with it.
    fn listen(&mut self) -> Result<()> {
        let key = self.key().context("The host's key could not be read")?;
        let identity = Arc::new(Identity {
            key: key.clone(),
            name: self.name.clone(),
        });
        let listening = listener::listen(self.options.port, identity, self.shared.clone())?;
        self.listening = Some(listening);
        self.tailscale.refresh();
        self.advertise();
        Ok(())
    }
    /// Advertises the TXT fields as they are now, if they changed.
    fn advertise(&mut self) {
        let (Some(listening), Some(key)) = (&self.listening, &self.key) else {
            return;
        };
        let pairing = self.shared.open_pairing().is_some();
        if self.advertised_pairing == Some(pairing) {
            return;
        }
        let id = key.id();
        let fields = [
            ("id", workspace_core::pairing::short_id(&id)),
            ("name", self.name.as_str()),
            ("version", workspace_core::build_version()),
            ("pairing", if pairing { "1" } else { "0" }),
        ];
        match self
            .options
            .advertiser
            .advertise(&self.name, listening.port, &fields)
        {
            Ok(()) => self.advertised_pairing = Some(pairing),
            Err(error) => eprintln!("Remote access advertising: {error:#}"),
        }
    }
    /// Opens pairing mode with a new code and QR secret, replacing one already open.
    pub(crate) fn open_pairing(&mut self) -> Result<()> {
        anyhow::ensure!(
            self.listening.is_some(),
            "Turn on remote access before pairing a device"
        );
        let expires_at = self.shared.now() + PAIRING_MS;
        *self.shared.pairing() = Some(Mode {
            generation: self.shared.next.fetch_add(1, Ordering::Relaxed),
            code: new_code()?,
            secret: random_bytes(QR_SECRET_BYTES)?,
            expires_at,
            wrong: vec![],
        });
        self.tailscale.refresh();
        // The advertisement says pairing is off again once the time is up.
        let requests = self.shared.requests.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(PAIRING_MS as u64));
            let _ = requests.tell(ToActor::Changed);
        });
        self.advertise();
        Ok(())
    }
    pub(crate) fn close_pairing(&mut self) {
        *self.shared.pairing() = None;
        self.advertise();
    }
    /// Takes in a change pairing mode or the connections made on their own.
    pub(crate) fn refresh(&mut self) {
        self.advertise();
    }
    /// Closes every connection of the device, which reconnects under its new level, or not at
    /// all once removed.
    pub(crate) fn close_device(&self, device: &str) {
        self.shared
            .close(|open| open.device.as_deref() == Some(device));
    }
    pub(crate) fn close_connection(&self, connection: u64) {
        if let Some(open) = self.shared.connections().get_mut(connection) {
            open.close();
        }
    }
    pub(crate) fn pairing(&self) -> Option<Pairing> {
        self.shared.open_pairing().as_ref().map(|mode| Pairing {
            code: mode.code.clone(),
            expires_at: mode.expires_at,
        })
    }
    /// The QR code of the open pairing mode, with the Tailscale name as last read.
    pub(crate) fn pairing_qr(&self) -> Result<PairingQr> {
        let (secret, expires_at) = {
            let pairing = self.shared.open_pairing();
            let mode = pairing.as_ref().context("Pairing is not open")?;
            (mode.secret.clone(), mode.expires_at)
        };
        let (Some(key), Some(port)) = (&self.key, self.port()) else {
            anyhow::bail!("Turn on remote access before pairing a device");
        };
        Ok(PairingQr {
            payload: QrPayload {
                host_key: BASE64.encode(key.public_key()),
                host_name: self.name.clone(),
                addresses: qr_addresses(&ipv4_addresses(), self.tailscale.get()),
                port,
                secret: BASE64.encode(secret),
            },
            expires_at,
        })
    }
    pub(crate) fn connected(&self) -> HashSet<String> {
        self.shared.connected()
    }
    pub(crate) fn port(&self) -> Option<u16> {
        self.listening.as_ref().map(|l| l.port)
    }
    pub(crate) fn error(&self) -> Option<String> {
        self.error.clone()
    }
    /// The host's key, read from where it is kept the first time it is needed.
    pub(crate) fn read_key(&mut self) -> Result<&KeyPair> {
        if self.key.is_none() {
            self.key = Some((self.options.key)().context(workspace_core::HOST_KEY_UNREAD)?);
        }
        self.key.as_ref().context("The key was just read")
    }
    /// The host's key, once it was read.
    pub(crate) fn key(&self) -> Option<&KeyPair> {
        self.key.as_ref()
    }
    /// A tag this host alone makes over the fields, once it has read its key.
    pub(crate) fn tag(&self, label: &str, fields: &[&[u8]]) -> Option<Vec<u8>> {
        Some(self.key.as_ref()?.tag(label, fields))
    }
    pub(crate) fn host_id(&self) -> String {
        self.key.as_ref().map(KeyPair::id).unwrap_or_default()
    }
    /// The time as remote access counts it, for pairing mode and uploads.
    pub(crate) fn now(&self) -> i64 {
        self.shared.now()
    }
}
impl Drop for Remote {
    fn drop(&mut self) {
        self.apply(false);
    }
}

/// A random 4-digit code, each one equally likely.
fn new_code() -> Result<String> {
    let mut file = std::fs::File::open("/dev/urandom")?;
    loop {
        let mut bytes = [0u8; 2];
        file.read_exact(&mut bytes)?;
        let value = u16::from_be_bytes(bytes);
        // 65,536 is not a multiple of 10,000, so the top values are drawn again.
        if value < 60_000 {
            return Ok(format!("{:04}", value % 10_000));
        }
    }
}

pub(crate) fn random_bytes(count: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0u8; count];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// This Mac's name as the Sharing settings give it, or its host name.
fn computer_name() -> String {
    let named = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
    };
    named("/usr/sbin/scutil", &["--get", "ComputerName"])
        .or_else(|| named("/bin/hostname", &["-s"]))
        .unwrap_or_else(|| "This Mac".into())
}

/// Where devices can reach this Mac: its Bonjour name and its IPv4 addresses.
pub(crate) fn addresses() -> Vec<String> {
    let mut addresses = vec![];
    if let Ok(output) = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "LocalHostName"])
        .output()
        && output.status.success()
    {
        let name = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !name.is_empty() {
            addresses.push(format!("{name}.local"));
        }
    }
    addresses.extend(ipv4_addresses().iter().map(Ipv4Addr::to_string));
    addresses
}

/// What a QR code lists, best first: private LAN addresses, then Tailscale's, then the Tailscale
/// name. Others are left out, and so are IPv6 addresses, which the listener does not serve.
fn qr_addresses(ips: &[Ipv4Addr], tailscale_name: Option<String>) -> Vec<String> {
    let private = ips.iter().filter(|ip| ip.is_private());
    let tailscale = ips.iter().filter(|ip| is_tailscale(ip));
    (private.chain(tailscale).map(Ipv4Addr::to_string))
        .chain(tailscale_name)
        .collect()
}

/// Whether `ip` is in Tailscale's range, 100.64.0.0/10.
fn is_tailscale(ip: &Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    first == 100 && second & 0xc0 == 64
}

/// This Mac's MagicDNS name as last read, which the QR code lists. The Tailscale CLI can be slow
/// or hang, so it is read on a thread of its own, never on the actor's.
#[derive(Clone, Default)]
struct TailscaleName {
    name: Arc<Mutex<Option<String>>>,
    reading: Arc<AtomicBool>,
}
impl TailscaleName {
    /// Reads the name again, unless a read is still running; the last name stays meanwhile.
    fn refresh(&self) {
        if self.reading.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = self.clone();
        std::thread::spawn(move || {
            let name = tailscale_name();
            *this.name.lock().unwrap_or_else(|e| e.into_inner()) = name;
            this.reading.store(false, Ordering::Release);
        });
    }
    fn get(&self) -> Option<String> {
        self.name.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// This Mac's MagicDNS name, when the Tailscale CLI is installed and connected.
fn tailscale_name() -> Option<String> {
    // The App Store and standalone apps, Homebrew, and nix-darwin.
    const CLIS: [&str; 4] = [
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/opt/homebrew/bin/tailscale",
        "/usr/local/bin/tailscale",
        "/run/current-system/sw/bin/tailscale",
    ];
    let cli = CLIS.into_iter().find(|cli| Path::new(cli).exists())?;
    let output = std::process::Command::new(cli)
        .args(["status", "--json"])
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    magic_dns_name(&output.stdout)
}

/// `Self.DNSName` of `tailscale status --json`, without its final dot, while connected.
fn magic_dns_name(status: &[u8]) -> Option<String> {
    let status: serde_json::Value = serde_json::from_slice(status).ok()?;
    if status["BackendState"] != "Running" {
        return None;
    }
    let name = status["Self"]["DNSName"].as_str()?.trim_end_matches('.');
    (!name.is_empty()).then(|| name.to_owned())
}

/// This Mac's IPv4 addresses, other than loopback and link-local ones.
fn ipv4_addresses() -> Vec<Ipv4Addr> {
    let mut addresses = own_addresses().unwrap_or_default();
    addresses.retain(|ip| !ip.is_loopback() && !ip.is_link_local());
    addresses
}

/// Every IPv4 address of this machine, or `None` when they cannot be read.
fn own_addresses() -> Option<Vec<Ipv4Addr>> {
    let mut interfaces: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills the pointer with a list freed below.
    if unsafe { libc::getifaddrs(&mut interfaces) } != 0 {
        return None;
    }
    let mut addresses = vec![];
    let mut interface = interfaces;
    while !interface.is_null() {
        // SAFETY: a node of the list getifaddrs returned.
        let node = unsafe { &*interface };
        if !node.ifa_addr.is_null()
            && i32::from(unsafe { (*node.ifa_addr).sa_family }) == libc::AF_INET
        {
            // SAFETY: an AF_INET address is a `sockaddr_in`.
            let address = unsafe { &*(node.ifa_addr as *const libc::sockaddr_in) };
            addresses.push(Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)));
        }
        interface = node.ifa_next;
    }
    // SAFETY: the list getifaddrs returned, freed once.
    unsafe { libc::freeifaddrs(interfaces) };
    Some(addresses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_answering_while_the_host_stops_is_not_told_it_is_unpaired() {
        let key = KeyPair::generate().unwrap();
        let options = Options {
            port: 0,
            key: Box::new({
                let key = key.clone();
                move || Ok(key.clone())
            }),
            name: Some("Studio Mac".into()),
            ..Options::default()
        };
        let mut remote = Remote::new(options, Requests::stopped());
        remote.read_key().unwrap();
        remote.apply(true);
        let port = remote.listening.as_ref().unwrap().port;

        let device = KeyPair::generate().unwrap();
        let address = format!("127.0.0.1:{port}");
        match workspace_core::remote_client::connect(&address, &key.public_key(), &device) {
            Err(workspace_core::remote_client::RemoteError::Other(error)) => {
                assert_eq!(error.to_string(), "The host closed the connection");
            }
            Err(error) => panic!("A device the host could not check is told {error}"),
            Ok(_) => panic!("A host that has stopped accepted a device"),
        }
    }

    /// Whoever turns it on read the key first, and with it the switch of Face ID for Control.
    #[test]
    fn listening_reads_no_key_of_its_own() {
        let key = KeyPair::generate().unwrap();
        let options = Options {
            port: 0,
            key: Box::new(move || Ok(key.clone())),
            name: Some("Studio Mac".into()),
            ..Options::default()
        };
        let mut remote = Remote::new(options, Requests::stopped());
        remote.apply(true);
        assert!(remote.port().is_none() && remote.key().is_none());
        let error = remote.error().unwrap();
        assert_eq!(error, "The host's key could not be read");
    }

    #[test]
    fn the_listener_stops_though_nothing_can_connect_to_it() {
        let key = KeyPair::generate().unwrap();
        let options = Options {
            port: 0,
            key: Box::new(move || Ok(key.clone())),
            name: Some("Studio Mac".into()),
            ..Options::default()
        };
        let mut remote = Remote::new(options, Requests::stopped());
        remote.read_key().unwrap();
        remote.apply(true);
        let listening = remote.listening.as_mut().unwrap();
        let port = std::mem::replace(&mut listening.port, 0);
        let (stopped, stops) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            remote.apply(false);
            let _ = stopped.send(());
        });
        assert!(stops.recv_timeout(Duration::from_secs(20)).is_ok());
        assert!(std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
    }

    #[test]
    fn what_a_device_sent_is_cut_short_and_kept_on_one_line_in_the_log() {
        let sent = anyhow::anyhow!("bad: \n\u{1b}[2J{}", "a".repeat(100_000));
        let logged = loggable(&sent);
        assert!(logged.starts_with("bad: \\n\\u{1b}[2J"), "{logged}");
        assert!(logged.len() < 2 * LOG_CHARACTERS, "{}", logged.len());
    }

    /// A connection that passed the challenge as `device`, from the one listened for.
    fn connected(
        remote: &Remote,
        listener: &std::net::TcpListener,
        device: &str,
    ) -> DeviceConnection {
        let stream = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let shared = &remote.shared;
        let id = shared.next.fetch_add(1, Ordering::Relaxed);
        let address = Ipv4Addr::LOCALHOST;
        let added = (shared.connections()).add(id, address.into(), Arc::new(stream));
        assert!(added);
        shared.claim(id, device);
        let holder = slots::Holder::Device(device.into());
        assert!(shared.connections().advance(id, holder));
        let outbox = DeviceConnection::for_tests(id, device).outbox.clone();
        (shared.of_device(id, device.into(), address, outbox)).unwrap()
    }

    #[test]
    fn a_caller_at_this_machines_own_address_counts_as_loopback() {
        let [lan, other, vpn, loopback] =
            ["192.168.2.7", "192.168.2.8", "100.101.7.9", "127.0.0.3"]
                .map(|ip| ip.parse().unwrap());
        let here = Ipv4Addr::LOCALHOST;
        let from = |peer, own: &[Ipv4Addr]| caller(peer, IpAddr::V4(lan), Some(own.into()));
        assert_eq!(from(other, &[lan, vpn]), other);
        assert_eq!(from(lan, &[]), here, "the connection's own address");
        assert_eq!(from(vpn, &[lan, vpn]), here, "another of its addresses");
        assert_eq!(from(loopback, &[lan]), here);
        assert_eq!(caller(other, IpAddr::V4(lan), None), here, "unreadable");
    }

    #[test]
    fn a_program_that_binds_another_of_this_machines_addresses_counts_as_loopback() {
        use std::os::fd::FromRawFd;
        assert!(own_addresses().unwrap().contains(&Ipv4Addr::LOCALHOST));
        let (mut connections, mut checked) = (0, 0);
        // A machine with no network has no other address to bind.
        for own in ipv4_addresses() {
            let listener = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
            let address = |ip: Ipv4Addr, port: u16| {
                // SAFETY: all zeros is a `sockaddr_in`.
                let mut address: libc::sockaddr_in = unsafe { std::mem::zeroed() };
                address.sin_family = libc::AF_INET as libc::sa_family_t;
                address.sin_port = port.to_be();
                address.sin_addr.s_addr = u32::from(ip).to_be();
                address
            };
            let size = size_of::<libc::sockaddr_in>() as libc::socklen_t;
            // SAFETY: the socket is owned by the stream, and the addresses outlive the calls.
            let connected = unsafe {
                let socket = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
                let stream = TcpStream::from_raw_fd(socket);
                let from = address(own, 0);
                let to = address(Ipv4Addr::LOCALHOST, listener.local_addr().unwrap().port());
                let bound = libc::bind(socket, (&raw const from).cast(), size) == 0;
                (bound && libc::connect(socket, (&raw const to).cast(), size) == 0)
                    .then_some(stream)
            };
            // A tunnel's address may not reach loopback.
            let Some(_stream) = connected else { continue };
            let (accepted, peer) = listener.accept().unwrap();
            connections += 1;
            // Not always the one bound: Docker's masquerade rule, for one, rewrites its bridge's
            // to another of this machine's, which counts the same. Only loopback, which is also
            // the connection's own address, would count without the rule for those.
            if peer.ip().is_loopback() {
                continue;
            }
            assert_ne!(accepted.local_addr().unwrap().ip(), peer.ip());
            checked += 1;
            let address = caller_of(&accepted).unwrap();
            assert_eq!(address, Ipv4Addr::LOCALHOST, "{own}, seen as {peer}");
        }
        assert!(checked > 0 || connections == 0, "nothing was checked");
    }

    #[test]
    fn a_connection_that_makes_room_is_marked_closed_before_its_thread_knows() {
        let remote = Remote::new(Options::default(), Requests::stopped());
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let first = connected(&remote, &listener, "phone");
        let _others: Vec<_> = (0..8)
            .map(|_| connected(&remote, &listener, "phone"))
            .collect();
        assert!(first.is_closed());
    }

    #[test]
    fn closing_a_connection_marks_it_before_its_thread_knows() {
        let mut remote = Remote::new(Options::default(), Requests::stopped());
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let [removed, turned_off] = [(); 2].map(|()| connected(&remote, &listener, "phone"));
        assert!(!removed.is_closed());
        remote.shared.claim(removed.id, "another");
        remote.close_device("another");
        assert!(
            removed.is_closed() && !turned_off.is_closed(),
            "only that one"
        );
        remote.apply(false);
        assert!(turned_off.is_closed());
    }

    #[test]
    fn a_device_is_connected_once_it_has_signed_in() {
        let remote = Remote::new(Options::default(), Requests::stopped());
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let stream = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let shared = &remote.shared;
        let added = (shared.connections()).add(1, Ipv4Addr::LOCALHOST.into(), Arc::new(stream));
        assert!(added);
        shared.claim(1, "phone");
        assert!(remote.connected().is_empty(), "named only");
        let answering = slots::Holder::Answering(Ipv4Addr::LOCALHOST.into());
        assert!(shared.connections().advance(1, answering));
        assert!(remote.connected().is_empty(), "answering");
        let holder = slots::Holder::Device("phone".into());
        assert!(shared.connections().advance(1, holder));
        assert_eq!(remote.connected(), HashSet::from(["phone".to_owned()]));
    }

    #[test]
    fn codes_are_four_digits() {
        for _ in 0..50 {
            assert!(workspace_core::pairing::is_code(&new_code().unwrap()));
        }
    }

    #[test]
    fn a_qr_code_lists_lan_addresses_then_tailscale_then_its_name() {
        let ips = [
            "100.101.7.9",
            "203.0.113.4",
            "192.168.1.20",
            "100.128.0.1",
            "10.0.0.5",
        ]
        .map(|ip| ip.parse().unwrap());
        assert_eq!(
            qr_addresses(&ips, Some("studio.tail4c2e.ts.net".into())),
            [
                "192.168.1.20",
                "10.0.0.5",
                "100.101.7.9",
                "studio.tail4c2e.ts.net"
            ]
        );
        assert_eq!(qr_addresses(&ips[..1], None), ["100.101.7.9"]);
    }

    #[test]
    fn the_tailscale_name_is_read_only_while_connected() {
        let status = |state: &str| {
            format!(
                r#"{{"BackendState": "{state}", "Self": {{"DNSName": "studio.tail4c2e.ts.net."}}}}"#
            )
        };
        assert_eq!(
            magic_dns_name(status("Running").as_bytes()).as_deref(),
            Some("studio.tail4c2e.ts.net")
        );
        assert_eq!(magic_dns_name(status("Stopped").as_bytes()), None);
        assert_eq!(magic_dns_name(b"not json"), None);
    }
}
