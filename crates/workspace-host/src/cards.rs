//! An Inbox item's card: made again from stored facts for each snapshot and each answer, apart
//! from a note's, which is stored with it. A waiting publish's branch is watched off the host
//! thread, as its card says when the branch changed. Nothing here decides what an answer does.
use crate::*;
use workspace_core::{
    APPROVED, By, EndedStep, HowItEnded, MergeFacts, PublishFacts, RetargetFacts, ended_card,
    merge_approval, publish_approval, retarget_approval,
};

/// How often the branches of waiting publishes are looked at.
pub(crate) const BRANCHES_REFRESH_MS: i64 = 5_000;
/// The refusal of an approval that names another card than the one the item has now.
pub(crate) const CHANGED_SINCE_READ: &str = "This changed since you read it";

/// What the host knows about the branches of the publishes that wait for the human.
#[derive(Default)]
pub(crate) struct Branches {
    due_at: i64,
    running: bool,
    /// By request.
    seen: std::collections::HashMap<String, Seen>,
}
/// A worktree's head as last looked at, and whether the answer's check found other changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Seen {
    pub head: String,
    pub changed: bool,
}

/// One look at a waiting publish's branch, off the host thread.
pub(crate) struct BranchCheck {
    request: PublishRequest,
    worktree: PathBuf,
    seen: Option<Seen>,
    publication: checkout::Publication,
}
impl BranchCheck {
    /// Reads the head, and runs the answer's own check only when it moved.
    fn run(&self) -> Look {
        let Ok(head) = runtime::git_output(&self.worktree, &["rev-parse", "HEAD"]) else {
            return Look::Unread;
        };
        let head = head.trim().to_owned();
        let changed = match &self.seen {
            Some(seen) if seen.head == head => Some(seen.changed),
            None if head == self.request.commit => Some(false),
            _ => self.publication.branch_changed(&self.request),
        };
        changed.map_or(Look::NotCompared, |changed| {
            Look::Seen(Seen { head, changed })
        })
    }
}
/// What became of a look.
pub(crate) enum Look {
    Seen(Seen),
    /// The head could not be read, which leaves what was known.
    Unread,
    /// The head moved and its changes could not be compared: nothing is known of it, and the
    /// next look compares again.
    NotCompared,
}
/// What became of each request's look.
pub(crate) type Looks = Vec<(String, Look)>;
pub(crate) fn look(checks: &[BranchCheck]) -> Looks {
    (checks.iter())
        .map(|check| (check.request.id.clone(), check.run()))
        .collect()
}

impl Host {
    /// The looks to make now, at most once in each interval. None while no publish waits.
    pub(crate) fn branches_due(&mut self, at: i64) -> Result<Vec<BranchCheck>> {
        if at < self.branches.due_at || self.branches.running {
            return Ok(vec![]);
        }
        self.branches.due_at = at + BRANCHES_REFRESH_MS;
        let waits: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM attention WHERE operation_id LIKE ?1 AND json_extract(data,'$.answer') IS NULL)",
            [format!("{PUBLISH_PREFIX}%")],
            |r| r.get(0),
        )?;
        if !waits {
            self.branches.seen.clear();
            return Ok(vec![]);
        }
        let mut checks = vec![];
        for ticket in self.tickets()? {
            let Some(request) = ticket.publishing.filter(|r| r.waiting.is_some()) else {
                continue;
            };
            let waived = request.waived.as_ref().map(|w| w.reason.as_str());
            let publication = checkout::Publication::prepare(self, &ticket.id, waived);
            // A ticket whose repository is gone has nothing to look at.
            let Ok(publication) = publication else {
                continue;
            };
            checks.push(BranchCheck {
                worktree: ticket.worktree.into(),
                seen: self.branches.seen.get(&request.id).cloned(),
                publication,
                request,
            });
        }
        self.branches.running = !checks.is_empty();
        Ok(checks)
    }
    /// Records what the looks found. Returns whether a card changed.
    pub(crate) fn record_branches(&mut self, looks: Looks) -> bool {
        self.branches.running = false;
        // A look that stopped found nothing, which leaves what was known.
        if looks.is_empty() {
            return false;
        }
        let before = std::mem::take(&mut self.branches.seen);
        let changed = |seen: &std::collections::HashMap<String, Seen>, id: &String| {
            seen.get(id).is_some_and(|seen| seen.changed)
        };
        for (request, look) in &looks {
            let known = match look {
                Look::Seen(seen) => Some(seen),
                Look::Unread => before.get(request),
                Look::NotCompared => None,
            };
            if let Some(seen) = known {
                self.branches.seen.insert(request.clone(), seen.clone());
            }
        }
        (looks.iter()).any(|(id, _)| changed(&before, id) != changed(&self.branches.seen, id))
    }

    /// The items with their cards, as a snapshot sends them.
    pub(crate) fn with_cards(&self, mut items: Vec<Attention>) -> Result<Vec<Attention>> {
        if !items.iter().any(Attention::is_permission) {
            return Ok(items);
        }
        let tickets = self.tickets()?;
        for item in &mut items {
            if let Some(card) = self.card(item, &tickets) {
                item.card = Some(Box::new(card));
            }
        }
        Ok(items)
    }
    /// Refuses an approval that names another card than the item has now. Called in the turn
    /// that resolves the item, before anything does. A denial is never refused, and an answer
    /// that names no card is taken as before cards.
    pub(crate) fn ensure_card_read(
        &self,
        id: &str,
        answer: &str,
        revision: Option<&str>,
    ) -> Result<()> {
        let Some(revision) = revision.filter(|_| answer == APPROVED) else {
            return Ok(());
        };
        let item: Attention =
            self.db
                .query_row("SELECT data FROM attention WHERE id=?1", [id], |r| {
                    decode(r, 0)
                })?;
        if item.is_permission() && item.answer.is_none() {
            let card = self.card(&item, &self.tickets()?);
            ensure!(
                card.is_some_and(|card| card.revision == revision && card.can_approve()),
                CHANGED_SINCE_READ
            );
        }
        Ok(())
    }
    /// The card of an approval that waits, as the facts are now.
    fn card(&self, item: &Attention, tickets: &[Ticket]) -> Option<Card> {
        let id = item.id.as_str();
        let allowed = &self.settings().allowed_owners;
        let repository = |ticket: &Ticket| self.ticket_repository(ticket).ok();
        if item.is_publish() {
            let waits = |t: &&Ticket| {
                (t.publishing.as_ref()).is_some_and(|r| r.waiting.as_deref() == Some(id))
            };
            let ticket = tickets.iter().find(waits)?;
            let request = ticket.publishing.as_ref()?;
            let seen = self.branches.seen.get(&request.id);
            return publish_approval(&PublishFacts {
                ticket,
                request,
                repository: &repository(ticket)?,
                allowed,
                always_asks_now: self.always_asks_before_publishing(ticket).ok()?,
                by: self.writer(&request.caller),
                branch_changed: seen.is_some_and(|seen| seen.changed),
                down: &self.down_causes(ticket),
            });
        }
        if item.is_merge() {
            let waits = |t: &&Ticket| {
                (t.merging.as_ref()).is_some_and(
                    |r| matches!(&r.stage, MergeStage::WaitingForHuman { item } if item == id),
                )
            };
            let ticket = tickets.iter().find(waits)?;
            let children = merge::stacked_children(tickets, ticket);
            let children: Vec<u64> = children.iter().map(|child| child.number).collect();
            return merge_approval(&MergeFacts {
                ticket,
                request: ticket.merging.as_ref()?,
                repository: &repository(ticket)?,
                children: &children,
                down: &self.down_causes(ticket),
            });
        }
        if item.is_retarget() {
            let waits = |t: &&Ticket| {
                (t.retargeting.as_ref()).is_some_and(|r| r.waiting.as_deref() == Some(id))
            };
            let ticket = tickets.iter().find(waits)?;
            return retarget_approval(&RetargetFacts {
                ticket,
                request: ticket.retargeting.as_ref()?,
                repository: &repository(ticket)?,
                allowed,
                always_asks_now: self.always_asks_before_publishing(ticket).ok()?,
            });
        }
        None
    }
    /// Who wrote a publish's title and description: its caller.
    fn writer(&self, caller: &str) -> By {
        match self.session(caller).map(|session| session.role) {
            Ok(Role::ProjectOrchestrator) => By::Coordinator,
            Ok(Role::Implementer) => By::Implementer,
            _ => By::Agent,
        }
    }

    /// Whether the human approved the item.
    pub(crate) fn is_approved(&self, item: &str) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT json_extract(data,'$.answer') FROM attention WHERE id=?1",
                [item],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten()
            .is_some_and(|answer| answer == APPROVED))
    }
    fn is_taken_by_a_question(&self, session: &str, operation: &str) -> bool {
        self.db
            .query_row(
                "SELECT data FROM attention WHERE session_id=?1 AND operation_id=?2",
                [session, operation],
                |r| decode::<Attention>(r, 0),
            )
            .is_ok_and(|item| item.card.is_none())
    }
    /// Tells the human that what they approved did not happen. A note that cannot be raised
    /// stops nothing: the request still ends and its agent is still told.
    pub(crate) fn tell_human_it_ended(&mut self, ticket: &Ticket, ended: &Ended) {
        let Some(card) = ended_card(ended.step, ended.how, ticket, ended.repository, ended.cause)
        else {
            return;
        };
        let prompt = format!("{}\n{}", card.ask, card.why.clone().unwrap_or_default());
        let mut operation = format!("{APPROVAL_ENDED}{}", ended.request);
        // An agent's question from v0.27.0 must not stand in the note's place.
        if self.is_taken_by_a_question(&ticket.coordinator_id, &operation) {
            operation = format!("{operation}:{}", new_id());
        }
        let raised = self.raise_with_card(
            &ticket.coordinator_id,
            "local",
            &operation,
            &prompt,
            &[],
            None,
            Some(Box::new(card)),
        );
        if let Err(error) = raised {
            eprintln!("Workspace approval note {operation}: {error:#}");
        }
    }
}

/// An approved request that ended without doing what was approved.
pub(crate) struct Ended<'a> {
    pub request: &'a str,
    pub repository: &'a str,
    pub step: EndedStep,
    pub how: HowItEnded,
    /// As Git, GitHub or the host said it.
    pub cause: &'a str,
}
/// How a request ended and its cause, for the human when they had approved it: `None` when it
/// did what was asked or was denied.
pub(crate) type How = Option<(HowItEnded, String)>;
/// The cause of a request the host's own stop cut short.
pub(crate) const HOST_STOPPED: &str = "Wiffletree stopped while it ran.";

#[cfg(test)]
mod tests;
