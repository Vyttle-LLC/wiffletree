use super::*;
use crate::publish::tests::{Fixture, fixture, restart, watch_open_pr};
use crate::test_support::git;

const REASON: &str = "Main would carry half of it";
const OTHER: &str = "1111111111111111111111111111111111111111";
const THIRD: &str = "2222222222222222222222222222222222222222";

/// A ticket whose PR #45 into `main` meets every rule and has no word.
fn met() -> Fixture {
    let mut f = fixture();
    branches(
        &mut f,
        Some(GitHubBranches {
            default_branch: Some("main".into()),
            merge_methods: vec![],
            rulesets: Some(vec![]),
            protection_rules: Some(vec![]),
        }),
    );
    let mut pr = watch_open_pr(&mut f, 45);
    pr.checks = CheckState::Success;
    change(&mut f, |t| t.pull_request = Some(pr));
    checked(&mut f, None);
    read(&f, &f.ticket(), 0, true);
    f
}
fn branches(f: &mut Fixture, branches: Option<GitHubBranches>) {
    let repository = f.host.ticket_repository(&f.ticket()).unwrap();
    let mut github = repository.github.unwrap();
    github.facts.as_mut().unwrap().branches = branches;
    let read = repositories::GitHubRead {
        id: repository.id,
        github: Some(github),
        origin_problem: None,
    };
    let reading = repositories::GitHubReading {
        repositories: vec![read],
        error: None,
    };
    f.host.record_github(reading).unwrap();
}
fn checked(f: &mut Fixture, error: Option<&str>) {
    let id = f.ticket().repository_id;
    let check = PullRequestCheck {
        repository_id: id.clone(),
        checked_at: Some(now()),
        error: error.map(Into::into),
        watched: true,
        next_at: 0,
    };
    f.host.pull_request_checks.insert(id, check);
    f.host.words.changed();
}
/// Notes that the ticket's PR was read `age` ago and saved.
fn read(f: &Fixture, ticket: &Ticket, age: i64, merge_state_known: bool) {
    let number = ticket.pull_request.as_ref().unwrap().number;
    note(f, ticket, Some(number), age, merge_state_known);
}
fn note(f: &Fixture, ticket: &Ticket, found: Option<u64>, age: i64, merge_state_known: bool) {
    let sent = pr_reads::Sent::now(f.host.pr_reads.send(&ticket.repository_id));
    let read = PullRequestRead {
        found,
        read_at: now() - age,
        merge_state_known,
    };
    let row = &ticket.repository_id;
    (f.host.pr_reads).saved(row, &[], &ticket.id, sent, Some(read), false);
    f.host.words.changed();
}
fn change(f: &mut Fixture, change: impl FnOnce(&mut Ticket)) {
    let mut ticket = f.ticket();
    change(&mut ticket);
    f.host.save_ticket(&ticket).unwrap();
}
fn pr(f: &mut Fixture, edit: impl FnOnce(&mut PullRequest)) {
    change(f, |t| edit(t.pull_request.as_mut().unwrap()));
}
fn args(ticket: &Ticket, word: &str) -> Value {
    let pr = ticket.pull_request.as_ref().unwrap();
    json!({"ticket_id": ticket.id, "word": word, "number": pr.number, "head": pr.head,
        "base": pr.base})
}
fn held(ticket: &Ticket, lifts: Value) -> Value {
    let mut args = args(ticket, "held");
    args["reason"] = json!(REASON);
    args["lifts"] = lifts;
    args
}
fn own_recheck(ticket: &Ticket) -> Value {
    json!([{"recheck": ticket.id}])
}
fn call(f: &mut Fixture, args: Value) -> Result<Value> {
    let caller = f.coordinator.id.clone();
    mark(&mut f.host, &caller, args)
}
/// Calls `mark_ticket` as the service does, with Git asked in between.
pub(crate) fn mark(host: &mut Host, caller: &str, args: Value) -> Result<Value> {
    let questions = host.mark_questions(caller, &args);
    let answers = ancestry::ask(&questions, &publish::Tools::default().git);
    host.mark_ticket(caller, &args, &answers)
}
/// Asks Git what the last sweep wanted, as the service does, and says how much that was.
fn ask_git(f: &mut Fixture) -> usize {
    let questions = f.host.words.take_questions();
    let asked = questions.len();
    if asked > 0 {
        let answers = ancestry::ask(&questions, &publish::Tools::default().git);
        f.host.words.answered(answers);
    }
    asked
}
fn ready(f: &mut Fixture) {
    let args = args(&f.ticket(), "ready");
    assert_eq!(call(f, args).unwrap()["status"], "ready");
}
/// Holds it for a review of another ticket, which no test starts.
fn hold(f: &mut Fixture) {
    let waits_for = another(f, "Waited for", 900, "release");
    let ticket = f.ticket();
    let args = held(&ticket, json!([{"recheck": waits_for.id}]));
    assert_eq!(call(f, args).unwrap()["status"], "held");
}
fn refused(f: &mut Fixture, args: Value) -> String {
    let before = encode(&f.ticket()).unwrap();
    let error = format!("{:#}", call(f, args).unwrap_err());
    let after = encode(&f.ticket()).unwrap();
    assert_eq!(after, before, "a refusal changes nothing");
    assert!(!error.contains(REASON), "{error}");
    error
}
fn rows(f: &Fixture) -> Vec<PullRequestAnswer> {
    f.host.snapshot().unwrap().pull_request_answers.unwrap()
}
fn row(f: &Fixture) -> PullRequestAnswer {
    rows(f)
        .into_iter()
        .find(|r| r.ticket_id == f.ticket)
        .unwrap()
}
fn answer(f: &Fixture) -> (Answer, String) {
    let row = row(f);
    (row.answer, row.reason.unwrap_or_default())
}
/// Whether every rule but the word holds.
fn meets(f: &Fixture) -> bool {
    let ticket = f.ticket();
    let reads = f.host.reads_of([&ticket.id], now());
    let known = f.host.known(reads, now()).unwrap();
    let pr = ticket.pull_request.as_ref().unwrap();
    f.host.failing(&ticket, pr, &known).unwrap().is_none()
}
/// Every message the sweep sent so far.
fn wakes(f: &Fixture) -> Vec<String> {
    f.host
        .db
        .prepare("SELECT body FROM messages WHERE id LIKE 'pr:%:look:%' OR id LIKE 'pr:%:word:%' OR id LIKE 'pr:%:met:%' ORDER BY sequence")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}
/// The wakes the next sweep sends.
fn sweep(f: &mut Fixture) -> Vec<String> {
    let before = wakes(f).len();
    f.host.sweep_words();
    while ask_git(f) > 0 {
        f.host.sweep_words();
    }
    wakes(f).split_off(before)
}
fn word(f: &Fixture) -> MergeWord {
    f.ticket().merge_word.unwrap()
}
fn causes(f: &Fixture) -> Vec<Cause> {
    word(f).look_again.into_iter().map(|l| l.cause).collect()
}
/// Another ticket of the same coordinator, with PR `number` open into `base`.
fn another(f: &mut Fixture, title: &str, number: u64, base: &str) -> Ticket {
    let (owner, repository) = (f.coordinator.id.clone(), f.ticket().repository_id);
    let created = (f.host.create_ticket(&owner, &repository, title, "Do")).unwrap();
    let mut ticket = f.host.ticket(&created.id).unwrap();
    let mut pr = f.ticket().pull_request.unwrap();
    pr.number = number;
    pr.base = base.into();
    ticket.pull_request = Some(pr);
    ticket.verification = f.ticket().verification;
    f.host.save_ticket(&ticket).unwrap();
    f.host.ticket(&ticket.id).unwrap()
}
fn set_state(f: &Fixture, id: &str, state: PrState) {
    let mut ticket = f.host.ticket(id).unwrap();
    ticket.pull_request.as_mut().unwrap().state = state;
    f.host.save_ticket(&ticket).unwrap();
}

/// Breaks exactly one rule: the rule, whether it is then unknown, what the answer says and what
/// breaks it.
type Break = (u8, bool, &'static str, fn(&mut Fixture));
fn breaks() -> Vec<Break> {
    fn verdict(f: &mut Fixture, outcome: VerificationOutcome) {
        change(f, |t| t.verification.as_mut().unwrap().outcome = outcome);
    }
    fn merge_state(f: &mut Fixture, state: MergeState) {
        pr(f, |pr| pr.merge_state = state);
    }
    vec![
        (1, false, "it is a draft", |f| pr(f, |pr| pr.draft = true)),
        (1, false, "it is in a merge queue", |f| {
            pr(f, |pr| pr.in_merge_queue = true)
        }),
        (
            2,
            true,
            "which branches GitHub protects was not read",
            |f| branches(f, None),
        ),
        (
            2,
            true,
            "which branches GitHub protects was not read",
            |f| {
                let repository = f.host.ticket_repository(&f.ticket()).unwrap();
                let mut github = repository.github.unwrap();
                github.problem = Some("not found".into());
                let read = repositories::GitHubRead {
                    id: repository.id,
                    github: Some(github),
                    origin_problem: None,
                };
                let reading = repositories::GitHubReading {
                    repositories: vec![read],
                    error: None,
                };
                f.host.record_github(reading).unwrap();
            },
        ),
        (4, false, "no review has run", |f| {
            change(f, |t| t.verification = None)
        }),
        (4, false, "a review is running", |f| {
            verdict(f, VerificationOutcome::Running)
        }),
        (4, false, "its review ended blocked", |f| {
            verdict(f, VerificationOutcome::Blocked)
        }),
        (4, false, "its latest review is not of this head", |f| {
            pr(f, |pr| pr.head = OTHER.into())
        }),
        (4, false, "it has commits no review has checked", |f| {
            change(f, |t| {
                t.keeper.get_or_insert_default().unreviewed = Some(Unreviewed {
                    head: OTHER.into(),
                    commits: 1,
                    cycle: 1,
                })
            })
        }),
        (5, false, "its checks failed", |f| {
            pr(f, |pr| pr.checks = CheckState::Failure)
        }),
        (5, false, "its checks have not finished", |f| {
            pr(f, |pr| pr.checks = CheckState::Pending)
        }),
        (5, false, "it has no checks", |f| {
            pr(f, |pr| pr.checks = CheckState::None)
        }),
        (5, false, "it conflicts with its base", |f| {
            merge_state(f, MergeState::Dirty)
        }),
        (5, false, "it is behind its base", |f| {
            merge_state(f, MergeState::Behind)
        }),
        (5, false, "it is blocked on GitHub", |f| {
            merge_state(f, MergeState::Blocked)
        }),
        (
            5,
            false,
            "a check that is not required has not passed",
            |f| merge_state(f, MergeState::Unstable),
        ),
        (5, false, "GitHub does not call it clean", |f| {
            merge_state(f, MergeState::Unknown)
        }),
        (5, false, "GitHub does not call it clean", |f| {
            merge_state(f, MergeState::HasHooks)
        }),
        (
            5,
            false,
            "GitHub has not worked out whether it can be merged",
            |f| read(f, &f.ticket(), 0, false),
        ),
        (5, false, "it has unresolved threads", |f| {
            pr(f, |pr| pr.unresolved_threads = 1)
        }),
        (
            6,
            false,
            "the pull request it is stacked on has not merged",
            |f| {
                let parent = another(f, "Parent", 44, "release");
                change(f, |t| t.stacked_on = Some(parent.id));
            },
        ),
        (6, false, "a publish is under way", |f| {
            change(f, |t| {
                t.publishing = Some(
                    serde_json::from_value(json!({"id": "p", "caller": "c", "repository": "o/r",
                    "push_url": "u", "branch": "b", "base": "main", "commit": "c", "cycle": 1,
                    "outcome": "passed", "size": "", "step": "push"}))
                    .unwrap(),
                )
            })
        }),
        (6, false, "a change of base is under way", |f| {
            change(f, |t| {
                t.retargeting = Some(
                    serde_json::from_value(json!({"id": "r", "caller": "c", "base": "main",
                    "repository": "o/r", "from": "x", "branch": "b", "stage": "running"}))
                    .unwrap(),
                )
            })
        }),
        (6, false, "a merge is under way", |f| {
            change(f, |t| t.merging = Some(merging(MergeStage::Checking)))
        }),
        (6, false, "a PR keeper try is under way", |f| {
            change(f, |t| {
                t.keeper.get_or_insert_default().tries.push(KeeperTry {
                    problem: KeeperProblem::Checks,
                    head: OTHER.into(),
                    base: OTHER.into(),
                    files: vec![],
                    started: 0,
                    ended: None,
                })
            })
        }),
        (7, true, "its repository was not checked yet", |f| {
            f.host.pull_request_checks.clear()
        }),
        (7, true, "its repository's last check failed", |f| {
            checked(f, Some("offline"))
        }),
        (7, true, "it was not read", |f| {
            f.host.pr_reads.forget(&f.ticket().repository_id)
        }),
        (7, true, "it was not read", |f| {
            note(f, &f.ticket(), Some(44), 0, true)
        }),
        (7, true, "it was not read", |f| {
            note(f, &f.ticket(), None, 0, true)
        }),
        (7, true, "it was not read in the last 10 minutes", |f| {
            read(f, &f.ticket(), FRESH_MS, true)
        }),
        // By the host's clock it is still to come.
        (7, true, "it was not read in the last 10 minutes", |f| {
            read(f, &f.ticket(), -60_000, true)
        }),
    ]
}
fn merging(stage: MergeStage) -> MergeRequest {
    MergeRequest {
        id: "m".into(),
        caller: "c".into(),
        repository: "allowed-org/app".into(),
        number: 45,
        branch: "b".into(),
        base: "release".into(),
        head: OTHER.into(),
        cycle: 1,
        waived: None,
        reason: None,
        needs_approval: false,
        approved: false,
        method: None,
        unreviewed: vec![],
        read: None,
        stage,
    }
}

#[test]
fn each_rule_alone_keeps_it_from_ready_before_and_after_the_word_and_is_named_when_refused() {
    for (rule, unknown, why, breaks) in breaks() {
        let mut f = met();
        breaks(&mut f);
        let expected = match unknown {
            true => Answer::Unknown,
            false => Answer::NotYet,
        };
        assert_eq!(answer(&f), (expected, why.to_owned()));
        assert!(sweep(&mut f).is_empty(), "{why}: it asks for no word");
        let args = args(&f.ticket(), "ready");
        let error = refused(&mut f, args);
        assert!(error.contains(&format!("rule {rule}, {why}")), "{error}");

        let mut f = met();
        ready(&mut f);
        assert_eq!(answer(&f), (Answer::Ready, String::new()));
        breaks(&mut f);
        let after = answer(&f).0;
        assert!(after == expected || after == Answer::LookAgain, "{why}");

        // Held wins over every failing rule.
        let mut f = met();
        hold(&mut f);
        breaks(&mut f);
        let after = answer(&f).0;
        assert!(after == Answer::Held || after == Answer::LookAgain, "{why}");
    }
}

#[test]
fn a_rule_that_holds_again_at_the_same_head_lets_the_word_stand() {
    let mut f = met();
    ready(&mut f);
    pr(&mut f, |pr| pr.checks = CheckState::Pending);
    assert_eq!(answer(&f).0, Answer::NotYet);
    pr(&mut f, |pr| pr.checks = CheckState::Success);
    assert_eq!(answer(&f).0, Answer::Ready);
    assert!(sweep(&mut f).is_empty());
}

#[test]
fn the_bound_is_ten_minutes_of_its_own_read() {
    let mut f = met();
    ready(&mut f);
    assert_eq!(FRESH_MS, 10 * 60_000);
    read(&f, &f.ticket(), FRESH_MS - 30_000, true);
    assert_eq!(answer(&f).0, Answer::Ready);
    // Another ticket's fresh read in the same repository says nothing of this one's.
    let other = another(&mut f, "Other", 46, "main");
    read(&f, &f.ticket(), FRESH_MS, true);
    read(&f, &other, 0, true);
    assert_eq!(answer(&f).0, Answer::Unknown);
}

#[test]
fn an_unprotected_base_is_refused_and_listed_only_with_a_word() {
    let mut f = met();
    pr(&mut f, |pr| pr.base = "release".into());
    assert!(rows(&f).is_empty());
    assert!(sweep(&mut f).is_empty());
    let args = args(&f.ticket(), "ready");
    let error = refused(&mut f, args);
    assert!(
        error.contains("rule 2, its base is not protected"),
        "{error}"
    );
    hold(&mut f);
    assert_eq!(answer(&f), (Answer::Held, REASON.to_owned()));
    // Unread, it may be protected, so it does not disappear.
    let mut f = met();
    pr(&mut f, |pr| pr.base = "release".into());
    branches(&mut f, None);
    assert_eq!(answer(&f).0, Answer::Unknown);
}

#[test]
fn a_review_stands_on_the_verified_commit_or_on_what_the_host_pushed_after_checking_it() {
    type Case = (Option<u32>, Option<u32>, Option<&'static str>, bool);
    let cases: [Case; 7] = [
        // pushed_cycle, published_cycle, pushed, stands
        (Some(1), None, Some(OTHER), true),
        (Some(1), Some(9), Some(OTHER), true),
        (None, Some(1), Some(OTHER), true),
        (None, None, Some(OTHER), false),
        (Some(2), Some(1), Some(OTHER), false),
        (Some(1), Some(1), Some(THIRD), false),
        (Some(1), Some(1), None, false),
    ];
    for (pushed_cycle, published_cycle, pushed, stands) in cases {
        let mut f = met();
        change(&mut f, |t| {
            t.pushed_cycle = pushed_cycle;
            t.published_cycle = published_cycle;
            t.pushed = pushed.map(Into::into);
            t.pull_request.as_mut().unwrap().head = OTHER.into();
        });
        assert_eq!(answer(&f).0 == Answer::NotSaid, stands, "{pushed_cycle:?}");
    }
    // The last commit a waiver at the cap covered.
    let mut f = met();
    change(&mut f, |t| {
        t.waived_commits = vec![THIRD.into(), OTHER.into()];
        t.pull_request.as_mut().unwrap().head = OTHER.into();
    });
    assert_eq!(answer(&f).0, Answer::NotSaid);
    pr(&mut f, |pr| pr.head = THIRD.into());
    assert_eq!(answer(&f).0, Answer::NotYet);
}

fn finding() -> LedgerEntry {
    LedgerEntry {
        id: "F1".into(),
        finding: serde_json::from_value(json!({"severity": "non_blocking",
            "location": "src/a.rs:4", "summary": "Contrast is low"}))
        .unwrap(),
        focus: "Correctness".into(),
        cycle: 1,
        round: 1,
        status: EntryStatus::Open,
        reason: None,
    }
}

#[test]
fn a_blocked_review_stands_when_waived_or_when_the_human_approved_publishing_that_commit() {
    let blocked = |f: &mut Fixture| {
        change(f, |t| {
            t.verification.as_mut().unwrap().outcome = VerificationOutcome::Blocked;
            t.ledger.push(finding());
        })
    };
    let mut f = met();
    blocked(&mut f);
    assert_eq!(row(&f).review, ReviewStands::Blocked);
    change(&mut f, |t| t.waiver = Some("F1 is cosmetic".into()));
    assert_eq!(answer(&f).0, Answer::NotSaid);
    ready(&mut f);
    let waived = row(&f);
    assert_eq!(
        (waived.answer, waived.review),
        (Answer::Ready, ReviewStands::Waived)
    );
    assert_eq!(waived.waiver.as_deref(), Some("F1 is cosmetic"));
    assert_eq!(waived.open_findings, Some(1));

    let mut f = met();
    blocked(&mut f);
    change(&mut f, |t| t.published_cycle = Some(1));
    // Approving the publish is no word.
    assert_eq!(answer(&f).0, Answer::NotSaid);
    ready(&mut f);
    let approved = row(&f);
    assert_eq!(approved.review, ReviewStands::ApprovedBlocked);
    assert_eq!(
        (approved.answer, approved.open_findings),
        (Answer::Ready, Some(1))
    );
    // A later publish of an earlier review approved nothing of this one.
    change(&mut f, |t| t.published_cycle = Some(0));
    assert_eq!(answer(&f).0, Answer::NotYet);
    // Any other commit, even one the host pushed after checking it, was not the approved one.
    let mut f = met();
    blocked(&mut f);
    change(&mut f, |t| {
        t.published_cycle = Some(1);
        t.pushed_cycle = Some(1);
        t.pushed = Some(OTHER.into());
        t.pull_request.as_mut().unwrap().head = OTHER.into();
    });
    assert!(answer(&f).1.contains("only that commit counts"));
    assert_eq!(row(&f).review, ReviewStands::ApprovedBlocked);
}

#[test]
fn a_push_records_the_review_it_was_checked_against_and_a_keepers_too() {
    for keeper in [false, true] {
        let mut f = met();
        f.allow("allowed-org");
        let caller = f.coordinator.id.clone();
        let (_, step) = (f.host)
            .publish_ticket(&caller, &f.ticket.clone(), None, None, None, None)
            .unwrap();
        change(&mut f, |t| {
            t.publishing.as_mut().unwrap().keeper = keeper;
            t.keeper.get_or_insert_default().last = Some(KeeperAction {
                kind: KeeperKind::Rebase,
                at: 0,
                before: OTHER.into(),
                after: THIRD.into(),
                base: OTHER.into(),
                pushed: false,
            });
        });
        let mut outcome = publish::Outcome {
            ticket_id: f.ticket.clone(),
            request_id: step.unwrap().request.id,
            github: None,
            result: publish::StepResult::Failed("offline".into()),
        };
        assert_eq!(f.ticket().pushed_cycle, None);
        outcome.result = publish::StepResult::Pushed { already: false };
        f.host.record_published(outcome).unwrap();
        assert_eq!(f.ticket().pushed_cycle, Some(1));
        assert_eq!(f.ticket().published_cycle.is_none(), keeper);
    }
}

#[test]
fn only_the_tickets_own_coordinator_marks_it() {
    let mut f = met();
    let ticket = f.ticket();
    let project = f.host.create_project("Elsewhere").unwrap();
    let other = (f.host.sessions().unwrap().into_iter())
        .find(|s| s.project_id == project.id)
        .unwrap();
    let mut callers = vec![f.implementer.id.clone(), other.id];
    for role in [Role::Tester, Role::Reviewer] {
        let agent = (f.host).assign_ticket(&ticket.id, role, Provider::Claude, "Do", None);
        callers.push(agent.unwrap().id);
    }
    for word in ["ready", "held", "withdraw"] {
        for caller in &callers {
            let error = mark(&mut f.host, caller, args(&ticket, word)).unwrap_err();
            assert_eq!(
                format!("{error:#}"),
                "Only the project coordinator that owns the ticket marks it"
            );
        }
    }
    assert!(f.ticket().merge_word.is_none());
    // Another coordinator learns nothing of whether the ticket exists.
    let mut unknown = args(&ticket, "ready");
    unknown["ticket_id"] = json!("no-such-ticket");
    let error = mark(&mut f.host, &callers[1], unknown);
    assert!(format!("{:#}", error.unwrap_err()).starts_with("Only the project coordinator"));
}

#[test]
fn only_the_coordinators_tools_list_it() {
    let lists = |tools: &Value| {
        let mut names = tools.as_array().unwrap().iter().map(|t| &t["name"]);
        names.any(|name| name == "mark_ticket")
    };
    for role in [
        Role::ProjectOrchestrator,
        Role::TaskOrchestrator,
        Role::Implementer,
        Role::Tester,
        Role::Reviewer,
        Role::Keeper,
        Role::Assistant,
        Role::JobRun,
        Role::Conversation,
    ] {
        let expected = role == Role::ProjectOrchestrator;
        assert_eq!(lists(&mcp::tools_for(Some(role))), expected, "{role:?}");
    }
    assert!(!lists(&mcp::tools_for(None)));
    for tools in [
        mcp::assistant_tools(),
        mcp::issue_thread_tools(),
        mcp::job_run_tools(),
        mcp::compile_tools(),
    ] {
        assert!(!lists(&tools));
    }
}

#[test]
fn it_marks_only_the_recorded_number_head_and_base() {
    let mut f = met();
    let ticket = f.ticket();
    let prefix = "Give the number, head and base of the ticket's pull request";
    for (key, value) in [
        ("number", json!(46)),
        ("number", json!("45")),
        ("head", json!(OTHER)),
        ("head", json!(&f.head()[..12])),
        ("base", json!("release")),
    ] {
        for word in ["ready", "held", "withdraw"] {
            let mut wrong = args(&ticket, word);
            wrong[key] = value.clone();
            let error = refused(&mut f, wrong);
            assert!(error.starts_with(prefix), "{key}: {error}");
        }
    }
    let mut extra = args(&ticket, "ready");
    extra["repository"] = json!("other/app");
    let error = refused(&mut f, extra);
    assert!(error.contains("not repository"), "{error}");
}

#[test]
fn every_other_refusal_says_why() {
    let mut f = met();
    let ticket = f.ticket();
    let other = another(&mut f, "Other", 46, "main");
    set_state(&f, &other.id, PrState::Merged);
    let closed = another(&mut f, "Closed", 47, "main");
    set_state(&f, &closed.id, PrState::Closed);
    let finished = another(&mut f, "Finished", 48, "main");
    let mut done = finished.clone();
    done.state = TicketState::Accepted;
    f.host.save_ticket(&done).unwrap();
    let with = |edit: fn(&mut Value)| {
        let mut args = held(&ticket, own_recheck(&ticket));
        edit(&mut args);
        args
    };
    let lifts = |lifts: Value| held(&ticket, lifts);
    let mut ready_with_reason = args(&ticket, "ready");
    ready_with_reason["reason"] = json!("Because");
    let mut ready_with_lifts = args(&ticket, "ready");
    ready_with_lifts["lifts"] = json!([]);
    let mut withdraw_with_reason = args(&ticket, "withdraw");
    withdraw_with_reason["reason"] = json!("Because");
    let nine = vec![json!({"recheck": ticket.id}); 9];
    let head = f.head();
    for (args, why) in [
        (ready_with_reason, "reason and lifts are for held"),
        (ready_with_lifts, "reason and lifts are for held"),
        (withdraw_with_reason, "reason and lifts are for held"),
        (args(&ticket, "withdraw"), "has no mark to withdraw"),
        (args(&ticket, "go"), "word is ready, held or withdraw"),
        (with(|a| a["reason"] = Value::Null), "Give reason"),
        (
            with(|a| a["reason"] = json!("  ")),
            "Give a one-line reason",
        ),
        (
            with(|a| a["reason"] = json!("one\ntwo")),
            "must be one line of at most 200",
        ),
        (
            with(|a| a["reason"] = json!("x".repeat(201))),
            "must be one line of at most 200",
        ),
        (
            with(|a| a["reason"] = json!("a\u{202e}b")),
            "invisible or direction characters",
        ),
        (
            with(|a| a["reason"] = json!("a\u{2028}b")),
            "invisible or direction characters",
        ),
        (with(|a| a["lifts"] = Value::Null), "Give lifts"),
        (lifts(json!([])), "Give lifts"),
        (lifts(json!(nine)), "Give lifts"),
        (
            lifts(json!([{"hand_check": "Try it"}, {"hand_check": "Again"}])),
            "at most one hand_check",
        ),
        (
            lifts(json!([{"hand_check": "Try it", "recheck": ticket.id}])),
            "Each lift is merged",
        ),
        (lifts(json!([{"hand_check": 4}])), "Each lift is merged"),
        (lifts(json!([{}])), "Each lift is merged"),
        (lifts(json!(["soon"])), "Each lift is merged"),
        (
            lifts(json!([{"merged": "allowed-org/app#46", "recheck": ticket.id}])),
            "Each lift is merged",
        ),
        (
            lifts(json!([{"merged": "allowed-org/app#46", "contains": head}])),
            "Each lift is merged",
        ),
        (
            lifts(json!([{"merged": "app#46"}])),
            "merged names a pull request as owner/name#number",
        ),
        (
            lifts(json!([{"merged": "allowed-org/app#+46"}])),
            "merged names a pull request as owner/name#number",
        ),
        (
            lifts(json!([{"merged": "allowed-org/app\n#46"}])),
            "merged names a pull request as owner/name#number",
        ),
        (
            lifts(json!([{"merged": "Allowed-Org/App#45"}])),
            "can't wait for its own merge",
        ),
        (
            lifts(json!([{"merged": "allowed-org/app#46"}])),
            "has already merged",
        ),
        (
            lifts(json!([{"merged": "allowed-org/app#47"}])),
            "was closed without merging",
        ),
        (
            lifts(json!([{"merged": "allowed-org/app#99"}])),
            "isn't one Wiffletree watches",
        ),
        (
            lifts(json!([{"merged": "elsewhere/app#46"}])),
            "isn't one Wiffletree watches",
        ),
        (
            lifts(json!([{"recheck": "no-such-ticket"}])),
            "one of your own open tickets",
        ),
        (
            lifts(json!([{"recheck": finished.id}])),
            "one of your own open tickets",
        ),
        (
            lifts(json!([{"recheck": ticket.id, "contains": "abc1234"}])),
            "contains is a full commit",
        ),
        (
            lifts(json!([{"recheck": ticket.id, "contains": head}])),
            "already passed on a head that contains the commit",
        ),
    ] {
        let error = refused(&mut f, args);
        assert!(error.contains(why), "{why}: {error}");
    }
    pr(&mut f, |pr| pr.state = PrState::Closed);
    let args = held(&f.ticket(), own_recheck(&f.ticket()));
    let error = refused(&mut f, args);
    assert!(error.contains("PR #45 is not open"), "{error}");
    let bare = f.ticket();
    let sent = held(&bare, own_recheck(&bare));
    change(&mut f, |t| t.pull_request = None);
    assert!(refused(&mut f, sent).contains("no pull request to mark"));
}

#[test]
fn another_projects_pull_request_may_lift_a_hold_and_tells_nothing_of_itself() {
    let mut f = met();
    let project = f.host.create_project("Secret plan").unwrap();
    let coordinator = (f.host.sessions().unwrap().into_iter())
        .find(|s| s.project_id == project.id)
        .unwrap();
    // Its repository is a clone with a row of its own.
    let clone = f.home.path().join("clone");
    let from = f.repository.to_str().unwrap().to_owned();
    git(
        f.home.path(),
        &["clone", "-q", &from, clone.to_str().unwrap()],
    );
    git(
        &clone,
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/allowed-org/app.git",
        ],
    );
    let attached = (f.host)
        .attach_repository(&project.id, clone.to_str().unwrap(), "origin/main")
        .unwrap();
    let mut github = (f.host.ticket_repository(&f.ticket()).unwrap())
        .github
        .unwrap();
    github.owner = "Allowed-Org".into();
    let read = repositories::GitHubRead {
        id: attached.id.clone(),
        github: Some(github),
        origin_problem: None,
    };
    let reading = repositories::GitHubReading {
        repositories: vec![read],
        error: None,
    };
    f.host.record_github(reading).unwrap();
    let created = (f.host)
        .create_ticket(&coordinator.id, &attached.id, "Secret work", "Do")
        .unwrap();
    let mut secret = f.host.ticket(&created.id).unwrap();
    secret.pull_request = f.ticket().pull_request;
    secret.pull_request.as_mut().unwrap().number = 70;
    f.host.save_ticket(&secret).unwrap();
    let ticket = f.ticket();
    let own = held(&secret, json!([{"recheck": secret.id}]));
    mark(&mut f.host, &coordinator.id, own).unwrap();

    // Its ticket can't be named for a re-check.
    let error = refused(&mut f, held(&ticket, json!([{"recheck": secret.id}])));
    assert!(error.contains("one of your own open tickets"), "{error}");
    let lift = json!([{"merged": "allowed-org/app#70"}]);
    call(&mut f, held(&ticket, lift.clone())).unwrap();
    assert!(sweep(&mut f).is_empty());
    assert_eq!(serde_json::to_value(row(&f).lifts).unwrap(), lift);
    set_state(&f, &secret.id, PrState::Merged);
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("allowed-org/app#70 merged"), "{}", sent[0]);
    let shown = format!("{:?} {sent:?}", row(&f));
    assert!(
        !shown.contains("Secret") && !shown.contains(&secret.id),
        "{shown}"
    );
    let again = held(&f.ticket(), json!([{"merged": "allowed-org/app#70"}]));
    let error = refused(&mut f, again);
    assert!(error.contains("already merged"), "{error}");
    assert!(!error.contains("Secret"), "{error}");
}

#[test]
fn each_change_makes_either_word_look_again_for_good_and_wakes_once() {
    type Happen = fn(&mut Fixture);
    let cases: [(&str, Cause, Happen, Happen); 4] = [
        (
            "its head moved",
            Cause::Head(OTHER.into()),
            |f| pr(f, |pr| pr.head = OTHER.into()),
            |f| {
                let head = f.head();
                pr(f, |pr| pr.head = head)
            },
        ),
        (
            "its base changed",
            Cause::Base("release".into()),
            |f| pr(f, |pr| pr.base = "release".into()),
            |f| pr(f, |pr| pr.base = "main".into()),
        ),
        (
            "review 2 ended",
            Cause::Review(2),
            |f| f.review(VerificationOutcome::Passed),
            |f| change(f, |t| t.verification.as_mut().unwrap().cycle = 1),
        ),
        (
            "the ticket's pull request is now #46",
            Cause::Number(46),
            |f| pr(f, |pr| pr.number = 46),
            |f| pr(f, |pr| pr.number = 45),
        ),
    ];
    for (words, cause, happen, undo) in cases {
        for hold_it in [false, true] {
            let mut f = met();
            match hold_it {
                true => hold(&mut f),
                false => ready(&mut f),
            }
            assert!(sweep(&mut f).is_empty());
            happen(&mut f);
            assert_eq!(causes(&f), std::slice::from_ref(&cause));
            let shown = row(&f);
            assert_eq!(shown.answer, Answer::LookAgain);
            assert!(shown.reason.unwrap().contains(words));
            let was = shown.was.unwrap();
            assert_eq!(was.reason.as_deref(), hold_it.then_some(REASON));
            let sent = sweep(&mut f);
            // A ready word's new head waits for its checks; see below.
            let waits = !hold_it && matches!(cause, Cause::Head(_));
            assert_eq!(sent.len(), usize::from(!waits), "{words}");
            assert!(
                sent.iter()
                    .all(|m| m.contains(words) && !m.contains(REASON))
            );
            // The old facts again make nothing of the old word current.
            let owed = waits || !meets(&f);
            undo(&mut f);
            assert_eq!(answer(&f).0, Answer::LookAgain, "{words}");
            f.host.words.changed();
            let again = sweep(&mut f);
            assert_eq!(again.len(), usize::from(owed), "{words}: {again:?}");
        }
    }
}

#[test]
fn a_running_or_withdrawn_review_is_no_cause() {
    let mut f = met();
    ready(&mut f);
    let ended = f.ticket().verification;
    f.review(VerificationOutcome::Running);
    assert!(causes(&f).is_empty());
    assert_eq!(answer(&f), (Answer::NotYet, "a review is running".into()));
    change(&mut f, |t| t.verification = ended);
    assert_eq!(answer(&f).0, Answer::Ready);
    // A hold set while a review runs, which is then withdrawn.
    change(&mut f, |t| {
        let ended = t.verification.take().unwrap();
        let running = Verification {
            cycle: 2,
            outcome: VerificationOutcome::Running,
            ..ended.clone()
        };
        t.previous_cycles.push(ended);
        t.verification = Some(running);
    });
    hold(&mut f);
    change(&mut f, |t| t.verification = t.previous_cycles.pop());
    assert!(causes(&f).is_empty());
}

#[test]
fn a_ready_words_new_head_waits_to_meet_every_rule_and_wakes_once() {
    let mut f = met();
    ready(&mut f);
    rebase(&mut f, OTHER);
    assert_eq!(answer(&f).0, Answer::LookAgain, "it shows at once");
    assert!(sweep(&mut f).is_empty());
    assert!(f.host.words.due_in_ms().unwrap() > 3_500_000);
    // A newer head takes the waiting one's place.
    rebase(&mut f, THIRD);
    assert!(sweep(&mut f).is_empty());
    assert_eq!(causes(&f), [Cause::Head(THIRD.into())]);
    pr(&mut f, |pr| pr.checks = CheckState::Success);
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("to 2222222"), "{}", sent[0]);
    f.host.words.changed();
    assert!(sweep(&mut f).is_empty(), "once for that head");
    assert_eq!(f.host.words.due_in_ms(), None);
    assert_eq!(answer(&f).0, Answer::LookAgain, "never ready by itself");
    ready(&mut f);
    assert_eq!(answer(&f).0, Answer::Ready);
    assert!(sweep(&mut f).is_empty());

    // A coordinator already awake marks it before its wake: none follows.
    rebase(&mut f, OTHER);
    assert!(sweep(&mut f).is_empty());
    pr(&mut f, |pr| pr.checks = CheckState::Success);
    ready(&mut f);
    assert!(sweep(&mut f).is_empty());
    // Another cause wakes at once and takes the head with it.
    rebase(&mut f, THIRD);
    pr(&mut f, |pr| pr.base = "release".into());
    assert_eq!(sweep(&mut f).len(), 2);
    // A head that moves after that cause was told is again the only one that waits.
    rebase(&mut f, "3333333333333333333333333333333333333333");
    assert!(causes(&f).contains(&Cause::Head("3".repeat(40))));
    assert!(sweep(&mut f).is_empty());
    f.host.words.changed();
    assert!(
        !f.host.sweep_words(),
        "a sweep with nothing new is no change"
    );
}

/// Marks it ready and moves its head to one whose checks fail, having first seen that `ago`.
fn waits_since(ago: i64) -> Fixture {
    let mut f = met();
    ready(&mut f);
    pr(&mut f, |pr| {
        (pr.head, pr.checks) = (OTHER.into(), CheckState::Failure)
    });
    let mut ticket = f.ticket();
    ticket.merge_word.as_mut().unwrap().look_again[0].at = now() - ago;
    f.host.write_ticket(&ticket).unwrap();
    f
}

#[test]
fn a_new_head_that_meets_no_rule_wakes_after_an_hour_by_either_clock_and_over_a_restart() {
    const HOUR: i64 = 3_600_000;
    let mut f = waits_since(HOUR - 60_000);
    // An accepted ticket, whose failed checks wake nobody else.
    change(&mut f, |t| t.state = TicketState::Accepted);
    assert!(sweep(&mut f).is_empty());
    let left = f.host.words.due_in_ms().unwrap();
    assert!((50_000..=60_001).contains(&left), "{left}");
    assert_eq!(sweep(&mut waits_since(HOUR)).len(), 1);

    // Restarted, with the hour over meanwhile.
    let mut f = restart(waits_since(HOUR));
    assert_eq!(sweep(&mut f).len(), 1);
    f = restart(f);
    assert!(sweep(&mut f).is_empty(), "and only once");

    // The clock does not move, but the host has watched for an hour.
    let mut f = waits_since(0);
    assert!(sweep(&mut f).is_empty());
    for seen in f.host.words.seen.values_mut() {
        *seen = seen.checked_sub(HEAD_WAIT).unwrap();
    }
    f.host.words.due = Some(Instant::now());
    assert!(
        !f.host.words.stale.get(),
        "only its own time runs the sweep"
    );
    assert_eq!(sweep(&mut f).len(), 1);

    // Set back while the host runs: its own running time still counts.
    let mut f = waits_since(0);
    assert!(sweep(&mut f).is_empty());
    let mut ticket = f.ticket();
    ticket.merge_word.as_mut().unwrap().look_again[0].at = now() + HOUR * 24;
    f.host.write_ticket(&ticket).unwrap();
    assert!(sweep(&mut f).is_empty());
    // Started with the clock set back before the head was seen: it wakes then.
    let mut f = restart(f);
    assert_eq!(sweep(&mut f).len(), 1);
}

#[test]
fn a_merged_lift_asks_for_a_look_when_it_happens_or_no_longer_can() {
    type End = fn(&mut Fixture, &str);
    let ends: [(&str, Cause, End); 4] = [
        ("allowed-org/app#46 merged", Cause::Lifted(0), |f, id| {
            set_state(f, id, PrState::Merged)
        }),
        ("can no longer happen", Cause::Impossible(0), |f, id| {
            set_state(f, id, PrState::Closed)
        }),
        ("can no longer happen", Cause::Impossible(0), |f, id| {
            // The ticket has another pull request now.
            let mut ticket = f.host.ticket(id).unwrap();
            ticket.pull_request.as_mut().unwrap().number = 99;
            f.host.save_ticket(&ticket).unwrap();
        }),
        ("can no longer happen", Cause::Impossible(0), |f, id| {
            let project = f.host.create_project("Other").unwrap();
            let owner = (f.host.sessions().unwrap().into_iter())
                .find(|s| s.project_id == project.id)
                .unwrap();
            f.host
                .db
                .execute(
                    "UPDATE tickets SET coordinator_id=?2, data=json_set(data,'$.coordinator_id',?2) WHERE id=?1",
                    [id, &owner.id],
                )
                .unwrap();
            f.host.set_archived(&owner.id, true).unwrap();
        }),
    ];
    for (words, cause, end) in ends {
        let mut f = met();
        let other = another(&mut f, "Other", 46, "main");
        let ticket = f.ticket();
        call(
            &mut f,
            held(&ticket, json!([{"merged": "allowed-org/app#46"}])),
        )
        .unwrap();
        sweep(&mut f);
        assert_eq!(answer(&f).0, Answer::Held);
        end(&mut f, &other.id);
        // The crash came after the save and before the sweep.
        let mut f = restart(f);
        let sent = sweep(&mut f);
        let looks: Vec<&String> = sent.iter().filter(|m| m.contains("another look")).collect();
        assert_eq!(looks.len(), 1, "{sent:?}");
        assert!(looks[0].contains(words), "{}", looks[0]);
        assert_eq!(causes(&f), [cause]);
        assert_eq!(answer(&f).0, Answer::LookAgain);
        let mut f = restart(f);
        assert!(!sweep(&mut f).iter().any(|m| m.contains("another look")));
    }
}

#[test]
fn a_recheck_lift_happens_when_a_later_review_passes_on_a_head_that_contains_the_commit() {
    let mut f = met();
    let ticket = f.ticket();
    git(
        &f.repository,
        &["commit", "-q", "--allow-empty", "-m", "elsewhere"],
    );
    let wanted = git(&f.repository, &["rev-parse", "HEAD"]);
    let lifts = json!([{"recheck": ticket.id, "contains": wanted}]);
    call(&mut f, held(&ticket, lifts)).unwrap();
    // A review that passes without it lifts nothing; its ending alone asks for a look.
    f.review(VerificationOutcome::Passed);
    sweep(&mut f);
    assert_eq!(causes(&f), [Cause::Review(2)]);
    let merged = |f: &mut Fixture| {
        let worktree = f.worktree.clone();
        git(&worktree, &["merge", "-q", "-m", "merge", &wanted]);
    };
    merged(&mut f);
    // A blocked one lifts nothing either.
    f.review(VerificationOutcome::Blocked);
    sweep(&mut f);
    assert_eq!(causes(&f), [Cause::Review(3)]);
    f.review(VerificationOutcome::Passed);
    // Two causes, so two wakes, for one turn.
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(causes(&f), [Cause::Review(4), Cause::Lifted(0)]);
    // A lift that happened stays, whatever becomes of the ticket.
    change(&mut f, |t| t.state = TicketState::Accepted);
    assert!(sweep(&mut f).is_empty());

    // Without a commit, the next review that passes; one that runs now counts.
    let mut f = met();
    let other = another(&mut f, "Other", 46, "release");
    let mut running = other.clone();
    let review = running.verification.as_mut().unwrap();
    (review.cycle, review.outcome) = (2, VerificationOutcome::Running);
    f.host.save_ticket(&running).unwrap();
    let ticket = f.ticket();
    call(&mut f, held(&ticket, json!([{"recheck": other.id}]))).unwrap();
    sweep(&mut f);
    assert!(causes(&f).is_empty());
    running.verification.as_mut().unwrap().outcome = VerificationOutcome::Passed;
    // Another review began before the sweep saw that one end.
    let passed = running.verification.take().unwrap();
    running.verification = Some(Verification {
        cycle: 3,
        outcome: VerificationOutcome::Running,
        ..passed.clone()
    });
    running.previous_cycles.push(passed);
    f.host.save_ticket(&running).unwrap();
    sweep(&mut f);
    assert_eq!(causes(&f), [Cause::Lifted(0)]);

    // The ticket is finished without it.
    let mut f = met();
    let mut other = another(&mut f, "Other", 46, "release");
    let ticket = f.ticket();
    call(&mut f, held(&ticket, json!([{"recheck": other.id}]))).unwrap();
    other.state = TicketState::Closed;
    f.host.save_ticket(&other).unwrap();
    sweep(&mut f);
    assert_eq!(causes(&f), [Cause::Impossible(0)]);
}

#[test]
fn the_first_of_several_lifts_asks_and_each_later_one_too() {
    let mut f = met();
    let one = another(&mut f, "One", 46, "release");
    let two = another(&mut f, "Two", 47, "release");
    let ticket = f.ticket();
    let lifts = json!([{"merged": "allowed-org/app#46"}, {"merged": "allowed-org/app#47"}]);
    call(&mut f, held(&ticket, lifts)).unwrap();
    set_state(&f, &two.id, PrState::Merged);
    assert_eq!(sweep(&mut f).len(), 1);
    set_state(&f, &one.id, PrState::Closed);
    assert_eq!(sweep(&mut f).len(), 1);
    assert_eq!(causes(&f), [Cause::Lifted(1), Cause::Impossible(0)]);
    // Neither is looked at again, even when it opened again and merged after all.
    set_state(&f, &one.id, PrState::Merged);
    assert!(sweep(&mut f).is_empty());
    assert_eq!(causes(&f), [Cause::Lifted(1), Cause::Impossible(0)]);
}

#[test]
fn the_causes_stay_bounded_and_each_new_head_of_a_hold_wakes() {
    let mut f = met();
    hold(&mut f);
    for i in 0..30u32 {
        pr(&mut f, |pr| {
            pr.head = format!("{i:040}");
            pr.base = format!("b{i}");
            pr.number = 45;
        });
        assert_eq!(sweep(&mut f).len(), 2);
    }
    assert_eq!(causes(&f).len(), 2);
}

#[test]
fn a_full_queue_delays_the_wake_and_never_the_answer() {
    let mut f = met();
    hold(&mut f);
    sweep(&mut f);
    for i in 0..1024 {
        let to = f.coordinator.id.clone();
        if f.host.send(&format!("fill{i}"), None, &to, "x").is_err() {
            break;
        }
    }
    pr(&mut f, |pr| pr.base = "release".into());
    assert!(sweep(&mut f).is_empty());
    assert_eq!(answer(&f).0, Answer::LookAgain);
    let mut f = restart(f);
    assert!(sweep(&mut f).is_empty(), "still full");
    let emptied = "UPDATE messages SET receipt='processed' WHERE id LIKE 'fill%'";
    f.host.db.execute(emptied, []).unwrap();
    // The next pass retries, without another change.
    f.host.words.changed();
    assert_eq!(sweep(&mut f).len(), 1);
    // The ask for a word waits likewise.
    let mut f = met();
    for i in 0..1024 {
        let to = f.coordinator.id.clone();
        if f.host.send(&format!("fill{i}"), None, &to, "x").is_err() {
            break;
        }
    }
    assert!(sweep(&mut f).is_empty());
    f.host.db.execute(emptied, []).unwrap();
    f.host.words.changed();
    assert_eq!(sweep(&mut f).len(), 1);
}

#[test]
fn it_asks_for_a_word_once_per_head_and_not_after_one_was_given_or_taken_back_there() {
    let mut f = met();
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("Say ready or held for this head"),
        "{}",
        sent[0]
    );
    f.host.words.changed();
    assert!(
        !f.host.sweep_words(),
        "a sweep with nothing new is no change"
    );
    let mut f = restart(f);
    checked(&mut f, None);
    read(&f, &f.ticket(), 0, true);
    assert!(sweep(&mut f).is_empty());
    // A rule that fails and holds again at the same head does not ask again.
    pr(&mut f, |pr| pr.checks = CheckState::Pending);
    sweep(&mut f);
    pr(&mut f, |pr| pr.checks = CheckState::Success);
    assert!(sweep(&mut f).is_empty());
    pr(&mut f, |pr| pr.head = OTHER.into());
    assert!(sweep(&mut f).is_empty(), "the new head has no review");
    change(&mut f, |t| {
        (t.pushed, t.pushed_cycle) = (Some(OTHER.into()), Some(1))
    });
    assert_eq!(sweep(&mut f).len(), 1);

    let mut f = met();
    ready(&mut f);
    let args = args(&f.ticket(), "withdraw");
    assert_eq!(call(&mut f, args).unwrap()["status"], "withdrawn");
    assert_eq!(answer(&f).0, Answer::NotSaid);
    assert!(sweep(&mut f).is_empty());
    assert!(f.ticket().merge_word.is_none());
}

#[test]
fn an_archived_coordinator_gets_no_wake_and_hears_what_happened_once_restored() {
    let mut f = met();
    let coordinator = f.coordinator.id.clone();
    change(&mut f, |t| t.state = TicketState::Accepted);
    f.host.set_archived(&coordinator, true).unwrap();
    checked(&mut f, None);
    assert!(sweep(&mut f).is_empty());
    assert!(rows(&f).is_empty(), "its project is closed");
    f.host.set_archived(&coordinator, false).unwrap();
    assert_eq!(sweep(&mut f).len(), 1);
    hold(&mut f);
    f.host.set_archived(&coordinator, true).unwrap();
    pr(&mut f, |pr| pr.base = "release".into());
    assert!(sweep(&mut f).is_empty());
    f.host.set_archived(&coordinator, false).unwrap();
    assert_eq!(sweep(&mut f).len(), 1);
}

#[test]
fn an_accepted_or_closed_ticket_is_asked_about_marked_and_listed() {
    for state in [TicketState::Accepted, TicketState::Closed] {
        let mut f = met();
        change(&mut f, |t| t.state = state);
        assert_eq!(sweep(&mut f).len(), 1);
        assert_eq!(answer(&f).0, Answer::NotSaid);
        ready(&mut f);
        assert_eq!(answer(&f).0, Answer::Ready);
        pr(&mut f, |pr| pr.base = "release".into());
        assert_eq!(sweep(&mut f).len(), 1);
        assert_eq!(answer(&f).0, Answer::LookAgain);
    }
}

#[test]
fn an_ended_pull_request_is_not_listed_and_one_opened_again_looks_again() {
    for state in [PrState::Closed, PrState::Merged] {
        for hold_it in [false, true] {
            let mut f = met();
            match hold_it {
                true => hold(&mut f),
                false => ready(&mut f),
            }
            pr(&mut f, |pr| pr.state = state);
            assert!(rows(&f).is_empty());
            assert!(sweep(&mut f).is_empty(), "the watcher tells of it");
            let mut f = restart(f);
            pr(&mut f, |pr| pr.state = PrState::Open);
            let sent = sweep(&mut f);
            assert_eq!(sent.len(), 1);
            assert!(sent[0].contains("it was closed or merged"), "{}", sent[0]);
            assert_eq!(answer(&f).0, Answer::LookAgain);
            // Its word can be taken back, also while it is closed.
            pr(&mut f, |pr| pr.state = PrState::Closed);
            let args = args(&f.ticket(), "withdraw");
            call(&mut f, args).unwrap();
            assert!(f.ticket().merge_word.is_none());
        }
    }
}

#[test]
fn a_save_never_drops_revives_or_forges_a_word() {
    let mut f = met();
    let stale = f.ticket();
    hold(&mut f);
    let marked = word(&f);
    f.host.save_ticket(&stale).unwrap();
    assert_eq!(word(&f), marked);
    let mut forged = f.ticket();
    let copy = forged.merge_word.as_mut().unwrap();
    (copy.kind, copy.reason) = (WordKind::Ready, None);
    forged.word_head = None;
    f.host.save_ticket(&forged).unwrap();
    assert_eq!(word(&f), marked);
    assert!(f.ticket().word_head.is_some());
    let holding = f.ticket();
    let args = args(&holding, "withdraw");
    call(&mut f, args).unwrap();
    f.host.save_ticket(&holding).unwrap();
    assert!(f.ticket().merge_word.is_none());
}

#[test]
fn a_stacked_pull_request_is_held_below_its_parent_and_looks_again_when_the_parents_merge_moves_it()
{
    let mut f = met();
    let (owner, parent) = (f.coordinator.id.clone(), f.ticket());
    let created = (f.host)
        .create_stacked_ticket(
            &owner,
            &parent.repository_id,
            "Child",
            "Do",
            Some(&parent.id),
        )
        .unwrap();
    let mut child = f.host.ticket(&created.id).unwrap();
    child.pull_request = parent.pull_request.clone();
    let pr = child.pull_request.as_mut().unwrap();
    (pr.number, pr.base) = (46, parent.branch.clone());
    child.verification = parent.verification.clone();
    f.host.save_ticket(&child).unwrap();
    let child = f.host.ticket(&child.id).unwrap();
    call(&mut f, held(&child, own_recheck(&child))).unwrap();
    let shown = |f: &Fixture| rows(f).into_iter().find(|r| r.number == 46).unwrap();
    assert_eq!(shown(&f).answer, Answer::Held);
    sweep(&mut f);
    set_state(&f, &parent.id, PrState::Merged);
    let mut moved = child.clone();
    moved.pull_request.as_mut().unwrap().base = "main".into();
    f.host.save_ticket(&moved).unwrap();
    assert_eq!(shown(&f).answer, Answer::LookAgain);
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("PR #46") && sent[0].contains("its base changed"));
    // With the parent merged, and only then, it can be marked ready.
    read(&f, &moved, 0, true);
    let ticket = f.host.ticket(&child.id).unwrap();
    assert_eq!(
        call(&mut f, args(&ticket, "ready")).unwrap()["status"],
        "ready"
    );
}

#[test]
fn two_projects_in_one_repository_each_keep_their_own_word() {
    let mut f = met();
    let project = f.host.create_project("Second").unwrap();
    let path = f.repository.to_str().unwrap().to_owned();
    f.host
        .attach_repository(&project.id, &path, "origin/main")
        .unwrap();
    let second = (f.host.sessions().unwrap().into_iter())
        .find(|s| s.project_id == project.id)
        .unwrap();
    let mut other = another(&mut f, "Other", 46, "main");
    other.coordinator_id = second.id.clone();
    let moved = "UPDATE tickets SET coordinator_id=?2 WHERE id=?1";
    f.host.db.execute(moved, [&other.id, &second.id]).unwrap();
    f.host.save_ticket(&other).unwrap();
    hold(&mut f);
    read(&f, &other, 0, true);
    let sent = mark(&mut f.host, &second.id, args(&other, "ready"));
    assert_eq!(sent.unwrap()["status"], "ready");
    let answers: Vec<(String, Answer)> = rows(&f)
        .into_iter()
        .map(|r| (r.project_id, r.answer))
        .collect();
    let first = f.coordinator.project_id.clone();
    assert_eq!(
        answers,
        [(first, Answer::Held), (project.id, Answer::Ready)]
    );
    let error = refused(&mut f, args(&other, "withdraw"));
    assert!(error.starts_with("Only the project coordinator"));
}

#[test]
fn the_reason_is_in_no_event_message_log_or_notification() {
    let mut f = met();
    f.allow("allowed-org");
    let coordinator = f.coordinator.id.clone();
    hold(&mut f);
    pr(&mut f, |pr| pr.base = "release".into());
    sweep(&mut f);
    let ticket = f.ticket.clone();
    let _ = f.host.merge_ticket(&coordinator, &ticket, None, None);
    // Every row of the store but the ticket's own, whatever table it is in.
    let tables: Vec<String> = f
        .host
        .db
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    for table in tables.into_iter().filter(|table| table != "tickets") {
        let mut rows = f
            .host
            .db
            .prepare(&format!("SELECT * FROM \"{table}\""))
            .unwrap();
        let columns = rows.column_count();
        let mut rows = rows.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            for i in 0..columns {
                let text = format!("{:?}", row.get_ref(i).unwrap().as_str_or_null());
                assert!(!text.contains(REASON), "{table}");
            }
        }
    }
    let events: i64 = f
        .host
        .db
        .query_row(
            "SELECT count(*) FROM activity WHERE kind='ticket_marked' AND detail LIKE '%PR #45 held at %'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(events, 1);
    assert!(f.open_items().is_empty(), "a mark asks the human nothing");
}

#[test]
fn a_row_holds_what_it_shows_clipped_with_an_address_built_from_stored_facts() {
    let mut f = met();
    ready(&mut f);
    let head = f.head();
    let read_at = row(&f).read_at.unwrap();
    let said_at = word(&f).at;
    pr(&mut f, |pr| pr.url = "https://evil.example/pull/45".into());
    let shown = serde_json::to_value(row(&f)).unwrap();
    assert_eq!(
        shown,
        json!({"ticket_id": f.ticket, "project_id": f.coordinator.project_id,
            "title": "Fix contrast", "repository": "allowed-org/app", "number": 45,
            "base": "main", "head": head, "url": "https://github.com/allowed-org/app/pull/45",
            "answer": "ready", "said_at": said_at, "read_at": read_at, "review": "passed"})
    );
    change(&mut f, |t| {
        t.title = format!("{}\nsecond line", "é".repeat(300))
    });
    let shown = row(&f);
    assert_eq!(shown.title.chars().count(), TITLE_CHARS + 1);
    assert!(!shown.title.contains('\n'));
    // A name GitHub could not have is in no address.
    let repository = f.host.ticket_repository(&f.ticket()).unwrap();
    let mut github = repository.github.unwrap();
    github.facts.as_mut().unwrap().name_with_owner = "evil.example/x?y/z".into();
    let read = repositories::GitHubRead {
        id: repository.id,
        github: Some(github),
        origin_problem: None,
    };
    let reading = repositories::GitHubReading {
        repositories: vec![read],
        error: None,
    };
    f.host.record_github(reading).unwrap();
    let shown = serde_json::to_value(row(&f)).unwrap();
    assert_eq!((shown.get("url"), shown.get("repository")), (None, None));
}

#[test]
fn thirteen_rows_stay_small() {
    let mut f = met();
    let wanted = elsewhere(&f, "elsewhere");
    let mut largest = 0;
    for (i, kind) in ["ready", "not_yet", "held", "look"].into_iter().enumerate() {
        let number = 100 + i as u64;
        let ticket = another(
            &mut f,
            &format!("Show each reader's place in shared page {i}"),
            number,
            "main",
        );
        read(&f, &ticket, 0, true);
        match kind {
            "ready" => drop(call(&mut f, args(&ticket, "ready")).unwrap()),
            "not_yet" => {
                let mut later = ticket.clone();
                later.pull_request.as_mut().unwrap().checks = CheckState::Pending;
                f.host.save_ticket(&later).unwrap();
            }
            _ => {
                let mut held = held(
                    &ticket,
                    json!([{"merged": "allowed-org/app#45"}, {"recheck": ticket.id, "contains": wanted}]),
                );
                held["reason"] = json!("x".repeat(200));
                call(&mut f, held).unwrap();
            }
        }
        if kind == "look" {
            let mut later = f.host.ticket(&ticket.id).unwrap();
            later.pull_request.as_mut().unwrap().head = OTHER.into();
            f.host.save_ticket(&later).unwrap();
        }
        let shown = rows(&f).into_iter().find(|r| r.number == number).unwrap();
        let bytes = serde_json::to_string(&shown).unwrap().len();
        eprintln!("{kind}: {bytes} bytes");
        largest = largest.max(bytes);
    }
    assert!(largest * 13 <= 11_264, "{largest}");
}

/// How many wakes 13 tickets get in a day in which each is rebased twice, its checks then pass,
/// and its coordinator answers each with `mark`. With `slow`, the checks take over an hour.
fn wakes_a_day(mark: fn(&mut Fixture, &Ticket), slow: bool) -> usize {
    let mut f = met();
    let tickets: Vec<Ticket> = (0..13)
        .map(|i| another(&mut f, &format!("Work {i}"), 100 + i, "main"))
        .collect();
    set_state(&f, &f.ticket.clone(), PrState::Closed);
    for ticket in &tickets {
        read(&f, ticket, 0, true);
    }
    assert_eq!(sweep(&mut f).len(), 13, "once, for the first word");
    for ticket in &tickets {
        mark(&mut f, ticket);
    }
    let mut day = 0;
    for round in 1..=2u32 {
        let head = format!("{round:040}");
        for checks in [CheckState::Pending, CheckState::Success] {
            for ticket in &tickets {
                let mut ticket = f.host.ticket(&ticket.id).unwrap();
                let pr = ticket.pull_request.as_mut().unwrap();
                (pr.head, pr.checks) = (head.clone(), checks);
                (ticket.pushed, ticket.pushed_cycle) = (Some(head.clone()), Some(1));
                f.host.save_ticket(&ticket).unwrap();
                read(&f, &ticket, 0, true);
            }
            day += sweep(&mut f).len();
            for ticket in tickets
                .iter()
                .filter(|_| slow && checks == CheckState::Pending)
            {
                let mut waited = f.host.ticket(&ticket.id).unwrap();
                waited.merge_word.as_mut().unwrap().look_again[0].at = now() - 3_600_000;
                f.host.write_ticket(&waited).unwrap();
            }
            day += sweep(&mut f).len();
        }
        for ticket in &tickets {
            let ticket = f.host.ticket(&ticket.id).unwrap();
            mark(&mut f, &ticket);
        }
    }
    day
}

#[test]
fn a_day_of_thirteen_tickets_rebased_twice_wakes_twice_a_ticket_and_once_more_per_wake_told_early()
{
    let ready = |f: &mut Fixture, ticket: &Ticket| {
        call(f, args(ticket, "ready")).unwrap();
    };
    let held = |f: &mut Fixture, ticket: &Ticket| {
        call(f, held(ticket, own_recheck(ticket))).unwrap();
    };
    assert_eq!(wakes_a_day(ready, false), 26, "as before: told once met");
    assert_eq!(
        wakes_a_day(ready, true),
        52,
        "26 before, told after the hour"
    );
    assert_eq!(wakes_a_day(held, false), 52, "26 before, told at once");
}

/// Moves the PR to a head whose checks run, pushed by the host after its review.
fn rebase(f: &mut Fixture, head: &str) {
    change(f, |t| {
        let pr = t.pull_request.as_mut().unwrap();
        (pr.head, pr.checks) = (head.into(), CheckState::Pending);
        (t.pushed, t.pushed_cycle) = (Some(head.into()), Some(1));
    })
}
fn checks(f: &mut Fixture, state: CheckState) {
    pr(f, |pr| pr.checks = state);
}
fn withdraw(f: &mut Fixture) {
    let args = args(&f.ticket(), "withdraw");
    assert_eq!(call(f, args).unwrap()["status"], "withdrawn");
}
/// The wake for a head that meets every rule, once, whatever its checks do afterwards.
fn wakes_once_when_met(f: &mut Fixture) {
    assert!(sweep(f).is_empty(), "nothing is due before it meets them");
    checks(f, CheckState::Success);
    let sent = sweep(f);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].contains("meets every rule"), "{}", sent[0]);
    never_again(f);
}
fn never_again(f: &mut Fixture) {
    for state in [
        CheckState::Pending,
        CheckState::Failure,
        CheckState::Success,
    ] {
        checks(f, state);
        assert!(sweep(f).is_empty(), "{state:?}");
    }
}
/// The store opened again, and the pull request read again.
fn restarted(f: Fixture) -> Fixture {
    let mut f = restart(f);
    checked(&mut f, None);
    read(&f, &f.ticket(), 0, true);
    f
}

#[test]
fn a_look_told_at_a_head_that_fails_a_rule_wakes_once_when_it_meets_them() {
    for word in [ready as fn(&mut Fixture), hold] {
        let mut f = met();
        word(&mut f);
        checks(&mut f, CheckState::Pending);
        change(&mut f, |t| t.verification.as_mut().unwrap().cycle = 2);
        assert_eq!(sweep(&mut f).len(), 1, "the review's end is told at once");
        assert_eq!(answer(&f).0, Answer::LookAgain);
        wakes_once_when_met(&mut f);
        assert_eq!(answer(&f).0, Answer::LookAgain, "never ready by itself");
    }
}

#[test]
fn a_look_told_at_a_head_that_meets_every_rule_is_its_one_wake() {
    for word in [ready as fn(&mut Fixture), hold] {
        let mut f = met();
        word(&mut f);
        change(&mut f, |t| t.verification.as_mut().unwrap().cycle = 2);
        assert_eq!(sweep(&mut f).len(), 1);
        never_again(&mut f);
    }
    // And so is a later one, after one that was told while a rule failed.
    let mut f = met();
    hold(&mut f);
    rebase(&mut f, OTHER);
    assert_eq!(sweep(&mut f).len(), 1);
    checks(&mut f, CheckState::Success);
    change(&mut f, |t| {
        t.verification.as_mut().unwrap().cycle = 2;
        t.pushed_cycle = Some(2);
    });
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("review 2 ended"), "{}", sent[0]);
    never_again(&mut f);
}

#[test]
fn a_mark_taken_back_at_a_head_that_fails_a_rule_wakes_once_when_it_meets_them() {
    for word in [ready as fn(&mut Fixture), hold] {
        let mut f = met();
        word(&mut f);
        checks(&mut f, CheckState::Pending);
        withdraw(&mut f);
        wakes_once_when_met(&mut f);
        assert_eq!(answer(&f).0, Answer::NotSaid);
    }
    // One that was asked about before its mark is woken once more too.
    let mut f = met();
    assert_eq!(sweep(&mut f).len(), 1);
    hold(&mut f);
    checks(&mut f, CheckState::Pending);
    withdraw(&mut f);
    wakes_once_when_met(&mut f);
    // Taken back while every rule holds, it is not.
    let mut f = met();
    ready(&mut f);
    withdraw(&mut f);
    never_again(&mut f);
    // The next head is asked about as any other.
    rebase(&mut f, OTHER);
    wakes_once_when_met(&mut f);
    // Nor while a mark stands.
    let mut f = met();
    checks(&mut f, CheckState::Pending);
    hold(&mut f);
    never_again(&mut f);
}

#[test]
fn a_look_told_and_then_taken_back_wakes_once_for_both() {
    // Taken back before the head meets the rules.
    let mut f = met();
    hold(&mut f);
    rebase(&mut f, OTHER);
    assert_eq!(sweep(&mut f).len(), 1);
    withdraw(&mut f);
    wakes_once_when_met(&mut f);
    // After its wake.
    let mut f = met();
    hold(&mut f);
    rebase(&mut f, OTHER);
    assert_eq!(sweep(&mut f).len(), 1);
    checks(&mut f, CheckState::Success);
    assert_eq!(sweep(&mut f).len(), 1);
    checks(&mut f, CheckState::Pending);
    withdraw(&mut f);
    never_again(&mut f);
    // The next head is asked about as any other.
    rebase(&mut f, THIRD);
    wakes_once_when_met(&mut f);
}

#[test]
fn each_mark_at_a_head_has_a_wake_of_its_own() {
    let mut f = met();
    for cycle in 2..4 {
        checks(&mut f, CheckState::Pending);
        hold(&mut f);
        change(&mut f, |t| t.verification.as_mut().unwrap().cycle = cycle);
        assert_eq!(sweep(&mut f).len(), 1);
        wakes_once_when_met(&mut f);
        // A second cause at that head is told, with no second wake for the head.
        checks(&mut f, CheckState::Pending);
        let base = f.ticket().pull_request.unwrap().base;
        pr(&mut f, |pr| pr.base = "release".into());
        assert_eq!(sweep(&mut f).len(), 1);
        pr(&mut f, |pr| pr.base = base);
        checks(&mut f, CheckState::Success);
        assert!(!f.host.sweep_words(), "nothing is sent again");
        never_again(&mut f);
    }
}

#[test]
fn each_head_a_mark_looks_at_has_a_wake_of_its_own() {
    let mut f = met();
    hold(&mut f);
    for head in [OTHER, THIRD] {
        rebase(&mut f, head);
        assert_eq!(sweep(&mut f).len(), 1);
        wakes_once_when_met(&mut f);
    }
}

#[test]
fn a_review_that_ends_while_a_ready_marks_head_waits_is_told_with_it_and_wakes_once_more() {
    let mut f = met();
    ready(&mut f);
    rebase(&mut f, OTHER);
    assert!(sweep(&mut f).is_empty());
    change(&mut f, |t| {
        t.verification.as_mut().unwrap().cycle = 2;
        t.pushed_cycle = Some(2);
    });
    assert_eq!(
        sweep(&mut f).len(),
        2,
        "the head and the review, in one turn"
    );
    wakes_once_when_met(&mut f);
}

#[test]
fn a_head_told_after_its_hour_wakes_once_more_when_it_meets_every_rule() {
    let mut f = met();
    ready(&mut f);
    rebase(&mut f, OTHER);
    assert!(sweep(&mut f).is_empty());
    let mut waited = f.ticket();
    waited.merge_word.as_mut().unwrap().look_again[0].at = now() - 3_600_000;
    f.host.write_ticket(&waited).unwrap();
    assert_eq!(sweep(&mut f).len(), 1);
    wakes_once_when_met(&mut f);
}

#[test]
fn a_push_in_between_moves_the_wake_to_the_new_head() {
    for taken_back in [false, true] {
        let mut f = met();
        ready(&mut f);
        rebase(&mut f, OTHER);
        change(&mut f, |t| {
            t.verification.as_mut().unwrap().cycle = 2;
            t.pushed_cycle = Some(2);
        });
        assert_eq!(sweep(&mut f).len(), 2);
        if taken_back {
            withdraw(&mut f);
        }
        // The keeper rebases it before it met them.
        change(&mut f, |t| {
            t.pull_request.as_mut().unwrap().head = THIRD.into();
            t.pushed = Some(THIRD.into());
        });
        assert!(sweep(&mut f).is_empty(), "a new head waits");
        checks(&mut f, CheckState::Success);
        let sent = sweep(&mut f);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert!(sent[0].contains("2222222"), "{}", sent[0]);
        never_again(&mut f);
    }
}

#[test]
fn the_wake_for_a_met_head_survives_a_restart_and_a_full_queue() {
    for taken_back in [false, true] {
        let mut f = met();
        hold(&mut f);
        rebase(&mut f, OTHER);
        assert_eq!(sweep(&mut f).len(), 1);
        if taken_back {
            withdraw(&mut f);
        }
        let mut f = restarted(f);
        assert!(sweep(&mut f).is_empty());
        let coordinator = f.coordinator.id.clone();
        for i in 0..1024 {
            let sent = f.host.send(&format!("fill{i}"), None, &coordinator, "x");
            if sent.is_err() {
                break;
            }
        }
        checks(&mut f, CheckState::Success);
        assert!(sweep(&mut f).is_empty(), "the queue is full");
        let mut f = restarted(f);
        assert!(sweep(&mut f).is_empty(), "still full");
        let emptied = "UPDATE messages SET receipt='processed' WHERE id LIKE 'fill%'";
        f.host.db.execute(emptied, []).unwrap();
        f.host.words.pass_ended();
        assert_eq!(sweep(&mut f).len(), 1);
        let mut f = restarted(f);
        never_again(&mut f);
    }
}

#[test]
fn a_look_that_a_full_queue_held_back_until_the_head_met_the_rules_is_its_one_wake() {
    let mut f = met();
    hold(&mut f);
    let coordinator = f.coordinator.id.clone();
    for i in 0..1024 {
        let sent = f.host.send(&format!("fill{i}"), None, &coordinator, "x");
        if sent.is_err() {
            break;
        }
    }
    rebase(&mut f, OTHER);
    assert!(sweep(&mut f).is_empty());
    assert!(!word(&f).wake_when_met, "it was not told");
    checks(&mut f, CheckState::Success);
    let emptied = "UPDATE messages SET receipt='processed' WHERE id LIKE 'fill%'";
    f.host.db.execute(emptied, []).unwrap();
    f.host.words.pass_ended();
    assert_eq!(sweep(&mut f).len(), 1);
    never_again(&mut f);
}

#[test]
fn a_mark_set_again_owes_nothing_for_the_one_before() {
    let mut f = met();
    hold(&mut f);
    rebase(&mut f, OTHER);
    assert_eq!(sweep(&mut f).len(), 1);
    hold(&mut f);
    never_again(&mut f);
}

/// A commit of the ticket's repository that its branch does not have.
fn elsewhere(f: &Fixture, message: &str) -> String {
    let commit = ["commit", "-q", "--allow-empty", "-m", message];
    git(&f.repository, &commit);
    git(&f.repository, &["rev-parse", "HEAD"])
}

#[test]
fn a_lift_field_of_the_wrong_type_or_two_kinds_in_one_lift_refuses_the_whole_call() {
    let mut f = met();
    another(&mut f, "Other", 46, "release");
    let ticket = f.ticket();
    let good = json!({"recheck": ticket.id});
    let wrong = [
        json!(5),
        json!([OTHER]),
        json!({"a": OTHER}),
        json!(true),
        Value::Null,
    ];
    let mut bad = vec![
        json!({"merged": "allowed-org/app#46", "recheck": ticket.id}),
        json!({"merged": "allowed-org/app#46", "contains": OTHER}),
        json!({"contains": OTHER}),
        json!({}),
    ];
    for value in &wrong {
        bad.push(value.clone());
        bad.push(json!({"merged": value}));
        bad.push(json!({"recheck": value}));
        bad.push(json!({"recheck": ticket.id, "contains": value}));
        bad.push(json!({"recheck": ticket.id, "merged": value}));
        bad.push(json!({"merged": "allowed-org/app#46", "recheck": value}));
        bad.push(json!({"merged": "allowed-org/app#46", "contains": value}));
        bad.push(json!({"recheck": ticket.id, "hand_check": value}));
    }
    for lift in bad {
        for lifts in [json!([lift]), json!([good, lift])] {
            let error = refused(&mut f, held(&ticket, lifts));
            assert!(
                error.ends_with("Nothing was marked") || error.contains("A lift takes"),
                "{lift}: {error}"
            );
        }
    }
    assert!(f.ticket().merge_word.is_none());
}

#[test]
fn a_reason_with_any_hidden_character_is_refused() {
    let mut f = met();
    let ticket = f.ticket();
    for hidden in [
        0xad, 0x600, 0x605, 0x61c, 0x6dd, 0x70f, 0x890, 0x891, 0x8e2, 0x115f, 0x1160, 0x180b,
        0x180e, 0x180f, 0x200b, 0x200f, 0x2028, 0x202e, 0x2060, 0x206f, 0x3164, 0xfe00, 0xfe0f,
        0xfeff, 0xffa0, 0xfff9, 0xfffb, 0x110bd, 0x110cd, 0x13430, 0x1343f, 0x1bca0, 0x1bca3,
        0x1d173, 0x1d17a, 0xe0001, 0xe0020, 0xe0041, 0xe007f, 0xe0100, 0xe01ef,
    ] {
        let mut args = held(&ticket, own_recheck(&ticket));
        args["reason"] = json!(format!("It {} waits", char::from_u32(hidden).unwrap()));
        let error = refused(&mut f, args);
        assert!(
            error.contains("invisible or direction characters"),
            "{hidden:x}: {error}"
        );
    }
    let mut args = held(&ticket, own_recheck(&ticket));
    args["reason"] = json!("Größe, 日本語, עברית and 👍 wait");
    call(&mut f, args).unwrap();
}

#[test]
fn rule_1_needs_an_open_pull_request() {
    for state in [PrState::Closed, PrState::Merged] {
        let mut f = met();
        pr(&mut f, |pr| pr.state = state);
        let args = args(&f.ticket(), "ready");
        let error = refused(&mut f, args);
        assert!(error.contains("rule 1, it is not open"), "{error}");
    }
}

#[test]
fn a_rows_waiver_is_clipped() {
    let mut f = met();
    change(&mut f, |t| {
        t.verification.as_mut().unwrap().outcome = VerificationOutcome::Blocked;
        t.waiver = Some("w".repeat(300));
    });
    assert_eq!(row(&f).waiver.unwrap().chars().count(), 201);
}

#[test]
fn a_commit_this_mac_does_not_have_is_refused_and_so_is_a_call_git_did_not_answer() {
    let mut f = met();
    let ticket = f.ticket();
    let tree = git(&f.repository, &["rev-parse", "HEAD^{tree}"]);
    for unknown in [OTHER.to_owned(), tree] {
        let lifts = json!([{"recheck": ticket.id, "contains": unknown}]);
        let error = refused(&mut f, held(&ticket, lifts));
        assert!(error.contains("not a commit this Mac has"), "{error}");
    }
    // A ticket no review of which passed asks only whether the commit is there.
    change(&mut f, |t| t.verification = None);
    let lifts = json!([{"recheck": ticket.id, "contains": OTHER}]);
    let error = refused(&mut f, held(&ticket, lifts));
    assert!(error.contains("not a commit this Mac has"), "{error}");
    let wanted = elsewhere(&f, "elsewhere");
    let args = held(&ticket, json!([{"recheck": ticket.id, "contains": wanted}]));
    let caller = f.coordinator.id.clone();
    for answers in [
        Default::default(),
        ancestry::unanswered(&f.host.mark_questions(&caller, &args)),
    ] {
        let error = f.host.mark_ticket(&caller, &args, &answers).unwrap_err();
        assert!(
            format!("{error:#}").contains("call mark_ticket again"),
            "{error:#}"
        );
    }
    assert!(f.ticket().merge_word.is_none());
    call(&mut f, args).unwrap();
}

#[test]
fn a_re_check_that_passed_before_the_latest_review_is_refused_too() {
    let mut f = met();
    let wanted = f.head();
    let mut args = held(&f.ticket(), own_recheck(&f.ticket()));
    args["lifts"][0]["contains"] = json!(wanted);
    let passed = f.ticket().verification.unwrap();
    for outcome in [
        VerificationOutcome::Blocked,
        VerificationOutcome::Running,
        VerificationOutcome::Passed,
    ] {
        // The latest is of a head without the commit, or did not pass.
        change(&mut f, |t| {
            t.previous_cycles = vec![passed.clone()];
            let latest = t.verification.as_mut().unwrap();
            (latest.cycle, latest.outcome) = (2, outcome);
        });
        let error = refused(&mut f, args.clone());
        assert!(error.contains("already passed on a head"), "{error}");
    }
    // An earlier one that did not pass, or whose head Git no longer has, refuses nothing.
    for blocked in [true, false] {
        change(&mut f, |t| {
            let mut earlier = passed.clone();
            match blocked {
                true => earlier.outcome = VerificationOutcome::Blocked,
                false => gone(&mut earlier),
            }
            t.previous_cycles = vec![earlier];
            t.verification.as_mut().unwrap().outcome = VerificationOutcome::Blocked;
        });
        call(&mut f, args.clone()).unwrap();
    }
}
fn gone(review: &mut Verification) {
    let head = review.verified_commit().unwrap().to_owned();
    let changed = serde_json::to_string(review).unwrap().replace(&head, OTHER);
    *review = serde_json::from_str(&changed).unwrap();
    assert_eq!(review.verified_commit(), Some(OTHER));
}

#[test]
fn a_commit_that_becomes_unknown_lifts_nothing_and_is_asked_again_only_once_objects_change() {
    let mut f = met();
    let ticket = f.ticket();
    let wanted = elsewhere(&f, "elsewhere");
    let lifts = json!([{"recheck": ticket.id, "contains": wanted}]);
    call(&mut f, held(&ticket, lifts)).unwrap();
    let object = f
        .repository
        .join(".git/objects")
        .join(&wanted[..2])
        .join(&wanted[2..]);
    let kept = f.home.path().join("kept");
    fs::rename(&object, &kept).unwrap();
    f.review(VerificationOutcome::Passed);
    f.host.sweep_words();
    assert_eq!(ask_git(&mut f), 1);
    for _ in 0..3 {
        f.host.words.pass_ended();
        f.host.sweep_words();
        assert_eq!(ask_git(&mut f), 0, "unknown, and nothing changed");
    }
    assert_eq!(causes(&f), [Cause::Review(2)], "it lifts nothing and stays");
    fs::rename(&kept, &object).unwrap();
    f.host.words.changed();
    f.host.sweep_words();
    assert_eq!(ask_git(&mut f), 1);
    // It is known again, and not in the head: nothing more is asked.
    f.host.sweep_words();
    assert_eq!(ask_git(&mut f), 0);
    elsewhere(&f, "more");
    f.host.words.changed();
    f.host.sweep_words();
    assert_eq!(ask_git(&mut f), 0, "a known answer never changes");
    assert_eq!(causes(&f), [Cause::Review(2)]);
    // Once the ticket is finished, it can no longer happen.
    change(&mut f, |t| t.state = TicketState::Closed);
    sweep(&mut f);
    assert_eq!(causes(&f), [Cause::Review(2), Cause::Impossible(0)]);
}

#[test]
fn git_that_gave_no_answer_is_asked_again_after_the_next_pass_and_ends_no_wait() {
    let mut f = met();
    let ticket = f.ticket();
    let wanted = elsewhere(&f, "elsewhere");
    call(
        &mut f,
        held(&ticket, json!([{"recheck": ticket.id, "contains": wanted}])),
    )
    .unwrap();
    f.review(VerificationOutcome::Passed);
    change(&mut f, |t| t.state = TicketState::Accepted);
    f.host.sweep_words();
    let asked = f.host.words.take_questions();
    assert_eq!(asked.len(), 1);
    // While Git is asked, nothing else is.
    f.host.words.changed();
    f.host.sweep_words();
    assert!(f.host.words.take_questions().is_empty());
    let broken: publish::GitTool = std::sync::Arc::new(|_, _| bail!("no git"));
    let answers = ancestry::ask(&asked, &broken);
    assert_eq!(answers, ancestry::unanswered(&asked));
    f.host.words.answered(answers);
    f.host.sweep_words();
    f.host.words.changed();
    f.host.sweep_words();
    assert_eq!(ask_git(&mut f), 0);
    assert_eq!(
        causes(&f),
        [Cause::Review(2)],
        "the finished ticket's lift still waits"
    );
    f.host.words.pass_ended();
    f.host.sweep_words();
    assert_eq!(ask_git(&mut f), 1);
}

#[test]
fn a_hold_hears_of_a_merge_that_ended_its_own_mark_and_an_ended_mark_loses_no_lift() {
    let mut f = met();
    let other = another(&mut f, "Other", 46, "main");
    call(&mut f, held(&other, own_recheck(&other))).unwrap();
    let ticket = f.ticket();
    call(
        &mut f,
        held(&ticket, json!([{"merged": "allowed-org/app#46"}])),
    )
    .unwrap();
    // What #45 waits for merges, with a mark of its own.
    set_state(&f, &other.id, PrState::Merged);
    assert_eq!(sweep(&mut f).len(), 1);
    assert_eq!(causes(&f), [Cause::Lifted(0)]);
    // #45's own lift happens while it is closed, and is told once it opens again.
    let mut f = met();
    let other = another(&mut f, "Other", 46, "release");
    let ticket = f.ticket();
    call(
        &mut f,
        held(&ticket, json!([{"merged": "allowed-org/app#46"}])),
    )
    .unwrap();
    pr(&mut f, |pr| pr.state = PrState::Closed);
    set_state(&f, &other.id, PrState::Merged);
    assert!(sweep(&mut f).is_empty());
    pr(&mut f, |pr| pr.state = PrState::Open);
    assert_eq!(sweep(&mut f).len(), 2);
    assert_eq!(causes(&f), [Cause::Ended, Cause::Lifted(0)]);
}

#[test]
fn a_sweep_reads_only_open_pull_requests_through_the_index_and_asks_git_nothing() {
    let mut f = met();
    let waits_for = another(&mut f, "Waited for", 900, "release");
    let template = f.ticket();
    let mark = |f: &mut Fixture, n: u64, state: PrState| {
        let mut ticket = template.clone();
        ticket.id = format!("t{n}");
        ticket.brief = "b".repeat(30_000);
        let pr = ticket.pull_request.as_mut().unwrap();
        (pr.number, pr.state, pr.base) = (n, state, "release".into());
        let mut word: MergeWord = serde_json::from_value(json!({"id": format!("w{n}"),
            "kind": "held", "number": n, "head": pr.head, "base": pr.base, "reason": REASON,
            "at": 1, "cycle": 1}))
        .unwrap();
        word.lifts = vec![Lift::Recheck {
            ticket: waits_for.id.clone(),
            after_cycle: 1,
            contains: Some(OTHER.into()),
        }];
        ticket.merge_word = Some(word);
        (f.host.db)
            .execute(
                "INSERT INTO tickets(id,coordinator_id,data) VALUES(?1,?2,?3)",
                params![ticket.id, ticket.coordinator_id, encode(&ticket).unwrap()],
            )
            .unwrap();
    };
    for n in 1000..1200 {
        mark(&mut f, n, PrState::Merged);
    }
    for n in 1200..1213 {
        mark(&mut f, n, PrState::Open);
    }
    // A merged row that is no ticket would fail the sweep that decoded it.
    let broken = "UPDATE tickets SET data=json_remove(data,'$.title') WHERE id='t1000'";
    f.host.db.execute(broken, []).unwrap();
    let mut passed = f.host.ticket(&waits_for.id).unwrap();
    passed.verification.as_mut().unwrap().cycle = 2;
    f.host.save_ticket(&passed).unwrap();
    f.host.sweep_words();
    assert_eq!(
        f.host.words.take_questions().len(),
        1,
        "one commit in one head"
    );
    let started = Instant::now();
    for _ in 0..20 {
        f.host.words.changed();
        f.host.sweep_words();
    }
    eprintln!("a sweep: {:?}", started.elapsed() / 20);
    // Git's answer, to come, is all that an open one's lift waits for.
    f.host.words.answered(Default::default());
    let changed = "UPDATE tickets SET data=json_remove(data,'$.merge_word.lifts') WHERE id='t1200'";
    f.host.db.execute(changed, []).unwrap();
    for sql in [
        "SELECT data FROM tickets WHERE json_extract(data,'$.pull_request.state')='open'",
        "SELECT data FROM tickets t WHERE json_extract(t.data,'$.pull_request.number')=5",
    ] {
        let plan: String = (f.host.db)
            .query_row(&format!("EXPLAIN QUERY PLAN {sql}"), [], |r| r.get(3))
            .unwrap();
        assert!(plan.contains("USING INDEX tickets_pull_request"), "{plan}");
    }
    // What a sweep records leaves the rest of the row as it was.
    let mut finished = f.host.ticket(&waits_for.id).unwrap();
    finished.state = TicketState::Closed;
    finished.verification.as_mut().unwrap().outcome = VerificationOutcome::Blocked;
    f.host.save_ticket(&finished).unwrap();
    f.host.sweep_words();
    let swept = f.host.ticket("t1201").unwrap();
    let looks = swept.merge_word.unwrap().look_again;
    assert_eq!(looks[0].cause, Cause::Impossible(0));
    assert_eq!(swept.brief.len(), 30_000);
}

mod compatibility;
mod hand_checks;
mod v0_27_0;
