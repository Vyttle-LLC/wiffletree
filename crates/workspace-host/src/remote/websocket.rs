//! A paired device's connection on `/v1`: the challenge, then the host protocol, one JSON
//! message per text frame, until either side closes it.
use super::{
    DeviceConnection, Identity, Shared, ToActor,
    held::{IDLE_BYTES, Share},
    listener::{self, ServerSocket, Tracked},
    slots::Holder,
};
use crate::socket::{Outbox, Peer, Permit, Session};
use anyhow::{Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::VecDeque,
    fs::File,
    io::{ErrorKind, Read, Write},
    os::fd::{AsRawFd, FromRawFd},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::ThreadId,
    time::{Duration, Instant},
};
use tungstenite::{
    Message,
    protocol::{CloseFrame, frame::coding::CloseCode},
};
use workspace_core::{
    AccessLevel, Challenge, ChallengeAnswer, ChallengeVerdict, UNPAIRED, pairing,
};

/// How long the I/O thread sleeps with nothing to do before it looks again.
pub(super) const IDLE_POLL: Duration = Duration::from_secs(15);

pub(super) fn send(socket: &mut ServerSocket, value: &impl Serialize) -> Result<()> {
    listener::begin_step(socket);
    socket.send(Message::text(serde_json::to_string(value)?))?;
    Ok(())
}

/// The next text message, as `T`.
pub(super) fn receive<T: DeserializeOwned>(socket: &mut ServerSocket) -> Result<T> {
    listener::begin_step(socket);
    loop {
        match socket.read()? {
            Message::Text(text) => return Ok(serde_json::from_str(&text)?),
            Message::Close(_) => bail!("The device closed the connection"),
            _ => {}
        }
    }
}

pub(super) fn serve(
    mut socket: ServerSocket,
    identity: &Identity,
    tracked: &Tracked,
) -> Result<()> {
    let shared = &tracked.shared;
    let challenge = workspace_core::new_credential()?.into_bytes();
    let host_id = identity.key.id();
    send(
        &mut socket,
        &Challenge {
            challenge: BASE64.encode(&challenge),
            host_id: host_id.clone(),
        },
    )?;
    let answer: ChallengeAnswer = receive(&mut socket)?;
    // Claimed before the actor checks it, so a removal meanwhile still closes this connection.
    shared.claim(tracked.id, &answer.device_id);
    let answered = pairing::challenge_message(&challenge, &host_id, &answer.device_id)
        .ok()
        .zip(BASE64.decode(&answer.signature).ok());
    let level = match answered {
        Some((signed, signature)) => {
            let Ok(level) = authenticate(shared, &answer.device_id, signed, signature) else {
                // No verdict, since the device forgets a host that says Unpaired: it closes and
                // tries again.
                close(
                    &mut socket,
                    CloseCode::Away,
                    "The host could not check this device",
                );
                return Ok(());
            };
            level
        }
        None => None,
    };
    let Some(level) = level else {
        send(&mut socket, &ChallengeVerdict::Unpaired)?;
        close(&mut socket, CloseCode::Policy, UNPAIRED);
        return Ok(());
    };
    let advanced = tracked.advance(Holder::Device(answer.device_id.clone()));
    // It is shown as connected from now, and when it was.
    let _ = shared.requests.tell(ToActor::Changed);
    advanced?;
    send(&mut socket, &ChallengeVerdict::Accepted { level })?;
    let served = pump(socket, tracked, answer.device_id, level);
    let _ = shared.requests.tell(ToActor::Changed);
    served
}

/// The device's level once the actor has checked its signature, `None` when the host does not
/// know it; an error when the host could not check it, as while it stops.
fn authenticate(
    shared: &Shared,
    device: &str,
    signed: Vec<u8>,
    signature: Vec<u8>,
) -> Result<Option<AccessLevel>> {
    let (reply, verdict) = async_channel::bounded(1);
    shared.requests.tell_first(ToActor::Authenticate {
        device: device.into(),
        signed,
        signature,
        reply,
    })?;
    Ok(verdict.recv_blocking()?)
}

fn close(socket: &mut ServerSocket, code: CloseCode, reason: &str) {
    let _ = socket.close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }));
    let _ = socket.flush();
}

/// Replies the I/O thread may hold for the device before the connection is closed as stuck: a
/// device that sends that many requests the connection answers itself, such as `Ping`, without
/// reading their replies.
const OWN_REPLIES: usize = 1024;
/// What a device over `IDLE_BYTES` collects in each `Limits::collect`, or it is closed as stuck.
const COLLECTED_BYTES: u64 = 256 << 10;
/// Messages read from the device before what waits for it is written.
const READ_AT_ONCE: usize = 64;

/// Messages for the device: queued for the I/O thread, which a byte on a pipe wakes. Other
/// threads wait for room in `queue`; the I/O thread's own replies go to `own`, since it is the
/// one that drains both and must never wait on itself.
struct Frames {
    queue: async_channel::Sender<Frame>,
    own: Mutex<VecDeque<Vec<u8>>>,
    io_thread: ThreadId,
    wake: File,
    held: Share,
}
/// A message for the device, its size counted as held until the network has it.
struct Frame {
    message: Vec<u8>,
    /// It is not sent once this is set. Kept until the network has the message, as whoever may
    /// set it counts those that keep it.
    dropped: Option<Arc<AtomicBool>>,
}
impl Frame {
    fn is_dropped(&self) -> bool {
        (self.dropped.as_ref()).is_some_and(|dropped| dropped.load(Ordering::SeqCst))
    }
}
impl Outbox for Frames {
    fn send(&self, message: Vec<u8>) -> Result<()> {
        if std::thread::current().id() == self.io_thread {
            let mut own = self.own.lock().unwrap_or_else(|e| e.into_inner());
            anyhow::ensure!(
                own.len() < OWN_REPLIES && self.held.reserve(message.len()),
                "The device sends requests without reading their replies"
            );
            own.push_back(message);
            return Ok(());
        }
        self.held.add(message.len());
        self.queue(message, None)
    }
    fn send_unless(&self, message: Vec<u8>, dropped: &Arc<AtomicBool>) -> Result<()> {
        self.held.add(message.len());
        self.queue(message, Some(dropped.clone()))
    }
    fn is_waiting(&self) -> bool {
        !self.queue.is_empty()
    }
    fn reply(&self, message: Vec<u8>, large: Option<Permit>) -> Result<bool> {
        let fits = self.held.reserve(message.len());
        // Before it is queued, which can wait on this connection, so no other waits on it.
        drop(large);
        if !fits {
            return Ok(false);
        }
        self.queue(message, None).map(|()| true)
    }
    fn begin_large(&self) -> Result<Permit, &'static str> {
        Ok(Box::new(self.held.begin_large()?))
    }
}
impl Frames {
    /// Queues a message already counted as held.
    fn queue(&self, message: Vec<u8>, dropped: Option<Arc<AtomicBool>>) -> Result<()> {
        self.queue
            .send_blocking(Frame { message, dropped })
            .map_err(|_| anyhow::anyhow!("The device's connection closed"))?;
        let _ = (&self.wake).write(&[1]);
        Ok(())
    }
    /// The next message to write: the I/O thread's own replies first.
    fn next(&self, queued: &async_channel::Receiver<Frame>) -> Option<Frame> {
        let own = self
            .own
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front();
        if let Some(message) = own {
            return Some(Frame {
                message,
                dropped: None,
            });
        }
        loop {
            let frame = queued.try_recv().ok()?;
            if !frame.is_dropped() {
                return Some(frame);
            }
            self.held.release(frame.message.len());
        }
    }
}

/// The messages the I/O thread writes. However it ends, a panic included, what is still queued
/// goes, and the connection's share is the device's again, though requests still hold `Frames`.
struct Queued {
    messages: async_channel::Receiver<Frame>,
    outbox: Arc<Frames>,
}
impl Drop for Queued {
    fn drop(&mut self) {
        self.messages.close();
        while self.messages.try_recv().is_ok() {}
        self.outbox.held.close();
    }
}

/// The message being written, held until the network has all of it.
#[derive(Default)]
struct Writing {
    bytes: usize,
    /// Keeps it counted as held by the connection, for the limits and for closing one that
    /// holds too long.
    _dropped: Option<Arc<AtomicBool>>,
    /// The WebSocket pings read since everything was last written.
    pings: usize,
}
impl Writing {
    /// Writes what waits until there is no more or the network is full, and says which. One
    /// message at a time, so what is held is known, and the rest stays queued, where it can
    /// still be dropped.
    fn write<S: Read + Write>(
        &mut self,
        socket: &mut tungstenite::WebSocket<S>,
        outbox: &Frames,
        queued: &async_channel::Receiver<Frame>,
    ) -> tungstenite::Result<bool> {
        loop {
            match socket.flush() {
                Ok(()) => {}
                Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                    return Ok(true);
                }
                Err(error) => return Err(error),
            }
            outbox.held.release(self.bytes);
            *self = Self::default();
            let Some(Frame { message, dropped }) = outbox.next(queued) else {
                return Ok(false);
            };
            (self.bytes, self._dropped) = (message.len(), dropped);
            match socket.write(text(message)) {
                Ok(()) => {}
                Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// Reads requests and writes replies and events on one thread, with the socket non-blocking,
/// until the device or the host closes the connection.
fn pump(
    mut socket: ServerSocket,
    tracked: &Tracked,
    device: String,
    level: AccessLevel,
) -> Result<()> {
    let shared = &tracked.shared;
    keep_alive(&socket.get_ref().sock)?;
    let (wake_read, wake_write) = pipe()?;
    let (queue, queued) = async_channel::bounded(64);
    let outbox = Arc::new(Frames {
        queue,
        own: Mutex::default(),
        io_thread: std::thread::current().id(),
        wake: wake_write,
        held: shared.held.open(&device, tracked.id),
    });
    let queued = Queued {
        messages: queued,
        outbox: outbox.clone(),
    };
    let device = shared.of_device(tracked.id, device, tracked.caller, outbox.clone())?;
    let device = Arc::new(device);
    let _gone = Gone(&device, shared);
    let mut session = Session::new(
        shared.requests.clone(),
        Peer::Device {
            connection: device.clone(),
            level,
            terminals: shared.terminals_on,
        },
        shared.binary.clone(),
        outbox.clone(),
        shared.replying.clone(),
    );
    socket.get_mut().sock.end_steps()?;
    let limits = shared.limits;
    let served = (|| -> Result<()> {
        let hello_ends = Instant::now() + limits.hello;
        let mut refused_since = None;
        let mut writing = Writing::default();
        let (mut collecting_since, mut collected) = (Instant::now(), 0);
        loop {
            let mut more = true;
            for _ in 0..READ_AT_ONCE {
                // Nothing sent after a refusal is read.
                if session.ends_after_refusal() {
                    more = false;
                    break;
                }
                match socket.read() {
                    Ok(Message::Text(text)) => session.receive(text.as_bytes(), Instant::now())?,
                    Ok(Message::Close(_)) => return Ok(()),
                    Ok(Message::Ping(_)) => writing.pings += 1,
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                        more = false;
                        break;
                    }
                    Err(error) => return closed_or_failed(error),
                }
            }
            let blocked = match writing.write(&mut socket, &outbox, &queued.messages) {
                Ok(blocked) => blocked,
                Err(error) => return closed_or_failed(error),
            };
            let now = Instant::now();
            // The refusal goes out within the time a step has, or the connection closes without
            // it: a device that does not read it is not waited for.
            let refusal_ends = session
                .ends_after_refusal()
                .then(|| *refused_since.get_or_insert(now) + limits.hello);
            if refusal_ends.is_some_and(|ends| refusal_is_done(blocked, now, ends)) {
                close(
                    &mut socket,
                    CloseCode::Protocol,
                    "This host shares no protocol with this client",
                );
                return Ok(());
            }
            if session.awaits_hello() && now >= hello_ends {
                return Ok(());
            }
            anyhow::ensure!(
                writing.pings <= OWN_REPLIES,
                "The device does not collect its replies"
            );
            let written = socket.get_ref().sock.written;
            if outbox.held.bytes() <= IDLE_BYTES || written - collected >= COLLECTED_BYTES {
                (collecting_since, collected) = (now, written);
            }
            anyhow::ensure!(
                now - collecting_since < limits.collect,
                "The device does not collect its replies"
            );
            if more {
                continue;
            }
            let mut idle = IDLE_POLL.min(limits.collect / 4);
            if session.awaits_hello() {
                idle = idle.min(hello_ends - now);
            }
            if let Some(ends) = refusal_ends {
                idle = idle.min(ends - now);
            }
            // Input waits unread after a refusal, so it must not wake this.
            let reading = !session.ends_after_refusal();
            wait(
                socket.get_ref().sock.as_raw_fd(),
                reading,
                blocked,
                &wake_read,
                idle,
            );
        }
    })();
    // What was held is gone before its room is the device's again.
    drop(socket);
    served
}

/// Tells the actor the connection closed however serving it ends, a panic included, so a
/// terminal is never left attached to it.
struct Gone<'a>(&'a DeviceConnection, &'a Shared);
impl Drop for Gone<'_> {
    fn drop(&mut self) {
        self.0.close();
        let _ = self.1.requests.tell(ToActor::Closed {
            connection: self.0.id,
        });
    }
}

/// Has TCP notice within about a minute that a device has gone, such as a phone out of reach, so
/// its terminals are no longer attached: by probes while the connection is quiet, and while it
/// is not, which probes leave alone, by how long what was sent may go unacknowledged.
fn keep_alive(stream: &impl AsRawFd) -> Result<()> {
    #[cfg(target_os = "macos")]
    const IDLE: libc::c_int = libc::TCP_KEEPALIVE;
    #[cfg(not(target_os = "macos"))]
    const IDLE: libc::c_int = libc::TCP_KEEPIDLE;
    /// `TCP_RXT_CONNDROPTIME` in seconds, which `libc` does not name.
    #[cfg(target_os = "macos")]
    const UNACKNOWLEDGED: (libc::c_int, libc::c_int) = (0x80, 60);
    #[cfg(not(target_os = "macos"))]
    const UNACKNOWLEDGED: (libc::c_int, libc::c_int) = (libc::TCP_USER_TIMEOUT, 60_000);
    for (level, option, value) in [
        (libc::SOL_SOCKET, libc::SO_KEEPALIVE, 1),
        (libc::IPPROTO_TCP, IDLE, 30),
        (libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, 10),
        (libc::IPPROTO_TCP, libc::TCP_KEEPCNT, 3),
        (libc::IPPROTO_TCP, UNACKNOWLEDGED.0, UNACKNOWLEDGED.1),
    ] {
        let value: libc::c_int = value;
        // SAFETY: each option takes one `c_int`, whose size is given.
        let set = unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                level,
                option,
                (&raw const value).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            )
        };
        anyhow::ensure!(set == 0, std::io::Error::last_os_error());
    }
    Ok(())
}

/// `Ok` when `error` means the device has gone, so only real failures are logged.
fn closed_or_failed(error: tungstenite::Error) -> Result<()> {
    match error {
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => Ok(()),
        // A device that goes away without closing TLS, one the host shut down, or one gone
        // before a write reached it.
        tungstenite::Error::Io(error)
            if matches!(
                error.kind(),
                ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::BrokenPipe
            ) =>
        {
            Ok(())
        }
        error => Err(error.into()),
    }
}

fn text(message: Vec<u8>) -> Message {
    Message::text(String::from_utf8(message).expect("JSON is UTF-8"))
}

/// Whether a refused device's connection closes now: its refusal is written, or the time it had
/// to take it is over.
fn refusal_is_done(blocked: bool, now: Instant, ends: Instant) -> bool {
    !blocked || now >= ends
}

/// Waits until the socket can be read when `reading`, or written when `blocked`, or the pipe
/// wakes it, for `limit` at most.
pub(super) fn wait(socket: i32, reading: bool, blocked: bool, wake: &File, limit: Duration) {
    let mut events = 0;
    if reading {
        events |= libc::POLLIN;
    }
    if blocked {
        events |= libc::POLLOUT;
    }
    let mut fds = [
        libc::pollfd {
            fd: socket,
            events,
            revents: 0,
        },
        libc::pollfd {
            fd: wake.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    // SAFETY: two valid `pollfd`s.
    unsafe { libc::poll(fds.as_mut_ptr(), 2, limit.as_millis() as i32 + 1) };
    let mut drained = [0u8; 64];
    while matches!((&*wake).read(&mut drained), Ok(n) if n > 0) {}
}

/// A pipe whose read end does not block.
pub(super) fn pipe() -> Result<(File, File)> {
    let mut ends = [0; 2];
    // SAFETY: `ends` has room for both descriptors.
    anyhow::ensure!(
        unsafe { libc::pipe(ends.as_mut_ptr()) } == 0,
        std::io::Error::last_os_error()
    );
    for end in ends {
        // SAFETY: descriptors pipe just opened.
        unsafe {
            libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(end, libc::F_SETFL, libc::O_NONBLOCK);
        }
    }
    // SAFETY: each descriptor is owned by exactly one `File`.
    Ok(unsafe { (File::from_raw_fd(ends[0]), File::from_raw_fd(ends[1])) })
}

#[cfg(test)]
mod tests {
    use super::{
        super::held::{Devices, MAX_WAITING, REPLY_BYTES},
        *,
    };
    use crate::service::Requests;
    use workspace_core::{Command, PROTOCOL_VERSION, Request, Response};

    #[test]
    fn a_wait_that_is_not_reading_sleeps_through_input_that_waits() {
        let (host, mut device) = std::os::unix::net::UnixStream::pair().unwrap();
        device.write_all(b"unread").unwrap();
        let (wake, _kept) = pipe().unwrap();
        let wait_for = |reading| {
            let began = Instant::now();
            wait(
                host.as_raw_fd(),
                reading,
                false,
                &wake,
                Duration::from_millis(300),
            );
            began.elapsed()
        };
        assert!(wait_for(true) < Duration::from_millis(250));
        assert!(wait_for(false) >= Duration::from_millis(300));
    }

    #[test]
    fn a_refused_connection_closes_once_the_refusal_is_written_or_its_time_is_over() {
        let (now, ends) = (Instant::now(), Instant::now() + Duration::from_millis(50));
        assert!(refusal_is_done(false, now, ends), "written");
        assert!(!refusal_is_done(true, now, ends), "still waiting for room");
        assert!(refusal_is_done(true, ends, ends), "time over, unwritten");
        assert!(refusal_is_done(true, ends + Duration::from_secs(1), ends));
    }

    type TestReply = async_channel::Sender<std::result::Result<serde_json::Value, String>>;

    fn frames(io_thread: ThreadId) -> (Arc<Frames>, async_channel::Receiver<Frame>) {
        let (queue, queued) = async_channel::bounded(64);
        let frames = Frames {
            queue,
            own: Mutex::default(),
            io_thread,
            wake: pipe().unwrap().1,
            held: Devices::new(Duration::from_secs(3600)).open("a", 1),
        };
        (Arc::new(frames), queued)
    }
    /// Frames another thread than this one writes.
    fn queued_frames() -> (Arc<Frames>, async_channel::Receiver<Frame>) {
        let other = std::thread::spawn(|| std::thread::current().id());
        frames(other.join().unwrap())
    }

    #[test]
    fn a_reply_over_what_the_connection_may_hold_is_not_queued_until_there_is_room() {
        let (frames, queued) = queued_frames();
        let most = vec![b' '; REPLY_BYTES];
        assert!(frames.reply(most, None).unwrap());
        assert!(!frames.reply(vec![b' '], None).unwrap());
        assert_eq!(queued.len(), 1);
        frames.held.release(1);
        assert!(frames.reply(vec![b' '], None).unwrap());
    }

    const DEADLINE: Duration = Duration::from_secs(60);

    /// A welcomed connection of a device whose requests `answer` answers, each of its turns kept
    /// for `turn` at most. Its frames are written by another thread, as a connection's are not,
    /// so every reply is queued.
    struct Connected {
        session: Session,
        frames: Arc<Frames>,
        queued: async_channel::Receiver<Frame>,
    }
    impl Connected {
        fn new(turn: Duration, answer: impl FnMut(Command, TestReply) + Send + 'static) -> Self {
            Self::to(Requests::scripted(answer), turn)
        }
        fn to(requests: Requests, turn: Duration) -> Self {
            let (mut frames, queued) = queued_frames();
            Arc::get_mut(&mut frames).unwrap().held = Devices::new(turn).open("a", 1);
            let mut connected = Self {
                session: Session::new(
                    requests,
                    Peer::Device {
                        connection: DeviceConnection::for_tests(1, "a"),
                        level: AccessLevel::Control,
                        terminals: true,
                    },
                    Default::default(),
                    frames.clone(),
                    Arc::default(),
                ),
                frames,
                queued,
            };
            let hello = r#"{"hello":{"protocols":[1,99],"app_version":"t","client":{"name":"t","kind":"script"}}}"#;
            connected.receive(hello);
            connected.next();
            connected
        }
        fn receive(&mut self, message: &str) {
            (self.session.receive(message.as_bytes(), Instant::now())).unwrap();
        }
        fn ask(&mut self, id: &str, command: Command) {
            let request = Request {
                version: PROTOCOL_VERSION,
                id: id.into(),
                command,
            };
            self.receive(&serde_json::to_string(&request).unwrap());
        }
        fn next(&self) -> serde_json::Value {
            let deadline = Instant::now() + DEADLINE;
            loop {
                if let Ok(Frame { message, .. }) = self.queued.try_recv() {
                    self.frames.held.release(message.len());
                    return serde_json::from_slice(&message).unwrap();
                }
                assert!(Instant::now() < deadline, "no reply came");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn reply(&self) -> Response {
            serde_json::from_value(self.next()).unwrap()
        }
    }
    fn folder(name: &str) -> Command {
        Command::ListFolder { path: name.into() }
    }
    #[test]
    fn what_takes_a_terminal_away_waits_for_no_large_reply() {
        let mut device = Connected::new(Duration::from_secs(3600), all_but_slow());
        device.ask("slow", folder("slow"));
        device.frames.held.until_begun();
        let (device_id, terminal_id) = (String::new(), None);
        let turn_off = Command::TerminalTurnOff {
            device_id,
            terminal_id,
        };
        let terminal_id = String::new();
        let close = Command::TerminalClose { terminal_id };
        for command in [turn_off, Command::TerminalForget, close] {
            device.ask("away", command);
            let reply = device.reply();
            assert_eq!((reply.id.as_str(), reply.error), ("away", None));
        }
    }

    /// Answers every request but those for the folder `slow`, whose replies it keeps.
    fn all_but_slow() -> impl FnMut(Command, TestReply) + Send {
        let mut kept = vec![];
        move |command, reply| match command {
            Command::ListFolder { path } if path.ends_with("slow") => kept.push(reply),
            _ => reply.try_send(Ok("answered".into())).unwrap(),
        }
    }

    #[test]
    fn other_requests_are_answered_while_a_file_request_is_and_file_requests_after_its_turn() {
        let mut device = Connected::new(Duration::from_millis(200), all_but_slow());
        for round in ["1", "2", "3"] {
            device.ask("slow", folder("slow"));
            device.ask(round, Command::Settings);
            assert_eq!(device.reply().id, round);
            device.ask(round, folder("notes"));
            let reply = device.reply();
            assert_eq!((reply.id.as_str(), reply.error), (round, None));
        }
    }

    #[test]
    fn file_requests_that_wait_leave_other_requests_their_room() {
        let mut held = vec![];
        let mut device = Connected::new(Duration::from_secs(3600), move |command, reply| {
            if !matches!(command, Command::Settings) {
                held.push(reply);
            } else {
                reply.try_send(Ok("answered".into())).unwrap();
            }
        });
        device.ask("slow", folder("slow"));
        // Every one that may wait, then one more.
        device.frames.held.until_begun();
        for _ in 0..MAX_WAITING {
            device.ask("waits", folder("notes"));
        }
        device.frames.held.until_waiting(MAX_WAITING);
        device.ask("over", folder("notes"));
        let reply = device.reply();
        assert_eq!(reply.id, "over");
        assert!(reply.error.unwrap().contains("Ask again"));
        // As many others in flight as without them, and one that is answered.
        for _ in 1..64 {
            device.ask("snapshot", Command::Snapshot);
        }
        device.ask("last", Command::Settings);
        let reply = device.reply();
        assert_eq!((reply.id.as_str(), reply.error), ("last", None));
    }

    #[test]
    fn a_reply_that_does_not_fit_answers_an_error_and_a_later_one_that_does_is_sent() {
        let mut device = Connected::new(Duration::from_secs(3600), |_, reply| {
            let _ = reply.try_send(Ok("a".repeat(10_000).into()));
        });
        let held = REPLY_BYTES - 5_000;
        assert!(device.frames.held.reserve(held));
        device.ask("1", Command::Settings);
        let reply = device.reply();
        assert_eq!(reply.id, "1");
        assert!(reply.error.unwrap().contains("Too much is waiting"));
        device.frames.held.release(held);
        device.ask("2", Command::Settings);
        let reply = device.reply();
        assert_eq!((reply.id.as_str(), reply.error), ("2", None));
    }

    /// A code is of its own refusal: it would have the device ask for a face for another.
    #[test]
    fn a_refusals_code_is_sent_with_it_and_with_no_other_answer() {
        let (told, heard) = async_channel::unbounded();
        let mut device = Connected::to(Requests::telling(told), Duration::from_secs(3600));
        for fits in [true, false] {
            let held = REPLY_BYTES - 10;
            assert!(fits || device.frames.held.reserve(held));
            device.ask("1", Command::Settings);
            let Ok(ToActor::Command { reply, code, .. }) = heard.recv_blocking() else {
                panic!("the actor is asked")
            };
            code.set("face_id_needed").unwrap();
            reply.try_send(Err("Face ID is needed".into())).unwrap();
            let answer = device.reply();
            let code = fits.then(|| "face_id_needed".to_owned());
            assert_eq!(answer.code, code, "{:?}", answer.error);
        }
    }

    #[test]
    fn a_connection_gives_its_share_back_however_it_ends() {
        let devices = Devices::new(Duration::from_secs(3600));
        for panics in [false, true] {
            let (mut frames, queued) = queued_frames();
            Arc::get_mut(&mut frames).unwrap().held = devices.open("a", 1);
            assert!(frames.reply(vec![b' '; 64 << 20], None).unwrap());
            // A request of the connection's that outlives it waits and keeps the frames.
            let waiting = std::thread::spawn({
                let frames = frames.clone();
                move || frames.held.begin_large().is_ok()
            });
            frames.held.until_waiting(1);
            let queued = Queued {
                messages: queued,
                outbox: frames.clone(),
            };
            let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _queued = queued;
                assert!(!panics, "the connection's thread ends");
            }));
            assert_eq!(ended.is_err(), panics);
            assert!(!waiting.join().unwrap());
            assert!(frames.queue.is_empty());
            assert!(devices.open("a", 2).begin_large().is_ok());
        }
    }

    #[test]
    fn a_device_that_attached_is_answered_so_however_much_waits() {
        let mut device = Connected::new(Duration::from_secs(3600), |_, reply| {
            let _ = reply.try_send(Ok("answered".into()));
        });
        assert!(device.frames.held.reserve(REPLY_BYTES - 1000));
        device.frames.held.add(1000);
        let (cols, rows) = (80, 24);
        let open = Command::TerminalOpen {
            nonce: String::new(),
            signature: String::new(),
            cols,
            rows,
        };
        let attach = Command::TerminalAttach {
            terminal_id: String::new(),
            from: 0,
            cols,
            rows,
            nonce: None,
            signature: None,
            resume_token: None,
        };
        for command in [open, attach] {
            device.ask("attached", command);
            let reply = device.reply();
            assert_eq!((reply.id.as_str(), reply.error), ("attached", None));
        }
        device.ask("other", Command::TerminalStatus);
        let refused = device.reply().error.unwrap();
        assert!(refused.contains("Too much is waiting"), "{refused}");
    }

    #[test]
    fn the_actor_learns_a_reply_was_sent_only_once_it_is_queued() {
        let (told, heard) = async_channel::unbounded();
        let mut device = Connected::to(Requests::telling(told), Duration::from_secs(3600));
        device.ask("1", Command::TerminalStatus);
        let Ok(ToActor::Command { reply, sent, .. }) = heard.recv_blocking() else {
            panic!("the actor is asked")
        };
        // With the queue full the reply waits for room in it.
        while device.queued.len() < 64 {
            device.frames.send(b"{}".to_vec()).unwrap();
        }
        reply.try_send(Ok("answered".into())).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(!sent.is_closed(), "it waits still");
        device.next();
        assert!(sent.recv_blocking().is_err(), "closed, with nothing sent");
        assert_eq!(device.queued.len(), 64, "and the reply is queued");
    }

    #[test]
    fn a_terminals_last_words_wait_while_anything_is_queued() {
        let (frames, queued) = queued_frames();
        let here = std::net::Ipv4Addr::LOCALHOST;
        let words = crate::terminal::LastWords {
            connection: Arc::new(DeviceConnection::new(1, "a".into(), here, frames.clone())),
            senders: vec![],
        };
        assert!(!words.waiting());
        frames.send(b"closed".to_vec()).unwrap();
        assert!(words.waiting());
        frames.next(&queued).unwrap();
        assert!(!words.waiting());
    }

    #[test]
    fn a_connections_end_marks_it_closed_and_tells_the_actor_a_panic_included() {
        for panics in [false, true] {
            let (told, heard) = async_channel::unbounded();
            let requests = Requests::telling(told);
            let remote = super::super::Remote::new(Default::default(), requests);
            let device = DeviceConnection::for_tests(7, "a");
            let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _gone = Gone(&device, &remote.shared);
                assert!(!panics, "the connection's thread ends");
            }));
            assert_eq!(ended.is_err(), panics);
            assert!(device.is_closed());
            let message = heard.recv_blocking().unwrap();
            assert!(matches!(message, ToActor::Closed { connection: 7 }));
        }
    }

    #[test]
    fn the_connections_own_replies_count_against_what_it_may_hold() {
        let (frames, _queued) = frames(std::thread::current().id());
        frames.send(vec![b' '; REPLY_BYTES]).unwrap();
        assert!(frames.send(vec![b' ']).is_err());
    }

    #[test]
    fn what_is_dropped_while_it_waits_is_not_written_and_the_rest_is() {
        let (frames, queued) = queued_frames();
        let (gone, kept) = (Arc::new(AtomicBool::new(false)), Arc::default());
        for (message, dropped) in [("1", Some(&gone)), ("2", None), ("3", Some(&gone))] {
            match dropped {
                Some(dropped) => frames.send_unless(message.into(), dropped).unwrap(),
                None => frames.send(message.into()).unwrap(),
            }
        }
        frames.send_unless("4".into(), &kept).unwrap();
        gone.store(true, Ordering::SeqCst);
        assert_eq!(frames.held.bytes(), 4, "each counts as held");
        assert_eq!(Arc::strong_count(&kept), 2, "counted while it waits");
        let written: Vec<_> = std::iter::from_fn(|| frames.next(&queued))
            .map(|frame| frame.message)
            .collect();
        assert_eq!((Arc::strong_count(&kept), Arc::strong_count(&gone)), (1, 1));
        // What still waits when the connection goes is counted no more, though others keep it.
        frames.send_unless("5".into(), &kept).unwrap();
        assert_eq!(frames.held.bytes(), 3, "what was dropped is held no more");
        drop(Queued {
            messages: queued,
            outbox: frames.clone(),
        });
        assert_eq!(Arc::strong_count(&kept), 1);
        assert!(frames.send_unless("6".into(), &kept).is_err());
        assert_eq!(written, [b"2", b"4"]);
        assert_eq!(frames.held.bytes(), 0);
    }

    /// A network that takes as many bytes as there is room for.
    struct Network {
        room: usize,
    }
    impl Read for Network {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(ErrorKind::WouldBlock.into())
        }
    }
    impl Write for Network {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let taken = bytes.len().min(self.room);
            self.room -= taken;
            match taken {
                0 => Err(ErrorKind::WouldBlock.into()),
                _ => Ok(taken),
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_message_is_held_until_the_network_has_all_of_it_and_the_next_waits_till_then() {
        use tungstenite::protocol::{Role, WebSocket};
        let (frames, queued) = queued_frames();
        let network = Network { room: 500 };
        let mut socket = WebSocket::from_raw_socket(network, Role::Server, None);
        let [first, second] = [(); 2].map(|()| Arc::new(AtomicBool::new(false)));
        for dropped in [&first, &second] {
            frames.send_unless(vec![b'a'; 1000], dropped).unwrap();
        }
        let mut writing = Writing {
            pings: 3,
            ..Default::default()
        };
        assert!(writing.write(&mut socket, &frames, &queued).unwrap());
        assert_eq!(writing.pings, 0, "everything had been written");
        writing.pings = 3;
        assert!(writing.write(&mut socket, &frames, &queued).unwrap());
        assert_eq!(writing.pings, 3);
        assert_eq!(frames.held.bytes(), 2000);
        assert_eq!(Arc::strong_count(&first), 2, "counted while it is written");
        assert_eq!(queued.len(), 1, "the next can still be dropped");
        second.store(true, Ordering::SeqCst);
        socket.get_mut().room = 10_000;
        assert!(!writing.write(&mut socket, &frames, &queued).unwrap());
        assert_eq!(frames.held.bytes(), 0);
        assert_eq!(
            (Arc::strong_count(&first), Arc::strong_count(&second)),
            (1, 1)
        );
        let taken = 10_000 - socket.get_ref().room;
        assert!(taken < 600, "the rest of the first and no more: {taken}");
    }

    #[test]
    fn a_write_to_a_device_already_gone_is_a_close_not_a_failure() {
        let io = |kind| tungstenite::Error::Io(std::io::Error::from(kind));
        assert!(closed_or_failed(io(ErrorKind::BrokenPipe)).is_ok());
        assert!(closed_or_failed(io(ErrorKind::ConnectionReset)).is_ok());
        assert!(closed_or_failed(io(ErrorKind::PermissionDenied)).is_err());
    }
}
