//! One running shell and the threads around it. A reader takes the shell's output, the engine
//! thread owns the terminal and parses it, and a writer gives the shell its input. The window
//! only adds to queues and draws the latest frame: it never calls the engine and never waits for
//! it. Every queue is bounded, so an engine that stalls holds no more memory for it.
use super::{
    engine::{Engine, Event, Frame, Request},
    limits,
};
use anyhow::Result;
use ghostty_vt::{Error, Size};
use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use std::{os::unix::ffi::OsStrExt, path::Path};
use workspace_core::login_shell::{LoginShell, ShellSession, TerminalSize};

#[cfg(test)]
pub(in crate::terminal) mod tests;

/// A shell in a terminal of its own. Tests stand in one that never reads, or ignores a hang-up.
pub(crate) trait Shell: Send + Sync {
    /// Blocks; 0 once the shell is gone.
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize>;
    /// Blocks while the shell does not read.
    fn write(&self, bytes: &[u8]) -> io::Result<usize>;
    fn resize(&self, size: TerminalSize) -> io::Result<()>;
    /// The process group of the program in the foreground, when it is not the shell.
    fn foreground_program(&self) -> io::Result<Option<i32>>;
    /// Ends the session. Blocks until it has.
    fn hang_up(&self);
}

/// What a login shell's process is called, besides the user's own.
const SHELLS: [&str; 10] = [
    "zsh", "bash", "sh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "elvish",
];

/// A process's name, as a program chose it, made safe to show.
pub(crate) fn process_name(pid: i32) -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: the buffer is valid for its length.
    let length = unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) };
    shown_name(name.get(..usize::try_from(length).ok()?)?)
}

fn shown_name(name: &[u8]) -> Option<String> {
    let name = ghostty_vt::title(&String::from_utf8_lossy(name));
    (!name.is_empty()).then_some(name)
}

/// A login shell running, which knows what its own process is called.
pub(crate) struct Login {
    session: ShellSession,
    name: Option<String>,
}
impl Login {
    pub(crate) fn start(shell: &LoginShell, folder: &Path, size: TerminalSize) -> Result<Self> {
        let name = shell.program.file_name().map(OsStrExt::as_bytes);
        Ok(Self {
            session: shell.start(folder, size)?,
            name: name.and_then(shown_name),
        })
    }
    fn is_shell(&self, name: &str) -> bool {
        self.name.as_deref() == Some(name) || SHELLS.contains(&name)
    }
}

impl Shell for Login {
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        io::Read::read(&mut &self.session, buffer)
    }
    fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        io::Write::write(&mut &self.session, bytes)
    }
    fn resize(&self, size: TerminalSize) -> io::Result<()> {
        self.session.resize(size)
    }
    fn foreground_program(&self) -> io::Result<Option<i32>> {
        let program = self.session.foreground_program()?;
        // A program that took the shell's place with `exec` has its process too.
        let leader = self.session.leader();
        let replaced = || (!self.is_shell(&process_name(leader)?)).then_some(leader);
        Ok(program.or_else(replaced))
    }
    fn hang_up(&self) {
        // The terminal is closed even when a process outlasts the hang-up.
        let _ = self.session.hang_up();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Counts the engine threads in the app, abandoned ones too, against the limit.
#[derive(Clone, Default)]
pub(crate) struct Slots(Arc<AtomicUsize>);

impl Slots {
    pub(crate) fn used(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    pub(crate) fn take(&self) -> Option<Slot> {
        let next = |used| (used < limits::SHELLS).then_some(used + 1);
        let taken = self.0.try_update(Ordering::SeqCst, Ordering::SeqCst, next);
        taken.ok().map(|_| Slot(self.0.clone()))
    }
}

/// One engine thread's place, given back when the thread returns.
pub(crate) struct Slot(Arc<AtomicUsize>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The hang-ups under way, which quitting waits for.
#[derive(Clone, Default)]
pub(crate) struct HangUps(Arc<(Mutex<usize>, Condvar)>);

impl HangUps {
    /// Hangs a shell up on a thread of its own.
    fn start(&self, shell: Arc<dyn Shell>) {
        let running = self.0.clone();
        *lock(&running.0) += 1;
        thread::spawn(move || {
            shell.hang_up();
            *lock(&running.0) -= 1;
            running.1.notify_all();
        });
    }

    /// Counts a shell that is being started, so that quitting waits until it can be hung up.
    pub(crate) fn hold(&self) -> Hold {
        *lock(&self.0.0) += 1;
        Hold(self.clone())
    }

    /// Waits until every hang-up is over, but no longer than `most`. Says whether they are.
    pub(crate) fn wait(&self, most: Duration) -> bool {
        let (running, ended) = &*self.0;
        let waited = ended.wait_timeout_while(lock(running), most, |running| *running > 0);
        *waited.unwrap_or_else(PoisonError::into_inner).0 == 0
    }
}

/// A shell being started, among the hang-ups.
pub(crate) struct Hold(HangUps);

impl Drop for Hold {
    fn drop(&mut self) {
        let (running, ended) = &*self.0.0;
        *lock(running) -= 1;
        ended.notify_all();
    }
}

/// What waits for the engine thread.
#[derive(Default)]
struct Inbox {
    output: VecDeque<Vec<u8>>,
    output_bytes: usize,
    output_ended: bool,
    requests: VecDeque<Request>,
    request_bytes: usize,
    // Only the latest of these matters.
    resize: Option<Size>,
    drag: Option<(f64, f64)>,
    point: Option<Option<(u16, u16)>>,
    closed: bool,
}

impl Inbox {
    fn is_idle(&self) -> bool {
        self.output.is_empty()
            && self.requests.is_empty()
            && self.resize.is_none()
            && self.drag.is_none()
            && self.point.is_none()
            && !self.output_ended
            && !self.closed
    }
}

/// Input on its way to the shell.
#[derive(Default)]
struct Outbox {
    bytes: VecDeque<u8>,
    closed: bool,
}

/// What the window and the threads of one session share.
struct Shared {
    inbox: Mutex<Inbox>,
    inbox_changed: Condvar,
    outbox: Mutex<Outbox>,
    outbox_changed: Condvar,
    /// Only the latest frame, so a window that draws slowly has no queue to catch up with.
    frame: Mutex<Option<Arc<Frame>>>,
    events: Mutex<VecDeque<Event>>,
    wake: async_channel::Sender<()>,
    /// When the engine call under way began, in milliseconds since `epoch`, plus one; 0 for none.
    call_began: AtomicU64,
    epoch: Instant,
}

impl Shared {
    fn wake(&self) {
        // A wake-up already waiting covers this one.
        let _ = self.wake.try_send(());
    }

    fn tell(&self, event: Event) {
        let mut events = lock(&self.events);
        // The window drains these at each wake-up. A repeat says nothing new.
        if events.back() != Some(&event) && events.len() < limits::REQUESTS {
            events.push_back(event);
        }
        drop(events);
        self.wake();
    }

    /// Adds input for the shell, all of it or none.
    fn send(&self, bytes: &[u8]) -> bool {
        if bytes.is_empty() {
            return true;
        }
        let mut outbox = lock(&self.outbox);
        if outbox.bytes.len() + bytes.len() > limits::INPUT {
            return false;
        }
        outbox.bytes.extend(bytes);
        self.outbox_changed.notify_all();
        true
    }

    /// Runs one engine call, which the window can see taking too long.
    fn call<T>(&self, call: impl FnOnce() -> T) -> T {
        let now = self.epoch.elapsed().as_millis() as u64 + 1;
        self.call_began.store(now, Ordering::SeqCst);
        let result = call();
        self.call_began.store(0, Ordering::SeqCst);
        result
    }

    fn close(&self) {
        lock(&self.inbox).closed = true;
        self.inbox_changed.notify_all();
        lock(&self.outbox).closed = true;
        self.outbox_changed.notify_all();
    }
}

/// Why a request was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The engine has not taken what it was asked before.
    Busy,
    /// More than may be pasted at once.
    TooLong,
}

/// A running shell, as the window holds it. Dropping it ends the session.
pub(crate) struct Session {
    shared: Arc<Shared>,
    shell: Arc<dyn Shell>,
    hang_ups: HangUps,
    ended: bool,
}

impl Session {
    /// Starts the threads of a shell. `engine` is made on the engine thread, because making it
    /// calls the engine too. The receiver hears of a new frame or event.
    pub(crate) fn start<E: Engine + 'static>(
        shell: Arc<dyn Shell>,
        engine: impl FnOnce() -> Result<E, Error> + Send + 'static,
        slot: Slot,
        hang_ups: HangUps,
    ) -> (Self, async_channel::Receiver<()>) {
        let (wake, woken) = async_channel::bounded(1);
        let shared = Arc::new(Shared {
            inbox: Mutex::default(),
            inbox_changed: Condvar::new(),
            outbox: Mutex::default(),
            outbox_changed: Condvar::new(),
            frame: Mutex::default(),
            events: Mutex::default(),
            wake,
            call_began: AtomicU64::new(0),
            epoch: Instant::now(),
        });
        let (reader, writer) = (shared.clone(), shared.clone());
        let (read, write) = (shell.clone(), shell.clone());
        thread::spawn(move || read_output(&reader, &*read));
        thread::spawn(move || write_input(&writer, &*write));
        let (engine_shared, engine_shell) = (shared.clone(), shell.clone());
        thread::spawn(move || {
            let _slot = slot;
            let made = engine_shared.call(engine);
            let failed = match made {
                Ok(mut engine) => run(&engine_shared, &*engine_shell, &mut engine).is_err(),
                Err(_) => true,
            };
            if failed {
                engine_shared.close();
                engine_shared.tell(Event::Failed);
            }
        });
        let session = Self {
            shared,
            shell,
            hang_ups,
            ended: false,
        };
        (session, woken)
    }

    pub(crate) fn request(&self, request: Request) -> Result<(), Refused> {
        let size = match &request {
            Request::Paste { text, .. } if text.len() > limits::PASTE_MOST => {
                return Err(Refused::TooLong);
            }
            Request::Paste { text, .. } | Request::Text(text) => text.len(),
            _ => 0,
        };
        let mut inbox = lock(&self.shared.inbox);
        if inbox.requests.len() >= limits::REQUESTS
            || inbox.request_bytes + size > limits::PASTE_MOST
        {
            return Err(Refused::Busy);
        }
        inbox.request_bytes += size;
        inbox.requests.push_back(request);
        drop(inbox);
        self.shared.inbox_changed.notify_all();
        Ok(())
    }

    pub(crate) fn resize(&self, size: Size) {
        self.replace(|inbox| inbox.resize = Some(size));
    }

    pub(crate) fn drag(&self, at: (f64, f64)) {
        self.replace(|inbox| inbox.drag = Some(at));
    }

    pub(crate) fn point(&self, at: Option<(u16, u16)>) {
        self.replace(|inbox| inbox.point = Some(at));
    }

    fn replace(&self, set: impl FnOnce(&mut Inbox)) {
        set(&mut lock(&self.shared.inbox));
        self.shared.inbox_changed.notify_all();
    }

    pub(crate) fn frame(&self) -> Option<Arc<Frame>> {
        lock(&self.shared.frame).clone()
    }

    pub(crate) fn events(&self) -> VecDeque<Event> {
        std::mem::take(&mut lock(&self.shared.events))
    }

    /// Whether an engine call has taken too long.
    pub(crate) fn is_unresponsive(&self) -> bool {
        let began = self.shared.call_began.load(Ordering::SeqCst);
        let now = self.shared.epoch.elapsed().as_millis() as u64 + 1;
        began > 0 && now.saturating_sub(began) > limits::UNRESPONSIVE.as_millis() as u64
    }

    pub(crate) fn shell(&self) -> Arc<dyn Shell> {
        self.shell.clone()
    }

    /// Ends the session from outside the engine thread, which may never return: the shell is hung
    /// up on a thread of its own, and the others stop when they can.
    pub(crate) fn end(&mut self) {
        if !std::mem::replace(&mut self.ended, true) {
            self.shared.close();
            self.hang_ups.start(self.shell.clone());
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.end();
    }
}

fn read_output(shared: &Shared, shell: &dyn Shell) {
    let mut buffer = vec![0; limits::READ];
    loop {
        let read = shell.read(&mut buffer).unwrap_or(0);
        let inbox = lock(&shared.inbox);
        let full = |inbox: &mut Inbox| inbox.output_bytes >= limits::OUTPUT && !inbox.closed;
        let mut inbox = (shared.inbox_changed)
            .wait_while(inbox, full)
            .unwrap_or_else(PoisonError::into_inner);
        if inbox.closed {
            return;
        }
        if read == 0 {
            inbox.output_ended = true;
        } else {
            inbox.output_bytes += read;
            inbox.output.push_back(buffer[..read].to_vec());
        }
        drop(inbox);
        shared.inbox_changed.notify_all();
        if read == 0 {
            return;
        }
    }
}

fn write_input(shared: &Shared, shell: &dyn Shell) {
    loop {
        let outbox = lock(&shared.outbox);
        let empty = |outbox: &mut Outbox| outbox.bytes.is_empty() && !outbox.closed;
        let outbox = (shared.outbox_changed)
            .wait_while(outbox, empty)
            .unwrap_or_else(PoisonError::into_inner);
        if outbox.closed {
            return;
        }
        let next: Vec<u8> = outbox.bytes.iter().take(limits::WRITE).copied().collect();
        drop(outbox);
        // The bytes stay counted until the shell has them, so the limit holds while it does not.
        match shell.write(&next) {
            Ok(written) => drop(lock(&shared.outbox).bytes.drain(..written)),
            Err(_) => return,
        }
    }
}

/// What the engine thread takes from the inbox at once.
struct Work {
    output: Option<Vec<u8>>,
    output_ended: bool,
    requests: VecDeque<Request>,
    resize: Option<Size>,
    drag: Option<(f64, f64)>,
    point: Option<Option<(u16, u16)>>,
}

impl Work {
    fn is_asked(&self) -> bool {
        !self.requests.is_empty()
            || self.resize.is_some()
            || self.drag.is_some()
            || self.point.is_some()
    }
}

/// Waits for work, for no longer than `patience` when there is something left to publish. `None`
/// once the session is closed.
fn take_work(shared: &Shared, patience: Option<Duration>) -> Option<Work> {
    let inbox = lock(&shared.inbox);
    let idle = |inbox: &mut Inbox| inbox.is_idle();
    let mut inbox = match patience {
        None => (shared.inbox_changed)
            .wait_while(inbox, idle)
            .unwrap_or_else(PoisonError::into_inner),
        Some(patience) => {
            (shared.inbox_changed)
                .wait_timeout_while(inbox, patience, idle)
                .unwrap_or_else(PoisonError::into_inner)
                .0
        }
    };
    if inbox.closed {
        return None;
    }
    inbox.request_bytes = 0;
    let output = inbox.output.pop_front();
    inbox.output_bytes -= output.as_ref().map_or(0, Vec::len);
    let work = Work {
        output_ended: inbox.output_ended && output.is_none(),
        output,
        requests: std::mem::take(&mut inbox.requests),
        resize: inbox.resize.take(),
        drag: inbox.drag.take(),
        point: inbox.point.take(),
    };
    drop(inbox);
    shared.inbox_changed.notify_all();
    Some(work)
}

/// The engine thread. Returns when the session is closed, or with the error that ends it.
fn run(shared: &Shared, shell: &dyn Shell, engine: &mut impl Engine) -> Result<(), Error> {
    let mut published: Option<Instant> = None;
    let mut stale = true;
    // The human did something, and sees what came of it sooner than output by itself.
    let mut asked = true;
    let mut rest: Vec<u8> = Vec::new();
    loop {
        let due = due_in(published, asked);
        let patience = if rest.is_empty() {
            stale.then_some(due)
        } else {
            Some(Duration::ZERO)
        };
        let Some(work) = take_work_unless(shared, patience, !rest.is_empty()) else {
            return Ok(());
        };
        asked |= work.is_asked();
        if let Some(size) = work.resize {
            let (used, replies) = shared.call(|| engine.resize(size))?;
            // The shell hears of the size the engine really has.
            let _ = shell.resize(TerminalSize {
                rows: used.rows,
                columns: used.columns,
            });
            shared.send(&replies);
            stale = true;
        }
        for request in work.requests {
            let outcome = shared.call(|| engine.apply(request))?;
            if !shared.send(&outcome.input) {
                shared.tell(Event::InputRefused);
            }
            if let Some(event) = outcome.event {
                shared.tell(event);
            }
            stale = true;
        }
        if let Some(at) = work.drag {
            shared.call(|| engine.drag(at))?;
            stale = true;
        }
        if let Some(at) = work.point {
            shared.call(|| engine.point(at))?;
            stale = true;
        }
        if let Some(output) = work.output {
            rest = output;
        }
        if !rest.is_empty() {
            let fed = feed(shared, engine, &rest)?;
            rest.drain(..fed);
            stale = true;
        }
        let ends = work.output_ended && rest.is_empty();
        if stale && (ends || due_in(published, asked).is_zero()) {
            let frame = shared.call(|| engine.frame())?;
            *lock(&shared.frame) = Some(Arc::new(frame));
            shared.wake();
            published = Some(Instant::now());
            (stale, asked) = (false, false);
        }
        if ends {
            shared.tell(Event::Exited);
            return Ok(());
        }
    }
}

/// How long until the next frame may be published. Output that keeps coming is taken meanwhile.
fn due_in(published: Option<Instant>, asked: bool) -> Duration {
    let pause = if asked {
        limits::ASKED_FRAME
    } else {
        limits::FRAME
    };
    published.map_or(Duration::ZERO, |at| pause.saturating_sub(at.elapsed()))
}

/// Takes work, leaving the output while some is still being parsed.
fn take_work_unless(shared: &Shared, patience: Option<Duration>, parsing: bool) -> Option<Work> {
    if !parsing {
        return take_work(shared, patience);
    }
    let mut inbox = lock(&shared.inbox);
    if inbox.closed {
        return None;
    }
    inbox.request_bytes = 0;
    Some(Work {
        output: None,
        output_ended: false,
        requests: std::mem::take(&mut inbox.requests),
        resize: inbox.resize.take(),
        drag: inbox.drag.take(),
        point: inbox.point.take(),
    })
}

/// Parses output in small pieces until the budget is spent, returning how much it parsed. A
/// closed session stops it between pieces.
fn feed(shared: &Shared, engine: &mut impl Engine, output: &[u8]) -> Result<usize, Error> {
    let began = Instant::now();
    let mut fed = 0;
    for piece in output.chunks(limits::PIECE) {
        let replies = shared.call(|| engine.feed(piece))?;
        // Answers a shell does not read are dropped: it asked, and is not listening.
        shared.send(&replies);
        fed += piece.len();
        if began.elapsed() >= limits::BUDGET {
            break;
        }
    }
    Ok(fed)
}
