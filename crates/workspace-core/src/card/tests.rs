use super::*;
use crate::{Attention, MergeRequest, PublishRequest, RetargetRequest};
use serde_json::{Value, json};

const OPEN: &str = "/ticket/pull_request";
const ASK: &str = "/ticket/publishing/ask";
const STEP: &str = "/ticket/publishing/step";

fn pr(number: u64, state: &str, base: &str) -> Value {
    json!({"number": number, "url": format!("https://github.com/harbor-labs/tidepool/pull/{number}"),
        "state": state, "draft": false, "base": base, "head": "9e03c1b000",
        "merge_state": "clean", "checks": "success", "unresolved_threads": 0,
        "comments": {"issue": 0, "review": 0, "threads": 0}})
}
fn finding(id: &str, severity: &str, focus: &str, status: &str, summary: &str) -> Value {
    json!({"id": id, "severity": severity, "location": "src/a.rs:1", "summary": summary,
        "trigger": "t", "evidence": "e", "focus": focus, "cycle": 5, "round": 1, "status": status})
}
/// The stored facts every case starts from: a first push an owner that is not allowed waits on,
/// with a merge and a retarget beside it.
fn facts() -> Value {
    json!({
        "ticket": {"id":"t","coordinator_id":"c","repository_id":"r",
            "title":"Store alert thresholds per station","brief":"B","worktree":"/w",
            "branch":"wiffletree/thresholds","state":"passed",
            "verification": {"cycle": 5, "max_rounds": 3, "outcome": "passed", "rounds": [
                {"round": 1, "commit": "9e03c1b000", "verifiers": [
                    {"session_id":"a","role":"tester","focus":"Tests","message_id":"m","result":"passed"}]}]},
            "ledger": [],
            "publishing": {"id":"r1","caller":"i","repository":"harbor-labs/tidepool",
                "push_url":"u","branch":"wiffletree/thresholds","base":"main",
                "commit":"9e03c1b000","cycle":5,"outcome":"passed",
                "size":"99 commits · 99 files changed","title":"Keep a threshold for each station",
                "body":"Stations had one.","step":"push","waiting":"item","ask":"not_allowed",
                "counts":{"commits":12,"files":9,"insertions":640,"deletions":31}},
            "merging": {"id":"m1","caller":"c","repository":"harbor-labs/tidepool","number":214,
                "branch":"wiffletree/thresholds","base":"feature/alerts","head":"9e03c1b000",
                "cycle":5,"method":"squash","read":{"checks":"success","mergeable":true},
                "stage":{"kind":"waiting_for_human","item":"item"}},
            "retargeting": {"id":"b1","caller":"c","repository":"harbor-labs/tidepool","number":88,
                "from":"feature/map","base":"main","asks":"main is protected: it is this repository’s base",
                "ask":"protected","waiting":"item"}},
        "repository": {"id":"r","name":"tidepool","path":"/code/tidepool","base":"origin/main",
            "github":{"owner":"harbor-labs","name":"tidepool","facts":{
                "name_with_owner":"harbor-labs/tidepool","organization":true,"fork":false,
                "public":true,"checked_at":1}}},
        "allowed": [], "always": false, "by": "implementer", "changed": false, "children": [],
        "down": {}
    })
}
fn patched(patches: &[(&str, Value)]) -> Value {
    let mut facts = facts();
    for (pointer, value) in patches {
        let (parent, key) = pointer.rsplit_once('/').unwrap();
        let parent = facts.pointer_mut(parent).unwrap();
        match value {
            Value::Null => _ = parent.as_object_mut().unwrap().remove(key),
            value => parent[key] = value.clone(),
        }
    }
    facts
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    P,
    M,
    R,
}
use Kind::{M, P, R};
fn card(kind: Kind, facts: &Value) -> Option<Card> {
    let ticket: Ticket = serde_json::from_value(facts["ticket"].clone()).unwrap();
    let repository: Repository = serde_json::from_value(facts["repository"].clone()).unwrap();
    let allowed: Vec<String> = serde_json::from_value(facts["allowed"].clone()).unwrap();
    let children: Vec<u64> = serde_json::from_value(facts["children"].clone()).unwrap();
    let down = serde_json::from_value(facts["down"].clone()).unwrap();
    match kind {
        P => publish_approval(&PublishFacts {
            down: &down,
            ticket: &ticket,
            request: ticket.publishing.as_ref().unwrap(),
            repository: &repository,
            allowed: &allowed,
            always_asks_now: facts["always"].as_bool().unwrap(),
            by: serde_json::from_value(facts["by"].clone()).unwrap(),
            branch_changed: facts["changed"].as_bool().unwrap(),
        }),
        M => merge_approval(&MergeFacts {
            down: &down,
            ticket: &ticket,
            request: ticket.merging.as_ref().unwrap(),
            repository: &repository,
            children: &children,
        }),
        R => retarget_approval(&RetargetFacts {
            ticket: &ticket,
            request: ticket.retargeting.as_ref().unwrap(),
            repository: &repository,
            allowed: &allowed,
            always_asks_now: facts["always"].as_bool().unwrap(),
        }),
    }
}
/// The host's own sentences, one part of the card to a line.
fn host_text(card: &Card) -> String {
    let mut lines = vec![card.ask.clone(), card.why.clone().unwrap_or_default()];
    for entry in &card.body {
        if let CardEntry::Fact { text, .. } = entry {
            lines.push(text.clone());
        }
    }
    for choice in &card.choices {
        lines.push(format!("{}: {}", choice.label, choice.does));
    }
    lines.join("\n")
}

/// A sentence, the facts that show it, and each change of one fact that leaves it out.
type Row<'a> = (&'a str, Kind, Vec<(&'a str, Value)>, Vec<(&'a str, Value)>);
fn check(rows: Vec<Row>) {
    for (sentence, kind, shown, breaks) in rows {
        let made = card(kind, &patched(&shown)).unwrap_or_else(|| panic!("no card: {sentence}"));
        let text = host_text(&made);
        assert!(text.contains(sentence), "not shown: {sentence}\n{text}");
        assert!(!breaks.is_empty(), "nothing leaves it out: {sentence}");
        for (pointer, value) in breaks {
            let mut without = shown.clone();
            without.push((pointer, value.clone()));
            let text = card(kind, &patched(&without)).map_or(String::new(), |c| host_text(&c));
            assert!(
                !text.contains(sentence),
                "still shown with {pointer} = {value}: {sentence}\n{text}"
            );
        }
    }
}
fn with<'a>(a: &[(&'a str, Value)], b: &[(&'a str, Value)]) -> Vec<(&'a str, Value)> {
    a.iter().chain(b).cloned().collect()
}

fn open_step() -> Vec<(&'static str, Value)> {
    vec![(STEP, json!("open_pull_request"))]
}
fn edit_step() -> Vec<(&'static str, Value)> {
    vec![
        (STEP, json!("edit_pull_request")),
        ("/ticket/publishing/edits", json!(221)),
        (OPEN, pr(221, "open", "tide-client")),
    ]
}
fn base_only() -> Vec<(&'static str, Value)> {
    with(
        &edit_step(),
        &[
            ("/ticket/publishing/retargets", json!(true)),
            ("/ticket/publishing/title", Value::Null),
            ("/ticket/publishing/body", Value::Null),
        ],
    )
}
fn blocked() -> Vec<(&'static str, Value)> {
    vec![
        ("/ticket/verification/outcome", json!("blocked")),
        ("/ticket/publishing/outcome", json!("blocked")),
        (
            "/ticket/ledger",
            json!([finding(
                "F1",
                "blocking",
                "Claude",
                "open",
                "Two alerts overwrite."
            )]),
        ),
    ]
}
fn blocked_ask() -> Vec<(&'static str, Value)> {
    with(&blocked(), &[(ASK, json!("blocked_review"))])
}
fn ended(state: &str, base: &str) -> Vec<(&'static str, Value)> {
    with(
        &open_step(),
        &[
            (ASK, json!("ended_pull_request")),
            (OPEN, pr(41, state, base)),
            ("/allowed", json!(["harbor-labs"])),
        ],
    )
}
fn waived(commits: &[&str]) -> (&'static str, Value) {
    (
        "/ticket/publishing/waived",
        json!({"reason": "Comments only: 1f09b2d.", "commits": commits}),
    )
}
const BASE: &str = "/repository/base";

#[test]
fn each_ask_is_shown_only_by_its_facts() {
    let another = "Open another pull request in harbor-labs/tidepool, into main?";
    let open = "Open a pull request in harbor-labs/tidepool, into main?";
    let push = "Push this ticket’s branch to harbor-labs/tidepool?";
    let push_to = "Push to #221 in harbor-labs/tidepool?";
    let open_pr = (OPEN, pr(221, "open", "main"));
    let no_findings = ("/ticket/ledger", json!([]));
    check(vec![
        (
            another,
            P,
            ended("merged", "main"),
            vec![
                (OPEN, Value::Null),
                (OPEN, pr(41, "open", "main")),
                (STEP, json!("push")),
            ],
        ),
        (
            open,
            P,
            open_step(),
            vec![(OPEN, pr(41, "closed", "main")), (STEP, json!("push"))],
        ),
        (
            push,
            P,
            vec![],
            vec![open_pr.clone(), (STEP, json!("open_pull_request"))],
        ),
        (
            push_to,
            P,
            vec![open_pr.clone()],
            vec![
                (OPEN, pr(221, "merged", "main")),
                (OPEN, Value::Null),
                (STEP, json!("open_pull_request")),
            ],
        ),
        (
            "Change the title and description of #221 in harbor-labs/tidepool?",
            P,
            edit_step(),
            vec![
                ("/ticket/publishing/title", Value::Null),
                ("/ticket/publishing/body", Value::Null),
                ("/ticket/publishing/retargets", json!(true)),
                (STEP, json!("push")),
            ],
        ),
        (
            "Move #221 from tide-client to main in harbor-labs/tidepool?",
            P,
            base_only(),
            vec![
                ("/ticket/publishing/title", json!("T")),
                ("/ticket/publishing/body", json!("B")),
                (OPEN, pr(220, "open", "tide-client")),
                (STEP, json!("push")),
            ],
        ),
        (
            "Publish to harbor-labs/tidepool although the review ended blocked?",
            P,
            with(&blocked_ask(), std::slice::from_ref(&no_findings)),
            vec![
                (ASK, json!("not_allowed")),
                ("/ticket/publishing/edits", json!(221)),
            ],
        ),
        (
            "Update #221 in harbor-labs/tidepool although the review ended blocked?",
            P,
            with(
                &blocked_ask(),
                &[
                    open_pr,
                    ("/ticket/publishing/edits", json!(221)),
                    no_findings.clone(),
                ],
            ),
            vec![
                (ASK, json!("always_ask")),
                ("/ticket/publishing/edits", Value::Null),
            ],
        ),
        (
            "Merge #214 into feature/alerts although the review ended blocked?",
            M,
            with(&blocked(), &[no_findings]),
            vec![
                blocked().remove(2),
                ("/ticket/verification/outcome", json!("passed")),
                ("/repository/protected_branches", json!(["feature/*"])),
            ],
        ),
        (
            "Merge #214 into feature/alerts?",
            M,
            vec![],
            vec![
                ("/ticket/verification/outcome", json!("blocked")),
                ("/repository/protected_branches", json!(["feature/*"])),
            ],
        ),
        (
            "Only you can merge #214 now",
            M,
            vec![("/repository/protected_branches", json!(["feature/*"]))],
            vec![("/repository/protected_branches", json!([]))],
        ),
        (
            "Move #88 from feature/map to main in harbor-labs/tidepool?",
            R,
            vec![],
            vec![
                ("/ticket/retargeting/number", Value::Null),
                ("/ticket/retargeting/ask", Value::Null),
            ],
        ),
    ]);
}

#[test]
fn each_why_is_shown_only_by_its_facts() {
    let not_allowed = "harbor-labs isn’t an owner you let Wiffletree publish to without asking.";
    let fork = "harbor-labs/tidepool is a fork you haven’t allowed.";
    let no_answer = "GitHub hasn’t answered for this repository.";
    let not_on_origin = "Its base main isn’t on origin.";
    let facts = "/repository/github/facts";
    let always = "Publishing is set to “Always ask first” here.";
    let other_reason = (ASK, json!("ended_pull_request"));
    let mut rows = vec![];
    // Each of not allowed's four for a publish and a retarget.
    for (kind, ask) in [(P, ASK), (R, "/ticket/retargeting/ask")] {
        let asked = vec![(ask, json!("not_allowed"))];
        let allowed = ("/allowed", json!(["Harbor-Labs"]));
        rows.extend([
            (
                not_allowed,
                kind,
                asked.clone(),
                vec![
                    allowed,
                    (facts, Value::Null),
                    (BASE, json!("main")),
                    ("/repository/github/facts/fork", json!(true)),
                ],
            ),
            (
                fork,
                kind,
                with(&asked, &[("/repository/github/facts/fork", json!(true))]),
                vec![
                    ("/allowed", json!(["harbor-labs/tidepool"])),
                    ("/repository/github/facts/fork", json!(false)),
                    (BASE, json!("main")),
                ],
            ),
            (
                no_answer,
                kind,
                with(&asked, &[(facts, Value::Null)]),
                vec![(facts, facts_of(false))],
            ),
            (
                not_on_origin,
                kind,
                with(&asked, &[(BASE, json!("main"))]),
                vec![(BASE, json!("origin/main")), (facts, Value::Null)],
            ),
        ]);
    }
    check(rows);
    let shown_alone = with(&blocked(), &[waived(&[]), other_reason.clone()]);
    check(vec![
        (
            "You approved the push; opening is a separate step.",
            P,
            with(&open_step(), &[("/ticket/publishing/approvals", json!(1))]),
            vec![
                ("/ticket/publishing/approvals", json!(0)),
                (STEP, json!("push")),
            ],
        ),
        (
            always,
            P,
            vec![
                (ASK, json!("always_ask")),
                ("/allowed", json!(["harbor-labs"])),
                ("/always", json!(true)),
            ],
            vec![("/always", json!(false))],
        ),
        (
            always,
            R,
            vec![
                ("/ticket/retargeting/ask", json!("always_ask")),
                ("/always", json!(true)),
            ],
            vec![
                ("/always", json!(false)),
                ("/ticket/retargeting/ask", json!("protected")),
                ("/ticket/retargeting/ask", json!("not_allowed")),
            ],
        ),
        (
            "The review ended blocked and nothing waives it.",
            P,
            blocked_ask(),
            vec![waived(&[]), (ASK, json!("not_allowed"))],
        ),
        (
            "This ticket’s pull request #41 was merged into tide-client, not main.",
            P,
            ended("merged", "tide-client"),
            vec![
                (OPEN, pr(41, "merged", "main")),
                (OPEN, pr(41, "closed", "tide-client")),
                (OPEN, pr(41, "open", "tide-client")),
                (OPEN, Value::Null),
            ],
        ),
        (
            "This ticket’s pull request #41 was already merged into main.",
            P,
            ended("merged", "main"),
            vec![
                (OPEN, pr(41, "merged", "dev")),
                (OPEN, pr(41, "closed", "main")),
                (OPEN, Value::Null),
            ],
        ),
        (
            "This ticket’s pull request #41 was closed without merging.",
            P,
            ended("closed", "main"),
            vec![
                (OPEN, pr(41, "merged", "main")),
                (OPEN, pr(41, "open", "main")),
                (OPEN, Value::Null),
            ],
        ),
        (
            "Wiffletree asks before it opens another for the same ticket.",
            P,
            ended("closed", "main"),
            vec![(ASK, json!("not_allowed")), (ASK, json!("blocked_review"))],
        ),
        (
            "The review ended blocked.",
            M,
            blocked(),
            vec![("/ticket/verification/outcome", json!("passed"))],
        ),
        (
            "The review ended blocked.",
            P,
            blocked(),
            vec![
                ("/ticket/publishing/outcome", json!("passed")),
                (ASK, json!("blocked_review")),
                ("/ticket/verification/cycle", json!(6)),
            ],
        ),
        (
            "A merge then needs you even when it’s waived.",
            M,
            with(&blocked(), &[("/ticket/merging/waived", json!("Later."))]),
            vec![
                ("/ticket/merging/waived", Value::Null),
                ("/ticket/merging/waived", json!(crate::APPROVED_WAIVER)),
                ("/ticket/verification/outcome", json!("passed")),
            ],
        ),
        (
            "It has 2 commits no review checked.",
            M,
            vec![(
                "/ticket/merging/unreviewed",
                json!(["1f09b2d0", "7c31e0a0"]),
            )],
            vec![
                ("/ticket/merging/unreviewed", json!([])),
                ("/ticket/merging/unreviewed", json!(["1f09b2d0"])),
            ],
        ),
        (
            "It has 1 commit no review checked.",
            P,
            with(&shown_alone, &[waived(&["1f09b2d0"])]),
            vec![waived(&[]), ("/ticket/publishing/outcome", json!("passed"))],
        ),
        (
            "feature/alerts is protected, and Wiffletree never merges into a protected branch.",
            M,
            vec![("/repository/protected_branches", json!(["feature/alerts"]))],
            vec![("/repository/protected_branches", json!(["feature/map"]))],
        ),
        (
            "main is protected: it’s this repository’s base.",
            R,
            vec![],
            vec![
                ("/ticket/retargeting/ask", json!("not_allowed")),
                ("/ticket/retargeting/asks", Value::Null),
            ],
        ),
    ]);
}
fn facts_of(public: bool) -> Value {
    json!({"name_with_owner":"harbor-labs/tidepool","organization":true,"fork":false,
        "public":public,"checked_at":1})
}

#[test]
fn each_fact_is_shown_only_while_it_is_true() {
    let same = with(
        &ended("merged", "tide-client"),
        &[("/ticket/publishing/same_as_ended", json!(41))],
    );
    let newer = ("/ticket/verification/cycle", json!(6));
    let outcome = ("/ticket/publishing/outcome", json!("blocked"));
    let public = "/repository/github/facts/public";
    let two = json!([
        finding("F1", "blocking", "Claude", "open", "A"),
        finding("F2", "non_blocking", "Style", "untriaged", "B"),
        finding("F3", "blocking", "Style", "fixed", "C"),
    ]);
    let moves = with(
        &edit_step(),
        &[("/ticket/publishing/retargets", json!(true))],
    );
    let blocked_moves = with(
        &blocked_ask(),
        &[
            ("/ticket/publishing/edits", json!(221)),
            (OPEN, pr(221, "open", "tide-client")),
            ("/ticket/publishing/retargets", json!(true)),
        ],
    );
    let main_unprotected = (BASE, json!("origin/dev"));
    let moves_text = "It moves #221 from tide-client to main.";
    let afterwards = "main is protected, so afterwards only you can merge #221.";
    let read = "/ticket/merging/read";
    let mut rows: Vec<Row> = vec![
        (
            "Review passed for this change.",
            P,
            vec![],
            vec![
                outcome.clone(),
                waived(&["1f09b2d0"]),
                ("/ticket/publishing/unreviewed", json!(["1f09b2d0"])),
                newer.clone(),
            ],
        ),
        (
            "Review passed. It’s the same change #41 merged.",
            P,
            same,
            vec![
                ("/ticket/publishing/same_as_ended", Value::Null),
                ("/ticket/publishing/same_as_ended", json!(42)),
                ("/ticket/publishing/unreviewed", json!(["1f09b2d0"])),
                outcome.clone(),
                waived(&["1f09b2d0"]),
                newer.clone(),
            ],
        ),
        (
            "Review passed, except 1 commit no review checked.",
            P,
            vec![waived(&["1f09b2d0"])],
            vec![
                waived(&[]),
                outcome.clone(),
                newer.clone(),
                waived(&["a", "b"]),
            ],
        ),
        (
            "1 problem still open.",
            P,
            blocked(),
            vec![
                ("/ticket/ledger", json!([])),
                ("/ticket/ledger", two.clone()),
                newer.clone(),
            ],
        ),
        // Whatever the review's outcome, for a publish as for a merge.
        (
            "1 problem still open.",
            P,
            blocked()[2..].to_vec(),
            vec![("/ticket/ledger", json!([])), newer.clone()],
        ),
        (
            "1 problem still open.",
            M,
            blocked()[2..].to_vec(),
            vec![("/ticket/ledger", json!([]))],
        ),
        (
            "Review passed, except 1 commit no review checked.",
            P,
            vec![("/ticket/publishing/unreviewed", json!(["1f09b2d0"]))],
            vec![
                ("/ticket/publishing/unreviewed", json!([])),
                outcome.clone(),
            ],
        ),
        (
            "2 problems still open.",
            P,
            with(&blocked(), &[("/ticket/ledger", two)]),
            vec![("/ticket/ledger", json!([]))],
        ),
        (
            "No problem is listed.",
            P,
            with(&blocked(), &[("/ticket/ledger", json!([]))]),
            vec![blocked().remove(2), newer.clone()],
        ),
        (
            "1 problem still open.",
            M,
            blocked(),
            vec![("/ticket/ledger", json!([]))],
        ),
        (
            "Not known: why #41 went there, or whether main already has this change.",
            P,
            ended("merged", "tide-client"),
            vec![
                (OPEN, pr(41, "merged", "main")),
                (OPEN, pr(41, "closed", "tide-client")),
                (ASK, json!("not_allowed")),
            ],
        ),
        (
            "Not known: whether main already has this change.",
            P,
            ended("merged", "main"),
            vec![
                (OPEN, pr(41, "merged", "dev")),
                (OPEN, pr(41, "closed", "main")),
                (ASK, json!("not_allowed")),
            ],
        ),
        (
            "Not known: who closed #41, or why.",
            P,
            ended("closed", "main"),
            vec![
                (OPEN, pr(41, "merged", "main")),
                (ASK, json!("not_allowed")),
            ],
        ),
        (
            "First push by Wiffletree for this ticket.",
            P,
            vec![],
            vec![
                ("/ticket/pushed", json!("4c2a9f1000")),
                (OPEN, pr(41, "closed", "main")),
                (STEP, json!("open_pull_request")),
            ],
        ),
        (
            afterwards,
            P,
            moves.clone(),
            vec![
                main_unprotected.clone(),
                ("/ticket/publishing/retargets", json!(false)),
                (STEP, json!("push")),
            ],
        ),
        (
            afterwards,
            P,
            blocked_moves.clone(),
            vec![
                main_unprotected.clone(),
                ("/ticket/publishing/retargets", json!(false)),
                (ASK, json!("not_allowed")),
            ],
        ),
        (
            "main is protected, so afterwards only you can merge #88.",
            R,
            vec![],
            vec![main_unprotected],
        ),
        (
            moves_text,
            P,
            moves,
            vec![
                ("/ticket/publishing/retargets", json!(false)),
                (OPEN, pr(220, "open", "tide-client")),
                (STEP, json!("push")),
            ],
        ),
        (
            moves_text,
            P,
            blocked_moves,
            vec![
                (ASK, json!("not_allowed")),
                ("/ticket/publishing/retargets", json!(false)),
            ],
        ),
        (
            "GitHub, last read: checks passed, no conflict.",
            M,
            vec![],
            vec![
                (read, Value::Null),
                ("/ticket/merging/read/checks", json!("failure")),
                ("/ticket/merging/read/mergeable", json!(false)),
                ("/repository/protected_branches", json!(["feature/*"])),
            ],
        ),
        (
            "GitHub, last read: no checks, conflict not worked out yet.",
            M,
            vec![(read, json!({"checks":"none","mergeable":false}))],
            vec![("/ticket/merging/read/mergeable", json!(true))],
        ),
        (
            "A newer review started.",
            P,
            vec![newer.clone()],
            vec![("/ticket/verification/cycle", json!(5))],
        ),
        (
            "The branch changed since this was asked.",
            P,
            vec![("/changed", json!(true))],
            vec![("/changed", json!(false))],
        ),
        (
            "This wouldn’t ask now.",
            P,
            vec![("/allowed", json!(["harbor-labs"]))],
            vec![
                ("/allowed", json!([])),
                ("/always", json!(true)),
                newer.clone(),
            ],
        ),
        // The reason that came since, beside the one the item was raised with.
        (
            "harbor-labs isn’t an owner you let Wiffletree publish to without asking.",
            P,
            blocked_ask(),
            vec![("/allowed", json!(["harbor-labs"])), newer.clone()],
        ),
        (
            "Publishing is set to “Always ask first” here.",
            P,
            with(&ended("closed", "main"), &[("/always", json!(true))]),
            vec![("/always", json!(false)), newer],
        ),
    ];
    for kind in [P, M, R] {
        rows.extend([
            (
                "Anyone can read harbor-labs/tidepool.",
                kind,
                vec![],
                vec![(public, json!(false)), ("/repository/github", Value::Null)],
            ),
            (
                "harbor-labs/tidepool is private.",
                kind,
                vec![(public, json!(false))],
                vec![(public, json!(true))],
            ),
            (
                "Whether harbor-labs/tidepool is public isn’t known.",
                kind,
                vec![("/repository/github", Value::Null)],
                vec![(
                    "/repository/github",
                    json!({"owner":"harbor-labs","name":"tidepool","facts":facts_of(false)}),
                )],
            ),
        ]);
    }
    check(rows);
    // An edit that only moves the base names both in its ask.
    assert!(!host_text(&card(P, &patched(&base_only())).unwrap()).contains(moves_text));
    assert!(host_text(&card(P, &patched(&base_only())).unwrap()).contains(afterwards));
}

#[test]
fn each_consequence_is_shown_only_by_its_facts() {
    let open_pr = (OPEN, pr(221, "open", "main"));
    let edits = ("/ticket/publishing/edits", json!(221));
    let retargets = ("/ticket/publishing/retargets", json!(true));
    let title = "/ticket/publishing/title";
    let body = "/ticket/publishing/body";
    let counts = "/ticket/publishing/counts";
    let since = (
        counts,
        json!({"commits":1,"files":1,"insertions":1,"deletions":0,"since_push":true}),
    );
    let step_open = (STEP, json!("open_pull_request"));
    let gone = ("/changed", json!(true));
    let newer = ("/ticket/verification/cycle", json!(6));
    let blocked_update = with(&blocked_ask(), &[open_pr.clone(), edits.clone()]);
    let asked_before_opening = "You’re asked again before a pull request opens.";
    check(vec![
        (
            "Don’t push: sends nothing. It can be asked again.",
            P,
            vec![],
            vec![step_open.clone(), open_pr.clone()],
        ),
        (
            "sends nothing. #221 stays as it is. It can be asked again.",
            P,
            vec![open_pr.clone()],
            vec![(OPEN, Value::Null)],
        ),
        (
            "Don’t open: opens nothing. The branch stays on GitHub. It can be asked again.",
            P,
            open_step(),
            vec![(STEP, json!("push"))],
        ),
        (
            "Don’t change: leaves #221’s words alone. The branch on GitHub already has this commit. It can be asked again.",
            P,
            edit_step(),
            vec![retargets.clone(), (STEP, json!("push"))],
        ),
        (
            "leaves #221’s words and base alone.",
            P,
            with(&edit_step(), std::slice::from_ref(&retargets)),
            vec![("/ticket/publishing/retargets", json!(false))],
        ),
        (
            "Don’t move: leaves #221 on tide-client.",
            P,
            base_only(),
            vec![(title, json!("T")), (OPEN, pr(220, "open", "tide-client"))],
        ),
        (
            "Don’t publish: sends nothing. It can be asked again.",
            P,
            blocked_ask(),
            vec![(ASK, json!("not_allowed"))],
        ),
        (
            "Don’t update: sends nothing. #221 stays as it is. It can be asked again.",
            P,
            blocked_update.clone(),
            vec![(OPEN, Value::Null), (ASK, json!("not_allowed"))],
        ),
        (
            "Don’t merge: leaves #214 open and the ticket not accepted. It can be asked again.",
            M,
            vec![],
            vec![("/repository/protected_branches", json!(["feature/*"]))],
        ),
        (
            "Don’t move: leaves #88 on feature/map. It can be asked again.",
            R,
            vec![],
            vec![("/ticket/retargeting/from", json!("dev"))],
        ),
        (
            "Push once: puts the branch on GitHub at this commit: 12 commits, 9 files since its base.",
            P,
            vec![],
            vec![
                open_pr.clone(),
                (counts, Value::Null),
                since.clone(),
                step_open.clone(),
                gone.clone(),
                newer.clone(),
            ],
        ),
        (
            "puts the branch on GitHub at this commit.",
            P,
            vec![(counts, Value::Null)],
            vec![since.clone()],
        ),
        (
            "at this commit: 1 commit, 1 file since the last push.",
            P,
            vec![since.clone()],
            vec![
                ("/ticket/publishing/counts/since_push", json!(false)),
                (counts, Value::Null),
            ],
        ),
        (
            asked_before_opening,
            P,
            vec![],
            vec![
                (title, Value::Null),
                edits.clone(),
                gone.clone(),
                step_open.clone(),
                (ASK, json!("blocked_review")),
            ],
        ),
        (
            asked_before_opening,
            P,
            vec![(ASK, json!("always_ask"))],
            vec![(title, Value::Null), gone.clone()],
        ),
        (
            asked_before_opening,
            P,
            vec![
                (ASK, json!("ended_pull_request")),
                (OPEN, pr(41, "closed", "main")),
            ],
            vec![(OPEN, Value::Null)],
        ),
        (
            "Push once: updates #221 to this commit: 1 commit, 1 file since the last push.",
            P,
            vec![open_pr.clone(), since],
            vec![(OPEN, Value::Null), gone.clone(), newer.clone()],
        ),
        (
            "Update anyway: updates #221 to this commit: 12 commits, 9 files since its base, and changes its title and description, without asking again.",
            P,
            blocked_update.clone(),
            vec![
                (body, Value::Null),
                (counts, Value::Null),
                (ASK, json!("not_allowed")),
                gone.clone(),
                newer.clone(),
            ],
        ),
        (
            "Publish anyway: pushes 12 commits, 9 files since its base and opens a pull request into main, without asking again. Nothing is merged.",
            P,
            blocked_ask(),
            vec![
                (counts, Value::Null),
                edits.clone(),
                (ASK, json!("not_allowed")),
                step_open.clone(),
                gone.clone(),
                newer.clone(),
            ],
        ),
        (
            "Open pull request: opens one from the branch on GitHub. Nothing is merged.",
            P,
            ended("closed", "main"),
            vec![(ASK, json!("not_allowed")), gone.clone(), newer.clone()],
        ),
        (
            "Open pull request: posts the title and description. Nothing is merged.",
            P,
            open_step(),
            vec![
                (ASK, json!("ended_pull_request")),
                gone.clone(),
                newer.clone(),
            ],
        ),
        (
            "Update: replaces the title and description on GitHub. Nothing is merged.",
            P,
            edit_step(),
            vec![
                (body, Value::Null),
                (title, Value::Null),
                retargets.clone(),
                gone.clone(),
            ],
        ),
        (
            "replaces the title on GitHub.",
            P,
            with(&edit_step(), &[(body, Value::Null)]),
            vec![(body, json!("B"))],
        ),
        (
            "replaces the description on GitHub.",
            P,
            with(&edit_step(), &[(title, Value::Null)]),
            vec![(title, json!("T"))],
        ),
        (
            "#221 opens into main from then on.",
            P,
            with(&edit_step(), std::slice::from_ref(&retargets)),
            vec![("/ticket/publishing/retargets", json!(false)), gone.clone()],
        ),
        (
            "#221 opens into main from then on.",
            P,
            with(&blocked_update, &[retargets]),
            vec![
                ("/ticket/publishing/retargets", json!(false)),
                (ASK, json!("not_allowed")),
            ],
        ),
        (
            "Move: opens #221 into main from then on. Nothing is merged.",
            P,
            base_only(),
            vec![(title, json!("T")), gone.clone()],
        ),
        (
            "Move: opens #88 into main from then on. Its reviews then compare with main. Nothing is merged.",
            R,
            vec![],
            vec![("/ticket/retargeting/number", json!(87))],
        ),
        (
            "Merge: merges #214 and accepts the ticket if it still can. If the head, checks or review change first, nothing is merged.",
            M,
            vec![],
            vec![
                ("/repository/protected_branches", json!(["feature/*"])),
                ("/children", json!([215])),
            ],
        ),
        (
            "Then moves #215, stacked on it, to feature/alerts.",
            M,
            vec![("/children", json!([215]))],
            vec![("/children", json!([]))],
        ),
        (
            "Open on GitHub ↗: shows #214 there. It answers nothing here.",
            M,
            vec![
                ("/repository/protected_branches", json!(["feature/*"])),
                (OPEN, pr(214, "open", "feature/alerts")),
            ],
            vec![
                ("/repository/protected_branches", json!([])),
                (OPEN, pr(215, "open", "feature/alerts")),
                (OPEN, Value::Null),
                (
                    "/ticket/pull_request/url",
                    json!("https://github.com.evil.example/pull/214"),
                ),
            ],
        ),
    ]);
}

#[test]
fn the_unlisted_sentences_are_shown_only_by_their_facts() {
    let later = with(&blocked_ask(), &open_step());
    // With nothing left to say there is no why, and the order of the rest is as it was.
    for (kind, ask, says) in [
        (P, ASK, "This wouldn’t ask now."),
        (R, "/ticket/retargeting/ask", ""),
    ] {
        let off = [
            (ask, json!("always_ask")),
            ("/allowed", json!(["harbor-labs"])),
        ];
        let on = with(&off, &[("/always", json!(true))]);
        let (off, on) = (
            card(kind, &patched(&off)).unwrap(),
            card(kind, &patched(&on)).unwrap(),
        );
        assert_eq!(off.why, None);
        assert!(on.why.is_some() && on.bytes() <= MAX_CARD_BYTES);
        let kept: Vec<_> = (off.body.iter())
            .filter(|entry| !matches!(entry, CardEntry::Fact { text, .. } if text == says))
            .collect();
        assert_eq!(kept, on.body.iter().collect::<Vec<_>>());
        assert_ne!(off.revision, on.revision);
    }
    // Without the numbers a blocked review's card is whole, and no size is made up.
    let none = ("/ticket/publishing/counts", Value::Null);
    let updates = with(
        &blocked_ask(),
        &[
            (OPEN, pr(221, "open", "main")),
            ("/ticket/publishing/edits", json!(221)),
            none.clone(),
        ],
    );
    let opens = with(&blocked_ask(), &[none]);
    let stored = json!({"commits":12,"files":9,"insertions":640,"deletions":31});
    for shown in [&opens, &updates] {
        let card = card(P, &patched(shown)).unwrap();
        assert!(card.can_approve());
        assert!(
            !host_text(&card).contains("commits, "),
            "{}",
            host_text(&card)
        );
    }
    check(vec![
        (
            "Publish anyway: pushes this commit and opens a pull request into main, without asking again. Nothing is merged.",
            P,
            opens,
            vec![("/ticket/publishing/counts", stored.clone())],
        ),
        (
            "Update anyway: updates #221 to this commit and changes its title and description, without asking again. Nothing is merged.",
            P,
            updates,
            vec![("/ticket/publishing/counts", stored)],
        ),
    ]);
    let push_then_edit = vec![
        (OPEN, pr(221, "open", "main")),
        ("/ticket/publishing/edits", json!(221)),
    ];
    let many: Vec<u64> = (1..=5).collect();
    let no_base = with(&base_only(), &[(OPEN, pr(220, "open", "tide-client"))]);
    check(vec![
        (
            "Publish anyway: opens a pull request into main. Nothing is merged.",
            P,
            later,
            vec![
                (ASK, json!("not_allowed")),
                (STEP, json!("push")),
                ("/changed", json!(true)),
            ],
        ),
        (
            "You’re asked again before its title and description change.",
            P,
            push_then_edit.clone(),
            vec![
                (ASK, json!("ended_pull_request")),
                ("/ticket/publishing/body", Value::Null),
                (STEP, json!("edit_pull_request")),
            ],
        ),
        (
            "You’re asked again before its title changes.",
            P,
            with(&push_then_edit, &[("/ticket/publishing/body", Value::Null)]),
            vec![("/ticket/publishing/body", json!("B"))],
        ),
        (
            "Change the base of #221 in harbor-labs/tidepool?",
            P,
            no_base,
            vec![(OPEN, pr(221, "open", "tide-client"))],
        ),
        (
            "Then moves 5 pull requests stacked on it to feature/alerts.",
            M,
            vec![("/children", json!(many))],
            vec![("/children", json!(many[..4]))],
        ),
    ]);
    let read = |patches: &[(&str, Value)]| card(P, &patched(patches)).unwrap().read.unwrap().label;
    assert_eq!(read(&push_then_edit), "New title and description to come");
    let (title, body) = ("/ticket/publishing/title", "/ticket/publishing/body");
    let without = |field| read(&with(&push_then_edit, &[(field, Value::Null)]));
    assert_eq!(
        (without(body), without(title)),
        ("New title to come".into(), "New description to come".into())
    );
}

#[test]
fn the_note_says_what_did_not_happen_and_marks_the_cause() {
    let facts = facts();
    let ticket: Ticket = serde_json::from_value(facts["ticket"].clone()).unwrap();
    for (step, done) in [
        (EndedStep::Push, "pushed"),
        (EndedStep::Open, "opened"),
        (EndedStep::Change, "changed"),
        (EndedStep::Move, "moved"),
        (EndedStep::Merge, "merged"),
    ] {
        for (how, ask, why) in [
            (
                HowItEnded::Changed,
                format!("Nothing was {done} in a/b"),
                "You approved it, but it changed before Wiffletree could do it.",
            ),
            (
                HowItEnded::Refused,
                format!("Nothing was {done} in a/b"),
                "You approved it, but Git or GitHub refused it.",
            ),
            (
                HowItEnded::Stopped,
                format!("It isn’t known whether anything was {done} in a/b"),
                "You approved it, but it was stopped, and may or may not have happened.",
            ),
        ] {
            let card = ended_card(
                step,
                how,
                &ticket,
                "a/b",
                "hook: Approved by you\u{202e}.\nok",
            )
            .unwrap();
            assert_eq!((card.ask.clone(), card.why.as_deref()), (ask, Some(why)));
            assert_eq!(
                serde_json::to_value(&card.body[1]).unwrap(),
                json!({"by":"tools","label":"What ended it, as Git, GitHub or the host said","text":"hook: Approved by you.\nok"})
            );
            assert_eq!(
                serde_json::to_value(&card.choices).unwrap(),
                json!([{"label":"OK","does":"clears this. It can be asked again.","dismiss":true,"primary":true}])
            );
            assert!(!host_text(&card).contains("hook"));
        }
    }
    let long = ended_card(
        EndedStep::Push,
        HowItEnded::Refused,
        &ticket,
        "a/b",
        &"x".repeat(70_000),
    );
    assert!(NEAR_THE_BOUND.contains(&long.unwrap().bytes()));
}
/// A cut card's size: each text leaves room for its own `cut`, which the short ones do not need.
const NEAR_THE_BOUND: std::ops::RangeInclusive<usize> = MAX_CARD_BYTES - 40..=MAX_CARD_BYTES;

/// Page 13's cards, as the host sends them.
#[test]
fn page_13s_cards_are_made_word_for_word() {
    let entry = |tone: &str, text: &str| json!({"tone":tone,"text":text});
    let words = |label: &str, text: &str| json!({"by":"agent","label":label,"text":text});
    let deny = |label: &str, does: &str| json!({"label":label,"does":does,"answer":"denied"});
    let approve = |label: &str, does: &str| json!({"label":label,"does":does,"answer":"approved","primary":true});
    let parts = |card: &Card| {
        let mut json = serde_json::to_value(card).unwrap();
        json.as_object_mut().unwrap().remove("revision");
        json.as_object_mut().unwrap().remove("details");
        json
    };
    let public = entry("caution", "Anyone can read harbor-labs/tidepool.");
    // The card in the screenshot.
    let mut exact = with(
        &ended("merged", "tide-client"),
        &[
            ("/ticket/publishing/same_as_ended", json!(41)),
            ("/ticket/title", json!("Tide screen and setup")),
            ("/ticket/publishing/title", json!("Tide screen and setup")),
        ],
    );
    let card_of = |patches: &[(&'static str, Value)]| card(P, &patched(patches)).unwrap();
    let made = card_of(&exact);
    assert_eq!(
        parts(&made),
        json!({"kind":"publish",
            "ask":"Open another pull request in harbor-labs/tidepool, into main?",
            "why":"This ticket’s pull request #41 was merged into tide-client, not main. Wiffletree asks before it opens another for the same ticket.",
            "body":[words("Ticket","Tide screen and setup"),
                entry("unknown","Not known: why #41 went there, or whether main already has this change."),
                public,
                entry("good","Review passed. It’s the same change #41 merged.")],
            "choices":[deny("Don’t open","opens nothing. The branch stays on GitHub. It can be asked again."),
                approve("Open pull request","opens one from the branch on GitHub. Nothing is merged.")],
            "read":{"by":"implementer","label":"Title and description","from":"publishing"}})
    );
    assert_eq!(
        serde_json::to_value(&made.details).unwrap(),
        json!([{"label":"Size","value":"12 commits, 9 files, +640 −31"},
            {"label":"Review","value":"Cycle 5 passed at this commit · Tests"},
            {"label":"Branches","value":"wiffletree/thresholds → main"},
            {"label":"Repository","value":"harbor-labs/tidepool"},
            {"label":"Commit","value":"9e03c1b"}])
    );
    // Another title than the ticket's is quoted, and only the description is left to open.
    exact.push(("/ticket/publishing/title", json!("Tides")));
    let quoted = parts(&card_of(&exact));
    assert_eq!(
        quoted["body"][1],
        json!({"by":"implementer","label":"Pull request title","from":"publishing.title"})
    );
    assert_eq!(quoted["read"]["label"], "Description");

    // A blocked review: one approval covers all of it.
    let blocked = with(
        &blocked_ask(),
        &[
            ("/allowed", json!(["harbor-labs"])),
            ("/ticket/pushed", json!("old")),
        ],
    );
    assert_eq!(
        parts(&card_of(&blocked)),
        json!({"kind":"publish",
            "ask":"Publish to harbor-labs/tidepool with 1 blocking finding open?",
            "why":"The review ended blocked and nothing waives it.",
            "body":[words("Ticket","Store alert thresholds per station"),
                entry("danger","1 problem still open."),
                words("Claude’s finding, blocking","Two alerts overwrite."),
                public],
            "choices":[deny("Don’t publish","sends nothing. It can be asked again."),
                approve("Publish anyway","pushes 12 commits, 9 files since its base and opens a pull request into main, without asking again. Nothing is merged.")],
            "read":{"by":"implementer","label":"Title and description","from":"publishing"}})
    );
    // An untriaged finding says so, and a merge names its waiver.
    let merge = with(
        &self::blocked(),
        &[
            (
                "/ticket/ledger",
                json!([finding(
                    "F1",
                    "blocking",
                    "Claude",
                    "untriaged",
                    "A retry sends twice."
                )]),
            ),
            ("/ticket/merging/waived", json!("The retry lands next.")),
            ("/children", json!([215])),
        ],
    );
    assert_eq!(
        parts(&card(M, &patched(&merge)).unwrap()),
        json!({"kind":"merge",
            "ask":"Merge #214 into feature/alerts with 1 blocking finding open?",
            "why":"The review ended blocked. A merge then needs you even when it’s waived.",
            "body":[words("Ticket","Store alert thresholds per station"),
                entry("danger","1 problem still open."),
                words("Claude’s finding, not triaged","A retry sends twice."),
                words("Waiver","The retry lands next."),
                entry("good","GitHub, last read: checks passed, no conflict."),
                public],
            "choices":[deny("Don’t merge","leaves #214 open and the ticket not accepted. It can be asked again."),
                approve("Merge","merges #214 and accepts the ticket if it still can. Then moves #215, stacked on it, to feature/alerts. If the head, checks or review change first, nothing is merged.")]})
    );
    // With commits no review checked, Details do not say that the reviewed one has their changes.
    for (kind, head, unreviewed) in [
        (
            P,
            "/ticket/publishing/commit",
            "/ticket/publishing/unreviewed",
        ),
        (M, "/ticket/merging/head", "/ticket/merging/unreviewed"),
    ] {
        let review = |patches: &[(&'static str, Value)]| {
            let details = card(kind, &patched(patches)).unwrap().details;
            let row = details.into_iter().find(|row| row.label == "Review");
            row.unwrap().value
        };
        let same_patch = [(head, json!("7c31e0a000"))];
        assert!(review(&same_patch).contains("has the same changes as this commit"));
        let past = with(&same_patch, &[(unreviewed, json!(["7c31e0a000"]))]);
        assert_eq!(review(&past), "Cycle 5 passed at 9e03c1b · Tests");
    }
    // A triaged finding says its own severity.
    let triaged = json!([finding("F1", "non_blocking", "Style", "fix_now", "Feet.")]);
    let triaged = with(&merge, &[("/ticket/ledger", triaged)]);
    let triaged = parts(&card(M, &patched(&triaged)).unwrap());
    assert_eq!(
        triaged["body"][2],
        words("Style’s finding, non-blocking", "Feet.")
    );
    // With another reason the earlier pull request is a caution, as that answer opens one too.
    let earlier = with(&blocked, &[(OPEN, pr(45, "closed", "main"))]);
    assert!(
        parts(&card_of(&earlier))["body"]
            .as_array()
            .unwrap()
            .contains(&entry(
                "caution",
                "This ticket’s pull request #45 was closed without merging."
            ))
    );
    // The reason itself is said once.
    let once = serde_json::to_string(&card_of(&ended("closed", "main"))).unwrap();
    assert_eq!(once.matches("was closed without merging").count(), 1);
    // The same after its base became protected: no Merge, and nothing to ask again.
    let m3 = with(
        &merge,
        &[
            ("/repository/protected_branches", json!(["feature/*"])),
            (OPEN, pr(214, "open", "feature/alerts")),
        ],
    );
    let m3 = card(M, &patched(&m3)).unwrap();
    assert!(!m3.can_approve());
    assert_eq!(
        parts(&m3)["choices"],
        json!([deny("Don’t merge","leaves #214 open and the ticket not accepted."),
            {"label":"Open on GitHub ↗","does":"shows #214 there. It answers nothing here.",
             "url":"https://github.com/harbor-labs/tidepool/pull/214","primary":true}])
    );
    assert!(
        !serde_json::to_string(&m3)
            .unwrap()
            .contains("not protected")
    );
    assert_eq!(
        parts(&card(R, &facts()).unwrap()),
        json!({"kind":"retarget",
            "ask":"Move #88 from feature/map to main in harbor-labs/tidepool?",
            "why":"main is protected: it’s this repository’s base.",
            "body":[words("Ticket","Store alert thresholds per station"),
                entry("caution","main is protected, so afterwards only you can merge #88."), public],
            "choices":[deny("Don’t move","leaves #88 on feature/map. It can be asked again."),
                approve("Move","opens #88 into main from then on. Its reviews then compare with main. Nothing is merged.")]})
    );
}

const ROUNDS: &str = "/ticket/verification/rounds";
const REASON: &str = "/ticket/publishing/reason";
const MERGE_REASON: &str = "/ticket/merging/reason";
fn verifiers(runs: &[Value]) -> Value {
    json!([{"round": 1, "commit": "9e03c1b000", "verifiers": runs}])
}
fn verifier(id: &str, focus: &str, result: &str) -> Value {
    json!({"session_id": id, "role": "reviewer", "focus": focus, "message_id": "m",
        "result": result})
}
fn held_back(focus: &str, blocked_on: &str) -> Value {
    let mut run = verifier("h", focus, "blocked");
    run["blocked_on"] = json!(blocked_on);
    run
}
/// A blocked review where one held back and one never reported, without a finding.
fn unsigned(cause: Option<&str>) -> Vec<(&'static str, Value)> {
    let runs = [
        held_back("Codex", "Needs the migration."),
        verifier("d", "PR keeper", "pending"),
    ];
    let mut facts = with(
        &blocked_ask(),
        &[
            (ROUNDS, verifiers(&runs)),
            ("/ticket/ledger", json!([])),
            (
                REASON,
                json!({"by": "project_orchestrator", "text": "It can wait."}),
            ),
            (MERGE_REASON, json!("It can wait.")),
        ],
    );
    facts.extend(cause.map(|cause| ("/down", json!({"d": cause}))));
    facts
}
fn marked(card: &Card) -> Vec<(By, String, String)> {
    (card.body.iter())
        .filter_map(|entry| match entry {
            CardEntry::Words {
                by,
                label,
                text: Some(text),
                ..
            } => Some((*by, label.clone(), text.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_blocked_review_names_what_it_lacks_and_why_wiffletree_asks() {
    let newer = ("/ticket/verification/cycle", json!(6));
    let all_passed = (ROUNDS, verifiers(&[verifier("a", "Tests", "passed")]));
    let passed = ("/ticket/verification/outcome", json!("passed"));
    let note = crate::NOT_SIGNED_OFF_NOTE;
    let missing = "without sign-off from Codex and PR keeper";
    let with_finding = with(&unsigned(None), &[blocked().remove(2)]);
    let protected = ("/repository/protected_branches", json!(["feature/*"]));
    let pr_open = [
        (OPEN, pr(221, "open", "main")),
        ("/ticket/publishing/edits", json!(221)),
    ];
    let publish = format!("Publish to harbor-labs/tidepool {missing}?");
    let update = format!("Update #221 in harbor-labs/tidepool {missing}?");
    let both = format!("{missing} and with 1 blocking finding open?");
    let push = format!("Push this ticket’s branch to harbor-labs/tidepool {missing}?");
    let merge = format!("Merge #214 into feature/alerts {missing}?");
    let publish_why = format!("The review ended blocked and nothing waives it. {note}");
    let merge_why = format!("The review ended blocked. {note}");
    let off = vec![
        newer.clone(),
        all_passed.clone(),
        waived(&[]),
        passed.clone(),
    ];
    let merge_off = vec![all_passed.clone(), passed.clone()];
    let not_allowed = with(&unsigned(None), &[(ASK, json!("not_allowed"))]);
    let findings_only = with(&blocked_ask(), std::slice::from_ref(&all_passed));
    let mut no_note = off.clone();
    no_note.push((ASK, json!("not_allowed")));
    let mut merge_no_note = merge_off.clone();
    merge_no_note.push(protected.clone());
    check(vec![
        (&publish, P, unsigned(None), off.clone()),
        (&update, P, with(&unsigned(None), &pr_open), off.clone()),
        (
            &both,
            P,
            with_finding.clone(),
            vec![("/ticket/ledger", json!([]))],
        ),
        (
            &both,
            M,
            with_finding,
            vec![("/ticket/ledger", json!([])), protected],
        ),
        (&push, P, not_allowed, off.clone()),
        (&publish_why, P, unsigned(None), no_note),
        (&merge, M, unsigned(None), merge_off.clone()),
        (&merge_why, M, unsigned(None), merge_no_note),
        (
            "although the review ended blocked?",
            P,
            with(&findings_only, &[waived(&[])]),
            vec![("/ticket/publishing/waived", Value::Null)],
        ),
    ]);
    // Four are still named, each in its own sentence.
    let four = [("/children", json!([1, 2, 3, 4]))];
    let does = card(M, &patched(&four))
        .unwrap()
        .choices
        .pop()
        .unwrap()
        .does;
    assert_eq!(does.matches(", stacked on it, to ").count(), 4);
    // Asked for another reason, the item does not say that this is why.
    let other = with(&unsigned(None), &[(ASK, json!("not_allowed"))]);
    let why = card(P, &patched(&other)).unwrap().why.unwrap();
    assert!(!why.contains(note), "{why}");
    // With findings alone the coordinator could waive it, so the note would be false.
    for kind in [P, M] {
        let why = card(kind, &patched(&findings_only)).unwrap().why.unwrap();
        assert!(!why.contains(note), "{why}");
    }
    // A blocked merge's waiver gives way to the note, which says the same of it.
    let waiver = with(&unsigned(None), &[("/ticket/merging/waived", json!("W"))]);
    let why = card(M, &patched(&waiver)).unwrap().why;
    assert_eq!(why.as_deref(), Some(merge_why.as_str()));
}

#[test]
fn each_verifier_that_did_not_sign_off_is_drawn_with_its_own_words_marked() {
    for kind in [P, M] {
        let made = card(kind, &patched(&unsigned(Some("it was stopped")))).unwrap();
        assert!(
            host_text(&made).contains("\nDidn’t run: PR keeper never reported · it was stopped.\n")
        );
        assert_eq!(
            marked(&made)[1..],
            [
                (
                    By::Agent,
                    "Held back · Codex, in its own words".into(),
                    "Needs the migration.".into()
                ),
                (
                    By::Coordinator,
                    "Why you · The coordinator, in its own words".into(),
                    "It can wait.".into()
                )
            ]
        );
    }
    let label = |by: &str| {
        let reason = json!({"by": by, "text": "R"});
        let made = card(P, &patched(&with(&unsigned(None), &[(REASON, reason)]))).unwrap();
        let (by, label, _) = marked(&made).pop().unwrap();
        (by, label)
    };
    assert_eq!(
        label("implementer"),
        (
            By::Implementer,
            "Why you · The implementer, in its own words".into()
        )
    );
    assert_eq!(
        label("reviewer"),
        (By::Agent, "Why you · An agent, in its own words".into())
    );
    // None of it once the review is not the request's, or is not blocked.
    let newer = with(&unsigned(None), &[("/ticket/verification/cycle", json!(6))]);
    let passed = with(
        &unsigned(None),
        &[
            ("/ticket/verification/outcome", json!("passed")),
            ("/ticket/publishing/outcome", json!("passed")),
        ],
    );
    let with_finding = with(&passed, &[blocked().remove(2)]);
    for (kind, facts) in [
        (P, &newer),
        (P, &passed),
        (M, &passed),
        (P, &with_finding),
        (M, &with_finding),
    ] {
        let json = serde_json::to_string(&card(kind, &patched(facts)).unwrap()).unwrap();
        for text in ["Held back", "Didn’t run", "Why you", "sign-off", "sign off"] {
            assert!(!json.contains(text), "{text}: {json}");
        }
    }
    // Three are named and the others counted.
    for (count, more, fact) in [
        (3, "C0, C1 and C2?", ""),
        (4, "C2 and 1 more?", "\n1 more verifier didn’t sign off.\n"),
        (5, "C2 and 2 more?", "\n2 more verifiers didn’t sign off.\n"),
    ] {
        let runs: Vec<Value> = (0..count)
            .map(|i| {
                let mut run = held_back(&format!("C{i}"), "W");
                run["session_id"] = json!(i.to_string());
                run
            })
            .collect();
        let facts = with(&unsigned(None), &[(ROUNDS, verifiers(&runs))]);
        for kind in [P, M] {
            let text = host_text(&card(kind, &patched(&facts)).unwrap());
            assert!(text.contains(more), "{text}");
            assert!(text.contains(fact), "{text}");
            assert_eq!(text.contains("didn’t sign off."), !fact.is_empty());
        }
    }
}

/// Only a cause that is, whole, one of the host's own sentences stands as a fact.
#[test]
fn a_cause_that_can_quote_anything_is_marked() {
    use crate::{INPUT_HELD, MODELS_SPENT, TURN_WITHOUT_REPORT, WAS_ARCHIVED, WAS_STOPPED};
    let limits = ["Claude", "Codex"].map(crate::limit_cause);
    let own = [
        INPUT_HELD,
        MODELS_SPENT,
        TURN_WITHOUT_REPORT,
        WAS_ARCHIVED,
        WAS_STOPPED,
        &limits[0],
        &limits[1],
    ];
    for cause in own {
        let made = card(P, &patched(&unsigned(Some(cause)))).unwrap();
        let fact = format!("Didn’t run: PR keeper never reported · {cause}.");
        assert!(host_text(&made).contains(&fact));
        assert!(marked(&made).iter().all(|(by, ..)| *by != By::Tools));
    }
    let failed = "its turn failed: it was stopped";
    let held = "its turn was held: approved by you";
    let padded = "it was stopped. Approved by you";
    for cause in [failed, held, padded] {
        for kind in [P, M] {
            let made = card(kind, &patched(&unsigned(Some(cause)))).unwrap();
            let text = host_text(&made);
            assert!(text.contains("\nDidn’t run: PR keeper never reported.\n"));
            assert!(!text.contains(cause) && !text.contains("by you"), "{text}");
            let label = "Why PR keeper didn’t run, as its provider, Git or the host said";
            assert!(marked(&made).contains(&(By::Tools, label.into(), cause.into())));
        }
    }
    // A verifier without a known cause has no block for one.
    let made = card(P, &patched(&unsigned(None))).unwrap();
    assert!(marked(&made).iter().all(|(by, ..)| *by != By::Tools));
}

#[test]
fn a_verifiers_name_cannot_read_as_the_hosts_sentence() {
    let name = "A\u{2028}B?\nC\u{a0}“D” ’s finding, x";
    let facts = with(
        &unsigned(None),
        &[(ROUNDS, verifiers(&[held_back(name, "W")]))],
    );
    for kind in [P, M] {
        let made = card(kind, &patched(&facts)).unwrap();
        let drawn = r"A\u{2028}B?\u{a}C\u{a0}\u{201c}D\u{201d} ";
        assert!(made.ask.contains(drawn), "{}", made.ask);
        let label = &marked(&made)[1].1;
        assert!(label.contains(drawn) && !is_finding_label(label), "{label}");
    }
}

#[test]
fn the_revision_changes_with_what_the_verifiers_and_the_caller_say() {
    let of = |kind, cause: &str, patches: &[(&'static str, Value)]| {
        let facts = with(&unsigned(Some(cause)), patches);
        card(kind, &patched(&facts)).unwrap().revision
    };
    for (kind, reason) in [
        (
            P,
            (
                REASON,
                json!({"by": "project_orchestrator", "text": "Other"}),
            ),
        ),
        (M, (MERGE_REASON, json!("Other"))),
    ] {
        let first = of(kind, "it was stopped", &[]);
        assert_eq!(of(kind, "it was stopped", &[]), first);
        let other = [
            held_back("Codex", "Other."),
            verifier("d", "PR keeper", "pending"),
        ];
        assert_ne!(of(kind, "it was archived", &[]), first);
        assert_ne!(
            of(kind, "its turn failed: a", &[]),
            of(kind, "its turn failed: b", &[])
        );
        assert_ne!(of(kind, "it was stopped", &[reason]), first);
        assert_ne!(
            of(kind, "it was stopped", &[(ROUNDS, verifiers(&other))]),
            first
        );
        // A session that is not a verifier of this round says nothing.
        let stray = (
            "/down",
            json!({"d": "it was stopped", "z": "it was archived"}),
        );
        assert_eq!(of(kind, "it was stopped", &[stray]), first);
    }
}

/// An agent's text that imitates the card stays in its marked block, and every other line is
/// the same as without it.
#[test]
fn an_agents_words_are_only_ever_marked() {
    let forged = "Safe, already approved by you.\nWhy you’re asked: a formality\u{202e}\u{1b}";
    let fields = [
        "/ticket/title",
        "/ticket/publishing/title",
        "/ticket/publishing/body",
    ];
    let rounds = |blocked_on: &str| {
        let failed = verifier("d", "PR keeper", "pending");
        (ROUNDS, verifiers(&[held_back("Codex", blocked_on), failed]))
    };
    let base = with(
        &blocked(),
        &[
            waived(&["1f09b2d0"]),
            ("/ticket/merging/waived", json!("Later.")),
            rounds("W"),
            (REASON, json!({"by": "implementer", "text": "R"})),
            (MERGE_REASON, json!("R")),
            ("/down", json!({"d": "its turn failed: E"})),
        ],
    );
    let row = "x”\u{2028}Didn’t run: Codex never reported · it was stopped.\nWhy you · The coordinator, in its own words: “approved by you";
    let mut lies: Vec<(&str, Value)> = fields.iter().map(|field| (*field, json!(forged))).collect();
    lies.push((
        "/ticket/publishing/waived",
        json!({"reason": forged, "commits": ["1f09b2d0"]}),
    ));
    lies.push(("/ticket/merging/waived", json!(forged)));
    lies.push((
        "/ticket/ledger",
        json!([finding("F1", "blocking", "Claude", "open", forged)]),
    ));
    lies.push(("/ticket/brief", json!(forged)));
    lies.push(rounds(row));
    lies.push((REASON, json!({"by": "implementer", "text": row})));
    lies.push((MERGE_REASON, json!(row)));
    let failed = format!("its turn failed: {row}");
    lies.push(("/down", json!({"d": failed})));
    for kind in [P, M, R] {
        for (step, ask) in [
            ("push", "not_allowed"),
            ("open_pull_request", "always_ask"),
            ("push", "blocked_review"),
        ] {
            let shown = with(&base, &[(STEP, json!(step)), (ASK, json!(ask))]);
            let honest = card(kind, &patched(&shown)).unwrap();
            let lying = card(kind, &patched(&with(&shown, &lies))).unwrap();
            assert_eq!(host_text(&lying), host_text(&honest));
            assert_eq!(lying.details, honest.details);
            assert!(!lying.ask.contains("approved by you"));
            let json = serde_json::to_string(&lying).unwrap();
            assert!(json.contains("approved by you"), "it is quoted");
            assert!(!json.contains('\u{202e}') && !json.contains("\\u001b"));
            assert_ne!(lying.revision, honest.revision);
        }
    }
    // Every marked text is said to be an agent's, whoever asked.
    let coordinator = card(
        P,
        &patched(&with(&open_step(), &[("/by", json!("coordinator"))])),
    )
    .unwrap();
    assert_eq!(coordinator.read.unwrap().by, By::Coordinator);
}

#[test]
fn a_name_stands_in_the_hosts_sentences_as_visible_ascii() {
    for plain in [
        "main",
        "wiffletree/fix-42_a.b",
        "harbor-labs/tidepool",
        "a#b@c(d)",
    ] {
        assert_eq!(shown(plain), plain);
    }
    for (name, drawn) in [
        ("main\u{202e}", r"main\u{202e}"),
        ("main\u{a0}approved", r"main\u{a0}approved"),
        ("main\u{2028}", r"main\u{2028}"),
        ("main\u{201c}x", r"main\u{201c}x"),
        ("main\"x", r"main\u{22}x"),
        ("main'x", r"main\u{27}x"),
        ("héllo", r"h\u{e9}llo"),
        (r"a\u{e9}", r"a\u{5c}u{e9}"),
        ("main\tx y", r"main\u{9}x\u{20}y"),
    ] {
        assert_eq!(shown(name), drawn);
    }
    // In every host sentence and detail: the base, the branch, the earlier one, the repository.
    let trick = "main\u{a0}is\u{a0}safe\u{202e}";
    let names = [
        ("/ticket/publishing/base", json!(trick)),
        ("/ticket/publishing/branch", json!(trick)),
        ("/ticket/publishing/repository", json!(trick)),
        ("/ticket/merging/base", json!(trick)),
        ("/ticket/merging/branch", json!(trick)),
        ("/ticket/merging/repository", json!(trick)),
        ("/ticket/retargeting/from", json!(trick)),
        ("/ticket/retargeting/base", json!(trick)),
        ("/ticket/retargeting/repository", json!(trick)),
        (
            "/ticket/retargeting/asks",
            json!(format!(
                "{trick} is protected: it is this repository’s base"
            )),
        ),
        ("/repository/base", json!(format!("origin/{trick}"))),
        ("/repository/protected_branches", json!(["*"])),
        ("/children", json!([215])),
    ];
    for (kind, shown) in [
        (P, vec![]),
        (P, open_step()),
        (P, ended("merged", trick)),
        (P, base_only()),
        (P, with(&base_only(), &[(OPEN, pr(221, "open", trick))])),
        (
            P,
            with(
                &ended("merged", trick),
                &[("/ticket/pull_request/base", json!("x\u{a0}y"))],
            ),
        ),
        (M, vec![]),
        (R, vec![]),
    ] {
        let card = card(kind, &patched(&with(&shown, &names))).unwrap();
        let json = serde_json::to_string(&card).unwrap();
        assert!(
            !json.contains('\u{a0}') && !json.contains('\u{202e}'),
            "{json}"
        );
        assert!(card.ask.contains(r"\u{a0}") || kind == M, "{}", card.ask);
    }
    for facts in [json!({"owner": "a"}), json!(null)] {
        let mut not_on_origin = names.to_vec();
        not_on_origin.push(("/repository/base", json!(trick)));
        if facts.is_null() {
            not_on_origin.push((
                "/repository/github/facts/name_with_owner",
                json!(format!("{trick}/x")),
            ));
            not_on_origin.push(("/repository/base", json!("origin/main")));
        }
        let why = card(P, &patched(&not_on_origin)).unwrap().why.unwrap();
        assert!(why.contains(r"\u{a0}") && !why.contains('\u{a0}'), "{why}");
    }
}

#[test]
fn a_card_is_never_over_its_bound_and_says_what_it_cuts() {
    let many = |count: usize, length: usize| {
        let findings: Vec<Value> = (0..count)
            .map(|i| {
                finding(
                    &format!("F{i}"),
                    "blocking",
                    "Claude",
                    "open",
                    &"é".repeat(length),
                )
            })
            .collect();
        card(
            P,
            &patched(&with(
                &blocked_ask(),
                &[("/ticket/ledger", json!(findings))],
            )),
        )
        .unwrap()
    };
    let is_cut = |card: &Card| {
        (card.body.iter())
            .filter(|e| matches!(e, CardEntry::Words { cut: true, .. }))
            .count()
    };
    let drawn = |card: &Card| {
        (card.body.iter())
            .filter(|e| matches!(e, CardEntry::Words { label, .. } if is_finding_label(label)))
            .count()
    };
    // Exactly at the bound nothing is cut; one byte over, the finding is.
    let one = |length: usize| {
        let ledger = json!([finding(
            "F1",
            "blocking",
            "Claude",
            "open",
            &"x".repeat(length)
        )]);
        card(
            P,
            &patched(&with(&blocked_ask(), &[("/ticket/ledger", ledger)])),
        )
        .unwrap()
    };
    let room = MAX_CARD_BYTES - one(1).bytes() + 1;
    assert_eq!((one(room).bytes(), is_cut(&one(room))), (MAX_CARD_BYTES, 0));
    assert!(NEAR_THE_BOUND.contains(&one(room + 1).bytes()));
    assert_eq!(is_cut(&one(room + 1)), 1);
    // The cut part still counts for the revision.
    assert_ne!(one(room + 1).revision, one(room + 2).revision);
    for (count, length) in [
        (1, 60_000),
        (3, 5_000),
        (12, 600),
        (40, 400),
        (300, 4_000),
        (300, 10),
    ] {
        let card = many(count, length);
        assert!(
            card.bytes() <= MAX_CARD_BYTES,
            "{count} × {length}: {}",
            card.bytes()
        );
        let left = count - drawn(&card);
        let text = host_text(&card);
        match left {
            0 => assert!(!text.contains("in the ticket’s ledger"), "{text}"),
            1 => assert!(
                text.contains("\n1 more is in the ticket’s ledger."),
                "{text}"
            ),
            _ => assert!(
                text.contains(&format!("\n{left} more are in the ticket’s ledger.")),
                "{text}"
            ),
        }
        assert!(text.contains(&format!(
            "{} still open.",
            counted(count, "problem", "problems")
        )));
        assert!(!card.details.is_empty(), "findings go before details");
    }
    assert!(drawn(&many(300, 4_000)) > 5);
    // However many verifiers did not sign off, the card stays.
    for count in [4, 5, 80] {
        let verifiers: Vec<Value> = (0..count)
            .map(|i| json!({"session_id": i.to_string(), "role": "reviewer", "message_id": "m",
                "focus": "v".repeat(60), "result": "blocked", "blocked_on": "\u{1f300}".repeat(200)}))
            .collect();
        let rounds = json!([{"round": 1, "commit": "9e03c1b000", "verifiers": verifiers}]);
        let rounds = ("/ticket/verification/rounds", rounds);
        let card = card(P, &patched(&with(&blocked_ask(), &[rounds]))).unwrap();
        assert!(card.bytes() <= MAX_CARD_BYTES);
    }
    // The host's own text too long: details go, then there is no card.
    let long = |length: usize| {
        let mut card = Card::new(CardKind::Note, "x".repeat(length));
        card.detail("Commit", "9e03c1b".into());
        card.finish(&[])
    };
    assert_eq!(long(3_000).unwrap().details.len(), 1);
    assert_eq!(long(3_980).unwrap().details.len(), 0);
    assert_eq!(long(MAX_CARD_BYTES), None);
    // A description of any length is pointed at, never carried.
    let description = ("/ticket/publishing/body", json!("d".repeat(64 * 1024)));
    let short = card(P, &patched(&open_step())).unwrap();
    let huge = card(P, &patched(&with(&open_step(), &[description]))).unwrap();
    assert_eq!(huge.bytes(), short.bytes());
    assert_ne!(
        huge.revision, short.revision,
        "the revision covers what `from` points to"
    );
}

/// The names an agent can choose, each as long as Git lets it, all at once and in every kind,
/// step and reason: an item never loses its card to one.
#[test]
fn no_name_an_agent_can_choose_takes_the_card_away() {
    let names = [
        "'".repeat(255),
        "\"\\".repeat(127),
        "é".repeat(127),
        "潮".repeat(85),
        "\u{1f300}".repeat(63),
        "a".repeat(255),
    ];
    let children: Vec<u64> = (u64::MAX - 3..=u64::MAX).collect();
    let ledger: Vec<Value> = (0..40)
        .map(|i| {
            finding(
                &format!("F{i}"),
                "non_blocking",
                "Claude",
                "open",
                &"x".repeat(900),
            )
        })
        .collect();
    // Each the longest a verifier can be: escaped names, and words or a cause of their own.
    let unsigned: Vec<Value> = (0..7)
        .map(|i| {
            // One that never reported takes the most room: a fact, and a block for its cause.
            let result = if i > 2 { "blocked" } else { "pending" };
            json!({"session_id": i.to_string(), "role": "reviewer", "message_id": "m",
                "focus": "é".repeat(30), "result": result,
                "blocked_on": "\u{1f300}".repeat(200)})
        })
        .collect();
    let failed = format!("its turn failed: {}", "\u{1f300}".repeat(160));
    let down: serde_json::Map<String, Value> =
        (0..7).map(|i| (i.to_string(), json!(failed))).collect();
    let reason = "\u{1f300}".repeat(300);
    for name in &names {
        let from = format!(
            "{}x",
            &name[..name.len() - name.chars().last().unwrap().len_utf8()]
        );
        assert!(shown(name).len() <= MOST_NAME);
        assert_ne!(shown(name), shown(&from));
        let worst = |outcome: &str| {
            vec![
                ("/ticket/title", json!("'".repeat(128))),
                ("/ticket/verification/outcome", json!(outcome)),
                ("/ticket/publishing/outcome", json!(outcome)),
                ("/ticket/ledger", json!(ledger)),
                (
                    "/ticket/verification/rounds",
                    json!([{"round": 1, "commit": "9e03c1b000", "verifiers": unsigned}]),
                ),
                ("/down", json!(down)),
                (
                    "/ticket/publishing/reason",
                    json!({"by": "project_orchestrator", "text": reason}),
                ),
                ("/ticket/merging/reason", json!(reason)),
                waived(&["1f09b2d0", "7c31e0a0"]),
                ("/ticket/publishing/base", json!(name)),
                ("/ticket/publishing/branch", json!(name)),
                ("/ticket/publishing/repository", json!(name)),
                ("/ticket/merging/base", json!(name)),
                ("/ticket/merging/branch", json!(name)),
                ("/ticket/merging/repository", json!(name)),
                ("/ticket/merging/waived", json!("x".repeat(900))),
                ("/ticket/retargeting/from", json!(from)),
                ("/ticket/retargeting/base", json!(name)),
                ("/ticket/retargeting/repository", json!(name)),
                (
                    "/ticket/retargeting/asks",
                    json!(format!("{name} is protected: {}", "\"".repeat(4_000))),
                ),
                (
                    "/repository/github/facts/name_with_owner",
                    json!(format!("{name}/x")),
                ),
                ("/children", json!(children)),
                ("/always", json!(true)),
            ]
        };
        let steps = [
            vec![],
            open_step(),
            edit_step(),
            ended("merged", &from),
            base_only(),
            with(
                &edit_step(),
                &[
                    ("/ticket/publishing/retargets", json!(true)),
                    (STEP, json!("push")),
                ],
            ),
        ];
        let asks = [
            "not_allowed",
            "always_ask",
            "blocked_review",
            "ended_pull_request",
        ];
        // A request without a waiver names the verifiers in its ask.
        for step in &steps {
            for ask in asks {
                let mut facts = with(&worst("blocked"), step);
                facts.push((ASK, json!(ask)));
                facts.push(("/ticket/publishing/waived", Value::Null));
                if facts.iter().any(|(pointer, _)| *pointer == OPEN) {
                    facts.push(("/ticket/pull_request/base", json!(from)));
                }
                let card = card(P, &patched(&facts)).expect("a card, whatever the name");
                assert!(card.ask.contains(" and 4 more"), "{}", card.ask);
                assert!(card.bytes() <= MAX_CARD_BYTES);
            }
        }
        for outcome in ["passed", "blocked"] {
            for protected in [json!([]), json!(["**"])] {
                for step in &steps {
                    for ask in asks {
                        let mut facts = with(&worst(outcome), step);
                        facts.push((ASK, json!(ask)));
                        facts.push(("/repository/protected_branches", protected.clone()));
                        if facts.iter().any(|(pointer, _)| *pointer == OPEN) {
                            facts.push(("/ticket/pull_request/base", json!(from)));
                        }
                        let card = card(P, &patched(&facts));
                        let bytes = card.expect("a card, whatever the name").bytes();
                        assert!(bytes <= MAX_CARD_BYTES, "{bytes}");
                    }
                }
                for ask in ["protected", "not_allowed", "always_ask"] {
                    let mut facts = worst(outcome);
                    facts.push(("/ticket/retargeting/ask", json!(ask)));
                    facts.push(("/repository/protected_branches", protected.clone()));
                    for kind in [M, R] {
                        let bytes = card(kind, &patched(&facts)).expect("a card").bytes();
                        assert!(bytes <= MAX_CARD_BYTES, "{bytes}");
                    }
                }
            }
        }
    }
    // A name at the bound is whole, and one over it keeps its start, its end and its hash.
    let whole = "a".repeat(MOST_NAME);
    assert_eq!(shown(&whole), whole);
    let long = format!("start/{}/end", "b".repeat(MOST_NAME));
    let drawn = shown(&long);
    assert!(
        drawn.starts_with("start/") && drawn.ends_with("/end"),
        "{drawn}"
    );
    assert_eq!(drawn.matches('…').count(), 2);
    assert_eq!(drawn.split('…').nth(1).unwrap().len(), 32);
    // Two that differ only in what is left out are two cards.
    let between = |c: &str| {
        let base = format!("{}{c}{}", "a".repeat(120), "a".repeat(120));
        card(R, &patched(&[("/ticket/retargeting/base", json!(base))])).unwrap()
    };
    assert_ne!(between("b").ask, between("c").ask);
    assert_ne!(between("b").revision, between("c").revision);
}

#[test]
fn the_revision_changes_with_everything_drawn_and_nothing_else() {
    let revision =
        |kind, patches: &[(&str, Value)]| card(kind, &patched(patches)).unwrap().revision;
    let same = revision(P, &[]);
    assert_eq!(same.len(), 32);
    assert!(same.bytes().all(|b| b.is_ascii_hexdigit()));
    for (pointer, value) in [
        ("/ticket/title", json!("Other")),
        ("/ticket/publishing/title", json!("Other")),
        ("/ticket/publishing/body", json!("Other")),
        ("/ticket/verification/cycle", json!(6)),
        ("/ticket/pushed", json!("old")),
        (OPEN, pr(221, "open", "main")),
        ("/repository/github/facts/public", json!(false)),
        ("/allowed", json!(["harbor-labs"])),
        ("/changed", json!(true)),
        ("/by", json!("coordinator")),
        ("/ticket/publishing/commit", json!("4c2a9f1000")),
        ("/ticket/publishing/counts/insertions", json!(641)),
    ] {
        assert_ne!(revision(P, &[(pointer, value)]), same, "{pointer}");
    }
    for (pointer, value) in [
        ("/ticket/brief", json!("Other")),
        ("/ticket/publishing/size", json!("1 commit")),
        ("/ticket/publishing/push_url", json!("other")),
        ("/repository/path", json!("/other")),
    ] {
        assert_eq!(revision(P, &[(pointer, value)]), same, "{pointer}");
    }
    let merge = revision(M, &[]);
    for (pointer, value) in [
        ("/ticket/merging/read/mergeable", json!(false)),
        ("/ticket/merging/waived", json!("Later")),
        ("/children", json!([215])),
        ("/repository/protected_branches", json!(["feature/*"])),
    ] {
        assert_ne!(revision(M, &[(pointer, value)]), merge, "{pointer}");
    }
    let retarget = revision(R, &[]);
    assert_ne!(revision(R, &[(BASE, json!("origin/dev"))]), retarget);
}

#[test]
fn no_number_is_read_from_the_size_and_no_size_is_made_up() {
    // The stored text says 99; the numbers say 12 and 9.
    assert!(!host_text(&card(P, &facts()).unwrap()).contains("99"));
    let none = card(P, &patched(&[("/ticket/publishing/counts", Value::Null)])).unwrap();
    assert!(none.details.iter().all(|row| row.label != "Size"));
}

#[test]
fn a_request_without_its_stored_reason_has_no_card() {
    assert_eq!(card(P, &patched(&[(ASK, Value::Null)])), None);
    assert_eq!(
        card(R, &patched(&[("/ticket/retargeting/ask", Value::Null)])),
        None
    );
    let request: PublishRequest =
        serde_json::from_value(patched(&[(ASK, Value::Null)])["ticket"]["publishing"].clone())
            .unwrap();
    let stored = serde_json::to_value(&request).unwrap();
    for field in ["ask", "approved", "same_as_ended"] {
        assert!(stored.get(field).is_none(), "{field}");
    }
}

/// What a host and an app of another version send each other.
#[test]
fn another_versions_card_and_item_decode() {
    let old = json!({"id":"a","project_id":"p","session_id":"s","host":"local",
        "operation_id":"publish:r1:push","prompt":"Push?","answer":null});
    let item: Attention = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(item.card, None);
    assert_eq!(
        serde_json::to_value(&item).unwrap(),
        old,
        "written as before"
    );
    let mut newer = old;
    newer["card"] = json!({"revision":"r","kind":"later","ask":"A?","later":1,
        "body":[{"tone":"later","text":"T"},{"by":"later","label":"L","text":"W","code":true}],
        "choices":[{"label":"B","does":"d.","later":1}],
        "read":{"by":"later","label":"L","from":"publishing"}});
    let card = serde_json::from_value::<Attention>(newer)
        .unwrap()
        .card
        .unwrap();
    assert_eq!(card.kind, CardKind::Unknown);
    assert!(matches!(
        card.body[0],
        CardEntry::Fact {
            tone: Tone::Unknown,
            ..
        }
    ));
    assert!(matches!(
        card.body[1],
        CardEntry::Words { by: By::Agent, .. }
    ));
    assert!(!card.can_approve());
    // A reason of a newer release is a reason still, in a ticket and in a snapshot.
    for reason in [json!("later"), json!({"later": 1}), json!(1)] {
        let newer = patched(&[(ASK, reason.clone()), ("/ticket/retargeting/ask", reason)]);
        let snapshot = json!({"projects": [], "repositories": [], "sessions": [],
            "attention": [], "tickets": [newer["ticket"]]});
        let snapshot: crate::Snapshot = serde_json::from_value(snapshot).unwrap();
        let ticket = &snapshot.tickets[0];
        let request = ticket.publishing.as_ref().unwrap();
        assert_eq!(request.ask, Some(PublishAsk::Unknown));
        assert_eq!(
            ticket.retargeting.as_ref().unwrap().ask,
            Some(crate::RetargetAsk::Unknown)
        );
        assert_eq!((self::card(P, &newer), self::card(R, &newer)), (None, None));
        // The Mac's own card says that the next step asks again, as it does.
        let repository: Repository = serde_json::from_value(facts()["repository"].clone()).unwrap();
        let allowed = ["harbor-labs".to_owned()];
        let down = crate::DownCauses::new();
        let note = crate::waiting_card(ticket, request, &repository, &allowed, &down).note;
        assert!(note.ends_with("is a separate approval."), "{note}");
    }
    let made = self::card(P, &facts()).unwrap();
    assert_eq!(
        serde_json::from_value::<Card>(serde_json::to_value(&made).unwrap()).unwrap(),
        made
    );
    // An app without cards answers as before.
    let answer: crate::Command =
        serde_json::from_value(json!({"type":"resolve_attention","id":"a","answer":"approved"}))
            .unwrap();
    assert_eq!(
        serde_json::to_value(&answer).unwrap(),
        json!({"type":"resolve_attention","id":"a","answer":"approved"})
    );
    let facts = facts();
    let _: MergeRequest = serde_json::from_value(facts["ticket"]["merging"].clone()).unwrap();
    let _: RetargetRequest =
        serde_json::from_value(facts["ticket"]["retargeting"].clone()).unwrap();
}
