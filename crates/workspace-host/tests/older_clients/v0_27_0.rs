//! What v0.27.0's client decodes strictly of the answers a client that does not list `councils`
//! is sent: its roles, skills and Who runs what jobs, and the fields on the way to them, copied
//! from its `workspace-core`. Serde skips every other field, as v0.27.0's own types skip what
//! they don't know; the rest of its types read this host's answers whole. Never bring them up to
//! date.
#![allow(dead_code, clippy::enum_variant_names)]
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    ProjectOrchestrator,
    TaskOrchestrator,
    Implementer,
    Tester,
    Reviewer,
    Maintenance,
    Keeper,
    Assistant,
    JobRun,
    Compiler,
    Evaluator,
    Conversation,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Skill {
    Coordinating,
    Implementing,
    Reviewing,
    KeepingAPr,
    Assisting,
}
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Job {
    Coordinator,
    Implementer,
    Tester,
    Verifier {
        focus: String,
    },
    Keeper,
    Assistant,
    #[serde(rename = "router")]
    RetiredRouter,
    Job,
    Compiler,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Codex,
    Claude,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ready,
    Working,
    Blocked,
    Done,
    Paused,
    Disconnected,
}
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum SessionOwner {
    Project(String),
    Space(String),
    Brain(String),
    Install,
}
#[derive(Debug, Deserialize)]
pub struct Session {
    pub id: String,
    pub project_id: String,
    pub parent_id: Option<String>,
    pub repository_id: Option<String>,
    pub name: String,
    pub role: Role,
    pub provider: Provider,
    pub status: Status,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub owner: Option<SessionOwner>,
}

#[derive(Debug, Deserialize)]
pub struct JobRow {
    pub job: Job,
}
#[derive(Debug, Deserialize)]
pub struct ModelSelection {
    pub revision: u64,
    #[serde(default)]
    pub jobs: Vec<JobRow>,
}
#[derive(Debug, Deserialize)]
pub struct SkillState {
    pub skill: Skill,
}
#[derive(Debug, Deserialize)]
pub struct Snapshot {
    pub sessions: Vec<Session>,
    #[serde(default)]
    pub model_selection: Option<ModelSelection>,
    #[serde(default)]
    pub skills: Vec<SkillState>,
}
#[derive(Debug, Deserialize)]
pub struct Archive {
    pub sessions: Vec<Session>,
}
#[derive(Debug, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ArchiveOutcome {
    Archived { affected: Vec<Session> },
    UncommittedWork {},
}

#[derive(Debug, Deserialize)]
pub struct SpaceModelSettings {
    pub rows: Vec<JobRow>,
}
#[derive(Debug, Deserialize)]
pub struct Addition {
    #[serde(default)]
    pub skill: Option<Skill>,
}
/// Its `Resolved<JobRow>` is flattened into it.
#[derive(Debug, Deserialize)]
pub struct ResolvedRow {
    pub job: Job,
    pub value: JobRow,
}
#[derive(Debug, Deserialize)]
pub struct EffectiveSettings {
    pub additions: Vec<Addition>,
    #[serde(default)]
    pub models: Vec<ResolvedRow>,
    #[serde(default)]
    pub small_models: Vec<ResolvedRow>,
}
#[derive(Debug, Deserialize)]
pub struct Behavior {
    pub skill: Skill,
}

#[derive(Debug, Deserialize)]
pub struct AgentFiles {
    pub role: Role,
}
#[derive(Debug, Deserialize)]
pub struct TicketFiles {
    pub agents: Vec<AgentFiles>,
}
