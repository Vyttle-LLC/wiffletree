//! The app against a real host in this process, with a paired device that opens terminals over
//! the network on this Mac, in a plain shell in a scratch home folder.
use super::{Asks, TAG, open};
use crate::{
    Appearance, HostChoice, HostWindow, Hosts, MainShell, MainWindow, Preferences,
    bridge::{Bridge, RemoteName},
    hosts::{PairedHost, Remote},
    terminal_words::mark,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use gpui::{
    AppContext as _, Entity, Modifiers, SystemNotificationResponse, TestAppContext,
    VisualTestContext,
};
use gpui_component::{Root, WindowExt as _};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    io::{Read as _, Write as _},
    os::unix::net::UnixStream,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use workspace_core::{
    ask::Ask,
    login_shell::LoginShell,
    pairing::KeyPair,
    remote_client::{self, RemoteSocket},
    *,
};
use workspace_host::{Host, control, remote, service::Service, socket, terminal};

/// This Mac's host with remote access on, reached as the app reaches it.
pub(crate) struct Mac {
    data: tempfile::TempDir,
    key: KeyPair,
    credential: String,
    /// How far `pass` has moved the uptime, in milliseconds. It runs with the wall clock besides:
    /// held still, each answer's deadlines would be later than the last one's.
    passed: Arc<AtomicU64>,
    started: Instant,
    port: u16,
    running: Option<(Service, socket::Listener)>,
    line: Line,
    /// Whether the host's build has terminals, and whether the app's has.
    on: bool,
    pub(crate) app_on: bool,
    /// Whether the host's build sets Face ID for Control up.
    pub(crate) gate: bool,
    /// Whether reading the host's key fails, and how often that was tried.
    pub(crate) key_fails: Arc<AtomicBool>,
    pub(crate) key_reads: Arc<AtomicU64>,
    /// What the host calls itself from its next start on.
    pub(crate) name: String,
    pub(crate) bridge: Bridge,
}
/// The app's connection, which passes through here for a test to cut as a host's end does, and to
/// lose what the app asks or what it is answered. A new connection loses nothing.
#[derive(Clone, Default)]
struct Line {
    ends: Arc<Mutex<Vec<UnixStream>>>,
    loses: Arc<[AtomicBool; 2]>,
    /// The host is one from before Face ID for Control: it knows no `control_access`, and says so
    /// itself.
    before_face_id: Arc<AtomicBool>,
}
impl Line {
    /// The app's end of a new connection to `host`.
    fn through(&self, host: UnixStream) -> std::io::Result<UnixStream> {
        let (app, near) = UnixStream::pair()?;
        for loses in self.loses.iter() {
            loses.store(false, Ordering::SeqCst);
        }
        let ways = [(near.try_clone()?, host.try_clone()?), (host, near)];
        for (way, (from, to)) in ways.into_iter().enumerate() {
            self.ends.lock().unwrap().push(from.try_clone()?);
            let loses = self.loses.clone();
            let before = self.before_face_id.clone();
            let mut names = [*b"control_access", *b"unheard_access"];
            names.rotate_left(way);
            std::thread::spawn(move || pass(from, to, &loses[way], &before, names));
        }
        Ok(app)
    }
    fn cut(&self) {
        for end in self.ends.lock().unwrap().drain(..) {
            let _ = end.shutdown(std::net::Shutdown::Both);
        }
    }
}
fn pass(
    mut from: UnixStream,
    mut to: UnixStream,
    loses: &AtomicBool,
    before_face_id: &AtomicBool,
    [name, other]: [[u8; 14]; 2],
) {
    let mut bytes = [0; 16 * 1024];
    loop {
        let read = from.read(&mut bytes).unwrap_or(0);
        if before_face_id.load(Ordering::SeqCst) {
            let found = bytes[..read].windows(name.len()).position(|at| at == name);
            if let Some(at) = found {
                bytes[at..at + name.len()].copy_from_slice(&other);
            }
        }
        let lost = loses.load(Ordering::SeqCst);
        if read == 0 || (!lost && to.write_all(&bytes[..read]).is_err()) {
            break;
        }
    }
    for end in [from, to] {
        let _ = end.shutdown(std::net::Shutdown::Both);
    }
}
struct Running(Endpoint, Line);
impl Launch for Running {
    fn endpoint(&mut self, _: &AtomicBool) -> std::io::Result<Endpoint> {
        Ok(self.0.clone())
    }
    fn connect(&mut self, _: &AtomicBool) -> std::io::Result<(UnixStream, Option<String>)> {
        let host = UnixStream::connect(&self.0.socket)?;
        Ok((self.1.through(host)?, self.0.credential.clone()))
    }
}
impl Mac {
    pub(crate) fn start() -> Self {
        Self::start_with(|_| {})
    }
    pub(crate) fn start_with(prepare: impl FnOnce(&mut Host)) -> Self {
        let data = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let mut host = Host::open_set_up(data.path()).unwrap();
        let workspaces = data.path().join("workspaces");
        host.set_workspaces_dir(workspaces.to_str().unwrap())
            .unwrap();
        prepare(&mut host);
        drop(host);
        std::fs::create_dir(data.path().join("home")).unwrap();
        let mut mac = Self {
            data,
            key: KeyPair::generate().unwrap(),
            credential: new_credential().unwrap(),
            passed: Arc::new(AtomicU64::new(1_000_000)),
            started: Instant::now(),
            port: 0,
            running: None,
            line: Line::default(),
            on: true,
            app_on: true,
            gate: true,
            key_fails: Arc::default(),
            key_reads: Arc::default(),
            name: "Studio Mac".into(),
            bridge: Bridge::unavailable(String::new()),
        };
        mac.serve();
        let endpoint = Endpoint {
            socket: mac.data.path().join(SOCKET_FILE),
            credential: Some(mac.credential.clone()),
        };
        mac.bridge = Bridge::connect(Box::new(Running(endpoint, mac.line.clone())));
        let on = mac.ask(ask::set_remote_access(true));
        mac.port = on.port.expect("listening");
        mac.ask(ask::terminal_set_network("127.0.0.1/32".into(), true));
        mac
    }
    pub(crate) fn serve(&mut self) {
        let (key, passed, started) = (self.key.clone(), self.passed.clone(), self.started);
        let (fails, reads) = (self.key_fails.clone(), self.key_reads.clone());
        let home = self.data.path().join("home");
        let binary = std::env::current_exe().unwrap();
        let options = remote::Options {
            port: self.port,
            key: Box::new(move || {
                reads.fetch_add(1, Ordering::SeqCst);
                match fails.load(Ordering::SeqCst) {
                    true => Err(anyhow::anyhow!("The key cannot be read")),
                    false => Ok(key.clone()),
                }
            }),
            name: Some(self.name.clone()),
            binary: binary.clone(),
            control: control::Options {
                available: self.gate,
            },
            terminal: terminal::Options {
                on: self.on,
                uptime: Arc::new(move || {
                    started.elapsed() + Duration::from_millis(passed.load(Ordering::SeqCst))
                }),
                shell: Arc::new(move || Ok(LoginShell::new("/bin/dash", &home, "tester"))),
            },
            ..Default::default()
        };
        let disk = workspace_host::DiskRoots::isolated(self.data.path());
        let service =
            Service::start_with_disk(self.data.path().into(), binary.clone(), options, disk)
                .unwrap();
        let options = socket::Options {
            credential: self.credential.clone(),
            // SAFETY: getuid cannot fail.
            owner: unsafe { libc::getuid() },
            binary,
        };
        let listener = socket::listen(service.clone(), self.data.path(), options).unwrap();
        self.running = Some((service, listener));
    }
    pub(crate) fn stop(&mut self) {
        if let Some((service, listener)) = self.running.take() {
            service.shutdown();
            drop(listener);
        }
        self.cut();
    }
    /// Starts the host again, and the app after it, in a build without terminals.
    pub(crate) fn turn_off(&mut self) {
        self.stop();
        (self.on, self.app_on) = (false, false);
        self.serve();
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.bridge.ask_now(ask::terminal_access()).is_err() {
            assert!(Instant::now() < deadline, "the host did not come back");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    /// Drops the app's connection; it connects again by itself.
    pub(crate) fn cut(&self) {
        self.line.cut();
    }
    /// Loses what the app asks from now on, or what it is answered, until it connects again.
    pub(crate) fn lose(&self, asked: bool, answered: bool) {
        self.line.loses[0].store(asked, Ordering::SeqCst);
        self.line.loses[1].store(answered, Ordering::SeqCst);
    }
    /// Has the host be one from before Face ID for Control, or of now.
    pub(crate) fn be_before_face_id(&self, before: bool) {
        self.line.before_face_id.store(before, Ordering::SeqCst);
    }
    /// How many keys the store holds, read without the app's connection.
    pub(crate) fn keys_stored(&self) -> i64 {
        let store = rusqlite::Connection::open(self.path().join("workspace.sqlite3")).unwrap();
        store
            .query_row("SELECT count(*) FROM terminal_keys", [], |row| row.get(0))
            .unwrap()
    }
    /// A host with remote access on and no network of Terminal's, in a build whose app and host
    /// have no terminals, as a release's do not.
    pub(crate) fn without_terminals() -> Self {
        let mut mac = Self::start();
        mac.ask(ask::terminal_set_network("127.0.0.1/32".into(), false));
        mac.turn_off();
        mac
    }
    /// Starts the host again once `between` has changed what is stored, and waits for the app's
    /// connection.
    pub(crate) fn restart(&mut self, between: impl FnOnce(&Self)) {
        self.stop();
        between(self);
        self.serve();
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.bridge.ask_now(ask::remote_access()).is_err() {
            assert!(Instant::now() < deadline, "the host did not come back");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    /// Turns remote access off and on, which may listen on another port.
    pub(crate) fn turn_remote_access(&mut self, on: bool) {
        let remote = self.ask(ask::set_remote_access(on));
        self.port = remote.port.unwrap_or(self.port);
    }
    /// A paired device whose Face ID key for Control is in force.
    pub(crate) fn control_phone(&self, name: &str) -> Phone {
        let mut phone = self.paired(name);
        phone.offer_control(self);
        self.settle();
        self.ask(ask::control_allow(phone.device.id(), phone.face.id()));
        phone
    }
    /// The device's connection to this host as another Mac's app keeps one.
    pub(crate) fn bridge_of(&self, phone: &Phone) -> Bridge {
        let name = RemoteName {
            id: "away".into(),
            name: "Studio Mac".into(),
        };
        let launcher = remote_launch::RemoteLaunch::new(
            self.key.public_key(),
            phone.device.clone(),
            vec![self.address()],
            Box::new(Default::default),
        );
        Bridge::remote_host(name, launcher)
    }
    /// Holds the store's write lock until what it returns is dropped.
    pub(crate) fn lock_store(&self) -> rusqlite::Connection {
        let store = rusqlite::Connection::open(self.path().join("workspace.sqlite3")).unwrap();
        store.execute_batch("BEGIN IMMEDIATE").unwrap();
        store
    }
    /// What the one row of a query that gives a number says.
    pub(crate) fn count(&self, query: &str) -> i64 {
        let store = rusqlite::Connection::open(self.path().join("workspace.sqlite3")).unwrap();
        store.query_row(query, [], |row| row.get(0)).unwrap()
    }
    /// Moves the clock deadlines are on.
    pub(crate) fn pass(&self, time: Duration) {
        (self.passed).fetch_add(time.as_millis() as u64, Ordering::SeqCst);
    }
    /// Lets a request stand until it may be allowed.
    pub(crate) fn settle(&self) {
        self.pass(Duration::from_secs(6));
    }
    /// Has every read of the history fail.
    fn spoil_history(&self) {
        self.sql("ALTER TABLE terminal_changes RENAME TO gone");
    }
    /// Changes the store as another program would.
    pub(crate) fn sql(&self, statement: &str) {
        let store = rusqlite::Connection::open(self.path().join("workspace.sqlite3")).unwrap();
        store.pragma_update(None, "foreign_keys", false).unwrap();
        store.execute_batch(statement).unwrap();
    }
    pub(crate) fn path(&self) -> &std::path::Path {
        self.data.path()
    }
    pub(crate) fn ask<R: serde::de::DeserializeOwned>(&self, ask: Ask<R>) -> R {
        self.bridge.ask_now(ask).unwrap()
    }
    /// Asks, or says why it could not, such as while the connection is back on its way.
    pub(crate) fn try_ask<R: serde::de::DeserializeOwned>(&self, ask: Ask<R>) -> Result<R, String> {
        self.bridge.ask_now(ask)
    }
    /// A paired device that may use a terminal.
    pub(crate) fn phone(&self, name: &str) -> Phone {
        let mut phone = self.paired(name);
        phone.offer(self);
        self.settle();
        self.ask(ask::terminal_allow(phone.device.id(), phone.face.id()));
        phone
    }
    pub(crate) fn paired(&self, name: &str) -> Phone {
        let device = KeyPair::generate().unwrap();
        let code = self.ask(ask::open_pairing()).pairing.unwrap().code;
        remote_client::pair(&self.address(), &code, &device, name).unwrap();
        Phone {
            line: self.connect(&device),
            device,
            face: KeyPair::generate().unwrap(),
        }
    }
    fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
    fn connect(&self, device: &KeyPair) -> RemoteSocket {
        let mut line =
            remote_client::connect(&self.address(), &self.key.public_key(), device).unwrap();
        let hello = Hello {
            protocols: [PROTOCOL_VERSION, PROTOCOL_VERSION],
            app_version: "test".into(),
            client: Client {
                name: "Wiffletree".into(),
                kind: "ios".into(),
            },
            capabilities: vec![],
            credential: None,
        };
        line.send(&HelloLine { hello }).unwrap();
        let welcome: HelloAnswer = line.receive().unwrap();
        assert!(matches!(welcome, HelloAnswer::Welcome(_)), "{welcome:?}");
        line
    }
}
impl Drop for Mac {
    fn drop(&mut self) {
        self.bridge.shutdown();
        self.stop();
    }
}

/// A paired device with a Face ID key.
pub(crate) struct Phone {
    pub(crate) device: KeyPair,
    pub(crate) face: KeyPair,
    line: RemoteSocket,
}
impl Phone {
    fn call(&mut self, command: Value) -> Result<Value, String> {
        let id = new_id();
        let request = Request {
            version: PROTOCOL_VERSION,
            id: id.clone(),
            command: serde_json::from_value(command).unwrap(),
        };
        self.line.send(&request).map_err(|e| e.to_string())?;
        loop {
            let message: Value = self.line.receive().map_err(|e| e.to_string())?;
            if message["id"] == id.as_str() {
                let response: Response = serde_json::from_value(message).unwrap();
                return match response.error {
                    Some(error) => Err(error),
                    None => Ok(response.result.unwrap_or_default()),
                };
            }
        }
    }
    /// Scans a new code, shown for it, and offers its key.
    pub(crate) fn offer(&mut self, mac: &Mac) {
        let qr = mac.ask(ask::terminal_enroll_open(self.device.id()));
        let secret = BASE64.decode(qr.payload.terminal_secret).unwrap();
        self.offer_with(mac, &secret);
    }
    pub(crate) fn offer_with(&mut self, mac: &Mac, secret: &[u8]) -> Value {
        let key = self.face.public_key();
        let (host, device) = (mac.key.id(), self.device.id());
        let message = face_id::setup_message(TERMINAL_SETUP_LABEL, &key, &host, &device).unwrap();
        self.call(json!({
            "type": "terminal_enroll", "public_key": BASE64.encode(key),
            "proof": BASE64.encode(face_id::setup_proof(secret, &message)),
        }))
        .unwrap()
    }
    /// Scans a new code of Control's, shown for it, and offers its key.
    pub(crate) fn offer_control(&mut self, mac: &Mac) -> Vec<u8> {
        let qr = mac.ask(ask::control_enroll_open(self.device.id()));
        let secret = BASE64.decode(qr.payload.control_secret).unwrap();
        self.offer_control_with(mac, &secret);
        secret
    }
    pub(crate) fn offer_control_with(&mut self, mac: &Mac, secret: &[u8]) -> Value {
        let key = self.face.public_key();
        let (host, device) = (mac.key.id(), self.device.id());
        let message = face_id::setup_message(CONTROL_SETUP_LABEL, &key, &host, &device).unwrap();
        self.call(json!({
            "type": "control_enroll", "public_key": BASE64.encode(key),
            "proof": BASE64.encode(face_id::setup_proof(secret, &message)),
        }))
        .unwrap()
    }
    /// The same device, with a Face ID key for Control in force too.
    pub(crate) fn with_control_key(mut self, mac: &Mac) -> Self {
        self.face = KeyPair::generate().unwrap();
        self.offer_control(mac);
        mac.settle();
        mac.ask(ask::control_allow(self.device.id(), self.face.id()));
        self
    }
    /// Recovers with a code the human wrote down, with a new key.
    pub(crate) fn recover(&mut self, shown: &str) {
        self.face = KeyPair::generate().unwrap();
        let code = read_recovery_code(shown).unwrap();
        self.call(json!({
            "type": "control_recover", "code": BASE64.encode(code),
            "public_key": BASE64.encode(self.face.public_key()),
        }))
        .unwrap();
    }
    fn signed(&mut self, mac: &Mac, action: &str, terminal: &str) -> (String, String) {
        let nonce = self.call(json!({"type": "terminal_nonce"})).unwrap();
        let nonce = nonce["nonce"].as_str().unwrap().to_owned();
        let bytes = BASE64.decode(&nonce).unwrap();
        let (host, device) = (mac.key.id(), self.device.id());
        let message = face_id::signed_message(
            TERMINAL_SIGNATURE_LABEL,
            action,
            &bytes,
            &host,
            &device,
            terminal,
        );
        (nonce, BASE64.encode(self.face.sign(&message.unwrap())))
    }
    pub(crate) fn open(&mut self, mac: &Mac) -> String {
        let (nonce, signature) = self.signed(mac, "open", "");
        let opened = self.call(json!({
            "type": "terminal_open", "nonce": nonce, "signature": signature,
            "cols": 80, "rows": 24,
        }));
        let opened = opened.unwrap();
        opened["opened"]["terminal_id"].as_str().unwrap().to_owned()
    }
    fn close(&mut self, terminal: &str) {
        self.call(json!({"type": "terminal_close", "terminal_id": terminal}))
            .unwrap();
    }
    /// Drops the connection and connects again, attached to nothing.
    pub(crate) fn drop_line(&mut self, mac: &Mac) {
        self.line = mac.connect(&self.device);
    }
    fn attach(&mut self, mac: &Mac, terminal: &str) {
        let (nonce, signature) = self.signed(mac, "attach", terminal);
        let attached = self.call(json!({
            "type": "terminal_attach", "terminal_id": terminal, "from": 0, "cols": 80,
            "rows": 24, "nonce": nonce, "signature": signature,
        }));
        assert!(attached.unwrap()["attached"].is_object());
    }
}

/// Lets the app's work run until `done`. The host's answers come from other threads.
pub(crate) fn until(
    what: &str,
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
        // The app's clock keeps pace, so a refresh paced behind another one goes out.
        cx.executor().advance_clock(Duration::from_millis(10));
    }
}

/// What the app sets up before its window, with This Mac's host `mac` and a paired host that
/// does not answer.
pub(crate) fn set_up(mac: &Mac, home: &std::path::Path, cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        cx.set_app_identity("com.vyttle.wiffletree.test", "Wiffletree");
        gpui_component::init(cx);
        let mut preferences = Preferences::load(home);
        preferences.appearance = Appearance::Dark;
        cx.set_global(preferences);
        let mut hosts = Hosts::new(mac.bridge.clone(), &[], crate::browse::hosts());
        let name = RemoteName {
            id: "away".into(),
            name: "Travel Mac".into(),
        };
        hosts.remotes.push(Remote {
            paired: PairedHost {
                id: "away".into(),
                public_key: String::new(),
                name: name.name.clone(),
                addresses: vec![],
                last_seen: None,
            },
            bridge: Bridge::unreachable(name),
        });
        cx.set_global(hosts);
        cx.set_global(crate::attachment_chips::HostImages::new());
        cx.set_global(crate::staging::Staging::open(home));
        cx.set_global(crate::settings::DataFolder(home.into()));
        cx.set_global(crate::background::PendingUpdate::default());
        crate::disk_use::watch(cx);
        crate::boards_view::watch_tooltips(cx);
        cx.set_global(crate::themes::Themes::new(home.join("themes")));
        super::install_as(mac.app_on, mac.bridge.clone(), cx);
    });
}

/// The main window, as `open_main_window` makes it.
pub(crate) fn main_window<'a>(
    mac: &Mac,
    home: &std::path::Path,
    cx: &'a mut TestAppContext,
) -> (Entity<HostWindow>, &'a mut VisualTestContext) {
    set_up(mac, home, cx);
    host_window(cx)
}
/// The main window over the host that is selected.
pub(crate) fn host_window(cx: &mut TestAppContext) -> (Entity<HostWindow>, &mut VisualTestContext) {
    let mut shell = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        crate::terminal::watch_focus(window, cx);
        let view = cx.new(|cx| HostWindow::new(window, cx));
        cx.set_global(MainShell(Some(view.downgrade())));
        shell = Some(view.clone());
        Root::new(view, window, cx)
    });
    let held = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| super::access(cx).is_some() && super::history(cx).is_some())
    };
    until("the host's answer", cx, held);
    (shell.unwrap(), cx)
}

/// A local build has terminals, so no local test sees a release that has them by mistake: the
/// first half holds in any build and means something in a release's, and the second is read from
/// the source, which says `install` gives the constant and `main` calls nothing else.
#[gpui::test]
fn the_app_has_terminals_only_where_the_constant_says(cx: &mut TestAppContext) {
    cx.update(|cx| {
        super::install(Bridge::unavailable(String::new()), cx);
        assert_eq!(super::on(cx), TERMINALS_ON);
    });
    let source = include_str!("../terminal_access.rs");
    assert_eq!(source.matches("install_as(").count(), 2, "its own and one");
    assert!(source.contains("    install_as(TERMINALS_ON, bridge, cx);\n"));
    let main = include_str!("../main.rs");
    assert!(main.contains("terminal_access::install(bridge.clone(), cx);"));
}

#[gpui::test]
fn without_terminals_one_still_open_is_marked_and_can_be_stopped(cx: &mut TestAppContext) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    // The host that opened it still runs, and the app is a build without.
    mac.app_on = false;
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    assert!(!drawn("terminal-mark", cx));
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    click("stop-terminals", cx);
    await_mark(None, cx);
    assert!(!drawn("terminal-mark", cx));
}

fn marked(cx: &mut VisualTestContext) -> Option<String> {
    let mark = cx.update(|_, cx| mark(&open(cx)))?;
    Some(match mark.device {
        Some(device) => format!("{} {}", mark.words, device.name),
        None => mark.words,
    })
}
fn await_mark(expected: Option<&str>, cx: &mut VisualTestContext) {
    let what = format!("the mark to be {expected:?}");
    until(&what, cx, |cx| marked(cx).as_deref() == expected);
}
fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    draw(cx);
    cx.debug_bounds(selector).is_some()
}
pub(crate) fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}
pub(crate) fn click(selector: &'static str, cx: &mut VisualTestContext) {
    draw(cx);
    let bounds = cx.debug_bounds(selector);
    let bounds = bounds.unwrap_or_else(|| panic!("{selector} is not drawn"));
    cx.simulate_click(bounds.center(), Modifiers::default());
}
fn notices(cx: &mut VisualTestContext) -> Vec<gpui::SystemNotification> {
    cx.run_until_parked();
    cx.shown_system_notifications()
}

#[gpui::test]
fn the_mark_follows_open_away_reattach_and_end_and_each_open_is_noticed_once(
    cx: &mut TestAppContext,
) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("Michael’s \niPhone\u{202e}");
    let (_, cx) = main_window(&mac, home.path(), cx);
    assert!(!drawn("terminal-mark", cx), "nothing is open");

    let first = phone.open(&mac);
    let one = Some("Terminal open on Michael’s iPhone");
    await_mark(one, cx);
    assert!(drawn("terminal-mark", cx));
    until("its notice", cx, |cx| notices(cx).len() == 1);
    let notice = notices(cx).remove(0);
    let id = phone.device.id()[..8].to_owned();
    let opened = format!("Terminal opened from Michael’s iPhone ({id})");
    assert_eq!(notice.title.as_ref(), opened);
    let device = cx.update(|_, cx| open(cx)[0].device.clone());
    assert_eq!(device.id, id, "beside the name in the mark and its list");
    assert_eq!(notice.actions[0].label, "Stop");

    phone.drop_line(&mac);
    let away = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| open(cx).iter().any(|o| o.detail(0).contains("away")))
    };
    until("it to be away", cx, away);
    assert_eq!(marked(cx).as_deref(), one, "an away terminal is still open");
    phone.attach(&mac, &first);
    until("it to be attached", cx, |cx| !away(cx));
    assert_eq!(notices(cx).len(), 1, "a reattach is not an open");

    let second = phone.open(&mac);
    await_mark(Some("2 terminals open on Michael’s iPhone"), cx);
    let mut tablet = mac.phone("Kitchen iPad");
    let third = tablet.open(&mac);
    await_mark(Some("3 terminals open"), cx);
    until("their notices", cx, |cx| notices(cx).len() == 3);
    phone.close(&first);
    await_mark(Some("2 terminals open"), cx);
    phone.close(&second);
    await_mark(Some("Terminal open on Kitchen iPad"), cx);
    tablet.drop_line(&mac);
    until("it to be away", cx, away);
    mac.pass(Duration::from_secs(11 * 60));
    await_mark(None, cx);
    assert!(!drawn("terminal-mark", cx), "{third} was away too long");
    assert_eq!(notices(cx).len(), 3);
}

#[gpui::test]
fn one_open_before_the_app_is_marked_and_not_noticed_and_a_brief_one_is_noticed(
    cx: &mut TestAppContext,
) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let before = phone.open(&mac);
    let (_, cx) = main_window(&mac, home.path(), cx);
    await_mark(Some("Terminal open on iPhone"), cx);
    assert!(notices(cx).is_empty());
    // Both happen before the app looks.
    let brief = phone.open(&mac);
    phone.close(&brief);
    until("its notice", cx, |cx| !notices(cx).is_empty());
    let notice = notices(cx).remove(0);
    assert_eq!(notice.tag.as_ref(), format!("{TAG}{brief}"));
    assert!(notice.actions.is_empty(), "there is nothing left to stop");
    phone.close(&before);
    await_mark(None, cx);
}

#[gpui::test]
fn stop_ends_the_one_open_and_asks_which_of_several(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    click("stop-terminals", cx);
    await_mark(None, cx);

    let kept = phone.open(&mac);
    let stopped = phone.open(&mac);
    await_mark(Some("2 terminals open on iPhone"), cx);
    click("stop-terminals", cx);
    cx.run_until_parked();
    assert!(drawn("terminal-list", cx), "it asks which");
    let open_ids = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| {
            open(cx)
                .iter()
                .map(|o| o.id().to_owned())
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        open_ids(cx),
        [kept.clone(), stopped.clone()],
        "and ends none"
    );
    click(format!("stop-{stopped}").leak(), cx);
    until("that one to end", cx, |cx| open_ids(cx) == [kept.clone()]);
    assert!(drawn("terminal-list", cx));
    click(format!("stop-{kept}").leak(), cx);
    await_mark(None, cx);
    assert!(!drawn("terminal-list", cx));
    let history = mac.ask(ask::terminal_history());
    let reasons = history.sessions.iter().map(|session| session.reason);
    assert!(
        reasons
            .into_iter()
            .all(|r| r == Some(TerminalEndReason::Stopped))
    );
}

#[gpui::test]
fn a_click_on_the_mark_opens_its_list_and_another_anywhere_closes_it(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    for closes in ["the mark", "elsewhere", "escape"] {
        click("terminal-mark", cx);
        assert!(drawn("terminal-list", cx), "before {closes}");
        match closes {
            "the mark" => click("terminal-mark", cx),
            "escape" => cx.simulate_keystrokes("escape"),
            _ => cx.simulate_click(
                gpui::point(gpui::px(300.), gpui::px(400.)),
                Modifiers::default(),
            ),
        }
        assert!(!drawn("terminal-list", cx), "{closes}");
    }
    assert_eq!(mac.ask(ask::terminal_access()).devices[0].sessions.len(), 1);
}

#[gpui::test]
fn a_notice_s_stop_ends_its_own_terminal(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    let kept = phone.open(&mac);
    let stopped = phone.open(&mac);
    until("their notices", cx, |cx| notices(cx).len() == 2);
    let notice = notices(cx).remove(1);
    let respond = |action: Option<&str>, cx: &mut VisualTestContext| {
        cx.simulate_system_notification_response(SystemNotificationResponse {
            tag: notice.tag.clone(),
            action_id: action.map(|id| id.to_owned().into()),
        });
        cx.run_until_parked();
    };
    respond(None, cx);
    assert_eq!(mac.ask(ask::terminal_access()).devices[0].sessions.len(), 2);
    respond(Some(&notice.actions[0].id), cx);
    await_mark(Some("Terminal open on iPhone"), cx);
    assert_eq!(notice.tag.as_ref(), format!("{TAG}{stopped}"));
    cx.update(|_, cx| assert_eq!(open(cx)[0].id(), kept));
}

#[gpui::test]
fn another_mac_s_window_shows_this_mac_s_mark_and_stop_works_there(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    let away = HostChoice::Remote("away".into());
    cx.update(|window, cx| crate::select_host(away.clone(), window, cx));
    cx.update(|_, cx| assert_eq!(cx.global::<Hosts>().selected, away));
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    assert!(drawn("terminal-mark", cx));
    click("stop-terminals", cx);
    await_mark(None, cx);
}

#[gpui::test]
fn stop_works_while_a_dialog_covers_the_window_and_on_every_page(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    let workspace = cx.update(|_, cx| cx.default_global::<MainWindow>().0.clone().unwrap().1);
    for page in [crate::Page::Usage, crate::Page::Models, crate::Page::Spaces] {
        let shown = workspace.clone();
        cx.update(|window, cx| {
            let intent = crate::Intent::OpenPage(page);
            shown.update(cx, |view, cx| view.handle(&intent, window, cx))
        })
        .unwrap();
        assert!(drawn("terminal-mark", cx));
    }
    cx.update(|window, cx| window.open_dialog(cx, |dialog, _, _| dialog));
    assert!(drawn("terminal-mark", cx));
    click("stop-terminals", cx);
    await_mark(None, cx);
}

#[gpui::test]
fn the_longest_name_leaves_room_for_stop(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone(&"W\nW".repeat(60));
    let (_, cx) = main_window(&mac, home.path(), cx);
    phone.open(&mac);
    until("the mark", cx, |cx| marked(cx).is_some());
    draw(cx);
    let pill = cx.debug_bounds("terminal-mark").unwrap();
    let stop = cx.debug_bounds("stop-terminals").unwrap();
    let id = cx.debug_bounds("device-id").unwrap();
    assert!(pill.size.width <= gpui::px(460.) && stop.right() <= pill.right());
    assert!(id.right() <= stop.left(), "the id is not pushed under Stop");
    click("stop-terminals", cx);
    await_mark(None, cx);
}

/// A pointer over the main window, and how often the window began to move.
struct Pointer<'a> {
    cx: &'a mut VisualTestContext,
    moves: Rc<Cell<usize>>,
}
impl Pointer<'_> {
    fn press(&mut self, x: f32, y: f32) {
        let (at, left) = (
            gpui::point(gpui::px(x), gpui::px(y)),
            gpui::MouseButton::Left,
        );
        (self.cx).simulate_mouse_down(at, left, Modifiers::default());
    }
    fn release(&mut self, x: f32, y: f32) {
        let (at, left) = (
            gpui::point(gpui::px(x), gpui::px(y)),
            gpui::MouseButton::Left,
        );
        self.cx.simulate_mouse_up(at, left, Modifiers::default());
    }
    /// Moves the pointer, with the button down when `held`, and says how often the window has
    /// begun to move.
    fn to(&mut self, x: f32, y: f32, held: bool) -> usize {
        let at = gpui::point(gpui::px(x), gpui::px(y));
        let button = held.then_some(gpui::MouseButton::Left);
        self.cx
            .simulate_mouse_move(at, button, Modifiers::default());
        self.moves.get()
    }
}
fn pointer<'a>(mac: &Mac, home: &std::path::Path, cx: &'a mut TestAppContext) -> Pointer<'a> {
    let (shell, cx) = main_window(mac, home, cx);
    let moves = Rc::new(Cell::new(0));
    let counted = moves.clone();
    shell.update(cx, |shell, cx| {
        let start = move |_: &gpui::Window| counted.set(counted.get() + 1);
        shell.title_bar = crate::title_bar::TitleBarDrag::starting(start);
        cx.notify();
    });
    draw(cx);
    Pointer { cx, moves }
}

#[gpui::test]
fn a_press_in_the_title_bar_moves_the_window_once_however_fast_and_over_dialogs(
    cx: &mut TestAppContext,
) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut pointer = pointer(&mac, home.path(), cx);
    for dialog in [false, true] {
        pointer.moves.set(0);
        if dialog {
            (pointer.cx).update(|window, cx| window.open_dialog(cx, |dialog, _, _| dialog));
            draw(pointer.cx);
        }
        pointer.press(500., 17.);
        assert_eq!(
            pointer.to(500., 300., true),
            1,
            "the first move is far below"
        );
        assert_eq!(pointer.to(500., 310., true), 1, "once");
        pointer.release(500., 310.);
        assert_eq!(pointer.to(510., 17., false), 1, "a hover moves nothing");
        pointer.press(600., 17.);
        assert_eq!(pointer.to(606., 17., true), 2);
        pointer.release(606., 17.);
    }
}

#[gpui::test]
fn only_a_press_that_began_in_the_title_bar_and_is_held_moves_the_window(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut pointer = pointer(&mac, home.path(), cx);
    pointer.press(500., 17.);
    pointer.release(500., 300.);
    assert_eq!(pointer.to(510., 17., true), 0, "released before it moved");
    pointer.press(500., 17.);
    assert_eq!(
        pointer.to(510., 17., false),
        0,
        "a release that was never heard"
    );
    assert_eq!(pointer.to(530., 17., true), 0);
    pointer.press(500., 300.);
    assert_eq!(pointer.to(500., 17., true), 0, "it began below the bar");
    pointer.release(500., 17.);
}

fn tab_to_stop(shell: &Entity<HostWindow>, cx: &mut VisualTestContext) {
    let stop = cx.update(|_, cx| shell.read(cx).terminal_mark.read(cx).stop_focus.clone());
    for _ in 0..200 {
        draw(cx);
        cx.simulate_keystrokes("tab");
        if cx.update(|window, _| stop.is_focused(window)) {
            return draw(cx);
        }
    }
    panic!("Tab never reaches Stop");
}
fn press_enter(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("enter");
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
    cx.run_until_parked();
}

#[gpui::test]
fn the_keyboard_reaches_stop_and_the_list(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (shell, cx) = main_window(&mac, home.path(), cx);
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    tab_to_stop(&shell, cx);
    press_enter(cx);
    await_mark(None, cx);

    let first = phone.open(&mac);
    let second = phone.open(&mac);
    await_mark(Some("2 terminals open on iPhone"), cx);
    tab_to_stop(&shell, cx);
    press_enter(cx);
    assert!(drawn("terminal-list", cx), "it asks which");
    cx.simulate_keystrokes("tab");
    draw(cx);
    press_enter(cx);
    await_mark(Some("Terminal open on iPhone"), cx);
    let left = cx.update(|_, cx| open(cx)[0].id().to_owned());
    assert_eq!(left, second, "the first row's Stop ended {first}");
}

#[gpui::test]
fn escape_closes_settings_after_a_click_on_stop(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    cx.update(|_, cx| crate::settings::Settings::open(cx));
    cx.run_until_parked();
    draw(cx);
    click("stop-terminals", cx);
    await_mark(None, cx);
    assert!(cx.update(|window, cx| window.has_active_dialog(cx)));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(!cx.update(|window, cx| window.has_active_dialog(cx)));
}

#[gpui::test]
fn the_focus_goes_back_to_what_had_it_when_the_list_closes(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (shell, cx) = main_window(&mac, home.path(), cx);
    let terminals = [phone.open(&mac), phone.open(&mac)];
    await_mark(Some("2 terminals open on iPhone"), cx);
    // Tab leaves it on something of the page's.
    cx.simulate_keystrokes("tab");
    let page = cx.update(|window, cx| window.focused(cx));
    assert!(page.is_some());
    for had in [page, None] {
        for opens in ["terminal-mark", "stop-terminals"] {
            for closes in ["escape", "the words", "the app"] {
                cx.update(|window, cx| match &had {
                    Some(had) => window.focus(had, cx),
                    None => window.blur(cx),
                });
                click(opens, cx);
                assert!(drawn("terminal-list", cx), "{opens}");
                match closes {
                    "escape" => cx.simulate_keystrokes("escape"),
                    "the words" => click("terminal-mark", cx),
                    _ => {
                        let mark = shell.read_with(cx, |shell, _| shell.terminal_mark.clone());
                        cx.update(|window, cx| mark.update(cx, |m, cx| m.close(window, cx)));
                    }
                }
                assert!(!drawn("terminal-list", cx));
                let now = cx.update(|window, cx| window.focused(cx));
                assert_eq!(now, had, "{opens}, {closes}");
            }
        }
    }
    terminals.iter().for_each(|terminal| phone.close(terminal));
    await_mark(None, cx);
}

/// What the tab's shell was sent, once it runs.
type Typed = Box<dyn Fn(&gpui::App) -> Option<String>>;

/// The main window with a terminal tab that has the keyboard, and devices' terminals open too.
struct Both<'a> {
    cx: &'a mut VisualTestContext,
    shell: Entity<HostWindow>,
    typed: Typed,
    _mac: Mac,
    _phone: Phone,
    _home: tempfile::TempDir,
}
impl<'a> Both<'a> {
    fn new(devices: usize, cx: &'a mut TestAppContext) -> Self {
        let mac = Mac::start_with(|host| {
            let project = host.create_project("Tide alerts").unwrap();
            host.set_live(&project.id, false).unwrap();
        });
        let home = tempfile::tempdir().unwrap();
        let mut phone = mac.phone("iPhone");
        let typed = cx.update(|cx| {
            gpui_component::init(cx);
            Box::new(crate::terminal::install_with_fake_shells(cx))
        });
        let (shell, cx) = main_window(&mac, home.path(), cx);
        cx.update(|window, _| window.activate_window());
        until("the conversation", cx, |cx| {
            cx.update(|_, cx| {
                let workspace = shell.read(cx).workspace.read(cx);
                workspace.shared.selected_session().is_some()
            })
        });
        for _ in 0..devices {
            phone.open(&mac);
        }
        until("the mark", cx, |cx| {
            cx.update(|_, cx| open(cx).len() == devices)
        });
        let mut both = Self {
            cx,
            shell,
            typed,
            _mac: mac,
            _phone: phone,
            _home: home,
        };
        both.cx.simulate_keystrokes("ctrl-`");
        let typed = &both.typed;
        until("the shell", both.cx, |cx| {
            draw(cx);
            cx.update(|_, cx| typed(cx).is_some())
        });
        both.assert_types(true, "at first");
        both
    }
    /// Draws, and lets what waits for a draw or a timer be done.
    fn settle(&mut self) {
        for _ in 0..3 {
            draw(self.cx);
            self.cx.run_until_parked();
        }
    }
    fn said(&mut self) -> String {
        let typed = &self.typed;
        self.cx.update(|_, cx| typed(cx)).unwrap()
    }
    /// Whether what is typed now reaches the tab. A tab takes what it is sent off this thread.
    fn assert_types(&mut self, reaches: bool, when: &str) {
        self.settle();
        let before = self.said();
        self.cx.simulate_input("z");
        match reaches {
            true => {
                let typed = &self.typed;
                until(when, self.cx, |cx| {
                    cx.update(|_, cx| typed(cx)).unwrap() == format!("{before}z")
                });
            }
            false => {
                self.settle();
                std::thread::sleep(Duration::from_millis(100));
                assert_eq!(self.said(), before, "{when}");
            }
        }
    }
    fn listed(&mut self) -> bool {
        self.settle();
        drawn("terminal-list", self.cx)
    }
}

#[gpui::test]
fn a_tab_keeps_its_keys_and_the_mark_is_reached_once_it_gives_them_up(cx: &mut TestAppContext) {
    let mut both = Both::new(1, cx);
    let before = both.said();
    // Tab and Escape are the shell's while it has the keyboard.
    both.cx.simulate_keystrokes("tab escape");
    let typed = &both.typed;
    until("both keys", both.cx, |cx| {
        cx.update(|_, cx| typed(cx)).unwrap() == format!("{before}\t\x1b")
    });
    let before = both.said();
    both.cx.simulate_keystrokes("ctrl-`");
    both.settle();
    let shell = both.shell.clone();
    tab_to_stop(&shell, both.cx);
    // With the keyboard on Stop, the key shows the pane and gives it the keyboard.
    both.cx.simulate_keystrokes("ctrl-`");
    both.assert_types(true, "after the key");
    both.cx.simulate_keystrokes("ctrl-`");
    both.settle();
    tab_to_stop(&shell, both.cx);
    press_enter(both.cx);
    await_mark(None, both.cx);
    assert_eq!(both.said(), format!("{before}z"), "no key went to both");
}

#[gpui::test]
fn a_press_outside_the_pane_takes_the_keyboard_from_the_tab_as_anywhere(cx: &mut TestAppContext) {
    let mut both = Both::new(2, cx);
    for pressed in ["the mark", "Stop", "the title bar"] {
        both.assert_types(true, pressed);
        match pressed {
            "the mark" => click("terminal-mark", both.cx),
            "Stop" => click("stop-terminals", both.cx),
            _ => {
                let at = gpui::point(gpui::px(500.), gpui::px(17.));
                both.cx.simulate_click(at, Modifiers::default());
            }
        }
        both.assert_types(false, pressed);
        if pressed != "the title bar" {
            assert!(both.listed(), "{pressed}");
            both.cx.simulate_keystrokes("escape");
            assert!(!both.listed(), "{pressed}");
        }
        both.assert_types(false, "it does not come back by itself");
        both.cx.simulate_keystrokes("ctrl-`");
        both.assert_types(true, "asked for again");
    }
}

#[gpui::test]
fn the_list_stays_when_the_row_with_the_focus_goes_or_the_window_is_not_active(
    cx: &mut TestAppContext,
) {
    let mut both = Both::new(2, cx);
    click("terminal-mark", both.cx);
    assert!(both.listed());
    both.cx.deactivate_window();
    assert!(both.listed(), "another app is in front");
    both.cx.update(|window, _| window.activate_window());
    both.cx.simulate_keystrokes("tab");
    both.settle();
    press_enter(both.cx);
    await_mark(Some("Terminal open on iPhone"), both.cx);
    assert!(both.listed(), "the row that was stopped had the focus");
}

#[gpui::test]
fn control_backtick_over_the_list_closes_it_and_gives_the_tab_the_keyboard(
    cx: &mut TestAppContext,
) {
    let mut both = Both::new(2, cx);
    click("terminal-mark", both.cx);
    assert!(both.listed());
    both.cx.simulate_keystrokes("ctrl-`");
    both.assert_types(true, "asked for over the list");
    assert!(!both.listed(), "a list without the keyboard");
    both.assert_types(true, "once the list closed");
}

#[gpui::test]
fn settings_gives_the_tab_its_keyboard_back_after_a_click_on_stop_or_the_title_bar(
    cx: &mut TestAppContext,
) {
    let mut both = Both::new(1, cx);
    for pressed in ["the title bar", "Stop"] {
        both.cx.update(|_, cx| crate::settings::Settings::open(cx));
        both.assert_types(false, "Settings is open");
        match pressed {
            "Stop" => {
                click("stop-terminals", both.cx);
                await_mark(None, both.cx);
            }
            _ => {
                let at = gpui::point(gpui::px(500.), gpui::px(17.));
                both.cx.simulate_click(at, Modifiers::default());
            }
        }
        assert!(both.cx.update(|window, cx| window.has_active_dialog(cx)));
        both.cx.simulate_keystrokes("ctrl-`");
        both.settle();
        both.cx.simulate_keystrokes("escape");
        both.settle();
        assert!(!both.cx.update(|window, cx| window.has_active_dialog(cx)));
        // The dialog gives the focus back once it has faded.
        for _ in 0..4 {
            both.cx.executor().advance_clock(Duration::from_millis(250));
            both.settle();
        }
        both.assert_types(true, pressed);
    }
}

#[gpui::test]
fn remote_access_in_the_list_shows_that_section_whether_or_not_settings_is_open(
    cx: &mut TestAppContext,
) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    for open_first in [false, true] {
        if open_first {
            cx.update(|window, cx| window.close_all_dialogs(cx));
            cx.run_until_parked();
            cx.update(|_, cx| crate::settings::Settings::open(cx));
            cx.run_until_parked();
            assert!(!cx.update(|_, cx| crate::settings::Settings::at_remote_access(cx)));
        }
        click("terminal-mark", cx);
        click("terminal-remote-access", cx);
        cx.run_until_parked();
        let shown = cx.update(|_, cx| crate::settings::Settings::at_remote_access(cx));
        assert!(shown, "with Settings open: {open_first}");
        assert!(!drawn("terminal-list", cx));
    }
}

#[gpui::test]
fn a_host_that_cannot_answer_is_asked_again_and_not_for_ever(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let (_, cx) = main_window(&mac, home.path(), cx);
    let left =
        |cx: &mut VisualTestContext| cx.update(|_, cx| cx.global::<super::Terminals>().tries);
    let full = left(cx);
    mac.spoil_history();
    cx.update(|_, cx| super::refresh(cx));
    until("the failed history to be tried again", cx, |cx| {
        left(cx) == full - 1
    });
    for _ in 0..full + 3 {
        cx.executor().advance_clock(super::AGAIN);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(50));
        cx.run_until_parked();
    }
    until("the tries to end", cx, |cx| {
        cx.executor().advance_clock(super::AGAIN);
        left(cx) == 0
    });
    let asked = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.global::<super::Terminals>().history_asks.asked)
    };
    let before = asked(cx);
    cx.executor().advance_clock(super::AGAIN * 4);
    cx.run_until_parked();
    assert!(asked(cx) <= before + 1, "no more than what was under way");
}

#[test]
fn one_opened_before_a_late_first_answer_is_noticed_and_one_from_before_the_app_is_not() {
    let mut terminals = super::Terminals::new(Bridge::unavailable(String::new()), true);
    let session = |id: &str, opened_at| TerminalRecord {
        terminal_id: id.into(),
        device_id: "a".into(),
        short_id: "a".into(),
        device_name: "iPhone".into(),
        opened_at,
        closed_at: None,
        reason: None,
        exit_status: None,
        bytes_in: 0,
        bytes_out: 0,
    };
    let since = terminals.since;
    let history = TerminalHistory {
        sessions: vec![session("new", since + 1), session("old", since - 1)],
        changes: vec![],
    };
    // Access answering first does not make the history's own first answer a later one.
    terminals.newly_opened(super::Source::Access, vec![]);
    let mut noticed = |history: &TerminalHistory| {
        let held = super::Opening::of_history(history);
        let opened = terminals.newly_opened(super::Source::History, held);
        opened.into_iter().map(|o| o.id).collect::<Vec<_>>()
    };
    assert_eq!(noticed(&history), ["new"]);
    assert!(noticed(&history).is_empty(), "once");
    // A clock set back since: only a first answer is judged by it.
    let later = TerminalHistory {
        sessions: vec![session("later", since - 5)],
        changes: vec![],
    };
    assert_eq!(noticed(&later), ["later"]);
}

#[gpui::test]
fn a_terminal_whose_row_waits_to_be_written_is_marked_and_noticed_once(cx: &mut TestAppContext) {
    let (mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    mac.sql("CREATE TRIGGER full BEFORE INSERT ON terminal_sessions BEGIN SELECT RAISE(ABORT, 'full'); END");
    let id = phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    until("its notice", cx, |cx| notices(cx).len() == 1);
    assert_eq!(notices(cx)[0].tag.as_ref(), format!("{TAG}{id}"));
    assert!(mac.ask(ask::terminal_history()).sessions.is_empty());
    mac.sql("DROP TRIGGER full");
    until("its row", cx, |_| {
        mac.pass(Duration::from_secs(6));
        mac.ask(ask::terminal_history()).sessions.len() == 1
    });
    until("the app to have read it", cx, |cx| {
        cx.update(|_, cx| {
            super::refresh(cx);
            super::history(cx).is_some_and(|history| history.sessions.len() == 1)
        })
    });
    assert_eq!(notices(cx).len(), 1);
}

#[test]
fn what_was_asked_before_the_connection_dropped_is_not_taken_after_it() {
    let mut terminals = super::Terminals::new(Bridge::unavailable(String::new()), true);
    let (access, history) = (terminals.access_asks.next(), terminals.history_asks.next());
    terminals.forget();
    assert!(!terminals.access_asks.take(access));
    assert!(!terminals.history_asks.take(history));
}

#[gpui::test]
fn a_host_that_restarts_shows_no_terminal_it_no_longer_has(cx: &mut TestAppContext) {
    let (mut mac, home) = (Mac::start(), tempfile::tempdir().unwrap());
    let mut phone = mac.phone("iPhone");
    let (_, cx) = main_window(&mac, home.path(), cx);
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    mac.stop();
    await_mark(None, cx);
    assert!(cx.update(|_, cx| super::access(cx).is_none()), "not known");
    mac.serve();
    until("the host's answer", cx, |cx| {
        cx.update(|_, cx| super::access(cx).is_some())
    });
    assert_eq!(marked(cx), None);
    phone.drop_line(&mac);
    phone.open(&mac);
    await_mark(Some("Terminal open on iPhone"), cx);
    until("its notice", cx, |cx| notices(cx).len() == 2);
}

#[test]
fn an_answer_from_before_the_connection_dropped_is_not_taken() {
    let mut asks = Asks::default();
    let (first, second) = (asks.next(), asks.next());
    assert!(asks.take(second));
    assert!(!asks.take(first), "an older answer that comes later");
    let third = asks.next();
    asks.void();
    assert!(!asks.take(third));
    let fourth = asks.next();
    assert!(asks.take(fourth));
}
