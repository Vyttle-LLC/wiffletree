//! Ticket verification. One call starts every verifier of the review level the coordinator names
//! on the ticket's current commit; the scheduler runs a round's verifiers together. Verifiers are read-only. Failures go
//! back to the implementer, only failed verifiers re-run, rounds are capped, and the project
//! coordinator wakes once, when the cycle ends. A verifier is archived as soon as it passes, and
//! the rest when the cycle ends, so every cycle starts fresh sessions.
use crate::*;
use serde::Deserialize;
use std::collections::BTreeSet;

const WORKTREE_CHANGED: &str = "worktree changed during verification";
const UNCOMMITTED: &str = "The worktree has uncommitted or untracked files; ask the implementer to commit or discard them";
/// Bounds on a finding's fields; they keep a ticket's ledger small in `workspace_context`.
const FINDING_LINE_BYTES: usize = 256;
const FINDING_TEXT_BYTES: usize = 2048;

/// How a report relates to the ticket's verification cycle.
enum Routing {
    /// No cycle is running: a non-progress report sets the ticket's state to its kind.
    Plain,
    /// A cycle is running but does not route this report; it wakes the coordinator as usual.
    Unrouted,
    /// A verifier's result for the round input it last took, recorded even after the cycle ended.
    Verdict,
    /// Any other verdict from one of the cycle's verifiers, such as one answering an earlier
    /// cycle's input: stored quietly, changing neither the ticket nor the cycle.
    Late,
    /// The implementer is ready again after a failed round.
    Ready,
    /// Any other implementer report ends the cycle as blocked.
    Ends,
}

/// `answered` is the round input the reporter last took: its latest consumed `verify:` message.
fn routing(ticket: &Ticket, session: &Session, kind: &str, answered: Option<&str>) -> Routing {
    let Some(verification) = &ticket.verification else {
        return Routing::Plain;
    };
    // A session that ever took round input is one of the ticket's verifiers, even after the
    // settings dropped it and a later cycle's record no longer lists it.
    let verifier = answered.is_some()
        || verification
            .rounds
            .iter()
            .flat_map(|r| &r.verifiers)
            .any(|v| v.session_id == session.id);
    if verifier && matches!(kind, "passed" | "failed" | "blocked") {
        // Sessions are reused across rounds, and a restored archived verifier can reappear in a
        // later cycle, so a verdict counts only for the input it answers.
        let current = verification.current_round().is_some_and(|round| {
            round.verifiers.iter().any(|v| {
                v.session_id == session.id
                    && v.result == VerifierResult::Pending
                    && Some(v.message_id.as_str()) == answered
            })
        });
        return if current {
            Routing::Verdict
        } else {
            Routing::Late
        };
    }
    if verification.outcome != VerificationOutcome::Running {
        return Routing::Plain;
    }
    match (session.role, kind) {
        (Role::Implementer, "ready_for_testing") => Routing::Ready,
        (Role::Implementer, _) => Routing::Ends,
        _ => Routing::Unrouted,
    }
}

/// Whether a round of the ticket's latest cycle already counted the report.
fn counted(ticket: &Ticket, report_id: &str) -> bool {
    ticket.verification.as_ref().is_some_and(|v| {
        (v.rounds.iter().flat_map(|r| &r.verifiers))
            .any(|run| run.report_id.as_deref() == Some(report_id))
    })
}

/// The ticket worktree's checked-out commit.
pub(crate) fn head(ticket: &Ticket) -> Result<String> {
    worktrees::head(Path::new(&ticket.worktree))
        .with_context(|| format!("Read HEAD of \"{}\" ({})", ticket.title, ticket.id))
}

fn is_clean(ticket: &Ticket) -> Result<bool> {
    worktrees::is_clean(Path::new(&ticket.worktree))
        .with_context(|| format!("Check \"{}\" ({})", ticket.title, ticket.id))
}

/// Every verifier session of the ticket's latest cycle.
fn cycle_verifiers(ticket: &Ticket) -> Vec<String> {
    ticket.verification.as_ref().map_or(vec![], |v| {
        v.latest_results()
            .into_iter()
            .map(|run| run.session_id.clone())
            .collect()
    })
}

/// How many full reviews the ticket has started, its latest cycle included. Re-checks are not
/// counted against the cycle cap.
pub(crate) fn full_reviews(ticket: &Ticket) -> usize {
    ticket
        .previous_cycles
        .iter()
        .chain(&ticket.verification)
        .filter(|v| v.is_full_review())
        .count()
}

/// The rules that keep a lighter level from lowering the bar for accepting or publishing: a
/// re-check starts only on a ticket whose latest cycle passed, no level leaves out a configured
/// verifier that has an open finding, and full reviews stop at the cycle cap. With these, every
/// passed cycle rests on a passed full review.
fn level_may_start(
    ticket: &Ticket,
    settings: &VerificationSettings,
    level: &ReviewLevel,
) -> Result<()> {
    if level.kind == LevelKind::Recheck {
        let full_reviews: Vec<&str> = settings
            .levels
            .iter()
            .filter(|l| l.kind == LevelKind::FullReview)
            .map(|l| l.name.as_str())
            .collect();
        let full_reviews = or_list(&full_reviews);
        match ticket.verification.as_ref().map(|v| v.outcome) {
            Some(VerificationOutcome::Passed) => {}
            None => bail!(
                "{} is a re-check, and this ticket has not passed a review yet. Start with a full review: {full_reviews}.",
                level.name
            ),
            Some(_) => bail!(
                "{} is a re-check, and this ticket's last review ended blocked. Run a full review ({full_reviews}), accept with a waiver, close the ticket or ask the human.",
                level.name
            ),
        }
    }
    for outside in settings.verifiers.iter().filter(|v| !level.runs(&v.focus)) {
        let open: Vec<&str> = ticket
            .ledger
            .iter()
            .filter(|e| e.status == EntryStatus::Open && e.focus == outside.focus)
            .map(|e| e.id.as_str())
            .collect();
        let (findings, them) = match open.as_slice() {
            [] => continue,
            [one] => ("finding", *one),
            _ => ("findings", "them"),
        };
        bail!(
            "{focus} has the open {findings} {}, and {} does not run {focus}. Use a level that runs it, or settle {them} with triage_findings.",
            open.join(", "),
            level.name,
            focus = outside.focus
        );
    }
    ensure!(
        level.kind == LevelKind::Recheck || full_reviews(ticket) < settings.max_cycles as usize,
        "Ticket \"{}\" has used its {} full reviews. More review rarely pays for itself from here: read any commits no review checked yourself, then accept_ticket or publish_ticket with waived naming each one by its short SHA, file what remains as follow-ups, or close the ticket. Ask the human only when the waiver would settle a product, security or data-loss decision. Do not ask the human for more full reviews.",
        ticket.title,
        settings.max_cycles
    );
    Ok(())
}

/// What a blocked report says the verifier needs before it can sign off.
#[derive(Clone, Copy)]
pub(crate) enum BlockedOn<'a> {
    /// The reporter's own `blocked_on` line, which a verifier's blocked report needs.
    Said(Option<&'a str>),
    /// The host's reason the agent's turn was held, reported for it: a verifier held so never
    /// ran.
    Held(&'a str),
}

/// Why a verifier's pending run says it didn't run once its turn ended without a report.
const TURN_WITHOUT_REPORT: &str = "its turn ended without a report";

/// The longest `blocked_on` a verifier may give, in characters.
const BLOCKED_ON_CHARS: usize = 200;

/// `text` trimmed, when it is one non-empty line of at most `limit` characters; otherwise an
/// error naming the argument.
pub(crate) fn one_line<'a>(text: &'a str, limit: usize, name: &str) -> Result<&'a str> {
    let text = text.trim();
    ensure!(
        !text.is_empty() && !text.chars().any(breaks_or_hides) && text.chars().count() <= limit,
        "{name} must be one line of at most {limit} characters, with no invisible or direction characters"
    );
    Ok(text)
}

/// A report's line as a `blocked_on`: it ends at a line break, as Unicode's line breaking
/// forces one, a tab is a space, and what else a `blocked_on` may not hold is left out.
fn cut_to_one_line(line: &str) -> String {
    (line.trim().chars())
        .take_while(|c| !matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}'))
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|&c| !breaks_or_hides(c))
        .collect()
}

fn verifier_label(run: &VerifierRun) -> String {
    run.role.agent_label(Some(&run.focus))
}

/// Refuses a finding that is malformed or exceeds the bounds, before anything is stored.
fn check_findings(findings: &[ReportedFinding]) -> Result<()> {
    for reported in findings {
        let finding = &reported.finding;
        for (name, line) in [
            ("location", &finding.location),
            ("summary", &finding.summary),
        ] {
            text(line, FINDING_LINE_BYTES).with_context(|| format!("Finding {name}"))?;
            ensure!(
                !line.chars().any(breaks_or_hides),
                "A finding's {name} is one line, with no invisible or direction characters"
            );
        }
        ensure!(
            finding.trigger.len() <= FINDING_TEXT_BYTES
                && finding.evidence.len() <= FINDING_TEXT_BYTES,
            "A finding's trigger and evidence are at most {FINDING_TEXT_BYTES} bytes each"
        );
    }
    Ok(())
}

/// Each reported id must name an open, noted, follow-up or won't-fix entry of the verifier's
/// focus.
fn check_ids(ticket: &Ticket, focus: &str, findings: &[ReportedFinding]) -> Result<()> {
    for id in findings.iter().filter_map(|f| f.id.as_deref()) {
        ensure!(
            ticket.ledger.iter().any(|e| e.id == id
                && e.focus == focus
                && (matches!(e.status, EntryStatus::Open | EntryStatus::Noted)
                    || e.status.is_settled())),
            "{id} is not an open, noted, follow-up or won't-fix finding of {focus}; report a new finding without an id"
        );
    }
    Ok(())
}

/// A finding that fails its verifier's check: evidenced, blocking and not one the coordinator
/// already settled.
fn is_failing(ledger: &[LedgerEntry], reported: &ReportedFinding) -> bool {
    let settled = reported
        .id
        .as_deref()
        .is_some_and(|id| ledger.iter().any(|e| e.id == id && e.status.is_settled()));
    reported.finding.is_evidenced_blocking() && !settled
}

/// Applies a check to the ledger: when it `completed`, the focus's open entries it did not report
/// again are fixed; a blocked check leaves them open. An open entry it reports again stays open
/// with the new report, a noted one becomes open when reported again as an evidenced blocking
/// finding, and new findings are added. A settled entry reported again is left alone. A keeper review, which may be withdrawn with exactly the
/// entries it recorded, leaves a noted entry alone too, recording an evidenced blocking re-report
/// of it as a new entry.
fn record_findings(
    ticket: &mut Ticket,
    focus: &str,
    (cycle, round): (u32, u32),
    keeper: bool,
    completed: bool,
    findings: &[ReportedFinding],
) {
    let withdrawn = ticket.withdrawn_findings();
    let ledger = &mut ticket.ledger;
    let status = |finding: &Finding| {
        if finding.is_evidenced_blocking() {
            EntryStatus::Open
        } else if finding.severity == Severity::Blocking {
            EntryStatus::Untriaged
        } else {
            EntryStatus::Noted
        }
    };
    for entry in ledger
        .iter_mut()
        .filter(|e| completed && e.focus == focus && e.status == EntryStatus::Open)
    {
        if !findings.iter().any(|f| f.id.as_ref() == Some(&entry.id)) {
            entry.status = EntryStatus::Fixed;
        }
    }
    for reported in findings {
        let existing = reported
            .id
            .as_ref()
            .and_then(|id| ledger.iter_mut().find(|e| &e.id == id));
        let kept_by_keeper = |entry: &LedgerEntry| keeper && entry.status == EntryStatus::Noted;
        match existing {
            Some(entry) if entry.status.is_settled() => {}
            Some(entry) if kept_by_keeper(entry) && !reported.finding.is_evidenced_blocking() => {}
            Some(entry) if !kept_by_keeper(entry) => {
                entry.finding = reported.finding.clone();
                (entry.cycle, entry.round) = (cycle, round);
                if entry.finding.is_evidenced_blocking() {
                    entry.status = EntryStatus::Open;
                }
            }
            _ => {
                let id = format!("F{}", ledger.len() + withdrawn + 1);
                ledger.push(LedgerEntry {
                    id,
                    finding: reported.finding.clone(),
                    focus: focus.into(),
                    cycle,
                    round,
                    status: status(&reported.finding),
                    reason: None,
                });
            }
        }
    }
}

/// When a cycle ends, an open entry that none of its verifiers could re-check awaits triage.
fn untriage_orphans(verification: &Verification, ledger: &mut [LedgerEntry]) {
    let focuses: Vec<&str> = verification
        .rounds
        .iter()
        .flat_map(|r| &r.verifiers)
        .map(|run| run.focus.as_str())
        .collect();
    for entry in ledger
        .iter_mut()
        .filter(|e| e.status == EntryStatus::Open && !focuses.contains(&e.focus.as_str()))
    {
        entry.status = EntryStatus::Untriaged;
    }
}

fn entry_line(entry: &LedgerEntry) -> String {
    format!(
        "{} · {} · {}",
        entry.id, entry.finding.location, entry.finding.summary
    )
}

/// An entry with its trigger and evidence, as the implementer must read it.
fn entry_text(entry: &LedgerEntry) -> String {
    format!(
        "{}\n  Trigger: {}\n  Evidence: {}",
        entry_line(entry),
        entry.finding.trigger,
        entry.finding.evidence
    )
}

/// The most noted entries a cycle's outcome message lists one line each.
const NOTED_LINES: usize = 10;

/// The open and untriaged entries, the noted entries `cycle` recorded, and the ids already
/// decided or noted earlier, each as a paragraph.
fn ledger_summary(ledger: &[LedgerEntry], cycle: u32) -> Vec<String> {
    let lines = |status: EntryStatus| {
        ledger
            .iter()
            .filter(|e| e.status == status)
            .map(|e| format!("- {}", entry_line(e)))
            .collect::<Vec<_>>()
    };
    let noted: Vec<&LedgerEntry> = ledger
        .iter()
        .filter(|e| e.status == EntryStatus::Noted && e.cycle == cycle)
        .collect();
    let decided: Vec<&str> = ledger
        .iter()
        .filter(|e| match e.status {
            EntryStatus::FixNow | EntryStatus::FollowUp | EntryStatus::WontFix => true,
            EntryStatus::Noted => e.cycle != cycle,
            _ => false,
        })
        .map(|e| e.id.as_str())
        .collect();
    let mut paragraphs = vec![];
    for (title, lines) in [
        ("Open findings", lines(EntryStatus::Open)),
        ("Untriaged findings", lines(EntryStatus::Untriaged)),
    ] {
        if !lines.is_empty() {
            paragraphs.push(format!("{title}:\n{}", lines.join("\n")));
        }
    }
    if !noted.is_empty() {
        let mut lines: Vec<String> = (noted.iter().take(NOTED_LINES))
            .map(|e| format!("- {}", entry_line(e)))
            .collect();
        if noted.len() > NOTED_LINES {
            lines.push(format!(
                "and {} more in workspace_context",
                noted.len() - NOTED_LINES
            ));
        }
        paragraphs.push(format!(
            "Noted findings ({}), not blocking:\n{}",
            noted.len(),
            lines.join("\n")
        ));
    }
    if !decided.is_empty() {
        paragraphs.push(format!("Already decided or noted: {}", decided.join(", ")));
    }
    paragraphs
}

fn paragraphs(parts: Vec<String>) -> String {
    parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// How a ticket's running cycle stands.
enum Standing {
    /// No running cycle, or one that cannot make progress for now: its ticket is closed, or
    /// its project is paused or archived.
    Idle,
    Started,
    /// Queued for a verification slot by a host from before builds were gated instead; it
    /// starts at the next pass.
    Queued,
    /// It needs a verifier that was archived, so it can never end by itself; why.
    Stalled(String),
}

/// Who starts a cycle: the coordinator, asking for small work or not, or the host for the PR
/// keeper with what a withdrawal restores.
enum Starter<'a> {
    Coordinator { small: bool },
    Keeper(&'a KeeperReview),
}

/// A coordinator's decision on one ledger entry.
#[derive(Deserialize)]
pub(crate) struct Triage {
    id: String,
    decision: EntryStatus,
    reason: String,
}

impl Host {
    pub(crate) fn checkout_head(&self, ticket: &Ticket) -> Result<String> {
        match self
            .completed_move
            .as_ref()
            .filter(|done| done.for_ticket(ticket))
        {
            Some(done) => done.head.clone().map_err(anyhow::Error::msg),
            None => head(ticket),
        }
    }
    fn checkout_clean(&self, ticket: &Ticket) -> Result<bool> {
        match self
            .completed_move
            .as_ref()
            .filter(|done| done.for_ticket(ticket))
        {
            Some(done) => done.clean.clone().map_err(anyhow::Error::msg),
            None => is_clean(ticket),
        }
    }
    /// Starts a cycle at the review level named `level`: pins HEAD and sends every verifier of
    /// that level one message naming it, at once; the build gate, not the cycle, bounds how many
    /// of their builds run. A re-check starts only on a ticket whose latest cycle
    /// passed, no level may leave out a configured verifier that has an open finding, and only
    /// full reviews count against the cycle cap. Each verifier of the level resolves its row in
    /// Who runs what, for small work when `small`; a new verifier is pinned to what it resolves
    /// to. An existing one is reused only at the same profile; otherwise it is archived and a
    /// fresh one starts, so no pinned model ever changes.
    pub fn verify_ticket(&mut self, ticket_id: &str, level: &str, small: bool) -> Result<Ticket> {
        let mut ticket = self.ticket(ticket_id)?;
        attempts::ensure_one_attempt(&ticket, "verifying it")?;
        if let Some(cycle) = ticket.running_cycle() {
            bail!("Verification cycle {} is already running", cycle.cycle);
        }
        // A finished ticket that was never verified, for example a migrated one, has no cycle to
        // accept against yet.
        let finished_unverified = ticket.verification.is_none()
            && matches!(ticket.state, TicketState::Passed | TicketState::Failed);
        ensure!(
            ticket.state == TicketState::ReadyForTesting || finished_unverified,
            "Ticket is {}; verify it once its implementer reports ready_for_testing",
            ticket.state
        );
        let settings = self.settings().verification;
        let named = settings.level(level)?.0;
        let reviews = self.ticket_reviews(&ticket)?;
        if !reviews.allows(&named.name) {
            let space = self.space(&self.ticket_space(&ticket)?)?.space.name;
            let allowed: Vec<&str> = reviews.levels.value.iter().map(String::as_str).collect();
            bail!(
                "{space} does not let its coordinators use the review level {}. Verify at {}.",
                named.name,
                or_list(&allowed)
            );
        }
        if named.kind == LevelKind::Recheck && self.wants_full_reviews(&ticket)? {
            bail!(
                "{level} is a re-check, and this ticket's Review depth Behavior is “Full review for every ticket”. Verify it at a full review level."
            );
        }
        // Review starts on the commit the method chose, so its run is done.
        if let Some(run) = ticket.method_runs.iter_mut().find(|r| r.is_running()) {
            run.end("review started");
        }
        self.start_cycle(ticket, level, Starter::Coordinator { small })
    }
    /// The review settings `ticket`'s reviews run under: the Workspace's, with what its
    /// project's Space overrides.
    pub(crate) fn ticket_reviews(&self, ticket: &Ticket) -> Result<ResolvedReviews> {
        self.space_reviews(&self.ticket_space(ticket)?)
    }
    /// The review settings of the Space `space`'s tickets.
    pub(crate) fn space_reviews(&self, space: &SpaceId) -> Result<ResolvedReviews> {
        let overrides =
            (self.find_space(space)?).map_or_else(Default::default, |r| r.space.reviews);
        Ok(cascade::resolve_reviews(
            &self.settings().verification,
            &overrides,
        ))
    }
    /// Starts the PR keeper's review of the commit it moved onto the ticket's branch, at the
    /// keeper's re-check level, with one round and the models those verifiers' rows resolve to.
    /// `review` is what a withdrawal restores.
    pub(crate) fn keeper_review(
        &mut self,
        ticket_id: &str,
        review: &KeeperReview,
    ) -> Result<Ticket> {
        let ticket = self.ticket(ticket_id)?;
        let level = self.keeper_review_ready(&ticket)?;
        self.start_cycle(ticket, &level, Starter::Keeper(review))
    }
    /// Whether the keeper's review could start on the ticket now, so nothing is spent on a
    /// commit it could not review. Returns the level's name.
    pub(crate) fn keeper_review_ready(&self, ticket: &Ticket) -> Result<String> {
        let settings = self.settings();
        let name = settings.keeper.review_level.clone().unwrap_or_default();
        let (level, verifiers) = settings.verification.level(&name)?;
        ensure!(
            level.kind == LevelKind::Recheck,
            "{} is not a re-check",
            level.name
        );
        level_may_start(ticket, &settings.verification, level)?;
        ensure!(
            !ticket.ledger.iter().any(|e| e.status == EntryStatus::Open),
            "the ticket has an open finding"
        );
        self.verifier_picks(ticket, level, &verifiers, false)?;
        Ok(name)
    }
    /// What each verifier's row resolves to now, for small work when `small`. One that cannot
    /// start on this machine starts none of them. A verifier with an open finding never skips,
    /// so a fix is checked by the verifier that asked for it, and some verifier must run.
    fn verifier_picks(
        &self,
        ticket: &Ticket,
        level: &ReviewLevel,
        verifiers: &[&VerifierConfig],
        small: bool,
    ) -> Result<Vec<Pick>> {
        let space = self.ticket_space(ticket)?;
        let picks: Vec<Pick> = (verifiers.iter())
            .map(|verifier| {
                let job = Job::Verifier {
                    focus: verifier.focus.clone(),
                };
                let open = (ticket.ledger.iter())
                    .any(|e| e.status == EntryStatus::Open && e.focus == verifier.focus);
                self.resolve_job(Some(&space), &job, small, !open)
            })
            .collect::<Result<_>>()?;
        if picks.iter().all(|pick| pick.skip.is_some()) {
            let reasons: Vec<String> = (verifiers.iter().zip(&picks))
                .map(|(verifier, pick)| format!("{}: {}", verifier.focus, pick.reason))
                .collect();
            bail!(
                "Every verifier of {} would be skipped ({}), so the review cannot start. Wait for a reset, or change their rows in Models → Who runs what.",
                level.name,
                reasons.join("; ")
            );
        }
        for (verifier, pick) in verifiers.iter().zip(&picks) {
            if let (None, Some(instruction)) = (&pick.skip, &verifier.instruction) {
                (self.check_named_skills(instruction, pick.profile.provider))
                    .with_context(|| format!("The {} verifier cannot start", verifier.focus))?;
            }
        }
        Ok(picks)
    }
    /// Starts a cycle at the level named `level` on a ticket with no running cycle; see
    /// `verify_ticket` and `keeper_review`.
    fn start_cycle(&mut self, mut ticket: Ticket, level: &str, by: Starter) -> Result<Ticket> {
        self.prepare_ticket_worktree(&ticket.id)?;
        ensure!(self.checkout_clean(&ticket)?, "{UNCOMMITTED}");
        let settings = (self.ticket_reviews(&ticket)?).capped(&self.settings().verification);
        let (level, level_verifiers) = settings.level(level)?;
        level_may_start(&ticket, &settings, level)?;
        let cycle = ticket.next_cycle();
        let coordinator = self.session(&ticket.coordinator_id)?;
        let (small, review) = match by {
            Starter::Coordinator { small } => (small, None),
            Starter::Keeper(review) => (
                false,
                Some(KeeperReview {
                    cycle,
                    ..review.clone()
                }),
            ),
        };
        let chosen = self.verifier_picks(&ticket, level, &level_verifiers, small)?;
        let keeper = review.is_some();
        let commit = self.checkout_head(&ticket)?;
        let mut replaced = vec![];
        let started = self.atomically(|host| {
            let (mut verifiers, mut skipped) = (vec![], vec![]);
            for (config, pick) in level_verifiers.into_iter().zip(chosen) {
                if let Some(reason) = pick.skip {
                    skipped.push(SkippedVerifier {
                        role: config.role,
                        focus: config.focus.clone(),
                        reason,
                    });
                    continue;
                }
                let existing =
                    host.existing_assignment(&ticket.id, config.role, Some(&config.focus))?;
                // A verifier keeps its model: one pinned to another profile is retired, and a
                // fresh session takes what its row resolves to, as in a first cycle.
                let reused = match existing {
                    Some(agent)
                        if host.session_runtime(&agent.id)?.profile.as_ref()
                            == Some(&pick.profile) =>
                    {
                        Some(agent)
                    }
                    Some(retired) => {
                        let archived =
                            host.archive_in_change(&retired.id, Some("verifier_replaced"))?;
                        replaced.extend(archived);
                        None
                    }
                    None => None,
                };
                let agent = match reused {
                    Some(agent) => agent,
                    None => {
                        let (agent, _) = host.ticket_agent(
                            &ticket,
                            config.role,
                            pick.profile.provider,
                            Some(&config.focus),
                        )?;
                        agent
                    }
                };
                // A reused verifier keeps its model and takes this cycle's reason, and waits
                // when its provider is spent.
                host.pin_pick(&agent, &pick)?;
                verifiers.push(VerifierRun {
                    session_id: agent.id.clone(),
                    role: config.role,
                    focus: config.focus.clone(),
                    message_id: format!("verify:{}:{cycle}:1:{}", ticket.id, agent.id),
                    result: VerifierResult::Pending,
                    report_id: None,
                    reason: None,
                    blocked_on: None,
                });
            }
            ticket.previous_cycles.extend(ticket.verification.take());
            // A waiver covered the cycle it was given on; the new one is judged anew.
            ticket.waiver = None;
            ticket.waived_commits.clear();
            // A merge was decided on the cycle before.
            host.withdraw_merge(&mut ticket, "a new verification cycle started")?;
            match review.clone() {
                Some(review) => ticket.keeper.get_or_insert_default().reviews.push(review),
                // The review now judges the work done in answer to the waiting comments.
                None => ticket.end_waiting_comments(),
            }
            ticket.verification = Some(Verification {
                cycle,
                level: Some(CycleLevel {
                    name: level.name.clone(),
                    kind: level.kind,
                }),
                max_rounds: if keeper { 1 } else { settings.max_rounds },
                outcome: VerificationOutcome::Running,
                rounds: vec![VerificationRound {
                    round: 1,
                    commit,
                    verifiers,
                }],
                queued_at: None,
                small,
                keeper,
                skipped,
            });
            host.start_round(&mut ticket)?;
            Self::event(
                &host.db,
                &coordinator.project_id,
                Some(&ticket.coordinator_id),
                "verification_started",
                &format!("{}; cycle {cycle}", ticket.id),
            )?;
            Ok(ticket)
        })?;
        // Only now: a call that failed to start or queue the cycle leaves a replaced verifier as
        // it was.
        self.stop_archived(&replaced);
        Ok(started)
    }
    /// How a ticket's cycle stands. Only a cycle that can make progress counts as started or
    /// queued: its ticket is open, its project live with its coordinator not archived, and none
    /// of the verifiers it still needs, pending or due to re-check a fix, archived.
    fn standing(&self, ticket: &Ticket, live: &[String]) -> Result<Standing> {
        let Some(cycle) = ticket.running_cycle().filter(|_| ticket.is_open()) else {
            return Ok(Standing::Idle);
        };
        let coordinator = self.session(&ticket.coordinator_id)?;
        if coordinator.archived || !live.contains(&coordinator.project_id) {
            return Ok(Standing::Idle);
        }
        for run in cycle.latest_results() {
            if run.result != VerifierResult::Passed && self.session(&run.session_id)?.archived {
                return Ok(Standing::Stalled(format!(
                    "{} was archived",
                    verifier_label(run)
                )));
            }
        }
        Ok(match cycle.queued_at {
            Some(_) => Standing::Queued,
            None => Standing::Started,
        })
    }
    /// Ends stalled cycles, then starts every cycle a host from before builds were gated left
    /// queued for a verification slot, oldest first. The scheduler calls it on every pass. A
    /// starting cycle is pinned to the worktree's HEAD then. One that cannot start, such as one
    /// whose worktree has uncommitted files, ends blocked and tells the coordinator instead of
    /// stopping the pass. Returns whether any cycle changed.
    pub fn start_queued_cycles(&mut self) -> Result<bool> {
        let live = self.live_projects()?;
        let (mut stalled, mut queued) = (vec![], vec![]);
        for ticket in self.running_verifications()? {
            match self.standing(&ticket, &live)? {
                Standing::Idle | Standing::Started => {}
                Standing::Queued => queued.push(ticket),
                Standing::Stalled(why) => stalled.push((ticket, why)),
            }
        }
        queued.sort_by_key(Ticket::queued_since);
        let changed = !stalled.is_empty() || !queued.is_empty();
        for (ticket, why) in stalled {
            self.end_unstartable(&ticket.id, &why)?;
        }
        for mut ticket in queued {
            let mut replaced = vec![];
            let started = self.atomically(|host| {
                ensure!(is_clean(&ticket)?, UNCOMMITTED);
                let commit = head(&ticket)?;
                // Its verifiers resolve their rows now, when they start, not when it queued.
                replaced = host.resolve_queued_verifiers(&mut ticket)?;
                let verification = ticket.verification.as_mut().context("No verification")?;
                verification.queued_at = None;
                verification.rounds[0].commit = commit;
                let cycle = verification.cycle;
                host.start_round(&mut ticket)?;
                let project = host.session(&ticket.coordinator_id)?.project_id;
                Self::event(
                    &host.db,
                    &project,
                    Some(&ticket.coordinator_id),
                    "verification_started",
                    &format!("{}; cycle {cycle}", ticket.id),
                )
            });
            match started {
                Ok(()) => self.stop_archived(&replaced),
                Err(error) => self.end_unstartable(&ticket.id, &format!("{error:#}"))?,
            }
        }
        Ok(changed)
    }
    /// Pins each verifier of a queued cycle's first round to what its row resolves to now. One
    /// whose row now resolves to another provider is retired and a fresh one takes its place,
    /// so no pinned conversation changes provider. Returns the retired sessions.
    fn resolve_queued_verifiers(&mut self, ticket: &mut Ticket) -> Result<Vec<Session>> {
        let verification = ticket.verification.as_ref().context("No verification")?;
        let (cycle, small) = (verification.cycle, verification.small);
        let mut runs = verification.rounds[0].verifiers.clone();
        let space = self.ticket_space(ticket)?;
        let mut replaced = vec![];
        for run in &mut runs {
            let job = Job::Verifier {
                focus: run.focus.clone(),
            };
            // Skips were decided when the cycle was created; a verifier left in it waits.
            let pick = self.resolve_job(Some(&space), &job, small, false)?;
            let mut agent = self.session(&run.session_id)?;
            if agent.provider != pick.profile.provider {
                replaced.extend(self.archive_in_change(&agent.id, Some("verifier_replaced"))?);
                (agent, _) =
                    self.ticket_agent(ticket, run.role, pick.profile.provider, Some(&run.focus))?;
                run.session_id = agent.id.clone();
                run.message_id = format!("verify:{}:{cycle}:1:{}", ticket.id, agent.id);
            }
            self.pin_pick(&agent, &pick)?;
        }
        if let Some(verification) = ticket.verification.as_mut() {
            verification.rounds[0].verifiers = runs;
        }
        Ok(replaced)
    }
    /// Ends a cycle that cannot start or go on as blocked, and tells its coordinator why.
    fn end_unstartable(&mut self, ticket_id: &str, why: &str) -> Result<()> {
        let mut ticket = self.ticket(ticket_id)?;
        if ticket.verification.as_ref().is_some_and(|v| v.keeper) {
            eprintln!("Workspace PR keeper: {ticket_id}: the review cannot go on: {why}");
            return self.withdraw_keeper_review(ticket);
        }
        self.atomically(|host| {
            let verification = ticket.verification.as_mut().context("No verification")?;
            verification.outcome = VerificationOutcome::Blocked;
            untriage_orphans(verification, &mut ticket.ledger);
            let id = format!("verification:{}:{}:unstartable", ticket.id, verification.cycle);
            let body = format!(
                "Wiffletree verification cycle {} of ticket \"{}\" ({}) cannot go on: {why}. The cycle is blocked; fix the cause and call verify_ticket again, close the ticket or ask the human.",
                verification.cycle, ticket.title, ticket.id
            );
            ticket.state = TicketState::Blocked;
            ticket.end_unreviewed();
            host.save_ticket(&ticket)?;
            host.send(&id, None, &ticket.coordinator_id, &body)?;
            host.retire(&cycle_verifiers(&ticket))
        })
    }
    /// Records the coordinator's decision on each named entry, all or none, and wakes nobody. An
    /// untriaged or noted entry takes any decision; an open one, already routed for a fix, only
    /// follow-up or won't-fix, which overrules it. A decision never changes.
    pub(crate) fn triage_findings(
        &mut self,
        ticket_id: &str,
        decisions: &[Triage],
    ) -> Result<Ticket> {
        let mut ticket = self.ticket(ticket_id)?;
        let mut named = BTreeSet::new();
        for triage in decisions {
            let id = &triage.id;
            ensure!(named.insert(id), "{id} is named twice");
            let entry = ticket
                .ledger
                .iter_mut()
                .find(|e| &e.id == id)
                .with_context(|| format!("Ticket \"{}\" has no finding {id}", ticket.title))?;
            ensure!(
                matches!(
                    triage.decision,
                    EntryStatus::FixNow | EntryStatus::FollowUp | EntryStatus::WontFix
                ),
                "Decide {id} with fix_now, follow_up or wont_fix"
            );
            match entry.status {
                EntryStatus::Untriaged | EntryStatus::Noted => {}
                EntryStatus::Open => ensure!(
                    triage.decision != EntryStatus::FixNow,
                    "{id} is open and already routed to the implementer; overrule it only with follow_up or wont_fix"
                ),
                status => bail!("{id} is already {}", status.label()),
            }
            entry.status = triage.decision;
            entry.reason = Some(one_line_reason(&triage.reason)?.to_owned());
        }
        let coordinator = self.session(&ticket.coordinator_id)?;
        self.atomically(|host| {
            host.save_ticket(&ticket)?;
            let decided = decisions
                .iter()
                .map(|t| format!("{} {}", t.id, t.decision.label()))
                .collect::<Vec<_>>()
                .join(", ");
            Self::event(
                &host.db,
                &coordinator.project_id,
                Some(&coordinator.id),
                "findings_triaged",
                &format!("{}; {decided}", ticket.id),
            )?;
            Ok(ticket)
        })
    }
    /// Sends the current round's messages and marks the ticket `verifying`. Each message carries
    /// the ticket's review memory: the diff under review, the entries already decided and the
    /// verifier's own open entries. From round 2 on, it limits the check to those entries and
    /// the new diff.
    fn start_round(&mut self, ticket: &mut Ticket) -> Result<()> {
        ticket.state = TicketState::Verifying;
        self.save_ticket(ticket)?;
        let settings = self.settings().verification;
        let verification = ticket.verification.as_ref().context("No verification")?;
        let round = verification.current_round().context("No round")?;
        let mut memory = vec![self.diff_lines(ticket, &round.commit)];
        if let [.., previous, _] = verification.rounds.as_slice() {
            let stat =
                worktrees::shortstat(Path::new(&ticket.worktree), &previous.commit, &round.commit)
                    .unwrap_or_else(|e| format!("unavailable: {e:#}"));
            memory.push(format!(
                "New since round {}: {}..{}, {stat}",
                previous.round, previous.commit, round.commit
            ));
        }
        let decided: Vec<String> = ticket
            .ledger
            .iter()
            .filter(|e| e.status.is_settled())
            .map(|e| format!("- {} ({})", entry_line(e), e.status.label()))
            .collect();
        if !decided.is_empty() {
            memory.push(format!(
                "Already decided; do not re-raise unless the cited code changed:\n{}",
                decided.join("\n")
            ));
        }
        let noted: Vec<String> = ticket
            .ledger
            .iter()
            .filter(|e| e.status == EntryStatus::Noted)
            .map(|e| format!("- {}", entry_line(e)))
            .collect();
        if !noted.is_empty() {
            memory.push(format!(
                "Already noted; do not raise again. Report one by its id only if you now have an evidenced blocking finding about it:\n{}",
                noted.join("\n")
            ));
        }
        let memory = memory.join("\n");
        // The cycle's first tester owns its one run of the full suite; any other tester is told so.
        let suite_owner = verification.rounds[0]
            .verifiers
            .iter()
            .find(|v| v.role == Role::Tester);
        for run in &round.verifiers {
            let suite = match suite_owner {
                Some(owner) if run.role == Role::Tester && owner.session_id != run.session_id => {
                    format!(
                        "Suite owner: {}. It runs this cycle's full build, lint and test suite; you do not. Check as a reviewer does, running one narrowly targeted check at a time.\n",
                        verifier_label(owner)
                    )
                }
                _ => String::new(),
            };
            let instruction = settings
                .verifiers
                .iter()
                .find(|v| v.focus == run.focus)
                .and_then(|v| v.instruction.as_deref())
                .map_or(String::new(), |i| format!("Instruction: {i}\n"));
            let again = if round.round > 1 {
                "Check only whether your open blocking findings are fixed and whether the new diff introduces a blocking defect; do not raise new findings on code you already reviewed.\n\n"
            } else {
                ""
            };
            let open: Vec<String> = ticket
                .ledger
                .iter()
                .filter(|e| e.status == EntryStatus::Open && e.focus == run.focus)
                .map(|e| format!("- {}", entry_line(e)))
                .collect();
            let open = if open.is_empty() {
                String::new()
            } else {
                format!(
                    "\nYour open findings; report one again by its id only if it is still present:\n{}",
                    open.join("\n")
                )
            };
            self.send(
                &run.message_id,
                Some(&ticket.coordinator_id),
                &run.session_id,
                &format!(
                    "{again}Verify ticket \"{}\" at commit {}: round {} of at most {}.\n\nTicket brief:\n{}\n\nFocus: {}\n{instruction}{suite}Worktree: {}\nBranch: {}\n\n{memory}{open}\n\nYou are read-only: do not edit, stage, commit or switch branches in the worktree. Check commit {}, then report passed, failed or blocked, with every finding in findings.",
                    ticket.title,
                    round.commit,
                    round.round,
                    verification.max_rounds,
                    ticket.brief,
                    run.focus,
                    ticket.worktree,
                    ticket.branch,
                    round.commit
                ),
            )?;
        }
        Ok(())
    }
    /// The base commit and the diff from it to `commit`, or why they are unavailable.
    pub(crate) fn diff_lines(&self, ticket: &Ticket, commit: &str) -> String {
        let worktree = Path::new(&ticket.worktree);
        let lines = || -> Result<String> {
            // A child rebased off its merged parent is measured from where it left its landing
            // branch, no longer from the parent.
            let ticket_base = self.ticket_base(ticket)?;
            let built_on = ticket_base.built_on(worktree, commit);
            let base = match built_on == ticket_base.measured() {
                true => ticket_base.measured(),
                false => ticket_base.lands_on(),
            };
            let merge_base = worktrees::merge_base(worktree, &built_on, commit)?;
            let stat = worktrees::shortstat(worktree, &merge_base, commit)?;
            Ok(format!(
                "Base: {merge_base} ({base})\nDiff: {merge_base}..{commit}, {stat}"
            ))
        };
        lines().unwrap_or_else(|e| format!("Base unavailable: {e:#}"))
    }
    /// Stores a report to the reporter's parent and applies it to the ticket. During a running
    /// verification cycle only the cycle moves the ticket, and verdicts and the implementer's
    /// readiness ride along with the coordinator's next turn instead of waking it. A verifier's
    /// own blocked report needs `blocked_on`; every other report ignores it.
    pub(crate) fn report(
        &mut self,
        session: &Session,
        kind: &str,
        body: &str,
        message_id: &str,
        findings: &[ReportedFinding],
        blocked_on: BlockedOn,
    ) -> Result<Value> {
        let kind = ReportKind::named(kind).context("Unknown report kind")?;
        // Wiffletree judges what a PR keeper agent leaves behind, never what it reports.
        let kind = match session.role {
            Role::Keeper => ReportKind::Progress,
            _ => kind,
        };
        let content = report_body(kind, &session.name, body);
        let kind = kind.name();
        check_findings(findings)?;
        let verifier = matches!(session.role, Role::Tester | Role::Reviewer);
        let blocked_on = match (verifier && kind == "blocked", blocked_on) {
            (false, _) => BlockedOn::Said(None),
            (true, BlockedOn::Said(None)) => bail!(
                "A verifier's blocked report needs blocked_on: one line of at most {BLOCKED_ON_CHARS} characters, in your own words, saying what you need before you can sign off, such as the evidence you are waiting for. Nothing was reported."
            ),
            (true, BlockedOn::Said(Some(line))) => {
                BlockedOn::Said(Some(one_line(line, BLOCKED_ON_CHARS, "blocked_on")?))
            }
            (true, held) => held,
        };
        ensure!(
            kind != "passed" || matches!(session.role, Role::Tester | Role::Reviewer),
            "Only verification agents report passed"
        );
        // A child project's coordinator reports to its parent project's coordinator.
        let parent = match &session.parent_id {
            Some(parent) => Some(parent.clone()),
            None => self.parent_coordinator(session)?,
        }
        .context("You have no parent to report to; answer the human in this chat instead")?;
        let report_id = format!("report:{}:{message_id}", session.id);
        let existing = self.message(&report_id).ok();
        if let Some(existing) = &existing {
            ensure!(
                existing.body == content,
                "Report ID reused with different content"
            );
        }
        let ticket = self
            .session_runtime(&session.id)?
            .ticket_id
            .map(|id| self.ticket(&id))
            .transpose()?;
        let routing = match &ticket {
            Some(ticket) if kind != "progress" => {
                let answered = self.answered_round(ticket, &session.id)?;
                routing(ticket, session, kind, answered.as_deref())
            }
            _ => Routing::Plain,
        };
        // A retry is idempotent, except that it counts a verdict its first send could not, such
        // as one sent before the verifier took its round input.
        if let Some(existing) = &existing {
            let uncounted = matches!(routing, Routing::Verdict)
                && ticket.as_ref().is_some_and(|t| !counted(t, &report_id));
            if !uncounted {
                return Ok(serde_json::to_value(existing)?);
            }
        }
        if let (Routing::Verdict, Some(ticket)) = (&routing, &ticket) {
            let focus = ticket
                .verification
                .as_ref()
                .and_then(Verification::current_round)
                .and_then(|r| r.verifiers.iter().find(|v| v.session_id == session.id))
                .map(|run| run.focus.as_str())
                .context("Not a verifier of this round")?;
            check_ids(ticket, focus, findings)?;
        }
        if let (Routing::Ready, Some(ticket)) = (&routing, &ticket) {
            ensure!(
                ticket.state == TicketState::Failed,
                "Verification round is still running; wait for its result before reporting ready again"
            );
            ensure!(
                is_clean(ticket)?,
                "The worktree has uncommitted or untracked files; commit or discard them, then report ready_for_testing again"
            );
        }
        self.atomically(|host| {
            let message = match (existing, &routing) {
                (Some(existing), _) => existing,
                (None, Routing::Verdict | Routing::Late | Routing::Ready) => {
                    host.send_quietly(&report_id, Some(&session.id), &parent, &content)?
                }
                (None, _) => host.send(&report_id, Some(&session.id), &parent, &content)?,
            };
            // Progress is delivered in batches (see the scheduler) and never moves the ticket
            // or the reporter's status.
            if kind == "progress" {
                Self::event(
                    &host.db,
                    &session.project_id,
                    Some(&session.id),
                    "agent_progress",
                    body,
                )?;
                return Ok(serde_json::to_value(message)?);
            }
            if let Some(mut ticket) = ticket {
                match routing {
                    Routing::Plain if ticket.is_open() => {
                        let prior = host.shown_ticket(ticket.clone()).state;
                        let reported = TicketState::named(kind).context("Unknown report kind")?;
                        ticket.state = reported;
                        attempts::record_attempt_report(&mut ticket, &session.id, reported);
                        host.save_ticket(&ticket)?;
                        if host.in_turn.contains(&session.id) {
                            host.mid_turn_reports.insert(
                                ticket.id,
                                MidTurnReport {
                                    reporter: session.id.clone(),
                                    prior,
                                    reported,
                                },
                            );
                        }
                    }
                    Routing::Plain | Routing::Unrouted | Routing::Late => {}
                    Routing::Verdict => host.record_verdict(
                        ticket,
                        &session.id,
                        kind,
                        &report_id,
                        findings,
                        blocked_on,
                    )?,
                    Routing::Ready => host.next_round(ticket)?,
                    Routing::Ends if ticket.verification.as_ref().is_some_and(|v| v.keeper) => {
                        host.withdraw_keeper_review(ticket)?
                    }
                    Routing::Ends => {
                        if let Some(verification) = &mut ticket.verification {
                            verification.outcome = VerificationOutcome::Blocked;
                            untriage_orphans(verification, &mut ticket.ledger);
                        }
                        ticket.state = TicketState::Blocked;
                        ticket.end_unreviewed();
                        host.save_ticket(&ticket)?;
                        host.retire(&cycle_verifiers(&ticket))?;
                    }
                }
            }
            // A report from a turn being stopped leaves the session stopped until it is resumed.
            if !matches!(
                host.session(&session.id)?.status,
                Status::Paused | Status::Disconnected
            ) {
                host.set_status(
                    &session.id,
                    match kind {
                        "blocked" | "failed" => Status::Blocked,
                        _ => Status::Done,
                    },
                )?;
            }
            Ok(serde_json::to_value(message)?)
        })
    }
    /// The verifier's latest `verify:` message on this ticket that a turn has taken.
    fn answered_round(&self, ticket: &Ticket, session: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT id FROM messages WHERE recipient=?1 AND substr(id,1,length(?2))=?2 AND receipt IN ('delivered','acknowledged','completed','held') ORDER BY sequence DESC LIMIT 1",
                params![session, format!("verify:{}:", ticket.id)],
                |r| r.get(0),
            )
            .optional()?)
    }
    /// Records a verifier's result on its round: failed when it changed the worktree or reported
    /// an evidenced blocking finding, else passed, unless it could not verify and found no such
    /// finding. While the cycle runs, a report from an unchanged worktree updates the ledger. A
    /// pass is final, since a later round re-runs only failed verifiers, so a verifier that passed
    /// is archived at once. Ends the round once nobody is pending, unless the cycle already ended.
    fn record_verdict(
        &mut self,
        mut ticket: Ticket,
        session: &str,
        kind: &str,
        report_id: &str,
        findings: &[ReportedFinding],
        blocked_on: BlockedOn,
    ) -> Result<()> {
        let commit = ticket
            .verification
            .as_ref()
            .and_then(Verification::current_round)
            .context("No round")?
            .commit
            .clone();
        let unchanged = || -> Result<bool> { Ok(head(&ticket)? == commit && is_clean(&ticket)?) };
        // A verifier may report that it cannot verify because git can no longer read the worktree.
        let untouched = match unchanged() {
            Err(_) if kind == "blocked" => false,
            result => result?,
        };
        let verification = ticket.verification.as_mut().context("No verification")?;
        let round = verification.rounds.last_mut().context("No round")?;
        let run = round
            .verifiers
            .iter_mut()
            .find(|v| v.session_id == session)
            .context("Not a verifier of this round")?;
        run.report_id = Some(report_id.into());
        let failing = findings.iter().any(|f| is_failing(&ticket.ledger, f));
        run.result = match kind {
            "blocked" if !(untouched && failing) => VerifierResult::Blocked,
            _ if !untouched || failing => VerifierResult::Failed,
            _ => VerifierResult::Passed,
        };
        let passed = run.result == VerifierResult::Passed;
        let blocked = run.result == VerifierResult::Blocked;
        run.blocked_on = match blocked_on {
            BlockedOn::Said(said) => said.filter(|_| blocked).map(Into::into),
            BlockedOn::Held(_) => None,
        };
        run.reason = match (kind, run.result) {
            (_, VerifierResult::Blocked) => None,
            _ if !untouched => Some(WORKTREE_CHANGED),
            ("blocked", VerifierResult::Failed) => {
                Some("reported blocked with an evidenced blocking finding")
            }
            ("failed", VerifierResult::Passed) => {
                Some("reported failed without an evidenced blocking finding")
            }
            ("passed", VerifierResult::Failed) => {
                Some("reported passed with an evidenced blocking finding")
            }
            _ => None,
        }
        .map(Into::into);
        if let (true, BlockedOn::Held(why)) = (blocked, blocked_on) {
            run.reason = Some(format!("its turn was held: {}", first_line(why, 160)));
        }
        let focus = run.focus.clone();
        let ended = round
            .verifiers
            .iter()
            .all(|v| v.result != VerifierResult::Pending);
        let source = (verification.cycle, round.round);
        let running = verification.outcome == VerificationOutcome::Running;
        let keeper = verification.keeper;
        // Only a report from an unchanged worktree moves the ledger, and not once the coordinator
        // has the cycle's outcome.
        if running && untouched {
            let completed = kind != "blocked";
            record_findings(&mut ticket, &focus, source, keeper, completed, findings);
        }
        self.save_ticket(&ticket)?;
        if passed {
            self.retire(&[session.to_owned()])?;
        }
        if ended && running {
            self.end_round(ticket)?;
        }
        Ok(())
    }
    /// Decides what a finished round means: everyone passed, a blocked verifier or the cap ends
    /// the cycle and wakes the coordinator once; otherwise the failures go to the implementer.
    fn end_round(&mut self, mut ticket: Ticket) -> Result<()> {
        let verification = ticket.verification.as_ref().context("No verification")?;
        let round = verification.current_round().context("No round")?;
        let cycle = verification.cycle;
        let failed: Vec<&VerifierRun> = round
            .verifiers
            .iter()
            .filter(|v| v.result == VerifierResult::Failed)
            .collect();
        let blocked = round
            .verifiers
            .iter()
            .any(|v| v.result == VerifierResult::Blocked);
        if verification.keeper && (blocked || !failed.is_empty()) {
            return self.withdraw_keeper_review(ticket);
        }
        let below_cap = round.round < verification.max_rounds;
        let implementer = self.ready_implementer(&ticket)?;
        if !blocked
            && !failed.is_empty()
            && below_cap
            && let Some(implementer) = implementer
        {
            let open = ticket
                .ledger
                .iter()
                .filter(|e| {
                    e.status == EntryStatus::Open && (e.cycle, e.round) == (cycle, round.round)
                })
                .map(entry_text);
            let changed = failed
                .iter()
                .filter(|run| run.reason.as_deref() == Some(WORKTREE_CHANGED))
                .map(|run| format!("{}: {WORKTREE_CHANGED}", verifier_label(run)));
            let body = format!(
                "Verification round {} of ticket \"{}\" failed at commit {} ({} of {} rounds used).\n\n{}\n\nFix each finding with the smallest change, commit it, then report ready_for_testing; only the failed verifiers check again. If a finding is wrong or out of scope, tell the coordinator in one sentence with evidence instead of implementing it. Do not message the verifiers.",
                round.round,
                ticket.title,
                round.commit,
                round.round,
                verification.max_rounds,
                open.chain(changed).collect::<Vec<_>>().join("\n\n")
            );
            let id = format!("verification:{}:{cycle}:{}", ticket.id, round.round);
            ticket.state = TicketState::Failed;
            self.save_ticket(&ticket)?;
            self.send(&id, None, &implementer, &body)?;
            return Ok(());
        }
        let max_cycles = self.ticket_reviews(&ticket)?.max_cycles.value;
        let level = match &verification.level {
            Some(level) if level.kind == LevelKind::Recheck => format!("a {} re-check", level.name),
            level => format!(
                "full review {} of {max_cycles}{}",
                full_reviews(&ticket),
                level
                    .as_ref()
                    .map_or(String::new(), |level| format!(" ({})", level.name))
            ),
        };
        let rounds = format!(
            "cycle {cycle}, {level}, {} of {} rounds",
            round.round, verification.max_rounds
        );
        // The cycle ends here, so its message already lists orphaned entries as untriaged.
        untriage_orphans(verification, &mut ticket.ledger);
        let ledger = ledger_summary(&ticket.ledger, cycle);
        let skipped = (verification.skipped.iter())
            .map(|s| {
                format!(
                    "\n- {}: skipped, {}",
                    s.role.agent_label(Some(&s.focus)),
                    s.reason
                )
            })
            .collect::<String>();
        let (outcome, summary) = if blocked || !failed.is_empty() {
            let why = if blocked {
                "a verifier held back".to_owned()
            } else if below_cap {
                "the ticket has no implementer to fix it".to_owned()
            } else {
                format!("the round cap of {} was reached", verification.max_rounds)
            };
            let blocked_runs: Vec<&VerifierRun> = round
                .verifiers
                .iter()
                .filter(|v| v.result == VerifierResult::Blocked)
                .collect();
            let mut actions = vec![];
            let review_left = full_reviews(&ticket) < max_cycles as usize;
            if review_left {
                actions.push(
                    "send the implementer fixes and call verify_ticket again with a full-review level, not a re-check",
                );
            }
            if !blocked {
                actions.push(if review_left {
                    "once no finding is untriaged, accept_ticket or publish_ticket with a waived reason naming the open findings"
                } else {
                    "once no finding is untriaged, accept_ticket or publish_ticket with a waived reason naming the open findings and, by short SHA, any commit no review checked"
                });
            }
            actions.push("close the ticket");
            // At the cap more review is no longer an option, so the human is asked only for a
            // decision that is theirs.
            actions.push(if review_left {
                "or ask the human"
            } else {
                "or ask the human, only for a product, security or data-loss decision"
            });
            let mut parts = vec![format!(
                "Wiffletree verification of ticket \"{}\" ({}) is blocked after {rounds}: {why}.{skipped}",
                ticket.title, ticket.id
            )];
            parts.extend(ledger);
            parts.push(self.findings(&blocked_runs)?);
            parts.push(format!("Decide: {}.", actions.join("; ")));
            (VerificationOutcome::Blocked, paragraphs(parts))
        } else {
            let passes = verification
                .latest_results()
                .into_iter()
                .map(|run| {
                    let commit = verification
                        .rounds
                        .iter()
                        .rev()
                        .find(|r| r.verifiers.contains(run))
                        .map_or("", |r| r.commit.as_str());
                    format!("- {}: passed at {commit}", verifier_label(run))
                })
                .collect::<Vec<_>>()
                .join("\n");
            let mut next = if (ticket.ledger.iter()).any(|e| e.status == EntryStatus::Untriaged) {
                "Triage the untriaged findings with triage_findings, then accept the ticket."
                    .to_owned()
            } else {
                "Accept the ticket.".to_owned()
            };
            if (ticket.ledger.iter()).any(|e| e.status == EntryStatus::Noted && e.cycle == cycle) {
                next.push_str(" To fix a noted finding first, mark it fix_now with triage_findings, send it to the implementer and verify again.");
            }
            let mut parts = vec![format!(
                "Wiffletree verification of ticket \"{}\" ({}) passed in {rounds}; verified commit {}.\n{passes}{skipped}",
                ticket.title, ticket.id, round.commit
            )];
            parts.extend(ledger);
            parts.push(next);
            (VerificationOutcome::Passed, paragraphs(parts))
        };
        let id = format!("verification:{}:{cycle}:outcome", ticket.id);
        let coordinator = ticket.coordinator_id.clone();
        ticket.state = match outcome {
            VerificationOutcome::Passed => TicketState::Passed,
            _ => TicketState::Blocked,
        };
        let mut keeper = false;
        if let Some(verification) = &mut ticket.verification {
            verification.outcome = outcome;
            keeper = verification.keeper;
        }
        ticket.end_unreviewed();
        self.save_ticket(&ticket)?;
        // A keeper review that passed wakes the coordinator only to triage or to hear of a
        // skipped verifier, not for noted entries, and is pushed.
        let untriaged = ticket
            .ledger
            .iter()
            .any(|e| e.status == EntryStatus::Untriaged && e.cycle == cycle);
        if !keeper || untriaged || !skipped.is_empty() {
            self.send(&id, None, &coordinator, &summary)?;
        }
        if keeper {
            self.keeper_review_ended(&ticket.id);
        }
        self.retire(&cycle_verifiers(&ticket))
    }
    /// Withdraws the keeper's review that is the ticket's latest cycle, in one store change:
    /// the cycle before is the latest again, the ledger loses exactly the entries this cycle
    /// recorded, and the ticket's state is what it was. Every other entry keeps its decision.
    /// The cycle and its entries stay on the keeper's record of the review, whose number and
    /// ids are never given again. The branch is put back afterwards, once the worktree is free.
    fn withdraw_keeper_review(&mut self, mut ticket: Ticket) -> Result<()> {
        let mut cycle = ticket
            .verification
            .take()
            .filter(|v| v.keeper)
            .context("The latest cycle is not the PR keeper's")?;
        let review = ticket
            .keeper_reviews()
            .last()
            .filter(|r| r.cycle == cycle.cycle && r.withdrawn.is_none())
            .cloned()
            .context("The PR keeper recorded no review of this cycle")?;
        let (entries, ledger) = std::mem::take(&mut ticket.ledger)
            .into_iter()
            .partition(|e| e.cycle == cycle.cycle);
        let verifiers: Vec<String> = cycle
            .latest_results()
            .into_iter()
            .map(|run| run.session_id.clone())
            .collect();
        let detail = format!("{}; cycle {}", ticket.id, cycle.cycle);
        cycle.outcome = VerificationOutcome::Blocked;
        ticket.ledger = ledger;
        ticket.verification = ticket.previous_cycles.pop();
        ticket.state = review.state;
        let keeper = ticket.keeper.get_or_insert_default();
        if let Some(recorded) = keeper.reviews.last_mut() {
            recorded.withdrawn = Some(Withdrawn {
                cycle,
                entries,
                putting_back: true,
            });
        }
        self.atomically(|host| {
            host.save_ticket(&ticket)?;
            let project = host.session(&ticket.coordinator_id)?.project_id;
            Self::event(&host.db, &project, None, "keeper_review_withdrawn", &detail)?;
            host.retire(&verifiers)
        })?;
        self.keeper_review_ended(&ticket.id);
        Ok(())
    }
    /// Archives verifiers the cycle no longer needs, keeping their conversations. Implementers
    /// are never retired here; they live until the ticket is accepted or closed.
    fn retire(&mut self, sessions: &[String]) -> Result<()> {
        for id in sessions {
            let session = self.session(id)?;
            if !session.archived && matches!(session.role, Role::Tester | Role::Reviewer) {
                self.set_archived(id, true)?;
            }
        }
        Ok(())
    }
    /// Starts the next round with only the verifiers whose latest result failed, pinned to the
    /// implementer's new commit.
    fn next_round(&mut self, mut ticket: Ticket) -> Result<()> {
        let commit = head(&ticket)?;
        let verification = ticket.verification.as_mut().context("No verification")?;
        let number = verification.current_round().map_or(1, |r| r.round + 1);
        let cycle = verification.cycle;
        let verifiers = verification
            .latest_results()
            .into_iter()
            .filter(|run| run.result == VerifierResult::Failed)
            .map(|run| VerifierRun {
                message_id: format!("verify:{}:{cycle}:{number}:{}", ticket.id, run.session_id),
                result: VerifierResult::Pending,
                report_id: None,
                reason: None,
                blocked_on: None,
                ..run.clone()
            })
            .collect();
        verification.rounds.push(VerificationRound {
            round: number,
            commit,
            verifiers,
        });
        self.start_round(&mut ticket)
    }
    /// The implementer that last reported ready_for_testing, else the ticket's only one.
    fn ready_implementer(&self, ticket: &Ticket) -> Result<Option<String>> {
        let implementers: Vec<String> = self
            .ticket_agents(&ticket.id)?
            .into_iter()
            .filter(|s| s.role == Role::Implementer && !s.archived)
            .map(|s| s.id)
            .collect();
        let latest: Option<String> = self
            .db
            .query_row(
                "SELECT sender FROM messages WHERE recipient=?1 AND substr(body,1,20)='[ready_for_testing] ' AND sender IN (SELECT value FROM json_each(?2)) ORDER BY sequence DESC LIMIT 1",
                params![ticket.coordinator_id, json!(implementers).to_string()],
                |r| r.get(0),
            )
            .optional()?;
        Ok(latest.or_else(|| implementers.into_iter().next()))
    }
    /// Why each verifier of the ticket's latest cycle yet to report has not, as its session and
    /// runtime record it.
    pub(crate) fn down_causes(&self, ticket: &Ticket) -> DownCauses {
        ticket
            .verification
            .as_ref()
            .map(|cycle| {
                cycle
                    .down_causes(|id| Some((self.session(id).ok()?, self.session_runtime(id).ok())))
            })
            .unwrap_or_default()
    }
    /// Marks the verifier's pending run in its ticket's running round when a turn that took the
    /// round's input ended without a report, so its card and pin say it didn't run.
    pub(crate) fn note_turn_without_report(&mut self, session: &Session) -> Result<()> {
        let Some(ticket) = self.session_runtime(&session.id)?.ticket_id else {
            return Ok(());
        };
        let mut ticket = self.ticket(&ticket)?;
        let answered = self.answered_round(&ticket, &session.id)?;
        let run = (ticket.verification.as_mut())
            .filter(|cycle| cycle.outcome == VerificationOutcome::Running)
            .and_then(|cycle| cycle.rounds.last_mut())
            .and_then(|round| {
                round.verifiers.iter_mut().find(|run| {
                    run.session_id == session.id
                        && run.result == VerifierResult::Pending
                        && answered.as_deref() == Some(run.message_id.as_str())
                })
            });
        let Some(run) = run else {
            return Ok(());
        };
        run.reason = Some(TURN_WITHOUT_REPORT.into());
        self.save_ticket(&ticket)
    }
    /// Gives each blocked run recorded before `blocked_on` existed the first line of its
    /// report's body, so its card and pin show what it said.
    pub(crate) fn backfill_blocked_on(&mut self) -> Result<()> {
        let tickets: Vec<Ticket> = self.list_data(
            "SELECT data FROM tickets WHERE json_extract(data,'$.verification.outcome') IS NOT NULL AND data LIKE '%\"result\":\"blocked\"%'",
            [],
        )?;
        for mut ticket in tickets {
            let Some(cycle) = ticket.verification.as_mut() else {
                continue;
            };
            let mut changed = false;
            for run in cycle.rounds.iter_mut().flat_map(|r| &mut r.verifiers) {
                if run.result != VerifierResult::Blocked
                    || run.blocked_on.is_some()
                    || run.was_held()
                {
                    continue;
                }
                let Some(report) = run.report_id.as_ref().and_then(|id| self.message(id).ok())
                else {
                    continue;
                };
                // A report's first line is its kind and the verifier's name.
                let said = (report.body.lines().nth(1))
                    .map(|line| first_line(&cut_to_one_line(line), BLOCKED_ON_CHARS));
                run.blocked_on = said.filter(|line| !line.trim().is_empty());
                changed |= run.blocked_on.is_some();
            }
            if changed {
                self.save_ticket(&ticket)?;
            }
        }
        Ok(())
    }
    /// The reports of verifiers that held back, for the coordinator, each led by what it needs.
    fn findings(&self, runs: &[&VerifierRun]) -> Result<String> {
        let mut findings = vec![];
        for run in runs {
            let report = match &run.report_id {
                Some(id) => self
                    .message(id)?
                    .body
                    .split_once('\n')
                    .map_or(String::new(), |(_, body)| body.to_owned()),
                None => "no report".into(),
            };
            let reason = run
                .reason
                .as_ref()
                .map_or(String::new(), |r| format!(" ({r})"));
            let blocked_on = (run.blocked_on.as_ref())
                .map_or(":".into(), |line| format!(" held back on: {line}"));
            findings.push(format!(
                "{} [{}{reason}]{blocked_on}\n{report}",
                verifier_label(run),
                run.result.label()
            ));
        }
        let mut findings = findings.join("\n\n");
        findings.truncate(steps::floor_boundary(
            &findings,
            findings.len().min(MAX_TEXT_BYTES / 2),
        ));
        Ok(findings)
    }
}
