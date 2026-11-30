//! A retarget's card.
use super::*;
use crate::{RetargetAsk, RetargetRequest};

pub struct RetargetFacts<'a> {
    pub ticket: &'a Ticket,
    pub request: &'a RetargetRequest,
    pub repository: &'a Repository,
    pub allowed: &'a [String],
    /// The ticket's Publishing Behavior says "always ask first" now.
    pub always_asks_now: bool,
}

/// The card for a change of base that waits for the human. `None` for a request whose reason's
/// kind was not stored, or that moves no pull request.
pub fn retarget_approval(facts: &RetargetFacts) -> Option<Card> {
    let RetargetFacts {
        ticket,
        request,
        repository,
        allowed,
        always_asks_now,
    } = facts;
    let number = request.number?;
    let (from, base) = (shown(&request.from), shown(&request.base));
    let mut card = Card::new(
        CardKind::Retarget,
        format!(
            "Move #{number} from {from} to {base} in {}?",
            shown(&request.repository)
        ),
    );
    card.why = match request.ask? {
        RetargetAsk::Protected => request.asks.as_deref().map(|why| protected(why, request)),
        RetargetAsk::NotAllowed => not_allowed(repository, allowed),
        RetargetAsk::AlwaysAsk => always_asks_now.then(|| ALWAYS_ASK_FIRST.into()),
        RetargetAsk::Unknown => return None,
    };
    ticket_title(&mut card, ticket);
    let afterwards = protects(repository, &request.base, number);
    card.fact(Tone::Caution, &[afterwards]);
    visibility(&mut card, repository, &request.repository);
    let leaves = format!("leaves #{number} on {from}.");
    card.choices
        .push(deny("Don’t move", &[&leaves, ASKED_AGAIN]));
    card.choices.push(approve(
        "Move",
        &[
            format!("opens #{number} into {base} from then on."),
            format!("Its reviews then compare with {base}."),
            NOTHING_MERGED.into(),
        ],
    ));
    let pr = (ticket.pull_request.as_ref()).filter(|pr| pr.number == number);
    let branches = (request.from.as_str(), request.base.as_str());
    let head = pr.map_or("", |pr| pr.head.as_str());
    commit_details(&mut card, branches, &request.repository, head);
    card.details.retain(|row| !row.value.is_empty());
    card.finish(&[])
}

/// The host's own sentence for what protects the base, with the branch drawn safely.
fn protected(asks: &str, request: &RetargetRequest) -> String {
    let cause = asks.strip_prefix(request.base.as_str()).unwrap_or(asks);
    let cause = one_line(cause).replace(": it is ", ": it’s ");
    format!("{}{}.", shown(&request.base), cut_text(&cause, MOST_CAUSE))
}
/// A ruleset or a pattern that protects the base can have a long name.
const MOST_CAUSE: usize = 400;
