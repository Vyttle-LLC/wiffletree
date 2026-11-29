//! A paired device's connection on `/v1`: the challenge, then the host protocol, one JSON
//! message per text frame, until either side closes it.
use super::{
    Identity, Shared, ToActor,
    listener::{self, ServerSocket, Tracked},
    slots::Holder,
};
use crate::socket::{Outbox, Peer, Session};
use anyhow::{Result, bail};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    collections::VecDeque,
    fs::File,
    io::{ErrorKind, Read, Write},
    os::fd::{AsRawFd, FromRawFd},
    sync::{Arc, Condvar, Mutex, MutexGuard},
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
    tracked.advance(Holder::Device(answer.device_id.clone()))?;
    send(&mut socket, &ChallengeVerdict::Accepted { level })?;
    let served = pump(socket, answer.device_id, shared);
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
/// The most a connection holds of replies the device has not collected. It fits the largest, a
/// `ReadFile` of `MAX_ATTACHMENT_BYTES` in base64 (about 67 MiB), with room for others beside it.
pub(super) const REPLY_BYTES: usize = 96 << 20;
/// What a device may leave uncollected for as long as it likes. Over it, the next request whose
/// reply can be large waits, and the device must keep collecting.
const IDLE_BYTES: usize = 4 << 20;
/// What a device over `IDLE_BYTES` collects in each `Limits::collect`, or it is closed as stuck.
const COLLECTED_BYTES: u64 = 256 << 10;
/// Messages read from the device before what waits for it is written.
const READ_AT_ONCE: usize = 64;

/// Messages for the device: queued for the I/O thread, which a byte on a pipe wakes. Other
/// threads wait for room in `queue`; the I/O thread's own replies go to `own`, since it is the
/// one that drains both and must never wait on itself.
struct Frames {
    queue: async_channel::Sender<Vec<u8>>,
    own: Mutex<VecDeque<Vec<u8>>>,
    io_thread: ThreadId,
    wake: File,
    held: Mutex<Held>,
    room: Condvar,
}
/// What a connection holds for the device until the network takes it.
#[derive(Default)]
struct Held {
    bytes: usize,
    /// A request whose reply can be large is being answered.
    large: bool,
    closed: bool,
}
impl Outbox for Frames {
    fn send(&self, message: Vec<u8>) -> Result<()> {
        if std::thread::current().id() == self.io_thread {
            let mut own = self.own.lock().unwrap_or_else(|e| e.into_inner());
            anyhow::ensure!(
                own.len() < OWN_REPLIES && self.reserve(message.len()),
                "The device sends requests without reading their replies"
            );
            own.push_back(message);
            return Ok(());
        }
        self.held().bytes += message.len();
        self.queue(message)
    }
    fn reply(&self, message: Vec<u8>) -> Result<bool> {
        if !self.reserve(message.len()) {
            return Ok(false);
        }
        self.queue(message).map(|()| true)
    }
    fn begin_large(&self) -> bool {
        let waits = |held: &mut Held| !held.closed && (held.large || held.bytes > IDLE_BYTES);
        let mut held =
            (self.room.wait_while(self.held(), waits)).unwrap_or_else(|e| e.into_inner());
        held.large = !held.closed;
        held.large
    }
    fn end_large(&self) {
        self.held().large = false;
        self.room.notify_all();
    }
}
impl Frames {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Counts `bytes` as held, unless that passes what the connection may hold.
    fn reserve(&self, bytes: usize) -> bool {
        let mut held = self.held();
        let fits = held.bytes + bytes <= REPLY_BYTES;
        if fits {
            held.bytes += bytes;
        }
        fits
    }
    /// The network took `bytes`.
    fn release(&self, bytes: usize) {
        self.held().bytes -= bytes;
        self.room.notify_all();
    }
    /// Ends every wait for room once the connection has closed.
    fn close(&self) {
        self.held().closed = true;
        self.room.notify_all();
    }
    /// Queues a message already counted as held.
    fn queue(&self, message: Vec<u8>) -> Result<()> {
        self.queue
            .send_blocking(message)
            .map_err(|_| anyhow::anyhow!("The device's connection closed"))?;
        let _ = (&self.wake).write(&[1]);
        Ok(())
    }
    /// The next message to write: the I/O thread's own replies first.
    fn next(&self, queued: &async_channel::Receiver<Vec<u8>>) -> Option<Vec<u8>> {
        let own = self
            .own
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front();
        own.or_else(|| queued.try_recv().ok())
    }
}

/// Reads requests and writes replies and events on one thread, with the socket non-blocking,
/// until the device or the host closes the connection.
fn pump(mut socket: ServerSocket, device: String, shared: &Arc<Shared>) -> Result<()> {
    let (wake_read, wake_write) = pipe()?;
    let (queue, queued) = async_channel::bounded(64);
    let outbox = Arc::new(Frames {
        queue,
        own: Mutex::default(),
        io_thread: std::thread::current().id(),
        wake: wake_write,
        held: Mutex::default(),
        room: Condvar::new(),
    });
    let mut session = Session::new(
        shared.requests.clone(),
        Peer::Device { id: device },
        shared.binary.clone(),
        outbox.clone(),
        shared.replying.clone(),
    );
    socket.get_mut().sock.end_steps()?;
    let limits = shared.limits;
    let served = (|| -> Result<()> {
        let hello_ends = Instant::now() + limits.hello;
        // The size of the message being written, held until the network has all of it.
        let mut writing = 0;
        // The WebSocket pings read since everything was last written.
        let mut pings = 0;
        let (mut collecting_since, mut collected) = (Instant::now(), 0);
        loop {
            let mut more = true;
            for _ in 0..READ_AT_ONCE {
                match socket.read() {
                    Ok(Message::Text(text)) => session.receive(text.as_bytes(), Instant::now())?,
                    Ok(Message::Close(_)) => return Ok(()),
                    Ok(Message::Ping(_)) => pings += 1,
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                        more = false;
                        break;
                    }
                    Err(error) => return closed_or_failed(error),
                }
            }
            // One message at a time, so what is held is known.
            let blocked = loop {
                match socket.flush() {
                    Ok(()) => {}
                    Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                        break true;
                    }
                    Err(error) => return closed_or_failed(error),
                }
                outbox.release(std::mem::take(&mut writing));
                pings = 0;
                let Some(message) = outbox.next(&queued) else {
                    break false;
                };
                writing = message.len();
                match socket.write(text(message)) {
                    Ok(()) => {}
                    Err(tungstenite::Error::Io(error)) if error.kind() == ErrorKind::WouldBlock => {
                    }
                    Err(error) => return closed_or_failed(error),
                }
            };
            let now = Instant::now();
            if session.awaits_hello() && now >= hello_ends {
                return Ok(());
            }
            anyhow::ensure!(
                pings <= OWN_REPLIES,
                "The device does not collect its replies"
            );
            let written = socket.get_ref().sock.written;
            if outbox.held().bytes <= IDLE_BYTES || written - collected >= COLLECTED_BYTES {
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
            wait(socket.get_ref().sock.as_raw_fd(), blocked, &wake_read, idle);
        }
    })();
    queued.close();
    outbox.close();
    served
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

/// Waits until the socket can be read, or written when `blocked`, or the pipe wakes it, for
/// `limit` at most.
pub(super) fn wait(socket: i32, blocked: bool, wake: &File, limit: Duration) {
    let mut events = libc::POLLIN;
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
    use super::*;

    fn frames(io_thread: ThreadId) -> (Arc<Frames>, async_channel::Receiver<Vec<u8>>) {
        let (queue, queued) = async_channel::bounded(64);
        let frames = Frames {
            queue,
            own: Mutex::default(),
            io_thread,
            wake: pipe().unwrap().1,
            held: Mutex::default(),
            room: Condvar::new(),
        };
        (Arc::new(frames), queued)
    }
    /// Frames another thread than this one writes.
    fn queued_frames() -> (Arc<Frames>, async_channel::Receiver<Vec<u8>>) {
        let other = std::thread::spawn(|| std::thread::current().id());
        frames(other.join().unwrap())
    }

    #[test]
    fn a_reply_over_what_the_connection_may_hold_is_not_queued_until_there_is_room() {
        let (frames, queued) = queued_frames();
        let most = vec![b' '; REPLY_BYTES];
        assert!(frames.reply(most).unwrap());
        assert!(!frames.reply(vec![b' ']).unwrap());
        assert_eq!(queued.len(), 1);
        frames.release(1);
        assert!(frames.reply(vec![b' ']).unwrap());
    }

    #[test]
    fn the_connections_own_replies_count_against_what_it_may_hold() {
        let (frames, _queued) = frames(std::thread::current().id());
        frames.send(vec![b' '; REPLY_BYTES]).unwrap();
        assert!(frames.send(vec![b' ']).is_err());
    }

    #[test]
    fn a_large_answer_waits_for_the_one_before_it_to_be_collected() {
        let (frames, _queued) = queued_frames();
        assert!(frames.begin_large());
        let reply = vec![b' '; IDLE_BYTES + 1];
        assert!(frames.reply(reply).unwrap());
        let (begun, next) = std::sync::mpsc::channel();
        let waiting = std::thread::spawn({
            let frames = frames.clone();
            move || {
                for _ in 0..2 {
                    begun.send(frames.begin_large()).unwrap();
                }
            }
        });
        let soon = Duration::from_millis(100);
        assert!(next.recv_timeout(soon).is_err(), "one is being answered");
        frames.end_large();
        assert!(next.recv_timeout(soon).is_err(), "its reply is uncollected");
        frames.release(IDLE_BYTES + 1);
        assert!(next.recv().unwrap());
        frames.close();
        assert!(!next.recv().unwrap(), "the connection closed");
        waiting.join().unwrap();
    }

    #[test]
    fn a_write_to_a_device_already_gone_is_a_close_not_a_failure() {
        let io = |kind| tungstenite::Error::Io(std::io::Error::from(kind));
        assert!(closed_or_failed(io(ErrorKind::BrokenPipe)).is_ok());
        assert!(closed_or_failed(io(ErrorKind::ConnectionReset)).is_ok());
        assert!(closed_or_failed(io(ErrorKind::PermissionDenied)).is_err());
    }
}
