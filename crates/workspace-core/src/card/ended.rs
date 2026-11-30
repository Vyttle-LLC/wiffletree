//! The note that something was approved and did not happen.
use super::*;

/// What was approved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndedStep {
    Push,
    Open,
    /// A change of the pull request's words, and perhaps its base.
    Change,
    Move,
    Merge,
}
/// How it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HowItEnded {
    /// A check refused it, as something was no longer what was asked about.
    Changed,
    /// Git or GitHub refused it, or could not be read.
    Refused,
    /// It was stopped at its deadline or by a restart.
    Stopped,
}

/// The note, with its cause in a marked block: it can hold Git's or a hook's text. The note's
/// card stays as raised.
pub fn ended_card(
    step: EndedStep,
    how: HowItEnded,
    ticket: &Ticket,
    repository: &str,
    cause: &str,
) -> Option<Card> {
    let repository = shown(repository);
    let done = match step {
        EndedStep::Push => "pushed",
        EndedStep::Open => "opened",
        EndedStep::Change => "changed",
        EndedStep::Move => "moved",
        EndedStep::Merge => "merged",
    };
    let ask = match how {
        HowItEnded::Stopped => unlisted::not_known_whether(done, &repository),
        _ => format!("Nothing was {done} in {repository}"),
    };
    let why = match how {
        HowItEnded::Changed => "You approved it, but it changed before Wiffletree could do it.",
        HowItEnded::Refused => "You approved it, but Git or GitHub refused it.",
        HowItEnded::Stopped => {
            "You approved it, but it was stopped, and may or may not have happened."
        }
    };
    let mut card = Card::new(CardKind::Note, ask);
    card.why = Some(why.into());
    ticket_title(&mut card, ticket);
    let label = "What ended it, as Git, GitHub or the host said";
    card.words(By::Tools, label, cause);
    card.choices.push(CardChoice {
        label: "OK".into(),
        does: format!("clears this. {ASKED_AGAIN}"),
        dismiss: true,
        primary: true,
        ..Default::default()
    });
    card.finish(&[])
}
