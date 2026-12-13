use super::*;

const UX: &str = "---
name: UX council
use_it: when the change is something a person sees
members:
  - provider: claude
    duty: Runs the app and judges from screenshots, against the mockup.
  - provider: claude
    duty: Reads the copy and layout code.
  - provider: codex
    duty: Same as the first, on Codex, for a second view.
mode: independent
if_spent: wait
---
Judge only what the rubric asks.
";

#[test]
fn a_council_reads_its_header_and_body_and_writes_them_back() {
    let council = CouncilText::parse(UX).unwrap();
    assert_eq!(council.header.name, "UX council");
    assert_eq!(council.header.members.len(), 3);
    assert_eq!(council.header.members[2].provider, Seat::Codex);
    assert_eq!(council.header.if_spent, IfSpent::Wait);
    assert_eq!(council.body, "Judge only what the rubric asks.\n");
    assert_eq!(CouncilText::parse(&council.render()).unwrap(), council);
}

#[test]
fn a_header_the_rules_refuse_says_why() {
    let refused = |text: &str| format!("{:#}", CouncilText::parse(text).unwrap_err());
    let six = format!(
        "---\nname: Big\nuse_it: never\nmembers:\n{}---\n",
        "  - provider: claude\n    duty: Reads.\n".repeat(6)
    );
    assert_eq!(refused(&six), "A council has at most five members");
    assert!(refused("---\nname: X\nuse_it: y\nmembers: []\n---\n").contains("at least one"));
    assert!(refused("no header").contains("header"));
    assert!(
        refused("---\nname: X\nuse_it: y\nmembers:\n  - provider: gemini\n    duty: d\n---\n")
            .contains("unknown variant `gemini`")
    );
    assert!(
        refused("---\nname: X\nuse_it: y\nmembers:\n  - provider: claude\n    duty: d\nmode: loud\n---\n")
            .contains("unknown variant `loud`")
    );
    assert!(
        refused("---\nname: X\nmembers:\n  - provider: claude\n    duty: d\n---\n")
            .contains("use_it")
    );
    assert!(
        refused("---\nname: ''\nuse_it: y\nmembers:\n  - provider: claude\n    duty: d\n---\n")
            .contains("name is empty")
    );
}

fn rubric3() -> Vec<Criterion> {
    rubric(&["One".into(), "Two".into(), "Three".into()]).unwrap()
}
fn compare(verdicts: [Verdict; 3], overall: Verdict, next: &str) -> Reply {
    Reply {
        criteria: (verdicts.iter().enumerate())
            .map(|(at, v)| CriterionReply {
                id: format!("R{}", at + 1),
                verdict: Some(*v),
                order: None,
                why: format!("why {}", v.word()),
            })
            .collect(),
        overall: Some(overall),
        next: next.into(),
    }
}
fn rank(orders: &[&str]) -> Reply {
    Reply {
        criteria: (orders.iter().enumerate())
            .map(|(at, order)| CriterionReply {
                id: format!("R{}", at + 1),
                verdict: None,
                order: Some(order.chars().map(String::from).collect()),
                why: format!("prefers {}", &order[..1]),
            })
            .collect(),
        overall: None,
        next: "Simplify".into(),
    }
}
fn named(replies: &[Reply]) -> Vec<(String, &Reply)> {
    (replies.iter().enumerate())
        .map(|(at, r)| (format!("M{}", at + 1), r))
        .collect()
}

#[test]
fn a_reply_missing_a_criterion_names_it() {
    let mut reply = compare([Verdict::Better; 3], Verdict::Better, "x");
    reply.criteria.pop();
    let error = reply.checked(Mode::Compare, &rubric3(), 2).unwrap_err();
    assert_eq!(
        format!("{error:#}"),
        "The reply misses R3: answer every criterion of the rubric"
    );
}

#[test]
fn a_reply_that_repeats_a_criterion_names_a_commit_twice_or_leaves_out_why_is_refused() {
    let refused =
        |reply: Reply, mode| format!("{:#}", reply.checked(mode, &rubric3(), 3).unwrap_err());
    let mut twice = compare([Verdict::Better; 3], Verdict::Better, "x");
    twice.criteria[2].id = "R1".into();
    assert_eq!(refused(twice, Mode::Compare), "R1 is answered twice");
    assert_eq!(
        refused(rank(&["AAB", "ABC", "ABC"]), Mode::Rank),
        "R1's order names A twice"
    );
    assert_eq!(
        refused(rank(&["AB", "ABC", "ABC"]), Mode::Rank),
        "R1's order leaves out C: name every commit once"
    );
    let mut no_why = compare([Verdict::Better; 3], Verdict::Better, "x");
    no_why.criteria[1].why = " ".into();
    assert_eq!(refused(no_why, Mode::Compare), "R2's why is empty");
    assert_eq!(
        refused(
            compare([Verdict::Better; 3], Verdict::Better, ""),
            Mode::Compare
        ),
        "next is empty"
    );
    let mut no_overall = compare([Verdict::Better; 3], Verdict::Better, "x");
    no_overall.overall = None;
    assert!(refused(no_overall, Mode::Compare).contains("no overall verdict"));
}

#[test]
fn a_reply_in_another_order_is_kept_in_the_rubrics_order() {
    let mut reply = compare(
        [Verdict::Better, Verdict::Same, Verdict::Worse],
        Verdict::Same,
        "x",
    );
    reply.criteria.reverse();
    let checked = reply.checked(Mode::Compare, &rubric3(), 2).unwrap();
    let ids: Vec<&str> = checked.criteria.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["R1", "R2", "R3"]);
}

#[test]
fn two_of_three_better_wins_and_keeps_the_dissent_with_its_why() {
    use Verdict::*;
    let mut codex = compare([Better, Worse, Better], Worse, "Fix dark chips");
    codex.criteria[1].why = "chips now unreadable in dark theme".into();
    let replies = [
        compare([Better, Better, Better], Better, "Fix dark chips"),
        compare([Better, Same, Better], Better, "Shorter copy"),
        codex,
    ];
    let combined = combine(Mode::Compare, &rubric3(), 2, &named(&replies)).unwrap();
    assert_eq!(combined.overall, Some(Better));
    assert_eq!(combined.agreeing, Some(2));
    let verdicts: Vec<_> = combined
        .criteria
        .iter()
        .map(|c| c.verdict.unwrap())
        .collect();
    // R2 splits better, same and worse one each: a tie, so same.
    assert_eq!(verdicts, [Better, Same, Better]);
    assert!(combined.dissent.contains(&Dissent {
        member: "M3".into(),
        criterion: Some("R2".into()),
        said: "worse".into(),
        why: Some("chips now unreadable in dark theme".into()),
    }));
    assert!(combined.dissent.contains(&Dissent {
        member: "M3".into(),
        criterion: None,
        said: "worse overall".into(),
        why: None,
    }));
    assert_eq!(
        combined.next,
        [
            Next {
                text: "Fix dark chips".into(),
                members: 2
            },
            Next {
                text: "Shorter copy".into(),
                members: 1
            }
        ]
    );
}

#[test]
fn a_two_member_split_is_same() {
    use Verdict::*;
    let replies = [
        compare([Better, Better, Better], Better, "a"),
        compare([Worse, Better, Better], Worse, "b"),
    ];
    let combined = combine(Mode::Compare, &rubric3(), 2, &named(&replies)).unwrap();
    assert_eq!(combined.criteria[0].verdict, Some(Same));
    assert_eq!(combined.overall, Some(Same));
}

#[test]
fn a_majority_first_place_wins_its_criterion_over_summed_positions() {
    let one = rubric(&["Only".into()]).unwrap();
    let replies = [
        rank(&["ABC"]),
        rank(&["ABC"]),
        rank(&["ABC"]),
        rank(&["BCA"]),
        rank(&["BCA"]),
    ];
    let combined = combine(Mode::Rank, &one, 3, &named(&replies)).unwrap();
    assert_eq!(combined.criteria[0].order, ["A", "B", "C"]);
    assert_eq!(combined.order, ["A", "B", "C"]);
    let dissenters: Vec<&str> = combined.dissent.iter().map(|d| d.member.as_str()).collect();
    assert_eq!(dissenters, ["M4", "M5"]);
    assert_eq!(combined.dissent[0].said, "B first");
}

#[test]
fn a_rank_tie_with_no_majority_goes_by_letter() {
    let one = rubric(&["Only".into()]).unwrap();
    let replies = [rank(&["ABC"]), rank(&["BCA"]), rank(&["CAB"])];
    let combined = combine(Mode::Rank, &one, 3, &named(&replies)).unwrap();
    assert_eq!(combined.criteria[0].order, ["A", "B", "C"]);
    assert_eq!(combined.order, ["A", "B", "C"]);
}

#[test]
fn the_overall_order_is_by_criteria_won_then_first_places() {
    let replies = [rank(&["AB", "AB", "BA"]), rank(&["AB", "AB", "BA"])];
    let combined = combine(Mode::Rank, &rubric3(), 2, &named(&replies)).unwrap();
    assert_eq!(combined.order, ["A", "B"]);
    assert_eq!(combined.won("A"), 2);
    // A criterion tie goes to the commit with more first places across all criteria.
    let tied = [rank(&["AB", "AB", "AB"]), rank(&["BA", "AB", "BA"])];
    let combined = combine(Mode::Rank, &rubric3(), 2, &named(&tied)).unwrap();
    assert_eq!(combined.criteria[0].order, ["A", "B"]);
}

#[test]
fn no_reply_combines_to_nothing() {
    assert_eq!(combine(Mode::Compare, &rubric3(), 2, &[]), None);
}

#[test]
fn a_rubric_has_one_to_eight_one_line_criteria() {
    assert!(rubric(&[]).is_err());
    assert!(rubric(&vec!["c".into(); 9]).is_err());
    assert!(rubric(&["".into()]).is_err());
    assert_eq!(rubric(&["Plain".into()]).unwrap()[0].id, "R1");
}

#[test]
fn a_criterion_a_why_and_a_next_hold_nothing_that_breaks_or_hides_a_line() {
    // Writes `line` in one of an agent's three lines and returns what is then kept of it.
    type Kept = fn(&str) -> Result<String>;
    fn replied(mut reply: Reply, why: bool, line: &str) -> Result<String> {
        match why {
            true => reply.criteria[1].why = line.into(),
            false => reply.next = line.into(),
        }
        let reply = reply.checked(Mode::Compare, &rubric3(), 2)?;
        Ok(match why {
            true => reply.criteria[1].why.clone(),
            false => reply.next,
        })
    }
    let lines: [(&str, Kept); 3] = [
        ("Criterion 1", |line| {
            Ok(rubric(&[line.into()])?[0].text.clone())
        }),
        ("R2's why", |line| {
            replied(compare([Verdict::Same; 3], Verdict::Same, "x"), true, line)
        }),
        ("next", |line| {
            replied(compare([Verdict::Same; 3], Verdict::Same, "x"), false, line)
        }),
    ];
    let broken = [
        '\n',
        '\r',
        '\u{b}',
        '\u{85}',
        '\u{2028}',
        '\u{2029}',
        '\u{61c}',
        '\u{200b}',
        '\u{202e}',
        '\u{2066}',
        '\u{e0041}',
    ];
    for (what, kept) in lines {
        for c in broken {
            let error = format!("{:#}", kept(&format!("one{c}two")).unwrap_err());
            assert!(
                error.starts_with(&format!("{what} must be one line")),
                "{c:?}: {error}"
            );
        }
        // What the check trims away is not kept.
        assert_eq!(kept("\u{2028}Clean\u{85}").unwrap(), "Clean", "{what}");
        let emoji = "⚠\u{fe0f} 👩\u{200d}💻 می\u{200c}شود";
        assert_eq!(kept(emoji).unwrap(), emoji, "{what}");
    }
}

/// A council's header is the human's, read from its saved file, so it keeps its rule.
#[test]
fn a_header_with_a_hidden_character_still_reads() {
    let text = UX.replace("UX council", "UX\u{200b} council");
    assert!(CouncilText::parse(&text).is_ok());
}

#[test]
fn the_subject_fits_the_mode() {
    let commits = |n: usize| (0..n).map(|i| format!("c{i}")).collect::<Vec<_>>();
    assert!(check_subject(Mode::Compare, &commits(2)).is_ok());
    assert!(check_subject(Mode::Compare, &commits(3)).is_err());
    assert!(check_subject(Mode::Rank, &commits(3)).is_ok());
    assert!(check_subject(Mode::Rank, &commits(4)).is_err());
    assert!(check_subject(Mode::Rank, &["a".into(), "a".into()]).is_err());
}

#[test]
fn members_sharing_a_provider_are_numbered() {
    let member = |provider| MemberRecord {
        seat: Seat::Claude,
        provider: Some(provider),
        duty: "d".into(),
        profile: None,
        session_id: None,
        worktrees: vec![],
        state: MemberState::Working,
        reason: None,
        replies: vec![],
        turns_without_reply: 0,
        replied_this_turn: false,
    };
    let names = member_names(&[
        member(Provider::Claude),
        member(Provider::Claude),
        member(Provider::Codex),
    ]);
    assert_eq!(names, ["Claude 1", "Claude 2", "Codex"]);
}
