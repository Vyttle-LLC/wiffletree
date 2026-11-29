//! What waits for a store that did not take it: what was taken from a device and not saved, and
//! the records still to be written. One list for every use of Face ID, whose kinds say whose each
//! is, so that a level or a row that was not saved is one fact for all of them.
use crate::terminal::{networks::Network, store::Record};
use std::{
    collections::{HashSet, VecDeque},
    time::{Duration, Instant},
};

/// How long until what the store did not take is tried again.
pub(crate) const RETRY: Duration = Duration::from_secs(5);
/// The most records of one use kept for a store that takes none.
pub(crate) const MAX_RECORDS: usize = 1000;

/// What was taken away while the store did not take it in, which stays away until it does or the
/// host restarts.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Unsaved {
    /// A device's key was to be forgotten.
    Key(String),
    /// Its level was to be lowered to View only.
    Level(String),
    /// It was to be removed.
    Row(String),
    Network(Network),
}
impl Unsaved {
    pub(crate) fn device(&self) -> Option<&str> {
        match self {
            Self::Key(device) | Self::Level(device) | Self::Row(device) => Some(device),
            Self::Network(_) => None,
        }
    }
    /// Which of its subject's changes it is, as the note that it was not saved stores it.
    pub(crate) fn bit(&self) -> u8 {
        match self {
            Self::Key(_) => 1,
            Self::Level(_) => 2,
            Self::Row(_) => 4,
            Self::Network(_) => 8,
        }
    }
    /// What it was taken from.
    pub(crate) fn subject(&self) -> String {
        match self {
            Self::Key(device) | Self::Level(device) | Self::Row(device) => device.clone(),
            Self::Network(network) => network.to_string(),
        }
    }
}

pub(crate) struct Waiting {
    pub(crate) unsaved: HashSet<Unsaved>,
    /// What is still to be written, oldest first, and when it was. The store may take it late,
    /// and nothing else waits for that.
    pub(crate) records: VecDeque<(i64, Record)>,
    /// How many found no room there.
    pub(crate) lost_records: usize,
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
            lost_records: 0,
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
    pub(crate) fn keep(&mut self, at: i64, record: Record) {
        self.expect_retry();
        match self.records.len() < MAX_RECORDS {
            true => self.records.push_back((at, record)),
            false => self.lost_records += 1,
        }
        self.new_records = true;
    }
}
