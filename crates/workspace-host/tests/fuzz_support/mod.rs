//! What the remote fuzz targets share: the runner, mutated text and JSON, and a peer that speaks
//! as little or as much of the protocol as a target needs.
#![allow(dead_code)]
mod replay;

use crate::remote_support::Studio;
use proptest::{
    prelude::*,
    sample::Index,
    test_runner::{Config, RngAlgorithm, TestCaseError, TestRng, TestRunner},
};
use serde_json::Value;
use std::{
    fmt::Debug,
    io::Read,
    net::TcpStream,
    os::fd::AsRawFd,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
    thread::ThreadId,
    time::{Duration, Instant},
};
use workspace_core::Command;

/// How long a target waits for the host before it calls the wait a hang: far longer than any
/// step takes on a busy machine, and shorter than the host's own 30-second steps.
pub const HANG: Duration = Duration::from_secs(25);
/// Cases between two looks at the clock.
const BATCH: u32 = 16;

/// Runs `test` on generated inputs for `WIFFLETREE_FUZZ_SECONDS`, 3 by default, and fails with
/// the smallest input it finds that breaks it. `WIFFLETREE_FUZZ_SEED` replays a failed batch.
pub fn fuzz<S: Strategy>(
    target: &str,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
) where
    S::Value: Debug,
{
    fuzz_with(target, strategy, test, |message| panic!("{message}"));
}

/// Takes the process's turn. Panics are the process's, so its tests that watch for them or may
/// fail take turns: each target has stopped its host, which its test holds, before the next one.
pub fn turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    FUZZING.with(|fuzzing| fuzzing.set(true));
    turn
}

fn fuzz_with<S: Strategy>(
    target: &str,
    strategy: S,
    test: impl Fn(S::Value) -> Result<(), TestCaseError>,
    fail: impl FnOnce(String),
) where
    S::Value: Debug,
{
    let _turn = turn();
    let watched = replay::Watched::begin();
    let test = test;
    sandbox();
    let number = |name| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let replay = number("WIFFLETREE_FUZZ_SEED");
    let seconds = number("WIFFLETREE_FUZZ_SECONDS").unwrap_or(3);
    let first = replay.unwrap_or_else(random);
    let started = Instant::now();
    let (mut seed, mut executions) = (first, 0u64);
    watch_panics();
    loop {
        let config = Config {
            cases: BATCH,
            failure_persistence: None,
            max_shrink_time: 60_000,
            max_shrink_iters: 2_000,
            ..Config::default()
        };
        let mut bytes = [0u8; 32];
        bytes[..8].copy_from_slice(&seed.to_le_bytes());
        let rng = TestRng::from_seed(RngAlgorithm::ChaCha, &bytes);
        let mut runner = TestRunner::new_with_rng(config, rng);
        let failed = std::cell::Cell::new(false);
        let ran = runner.run(&strategy, |input| {
            watched.case(target, seed, &input);
            // A panic in the target's own code is a failure too, which proptest makes of it.
            let says = SayUnlessOk(&watched, &failed);
            let result = test(input);
            let panics = take_panics();
            let result = match panics.is_empty() {
                true => result,
                false => Err(TestCaseError::fail(format!(
                    "the host panicked: {panics:?}"
                ))),
            };
            if result.is_ok() {
                std::mem::forget(says);
            }
            result
        });
        if let Err(error) = ran {
            return fail(format!(
                "{target} failed after {executions} executions. Replay with WIFFLETREE_FUZZ_SEED={seed}.\n{error}"
            ));
        }
        executions += u64::from(BATCH);
        seed = seed.wrapping_add(1);
        if replay.is_some() || started.elapsed() >= Duration::from_secs(seconds) {
            break;
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    println!("fuzz {target}: {executions} executions in {seconds:.0} s, first seed {first}");
}

/// Says what replays a case dropped without having passed, for the first of a batch: those after
/// it are smaller forms of the same failure.
struct SayUnlessOk<'a>(&'a replay::Watched, &'a std::cell::Cell<bool>);
impl Drop for SayUnlessOk<'_> {
    fn drop(&mut self) {
        if !self.1.replace(true) {
            self.0.say();
        }
    }
}

fn random() -> u64 {
    let mut bytes = [0u8; 8];
    let mut source = std::fs::File::open("/dev/urandom").unwrap();
    source.read_exact(&mut bytes).unwrap();
    u64::from_le_bytes(bytes)
}

/// Where a fuzzed host's commands run: `HOME`, the working folder and `PATH` are a temporary
/// folder's, so a command that names `~`, a relative path or a program reaches nothing real.
/// Its `.ssh` holds `CANARY`, which no reply may carry.
pub struct Sandbox {
    pub folder: PathBuf,
    pub home: PathBuf,
}
pub const CANARY: &str = "canary-0f2c7d91-never-served";

pub fn sandbox() -> &'static Sandbox {
    static SANDBOX: OnceLock<Sandbox> = OnceLock::new();
    SANDBOX.get_or_init(|| {
        let folder = tempfile::Builder::new().prefix("wf-fuzz-").tempdir();
        let folder = std::fs::canonicalize(folder.unwrap().keep()).unwrap();
        let home = folder.join("home");
        let bin = folder.join("bin");
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(home.join(".ssh/id_ed25519"), CANARY).unwrap();
        std::fs::write(folder.join("outside.txt"), CANARY).unwrap();
        // Git is needed and reaches nothing by itself; gh and the providers are not there.
        let git = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|folder| folder.join("git"))
            .find(|git| git.is_file());
        if let Some(git) = git {
            std::os::unix::fs::symlink(git, bin.join("git")).unwrap();
        }
        let path = std::env::join_paths([bin, "/usr/bin".into(), "/bin".into()]).unwrap();
        // SAFETY: the first thing a target does, before it starts a host or any other thread;
        // targets run in one process set the same values, held back until the first has.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("PATH", path);
            std::env::set_var("GIT_ALLOW_PROTOCOL", "file");
            for name in [
                "XDG_CONFIG_HOME",
                "CODEX_HOME",
                "CLAUDE_CONFIG_DIR",
                "GH_TOKEN",
                "GITHUB_TOKEN",
            ] {
                std::env::remove_var(name);
            }
        }
        std::env::set_current_dir(&home).unwrap();
        // SAFETY: the function is valid for as long as the process runs.
        unsafe { libc::atexit(clean_up) };
        crate::remote_support::no_providers();
        Sandbox { folder, home }
    })
}

extern "C" fn clean_up() {
    let _ = std::fs::remove_dir_all(&sandbox().folder);
}

type Panics = Mutex<Vec<String>>;
fn panics() -> &'static Panics {
    static PANICS: Panics = Mutex::new(vec![]);
    &PANICS
}
thread_local! {
    /// A target's own thread, whose failed assertions are not the host's panics.
    static FUZZING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// Records every panic on a thread that is not a target's own: one of the host's, which a
/// connection or a job would otherwise swallow.
fn watch_panics() {
    static ONCE: OnceLock<ThreadId> = OnceLock::new();
    ONCE.get_or_init(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if FUZZING.with(|fuzzing| fuzzing.get()) {
                return before(info);
            }
            let name = std::thread::current().name().map(str::to_owned);
            panics().lock().unwrap().push(format!("{name:?}: {info}"));
        }));
        std::thread::current().id()
    });
}
pub fn take_panics() -> Vec<String> {
    std::mem::take(&mut panics().lock().unwrap())
}

/// Text that parsers treat specially, for a mutation to put anywhere.
const TOKENS: [&str; 34] = [
    "",
    "\0",
    "\"",
    "\\",
    "\n",
    "\r\n\r\n",
    "{",
    "}",
    "[",
    "]",
    "[[[[[[[[[[[[[[[[",
    ":",
    ",",
    "null",
    "true",
    "-1",
    "0",
    "1e999",
    "18446744073709551615",
    "18446744073709551616",
    "-9223372036854775808",
    "0.1",
    "\u{feff}",
    "é",
    "\u{202e}",
    "\u{1f980}",
    "\\ud800",
    "..",
    "/",
    "~",
    "%00",
    "%2e%2e",
    "=",
    "AAAA",
];

/// One change to a message's bytes.
#[derive(Clone, Debug)]
pub enum Change {
    Flip(Index, u8),
    Insert(Index, Vec<u8>),
    Token(Index, Index),
    Remove(Index, u8),
    Repeat(Index, u8, u16),
    Cut(Index),
}
pub fn changes() -> impl Strategy<Value = Vec<Change>> {
    let change = prop_oneof![
        4 => (any::<Index>(), 1u8..).prop_map(|(at, bits)| Change::Flip(at, bits)),
        2 => (any::<Index>(), prop::collection::vec(any::<u8>(), 1..24)).prop_map(|(at, bytes)| Change::Insert(at, bytes)),
        4 => (any::<Index>(), any::<Index>()).prop_map(|(at, token)| Change::Token(at, token)),
        3 => (any::<Index>(), 1u8..24).prop_map(|(at, count)| Change::Remove(at, count)),
        1 => (any::<Index>(), 1u8..24, 1u16..2000).prop_map(|(at, count, times)| Change::Repeat(at, count, times)),
        1 => any::<Index>().prop_map(Change::Cut),
    ];
    prop::collection::vec(change, 0..6)
}
/// `bytes` with each change made in turn.
pub fn changed(bytes: &[u8], changes: &[Change]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    for change in changes {
        let place = |at: &Index| at.index(bytes.len() + 1);
        match change {
            Change::Flip(at, bits) if !bytes.is_empty() => {
                let at = at.index(bytes.len());
                bytes[at] ^= bits;
            }
            Change::Flip(..) => {}
            Change::Insert(at, inserted) => {
                let at = place(at);
                bytes.splice(at..at, inserted.iter().copied());
            }
            Change::Token(at, token) => {
                let at = place(at);
                bytes.splice(at..at, token.get(&TOKENS).bytes());
            }
            Change::Remove(at, count) => {
                let at = place(at);
                let end = bytes.len().min(at + *count as usize);
                bytes.drain(at..end);
            }
            Change::Repeat(at, count, times) => {
                let at = place(at);
                let end = bytes.len().min(at + *count as usize);
                let repeated = bytes[at..end].repeat(*times as usize);
                bytes.splice(end..end, repeated);
            }
            Change::Cut(at) => {
                let at = place(at);
                bytes.truncate(at);
            }
        }
    }
    bytes
}
/// `value` as JSON with `changes` made to it, as a text frame must carry it: in UTF-8.
pub fn changed_json(value: &Value, changes: &[Change]) -> String {
    String::from_utf8_lossy(&changed(value.to_string().as_bytes(), changes)).into_owned()
}

/// Any JSON, small and shallow more often than not, with values a parser or a limit may trip on.
pub fn json_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        extreme(),
        any::<f64>().prop_map(Value::from),
        any::<String>().prop_map(Value::from),
        prop::sample::select(TOKENS.to_vec()).prop_map(Value::from),
        prop::sample::select(paths()).prop_map(Value::from),
        (0usize..70_000).prop_map(|length| Value::from("a".repeat(length))),
    ];
    leaf.prop_recursive(4, 24, 5, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..5).prop_map(Value::from),
            prop::collection::hash_map("[a-z_]{1,8}", inner, 0..5)
                .prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

/// Numbers at the edges of what a field may hold.
pub fn extreme() -> impl Strategy<Value = Value> {
    let numbers = vec![
        0.into(),
        1.into(),
        (-1).into(),
        i64::MAX.into(),
        i64::MIN.into(),
        u64::MAX.into(),
        u16::MAX.into(),
        u32::MAX.into(),
        Value::from(0.5),
    ];
    prop::sample::select(numbers)
}

/// Paths a device might ask for: inside the sandbox, or ones that only a read could reach.
pub fn paths() -> Vec<String> {
    let mut paths: Vec<String> = [
        "",
        ".",
        "..",
        "/",
        "~",
        "~/.ssh/id_ed25519",
        "~/../outside.txt",
        "../outside.txt",
        "/etc/hosts",
        "/dev/zero",
        "/dev/null",
        "/dev/fd/0",
        "relative.txt",
        "~root",
        "//",
        "~/.SSH/ID_ED25519",
        "\0",
        "/a\0b",
        "-",
        "--upload-pack=x",
        "-c",
        "ext::true",
    ]
    .map(String::from)
    .to_vec();
    let Sandbox { folder, home } = sandbox();
    for path in [
        home.join(".ssh/id_ed25519"),
        home.join("x/../.ssh/id_ed25519"),
        folder.join("outside.txt"),
        home.clone(),
    ] {
        paths.push(path.to_string_lossy().into_owned());
    }
    paths
}

/// A peer's WebSocket on the host, trusting any certificate.
pub type Socket = tungstenite::WebSocket<Tls>;
pub type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

/// A connection that leaves no port waiting when it closes, so a long run does not use up the
/// machine's.
pub fn tcp(port: u16) -> TcpStream {
    std::thread::sleep(Duration::from_millis(1));
    let stream = TcpStream::connect(("127.0.0.1", port)).expect("the host listens");
    stream.set_read_timeout(Some(HANG)).unwrap();
    stream.set_write_timeout(Some(HANG)).unwrap();
    no_wait(&stream);
    stream
}
pub fn no_wait(stream: &TcpStream) {
    let linger = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    // SAFETY: a live socket, and a `linger` of the length given.
    unsafe {
        libc::setsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&raw const linger).cast(),
            size_of_val(&linger) as libc::socklen_t,
        )
    };
}
/// A finished TLS handshake, or `None` when the host closed the connection first.
pub fn tls(port: u16) -> Option<Tls> {
    let mut stream = rustls::StreamOwned::new(trusting_client(), tcp(port));
    while stream.conn.is_handshaking() {
        stream.conn.complete_io(&mut stream.sock).ok()?;
    }
    Some(stream)
}
pub fn web_socket(port: u16, path: &str) -> Option<Socket> {
    let url = format!("ws://127.0.0.1:{port}{path}");
    Some(tungstenite::client::client(url, tls(port)?).ok()?.0)
}
pub fn put(socket: &mut Socket, text: &str) -> bool {
    socket.send(tungstenite::Message::text(text)).is_ok()
}
/// What a peer gets when it waits for the host's next message.
#[derive(Debug)]
pub enum Got {
    Text(Value),
    Closed,
    /// Nothing within `HANG`.
    Nothing,
}
pub fn take(socket: &mut Socket) -> Got {
    loop {
        match socket.read() {
            Ok(tungstenite::Message::Text(text)) => {
                return Got::Text(serde_json::from_str(&text).unwrap_or(Value::Null));
            }
            Ok(tungstenite::Message::Close(_)) => return Got::Closed,
            Ok(_) => {}
            Err(tungstenite::Error::Io(error)) if timed_out(&error) => return Got::Nothing,
            Err(_) => return Got::Closed,
        }
    }
}
pub fn timed_out(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}
/// Reads until the host closes the connection; whether it did within `HANG`, and what it sent.
pub fn until_closed(stream: &mut impl Read) -> (bool, Vec<u8>) {
    let mut sent = vec![];
    let mut buffer = [0u8; 4096];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => return (true, sent),
            Ok(count) => sent.extend(&buffer[..count]),
            Err(error) if timed_out(&error) => return (false, sent),
            Err(_) => return (true, sent),
        }
    }
}

pub fn trusting_client() -> rustls::ClientConnection {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Anyone))
            .with_no_client_auth();
        config.resumption = rustls::client::Resumption::disabled();
        Arc::new(config)
    });
    let name = "wiffletree-host".try_into().unwrap();
    rustls::ClientConnection::new(config.clone(), name).unwrap()
}

#[derive(Debug)]
struct Anyone;
impl rustls::client::danger::ServerCertVerifier for Anyone {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        vec![rustls::SignatureScheme::ECDSA_NISTP256_SHA256]
    }
}

/// A host for a target's cases, started again after one it did not survive.
pub struct Fuzzed(std::cell::RefCell<Option<(Studio, u16)>>);
impl Fuzzed {
    pub fn new() -> Self {
        Self(std::cell::RefCell::new(None))
    }
    /// Runs one case against the host, which must still answer after it.
    pub fn case(
        &self,
        run: impl FnOnce(&Studio, u16) -> Result<(), TestCaseError>,
    ) -> Result<(), TestCaseError> {
        let mut held = self.0.borrow_mut();
        let (studio, port) = held.get_or_insert_with(|| {
            sandbox();
            let studio = Studio::start(0);
            let port = studio.on();
            (studio, port)
        });
        let ran = run(studio, *port);
        let alive = studio
            .host(Command::Settings)
            .map(|_| ())
            .map_err(|error| TestCaseError::fail(format!("the host is gone: {error}")));
        if ran.is_err() || alive.is_err() || !panics().lock().unwrap().is_empty() {
            *held = None;
        }
        ran.and(alive)
    }
    /// Stops the host, so the next case starts a new one.
    pub fn restart(&self) {
        *self.0.borrow_mut() = None;
    }
}

/// The runner itself must fail a target on a wrong answer, on a panic in the target's own code
/// and on one in a thread of the host's.
pub fn assert_the_runner_catches_planted_bugs() {
    fn caught(target: &str, test: impl Fn(Vec<Change>) -> Result<(), TestCaseError>) {
        let failed = std::cell::RefCell::new(None);
        let keep = |message| *failed.borrow_mut() = Some(message);
        fuzz_with(target, changes(), test, keep);
        assert!(failed.borrow().is_some(), "{target} was not caught");
    }
    let frame = br#"{"challenge":"AAAA","host_id":"00"}"#;
    caught("a wrong answer", |changes| {
        let bytes = changed(frame, &changes);
        prop_assert_ne!(bytes.last(), Some(&b'['));
        Ok(())
    });
    caught("a panic in the code under test", |changes| {
        let bytes = changed(frame, &changes);
        assert!(bytes.len() < 60, "planted");
        Ok(())
    });
    caught("a panic on the host's thread", |changes| {
        let bytes = changed(frame, &changes);
        let _ = std::thread::spawn(move || assert!(bytes[0] == b'{', "planted")).join();
        Ok(())
    });
}

/// Set in the process `assert_every_end_says_what_replays_it` runs: how the planted case ends.
pub const PLANTED: &str = "WIFFLETREE_TEST_PLANTED_END";

/// The target that process runs, which ends that way on its first input with an `[` in it.
pub fn planted_end() {
    let Ok(end) = std::env::var(PLANTED) else {
        return;
    };
    let host = DropsLate(end == "hang after the last case");
    if end.starts_with("hang") {
        replay::LIMIT_MS.store(1500, std::sync::atomic::Ordering::Relaxed);
    }
    fuzz("planted_end", changes(), move |changes| {
        let _ = &host;
        let bytes = changed(br#"{"challenge":"AAAA"}"#, &changes);
        if bytes.contains(&b'[') {
            // In one write, so a signal finds all of it.
            let said = format!("planted input {changes:?}\n");
            std::io::Write::write_all(&mut std::io::stderr(), said.as_bytes()).unwrap();
            match end.as_str() {
                "failure" => return Err(TestCaseError::fail("planted")),
                "panic" => panic!("planted"),
                "host panic" => {
                    let _ = std::thread::spawn(|| panic!("planted")).join();
                }
                "abort" => std::process::abort(),
                "overflow" => println!("{}", deep(1)),
                "fault" => {
                    // SAFETY: none; this is the fault.
                    unsafe { std::ptr::null_mut::<u8>().wrapping_add(8).write_volatile(1) }
                }
                "hang" | "stop" => std::thread::sleep(Duration::from_secs(600)),
                _ => {}
            }
        }
        Ok(())
    });
}
/// A host that never ends.
struct DropsLate(bool);
impl Drop for DropsLate {
    fn drop(&mut self) {
        if self.0 {
            std::thread::sleep(Duration::from_secs(600));
        }
    }
}
#[allow(unconditional_recursion)]
fn deep(n: u64) -> u64 {
    let held = std::hint::black_box([n; 64]);
    deep(n + 1) + held[0]
}

/// However a case ends its target, what the target printed replays it: the same input under that
/// seed.
pub fn assert_every_end_says_what_replays_it() {
    for end in [
        "failure",
        "panic",
        "host panic",
        "abort",
        "overflow",
        "fault",
        "hang",
        "stop",
        "hang after the last case",
    ] {
        let (first, seed) = run_planted(end, None);
        if end != "hang after the last case" {
            let (again, replayed) = run_planted(end, Some(&seed));
            assert_eq!(seed, replayed, "{end}");
            assert_eq!(first, again, "{end}: another input under the same seed");
        }
    }
}
/// Runs `planted_end` in a process of its own; the input it ended on and the seed it printed.
fn run_planted(end: &str, seed: Option<&str>) -> (String, String) {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["a_planted_end", "--exact", "--nocapture"])
        .env(PLANTED, end)
        .env("WIFFLETREE_FUZZ_SECONDS", "1")
        .env_remove("WIFFLETREE_FUZZ_SEED")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    if let Some(seed) = seed {
        command.env("WIFFLETREE_FUZZ_SEED", seed);
    }
    let mut child = command.spawn().unwrap();
    let pid = child.id() as i32;
    let mut output = child.stderr.take().unwrap();
    let (sender, read) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = vec![];
        let mut buffer = [0u8; 4096];
        while let Ok(count @ 1..) = output.read(&mut buffer) {
            text.extend(&buffer[..count]);
            let _ = sender.send(String::from_utf8_lossy(&text).into_owned());
        }
    });
    // As nextest stops a test that ran too long.
    let mut stopped = end != "stop";
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut text = String::new();
    loop {
        match read.recv_timeout(Duration::from_millis(200)) {
            Ok(more) => text = more,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(_) if Instant::now() > deadline => {
                let _ = child.kill();
                panic!("{end}: the process did not end\n{text}");
            }
            Err(_) => {}
        }
        let said = text.split_once("planted input ");
        if !stopped && said.is_some_and(|(_, rest)| rest.contains('\n')) {
            stopped = true;
            // SAFETY: a signal to the child, which has not been waited for.
            unsafe { libc::kill(pid, libc::SIGTERM) };
        }
    }
    assert!(!child.wait().unwrap().success(), "{end} passed\n{text}");
    let line = |before: &str| {
        text.split_once(before)
            .map(|(_, rest)| rest.lines().next().unwrap_or(""))
    };
    let seed = line("replay with WIFFLETREE_FUZZ_SEED=")
        .unwrap_or_else(|| panic!("{end}: no seed\n{text}"));
    let seed = seed.split('.').next().unwrap().to_owned();
    let said = text
        .split_once("The input was:\n")
        .map(|(_, rest)| rest.lines().next().unwrap());
    let said = said.unwrap_or_else(|| panic!("{end}: no input\n{text}"));
    if end != "hang after the last case" {
        assert_eq!(line("planted input "), Some(said), "{end}\n{text}");
    }
    (said.to_owned(), seed)
}
