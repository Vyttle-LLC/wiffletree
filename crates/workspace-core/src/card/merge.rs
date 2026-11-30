//! A merge's card.
use super::signoff::{SignOff, why_you};
use super::*;
use crate::{
    CheckState, DownCauses, MergeRequest, NOT_SIGNED_OFF_NOTE, Role, capitalized,
    coordinator_waiver,
};

pub struct MergeFacts<'a> {
    pub ticket: &'a Ticket,
    pub request: &'a MergeRequest,
    pub repository: &'a Repository,
    /// The pull requests of the tickets stacked on this one, which the merge moves.
    pub children: &'a [u64],
    /// Why each verifier that never reported did not, as its session and runtime say now.
    pub down: &'a DownCauses,
}

/// The most children the card names.
const MOST_CHILDREN: usize = 4;

/// The card for a merge that waits for the human.
pub fn merge_approval(facts: &MergeFacts) -> Option<Card> {
    let MergeFacts {
        ticket,
        request,
        repository,
        children,
        down,
    } = facts;
    let sign_off = SignOff::of(ticket, down);
    let (number, base) = (request.number, shown(&request.base));
    let protected = ProtectedBranches::of(repository).protects(&request.base);
    let blocked = is_blocked(ticket);
    let ask = match (protected, blocked) {
        (true, _) => format!("Only you can merge #{number} now"),
        (_, true) => match &sign_off.missing {
            Some(missing) => {
                unlisted::ask_without(&format!("Merge #{number} into {base}?"), missing)
            }
            None => format!("Merge #{number} into {base} although the review ended blocked?"),
        },
        _ => format!("Merge #{number} into {base}?"),
    };
    let mut card = Card::new(CardKind::Merge, ask);
    let waiver = coordinator_waiver(request);
    card.why = if protected {
        Some(format!(
            "{base} is protected, and Wiffletree never merges into a protected branch."
        ))
    } else if blocked {
        let also = match waiver {
            _ if sign_off.lacks_verifier() => format!(" {NOT_SIGNED_OFF_NOTE}"),
            Some(_) => " A merge then needs you even when it’s waived.".to_owned(),
            None => String::new(),
        };
        Some(format!("The review ended blocked.{also}"))
    } else {
        unreviewed(&request.unreviewed)
    };

    ticket_title(&mut card, ticket);
    // The reason says it, unless it has another sentence.
    let commits = unreviewed(&request.unreviewed).filter(|_| blocked || protected);
    if blocked || !ticket.open_findings().is_empty() {
        let ended = (blocked && protected).then(|| "The review ended blocked.".into());
        let mut sentences = vec![ended];
        sentences.push(Some(open_problems(ticket)));
        sentences.push(commits);
        card.fact(Tone::Danger, &sentences);
        sign_off.body(&mut card);
        if let Some(reason) = request.reason.as_ref().filter(|_| blocked) {
            why_you(&mut card, Role::ProjectOrchestrator, reason);
        }
        findings(&mut card, ticket);
    } else {
        card.fact(Tone::Caution, &[commits]);
    }
    if let Some(waiver) = waiver {
        card.words(By::Agent, "Waiver", waiver);
    }
    if !protected {
        last_read(&mut card, request);
    }
    visibility(&mut card, repository, &request.repository);

    let leaves = format!("leaves #{number} open and the ticket not accepted.");
    if protected {
        // A new call would be refused before anything is asked.
        card.choices.push(deny("Don’t merge", &[&leaves]));
        card.choices.extend(on_github(ticket, number));
    } else {
        card.choices
            .push(deny("Don’t merge", &[&leaves, ASKED_AGAIN]));
        let mut does = vec![format!(
            "merges #{number} and accepts the ticket if it still can."
        )];
        does.extend(moved_children(children, &base));
        does.push("If the head, checks or review change first, nothing is merged.".into());
        card.choices.push(approve("Merge", &does));
    }
    if let Some(method) = request.method {
        card.detail("Method", capitalized(method.label()));
    }
    review_details(&mut card, ticket, &request.head, &request.unreviewed);
    let branches = (request.branch.as_str(), request.base.as_str());
    commit_details(&mut card, branches, &request.repository, &request.head);
    unreviewed_details(&mut card, &request.unreviewed);
    card.finish(&[])
}

/// GitHub's checks and mergeability as last read for this request.
fn last_read(card: &mut Card, request: &MergeRequest) {
    let Some(read) = request.read else { return };
    let checks = match read.checks {
        CheckState::Success => "checks passed",
        CheckState::Failure => "checks failed",
        CheckState::Pending => "checks running",
        CheckState::None => "no checks",
    };
    let conflict = match read.mergeable {
        true => "no conflict",
        false => "conflict not worked out yet",
    };
    let tone = match (read.checks, read.mergeable) {
        (CheckState::Failure, _) => Tone::Danger,
        (CheckState::Success, true) => Tone::Good,
        _ => Tone::Caution,
    };
    let read = format!("GitHub, last read: {checks}, {conflict}.");
    card.fact(tone, &[Some(read)]);
}

fn moved_children(children: &[u64], base: &str) -> Vec<String> {
    if children.len() > MOST_CHILDREN {
        return vec![unlisted::moves_children(children.len(), base)];
    }
    (children.iter())
        .map(|child| format!("Then moves #{child}, stacked on it, to {base}."))
        .collect()
}

/// The button that opens the pull request on GitHub, where its URL is there.
fn on_github(ticket: &Ticket, number: u64) -> Option<CardChoice> {
    let pr = ticket
        .pull_request
        .as_ref()
        .filter(|pr| pr.number == number && pr.url.starts_with("https://github.com/"))?;
    Some(CardChoice {
        label: "Open on GitHub ↗".into(),
        does: format!("shows #{number} there. It answers nothing here."),
        url: Some(pr.url.clone()),
        primary: true,
        ..Default::default()
    })
}
