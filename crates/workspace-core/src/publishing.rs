//! When a step of a ticket's publish request waits for the human, and what the Inbox item then
//! shows. The host decides with this and writes the item's text from it; the desktop draws the
//! same card, so the two cannot disagree.
use crate::{
    DownCauses, EntryStatus, NotSignedOff, PrState, PublishRequest, PublishStep, Repository,
    Serialize, Severity, Ticket, VerificationOutcome, is_allowed, job::and_list, origin_branch,
    owner_entry, short_sha,
};
use serde::Deserialize;

/// Why a step of a publish request waits for the human.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishAsk {
    /// The repository does not publish without asking, so each step asks.
    NotAllowed,
    /// The review ended blocked in an allowed owner's repository and the coordinator did not
    /// waive it: one approval covers the commit's push and pull request.
    BlockedReview,
    /// The ticket's earlier pull request was closed or merged, so opening another asks.
    EndedPullRequest,
    /// The ticket's Publishing Behavior is "always ask first", so each step asks even in an
    /// allowed owner's repository.
    AlwaysAsk,
    /// A reason a newer release stored. Read strictly: it has no card, its answer covers one
    /// step, and the next step asks again.
    #[default]
    Unknown,
}

/// Whether the request's next step must wait for the human, and why. `None` runs it without
/// asking: the repository publishes without asking, the Publishing Behavior does not always
/// ask, and the review passed, the coordinator waived it, or the human already approved this
/// commit's steps.
pub fn publish_ask(
    ticket: &Ticket,
    request: &PublishRequest,
    repository: &Repository,
    allowed: &[String],
) -> Option<PublishAsk> {
    let passed = ticket
        .verification
        .as_ref()
        .is_some_and(|v| v.outcome == VerificationOutcome::Passed);
    if !is_allowed(repository, allowed) {
        Some(PublishAsk::NotAllowed)
    } else if request.always_ask {
        Some(PublishAsk::AlwaysAsk)
    } else if request.blocked_review_approved {
        None
    } else if !passed && request.waived.is_none() {
        Some(PublishAsk::BlockedReview)
    } else if request.step == PublishStep::OpenPullRequest && ticket.ended_pull_request().is_some()
    {
        Some(PublishAsk::EndedPullRequest)
    } else {
        None
    }
}

/// Why every step of an allowed owner's publish asks under the Publishing Behavior.
pub const ALWAYS_ASK_REASON: &str = "its Publishing Behavior is “Always ask first”";

/// Why a repository does not publish without asking, such as "celadon-theme is not an allowed
/// owner".
pub fn not_allowed_reason(repository: &Repository) -> String {
    match owner_entry(repository) {
        None => "GitHub has not answered for this repository".into(),
        Some(_) if origin_branch(&repository.base).is_none() => {
            format!("its base {} is not on origin", repository.base)
        }
        Some(entry) if entry.contains('/') => format!("{entry} is a fork that is not allowed"),
        Some(entry) => format!("{entry} is not an allowed owner"),
    }
}

/// A publish or merge approval as the human sees it, built from the stored request, the ticket's
/// review and ledger, and the repository's facts. The agents' only words in it are the pull
/// request's title and description, a waiver's reason, what a held-back verifier needs, and the
/// caller's reason for asking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalCard {
    pub title: String,
    /// Each row's label and value, in order.
    pub rows: Vec<(&'static str, CardValue)>,
    /// After a blocked review: each open finding's heading and its summary.
    pub findings: Vec<(String, String)>,
    /// What one approval after a blocked review would send.
    pub would_send: Option<String>,
    /// The pull request's description, in full.
    pub description: Option<String>,
    pub note: String,
    /// The approve button's label.
    pub approve: &'static str,
}
impl ApprovalCard {
    /// The card as the Inbox item's text. The description is left to the card, which shows it in
    /// full.
    pub fn text(&self) -> String {
        let mut lines = vec![self.title.clone()];
        lines.extend(
            self.rows
                .iter()
                .map(|(label, value)| format!("{label}: {}", value.text())),
        );
        if !self.findings.is_empty() {
            lines.push("Open findings:".into());
        }
        lines.extend(
            self.findings
                .iter()
                .map(|(heading, summary)| format!("{heading} · {summary}")),
        );
        lines.extend(
            self.would_send
                .iter()
                .map(|sent| format!("Would send: {sent}")),
        );
        lines.join("\n")
    }
}

/// One approval card row's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardValue {
    Text(String),
    /// An agent's own words, with whose they are, such as "Codex, in its own words".
    Said {
        who: String,
        words: String,
    },
    /// Something that should have happened and did not, drawn as an error.
    Error(String),
}
impl CardValue {
    /// The value as the Inbox item's text, such as "Codex, in its own words: “Wants the CI
    /// plan”".
    pub fn text(&self) -> String {
        match self {
            Self::Text(text) | Self::Error(text) => text.clone(),
            Self::Said { who, words } => format!("{who}: “{words}”"),
        }
    }
}
impl From<String> for CardValue {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}
impl From<&str> for CardValue {
    fn from(text: &str) -> Self {
        Self::Text(text.into())
    }
}

/// The note's first sentence when a verifier did not sign off.
pub const NOT_SIGNED_OFF_NOTE: &str =
    "Wiffletree asks because a verifier didn't sign off, so the coordinator can't waive it.";

/// What a blocked review lacks, for the card's title, such as "without sign-off from Codex",
/// "with 2 blocking findings open" or both joined; `None` when it lacks neither.
pub(crate) fn missing(not_signed_off: &[NotSignedOff], ticket: &Ticket) -> Option<String> {
    let focuses: Vec<String> = not_signed_off.iter().map(|v| v.focus().into()).collect();
    let blocking = (ticket.open_findings().iter())
        .filter(|entry| entry.finding.severity == Severity::Blocking)
        .count();
    let mut parts = vec![];
    if !focuses.is_empty() {
        parts.push(format!("without sign-off from {}", and_list(&focuses)));
    }
    match blocking {
        0 => {}
        1 => parts.push("with 1 blocking finding open".into()),
        n => parts.push(format!("with {n} blocking findings open")),
    }
    (!parts.is_empty()).then(|| parts.join(" and "))
}

/// A row for each verifier that held back, with its words, and for each that didn't run, with
/// its cause.
pub(crate) fn not_signed_off_rows(
    not_signed_off: &[NotSignedOff],
) -> Vec<(&'static str, CardValue)> {
    not_signed_off
        .iter()
        .map(|verifier| match verifier {
            NotSignedOff::HeldBack { focus, blocked_on } => (
                "Held back",
                CardValue::Said {
                    who: format!("{focus}, in its own words"),
                    words: blocked_on.clone(),
                },
            ),
            NotSignedOff::DidNotRun { focus, cause } => (
                "Didn't run",
                CardValue::Error(match cause {
                    Some(cause) => format!("{focus} never reported · {cause}"),
                    None => format!("{focus} never reported"),
                }),
            ),
        })
        .collect()
}

/// Such as "PR #45 was closed without merging".
pub fn ended_pull_request_notice(ticket: &Ticket) -> Option<String> {
    ticket.ended_pull_request().map(|pr| match pr.state {
        PrState::Merged => format!("PR #{} was merged", pr.number),
        _ => format!("PR #{} was closed without merging", pr.number),
    })
}

/// The card for the step that waits on its Inbox item, as the rules stand now. An owner allowed
/// since the item was raised no longer asks; the step still waits for this answer.
pub fn waiting_card(
    ticket: &Ticket,
    request: &PublishRequest,
    repository: &Repository,
    allowed: &[String],
    down: &DownCauses,
) -> ApprovalCard {
    let ask =
        publish_ask(ticket, request, repository, allowed).unwrap_or(PublishAsk::EndedPullRequest);
    publish_card(ticket, request, repository, ask, down)
}

/// What an edit of the open pull request changes, such as "title to “Fix” and its base to
/// main".
fn edits(request: &PublishRequest) -> String {
    let mut parts: Vec<String> = vec![];
    let its = |parts: &Vec<String>| if parts.is_empty() { "" } else { "its " };
    if let Some(title) = &request.title {
        parts.push(format!("title to “{title}”"));
    }
    if request.body.is_some() {
        parts.push(format!("{}description", its(&parts)));
    }
    if request.retargets {
        parts.push(format!("{}base to {}", its(&parts), request.base));
    }
    match parts.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// The card for the request's next step, which waits for `ask`. `down` holds why each verifier
/// that never reported did not, as the host knows it.
pub fn publish_card(
    ticket: &Ticket,
    request: &PublishRequest,
    repository: &Repository,
    ask: PublishAsk,
    down: &DownCauses,
) -> ApprovalCard {
    let commit = short_sha(&request.commit);
    let facts = repository.github.as_ref().and_then(|g| g.facts.as_ref());
    let visibility = match facts {
        Some(facts) if facts.public => "public",
        Some(_) => "private",
        None => "visibility unknown",
    };
    let rule = match (ask, owner_entry(repository)) {
        (PublishAsk::NotAllowed, _) | (_, None) => not_allowed_reason(repository),
        (PublishAsk::AlwaysAsk, Some(owner)) => {
            format!("{owner} is allowed, but {ALWAYS_ASK_REASON}")
        }
        (_, Some(fork)) if fork.contains('/') => format!("{fork} is an allowed fork"),
        (_, Some(owner)) => format!("{owner} is an allowed owner"),
    };
    let open_pr = ticket.open_pull_request();
    let covers_commit = ask == PublishAsk::BlockedReview;
    let mut rows: Vec<(&'static str, CardValue)> = vec![(
        "Repository",
        format!("{} · {visibility} · {rule}", request.repository).into(),
    )];
    match (request.step, open_pr) {
        (PublishStep::Push | PublishStep::EditPullRequest, Some(pr)) => {
            rows.push((
                "Updates",
                format!("PR #{} · {}", pr.number, request.branch).into(),
            ));
            if request.retargets {
                rows.push((
                    "Moves base",
                    format!("{} → {}", pr.base, request.base).into(),
                ));
            }
        }
        (PublishStep::EditPullRequest, None) => {
            rows.push(("Branch", request.branch.clone().into()))
        }
        (PublishStep::Push, None) if ticket.pushed.is_none() && ticket.pull_request.is_none() => {
            rows.push((
                "Branch",
                format!("{} · not on GitHub yet", request.branch).into(),
            ));
        }
        (PublishStep::Push, None) => rows.push(("Branch", request.branch.clone().into())),
        (PublishStep::OpenPullRequest, _) => rows.push((
            "Branches",
            format!("{} → {}", request.branch, request.base).into(),
        )),
    }
    rows.push(("Commit", format!("{commit} · {}", request.size).into()));
    let shows_words = request.step != PublishStep::Push;
    if let Some(title) = request.title.clone().filter(|_| shows_words) {
        rows.push(("Title", title.into()));
    }
    let mut findings = vec![];
    let mut not_signed_off = vec![];
    if let Some(verification) = &ticket.verification {
        rows.push(("Review", verification.review_line(&request.commit).into()));
        if !verification.is_full_review()
            && let Some(full_review) = ticket.last_full_review()
        {
            rows.push(("Last full review", full_review.passed_line().into()));
        }
        if verification.outcome == VerificationOutcome::Blocked {
            not_signed_off = verification.not_signed_off(down);
            rows.extend(not_signed_off_rows(&not_signed_off));
            if let Some(reason) = &request.reason {
                rows.push((
                    "Why you",
                    CardValue::Said {
                        who: format!("The {}, in its own words", reason.by.label().to_lowercase()),
                        words: reason.text.clone(),
                    },
                ));
            }
            findings = ticket
                .open_findings()
                .into_iter()
                .map(|entry| {
                    let untriaged = match entry.status {
                        EntryStatus::Untriaged => " Not triaged yet.",
                        _ => "",
                    };
                    (
                        entry.heading(),
                        format!("{}{untriaged}", entry.finding.summary),
                    )
                })
                .collect();
            if findings.is_empty() {
                rows.push(("Open findings", "None".into()));
            }
        }
    }
    if let Some(waived) = &request.waived {
        let commits: Vec<&str> = waived.commits.iter().map(|c| short_sha(c)).collect();
        if !commits.is_empty() {
            rows.push(("Unreviewed commits", commits.join(", ").into()));
        }
        rows.push(("Waiver", waived.reason.clone().into()));
    }
    if let Some(notice) = ended_pull_request_notice(ticket) {
        rows.push(("Earlier pull request", notice.into()));
    }
    let pushes = format!("Push {} at {commit}", request.branch);
    let (title, note, approve) = match (ask, request.step) {
        (PublishAsk::BlockedReview, _) => (
            match missing(&not_signed_off, ticket) {
                Some(missing) => format!("Publish {missing}?"),
                None => "Publish this ticket although its review ended blocked?".to_owned(),
            },
            match not_signed_off.is_empty() {
                true => "Wiffletree asks because the review did not pass, even though the owner is allowed. Approving covers this commit only.".to_owned(),
                false => format!("{NOT_SIGNED_OFF_NOTE} Approving covers this commit only."),
            },
            "Publish anyway",
        ),
        (_, PublishStep::Push) => (
            match (open_pr, request.size.split_once(' ')) {
                (Some(_), Some(("1", _))) => format!("Push 1 new commit to {}?", request.repository),
                (Some(_), Some((count, _))) => {
                    format!("Push {count} new commits to {}?", request.repository)
                }
                _ => format!("Push this branch to {}?", request.repository),
            },
            format!(
                "Wiffletree runs the push itself, for exactly this commit. If the branch has moved by the time you answer, nothing is pushed.{}",
                match (
                    request.after_push(),
                    // A step that asked for either asks again, whatever the rules are by now.
                    matches!(
                        request.ask.unwrap_or(ask),
                        PublishAsk::NotAllowed | PublishAsk::AlwaysAsk | PublishAsk::Unknown
                    ) || ticket.ended_pull_request().is_some(),
                ) {
                    (None, _) => "",
                    (Some(PublishStep::EditPullRequest), true) => {
                        " Editing the pull request is a separate approval."
                    }
                    (Some(PublishStep::EditPullRequest), false) => {
                        " Wiffletree then edits the pull request without asking again."
                    }
                    (Some(_), true) => " Opening the pull request is a separate approval.",
                    (Some(_), false) => " Wiffletree then opens the pull request without asking again.",
                }
            ),
            "Push once",
        ),
        (_, PublishStep::OpenPullRequest) => (
            format!("Open this pull request in {}?", request.repository),
            "The title and description are the agent’s words, shown in full. Anyone who can see the repository will see them.".to_owned(),
            "Open pull request",
        ),
        (_, PublishStep::EditPullRequest) => (
            format!(
                "Change the {} of PR #{} in {}?",
                request.edited_fields(),
                request.edits.unwrap_or_default(),
                request.repository
            ),
            match (request.title.is_some() || request.body.is_some(), request.retargets) {
                (true, false) => "The new words are the agent’s, shown in full. Anyone who can see the repository will see them.".to_owned(),
                (true, true) => format!("The new words are the agent’s, shown in full. Anyone who can see the repository will see them. The pull request then opens into {}; nothing is merged.", request.base),
                (false, _) => format!("The pull request then opens into {}; nothing is merged.", request.base),
            },
            "Update pull request",
        ),
    };
    // Each step's own approval after an unwaived blocked review names what is missing too.
    let blocked = ticket
        .verification
        .as_ref()
        .is_some_and(|v| v.outcome == VerificationOutcome::Blocked);
    let (title, note) = match missing(&not_signed_off, ticket)
        .filter(|_| blocked && request.waived.is_none() && ask != PublishAsk::BlockedReview)
    {
        Some(missing) => (
            format!("{} {missing}?", title.trim_end_matches('?')),
            match not_signed_off.is_empty() {
                true => note,
                false => format!("{NOT_SIGNED_OFF_NOTE} {note}"),
            },
        ),
        None => (title, note),
    };
    ApprovalCard {
        title,
        rows,
        findings,
        would_send: covers_commit.then(|| match (request.edits, &request.title) {
            (Some(number), _) => format!("{pushes} and change PR #{number}’s {}", edits(request)),
            (None, Some(title)) => format!("{pushes} and open its pull request, “{title}”"),
            (None, None) => pushes,
        }),
        // One approval that covers the commit also opens or edits the pull request, so it shows
        // its words.
        description: match covers_commit || shows_words {
            true => request.body.clone(),
            false => None,
        },
        note,
        approve,
    }
}
