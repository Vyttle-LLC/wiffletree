//! When each watched ticket's pull request was last read from GitHub and saved, in memory only.
//! An entry exists only while the ticket's record is what the latest pass read, so a missing one
//! means unknown. Passes and the host's own changes on GitHub overlap: a pass counts only when it
//! is the last one sent for its repository and no change was under way since it was sent. The
//! host's clock can be set back, so no order here is taken from it.
use crate::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

/// How far the clock may fall behind the time that really passed since a read, such as while it
/// is synchronized, before the read's time says nothing.
const CLOCK_SLACK_MS: i128 = 5_000;

/// When a pass's first query was sent, and which pass it was.
#[derive(Clone, Copy)]
pub(crate) struct Sent {
    pass: u64,
    at: i64,
    instant: Instant,
}
impl Sent {
    pub(crate) fn now(pass: u64) -> Self {
        Self {
            pass,
            at: now(),
            instant: Instant::now(),
        }
    }
    pub(crate) fn read(&self, found: Option<u64>, merge_state_known: bool) -> PullRequestRead {
        PullRequestRead {
            found,
            read_at: self.at,
            merge_state_known,
        }
    }
}
struct Entry {
    repository: String,
    /// `None` when only `another_open` is known.
    read: Option<PullRequestRead>,
    /// The branch has an open pull request that is not the ticket's recorded one.
    another_open: bool,
    sent: Sent,
}

#[derive(Default)]
pub(crate) struct Reads {
    /// How many passes were sent, over every repository.
    passes: u64,
    /// By repository, the only pass whose reads may count.
    latest: HashMap<String, u64>,
    /// The host's publish, merge and retarget steps now running, by request, and the repository
    /// each may change on GitHub.
    changing: HashMap<String, String>,
    /// By ticket.
    entries: HashMap<String, Entry>,
}
impl Reads {
    /// Numbers a pass about to be sent. An earlier pass of the repository no longer counts.
    pub(crate) fn send(&mut self, repository: &str) -> u64 {
        self.passes += 1;
        self.latest.insert(repository.into(), self.passes);
        self.passes
    }
    /// A step that may change the repository's pull requests starts. One change can reach
    /// several: a merge moves the base of others, and a push changes what is stacked on it.
    pub(crate) fn change_started(&mut self, request: &str, repository: &str) {
        self.changing.insert(request.into(), repository.into());
        self.discount(repository);
    }
    /// The step ended, whether or not it changed anything. A pass sent while it ran may have
    /// read either side of the change.
    pub(crate) fn change_ended(&mut self, request: &str) {
        if let Some(repository) = self.changing.remove(request) {
            self.discount(&repository);
        }
    }
    fn discount(&mut self, repository: &str) {
        self.latest.remove(repository);
        self.forget(repository);
    }
    /// Removes the repository's entries, as a pass does before it saves.
    pub(crate) fn forget(&mut self, repository: &str) {
        self.entries
            .retain(|_, entry| entry.repository != repository);
    }
    /// Sets the ticket's entry, once its read is saved, if the pass counts.
    pub(crate) fn saved(
        &mut self,
        repository: &str,
        ticket: &str,
        sent: Sent,
        read: Option<PullRequestRead>,
        another_open: bool,
    ) {
        let counts = self.latest.get(repository) == Some(&sent.pass)
            && !self.changing.values().any(|r| r == repository);
        if counts {
            self.entries.insert(
                ticket.into(),
                Entry {
                    repository: repository.into(),
                    read,
                    another_open,
                    sent,
                },
            );
        }
    }
    /// Keeps only what is about these repositories and tickets, which are watched.
    pub(crate) fn keep(&mut self, repositories: &HashSet<&str>, tickets: &HashSet<&str>) {
        self.latest
            .retain(|id, _| repositories.contains(id.as_str()));
        self.entries.retain(|id, _| tickets.contains(id.as_str()));
    }
    /// How many repositories' passes and tickets' entries are held.
    #[cfg(test)]
    pub(crate) fn held(&self) -> (usize, usize) {
        (self.latest.len(), self.entries.len())
    }
    /// The entries of `tickets` whose time can be told at the clock's `at`.
    fn of<'a>(
        &'a self,
        tickets: &'a [String],
        at: i64,
    ) -> impl Iterator<Item = (&'a String, &'a Entry)> {
        (tickets.iter())
            .filter_map(|id| Some((id, self.entries.get(id)?)))
            .filter(move |(_, entry)| {
                clock_held(at, entry.sent.at, entry.sent.instant.elapsed().as_millis())
            })
    }
}

/// Whether the clock was not set back since the read: it shows at least the time that passed.
fn clock_held(at: i64, read_at: i64, passed_ms: u128) -> bool {
    i128::from(at) - i128::from(read_at) + CLOCK_SLACK_MS >= passed_ms as i128
}

/// What the snapshot says of the reads.
pub(crate) struct Shown {
    pub watched: Vec<String>,
    pub reads: BTreeMap<String, PullRequestRead>,
    pub another_open: Vec<String>,
    pub unwatched: BTreeMap<String, u64>,
}

/// Where a ticket's coordinator is unarchived, as SQL over its row.
fn followed() -> String {
    format!("coordinator_id NOT IN (SELECT id FROM sessions WHERE {ARCHIVED_FLAG}=1)")
}
/// Where `pull_request_queries` watches a ticket, as SQL over its row.
fn watched() -> String {
    format!(
        "({} AND json_extract(data,'$.repository_id') IN (SELECT id FROM repositories)
          AND ({} OR coalesce(json_extract(data,'$.pull_request.state'),'')='open'))",
        followed(),
        tickets_where(true)
    )
}

impl Host {
    /// The tickets watched now, what is known of each one's read, and by project how many
    /// finished tickets are not watched. Derived on each snapshot read, without reading tickets.
    pub(crate) fn pull_request_reads(&self) -> Result<Shown> {
        let watched_now: Vec<String> = self
            .db
            .prepare(&format!(
                "SELECT id FROM tickets WHERE {} ORDER BY rowid",
                watched()
            ))?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let unwatched = self
            .db
            .prepare(&format!(
                "SELECT s.project_id, count(*) FROM
                   (SELECT coordinator_id FROM tickets WHERE {} AND {} AND NOT {}) t
                 JOIN sessions s ON s.id=t.coordinator_id WHERE s.project_id IS NOT NULL
                 GROUP BY s.project_id",
                tickets_where(false),
                followed(),
                watched()
            ))?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut reads = BTreeMap::new();
        let mut another_open = vec![];
        for (id, entry) in self.pr_reads.of(&watched_now, now()) {
            if let Some(read) = &entry.read {
                reads.insert(id.clone(), read.clone());
            }
            if entry.another_open {
                another_open.push(id.clone());
            }
        }
        Ok(Shown {
            watched: watched_now,
            reads,
            another_open,
            unwatched,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_set_back_since_the_read_makes_its_time_unknown() {
        let minute = 60_000;
        let shown = |at: i64, passed: u128| {
            let mut reads = Reads::default();
            let pass = reads.send("web");
            let sent = Sent {
                pass,
                at: 100 * minute,
                instant: Instant::now()
                    .checked_sub(std::time::Duration::from_millis(passed as u64))
                    .unwrap(),
            };
            reads.saved("web", "t", sent, Some(sent.read(Some(1), true)), false);
            reads.of(&["t".to_owned()], at).next().is_some()
        };
        assert!(shown(100 * minute, 0));
        assert!(shown(101 * minute, 60_000));
        // Synchronized back by a second.
        assert!(shown(101 * minute - 1_000, 60_000));
        // Set back, so the read seems newer than it is, or still to come.
        assert!(!shown(101 * minute, 120_000));
        assert!(!shown(90 * minute, 60_000));
        // Set forward, or asleep, so it seems older: that is safe.
        assert!(shown(500 * minute, 60_000));
    }

    #[test]
    fn a_pass_that_was_never_sent_counts_for_nothing() {
        let mut reads = Reads::default();
        let sent = Sent::now(0);
        reads.saved("web", "t", sent, Some(sent.read(None, false)), false);
        assert_eq!(reads.held(), (0, 0));
    }
}
