//! v0.27.0 reads all this stores and sends, and what it saves ends in a safe state here.
use super::hand_checks::{TEXT, answers, asked, dismisses, item, open, withdrawn};
use super::*;

fn stored(f: &Fixture, id: &str) -> Value {
    let select = "SELECT data FROM tickets WHERE id=?1";
    (f.host.db)
        .query_row(select, [id], |r| decode(r, 0))
        .unwrap()
}
/// The mark, row and Inbox items as v0.27.0 reads them.
fn old_reads(f: &Fixture) -> (Option<v0_27_0::MergeWord>, Vec<v0_27_0::PullRequestAnswer>) {
    let ticket = stored(f, &f.ticket);
    let word = serde_json::from_value(ticket["merge_word"].clone()).unwrap();
    let _: Option<v0_27_0::WordHead> = serde_json::from_value(ticket["word_head"].clone()).unwrap();
    let snapshot = serde_json::to_value(f.host.snapshot().unwrap()).unwrap();
    let _: Vec<v0_27_0::Attention> = serde_json::from_value(snapshot["attention"].clone()).unwrap();
    for shown in snapshot["tickets"].as_array().unwrap() {
        let _: Option<v0_27_0::MergeWord> =
            serde_json::from_value(shown["merge_word"].clone()).unwrap();
        let _: Option<v0_27_0::WordHead> =
            serde_json::from_value(shown["word_head"].clone()).unwrap();
    }
    let all: Vec<Value> = (f.host.list_data("SELECT data FROM attention", [])).unwrap();
    for item in all {
        let _: v0_27_0::Attention = serde_json::from_value(item).unwrap();
    }
    let rows = serde_json::from_value(snapshot["pull_request_answers"].clone()).unwrap();
    (word, rows)
}
/// v0.27.0 saves the ticket, without what it doesn't know.
fn old_saves(f: &Fixture) {
    let mut ticket = stored(f, &f.ticket);
    let (word, _) = old_reads(f);
    ticket["merge_word"] = serde_json::to_value(word).unwrap();
    let head: Option<v0_27_0::WordHead> =
        serde_json::from_value(ticket["word_head"].clone()).unwrap();
    ticket["word_head"] = serde_json::to_value(head).unwrap();
    let update = "UPDATE tickets SET data=?2 WHERE id=?1";
    let data = ticket.to_string();
    f.host.db.execute(update, [&f.ticket, &data]).unwrap();
}
/// v0.27.0 settles an Inbox item, without what it doesn't know.
fn old_settles(f: &Fixture, id: &str, answer: &str) {
    let mut item: v0_27_0::Attention =
        serde_json::from_value(serde_json::to_value(item(f, id)).unwrap()).unwrap();
    item.answer = Some(answer.into());
    let update = "UPDATE attention SET data=?2 WHERE id=?1";
    let data = serde_json::to_string(&item).unwrap();
    f.host.db.execute(update, [id, &data]).unwrap();
}
/// The new host starts on what v0.27.0 left, and nothing waits that nobody can settle.
fn back(f: Fixture) -> Fixture {
    let mut f = restarted(f);
    let sent = sweep(&mut f);
    assert!(sent.len() < 2, "{sent:?}");
    for question in open(&f) {
        assert_eq!(hand_check::asked(&f.ticket()), Some(question.operation_id));
    }
    f
}
fn last_look(f: &Fixture) -> String {
    let looks = "SELECT body FROM messages WHERE id LIKE 'pr:%:look:%' ORDER BY sequence DESC";
    f.host.db.query_row(looks, [], |r| r.get(0)).unwrap()
}
fn hand_check_row(f: &Fixture) -> (v0_27_0::Answer, Vec<v0_27_0::Lift>) {
    let (_, mut rows) = old_reads(f);
    let row = rows.remove(0);
    (row.answer, row.lifts)
}

#[test]
fn v0_27_0_reads_every_state_of_a_hand_check_as_held_or_look_again_and_never_as_lifted() {
    use v0_27_0::Answer::{Held, LookAgain};
    type Happen = fn(&mut Fixture, &Attention);
    let states: [(&str, Happen, v0_27_0::Answer); 5] = [
        ("asked", |_, _| {}, Held),
        (
            "answered",
            |f, i| drop(answers(f, i, "It works").unwrap()),
            LookAgain,
        ),
        (
            "dismissed",
            |f, i| drop(dismisses(f, i).unwrap()),
            LookAgain,
        ),
        (
            "withdrawn",
            |f, _| change(f, |t| t.verification.as_mut().unwrap().cycle = 2),
            LookAgain,
        ),
        (
            "archived",
            |f, _| {
                change(f, |t| t.state = TicketState::Accepted);
                let coordinator = f.coordinator.id.clone();
                f.host.set_archived(&coordinator, true).unwrap();
                f.host.set_archived(&coordinator, false).unwrap();
            },
            LookAgain,
        ),
    ];
    for (state, happen, expected) in states {
        let mut f = met();
        let item = asked(&mut f);
        happen(&mut f, &item);
        sweep(&mut f);
        let (word, _) = old_reads(&f);
        let word = word.unwrap();
        assert_eq!(word.kind, v0_27_0::WordKind::Held, "{state}");
        assert_eq!(word.reason.as_deref(), Some(REASON));
        for look in &word.look_again {
            assert!(!matches!(look.cause, v0_27_0::Cause::Lifted(_)), "{state}");
            assert!(!word.change(&look.cause).contains("merged"), "{state}");
            assert!(!word.change(&look.cause).contains("passed"), "{state}");
        }
        assert_eq!(hand_check_row(&f), (expected, vec![]), "{state}");
        // And what it saves it reads again.
        old_saves(&f);
        assert_eq!(old_reads(&f).0.unwrap(), word);
    }
}

#[test]
fn v0_27_0_reads_a_hand_check_beside_other_lifts_whose_places_stay() {
    let mut f = met();
    let other = another(&mut f, "Other", 46, "release");
    let merge = json!({"merged": "allowed-org/app#46"});
    let recheck = json!({"recheck": f.ticket().id});
    let check = json!({"hand_check": TEXT});
    for (at, lifts) in [
        (0, json!([check, merge, recheck])),
        (0, json!([merge, check, recheck])),
        (1, json!([recheck, merge, check])),
    ] {
        set_state(&f, &other.id, PrState::Open);
        let args = held(&f.ticket(), lifts);
        call(&mut f, args).unwrap();
        let (answer, lifts) = hand_check_row(&f);
        assert_eq!((answer, lifts.len()), (v0_27_0::Answer::Held, 2));
        assert_eq!(
            lifts[at],
            v0_27_0::Lift::Merged("allowed-org/app#46".into())
        );
        set_state(&f, &other.id, PrState::Merged);
        assert_eq!(sweep(&mut f).len(), 1);
        let word = old_reads(&f).0.unwrap();
        assert_eq!(word.look_again[0].cause, v0_27_0::Cause::Lifted(at));
        assert_eq!(word.changes(), "allowed-org/app#46 merged");
    }
    // Saved there, it is a hold that waits for the others alone.
    old_saves(&f);
    let f = back(f);
    assert_eq!(answer(&f).0, Answer::LookAgain);
    assert_eq!(row(&f).hand_check, None);
}

#[test]
fn a_hold_v0_27_0_saved_while_its_question_waits_looks_again_and_takes_the_question() {
    let mut f = met();
    let question = asked(&mut f);
    old_saves(&f);
    let (word, _) = old_reads(&f);
    assert!(word.unwrap().lifts.is_empty());
    let f = back(f);
    assert!(withdrawn(&f, &question.id));
    assert_eq!(causes(&f), [Cause::Impossible(0)]);
    assert!(last_look(&f).contains("its hand check, which it waited for, can no longer happen"));
    // The sweep alone finds it as well, without a start.
    let mut f = met();
    let question = asked(&mut f);
    old_saves(&f);
    f.host.words.changed();
    assert_eq!(sweep(&mut f).len(), 1);
    assert!(withdrawn(&f, &question.id));
}

#[test]
fn the_end_of_another_lift_is_never_worded_as_the_hand_checks() {
    let mut f = met();
    let other = another(&mut f, "Other", 46, "release");
    let lifts = json!([{"merged": "allowed-org/app#46"}, {"hand_check": TEXT}]);
    let args = held(&f.ticket(), lifts);
    call(&mut f, args).unwrap();
    set_state(&f, &other.id, PrState::Closed);
    let sent = sweep(&mut f);
    assert!(sent[0].contains("allowed-org/app#46, which it waited for, can no longer happen"));
}

#[test]
fn a_hold_whose_question_is_missing_or_lost_its_hand_check_looks_again() {
    let mut f = met();
    let question = asked(&mut f);
    let delete = "DELETE FROM attention WHERE id=?1";
    f.host.db.execute(delete, [&question.id]).unwrap();
    let f = back(f);
    assert_eq!(causes(&f), [Cause::Impossible(0)]);
    // Saved by v0.27.0 and still open: an ordinary question, which the human can settle.
    let mut f = met();
    let question = asked(&mut f);
    let strip = "UPDATE attention SET data=json_remove(data,'$.hand_check') WHERE id=?1";
    f.host.db.execute(strip, [&question.id]).unwrap();
    let mut f = back(f);
    assert_eq!(causes(&f), [Cause::Impossible(0)]);
    assert!(item(&f, &question.id).answer.is_none());
    answers(&mut f, &question, "It works").unwrap();
    assert!(sweep(&mut f).is_empty());
}

#[test]
fn a_question_v0_27_0_left_alone_still_waits() {
    let mut f = met();
    let question = asked(&mut f);
    let mut f = back(f);
    assert_eq!(open(&f)[0].id, question.id);
    answers(&mut f, &question, "It works").unwrap();
    assert!(sweep(&mut f)[0].contains("\"It works\""));
}

#[test]
fn what_the_human_answered_on_v0_27_0_is_told_and_what_an_agent_closed_is_no_answer() {
    for saved in [false, true] {
        for (answer, message, said, ended) in [
            (
                "It works",
                true,
                "the human answered its hand check: \"It works\"",
                HandCheckEnd::Answered,
            ),
            (
                "Dismissed by the human",
                false,
                "dismissed, not answered",
                HandCheckEnd::Dismissed,
            ),
            // The human typed the same words.
            (
                "Dismissed by the human",
                true,
                "the human answered its hand check",
                HandCheckEnd::Answered,
            ),
            (
                "Closed by coordinator: It works",
                false,
                "can no longer happen",
                HandCheckEnd::Withdrawn,
            ),
        ] {
            let mut f = met();
            let question = asked(&mut f);
            old_settles(&f, &question.id, answer);
            if message {
                let (id, to) = (format!("answer:{}", question.id), f.coordinator.id.clone());
                f.host.send(&id, None, &to, "Human answer").unwrap();
            }
            if saved {
                old_saves(&f);
            }
            let f = back(f);
            assert!(last_look(&f).contains(said), "{}", last_look(&f));
            assert_eq!(word(&f).hand_check_ended, Some(ended));
            assert_eq!(super::answer(&f).0, Answer::LookAgain);
            assert!(open(&f).is_empty());
        }
    }
    // An agent's own message under that id is not the human's.
    let mut f = met();
    let question = asked(&mut f);
    old_settles(&f, &question.id, "Closed by coordinator: It works");
    let (id, from) = (format!("answer:{}", question.id), f.implementer.id.clone());
    let to = f.coordinator.id.clone();
    f.host.send(&id, Some(&from), &to, "It works").unwrap();
    let f = back(f);
    assert_eq!(word(&f).hand_check_ended, Some(HandCheckEnd::Withdrawn));
}

#[test]
fn an_answer_told_before_v0_27_0_saved_the_mark_is_not_told_again() {
    let settles: [fn(&mut Fixture, &Attention); 2] = [
        |f, i| drop(answers(f, i, "It works").unwrap()),
        |f, i| drop(dismisses(f, i).unwrap()),
    ];
    for settle in settles {
        let mut f = met();
        let question = asked(&mut f);
        settle(&mut f, &question);
        assert_eq!(sweep(&mut f).len(), 1);
        let before = (wakes(&f), word(&f).hand_check_ended);
        old_saves(&f);
        assert_eq!(word(&f).hand_check_ended, None);
        let mut f = back(f);
        assert_eq!((wakes(&f), word(&f).hand_check_ended), before);
        f.host.words.changed();
        assert!(
            !f.host.sweep_words(),
            "a sweep with nothing new is no change"
        );
    }
}

#[test]
fn an_answer_given_before_it_was_told_survives_a_save_by_v0_27_0() {
    let mut f = met();
    let question = asked(&mut f);
    answers(&mut f, &question, "A problem").unwrap();
    old_saves(&f);
    let f = back(f);
    assert!(last_look(&f).contains("\"A problem\""));
}

#[test]
fn a_question_whose_mark_changed_on_v0_27_0_is_withdrawn_at_the_start() {
    fn edit(f: &Fixture, edit: fn(&mut Value)) {
        let mut ticket = stored(f, &f.ticket);
        edit(&mut ticket);
        let (update, data) = ("UPDATE tickets SET data=?2 WHERE id=?1", ticket.to_string());
        f.host.db.execute(update, [&f.ticket, &data]).unwrap();
    }
    type Happen = fn(&Fixture);
    let changes: [(&str, Happen); 7] = [
        ("withdrawn", |f| edit(f, |t| t["merge_word"] = Value::Null)),
        ("marked again", |f| {
            edit(f, |t| t["merge_word"]["id"] = json!("another"))
        }),
        ("said ready", |f| {
            edit(f, |t| t["merge_word"]["kind"] = json!("ready"))
        }),
        ("head moved", |f| {
            edit(f, |t| {
                t["merge_word"]["look_again"] = json!([{"n": 1, "cause": {"head": OTHER}, "at": 1}])
            })
        }),
        ("merged", |f| {
            edit(f, |t| {
                t["pull_request"]["state"] = json!("merged");
                t["merge_word"]["look_again"] = json!([{"n": 1, "cause": "ended", "at": 1}]);
            })
        }),
        ("archived", |f| {
            let archive =
                "UPDATE sessions SET data=json_set(data,'$.archived',json('true')) WHERE id=?1";
            f.host.db.execute(archive, [&f.coordinator.id]).unwrap();
        }),
        ("another coordinator", |f| {
            let other = f.implementer.id.clone();
            let moved = "UPDATE tickets SET coordinator_id=?2,
                         data=json_set(data,'$.coordinator_id',?2) WHERE id=?1";
            f.host.db.execute(moved, [&f.ticket, &other]).unwrap();
        }),
    ];
    for (what, happen) in changes {
        let mut f = met();
        let question = asked(&mut f);
        happen(&f);
        let mut f = restarted(f);
        assert!(withdrawn(&f, &question.id), "{what}");
        assert!(answers(&mut f, &question, "It works").is_err(), "{what}");
        assert!(dismisses(&mut f, &question).is_err(), "{what}");
        assert_eq!(f.host.attention_count().unwrap(), 0, "{what}");
    }
}

#[test]
fn a_wake_owed_before_v0_27_0_saved_the_ticket_is_lost_and_the_next_head_is_told() {
    let mut f = met();
    hold(&mut f);
    rebase(&mut f, OTHER);
    assert_eq!(sweep(&mut f).len(), 1);
    old_saves(&f);
    let mut f = back(f);
    never_again(&mut f);
    assert_eq!(answer(&f).0, Answer::LookAgain, "and it stays safe");
    rebase(&mut f, THIRD);
    assert_eq!(sweep(&mut f).len(), 1);
    wakes_once_when_met(&mut f);
    let mut f = met();
    hold(&mut f);
    checks(&mut f, CheckState::Pending);
    withdraw(&mut f);
    old_saves(&f);
    let mut f = back(f);
    never_again(&mut f);
    assert_eq!(answer(&f).0, Answer::NotSaid);
}

#[test]
fn an_agents_own_question_under_the_prefix_is_an_ordinary_one() {
    let mut f = met();
    let coordinator = f.coordinator.clone();
    // As v0.27.0 let it be asked.
    let raise = |f: &mut Fixture, id: &str| {
        (f.host
            .request_attention(&coordinator.id, "local", id, "Which?", &[]))
        .unwrap()
    };
    let mine = raise(&mut f, "hand-check:mine");
    let ticket = f.ticket.clone();
    let like_one = raise(&mut f, &format!("hand-check:{ticket}:x"));
    asked(&mut f);
    withdraw(&mut f);
    let mut f = restarted(f);
    for question in [&mine, &like_one] {
        assert!(
            item(&f, &question.id).answer.is_none(),
            "nothing withdraws it"
        );
        assert!(!question.is_hand_check() && is_question(question));
        assert_eq!(question.first_line(), "Which?");
    }
    let open = f.host.open_questions(&f.coordinator).unwrap();
    assert_eq!(open.len(), 2);
    let closes = json!({"request_id": "hand-check:mine", "resolution": "Settled"});
    let coordinator = f.coordinator.id.clone();
    f.host
        .agent_tool(&coordinator, "close_question", closes)
        .unwrap();
    dismisses(&mut f, &like_one).unwrap();
    assert!(sweep(&mut f).is_empty());
}

#[test]
fn an_unknown_lift_is_held_and_an_unknown_cause_looks_again_and_both_are_kept() {
    let later = json!({"approved_by": {"who": ["a", "b"]}});
    for (lifts, looks) in [
        (json!([later]), json!([])),
        (json!(["soon"]), json!([])),
        (json!([{"merged": "allowed-org/app#46"}, later]), json!([])),
        (json!([]), json!([{"n": 1, "cause": later, "at": 1}])),
        (json!([]), json!([{"n": 1, "cause": "rained", "at": 1}])),
    ] {
        let mut f = met();
        another(&mut f, "Other", 46, "release");
        hold(&mut f);
        let mut ticket = stored(&f, &f.ticket);
        ticket["merge_word"]["lifts"] = lifts.clone();
        ticket["merge_word"]["look_again"] = looks.clone();
        if looks != json!([]) {
            ticket["merge_word"]["kind"] = json!("ready");
        }
        let update = "UPDATE tickets SET data=?2 WHERE id=?1";
        let data = ticket.to_string();
        f.host.db.execute(update, [&f.ticket, &data]).unwrap();
        let mut f = restarted(f);
        let told = usize::from(looks != json!([]));
        let sent = sweep(&mut f);
        assert_eq!(sent.len(), told, "{sent:?}");
        let expected = match told {
            0 => Answer::Held,
            _ => Answer::LookAgain,
        };
        assert_eq!(answer(&f).0, expected);
        assert!(stops_merge(&f.ticket()).is_some());
        assert!(
            sent.iter()
                .all(|s| s.contains("that this version doesn't know"))
        );
        // A save keeps what it doesn't know.
        change(&mut f, |t| t.title = "Another".into());
        let saved = serde_json::to_value(word(&f)).unwrap();
        let list = |key: &str| saved.get(key).cloned().unwrap_or(json!([]));
        assert_eq!((list("lifts"), list("look_again")), (lifts, looks));
        let rows = serde_json::to_value(rows(&f)).unwrap();
        let _: Vec<PullRequestAnswer> = serde_json::from_value(rows).unwrap();
    }
    // What is known is never read as unknown.
    for known in [
        json!({"merged": "o/r#1"}),
        json!({"recheck": {"ticket": "t", "after_cycle": 1}}),
    ] {
        let lift: Lift = serde_json::from_value(known.clone()).unwrap();
        assert!(!matches!(lift, Lift::Unknown(_)));
        assert_eq!(serde_json::to_value(lift).unwrap(), known);
    }
    for known in [
        json!({"number": 1}),
        json!({"head": "h"}),
        json!({"base": "b"}),
        json!({"review": 1}),
        json!("ended"),
        json!("moved"),
        json!({"lifted": 0}),
        json!({"impossible": 0}),
    ] {
        let cause: Cause = serde_json::from_value(known.clone()).unwrap();
        assert!(!matches!(cause, Cause::Unknown(_)));
        assert_eq!(serde_json::to_value(cause).unwrap(), known);
    }
}
