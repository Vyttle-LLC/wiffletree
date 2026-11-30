//! Moving a ticket to another base with `set_ticket_base`: the host fetches the branch from
//! origin and, when the ticket's open pull request opens elsewhere, moves it there on GitHub
//! with `gh pr edit --base`. Moving a pull request is outward-facing, so it follows
//! `publish_ticket`'s rules: it runs without asking only where the repository publishes without
//! asking and the Publishing Behavior does not always ask, and never into a protected branch
//! without the human's approval. Nothing here merges. Local checks run on the host thread; the
//! fetch and GitHub run off it.
use crate::*;
use publish::Tools;
use workspace_core::{EndedStep, HowItEnded};

/// One request's fetch and move, with everything it needs off the host thread.
#[derive(Debug)]
pub(crate) struct Job {
    pub ticket_id: String,
    pub repository: Repository,
    pub request: RetargetRequest,
    /// The repository's checkout, which fetches the base and runs `gh`.
    pub checkout: PathBuf,
}

/// How a job ended, reported back to the host thread.
pub(crate) struct Outcome {
    pub ticket_id: String,
    pub request_id: String,
    pub result: Moved,
}
pub(crate) enum Moved {
    /// The base was fetched, and the pull request, if any, moved to it.
    Done,
    /// GitHub protects the base now, though the daily read did not say so, and the human has not
    /// approved the move: nothing was moved.
    Protected(String),
    /// Why nothing changed.
    Failed(String),
    /// The move's command gave no answer, or the job stopped: whether it moved is not known.
    Unfinished(String),
}

/// Fetches the base, then moves the pull request to it. A move the human did not approve reads
/// the base's protection from GitHub first, as the daily read may be a day old.
pub(crate) fn run(job: &Job, tools: &Tools) -> Outcome {
    let request = &job.request;
    let result = checkout::fetch_base(&tools.git, &job.checkout, &request.base).and_then(|()| {
        let Some(number) = request.number else {
            return Ok(Moved::Done);
        };
        if request.asks.is_none()
            && let Some(why) = protected_now(job, tools)?
        {
            return Ok(Moved::Protected(why));
        }
        // The host is named, so `GH_HOST` cannot move a pull request on another GitHub.
        let repository = format!("{}/{}", repositories::GITHUB_HOST, request.repository);
        let number = number.to_string();
        let args = [
            "pr",
            "edit",
            &number,
            "--repo",
            &repository,
            "--base",
            &request.base,
        ];
        // `gh` that was started and gave no answer was stopped at its deadline.
        let answer = match (tools.gh)(&job.checkout, &args) {
            Ok(answer) => answer,
            Err(error) if runtime::never_started(&error) => return Err(error),
            Err(error) => return Ok(Moved::Unfinished(format!("{error:#}"))),
        };
        ensure!(
            answer.status.success(),
            "gh pr edit failed: {}",
            answer.error
        );
        Ok(Moved::Done)
    });
    Outcome {
        ticket_id: job.ticket_id.clone(),
        request_id: request.id.clone(),
        result: result.unwrap_or_else(|error| Moved::Failed(format!("{error:#}"))),
    }
}

/// Why GitHub protects the base now, by branch protection or a ruleset, if it does.
fn protected_now(job: &Job, tools: &Tools) -> Result<Option<String>> {
    let (repository, base) = (&job.request.repository, &job.request.base);
    let read = |endpoint: String| github_access::gh_json(tools, &job.checkout, &endpoint);
    let branch = read(format!("repos/{repository}/branches/{base}"))?;
    let protected = (branch["protected"].as_bool())
        .context("GitHub did not say whether the base is protected")?;
    let rules = read(format!("repos/{repository}/rules/branches/{base}"))?;
    let ruled = !(rules.as_array())
        .context("GitHub's rules are not a list")?
        .is_empty();
    Ok(match (protected, ruled) {
        (true, _) => Some(format!(
            "{base} is protected: GitHub branch protection protects it"
        )),
        (false, true) => Some(format!("{base} is protected: a GitHub ruleset protects it")),
        (false, false) => None,
    })
}

/// The outcome of a job whose thread stopped before it reported, such as by a panic. One
/// without a pull request moves nothing on GitHub.
pub(crate) fn stopped(job: &Job) -> Outcome {
    let why = "the job stopped unexpectedly".to_owned();
    Outcome {
        ticket_id: job.ticket_id.clone(),
        request_id: job.request.id.clone(),
        result: match job.request.number {
            Some(_) => Moved::Unfinished(why),
            None => Moved::Failed(why),
        },
    }
}

impl Host {
    /// Accepts the coordinator's `set_ticket_base` call: records the request and returns the job
    /// that fetches the base and moves the pull request, or raises the human's Inbox item when
    /// moving the pull request needs approval first. Returns the tool's result too.
    pub(crate) fn set_ticket_base(
        &mut self,
        caller: &str,
        ticket_id: &str,
        base: &str,
    ) -> Result<(Value, Option<Job>)> {
        let mut ticket = self.ticket(ticket_id)?;
        let coordinates = self.session(caller)?.role == Role::ProjectOrchestrator
            && ticket.coordinator_id == caller;
        ensure!(
            coordinates,
            "Only the project coordinator that owns the ticket can change its base"
        );
        ensure!(ticket.is_open(), "Ticket is already {}", ticket.state);
        text(base, 255)?;
        ensure!(
            ticket.retargeting.is_none(),
            "A change of this ticket's base is running or waits for the human; its result will arrive as a message from Wiffletree"
        );
        ensure!(
            ticket.publishing.is_none() && ticket.merging.is_none(),
            "A publish or merge of this ticket is running or waits for the human; change its base once it ends"
        );
        let repository = self.ticket_repository(&ticket)?;
        let current = self.ticket_base(&ticket)?;
        let open = ticket.open_pull_request();
        let from = match open {
            Some(pr) => pr.base.clone(),
            None => (current.pull_request_base()).unwrap_or_else(|_| current.measured().into()),
        };
        if from == base && ticket.stacked_on.is_none() {
            return Ok((json!({"status": "unchanged", "base": base}), None));
        }
        let moves = open.filter(|pr| pr.base != base);
        let asks = match moves {
            Some(_) => self.retarget_ask(&ticket, &repository, base)?,
            None => None,
        };
        let (ask, asks) = asks.unzip();
        let request = RetargetRequest {
            id: new_id(),
            caller: caller.into(),
            repository: match moves {
                Some(_) => (repository.github.as_ref())
                    .and_then(|github| github.facts.as_ref())
                    .map(|facts| facts.name_with_owner.clone())
                    .context("GitHub has not answered for this repository; nothing changed")?,
                None => repository.name.clone(),
            },
            number: moves.map(|pr| pr.number),
            from,
            base: base.into(),
            asks,
            ask,
            waiting: None,
        };
        ticket.retargeting = Some(request.clone());
        if let Some(why) = &request.asks {
            self.ask_human(&mut ticket, request.clone())?;
            return Ok((
                json!({"status": "waiting_for_human", "base": base, "reason": why,
                    "next": "Finish your turn. Wiffletree moves the pull request once the human approves and messages you the result."}),
                None,
            ));
        }
        self.save_ticket(&ticket)?;
        let job = self.retarget_job(&ticket, &request)?;
        Ok((
            json!({"status": "setting_base", "base": base,
                "next": "Finish your turn. Wiffletree messages you the result."}),
            Some(job),
        ))
    }

    /// Why moving the ticket's pull request to `base` waits for the human, if it does.
    fn retarget_ask(
        &self,
        ticket: &Ticket,
        repository: &Repository,
        base: &str,
    ) -> Result<Option<(RetargetAsk, String)>> {
        Ok(
            if let Some(why) = ProtectedBranches::of(repository).why(base) {
                Some((
                    RetargetAsk::Protected,
                    format!("{base} is protected: {why}"),
                ))
            } else if !is_allowed(repository, &self.settings().allowed_owners) {
                Some((RetargetAsk::NotAllowed, not_allowed_reason(repository)))
            } else if self.always_asks_before_publishing(ticket)? {
                Some((RetargetAsk::AlwaysAsk, ALWAYS_ASK_REASON.to_owned()))
            } else {
                None
            },
        )
    }

    /// Raises the Inbox item for `request`, which says why it asks, and records that the
    /// request waits on it.
    fn ask_human(&mut self, ticket: &mut Ticket, request: RetargetRequest) -> Result<()> {
        let why = request.asks.as_deref().unwrap_or_default();
        let item = self.request_attention(
            &request.caller,
            "local",
            &format!("{RETARGET_PREFIX}{}", request.id),
            &retarget_prompt(ticket, &request, why),
            &[],
        )?;
        ticket.retargeting = Some(RetargetRequest {
            waiting: Some(item.id),
            ..request
        });
        self.save_ticket(ticket)
    }

    fn retarget_job(&self, ticket: &Ticket, request: &RetargetRequest) -> Result<Job> {
        let repository = self.ticket_repository(ticket)?;
        Ok(Job {
            ticket_id: ticket.id.clone(),
            request: request.clone(),
            checkout: (&repository.path).into(),
            repository,
        })
    }

    /// Acts on the human's answer to a retarget item, and only for the item a ticket's waiting
    /// request names. Approval returns the job that moves the pull request, even of a ticket
    /// accepted or closed meanwhile, unless the pull request is no longer open; any other answer
    /// ends the request with nothing changed.
    pub(crate) fn answer_retarget(&mut self, item: &str, approved: bool) -> Result<Option<Job>> {
        let waiting = self.tickets()?.into_iter().find(|ticket| {
            (ticket.retargeting.as_ref()).is_some_and(|r| r.waiting.as_deref() == Some(item))
        });
        let Some(mut ticket) = waiting else {
            return Ok(None);
        };
        let request = ticket.retargeting.clone().context("No retarget request")?;
        let (named, base) = (named(&ticket, &request), &request.base);
        let refused = match (approved, finished_pull_request(&ticket, &request)) {
            (false, _) => Some((
                format!("The human did not approve moving {named} to {base}. Nothing changed."),
                None,
            )),
            (true, Some(finished)) => Some((
                format!(
                    "The human approved moving {named} to {base}, but the pull request {finished} before it moved. Nothing changed."
                ),
                Some((HowItEnded::Changed, format!("The pull request {finished}."))),
            )),
            (true, None) => None,
        };
        if let Some((result, how)) = refused {
            self.end_retarget(&mut ticket, &result, how)?;
            return Ok(None);
        }
        let request = RetargetRequest {
            waiting: None,
            ..request
        };
        ticket.retargeting = Some(request.clone());
        self.save_ticket(&ticket)?;
        self.retarget_job(&ticket, &request).map(Some)
    }

    /// Records a finished job: the ticket's new base and its pull request's, or why nothing
    /// changed. Returns the repository whose pull requests changed, for the PR watcher.
    pub(crate) fn record_retarget(&mut self, outcome: Outcome) -> Result<Option<String>> {
        let mut ticket = self.ticket(&outcome.ticket_id)?;
        let Some(request) = (ticket.retargeting.clone())
            .filter(|r| r.id == outcome.request_id && r.waiting.is_none())
        else {
            return Ok(None);
        };
        let named = named(&ticket, &request);
        let how = match &outcome.result {
            Moved::Done | Moved::Protected(_) => None,
            Moved::Failed(why) => Some((HowItEnded::Refused, why.clone())),
            Moved::Unfinished(why) => Some((HowItEnded::Stopped, why.clone())),
        };
        let result = match outcome.result {
            Moved::Protected(why) => {
                // The coordinator hears the outcome once the human answers.
                let asks = RetargetRequest {
                    asks: Some(why),
                    ask: Some(RetargetAsk::Protected),
                    ..request
                };
                self.ask_human(&mut ticket, asks)?;
                return Ok(None);
            }
            Moved::Failed(why) => format!(
                "Changing the base of {named} to {} failed: {why}. Nothing changed.",
                request.base
            ),
            Moved::Unfinished(why) => format!(
                "Changing the base of {named} to {} did not finish: {why}. The pull request may or may not have moved. If it did, the PR watcher makes that its base; otherwise call set_ticket_base again.",
                request.base
            ),
            Moved::Done => {
                let repository = self.ticket_repository(&ticket)?;
                stacks::move_base(&mut ticket, &repository, &request.base);
                if let Some(pr) =
                    (ticket.pull_request.as_mut()).filter(|pr| Some(pr.number) == request.number)
                {
                    pr.base = request.base.clone();
                }
                let project = self.session(&ticket.coordinator_id)?.project_id;
                let detail = format!("{}: base {}", ticket.id, request.base);
                Self::event(&self.db, &project, None, "ticket_base", &detail)?;
                let moved = match request.number {
                    Some(number) => format!(" PR #{number} now opens into {}.", request.base),
                    None => String::new(),
                };
                format!(
                    "{named} is now on {}: reviews, sizes, overlap warnings, publishes and merge_ticket measure against it, and it is not stacked.{moved}",
                    request.base
                )
            }
        };
        self.end_retarget(&mut ticket, &result, how)?;
        Ok(Some(ticket.repository_id))
    }

    /// Ends the ticket's request: sends its caller the one result message and withdraws its
    /// Inbox item if one still waits. A request whose message cannot be queued is kept.
    /// `how` it ended also reaches the human, when they approved it.
    fn end_retarget(&mut self, ticket: &mut Ticket, result: &str, how: cards::How) -> Result<()> {
        let Some(request) = ticket.retargeting.clone() else {
            return Ok(());
        };
        let approved = match &request.waiting {
            Some(item) => self.is_approved(item)?,
            // A request that asks runs only once it is approved.
            None => request.asks.is_some(),
        };
        if let Some((how, cause)) = how.filter(|_| approved) {
            let ended = cards::Ended {
                request: &request.id,
                repository: &request.repository,
                step: EndedStep::Move,
                how,
                cause: &cause,
            };
            self.tell_human_it_ended(ticket, &ended);
        }
        // Sent before the request is cleared: after a crash in between, the repeated id sends
        // nothing more.
        let id = format!("{RETARGET_PREFIX}{}", request.id);
        if let Err(error) = self.send_publish_result(&id, &request.caller, result) {
            let told = self.message_exists(&id)?;
            let nobody_to_tell = self.session(&request.caller).is_ok_and(|s| s.archived);
            if !told && !nobody_to_tell {
                return Err(error.context(format!(
                    "The result of retarget request {} could not be queued, so the request is kept",
                    request.id
                )));
            }
        }
        ticket.retargeting = None;
        if let Some(item) = &request.waiting
            && self.is_unanswered(item)?
        {
            self.resolve_attention(item, "Withdrawn: this change of base ended")?;
        }
        self.save_ticket(ticket)
    }

    /// At start: ends each request whose job was running when the host stopped, or whose
    /// answered item was never acted on. The PR watcher follows a move that reached GitHub.
    pub(crate) fn end_interrupted_retargets(&mut self) -> Result<()> {
        for mut ticket in self.tickets()? {
            let Some(request) = ticket.retargeting.clone() else {
                continue;
            };
            let interrupted = match &request.waiting {
                Some(item) => !self.is_unanswered(item)?,
                None => true,
            };
            if interrupted {
                let notice = format!(
                    "Changing the base of {} to {} was interrupted when Wiffletree stopped. If the pull request moved on GitHub, the PR watcher makes that its base; otherwise call set_ticket_base again.",
                    named(&ticket, &request),
                    request.base
                );
                let how = (HowItEnded::Stopped, cards::HOST_STOPPED.into());
                self.end_retarget(&mut ticket, &notice, Some(how))?;
            }
        }
        Ok(())
    }

    /// Ends the ticket's request that waits for the human once its pull request merged or
    /// closed, which leaves nothing to move, and withdraws its Inbox item.
    pub(crate) fn end_finished_retarget(&mut self, ticket: &mut Ticket) -> Result<()> {
        let Some(request) = ticket.retargeting.clone().filter(|r| r.waiting.is_some()) else {
            return Ok(());
        };
        let Some(finished) = finished_pull_request(ticket, &request) else {
            return Ok(());
        };
        let result = format!(
            "{} {finished} while moving it to {} waited for the human, so the request ended and its Inbox item was withdrawn. Nothing changed.",
            named(ticket, &request),
            request.base
        );
        let how = (HowItEnded::Changed, format!("The pull request {finished}."));
        self.end_retarget(ticket, &result, Some(how))
    }
}

/// What became of the pull request `request` moves, such as "was merged into release", once
/// the PR watcher last read it merged or closed.
fn finished_pull_request(ticket: &Ticket, request: &RetargetRequest) -> Option<String> {
    let pr = (ticket.pull_request.as_ref()).filter(|pr| Some(pr.number) == request.number)?;
    match pr.state {
        PrState::Open => None,
        PrState::Merged => Some(format!("was merged into {}", pr.base)),
        PrState::Closed => Some("was closed".into()),
    }
}

/// Such as `PR #180 for ticket "Space storage" (t1)`, or the ticket alone without a PR.
fn named(ticket: &Ticket, request: &RetargetRequest) -> String {
    let ticket_named = format!("ticket \"{}\" ({})", ticket.title, ticket.id);
    match request.number {
        Some(number) => format!("PR #{number} for {ticket_named}"),
        None => ticket_named,
    }
}

/// The Inbox item's text, written by the host from the stored request.
fn retarget_prompt(ticket: &Ticket, request: &RetargetRequest, why: &str) -> String {
    format!(
        "Move {} in {} from {} to {}?\nIt asks because {why}. The pull request opens into {} from then on; nothing is merged.",
        named(ticket, request),
        request.repository,
        request.from,
        request.base,
        request.base
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::publish::tests::{Fixture, Remote, fixture, git, remote, watch_open_pr};
    use std::sync::Arc;

    /// The fixture's ticket with its PR #45 open into main, and a `release` branch on GitHub.
    fn on_github() -> (Fixture, Remote) {
        let f = fixture();
        let r = remote(&f);
        git(&f.repository, &["branch", "release"]);
        let bare = r.bare.to_str().unwrap();
        git(&f.repository, &["push", "-q", bare, "release"]);
        git(&f.repository, &["branch", "-q", "-D", "release"]);
        (f, r)
    }
    fn set(f: &mut Fixture, ticket: &str, base: &str) -> Result<(Value, Option<Job>)> {
        let coordinator = f.coordinator.id.clone();
        f.host.set_ticket_base(&coordinator, ticket, base)
    }
    /// Runs the job and records it, as the service does.
    fn finish(f: &mut Fixture, r: &Remote, job: Option<Job>) {
        f.host
            .record_retarget(run(&job.unwrap(), &r.tools))
            .unwrap();
    }
    fn edits(r: &Remote) -> Vec<Vec<String>> {
        r.github.lock().unwrap().edited.clone()
    }
    pub(crate) fn results(f: &Fixture) -> Vec<String> {
        (f.host.db)
            .prepare("SELECT body FROM messages WHERE id LIKE 'retarget:%' ORDER BY sequence")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
    pub(crate) fn moved_to(base: &str) -> Vec<String> {
        let args = ["pr", "edit", "45", "--repo", "github.com/allowed-org/app"];
        (args.into_iter().chain(["--base", base]))
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn an_allowed_owners_pr_moves_to_an_unprotected_branch_without_asking() {
        let (mut f, r) = on_github();
        f.allow("allowed-org");
        watch_open_pr(&mut f, 45);
        let ticket = f.ticket.clone();
        let (status, job) = set(&mut f, &ticket, "release").unwrap();
        assert_eq!(status["status"], "setting_base");
        finish(&mut f, &r, job);
        assert_eq!(edits(&r), [moved_to("release")]);
        let moved = f.ticket();
        assert_eq!(moved.base.as_deref(), Some("release"));
        assert_eq!(moved.pull_request.as_ref().unwrap().base, "release");
        assert!(moved.retargeting.is_none());
        let base = f.host.ticket_base(&moved).unwrap();
        assert_eq!(base.measured(), "origin/release");
        // The base was fetched, so reviews can measure against it.
        git(&f.repository, &["rev-parse", "--verify", "origin/release"]);
        assert!(results(&f)[0].contains("PR #45 now opens into release"));
        let (status, job) = set(&mut f, &ticket, "release").unwrap();
        assert_eq!(status["status"], "unchanged");
        assert!(job.is_none());
    }

    #[test]
    fn a_branch_github_protects_since_the_daily_read_waits_for_the_human() {
        let (mut f, r) = on_github();
        f.allow("allowed-org");
        watch_open_pr(&mut f, 45);
        r.github.lock().unwrap().protected.push("release".into());
        let ticket = f.ticket.clone();
        let (status, job) = set(&mut f, &ticket, "release").unwrap();
        assert_eq!(
            status["status"], "setting_base",
            "the daily read says unprotected"
        );
        finish(&mut f, &r, job);
        assert!(edits(&r).is_empty(), "nothing was moved");
        assert!(
            results(&f).is_empty(),
            "the coordinator hears once the human answers"
        );
        let items = f.open_items();
        assert!(items[0].is_retarget());
        assert!(
            (items[0].prompt).contains("GitHub branch protection protects it"),
            "{}",
            items[0].prompt
        );
        // Approved, the move runs without reading again.
        let job = f.host.answer_retarget(&items[0].id, true).unwrap();
        finish(&mut f, &r, job);
        assert_eq!(edits(&r), [moved_to("release")]);
        assert_eq!(f.ticket().base.as_deref(), Some("release"));
    }

    #[test]
    fn moving_a_pr_into_a_protected_branch_waits_for_the_human() {
        let (mut f, r) = on_github();
        f.allow("allowed-org");
        watch_open_pr(&mut f, 45);
        let ticket = f.ticket.clone();
        let (_, job) = set(&mut f, &ticket, "release").unwrap();
        finish(&mut f, &r, job);
        // Back into main, the repository's base, which Wiffletree protects.
        let ask = |f: &mut Fixture| {
            let (status, job) = set(f, &ticket, "main").unwrap();
            assert_eq!(status["status"], "waiting_for_human");
            assert!(
                status["reason"]
                    .as_str()
                    .unwrap()
                    .contains("main is protected")
            );
            assert!(job.is_none());
            let items = f.open_items();
            assert!(items[0].is_retarget() && items[0].is_permission());
            assert!(items[0].prompt.contains("from release to main"));
            items[0].id.clone()
        };
        let item = ask(&mut f);
        let refused = set(&mut f, &ticket, "main").unwrap_err();
        assert!(format!("{refused:#}").contains("waits for the human"));
        assert!(f.host.answer_retarget(&item, false).unwrap().is_none());
        assert_eq!(f.ticket().base.as_deref(), Some("release"));
        assert!(results(&f).last().unwrap().contains("did not approve"));
        assert_eq!(edits(&r).len(), 1, "nothing was moved");

        let item = ask(&mut f);
        let job = f.host.answer_retarget(&item, true).unwrap();
        finish(&mut f, &r, job);
        assert_eq!(edits(&r).last().unwrap(), &moved_to("main"));
        let moved = f.ticket();
        assert_eq!(moved.base, None);
        assert_eq!(moved.pull_request.unwrap().base, "main");
    }

    #[test]
    fn a_ticket_without_a_pr_is_unstacked_without_asking_and_only_its_coordinator_moves_it() {
        let (mut f, r) = on_github();
        let repository = f.ticket().repository_id;
        let coordinator = f.coordinator.id.clone();
        let child = (f.host)
            .create_stacked_ticket(&coordinator, &repository, "Child", "Do", Some(&f.ticket))
            .unwrap();
        let implementer = f.implementer.id.clone();
        let refused = f.host.set_ticket_base(&implementer, &child.id, "release");
        assert!(format!("{:#}", refused.unwrap_err()).contains("Only the project coordinator"));
        // Nothing reaches GitHub, so a repository that asks before publishing does not ask.
        let (status, job) = set(&mut f, &child.id, "release").unwrap();
        assert_eq!(status["status"], "setting_base");
        finish(&mut f, &r, job);
        let moved = f.host.ticket(&child.id).unwrap();
        assert_eq!(
            (moved.stacked_on, moved.base.as_deref()),
            (None, Some("release"))
        );
        assert!(edits(&r).is_empty());

        // A branch that is not on origin changes nothing.
        let (_, job) = set(&mut f, &child.id, "missing").unwrap();
        finish(&mut f, &r, job);
        assert_eq!(
            f.host.ticket(&child.id).unwrap().base.as_deref(),
            Some("release")
        );
        assert!(results(&f).last().unwrap().contains("Nothing changed"));
    }

    #[test]
    fn a_pr_in_a_repository_that_asks_before_publishing_waits_for_the_human() {
        let (mut f, _) = on_github();
        watch_open_pr(&mut f, 45);
        let ticket = f.ticket.clone();
        let (status, job) = set(&mut f, &ticket, "release").unwrap();
        assert_eq!(status["status"], "waiting_for_human");
        assert!(
            status["reason"]
                .as_str()
                .unwrap()
                .contains("not an allowed owner")
        );
        assert!(job.is_none());
    }

    /// A Git whose fetch of any base succeeds and a `gh` that records each `pr edit`, so a move
    /// runs without a remote.
    pub(crate) fn offline() -> (Tools, Arc<std::sync::Mutex<Vec<Vec<String>>>>) {
        use crate::publish::tests::exit;
        let edited = Arc::new(std::sync::Mutex::new(vec![]));
        let recorded = edited.clone();
        let gh = move |_: &Path, args: &[&str]| {
            assert_eq!(args[..2], ["pr", "edit"], "a move runs no other gh command");
            (recorded.lock().unwrap()).push(args.iter().map(|a| (*a).to_owned()).collect());
            Ok(runtime::GhAnswer {
                status: exit(0),
                output: String::new(),
                error: String::new(),
            })
        };
        let git = |_: &Path, args: &[&str]| {
            assert_eq!(args[0], "fetch", "a move runs no other git command");
            Ok(runtime::GitAnswer {
                status: exit(0),
                output: String::new(),
                error: String::new(),
            })
        };
        let tools = Tools {
            gh: Arc::new(gh),
            git: Arc::new(git),
        };
        (tools, edited)
    }
    /// The fixture's PR #45, stacked into `parent`, and the coordinator's move of it to main,
    /// which Wiffletree protects, waiting for the human. Returns the Inbox item.
    pub(crate) fn asked_to_main(f: &mut Fixture) -> String {
        f.allow("allowed-org");
        watch_open_pr(f, 45);
        let mut ticket = f.ticket();
        (ticket.pull_request.as_mut().unwrap()).base = "parent".into();
        f.host.save_ticket(&ticket).unwrap();
        let (status, job) = set(f, &ticket.id, "main").unwrap();
        assert_eq!(status["status"], "waiting_for_human");
        assert!(job.is_none());
        let items = f.open_items();
        assert!(items[0].is_retarget());
        items[0].id.clone()
    }

    #[test]
    fn approving_moves_the_pr_even_once_its_ticket_was_accepted_or_closed() {
        for state in [TicketState::Accepted, TicketState::Closed] {
            let mut f = fixture();
            let item = asked_to_main(&mut f);
            let mut ticket = f.ticket();
            ticket.state = state;
            f.host.save_ticket(&ticket).unwrap();

            let job = f.host.answer_retarget(&item, true).unwrap();
            let (tools, edited) = offline();
            f.host.record_retarget(run(&job.unwrap(), &tools)).unwrap();
            assert_eq!(*edited.lock().unwrap(), [moved_to("main")], "{state}");
            assert_eq!(f.ticket().pull_request.unwrap().base, "main");
            assert!(f.ticket().retargeting.is_none());
            assert!(results(&f)[0].contains("PR #45 now opens into main"));
        }
    }

    #[test]
    fn approving_a_pr_that_merged_meanwhile_says_so_and_moves_nothing() {
        let mut f = fixture();
        let item = asked_to_main(&mut f);
        let mut ticket = f.ticket();
        (ticket.pull_request.as_mut().unwrap()).state = PrState::Merged;
        f.host.save_ticket(&ticket).unwrap();

        assert!(f.host.answer_retarget(&item, true).unwrap().is_none());
        assert!(f.ticket().retargeting.is_none());
        assert_eq!(
            results(&f),
            [format!(
                "The human approved moving PR #45 for ticket \"Fix contrast\" ({}) to main, but the pull request was merged into parent before it moved. Nothing changed.",
                f.ticket
            )]
        );
    }

    /// The notes that an approved move did not happen, as their ask and why.
    fn notes(f: &Fixture) -> Vec<(String, String)> {
        (f.open_items().into_iter())
            .filter(|item| item.operation_id.starts_with(APPROVAL_ENDED))
            .filter_map(|item| Some((item.card.as_ref()?.ask.clone(), item.card?.why?)))
            .collect()
    }
    fn approve(f: &mut Fixture, item: &str) -> Option<Job> {
        f.host.resolve_attention(item, "approved").unwrap();
        f.host.answer_retarget(item, true).unwrap()
    }

    /// The agent hears what the note says: that nothing changed, or that it may have.
    fn told_as_the_note(f: &Fixture, unknown: bool) {
        let told = results(f).pop().unwrap();
        assert_eq!(
            told.contains("may or may not have moved"),
            unknown,
            "{told}"
        );
        assert_eq!(told.contains("Nothing changed."), !unknown, "{told}");
    }

    #[test]
    fn each_end_of_an_approved_move_tells_the_human_what_happened() {
        let nothing = "Nothing was moved in allowed-org/app";
        let unknown = "It isn’t known whether anything was moved in allowed-org/app";
        // `gh` refused it, could not start, and was stopped at its deadline.
        for (end, ask, why) in [
            ("refused", nothing, "Git or GitHub refused it"),
            ("never started", nothing, "Git or GitHub refused it"),
            ("late", unknown, "it was stopped"),
        ] {
            let mut f = fixture();
            let item = asked_to_main(&mut f);
            let job = approve(&mut f, &item).unwrap();
            let (mut tools, _) = offline();
            tools.gh = Arc::new(move |_, args| match end {
                "never started" => runtime::gh_answer(Path::new("/nonexistent"), args),
                "refused" => Ok(runtime::GhAnswer {
                    status: crate::publish::tests::exit(1),
                    output: String::new(),
                    error: "no".into(),
                }),
                _ => bail!("gh could not run: Git query timed out"),
            });
            f.host.record_retarget(run(&job, &tools)).unwrap();
            let notes = notes(&f);
            assert_eq!(notes.len(), 1, "{notes:?}");
            assert!(notes[0].0 == ask && notes[0].1.contains(why), "{notes:?}");
            told_as_the_note(&f, ask == unknown);
        }
        // The job stopped, and the pull request merged before it moved.
        let mut f = fixture();
        let item = asked_to_main(&mut f);
        let mut job = approve(&mut f, &item).unwrap();
        f.host.record_retarget(stopped(&job)).unwrap();
        assert_eq!(notes(&f)[0].0, unknown);
        told_as_the_note(&f, true);
        job.request.number = None;
        assert!(matches!(stopped(&job).result, Moved::Failed(_)));
        let mut f = fixture();
        let item = asked_to_main(&mut f);
        let mut ticket = f.ticket();
        ticket.pull_request.as_mut().unwrap().state = PrState::Merged;
        f.host.save_ticket(&ticket).unwrap();
        assert!(approve(&mut f, &item).is_none());
        let notes = notes(&f);
        assert!(
            notes[0].0 == nothing && notes[0].1.contains("it changed before"),
            "{notes:?}"
        );
    }

    #[test]
    fn a_move_that_happened_was_denied_or_never_asked_leaves_no_note() {
        let mut f = fixture();
        let item = asked_to_main(&mut f);
        let job = approve(&mut f, &item).unwrap();
        f.host.record_retarget(run(&job, &offline().0)).unwrap();
        assert!(notes(&f).is_empty());
        let mut f = fixture();
        let item = asked_to_main(&mut f);
        f.host.resolve_attention(&item, "denied").unwrap();
        assert!(f.host.answer_retarget(&item, false).unwrap().is_none());
        assert!(notes(&f).is_empty());
        // It failed, and nobody had approved it.
        let mut f = fixture();
        f.allow("allowed-org");
        watch_open_pr(&mut f, 45);
        let ticket = f.ticket.clone();
        let (_, job) = set(&mut f, &ticket, "release").unwrap();
        f.host.record_retarget(stopped(&job.unwrap())).unwrap();
        assert!(notes(&f).is_empty());
        // A restart once it was answered, or while the approved move ran.
        for (answer, acted, told) in [
            ("approved", false, 1),
            ("denied", false, 0),
            ("approved", true, 1),
        ] {
            let mut f = fixture();
            let item = asked_to_main(&mut f);
            f.host.resolve_attention(&item, answer).unwrap();
            if acted {
                f.host.answer_retarget(&item, true).unwrap().unwrap();
            }
            let f = crate::publish::tests::restart(f);
            assert_eq!(notes(&f).len(), told, "{answer}, acted: {acted}");
        }
    }

    #[test]
    fn a_moves_card_says_why_it_asks_and_follows_what_protects_the_base() {
        let card = |f: &Fixture| *f.host.snapshot().unwrap().attention.remove(0).card.unwrap();
        let why = |f: &Fixture| card(f).why.unwrap_or_default();
        let mut f = fixture();
        asked_to_main(&mut f);
        assert_eq!(why(&f), "main is protected: it’s this repository’s base.");
        let afterwards = "main is protected, so afterwards only you can merge #45.";
        assert!(
            serde_json::to_string(&card(&f))
                .unwrap()
                .contains(afterwards)
        );
        // Not allowed, and the Publishing Behavior.
        let mut f = fixture();
        watch_open_pr(&mut f, 45);
        let ticket = f.ticket.clone();
        set(&mut f, &ticket, "release").unwrap();
        let read = card(&f);
        assert_eq!(
            read.why.as_deref(),
            Some("allowed-org isn’t an owner you let Wiffletree publish to without asking.")
        );
        // The base became protected: the card says so, and the one read before is refused.
        let repository = f.ticket().repository_id;
        (f.host)
            .set_protected_branch(&repository, "release", true)
            .unwrap();
        assert!(
            serde_json::to_string(&card(&f))
                .unwrap()
                .contains("release is protected, so afterwards only you can merge #45.")
        );
        let id = f.open_items().remove(0).id;
        let answer = |revision: String| Command::ResolveAttention {
            id: id.clone(),
            answer: "approved".into(),
            revision: Some(revision),
        };
        assert!(f.host.execute(answer(read.revision)).is_err());
        let now = card(&f).revision;
        f.host.execute(answer(now)).unwrap();
        // GitHub protects it since the daily read.
        let mut f = fixture();
        f.allow("allowed-org");
        watch_open_pr(&mut f, 45);
        let ticket = f.ticket.clone();
        let (_, job) = set(&mut f, &ticket, "release").unwrap();
        let outcome = Outcome {
            ticket_id: ticket,
            request_id: job.unwrap().request.id,
            result: Moved::Protected("release is protected: a GitHub ruleset protects it".into()),
        };
        f.host.record_retarget(outcome).unwrap();
        assert_eq!(
            why(&f),
            "release is protected: a GitHub ruleset protects it."
        );
    }

    #[test]
    fn a_moves_card_says_always_ask_first_only_while_it_is_set() {
        use workspace_core::cascade::{LayerValues, Scope};
        let mut f = fixture();
        f.allow("allowed-org");
        watch_open_pr(&mut f, 45);
        let always = |f: &mut Fixture, always: bool| {
            let set = [(behaviors::PUBLISHING.into(), behaviors::ALWAYS_ASK.into())];
            let behaviors = match always {
                true => set.into(),
                false => Default::default(),
            };
            let values = LayerValues {
                behaviors,
                additions: String::new(),
            };
            f.host.set_layer_values(&Scope::Workspace, values).unwrap();
        };
        always(&mut f, true);
        let ticket = f.ticket.clone();
        super::tests::set(&mut f, &ticket, "release").unwrap();
        let card = |f: &Fixture| *f.host.snapshot().unwrap().attention.remove(0).card.unwrap();
        let read = card(&f);
        assert_eq!(
            read.why.as_deref(),
            Some("Publishing is set to “Always ask first” here.")
        );
        always(&mut f, false);
        assert_eq!(card(&f).why, None);
        assert_ne!(card(&f).revision, read.revision);
        always(&mut f, true);
        assert_eq!(card(&f), read);
    }

    #[test]
    fn a_pr_that_merges_while_its_move_waits_withdraws_the_inbox_item() {
        let mut f = fixture();
        let item = asked_to_main(&mut f);
        let ticket = f.ticket();
        let merged = PullRequest {
            state: PrState::Merged,
            ..ticket.pull_request.clone().unwrap()
        };
        let read = crate::pr_watch::tests::found(&ticket, merged);
        (f.host
            .record_pull_requests(&ticket.repository_id, &read, 0, 0))
        .unwrap();

        assert!(f.open_items().is_empty(), "the item is withdrawn");
        assert!(f.ticket().retargeting.is_none());
        assert!(
            results(&f)[0].contains("was merged into parent while moving it to main waited"),
            "{:?}",
            results(&f)
        );
        // An answer to the withdrawn item changes nothing.
        assert!(f.host.answer_retarget(&item, true).unwrap().is_none());
    }

    #[test]
    fn a_withdrawal_that_fails_still_lets_the_watcher_record_the_merge() {
        let mut f = fixture();
        asked_to_main(&mut f);
        // Its result cannot be sent to a caller that does not exist, so the withdrawal fails.
        let mut ticket = f.ticket();
        (ticket.retargeting.as_mut().unwrap()).caller = "gone".into();
        f.host.save_ticket(&ticket).unwrap();
        let merged = PullRequest {
            state: PrState::Merged,
            ..ticket.pull_request.clone().unwrap()
        };
        let read = crate::pr_watch::tests::found(&ticket, merged);

        let recorded = f
            .host
            .record_pull_requests(&ticket.repository_id, &read, 0, 0);
        assert!(recorded.unwrap(), "the pass records the merge");
        let ticket = f.ticket();
        assert_eq!(ticket.pull_request.unwrap().state, PrState::Merged);
        assert!(
            ticket.retargeting.is_some(),
            "kept for the next pass to withdraw"
        );
        let merged_notice = format!("{PR_NOTICE_PREFIX}{}:merged:45", f.ticket);
        assert!(f.host.message_exists(&merged_notice).unwrap());
    }
}
