//! The coordinator's word on whether the human may merge a ticket's pull request, and the answer
//! the host works out from it and the facts it has. A word is advice: it approves nothing, and
//! nothing in it lets anyone merge.
use crate::{PullRequest, Ticket, VerificationOutcome};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The most things that may lift one hold.
pub const MAX_LIFTS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WordKind {
    Ready,
    Held,
}
impl WordKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Held => "held",
        }
    }
}
/// The coordinator's word for one pull request at one head and base.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeWord {
    pub id: String,
    pub kind: WordKind,
    pub number: u64,
    pub head: String,
    pub base: String,
    /// Why it is held, in one line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub at: i64,
    /// The latest review that had ended when it was said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle: Option<u32>,
    /// What lifts a hold. The first that happens asks for a look.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifts: Vec<Lift>,
    /// What happened since, the newest of each sort. Any makes the word stand for nothing but a
    /// look, for good: only a new word takes its place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub look_again: Vec<LookAgain>,
    /// A look was told while a rule failed, so the coordinator is woken once the head meets
    /// every rule.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wake_when_met: bool,
    /// What the human is to try before a hold may be lifted, in the coordinator's own words. It
    /// is asked only when there are no `lifts`. It is no `Lift`: v0.27.0 can't read another kind,
    /// and reads a hold without lifts as held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand_check: Option<String>,
    /// What became of the hand check that was asked. Its cause is `Impossible` with the place
    /// after the lifts, which v0.27.0 can read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand_check_ended: Option<HandCheckEnd>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandCheckEnd {
    Answered,
    Dismissed,
    Withdrawn,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lift {
    /// The host sees this pull request merge: `owner/name#number`, as the coordinator named it.
    Merged(String),
    /// A later review of the ticket passes, on a head that contains the commit when one is named.
    Recheck {
        ticket: String,
        /// The ticket's latest review when the hold was set; only one after it counts.
        after_cycle: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contains: Option<String>,
    },
    /// One only a later version knows, kept as it is. It never happens here.
    #[serde(untagged)]
    Unknown(Value),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookAgain {
    /// Numbers the word's causes, so that each is told once.
    pub n: u32,
    pub cause: Cause,
    pub at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    /// The ticket's pull request is another one now.
    Number(u64),
    Head(String),
    Base(String),
    /// This review ended.
    Review(u32),
    /// The pull request was closed or merged. Told only if it opens again.
    Ended,
    /// The ticket was moved to another coordinator.
    Moved,
    /// The lift at this place happened.
    Lifted(usize),
    /// The lift at this place can no longer happen. At the place after the lifts, the hand check
    /// ended; see `hand_check_ended`.
    Impossible(usize),
    /// One only a later version knows, kept as it is.
    #[serde(untagged)]
    Unknown(Value),
}
impl Cause {
    /// The place of the lift it is about, or the one after them for the hand check.
    pub fn lift(&self) -> Option<usize> {
        match self {
            Self::Lifted(at) | Self::Impossible(at) => Some(*at),
            _ => None,
        }
    }
    /// Whether both are of one sort, of which a word keeps only the newest.
    fn same_sort(&self, other: &Self) -> bool {
        match (self.lift(), other.lift()) {
            (None, None) => std::mem::discriminant(self) == std::mem::discriminant(other),
            (one, two) => one == two,
        }
    }
}
impl MergeWord {
    /// Records a cause, in place of an earlier one of its sort, and says whether it is new.
    pub fn look(&mut self, cause: Cause, at: i64) -> bool {
        if self.look_again.iter().any(|look| look.cause == cause) {
            return false;
        }
        let n = self.look_again.iter().map(|look| look.n).max().unwrap_or(0) + 1;
        self.look_again.retain(|look| !look.cause.same_sort(&cause));
        self.look_again.push(LookAgain { n, cause, at });
        true
    }
    /// Records what the ticket itself says happened since the word.
    pub fn follow(&mut self, ticket: &Ticket, at: i64) {
        if let Some(pr) = &ticket.pull_request {
            self.follow_pull_request(pr, at);
        }
        let ended = (ticket.verification.as_ref())
            .filter(|review| review.outcome != VerificationOutcome::Running);
        if let Some(review) = ended.filter(|review| self.cycle != Some(review.cycle)) {
            self.look(Cause::Review(review.cycle), at);
        }
    }
    fn follow_pull_request(&mut self, pr: &PullRequest, at: i64) {
        if pr.number != self.number {
            self.look(Cause::Number(pr.number), at);
            return;
        }
        if pr.head != self.head {
            self.look(Cause::Head(pr.head.clone()), at);
        }
        if pr.base != self.base {
            self.look(Cause::Base(pr.base.clone()), at);
        }
        if pr.state != crate::PrState::Open {
            self.look(Cause::Ended, at);
        }
    }
    /// What the human is to try, while the hold stands and waits for nothing else.
    pub fn asks(&self) -> Option<&str> {
        let text = self.hand_check.as_deref()?;
        (self.waits_by_hand() && self.look_again.is_empty()).then_some(text)
    }
    /// Whether nothing but a hand check lifts the hold. An older version that saved it dropped
    /// the text, but no hold has ever had nothing to lift it.
    pub fn waits_by_hand(&self) -> bool {
        self.kind == WordKind::Held && self.lifts.is_empty()
    }
    /// The cause of the hand check's end.
    pub fn hand_check_cause(&self) -> Cause {
        Cause::Impossible(self.lifts.len())
    }
    /// What happened, in the host's own words and the lifts' names, newest first.
    pub fn changes(&self) -> String {
        let mut looks: Vec<&LookAgain> = self.look_again.iter().collect();
        looks.sort_by_key(|look| std::cmp::Reverse(look.n));
        let words: Vec<String> = looks.iter().map(|look| self.change(&look.cause)).collect();
        words.join("; ")
    }
    pub fn change(&self, cause: &Cause) -> String {
        let lift = |at: &usize| match self.lifts.get(*at) {
            Some(Lift::Merged(name)) => name.clone(),
            _ => "a re-check".into(),
        };
        match cause {
            Cause::Number(number) => format!("the ticket's pull request is now #{number}"),
            Cause::Head(head) => format!(
                "its head moved from {} to {}",
                crate::short_sha(&self.head),
                crate::short_sha(head)
            ),
            Cause::Base(_) => "its base changed".into(),
            Cause::Review(cycle) => format!("review {cycle} ended"),
            Cause::Ended => "it was closed or merged".into(),
            Cause::Moved => "its ticket has another coordinator".into(),
            Cause::Lifted(at) => match self.lifts.get(*at) {
                Some(Lift::Merged(name)) => format!("{name} merged"),
                _ => "the re-check it waited for passed".into(),
            },
            Cause::Impossible(_) if *cause == self.hand_check_cause() => {
                match self.hand_check_ended {
                    Some(HandCheckEnd::Answered) => "the human answered its hand check".into(),
                    Some(HandCheckEnd::Dismissed) => {
                        "its hand check was dismissed, not answered".into()
                    }
                    Some(HandCheckEnd::Withdrawn) | None => {
                        "its hand check, which it waited for, can no longer happen".into()
                    }
                }
            }
            Cause::Impossible(at) => {
                format!("{}, which it waited for, can no longer happen", lift(at))
            }
            Cause::Unknown(_) => "something happened that this version doesn't know".into(),
        }
    }
}
/// The pull request and head a coordinator last gave or took back its word at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordHead {
    pub number: u64,
    pub head: String,
    /// The word that was taken back while a rule failed, so the coordinator is woken once this
    /// head meets every rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_when_met: Option<String>,
}

/// What an Inbox item asks the human to try, for a hold that waits for nothing else.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandCheck {
    pub ticket_id: String,
    pub number: u64,
    pub head: String,
    pub base: String,
    /// The coordinator's own words, as it gave them: data wherever they are shown.
    pub text: String,
    /// Why it was settled, when the human did not answer it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unanswered: Option<Unanswered>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unanswered {
    /// By the human.
    Dismissed,
    /// By the host, as its mark or its coordinator no longer stands.
    Withdrawn,
}

/// Whether an open pull request waits for the human's merge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Ready,
    Held,
    LookAgain,
    NotSaid,
    NotYet,
    Unknown,
}
/// How the latest review stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStands {
    None,
    Running,
    Passed,
    /// It ended blocked, and the coordinator waived that.
    Waived,
    /// It ended blocked, and the human approved publishing it.
    ApprovedBlocked,
    Blocked,
}
/// An earlier word, to show only as what was said before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaidBefore {
    pub kind: WordKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
/// One open pull request of an open project, with the host's answer. Derived on every read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestAnswer {
    pub ticket_id: String,
    pub project_id: String,
    pub title: String,
    /// `owner/name`, empty until GitHub's name for it is known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repository: String,
    pub number: u64,
    pub base: String,
    pub head: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub answer: Answer,
    /// Why it is held, what to look at again, or which rule fails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<SaidBefore>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifts: Vec<Lift>,
    /// What the human is to try before a hold may be lifted, in the coordinator's own words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand_check: Option<String>,
    /// When the coordinator said its word.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said_at: Option<i64>,
    /// When this pull request itself was read from GitHub and saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<i64>,
    pub review: ReviewStands,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiver: Option<String>,
    /// For a review that ended blocked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_findings: Option<usize>,
}
