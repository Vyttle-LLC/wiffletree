//! Each one-line text an agent gives, with each character it may not hold.
use crate::publish::tests::{Fixture, fixture, report as ready, start_review, watch_open_pr};
use crate::test_support::{NOT_IN_ONE_LINE, WITH_EMOJI};
use crate::*;
use std::fmt::Debug;

/// Each character refuses the text `give` sends, for `why`.
fn refuses_each<T: Debug>(why: &str, mut give: impl FnMut(&str) -> Result<T>) {
    for c in NOT_IN_ONE_LINE {
        let given = give(&format!("one{c}two"));
        let error = format!("{:#}", given.expect_err(&format!("{why}: {c:?} was taken")));
        assert!(error.contains(why), "{c:?}: {error}");
    }
}

/// `refuses_each`, and a clean text is then taken, so each refusal was the character's.
fn takes_only_clean<T: Debug>(why: &str, mut give: impl FnMut(&str) -> Result<T>) {
    refuses_each(why, &mut give);
    give(WITH_EMOJI).unwrap_or_else(|error| panic!("{why}: a clean text was refused: {error:#}"));
}

/// `agent_tool` as the ticket's coordinator.
fn coordinates(f: &mut Fixture, tool: &str, args: Value) -> Result<Value> {
    let caller = f.coordinator.id.clone();
    f.host.agent_tool(&caller, tool, args)
}

/// The first verifier of a review of the ticket, which its implementer reported ready.
fn a_verifier(f: &mut Fixture) -> String {
    let implementer = f.implementer.id.clone();
    ready(&mut f.host, &implementer, "ready_for_testing");
    start_review(f).remove(0)
}

/// A report from within `session`'s turn, which first took its queued input.
fn report(f: &mut Fixture, session: &str, mut args: Value) -> Result<Value> {
    for message in f.host.messages(session, None, 100)? {
        if message.receipt == Receipt::Queued {
            f.host.advance_receipt(&message.id, Receipt::Delivered)?;
        }
    }
    args["message_id"] = json!("verdict");
    f.host.agent_tool(session, "report", args)
}

fn untriaged(id: &str) -> LedgerEntry {
    LedgerEntry {
        id: id.into(),
        finding: Finding {
            severity: Severity::NonBlocking,
            location: "a.txt:1".into(),
            summary: "Still wrong.".into(),
            trigger: "Open it".into(),
            evidence: "Seen".into(),
        },
        focus: "Correctness".into(),
        cycle: 1,
        round: 1,
        status: EntryStatus::Untriaged,
        reason: None,
    }
}

#[test]
fn a_verifiers_blocked_on() {
    let mut f = fixture();
    let verifier = a_verifier(&mut f);
    takes_only_clean("blocked_on must be one line", |line| {
        let blocked = json!({"kind": "blocked", "body": "Held", "blocked_on": line});
        report(&mut f, &verifier, blocked)
    });
}

#[test]
fn a_findings_location_and_summary() {
    for field in ["location", "summary"] {
        let mut f = fixture();
        let verifier = a_verifier(&mut f);
        takes_only_clean(&format!("A finding's {field} is one line"), |line| {
            let mut finding = json!({"severity": "non_blocking", "location": "a.txt:1",
                "summary": "Wrong", "trigger": "Open it", "evidence": "Seen"});
            finding[field] = json!(line);
            let passed = json!({"kind": "passed", "body": "Passed", "findings": [finding]});
            report(&mut f, &verifier, passed)
        });
    }
}

#[test]
fn a_callers_reason_for_asking_the_human() {
    let mut f = fixture();
    f.review(VerificationOutcome::Blocked);
    let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
    // The ticket has no pull request, so a merge never gets further than its reason.
    refuses_each("reason must be one line", |reason| {
        let job = (f.host).merge_ticket(&caller, &ticket, None, Some(reason));
        job.map(|_| ())
    });
    takes_only_clean("reason must be one line", |reason| {
        let published = (f.host).publish_ticket(
            &caller,
            &ticket,
            Some("Fix it"),
            Some("Why"),
            None,
            Some(reason),
        );
        published.map(|(status, _)| status)
    });
}

#[test]
fn a_waiver_for_each_step_that_takes_one() {
    let mut f = fixture();
    f.review(VerificationOutcome::Blocked);
    let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
    let why = "The reason must be one line";
    refuses_each(why, |waived| {
        let job = (f.host).merge_ticket(&caller, &ticket, Some(waived), None);
        job.map(|_| ())
    });
    takes_only_clean(why, |waived| {
        let published = (f.host).publish_ticket(
            &caller,
            &ticket,
            Some("Fix it"),
            Some("Why"),
            Some(waived),
            None,
        );
        published.map(|(status, _)| status)
    });
    takes_only_clean(why, |waived| {
        coordinates(
            &mut f,
            "accept_ticket",
            json!({"ticket_id": ticket, "waived": waived}),
        )
    });
}

/// A merge or publish that waits for the human is checked again with the waiver it stored.
#[test]
fn a_stored_waiver_is_not_checked_again() {
    let mut f = fixture();
    f.review(VerificationOutcome::Blocked);
    let stored = "⚠️ Accepted\u{2028}before this rule";
    f.host.acceptance(&f.ticket(), Some(stored)).unwrap();
    checkout::Publication::prepare(&f.host, &f.ticket, Some(stored)).unwrap();
}

#[test]
fn a_triage_reason() {
    let mut f = fixture();
    f.review(VerificationOutcome::Blocked);
    let mut ticket = f.ticket();
    ticket.ledger = vec![untriaged("F1")];
    f.host.save_ticket(&ticket).unwrap();
    takes_only_clean("The reason must be one line", |reason| {
        let decision = json!({"id": "F1", "decision": "follow_up", "reason": reason});
        let args = json!({"ticket_id": ticket.id, "decisions": [decision]});
        coordinates(&mut f, "triage_findings", args)
    });
}

#[test]
fn the_reason_for_naming_a_provider() {
    let mut f = fixture();
    takes_only_clean("The reason must be one line", |reason| {
        let args = json!({"ticket_id": f.ticket, "role": "tester",
            "instruction": "Test", "provider": "codex", "reason": reason});
        coordinates(&mut f, "assign_ticket", args)
    });
}

#[test]
fn a_holds_reason() {
    let mut f = fixture();
    let pr = watch_open_pr(&mut f, 45);
    let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
    let mut hold = |reason: &str| {
        let args = json!({"ticket_id": ticket, "word": "held", "number": pr.number,
            "head": pr.head, "base": pr.base, "reason": reason,
            "lifts": [{"recheck": ticket}]});
        merge_word::tests::mark(&mut f.host, &caller, args)
    };
    let why = "invisible or direction characters";
    refuses_each(why, &mut hold);
    for c in ['\u{200c}', '\u{200d}', '\u{fe0f}'] {
        let error = format!("{:#}", hold(&format!("one{c}two")).unwrap_err());
        assert!(error.contains(why), "{c:?}: {error}");
    }
    hold("one two").unwrap();
}

#[test]
fn a_tickets_title() {
    let mut f = fixture();
    let (caller, repository) = (f.coordinator.id.clone(), f.ticket().repository_id);
    takes_only_clean("A ticket's title is one line", |title| {
        f.host.create_ticket(&caller, &repository, title, "Do")
    });
}

#[test]
fn a_pull_requests_title() {
    let mut f = fixture();
    let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
    takes_only_clean("Give the pull request a one-line title", |title| {
        let published =
            (f.host).publish_ticket(&caller, &ticket, Some(title), Some("Why"), None, None);
        published.map(|(status, _)| status)
    });
}

#[test]
fn a_repository_requests_reason() {
    let mut f = fixture();
    takes_only_clean("Give reason as one short line", |reason| {
        let args = json!({"repository": f.repository, "reason": reason});
        coordinates(&mut f, "request_repository", args)
    });
}

#[test]
fn a_timers_label() {
    let mut f = fixture();
    takes_only_clean("label is one line", |label| {
        let args = json!({"label": label, "prompt": "Look", "at": "+10m"});
        coordinates(&mut f, "schedule", args)
    });
}

#[test]
fn a_log_entrys_fields_replace_each_with_one_space() {
    for c in NOT_IN_ONE_LINE {
        let field = memory::one_line(&format!("{c}one{c}two {c} three{c}"));
        assert_eq!(field, "one two three", "{c:?}");
    }
    assert_eq!(memory::one_line(WITH_EMOJI), WITH_EMOJI);
}

#[test]
fn an_older_reports_first_line_is_cut_the_same_way() {
    const BREAKS: [char; 8] = [
        '\n', '\r', '\u{b}', '\u{c}', '\u{1c}', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    let mut f = fixture();
    f.review(VerificationOutcome::Blocked);
    let coordinator = f.coordinator.id.clone();
    let cases = NOT_IN_ONE_LINE.map(|c| {
        let kept = match BREAKS.contains(&c) {
            true => "Wants",
            false => "Wantsthe plan.",
        };
        (format!("Wants{c}the plan."), kept.to_owned())
    });
    let emoji = (WITH_EMOJI.to_owned(), WITH_EMOJI.to_owned());
    for (n, (line, kept)) in cases.into_iter().chain([emoji]).enumerate() {
        let body = format!("[blocked] Codex reviewer\n{line}\nDetails.");
        let report = (f.host)
            .send(&format!("report:old:{n}"), None, &coordinator, &body)
            .unwrap();
        let mut ticket = f.ticket();
        let run = &mut ticket.verification.as_mut().unwrap().rounds[0].verifiers[0];
        (run.result, run.report_id) = (VerifierResult::Blocked, Some(report.id));
        run.blocked_on = None;
        f.host.save_ticket(&ticket).unwrap();

        f.host.backfill_blocked_on().unwrap();

        let run = &f.ticket().verification.unwrap().rounds[0].verifiers[0];
        assert_eq!(run.blocked_on, Some(kept), "{line:?}");
    }
}

#[test]
fn the_humans_own_use_when_keeps_its_rule() {
    let mut settings = VerificationSettings::default();
    settings.levels[0].use_when = "⚠️ Risky changes".into();
    settings.validate().unwrap();
    settings.levels[0].use_when = "Risky\nchanges".into();
    assert!(settings.validate().is_err());
}
