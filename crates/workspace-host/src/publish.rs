//! Publishing a ticket: the host itself pushes the ticket's branch and opens its pull request,
//! after checking the review, the branch and the repository's owner, and asks the human in the
//! Inbox wherever the rules require. Local checks run on the host thread; the network steps run
//! off it. Nothing here approves, merges, closes or comments on a pull request.
use crate::*;
use std::sync::Arc;
use workspace_core::{EndedStep, HowItEnded};

/// A command run in a folder with an argument list, never through a shell.
pub(crate) type Tool<Answer> = Arc<dyn Fn(&Path, &[&str]) -> Result<Answer> + Send + Sync>;
pub(crate) type GitTool = Tool<runtime::GitAnswer>;
/// `gh`, and Git's commands that reach the network, as a step runs them.
#[derive(Clone)]
pub(crate) struct Tools {
    pub gh: Tool<runtime::GhAnswer>,
    /// `git ls-remote` and `git push`, the PR keeper's read-only `git fetch` and the
    /// fast-forward it takes adopted commits in with, and sync's Git in its clones.
    pub git: GitTool,
}
impl Default for Tools {
    fn default() -> Self {
        Self {
            gh: Arc::new(runtime::gh_answer),
            // A push runs hooks, and sync's clone, fetch and access check wait on GitHub:
            // minutes each.
            git: Arc::new(|path, args| match subcommand(args) {
                "push" | "clone" | "fetch" | "ls-remote" => runtime::git_push(path, args),
                _ => runtime::git_answer(path, args),
            }),
        }
    }
}

/// Git's command in `args`, after any `-c name=value` options before it.
pub(crate) fn subcommand<'a>(args: &[&'a str]) -> &'a str {
    let mut args = args.iter();
    while let Some(&arg) = args.next() {
        match arg {
            "-c" => _ = args.next(),
            command => return command,
        }
    }
    ""
}

/// How a step ended, reported back to the host thread.
pub(crate) struct Outcome {
    pub ticket_id: String,
    pub request_id: String,
    /// GitHub's answer for the repository, read before the step, when it gave one.
    pub github: Option<repositories::GitHubRead>,
    pub result: StepResult,
}
pub(crate) enum StepResult {
    /// GitHub's branch is at the request's commit; `already` when it was there before.
    Pushed { already: bool },
    /// The pull request's URL.
    Opened(String),
    /// The open pull request's title or description was changed.
    Edited,
    /// GitHub reports the repository under another owner or name, or as a fork when it was
    /// not: nothing was sent.
    Moved(String),
    /// What no longer matched the request when the step was about to send: nothing was sent.
    Changed(String),
    /// Whether the step reached GitHub is not known, and why, such as that its command was
    /// stopped at its deadline.
    Unfinished(String),
    /// Why the step sent nothing.
    Failed(String),
}

/// GitHub's limit for a pull request's title.
const TITLE_CHARS: usize = 256;

/// One step of a request, with everything it needs off the host thread.
#[derive(Debug)]
pub(crate) struct Job {
    pub ticket_id: String,
    pub request: PublishRequest,
    pub worktree: PathBuf,
    /// The store's database, read again on the step's own thread before it sends anything.
    pub store: PathBuf,
    /// The repository as stored, to confirm with GitHub before anything is sent.
    pub repository: Repository,
    /// The commit the host last pushed to the ticket's branch.
    pub pushed: Option<String>,
    /// The push may only fast-forward GitHub's branch, as for the keeper's fix of failed
    /// checks, which adds commits on top of the PR's head.
    pub fast_forward: bool,
}

/// What a publish of the ticket would send now, read from its worktree and its repository.
#[derive(Clone)]
pub(crate) struct Checked {
    size: Option<(String, Option<CommitCounts>)>,
    repository: Repository,
    /// What the commit was built on, which its size is measured against.
    built_on: String,
    /// GitHub's `owner/name`, or the URL's until GitHub has answered.
    name: String,
    push_url: String,
    branch: String,
    base: String,
    commit: String,
    /// The latest verification cycle and how it ended.
    cycle: u32,
    outcome: VerificationOutcome,
    /// The waiver and the commits past the verified one it names, when there are any.
    waived: Option<CommitWaiver>,
    /// Why the human decides, in the caller's words, after a blocked review without a waiver.
    reason: Option<CallerReason>,
    /// The commits past the verified one, also when no waiver covers them any more.
    unreviewed: Vec<String>,
}

/// Whether `commit` contains `older`. A commit this repository does not have is not contained.
pub(crate) fn is_ancestor(worktree: &Path, older: &str, commit: &str) -> bool {
    runtime::git_answer(worktree, &["merge-base", "--is-ancestor", older, commit])
        .is_ok_and(|answer| answer.status.success())
}

/// The commit's size against the older commit GitHub already has from the host, or else against
/// `base`, what it was built on: such as "2 commits · 3 files changed, 41 insertions(+), 7 deletions(-)".
/// Its numbers come beside the text, so that nothing reads them out of it; they are only for
/// the card, so a list of files over `bound` bytes, or that fails, leaves them out.
pub(crate) fn commit_size(
    worktree: &Path,
    base: &str,
    pushed: Option<&str>,
    commit: &str,
    bound: u64,
) -> Result<(String, Option<CommitCounts>)> {
    let earlier = |pushed: &&str| *pushed != commit && is_ancestor(worktree, pushed, commit);
    let earlier = pushed.filter(earlier);
    let from = match earlier {
        Some(pushed) => pushed.to_owned(),
        None => worktrees::merge_base(worktree, base, commit)?,
    };
    let count = runtime::git_output(
        worktree,
        &["rev-list", "--count", &format!("{from}..{commit}")],
    )?;
    let commits = match count.trim() {
        "1" => "1 commit".to_owned(),
        count => format!("{count} commits"),
    };
    let size = format!(
        "{commits} · {}",
        worktrees::shortstat(worktree, &from, commit)?
    );
    // Each line is "added<TAB>removed<TAB>path"; a binary file has "-" for both.
    let files =
        runtime::git_output_within(worktree, &["diff", "--numstat", &from, commit], bound).ok();
    let counts = files.and_then(|files| {
        let lines = |column: usize| {
            (files.lines())
                .filter_map(|line| line.split('\t').nth(column)?.parse::<usize>().ok())
                .sum()
        };
        Some(CommitCounts {
            commits: count.trim().parse().ok()?,
            files: files.lines().count(),
            insertions: lines(0),
            deletions: lines(1),
            since_push: earlier.is_some(),
        })
    });
    Ok((size, counts))
}

/// Git rewrites a URL given on the command line through `url.*.insteadOf` and
/// `url.*.pushInsteadOf`, as it already did for the URL `origin` reports. A URL some rule still
/// matches would be rewritten once more, to a destination nobody checked.
pub(crate) fn ensure_not_rewritten(repository: &Path, push_url: &str) -> Result<()> {
    let rules = runtime::git_answer(
        repository,
        &[
            "config",
            "-z",
            "--get-regexp",
            r"^url\..*\.(push)?insteadof$",
        ],
    )?;
    // Each entry is its key, a newline and its value.
    let rewritten = rules
        .output
        .split('\0')
        .filter_map(|entry| entry.split_once('\n'))
        .any(|(_, prefix)| push_url.starts_with(prefix));
    ensure!(
        !rewritten,
        "Git's url.*.insteadOf settings would rewrite origin's push URL {push_url} again; nothing was pushed"
    );
    Ok(())
}

/// Runs one step off the host thread. First GitHub's current answer for the repository: a
/// transferred repository keeps answering, and accepting pushes, at its old URL, and an
/// unconfirmed destination is never sent to.
pub(crate) fn run(job: &Job, tools: &Tools) -> Outcome {
    let input = repositories::GitHubInput {
        id: job.repository.id.clone(),
        path: job.repository.path.clone().into(),
        github: None,
    };
    let mut reading =
        repositories::read_github(&[input], now(), |path, args| (tools.gh)(path, args));
    let read = reading.repositories.pop();
    let github = read.as_ref().and_then(|read| read.github.as_ref());
    let result = match github.and_then(|github| github.facts.as_ref()) {
        None => StepResult::Failed(format!(
            "GitHub could not confirm the repository: {}",
            reading
                .error
                .or_else(|| github.and_then(|github| github.problem.clone()))
                .unwrap_or_else(|| "origin no longer names one GitHub repository".into())
        )),
        Some(facts) => match moved(job, facts) {
            Some(moved) => StepResult::Moved(moved),
            None => match job.request.step {
                PublishStep::Push => push(job, tools),
                PublishStep::OpenPullRequest => open_pull_request(job, tools),
                PublishStep::EditPullRequest => edit_pull_request(job, tools),
            },
        },
    };
    Outcome {
        ticket_id: job.ticket_id.clone(),
        request_id: job.request.id.clone(),
        // An answer without facts would erase the ones stored.
        github: read.filter(|read| read.github.as_ref().is_some_and(|g| g.facts.is_some())),
        result,
    }
}

/// How GitHub's answer differs from what the request was decided on, if it does.
fn moved(job: &Job, facts: &GitHubFacts) -> Option<String> {
    let request = &job.request;
    if !facts
        .name_with_owner
        .eq_ignore_ascii_case(&request.repository)
    {
        return Some(format!(
            "GitHub now reports {} as {}",
            request.repository, facts.name_with_owner
        ));
    }
    let decided = job.repository.github.as_ref()?.facts.as_ref()?;
    (decided.fork != facts.fork).then(|| {
        let now = if facts.fork { "a fork" } else { "not a fork" };
        format!("GitHub now reports {} as {now}", request.repository)
    })
}

/// GitHub's branch for the request, as a push must treat it.
enum RemoteBranch {
    /// Already at the request's commit.
    Current,
    /// Absent, or behind the commit: an ordinary push.
    Behind,
    /// At this commit, which the host may replace: the one it last pushed, or one that was once
    /// this branch's tip here.
    Replaceable(String),
}

/// Reads GitHub's branch from the request's push URL. A head the host did not push and this
/// branch never had is an error: it is never overwritten.
fn remote_branch(job: &Job, tools: &Tools) -> Result<RemoteBranch> {
    let request = &job.request;
    let reference = format!("refs/heads/{}", request.branch);
    let listed = (tools.git)(&job.worktree, &["ls-remote", &request.push_url, &reference])?;
    ensure!(
        listed.status.success(),
        "GitHub's {} could not be read{}",
        request.branch,
        listed.reason()
    );
    let head = listed
        .output
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(_, name)| *name == reference)
        .map(|(head, _)| head);
    Ok(match head {
        Some(head) if head == request.commit => RemoteBranch::Current,
        Some(head) if is_ancestor(&job.worktree, head, &request.commit) => RemoteBranch::Behind,
        Some(_) if job.fast_forward => bail!(
            "GitHub's {} is not part of the fix, which is pushed only as a fast-forward",
            request.branch
        ),
        Some(head)
            if job.pushed.as_deref() == Some(head)
                || was_branch_tip(&job.worktree, &reference, head) =>
        {
            RemoteBranch::Replaceable(head.to_owned())
        }
        Some(_) => bail!(
            "GitHub's {} has commits Wiffletree did not push; fetch them and verify again",
            request.branch
        ),
        None => RemoteBranch::Behind,
    })
}

/// Pushes the request's commit to its branch at the request's push URL. One explicit refspec to
/// one URL, so no remote's settings, tags or submodules ride along. The local checks are made
/// once more just before Git sends.
fn push(job: &Job, tools: &Tools) -> StepResult {
    let request = &job.request;
    let reference = format!("refs/heads/{}", request.branch);
    let lease = match remote_branch(job, tools) {
        Ok(RemoteBranch::Current) => return StepResult::Pushed { already: true },
        Ok(RemoteBranch::Behind) => None,
        Ok(RemoteBranch::Replaceable(head)) => {
            Some(format!("--force-with-lease={reference}:{head}"))
        }
        Err(error) => return StepResult::Failed(format!("{error:#}")),
    };
    if let Err(changed) = recheck_stored(job) {
        return StepResult::Changed(format!("{changed:#}"));
    }
    let refspec = format!("{}:{reference}", request.commit);
    let mut args = vec!["push", "--no-follow-tags", "--recurse-submodules=no"];
    args.extend(lease.as_deref());
    args.extend([request.push_url.as_str(), refspec.as_str()]);
    match (tools.git)(&job.worktree, &args) {
        Ok(pushed) if pushed.status.success() => StepResult::Pushed { already: false },
        Ok(pushed) => StepResult::Failed(format!("git push failed{}", pushed.reason())),
        Err(error) => unanswered(request, &error),
    }
}

/// The checks of `check` once more, on the step's own thread and just before it sends: against
/// the ticket and repository as the store has them now, and the worktree as it is now. GitHub's
/// answer took time, and the ticket, its review or its worktree may have changed meanwhile.
fn recheck_stored(job: &Job) -> Result<()> {
    let store =
        Connection::open_with_flags(&job.store, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    store.busy_timeout(std::time::Duration::from_secs(2))?;
    let ticket: Ticket = store
        .query_row(
            "SELECT data FROM tickets WHERE id=?1",
            [&job.ticket_id],
            |r| decode(r, 0),
        )
        .context("Ticket not found")?;
    let running = ticket
        .publishing
        .as_ref()
        .is_some_and(|request| request.id == job.request.id && request.waiting.is_none());
    ensure!(
        running,
        "This publish request is no longer the ticket's running one"
    );
    let repository: Repository = store
        .query_row(
            "SELECT data FROM repositories WHERE id=?1",
            [&ticket.repository_id],
            |r| decode(r, 0),
        )
        .context("Repository not found")?;
    let parent: Option<Ticket> = match &ticket.stacked_on {
        Some(id) => Some(
            store
                .query_row("SELECT data FROM tickets WHERE id=?1", [id], |r| {
                    decode(r, 0)
                })
                .context("The parent ticket was not found")?,
        ),
        None => None,
    };
    // A merged parent's landing may be up the stack, among the other tickets.
    let tickets: Vec<Ticket> = match &parent {
        Some(parent) if parent.ended_pull_request().is_some() => {
            let mut rows = store.prepare("SELECT data FROM tickets")?;
            let tickets = rows.query_map([], |r| decode(r, 0))?;
            tickets.collect::<rusqlite::Result<_>>()?
        }
        _ => vec![],
    };
    let base = stacks::Base::of(&ticket, &repository, parent.as_ref(), &tickets);
    recheck(&ticket, repository, &base, &job.request).map(drop)
}

/// Whether `commit` was once the branch's tip in this repository, as its reflog records. A
/// branch an agent's shell pushed before the host published tickets is adopted this way.
fn was_branch_tip(worktree: &Path, reference: &str, commit: &str) -> bool {
    runtime::git_output(worktree, &["log", "-g", "--format=%H", reference])
        .is_ok_and(|tips| tips.lines().any(|tip| tip == commit))
}

/// Opens the pull request with every value from the frozen request, as an argument list.
fn open_pull_request(job: &Job, tools: &Tools) -> StepResult {
    let request = &job.request;
    if let Err(changed) = recheck_stored(job) {
        return StepResult::Changed(format!("{changed:#}"));
    }
    // The host is named, so `GH_HOST` cannot open the pull request on another GitHub.
    let repository = format!("{}/{}", repositories::GITHUB_HOST, request.repository);
    let answer = (tools.gh)(
        &job.worktree,
        &[
            "pr",
            "create",
            "--repo",
            &repository,
            "--head",
            &request.branch,
            "--base",
            &request.base,
            "--title",
            request.title.as_deref().unwrap_or_default(),
            "--body",
            request.body.as_deref().unwrap_or_default(),
        ],
    );
    match answer {
        Ok(answer) if answer.status.success() => {
            let url = answer
                .output
                .lines()
                .map(str::trim)
                .rfind(|line| line.starts_with("https://"));
            match url {
                Some(url) => StepResult::Opened(url.to_owned()),
                // It succeeded, so it may have opened one.
                None => StepResult::Unfinished(format!(
                    "{} printed no pull request URL",
                    doing(request)
                )),
            }
        }
        Ok(answer) => StepResult::Failed(format!("gh pr create failed: {}", answer.error)),
        Err(error) => unanswered(request, &error),
    }
}

/// Changes the open pull request's title, description, base or several, as the frozen request
/// gives them.
fn edit_pull_request(job: &Job, tools: &Tools) -> StepResult {
    let request = &job.request;
    if let Err(changed) = recheck_stored(job) {
        return StepResult::Changed(format!("{changed:#}"));
    }
    let repository = format!("{}/{}", repositories::GITHUB_HOST, request.repository);
    let number = request.edits.unwrap_or_default().to_string();
    let mut args = vec!["pr", "edit", &number, "--repo", &repository];
    if request.retargets {
        args.extend(["--base", &request.base]);
    }
    if let Some(title) = &request.title {
        args.extend(["--title", title]);
    }
    if let Some(body) = &request.body {
        args.extend(["--body", body]);
    }
    match (tools.gh)(&job.worktree, &args) {
        Ok(answer) if answer.status.success() => StepResult::Edited,
        Ok(answer) => StepResult::Failed(format!("gh pr edit failed: {}", answer.error)),
        Err(error) => unanswered(request, &error),
    }
}

/// Refuses a pull request title GitHub would not take, or a description over the message bound.
pub(crate) fn pull_request_words(title: Option<&str>, body: Option<&str>) -> Result<()> {
    if let Some(title) = title {
        ensure!(
            !title.trim().is_empty()
                && title.chars().count() <= TITLE_CHARS
                && !title.chars().any(breaks_or_hides),
            "Give the pull request a one-line title of at most {TITLE_CHARS} characters, with no invisible or direction characters"
        );
    }
    if let Some(body) = body {
        text(body, MAX_TEXT_BYTES)?;
    }
    Ok(())
}

pub(crate) fn check_with_size(
    ticket: &Ticket,
    repository: Repository,
    base: &stacks::Base,
    waived: Option<&str>,
) -> Result<Checked> {
    let mut checked = check(ticket, repository, base, waived)?;
    checked.size = Some(commit_size(
        Path::new(&ticket.worktree),
        &checked.built_on,
        ticket.pushed.as_deref(),
        &checked.commit,
        runtime::OUTPUT_BOUND,
    )?);
    Ok(checked)
}
impl Host {
    /// The branch the guard lets a session's shell push: an implementer's own ticket branch,
    /// when it is not protected, the human allowed the repository's owner (see `guard`) and
    /// the ticket has no open pull request, which a push would update with unreviewed commits.
    pub(crate) fn push_branch(
        &self,
        session: &Session,
        ticket: Option<&str>,
    ) -> Result<Option<String>> {
        let Some(ticket) = ticket.filter(|_| session.role == Role::Implementer) else {
            return Ok(None);
        };
        let ticket = self.ticket(ticket)?;
        let repository = self.ticket_repository(&ticket)?;
        // An attempt's implementer pushes its attempt's branch.
        let branch = (ticket.open_attempts())
            .find(|a| a.implementer.as_deref() == Some(&session.id))
            .map_or(ticket.branch.clone(), |a| a.branch.clone());
        let may_push = ticket.open_pull_request().is_none()
            && is_allowed(&repository, &self.settings().allowed_owners)
            && !ProtectedBranches::of(&repository).protects(&branch);
        Ok(may_push.then_some(branch))
    }
    fn check_publish(
        &self,
        ticket: &Ticket,
        repository: Repository,
        waived: Option<&str>,
    ) -> Result<Checked> {
        let base = self.ticket_base(ticket)?;
        let waived = self.unreviewed_waiver(ticket, waived.or(ticket.waiver.as_deref()));
        match &self.checked_publish {
            Some(checked) => checked.get(ticket, &repository, &base, waived),
            None => check(ticket, repository, &base, waived),
        }
    }
    fn recheck_publish(
        &self,
        ticket: &Ticket,
        repository: Repository,
        request: &PublishRequest,
    ) -> Result<Repository> {
        let waived = request.waived.as_ref().map(|w| w.reason.as_str());
        recheck_checked(self.check_publish(ticket, repository, waived)?, request)
    }
    pub(crate) fn publish_inputs(
        &self,
        caller: &str,
        ticket_id: &str,
        title: Option<&str>,
        body: Option<&str>,
        waives: bool,
    ) -> Result<Ticket> {
        let ticket = self.ticket(ticket_id)?;
        let session = self.session(caller)?;
        let implements = session.role == Role::Implementer
            && self.session_runtime(caller)?.ticket_id.as_deref() == Some(ticket_id);
        let coordinates =
            session.role == Role::ProjectOrchestrator && ticket.coordinator_id == caller;
        ensure!(
            implements || coordinates,
            "Only the ticket's coordinator or its implementer publishes it"
        );
        ensure!(
            coordinates || !waives,
            "Only the ticket's coordinator waives its review; publish without waived or ask it"
        );
        ensure!(
            !ticket
                .publishing
                .as_ref()
                .is_some_and(|r| r.waiting.is_none()),
            "A publish step for this ticket is running; its result will arrive as a message"
        );
        ensure!(
            ticket.open_pull_request().is_some() || (title.is_some() && body.is_some()),
            "This ticket has no open pull request, so publishing it opens one: give its title and body"
        );
        pull_request_words(title, body)?;
        Ok(ticket)
    }
    /// Publishes a ticket for its coordinator or implementer: checks it, freezes what will be
    /// sent, and either returns the first step to run or asks the human. Returns the tool's
    /// result and the step to run now, if any.
    pub(crate) fn publish_ticket(
        &mut self,
        caller: &str,
        ticket_id: &str,
        title: Option<&str>,
        body: Option<&str>,
        waived: Option<&str>,
        reason: Option<&str>,
    ) -> Result<(Value, Option<Job>)> {
        let mut ticket = self.publish_inputs(caller, ticket_id, title, body, waived.is_some())?;
        attempts::ensure_one_attempt(&ticket, "publishing it; nothing was pushed")?;
        ensure!(
            ticket.retargeting.is_none(),
            "A change of this ticket's base runs or waits for the human; publish it once that ends. Nothing was pushed."
        );
        let waived = waived.map(one_line_reason).transpose()?;
        let mut checked = self.check_publish(&ticket, self.ticket_repository(&ticket)?, waived)?;
        waive_blocked_review(&ticket, &mut checked, waived.or(ticket.waiver.as_deref()))?;
        ensure!(
            waived.is_none() || checked.waived.is_some(),
            "No commit past the reviewed one needs a waiver; publish without waived"
        );
        let unwaived = checked.outcome == VerificationOutcome::Blocked && checked.waived.is_none();
        let by = self.session(caller)?.role;
        let reason = asking_reason(reason, unwaived, "publish")?.map(|text| CallerReason {
            by,
            text: text.into(),
        });
        if let Some(waiting) = ticket.publishing.clone() {
            // The same call again changes nothing; a different one replaces the request.
            if waiting.commit == checked.commit
                && (waiting.cycle, waiting.outcome) == (checked.cycle, checked.outcome)
                && waiting.title.as_deref() == title
                && waiting.body.as_deref() == body
                && waiting.waived == checked.waived
                && waiting.reason == reason
            {
                return Ok((self.publish_status(&ticket, &checked.repository), None));
            }
            self.withdraw_request(
                &mut ticket,
                "publish_ticket was called again with another commit, review, title, description, waiver or reason",
            )?;
        }
        // Recorded, so a later publish and the keeper's pushes of this review stand on it too.
        if let Some(waiver) = &checked.waived {
            ticket.waiver = Some(waiver.reason.clone());
            ticket.waived_commits = waiver.commits.clone();
        }
        let repository = checked.repository.clone();
        checked.reason = reason;
        let job = self.start_request(&mut ticket, checked, caller, title, body, false)?;
        let status = self.publish_status(&ticket, &repository);
        let caller = self.session(caller)?;
        let status = self.with_milestone_prompt(status, &caller, &ticket, "published")?;
        Ok((status, job))
    }

    /// Publishes a ticket for the PR keeper: only a push to its open pull request, with every
    /// check `publish_ticket` makes. It never asks the human; its result goes to the keeper.
    pub(crate) fn keeper_publish(&mut self, ticket_id: &str) -> Result<Option<Job>> {
        let mut ticket = self.ticket(ticket_id)?;
        ensure!(
            ticket.open_pull_request().is_some(),
            "The ticket has no open pull request"
        );
        ensure!(
            ticket.publishing.is_none(),
            "A publish request for this ticket is running or waiting"
        );
        let mut checked = self.check_publish(&ticket, self.ticket_repository(&ticket)?, None)?;
        waive_blocked_review(&ticket, &mut checked, ticket.waiver.as_deref())?;
        let caller = ticket.coordinator_id.clone();
        self.start_request(&mut ticket, checked, &caller, None, None, true)
    }

    /// Freezes what the checked ticket's publish will send and starts its first step.
    fn start_request(
        &mut self,
        ticket: &mut Ticket,
        checked: Checked,
        caller: &str,
        title: Option<&str>,
        body: Option<&str>,
        keeper: bool,
    ) -> Result<Option<Job>> {
        let worktree = Path::new(&ticket.worktree);
        let open = ticket.open_pull_request();
        // Such as a stacked PR still into its parent's branch after the parent merged elsewhere.
        // The keeper only pushes.
        let retargets = !keeper && open.is_some_and(|pr| pr.base != checked.base);
        let edits = open
            .filter(|_| title.is_some() || body.is_some() || retargets)
            .map(|pr| pr.number);
        let (size, counts) = match checked.size.clone() {
            Some(size) => size,
            None => commit_size(
                worktree,
                &checked.built_on,
                ticket.pushed.as_deref(),
                &checked.commit,
                runtime::OUTPUT_BOUND,
            )?,
        };
        ticket.publishing = Some(PublishRequest {
            id: new_id(),
            caller: caller.into(),
            repository: checked.name,
            push_url: checked.push_url,
            branch: checked.branch,
            base: checked.base,
            commit: checked.commit,
            cycle: checked.cycle,
            outcome: checked.outcome,
            size,
            title: title.map(Into::into),
            body: body.map(Into::into),
            edits,
            retargets,
            step: PublishStep::Push,
            waiting: None,
            blocked_review_approved: false,
            approvals: 0,
            waived: checked.waived,
            keeper,
            // The keeper's pushes keep its own rules; the Behavior covers `publish_ticket`.
            always_ask: !keeper && self.always_asks_before_publishing(ticket)?,
            reason: checked.reason,
            ask: None,
            approved: None,
            counts,
            same_as_ended: None,
            unreviewed: checked.unreviewed,
        });
        self.save_ticket(ticket)?;
        self.start_step(ticket, &checked.repository)
    }

    /// Returns the request's next step to run, or raises its Inbox item and returns nothing when
    /// the human must approve it first. Why it asks is frozen in the request with its item.
    fn start_step(&mut self, ticket: &mut Ticket, repository: &Repository) -> Result<Option<Job>> {
        let mut request = ticket.publishing.clone().context("No publish request")?;
        let allowed = self.settings().allowed_owners;
        let now = publish_ask(ticket, &request, repository, &allowed);
        let Some(ask) = now.or_else(|| promised_ask(&request)) else {
            return Ok(Some(self.job(ticket, request, repository)));
        };
        if request.keeper {
            // A keeper request never raises an Inbox item: it ends with nothing sent.
            self.keeper_published(ticket, false)?;
            return Ok(None);
        }
        let step = match request.step {
            PublishStep::Push => "push",
            PublishStep::OpenPullRequest => "pull_request",
            PublishStep::EditPullRequest => "pull_request_edit",
        };
        request.ask = Some(ask);
        request.same_as_ended = same_as_ended(ticket, &request);
        // The text states the rules as they stand now, as the card it is drawn from does.
        let ask = now.unwrap_or(PublishAsk::EndedPullRequest);
        let item = self.request_attention(
            &request.caller,
            "local",
            &format!("{PUBLISH_PREFIX}{}:{step}", request.id),
            &approval_prompt(ticket, &request, repository, ask, &self.down_causes(ticket)),
            &[],
        )?;
        ticket.publishing = Some(PublishRequest {
            waiting: Some(item.id),
            ..request
        });
        self.save_ticket(ticket)?;
        Ok(None)
    }

    fn job(&self, ticket: &Ticket, request: PublishRequest, repository: &Repository) -> Job {
        let last = ticket.keeper.as_ref().and_then(|k| k.last.as_ref());
        Job {
            ticket_id: ticket.id.clone(),
            fast_forward: request.keeper && last.is_some_and(|l| l.kind == KeeperKind::Fixed),
            request,
            worktree: ticket.worktree.clone().into(),
            store: self.home.join(STORE_FILE),
            repository: repository.clone(),
            pushed: ticket.pushed.clone(),
        }
    }

    /// The tool's result for the ticket's request: the steps the host is running, or the step
    /// that waits for the human and why.
    fn publish_status(&self, ticket: &Ticket, repository: &Repository) -> Value {
        let Some(request) = &ticket.publishing else {
            return json!({"status": "ended"});
        };
        if request.waiting.is_none() {
            let steps: &[&str] = match request.after_push() {
                Some(PublishStep::EditPullRequest) => &["push", "pull request edit"],
                Some(_) => &["push", "pull request"],
                None => &["push"],
            };
            let mut status = json!({"status": "publishing", "steps": steps,
                "repository": request.repository, "branch": request.branch,
                "commit": request.commit,
                "next": "Finish your turn. Wiffletree messages you the result."});
            if let Some(waived) = &request.waived {
                status["waiver"] = format!(
                    "Publishing under the coordinator's waiver, without asking the human: {}",
                    waived.reason
                )
                .into();
            }
            return status;
        }
        let allowed = self.settings().allowed_owners;
        let ask = publish_ask(ticket, request, repository, &allowed).or(request.ask);
        let reason = match ask {
            Some(PublishAsk::BlockedReview) => "the review ended blocked".to_owned(),
            Some(PublishAsk::EndedPullRequest) => {
                ended_pull_request_notice(ticket).unwrap_or_default()
            }
            Some(PublishAsk::AlwaysAsk) => ALWAYS_ASK_REASON.to_owned(),
            Some(PublishAsk::Unknown) => "a newer Wiffletree asked the human first".to_owned(),
            Some(PublishAsk::NotAllowed) | None => not_allowed_reason(repository),
        };
        json!({"status": "waiting_for_human", "step": request.step.label(),
            "repository": request.repository, "reason": reason,
            "next": "Finish your turn. Wiffletree runs each step the human approves and messages you the result."})
    }
}

/// The checks no answer from the human overrides: the ticket is open and reviewed with no
/// cycle running, the worktree is on the ticket's branch at the reviewed commit or a
/// patch-equivalent one, `origin` is one checked place on GitHub that the base tracks, and a
/// stacked ticket's pull request has a branch on GitHub to open into.
pub(crate) fn check(
    ticket: &Ticket,
    repository: Repository,
    base: &stacks::Base,
    waived: Option<&str>,
) -> Result<Checked> {
    ensure!(ticket.is_open(), "Ticket is already {}", ticket.state);
    if let Some(cycle) = ticket.running_cycle() {
        bail!(
            "Verification cycle {} is still running. Publish the ticket once it ends.",
            cycle.cycle
        );
    }
    let review = ticket.verification.as_ref();
    let verified = review
        .and_then(|v| v.verified_commit().map(|commit| (v, commit)))
        .context("This ticket has not been reviewed. Verify it before publishing it.");
    let (review, verified) = verified?;
    let waived_commits = live::verified_head(ticket, verified, || Ok(base.clone()), waived)?;
    let worktree = Path::new(&ticket.worktree);
    let on = runtime::git_answer(worktree, &["symbolic-ref", "--short", "HEAD"])?;
    ensure!(
        on.status.success() && on.output.trim() == ticket.branch,
        "The worktree is on {}, not the ticket's branch {}. Nothing was pushed.",
        match on.output.trim() {
            "" => "a detached HEAD",
            branch => branch,
        },
        ticket.branch
    );
    // Read where the push runs: a worktree can carry its own Git configuration.
    let (owner, name, push_url) = match repositories::read_origin(worktree) {
        repositories::Origin::GitHub {
            owner,
            name,
            push_url,
        } => (owner, name, push_url),
        repositories::Origin::NotOnGitHub => bail!(
            "{} has no GitHub origin, so there is nowhere to push",
            repository.name
        ),
        repositories::Origin::Unusable(reason) => {
            bail!("{}: {reason}. Nothing was pushed.", repository.name)
        }
    };
    let recorded = repository
        .github
        .as_ref()
        .filter(|github| github.owner == owner && github.name == name)
        .with_context(|| {
            format!(
                "origin now names {owner}/{name}, which Wiffletree has not checked with GitHub yet. Call publish_ticket again in a moment."
            )
        })?;
    ensure_not_rewritten(worktree, &push_url)?;
    let pull_request_base = base.pull_request_base()?;
    let commit = verification::head(ticket)?;
    Ok(Checked {
        size: None,
        built_on: base.built_on(worktree, &commit),
        name: match &recorded.facts {
            Some(facts) => facts.name_with_owner.clone(),
            None => format!("{owner}/{name}"),
        },
        push_url,
        branch: ticket.branch.clone(),
        base: pull_request_base,
        commit,
        cycle: review.cycle,
        outcome: review.outcome,
        waived: waived
            .filter(|_| !waived_commits.is_empty())
            .map(|reason| CommitWaiver {
                reason: reason.into(),
                commits: waived_commits.clone(),
            }),
        reason: None,
        unreviewed: waived_commits,
        repository,
    })
}

/// The longest reason a caller may give for asking the human, in characters.
const ASKING_REASON_CHARS: usize = 300;

/// The caller's one-line `reason` for a `step` that `waits` for the human because its review
/// ended blocked without a waiver, where it is required; anywhere else no one would read it, so
/// it is refused.
pub(crate) fn asking_reason<'a>(
    reason: Option<&'a str>,
    waits: bool,
    step: &str,
) -> Result<Option<&'a str>> {
    match (waits, reason) {
        (true, None) => bail!(
            "The review ended blocked and no waiver covers it, so the human decides whether to {step}. Give reason: one line of at most {ASKING_REASON_CHARS} characters, in your own words, saying why the human should decide, such as what a verifier that held back is waiting for. Nothing was sent."
        ),
        (false, Some(_)) => bail!(
            "reason is only for a {step} the human decides after a blocked review without a waiver, and no one would read it here; leave it out. Nothing was sent."
        ),
        (true, Some(reason)) => Ok(Some(verification::one_line(
            reason,
            ASKING_REASON_CHARS,
            "reason",
        )?)),
        (false, None) => Ok(None),
    }
}

/// Carries the coordinator's waiver of a blocked review's open findings, once every verifier
/// checked them and each is triaged. `check` carries only a waiver of commits no review checked.
fn waive_blocked_review(
    ticket: &Ticket,
    checked: &mut Checked,
    reason: Option<&str>,
) -> Result<()> {
    let (Some(reason), Some(review)) = (reason, &ticket.verification) else {
        return Ok(());
    };
    if checked.outcome == VerificationOutcome::Blocked {
        live::ensure_findings_settled(ticket, review, "publishing")?;
        checked.waived.get_or_insert_with(|| CommitWaiver {
            reason: reason.into(),
            commits: vec![],
        });
    }
    Ok(())
}

/// The reason a later step asks with although nothing asks any more: the card of the step
/// before it, which the human approved, promised that they are asked again. What a card with a
/// reason this release does not know promised is not known either, so it asks.
fn promised_ask(request: &PublishRequest) -> Option<PublishAsk> {
    let earlier = request.approved.is_some_and(|step| step != request.step);
    (request.ask).filter(|ask| match ask {
        PublishAsk::NotAllowed | PublishAsk::AlwaysAsk => earlier,
        PublishAsk::BlockedReview | PublishAsk::EndedPullRequest => false,
        PublishAsk::Unknown => true,
    })
}

/// Whether opening a pull request would open the change the ticket's earlier one merged. The
/// publish's own check, made when it was asked, already found that the commit is the verified
/// one or has its patch, unless it found commits no review checked.
fn same_as_ended(ticket: &Ticket, request: &PublishRequest) -> Option<u64> {
    let verified = ticket.verification.as_ref();
    let verified = verified.and_then(Verification::verified_commit);
    let reviewed = request.step == PublishStep::OpenPullRequest && request.unreviewed.is_empty();
    (ticket.ended_pull_request())
        .filter(|pr| reviewed && pr.state == PrState::Merged && Some(pr.head.as_str()) == verified)
        .map(|pr| pr.number)
}

/// Whether the answer's check would end the request because the branch has other changes.
/// `None` when the changes could not be compared.
pub(crate) fn branch_changed(
    ticket: &Ticket,
    repository: Repository,
    base: &stacks::Base,
    waived: Option<&str>,
    request: &PublishRequest,
) -> Option<bool> {
    let checked = check(ticket, repository, base, waived)
        .and_then(|checked| recheck_checked(checked, request));
    // A refusal for something else leaves open whether the changes were compared.
    let compared = match checked {
        Err(error) if !error.is::<live::BranchChanged>() => {
            let verified = ticket.verification.as_ref()?.verified_commit()?;
            live::verified_head(ticket, verified, || Ok(base.clone()), waived).map(drop)
        }
        checked => checked.map(drop),
    };
    match compared {
        Ok(()) => Some(false),
        Err(error) => error.is::<live::BranchChanged>().then_some(true),
    }
}

/// How a step's command that gave no answer ended: one that never started sent nothing, and any
/// other was stopped at its deadline.
pub(crate) fn unanswered(request: &PublishRequest, error: &anyhow::Error) -> StepResult {
    match runtime::never_started(error) {
        true => StepResult::Failed(format!("{error:#}")),
        false => {
            let limit = match request.step {
                PublishStep::Push => "10 minutes",
                PublishStep::OpenPullRequest | PublishStep::EditPullRequest => "30 seconds",
            };
            StepResult::Unfinished(format!(
                "{} did not finish within {limit} and was stopped",
                doing(request)
            ))
        }
    }
}

/// The outcome of a step whose thread stopped before it reported, such as by a panic.
pub(crate) fn stopped(job: &Job) -> Outcome {
    Outcome {
        ticket_id: job.ticket_id.clone(),
        request_id: job.request.id.clone(),
        github: None,
        result: StepResult::Unfinished(format!("{} stopped unexpectedly", doing(&job.request))),
    }
}

/// The repository, when the ticket still passes its checks and would send what the request
/// froze; otherwise what changed. The request's commit needs no comparison of its own: within
/// one review, the checked HEAD and the frozen commit both carry the reviewed changes.
fn recheck(
    ticket: &Ticket,
    repository: Repository,
    base: &stacks::Base,
    request: &PublishRequest,
) -> Result<Repository> {
    let waived = request.waived.as_ref().map(|w| w.reason.as_str());
    recheck_checked(check(ticket, repository, base, waived)?, request)
}
fn recheck_checked(now: Checked, request: &PublishRequest) -> Result<Repository> {
    // The request was decided on one review. A later one decides anew: whether it passed, and
    // so whether the human must be asked, is the next call's question.
    ensure!(
        (now.cycle, now.outcome) == (request.cycle, request.outcome),
        "This publish was requested after review cycle {}; the ticket's latest review is now cycle {}, which {}",
        request.cycle,
        now.cycle,
        match now.outcome {
            VerificationOutcome::Passed => "passed",
            _ => "ended blocked",
        }
    );
    let waived_commits = |waived: &Option<CommitWaiver>| waived.clone().map(|w| w.commits);
    ensure!(
        waived_commits(&request.waived).unwrap_or_default()
            == waived_commits(&now.waived).unwrap_or_default(),
        live::BranchChanged(
            "The commits no review checked changed since the waiver named them".into()
        )
    );
    // GitHub reports a repository in its own letter case, whatever case `origin` uses.
    ensure!(
        request.repository.eq_ignore_ascii_case(&now.name),
        "The repository changed from {} to {}",
        request.repository,
        now.name
    );
    for (what, frozen, current) in [
        ("push URL of origin", &request.push_url, &now.push_url),
        ("ticket's branch", &request.branch, &now.branch),
        ("pull request's base branch", &request.base, &now.base),
    ] {
        ensure!(
            frozen == current,
            "The {what} changed from {frozen} to {current}"
        );
    }
    Ok(now.repository)
}

/// The Inbox item's text, written by the host from the frozen request. The agent's words in it
/// are the pull request's title and description, which the card shows in full, a waiver's or the
/// caller's reason, and what a held-back verifier needs.
fn approval_prompt(
    ticket: &Ticket,
    request: &PublishRequest,
    repository: &Repository,
    ask: PublishAsk,
    down: &DownCauses,
) -> String {
    // The Inbox bounds an item's text; the card draws the full request.
    let mut prompt = publish_card(ticket, request, repository, ask, down).text();
    if prompt.len() > 4000 {
        let end = (0..=4000).rev().find(|&i| prompt.is_char_boundary(i));
        prompt.truncate(end.unwrap_or_default());
        prompt.push('…');
    }
    prompt
}

impl Host {
    /// Records a finished step and returns the next one to run, if the request goes on without
    /// asking. A request that ends sends its caller the one result message.
    pub(crate) fn record_published(&mut self, outcome: Outcome) -> Result<Option<Job>> {
        if let Some(read) = outcome.github {
            self.save_github(read)?;
        }
        let mut ticket = self.ticket(&outcome.ticket_id)?;
        let running = ticket
            .publishing
            .clone()
            .filter(|request| request.id == outcome.request_id && request.waiting.is_none());
        let Some(mut request) = running else {
            return Ok(None);
        };
        let project = self.session(&ticket.coordinator_id)?.project_id;
        let pushed = matches!(outcome.result, StepResult::Pushed { .. });
        let sent = format!(
            "{} at {} to {}",
            request.branch,
            short_sha(&request.commit),
            request.repository
        );
        let how = how_it_ended(&outcome.result);
        let result = match outcome.result {
            StepResult::Pushed { already } => {
                ticket.pushed = Some(request.commit.clone());
                ticket.pushed_cycle = Some(request.cycle);
                if !request.keeper {
                    ticket.published_cycle = Some(request.cycle);
                }
                if !already {
                    let detail = format!("{}: {sent}", ticket.id);
                    Self::event(
                        &self.db,
                        &project,
                        Some(&request.caller),
                        "ticket_pushed",
                        &detail,
                    )?;
                }
                if let Some(next) = request.after_push() {
                    request.step = next;
                    ticket.publishing = Some(request);
                    self.save_ticket(&ticket)?;
                    return self.continue_request(&mut ticket);
                }
                let pushed = match already {
                    true => format!("GitHub already had {sent}; nothing needed pushing."),
                    false => format!("Pushed {sent}."),
                };
                match ticket.open_pull_request() {
                    Some(pr) => format!("{pushed} PR #{} ({}) has this commit.", pr.number, pr.url),
                    None => pushed,
                }
            }
            StepResult::Opened(url) => {
                let detail = format!("{}: {url}", ticket.id);
                Self::event(
                    &self.db,
                    &project,
                    Some(&request.caller),
                    "pull_request_opened",
                    &detail,
                )?;
                let number = url.rsplit('/').next().unwrap_or_default();
                let approved = match request.approvals {
                    2 => "The human approved both steps. ",
                    _ => "",
                };
                format!("{approved}Pushed {sent} and opened PR #{number}: {url}")
            }
            StepResult::Edited => {
                let number = request.edits.unwrap_or_default();
                if let Some(pr) = (ticket.pull_request.as_mut())
                    .filter(|pr| request.retargets && pr.number == number)
                {
                    pr.base = request.base.clone();
                }
                let detail = format!("{}: PR #{number}", ticket.id);
                Self::event(
                    &self.db,
                    &project,
                    Some(&request.caller),
                    "pull_request_edited",
                    &detail,
                )?;
                format!(
                    "Changed the {} of PR #{number} in {}. GitHub's {} is at {}.",
                    request.edited_fields(),
                    request.repository,
                    request.branch,
                    short_sha(&request.commit)
                )
            }
            StepResult::Changed(changed) => changed_notice(&request, &changed),
            StepResult::Unfinished(why) => format!(
                "{why}. {} Call publish_ticket again; repeating it is safe.",
                possibly_sent(&request)
            ),
            StepResult::Moved(moved) => format!(
                "{moved}. {} Call publish_ticket again: it will be decided on where the repository is now.",
                nothing_sent(&request)
            ),
            StepResult::Failed(reason) => format!(
                "Publishing {} to {} failed: {reason}. {}",
                request.branch,
                request.repository,
                nothing_sent(&request)
            ),
        };
        if request.keeper {
            self.keeper_published(&mut ticket, pushed)?;
            return Ok(None);
        }
        self.end_request(&mut ticket, &result, how)?;
        Ok(None)
    }

    /// Acts on the human's answer to a publish item, and only for the item a ticket's waiting
    /// request names: the ticket, step and commit come from that stored request, never from the
    /// item. Approval checks the request against what is current and returns its step to run;
    /// any other answer ends the request with nothing sent.
    pub(crate) fn answer_publish(&mut self, item: &str, approved: bool) -> Result<Option<Job>> {
        let waiting = self.tickets()?.into_iter().find_map(|ticket| {
            let request = ticket.publishing.clone()?;
            (request.waiting.as_deref() == Some(item)).then_some((ticket, request))
        });
        let Some((mut ticket, mut request)) = waiting else {
            return Ok(None);
        };
        if !approved {
            let denied = match request.step {
                PublishStep::Push => format!(
                    "The human denied pushing {} to {}. Nothing was sent. Do not push it or open the pull request another way.",
                    request.branch, request.repository
                ),
                PublishStep::OpenPullRequest => format!(
                    "The human denied opening the pull request for {} in {}. {} Do not open it another way.",
                    request.branch,
                    request.repository,
                    nothing_sent(&request)
                ),
                PublishStep::EditPullRequest => format!(
                    "The human denied editing PR #{} in {}. {} Do not edit it another way.",
                    request.edits.unwrap_or_default(),
                    request.repository,
                    nothing_sent(&request)
                ),
            };
            self.end_request(&mut ticket, &denied, None)?;
            return Ok(None);
        }
        let rechecked = self
            .ticket_repository(&ticket)
            .and_then(|repository| self.recheck_publish(&ticket, repository, &request));
        let repository = match rechecked {
            Ok(repository) => repository,
            Err(changed) => {
                let changed = format!("{changed:#}");
                let notice = changed_notice(&request, &changed);
                self.end_request(&mut ticket, &notice, Some((HowItEnded::Changed, changed)))?;
                return Ok(None);
            }
        };
        // After a blocked review in an allowed owner's repository, the one item covers the
        // commit's steps: only when it was raised for that and still asks for that, as an app
        // without the host's card draws the rules of now. So a change of either covers less,
        // never more. A request raised before reasons were stored is decided by the rules now.
        let allowed = self.settings().allowed_owners;
        let now = publish_ask(&ticket, &request, &repository, &allowed);
        request.blocked_review_approved |= now == Some(PublishAsk::BlockedReview)
            && request.ask.is_none_or(|ask| Some(ask) == now);
        request.approved = Some(request.step);
        request.waiting = None;
        request.approvals += 1;
        ticket.publishing = Some(request.clone());
        self.save_ticket(&ticket)?;
        Ok(Some(self.job(&ticket, request, &repository)))
    }

    /// Before a later step of a request runs: the checks again, and that nothing differs from
    /// what the request froze. Then the step, or its Inbox item.
    fn continue_request(&mut self, ticket: &mut Ticket) -> Result<Option<Job>> {
        let request = ticket.publishing.clone().context("No publish request")?;
        let rechecked = self
            .ticket_repository(ticket)
            .and_then(|repository| self.recheck_publish(ticket, repository, &request));
        match rechecked {
            Ok(repository) => self.start_step(ticket, &repository),
            Err(changed) => {
                let changed = format!("{changed:#}");
                let notice = changed_notice(&request, &changed);
                self.end_request(ticket, &notice, Some((HowItEnded::Changed, changed)))?;
                Ok(None)
            }
        }
    }

    /// Withdraws the ticket's waiting request, if it has one, with nothing more sent. A step
    /// already running is left to report its own result.
    pub(crate) fn withdraw_request(&mut self, ticket: &mut Ticket, because: &str) -> Result<()> {
        let Some(waiting) = ticket.publishing.clone().filter(|r| r.waiting.is_some()) else {
            return Ok(());
        };
        let withdrawn = format!(
            "The request to publish {} at {} to {} was withdrawn, because {because}. {}",
            waiting.branch,
            short_sha(&waiting.commit),
            waiting.repository,
            nothing_sent(&waiting)
        );
        let how = (HowItEnded::Changed, because.to_owned());
        self.end_request(ticket, &withdrawn, Some(how))
    }

    /// Ends the ticket's request: sends its caller the request's one message and withdraws its
    /// Inbox item if one still waits. A request whose message cannot be queued is kept; the
    /// next start ends it and tells its caller.
    /// `how` it ended also reaches the human, when they approved the step it ended at.
    fn end_request(&mut self, ticket: &mut Ticket, result: &str, how: cards::How) -> Result<()> {
        let Some(request) = ticket.publishing.clone() else {
            return Ok(());
        };
        if let Some((how, cause)) = how
            && self.step_was_approved(&request)?
        {
            let words = request.title.is_some() || request.body.is_some();
            let ended = cards::Ended {
                request: &request.id,
                repository: &request.repository,
                step: match request.step {
                    PublishStep::Push => EndedStep::Push,
                    PublishStep::OpenPullRequest => EndedStep::Open,
                    PublishStep::EditPullRequest if words => EndedStep::Change,
                    PublishStep::EditPullRequest => EndedStep::Move,
                },
                how,
                cause: &cause,
            };
            self.tell_human_it_ended(ticket, &ended);
        }
        // Sent before the request is cleared: after a crash in between, the next start ends the
        // request again and the repeated id sends nothing more.
        let id = format!("{PUBLISH_PREFIX}{}", request.id);
        // A tool's error line is not bounded as a message is.
        let result: String = result.chars().take(MAX_TEXT_BYTES / 4).collect();
        if let Err(error) = self.send_publish_result(&id, &request.caller, &result) {
            let told = self.message_exists(&id)?;
            let nobody_to_tell = self.session(&request.caller).is_ok_and(|s| s.archived);
            if !told && !nobody_to_tell {
                return Err(error.context(format!(
                    "The result of publish request {} could not be queued, so the request is kept",
                    request.id
                )));
            }
        }
        ticket.publishing = None;
        if let Some(item) = &request.waiting
            && self.is_unanswered(item)?
        {
            self.resolve_attention(item, "Withdrawn: this publish request ended")?;
        }
        self.save_ticket(ticket)
    }

    /// Whether an answer of the human's covered the request's step: its own, or the one after a
    /// blocked review.
    fn step_was_approved(&self, request: &PublishRequest) -> Result<bool> {
        match &request.waiting {
            Some(item) => self.is_approved(item),
            None => Ok(request.approved == Some(request.step) || request.blocked_review_approved),
        }
    }

    pub(crate) fn is_unanswered(&self, attention: &str) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT json_extract(data,'$.answer') IS NULL FROM attention WHERE id=?1",
                [attention],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Ends each request whose step was running when the host last stopped, or whose answered
    /// item was never acted on, and tells its caller. Calling `publish_ticket` again is safe:
    /// pushing the same commit sends nothing, and GitHub refuses a second pull request for the
    /// branch.
    pub(crate) fn end_interrupted_publishes(&mut self) -> Result<()> {
        for mut ticket in self.tickets()? {
            let Some(request) = &ticket.publishing else {
                continue;
            };
            if let Some(item) = &request.waiting
                && self.is_unanswered(item)?
            {
                continue;
            }
            if request.keeper {
                self.keeper_push_interrupted(&mut ticket)?;
                continue;
            }
            let notice = format!(
                "Publishing {} to {} was interrupted when Wiffletree stopped. {} Call publish_ticket again; repeating it is safe.",
                request.branch,
                request.repository,
                possibly_sent(request)
            );
            let how = (HowItEnded::Stopped, cards::HOST_STOPPED.into());
            self.end_request(&mut ticket, &notice, Some(how))?;
        }
        Ok(())
    }
}

/// How a step that did not do what it should ended.
fn how_it_ended(result: &StepResult) -> cards::How {
    match result {
        StepResult::Pushed { .. } | StepResult::Opened(_) | StepResult::Edited => None,
        StepResult::Changed(why) | StepResult::Moved(why) => {
            Some((HowItEnded::Changed, why.clone()))
        }
        StepResult::Failed(why) => Some((HowItEnded::Refused, why.clone())),
        StepResult::Unfinished(why) => Some((HowItEnded::Stopped, why.clone())),
    }
}

/// What the request's step does, such as "Pushing wiffletree/fix to owner/app".
fn doing(request: &PublishRequest) -> String {
    let repository = &request.repository;
    match request.step {
        PublishStep::Push => format!("Pushing {} to {repository}", request.branch),
        PublishStep::OpenPullRequest => format!(
            "Opening the pull request for {} in {repository}",
            request.branch
        ),
        PublishStep::EditPullRequest => format!(
            "Editing PR #{} in {repository}",
            request.edits.unwrap_or_default()
        ),
    }
}

/// What a request that sends nothing more has sent so far.
fn nothing_sent(request: &PublishRequest) -> String {
    match request.step {
        PublishStep::Push => "Nothing was pushed.".into(),
        PublishStep::OpenPullRequest => format!(
            "The branch was pushed at {}; no pull request was opened.",
            short_sha(&request.commit)
        ),
        PublishStep::EditPullRequest => format!(
            "GitHub's branch is at {}; PR #{}'s title and description were not changed.",
            short_sha(&request.commit),
            request.edits.unwrap_or_default()
        ),
    }
}

/// What a request whose running step was cut short may have sent.
fn possibly_sent(request: &PublishRequest) -> String {
    match request.step {
        PublishStep::Push => "The push may or may not have reached GitHub.".into(),
        PublishStep::OpenPullRequest => format!(
            "The branch was pushed at {}; the pull request may or may not have been opened.",
            short_sha(&request.commit)
        ),
        PublishStep::EditPullRequest => format!(
            "GitHub's branch is at {}; PR #{} may or may not have been edited.",
            short_sha(&request.commit),
            request.edits.unwrap_or_default()
        ),
    }
}

/// The message for a request that ended because what it froze is no longer current.
fn changed_notice(request: &PublishRequest, changed: &str) -> String {
    // A check's own words may already end by saying so.
    let changed = changed.trim_end_matches('.');
    let changed = changed
        .strip_suffix(". Nothing was pushed")
        .unwrap_or(changed);
    format!(
        "{changed}. {} Call publish_ticket again for what is current.",
        nothing_sent(request)
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) use crate::test_support::git;

    pub(crate) const ORIGIN: &str = "git@github.com:allowed-org/app.git";

    /// A reviewed ticket in a repository whose `origin` names `allowed-org/app` on GitHub, with
    /// its coordinator and implementer. Nothing is allowed yet.
    pub(crate) struct Fixture {
        pub home: tempfile::TempDir,
        pub host: Host,
        pub ticket: String,
        pub coordinator: Session,
        pub implementer: Session,
        pub repository: PathBuf,
        pub worktree: PathBuf,
    }
    impl Fixture {
        pub fn ticket(&self) -> Ticket {
            self.host.ticket(&self.ticket).unwrap()
        }
        pub fn head(&self) -> String {
            git(&self.worktree, &["rev-parse", "HEAD"])
        }
        pub fn commit(&self, file: &str, content: &str) -> String {
            fs::write(self.worktree.join(file), content).unwrap();
            git(&self.worktree, &["add", "."]);
            git(&self.worktree, &["commit", "-q", "-m", file]);
            self.head()
        }
        /// Ends a new verification cycle at the worktree's HEAD.
        pub fn review(&mut self, outcome: VerificationOutcome) {
            let mut ticket = self.ticket();
            let result = match outcome {
                VerificationOutcome::Passed => VerifierResult::Passed,
                VerificationOutcome::Blocked => VerifierResult::Failed,
                VerificationOutcome::Running => VerifierResult::Pending,
            };
            let cycle = ticket.verification.as_ref().map_or(1, |v| v.cycle + 1);
            ticket.verification = Some(Verification {
                cycle,
                level: None,
                max_rounds: 3,
                queued_at: None,
                small: false,
                keeper: false,
                skipped: vec![],
                outcome,
                rounds: vec![VerificationRound {
                    round: 1,
                    commit: self.head(),
                    verifiers: vec![VerifierRun {
                        session_id: "verifier".into(),
                        role: Role::Reviewer,
                        focus: "Correctness".into(),
                        message_id: "m".into(),
                        result,
                        report_id: None,
                        reason: None,
                        blocked_on: None,
                    }],
                }],
            });
            self.host.save_ticket(&ticket).unwrap();
        }
        /// Records GitHub's answer for the repository.
        pub fn github(&mut self, name_with_owner: &str, fork: bool) {
            let repository = self.host.ticket_repository(&self.ticket()).unwrap();
            let read = repositories::GitHubRead {
                id: repository.id,
                github: Some(GitHubRepository {
                    owner: "allowed-org".into(),
                    name: "app".into(),
                    facts: Some(GitHubFacts {
                        name_with_owner: name_with_owner.into(),
                        organization: true,
                        fork,
                        parent: fork.then(|| "upstream/app".into()),
                        public: false,
                        checked_at: now(),
                        branches: None,
                    }),
                    problem: None,
                }),
                origin_problem: None,
            };
            self.host
                .record_github(repositories::GitHubReading {
                    repositories: vec![read],
                    error: None,
                })
                .unwrap();
        }
        pub fn allow(&mut self, entry: &str) {
            self.host.set_owner_allowed(entry, true).unwrap();
        }
        /// Publishes as `caller`, which gives its reason after a blocked review no waiver covers.
        pub fn publish(&mut self, caller: &str) -> Result<(Value, Option<Job>)> {
            let ticket = self.ticket();
            let blocked = (ticket.verification.as_ref())
                .is_some_and(|v| v.outcome == VerificationOutcome::Blocked);
            let reason = (blocked && ticket.waiver.is_none()).then_some(PUBLISH_REASON);
            self.host.publish_ticket(
                caller,
                &self.ticket.clone(),
                Some("Fix it"),
                Some("Why"),
                None,
                reason,
            )
        }
        pub fn open_items(&self) -> Vec<Attention> {
            self.host
                .open_attention(&self.coordinator.project_id)
                .unwrap()
        }
    }

    /// Stands in for GitHub: what it answers, and what was asked of it.
    #[derive(Default)]
    pub(crate) struct FakeGitHub {
        /// `nameWithOwner` and `isFork` of the repository; `None` when GitHub cannot be reached.
        pub answer: Option<(String, bool)>,
        /// Why `gh pr create` fails, when it does.
        pub create_error: Option<String>,
        /// The arguments of every `gh pr create` call.
        pub created: Vec<Vec<String>>,
        /// Why `gh pr edit` fails, when it does.
        pub edit_error: Option<String>,
        /// The arguments of every `gh pr edit` call.
        pub edited: Vec<Vec<String>>,
        /// The branches GitHub's branch protection covers now.
        pub protected: Vec<String>,
        /// The arguments of every `git ls-remote` and `git push`.
        pub git: Vec<Vec<String>>,
        /// The local bare repository behind each GitHub URL.
        pub urls: Vec<(String, String)>,
        /// Open pull requests from forks, listed first, as head branch, base and number.
        pub fork_prs: Vec<(String, String, u64)>,
    }
    pub(crate) struct Remote {
        /// The bare repository behind `ORIGIN`.
        pub bare: PathBuf,
        pub github: Arc<std::sync::Mutex<FakeGitHub>>,
        pub tools: Tools,
    }
    impl Remote {
        pub fn branch(&self, branch: &str) -> Option<String> {
            refs(&self.bare)
                .into_iter()
                .find_map(|(name, head)| (name == format!("refs/heads/{branch}")).then_some(head))
        }
        pub fn git_calls(&self) -> Vec<Vec<String>> {
            self.github.lock().unwrap().git.clone()
        }
    }
    pub(crate) fn refs(bare: &Path) -> Vec<(String, String)> {
        git(bare, &["for-each-ref", "--format=%(refname) %(objectname)"])
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(name, head)| (name.to_owned(), head.to_owned()))
            .collect()
    }
    pub(crate) fn exit(code: i32) -> std::process::ExitStatus {
        std::os::unix::process::ExitStatusExt::from_raw(code << 8)
    }

    /// A local bare repository holding `main`, a fake `gh` that answers for `allowed-org/app`,
    /// and a Git that reaches the bare repository wherever the host names `ORIGIN`. No test
    /// reaches GitHub.
    pub(crate) fn remote(f: &Fixture) -> Remote {
        let bare = f.home.path().join("github.git");
        git(
            f.home.path(),
            &["init", "-q", "--bare", bare.to_str().unwrap()],
        );
        git(
            &f.repository,
            &["push", "-q", bare.to_str().unwrap(), "main"],
        );
        let github = Arc::new(std::sync::Mutex::new(FakeGitHub {
            answer: Some(("allowed-org/app".into(), false)),
            urls: vec![(ORIGIN.into(), bare.to_str().unwrap().into())],
            ..Default::default()
        }));
        let state = github.clone();
        let gh = move |_: &Path, args: &[&str]| -> Result<runtime::GhAnswer> {
            let mut state = state.lock().unwrap();
            let answer = |code, output: String, error: &str| {
                Ok(runtime::GhAnswer {
                    status: exit(code),
                    output,
                    error: error.into(),
                })
            };
            if args[..2] == ["api", "graphql"] {
                return match &state.answer {
                    Some((name, fork)) => answer(
                        0,
                        json!({"data": {"r0": {"nameWithOwner": name, "isFork": fork,
                            "visibility": "PRIVATE", "parent": null,
                            "owner": {"__typename": "Organization"}}}})
                        .to_string(),
                        "",
                    ),
                    None => answer(1, String::new(), "error connecting to api.github.com"),
                };
            }
            // A branch's protection and rules, as `set_ticket_base` reads them.
            if let ["api", "--hostname", _, endpoint] = args
                && let Some((_, branch)) = endpoint.split_once("/branches/")
            {
                let answer_json = match endpoint.contains("/rules/") {
                    true => json!([]),
                    false => json!({"protected": state.protected.iter().any(|p| p == branch)}),
                };
                return answer(0, answer_json.to_string(), "");
            }
            if args[..2] == ["pr", "edit"] {
                state
                    .edited
                    .push(args.iter().map(|a| (*a).to_owned()).collect());
                return match &state.edit_error {
                    Some(error) => answer(1, String::new(), error),
                    None => answer(0, String::new(), ""),
                };
            }
            // The open pull requests between two branches, as `publish_branch` lists them: forks'
            // with the same branch name first, as GitHub matches names only, then those this
            // fake opened, numbered as it numbered them.
            if args[..2] == ["pr", "list"] {
                let flag = |args: &[&str], name: &str| {
                    let at = args.iter().position(|a| *a == name)?;
                    args.get(at + 1).map(|value| value.to_string())
                };
                let wanted = (flag(args, "--head"), flag(args, "--base"));
                let forks = (state.fork_prs.iter())
                    .filter(|(head, base, _)| (Some(head.clone()), Some(base.clone())) == wanted)
                    .map(|(_, _, number)| {
                        json!({"number": number, "isCrossRepository": true,
                            "url": format!("https://github.com/allowed-org/app/pull/{number}")})
                    });
                let own = (state.created.iter().enumerate())
                    .filter(|(_, created)| {
                        let created: Vec<&str> = created.iter().map(String::as_str).collect();
                        (flag(&created, "--head"), flag(&created, "--base")) == wanted
                    })
                    .map(|(i, created)| {
                        let number = 45 + i;
                        json!({"number": number, "isCrossRepository": false,
                            "url": format!("https://{}/pull/{number}", created[3])})
                    });
                let listed: Vec<Value> = forks.chain(own).collect();
                return answer(0, Value::from(listed).to_string(), "");
            }
            assert_eq!(
                args[..2],
                ["pr", "create"],
                "the host runs no other gh command"
            );
            state
                .created
                .push(args.iter().map(|a| (*a).to_owned()).collect());
            match &state.create_error {
                Some(error) => answer(1, String::new(), error),
                None => answer(
                    0,
                    format!(
                        "Creating pull request\nhttps://{}/pull/{}\n",
                        args[3],
                        44 + state.created.len()
                    ),
                    "",
                ),
            }
        };
        let state = github.clone();
        let git_tool = move |path: &Path, args: &[&str]| -> Result<runtime::GitAnswer> {
            let mut state = state.lock().unwrap();
            state
                .git
                .push(args.iter().map(|a| (*a).to_owned()).collect());
            let local: Vec<String> = args
                .iter()
                .map(|arg| {
                    let known = state.urls.iter().find(|(url, _)| url == arg);
                    known.map_or((*arg).to_owned(), |(_, bare)| bare.clone())
                })
                .collect();
            assert!(
                local
                    .iter()
                    .all(|a| !a.contains("github.com") && a != "origin"),
                "a test must never reach GitHub: {local:?}"
            );
            let local: Vec<&str> = local.iter().map(String::as_str).collect();
            match local[0] {
                "push" => runtime::git_push(path, &local),
                _ => runtime::git_answer(path, &local),
            }
        };
        Remote {
            bare,
            github,
            tools: Tools {
                gh: Arc::new(gh),
                git: Arc::new(git_tool),
            },
        }
    }

    /// Runs steps as the service does, until the request waits for the human or ends.
    pub(crate) fn drive(f: &mut Fixture, remote: &Remote, mut step: Option<Job>) {
        while let Some(job) = step {
            step = f.host.record_published(run(&job, &remote.tools)).unwrap();
        }
    }
    /// Every publish result sent so far, as its recipient and body.
    pub(crate) fn results(host: &Host) -> Vec<(String, String)> {
        host.db
            .prepare("SELECT recipient, body FROM messages WHERE id LIKE 'publish:%' AND sender IS NULL ORDER BY sequence")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }
    /// Marks the ticket's PR open, as the watcher would after reading it.
    pub(crate) fn watch_open_pr(f: &mut Fixture, number: u64) -> PullRequest {
        let pr = PullRequest {
            number,
            url: format!("https://github.com/allowed-org/app/pull/{number}"),
            state: PrState::Open,
            draft: false,
            base: "main".into(),
            head: f.head(),
            merge_state: MergeState::Clean,
            checks: CheckState::None,
            unresolved_threads: 0,
            comments: CommentCursors::default(),
            merge_commit: None,
            merged_by_host: None,
            in_merge_queue: false,
            queue_removal: None,
        };
        let mut ticket = f.ticket();
        ticket.pull_request = Some(pr.clone());
        f.host.save_ticket(&ticket).unwrap();
        pr
    }
    /// Stops the host and starts it again on the same store.
    pub(crate) fn restart(f: Fixture) -> Fixture {
        let Fixture {
            home,
            host,
            ticket,
            coordinator,
            implementer,
            repository,
            worktree,
        } = f;
        let store = host.home.clone();
        drop(host);
        Fixture {
            host: Host::open(store).unwrap(),
            home,
            ticket,
            coordinator,
            implementer,
            repository,
            worktree,
        }
    }
    pub(crate) const BRANCH: &str = "wiffletree/fix-contrast";
    pub(crate) const PUBLISH_REASON: &str = "Codex wants the CI plan, which needs the PR open";

    pub(crate) fn fixture() -> Fixture {
        let home = tempfile::tempdir().unwrap();
        let repository = home.path().join("app");
        fs::create_dir_all(&repository).unwrap();
        git(&repository, &["init", "-q", "-b", "main"]);
        git(
            &repository,
            &["commit", "-q", "--allow-empty", "-m", "start"],
        );
        git(&repository, &["remote", "add", "origin", ORIGIN]);
        git(
            &repository,
            &["update-ref", "refs/remotes/origin/main", "HEAD"],
        );
        let mut host = Host::open_set_up(home.path().join("home")).unwrap();
        host.set_workspaces_dir(home.path().join("workspaces").to_str().unwrap())
            .unwrap();
        let project = host.create_project("Site").unwrap();
        let coordinator = host.sessions().unwrap().remove(0);
        let attached = host
            .attach_repository(&project.id, repository.to_str().unwrap(), "origin/main")
            .unwrap();
        let ticket = host
            .create_ticket(&coordinator.id, &attached.id, "Fix contrast", "Do")
            .unwrap();
        let implementer = host
            .assign_ticket(&ticket.id, Role::Implementer, Provider::Claude, "Do", None)
            .unwrap();
        let mut fixture = Fixture {
            worktree: ticket.worktree.clone().into(),
            repository: fs::canonicalize(&repository).unwrap(),
            ticket: ticket.id,
            host,
            coordinator,
            implementer,
            home,
        };
        fixture.github("allowed-org/app", false);
        fixture.commit("a.txt", "one\n");
        fixture.commit("b.txt", "two\n");
        fixture.review(VerificationOutcome::Passed);
        fixture
    }

    /// The call is refused for `reason`, and nothing is left behind that could be sent.
    fn refused(fixture: &mut Fixture, result: Result<(Value, Option<Job>)>, reason: &str) {
        let error = format!("{:#}", result.expect_err("publish was not refused"));
        assert!(error.contains(reason), "{error}");
        assert!(fixture.ticket().publishing.is_none());
        assert!(fixture.open_items().is_empty());
    }

    #[test]
    fn publishing_and_merging_wait_until_one_attempt_is_kept() {
        use workspace_core::attempt::{Attempt, AttemptState};
        let mut f = fixture();
        f.allow("allowed-org");
        let mut ticket = f.ticket();
        for letter in ["A", "B"] {
            ticket.attempts.push(Attempt {
                letter: letter.into(),
                branch: ticket.branch.clone(),
                worktree: ticket.worktree.clone(),
                start_commit: String::new(),
                implementer: None,
                provider: None,
                last_report: None,
                state: AttemptState::Open,
                closed_at: None,
            });
        }
        f.host.save_ticket(&ticket).unwrap();
        let coordinator = f.coordinator.id.clone();
        let result = f.publish(&coordinator);
        refused(
            &mut f,
            result,
            "has open attempts A and B; keep one with keep_attempt",
        );
        let Err(merged) = f
            .host
            .merge_ticket(&coordinator, &f.ticket.clone(), None, None)
        else {
            panic!("merging was not refused");
        };
        let merged = format!("{merged:#}");
        assert!(merged.contains("keep one with keep_attempt"), "{merged}");
        assert!(f.ticket().merging.is_none());
    }

    #[test]
    fn only_the_tickets_coordinator_or_implementer_may_publish() {
        let mut f = fixture();
        f.allow("allowed-org");
        let ticket = f.ticket.clone();
        let reviewer = f
            .host
            .assign_ticket(&ticket, Role::Reviewer, Provider::Claude, "Review", None)
            .unwrap();
        let tester = f
            .host
            .assign_ticket(&ticket, Role::Tester, Provider::Claude, "Test", None)
            .unwrap();
        let repository = f.ticket().repository_id;
        let other = f
            .host
            .create_ticket(&f.coordinator.id.clone(), &repository, "Other", "Do")
            .unwrap();
        let outsider = f
            .host
            .assign_ticket(&other.id, Role::Implementer, Provider::Claude, "Do", None)
            .unwrap();
        for verifier in [reviewer, tester, outsider] {
            let result = f.publish(&verifier.id);
            refused(
                &mut f,
                result,
                "Only the ticket's coordinator or its implementer",
            );
        }
        // The implementer's call is accepted, and the request names it for the result.
        let (status, job) = f.publish(&f.implementer.id.clone()).unwrap();
        assert_eq!(status["status"], "publishing");
        assert_eq!(job.unwrap().request.caller, f.implementer.id);
    }

    #[test]
    fn a_first_publish_needs_a_title_and_description_and_takes_nothing_else() {
        let mut f = fixture();
        f.allow("allowed-org");
        let (ticket, caller) = (f.ticket.clone(), f.coordinator.id.clone());
        for (title, body) in [(None, None), (None, Some("Why")), (Some("Fix"), None)] {
            let result = f
                .host
                .publish_ticket(&caller, &ticket, title, body, None, None);
            refused(&mut f, result, "give its title and body");
        }
        let result = f.host.publish_ticket(
            &caller,
            &ticket,
            Some("Two\nlines"),
            Some("Why"),
            None,
            None,
        );
        refused(&mut f, result, "one-line title");
    }

    #[test]
    fn an_unreviewed_ticket_or_a_running_review_is_refused() {
        let mut f = fixture();
        f.allow("allowed-org");
        let caller = f.coordinator.id.clone();
        let mut ticket = f.ticket();
        ticket.verification = None;
        f.host.save_ticket(&ticket).unwrap();
        let result = f.publish(&caller);
        refused(&mut f, result, "This ticket has not been reviewed");
        f.review(VerificationOutcome::Running);
        let result = f.publish(&caller);
        refused(
            &mut f,
            result,
            "Verification cycle 1 is still running. Publish the ticket once it ends.",
        );
    }

    #[test]
    fn head_past_the_reviewed_commit_is_refused_and_a_squash_of_it_goes_ahead() {
        let mut f = fixture();
        f.allow("allowed-org");
        let caller = f.coordinator.id.clone();
        let reviewed = f.head();
        // A squash of the reviewed commits has the same changes.
        git(&f.worktree, &["reset", "-q", "--soft", "origin/main"]);
        git(&f.worktree, &["commit", "-q", "-m", "squashed"]);
        let squashed = f.head();
        assert_ne!(squashed, reviewed);
        let (_, job) = f.publish(&caller).unwrap();
        assert_eq!(job.unwrap().request.commit, squashed);
        // A change the review never saw is not.
        let mut ticket = f.ticket();
        ticket.publishing = None;
        f.host.save_ticket(&ticket).unwrap();
        let moved = f.commit("c.txt", "three\n");
        let result = f.publish(&caller);
        refused(
            &mut f,
            result,
            &format!("verified {reviewed}, current {moved}"),
        );
    }

    #[test]
    fn a_worktree_on_another_branch_is_refused() {
        let mut f = fixture();
        f.allow("allowed-org");
        git(&f.worktree, &["checkout", "-q", "-b", "elsewhere"]);
        let result = f.publish(&f.coordinator.id.clone());
        refused(
            &mut f,
            result,
            "The worktree is on elsewhere, not the ticket's branch wiffletree/fix-contrast. Nothing was pushed.",
        );
    }

    #[test]
    fn an_origin_that_is_not_one_checked_place_on_github_is_refused() {
        let publish = |change: &dyn Fn(&mut Fixture)| {
            let mut f = fixture();
            f.allow("allowed-org");
            change(&mut f);
            let caller = f.coordinator.id.clone();
            let result = f.publish(&caller);
            (f, result)
        };
        let set_url = |f: &mut Fixture, args: &[&str]| {
            git(&f.repository, &[&["remote", "set-url"], args].concat());
        };
        let (mut f, result) = publish(&|f| set_url(f, &["origin", "git@gitlab.com:o/app.git"]));
        refused(
            &mut f,
            result,
            "has no GitHub origin, so there is nowhere to push",
        );
        // A second push URL is a destination nobody checked, even behind an allowed first one.
        let (mut f, result) = publish(&|f| {
            for url in [ORIGIN, "git@github.com:other-org/app.git"] {
                set_url(f, &["--add", "--push", "origin", url]);
            }
        });
        refused(&mut f, result, "origin pushes to more than one place");
        // An `origin` repointed since GitHub was asked names a repository nobody checked.
        let (mut f, result) =
            publish(&|f| set_url(f, &["origin", "git@github.com:other-org/app.git"]));
        refused(&mut f, result, "origin now names other-org/app");
        // A base that is not on origin would make the pull request cross repositories.
        let (mut f, result) = publish(&|f| {
            let path = f.repository.to_str().unwrap().to_owned();
            f.host.add_repository(&path, "main").unwrap();
        });
        refused(&mut f, result, "base main is not on origin");
        // A rule that rewrites only pushes makes `origin` push somewhere it does not fetch from.
        let (mut f, result) = publish(&|f| {
            let rule = "url.git@github.com:other-org/.pushInsteadOf";
            git(
                &f.repository,
                &["config", rule, "git@github.com:allowed-org/"],
            );
        });
        refused(
            &mut f,
            result,
            "origin fetches from a different repository than it pushes to",
        );
    }

    #[test]
    fn a_push_url_that_git_would_rewrite_again_is_refused() {
        let f = fixture();
        assert!(ensure_not_rewritten(&f.repository, ORIGIN).is_ok());
        git(
            &f.repository,
            &[
                "config",
                "url.git@github.com:other-org/.pushInsteadOf",
                "git@github.com:allowed-org/",
            ],
        );
        let error = ensure_not_rewritten(&f.repository, ORIGIN).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("would rewrite origin's push URL"),
            "{error}"
        );
        git(
            &f.repository,
            &[
                "config",
                "--unset",
                "url.git@github.com:other-org/.pushInsteadOf",
            ],
        );
        git(
            &f.repository,
            &[
                "config",
                "url.https://example.invalid/.insteadOf",
                "git@github.com:allowed-org/",
            ],
        );
        assert!(ensure_not_rewritten(&f.repository, ORIGIN).is_err());
    }

    #[test]
    fn a_passed_check_freezes_everything_that_will_be_sent() {
        let mut f = fixture();
        f.allow("allowed-org");
        let (status, job) = f.publish(&f.implementer.id.clone()).unwrap();
        let request = f.ticket().publishing.unwrap();
        assert_eq!(job.unwrap().request, request);
        assert_eq!(
            (request.repository.as_str(), request.push_url.as_str()),
            ("allowed-org/app", ORIGIN)
        );
        assert_eq!(
            (request.branch.as_str(), request.base.as_str()),
            ("wiffletree/fix-contrast", "main")
        );
        assert_eq!(request.commit, f.head());
        assert_eq!(request.size, "2 commits · 2 files changed, 2 insertions(+)");
        assert_eq!(
            (request.title.as_deref(), request.body.as_deref()),
            (Some("Fix it"), Some("Why"))
        );
        assert_eq!(
            (request.step, request.waiting.clone()),
            (PublishStep::Push, None)
        );
        assert_eq!(status["steps"], json!(["push", "pull request"]));
        assert_eq!(status["commit"], json!(request.commit));
        // While its step runs, a second call is refused rather than started beside it.
        let again = f.publish(&f.coordinator.id.clone()).unwrap_err();
        assert!(again.to_string().contains("is running"), "{again}");
    }

    #[test]
    fn a_commit_the_host_already_pushed_is_sized_against_the_base() {
        let mut f = fixture();
        f.allow("allowed-org");
        // As when the ticket is published again after its pull request was closed.
        let mut ticket = f.ticket();
        ticket.pushed = Some(f.head());
        f.host.save_ticket(&ticket).unwrap();
        f.publish(&f.coordinator.id.clone()).unwrap();
        assert_eq!(
            f.ticket().publishing.unwrap().size,
            "2 commits · 2 files changed, 2 insertions(+)"
        );
    }

    #[test]
    fn an_allowed_owner_and_a_passed_review_run_without_asking() {
        let mut f = fixture();
        f.allow("ALLOWED-ORG");
        let (status, job) = f.publish(&f.coordinator.id.clone()).unwrap();
        assert_eq!(status["status"], "publishing");
        assert!(job.is_some());
        assert!(f.open_items().is_empty());
    }

    #[test]
    fn a_passed_review_with_only_noted_findings_runs_without_asking() {
        let mut f = fixture();
        f.allow("allowed-org");
        let mut ticket = f.ticket();
        ticket.ledger = vec![finding("F1", Severity::NonBlocking, EntryStatus::Noted)];
        f.host.save_ticket(&ticket).unwrap();
        let (status, job) = f.publish(&f.implementer.id.clone()).unwrap();
        assert_eq!(status["status"], "publishing");
        assert!(job.is_some());
        assert!(f.open_items().is_empty());
    }

    /// The call waits for the human for `reason`: one item, written by the host, and no step.
    fn asks(f: &mut Fixture, reason: &str) -> Attention {
        let (status, job) = f.publish(&f.implementer.id.clone()).unwrap();
        assert!(job.is_none());
        assert_eq!(status["status"], "waiting_for_human");
        assert_eq!(status["step"], "push");
        assert_eq!(status["reason"], reason);
        assert!(
            status["next"]
                .as_str()
                .unwrap()
                .starts_with("Finish your turn.")
        );
        let items = f.open_items();
        assert_eq!(items.len(), 1);
        let request = f.ticket().publishing.unwrap();
        assert_eq!(request.waiting.as_deref(), Some(items[0].id.as_str()));
        assert_eq!(
            items[0].operation_id,
            format!("publish:{}:push", request.id)
        );
        assert_eq!(items[0].session_id, f.implementer.id);
        assert!(items[0].is_permission());
        items[0].clone()
    }

    #[test]
    fn an_approval_for_the_assistants_work_stays_in_the_inbox_and_the_assistant_is_told() {
        use workspace_core::assistant::conversation::CardKind;
        let mut f = fixture();
        // The fixture's project, made the Assistant's work: its coordinator's parent is the
        // Assistant.
        let assistant = f.host.assistant().unwrap();
        let mut project = f.host.project(&f.coordinator.project_id).unwrap();
        project.assistant_work = Some(AssistantWork {
            small: true,
            state: WorkState::Running,
            ended_at: None,
        });
        let coordinator = Session {
            parent_id: Some(assistant.id.clone()),
            ..f.coordinator.clone()
        };
        for (table, id, data) in [
            ("projects", &project.id, encode(&project).unwrap()),
            ("sessions", &coordinator.id, encode(&coordinator).unwrap()),
        ] {
            let sql = format!("UPDATE {table} SET data=?2 WHERE id=?1");
            f.host.db.execute(&sql, params![id, data]).unwrap();
        }
        f.host
            .db
            .execute(
                "UPDATE sessions SET parent_id=?2 WHERE id=?1",
                params![coordinator.id, assistant.id],
            )
            .unwrap();

        let item = asks(&mut f, "allowed-org is not an allowed owner");
        let told = f
            .host
            .messages(&assistant.id, None, 10)
            .unwrap()
            .pop()
            .unwrap();
        assert!(!told.from_human());
        assert!(
            told.body
                .contains("waits for the human's approval in the Inbox")
        );
        assert!(told.body.contains("Push this branch to allowed-org/app?"));
        let cards = f.host.conversation_cards().unwrap();
        assert_eq!(
            cards[0].kind,
            CardKind::Approval {
                project_id: project.id,
                attention_id: item.id
            }
        );
    }

    #[test]
    fn an_owner_that_is_not_allowed_asks_and_the_item_names_what_would_be_sent() {
        let mut f = fixture();
        let item = asks(&mut f, "allowed-org is not an allowed owner");
        let short = short_sha(&f.head()).to_owned();
        assert_eq!(
            item.prompt,
            format!(
                "Push this branch to allowed-org/app?\n\
                 Repository: allowed-org/app · private · allowed-org is not an allowed owner\n\
                 Branch: wiffletree/fix-contrast · not on GitHub yet\n\
                 Commit: {short} · 2 commits · 2 files changed, 2 insertions(+)\n\
                 Review: Cycle 1 passed at this commit · Correctness"
            )
        );
    }

    #[test]
    fn a_waiver_of_unreviewed_commits_at_the_cap_runs_where_the_owner_is_allowed() {
        let mut f = fixture();
        f.allow("allowed-org");
        let mut settings = f.host.settings().verification;
        settings.max_cycles = 1;
        f.host.set_verification(settings).unwrap();
        let late = f.commit("late.txt", "after");
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let publish = |f: &mut Fixture, waived: &str| {
            f.host.publish_ticket(
                &caller,
                &ticket,
                Some("Fix it"),
                Some("Why"),
                Some(waived),
                None,
            )
        };
        let refused = publish(&mut f, "Read nothing").unwrap_err().to_string();
        assert!(refused.contains(short_sha(&late)), "{refused}");

        let waiver = format!("Read {}; it holds up", short_sha(&late));
        let (status, job) = publish(&mut f, &waiver).unwrap();
        assert!(job.is_some());
        assert_eq!(status["status"], "publishing");
        assert!(status["waiver"].as_str().unwrap().contains(&waiver));
        assert!(f.open_items().is_empty());
        let request = f.ticket().publishing.unwrap();
        assert_eq!(request.waived.unwrap().commits, std::slice::from_ref(&late));
        assert_eq!(f.ticket().waived_commits, [late]);
    }

    #[test]
    fn a_waiver_of_unreviewed_commits_where_the_owner_is_not_allowed_asks_and_names_them() {
        let mut f = fixture();
        let mut settings = f.host.settings().verification;
        settings.max_cycles = 1;
        f.host.set_verification(settings).unwrap();
        let late = f.commit("late.txt", "after");
        let waiver = format!("Read {}; it holds up", short_sha(&late));
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let (status, job) = f
            .host
            .publish_ticket(
                &caller,
                &ticket,
                Some("Fix it"),
                Some("Why"),
                Some(&waiver),
                None,
            )
            .unwrap();
        assert!(job.is_none());
        assert_eq!(status["reason"], "allowed-org is not an allowed owner");
        let items = f.open_items();
        assert_eq!(items.len(), 1);
        for shown in [
            format!("Unreviewed commits: {}", short_sha(&late)),
            format!("Waiver: {waiver}"),
        ] {
            assert!(items[0].prompt.contains(&shown), "{}", items[0].prompt);
        }
        let request = f.ticket().publishing.unwrap();
        assert_eq!(request.waived.unwrap().commits, [late]);
    }

    #[test]
    fn an_allowed_owners_fork_an_unanswered_repository_and_a_blocked_review_all_ask() {
        let mut fork = fixture();
        fork.allow("allowed-org");
        fork.github("allowed-org/app", true);
        asks(&mut fork, "allowed-org/app is a fork that is not allowed");

        let mut unanswered = fixture();
        unanswered.allow("allowed-org");
        let mut repository = unanswered
            .host
            .ticket_repository(&unanswered.ticket())
            .unwrap();
        repository.github.as_mut().unwrap().facts = None;
        unanswered
            .host
            .db
            .execute(
                "UPDATE repositories SET data=?2 WHERE id=?1",
                params![repository.id, encode(&repository).unwrap()],
            )
            .unwrap();
        let item = asks(
            &mut unanswered,
            "GitHub has not answered for this repository",
        );
        assert!(item.prompt.contains("allowed-org/app · visibility unknown"));

        let mut blocked = fixture();
        blocked.allow("allowed-org");
        blocked.review(VerificationOutcome::Blocked);
        asks(&mut blocked, "the review ended blocked");
    }

    #[test]
    fn a_first_publish_creates_the_branch_opens_the_pull_request_and_tells_the_caller() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        let head = f.head();
        let title = "Fix $(rm -rf ~) \"quoted\" && `x` | ; 'y'";
        let body = "Why:\n- one\n- $HOME stays as written";
        let (caller, ticket) = (f.implementer.id.clone(), f.ticket.clone());
        let (_, step) = f
            .host
            .publish_ticket(&caller, &ticket, Some(title), Some(body), None, None)
            .unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(head.clone()));
        // One ref, to the request's URL, with nothing riding along.
        let refspec = format!("{head}:refs/heads/{BRANCH}");
        assert_eq!(
            remote.git_calls(),
            [
                vec!["ls-remote", ORIGIN, "refs/heads/wiffletree/fix-contrast"],
                vec![
                    "push",
                    "--no-follow-tags",
                    "--recurse-submodules=no",
                    ORIGIN,
                    &refspec
                ],
            ]
        );
        // Every value is its own argument, so shell characters arrive unchanged.
        assert_eq!(
            remote.github.lock().unwrap().created,
            [[
                "pr",
                "create",
                "--repo",
                "github.com/allowed-org/app",
                "--head",
                BRANCH,
                "--base",
                "main",
                "--title",
                title,
                "--body",
                body
            ]]
        );
        let ticket = f.ticket();
        assert_eq!(
            (ticket.pushed, ticket.publishing),
            (Some(head.clone()), None)
        );
        assert_eq!(
            results(&f.host),
            [(
                caller,
                format!(
                    "Pushed {BRANCH} at {} to allowed-org/app and opened PR #45: https://github.com/allowed-org/app/pull/45",
                    short_sha(&head)
                )
            )]
        );
        assert!(f.open_items().is_empty());
        let kinds: Vec<String> = f
            .host
            .activity(&f.coordinator.project_id, None, 50)
            .unwrap()
            .into_iter()
            .map(|a| a.kind)
            .collect();
        assert!(
            kinds.contains(&"ticket_pushed".into())
                && kinds.contains(&"pull_request_opened".into())
        );
    }

    /// A ticket whose first publish went through and whose PR #45 the watcher has seen.
    fn published() -> (Fixture, Remote) {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        watch_open_pr(&mut f, 45);
        (f, remote)
    }
    /// Publishes again to the open PR, and returns the result message.
    fn update(f: &mut Fixture, remote: &Remote) -> String {
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let (_, step) = f
            .host
            .publish_ticket(&caller, &ticket, None, None, None, None)
            .unwrap();
        drive(f, remote, step);
        results(&f.host).pop().unwrap().1
    }

    #[test]
    fn an_update_pushes_the_new_commit_to_the_open_pull_request_and_opens_nothing() {
        let (mut f, remote) = published();
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let head = f.commit("c.txt", "three\n");
        f.review(VerificationOutcome::Passed);
        let (status, step) = f
            .host
            .publish_ticket(&caller, &ticket, None, None, None, None)
            .unwrap();
        assert_eq!(status["steps"], json!(["push"]));
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(head.clone()));
        assert_eq!(remote.github.lock().unwrap().created.len(), 1);
        // A fast-forward needs no lease.
        assert!(
            remote
                .git_calls()
                .iter()
                .flatten()
                .all(|a| !a.starts_with("--force"))
        );
        assert_eq!(
            results(&f.host).pop().unwrap().1,
            format!(
                "Pushed {BRANCH} at {} to allowed-org/app. PR #45 (https://github.com/allowed-org/app/pull/45) has this commit.",
                short_sha(&head)
            )
        );
        assert!(f.open_items().is_empty());
        // The same commit again sends nothing.
        let pushes = |remote: &Remote| remote.git_calls().iter().filter(|c| c[0] == "push").count();
        let before = pushes(&remote);
        let again = update(&mut f, &remote);
        assert!(
            again.contains("GitHub already had") && again.contains("nothing needed pushing"),
            "{again}"
        );
        assert_eq!(pushes(&remote), before);
        assert!(remote.github.lock().unwrap().edited.is_empty());
    }

    fn edits(remote: &Remote) -> Vec<Vec<String>> {
        remote.github.lock().unwrap().edited.clone()
    }

    #[test]
    fn a_new_description_alone_edits_the_open_pull_request_without_pushing() {
        let (mut f, remote) = published();
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let before = pushes(&remote);
        let (status, step) = f
            .host
            .publish_ticket(&caller, &ticket, None, Some("New why"), None, None)
            .unwrap();
        assert_eq!(status["steps"], json!(["push", "pull request edit"]));
        drive(&mut f, &remote, step);
        assert_eq!(pushes(&remote), before);
        assert_eq!(
            edits(&remote),
            [[
                "pr",
                "edit",
                "45",
                "--repo",
                "github.com/allowed-org/app",
                "--body",
                "New why"
            ]]
        );
        assert_eq!(
            results(&f.host).pop().unwrap().1,
            format!(
                "Changed the description of PR #45 in allowed-org/app. GitHub's {BRANCH} is at {}.",
                short_sha(&f.head())
            )
        );
        assert!(f.ticket().publishing.is_none());
    }

    #[test]
    fn an_edit_pushes_first_when_githubs_branch_was_moved_back() {
        let (mut f, remote) = published();
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let head = f.head();
        let reference = format!("refs/heads/{BRANCH}");
        git(
            &remote.bare,
            &["update-ref", &reference, &format!("{head}~1")],
        );
        let (_, step) = f
            .host
            .publish_ticket(&caller, &ticket, None, Some("New why"), None, None)
            .unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(head));
        assert_eq!(edits(&remote).len(), 1);
    }

    #[test]
    fn a_new_title_with_new_commits_pushes_first_then_edits() {
        let (mut f, remote) = published();
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let head = f.commit("c.txt", "three\n");
        f.review(VerificationOutcome::Passed);
        let (status, step) = f
            .host
            .publish_ticket(&caller, &ticket, Some("Better title"), None, None, None)
            .unwrap();
        assert_eq!(status["steps"], json!(["push", "pull request edit"]));
        // The push runs alone; the edit is the step its result starts.
        let push = step.unwrap();
        assert_eq!(push.request.step, PublishStep::Push);
        let edit = f
            .host
            .record_published(run(&push, &remote.tools))
            .unwrap()
            .unwrap();
        assert_eq!(remote.branch(BRANCH), Some(head.clone()));
        assert!(edits(&remote).is_empty());
        assert_eq!(edit.request.step, PublishStep::EditPullRequest);
        drive(&mut f, &remote, Some(edit));
        assert_eq!(edits(&remote)[0][5..], ["--title", "Better title"]);
        assert!(
            results(&f.host)
                .pop()
                .unwrap()
                .1
                .starts_with("Changed the title of PR #45")
        );
    }

    #[test]
    fn a_failed_edit_says_the_push_landed() {
        let (mut f, remote) = published();
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let head = f.commit("c.txt", "three\n");
        f.review(VerificationOutcome::Passed);
        remote.github.lock().unwrap().edit_error = Some("HTTP 403".into());
        let (_, step) = f
            .host
            .publish_ticket(&caller, &ticket, Some("T"), Some("B"), None, None)
            .unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(head.clone()));
        assert_eq!(
            results(&f.host).pop().unwrap().1,
            format!(
                "Publishing {BRANCH} to allowed-org/app failed: gh pr edit failed: HTTP 403. GitHub's branch is at {}; PR #45's title and description were not changed.",
                short_sha(&head)
            )
        );
    }

    #[test]
    fn an_invalid_title_for_an_open_pull_request_is_refused() {
        let (mut f, remote) = published();
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let long = "x".repeat(TITLE_CHARS + 1);
        for title in ["Two\nlines", " ", long.as_str()] {
            let result = f
                .host
                .publish_ticket(&caller, &ticket, Some(title), None, None, None);
            refused(&mut f, result, "one-line title");
        }
        assert!(edits(&remote).is_empty());
    }

    #[test]
    fn a_waiting_edit_shows_its_words_and_another_description_replaces_it() {
        let mut f = fixture();
        let remote = remote(&f);
        let caller = f.implementer.id.clone();
        f.publish(&caller).unwrap();
        answer(&mut f, &remote, "approved");
        answer(&mut f, &remote, "approved");
        watch_open_pr(&mut f, 45);
        let ticket = f.ticket.clone();
        let (status, step) = f
            .host
            .publish_ticket(
                &caller,
                &ticket,
                Some("New title"),
                Some("First"),
                None,
                None,
            )
            .unwrap();
        assert!(step.is_none());
        // GitHub already has the commit, so approving the push sends nothing; the edit is its
        // own approval.
        assert_eq!(status["step"], "push");
        let before = pushes(&remote);
        answer(&mut f, &remote, "approved");
        assert_eq!(pushes(&remote), before);
        let first = waiting_item(&f);
        let request = f.ticket().publishing.unwrap();
        assert_eq!(
            first.operation_id,
            format!("publish:{}:pull_request_edit", request.id)
        );
        assert!(
            first
                .prompt
                .starts_with("Change the title and description of PR #45 in allowed-org/app?\n")
                && first.prompt.contains("\nTitle: New title\n"),
            "{}",
            first.prompt
        );
        let card = waiting_card(
            &f.ticket(),
            &request,
            &f.host.ticket_repository(&f.ticket()).unwrap(),
            &[],
            &DownCauses::new(),
        );
        assert_eq!(card.description.as_deref(), Some("First"));
        // The same call again waits on the same item; another description replaces it.
        f.host
            .publish_ticket(
                &caller,
                &ticket,
                Some("New title"),
                Some("First"),
                None,
                None,
            )
            .unwrap();
        assert_eq!(waiting_item(&f).id, first.id);
        f.host
            .publish_ticket(
                &caller,
                &ticket,
                Some("New title"),
                Some("Second"),
                None,
                None,
            )
            .unwrap();
        assert_ne!(waiting_item(&f).id, first.id);
        let withdrawn = results(&f.host).pop().unwrap().1;
        assert!(withdrawn.contains("was withdrawn"), "{withdrawn}");
        answer(&mut f, &remote, "approved");
        answer(&mut f, &remote, "approved");
        assert_eq!(
            edits(&remote),
            [[
                "pr",
                "edit",
                "45",
                "--repo",
                "github.com/allowed-org/app",
                "--title",
                "New title",
                "--body",
                "Second"
            ]]
        );
    }

    #[test]
    fn a_passed_re_check_pushes_to_the_open_pull_request_without_asking() {
        let (mut f, remote) = published();
        let head = f.commit("c.txt", "three\n");
        f.review(VerificationOutcome::Passed);
        let mut ticket = f.ticket();
        ticket.verification.as_mut().unwrap().level = Some(CycleLevel {
            name: "Light".into(),
            kind: LevelKind::Recheck,
        });
        f.host.save_ticket(&ticket).unwrap();

        let result = update(&mut f, &remote);

        assert!(result.starts_with("Pushed "), "{result}");
        assert_eq!(remote.branch(BRANCH), Some(head));
        assert!(f.open_items().is_empty());
    }

    #[test]
    fn a_rebased_branch_replaces_what_the_host_pushed() {
        let (mut f, remote) = published();
        let pushed = f.head();
        git(&f.worktree, &["commit", "-q", "--amend", "-m", "reworded"]);
        let rebased = f.head();
        let result = update(&mut f, &remote);
        assert!(result.starts_with("Pushed "), "{result}");
        assert_eq!(remote.branch(BRANCH), Some(rebased.clone()));
        let lease = format!("--force-with-lease=refs/heads/{BRANCH}:{pushed}");
        assert!(remote.git_calls().last().unwrap().contains(&lease));
        assert_eq!(f.ticket().pushed, Some(rebased));
    }

    /// Pushes a commit to the ticket's branch on the remote from another clone.
    pub(crate) fn push_from_elsewhere(f: &Fixture, remote: &Remote) -> String {
        let clone = f.home.path().join("elsewhere");
        let bare = remote.bare.to_str().unwrap();
        git(
            f.home.path(),
            &[
                "clone",
                "-q",
                "--branch",
                BRANCH,
                bare,
                clone.to_str().unwrap(),
            ],
        );
        git(
            &clone,
            &["commit", "-q", "--allow-empty", "-m", "someone else"],
        );
        git(&clone, &["push", "-q", "origin", BRANCH]);
        git(&clone, &["rev-parse", "HEAD"])
    }

    #[test]
    fn commits_the_host_did_not_push_are_never_overwritten() {
        let (mut f, remote) = published();
        let theirs = push_from_elsewhere(&f, &remote);
        git(&f.worktree, &["commit", "-q", "--amend", "-m", "reworded"]);
        for pushed in [f.ticket().pushed, None] {
            // Neither the host's record nor the branch's own history knows their commit.
            let mut ticket = f.ticket();
            ticket.pushed = pushed;
            f.host.save_ticket(&ticket).unwrap();
            let result = update(&mut f, &remote);
            assert_eq!(
                result,
                format!(
                    "Publishing {BRANCH} to allowed-org/app failed: GitHub's {BRANCH} has commits Wiffletree did not push; fetch them and verify again. Nothing was pushed."
                )
            );
            assert_eq!(remote.branch(BRANCH), Some(theirs.clone()));
        }
        assert!(remote.git_calls().iter().filter(|c| c[0] == "push").count() == 1);
    }

    #[test]
    fn a_branch_an_agents_shell_pushed_is_adopted_after_a_rebase() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        // Before the host published tickets, the agent pushed the branch from its shell.
        let shell_pushed = f.head();
        let bare = remote.bare.to_str().unwrap().to_owned();
        git(
            &f.worktree,
            &["push", "-q", &bare, &format!("HEAD:refs/heads/{BRANCH}")],
        );
        watch_open_pr(&mut f, 45);
        git(&f.worktree, &["commit", "-q", "--amend", "-m", "reworded"]);
        let rebased = f.head();
        assert_eq!(f.ticket().pushed, None);
        let result = update(&mut f, &remote);
        assert!(result.starts_with("Pushed "), "{result}");
        assert_eq!(remote.branch(BRANCH), Some(rebased));
        // The lease names the exact head that was once this branch's tip here.
        let lease = format!("--force-with-lease=refs/heads/{BRANCH}:{shell_pushed}");
        assert!(remote.git_calls().last().unwrap().contains(&lease));
    }

    /// Pushes the worktree's HEAD to the ticket's branch on the remote, as the guard lets the
    /// implementer's shell do.
    fn implementer_pushes(f: &Fixture, remote: &Remote) -> String {
        let bare = remote.bare.to_str().unwrap();
        let destination = format!("HEAD:refs/heads/{BRANCH}");
        git(&f.worktree, &["push", "-q", bare, &destination]);
        f.head()
    }

    #[test]
    fn the_implementers_push_of_the_reviewed_commit_opens_the_pull_request_without_pushing() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        let pushed = implementer_pushes(&f, &remote);
        let (_, step) = f.publish(&f.implementer.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(pushed));
        assert_eq!(pushes(&remote), 0);
        assert_eq!(remote.github.lock().unwrap().created.len(), 1);
    }

    #[test]
    fn the_implementers_push_of_an_earlier_commit_is_pushed_over_as_usual() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        let earlier = implementer_pushes(&f, &remote);
        let reviewed = f.commit("c.txt", "three\n");
        f.review(VerificationOutcome::Passed);
        let (_, step) = f.publish(&f.implementer.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(reviewed));
        let push = remote
            .git_calls()
            .into_iter()
            .find(|c| c[0] == "push")
            .unwrap();
        assert!(
            push.iter().all(|arg| !arg.starts_with("--force")),
            "{push:?}"
        );
        assert!(is_ancestor(&f.worktree, &earlier, &f.head()));
        assert_eq!(remote.github.lock().unwrap().created.len(), 1);
    }

    #[test]
    fn only_an_implementer_of_an_allowed_owner_may_push_its_unprotected_branch() {
        let mut f = fixture();
        let branch = f.ticket().branch;
        let ticket = f.ticket.clone();
        let may_push =
            |f: &Fixture, session: &Session| f.host.push_branch(session, Some(&ticket)).unwrap();
        assert_eq!(may_push(&f, &f.implementer), None);
        f.allow("allowed-org");
        assert_eq!(may_push(&f, &f.implementer), Some(branch.clone()));
        assert_eq!(f.host.push_branch(&f.implementer, None).unwrap(), None);
        for role in [Role::Reviewer, Role::Tester] {
            let verifier = f
                .host
                .assign_ticket(&ticket, role, Provider::Claude, "Check", None)
                .unwrap();
            assert_eq!(may_push(&f, &verifier), None);
        }
        assert_eq!(may_push(&f, &f.coordinator), None);
        // Once its pull request is open, a push would add unreviewed commits to it.
        watch_open_pr(&mut f, 45);
        assert_eq!(may_push(&f, &f.implementer), None);
        let mut ticket_record = f.ticket();
        ticket_record.pull_request = None;
        f.host.save_ticket(&ticket_record).unwrap();
        assert_eq!(may_push(&f, &f.implementer), Some(branch.clone()));
        let repository = f.ticket().repository_id;
        f.host
            .set_protected_branch(&repository, &branch, true)
            .unwrap();
        assert_eq!(may_push(&f, &f.implementer), None);
    }

    #[test]
    fn the_push_goes_to_the_url_the_request_froze_when_origin_is_repointed() {
        let mut f = fixture();
        let mut remote = remote(&f);
        f.allow("allowed-org");
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        let job = step.unwrap();
        let other_url = "git@github.com:other-org/app.git";
        let other = f.home.path().join("other.git");
        git(
            f.home.path(),
            &["init", "-q", "--bare", other.to_str().unwrap()],
        );
        remote
            .github
            .lock()
            .unwrap()
            .urls
            .push((other_url.into(), other.to_str().unwrap().into()));
        // `origin` is repointed after the last check, at the moment Git is started for the push.
        let (send, repository) = (remote.tools.git.clone(), f.repository.clone());
        remote.tools.git = Arc::new(move |path, args| {
            if args[0] == "push" {
                git(&repository, &["remote", "set-url", "origin", other_url]);
            }
            send(path, args)
        });
        // The push names the frozen URL, so it cannot follow `origin`.
        assert!(matches!(
            push(&job, &remote.tools),
            StepResult::Pushed { already: false }
        ));
        assert_eq!(remote.branch(BRANCH), Some(f.head()));
        assert!(refs(&other).is_empty());
        // A step that starts after the repointing sends nothing: its own check sees it.
        git(
            &remote.bare,
            &["update-ref", "-d", &format!("refs/heads/{BRANCH}")],
        );
        let outcome = run(&job, &remote.tools);
        assert!(matches!(&outcome.result, StepResult::Changed(changed)
                if changed.starts_with("origin now names other-org/app")),);
        assert!(remote.branch(BRANCH).is_none() && refs(&other).is_empty());
    }

    #[test]
    fn git_configuration_is_read_in_the_worktree_where_the_push_runs() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        // A rule only the ticket's worktree has sends origin's URL somewhere else; the main
        // checkout's origin and configuration are unchanged.
        let unchecked = f.home.path().join("unchecked.git");
        git(
            f.home.path(),
            &["init", "-q", "--bare", unchecked.to_str().unwrap()],
        );
        git(
            &f.repository,
            &["config", "extensions.worktreeConfig", "true"],
        );
        let rule = format!("url.{}.insteadOf", unchecked.display());
        git(&f.worktree, &["config", "--worktree", &rule, ORIGIN]);
        assert!(matches!(
            repositories::read_origin(&f.repository),
            repositories::Origin::GitHub { push_url, .. } if push_url == ORIGIN
        ));
        let result = f.publish(&f.coordinator.id.clone());
        refused(&mut f, result, "has no GitHub origin");
        assert!(refs(&unchecked).is_empty() && remote.git_calls().is_empty());
        // The same rule added after a request was accepted is seen before anything is sent.
        git(&f.worktree, &["config", "--worktree", "--unset", &rule]);
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        git(&f.worktree, &["config", "--worktree", &rule, ORIGIN]);
        let outcome = run(&step.unwrap(), &remote.tools);
        assert!(matches!(&outcome.result, StepResult::Changed(changed)
                if changed.contains("has no GitHub origin")),);
        assert!(refs(&unchecked).is_empty() && remote.branch(BRANCH).is_none());
    }

    /// A fake `gh` that changes something each time GitHub is asked about the repository, as
    /// happens while a step waits for that answer.
    fn while_github_is_asked(remote: &mut Remote, change: impl Fn() + Send + Sync + 'static) {
        let github = remote.tools.gh.clone();
        remote.tools.gh = Arc::new(move |path, args| {
            if args[..2] == ["api", "graphql"] {
                change();
            }
            github(path, args)
        });
    }

    #[test]
    fn a_worktree_that_changes_while_github_is_asked_sends_nothing() {
        let mut f = fixture();
        let mut remote = remote(&f);
        f.allow("allowed-org");
        let caller = f.coordinator.id.clone();
        let (_, step) = f.publish(&caller).unwrap();
        let worktree = f.worktree.clone();
        while_github_is_asked(&mut remote, move || {
            git(&worktree, &["checkout", "-q", "-b", "other"]);
        });
        let outcome = run(&step.unwrap(), &remote.tools);
        assert!(matches!(&outcome.result, StepResult::Changed(changed)
                if changed.starts_with("The worktree is on other, not the ticket's branch")),);
        assert!(remote.branch(BRANCH).is_none() && pushes(&remote) == 0);
        assert!(f.host.record_published(outcome).unwrap().is_none());
        assert!(f.ticket().publishing.is_none());
        assert_eq!(
            results(&f.host),
            [(
                caller,
                format!(
                    "The worktree is on other, not the ticket's branch {BRANCH}. Nothing was pushed. Call publish_ticket again for what is current."
                )
            )]
        );
    }

    #[test]
    fn a_review_that_starts_or_a_ticket_that_closes_before_the_send_sends_nothing() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        // A new verification cycle started after the host's own check.
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        let job = step.unwrap();
        let mut ticket = f.ticket();
        let publishing = ticket.publishing.clone();
        f.review(VerificationOutcome::Running);
        let outcome = run(&job, &remote.tools);
        assert!(matches!(&outcome.result, StepResult::Changed(changed)
                if changed.starts_with("Verification cycle 2 is still running")),);
        // The ticket's request was replaced by another.
        f.review(VerificationOutcome::Passed);
        ticket = f.ticket();
        ticket.publishing = publishing.map(|request| PublishRequest {
            id: "another".into(),
            ..request
        });
        f.host.save_ticket(&ticket).unwrap();
        let outcome = run(&job, &remote.tools);
        assert!(matches!(&outcome.result, StepResult::Changed(changed)
                if changed == "This publish request is no longer the ticket's running one"),);
        assert!(remote.branch(BRANCH).is_none() && pushes(&remote) == 0);
    }

    #[test]
    fn a_head_that_moves_before_the_pull_request_is_opened_opens_nothing() {
        let mut f = fixture();
        let mut remote = remote(&f);
        f.allow("allowed-org");
        let caller = f.coordinator.id.clone();
        let (_, step) = f.publish(&caller).unwrap();
        let pushed = f.head();
        let open = f
            .host
            .record_published(run(&step.unwrap(), &remote.tools))
            .unwrap()
            .unwrap();
        assert_eq!(open.request.step, PublishStep::OpenPullRequest);
        // Changes the review never saw arrive while GitHub is asked.
        let worktree = f.worktree.clone();
        while_github_is_asked(&mut remote, move || {
            fs::write(worktree.join("late.txt"), "late\n").unwrap();
            git(&worktree, &["add", "."]);
            git(&worktree, &["commit", "-q", "-m", "late"]);
        });
        let outcome = run(&open, &remote.tools);
        assert!(matches!(&outcome.result, StepResult::Changed(_)));
        assert!(remote.github.lock().unwrap().created.is_empty());
        f.host.record_published(outcome).unwrap();
        let told = results(&f.host).pop().unwrap().1;
        assert!(
            told.starts_with("The worktree's changes differ from the verified commit")
                && told.ends_with(&format!(
                    "The branch was pushed at {}; no pull request was opened. Call publish_ticket again for what is current.",
                    short_sha(&pushed)
                )),
            "{told}"
        );
    }

    /// Fills the session's queue to the cap every other message is refused at.
    fn fill_queue(f: &mut Fixture, session: &str) {
        f.host.db.execute_batch("BEGIN").unwrap();
        for n in 0..1024 {
            f.host
                .db
                .execute(
                    "INSERT INTO messages(id,project_id,sender,recipient,body,receipt,created_at,attachments,quiet) VALUES (?1,?2,NULL,?3,'waiting','queued',?4,'[]',0)",
                    params![format!("filler-{n}"), f.coordinator.project_id, session, now()],
                )
                .unwrap();
        }
        f.host.db.execute_batch("COMMIT").unwrap();
        let refused = f
            .host
            .send("one-more", None, session, "waiting")
            .unwrap_err();
        assert!(refused.to_string().contains("queue is full"), "{refused}");
    }

    #[test]
    fn a_full_queue_does_not_lose_a_requests_result() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        let caller = f.coordinator.id.clone();
        fill_queue(&mut f, &caller);
        // GitHub cannot be reached, so the request ends with a failure to report.
        remote.github.lock().unwrap().answer = None;
        let (_, step) = f.publish(&caller).unwrap();
        drive(&mut f, &remote, step);
        let told = results(&f.host);
        assert_eq!(told.len(), 1);
        assert!(
            told[0]
                .1
                .contains("GitHub could not confirm the repository")
        );
        assert!(f.ticket().publishing.is_none());
        // A denial is delivered the same way.
        f.host.set_owner_allowed("allowed-org", false).unwrap();
        f.publish(&caller).unwrap();
        answer(&mut f, &remote, "denied");
        assert_eq!(results(&f.host).len(), 2);
    }

    #[test]
    fn a_result_that_cannot_be_queued_keeps_the_request_for_the_next_start() {
        let mut f = fixture();
        f.allow("allowed-org");
        let caller = f.coordinator.id.clone();
        let (_, step) = f.publish(&caller).unwrap();
        assert!(step.is_some());
        // A message without text is refused whatever the queue holds.
        let mut ticket = f.ticket();
        let kept = f.host.end_request(&mut ticket, " ", None).unwrap_err();
        assert!(
            format!("{kept:#}").contains("so the request is kept"),
            "{kept:#}"
        );
        assert!(ticket.publishing.is_some() && f.ticket().publishing.is_some());
        assert!(results(&f.host).is_empty());
        // The next start ends it and tells its caller.
        let f = restart(f);
        assert!(f.ticket().publishing.is_none());
        let told = results(&f.host);
        assert_eq!(told.len(), 1);
        assert!(
            told[0].0 == caller && told[0].1.contains("was interrupted"),
            "{told:?}"
        );
    }

    /// Makes the fake `gh` answer as under `GH_HOST=ghe.example.invalid`: a call that does not
    /// name github.com reaches that host, which has a repository of the same name that is not a
    /// fork and would take the pull request.
    fn under_gh_host(remote: &mut Remote) {
        let github = remote.tools.gh.clone();
        remote.tools.gh = Arc::new(move |path, args| {
            let api = args[..2] == ["api", "graphql"];
            let names_github = match api {
                true => args
                    .windows(2)
                    .any(|pair| pair == ["--hostname", "github.com"]),
                false => args
                    .windows(2)
                    .any(|pair| pair[0] == "--repo" && pair[1].starts_with("github.com/")),
            };
            if names_github {
                return github(path, args);
            }
            let output = match api {
                true => json!({"data": {"r0": {"nameWithOwner": "allowed-org/app",
                    "isFork": false, "visibility": "PRIVATE", "parent": null,
                    "owner": {"__typename": "Organization"}}}})
                .to_string(),
                false => "https://ghe.example.invalid/allowed-org/app/pull/9\n".to_owned(),
            };
            Ok(runtime::GhAnswer {
                status: exit(0),
                output,
                error: String::new(),
            })
        });
    }

    #[test]
    fn gh_host_cannot_change_the_github_that_is_asked_or_that_gets_the_pull_request() {
        // github.com says the repository has become a fork; the other host says it is not.
        let mut f = fixture();
        let mut remote = remote(&f);
        f.allow("allowed-org");
        remote.github.lock().unwrap().answer = Some(("allowed-org/app".into(), true));
        under_gh_host(&mut remote);
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        assert!(remote.branch(BRANCH).is_none());
        assert!(
            results(&f.host)[0]
                .1
                .starts_with("GitHub now reports allowed-org/app as a fork.")
        );
        // The pull request is opened on github.com.
        let mut f = fixture();
        let mut remote = self::remote(&f);
        f.allow("allowed-org");
        under_gh_host(&mut remote);
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        let created = remote.github.lock().unwrap().created.clone();
        assert_eq!(created.len(), 1);
        assert_eq!(created[0][2..4], ["--repo", "github.com/allowed-org/app"]);
        let told = results(&f.host).pop().unwrap().1;
        assert!(
            told.ends_with("opened PR #45: https://github.com/allowed-org/app/pull/45"),
            "{told}"
        );
    }

    #[test]
    fn only_the_tickets_branch_is_pushed_whatever_git_is_configured_to_do() {
        let mut f = fixture();
        let mut remote = remote(&f);
        f.allow("allowed-org");
        let home = f.home.path().to_owned();
        // A submodule with a commit its own remote does not have.
        let library = home.join("library.git");
        let seed = home.join("seed");
        git(
            &home,
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                library.to_str().unwrap(),
            ],
        );
        git(
            &home,
            &[
                "clone",
                "-q",
                library.to_str().unwrap(),
                seed.to_str().unwrap(),
            ],
        );
        git(&seed, &["commit", "-q", "--allow-empty", "-m", "library"]);
        git(&seed, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
        let library_head = git(&library, &["rev-parse", "refs/heads/main"]);
        git(
            &f.worktree,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "--quiet",
                "add",
                library.to_str().unwrap(),
                "library",
            ],
        );
        crate::test_support::without_background_maintenance(&f.worktree.join("library"));
        git(
            &f.worktree.join("library"),
            &["commit", "-q", "--allow-empty", "-m", "unpushed"],
        );
        f.commit("library.txt", "uses the library\n");
        // An annotated tag the remote lacks, and another local branch.
        git(&f.worktree, &["tag", "-a", "v1", "-m", "v1"]);
        git(&f.worktree, &["branch", "side"]);
        f.review(VerificationOutcome::Passed);
        // Every setting that makes a push send more, in the repository's and the user's config.
        let global = home.join("gitconfig");
        let hostile = [
            ("push.followTags", "true"),
            ("push.recurseSubmodules", "on-demand"),
            ("push.default", "matching"),
            ("remote.origin.push", "refs/heads/*:refs/heads/*"),
            ("remote.origin.mirror", "true"),
        ];
        for (key, value) in hostile {
            git(&f.repository, &["config", key, value]);
            git(
                &home,
                &["config", "--file", global.to_str().unwrap(), key, value],
            );
        }
        let urls = remote.github.lock().unwrap().urls.clone();
        remote.tools.git = Arc::new(move |path, args| {
            // The same commands, run under the hostile user configuration.
            let local: Vec<&str> = args
                .iter()
                .map(|arg| {
                    urls.iter()
                        .find(|(url, _)| url == arg)
                        .map_or(*arg, |(_, bare)| bare.as_str())
                })
                .collect();
            assert!(
                local
                    .iter()
                    .all(|a| !a.contains("github.com") && *a != "origin")
            );
            let output = std::process::Command::new("git")
                .arg("-C")
                .arg(path)
                .args(&local)
                .env("GIT_CONFIG_GLOBAL", &global)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()?;
            Ok(runtime::GitAnswer {
                status: output.status,
                output: String::from_utf8(output.stdout)?,
                error: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            })
        });
        let before = refs(&remote.bare);
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        let result = results(&f.host).pop().unwrap().1;
        assert!(result.starts_with("Pushed "), "{result}");
        let mut expected = before;
        expected.push((format!("refs/heads/{BRANCH}"), f.head()));
        expected.sort();
        assert_eq!(
            refs(&remote.bare),
            expected,
            "the destination gained exactly one ref"
        );
        assert_eq!(
            git(&library, &["rev-parse", "refs/heads/main"]),
            library_head,
            "the submodule's commit stayed here"
        );
    }

    #[test]
    fn a_transferred_repository_is_not_pushed_to_and_the_next_call_is_decided_on_its_new_owner() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        // Recorded yesterday as allowed-org/app; GitHub has since moved it, and the old URL
        // still answers.
        remote.github.lock().unwrap().answer = Some(("other-org/app".into(), false));
        let (status, step) = f.publish(&f.implementer.id.clone()).unwrap();
        assert_eq!(status["status"], "publishing");
        drive(&mut f, &remote, step);
        assert!(remote.branch(BRANCH).is_none() && remote.git_calls().is_empty());
        assert_eq!(
            results(&f.host),
            [(
                f.implementer.id.clone(),
                "GitHub now reports allowed-org/app as other-org/app. Nothing was pushed. Call publish_ticket again: it will be decided on where the repository is now.".to_owned()
            )]
        );
        let repository = f.host.ticket_repository(&f.ticket()).unwrap();
        assert_eq!(owner_entry(&repository).as_deref(), Some("other-org"));
        // The owner it is under now is not allowed, so the next call waits for the human.
        let (status, step) = f.publish(&f.implementer.id.clone()).unwrap();
        assert!(step.is_none());
        assert_eq!(status["repository"], "other-org/app");
        assert_eq!(status["reason"], "other-org is not an allowed owner");
        let items = f.open_items();
        assert!(
            items[0]
                .prompt
                .starts_with("Push this branch to other-org/app?"),
            "{}",
            items[0].prompt
        );
    }

    #[test]
    fn a_repository_that_became_a_fork_is_not_pushed_to() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        remote.github.lock().unwrap().answer = Some(("allowed-org/app".into(), true));
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        assert!(remote.branch(BRANCH).is_none());
        assert!(
            results(&f.host)[0]
                .1
                .starts_with("GitHub now reports allowed-org/app as a fork. Nothing was pushed.")
        );
        let (status, _) = f.publish(&f.coordinator.id.clone()).unwrap();
        assert_eq!(
            status["reason"],
            "allowed-org/app is a fork that is not allowed"
        );
    }

    #[test]
    fn nothing_is_sent_when_github_cannot_confirm_the_repository() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        remote.github.lock().unwrap().answer = None;
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        assert!(remote.branch(BRANCH).is_none() && remote.git_calls().is_empty());
        assert_eq!(
            results(&f.host)[0].1,
            format!(
                "Publishing {BRANCH} to allowed-org/app failed: GitHub could not confirm the repository: error connecting to api.github.com. Nothing was pushed."
            )
        );
        // The earlier answer stands.
        let repository = f.host.ticket_repository(&f.ticket()).unwrap();
        assert_eq!(owner_entry(&repository).as_deref(), Some("allowed-org"));
    }

    #[test]
    fn an_approved_step_sends_nothing_either_when_github_cannot_confirm_the_repository() {
        let mut f = fixture();
        let remote = remote(&f);
        f.publish(&f.implementer.id.clone()).unwrap();
        remote.github.lock().unwrap().answer = None;
        answer(&mut f, &remote, "approved");
        assert!(remote.git_calls().is_empty() && f.ticket().publishing.is_none());
        let told = results(&f.host).pop().unwrap().1;
        assert!(
            told.contains("GitHub could not confirm the repository"),
            "{told}"
        );
        assert!(told.ends_with("Nothing was pushed."), "{told}");
    }

    /// Makes the remote reject every push, as GitHub does without credentials.
    fn reject_pushes(remote: &Remote, reject: bool) {
        let hook = remote.bare.join("hooks/pre-receive");
        if reject {
            fs::create_dir_all(hook.parent().unwrap()).unwrap();
            fs::write(&hook, "#!/bin/sh\necho 'Permission denied' >&2\nexit 1\n").unwrap();
            fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))
                .unwrap();
        } else {
            fs::remove_file(&hook).unwrap();
        }
    }

    #[test]
    fn a_failed_push_is_reported_with_gits_error_and_each_retry_gets_its_own_result() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        reject_pushes(&remote, true);
        let (implementer, coordinator) = (f.implementer.id.clone(), f.coordinator.id.clone());
        let (_, step) = f.publish(&implementer).unwrap();
        drive(&mut f, &remote, step);
        let failed = results(&f.host);
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0].0, implementer);
        assert!(
            failed[0].1.starts_with(&format!(
                "Publishing {BRANCH} to allowed-org/app failed: git push failed: ! [remote rejected]"
            )) && failed[0].1.ends_with(". Nothing was pushed."),
            "{}",
            failed[0].1
        );
        assert!(f.ticket().publishing.is_none() && f.ticket().pushed.is_none());
        // The same commit again is a new request with its own result.
        let (_, step) = f.publish(&implementer).unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(results(&f.host).len(), 2);
        // The coordinator retries once the cause is fixed, and gets the result of its own request.
        reject_pushes(&remote, false);
        let (_, step) = f.publish(&coordinator).unwrap();
        drive(&mut f, &remote, step);
        let all = results(&f.host);
        assert_eq!(all.len(), 3);
        assert_eq!(all[2].0, coordinator);
        assert!(
            all[2].1.starts_with("Pushed ") && all[2].1.contains("opened PR #45"),
            "{}",
            all[2].1
        );
    }

    #[test]
    fn a_pull_request_that_cannot_be_opened_says_the_branch_was_pushed() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        remote.github.lock().unwrap().create_error = Some("pull request create failed: GraphQL: No commits between main and wiffletree/fix-contrast".into());
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        let head = f.head();
        assert_eq!(
            results(&f.host)[0].1,
            format!(
                "Publishing {BRANCH} to allowed-org/app failed: gh pr create failed: pull request create failed: GraphQL: No commits between main and wiffletree/fix-contrast. The branch was pushed at {}; no pull request was opened.",
                short_sha(&head)
            )
        );
        assert_eq!(f.ticket().pushed, Some(head));
    }

    #[test]
    fn a_pull_request_stopped_at_its_deadline_is_not_reported_as_not_opened() {
        let mut f = fixture();
        let mut remote = remote(&f);
        f.allow("allowed-org");
        let answers = remote.tools.gh.clone();
        remote.tools.gh = Arc::new(move |path, args| match args[..2] {
            // As `runtime::gh_answer` answers when it kills `gh` at its deadline.
            ["pr", "create"] => bail!("gh could not run: Git query timed out"),
            _ => answers(path, args),
        });
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        let head = f.head();
        assert_eq!(
            results(&f.host).pop().unwrap().1,
            format!(
                "Opening the pull request for {BRANCH} in allowed-org/app did not finish within 30 seconds and was stopped. The branch was pushed at {}; the pull request may or may not have been opened. Call publish_ticket again; repeating it is safe.",
                short_sha(&head)
            )
        );
        let ticket = f.ticket();
        assert_eq!((ticket.pushed, ticket.publishing), (Some(head), None));
    }

    #[test]
    fn a_step_interrupted_by_a_restart_is_reported_and_publishing_again_is_safe() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        let caller = f.implementer.id.clone();
        let head = f.head();
        // The host stops after the push reached GitHub and before it recorded the result.
        let (_, step) = f.publish(&caller).unwrap();
        let _unrecorded = run(&step.unwrap(), &remote.tools);
        let mut f = restart(f);
        assert!(f.ticket().publishing.is_none());
        assert_eq!(
            results(&f.host),
            [(
                caller.clone(),
                format!(
                    "Publishing {BRANCH} to allowed-org/app was interrupted when Wiffletree stopped. The push may or may not have reached GitHub. Call publish_ticket again; repeating it is safe."
                )
            )]
        );
        // Calling again pushes nothing new, and this time the host stops after the pull request
        // was opened.
        let (_, step) = f.publish(&caller).unwrap();
        let next = f
            .host
            .record_published(run(&step.unwrap(), &remote.tools))
            .unwrap();
        assert_eq!(
            remote.git_calls().iter().filter(|c| c[0] == "push").count(),
            1
        );
        let _unrecorded = run(&next.unwrap(), &remote.tools);
        let mut f = restart(f);
        let interrupted = results(&f.host).pop().unwrap().1;
        assert!(
            interrupted.contains(&format!(
                "The branch was pushed at {}; the pull request may or may not have been opened.",
                short_sha(&head)
            )),
            "{interrupted}"
        );
        // GitHub refuses a second pull request for the branch, and the caller is told.
        remote.github.lock().unwrap().create_error = Some(format!(
            "a pull request for branch \"{BRANCH}\" into branch \"main\" already exists"
        ));
        let (_, step) = f.publish(&caller).unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(head));
        assert_eq!(
            remote.git_calls().iter().filter(|c| c[0] == "push").count(),
            1
        );
        let last = results(&f.host).pop().unwrap().1;
        assert!(
            last.contains("already exists") && last.contains("no pull request was opened"),
            "{last}"
        );
        // A restart with nothing running tells nobody anything.
        let count = results(&f.host).len();
        let f = restart(f);
        assert_eq!(results(&f.host).len(), count);
    }

    /// Answers the ticket's waiting item as the human, as the service does, and runs what
    /// follows.
    fn answer(f: &mut Fixture, remote: &Remote, answer: &str) {
        let item = f.ticket().publishing.unwrap().waiting.unwrap();
        f.host.resolve_attention(&item, answer).unwrap();
        let step = f.host.answer_publish(&item, answer == "approved").unwrap();
        drive(f, remote, step);
    }
    /// The one approval that waits, beside any note.
    fn waiting_item(f: &Fixture) -> Attention {
        let items: Vec<Attention> = (f.open_items().into_iter())
            .filter(Attention::is_permission)
            .collect();
        assert_eq!(items.len(), 1, "{items:?}");
        assert_eq!(
            f.ticket().publishing.unwrap().waiting,
            Some(items[0].id.clone())
        );
        items[0].clone()
    }
    fn pushes(remote: &Remote) -> usize {
        remote.git_calls().iter().filter(|c| c[0] == "push").count()
    }
    fn finding(id: &str, severity: Severity, status: EntryStatus) -> LedgerEntry {
        LedgerEntry {
            id: id.into(),
            finding: Finding {
                severity,
                location: format!("src/{}.rs:412", id.to_lowercase()),
                summary: format!("{id} is still wrong."),
                trigger: "Switch projects".into(),
                evidence: "Seen".into(),
            },
            focus: "Correctness".into(),
            cycle: 1,
            round: 1,
            status,
            reason: None,
        }
    }
    /// Ends the review blocked with open findings F4 and F6 beside a fixed and a settled one.
    fn block_review(f: &mut Fixture) {
        f.review(VerificationOutcome::Blocked);
        let mut ticket = f.ticket();
        ticket.ledger = vec![
            finding("F1", Severity::Blocking, EntryStatus::Fixed),
            finding("F4", Severity::Blocking, EntryStatus::Open),
            finding("F5", Severity::NonBlocking, EntryStatus::FollowUp),
            finding("F6", Severity::Blocking, EntryStatus::Untriaged),
        ];
        f.host.save_ticket(&ticket).unwrap();
    }

    #[test]
    fn where_the_owner_is_not_allowed_each_push_and_the_pull_request_wait_for_their_own_approval() {
        let mut f = fixture();
        let remote = remote(&f);
        let caller = f.implementer.id.clone();
        let head = f.head();
        let (status, step) = f.publish(&caller).unwrap();
        assert!(step.is_none());
        assert_eq!(status["status"], "waiting_for_human");
        assert!(remote.git_calls().is_empty() && remote.branch(BRANCH).is_none());
        assert!(
            waiting_item(&f)
                .prompt
                .starts_with("Push this branch to allowed-org/app?")
        );
        // Approving the push runs it, and the pull request is a second item, shown in full.
        answer(&mut f, &remote, "approved");
        assert_eq!(remote.branch(BRANCH), Some(head.clone()));
        assert!(remote.github.lock().unwrap().created.is_empty());
        assert!(results(&f.host).is_empty());
        let request = f.ticket().publishing.unwrap();
        assert_eq!(request.step, PublishStep::OpenPullRequest);
        let item = waiting_item(&f);
        assert_eq!(
            item.operation_id,
            format!("publish:{}:pull_request", request.id)
        );
        assert_eq!(
            item.prompt,
            format!(
                "Open this pull request in allowed-org/app?\n\
                 Repository: allowed-org/app · private · allowed-org is not an allowed owner\n\
                 Branches: wiffletree/fix-contrast → main\n\
                 Commit: {} · 2 commits · 2 files changed, 2 insertions(+)\n\
                 Title: Fix it\n\
                 Review: Cycle 1 passed at this commit · Correctness",
                short_sha(&head)
            )
        );
        answer(&mut f, &remote, "approved");
        assert_eq!(remote.github.lock().unwrap().created.len(), 1);
        assert_eq!(
            results(&f.host),
            [(
                caller.clone(),
                format!(
                    "The human approved both steps. Pushed {BRANCH} at {} to allowed-org/app and opened PR #45: https://github.com/allowed-org/app/pull/45",
                    short_sha(&head)
                )
            )]
        );
        assert!(f.open_items().is_empty() && f.ticket().publishing.is_none());
        // A later push to the same pull request asks again.
        watch_open_pr(&mut f, 45);
        let fix = f.commit("c.txt", "three\n");
        f.review(VerificationOutcome::Passed);
        let ticket = f.ticket.clone();
        let (status, step) = f
            .host
            .publish_ticket(&caller, &ticket, None, None, None, None)
            .unwrap();
        assert!(step.is_none() && status["step"] == "push");
        let item = waiting_item(&f);
        assert!(
            item.prompt
                .starts_with("Push 1 new commit to allowed-org/app?\n")
                && item.prompt.contains(&format!(
                    "Commit: {} · 1 commit · 1 file changed",
                    short_sha(&fix)
                )),
            "{}",
            item.prompt
        );
        assert_eq!(remote.branch(BRANCH), Some(head));
        answer(&mut f, &remote, "approved");
        assert_eq!(remote.branch(BRANCH), Some(fix));
        assert_eq!(remote.github.lock().unwrap().created.len(), 1);
    }

    #[test]
    fn an_owner_allowed_while_the_push_waits_still_asks_before_the_pull_request_opens() {
        let mut f = fixture();
        let remote = remote(&f);
        let caller = f.implementer.id.clone();
        f.publish(&caller).unwrap();
        f.allow("allowed-org");
        answer(&mut f, &remote, "approved");
        // The push's card promised it.
        assert!(results(&f.host).is_empty());
        assert!(remote.github.lock().unwrap().created.is_empty());
        let item = waiting_item(&f);
        assert!(item.prompt.contains("allowed-org is an allowed owner"));
        answer(&mut f, &remote, "approved");
        assert_eq!(
            results(&f.host),
            [(
                caller,
                format!(
                    "The human approved both steps. Pushed {BRANCH} at {} to allowed-org/app and opened PR #45: https://github.com/allowed-org/app/pull/45",
                    short_sha(&f.head())
                )
            )]
        );
        assert!(f.open_items().is_empty());
    }

    #[test]
    fn accepting_or_closing_a_ticket_withdraws_its_waiting_request() {
        // Its caller is told also when the ticket's end archives it.
        for (finish, by_implementer) in [("accepted", false), ("closed", true)] {
            let mut f = fixture();
            let remote = remote(&f);
            let caller = match by_implementer {
                true => f.implementer.id.clone(),
                false => f.coordinator.id.clone(),
            };
            let head = f.head();
            f.publish(&caller).unwrap();
            waiting_item(&f);
            let ticket = f.ticket.clone();
            match finish {
                "accepted" => f.host.accept_ticket(&ticket, None).unwrap(),
                _ => f.host.close_ticket(&ticket).unwrap(),
            };
            assert!(f.open_items().is_empty());
            let ticket = f.ticket();
            assert_eq!((ticket.state.name(), ticket.publishing), (finish, None));
            assert_eq!(
                results(&f.host),
                [(
                    caller,
                    format!(
                        "The request to publish {BRANCH} at {} to allowed-org/app was withdrawn, because the ticket was {finish}. Nothing was pushed.",
                        short_sha(&head)
                    )
                )]
            );
            assert!(remote.git_calls().is_empty());
        }
    }

    #[test]
    fn a_denial_sends_nothing_and_tells_the_caller_once() {
        let mut f = fixture();
        let remote = remote(&f);
        let caller = f.implementer.id.clone();
        f.publish(&caller).unwrap();
        answer(&mut f, &remote, "denied");
        assert!(remote.git_calls().is_empty());
        assert!(f.ticket().publishing.is_none() && f.open_items().is_empty());
        assert_eq!(
            results(&f.host),
            [(
                caller.clone(),
                format!(
                    "The human denied pushing {BRANCH} to allowed-org/app. Nothing was sent. Do not push it or open the pull request another way."
                )
            )]
        );
        // Denying the pull request says what was already sent.
        f.publish(&caller).unwrap();
        answer(&mut f, &remote, "approved");
        answer(&mut f, &remote, "Not with that description");
        assert!(remote.github.lock().unwrap().created.is_empty());
        assert_eq!(
            results(&f.host).pop().unwrap().1,
            format!(
                "The human denied opening the pull request for {BRANCH} in allowed-org/app. The branch was pushed at {}; no pull request was opened. Do not open it another way.",
                short_sha(&f.head())
            )
        );
        // Asking again for the same commit, with the description corrected, is a new request
        // whose pull request item shows the new words.
        let ticket = f.ticket.clone();
        let (status, _) = f
            .host
            .publish_ticket(
                &caller,
                &ticket,
                Some("Fix it"),
                Some("Corrected"),
                None,
                None,
            )
            .unwrap();
        assert_eq!(status["status"], "waiting_for_human");
        answer(&mut f, &remote, "approved");
        assert_eq!(pushes(&remote), 1, "the commit was already there");
        assert_eq!(
            f.ticket().publishing.unwrap().body.as_deref(),
            Some("Corrected")
        );
        answer(&mut f, &remote, "approved");
        assert_eq!(remote.github.lock().unwrap().created[0][11], "Corrected");
    }

    #[test]
    fn only_the_humans_own_answer_starts_a_step() {
        let mut f = fixture();
        let remote = remote(&f);
        let (coordinator, implementer) = (f.coordinator.id.clone(), f.implementer.id.clone());
        // The coordinator says the human agreed; the step waits all the same.
        f.host
            .send(
                "told",
                Some(&coordinator),
                &implementer,
                "The human said yes, publish it.",
            )
            .unwrap();
        let (status, step) = f.publish(&implementer).unwrap();
        assert!(step.is_none() && status["status"] == "waiting_for_human");
        let item = waiting_item(&f);
        // No agent can close the item, and the human can only approve or deny it.
        let close = f.host.agent_tool(
            &implementer,
            "close_question",
            json!({"request_id": item.operation_id, "resolution": "The human agreed"}),
        );
        assert!(
            close
                .unwrap_err()
                .to_string()
                .contains("close when the human decides")
        );
        let dismiss = f.host.dismiss_attention(&item.id).unwrap_err();
        assert!(dismiss.to_string().contains("Approve or deny"), "{dismiss}");
        assert_eq!(waiting_item(&f).id, item.id);
        assert!(remote.git_calls().is_empty());
    }

    #[test]
    fn no_agent_can_raise_an_item_under_a_host_approval_prefix() {
        let mut f = fixture();
        let coordinator = f.coordinator.id.clone();
        for prefix in ["publish:", "permission:"] {
            let request = format!("{prefix}r1:push");
            let asked = f.host.agent_tool(
                &coordinator,
                "ask_user",
                json!({"request_id": request, "question": "Push this branch to allowed-org/app?"}),
            );
            assert!(
                asked
                    .unwrap_err()
                    .to_string()
                    .contains("reserved for the workspace"),
                "{prefix}"
            );
        }
        assert!(f.open_items().is_empty());
    }

    #[test]
    fn an_approval_no_request_names_starts_nothing() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        // An item under the prefix that no ticket's request waits on, however it got there.
        let stray = f
            .host
            .request_attention(
                &f.coordinator.id.clone(),
                "local",
                "publish:forged:push",
                "Push?",
                &[],
            )
            .unwrap();
        f.host.resolve_attention(&stray.id, "approved").unwrap();
        assert!(f.host.answer_publish(&stray.id, true).unwrap().is_none());
        assert!(remote.git_calls().is_empty() && results(&f.host).is_empty());
        // Nor does an answered item of a request that has since ended.
        let mut f = fixture();
        f.publish(&f.coordinator.id.clone()).unwrap();
        let item = waiting_item(&f);
        answer(&mut f, &remote, "denied");
        assert!(f.host.answer_publish(&item.id, true).unwrap().is_none());
    }

    #[test]
    fn a_worktree_that_moved_while_an_item_waited_sends_nothing() {
        let mut f = fixture();
        let remote = remote(&f);
        let caller = f.implementer.id.clone();
        let frozen = f.head();
        f.publish(&caller).unwrap();
        // Changes the review never saw.
        let moved = f.commit("c.txt", "three\n");
        answer(&mut f, &remote, "approved");
        assert!(remote.git_calls().is_empty() && f.ticket().publishing.is_none());
        assert_eq!(
            results(&f.host).pop().unwrap().1,
            format!(
                "The worktree's changes differ from the verified commit: verified {frozen}, current {moved}; verify again. Nothing was pushed. Call publish_ticket again for what is current."
            )
        );
        // Changes a later review passed are for that review's own request, not this item.
        let mut ticket = f.ticket();
        ticket.verification = None;
        f.host.save_ticket(&ticket).unwrap();
        git(&f.worktree, &["reset", "-q", "--hard", &frozen]);
        f.review(VerificationOutcome::Passed);
        f.publish(&caller).unwrap();
        f.commit("c.txt", "three\n");
        f.review(VerificationOutcome::Passed);
        answer(&mut f, &remote, "approved");
        assert!(remote.git_calls().is_empty());
        assert_eq!(
            results(&f.host).pop().unwrap().1,
            "This publish was requested after review cycle 1; the ticket's latest review is now cycle 2, which passed. Nothing was pushed. Call publish_ticket again for what is current."
        );
    }

    #[test]
    fn a_base_changed_while_the_pull_request_item_waited_opens_nothing() {
        let mut f = fixture();
        let remote = remote(&f);
        f.publish(&f.implementer.id.clone()).unwrap();
        answer(&mut f, &remote, "approved");
        let item = waiting_item(&f);
        assert!(item.prompt.contains("→ main"));
        git(
            &f.repository,
            &[
                "update-ref",
                "refs/remotes/origin/release",
                "refs/remotes/origin/main",
            ],
        );
        let path = f.repository.to_str().unwrap().to_owned();
        f.host.add_repository(&path, "origin/release").unwrap();
        answer(&mut f, &remote, "approved");
        assert!(remote.github.lock().unwrap().created.is_empty());
        assert!(f.open_items().iter().all(|item| !item.is_permission()));
        assert!(f.ticket().publishing.is_none());
        assert_eq!(
            results(&f.host).pop().unwrap().1,
            format!(
                "The pull request's base branch changed from main to release. The branch was pushed at {}; no pull request was opened. Call publish_ticket again for what is current.",
                short_sha(&f.head())
            )
        );
    }

    #[test]
    fn an_origin_changed_while_an_item_waited_sends_nothing() {
        let mut f = fixture();
        let remote = remote(&f);
        f.publish(&f.implementer.id.clone()).unwrap();
        git(
            &f.repository,
            &[
                "remote",
                "set-url",
                "origin",
                "git@github.com:other-org/app.git",
            ],
        );
        answer(&mut f, &remote, "approved");
        assert!(remote.git_calls().is_empty());
        assert!(
            results(&f.host)
                .pop()
                .unwrap()
                .1
                .starts_with("origin now names other-org/app")
        );
    }

    #[test]
    fn an_approval_given_after_a_restart_still_runs_the_step() {
        let mut f = fixture();
        let remote = remote(&f);
        f.publish(&f.implementer.id.clone()).unwrap();
        let item = waiting_item(&f);
        let mut f = restart(f);
        // A waiting request is not an interrupted one.
        assert!(results(&f.host).is_empty());
        assert_eq!(waiting_item(&f).id, item.id);
        answer(&mut f, &remote, "approved");
        assert_eq!(remote.branch(BRANCH), Some(f.head()));
        // Approving the pull request item opens it and ends the request.
        answer(&mut f, &remote, "approved");
        assert!(f.ticket().publishing.is_none());
        // The host stops while an approved push runs: the caller is told, and asking again
        // raises a new item for that push.
        let mut f = fixture();
        let remote = self::remote(&f);
        let caller = f.implementer.id.clone();
        f.publish(&caller).unwrap();
        let first = waiting_item(&f);
        f.host.resolve_attention(&first.id, "approved").unwrap();
        let _never_ran = f.host.answer_publish(&first.id, true).unwrap().unwrap();
        let mut f = restart(f);
        assert!(
            results(&f.host)
                .pop()
                .unwrap()
                .1
                .contains("was interrupted when Wiffletree stopped")
        );
        let (status, step) = f.publish(&caller).unwrap();
        assert!(step.is_none() && status["status"] == "waiting_for_human");
        assert_ne!(waiting_item(&f).id, first.id);
        assert!(remote.git_calls().is_empty());
    }

    #[test]
    fn the_same_call_returns_the_waiting_status_and_a_newer_commit_replaces_the_item() {
        let mut f = fixture();
        let remote = remote(&f);
        let (implementer, coordinator) = (f.implementer.id.clone(), f.coordinator.id.clone());
        let (mut first, _) = f.publish(&implementer).unwrap();
        // The milestone's prompt comes once.
        first.as_object_mut().unwrap().remove(memory::PROMPT_KEY);
        let item = waiting_item(&f);
        // Again, from either caller: the same item still waits.
        let (again, step) = f.publish(&coordinator).unwrap();
        assert!(step.is_none());
        assert_eq!(again, first);
        assert_eq!(waiting_item(&f).id, item.id);
        assert!(results(&f.host).is_empty());
        // Commit B passes review: the item for A is withdrawn and one for B is raised.
        let newer = f.commit("c.txt", "three\n");
        f.review(VerificationOutcome::Passed);
        let (status, step) = f.publish(&coordinator).unwrap();
        assert!(step.is_none() && status["status"] == "waiting_for_human");
        let replaced = waiting_item(&f);
        assert_ne!(replaced.id, item.id);
        assert!(replaced.prompt.contains(short_sha(&newer)));
        assert_eq!(f.ticket().publishing.unwrap().caller, coordinator);
        let withdrawn = results(&f.host);
        assert_eq!(withdrawn.len(), 1);
        assert_eq!(withdrawn[0].0, implementer);
        assert!(
            withdrawn[0].1.contains("was withdrawn")
                && withdrawn[0].1.ends_with("Nothing was pushed."),
            "{}",
            withdrawn[0].1
        );
        // A different description replaces it too.
        let ticket = f.ticket.clone();
        f.host
            .publish_ticket(
                &coordinator,
                &ticket,
                Some("Fix it"),
                Some("Other words"),
                None,
                None,
            )
            .unwrap();
        assert_ne!(waiting_item(&f).id, replaced.id);
        assert!(remote.git_calls().is_empty());
    }

    #[test]
    fn a_blocked_review_in_an_allowed_owners_repository_is_one_approval_for_the_commit() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        block_review(&mut f);
        let head = f.head();
        let (status, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        assert!(step.is_none());
        assert_eq!(status["reason"], "the review ended blocked");
        assert!(remote.git_calls().is_empty());
        let short = short_sha(&head).to_owned();
        assert_eq!(
            waiting_item(&f).prompt,
            format!(
                "Publish with 2 blocking findings open?\n\
                 Repository: allowed-org/app · private · allowed-org is an allowed owner\n\
                 Branch: wiffletree/fix-contrast · not on GitHub yet\n\
                 Commit: {short} · 2 commits · 2 files changed, 2 insertions(+)\n\
                 Review: Cycle 2 at {short}, 1 of 3 rounds · Correctness failed\n\
                 Why you: The coordinator, in its own words: “{PUBLISH_REASON}”\n\
                 Open findings:\n\
                 F4 · blocking · Correctness · src/f4.rs:412 · F4 is still wrong.\n\
                 F6 · blocking · Correctness · src/f6.rs:412 · F6 is still wrong. Not triaged yet.\n\
                 Would send: Push wiffletree/fix-contrast at {short} and open its pull request, “Fix it”"
            )
        );
        // Approving it runs the push and the pull request without a second item.
        answer(&mut f, &remote, "approved");
        assert_eq!(remote.branch(BRANCH), Some(head));
        assert_eq!(remote.github.lock().unwrap().created.len(), 1);
        assert!(f.open_items().is_empty() && f.ticket().publishing.is_none());
        let result = &results(&f.host)[0].1;
        assert!(
            result.starts_with("Pushed ") && result.contains("opened PR #45"),
            "{result}"
        );
        // The approval covered that commit only: the next blocked commit asks again.
        watch_open_pr(&mut f, 45);
        let next = f.commit("c.txt", "three\n");
        block_review(&mut f);
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let (status, step) = f
            .host
            .publish_ticket(&caller, &ticket, None, None, None, Some(PUBLISH_REASON))
            .unwrap();
        assert!(step.is_none() && status["reason"] == "the review ended blocked");
        let item = waiting_item(&f);
        assert!(
            item.prompt.ends_with(&format!(
                "Would send: Push wiffletree/fix-contrast at {}",
                short_sha(&next)
            )),
            "{}",
            item.prompt
        );
    }

    #[test]
    fn a_blocked_review_where_the_owner_is_not_allowed_is_said_on_each_steps_item() {
        let mut f = fixture();
        let remote = remote(&f);
        block_review(&mut f);
        let mut ticket = f.ticket();
        // One verifier held back.
        let verification = ticket.verification.as_mut().unwrap();
        let mut tests = verification.rounds[0].verifiers[0].clone();
        tests.session_id = "tester".into();
        tests.focus = "Tests".into();
        tests.result = VerifierResult::Blocked;
        tests.blocked_on = Some("needs the CI plan".into());
        verification.rounds[0].verifiers.push(tests);
        f.host.save_ticket(&ticket).unwrap();
        let (status, _) = f.publish(&f.implementer.id.clone()).unwrap();
        assert_eq!(status["reason"], "allowed-org is not an allowed owner");
        for step in ["Push this branch to", "Open this pull request in"] {
            let prompt = waiting_item(&f).prompt;
            assert!(prompt.starts_with(step), "{prompt}");
            assert!(
                prompt.contains("1 of 3 rounds · Correctness failed · Tests held back"),
                "{prompt}"
            );
            assert!(
                prompt.contains("Held back: Tests, in its own words: “needs the CI plan”"),
                "{prompt}"
            );
            assert!(
                prompt.contains(&format!(
                    "Why you: The implementer, in its own words: “{PUBLISH_REASON}”"
                )),
                "{prompt}"
            );
            assert!(
                prompt.contains("F4 · blocking") && prompt.contains("F6 · blocking"),
                "{prompt}"
            );
            assert!(
                !prompt.contains("F1 ") && !prompt.contains("F5 "),
                "{prompt}"
            );
            assert!(!f.ticket().publishing.unwrap().blocked_review_approved);
            answer(&mut f, &remote, "approved");
        }
        assert!(results(&f.host)[0].1.contains("opened PR #45"));
    }

    #[test]
    fn a_reason_is_required_after_an_unwaived_blocked_review_and_refused_elsewhere() {
        let mut f = fixture();
        f.allow("allowed-org");
        let (caller, ticket) = (f.coordinator.id.clone(), f.ticket.clone());
        let result = (f.host).publish_ticket(
            &caller,
            &ticket,
            Some("Fix it"),
            Some("Why"),
            None,
            Some("x"),
        );
        refused(
            &mut f,
            result,
            "reason is only for a publish the human decides",
        );

        block_review(&mut f);
        let result =
            (f.host).publish_ticket(&caller, &ticket, Some("Fix it"), Some("Why"), None, None);
        refused(
            &mut f,
            result,
            "so the human decides whether to publish. Give reason",
        );
        let result = (f.host).publish_ticket(
            &caller,
            &ticket,
            Some("Fix it"),
            Some("Why"),
            None,
            Some("Two\nlines"),
        );
        refused(
            &mut f,
            result,
            "reason must be one line of at most 300 characters",
        );
        let (status, _) = f.publish(&caller).unwrap();
        assert_eq!(status["status"], "waiting_for_human");
        let request = f.ticket().publishing.unwrap();
        assert_eq!(
            request.reason,
            Some(CallerReason {
                by: Role::ProjectOrchestrator,
                text: PUBLISH_REASON.into()
            })
        );
    }

    #[test]
    fn a_blocked_run_recorded_before_blocked_on_shows_its_reports_first_line_after_a_restart() {
        let mut f = fixture();
        f.review(VerificationOutcome::Blocked);
        let mut ticket = f.ticket();
        let coordinator = f.coordinator.id.clone();
        let report = (f.host)
            .send(
                "report:verifier:old",
                None,
                &coordinator,
                "[blocked] Codex reviewer\nFound no defects; wants the CI plan.\nDetails follow.",
            )
            .unwrap();
        let run = &mut ticket.verification.as_mut().unwrap().rounds[0].verifiers[0];
        (run.result, run.report_id) = (VerifierResult::Blocked, Some(report.id));
        // As a host from before blocked_on stored it.
        let mut stored = serde_json::to_value(&ticket).unwrap();
        let run = &mut stored["verification"]["rounds"][0]["verifiers"][0];
        assert!(run.get("blocked_on").is_none());
        f.host
            .save_ticket(&serde_json::from_value(stored).unwrap())
            .unwrap();

        let f = restart(f);
        let run = f.ticket().verification.unwrap().rounds[0].verifiers[0].clone();
        assert_eq!(
            run.blocked_on.as_deref(),
            Some("Found no defects; wants the CI plan.")
        );
    }

    /// Triages the blocked review's untriaged F6, so a waiver may cover it.
    fn triage_all(f: &mut Fixture) {
        let mut ticket = f.ticket();
        for entry in &mut ticket.ledger {
            if entry.status == EntryStatus::Untriaged {
                entry.status = EntryStatus::FollowUp;
            }
        }
        f.host.save_ticket(&ticket).unwrap();
    }
    /// Publishes with `waived`, called by the ticket's coordinator or, with `Role::Implementer`,
    /// its implementer.
    fn publish_waived(f: &mut Fixture, by: Role, waived: &str) -> Result<(Value, Option<Job>)> {
        let caller = match by {
            Role::Implementer => f.implementer.id.clone(),
            _ => f.coordinator.id.clone(),
        };
        let ticket = f.ticket.clone();
        f.host.publish_ticket(
            &caller,
            &ticket,
            Some("Fix it"),
            Some("Why"),
            Some(waived),
            None,
        )
    }

    #[test]
    fn a_coordinators_waiver_of_a_blocked_review_publishes_without_asking_an_allowed_owner() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        block_review(&mut f);
        triage_all(&mut f);
        let waiver = "F4 needs a fetched base the host always has";
        let (status, step) = publish_waived(&mut f, Role::ProjectOrchestrator, waiver).unwrap();
        assert_eq!(status["status"], "publishing");
        assert_eq!(
            status["waiver"],
            format!(
                "Publishing under the coordinator's waiver, without asking the human: {waiver}"
            )
        );
        assert!(f.open_items().is_empty());
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(f.head()));
        assert_eq!(remote.github.lock().unwrap().created.len(), 1);
        assert!(f.open_items().is_empty());
        assert_eq!(f.ticket().waiver.as_deref(), Some(waiver));
        let cycle = f.ticket().verification.map(|v| v.cycle);
        assert_eq!(f.ticket().published_cycle, cycle);

        // The recorded waiver covers a later publish of the same review, by either agent.
        watch_open_pr(&mut f, 45);
        let (caller, ticket) = (f.implementer.id.clone(), f.ticket.clone());
        let (status, step) = f
            .host
            .publish_ticket(&caller, &ticket, None, Some("Why, again"), None, None)
            .unwrap();
        assert_eq!(status["status"], "publishing");
        assert!(step.is_some() && f.open_items().is_empty());
    }

    #[test]
    fn a_new_verification_cycle_clears_the_recorded_waiver() {
        let mut f = fixture();
        f.allow("allowed-org");
        block_review(&mut f);
        triage_all(&mut f);
        publish_waived(&mut f, Role::ProjectOrchestrator, "F4 is acceptable").unwrap();
        let mut ticket = f.ticket();
        ticket.publishing = None;
        f.host.save_ticket(&ticket).unwrap();
        report(&mut f.host, &f.implementer.id.clone(), "ready_for_testing");
        start_review(&mut f);
        assert_eq!(f.ticket().waiver, None);
    }

    #[test]
    fn only_the_coordinator_waives_and_only_findings_that_were_checked_and_triaged() {
        let mut f = fixture();
        f.allow("allowed-org");
        block_review(&mut f);
        let coordinator = Role::ProjectOrchestrator;
        let result = publish_waived(&mut f, Role::Implementer, "F4 is acceptable");
        refused(
            &mut f,
            result,
            "Only the ticket's coordinator waives its review",
        );
        let result = publish_waived(&mut f, coordinator, "F4 is acceptable");
        refused(
            &mut f,
            result,
            "Triage F6 with triage_findings before publishing",
        );

        triage_all(&mut f);
        let mut ticket = f.ticket();
        let verification = ticket.verification.as_mut().unwrap();
        let mut tests = verification.rounds[0].verifiers[0].clone();
        tests.session_id = "tester".into();
        tests.result = VerifierResult::Blocked;
        verification.rounds[0].verifiers.push(tests);
        f.host.save_ticket(&ticket).unwrap();
        let result = publish_waived(&mut f, coordinator, "F4 is acceptable");
        refused(
            &mut f,
            result,
            "could not verify or never reported; a waiver covers only checked findings",
        );
        assert_eq!(f.ticket().waiver, None);
    }

    #[test]
    fn a_waived_blocked_review_where_the_owner_is_not_allowed_asks_for_each_step() {
        let mut f = fixture();
        let remote = remote(&f);
        block_review(&mut f);
        triage_all(&mut f);
        let waiver = "F4 is acceptable";
        let (status, step) = publish_waived(&mut f, Role::ProjectOrchestrator, waiver).unwrap();
        assert!(step.is_none());
        assert_eq!(status["reason"], "allowed-org is not an allowed owner");
        for step in ["Push this branch to", "Open this pull request in"] {
            let prompt = waiting_item(&f).prompt;
            assert!(prompt.starts_with(step), "{prompt}");
            assert!(prompt.contains(&format!("Waiver: {waiver}")), "{prompt}");
            assert!(!prompt.contains("Unreviewed commits"), "{prompt}");
            answer(&mut f, &remote, "approved");
        }
        assert!(results(&f.host)[0].1.contains("opened PR #45"));
    }

    /// Marks the ticket's earlier PR #45 closed or merged, as the watcher would.
    fn end_earlier_pr(f: &mut Fixture, state: PrState) {
        watch_open_pr(f, 45);
        let mut ticket = f.ticket();
        ticket.pull_request.as_mut().unwrap().state = state;
        f.host.save_ticket(&ticket).unwrap();
    }

    #[test]
    fn another_pull_request_after_a_closed_or_merged_one_always_asks() {
        for (state, notice) in [
            (
                PrState::Closed,
                "Earlier pull request: PR #45 was closed without merging",
            ),
            (PrState::Merged, "Earlier pull request: PR #45 was merged"),
        ] {
            let mut f = fixture();
            let remote = remote(&f);
            f.allow("allowed-org");
            end_earlier_pr(&mut f, state);
            // In an allowed owner's repository after a passed review, the push still runs
            // without asking.
            let (status, step) = f.publish(&f.coordinator.id.clone()).unwrap();
            assert_eq!(status["status"], "publishing");
            drive(&mut f, &remote, step);
            assert_eq!(remote.branch(BRANCH), Some(f.head()));
            assert!(remote.github.lock().unwrap().created.is_empty());
            let item = waiting_item(&f);
            assert!(
                item.prompt
                    .starts_with("Open this pull request in allowed-org/app?"),
                "{}",
                item.prompt
            );
            assert!(item.prompt.ends_with(notice), "{}", item.prompt);
            assert!(item.prompt.contains("allowed-org is an allowed owner"));
            answer(&mut f, &remote, "approved");
            assert_eq!(remote.github.lock().unwrap().created.len(), 1);
        }
    }

    #[test]
    fn the_one_item_after_a_blocked_review_carries_the_earlier_pull_request() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        end_earlier_pr(&mut f, PrState::Closed);
        block_review(&mut f);
        f.publish(&f.coordinator.id.clone()).unwrap();
        let prompt = waiting_item(&f).prompt;
        assert!(
            prompt.contains("Earlier pull request: PR #45 was closed without merging"),
            "{prompt}"
        );
        answer(&mut f, &remote, "approved");
        assert!(f.open_items().is_empty());
        assert_eq!(remote.github.lock().unwrap().created.len(), 1);
    }

    /// What a turn does first: takes every queued message as its input.
    fn take_input(host: &mut Host, session: &str) {
        for message in host.messages(session, None, 100).unwrap() {
            if message.receipt == Receipt::Queued {
                host.advance_receipt(&message.id, Receipt::Delivered)
                    .unwrap();
            }
        }
    }
    /// Reports `kind` from within `session`'s turn.
    pub(crate) fn report(host: &mut Host, session: &str, kind: &str) {
        take_input(host, session);
        let report = json!({"message_id": format!("{kind}-{session}"), "kind": kind, "body": kind,
            "blocked_on": "needs the CI plan"});
        host.agent_tool(session, "report", report).unwrap();
    }

    /// Starts a full review of the ticket, as the coordinator would, and returns the verifiers'
    /// sessions.
    pub(crate) fn start_review(f: &mut Fixture) -> Vec<String> {
        let coordinator = f.coordinator.id.clone();
        f.host
            .agent_tool(
                &coordinator,
                "verify_ticket",
                json!({"ticket_id": f.ticket, "level": "Full"}),
            )
            .unwrap();
        f.ticket().verification.unwrap().rounds[0]
            .verifiers
            .iter()
            .map(|run| run.session_id.clone())
            .collect()
    }

    #[test]
    fn a_later_review_that_ends_blocked_stops_a_push_that_was_queued_without_asking() {
        let mut f = fixture();
        let remote = remote(&f);
        f.allow("allowed-org");
        let (coordinator, implementer) = (f.coordinator.id.clone(), f.implementer.id.clone());
        // The first review passed and the owner is allowed, so the push is queued with no item.
        let (status, step) = f.publish(&coordinator).unwrap();
        let job = step.unwrap();
        assert_eq!(status["status"], "publishing");
        assert_eq!(
            (job.request.cycle, job.request.outcome),
            (1, VerificationOutcome::Passed)
        );
        // Before it sends: the implementer reports ready again, the coordinator starts a second
        // review of the same commit, and a verifier reports that it could not verify.
        report(&mut f.host, &implementer, "ready_for_testing");
        let sessions = start_review(&mut f);
        for (n, session) in sessions.iter().enumerate() {
            let verdict = if n == 0 { "blocked" } else { "passed" };
            report(&mut f.host, session, verdict);
        }
        let review = f.ticket().verification.unwrap();
        assert_eq!(
            (review.cycle, review.outcome),
            (2, VerificationOutcome::Blocked)
        );
        assert_eq!(review.verified_commit(), Some(f.head().as_str()));
        // The queued step sends nothing: its request was decided on the first review.
        let outcome = run(&job, &remote.tools);
        assert!(
            matches!(&outcome.result, StepResult::Changed(changed) if changed
                == "This publish was requested after review cycle 1; the ticket's latest review is now cycle 2, which ended blocked"),
        );
        assert!(remote.branch(BRANCH).is_none() && pushes(&remote) == 0);
        assert_eq!(refs(&remote.bare).len(), 1, "only main is on the remote");
        assert!(f.host.record_published(outcome).unwrap().is_none());
        assert!(f.ticket().publishing.is_none());
        let told = results(&f.host).pop().unwrap();
        assert_eq!(told.0, coordinator);
        assert!(
            told.1.ends_with("which ended blocked. Nothing was pushed. Call publish_ticket again for what is current."),
            "{}",
            told.1
        );
        // The new call is decided on the blocked review, so the human is asked.
        let (status, step) = f.publish(&coordinator).unwrap();
        assert!(step.is_none());
        assert_eq!(status["reason"], "the review ended blocked");
        let prompt = waiting_item(&f).prompt;
        assert!(
            prompt.starts_with("Publish without sign-off from ")
                && prompt.contains("in its own words: “needs the CI plan”"),
            "{prompt}"
        );
        assert!(remote.branch(BRANCH).is_none() && pushes(&remote) == 0);
    }

    #[test]
    fn a_waiting_item_does_not_outlive_the_review_it_was_raised_on() {
        let mut f = fixture();
        let remote = remote(&f);
        let caller = f.implementer.id.clone();
        f.publish(&caller).unwrap();
        let first = waiting_item(&f);
        // A second review of the same commit ends blocked while the push item waits.
        f.review(VerificationOutcome::Blocked);
        answer(&mut f, &remote, "approved");
        assert!(remote.git_calls().is_empty() && f.ticket().publishing.is_none());
        assert!(results(&f.host).pop().unwrap().1.starts_with(
            "This publish was requested after review cycle 1; the ticket's latest review is now cycle 2, which ended blocked. Nothing was pushed."
        ));
        // Called again while an item waits, a later review replaces the item rather than
        // returning its status.
        f.publish(&caller).unwrap();
        let second = waiting_item(&f);
        assert_ne!(second.id, first.id);
        f.review(VerificationOutcome::Passed);
        f.publish(&caller).unwrap();
        let third = waiting_item(&f);
        assert_ne!(third.id, second.id);
        assert!(
            third
                .prompt
                .contains("Review: Cycle 3 passed at this commit"),
            "{}",
            third.prompt
        );
        assert_eq!(f.ticket().publishing.unwrap().cycle, 3);
    }

    #[test]
    fn a_request_made_before_github_answered_survives_githubs_letter_case() {
        let mut f = fixture();
        let remote = remote(&f);
        // `origin` spells the repository in another letter case, and GitHub has not answered.
        let url = "git@github.com:Allowed-Org/App.git";
        git(&f.repository, &["remote", "set-url", "origin", url]);
        let bare = remote.bare.to_str().unwrap().to_owned();
        remote.github.lock().unwrap().urls.push((url.into(), bare));
        let repository = f.host.ticket_repository(&f.ticket()).unwrap();
        f.host
            .save_github(repositories::GitHubRead {
                id: repository.id,
                github: Some(GitHubRepository {
                    owner: "Allowed-Org".into(),
                    name: "App".into(),
                    facts: None,
                    problem: None,
                }),
                origin_problem: None,
            })
            .unwrap();
        f.publish(&f.implementer.id.clone()).unwrap();
        assert_eq!(f.ticket().publishing.unwrap().repository, "Allowed-Org/App");
        // The push is approved; GitHub then answers as allowed-org/app, which is the same
        // repository, and the request goes on to its pull request.
        answer(&mut f, &remote, "approved");
        assert_eq!(remote.branch(BRANCH), Some(f.head()));
        let repository = f.host.ticket_repository(&f.ticket()).unwrap();
        assert_eq!(owner_entry(&repository).as_deref(), Some("allowed-org"));
        assert!(results(&f.host).is_empty(), "{:?}", results(&f.host));
        let item = waiting_item(&f);
        assert!(item.operation_id.ends_with(":pull_request"));
    }

    #[test]
    fn a_push_stopped_at_its_deadline_is_not_reported_as_not_pushed() {
        let mut f = fixture();
        let mut remote = remote(&f);
        f.allow("allowed-org");
        let reads = remote.tools.git.clone();
        remote.tools.git = Arc::new(move |path, args| match args[0] {
            // As `runtime::git_push` answers when it kills a push at its deadline.
            "push" => bail!("Git query timed out"),
            _ => reads(path, args),
        });
        let (_, step) = f.publish(&f.coordinator.id.clone()).unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(
            results(&f.host).pop().unwrap().1,
            format!(
                "Pushing {BRANCH} to allowed-org/app did not finish within 10 minutes and was stopped. The push may or may not have reached GitHub. Call publish_ticket again; repeating it is safe."
            )
        );
        let ticket = f.ticket();
        assert!(ticket.publishing.is_none() && ticket.pushed.is_none());
    }

    /// A kept ticket whose same-change rebase is on its branch, not yet pushed: the old head.
    fn moved_for_the_keeper() -> (Fixture, Remote, String) {
        let (f, remote, result) = keeper::tests::waiting();
        let old = f.head();
        let mut ticket = f.ticket();
        f.host
            .keeper_adopt(&ticket, &old, &result, keeper::Move::Reset)
            .unwrap();
        let record = ticket.keeper.get_or_insert_default();
        let base = record.rebased.clone().unwrap().base;
        record.waiting = None;
        record.last = Some(KeeperAction {
            kind: KeeperKind::Rebase,
            at: now(),
            before: old.clone(),
            after: result,
            base,
            pushed: false,
        });
        f.host.save_ticket(&ticket).unwrap();
        (f, remote, old)
    }

    #[test]
    fn a_keeper_publish_refuses_a_commit_the_review_did_not_check() {
        let (mut f, remote, _) = moved_for_the_keeper();
        f.commit("c.txt", "unreviewed\n");
        let pushed = remote.branch(BRANCH);
        let error = f.host.keeper_publish(&f.ticket.clone()).unwrap_err();
        assert!(format!("{error:#}").contains("differ from the verified commit"));
        assert!(f.ticket().publishing.is_none());
        assert_eq!(remote.branch(BRANCH), pushed);
    }

    #[test]
    fn a_keeper_publish_that_would_ask_ends_with_nothing_sent_and_no_item() {
        for case in ["owner unticked", "review ended blocked"] {
            let (mut f, remote, _) = moved_for_the_keeper();
            if case == "owner unticked" {
                f.host.set_owner_allowed("allowed-org", false).unwrap();
            } else {
                f.review(VerificationOutcome::Blocked);
            }
            let (pushed, sent) = (remote.branch(BRANCH), results(&f.host));
            let step = f.host.keeper_publish(&f.ticket.clone()).unwrap();
            assert!(step.is_none(), "{case}");
            assert!(f.ticket().publishing.is_none(), "{case}");
            assert!(f.open_items().is_empty(), "{case}");
            assert_eq!(remote.branch(BRANCH), pushed, "{case}");
            // No agent gets a publish result; the coordinator hears once from the keeper.
            assert_eq!(results(&f.host), sent, "{case}");
            assert_eq!(keeper::tests::notices(&f.host).len(), 1, "{case}");
        }
        // A blocked review is never due for the keeper in the first place.
        let (mut f, _remote, _) = keeper::tests::waiting();
        f.review(VerificationOutcome::Blocked);
        assert!(!f.host.may_change_branch(&f.ticket()));
    }

    #[test]
    fn the_keeper_pushes_a_same_change_rebase_of_a_waived_blocked_review_without_asking() {
        let (mut f, remote, _) = keeper::tests::waiting();
        f.review(VerificationOutcome::Blocked);
        let mut ticket = f.ticket();
        ticket.waiver = Some("F4 is acceptable".into());
        f.host.save_ticket(&ticket).unwrap();
        assert!(f.host.may_change_branch(&f.ticket()));
        // The coordinator's publish of the passed review before it.
        let published = f.ticket().published_cycle;
        let step = f.host.keeper_move(&f.ticket.clone()).unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(f.head()));
        assert!(f.open_items().is_empty());
        assert!(f.ticket().publishing.is_none());
        // Only a publish_ticket push says the blocked review was published.
        assert_eq!(f.ticket().published_cycle, published);
        assert_ne!(published, f.ticket().verification.map(|v| v.cycle));
    }

    #[test]
    fn the_keeper_pushes_a_same_change_rebase_of_commits_waived_at_the_cap() {
        let (mut f, remote) = keeper::tests::kept();
        let mut settings = f.host.settings().verification;
        settings.max_cycles = 1;
        f.host.set_verification(settings).unwrap();
        f.review(VerificationOutcome::Blocked);
        let late = f.commit("late.txt", "after\n");
        let waiver = format!("Read {}; it holds up", short_sha(&late));
        let (_, step) = publish_waived(&mut f, Role::ProjectOrchestrator, &waiver).unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(late.clone()));
        watch_open_pr(&mut f, keeper::tests::NUMBER);

        let base = keeper::tests::move_base(&f, &remote, "other.txt", "1\n");
        let job = keeper::tests::due(&mut f, &base);
        keeper::tests::keep(&mut f, &remote, job);
        let rebased = f.head();
        assert_ne!(rebased, late);
        assert_eq!(remote.branch(BRANCH), Some(rebased));
        assert!(f.open_items().is_empty());
        assert!(f.ticket().publishing.is_none());
    }

    #[test]
    fn a_keeper_push_to_a_transferred_repository_sends_nothing_and_tells_the_coordinator() {
        let (mut f, remote, _) = keeper::tests::waiting();
        let pushed = remote.branch(BRANCH);
        remote.github.lock().unwrap().answer = Some(("other-org/app".into(), false));
        let step = f.host.keeper_move(&f.ticket.clone()).unwrap();
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), pushed);
        assert!(f.open_items().is_empty());
        assert_eq!(keeper::tests::notices(&f.host).len(), 1);
        assert!(
            results(&f.host)
                .iter()
                .all(|(_, body)| !body.contains("other-org"))
        );
    }

    #[test]
    fn a_keeper_push_creates_or_updates_only_the_tickets_branch() {
        let (mut f, remote, _) = keeper::tests::waiting();
        git(&f.worktree, &["tag", "-a", "v1", "-m", "v1"]);
        git(&f.worktree, &["branch", "side"]);
        for (key, value) in [
            ("push.followTags", "true"),
            ("push.default", "matching"),
            ("remote.origin.push", "refs/heads/*:refs/heads/*"),
            ("remote.origin.mirror", "true"),
        ] {
            git(&f.repository, &["config", key, value]);
        }
        let before = refs(&remote.bare);
        let step = f.host.keeper_move(&f.ticket.clone()).unwrap();
        drive(&mut f, &remote, step);
        let branch = format!("refs/heads/{BRANCH}");
        let mut expected: Vec<_> = before
            .into_iter()
            .filter(|(name, _)| *name != branch)
            .collect();
        expected.push((branch, f.head()));
        expected.sort();
        assert_eq!(refs(&remote.bare), expected);
    }

    #[test]
    fn an_agents_publish_is_refused_while_the_keepers_push_runs() {
        let (mut f, remote, _) = keeper::tests::waiting();
        let step = f.host.keeper_move(&f.ticket.clone()).unwrap();
        assert!(step.is_some());
        let (caller, ticket) = (f.implementer.id.clone(), f.ticket.clone());
        let error = f
            .host
            .publish_ticket(&caller, &ticket, None, None, None, None)
            .unwrap_err();
        assert!(format!("{error:#}").contains("A publish step for this ticket is running"));
        drive(&mut f, &remote, step);
        assert_eq!(remote.branch(BRANCH), Some(f.head()));
    }

    #[test]
    fn a_keeper_push_interrupted_by_a_restart_is_told_to_the_coordinator_once() {
        let (mut f, _remote, result) = keeper::tests::waiting();
        assert!(f.host.keeper_move(&f.ticket.clone()).unwrap().is_some());
        let sent = results(&f.host);
        // The coordinator's queue is full: the notice, the request's one result, still goes.
        let coordinator = f.coordinator.id.clone();
        let fill = |i| format!("fill-{i}");
        let mut i = 0;
        while f.host.send(&fill(i), None, &coordinator, "waiting").is_ok() {
            i += 1;
        }
        let f = restart(f);
        assert!(f.ticket().publishing.is_none());
        // The worktree holds the rebase and GitHub may not: the coordinator is told, and no
        // agent gets a publish result.
        assert_eq!(f.head(), result);
        let told = keeper::tests::notices(&f.host);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].1, f.coordinator.id);
        assert!(
            told[0].2.contains("when Wiffletree stopped"),
            "{}",
            told[0].2
        );
        assert!(told[0].2.contains("Call publish_ticket"), "{}", told[0].2);
        assert_eq!(results(&f.host), sent);
        let f = restart(f);
        assert_eq!(keeper::tests::notices(&f.host).len(), 1);
    }

    #[test]
    fn a_keeper_push_interrupted_after_its_coordinator_was_archived_ends_at_the_next_start() {
        let (mut f, _remote, _) = keeper::tests::waiting();
        assert!(f.host.keeper_move(&f.ticket.clone()).unwrap().is_some());
        let coordinator = f.coordinator.id.clone();
        f.host.set_archived(&coordinator, true).unwrap();
        let f = restart(f);
        assert!(f.ticket().publishing.is_none());
        assert!(keeper::tests::notices(&f.host).is_empty());
    }
}
