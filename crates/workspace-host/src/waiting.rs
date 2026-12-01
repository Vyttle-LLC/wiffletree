//! What waits for a store that did not take it: what was taken from a device and not saved, and
//! the records still to be written. One list for every use of Face ID, whose kinds say whose each
//! is, so that a level or a row that was not saved is one fact for all of them.
use crate::control;
use crate::remote::devices::Device;
use crate::terminal::{networks::Network, store};
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    time::{Duration, Instant},
};
use workspace_core::{AccessLevel, ControlUnsaved};

/// How long until what the store did not take is tried again.
pub(crate) const RETRY: Duration = Duration::from_secs(5);
/// The most records of one use kept for a store that takes none.
pub(crate) const MAX_RECORDS: usize = 1000;

/// Whose a record or a change is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Use {
    Terminal,
    Control,
}

/// What was taken away while the store did not take it in, which stays away until it does or the
/// host restarts.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Unsaved {
    /// A device's Terminal key was to be forgotten.
    Key(String),
    /// Its level was to be lowered to View only.
    Level(String),
    /// It was to be removed.
    Row(String),
    Network(Network),
    /// Its Control key was to be forgotten.
    ControlKey(String),
    /// Its exemption from Control's check was to end.
    Exemption(String),
}
impl Unsaved {
    pub(crate) fn device(&self) -> Option<&str> {
        match self {
            Self::Key(device)
            | Self::Level(device)
            | Self::Row(device)
            | Self::ControlKey(device)
            | Self::Exemption(device) => Some(device),
            Self::Network(_) => None,
        }
    }
    /// Whose history and note say that it was not saved.
    pub(crate) fn told_by(&self) -> Use {
        match self {
            Self::Key(_) | Self::Level(_) | Self::Row(_) | Self::Network(_) => Use::Terminal,
            Self::ControlKey(_) | Self::Exemption(_) => Use::Control,
        }
    }
    /// Which of its subject's changes it is, as the note that it was not saved stores it.
    pub(crate) fn bit(&self) -> u8 {
        match self {
            Self::Key(_) | Self::ControlKey(_) => 1,
            Self::Level(_) | Self::Exemption(_) => 2,
            Self::Row(_) => 4,
            Self::Network(_) => 8,
        }
    }
    /// What it was taken from.
    pub(crate) fn subject(&self) -> String {
        match self {
            Self::Network(network) => network.to_string(),
            of_device => of_device.device().unwrap_or_default().to_owned(),
        }
    }
}

/// Something still to be written, of one use or another.
pub(crate) enum Kept {
    Terminal(store::Record),
    Control(control::store::Record),
}
impl Kept {
    /// Whose it is and what it is about. Those about one thing of one use are written in order.
    pub(crate) fn subject(&self) -> (Use, &str) {
        match self {
            Self::Terminal(record) => (Use::Terminal, record.subject()),
            Self::Control(record) => (Use::Control, record.subject()),
        }
    }
}

pub(crate) struct Waiting {
    pub(crate) unsaved: HashSet<Unsaved>,
    /// What is still to be written, oldest first, and when it was. The store may take it late,
    /// and nothing else waits for that.
    pub(crate) records: VecDeque<(i64, Kept)>,
    /// How many of each use found no room there.
    lost: [usize; 2],
    /// One is new, to write without waiting for the next try.
    pub(crate) new_records: bool,
    /// When to try again to write and save, and how often that was tried since nothing waited.
    pub(crate) retry: Instant,
    pub(crate) tries: u32,
}
impl Waiting {
    pub(crate) fn new() -> Self {
        Self {
            unsaved: HashSet::new(),
            records: VecDeque::new(),
            lost: [0; 2],
            new_records: false,
            retry: Instant::now(),
            tries: 0,
        }
    }
    /// Whether the store has still to take something.
    pub(crate) fn waits_for_store(&self) -> bool {
        !self.records.is_empty() || !self.unsaved.is_empty()
    }
    /// Counts the next try from now, unless one is due already for what waited before.
    pub(crate) fn expect_retry(&mut self) {
        if !self.waits_for_store() {
            self.retry = Instant::now() + RETRY;
            self.tries = 0;
        }
    }
    /// Keeps a record, unless as many of its use wait as may: neither crowds the other out.
    pub(crate) fn keep_any(&mut self, at: i64, record: Kept) {
        self.expect_retry();
        let (whose, _) = record.subject();
        match self.waiting_of(whose) < MAX_RECORDS {
            true => self.records.push_back((at, record)),
            false => self.lost[whose as usize] += 1,
        }
        self.new_records = true;
    }
    /// How many records of one use wait.
    fn waiting_of(&self, whose: Use) -> usize {
        let of_use = |(_, record): &&(i64, Kept)| record.subject().0 == whose;
        self.records.iter().filter(of_use).count()
    }
    /// How many records of the use were lost, once there is room to say so.
    pub(crate) fn take_lost(&mut self, whose: Use) -> Option<usize> {
        let room = self.waiting_of(whose) < MAX_RECORDS;
        let lost = &mut self.lost[whose as usize];
        (room && *lost > 0).then(|| std::mem::take(lost))
    }
    /// What keeps Control from each device because it was not saved, as its human is told.
    pub(crate) fn unsaved_of_control(&self) -> BTreeMap<String, Vec<ControlUnsaved>> {
        let mut of: BTreeMap<String, Vec<_>> = BTreeMap::new();
        for unsaved in &self.unsaved {
            let (device, what) = match unsaved {
                Unsaved::ControlKey(device) => (device, ControlUnsaved::Key),
                Unsaved::Exemption(device) => (device, ControlUnsaved::Exemption),
                Unsaved::Level(device) => (device, ControlUnsaved::Level),
                Unsaved::Row(device) => (device, ControlUnsaved::Row),
                Unsaved::Key(_) | Unsaved::Network(_) => continue,
            };
            of.entry(device.clone()).or_default().push(what);
        }
        of.values_mut().for_each(|all| all.sort());
        of
    }
    /// Whether its removal was not saved, so that it counts as unpaired.
    pub(crate) fn denies_row(&self, device: &str) -> bool {
        self.unsaved.contains(&Unsaved::Row(device.into()))
    }
    /// The device's level, which a lowering that was not saved lowers all the same.
    pub(crate) fn level_of(&self, device: &Device) -> AccessLevel {
        match self.unsaved.contains(&Unsaved::Level(device.id.clone())) {
            true => AccessLevel::ViewOnly,
            false => device.level,
        }
    }
    /// Whether something taken from the device keeps Control from it: its key or exemption, or
    /// what stands behind every use, its level and its row.
    pub(crate) fn denies_control(&self, device: &str) -> bool {
        self.unsaved.iter().any(|unsaved| match unsaved {
            Unsaved::ControlKey(of)
            | Unsaved::Exemption(of)
            | Unsaved::Level(of)
            | Unsaved::Row(of) => of == device,
            Unsaved::Key(_) | Unsaved::Network(_) => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_of_one_use_never_crowd_out_the_others() {
        let mut waiting = Waiting::new();
        let saved = |whose| match whose {
            Use::Terminal => Kept::Terminal(store::Record::Saved {
                subject: "device".into(),
                change: 1,
            }),
            Use::Control => Kept::Control(control::store::Record::Saved {
                device: "device".into(),
                change: 1,
            }),
        };
        for _ in 0..MAX_RECORDS + 7 {
            waiting.keep_any(1, saved(Use::Control));
        }
        waiting.keep_any(1, saved(Use::Terminal));
        assert_eq!(waiting.records.len(), MAX_RECORDS + 1);
        assert_eq!(waiting.take_lost(Use::Terminal), None);
        assert_eq!(
            waiting.take_lost(Use::Control),
            None,
            "there is no room yet"
        );
        waiting.records.pop_front();
        assert_eq!(waiting.take_lost(Use::Control), Some(7));
        assert_eq!(waiting.take_lost(Use::Control), None, "once");
    }

    #[test]
    fn what_one_use_is_denied_is_none_of_the_others() {
        for (unsaved, control, terminal) in [
            (Unsaved::Key("d".into()), false, true),
            (Unsaved::Level("d".into()), true, true),
            (Unsaved::Row("d".into()), true, true),
            (Unsaved::ControlKey("d".into()), true, false),
            (Unsaved::Exemption("d".into()), true, false),
        ] {
            assert_eq!(unsaved.told_by() == Use::Terminal, terminal);
            let mut waiting = Waiting::new();
            waiting.unsaved.insert(unsaved);
            assert_eq!(waiting.denies_control("d"), control);
            assert!(!waiting.denies_control("another"));
        }
    }
}
