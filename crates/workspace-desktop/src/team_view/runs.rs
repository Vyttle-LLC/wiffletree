//! A ticket's method run and attempts in the Tickets panel: a hill climb's rounds against the
//! best commit so far, and a bake-off's attempts with the council's ranking.
use super::*;
use workspace_core::attempt::{Attempt, AttemptState};
use workspace_core::method::{Method, MethodRun};

/// One row of a hill climb's table: the first version, then each round's candidate.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct RoundRow {
    /// "Build", then "1", "2"…
    pub label: String,
    pub commit: String,
    /// Each criterion's combined verdict; none for the first version or a round still judging.
    pub marks: Vec<Option<Verdict>>,
    /// "3 of 3 better", or the members' progress while it judges.
    pub council: String,
    pub outcome: Outcome,
    pub dissent: Vec<String>,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Baseline,
    Judging,
    Kept,
    NotKept,
    NoResult,
}
impl Outcome {
    fn word(&self) -> &'static str {
        match self {
            Self::Baseline => "best baseline",
            Self::Judging => "judging",
            Self::Kept => "kept",
            Self::NotKept => "not kept",
            Self::NoResult => "no result",
        }
    }
}

/// The run's rounds as the table shows them: the version it started from, then each compare
/// council's candidate, kept when the council judged it better overall.
pub(super) fn round_rows(run: &MethodRun, councils: &[CouncilResult]) -> Vec<RoundRow> {
    let mut rows = vec![RoundRow {
        label: "Build".into(),
        commit: short(&run.start_commit).into(),
        marks: vec![None; run.rubric.len()],
        council: String::new(),
        outcome: Outcome::Baseline,
        dissent: vec![],
    }];
    for (at, council) in run.rounds(councils).into_iter().enumerate() {
        let combined = council.combined.as_ref();
        let marks = match combined {
            Some(combined) => combined.criteria.iter().map(|c| c.verdict).collect(),
            None => vec![None; run.rubric.len()],
        };
        let outcome = match (council.is_running(), combined.and_then(|c| c.overall)) {
            (true, _) => Outcome::Judging,
            (false, Some(Verdict::Better)) => Outcome::Kept,
            (false, Some(_)) => Outcome::NotKept,
            (false, None) => Outcome::NoResult,
        };
        let said = match council.is_running() {
            true => format!("Council convened · {}", members_progress(council)),
            false => result_line(council).unwrap_or_default(),
        };
        rows.push(RoundRow {
            label: (at + 1).to_string(),
            commit: council.subject.get(1).map_or("", |c| short(c)).into(),
            marks,
            council: said,
            outcome,
            dissent: dissent_lines(council),
        });
    }
    rows
}

/// How far a run is: "Round 3 of 4" while it goes, or why it ended.
pub(super) fn run_status(run: &MethodRun, councils: &[CouncilResult]) -> String {
    let rounds = run.rounds(councils).len();
    match (run.is_running(), run.method) {
        (true, Method::HillClimb) if rounds == 0 => "Building".into(),
        (true, Method::HillClimb) => format!("Round {rounds} of {}", run.round_cap),
        (true, _) => "Running".into(),
        (false, _) => format!(
            "Ended · {}",
            run.ended.as_deref().unwrap_or("its rounds are used")
        ),
    }
}

/// The stages a hill climb goes through, and which one it is at.
pub(super) fn hill_stages(
    run: &MethodRun,
    councils: &[CouncilResult],
    ticket: &Ticket,
) -> (Vec<String>, usize) {
    let mut stages = vec!["Build".to_owned()];
    stages.extend((1..=run.round_cap).map(|n| format!("Round {n}")));
    stages.extend(["Full review".to_owned(), "Accept".to_owned()]);
    let review = stages.len() - 2;
    let at = match (ticket.state, ticket.verification.is_some()) {
        (TicketState::Accepted, _) => review + 1,
        (_, true) if !run.is_running() => review,
        _ => run.rounds(councils).len(),
    };
    (stages, at)
}

/// One attempt as the bake-off shows it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct AttemptRow {
    pub letter: String,
    pub provider: Option<Provider>,
    /// "wiffletree/store-b @ 91cc0b7", the commit the council ranked when it did.
    pub branch: String,
    /// "Rank 1 · R1 1st · R2 1st · R3 2nd" once a council ranked it.
    pub rank: Option<String>,
    pub state: AttemptState,
}

/// The latest rank council among the ticket's, whose subject names attempts.
pub(super) fn latest_ranking(ticket: &Ticket) -> Option<&CouncilResult> {
    (ticket.councils.iter().rev())
        .find(|c| c.mode == Mode::Rank && !c.attempts.is_empty() && c.combined.is_some())
}

/// The ticket's attempts with each one's place in the latest ranking.
pub(super) fn attempt_rows(ticket: &Ticket) -> Vec<AttemptRow> {
    let ranking = latest_ranking(ticket);
    (ticket.attempts.iter())
        .map(|attempt: &Attempt| {
            let at = ranking.and_then(|r| r.attempts.iter().position(|a| *a == attempt.letter));
            let ranked = ranking
                .zip(at)
                .and_then(|(r, at)| Some((r, at, r.combined.as_ref()?)));
            let branch = match ranked {
                Some((council, at, _)) => {
                    format!("{} @ {}", attempt.branch, short(&council.subject[at]))
                }
                None => attempt.branch.clone(),
            };
            let rank = ranked.map(|(_, at, combined)| {
                let letter = letter(at);
                let place = |order: &[String]| order.iter().position(|l| *l == letter);
                let mut parts = vec![format!(
                    "Rank {}",
                    place(&combined.order).map_or(0, |p| p + 1)
                )];
                for criterion in &combined.criteria {
                    if let Some(place) = place(&criterion.order) {
                        parts.push(format!("{} {}", criterion.id, ordinal(place + 1)));
                    }
                }
                parts.join(" · ")
            });
            AttemptRow {
                letter: attempt.letter.clone(),
                provider: attempt.provider,
                branch,
                rank,
                state: attempt.state,
            }
        })
        .collect()
}
fn ordinal(n: usize) -> String {
    let suffix = match n {
        1 => "st",
        2 => "nd",
        3 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// The stages a bake-off goes through, and which one it is at.
pub(super) fn bake_stages(ticket: &Ticket) -> (Vec<String>, usize) {
    let kept = (ticket.attempts.iter()).find(|a| a.state == AttemptState::Kept);
    let review = match kept {
        Some(kept) => format!("Full review on {}", kept.letter),
        None => "Full review".to_owned(),
    };
    let stages = vec!["Attempts".into(), "Ranked".into(), review, "Accept".into()];
    let at = match (ticket.state, ticket.verification.is_some()) {
        (TicketState::Accepted, _) => 3,
        (_, true) => 2,
        _ if latest_ranking(ticket).is_some() => 1,
        _ => 0,
    };
    (stages, at)
}

/// A row of stage chips, the current one marked.
fn stage_strip(stages: Vec<String>, at: usize, p: Palette) -> Div {
    let chip = |(index, stage): (usize, String)| {
        let color = match index.cmp(&at) {
            std::cmp::Ordering::Less => p.green,
            std::cmp::Ordering::Equal => p.focus,
            std::cmp::Ordering::Greater => p.subtle,
        };
        div()
            .px_2()
            .py(px(1.))
            .rounded_md()
            .border_1()
            .border_color(color.opacity(0.5))
            .text_size(px(font::CAPTION))
            .text_color(color)
            .when(index == at, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(stage)
    };
    div()
        .flex()
        .flex_wrap()
        .gap_1()
        .children(stages.into_iter().enumerate().map(chip))
}

fn verdict_color(verdict: Option<Verdict>, p: Palette) -> Hsla {
    match verdict {
        Some(Verdict::Better) => p.green,
        Some(Verdict::Worse) => p.red,
        _ => p.subtle,
    }
}

fn frame(p: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(p.edge.opacity(edge::CARD))
        .bg(p.base)
}

fn heading(title: String, status: String, color: Hsla) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::MEDIUM)
                .child(title),
        )
        .child(pill(status, color))
}

/// A run's rubric, each criterion's id and text, which the coordinator wrote and the run froze.
fn rubric_section(run: &MethodRun, p: Palette) -> Div {
    let rubric = (run.rubric.iter()).map(|criterion| {
        div()
            .flex()
            .items_start()
            .gap_2()
            .child(mono(criterion.id.clone(), p).w(px(24.)).flex_none())
            .child(hint(criterion.text.clone(), p).flex_1().min_w_0())
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(eyebrow_line(
            "RUBRIC · written by the coordinator, frozen for this run",
            p,
        ))
        .children(rubric)
}

/// A hill climb: its stages, its frozen rubric, the last council's next step, and a row for the
/// first version and each round with each criterion's mark against the best commit so far.
pub(super) fn hill_climb_block(ticket: &Ticket, run: &MethodRun, p: Palette) -> Div {
    let councils = &ticket.councils;
    let (stages, at) = hill_stages(run, councils, ticket);
    let status_color = match run.is_running() {
        true => p.yellow,
        false => p.subtle,
    };
    let rounds = run.rounds(councils);
    let last_done = rounds.iter().rev().find(|c| c.combined.is_some());
    let next = last_done.and_then(|council| {
        let combined = council.combined.as_ref()?;
        let first = combined.next.first()?;
        let round = rounds.iter().position(|c| c.number == council.number)? + 1;
        Some((round, first.text.clone(), first.members, combined.replies))
    });
    let header = (run.rubric.iter()).map(|c| {
        mono(c.id.clone(), p)
            .w(px(22.))
            .flex_none()
            .text_color(p.subtle)
    });
    let table_head = div()
        .flex()
        .gap_2()
        .text_size(px(font::CAPTION))
        .text_color(p.subtle)
        .child(div().w(px(36.)).flex_none().child("Round"))
        .child(div().w(px(56.)).flex_none().child("Commit"))
        .children(header)
        .child(div().flex_1().child("Council"))
        .child(div().flex_none().child("Result"));
    let rows = round_rows(run, councils).into_iter().map(|row| {
        let outcome_color = match row.outcome {
            Outcome::Kept => p.green,
            Outcome::Judging => p.yellow,
            Outcome::NotKept | Outcome::NoResult | Outcome::Baseline => p.subtle,
        };
        let marks = row.marks.iter().map(|mark| {
            div()
                .w(px(22.))
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(verdict_color(*mark, p))
                .child(mark.map_or("–", Verdict::glyph))
        });
        let council = match row.outcome {
            Outcome::Baseline => "first version; becomes best".to_owned(),
            _ => row.council.clone(),
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(36.)).flex_none().child(row.label.clone()))
                    .child(mono(row.commit.clone(), p).w(px(56.)).flex_none())
                    .children(marks)
                    .child(hint(council, p).flex_1().min_w_0())
                    .child(pill(row.outcome.word(), outcome_color)),
            )
            .children(row.dissent.into_iter().map(|line| {
                hint(line, p)
                    .pl(px(100.))
                    .text_color(p.yellow)
                    .text_size(px(font::CAPTION))
            }))
    });
    frame(p)
        .child(heading(
            format!("{} · {}", run.method.name(), run.council),
            run_status(run, councils),
            status_color,
        ))
        .child(stage_strip(stages, at, p))
        .child(rubric_section(run, p))
        .child(
            hint(
                "Compared against: the best commit so far. Changing the rubric starts a new run.",
                p,
            )
            .text_size(px(font::CAPTION)),
        )
        .children(next.map(|(round, text, members, of)| {
            div()
                .flex()
                .flex_col()
                .child(eyebrow_line("NEXT", p))
                .child(hint(
                    format!("From round {round}'s council: “{text}” · {members} of {of} members"),
                    p,
                ))
        }))
        .child(div().pt_1().child(table_head))
        .children(rows)
        .child(hint(
            format!("Best commit: {}. Stops after round {}, or after a round the council doesn't judge better; the best commit then goes through the review. Council results never accept a ticket.", short(&run.best_commit), run.round_cap),
            p,
        )
        .text_size(px(font::CAPTION)))
}

/// A ticket's attempts: each with its provider, branch, rank and state, the stages, and the
/// latest ranking's result with its dissent and next step.
pub(super) fn attempts_block(ticket: &Ticket, run: Option<&MethodRun>, p: Palette) -> Div {
    let (stages, at) = bake_stages(ticket);
    let kept = (ticket.attempts.iter()).find(|a| a.state == AttemptState::Kept);
    let ranking = latest_ranking(ticket);
    let status = match (kept, ranking) {
        (Some(kept), Some(_)) => format!("Ranked · {} chosen", kept.letter),
        (Some(kept), None) => format!("{} kept", kept.letter),
        (None, Some(_)) => "Ranked".to_owned(),
        (None, None) => format!("{} attempts", ticket.attempts.len()),
    };
    let title = match run {
        Some(run) => format!("{} · {}", run.method.name(), run.council),
        None => "Attempts".to_owned(),
    };
    let rows = attempt_rows(ticket).into_iter().map(|row| {
        let (state, color) = match row.state {
            AttemptState::Kept => ("kept", p.green),
            AttemptState::Closed => ("closed · branch kept", p.subtle),
            AttemptState::Open => ("open", p.yellow),
        };
        div()
            .flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .w(px(16.))
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(row.letter.clone()),
            )
            .children(
                row.provider
                    .map(|provider| pill(provider.label(), p.subtle).flex_none()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(mono(row.branch.clone(), p))
                    .children(row.rank.map(|rank| hint(rank, p))),
            )
            .child(pill(state, color).flex_none())
    });
    let unused = (ticket.attempts.len() < 3 && kept.is_none()).then(|| {
        hint(
            format!(
                "Up to 3 attempts; the coordinator made {}.",
                ticket.attempts.len()
            ),
            p,
        )
        .text_size(px(font::CAPTION))
    });
    let summary = ranking.map(|council| {
        let lines = (result_line(council).into_iter())
            .chain(dissent_lines(council))
            .chain(
                (council.combined.iter().flat_map(|c| &c.next))
                    .map(|n| format!("Next: “{}”", n.text)),
            );
        div()
            .flex()
            .flex_col()
            .child(eyebrow_line("WIFFLETREE · THE COUNCIL'S RANKING", p))
            .children(lines.map(|line| hint(line, p)))
    });
    frame(p)
        .child(heading(title, status, p.green))
        .child(stage_strip(stages, at, p))
        .children(run.map(|run| rubric_section(run, p)))
        .children(rows)
        .children(unused)
        .children(summary)
        .child(
            hint(
                "Attempts are branches on one ticket, each with its own worktree and implementer. Once one is kept, the others close with their branches kept, and the kept one is an ordinary ticket.",
                p,
            )
            .text_size(px(font::CAPTION)),
        )
}
