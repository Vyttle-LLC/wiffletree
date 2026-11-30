//! The table pinned above a coordinator's transcript: its tickets in progress with their status
//! and PR, from Wiffletree's records, so the coordinator never has to repeat them. It redraws with
//! the conversation when a new snapshot arrives and fetches nothing itself.
use super::*;
use conversation::{COLUMN, Conversation};
use gpui_component::ActiveTheme;
use ui::{hint, icon, pill, ticket_state_color};
use wording::ticket_state_label;

/// A coordinator's tickets split into the rows the table lists and the ones it counts as done.
/// Planned tickets without an open PR are neither: their work has not started.
pub(super) struct TicketTable<'a> {
    pub in_progress: Vec<&'a Ticket>,
    /// The done tickets held: those still in the snapshot, and the archive's once it is read.
    pub done: Vec<&'a Ticket>,
    /// How many tickets are done, from the snapshot's count of tickets owned, so it is right
    /// before the archive that lists most of them is read.
    pub done_count: usize,
}
impl<'a> TicketTable<'a> {
    /// `owned` is how many tickets the coordinator owns, open or not.
    pub(super) fn of(tickets: impl IntoIterator<Item = &'a Ticket>, owned: usize) -> Self {
        let mut table = Self {
            in_progress: vec![],
            done: vec![],
            done_count: 0,
        };
        let mut open = 0;
        for ticket in tickets {
            let pr_open =
                (ticket.pull_request.as_ref()).is_some_and(|pr| pr.state == PrState::Open);
            if !ticket.is_open() {
                table.done.push(ticket);
                continue;
            }
            open += 1;
            if ticket.state != TicketState::Planned || pr_open {
                table.in_progress.push(ticket);
            }
        }
        table.done_count = owned.saturating_sub(open).max(table.done.len());
        table
    }
    fn is_empty(&self) -> bool {
        self.in_progress.is_empty() && self.done_count == 0
    }
    /// The heading's counts, such as "2 in progress, 1 in review, 4 done", leaving out zeros.
    fn summary(&self) -> String {
        let in_review = self.in_progress.iter().filter(|t| t.in_review()).count();
        let counts = [
            (self.in_progress.len() - in_review, "in progress"),
            (in_review, "in review"),
            (self.done_count, "done"),
        ];
        let parts = counts.iter().filter(|(count, _)| *count > 0);
        let parts: Vec<_> = parts
            .map(|(count, words)| format!("{count} {words}"))
            .collect();
        parts.join(", ")
    }
}

/// The Tickets inspector's state wording, with the round while a review runs, such as
/// "Verifying · round 2".
pub(super) fn status(ticket: &Ticket) -> String {
    let state = ticket_state_label(ticket);
    match &ticket.verification {
        Some(cycle)
            if cycle.outcome == VerificationOutcome::Running && !cycle.rounds.is_empty() =>
        {
            format!("{state} · round {}", cycle.rounds.len())
        }
        _ => state,
    }
}

/// "#184 merged", "#12 draft", or "Not published" before the ticket has a PR.
pub(super) fn pr_label(ticket: &Ticket) -> String {
    let Some(pr) = &ticket.pull_request else {
        return "Not published".into();
    };
    let state = match pr.state {
        PrState::Open if pr.draft => "draft",
        PrState::Open => "open",
        PrState::Merged => "merged",
        PrState::Closed => "closed",
    };
    format!("#{} {state}", pr.number)
}

/// The warning under a ticket whose latest cycle has a verifier that did not sign off: each such
/// verifier's line, such as "Codex held back: wants the CI plan", and whether one didn't run.
/// Only an open ticket whose cycle runs or ended blocked warns; a done one keeps its row plain.
pub(super) fn verifier_alert(ticket: &Ticket, down: &DownCauses) -> Option<(String, bool)> {
    let cycle = (ticket.verification.as_ref())
        .filter(|cycle| ticket.is_open() && cycle.outcome != VerificationOutcome::Passed)?;
    let not_signed_off = cycle.not_signed_off(down);
    if not_signed_off.is_empty() {
        return None;
    }
    let lines: Vec<String> = not_signed_off.iter().map(NotSignedOff::pin_line).collect();
    let didnt_run = (not_signed_off.iter()).any(|v| matches!(v, NotSignedOff::DidNotRun { .. }));
    Some((lines.join(" · "), didnt_run))
}

impl Conversation {
    /// Pinned at the top of the selected coordinator's conversation while it has tickets.
    pub(super) fn ticket_table(
        &self,
        session: &Session,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let index = self.shared.index.as_ref()?;
        if session.role != Role::ProjectOrchestrator {
            return None;
        }
        let owned = index.snapshot().tickets_owned.get(&session.id).copied();
        let table = TicketTable::of(
            index.tickets_owned_by(&session.id),
            owned.unwrap_or_default() as usize,
        );
        if table.is_empty() {
            return None;
        }
        let link = cx.theme().link;
        let collapsed = cx.global::<Preferences>().collapse_ticket_table;
        let summary = table.summary();
        let head = div()
            .id("ticket-table-toggle")
            .flex()
            .items_center()
            .gap_1()
            .cursor_pointer()
            .text_color(p.subtle)
            .hover(|d| d.text_color(p.text))
            .child(
                icon(if collapsed {
                    "chevron-right"
                } else {
                    "chevron-down"
                })
                .size(px(12.)),
            )
            .child(div().flex_1().child(format!("Tickets · {summary}")))
            .child(hint("Live from Wiffletree", p).text_size(px(font::CAPTION)))
            .on_click(cx.listener(move |_, _, _, cx| {
                set_collapse_ticket_table(!collapsed, cx);
                cx.notify();
            }));
        let mut body = div()
            .w_full()
            .max_w(px(COLUMN))
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .rounded_lg()
            .border_1()
            .border_color(p.overlay)
            .bg(p.surface)
            .text_size(px(font::MESSAGE))
            .child(head);
        let row = |ticket: &&Ticket| {
            let alert = verifier_alert(ticket, &index.down_causes(ticket));
            ticket_row(ticket, alert, p, link)
        };
        if !collapsed {
            body = body.children(table.in_progress.iter().map(row));
            if table.done_count > 0 {
                let open = self.done_tickets_open;
                body = body.child(
                    div()
                        .id("ticket-table-done")
                        .flex()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .text_color(p.subtle)
                        .hover(|d| d.text_color(p.text))
                        .child(
                            icon(if open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            })
                            .size(px(12.)),
                        )
                        .child(format!("{} done", table.done_count))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.done_tickets_open = !view.done_tickets_open;
                            // Most done tickets are only in the archive.
                            if view.done_tickets_open {
                                cx.emit(Intent::DoneTicketsShown);
                            }
                            cx.notify();
                        })),
                );
                if open {
                    body = body.children(table.done.iter().map(row));
                }
            }
        }
        Some(
            div()
                .w_full()
                .px_4()
                .pt_2()
                .flex()
                .justify_center()
                .child(body),
        )
    }
}

/// One ticket: its title, its status in its state's color and its PR, linked when it has one.
/// The arrow after a PR link marks that it leaves the app. A verifier `alert` from
/// `verifier_alert` adds a second line with a red "Verifier down" pill when one didn't run, or
/// a yellow "Blocked" pill when one held back.
fn ticket_row(ticket: &Ticket, alert: Option<(String, bool)>, p: Palette, link: Hsla) -> Div {
    let pr = div().w(px(110.)).flex_none();
    let pr = match &ticket.pull_request {
        Some(pull_request) => {
            let url = pull_request.url.clone();
            pr.relative()
                .flex()
                .items_center()
                .gap(px(2.))
                .text_color(link)
                .child(
                    div()
                        .min_w_0()
                        .text_ellipsis()
                        .underline()
                        .child(pr_label(ticket)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(font::CAPTION))
                        .opacity(0.7)
                        .child("↗"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("ticket-table-pr-{}", ticket.id)))
                        .absolute()
                        .inset_0()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
        }
        None => pr
            .text_ellipsis()
            .text_color(p.subtle)
            .child(pr_label(ticket)),
    };
    let line = div()
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .child(ticket.title.clone()),
        )
        .child(
            div()
                .w(px(200.))
                .flex_none()
                .text_ellipsis()
                .text_color(ticket_state_color(ticket, p))
                .child(status(ticket)),
        )
        .child(pr);
    let alert = alert.map(|(text, didnt_run)| {
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                hint(text, p)
                    .flex_1()
                    .min_w_0()
                    .text_size(px(font::CAPTION))
                    .text_ellipsis(),
            )
            .child(match didnt_run {
                true => pill("Verifier down", p.red),
                false => pill("Blocked", p.yellow),
            })
    });
    div().flex().flex_col().child(line).children(alert)
}

#[cfg(test)]
mod tests {
    use super::{
        TicketTable, palette, pr_label, status, ticket_row, ticket_state_color, verifier_alert,
    };
    use gpui::{
        Context, IntoElement, Modifiers, ParentElement as _, Render, Styled as _, TestAppContext,
        Window, div, point, px,
    };
    use workspace_core::{DownCauses, MergeState, PrState, PullRequest, Ticket, TicketState};

    #[test]
    fn the_pin_warns_while_a_cycle_runs_of_a_verifier_that_held_back_or_is_down() {
        let mut ticket = ticket("t", TicketState::Verifying);
        let cycle = r#"{"cycle":1,"max_rounds":2,"outcome":"running","rounds":[{"round":1,"commit":"a","verifiers":[
            {"session_id":"codex","role":"reviewer","focus":"Codex","message_id":"m","result":"blocked","blocked_on":"wants the CI plan"},
            {"session_id":"claude","role":"reviewer","focus":"Claude","message_id":"m","result":"pending"}]}]}"#;
        ticket.verification = Some(serde_json::from_str(cycle).unwrap());
        assert_eq!(
            verifier_alert(&ticket, &DownCauses::new()),
            Some(("Codex held back: wants the CI plan".into(), false))
        );
        let down = DownCauses::from([("claude".into(), "it was archived".into())]);
        assert_eq!(
            verifier_alert(&ticket, &down),
            Some((
                "Codex held back: wants the CI plan · Claude didn't run: it was archived".into(),
                true
            ))
        );
        ticket.verification.as_mut().unwrap().rounds[0]
            .verifiers
            .remove(0);
        assert_eq!(verifier_alert(&ticket, &DownCauses::new()), None);
    }

    #[test]
    fn an_accepted_or_closed_ticket_gets_no_verifier_alert() {
        let cycle = r#"{"cycle":1,"max_rounds":2,"outcome":"blocked","rounds":[{"round":1,"commit":"a","verifiers":[
            {"session_id":"codex","role":"reviewer","focus":"Codex","message_id":"m","result":"pending"}]}]}"#;
        let mut blocked = ticket("t", TicketState::Blocked);
        blocked.verification = Some(serde_json::from_str(cycle).unwrap());
        assert_eq!(
            verifier_alert(&blocked, &DownCauses::new()),
            Some(("Codex didn't run: never reported".into(), true))
        );
        for done in [TicketState::Accepted, TicketState::Closed] {
            let mut ticket = blocked.clone();
            ticket.state = done;
            assert_eq!(
                verifier_alert(&ticket, &DownCauses::new()),
                None,
                "{done:?}"
            );
        }
    }

    fn ticket(id: &str, state: TicketState) -> Ticket {
        let stored = r#"{"id":"","coordinator_id":"c","title":"","brief":"","worktree":"","branch":"","state":"planned"}"#;
        let mut ticket: Ticket = serde_json::from_str(stored).unwrap();
        (ticket.id, ticket.title, ticket.state) = (id.into(), id.into(), state);
        ticket
    }
    fn pull_request(number: u64, state: PrState) -> PullRequest {
        let stored = r#"{"number":0,"url":"u","state":"open","draft":false,"base":"main","head":"h","merge_state":"clean","checks":"none","unresolved_threads":0,"comments":{}}"#;
        let mut pr: PullRequest = serde_json::from_str(stored).unwrap();
        (pr.number, pr.state) = (number, state);
        pr
    }

    #[test]
    fn the_table_lists_work_in_progress_and_counts_done_tickets() {
        let mut planned_with_pr = ticket("planned-pr", TicketState::Planned);
        planned_with_pr.pull_request = Some(pull_request(12, PrState::Open));
        let tickets = [
            ticket("implementing", TicketState::Assigned),
            ticket("planned", TicketState::Planned),
            ticket("blocked", TicketState::Blocked),
            ticket("accepted", TicketState::Accepted),
            ticket("closed", TicketState::Closed),
            ticket("passed", TicketState::Passed),
            planned_with_pr,
        ];
        let table = TicketTable::of(&tickets, tickets.len());
        let ids = |list: &[&Ticket]| list.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        assert_eq!(
            ids(&table.in_progress),
            ["implementing", "blocked", "passed", "planned-pr"]
        );
        assert_eq!(ids(&table.done), ["accepted", "closed"]);
        assert_eq!(table.done_count, 2);
    }

    #[test]
    fn done_tickets_only_the_archive_holds_are_counted_before_it_is_read() {
        // The snapshot lists the open ticket; the owned count also has two settled ones that
        // only the archive holds, such as a planned ticket closed without agents.
        let tickets = [ticket("open", TicketState::Planned)];
        let table = TicketTable::of(&tickets, 3);
        assert!(table.in_progress.is_empty() && table.done.is_empty());
        assert_eq!(table.done_count, 2);
        assert!(!table.is_empty());
    }

    #[test]
    fn status_and_pr_read_as_in_the_tickets_inspector() {
        let mut verifying = ticket("v", TicketState::Verifying);
        assert_eq!(status(&verifying), "Verifying");
        let cycle = r#"{"cycle":1,"max_rounds":3,"outcome":"running","rounds":[{"round":1,"commit":"a","verifiers":[]},{"round":2,"commit":"b","verifiers":[]}]}"#;
        verifying.verification = Some(serde_json::from_str(cycle).unwrap());
        assert_eq!(status(&verifying), "Verifying · round 2");
        assert_eq!(
            status(&ticket("r", TicketState::ReadyForTesting)),
            "Ready for testing"
        );
        let mut accepted = ticket("a", TicketState::Accepted);
        assert_eq!(pr_label(&accepted), "Not published");
        accepted.pull_request = Some(pull_request(184, PrState::Merged));
        assert_eq!(pr_label(&accepted), "#184 merged");
        let mut draft = pull_request(12, PrState::Open);
        draft.draft = true;
        accepted.pull_request = Some(draft);
        assert_eq!(pr_label(&accepted), "#12 draft");
    }

    #[test]
    fn a_published_blocked_ticket_reads_in_review_in_the_in_progress_color() {
        let p = palette(false);
        let mut blocked = ticket("blocked", TicketState::Blocked);
        let cycle = r#"{"cycle":1,"max_rounds":3,"outcome":"blocked","rounds":[{"round":1,"commit":"a","verifiers":[]}]}"#;
        blocked.verification = Some(serde_json::from_str(cycle).unwrap());
        blocked.published_cycle = Some(1);
        assert_eq!(status(&blocked), "Blocked");
        assert_eq!(ticket_state_color(&blocked, p), p.red);
        blocked.pull_request = Some(pull_request(315, PrState::Open));
        assert_eq!(status(&blocked), "In review");
        assert_eq!(ticket_state_color(&blocked, p), p.focus);
        let tickets = [blocked, ticket("assigned", TicketState::Assigned)];
        assert_eq!(
            TicketTable::of(&tickets, 3).summary(),
            "1 in progress, 1 in review, 1 done"
        );
        assert_eq!(
            TicketTable::of(&tickets[..1], 2).summary(),
            "1 in review, 1 done"
        );
        // Conflicts with the base put the red Blocked back.
        let mut conflicting = tickets[0].clone();
        conflicting.pull_request.as_mut().unwrap().merge_state = MergeState::Dirty;
        assert_eq!(status(&conflicting), "Blocked");
        assert_eq!(ticket_state_color(&conflicting, p), p.red);
    }

    /// A window 600px wide showing one row.
    struct Row(Ticket);
    impl Render for Row {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let p = palette(false);
            div()
                .w(px(600.))
                .child(ticket_row(&self.0, None, p, p.focus))
        }
    }

    #[gpui::test]
    fn a_click_on_the_pr_label_opens_the_pull_request(cx: &mut TestAppContext) {
        let mut ticket = ticket("t", TicketState::Assigned);
        let mut pr = pull_request(242, PrState::Open);
        pr.url = "https://github.com/o/r/pull/242".into();
        ticket.pull_request = Some(pr);
        let (_, cx) = cx.add_window_view(|_, _| Row(ticket));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        // The PR column is the row's last 110px; its label starts at the column's left.
        cx.simulate_click(point(px(500.), px(8.)), Modifiers::default());
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://github.com/o/r/pull/242")
        );
    }
}
