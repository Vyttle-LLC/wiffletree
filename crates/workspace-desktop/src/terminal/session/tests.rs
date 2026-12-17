//! Sessions with an engine or a shell that misbehaves, and with real ones.
use super::*;
use crate::terminal::engine::{Ghostty, Link, Outcome, Press};
use ghostty_vt::{KeyAction, Modifiers, Rgb, Theme};
use std::sync::atomic::AtomicBool;
use workspace_core::login_shell::LoginShell;

const SIZE: Size = Size {
    columns: 40,
    rows: 5,
    cell_width: 8,
    cell_height: 16,
};
const PATIENCE: Duration = Duration::from_secs(20);
/// Far longer than the window may take, and far shorter than a stalled engine does.
const AT_ONCE: Duration = Duration::from_millis(200);

pub(in crate::terminal) fn theme() -> Theme {
    Theme {
        foreground: Rgb(1, 1, 1),
        background: Rgb(2, 2, 2),
        cursor: Rgb(3, 3, 3),
        ansi: [Rgb(4, 4, 4); 16],
    }
}

pub(in crate::terminal) fn await_that(what: &str, mut holds: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !holds() {
        assert!(Instant::now() < deadline, "never: {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Something a thread can be held at.
#[derive(Clone, Default)]
pub(in crate::terminal) struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    pub(in crate::terminal) fn set(&self, shut: bool) {
        *lock(&self.0.0) = shut;
        self.0.1.notify_all();
    }
    pub(in crate::terminal) fn pass(&self) {
        drop(self.0.1.wait_while(lock(&self.0.0), |shut| *shut));
    }
}

/// What a fake engine was asked to do.
#[derive(Default)]
pub(in crate::terminal) struct Seen {
    pub(in crate::terminal) pieces: Vec<usize>,
    pub(in crate::terminal) requests: Vec<Request>,
    pub(in crate::terminal) resizes: Vec<Size>,
    drags: usize,
    pub(in crate::terminal) points: Vec<Option<(u16, u16)>>,
    frames: usize,
    /// How much had been parsed at the last frame.
    parsed_at_frame: usize,
}

impl Seen {
    fn parsed(&self) -> usize {
        self.pieces.iter().sum()
    }
}

#[derive(Clone, Default)]
pub(in crate::terminal) struct Fake {
    pub(in crate::terminal) gate: Gate,
    pub(in crate::terminal) seen: Arc<Mutex<Seen>>,
    /// What its frames say the program wants, and the link they show.
    pub(in crate::terminal) wants_mouse: bool,
    pub(in crate::terminal) link: Option<Link>,
    piece_takes: Duration,
    fails: Arc<AtomicBool>,
    /// What each request sends the shell.
    sends: usize,
}

impl Engine for Fake {
    fn feed(&mut self, output: &[u8]) -> Result<Vec<u8>, Error> {
        lock(&self.seen).pieces.push(output.len());
        self.gate.pass();
        thread::sleep(self.piece_takes);
        if self.fails.load(Ordering::SeqCst) {
            return Err(Error::OutOfMemory);
        }
        Ok(b"answer".to_vec())
    }
    fn apply(&mut self, request: Request) -> Result<Outcome, Error> {
        self.gate.pass();
        lock(&self.seen).requests.push(request);
        Ok(vec![b'x'; self.sends].into())
    }
    fn resize(&mut self, size: Size) -> Result<(Size, Vec<u8>), Error> {
        self.gate.pass();
        lock(&self.seen).resizes.push(size);
        Ok((size, b"resized".to_vec()))
    }
    fn drag(&mut self, _: (f64, f64)) -> Result<(), Error> {
        self.gate.pass();
        lock(&self.seen).drags += 1;
        Ok(())
    }
    fn point(&mut self, at: Option<(u16, u16)>) -> Result<(), Error> {
        self.gate.pass();
        lock(&self.seen).points.push(at);
        Ok(())
    }
    fn frame(&mut self) -> Result<Frame, Error> {
        let mut seen = lock(&self.seen);
        seen.frames += 1;
        seen.parsed_at_frame = seen.parsed();
        Ok(Frame {
            rows: Vec::new(),
            // Tells one frame from another.
            size: Size {
                rows: seen.frames as u16,
                ..SIZE
            },
            cursor: None,
            cursor_color: None,
            foreground: Rgb(0, 0, 0),
            background: Rgb(0, 0, 0),
            wants_mouse: self.wants_mouse,
            link: self.link.clone(),
        })
    }
}

/// A shell whose output the test gives, and which reads its input only when let.
#[derive(Default)]
pub(in crate::terminal) struct FakeShell {
    output: Mutex<VecDeque<Vec<u8>>>,
    reads: AtomicUsize,
    changed: Condvar,
    pub(in crate::terminal) input: Mutex<Vec<u8>>,
    reading: Gate,
    writing: AtomicBool,
    hung_up: Mutex<bool>,
    /// The program in its foreground.
    pub(in crate::terminal) program: Mutex<Option<i32>>,
    /// A shell that outlasts its hang-up.
    stubborn: Gate,
}

impl FakeShell {
    pub(in crate::terminal) fn print(&self, bytes: &[u8]) {
        lock(&self.output).push_back(bytes.to_vec());
        self.changed.notify_all();
    }
    pub(in crate::terminal) fn is_hung_up(&self) -> bool {
        *lock(&self.hung_up)
    }
}

impl Shell for FakeShell {
    fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        let waits = |output: &mut VecDeque<Vec<u8>>| output.is_empty() && !self.is_hung_up();
        let mut output = (self.changed)
            .wait_while(lock(&self.output), waits)
            .unwrap();
        self.reads.fetch_add(1, Ordering::SeqCst);
        let Some(next) = output.pop_front() else {
            return Ok(0);
        };
        buffer[..next.len()].copy_from_slice(&next);
        Ok(next.len())
    }
    fn write(&self, bytes: &[u8]) -> io::Result<usize> {
        self.writing.store(true, Ordering::SeqCst);
        self.reading.pass();
        self.writing.store(false, Ordering::SeqCst);
        if self.is_hung_up() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        lock(&self.input).extend(bytes);
        Ok(bytes.len())
    }
    fn resize(&self, _: TerminalSize) -> io::Result<()> {
        Ok(())
    }
    fn foreground_program(&self) -> io::Result<Option<i32>> {
        Ok(*lock(&self.program))
    }
    fn hang_up(&self) {
        // Under the output's lock, so that a reader about to wait for output sees it.
        let output = lock(&self.output);
        *lock(&self.hung_up) = true;
        drop(output);
        self.changed.notify_all();
        self.reading.set(false);
        self.stubborn.pass();
    }
}

struct Rig {
    slots: Slots,
    hang_ups: HangUps,
    shell: Arc<FakeShell>,
    engine: Fake,
    session: Session,
    woken: async_channel::Receiver<()>,
}

fn rig_with(engine: Fake) -> Rig {
    let (slots, hang_ups) = (Slots::default(), HangUps::default());
    let shell = Arc::new(FakeShell::default());
    let made = engine.clone();
    let slot = slots.take().unwrap();
    let (session, woken) = Session::start(shell.clone(), move || Ok(made), slot, hang_ups.clone());
    Rig {
        slots,
        hang_ups,
        shell,
        engine,
        session,
        woken,
    }
}

fn rig() -> Rig {
    rig_with(Fake::default())
}

/// A session whose engine is held in a call.
fn stalled() -> Rig {
    let rig = rig();
    rig.engine.gate.set(true);
    rig.shell.print(b"output");
    await_that("the engine is called", || {
        !lock(&rig.engine.seen).pieces.is_empty()
    });
    rig
}

fn key(name: &str) -> Request {
    Request::Key(Press {
        action: KeyAction::Press,
        key: name.into(),
        modifiers: Modifiers::default(),
        text: String::new(),
    })
}

#[test]
fn the_window_is_answered_at_once_while_the_engine_is_stalled() {
    let mut rig = stalled();
    let began = Instant::now();
    for n in 0..10_000u16 {
        let _ = rig.session.request(key("a"));
        rig.session.resize(SIZE);
        rig.session.drag((f64::from(n), 0.));
        rig.session.point(Some((n, 0)));
        rig.session.frame();
        rig.session.events();
        rig.session.is_unresponsive();
    }
    rig.session.end();
    assert!(began.elapsed() < Duration::from_secs(1));
    await_that("the shell is hung up", || rig.shell.is_hung_up());
    rig.engine.gate.set(false);
}

#[test]
fn a_call_that_takes_too_long_means_the_tab_does_not_respond_until_it_returns() {
    let rig = stalled();
    assert!(!rig.session.is_unresponsive());
    let began = Instant::now();
    await_that("it is unresponsive", || rig.session.is_unresponsive());
    assert!(began.elapsed() > limits::UNRESPONSIVE - AT_ONCE);
    rig.engine.gate.set(false);
    await_that("it responds again", || !rig.session.is_unresponsive());
}

#[test]
fn an_abandoned_engine_thread_counts_until_it_returns() {
    let rig = stalled();
    let Rig {
        slots,
        engine,
        session,
        shell,
        hang_ups,
        ..
    } = rig;
    let began = Instant::now();
    drop(session);
    assert!(began.elapsed() < AT_ONCE);
    assert!(hang_ups.wait(PATIENCE));
    assert!(shell.is_hung_up());
    // Restarting the tab starts another beside it.
    let mut others: Vec<Slot> = std::iter::from_fn(|| slots.take()).collect();
    assert_eq!(others.len(), limits::SHELLS - 1);
    assert_eq!(slots.used(), limits::SHELLS);
    engine.gate.set(false);
    await_that("its place is free", || slots.used() == limits::SHELLS - 1);
    others.extend(slots.take());
    assert_eq!(others.len(), limits::SHELLS);
    drop(others);
    assert_eq!(slots.used(), 0);
}

#[test]
fn quitting_with_an_abandoned_engine_thread_does_not_hang() {
    let rig = stalled();
    let began = Instant::now();
    drop(rig.session);
    assert!(rig.hang_ups.wait(PATIENCE));
    assert!(began.elapsed() < Duration::from_secs(1));
    assert_eq!(
        rig.slots.used(),
        1,
        "the engine thread is still in its call"
    );
    rig.engine.gate.set(false);
}

#[test]
fn quitting_waits_no_longer_than_it_says_for_a_shell_that_outlasts_its_hang_up() {
    let rig = rig();
    rig.shell.stubborn.set(true);
    let (hang_ups, shell) = (rig.hang_ups.clone(), rig.shell.clone());
    drop(rig.session);
    let began = Instant::now();
    assert!(!hang_ups.wait(AT_ONCE));
    assert!(began.elapsed() < AT_ONCE * 5);
    shell.stubborn.set(false);
    assert!(hang_ups.wait(PATIENCE));
}

#[test]
fn an_engine_thread_returns_its_place_when_its_session_ends() {
    let rig = rig();
    let slots = rig.slots.clone();
    drop(rig.session);
    await_that("its place is free", || slots.used() == 0);
}

#[test]
fn a_failed_engine_is_dropped_and_says_so() {
    let rig = rig();
    rig.engine.fails.store(true, Ordering::SeqCst);
    rig.shell.print(b"output");
    await_that("it says so", || {
        rig.session.events().contains(&Event::Failed)
    });
    await_that("its place is free", || rig.slots.used() == 0);
    // And one that cannot be made.
    let slots = Slots::default();
    let make = || Err::<Fake, _>(Error::OutOfMemory);
    let shell = Arc::new(FakeShell::default());
    let slot = slots.take().unwrap();
    let (session, _woken) = Session::start(shell, make, slot, HangUps::default());
    await_that("it says so", || session.events().contains(&Event::Failed));
    await_that("its place is free", || slots.used() == 0);
}

#[test]
fn output_is_parsed_in_small_pieces_and_whole() {
    let rig = rig();
    rig.shell.print(&[b'x'; 1000]);
    await_that("it is parsed", || {
        lock(&rig.engine.seen).pieces.iter().sum::<usize>() == 1000
    });
    let pieces = lock(&rig.engine.seen).pieces.clone();
    assert!(pieces.iter().all(|piece| *piece <= limits::PIECE));
    assert_eq!(pieces.len(), 1000_usize.div_ceil(limits::PIECE));
}

#[test]
fn all_a_shell_printed_is_parsed_before_its_exit_is_told() {
    let rig = rig_with(Fake {
        piece_takes: Duration::from_micros(500),
        ..Fake::default()
    });
    for _ in 0..40 {
        rig.shell.print(&[b'x'; 4000]);
    }
    // The shell exits by itself: what it printed can still be read.
    rig.shell.hang_up();
    await_that("it exits", || rig.session.events().contains(&Event::Exited));
    assert_eq!(lock(&rig.engine.seen).parsed(), 40 * 4000);
    // And in many small reads, all waiting when the exit is.
    let rig = stalled();
    for _ in 0..40 {
        rig.shell.print(b"output");
    }
    rig.shell.hang_up();
    await_that("the end is read", || {
        lock(&rig.session.shared.inbox).output_ended
    });
    rig.engine.gate.set(false);
    await_that("it exits", || rig.session.events().contains(&Event::Exited));
    assert_eq!(lock(&rig.engine.seen).parsed(), 41 * 6);
}

#[test]
fn parsing_makes_room_for_more_output_and_requests_for_more_pastes() {
    let rig = rig();
    let total = limits::OUTPUT * 4;
    for _ in 0..total / (16 << 10) {
        rig.shell.print(&[b'x'; 16 << 10]);
    }
    await_that("all is parsed", || lock(&rig.engine.seen).parsed() == total);
    for pastes in 1..=3 {
        let text = "x".repeat(limits::PASTE_MOST);
        let paste = Request::Paste {
            text,
            confirmed: true,
        };
        rig.session.request(paste).unwrap();
        await_that("it is taken", || {
            lock(&rig.engine.seen).requests.len() == pastes
        });
    }
}

#[test]
fn the_shell_hears_the_engines_answers() {
    let rig = rig();
    rig.shell.print(b"output");
    let heard = || lock(&rig.shell.input).clone();
    await_that("the answer is heard", || heard() == b"answer");
    rig.session.resize(SIZE);
    await_that("the resize is heard", || heard() == b"answerresized");
}

#[test]
fn the_engine_hears_where_the_pointer_is() {
    let rig = rig();
    for at in [Some((3, 4)), None] {
        rig.session.point(at);
        await_that("it hears", || {
            lock(&rig.engine.seen).points.last() == Some(&at)
        });
    }
}

#[test]
fn bulk_output_is_published_only_so_often_and_all_of_it_in_the_end() {
    let rig = rig();
    let began = Instant::now();
    let mut printed = 0;
    while began.elapsed() < Duration::from_millis(500) {
        rig.shell.print(&[b'x'; 1000]);
        printed += 1000;
        thread::sleep(Duration::from_millis(1));
    }
    await_that("all is parsed", || {
        lock(&rig.engine.seen).parsed() == printed
    });
    let frames = lock(&rig.engine.seen).frames as u128;
    let most = began.elapsed().as_millis() / limits::FRAME.as_millis() + 2;
    assert!(frames <= most, "{frames} frames, at most {most}");
    assert!(frames >= 2, "{frames}: it is seen meanwhile");
    // What came last is published too, with nothing more to wake the engine thread.
    await_that("the last frame", || {
        lock(&rig.engine.seen).parsed_at_frame == printed
    });
}

#[test]
fn what_the_human_does_is_published_sooner_and_still_only_so_often() {
    let rig = rig();
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(500) {
        rig.session.point(Some((1, 1)));
        thread::sleep(Duration::from_millis(1));
    }
    let frames = lock(&rig.engine.seen).frames as u128;
    let most = began.elapsed().as_millis() / limits::ASKED_FRAME.as_millis() + 2;
    assert!(frames <= most, "{frames} frames, at most {most}");
    // How much sooner is told by the wait, which a busy machine does not change.
    let now = Some(Instant::now());
    assert!(due_in(now, true) <= limits::ASKED_FRAME);
    assert!(due_in(now, false) > limits::ASKED_FRAME);
    assert!(due_in(None, false).is_zero());
}

#[test]
fn every_thread_of_an_ended_session_returns_whatever_it_was_waiting_for() {
    let rig = rig();
    // The writer waits for a shell that does not read what it has been sent.
    rig.shell.reading.set(true);
    rig.shell.print(b"output");
    await_that("there is an answer to write", || {
        !lock(&rig.session.shared.outbox).bytes.is_empty()
    });
    await_that("the writer waits for the shell", || {
        rig.shell.writing.load(Ordering::SeqCst)
    });
    // The engine thread is in a call, and the reader waits for room.
    rig.engine.gate.set(true);
    for _ in 0..40 {
        rig.shell.print(&[b'x'; 16 << 10]);
    }
    await_that("the reader waits for room", || {
        lock(&rig.session.shared.inbox).output_bytes >= limits::OUTPUT
    });
    drop(rig.session);
    rig.engine.gate.set(false);
    await_that("they let go of the shell", || {
        Arc::strong_count(&rig.shell) == 1
    });
}

#[test]
fn an_idle_tab_responds() {
    let rig = rig();
    rig.shell.print(b"output");
    await_that("it is parsed", || lock(&rig.engine.seen).parsed() > 0);
    thread::sleep(limits::UNRESPONSIVE + AT_ONCE);
    assert!(!rig.session.is_unresponsive());
}

#[test]
fn input_is_taken_between_pieces_of_costly_output() {
    let rig = rig_with(Fake {
        piece_takes: Duration::from_millis(5),
        ..Fake::default()
    });
    // About 1.3 s of parsing.
    rig.shell.print(&[b'x'; 16 << 10]);
    await_that("parsing began", || {
        !lock(&rig.engine.seen).pieces.is_empty()
    });
    rig.session.request(key("a")).unwrap();
    await_that("the key is taken", || {
        !lock(&rig.engine.seen).requests.is_empty()
    });
    let parsed = lock(&rig.engine.seen).pieces.len();
    assert!(parsed < 128, "{parsed} of 256 pieces came first");
}

#[test]
fn ending_a_session_stops_the_parsing_of_output_it_already_has() {
    let rig = rig_with(Fake {
        piece_takes: Duration::from_millis(5),
        ..Fake::default()
    });
    rig.shell.print(&[b'x'; 16 << 10]);
    await_that("parsing began", || {
        !lock(&rig.engine.seen).pieces.is_empty()
    });
    drop(rig.session);
    await_that("its place is free", || rig.slots.used() == 0);
    assert!(lock(&rig.engine.seen).pieces.len() < 128);
}

#[test]
fn only_the_latest_frame_is_kept_however_slowly_the_window_draws() {
    let rig = rig();
    for _ in 0..50 {
        rig.shell.print(b"output");
        thread::sleep(Duration::from_millis(2));
    }
    await_that("all is parsed", || {
        lock(&rig.engine.seen).pieces.len() == 50
    });
    let latest = || lock(&rig.engine.seen).frames as u16;
    await_that("the last frame is there", || {
        let frame = rig.session.frame();
        frame.is_some_and(|frame| frame.size.rows == latest())
    });
    assert_eq!(Arc::strong_count(&rig.session.frame().unwrap()), 2);
    // And one wake-up stands for them all.
    assert_eq!(rig.woken.len(), 1);
}

#[test]
fn a_stalled_engine_holds_no_more_output_than_the_limit() {
    let rig = stalled();
    for _ in 0..200 {
        rig.shell.print(&[b'x'; 16 << 10]);
    }
    let mut reads = 0;
    await_that("the reader stops", || {
        thread::sleep(AT_ONCE);
        std::mem::replace(&mut reads, rig.shell.reads.load(Ordering::SeqCst)) == reads
    });
    let held = lock(&rig.session.shared.inbox).output_bytes;
    assert!(held <= limits::OUTPUT + (16 << 10), "{held}");
    assert!(reads < 40, "{reads}");
    rig.engine.gate.set(false);
}

#[test]
fn a_stalled_engine_takes_no_more_requests_than_the_limit() {
    let rig = stalled();
    let taken = (0..10_000)
        .filter(|_| rig.session.request(key("a")).is_ok())
        .count();
    assert_eq!(taken, limits::REQUESTS);
    assert_eq!(rig.session.request(key("a")), Err(Refused::Busy));
    rig.engine.gate.set(false);
    await_that("they are all taken", || {
        lock(&rig.engine.seen).requests.len() == limits::REQUESTS
    });
    rig.session.request(key("a")).unwrap();
}

#[test]
fn pastes_to_a_stalled_engine_do_not_add_up_and_a_huge_one_is_refused() {
    let rig = stalled();
    let paste = |length| Request::Paste {
        text: "x".repeat(length),
        confirmed: true,
    };
    let too_long = paste(limits::PASTE_MOST + 1);
    assert_eq!(rig.session.request(too_long), Err(Refused::TooLong));
    rig.session.request(paste(limits::PASTE_MOST)).unwrap();
    assert_eq!(rig.session.request(paste(1)), Err(Refused::Busy));
    let text = Request::Text("x".into());
    assert_eq!(rig.session.request(text), Err(Refused::Busy));
    // A key holds nothing, so it is still taken.
    rig.session.request(key("a")).unwrap();
    rig.engine.gate.set(false);
}

#[test]
fn the_latest_size_and_drag_stand_for_those_before_them() {
    let rig = stalled();
    for columns in 2..=limits::COLUMNS {
        rig.session.resize(Size { columns, ..SIZE });
        rig.session.drag((f64::from(columns), 0.));
    }
    rig.engine.gate.set(false);
    await_that("they are taken", || lock(&rig.engine.seen).drags > 0);
    let last = Size {
        columns: limits::COLUMNS,
        ..SIZE
    };
    assert_eq!(lock(&rig.engine.seen).resizes, [last]);
    assert_eq!(lock(&rig.engine.seen).drags, 1);
}

#[test]
fn input_a_shell_does_not_read_is_bounded_and_refused_out_loud() {
    let rig = rig_with(Fake {
        sends: 64 << 10,
        ..Fake::default()
    });
    rig.shell.reading.set(true);
    let mut refused = false;
    await_that("input is refused", || {
        let _ = rig.session.request(key("a"));
        refused |= rig.session.events().contains(&Event::InputRefused);
        refused
    });
    assert!(lock(&rig.session.shared.outbox).bytes.len() <= limits::INPUT);
    // Reading again makes room.
    rig.shell.reading.set(false);
    await_that("there is room", || {
        lock(&rig.session.shared.outbox).bytes.is_empty()
    });
}

/// A real shell on Ghostty's engine, running a script in dash.
fn real(home: &tempfile::TempDir, script: &str) -> (Session, Slots) {
    real_as("/bin/dash", home, script)
}
fn real_as(program: &str, home: &tempfile::TempDir, script: &str) -> (Session, Slots) {
    std::fs::write(home.path().join(".profile"), script).unwrap();
    let shell = LoginShell::new(program, home.path(), "tester");
    let size = TerminalSize {
        rows: SIZE.rows,
        columns: SIZE.columns,
    };
    let shell = Arc::new(Login::start(&shell, home.path(), size).unwrap());
    let slots = Slots::default();
    let slot = slots.take().unwrap();
    let make = || Ghostty::new(SIZE, &theme());
    let (session, _) = Session::start(shell, make, slot, HangUps::default());
    (session, slots)
}

fn shows(session: &Session, text: &str) -> bool {
    let frame = session.frame();
    frame.is_some_and(|frame| frame.rows.iter().any(|row| row.text.contains(text)))
}

#[test]
fn a_real_shell_draws_what_it_prints_and_reads_what_is_typed() {
    let home = tempfile::tempdir().unwrap();
    let (session, slots) = real(&home, "echo ready; read line; echo got:$line; exit 0");
    await_that("it is ready", || shows(&session, "ready"));
    for character in ["h", "i"] {
        let press = Press {
            text: character.into(),
            key: character.into(),
            ..Press::default()
        };
        session.request(Request::Key(press)).unwrap();
    }
    session.request(key("enter")).unwrap();
    await_that("it echoes", || shows(&session, "got:hi"));
    await_that("it exits", || session.events().contains(&Event::Exited));
    await_that("its place is free", || slots.used() == 0);
}

#[test]
fn a_real_shell_hears_the_size_the_engine_has() {
    let home = tempfile::tempdir().unwrap();
    let script = "echo ready; read line; stty size; sleep 60";
    let (session, _slots) = real(&home, script);
    await_that("it is ready", || shows(&session, "ready"));
    session.resize(Size {
        columns: u16::MAX,
        rows: 7,
        ..SIZE
    });
    let taken = || session.frame().is_some_and(|frame| frame.size.rows == 7);
    await_that("the size is taken", taken);
    session.request(key("enter")).unwrap();
    let expected = format!("7 {}", limits::COLUMNS);
    await_that("it hears it", || shows(&session, &expected));
}

#[test]
fn a_program_that_took_the_shells_place_counts_as_running() {
    let home = tempfile::tempdir().unwrap();
    let script = "echo ready; read line; exec /bin/sleep 60";
    let (session, _slots) = real(&home, script);
    await_that("it is ready", || shows(&session, "ready"));
    let program = || session.shell().foreground_program().unwrap();
    assert_eq!(program(), None, "the shell itself is no program");
    session.request(key("enter")).unwrap();
    await_that("the program counts", || program().is_some());
    assert_eq!(process_name(program().unwrap()).as_deref(), Some("sleep"));
}

#[test]
fn a_login_shell_of_any_name_is_no_program() {
    let home = tempfile::tempdir().unwrap();
    // A shell of its own making, as a copy of the system's may not run: one that says it is
    // ready, waits for a line, and has a program take its place.
    let own = home.path().join("myshell");
    let source = home.path().join("myshell.c");
    let shell = r#"#include <stdio.h>
#include <unistd.h>
int main(void) {
    char line[64];
    puts("ready");
    fflush(stdout);
    fgets(line, sizeof line, stdin);
    execl("/bin/sleep", "sleep", "60", (char *)0);
    return 1;
}"#;
    std::fs::write(&source, shell).unwrap();
    let built = std::process::Command::new("cc")
        .arg("-o")
        .args([&own, &source])
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    let (session, _slots) = real_as(own.to_str().unwrap(), &home, "");
    await_that("it is ready", || shows(&session, "ready"));
    let program = || session.shell().foreground_program().unwrap();
    assert_eq!(program(), None, "the shell itself is no program");
    session.request(key("enter")).unwrap();
    await_that("the program counts", || program().is_some());
}

#[test]
fn a_programs_name_is_made_safe_to_show() {
    let name = "vim\u{202e}\n\x1b[31m x".as_bytes();
    assert_eq!(shown_name(name).as_deref(), Some("vim[31m x"));
    assert_eq!(shown_name(b"\n\x07"), None);
    assert_eq!(process_name(-1), None);
    assert!(process_name(std::process::id() as i32).is_some());
}

#[test]
fn ending_a_session_ends_the_processes_of_its_shell() {
    let home = tempfile::tempdir().unwrap();
    let pid_file = home.path().join("pid");
    let script = format!(
        "sleep 600 & echo $! >{}; echo ready; wait",
        pid_file.display()
    );
    let (mut session, _slots) = real(&home, &script);
    await_that("it is ready", || shows(&session, "ready"));
    let pid: i32 = std::fs::read_to_string(pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    session.end();
    // SAFETY: signal 0 only asks whether the process is there.
    await_that("it is gone", || unsafe { libc::kill(pid, 0) } != 0);
}

#[test]
fn a_paste_of_several_lines_asks_and_one_in_brackets_cannot_end_them() {
    let home = tempfile::tempdir().unwrap();
    let (session, _slots) = real(
        &home,
        "printf 'ready\\033[?2004l'; read line; exec sleep 60",
    );
    await_that("it is ready", || shows(&session, "ready"));
    let paste = |text: &str| Request::Paste {
        text: text.into(),
        confirmed: false,
    };
    session.request(paste("a\nb")).unwrap();
    let asked = Event::ConfirmPaste("a\nb".into());
    await_that("it asks", || session.events().contains(&asked));

    let mut engine = Ghostty::new(SIZE, &theme()).unwrap();
    engine.feed(b"\x1b[?2004h").unwrap();
    let sent = engine.apply(paste("a\x1b[201~\nb")).unwrap().input;
    assert!(sent.starts_with(b"\x1b[200~") && sent.ends_with(b"\x1b[201~"));
    let sent = String::from_utf8(sent).unwrap();
    assert_eq!(sent.matches("\x1b[201~").count(), 1, "{sent:?}");
}
