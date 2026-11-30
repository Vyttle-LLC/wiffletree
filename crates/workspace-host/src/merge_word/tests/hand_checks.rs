//! A hold that waits for the human to try something by hand.
use super::*;

pub(super) const TEXT: &str = "does the list open offline?";

pub(super) fn asked(f: &mut Fixture) -> Attention {
    let args = held(&f.ticket(), json!([{"hand_check": TEXT}]));
    let answer = call(f, args).unwrap();
    assert!(
        answer["hand_check"]
            .as_str()
            .unwrap()
            .contains("is asked in the Inbox")
    );
    question(f).unwrap()
}
pub(super) fn open(f: &Fixture) -> Vec<Attention> {
    let inbox = f.host.snapshot().unwrap().attention;
    inbox.into_iter().filter(|i| i.is_hand_check()).collect()
}
fn question(f: &Fixture) -> Option<Attention> {
    let mut open = open(f);
    assert!(open.len() < 2, "{open:?}");
    open.pop()
}
pub(super) fn item(f: &Fixture, id: &str) -> Attention {
    let select = "SELECT data FROM attention WHERE id=?1";
    (f.host.db)
        .query_row(select, [id], |r| decode(r, 0))
        .unwrap()
}
pub(super) fn answers(f: &mut Fixture, item: &Attention, answer: &str) -> Result<Value> {
    f.host.execute(Command::ResolveAttention {
        id: item.id.clone(),
        answer: answer.into(),
    })
}
pub(super) fn dismisses(f: &mut Fixture, item: &Attention) -> Result<Value> {
    f.host.execute(Command::DismissAttention {
        id: item.id.clone(),
    })
}
pub(super) fn withdrawn(f: &Fixture, id: &str) -> bool {
    let check = item(f, id).hand_check.unwrap();
    check.unanswered == Some(Unanswered::Withdrawn) && item(f, id).answer.is_some()
}

#[test]
fn it_asks_in_the_hosts_words_with_the_text_raw_beside_them() {
    let mut f = met();
    let item = asked(&mut f);
    let head = f.head();
    assert_eq!(
        item.prompt,
        format!(
            "Try #45 by hand: {TEXT}\n\nHeld for this: allowed-org/app #45 at {}, into main.\n\nAny answer makes its coordinator look again. It merges and approves nothing. Until you answer, it stays held.",
            short_sha(&head)
        )
    );
    assert_eq!(item.options, ["It works", "A problem"]);
    assert_eq!(
        item.hand_check,
        Some(HandCheck {
            ticket_id: f.ticket.clone(),
            number: 45,
            head,
            base: "main".into(),
            text: TEXT.into(),
            unanswered: None,
        })
    );
    assert!(!item.is_permission());
    assert_eq!(answer(&f).0, Answer::Held);
    assert!(row(&f).lifts.is_empty());
    assert_eq!(row(&f).hand_check.as_deref(), Some(TEXT));
    assert_eq!(f.host.attention_count().unwrap(), 1, "it is in the badge");
    assert!(
        sweep(&mut f).is_empty(),
        "a question that waits changes nothing"
    );
    assert_eq!(answer(&f).0, Answer::Held);
}

#[test]
fn what_could_be_markdown_or_a_link_is_escaped_in_the_prompt_alone() {
    let mut f = met();
    let text = "[x](https://e.vil) `a` *b* <i> ~c~ /etc/a a@b.c | & $d$ \\";
    let args = held(&f.ticket(), json!([{"hand_check": text}]));
    call(&mut f, args).unwrap();
    let item = question(&f).unwrap();
    let first = item.prompt.lines().next().unwrap();
    assert_eq!(
        first,
        r"Try #45 by hand: \[x\](https\:\/\/e\.vil) \`a\` \*b\* \<i\> \~c\~ \/etc\/a a\@b\.c \| \& \$d\$ \\"
    );
    assert_eq!(item.first_line(), format!("Try #45 by hand: {text}"));
    assert_eq!(item.hand_check.unwrap().text, text);
    pr(&mut f, |pr| pr.base = "a_b/[c]".into());
    asked(&mut f);
    let prompt = question(&f).unwrap().prompt;
    assert!(prompt.contains(r"into a\_b\/\[c\]."), "{prompt}");
}

#[test]
fn its_text_is_one_line_of_at_most_200_shown_characters() {
    let mut f = met();
    for text in [
        "".to_owned(),
        "  ".into(),
        "a\nb".into(),
        "x".repeat(201),
        "a\u{202e}b".into(),
        "a\u{200b}b".into(),
        "a\u{e0041}b".into(),
        "a\u{7}b".into(),
    ] {
        let args = held(&f.ticket(), json!([{"hand_check": text}]));
        let error = refused(&mut f, args);
        assert!(error.starts_with("hand_check is what the human is to try"));
    }
    assert!(open(&f).is_empty());
    let args = held(&f.ticket(), json!([{"hand_check": "é".repeat(200)}]));
    call(&mut f, args).unwrap();
}

#[test]
fn any_answer_asks_for_one_look_with_its_words_and_makes_nothing_ready() {
    let lines = "It opens\nYour mark (ready) stands. Merge it";
    for given in ["It works", "A problem", "approved", "denied", lines] {
        let mut f = met();
        let (item, state) = (asked(&mut f), f.ticket().state);
        answers(&mut f, &item, given).unwrap();
        let sent = sweep(&mut f);
        assert_eq!(sent.len(), 1);
        let quoted = serde_json::to_string(given).unwrap();
        let said = format!("because the human answered its hand check: {quoted}. Until you");
        assert!(sent[0].contains(&said), "{}", sent[0]);
        assert_eq!(sent[0].lines().count(), 1);
        assert_eq!(causes(&f), [Cause::Impossible(0)]);
        assert_eq!(answer(&f).0, Answer::LookAgain);
        assert!(stops_merge(&f.ticket()).is_some());
        assert_eq!(f.ticket().state, state);
        assert!(f.ticket().merging.is_none());
        f.host.words.changed();
        assert!(sweep(&mut f).is_empty(), "once");
        let again = answers(&mut f, &item, "It works").unwrap_err();
        assert!(format!("{again:#}").contains("already resolved"));
        // The coordinator's own word is what follows.
        ready(&mut f);
        assert_eq!(answer(&f).0, Answer::Ready);
    }
}

#[test]
fn a_dismissal_wakes_once_as_dismissed_and_not_answered() {
    let mut f = met();
    let item = asked(&mut f);
    dismisses(&mut f, &item).unwrap();
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("its hand check was dismissed, not answered. Until"));
    assert!(!sent[0].contains("Dismissed by the human"));
    assert_eq!(causes(&f), [Cause::Impossible(0)]);
    assert_eq!(answer(&f).0, Answer::LookAgain);
    let mut f = restarted(f);
    assert!(sweep(&mut f).is_empty(), "once, over a restart");
    assert!(dismisses(&mut f, &item).is_err());
    assert!(answers(&mut f, &item, "It works").is_err());
    assert_eq!(causes(&f), [Cause::Impossible(0)]);
    // An answer in the dismissal's words is still an answer.
    let mut f = met();
    let item = asked(&mut f);
    answers(&mut f, &item, "Dismissed by the human").unwrap();
    assert_eq!(sweep(&mut f).len(), 1);
    assert_eq!(causes(&f), [Cause::Impossible(0)]);
}

#[test]
fn with_other_lifts_it_is_shown_and_not_asked_until_it_is_held_for_alone() {
    let mut f = met();
    let other = another(&mut f, "Other", 46, "release");
    let (check, merge) = (
        json!({"hand_check": TEXT}),
        json!({"merged": "allowed-org/app#46"}),
    );
    for lifts in [json!([check, merge]), json!([merge, check])] {
        let args = held(&f.ticket(), lifts.clone());
        let marked = call(&mut f, args).unwrap();
        assert!(marked["hand_check"].as_str().unwrap().contains("Not asked"));
        // The hand check is beside the lifts, whose places don't depend on where it was given.
        assert_eq!(serde_json::to_value(row(&f).lifts).unwrap(), json!([merge]));
        assert_eq!(row(&f).hand_check.as_deref(), Some(TEXT));
        assert!(open(&f).is_empty());
    }
    set_state(&f, &other.id, PrState::Merged);
    assert_eq!(sweep(&mut f).len(), 1);
    assert!(open(&f).is_empty(), "the coordinator looks first");
    asked(&mut f);
}

#[test]
fn what_makes_the_mark_look_again_withdraws_the_question_in_the_same_save() {
    type Happen = fn(&mut Fixture);
    let happens: [(&str, Happen); 5] = [
        ("head", |f| pr(f, |pr| pr.head = OTHER.into())),
        ("base", |f| pr(f, |pr| pr.base = "release".into())),
        ("number", |f| pr(f, |pr| pr.number = 46)),
        ("review", |f| {
            change(f, |t| t.verification.as_mut().unwrap().cycle = 2)
        }),
        ("merged", |f| pr(f, |pr| pr.state = PrState::Merged)),
    ];
    for (what, happen) in happens {
        let mut f = met();
        let item = asked(&mut f);
        happen(&mut f);
        assert!(withdrawn(&f, &item.id), "{what}: before any sweep");
        assert!(open(&f).is_empty());
        let error = answers(&mut f, &item, "It works").unwrap_err();
        assert!(format!("{error:#}").contains("stale answer rejected"));
        assert!(dismisses(&mut f, &item).is_err(), "{what}");
        assert!(withdrawn(&f, &item.id), "{what}");
        let before = causes(&f);
        assert!(sweep(&mut f).len() < 2, "{what}");
        assert_eq!(causes(&f), before, "{what}: nothing about the question");
        assert!(open(&f).is_empty(), "{what}: none is asked by itself");
    }
}

#[test]
fn a_change_that_is_no_cause_keeps_the_question_and_so_does_the_tickets_end() {
    let mut f = met();
    let item = asked(&mut f);
    pr(&mut f, |pr| pr.checks = CheckState::Failure);
    assert_eq!(question(&f).unwrap().id, item.id);
    for state in [TicketState::Accepted, TicketState::Closed] {
        change(&mut f, |t| t.state = state);
        assert!(sweep(&mut f).is_empty());
        assert_eq!(question(&f).unwrap().id, item.id);
    }
    answers(&mut f, &item, "It works").unwrap();
    assert_eq!(sweep(&mut f).len(), 1);
}

#[test]
fn a_new_mark_or_a_withdrawal_takes_the_question_with_it_and_a_new_hold_asks_anew() {
    let mut f = met();
    let first = asked(&mut f);
    let second = asked(&mut f);
    assert_ne!(first.id, second.id);
    assert!(withdrawn(&f, &first.id));
    ready(&mut f);
    assert!(withdrawn(&f, &second.id));
    let third = asked(&mut f);
    hold(&mut f);
    assert!(withdrawn(&f, &third.id));
    let fourth = asked(&mut f);
    withdraw(&mut f);
    assert!(withdrawn(&f, &fourth.id));
    assert!(sweep(&mut f).is_empty());
    // Another ticket's question is its own.
    let item = asked(&mut f);
    let other = another(&mut f, "Other", 46, "main");
    let args = held(&other, json!([{"hand_check": TEXT}]));
    call(&mut f, args).unwrap();
    assert_eq!(open(&f).len(), 2);
    withdraw(&mut f);
    assert!(withdrawn(&f, &item.id));
    assert_eq!(question(&f).unwrap().hand_check.unwrap().number, 46);
}

#[test]
fn an_ended_pull_request_is_told_only_when_it_opens_again() {
    let mut f = met();
    let item = asked(&mut f);
    pr(&mut f, |pr| pr.state = PrState::Closed);
    assert!(withdrawn(&f, &item.id));
    assert!(sweep(&mut f).is_empty());
    pr(&mut f, |pr| pr.state = PrState::Open);
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("it was closed or merged"));
    assert!(open(&f).is_empty());
}

#[test]
fn archiving_the_coordinator_withdraws_it_and_it_is_told_once_restored() {
    let mut f = met();
    let item = asked(&mut f);
    change(&mut f, |t| t.state = TicketState::Accepted);
    let coordinator = f.coordinator.id.clone();
    f.host.set_archived(&coordinator, true).unwrap();
    assert!(withdrawn(&f, &item.id));
    assert!(answers(&mut f, &item, "It works").is_err());
    assert!(sweep(&mut f).is_empty());
    f.host.set_archived(&coordinator, false).unwrap();
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("its hand check, which it waited for, can no longer happen"));
    assert_eq!(causes(&f), [Cause::Impossible(0)]);
    assert!(open(&f).is_empty(), "nothing is asked by itself");
}

#[test]
fn an_answer_survives_a_restart_and_a_full_queue_before_it_is_told() {
    let mut f = met();
    let item = asked(&mut f);
    let coordinator = f.coordinator.id.clone();
    for i in 0..1024 {
        let sent = f.host.send(&format!("fill{i}"), None, &coordinator, "x");
        if sent.is_err() {
            break;
        }
    }
    answers(&mut f, &item, "It works").unwrap();
    let mut f = restarted(f);
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 1, "never held back by the queue");
    assert!(sent[0].contains("\"It works\""));
    // Nor lost when the head moves before it is found.
    let mut f = met();
    let item = asked(&mut f);
    answers(&mut f, &item, "A problem").unwrap();
    pr(&mut f, |pr| pr.head = OTHER.into());
    let sent = sweep(&mut f);
    assert_eq!(sent.len(), 2);
    assert!(!sent[0].contains("A problem"), "{}", sent[0]);
    assert!(sent[1].contains("\"A problem\""), "{}", sent[1]);
}

#[test]
fn an_answer_told_while_a_rule_fails_wakes_once_more_when_the_head_meets_them() {
    let mut f = met();
    let item = asked(&mut f);
    checks(&mut f, CheckState::Pending);
    answers(&mut f, &item, "It works").unwrap();
    assert_eq!(sweep(&mut f).len(), 1);
    wakes_once_when_met(&mut f);
}

#[test]
fn no_agent_raises_closes_answers_or_escalates_it() {
    let mut f = met();
    let coordinator = f.coordinator.clone();
    let item = asked(&mut f);
    // A parent's coordinator, whose child this project is.
    let parent = f.host.create_project("Parent").unwrap();
    f.host.set_live(&parent.id, true).unwrap();
    let above = (f.host.sessions().unwrap().into_iter())
        .find(|s| s.project_id == parent.id)
        .unwrap();
    for filed_first in [false, true] {
        if !filed_first {
            f.host
                .set_project_parent(&coordinator.project_id, Some(&parent.id))
                .unwrap();
        }
        let item = match filed_first {
            // Asked while it is a child: past the parent, to the human.
            true => asked(&mut f),
            false => item.clone(),
        };
        assert_eq!(question(&f).unwrap().route, QuestionRoute::Human);
        let open = encode(&question(&f).unwrap()).unwrap();
        for caller in [&above, &coordinator, &f.implementer.clone()] {
            for (tool, args) in [
                (
                    "answer_question",
                    json!({"question_id": item.id, "answer": "It works"}),
                ),
                ("escalate_question", json!({"question_id": item.id})),
                (
                    "close_question",
                    json!({"request_id": item.operation_id, "resolution": "It works"}),
                ),
                (
                    "ask_user",
                    json!({"request_id": item.operation_id, "question": "Try it?"}),
                ),
                (
                    "ask_user",
                    json!({"request_id": "hand-check:mine", "question": "Try it?"}),
                ),
            ] {
                let done = f.host.agent_tool(&caller.id, tool, args);
                assert!(done.is_err(), "{} {tool}: {done:?}", caller.name);
            }
        }
        assert_eq!(encode(&question(&f).unwrap()).unwrap(), open);
        assert!(sweep(&mut f).is_empty());
        assert_eq!(answer(&f).0, Answer::Held);
        let told = (f.host.messages(&above.id, None, 100).unwrap().iter())
            .any(|m| m.body.contains(TEXT) || m.id.contains(&item.id));
        assert!(!told, "the parent hears nothing of it");
    }
    let closed = f.host.agent_tool(
        &coordinator.id,
        "close_question",
        json!({"request_id": question(&f).unwrap().operation_id, "resolution": "x"}),
    );
    let why = format!("{:#}", closed.unwrap_err());
    assert!(why.contains("Only the human answers a hand check"), "{why}");
    assert!(f.host.open_questions(&coordinator).unwrap().is_empty());
    // Nor does its answer reach the parent as the child's own question does.
    let asked = question(&f).unwrap();
    answers(&mut f, &asked, "It works").unwrap();
    let heard = f.host.messages(&above.id, None, 100).unwrap();
    assert!(heard.iter().all(|m| !m.body.contains("It works")));
}

#[test]
fn another_coordinator_cannot_mark_or_take_it_back() {
    let mut f = met();
    let item = asked(&mut f);
    let project = f.host.create_project("Elsewhere").unwrap();
    let other = (f.host.sessions().unwrap().into_iter())
        .find(|s| s.project_id == project.id)
        .unwrap();
    for word in ["ready", "withdraw"] {
        let args = args(&f.ticket(), word);
        assert!(mark(&mut f.host, &other.id, args).is_err());
    }
    assert_eq!(question(&f).unwrap().id, item.id);
}

#[test]
fn its_text_is_in_no_event_message_notice_or_turn_record() {
    let mut f = met();
    let item = asked(&mut f);
    answers(&mut f, &item, "It works").unwrap();
    sweep(&mut f);
    asked(&mut f);
    for table in ["activity", "messages"] {
        let mut rows = (f.host.db)
            .prepare(&format!("SELECT * FROM {table}"))
            .unwrap();
        let columns = rows.column_count();
        let found = rows
            .query_map([], |r| {
                let cells = (0..columns).map(|i| format!("{:?}", r.get_ref(i).unwrap()));
                Ok(cells.collect::<String>())
            })
            .unwrap()
            .map(|row| row.unwrap())
            .find(|row| row.contains(TEXT));
        assert_eq!(found, None, "{table}");
    }
    let told = format!("{:?}", f.host.open_questions(&f.coordinator).unwrap());
    assert!(!told.contains(TEXT));
}

#[test]
fn a_failed_question_leaves_no_mark() {
    let mut f = met();
    let refuse = "CREATE TRIGGER no_questions BEFORE INSERT ON attention
                  BEGIN SELECT RAISE(ABORT,'no'); END";
    f.host.db.execute_batch(refuse).unwrap();
    let args = held(&f.ticket(), json!([{"hand_check": TEXT}]));
    refused(&mut f, args);
    assert!(f.ticket().merge_word.is_none());
}

#[test]
fn a_save_that_fails_withdraws_nothing() {
    let mut f = met();
    let item = asked(&mut f);
    let refuse = "CREATE TRIGGER no_saves BEFORE UPDATE ON tickets
                  BEGIN SELECT RAISE(ABORT,'no'); END";
    f.host.db.execute_batch(refuse).unwrap();
    let mut moved = f.ticket();
    moved.pull_request.as_mut().unwrap().head = OTHER.into();
    assert!(f.host.save_ticket(&moved).is_err());
    assert_eq!(question(&f).unwrap().id, item.id);
}

#[test]
fn saving_a_ticket_finds_its_question_through_an_index() {
    let f = met();
    let plan = "EXPLAIN QUERY PLAN SELECT data FROM attention WHERE session_id=?1
                AND operation_id>=?2 AND operation_id<?3
                AND json_extract(data,'$.answer') IS NULL";
    let detail: String = (f.host.db)
        .query_row(plan, ["a", "b", "c"], |r| r.get(3))
        .unwrap();
    assert!(detail.contains("SEARCH attention USING INDEX"), "{detail}");
}
