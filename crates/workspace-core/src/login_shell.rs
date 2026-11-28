//! The user's login shell in a pseudo-terminal. The shell gets nothing of this process: its
//! environment is built from nothing, and the terminal is the only descriptor it holds.
use crate::OwnDescriptors;
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    ffi::{CStr, OsStr, OsString, c_char, c_int},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt, process::CommandExt, process::ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    sync::{PoisonError, RwLock},
    time::{Duration, Instant},
};

/// How long a session may take to end after SIGHUP before it is killed.
const HANG_UP_GRACE: Duration = Duration::from_secs(5);
/// How long killed processes may take to go. Ones this user may not signal, such as those under
/// `sudo`, can stay.
const KILL_WAIT: Duration = Duration::from_secs(1);
const POLL: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSize {
    pub rows: u16,
    pub columns: u16,
}

impl TerminalSize {
    fn apply(self, terminal: &File) -> io::Result<()> {
        let size = libc::winsize {
            ws_row: self.rows,
            ws_col: self.columns,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: TIOCSWINSZ reads one winsize.
        check(unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &raw const size) })
    }
}

/// A shell to start and all the environment it is started with.
#[derive(Clone, Debug)]
pub struct LoginShell {
    pub program: PathBuf,
    pub environment: Vec<(OsString, OsString)>,
}

impl LoginShell {
    /// The login shell of the user this process runs as.
    pub fn of_current_user() -> Result<Self> {
        let mut buffer = vec![0; 16 * 1024];
        // SAFETY: an all-zero passwd is a valid value for `getpwuid_r` to fill.
        let mut user: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found = std::ptr::null_mut();
        // SAFETY: each pointer is valid for the call, and the length is the buffer's.
        let error = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                &raw mut user,
                buffer.as_mut_ptr(),
                buffer.len(),
                &raw mut found,
            )
        };
        ensure!(
            error == 0,
            "reading the user's account: {}",
            io::Error::from_raw_os_error(error)
        );
        ensure!(!found.is_null(), "the user has no account entry");
        // SAFETY: a found entry's fields are C strings in `buffer`, which outlives the copies.
        let text =
            |field: *const c_char| unsafe { OsStr::from_bytes(CStr::from_ptr(field).to_bytes()) };
        Ok(Self::new(
            text(user.pw_shell),
            text(user.pw_dir),
            text(user.pw_name),
        ))
    }

    /// A shell with the environment a login gives it. The shell's own startup files add the rest.
    pub fn new(
        program: impl Into<PathBuf>,
        home: impl AsRef<OsStr>,
        user: impl AsRef<OsStr>,
    ) -> Self {
        let program = program.into();
        let (home, user) = (home.as_ref(), user.as_ref());
        let environment = [
            ("HOME", home),
            ("USER", user),
            ("LOGNAME", user),
            ("SHELL", program.as_os_str()),
            ("PATH", OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin")),
            ("LANG", OsStr::new("en_US.UTF-8")),
            ("TERM", OsStr::new("xterm-256color")),
            ("COLORTERM", OsStr::new("truecolor")),
            ("TERM_PROGRAM", OsStr::new("Wiffletree")),
        ]
        .map(|(name, value)| (name.into(), value.into()))
        .into();
        Self {
            program,
            environment,
        }
    }

    /// Starts the shell in `directory`, as the leader of a new session on a new terminal.
    pub fn start(&self, directory: &Path, size: TerminalSize) -> Result<ShellSession> {
        let (master, slave) = open_terminal(size).context("opening a terminal")?;
        let mut name = OsString::from("-");
        name.push(self.program.file_name().context("the shell has no name")?);
        let mut command = Command::new(&self.program);
        command
            .arg0(name)
            .current_dir(directory)
            .env_clear()
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave)
            .own_descriptors_only();
        // SAFETY: `lead_session` is async-signal-safe.
        unsafe { command.pre_exec(lead_session) };
        let child = command.spawn().with_context(|| {
            let (shell, directory) = (self.program.display(), directory.display());
            format!("starting {shell} in {directory}")
        })?;
        Ok(ShellSession {
            master,
            leader: child.id() as libc::pid_t,
            reaped: RwLock::new(None),
        })
    }
}

/// Makes the forked child a session leader with standard input as its controlling terminal.
/// Like everything between fork and exec, it only makes system calls: see `own_descriptors_only`.
fn lead_session() -> io::Result<()> {
    // An ignored signal stays ignored through exec, and the host may have been started with some.
    for signal in 1..32 {
        // SAFETY: async-signal-safe. SIGKILL and SIGSTOP refuse, which changes nothing.
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
    // SAFETY: both are single system calls.
    unsafe {
        check(libc::setsid())?;
        check(libc::ioctl(0, libc::TIOCSCTTY as _, 0))
    }
}

/// The two ends of a new terminal, close-on-exec from the start: no child that another thread
/// starts meanwhile can hold them. `openpty` cannot promise that. The master does not block.
fn open_terminal(size: TerminalSize) -> io::Result<(File, File)> {
    unsafe extern "C" {
        fn ptsname_r(terminal: c_int, name: *mut c_char, length: usize) -> c_int;
    }
    let open = |path: &Path, flags| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY | flags)
            .open(path)
    };
    let master = open(Path::new("/dev/ptmx"), libc::O_NONBLOCK)?;
    let mut name: [c_char; 128] = [0; 128];
    // SAFETY: the descriptor is open and the length is the buffer's.
    unsafe {
        check(libc::grantpt(master.as_raw_fd()))?;
        check(libc::unlockpt(master.as_raw_fd()))?;
        let error = ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len());
        if error != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    // SAFETY: `ptsname_r` ended the name with a NUL.
    let name = unsafe { CStr::from_ptr(name.as_ptr()) };
    let slave = open(Path::new(OsStr::from_bytes(name.to_bytes())), 0)?;
    erase_whole_characters(slave.as_raw_fd())?;
    size.apply(&slave)?;
    Ok((master, slave))
}

/// Tells the line editor input is UTF-8, so an erase removes a whole character.
fn erase_whole_characters(terminal: RawFd) -> io::Result<()> {
    // SAFETY: `tcgetattr` fills the termios that `tcsetattr` reads.
    unsafe {
        let mut settings: libc::termios = std::mem::zeroed();
        check(libc::tcgetattr(terminal, &raw mut settings))?;
        settings.c_iflag |= libc::IUTF8;
        check(libc::tcsetattr(
            terminal,
            libc::TCSANOW,
            &raw const settings,
        ))
    }
}

/// A started shell and its terminal. Share it by reference or `Arc` between a thread that reads,
/// one that writes and one that waits: reading and writing block, and go through `&ShellSession`.
///
/// Every session is ended with `hang_up`, also one whose shell has exited. Dropping it kills
/// what is left without the grace period.
#[derive(Debug)]
pub struct ShellSession {
    master: File,
    leader: libc::pid_t,
    /// The exit status, once the shell has been reaped. Until then the shell, running or not,
    /// keeps its process id, its group's and its session's from being given out again. So
    /// whoever waits for or signals them holds the read lock.
    reaped: RwLock<Option<ExitStatus>>,
}

impl ShellSession {
    pub fn resize(&self, size: TerminalSize) -> io::Result<()> {
        size.apply(&self.master)
    }

    /// Waits for the shell to exit. Other processes of its session may still run. On macOS a
    /// shell does not finish exiting until its output has been read, so keep reading meanwhile.
    pub fn wait(&self) -> io::Result<ExitStatus> {
        let reaped = self.reaped.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(status) = *reaped {
            return Ok(status);
        }
        loop {
            match self.exit_status(0) {
                Ok(Some(status)) => return Ok(status),
                Ok(None) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }

    /// Ends the session and reaps the shell: SIGHUP to its process groups, and SIGKILL after
    /// 5 seconds to what is left. Blocks until then. Reading ends when the session has. Fails if
    /// the shell itself outlasts SIGKILL, such as one replaced by `exec sudo`.
    pub fn hang_up(&self) -> io::Result<ExitStatus> {
        self.end(HANG_UP_GRACE)
    }

    fn end(&self, grace: Duration) -> io::Result<ExitStatus> {
        let status = {
            let reaped = self.reaped.read().unwrap_or_else(PoisonError::into_inner);
            if let Some(status) = *reaped {
                return Ok(status);
            }
            self.signal(libc::SIGHUP);
            // A stopped process acts on SIGHUP only once continued.
            self.signal(libc::SIGCONT);
            let deadline = Instant::now() + grace;
            while !self.ended() && Instant::now() < deadline {
                std::thread::sleep(POLL);
            }
            let deadline = Instant::now() + KILL_WAIT;
            while !self.ended() && Instant::now() < deadline {
                self.signal(libc::SIGKILL);
                // A killed leader still waits for its terminal's output to be read.
                // SAFETY: the descriptor is open.
                unsafe { libc::tcflush(self.master.as_raw_fd(), libc::TCIOFLUSH) };
                std::thread::sleep(POLL);
            }
            self.exit_status(libc::WNOHANG)?
                .ok_or_else(|| io::Error::other("the shell still runs after SIGKILL"))?
        };
        // The shell has exited, so every `wait` is about to let go of its read lock.
        let mut reaped = self.reaped.write().unwrap_or_else(PoisonError::into_inner);
        if reaped.is_none() {
            // SAFETY: a null status pointer is allowed.
            check(unsafe { libc::waitpid(self.leader, std::ptr::null_mut(), 0) })?;
            *reaped = Some(status);
        }
        Ok(status)
    }

    /// The shell's exit status once it has exited, leaving it to be reaped.
    fn exit_status(&self, options: c_int) -> io::Result<Option<ExitStatus>> {
        // SAFETY: `waitid` fills a zeroed siginfo, whose fields are valid to read either way.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = options | libc::WEXITED | libc::WNOWAIT;
            let leader = self.leader as libc::id_t;
            check(libc::waitid(libc::P_PID, leader, &raw mut info, options))?;
            if info.si_pid() == 0 {
                return Ok(None);
            }
            let status = info.si_status();
            Ok(Some(ExitStatus::from_raw(match info.si_code {
                libc::CLD_EXITED => (status & 0xff) << 8,
                libc::CLD_DUMPED => status | 0x80,
                _ => status,
            })))
        }
    }

    /// Waits until the terminal is ready for one of the events, and returns what it is ready for.
    fn await_master(&self, events: libc::c_short) -> io::Result<libc::c_short> {
        let mut master = libc::pollfd {
            fd: self.master.as_raw_fd(),
            events,
            revents: 0,
        };
        // SAFETY: it polls the one pollfd.
        check(unsafe { libc::poll(&raw mut master, 1, -1) })?;
        Ok(master.revents)
    }

    fn ended(&self) -> bool {
        matches!(self.exit_status(libc::WNOHANG), Ok(Some(_)))
            && groups_besides_leader(self.leader).is_empty()
    }

    fn signal(&self, signal: c_int) {
        let mut groups = groups_besides_leader(self.leader);
        groups.insert(self.leader);
        for group in groups {
            // SAFETY: it only sends a signal. A group that has just emptied refuses it.
            unsafe { libc::killpg(group, signal) };
        }
    }
}

impl Read for &ShellSession {
    /// Returns 0 once nothing holds the terminal open.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            match (&self.master).read(buffer) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    self.await_master(libc::POLLIN)?;
                }
                // How Linux says what macOS says with 0.
                Err(error) if error.raw_os_error() == Some(libc::EIO) => return Ok(0),
                read => return read,
            }
        }
    }
}

impl Write for &ShellSession {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        loop {
            match (&self.master).write(bytes) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    // Linux refuses a write to a full terminal this way even once it is closed.
                    if self.await_master(libc::POLLOUT)? & libc::POLLHUP != 0 {
                        return Err(io::Error::from_raw_os_error(libc::EIO));
                    }
                }
                written => return written,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for ShellSession {
    fn drop(&mut self) {
        let _ = self.end(Duration::ZERO);
    }
}

/// The process groups with a live process of the session in them, its leader aside.
#[cfg(target_os = "macos")]
fn groups_besides_leader(leader: libc::pid_t) -> HashSet<libc::pid_t> {
    // SAFETY: a null buffer asks for the number of processes; then the size is the buffer's.
    let pids = unsafe {
        let room = libc::proc_listallpids(std::ptr::null_mut(), 0).max(0) as usize + 64;
        let mut pids: Vec<libc::pid_t> = vec![0; room];
        let size = size_of_val(pids.as_slice()) as c_int;
        let listed = libc::proc_listallpids(pids.as_mut_ptr().cast(), size).max(0);
        pids.truncate(listed as usize);
        pids
    };
    pids.into_iter()
        // Process 0 would mean this one. Neither call finds a zombie.
        .filter(|pid| *pid > 0 && *pid != leader)
        // SAFETY: both only look a process up.
        .filter(|pid| unsafe { libc::getsid(*pid) } == leader)
        .map(|pid| unsafe { libc::getpgid(pid) })
        .filter(|group| *group > 1)
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn groups_besides_leader(leader: libc::pid_t) -> HashSet<libc::pid_t> {
    let Ok(processes) = std::fs::read_dir("/proc") else {
        return HashSet::new();
    };
    processes
        .flatten()
        .filter(|process| process.file_name() != *leader.to_string())
        .filter_map(|process| std::fs::read_to_string(process.path().join("stat")).ok())
        .filter_map(|stat| {
            // After the command name in parentheses: state, parent, group, session.
            let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
            let state = fields.next()?;
            let group: libc::pid_t = fields.nth(1)?.parse().ok()?;
            let session: libc::pid_t = fields.next()?.parse().ok()?;
            (state != "Z" && session == leader).then_some(group)
        })
        .collect()
}

/// The result of a system call that answers -1 on failure.
fn check(result: c_int) -> io::Result<()> {
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
