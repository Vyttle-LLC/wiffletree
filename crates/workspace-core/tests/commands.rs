use workspace_core::*;

fn text() -> String {
    "x".into()
}

fn profile() -> ModelProfile {
    ModelProfile {
        provider: Provider::Claude,
        model: "opus".into(),
        effort: "high".into(),
    }
}

fn space() -> Space {
    Space {
        id: SpaceId(text()),
        name: text(),
        color: None,
        description: text(),
        additions: text(),
        behaviors: Default::default(),
        repository_settings: Default::default(),
        apps: vec![],
        layers: vec![],
        repository_tags: Default::default(),
        brain: None,
        storage: SpaceStorage {
            repository: StorageRepository::Local { id: text() },
            folder: text(),
            root: text(),
        },
        repositories: vec![],
        models: SpaceModels::default(),
        reviews: Default::default(),
        sources: vec![],
        extra: Extra::new(),
    }
}

fn set_layer_values() -> Command {
    Command::SetLayerValues {
        scope: cascade::Scope::Repository {
            space_id: space().id,
            repository: "Sage-Social/api".into(),
        },
        values: cascade::LayerValues::default(),
    }
}

#[test]
fn reads_are_exactly_the_commands_that_change_nothing() {
    let reads = [
        Command::HeldEntryText {
            repository: text(),
            path: text(),
        },
        Command::Snapshot,
        Command::Archive,
        Command::DiscoverRepositories { folders: vec![] },
        Command::Quotas,
        Command::InspectProvider {
            provider: Provider::Codex,
        },
        Command::MeasureContext {
            session_id: text(),
            profile: ModelProfile {
                provider: Provider::Claude,
                model: text(),
                effort: text(),
            },
        },
        Command::InspectAttachments { paths: vec![] },
        Command::Usage {
            days: 7,
            project_id: None,
            provider: None,
            timezone: text(),
        },
        Command::Messages {
            session_id: text(),
            before: None,
            limit: 1,
        },
        Command::Steps {
            session_id: text(),
            run_id: None,
            after: 0,
        },
        Command::Files {
            session_id: text(),
            whole_tree: false,
        },
        Command::Progress { after: 0 },
        Command::RunSummaries {
            session_id: text(),
            run_ids: vec![],
        },
        Command::Logs {
            project_id: text(),
            before: None,
            limit: 1,
        },
        Command::Activity {
            project_id: text(),
            before: None,
            limit: 1,
        },
        Command::GitHistory {
            repository_id: text(),
            skip: 0,
            limit: 1,
        },
        Command::Settings,
        Command::CheckSettingsRepository { repository: text() },
        Command::CheckStorageRepository { repository: text() },
        Command::SpaceFormDefaults,
        Command::PreviewBringIn {
            space_id: space().id,
            from: text(),
            folder: text(),
        },
        Command::ComparePausedFile {
            path: text(),
            repository: None,
        },
        Command::SkillHistory {
            skill: Skill::Coordinating,
        },
        Command::BehaviorCatalog,
        Command::LayerValues {
            scope: cascade::Scope::Workspace,
        },
        Command::EffectiveSettings {
            project_id: text(),
            ticket_id: Some(text()),
        },
        Command::SkillMergeReview {
            skill: Skill::Coordinating,
            entry: text(),
        },
        Command::SkillStockChanges {
            skill: Skill::Coordinating,
        },
        Command::LeftoverWorktrees,
        Command::Processes { session_id: text() },
        Command::OriginBranches {
            repository_id: text(),
        },
    ];
    let writes = [
        Command::ImportRepositories {
            project_id: None,
            paths: vec![],
            roots: vec![],
            dismissed: vec![],
        },
        Command::RefreshRepositories,
        Command::RemoveRepositoryRoot { path: text() },
        Command::SetAddedRepositories {
            project_id: text(),
            repository_ids: vec![],
        },
        Command::RemoveRepository {
            repository_id: text(),
        },
        Command::SetLive {
            project_id: text(),
            enabled: true,
        },
        Command::ConfigureSession {
            session_id: text(),
            profile: profile(),
        },
        Command::ReconcileSession {
            session_id: text(),
            retry: true,
        },
        Command::CompactContext {
            session_id: text(),
            instructions: None,
        },
        Command::CancelCompaction { session_id: text() },
        Command::DismissCompaction { session_id: text() },
        Command::RefreshCodexQuota,
        Command::CreateTicket {
            coordinator_id: text(),
            repository_id: text(),
            title: text(),
            brief: text(),
        },
        Command::AssignTicket {
            ticket_id: text(),
            role: Role::Implementer,
            profile: profile(),
            instruction: text(),
            focus: None,
        },
        Command::CreateProject {
            name: text(),
            space_id: None,
        },
        Command::RenameProject {
            project_id: text(),
            name: text(),
        },
        Command::MoveProjects {
            project_ids: vec![],
            before: None,
        },
        Command::AttachRepository {
            project_id: None,
            path: text(),
            base: text(),
        },
        Command::CreateSession {
            project_id: text(),
            parent_id: text(),
            repository_id: None,
            name: text(),
            role: Role::Implementer,
            profile: profile(),
        },
        Command::SetStatus {
            session_id: text(),
            status: Status::Paused,
        },
        Command::SetArchived {
            session_id: text(),
            archived: true,
            discard_uncommitted: None,
        },
        Command::Send {
            id: text(),
            sender: None,
            recipient: text(),
            body: text(),
            attachments: vec![],
            uploads: vec![],
        },
        Command::SetModelSelection {
            selection: Box::default(),
            verification: None,
            keep_council_row: false,
        },
        Command::ResolveAttention {
            id: text(),
            answer: text(),
            revision: Some(text()),
        },
        Command::DismissAttention { id: text() },
        Command::AppendLog {
            input: LogInput {
                session_id: text(),
                milestone: Some(text()),
                kind: LogKind::Decision,
                title: text(),
                repository: None,
                ticket_id: None,
                changed: text(),
                why: text(),
                state: text(),
            },
        },
        Command::CreateSpace {
            name: text(),
            description: text(),
            additions: text(),
            prefix: None,
            storage: None,
            setup: SpaceSetup::default(),
        },
        Command::ProtectHistory { repository: text() },
        Command::BringIn {
            space_id: space().id,
            from: text(),
            folder: text(),
        },
        Command::UpdateSpace {
            space: Box::new(space()),
        },
        Command::RemoveSpace {
            space_id: space().id,
        },
        Command::MoveProjectToSpace {
            project_id: text(),
            space_id: space().id,
        },
        Command::EditHeldEntry {
            repository: text(),
            path: text(),
            text: text(),
        },
        Command::MarkEntryNotSensitive {
            repository: text(),
            path: text(),
            reason: text(),
        },
        Command::MarkAlertNotSensitive {
            repository: text(),
            path: text(),
            check: text(),
            rule: text(),
            reason: text(),
        },
        Command::DiscardHeldEntry {
            repository: text(),
            path: text(),
        },
        Command::FixHeldLog {
            log_id: text(),
            fix: LogFix {
                kind: LogKind::Observation,
                title: text(),
                repository: text(),
                reference: text(),
                changed: text(),
                why: text(),
                state: text(),
            },
        },
        Command::ReleaseHeldLog { log_id: text() },
        Command::SetWorkspacesDir { path: text() },
        Command::SetVerification {
            verification: VerificationSettings::default(),
        },
        Command::SetCheckIns {
            child_turns: 1,
            human_turns: 1,
        },
        Command::SetOwnerAllowed {
            entry: text(),
            allowed: true,
        },
        Command::SetKeeper {
            keeper: KeeperSettings::default(),
        },
        set_layer_values(),
        Command::SaveSkillRules {
            skill: Skill::Coordinating,
            rules: text(),
        },
        Command::ResetSkill {
            skill: Skill::Coordinating,
        },
        Command::RestoreSkill {
            skill: Skill::Coordinating,
            entry: text(),
        },
        Command::SetUpSettingsRepository { repository: text() },
        Command::JoinSettingsRepository {
            repository: text(),
            with: JoinWith::Repository,
        },
        Command::SyncNow,
        Command::StopSettingsSync,
        Command::SettlePausedFile {
            path: text(),
            settle: Settle::UseTheOthers,
            repository: Some(text()),
        },
        Command::StartSkillRewrite {
            skill: Skill::Coordinating,
        },
        Command::SaveSkillRewrite {
            skill: Skill::Coordinating,
            text: text(),
        },
        Command::MarkSkillUpToDate {
            skill: Skill::Coordinating,
        },
        Command::UndoSkillMerge {
            skill: Skill::Coordinating,
            entry: text(),
        },
        Command::MergeSkillUpdate {
            skill: Skill::Coordinating,
        },
        Command::AnswerSkillQuestion {
            skill: Skill::Coordinating,
            wordings: vec![Wording::Stock],
        },
        Command::DismissSkillMerge {
            skill: Skill::Coordinating,
            entry: text(),
        },
        Command::SetRepositoryChecks {
            repository_id: text(),
            checks: None,
        },
        Command::SetRepositoryBase {
            repository_id: text(),
            base: text(),
        },
        Command::SetProtectedBranches {
            repository_id: text(),
            entry: text(),
            protected: false,
        },
        Command::RemoveLeftoverWorktrees { ticket_ids: vec![] },
        Command::StopProcesses {
            session_id: text(),
            groups: vec![],
        },
    ];
    for command in &reads {
        assert!(command.is_read(), "{command:?} is a read");
    }
    for command in &writes {
        assert!(!command.is_read(), "{command:?} changes the store");
    }
}

#[test]
fn create_space_sends_its_additions_as_a_previous_host_reads_them() {
    let create = Command::CreateSpace {
        name: text(),
        description: text(),
        additions: "Never log child PII.".into(),
        prefix: None,
        storage: None,
        setup: SpaceSetup::default(),
    };
    let sent = serde_json::to_value(&create).unwrap();
    assert_eq!(sent["instructions"], "Never log child PII.");
    assert_eq!(sent.get("additions"), None);
    let mut renamed = sent.clone();
    let additions = renamed
        .as_object_mut()
        .unwrap()
        .remove("instructions")
        .unwrap();
    renamed["additions"] = additions;
    let read: Command = serde_json::from_value(renamed).unwrap();
    assert!(
        matches!(read, Command::CreateSpace { additions, .. } if additions == "Never log child PII.")
    );
}

#[test]
fn space_commands_are_the_humans() {
    let human = [
        Command::CreateSpace {
            name: text(),
            description: text(),
            additions: text(),
            prefix: None,
            storage: Some(text()),
            setup: SpaceSetup::default(),
        },
        Command::UpdateSpace {
            space: Box::new(space()),
        },
        Command::RemoveSpace {
            space_id: space().id,
        },
        Command::MoveProjectToSpace {
            project_id: text(),
            space_id: space().id,
        },
        Command::JoinSpaces {
            repository: text(),
            spaces: vec![JoinSpace {
                folder: text(),
                clones: vec![],
            }],
            compile_here: true,
        },
        Command::ProtectHistory { repository: text() },
        Command::BringIn {
            space_id: space().id,
            from: text(),
            folder: text(),
        },
        Command::SetTrackerPrefix {
            space_id: space().id,
            prefix: text(),
        },
        Command::SetUpIssues {
            space_id: space().id,
            prefix: text(),
        },
        Command::MoveIntoFolder {
            space_id: space().id,
        },
        Command::SetFollowedRoots {
            space_id: space().id,
            roots: vec![text()],
        },
        set_layer_values(),
    ];
    for command in human {
        assert!(command.is_human_only() && !command.is_read(), "{command:?}");
    }
    let storage = Command::SpaceStorage {
        space_id: space().id,
    };
    assert!(
        storage.is_human_only() && storage.is_read(),
        "it reads where the storage is on this Mac"
    );
    let preview = Command::PreviewBringIn {
        space_id: space().id,
        from: text(),
        folder: text(),
    };
    assert!(
        preview.is_human_only() && preview.is_read(),
        "it reads a folder on this Mac"
    );
    assert!(!Command::Snapshot.is_human_only());
    // Reading a layer, the catalog or what agents get is not the human's alone.
    let layer = Command::LayerValues {
        scope: cascade::Scope::Space {
            space_id: space().id,
        },
    };
    assert!(!layer.is_human_only() && !Command::BehaviorCatalog.is_human_only());
}

#[test]
fn every_tracker_write_is_the_humans_and_reading_issues_is_not() {
    let id = IssueId::parse("CEL-151").unwrap();
    let issue = Issue {
        id: id.clone(),
        title: text(),
        state: IssueState::Triage,
        priority: Priority::None,
        assignee: None,
        labels: vec![],
        repositories: vec![],
        blocks: vec![],
        blocked_by: vec![],
        related: vec![],
        duplicate_of: None,
        author: text(),
        created: text(),
        description: text(),
        extra: Default::default(),
    };
    let writes = [
        Command::CreateIssue {
            space_id: space().id,
            issue: NewIssue::default(),
        },
        Command::EditIssue {
            issue: Box::new(issue),
        },
        Command::Comment {
            id: id.clone(),
            body: text(),
        },
        Command::MoveIssue {
            id: id.clone(),
            state: IssueState::Todo,
        },
        Command::MarkIssueRead { id: id.clone() },
        Command::StartProjectFromIssue {
            id: id.clone(),
            space_id: space().id,
        },
        Command::LinkIssue {
            id: id.clone(),
            project_id: text(),
            ticket_id: None,
        },
        Command::UnlinkIssue {
            id: id.clone(),
            project_id: text(),
            ticket_id: Some(text()),
        },
        // Every step of an import from Linear, which no agent can start or steer.
        Command::LinearTeams {
            space_id: space().id,
            key: LinearKey(text()),
        },
        Command::PreviewLinearImport {
            space_id: space().id,
            team_id: text(),
        },
        Command::ImportFromLinear {
            space_id: space().id,
            logins: Default::default(),
        },
        Command::CancelLinearImport {
            space_id: space().id,
        },
    ];
    for command in writes {
        assert!(command.is_human_only() && !command.is_read(), "{command:?}");
    }
    let issues = Command::Issues {
        space_id: None,
        search: None,
    };
    let defaults = Command::IssueProjectDefaults {
        id: id.clone(),
        space_id: None,
    };
    for command in [issues, defaults, Command::Issue { id }] {
        assert!(!command.is_human_only() && command.is_read(), "{command:?}");
    }
    let sync = Command::SyncIssues { space_id: None };
    assert!(
        !sync.is_human_only() && !sync.is_read(),
        "it pushes only what the human wrote"
    );
    // Settling an issue file writes to its tracker, whichever repository names it; the settings
    // repository, `None`, can be a tracker too.
    for repository in [None, Some("o/storage".to_owned())] {
        let settle = |path: &str| Command::SettlePausedFile {
            path: path.into(),
            settle: Settle::SyncThisVersion,
            repository: repository.clone(),
        };
        assert!(settle("issues/SAGE-1/issue.md").is_human_only());
        assert!(settle("issues/SAGE-1/issue.md#priority").is_human_only());
        assert!(!settle("settings/review.md").is_human_only());
    }
}

#[test]
fn a_snapshot_from_a_host_older_than_spaces_still_reads() {
    let old = serde_json::json!({
        "projects": [{"id": "p", "name": "Calls", "brain": "/Users/m/dev/brain"}],
        "repositories": [],
        "sessions": [],
        "attention": [],
    });
    let snapshot: Snapshot = serde_json::from_value(old).unwrap();
    assert_eq!(snapshot.projects[0].space, SpaceId::default());
    assert!(snapshot.spaces.is_empty() && snapshot.space_locals.is_empty());
}
