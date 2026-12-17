//! What a paired Control device may ask while Require Face ID for Control is on and its
//! connection is not checked, command by command, as section 12 of the contract lists it.
use workspace_core::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// Reads of what the host holds, which every device may make.
    Read,
    /// `ListFolder`, which an unchecked connection is answered as View only is.
    ListFolder,
    /// Only on a checked connection, or from an exempt device.
    Check,
    /// Terminal's, which has rules of its own.
    Terminal,
    /// Face ID's own.
    Control,
    /// Only the host's own.
    Refused,
}

/// The class each command belongs to. Every command is named, so a new one does not compile until
/// someone chooses. Reads are an allow-list: when in doubt, a command is `Check`.
pub(crate) fn control_class(command: &Command) -> Class {
    match command {
        Command::Snapshot
        | Command::Archive
        | Command::Quotas
        | Command::Usage { .. }
        | Command::Messages { .. }
        | Command::Steps { .. }
        | Command::Files { .. }
        | Command::Progress { .. }
        | Command::RunSummaries { .. }
        | Command::Logs { .. }
        | Command::Activity { .. }
        | Command::GitHistory { .. }
        | Command::Settings
        | Command::DiskUse
        | Command::ComparePausedFile { .. }
        | Command::SkillHistory { .. }
        | Command::CouncilHistory { .. }
        | Command::SkillMergeReview { .. }
        | Command::BehaviorCatalog
        | Command::LayerValues { .. }
        | Command::SpaceModels { .. }
        | Command::EffectiveSettings { .. }
        | Command::SkillStockChanges { .. }
        | Command::LeftoverWorktrees
        | Command::Processes { .. }
        | Command::Subscribe { .. }
        | Command::Ping
        | Command::CoreInstructions
        | Command::NewProjectDefaults { .. }
        | Command::SuggestRepositorySpace { .. }
        | Command::RepositorySuggestions
        | Command::Brains
        | Command::BrainLogs { .. }
        | Command::BrainNotes { .. }
        | Command::BrainNote { .. }
        | Command::BrainConflicts { .. }
        | Command::BrainStatus { .. }
        | Command::BrainCompileRuns { .. }
        | Command::SearchBrain { .. }
        | Command::OriginBranches { .. }
        | Command::Issues { .. }
        | Command::Issue { .. }
        | Command::IssueProjectDefaults { .. }
        | Command::SearchThreads { .. }
        | Command::ConversationCards
        | Command::Proposals { .. }
        | Command::Evaluations { .. }
        | Command::ResolvePaths { .. }
        | Command::ReadFile { .. } => Class::Read,
        Command::ListFolder { .. } => Class::ListFolder,
        // Reads that reach further: they start a provider, ask GitHub or look where they are told.
        Command::InspectProvider { .. }
        | Command::MeasureContext { .. }
        | Command::CheckSettingsRepository { .. }
        | Command::CheckStorageRepository { .. }
        | Command::CheckStorageMove { .. }
        | Command::SpaceStorage { .. }
        | Command::IssuePeople { .. }
        | Command::DiscoverRepositories { .. }
        // Messages, answers and approvals.
        | Command::Send { .. }
        | Command::SendToAssistant { .. }
        | Command::ResolveAttention { .. }
        | Command::DismissAttention { .. }
        | Command::AnswerDecision { .. }
        | Command::DismissDecision { .. }
        | Command::ApplyProposal { .. }
        | Command::DiscardProposal { .. }
        | Command::ApplyLoopCard { .. }
        | Command::DeclineLoopCard { .. }
        | Command::UndoLoopChange { .. }
        | Command::RunAction { .. }
        | Command::DeclineAction { .. }
        | Command::ApproveJobOutput { .. }
        | Command::MoveRoutedMessage { .. }
        | Command::DismissThreadCard { .. }
        | Command::UploadAttachment { .. }
        | Command::RuleConflict { .. }
        | Command::AnswerSkillQuestion { .. }
        | Command::ShareBoard { .. }
        // Stopping and running.
        | Command::SetStatus { .. }
        | Command::StopWork { .. }
        | Command::StopProcesses { .. }
        | Command::StopJobRun { .. }
        | Command::StopEvaluation { .. }
        | Command::RunJobNow { .. }
        | Command::SetJobEnabled { .. }
        | Command::SaveJob { .. }
        | Command::DeleteJob { .. }
        | Command::TakeOverJob { .. }
        | Command::PreviewJob { .. }
        | Command::SeeJobRuns { .. }
        | Command::SetLive { .. }
        | Command::CompactContext { .. }
        | Command::CancelCompaction { .. }
        | Command::DismissCompaction { .. }
        | Command::ReconcileSession { .. }
        | Command::SetEvaluatorPermission { .. }
        | Command::RunBrainCompile { .. }
        // Projects, tickets, agents and threads.
        | Command::CreateProject { .. }
        | Command::RenameProject { .. }
        | Command::MoveProjects { .. }
        | Command::SetProjectParent { .. }
        | Command::SetProjectStanding { .. }
        | Command::MoveProjectToSpace { .. }
        | Command::CreateTicket { .. }
        | Command::AssignTicket { .. }
        | Command::CreateSession { .. }
        | Command::ConfigureSession { .. }
        | Command::SetArchived { .. }
        | Command::RenameThread { .. }
        | Command::SetThreadOpen { .. }
        | Command::OrderThreads { .. }
        | Command::DeleteThread { .. }
        | Command::OpenIssueThread { .. }
        | Command::AppendLog { .. }
        | Command::SetAssistantName { .. }
        | Command::Boards
        | Command::BoardVersions { .. }
        | Command::BoardVersionFolder { .. }
        | Command::SourceCandidates
        | Command::ProbeSource { .. }
        | Command::RemoveLeftoverWorktrees { .. }
        | Command::StartProjectFromIssue { .. }
        // Repositories, merge and publish authority, and settings.
        | Command::ImportRepositories { .. }
        | Command::RefreshRepositories
        | Command::RemoveRepositoryRoot { .. }
        | Command::SetAddedRepositories { .. }
        | Command::RemoveRepository { .. }
        | Command::AttachRepository { .. }
        | Command::SetRepositoryChecks { .. }
        | Command::SetRepositoryBase { .. }
        | Command::SetProtectedBranches { .. }
        | Command::SetOwnerAllowed { .. }
        | Command::SetKeeper { .. }
        | Command::SetVerification { .. }
        | Command::SetModelSelection { .. }
        | Command::DismissModelNotes
        | Command::RefreshCodexQuota
        | Command::SetWorkspacesDir { .. }
        | Command::SetBuildsAtOnce { .. }
        | Command::SetDiskSettings { .. }
        | Command::ReclaimBuildOutput { .. }
        | Command::RetryDelete { .. }
        | Command::SetCheckIns { .. }
        | Command::SetLayerValues { .. }
        | Command::SetSpaceModels { .. }
        | Command::SaveSkillRules { .. }
        | Command::ResetSkill { .. }
        | Command::RestoreSkill { .. }
        | Command::StartSkillRewrite { .. }
        | Command::SaveSkillRewrite { .. }
        | Command::MarkSkillUpToDate { .. }
        | Command::UndoSkillMerge { .. }
        | Command::MergeSkillUpdate { .. }
        | Command::DismissSkillMerge { .. }
        | Command::SaveCouncil { .. }
        | Command::SaveCouncilRules { .. }
        | Command::ResetCouncil { .. }
        | Command::RestoreCouncil { .. }
        | Command::DeleteCouncil { .. }
        | Command::RefreshInstalledSkills
        // Spaces, storage, sync, the brain and issues.
        | Command::SetUpSettingsRepository { .. }
        | Command::JoinSettingsRepository { .. }
        | Command::SyncNow
        | Command::StopSettingsSync
        | Command::SettlePausedFile { .. }
        | Command::CreateSpace { .. }
        | Command::UpdateSpace { .. }
        | Command::RemoveSpace { .. }
        | Command::SetRepositorySpaces { .. }
        | Command::SetFollowedRoots { .. }
        | Command::ConfirmRepositorySuggestions { .. }
        | Command::JoinSpaces { .. }
        | Command::MoveStorage { .. }
        | Command::SetTrackerPrefix { .. }
        | Command::SetUpIssues { .. }
        | Command::MoveIntoFolder { .. }
        | Command::SpaceFormDefaults
        | Command::ProtectHistory { .. }
        | Command::PreviewBringIn { .. }
        | Command::BringIn { .. }
        | Command::SetCompileHere { .. }
        | Command::SetCompileTime { .. }
        | Command::FixHeldLog { .. }
        | Command::ReleaseHeldLog { .. }
        | Command::HeldEntryText { .. }
        | Command::EditHeldEntry { .. }
        | Command::MarkEntryNotSensitive { .. }
        | Command::MarkAlertNotSensitive { .. }
        | Command::DiscardHeldEntry { .. }
        | Command::SyncIssues { .. }
        | Command::CreateIssue { .. }
        | Command::EditIssue { .. }
        | Command::Comment { .. }
        | Command::MoveIssue { .. }
        | Command::MarkIssueRead { .. }
        | Command::LinkIssue { .. }
        | Command::UnlinkIssue { .. }
        | Command::FollowIssue { .. }
        | Command::LinearTeams { .. }
        | Command::PreviewLinearImport { .. }
        | Command::ImportFromLinear { .. }
        | Command::CancelLinearImport { .. } => Class::Check,
        Command::TerminalStatus
        | Command::TerminalDevices
        | Command::TerminalEnroll { .. }
        | Command::TerminalForget
        | Command::TerminalNonce
        | Command::TerminalOpen { .. }
        | Command::TerminalAttach { .. }
        | Command::TerminalInput { .. }
        | Command::TerminalResize { .. }
        | Command::TerminalAck { .. }
        | Command::TerminalClose { .. }
        | Command::TerminalTurnOff { .. } => Class::Terminal,
        Command::ControlStatus
        | Command::ControlEnroll { .. }
        | Command::ControlNonce
        | Command::ControlCheck { .. }
        | Command::ControlResume { .. }
        | Command::ControlRecover { .. }
        | Command::ControlForget => Class::Control,
        Command::RemoteAccess
        | Command::SetRemoteAccess { .. }
        | Command::OpenPairing
        | Command::CancelPairing
        | Command::PairingQr
        | Command::DismissPairedNotice { .. }
        | Command::SetDeviceLevel { .. }
        | Command::RemoveDevice { .. }
        | Command::TerminalAccess
        | Command::TerminalHistory
        | Command::TerminalEnrollOpen { .. }
        | Command::TerminalEnrollClose { .. }
        | Command::TerminalAllow { .. }
        | Command::TerminalDecline { .. }
        | Command::TerminalDisable { .. }
        | Command::TerminalStop { .. }
        | Command::TerminalSetNetwork { .. }
        | Command::TerminalDismissNote { .. }
        | Command::TerminalRemoveNotAllowed { .. }
        | Command::InspectAttachments { .. }
        | Command::StopAgentsAndQuit
        | Command::RestartHost { .. }
        | Command::ControlAccess
        | Command::ControlHistory
        | Command::ControlEnrollOpen { .. }
        | Command::ControlEnrollClose { .. }
        | Command::ControlAllow { .. }
        | Command::ControlDecline { .. }
        | Command::ControlDisable { .. }
        | Command::ControlExempt { .. }
        | Command::ControlMakeCode { .. }
        | Command::ControlSetRequired { .. }
        | Command::ControlDismissNote { .. }
        | Command::ControlRemoveNotAllowed { .. } => Class::Refused,
    }
}

#[cfg(test)]
mod tests {
    /// The names of `Command`'s variants, and how often each is in `control_class`, both from the
    /// source.
    #[test]
    fn every_command_is_in_exactly_one_class_and_none_by_a_wildcard() {
        let core = include_str!("../../../workspace-core/src/lib.rs");
        let start = core.find("pub enum Command {").unwrap();
        let end = start + core[start..].find("\nimpl Command {").unwrap();
        let commands: Vec<_> = (core[start..end].lines())
            .filter(|line| line.starts_with("    ") && !line.starts_with("     "))
            .map(str::trim)
            .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
            .map(|line| line.trim_end_matches([',', '{', ' ']))
            .collect();
        assert_eq!(commands.len(), 236 + 19);
        let source = include_str!("class.rs");
        let table = &source[source.find("pub(crate) fn control_class(").unwrap()
            ..source.find("#[cfg(test)]").unwrap()];
        for command in commands {
            let named = (table.match_indices(&format!("Command::{command}")))
                .filter(|(at, name)| {
                    !table[at + name.len()..].starts_with(|c: char| c.is_alphanumeric())
                })
                .count();
            assert_eq!(named, 1, "{command} must be in exactly one class");
        }
        let arms = (table.lines()).filter(|line| line.contains("=>"));
        for arm in arms {
            let arm = arm.trim();
            assert!(
                arm.starts_with("Command::") || arm.starts_with("| Command::"),
                "{arm}: a wildcard would choose for a command no one looked at"
            );
        }
    }
}
