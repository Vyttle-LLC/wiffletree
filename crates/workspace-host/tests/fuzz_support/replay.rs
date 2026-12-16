//! Says what replays the case a target is in, however the target ends: a failure, a hang, an
//! abort, a crash or a signal to stop. Only SIGKILL leaves nothing.
use std::{
    fmt::{self, Debug, Write as _},
    ptr::null_mut,
    sync::{
        Mutex, Once,
        atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// The longest one case may take, a sequence of steps included, before it counts as a hang.
pub const CASE_LIMIT: Duration = Duration::from_secs(60);
/// The most of an input that is kept; its seed makes the rest again.
const INPUT_BYTES: usize = 64 * 1024;

/// What a signal handler writes: bytes that stay put, and how many, none while they change.
static BYTES: AtomicPtr<u8> = AtomicPtr::new(null_mut());
static LENGTH: AtomicUsize = AtomicUsize::new(0);
/// The case now running and when it must end; `None` between targets.
static ENDS: Mutex<Option<Instant>> = Mutex::new(None);
/// `CASE_LIMIT` in milliseconds, or what the test of this file sets.
pub static LIMIT_MS: AtomicU64 = AtomicU64::new(CASE_LIMIT.as_millis() as u64);

/// Text up to a limit, so a large input costs little to keep.
struct Bounded(String);
impl fmt::Write for Bounded {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.0.len() + text.len() > INPUT_BYTES {
            self.0.push_str("… cut short; the seed makes it whole");
            return Err(fmt::Error);
        }
        self.0.push_str(text);
        Ok(())
    }
}

/// A target's turn, watched until this is dropped, its host's end included.
pub struct Watched;
impl Watched {
    pub fn begin() -> Self {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            handle_signals();
            std::thread::spawn(watch);
        });
        // Allocated once and never freed: a handler may be reading it.
        let buffer = Vec::<u8>::with_capacity(INPUT_BYTES + 1024).leak();
        BYTES
            .compare_exchange(
                null_mut(),
                buffer.as_mut_ptr(),
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .ok();
        *ends() = Some(Instant::now() + limit());
        Self
    }
    /// Keeps the case about to run.
    pub fn case(&self, target: &str, seed: u64, input: &impl Debug) {
        let mut text = Bounded(String::new());
        let _ = write!(
            text,
            "{target}: replay with WIFFLETREE_FUZZ_SEED={seed}. The input was:\n{input:?}"
        );
        text.0.push('\n');
        LENGTH.store(0, Ordering::SeqCst);
        // SAFETY: the buffer is longer than any text kept, lives as long as the process, and only
        // the target whose turn it is writes to it.
        unsafe {
            BYTES
                .load(Ordering::SeqCst)
                .copy_from_nonoverlapping(text.0.as_ptr(), text.0.len())
        };
        LENGTH.store(text.0.len(), Ordering::SeqCst);
        *ends() = Some(Instant::now() + limit());
    }
    /// Says what replays the case that just failed, before it is made smaller.
    pub fn say(&self) {
        say();
    }
}
impl Drop for Watched {
    fn drop(&mut self) {
        *ends() = None;
        LENGTH.store(0, Ordering::SeqCst);
    }
}

fn ends() -> std::sync::MutexGuard<'static, Option<Instant>> {
    ENDS.lock().unwrap_or_else(|e| e.into_inner())
}
fn limit() -> Duration {
    Duration::from_millis(LIMIT_MS.load(Ordering::Relaxed))
}

/// Aborts the process, which says what replays it, once a case has run too long.
fn watch() {
    loop {
        std::thread::sleep(Duration::from_millis(100));
        if ends().is_some_and(|ends| Instant::now() > ends) {
            write(b"A fuzz case, or the host's end after it, hung.\n");
            std::process::abort();
        }
    }
}

/// Writes to standard error as a signal handler may: straight to the descriptor.
fn write(mut bytes: &[u8]) {
    while !bytes.is_empty() {
        // SAFETY: a readable slice and its length.
        match unsafe { libc::write(2, bytes.as_ptr().cast(), bytes.len()) } {
            written @ 1.. => bytes = &bytes[written as usize..],
            _ => return,
        }
    }
}
fn say() {
    let (bytes, length) = (BYTES.load(Ordering::SeqCst), LENGTH.load(Ordering::SeqCst));
    if !bytes.is_null() && length > 0 {
        // SAFETY: `case` filled that much of a buffer that is never freed.
        write(unsafe { std::slice::from_raw_parts(bytes, length) });
    }
}

/// The signals that end a process by themselves, and those whose handler Rust's own follows.
const SIGNALS: [i32; 8] = [
    libc::SIGABRT,
    libc::SIGTERM,
    libc::SIGINT,
    libc::SIGILL,
    libc::SIGFPE,
    libc::SIGTRAP,
    libc::SIGSEGV,
    libc::SIGBUS,
];
/// What handled each signal before, such as Rust's report of a stack overflow.
static BEFORE: [AtomicPtr<libc::sigaction>; SIGNALS.len()] =
    [const { AtomicPtr::new(null_mut()) }; SIGNALS.len()];

fn handle_signals() {
    for (signal, before) in SIGNALS.iter().zip(&BEFORE) {
        // SAFETY: all-zero `sigaction`s are valid, and both live past the call.
        unsafe {
            let earlier = Box::leak(Box::new(std::mem::zeroed::<libc::sigaction>()));
            libc::sigaction(*signal, std::ptr::null(), earlier);
            before.store(earlier, Ordering::SeqCst);
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_signal as extern "C" fn(libc::c_int) as usize;
            action.sa_flags = libc::SA_ONSTACK;
            libc::sigaction(*signal, &action, null_mut());
        }
    }
}
/// Says what replays the case, once, then lets the signal do what it did before.
extern "C" fn on_signal(signal: libc::c_int) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::SeqCst) {
        say();
    }
    let Some(at) = SIGNALS.iter().position(|known| *known == signal) else {
        return;
    };
    // SAFETY: what `handle_signals` stored. A fault happens again on return, under the handler
    // put back here; any other signal is raised again.
    unsafe {
        libc::sigaction(signal, BEFORE[at].load(Ordering::SeqCst), null_mut());
        if ![libc::SIGSEGV, libc::SIGBUS].contains(&signal) {
            libc::raise(signal);
        }
    }
}
