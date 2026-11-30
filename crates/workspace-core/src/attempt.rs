//! A ticket's attempts: up to three branches and worktrees at the same work, each with its own
//! implementer, until the coordinator keeps one.
use crate::{Provider, TicketState};
use serde::{Deserialize, Serialize};

/// A ticket has at most this many attempts, A, B and C.
pub const MAX_ATTEMPTS: usize = 3;
/// The ticket's own attempt while it has no other, and until another is kept.
pub const FIRST: &str = "A";

/// One attempt at a ticket's work. Attempt A is the ticket's own branch and worktree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    /// "A", "B" or "C".
    pub letter: String,
    pub branch: String,
    pub worktree: String,
    /// The commit every attempt started from: where the ticket's branch left its base.
    pub start_commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implementer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
    /// The state its implementer's last report named, which keeping it gives the ticket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_report: Option<TicketState>,
    pub state: AttemptState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptState {
    Open,
    Kept,
    /// Another attempt was kept: its worktree is removed and its branch kept.
    Closed,
}

/// The letter of the attempt after `count` attempts: "B" after one.
pub fn next_letter(count: usize) -> String {
    char::from(b'A' + count as u8).to_string()
}

/// An attempt's letter as the coordinator names it, " b " as "B"; `None` for no letter.
pub fn letter_named(name: &str) -> Option<String> {
    let letter = name.trim().to_ascii_uppercase();
    (letter.len() == 1 && ("A"..="C").contains(&letter.as_str())).then_some(letter)
}
