//! Attempts and method runs through the coordinator's tools: up to three attempts at a ticket,
//! each with its own branch, worktree and implementer, until one is kept; Bake-off and Hill
//! climb runs with a frozen rubric, a round cap and the best commit so far. Each method ends with
//! the ordinary review.
mod common;
use common::git;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use workspace_core::attempt::AttemptState;
use workspace_core::council::Verdict;
use workspace_core::method::RunState;
use workspace_core::*;
use workspace_host::Host;

fn take_input(host: &mut Host, session: &str) {
    for message in host.messages(session, None, 100).unwrap() {
        if message.receipt == Receipt::Queued {
            host.advance_receipt(&message.id, Receipt::Delivered)
                .unwrap();
        }
    }
}
fn commit(worktree: &Path, file: &str) -> String {
    std::fs::write(worktree.join(file), file).unwrap();
    git(worktree, &["add", file]);
    git(worktree, &["commit", "-q", "-m", file]);
    git(worktree, &["rev-parse", "HEAD"])
}
fn refusal(result: anyhow::Result<Value>) -> String {
    format!("{:#}", result.unwrap_err())
}

struct Fixture {
    _directory: tempfile::TempDir,
    host: Host,
    coordinator: Session,
    implementer: Session,
    ticket: Ticket,
    base: String,
}
impl Fixture {
    /// A ticket with a Claude implementer in attempt A, which has committed nothing yet.
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let repository = directory.path().join("web");
        std::fs::create_dir_all(&repository).unwrap();
        git(&repository, &["init", "-q", "-b", "main"]);
        std::fs::write(repository.join(".gitignore"), "target/\n").unwrap();
        git(&repository, &["add", ".gitignore"]);
        git(&repository, &["commit", "-q", "-m", "Base"]);
        let base = git(&repository, &["rev-parse", "HEAD"]);
        let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
        host.set_workspaces_dir(directory.path().join("workspaces").to_str().unwrap())
            .unwrap();
        let project = host.create_project("Councils").unwrap();
        let coordinator = host.sessions().unwrap().remove(0);
        let repository = host
            .attach_repository(&project.id, repository.to_str().unwrap(), "main")
            .unwrap();
        let ticket = host
            .create_ticket(&coordinator.id, &repository.id, "Council store", "Store it")
            .unwrap();
        common::one_tester(&mut host);
        let assigned = host
            .agent_tool(&coordinator.id, "assign_ticket", json!({"ticket_id":ticket.id,"role":"implementer","instruction":"Build","provider":"claude","reason":"First attempt"}))
            .unwrap();
        let implementer = host.session(assigned["id"].as_str().unwrap()).unwrap();
        Self {
            _directory: directory,
            host,
            coordinator,
            implementer,
            ticket,
            base,
        }
    }
    fn tool(&mut self, name: &str, mut args: Value) -> anyhow::Result<Value> {
        if args.get("ticket_id").is_none() {
            args["ticket_id"] = json!(self.ticket.id);
        }
        let coordinator = self.coordinator.id.clone();
        self.host.agent_tool(&coordinator, name, args)
    }
    fn ticket(&self) -> Ticket {
        self.host.ticket(&self.ticket.id).unwrap()
    }
    fn worktree(&self) -> PathBuf {
        PathBuf::from(&self.ticket().worktree)
    }
    /// Adds attempt B with a Codex implementer.
    fn attempt_b(&mut self) -> Session {
        self.tool("create_attempt", json!({})).unwrap();
        let assigned = self
            .tool("assign_ticket", json!({"role":"implementer","instruction":"Build","attempt":"B","provider":"codex","reason":"Second attempt for the bake-off"}))
            .unwrap();
        self.host.session(assigned["id"].as_str().unwrap()).unwrap()
    }
    fn attempt_worktree(&self, letter: &str) -> PathBuf {
        PathBuf::from(&self.ticket().attempt(letter).unwrap().worktree)
    }
    fn report(&mut self, session: &str, kind: &str) {
        take_input(&mut self.host, session);
        let id = format!(
            "{kind}-{}",
            self.host.messages(session, None, 100).unwrap().len()
        );
        self.host
            .agent_tool(
                session,
                "report",
                json!({"message_id":id,"kind":kind,"body":kind}),
            )
            .unwrap();
    }
    /// Starts review at the one-tester level and has the tester pass it.
    fn verify_and_pass(&mut self) -> Ticket {
        let ticket = self
            .host
            .verify_ticket(&self.ticket.id, "Full", false)
            .unwrap();
        let tester = ticket.verification.as_ref().unwrap().rounds[0].verifiers[0]
            .session_id
            .clone();
        self.report(&tester, "passed");
        ticket
    }
    fn member(&self, index: usize) -> String {
        let councils = self.ticket().councils;
        let council = councils.last().unwrap();
        council.members[index].session_id.clone().unwrap()
    }
    fn reply(&mut self, index: usize, reply: Value) -> anyhow::Result<Value> {
        let member = self.member(index);
        take_input(&mut self.host, &member);
        self.host.agent_tool(&member, "reply_to_council", reply)
    }
}

/// A compare reply giving `verdict` for every criterion of an `n`-criterion rubric and overall.
fn compare_reply(n: usize, verdict: &str) -> Value {
    let criteria: Vec<Value> = (1..=n)
        .map(|i| json!({"id":format!("R{i}"),"verdict":verdict,"why":format!("{verdict} on R{i}")}))
        .collect();
    json!({"criteria":criteria,"overall":verdict,"next":"Fold the tables"})
}
/// A rank reply giving each criterion's order.
fn rank_reply(orders: &[&[&str]]) -> Value {
    let criteria: Vec<Value> = (orders.iter().enumerate())
        .map(|(at, order)| json!({"id":format!("R{}", at + 1),"order":order,"why":"read the diff"}))
        .collect();
    json!({"criteria":criteria,"next":"Fold the results table into the cycles table"})
}

#[test]
fn a_ticket_takes_a_second_and_third_attempt_from_its_start_commit_and_refuses_a_fourth() {
    let mut f = Fixture::new();
    // A ticket stored before attempts reads as one open attempt, its own.
    let ticket = f.ticket();
    assert!(ticket.attempts.is_empty());
    assert_eq!(ticket.own_attempt(), "A");
    assert!(!ticket.several_open_attempts());
    commit(&f.worktree(), "a.txt");
    let b = f.tool("create_attempt", json!({})).unwrap();
    assert_eq!(b["attempt"], "B");
    assert_eq!(b["branch"], format!("{}-b", f.ticket.branch));
    assert_eq!(b["worktree"], format!("{}-b", f.ticket.worktree));
    assert_eq!(b["start_commit"], f.base.as_str());
    let c = f.tool("create_attempt", json!({})).unwrap();
    assert_eq!(c["attempt"], "C");
    for letter in ["B", "C"] {
        let worktree = f.attempt_worktree(letter);
        assert_eq!(git(&worktree, &["rev-parse", "HEAD"]), f.base);
    }
    let ticket = f.ticket();
    let letters: Vec<&str> = ticket.attempts.iter().map(|a| a.letter.as_str()).collect();
    assert_eq!(letters, ["A", "B", "C"]);
    let a = ticket.attempt("A").unwrap();
    assert_eq!(a.implementer.as_deref(), Some(f.implementer.id.as_str()));
    assert_eq!(a.branch, f.ticket.branch);
    let fourth = refusal(f.tool("create_attempt", json!({})));
    assert!(
        fourth.contains("a ticket has at most three attempts"),
        "{fourth}"
    );
    assert_eq!(f.ticket().attempts.len(), 3);
    // An implementer of another provider, or none, is the coordinator's choice; a worker may
    // not add attempts.
    let implementer = f.implementer.id.clone();
    let worker = f.host.agent_tool(
        &implementer,
        "create_attempt",
        json!({"ticket_id":f.ticket.id}),
    );
    assert!(refusal(worker).contains("Only the ticket's project coordinator"));
}

#[test]
fn an_implementer_for_attempt_b_gets_its_own_session_and_after_keeping_b_a_call_without_attempt_returns_it()
 {
    let mut f = Fixture::new();
    let b = f.attempt_b();
    assert_ne!(b.id, f.implementer.id);
    assert_eq!(b.provider, Provider::Codex);
    let runtime = f.host.session_runtime(&b.id).unwrap();
    assert_eq!(runtime.attempt.as_deref(), Some("B"));
    assert_eq!(
        PathBuf::from(runtime.workdir.unwrap()),
        f.attempt_worktree("B")
    );
    let assignment = &f.host.messages(&b.id, None, 10).unwrap()[0].body;
    assert!(
        assignment.contains(&format!("Branch: {}-b", f.ticket.branch)),
        "{assignment}"
    );
    // A retry for B returns B's implementer, and A's is unchanged.
    let again = f
        .tool("assign_ticket", json!({"role":"implementer","instruction":"Build","attempt":"B","provider":"codex","reason":"Again"}))
        .unwrap();
    assert_eq!(again["id"], b.id.as_str());
    let a = f
        .tool(
            "assign_ticket",
            json!({"role":"implementer","instruction":"Build"}),
        )
        .unwrap();
    assert_eq!(a["id"], f.implementer.id.as_str());
    // An attempt has one implementer.
    let second = f.tool(
        "assign_ticket",
        json!({"role":"implementer","instruction":"Build","attempt":"B","focus":"Extra"}),
    );
    assert!(refusal(second).contains("Attempt B already has its implementer"));
    let unknown = f.tool(
        "assign_ticket",
        json!({"role":"implementer","instruction":"Build","attempt":"C"}),
    );
    assert!(refusal(unknown).contains("has no open attempt C"));
    f.tool("keep_attempt", json!({"attempt":"B"})).unwrap();
    let after = f
        .tool(
            "assign_ticket",
            json!({"role":"implementer","instruction":"Build"}),
        )
        .unwrap();
    assert_eq!(after["id"], b.id.as_str());
}

#[test]
fn an_attempt_after_a_verification_cycle_is_refused() {
    let mut f = Fixture::new();
    commit(&f.worktree(), "a.txt");
    let implementer = f.implementer.id.clone();
    f.report(&implementer, "ready_for_testing");
    f.host.verify_ticket(&f.ticket.id, "Full", false).unwrap();
    let refused = refusal(f.tool("create_attempt", json!({})));
    assert!(
        refused.contains("already has a verification cycle"),
        "{refused}"
    );
    assert!(f.ticket().attempts.is_empty());
    let repository = PathBuf::from(&f.ticket.worktree);
    let branch = format!("refs/heads/{}-b", f.ticket.branch);
    let exists = common::git_output(&repository, &["rev-parse", "--verify", "--quiet", &branch]);
    assert!(!exists.status.success());
}

#[test]
fn keeping_a_closes_b_with_its_branch_kept_and_its_worktree_removed() {
    let mut f = Fixture::new();
    let b = f.attempt_b();
    let b_worktree = f.attempt_worktree("B");
    commit(&b_worktree, "b.txt");
    let kept = f.tool("keep_attempt", json!({"attempt":"A"})).unwrap();
    assert_eq!(kept["kept"], "A");
    let ticket = f.ticket();
    assert_eq!(ticket.branch, f.ticket.branch);
    assert_eq!(ticket.worktree, f.ticket.worktree);
    assert_eq!(ticket.attempt("A").unwrap().state, AttemptState::Kept);
    let closed = ticket.attempt("B").unwrap();
    assert_eq!(closed.state, AttemptState::Closed);
    assert!(closed.closed_at.is_some());
    assert!(!b_worktree.exists());
    let branch = format!("refs/heads/{}", closed.branch);
    assert!(
        common::git_output(
            &f.worktree(),
            &["rev-parse", "--verify", "--quiet", &branch]
        )
        .status
        .success()
    );
    assert!(f.host.session(&b.id).unwrap().archived);
    assert!(!f.host.session(&f.implementer.id).unwrap().archived);
    // The ticket is ordinary again.
    assert!(!ticket.several_open_attempts());
}

#[test]
fn keeping_b_makes_its_branch_and_worktree_the_tickets() {
    let mut f = Fixture::new();
    let b = f.attempt_b();
    let b_worktree = f.attempt_worktree("B");
    commit(&b_worktree, "b.txt");
    let a_worktree = f.worktree();
    f.tool("keep_attempt", json!({"attempt":"b"})).unwrap();
    let ticket = f.ticket();
    assert_eq!(ticket.branch, format!("{}-b", f.ticket.branch));
    assert_eq!(PathBuf::from(&ticket.worktree), b_worktree);
    assert_eq!(ticket.own_attempt(), "B");
    assert!(!a_worktree.exists());
    assert!(f.host.session(&f.implementer.id).unwrap().archived);
    assert!(!f.host.session(&b.id).unwrap().archived);
    // B's implementer pushes B's branch, now the ticket's.
    assert!(
        common::git_output(
            &b_worktree,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{}", f.ticket.branch)
            ]
        )
        .status
        .success(),
        "A's branch is kept"
    );
}

#[test]
fn keeping_while_another_attempt_works_or_holds_files_is_refused_and_changes_nothing() {
    let mut f = Fixture::new();
    let b = f.attempt_b();
    f.host.set_status(&b.id, Status::Working).unwrap();
    let working = refusal(f.tool("keep_attempt", json!({"attempt":"A"})));
    assert!(
        working.contains(&format!("{} is still working in attempt B", b.name)),
        "{working}"
    );
    f.host.set_status(&b.id, Status::Ready).unwrap();
    std::fs::write(f.attempt_worktree("B").join("draft.txt"), "draft").unwrap();
    let dirty = refusal(f.tool("keep_attempt", json!({"attempt":"A"})));
    assert!(
        dirty.contains("holds uncommitted or untracked files"),
        "{dirty}"
    );
    let ticket = f.ticket();
    assert!(ticket.several_open_attempts());
    assert!(f.attempt_worktree("B").exists());
    assert!(!f.host.session(&b.id).unwrap().archived);
}

#[test]
fn keeping_a_takes_as_last_report_whichever_attempt_reported_last() {
    for (a_kind, b_kind, kept_state) in [
        ("ready_for_testing", "blocked", TicketState::ReadyForTesting),
        ("blocked", "ready_for_testing", TicketState::Blocked),
    ] {
        let mut f = Fixture::new();
        let a_head = commit(&f.worktree(), "a.txt");
        let b = f.attempt_b();
        commit(&f.attempt_worktree("B"), "b.txt");
        let a = f.implementer.id.clone();
        f.report(&a, a_kind);
        f.report(&b.id, b_kind);
        let kept = f.tool("keep_attempt", json!({"attempt":"A"})).unwrap();
        assert_eq!(kept["state"], json!(kept_state));
        assert_eq!(f.ticket().state, kept_state);
        if kept_state == TicketState::ReadyForTesting {
            let ticket = f.host.verify_ticket(&f.ticket.id, "Full", false).unwrap();
            let round = &ticket.verification.unwrap().rounds[0];
            assert_eq!(round.commit, a_head);
        } else {
            assert!(f.host.verify_ticket(&f.ticket.id, "Full", false).is_err());
        }
    }
}

#[test]
fn review_and_acceptance_wait_until_one_attempt_is_kept() {
    let mut f = Fixture::new();
    commit(&f.worktree(), "a.txt");
    let a = f.implementer.id.clone();
    f.report(&a, "ready_for_testing");
    f.attempt_b();
    let sessions = f.host.sessions().unwrap().len();
    // Publishing and merging run in the service; the host's unit tests cover their refusals.
    for (tool, args) in [
        ("verify_ticket", json!({"level":"Full"})),
        ("accept_ticket", json!({})),
    ] {
        let refused = refusal(f.tool(tool, args));
        assert!(
            refused.contains("has open attempts A and B; keep one with keep_attempt"),
            "{tool}: {refused}"
        );
    }
    assert_eq!(f.host.sessions().unwrap().len(), sessions);
    assert!(f.ticket().verification.is_none());
}

#[test]
fn closing_a_ticket_closes_its_other_attempts_and_keeps_their_branches() {
    let mut f = Fixture::new();
    f.attempt_b();
    let b_worktree = f.attempt_worktree("B");
    f.tool("close_ticket", json!({})).unwrap();
    let ticket = f.ticket();
    assert_eq!(ticket.state, TicketState::Closed);
    assert_eq!(ticket.attempt("B").unwrap().state, AttemptState::Closed);
    assert!(!b_worktree.exists());
}

#[test]
fn a_method_run_freezes_its_rubric_and_refuses_what_it_does_not_take() {
    let mut f = Fixture::new();
    let first = commit(&f.worktree(), "v1.txt");
    let refused = |f: &mut Fixture, args: Value| refusal(f.tool("start_method", args));
    let rubric = json!(["Finds a council in one click"]);
    for (args, said) in [
        (
            json!({"method":"Standard","council":"Second opinion","rounds":4,"rubric":rubric}),
            "Standard needs no method run",
        ),
        (
            json!({"method":"Speedrun","council":"Second opinion","rounds":4,"rubric":rubric}),
            "There is no method named Speedrun",
        ),
        (
            json!({"method":"Hill climb","council":"Nobody","rounds":4,"rubric":rubric}),
            "There is no council named Nobody",
        ),
        (
            json!({"method":"Hill climb","council":"Second opinion","rounds":6,"rubric":rubric}),
            "rounds is a whole number from 1 to 5",
        ),
        (
            json!({"method":"Hill climb","council":"Second opinion","rounds":4,"rubric":[]}),
            "at least one criterion",
        ),
    ] {
        let refusal = refused(&mut f, args);
        assert!(refusal.contains(said), "{refusal}");
    }
    assert!(f.ticket().method_runs.is_empty());
    let started = f
        .tool(
            "start_method",
            json!({"method":"hill_climb","council":"Second opinion","rounds":4,"rubric":rubric}),
        )
        .unwrap();
    assert_eq!(started["best_commit"], first.as_str());
    let second = commit(&f.worktree(), "v2.txt");
    let convene = |rubric: Value, council: &str| json!({"council":council,"mode":"compare","subject":{"commits":[first, second]},"rubric":rubric});
    let changed = refusal(f.tool(
        "convene_council",
        convene(json!(["Something else"]), "Second opinion"),
    ));
    assert!(
        changed.contains("starts a new run with start_method"),
        "{changed}"
    );
    let other = refusal(f.tool("convene_council", convene(rubric.clone(), "Code council")));
    assert!(
        other.contains("starts a new run with start_method"),
        "{other}"
    );
    let not_best = json!({"mode":"compare","subject":{"commits":[second, first]}});
    let not_best = refusal(f.tool("convene_council", not_best));
    assert!(not_best.contains("name it first"), "{not_best}");
    // The run's council and rubric are used when left out.
    f.tool(
        "convene_council",
        json!({"mode":"compare","subject":{"commits":[first, second]}}),
    )
    .unwrap();
    let ticket = f.ticket();
    let council = ticket.councils.last().unwrap();
    assert_eq!(council.run, Some(1));
    assert_eq!(council.rubric[0].text, "Finds a council in one click");
    // A new run ends the one before it, which is how the rubric changes.
    f.reply(0, compare_reply(1, "same")).unwrap();
    f.tool("start_method", json!({"method":"Hill climb","council":"Second opinion","rounds":2,"rubric":["Plainer copy"]}))
        .unwrap();
    let runs = f.ticket().method_runs;
    assert_eq!(runs[0].state, RunState::Ended);
    assert_eq!(runs[0].ended.as_deref(), Some("a new run started"));
    assert_eq!(runs[1].number, 2);
    assert!(runs[1].is_running());
}

#[test]
fn the_best_commit_moves_only_on_better_and_the_round_cap_ends_the_run() {
    let mut f = Fixture::new();
    let first = commit(&f.worktree(), "v1.txt");
    f.tool(
        "start_method",
        json!({"method":"Hill climb","council":"Second opinion","rounds":2,"rubric":["Plain"]}),
    )
    .unwrap();
    let second = commit(&f.worktree(), "v2.txt");
    f.tool(
        "convene_council",
        json!({"mode":"compare","subject":{"commits":[first, second]}}),
    )
    .unwrap();
    f.reply(0, compare_reply(1, "worse")).unwrap();
    let run = f.ticket().method_runs[0].clone();
    assert_eq!(run.best_commit, first, "worse leaves the best");
    assert!(run.is_running());
    let third = commit(&f.worktree(), "v3.txt");
    f.tool(
        "convene_council",
        json!({"mode":"compare","subject":{"commits":[first, third]}}),
    )
    .unwrap();
    f.reply(0, compare_reply(1, "better")).unwrap();
    let run = f.ticket().method_runs[0].clone();
    assert_eq!(run.best_commit, third, "better moves the best");
    assert_eq!(run.state, RunState::Ended);
    assert_eq!(run.ended.as_deref(), Some("its rounds are used"));
    // Another round of the run is refused; any other council is free.
    let fourth = commit(&f.worktree(), "v4.txt");
    let again = json!({"council":"Second opinion","mode":"compare","subject":{"commits":[third, fourth]},"rubric":["Plain"]});
    let refused = refusal(f.tool("convene_council", again));
    assert!(refused.contains("rounds are used"), "{refused}");
    f.tool("convene_council", json!({"council":"Second opinion","mode":"compare","subject":{"commits":[third, fourth]},"rubric":["Plainer"]}))
        .unwrap();
    assert_eq!(f.ticket().councils.last().unwrap().run, None);
}

#[test]
fn a_run_ends_when_review_starts_and_later_councils_are_free() {
    let mut f = Fixture::new();
    let first = commit(&f.worktree(), "v1.txt");
    f.tool(
        "start_method",
        json!({"method":"Hill climb","council":"Second opinion","rounds":4,"rubric":["Plain"]}),
    )
    .unwrap();
    let second = commit(&f.worktree(), "v2.txt");
    let a = f.implementer.id.clone();
    f.report(&a, "ready_for_testing");
    f.host.verify_ticket(&f.ticket.id, "Full", false).unwrap();
    let run = f.ticket().method_runs[0].clone();
    assert_eq!(run.ended.as_deref(), Some("review started"));
    f.tool("convene_council", json!({"council":"Code council","mode":"compare","subject":{"commits":[first, second]},"rubric":["Another rubric"]}))
        .unwrap();
}

#[test]
fn a_bake_off_ranks_two_attempts_keeps_the_first_and_ends_with_a_passed_review() {
    let mut f = Fixture::new();
    let rubric = json!(["Fewest tables", "Simplest migration", "Plainest names"]);
    f.tool(
        "start_method",
        json!({"method":"Bake-off","council":"Code council","rounds":1,"rubric":rubric}),
    )
    .unwrap();
    let a_head = commit(&f.worktree(), "a.txt");
    let b = f.attempt_b();
    let b_head = commit(&f.attempt_worktree("B"), "b.txt");
    let a = f.implementer.id.clone();
    f.report(&a, "ready_for_testing");
    f.report(&b.id, "ready_for_testing");
    // The run's council ranks the attempts' heads; its members reply through reply_to_council.
    let convened = f
        .tool(
            "convene_council",
            json!({"mode":"rank","subject":{"commits":[a_head, b_head]}}),
        )
        .unwrap();
    assert_eq!(convened["members"].as_array().unwrap().len(), 2);
    let council = f.ticket().councils.last().unwrap().clone();
    assert_eq!(council.attempts, ["A", "B"]);
    assert_eq!(council.council, "Code council");
    let missing = f.reply(0, rank_reply(&[&["A", "B"], &["A"], &["B", "A"]]));
    assert!(refusal(missing).contains("B"));
    f.reply(0, rank_reply(&[&["A", "B"], &["A", "B"], &["B", "A"]]))
        .unwrap();
    f.reply(1, rank_reply(&[&["A", "B"], &["B", "A"], &["B", "A"]]))
        .unwrap();
    let council = f.ticket().councils.last().unwrap().clone();
    let combined = council.combined.unwrap();
    assert_eq!(combined.order, ["A", "B"]);
    let wake = (f
        .host
        .messages(&f.coordinator.id, None, 100)
        .unwrap()
        .into_iter())
    .find(|m| m.id.ends_with(":result"))
    .unwrap();
    assert!(wake.body.contains("A ranks first on"), "{}", wake.body);
    // Keeping A closes B, ends the run and leaves A's report as the ticket's state.
    f.tool("keep_attempt", json!({"attempt":"A"})).unwrap();
    let ticket = f.ticket();
    assert_eq!(ticket.state, TicketState::ReadyForTesting);
    assert_eq!(
        ticket.method_runs[0].ended.as_deref(),
        Some("attempt A was kept")
    );
    assert!(f.host.session(&b.id).unwrap().archived);
    // The kept attempt gets the standard review, which alone accepts it.
    let reviewed = f.verify_and_pass();
    assert_eq!(reviewed.verification.unwrap().rounds[0].commit, a_head);
    let accepted = f.host.accept_ticket(&f.ticket.id, None).unwrap();
    assert_eq!(accepted.state, TicketState::Accepted);
}

#[test]
fn a_hill_climb_keeps_better_rounds_goes_back_after_worse_and_ends_with_a_passed_review() {
    let mut f = Fixture::new();
    let first = commit(&f.worktree(), "v1.txt");
    f.tool("start_method", json!({"method":"Hill climb","council":"Second opinion","rounds":4,"rubric":["Finds a council in one click","Providers obvious"]}))
        .unwrap();
    // Round 1 is better: it becomes the best commit.
    let second = commit(&f.worktree(), "v2.txt");
    f.tool(
        "convene_council",
        json!({"mode":"compare","subject":{"commits":[first, second]}}),
    )
    .unwrap();
    f.reply(0, compare_reply(2, "better")).unwrap();
    // Round 2 is worse: the best stays, and the implementer goes back to it.
    let third = commit(&f.worktree(), "v3.txt");
    f.tool(
        "convene_council",
        json!({"mode":"compare","subject":{"commits":[second, third]}}),
    )
    .unwrap();
    f.reply(0, compare_reply(2, "worse")).unwrap();
    let ticket = f.ticket();
    let run = &ticket.method_runs[0];
    assert_eq!(run.best_commit, second);
    let verdicts: Vec<Option<Verdict>> = (run.rounds(&ticket.councils).iter())
        .map(|c| c.combined.as_ref().unwrap().overall)
        .collect();
    assert_eq!(verdicts, [Some(Verdict::Better), Some(Verdict::Worse)]);
    git(&f.worktree(), &["reset", "-q", "--hard", &second]);
    let a = f.implementer.id.clone();
    f.report(&a, "ready_for_testing");
    // The best commit gets the standard review, which alone accepts it.
    let reviewed = f.verify_and_pass();
    assert_eq!(reviewed.verification.unwrap().rounds[0].commit, second);
    assert_eq!(
        f.ticket().method_runs[0].ended.as_deref(),
        Some("review started")
    );
    let accepted = f.host.accept_ticket(&f.ticket.id, None).unwrap();
    assert_eq!(accepted.state, TicketState::Accepted);
}

#[test]
fn the_coordinators_instructions_carry_each_method_with_the_humans_rules() {
    let f = Fixture::new();
    f.host
        .skills()
        .save_rules(Skill::BakeOff, "Use at most two attempts")
        .unwrap();
    let text = f.host.session_instructions(&f.coordinator).unwrap();
    for heading in [
        "### Method: Standard",
        "### Method: Bake-off",
        "### Method: Hill climb",
    ] {
        assert!(text.contains(heading), "{heading} in {text}");
    }
    let bake_off = &text[text.find("### Method: Bake-off").unwrap()..];
    let bake_off = &bake_off[..bake_off.find("### Method: Hill climb").unwrap()];
    assert!(bake_off.contains("Use it: Up to 3 attempts on different providers."));
    assert!(bake_off.contains("# Bake-off — v1"));
    assert!(bake_off.trim_end().ends_with("Use at most two attempts"));
    assert!(bake_off.contains("### Your own rules for Bake-off"));
    // Only the project coordinator gets the methods.
    let implementer = f.host.session_instructions(&f.implementer).unwrap();
    assert!(!implementer.contains("### Method:"));
}

#[test]
fn no_attempt_is_added_once_one_was_kept() {
    let mut f = Fixture::new();
    f.attempt_b();
    f.tool("keep_attempt", json!({"attempt":"A"})).unwrap();
    let refused = refusal(f.tool("create_attempt", json!({})));
    assert!(
        refused.contains("already kept attempt A; attempts are added only before one is kept"),
        "{refused}"
    );
    assert_eq!(f.ticket().attempts.len(), 2);
}

#[test]
fn an_implementer_with_a_focus_is_attempt_as_and_keeping_a_takes_its_report() {
    let mut f = Fixture::new();
    let repository = f.ticket.repository_id.clone();
    let ticket = f
        .host
        .create_ticket(&f.coordinator.id, &repository, "Results view", "Show them")
        .unwrap();
    let focused = f
        .host
        .assign_ticket(
            &ticket.id,
            Role::Implementer,
            Provider::Claude,
            "Build",
            Some("Store"),
        )
        .unwrap();
    f.ticket = ticket;
    f.attempt_b();
    let a = f.ticket().attempt("A").unwrap().clone();
    assert_eq!(a.implementer.as_deref(), Some(focused.id.as_str()));
    commit(&f.worktree(), "a.txt");
    f.report(&focused.id, "ready_for_testing");
    let b = f
        .ticket()
        .attempt("B")
        .unwrap()
        .implementer
        .clone()
        .unwrap();
    f.report(&b, "blocked");
    f.tool("keep_attempt", json!({"attempt":"A"})).unwrap();
    assert_eq!(f.ticket().state, TicketState::ReadyForTesting);
}

#[test]
fn keeping_b_while_a_council_runs_leaves_its_members_and_the_council_ends_with_their_replies() {
    let mut f = Fixture::new();
    let a_head = commit(&f.worktree(), "a.txt");
    f.attempt_b();
    let b_head = commit(&f.attempt_worktree("B"), "b.txt");
    f.tool("convene_council", json!({"council":"Code council","mode":"rank","subject":{"commits":[a_head, b_head]},"rubric":["Simpler"]}))
        .unwrap();
    let members = [f.member(0), f.member(1)];
    f.tool("keep_attempt", json!({"attempt":"B"})).unwrap();
    for member in &members {
        assert!(!f.host.session(member).unwrap().archived);
    }
    f.reply(0, rank_reply(&[&["B", "A"]])).unwrap();
    f.reply(1, rank_reply(&[&["B", "A"]])).unwrap();
    let ticket = f.ticket();
    assert!(ticket.running_council().is_none());
    assert_eq!(
        ticket.councils[0].combined.as_ref().unwrap().order,
        ["B", "A"]
    );
}
