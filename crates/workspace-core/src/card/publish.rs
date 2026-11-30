//! A publish step's card.
use super::signoff::{SignOff, why_you};
use super::*;
use crate::{
    DownCauses, NOT_SIGNED_OFF_NOTE, PrState, PublishRequest, PublishStep, PullRequest, publish_ask,
};

/// What a publish card is made of: stored facts, and the rules as they stand now.
pub struct PublishFacts<'a> {
    pub ticket: &'a Ticket,
    pub request: &'a PublishRequest,
    pub repository: &'a Repository,
    pub allowed: &'a [String],
    /// The ticket's Publishing Behavior says "always ask first" now. It is only drawn: the
    /// request's own decides what an answer covers.
    pub always_asks_now: bool,
    /// Who wrote the title and description: the caller's role.
    pub by: By,
    /// The answer's own check found other changes at the worktree's head.
    pub branch_changed: bool,
    /// Why each verifier that never reported did not, as its session and runtime say now.
    pub down: &'a DownCauses,
}

/// The card for the step that waits. `None` for a request whose reason was not stored when it
/// was raised.
pub fn publish_approval(facts: &PublishFacts) -> Option<Card> {
    let step = Step::of(facts)?;
    let request = facts.request;
    let mut card = Card::new(CardKind::Publish, step.ask());
    card.why = step.why();
    step.body(&mut card);
    card.choices.push(step.deny());
    if !step.newer_review && !facts.branch_changed {
        card.choices.push(step.approve());
    }
    card.read = step.read();
    step.details(&mut card);
    let texts = [&request.title, &request.body];
    card.finish(&texts.map(|text| text.as_deref().unwrap_or_default()))
}

struct Step<'a> {
    facts: &'a PublishFacts<'a>,
    request: &'a PublishRequest,
    ask: PublishAsk,
    repository: String,
    base: String,
    open: Option<&'a PullRequest>,
    ended: Option<&'a PullRequest>,
    /// The ticket's latest cycle is not the one the request was decided on.
    newer_review: bool,
    sign_off: SignOff,
}
impl<'a> Step<'a> {
    fn of(facts: &'a PublishFacts<'a>) -> Option<Self> {
        let (ticket, request) = (facts.ticket, facts.request);
        Some(Self {
            facts,
            request,
            ask: request.ask.filter(|ask| *ask != PublishAsk::Unknown)?,
            repository: shown(&request.repository),
            base: shown(&request.base),
            open: ticket.open_pull_request(),
            ended: ticket.ended_pull_request(),
            newer_review: ticket.verification.as_ref().map(|v| v.cycle) != Some(request.cycle),
            sign_off: SignOff::of(ticket, facts.down),
        })
    }
    /// One answer covers the push and what follows it.
    fn covers_all(&self) -> bool {
        self.ask == PublishAsk::BlockedReview
    }
    /// The answer itself edits the pull request.
    fn edits(&self) -> bool {
        self.request.edits.is_some() && self.does(PublishStep::EditPullRequest)
    }
    fn opens(&self) -> bool {
        self.request.opens_pull_request() && self.does(PublishStep::OpenPullRequest)
    }
    fn does(&self, step: PublishStep) -> bool {
        self.request.step == step || (self.request.step == PublishStep::Push && self.covers_all())
    }
    fn changes_words(&self) -> bool {
        self.request.title.is_some() || self.request.body.is_some()
    }
    /// The pull request an update is of, while a push or an edit is one.
    fn updated(&self) -> Option<u64> {
        match self.request.step {
            PublishStep::Push => (self.request.edits)
                .or_else(|| self.open.map(|pr| pr.number).filter(|_| !self.opens())),
            PublishStep::OpenPullRequest => None,
            PublishStep::EditPullRequest => self.request.edits,
        }
    }
    fn edited(&self) -> u64 {
        self.request.edits.unwrap_or_default()
    }
    /// The base an edit moves its pull request from, where it is known.
    fn from(&self) -> Option<String> {
        (self.facts.ticket.pull_request.as_ref())
            .filter(|pr| Some(pr.number) == self.request.edits)
            .map(|pr| shown(&pr.base))
    }

    /// What the request's own review lacks, where no waiver covers it.
    fn missing(&self) -> Option<&str> {
        let unwaived = !self.newer_review && self.request.waived.is_none();
        self.sign_off.missing.as_deref().filter(|_| unwaived)
    }
    fn ask(&self) -> String {
        match (self.missing(), self.covers_all()) {
            (Some(missing), _) => unlisted::ask_without(&self.step_ask(), missing),
            (None, true) => format!(
                "{} although the review ended blocked?",
                self.step_ask().trim_end_matches('?')
            ),
            (None, false) => self.step_ask(),
        }
    }
    fn step_ask(&self) -> String {
        let (repository, base) = (&self.repository, &self.base);
        if self.covers_all() {
            return match self.updated() {
                Some(number) => format!("Update #{number} in {repository}?"),
                None => format!("Publish to {repository}?"),
            };
        }
        match self.request.step {
            PublishStep::Push => match self.open {
                Some(pr) => format!("Push to #{} in {repository}?", pr.number),
                None => format!("Push this ticket’s branch to {repository}?"),
            },
            PublishStep::OpenPullRequest => match self.ended {
                Some(_) => format!("Open another pull request in {repository}, into {base}?"),
                None => format!("Open a pull request in {repository}, into {base}?"),
            },
            PublishStep::EditPullRequest => {
                let number = self.edited();
                match (self.changes_words(), self.from()) {
                    (true, _) => format!(
                        "Change the {} of #{number} in {repository}?",
                        self.request.edited_fields()
                    ),
                    (false, Some(from)) => {
                        format!("Move #{number} from {from} to {base} in {repository}?")
                    }
                    (false, None) => unlisted::change_the_base(number, repository),
                }
            }
        }
    }
    fn why(&self) -> Option<String> {
        let reason = match self.ask {
            PublishAsk::NotAllowed => not_allowed(self.facts.repository, self.facts.allowed),
            PublishAsk::AlwaysAsk => (self.facts.always_asks_now).then(|| ALWAYS_ASK_FIRST.into()),
            PublishAsk::BlockedReview => (self.request.waived.is_none())
                .then(|| "The review ended blocked and nothing waives it.".into()),
            PublishAsk::EndedPullRequest => self.earlier(),
            PublishAsk::Unknown => None,
        };
        let separate = (self.request.step == PublishStep::OpenPullRequest
            && self.request.approvals >= 1)
            .then(|| "You approved the push; opening is a separate step.".into());
        let another = (self.ask == PublishAsk::EndedPullRequest)
            .then(|| "Wiffletree asks before it opens another for the same ticket.".into());
        // Only where that is why it asks, and what the coordinator would have to waive.
        let not_signed_off =
            self.covers_all() && self.missing().is_some() && self.sign_off.lacks_verifier();
        let not_signed_off = not_signed_off.then(|| NOT_SIGNED_OFF_NOTE.into());
        let why: Vec<String> = [reason, not_signed_off, separate, another]
            .into_iter()
            .flatten()
            .collect();
        (!why.is_empty()).then(|| why.join(" "))
    }
    /// What became of the ticket's earlier pull request.
    fn earlier(&self) -> Option<String> {
        self.ended.map(|pr| match pr.state {
            PrState::Merged if pr.base != self.request.base => format!(
                "This ticket’s pull request #{} was merged into {}, not {}.",
                pr.number,
                shown(&pr.base),
                self.base
            ),
            PrState::Merged => format!(
                "This ticket’s pull request #{} was already merged into {}.",
                pr.number, self.base
            ),
            _ => format!(
                "This ticket’s pull request #{} was closed without merging.",
                pr.number
            ),
        })
    }

    /// The title is quoted where the answer posts it and it is not the ticket's own.
    fn quotes_title(&self) -> bool {
        (self.request.title.as_ref()).is_some_and(|title| *title != self.facts.ticket.title)
            && match self.request.step {
                PublishStep::Push => self.edits(),
                _ => true,
            }
    }
    fn body(&self, card: &mut Card) {
        let (ticket, request) = (self.facts.ticket, self.request);
        ticket_title(card, ticket);
        if self.quotes_title() {
            let label = match self.edits() {
                true => "New title",
                false => "Pull request title",
            };
            card.body.push(CardEntry::Words {
                by: self.facts.by,
                label: label.into(),
                text: None,
                from: Some(FROM_TITLE.into()),
                cut: false,
            });
        }
        let newer = self.newer_review.then(|| "A newer review started.".into());
        card.fact(Tone::Caution, &[newer]);
        let changed =
            (self.facts.branch_changed).then(|| "The branch changed since this was asked.".into());
        card.fact(Tone::Caution, &[changed]);
        if !self.newer_review {
            self.review(card);
        }
        if self.ask != PublishAsk::EndedPullRequest {
            card.fact(Tone::Caution, &[self.earlier()]);
        }
        card.fact(Tone::Caution, &self.moves());
        if !self.newer_review {
            self.rules_now(card);
        }
        let first = request.step == PublishStep::Push
            && ticket.pushed.is_none()
            && ticket.pull_request.is_none();
        let first = first.then(|| "First push by Wiffletree for this ticket.".into());
        card.fact(Tone::Caution, &[first]);
        card.fact(Tone::Unknown, &[self.unknown()]);
        visibility(card, self.facts.repository, &request.repository);
        if !self.newer_review {
            card.fact(Tone::Good, &self.passed());
        }
    }
    /// The commits no review checked, whether or not a waiver still covers them.
    fn unreviewed_commits(&self) -> &[String] {
        match &self.request.waived {
            Some(waived) if self.request.unreviewed.is_empty() => &waived.commits,
            _ => &self.request.unreviewed,
        }
    }
    fn review(&self, card: &mut Card) {
        let ticket = self.facts.ticket;
        let commits = self.unreviewed_commits();
        let blocked = self.request.outcome == VerificationOutcome::Blocked;
        if !blocked && !commits.is_empty() {
            let except = format!(
                "Review passed, except {} no review checked.",
                counted(commits.len(), "commit", "commits")
            );
            card.fact(Tone::Caution, &[Some(except)]);
        }
        if blocked || !ticket.open_findings().is_empty() {
            let ended = blocked && !self.covers_all();
            let mut sentences = vec![ended.then(|| "The review ended blocked.".to_owned())];
            sentences.push(Some(open_problems(ticket)));
            sentences.push(unreviewed(commits).filter(|_| blocked));
            card.fact(Tone::Danger, &sentences);
            self.sign_off.body(card);
            if let Some(reason) = self.request.reason.as_ref().filter(|_| blocked) {
                why_you(card, reason.by, &reason.text);
            }
            findings(card, ticket);
        }
        if let Some(waived) = &self.request.waived {
            card.words(By::Agent, "Waiver", &waived.reason);
        }
    }
    fn passed(&self) -> Vec<Option<String>> {
        if self.request.outcome != VerificationOutcome::Passed
            || !self.unreviewed_commits().is_empty()
        {
            return vec![];
        }
        match self.request.same_as_ended {
            Some(number) => vec![
                Some("Review passed.".into()),
                Some(format!("It’s the same change #{number} merged.")),
            ],
            None => vec![Some("Review passed for this change.".into())],
        }
    }
    /// The move of the base, where this answer makes it.
    fn moves(&self) -> Vec<Option<String>> {
        if !self.request.retargets || !self.edits() {
            return vec![];
        }
        let number = self.edited();
        let names_both = !self.covers_all() && !self.changes_words();
        let moves = self.from().filter(|_| !names_both);
        vec![
            moves.map(|from| format!("It moves #{number} from {from} to {}.", self.base)),
            protects(self.facts.repository, &self.request.base, number),
        ]
    }
    /// What the rules would say now, beside the reason the item was raised with.
    fn rules_now(&self, card: &mut Card) {
        let PublishFacts {
            ticket,
            repository,
            allowed,
            ..
        } = self.facts;
        let now = PublishRequest {
            always_ask: self.facts.always_asks_now,
            ..self.request.clone()
        };
        match publish_ask(ticket, &now, repository, allowed) {
            None => card.fact(Tone::Info, &[Some("This wouldn’t ask now.".into())]),
            Some(ask) if ask != self.ask => {
                card.fact(Tone::Caution, &[since(ask, repository, allowed)])
            }
            Some(_) => {}
        }
    }
    fn unknown(&self) -> Option<String> {
        let pr = self
            .ended
            .filter(|_| self.ask == PublishAsk::EndedPullRequest)?;
        let (number, base) = (pr.number, &self.base);
        Some(match pr.state {
            PrState::Merged if pr.base != self.request.base => format!(
                "Not known: why #{number} went there, or whether {base} already has this change."
            ),
            PrState::Merged => format!("Not known: whether {base} already has this change."),
            _ => format!("Not known: who closed #{number}, or why."),
        })
    }

    fn deny(&self) -> CardChoice {
        let label = match (self.request.step, self.covers_all()) {
            (_, true) if self.updated().is_some() => "Don’t update",
            (_, true) => "Don’t publish",
            (PublishStep::Push, _) => "Don’t push",
            (PublishStep::OpenPullRequest, _) => "Don’t open",
            (PublishStep::EditPullRequest, _) if self.changes_words() => "Don’t change",
            (PublishStep::EditPullRequest, _) => "Don’t move",
        };
        let number = self.edited();
        match self.request.step {
            PublishStep::Push => match self.open.map(|pr| pr.number) {
                Some(open) => {
                    let stays = format!("#{open} stays as it is.");
                    deny(label, &["sends nothing.", &stays, ASKED_AGAIN])
                }
                None => deny(label, &["sends nothing.", ASKED_AGAIN]),
            },
            PublishStep::OpenPullRequest => deny(
                label,
                &["opens nothing.", "The branch stays on GitHub.", ASKED_AGAIN],
            ),
            PublishStep::EditPullRequest => {
                let leaves = match (self.changes_words(), self.request.retargets, self.from()) {
                    (true, true, _) => format!("leaves #{number}’s words and base alone."),
                    (true, false, _) => format!("leaves #{number}’s words alone."),
                    (false, _, Some(from)) => format!("leaves #{number} on {from}."),
                    (false, _, None) => format!("#{number} stays as it is."),
                };
                let has = "The branch on GitHub already has this commit.";
                deny(label, &[&leaves, has, ASKED_AGAIN])
            }
        }
    }
    /// Such as "12 commits, 9 files since its base".
    fn size(&self) -> Option<String> {
        self.request.counts.map(|size| {
            format!(
                "{}, {} since {}",
                counted(size.commits, "commit", "commits"),
                counted(size.files, "file", "files"),
                match size.since_push {
                    true => "the last push",
                    false => "its base",
                }
            )
        })
    }
    fn opens_into(&self) -> Option<String> {
        (self.request.retargets)
            .then(|| format!("#{} opens into {} from then on.", self.edited(), self.base))
    }
    fn approve(&self) -> CardChoice {
        let mut does = match self.request.step {
            PublishStep::Push => self.pushes(),
            PublishStep::OpenPullRequest if self.covers_all() => {
                vec![unlisted::opens_a_pull_request(&self.base)]
            }
            PublishStep::OpenPullRequest => vec![match self.ask {
                PublishAsk::EndedPullRequest => "opens one from the branch on GitHub.".into(),
                _ => "posts the title and description.".into(),
            }],
            PublishStep::EditPullRequest => match self.changes_words() {
                true => [Some(self.replaces()), self.opens_into()]
                    .into_iter()
                    .flatten()
                    .collect(),
                false => vec![format!(
                    "opens #{} into {} from then on.",
                    self.edited(),
                    self.base
                )],
            },
        };
        does.push(NOTHING_MERGED.into());
        let label = match (self.request.step, self.covers_all()) {
            (_, true) if self.updated().is_some() => "Update anyway",
            (_, true) => "Publish anyway",
            (PublishStep::Push, _) => "Push once",
            (PublishStep::OpenPullRequest, _) => "Open pull request",
            (PublishStep::EditPullRequest, _) if self.changes_words() => "Update",
            (PublishStep::EditPullRequest, _) => "Move",
        };
        approve(label, &does)
    }
    fn replaces(&self) -> String {
        let fields = match (&self.request.title, &self.request.body) {
            (Some(_), Some(_)) => "title and description",
            (Some(_), None) => "title",
            (None, _) => "description",
        };
        format!("replaces the {fields} on GitHub.")
    }
    /// What approving a push does. Its numbers are left out where they are not stored.
    fn pushes(&self) -> Vec<String> {
        let size = self.size();
        let to_commit = |what: String| match &size {
            Some(size) => format!("{what}: {size}."),
            None => format!("{what}."),
        };
        let updates = |number: u64| to_commit(format!("updates #{number} to this commit"));
        let puts = || to_commit("puts the branch on GitHub at this commit".into());
        if self.covers_all() && self.edits() {
            let (number, fields) = (self.edited(), self.request.edited_fields());
            let edits = match &size {
                Some(size) => format!(
                    "updates #{number} to this commit: {size}, and changes its {fields}, without asking again."
                ),
                None => unlisted::updates_and_changes(number, fields),
            };
            return [Some(edits), self.opens_into()]
                .into_iter()
                .flatten()
                .collect();
        }
        if self.covers_all() && self.opens() {
            return vec![match &size {
                Some(size) => format!(
                    "pushes {size} and opens a pull request into {}, without asking again.",
                    self.base
                ),
                None => unlisted::pushes_and_opens(&self.base),
            }];
        }
        let each_step = matches!(self.ask, PublishAsk::NotAllowed | PublishAsk::AlwaysAsk);
        let again = match self.request.after_push() {
            Some(PublishStep::OpenPullRequest) if each_step || self.ended.is_some() => {
                Some("You’re asked again before a pull request opens.".into())
            }
            Some(PublishStep::EditPullRequest) if each_step => {
                Some(unlisted::asked_again_before_an_edit(self.request))
            }
            _ => None,
        };
        let pushes = self.open.map_or_else(puts, |pr| updates(pr.number));
        [Some(pushes), again].into_iter().flatten().collect()
    }

    fn read(&self) -> Option<CardRead> {
        let (title, body) = (self.request.title.is_some(), self.request.body.is_some());
        let edit = self.request.edits.is_some();
        let to_come = self.request.step == PublishStep::Push && !self.covers_all();
        // A title the card quotes in full is not opened again.
        let title_left = title && !self.quotes_title();
        let label = match (edit, body) {
            _ if !title_left && !body => return None,
            (true, _) => unlisted::new_words(title_left, body, to_come),
            (false, _) if to_come => "Title and description to come".into(),
            (false, true) if !title_left => "Description".into(),
            (false, _) => "Title and description".into(),
        };
        Some(CardRead {
            by: self.facts.by,
            label,
            from: FROM_PUBLISHING.into(),
        })
    }
    fn details(&self, card: &mut Card) {
        let request = self.request;
        if let Some(size) = request.counts {
            card.detail(
                "Size",
                format!(
                    "{}, {}, +{} −{}",
                    counted(size.commits, "commit", "commits"),
                    counted(size.files, "file", "files"),
                    size.insertions,
                    size.deletions
                ),
            );
        }
        if !self.newer_review {
            let unreviewed = self.unreviewed_commits();
            review_details(card, self.facts.ticket, &request.commit, unreviewed);
        }
        let branches = (request.branch.as_str(), request.base.as_str());
        commit_details(card, branches, &request.repository, &request.commit);
        unreviewed_details(card, self.unreviewed_commits());
    }
}
