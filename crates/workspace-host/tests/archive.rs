mod common;
use common::git_output as git;
use serde_json::json;
use std::{fs, path::Path, process::Command};
use workspace_core::{
    ArchiveOutcome, Provider, Receipt, Role, Session, Status, Ticket, TicketState, UncommittedWork,
};
#[cfg(target_os = "macos")]
use workspace_core::{Job, PROCESS_NOTICE_PREFIX};
use workspace_host::Host;

fn succeed(path: &Path, args: &[&str]) {
    let output = git(path, args);
    assert!(output.status.success(), "{output:?}");
}

/// A repository whose build output under target/ is ignored.
fn repository(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::write(path.join(".gitignore"), "target/\n").unwrap();
    succeed(path, &["init", "-q", "-b", "main"]);
    succeed(path, &["add", ".gitignore"]);
    succeed(path, &["commit", "-q", "-m", "Fixture"]);
}

/// A project using the `web` repository; the second session is its coordinator, which owns the
/// tickets, returned again for readability.
fn team(host: &mut Host, directory: &Path) -> (Session, Session) {
    host.set_workspaces_dir(directory.join("workspaces").to_str().unwrap())
        .unwrap();
    let project = host.create_project("Theme rollout").unwrap();
    let root = host
        .sessions()
        .unwrap()
        .into_iter()
        .find(|s| s.project_id == project.id)
        .unwrap();
    repository(&directory.join("web"));
    let attached = host
        .attach_repository(&project.id, directory.join("web").to_str().unwrap(), "HEAD")
        .unwrap();
    assert_eq!(host.repositories().unwrap(), [attached]);
    (root.clone(), root)
}

/// A ticket with committed work and ignored build output in its worktree.
fn worked_ticket(host: &mut Host, coordinator: &Session, title: &str) -> Ticket {
    let repository = host.repositories().unwrap().remove(0);
    let ticket = host
        .create_ticket(&coordinator.id, &repository.id, title, "Style it")
        .unwrap();
    let worktree = Path::new(&ticket.worktree);
    fs::write(worktree.join("style.css"), "body {}\n").unwrap();
    succeed(worktree, &["add", "style.css"]);
    succeed(worktree, &["commit", "-q", "-m", "Style"]);
    fs::create_dir_all(worktree.join("target")).unwrap();
    fs::write(worktree.join("target/build.o"), "binary").unwrap();
    ticket
}

fn branch_exists(directory: &Path, ticket: &Ticket) -> bool {
    git(
        &directory.join("web"),
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{}", ticket.branch),
        ],
    )
    .status
    .success()
}

/// Starts verification of a ticket its implementer reported ready, returning the verifier.
fn verifying(host: &mut Host, ticket: &Ticket) -> Session {
    common::one_tester(host);
    let implementer = host
        .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
        .unwrap();
    host.agent_tool(
        &implementer.id,
        "report",
        json!({"message_id":"ready","kind":"ready_for_testing","body":"Committed"}),
    )
    .unwrap();
    let verified: Ticket = serde_json::from_value(
        host.agent_tool(
            &ticket.coordinator_id,
            "verify_ticket",
            common::verify_args(&ticket.id),
        )
        .unwrap(),
    )
    .unwrap();
    let verifier = &verified.verification.unwrap().rounds[0].verifiers[0];
    host.session(&verifier.session_id).unwrap()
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

fn pass(host: &mut Host, verifier: &Session) {
    take_input(host, &verifier.id);
    host.agent_tool(
        &verifier.id,
        "report",
        json!({"message_id":"done","kind":"passed","body":"Green"}),
    )
    .unwrap();
}

fn passed(host: &mut Host, ticket: &Ticket) -> Session {
    let verifier = verifying(host, ticket);
    pass(host, &verifier);
    assert_eq!(host.ticket(&ticket.id).unwrap().state, TicketState::Passed);
    verifier
}

#[test]
fn archiving_a_project_hides_its_tree_stops_it_and_keeps_its_history() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    host.send("kept", None, &root.id, "Keep this conversation")
        .unwrap();
    host.set_live(&root.project_id, true).unwrap();

    host.set_archived(&root.id, true).unwrap();

    assert!(host.session(&root.id).unwrap().archived);
    assert!(host.session(&coordinator.id).unwrap().archived);
    assert!(host.live_projects().unwrap().is_empty());
    let refused = host.send("late", None, &root.id, "Hello").unwrap_err();
    assert!(refused.to_string().contains("archived"), "{refused}");
    drop(host);

    let host = Host::open_set_up(directory.path().join("home")).unwrap();
    assert!(host.session(&root.id).unwrap().archived);
    assert_eq!(
        host.messages(&root.id, None, 100).unwrap()[0].body,
        "Keep this conversation"
    );
}

#[test]
fn archiving_a_project_removes_clean_worktrees_and_restoring_re_creates_them() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    host.send("kept", None, &coordinator.id, "Keep this conversation")
        .unwrap();

    host.set_archived(&coordinator.id, true).unwrap();

    assert!(!Path::new(&ticket.worktree).exists());
    assert!(branch_exists(directory.path(), &ticket));
    drop(host);
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    assert_eq!(host.ticket(&ticket.id).unwrap().state, TicketState::Planned);
    assert_eq!(
        host.messages(&coordinator.id, None, 100).unwrap()[0].body,
        "Keep this conversation"
    );

    host.set_archived(&coordinator.id, false).unwrap();

    let worktree = Path::new(&ticket.worktree);
    assert_eq!(
        String::from_utf8(git(worktree, &["branch", "--show-current"]).stdout)
            .unwrap()
            .trim(),
        ticket.branch
    );
    assert!(worktree.join("style.css").exists());
    assert!(!host.session(&root.id).unwrap().archived);
}

#[test]
fn restoring_without_the_ticket_branch_names_the_ticket() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    host.set_archived(&coordinator.id, true).unwrap();
    succeed(
        &directory.path().join("web"),
        &["branch", "-D", &ticket.branch],
    );

    let refused = host
        .set_archived(&coordinator.id, false)
        .unwrap_err()
        .to_string();

    assert!(refused.contains(&ticket.id), "{refused}");
    assert!(refused.contains("\"Toolbar\""), "{refused}");
    assert!(host.session(&coordinator.id).unwrap().archived);
}

#[test]
fn unsaved_work_blocks_the_whole_archive() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let clean = worked_ticket(&mut host, &coordinator, "Clean");
    let modified = worked_ticket(&mut host, &coordinator, "Modified");
    let untracked = worked_ticket(&mut host, &coordinator, "Untracked");
    fs::write(Path::new(&modified.worktree).join("style.css"), "edited").unwrap();
    fs::write(Path::new(&untracked.worktree).join("notes.md"), "draft").unwrap();

    let refused = host.set_archived(&root.id, true).unwrap_err().to_string();

    for blocker in [modified.id.as_str(), &untracked.id, "\"Modified\""] {
        assert!(refused.contains(blocker), "{refused}");
    }
    for ticket in [&clean, &modified, &untracked] {
        assert!(Path::new(&ticket.worktree).exists());
    }
    assert!(host.sessions().unwrap().iter().all(|s| !s.archived));
}

#[test]
fn archiving_answers_unsaved_work_with_its_tickets_and_changes_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let clean = worked_ticket(&mut host, &coordinator, "Clean");
    let modified = worked_ticket(&mut host, &coordinator, "Modified");
    let untracked = worked_ticket(&mut host, &coordinator, "Untracked");
    fs::write(Path::new(&modified.worktree).join("style.css"), "edited").unwrap();
    // Each file in an untracked folder counts; the ignored build output does not.
    let notes = Path::new(&untracked.worktree).join("notes");
    fs::create_dir_all(&notes).unwrap();
    fs::write(notes.join("a.md"), "draft").unwrap();
    fs::write(notes.join("b.md"), "draft").unwrap();
    let agent = host
        .assign_ticket(
            &modified.id,
            Role::Implementer,
            Provider::Claude,
            "Do",
            None,
        )
        .unwrap();
    start_turn(&db, &agent);
    host.set_status(&agent.id, Status::Working).unwrap();

    let outcome = host.archive_session(&root.id, false).unwrap();

    let work = |ticket: &Ticket, changed_files| UncommittedWork {
        ticket_id: ticket.id.clone(),
        title: ticket.title.clone(),
        repository: "web".into(),
        changed_files,
        child_project: None,
    };
    assert_eq!(
        outcome,
        ArchiveOutcome::UncommittedWork {
            tickets: vec![work(&modified, 1), work(&untracked, 2)]
        }
    );
    for ticket in [&clean, &modified, &untracked] {
        assert!(Path::new(&ticket.worktree).exists());
    }
    assert!(host.sessions().unwrap().iter().all(|s| !s.archived));
    assert_eq!(host.session(&agent.id).unwrap().status, Status::Working);
    assert!(host.pending_worktree_removals().unwrap().is_empty());
}

#[test]
fn discarding_unsaved_work_removes_the_worktrees_keeps_the_branches_and_archives() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let clean = worked_ticket(&mut host, &coordinator, "Clean");
    let modified = worked_ticket(&mut host, &coordinator, "Modified");
    fs::write(Path::new(&modified.worktree).join("style.css"), "edited").unwrap();
    fs::write(Path::new(&modified.worktree).join("notes.md"), "draft").unwrap();

    let outcome = host.archive_session(&root.id, true).unwrap();

    let ArchiveOutcome::Archived {
        affected,
        discarded,
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(affected[0].id, root.id);
    assert_eq!(discarded.len(), 1);
    assert_eq!(discarded[0].ticket_id, modified.id);
    assert_eq!(discarded[0].changed_files, 2);
    assert!(host.session(&coordinator.id).unwrap().archived);
    for ticket in [&clean, &modified] {
        assert!(!Path::new(&ticket.worktree).exists());
        assert!(branch_exists(directory.path(), ticket));
    }

    // Restoring brings back the committed work only.
    host.set_archived(&coordinator.id, false).unwrap();
    let restored = Path::new(&modified.worktree);
    assert_eq!(
        fs::read_to_string(restored.join("style.css")).unwrap(),
        "body {}\n"
    );
    assert!(!restored.join("notes.md").exists());
}

#[test]
fn a_locked_worktree_refuses_the_archive_even_with_a_discard() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let modified = worked_ticket(&mut host, &coordinator, "Modified");
    let locked = worked_ticket(&mut host, &coordinator, "Locked");
    fs::write(Path::new(&modified.worktree).join("style.css"), "edited").unwrap();
    succeed(
        &directory.path().join("web"),
        &["worktree", "lock", &locked.worktree],
    );

    for discard in [false, true] {
        let refused = host
            .archive_session(&coordinator.id, discard)
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains(&locked.id) && refused.contains("locked"),
            "{refused}"
        );
    }

    assert!(Path::new(&modified.worktree).join("style.css").exists());
    assert!(!host.session(&coordinator.id).unwrap().archived);
}

#[test]
fn a_discard_completes_a_removal_deferred_by_a_turn_after_a_restart() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    fs::write(Path::new(&ticket.worktree).join("notes.md"), "draft").unwrap();
    let agent = host
        .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
        .unwrap();
    start_turn(&db, &agent);
    host.set_status(&agent.id, Status::Working).unwrap();

    let outcome = host.archive_session(&root.id, true).unwrap();
    assert!(
        matches!(outcome, ArchiveOutcome::Archived { .. }),
        "{outcome:?}"
    );
    assert_eq!(
        host.pending_worktree_removals().unwrap(),
        std::slice::from_ref(&ticket.id)
    );
    // The turn writes more before it ends, and the host restarts meanwhile.
    fs::write(Path::new(&ticket.worktree).join("partial.rs"), "fn").unwrap();
    drop(host);
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    finish_turn(&db, &mut host, &agent);

    assert!(!Path::new(&ticket.worktree).exists());
    assert!(branch_exists(directory.path(), &ticket));
    assert!(host.pending_worktree_removals().unwrap().is_empty());
    assert!(host.open_attention(&root.project_id).unwrap().is_empty());
}

#[test]
fn closing_or_accepting_removes_a_clean_worktree_and_refuses_unsaved_work() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let closing = worked_ticket(&mut host, &coordinator, "Review");
    let accepting = worked_ticket(&mut host, &coordinator, "Toolbar");
    passed(&mut host, &accepting);
    let accept = json!({"ticket_id":accepting.id});
    for ticket in [&closing, &accepting] {
        fs::write(Path::new(&ticket.worktree).join("notes.md"), "draft").unwrap();
    }

    let refused = host.close_ticket(&closing.id).unwrap_err().to_string();
    assert!(refused.contains(&closing.id), "{refused}");
    let refused = host
        .agent_tool(&coordinator.id, "accept_ticket", accept.clone())
        .unwrap_err()
        .to_string();
    assert!(refused.contains(&accepting.id), "{refused}");
    assert_eq!(
        host.ticket(&closing.id).unwrap().state,
        TicketState::Planned
    );
    assert_eq!(
        host.ticket(&accepting.id).unwrap().state,
        TicketState::Passed
    );

    for ticket in [&closing, &accepting] {
        fs::remove_file(Path::new(&ticket.worktree).join("notes.md")).unwrap();
    }
    host.close_ticket(&closing.id).unwrap();
    host.agent_tool(&coordinator.id, "accept_ticket", accept)
        .unwrap();

    for ticket in [&closing, &accepting] {
        assert!(!Path::new(&ticket.worktree).exists());
        assert!(branch_exists(directory.path(), ticket));
    }
    assert_eq!(
        host.ticket(&accepting.id).unwrap().state,
        TicketState::Accepted
    );
}

#[test]
fn missing_worktrees_neither_block_archiving_nor_opening_and_restore_re_creates_them() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let open = worked_ticket(&mut host, &coordinator, "Toolbar");
    let closing = worked_ticket(&mut host, &coordinator, "Review");
    for ticket in [&open, &closing] {
        fs::remove_dir_all(&ticket.worktree).unwrap();
    }

    host.close_ticket(&closing.id).unwrap();
    host.set_archived(&coordinator.id, true).unwrap();
    drop(host);
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    host.set_archived(&coordinator.id, false).unwrap();

    assert!(Path::new(&open.worktree).join("style.css").exists());
    assert!(!Path::new(&closing.worktree).exists());
}

/// The store, for opening and finishing provider runs as the service would.
fn store(directory: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(directory.join("home/workspace.sqlite3")).unwrap()
}

fn start_turn(db: &rusqlite::Connection, agent: &Session) {
    db.execute(
        "INSERT INTO provider_runs(id,session_id,messages,started_at,detail) VALUES (?1,?1,'[]',1,'{}')",
        [&agent.id],
    )
    .unwrap();
}

fn finish_turn(db: &rusqlite::Connection, host: &mut Host, agent: &Session) {
    db.execute(
        "UPDATE provider_runs SET finished_at=2 WHERE id=?1",
        [&agent.id],
    )
    .unwrap();
    host.settle_pending_worktrees();
}

/// A passed ticket whose verifier reported and is still writing its summary.
fn reported_in_turn(
    host: &mut Host,
    db: &rusqlite::Connection,
    coordinator: &Session,
) -> (Ticket, Session) {
    let ticket = worked_ticket(host, coordinator, "Toolbar");
    let tester = verifying(host, &ticket);
    start_turn(db, &tester);
    host.set_status(&tester.id, Status::Working).unwrap();
    pass(host, &tester);
    (ticket, tester)
}

fn notices(host: &Host, session: &Session) -> Vec<String> {
    host.messages(&session.id, None, 100)
        .unwrap()
        .into_iter()
        .filter(|m| m.id.starts_with("worktree-kept:"))
        .map(|m| m.body)
        .collect()
}

#[test]
fn accepting_while_the_tester_is_in_its_turn_removes_the_worktree_when_the_turn_ends() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let (ticket, tester) = reported_in_turn(&mut host, &db, &coordinator);

    host.agent_tool(
        &coordinator.id,
        "accept_ticket",
        json!({"ticket_id":ticket.id}),
    )
    .unwrap();
    assert_eq!(
        host.ticket(&ticket.id).unwrap().state,
        TicketState::Accepted
    );
    assert!(Path::new(&ticket.worktree).exists());
    assert_eq!(
        host.pending_worktree_removals().unwrap(),
        std::slice::from_ref(&ticket.id)
    );
    host.settle_pending_worktrees();
    assert!(Path::new(&ticket.worktree).exists());

    // The pending removal survives a restart.
    drop(host);
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    assert_eq!(
        host.pending_worktree_removals().unwrap(),
        std::slice::from_ref(&ticket.id)
    );

    finish_turn(&db, &mut host, &tester);

    assert!(!Path::new(&ticket.worktree).exists());
    assert!(branch_exists(directory.path(), &ticket));
    assert!(host.pending_worktree_removals().unwrap().is_empty());
}

#[test]
fn work_left_after_acceptance_keeps_the_worktree_and_tells_the_coordinator_once() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let (ticket, tester) = reported_in_turn(&mut host, &db, &coordinator);
    host.agent_tool(
        &coordinator.id,
        "accept_ticket",
        json!({"ticket_id":ticket.id}),
    )
    .unwrap();
    fs::write(Path::new(&ticket.worktree).join("summary.md"), "late").unwrap();

    finish_turn(&db, &mut host, &tester);
    host.settle_pending_worktrees();

    assert!(Path::new(&ticket.worktree).join("summary.md").exists());
    assert!(host.pending_worktree_removals().unwrap().is_empty());
    let sent = notices(&host, &coordinator);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains(&ticket.id) && sent[0].contains(&ticket.worktree));
    assert!(sent[0].contains("untracked"), "{}", sent[0]);
}

#[test]
fn closing_while_the_reviewer_is_in_its_turn_removes_the_worktree_when_the_turn_ends() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Review");
    let reviewer = host
        .assign_ticket(&ticket.id, Role::Reviewer, Provider::Claude, "Review", None)
        .unwrap();
    start_turn(&db, &reviewer);
    host.agent_tool(
        &reviewer.id,
        "report",
        json!({"message_id":"done","kind":"completed","body":"Findings"}),
    )
    .unwrap();

    host.close_ticket(&ticket.id).unwrap();
    assert_eq!(host.ticket(&ticket.id).unwrap().state, TicketState::Closed);
    assert!(Path::new(&ticket.worktree).exists());

    finish_turn(&db, &mut host, &reviewer);
    assert!(!Path::new(&ticket.worktree).exists());
}

#[test]
fn archiving_mid_turn_defers_removal_and_an_archived_tree_asks_the_human_about_kept_work() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let clean = worked_ticket(&mut host, &coordinator, "Clean");
    let left = worked_ticket(&mut host, &coordinator, "Left");
    let mut agents = vec![];
    for ticket in [&clean, &left] {
        let agent = host
            .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
            .unwrap();
        start_turn(&db, &agent);
        host.set_status(&agent.id, Status::Working).unwrap();
        agents.push(agent);
    }

    host.set_archived(&root.id, true).unwrap();
    assert!(host.session(&coordinator.id).unwrap().archived);
    assert_eq!(host.pending_worktree_removals().unwrap().len(), 2);
    // The cancelled agent left a file behind.
    fs::write(Path::new(&left.worktree).join("partial.rs"), "fn").unwrap();
    for agent in &agents {
        finish_turn(&db, &mut host, agent);
    }

    assert!(!Path::new(&clean.worktree).exists());
    assert!(Path::new(&left.worktree).join("partial.rs").exists());
    assert!(host.pending_worktree_removals().unwrap().is_empty());
    let asked = host.open_attention(&root.project_id).unwrap();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].prompt.contains(&left.id), "{}", asked[0].prompt);

    // Restoring brings back the clean worktree and keeps the other.
    host.set_archived(&coordinator.id, false).unwrap();
    assert!(Path::new(&clean.worktree).join("style.css").exists());
}

#[test]
fn restoring_cancels_a_pending_removal() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let agent = host
        .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
        .unwrap();
    start_turn(&db, &agent);

    host.set_archived(&coordinator.id, true).unwrap();
    host.set_archived(&coordinator.id, false).unwrap();
    finish_turn(&db, &mut host, &agent);

    assert!(host.pending_worktree_removals().unwrap().is_empty());
    assert!(Path::new(&ticket.worktree).exists());
}

#[test]
fn an_unmarked_finished_ticket_keeps_its_worktree_when_turns_end() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Legacy");
    let agent = host
        .assign_ticket(&ticket.id, Role::Tester, Provider::Claude, "Test", None)
        .unwrap();
    // Accepted before removal existed: its worktree is still on disk.
    db.execute(
        "UPDATE tickets SET data=json_set(data,'$.state','accepted') WHERE id=?1",
        [&ticket.id],
    )
    .unwrap();
    start_turn(&db, &agent);

    finish_turn(&db, &mut host, &agent);
    drop(host);
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    host.settle_pending_worktrees();

    assert!(Path::new(&ticket.worktree).exists());
}

#[test]
fn a_locked_worktree_blocks_the_archive_before_anything_is_removed() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let first = worked_ticket(&mut host, &coordinator, "First");
    let locked = worked_ticket(&mut host, &coordinator, "Locked");
    succeed(
        &directory.path().join("web"),
        &["worktree", "lock", &locked.worktree],
    );

    let refused = host
        .set_archived(&coordinator.id, true)
        .unwrap_err()
        .to_string();

    assert!(
        refused.contains(&locked.id) && refused.contains("locked"),
        "{refused}"
    );
    assert!(Path::new(&first.worktree).exists());
    assert!(!host.session(&coordinator.id).unwrap().archived);
}

#[test]
fn a_failed_archive_re_creates_the_worktrees_it_removed() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let db = rusqlite::Connection::open(directory.path().join("home/workspace.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_archive BEFORE INSERT ON activity WHEN NEW.kind='archived'
         BEGIN SELECT RAISE(ABORT,'injected'); END;",
    )
    .unwrap();

    assert!(host.set_archived(&coordinator.id, true).is_err());

    assert!(Path::new(&ticket.worktree).join("style.css").exists());
    assert!(!host.session(&coordinator.id).unwrap().archived);
}

#[test]
fn an_empty_folder_left_on_a_stale_worktree_is_replaced_and_any_other_folder_refused() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let worktree = Path::new(&ticket.worktree);
    fs::remove_dir_all(worktree).unwrap();
    fs::create_dir(worktree).unwrap();

    host.set_archived(&coordinator.id, false).unwrap();
    assert!(worktree.join("style.css").exists());

    fs::remove_dir_all(worktree).unwrap();
    fs::create_dir(worktree).unwrap();
    fs::write(worktree.join("stray.txt"), "keep me").unwrap();
    let refused = host
        .set_archived(&coordinator.id, false)
        .unwrap_err()
        .to_string();
    assert!(refused.contains(&ticket.id), "{refused}");
    assert!(worktree.join("stray.txt").exists());
}

/// Makes recording the activity `kind` fail until the returned connection drops the trigger.
fn fail_activity(directory: &Path, kind: &str) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(directory.join("home/workspace.sqlite3")).unwrap();
    db.execute_batch(&format!(
        "CREATE TRIGGER fail_activity BEFORE INSERT ON activity WHEN NEW.kind='{kind}'
         BEGIN SELECT RAISE(ABORT,'injected'); END;"
    ))
    .unwrap();
    db
}

#[test]
fn a_failed_close_keeps_the_ticket_its_agents_and_worktree_and_a_retry_closes_it() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Review");
    let reviewer = host
        .assign_ticket(&ticket.id, Role::Reviewer, Provider::Claude, "Review", None)
        .unwrap();
    let db = fail_activity(directory.path(), "ticket_closed");

    assert!(host.close_ticket(&ticket.id).is_err());

    assert_eq!(
        host.ticket(&ticket.id).unwrap().state,
        TicketState::Assigned
    );
    assert!(!host.session(&reviewer.id).unwrap().archived);
    assert!(Path::new(&ticket.worktree).join("style.css").exists());

    db.execute_batch("DROP TRIGGER fail_activity").unwrap();
    host.close_ticket(&ticket.id).unwrap();
    assert_eq!(host.ticket(&ticket.id).unwrap().state, TicketState::Closed);
    assert!(host.session(&reviewer.id).unwrap().archived);
    assert!(!Path::new(&ticket.worktree).exists());
}

#[cfg(target_os = "macos")]
#[test]
fn a_close_that_fails_after_stopping_processes_says_so_and_tells_the_agent() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Review");
    let reviewer = host
        .assign_ticket(&ticket.id, Role::Reviewer, Provider::Claude, "Review", None)
        .unwrap();
    let db = fail_activity(directory.path(), "ticket_closed");
    let mut left = Started::by(&db, &reviewer);

    // The worktree could be removed, so the processes were stopped; then the close failed.
    assert!(host.close_ticket(&ticket.id).is_err());

    // A stop cannot be undone. The record says why it happened, not that the agent was
    // archived, and the agent, still there, reads the notice at its next turn.
    assert!(!host.session(&reviewer.id).unwrap().archived);
    assert_eq!(left.stopped(&db), (true, Some("archive_failed".into())));
    let notices = |host: &Host| -> Vec<(String, Receipt)> {
        let messages = host.messages(&reviewer.id, None, 100).unwrap().into_iter();
        let notices = messages.filter(|m| m.id.starts_with("processes:stopped:"));
        notices.map(|m| (m.body, m.receipt)).collect()
    };
    let told = notices(&host);
    let said = format!(
        "Stopped 1 process {name} had left running. It was the program `sleep`.\nProcess group {group} · stopped when {name} was to be archived, which then failed.",
        name = reviewer.name,
        group = left.0.id()
    );
    assert_eq!(told, [(said, Receipt::Queued)]);

    // The retry closes the ticket and has nothing left to stop or to say.
    db.execute_batch("DROP TRIGGER fail_activity").unwrap();
    host.close_ticket(&ticket.id).unwrap();
    assert!(host.session(&reviewer.id).unwrap().archived);
    assert_eq!(notices(&host).len(), 1);
    assert_eq!(left.stopped(&db).1.as_deref(), Some("archive_failed"));
}

#[test]
fn a_close_whose_commit_fails_rolls_back_and_leaves_no_open_transaction() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Review");
    let db = rusqlite::Connection::open(directory.path().join("home/workspace.sqlite3")).unwrap();
    // Only the commit checks the deferred key, after close_ticket's change succeeded.
    db.execute_batch(
        "CREATE TABLE commit_check (ticket TEXT REFERENCES tickets(id) DEFERRABLE INITIALLY DEFERRED);
         CREATE TRIGGER fail_commit AFTER INSERT ON activity WHEN NEW.kind='ticket_closed'
         BEGIN INSERT INTO commit_check VALUES ('missing'); END;",
    )
    .unwrap();

    let refused = host.close_ticket(&ticket.id).unwrap_err().to_string();

    assert!(refused.contains("FOREIGN KEY"), "{refused}");
    assert_eq!(host.ticket(&ticket.id).unwrap().state, TicketState::Planned);
    assert!(Path::new(&ticket.worktree).join("style.css").exists());
    host.send("after", None, &root.id, "Still writable")
        .unwrap();
    drop(host);
    let host = Host::open_set_up(directory.path().join("home")).unwrap();
    assert_eq!(
        host.messages(&root.id, None, 10).unwrap()[0].body,
        "Still writable"
    );
}

#[test]
fn a_failed_restore_keeps_the_pending_removal() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let agent = host
        .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
        .unwrap();
    start_turn(&db, &agent);
    host.set_archived(&coordinator.id, true).unwrap();
    let failing = fail_activity(directory.path(), "restored");

    assert!(host.set_archived(&coordinator.id, false).is_err());

    assert!(host.session(&coordinator.id).unwrap().archived);
    assert_eq!(
        host.pending_worktree_removals().unwrap(),
        std::slice::from_ref(&ticket.id)
    );
    failing.execute_batch("DROP TRIGGER fail_activity").unwrap();
    finish_turn(&db, &mut host, &agent);
    assert!(!Path::new(&ticket.worktree).exists());
}

#[test]
fn a_refused_notice_falls_back_to_the_inbox_and_settles_once() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let (ticket, tester) = reported_in_turn(&mut host, &db, &coordinator);
    host.agent_tool(
        &coordinator.id,
        "accept_ticket",
        json!({"ticket_id":ticket.id}),
    )
    .unwrap();
    fs::write(Path::new(&ticket.worktree).join("summary.md"), "late").unwrap();
    // A full queue refuses the coordinator's notice.
    db.execute_batch(
        "CREATE TRIGGER refuse_notice BEFORE INSERT ON messages WHEN NEW.id LIKE 'worktree-kept:%'
         BEGIN SELECT RAISE(ABORT,'queue full'); END;",
    )
    .unwrap();

    finish_turn(&db, &mut host, &tester);
    host.settle_pending_worktrees();

    assert!(host.pending_worktree_removals().unwrap().is_empty());
    let asked = host.open_attention(&root.project_id).unwrap();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].prompt.contains(&ticket.id), "{}", asked[0].prompt);
    let kept = host
        .activity(&root.project_id, None, 100)
        .unwrap()
        .into_iter()
        .filter(|a| a.kind == "worktree_kept")
        .count();
    assert_eq!(kept, 1);
}

/// A provider process a crashed host left running in its own process group.
struct Orphan(std::process::Child);
impl Orphan {
    fn spawn() -> Self {
        use std::os::unix::process::CommandExt;
        Self(
            Command::new("sleep")
                .arg("30")
                .process_group(0)
                .spawn()
                .unwrap(),
        )
    }
    /// Records it as the provider of a finished run of `agent` with `outcome`, as a stopped
    /// host leaves it. No member is recorded, so no later host can confirm or stop it.
    fn record(&self, db: &rusqlite::Connection, agent: &Session, outcome: &str) {
        db.execute(
            "INSERT INTO provider_runs(id,session_id,messages,started_at,finished_at,outcome,detail)
             VALUES (?1,?1,'[]',1,2,?2,'{}')",
            rusqlite::params![agent.id, outcome],
        )
        .unwrap();
        db.execute(
            "INSERT INTO process_groups(id,session_id,run_id,process_group,provider,seen_at)
             VALUES (?1,?1,?1,?2,1,1)",
            rusqlite::params![agent.id, self.0.id()],
        )
        .unwrap();
    }
}
impl Drop for Orphan {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn an_orphaned_provider_process_defers_removal_until_it_exits() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let tester = passed(&mut host, &ticket);
    let orphan = Orphan::spawn();
    orphan.record(&db, &tester, "interrupted");

    host.agent_tool(
        &coordinator.id,
        "accept_ticket",
        json!({"ticket_id":ticket.id}),
    )
    .unwrap();
    host.settle_pending_worktrees();
    assert!(Path::new(&ticket.worktree).exists());
    assert_eq!(
        host.pending_worktree_removals().unwrap(),
        std::slice::from_ref(&ticket.id)
    );

    drop(orphan);
    host.settle_pending_worktrees();
    assert!(!Path::new(&ticket.worktree).exists());
    assert!(host.pending_worktree_removals().unwrap().is_empty());
}

#[test]
fn archiving_while_only_an_orphan_runs_defers_removal_whatever_its_run_outcome() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let agent = host
        .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
        .unwrap();
    let orphan = Orphan::spawn();
    // Shutdown finished the run as failed, then the host stopped before its process exited.
    orphan.record(&db, &agent, "failed");

    host.set_archived(&coordinator.id, true).unwrap();
    host.settle_pending_worktrees();

    assert!(Path::new(&ticket.worktree).exists());
    drop(orphan);
    host.settle_pending_worktrees();
    assert!(!Path::new(&ticket.worktree).exists());
}

/// A process an agent started with a tool and left running, in a group of its own, recorded
/// against the agent as the host records what its watcher sees.
#[cfg(target_os = "macos")]
struct Started(std::process::Child);
#[cfg(target_os = "macos")]
impl Started {
    fn by(db: &rusqlite::Connection, agent: &Session) -> Self {
        use std::os::unix::process::CommandExt;
        let sleep = Command::new("sleep").arg("30").process_group(0).spawn();
        let started = Self(sleep.unwrap());
        let pid = started.0.id();
        db.execute(
            "INSERT INTO process_groups(id,session_id,run_id,process_group,seen_at) VALUES (?1,?2,'earlier',?1,1)",
            rusqlite::params![pid, agent.id],
        )
        .unwrap();
        db.execute(
            "INSERT INTO process_group_members(group_id,pid,started,command) VALUES (?1,?1,?2,'sleep')",
            rusqlite::params![pid, common::process_started(pid as i32)],
        )
        .unwrap();
        started
    }
    /// Whether the host has stopped it, and the reason the record gives.
    fn stopped(&mut self, db: &rusqlite::Connection) -> (bool, Option<String>) {
        use std::os::unix::process::ExitStatusExt;
        let reason: Option<String> = db
            .query_row(
                "SELECT ended FROM process_groups WHERE id=?1",
                [self.0.id()],
                |r| r.get(0),
            )
            .unwrap();
        // A stop returns once the group is gone, which under load is a moment before the
        // process can be collected. Only a process the record says was stopped is waited for.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut status = self.0.try_wait().unwrap();
        while reason.is_some() && status.is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1));
            status = self.0.try_wait().unwrap();
        }
        (
            status.is_some_and(|s| s.signal() == Some(libc::SIGTERM)),
            reason,
        )
    }
}
#[cfg(target_os = "macos")]
impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(target_os = "macos")]
fn archived() -> (bool, Option<String>) {
    (true, Some("archived".into()))
}

#[cfg(target_os = "macos")]
fn implementer(host: &Host) -> Session {
    let mut sessions = host.sessions().unwrap().into_iter();
    sessions.find(|s| s.role == Role::Implementer).unwrap()
}

#[cfg(target_os = "macos")]
#[test]
fn accepting_a_ticket_stops_what_its_agents_started_and_then_removes_the_worktree() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    passed(&mut host, &ticket);
    let mut left = Started::by(&db, &implementer(&host));

    host.agent_tool(
        &coordinator.id,
        "accept_ticket",
        json!({"ticket_id":ticket.id}),
    )
    .unwrap();

    assert_eq!(left.stopped(&db), archived());
    // Nothing of the agent's ran any more, so the worktree went at once instead of waiting.
    assert!(!Path::new(&ticket.worktree).exists());
    assert!(host.pending_worktree_removals().unwrap().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn closing_a_ticket_stops_what_its_agents_started() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let agent = host
        .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
        .unwrap();
    let mut left = Started::by(&db, &agent);

    host.agent_tool(
        &coordinator.id,
        "close_ticket",
        json!({"ticket_id":ticket.id}),
    )
    .unwrap();

    assert_eq!(left.stopped(&db), archived());
    assert!(!Path::new(&ticket.worktree).exists());
}

#[cfg(target_os = "macos")]
#[test]
fn archive_agent_stops_what_the_agent_started() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let reviewer = host
        .assign_ticket(&ticket.id, Role::Reviewer, Provider::Claude, "Read", None)
        .unwrap();
    let mut left = Started::by(&db, &reviewer);

    host.agent_tool(
        &coordinator.id,
        "archive_agent",
        json!({"session_id":reviewer.id}),
    )
    .unwrap();

    assert_eq!(left.stopped(&db), archived());
    assert!(
        Path::new(&ticket.worktree).exists(),
        "the ticket is still open"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_verifier_retired_by_its_cycle_has_what_it_started_stopped() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let verifier = verifying(&mut host, &ticket);
    let mut left = Started::by(&db, &verifier);

    // The cycle passes with its one verifier, which verification then archives.
    pass(&mut host, &verifier);

    assert!(host.session(&verifier.id).unwrap().archived);
    assert_eq!(left.stopped(&db), archived());
}

/// A verifier that passed the first review, was restored by the human and has left a process
/// running since, with the arguments for a next review that chooses another model for it. A
/// fresh session takes that choice and the restored one is archived in its place.
#[cfg(target_os = "macos")]
fn to_be_replaced(
    host: &mut Host,
    db: &rusqlite::Connection,
    ticket: &Ticket,
) -> (Session, Started, serde_json::Value) {
    let verifier = passed(host, ticket);
    host.set_archived(&verifier.id, false).unwrap();
    let left = Started::by(db, &verifier);
    host.agent_tool(
        &implementer(host).id,
        "report",
        json!({"message_id":"ready again","kind":"ready_for_testing","body":"Committed"}),
    )
    .unwrap();
    // The verifier's row now names another effort, so the next review starts a fresh one.
    let focus = host.settings().verification.verifiers[0].focus.clone();
    let mut selection = host.model_selection().unwrap();
    let row = selection.row_mut(&Job::Verifier { focus }).unwrap();
    row.main.first.effort = match row.main.first.effort.as_str() {
        "low" => "high".into(),
        _ => "low".into(),
    };
    host.set_model_selection(&selection).unwrap();
    let review = json!({"ticket_id": ticket.id, "level": "Full"});
    (verifier, left, review)
}

#[cfg(target_os = "macos")]
#[test]
fn a_verifier_replaced_at_another_model_has_what_it_started_stopped() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let (verifier, mut left, review) = to_be_replaced(&mut host, &db, &ticket);

    host.agent_tool(&coordinator.id, "verify_ticket", review)
        .unwrap();

    assert!(host.session(&verifier.id).unwrap().archived);
    assert_eq!(left.stopped(&db), archived());
}

#[cfg(target_os = "macos")]
#[test]
fn a_review_that_fails_after_replacing_a_verifier_leaves_what_it_started_running() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let (verifier, mut left, review) = to_be_replaced(&mut host, &db, &ticket);
    // A step after the replacement fails: the round's messages cannot be stored.
    db.execute_batch(
        "CREATE TRIGGER no_round BEFORE INSERT ON messages WHEN NEW.id LIKE 'verify:%'
         BEGIN SELECT RAISE(ABORT, 'no round'); END",
    )
    .unwrap();

    host.agent_tool(&coordinator.id, "verify_ticket", review.clone())
        .unwrap_err();

    // The review never happened, so neither did the replacement or its stop.
    assert!(!host.session(&verifier.id).unwrap().archived);
    assert_eq!(left.stopped(&db), (false, None));
    let messages = host.messages(&verifier.id, None, 100).unwrap();
    assert!(
        !messages
            .iter()
            .any(|m| m.id.starts_with(PROCESS_NOTICE_PREFIX)),
        "no notice of a stop"
    );

    db.execute_batch("DROP TRIGGER no_round").unwrap();
    host.agent_tool(&coordinator.id, "verify_ticket", review)
        .unwrap();
    assert!(host.session(&verifier.id).unwrap().archived);
    assert_eq!(left.stopped(&db), archived());
}

#[cfg(target_os = "macos")]
#[test]
fn archiving_a_project_stops_what_every_agent_in_it_started() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let agent = host
        .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
        .unwrap();
    let mut by_agent = Started::by(&db, &agent);
    let mut by_coordinator = Started::by(&db, &coordinator);

    host.set_archived(&coordinator.id, true).unwrap();

    assert_eq!(by_agent.stopped(&db), archived());
    assert_eq!(by_coordinator.stopped(&db), archived());
    assert!(!Path::new(&ticket.worktree).exists());
}

#[cfg(target_os = "macos")]
#[test]
fn a_refused_archive_stops_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (_root, coordinator) = team(&mut host, directory.path());
    let db = store(directory.path());
    let ticket = worked_ticket(&mut host, &coordinator, "Toolbar");
    let agent = host
        .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
        .unwrap();
    let mut left = Started::by(&db, &agent);
    fs::write(Path::new(&ticket.worktree).join("draft.css"), "unsaved").unwrap();

    host.close_ticket(&ticket.id).unwrap_err();
    host.set_archived(&coordinator.id, true).unwrap_err();

    assert_eq!(left.stopped(&db), (false, None));
}

#[test]
fn the_snapshot_leaves_finished_work_to_the_archive_whose_stamp_moves_only_with_it() {
    // An open ticket's archived agent, such as an earlier cycle's verifier, stays live.
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let open = worked_ticket(&mut host, &coordinator, "Toolbar");
    let finished = worked_ticket(&mut host, &coordinator, "Review");
    let worker = host
        .assign_ticket(
            &finished.id,
            Role::Implementer,
            Provider::Claude,
            "Do",
            None,
        )
        .unwrap();
    let retired = host
        .assign_ticket(&open.id, Role::Reviewer, Provider::Claude, "Review", None)
        .unwrap();
    host.set_archived(&retired.id, true).unwrap();
    let stamp = host.snapshot().unwrap().archive_stamp;
    host.rename_project(&root.project_id, "Theme refresh")
        .unwrap();
    assert_eq!(
        host.snapshot().unwrap().archive_stamp,
        stamp,
        "live work only"
    );

    host.close_ticket(&finished.id).unwrap();

    let snapshot = host.snapshot().unwrap();
    assert_ne!(snapshot.archive_stamp, stamp);
    let ids = |sessions: &[Session]| sessions.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    assert_eq!(
        ids(&snapshot.sessions),
        [root.id.clone(), retired.id.clone()]
    );
    assert!(snapshot.runtimes.iter().any(|r| r.session_id == retired.id));
    assert_eq!(snapshot.archived_sessions, 2);
    assert_eq!(snapshot.tickets_owned[&coordinator.id], 2);
    assert_eq!(snapshot.tickets.len(), 1);
    assert_eq!(snapshot.tickets[0].id, open.id);
    assert!(snapshot.runtimes.iter().all(|r| r.session_id != worker.id));
    let archive = host.archive().unwrap();
    assert_eq!(archive.stamp, snapshot.archive_stamp);
    assert_eq!(ids(&archive.sessions), std::slice::from_ref(&worker.id));
    assert_eq!(archive.tickets.len(), 1);
    assert_eq!(archive.tickets[0].state, TicketState::Closed);
    assert_eq!(archive.runtimes.len(), 1);
    assert_eq!(archive.runtimes[0].session_id, worker.id);
    assert_eq!(archive.session_order, [root.id, worker.id, retired.id]);
    assert_eq!(archive.ticket_order, [open.id, finished.id]);
}

#[test]
fn unsaved_work_in_a_parent_and_its_child_keeps_both_open_until_the_human_discards_it() {
    let directory = tempfile::tempdir().unwrap();
    let mut host = Host::open_set_up(directory.path().join("home")).unwrap();
    let (root, coordinator) = team(&mut host, directory.path());
    let own = worked_ticket(&mut host, &coordinator, "Parent work");
    fs::write(Path::new(&own.worktree).join("style.css"), "edited").unwrap();
    let child = host.create_project("Dark palette").unwrap();
    host.set_project_parent(&child.id, Some(&root.project_id))
        .unwrap();
    let web = host.repositories().unwrap().remove(0);
    host.set_added_repositories(&child.id, vec![web.id])
        .unwrap();
    let child_coordinator = (host.sessions().unwrap().into_iter())
        .find(|s| s.project_id == child.id)
        .unwrap();
    let modified = worked_ticket(&mut host, &child_coordinator, "Child work");
    fs::write(Path::new(&modified.worktree).join("style.css"), "edited").unwrap();

    let refused = format!("{:#}", host.set_archived(&root.id, true).unwrap_err());
    assert!(refused.contains("ticket \"Parent work\""), "{refused}");
    assert!(
        refused.contains("child project \"Dark palette\": ticket \"Child work\""),
        "{refused}"
    );
    // The human is asked about every ticket a discard would touch, each child's named.
    let work = |ticket: &Ticket, child_project: Option<&str>| UncommittedWork {
        ticket_id: ticket.id.clone(),
        title: ticket.title.clone(),
        repository: "web".into(),
        changed_files: 1,
        child_project: child_project.map(Into::into),
    };
    assert_eq!(
        host.archive_session(&root.id, false).unwrap(),
        ArchiveOutcome::UncommittedWork {
            tickets: vec![work(&own, None), work(&modified, Some("Dark palette"))]
        }
    );
    assert!(host.sessions().unwrap().iter().all(|s| !s.archived));
    for ticket in [&own, &modified] {
        assert!(Path::new(&ticket.worktree).exists());
    }

    let ArchiveOutcome::Archived { discarded, .. } = host.archive_session(&root.id, true).unwrap()
    else {
        panic!("not archived");
    };
    assert_eq!(discarded.len(), 2);
    assert!(host.sessions().unwrap().iter().all(|s| s.archived));
    for ticket in [&own, &modified] {
        assert!(!Path::new(&ticket.worktree).exists());
        assert!(branch_exists(directory.path(), ticket));
    }
}
