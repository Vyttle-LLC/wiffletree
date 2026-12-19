//! The host's client socket, `<data folder>/host.sock`: JSON lines, a `Hello` first on every
//! connection, then requests answered in any order and, after `Subscribe`, events. `Session` is
//! that protocol over any transport; remote devices speak it over a WebSocket.
use crate::older_clients::{Paged, leave_out_councils, steps_to_tell};
use crate::remote::{DeviceConnection, RefusalCode};
use crate::service::{Requests, Service};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        io::AsRawFd,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};
use workspace_core::*;

const MAX_CONNECTIONS: usize = 64;
/// Requests one connection may have waiting for a reply.
const MAX_IN_FLIGHT: usize = 64;
const CAPABILITIES: [&str; 9] = [
    capability::EVENTS,
    capability::FILES,
    capability::FOLDERS,
    capability::RESTART_WHEN_IDLE,
    capability::UPLOADS,
    capability::ATTENTION,
    capability::RESUBSCRIBE,
    capability::DISCARD_UNCOMMITTED,
    capability::ASSISTANT_UPLOADS,
];
/// How long a stopping listener waits for the replies still being written, such as the answer
/// to the `StopAgentsAndQuit` that stopped the host.
const REPLY_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

pub struct Options {
    /// The app's client credential, which the human-only commands need.
    pub credential: String,
    /// The only user whose connections are served.
    pub owner: libc::uid_t,
    /// What `Welcome` names as the host's binary.
    pub binary: PathBuf,
}

/// `<data>/host.sock`, refused when longer than the platform's socket path limit.
pub fn socket_path(data: &Path) -> Result<PathBuf> {
    let path = data.join(SOCKET_FILE);
    // SAFETY: an all-zero `sockaddr_un` is valid; only its field's size is read.
    let limit = unsafe { std::mem::zeroed::<libc::sockaddr_un>() }
        .sun_path
        .len();
    let length = path.as_os_str().len();
    ensure!(
        length < limit,
        "The socket path {} is {length} bytes, longer than the {} this system allows; choose a data folder with a shorter path",
        path.display(),
        limit - 1
    );
    Ok(path)
}

/// Accepts connections until dropped, then removes the socket. Dropping it waits a moment for
/// replies still being written, which a stopped host answers at once.
pub struct Listener {
    path: PathBuf,
    stopping: Arc<AtomicBool>,
    replying: Arc<AtomicUsize>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        let _ = UnixStream::connect(&self.path);
        let _ = fs::remove_file(&self.path);
        let deadline = std::time::Instant::now() + REPLY_WAIT;
        while self.replying.load(Ordering::Relaxed) > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

/// Binds `host.sock` at mode 0600 in `data`, which is kept at 0700. The store lock is already
/// held, so a socket file left there is a previous host's.
pub fn listen(service: Service, data: &Path, options: Options) -> Result<Listener> {
    let path = socket_path(data)?;
    fs::set_permissions(data, fs::Permissions::from_mode(0o700))?;
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("Bind {}", path.display()))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let stopping = Arc::new(AtomicBool::new(false));
    let stop = stopping.clone();
    let replying = Arc::new(AtomicUsize::new(0));
    let all_replies = replying.clone();
    let options = Arc::new(options);
    std::thread::spawn(move || {
        let connections = Arc::new(AtomicUsize::new(0));
        for stream in listener.incoming() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Ok(stream) = stream else { continue };
            if peer_user(&stream).ok() != Some(options.owner) {
                continue;
            }
            if connections.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
                connections.fetch_sub(1, Ordering::Relaxed);
                continue;
            }
            let (requests, options, count) =
                (service.requests(), options.clone(), connections.clone());
            let replying = all_replies.clone();
            std::thread::spawn(move || {
                crate::runtime::serve_promptly();
                if let Err(error) = serve_connection(requests, &options, replying, stream) {
                    eprintln!("Host connection: {error:#}");
                }
                count.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
    Ok(Listener {
        path,
        stopping,
        replying,
    })
}

#[cfg(not(target_os = "linux"))]
fn peer_user(stream: &UnixStream) -> std::io::Result<libc::uid_t> {
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: the descriptor is a live socket and both pointers are valid for writes.
    match unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } {
        0 => Ok(uid),
        _ => Err(std::io::Error::last_os_error()),
    }
}
#[cfg(target_os = "linux")]
fn peer_user(stream: &UnixStream) -> std::io::Result<libc::uid_t> {
    // SAFETY: an all-zero `ucred` is valid, and the length matches it.
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let status = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    match status {
        0 => Ok(credentials.uid),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// Where a session is in its handshake.
enum Stage {
    AwaitingHello,
    /// No protocol in common: only `RestartHost`, and only on the host's own socket.
    Refused,
    Welcomed {
        protocol: u32,
        human: bool,
        knows: Knows,
        subscribed: bool,
    },
}

/// What a client's `Hello` says it can read, which an older client could not: the one place
/// that reads what a peer lists.
#[derive(Clone, Copy, Debug, Default)]
struct Knows {
    /// The `terminal` event and note.
    terminal: bool,
    /// Control's notes.
    control: bool,
    /// Councils, their members, the Council row and the method skills.
    councils: bool,
}
impl Knows {
    fn of(hello: &Hello) -> Self {
        let lists = |known| hello.capabilities.iter().any(|listed| listed == known);
        Self {
            terminal: lists(capability::TERMINAL),
            control: lists(capability::CONTROL_CHECK),
            councils: lists(capability::COUNCILS),
        }
    }
}

/// Who is on the other end of a session.
pub(crate) enum Peer {
    /// A client on the host's own socket, which is the host itself. The human-only commands
    /// need `credential` in its `Hello`.
    Local { credential: String },
    /// A paired device over the network; the host checks its access level for each command.
    /// `level` was its level when it connected, and a change closes the connection.
    Device {
        connection: Arc<DeviceConnection>,
        level: AccessLevel,
        /// Whether this host has terminals.
        terminals: bool,
    },
}
impl Peer {
    /// What `Welcome` lists.
    fn capabilities(&self) -> Vec<String> {
        let terminal = match self {
            Self::Device {
                level: AccessLevel::Control,
                terminals: true,
                ..
            } => Some(capability::TERMINAL),
            _ => None,
        };
        let control = match self {
            Self::Device {
                level: AccessLevel::Control,
                ..
            } => Some(capability::CONTROL_CHECK),
            _ => None,
        };
        (CAPABILITIES.into_iter().chain(terminal).chain(control))
            .map(String::from)
            .collect()
    }
}

/// Where a session's messages go, each one JSON message: a line on the socket, a text frame on
/// a WebSocket.
pub(crate) trait Outbox: Send + Sync {
    fn send(&self, message: Vec<u8>) -> Result<()>;
    /// Sends a message unless `dropped` is set before it is written.
    fn send_unless(&self, message: Vec<u8>, dropped: &Arc<AtomicBool>) -> Result<()> {
        match dropped.load(Ordering::SeqCst) {
            true => Ok(()),
            false => self.send(message),
        }
    }
    /// Whether messages wait to be written.
    fn is_waiting(&self) -> bool {
        false
    }
    /// Sends a request's reply; `false`, sending nothing, when the client has left too much
    /// uncollected for it. `large` is what `begin_large` gave for it.
    fn reply(&self, message: Vec<u8>, _large: Option<Permit>) -> Result<bool> {
        self.send(message).map(|()| true)
    }
    /// Waits until a request whose reply can be large may be answered, or says why it is not.
    fn begin_large(&self) -> Result<Permit, &'static str> {
        Ok(Box::new(()))
    }
}
/// Lets one reply that can be large be made, until it is dropped.
pub(crate) type Permit = Box<dyn Send>;

/// The answer to a request whose reply is more than its connection may hold.
const TOO_MUCH_WAITING: &str =
    "Too much is waiting to be read on this connection for this answer. Read it, then ask again.";

/// Whether a reply can be large for how small its request is, so a device's are answered
/// one at a time and the next waits until the device has collected enough.
fn answers_large(command: &Command) -> bool {
    matches!(
        command,
        Command::ReadFile { .. } | Command::ResolvePaths { .. } | Command::ListFolder { .. }
    )
}

/// Whether the reply, which is small, is sent however much waits: the connection is attached to
/// a terminal by then, and a device told otherwise would not know its token or what it is sent.
fn attaches(command: &Command) -> bool {
    matches!(
        command,
        Command::TerminalOpen { .. } | Command::TerminalAttach { .. }
    )
}

/// The event kinds a subscription sends; every kind when `None`.
type Kinds = Arc<Mutex<Option<Vec<EventKindName>>>>;

/// The host protocol over any transport: `Hello` first, then requests answered in any order
/// and, after `Subscribe`, events.
pub(crate) struct Session {
    requests: Requests,
    peer: Peer,
    binary: PathBuf,
    outbox: Arc<dyn Outbox>,
    in_flight: Arc<AtomicUsize>,
    /// The requests in flight whose reply can be large, counted apart so that they leave the
    /// others their room while they wait for their turn.
    large_in_flight: Arc<AtomicUsize>,
    /// The listener's count of replies being waited for or written, over every connection.
    replying: Arc<AtomicUsize>,
    stage: Stage,
    /// The subscription's queue, closed when the session ends, and the kinds it sends, which a
    /// later `Subscribe` changes.
    events: Option<(async_channel::Receiver<Event>, Kinds)>,
    /// When the message being handled was read, for the `host_ms` of its reply.
    read_at: Instant,
}
impl Session {
    pub(crate) fn new(
        requests: Requests,
        peer: Peer,
        binary: PathBuf,
        outbox: Arc<dyn Outbox>,
        replying: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            requests,
            peer,
            binary,
            outbox,
            in_flight: Arc::default(),
            large_in_flight: Arc::default(),
            replying,
            stage: Stage::AwaitingHello,
            events: None,
            read_at: Instant::now(),
        }
    }
    /// Handles one message the client sent, read at `read_at`.
    pub(crate) fn receive(&mut self, message: &[u8], read_at: Instant) -> Result<()> {
        self.read_at = read_at;
        match self.stage {
            Stage::AwaitingHello => self.hello(message),
            _ => self.request(message),
        }
    }
    fn hello(&mut self, line: &[u8]) -> Result<()> {
        let Ok(HelloLine { hello }) = serde_json::from_slice::<HelloLine>(line) else {
            return self.refuse(line, PROTOCOL_VERSION, "Send Hello first");
        };
        let answer = match choose_protocol(PROTOCOLS, hello.protocols) {
            Some(protocol) => {
                let human = match &self.peer {
                    Peer::Local { credential } => hello
                        .credential
                        .as_deref()
                        .is_some_and(|given| same_secret(given, credential)),
                    Peer::Device { .. } => false,
                };
                self.stage = Stage::Welcomed {
                    protocol,
                    human,
                    knows: Knows::of(&hello),
                    subscribed: false,
                };
                HelloAnswer::Welcome(Welcome {
                    protocol,
                    host_id: self.requests.host_id().into(),
                    host_version: host_version().into(),
                    epoch: self.requests.epoch(),
                    capabilities: self.peer.capabilities(),
                    binary: self.binary.clone(),
                })
            }
            None => {
                self.stage = Stage::Refused;
                HelloAnswer::Refused(Refusal {
                    host_protocols: PROTOCOLS,
                    client_protocols: hello.protocols,
                    host_version: host_version().into(),
                    working: self.requests.working(),
                })
            }
        };
        self.outbox.send(serde_json::to_vec(&answer)?)
    }
    fn request(&mut self, line: &[u8]) -> Result<()> {
        let request = match serde_json::from_slice::<Request>(line) {
            Ok(request) => request,
            Err(error) => {
                let protocol = self.protocol();
                // The error can quote a field, and a terminal command's may be what was typed and
                // Control's a secret.
                let invalid = match command_name(line).as_deref() {
                    Some(name) if name.starts_with("terminal_") => {
                        "Invalid terminal command".into()
                    }
                    Some(name) if name.starts_with("control_") => "Invalid Face ID command".into(),
                    _ => format!("Invalid command: {error}"),
                };
                return self.refuse(line, protocol, &invalid);
            }
        };
        let Request {
            version,
            id,
            mut command,
        } = request;
        let local = matches!(self.peer, Peer::Local { .. });
        let (protocol, human, knows) = match self.stage {
            Stage::Welcomed {
                protocol,
                human,
                knows,
                ..
            } => (protocol, human, knows),
            Stage::Refused if local && matches!(command, Command::RestartHost { .. }) => {
                (version, false, Knows::default())
            }
            Stage::Refused => {
                return self.reply(version, id, Err(
                    "This host shares no protocol with the client; only RestartHost is accepted".into(),
                ));
            }
            Stage::AwaitingHello => unreachable!("answered by hello"),
        };
        if version != protocol {
            return self.reply(
                version,
                id,
                Err(format!("Use protocol {protocol} on this connection")),
            );
        }
        // A device that may not is refused by its level, and the host's own socket here.
        if local && command.is_device_terminal() {
            return self.reply(version, id, Err(ONLY_FROM_A_DEVICE.into()));
        }
        if local && command.is_device_control() {
            return self.reply(version, id, Err(CONTROL_ONLY_FROM_A_DEVICE.into()));
        }
        if let Some(needed) = command.capability()
            && needed != capability::TERMINAL
            && !CAPABILITIES.contains(&needed)
        {
            return self.reply(
                version,
                id,
                Err(format!("This host does not offer {needed}")),
            );
        }
        if local && command.is_human_only() && !human {
            return self.reply(version, id, Err(
                "Only the Wiffletree app can give this command: its client credential is missing".into(),
            ));
        }
        match &command {
            Command::Subscribe { after, kinds } => {
                return self.subscribe(version, id, after.as_ref(), kinds.clone());
            }
            Command::Ping => return self.reply(version, id, Ok(serde_json::Value::Null)),
            _ => {}
        }
        let large = !local && answers_large(&command);
        let in_flight = match large {
            true => self.large_in_flight.clone(),
            false => self.in_flight.clone(),
        };
        if in_flight.fetch_add(1, Ordering::Relaxed) >= MAX_IN_FLIGHT {
            in_flight.fetch_sub(1, Ordering::Relaxed);
            return self.reply(
                version,
                id,
                Err("Too many requests are waiting for a reply".into()),
            );
        }
        // A Space's machine-local facts are the human's, like the commands that change them, and
        // so are the assistant's threads and conversation, the user's jobs and UI evaluator
        // runs, whose reasons can quote what an evaluator said.
        let hides_space_locals = local && !human && matches!(command, Command::Snapshot);
        let hides_terminal_notes = matches!(command, Command::Snapshot) && !knows.terminal;
        let hides_control_notes = matches!(command, Command::Snapshot) && !knows.control;
        // A client that does not read councils is sent none, and saves what it was sent.
        let council_members = (!knows.councils).then(|| self.requests.council_members().clone());
        if !knows.councils
            && let Command::SetModelSelection {
                keep_council_row, ..
            }
            | Command::SetSpaceModels {
                keep_council_row, ..
            } = &mut command
        {
            *keep_council_row = true;
        }
        // Closes once the reply has been sent, when its thread ends.
        let (sending, reply_sent) = async_channel::bounded::<()>(1);
        let attaches = attaches(&command);
        // Its page, filled past what it is not sent, by reading further back as the host does.
        let paged = council_members.as_ref().and_then(|_| Paged::of(&command));
        let requests = self.requests.clone();
        let connection = match &self.peer {
            Peer::Local { .. } => None,
            Peer::Device { connection, .. } => Some(connection.clone()),
        };
        let code = RefusalCode::default();
        // Each further read goes the way the client's own did: a device's is checked again,
        // and a refusal's code is the reply's.
        let read_further = {
            let (requests, connection, code) = (requests.clone(), connection.clone(), code.clone());
            move |read| {
                // Closes once it is answered, which is all the further read's reply needs.
                let (_answered, sent) = async_channel::bounded::<()>(1);
                let asked = match &connection {
                    None => requests.request(read),
                    Some(connection) => requests.request_from(connection, read, sent, code.clone()),
                };
                (asked?.recv_blocking()).unwrap_or_else(|_| Err("Workspace stopped".into()))
            }
        };
        let ask = {
            let code = code.clone();
            move || match &connection {
                None => requests.request(command),
                Some(connection) => requests.request_from(connection, command, reply_sent, code),
            }
        };
        // A large one is asked only in its turn; every other at once, so they keep their order.
        let (asked, ask) = match large {
            true => (None, Some(ask)),
            false => (Some(ask()), None),
        };
        let outbox = self.outbox.clone();
        let (replying, read_at) = (self.replying.clone(), self.read_at);
        replying.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            // It serializes the reply, the snapshot included, which the app waits on.
            crate::runtime::serve_promptly();
            let _sending = sending;
            let (sent, permit) = match (asked, ask) {
                (Some(asked), _) => (asked, None),
                (None, Some(ask)) => match outbox.begin_large() {
                    Ok(permit) => (ask(), Some(permit)),
                    Err(refusal) => (Err(refusal.into()), None),
                },
                (None, None) => unreachable!("a request is asked now or in its turn"),
            };
            let mut result = sent.and_then(|receive| {
                (receive.recv_blocking()).unwrap_or_else(|_| Err("Workspace stopped".into()))
            });
            if hides_space_locals
                && let Ok(snapshot) = &mut result
                && let Some(fields) = snapshot.as_object_mut()
            {
                fields.remove("space_locals");
                fields.remove("threads");
                fields.remove("held");
                fields.remove("jobs");
                fields.remove("conversation");
                fields.remove("evaluations");
                fields.remove("evaluator_permissions");
            }
            if hides_terminal_notes && let Ok(snapshot) = &mut result {
                leave_out_terminal_notes(snapshot);
            }
            if hides_control_notes && let Ok(snapshot) = &mut result {
                leave_out_control_notes(snapshot);
            }
            if let Some(members) = &council_members
                && let Ok(answer) = result
            {
                result = match &paged {
                    Some(paged) => {
                        // A copy: the host seats members, which waits for every reader.
                        let ids = members.ids().clone();
                        paged.fill(answer, &ids, read_further)
                    }
                    None => {
                        let mut answer = answer;
                        leave_out_councils(&mut answer, &members.ids()).map(|()| answer)
                    }
                };
            }
            // Dropped before it is sent, so only the message is held while the client collects.
            let message = |id, result, code: Option<&&str>| {
                let mut answer = response(version, id, result);
                answer.code = code.map(|code| String::from(*code));
                answer.host_ms = Some(read_at.elapsed().as_millis() as u64);
                serde_json::to_vec(&answer)
            };
            if let Ok(reply) = message(id.clone(), result, code.get()) {
                let sent = match attaches {
                    true => outbox.send(reply).map(|()| true),
                    false => outbox.reply(reply, permit),
                };
                if matches!(sent, Ok(false))
                    && let Ok(refusal) = message(id, Err(TOO_MUCH_WAITING.into()), None)
                {
                    let _ = outbox.send(refusal);
                }
            }
            in_flight.fetch_sub(1, Ordering::Relaxed);
            replying.fetch_sub(1, Ordering::Relaxed);
        });
        Ok(())
    }
    fn subscribe(
        &mut self,
        version: u32,
        id: String,
        after: Option<&Cursor>,
        kinds: Option<Vec<EventKindName>>,
    ) -> Result<()> {
        let Stage::Welcomed {
            subscribed,
            human,
            knows,
            ..
        } = &mut self.stage
        else {
            unreachable!("only a welcomed session subscribes")
        };
        let terminal_events = *human && knows.terminal;
        let council_members = (!knows.councils).then(|| self.requests.council_members().clone());
        if std::mem::replace(subscribed, true) {
            return self.subscribe_again(version, id, after, kinds);
        }
        let mut subscription = self.requests.subscribe(after);
        // A subscriber with no count yet, or one told to start over, gets the current one.
        let starting = after.is_none()
            || matches!(
                &subscription.missed[..],
                [Event {
                    kind: EventKind::Resync,
                    ..
                }]
            );
        if let Some(count) = subscription.attention.filter(|_| starting) {
            subscription.missed.push(Event {
                cursor: subscription.cursor.clone(),
                kind: count.kind(),
            });
        }
        let wanted = Kinds::new(Mutex::new(kinds));
        self.events = Some((subscription.events.clone(), wanted.clone()));
        let cursor = subscription.cursor.clone();
        self.reply(
            version,
            id,
            Ok(serde_json::to_value(Subscribed { cursor })?),
        )?;
        let outbox = self.outbox.clone();
        let wanted = move |event: &Event| {
            if matches!(event.kind, EventKind::Terminal { .. }) && !terminal_events {
                return false;
            }
            let kinds = wanted.lock().unwrap_or_else(|e| e.into_inner());
            match (kinds.as_ref(), event.kind.name()) {
                (Some(kinds), Some(name)) => kinds.contains(&name),
                _ => true,
            }
        };
        std::thread::spawn(move || {
            let live = std::iter::from_fn(|| subscription.events.recv_blocking().ok());
            for mut event in subscription.missed.into_iter().chain(live) {
                if !wanted(&event) {
                    continue;
                }
                if let Some(members) = &council_members {
                    match &mut event.kind {
                        EventKind::Steps { sessions } => {
                            *sessions = steps_to_tell(sessions, &members.ids());
                            if sessions.is_empty() {
                                continue;
                            }
                        }
                        // Its list leaves them out too.
                        EventKind::Attention {
                            count,
                            method_questions,
                        } => *count -= std::mem::take(method_questions),
                        _ => {}
                    }
                }
                let Ok(message) = serde_json::to_vec(&EventLine { event }) else {
                    continue;
                };
                if outbox.send(message).is_err() {
                    break;
                }
            }
        });
        Ok(())
    }
    /// Changes a live subscription's kinds, answered with `null`: events go on from where they
    /// were, under the new kinds from the next one, with no new cursor and none missed.
    fn subscribe_again(
        &self,
        version: u32,
        id: String,
        after: Option<&Cursor>,
        kinds: Option<Vec<EventKindName>>,
    ) -> Result<()> {
        let Some((_, wanted)) = &self.events else {
            unreachable!("a subscribed session keeps its kinds")
        };
        if after.is_some() {
            return self.reply(version, id, Err(
                "This connection is already subscribed; send Subscribe without after to change its kinds".into(),
            ));
        }
        *wanted.lock().unwrap_or_else(|e| e.into_inner()) = kinds;
        self.reply(version, id, Ok(serde_json::Value::Null))
    }
    pub(crate) fn awaits_hello(&self) -> bool {
        matches!(self.stage, Stage::AwaitingHello)
    }
    /// Whether the refusal was the last thing this connection is to be sent: a device that was
    /// refused has no command left to give. The host's own socket stays open for `RestartHost`.
    pub(crate) fn ends_after_refusal(&self) -> bool {
        matches!(
            (&self.stage, &self.peer),
            (Stage::Refused, Peer::Device { .. })
        )
    }
    fn protocol(&self) -> u32 {
        match self.stage {
            Stage::Welcomed { protocol, .. } => protocol,
            _ => PROTOCOL_VERSION,
        }
    }
    /// Answers a message that is not a command it can run, with its id when it has one.
    fn refuse(&self, line: &[u8], version: u32, error: &str) -> Result<()> {
        let id = serde_json::from_slice::<serde_json::Value>(line)
            .ok()
            .and_then(|v| v["id"].as_str().map(String::from))
            .unwrap_or_else(|| "invalid".into());
        self.reply(version, id, Err(error.into()))
    }
    fn reply(
        &self,
        version: u32,
        id: String,
        result: std::result::Result<serde_json::Value, String>,
    ) -> Result<()> {
        let mut answer = response(version, id, result);
        answer.host_ms = Some(self.read_at.elapsed().as_millis() as u64);
        self.outbox.send(serde_json::to_vec(&answer)?)
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Some((events, _)) = self.events.take() {
            events.close();
        }
    }
}

/// A socket connection: JSON lines, each written whole.
struct Lines(Mutex<UnixStream>);
impl Outbox for Lines {
    fn send(&self, mut message: Vec<u8>) -> Result<()> {
        message.push(b'\n');
        let mut stream = self.0.lock().unwrap_or_else(|e| e.into_inner());
        stream.write_all(&message)?;
        Ok(stream.flush()?)
    }
}

/// Serves one connection on the socket until it closes.
fn serve_connection(
    requests: Requests,
    options: &Options,
    replying: Arc<AtomicUsize>,
    stream: UnixStream,
) -> Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let peer = Peer::Local {
        credential: options.credential.clone(),
    };
    let outbox = Arc::new(Lines(Mutex::new(stream)));
    let mut session = Session::new(requests, peer, options.binary.clone(), outbox, replying);
    loop {
        let mut line = Vec::new();
        let count = (&mut reader)
            .take(MAX_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut line)?;
        if count == 0 {
            return Ok(());
        }
        ensure!(
            line.len() <= MAX_LINE_BYTES,
            "A line exceeds the 256 KiB bound"
        );
        session.receive(&line, Instant::now())?;
    }
}

fn response(
    version: u32,
    id: String,
    result: std::result::Result<serde_json::Value, String>,
) -> Response {
    let (result, error) = match result {
        Ok(value) => (Some(value), None),
        Err(error) => (None, Some(error)),
    };
    Response {
        version,
        id,
        result,
        error,
        code: None,
        host_ms: None,
    }
}

/// The answer to a device's terminal command that no device's connection gave.
pub(crate) const ONLY_FROM_A_DEVICE: &str = "A terminal can only be used from a paired device";

/// Takes the notes about terminals out of a snapshot for a client that did not say it knows
/// them: one from before them could read none of it.
pub fn leave_out_terminal_notes(snapshot: &mut serde_json::Value) {
    if let Some(notes) = snapshot["workspace_notes"].as_array_mut() {
        notes.retain(|note| note["note"] != "terminal");
    }
}

/// Takes the notes about Face ID for Control out of a snapshot, likewise.
pub fn leave_out_control_notes(snapshot: &mut serde_json::Value) {
    if let Some(notes) = snapshot["workspace_notes"].as_array_mut() {
        notes.retain(|note| note["note"] != "control");
    }
}

/// Takes out of a snapshot what a script may not know: it sends no `Hello` to say that it does.
pub fn leave_out_what_scripts_may_not_know(snapshot: &mut serde_json::Value) {
    leave_out_terminal_notes(snapshot);
    leave_out_control_notes(snapshot);
}

/// The command a message that could not be read as one names.
fn command_name(message: &[u8]) -> Option<String> {
    let message = serde_json::from_slice::<serde_json::Value>(message).ok()?;
    Some(message["command"]["type"].as_str()?.to_owned())
}

/// Compares in time that does not depend on where the secrets differ.
fn same_secret(given: &str, expected: &str) -> bool {
    face_id::same_bytes(given.as_bytes(), expected.as_bytes())
}

pub fn host_version() -> &'static str {
    build_version()
}

/// Reads the child host's credential, the first line of its standard input, one byte at a time
/// so nothing after it is consumed.
pub fn read_credential(input: &mut impl Read) -> Result<String> {
    let mut line = Vec::new();
    let mut byte = [0u8];
    while input.read(&mut byte)? == 1 && byte[0] != b'\n' {
        line.push(byte[0]);
        ensure!(line.len() <= 1024, "The credential line is too long");
    }
    let credential = String::from_utf8(line)?.trim().to_owned();
    if credential.is_empty() {
        bail!("No client credential on standard input");
    }
    Ok(credential)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_from_another_user_is_closed_before_any_request_is_read() {
        let data = tempfile::tempdir().unwrap();
        let disk = crate::DiskRoots::isolated(data.path());
        let helper = std::env::current_exe().unwrap();
        let service =
            Service::start_with_disk(data.path().into(), helper, Default::default(), disk).unwrap();
        // SAFETY: getuid cannot fail.
        let me = unsafe { libc::getuid() };
        let options = Options {
            credential: "secret".into(),
            owner: me + 1,
            binary: PathBuf::new(),
        };
        let listener = listen(service.clone(), data.path(), options).unwrap();
        let path = socket_path(data.path()).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let mut stream = UnixStream::connect(&path).unwrap();
        let hello = r#"{"hello":{"protocols":[2,2],"app_version":"t","client":{"name":"t","kind":"script"}}}"#;
        let _ = writeln!(stream, "{hello}");
        let mut answer = String::new();
        let read = stream.read_to_string(&mut answer);
        assert!(read.is_err() || answer.is_empty(), "answered: {answer}");
        drop(listener);
        service.shutdown();
    }

    /// The host's own socket, owned by this user, and a connection to it with a reader.
    fn own_socket() -> (
        tempfile::TempDir,
        Service,
        Listener,
        impl Fn() -> (UnixStream, BufReader<UnixStream>),
    ) {
        let data = tempfile::tempdir().unwrap();
        let disk = crate::DiskRoots::isolated(data.path());
        let helper = std::env::current_exe().unwrap();
        let service =
            Service::start_with_disk(data.path().into(), helper, Default::default(), disk).unwrap();
        // SAFETY: getuid cannot fail.
        let owner = unsafe { libc::getuid() };
        let options = Options {
            credential: "secret".into(),
            owner,
            binary: PathBuf::new(),
        };
        let listener = listen(service.clone(), data.path(), options).unwrap();
        let path = socket_path(data.path()).unwrap();
        let connect = move || {
            let stream = UnixStream::connect(&path).unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let reader = BufReader::new(stream.try_clone().unwrap());
            (stream, reader)
        };
        (data, service, listener, connect)
    }

    fn hello_with(protocols: &str) -> String {
        format!(
            r#"{{"hello":{{"protocols":{protocols},"app_version":"t","client":{{"name":"t","kind":"script"}}}}}}"#
        )
    }

    fn read_line(reader: &mut BufReader<UnixStream>) -> serde_json::Value {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("{error}: {line:?}"))
    }

    /// The host's own socket stays open after a refusal, for the `RestartHost` an app sends to
    /// replace a host it shares no protocol with; any other command is refused and runs nothing.
    #[test]
    fn the_hosts_own_socket_answers_no_shared_protocol_with_a_refusal_and_takes_only_a_restart() {
        let (_data, service, listener, connect) = own_socket();
        let before = service.request(Command::Snapshot).unwrap().recv_blocking();
        let unshared = [
            "[3,4]",
            "[0,0]",
            "[4294967295,4294967295]",
            "[2,1]",
            "[9,0]",
        ];
        for protocols in unshared {
            let (mut stream, mut reader) = connect();
            writeln!(stream, "{}", hello_with(protocols)).unwrap();
            let answer = read_line(&mut reader);
            let refusal: Refusal = serde_json::from_value(answer["refused"].clone()).unwrap();
            assert_eq!(refusal.host_protocols, PROTOCOLS, "{protocols}");
            assert_eq!(
                serde_json::to_string(&refusal.client_protocols).unwrap(),
                protocols
            );
            for id in ["first", "second"] {
                let create = format!(
                    r#"{{"version":4,"id":"{id}","command":{{"type":"create_project","name":"Late"}}}}"#
                );
                writeln!(stream, "{create}").unwrap();
                let answer = read_line(&mut reader);
                assert_eq!(answer["id"], id);
                assert_eq!(
                    answer["error"],
                    "This host shares no protocol with the client; only RestartHost is accepted"
                );
            }
        }
        let after = service.request(Command::Snapshot).unwrap().recv_blocking();
        assert_eq!(after.unwrap().unwrap(), before.unwrap().unwrap());
        drop(listener);
        service.shutdown();
    }

    /// Lists that are not two numbers are not a `Hello`: the answer says so, nothing runs, and
    /// the connection may send a `Hello` again.
    #[test]
    fn a_hello_with_a_malformed_list_on_the_hosts_own_socket_is_answered_and_may_be_sent_again() {
        let (_data, service, listener, connect) = own_socket();
        let too_long = format!("[{}]", vec!["2"; 10_000].join(","));
        let malformed = [
            "[]",
            "[2]",
            "[2,2,2]",
            &too_long,
            "[-1,2]",
            "[1.5,2]",
            r#"["1","2"]"#,
        ];
        for protocols in malformed {
            let (mut stream, mut reader) = connect();
            writeln!(stream, "{}", hello_with(protocols)).unwrap();
            let answer = read_line(&mut reader);
            assert_eq!(answer["error"], "Send Hello first");
            writeln!(stream, "{}", hello_with("[2,2]")).unwrap();
            assert!(read_line(&mut reader).get("welcome").is_some());
        }
        drop(listener);
        service.shutdown();
    }

    #[test]
    fn a_socket_path_over_the_limit_is_refused() {
        let long = PathBuf::from("/tmp").join("d".repeat(120));
        let error = socket_path(&long).unwrap_err();
        assert!(error.to_string().contains("longer than"), "{error}");
        assert!(socket_path(Path::new("/tmp/short")).is_ok());
    }

    #[test]
    fn the_credential_is_the_first_line_only() {
        let mut input: &[u8] = b"abc\nrest";
        assert_eq!(read_credential(&mut input).unwrap(), "abc");
        assert_eq!(input, b"rest");
        assert!(read_credential(&mut &b""[..]).is_err());
    }

    /// What a session sends, each message as JSON.
    struct Sent(async_channel::Sender<serde_json::Value>);
    impl Outbox for Sent {
        fn send(&self, message: Vec<u8>) -> Result<()> {
            Ok(self.0.send_blocking(serde_json::from_slice(&message)?)?)
        }
    }

    /// A local session welcomed with `capabilities`, to requests that know member `member-1`, and
    /// what it sends.
    fn welcomed(
        requests: Requests,
        capabilities: &[&str],
    ) -> (Session, async_channel::Receiver<serde_json::Value>) {
        let peer = Peer::Local {
            credential: "secret".into(),
        };
        welcomed_as(peer, requests, capabilities)
    }
    fn welcomed_as(
        peer: Peer,
        requests: Requests,
        capabilities: &[&str],
    ) -> (Session, async_channel::Receiver<serde_json::Value>) {
        requests.council_members().add("member-1");
        let (sent, received) = async_channel::unbounded();
        let outbox = Arc::new(Sent(sent));
        let mut session = Session::new(requests, peer, PathBuf::new(), outbox, Arc::default());
        let hello = serde_json::json!({"hello": {"protocols": [2, 2], "app_version": "t",
            "client": {"name": "t", "kind": "desktop"}, "capabilities": capabilities}});
        session
            .receive(hello.to_string().as_bytes(), Instant::now())
            .unwrap();
        received.recv_blocking().unwrap();
        (session, received)
    }
    fn ask(session: &mut Session, command: Command) {
        let request = Request {
            version: PROTOCOL_VERSION,
            id: "r".into(),
            command,
        };
        let line = serde_json::to_vec(&request).unwrap();
        session.receive(&line, Instant::now()).unwrap();
    }

    #[test]
    fn a_client_that_does_not_read_councils_is_sent_none_and_its_save_keeps_the_row() {
        let answering = || {
            Requests::scripted(|command, reply| {
                let answer = match command {
                    Command::SetModelSelection {
                        keep_council_row, ..
                    } => serde_json::json!({"kept": keep_council_row}),
                    _ => serde_json::json!({"sessions": [{"id": "c", "role": "implementer"},
                        {"id": "member-1", "role": "council_member"}]}),
                };
                let _ = reply.try_send(Ok(answer));
            })
        };
        for (capabilities, members, kept) in [
            (&["terminal"][..], 1, true),
            (&["terminal", "councils"][..], 2, false),
        ] {
            let (mut session, sent) = welcomed(answering(), capabilities);
            ask(&mut session, Command::Snapshot);
            let read = sent.recv_blocking().unwrap();
            let sessions = read["result"]["sessions"].as_array().unwrap();
            assert_eq!(sessions.len(), members, "{capabilities:?}");
            let selection = Box::new(ModelSelection::default());
            ask(
                &mut session,
                Command::SetModelSelection {
                    selection,
                    verification: None,
                    keep_council_row: false,
                },
            );
            let saved = sent.recv_blocking().unwrap();
            assert_eq!(saved["result"]["kept"], kept, "{capabilities:?}");
        }
    }

    #[test]
    fn a_client_that_does_not_read_councils_is_told_of_no_members_steps() {
        for (capabilities, told) in [
            (&[][..], vec![vec!["c"]]),
            (
                &["councils"][..],
                vec![vec!["c", "member-1"], vec!["member-1"]],
            ),
        ] {
            let requests = Requests::scripted(|_, _| {});
            let events = requests.events().clone();
            let (mut session, sent) = welcomed(requests, capabilities);
            let subscribe = Command::Subscribe {
                after: None,
                kinds: None,
            };
            ask(&mut session, subscribe);
            sent.recv_blocking().unwrap();
            for steps in [&["c", "member-1"][..], &["member-1"]] {
                let steps = steps.iter().map(|id| id.to_string()).collect();
                events.emit(crate::events::Changes {
                    steps,
                    ..Default::default()
                });
            }
            events.emit(crate::events::Changes {
                state: true,
                ..Default::default()
            });
            let mut sessions = vec![];
            loop {
                let event = sent.recv_blocking().unwrap();
                match event["event"]["kind"].as_str() {
                    Some("steps") => sessions.push(event["event"]["sessions"].clone()),
                    _ => break,
                }
            }
            let told = serde_json::json!(told);
            assert_eq!(serde_json::Value::from(sessions), told, "{capabilities:?}");
        }
    }

    #[test]
    fn the_count_a_client_that_does_not_read_councils_is_sent_leaves_out_method_questions() {
        use crate::events::{AttentionCount, Changes};
        let count = |count, method_questions| AttentionCount {
            count,
            method_questions,
        };
        for (capabilities, told) in [(&[][..], [1, 2]), (&["councils"][..], [2, 3])] {
            let requests = Requests::scripted(|_, _| {});
            let events = requests.events().clone();
            events.know_attention(count(2, 1));
            let (mut session, sent) = welcomed(requests, capabilities);
            let subscribe = Command::Subscribe {
                after: None,
                kinds: None,
            };
            ask(&mut session, subscribe);
            sent.recv_blocking().unwrap();
            events.emit(Changes {
                attention: Some(count(3, 1)),
                ..Default::default()
            });
            let counts = [(); 2].map(|()| {
                let event = sent.recv_blocking().unwrap();
                event["event"]["count"].as_u64().unwrap()
            });
            assert_eq!(counts, told, "{capabilities:?}");
        }
    }

    #[test]
    fn a_devices_page_is_filled_by_reads_the_host_checks_as_that_devices() {
        use crate::remote::{DeviceConnection, ToActor};
        // Only a device's commands reach this host's actor; one on the local lane is lost.
        let (told, heard) = async_channel::unbounded();
        let peer = Peer::Device {
            connection: DeviceConnection::for_tests(1, "a"),
            level: AccessLevel::Control,
            terminals: false,
        };
        let (mut session, sent) = welcomed_as(peer, Requests::telling(told), &[]);
        let activity = |before| Command::Activity {
            project_id: "p".into(),
            before,
            limit: 2,
        };
        let entry =
            |sequence, session| serde_json::json!({"sequence": sequence, "session_id": session});
        ask(&mut session, activity(None));
        let pages = [
            (None, [entry(4, "member-1"), entry(3, "member-1")]),
            (Some(3), [entry(2, "c"), entry(1, "c")]),
        ];
        for (before, page) in pages {
            let deadline = Instant::now() + std::time::Duration::from_secs(5);
            let (command, reply) = loop {
                match heard.try_recv() {
                    Ok(ToActor::Command { command, reply, .. }) => break (command, reply),
                    Ok(_) => {}
                    Err(_) if Instant::now() < deadline => std::thread::yield_now(),
                    Err(_) => panic!("no device read before {before:?}"),
                }
            };
            let json = |command| serde_json::to_value(command).unwrap();
            assert_eq!(json(command), json(activity(before)));
            reply.try_send(Ok(serde_json::json!(page))).unwrap();
        }
        let read = sent.recv_blocking().unwrap();
        assert_eq!(
            read["result"],
            serde_json::json!([entry(2, "c"), entry(1, "c")])
        );
    }

    #[test]
    fn secrets_must_match_exactly() {
        assert!(same_secret("abc", "abc"));
        assert!(!same_secret("abd", "abc"));
        assert!(!same_secret("ab", "abc"));
    }
}
