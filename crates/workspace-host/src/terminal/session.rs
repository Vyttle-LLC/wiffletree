//! One terminal: its shell, the output kept for replay and the input waiting for the shell. The
//! host's actor only changes its state; threads of its own do everything that can wait on the
//! shell or on a device.
use crate::remote::DeviceConnection;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use std::{
    collections::VecDeque,
    io::Read,
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use workspace_core::{
    TERMINAL_PIECE_BYTES, TerminalEndReason, TerminalMessage,
    login_shell::{ShellSession, TerminalSize},
};

/// The output kept for replay.
pub(crate) const RING: usize = 1024 * 1024;
/// How much output may be undrawn before the host stops reading the shell.
pub(crate) const WINDOW: u64 = 256 * 1024;
/// How much input may wait for the shell.
pub(crate) const INPUT_QUEUE: usize = 256 * 1024;
const READ: usize = 16 * 1024;
const WRITE: usize = 4 * 1024;
/// Output this close together goes in one message.
const TICK: Duration = Duration::from_millis(16);
/// How long what an exited shell printed may take to be read.
const LAST_OUTPUT: Duration = Duration::from_millis(500);

/// A connection's hold on a terminal.
struct Attachment {
    connection: Arc<DeviceConnection>,
    /// Another connection attached, which this one is told.
    taken_over: AtomicBool,
    /// No more output goes to it, what waits in the connection's queue included.
    dropped: Arc<AtomicBool>,
}

struct State {
    ring: VecDeque<u8>,
    /// The offset of the ring's first byte.
    start: u64,
    /// How much the device has drawn.
    acked: u64,
    /// The end of what was ever sent.
    sent: u64,
    /// The offset of what is sent next to the attached connection.
    next: u64,
    attachment: Option<Arc<Attachment>>,
    input: VecDeque<u8>,
    next_input: u64,
    bytes_in: u64,
    /// A size the shell does not have yet.
    size: Option<TerminalSize>,
    /// Nothing more comes from the shell.
    read_all: bool,
    ended: Option<(TerminalEndReason, Option<i32>)>,
}
impl State {
    fn end(&self) -> u64 {
        self.start + self.ring.len() as u64
    }
    /// How much may be read from the shell now.
    fn room(&self) -> usize {
        let room = match &self.attachment {
            Some(_) => WINDOW.saturating_sub(self.end() - self.acked),
            None => READ as u64,
        };
        room.min(READ as u64) as usize
    }
    /// Adds what the shell printed and drops what no longer fits, but never what the attached
    /// connection has still to be sent.
    fn push(&mut self, bytes: &[u8]) {
        self.ring.extend(bytes);
        let over = self.ring.len().saturating_sub(RING);
        let spare = match &self.attachment {
            Some(_) => (self.next - self.start) as usize,
            None => usize::MAX,
        };
        let drop = over.min(spare);
        self.ring.drain(..drop);
        self.start += drop as u64;
    }
    fn is_attached(&self, attachment: &Arc<Attachment>) -> bool {
        (self.attachment.as_ref()).is_some_and(|attached| Arc::ptr_eq(attached, attachment))
    }
}

struct Shared {
    id: String,
    shell: ShellSession,
    state: Mutex<State>,
    changed: Condvar,
    /// The shell has exited and was reaped.
    exited: AtomicBool,
}
impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Waits for a change until `ready` gives something.
    fn wait<T>(&self, mut ready: impl FnMut(&mut State) -> Option<T>) -> T {
        let mut state = self.state();
        loop {
            if let Some(found) = ready(&mut state) {
                return found;
            }
            state = (self.changed.wait(state)).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// What a device is answered before it is sent any output.
pub(crate) struct Answer {
    pub(crate) send: Box<dyn FnOnce() + Send>,
    /// Closes once the answer has gone out.
    pub(crate) sent: async_channel::Receiver<()>,
}

pub(crate) struct Session {
    shared: Arc<Shared>,
    /// The connections it was attached to, while some of it may be on its way to one.
    senders: Vec<Sender>,
}

/// A thread that sends to a connection until `done` closes.
struct Sender {
    attachment: Arc<Attachment>,
    done: async_channel::Receiver<()>,
    /// When to close the connection if it still holds output, once it may have none.
    until: Option<Instant>,
}
impl Sender {
    /// Whether the connection holds some of the output: each message of it keeps `dropped` until
    /// the network has it.
    fn is_held(&self) -> bool {
        Arc::strong_count(&self.attachment.dropped) > 1
    }
    fn is_open_and_held(&self) -> bool {
        self.is_held() && !self.attachment.connection.is_closed()
    }
    fn is_going_out(&self) -> bool {
        !self.done.is_closed() || self.is_open_and_held()
    }
}

/// What became of input.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Typed {
    Taken { next_input: u64, full: bool },
    Missing,
}

impl Session {
    /// Runs a started shell. `exited` is called with its exit status when it ends by itself.
    pub(crate) fn run(
        id: String,
        shell: ShellSession,
        exited: impl FnOnce(Option<i32>) + Send + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            id,
            shell,
            state: Mutex::new(State {
                ring: VecDeque::new(),
                start: 0,
                acked: 0,
                sent: 0,
                next: 0,
                attachment: None,
                input: VecDeque::new(),
                next_input: 1,
                bytes_in: 0,
                size: None,
                read_all: false,
                ended: None,
            }),
            changed: Condvar::new(),
            exited: AtomicBool::new(false),
        });
        for work in [read, write, resize] {
            let shared = shared.clone();
            std::thread::spawn(move || work(&shared));
        }
        let waiting = shared.clone();
        std::thread::spawn(move || exited(wait_for_exit(&waiting)));
        Self {
            shared,
            senders: vec![],
        }
    }

    /// Attaches a connection at `from`, or at the oldest output kept, in place of one attached.
    /// `answer` makes the answer from where replay starts and ends and the next input's number. `None`
    /// when `from` is beyond the end.
    pub(crate) fn attach(
        &mut self,
        connection: &Arc<DeviceConnection>,
        from: u64,
        size: Option<TerminalSize>,
        answer: impl FnOnce(u64, u64, u64) -> Answer,
    ) -> Option<()> {
        let attachment = Arc::new(Attachment {
            connection: connection.clone(),
            taken_over: AtomicBool::new(false),
            dropped: Arc::default(),
        });
        let mut state = self.shared.state();
        if from > state.end() {
            return None;
        }
        let from = from.max(state.start);
        let (to, next_input) = (state.end(), state.next_input);
        let old = state.attachment.replace(attachment.clone());
        if let Some(old) = old.filter(|old| old.connection.id != connection.id) {
            old.taken_over.store(true, Ordering::Relaxed);
        }
        state.acked = from;
        state.next = from;
        state.size = size.or(state.size);
        drop(state);
        self.shared.changed.notify_all();
        // What an earlier attachment of this connection is sending goes out before the answer.
        self.senders.retain(Sender::is_going_out);
        let earlier = (self.senders.iter().rev())
            .find(|sender| sender.attachment.connection.id == connection.id)
            .map(|sender| sender.done.clone());
        let (working, done) = async_channel::bounded::<()>(1);
        self.senders.push(Sender {
            attachment: attachment.clone(),
            done,
            until: None,
        });
        let (shared, answer) = (self.shared.clone(), answer(from, to, next_input));
        std::thread::spawn(move || {
            let _working = working;
            if let Some(earlier) = earlier {
                let _ = earlier.recv_blocking();
            }
            (answer.send)();
            let _ = answer.sent.recv_blocking();
            send_output(&shared, &attachment);
        });
        Some(())
    }

    /// Detaches the connection, and says whether it was the attached one.
    pub(crate) fn detach(&self, connection: u64) -> bool {
        let mut state = self.shared.state();
        let attached = attached_to(&state, connection);
        if attached {
            state.attachment = None;
            // What was kept beyond the ring for this connection is dropped with it.
            state.push(&[]);
            drop(state);
            self.shared.changed.notify_all();
        }
        attached
    }

    pub(crate) fn is_attached_to(&self, connection: u64) -> bool {
        attached_to(&self.shared.state(), connection)
    }

    /// The attached connection, unless it has closed.
    pub(crate) fn attached(&self) -> Option<Arc<DeviceConnection>> {
        let state = self.shared.state();
        let connection = state.attachment.as_ref()?.connection.clone();
        (!connection.is_closed()).then_some(connection)
    }

    /// Queues input for the shell, whole or not at all.
    pub(crate) fn type_in(&self, seq: u64, bytes: &[u8]) -> Typed {
        let mut state = self.shared.state();
        let next_input = state.next_input;
        if seq > next_input {
            return Typed::Missing;
        }
        let full = seq == next_input && state.input.len() + bytes.len() > INPUT_QUEUE;
        if seq < next_input || full {
            return Typed::Taken { next_input, full };
        }
        state.input.extend(bytes);
        state.next_input += 1;
        state.bytes_in += bytes.len() as u64;
        drop(state);
        self.shared.changed.notify_all();
        Typed::Taken {
            next_input: seq + 1,
            full,
        }
    }

    pub(crate) fn set_size(&self, size: TerminalSize) {
        self.shared.state().size = Some(size);
        self.shared.changed.notify_all();
    }

    /// Takes note of how much was drawn. `false` for more than was ever sent.
    pub(crate) fn ack(&self, offset: u64) -> bool {
        let mut state = self.shared.state();
        if offset > state.sent {
            return false;
        }
        state.acked = state.acked.max(offset);
        drop(state);
        self.shared.changed.notify_all();
        true
    }

    /// How many bytes were typed and printed.
    pub(crate) fn counts(&self) -> (u64, u64) {
        let state = self.shared.state();
        (state.bytes_in, state.end())
    }

    /// Cuts input and output at once, tells the attached connection, and ends the shell on a
    /// thread of its own, which is returned. What was read is still sent only when the shell
    /// exited or the device closed it.
    pub(crate) fn end(&self, reason: TerminalEndReason, status: Option<i32>) -> JoinHandle<()> {
        use TerminalEndReason::{Closed, Exited};
        let mut state = self.shared.state();
        if !matches!(reason, Exited | Closed) {
            for sender in &self.senders {
                sender.attachment.dropped.store(true, Ordering::SeqCst);
            }
        }
        state.ended = Some((reason, status));
        state.input.clear();
        drop(state);
        self.shared.changed.notify_all();
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            if let Err(error) = shared.shell.hang_up() {
                eprintln!("Ending a terminal: {error}");
            }
        })
    }

    /// Sends no more output to the connections `which` picks, attached or not, and gives each
    /// until then to pass on what it holds.
    pub(crate) fn drop_output(
        &mut self,
        until: Instant,
        which: impl Fn(&DeviceConnection) -> bool,
    ) {
        let state = self.shared.state();
        for sender in &mut self.senders {
            if which(&sender.attachment.connection) {
                sender.attachment.dropped.store(true, Ordering::SeqCst);
                sender.until.get_or_insert(until);
            }
        }
        drop(state);
        self.shared.changed.notify_all();
    }

    /// The threads still sending to a connection.
    pub(crate) fn senders(&self) -> Vec<async_channel::Receiver<()>> {
        (self.senders.iter().map(|sender| sender.done.clone())).collect()
    }

    /// Whether some of it may still be on its way to a connection.
    pub(crate) fn is_going_out(&self) -> bool {
        self.senders.iter().any(Sender::is_going_out)
    }

    /// Whether its shell still runs, as one being ended may for a while.
    pub(crate) fn shell_runs(&self) -> bool {
        !self.shared.exited.load(Ordering::SeqCst)
    }

    /// Whether output of it, ended or not, has still to leave the host.
    pub(crate) fn has_output_left(&self) -> bool {
        let state = self.shared.state();
        let unsent = (state.attachment.as_ref()).is_some_and(|attachment| {
            state.next < state.end() && !attachment.dropped.load(Ordering::SeqCst)
        });
        unsent || self.senders.iter().any(Sender::is_held)
    }

    /// The connections that had their time to pass on what they hold, and hold it still.
    pub(crate) fn still_holding(&self, now: Instant) -> impl Iterator<Item = u64> {
        (self.senders.iter())
            .filter(move |sender| {
                sender.is_open_and_held() && sender.until.is_some_and(|until| now >= until)
            })
            .map(|sender| sender.attachment.connection.id)
    }
}

fn attached_to(state: &State, connection: u64) -> bool {
    (state.attachment.as_ref()).is_some_and(|attached| attached.connection.id == connection)
}

/// Reads the shell into the ring, as far as the window allows.
fn read(shared: &Shared) {
    let mut buffer = vec![0; READ];
    while let Some(room) = shared.wait(|state| match (state.ended, state.room()) {
        (Some(_), _) => Some(None),
        (None, 0) => None,
        (None, room) => Some(Some(room)),
    }) {
        match (&shared.shell).read(&mut buffer[..room]) {
            Ok(0) => break,
            Ok(count) => {
                let mut state = shared.state();
                if state.ended.is_some() {
                    break;
                }
                state.push(&buffer[..count]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
        shared.changed.notify_all();
    }
    shared.state().read_all = true;
    shared.changed.notify_all();
}

/// Writes the queued input to the shell, as long as the session has not ended: it looks and
/// writes under the state's lock, so nothing is written once `end` has run. It waits for room
/// without the lock.
fn write(shared: &Shared) {
    use std::io::ErrorKind::{Interrupted, WouldBlock};
    while let Some(written) = shared.wait(|state| match state.ended {
        Some(_) => Some(None),
        None if state.input.is_empty() => None,
        None => {
            let piece: Vec<u8> = state.input.iter().take(WRITE).copied().collect();
            let written = shared.shell.write_now(&piece);
            if let Ok(count) = written {
                state.input.drain(..count);
            }
            Some(Some(written))
        }
    }) {
        let waited = match written {
            Err(error) if error.kind() == WouldBlock => shared.shell.await_room(),
            written => written.map(drop),
        };
        match waited {
            Err(error) if error.kind() != Interrupted => return,
            _ => {}
        }
    }
}

/// Gives the shell the newest size asked for, also while it does not read its input.
fn resize(shared: &Shared) {
    while let Some(size) = shared.wait(|state| match state.ended {
        Some(_) => Some(None),
        None => state.size.take().map(Some),
    }) {
        // A size that does not take is only drawn wrong.
        let _ = shared.shell.resize(size);
    }
}

/// Waits for the shell to exit, and a little for the last it printed.
fn wait_for_exit(shared: &Shared) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt as _;
    let status = shared.shell.wait().ok();
    shared.exited.store(true, Ordering::SeqCst);
    let state = shared.state();
    let _ = (shared.changed).wait_timeout_while(state, LAST_OUTPUT, |state| {
        !state.read_all && state.ended.is_none()
    });
    status
        .map(|status| (status.code()).unwrap_or_else(|| 128 + status.signal().unwrap_or_default()))
}

/// What a sending thread does next.
enum Next {
    Output(u64, Vec<u8>),
    Closed(TerminalEndReason, Option<i32>),
    Stop,
}

/// Sends a connection the output from where it attached, then how the session ended, until
/// another attachment takes its place or the connection closes.
fn send_output(shared: &Shared, attachment: &Arc<Attachment>) {
    loop {
        // Waits for output, then a moment for more of it.
        shared.wait(|state| {
            (state.ended.is_some() || !state.is_attached(attachment) || state.next < state.end())
                .then_some(())
        });
        let state = shared.state();
        let waited = (shared.changed).wait_timeout_while(state, TICK, |state| {
            state.ended.is_none()
                && state.is_attached(attachment)
                && state.end() - state.next < TERMINAL_PIECE_BYTES as u64
        });
        let (mut state, _) = waited.unwrap_or_else(|e| e.into_inner());
        let next = if !state.is_attached(attachment) {
            match attachment.taken_over.load(Ordering::Relaxed) {
                true => Next::Closed(TerminalEndReason::TakenOver, None),
                false => Next::Stop,
            }
        } else if state.next < state.end() && !attachment.dropped.load(Ordering::SeqCst) {
            let offset = state.next;
            let skip = (offset - state.start) as usize;
            let bytes: Vec<u8> = (state.ring.iter().skip(skip))
                .take(TERMINAL_PIECE_BYTES)
                .copied()
                .collect();
            state.next += bytes.len() as u64;
            state.sent = state.sent.max(state.next);
            Next::Output(offset, bytes)
        } else if let Some((reason, status)) = state.ended {
            Next::Closed(reason, status)
        } else {
            Next::Stop
        };
        drop(state);
        let terminal_id = shared.id.clone();
        let (message, last) = match next {
            Next::Output(offset, bytes) => {
                let bytes = BASE64.encode(bytes);
                let message = TerminalMessage::TerminalOutput {
                    terminal_id,
                    offset,
                    bytes,
                };
                (message, false)
            }
            Next::Closed(reason, exit_status) => {
                let message = TerminalMessage::TerminalClosed {
                    terminal_id,
                    reason,
                    exit_status,
                };
                (message, true)
            }
            Next::Stop => return,
        };
        let Ok(message) = serde_json::to_vec(&message) else {
            return;
        };
        let outbox = &attachment.connection.outbox;
        let sent = match last {
            true => outbox.send(message),
            false => outbox.send_unless(message, &attachment.dropped),
        };
        if sent.is_err() || last {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        State {
            ring: VecDeque::new(),
            start: 0,
            acked: 0,
            sent: 0,
            next: 0,
            attachment: None,
            input: VecDeque::new(),
            next_input: 1,
            bytes_in: 0,
            size: None,
            read_all: false,
            ended: None,
        }
    }
    fn attachment() -> Arc<Attachment> {
        Arc::new(Attachment {
            connection: DeviceConnection::for_tests(1, "phone"),
            taken_over: AtomicBool::new(false),
            dropped: Arc::default(),
        })
    }

    #[test]
    fn the_ring_keeps_the_last_mebibyte() {
        let mut state = state();
        for _ in 0..RING / READ + 1 {
            state.push(&[b'a'; READ]);
        }
        assert_eq!((state.ring.len(), state.start), (RING, READ as u64));
        assert_eq!(state.end(), (RING + READ) as u64);
    }

    #[test]
    fn what_the_attached_connection_has_still_to_be_sent_is_never_dropped() {
        let mut state = state();
        state.push(&vec![b'a'; RING]);
        state.attachment = Some(attachment());
        // A read that had begun before the attach ends after it.
        state.push(&[b'b'; READ]);
        assert_eq!(state.start, 0);
        state.next = READ as u64;
        state.push(&[]);
        assert_eq!(state.start, READ as u64);
    }

    #[test]
    fn reading_stops_at_the_window_only_while_attached() {
        let mut state = state();
        state.push(&vec![b'a'; WINDOW as usize]);
        assert_eq!(state.room(), READ);
        state.attachment = Some(attachment());
        assert_eq!(state.room(), 0);
        state.acked = 10;
        assert_eq!(state.room(), 10);
        state.attachment = None;
        assert_eq!(state.room(), READ);
    }

    /// A connection that takes a message only once the test lets it, by closing `gate`.
    struct Stuck {
        gate: async_channel::Receiver<()>,
        messages: async_channel::Sender<String>,
    }
    impl crate::socket::Outbox for Stuck {
        fn send(&self, message: Vec<u8>) -> anyhow::Result<()> {
            let _ = self.gate.recv_blocking();
            Ok((self.messages).send_blocking(String::from_utf8(message)?)?)
        }
    }

    #[test]
    fn an_attach_is_answered_after_what_is_being_sent_and_before_what_it_replays() {
        let home = tempfile::tempdir().unwrap();
        let script = "printf %1000s x; read line";
        std::fs::write(home.path().join(".profile"), script).unwrap();
        let size = TerminalSize {
            rows: 24,
            columns: 80,
        };
        let shell = workspace_core::login_shell::LoginShell::new("/bin/dash", home.path(), "t")
            .start(home.path(), size)
            .unwrap();
        let mut session = Session::run("t".into(), shell, |_| {});
        let (opening, gate) = async_channel::bounded::<()>(1);
        let (said, messages) = async_channel::unbounded();
        let stuck = Arc::new(Stuck {
            gate,
            messages: said.clone(),
        });
        let address = std::net::Ipv4Addr::LOCALHOST;
        let connection = Arc::new(DeviceConnection::new(1, "phone".into(), address, stuck));
        let answer = |name: &'static str, sent| {
            let said = said.clone();
            Answer {
                send: Box::new(move || said.send_blocking(name.into()).unwrap()),
                sent,
            }
        };
        let moment = Duration::from_millis(100);
        until(|| session.counts().1 == 1000);
        let (sending, sent) = async_channel::bounded(1);
        session.attach(&connection, 0, None, |_, _, _| answer("first", sent));
        assert_eq!(messages.recv_blocking().unwrap(), "first");
        std::thread::sleep(moment);
        assert_eq!(
            session.shared.state().next,
            0,
            "the answer is still going out"
        );
        drop(sending);
        // Its output is on its way to the connection now, and stuck.
        until(|| session.shared.state().next == 1000);
        let (sending, sent) = async_channel::bounded::<()>(1);
        session.attach(&connection, 7, None, |from, to, _| {
            assert_eq!((from, to), (7, 1000));
            answer("second", sent)
        });
        drop(sending);
        std::thread::sleep(moment);
        assert!(messages.is_empty(), "nothing overtakes it");
        drop(opening);
        let order = [(); 3].map(|()| messages.recv_blocking().unwrap());
        assert!(order[0].contains("\"offset\":0"), "{order:?}");
        assert_eq!(order[1], "second");
        assert!(order[2].contains("\"offset\":7"), "{order:?}");
        session.end(TerminalEndReason::Closed, None).join().unwrap();
    }

    #[test]
    fn an_older_ack_is_ignored_and_an_attach_sets_where_it_starts() {
        let home = tempfile::tempdir().unwrap();
        let script = "printf %1000s x; read line";
        std::fs::write(home.path().join(".profile"), script).unwrap();
        let size = TerminalSize {
            rows: 24,
            columns: 80,
        };
        let shell = workspace_core::login_shell::LoginShell::new("/bin/dash", home.path(), "t")
            .start(home.path(), size)
            .unwrap();
        let mut session = Session::run("t".into(), shell, |_| {});
        until(|| session.counts().1 == 1000);
        let connection = DeviceConnection::for_tests(1, "phone");
        let attach = |session: &mut Session, from| {
            let sent = async_channel::bounded(1).1;
            let answer = |_, _, _| Answer {
                send: Box::new(|| {}),
                sent,
            };
            session.attach(&connection, from, None, answer).unwrap();
        };
        let acked = |session: &Session| session.shared.state().acked;
        attach(&mut session, 100);
        assert_eq!(acked(&session), 100);
        until(|| session.shared.state().sent == 1000);
        assert!(session.ack(900));
        assert!(session.ack(400));
        assert_eq!(acked(&session), 900, "an older one");
        attach(&mut session, 300);
        assert_eq!(acked(&session), 300, "set back too");
        session.end(TerminalEndReason::Closed, None).join().unwrap();
    }

    #[test]
    fn nothing_typed_reaches_the_program_once_the_session_has_ended() {
        let home = tempfile::tempdir().unwrap();
        let script = "stty raw -echo; : >ready
            until [ -e go ]; do sleep 0.02; done; cat >got";
        std::fs::write(home.path().join(".profile"), script).unwrap();
        let size = TerminalSize {
            rows: 24,
            columns: 80,
        };
        let shell = workspace_core::login_shell::LoginShell::new("/bin/dash", home.path(), "t")
            .start(home.path(), size)
            .unwrap();
        let session = Session::run("t".into(), shell, |_| {});
        until(|| home.path().join("ready").exists());
        session.type_in(1, &[b'x'; TERMINAL_PIECE_BYTES]);
        // The program reads nothing, so the writer waits for room with more to write.
        let waiting = || session.shared.state().input.len();
        let mut last = usize::MAX;
        until(|| {
            std::thread::sleep(Duration::from_millis(100));
            let was = std::mem::replace(&mut last, waiting());
            was == last && last > WRITE
        });
        let written = TERMINAL_PIECE_BYTES - last;
        // As `end` does, with the terminal left open: the cut that follows is another thread's.
        session.shared.state().ended = Some((TerminalEndReason::Revoked, None));
        std::fs::write(home.path().join("go"), "").unwrap();
        let got = || std::fs::read(home.path().join("got")).map_or(0, |got| got.len());
        until(|| got() >= written);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(got(), written);
        let _ = session.end(TerminalEndReason::Revoked, None).join();
    }

    fn until(mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
