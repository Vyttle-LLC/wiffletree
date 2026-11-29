//! Shells started in a terminal, always in a home and with a shell of the test's own.
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::Path,
    process::Command,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use workspace_core::login_shell::{LoginShell, ShellSession, TerminalSize};

const SIZE: TerminalSize = TerminalSize {
    rows: 24,
    columns: 80,
};
const READY: &str = "ready\n";

/// Starts an executable script as the shell. Every script ends by itself within a minute or so,
/// for a test that is killed before it can end the session. It runs in dash, because macOS's sh
/// makes a terminal its controlling terminal by itself.
fn start_script(home: &TempDir, body: &str) -> ShellSession {
    start_file(home, &format!("#!/bin/dash\n{body}\n"))
}

fn start_file(home: &TempDir, contents: &str) -> ShellSession {
    let shell = home.path().join("shell");
    std::fs::write(&shell, contents).unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    let shell = LoginShell::new(shell, home.path(), "tester");
    loop {
        match shell.start(home.path(), SIZE) {
            // Linux runs no file that is open for writing. A child that another test is starting
            // can hold the script open until it execs.
            Err(error) if busy(&error) => std::thread::sleep(Duration::from_millis(10)),
            started => return started.unwrap(),
        }
    }
}

fn busy(error: &anyhow::Error) -> bool {
    let cause = error.root_cause().downcast_ref::<std::io::Error>();
    cause.is_some_and(|error| error.kind() == std::io::ErrorKind::ExecutableFileBusy)
}

fn home() -> TempDir {
    tempfile::tempdir().unwrap()
}

/// Reads until the output contains `text`, and returns it without carriage returns.
fn read_until(session: &ShellSession, text: &str) -> String {
    read_until_all(session, &[text])
}

/// Reads until the output contains each of the texts, in any order.
fn read_until_all(session: &ShellSession, texts: &[&str]) -> String {
    let mut output = String::new();
    let mut buffer = [0; 4096];
    while !texts.iter().all(|text| output.contains(text)) {
        let read = (&mut &*session).read(&mut buffer).unwrap();
        assert!(read > 0, "the terminal closed before {texts:?}: {output:?}");
        output += &String::from_utf8_lossy(&buffer[..read]).replace('\r', "");
    }
    output
}

/// Not for output that matters: macOS can drop the last of it when a shell exits.
fn read_to_end(session: &ShellSession) -> String {
    let mut output = String::new();
    (&mut &*session).read_to_string(&mut output).unwrap();
    output.replace('\r', "")
}

/// The number after `name=` in the output.
fn number(output: &str, name: &str) -> i32 {
    let (_, after) = output.split_once(&format!("{name}=")).unwrap();
    after.lines().next().unwrap().parse().unwrap()
}

/// Whether the process exists, as a zombie too.
fn exists(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

fn assert_gone(pid: i32) {
    // An orphan's zombie goes once init has reaped it.
    let deadline = Instant::now() + Duration::from_secs(5);
    while exists(pid) {
        assert!(Instant::now() < deadline, "process {pid} is still there");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether the process is no child of this one any more, not even a zombie.
fn assert_reaped(pid: i32) {
    let waited = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
    assert_eq!(waited, -1);
    assert_gone(pid);
}

#[test]
fn only_the_listed_variables_reach_the_shell() {
    const SECRET: &str = "WIFFLETREE_TEST_SECRET";
    const CHECKED: &str = "checked with the secret set";
    // The test runs again in a process that has a secret in its environment from its start.
    if std::env::var_os(SECRET).is_none() {
        let again = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "only_the_listed_variables_reach_the_shell"])
            .arg("--nocapture")
            .env(SECRET, "hunter2")
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&again.stdout);
        // A run that matched no test succeeds too.
        let checked = output.contains(CHECKED);
        assert!(again.status.success() && checked, "{output}");
        return;
    }
    let home = home();
    let session = start_script(&home, "/usr/bin/env; echo ready; exec sleep 60");
    let output = read_until(&session, READY);
    let output = output.strip_suffix(READY).unwrap();
    let mut variables: BTreeMap<_, _> = output
        .lines()
        .map(|line| line.split_once('=').unwrap())
        .collect();
    // What sh itself sets.
    for own in ["PWD", "OLDPWD", "SHLVL", "_"] {
        variables.remove(own);
    }
    let path = home.path().to_str().unwrap();
    let shell = format!("{path}/shell");
    assert_eq!(
        variables,
        BTreeMap::from([
            ("HOME", path),
            ("USER", "tester"),
            ("LOGNAME", "tester"),
            ("SHELL", &shell),
            ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
            ("LANG", "en_US.UTF-8"),
            ("TERM", "xterm-256color"),
            ("COLORTERM", "truecolor"),
            ("TERM_PROGRAM", "Wiffletree"),
        ])
    );
    println!("{CHECKED}");
}

#[test]
fn an_inheritable_descriptor_of_the_parent_is_not_open_in_the_shell() {
    let home = home();
    let inheritable = unsafe { libc::fcntl(0, libc::F_DUPFD, 200) };
    assert!(inheritable >= 200);
    let open = format!("[ -e /dev/fd/{inheritable} ] && echo open || echo closed");
    // Another child does inherit it, so the test can tell.
    let other = Command::new("/bin/sh")
        .args(["-c", &open])
        .output()
        .unwrap();
    assert_eq!(other.stdout, b"open\n");

    let session = start_script(&home, &format!("{open}; echo ready; exec sleep 60"));
    let output = read_until(&session, READY);
    unsafe { libc::close(inheritable) };
    assert_eq!(output, "closed\nready\n");
}

#[test]
fn the_shell_is_a_login_shell_with_the_terminal_as_its_controlling_terminal() {
    let home = home();
    // Only a login shell reads this file.
    std::fs::write(home.path().join(".profile"), "PS1=; echo profile=$0\n").unwrap();
    let directory = home.path().join("work");
    std::fs::create_dir(&directory).unwrap();
    let session = LoginShell::new("/bin/sh", home.path(), "tester")
        .start(&directory, SIZE)
        .unwrap();
    // A redirect from /dev/tty fails without a controlling terminal. The quotes keep the echoed
    // input from looking like the output.
    (&mut &session)
        .write_all(
            b"pwd; tty </dev/tty && echo do''ne; ps -o pid=,pgid=,tpgid= -p $$; echo en''d\n",
        )
        .unwrap();
    let output = read_until(&session, "end\n");
    assert!(output.contains("profile=-sh"), "{output}");
    assert!(output.contains("done\n"), "{output}");
    assert!(output.contains("/work\n"), "{output}");
    session.hang_up().unwrap();
}

#[test]
fn the_shell_leads_a_session_in_the_terminals_foreground() {
    let home = home();
    let session = start_script(&home, "echo pid=$$; : </dev/tty && echo ready; read line");
    let pid = number(&read_until(&session, READY), "pid");
    assert_eq!(unsafe { libc::getsid(pid) }, pid);
    assert_eq!(unsafe { libc::getpgid(pid) }, pid);
    // ^C from the terminal reaches its foreground group.
    (&mut &session).write_all(b"\x03").unwrap();
    read_to_end(&session);
    assert_eq!(session.wait().unwrap().signal(), Some(libc::SIGINT));
    session.hang_up().unwrap();
}

#[test]
fn a_signal_blocked_where_the_shell_is_started_is_not_blocked_in_it() {
    let home = home();
    // Perl, because many shells clear what they inherit.
    let script = r#"#!/usr/bin/perl
use POSIX;
my $mask = POSIX::SigSet->new;
sigprocmask(SIG_BLOCK, POSIX::SigSet->new, $mask);
print "blocked: ", join(" ", grep { $mask->ismember($_) } 1 .. 31), "\n";
$| = 1;
print "ready\n";
sleep 60;
"#;
    let session = std::thread::scope(|scope| {
        let start = scope.spawn(|| {
            unsafe {
                let mut all: libc::sigset_t = std::mem::zeroed();
                libc::sigfillset(&raw mut all);
                libc::pthread_sigmask(libc::SIG_BLOCK, &raw const all, std::ptr::null_mut());
            }
            start_file(&home, script)
        });
        start.join().unwrap()
    });
    // Perl may first warn that the machine lacks the locale.
    let output = read_until(&session, READY);
    assert!(output.ends_with("blocked: \nready\n"), "{output}");
}

#[test]
fn a_resize_reaches_the_shell() {
    let home = home();
    let script = "trap 'stty size; exit' WINCH; stty size; echo ready
left=60; while [ $left -gt 0 ]; do left=$((left - 1)); sleep 1; done";
    let session = start_script(&home, script);
    assert_eq!(read_until(&session, READY), "24 80\nready\n");
    session
        .resize(TerminalSize {
            rows: 50,
            columns: 132,
        })
        .unwrap();
    read_until(&session, "50 132\n");
    session.hang_up().unwrap();
}

#[test]
fn the_exit_status_is_reported_before_and_after_the_shell_is_reaped() {
    let home = home();
    let session = start_script(&home, "exit 7");
    assert_eq!(session.wait().unwrap().code(), Some(7));
    assert_eq!(session.hang_up().unwrap().code(), Some(7));
    assert_eq!(session.wait().unwrap().code(), Some(7));

    let session = start_script(&home, "kill -TERM $$");
    assert_eq!(session.wait().unwrap().signal(), Some(libc::SIGTERM));
}

#[test]
fn a_shell_that_obeys_sighup_ends_at_once_and_lets_go_of_who_waits_and_reads() {
    let home = home();
    let session = start_script(&home, "echo pid=$$; echo ready; read line");
    let pid = number(&read_until(&session, READY), "pid");
    std::thread::scope(|scope| {
        let waiter = scope.spawn(|| session.wait().unwrap());
        let reader = scope.spawn(|| read_to_end(&session));
        let started = Instant::now();
        let status = session.hang_up().unwrap();
        assert!(started.elapsed() < Duration::from_secs(4));
        assert_eq!(status.signal(), Some(libc::SIGHUP));
        assert_eq!(waiter.join().unwrap(), status);
        reader.join().unwrap();
    });
    assert_reaped(pid);
}

#[test]
fn hang_up_ends_a_child_that_ignores_sighup_and_a_background_job() {
    let home = home();
    // The stopped job cannot end itself, so a child of its own does if this test is killed.
    // `set -m` gives each job a process group of its own. The last `sleep` replaces the
    // shell, which with job control would exit itself on losing the terminal.
    let script = r#"set -m
trap '' HUP
sh -c 'echo stubborn=$$; echo one; exec sleep 60' &
sh -c 'trap - HUP; echo job=$$; echo two; exec sleep 60' &
sh -c 'trap "" HUP; echo stopped=$$; echo three; (sleep 60; kill -KILL $$) &
    kill -STOP $$; exec sleep 60' &
echo pid=$$
echo ready
exec sleep 60"#;
    let session = start_script(&home, script);
    let output = read_until_all(&session, &["one\n", "two\n", "three\n", READY]);
    let [leader, stubborn, job, stopped] =
        ["pid", "stubborn", "job", "stopped"].map(|name| number(&output, name));
    assert_ne!(unsafe { libc::getpgid(stubborn) }, leader);
    let started = Instant::now();
    let status = session.hang_up().unwrap();
    assert!(started.elapsed() >= Duration::from_secs(5));
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    assert_reaped(leader);
    for pid in [stubborn, job, stopped] {
        assert_gone(pid);
    }
}

#[test]
fn hang_up_ends_what_an_exited_shell_left_behind() {
    let home = home();
    let script = "set -m; nohup sleep 60 >/dev/null 2>&1 & echo job=$!; echo ready";
    let session = start_script(&home, script);
    let job = number(&read_until(&session, READY), "job");
    assert!(session.wait().unwrap().success());
    assert!(exists(job));
    session.hang_up().unwrap();
    assert_gone(job);
}

#[test]
fn hang_up_ends_a_flood_nobody_reads_and_a_write_nobody_takes() {
    let home = home();
    let flood = start_script(&home, "echo pid=$$; echo ready; exec yes");
    let pid = number(&read_until(&flood, READY), "pid");
    flood.hang_up().unwrap();
    assert_reaped(pid);

    let deaf = start_script(&home, "stty raw -echo; echo ready; exec sleep 60");
    read_until(&deaf, READY);
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| (&mut &deaf).write_all(&vec![b'x'; 4 << 20]));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!writer.is_finished());
        deaf.hang_up().unwrap();
        writer.join().unwrap().unwrap_err();
    });
}

/// Runs in the shell as a child that leaves its session, ignores SIGHUP and keeps the terminal
/// open. Told to by a file, it reads the terminal to its end and records how that ended. It lives
/// a minute at most, for a test that is killed before it can clean up.
const SURVIVOR: &str = r#"use POSIX; alarm 60; setsid() > 0 or die; $SIG{HUP} = "IGNORE"; $| = 1;
print "survivor=$$\nready\n";
select(undef, undef, undef, 0.02) until -e "go";
my $got; 1 while $got = sysread(STDIN, my $bytes, 4096);
open(my $end, ">", "end.part"); print $end defined $got ? "eof" : "error"; close $end;
rename("end.part", "end"); sleep 60;"#;

/// Kills the process when dropped, so a failed test leaves none.
struct Survivor(i32);

impl Drop for Survivor {
    fn drop(&mut self) {
        unsafe { libc::kill(self.0, libc::SIGKILL) };
    }
}

#[test]
fn hang_up_cuts_the_terminal_at_once_whatever_survives() {
    let home = home();
    std::fs::write(home.path().join("survivor.pl"), SURVIVOR).unwrap();
    // The shell ignores SIGHUP too, so the cut must come before the grace period has passed.
    let script = "trap '' HUP; stty raw -echo; exec 3<&0
perl survivor.pl <&3 & exec sleep 60";
    let session = start_script(&home, script);
    let output = read_until(&session, READY);
    let survivor = Survivor(number(&output, "survivor"));
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            read_to_end(&session);
            Instant::now()
        });
        let writer = scope.spawn(|| {
            (&mut &session).write_all(&vec![b'x'; 4 << 20]).unwrap_err();
            Instant::now()
        });
        let waiter = scope.spawn(|| session.wait().unwrap());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!reader.is_finished() && !writer.is_finished());

        let began = Instant::now();
        let hang_ups = [(); 2].map(|()| scope.spawn(|| session.hang_up().unwrap()));
        let prompt = began + Duration::from_secs(2);
        assert!(reader.join().unwrap() < prompt);
        assert!(writer.join().unwrap() < prompt);
        let size = TerminalSize {
            rows: 1,
            columns: 1,
        };
        session.resize(size).unwrap_err();
        // The survivor finds the terminal closed while the shell still runs.
        std::fs::write(home.path().join("go"), "").unwrap();
        let end = home.path().join("end");
        while !end.exists() {
            assert!(Instant::now() < began + Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!waiter.is_finished());
        assert!(hang_ups.iter().all(|hang_up| !hang_up.is_finished()));

        let status = waiter.join().unwrap();
        for hang_up in hang_ups {
            assert_eq!(hang_up.join().unwrap(), status);
        }
    });
    assert!(exists(survivor.0));
    let pid = survivor.0;
    drop(survivor);
    assert_gone(pid);
}

#[test]
fn a_write_racing_hang_up_does_not_arrive_after_it() {
    let home = home();
    let script = "trap '' HUP; stty -echo; echo ready; while read line; do :; done; sleep 60";
    let session = start_script(&home, script);
    read_until(&session, READY);
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut last = Instant::now();
            while (&mut &session).write(b"line\n").is_ok() {
                last = Instant::now();
            }
            // Once one has failed, all do.
            for _ in 0..100 {
                (&mut &session).write(b"line\n").unwrap_err();
            }
            last
        });
        std::thread::sleep(Duration::from_millis(100));
        assert!(!writer.is_finished());
        let began = Instant::now();
        let hang_up = scope.spawn(|| session.hang_up().unwrap());
        let last = writer.join().unwrap();
        assert!(last < began + Duration::from_secs(1));
        assert!(!hang_up.is_finished());
    });
}

#[test]
fn hang_up_continues_a_stopped_shell_so_that_it_ends() {
    let home = home();
    let session = start_script(&home, "echo ready; kill -STOP $$");
    read_until(&session, READY);
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    let status = session.hang_up().unwrap();
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(status.signal(), Some(libc::SIGHUP));
}

#[test]
fn a_dropped_session_is_killed_at_once() {
    let home = home();
    let session = start_script(&home, "trap '' HUP; echo pid=$$; echo ready; sleep 60");
    let pid = number(&read_until(&session, READY), "pid");
    let started = Instant::now();
    drop(session);
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_reaped(pid);
}

#[test]
fn a_program_in_the_foreground_is_told_apart_from_the_shell() {
    let home = home();
    let script = "set -m; echo ready; read go; /bin/sh -c 'echo inner=$$; read stop'; echo back; \
         read end; sleep 60";
    let session = start_script(&home, script);
    read_until(&session, READY);
    assert_eq!(session.foreground_program().unwrap(), None);
    (&mut &session).write_all(b"go\n").unwrap();
    let inner = number(&read_until(&session, "inner="), "inner");
    assert_eq!(session.foreground_program().unwrap(), Some(inner));
    (&mut &session).write_all(b"stop\n").unwrap();
    read_until(&session, "back");
    assert_eq!(session.foreground_program().unwrap(), None);
    session.hang_up().unwrap();
    session.foreground_program().unwrap_err();
}

#[test]
fn a_shell_that_cannot_start_is_an_error() {
    let shell = LoginShell::new("/bin/sh", "/", "tester");
    assert!(shell.start(Path::new("/nonexistent"), SIZE).is_err());
    let shell = LoginShell::new("/nonexistent/sh", "/", "tester");
    assert!(shell.start(Path::new("/"), SIZE).is_err());
}

#[test]
fn the_current_users_shell_comes_from_the_account() {
    let shell = LoginShell::of_current_user().unwrap();
    assert!(shell.program.is_absolute());
    let home = shell.environment.iter().find(|(name, _)| name == "HOME");
    assert!(Path::new(&home.unwrap().1).is_absolute());
}
