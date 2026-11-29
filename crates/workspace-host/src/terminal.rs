//! Terminals driven from a paired device. The host's actor owns them: it checks every command
//! against the store and changes a session's state, which is all it does, and the threads of
//! `session` do what can wait. So nothing can open or attach after a revoke the actor has run.
pub(crate) mod networks;
pub(crate) mod session;
pub(crate) mod store;

use crate::remote::{
    DeviceConnection, ToActor,
    setup::Setups,
    uptime::{Uptime, uptime},
};
use crate::service::{Reply, Requests};
use anyhow::{Context, Result};
use networks::Network;
use session::Session;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsStr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use store::Record;
use workspace_core::{
    TERMINAL_SETUP_LABEL, TerminalChangeKind, TerminalEndReason,
    face_id::same_bytes,
    login_shell::{LoginShell, ShellSession, TerminalSize},
};

/// How long after the last Face ID signature a resume token works.
pub(crate) const TOKEN_LIFE: Duration = Duration::from_secs(5 * 60);
/// How long a terminal lives with no connection attached.
pub(crate) const AWAY_LIFE: Duration = Duration::from_secs(10 * 60);
/// How long the ending of a terminal no connection was attached to is remembered.
pub(crate) const ENDING_LIFE: Duration = Duration::from_secs(10 * 60);
pub(crate) const MAX_PER_DEVICE: usize = 2;
pub(crate) const MAX_PER_HOST: usize = 4;
/// How often deadlines are looked at while no command comes.
const TICK: Duration = Duration::from_millis(if cfg!(test) { 50 } else { 1000 });
/// How long a stopping host waits for a device to be told its terminal ended.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// How long until what the store did not take is tried again.
pub(crate) const RETRY: Duration = Duration::from_secs(5);
/// The most records kept for a store that takes none.
pub(crate) const MAX_RECORDS: usize = 1000;

/// What starts as a terminal's shell.
pub type Shell = Arc<dyn Fn() -> Result<LoginShell> + Send + Sync>;

/// How terminals run, which a test replaces.
#[derive(Clone)]
pub struct Options {
    /// Off, nothing gives access or runs a terminal.
    pub on: bool,
    pub uptime: Uptime,
    pub shell: Shell,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            on: workspace_core::TERMINALS_ON,
            uptime: Arc::new(uptime),
            shell: Arc::new(LoginShell::of_current_user),
        }
    }
}

/// A terminal whose shell is being started.
pub(crate) struct Starting {
    pub(crate) connection: Arc<DeviceConnection>,
    pub(crate) reply: Reply,
    pub(crate) sent: async_channel::Receiver<()>,
    pub(crate) signed_at: Duration,
}

pub(crate) struct Open {
    pub(crate) device: String,
    /// Unix milliseconds.
    pub(crate) opened_at: i64,
    pub(crate) session: Session,
    /// When it ends unless a connection attaches; `None` while one is.
    pub(crate) away_until: Option<Duration>,
}

/// How a terminal no connection was attached to ended.
pub(crate) struct Ending {
    pub(crate) device: String,
    pub(crate) reason: TerminalEndReason,
    pub(crate) exit_status: Option<i32>,
    pub(crate) until: Duration,
}

struct Token {
    device: String,
    bytes: Vec<u8>,
    until: Duration,
}

/// What was taken away while the store did not take it in, which stays away until it does or the
/// host restarts.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Unsaved {
    /// A device's key was to be forgotten.
    Key(String),
    /// Its level was to be lowered to View only.
    Level(String),
    /// It was to be removed.
    Row(String),
    Network(Network),
}
impl Unsaved {
    pub(crate) fn device(&self) -> Option<&str> {
        match self {
            Self::Key(device) | Self::Level(device) | Self::Row(device) => Some(device),
            Self::Network(_) => None,
        }
    }
    /// Which of its subject's changes it is, as the note that it was not saved stores it.
    pub(crate) fn bit(&self) -> u8 {
        match self {
            Self::Key(_) => 1,
            Self::Level(_) => 2,
            Self::Row(_) => 4,
            Self::Network(_) => 8,
        }
    }
    /// What it was taken from.
    pub(crate) fn subject(&self) -> String {
        match self {
            Self::Key(device) | Self::Level(device) | Self::Row(device) => device.clone(),
            Self::Network(network) => network.to_string(),
        }
    }
}

pub(crate) struct Terminals {
    pub(crate) options: Options,
    requests: Requests,
    pub(crate) setups: Setups,
    pub(crate) starting: HashMap<String, Starting>,
    pub(crate) open: HashMap<String, Open>,
    pub(crate) endings: HashMap<String, Ending>,
    /// Sessions that exited or were closed, with their device, while what they printed may still
    /// be going out to it.
    going_out: Vec<(String, Session)>,
    /// By terminal id. One outlives its terminal, to learn how that ended.
    tokens: HashMap<String, Token>,
    /// The threads that start and end shells.
    work: Vec<JoinHandle<()>>,
    /// Set to stop the thread that ticks, while one does.
    ticking: Option<Arc<AtomicBool>>,
    /// The terminals or who may use them changed, which clients at the host are told.
    pub(crate) changed: bool,
    /// The kinds of the Inbox notes raised since clients were last told.
    pub(crate) noted: Vec<TerminalChangeKind>,
    /// What the store holds that this host did not allow and has said so, by its content.
    pub(crate) not_allowed: HashSet<Vec<u8>>,
    /// How many more than are listed it last found.
    pub(crate) not_allowed_more: usize,
    pub(crate) unsaved: HashSet<Unsaved>,
    /// What is still to be written, oldest first, and when it was. The store may take it late,
    /// and nothing else waits for that.
    pub(crate) records: VecDeque<(i64, Record)>,
    /// How many found no room there.
    pub(crate) lost_records: usize,
    /// One is new, to write without waiting for the next try.
    pub(crate) new_records: bool,
    /// When to try again to write and save, and how often that was tried since nothing waited.
    pub(crate) retry: Instant,
    pub(crate) tries: u32,
}
impl Terminals {
    /// Whether something taken from the device was not saved.
    pub(crate) fn denies(&self, device: &str) -> bool {
        (self.unsaved.iter()).any(|unsaved| unsaved.device() == Some(device))
    }
    /// Refuses a command about terminals that this host, without them, does not run.
    pub(crate) fn refuse_if_off(&self, command: &workspace_core::Command) -> Result<()> {
        anyhow::ensure!(
            self.options.on || command.works_without_terminals(),
            workspace_core::TERMINALS_OFF
        );
        Ok(())
    }
    pub(crate) fn denies_network(&self, network: Network) -> bool {
        self.unsaved.contains(&Unsaved::Network(network))
    }
    /// Whether the store has still to take something.
    pub(crate) fn waits_for_store(&self) -> bool {
        !self.records.is_empty() || !self.unsaved.is_empty()
    }
    /// Counts the next try from now, unless one is due already for what waited before.
    pub(crate) fn expect_retry(&mut self) {
        if !self.waits_for_store() {
            self.retry = Instant::now() + RETRY;
            self.tries = 0;
        }
    }
    pub(crate) fn keep(&mut self, at: i64, record: Record) {
        self.expect_retry();
        match self.records.len() < MAX_RECORDS {
            true => self.records.push_back((at, record)),
            false => self.lost_records += 1,
        }
        self.new_records = true;
        self.changed = true;
    }
    /// What changed since the last time, if anything did: the notes raised, by kind.
    pub(crate) fn take_changed(&mut self) -> Option<Vec<TerminalChangeKind>> {
        let noted = std::mem::take(&mut self.noted);
        let changed = std::mem::take(&mut self.changed) || !noted.is_empty();
        changed.then_some(noted)
    }
    pub(crate) fn new(options: Options, requests: Requests) -> Self {
        Self {
            options,
            requests,
            setups: Setups::new(TERMINAL_SETUP_LABEL),
            starting: HashMap::new(),
            open: HashMap::new(),
            endings: HashMap::new(),
            going_out: vec![],
            tokens: HashMap::new(),
            work: vec![],
            ticking: None,
            changed: false,
            noted: vec![],
            not_allowed: HashSet::new(),
            not_allowed_more: 0,
            unsaved: HashSet::new(),
            records: VecDeque::new(),
            lost_records: 0,
            new_records: false,
            retry: Instant::now(),
            tries: 0,
        }
    }
    pub(crate) fn now(&self) -> Duration {
        (self.options.uptime)()
    }
    /// Has the actor look at deadlines now and then, until `rest` finds none. Called for a code
    /// shown and a terminal started, which everything else with a deadline comes from, and while
    /// a change or a record waits for the store.
    pub(crate) fn tick(&mut self) {
        if self.ticking.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.ticking = Some(stop.clone());
        let requests = self.requests.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(TICK);
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                if requests.tell_first(ToActor::TerminalTick).is_err() {
                    return;
                }
            }
        });
    }
    #[cfg(test)]
    pub(crate) fn is_ticking(&self) -> bool {
        self.ticking.is_some()
    }
    /// Stops the tick once nothing is left that can expire.
    pub(crate) fn rest(&mut self) {
        let idle = self.setups.is_empty()
            && self.starting.is_empty()
            && self.open.is_empty()
            && self.endings.is_empty()
            && self.going_out.is_empty()
            && self.tokens.is_empty()
            && !self.waits_for_store();
        if idle && let Some(stop) = self.ticking.take() {
            stop.store(true, Ordering::SeqCst);
        }
    }
    /// Starts a shell off the actor's thread, which then gets `TerminalStarted`.
    pub(crate) fn start(&mut self, id: &str, size: TerminalSize, starting: Starting) {
        self.starting.insert(id.into(), starting);
        self.tick();
        let (shell, requests) = (self.options.shell.clone(), self.requests.clone());
        let terminal = id.to_owned();
        self.add_work(std::thread::spawn(move || {
            let shell = start_shell(&shell, size);
            let _ = requests.tell_first(ToActor::TerminalStarted { terminal, shell });
        }));
    }
    /// Ends a shell no session has.
    pub(crate) fn discard(&mut self, shell: ShellSession) {
        self.add_work(std::thread::spawn(move || {
            let _ = shell.hang_up();
        }));
    }
    pub(crate) fn run(&mut self, id: &str, shell: ShellSession) -> Session {
        let (requests, terminal) = (self.requests.clone(), id.to_owned());
        Session::run(id.into(), shell, move |exit_status| {
            let _ = requests.tell_first(ToActor::TerminalExited {
                terminal,
                exit_status,
            });
        })
    }
    pub(crate) fn add_work(&mut self, work: JoinHandle<()>) {
        self.work.retain(|work| !work.is_finished());
        self.work.push(work);
    }
    /// How many terminals the device and the host have, with those starting and those whose
    /// output is still going out.
    pub(crate) fn count(&self, device: &str) -> (usize, usize) {
        let open = self.open.values().map(|open| open.device.as_str());
        let starting = self.starting.values().map(|s| s.connection.device.as_str());
        let going_out = (self.going_out.iter())
            .filter(|(_, session)| session.has_output_left())
            .map(|(device, _)| device.as_str());
        open.chain(starting)
            .chain(going_out)
            .fold((0, 0), |(of_device, all), owner| {
                (of_device + usize::from(owner == device), all + 1)
            })
    }
    pub(crate) fn of_device(&mut self, id: &str, device: &str) -> Result<&mut Open> {
        (self.open.get_mut(id))
            .filter(|open| open.device == device)
            .context(GONE)
    }

    /// A new resume token, from a signature made at `signed_at`.
    pub(crate) fn new_token(
        &mut self,
        id: &str,
        device: &str,
        signed_at: Duration,
    ) -> Result<Vec<u8>> {
        let bytes = crate::remote::random_bytes(workspace_core::face_id::NONCE_BYTES)?;
        let token = Token {
            device: device.into(),
            bytes: bytes.clone(),
            until: signed_at + TOKEN_LIFE,
        };
        self.tokens.insert(id.into(), token);
        Ok(bytes)
    }
    pub(crate) fn token_holds(&self, id: &str, device: &str, given: &[u8], now: Duration) -> bool {
        (self.tokens.get(id)).is_some_and(|token| {
            token.device == device && now < token.until && same_bytes(given, &token.bytes)
        })
    }
    pub(crate) fn forget_tokens(&mut self, device: &str) {
        self.tokens.retain(|_, token| token.device != device);
    }
    /// Forgets the tokens and endings that are past their time.
    pub(crate) fn expire(&mut self, now: Duration) {
        self.tokens.retain(|_, token| now < token.until);
        self.endings.retain(|_, ending| now < ending.until);
        self.going_out.retain(|(_, session)| session.is_going_out());
    }
    /// The connections that had their time to pass on what they hold, and hold it still.
    pub(crate) fn still_holding(&self) -> Vec<u64> {
        let now = Instant::now();
        let open = self.open.values().map(|open| &open.session);
        open.chain(self.going_out.iter().map(|(_, session)| session))
            .flat_map(|session| session.still_holding(now))
            .collect()
    }
    /// Keeps a session that ended, so that a revoke still reaches what it is sending.
    pub(crate) fn let_go_out(&mut self, device: String, session: Session) {
        self.going_out.push((device, session));
    }
    /// Sends no more output to the connections `which` picks, which lost their access: one that
    /// holds some of it, of a session taken over or ended too, has a moment to pass it on.
    pub(crate) fn drop_output(&mut self, which: impl Fn(&DeviceConnection) -> bool) {
        let until = Instant::now() + LAST_WORDS;
        let open = self.open.values_mut().map(|open| &mut open.session);
        for session in open.chain(self.going_out.iter_mut().map(|(_, session)| session)) {
            session.drop_output(until, &which);
        }
    }

    /// Waits for the shells being ended, once every device told of it has been.
    pub(crate) fn finish(&mut self, ended: Vec<LastWords>) {
        let deadline = Instant::now() + LAST_WORDS;
        while ended.iter().any(LastWords::waiting) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        for work in self.work.drain(..) {
            let _ = work.join();
        }
    }
}

/// What a connection has still to be sent of a terminal that ended.
pub(crate) struct LastWords {
    pub(crate) connection: Arc<DeviceConnection>,
    pub(crate) senders: Vec<async_channel::Receiver<()>>,
}
impl LastWords {
    pub(crate) fn waiting(&self) -> bool {
        !self.connection.is_closed()
            && (self.senders.iter().any(|done| !done.is_closed())
                || self.connection.outbox.is_waiting())
    }
}

/// The answer to a terminal that does not exist, or is another device's.
pub(crate) const GONE: &str = "That terminal has ended";

fn start_shell(shell: &Shell, size: TerminalSize) -> Result<ShellSession> {
    let shell = shell()?;
    let home = (shell.environment.iter())
        .find(|(name, _)| name == OsStr::new("HOME"))
        .map(|(_, home)| PathBuf::from(home))
        .context("The shell has no home folder")?;
    shell.start(&home, size)
}
