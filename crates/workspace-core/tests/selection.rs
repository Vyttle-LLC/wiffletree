use std::collections::BTreeSet;
use workspace_core::*;

const NOW: i64 = 1_000_000;
const MONDAY: i64 = NOW + 3_600_000;
const THURSDAY: i64 = NOW + 7_200_000;

/// A name, focus or label saved before an agent's were checked, in each line core builds of it.
#[test]
fn a_saved_name_breaks_no_line_that_core_builds() {
    let saved = "a\u{2028}b\u{202e}c\nd";
    let built = [
        (Role::Tester.agent_label(Some(saved)), "Tester · a b c d"),
        (
            report_body(ReportKind::Passed, saved, ""),
            "[passed] a b c d\n",
        ),
        (timer_body(saved, ""), "[timer] a b c d\n"),
        (turn_error_body(saved, "e"), "a b c d stopped"),
        (turn_limit_body(saved, "Codex", "soon"), "a b c d hit"),
        (turn_finished_body(saved, ""), "a b c d finished"),
    ];
    for (line, start) in built {
        assert!(line.starts_with(start), "{line:?}");
    }
    assert_eq!(on_one_line("⚠\u{fe0f}\tdone"), "⚠\u{fe0f} done");
}

#[test]
fn a_one_line_text_refuses_all_that_a_shown_device_name_leaves_out() {
    for c in (0..=0x10FFFF).filter_map(char::from_u32) {
        if pairing::shown_name(&format!("a{c}b")) == "ab" {
            assert!(breaks_or_hides(c), "U+{:04X}", c as u32);
        }
    }
    for c in ['\u{85}', '\u{2028}', '\u{2029}'] {
        assert!(breaks_or_hides(c), "U+{:04X}", c as u32);
    }
    let ordinary =
        "Zoë’s “fix” — 中文, עברית, 📱 ✅\u{a0}done ⚠\u{fe0f} 👩\u{200d}💻 می\u{200c}شود";
    assert_eq!(one_line_reason(ordinary).unwrap(), ordinary);
}

fn profile(provider: Provider, model: &str, effort: &str) -> ModelProfile {
    ModelProfile {
        provider,
        model: model.into(),
        effort: effort.into(),
    }
}
fn opus() -> ModelProfile {
    profile(Provider::Claude, "opus", "medium")
}
fn sol() -> ModelProfile {
    profile(Provider::Codex, "gpt-6.1-sol", "high")
}
fn sonnet() -> ModelProfile {
    profile(Provider::Claude, "sonnet", "high")
}
fn window(label: &str, used: Option<f64>, resets_at: Option<i64>) -> QuotaWindow {
    QuotaWindow {
        key: label.to_lowercase(),
        label: label.into(),
        used_percent: used,
        observed_at: NOW - 60_000,
        duration_mins: None,
        resets_at,
        status: None,
    }
}
fn reading(provider: Provider, windows: Vec<QuotaWindow>) -> QuotaReading {
    QuotaReading {
        provider,
        account: None,
        observed_at: NOW - 60_000,
        source: "test".into(),
        windows,
        error: None,
    }
}
fn limits<'a>(quotas: &'a [QuotaReading], unusable: &'a BTreeSet<Provider>) -> Limits<'a> {
    Limits {
        quotas,
        unusable,
        switch_at: 95,
        now: NOW,
    }
}
fn when(at: i64) -> String {
    match at {
        MONDAY => "Mon 09:00".into(),
        THURSDAY => "Thu 14:00".into(),
        _ => at.to_string(),
    }
}
fn implementer() -> JobRow {
    JobRow {
        job: Job::Implementer,
        main: Line {
            first: opus(),
            then: Then::Model(sol()),
        },
        small: Some(Line {
            first: sonnet(),
            then: Then::Model(profile(Provider::Codex, "gpt-6.1-sol", "medium")),
        }),
    }
}
fn claude_weekly(used: f64) -> Vec<QuotaReading> {
    vec![reading(
        Provider::Claude,
        vec![
            window("5-hour", Some(41.), Some(NOW + 60_000)),
            window("Weekly", Some(used), Some(MONDAY)),
        ],
    )]
}

#[test]
fn a_window_at_the_threshold_is_spent_until_it_resets() {
    let none = BTreeSet::new();
    let quotas = claude_weekly(96.);
    let spent = limits(&quotas, &none).spent(Provider::Claude).unwrap();
    assert_eq!(
        spent,
        Spent {
            provider: Provider::Claude,
            window: "weekly".into(),
            used: Some(96.),
            until: Some(MONDAY),
        }
    );
    // Exactly at the threshold counts; below it does not.
    assert!(
        limits(&claude_weekly(95.), &none)
            .spent(Provider::Claude)
            .is_some()
    );
    assert!(
        limits(&claude_weekly(94.9), &none)
            .spent(Provider::Claude)
            .is_none()
    );
    // A reset that has passed no longer counts.
    let mut passed = claude_weekly(99.);
    passed[0].windows[1].resets_at = Some(NOW - 1);
    assert!(limits(&passed, &none).spent(Provider::Claude).is_none());
}

#[test]
fn an_unknown_reset_counts_until_a_reading_below_the_threshold() {
    let none = BTreeSet::new();
    let mut unknown = claude_weekly(97.);
    unknown[0].windows[1].resets_at = None;
    let spent = limits(&unknown, &none).spent(Provider::Claude).unwrap();
    assert_eq!(spent.until, None);
    unknown[0].windows[1].used_percent = Some(60.);
    assert!(limits(&unknown, &none).spent(Provider::Claude).is_none());
}

#[test]
fn no_reading_is_not_spent_and_a_reached_limit_is() {
    let none = BTreeSet::new();
    assert!(limits(&[], &none).spent(Provider::Claude).is_none());
    // A reading with no windows, such as one that failed, says nothing.
    let empty = [reading(Provider::Codex, vec![])];
    assert!(limits(&empty, &none).spent(Provider::Codex).is_none());
    // Claude's report that the limit is reached has no percentage.
    let mut rejected = window("5-hour", None, Some(MONDAY));
    rejected.status = Some("rejected".into());
    let quotas = [reading(Provider::Claude, vec![rejected])];
    let spent = limits(&quotas, &none).spent(Provider::Claude).unwrap();
    assert_eq!((spent.used, spent.until), (None, Some(MONDAY)));
    // A warning is not a reached limit.
    let mut warning = window("5-hour", None, Some(MONDAY));
    warning.status = Some("allowed_warning".into());
    let quotas = [reading(Provider::Claude, vec![warning])];
    assert!(limits(&quotas, &none).spent(Provider::Claude).is_none());
}

#[test]
fn a_spent_provider_waits_for_the_latest_of_its_counting_resets() {
    let none = BTreeSet::new();
    let quotas = [reading(
        Provider::Codex,
        vec![
            window("5-hour", Some(99.), Some(MONDAY)),
            window("Weekly", Some(96.), Some(THURSDAY)),
        ],
    )];
    let spent = limits(&quotas, &none).spent(Provider::Codex).unwrap();
    assert_eq!(
        (spent.window.as_str(), spent.until),
        ("5-hour", Some(THURSDAY))
    );
}

#[test]
fn the_first_choice_runs_unless_spent_then_the_next() {
    let none = BTreeSet::new();
    let row = implementer();
    for quotas in [vec![], claude_weekly(80.)] {
        let pick = resolve(&row, false, false, &limits(&quotas, &none), &when).unwrap();
        assert_eq!(
            pick,
            Pick {
                profile: opus(),
                waits: false,
                skip: None,
                until: None,
                reason: "First choice".into()
            }
        );
    }
    let quotas = claude_weekly(96.);
    let pick = resolve(&row, false, false, &limits(&quotas, &none), &when).unwrap();
    assert_eq!(pick.profile, sol());
    assert!(!pick.waits);
    assert_eq!(
        pick.reason,
        "Started on Codex: Claude's weekly limit was at 96% (moves on at 95%). First choice was Opus · medium."
    );
}

#[test]
fn small_work_uses_its_own_line_when_the_row_has_one() {
    let none = BTreeSet::new();
    let pick = resolve(&implementer(), true, false, &limits(&[], &none), &when).unwrap();
    assert_eq!(
        (pick.profile, pick.reason.as_str()),
        (sonnet(), "First choice for small work")
    );
    let quotas = claude_weekly(99.);
    let pick = resolve(&implementer(), true, false, &limits(&quotas, &none), &when).unwrap();
    assert_eq!(
        pick.profile,
        profile(Provider::Codex, "gpt-6.1-sol", "medium")
    );
    assert!(pick.reason.starts_with("Started on Codex for small work: "));
    // Without a small line, small work resolves the main line.
    let tester = JobRow {
        small: None,
        ..implementer()
    };
    let pick = resolve(&tester, true, false, &limits(&[], &none), &when).unwrap();
    assert_eq!(
        (pick.profile, pick.reason.as_str()),
        (opus(), "First choice")
    );
}

#[test]
fn a_job_without_another_choice_waits_for_the_reset() {
    let none = BTreeSet::new();
    let reviewer = JobRow {
        job: Job::Verifier {
            focus: "Correctness".into(),
        },
        main: Line {
            first: opus(),
            then: Then::Wait,
        },
        small: None,
    };
    let quotas = claude_weekly(96.);
    let pick = resolve(&reviewer, false, false, &limits(&quotas, &none), &when).unwrap();
    assert_eq!(
        pick,
        Pick {
            profile: opus(),
            waits: true,
            skip: None,
            until: Some(MONDAY),
            reason: "Waits for Claude: its weekly limit is at 96% (moves on at 95%), and no other choice can run. Starts after the reset, Mon 09:00.".into()
        }
    );
}

#[test]
fn every_choice_spent_pins_the_earliest_reset() {
    let none = BTreeSet::new();
    let codex_until = |at| reading(Provider::Codex, vec![window("Weekly", Some(97.), at)]);
    // Claude resets Monday, Codex Thursday: Claude.
    let quotas = [claude_weekly(96.).remove(0), codex_until(Some(THURSDAY))];
    let pick = resolve(&implementer(), false, false, &limits(&quotas, &none), &when).unwrap();
    assert_eq!(
        (pick.profile, pick.waits, pick.until),
        (opus(), true, Some(MONDAY))
    );
    assert!(
        pick.reason.ends_with("Starts after the reset, Mon 09:00."),
        "{}",
        pick.reason
    );
    // Codex resets first: Codex, though it is the second choice.
    let mut later = claude_weekly(96.).remove(0);
    later.windows[1].resets_at = Some(THURSDAY);
    let quotas = [later, codex_until(Some(MONDAY))];
    let pick = resolve(&implementer(), false, false, &limits(&quotas, &none), &when).unwrap();
    assert_eq!((pick.profile, pick.until), (sol(), Some(MONDAY)));
    // An unknown reset comes after any known one.
    let quotas = [claude_weekly(96.).remove(0), codex_until(None)];
    let pick = resolve(&implementer(), false, false, &limits(&quotas, &none), &when).unwrap();
    assert_eq!(pick.profile, opus());
}

#[test]
fn a_signed_out_provider_is_never_chosen() {
    let claude_out = BTreeSet::from([Provider::Claude]);
    let pick = resolve(
        &implementer(),
        false,
        false,
        &limits(&[], &claude_out),
        &when,
    )
    .unwrap();
    assert_eq!(pick.profile, sol());
    assert_eq!(
        pick.reason,
        "Started on Codex: Claude is not signed in on this Mac. First choice was Opus · medium."
    );
    // A spent then choice is waited for rather than running on the signed-out first.
    let quotas = [reading(
        Provider::Codex,
        vec![window("Weekly", Some(99.), Some(MONDAY))],
    )];
    let pick = resolve(
        &implementer(),
        false,
        false,
        &limits(&quotas, &claude_out),
        &when,
    )
    .unwrap();
    assert_eq!((pick.profile, pick.waits), (sol(), true));
    let both_out = BTreeSet::from(PROVIDERS);
    let refused =
        resolve(&implementer(), false, false, &limits(&[], &both_out), &when).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "Implementer cannot start on this Mac: Claude and Codex are not signed in. Sign in, or change its row in Models → Who runs what."
    );
}

fn table() -> ModelSelection {
    let row = |job, first: ModelProfile, then: Then| JobRow {
        job,
        main: Line { first, then },
        small: None,
    };
    ModelSelection {
        revision: 1,
        jobs: vec![
            row(Job::Coordinator, opus(), Then::Model(sol())),
            implementer(),
            row(Job::Tester, sonnet(), Then::Wait),
            row(
                Job::Verifier {
                    focus: "Correctness".into(),
                },
                opus(),
                Then::Wait,
            ),
            row(Job::Assistant, sonnet(), Then::Model(sol())),
        ],
        ..ModelSelection::default()
    }
}

#[test]
fn a_table_saved_with_a_router_row_loads_without_it() {
    let mut saved = serde_json::to_value(table()).unwrap();
    let router = serde_json::json!({
        "job": {"kind": "router"},
        "main": {"first": {"provider": "claude", "model": "haiku", "effort": "low"}},
    });
    saved["jobs"].as_array_mut().unwrap().push(router);
    let mut older: ModelSelection = serde_json::from_value(saved).unwrap();
    older.fit(&VerificationSettings::default());
    let mut expected = table();
    expected.fit(&VerificationSettings::default());
    assert_eq!(older.jobs, expected.jobs);
    assert_eq!(older.copied, expected.copied);
    older.validate().unwrap();
    let names: Vec<String> = older.jobs.iter().map(|row| row.job.name()).collect();
    assert!(!names.contains(&"Router".to_owned()), "{names:?}");
}

#[test]
fn a_table_saved_before_the_assistant_row_gets_one_copied_from_the_implementers_small_work() {
    let mut older = table();
    older.jobs.retain(|row| row.job != Job::Assistant);
    assert_eq!(
        older.validate().unwrap_err().to_string(),
        "Choose who runs the Assistant job"
    );
    older.fit(&VerificationSettings::default());
    let assistant = older.row(&Job::Assistant).unwrap();
    assert_eq!(assistant.main, implementer().small.unwrap());
    assert!(older.copied.contains(&"Assistant".to_owned()));
    older.validate().unwrap();
    // Without a small-work line, its main line.
    let mut plain = table();
    plain.jobs.retain(|row| row.job != Job::Assistant);
    plain.jobs[1].small = None;
    plain.fit(&VerificationSettings::default());
    assert_eq!(plain.row(&Job::Assistant).unwrap().main, implementer().main);
    // A saved row is kept as it is.
    let mut saved = table();
    saved.fit(&VerificationSettings::default());
    assert!(!saved.copied.contains(&"Assistant".to_owned()));
    assert_eq!(saved.row(&Job::Assistant).unwrap().main.first, sonnet());
}

#[test]
fn the_table_needs_each_fixed_job_once_and_a_then_on_another_subscription() {
    table().validate().unwrap();
    let mut missing = table();
    missing.jobs.remove(2);
    assert_eq!(
        missing.validate().unwrap_err().to_string(),
        "Choose who runs the Tester job"
    );
    let mut twice = table();
    twice.jobs.push(twice.jobs[3].clone());
    twice.jobs[4].job = Job::Verifier {
        focus: " correctness ".into(),
    };
    assert!(twice.validate().is_err());
    let mut same = table();
    same.jobs[1].main.then = Then::Model(sonnet());
    assert_eq!(
        same.validate().unwrap_err().to_string(),
        "Implementer: both choices use the Claude subscription, so they would be spent together. Choose a Codex model or wait."
    );
    let mut threshold = table();
    threshold.switch_at = 49;
    assert!(threshold.validate().is_err());
    let mut keepers = table();
    let keeper = JobRow {
        job: Job::Keeper,
        ..keepers.jobs[2].clone()
    };
    keepers.jobs.extend([keeper.clone(), keeper]);
    assert!(keepers.validate().is_err());
}

#[test]
fn jobs_follow_the_assistant_row_until_they_have_a_row_of_their_own() {
    let unusable = BTreeSet::new();
    let pick = |table: &ModelSelection| {
        (table.resolve(&Job::Job, false, false, &limits(&[], &unusable), &when))
            .unwrap()
            .profile
    };
    let mut table = table();
    assert_eq!(pick(&table), sonnet());
    // An upgrade adds no Job row.
    table.fit(&VerificationSettings::default());
    assert!(table.row(&Job::Job).is_none());
    table.set_job_row(Some(Line {
        first: opus(),
        then: Then::Model(sol()),
    }));
    table.validate().unwrap();
    assert_eq!(pick(&table), opus());
    table.fit(&VerificationSettings::default());
    assert!(table.row(&Job::Job).is_some(), "fitting keeps it");
    let mut twice = table.clone();
    twice.jobs.push(twice.row(&Job::Job).unwrap().clone());
    assert_eq!(
        twice.validate().unwrap_err().to_string(),
        "Jobs have two rows"
    );
    let mut skipping = table.clone();
    skipping.row_mut(&Job::Job).unwrap().main.then = Then::Skip;
    assert!(skipping.validate().is_err());
    table.set_job_row(None);
    assert_eq!(pick(&table), sonnet());
}

#[test]
fn the_brain_compiler_row_is_optional_last_with_no_skip_and_no_small_work_line() {
    let unusable = BTreeSet::new();
    let mut table = table();
    // A table saved before the row loads unchanged, with none.
    let saved = serde_json::to_string(&table).unwrap();
    let mut loaded: ModelSelection = serde_json::from_str(&saved).unwrap();
    loaded.fit(&VerificationSettings::default());
    assert!(loaded.row(&Job::Compiler).is_none());
    assert!(
        (loaded.resolve(&Job::Compiler, false, false, &limits(&[], &unusable), &when)).is_err(),
        "no row resolves no model, never the Job or Assistant row"
    );
    table.set_compiler_row(Some(Line {
        first: sonnet(),
        then: Then::Model(sol()),
    }));
    table.set_job_row(Some(Line {
        first: opus(),
        then: Then::Wait,
    }));
    table.validate().unwrap();
    table.fit(&VerificationSettings::default());
    let names: Vec<String> = table.jobs.iter().map(|row| row.job.name()).collect();
    assert_eq!(
        names[names.len() - 3..],
        ["Assistant", "Job", "Brain compiler"]
    );
    // Claude spent: the run starts on its then choice.
    let spent = claude_weekly(99.);
    let pick = (table.resolve(
        &Job::Compiler,
        false,
        false,
        &limits(&spent, &unusable),
        &when,
    ))
    .unwrap();
    assert_eq!(pick.profile, sol());
    let mut twice = table.clone();
    twice.jobs.push(twice.row(&Job::Compiler).unwrap().clone());
    assert_eq!(
        twice.validate().unwrap_err().to_string(),
        "The Brain compiler has two rows"
    );
    let mut skipping = table.clone();
    skipping.row_mut(&Job::Compiler).unwrap().main.then = Then::Skip;
    assert!((skipping.validate().unwrap_err().to_string()).contains("only reviews can be skipped"));
    let mut small = table.clone();
    small.row_mut(&Job::Compiler).unwrap().small = Some(Line {
        first: sonnet(),
        then: Then::Wait,
    });
    assert_eq!(
        small.validate().unwrap_err().to_string(),
        "The Brain compiler has no small-work line"
    );
    assert_eq!(
        Job::for_role(Role::Compiler, None, &VerificationSettings::default()),
        Some(Job::Compiler)
    );
}

fn council_line() -> Line {
    Line {
        first: profile(Provider::Claude, "opus", "high"),
        then: Then::Model(sol()),
    }
}

#[test]
fn a_table_from_before_the_council_row_loads_unchanged_with_none() {
    let saved = serde_json::to_string(&table()).unwrap();
    let mut loaded: ModelSelection = serde_json::from_str(&saved).unwrap();
    loaded.fit(&VerificationSettings::default());
    assert!(loaded.row(&Job::Council).is_none());
    assert!(!loaded.copied.contains(&"Council".to_owned()));
    loaded.validate().unwrap();
    let refused = (loaded.for_space(None, &[], &BTreeSet::new()))
        .resolve_member(
            "Code council",
            Provider::Claude,
            IfSpent::Wait,
            &limits(&[], &BTreeSet::new()),
            &when,
        )
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "There is no Council row in Who runs what, so Code council cannot be convened. Choose one on the Models page."
    );
}

#[test]
fn the_council_row_comes_after_the_pr_keeper_and_takes_no_skip_small_work_or_second_row() {
    let mut table = table();
    table.set_council_row(Some(council_line()));
    table.set_keeper(Some(council_line()));
    table.validate().unwrap();
    table.fit(&VerificationSettings::default());
    let names: Vec<String> = table.jobs.iter().map(|row| row.job.name()).collect();
    let at = |name: &str| names.iter().position(|n| n == name).unwrap();
    assert_eq!(at("Council"), at("PR keeper") + 1);
    assert_eq!(at("Assistant"), at("Council") + 1);

    let mut skipping = table.clone();
    skipping.row_mut(&Job::Council).unwrap().main.then = Then::Skip;
    assert_eq!(
        skipping.validate().unwrap_err().to_string(),
        "Council: only reviews can be skipped. Choose a Codex model or wait."
    );
    let mut small = table.clone();
    small.row_mut(&Job::Council).unwrap().small = Some(council_line());
    assert_eq!(
        small.validate().unwrap_err().to_string(),
        "The Council row has no small-work line"
    );
    let mut twice = table.clone();
    twice.jobs.push(twice.row(&Job::Council).unwrap().clone());
    assert_eq!(
        twice.validate().unwrap_err().to_string(),
        "The Council has two rows"
    );
    // A Space's row keeps the same rules.
    let saved = table.jobs.clone();
    let space_small = JobRow {
        job: Job::Council,
        main: council_line(),
        small: Some(council_line()),
    };
    assert!(validate_space_rows(&[space_small], &saved).is_err());
    assert_eq!(
        Job::for_role(Role::CouncilMember, None, &VerificationSettings::default()),
        Some(Job::Council)
    );
}

#[test]
fn a_member_takes_only_the_council_rows_choice_on_its_own_provider() {
    let mut mac = table();
    mac.set_council_row(Some(council_line()));
    let signed_in = BTreeSet::new();
    let resolved = |table: &SpaceTable, provider, if_spent, quotas: &[QuotaReading]| {
        table.resolve_member(
            "Code council",
            provider,
            if_spent,
            &limits(quotas, &signed_in),
            &when,
        )
    };
    let here = mac.for_space(None, &[], &signed_in);
    let MemberPick::Starts(pick) = resolved(&here, Provider::Codex, IfSpent::Wait, &[]).unwrap()
    else {
        panic!("starts");
    };
    assert_eq!((pick.profile, pick.waits), (sol(), false));
    assert_eq!(
        pick.reason,
        "Code council's Codex member: the Council row's Codex choice, GPT 6.1 Sol · high."
    );
    // Claude spent: a waiting council pins the member to Claude; a skipping one leaves it out.
    let spent = claude_weekly(96.);
    let MemberPick::Starts(pick) =
        resolved(&here, Provider::Claude, IfSpent::Wait, &spent).unwrap()
    else {
        panic!("waits");
    };
    assert_eq!(pick.profile.provider, Provider::Claude);
    assert!(pick.waits);
    assert_eq!(pick.until, Some(MONDAY));
    let MemberPick::LeftOut(why) =
        resolved(&here, Provider::Claude, IfSpent::Skip, &spent).unwrap()
    else {
        panic!("left out");
    };
    assert!(why.starts_with("Claude's weekly limit is at 96%"), "{why}");
    // A row with no Codex choice refuses the Codex member.
    let mut claude_only = mac.clone();
    claude_only.row_mut(&Job::Council).unwrap().main.then = Then::Wait;
    let refused = resolved(
        &claude_only.for_space(None, &[], &signed_in),
        Provider::Codex,
        IfSpent::Wait,
        &[],
    )
    .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "The Council row has no Codex choice for Code council's Codex member. Choose one on the Models page."
    );
    // A Space's Council row overrides this Mac's.
    let space_row = JobRow {
        job: Job::Council,
        main: Line {
            first: profile(Provider::Codex, "gpt-6.1-sol", "medium"),
            then: Then::Wait,
        },
        small: None,
    };
    let sage = mac.for_space(Some("Sage"), &[space_row], &signed_in);
    let MemberPick::Starts(pick) = resolved(&sage, Provider::Codex, IfSpent::Wait, &[]).unwrap()
    else {
        panic!("starts");
    };
    assert_eq!(pick.profile.effort, "medium");
    assert!(
        pick.reason.contains("Sage's Council row"),
        "{}",
        pick.reason
    );
    // Signed out: left out, never moved to the other provider.
    let codex_out = BTreeSet::from([Provider::Codex]);
    let left = here
        .resolve_member(
            "Code council",
            Provider::Codex,
            IfSpent::Wait,
            &limits(&[], &codex_out),
            &when,
        )
        .unwrap();
    assert_eq!(
        left,
        MemberPick::LeftOut("Codex is not signed in on this Mac".into())
    );
}

fn skipping_reviewer() -> JobRow {
    JobRow {
        job: Job::Verifier {
            focus: "Correctness".into(),
        },
        main: Line {
            first: opus(),
            then: Then::Skip,
        },
        small: None,
    }
}

#[test]
fn a_skip_row_skips_only_once_its_first_choice_cannot_run() {
    let none = BTreeSet::new();
    let row = skipping_reviewer();
    let pick = resolve(
        &row,
        false,
        true,
        &limits(&claude_weekly(80.), &none),
        &when,
    )
    .unwrap();
    assert_eq!((pick.profile, pick.skip), (opus(), None));
    let pick = resolve(
        &row,
        false,
        true,
        &limits(&claude_weekly(96.), &none),
        &when,
    )
    .unwrap();
    assert!(!pick.waits);
    assert_eq!(pick.until, Some(MONDAY));
    // Right now says it in the present; the review's record, afterwards.
    assert_eq!(
        pick.reason,
        "Claude's weekly limit is at 96% (moves on at 95%)"
    );
    assert_eq!(
        pick.skip.as_deref(),
        Some("Claude's weekly limit was at 96%; its row says skip")
    );
    let claude_out = BTreeSet::from([Provider::Claude]);
    let pick = resolve(&row, false, true, &limits(&[], &claude_out), &when).unwrap();
    assert_eq!(
        pick.skip.as_deref(),
        Some("Claude is not signed in on this Mac; its row says skip")
    );
    // Where it may not skip, such as with an open finding, it waits as a wait row does.
    let pick = resolve(
        &row,
        false,
        false,
        &limits(&claude_weekly(96.), &none),
        &when,
    )
    .unwrap();
    assert_eq!((pick.waits, pick.skip), (true, None));
}

#[test]
fn only_verifier_rows_may_skip() {
    let mut selection = table();
    selection.jobs[3] = skipping_reviewer();
    selection.jobs[3].small = Some(selection.jobs[3].main.clone());
    selection.validate().unwrap();
    for index in [0, 1, 2, 4] {
        let mut refused = table();
        refused.jobs[index].main.then = Then::Skip;
        let name = refused.jobs[index].job.name();
        assert_eq!(
            refused.validate().unwrap_err().to_string(),
            format!("{name}: only reviews can be skipped. Choose a Codex model or wait.")
        );
    }
}

#[test]
fn a_saved_line_reads_wait_model_or_skip() {
    let first = serde_json::to_value(opus()).unwrap();
    let read = |line: serde_json::Value| serde_json::from_value::<Line>(line).unwrap().then;
    assert_eq!(read(serde_json::json!({"first": first})), Then::Wait);
    assert_eq!(
        read(serde_json::json!({"first": first, "then": sol()})),
        Then::Model(sol())
    );
    assert_eq!(
        read(serde_json::json!({"first": first, "then": "skip"})),
        Then::Skip
    );
    for then in [Then::Wait, Then::Model(sol()), Then::Skip] {
        let line = Line {
            first: opus(),
            then,
        };
        let saved = serde_json::to_value(&line).unwrap();
        assert_eq!(saved.get("then").is_none(), line.then == Then::Wait);
        assert_eq!(serde_json::from_value::<Line>(saved).unwrap(), line);
    }
}

#[test]
fn rows_follow_the_configured_verifiers() {
    let mut verification = VerificationSettings::default();
    let mut selection = table();
    selection.fit(&verification);
    // Regressions has no row: it uses a copy of the first reviewer's; Tests, a tester, too.
    let names: Vec<_> = selection.jobs.iter().map(|r| r.job.name()).collect();
    assert_eq!(
        names,
        [
            "Coordinator",
            "Implementer",
            "Tester",
            "Tests",
            "Correctness",
            "Regressions",
            "Assistant"
        ]
    );
    assert_eq!(selection.copied, ["Tests", "Regressions"]);
    assert_eq!(selection.jobs[5].main, selection.jobs[4].main);
    // A verifier no longer configured loses its row.
    verification.verifiers.retain(|v| v.focus != "Correctness");
    verification.levels[0]
        .verifiers
        .retain(|f| f != "Correctness");
    let mut selection = table();
    selection.fit(&verification);
    assert!(
        selection
            .row(&Job::Verifier {
                focus: "Correctness".into()
            })
            .is_none()
    );
    // With no reviewer row to copy, the tester's is used.
    assert_eq!(
        selection
            .row(&Job::Verifier {
                focus: "Regressions".into()
            })
            .unwrap()
            .main,
        table().jobs[2].main
    );
}

#[test]
fn a_role_and_focus_name_their_job() {
    let verification = VerificationSettings::default();
    let job = |role, focus| Job::for_role(role, focus, &verification);
    let verifier = |focus: &str| {
        Some(Job::Verifier {
            focus: focus.into(),
        })
    };
    assert_eq!(job(Role::Implementer, None), Some(Job::Implementer));
    assert_eq!(
        job(Role::Reviewer, Some(" regressions ")),
        verifier("Regressions")
    );
    // An ad-hoc reviewer is like the first configured reviewer.
    assert_eq!(
        job(Role::Reviewer, Some("Security")),
        verifier("Correctness")
    );
    assert_eq!(job(Role::Tester, Some("Tests")), verifier("Tests"));
    assert_eq!(job(Role::Tester, Some("Load")), Some(Job::Tester));
    assert_eq!(job(Role::Maintenance, None), None);
}

#[test]
fn sorting_uses_only_the_keepers_claude_choice() {
    let mut selection = table();
    assert_eq!(selection.sorting_model(), None);
    let keeper = |first: ModelProfile, then: Then| JobRow {
        job: Job::Keeper,
        main: Line { first, then },
        small: None,
    };
    selection.jobs.push(keeper(sol(), Then::Model(sonnet())));
    assert_eq!(selection.sorting_model(), Some(&sonnet()));
    check_sorting_model(selection.keeper()).unwrap();
    *selection.row_mut(&Job::Keeper).unwrap() = keeper(sol(), Then::Wait);
    assert_eq!(selection.sorting_model(), None);
    assert!(
        check_sorting_model(selection.keeper())
            .unwrap_err()
            .to_string()
            .starts_with("Sorting comments needs a Claude model")
    );
    assert!(
        check_sorting_model(None)
            .unwrap_err()
            .to_string()
            .contains("Choose a PR keeper model in Models first")
    );
}

#[test]
fn a_space_row_overrides_this_macs_unless_none_of_its_choices_is_signed_in() {
    let mac = table();
    let space_row = JobRow {
        job: Job::Coordinator,
        main: Line {
            first: sol(),
            then: Then::Wait,
        },
        small: None,
    };
    let signed_in = BTreeSet::new();
    let sage = mac.for_space(Some("Sage"), std::slice::from_ref(&space_row), &signed_in);
    let from = |table: &SpaceTable, job: &Job| {
        let row = table.rows.iter().find(|row| row.job.is(job)).unwrap();
        (row.resolved.from, row.resolved.value.main.first.clone())
    };
    assert_eq!(
        from(&sage, &Job::Coordinator),
        (cascade::Layer::Space, sol())
    );
    assert_eq!(
        from(&sage, &Job::Implementer),
        (cascade::Layer::ThisMac, opus())
    );
    let pick = (sage.resolve(
        &Job::Coordinator,
        false,
        false,
        &limits(&[], &signed_in),
        &when,
    ))
    .unwrap();
    assert_eq!(
        (pick.profile, pick.reason.as_str()),
        (sol(), "Sage's Coordinator row: First choice")
    );

    let codex_out = BTreeSet::from([Provider::Codex]);
    let sage = mac.for_space(Some("Sage"), &[space_row], &codex_out);
    assert_eq!(
        from(&sage, &Job::Coordinator),
        (cascade::Layer::ThisMac, opus())
    );
    let pick = (sage.resolve(
        &Job::Coordinator,
        false,
        false,
        &limits(&[], &codex_out),
        &when,
    ))
    .unwrap();
    assert_eq!(pick.profile, opus());
    assert_eq!(
        pick.reason,
        "Sage's Coordinator row falls back to this Mac's: Codex is not signed in on this Mac. \
         First choice"
    );

    // Without overrides, the Space resolves exactly as this Mac does.
    let plain = mac.for_space(Some("Sage"), &[], &signed_in);
    assert_eq!(plain.selection.jobs, mac.jobs);
    assert!(
        plain
            .rows
            .iter()
            .all(|row| row.resolved.from == cascade::Layer::ThisMac)
    );
}

#[test]
fn small_work_resolves_a_space_row_by_its_small_work_line() {
    let mac = table();
    let space_row = |main: ModelProfile, small: ModelProfile| JobRow {
        job: Job::Implementer,
        main: Line {
            first: main,
            then: Then::Wait,
        },
        small: Some(Line {
            first: small,
            then: Then::Wait,
        }),
    };
    let codex_out = BTreeSet::from([Provider::Codex]);
    let limits = limits(&[], &codex_out);
    let haiku = profile(Provider::Claude, "haiku", "low");
    let pick = |row: JobRow, small: bool| {
        (mac.for_space(Some("Sage"), &[row], &codex_out))
            .resolve(&Job::Implementer, small, false, &limits, &when)
            .unwrap()
    };

    // Sage's small-work line runs here though its main line does not.
    let small = pick(space_row(sol(), haiku.clone()), true);
    assert_eq!(small.profile, haiku);
    assert_eq!(
        small.reason,
        "Sage's Implementer row: First choice for small work"
    );
    assert_eq!(pick(space_row(sol(), haiku.clone()), false).profile, opus());

    // Sage's small-work line does not run here: small work falls back to this Mac's row.
    let small = pick(space_row(haiku.clone(), sol()), true);
    assert_eq!(small.profile, sonnet());
    assert!(
        small
            .reason
            .starts_with("Sage's Implementer row falls back to this Mac's: Codex"),
        "{}",
        small.reason
    );
    assert_eq!(pick(space_row(haiku.clone(), sol()), false).profile, haiku);
}

#[test]
fn a_space_row_that_breaks_the_tables_rules_is_left_out_with_a_note() {
    let mac = table();
    // Two choices on the one Claude subscription.
    let row = JobRow {
        job: Job::Coordinator,
        main: Line {
            first: sonnet(),
            then: Then::Model(opus()),
        },
        small: None,
    };
    let signed_in = BTreeSet::new();
    let sage = mac.for_space(Some("Sage"), &[row], &signed_in);
    let resolved = &sage
        .rows
        .iter()
        .find(|r| r.job == Job::Coordinator)
        .unwrap()
        .resolved;
    assert_eq!(resolved.from, cascade::Layer::ThisMac);
    assert!(
        resolved.notes[0].contains("breaks the table's rules"),
        "{:?}",
        resolved.notes
    );
    let pick = (sage.resolve(
        &Job::Coordinator,
        false,
        false,
        &limits(&[], &signed_in),
        &when,
    ))
    .unwrap();
    assert_eq!(pick.profile, opus());
    assert!(
        pick.reason
            .starts_with("Sage's Coordinator row falls back to this Mac's: it breaks")
    );
}
