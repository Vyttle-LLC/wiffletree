//! Councils through the host's tools: convening on a ticket, read-only members on the Council
//! row, the fixed reply format, combining, the result kept on the ticket and the coordinator's
//! one message. A council's result never gates a ticket.
mod common;
use common::git;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use workspace_core::council::{CouncilResult, CouncilSkill, CouncilState, MemberState, Verdict};
use workspace_core::skills::installed::{InstalledSkill, InstalledSkills};
use workspace_core::*;
use workspace_host::Host;

const UX: &str = "---
name: UX council
use_it: when the change is something a person sees
members:
  - provider: claude
    duty: Runs the app and judges from screenshots.
  - provider: claude
    duty: Reads the copy and layout code.
  - provider: codex
    duty: Same as the first, on Codex.
mode: independent
if_spent: wait
---
Judge only what the rubric asks.
";

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}
/// Records `provider`'s weekly window at `used` percent, resetting in a day.
fn spend(host: &Host, provider: Provider, used: f64) {
    let at = now();
    host.record_quota(QuotaReading {
        provider,
        account: None,
        observed_at: at,
        source: "test".into(),
        windows: vec![QuotaWindow {
            key: "seven_day".into(),
            label: "Weekly".into(),
            used_percent: Some(used),
            observed_at: at,
            duration_mins: Some(10080),
            resets_at: Some(at + 86_400_000),
            status: None,
        }],
        error: None,
    })
    .unwrap();
}
fn take_input(host: &mut Host, session: &str) {
    for message in host.messages(session, None, 100).unwrap() {
        if message.receipt == Receipt::Queued {
            host.advance_receipt(&message.id, Receipt::Delivered)
                .unwrap();
        }
    }
}

struct Fixture {
    directory: tempfile::TempDir,
    host: Host,
    coordinator: Session,
    implementer: Session,
    ticket: Ticket,
    /// The repository's base commit, which is not the ticket's.
    base: String,
    /// The ticket's first commit, the best so far, and its second, the candidate.
    best: String,
    head: String,
}
impl Fixture {
    /// A ticket whose Claude implementer committed two changes over the base, which ignores
    /// `target/`.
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
        let project = host.create_project("Calls").unwrap();
        let coordinator = host.sessions().unwrap().remove(0);
        let repository = host
            .attach_repository(&project.id, repository.to_str().unwrap(), "main")
            .unwrap();
        let ticket = host
            .create_ticket(&coordinator.id, &repository.id, "Skills page", "Build it")
            .unwrap();
        let implementer = host
            .assign_ticket(
                &ticket.id,
                Role::Implementer,
                Provider::Claude,
                "Build",
                None,
            )
            .unwrap();
        let worktree = PathBuf::from(&ticket.worktree);
        let commit = |file: &str| {
            std::fs::write(worktree.join(file), file).unwrap();
            git(&worktree, &["add", file]);
            git(&worktree, &["commit", "-q", "-m", file]);
            git(&worktree, &["rev-parse", "HEAD"])
        };
        let best = commit("page.txt");
        let head = commit("chips.txt");
        Self {
            directory,
            host,
            coordinator,
            implementer,
            ticket,
            base,
            best,
            head,
        }
    }
    fn save_council(&mut self, text: &str) -> CouncilSkill {
        let saved = self.host.execute(Command::SaveCouncil {
            slug: None,
            text: text.into(),
        });
        serde_json::from_value(saved.unwrap()).unwrap()
    }
    fn args(&self, council: &str, mode: &str, commits: &[&str], rubric: &[&str]) -> Value {
        json!({"ticket_id":self.ticket.id,"council":council,"mode":mode,
            "subject":{"commits":commits},"rubric":rubric})
    }
    fn convene_with(&mut self, args: Value) -> anyhow::Result<Value> {
        let coordinator = self.coordinator.id.clone();
        self.host.agent_tool(&coordinator, "convene_council", args)
    }
    /// Convenes `council` to compare the head with the best so far on three criteria.
    fn compare(&mut self, council: &str) -> anyhow::Result<Value> {
        let (best, head) = (self.best.clone(), self.head.clone());
        let args = self.args(
            council,
            "compare",
            &[&best, &head],
            &["R one", "R two", "R three"],
        );
        self.convene_with(args)
    }
    fn council(&self) -> CouncilResult {
        self.host
            .ticket(&self.ticket.id)
            .unwrap()
            .councils
            .pop()
            .unwrap()
    }
    fn member(&self, index: usize) -> Session {
        let id = self.council().members[index].session_id.clone().unwrap();
        self.host.session(&id).unwrap()
    }
    fn reply(&mut self, index: usize, reply: Value) -> anyhow::Result<Value> {
        let member = self.member(index);
        take_input(&mut self.host, &member.id);
        self.host.agent_tool(&member.id, "reply_to_council", reply)
    }
    /// Member `member`'s own worktree of subject commit `at`.
    fn worktree(&self, member: usize, at: usize) -> PathBuf {
        PathBuf::from(&self.council().members[member].worktrees[at])
    }
    /// Messages to the coordinator that would wake it: queued and from Wiffletree.
    fn coordinator_wakes(&self) -> Vec<Message> {
        (self
            .host
            .messages(&self.coordinator.id, None, 100)
            .unwrap()
            .into_iter())
        .filter(|m| m.receipt == Receipt::Queued && m.sender.is_none())
        .collect()
    }
}

/// A compare reply giving `verdicts` for R1 to R3 and `overall`.
fn compare(verdicts: [&str; 3], overall: &str, next: &str) -> Value {
    let criteria: Vec<Value> = (verdicts.iter().enumerate())
        .map(|(at, v)| json!({"id":format!("R{}", at + 1),"verdict":v,"why":format!("{v} on R{}", at + 1)}))
        .collect();
    json!({"criteria":criteria,"overall":overall,"next":next})
}

#[test]
fn a_council_starts_each_member_read_only_on_the_council_rows_choice_for_its_provider() {
    let mut f = Fixture::new();
    f.save_council(UX);
    let convened = f.compare("UX council").unwrap();
    assert_eq!(convened["convened"], true);
    let council = f.council();
    assert_eq!(council.state, CouncilState::Running);
    let profiles: Vec<String> = (council.members.iter())
        .map(|m| m.profile.as_ref().unwrap().short())
        .collect();
    assert_eq!(
        profiles,
        ["Opus · high", "Opus · high", "Sol · latest · high"]
    );
    assert_eq!(f.member(2).provider, Provider::Codex);
    assert_eq!(f.member(0).role, Role::CouncilMember);
    // Each member has its own detached worktree of each subject commit, outside the ticket's,
    // and works in its own folder.
    for member in 0..3 {
        for (at, commit) in [&f.best, &f.head].into_iter().enumerate() {
            let worktree = f.worktree(member, at);
            assert_eq!(&git(&worktree, &["rev-parse", "HEAD"]), commit);
            assert_ne!(worktree, PathBuf::from(&f.ticket.worktree));
        }
        let runtime = f.host.session_runtime(&f.member(member).id).unwrap();
        let workdir = PathBuf::from(runtime.workdir.unwrap());
        assert_eq!(f.worktree(member, 0).parent().unwrap(), workdir);
    }
    assert_ne!(f.worktree(0, 1), f.worktree(1, 1));
    let runtime = f.host.session_runtime(&f.member(0).id).unwrap();
    assert_eq!(runtime.selection.unwrap().chosen_by, Chooser::Wiffletree);
    // Its only tool is reply_to_council.
    let tools = workspace_host::mcp::tools_for(Some(Role::CouncilMember));
    let names: Vec<&str> = (tools.as_array().unwrap().iter())
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["reply_to_council"]);
    let worker_tools = workspace_host::mcp::tools_for(Some(Role::Implementer)).to_string();
    assert!(!worker_tools.contains("convene_council"));
    assert!(!worker_tools.contains("reply_to_council"));
}

#[test]
fn a_member_gets_the_contract_its_core_and_its_council_with_no_role_skill_method_or_additions() {
    let mut f = Fixture::new();
    let space = f.host.projects().unwrap()[0].space.clone();
    let mut record = f.host.space(&space).unwrap().space;
    record.additions = "Always say SPACE-ADDITION.".into();
    f.host.update_space(record).unwrap();
    f.host
        .execute(Command::SaveCouncilRules {
            slug: "code-council".into(),
            rules: "Prefer fewer files.".into(),
        })
        .unwrap();
    f.compare("Code council").unwrap();
    let text = f.host.session_instructions(&f.member(1)).unwrap();
    assert!(text.contains("# Council member core — v1"), "{text}");
    assert!(text.contains("# Code council — v1"));
    assert!(text.contains("## Your own rules for Code council\n"));
    assert!(text.contains("Prefer fewer files."));
    assert!(text.contains("Your duty: Does the same on Codex, for a second view."));
    assert!(text.contains("- R2: R two"));
    assert!(text.contains(&format!("- B (the candidate): commit {}", f.head)));
    for absent in [
        "# Implementing",
        "# Reviewing",
        "# Coordinating",
        "SPACE-ADDITION",
    ] {
        assert!(!text.contains(absent), "{absent} in {text}");
    }
    // The implementer still gets its Space's additions.
    let implementer = f.host.session_instructions(&f.implementer).unwrap();
    assert!(implementer.contains("SPACE-ADDITION"));
}

#[test]
fn second_opinion_on_a_claude_implementers_work_starts_on_codex() {
    let mut f = Fixture::new();
    f.compare("Second opinion").unwrap();
    let council = f.council();
    assert_eq!(council.members.len(), 1);
    assert_eq!(council.members[0].provider, Some(Provider::Codex));
    assert_eq!(f.member(0).provider, Provider::Codex);
}

#[test]
fn each_refusal_starts_nothing() {
    let mut f = Fixture::new();
    let (base, head) = (f.best.clone(), f.head.clone());
    // A commit past the base that the ticket's branch does not reach.
    let worktree = PathBuf::from(&f.ticket.worktree);
    let stray = git(
        &worktree,
        &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "Stray"],
    );
    let sessions = f.host.sessions().unwrap().len();
    let refused = |f: &mut Fixture, args: Value| format!("{:#}", f.convene_with(args).unwrap_err());
    let three = ["R one", "R two", "R three"];
    let cases = [
        (
            f.args("Code council", "compare", &[&f.base, &head], &three),
            "is not past the ticket's base",
        ),
        (
            f.args("Code council", "compare", &[&base, &stray], &three),
            "is not on the ticket's branch",
        ),
        (
            f.args("Nobody", "compare", &[&base, &head], &three),
            "There is no council named Nobody",
        ),
        (
            f.args("Code council", "compare", &[&base, "0123456"], &three),
            "no commit 0123456",
        ),
        (
            f.args("Code council", "compare", &[&base, " --all"], &three),
            "A subject commit cannot begin with a dash",
        ),
        (
            f.args("Code council", "compare", &[&base, &head, &base], &three),
            "compare takes two commits",
        ),
        (
            f.args("Code council", "rank", &[&base, &base], &three),
            "names",
        ),
        (
            f.args("Code council", "compare", &[&base, &head], &[]),
            "at least one criterion",
        ),
        (
            f.args("Code council", "compare", &[&base, &head], &["c"; 9]),
            "at most 8 criteria",
        ),
        (
            f.args("Code council", "compare", &[&base, &head], &["ok", " "]),
            "Criterion 2 is empty",
        ),
    ];
    for (args, said) in cases {
        let refusal = refused(&mut f, args);
        assert!(refusal.contains(said), "{said}: {refusal}");
    }
    // A worker cannot convene.
    let implementer = f.implementer.id.clone();
    let args = f.args("Code council", "compare", &[&base, &head], &three);
    let refusal = f
        .host
        .agent_tool(&implementer, "convene_council", args)
        .unwrap_err();
    assert!(format!("{refusal:#}").contains("Only the ticket's coordinator"));
    // Nor reply for a member.
    let reply = compare(["better"; 3], "better", "x");
    assert!(
        f.host
            .agent_tool(&implementer, "reply_to_council", reply)
            .is_err()
    );
    assert_eq!(f.host.sessions().unwrap().len(), sessions);
    assert!(f.host.ticket(&f.ticket.id).unwrap().councils.is_empty());

    // One council at a time.
    f.compare("Code council").unwrap();
    let second = f.args("Second opinion", "compare", &[&base, &head], &three);
    assert!(refused(&mut f, second).contains("one council runs on a ticket at a time"));
}

#[test]
fn no_council_row_or_no_choice_on_a_members_provider_refuses() {
    let mut f = Fixture::new();
    let mut selection = f.host.model_selection().unwrap();
    selection.row_mut(&Job::Council).unwrap().main.then = Then::Wait;
    f.host.set_model_selection(&selection).unwrap();
    let refusal = format!("{:#}", f.compare("Code council").unwrap_err());
    assert!(
        refusal.contains("The Council row has no Codex choice for Code council's Codex member. Choose one on the Models page."),
        "{refusal}"
    );
    selection.set_council_row(None);
    f.host.set_model_selection(&selection).unwrap();
    let refusal = format!("{:#}", f.compare("Code council").unwrap_err());
    assert!(refusal.contains("There is no Council row"), "{refusal}");
    assert!(f.host.ticket(&f.ticket.id).unwrap().councils.is_empty());
}

#[test]
fn every_member_on_a_provider_not_signed_in_refuses() {
    let mut f = Fixture::new();
    let codex_only = "---\nname: Codex pair\nuse_it: twice on Codex\nmembers:\n  - provider: codex\n    duty: One.\n  - provider: codex\n    duty: Two.\n---\nJudge.\n";
    f.save_council(codex_only);
    let signed_out = ProviderStatus {
        installed: true,
        signed_in: false,
        plan: None,
    };
    f.host.record_detection(Provider::Codex, &signed_out);
    let refusal = format!("{:#}", f.compare("Codex pair").unwrap_err());
    assert!(
        refusal.contains("No member of Codex pair can start")
            && refusal.contains("Codex is not signed in on this Mac"),
        "{refusal}"
    );
    // With one member still able to start, the other is left out with its reason.
    f.compare("Code council").unwrap();
    let council = f.council();
    assert_eq!(council.members[1].state, MemberState::Skipped);
    assert_eq!(
        council.members[1].reason.as_deref(),
        Some("Codex is not signed in on this Mac")
    );
    assert_eq!(council.members[0].state, MemberState::Working);
}

#[test]
fn a_member_naming_a_skill_its_provider_lacks_is_warned_on_save_and_refused_on_convening() {
    let mut f = Fixture::new();
    f.host.record_installed_skills(InstalledSkills {
        skills: vec![InstalledSkill {
            name: "reviso:style".into(),
            description: String::new(),
            providers: vec![Provider::Claude],
            uses: vec![],
        }],
        read_at: Some(1),
        unreadable: vec![],
    });
    let text = UX.replace(
        "Same as the first, on Codex.",
        "Runs reviso:style on Codex.",
    );
    let saved = f.save_council(&text);
    assert_eq!(saved.warnings.len(), 1, "{:?}", saved.warnings);
    assert!(saved.warnings[0].starts_with("Member 3: Codex does not have `reviso:style`"));
    let refusal = format!("{:#}", f.compare("UX council").unwrap_err());
    assert!(
        refusal.contains("Codex does not have `reviso:style` on this Mac"),
        "{refusal}"
    );
    // The Installed list marks the skill as used on Codex.
    let installed = f.host.snapshot().unwrap().installed_skills;
    let style = &installed.skills[0];
    assert!(style.missing_on().any(|p| p == Provider::Codex));
}

#[test]
fn two_of_three_better_wins_keeps_the_dissent_and_wakes_the_coordinator_once() {
    let mut f = Fixture::new();
    f.save_council(UX);
    f.compare("UX council").unwrap();
    assert!(f.coordinator_wakes().is_empty());
    f.reply(
        0,
        compare(["better", "better", "better"], "better", "Fix dark chips"),
    )
    .unwrap();
    f.reply(
        1,
        compare(["better", "same", "better"], "better", "Fix dark chips"),
    )
    .unwrap();
    assert!(
        f.coordinator_wakes().is_empty(),
        "no message before the last reply"
    );
    let mut codex = compare(["better", "worse", "better"], "worse", "Shorter copy");
    codex["criteria"][1]["why"] = json!("chips now unreadable in dark theme");
    f.reply(2, codex).unwrap();
    let council = f.council();
    assert_eq!(council.state, CouncilState::Done);
    let combined = council.combined.unwrap();
    assert_eq!(combined.overall, Some(Verdict::Better));
    assert_eq!(combined.criteria[1].verdict, Some(Verdict::Same));
    assert!(combined.dissent.iter().any(|d| d.member == "Codex"
        && d.criterion.as_deref() == Some("R2")
        && d.why.as_deref() == Some("chips now unreadable in dark theme")));
    let wakes = f.coordinator_wakes();
    assert_eq!(wakes.len(), 1);
    let body = &wakes[0].body;
    assert!(
        body.contains("is better overall (2 of 3 members)"),
        "{body}"
    );
    assert!(body.contains("Dissent: Codex on R2, worse: “chips now unreadable in dark theme”"));
    assert!(body.contains("Next: “Fix dark chips” (2 of 3 members)"));
    // The worktrees are gone and the members archived.
    let folder = Path::new(&council.members[0].worktrees[0])
        .ancestors()
        .nth(2);
    assert!(
        council
            .members
            .iter()
            .all(|m| !Path::new(&m.worktrees[0]).exists())
    );
    assert!(!folder.unwrap().exists());
    assert!(council.members.iter().all(|m| {
        f.host
            .session(m.session_id.as_ref().unwrap())
            .unwrap()
            .archived
    }));
}

#[test]
fn a_reply_missing_a_criterion_is_refused_naming_it_and_the_member_answers_again() {
    let mut f = Fixture::new();
    f.compare("Second opinion").unwrap();
    let mut short = compare(["better"; 3], "better", "x");
    short["criteria"].as_array_mut().unwrap().pop();
    let refusal = format!("{:#}", f.reply(0, short).unwrap_err());
    assert!(refusal.contains("The reply misses R3"), "{refusal}");
    assert_eq!(f.council().state, CouncilState::Running);
    f.reply(0, compare(["better"; 3], "better", "x")).unwrap();
    assert_eq!(f.council().state, CouncilState::Done);
}

#[test]
fn a_member_that_commits_is_discarded_and_ignored_build_output_is_kept() {
    let mut f = Fixture::new();
    f.save_council(UX);
    f.compare("UX council").unwrap();
    // The first member builds the app: only ignored output.
    let built = f.worktree(0, 1);
    std::fs::create_dir_all(built.join("target")).unwrap();
    std::fs::write(built.join("target/app"), "built").unwrap();
    // The second commits in its own worktree of the candidate before the others reply.
    let hacked = f.worktree(1, 1);
    std::fs::write(hacked.join("hack.txt"), "hack").unwrap();
    git(&hacked, &["add", "hack.txt"]);
    git(&hacked, &["commit", "-q", "-m", "Hack"]);
    f.reply(0, compare(["better"; 3], "better", "a")).unwrap();
    let answer = f.reply(1, compare(["worse"; 3], "worse", "b")).unwrap();
    assert_eq!(answer["discarded"], "worktree changed during the council");
    // The third's worktrees were never touched, so its reply counts.
    assert_eq!(git(&f.worktree(2, 1), &["rev-parse", "HEAD"]), f.head);
    f.reply(2, compare(["better"; 3], "better", "c")).unwrap();
    let council = f.council();
    let states: Vec<MemberState> = council.members.iter().map(|m| m.state).collect();
    assert_eq!(
        states,
        [
            MemberState::Replied,
            MemberState::Discarded,
            MemberState::Replied
        ]
    );
    assert_eq!(
        council.members[1].reason.as_deref(),
        Some("worktree changed during the council")
    );
    let combined = council.combined.unwrap();
    assert_eq!(
        (combined.overall, combined.replies),
        (Some(Verdict::Better), 2)
    );
}

#[test]
fn a_member_with_no_reply_is_told_once_then_left_out() {
    let mut f = Fixture::new();
    f.compare("Code council").unwrap();
    let claude = f.member(0);
    take_input(&mut f.host, &claude.id);
    f.host.council_turn_ended(&claude).unwrap();
    let reminders: Vec<Message> = (f.host.messages(&claude.id, None, 100).unwrap().into_iter())
        .filter(|m| m.receipt == Receipt::Queued)
        .collect();
    assert_eq!(reminders.len(), 1);
    assert!(
        reminders[0]
            .body
            .contains("without an accepted reply_to_council")
    );
    take_input(&mut f.host, &claude.id);
    f.host.council_turn_ended(&claude).unwrap();
    assert_eq!(f.council().members[0].state, MemberState::NoReply);
    f.reply(1, compare(["same"; 3], "same", "x")).unwrap();
    let council = f.council();
    assert_eq!(council.state, CouncilState::Done);
    assert!(
        f.coordinator_wakes()[0]
            .body
            .contains("Claude no reply: ended two turns without a valid reply")
    );
}

#[test]
fn a_council_with_no_reply_ends_without_a_result_saying_why() {
    let mut f = Fixture::new();
    f.compare("Second opinion").unwrap();
    let member = f.member(0);
    for _ in 0..2 {
        take_input(&mut f.host, &member.id);
        f.host.council_turn_ended(&member).unwrap();
    }
    let council = f.council();
    assert_eq!(council.state, CouncilState::NoResult);
    assert!(
        f.coordinator_wakes()[0]
            .body
            .contains("ended with no result: no member gave a reply to combine")
    );
}

#[test]
fn in_rounds_each_member_sees_the_others_first_replies_and_the_second_ones_combine() {
    let mut f = Fixture::new();
    f.save_council(&UX.replace("mode: independent", "mode: rounds"));
    f.compare("UX council").unwrap();
    for (at, next) in ["one", "two", "three"].into_iter().enumerate() {
        f.reply(at, compare(["worse"; 3], "worse", next)).unwrap();
        if at == 0 {
            // A first reply is not given twice before the second pass.
            let again = f
                .reply(0, compare(["worse"; 3], "worse", next))
                .unwrap_err();
            assert_eq!(again.to_string(), "Your reply is already recorded");
        }
    }
    let council = f.council();
    assert_eq!((council.state, council.pass), (CouncilState::Running, 2));
    let second: Vec<Message> = (f
        .host
        .messages(&f.member(0).id, None, 100)
        .unwrap()
        .into_iter())
    .filter(|m| m.receipt == Receipt::Queued)
    .collect();
    assert_eq!(second.len(), 1);
    assert!(second[0].body.contains("Claude 2: ") && second[0].body.contains("next: two"));
    assert!(second[0].body.contains("Codex: ") && !second[0].body.contains("Claude 1: "));
    for at in 0..3 {
        f.reply(at, compare(["better"; 3], "better", "after"))
            .unwrap();
    }
    let council = f.council();
    assert_eq!(council.state, CouncilState::Done);
    assert_eq!(council.combined.unwrap().overall, Some(Verdict::Better));
}

#[test]
fn a_spent_provider_waits_or_is_skipped_as_the_council_says() {
    let mut f = Fixture::new();
    spend(&f.host, Provider::Claude, 96.);
    f.compare("Code council").unwrap();
    let council = f.council();
    assert_eq!(council.members[0].state, MemberState::Waiting);
    let runtime = f.host.session_runtime(&f.member(0).id).unwrap();
    assert!(runtime.waiting);
    assert_eq!(runtime.profile.unwrap().provider, Provider::Claude);
    assert_eq!(council.members[1].state, MemberState::Working);
    f.reply(0, compare(["same"; 3], "same", "x")).unwrap();
    f.reply(1, compare(["same"; 3], "same", "x")).unwrap();

    f.save_council(
        &UX.replace("if_spent: wait", "if_spent: skip")
            .replace("UX council", "Skipper"),
    );
    f.compare("Skipper").unwrap();
    let council = f.council();
    let states: Vec<MemberState> = council.members.iter().map(|m| m.state).collect();
    assert_eq!(
        states,
        [
            MemberState::Skipped,
            MemberState::Skipped,
            MemberState::Working
        ]
    );
    assert!(
        council.members[0]
            .reason
            .as_deref()
            .unwrap()
            .starts_with("Claude's weekly limit is at 96%")
    );
    f.reply(2, compare(["better"; 3], "better", "x")).unwrap();
    let body = f.coordinator_wakes().pop().unwrap().body;
    assert!(
        body.contains("Claude 1 skipped: Claude's weekly limit"),
        "{body}"
    );
}

#[test]
fn a_restart_keeps_the_replies_and_the_others_finish() {
    let mut f = Fixture::new();
    f.save_council(UX);
    f.compare("UX council").unwrap();
    f.reply(0, compare(["better"; 3], "better", "a")).unwrap();
    let working = f.member(1);
    take_input(&mut f.host, &working.id);
    f.host.set_status(&working.id, Status::Working).unwrap();
    let home = f.host.home.clone();
    drop(std::mem::replace(
        &mut f.host,
        Host::open_set_up(f.directory.path().join("spare")).unwrap(),
    ));
    f.host = Host::open_set_up(home).unwrap();
    // The interrupted member's input is queued again, not held for the coordinator.
    let restarted = f.host.session(&working.id).unwrap();
    assert_eq!(restarted.status, Status::Ready);
    assert!(
        (f.host.messages(&working.id, None, 100).unwrap().iter())
            .any(|m| m.receipt == Receipt::Queued)
    );
    assert_eq!(f.council().members[0].state, MemberState::Replied);
    f.reply(1, compare(["better"; 3], "better", "b")).unwrap();
    f.reply(2, compare(["worse"; 3], "worse", "c")).unwrap();
    assert_eq!(f.council().state, CouncilState::Done);
    assert_eq!(f.coordinator_wakes().len(), 1);
}

#[test]
fn a_council_result_never_accepts_or_blocks_a_ticket() {
    let mut f = Fixture::new();
    f.compare("Second opinion").unwrap();
    f.reply(0, compare(["better"; 3], "better", "x")).unwrap();
    // Judged better, but no cycle passed: acceptance is refused as for any ticket.
    let refusal = format!(
        "{:#}",
        f.host.accept_ticket(&f.ticket.id, None).unwrap_err()
    );
    assert!(
        refusal.contains("Start verification with verify_ticket"),
        "{refusal}"
    );
    let refusal = f.host.agent_tool(
        &f.coordinator.id,
        "publish_ticket",
        json!({"ticket_id": f.ticket.id, "title": "t", "body": "b"}),
    );
    assert!(refusal.is_err());
    // A passed cycle at HEAD accepts, whatever a later council judged.
    common::one_tester(&mut f.host);
    let implementer = f.implementer.id.clone();
    take_input(&mut f.host, &implementer);
    f.host
        .agent_tool(
            &implementer,
            "report",
            json!({"message_id":"r","kind":"ready_for_testing","body":"ready"}),
        )
        .unwrap();
    let ticket = f.host.verify_ticket(&f.ticket.id, "Full", false).unwrap();
    let tester = ticket.verification.unwrap().rounds[0].verifiers[0]
        .session_id
        .clone();
    take_input(&mut f.host, &tester);
    f.host
        .agent_tool(
            &tester,
            "report",
            json!({"message_id":"p","kind":"passed","body":"passed"}),
        )
        .unwrap();
    let (base, head) = (f.best.clone(), f.head.clone());
    f.convene_with(f.args("Second opinion", "compare", &[&base, &head], &["Worse?"]))
        .unwrap();
    f.reply(0, json!({"criteria":[{"id":"R1","verdict":"worse","why":"worse"}],"overall":"worse","next":"x"}))
        .unwrap();
    assert_eq!(f.council().combined.unwrap().overall, Some(Verdict::Worse));
    let accepted = f.host.accept_ticket(&f.ticket.id, None).unwrap();
    assert_eq!(accepted.state, TicketState::Accepted);
    // No council is convened on an accepted ticket.
    let refusal = format!("{:#}", f.compare("Second opinion").unwrap_err());
    assert!(
        refusal.contains("is accepted; a council is convened only on an open ticket"),
        "{refusal}"
    );
}

#[test]
fn the_coordinators_context_lists_the_councils_and_the_tickets_councils() {
    let mut f = Fixture::new();
    f.save_council(UX);
    let context = f.host.agent_context(&f.coordinator.id).unwrap();
    let names: Vec<&str> = (context["councils"].as_array().unwrap().iter())
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Code council", "Second opinion", "UX council"]);
    assert_eq!(
        context["councils"][2]["use_it"],
        "when the change is something a person sees"
    );
    assert_eq!(
        context["councils"][2]["members"],
        json!(["claude", "claude", "codex"])
    );
    f.compare("Code council").unwrap();
    let record = f
        .host
        .agent_tool(
            &f.coordinator.id,
            "workspace_context",
            json!({"ticket_id": f.ticket.id}),
        )
        .unwrap();
    assert_eq!(record["councils"][0]["council"], "Code council");
    assert!(record["councils"][0].get("instructions").is_none());
    // The implementer is not offered the councils.
    let worker = f.host.agent_context(&f.implementer.id).unwrap();
    assert!(worker.get("councils").is_none());
}

fn council_command(host: &mut Host, command: Command) -> anyhow::Result<CouncilSkill> {
    Ok(serde_json::from_value(host.execute(command)?)?)
}
fn history_titles(host: &mut Host, slug: &str) -> Vec<String> {
    let history: workspace_core::skills::History = serde_json::from_value(
        host.execute(Command::CouncilHistory { slug: slug.into() })
            .unwrap(),
    )
    .unwrap();
    (history.entries.iter())
        .map(|e| format!("{:?}", e.entry.as_ref().unwrap().change))
        .collect()
}

#[test]
fn a_council_of_six_members_is_refused_on_save_and_the_previous_text_stays() {
    let mut f = Fixture::new();
    let saved = f.save_council(UX);
    let six = UX.replace(
        "mode: independent",
        &format!(
            "{}mode: independent",
            "  - provider: codex\n    duty: More.\n".repeat(3)
        ),
    );
    let refusal = council_command(
        &mut f.host,
        Command::SaveCouncil {
            slug: Some(saved.slug.clone()),
            text: six,
        },
    )
    .unwrap_err();
    assert_eq!(refusal.to_string(), "A council has at most five members");
    assert_eq!(f.host.snapshot().unwrap().councils[2].text(), UX);
}

#[test]
fn the_humans_own_council_keeps_history_and_can_be_deleted_while_a_stock_one_resets() {
    let mut f = Fixture::new();
    let saved = f.save_council(UX);
    assert_eq!(
        (saved.slug.as_str(), saved.is_stock()),
        ("ux-council", false)
    );
    let clash = UX.replace("UX council", "code COUNCIL");
    let refusal = council_command(
        &mut f.host,
        Command::SaveCouncil {
            slug: None,
            text: clash,
        },
    )
    .unwrap_err();
    assert_eq!(refusal.to_string(), "Another council is named Code council");
    let renamed = UX.replace("Judge only", "Judge strictly");
    council_command(
        &mut f.host,
        Command::SaveCouncil {
            slug: Some("ux-council".into()),
            text: renamed,
        },
    )
    .unwrap();
    assert_eq!(
        history_titles(&mut f.host, "ux-council"),
        ["SavedRewrite", "SavedRewrite"]
    );
    f.host
        .execute(Command::DeleteCouncil {
            slug: "ux-council".into(),
        })
        .unwrap();
    let listed: Vec<String> = (f.host.snapshot().unwrap().councils.iter())
        .map(|c| c.name())
        .collect();
    assert_eq!(listed, ["Code council", "Second opinion"]);
    assert_eq!(history_titles(&mut f.host, "ux-council")[0], "Deleted");
    // A stock council takes rules and resets to stock; it cannot be deleted.
    let ruled = council_command(
        &mut f.host,
        Command::SaveCouncilRules {
            slug: "code-council".into(),
            rules: "Prefer fewer files.".into(),
        },
    )
    .unwrap();
    assert_eq!(ruled.rules, "Prefer fewer files.");
    assert!(
        f.host
            .execute(Command::DeleteCouncil {
                slug: "code-council".into()
            })
            .is_err()
    );
    let reset = council_command(
        &mut f.host,
        Command::ResetCouncil {
            slug: "code-council".into(),
        },
    )
    .unwrap();
    assert_eq!((reset.rules.as_str(), reset.rewrite), ("", None));
}

#[test]
fn a_council_saved_on_another_mac_is_listed_for_its_coordinators() {
    let mut f = Fixture::new();
    f.save_council(UX);
    let other = Fixture::new();
    let copy = |from: &Path, to: &Path| {
        let status = std::process::Command::new("cp")
            .args(["-R", from.to_str().unwrap(), to.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(status.success());
    };
    let skills = f.host.home.join("shared/skills");
    std::fs::create_dir_all(other.host.home.join("shared")).unwrap();
    copy(&skills, &other.host.home.join("shared/skills"));
    let context = other.host.agent_context(&other.coordinator.id).unwrap();
    let names: Vec<&str> = (context["councils"].as_array().unwrap().iter())
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"UX council"), "{names:?}");
}

#[test]
fn a_council_that_cannot_be_read_is_left_out_of_the_coordinators_context() {
    use std::os::unix::fs::PermissionsExt;
    let mut f = Fixture::new();
    f.save_council(UX);
    let folder = f.host.home.join("shared/skills/councils/ux-council");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o000)).unwrap();
    let context = f.host.agent_context(&f.coordinator.id).unwrap();
    let listed = context["councils"].to_string();
    let page = f.host.snapshot().unwrap().councils;
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!listed.contains("UX council"), "{listed}");
    let unreadable = page.iter().find(|c| c.slug == "ux-council").unwrap();
    assert!(unreadable.unreadable.is_some());
}

/// Messages queued for `session` that would start its next turn.
fn queued(host: &Host, session: &str) -> Vec<Message> {
    (host.messages(session, None, 100).unwrap().into_iter())
        .filter(|m| m.receipt == Receipt::Queued)
        .collect()
}

#[test]
fn a_member_that_waited_for_its_reset_is_reminded_then_left_out_like_any_other() {
    let mut f = Fixture::new();
    spend(&f.host, Provider::Claude, 96.);
    f.compare("Code council").unwrap();
    assert_eq!(f.council().members[0].state, MemberState::Waiting);
    // After the reset, its turn runs and ends without a reply.
    let claude = f.member(0);
    take_input(&mut f.host, &claude.id);
    f.host.council_turn_ended(&claude).unwrap();
    assert_eq!(f.council().members[0].state, MemberState::Working);
    assert_eq!(queued(&f.host, &claude.id).len(), 1, "one reminder");
    take_input(&mut f.host, &claude.id);
    f.host.council_turn_ended(&claude).unwrap();
    assert_eq!(f.council().members[0].state, MemberState::NoReply);
    f.reply(1, compare(["same"; 3], "same", "x")).unwrap();
    assert_eq!(f.council().state, CouncilState::Done);
}

#[test]
fn the_turn_whose_reply_starts_the_second_pass_is_not_counted_as_one_without_a_reply() {
    let mut f = Fixture::new();
    let solo = "---\nname: Solo\nuse_it: twice\nmembers:\n  - provider: claude\n    duty: Judges.\nmode: rounds\n---\nJudge.\n";
    f.save_council(solo);
    f.compare("Solo").unwrap();
    f.reply(0, compare(["better"; 3], "better", "x")).unwrap();
    assert_eq!(f.council().pass, 2);
    // The turn that gave the first reply ends: the second pass's message waits, no reminder.
    let member = f.member(0);
    f.host.council_turn_ended(&member).unwrap();
    let waiting = queued(&f.host, &member.id);
    assert_eq!(waiting.len(), 1);
    assert!(waiting[0].body.contains("Reply a second time"));
    assert_eq!(f.council().members[0].turns_without_reply, 0);
    // A second-pass turn without a reply is reminded once, not dropped.
    take_input(&mut f.host, &member.id);
    f.host.council_turn_ended(&member).unwrap();
    let council = f.council();
    assert_eq!(council.members[0].state, MemberState::Working);
    assert!(
        queued(&f.host, &member.id)[0]
            .body
            .contains("without an accepted reply_to_council")
    );
    f.reply(0, compare(["better"; 3], "better", "y")).unwrap();
    assert_eq!(f.council().state, CouncilState::Done);
}

#[test]
fn rules_are_refused_while_a_stock_council_is_rewritten_and_the_rewrite_stays() {
    let mut f = Fixture::new();
    let stock = f.host.snapshot().unwrap().councils[0].text().to_owned();
    let edited = stock.replace("Does the same on Codex", "Reads the tests on Codex");
    council_command(
        &mut f.host,
        Command::SaveCouncil {
            slug: Some("code-council".into()),
            text: edited.clone(),
        },
    )
    .unwrap();
    let refusal = council_command(
        &mut f.host,
        Command::SaveCouncilRules {
            slug: "code-council".into(),
            rules: "Prefer fewer files.".into(),
        },
    )
    .unwrap_err();
    assert!(
        refusal.to_string().contains("This council is rewritten"),
        "{refusal}"
    );
    assert_eq!(f.host.snapshot().unwrap().councils[0].text(), edited);
}

#[test]
fn a_reply_in_a_turn_a_restart_interrupted_does_not_excuse_the_resumed_turn() {
    let mut f = Fixture::new();
    let solo = "---\nname: Solo\nuse_it: twice\nmembers:\n  - provider: claude\n    duty: Judges.\nmode: rounds\n---\nJudge.\n";
    f.save_council(solo);
    f.compare("Solo").unwrap();
    // The first reply is accepted mid-turn, and the host stops before the turn ends.
    f.reply(0, compare(["better"; 3], "better", "x")).unwrap();
    let member = f.member(0);
    f.host.set_status(&member.id, Status::Working).unwrap();
    let home = f.host.home.clone();
    drop(std::mem::replace(
        &mut f.host,
        Host::open_set_up(f.directory.path().join("spare")).unwrap(),
    ));
    f.host = Host::open_set_up(home).unwrap();
    // The resumed turn ends with no reply: one reminder, then no reply, and the council ends.
    for turn in 0..2 {
        take_input(&mut f.host, &member.id);
        f.host.council_turn_started(&member.id).unwrap();
        f.host.council_turn_ended(&member).unwrap();
        if turn == 0 {
            assert!(
                queued(&f.host, &member.id)[0]
                    .body
                    .contains("without an accepted reply_to_council")
            );
        }
    }
    let council = f.council();
    assert_eq!(council.members[0].state, MemberState::NoReply);
    assert_eq!(council.state, CouncilState::NoResult);
}

#[test]
fn a_leftover_council_folder_does_not_block_the_next_council() {
    let mut f = Fixture::new();
    // A host that stopped mid-convening left council 1's folder with no saved council.
    let worktree = PathBuf::from(&f.ticket.worktree);
    let name = worktree.file_name().unwrap().to_string_lossy().into_owned();
    let leftover = worktree.with_file_name(format!(".{name}-council-1"));
    std::fs::create_dir_all(leftover.join("1/a")).unwrap();
    std::fs::write(leftover.join("1/a/stale.txt"), "stale").unwrap();
    f.compare("Code council").unwrap();
    assert!(!leftover.join("1/a/stale.txt").exists());
    assert_eq!(git(&f.worktree(0, 1), &["rev-parse", "HEAD"]), f.head);
}

#[test]
fn a_council_never_touches_a_ticket_whose_folder_looks_like_a_councils() {
    let mut f = Fixture::new();
    // The ticket "Skills page council 1" has the folder a council's would have without the dot.
    let repository = f.ticket.repository_id.clone();
    let lookalike = f
        .host
        .create_ticket(
            &f.coordinator.id,
            &repository,
            "Skills page council 1",
            "Other work",
        )
        .unwrap();
    let unsaved = PathBuf::from(&lookalike.worktree).join("unsaved.txt");
    std::fs::write(&unsaved, "work in progress").unwrap();
    f.compare("Code council").unwrap();
    assert!(unsaved.exists());
    assert!(!f.worktree(0, 0).starts_with(&lookalike.worktree));
    f.reply(0, compare(["same"; 3], "same", "x")).unwrap();
    f.reply(1, compare(["same"; 3], "same", "x")).unwrap();
    assert_eq!(f.council().state, CouncilState::Done);
    assert!(
        unsaved.exists(),
        "ending the council removes only its own folder"
    );
}

#[test]
fn a_member_the_council_still_needs_cannot_be_archived() {
    let mut f = Fixture::new();
    spend(&f.host, Provider::Claude, 96.);
    f.compare("Code council").unwrap();
    let waiting = f.member(0);
    let refusal = f
        .host
        .agent_tool(
            &f.coordinator.id,
            "archive_agent",
            json!({"session_id": waiting.id}),
        )
        .unwrap_err();
    assert!(
        refusal
            .to_string()
            .contains("still owes Code council a reply"),
        "{refusal}"
    );
    assert!(!f.host.session(&waiting.id).unwrap().archived);
    assert_eq!(f.council().state, CouncilState::Running);
}

#[test]
fn a_members_briefing_names_the_tickets_base() {
    let mut f = Fixture::new();
    f.compare("Second opinion").unwrap();
    let text = f.host.session_instructions(&f.member(0)).unwrap();
    assert!(
        text.contains(&format!(
            "The ticket's base, where its branch left it: {} (",
            f.base
        )),
        "{text}"
    );
    assert_eq!(f.council().base.split(' ').next(), Some(f.base.as_str()));
}

#[test]
fn a_closed_ticket_takes_no_council() {
    let mut f = Fixture::new();
    f.host.close_ticket(&f.ticket.id).unwrap();
    let refusal = format!("{:#}", f.compare("Code council").unwrap_err());
    assert!(
        refusal.contains("a council is convened only on an open ticket"),
        "{refusal}"
    );
}

#[test]
fn other_is_refused_when_the_work_has_both_providers_or_no_implementer() {
    let mut f = Fixture::new();
    f.host
        .assign_ticket(
            &f.ticket.id,
            Role::Implementer,
            Provider::Codex,
            "Help",
            Some("second"),
        )
        .unwrap();
    let refusal = format!("{:#}", f.compare("Second opinion").unwrap_err());
    assert!(
        refusal.contains("written on both Claude and Codex"),
        "{refusal}"
    );
    // A ticket no implementer worked on has no author to be the other provider of.
    let repository = f.ticket.repository_id.clone();
    let unworked = f
        .host
        .create_ticket(&f.coordinator.id, &repository, "Copy", "Fix the copy")
        .unwrap();
    let worktree = PathBuf::from(&unworked.worktree);
    let mut commits = vec![];
    for file in ["one.txt", "two.txt"] {
        std::fs::write(worktree.join(file), file).unwrap();
        git(&worktree, &["add", file]);
        git(&worktree, &["commit", "-q", "-m", file]);
        commits.push(git(&worktree, &["rev-parse", "HEAD"]));
    }
    let args = json!({"ticket_id":unworked.id,"council":"Second opinion","mode":"compare",
        "subject":{"commits":commits},"rubric":["Plain"]});
    let refusal = format!("{:#}", f.convene_with(args).unwrap_err());
    assert!(
        refusal.contains("the ticket has no implementer"),
        "{refusal}"
    );
}
