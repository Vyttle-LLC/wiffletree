use super::*;
use crate::behaviors::{ALWAYS_ASK, PUBLISHING};
use crate::publish::tests::{Fixture, fixture, git, restart, watch_open_pr};
use crate::publish::{self, Outcome, StepResult};
use workspace_core::cascade::{LayerValues, Scope};

/// The one item that waits, with its card.
fn item(f: &Fixture) -> Attention {
    let items = f.host.snapshot().unwrap().attention;
    let items: Vec<Attention> = items.into_iter().filter(|i| i.is_permission()).collect();
    assert_eq!(items.len(), 1, "{items:?}");
    items.into_iter().next().unwrap()
}
fn card(f: &Fixture) -> Card {
    *item(f).card.expect("the item has a card")
}
fn shows(f: &Fixture, sentence: &str) -> bool {
    serde_json::to_string(&card(f)).unwrap().contains(sentence)
}
/// Resolves the item as a client does. Nothing acts on it yet.
fn resolve(f: &mut Fixture, answer: &str, revision: Option<&str>) -> Result<Value> {
    let id = item(f).id;
    f.host.execute(Command::ResolveAttention {
        id,
        answer: answer.into(),
        revision: revision.map(Into::into),
    })
}
/// Approves the card as it is drawn now, and returns the step it starts.
fn approve(f: &mut Fixture) -> Option<publish::Job> {
    let (id, revision) = (item(f).id, card(f).revision);
    resolve(f, "approved", Some(&revision)).unwrap();
    f.host.answer_publish(&id, true).unwrap()
}
fn request(f: &Fixture) -> PublishRequest {
    f.ticket().publishing.expect("a request")
}
/// How the running step ended, without Git or GitHub.
fn ended(f: &mut Fixture, result: StepResult) -> Option<publish::Job> {
    let outcome = Outcome {
        ticket_id: f.ticket.clone(),
        request_id: request(f).id,
        github: None,
        result,
    };
    f.host.record_published(outcome).unwrap()
}
fn pushed(f: &mut Fixture) -> Option<publish::Job> {
    ended(f, StepResult::Pushed { already: false })
}
fn publish(f: &mut Fixture) -> Option<publish::Job> {
    let caller = f.implementer.id.clone();
    f.publish(&caller).unwrap().1
}
fn always_ask(f: &mut Fixture, always: bool) {
    let behaviors = match always {
        true => [(PUBLISHING.to_owned(), ALWAYS_ASK.to_owned())].into(),
        false => Default::default(),
    };
    let values = LayerValues {
        behaviors,
        additions: String::new(),
    };
    f.host.set_layer_values(&Scope::Workspace, values).unwrap();
}
fn disallow(f: &mut Fixture) {
    f.host.set_owner_allowed("allowed-org", false).unwrap();
}
fn with_pr(f: &mut Fixture, state: PrState, base: &str) {
    let mut pr = watch_open_pr(f, 45);
    (pr.state, pr.base) = (state, base.into());
    let mut ticket = f.ticket();
    ticket.pull_request = Some(pr);
    f.host.save_ticket(&ticket).unwrap();
}
/// The notes that something approved did not happen.
fn notes(f: &Fixture) -> Vec<Attention> {
    let items = f.host.snapshot().unwrap().attention;
    (items.into_iter())
        .filter(|item| item.operation_id.starts_with(APPROVAL_ENDED))
        .collect()
}
/// The one note's ask, why and cause.
fn note(f: &Fixture) -> (String, String, String) {
    let notes = notes(f);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let card = notes[0].card.clone().unwrap();
    let CardEntry::Words { text, by, .. } = card.body[1].clone() else {
        panic!("{:?}", card.body);
    };
    assert_eq!(by, By::Tools);
    (card.ask, card.why.unwrap(), text.unwrap())
}
const CHANGED: &str = "You approved it, but it changed before Wiffletree could do it.";
const REFUSED: &str = "You approved it, but Git or GitHub refused it.";
const STOPPED: &str = "You approved it, but it was stopped, and may or may not have happened.";

#[test]
fn a_waiting_publish_has_a_card_and_its_prompt_stays_as_it_was() {
    let mut f = fixture();
    publish(&mut f);
    let item = item(&f);
    assert_eq!(
        card(&f).ask,
        "Push this ticket’s branch to allowed-org/app?"
    );
    assert_eq!(request(&f).ask, Some(PublishAsk::NotAllowed));
    assert!(
        item.prompt
            .starts_with("Push this branch to allowed-org/app?\nRepository: "),
        "{}",
        item.prompt
    );
    let counts = request(&f).counts.unwrap();
    assert_eq!((counts.commits, counts.files, counts.insertions), (2, 2, 2));
    assert!(!counts.since_push);
    // The stored item has none: it is made for each snapshot.
    let stored = f.open_items().remove(0);
    assert_eq!(stored.card, None);
    // Nor do the events, and nothing in it is a secret.
    let events: String = (f.host)
        .activity(&f.coordinator.project_id, None, 100)
        .unwrap()
        .into_iter()
        .map(|activity| activity.detail)
        .collect();
    assert!(!events.contains("Push this ticket"), "{events}");
    let json = serde_json::to_string(&card(&f)).unwrap();
    assert!(!json.contains(&request(&f).push_url));
    assert!(!json.contains(f.home.path().to_str().unwrap()));
}

#[test]
fn the_numbers_are_since_the_last_push_where_it_is_part_of_the_commit() {
    let mut f = fixture();
    let mut ticket = f.ticket();
    ticket.pushed = Some(git(&f.worktree, &["rev-parse", "HEAD~1"]));
    f.host.save_ticket(&ticket).unwrap();
    with_pr(&mut f, PrState::Open, "main");
    publish(&mut f);
    assert!(shows(&f, "1 commit, 1 file since the last push."));
}

#[test]
fn an_approval_names_the_card_that_was_read_or_resolves_nothing() {
    let mut f = fixture();
    publish(&mut f);
    let read = card(&f).revision;
    // Changed between the read and the answer.
    let mut ticket = f.ticket();
    ticket.title = "Another".into();
    f.host.save_ticket(&ticket).unwrap();
    for stale in [read.as_str(), "", "x"] {
        let refused = resolve(&mut f, "approved", Some(stale)).unwrap_err();
        assert_eq!(format!("{refused:#}"), CHANGED_SINCE_READ);
        assert_eq!(item(&f).answer, None, "nothing was resolved");
        assert!(request(&f).waiting.is_some());
    }
    // The card as it is now is taken, and only once.
    let now = card(&f).revision;
    let id = item(&f).id;
    resolve(&mut f, "approved", Some(&now)).unwrap();
    let again = f.host.execute(Command::ResolveAttention {
        id,
        answer: "approved".into(),
        revision: Some(now),
    });
    assert!(format!("{:#}", again.unwrap_err()).contains("already resolved"));
}

#[test]
fn a_denial_is_never_refused_and_an_old_app_answers_as_before() {
    for (answer, revision) in [
        ("denied", Some("stale")),
        ("denied", None),
        ("approved", None),
    ] {
        let mut f = fixture();
        publish(&mut f);
        let id = item(&f).id;
        resolve(&mut f, answer, revision).unwrap();
        let step = f.host.answer_publish(&id, answer == "approved").unwrap();
        assert_eq!(step.is_some(), answer == "approved");
        assert!(notes(&f).is_empty(), "a denial leaves no note");
    }
}

#[test]
fn an_approval_of_a_card_that_cannot_approve_is_refused() {
    // A newer review started.
    let mut f = fixture();
    publish(&mut f);
    f.review(VerificationOutcome::Passed);
    assert!(shows(&f, "A newer review started."));
    assert!(!card(&f).can_approve());
    let revision = card(&f).revision;
    let refused = resolve(&mut f, "approved", Some(&revision)).unwrap_err();
    assert_eq!(format!("{refused:#}"), CHANGED_SINCE_READ);
    // An old app's answer is taken, refused by the host's own check, and the human hears it.
    let id = item(&f).id;
    resolve(&mut f, "approved", None).unwrap();
    assert!(f.host.answer_publish(&id, true).unwrap().is_none());
    let (ask, why, cause) = note(&f);
    assert_eq!(ask, "Nothing was pushed in allowed-org/app");
    assert_eq!(why, CHANGED);
    assert!(
        cause.contains("the ticket's latest review is now cycle 2"),
        "{cause}"
    );

    // A request raised before reasons were stored has no card, and is answered as before.
    let mut f = fixture();
    publish(&mut f);
    let mut ticket = f.ticket();
    ticket.publishing.as_mut().unwrap().ask = None;
    f.host.save_ticket(&ticket).unwrap();
    assert_eq!(item(&f).card, None);
    assert!(resolve(&mut f, "approved", Some("any")).is_err());
    let id = item(&f).id;
    resolve(&mut f, "approved", None).unwrap();
    assert!(f.host.answer_publish(&id, true).unwrap().is_some());
}

#[test]
fn a_revision_is_only_asked_of_approvals() {
    let mut f = fixture();
    let coordinator = f.coordinator.id.clone();
    let question = (f.host)
        .request_attention(&coordinator, "local", "q1", "Which?", &[])
        .unwrap();
    let answer = Command::ResolveAttention {
        id: question.id,
        answer: "approved".into(),
        revision: Some("any".into()),
    };
    f.host.execute(answer).unwrap();
}

/// An owner allowed, denied, or the Publishing Behavior changed while an item waits changes
/// what is drawn, and never what its answer covers.
#[test]
fn the_reason_is_frozen_with_the_item() {
    type Change = fn(&mut Fixture);
    let nothing: Change = |_| {};
    let allow: Change = |f| f.allow("allowed-org");
    let deny: Change = disallow;
    let ask: Change = |f| always_ask(f, true);
    let allow_and_stop_asking: Change = |f| {
        f.allow("allowed-org");
        always_ask(f, false);
    };
    // Its last part: whether the open step then waits for its own answer.
    type Case<'a> = (
        &'a str,
        VerificationOutcome,
        Change,
        PublishAsk,
        // Each change, and what it adds to the card: `None` leaves the card as it was.
        &'a [(Change, Option<&'a str>)],
        bool,
    );
    let cases: [Case; 4] = [
        (
            "not allowed",
            VerificationOutcome::Passed,
            nothing,
            PublishAsk::NotAllowed,
            &[
                (nothing, None),
                (allow, Some("This wouldn’t ask now.")),
                (ask, None),
            ],
            true,
        ),
        (
            "not allowed, and the review ended blocked",
            VerificationOutcome::Blocked,
            nothing,
            PublishAsk::NotAllowed,
            &[
                (nothing, None),
                (allow, Some("The review ended blocked.")),
                (ask, None),
            ],
            true,
        ),
        (
            "always ask",
            VerificationOutcome::Passed,
            |f| {
                f.allow("allowed-org");
                always_ask(f, true);
            },
            PublishAsk::AlwaysAsk,
            &[
                (nothing, None),
                (allow_and_stop_asking, Some("This wouldn’t ask now.")),
                (deny, Some("isn’t an owner you let Wiffletree publish to")),
            ],
            true,
        ),
        (
            "blocked",
            VerificationOutcome::Blocked,
            allow,
            PublishAsk::BlockedReview,
            &[
                (nothing, None),
                (ask, Some("Publishing is set to “Always ask first” here.")),
            ],
            false,
        ),
    ];
    for (name, outcome, before, frozen, changes, asks_again) in cases {
        for (change, drawn) in changes {
            let mut f = fixture();
            if outcome == VerificationOutcome::Blocked {
                f.review(outcome);
            }
            before(&mut f);
            assert!(publish(&mut f).is_none(), "{name}");
            let promised = shows(&f, "You’re asked again before a pull request opens.");
            assert_eq!(promised, asks_again, "{name}");
            let read = card(&f);
            change(&mut f);
            assert_eq!(request(&f).ask, Some(frozen), "{name}");
            match drawn {
                Some(drawn) => assert!(shows(&f, drawn), "{name}: {drawn}"),
                None => assert_eq!(card(&f), read, "{name}"),
            }
            // A reason is said once, as why it asks or as what came since.
            let json = serde_json::to_string(&card(&f)).unwrap();
            for reason in ["isn’t an owner you let", "Publishing is set to"] {
                assert!(json.matches(reason).count() <= 1, "{name}: {json}");
            }
            // And only while it is so.
            let always = f.host.always_asks_before_publishing(&f.ticket()).unwrap();
            assert!(
                always || !json.contains("Publishing is set to"),
                "{name}: {json}"
            );
            let drawn = drawn.unwrap_or("nothing");
            assert_eq!(
                shows(&f, "You’re asked again before a pull request opens."),
                promised,
                "{name}: what the button does stays"
            );
            assert!(approve(&mut f).is_some(), "{name}: the push runs");
            let next = pushed(&mut f);
            assert_eq!(next.is_none(), asks_again, "{name}: {drawn}");
            assert_eq!(request(&f).waiting.is_some(), asks_again, "{name}: {drawn}");
        }
    }
}

#[test]
fn a_promised_question_is_asked_though_nothing_asks_any_more() {
    let mut f = fixture();
    publish(&mut f);
    approve(&mut f).unwrap();
    f.allow("allowed-org");
    assert!(pushed(&mut f).is_none());
    assert_eq!(request(&f).ask, Some(PublishAsk::NotAllowed));
    let card = card(&f);
    assert_eq!(
        card.why.as_deref(),
        Some("You approved the push; opening is a separate step.")
    );
    assert!(shows(&f, "This wouldn’t ask now."));
    assert!(
        item(&f).prompt.contains("allowed-org is an allowed owner"),
        "the text says what is true now: {}",
        item(&f).prompt
    );
    assert!(approve(&mut f).is_some());
    // The same for an edit after a push.
    let mut f = fixture();
    with_pr(&mut f, PrState::Open, "main");
    publish(&mut f);
    assert!(shows(
        &f,
        "You’re asked again before its title and description change."
    ));
    approve(&mut f).unwrap();
    f.allow("allowed-org");
    assert!(pushed(&mut f).is_none());
    assert_eq!(request(&f).step, PublishStep::EditPullRequest);
}

#[test]
fn a_later_step_with_another_reason_asks_with_that_reason() {
    // Not allowed for the push, then allowed while the review is blocked.
    let mut f = fixture();
    f.review(VerificationOutcome::Blocked);
    publish(&mut f);
    f.allow("allowed-org");
    approve(&mut f).unwrap();
    assert!(!request(&f).blocked_review_approved);
    assert!(pushed(&mut f).is_none());
    assert_eq!(request(&f).ask, Some(PublishAsk::BlockedReview));
    assert!(shows(&f, "Publish anyway"));
    assert!(shows(
        &f,
        "opens a pull request into main. Nothing is merged."
    ));
    assert!(!shows(&f, "pushes "), "the push is done");
    assert!(approve(&mut f).is_some());
    // Blocked for the push, then not allowed: its answer covers no step that asks for that.
    let mut f = fixture();
    f.review(VerificationOutcome::Blocked);
    f.allow("allowed-org");
    publish(&mut f);
    disallow(&mut f);
    approve(&mut f).unwrap();
    assert!(pushed(&mut f).is_none());
    assert_eq!(request(&f).ask, Some(PublishAsk::NotAllowed));
    // The same, allowed again before the push ended: the Mac's card said the open is separate.
    let mut f = fixture();
    f.review(VerificationOutcome::Blocked);
    f.allow("allowed-org");
    publish(&mut f);
    disallow(&mut f);
    let id = item(&f).id;
    resolve(&mut f, "approved", None).unwrap();
    f.host.answer_publish(&id, true).unwrap().unwrap();
    f.allow("allowed-org");
    assert!(pushed(&mut f).is_none(), "it asks again");
    assert_eq!(request(&f).ask, Some(PublishAsk::BlockedReview));
}

/// Every answer, against what it would have covered before reasons were frozen: never more.
#[test]
fn an_answer_never_covers_more_than_before() {
    for blocked in [false, true] {
        for before in 0..4 {
            for now in 0..4 {
                let rules = |f: &mut Fixture, rules: usize| {
                    f.host
                        .set_owner_allowed("allowed-org", rules & 1 != 0)
                        .unwrap();
                    always_ask(f, rules & 2 != 0);
                };
                let mut f = fixture();
                if blocked {
                    f.review(VerificationOutcome::Blocked);
                }
                rules(&mut f, before);
                publish(&mut f);
                if request(&f).waiting.is_none() {
                    continue;
                }
                rules(&mut f, now);
                let repository = f.host.ticket_repository(&f.ticket()).unwrap();
                let allowed = f.host.settings().allowed_owners;
                let asked = publish_ask(&f.ticket(), &request(&f), &repository, &allowed);
                let id = item(&f).id;
                resolve(&mut f, "approved", None).unwrap();
                f.host.answer_publish(&id, true).unwrap().unwrap();
                let covered = request(&f).blocked_review_approved;
                let case = format!("blocked: {blocked}, {before} then {now}");
                assert!(
                    !covered || asked == Some(PublishAsk::BlockedReview),
                    "{case}"
                );
            }
        }
    }
}

#[test]
fn the_change_the_earlier_pull_request_merged_is_worked_out_when_asked() {
    for (state, head, same) in [
        (PrState::Merged, true, true),
        (PrState::Merged, false, false),
        (PrState::Closed, true, false),
    ] {
        let mut f = fixture();
        f.allow("allowed-org");
        with_pr(&mut f, state, "tide-client");
        if !head {
            let mut ticket = f.ticket();
            ticket.pull_request.as_mut().unwrap().head = "another".into();
            f.host.save_ticket(&ticket).unwrap();
        }
        publish(&mut f).expect("the push does not ask");
        assert!(pushed(&mut f).is_none());
        assert_eq!(request(&f).ask, Some(PublishAsk::EndedPullRequest));
        assert_eq!(request(&f).same_as_ended, same.then_some(45));
        assert_eq!(shows(&f, "It’s the same change #45 merged."), same);
        // Frozen: another pull request read later neither makes it up nor takes its number.
        let mut ticket = f.ticket();
        let verified = git(&f.worktree, &["rev-parse", "HEAD"]);
        let later = ticket.pull_request.as_mut().unwrap();
        (later.head, later.number, later.state) = (verified, 50, PrState::Merged);
        f.host.save_ticket(&ticket).unwrap();
        assert_eq!(shows(&f, "It’s the same change #45 merged."), same);
        assert!(!shows(&f, "the same change #50"));
    }
}

/// A waiver recorded at the review cap stops covering its commits once the cap is raised, and
/// the publish's check then finds commits that no review checked and no waiver names.
#[test]
fn commits_no_review_checked_are_said_without_a_waiver_too() {
    let mut f = fixture();
    let unreviewed = f.commit("c.txt", "three\n");
    let mut ticket = f.ticket();
    ticket.waiver = Some(format!("Only {unreviewed}"));
    ticket.waived_commits = vec![unreviewed.clone()];
    f.host.save_ticket(&ticket).unwrap();
    with_pr(&mut f, PrState::Merged, "tide-client");
    let verified = f.ticket().verification.unwrap();
    let mut ticket = f.ticket();
    ticket.pull_request.as_mut().unwrap().head = verified.verified_commit().unwrap().into();
    f.host.save_ticket(&ticket).unwrap();
    publish(&mut f);
    assert_eq!(
        request(&f).waived,
        None,
        "below the cap no waiver covers it"
    );
    let said = "Review passed, except 1 commit no review checked.";
    for _ in ["push", "open"] {
        assert!(shows(&f, said));
        assert!(!shows(&f, "Review passed for this change."));
        assert!(!shows(&f, "the same change"));
        assert!(shows(&f, short_sha(&unreviewed)));
        if request(&f).step == PublishStep::Push {
            approve(&mut f).unwrap();
            pushed(&mut f);
        }
    }
    assert_eq!(request(&f).step, PublishStep::OpenPullRequest);
    assert_eq!(request(&f).same_as_ended, None);
}

#[test]
fn a_title_and_description_are_marked_as_their_callers() {
    for (caller, by) in [
        ("implementer", "implementer"),
        ("coordinator", "coordinator"),
        ("keeper", "agent"),
        ("gone", "agent"),
    ] {
        let mut f = fixture();
        publish(&mut f);
        approve(&mut f).unwrap();
        pushed(&mut f);
        let ticket = f.ticket();
        let other = (f.host)
            .assign_ticket(&ticket.id, Role::Tester, Provider::Claude, "Do", None)
            .unwrap();
        let mut ticket = f.ticket();
        ticket.publishing.as_mut().unwrap().caller = match caller {
            "implementer" => f.implementer.id.clone(),
            "coordinator" => f.coordinator.id.clone(),
            "keeper" => other.id,
            _ => "gone".into(),
        };
        f.host.save_ticket(&ticket).unwrap();
        let card = serde_json::to_value(card(&f)).unwrap();
        assert_eq!(card["read"]["by"], by, "{caller}");
        assert_eq!(card["body"][1]["from"], "publishing.title");
        assert_eq!(card["body"][1]["by"], by, "{caller}");
    }
}

/// A look that could not compare the changes is made again, and until then the card says
/// nothing of them.
#[test]
fn a_look_that_could_not_compare_is_made_again() {
    let mut f = fixture();
    publish(&mut f);
    let read = card(&f).revision;
    let base = git(&f.worktree, &["rev-parse", "refs/remotes/origin/main"]);
    let gone = ["update-ref", "-d", "refs/remotes/origin/main"];
    let back = ["update-ref", "refs/remotes/origin/main", base.as_str()];
    f.commit("c.txt", "three\n");
    git(&f.repository, &gone);
    assert!(!look_now(&mut f, BRANCHES_REFRESH_MS));
    assert_eq!(card(&f).revision, read);
    git(&f.repository, &back);
    assert!(look_now(&mut f, 2 * BRANCHES_REFRESH_MS));
    assert!(!card(&f).can_approve());
    // The head moves on, and cannot be compared: what was known of another head is not kept.
    f.commit("d.txt", "four\n");
    git(&f.repository, &gone);
    assert!(look_now(&mut f, 3 * BRANCHES_REFRESH_MS));
    assert_eq!(card(&f).revision, read);
    git(&f.repository, &back);
    assert!(look_now(&mut f, 4 * BRANCHES_REFRESH_MS));
    assert!(shows(&f, "The branch changed since this was asked."));
}

#[test]
fn a_command_that_never_started_sent_nothing() {
    let never = crate::runtime::gh_answer(Path::new("/nonexistent"), &["pr"])
        .err()
        .unwrap();
    let mut f = fixture();
    publish(&mut f);
    let request = request(&f);
    let end = |error| publish::unanswered(&request, error);
    assert!(matches!(end(&never), StepResult::Failed(_)));
    let late = anyhow::anyhow!("Git query timed out");
    assert!(matches!(end(&late), StepResult::Unfinished(_)));
}

/// A step that stopped, and a `gh pr create` that succeeded and named no pull request, may have
/// reached GitHub: the human and the agent are both told that it isn't known.
#[test]
fn a_step_whose_end_is_not_known_is_never_told_as_refused() {
    let told = |f: &Fixture| publish::tests::results(&f.host).pop().unwrap().1;
    for step in ["push", "open", "open without a URL", "edit"] {
        let mut f = fixture();
        if step == "edit" {
            with_pr(&mut f, PrState::Open, "main");
        }
        publish(&mut f);
        let mut job = approve(&mut f).unwrap();
        if step != "push" {
            pushed(&mut f);
            job = approve(&mut f).unwrap();
        }
        let outcome = match step {
            "open without a URL" => {
                let gh = |_: &Path, args: &[&str]| {
                    let output = match args[..2] {
                        ["api", "graphql"] => json!({"data": {"r0":
                            {"nameWithOwner": "allowed-org/app", "isFork": false,
                            "visibility": "PRIVATE", "parent": null,
                            "owner": {"__typename": "Organization"}}}})
                        .to_string(),
                        ["pr", "create"] => "Creating pull request\n".into(),
                        _ => panic!("no other gh command runs: {args:?}"),
                    };
                    Ok(crate::runtime::GhAnswer {
                        status: crate::publish::tests::exit(0),
                        output,
                        error: String::new(),
                    })
                };
                let tools = publish::Tools {
                    gh: std::sync::Arc::new(gh),
                    git: std::sync::Arc::new(|_, args| panic!("no git runs: {args:?}")),
                };
                publish::run(&job, &tools)
            }
            _ => publish::stopped(&job),
        };
        f.host.record_published(outcome).unwrap();
        let (ask, why, cause) = note(&f);
        assert!(
            ask.starts_with("It isn’t known whether anything was"),
            "{ask}"
        );
        assert_eq!(why, STOPPED);
        let said = told(&f);
        assert!(said.starts_with(&cause), "{said}");
        assert!(said.contains("may or may not have"), "{said}");
        assert!(!said.contains("Nothing was") && !said.contains("no pull request was opened"));
    }
}

/// The numbers are only for the card: a list of files over the bound, or one Git cannot make,
/// leaves them out and refuses nothing.
#[test]
fn numbers_that_cannot_be_read_refuse_no_publish() {
    let f = fixture();
    let size = |bound| {
        let head = f.head();
        publish::commit_size(&f.worktree, "origin/main", None, &head, bound).unwrap()
    };
    let (text, counts) = size(crate::runtime::OUTPUT_BOUND);
    assert_eq!(text, "2 commits · 2 files changed, 2 insertions(+)");
    assert_eq!(counts.unwrap().files, 2);
    assert_eq!(size(4), (text, None));

    // Such a request has its card, without a size.
    let mut f = fixture();
    f.review(VerificationOutcome::Blocked);
    f.allow("allowed-org");
    publish(&mut f);
    let mut ticket = f.ticket();
    ticket.publishing.as_mut().unwrap().counts = None;
    f.host.save_ticket(&ticket).unwrap();
    assert!(card(&f).can_approve());
    assert!(!shows(&f, "2 commits"));
    assert!(approve(&mut f).is_some());
}

/// What the agent is told when `git push`, `gh pr create` or `gh pr edit` could not start, word
/// for word. No Git or GitHub runs.
#[test]
fn the_agent_is_told_that_a_command_that_never_started_sent_nothing() {
    let cases = [
        ("push", "Nothing was pushed."),
        (
            "create",
            "The branch was pushed at {commit}; no pull request was opened.",
        ),
        (
            "edit",
            "GitHub's branch is at {commit}; PR #45's title and description were not changed.",
        ),
    ];
    for (fails, sent) in cases {
        let mut f = fixture();
        f.allow("allowed-org");
        if fails == "edit" {
            with_pr(&mut f, PrState::Open, "main");
        }
        let never = |args: &[&str]| crate::runtime::gh_answer(Path::new("/nonexistent"), args);
        let gh = move |_: &Path, args: &[&str]| match args[..2] {
            ["api", "graphql"] => Ok(crate::runtime::GhAnswer {
                status: crate::publish::tests::exit(0),
                output: json!({"data": {"r0": {"nameWithOwner": "allowed-org/app",
                    "isFork": false, "visibility": "PRIVATE", "parent": null,
                    "owner": {"__typename": "Organization"}}}})
                .to_string(),
                error: String::new(),
            }),
            ["pr", what] if what == fails => never(args),
            _ => panic!("no other gh command runs: {args:?}"),
        };
        let git = move |_: &Path, args: &[&str]| match args[0] {
            "push" if fails == "push" => Err(never(args).err().unwrap()),
            "push" | "ls-remote" => Ok(crate::runtime::GitAnswer {
                status: crate::publish::tests::exit(0),
                output: String::new(),
                error: String::new(),
            }),
            _ => panic!("no other git command runs: {args:?}"),
        };
        let tools = publish::Tools {
            gh: std::sync::Arc::new(gh),
            git: std::sync::Arc::new(git),
        };
        let mut step = publish(&mut f);
        let commit = request(&f).commit;
        while let Some(job) = step {
            step = (f.host.record_published(publish::run(&job, &tools))).unwrap();
        }
        let why = never(&["pr"]).err().unwrap();
        assert_eq!(
            publish::tests::results(&f.host).pop().unwrap().1,
            format!(
                "Publishing {} to allowed-org/app failed: {why:#}. {}",
                f.ticket().branch,
                sent.replace("{commit}", short_sha(&commit))
            ),
            "{fails}"
        );
    }
}

fn stored(f: &Fixture, table: &str, id: &str) -> Value {
    let sql = format!("SELECT data FROM {table} WHERE id=?1");
    let data: String = f.host.db.query_row(&sql, [id], |r| r.get(0)).unwrap();
    serde_json::from_str(&data).unwrap()
}
fn store(f: &Fixture, table: &str, value: &Value) {
    let sql = format!("UPDATE {table} SET data=?2 WHERE id=?1");
    let id = value["id"].as_str().unwrap();
    f.host
        .db
        .execute(&sql, params![id, value.to_string()])
        .unwrap();
}

/// A reason only a newer release knows, in each place one is stored.
#[test]
fn a_reason_of_a_newer_release_leaves_the_ticket_readable_and_is_read_strictly() {
    let made_up = [json!("later"), json!({"later": {"n": 1}}), json!(7)];
    for reason in &made_up {
        let mut f = fixture();
        f.review(VerificationOutcome::Blocked);
        f.allow("allowed-org");
        publish(&mut f);
        // The rules of now would let one answer cover every step, and so would the request.
        let id = f.ticket.clone();
        let mut newer = stored(&f, "tickets", &id);
        newer["publishing"]["ask"] = reason.clone();
        newer["publishing"]["blocked_review_approved"] = json!(true);
        store(&f, "tickets", &newer);
        let f = restart(f);
        assert_eq!(request(&f).ask, Some(PublishAsk::Unknown));
        assert_eq!(item(&f).card, None);
        assert!(!item(&f).prompt.is_empty());
        // Saved again, the reason is an unknown one and all else is as it was.
        f.host.save_ticket(&f.ticket()).unwrap();
        newer["publishing"]["ask"] = json!("unknown");
        assert_eq!(stored(&f, "tickets", &id), newer);
        assert_eq!(
            restart(f).ticket().publishing.unwrap().ask,
            Some(PublishAsk::Unknown)
        );
    }
    // What its answer covers: the step, never the next one, whatever the rules are by then.
    for blocked in [false, true] {
        for now in 0..4 {
            for set in [false, true] {
                let mut f = fixture();
                if blocked {
                    f.review(VerificationOutcome::Blocked);
                }
                publish(&mut f);
                let mut ticket = f.ticket();
                let waiting = ticket.publishing.as_mut().unwrap();
                waiting.ask = Some(PublishAsk::Unknown);
                waiting.blocked_review_approved = set;
                f.host.save_ticket(&ticket).unwrap();
                f.host
                    .set_owner_allowed("allowed-org", now & 1 != 0)
                    .unwrap();
                always_ask(&mut f, now & 2 != 0);
                let id = item(&f).id;
                assert!(resolve(&mut f, "approved", Some("any")).is_err());
                resolve(&mut f, "approved", None).unwrap();
                assert!(f.host.answer_publish(&id, true).unwrap().is_some());
                assert_eq!(request(&f).blocked_review_approved, set);
                assert!(pushed(&mut f).is_none(), "blocked {blocked}, {now}, {set}");
                assert_eq!(request(&f).step, PublishStep::OpenPullRequest);
                let again = item(&f).id;
                resolve(&mut f, "approved", None).unwrap();
                assert!(f.host.answer_publish(&again, true).unwrap().is_some());
            }
        }
    }
    // Asked again by the agent meanwhile, it waits and is not waived.
    let mut f = fixture();
    publish(&mut f);
    f.allow("allowed-org");
    let mut ticket = f.ticket();
    ticket.publishing.as_mut().unwrap().ask = Some(PublishAsk::Unknown);
    f.host.save_ticket(&ticket).unwrap();
    let caller = f.implementer.id.clone();
    let (status, step) = f.publish(&caller).unwrap();
    assert!(step.is_none());
    assert_eq!(status["status"], "waiting_for_human");
    assert_eq!(status["reason"], "a newer Wiffletree asked the human first");
}

#[test]
fn a_moves_reason_of_a_newer_release_leaves_its_ticket_readable() {
    let mut f = fixture();
    let id = crate::retarget::tests::asked_to_main(&mut f);
    let ticket = f.ticket.clone();
    let mut newer = stored(&f, "tickets", &ticket);
    newer["retargeting"]["ask"] = json!("later");
    store(&f, "tickets", &newer);
    let mut f = restart(f);
    assert_eq!(item(&f).card, None);
    f.host.save_ticket(&f.ticket()).unwrap();
    newer["retargeting"]["ask"] = json!("unknown");
    assert_eq!(stored(&f, "tickets", &ticket), newer);
    resolve(&mut f, "approved", None).unwrap();
    assert!(f.host.answer_retarget(&id, true).unwrap().is_some());
}

#[test]
fn a_notes_card_of_a_newer_release_is_still_the_hosts_note() {
    let mut f = fixture();
    publish(&mut f);
    approve(&mut f).unwrap();
    ended(&mut f, StepResult::Failed("hook".into()));
    let note = notes(&f).remove(0);
    let mut newer = stored(&f, "attention", &note.id);
    newer["card"]["kind"] = json!("later");
    newer["card"]["body"] = json!([{"tone": "later", "text": "T"},
        {"by": "later", "label": "L", "text": "W"}, {"picture": "later"},
        {"by": {"later": 1}, "label": "L", "text": "X"}]);
    store(&f, "attention", &newer);
    let mut f = restart(f);
    let read = notes(&f).remove(0);
    assert!(is_check_in(&read) && !is_question(&read));
    let card = serde_json::to_value(read.card.as_ref().unwrap()).unwrap();
    assert_eq!(card["kind"], "unknown");
    assert_eq!(
        card["body"],
        json!([{"tone": "unknown", "text": "T"}, {"by": "agent", "label": "L", "text": "W"},
            {"by": "agent", "label": "L", "text": "X"}])
    );
    // The snapshot too, as another machine's app reads it.
    let sent = serde_json::to_value(f.host.snapshot().unwrap()).unwrap();
    let shown: Snapshot = serde_json::from_value(sent).unwrap();
    assert!(shown.attention.contains(&read));
    f.host
        .execute(Command::DismissAttention {
            id: note.id.clone(),
        })
        .unwrap();
    let saved = stored(&f, "attention", &note.id);
    assert_eq!(saved["card"]["ask"], newer["card"]["ask"]);
    assert_eq!(saved["prompt"], newer["prompt"]);
}

/// An item as v0.27.0 stores an `ask_user` whose id an agent chose under the note's prefix.
fn asked_on_v0_27_0(f: &Fixture, request: &str) -> String {
    let operation = format!("{APPROVAL_ENDED}{request}");
    let item = json!({"id": "q-v0-27-0", "project_id": f.coordinator.project_id,
        "session_id": f.coordinator.id, "host": "local", "operation_id": operation,
        "prompt": "Nothing was pushed in allowed-org/app\nYou approved it.",
        "options": ["OK"], "answer": null});
    f.host
        .db
        .execute(
            "INSERT INTO attention VALUES (?1,?2,?3,?4,?5)",
            params![
                "q-v0-27-0",
                f.coordinator.project_id,
                f.coordinator.id,
                operation,
                item.to_string()
            ],
        )
        .unwrap();
    operation
}

#[test]
fn an_agents_question_under_the_notes_prefix_is_a_question() {
    let asked = || {
        let f = fixture();
        let operation = asked_on_v0_27_0(&f, "x");
        (restart(f), operation)
    };
    // Listed as the coordinator's own question.
    let (f, operation) = asked();
    let read = notes(&f).remove(0);
    assert!(is_question(&read) && !is_check_in(&read));
    assert_eq!(read.card, None);
    let open = f.host.open_questions(&f.coordinator).unwrap();
    assert_eq!(open.len(), 1);
    let context = f.host.agent_context(&f.coordinator.id).unwrap();
    assert_eq!(
        context["open_questions"][0]["operation_id"],
        operation.as_str()
    );
    // Answered, dismissed, and closed by its coordinator.
    let (mut f, _) = asked();
    let answer = Command::ResolveAttention {
        id: read.id.clone(),
        answer: "OK".into(),
        revision: None,
    };
    f.host.execute(answer).unwrap();
    assert!(notes(&f).is_empty());
    let (mut f, _) = asked();
    (f.host.execute(Command::DismissAttention {
        id: read.id.clone(),
    }))
    .unwrap();
    assert!(notes(&f).is_empty());
    let (mut f, operation) = asked();
    let coordinator = f.coordinator.id.clone();
    let closing = json!({"request_id": operation, "resolution": "done"});
    (f.host.agent_tool(&coordinator, "close_question", closing)).unwrap();
    assert!(notes(&f).is_empty());
}

#[test]
fn an_agents_question_does_not_stand_in_the_notes_place() {
    let mut f = fixture();
    publish(&mut f);
    let id = request(&f).id;
    asked_on_v0_27_0(&f, &id);
    approve(&mut f).unwrap();
    ended(&mut f, StepResult::Failed("hook".into()));
    let notes = notes(&f);
    assert_eq!(notes.len(), 2);
    let hosts: Vec<_> = notes.iter().filter(|item| is_check_in(item)).collect();
    assert_eq!(hosts.len(), 1);
    assert!(
        hosts[0]
            .operation_id
            .starts_with(&format!("{APPROVAL_ENDED}{id}:"))
    );
    assert!(hosts[0].card.is_some());
}

/// No tool an agent has stores a card, whatever arguments it gives.
#[test]
fn no_agent_can_store_a_card() {
    let mut f = fixture();
    publish(&mut f);
    let card = serde_json::to_value(card(&f)).unwrap();
    let coordinator = f.coordinator.id.clone();
    let asked = json!({"request_id": "q1", "question": "Q?", "card": card,
        "options": [serde_json::to_string(&card).unwrap().chars().take(150).collect::<String>()]});
    (f.host.agent_tool(&coordinator, "ask_user", asked)).unwrap();
    let reserved =
        json!({"request_id": format!("{APPROVAL_ENDED}x"), "question": "Q?", "card": card});
    assert!(
        f.host
            .agent_tool(&coordinator, "ask_user", reserved)
            .is_err()
    );
    let folder = f.home.path().join("other");
    fs::create_dir_all(&folder).unwrap();
    git(&folder, &["init", "-q", "-b", "main"]);
    git(&folder, &["commit", "-q", "--allow-empty", "-m", "start"]);
    let mut wanted =
        json!({"repository": fs::canonicalize(&folder).unwrap(), "reason": "R", "card": card});
    let refused = (f.host).agent_tool(&coordinator, "request_repository", wanted.clone());
    assert!(format!("{:#}", refused.unwrap_err()).contains("not card"));
    wanted.as_object_mut().unwrap().remove("card");
    (f.host
        .agent_tool(&coordinator, "request_repository", wanted))
    .unwrap();
    let mut items = f.host.db.prepare("SELECT data FROM attention").unwrap();
    let items: Vec<String> = (items.query_map([], |r| r.get(0)).unwrap())
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(items.len(), 3);
    for item in items {
        let item: Value = serde_json::from_str(&item).unwrap();
        assert!(item.get("card").is_none(), "{item}");
    }
}

fn look_now(f: &mut Fixture, at: i64) -> bool {
    let checks = f.host.branches_due(at).unwrap();
    let looks = look(&checks);
    f.host.record_branches(looks)
}

#[test]
fn a_branch_with_other_changes_loses_the_button_and_the_same_patch_keeps_it() {
    let mut f = fixture();
    publish(&mut f);
    let read = card(&f).revision;
    assert!(!look_now(&mut f, 0), "the head is the request's commit");
    assert_eq!(card(&f).revision, read);
    // The same patch at another commit.
    git(&f.worktree, &["commit", "-q", "--amend", "-m", "reworded"]);
    assert!(!look_now(&mut f, BRANCHES_REFRESH_MS));
    assert_eq!(
        card(&f).revision,
        read,
        "the frozen commit is still what is sent"
    );
    // Other changes.
    f.commit("c.txt", "three\n");
    assert!(look_now(&mut f, 2 * BRANCHES_REFRESH_MS));
    assert!(shows(&f, "The branch changed since this was asked."));
    assert!(!card(&f).can_approve());
    assert!(resolve(&mut f, "approved", Some(&read)).is_err());
    let now = card(&f).revision;
    assert!(resolve(&mut f, "approved", Some(&now)).is_err());
    // Back at the reviewed changes, it can be approved again.
    git(&f.worktree, &["reset", "-q", "--hard", "HEAD~1"]);
    assert!(look_now(&mut f, 3 * BRANCHES_REFRESH_MS));
    assert_eq!(card(&f).revision, read);
    resolve(&mut f, "approved", Some(&read)).unwrap();
}

#[test]
fn only_other_changes_take_the_button_away() {
    let at = BRANCHES_REFRESH_MS;
    // Another branch checked out, at a commit with the same changes: no approved sentence.
    let mut f = fixture();
    publish(&mut f);
    git(&f.worktree, &["checkout", "-q", "-b", "elsewhere"]);
    git(&f.worktree, &["commit", "-q", "--amend", "-m", "reworded"]);
    assert!(!look_now(&mut f, at));
    assert!(card(&f).can_approve());
    let id = item(&f).id;
    resolve(&mut f, "approved", None).unwrap();
    assert!(f.host.answer_publish(&id, true).unwrap().is_none());
    let (_, why, cause) = note(&f);
    assert_eq!(why, CHANGED);
    assert!(cause.contains("not the ticket's branch"), "{cause}");
}

#[test]
fn branches_are_looked_at_once_in_each_interval_and_never_while_nothing_waits() {
    let mut f = fixture();
    assert!(f.host.branches_due(0).unwrap().is_empty(), "nothing waits");
    publish(&mut f);
    assert!(
        f.host
            .branches_due(BRANCHES_REFRESH_MS - 1)
            .unwrap()
            .is_empty()
    );
    let checks = f.host.branches_due(BRANCHES_REFRESH_MS).unwrap();
    assert_eq!(checks.len(), 1);
    // None starts while one runs, and one that stopped leaves what was known.
    assert!(
        f.host
            .branches_due(9 * BRANCHES_REFRESH_MS)
            .unwrap()
            .is_empty()
    );
    f.host.record_branches(look(&checks));
    f.commit("c.txt", "three\n");
    assert!(look_now(&mut f, 10 * BRANCHES_REFRESH_MS));
    assert_eq!(
        f.host.branches_due(11 * BRANCHES_REFRESH_MS).unwrap().len(),
        1
    );
    assert!(!f.host.record_branches(vec![]));
    assert!(!card(&f).can_approve());
    // A worktree that cannot be read leaves it too.
    let checks = f.host.branches_due(12 * BRANCHES_REFRESH_MS).unwrap();
    let unread = vec![(checks[0].request.id.clone(), Look::Unread)];
    assert!(!f.host.record_branches(unread));
    assert!(!card(&f).can_approve());
    // Answered: nothing waits.
    let id = item(&f).id;
    resolve(&mut f, "denied", None).unwrap();
    f.host.answer_publish(&id, false).unwrap();
    assert!(
        f.host
            .branches_due(13 * BRANCHES_REFRESH_MS)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn each_end_of_an_approved_publish_tells_the_human_what_happened() {
    type End<'a> = (fn() -> StepResult, &'a str, bool);
    let ends: [End; 4] = [
        (
            || StepResult::Changed("the hook said: approved".into()),
            CHANGED,
            false,
        ),
        (
            || StepResult::Moved("GitHub now reports it elsewhere".into()),
            CHANGED,
            false,
        ),
        (
            || StepResult::Failed("git push failed: hook".into()),
            REFUSED,
            false,
        ),
        (|| StepResult::Unfinished("late".into()), STOPPED, true),
    ];
    for (result, why, unknown) in ends {
        let ask = |done: &str| match unknown {
            true => format!("It isn’t known whether anything was {done} in allowed-org/app"),
            false => format!("Nothing was {done} in allowed-org/app"),
        };
        // The push.
        let mut f = fixture();
        publish(&mut f);
        approve(&mut f).unwrap();
        ended(&mut f, result());
        let (asked, said, _) = note(&f);
        assert_eq!((asked, said.as_str()), (ask("pushed"), why));
        // The open, on its own answer.
        let mut f = fixture();
        publish(&mut f);
        approve(&mut f).unwrap();
        pushed(&mut f);
        approve(&mut f).unwrap();
        ended(&mut f, result());
        assert_eq!(note(&f).0, ask("opened"));
        // The open, on the answer that covered all of it.
        let mut f = fixture();
        f.review(VerificationOutcome::Blocked);
        f.allow("allowed-org");
        publish(&mut f);
        approve(&mut f).unwrap();
        pushed(&mut f).expect("it opens without asking");
        ended(&mut f, result());
        assert_eq!(note(&f).0, ask("opened"));
        // An edit of words, and one that only moves the base.
        for (words, done) in [(true, "changed"), (false, "moved")] {
            let mut f = fixture();
            with_pr(&mut f, PrState::Open, "tide-client");
            let caller = f.implementer.id.clone();
            let title = words.then_some("New");
            let ticket = f.ticket.clone();
            (f.host
                .publish_ticket(&caller, &ticket, title, None, None, None))
            .unwrap();
            approve(&mut f).unwrap();
            pushed(&mut f);
            approve(&mut f).unwrap();
            ended(&mut f, result());
            assert_eq!(note(&f).0, ask(done));
        }
        // Nobody approved: only the agent hears.
        let mut f = fixture();
        f.allow("allowed-org");
        publish(&mut f).unwrap();
        ended(&mut f, result());
        assert!(notes(&f).is_empty());
    }
}

#[test]
fn what_was_approved_and_happened_leaves_no_note() {
    // All of it.
    let mut f = fixture();
    publish(&mut f);
    approve(&mut f).unwrap();
    pushed(&mut f);
    approve(&mut f).unwrap();
    ended(
        &mut f,
        StepResult::Opened("https://github.com/a/b/pull/9".into()),
    );
    assert!(notes(&f).is_empty());
    // The approved push happened, and the open's own check fails before it asks.
    let mut f = fixture();
    publish(&mut f);
    approve(&mut f).unwrap();
    f.commit("c.txt", "three\n");
    pushed(&mut f);
    assert!(f.ticket().publishing.is_none());
    assert!(notes(&f).is_empty());
    // A waiting item that is withdrawn was never approved.
    let mut f = fixture();
    publish(&mut f);
    let mut ticket = f.ticket();
    f.host.withdraw_request(&mut ticket, "a test").unwrap();
    assert!(notes(&f).is_empty());
}

#[test]
fn an_approval_the_hosts_stop_cut_short_may_have_happened() {
    // The step was running.
    let mut f = fixture();
    publish(&mut f);
    approve(&mut f).unwrap();
    let f = restart(f);
    let (ask, why, _) = note(&f);
    assert_eq!(
        ask,
        "It isn’t known whether anything was pushed in allowed-org/app"
    );
    assert_eq!(why, STOPPED);
    // Answered and not acted on yet: approved, and denied.
    for (answer, told) in [("approved", 1), ("denied", 0)] {
        let mut f = fixture();
        publish(&mut f);
        resolve(&mut f, answer, None).unwrap();
        let f = restart(f);
        assert_eq!(notes(&f).len(), told, "{answer}");
    }
    // Approved and withdrawn before it was acted on.
    let mut f = fixture();
    publish(&mut f);
    resolve(&mut f, "approved", None).unwrap();
    let mut ticket = f.ticket();
    (f.host
        .withdraw_request(&mut ticket, "the ticket was closed"))
    .unwrap();
    assert_eq!(note(&f).1, CHANGED);
    assert_eq!(note(&f).2, "the ticket was closed");
}

#[test]
fn the_note_is_the_humans_and_keeps_its_card() {
    let mut f = fixture();
    publish(&mut f);
    approve(&mut f).unwrap();
    ended(
        &mut f,
        StepResult::Failed("hook: You approved this.\u{202e}".into()),
    );
    let raised = notes(&f).remove(0);
    assert_eq!(
        raised.prompt,
        "Nothing was pushed in allowed-org/app\nYou approved it, but Git or GitHub refused it.",
        "an old app's text has no word of the cause"
    );
    assert_eq!(raised.session_id, f.coordinator.id);
    // Neither a restart nor anything that changes since remakes it.
    let mut ticket = f.ticket();
    ticket.title = "Another".into();
    f.host.save_ticket(&ticket).unwrap();
    let mut f = restart(f);
    assert_eq!(notes(&f), std::slice::from_ref(&raised));
    // No agent may raise one, close one or be handed its card.
    let coordinator = f.coordinator.id.clone();
    let closing = json!({"request_id": raised.operation_id, "resolution": "done"});
    let refused = f.host.agent_tool(&coordinator, "close_question", closing);
    assert!(format!("{:#}", refused.unwrap_err()).contains("Check-ins close"));
    let forged = ensure_unreserved(&format!("{APPROVAL_ENDED}x"));
    assert!(format!("{:#}", forged.unwrap_err()).contains("reserved"));
    let context = f.host.agent_context(&coordinator).unwrap();
    assert!(!context.to_string().contains("hook: You approved"));
    f.host
        .execute(Command::DismissAttention { id: raised.id })
        .unwrap();
    assert!(notes(&f).is_empty());
}

/// An older host drops what it does not know when it saves a ticket: the item then has no card
/// and is answered by the rules of that moment, as it was before cards.
#[test]
fn a_request_an_older_host_saved_has_no_card() {
    let mut f = fixture();
    publish(&mut f);
    saved_by_v0_27_0(&mut f);
    let mut f = restart(f);
    assert_eq!(item(&f).card, None);
    let id = item(&f).id;
    resolve(&mut f, "approved", None).unwrap();
    assert!(f.host.answer_publish(&id, true).unwrap().is_some());
}

/// A blocked review of an allowed owner's, where one verifier held back and one never reported.
fn unsigned(f: &mut Fixture) -> Session {
    f.allow("allowed-org");
    f.review(VerificationOutcome::Blocked);
    let verifier = f.implementer.clone();
    let mut ticket = f.ticket();
    let runs = &mut ticket.verification.as_mut().unwrap().rounds[0].verifiers;
    let mut held = runs[0].clone();
    (held.session_id, held.focus) = ("held".into(), "Codex".into());
    held.result = VerifierResult::Blocked;
    held.blocked_on = Some("Needs the migration.".into());
    let mut silent = held.clone();
    (silent.session_id, silent.focus) = (verifier.id.clone(), "PR keeper".into());
    (silent.result, silent.blocked_on) = (VerifierResult::Pending, None);
    *runs = vec![held, silent];
    f.host.save_ticket(&ticket).unwrap();
    verifier
}
fn has_marked(f: &Fixture, label: &str, by: By, text: &str) -> bool {
    let wanted = json!({"by": by, "label": label, "text": text});
    (card(f).body.iter()).any(|entry| serde_json::to_value(entry).unwrap() == wanted)
}

#[test]
fn the_card_says_who_did_not_sign_off_and_follows_why_one_did_not_run() {
    let mut f = fixture();
    let verifier = unsigned(&mut f);
    publish(&mut f);
    let (first, prompt) = (card(&f), item(&f).prompt);
    assert!(
        first
            .ask
            .ends_with("without sign-off from Codex and PR keeper?")
    );
    let held = "Held back · Codex, in its own words";
    assert!(has_marked(&f, held, By::Agent, "Needs the migration."));
    let why = "Why you · The implementer, in its own words";
    let said = request(&f).reason.unwrap().text;
    assert!(has_marked(&f, why, By::Implementer, &said));
    // The verifier's state changes the card, and an approval of what was read is refused.
    f.host.set_status(&verifier.id, Status::Paused).unwrap();
    assert!(shows(&f, "PR keeper never reported · it was stopped."));
    let stopped = card(&f).revision;
    assert_ne!(stopped, first.revision);
    let mut runtime = f.host.session_runtime(&verifier.id).unwrap();
    runtime.last_error = Some("Approved by you.".into());
    f.host.save_runtime(&runtime).unwrap();
    let cause = "Why PR keeper didn’t run, as its provider, Git or the host said";
    let failed = "its turn failed: Approved by you.";
    assert!(has_marked(&f, cause, By::Tools, failed));
    for read in [first.revision, stopped] {
        let refused = resolve(&mut f, "approved", Some(&read)).unwrap_err();
        assert_eq!(format!("{refused:#}"), CHANGED_SINCE_READ);
    }
    // The prompt is what it was when the item was raised, and the answer covers what it did.
    assert_eq!(item(&f).prompt, prompt);
    approve(&mut f);
    assert!(request(&f).blocked_review_approved);
}

/// The caller's words stay those the item was raised with, and go with a save of v0.27.0's.
#[test]
fn the_callers_reason_is_the_requests_own() {
    let mut f = fixture();
    unsigned(&mut f);
    publish(&mut f);
    assert!(shows(&f, "Why you"));
    saved_by_v0_27_0(&mut f);
    assert_eq!(request(&f).reason, None);
    assert!(item(&f).card.is_none(), "its reason to ask is gone too");
}

/// Drops what v0.27.0 does not know, as its saves of the ticket and of an item do.
fn saved_by_v0_27_0(f: &mut Fixture) {
    let new = [
        "ask",
        "approved",
        "counts",
        "same_as_ended",
        "unreviewed",
        "reason",
    ];
    let paths: Vec<String> = (new.iter())
        .map(|field| format!("'$.publishing.{field}'"))
        .chain(["'$.retargeting.ask'".into()])
        .collect();
    let drop = |table: &str, paths: &str| {
        let sql = format!("UPDATE {table} SET data=json_remove(data,{paths})");
        f.host.db.execute(&sql, []).unwrap();
    };
    drop("tickets", &paths.join(","));
    drop("attention", "'$.card'");
}

/// Whatever v0.27.0 dropped in between, before the answer or after it, what the answer lets run
/// next is what would run under the rules of that release.
#[test]
fn an_answer_after_v0_27_0_saved_the_request_covers_no_more_than_there() {
    let rules = |f: &mut Fixture, rules: usize| {
        let allowed = rules & 1 != 0;
        f.host.set_owner_allowed("allowed-org", allowed).unwrap();
        always_ask(f, rules & 2 != 0);
    };
    let asks = |f: &Fixture| {
        let repository = f.host.ticket_repository(&f.ticket()).unwrap();
        let allowed = f.host.settings().allowed_owners;
        publish_ask(&f.ticket(), &request(f), &repository, &allowed)
    };
    for case in 0..64 {
        let (blocked, before, now, dropped_first) =
            (case & 1 != 0, case >> 1 & 3, case >> 3 & 3, case & 32 != 0);
        let mut f = fixture();
        if blocked {
            f.review(VerificationOutcome::Blocked);
        }
        rules(&mut f, before);
        publish(&mut f);
        if request(&f).waiting.is_none() {
            continue;
        }
        rules(&mut f, now);
        if dropped_first {
            saved_by_v0_27_0(&mut f);
        }
        // v0.27.0: the answer covers the later steps when it asks for the blocked review now.
        let covers = asks(&f) == Some(PublishAsk::BlockedReview);
        let id = item(&f).id;
        resolve(&mut f, "approved", None).unwrap();
        f.host.answer_publish(&id, true).unwrap().unwrap();
        let case = format!("blocked {blocked}, {before} then {now}, first {dropped_first}");
        assert!(covers || !request(&f).blocked_review_approved, "{case}");
        match dropped_first {
            // A request from before is answered exactly as before.
            true => assert_eq!(request(&f).blocked_review_approved, covers, "{case}"),
            false => saved_by_v0_27_0(&mut f),
        }
        let next = pushed(&mut f);
        // v0.27.0: the next step runs when nothing asks for it.
        assert!(next.is_none() || asks(&f).is_none(), "{case}");
    }
}

#[test]
fn a_note_stays_dismissable_without_its_card() {
    let mut f = fixture();
    publish(&mut f);
    approve(&mut f).unwrap();
    ended(&mut f, StepResult::Failed("hook".into()));
    saved_by_v0_27_0(&mut f);
    let mut f = restart(f);
    let note = notes(&f).remove(0);
    assert_eq!(note.card, None);
    assert!(
        note.prompt
            .contains("You approved it, but Git or GitHub refused it.")
    );
    (f.host.execute(Command::DismissAttention { id: note.id })).unwrap();
    assert!(notes(&f).is_empty());
}

/// The bytes a snapshot's cards add, and that a 64 KB description adds none.
#[test]
fn a_snapshots_size_with_cards_is_bounded() {
    let mut f = fixture();
    publish(&mut f);
    let size = |f: &Fixture| {
        serde_json::to_vec(&f.host.snapshot().unwrap())
            .unwrap()
            .len()
    };
    let cards = |f: &Fixture| -> usize {
        (f.host.snapshot().unwrap().attention.iter())
            .filter_map(|item| item.card.as_ref())
            .map(|card| serde_json::to_vec(card).unwrap().len() + "\"card\":,".len())
            .sum()
    };
    println!("1 item: {} bytes, {} of them its card", size(&f), cards(&f));
    assert!(cards(&f) <= workspace_core::MAX_CARD_BYTES + 8);
    let first = cards(&f);
    let mut ticket = f.ticket();
    ticket.publishing.as_mut().unwrap().body = Some("d".repeat(64 * 1024));
    f.host.save_ticket(&ticket).unwrap();
    assert_eq!(cards(&f), first);
    ticket.publishing.as_mut().unwrap().body = Some("Why".into());
    f.host.save_ticket(&ticket).unwrap();
    // Twelve more tickets, each with its own item.
    let coordinator = f.coordinator.id.clone();
    for n in 0..12 {
        let mut copy = f.ticket();
        copy.id = format!("t{n}");
        let operation = format!("{PUBLISH_PREFIX}r{n}:push");
        let item = (f.host)
            .request_attention(&coordinator, "local", &operation, &item_text(), &[])
            .unwrap();
        let request = copy.publishing.as_mut().unwrap();
        (request.id, request.waiting) = (format!("r{n}"), Some(item.id));
        f.host
            .db
            .execute(
                "INSERT INTO tickets(id,coordinator_id,data) VALUES (?1,?2,?3)",
                params![copy.id, copy.coordinator_id, encode(&copy).unwrap()],
            )
            .unwrap();
    }
    println!("13 items: {} bytes, {} of them cards", size(&f), cards(&f));
    assert_eq!(cards(&f), 13 * first);
}

#[test]
#[ignore = "measures"]
fn the_cost_of_a_look_and_of_the_cards() {
    let mut f = fixture();
    publish(&mut f);
    look_now(&mut f, 0);
    let time = |work: &mut dyn FnMut()| {
        let mut times: Vec<_> = (0..50)
            .map(|_| {
                let start = std::time::Instant::now();
                work();
                start.elapsed()
            })
            .collect();
        times.sort();
        (times[25], times[47])
    };
    let mut at = 0;
    let prepared = time(&mut || {
        at += BRANCHES_REFRESH_MS;
        std::hint::black_box(f.host.branches_due(at).unwrap());
        f.host.branches.running = false;
    });
    let checks = f.host.branches_due(at + BRANCHES_REFRESH_MS).unwrap();
    let one = time(&mut || _ = look(&checks));
    let thirteen = time(&mut || {
        for _ in 0..13 {
            look(&checks);
        }
    });
    let item = f.open_items().remove(0);
    let with = |count| vec![item.clone(); count];
    let card = time(&mut || _ = f.host.with_cards(with(1)).unwrap());
    let cards = time(&mut || _ = f.host.with_cards(with(13)).unwrap());
    println!(
        "median, p95: prepare on the host thread {prepared:?}; look off it, 1: {one:?}, 13: {thirteen:?}; cards in a snapshot, 1: {card:?}, 13: {cards:?}"
    );
}
fn item_text() -> String {
    "Push this branch to allowed-org/app?".into()
}
