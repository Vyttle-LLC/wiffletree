//! Require Face ID for Control, the switch, as the host holds it while it runs. Its sealed row in
//! the store is read once, and nothing that happens to the store after changes what is here.
use workspace_core::{ControlSwitchProblem, pairing::KeyPair};

/// A good row: what tells it from an earlier one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub(crate) number: u64,
    pub(crate) change: Vec<u8>,
}

/// Off, until a row says otherwise.
#[derive(Clone, Default)]
pub struct Switch {
    pub(crate) required: bool,
    pub(crate) problem: Option<ControlSwitchProblem>,
    /// The last good row the host read or wrote.
    pub(crate) row: Option<Held>,
    /// The row was looked at, or is not to be any more.
    pub(crate) settled: bool,
}
impl Switch {
    /// What a row written beside a key or an exemption says. An off that was not saved is not
    /// saved by the way.
    pub(crate) fn state_to_keep(&self) -> &'static str {
        state_name(self.required || self.problem == Some(ControlSwitchProblem::NotSaved))
    }
    /// A row was written where there was none, in the state held.
    pub(crate) fn kept(&mut self, row: Held) {
        self.row = Some(row);
        if self.problem == Some(ControlSwitchProblem::Missing) {
            self.problem = None;
        }
    }
}

pub(crate) fn state_name(required: bool) -> &'static str {
    match required {
        true => "required",
        false => "not_required",
    }
}

/// What a write needs to add the switch's row where there is none.
pub(crate) struct Seal<'a> {
    /// `None` while the host has not read its own key, without which it seals nothing.
    pub(crate) host: Option<&'a KeyPair>,
    pub(crate) switch: &'a Switch,
}
