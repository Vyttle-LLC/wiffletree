//! Noninteractive provider turns with the user's YOLO execution policy, apart from comment
//! sorting and assistant threads, which the provider holds to what they are given.
mod act_run;
mod app_target;
mod codex_compaction;
mod codex_servers;
mod connectors;
mod constrained;
mod conversation;
mod desktop_helper;
mod evaluator;
mod output;
mod restricted;
mod sources;
use crate::compaction::CompactionRecord;
use crate::processes::{self, Sighting, Watch};
use crate::runtime::low_priority;
use crate::stream::{ClaudeSteps, CodexSteps, StepUpdate};
use crate::*;
pub use act_run::{UrlAct, act_call_refused, act_run};
pub use app_target::AppLaunch;
pub use connectors::{Connector, claude_ai_connectors};
pub use desktop_helper::{
    DesktopLaunch, EVALUATOR_APP, STOPPED_BY_ESCAPE, STOPPED_FROM_MENU, bundle_of, bundled_helper,
    helper_app, install_helper,
};
pub use evaluator::{EvaluatorLaunch, prepare_codex_home};
pub use output::{MAX_BYTES_AFTER_EXIT, READ_LIMIT};
use output::{Next, Output, StopReading};
pub use restricted::{ThreadLaunch, configured_servers, server_definition, shell_text_refused};
pub(crate) use sources::claude_server_name;
use sources::tool_calls;
pub use sources::{SourceLaunch, SourceTools, is_claude_ai, source_call_refused};
use std::os::unix::process::CommandExt;
use std::{
    io::{Read, Seek, Write},
    process::{Child, Command as ProcessCommand, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use workspace_core::OwnDescriptors as _;

#[derive(Clone, Debug)]
pub enum ProviderEvent {
    /// The provider process started; it leads its own process group. Its start time tells it
    /// from a later process given the same id.
    Spawned {
        group: u32,
        started: Option<i64>,
    },
    /// What the watcher saw of the provider's tree: the processes the agent's tools started,
    /// each in a group of its own, and the groups that have exited since.
    Processes(Vec<Sighting>),
    Session(String),
    Step(StepUpdate),
    /// The turn's final text, sent once before `Finished` when the turn succeeds.
    Reply(String),
    Usage {
        request_id: String,
        model: Option<String>,
        usage: Value,
        complete: bool,
    },
    Quota(QuotaReading),
    /// A Claude result record's `modelUsage`: the session's counts so far, by model.
    ModelUsage(Value),
    /// What the provider said about the compaction this run is; a turn's run sends none.
    Compaction(CompactionRecord),
    /// The model a UI evaluator's provider said it runs, once, before it is checked.
    Model(String),
    /// The Assistant's turn read text written by others through a call the host sees, such
    /// as "gmail search_threads" or "a web page".
    ReadOthers(String),
    /// What a Claude with sources reported at its start: the tools each source's server
    /// offers, and the servers that are not its sources.
    SourceTools(SourceTools),
    /// The human stopped a full-desktop run on the screen, with Esc or the menu bar's Stop; the
    /// turn is already cancelled, and this is why.
    StoppedOnScreen(String),
    Finished {
        error: Option<String>,
        usage: Value,
        /// The turn stopped because its cancel flag was set, never because of what the
        /// provider said; see `Cancelled`.
        cancelled: bool,
    },
}
/// Why a turn with sources stopped at its start: a source's server offered tools Wiffletree
/// had not seen. The host starts the same input again at once, with them denied.
pub(crate) const NEW_SOURCE_TOOLS: &str =
    "Stopped before acting: a source offered tools Wiffletree had not seen";
/// What a run asks of the provider.
pub enum TurnKind {
    /// A turn: `prompt` and the delivered messages' attachments.
    Prompt,
    /// Claude's compact command with what to keep, sent bare. Not a turn: `prompt` is unused.
    Compaction(Option<String>),
    /// A Codex thread compacted through `codex app-server`, which takes no note. `before` is
    /// the context total in the thread's record, when it gave one. Not a turn either.
    CodexCompaction { before: Option<u64> },
    /// A PR keeper sorting turn: Claude with every tool off but the one that returns its
    /// answer, no MCP server, workspace access, permission bypass, earlier conversation or
    /// stored session. Its only reply is that answer.
    Sort,
}
pub struct Turn {
    pub run_id: String,
    pub kind: TurnKind,
    pub session: Session,
    pub profile: ModelProfile,
    pub provider_session: Option<String>,
    pub cwd: PathBuf,
    /// The ticket's scratch folder, which becomes the agent's `TMPDIR`; none outside a ticket,
    /// for a sorting run, or in effect for an evaluator, whose environment is cleared.
    pub scratch: Option<PathBuf>,
    pub prompt: String,
    /// The delivered messages' stored files, in order; images also go to the model as images.
    pub attachments: Vec<Attachment>,
    pub socket: PathBuf,
    pub token: String,
    pub helper: PathBuf,
    /// The role's instructions as the store held them when the turn was built.
    pub instructions: String,
    /// An assistant thread's restricted launch; every other turn runs in YOLO mode.
    pub thread: Option<ThreadLaunch>,
    /// A UI evaluator run's launch, which has no workspace server, credential or instructions.
    pub evaluator: Option<EvaluatorLaunch>,
    /// The Assistant conversation's launch: YOLO with its tools and its sources' read tools.
    pub conversation: Option<SourceLaunch>,
    /// The sources a project's coordinator or implementer on Claude is offered; otherwise none.
    pub sources: SourceLaunch,
    /// The one branch the guard lets this turn's shell push, an implementer's own; see `guard`.
    pub push_branch: Option<String>,
}
impl Turn {
    /// Whether it starts as a project's agents do, rather than with a launch of its own. The
    /// Assistant's compaction does too.
    fn on_project_launch(&self) -> bool {
        self.evaluator.is_none()
            && self.thread.is_none()
            && self.conversation.is_none()
            && !matches!(self.kind, TurnKind::Sort)
    }
    /// The sources its MCP calls are held to. A project agent's Claude with none loads only the
    /// workspace's server, strictly; its Codex is checked all the same.
    fn held_to(&self) -> Option<&SourceLaunch> {
        let checked = self.session.provider == Provider::Codex || !self.sources.servers.is_empty();
        (self.conversation.as_ref())
            .or((self.on_project_launch() && checked).then_some(&self.sources))
    }
}
pub fn executable(provider: Provider) -> Result<PathBuf> {
    let name = match provider {
        Provider::Codex => "codex",
        Provider::Claude => "claude",
    };
    let variable = format!("WORKSPACE_{}_BIN", name.to_uppercase());
    if let Some(path) = std::env::var_os(variable) {
        ensure!(
            Path::new(&path).is_file(),
            "Provider executable does not exist"
        );
        return Ok(path.into());
    }
    let mut paths =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    if let Some(home) = std::env::var_os("HOME") {
        paths.push(PathBuf::from(home).join(".local/bin"));
    }
    paths.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ]);
    paths
        .into_iter()
        .map(|p| p.join(name))
        .find(|p| p.is_file())
        .with_context(|| format!("Install {name} CLI and sign in before starting live work"))
}
/// The fixed core's parts, each with who gets it: the contract, then each role's core, then the
/// contract's thread version, the Assistant conversation's contract, the Assistant core, which
/// the conversation and issue threads share, a job run's core and a council member's.
pub const CORE: [(&str, &str); 10] = [
    (
        "every agent",
        include_str!("../skills/core/communication.md"),
    ),
    (
        "coordinators",
        include_str!("../skills/core/coordinator.md"),
    ),
    (
        "implementers",
        include_str!("../skills/core/implementer.md"),
    ),
    (
        "testers and reviewers",
        include_str!("../skills/core/verifier.md"),
    ),
    ("the PR keeper", include_str!("../skills/core/keeper.md")),
    (
        "assistant threads",
        include_str!("../skills/core/thread-communication.md"),
    ),
    (
        "the Assistant",
        include_str!("../skills/core/conversation-communication.md"),
    ),
    (
        "the Assistant and issue threads",
        include_str!("../skills/core/assistant.md"),
    ),
    ("job runs", include_str!("../skills/core/job-run.md")),
    (
        "council members",
        include_str!("../skills/core/council-member.md"),
    ),
];
/// The core's parts with their names and versions, for clients.
pub fn core_instructions() -> Vec<workspace_core::skills::CoreInstructions> {
    CORE.iter()
        .map(|(audience, text)| workspace_core::skills::CoreInstructions::new(audience, text))
        .collect()
}
/// The core's parts with their texts, for the Skills page.
pub fn core_texts() -> Vec<workspace_core::skills::CoreText> {
    CORE.iter()
        .map(|(audience, text)| workspace_core::skills::CoreText {
            about: workspace_core::skills::CoreInstructions::new(audience, text),
            text: (*text).into(),
        })
        .collect()
}
/// The part of a role's instructions the app depends on, which no skill text changes.
fn core(role: Role) -> &'static str {
    let part = match role {
        Role::ProjectOrchestrator | Role::TaskOrchestrator => 1,
        Role::Implementer | Role::Maintenance => 2,
        Role::Tester | Role::Reviewer => 3,
        Role::Keeper => 4,
        Role::Assistant | Role::Conversation => 7,
        Role::JobRun => 8,
        Role::CouncilMember => 9,
        Role::Compiler => return compile::PROCEDURE,
        // An evaluator is blind: Wiffletree gives it no instructions at all.
        Role::Evaluator => return "",
    };
    CORE[part].1
}
/// The communication contract a role gets: threads and job runs have a parent but no team.
fn contract(role: Role) -> &'static str {
    match role {
        Role::Assistant | Role::JobRun => CORE[5].1,
        Role::Conversation => CORE[6].1,
        _ => CORE[0].1,
    }
}
/// Part of the fixed core: it says, in Wiffletree's words, that the human's rules win.
pub(crate) const RULES_SENTENCE: &str = "These are the human's own rules for this skill. Where they disagree with the skill above, follow them.";
/// A role's bundled instructions: the fixed core, its skill's stock text and the stock
/// Behaviors.
pub fn skill(role: Role) -> String {
    let Some(skill) = Skill::for_role(role) else {
        return without_skill(role);
    };
    let behaviors = behaviors::stock_sentences(skill);
    let mut text = instructions(role, skills::stock(skill), &behaviors, "");
    if role == Role::ProjectOrchestrator {
        text.push_str(&methods(Skill::METHODS.map(|m| (m, skills::stock(m), ""))));
    }
    text
}
/// What a role's turns are sent, with its skill as the human left it and its Behaviors as they
/// resolve: a rewrite in place of the stock text, or the stock text and the human's rules.
pub fn role_instructions(role: Role, skill: &SkillState, behaviors: &str) -> String {
    match &skill.rewrite {
        Some(rewrite) => instructions(role, &rewrite.text, behaviors, ""),
        None => instructions(role, &skill.stock, behaviors, &skill.rules),
    }
}
/// The method skills as the project coordinator's instructions carry them after its own skill:
/// each under a heading naming it, with its "Use it" line and its text, stock or the human's
/// rewrite, then the human's rules for it, if any.
pub fn methods<'a>(methods: impl IntoIterator<Item = (Skill, &'a str, &'a str)>) -> String {
    let mut text = String::from(
        "\n## Methods\nA method is how you run one ticket. Pick one per ticket by its \"Use it\" line, or the one the human asks for in chat; Standard is the default. Every method ends with the ordinary verify_ticket review.",
    );
    for (skill, body, rules) in methods {
        text.push_str(&format!(
            "\n### Method: {}\nUse it: {}\n{}",
            skill.name(),
            skill.purpose(),
            body.trim_end()
        ));
        if !rules.trim().is_empty() {
            let heading = rules_heading(skill);
            let rules = rules.trim_end();
            text.push_str(&format!("\n#{heading}\n{RULES_SENTENCE}\n{rules}"));
        }
    }
    text
}
/// The methods as the project coordinator's instructions carry them, as the human left them: a
/// rewrite in place of the stock text, or the stock text and the human's rules.
pub fn method_instructions(states: &[SkillState]) -> String {
    methods(states.iter().map(|state| match &state.rewrite {
        Some(rewrite) => (state.skill, rewrite.text.as_str(), ""),
        None => (state.skill, state.stock.as_str(), state.rules.as_str()),
    }))
}
/// The heading the human's own rules follow, as "## Your own rules for Implementing".
pub fn rules_heading(skill: Skill) -> String {
    format!("## Your own rules for {}", skill.name())
}
/// The communication contract, the role's core, the skill's text, stock or the human's
/// rewrite, the resolved Behaviors' sentences, and the human's own rules for that skill, if
/// any, under a heading of Wiffletree's. A brain compile, which has no skill, runs under its
/// bundled procedure alone.
pub fn instructions(role: Role, skill_text: &str, behaviors: &str, rules: &str) -> String {
    let Some(skill) = Skill::for_role(role) else {
        return without_skill(role);
    };
    let mut text = format!("{}\n{}\n{skill_text}", contract(role), core(role));
    if !behaviors.is_empty() {
        text.push_str(&format!("\n{behaviors}"));
    }
    if !rules.is_empty() {
        let heading = rules_heading(skill);
        text.push_str(&format!("\n{heading}\n{RULES_SENTENCE}\n{rules}"));
    }
    text
}
/// A council's instructions as every member gets them: its body, then the human's rules for it,
/// if any, under Wiffletree's heading.
pub fn council_instructions(council: &str, body: &str, rules: &str) -> String {
    let mut text = body.trim_end().to_owned();
    if !rules.trim().is_empty() {
        text.push_str(&format!(
            "\n\n## Your own rules for {council}\n{RULES_SENTENCE}\n{}",
            rules.trim_end()
        ));
    }
    text
}
/// A council member's instructions: the contract, the council member core, its council's
/// `instructions`, then `briefing`: its duty, the rubric and the subject. It gets no role skill,
/// method or Space additions.
pub fn council_member_instructions(instructions: &str, briefing: &str) -> String {
    format!(
        "{}\n{instructions}\n\n{briefing}",
        without_skill(Role::CouncilMember)
    )
}
/// The fixed instructions of a role that gets no role skill: a council member's contract and
/// core, which its council's text follows; otherwise its core alone, such as a brain compile's
/// procedure.
fn without_skill(role: Role) -> String {
    match role {
        Role::CouncilMember => format!("{}\n{}", contract(role), core(role)),
        _ => core(role).into(),
    }
}
/// Lists every attachment's absolute path, to follow the message body in the prompt.
pub fn attachment_list(attachments: &[Attachment]) -> String {
    if attachments.is_empty() {
        return String::new();
    }
    let lines = attachments
        .iter()
        .map(|a| format!("\n- {}", a.path.display()))
        .collect::<String>();
    format!("\n\nAttached files (read-only copies):{lines}")
}
fn images(turn: &Turn) -> impl Iterator<Item = (&Path, ImageFormat)> {
    turn.attachments
        .iter()
        .filter_map(|a| Some((a.path.as_path(), a.image?)))
}
/// Each message's files share its own directory, and their Codex paths are chosen within it.
fn codex_images(turn: &Turn) -> impl Iterator<Item = PathBuf> {
    turn.attachments
        .chunk_by(|a, b| a.path.parent() == b.path.parent())
        .flat_map(|message| {
            message
                .iter()
                .enumerate()
                .filter(|(_, a)| a.image.is_some())
                .map(|(index, _)| crate::attachments::codex_image_path(message, index))
        })
}
/// What the provider reads on stdin. Claude takes images only as content blocks of a
/// stream-json user message; otherwise the prompt is plain text. A Claude compaction is the
/// bare command, which Claude runs only when nothing wraps it; a Codex one is the app-server's
/// requests.
fn input(turn: &Turn) -> Result<Vec<u8>> {
    if let TurnKind::Compaction(instructions) = &turn.kind {
        let command = match instructions {
            Some(instructions) => format!("/compact {instructions}"),
            None => "/compact".into(),
        };
        return Ok(command.into_bytes());
    }
    if matches!(turn.kind, TurnKind::CodexCompaction { .. }) {
        return codex_compaction::input(turn);
    }
    if turn.session.provider == Provider::Codex || images(turn).next().is_none() {
        return Ok(turn.prompt.clone().into_bytes());
    }
    use base64::Engine as _;
    let mut content = vec![json!({"type":"text","text":turn.prompt})];
    for (path, format) in images(turn) {
        let data = base64::engine::general_purpose::STANDARD.encode(fs::read(path)?);
        content.push(json!({"type":"image","source":{"type":"base64","media_type":format.media_type(),"data":data}}));
    }
    let mut line =
        serde_json::to_vec(&json!({"type":"user","message":{"role":"user","content":content}}))?;
    line.push(b'\n');
    Ok(line)
}
/// Stdin that holds all of `input` before the provider starts: an unlinked temporary file.
/// Claude gives up on stdin that stays empty for 3 seconds, so input a host thread writes
/// after the start is lost whenever macOS runs the host too late, as at Darwin background.
fn written_input(input: &[u8]) -> Result<Stdio> {
    let mut file = tempfile::tempfile().context("Could not store the provider's input")?;
    file.write_all(input)?;
    file.rewind()?;
    Ok(file.into())
}
pub fn command(turn: &Turn) -> Result<ProcessCommand> {
    ensure!(
        !matches!(turn.kind, TurnKind::Sort) || turn.session.provider == Provider::Claude,
        "Only Claude can sort comments: Codex cannot be started with every tool off"
    );
    ensure!(
        turn.session.provider != Provider::Codex
            || turn.thread.as_ref().is_none_or(ThreadLaunch::codex_may_run),
        "A job with a CLI source or a claude.ai connector runs only on Claude: Codex cannot yet hold a CLI to its listed commands, and cannot reach a connector"
    );
    let executable = executable(turn.session.provider)?;
    let codex_servers = match turn.session.provider == Provider::Codex && turn.on_project_launch() {
        true => codex_servers::list(&executable, &turn.cwd)?,
        false => vec![],
    };
    let mut cmd = low_priority(executable);
    configure(&mut cmd, turn, &codex_servers);
    Ok(cmd)
}
/// `codex_servers` are the MCP servers a project agent's Codex would load.
fn configure(cmd: &mut ProcessCommand, turn: &Turn, codex_servers: &[codex_servers::Listed]) {
    cmd.current_dir(&turn.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .own_descriptors_only();
    if let Some(scratch) = &turn.scratch {
        cmd.env("TMPDIR", scratch);
    }
    if matches!(turn.kind, TurnKind::Sort) {
        constrained::configure(cmd, &turn.profile, keeper::SORTING, keeper::ANSWER_SCHEMA);
        return;
    }
    // Before any credential is set: an evaluator gets none.
    if let Some(launch) = &turn.evaluator {
        match turn.session.provider {
            Provider::Claude => evaluator::configure_claude(cmd, turn, launch),
            Provider::Codex => evaluator::configure_codex(cmd, turn, launch),
        }
        return;
    }
    // Credentials go to the MCP subprocess environment, never in the prompt.
    cmd.env("WORKSPACE_SOCKET", &turn.socket)
        .env("WORKSPACE_TOKEN", &turn.token);
    cmd.envs(guard::agent_env(turn.push_branch.as_deref()));
    if let Some(launch) = &turn.thread {
        match turn.session.provider {
            Provider::Claude => restricted::configure_claude(cmd, turn, launch),
            Provider::Codex => restricted::configure_codex(cmd, turn, launch),
        }
        return;
    }
    if let Some(launch) = &turn.conversation {
        conversation::configure(cmd, turn, launch);
        return;
    }
    let instructions = &turn.instructions;
    // The MCP helper lists the tools of the session's role.
    let role = tag(&turn.session.role).unwrap_or_default();
    match turn.session.provider {
        Provider::Claude => {
            let mut servers =
                json!({"agent_workspace":{"command":turn.helper,"args":["agent-mcp",role]}});
            for (server, filtered) in turn.sources.claude_servers(&turn.helper) {
                servers[server] = filtered;
            }
            // Agents work only in the directory Wiffletree assigned them.
            let mut denied = "EnterWorktree,ExitWorktree".to_owned();
            if !turn.sources.servers.is_empty() {
                denied = turn.sources.claude_denied().join(",");
            }
            cmd.args([
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
                "--strict-mcp-config",
                "--no-chrome",
            ])
            .args([
                "--model",
                &turn.profile.model,
                "--effort",
                &turn.profile.effort,
            ])
            .args(["--append-system-prompt", instructions])
            // Otherwise a resumed session is sent its first turn's instructions.
            .args(["--system-prompt-snapshot", "off"])
            .args(["--mcp-config", &json!({"mcpServers":servers}).to_string()])
            .args(["--allowedTools", "mcp__agent_workspace__*"])
            .args(["--disallowedTools", &denied]);
            if !turn.sources.servers.is_empty() {
                let hook = turn.sources.claude_hook(&turn.helper);
                cmd.args(["--settings", &hook.to_string()]);
            }
            cmd.args(["--dangerously-skip-permissions", "--tools", "default"]);
            if images(turn).next().is_some() {
                cmd.args(["--input-format", "stream-json"]);
            }
            if let Some(id) = &turn.provider_session {
                cmd.args(["--resume", id]);
            }
        }
        Provider::Codex => {
            let compaction = matches!(turn.kind, TurnKind::CodexCompaction { .. });
            if compaction {
                // The app-server takes a turn's overrides, so the summary request shares the
                // turns' prefix; what `exec`'s own flags say goes in `thread/resume`.
                cmd.arg("app-server");
            } else {
                cmd.args([
                    "exec",
                    "--json",
                    "--skip-git-repo-check",
                    "--color",
                    "never",
                ])
                .arg("--dangerously-bypass-approvals-and-sandbox")
                .args(["-m", &turn.profile.model]);
            }
            // Before the workspace's own server: a later `mcp_servers` table would replace it.
            for setting in codex_servers::settings(codex_servers) {
                cmd.args(["-c", &setting]);
            }
            cmd.args(["-c",&format!("model_reasoning_effort={}",json!(turn.profile.effort))])
                .args(["-c",&format!("developer_instructions={}",json!(instructions))])
                .args(["-c",&format!("mcp_servers.agent_workspace={{required=true, default_tools_approval_mode=\"approve\", command={}, args=[\"agent-mcp\",{}], env_vars=[\"WORKSPACE_SOCKET\",\"WORKSPACE_TOKEN\"] }}",json!(turn.helper),json!(role))])
                // A login shell rebuilds PATH, which would put the guard's folder behind others.
                .args(["-c", "allow_login_shell=false"]);
            if compaction {
                return;
            }
            // `--image` takes several values: the joined form keeps it from consuming `-`, and
            // `codex_images` avoids the commas it also splits on.
            for path in codex_images(turn) {
                let mut image = std::ffi::OsString::from("--image=");
                image.push(path);
                cmd.arg(image);
            }
            if let Some(id) = &turn.provider_session {
                cmd.args(["resume", id]);
            }
            cmd.arg("-");
        }
    }
}
/// How long a skill merge's model run may take.
pub const MERGE_LIMIT: Duration = Duration::from_secs(5 * 60);
/// A skill merge's answer, as the run returned it, and the tokens the run used.
pub struct MergeAnswer {
    pub answer: Value,
    pub tokens: u64,
}
/// Runs `claude` once to merge a skill's overlapping passages: built like a sorting run, but of
/// no session, in an empty temporary folder, and stopped after `limit`.
pub fn merge_run(
    claude: &Path,
    profile: &ModelProfile,
    input: Vec<u8>,
    limit: Duration,
) -> Result<MergeAnswer> {
    let configure = |cmd: &mut ProcessCommand, _: &Path| {
        constrained::configure(
            cmd,
            profile,
            skills::model::MERGING,
            skills::model::ANSWER_SCHEMA,
        );
        Ok(())
    };
    let mut run = constrained::Run::new("merge");
    answer_run(claude, configure, input, limit, |value| {
        let Some(result) = run.event(value)? else {
            return Ok(None);
        };
        ensure!(
            result.answer.is_some(),
            "The merge run failed: {}.",
            value["subtype"]
        );
        Ok(Some(MergeAnswer {
            answer: result.answer.unwrap(),
            tokens: result.tokens,
        }))
    })
}

/// A run that went past its time limit and was stopped.
#[derive(Debug)]
pub struct TookTooLong;
impl std::fmt::Display for TookTooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The model took too long to answer, so the run was stopped.")
    }
}
impl std::error::Error for TookTooLong {}

/// Runs Claude at `program`, set up by `configure`, of no session and in an empty temporary
/// folder, with `input` on stdin, until `answer` finds the answer in its events or refuses one,
/// or until `limit`; then it is stopped. A setup that fails starts nothing.
fn answer_run<T>(
    program: &Path,
    configure: impl FnOnce(&mut ProcessCommand, &Path) -> Result<()>,
    input: Vec<u8>,
    limit: Duration,
    mut answer: impl FnMut(&Value) -> Result<Option<T>>,
) -> Result<T> {
    let who = Provider::Claude.label();
    let folder = tempfile::tempdir()?;
    let mut cmd = low_priority(program);
    cmd.current_dir(folder.path())
        .stdin(written_input(&input)?)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .own_descriptors_only();
    configure(&mut cmd, folder.path())?;
    let mut child = cmd
        .spawn()
        .with_context(|| format!("{who} could not be started"))?;
    let output = Output::spawn(
        child
            .stdout
            .take()
            .with_context(|| format!("No {who} stdout"))?,
    )?;
    let _stop_reading = StopReading(output.clone());
    let stderr = child
        .stderr
        .take()
        .with_context(|| format!("No {who} stderr"))?;
    let errors = constrained::Errors::spawn(stderr);
    let mut process = Process {
        child,
        status: None,
    };
    let deadline = Instant::now() + limit;
    let in_time = || match Instant::now() < deadline {
        true => Ok(()),
        false => Err(TookTooLong),
    };
    loop {
        if process.exited()? {
            output.provider_exited();
        }
        in_time()?;
        match output.next(Duration::from_millis(20)) {
            Next::Event(Ok(value)) => {
                if let Some(answered) = answer(&value)? {
                    return Ok(answered);
                }
            }
            Next::Event(Err(error)) if error == "Provider event exceeds bound" => bail!("{error}"),
            Next::Event(Err(_)) => {}
            Next::Waiting => {}
            Next::Finished => break,
        }
    }
    while !process.exited()? {
        in_time()?;
        std::thread::sleep(Duration::from_millis(20));
    }
    let status = process.stop()?;
    let stderr = errors.finish();
    let said = stderr.trim().chars().take(1500).collect::<String>();
    let ended = format!("{who} ended without an answer ({status}). {said}");
    bail!("{}", ended.trim_end())
}

/// How long a finished turn waits for the rest of the provider's stderr.
const STDERR_DRAIN: Duration = Duration::from_millis(500);
/// The provider and the helpers that stay in its process group, which this turn owns. What the
/// agent's tools start is not in it: Claude Code and Codex both run each tool command as the
/// leader of its own session and process group, and `processes::Watch` follows those. The
/// leader stays unreaped until `stop` has finished signalling: its zombie keeps its pid, which
/// is also the group id, from being reused, so the signals can only reach this turn's group.
struct Process {
    child: Child,
    status: Option<ExitStatus>,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
impl Process {
    /// Whether the leader has exited, without reaping it.
    fn exited(&self) -> Result<bool> {
        if self.status.is_some() {
            return Ok(true);
        }
        exited_unreaped(&self.child)
    }
    /// Stops the provider's group, after the watcher's last look at it, and only then reaps
    /// the leader. Later calls return its status without signalling again.
    fn stop(&mut self) -> Result<ExitStatus> {
        if let Some(status) = self.status {
            return Ok(status);
        }
        processes::stop_provider_group(self.child.id() as i32, processes::look);
        let status = self.child.wait()?;
        self.status = Some(status);
        Ok(status)
    }
}
/// Whether `child` has exited, without reaping it: until it is reaped, neither its id nor its
/// group's can be given to another process.
fn exited_unreaped(child: &Child) -> Result<bool> {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    if unsafe { libc::waitid(libc::P_PID, child.id(), &mut info, options) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    #[cfg(target_os = "macos")]
    let pid = info.si_pid;
    #[cfg(not(target_os = "macos"))]
    let pid = unsafe { info.si_pid() };
    Ok(pid != 0)
}
/// The error a running turn stops with when its cancel flag is set. Callers recognise it by
/// type, so provider output with the same text cannot pass for it.
#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Turn interrupted; inspect changes before retrying")
    }
}
impl std::error::Error for Cancelled {}
/// Stops a cancelled turn, in any phase that waits.
fn check_running(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Cancelled.into());
    }
    Ok(())
}
/// Runs the provider to the end of its turn, sending `emit` every event and, when the turn ran
/// to an end of its own, `Finished` last. Whichever way it ends, the host hears of every
/// process the watcher saw before it hears of the end.
pub fn run(turn: Turn, cancel: Arc<AtomicBool>, mut emit: impl FnMut(ProviderEvent)) -> Result<()> {
    let (mut watch, mut desktop) = (None, None);
    let finished = run_turn(turn, cancel, &mut emit, &mut watch, &mut desktop);
    settle_desktop(desktop, &mut emit);
    if let Some(watch) = watch {
        // A turn that ended on its own may leave processes running, so those still exiting
        // with the provider get a moment first. A turn cut short has everything stopped.
        let seen = watch.finish(finished.is_ok());
        if !seen.is_empty() {
            emit(ProviderEvent::Processes(seen));
        }
    }
    emit(finished?);
    Ok(())
}
/// Tells the host why a full-desktop run's helper stopped the turn, when the human stopped it on
/// the screen, and then lets the helper quit. Read once the turn has ended, however it ended:
/// the helper stores its reason before it cancels the turn, so a turn its stop cut short always
/// ends as stopped, with the reason, never as failed.
fn settle_desktop(
    desktop: Option<desktop_helper::RunningHelper>,
    emit: &mut impl FnMut(ProviderEvent),
) {
    if let Some(reason) = desktop.as_ref().and_then(|helper| helper.take_stop()) {
        emit(ProviderEvent::StoppedOnScreen(reason));
    }
}
/// Sends the host what the watcher has seen of the run's tree since it was last asked.
fn report_seen(watching: &Watch, emit: &mut impl FnMut(ProviderEvent)) {
    let seen = watching.seen();
    if !seen.is_empty() {
        emit(ProviderEvent::Processes(seen));
    }
}
/// The turn itself. Returns its `Finished` event; `watch` is set once the provider has started.
fn run_turn(
    turn: Turn,
    cancel: Arc<AtomicBool>,
    emit: &mut impl FnMut(ProviderEvent),
    watch: &mut Option<Watch>,
    desktop: &mut Option<desktop_helper::RunningHelper>,
) -> Result<ProviderEvent> {
    let quota_account = if turn.session.provider == Provider::Claude {
        crate::runtime::claude_account(&turn.cwd).ok().flatten()
    } else {
        None
    };
    // A stop that lands before launch is a cancellation like any other.
    check_running(&cancel)?;
    let input = input(&turn)?;
    // An app run's test copy runs for the turn and is stopped with it, however it ends.
    let _target = match turn
        .evaluator
        .as_ref()
        .and_then(|launch| launch.app.as_ref())
    {
        Some(app) => Some(app_target::RunningTarget::start(
            app,
            app_target::SOCKET_WAIT,
            &cancel,
        )?),
        None => None,
    };
    // A full-desktop run's helper runs for the turn; `run` settles it once the turn has ended.
    *desktop = match turn
        .evaluator
        .as_ref()
        .and_then(|launch| launch.desktop.as_ref())
    {
        Some(launch) => Some(desktop_helper::RunningHelper::start(launch, &cancel)?),
        None => None,
    };
    let mut codex_compaction = match turn.kind {
        TurnKind::CodexCompaction { before } => Some(codex_compaction::Messages::new(before)),
        _ => None,
    };
    let mut cmd = command(&turn)?;
    if codex_compaction.is_none() {
        cmd.stdin(written_input(&input)?);
    }
    let mut process = Process {
        child: cmd.spawn().context("Could not start provider")?,
        status: None,
    };
    emit(ProviderEvent::Spawned {
        group: process.child.id(),
        started: processes::process_start(process.child.id() as i32),
    });
    let watching = watch.insert(Watch::start(process.child.id() as i32, &turn.run_id));
    // When a Codex compaction is out of time, counted from its process's start. It holds for
    // as long as the server runs, also once the server has closed its output.
    let deadline = codex_compaction
        .as_ref()
        .map(|_| Instant::now() + codex_compaction::limit());
    let out_of_time = || deadline.is_some_and(|deadline| Instant::now() >= deadline);
    // Codex's app-server exits when its input closes, so a compaction holds it open until its
    // outcome is read, writing it alongside reading output. The writer hands the input back
    // when it is done, and dropping its handle closes it. Any other run's input was written
    // before it started.
    let mut open_input = process.child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
            stdin
        })
    });
    // When a Codex server that has not exited by itself is stopped: a margin after its outcome
    // is read and its input closed, and at once when its time is up.
    let mut stop_at: Option<Instant> = None;
    let due = |at: Option<Instant>| at.is_some_and(|at| Instant::now() >= at);
    let errors =
        constrained::Errors::spawn(process.child.stderr.take().context("No provider stderr")?);
    let stdout = process.child.stdout.take().context("No provider stdout")?;
    let output = Output::spawn(stdout)?;
    let _stop_reading = StopReading(output.clone());
    let compaction = matches!(turn.kind, TurnKind::Compaction(_));
    let sort = matches!(turn.kind, TurnKind::Sort);
    // A sorting run's answer counts only after its start reported nothing to act with.
    let mut constrained = constrained::Run::new("sorting");
    let mut terminal = false;
    let mut failure = None;
    let mut usage = Value::Null;
    let mut requests = crate::telemetry::ClaudeRequests::default();
    let mut claude = ClaudeSteps::new(&turn.cwd);
    let mut codex = CodexSteps::new(&turn.cwd);
    // A Codex compaction's outcome has been read, or its time is up: nothing its server says
    // or exits with afterwards counts.
    let mut ended = false;
    // The exit is checked on every pass, so a leftover process writing to stdout cannot hide
    // it. Every event the reader accepted is handled; the reader decides when to stop.
    let mut exited = false;
    // An evaluator's model, once its provider has named it; Codex's thread, to find it by.
    let mut model_reported = false;
    let mut codex_thread: Option<String> = None;
    loop {
        check_running(&cancel)?;
        report_seen(watching, emit);
        if !ended && out_of_time() {
            failure = Some(codex_compaction::out_of_time());
            ended = true;
            stop_at = Some(Instant::now());
        }
        if !exited && (due(stop_at) || process.exited()?) {
            drop(open_input.take());
            // First, so the reader never waits for room while the group is being stopped.
            output.provider_exited();
            process.stop()?;
            exited = true;
        }
        let event = match output.next(Duration::from_millis(50)) {
            Next::Event(event) => event,
            Next::Waiting => continue,
            Next::Finished => break,
        };
        let value = match event {
            Ok(value) => value,
            // Stray output after the terminal result cannot change the turn's outcome.
            Err(_) if terminal || ended => continue,
            Err(error) => anyhow::bail!(error),
        };
        if let Some(messages) = &mut codex_compaction {
            if !ended && let Some(end) = messages.read(&value) {
                for record in end.records {
                    emit(ProviderEvent::Compaction(record));
                }
                failure = end.reported;
                ended = true;
                drop(open_input.take());
                stop_at = Some(Instant::now() + codex_compaction::EXIT_MARGIN);
            }
            continue;
        }
        // An evaluator's Codex names its model only in its session record, which it writes
        // once its turn has started, so it is looked for until it is found.
        if let Some(launch) = &turn.evaluator
            && turn.session.provider == Provider::Codex
            && !model_reported
        {
            if let Some(thread) = value["thread_id"].as_str() {
                codex_thread = Some(thread.to_owned());
            }
            if let Some(model) = codex_thread.as_deref().and_then(|t| launch.codex_model(t)) {
                model_reported = true;
                emit(ProviderEvent::Model(model.clone()));
                launch.check_model(&turn.profile, &model)?;
            }
        }
        // A call of a source's other tools stops the turn, and what the Assistant reads that
        // others wrote holds the rest of its turn to cards.
        if let Some(launch) = turn.held_to() {
            for call in tool_calls(turn.session.provider, &value) {
                launch.check_call(&call)?;
                if turn.conversation.is_some()
                    && let Some(read) = launch.others_text(&call)
                {
                    emit(ProviderEvent::ReadOthers(read));
                }
            }
        }
        match turn.session.provider {
            Provider::Codex => match value["type"].as_str().unwrap_or_default() {
                "thread.started" => {
                    if let Some(id) = value["thread_id"].as_str() {
                        emit(ProviderEvent::Session(id.into()));
                    }
                }
                "item.started" | "item.updated" | "item.completed" => {
                    if let Some(launch) = &turn.thread {
                        launch.check_codex_item(&value["item"])?;
                    }
                    if let Some(launch) = &turn.evaluator {
                        launch.check_codex_item(&value["item"])?;
                    }
                    codex
                        .event(&value)
                        .into_iter()
                        .for_each(|step| emit(ProviderEvent::Step(step)));
                }
                "turn.completed" => {
                    terminal = true;
                    if let Some(reply) = codex.reply() {
                        emit(ProviderEvent::Reply(reply));
                    }
                    usage = value["usage"].clone();
                    emit(ProviderEvent::Usage {
                        request_id: format!("turn:{}", turn.run_id),
                        model: Some(turn.profile.model.clone()),
                        usage: usage.clone(),
                        complete: true,
                    });
                }
                "turn.failed" | "error" => {
                    failure = Some(value.to_string());
                }
                _ => {}
            },
            Provider::Claude => match value["type"].as_str().unwrap_or_default() {
                // A compaction's requests are counted from its result record instead, and a
                // sorting run's too: its text could repeat a comment's.
                "stream_event" if !compaction && !sort => {
                    if let Some(event) = requests.event(&value) {
                        emit(event);
                    }
                    claude
                        .event(&value)
                        .into_iter()
                        .for_each(|step| emit(ProviderEvent::Step(step)));
                }
                "rate_limit_event" => {
                    if let Some(mut reading) = crate::telemetry::claude_quota(&value, now()) {
                        reading.account = quota_account.clone();
                        emit(ProviderEvent::Quota(reading));
                    }
                }
                // Anything a sorting run could act with ends it, and its answer with it.
                "system" if sort && value["subtype"] == "init" => {
                    constrained.event(&value)?;
                }
                "system" if value["subtype"] == "init" => {
                    if let Some(id) = value["session_id"].as_str() {
                        emit(ProviderEvent::Session(id.into()));
                    }
                    // A loop run that loads a claude.ai connector also loads the human's other
                    // servers: what its start offers that is not yet denied is recorded, and the
                    // run starts again with it denied, as the Assistant's turn does below.
                    if let Some(launch) = &turn.thread {
                        if launch.loads_connectors() {
                            let reported = launch.reported_by_claude(&value);
                            if !reported.is_empty() {
                                emit(ProviderEvent::SourceTools(reported));
                            }
                            let unseen = launch.unseen_by_claude(&value);
                            ensure!(
                                unseen.is_empty(),
                                "{NEW_SOURCE_TOOLS} ({})",
                                unseen.join(", ")
                            );
                        }
                        launch.check_claude_start(&value)?;
                    }
                    // What each source's server offers, so its other tools are denied by name
                    // from the next turn on. A compaction calls no tool.
                    if let Some(launch) = turn.held_to().filter(|_| !compaction) {
                        let reported = launch.reported_by_claude(&value);
                        if !reported.is_empty() {
                            emit(ProviderEvent::SourceTools(reported));
                        }
                        let unseen = launch.unseen_by_claude(&value);
                        ensure!(
                            unseen.is_empty(),
                            "{NEW_SOURCE_TOOLS} ({})",
                            unseen.join(", ")
                        );
                    }
                    // An evaluator has no workspace server to connect.
                    if let Some(launch) = &turn.evaluator {
                        launch.check_claude_start(&value)?;
                        if let Some(model) = value["model"].as_str() {
                            emit(ProviderEvent::Model(model.to_owned()));
                            launch.check_model(&turn.profile, model)?;
                        }
                        continue;
                    }
                    ensure!(
                        value["mcp_servers"]
                            .as_array()
                            .is_some_and(|servers| servers
                                .iter()
                                .any(|s| s["name"] == "agent_workspace"
                                    && s["status"] == "connected")),
                        "Workspace communication server did not connect: {} {}",
                        value["mcp_servers"],
                        value["mcp_server_errors"]
                    );
                }
                "system" if compaction && value["subtype"] == "status" => {
                    if let Some(result) = value["compact_result"].as_str() {
                        let status = if result == "success" {
                            Ok(())
                        } else {
                            Err(value["compact_error"].as_str().unwrap_or(result).to_owned())
                        };
                        emit(ProviderEvent::Compaction(CompactionRecord::Status(status)));
                    }
                }
                "system" if compaction && value["subtype"] == "compact_boundary" => {
                    let metadata = &value["compact_metadata"];
                    if let (Some(before), Some(after)) = (
                        metadata["pre_tokens"].as_u64(),
                        metadata["post_tokens"].as_u64(),
                    ) {
                        emit(ProviderEvent::Compaction(CompactionRecord::Boundary {
                            before,
                            after,
                        }));
                    }
                }
                // A compaction replays the summary as user records; they are not work steps. A
                // sorting run's steps are not kept: their text could repeat a comment's.
                "assistant" | "user" if !compaction && !sort => {
                    claude
                        .event(&value)
                        .into_iter()
                        .for_each(|step| emit(ProviderEvent::Step(step)));
                }
                "result" => {
                    terminal = true;
                    emit(ProviderEvent::ModelUsage(value["modelUsage"].clone()));
                    if compaction {
                        // The record's `usage` is zero for a compaction. These are Claude's
                        // totals for the session's whole life, kept as it reported them.
                        usage = json!({"modelUsage":value["modelUsage"],"total_cost_usd":value["total_cost_usd"]});
                    } else if sort {
                        if let Some(result) = constrained.event(&value)? {
                            usage = result.usage;
                            emit(ProviderEvent::Usage {
                                request_id: format!("turn:{}", turn.run_id),
                                model: Some(turn.profile.model.clone()),
                                usage: usage.clone(),
                                complete: true,
                            });
                            if let Some(answer) = result.answer {
                                emit(ProviderEvent::Reply(answer.to_string()));
                            }
                        }
                    } else {
                        usage = value["usage"].clone();
                        if value["is_error"] != true
                            && let Some(reply) = claude.reply(&value)
                        {
                            emit(ProviderEvent::Reply(reply));
                        }
                    }
                    if value["is_error"] == true && sort {
                        failure = Some(format!("The sorting run failed: {}", value["subtype"]));
                    } else if value["is_error"] == true {
                        failure = Some(
                            value["result"]
                                .as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| value.to_string()),
                        );
                    }
                }
                _ => {}
            },
        }
    }
    // A provider can close stdout and keep running; returning early drops `process`, which
    // stops its whole process group. A Codex server that does so can report no outcome any
    // more, and is stopped below when its time is up or its margin has passed.
    while !process.exited()? {
        check_running(&cancel)?;
        // What it starts meanwhile is recorded as it is seen, not when the turn ends.
        report_seen(watching, emit);
        if !ended && out_of_time() {
            failure = Some(codex_compaction::out_of_time());
            ended = true;
            break;
        }
        if due(stop_at) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // Stops the helpers in the provider's group that outlived it.
    let status = process.stop()?;
    let stderr = errors.finish();
    if !ended && (!status.success() || !terminal) && failure.is_none() {
        failure = Some(format!(
            "Provider exited without a successful terminal result ({status}). {}",
            stderr.chars().take(1500).collect::<String>()
        ));
    }
    Ok(ProviderEvent::Finished {
        error: failure,
        usage,
        cancelled: false,
    })
}

/// Drops terminal color and cursor sequences so provider errors read as plain text.
fn without_terminal_codes(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            plain.push(c);
            continue;
        }
        match chars.next() {
            // Control sequence: parameters, then one final byte in @..~.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // Operating system command, such as a hyperlink, ended by BEL or ESC \.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next() == Some('\\')) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    // Linux lets a group of zombies be signalled; macOS answers EPERM.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_leader_stays_unreaped_until_its_group_has_been_signalled() {
        let mut process = Process {
            child: ProcessCommand::new("/bin/sh")
                .args(["-c", "exit 3"])
                .process_group(0)
                .spawn()
                .unwrap(),
            status: None,
        };
        let group = process.child.id() as i32;
        let deadline = Instant::now() + Duration::from_secs(5);
        while !process.exited().unwrap() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        // Seeing the exit does not reap: the zombie still holds the group id.
        assert!(process.exited().unwrap());
        assert_eq!(unsafe { libc::killpg(group, 0) }, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EPERM)
        );
        assert_eq!(process.stop().unwrap().code(), Some(3));
        // Reaped: the group id is free for reuse, and stopping again signals nothing. Under
        // load the kernel takes a moment after the reap to let go of the group.
        let gone = || {
            let probe = unsafe { libc::killpg(group, 0) };
            (probe, std::io::Error::last_os_error().raw_os_error())
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while gone() != (-1, Some(libc::ESRCH)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(gone(), (-1, Some(libc::ESRCH)));
        assert_eq!(process.stop().unwrap().code(), Some(3));
    }

    #[test]
    fn claude_cannot_open_its_own_worktrees() {
        let turn = Turn {
            run_id: new_id(),
            kind: TurnKind::Prompt,
            session: Session {
                id: new_id(),
                project_id: new_id(),
                parent_id: None,
                repository_id: None,
                name: "Implementer".into(),
                role: Role::Implementer,
                provider: Provider::Claude,
                status: Status::Ready,
                archived: false,
                owner: None,
            },
            profile: ModelProfile {
                provider: Provider::Claude,
                model: "opus".into(),
                effort: "medium".into(),
            },
            provider_session: None,
            cwd: PathBuf::from("/tmp"),
            scratch: None,
            prompt: String::new(),
            attachments: vec![],
            socket: PathBuf::new(),
            token: String::new(),
            helper: PathBuf::new(),
            instructions: String::new(),
            thread: None,
            evaluator: None,
            conversation: None,
            sources: SourceLaunch::default(),
            push_branch: None,
        };
        let mut cmd = ProcessCommand::new("claude");
        configure(&mut cmd, &turn, &[]);
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
        let denied = args.iter().position(|a| a == "--disallowedTools").unwrap();
        assert_eq!(args[denied + 1], "EnterWorktree,ExitWorktree");
        assert!(args.iter().any(|a| a == "--allowedTools"));
    }

    #[test]
    fn a_resumed_turn_is_sent_the_instructions_it_was_built_with() {
        let mut claude = turn(Provider::Claude, Some("earlier"), vec![]);
        claude.instructions = "Changed instructions".into();
        let mut cmd = ProcessCommand::new("claude");
        configure(&mut cmd, &claude, &[]);
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
        let after = |flag: &str| &args[args.iter().position(|a| a == flag).unwrap() + 1];
        assert_eq!(after("--append-system-prompt"), "Changed instructions");
        assert_eq!(after("--system-prompt-snapshot"), "off");
        let mut codex = turn(Provider::Codex, Some("earlier"), vec![]);
        codex.instructions = "Changed instructions".into();
        let mut cmd = ProcessCommand::new("codex");
        configure(&mut cmd, &codex, &[]);
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
        assert!(args.contains(&r#"developer_instructions="Changed instructions""#.into()));
    }

    #[test]
    fn the_sorting_run_gets_the_keeper_core_and_no_skill() {
        assert!(keeper::SORTING.starts_with(core(Role::Keeper)));
        for line in skills::stock(Skill::KeepingAPr)
            .lines()
            .filter(|l| !l.is_empty())
        {
            assert!(!keeper::SORTING.contains(line), "{line}");
        }
    }

    #[test]
    fn a_merge_run_that_hangs_starts_with_tools_or_ends_without_an_answer_returns_nothing() {
        let init = |tools: &str| {
            format!(
                "print(json.dumps({{'type': 'system', 'subtype': 'init', 'tools': {tools}, 'mcp_servers': []}}), flush=True)"
            )
        };
        let result = "print(json.dumps({'type': 'result', 'subtype': 'success', 'is_error': False, 'structured_output': {'passages': []}, 'usage': {}}), flush=True)";
        let cases = [
            (
                format!("{}\ntime.sleep(30)", init("['StructuredOutput']")),
                "The model took too long to answer, so the run was stopped.",
            ),
            (
                format!("{}\n{result}", init("['StructuredOutput', 'Bash']")),
                r#"The merge run started with tools ["StructuredOutput","Bash"] and MCP servers []."#,
            ),
            (
                "print('Not signed in', file=sys.stderr); sys.exit(1)".into(),
                "Claude ended without an answer (exit status: 1). Not signed in",
            ),
            (
                "print('x' * (3 * 1024 * 1024), flush=True)".into(),
                "Provider event exceeds bound",
            ),
        ];
        let profile = ModelProfile {
            provider: Provider::Claude,
            model: "haiku".into(),
            effort: "low".into(),
        };
        for (body, error) in cases {
            let scratch = tempfile::tempdir().unwrap();
            let claude = scratch.path().join("claude");
            let script = format!("#!/usr/bin/env python3\nimport json, sys, time\n{body}\n");
            fs::write(&claude, script).unwrap();
            fs::set_permissions(&claude, std::os::unix::fs::PermissionsExt::from_mode(0o755))
                .unwrap();
            let limit = Duration::from_secs(2);
            let started = Instant::now();
            let failed = merge_run(&claude, &profile, b"{}".to_vec(), limit)
                .err()
                .unwrap();
            assert_eq!(failed.to_string(), error);
            assert!(started.elapsed() < Duration::from_secs(10));
        }
    }

    #[test]
    fn a_ticket_turn_has_its_scratch_folder_as_tmpdir() {
        let tmpdir = |turn: &Turn| {
            let mut cmd = ProcessCommand::new("claude");
            configure(&mut cmd, turn, &[]);
            cmd.get_envs()
                .find(|(name, _)| *name == "TMPDIR")
                .and_then(|(_, value)| value.map(PathBuf::from))
        };
        let scratch = PathBuf::from("/var/folders/T/wiffletree-1/scratch/ticket");
        let ticket = Turn {
            scratch: Some(scratch.clone()),
            ..turn(Provider::Claude, None, vec![])
        };
        assert_eq!(tmpdir(&ticket), Some(scratch));
        assert_eq!(tmpdir(&turn(Provider::Claude, None, vec![])), None);
    }

    #[test]
    fn a_sorting_run_has_no_tools_no_workspace_and_no_earlier_conversation() {
        let sort = Turn {
            kind: TurnKind::Sort,
            ..turn(Provider::Claude, Some("earlier"), vec![])
        };
        let mut cmd = ProcessCommand::new("claude");
        configure(&mut cmd, &sort, &[]);
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into()).collect();
        let after = |flag: &str| {
            let at = args.iter().position(|a| a == flag).unwrap();
            args[at + 1].clone()
        };
        assert_eq!(after("--tools"), "");
        assert_eq!(after("--json-schema"), keeper::ANSWER_SCHEMA);
        assert_eq!(after("--settings"), r#"{"disableAllHooks":true}"#);
        assert_eq!(after("--system-prompt"), keeper::SORTING);
        assert_eq!(after("--model"), "m");
        for flag in ["-p", "--strict-mcp-config", "--no-session-persistence"] {
            assert!(args.iter().any(|a| a == flag), "{flag}");
        }
        for absent in [
            "--mcp-config",
            "--allowedTools",
            "--dangerously-skip-permissions",
            "--resume",
            "--append-system-prompt",
            "earlier",
        ] {
            assert!(!args.iter().any(|a| a == absent), "{absent}");
        }
        // The workspace's socket and token are taken out of the environment it inherits.
        let envs: Vec<_> = cmd.get_envs().collect();
        for name in ["WORKSPACE_SOCKET", "WORKSPACE_TOKEN"] {
            assert!(envs.contains(&(std::ffi::OsStr::new(name), None)), "{name}");
        }
        let codex = Turn {
            kind: TurnKind::Sort,
            ..turn(Provider::Codex, None, vec![])
        };
        let refused = command(&codex).unwrap_err().to_string();
        assert!(
            refused.starts_with("Only Claude can sort comments"),
            "{refused}"
        );
    }

    pub(super) fn turn(
        provider: Provider,
        resume: Option<&str>,
        attachments: Vec<Attachment>,
    ) -> Turn {
        Turn {
            run_id: "run".into(),
            kind: TurnKind::Prompt,
            session: Session {
                id: "s".into(),
                project_id: "p".into(),
                parent_id: None,
                repository_id: None,
                name: "Main".into(),
                role: Role::ProjectOrchestrator,
                provider,
                status: Status::Ready,
                archived: false,
                owner: None,
            },
            profile: ModelProfile {
                provider,
                model: "m".into(),
                effort: "high".into(),
            },
            provider_session: resume.map(str::to_owned),
            cwd: "/tmp".into(),
            scratch: None,
            prompt: "Look".into(),
            attachments,
            socket: "/tmp/socket".into(),
            token: "t".into(),
            helper: "/tmp/helper".into(),
            instructions: skill(Role::ProjectOrchestrator),
            thread: None,
            evaluator: None,
            conversation: None,
            sources: SourceLaunch::default(),
            push_branch: None,
        }
    }

    /// A stored screenshot and a text file, as delivered with one message.
    fn attachments(dir: &Path) -> Vec<Attachment> {
        let shot = dir.join("shot.png");
        fs::write(&shot, b"\x89PNG\r\n\x1a\nimage").unwrap();
        vec![
            Attachment {
                path: shot,
                size: 13,
                image: Some(ImageFormat::Png),
            },
            Attachment {
                path: dir.join("notes.txt"),
                size: 5,
                image: None,
            },
        ]
    }

    fn arguments(turn: &Turn) -> Vec<String> {
        let mut cmd = ProcessCommand::new("provider");
        configure(&mut cmd, turn, &[]);
        cmd.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_prompt_lists_every_attachment_path() {
        let dir = tempfile::tempdir().unwrap();
        let list = attachment_list(&attachments(dir.path()));
        assert_eq!(
            list,
            format!(
                "\n\nAttached files (read-only copies):\n- {}\n- {}",
                dir.path().join("shot.png").display(),
                dir.path().join("notes.txt").display()
            )
        );
        assert_eq!(attachment_list(&[]), "");
    }

    #[test]
    fn codex_attaches_images_before_resuming_from_stdin() {
        let dir = tempfile::tempdir().unwrap();
        let turn = turn(Provider::Codex, Some("thread"), attachments(dir.path()));
        let args = arguments(&turn);
        let image = format!("--image={}", dir.path().join("shot.png").display());
        assert_eq!(
            &args[args.len() - 4..],
            [image, "resume".into(), "thread".into(), "-".into()]
        );
        assert!(!args.iter().any(|a| a.contains("notes.txt")));
        assert_eq!(input(&turn).unwrap(), b"Look");
    }

    #[test]
    fn claude_sends_images_as_stream_json_content() {
        let dir = tempfile::tempdir().unwrap();
        let turn = turn(Provider::Claude, Some("session"), attachments(dir.path()));
        let args = arguments(&turn);
        let format = args.iter().position(|a| a == "--input-format").unwrap();
        assert_eq!(args[format + 1], "stream-json");
        let denied = args.iter().position(|a| a == "--disallowedTools").unwrap();
        assert_eq!(args[denied + 1], "EnterWorktree,ExitWorktree");
        assert_eq!(&args[args.len() - 2..], ["--resume", "session"]);
        let line = input(&turn).unwrap();
        assert_eq!(line.last(), Some(&b'\n'));
        let message: Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(
            message,
            json!({"type":"user","message":{"role":"user","content":[
                {"type":"text","text":"Look"},
                {"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw0KGgppbWFnZQ=="}}
            ]}})
        );
    }

    #[test]
    fn a_compaction_sends_the_bare_command_with_a_turns_arguments() {
        let mut compaction = turn(Provider::Claude, Some("session"), vec![]);
        compaction.kind = TurnKind::Compaction(None);
        assert_eq!(input(&compaction).unwrap(), b"/compact");
        compaction.kind = TurnKind::Compaction(Some("the failing test names".into()));
        assert_eq!(
            input(&compaction).unwrap(),
            b"/compact the failing test names"
        );
        // Everything but the input is a turn's, so the summary request shares its prefix.
        let args = arguments(&compaction);
        assert_eq!(
            args,
            arguments(&turn(Provider::Claude, Some("session"), vec![]))
        );
        let after = |flag: &str| &args[args.iter().position(|a| a == flag).unwrap() + 1];
        assert_eq!(after("--resume"), "session");
        assert_eq!(after("--model"), "m");
        assert!(after("--mcp-config").contains("agent_workspace"));
        assert!(!args.iter().any(|a| a == "--input-format"));
    }

    fn mixpanel() -> SourceLaunch {
        let mut sources = SourceLaunch::default();
        let (reads, acts) = (["get_events".into()], ["create_dashboard".into()]);
        let definition = json!({"type":"http","url":"https://mixpanel.example/mcp"});
        sources.add("mixpanel", definition, &reads, &acts);
        sources
    }

    #[test]
    fn a_project_agents_claude_gets_its_sources_strictly_and_none_changes_nothing() {
        let after = |args: &[String], flag: &str| {
            args[args.iter().position(|a| a == flag).unwrap() + 1].clone()
        };
        let servers = |args: &[String]| -> Value {
            let config: Value = serde_json::from_str(&after(args, "--mcp-config")).unwrap();
            config["mcpServers"].clone()
        };
        let mut turn = turn(Provider::Claude, Some("earlier"), vec![]);
        let none = arguments(&turn);
        assert_eq!(
            servers(&none),
            json!({"agent_workspace":{"command":"/tmp/helper","args":["agent-mcp","project_orchestrator"]}})
        );
        assert_eq!(
            after(&none, "--disallowedTools"),
            "EnterWorktree,ExitWorktree"
        );
        assert!(!none.iter().any(|a| a == "--settings"));

        // The same session resumed once its Space lists sources.
        turn.sources = mixpanel();
        (turn.sources).add(
            "local",
            json!({"command":"local-mcp"}),
            &["list".into()],
            &[],
        );
        let with = arguments(&turn);
        assert!(with.iter().any(|a| a == "--strict-mcp-config"));
        assert_eq!(after(&with, "--resume"), "earlier");
        let given = servers(&with);
        assert_eq!(given["agent_workspace"], servers(&none)["agent_workspace"]);
        assert_eq!(given["mixpanel"]["url"], "https://mixpanel.example/mcp");
        assert_eq!(
            given["local"]["args"],
            json!(["mcp-filter", "[\"list\"]", "local-mcp"])
        );
        let denied = after(&with, "--disallowedTools");
        for tool in [
            "EnterWorktree",
            "ReadMcpResourceDirTool",
            "mcp__mixpanel__create_dashboard",
        ] {
            assert!(denied.split(',').any(|d| d == tool), "{tool}");
        }
        assert!(after(&with, "--settings").contains("source-check"));

        // And once it lists none again, the arguments are as they were.
        turn.sources = SourceLaunch::default();
        assert_eq!(arguments(&turn), none);
    }

    #[test]
    fn a_codex_compaction_starts_the_app_server_with_a_turns_overrides_and_no_prompt() {
        let listed = codex_servers::parsed(
            br#"[{"name":"notes","transport":{"command":"n"}},{"name":"mixpanel","transport":{"url":"https://m.example"}}]"#,
        )
        .unwrap();
        let arguments = |turn: &Turn| -> Vec<String> {
            let mut cmd = ProcessCommand::new("codex");
            configure(&mut cmd, turn, &listed);
            cmd.get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let turn = turn(Provider::Codex, Some("thread"), vec![]);
        let mut compaction = self::turn(Provider::Codex, Some("thread"), vec![]);
        compaction.kind = TurnKind::CodexCompaction { before: None };
        let overrides = |turn: &Turn| -> Vec<String> {
            let args = arguments(turn);
            let pairs = args.iter().zip(args.iter().skip(1));
            let values = pairs.filter(|(flag, _)| *flag == "-c");
            values.map(|(_, value)| value.clone()).collect()
        };
        let args = arguments(&compaction);
        // The reasoning effort, the role instructions, the tool servers and the shell setting
        // are a turn's own, so the summary request shares the turns' prefix.
        let shared = overrides(&turn);
        assert_eq!(overrides(&compaction), shared);
        // As Codex applies them: in order, each replacing whatever the same key held before it.
        let mut settings = toml::Table::new();
        for value in &shared {
            let mut given = &toml::Value::Table(value.parse().unwrap());
            let mut table = &mut settings;
            let path: Vec<&str> = value.split_once('=').unwrap().0.split('.').collect();
            let (last, parents) = path.split_last().unwrap();
            for key in parents {
                given = &given[*key];
                table = (table.entry(*key))
                    .or_insert(toml::Table::new().into())
                    .as_table_mut()
                    .unwrap();
            }
            table.insert((*last).into(), given[*last].clone());
        }
        let mut names: Vec<&String> = settings.keys().collect();
        names.sort();
        assert_eq!(
            names,
            [
                "allow_login_shell",
                "developer_instructions",
                "features",
                "mcp_servers",
                "model_reasoning_effort",
            ]
        );
        assert_eq!(settings["features"]["apps"].as_bool(), Some(false));
        let servers = settings["mcp_servers"].as_table().unwrap();
        assert_eq!(servers.len(), 3);
        assert_eq!(servers["notes"]["enabled"].as_bool(), Some(false));
        assert_eq!(servers["mixpanel"]["enabled"].as_bool(), Some(false));
        let workspace = &servers["agent_workspace"];
        assert_eq!(workspace["required"].as_bool(), Some(true));
        assert!(workspace.get("enabled").is_none());
        // Nothing else: `exec`'s flags are not the app-server's, and there is no prompt.
        assert_eq!(args[0], "app-server");
        assert_eq!(args.len(), 1 + 2 * shared.len());
        for exec_only in ["exec", "resume", "thread", "-", "-m", "--json"] {
            assert!(!args.iter().any(|a| a == exec_only), "{exec_only}");
        }
    }

    #[test]
    fn a_codex_compaction_writes_four_requests_and_resumes_the_thread_as_a_turn_runs_it() {
        let mut compaction = turn(Provider::Codex, Some("thread"), vec![]);
        compaction.kind = TurnKind::CodexCompaction { before: None };
        let written = String::from_utf8(input(&compaction).unwrap()).unwrap();
        assert!(written.ends_with('\n'));
        let lines: Vec<Value> = written
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(
            (&lines[0]["id"], &lines[0]["method"]),
            (&json!(1), &json!("initialize"))
        );
        assert_eq!(lines[0]["params"]["clientInfo"]["name"], "wiffletree");
        assert_eq!(lines[1], json!({"method":"initialized"}));
        assert_eq!(
            lines[2],
            json!({"id":2,"method":"thread/resume","params":{
                "threadId":"thread",
                "cwd":"/tmp",
                "model":"m",
                "sandbox":"danger-full-access",
                "approvalPolicy":"never",
                "excludeTurns":true,
            }})
        );
        assert_eq!(
            lines[3],
            json!({"id":3,"method":"thread/compact/start","params":{"threadId":"thread"}})
        );
        // An agent that has run no turn has no thread to compact.
        compaction.provider_session = None;
        assert!(input(&compaction).is_err());
    }

    #[test]
    fn codex_gets_comma_free_image_paths_while_the_prompt_keeps_the_originals() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = attachments(dir.path());
        files[0].path = dir.path().join("odd,shot.png");
        let mut turn = turn(Provider::Codex, None, files);
        turn.prompt = attachment_list(&turn.attachments);
        let args = arguments(&turn);
        let image = format!("--image={}", dir.path().join(".codex-0.png").display());
        assert_eq!(&args[args.len() - 2..], [image, "-".into()]);
        assert!(
            !args
                .iter()
                .any(|a| a.contains(',') && a.starts_with("--image"))
        );
        assert!(turn.prompt.contains("odd,shot.png"));
    }

    #[test]
    fn a_batched_turn_keeps_each_messages_codex_image_paths() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut files = attachments(first.path());
        files[0].path = first.path().join("odd,shot.png");
        let mut later = attachments(second.path());
        later.swap(0, 1);
        later[1].path = second.path().join("odd,shot.png");
        files.extend(later);
        let args = arguments(&turn(Provider::Codex, None, files));
        let images = [
            first.path().join(".codex-0.png"),
            second.path().join(".codex-1.png"),
        ]
        .map(|path| format!("--image={}", path.display()));
        assert_eq!(&args[args.len() - 3..args.len() - 1], images);
    }

    #[test]
    fn codex_shells_keep_the_guard_first_on_path_in_turns_compactions_and_the_conversation() {
        let mut compaction = turn(Provider::Codex, Some("thread"), vec![]);
        compaction.kind = TurnKind::CodexCompaction { before: None };
        // The Assistant's conversation launches its own way, and keeps the guard first too.
        let mut conversation = turn(Provider::Codex, None, vec![]);
        conversation.session.role = Role::Conversation;
        conversation.conversation = Some(SourceLaunch::default());
        for turn in [
            turn(Provider::Codex, None, vec![]),
            compaction,
            conversation,
        ] {
            let args = arguments(&turn);
            let at = args.iter().position(|a| a == "allow_login_shell=false");
            assert!(at.is_some_and(|at| args[at - 1] == "-c"), "{args:?}");
        }
    }

    #[test]
    fn turns_without_images_keep_plain_text_input() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = attachments(dir.path());
        files.remove(0);
        for provider in [Provider::Claude, Provider::Codex] {
            let turn = turn(provider, None, files.clone());
            let args = arguments(&turn);
            assert!(
                !args
                    .iter()
                    .any(|a| a == "--input-format" || a.starts_with("--image"))
            );
            assert_eq!(input(&turn).unwrap(), b"Look");
        }
    }

    #[test]
    fn providers_and_the_tool_commands_they_start_run_at_low_priority() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("provider");
        // The provider prints its own niceness, then starts a tool command the way a Bash tool
        // does, leading its own process group, which prints its pid, group, niceness and
        // thread caps.
        fs::write(
            &script,
            "#!/bin/bash\nps -o nice= -p $$\nset -m\nsh -c 'echo $(ps -o pid=,pgid=,nice= -p $$) $CARGO_BUILD_JOBS $NEXTEST_TEST_THREADS' &\nwait\n",
        )
        .unwrap();
        // A cap the test's own environment sets, as `NEXTEST_TEST_THREADS` may, is passed on.
        let cap = |name| std::env::var(name).unwrap_or(crate::runtime::agent_threads().to_string());
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        // The provider runs at the agent niceness, or at this process's own when that is
        // already nicer, since a process cannot lower its niceness.
        // SAFETY: `getpriority` reads this process's niceness.
        let own_niceness = unsafe { libc::getpriority(libc::PRIO_PROCESS as _, 0) };
        let expected_niceness = own_niceness.max(crate::runtime::AGENT_NICENESS).to_string();
        for provider in [Provider::Claude, Provider::Codex] {
            let mut cmd = low_priority(&script);
            configure(&mut cmd, &turn(provider, None, vec![]), &[]);
            let output = cmd.stdin(Stdio::null()).output().unwrap();
            let output = String::from_utf8(output.stdout).unwrap();
            let lines: Vec<Vec<&str>> = output
                .lines()
                .map(|line| line.split_whitespace().collect())
                .collect();
            let [own, tool] = lines.as_slice() else {
                panic!("{provider:?}: {output}");
            };
            let [pid, group, tool, jobs, test_threads] = tool.as_slice() else {
                panic!("{provider:?}: {output}");
            };
            assert_eq!(own.as_slice(), [expected_niceness.as_str()], "{provider:?}");
            assert_eq!(
                pid, group,
                "{provider:?}: the tool command leads its own group"
            );
            assert_eq!(*tool, expected_niceness, "{provider:?}");
            assert_eq!(*jobs, cap("CARGO_BUILD_JOBS"), "{provider:?}");
            assert_eq!(*test_threads, cap("NEXTEST_TEST_THREADS"), "{provider:?}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_processes_a_providers_tool_command_starts_run_at_utility_qos() {
        use std::os::unix::fs::PermissionsExt;
        const QOS_CLASS_UTILITY: &str = "17";
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("provider");
        // The provider starts a tool command leading its own process group, as a Bash tool
        // does, and that command starts a program, as Cargo starts rustc, which prints its QoS.
        let qos = "import ctypes; print(ctypes.CDLL(None).qos_class_self())";
        fs::write(
            &script,
            format!("#!/bin/bash\nset -m\nsh -c 'python3 -c \"{qos}\"' &\nwait\n"),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let mut cmd = low_priority(&script);
        configure(&mut cmd, &turn(Provider::Claude, None, vec![]), &[]);
        let output = cmd.stdin(Stdio::null()).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let qos = String::from_utf8(output.stdout).unwrap();
        assert_eq!(qos.trim(), QOS_CLASS_UTILITY);
    }

    /// A stand-in provider that prints the descriptors it holds, one per line. `ls` lists its
    /// own table: everything the provider passed on, plus those it opens to read `/dev/fd`,
    /// two on macOS and one on Linux.
    fn descriptor_lister(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("provider");
        fs::write(&script, "#!/bin/sh\nexec /bin/ls /dev/fd\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    #[test]
    fn providers_started_together_hold_only_their_own_descriptors() {
        const PROVIDERS: usize = 8;
        const ROUNDS: usize = 25;
        let dir = tempfile::tempdir().unwrap();
        let script = descriptor_lister(dir.path());
        let turn = turn(Provider::Claude, None, vec![]);
        // Every round starts all of them at once. Nothing may panic between two waits, or the
        // others would wait for it forever.
        let together = std::sync::Barrier::new(PROVIDERS + 1);
        let (outputs, git) = std::thread::scope(|scope| {
            let providers: Vec<_> = (0..PROVIDERS)
                .map(|_| {
                    scope.spawn(|| {
                        let mut outputs = vec![];
                        for _ in 0..ROUNDS {
                            let mut cmd = low_priority(&script);
                            configure(&mut cmd, &turn, &[]);
                            together.wait();
                            // Waiting for the output reaps the child, which exits on its own.
                            outputs.push(cmd.spawn().and_then(|child| child.wait_with_output()));
                        }
                        outputs
                    })
                })
                .collect();
            // Git queries make and close pipes of their own at the same moments.
            let git = scope.spawn(|| {
                let mut answers = vec![];
                for _ in 0..ROUNDS {
                    let mut git = ProcessCommand::new("git");
                    git.arg("--version");
                    together.wait();
                    let timeout = Duration::from_secs(30);
                    answers.push(crate::runtime::bounded_output(git, timeout, None));
                }
                answers
            });
            let outputs: Vec<_> = providers
                .into_iter()
                .flat_map(|provider| provider.join().unwrap())
                .collect();
            (outputs, git.join().unwrap())
        });
        for answer in git {
            assert!(answer.unwrap().0.success());
        }
        let held: Vec<_> = outputs
            .into_iter()
            .map(|output| String::from_utf8(output.unwrap().stdout).unwrap())
            .collect();
        assert_eq!(held.len(), PROVIDERS * ROUNDS);
        let own = if cfg!(target_os = "macos") {
            "0\n1\n2\n3\n4\n"
        } else {
            "0\n1\n2\n3\n"
        };
        let leaked: Vec<_> = held.iter().filter(|held| *held != own).collect();
        assert!(
            leaked.is_empty(),
            "{} of {} providers held descriptors they were not given: {leaked:?}",
            leaked.len(),
            held.len()
        );
    }

    #[test]
    fn provider_errors_lose_terminal_codes() {
        let traceback = "\x1b[35mFile\x1b[0m \x1b[1;31mKeyError\x1b[0m: \x1b]8;;https://x.invalid\x1b\\link\x1b]8;;\x07 done";
        assert_eq!(
            without_terminal_codes(traceback),
            "File KeyError: link done"
        );
    }
}
