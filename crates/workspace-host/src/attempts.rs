//! A ticket's attempts: B and C are branches and worktrees beside the ticket's own, A, each
//! from the commit the ticket started from and with its own implementer. Keeping one makes it
//! the ticket's and closes the others, keeping their branches. Until then review, acceptance,
//! publishing and merging wait.
use crate::*;
use workspace_core::attempt::{self, Attempt, AttemptState, MAX_ATTEMPTS};

impl Host {
    /// `create_attempt`: adds the ticket's next attempt, B then C, on a new branch named after
    /// the ticket's with `-b` or `-c` and a worktree beside its own, both from the commit where
    /// the ticket's branch left its base. Refused at three attempts, once the ticket has a
    /// verification cycle or a pull request, once an attempt was kept, and for a ticket that is
    /// accepted or closed.
    pub fn create_attempt(&mut self, ticket_id: &str) -> Result<Attempt> {
        let mut ticket = self.ticket(ticket_id)?;
        ensure!(
            ticket.is_open(),
            "Ticket \"{}\" is {}; attempts are added only to an open ticket",
            ticket.title,
            ticket.state
        );
        ensure!(
            ticket.verification.is_none() && ticket.pull_request.is_none(),
            "Ticket \"{}\" already has a verification cycle or a pull request; attempts are added only before either",
            ticket.title
        );
        ensure!(
            ticket
                .attempts
                .iter()
                .all(|a| a.state == AttemptState::Open),
            "Ticket \"{}\" already kept attempt {}; attempts are added only before one is kept",
            ticket.title,
            ticket.own_attempt()
        );
        ensure!(
            ticket.attempts.len() < MAX_ATTEMPTS,
            "Ticket \"{}\" has attempts A, B and C; a ticket has at most three attempts",
            ticket.title
        );
        let repository = PathBuf::from(&self.ticket_repository(&ticket)?.path);
        let base = self.ticket_base(&ticket)?;
        let tip = format!("refs/heads/{}", ticket.branch);
        let start = worktrees::merge_base(&repository, base.measured(), &tip)?;
        if ticket.attempts.is_empty() {
            // A's implementer, whatever its focus.
            let implementer = (self.attempt_agents(&ticket, attempt::FIRST)?.into_iter())
                .find(|agent| agent.role == Role::Implementer);
            ticket.attempts.push(Attempt {
                letter: attempt::FIRST.into(),
                branch: ticket.branch.clone(),
                worktree: ticket.worktree.clone(),
                start_commit: start.clone(),
                provider: implementer.as_ref().map(|s| s.provider),
                implementer: implementer.map(|s| s.id),
                // Before review, a state past assigned is the implementer's report.
                last_report: (!matches!(
                    ticket.state,
                    TicketState::Planned | TicketState::Assigned
                ))
                .then_some(ticket.state),
                state: AttemptState::Open,
                closed_at: None,
            });
        }
        let letter = attempt::next_letter(ticket.attempts.len());
        let suffix = letter.to_lowercase();
        let added = Attempt {
            letter,
            branch: format!("{}-{suffix}", ticket.branch),
            worktree: format!("{}-{suffix}", ticket.worktree),
            start_commit: start.clone(),
            implementer: None,
            provider: None,
            last_report: None,
            state: AttemptState::Open,
            closed_at: None,
        };
        let path = Path::new(&added.worktree);
        ensure!(
            !path.exists(),
            "{} already exists; Wiffletree adds an attempt's worktree only where nothing is",
            added.worktree
        );
        worktrees::ensure_worktree(&repository, path, &added.branch, Some(&start))
            .with_context(|| format!("Add attempt {}'s worktree", added.letter))?;
        ticket.attempts.push(added.clone());
        let saved = self.atomically(|host| {
            host.save_ticket(&ticket)?;
            let coordinator = host.session(&ticket.coordinator_id)?;
            Self::event(
                &host.db,
                &coordinator.project_id,
                Some(&coordinator.id),
                "attempt_created",
                &format!("{}; {}", ticket.id, added.letter),
            )
        });
        if let Err(error) = saved {
            remove_attempt_worktree(&repository, &added);
            let _ = runtime::git_output(
                &repository,
                &["branch", "-D", "--end-of-options", &added.branch],
            );
            return Err(error);
        }
        Ok(added)
    }
    /// `keep_attempt`: makes that attempt's branch and worktree the ticket's and gives the
    /// ticket its last reported state; closes every other open attempt as `close_ticket` closes
    /// a ticket, archiving its agents, removing its worktree and keeping its branch; and ends a
    /// method run. Refused, changing nothing, while another open attempt's agent is Working or
    /// its worktree holds uncommitted or untracked files.
    pub fn keep_attempt(&mut self, ticket_id: &str, named: &str) -> Result<Ticket> {
        let mut ticket = self.ticket(ticket_id)?;
        ensure!(ticket.is_open(), "Ticket is already {}", ticket.state);
        let letter = attempt::letter_named(named)
            .with_context(|| format!("{named} is not an attempt; name A, B or C"))?;
        let kept = ticket
            .open_attempts()
            .find(|a| a.letter == letter)
            .cloned()
            .with_context(|| {
                let open: Vec<&str> = ticket.open_attempts().map(|a| a.letter.as_str()).collect();
                match open.is_empty() {
                    true => format!("Ticket \"{}\" has one attempt, its own", ticket.title),
                    false => format!(
                        "Attempt {letter} is not open on ticket \"{}\"; its open attempts are {}",
                        ticket.title,
                        open.join(", ")
                    ),
                }
            })?;
        let closing: Vec<Attempt> = (ticket.open_attempts())
            .filter(|a| a.letter != letter)
            .cloned()
            .collect();
        let mut agents = vec![];
        for attempt in &closing {
            let theirs = self.attempt_agents(&ticket, &attempt.letter)?;
            if let Some(busy) = theirs.iter().find(|s| s.status == Status::Working) {
                bail!(
                    "{} is still working in attempt {}; keep an attempt once it reports",
                    on_one_line(&busy.name),
                    attempt.letter
                );
            }
            let path = Path::new(&attempt.worktree);
            if path.exists() && !worktrees::is_clean(path)? {
                bail!(
                    "Attempt {}'s worktree {} holds uncommitted or untracked files; have its implementer commit or discard them first",
                    attempt.letter,
                    attempt.worktree
                );
            }
            agents.extend(theirs);
        }
        let repository = PathBuf::from(&self.ticket_repository(&ticket)?.path);
        self.stop_started_by(agents.iter().map(|agent| &agent.id))?;
        for attempt in &closing {
            remove_attempt_worktree(&repository, attempt);
        }
        let closed_at = now();
        for attempt in &mut ticket.attempts {
            if attempt.letter == letter {
                attempt.state = AttemptState::Kept;
            } else if attempt.state == AttemptState::Open {
                attempt.state = AttemptState::Closed;
                attempt.closed_at = Some(closed_at);
            }
        }
        ticket.branch = kept.branch.clone();
        ticket.worktree = kept.worktree.clone();
        ticket.state = match (kept.last_report, &kept.implementer) {
            (Some(reported), _) => reported,
            (None, Some(_)) => TicketState::Assigned,
            (None, None) => TicketState::Planned,
        };
        if let Some(run) = ticket.method_runs.iter_mut().find(|r| r.is_running()) {
            run.end(&format!("attempt {letter} was kept"));
        }
        let mut archived = vec![];
        self.atomically(|host| {
            for agent in &agents {
                if !host.session(&agent.id)?.archived {
                    archived.extend(host.archive_in_change(&agent.id, None)?);
                }
            }
            host.save_ticket(&ticket)?;
            let coordinator = host.session(&ticket.coordinator_id)?;
            Self::event(
                &host.db,
                &coordinator.project_id,
                Some(&coordinator.id),
                "attempt_kept",
                &format!("{}; {letter}", ticket.id),
            )
        })?;
        self.stop_archived(&archived);
        Ok(ticket)
    }
    /// The ticket's unarchived agents working on attempt `letter`. Council members and PR
    /// keeper agents work in folders of their own, not in an attempt.
    fn attempt_agents(&self, ticket: &Ticket, letter: &str) -> Result<Vec<Session>> {
        let mut agents = vec![];
        for runtime in self.runtimes()? {
            if runtime.ticket_id.as_deref() == Some(&ticket.id)
                && runtime_attempt(&runtime) == letter
            {
                let session = self.session(&runtime.session_id)?;
                if !session.archived && !matches!(session.role, Role::CouncilMember | Role::Keeper)
                {
                    agents.push(session);
                }
            }
        }
        Ok(agents)
    }
    /// Closing a ticket closes its other open attempts too: refused while one's worktree holds
    /// uncommitted or untracked files, otherwise each is marked closed, its branch kept. The
    /// caller removes their worktrees once the ticket is closed.
    pub(crate) fn close_attempts(&self, ticket: &mut Ticket) -> Result<Vec<Attempt>> {
        let own = ticket.own_attempt().to_owned();
        let closing: Vec<Attempt> = (ticket.open_attempts())
            .filter(|a| a.letter != own)
            .cloned()
            .collect();
        for attempt in &closing {
            let path = Path::new(&attempt.worktree);
            ensure!(
                !path.exists() || worktrees::is_clean(path)?,
                "Attempt {}'s worktree {} holds uncommitted or untracked files; have its implementer commit or discard them first",
                attempt.letter,
                attempt.worktree
            );
        }
        let closed_at = now();
        for attempt in &mut ticket.attempts {
            if attempt.state == AttemptState::Open && attempt.letter != own {
                attempt.state = AttemptState::Closed;
                attempt.closed_at = Some(closed_at);
            }
        }
        Ok(closing)
    }
    /// Removes closed attempts' worktrees, keeping their branches.
    pub(crate) fn remove_attempt_worktrees(&self, ticket: &Ticket, closed: &[Attempt]) {
        if let Ok(repository) = self.ticket_repository(ticket) {
            for attempt in closed {
                remove_attempt_worktree(Path::new(&repository.path), attempt);
            }
        }
    }
    /// The attempt an assignment names, or the ticket's own: its letter and worktree. Refuses a
    /// letter that is not one of the ticket's open attempts.
    pub(crate) fn assigned_attempt(
        &self,
        ticket: &Ticket,
        named: Option<&str>,
    ) -> Result<(String, String, String)> {
        let Some(named) = named else {
            let own = ticket.own_attempt().to_owned();
            return Ok((own, ticket.worktree.clone(), ticket.branch.clone()));
        };
        let letter = attempt::letter_named(named)
            .with_context(|| format!("{named} is not an attempt; name A, B or C"))?;
        if ticket.attempts.is_empty() && letter == attempt::FIRST {
            return Ok((letter, ticket.worktree.clone(), ticket.branch.clone()));
        }
        let found = ticket.open_attempts().find(|a| a.letter == letter);
        let found = found.with_context(|| {
            format!(
                "Ticket \"{}\" has no open attempt {letter}; add one with create_attempt",
                ticket.title
            )
        })?;
        Ok((letter, found.worktree.clone(), found.branch.clone()))
    }
}

/// Refuses review, acceptance, publishing and merging while a ticket has several open attempts.
pub(crate) fn ensure_one_attempt(ticket: &Ticket, action: &str) -> Result<()> {
    if !ticket.several_open_attempts() {
        return Ok(());
    }
    let open: Vec<&str> = ticket.open_attempts().map(|a| a.letter.as_str()).collect();
    bail!(
        "Ticket \"{}\" has open attempts {}; keep one with keep_attempt before {action}",
        ticket.title,
        open.join(" and ")
    )
}
/// The attempt a session works on: the one its runtime records, else A.
pub(crate) fn runtime_attempt(runtime: &SessionRuntime) -> &str {
    runtime.attempt.as_deref().unwrap_or(attempt::FIRST)
}
/// Records the state an attempt's implementer reported on its attempt.
pub(crate) fn record_attempt_report(ticket: &mut Ticket, session_id: &str, state: TicketState) {
    if let Some(attempt) =
        (ticket.attempts.iter_mut()).find(|a| a.implementer.as_deref() == Some(session_id))
    {
        attempt.last_report = Some(state);
    }
}
/// Removes a closed attempt's worktree, which its clean check allowed; what cannot be removed
/// is logged, and its branch is kept either way.
fn remove_attempt_worktree(repository: &Path, attempt: &Attempt) {
    if Path::new(&attempt.worktree).exists() {
        let removed = runtime::git_output(
            repository,
            &[
                "worktree",
                "remove",
                "--force",
                "--end-of-options",
                &attempt.worktree,
            ],
        );
        if let Err(error) = removed {
            eprintln!(
                "Removing attempt {}'s worktree {}: {error:#}",
                attempt.letter, attempt.worktree
            );
        }
    }
    let _ = runtime::git_output(repository, &["worktree", "prune"]);
}
