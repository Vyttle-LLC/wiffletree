//! The coordinator's word on whether the human may merge a ticket's pull request, set with
//! `mark_ticket`, and the one place that works out the answer clients show. A word is advice and
//! approves nothing. Every save of a ticket keeps the stored word and records what makes it look
//! again (`Host::save_ticket`); the sweep records the lifts and sends the wakes, from stored
//! facts alone, so a restart or a full queue only delays them.
use crate::*;
use std::cell::{Cell, RefCell};
pub(crate) mod ancestry;
pub(crate) mod hand_check;
use ancestry::{Answers, Question};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

/// How old a pull request's own read may be.
const FRESH_MS: i64 = 600_000;
/// How long a ready word's new head may wait to meet every rule before its wake goes out anyway.
const HEAD_WAIT: Duration = Duration::from_secs(3600);
/// How much of a ticket's title a row shows.
const TITLE_CHARS: usize = 120;

pub(crate) struct Memory {
    /// Something stored changed, or a pass ended, since the last sweep.
    stale: Cell<bool>,
    /// When a new head has waited long enough.
    due: Option<Instant>,
    /// By word and cause, when this host first saw a new head that waits.
    seen: HashMap<(String, u32), Instant>,
    /// What Git answered about the lifts that wait for a commit.
    answers: Answers,
    /// What the sweeps must ask Git, and what they used of its answers.
    wanted: RefCell<HashSet<Question>>,
    used: RefCell<HashSet<Question>>,
    /// Git is being asked.
    asking: bool,
}
impl Default for Memory {
    fn default() -> Self {
        Self {
            stale: Cell::new(true),
            due: None,
            seen: HashMap::new(),
            answers: Answers::default(),
            wanted: RefCell::default(),
            used: RefCell::default(),
            asking: false,
        }
    }
}
impl Memory {
    pub(crate) fn changed(&self) {
        self.stale.set(true);
    }
    #[cfg(test)]
    pub(crate) fn is_stale(&self) -> bool {
        self.stale.get()
    }
    #[cfg(test)]
    pub(crate) fn due_in(&mut self, wait: Duration) {
        self.due = Some(Instant::now() + wait);
    }
    /// A pass ended: a retry of what could not be sent, or asked of Git, is due.
    pub(crate) fn pass_ended(&mut self) {
        self.answers.retain(|_, a| *a != ancestry::Answer::Failed);
        self.changed();
    }
    /// The questions to ask Git off the host thread now; their answers come to `answered`.
    pub(crate) fn take_questions(&mut self) -> Vec<Question> {
        if self.asking || self.wanted.get_mut().is_empty() {
            return vec![];
        }
        self.asking = true;
        self.wanted.take().into_iter().collect()
    }
    pub(crate) fn answered(&mut self, answers: Answers) {
        self.asking = false;
        self.wanted.get_mut().retain(|q| !answers.contains_key(q));
        self.answers.extend(answers);
        self.changed();
    }
    /// What Git answered, if it needs no asking again.
    fn answer(&self, question: &Question) -> Option<&ancestry::Answer> {
        let answer = self.answers.get(question).filter(|answer| match answer {
            ancestry::Answer::Unknown(objects) => !objects.may_have_changed(),
            _ => true,
        });
        self.used.borrow_mut().insert(question.clone());
        if answer.is_none() {
            self.wanted.borrow_mut().insert(question.clone());
        }
        answer
    }
    /// When the sweep must run even if nothing happens.
    pub(crate) fn due_in_ms(&self) -> Option<i64> {
        let wait = self.due?.saturating_duration_since(Instant::now());
        Some(wait.as_millis() as i64 + 1)
    }
}

/// By word and cause, a new head that waits: when this host first saw it, and when it has waited
/// long enough.
type Waiting = HashMap<(String, u32), (Instant, Instant)>;

/// The first rule a pull request fails.
#[derive(Debug)]
pub(crate) struct Failing {
    /// By its number in the design; see docs/host-protocol.md.
    rule: u8,
    /// What the rule needs is not known, rather than known to be wrong.
    unknown: bool,
    why: String,
}

/// What the rules need besides the ticket.
struct Known {
    repositories: Vec<Repository>,
    reads: BTreeMap<String, PullRequestRead>,
    at: i64,
}
impl Known {
    fn repository(&self, ticket: &Ticket) -> Option<&Repository> {
        self.repositories
            .iter()
            .find(|repository| repository.id == ticket.repository_id)
    }
    /// The ticket's read, if it is of the recorded pull request.
    fn read(&self, ticket: &Ticket, pr: &PullRequest) -> Option<&PullRequestRead> {
        self.reads
            .get(&ticket.id)
            .filter(|read| read.found == Some(pr.number))
    }
}

/// `owner/name` as GitHub last named it, when it is safe to build an address from.
fn github_name(repository: &Repository) -> Option<String> {
    let name = repository.github_identity()?;
    let (owner, repo) = pr_watch::github_repository(&format!("https://github.com/{name}"))?;
    Some(format!("{owner}/{repo}"))
}

/// Whether GitHub answered which of the repository's branches it protects.
fn branches_read(repository: &Repository) -> bool {
    let answered = (repository.github.as_ref()).is_some_and(|github| github.problem.is_none());
    answered && ProtectedBranches::of(repository).github_read()
}

/// How the ticket's latest review stands.
fn review(ticket: &Ticket) -> ReviewStands {
    match &ticket.verification {
        None => ReviewStands::None,
        Some(review) => match review.outcome {
            VerificationOutcome::Running => ReviewStands::Running,
            VerificationOutcome::Passed => ReviewStands::Passed,
            VerificationOutcome::Blocked if ticket.waiver.is_some() => ReviewStands::Waived,
            VerificationOutcome::Blocked if ticket.published_cycle == Some(review.cycle) => {
                ReviewStands::ApprovedBlocked
            }
            VerificationOutcome::Blocked => ReviewStands::Blocked,
        },
    }
}

/// Rule 4: why no review stands on the pull request's head.
fn unreviewed(ticket: &Ticket, pr: &PullRequest) -> Option<&'static str> {
    if ticket.unreviewed().is_some() {
        return Some("it has commits no review has checked");
    }
    let verified = ticket.verification.as_ref();
    let cycle = verified.map(|review| review.cycle);
    let pushed = ticket.pushed_cycle.or(ticket.published_cycle);
    match review(ticket) {
        ReviewStands::None => Some("no review has run"),
        ReviewStands::Running => Some("a review is running"),
        ReviewStands::Blocked => Some("its review ended blocked"),
        ReviewStands::Passed | ReviewStands::Waived => {
            let stands = ticket.standing_commit() == Some(pr.head.as_str())
                || (ticket.pushed.as_deref() == Some(pr.head.as_str()) && pushed == cycle);
            (!stands).then_some("its latest review is not of this head")
        }
        // Only the reviewed commit: which other one the human approved is not kept.
        ReviewStands::ApprovedBlocked => {
            let reviewed = verified.and_then(Verification::verified_commit);
            (reviewed != Some(pr.head.as_str()))
                .then_some("its blocked review is not of this head, and only that commit counts")
        }
    }
}

/// Rule 5: why GitHub does not call it ready to merge.
fn unmergeable(pr: &PullRequest, merge_state_known: bool) -> Option<&'static str> {
    match pr.checks {
        CheckState::Success => {}
        CheckState::Failure => return Some("its checks failed"),
        CheckState::Pending => return Some("its checks have not finished"),
        CheckState::None => return Some("it has no checks"),
    }
    if !merge_state_known {
        return Some("GitHub has not worked out whether it can be merged");
    }
    match pr.merge_state {
        MergeState::Clean => {}
        MergeState::Dirty => return Some("it conflicts with its base"),
        MergeState::Behind => return Some("it is behind its base"),
        MergeState::Blocked => return Some("it is blocked on GitHub"),
        MergeState::Unstable => return Some("a check that is not required has not passed"),
        MergeState::HasHooks | MergeState::Unknown => return Some("GitHub does not call it clean"),
    }
    (pr.unresolved_threads > 0).then_some("it has unresolved threads")
}

/// `owner/name#number`, when it is one that can be on GitHub.
fn pull_request_name(text: &str) -> Option<(String, u64)> {
    let (repository, number) = text.split_once('#')?;
    let digits = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    let number = number.parse().ok().filter(|_| digits)?;
    pr_watch::github_repository(&format!("https://github.com/{repository}"))
        .filter(|(owner, name)| format!("{owner}/{name}") == repository && text.len() <= 200)?;
    Some((repos::key(repository), number))
}

/// Whether a character shows nothing, or changes how the text around it shows: Unicode's category
/// Cf, the line and paragraph separators, the fillers and the variation selectors. The block of
/// tags is refused whole.
fn is_hidden(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
        | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{115f}'..='\u{1160}' | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}'
        | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// A hold's reason, which is shown to people: one line, without what could reorder or hide text.
fn shown_reason(reason: &str) -> Result<&str> {
    let reason = one_line_reason(reason)?;
    ensure!(
        !reason.chars().any(is_hidden),
        "The reason must not hold invisible or direction characters"
    );
    Ok(reason)
}

/// A lift's fields as the tool was given them, or nothing unless each is a string and they name
/// one kind of lift.
enum GivenLift<'a> {
    Merged(&'a str),
    Recheck(&'a str, Option<&'a str>),
    HandCheck(&'a str),
}
fn given_lift(lift: &Value) -> Option<GivenLift<'_>> {
    let mut fields = BTreeMap::new();
    for (key, value) in lift.as_object()? {
        fields.insert(key.as_str(), value.as_str()?);
    }
    let contains = fields.remove("contains");
    if let Some(text) = fields.remove("hand_check") {
        let alone = fields.is_empty() && contains.is_none();
        return alone.then_some(GivenLift::HandCheck(text));
    }
    match (fields.remove("merged"), fields.remove("recheck"), contains) {
        (Some(name), None, None) => Some(GivenLift::Merged(name)),
        (None, Some(ticket), contains) => Some(GivenLift::Recheck(ticket, contains)),
        _ => None,
    }
}
fn is_full_commit(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
/// The head of each of the ticket's reviews that passed.
fn passed_heads(ticket: &Ticket) -> HashSet<&str> {
    (ticket.previous_cycles.iter().chain(&ticket.verification))
        .filter(|review| review.outcome == VerificationOutcome::Passed)
        .filter_map(Verification::verified_commit)
        .collect()
}

/// A ticket's row without what only its history needs, which is most of it. Never saved back.
const SLIM: &str = "json_remove(json_set(t.data,'$.brief',''),'$.ledger','$.previous_cycles')";

/// A message to a ticket's coordinator about its word.
struct Wake {
    id: String,
    body: String,
    /// It is told while a rule fails, so another follows once the head meets every rule.
    wake_when_met: bool,
    /// It carries the human's answer, so no full queue holds it back.
    answers: bool,
}

/// What a named pull request's records on this Mac say.
enum Named {
    Merged,
    Open,
    Closed,
    Unwatched,
}

impl Host {
    fn known(&self, reads: BTreeMap<String, PullRequestRead>, at: i64) -> Result<Known> {
        Ok(Known {
            repositories: self.repositories()?,
            reads,
            at,
        })
    }

    /// The first of rules 1, 2 and 4 to 7 the ticket's open pull request fails; rule 3 is the
    /// word itself. What is not known comes first, as nothing else can be relied on then.
    fn failing(&self, ticket: &Ticket, pr: &PullRequest, known: &Known) -> Result<Option<Failing>> {
        let fail = |rule: u8, unknown: bool, why: &str| {
            Ok(Some(Failing {
                rule,
                unknown,
                why: why.to_owned(),
            }))
        };
        let Some(repository) = known.repository(ticket) else {
            return fail(2, true, "its repository is not on this Mac");
        };
        if !branches_read(repository) {
            return fail(2, true, "which branches GitHub protects was not read");
        }
        match self.pull_request_checks.get(&repository.id) {
            None => return fail(7, true, "its repository was not checked yet"),
            Some(check) if check.error.is_some() => {
                return fail(7, true, "its repository's last check failed");
            }
            Some(_) => {}
        }
        let Some(read) = known.read(ticket, pr) else {
            return fail(7, true, "it was not read");
        };
        if !(0..FRESH_MS).contains(&(known.at - read.read_at)) {
            return fail(7, true, "it was not read in the last 10 minutes");
        }
        if pr.state != PrState::Open {
            return fail(1, false, "it is not open");
        }
        if pr.draft {
            return fail(1, false, "it is a draft");
        }
        if pr.in_merge_queue {
            return fail(1, false, "it is in a merge queue");
        }
        if !ProtectedBranches::of(repository).protects(&pr.base) {
            let why = "its base is not protected, so its coordinator merges it";
            return fail(2, false, why);
        }
        if let Some(why) = unreviewed(ticket, pr) {
            return fail(4, false, why);
        }
        if let Some(why) = unmergeable(pr, read.merge_state_known) {
            return fail(5, false, why);
        }
        if !self.parent_merged(ticket)? {
            return fail(6, false, "the pull request it is stacked on has not merged");
        }
        let under_way = [
            (ticket.publishing.is_some(), "a publish is under way"),
            (
                ticket.retargeting.is_some(),
                "a change of base is under way",
            ),
            (ticket.merging.is_some(), "a merge is under way"),
            (
                ticket.running_try().is_some(),
                "a PR keeper try is under way",
            ),
        ];
        match under_way.into_iter().find(|(running, _)| *running) {
            Some((_, why)) => fail(6, false, why),
            None => Ok(None),
        }
    }

    fn parent_merged(&self, ticket: &Ticket) -> Result<bool> {
        let Some(parent) = &ticket.stacked_on else {
            return Ok(true);
        };
        let state: Option<Option<String>> = self
            .db
            .query_row(
                "SELECT json_extract(data,'$.pull_request.state') FROM tickets WHERE id=?1",
                [parent],
                |r| r.get(0),
            )
            .optional()?;
        Ok(state.flatten().as_deref() == Some("merged"))
    }

    /// The snapshot's rows: each unarchived project's open pull request that merges into a
    /// protected branch, or may, and any that has the coordinator's word.
    pub(crate) fn pull_request_answers(
        &self,
        reads: &pr_reads::Shown,
    ) -> Result<Vec<PullRequestAnswer>> {
        let known = self.known(reads.reads.clone(), now())?;
        // Without what a row never shows, which is most of a ticket.
        let tickets: Vec<(String, Ticket)> = self
            .db
            .prepare(&format!(
                "SELECT s.project_id, {SLIM}
                 FROM tickets t JOIN sessions s ON s.id=t.coordinator_id
                 WHERE s.project_id IS NOT NULL AND coalesce(json_extract(s.data,'$.archived'),0)=0
                   AND json_extract(t.data,'$.pull_request.state')='open' ORDER BY t.rowid"
            ))?
            .query_map([], |r| Ok((r.get(0)?, decode(r, 1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut rows = vec![];
        for (project, ticket) in tickets {
            let Some(pr) = ticket.open_pull_request() else {
                continue;
            };
            let repository = known.repository(&ticket);
            let only_human = repository.is_none_or(|repository| {
                !branches_read(repository) || ProtectedBranches::of(repository).protects(&pr.base)
            });
            if only_human || ticket.merge_word.is_some() {
                rows.push(self.answer(project, &ticket, pr, &known)?);
            }
        }
        Ok(rows)
    }

    /// The one answer about a ticket's open pull request.
    fn answer(
        &self,
        project: String,
        ticket: &Ticket,
        pr: &PullRequest,
        known: &Known,
    ) -> Result<PullRequestAnswer> {
        let word = ticket.merge_word.as_ref();
        let mut was = None;
        let (answer, reason) = match word {
            Some(word) if !word.look_again.is_empty() => {
                was = Some(SaidBefore {
                    kind: word.kind,
                    reason: word.reason.clone(),
                });
                (Answer::LookAgain, Some(word.changes()))
            }
            Some(MergeWord {
                kind: WordKind::Held,
                reason,
                ..
            }) => (Answer::Held, reason.clone()),
            _ => match self.failing(ticket, pr, known)? {
                Some(failing) if failing.unknown => (Answer::Unknown, Some(failing.why)),
                Some(failing) => (Answer::NotYet, Some(failing.why)),
                None if word.is_none() => (Answer::NotSaid, None),
                None => (Answer::Ready, None),
            },
        };
        let review = review(ticket);
        let blocked = matches!(
            review,
            ReviewStands::Waived | ReviewStands::ApprovedBlocked | ReviewStands::Blocked
        );
        let name = known.repository(ticket).and_then(github_name);
        Ok(PullRequestAnswer {
            ticket_id: ticket.id.clone(),
            project_id: project,
            title: first_line(&ticket.title, TITLE_CHARS),
            url: (name.as_ref())
                .map(|name| format!("https://github.com/{name}/pull/{}", pr.number)),
            repository: name.unwrap_or_default(),
            number: pr.number,
            base: pr.base.clone(),
            head: pr.head.clone(),
            answer,
            reason,
            was,
            lifts: word.map(|word| word.lifts.clone()).unwrap_or_default(),
            hand_check: word.and_then(|word| word.hand_check.clone()),
            said_at: word.map(|word| word.at),
            read_at: known.read(ticket, pr).map(|read| read.read_at),
            review,
            waiver: (ticket.waiver.as_ref()).map(|waiver| first_line(waiver, 200)),
            open_findings: match blocked {
                true => Some(self.ticket(&ticket.id)?.open_findings().len()),
                false => None,
            },
        })
    }

    /// `mark_ticket`: the coordinator's word on its ticket's pull request, or taking it back. It
    /// names the pull request, head and base it is about, and nothing else can be marked.
    ///
    /// `answers` are Git's to `mark_questions` of the same call.
    pub(crate) fn mark_ticket(
        &mut self,
        caller: &str,
        args: &Value,
        answers: &Answers,
    ) -> Result<Value> {
        service::only_arguments(
            "mark_ticket",
            args,
            &[
                "ticket_id",
                "word",
                "number",
                "head",
                "base",
                "reason",
                "lifts",
            ],
        )?;
        let string = |key: &str| -> Result<&str> {
            args[key].as_str().with_context(|| format!("Missing {key}"))
        };
        let refusal = "Only the project coordinator that owns the ticket marks it";
        let ticket = self
            .owned_ticket(caller, string("ticket_id")?)
            .ok()
            .context(refusal)?;
        let pr = (ticket.pull_request.as_ref())
            .context("The ticket has no pull request to mark; nothing was marked")?;
        let same = args["number"].as_u64() == Some(pr.number)
            && string("head")? == pr.head
            && string("base")? == pr.base;
        ensure!(
            same,
            "Give the number, head and base of the ticket's pull request as Wiffletree last read it: #{} at {} into {}. Nothing was marked",
            pr.number,
            pr.head,
            pr.base
        );
        let given = |key: &str| args.get(key).filter(|value| !value.is_null());
        let bare = given("reason").is_none() && given("lifts").is_none();
        let mut hand_check = None;
        let (kind, reason, lifts) = match string("word")? {
            "withdraw" => {
                ensure!(bare, "reason and lifts are for held; nothing was marked");
                ensure!(
                    ticket.merge_word.is_some(),
                    "PR #{} has no mark to withdraw",
                    pr.number
                );
                self.take_back(&ticket, pr)?;
                return self.marked(&ticket, pr, "withdrawn", false);
            }
            "ready" => {
                ensure!(bare, "reason and lifts are for held; nothing was marked");
                let known = self.known(self.reads_of([&ticket.id], now()), now())?;
                if let Some(failing) = self.failing(&ticket, pr, &known)? {
                    bail!(
                        "PR #{} can't be marked ready: rule {}, {}. Nothing was marked",
                        pr.number,
                        failing.rule,
                        failing.why
                    );
                }
                (WordKind::Ready, None, vec![])
            }
            "held" => {
                ensure!(
                    pr.state == PrState::Open,
                    "PR #{} is not open; nothing was marked",
                    pr.number
                );
                let reason = args["reason"]
                    .as_str()
                    .context("Give reason: why it is held, in one line. Nothing was marked")?;
                let reason = shown_reason(reason)?.to_owned();
                let lifts;
                (lifts, hand_check) = self.lifts(&ticket, pr, args, answers)?;
                (WordKind::Held, Some(reason), lifts)
            }
            _ => bail!("word is ready, held or withdraw; nothing was marked"),
        };
        let word = MergeWord {
            id: new_id(),
            kind,
            number: pr.number,
            head: pr.head.clone(),
            base: pr.base.clone(),
            reason,
            at: now(),
            cycle: (ticket.previous_cycles.iter().chain(&ticket.verification))
                .rfind(|review| review.outcome != VerificationOutcome::Running)
                .map(|review| review.cycle),
            lifts,
            look_again: vec![],
            wake_when_met: false,
            hand_check,
            hand_check_ended: None,
        };
        let asking = word.asks().is_some();
        let waits = word.hand_check.is_some();
        self.atomically(|host| {
            host.store_word(&ticket, pr, Some(word.clone()), None)?;
            match asking {
                true => host.ask_hand_check(&ticket, &word),
                false => Ok(()),
            }
        })?;
        let sending = (ticket.merging.as_ref()).is_some_and(|m| m.stage == MergeStage::Merging);
        if kind == WordKind::Held {
            let mut ticket = self.ticket(&ticket.id)?;
            self.withdraw_merge(&mut ticket, "the coordinator held the pull request")?;
        }
        let mut answer = self.marked(&ticket, pr, kind.label(), sending)?;
        if waits {
            answer["hand_check"] = json!(match asking {
                true => "The human is asked in the Inbox; the answer wakes you.",
                false =>
                    "Not asked yet: hold it again for the hand check alone once the rest is settled.",
            });
        }
        Ok(answer)
    }

    /// Notes in the history that a word was given, never its reason, and answers the tool.
    fn marked(
        &self,
        ticket: &Ticket,
        pr: &PullRequest,
        word: &str,
        sending: bool,
    ) -> Result<Value> {
        let project = self.session(&ticket.coordinator_id)?.project_id;
        let detail = format!(
            "{}: PR #{} {word} at {}",
            ticket.id,
            pr.number,
            short_sha(&pr.head)
        );
        let by = Some(ticket.coordinator_id.as_str());
        Self::event(&self.db, &project, by, "ticket_marked", &detail)?;
        let mut answer =
            json!({"status": word, "pull_request": pr.number, "head": pr.head, "base": pr.base});
        if sending {
            answer["note"] = json!(
                "A merge of this pull request was already running and may have been sent; its result arrives as a message."
            );
        }
        Ok(answer)
    }

    /// A hold's lifts and its hand check from the tool's arguments, refusing those that can never
    /// happen.
    fn lifts(
        &self,
        ticket: &Ticket,
        pr: &PullRequest,
        args: &Value,
        answers: &Answers,
    ) -> Result<(Vec<Lift>, Option<String>)> {
        let given = args["lifts"].as_array().map_or(&[][..], Vec::as_slice);
        ensure!(
            (1..=MAX_LIFTS).contains(&given.len()),
            "Give lifts: 1 to {MAX_LIFTS} things that lift the hold. Nothing was marked"
        );
        let (mut lifts, mut hand_check) = (vec![], None);
        for lift in given {
            service::only_arguments(
                "A lift",
                lift,
                &["merged", "recheck", "contains", "hand_check"],
            )?;
            lifts.push(match given_lift(lift) {
                Some(GivenLift::Merged(name)) => self.merged_lift(ticket, pr, name)?,
                Some(GivenLift::Recheck(id, contains)) => {
                    self.recheck_lift(ticket, id, contains, answers)?
                }
                Some(GivenLift::HandCheck(text)) => {
                    ensure!(
                        hand_check.is_none(),
                        "A hold has at most one hand_check. Nothing was marked"
                    );
                    hand_check = Some(hand_check::shown_text(text)?.to_owned());
                    continue;
                }
                None => bail!(
                    "Each lift is merged, as owner/name#number, or recheck, a ticket id, with contains, a full commit, if you want, or hand_check, what the human is to try, each a string. Nothing was marked"
                ),
            });
        }
        Ok((lifts, hand_check))
    }

    fn merged_lift(&self, ticket: &Ticket, pr: &PullRequest, name: &str) -> Result<Lift> {
        let (repository, number) = pull_request_name(name)
            .context("merged names a pull request as owner/name#number. Nothing was marked")?;
        let own = self.ticket_repository(ticket)?;
        ensure!(
            number != pr.number || !pr_reads::names(&own).contains(&repository),
            "A pull request can't wait for its own merge. Nothing was marked"
        );
        match self.named_pull_request(&repository, number)? {
            Named::Open => Ok(Lift::Merged(name.to_owned())),
            Named::Merged => bail!(
                "That pull request has already merged, so its merge can't lift the hold: give a recheck that contains its merge commit. Nothing was marked"
            ),
            Named::Closed => {
                bail!("That pull request was closed without merging. Nothing was marked")
            }
            Named::Unwatched => bail!(
                "That pull request isn't one Wiffletree watches on this Mac, so it would never see it merge. Nothing was marked"
            ),
        }
    }

    /// What Git must be asked before the call can be decided: whether it has each re-check's
    /// commit, and whether a head that already passed contains it.
    pub(crate) fn mark_questions(&self, caller: &str, args: &Value) -> Vec<Question> {
        let Ok(ticket) = (args["ticket_id"].as_str().context("Missing ticket_id"))
            .and_then(|id| self.owned_ticket(caller, id))
        else {
            return vec![];
        };
        let given = args["lifts"].as_array().map_or(&[][..], Vec::as_slice);
        let named = (given.iter().take(MAX_LIFTS)).filter_map(|lift| match given_lift(lift)? {
            GivenLift::Recheck(id, Some(commit)) if is_full_commit(commit) => {
                Some((self.own_open_ticket(&ticket, id)?, commit))
            }
            _ => None,
        });
        named
            .flat_map(|(named, commit)| {
                let heads = passed_heads(&named).into_iter().map(Some);
                (heads.chain([None]))
                    .filter_map(|head| self.question(&named, head, commit).ok())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn question(&self, ticket: &Ticket, head: Option<&str>, commit: &str) -> Result<Question> {
        Ok(Question {
            repository: self.ticket_repository(ticket)?.path.into(),
            head: head.map(Into::into),
            commit: commit.into(),
        })
    }

    fn own_open_ticket(&self, ticket: &Ticket, id: &str) -> Option<Ticket> {
        let named = self.ticket(id).ok()?;
        (named.coordinator_id == ticket.coordinator_id && named.is_open()).then_some(named)
    }

    fn recheck_lift(
        &self,
        ticket: &Ticket,
        id: &str,
        contains: Option<&str>,
        answers: &Answers,
    ) -> Result<Lift> {
        let named = self
            .own_open_ticket(ticket, id)
            .context("recheck names one of your own open tickets, by id. Nothing was marked")?;
        if let Some(commit) = contains {
            ensure!(
                is_full_commit(commit),
                "contains is a full commit, 40 lowercase hexadecimal digits. Nothing was marked"
            );
            let answer = |head| anyhow::Ok(answers.get(&self.question(&named, head, commit)?));
            if let Some(ancestry::Answer::Unknown(_)) = answer(None)? {
                bail!(
                    "contains is not a commit this Mac has in that ticket's repository; fetch it there first. Nothing was marked"
                );
            }
            for head in passed_heads(&named).into_iter().map(Some).chain([None]) {
                match answer(head)? {
                    // A head this Mac no longer has contains nothing that can be told.
                    Some(ancestry::Answer::Without | ancestry::Answer::Unknown(_)) => {}
                    Some(ancestry::Answer::Contains) => bail!(
                        "That re-check already passed on a head that contains the commit, so it can't lift the hold. Nothing was marked"
                    ),
                    // Its review changed while Git was asked, or Git gave no answer.
                    Some(ancestry::Answer::Failed) | None => bail!(
                        "Whether that re-check already passed could not be told; call mark_ticket again. Nothing was marked"
                    ),
                }
            }
        }
        let after_cycle = (named.verification.as_ref()).map_or(0, |review| {
            // One that runs now has not ended, so it may lift the hold.
            match review.outcome {
                VerificationOutcome::Running => review.cycle.saturating_sub(1),
                _ => review.cycle,
            }
        });
        Ok(Lift::Recheck {
            ticket: named.id,
            after_cycle,
            contains: contains.map(Into::into),
        })
    }

    /// What this Mac's tickets, of any project, record of a pull request.
    fn named_pull_request(&self, repository: &str, number: u64) -> Result<Named> {
        let records: Vec<(String, String, bool)> = self
            .db
            .prepare(
                "SELECT coalesce(json_extract(t.data,'$.repository_id'),''),
                    json_extract(t.data,'$.pull_request.state'),
                    coalesce(json_extract(s.data,'$.archived'),0)
                 FROM tickets t JOIN sessions s ON s.id=t.coordinator_id
                 WHERE json_extract(t.data,'$.pull_request.number')=?1",
            )?
            .query_map([number], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let repositories = self.repositories()?;
        let of_it: Vec<(&str, bool)> = records
            .iter()
            .filter(|(id, ..)| {
                (repositories.iter()).any(|r| {
                    r.id == *id && pr_reads::names(r).iter().any(|name| name == repository)
                })
            })
            .map(|(_, state, archived)| (state.as_str(), *archived))
            .collect();
        let any = |state: &str| of_it.iter().any(|(s, _)| *s == state);
        Ok(match () {
            _ if any("merged") => Named::Merged,
            _ if of_it.contains(&("open", false)) => Named::Open,
            _ if any("closed") => Named::Closed,
            _ => Named::Unwatched,
        })
    }

    /// What a hold's lift came to, if anything.
    fn lifted(&self, at: usize, lift: &Lift) -> Result<Option<Cause>> {
        match lift {
            Lift::Unknown(_) => Ok(None),
            Lift::Merged(name) => {
                let Some((repository, number)) = pull_request_name(name) else {
                    return Ok(Some(Cause::Impossible(at)));
                };
                Ok(match self.named_pull_request(&repository, number)? {
                    Named::Merged => Some(Cause::Lifted(at)),
                    Named::Open => None,
                    Named::Closed | Named::Unwatched => Some(Cause::Impossible(at)),
                })
            }
            Lift::Recheck {
                ticket,
                after_cycle,
                contains,
            } => {
                let Some(ticket) = self.reviews(ticket)? else {
                    return Ok(Some(Cause::Impossible(at)));
                };
                let (mut passed, mut waits) = (false, false);
                let reviews = ticket.previous_cycles.iter().chain(&ticket.verification);
                for review in reviews.filter(|review| review.cycle > *after_cycle) {
                    let Some(head) = (review.verified_commit())
                        .filter(|_| review.outcome == VerificationOutcome::Passed)
                    else {
                        continue;
                    };
                    let Some(commit) = contains else {
                        passed = true;
                        continue;
                    };
                    match (self.words).answer(&self.question(&ticket, Some(head), commit)?) {
                        Some(ancestry::Answer::Contains) => passed = true,
                        // Neither lifts the hold nor ends its wait.
                        None | Some(ancestry::Answer::Failed) => waits = true,
                        Some(ancestry::Answer::Without | ancestry::Answer::Unknown(_)) => {}
                    }
                }
                Ok(match (passed, waits || ticket.is_open()) {
                    (true, _) => Some(Cause::Lifted(at)),
                    (false, true) => None,
                    (false, false) => Some(Cause::Impossible(at)),
                })
            }
        }
    }

    /// The ticket with its reviews and nothing else of its history.
    fn reviews(&self, id: &str) -> Result<Option<Ticket>> {
        let row =
            "SELECT json_remove(json_set(data,'$.brief',''),'$.ledger') FROM tickets WHERE id=?1";
        Ok(self.db.query_row(row, [id], |r| decode(r, 0)).optional()?)
    }

    fn reads_of<'a>(
        &self,
        tickets: impl IntoIterator<Item = &'a String>,
        at: i64,
    ) -> BTreeMap<String, PullRequestRead> {
        (tickets.into_iter())
            .filter_map(|id| Some((id.clone(), self.pr_reads.read(id, at)?)))
            .collect()
    }

    /// Where the coordinator's own word is set or taken back. The sweep and the move to another
    /// coordinator (`flatten`) add causes to it, as a save does, and the sweep notes what a wake
    /// leaves owed.
    fn store_word(
        &self,
        ticket: &Ticket,
        pr: &PullRequest,
        word: Option<MergeWord>,
        wake_when_met: Option<String>,
    ) -> Result<()> {
        let mut ticket = self.ticket(&ticket.id)?;
        ticket.merge_word = word;
        ticket.word_head = Some(WordHead {
            number: pr.number,
            head: pr.head.clone(),
            wake_when_met,
        });
        self.write_ticket(&ticket)
    }

    /// Takes the word back, noting whether the head still has to meet a rule.
    fn take_back(&self, ticket: &Ticket, pr: &PullRequest) -> Result<()> {
        let known = self.known(self.reads_of([&ticket.id], now()), now())?;
        let failing = self.failing(ticket, pr, &known)?;
        let taken = ticket.merge_word.as_ref().map(|word| word.id.clone());
        self.store_word(ticket, pr, None, taken.filter(|_| failing.is_some()))
    }

    /// Every write of a ticket after its creation but the migration's (`flatten`), which withdraws
    /// its questions itself. A question its word no longer asks is withdrawn with it.
    fn write_ticket(&self, ticket: &Ticket) -> Result<()> {
        self.db.execute_batch("SAVEPOINT write_ticket")?;
        let written = self.write_with_question(ticket);
        self.db.execute_batch(match written {
            Ok(()) => "RELEASE write_ticket",
            Err(_) => "ROLLBACK TO write_ticket; RELEASE write_ticket",
        })?;
        written
    }
    fn write_with_question(&self, ticket: &Ticket) -> Result<()> {
        let asked = hand_check::asked(ticket);
        hand_check::withdraw(
            &self.db,
            &ticket.coordinator_id,
            &ticket.id,
            asked.as_deref(),
        )?;
        self.db.execute(
            "UPDATE tickets SET data=?2 WHERE id=?1",
            params![ticket.id, encode(ticket)?],
        )?;
        self.words.changed();
        Ok(())
    }

    /// Saves the ticket with the stored word, whatever this copy of it says, and in the same
    /// write with what the ticket now says happened since the word.
    pub(crate) fn save_ticket(&self, ticket: &Ticket) -> Result<()> {
        let stored: Option<(Option<String>, Option<String>)> = self
            .db
            .query_row(
                "SELECT json_extract(data,'$.merge_word'), json_extract(data,'$.word_head')
                 FROM tickets WHERE id=?1",
                [&ticket.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (word, head) = stored.unwrap_or_default();
        let mut saved = ticket.clone();
        saved.merge_word = word.map(|word| serde_json::from_str(&word)).transpose()?;
        saved.word_head = head.map(|head| serde_json::from_str(&head)).transpose()?;
        if let Some(mut word) = saved.merge_word.take() {
            word.follow(ticket, now());
            saved.merge_word = Some(word);
        }
        self.write_ticket(&saved)
    }

    /// Records the lifts that happened, and sends the wakes that are due and were not sent. Runs
    /// on the host thread before a turn may start, so one change's messages reach one turn.
    /// Returns whether it changed or sent anything. It reads only open pull requests: an ended
    /// one's mark stays, so what happens meanwhile is found and told if it opens again.
    pub(crate) fn sweep_words(&mut self) -> bool {
        let due = self.words.due.is_some_and(|due| due <= Instant::now());
        if !self.words.stale.replace(false) && !due {
            return false;
        }
        match self.sweep() {
            Ok(changed) => changed,
            Err(e) => {
                eprintln!("Workspace marks: {e:#}");
                false
            }
        }
    }

    fn sweep(&mut self) -> Result<bool> {
        let tickets: Vec<Ticket> = self.list_data(
            &format!(
                "SELECT {SLIM} FROM tickets t
                 WHERE json_extract(data,'$.pull_request.state')='open'
                   AND coordinator_id NOT IN (SELECT id FROM sessions WHERE {ARCHIVED_FLAG}=1)
                 ORDER BY rowid"
            ),
            [],
        )?;
        self.words.due = None;
        let mut waiting = Waiting::new();
        if tickets.is_empty() {
            self.words.seen.clear();
            self.words.answers.clear();
            return Ok(false);
        }
        let at = now();
        let known = self.known(self.reads_of(tickets.iter().map(|t| &t.id), at), at)?;
        let mut changed = false;
        for ticket in tickets {
            match self.sweep_ticket(ticket, &known, &mut waiting) {
                Ok(this) => changed |= this,
                Err(e) => eprintln!("Workspace marks: {e:#}"),
            }
        }
        self.words.due = waiting.values().map(|(_, due)| *due).min();
        self.words.seen = (waiting.into_iter())
            .map(|(key, (seen, _))| (key, seen))
            .collect();
        let used = self.words.used.take();
        self.words.answers.retain(|asked, _| used.contains(asked));
        // What the sweep itself wrote needs no sweep.
        self.words.stale.set(false);
        Ok(changed)
    }

    fn sweep_ticket(
        &mut self,
        mut ticket: Ticket,
        known: &Known,
        waiting: &mut Waiting,
    ) -> Result<bool> {
        let mut changed = false;
        if let Some(mut word) = ticket.merge_word.take() {
            let lifts = word.lifts.clone();
            for (at, lift) in lifts.iter().enumerate() {
                if word.look_again.iter().any(|l| l.cause.lift() == Some(at)) {
                    continue;
                }
                if let Some(cause) = self.lifted(at, lift)? {
                    changed |= word.look(cause, known.at);
                }
            }
            if let Some(ended) = self.hand_check_ended(&ticket, &word)? {
                word.hand_check_ended = Some(ended);
                word.look(word.hand_check_cause(), known.at);
                changed = true;
            }
            ticket.merge_word = Some(word);
            if changed {
                let mut whole = self.ticket(&ticket.id)?;
                whole.merge_word = ticket.merge_word.clone();
                self.write_ticket(&whole)?;
            }
        }
        let Some(pr) = ticket.open_pull_request() else {
            return Ok(changed);
        };
        for wake in self.word_wakes(&ticket, pr, known, waiting)? {
            match self.send_wake(&ticket, &wake) {
                Ok(()) => changed = true,
                // Such as a full queue. Nothing records it as sent, so the next sweep sends it.
                Err(e) => eprintln!("Workspace marks: {}: {e:#}", wake.id),
            }
        }
        Ok(changed)
    }

    /// Sends a wake, with what it leaves owed in the same write.
    fn send_wake(&mut self, ticket: &Ticket, wake: &Wake) -> Result<()> {
        self.atomically(|host| {
            let delivery = match wake.answers {
                true => Delivery::PastCap,
                false => Delivery::Turn,
            };
            let to = &ticket.coordinator_id;
            host.queue(&wake.id, None, to, &wake.body, &[], &[], delivery)?;
            let mut stored = host.ticket(&ticket.id)?;
            match &mut stored.merge_word {
                Some(word) if word.wake_when_met != wake.wake_when_met => {
                    word.wake_when_met = wake.wake_when_met;
                    host.write_ticket(&stored)
                }
                _ => Ok(()),
            }
        })
    }

    /// The wakes about the ticket's word that are due and were never sent. `waiting` gets a new
    /// head that waits, with when this host first saw it and when it has waited long enough.
    fn word_wakes(
        &self,
        ticket: &Ticket,
        pr: &PullRequest,
        known: &Known,
        waiting: &mut Waiting,
    ) -> Result<Vec<Wake>> {
        let named = format!(
            "PR #{} for ticket \"{}\" ({})",
            pr.number, ticket.title, ticket.id
        );
        let met = || Ok::<_, anyhow::Error>(self.failing(ticket, pr, known)?.is_none());
        let met_again =
            |word: &str| format!("{PR_NOTICE_PREFIX}{}:met:{word}:{}", ticket.id, pr.head);
        let say = format!(
            "{named} meets every rule for the human to merge it at head {}, except your word. Say ready or held for this head with mark_ticket. Nobody merges it on your word alone.",
            short_sha(&pr.head)
        );
        let Some(word) = &ticket.merge_word else {
            let said = (ticket.word_head.as_ref())
                .filter(|said| said.number == pr.number && said.head == pr.head);
            let id = match said {
                None => format!(
                    "{PR_NOTICE_PREFIX}{}:word:{}:{}",
                    ticket.id, pr.number, pr.head
                ),
                Some(said) => match &said.wake_when_met {
                    Some(word) => met_again(word),
                    None => return Ok(vec![]),
                },
            };
            if self.message_exists(&id)? || !met()? {
                return Ok(vec![]);
            }
            return Ok(vec![Wake {
                id,
                body: say,
                wake_when_met: false,
                answers: false,
            }]);
        };
        let id = |look: &LookAgain| {
            format!(
                "{PR_NOTICE_PREFIX}{}:look:{}:{}",
                ticket.id, word.id, look.n
            )
        };
        let mut untold = vec![];
        for look in &word.look_again {
            if !self.message_exists(&id(look))? {
                untold.push(look);
            }
        }
        if untold.is_empty() {
            let id = met_again(&word.id);
            if !word.wake_when_met || self.message_exists(&id)? || !met()? {
                return Ok(vec![]);
            }
            return Ok(vec![Wake {
                id,
                body: say,
                wake_when_met: false,
                answers: false,
            }]);
        }
        let met = met()?;
        // Checks of a new head take a while, in which ready would be refused.
        if let ([look], WordKind::Ready) = (&untold[..], word.kind)
            && matches!(look.cause, Cause::Head(_))
            && !met
            && let Some(wait) = self.head_waits(word, look, known.at)
        {
            waiting.insert((word.id.clone(), look.n), wait);
            return Ok(vec![]);
        }
        untold.sort_by_key(|look| look.n);
        let answer = self.hand_check_answer(ticket, word)?;
        Ok((untold.into_iter())
            .map(|look| {
                let answer = (answer.as_ref()).filter(|_| {
                    look.cause == word.hand_check_cause()
                });
                let quoted = answer.map_or(String::new(), |answer| format!(": {answer}"));
                let body = format!(
                    "{named}: your mark ({}) needs another look, because {}{quoted}. Until you mark it again with mark_ticket it counts as neither ready nor held, and merge_ticket refuses it.",
                    word.kind.label(),
                    word.change(&look.cause)
                );
                Wake {
                    id: id(look),
                    body,
                    wake_when_met: !met,
                    answers: answer.is_some(),
                }
            })
            .collect())
    }

    /// When the host first saw a new head and when it has waited long enough, or `None` once it
    /// has: an hour by the clock, or of running time, so a clock set back cannot hold the wake.
    fn head_waits(
        &self,
        word: &MergeWord,
        look: &LookAgain,
        at: i64,
    ) -> Option<(Instant, Instant)> {
        let now = Instant::now();
        let key = (word.id.clone(), look.n);
        let seen = self.words.seen.get(&key).copied();
        let by_clock = match u64::try_from(at - look.at) {
            Ok(passed) => HEAD_WAIT.checked_sub(Duration::from_millis(passed)),
            // Set back since: while this host has watched, its running time tells.
            Err(_) => seen.map(|_| HEAD_WAIT),
        };
        let seen = seen.unwrap_or(now);
        let by_running = HEAD_WAIT.checked_sub(now.duration_since(seen));
        let left = by_clock?.min(by_running?);
        (!left.is_zero()).then(|| (seen, now + left))
    }
}

/// Why the ticket's word stops `merge_ticket`, without the coordinator's own reason, which only
/// the coordinator's call is told.
pub(crate) fn stops_merge(ticket: &Ticket) -> Option<String> {
    let word = ticket.merge_word.as_ref()?;
    match (word.look_again.is_empty(), word.kind) {
        (false, _) => Some(format!(
            "the coordinator's mark on PR #{} needs another look",
            word.number
        )),
        (true, WordKind::Held) => Some(format!("the coordinator holds PR #{}", word.number)),
        (true, WordKind::Ready) => None,
    }
}

/// `stops_merge` for the ticket's own coordinator, which wrote the reason.
pub(crate) fn refuse_merge(ticket: &Ticket) -> Result<()> {
    let (Some(why), Some(word)) = (stops_merge(ticket), &ticket.merge_word) else {
        return Ok(());
    };
    let changes = match word.look_again.is_empty() {
        true => String::new(),
        false => format!(", because {}", word.changes()),
    };
    let reason = match &word.reason {
        Some(reason) => format!(". Your reason for holding it: {reason}"),
        None => String::new(),
    };
    bail!(
        "Not merged: {why}{changes}{reason}. Mark it again or withdraw the mark with mark_ticket first"
    )
}

#[cfg(test)]
pub(crate) mod tests;
