//! What a blocked review lacks: the verifiers that did not sign off, what each that held back
//! needs in its own words, why each that didn't run did not, and why the caller asks.
use super::*;
use crate::{DownCauses, NotSignedOff, Role, is_hosts_cause, missing};

/// The most verifiers a card names; the others are counted.
const MOST_VERIFIERS: usize = 3;
/// The most a verifier's name takes, inside a JSON string.
const MOST_FOCUS: usize = 64;

/// What the ticket's latest review lacks while it ended blocked, and nothing otherwise.
pub(super) struct SignOff {
    /// Each with its focus as it is drawn.
    verifiers: Vec<NotSignedOff>,
    left_out: usize,
    /// Such as "without sign-off from Codex", with the review cards' own words.
    pub missing: Option<String>,
}
impl SignOff {
    pub fn of(ticket: &Ticket, down: &DownCauses) -> Self {
        let review = ticket.verification.as_ref();
        let blocked = review.filter(|v| v.outcome == VerificationOutcome::Blocked);
        let mut verifiers: Vec<NotSignedOff> = blocked
            .map(|review| review.not_signed_off(down))
            .unwrap_or_default();
        for verifier in &mut verifiers {
            let (NotSignedOff::HeldBack { focus, .. } | NotSignedOff::DidNotRun { focus, .. }) =
                verifier;
            *focus = drawn_focus(focus);
        }
        let left_out = verifiers.len().saturating_sub(MOST_VERIFIERS);
        verifiers.truncate(MOST_VERIFIERS);
        let mut named = verifiers.clone();
        if left_out > 0 {
            named.push(NotSignedOff::DidNotRun {
                focus: unlisted::more(left_out),
                cause: None,
            });
        }
        Self {
            missing: blocked.and_then(|_| missing(&named, ticket)),
            verifiers,
            left_out,
        }
    }
    /// A verifier did not sign off, so nothing but the human can publish or merge over it.
    pub fn lacks_verifier(&self) -> bool {
        !self.verifiers.is_empty()
    }
    /// Each verifier that held back, with its words, and each that didn't run, with its cause.
    pub fn body(&self, card: &mut Card) {
        for verifier in &self.verifiers {
            match verifier {
                NotSignedOff::HeldBack { focus, blocked_on } => {
                    card.words(By::Agent, &unlisted::held_back(focus), blocked_on)
                }
                NotSignedOff::DidNotRun { focus, cause } => {
                    let hosts = cause.as_deref().filter(|cause| is_hosts_cause(cause));
                    let text = unlisted::did_not_run(focus, hosts);
                    card.fact(Tone::Danger, &[Some(text)]);
                    // It can quote what an agent or a tool printed.
                    if let Some(cause) = cause.as_deref().filter(|_| hosts.is_none()) {
                        card.words(By::Tools, &unlisted::cause(focus), cause);
                    }
                }
            }
        }
        let more = (self.left_out > 0).then(|| unlisted::more_verifiers(self.left_out));
        card.fact(Tone::Danger, &[more]);
    }
}

/// Why the caller asks the human, in its own words.
pub(super) fn why_you(card: &mut Card, by: Role, reason: &str) {
    let (by, who) = match by {
        Role::ProjectOrchestrator => (By::Coordinator, "The coordinator"),
        Role::Implementer => (By::Implementer, "The implementer"),
        _ => (By::Agent, "An agent"),
    };
    card.words(by, &unlisted::why_you(who), reason);
}

/// A verifier's name, which the human configures and which can hold any character.
fn drawn_focus(focus: &str) -> String {
    let drawn: String = focus
        .split(' ')
        .map(|word| word.chars().map(escaped_char).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ");
    cut_text(&drawn, MOST_FOCUS)
}
