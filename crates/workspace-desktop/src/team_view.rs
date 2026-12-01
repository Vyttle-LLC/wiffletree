//! A project's tickets with their repository, agents, verification cycles and decision ledger.
use super::*;
use gpui_component::button::ButtonVariants;
use inspector::{copyable, parent_branch};
use ui::{card, empty_state, hint, icon, mono, pill, section, session_icon, ticket_state_color};
use wording::humanize;
use workspace_core::council::{
    CouncilResult, CouncilState, MemberState, Mode, Verdict, letter, member_names, short,
};
use workspace_core::method::Method;

mod runs;

impl Inspector {
    pub(super) fn team_panel(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let (Some(session), Some(index)) =
            (self.shared.selected_session(), self.shared.index.as_ref())
        else {
            return div();
        };
        // Every ticket belongs to the project's coordinator; its agents show the same list.
        let owner = match session.parent_id.as_ref() {
            Some(parent) if session.role != Role::ProjectOrchestrator => {
                index.session(parent).unwrap_or(session)
            }
            _ => session,
        };
        self.tickets(owner, index, p, cx)
    }

    fn session_link(
        &self,
        session: &Session,
        label: String,
        show_provider: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = session.id.clone();
        div()
            .id(SharedString::from(format!("team-{id}")))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py(px(6.))
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(p.overlay.opacity(0.7)))
            .on_click(cx.listener(move |_, _, _, c| c.emit(Intent::Select(id.clone()))))
            .child(
                icon(session_icon(session.role))
                    .size(px(14.))
                    .text_color(p.subtle),
            )
            .child(div().flex_1().min_w_0().text_ellipsis().child(label))
            .when(show_provider, |d| {
                d.child(hint(session.provider.label(), p))
            })
            .child(ui::session_badge(&self.shared, session, p))
            .child(icon("chevron-right").size(px(12.)).text_color(p.subtle))
    }

    /// A ticket's agent with the model it runs and why that model was chosen.
    fn ticket_agent(
        &self,
        agent: &Session,
        index: &WorkspaceIndex,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let runtime = self.shared.runtime(&agent.id);
        let label = index.agent_label(agent);
        let mut entry = div()
            .flex()
            .flex_col()
            .child(self.session_link(agent, label, false, p, cx));
        if let Some(profile) = runtime.and_then(|r| r.profile.as_ref()) {
            let reason =
                runtime.and_then(|r| r.selection.as_ref()).map(|selection| {
                    match selection.chosen_by {
                        Chooser::Coordinator { .. } => selection.reason.clone(),
                        _ => models::chosen_by(selection, index),
                    }
                });
            entry = entry.child(
                div()
                    .pl(px(30.))
                    .pr_2()
                    .pb(px(6.))
                    .mt(px(-4.))
                    .flex()
                    .flex_col()
                    .child(hint(
                        models::profile_label(&self.shared.catalog, profile),
                        p,
                    ))
                    .children(reason.map(|reason| hint(reason, p).italic().line_clamp(2))),
            );
        }
        entry
    }

    fn tickets(
        &self,
        coordinator: &Session,
        index: &WorkspaceIndex,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let snapshot = index.snapshot();
        let tickets: Vec<_> = index.tickets_owned_by(&coordinator.id).collect();
        let mut body = div().flex().flex_col().gap_3().child(
            section("TICKETS", p).child(
                button("new-ticket-panel")
                    .primary()
                    .icon(icon("plus"))
                    .label("New ticket")
                    .on_click(cx.listener(|_, _, _, c| {
                        c.emit(Intent::Create {
                            kind: Creation::Ticket,
                            ticket: None,
                        })
                    })),
            ),
        );
        if tickets.is_empty() {
            body = body.child(empty_state(
                "task",
                "No tickets yet",
                "A ticket is one bounded piece of work with acceptance criteria. It gets its own branch, worktree and agents.",
                p,
            ));
        }
        let repository_of =
            |ticket: &Ticket| (snapshot.repositories.iter()).find(|r| r.id == ticket.repository_id);
        // Archived agents appear only while the sidebar is showing them.
        let agents_of = |ticket: &Ticket| {
            (index.agents(&ticket.id))
                .filter(|s| self.shared.listed(s))
                .collect::<Vec<_>>()
        };
        for ticket in tickets {
            let ticket_id = ticket.id.clone();
            let (state, state_color) = match wording::waiver_note(ticket) {
                Some(_) => ("Accepted with waiver".to_owned(), p.yellow),
                None => (
                    wording::ticket_state_label(ticket),
                    ticket_state_color(ticket, p),
                ),
            };
            let mut entry =
                card(p)
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(wording::ticket_label(snapshot, ticket)),
                            )
                            .children(warning_badge(snapshot, ticket, p))
                            .child(pill(state, state_color)),
                    )
                    .children(wording::blocked_review_note(ticket).map(|note| hint(note, p)))
                    .child(hint(ticket.brief.clone(), p).line_clamp(4))
                    .child(copyable("Branch", &ticket.branch, p))
                    .children(parent_branch(index, ticket, p))
                    .children(
                        ticket
                            .waiver
                            .as_ref()
                            .map(|reason| waiver_block(ticket, reason, p)),
                    )
                    .children(ticket.pull_request.as_ref().map(|pr| {
                        pr_block(&ticket.id, pr, wording::pr_checked(snapshot, ticket), p)
                    }))
                    .children(
                        wording::host_merge_lines(ticket, repository_of(ticket))
                            .map(|lines| labelled_block("Merged by Wiffletree", lines, p)),
                    )
                    .children(wording::keeper_lines(ticket).map(|lines| keeper_block(lines, p)))
                    .children(
                        wording::withdrawn_lines(ticket)
                            .into_iter()
                            .map(|lines| keeper_block(lines, p)),
                    )
                    .children(wording::comments_lines(ticket).map(|lines| keeper_block(lines, p)));
            let rounds = wording::verification_lines(ticket);
            if !rounds.is_empty() {
                let mut list = div().flex().flex_col().gap_1();
                for line in rounds {
                    list = list.child(hint(line, p));
                }
                for skipped in ticket.verification.iter().flat_map(|v| &v.skipped) {
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(hint(skipped.role.agent_label(Some(&skipped.focus)), p))
                            .child(pill("Skipped", p.subtle))
                            .child(hint(skipped.reason.clone(), p).min_w_0()),
                    );
                }
                entry = entry.child(list);
            }
            // The latest run shows its own councils; the rest are listed below it.
            let run = ticket.method_runs.last();
            if !ticket.attempts.is_empty() {
                let bake_off = run.filter(|r| r.method == Method::BakeOff);
                entry = entry.child(runs::attempts_block(ticket, bake_off, p));
            }
            if let Some(run) = run.filter(|r| r.method == Method::HillClimb) {
                entry = entry.child(runs::hill_climb_block(ticket, run, p));
            }
            let others: Vec<&CouncilResult> = (ticket.councils.iter().rev())
                .filter(|c| run.is_none_or(|run| !run.councils.contains(&c.number)))
                .collect();
            if !others.is_empty() {
                entry =
                    entry.child(section(format!("COUNCILS · {}", others.len()), p).child(
                        hint("never accept or block a ticket", p).text_size(px(font::CAPTION)),
                    ));
                for council in others {
                    entry = entry.child(council_block(council, p));
                }
            }
            let ledger = wording::ledger_rows(ticket);
            if !ledger.is_empty() {
                let untriaged = ledger
                    .iter()
                    .filter(|row| row.status == EntryStatus::Untriaged)
                    .count();
                entry = entry
                    .child(
                        section(format!("DECISION LEDGER · {}", ledger.len()), p).child(
                            hint(format!("{untriaged} untriaged"), p).text_size(px(font::CAPTION)),
                        ),
                    )
                    .child(ledger_list(ledger, p));
            }
            let agents = agents_of(ticket);
            if !agents.is_empty() {
                let mut list = div().flex().flex_col().mx(px(-8.));
                for agent in agents {
                    list = list.child(self.ticket_agent(agent, index, p, cx));
                }
                entry = entry.child(list);
            }
            if ticket.is_open() {
                entry = entry.child(
                    div().flex().child(
                        button(SharedString::from(format!("assign-{ticket_id}")))
                            .ghost()
                            .icon(icon("plus"))
                            .label("Assign agent")
                            .on_click(cx.listener(move |_, _, _, c| {
                                c.emit(Intent::Create {
                                    kind: Creation::Agent,
                                    ticket: Some(ticket_id.clone()),
                                })
                            })),
                    ),
                );
            }
            body = body.child(entry);
        }
        // Older stores can contain workers created before ticket ownership existed.
        let unassigned: Vec<_> = (index.children(&coordinator.id))
            .filter(|s| {
                self.shared.listed(s)
                    && s.role != Role::TaskOrchestrator
                    && self
                        .shared
                        .runtime(&s.id)
                        .is_none_or(|r| r.ticket_id.is_none())
            })
            .collect();
        if !unassigned.is_empty() {
            let mut list = div()
                .flex()
                .flex_col()
                .child(section("WITHOUT A TICKET", p));
            for agent in unassigned {
                list = list.child(self.session_link(agent, agent.name.clone(), true, p, cx));
            }
            body = body.child(list);
        }
        body
    }
}

/// Why the coordinator accepted the ticket despite a blocked cycle, and what it left open.
fn waiver_block(ticket: &Ticket, reason: &str, p: Palette) -> Div {
    let open: Vec<&str> = ticket
        .ledger
        .iter()
        .filter(|e| e.status == EntryStatus::Open)
        .map(|e| e.id.as_str())
        .collect();
    // A ticket published under a waiver is still open.
    let at = match ticket.state {
        TicketState::Accepted => " at acceptance",
        _ => "",
    };
    let left = if open.is_empty() {
        "Verdict stays blocked".to_owned()
    } else {
        format!("Open{at}: {} · verdict stays blocked", open.join(", "))
    };
    div()
        .border_l_2()
        .border_color(p.yellow)
        .rounded_r(px(6.))
        .bg(p.yellow.opacity(0.06))
        .px(px(10.))
        .py(px(6.))
        .text_size(px(font::SMALL))
        .child(
            div()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child("Waived by the coordinator."),
                )
                .child(reason.to_owned()),
        )
        .child(hint(left, p).text_size(px(font::CAPTION)))
}

/// The ticket's PR as the watcher last read it, with a link to it on GitHub.
fn pr_block(ticket_id: &str, pr: &PullRequest, checked: Option<String>, p: Palette) -> Div {
    let url = pr.url.clone();
    let mut details = format!("Head {}", short_sha(&pr.head));
    if let Some(checked) = checked {
        details.push_str(&format!(" · {}", checked.to_lowercase()));
    }
    div()
        .border_l_2()
        .border_color(p.focus)
        .rounded_r(px(6.))
        .bg(p.focus.opacity(0.06))
        .px(px(10.))
        .py(px(6.))
        .text_size(px(font::SMALL))
        .child(wording::pr_sentence(pr))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(6.))
                .text_size(px(font::CAPTION))
                .child(
                    div()
                        .id(SharedString::from(format!("pr-link-{ticket_id}")))
                        .cursor_pointer()
                        .text_color(p.focus)
                        .hover(|d| d.underline())
                        .child("Open on GitHub")
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
                .child(hint(details, p).text_size(px(font::CAPTION))),
        )
}

/// What the PR keeper last did to the ticket's branch.
fn keeper_block(lines: (String, String), p: Palette) -> Div {
    labelled_block("PR keeper", lines, p)
}

/// Who acted on the ticket's PR, with a line and a detail line.
fn labelled_block(label: &'static str, (line, detail): (String, String), p: Palette) -> Div {
    div()
        .border_l_2()
        .border_color(p.accent)
        .rounded_r(px(6.))
        .bg(p.accent.opacity(0.05))
        .px(px(10.))
        .py(px(6.))
        .text_size(px(font::SMALL))
        .child(
            div()
                .flex()
                .gap_x(px(4.))
                .child(div().font_weight(FontWeight::MEDIUM).child(label))
                .child(div().flex_1().min_w_0().child(format!("· {line}"))),
        )
        .child(hint(detail, p).text_size(px(font::CAPTION)))
}

/// How a council stands, as its pill says it, and whether that is good news.
#[derive(Debug, PartialEq, Eq)]
enum Standing {
    Judging,
    Verdict(Verdict),
    First(String),
    NoResult,
}
fn standing(council: &CouncilResult) -> Standing {
    match (&council.state, &council.combined) {
        (CouncilState::Running, _) => Standing::Judging,
        (_, Some(combined)) => match (combined.overall, combined.order.first()) {
            (Some(verdict), _) => Standing::Verdict(verdict),
            (None, Some(first)) => Standing::First(first.clone()),
            (None, None) => Standing::NoResult,
        },
        _ => Standing::NoResult,
    }
}
/// While a council runs, each member and how far it is: "Claude 1 done, Claude 2 working".
fn members_progress(council: &CouncilResult) -> String {
    let names = member_names(&council.members);
    let said: Vec<String> = (council.members.iter().zip(names))
        .map(|(member, name)| match member.state {
            // In rounds a member's first reply counts as half its part.
            MemberState::Working if !member.replies.is_empty() => format!("{name} replied once"),
            state => format!("{name} {}", state.word()),
        })
        .collect();
    said.join(", ")
}
/// The subject, as "A 3be17a0 best so far · B a41c9e2 candidate".
fn subject_line(council: &CouncilResult) -> String {
    let parts: Vec<String> = (council.subject.iter().enumerate())
        .map(|(at, commit)| {
            let role = match (council.mode, at) {
                (Mode::Compare, 0) => " best so far",
                (Mode::Compare, _) => " candidate",
                (Mode::Rank, _) => "",
            };
            format!("{} {}{role}", letter(at), short(commit))
        })
        .collect();
    parts.join(" · ")
}
/// Each criterion's combined result: ▲, ＝ or ▼ in compare, the order in rank.
fn criterion_marks(council: &CouncilResult) -> Vec<(String, String, Option<Verdict>)> {
    let Some(combined) = &council.combined else {
        return vec![];
    };
    (council.rubric.iter().zip(&combined.criteria))
        .map(|(criterion, result)| {
            let mark = match result.verdict {
                Some(verdict) => verdict.glyph().to_owned(),
                None => result.order.join(" > "),
            };
            (criterion.id.clone(), mark, result.verdict)
        })
        .collect()
}
/// The result's one line: "2 of 3 better", or "A ranks first on 2 of 3 criteria".
fn result_line(council: &CouncilResult) -> Option<String> {
    let combined = council.combined.as_ref()?;
    Some(match (combined.overall, combined.order.first()) {
        (Some(verdict), _) => format!(
            "{} of {} {}",
            combined.agreeing.unwrap_or_default(),
            combined.replies,
            verdict.word()
        ),
        (None, Some(first)) => format!(
            "{first} ranks first on {} of {} criteria",
            combined.won(first),
            combined.criteria.len()
        ),
        (None, None) => return None,
    })
}
/// Each dissent, as "Codex: R2 worse, “chips now unreadable”".
fn dissent_lines(council: &CouncilResult) -> Vec<String> {
    let dissent = council.combined.iter().flat_map(|c| &c.dissent);
    dissent
        .map(|d| {
            let on = d
                .criterion
                .as_deref()
                .map_or(String::new(), |c| format!("{c} "));
            let why = d
                .why
                .as_deref()
                .map_or(String::new(), |w| format!(", “{w}”"));
            format!("{}: {on}{}{why}", d.member, d.said)
        })
        .collect()
}

/// One council on a ticket: its subject and rubric, its members' progress while it runs, and
/// once combined each criterion's verdict or order with the dissent under it and what to
/// improve next.
fn council_block(council: &CouncilResult, p: Palette) -> Div {
    let (word, color) = match standing(council) {
        Standing::Judging => ("judging".to_owned(), p.yellow),
        Standing::Verdict(Verdict::Better) => ("better".to_owned(), p.green),
        Standing::Verdict(Verdict::Same) => ("same".to_owned(), p.subtle),
        Standing::Verdict(Verdict::Worse) => ("worse".to_owned(), p.red),
        Standing::First(first) => (format!("{first} first"), p.green),
        Standing::NoResult => ("no result".to_owned(), p.subtle),
    };
    let head = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_weight(FontWeight::MEDIUM)
                .child(format!("{} · {}", council.council, council.mode.name())),
        )
        .child(pill(word, color));
    let marks = criterion_marks(council);
    let rubric = (council.rubric.iter()).map(|criterion| {
        let mark = marks.iter().find(|(id, ..)| *id == criterion.id);
        let mark_color = match mark.and_then(|(_, _, verdict)| *verdict) {
            Some(Verdict::Better) => p.green,
            Some(Verdict::Worse) => p.red,
            _ => p.subtle,
        };
        div()
            .flex()
            .items_start()
            .gap_2()
            .child(mono(criterion.id.clone(), p).w(px(24.)).flex_none())
            .child(hint(criterion.text.clone(), p).flex_1().min_w_0())
            .children(mark.map(|(_, mark, _)| {
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(mark_color)
                    .child(mark.clone())
            }))
    });
    let next = (council.combined.iter().flat_map(|c| &c.next)).map(|next| {
        hint(
            format!(
                "Next: “{}” · {} of {}",
                next.text,
                next.members,
                council.combined.as_ref().map_or(0, |c| c.replies)
            ),
            p,
        )
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(p.edge.opacity(edge::CARD))
        .bg(p.base)
        .child(head)
        .child(mono(subject_line(council), p))
        .child(eyebrow_line("RUBRIC · written by the coordinator", p))
        .children(rubric)
        .when(council.is_running(), |d| {
            d.child(hint(members_progress(council), p))
        })
        .children(result_line(council).map(|line| div().text_size(px(font::SMALL)).child(line)))
        .children(dissent_lines(council).into_iter().map(|line| {
            hint(line, p)
                .text_color(p.yellow)
                .text_size(px(font::CAPTION))
        }))
        .children(next)
        .children(
            council
                .why
                .as_ref()
                .map(|why| hint(format!("No result: {why}"), p)),
        )
}
fn eyebrow_line(text: &'static str, p: Palette) -> Div {
    div()
        .pt_1()
        .text_size(px(font::META))
        .text_color(p.subtle)
        .child(text)
}

/// Each entry's id, summary, place and decision, with its status as a pill.
fn ledger_list(rows: Vec<wording::LedgerRow>, p: Palette) -> Div {
    let line = p.edge.opacity(edge::HALF);
    let mut list = div().flex().flex_col().border_t_1().border_color(line);
    for row in rows {
        let color = match row.status {
            EntryStatus::Open => p.red,
            EntryStatus::Fixed => p.green,
            EntryStatus::Untriaged => p.focus,
            EntryStatus::FixNow => p.yellow,
            EntryStatus::FollowUp => p.blue,
            EntryStatus::Noted | EntryStatus::WontFix => p.subtle,
        };
        list = list.child(
            div()
                .flex()
                .items_start()
                .gap(px(10.))
                .py(px(9.))
                .border_b_1()
                .border_color(line)
                .child(mono(row.id, p).w(px(28.)).flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(font::SMALL)).child(row.summary))
                        .child(
                            div()
                                .font_family(mono_font())
                                .text_size(px(font::META))
                                .text_color(p.subtle)
                                .child(row.place),
                        )
                        .child(hint(row.note, p).text_size(px(font::CAPTION))),
                )
                .child(pill(humanize(row.status.label()), color)),
        );
    }
    list
}

/// Flags an open ticket whose branch has fallen behind its base or overlaps another open
/// ticket's, or whose check could not run; hovering lists the warnings.
fn warning_badge(snapshot: &Snapshot, ticket: &Ticket, p: Palette) -> Option<impl IntoElement> {
    let warnings = snapshot
        .branch_warnings
        .iter()
        .find(|w| w.ticket_id == ticket.id)
        .filter(|_| ticket.is_open())?;
    let label = warning_label(warnings);
    let color = match label {
        "Conflicts" => p.red,
        "Behind" => p.subtle,
        _ => p.yellow,
    };
    let lines = warnings.lines().join("\n");
    Some(
        pill(label, color)
            .id(SharedString::from(format!("warnings-{}", ticket.id)))
            .tooltip(move |w, c| gpui_component::tooltip::Tooltip::new(lines.clone()).build(w, c)),
    )
}

/// The most pressing warning: a check that could not run outranks overlaps and drift.
fn warning_label(warnings: &BranchWarnings) -> &'static str {
    if warnings.has_conflicts() {
        "Conflicts"
    } else if !warnings.failures.is_empty() || warnings.overlaps.iter().any(|o| o.failure.is_some())
    {
        "Check failed"
    } else if !warnings.overlaps.is_empty() {
        "Overlaps"
    } else {
        "Behind"
    }
}

#[cfg(test)]
mod tests {
    use super::runs::{Outcome, attempt_rows, bake_stages, round_rows, run_status};
    use super::{
        Standing, criterion_marks, dissent_lines, members_progress, result_line, standing,
        subject_line, warning_label,
    };
    use workspace_core::attempt::{Attempt, AttemptState};
    use workspace_core::council::{
        CouncilResult, CouncilState, CriterionReply, MemberRecord, MemberState, Mode, Reply, Seat,
        Verdict, Working, combine, member_names, rubric,
    };
    use workspace_core::method::{Method, MethodRun, RunState};
    use workspace_core::{BranchOverlap, BranchWarnings, Provider, Ticket};

    fn member(provider: Provider, state: MemberState, reply: Option<Reply>) -> MemberRecord {
        MemberRecord {
            seat: Seat::Claude,
            provider: Some(provider),
            duty: "d".into(),
            profile: None,
            session_id: None,
            worktrees: vec![],
            state,
            reason: None,
            replies: reply.into_iter().collect(),
            turns_without_reply: 0,
            replied_this_turn: false,
        }
    }
    fn reply(verdicts: [Verdict; 2], overall: Verdict, why: &str) -> Reply {
        Reply {
            criteria: (verdicts.iter().enumerate())
                .map(|(at, v)| CriterionReply {
                    id: format!("R{}", at + 1),
                    verdict: Some(*v),
                    order: None,
                    why: why.into(),
                })
                .collect(),
            overall: Some(overall),
            next: "Fix dark chips".into(),
        }
    }
    fn council(members: Vec<MemberRecord>, state: CouncilState) -> CouncilResult {
        let rubric = rubric(&["Finds a council".into(), "Providers obvious".into()]).unwrap();
        let mut council = CouncilResult {
            id: "t:1".into(),
            number: 1,
            run: None,
            council: "UX council".into(),
            council_version: "v1".into(),
            mode: Mode::Compare,
            working: Working::Independent,
            rubric: rubric.clone(),
            subject: vec!["3be17a0aaaa".into(), "a41c9e2bbbb".into()],
            attempts: vec![],
            base: String::new(),
            instructions: String::new(),
            started_at: 0,
            finished_at: None,
            state,
            why: None,
            pass: 1,
            members,
            combined: None,
        };
        if state == CouncilState::Done {
            let names = member_names(&council.members);
            let replies: Vec<(String, &Reply)> = (council.members.iter().zip(names))
                .filter_map(|(m, name)| Some((name, m.replies.last()?)))
                .collect();
            council.combined = combine(Mode::Compare, &rubric, 2, &replies);
        }
        council
    }

    #[test]
    fn a_running_council_shows_each_members_progress() {
        use MemberState::*;
        let running = council(
            vec![
                member(Provider::Claude, Replied, None),
                member(Provider::Claude, Working, None),
                member(Provider::Codex, Waiting, None),
            ],
            CouncilState::Running,
        );
        assert_eq!(standing(&running), Standing::Judging);
        assert_eq!(
            members_progress(&running),
            "Claude 1 done, Claude 2 working, Codex waiting"
        );
        assert_eq!(
            subject_line(&running),
            "A 3be17a0 best so far · B a41c9e2 candidate"
        );
        assert!(criterion_marks(&running).is_empty());
    }

    #[test]
    fn a_done_council_marks_each_criterion_and_keeps_the_dissent_under_it() {
        use Verdict::*;
        let done = council(
            vec![
                member(
                    Provider::Claude,
                    MemberState::Replied,
                    Some(reply([Better, Better], Better, "clear")),
                ),
                member(
                    Provider::Claude,
                    MemberState::Replied,
                    Some(reply([Better, Same], Better, "fine")),
                ),
                member(
                    Provider::Codex,
                    MemberState::Replied,
                    Some(reply([Better, Worse], Worse, "chips unreadable")),
                ),
            ],
            CouncilState::Done,
        );
        assert_eq!(standing(&done), Standing::Verdict(Better));
        let marks: Vec<String> = criterion_marks(&done)
            .into_iter()
            .map(|(_, m, _)| m)
            .collect();
        assert_eq!(marks, ["▲", "＝"]);
        assert_eq!(result_line(&done).as_deref(), Some("2 of 3 better"));
        assert!(dissent_lines(&done).contains(&"Codex: R2 worse, “chips unreadable”".to_owned()));
    }

    #[test]
    fn a_council_with_no_reply_says_no_result() {
        let ended = council(vec![], CouncilState::NoResult);
        assert_eq!(standing(&ended), Standing::NoResult);
        assert_eq!(result_line(&ended), None);
    }

    /// A hill climb whose round 1 was judged better and round 2 still judges.
    fn hill_climb() -> (MethodRun, Vec<CouncilResult>) {
        let better = |why| reply([Verdict::Better, Verdict::Same], Verdict::Better, why);
        let mut first = council(
            vec![
                member(Provider::Claude, MemberState::Replied, Some(better("a"))),
                member(Provider::Codex, MemberState::Replied, Some(better("b"))),
            ],
            CouncilState::Done,
        );
        first.run = Some(1);
        let mut second = council(
            vec![member(Provider::Codex, MemberState::Working, None)],
            CouncilState::Running,
        );
        second.number = 2;
        second.run = Some(1);
        second.subject = vec!["a41c9e2bbbb".into(), "7d03b18cccc".into()];
        let run = MethodRun {
            number: 1,
            method: Method::HillClimb,
            council: "UX council".into(),
            round_cap: 4,
            rubric: first.rubric.clone(),
            start_commit: "3be17a0aaaa".into(),
            best_commit: "a41c9e2bbbb".into(),
            councils: vec![1, 2],
            state: RunState::Running,
            ended: None,
            started_at: 0,
        };
        (run, vec![first, second])
    }

    #[test]
    fn a_hill_climb_shows_its_first_version_then_each_round_kept_or_judging() {
        let (run, councils) = hill_climb();
        let rows = round_rows(&run, &councils);
        let summary: Vec<(&str, &str, &Outcome)> = (rows.iter())
            .map(|r| (r.label.as_str(), r.commit.as_str(), &r.outcome))
            .collect();
        assert_eq!(
            summary,
            [
                ("Build", "3be17a0", &Outcome::Baseline),
                ("1", "a41c9e2", &Outcome::Kept),
                ("2", "7d03b18", &Outcome::Judging),
            ]
        );
        assert_eq!(rows[1].marks, [Some(Verdict::Better), Some(Verdict::Same)]);
        assert_eq!(rows[1].council, "2 of 2 better");
        assert_eq!(rows[2].council, "Council convened · Codex working");
        assert_eq!(run_status(&run, &councils), "Round 2 of 4");
    }

    #[test]
    fn a_bake_off_places_each_attempt_by_the_council_that_ranked_it() {
        let rank = |order: [&str; 2]| Reply {
            criteria: vec![CriterionReply {
                id: "R1".into(),
                verdict: None,
                order: Some(order.map(String::from).to_vec()),
                why: "fewer tables".into(),
            }],
            overall: None,
            next: "Fold the results table".into(),
        };
        let mut ranked = council(vec![], CouncilState::Done);
        ranked.mode = Mode::Rank;
        ranked.rubric.truncate(1);
        // The coordinator named B's head first: A is the council's B.
        ranked.subject = vec!["91cc0b7bbbb".into(), "5e2a1f0aaaa".into()];
        ranked.attempts = vec!["B".into(), "A".into()];
        let replies = [rank(["B", "A"]), rank(["B", "A"])];
        let named = [
            ("Claude".to_owned(), &replies[0]),
            ("Codex".to_owned(), &replies[1]),
        ];
        ranked.combined = combine(Mode::Rank, &ranked.rubric, 2, &named);
        let attempt = |letter: &str, state| Attempt {
            letter: letter.into(),
            branch: format!("wiffletree/store-{}", letter.to_lowercase()),
            worktree: String::new(),
            start_commit: String::new(),
            implementer: None,
            provider: Some(Provider::Claude),
            last_report: None,
            state,
            closed_at: None,
        };
        let ticket: Ticket = serde_json::from_value(serde_json::json!({
            "id": "t", "coordinator_id": "c", "title": "Store", "brief": "", "worktree": "",
            "branch": "wiffletree/store-a", "state": "ready_for_testing",
        }))
        .unwrap();
        let ticket = Ticket {
            councils: vec![ranked],
            attempts: vec![
                attempt("A", AttemptState::Kept),
                attempt("B", AttemptState::Closed),
            ],
            ..ticket
        };
        let rows = attempt_rows(&ticket);
        assert_eq!(rows[0].branch, "wiffletree/store-a @ 5e2a1f0");
        assert_eq!(rows[0].rank.as_deref(), Some("Rank 1 · R1 1st"));
        assert_eq!(rows[1].rank.as_deref(), Some("Rank 2 · R1 2nd"));
        assert_eq!(bake_stages(&ticket).1, 1);
    }

    #[test]
    fn a_failed_check_outranks_overlaps_and_drift_but_not_conflicts() {
        let mut warnings = BranchWarnings {
            base_ahead: 1,
            overlaps: vec![BranchOverlap::default()],
            failures: vec!["last fetch failed".into()],
            ..Default::default()
        };
        assert_eq!(warning_label(&warnings), "Check failed");
        warnings.base_conflicts.push("a.rs".into());
        assert_eq!(warning_label(&warnings), "Conflicts");
    }
}
