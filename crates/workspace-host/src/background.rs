//! Whether macOS runs the host at Darwin background, as it did for hours on a Mac in Game
//! Mode: every thread at priority 4, disk I/O throttled, and its agents demoted with it. The
//! human's sends and every update the app shows then wait on a starved host. The build gate
//! holds new builds meanwhile (`build_gate`), and the Inbox says so once each time.
use crate::*;
use workspace_core::HOST_BACKGROUND_OPERATION;

/// How often the host looks at its own priority. One system call.
const CHECK_MS: i64 = 5_000;

#[derive(Default)]
pub(crate) struct Watch {
    check_at: i64,
    /// The host runs in the background; whether the human's inbox says so.
    told: Option<bool>,
}

impl Host {
    /// Looks at whether macOS runs the host at Darwin background, at most every few seconds.
    /// The service calls this after every event and sets no timer for it: an idle host builds
    /// nothing, and the build gate looks for itself. Failures are logged, never propagated.
    pub fn settle_background(&mut self, at: i64) {
        if at < self.background.check_at {
            return;
        }
        self.background.check_at = at + CHECK_MS;
        let demoted = processes::in_darwin_background(std::process::id() as i32);
        if let Err(error) = self.guard_background(demoted, at) {
            eprintln!("Check the host's priority: {error:#}");
        }
    }

    /// Raises the inbox card saying macOS runs Wiffletree in the background, once for each time
    /// it does, and answers it when it ends.
    fn guard_background(&mut self, demoted: bool, at: i64) -> Result<()> {
        let open: Vec<String> = self
            .db
            .prepare(
                "SELECT id FROM attention WHERE operation_id LIKE ?1 || '%'
                 AND json_extract(data,'$.answer') IS NULL",
            )?
            .query_map([HOST_BACKGROUND_OPERATION], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if !demoted {
            self.background.told = None;
            for id in open {
                self.resolve_attention(&id, "macOS runs Wiffletree normally again")?;
                self.worktree_deletions.inbox_changed = true;
            }
            return Ok(());
        }
        // A card left open by an earlier run of the host is the one for this time.
        if self.background.told.unwrap_or(false) || !open.is_empty() {
            self.background.told = Some(true);
            return Ok(());
        }
        let notice = "macOS is running Wiffletree's host in the background, so agents' builds wait until it ends.";
        let told = self.tell_inbox(None, &format!("{HOST_BACKGROUND_OPERATION}{at}"), notice)?;
        self.background.told = Some(told);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inbox_says_once_that_macos_runs_the_host_in_the_background_and_clears_after() {
        let directory = tempfile::tempdir().unwrap();
        let mut host = Host::open_set_up(directory.path()).unwrap();
        host.create_project("Work").unwrap();
        let open = |host: &Host| -> Vec<String> {
            let project = host.sessions().unwrap()[0].project_id.clone();
            (host.open_attention(&project).unwrap().into_iter())
                .filter(|a| a.operation_id.starts_with(HOST_BACKGROUND_OPERATION))
                .map(|a| a.prompt)
                .collect()
        };
        host.guard_background(true, 1).unwrap();
        host.guard_background(true, 2).unwrap();
        let cards = open(&host);
        assert_eq!(cards.len(), 1);
        assert!(cards[0].starts_with("macOS is running Wiffletree's host in the background"));
        host.guard_background(false, 3).unwrap();
        assert!(open(&host).is_empty());
        // The next time is a new card.
        host.guard_background(true, 4).unwrap();
        assert_eq!(open(&host).len(), 1);
    }
}
