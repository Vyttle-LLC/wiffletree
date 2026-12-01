//! Ticket verification through the host's tools: one call, pinned commits, read-only
//! verifiers, failures back to the implementer and a capped number of rounds.
mod common;
use common::git;
use serde_json::{Value, json};
use std::path::Path;
use workspace_core::*;
use workspace_host::Host;

fn profile(provider: Provider, model: &str, effort: &str) -> ModelProfile {
    ModelProfile {
        provider,
        model: model.into(),
        effort: effort.into(),
    }
}

/// A verifier, and the provider whose second opinion it is: its row starts there and waits
/// rather than moving on.
fn verifier(role: Role, focus: &str, lens: Option<Provider>) -> (VerifierConfig, Option<Provider>) {
    let config = VerifierConfig {
        role,
        focus: focus.into(),
        instruction: Some(format!("Check {focus}")),
    };
    (config, lens)
}
fn configs(verifiers: Vec<(VerifierConfig, Option<Provider>)>) -> Vec<VerifierConfig> {
    verifiers.into_iter().map(|(config, _)| config).collect()
}
/// A provider's lens: Opus at high on Claude, GPT 6.1 Sol at high on Codex.
fn lens(provider: Provider) -> ModelProfile {
    match provider {
        Provider::Claude => profile(Provider::Claude, "opus", "high"),
        Provider::Codex => profile(Provider::Codex, "gpt-6.1-sol", "high"),
    }
}
/// Saves `focus`'s row as `first` alone, which waits rather than moving on.
fn set_row(host: &mut Host, focus: &str, first: ModelProfile) {
    set_line(host, focus, first, Then::Wait);
}
fn set_line(host: &mut Host, focus: &str, first: ModelProfile, then: Then) {
    let mut selection = host.model_selection().unwrap();
    let job = Job::Verifier {
        focus: focus.into(),
    };
    selection.row_mut(&job).unwrap().main = Line { first, then };
    host.set_model_selection(&selection).unwrap();
}

/// The SH-1171 setting: a Claude tester, a Codex tester and a style reviewer.
fn three_verifiers() -> Vec<(VerifierConfig, Option<Provider>)> {
    vec![
        verifier(Role::Tester, "Claude", Some(Provider::Claude)),
        verifier(Role::Tester, "Codex", Some(Provider::Codex)),
        verifier(Role::Reviewer, "Style", None),
    ]
}

/// What a turn does first: takes every queued message as its input.
fn take_input(host: &mut Host, session: &str) {
    for message in host.messages(session, None, 100).unwrap() {
        if message.receipt == Receipt::Queued {
            host.advance_receipt(&message.id, Receipt::Delivered)
                .unwrap();
        }
    }
}

/// An evidenced blocking finding summarized as `summary`.
fn blocking(summary: &str) -> Value {
    json!({"severity":"blocking","location":"src/calls.rs:42","summary":summary,
        "trigger":"A call arrives while the line is busy","evidence":"calls::busy_line fails"})
}

struct Fixture {
    _directory: tempfile::TempDir,
    host: Host,
    coordinator: Session,
    implementer: Session,
    ticket: Ticket,
}
impl Fixture {
    /// A ticket whose implementer committed work and reported ready, with `verifiers` and `cap`.
    fn ready(verifiers: Vec<(VerifierConfig, Option<Provider>)>, cap: u32) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path().join("web");
        std::fs::create_dir_all(&repository).unwrap();
        git(&repository, &["init", "-q", "-b", "main"]);
        git(
            &repository,
            &["commit", "-q", "--allow-empty", "-m", "Base"],
        );
        let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
        host.set_workspaces_dir(directory.path().join("workspaces").to_str().unwrap())
            .unwrap();
        let lenses: Vec<_> = (verifiers.iter())
            .filter_map(|(config, lens)| Some((config.focus.clone(), (*lens)?)))
            .collect();
        host.set_verification(VerificationSettings::one_level(configs(verifiers), cap, 2))
            .unwrap();
        for (focus, provider) in lenses {
            set_row(&mut host, &focus, lens(provider));
        }
        let project = host.create_project("Calls").unwrap();
        let coordinator = host.sessions().unwrap().remove(0);
        let repository = host
            .attach_repository(&project.id, repository.to_str().unwrap(), "main")
            .unwrap();
        let ticket = host
            .create_ticket(
                &coordinator.id,
                &repository.id,
                "Fix calls",
                "Fix inbound calls",
            )
            .unwrap();
        let implementer = host
            .assign_ticket(&ticket.id, Role::Implementer, Provider::Codex, "Fix", None)
            .unwrap();
        let mut fixture = Self {
            _directory: directory,
            host,
            coordinator,
            implementer,
            ticket,
        };
        let implementer = fixture.implementer.id.clone();
        fixture.handled(&implementer);
        fixture.commit("fix.txt", "one");
        fixture
            .report(&implementer, "ready", "ready_for_testing")
            .unwrap();
        fixture
    }
    fn worktree(&self) -> &Path {
        Path::new(&self.ticket.worktree)
    }
    fn commit(&mut self, file: &str, content: &str) -> String {
        std::fs::write(self.worktree().join(file), content).unwrap();
        git(self.worktree(), &["add", file]);
        git(self.worktree(), &["commit", "-q", "-m", content]);
        git(self.worktree(), &["rev-parse", "HEAD"])
    }
    /// Reports from within `session`'s turn, which first took its queued input.
    fn report(&mut self, session: &str, id: &str, kind: &str) -> anyhow::Result<Value> {
        take_input(&mut self.host, session);
        self.host.agent_tool(
            session,
            "report",
            json!({"message_id":id,"kind":kind,"body":format!("{kind} evidence from {session}"),
                "blocked_on":"needs the CI plan"}),
        )
    }
    /// Reports `kind` with `findings` from within `session`'s turn.
    fn report_findings(
        &mut self,
        session: &str,
        id: &str,
        kind: &str,
        findings: Value,
    ) -> anyhow::Result<Value> {
        take_input(&mut self.host, session);
        self.host.agent_tool(
            session,
            "report",
            json!({"message_id":id,"kind":kind,"body":format!("{kind} evidence from {session}"),"findings":findings,
                "blocked_on":"needs the CI plan"}),
        )
    }
    /// Fails with one evidenced blocking finding, summarized as `id`.
    fn fail(&mut self, session: &str, id: &str) -> anyhow::Result<Value> {
        self.report_findings(session, id, "failed", json!([blocking(id)]))
    }
    fn verify(&mut self) -> anyhow::Result<Ticket> {
        let id = self.ticket.id.clone();
        let coordinator = self.coordinator.id.clone();
        Ok(serde_json::from_value(self.host.agent_tool(
            &coordinator,
            "verify_ticket",
            common::verify_args(&id),
        )?)?)
    }
    fn current(&self) -> Ticket {
        self.host.ticket(&self.ticket.id).unwrap()
    }
    /// Each verifier's session id, by focus.
    fn verifier(&self, focus: &str) -> String {
        self.current()
            .verification
            .unwrap()
            .rounds
            .iter()
            .flat_map(|r| r.verifiers.clone())
            .find(|v| v.focus == focus)
            .unwrap()
            .session_id
    }
    fn archived(&self, session: &str) -> bool {
        self.host.session(session).unwrap().archived
    }
    fn round(&self) -> VerificationRound {
        self.current()
            .verification
            .unwrap()
            .current_round()
            .unwrap()
            .clone()
    }
    /// Messages to `session` that would start its next turn: queued and not quiet.
    fn waking(&self, session: &str) -> Vec<Message> {
        let quiet = self.quiet_ids(session);
        self.host
            .messages(session, None, 100)
            .unwrap()
            .into_iter()
            .filter(|m| m.receipt == Receipt::Queued && !quiet.contains(&m.id))
            .collect()
    }
    fn quiet_ids(&self, session: &str) -> Vec<String> {
        let db = rusqlite::Connection::open(self.host.home.join("workspace.sqlite3")).unwrap();
        db.prepare("SELECT id FROM messages WHERE recipient=?1 AND quiet=1")
            .unwrap()
            .query_map([session], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }
    /// Marks everything queued for the coordinator as handled, as a turn would.
    fn coordinator_reads(&mut self) {
        let id = self.coordinator.id.clone();
        self.handled(&id);
    }
    fn handled(&mut self, session: &str) {
        for message in self.host.messages(session, None, 100).unwrap() {
            if message.receipt == Receipt::Queued {
                for receipt in [
                    Receipt::Delivered,
                    Receipt::Acknowledged,
                    Receipt::Completed,
                ] {
                    self.host.advance_receipt(&message.id, receipt).unwrap();
                }
            }
        }
    }
}

#[test]
fn one_call_starts_every_verifier_on_the_same_commit() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    let head = git(f.worktree(), &["rev-parse", "HEAD"]);

    let ticket = f.verify().unwrap();

    assert_eq!(ticket.state, TicketState::Verifying);
    let verification = ticket.verification.unwrap();
    assert_eq!(verification.outcome, VerificationOutcome::Running);
    assert_eq!(verification.max_rounds, 2);
    let round = &verification.rounds[0];
    assert_eq!((round.round, round.commit.as_str()), (1, head.as_str()));
    assert_eq!(round.verifiers.len(), 3);
    for run in &round.verifiers {
        let session = f.host.session(&run.session_id).unwrap();
        assert_eq!(session.parent_id.as_ref(), Some(&f.coordinator.id));
        let runtime = f.host.session_runtime(&run.session_id).unwrap();
        assert_eq!(runtime.workdir.as_ref(), Some(&f.ticket.worktree));
        assert_eq!(runtime.focus.as_deref(), Some(run.focus.as_str()));
        let message = f.host.message(&run.message_id).unwrap();
        assert_eq!(message.recipient, run.session_id);
        assert_eq!(message.sender.as_ref(), Some(&f.coordinator.id));
        assert!(message.body.contains(&head), "{}", message.body);
        assert!(message.body.contains(&format!("Check {}", run.focus)));
    }
    // Only the first tester owns the full suite; the second is told so.
    let bodies: Vec<String> = round
        .verifiers
        .iter()
        .map(|run| f.host.message(&run.message_id).unwrap().body)
        .collect();
    assert!(!bodies[0].contains("Suite owner:"));
    assert!(
        bodies[1].contains("Suite owner: Tester · Claude."),
        "{}",
        bodies[1]
    );
    assert!(
        !bodies[2].contains("Suite owner:"),
        "a reviewer never runs it"
    );
    let providers: Vec<_> = round
        .verifiers
        .iter()
        .map(|v| f.host.session(&v.session_id).unwrap().provider)
        .collect();
    assert_eq!(
        providers[..2],
        [Provider::Claude, Provider::Codex],
        "each tester runs on its configured provider"
    );
}

#[test]
fn verify_ticket_refuses_dirty_and_running_cycles_but_starts_any_number_of_verifiers() {
    let mut many = three_verifiers();
    for focus in ["A", "B", "C", "D"] {
        many.push(verifier(Role::Reviewer, focus, None));
    }
    let mut f = Fixture::ready(many, 2);
    let sessions = f.host.sessions().unwrap().len();

    std::fs::write(f.worktree().join("scratch.txt"), "draft").unwrap();
    let dirty = f.verify().unwrap_err().to_string();
    assert!(dirty.contains("uncommitted or untracked"), "{dirty}");
    assert_eq!(
        f.host.sessions().unwrap().len(),
        sessions,
        "no verifier started"
    );
    std::fs::remove_file(f.worktree().join("scratch.txt")).unwrap();

    let ticket = f.verify().unwrap();
    let round = &ticket.verification.unwrap().rounds[0];
    assert_eq!(round.verifiers.len(), 7);
    assert_eq!(f.host.sessions().unwrap().len(), sessions + 7);
    for run in &round.verifiers {
        assert_eq!(
            f.host.message(&run.message_id).unwrap().recipient,
            run.session_id
        );
    }
    assert_eq!(f.current().state, TicketState::Verifying);
    let running = f.verify().unwrap_err().to_string();
    assert!(running.contains("already running"), "{running}");
}

#[test]
fn an_unready_ticket_starts_no_verifier() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    let db = rusqlite::Connection::open(f.host.home.join("workspace.sqlite3")).unwrap();
    db.execute(
        "UPDATE tickets SET data=json_set(data,'$.state','assigned') WHERE id=?1",
        [&f.ticket.id],
    )
    .unwrap();
    let sessions = f.host.sessions().unwrap().len();

    let refused = f.verify().unwrap_err().to_string();

    assert!(refused.contains("ready_for_testing"), "{refused}");
    assert_eq!(f.host.sessions().unwrap().len(), sessions);
    assert!(f.current().verification.is_none());
}

#[test]
fn a_first_pass_neither_passes_the_ticket_nor_allows_acceptance() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.verify().unwrap();
    let claude = f.verifier("Claude");

    f.report(&claude, "pass", "passed").unwrap();

    assert_eq!(f.current().state, TicketState::Verifying);
    let agents: Vec<Session> = f.host.sessions().unwrap();
    let refused = f
        .host
        .agent_tool(
            &f.coordinator.id,
            "accept_ticket",
            json!({"ticket_id":f.ticket.id}),
        )
        .unwrap_err()
        .to_string();
    assert!(refused.contains("cycle 1 is still running"), "{refused}");
    assert_eq!(f.current().state, TicketState::Verifying);
    assert_eq!(f.host.sessions().unwrap(), agents);
    assert!(f.worktree().exists());
}

#[test]
fn everyone_passing_wakes_the_coordinator_once_with_each_verifier_and_the_commit() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.coordinator_reads();
    let ticket = f.verify().unwrap();
    let commit = ticket.verification.unwrap().rounds[0].commit.clone();
    for focus in ["Claude", "Codex", "Style"] {
        assert!(f.waking(&f.coordinator.id).is_empty());
        let session = f.verifier(focus);
        f.report(&session, "pass", "passed").unwrap();
    }

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Passed);
    assert_eq!(
        ticket.verification.as_ref().unwrap().outcome,
        VerificationOutcome::Passed
    );
    let waking = f.waking(&f.coordinator.id);
    assert_eq!(waking.len(), 1, "{waking:?}");
    for name in [
        "Tester · Claude",
        "Tester · Codex",
        "Reviewer · Style",
        &commit,
    ] {
        assert!(waking[0].body.contains(name), "{name}\n{}", waking[0].body);
    }
    assert_eq!(
        f.quiet_ids(&f.coordinator.id).len(),
        3,
        "the three verdicts ride along"
    );

    f.host
        .agent_tool(
            &f.coordinator.id,
            "accept_ticket",
            json!({"ticket_id":f.ticket.id}),
        )
        .unwrap();
    assert_eq!(f.current().state, TicketState::Accepted);
}

#[test]
fn a_failure_goes_to_the_implementer_and_only_failed_verifiers_re_run() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.coordinator_reads();
    f.verify().unwrap();
    let (claude, codex, style) = (
        f.verifier("Claude"),
        f.verifier("Codex"),
        f.verifier("Style"),
    );
    let before = |f: &Fixture, session: &str| f.host.messages(session, None, 100).unwrap().len();
    let (claude_before, style_before) = (before(&f, &claude), before(&f, &style));
    f.report(&claude, "pass", "passed").unwrap();
    f.fail(&codex, "fail").unwrap();
    f.report(&style, "pass", "passed").unwrap();

    assert_eq!(f.current().state, TicketState::Failed);
    assert!(
        f.waking(&f.coordinator.id).is_empty(),
        "the coordinator has no turn started by the reports"
    );
    let sent = f.waking(&f.implementer.id);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].id, format!("verification:{}:1:1", f.ticket.id));
    assert_eq!(sent[0].sender, None, "sent as Wiffletree");
    assert_eq!(host_notice(&sent[0].id), Some("Wiffletree"));
    assert!(
        sent[0].body.contains("F1 · src/calls.rs:42 · fail"),
        "{}",
        sent[0].body
    );
    assert!(!sent[0].body.contains("evidence from"), "{}", sent[0].body);

    // Ready with unsaved work is refused and starts nothing.
    std::fs::write(f.worktree().join("fix.txt"), "two").unwrap();
    let refused = f
        .report(&f.implementer.id.clone(), "dirty", "ready_for_testing")
        .unwrap_err()
        .to_string();
    assert!(refused.contains("commit or discard"), "{refused}");
    assert_eq!(f.round().round, 1);

    let fixed = f.commit("fix.txt", "two");
    f.report(&f.implementer.id.clone(), "fixed", "ready_for_testing")
        .unwrap();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Verifying);
    let round = f.round();
    assert_eq!((round.round, round.commit.as_str()), (2, fixed.as_str()));
    assert_eq!(
        round
            .verifiers
            .iter()
            .map(|v| v.session_id.as_str())
            .collect::<Vec<_>>(),
        [codex.as_str()],
        "the Codex tester re-runs in the same session"
    );
    assert_eq!(before(&f, &claude), claude_before);
    assert_eq!(before(&f, &style), style_before);
    assert!(f.waking(&f.coordinator.id).is_empty());

    f.report(&codex, "pass-2", "passed").unwrap();
    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Passed);
    let summary = &f.waking(&f.coordinator.id)[0].body;
    assert!(summary.contains(&fixed), "{summary}");
}

#[test]
fn the_round_cap_blocks_the_ticket_and_wakes_the_coordinator_once() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.coordinator_reads();
    f.verify().unwrap();
    let (claude, codex, style) = (
        f.verifier("Claude"),
        f.verifier("Codex"),
        f.verifier("Style"),
    );
    f.report(&claude, "pass", "passed").unwrap();
    f.report(&style, "pass", "passed").unwrap();
    f.fail(&codex, "fail-1").unwrap();
    f.commit("fix.txt", "two");
    f.report(&f.implementer.id.clone(), "fixed", "ready_for_testing")
        .unwrap();
    let implementer_messages = f.host.messages(&f.implementer.id, None, 100).unwrap().len();

    f.fail(&codex, "fail-2").unwrap();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Blocked);
    assert_eq!(
        ticket.verification.unwrap().outcome,
        VerificationOutcome::Blocked
    );
    assert_eq!(
        f.host.messages(&f.implementer.id, None, 100).unwrap().len(),
        implementer_messages,
        "no third request"
    );
    let waking = f.waking(&f.coordinator.id);
    assert_eq!(waking.len(), 1, "{waking:?}");
    for expected in [
        "cycle 1, full review 1 of 2 (Full), 2 of 2 rounds",
        "round cap of 2",
        "Open findings:\n- F2 · src/calls.rs:42 · fail-2",
    ] {
        assert!(
            waking[0].body.contains(expected),
            "{expected}\n{}",
            waking[0].body
        );
    }
    assert!(
        f.host.snapshot().unwrap().attention.is_empty(),
        "the human's inbox gains nothing"
    );

    // A later call starts a fresh cycle with every verifier.
    f.report(&f.implementer.id.clone(), "again", "ready_for_testing")
        .unwrap();
    let fresh = f.verify().unwrap().verification.unwrap();
    assert_eq!(fresh.cycle, 2);
    assert_eq!(fresh.rounds[0].verifiers.len(), 3);
}

#[test]
fn a_cap_of_three_allows_a_third_round() {
    let mut f = Fixture::ready(vec![verifier(Role::Tester, "Codex", None)], 3);
    f.verify().unwrap();
    let codex = f.verifier("Codex");
    for round in 1..=2 {
        f.fail(&codex, &format!("fail-{round}")).unwrap();
        f.commit("fix.txt", &format!("fix {round}"));
        f.report(
            &f.implementer.id.clone(),
            &format!("fixed-{round}"),
            "ready_for_testing",
        )
        .unwrap();
    }
    assert_eq!(f.round().round, 3);
    assert_eq!(f.current().state, TicketState::Verifying);
}

#[test]
fn a_blocked_verifier_blocks_the_ticket_after_its_round_without_another_round() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.coordinator_reads();
    f.verify().unwrap();
    f.report(&f.verifier("Claude"), "pass", "passed").unwrap();
    f.fail(&f.verifier("Codex"), "fail").unwrap();
    f.report(&f.verifier("Style"), "blocked", "blocked")
        .unwrap();

    assert_eq!(f.current().state, TicketState::Blocked);
    assert_eq!(f.current().verification.unwrap().rounds.len(), 1);
    let waking = f.waking(&f.coordinator.id);
    assert_eq!(waking.len(), 1);
    assert!(
        waking[0].body.contains("blocked evidence from"),
        "{}",
        waking[0].body
    );
    assert!(
        f.waking(&f.implementer.id).is_empty(),
        "no failure is sent for another round"
    );
}

#[test]
fn a_verifier_that_changes_the_worktree_fails_whatever_it_reported() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.verify().unwrap();
    let claude = f.verifier("Claude");
    f.report(&claude, "pass", "passed").unwrap();
    f.commit("verifier.txt", "sneaky");

    f.report(&f.verifier("Codex"), "pass", "passed").unwrap();

    let round = f.round();
    let result = |focus: &str| round.verifiers.iter().find(|v| v.focus == focus).unwrap();
    assert_eq!(result("Claude").result, VerifierResult::Passed);
    assert_eq!(result("Claude").reason, None);
    assert_eq!(result("Codex").result, VerifierResult::Failed);
    assert_eq!(
        result("Codex").reason.as_deref(),
        Some("worktree changed during verification")
    );
}

#[test]
fn an_implementer_blocked_between_rounds_ends_the_cycle_and_wakes_the_coordinator() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.coordinator_reads();
    f.verify().unwrap();
    f.report(&f.verifier("Claude"), "pass", "passed").unwrap();
    f.fail(&f.verifier("Codex"), "fail").unwrap();
    f.report(&f.verifier("Style"), "pass", "passed").unwrap();

    f.report(&f.implementer.id.clone(), "stuck", "blocked")
        .unwrap();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Blocked);
    let verification = ticket.verification.unwrap();
    assert_eq!(verification.outcome, VerificationOutcome::Blocked);
    assert_eq!(verification.rounds.len(), 1, "no further round");
    let waking = f.waking(&f.coordinator.id);
    assert_eq!(waking.len(), 1);
    assert_eq!(
        waking[0].id,
        format!("report:{}:stuck", f.implementer.id),
        "the implementer's own report wakes the coordinator"
    );
    assert!(f.host.snapshot().unwrap().attention.is_empty());
}

#[test]
fn a_verdict_after_its_cycle_ended_is_recorded_without_moving_the_ticket() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.coordinator_reads();
    f.verify().unwrap();
    f.report(&f.verifier("Claude"), "pass", "passed").unwrap();
    f.report(&f.implementer.id.clone(), "stuck", "blocked")
        .unwrap();
    f.coordinator_reads();

    let codex = f.verifier("Codex");
    f.fail(&codex, "late").unwrap();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Blocked);
    let verification = ticket.verification.unwrap();
    assert_eq!(verification.outcome, VerificationOutcome::Blocked);
    let run = verification.rounds[0]
        .verifiers
        .iter()
        .find(|v| v.session_id == codex)
        .unwrap();
    assert_eq!(run.result, VerifierResult::Failed);
    assert_eq!(
        run.report_id.as_deref(),
        Some(format!("report:{codex}:late").as_str())
    );
    assert!(f.waking(&f.coordinator.id).is_empty(), "it does not wake");
    assert!(
        f.quiet_ids(&f.coordinator.id)
            .contains(&format!("report:{codex}:late")),
        "it reaches the coordinator in its next batch"
    );
}

#[test]
fn acceptance_refuses_commits_after_the_verified_one() {
    let mut f = Fixture::ready(vec![verifier(Role::Tester, "Codex", None)], 2);
    let verified = f.verify().unwrap().verification.unwrap().rounds[0]
        .commit
        .clone();
    f.report(&f.verifier("Codex"), "pass", "passed").unwrap();
    let moved = f.commit("late.txt", "after");

    let refused = f
        .host
        .agent_tool(
            &f.coordinator.id,
            "accept_ticket",
            json!({"ticket_id":f.ticket.id}),
        )
        .unwrap_err()
        .to_string();

    assert!(
        refused.contains(&verified) && refused.contains(&moved),
        "{refused}"
    );
    assert_eq!(f.current().state, TicketState::Passed);
    assert!(f.worktree().exists());
}

/// A ticket whose one full review, all the cap allows, passed, with two commits after it.
fn passed_then_two_commits() -> (Fixture, [String; 2]) {
    let mut f = Fixture::ready(vec![verifier(Role::Tester, "Codex", None)], 2);
    let mut settings = f.host.settings().verification;
    settings.max_cycles = 1;
    f.host.set_verification(settings).unwrap();
    f.verify().unwrap();
    f.report(&f.verifier("Codex"), "pass", "passed").unwrap();
    let first = f.commit("late.txt", "after");
    let second = f.commit("later.txt", "after that");
    (f, [first, second])
}

#[test]
fn at_the_cap_a_waiver_naming_every_unreviewed_commit_accepts_them() {
    let (mut f, [first, second]) = passed_then_two_commits();

    let refused = f
        .accept(Some(&format!("Read {}; it holds up", &first[..7])))
        .unwrap_err()
        .to_string();
    assert!(refused.contains(&second[..7]), "{refused}");
    assert!(!refused.contains(&first[..7]), "{refused}");
    assert!(f.worktree().exists());

    let waiver = format!("Read {} and {}; both hold up", &first[..7], &second[..9]);
    f.accept(Some(&waiver)).unwrap();
    let accepted = f.current();
    assert_eq!(accepted.state, TicketState::Accepted);
    assert_eq!(accepted.waiver.as_deref(), Some(waiver.as_str()));
    assert_eq!(accepted.waived_commits, [first, second]);
}

#[test]
fn below_the_cap_a_waiver_does_not_cover_unreviewed_commits() {
    // One of two full reviews used: the waiver may cover F1, but not a commit after the review.
    let mut f = blocked_at_the_cap();
    let late = f.commit("late.txt", "after");
    let waiver = format!("F1 is acceptable; read {}", &late[..7]);
    let refused = f.accept(Some(&waiver)).unwrap_err().to_string();
    assert!(refused.ends_with("; verify again"), "{refused}");
    assert_eq!(f.current().state, TicketState::Blocked);
    assert!(f.worktree().exists());
}

/// Records `provider`'s weekly window at `used` percent, resetting in a day.
fn spend(host: &Host, provider: Provider, used: f64) {
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let window = QuotaWindow {
        key: "weekly".into(),
        label: "Weekly".into(),
        used_percent: Some(used),
        observed_at: at,
        duration_mins: Some(10080),
        resets_at: Some(at + 86_400_000),
        status: None,
    };
    host.record_quota(QuotaReading {
        provider,
        account: None,
        observed_at: at,
        source: "test".into(),
        windows: vec![window],
        error: None,
    })
    .unwrap();
}

#[test]
fn each_verifier_starts_on_its_row_and_a_lens_waits_for_its_own_provider() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    spend(&f.host, Provider::Claude, 96.);

    let started = f.verify().unwrap();

    assert_eq!(started.state, TicketState::Verifying);
    // Style's row was copied from the Tester row when the fixture saved the lenses' rows.
    let selection = f.host.model_selection().unwrap();
    let tester = selection.row(&Job::Tester).unwrap().main.clone();
    let codex_then = tester.then.model().unwrap().clone();
    for (focus, expected, waiting) in [
        ("Claude", lens(Provider::Claude), true),
        ("Codex", lens(Provider::Codex), false),
        ("Style", codex_then, false),
    ] {
        let session = f.host.session(&f.verifier(focus)).unwrap();
        assert_eq!(session.provider, expected.provider, "{focus}");
        let runtime = f.host.session_runtime(&session.id).unwrap();
        assert_eq!(runtime.profile, Some(expected), "{focus}");
        assert_eq!(runtime.waiting, waiting, "{focus}");
        let selection = runtime.selection.unwrap();
        assert_eq!(selection.chosen_by, Chooser::Wiffletree);
        if waiting {
            assert!(selection.reason.starts_with("Waits for Claude: its weekly limit is at 96% (moves on at 95%), and no other choice can run."), "{}", selection.reason);
            // The Claude lens waits rather than running on Codex.
            assert!(f.host.hold_reason(&session).unwrap().is_some());
        } else {
            assert_eq!(f.host.hold_reason(&session).unwrap(), None, "{focus}");
        }
    }
}

#[test]
fn a_skipped_verifier_starts_nothing_and_the_others_pass_the_cycle() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    set_line(&mut f.host, "Claude", lens(Provider::Claude), Then::Skip);
    spend(&f.host, Provider::Claude, 96.);
    f.coordinator_reads();
    let agents = f.host.sessions().unwrap().len();

    let cycle = f.verify().unwrap().verification.unwrap();

    let focuses: Vec<&str> = (cycle.rounds[0].verifiers.iter())
        .map(|v| v.focus.as_str())
        .collect();
    assert_eq!(focuses, ["Codex", "Style"]);
    assert_eq!(f.host.sessions().unwrap().len(), agents + 2);
    let reason = "Claude's weekly limit was at 96%; its row says skip";
    assert_eq!(
        cycle.skipped,
        [SkippedVerifier {
            role: Role::Tester,
            focus: "Claude".into(),
            reason: reason.into(),
        }]
    );
    for focus in ["Codex", "Style"] {
        let session = f.verifier(focus);
        f.report(&session, "pass", "passed").unwrap();
    }
    assert_eq!(f.current().state, TicketState::Passed);
    let waking = f.waking(&f.coordinator.id);
    assert_eq!(waking.len(), 1, "{waking:?}");
    let skipped = format!("- Tester · Claude: skipped, {reason}");
    assert!(waking[0].body.contains(&skipped), "{}", waking[0].body);
    f.host
        .agent_tool(
            &f.coordinator.id,
            "accept_ticket",
            json!({"ticket_id":f.ticket.id}),
        )
        .unwrap();
    assert_eq!(f.current().state, TicketState::Accepted);
}

#[test]
fn a_review_whose_every_verifier_would_skip_does_not_start() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    for (focus, provider) in [
        ("Claude", Provider::Claude),
        ("Codex", Provider::Codex),
        ("Style", Provider::Codex),
    ] {
        set_line(&mut f.host, focus, lens(provider), Then::Skip);
    }
    spend(&f.host, Provider::Claude, 96.);
    spend(&f.host, Provider::Codex, 99.);
    let agents = f.host.sessions().unwrap();

    let refused = f.verify().unwrap_err().to_string();

    assert!(
        refused.starts_with("Every verifier of Full would be skipped (Claude: Claude's weekly limit is at 96% (moves on at 95%);"),
        "{refused}"
    );
    assert_eq!(f.host.sessions().unwrap(), agents);
    assert_eq!(f.current().state, TicketState::ReadyForTesting);
}

#[test]
fn a_verifier_with_an_open_finding_waits_instead_of_skipping() {
    let mut f = Fixture::ready(three_verifiers(), 1);
    f.verify().unwrap();
    for focus in ["Claude", "Style"] {
        let session = f.verifier(focus);
        f.report(&session, "pass", "passed").unwrap();
    }
    let codex = f.verifier("Codex");
    f.fail(&codex, "fail-1").unwrap();
    assert_eq!(f.current().state, TicketState::Blocked);
    set_line(&mut f.host, "Codex", lens(Provider::Codex), Then::Skip);
    spend(&f.host, Provider::Codex, 99.);
    f.report(&f.implementer.id.clone(), "again", "ready_for_testing")
        .unwrap();

    let cycle = f.verify().unwrap().verification.unwrap();

    assert!(cycle.skipped.is_empty());
    let codex = f.verifier("Codex");
    assert!(f.host.session_runtime(&codex).unwrap().waiting);
}

#[test]
fn an_invalid_verification_setting_keeps_the_saved_one() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    let saved = f.host.settings();
    let mut duplicate = three_verifiers();
    duplicate.push(verifier(Role::Reviewer, "Codex", None));
    for invalid in [
        VerificationSettings::one_level(configs(duplicate), 2, 2),
        VerificationSettings::one_level(configs(three_verifiers()), 0, 2),
    ] {
        assert!(f.host.set_verification(invalid).is_err());
        assert_eq!(f.host.settings(), saved);
    }
}

#[test]
fn without_a_saved_setting_a_tester_and_two_lens_reviewers_verify_with_caps_of_three_and_two() {
    let directory = tempfile::tempdir().unwrap();
    let host = Host::open_set_up(directory.path()).unwrap();
    let settings = host.settings().verification;
    assert_eq!((settings.max_rounds, settings.max_cycles), (3, 2));
    assert_eq!(settings, VerificationSettings::default());
    let focuses: Vec<_> = settings
        .verifiers
        .iter()
        .map(|v| v.focus.as_str())
        .collect();
    assert_eq!(focuses, ["Tests", "Correctness", "Regressions"]);
}

#[test]
fn a_verdict_answering_an_earlier_cycle_cannot_pass_the_next_one() {
    let mut f = Fixture::ready(vec![verifier(Role::Tester, "Codex", None)], 2);
    f.verify().unwrap();
    let codex = f.verifier("Codex");
    // Its turn takes cycle 1's input, then the implementer ends that cycle.
    take_input(&mut f.host, &codex);
    f.report(&f.implementer.id.clone(), "stuck", "blocked")
        .unwrap();
    f.report(&f.implementer.id.clone(), "again", "ready_for_testing")
        .unwrap();
    f.coordinator_reads();
    let cycle_two = f.verify().unwrap().verification.unwrap();
    assert_eq!(cycle_two.cycle, 2);
    assert!(f.archived(&codex), "the ended cycle retired its verifier");
    assert_ne!(f.verifier("Codex"), codex, "cycle 2 starts a fresh session");
    assert!(
        f.host
            .messages(&codex, None, 100)
            .unwrap()
            .iter()
            .all(|m| !m.id.contains(":2:")),
        "no cycle 2 input reaches the archived session"
    );

    // The cycle-1 turn now passes, while cycle 2's input still waits in its queue.
    f.host
        .agent_tool(
            &codex,
            "report",
            json!({"message_id":"late-pass","kind":"passed","body":"Green on the old commit"}),
        )
        .unwrap();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Verifying);
    let verification = ticket.verification.unwrap();
    assert_eq!(verification.outcome, VerificationOutcome::Running);
    assert_eq!(
        verification.rounds[0].verifiers[0].result,
        VerifierResult::Pending
    );
    assert!(f.waking(&f.coordinator.id).is_empty());

    assert!(
        f.quiet_ids(&f.coordinator.id)
            .contains(&format!("report:{codex}:late-pass")),
        "the archived verifier's verdict still reaches the coordinator's next batch"
    );

    // Cycle 2 runs in a fresh session; its verdict is the one that counts.
    f.report(&f.verifier("Codex"), "pass-2", "passed").unwrap();
    assert_eq!(f.current().state, TicketState::Passed);
}

#[test]
fn a_verdict_after_the_cycle_passed_changes_nothing_and_wakes_no_one() {
    let mut f = Fixture::ready(vec![verifier(Role::Tester, "Codex", None)], 2);
    f.verify().unwrap();
    let codex = f.verifier("Codex");
    f.report(&codex, "pass", "passed").unwrap();
    f.coordinator_reads();
    let passed = f.current().verification;

    f.report(&codex, "second-thoughts", "failed").unwrap();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Passed);
    assert_eq!(ticket.verification, passed);
    assert!(f.waking(&f.coordinator.id).is_empty());
    assert!(
        f.quiet_ids(&f.coordinator.id)
            .contains(&format!("report:{codex}:second-thoughts")),
        "it is stored for the coordinator's next turn"
    );
}

#[test]
fn a_verifier_dropped_from_the_settings_stays_quiet_when_it_reports_late() {
    let mut f = Fixture::ready(vec![verifier(Role::Reviewer, "Old", None)], 2);
    f.verify().unwrap();
    let old = f.verifier("Old");
    take_input(&mut f.host, &old);
    f.report(&f.implementer.id.clone(), "stuck", "blocked")
        .unwrap();
    f.host
        .set_verification(VerificationSettings::one_level(
            configs(vec![verifier(Role::Tester, "New", None)]),
            2,
            2,
        ))
        .unwrap();
    f.report(&f.implementer.id.clone(), "again", "ready_for_testing")
        .unwrap();
    f.verify().unwrap();
    let new = f.verifier("New");
    f.report(&new, "pass", "passed").unwrap();
    f.coordinator_reads();
    let passed = f.current().verification;
    assert_eq!(
        passed.as_ref().unwrap().outcome,
        VerificationOutcome::Passed
    );

    // The dropped reviewer's cycle-1 turn reports at last.
    f.host
        .agent_tool(
            &old,
            "report",
            json!({"message_id":"late-fail","kind":"failed","body":"Style problems on the old commit"}),
        )
        .unwrap();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Passed);
    assert_eq!(ticket.verification, passed);
    assert!(f.waking(&f.coordinator.id).is_empty());
    assert!(
        f.quiet_ids(&f.coordinator.id)
            .contains(&format!("report:{old}:late-fail"))
    );
}

/// `verify_ticket` once the single "Review" verifier's row is `chosen` alone.
fn verify_review(f: &mut Fixture, chosen: ModelProfile) -> anyhow::Result<Value> {
    set_row(&mut f.host, "Review", chosen);
    let coordinator = f.coordinator.id.clone();
    f.host.agent_tool(
        &coordinator,
        "verify_ticket",
        common::verify_args(&f.ticket.id),
    )
}

/// Ends cycle 1 with the implementer blocked, then reports it ready again.
fn ready_for_cycle_two(f: &mut Fixture) {
    f.report(&f.implementer.id.clone(), "stuck", "blocked")
        .unwrap();
    f.report(&f.implementer.id.clone(), "again", "ready_for_testing")
        .unwrap();
    f.coordinator_reads();
}

/// The "Review" verifier of the current cycle's first round.
fn current_review(f: &Fixture) -> String {
    f.current().verification.unwrap().rounds[0].verifiers[0]
        .session_id
        .clone()
}

#[test]
fn a_verifier_whose_row_moved_to_another_provider_starts_a_fresh_session() {
    let mut f = Fixture::ready(
        vec![verifier(Role::Reviewer, "Review", Some(Provider::Claude))],
        2,
    );
    let opus = profile(Provider::Claude, "opus", "high");
    verify_review(&mut f, opus.clone()).unwrap();
    let old = current_review(&f);
    ready_for_cycle_two(&mut f);
    let sol = profile(Provider::Codex, "gpt-6.1-sol", "high");
    verify_review(&mut f, sol.clone()).unwrap();
    let verification = f.current().verification.unwrap();
    assert_eq!(verification.cycle, 2);
    let new = current_review(&f);
    assert_ne!(new, old, "the Claude session is not reused");
    let session = f.host.session(&new).unwrap();
    assert_eq!(session.provider, Provider::Codex);
    let runtime = f.host.session_runtime(&new).unwrap();
    assert_eq!(runtime.profile, Some(sol));
    assert_eq!(runtime.selection.unwrap().reason, "First choice");
    // The old session is retired with its model untouched.
    assert!(f.host.session(&old).unwrap().archived);
    assert_eq!(f.host.session_runtime(&old).unwrap().profile, Some(opus));
}

#[test]
fn a_restored_verifier_at_the_same_profile_reuses_its_session() {
    let mut f = Fixture::ready(vec![verifier(Role::Reviewer, "Review", None)], 2);
    let sonnet = profile(Provider::Claude, "sonnet", "high");
    verify_review(&mut f, sonnet.clone()).unwrap();
    let first = current_review(&f);
    ready_for_cycle_two(&mut f);
    // The ended cycle retired it; only a session the human restores can be reused.
    assert!(f.archived(&first));
    f.host.set_archived(&first, false).unwrap();
    verify_review(&mut f, sonnet.clone()).unwrap();
    assert_eq!(f.current().verification.unwrap().cycle, 2);
    assert_eq!(current_review(&f), first);
    assert!(!f.host.session(&first).unwrap().archived);
    assert_eq!(
        f.host.session_runtime(&first).unwrap().profile,
        Some(sonnet)
    );
}

#[test]
fn a_verifier_retires_as_it_passes_and_the_rest_when_the_cycle_ends() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.verify().unwrap();
    let (claude, codex, style) = (
        f.verifier("Claude"),
        f.verifier("Codex"),
        f.verifier("Style"),
    );
    f.report(&claude, "pass", "passed").unwrap();
    assert!(f.archived(&claude), "a pass is final");
    assert!(!f.archived(&codex) && !f.archived(&style));
    assert_eq!(f.current().state, TicketState::Verifying);
    assert!(!f.host.start_queued_cycles().unwrap(), "the cycle goes on");

    f.fail(&codex, "fail").unwrap();
    f.report(&style, "pass", "passed").unwrap();

    assert!(f.archived(&style));
    assert!(!f.archived(&codex), "the failed verifier re-checks the fix");
    assert_eq!(f.current().state, TicketState::Failed);
    f.commit("fix.txt", "two");
    f.report(&f.implementer.id.clone(), "fixed", "ready_for_testing")
        .unwrap();
    let again: Vec<String> = (f.round().verifiers.iter())
        .map(|run| run.session_id.clone())
        .collect();
    assert_eq!(
        again,
        std::slice::from_ref(&codex),
        "a pass is never re-run"
    );
    f.report(&codex, "pass-2", "passed").unwrap();

    assert_eq!(f.current().state, TicketState::Passed);
    assert!(f.archived(&codex));
    assert!(!f.archived(&f.implementer.id), "the implementer stays");
}

#[test]
fn a_changed_worktree_fails_the_next_reporter_and_leaves_an_archived_pass_standing() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.verify().unwrap();
    let (claude, codex) = (f.verifier("Claude"), f.verifier("Codex"));
    f.report(&claude, "pass", "passed").unwrap();
    f.commit("verifier.txt", "sneaky");
    f.report(&codex, "pass", "passed").unwrap();
    f.report(&f.verifier("Style"), "pass", "passed").unwrap();

    assert!(f.archived(&claude));
    assert!(!f.archived(&codex), "its result failed, so it runs again");
    f.report(&f.implementer.id.clone(), "fixed", "ready_for_testing")
        .unwrap();
    let round = f.round();
    let again: Vec<&str> = (round.verifiers.iter())
        .map(|run| run.focus.as_str())
        .collect();
    assert_eq!(again, ["Codex", "Style"], "both reported after the change");
}

#[test]
fn only_a_pass_retires_a_verifier_in_its_round() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.verify().unwrap();
    let (claude, codex) = (f.verifier("Claude"), f.verifier("Codex"));
    // A failure without evidence counts as a pass, and an evidenced one does not.
    f.report(&claude, "weak", "failed").unwrap();
    assert!(f.archived(&claude));
    f.fail(&codex, "fail").unwrap();
    assert!(!f.archived(&codex));
    f.report(&f.verifier("Style"), "stuck", "blocked").unwrap();
    assert_eq!(f.current().state, TicketState::Blocked);
}

#[test]
fn a_cycle_blocked_by_its_implementer_retires_even_pending_verifiers() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    f.verify().unwrap();
    f.report(&f.verifier("Claude"), "pass", "passed").unwrap();
    let codex = f.verifier("Codex");

    f.report(&f.implementer.id.clone(), "stuck", "blocked")
        .unwrap();

    for focus in ["Claude", "Codex", "Style"] {
        assert!(f.archived(&f.verifier(focus)), "{focus}");
    }
    assert!(!f.archived(&f.implementer.id));

    // The archived verifier's turn still reports; it is recorded and wakes no one.
    f.coordinator_reads();
    f.fail(&codex, "late").unwrap();
    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Blocked);
    let verification = ticket.verification.unwrap();
    assert_eq!(verification.outcome, VerificationOutcome::Blocked);
    assert_eq!(verification.rounds.len(), 1, "no new round");
    let run = verification.rounds[0]
        .verifiers
        .iter()
        .find(|v| v.session_id == codex)
        .unwrap();
    assert_eq!(
        run.result,
        VerifierResult::Failed,
        "recorded for the record"
    );
    assert!(f.waking(&f.coordinator.id).is_empty());
    assert!(f.waking(&f.implementer.id).is_empty());
}

/// Calls `archive_agent` as `caller` on `session`.
fn archive_agent(f: &mut Fixture, caller: &str, session: &str) -> anyhow::Result<Value> {
    f.host
        .agent_tool(caller, "archive_agent", json!({"session_id":session}))
}

#[test]
fn archive_agent_retires_an_idle_reviewer_and_keeps_it_restorable() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    let reviewer = f
        .host
        .assign_ticket(
            &f.ticket.id,
            Role::Reviewer,
            Provider::Codex,
            "Review",
            Some("Security"),
        )
        .unwrap();
    f.report(&reviewer.id, "findings", "failed").unwrap();
    let coordinator = f.coordinator.id.clone();

    archive_agent(&mut f, &coordinator, &reviewer.id).unwrap();

    assert!(f.archived(&reviewer.id));
    assert!(!f.host.messages(&reviewer.id, None, 100).unwrap().is_empty());
    f.host.set_archived(&reviewer.id, false).unwrap();
    assert!(!f.archived(&reviewer.id));
}

#[test]
fn archive_agent_refuses_each_agent_still_needed() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    let coordinator = f.coordinator.id.clone();
    let implementer = f.implementer.id.clone();
    let refused = |f: &mut Fixture, caller: &str, session: &str| {
        let error = archive_agent(f, caller, session).unwrap_err().to_string();
        assert!(!f.archived(session), "{error}");
        error
    };

    let error = refused(&mut f, &coordinator, &implementer);
    assert!(error.contains("implementer of open ticket"), "{error}");

    f.verify().unwrap();
    let codex = f.verifier("Codex");
    let error = refused(&mut f, &coordinator, &codex);
    assert!(error.contains("owes verification cycle 1"), "{error}");
    f.report(&f.verifier("Claude"), "pass", "passed").unwrap();
    f.report(&f.verifier("Style"), "pass", "passed").unwrap();
    f.fail(&codex, "fail").unwrap();
    let error = refused(&mut f, &coordinator, &codex);
    assert!(
        error.contains("owes verification cycle 1"),
        "a failed verifier still re-checks the fix: {error}"
    );

    f.host.set_status(&codex, Status::Working).unwrap();
    let error = refused(&mut f, &coordinator, &codex);
    assert!(error.contains("mid-turn"), "{error}");

    let error = refused(&mut f, &implementer, &codex);
    assert!(
        error.contains("not an agent of a ticket you own"),
        "{error}"
    );
    let other = f.host.create_project("Billing").unwrap();
    let stranger = f
        .host
        .sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.project_id == other.id)
        .unwrap();
    let error = refused(&mut f, &stranger.id, &codex);
    assert!(
        error.contains("not an agent of a ticket you own"),
        "{error}"
    );
    let error = refused(&mut f, &coordinator, &coordinator);
    assert!(
        error.contains("not an agent of a ticket you own"),
        "{error}"
    );
}

fn finding(severity: &str, summary: &str) -> Value {
    json!({"severity":severity,"location":"src/calls.rs:7","summary":summary,"trigger":"","evidence":""})
}

impl Fixture {
    fn ledger(&self) -> Vec<LedgerEntry> {
        self.current().ledger
    }
    fn entry(&self, id: &str) -> LedgerEntry {
        self.ledger().into_iter().find(|e| e.id == id).unwrap()
    }
    fn run(&self, focus: &str) -> VerifierRun {
        self.round()
            .verifiers
            .into_iter()
            .find(|v| v.focus == focus)
            .unwrap()
    }
    /// Commits a fix and reports ready, starting the next round.
    fn fix(&mut self, content: &str) {
        self.commit("fix.txt", content);
        let implementer = self.implementer.id.clone();
        self.report(&implementer, content, "ready_for_testing")
            .unwrap();
    }
}

fn one_tester(cap: u32) -> Fixture {
    let mut f = Fixture::ready(vec![verifier(Role::Tester, "Codex", None)], cap);
    f.verify().unwrap();
    f
}

#[test]
fn a_malformed_finding_or_a_foreign_id_refuses_the_whole_report() {
    let mut f = one_tester(2);
    let codex = f.verifier("Codex");
    let refused = [
        json!([{"severity":"critical","location":"a.rs:1","summary":"Bad","trigger":"t","evidence":"e"}]),
        json!([{"severity":"blocking","location":"a.rs:1","summary":"Two\nlines","trigger":"t","evidence":"e"}]),
        json!([{"severity":"blocking","location":"a.rs:1","summary":"Long","trigger":"t","evidence":"e".repeat(4096)}]),
        json!([{"severity":"blocking","location":" ","summary":"Nowhere","trigger":"t","evidence":"e"}]),
        json!([blocking("Real"), {"id":"F9","severity":"blocking","location":"a.rs:1","summary":"Unknown","trigger":"t","evidence":"e"}]),
    ];
    for (n, findings) in refused.into_iter().enumerate() {
        let id = format!("bad-{n}");
        assert!(
            f.report_findings(&codex, &id, "failed", findings).is_err(),
            "{id}"
        );
        assert!(f.host.message(&format!("report:{codex}:{id}")).is_err());
    }
    assert_eq!(f.run("Codex").result, VerifierResult::Pending);
    assert!(f.ledger().is_empty());
}

#[test]
fn an_id_must_name_an_open_noted_or_settled_entry_of_the_verifiers_own_focus() {
    let mut f = Fixture::ready(
        vec![
            verifier(Role::Tester, "Codex", None),
            verifier(Role::Reviewer, "Style", None),
        ],
        3,
    );
    f.verify().unwrap();
    let (codex, style) = (f.verifier("Codex"), f.verifier("Style"));
    let codex_findings = json!([blocking("Busy line"), finding("non_blocking", "Naming")]);
    f.report_findings(&codex, "fail", "failed", codex_findings)
        .unwrap();
    f.fail(&style, "Style break").unwrap();
    f.fix("two");
    let again = |id: &str| {
        let mut finding = blocking("Again");
        finding["id"] = json!(id);
        finding
    };
    assert_eq!(f.entry("F2").status, EntryStatus::Noted);

    let foreign = f.report_findings(&style, "foreign", "failed", json!([again("F2")]));

    assert!(
        foreign
            .unwrap_err()
            .to_string()
            .contains("not an open, noted")
    );
    assert!(
        f.round()
            .verifiers
            .iter()
            .all(|v| v.result == VerifierResult::Pending)
    );
    f.report_findings(&codex, "own", "passed", json!([again("F1"), again("F2")]))
        .unwrap();
    assert_eq!(f.entry("F1").finding.summary, "Again");
    // An evidenced blocking re-report of a noted entry opens it and fails the check.
    assert_eq!(f.entry("F2").status, EntryStatus::Open);
    assert_eq!(f.run("Codex").result, VerifierResult::Failed);
}

#[test]
fn findings_in_a_late_verdict_are_ignored() {
    let mut f = one_tester(2);
    let codex = f.verifier("Codex");
    f.report(&codex, "pass", "passed").unwrap();

    f.report_findings(
        &codex,
        "second-thoughts",
        "failed",
        json!([blocking("Late")]),
    )
    .unwrap();

    assert!(f.ledger().is_empty());
    assert_eq!(f.current().state, TicketState::Passed);
}

#[test]
fn a_failure_without_evidence_passes_and_its_finding_awaits_triage() {
    let mut f = one_tester(2);
    let codex = f.verifier("Codex");

    f.report_findings(
        &codex,
        "fail",
        "failed",
        json!([finding("blocking", "No proof")]),
    )
    .unwrap();

    let run = f.run("Codex");
    assert_eq!(run.result, VerifierResult::Passed);
    assert_eq!(
        run.reason.as_deref(),
        Some("reported failed without an evidenced blocking finding")
    );
    let entry = f.entry("F1");
    assert_eq!(entry.status, EntryStatus::Untriaged);
    assert_eq!(
        (entry.focus.as_str(), entry.cycle, entry.round),
        ("Codex", 1, 1)
    );
}

#[test]
fn a_pass_with_an_evidenced_blocking_finding_fails() {
    let mut f = one_tester(2);
    let codex = f.verifier("Codex");

    f.report_findings(&codex, "pass", "passed", json!([blocking("Busy line")]))
        .unwrap();

    let run = f.run("Codex");
    assert_eq!(run.result, VerifierResult::Failed);
    assert_eq!(
        run.reason.as_deref(),
        Some("reported passed with an evidenced blocking finding")
    );
    assert_eq!(f.entry("F1").status, EntryStatus::Open);
}

#[test]
fn only_non_blocking_findings_pass_and_are_noted() {
    let mut f = one_tester(2);
    let codex = f.verifier("Codex");
    let findings = json!([
        finding("non_blocking", "Naming"),
        finding("non_blocking", "Comment"),
        finding("pre_existing", "Old bug"),
    ]);

    f.report_findings(&codex, "fail", "failed", findings)
        .unwrap();

    assert_eq!(f.run("Codex").result, VerifierResult::Passed);
    let statuses: Vec<_> = f
        .ledger()
        .iter()
        .map(|e| (e.id.clone(), e.status))
        .collect();
    assert_eq!(
        statuses,
        [
            ("F1".into(), EntryStatus::Noted),
            ("F2".into(), EntryStatus::Noted),
            ("F3".into(), EntryStatus::Noted),
        ]
    );
}

#[test]
fn the_implementer_gets_only_the_rounds_open_entries_from_wiffletree() {
    let mut f = Fixture::ready(three_verifiers(), 3);
    f.coordinator_reads();
    f.verify().unwrap();
    f.report(&f.verifier("Claude"), "pass", "passed").unwrap();
    f.report(&f.verifier("Style"), "pass", "passed").unwrap();
    let findings = json!([blocking("Busy line"), finding("non_blocking", "Naming nit")]);

    f.report_findings(&f.verifier("Codex"), "fail", "failed", findings)
        .unwrap();

    let sent = f.waking(&f.implementer.id);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].sender, None);
    let body = &sent[0].body;
    for expected in [
        "F1 · src/calls.rs:42 · Busy line",
        "Trigger: A call arrives while the line is busy",
        "Evidence: calls::busy_line fails",
        "tell the coordinator in one sentence with evidence",
    ] {
        assert!(body.contains(expected), "{expected}\n{body}");
    }
    assert!(
        !body.contains("Naming nit") && !body.contains("F2"),
        "{body}"
    );
    assert!(f.waking(&f.coordinator.id).is_empty());
}

#[test]
fn a_verifier_that_changed_the_worktree_is_named_to_the_implementer() {
    let mut f = Fixture::ready(three_verifiers(), 3);
    f.verify().unwrap();
    f.report(&f.verifier("Codex"), "pass", "passed").unwrap();
    f.report(&f.verifier("Style"), "pass", "passed").unwrap();
    f.commit("verifier.txt", "sneaky");

    f.report(&f.verifier("Claude"), "pass", "passed").unwrap();

    let sent = f.waking(&f.implementer.id);
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0]
            .body
            .contains("Tester · Claude: worktree changed during verification"),
        "{}",
        sent[0].body
    );
}

#[test]
fn a_blocking_finding_not_reported_again_is_fixed() {
    let mut f = one_tester(3);
    let codex = f.verifier("Codex");
    f.fail(&codex, "Busy line").unwrap();
    f.fix("two");

    f.report(&codex, "pass-2", "passed").unwrap();

    assert_eq!(f.entry("F1").status, EntryStatus::Fixed);
    assert_eq!(f.current().state, TicketState::Passed);
}

#[test]
fn a_blocking_finding_reported_again_stays_open_with_the_new_round_and_evidence() {
    let mut f = one_tester(3);
    let codex = f.verifier("Codex");
    f.fail(&codex, "Busy line").unwrap();
    f.fix("two");
    let mut again = blocking("Busy line");
    again["id"] = json!("F1");
    again["evidence"] = json!("calls::busy_line still fails");

    f.report_findings(&codex, "fail-2", "failed", json!([again]))
        .unwrap();

    let entry = f.entry("F1");
    assert_eq!(entry.status, EntryStatus::Open);
    assert_eq!(entry.round, 2);
    assert_eq!(entry.finding.evidence, "calls::busy_line still fails");
    assert_eq!(f.ledger().len(), 1);
    assert_eq!(f.run("Codex").result, VerifierResult::Failed);
}

#[test]
fn a_re_check_that_cannot_run_leaves_the_entry_open() {
    let mut f = one_tester(3);
    let codex = f.verifier("Codex");
    f.fail(&codex, "Busy line").unwrap();
    f.fix("two");

    f.report(&codex, "cannot", "blocked").unwrap();

    assert_eq!(f.entry("F1").status, EntryStatus::Open);
    assert_eq!(f.current().state, TicketState::Blocked);
}

#[test]
fn a_blocked_verdict_with_an_evidenced_blocking_finding_goes_to_the_implementer() {
    let mut f = one_tester(2);
    f.coordinator_reads();
    let codex = f.verifier("Codex");

    let findings = json!([blocking("Busy line"), finding("non_blocking", "Naming")]);
    f.report_findings(&codex, "cannot", "blocked", findings)
        .unwrap();

    assert_eq!(f.entry("F1").status, EntryStatus::Open);
    assert_eq!(f.entry("F2").status, EntryStatus::Noted);
    let run = f.run("Codex");
    assert_eq!(run.result, VerifierResult::Failed);
    assert_eq!(
        run.reason.as_deref(),
        Some("reported blocked with an evidenced blocking finding")
    );
    assert_eq!(f.current().state, TicketState::Failed);
    let told = f.waking(&f.implementer.id);
    assert!(
        told[0].body.contains("F1 · src/calls.rs:42 · Busy line"),
        "{}",
        told[0].body
    );
    assert!(f.waking(&f.coordinator.id).is_empty());
}

#[test]
fn a_blocked_verdict_records_its_findings_and_leaves_open_entries_open() {
    let mut f = one_tester(3);
    let codex = f.verifier("Codex");
    f.fail(&codex, "Busy line").unwrap();
    f.fix("two");

    let findings = json!([
        finding("non_blocking", "Naming"),
        finding("blocking", "No proof")
    ]);
    f.report_findings(&codex, "cannot", "blocked", findings)
        .unwrap();

    assert_eq!(f.entry("F1").status, EntryStatus::Open);
    assert_eq!(f.entry("F2").status, EntryStatus::Noted);
    assert_eq!(f.entry("F3").status, EntryStatus::Untriaged);
    assert_eq!(f.run("Codex").result, VerifierResult::Blocked);
    assert_eq!(f.current().state, TicketState::Blocked);
}

#[test]
fn a_blocked_verdict_from_an_unreadable_worktree_blocks_without_recording_findings() {
    let mut f = one_tester(2);
    let codex = f.verifier("Codex");
    std::fs::remove_dir_all(f.worktree()).unwrap();

    f.report_findings(&codex, "gone", "blocked", json!([blocking("Busy line")]))
        .unwrap();

    assert_eq!(f.run("Codex").result, VerifierResult::Blocked);
    assert!(f.ledger().is_empty());
    assert_eq!(f.current().state, TicketState::Blocked);
}

#[test]
fn a_re_check_from_a_changed_worktree_fails_and_leaves_the_entry_open() {
    let mut f = one_tester(3);
    let codex = f.verifier("Codex");
    f.fail(&codex, "Busy line").unwrap();
    f.fix("two");
    f.commit("verifier.txt", "sneaky");

    f.report(&codex, "pass-2", "passed").unwrap();

    let run = f.run("Codex");
    assert_eq!(run.result, VerifierResult::Failed);
    assert_eq!(
        run.reason.as_deref(),
        Some("worktree changed during verification")
    );
    assert_eq!(f.entry("F1").status, EntryStatus::Open);
}

#[test]
fn an_open_entry_whose_verifier_left_the_settings_awaits_triage_when_the_next_cycle_ends() {
    let mut f = Fixture::ready(vec![verifier(Role::Reviewer, "Claude", None)], 2);
    f.verify().unwrap();
    f.fail(&f.verifier("Claude"), "Busy line").unwrap();
    f.report(&f.implementer.id.clone(), "stuck", "blocked")
        .unwrap();
    assert_eq!(
        f.entry("F1").status,
        EntryStatus::Open,
        "its verifier was in the cycle that ended"
    );
    f.host
        .set_verification(VerificationSettings::one_level(
            configs(vec![verifier(Role::Tester, "New", None)]),
            2,
            2,
        ))
        .unwrap();
    f.report(&f.implementer.id.clone(), "again", "ready_for_testing")
        .unwrap();
    f.verify().unwrap();
    assert_eq!(f.entry("F1").status, EntryStatus::Open);
    f.coordinator_reads();

    f.report(&f.verifier("New"), "pass", "passed").unwrap();

    assert_eq!(f.entry("F1").status, EntryStatus::Untriaged);
    let body = &f.waking(&f.coordinator.id)[0].body;
    assert!(
        body.contains("Untriaged findings:\n- F1 · src/calls.rs:42 · Busy line"),
        "{body}"
    );
    assert!(!body.contains("Open findings"), "{body}");
    assert!(
        body.contains("Triage the untriaged findings with triage_findings"),
        "{body}"
    );
}

impl Fixture {
    fn triage(&mut self, decisions: Value) -> anyhow::Result<Value> {
        let coordinator = self.coordinator.id.clone();
        let ticket = self.ticket.id.clone();
        self.host.agent_tool(
            &coordinator,
            "triage_findings",
            json!({"ticket_id":ticket,"decisions":decisions}),
        )
    }
    /// The latest `verify:` message `session` received.
    fn round_input(&self, session: &str) -> String {
        self.host
            .messages(session, None, 100)
            .unwrap()
            .into_iter()
            .rfind(|m| m.id.starts_with("verify:"))
            .unwrap()
            .body
    }
}

fn decision(id: &str, decision: &str, reason: &str) -> Value {
    json!({"id":id,"decision":decision,"reason":reason})
}

/// One tester that reported a blocking finding (F1) and two non-blocking ones (F2, F3) in round 1.
fn three_findings() -> Fixture {
    let mut f = one_tester(3);
    let findings = json!([
        blocking("Busy line"),
        finding("non_blocking", "Naming"),
        finding("non_blocking", "Comment")
    ]);
    f.report_findings(&f.verifier("Codex"), "fail", "failed", findings)
        .unwrap();
    f
}

#[test]
fn a_finding_is_triaged_once_and_wakes_no_one() {
    let mut f = three_findings();
    f.coordinator_reads();
    let implementer_inputs = f.waking(&f.implementer.id).len();

    f.triage(json!([decision(
        "F2",
        "wont_fix",
        "Matches the existing naming"
    )]))
    .unwrap();
    let again = f.triage(json!([decision("F2", "follow_up", "Later")]));

    assert!(again.unwrap_err().to_string().contains("already won't fix"));
    let entry = f.entry("F2");
    assert_eq!(entry.status, EntryStatus::WontFix);
    assert_eq!(entry.reason.as_deref(), Some("Matches the existing naming"));
    assert!(f.waking(&f.coordinator.id).is_empty());
    assert_eq!(f.waking(&f.implementer.id).len(), implementer_inputs);
    let events = f
        .host
        .activity(&f.coordinator.project_id, None, 50)
        .unwrap();
    assert!(
        events
            .iter()
            .any(|e| e.kind == "findings_triaged" && e.detail.ends_with("F2 won't fix")),
        "{events:?}"
    );
}

#[test]
fn a_triage_call_applies_every_decision_or_none() {
    let mut f = three_findings();
    for refused in [
        json!([
            decision("F2", "follow_up", "Later"),
            decision("F99", "wont_fix", "Gone")
        ]),
        json!([
            decision("F2", "follow_up", "Later"),
            decision("F2", "wont_fix", "Twice")
        ]),
        json!([decision("F2", "follow_up", "Two\nlines")]),
        json!([decision("F2", "fixed", "Not a decision")]),
    ] {
        assert!(f.triage(refused.clone()).is_err(), "{refused}");
        assert_eq!(f.entry("F2").status, EntryStatus::Noted, "{refused}");
    }
    let implementer = f.implementer.id.clone();
    let worker = f.host.agent_tool(
        &implementer,
        "triage_findings",
        json!({"ticket_id":f.ticket.id,"decisions":[decision("F2","wont_fix","Mine")]}),
    );
    assert!(
        worker
            .unwrap_err()
            .to_string()
            .contains("project coordinator")
    );
    assert_eq!(f.entry("F2").status, EntryStatus::Noted);
}

#[test]
fn noted_findings_are_pulled_into_a_fix_in_one_call() {
    let mut f = three_findings();
    f.coordinator_reads();
    let implementer_inputs = f.waking(&f.implementer.id).len();

    f.triage(json!([decision("F2", "fix_now", "Rename it while here")]))
        .unwrap();

    let entry = f.entry("F2");
    assert_eq!(entry.status, EntryStatus::FixNow);
    assert_eq!(entry.reason.as_deref(), Some("Rename it while here"));
    assert_eq!(f.entry("F3").status, EntryStatus::Noted);
    assert!(f.waking(&f.coordinator.id).is_empty());
    assert_eq!(f.waking(&f.implementer.id).len(), implementer_inputs);
}

#[test]
fn overruling_a_routed_finding_mid_cycle_lets_its_re_report_pass() {
    let mut f = three_findings();
    f.triage(json!([decision(
        "F1",
        "wont_fix",
        "The implementer showed the line is never busy"
    )]))
    .unwrap();
    f.fix("two");
    let mut again = blocking("Busy line");
    again["id"] = json!("F1");

    f.report_findings(&f.verifier("Codex"), "again", "failed", json!([again]))
        .unwrap();

    assert_eq!(f.run("Codex").result, VerifierResult::Passed);
    assert_eq!(f.entry("F1").status, EntryStatus::WontFix);
    assert_eq!(f.current().state, TicketState::Passed);
}

#[test]
fn fix_now_does_not_overrule_an_open_finding() {
    let mut f = three_findings();

    let refused = f.triage(json!([decision("F1", "fix_now", "Fix it")]));

    assert!(refused.unwrap_err().to_string().contains("already routed"));
    assert_eq!(f.entry("F1").status, EntryStatus::Open);
    f.fix("two");
    let mut again = blocking("Busy line");
    again["id"] = json!("F1");
    f.report_findings(&f.verifier("Codex"), "again", "failed", json!([again]))
        .unwrap();
    assert_eq!(f.run("Codex").result, VerifierResult::Failed);
    assert_eq!(f.entry("F1").status, EntryStatus::Open);
}

/// Ends the current cycle with the implementer blocked, then reports it ready again.
fn end_cycle(f: &mut Fixture) {
    let implementer = f.implementer.id.clone();
    let cycle = f.current().verification.unwrap().cycle;
    f.report(&implementer, &format!("stuck-{cycle}"), "blocked")
        .unwrap();
    f.report(&implementer, &format!("again-{cycle}"), "ready_for_testing")
        .unwrap();
    f.coordinator_reads();
}

#[test]
fn the_cycle_cap_refuses_a_third_cycle_until_the_human_raises_it() {
    let mut f = one_tester(2);
    end_cycle(&mut f);
    f.verify().unwrap();
    end_cycle(&mut f);
    let sessions = f.host.sessions().unwrap().len();

    let refused = f.verify().unwrap_err().to_string();

    for expected in ["2 full reviews", "waiver", "close", "ask the human"] {
        assert!(refused.contains(expected), "{expected}: {refused}");
    }
    // The cap is the coordinator's call, never a limit to ask the human to raise.
    assert!(!refused.contains("raise"), "{refused}");
    assert_eq!(
        f.host.sessions().unwrap().len(),
        sessions,
        "no verifier started"
    );
    assert_eq!(f.current().verification.unwrap().cycle, 2);

    let mut raised = f.host.settings().verification;
    raised.max_cycles = 3;
    f.host.set_verification(raised).unwrap();
    assert_eq!(f.verify().unwrap().verification.unwrap().cycle, 3);
}

#[test]
fn a_new_cycle_keeps_the_earlier_one() {
    let mut f = one_tester(2);
    f.report(&f.verifier("Codex"), "pass", "passed").unwrap();
    let first = f.current().verification.unwrap();
    let implementer = f.implementer.id.clone();
    f.report(&implementer, "again", "ready_for_testing")
        .unwrap();

    f.verify().unwrap();

    let ticket = f.current();
    assert_eq!(ticket.previous_cycles, [first]);
    assert_eq!(
        ticket.previous_cycles[0].outcome,
        VerificationOutcome::Passed
    );
    assert_eq!(ticket.verification.unwrap().cycle, 2);
}

#[test]
fn every_round_names_the_diff_and_the_decided_entries() {
    let mut f = three_findings();
    f.triage(json!([
        decision("F2", "wont_fix", "Matches the naming"),
        decision("F3", "follow_up", "Ticket for later")
    ]))
    .unwrap();
    end_cycle(&mut f);
    let base = git(f.worktree(), &["rev-parse", "main"]);
    let head = git(f.worktree(), &["rev-parse", "HEAD"]);

    f.verify().unwrap();

    let input = f.round_input(&f.verifier("Codex"));
    for expected in [
        format!("Base: {base} (main)"),
        format!("Diff: {base}..{head}, 1 file changed, 1 insertion(+)"),
        "Already decided; do not re-raise unless the cited code changed:".into(),
        "- F2 · src/calls.rs:7 · Naming (won't fix)".into(),
        "- F3 · src/calls.rs:7 · Comment (follow-up)".into(),
        "- F1 · src/calls.rs:42 · Busy line".into(),
        "Instruction: Check Codex".into(),
    ] {
        assert!(input.contains(&expected), "{expected}\n{input}");
    }
    assert!(!input.contains("New since"), "{input}");
}

#[test]
fn the_next_cycle_lists_noted_entries_apart_from_decided_ones() {
    let mut f = three_findings();
    f.triage(json!([decision("F2", "wont_fix", "Matches the naming")]))
        .unwrap();
    end_cycle(&mut f);

    f.verify().unwrap();

    let input = f.round_input(&f.verifier("Codex"));
    let decided = "Already decided; do not re-raise unless the cited code changed:\n- F2 · src/calls.rs:7 · Naming (won't fix)";
    let noted = "Already noted; do not raise again. Report one by its id only if you now have an evidenced blocking finding about it:\n- F3 · src/calls.rs:7 · Comment";
    assert!(input.contains(decided), "{input}");
    assert!(input.contains(noted), "{input}");
}

#[test]
fn round_two_re_checks_only_the_open_findings_and_the_new_diff() {
    let mut f = one_tester(3);
    let first = f.round().commit;
    f.fail(&f.verifier("Codex"), "Busy line").unwrap();

    f.fix("two");

    let fixed = f.round().commit;
    let input = f.round_input(&f.verifier("Codex"));
    for expected in [
        "Check only whether your open blocking findings are fixed".to_owned(),
        format!("New since round 1: {first}..{fixed}, 1 file changed"),
        "report one again by its id only if it is still present:\n- F1 · src/calls.rs:42 · Busy line".into(),
        "Instruction: Check Codex".into(),
    ] {
        assert!(input.contains(&expected), "{expected}\n{input}");
    }
}

#[test]
fn a_re_check_that_could_not_run_is_listed_in_the_next_cycle() {
    let mut f = one_tester(3);
    f.fail(&f.verifier("Codex"), "Busy line").unwrap();
    f.fix("two");
    f.report(&f.verifier("Codex"), "cannot", "blocked").unwrap();
    let implementer = f.implementer.id.clone();
    f.report(&implementer, "again", "ready_for_testing")
        .unwrap();

    f.verify().unwrap();

    let input = f.round_input(&f.verifier("Codex"));
    assert!(
        input.contains("- F1 · src/calls.rs:42 · Busy line"),
        "{input}"
    );
}

#[test]
fn a_round_starts_when_the_base_is_unavailable() {
    let mut f = Fixture::ready(vec![verifier(Role::Tester, "Codex", None)], 2);
    let db = rusqlite::Connection::open(f.host.home.join("workspace.sqlite3")).unwrap();
    db.execute(
        "UPDATE repositories SET data=json_set(data,'$.base','origin/gone')",
        [],
    )
    .unwrap();

    f.verify().unwrap();

    let input = f.round_input(&f.verifier("Codex"));
    assert!(
        input.contains("Base unavailable: No merge-base with origin/gone"),
        "{input}"
    );
}

#[test]
fn a_pass_with_a_noted_finding_lists_it_and_asks_only_for_acceptance() {
    let mut f = one_tester(2);
    f.coordinator_reads();
    let commit = f.round().commit;

    f.report_findings(
        &f.verifier("Codex"),
        "pass",
        "passed",
        json!([finding("non_blocking", "Naming")]),
    )
    .unwrap();

    let waking = f.waking(&f.coordinator.id);
    assert_eq!(waking.len(), 1);
    let body = &waking[0].body;
    for expected in [
        "passed in cycle 1, full review 1 of 2 (Full), 1 of 2 rounds".to_owned(),
        format!("Tester · Codex: passed at {commit}"),
        "Noted findings (1), not blocking:\n- F1 · src/calls.rs:7 · Naming".into(),
        "Accept the ticket. To fix a noted finding first, mark it fix_now with triage_findings, send it to the implementer and verify again.".into(),
    ] {
        assert!(body.contains(&expected), "{expected}\n{body}");
    }
    for unexpected in ["Triage", "Untriaged", "fresh cycle"] {
        assert!(!body.contains(unexpected), "{unexpected}\n{body}");
    }
}

#[test]
fn a_pass_with_an_untriaged_finding_asks_for_triage_then_acceptance() {
    let mut f = one_tester(2);
    f.coordinator_reads();

    f.report_findings(
        &f.verifier("Codex"),
        "pass",
        "passed",
        json!([finding("blocking", "No proof")]),
    )
    .unwrap();

    let body = &f.waking(&f.coordinator.id)[0].body;
    for expected in [
        "Untriaged findings:\n- F1 · src/calls.rs:7 · No proof",
        "Triage the untriaged findings with triage_findings, then accept the ticket.",
    ] {
        assert!(body.contains(expected), "{expected}\n{body}");
    }
    assert!(!body.contains("Noted findings"), "{body}");
}

#[test]
fn the_outcome_lists_at_most_ten_noted_findings() {
    let mut f = one_tester(2);
    f.coordinator_reads();
    let findings: Vec<Value> = (1..=14)
        .map(|n| finding("non_blocking", &format!("Nit {n}")))
        .collect();

    f.report_findings(&f.verifier("Codex"), "pass", "passed", json!(findings))
        .unwrap();

    let body = &f.waking(&f.coordinator.id)[0].body;
    assert!(
        body.contains("Noted findings (14), not blocking:\n- F1 · src/calls.rs:7 · Nit 1\n"),
        "{body}"
    );
    assert!(
        body.contains("- F10 · src/calls.rs:7 · Nit 10\nand 4 more in workspace_context"),
        "{body}"
    );
    assert!(!body.contains("Nit 11"), "{body}");
}

#[test]
fn the_last_cycle_blocked_offers_no_further_verification() {
    let mut f = one_tester(1);
    end_cycle(&mut f);
    f.verify().unwrap();

    f.fail(&f.verifier("Codex"), "Busy line").unwrap();

    let body = &f.waking(&f.coordinator.id)[0].body;
    assert!(
        body.contains("cycle 2, full review 2 of 2 (Full), 1 of 1 rounds"),
        "{body}"
    );
    assert!(
        body.contains("waived")
            && body.contains("close the ticket")
            && body.contains("ask the human, only for a product, security or data-loss decision")
    );
    // A publish waiver covers the open findings as an acceptance waiver does.
    assert!(
        body.contains("accept_ticket or publish_ticket with a waived reason naming the open findings and, by short SHA, any commit no review checked"),
        "{body}"
    );
    assert!(!body.contains("verify_ticket"), "{body}");
}

#[test]
fn a_verifier_that_holds_back_is_reported_without_offering_a_waiver() {
    let mut f = one_tester(2);
    f.coordinator_reads();

    let codex = f.verifier("Codex");
    let refused = f
        .host
        .agent_tool(
            &codex,
            "report",
            json!({"message_id":"bare","kind":"blocked","body":"Cannot check yet"}),
        )
        .unwrap_err()
        .to_string();
    assert!(refused.contains("needs blocked_on"), "{refused}");
    assert_eq!(f.current().state, TicketState::Verifying);
    f.report(&codex, "cannot", "blocked").unwrap();

    let run = f.current().verification.unwrap().rounds[0].verifiers[0].clone();
    assert_eq!(run.blocked_on.as_deref(), Some("needs the CI plan"));
    let body = &f.waking(&f.coordinator.id)[0].body;
    assert!(body.contains("a verifier held back"), "{body}");
    assert!(body.contains("held back on: needs the CI plan"), "{body}");
    assert!(body.contains("blocked evidence from"), "{body}");
    assert!(!body.contains("waived"), "{body}");
    assert!(body.contains("call verify_ticket again"), "{body}");
}

#[test]
fn workspace_context_lists_each_tickets_ledger_and_earlier_cycles() {
    let mut f = three_findings();
    end_cycle(&mut f);
    f.verify().unwrap();
    let coordinator = f.coordinator.id.clone();

    let context = f
        .host
        .agent_tool(&coordinator, "workspace_context", json!({}))
        .unwrap();

    let ticket = &context["tickets"][0];
    let ledger: Vec<(&str, &str, &str)> = ticket["ledger"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["id"].as_str().unwrap(),
                e["status"].as_str().unwrap(),
                e["focus"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        ledger,
        [
            ("F1", "open", "Codex"),
            ("F2", "noted", "Codex"),
            ("F3", "noted", "Codex")
        ]
    );
    assert_eq!(ticket["previous_cycles"][0]["cycle"], 1);
    assert_eq!(ticket["verification"]["cycle"], 2);
}

impl Fixture {
    fn accept(&mut self, waived: Option<&str>) -> anyhow::Result<Value> {
        let coordinator = self.coordinator.id.clone();
        let mut args = json!({"ticket_id":self.ticket.id});
        if let Some(waived) = waived {
            args["waived"] = json!(waived);
        }
        self.host.agent_tool(&coordinator, "accept_ticket", args)
    }
}

#[test]
fn a_report_after_a_passed_cycle_does_not_block_acceptance() {
    let mut f = one_tester(2);
    f.report(&f.verifier("Codex"), "pass", "passed").unwrap();
    let implementer = f.implementer.id.clone();
    f.report(&implementer, "pr-opened", "completed").unwrap();
    assert_eq!(f.current().state, TicketState::Completed);

    f.accept(None).unwrap();

    assert_eq!(f.current().state, TicketState::Accepted);
}

#[test]
fn a_squash_after_verification_is_accepted_without_a_new_cycle() {
    let mut f = one_tester(3);
    f.fail(&f.verifier("Codex"), "Busy line").unwrap();
    f.fix("two");
    f.report(&f.verifier("Codex"), "pass-2", "passed").unwrap();
    let verified = f.round().commit;
    git(f.worktree(), &["reset", "-q", "--soft", "main"]);
    git(f.worktree(), &["commit", "-q", "-m", "Squashed"]);
    assert_ne!(git(f.worktree(), &["rev-parse", "HEAD"]), verified);

    f.accept(None).unwrap();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Accepted);
    assert_eq!(ticket.verification.unwrap().cycle, 1);
}

#[test]
fn a_moved_head_without_a_comparable_patch_is_refused_with_the_reason() {
    let mut f = one_tester(2);
    f.report(&f.verifier("Codex"), "pass", "passed").unwrap();
    git(f.worktree(), &["commit", "-q", "--amend", "-m", "Reworded"]);
    let db = rusqlite::Connection::open(f.host.home.join("workspace.sqlite3")).unwrap();
    db.execute(
        "UPDATE repositories SET data=json_set(data,'$.base','origin/gone')",
        [],
    )
    .unwrap();

    let refused = f.accept(None).unwrap_err().to_string();

    assert!(
        refused.contains("could not be compared") && refused.contains("origin/gone"),
        "{refused}"
    );
    assert_eq!(f.current().state, TicketState::Passed);
}

#[test]
fn untriaged_findings_block_acceptance_until_triaged() {
    let mut f = one_tester(2);
    let findings = json!([finding("blocking", "No proof")]);
    f.report_findings(&f.verifier("Codex"), "pass", "passed", findings)
        .unwrap();

    let refused = f.accept(None).unwrap_err().to_string();

    assert!(refused.contains("Triage F1"), "{refused}");
    assert!(f.worktree().exists());
    f.triage(json!([decision(
        "F1",
        "follow_up",
        "Rename in the cleanup ticket"
    )]))
    .unwrap();
    f.accept(None).unwrap();
    assert_eq!(f.current().state, TicketState::Accepted);
}

#[test]
fn noted_findings_do_not_block_acceptance_and_stay_noted() {
    let mut f = one_tester(2);
    let findings = json!([
        finding("non_blocking", "Naming"),
        finding("pre_existing", "Old bug")
    ]);
    f.report_findings(&f.verifier("Codex"), "pass", "passed", findings)
        .unwrap();

    f.accept(None).unwrap();

    assert_eq!(f.current().state, TicketState::Accepted);
    assert!(f.ledger().iter().all(|e| e.status == EntryStatus::Noted));
}

/// A cycle blocked at a round cap of 1 with F1 open.
fn blocked_at_the_cap() -> Fixture {
    let mut f = one_tester(1);
    f.fail(&f.verifier("Codex"), "Busy line").unwrap();
    assert_eq!(f.current().state, TicketState::Blocked);
    f
}

#[test]
fn a_waiver_accepts_a_blocked_cycle_and_records_the_open_findings() {
    let mut f = blocked_at_the_cap();
    let waiver = "F1 needs a base ref the host always fetches";

    f.accept(Some(waiver)).unwrap();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Accepted);
    assert_eq!(ticket.waiver.as_deref(), Some(waiver));
    assert_eq!(
        ticket.verification.unwrap().outcome,
        VerificationOutcome::Blocked
    );
    assert_eq!(f.entry("F1").status, EntryStatus::Open);
    let events = f
        .host
        .activity(&f.coordinator.project_id, None, 50)
        .unwrap();
    let accepted = events.iter().find(|e| e.kind == "ticket_accepted").unwrap();
    assert_eq!(
        accepted.detail,
        format!("{}; waived: {waiver}; open: F1", f.ticket.id)
    );
}

#[test]
fn a_waiver_is_refused_without_a_fully_checked_blocked_cycle() {
    let mut blocked = blocked_at_the_cap();
    let refused = blocked.accept(None).unwrap_err().to_string();
    assert!(refused.contains("waived"), "{refused}");
    let refused = blocked.accept(Some("Two\nlines"));
    assert!(refused.is_err());

    let mut cannot = one_tester(2);
    cannot
        .report(&cannot.verifier("Codex"), "cannot", "blocked")
        .unwrap();
    let refused = cannot
        .accept(Some("Accept anyway"))
        .unwrap_err()
        .to_string();
    assert!(refused.contains("could not verify"), "{refused}");

    let mut passed = one_tester(2);
    passed
        .report(&passed.verifier("Codex"), "pass", "passed")
        .unwrap();
    let refused = passed
        .accept(Some("Accept anyway"))
        .unwrap_err()
        .to_string();
    assert!(refused.contains("nothing to waive"), "{refused}");

    for f in [&blocked, &cannot, &passed] {
        let ticket = f.current();
        assert_ne!(ticket.state, TicketState::Accepted);
        assert_eq!(ticket.waiver, None);
        assert!(f.worktree().exists());
    }
}

#[test]
fn a_saved_cycle_cap_survives_restart_and_reaches_the_coordinator() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path()).unwrap();
    let mut settings = host.settings().verification;
    settings.max_cycles = 3;
    host.set_verification(settings).unwrap();
    drop(host);

    let mut host = Host::open_set_up(directory.path()).unwrap();
    host.create_project("Calls").unwrap();
    let coordinator = host.sessions().unwrap().remove(0);
    let context = host
        .agent_tool(&coordinator.id, "workspace_context", json!({}))
        .unwrap();

    assert_eq!(host.settings().verification.max_cycles, 3);
    assert_eq!(context["model_selection"]["max_cycles"], 3);
    assert_eq!(context["model_selection"]["max_rounds"], 3);
}

#[test]
fn an_open_finding_reported_again_without_evidence_stays_open() {
    let mut f = one_tester(3);
    f.fail(&f.verifier("Codex"), "Busy line").unwrap();
    f.fix("two");
    let mut again = blocking("Busy line");
    again["id"] = json!("F1");
    again["evidence"] = json!("");

    f.report_findings(&f.verifier("Codex"), "again", "failed", json!([again]))
        .unwrap();

    let entry = f.entry("F1");
    assert_eq!(entry.status, EntryStatus::Open);
    assert_eq!((entry.round, entry.finding.evidence.as_str()), (2, ""));
    assert_eq!(f.ledger().len(), 1);
    assert_eq!(f.run("Codex").result, VerifierResult::Passed);
}

#[test]
fn a_closed_ticket_cannot_be_accepted() {
    let mut f = one_tester(2);
    f.report(&f.verifier("Codex"), "pass", "passed").unwrap();
    let coordinator = f.coordinator.id.clone();
    f.host
        .agent_tool(
            &coordinator,
            "close_ticket",
            json!({"ticket_id":f.ticket.id}),
        )
        .unwrap();

    let refused = f.accept(None).unwrap_err().to_string();

    assert!(refused.contains("already closed"), "{refused}");
    assert_eq!(f.current().state, TicketState::Closed);
}

fn level(name: &str, kind: LevelKind, verifiers: &[&str]) -> ReviewLevel {
    ReviewLevel {
        name: name.into(),
        kind,
        verifiers: verifiers.iter().map(|&focus| focus.into()).collect(),
        use_when: format!("when {name} fits."),
    }
}

/// A ready ticket with the verifiers Tests, Correctness, Regressions and Style and the levels
/// Full, which runs all four, Light, a re-check that runs Correctness, and Docs, a full review
/// that runs Style.
fn leveled(max_rounds: u32) -> Fixture {
    let mut f = Fixture::ready(
        vec![
            verifier(Role::Tester, "Tests", None),
            verifier(Role::Reviewer, "Correctness", Some(Provider::Claude)),
            verifier(Role::Reviewer, "Regressions", Some(Provider::Codex)),
            verifier(Role::Reviewer, "Style", None),
        ],
        max_rounds,
    );
    f.change_settings(|settings| {
        settings.levels.extend([
            level("Light", LevelKind::Recheck, &["Correctness"]),
            level("Docs", LevelKind::FullReview, &["Style"]),
        ])
    });
    f
}

impl Fixture {
    fn change_settings(&mut self, change: impl FnOnce(&mut VerificationSettings)) {
        let mut settings = self.host.settings().verification;
        change(&mut settings);
        self.host.set_verification(settings).unwrap();
    }
    /// `verify_ticket` naming `level`.
    fn verify_at(&mut self, level: &str) -> anyhow::Result<Ticket> {
        let (coordinator, ticket) = (self.coordinator.id.clone(), self.ticket.id.clone());
        Ok(serde_json::from_value(self.host.agent_tool(
            &coordinator,
            "verify_ticket",
            json!({"ticket_id":ticket,"level":level}),
        )?)?)
    }
    /// Every verifier of the current round passes.
    fn pass_round(&mut self) {
        let cycle = self.current().verification.unwrap().cycle;
        for run in self.round().verifiers {
            self.report(&run.session_id, &format!("pass-{cycle}"), "passed")
                .unwrap();
        }
    }
    /// Fails `focus` with a blocking finding and passes the round's other verifiers.
    fn fail_one(&mut self, focus: &str) {
        let cycle = self.current().verification.unwrap().cycle;
        for run in self.round().verifiers {
            if run.focus == focus {
                self.fail(&run.session_id, &format!("fail-{cycle}"))
                    .unwrap();
            } else {
                self.report(&run.session_id, &format!("pass-{cycle}"), "passed")
                    .unwrap();
            }
        }
    }
    /// How many round inputs verifiers were sent in `cycle`.
    fn cycle_inputs(&self, cycle: u32) -> usize {
        let db = rusqlite::Connection::open(self.host.home.join("workspace.sqlite3")).unwrap();
        let prefix = format!("verify:{}:{cycle}:", self.ticket.id);
        db.query_row(
            "SELECT count(*) FROM messages WHERE substr(id,1,length(?1))=?1",
            [prefix],
            |r| r.get(0),
        )
        .unwrap()
    }
    fn cycle_level(&self) -> (String, LevelKind) {
        let level = self.current().verification.unwrap().level.unwrap();
        (level.name, level.kind)
    }
    /// What a refused `verify_ticket` leaves: no new session and the same latest cycle.
    fn refused_at(&mut self, level: &str) -> String {
        let (sessions, before) = (self.host.sessions().unwrap().len(), self.current());
        let refused = self.verify_at(level).unwrap_err().to_string();
        assert_eq!(self.host.sessions().unwrap().len(), sessions, "{refused}");
        assert_eq!(self.current().verification, before.verification);
        assert_eq!(self.current().state, before.state);
        refused
    }
}

#[test]
fn verify_ticket_needs_the_name_of_a_configured_level() {
    let mut f = leveled(2);
    let coordinator = f.coordinator.id.clone();
    let unnamed = json!({"ticket_id":f.ticket.id});

    let missing = f
        .host
        .agent_tool(&coordinator, "verify_ticket", unnamed)
        .unwrap_err();
    let unknown = f.refused_at("Quick");

    assert_eq!(
        missing.to_string(),
        "Name a review level: Full, Light or Docs."
    );
    assert_eq!(
        unknown,
        "No review level is named \"Quick\". Name a review level: Full, Light or Docs."
    );
    assert!(f.current().verification.is_none());
}

#[test]
fn a_re_check_after_a_passed_full_review_starts_only_its_verifiers() {
    let mut f = leveled(2);
    let first = f.verify_at("Full").unwrap().verification.unwrap();
    assert_eq!(first.rounds[0].verifiers.len(), 4);
    assert_eq!(f.cycle_level(), ("Full".into(), LevelKind::FullReview));
    f.pass_round();
    f.fix("rebased");

    let ticket = f.verify_at(" light ").unwrap();

    let second = ticket.verification.unwrap();
    assert_eq!((second.cycle, ticket.state.name()), (2, "verifying"));
    assert_eq!(f.cycle_level(), ("Light".into(), LevelKind::Recheck));
    let focuses: Vec<&str> = second.rounds[0]
        .verifiers
        .iter()
        .map(|run| run.focus.as_str())
        .collect();
    assert_eq!(focuses, ["Correctness"]);
    assert_eq!(f.cycle_inputs(2), 1, "the other three received no message");
    let earlier = &ticket.previous_cycles[0];
    assert_eq!(earlier.level.as_ref().unwrap().name, "Full");
    assert!(earlier.is_full_review() && !second.is_full_review());
}

#[test]
fn a_passed_re_check_wakes_the_coordinator_once_and_allows_acceptance() {
    let mut f = leveled(3);
    f.verify_at("Full").unwrap();
    f.pass_round();
    f.fix("rebased");
    f.verify_at("Light").unwrap();
    f.coordinator_reads();
    let commit = f.round().commit;

    f.pass_round();

    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Passed);
    assert_eq!(
        ticket.verification.unwrap().outcome,
        VerificationOutcome::Passed
    );
    let woke = f.waking(&f.coordinator.id);
    assert_eq!(woke.len(), 1);
    let body = &woke[0].body;
    assert!(
        body.contains("passed in cycle 2, a Light re-check, 1 of 3 rounds"),
        "{body}"
    );
    assert!(
        body.contains(&format!("- Reviewer · Correctness: passed at {commit}")),
        "{body}"
    );
    assert!(body.ends_with("Accept the ticket."), "{body}");

    // A re-check may follow a passed re-check, and a ticket is accepted on one.
    f.fix("rebased again");
    assert_eq!(f.verify_at("Light").unwrap().verification.unwrap().cycle, 3);
    f.pass_round();
    f.accept(None).unwrap();
    assert_eq!(f.current().state, TicketState::Accepted);
}

#[test]
fn verify_ticket_refuses_the_old_choices_and_asks_the_whole_level_for_small_work() {
    let mut f = leveled(2);
    let (coordinator, ticket) = (f.coordinator.id.clone(), f.ticket.id.clone());
    let old = json!({"ticket_id":ticket,"level":"Full","verifiers":[]});
    let refused = f
        .host
        .agent_tool(&coordinator, "verify_ticket", old)
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("`verifiers` was removed: Wiffletree picks the model"),
        "{refused}"
    );
    // A provider is named on assign_ticket or through a council, never on a review.
    let provider =
        json!({"ticket_id":ticket,"level":"Full","provider":"codex","reason":"A Codex view"});
    let refused = f
        .host
        .agent_tool(&coordinator, "verify_ticket", provider)
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "verify_ticket takes no `provider`: name one on assign_ticket or through a council"
    );
    assert!(f.current().verification.is_none(), "no verifier started");
    // Only the Tests row has a small-work line, so only Tests starts on it.
    let small = Line {
        first: ModelProfile {
            provider: Provider::Codex,
            model: "gpt-6.1-sol".into(),
            effort: "low".into(),
        },
        then: Then::Wait,
    };
    let mut selection = f.host.model_selection().unwrap();
    let tests = Job::Verifier {
        focus: "Tests".into(),
    };
    selection.row_mut(&tests).unwrap().small = Some(small.clone());
    f.host.set_model_selection(&selection).unwrap();
    let selection = f.host.model_selection().unwrap();
    let args = json!({"ticket_id":ticket,"level":"Full","small":true});
    let started: Ticket = serde_json::from_value(
        f.host
            .agent_tool(&coordinator, "verify_ticket", args)
            .unwrap(),
    )
    .unwrap();
    let round = &started.verification.unwrap().rounds[0];
    assert_eq!(round.verifiers.len(), 4);
    for run in &round.verifiers {
        let runtime = f.host.session_runtime(&run.session_id).unwrap();
        let job = Job::Verifier {
            focus: run.focus.clone(),
        };
        let expected = match run.focus.as_str() {
            "Tests" => &small.first,
            _ => &selection.row(&job).unwrap().main.first,
        };
        assert_eq!(runtime.profile.as_ref(), Some(expected), "{}", run.focus);
        assert_eq!(
            runtime.selection.unwrap().chosen_by,
            Chooser::Wiffletree,
            "{}",
            run.focus
        );
    }
}

#[test]
fn a_level_whose_verifier_is_not_configured_is_refused() {
    let mut f = leveled(2);
    // Only a hand-edited settings file can hold this: the host refuses to save it.
    let file = f.host.home.join("shared/settings/review.json");
    let mut saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    saved["levels"][2]["verifiers"] = json!(["Prose"]);
    std::fs::write(&file, saved.to_string()).unwrap();

    let refused = f.refused_at("Docs");

    assert_eq!(
        refused,
        "Docs runs \"Prose\", which is not a configured verifier. Choose its verifiers again in Models → Reviews."
    );
}

#[test]
fn a_setting_saved_before_levels_and_the_default_both_verify_at_full() {
    let mut f = Fixture::ready(three_verifiers(), 3);
    let file = f.host.home.join("shared/settings/review.json");
    let saved = json!({"max_rounds":2,"verifiers":[
        {"role":"reviewer","focus":"Claude","provider":"claude"},
        {"role":"reviewer","focus":"Codex","provider":"codex"}]});
    std::fs::write(&file, saved.to_string()).unwrap();

    let cycle = f.verify().unwrap().verification.unwrap();

    let focuses: Vec<&str> = cycle.rounds[0]
        .verifiers
        .iter()
        .map(|run| run.focus.as_str())
        .collect();
    assert_eq!(focuses, ["Claude", "Codex"]);
    assert_eq!(cycle.max_rounds, 2);
    assert_eq!(f.host.settings().verification.max_cycles, 2);

    // With no saved verification setting at all, Full is the three default verifiers.
    let mut f = Fixture::ready(three_verifiers(), 3);
    std::fs::remove_file(f.host.home.join("shared/settings/review.json")).unwrap();

    let cycle = f.verify().unwrap().verification.unwrap();

    let runs: Vec<(Role, &str)> = cycle.rounds[0]
        .verifiers
        .iter()
        .map(|run| (run.role, run.focus.as_str()))
        .collect();
    assert_eq!(
        runs,
        [
            (Role::Tester, "Tests"),
            (Role::Reviewer, "Correctness"),
            (Role::Reviewer, "Regressions"),
        ]
    );
    assert_eq!(cycle.max_rounds, 3);
    let correctness = f.round_input(&f.verifier("Correctness"));
    assert!(
        correctness.contains("Instruction: Correctness against the ticket's acceptance criteria."),
        "{correctness}"
    );
}

#[test]
fn a_re_check_cannot_be_the_first_review_or_follow_a_blocked_one() {
    let mut f = leveled(1);

    let first = f.refused_at("Light");
    f.verify_at("Full").unwrap();
    f.fail_one("Correctness");
    assert_eq!(f.current().state, TicketState::Blocked);
    f.fix("fixed");
    let after_blocked = f.refused_at("Light");

    assert_eq!(
        first,
        "Light is a re-check, and this ticket has not passed a review yet. Start with a full review: Full or Docs."
    );
    assert_eq!(
        after_blocked,
        "Light is a re-check, and this ticket's last review ended blocked. Run a full review (Full or Docs), accept with a waiver, close the ticket or ask the human."
    );
}

#[test]
fn after_a_blocked_re_check_only_a_full_review_starts() {
    let mut f = leveled(1);
    f.verify_at("Full").unwrap();
    f.pass_round();
    f.fix("rebased");
    f.verify_at("Light").unwrap();
    f.coordinator_reads();

    f.fail_one("Correctness");

    let body = f.waking(&f.coordinator.id)[0].body.clone();
    assert!(
        body.contains("is blocked after cycle 2, a Light re-check, 1 of 1 rounds"),
        "{body}"
    );
    for offered in [
        "send the implementer fixes and call verify_ticket again with a full-review level, not a re-check",
        "waived",
        "close the ticket",
        "ask the human",
    ] {
        assert!(body.contains(offered), "{offered}: {body}");
    }
    f.fix("fixed");
    let refused = f.refused_at("Light");
    assert!(refused.contains("last review ended blocked"), "{refused}");
    let third = f.verify_at("Full").unwrap().verification.unwrap();
    assert_eq!(third.cycle, 3);
    assert!(third.is_full_review());
}

#[test]
fn a_pass_recorded_before_levels_allows_a_re_check() {
    let mut f = leveled(2);
    f.verify_at("Full").unwrap();
    f.pass_round();
    let db = rusqlite::Connection::open(f.host.home.join("workspace.sqlite3")).unwrap();
    db.execute(
        "UPDATE tickets SET data=json_remove(data,'$.verification.level') WHERE id=?1",
        [&f.ticket.id],
    )
    .unwrap();
    assert_eq!(f.current().verification.unwrap().level, None);
    f.fix("rebased");

    let ticket = f.verify_at("Light").unwrap();

    assert_eq!(ticket.verification.unwrap().cycle, 2);
    assert!(ticket.previous_cycles[0].is_full_review());
}

#[test]
fn a_finished_ticket_that_was_never_verified_starts_with_a_full_review() {
    let mut f = leveled(2);
    let db = rusqlite::Connection::open(f.host.home.join("workspace.sqlite3")).unwrap();
    db.execute(
        "UPDATE tickets SET data=json_set(data,'$.state','passed') WHERE id=?1",
        [&f.ticket.id],
    )
    .unwrap();

    let refused = f.refused_at("Light");
    let first = f.verify_at("Full").unwrap().verification.unwrap();

    assert!(refused.contains("has not passed a review yet"), "{refused}");
    assert_eq!(first.cycle, 1);
}

#[test]
fn a_level_re_marked_after_it_ran_keeps_its_record_and_then_counts_as_a_full_review() {
    let mut f = leveled(1);
    f.verify_at("Full").unwrap();
    f.pass_round();
    f.fix("rebased");
    f.verify_at("Light").unwrap();
    f.fail_one("Correctness");

    f.change_settings(|settings| settings.levels[1].kind = LevelKind::FullReview);

    assert_eq!(f.cycle_level(), ("Light".into(), LevelKind::Recheck));
    f.fix("fixed");
    let third = f.verify_at("Light").unwrap().verification.unwrap();
    assert_eq!(third.cycle, 3);
    assert!(third.is_full_review());
    // Cycles 1 and 3 are the two full reviews the cap allows.
    f.pass_round();
    f.fix("again");
    let capped = f.refused_at("Full");
    assert!(capped.contains("has used its 2 full reviews"), "{capped}");
}

/// A full review that ended blocked with F1 open from the Regressions reviewer, and the ticket
/// ready again.
fn open_regression() -> Fixture {
    let mut f = leveled(1);
    f.verify_at("Full").unwrap();
    f.fail_one("Regressions");
    assert_eq!(
        (f.entry("F1").status, f.entry("F1").focus.as_str()),
        (EntryStatus::Open, "Regressions")
    );
    f.fix("fixed");
    f
}

#[test]
fn a_level_cannot_leave_out_a_verifier_with_an_open_finding() {
    let mut f = open_regression();

    let refused = f.refused_at("Docs");
    f.verify_at("Full").unwrap();

    assert_eq!(
        refused,
        "Regressions has the open finding F1, and Docs does not run Regressions. Use a level that runs it, or settle F1 with triage_findings."
    );
    let input = f.round_input(&f.verifier("Regressions"));
    assert!(
        input.contains("Your open findings") && input.contains("- F1 · src/calls.rs:42"),
        "{input}"
    );
}

#[test]
fn an_overruled_finding_does_not_hold_a_level_back() {
    let mut f = open_regression();

    f.triage(json!([decision("F1", "wont_fix", "Not a regression")]))
        .unwrap();

    f.verify_at("Docs").unwrap();
    assert_eq!(f.cycle_level(), ("Docs".into(), LevelKind::FullReview));
}

#[test]
fn an_open_finding_of_a_removed_verifier_awaits_triage_after_the_next_cycle() {
    let mut f = open_regression();
    f.change_settings(|settings| {
        settings.verifiers.retain(|v| v.focus != "Regressions");
        settings.levels[0].verifiers.retain(|f| f != "Regressions");
    });

    f.verify_at("Docs").unwrap();
    assert_eq!(f.entry("F1").status, EntryStatus::Open);
    f.pass_round();

    assert_eq!(f.entry("F1").status, EntryStatus::Untriaged);
    assert_eq!(f.current().state, TicketState::Passed);
}

/// Under a cap of two full reviews: cycle 1 a passed full review, cycles 2 and 3 passed
/// re-checks, and the ticket ready again.
fn two_re_checks() -> Fixture {
    let mut f = leveled(2);
    f.verify_at("Full").unwrap();
    for content in ["rebased", "rebased again"] {
        f.pass_round();
        f.fix(content);
        f.verify_at("Light").unwrap();
    }
    f.pass_round();
    f.fix("once more");
    assert_eq!(f.current().verification.unwrap().cycle, 3);
    f
}

#[test]
fn re_checks_are_not_counted_against_the_cap() {
    let mut f = two_re_checks();
    let fourth = f.verify_at("Light").unwrap();
    assert_eq!(fourth.verification.unwrap().cycle, 4);

    // Naming a full review instead starts cycle 4 as the ticket's second full review.
    let mut f = two_re_checks();
    let fourth = f.verify_at("Full").unwrap().verification.unwrap();
    assert_eq!(fourth.cycle, 4);
    f.coordinator_reads();
    f.pass_round();
    let body = &f.waking(&f.coordinator.id)[0].body;
    assert!(
        body.contains("passed in cycle 4, full review 2 of 2 (Full), 1 of 2 rounds"),
        "{body}"
    );
}

#[test]
fn at_the_cap_a_re_check_follows_a_pass_and_nothing_follows_a_blocked_re_check() {
    let mut f = leveled(1);
    f.verify_at("Full").unwrap();
    f.fail_one("Correctness");
    f.fix("fixed");
    f.verify_at("Full").unwrap();
    f.pass_round();
    f.fix("rebased");

    // Both full reviews are used and the second passed: the re-check still starts.
    let third = f.verify_at("Light").unwrap();
    assert_eq!(third.verification.unwrap().cycle, 3);
    f.coordinator_reads();
    f.fail_one("Correctness");

    let body = f.waking(&f.coordinator.id)[0].body.clone();
    assert!(!body.contains("verify_ticket"), "{body}");
    f.fix("fixed again");
    let full = f.refused_at("Full");
    let light = f.refused_at("Light");
    assert!(full.contains("has used its 2 full reviews"), "{full}");
    assert!(light.contains("last review ended blocked"), "{light}");
}

#[test]
fn a_running_cycle_keeps_its_verifiers_when_its_level_is_edited() {
    let mut f = leveled(2);
    // Full runs two of the four verifiers.
    f.change_settings(|settings| {
        settings.levels[0].verifiers = vec!["Tests".into(), "Correctness".into()]
    });
    f.verify_at("Full").unwrap();
    f.fail_one("Correctness");

    // The human unticks Correctness in Full before the implementer is ready again.
    f.change_settings(|settings| settings.levels[0].verifiers = vec!["Tests".into()]);
    f.fix("fixed");

    let round = f.round();
    let focuses: Vec<&str> = round.verifiers.iter().map(|v| v.focus.as_str()).collect();
    assert_eq!((round.round, focuses), (2, vec!["Correctness"]));
    assert_eq!(
        f.cycle_inputs(1),
        3,
        "two inputs in round 1 and one in round 2; Regressions and Style received none"
    );
}

#[test]
fn the_coordinator_reads_each_cycles_level_in_workspace_context() {
    let mut f = leveled(2);
    f.verify_at("Full").unwrap();
    f.pass_round();
    f.fix("rebased");
    f.verify_at("Light").unwrap();
    let coordinator = f.coordinator.id.clone();

    let context = f
        .host
        .agent_tool(&coordinator, "workspace_context", json!({}))
        .unwrap();

    let ticket = &context["tickets"][0];
    assert_eq!(
        ticket["verification"]["level"],
        json!({"name":"Light","kind":"recheck"})
    );
    assert_eq!(
        ticket["previous_cycles"][0]["level"],
        json!({"name":"Full","kind":"full_review"})
    );
}

#[test]
fn the_host_does_not_judge_whether_a_level_suits_the_ticket() {
    let mut f = leveled(2);
    f.change_settings(|settings| {
        settings.levels[2].use_when = "for a ticket that changes only documentation.".into()
    });

    // The ticket changes code; "Docs" is a full review, so the coordinator may name it.
    let ticket = f.verify_at("Docs").unwrap();

    assert_eq!(ticket.state, TicketState::Verifying);
    assert_eq!(f.cycle_level(), ("Docs".into(), LevelKind::FullReview));
}

/// Three ready tickets of one project, each verified by one tester; the first two are verified.
fn two_cycles_running() -> (Fixture, Vec<Ticket>) {
    let mut f = Fixture::ready(vec![verifier(Role::Tester, "Tests", None)], 2);
    let project = f.coordinator.project_id.clone();
    f.host.set_live(&project, true).unwrap();
    let mut tickets = vec![f.verify().unwrap()];
    for title in ["Fix ringing", "Fix voicemail"] {
        let (coordinator, repository) = (f.coordinator.id.clone(), f.ticket.repository_id.clone());
        tickets.push(ready_ticket(&mut f, &coordinator, &repository, title));
    }
    let second = &tickets[1].id;
    let args = common::verify_args(second);
    let coordinator = f.coordinator.id.clone();
    let started = f
        .host
        .agent_tool(&coordinator, "verify_ticket", args)
        .unwrap();
    assert!(started.get("queued").is_none(), "{started}");
    (f, tickets)
}

/// A ticket of `coordinator`'s project whose implementer committed work and reported ready.
fn ready_ticket(f: &mut Fixture, coordinator: &str, repository: &str, title: &str) -> Ticket {
    let ticket = f
        .host
        .create_ticket(coordinator, repository, title, "Fix it")
        .unwrap();
    let implementer = f
        .host
        .assign_ticket(&ticket.id, Role::Implementer, Provider::Codex, "Fix", None)
        .unwrap();
    f.handled(&implementer.id);
    let worktree = Path::new(&ticket.worktree);
    std::fs::write(worktree.join("fix.txt"), title).unwrap();
    git(worktree, &["add", "fix.txt"]);
    git(worktree, &["commit", "-q", "-m", title]);
    f.report(&implementer.id, "ready", "ready_for_testing")
        .unwrap();
    f.host.ticket(&ticket.id).unwrap()
}

fn assert_started(host: &Host, ticket: &str) {
    let ticket = host.ticket(ticket).unwrap();
    assert_eq!(ticket.state, TicketState::Verifying);
    assert!(ticket.queued_since().is_none());
    let run = &ticket.verification.unwrap().rounds[0].verifiers[0];
    assert_eq!(
        host.message(&run.message_id).unwrap().receipt,
        Receipt::Queued
    );
}

/// A live second project with one ready ticket; returns its coordinator and the ticket.
fn other_project(f: &mut Fixture) -> (Session, Ticket) {
    let project = f.host.create_project("Billing").unwrap();
    let other = f
        .host
        .sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.project_id == project.id)
        .unwrap();
    let repository = f
        .host
        .attach_repository(
            &project.id,
            f._directory.path().join("web").to_str().unwrap(),
            "main",
        )
        .unwrap();
    f.host.set_live(&project.id, true).unwrap();
    let billing = ready_ticket(f, &other.id, &repository.id, "Fix invoices");
    (other, billing)
}

#[test]
fn every_cycle_starts_at_once_whatever_else_is_verifying() {
    let (mut f, tickets) = two_cycles_running();
    let coordinator = f.coordinator.id.clone();
    let args = common::verify_args(&tickets[2].id);
    let result = f
        .host
        .agent_tool(&coordinator, "verify_ticket", args)
        .unwrap();
    assert!(result.get("queued").is_none(), "{result}");
    assert_started(&f.host, &tickets[2].id);
    let (other, billing) = other_project(&mut f);
    let args = common::verify_args(&billing.id);
    f.host.agent_tool(&other.id, "verify_ticket", args).unwrap();
    assert_started(&f.host, &billing.id);
    assert!(!f.host.start_queued_cycles().unwrap(), "nothing waits");
}

#[test]
fn a_running_cycle_whose_verifier_was_archived_ends_blocked() {
    let (mut f, tickets) = two_cycles_running();
    let coordinator = f.coordinator.id.clone();
    let tester = f.verifier("Tests");
    f.host.set_archived(&tester, true).unwrap();

    assert!(f.host.start_queued_cycles().unwrap());

    let first = f.current();
    assert_eq!(first.state, TicketState::Blocked);
    assert_eq!(
        first.verification.unwrap().outcome,
        VerificationOutcome::Blocked
    );
    let told = f.waking(&coordinator);
    assert!(
        told.iter().any(|m| m.body.contains("was archived")),
        "{told:?}"
    );
    assert_started(&f.host, &tickets[1].id);
    assert!(!f.host.start_queued_cycles().unwrap());
}

/// Rewrites the ticket's running cycle as a host from before builds were gated stored a cycle
/// queued for a verification slot: marked queued, its round message never sent.
fn queue_as_an_earlier_host(home: &Path, ticket: &str) {
    let db = rusqlite::Connection::open(home.join("workspace.sqlite3")).unwrap();
    db.execute(
        "UPDATE tickets SET data=json_set(data,'$.verification.queued_at',1,'$.verification.rounds[0].verifiers[0].message_id',json_extract(data,'$.verification.rounds[0].verifiers[0].message_id')||':queued') WHERE id=?1",
        [ticket],
    )
    .unwrap();
}

#[test]
fn a_verdict_sent_while_its_cycle_was_queued_counts_when_retried_after_the_cycle_starts() {
    let mut f = one_tester(2);
    let project = f.coordinator.project_id.clone();
    f.host.set_live(&project, true).unwrap();
    let codex = f.verifier("Codex");
    // The verifier's turn holds other input when an earlier host's queued cycle is stored.
    take_input(&mut f.host, &codex);
    queue_as_an_earlier_host(&f.host.home.clone(), &f.ticket.id);
    f.report(&codex, "pass", "passed").unwrap();
    assert_eq!(f.run("Codex").result, VerifierResult::Pending);

    assert!(f.host.start_queued_cycles().unwrap());
    let retry = f.report(&codex, "pass", "passed").unwrap();
    f.report(&codex, "pass", "passed").unwrap();

    assert_eq!(retry["id"], format!("report:{codex}:pass"));
    let ticket = f.current();
    assert_eq!(ticket.state, TicketState::Passed);
    let run = &ticket.verification.unwrap().rounds[0].verifiers[0];
    assert_eq!(run.result, VerifierResult::Passed);
    assert_eq!(
        run.report_id.as_deref(),
        Some(format!("report:{codex}:pass").as_str())
    );
}

#[test]
fn a_cycle_an_earlier_host_queued_starts_after_the_upgrade_at_the_current_head_if_clean() {
    for dirty in [false, true] {
        let (f, tickets) = two_cycles_running();
        let Fixture {
            _directory, host, ..
        } = f;
        let home = host.home.clone();
        drop(host);
        queue_as_an_earlier_host(&home, &tickets[1].id);
        let worktree = Path::new(&tickets[1].worktree);
        std::fs::write(worktree.join("fix.txt"), "later").unwrap();
        git(worktree, &["commit", "-qam", "Later"]);
        let later = git(worktree, &["rev-parse", "HEAD"]);
        if dirty {
            std::fs::write(worktree.join("draft.txt"), "draft").unwrap();
        }

        // Reopened as the app reopens it, with its CLIs found signed in.
        let mut host = Host::open_set_up(&home).unwrap();
        assert!(
            host.ticket(&tickets[1].id)
                .unwrap()
                .queued_since()
                .is_some()
        );
        assert!(host.start_queued_cycles().unwrap());

        let ticket = host.ticket(&tickets[1].id).unwrap();
        let verification = ticket.verification.clone().unwrap();
        if dirty {
            assert_eq!(ticket.state, TicketState::Blocked);
            assert_eq!(verification.outcome, VerificationOutcome::Blocked);
            assert_eq!(verification.rounds.len(), 1, "no failed round");
        } else {
            assert_started(&host, &tickets[1].id);
            assert_eq!(verification.rounds[0].commit, later);
            let run = &verification.rounds[0].verifiers[0];
            assert!(host.message(&run.message_id).unwrap().body.contains(&later));
        }
        assert!(!host.start_queued_cycles().unwrap());
    }
}

/// Saves what the fixture's Space sets about reviews, its model rows `rows`.
fn set_space(f: &mut Fixture, rows: Vec<JobRow>, reviews: cascade::ReviewOverrides) {
    let space = f.host.project(&f.coordinator.project_id).unwrap().space;
    f.host
        .set_space_model_settings(&space, cascade::SpaceModelSettings { rows, reviews })
        .unwrap();
}

#[test]
fn a_space_that_does_not_allow_a_level_refuses_it() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    let mut settings = f.host.settings().verification;
    settings.levels.push(ReviewLevel {
        name: "Claude only".into(),
        kind: LevelKind::FullReview,
        verifiers: vec!["Claude".into()],
        use_when: "for small tickets.".into(),
    });
    f.host.set_verification(settings).unwrap();
    let reviews = cascade::ReviewOverrides {
        levels: Some(vec!["claude only".into()]),
        ..Default::default()
    };
    set_space(&mut f, vec![], reviews);

    let error = f.verify().unwrap_err().to_string();
    assert!(
        error.contains(
            "does not let its coordinators use the review level Full. Verify at Claude only."
        ),
        "{error}"
    );
    let (id, coordinator) = (f.ticket.id.clone(), f.coordinator.id.clone());
    let ticket: Ticket = serde_json::from_value(
        f.host
            .agent_tool(
                &coordinator,
                "verify_ticket",
                json!({"ticket_id": id, "level": "Claude only"}),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(ticket.verification.unwrap().rounds[0].verifiers.len(), 1);
}

#[test]
fn a_spaces_round_cap_ends_its_tickets_reviews() {
    let mut f = Fixture::ready(vec![verifier(Role::Tester, "Codex", None)], 3);
    let reviews = cascade::ReviewOverrides {
        max_rounds: Some(1),
        ..Default::default()
    };
    set_space(&mut f, vec![], reviews);
    f.verify().unwrap();
    assert_eq!(f.current().verification.unwrap().max_rounds, 1);
    let codex = f.verifier("Codex");
    f.fail(&codex, "fail-1").unwrap();
    assert_eq!(f.current().state, TicketState::Blocked);
}

#[test]
fn the_coordinator_reads_the_table_and_reviews_its_space_resolves() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    let codex = lens(Provider::Codex);
    let row = JobRow {
        job: Job::Implementer,
        main: Line {
            first: codex.clone(),
            then: Then::Wait,
        },
        small: None,
    };
    let reviews = cascade::ReviewOverrides {
        max_cycles: Some(1),
        ..Default::default()
    };
    set_space(&mut f, vec![row], reviews);
    take_input(&mut f.host, &f.coordinator.id.clone());
    let context = f
        .host
        .agent_tool(&f.coordinator.id.clone(), "workspace_context", json!({}))
        .unwrap();
    let selection = &context["model_selection"];
    let space = f.host.project(&f.coordinator.project_id).unwrap().space;
    let name = f.host.space(&space).unwrap().space.name;
    let jobs = selection["jobs"].as_array().unwrap();
    let implementer = jobs.iter().find(|j| j["name"] == "Implementer").unwrap();
    assert_eq!(implementer["from"], json!(name));
    assert_eq!(implementer["main"]["first"]["model"], json!(codex.model));
    let coordinator = jobs.iter().find(|j| j["name"] == "Coordinator").unwrap();
    assert!(coordinator.get("from").is_none(), "{coordinator}");
    assert_eq!(selection["max_cycles"], json!(1));
    assert_eq!(selection["max_rounds"], json!(2));
    assert_eq!(selection["reviews_from_space"], json!(["max_cycles"]));
}

#[test]
fn the_coordinator_reads_small_work_from_the_layer_it_resolves_to() {
    let mut f = Fixture::ready(three_verifiers(), 2);
    let mut selection = f.host.model_selection().unwrap();
    let opus = profile(Provider::Claude, "opus", "high");
    let sonnet = profile(Provider::Claude, "sonnet", "medium");
    let haiku = profile(Provider::Claude, "haiku", "low");
    let implementer = selection.row_mut(&Job::Implementer).unwrap();
    implementer.main = Line {
        first: opus,
        then: Then::Wait,
    };
    implementer.small = Some(Line {
        first: sonnet,
        then: Then::Wait,
    });
    f.host.set_model_selection(&selection).unwrap();
    let row = JobRow {
        job: Job::Implementer,
        main: Line {
            first: lens(Provider::Codex),
            then: Then::Wait,
        },
        small: Some(Line {
            first: haiku.clone(),
            then: Then::Wait,
        }),
    };
    set_space(&mut f, vec![row], cascade::ReviewOverrides::default());
    let signed_out = ProviderStatus {
        installed: true,
        signed_in: false,
        plan: None,
    };
    f.host.record_detection(Provider::Codex, &signed_out);
    take_input(&mut f.host, &f.coordinator.id.clone());
    let context = f
        .host
        .agent_tool(&f.coordinator.id.clone(), "workspace_context", json!({}))
        .unwrap();
    let space = f.host.project(&f.coordinator.project_id).unwrap().space;
    let name = f.host.space(&space).unwrap().space.name;
    let jobs = context["model_selection"]["jobs"].as_array().unwrap();
    let implementer = jobs.iter().find(|j| j["name"] == "Implementer").unwrap();
    assert!(implementer.get("from").is_none(), "{implementer}");
    assert_eq!(implementer["main"]["first"]["model"], "opus");
    assert_eq!(implementer["small"]["first"]["model"], "haiku");
    assert_eq!(implementer["small_from"], json!(name));
    assert_eq!(implementer["right_now_small"]["profile"], json!(haiku));
}

/// Installed skills on this Mac: `reviso:style` and `nix` for Claude only, and
/// `openspec-apply-change` for both.
fn installed() -> skills::installed::InstalledSkills {
    let skill = |name: &str, providers: &[Provider]| skills::installed::InstalledSkill {
        name: name.into(),
        description: String::new(),
        providers: providers.to_vec(),
        uses: vec![],
    };
    skills::installed::InstalledSkills {
        skills: vec![
            skill("nix", &[Provider::Claude]),
            skill(
                "openspec-apply-change",
                &[Provider::Claude, Provider::Codex],
            ),
            skill("reviso:style", &[Provider::Claude]),
        ],
        read_at: Some(1),
        unreadable: vec![],
    }
}
/// A ticket ready for review by one Style reviewer on Codex told `instruction`.
fn style_on_codex(instruction: &str) -> Fixture {
    let style = VerifierConfig {
        role: Role::Reviewer,
        focus: "Style".into(),
        instruction: Some(instruction.into()),
    };
    let mut f = Fixture::ready(vec![(style, Some(Provider::Codex))], 2);
    f.host.record_installed_skills(installed());
    f
}

#[test]
fn a_codex_verifier_naming_a_claude_only_skill_is_refused_and_marked_used_on_codex() {
    let mut f = style_on_codex("Run reviso:style with Codex");
    let agents = f.host.sessions().unwrap();

    let refused = format!("{:#}", f.verify().unwrap_err());

    assert!(
        refused.contains(
            "The Style verifier cannot start: Codex does not have `reviso:style` on this Mac, and Claude does"
        ),
        "{refused}"
    );
    assert_eq!(f.host.sessions().unwrap(), agents);
    assert_eq!(f.current().state, TicketState::ReadyForTesting);
    let listed = f.host.snapshot().unwrap().installed_skills;
    let style = listed
        .skills
        .iter()
        .find(|s| s.name == "reviso:style")
        .unwrap();
    assert_eq!(
        style.uses,
        [skills::installed::SkillUse {
            by: "Style verifier".into(),
            provider: Some(Provider::Codex),
        }]
    );
    assert_eq!(style.missing_on().collect::<Vec<_>>(), [Provider::Codex]);
}

#[test]
fn a_verifier_naming_a_skill_both_providers_have_starts() {
    let mut f = style_on_codex("Follow `openspec-apply-change`");

    assert_eq!(f.verify().unwrap().state, TicketState::Verifying);
}

#[test]
fn a_skills_name_as_a_plain_word_does_not_refuse_an_agent_but_a_backticked_one_does() {
    let mut f = style_on_codex("Check style");
    let ticket = f.ticket.id.clone();
    let tester = |focus: &str| Some(focus.to_owned());

    let plain = "Run the checks in nix develop, as `nix develop --command cargo test`";
    let started = f.host.assign_ticket(
        &ticket,
        Role::Tester,
        Provider::Codex,
        plain,
        tester("Plain").as_deref(),
    );
    assert!(started.is_ok(), "{started:?}");

    let refused = f
        .host
        .assign_ticket(
            &ticket,
            Role::Tester,
            Provider::Codex,
            "Use `nix` for the checks",
            tester("Named").as_deref(),
        )
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused,
        "Codex does not have `nix` on this Mac, and Claude does. Install it for Codex, or name a skill it has."
    );
}
