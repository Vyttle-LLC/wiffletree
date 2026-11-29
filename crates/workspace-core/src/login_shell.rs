//! The user's login shell in a pseudo-terminal. The shell gets nothing of this process: its
//! environment is built from nothing, and the terminal is the only descriptor it holds.
use crate::OwnDescriptors;
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    ffi::{CStr, OsStr, OsString, c_char, c_int},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, RawFd},
        unix::{
            ffi::OsStrExt, fs::OpenOptionsExt, net::UnixStream, process::CommandExt,
            process::ExitStatusExt,
        },
    },
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    sync::{
        PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// How long a session may take to end after SIGHUP before it is killed.
const HANG_UP_GRACE: Duration = Duration::from_secs(5);
/// How long killed processes may take to go. Ones this user may not signal, such as those under
/// `sudo`, can stay.
const KILL_WAIT: Duration = Duration::from_secs(1);
const EREDRIVEOPEN: c_int = -6;
/// Far more than the few it takes.
const OPEN_RETRIES: usize = 100;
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
        Ok(Self::of_account(
            text(user.pw_shell),
            text(user.pw_dir),
            text(user.pw_name),
        ))
    }

    fn of_account(shell: &OsStr, home: &OsStr, user: &OsStr) -> Self {
        // passwd(5): an empty field means this shell.
        let shell = if shell.is_empty() {
            OsStr::new("/bin/sh")
        } else {
            shell
        };
        Self::new(shell, home, user)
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
        let (wake, woken) = UnixStream::pair().context("opening the wake sockets")?;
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
            master: RwLock::new(Some(master)),
            cut: AtomicBool::new(false),
            wake,
            woken,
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
    // SAFETY: all are async-signal-safe, and `sigemptyset` fills the set `sigprocmask` reads.
    unsafe {
        // So does a blocked one, and every thread of a dispatch queue blocks most of them.
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut none);
        check(libc::sigprocmask(
            libc::SIG_SETMASK,
            &raw const none,
            std::ptr::null_mut(),
        ))?;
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
    let open_once = |path: &Path, flags| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY | flags)
            .open(path)
    };
    // macOS fails an open that races another terminal's closing with its internal EREDRIVEOPEN,
    // and the next one succeeds.
    let open = |path: &Path, flags| {
        for _ in 0..OPEN_RETRIES {
            match open_once(path, flags) {
                Err(error) if error.raw_os_error() == Some(EREDRIVEOPEN) => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                opened => return opened,
            }
        }
        open_once(path, flags)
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
/// Every session is ended with `hang_up`, also one whose shell has exited. Dropping it does the
/// same without the grace period.
///
/// Two kinds of process can outlive a session, and nothing looks for them: ones of another user,
/// as under `sudo`, and ones that left the session with `setsid`, as daemons and tmux do. They
/// keep running, but `hang_up` has closed the terminal, so they can use it no more.
#[derive(Debug)]
pub struct ShellSession {
    /// Whoever uses the master holds the read lock while they do, so its descriptor is never
    /// closed, and its number given out again, under them. `close_master` closes it.
    master: RwLock<Option<File>>,
    /// Set before `master` is closed, so what starts meanwhile already fails.
    cut: AtomicBool,
    /// Shut down to wake whoever polls `woken` beside the master. A copy that a child inherited
    /// cannot hold that up, as it could if this were closed instead.
    wake: UnixStream,
    woken: UnixStream,
    leader: libc::pid_t,
    /// The exit status, once the shell has been reaped. Until then the shell, running or not,
    /// keeps its process id, its group's and its session's from being given out again. So
    /// whoever waits for or signals them holds the read lock.
    reaped: RwLock<Option<ExitStatus>>,
}

impl ShellSession {
    pub fn resize(&self, size: TerminalSize) -> io::Result<()> {
        self.with_master(|master| size.apply(master))
    }

    /// Writes what the terminal takes at once, for a caller that decides under a lock of its own
    /// whether to write at all. Fails with `WouldBlock` when it takes none: see `await_room`.
    pub fn write_now(&self, bytes: &[u8]) -> io::Result<usize> {
        self.with_master(|mut master| master.write(bytes))
    }

    /// Waits until the terminal takes more. Cutting the session ends the wait, with an error.
    pub fn await_room(&self) -> io::Result<()> {
        self.with_master(|master| {
            // Linux refuses a write to a full terminal as full even once it is closed.
            match self.await_master(master, libc::POLLOUT)? & libc::POLLHUP {
                0 => Ok(()),
                _ => Err(io::Error::from_raw_os_error(libc::EIO)),
            }
        })
    }

    /// The shell's process, or that of whatever replaced it with `exec`.
    pub fn leader(&self) -> libc::pid_t {
        self.leader
    }

    /// The process group the terminal's input goes to, when it is a program's and not the shell's.
    pub fn foreground_program(&self) -> io::Result<Option<libc::pid_t>> {
        self.with_master(|master| {
            // SAFETY: it only asks about an open descriptor.
            let group = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
            check(group)?;
            Ok((group > 0 && group != self.leader).then_some(group))
        })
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

    /// Ends the session and reaps the shell. First it closes the terminal: from its start, reads
    /// return 0, writes and resizes fail, and those already blocked return. Then it sends SIGHUP
    /// to the session's process groups and, after 5 seconds, SIGKILL to what is left, and blocks
    /// until then. Fails, with the terminal closed all the same, if the shell itself outlasts
    /// SIGKILL, such as one replaced by `exec sudo`.
    pub fn hang_up(&self) -> io::Result<ExitStatus> {
        self.end(HANG_UP_GRACE, libc::SIGKILL)
    }

    fn end(&self, grace: Duration, kill: c_int) -> io::Result<ExitStatus> {
        self.close_master();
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
                self.signal(kill);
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

    fn close_master(&self) {
        self.cut.store(true, Ordering::SeqCst);
        // It fails only when it was shut down before.
        let _ = self.wake.shutdown(Shutdown::Both);
        let mut master = self.master.write().unwrap_or_else(PoisonError::into_inner);
        *master = None;
    }

    /// Runs `with` on the master, which stays open meanwhile. Fails once the session is cut.
    fn with_master<T>(&self, with: impl FnOnce(&File) -> io::Result<T>) -> io::Result<T> {
        let master = self.master.read().unwrap_or_else(PoisonError::into_inner);
        match &*master {
            // Looked at under the lock: one that waited here for `close_master` sees it too.
            Some(master) if !self.cut.load(Ordering::SeqCst) => with(master),
            _ => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    /// Waits until the master is ready for one of the events, and returns what it is ready for.
    /// `close_master` also ends the wait.
    fn await_master(&self, master: &File, events: libc::c_short) -> io::Result<libc::c_short> {
        let poll = |descriptor: RawFd, events| libc::pollfd {
            fd: descriptor,
            events,
            revents: 0,
        };
        let mut ready = [
            poll(master.as_raw_fd(), events),
            poll(self.woken.as_raw_fd(), libc::POLLIN),
        ];
        // SAFETY: it polls the two pollfds.
        check(unsafe { libc::poll(ready.as_mut_ptr(), 2, -1) })?;
        if ready[1].revents != 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(ready[0].revents)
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
    /// Returns 0 once the session is cut or nothing holds the terminal open.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.with_master(|mut master| {
            loop {
                match master.read(buffer) {
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        self.await_master(master, libc::POLLIN)?;
                    }
                    read => return read,
                }
            }
        });
        match read {
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(0),
            // How Linux says that nothing holds it open. macOS says 0.
            Err(error) if error.raw_os_error() == Some(libc::EIO) => Ok(0),
            read => read,
        }
    }
}

impl Write for &ShellSession {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.with_master(|mut master| {
            loop {
                match master.write(bytes) {
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        // Linux refuses a write to a full terminal this way even once it is
                        // closed.
                        if self.await_master(master, libc::POLLOUT)? & libc::POLLHUP != 0 {
                            return Err(io::Error::from_raw_os_error(libc::EIO));
                        }
                    }
                    written => return written,
                }
            }
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for ShellSession {
    fn drop(&mut self) {
        let _ = self.end(Duration::ZERO, libc::SIGKILL);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A session of dash running the script as its startup file.
    fn start(home: &Path, script: &str) -> ShellSession {
        std::fs::write(home.join(".profile"), script).unwrap();
        let size = TerminalSize {
            rows: 24,
            columns: 80,
        };
        LoginShell::new("/bin/dash", home, "tester")
            .start(home, size)
            .unwrap()
    }

    fn await_file(path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !path.exists() {
            assert!(Instant::now() < deadline, "{} is missing", path.display());
            std::thread::sleep(POLL);
        }
    }

    #[test]
    fn an_account_with_no_shell_uses_sh() {
        for (account, expected) in [("", "/bin/sh"), ("/bin/zsh", "/bin/zsh")] {
            let shell = LoginShell::of_account(account.as_ref(), "/".as_ref(), "tester".as_ref());
            assert_eq!(shell.program, Path::new(expected));
            let variable = ("SHELL".into(), expected.into());
            assert!(shell.environment.contains(&variable));
        }
    }

    #[test]
    fn a_session_whose_shell_outlasts_the_kill_is_cut_all_the_same() {
        let home = tempfile::tempdir().unwrap();
        // Its terminal closing is all that ends the shell's read. With job control it would exit
        // itself on losing the terminal.
        let script = "set +m; trap '' HUP; : >ready; while read line; do :; done; : >ended
            left=60; while [ $left -gt 0 ]; do left=$((left - 1)); sleep 1; done";
        let session = start(home.path(), script);
        await_file(&home.path().join("ready"));
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| session.wait().unwrap());
            // Signal 0 kills nothing.
            session.end(Duration::ZERO, 0).unwrap_err();
            assert!(session.master.read().unwrap().is_none());
            await_file(&home.path().join("ended"));
            assert_eq!((&mut &session).read(&mut [0; 8]).unwrap(), 0);
            (&mut &session).write(b"x").unwrap_err();
            let size = TerminalSize {
                rows: 1,
                columns: 1,
            };
            session.resize(size).unwrap_err();
            assert!(!waiter.is_finished());
            // Trying again ends it.
            let status = session.end(Duration::ZERO, libc::SIGKILL).unwrap();
            assert_eq!(waiter.join().unwrap(), status);
        });
    }

    #[test]
    fn the_cut_alone_refuses_what_starts_before_the_master_is_closed() {
        let home = tempfile::tempdir().unwrap();
        let session = start(home.path(), ": >ready; read line");
        await_file(&home.path().join("ready"));
        session.cut.store(true, Ordering::SeqCst);
        assert!(session.master.read().unwrap().is_some());
        (&mut &session).write(b"late\n").unwrap_err();
        assert_eq!((&mut &session).read(&mut [0; 8]).unwrap(), 0);
    }

    #[test]
    fn nothing_starts_on_the_terminal_once_a_hang_up_has_begun() {
        let home = tempfile::tempdir().unwrap();
        let script = ": >ready; while read line; do echo $line >>taken; done";
        let session = start(home.path(), script);
        await_file(&home.path().join("ready"));
        std::thread::scope(|scope| {
            // Someone in the middle of using the master keeps it open a little longer.
            let busy = session.master.read().unwrap();
            let hang_up = scope.spawn(|| session.hang_up().unwrap());
            while !session.cut.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            let write = scope.spawn(|| (&mut &session).write(b"late\n"));
            let read = scope.spawn(|| (&mut &session).read(&mut [0; 8]));
            std::thread::sleep(Duration::from_millis(100));
            assert!(!hang_up.is_finished());
            drop(busy);
            write.join().unwrap().unwrap_err();
            assert_eq!(read.join().unwrap().unwrap(), 0);
            hang_up.join().unwrap();
        });
        assert!(!home.path().join("taken").exists());
    }
}
