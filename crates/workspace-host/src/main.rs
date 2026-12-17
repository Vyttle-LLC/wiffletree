use anyhow::{Context, Result, ensure};
use std::io::{self, BufRead, Read, Write};
use workspace_core::*;

fn main() -> Result<()> {
    workspace_host::build_gate::run_if_called();
    workspace_host::guard::run_if_called();
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("serve") {
        return serve(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("agent-mcp") {
        let role = (args.get(1))
            .and_then(|role| serde_json::from_value(serde_json::Value::String(role.clone())).ok());
        return workspace_host::mcp::serve_stdio(workspace_host::mcp::tools_for(role));
    }
    if let [command, socket, folder] = args.as_slice()
        && command == "app-driver-mcp"
    {
        return workspace_host::app_driver::serve_stdio(socket.as_ref(), folder.as_ref());
    }
    if let [command, socket, folder] = args.as_slice()
        && command == "desktop-driver-mcp"
    {
        return workspace_host::desktop_driver::serve_stdio(socket.as_ref(), folder.as_ref());
    }
    // An MCP source a YOLO Claude is offered for its read tools alone.
    if let [first, allowed, command, server_args @ ..] = &args[..]
        && first == "mcp-filter"
    {
        let allowed: Vec<String> = serde_json::from_str(allowed)?;
        return workspace_host::mcp::filter_stdio(&allowed, command, server_args);
    }
    if args.first().map(String::as_str) == Some("assistant-mcp") {
        return workspace_host::mcp::serve_stdio(workspace_host::mcp::assistant_tools());
    }
    if args.first().map(String::as_str) == Some("issue-thread-mcp") {
        return workspace_host::mcp::serve_stdio(workspace_host::mcp::issue_thread_tools());
    }
    if args.first().map(String::as_str) == Some("compile-mcp") {
        return workspace_host::mcp::serve_stdio(workspace_host::mcp::compile_tools());
    }
    // Claude's hook before a job run's shell command. Exit 2 is the only refusal Claude
    // honours; any other failure would let the command run. So input that cannot be read is
    // refused as unreadable, the reason is written without a panic, and the only exit 0 is an
    // explicit allow.
    if args.first().map(String::as_str) == Some("job-bash-check") {
        let mut input = vec![];
        if io::stdin().read_to_end(&mut input).is_err() {
            input.clear();
        }
        if let Some(why) = workspace_host::provider::shell_text_refused(&input) {
            let _ = writeln!(io::stderr(), "{why}");
            std::process::exit(2);
        }
        return Ok(());
    }
    // Claude's hook before every call of a host-started act run, refusing as job-bash-check
    // does: exit 2 for anything but the action card's call, made once.
    if let [first, folder] = &args[..]
        && first == "act-check"
    {
        let mut input = vec![];
        if io::stdin().read_to_end(&mut input).is_err() {
            input.clear();
        }
        if let Some(why) = workspace_host::provider::act_call_refused(folder.as_ref(), &input) {
            let _ = writeln!(io::stderr(), "{why}");
            std::process::exit(2);
        }
        return Ok(());
    }
    // Claude's hook before every MCP call of a project agent with sources, refusing as
    // job-bash-check does: exit 2 for anything but the workspace's and the offered tools.
    if let [first, offered] = &args[..]
        && first == "source-check"
    {
        let offered: Vec<String> = serde_json::from_str(offered).unwrap_or_default();
        let mut input = vec![];
        if io::stdin().read_to_end(&mut input).is_err() {
            input.clear();
        }
        if let Some(why) = workspace_host::provider::source_call_refused(&offered, &input) {
            let _ = writeln!(io::stderr(), "{why}");
            std::process::exit(2);
        }
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("job-mcp") {
        return workspace_host::mcp::serve_stdio(workspace_host::mcp::job_run_tools());
    }
    if args.first().map(String::as_str) == Some("probe-quota") {
        println!(
            "{}",
            serde_json::to_string_pretty(&workspace_host::runtime::codex_quota()?)?
        );
        return Ok(());
    }
    if args.first().map(String::as_str) == Some("probe-codex") {
        println!(
            "{}",
            serde_json::to_string_pretty(&workspace_host::runtime::models(
                workspace_core::Provider::Codex
            )?)?
        );
        return Ok(());
    }
    if let [
        flag,
        data_dir,
        command,
        provider,
        role,
        model,
        session,
        directory,
    ] = args.as_slice()
        && flag == "--data-dir"
        && command == "probe-context"
    {
        let profile = ModelProfile {
            provider: serde_json::from_value(serde_json::json!(provider))?,
            model: model.clone(),
            effort: String::new(),
        };
        let role = serde_json::from_value(serde_json::json!(role))?;
        let usage = workspace_host::context::usage(&workspace_host::context::Probe {
            profile: &profile,
            provider_session: session,
            directory: std::path::Path::new(directory),
            instructions: &workspace_host::skills::instructions(data_dir.as_ref(), role),
        })?;
        println!("{usage:#?}");
        return Ok(());
    }
    if args.len() != 2 || args[0] != "--data-dir" {
        eprintln!(
            "Usage: wiffletree-host --data-dir <directory>\nReads version-1 JSON-line commands on stdin; writes correlated responses on stdout.\n       wiffletree-host serve --data-dir <directory> [--child | --app <Wiffletree.app>]  (clients on <directory>/host.sock; see docs/host-protocol.md)\n       wiffletree-host probe-codex  (model discovery, no inference)\n       wiffletree-host probe-quota  (Codex account limits, no inference)\n       wiffletree-host --data-dir <directory> probe-context <claude|codex> <role> <model> <provider-session> <directory>  (context window use, no inference)"
        );
        return Ok(());
    }
    let data = std::path::PathBuf::from(&args[1]);
    std::fs::create_dir_all(&data)?;
    let data = std::fs::canonicalize(&data)?;
    install_agent_tools(&data, &std::env::current_exe()?);
    let service = workspace_host::service::Service::start(data, std::env::current_exe()?)?;
    let mut reader = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        let mut line = Vec::new();
        let count = reader
            .by_ref()
            .take((256 * 1024 + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if count == 0 {
            break;
        }
        ensure!(line.len() <= 256 * 1024, "Command exceeds 256 KiB bound");
        let response = match serde_json::from_slice::<Request>(&line) {
            Ok(request) => {
                let result = if request.version != STDIN_PROTOCOL {
                    Err("Unsupported protocol version".to_string())
                } else {
                    let snapshot = matches!(request.command, Command::Snapshot);
                    let mut result = service
                        .request(request.command)
                        .and_then(|r| r.recv_blocking().map_err(|e| e.to_string())?);
                    // With no `Hello`, a script cannot say that it knows them.
                    if let (true, Ok(value)) = (snapshot, &mut result) {
                        workspace_host::socket::leave_out_what_scripts_may_not_know(value);
                    }
                    result
                };
                match result {
                    Ok(value) => Response {
                        version: STDIN_PROTOCOL,
                        id: request.id,
                        result: Some(value),
                        error: None,
                        code: None,
                        host_ms: None,
                    },
                    Err(error) => Response {
                        version: STDIN_PROTOCOL,
                        id: request.id,
                        result: None,
                        error: Some(error),
                        code: None,
                        host_ms: None,
                    },
                }
            }
            Err(error) => Response {
                version: STDIN_PROTOCOL,
                id: "invalid".into(),
                result: None,
                error: Some(format!("Invalid command: {error}")),
                code: None,
                host_ms: None,
            },
        };
        serde_json::to_writer(&mut output, &response).context("Write response")?;
        writeln!(output)?;
        output.flush()?;
    }
    Ok(())
}

/// Sends agents' builds through the build gate and their `git` and `gh` through the guard.
/// Without either the host still runs, ungated or unguarded.
fn install_agent_tools(data: &std::path::Path, binary: &std::path::Path) {
    if let Err(error) = workspace_host::build_gate::install(data, binary) {
        eprintln!("Build gate unavailable, so agents' builds are not limited: {error}");
    }
    if let Err(error) = workspace_host::guard::install(data, binary) {
        eprintln!("Guard unavailable, so agents' git and gh are not guarded: {error}");
    }
}

/// `serve --data-dir <dir> [--child | --app <bundle>]`: the host for clients on its socket. A
/// child host reads its credential from the first line of standard input and stops when that
/// closes; otherwise the credential is the data folder's Keychain item, readable by the host and
/// the app at `--app`. Either stops on SIGTERM, SIGINT or SIGHUP, and exits successfully once a
/// client's `StopAgentsAndQuit` or `RestartHost` has stopped it. Run from a versioned copy, it
/// removes the copies no host uses.
fn serve(args: &[String]) -> Result<()> {
    let mut stops = catch_stop_signals()?;
    workspace_host::runtime::keep_disk_priority_in_background();
    // A test copy of the app that a UI evaluator drives keeps the PATH and provider stubs it
    // was started with.
    if std::env::var_os(workspace_host::login_env::SKIP).is_none() {
        // SAFETY: no other thread has started yet.
        unsafe { workspace_host::login_env::adopt() };
    }
    let mut data = None;
    let mut child = false;
    let mut app = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => data = args.next().map(std::path::PathBuf::from),
            "--child" => child = true,
            "--app" => app = args.next().map(std::path::PathBuf::from),
            other => anyhow::bail!("Unknown serve argument {other}"),
        }
    }
    let data = data.context("serve needs --data-dir <directory>")?;
    ensure!(!(child && app.is_some()), "A child host takes no --app");
    std::fs::create_dir_all(&data)?;
    let data = std::fs::canonicalize(&data)?;
    // Full-desktop UI evaluators run in the helper the app ships, installed outside the app's
    // bundle so that macOS charges its grants to it alone. A launchd host is given the bundle
    // with --app; a child host runs from inside it.
    if std::env::var_os(workspace_host::provider::EVALUATOR_APP).is_none() {
        let exe = std::env::current_exe()?;
        let bundle = app.clone().or_else(|| {
            workspace_host::provider::bundle_of(&exe).map(std::path::Path::to_path_buf)
        });
        let bundled = bundle.map(|bundle| workspace_host::provider::bundled_helper(&bundle));
        if let Some(bundled) = bundled.filter(|bundled| bundled.is_dir())
            && let Err(error) = workspace_host::provider::install_helper(&bundled, &data)
        {
            eprintln!("Installing Wiffletree Evaluator: {error:#}");
        }
    }
    workspace_host::socket::socket_path(&data)?;
    let binary = std::env::current_exe()?;
    install_agent_tools(&data, &binary);
    let credential = if child {
        workspace_host::socket::read_credential(&mut io::stdin().lock())?
    } else {
        let mut trusted = vec![binary.as_path()];
        trusted.extend(app.as_deref());
        workspace_host::keychain::credential(&data, &trusted)?
    };
    // A Linear import ends with its host, so a key a stopped host left in the Keychain goes.
    if let Err(error) = workspace_host::keychain::remove_linear_key(&data) {
        eprintln!("Removing a Linear key left in the Keychain: {error:#}");
    }
    let remote = {
        let (data, mut trusted) = (data.clone(), vec![binary.clone()]);
        trusted.extend(app.clone());
        workspace_host::remote::Options {
            key: Box::new(move || {
                let trusted: Vec<_> = trusted.iter().map(|p| p.as_path()).collect();
                workspace_host::keychain::host_key(&data, &trusted)
            }),
            #[cfg(target_os = "macos")]
            advertiser: Box::new(workspace_host::remote::Bonjour::default()),
            binary: binary.clone(),
            ..Default::default()
        }
    };
    let service =
        workspace_host::service::Service::start_with(data.clone(), binary.clone(), remote)?;
    // Only now that this host owns the store is no other copy in use.
    workspace_core::host_copy::remove_unused(&data, &binary);
    let options = workspace_host::socket::Options {
        credential,
        // SAFETY: getuid cannot fail.
        owner: unsafe { libc::getuid() },
        binary,
    };
    let listener = workspace_host::socket::listen(service.clone(), &data, options)?;
    let (stop, stopped) = std::sync::mpsc::channel();
    if child {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            let _ = stop.send(());
        });
    }
    let ended = service.ended();
    {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let _ = ended.recv_blocking();
            let _ = stop.send(());
        });
    }
    std::thread::spawn(move || {
        let _ = stops.read(&mut [0]);
        let _ = stop.send(());
    });
    let _ = stopped.recv();
    // The host stops first, so the listener's wait sees every reply answered.
    service.shutdown();
    drop(listener);
    Ok(())
}

/// The write end of the pipe `catch_stop_signals` returns the read end of.
static STOP_PIPE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

extern "C" fn on_stop_signal(_: libc::c_int) {
    let pipe = STOP_PIPE.load(std::sync::atomic::Ordering::Relaxed);
    // SAFETY: write is async-signal-safe; the pipe stays open for the life of the process.
    unsafe { libc::write(pipe, [1u8].as_ptr().cast(), 1) };
}

/// Makes SIGTERM, SIGINT and SIGHUP write to a pipe whose read end it returns, so a thread can
/// shut the host down cleanly. Caught signals return to their default action on exec and no
/// signal is blocked, so the programs the host starts stop on them as usual.
fn catch_stop_signals() -> Result<std::fs::File> {
    use std::os::fd::FromRawFd as _;
    let mut ends = [0; 2];
    // SAFETY: `ends` has room for both descriptors; the action is zeroed, then filled in.
    unsafe {
        ensure!(
            libc::pipe(ends.as_mut_ptr()) == 0,
            io::Error::last_os_error()
        );
        for end in ends {
            libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        STOP_PIPE.store(ends[1], std::sync::atomic::Ordering::Relaxed);
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_stop_signal as extern "C" fn(libc::c_int) as usize;
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            ensure!(
                libc::sigaction(signal, &action, std::ptr::null_mut()) == 0,
                io::Error::last_os_error()
            );
        }
        Ok(std::fs::File::from_raw_fd(ends[0]))
    }
}
