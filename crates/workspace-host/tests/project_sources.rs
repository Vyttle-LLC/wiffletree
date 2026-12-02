//! A project agent's turn with MCP sources, through `provider::run` and the real helper. Kept in
//! its own test binary because it sets the provider environment for the process.
use serde_json::{Value, json};
use std::{
    io::Write as _,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, atomic::AtomicBool},
};
use workspace_core::*;
use workspace_host::{
    Host,
    provider::{self, ProviderEvent, SourceLaunch, Turn, TurnKind},
};

/// Writes the prompt, the records of its stream. Codex's list of servers is `servers.json`
/// beside it.
const PROVIDER: &str = r#"#!/bin/sh
case "$1" in mcp) cat "$(dirname "$0")/servers.json"; exit;; esac
printf '%s\n' "$@" > "$(dirname "$0")/arguments"
cat
"#;

/// The turn's error, if it failed, and the source tools it reported.
fn run(home: &Path, provider: Provider, sources: &SourceLaunch, stream: &[Value]) -> Outcome {
    let mut session = Host::open_set_up(home)
        .unwrap()
        .sessions()
        .unwrap()
        .remove(0);
    session.provider = provider;
    let turn = Turn {
        kind: TurnKind::Prompt,
        run_id: new_id(),
        session,
        profile: ModelProfile {
            provider,
            model: "m".into(),
            effort: "medium".into(),
        },
        provider_session: None,
        cwd: home.into(),
        scratch: None,
        prompt: stream.iter().map(|record| format!("{record}\n")).collect(),
        attachments: vec![],
        socket: home.join("unused"),
        token: String::new(),
        helper: env!("CARGO_BIN_EXE_wiffletree-host").into(),
        instructions: String::new(),
        thread: None,
        evaluator: None,
        conversation: None,
        sources: sources.clone(),
        push_branch: None,
    };
    let mut outcome = Outcome::default();
    let ran = provider::run(
        turn,
        Arc::new(AtomicBool::new(false)),
        |event| match event {
            ProviderEvent::Finished { error, .. } => outcome.error = error,
            ProviderEvent::SourceTools(seen) => outcome.reported.push(seen),
            _ => {}
        },
    );
    outcome.error = outcome
        .error
        .or(ran.err().map(|error| format!("{error:#}")));
    outcome
}
#[derive(Default)]
struct Outcome {
    error: Option<String>,
    reported: Vec<provider::SourceTools>,
}

/// Claude's start, with each server's status and the source tools it offers.
fn init(servers: &[(&str, &str)], tools: &[&str]) -> Value {
    let servers: Vec<Value> = (servers.iter())
        .map(|(name, status)| json!({"name":name,"status":status}))
        .collect();
    json!({"type":"system","subtype":"init","session_id":"s","mcp_servers":servers,"tools":tools})
}

#[test]
fn a_turn_is_held_to_its_sources_reads_and_outlives_a_source_that_does_not_connect() {
    let home = tempfile::tempdir().unwrap();
    let double = home.path().join("provider");
    std::fs::write(&double, PROVIDER).unwrap();
    std::fs::set_permissions(&double, std::fs::Permissions::from_mode(0o755)).unwrap();
    let servers = home.path().join("servers.json");
    std::fs::write(
        &servers,
        r#"[{"name":"notes","transport":{"command":"n"}}]"#,
    )
    .unwrap();
    // SAFETY: this test binary holds one test, so nothing else reads the environment meanwhile.
    unsafe {
        std::env::set_var("WORKSPACE_CLAUDE_BIN", &double);
        std::env::set_var("WORKSPACE_CODEX_BIN", &double);
    }
    (Host::open_set_up(home.path()).unwrap())
        .create_project("Sources")
        .unwrap();
    let mut sources = SourceLaunch::default();
    let (reads, acts) = (["get_events".into()], ["create_dashboard".into()]);
    let definition = json!({"type":"http","url":"https://mixpanel.example/mcp"});
    sources.add("mixpanel", definition, &reads, &acts);

    let claude = |sources: &SourceLaunch, stream: &[Value]| {
        run(home.path(), Provider::Claude, sources, stream)
    };
    let done = json!({"type":"result","is_error":false,"result":"done","usage":{}});
    let workspace = ("agent_workspace", "connected");
    let call = |name: &str| json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t","name":name,"input":{}}]}});

    // A source that did not connect, or is not there at all, does not fail the turn.
    for status in [&[workspace, ("mixpanel", "failed")][..], &[workspace]] {
        let turn = claude(&sources, &[init(status, &[]), done.clone()]);
        assert_eq!(turn.error, None);
    }
    // A missing workspace server still does.
    let turn = claude(
        &sources,
        &[init(&[("mixpanel", "connected")], &[]), done.clone()],
    );
    assert!(turn.error.unwrap().contains("Workspace communication"));

    // A tool not seen before stops the start, and once reported it does not.
    let connected = [workspace, ("mixpanel", "connected")];
    let offered = [
        "mcp__mixpanel__get_events",
        "mcp__mixpanel__create_dashboard",
        "mcp__mixpanel__delete_report",
    ];
    let start = init(&connected, &offered);
    let turn = claude(&sources, &[start.clone(), done.clone()]);
    let error = turn.error.unwrap();
    assert!(error.contains("(mixpanel delete_report)"), "{error}");
    let mut seen = sources.clone();
    turn.reported
        .into_iter()
        .for_each(|reported| seen.reported(reported));
    assert_eq!(claude(&seen, &[start.clone(), done.clone()]).error, None);
    // Read calls go through; an act, an unlisted tool and another server's stop the turn.
    let read = call("mcp__mixpanel__get_events");
    let turn = claude(&seen, &[start.clone(), read, done.clone()]);
    assert_eq!(turn.error, None);
    for refused in ["mixpanel__create_dashboard", "mixpanel__new", "notes__x"] {
        let stream = [
            start.clone(),
            call(&format!("mcp__{refused}")),
            done.clone(),
        ];
        assert!(claude(&seen, &stream).error.unwrap().contains("Stopped:"));
    }

    // The hook the launch names refuses the same calls before they run.
    let arguments = std::fs::read_to_string(home.path().join("arguments")).unwrap();
    let settings = (arguments.lines())
        .skip_while(|line| *line != "--settings")
        .nth(1);
    let settings: Value = serde_json::from_str(settings.unwrap()).unwrap();
    let hook = settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"].as_str();
    let hooked = |input: &str| {
        let mut hook = Command::new("/bin/sh")
            .args(["-c", hook.unwrap()])
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        (hook.stdin.take().unwrap())
            .write_all(input.as_bytes())
            .unwrap();
        hook.wait().unwrap().code()
    };
    for (tool, code) in [
        ("mcp__mixpanel__get_events", 0),
        ("mcp__agent_workspace__report", 0),
        ("mcp__mixpanel__create_dashboard", 2),
        ("mcp__mixpanel__drop_table", 2),
        ("ReadMcpResourceTool", 2),
    ] {
        let input = json!({"tool_name":tool,"tool_input":{}}).to_string();
        assert_eq!(hooked(&input), Some(code), "{tool}");
    }
    assert_eq!(hooked("unreadable"), Some(2));

    // Codex starts with the human's server off, and its stream is checked in every role.
    let codex = |sources: &SourceLaunch, server: &str, tool: &str| {
        let item = json!({"type":"mcp_tool_call","server":server,"tool":tool,"id":"i","status":"in_progress"});
        let stream = [
            json!({"type":"thread.started","thread_id":"t"}),
            json!({"type":"item.started","item":item}),
            json!({"type":"turn.completed","usage":{}}),
        ];
        run(home.path(), Provider::Codex, sources, &stream).error
    };
    assert_eq!(codex(&sources, "mixpanel", "get_events"), None);
    let arguments = std::fs::read_to_string(home.path().join("arguments")).unwrap();
    assert!(
        arguments.contains(r#""notes"={command="true", enabled=false}"#),
        "{arguments}"
    );
    for (server, tool) in [
        ("mixpanel", "create_dashboard"),
        ("mixpanel", "read_mcp_resource"),
        ("codex", "list_mcp_resources"),
        ("notes", "read"),
    ] {
        assert!(codex(&sources, server, tool).is_some(), "{server} {tool}");
    }
    let none = SourceLaunch::default();
    assert_eq!(codex(&none, "agent_workspace", "report"), None);
    assert_eq!(codex(&none, "codex", "list_mcp_resources"), None);
    assert!(codex(&none, "mixpanel", "get_events").is_some());

    // Servers that cannot be listed cannot be turned off, so the turn does not start.
    std::fs::write(&servers, "broken").unwrap();
    let error = codex(&none, "agent_workspace", "report").unwrap();
    assert!(error.contains("could not list its MCP servers"), "{error}");
}
