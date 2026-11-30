//! When each watched ticket's pull request was last read from GitHub and saved, in memory only.
//! A ticket's entry holds what a pass that counts learned of its branch, which may be nothing.
//! Only an entry's `read` says that the ticket's record is what that pass read, so without one,
//! or without an entry, the ticket is unknown. Passes and the host's own changes on GitHub
//! overlap: a pass counts only when it is the last one sent for its row and no change of its
//! repository, through whichever clone, was under way since it was sent. The host's clock can be
//! set back, so no order here is taken from it.
use crate::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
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
    /// Whether the clock, at `at`, still tells how long ago this was.
    fn held(&self, at: i64) -> bool {
        clock_held(at, self.at, self.instant.elapsed().as_millis())
    }
    pub(crate) fn read(&self, found: Option<u64>, merge_state_known: bool) -> PullRequestRead {
        PullRequestRead {
            found,
            read_at: self.at,
            merge_state_known,
        }
    }
}
/// What the last pass that counts learned of a ticket's branch.
struct Entry {
    /// The row in Repositories.
    repository: String,
    names: Vec<String>,
    /// Set only while the ticket's record is what the pass read. `None` is unknown: the open PR is
    /// not the recorded one, or the answer does not tell.
    read: Option<PullRequestRead>,
    /// The pass saw an open pull request on the branch that is not the recorded one; false means
    /// that it saw none, which proves nothing.
    another_open: bool,
    sent: Sent,
}

/// Shared with the Git tool, which notes pushes on their own threads.
#[derive(Clone, Default)]
pub(crate) struct Reads(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    /// Numbers the passes sent and the changes that started or ended, in order.
    steps: u64,
    /// By repository row, the only pass whose reads may count.
    latest: HashMap<String, u64>,
    /// The host's own changes now running, and the names of the repository each may change.
    changing: HashMap<String, Vec<String>>,
    /// By name, the last step of a change of that repository.
    changed: HashMap<String, u64>,
    /// By ticket.
    entries: HashMap<String, Entry>,
}
impl State {
    fn next(&mut self) -> u64 {
        self.steps += 1;
        self.steps
    }
    /// No pass sent until now counts for the repository, in any clone of it.
    fn discount(&mut self, names: &[String]) {
        let step = self.next();
        for name in names {
            self.changed.insert(name.clone(), step);
        }
        self.entries
            .retain(|_, entry| !entry.names.iter().any(|name| names.contains(name)));
    }
}
impl Reads {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Numbers a pass about to be sent. An earlier pass of the row no longer counts.
    pub(crate) fn send(&self, repository: &str) -> u64 {
        let mut state = self.state();
        let pass = state.next();
        state.latest.insert(repository.into(), pass);
        pass
    }
    /// A step that may change the repository's pull requests starts. One change can reach
    /// several: a merge moves the base of others, and a push changes what is stacked on it.
    pub(crate) fn change_started(&self, id: &str, names: Vec<String>) {
        let mut state = self.state();
        state.discount(&names);
        state.changing.insert(id.into(), names);
    }
    /// The step ended, whether or not it changed anything. A pass sent while it ran may have
    /// read either side of the change.
    pub(crate) fn change_ended(&self, id: &str) {
        let mut state = self.state();
        if let Some(names) = state.changing.remove(id) {
            state.discount(&names);
        }
    }
    /// The ticket's read, if its age can be told.
    pub(crate) fn read(&self, ticket: &str, at: i64) -> Option<PullRequestRead> {
        let state = self.state();
        let entry = state.entries.get(ticket)?;
        entry.read.clone().filter(|_| entry.sent.held(at))
    }
    /// Removes the row's entries, as a pass does before it saves.
    pub(crate) fn forget(&self, repository: &str) {
        self.state()
            .entries
            .retain(|_, entry| entry.repository != repository);
    }
    /// Sets the ticket's entry, once its read is saved, if the pass counts. The names are its
    /// repository's.
    pub(crate) fn saved(
        &self,
        repository: &str,
        names: &[String],
        ticket: &str,
        sent: Sent,
        read: Option<PullRequestRead>,
        another_open: bool,
    ) {
        let mut state = self.state();
        let changes = names.iter().any(|name| {
            state.changed.get(name).is_some_and(|&at| at > sent.pass)
                || state.changing.values().flatten().any(|n| n == name)
        });
        if state.latest.get(repository) == Some(&sent.pass) && !changes {
            let entry = Entry {
                repository: repository.into(),
                names: names.to_vec(),
                read,
                another_open,
                sent,
            };
            state.entries.insert(ticket.into(), entry);
        }
    }
    /// Keeps only what is about these repositories and tickets, which are watched, and the
    /// changes a pass that still counts could have missed.
    pub(crate) fn keep(&self, repositories: &HashSet<&str>, tickets: &HashSet<&str>) {
        let mut state = self.state();
        state
            .latest
            .retain(|id, _| repositories.contains(id.as_str()));
        state.entries.retain(|id, _| tickets.contains(id.as_str()));
        let oldest = state.latest.values().min().copied();
        state
            .changed
            .retain(|_, at| oldest.is_some_and(|oldest| *at > oldest));
    }
    /// How many rows' passes, tickets' entries and repositories' changes are held.
    #[cfg(test)]
    pub(crate) fn held(&self) -> (usize, usize, usize) {
        let state = self.state();
        (state.latest.len(), state.entries.len(), state.changed.len())
    }
    /// The Git tool, with each push to GitHub noted as a change of the repository it goes to:
    /// also those of the sync engine, the brains and the storage, which no ticket's step makes.
    pub(crate) fn watching(&self, tools: publish::Tools) -> publish::Tools {
        let (reads, git) = (self.clone(), tools.git);
        let watched = move |path: &Path, args: &[&str]| {
            let _running = pushed_to(args).map(|name| Running::start(&reads, name));
            git(path, args)
        };
        publish::Tools {
            git: Arc::new(watched),
            ..tools
        }
    }
}

/// A push now running, which ends with its command, a panic included.
struct Running<'a> {
    reads: &'a Reads,
    id: String,
}
impl<'a> Running<'a> {
    fn start(reads: &'a Reads, name: String) -> Self {
        let id = new_id();
        reads.change_started(&id, vec![name]);
        Self { reads, id }
    }
}
impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.reads.change_ended(&self.id);
    }
}

/// The GitHub repository a push goes to, unless it only claims a compile, on a branch of its own
/// that no pull request is on.
fn pushed_to(args: &[&str]) -> Option<String> {
    let claim = format!(":refs/heads/{}", repos::CLAIM_BRANCH);
    if publish::subcommand(args) != "push" || args.iter().any(|arg| arg.ends_with(&claim)) {
        return None;
    }
    let (owner, name) = args
        .iter()
        .find_map(|arg| pr_watch::github_repository(arg))?;
    Some(repos::key(&format!("{owner}/{name}")))
}

/// What a repository is known by: its row, as `origin` names it, and as GitHub does, which is
/// another name after a rename. Its clones share one of the last two.
pub(crate) fn names(repository: &Repository) -> Vec<String> {
    let mut names = vec![repository.id.clone()];
    if let Some(github) = &repository.github {
        names.push(repos::key(&format!("{}/{}", github.owner, github.name)));
    }
    names.extend(repository.github_identity().map(|name| repos::key(&name)));
    names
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
        let at = now();
        let state = self.pr_reads.state();
        for id in &watched_now {
            let Some(entry) = state.entries.get(id).filter(|entry| entry.sent.held(at)) else {
                continue;
            };
            if let Some(read) = &entry.read {
                reads.insert(id.clone(), read.clone());
            }
            if entry.another_open {
                another_open.push(id.clone());
            }
        }
        drop(state);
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
            let sent = Sent {
                pass: 1,
                at: 100 * minute,
                instant: Instant::now()
                    .checked_sub(std::time::Duration::from_millis(passed as u64))
                    .unwrap(),
            };
            sent.held(at)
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
    fn the_snapshot_leaves_out_a_read_whose_age_the_clock_cannot_tell() {
        let (_home, host, ticket) = pr_watch::tests::host_with_ticket();
        for (passed, shown) in [(0, true), (600, false)] {
            let mut sent = Sent::now(host.pr_reads.send("row"));
            let passed = std::time::Duration::from_secs(passed);
            sent.instant = sent.instant.checked_sub(passed).unwrap();
            let read = Some(sent.read(Some(1), true));
            host.pr_reads
                .saved("row", &[], &ticket.id, sent, read, true);
            let snapshot = host.snapshot().unwrap();
            assert_eq!(
                snapshot.pull_request_reads.unwrap().len(),
                usize::from(shown)
            );
            let another = snapshot.pull_requests_another_open.unwrap();
            assert_eq!(another.len(), usize::from(shown));
        }
    }

    #[test]
    fn a_pass_that_was_never_sent_counts_for_nothing() {
        let reads = Reads::default();
        let sent = Sent::now(0);
        reads.saved("web", &[], "t", sent, Some(sent.read(None, false)), false);
        assert_eq!(reads.held(), (0, 0, 0));
    }

    #[test]
    fn every_push_to_github_is_a_change_while_it_runs_whatever_made_it() {
        let reads = Reads::default();
        let names = ["o/r".to_owned()];
        // Whether a pass sent now counts, when it reports at once.
        let counts = |reads: &Reads| {
            let sent = Sent::now(reads.send("row"));
            reads.forget("row");
            reads.saved("row", &names, "t", sent, None, true);
            reads.held().1 == 1
        };
        for (args, changes) in [
            (
                &["push", "https://github.com/O/R.git", "c:refs/heads/main"][..],
                true,
            ),
            (&["-c", "a=b", "push", "git@github.com:o/r", "c:x"], true),
            (&["push", "https://github.com/o/other", "c:x"], false),
            (&["push", "/a/folder", "c:x"], false),
            (&["fetch", "https://github.com/o/r", "main"], false),
            (
                &[
                    "push",
                    "https://github.com/o/r",
                    "c:refs/heads/wiffletree-compile-claim",
                ],
                false,
            ),
        ] {
            for fails in [false, true] {
                assert!(counts(&reads));
                let early = Sent::now(reads.send("row"));
                let inside = reads.clone();
                let tools = reads.watching(publish::Tools {
                    git: Arc::new(move |_, _| {
                        assert_eq!(inside.held().1 == 0, changes);
                        let sent = Sent::now(inside.send("other row"));
                        inside.saved("other row", &["o/r".into()], "u", sent, None, true);
                        assert_eq!(inside.state().entries.contains_key("u"), !changes);
                        match fails {
                            true => panic!("injected"),
                            false => bail!("offline"),
                        }
                    }),
                    ..publish::Tools::default()
                });
                let run = std::panic::AssertUnwindSafe(|| (tools.git)(Path::new("/"), args));
                assert_eq!(std::panic::catch_unwind(run).is_err(), fails);
                reads.forget("other row");
                reads.forget("row");
                reads.saved("row", &names, "t", early, None, true);
                assert_eq!(reads.held().1 == 0, changes, "{args:?}");
            }
        }
        assert!(
            counts(&reads),
            "a push that ended, by a panic too, ends its change"
        );
    }

    #[test]
    fn changes_are_kept_only_while_a_pass_could_have_missed_them() {
        let reads = Reads::default();
        for i in 0..50 {
            reads.change_started("c", vec![format!("o/r{i}")]);
            reads.change_ended("c");
        }
        let early = reads.send("row");
        reads.change_started("c", vec!["o/r".into()]);
        reads.keep(&["row"].into(), &[].into());
        assert_eq!(reads.held(), (1, 0, 1));
        reads.change_ended("c");
        let sent = Sent::now(early);
        reads.saved("row", &["o/r".into()], "t", sent, None, true);
        assert_eq!(reads.held(), (1, 0, 1));
        reads.keep(&[].into(), &[].into());
        assert_eq!(reads.held(), (0, 0, 0));
    }
}
