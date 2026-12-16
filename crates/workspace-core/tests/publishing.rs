use serde_json::json;
use workspace_core::*;

#[test]
fn a_repository_stored_before_owners_decodes_and_the_new_fields_round_trip() {
    let stored: Repository = serde_json::from_value(
        json!({"id":"r","name":"app","path":"/code/app","base":"origin/main"}),
    )
    .unwrap();
    assert_eq!(
        (stored.github.clone(), stored.origin_problem.clone()),
        (None, None)
    );
    // A repository without the facts is written as it was before.
    assert_eq!(
        serde_json::to_value(&stored).unwrap(),
        json!({"id":"r","name":"app","path":"/code/app","base":"origin/main"})
    );
    let repository = Repository {
        github: Some(GitHubRepository {
            owner: "old-org".into(),
            name: "app".into(),
            facts: Some(GitHubFacts {
                name_with_owner: "new-org/app".into(),
                organization: true,
                fork: true,
                parent: Some("upstream/app".into()),
                public: false,
                checked_at: 7,
                branches: None,
            }),
            problem: None,
        }),
        ..stored
    };
    let value = serde_json::to_value(&repository).unwrap();
    assert_eq!(value["github"]["facts"]["name_with_owner"], "new-org/app");
    assert_eq!(
        serde_json::from_value::<Repository>(value).unwrap(),
        repository
    );
}

#[test]
fn settings_and_a_snapshot_saved_before_owners_allow_nobody() {
    let settings: HostSettings = serde_json::from_value(json!({"workspaces_dir":"/w"})).unwrap();
    assert!(settings.allowed_owners.is_empty());
    assert!(HostSettings::new("/w".into()).allowed_owners.is_empty());
    let snapshot: Snapshot = serde_json::from_value(json!({
        "projects":[],"repositories":[],"sessions":[],"attention":[]
    }))
    .unwrap();
    assert!(snapshot.allowed_owners.is_empty());
    assert_eq!(snapshot.github_error, None);
}

#[test]
fn a_ticket_stored_before_publishing_decodes_and_a_request_round_trips() {
    let mut ticket: Ticket = serde_json::from_value(json!({
        "id":"t","coordinator_id":"c","repository_id":"r","title":"T","brief":"B",
        "worktree":"/w","branch":"wiffletree/t","state":"planned"
    }))
    .unwrap();
    assert!(ticket.publishing.is_none() && ticket.pushed.is_none());
    let request = PublishRequest {
        id: "r1".into(),
        caller: "implementer".into(),
        repository: "celadon-theme/website".into(),
        push_url: "git@github.com:celadon-theme/website.git".into(),
        branch: "wiffletree/t".into(),
        base: "main".into(),
        commit: "9e03c1b".into(),
        cycle: 1,
        outcome: VerificationOutcome::Passed,
        size: "2 commits · 3 files changed".into(),
        title: Some("Fix".into()),
        body: Some("Why".into()),
        edits: None,
        retargets: false,
        step: PublishStep::OpenPullRequest,
        waiting: Some("attention".into()),
        blocked_review_approved: false,
        waived: None,
        approvals: 1,
        keeper: false,
        always_ask: false,
        reason: None,
        ask: Some(PublishAsk::AlwaysAsk),
        approved: Some(PublishStep::Push),
        counts: Some(CommitCounts {
            commits: 2,
            files: 3,
            insertions: 41,
            deletions: 7,
            since_push: true,
        }),
        same_as_ended: Some(45),
        unreviewed: vec!["1f09b2d0".into()],
    };
    ticket.publishing = Some(request.clone());
    ticket.pushed = Some("9e03c1b".into());
    let value = serde_json::to_value(&ticket).unwrap();
    assert_eq!(value["publishing"]["step"], "open_pull_request");
    let decoded: Ticket = serde_json::from_value(value).unwrap();
    assert_eq!(decoded.publishing, Some(request));
    assert_eq!(decoded.pushed.as_deref(), Some("9e03c1b"));
}

#[test]
fn a_publish_item_is_an_approval_and_its_result_comes_from_wiffletree() {
    let attention = |operation: &str| Attention {
        id: "a".into(),
        project_id: "p".into(),
        session_id: "s".into(),
        host: "local".into(),
        operation_id: operation.into(),
        prompt: "Push?".into(),
        options: vec![],
        answer: None,
        repository_request: None,
        hand_check: None,
        route: Default::default(),
        card: None,
    };
    let publish = attention("publish:r1:push");
    assert!(publish.is_permission() && publish.is_publish());
    let permission = attention("permission:1");
    assert!(permission.is_permission() && !permission.is_publish());
    assert!(!attention("deploy-question").is_permission());
    assert_eq!(host_notice("publish:r1"), Some("Wiffletree"));
    assert_eq!(host_notice("answer:a"), None);
}

#[test]
fn allowing_an_owner_is_a_client_command() {
    let command = Command::SetOwnerAllowed {
        entry: "Sage-Social".into(),
        allowed: true,
    };
    assert_eq!(
        serde_json::to_value(&command).unwrap(),
        json!({"type":"set_owner_allowed","entry":"Sage-Social","allowed":true})
    );
}

fn entry(id: &str, status: EntryStatus) -> LedgerEntry {
    LedgerEntry {
        id: id.into(),
        finding: Finding {
            severity: Severity::NonBlocking,
            location: "src/tree.rs:88".into(),
            summary: "Matching is case-sensitive.".into(),
            trigger: String::new(),
            evidence: String::new(),
        },
        focus: "Correctness".into(),
        cycle: 2,
        round: 1,
        status,
        reason: None,
    }
}

fn run(focus: &str, result: VerifierResult) -> VerifierRun {
    VerifierRun {
        session_id: focus.into(),
        role: Role::Reviewer,
        focus: focus.into(),
        message_id: "m".into(),
        result,
        report_id: None,
        reason: None,
        blocked_on: None,
    }
}

#[test]
fn open_findings_are_those_neither_fixed_nor_settled() {
    let mut ticket: Ticket = serde_json::from_value(json!({
        "id":"t","coordinator_id":"c","repository_id":"r","title":"T","brief":"B",
        "worktree":"/w","branch":"wiffletree/t","state":"planned"
    }))
    .unwrap();
    ticket.ledger = vec![
        entry("F1", EntryStatus::Open),
        entry("F2", EntryStatus::Untriaged),
        entry("F3", EntryStatus::FixNow),
        entry("F4", EntryStatus::Fixed),
        entry("F5", EntryStatus::FollowUp),
        entry("F6", EntryStatus::WontFix),
        entry("F7", EntryStatus::Noted),
    ];
    let open: Vec<&str> = ticket
        .open_findings()
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(open, ["F1", "F2", "F3"]);
    assert_eq!(
        ticket.ledger[0].heading(),
        "F1 · non-blocking · Correctness · src/tree.rs:88"
    );
}

#[test]
fn a_review_says_how_it_ended_and_which_verifiers_did_not_check() {
    let round = |round, commit: &str, verifiers| VerificationRound {
        round,
        commit: commit.into(),
        verifiers,
    };
    let passed = Verification {
        cycle: 1,
        level: None,
        max_rounds: 3,
        queued_at: None,
        small: false,
        keeper: false,
        skipped: vec![],
        outcome: VerificationOutcome::Passed,
        rounds: vec![round(
            1,
            "9e03c1b7aa",
            vec![
                run("Tests", VerifierResult::Passed),
                run("Correctness", VerifierResult::Passed),
            ],
        )],
    };
    assert_eq!(
        passed.review_line("9e03c1b7aa"),
        "Cycle 1 passed at this commit · Tests, Correctness"
    );
    assert_eq!(
        passed.review_line("4c2a9f1000"),
        "Cycle 1 passed at 9e03c1b, which has the same changes as this commit · Tests, Correctness"
    );
    assert!(passed.not_signed_off(&DownCauses::new()).is_empty());
    let blocked = Verification {
        cycle: 2,
        level: None,
        max_rounds: 3,
        queued_at: None,
        small: false,
        keeper: false,
        skipped: vec![],
        outcome: VerificationOutcome::Blocked,
        rounds: vec![
            round(1, "aaaaaaa1", vec![run("Tests", VerifierResult::Failed)]),
            round(
                2,
                "c81f04d9",
                vec![
                    run("Tests", VerifierResult::Passed),
                    run("Correctness", VerifierResult::Failed),
                    run("Regressions", VerifierResult::Blocked),
                    run("Style", VerifierResult::Pending),
                ],
            ),
        ],
    };
    assert_eq!(
        blocked.review_line("c81f04d9"),
        "Cycle 2 at c81f04d, 2 of 3 rounds · Tests passed · Correctness failed · Regressions held back · Style didn't run"
    );
    let down = DownCauses::from([("Style".into(), "it was archived".into())]);
    assert_eq!(
        blocked.not_signed_off(&DownCauses::new()),
        [
            NotSignedOff::HeldBack {
                focus: "Regressions".into(),
                blocked_on: NO_REASON_GIVEN.into()
            },
            NotSignedOff::DidNotRun {
                focus: "Style".into(),
                cause: None
            },
        ]
    );
    assert_eq!(
        blocked.not_signed_off(&down)[1].pin_line(),
        "Style didn't run: it was archived"
    );
}

#[test]
fn while_a_cycle_runs_only_a_verifier_with_a_known_cause_counts_as_down() {
    let mut held_back = run("Codex", VerifierResult::Blocked);
    held_back.blocked_on = Some("wants the CI plan".into());
    let running = Verification {
        cycle: 1,
        level: None,
        max_rounds: 2,
        queued_at: None,
        small: false,
        keeper: false,
        skipped: vec![],
        outcome: VerificationOutcome::Running,
        rounds: vec![VerificationRound {
            round: 1,
            commit: "55f70fa0".into(),
            verifiers: vec![
                held_back,
                run("Claude", VerifierResult::Pending),
                run("Style", VerifierResult::Pending),
            ],
        }],
    };
    let down = DownCauses::from([("Style".into(), "its input is held".into())]);
    let lines: Vec<String> = (running.not_signed_off(&down).iter())
        .map(NotSignedOff::pin_line)
        .collect();
    assert_eq!(
        lines,
        [
            "Codex held back: wants the CI plan",
            "Style didn't run: its input is held"
        ]
    );
}

#[test]
fn a_verifier_is_down_for_the_cause_its_session_records() {
    let session: Session = serde_json::from_value(json!({
        "id":"s","project_id":"p","parent_id":"c","repository_id":"r","name":"Codex",
        "role":"reviewer","provider":"codex","status":"working"
    }))
    .unwrap();
    let runtime: SessionRuntime = serde_json::from_value(json!({
        "session_id":"s","provider_session_id":null,"profile":null,"ticket_id":"t",
        "workdir":null,"last_error":null,"last_started_at":null,"last_finished_at":null
    }))
    .unwrap();
    assert_eq!(down_cause(&session, Some(&runtime), true), None);
    let failed = SessionRuntime {
        last_error: Some("Codex is not signed in on this Mac\nRun codex login".into()),
        ..runtime.clone()
    };
    assert_eq!(
        down_cause(&session, Some(&failed), true).as_deref(),
        Some("its turn failed: Codex is not signed in on this Mac")
    );
    let limited = SessionRuntime {
        limit_retry: Some(LimitRetry {
            failed_at: 1,
            resets_at: None,
        }),
        ..failed
    };
    assert_eq!(
        down_cause(&session, Some(&limited), true).as_deref(),
        Some("its turn hit Codex's usage limit and waits for the reset")
    );
    // The host archives every verifier once a cycle ends, so only a running cycle counts it.
    let archived = Session {
        archived: true,
        ..session
    };
    assert_eq!(
        down_cause(&archived, Some(&runtime), true).as_deref(),
        Some("it was archived")
    );
    assert_eq!(down_cause(&archived, Some(&runtime), false), None);
}

/// The waiting ticket's cycle ended blocked in an allowed owner's repository, with `verifiers`
/// as its round, `blocking` open blocking findings and the coordinator's reason.
fn blocked_card(verifiers: Vec<VerifierRun>, blocking: usize, down: &DownCauses) -> ApprovalCard {
    let (mut ticket, repository) = waiting_ticket("push", "blocked");
    ticket.verification.as_mut().unwrap().rounds[0].verifiers = verifiers;
    ticket.ledger = (0..blocking)
        .map(|n| {
            let mut entry = entry(&format!("F{n}"), EntryStatus::Open);
            entry.finding.severity = Severity::Blocking;
            entry
        })
        .collect();
    let request = ticket.publishing.as_mut().unwrap();
    request.reason = Some(CallerReason {
        by: Role::ProjectOrchestrator,
        text: "CI runs the plan only once the PR is open".into(),
    });
    let request = ticket.publishing.as_ref().unwrap();
    publish_card(
        &ticket,
        request,
        &repository,
        PublishAsk::BlockedReview,
        down,
    )
}

#[test]
fn a_held_back_verifier_is_shown_in_its_own_words_and_the_title_names_it() {
    let mut codex = run("Codex", VerifierResult::Blocked);
    codex.blocked_on = Some("Found no defects; wants the CI plan".into());
    let card = blocked_card(
        vec![run("Tests", VerifierResult::Passed), codex],
        0,
        &DownCauses::new(),
    );
    assert_eq!(card.title, "Publish without sign-off from Codex?");
    assert_eq!(
        row(&card, "Review").as_deref(),
        Some("Cycle 1 at 9e03c1b, 1 of 3 rounds · Tests passed · Codex held back")
    );
    let value = |label: &str| {
        card.rows
            .iter()
            .find(|(l, _)| *l == label)
            .unwrap()
            .1
            .clone()
    };
    assert_eq!(
        value("Held back"),
        CardValue::Said {
            who: "Codex, in its own words".into(),
            words: "Found no defects; wants the CI plan".into()
        }
    );
    assert_eq!(
        value("Why you"),
        CardValue::Said {
            who: "The coordinator, in its own words".into(),
            words: "CI runs the plan only once the PR is open".into()
        }
    );
    assert_eq!(
        card.note,
        "Wiffletree asks because a verifier didn't sign off, so the coordinator can't waive it. Approving covers this commit only."
    );
    assert!(row(&card, "Didn't run").is_none() && row(&card, "Did not check").is_none());
    assert!(
        card.text()
            .contains("Held back: Codex, in its own words: “Found no defects; wants the CI plan”")
    );
}

#[test]
fn each_steps_card_where_the_owner_is_not_allowed_names_the_missing_sign_off() {
    let (mut ticket, repository) = waiting_ticket("push", "blocked");
    let mut codex = run("Codex", VerifierResult::Blocked);
    codex.blocked_on = Some("wants the CI plan".into());
    ticket.verification.as_mut().unwrap().rounds[0].verifiers = vec![codex];
    let card = card(&ticket, &repository, &[]);
    assert_eq!(
        card.title,
        "Push this branch to celadon-theme/website without sign-off from Codex?"
    );
    assert!(card.note.starts_with(NOT_SIGNED_OFF_NOTE), "{}", card.note);
    // A waiver of the coordinator's leaves the step's own card as it was.
    ticket.publishing.as_mut().unwrap().waived = Some(CommitWaiver {
        reason: "F1 is acceptable".into(),
        commits: vec![],
    });
    assert_eq!(
        self::card(&ticket, &repository, &[]).title,
        "Push this branch to celadon-theme/website?"
    );
}

#[test]
fn a_verifier_the_host_held_or_that_ended_its_turn_without_a_report_didnt_run() {
    let mut held = run("Codex", VerifierResult::Blocked);
    held.reason = Some("its turn was held: Codex is not signed in on this Mac".into());
    let mut silent = run("Claude", VerifierResult::Pending);
    silent.reason = Some("its turn ended without a report".into());
    let mut cycle = Verification {
        cycle: 1,
        level: None,
        max_rounds: 2,
        queued_at: None,
        small: false,
        keeper: false,
        skipped: vec![],
        outcome: VerificationOutcome::Running,
        rounds: vec![VerificationRound {
            round: 1,
            commit: "55f70fa0".into(),
            verifiers: vec![held, silent],
        }],
    };
    let lines: Vec<String> = (cycle.not_signed_off(&DownCauses::new()).iter())
        .map(NotSignedOff::pin_line)
        .collect();
    assert_eq!(
        lines,
        [
            "Codex didn't run: its turn was held: Codex is not signed in on this Mac",
            "Claude didn't run: its turn ended without a report",
        ]
    );
    cycle.outcome = VerificationOutcome::Blocked;
    assert_eq!(
        cycle.review_line("55f70fa0"),
        "Cycle 1 at 55f70fa, 1 of 2 rounds · Codex, Claude didn't run"
    );
}

#[test]
fn a_verifier_that_didnt_run_is_an_error_with_its_cause() {
    let down = DownCauses::from([(
        "Codex".into(),
        "its turn failed: not signed in to Codex".into(),
    )]);
    let card = blocked_card(
        vec![
            run("Tests", VerifierResult::Passed),
            run("Codex", VerifierResult::Pending),
            run("Style", VerifierResult::Pending),
        ],
        0,
        &down,
    );
    assert_eq!(card.title, "Publish without sign-off from Codex and Style?");
    let errors: Vec<&CardValue> = (card.rows.iter())
        .filter(|(label, _)| *label == "Didn't run")
        .map(|(_, value)| value)
        .collect();
    assert_eq!(
        errors,
        [
            &CardValue::Error(
                "Codex never reported · its turn failed: not signed in to Codex".into()
            ),
            &CardValue::Error("Style never reported".into()),
        ]
    );
}

#[test]
fn findings_alone_name_their_count_and_keep_the_blocked_review_note() {
    let card = blocked_card(
        vec![run("Correctness", VerifierResult::Failed)],
        1,
        &DownCauses::new(),
    );
    assert_eq!(card.title, "Publish with 1 blocking finding open?");
    assert_eq!(
        card.note,
        "Wiffletree asks because the review did not pass, even though the owner is allowed. Approving covers this commit only."
    );
    let plural = blocked_card(
        vec![run("Correctness", VerifierResult::Failed)],
        2,
        &DownCauses::new(),
    );
    assert_eq!(plural.title, "Publish with 2 blocking findings open?");
}

#[test]
fn a_verifier_without_sign_off_and_open_findings_are_both_named() {
    let card = blocked_card(
        vec![
            run("Correctness", VerifierResult::Failed),
            run("Codex", VerifierResult::Blocked),
        ],
        2,
        &DownCauses::new(),
    );
    assert_eq!(
        card.title,
        "Publish without sign-off from Codex and with 2 blocking findings open?"
    );
    // A run recorded before blocked_on, whose report had no first line to stand in.
    assert_eq!(
        row(&card, "Held back").as_deref(),
        Some("Codex, in its own words: “no reason given”")
    );
}

#[test]
fn a_merge_card_after_a_blocked_review_names_what_is_missing_and_why_you() {
    let (mut ticket, repository) = waiting_ticket("push", "blocked");
    ticket.verification.as_mut().unwrap().rounds[0].verifiers =
        vec![run("Codex", VerifierResult::Pending)];
    let request: MergeRequest = serde_json::from_value(json!({
        "id":"m","caller":"c","repository":"celadon-theme/website","number":180,
        "branch":"wiffletree/fix-palette-contrast","base":"feature/spaces","head":"9e03c1b000",
        "cycle":1,"needs_approval":true,"reason":"Codex never started; Tests and Style passed",
        "stage":{"kind":"checking"}
    }))
    .unwrap();
    let card = merge_card(&ticket, &request, &repository, &DownCauses::new());
    assert_eq!(
        card.title,
        "Merge PR #180 into feature/spaces without sign-off from Codex?"
    );
    assert_eq!(
        row(&card, "Why you").as_deref(),
        Some("The coordinator, in its own words: “Codex never started; Tests and Style passed”")
    );
    assert_eq!(
        row(&card, "Didn't run").as_deref(),
        Some("Codex never reported")
    );
    assert!(card.note.starts_with(NOT_SIGNED_OFF_NOTE));
    // A merge request recorded before reasons loads without one.
    let mut before = serde_json::to_value(&request).unwrap();
    before.as_object_mut().unwrap().remove("reason");
    let before: MergeRequest = serde_json::from_value(before).unwrap();
    assert_eq!(before.reason, None);
}

#[test]
fn a_verifier_run_recorded_before_blocked_on_loads() {
    let stored: VerifierRun = serde_json::from_value(json!({
        "session_id":"s","role":"reviewer","focus":"Codex","message_id":"m","result":"blocked",
        "report_id":"r"
    }))
    .unwrap();
    assert_eq!(stored.blocked_on, None);
    assert!(
        !serde_json::to_string(&stored)
            .unwrap()
            .contains("blocked_on")
    );
}

/// A reviewed ticket with a waiting request, in `celadon-theme/website`.
fn waiting_ticket(step: &str, outcome: &str) -> (Ticket, Repository) {
    let ticket: Ticket = serde_json::from_value(json!({
        "id":"t","coordinator_id":"c","repository_id":"r","title":"Fix palette contrast",
        "brief":"B","worktree":"/w","branch":"wiffletree/fix-palette-contrast","state":"passed",
        "verification": {"cycle": 1, "max_rounds": 3, "outcome": outcome, "rounds": [
            {"round": 1, "commit": "9e03c1b000", "verifiers": [
                {"session_id":"a","role":"tester","focus":"Tests","message_id":"m","result":"passed"},
                {"session_id":"b","role":"reviewer","focus":"Correctness","message_id":"m",
                 "result": if outcome == "passed" { "passed" } else { "failed" }}]}]},
        "publishing": {"id":"r1","caller":"i","repository":"celadon-theme/website",
            "push_url":"git@github.com:celadon-theme/website.git",
            "branch":"wiffletree/fix-palette-contrast","base":"main","commit":"9e03c1b000",
            "cycle": 1, "outcome": outcome,
            "size":"2 commits · 3 files changed, 41 insertions(+), 7 deletions(-)",
            "title":"Fix palette contrast in dark mode","body":"Muted text fell below 4.5:1.\n- Darken the overlay",
            "step": step, "waiting":"item"}
    }))
    .unwrap();
    let repository: Repository = serde_json::from_value(json!({
        "id":"r","name":"celadon-website","path":"/code/celadon-website","base":"origin/main",
        "github": {"owner":"celadon-theme","name":"website","facts": {
            "name_with_owner":"celadon-theme/website","organization":true,"fork":false,
            "public":true,"checked_at":1}}
    }))
    .unwrap();
    (ticket, repository)
}
fn card(ticket: &Ticket, repository: &Repository, allowed: &[&str]) -> ApprovalCard {
    let allowed: Vec<String> = allowed.iter().map(|a| (*a).to_owned()).collect();
    let request = ticket.publishing.as_ref().unwrap();
    let ask = publish_ask(ticket, request, repository, &allowed).unwrap();
    publish_card(ticket, request, repository, ask, &DownCauses::new())
}

#[test]
fn the_push_card_names_the_repository_branch_commit_and_review() {
    let (ticket, repository) = waiting_ticket("push", "passed");
    let card = card(&ticket, &repository, &[]);
    assert_eq!(card.title, "Push this branch to celadon-theme/website?");
    assert_eq!(
        texts(&card),
        [
            (
                "Repository",
                "celadon-theme/website · public · celadon-theme is not an allowed owner".to_owned()
            ),
            (
                "Branch",
                "wiffletree/fix-palette-contrast · not on GitHub yet".to_owned()
            ),
            (
                "Commit",
                "9e03c1b · 2 commits · 3 files changed, 41 insertions(+), 7 deletions(-)"
                    .to_owned()
            ),
            (
                "Review",
                "Cycle 1 passed at this commit · Tests, Correctness".to_owned()
            ),
        ]
    );
    assert_eq!(
        card.note,
        "Wiffletree runs the push itself, for exactly this commit. If the branch has moved by the time you answer, nothing is pushed. Opening the pull request is a separate approval."
    );
    assert_eq!(card.approve, "Push once");
    assert!(card.description.is_none() && card.findings.is_empty() && card.would_send.is_none());
    // A branch the host pushed before, as when its pull request was then denied, is on GitHub.
    let (mut ticket, repository) = waiting_ticket("push", "passed");
    ticket.pushed = Some("4c2a9f1000".into());
    assert_eq!(
        texts(&self::card(&ticket, &repository, &[]))[1],
        ("Branch", "wiffletree/fix-palette-contrast".to_owned())
    );
}

/// Each row's label and its value as the Inbox item's text.
fn texts(card: &ApprovalCard) -> Vec<(&'static str, String)> {
    (card.rows.iter())
        .map(|(label, value)| (*label, value.text()))
        .collect()
}

fn pull_request(number: u64, state: &str) -> PullRequest {
    serde_json::from_value(
        json!({"number": number, "url": "u", "state": state, "draft": false,
            "base": "main", "head": "h", "merge_state": "clean", "checks": "success",
            "unresolved_threads": 0, "comments": {}}),
    )
    .unwrap()
}

/// The card an app without the host's field draws says what the host will do.
#[test]
fn a_waiting_push_card_keeps_the_promise_its_reason_was_frozen_with() {
    let (mut ticket, repository) = waiting_ticket("push", "passed");
    ticket.publishing.as_mut().unwrap().ask = Some(PublishAsk::NotAllowed);
    let request = ticket.publishing.as_ref().unwrap();
    let allowed = ["celadon-theme".to_owned()];
    let note = waiting_card(&ticket, request, &repository, &allowed, &DownCauses::new()).note;
    assert!(
        note.ends_with("Opening the pull request is a separate approval."),
        "{note}"
    );
}

#[test]
fn a_waiting_push_card_says_whether_the_pull_request_will_ask() {
    let (mut ticket, repository) = waiting_ticket("push", "passed");
    let note = |ticket: &Ticket, allowed: &[String]| {
        waiting_card(
            ticket,
            ticket.publishing.as_ref().unwrap(),
            &repository,
            allowed,
            &DownCauses::new(),
        )
        .note
    };
    let allowed = ["celadon-theme".to_owned()];
    assert!(note(&ticket, &[]).ends_with("Opening the pull request is a separate approval."));
    // The owner was ticked while the item waited: the pull request no longer asks.
    let ticked = waiting_card(
        &ticket,
        ticket.publishing.as_ref().unwrap(),
        &repository,
        &allowed,
        &DownCauses::new(),
    );
    assert_eq!(
        ticked.note,
        "Wiffletree runs the push itself, for exactly this commit. If the branch has moved by the time you answer, nothing is pushed. Wiffletree then opens the pull request without asking again."
    );
    assert_eq!(
        ticked.rows[0].1.text(),
        "celadon-theme/website · public · celadon-theme is an allowed owner"
    );
    assert_eq!(ticked.approve, "Push once");
    // Another pull request after a closed one asks in every repository.
    ticket.pull_request = Some(pull_request(45, "closed"));
    assert!(note(&ticket, &allowed).ends_with("Opening the pull request is a separate approval."));
}

#[test]
fn the_pull_request_card_shows_the_title_and_description_in_full() {
    let (ticket, repository) = waiting_ticket("open_pull_request", "passed");
    let card = card(&ticket, &repository, &[]);
    assert_eq!(
        card.title,
        "Open this pull request in celadon-theme/website?"
    );
    assert_eq!(
        texts(&card)[1],
        (
            "Branches",
            "wiffletree/fix-palette-contrast → main".to_owned()
        )
    );
    assert_eq!(
        texts(&card)[3],
        ("Title", "Fix palette contrast in dark mode".to_owned())
    );
    assert_eq!(
        card.description.as_deref(),
        Some("Muted text fell below 4.5:1.\n- Darken the overlay")
    );
    assert_eq!(card.approve, "Open pull request");
    // The Inbox item's own text leaves the description to the card.
    assert!(!card.text().contains("Darken the overlay"));
}

#[test]
fn a_later_push_card_names_the_pull_request_it_updates() {
    let (mut ticket, repository) = waiting_ticket("push", "passed");
    ticket.pull_request = Some(pull_request(212, "open"));
    assert_eq!(ticket.open_pull_request().map(|pr| pr.number), Some(212));
    let request = ticket.publishing.as_mut().unwrap();
    (request.title, request.body) = (None, None);
    let card = card(&ticket, &repository, &[]);
    assert_eq!(card.title, "Push 2 new commits to celadon-theme/website?");
    assert_eq!(
        texts(&card)[1],
        (
            "Updates",
            "PR #212 · wiffletree/fix-palette-contrast".to_owned()
        )
    );
    assert!(!card.note.contains("pull request"));
    ticket.publishing.as_mut().unwrap().size = "1 commit · 1 file changed".into();
    assert_eq!(
        self::card(&ticket, &repository, &[]).title,
        "Push 1 new commit to celadon-theme/website?"
    );
}

#[test]
fn a_card_that_moves_the_pull_requests_base_names_where_it_moves() {
    let (mut ticket, repository) = waiting_ticket("edit_pull_request", "passed");
    let mut open = pull_request(731, "open");
    open.base = "wiffletree/parent".into();
    ticket.pull_request = Some(open);
    let request = ticket.publishing.as_mut().unwrap();
    (request.title, request.body) = (None, None);
    (request.edits, request.retargets) = (Some(731), true);
    let card = card(&ticket, &repository, &[]);
    assert_eq!(
        card.title,
        "Change the base of PR #731 in celadon-theme/website?"
    );
    assert_eq!(
        row(&card, "Moves base").as_deref(),
        Some("wiffletree/parent → main")
    );
    assert_eq!(
        card.note,
        "The pull request then opens into main; nothing is merged."
    );

    // One approval after a blocked review names the move it would send.
    ticket.verification.as_mut().unwrap().outcome = VerificationOutcome::Blocked;
    let request = ticket.publishing.as_mut().unwrap();
    request.step = PublishStep::Push;
    request.body = Some("Why".into());
    let card = self::card(&ticket, &repository, &["celadon-theme"]);
    assert_eq!(
        card.would_send.as_deref(),
        Some(
            "Push wiffletree/fix-palette-contrast at 9e03c1b and change PR #731’s description and its base to main"
        )
    );
}

#[test]
fn the_blocked_review_card_lists_the_open_findings_and_what_one_approval_would_send() {
    let (mut ticket, repository) = waiting_ticket("push", "blocked");
    let mut untriaged = entry("F6", EntryStatus::Untriaged);
    untriaged.finding.location = "crates/workspace-desktop/src/tree.rs:88".into();
    ticket.ledger = vec![entry("F2", EntryStatus::Fixed), untriaged];
    let card = card(&ticket, &repository, &["celadon-theme"]);
    assert_eq!(
        card.title,
        "Publish this ticket although its review ended blocked?"
    );
    assert_eq!(
        card.rows[0].1.text(),
        "celadon-theme/website · public · celadon-theme is an allowed owner"
    );
    assert_eq!(
        texts(&card).last().unwrap(),
        &(
            "Review",
            "Cycle 1 at 9e03c1b, 1 of 3 rounds · Tests passed · Correctness failed".to_owned()
        )
    );
    assert_eq!(
        card.findings,
        [(
            "F6 · non-blocking · Correctness · crates/workspace-desktop/src/tree.rs:88".to_owned(),
            "Matching is case-sensitive. Not triaged yet.".to_owned()
        )]
    );
    assert_eq!(
        card.would_send.as_deref(),
        Some(
            "Push wiffletree/fix-palette-contrast at 9e03c1b and open its pull request, “Fix palette contrast in dark mode”"
        )
    );
    assert_eq!(card.approve, "Publish anyway");
    assert!(card.description.is_some());
    // Where the owner is not allowed, the same notice and findings are on each step's card.
    let step = self::card(&ticket, &repository, &[]);
    assert_eq!(step.title, "Push this branch to celadon-theme/website?");
    assert_eq!(step.findings, card.findings);
    assert!(step.would_send.is_none());
}

/// The waiting ticket after a re-check: cycle 1, "Full", passed at `9e03c1b` with three
/// verifiers, and cycle 2, the re-check "Light" by Correctness, ended `outcome` at the commit
/// being pushed.
fn rechecked_ticket(outcome: &str) -> (Ticket, Repository) {
    let (mut ticket, repository) = waiting_ticket("push", outcome);
    let level = |name: &str, kind| {
        Some(CycleLevel {
            name: name.into(),
            kind,
        })
    };
    let mut full = ticket.verification.take().unwrap();
    full.outcome = VerificationOutcome::Passed;
    full.level = level("Full", LevelKind::FullReview);
    full.rounds[0].verifiers = ["Tests", "Correctness", "Regressions"]
        .map(|focus| run(focus, VerifierResult::Passed))
        .to_vec();
    let result = match outcome {
        "passed" => VerifierResult::Passed,
        _ => VerifierResult::Failed,
    };
    let mut recheck = full.clone();
    recheck.cycle = 2;
    recheck.outcome = serde_json::from_value(json!(outcome)).unwrap();
    recheck.level = level("Light", LevelKind::Recheck);
    recheck.rounds[0].commit = "b41d2aa000".into();
    recheck.rounds[0].verifiers = vec![run("Correctness", result)];
    ticket.previous_cycles = vec![full];
    ticket.verification = Some(recheck);
    ticket.publishing.as_mut().unwrap().commit = "b41d2aa000".into();
    (ticket, repository)
}

fn row(card: &ApprovalCard, label: &str) -> Option<String> {
    card.rows
        .iter()
        .find(|(name, _)| *name == label)
        .map(|(_, value)| value.text())
}

#[test]
fn the_review_row_names_the_level_and_a_re_check_shows_the_full_review_it_rests_on() {
    // After a full review: one row.
    let (mut ticket, repository) = rechecked_ticket("passed");
    let recheck = ticket
        .verification
        .replace(ticket.previous_cycles.remove(0));
    ticket.publishing.as_mut().unwrap().commit = "9e03c1b000".into();
    let full = card(&ticket, &repository, &[]);
    assert_eq!(
        row(&full, "Review").as_deref(),
        Some("Cycle 1 · Full passed at this commit · Tests, Correctness, Regressions")
    );
    assert_eq!(row(&full, "Last full review"), None);

    // After a re-check: the row after Review names the last full review and its commit.
    let (ticket, repository) = rechecked_ticket("passed");
    assert_eq!(ticket.verification, recheck);
    let rechecked = card(&ticket, &repository, &[]);
    let rows = texts(&rechecked);
    assert_eq!(
        rows[rows.len() - 2..].iter().collect::<Vec<_>>(),
        [
            &(
                "Review",
                "Cycle 2 · Light re-check passed at this commit · Correctness".to_owned()
            ),
            &(
                "Last full review",
                "Cycle 1 · Full passed at 9e03c1b · Tests, Correctness, Regressions".to_owned()
            ),
        ]
    );
    assert!(rechecked.text().contains(
        "Last full review: Cycle 1 · Full passed at 9e03c1b · Tests, Correctness, Regressions"
    ));

    // A cycle recorded before levels reads as before and counts as a full review.
    let (ticket, repository) = waiting_ticket("push", "passed");
    let before = card(&ticket, &repository, &[]);
    assert_eq!(
        row(&before, "Review").as_deref(),
        Some("Cycle 1 passed at this commit · Tests, Correctness")
    );
    assert_eq!(row(&before, "Last full review"), None);
}

#[test]
fn a_blocked_re_check_asks_at_every_level_and_shows_the_last_full_review() {
    let (mut ticket, repository) = rechecked_ticket("blocked");
    ticket.ledger = vec![entry("F6", EntryStatus::Open)];
    let request = ticket.publishing.clone().unwrap();
    let allowed = vec!["celadon-theme".to_owned()];

    assert_eq!(
        publish_ask(&ticket, &request, &repository, &allowed),
        Some(PublishAsk::BlockedReview)
    );
    let card = card(&ticket, &repository, &["celadon-theme"]);
    assert_eq!(
        card.title,
        "Publish this ticket although its review ended blocked?"
    );
    assert_eq!(
        row(&card, "Review").as_deref(),
        Some("Cycle 2 · Light re-check at b41d2aa, 1 of 3 rounds · Correctness failed")
    );
    assert_eq!(
        row(&card, "Last full review").as_deref(),
        Some("Cycle 1 · Full passed at 9e03c1b · Tests, Correctness, Regressions")
    );
    assert_eq!(card.findings.len(), 1);

    // A passed re-check publishes as any passed review does.
    let (ticket, repository) = rechecked_ticket("passed");
    let request = ticket.publishing.clone().unwrap();
    assert_eq!(publish_ask(&ticket, &request, &repository, &allowed), None);
}

#[test]
fn a_step_waits_only_where_the_rules_require() {
    let (mut ticket, repository) = waiting_ticket("push", "passed");
    let allowed = vec!["celadon-theme".to_owned()];
    let ask = |ticket: &Ticket, allowed: &[String]| {
        publish_ask(
            ticket,
            ticket.publishing.as_ref().unwrap(),
            &repository,
            allowed,
        )
    };
    assert_eq!(ask(&ticket, &[]), Some(PublishAsk::NotAllowed));
    assert_eq!(ask(&ticket, &allowed), None);
    // A blocked review asks even where the owner is allowed, until the human approved the commit.
    ticket.verification.as_mut().unwrap().outcome = VerificationOutcome::Blocked;
    assert_eq!(ask(&ticket, &allowed), Some(PublishAsk::BlockedReview));
    ticket.publishing.as_mut().unwrap().blocked_review_approved = true;
    assert_eq!(ask(&ticket, &allowed), None);
    assert_eq!(ask(&ticket, &[]), Some(PublishAsk::NotAllowed));
    // The coordinator's waiver stands where the owner is allowed, but not before another
    // pull request after an ended one.
    ticket.publishing.as_mut().unwrap().blocked_review_approved = false;
    ticket.publishing.as_mut().unwrap().waived = Some(CommitWaiver {
        reason: "F1 is acceptable".into(),
        commits: vec![],
    });
    assert_eq!(ask(&ticket, &allowed), None);
    assert_eq!(ask(&ticket, &[]), Some(PublishAsk::NotAllowed));
    ticket.pull_request = Some(pull_request(45, "merged"));
    ticket.publishing.as_mut().unwrap().step = PublishStep::OpenPullRequest;
    assert_eq!(ask(&ticket, &allowed), Some(PublishAsk::EndedPullRequest));
    // A closed or merged pull request asks before another is opened, and only then.
    let (mut ticket, _) = waiting_ticket("push", "passed");
    ticket.pull_request = Some(pull_request(45, "closed"));
    assert_eq!(ticket.open_pull_request(), None);
    assert_eq!(ask(&ticket, &allowed), None);
    ticket.publishing.as_mut().unwrap().step = PublishStep::OpenPullRequest;
    assert_eq!(ask(&ticket, &allowed), Some(PublishAsk::EndedPullRequest));
    assert_eq!(
        ended_pull_request_notice(&ticket).as_deref(),
        Some("PR #45 was closed without merging")
    );
}
