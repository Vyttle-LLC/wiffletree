//! Method runs: a Bake-off or Hill climb on a ticket, with its council, a rubric frozen for the
//! run, a round cap and the best commit so far.
use crate::Skill;
use crate::council::{CouncilResult, Criterion, Mode, Verdict};
use serde::{Deserialize, Serialize};

/// The most rounds a run may have.
pub const MAX_ROUNDS: u32 = 5;
/// Why a run ended at its round cap.
pub const ROUNDS_USED: &str = "its rounds are used";

/// A coordinator's way of running a ticket, each a skill of Wiffletree's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Method {
    Standard,
    BakeOff,
    HillClimb,
}
impl Method {
    pub const ALL: [Self; 3] = [Self::Standard, Self::BakeOff, Self::HillClimb];
    pub fn skill(self) -> Skill {
        match self {
            Self::Standard => Skill::Standard,
            Self::BakeOff => Skill::BakeOff,
            Self::HillClimb => Skill::HillClimb,
        }
    }
    pub fn name(self) -> &'static str {
        self.skill().name()
    }
    /// The method a coordinator names, ignoring case, spaces, dashes and underscores, so
    /// "hill_climb" and "Hill climb" are the same.
    pub fn named(name: &str) -> Option<Self> {
        let plain = |text: &str| -> String {
            (text.chars())
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase()
        };
        Self::ALL
            .into_iter()
            .find(|method| plain(method.name()) == plain(name))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    Ended,
}

/// A method run on a ticket. While it runs, every council on the ticket is its council with
/// its rubric.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodRun {
    /// The ticket's first run is 1.
    pub number: u32,
    pub method: Method,
    pub council: String,
    pub round_cap: u32,
    /// Written by the coordinator, frozen for the run.
    pub rubric: Vec<Criterion>,
    /// The ticket's head when the run started, the first best commit.
    pub start_commit: String,
    pub best_commit: String,
    /// The numbers of the run's councils, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub councils: Vec<u32>,
    pub state: RunState,
    /// Why it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<String>,
    pub started_at: i64,
}
impl MethodRun {
    pub fn is_running(&self) -> bool {
        self.state == RunState::Running
    }
    /// The run's councils among the ticket's, oldest first.
    pub fn councils_of<'a>(&self, all: &'a [CouncilResult]) -> Vec<&'a CouncilResult> {
        (all.iter())
            .filter(|c| self.councils.contains(&c.number))
            .collect()
    }
    /// The run's rounds: its compare councils, oldest first.
    pub fn rounds<'a>(&self, all: &'a [CouncilResult]) -> Vec<&'a CouncilResult> {
        (self.councils_of(all).into_iter())
            .filter(|c| c.mode == Mode::Compare)
            .collect()
    }
    /// Whether the run's rounds are all used, convened or not yet ended.
    pub fn rounds_used(&self, all: &[CouncilResult]) -> bool {
        self.rounds(all).len() >= self.round_cap as usize
    }
    /// Whether `criteria` are the run's rubric, criterion by criterion.
    pub fn same_rubric(&self, criteria: &[Criterion]) -> bool {
        (self.rubric.iter().map(|c| c.text.as_str())).eq(criteria.iter().map(|c| c.text.as_str()))
    }
    /// After the run's council `ended`, one of the ticket's `all`: a compare council judged
    /// better makes its candidate the best, and the run ends once its rounds are used.
    pub fn council_ended(&mut self, ended: &CouncilResult, all: &[CouncilResult]) {
        let better = (ended.combined.as_ref()).and_then(|c| c.overall) == Some(Verdict::Better);
        if ended.mode == Mode::Compare && better {
            self.best_commit = ended.subject[1].clone();
        }
        if self.rounds_used(all) {
            self.end(ROUNDS_USED);
        }
    }
    /// Ends the run, saying why.
    pub fn end(&mut self, why: &str) {
        if self.is_running() {
            self.state = RunState::Ended;
            self.ended = Some(why.into());
        }
    }
}
