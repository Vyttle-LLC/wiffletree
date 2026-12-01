//! Convening a council on a ticket: its members start read-only, each in detached worktrees of
//! its own at the subject commits, each on the Council row's choice on its own provider, reply once in the
//! fixed format with `reply_to_council`, and their replies combine into a result kept on the
//! ticket. One council runs on a ticket at a time; its result never gates the ticket.
use crate::councils::member_text;
use crate::*;
use anyhow::anyhow;
use workspace_core::council::{
    self, CouncilResult, CouncilSkill, CouncilState, CouncilText, MemberRecord, MemberState, Mode,
    Reply, Seat, letter, member_names,
};
use workspace_core::method::{self, MethodRun};

/// Why a member's reply is not used when a worktree changed.
const CHANGED: &str = "worktree changed during the council";

/// A member that will start, or was left out, as resolved before anything starts.
struct Seated {
    seat: Seat,
    provider: Option<Provider>,
    duty: String,
    pick: Option<Pick>,
    left_out: Option<String>,
}

impl Host {
    /// `convene_council`: checks everything first, so a refusal starts nothing, then makes the
    /// worktrees, starts each member and records the council on the ticket.
    pub(crate) fn convene_council(&mut self, caller: &Session, args: &Value) -> Result<Value> {
        service::only_arguments(
            "convene_council",
            args,
            &["ticket_id", "council", "mode", "subject", "rubric"],
        )?;
        let string = |key: &str| args[key].as_str().with_context(|| format!("Missing {key}"));
        let mut ticket = self.ticket(string("ticket_id")?)?;
        ensure!(
            caller.role == Role::ProjectOrchestrator && ticket.coordinator_id == caller.id,
            "Only the ticket's coordinator convenes a council"
        );
        ensure!(
            ticket.is_open(),
            "Ticket \"{}\" is {}; a council is convened only on an open ticket",
            ticket.title,
            ticket.state
        );
        if let Some(running) = ticket.running_council() {
            bail!(
                "{} is still running on this ticket, and one council runs on a ticket at a time. Wait for its result.",
                running.council
            );
        }
        let run = ticket.running_method().cloned();
        // While a run is going its council and rubric are used, so they may be left out.
        let council_name = match (args["council"].as_str(), &run) {
            (Some(name), _) => name.to_owned(),
            (None, Some(run)) => run.council.clone(),
            (None, None) => bail!("Missing council"),
        };
        let skill = self.council_to_convene(&council_name)?;
        let text = skill.parsed()?;
        let mode: Mode =
            serde_json::from_value(args["mode"].clone()).context("mode is compare or rank")?;
        let named: Vec<String> = serde_json::from_value(args["subject"]["commits"].clone())
            .context("subject is {\"commits\": [...]}")?;
        council::check_subject(mode, &named)?;
        let rubric = match (args.get("rubric").filter(|r| !r.is_null()), &run) {
            (Some(rubric), _) => {
                let criteria: Vec<String> = serde_json::from_value(rubric.clone())
                    .context("rubric is a list of criteria")?;
                council::rubric(&criteria)?
            }
            (None, Some(run)) => run.rubric.clone(),
            (None, None) => bail!("Missing rubric"),
        };
        let repository = PathBuf::from(&self.ticket_repository(&ticket)?.path);
        let subject = (named.iter())
            .map(|commit| resolve_commit(&repository, commit))
            .collect::<Result<Vec<_>>>()?;
        council::check_subject(mode, &subject)?;
        check_run(
            &ticket,
            run.as_ref(),
            &skill.name(),
            mode,
            &rubric,
            &subject,
        )?;
        let base = self.ticket_commits(&ticket, &repository, &subject)?;
        let seated = self.seat_members(&ticket, &skill, &text, &repository, &subject)?;
        let number = ticket.councils.len() as u32 + 1;
        let folder = council_folder(&ticket, number);
        let starting: Vec<bool> = seated.iter().map(|s| s.pick.is_some()).collect();
        let worktrees = council_worktrees(&repository, &folder, &subject, &starting)?;
        let created = self.atomically(|host| {
            let coordinator = host.session(&ticket.coordinator_id)?;
            let mut members = vec![];
            for (at, seated) in seated.into_iter().enumerate() {
                let mut member = MemberRecord {
                    seat: seated.seat,
                    provider: seated.provider,
                    duty: seated.duty,
                    profile: None,
                    session_id: None,
                    worktrees: (worktrees[at].iter())
                        .map(|w| w.display().to_string())
                        .collect(),
                    state: MemberState::Skipped,
                    reason: seated.left_out,
                    replies: vec![],
                    turns_without_reply: 0,
                    replied_this_turn: false,
                };
                if let (Some(pick), Some(provider)) = (seated.pick, seated.provider) {
                    let name = format!(
                        "{} · {} {} · {}",
                        Role::CouncilMember.label(),
                        text.header.name,
                        at + 1,
                        ticket.title.chars().take(60).collect::<String>()
                    );
                    let session = host.create_session(
                        &coordinator.project_id,
                        &coordinator.id,
                        Some(&ticket.repository_id),
                        &name,
                        Role::CouncilMember,
                        provider,
                    )?;
                    host.save_runtime(&SessionRuntime {
                        session_id: session.id.clone(),
                        ticket_id: Some(ticket.id.clone()),
                        focus: Some(format!("council {number} · member {}", at + 1)),
                        workdir: Some(member_folder(&folder, at).display().to_string()),
                        ..Default::default()
                    })?;
                    host.pin_pick(&session, &pick)?;
                    member.state = match pick.waits {
                        true => MemberState::Waiting,
                        false => MemberState::Working,
                    };
                    member.profile = Some(pick.profile);
                    member.reason = Some(pick.reason);
                    member.session_id = Some(session.id);
                }
                members.push(member);
            }
            let result = CouncilResult {
                id: format!("{}:{number}", ticket.id),
                number,
                run: run.as_ref().map(|run| run.number),
                council: text.header.name.clone(),
                council_version: skill.version.clone(),
                mode,
                working: text.header.mode,
                rubric: rubric.clone(),
                subject: subject.clone(),
                attempts: subject_attempts(&ticket, &repository, &subject),
                base: base.clone(),
                instructions: provider::council_instructions(
                    &text.header.name,
                    &text.body,
                    &skill.rules,
                ),
                started_at: now(),
                finished_at: None,
                state: CouncilState::Running,
                why: None,
                pass: 1,
                members,
                combined: None,
            };
            for member in &result.members {
                if let Some(session) = &member.session_id {
                    host.send(
                        &format!("council:{}:1:{session}", result.id),
                        None,
                        session,
                        &first_message(&result, &ticket),
                    )?;
                }
            }
            Self::event(
                &host.db,
                &coordinator.project_id,
                Some(&coordinator.id),
                "council_convened",
                &format!("{}; {}", ticket.id, result.council),
            )?;
            ticket.councils.push(result.clone());
            if let Some(run) = ticket.method_runs.iter_mut().find(|r| r.is_running()) {
                run.councils.push(number);
            }
            host.save_ticket(&ticket)?;
            Ok(result)
        });
        let result = match created {
            Ok(result) => result,
            Err(error) => {
                remove_worktrees(&repository, &worktrees.concat(), &folder);
                return Err(error);
            }
        };
        let names = member_names(&result.members);
        let members: Vec<Value> = (result.members.iter().zip(names))
            .map(|(member, name)| {
                json!({
                    "member": name,
                    "provider": member.provider,
                    "profile": member.profile,
                    "state": member.state,
                    "reason": member.reason,
                })
            })
            .collect();
        Ok(json!({
            "council": result.council,
            "id": result.id,
            "mode": result.mode,
            "convened": true,
            "members": members,
        }))
    }
    /// The council named `name`, readable, to convene.
    pub(crate) fn council_to_convene(&self, name: &str) -> Result<CouncilSkill> {
        let Some(council) = self.skills().council_named(name) else {
            let names: Vec<String> = self.skills().councils().iter().map(|c| c.name()).collect();
            bail!(
                "There is no council named {name}. Councils: {}.",
                names.join(", ")
            );
        };
        if let Some(unreadable) = &council.unreadable {
            bail!("{} could not be read: {unreadable}", council.name());
        }
        Ok(council)
    }
    /// Each member of the council with what it starts on, or why it is left out. Refuses a
    /// member whose provider the Council row has no choice on, an `other` the ticket's
    /// implementers do not decide, a member's text naming an installed skill its provider
    /// lacks, and a council none of whose members can start.
    fn seat_members(
        &self,
        ticket: &Ticket,
        skill: &CouncilSkill,
        text: &CouncilText,
        repository: &Path,
        subject: &[String],
    ) -> Result<Vec<Seated>> {
        let space = self.ticket_space(ticket)?;
        let name = &text.header.name;
        let mut seated = vec![];
        for member in &text.header.members {
            let provider = match member.provider.provider() {
                Some(provider) => provider,
                None => self.other_provider(ticket, name, repository, subject)?,
            };
            let resolved = self.resolve_member(&space, name, provider, text.header.if_spent)?;
            let (pick, left_out) = match resolved {
                MemberPick::Starts(pick) => {
                    let checked = member_text(skill, text, &member.duty);
                    (self.check_named_skills(&checked, provider)).with_context(|| {
                        format!("{name}'s {} member cannot start", provider.label())
                    })?;
                    (Some(pick), None)
                }
                MemberPick::LeftOut(why) => (None, Some(why)),
            };
            seated.push(Seated {
                seat: member.provider,
                provider: Some(provider),
                duty: member.duty.clone(),
                pick,
                left_out,
            });
        }
        if seated.iter().all(|s| s.pick.is_none()) {
            let reasons: Vec<String> = (seated.iter()).filter_map(|s| s.left_out.clone()).collect();
            let mut reasons = reasons;
            reasons.dedup();
            bail!(
                "No member of {name} can start, so nothing started: {}.",
                reasons.join("; ")
            );
        }
        Ok(seated)
    }
    /// The provider the subject's authors did not use, for a member on `other`: the
    /// implementers of the attempts whose branches hold a subject commit, or on a ticket with
    /// one attempt, its implementers.
    fn other_provider(
        &self,
        ticket: &Ticket,
        council: &str,
        repository: &Path,
        subject: &[String],
    ) -> Result<Provider> {
        let mut used: Vec<Provider> = match ticket.attempts.is_empty() {
            true => (self.ticket_agents(&ticket.id)?.into_iter())
                .filter(|agent| agent.role == Role::Implementer)
                .map(|agent| agent.provider)
                .collect(),
            false => (ticket.attempts.iter())
                .filter(|attempt| {
                    let tip = format!("refs/heads/{}", attempt.branch);
                    subject
                        .iter()
                        .any(|commit| reaches(repository, &tip, commit))
                })
                .filter_map(|attempt| attempt.provider)
                .collect(),
        };
        used.sort_by_key(|p| p.id());
        used.dedup();
        match used.as_slice() {
            [only] => Ok(match only {
                Provider::Claude => Provider::Codex,
                Provider::Codex => Provider::Claude,
            }),
            [] => bail!(
                "{council} has a member on other, the provider the ticket's implementer did not use, and the ticket has no implementer"
            ),
            _ => bail!(
                "{council} has a member on other, and the ticket's work was written on both Claude and Codex, so other names neither"
            ),
        }
    }
    /// Refuses a subject commit that is not the ticket's: one its branch does not reach, or one
    /// not past where the branch left its base. Answers with that base, as "<commit> (<base>)".
    fn ticket_commits(
        &self,
        ticket: &Ticket,
        repository: &Path,
        subject: &[String],
    ) -> Result<String> {
        let base = self.ticket_base(ticket)?;
        let measured = base.measured();
        let tip = format!("refs/heads/{}", ticket.branch);
        let left = worktrees::merge_base(repository, measured, &tip)?;
        // An open attempt's commits are the ticket's too; every attempt left the base there.
        let mut tips = vec![tip];
        tips.extend(
            ticket
                .open_attempts()
                .map(|a| format!("refs/heads/{}", a.branch)),
        );
        for commit in subject {
            let short = council::short(commit);
            ensure!(
                tips.iter().any(|tip| reaches(repository, tip, commit)),
                "{short} is not on the ticket's branch {} or an open attempt's",
                ticket.branch
            );
            ensure!(
                *commit != left && reaches(repository, commit, &left),
                "{short} is not past the ticket's base, {measured}: name the ticket's own commits"
            );
        }
        Ok(format!("{left} ({measured})"))
    }

    /// `reply_to_council` from a member: refused, with what is wrong, for a reply the format
    /// does not take; discarded when a worktree changed; otherwise kept, and the council goes
    /// on or ends.
    pub(crate) fn reply_to_council(&mut self, session: &Session, args: &Value) -> Result<Value> {
        ensure!(
            session.role == Role::CouncilMember,
            "Only a council member replies to a council"
        );
        service::only_arguments("reply_to_council", args, &["criteria", "overall", "next"])?;
        let (mut ticket, at, index) = self.member_council(&session.id)?;
        let result = &ticket.councils[at];
        ensure!(result.is_running(), "Your council has ended");
        let member = &result.members[index];
        ensure!(
            !member.state.is_settled() && member.replies.len() < result.pass,
            "Your reply is already recorded"
        );
        let reply: Reply = serde_json::from_value(args.clone())
            .map_err(|error| anyhow!("The reply does not fit the format: {error}"))?;
        let reply = reply.checked(result.mode, &result.rubric, result.subject.len())?;
        let repository = PathBuf::from(&self.ticket_repository(&ticket)?.path);
        // Each member has worktrees of its own, so only the one that changed them is discarded.
        let changed = changed_worktrees(member, &result.subject);
        let result = &mut ticket.councils[at];
        let answer = match !changed {
            true => {
                let member = &mut result.members[index];
                member.replies.push(reply);
                member.turns_without_reply = 0;
                member.replied_this_turn = true;
                // A member that waited for its provider's reset is working once it replies.
                member.state = match member.replies.len() == result.working.passes() {
                    true => MemberState::Replied,
                    false => MemberState::Working,
                };
                json!({"recorded": true})
            }
            false => {
                let member = &mut result.members[index];
                member.state = MemberState::Discarded;
                member.reason = Some(CHANGED.into());
                json!({"discarded": CHANGED})
            }
        };
        self.council_progress(&mut ticket, at, &repository)?;
        Ok(answer)
    }
    /// As a member's turn starts: only a reply this turn gives keeps its end from counting,
    /// whatever an earlier turn stopped by a restart or a failure replied. The service calls it.
    pub fn council_turn_started(&mut self, session_id: &str) -> Result<()> {
        let Ok((mut ticket, at, index)) = self.member_council(session_id) else {
            return Ok(());
        };
        let member = &mut ticket.councils[at].members[index];
        match std::mem::take(&mut member.replied_this_turn) {
            true => self.save_ticket(&ticket),
            false => Ok(()),
        }
    }
    /// After a member's turn that finished: a member still owing this pass's reply is told
    /// once, and after a second such turn the council goes on without it. A turn that gave an
    /// accepted reply never counts, even when that reply started the second pass. The service
    /// calls it.
    pub fn council_turn_ended(&mut self, session: &Session) -> Result<()> {
        let Ok((mut ticket, at, index)) = self.member_council(&session.id) else {
            return Ok(());
        };
        let result = &mut ticket.councils[at];
        let pass = result.pass;
        let id = result.id.clone();
        let running = result.state == CouncilState::Running;
        let member = &mut result.members[index];
        if !running || member.state.is_settled() {
            return Ok(());
        }
        // A member that waited for its provider's reset has now run a turn.
        member.state = MemberState::Working;
        if std::mem::take(&mut member.replied_this_turn) || member.replies.len() >= pass {
            return self.save_ticket(&ticket);
        }
        member.turns_without_reply += 1;
        if member.turns_without_reply == 1 {
            self.save_ticket(&ticket)?;
            self.send(
                &format!("council:{id}:{pass}:{}:reminder", session.id),
                None,
                &session.id,
                "Wiffletree: your turn ended without an accepted reply_to_council. Reply now in the fixed format; after another turn without one, the council goes on without you.",
            )?;
            return Ok(());
        }
        member.state = MemberState::NoReply;
        member.reason = Some("ended two turns without a valid reply".into());
        let repository = PathBuf::from(&self.ticket_repository(&ticket)?.path);
        self.council_progress(&mut ticket, at, &repository)
    }
    /// Saves the council, then starts the second pass of `rounds` once every member still in it
    /// gave its first reply, or ends the council once every member is settled.
    fn council_progress(
        &mut self,
        ticket: &mut Ticket,
        at: usize,
        repository: &Path,
    ) -> Result<()> {
        let result = &ticket.councils[at];
        let active: Vec<&MemberRecord> = (result.members.iter())
            .filter(|m| !m.state.is_settled())
            .collect();
        if active.is_empty() {
            return self.end_council(ticket, at, repository);
        }
        let pass_done = active.iter().all(|m| m.replies.len() >= result.pass);
        if !(pass_done && result.pass < result.working.passes()) {
            return self.save_ticket(ticket);
        }
        let result = &mut ticket.councils[at];
        result.pass += 1;
        let names = member_names(&result.members);
        let firsts: Vec<String> = (result.members.iter().zip(&names))
            .filter_map(|(m, name)| Some(format!("{name}: {}", reply_text(m.replies.first()?))))
            .collect();
        let result = result.clone();
        self.save_ticket(ticket)?;
        for (member, name) in result.members.iter().zip(&names) {
            let Some(session) = member
                .session_id
                .as_ref()
                .filter(|_| !member.state.is_settled())
            else {
                continue;
            };
            let others: Vec<&String> = (firsts.iter())
                .filter(|line| !line.starts_with(&format!("{name}: ")))
                .collect();
            let others = match others.is_empty() {
                true => "No other member gave a first reply.".to_owned(),
                false => others
                    .iter()
                    .map(|l| l.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            self.send(
                &format!("council:{}:2:{session}", result.id),
                None,
                session,
                &format!(
                    "Wiffletree: every member of {} gave a first reply. Here are the others':\n{others}\n\nReply a second time with reply_to_council, in the same format; your second reply is the one combined.",
                    result.council
                ),
            )?;
        }
        Ok(())
    }
    /// Combines the replies, keeps the result, removes the worktrees, archives the members and
    /// wakes the coordinator with one message.
    fn end_council(&mut self, ticket: &mut Ticket, at: usize, repository: &Path) -> Result<()> {
        let result = &mut ticket.councils[at];
        let names = member_names(&result.members);
        let replies: Vec<(String, &Reply)> = (result.members.iter().zip(&names))
            .filter(|(m, _)| m.state == MemberState::Replied)
            .filter_map(|(m, name)| Some((name.clone(), m.replies.last()?)))
            .collect();
        let combined =
            council::combine(result.mode, &result.rubric, result.subject.len(), &replies);
        result.state = match combined {
            Some(_) => CouncilState::Done,
            None => CouncilState::NoResult,
        };
        if combined.is_none() {
            result.why = Some("no member gave a reply to combine".into());
        }
        result.combined = combined;
        result.finished_at = Some(now());
        let result = result.clone();
        if let Some(run) =
            (ticket.method_runs.iter_mut()).find(|r| r.is_running() && Some(r.number) == result.run)
        {
            run.council_ended(&result, &ticket.councils);
        }
        remove_worktrees(
            repository,
            &all_worktrees(&result),
            &council_folder(ticket, result.number),
        );
        let members: Vec<String> = (result.members.iter())
            .filter_map(|m| m.session_id.clone())
            .collect();
        let mut archived = vec![];
        self.atomically(|host| {
            host.save_ticket(ticket)?;
            for member in &members {
                if !host.session(member)?.archived {
                    archived.extend(host.archive_in_change(member, None)?);
                }
            }
            host.send(
                &format!("council:{}:result", result.id),
                None,
                &ticket.coordinator_id,
                &result.message(&ticket.title),
            )?;
            let project = host.session(&ticket.coordinator_id)?.project_id;
            Self::event(
                &host.db,
                &project,
                Some(&ticket.coordinator_id),
                "council_finished",
                &format!("{}; {}", ticket.id, result.council),
            )
        })?;
        self.stop_archived(&archived);
        Ok(())
    }
    /// A member's ticket, the index of its council and its own index there.
    fn member_council(&self, session_id: &str) -> Result<(Ticket, usize, usize)> {
        let runtime = self.session_runtime(session_id)?;
        let ticket = self.ticket(
            runtime
                .ticket_id
                .as_deref()
                .context("Not a council member")?,
        )?;
        let found = (ticket.councils.iter().enumerate()).find_map(|(at, c)| {
            let index =
                (c.members.iter()).position(|m| m.session_id.as_deref() == Some(session_id))?;
            Some((at, index))
        });
        let (at, index) = found.context("Not a council member")?;
        Ok((ticket, at, index))
    }
    /// A council member's instructions: the contract, the member core, its council's
    /// instructions as convened, then its duty, the rubric and the subject.
    pub(crate) fn member_instructions(&self, session: &Session) -> Result<String> {
        let (ticket, at, index) = self.member_council(&session.id)?;
        let result = &ticket.councils[at];
        let member = &result.members[index];
        Ok(provider::council_member_instructions(
            &result.instructions,
            &briefing(result, member, &ticket),
        ))
    }
    /// Ends a running council on a ticket that is being accepted or closed, removing its
    /// worktrees; its members are archived with the ticket's agents.
    pub(crate) fn abandon_councils(&self, ticket: &mut Ticket, why: &str) -> Result<()> {
        let Some(at) = ticket.councils.iter().position(CouncilResult::is_running) else {
            return Ok(());
        };
        let repository = PathBuf::from(&self.ticket_repository(ticket)?.path);
        let folder = council_folder(ticket, ticket.councils[at].number);
        let result = &mut ticket.councils[at];
        remove_worktrees(&repository, &all_worktrees(result), &folder);
        result.state = CouncilState::NoResult;
        result.why = Some(why.into());
        result.finished_at = Some(now());
        Ok(())
    }
}

/// Where a ticket's council `number` keeps its worktrees: beside the ticket's worktree, under a
/// name starting with a dot, which no ticket's folder name, a slug of its title, can take.
fn council_folder(ticket: &Ticket, number: u32) -> PathBuf {
    let worktree = Path::new(&ticket.worktree);
    let name = worktree
        .file_name()
        .map_or_else(Default::default, |n| n.to_string_lossy());
    worktree.with_file_name(format!(".{name}-council-{number}"))
}
/// Member `at`'s own folder in the council's: its working folder, holding its worktrees.
fn member_folder(folder: &Path, at: usize) -> PathBuf {
    folder.join((at + 1).to_string())
}
/// Every member's worktrees.
fn all_worktrees(result: &CouncilResult) -> Vec<PathBuf> {
    (result.members.iter())
        .flat_map(|m| m.worktrees.iter().map(PathBuf::from))
        .collect()
}
/// Adds, for each member that starts, a detached worktree at each subject commit in its own
/// folder, `<folder>/<member>/a`, `b` and `c`; none for a member left out. A folder no saved
/// council holds, left by a host that stopped mid-convening, is removed first. What it added is
/// removed when one fails.
fn council_worktrees(
    repository: &Path,
    folder: &Path,
    subject: &[String],
    starting: &[bool],
) -> Result<Vec<Vec<PathBuf>>> {
    if folder.exists() {
        fs::remove_dir_all(folder)
            .with_context(|| format!("Remove the leftover {}", folder.display()))?;
        runtime::git_output(repository, &["worktree", "prune"])?;
    }
    let mut added: Vec<Vec<PathBuf>> = vec![];
    for (at, starts) in starting.iter().enumerate() {
        let mut own = vec![];
        for (letter_at, commit) in subject.iter().enumerate().filter(|_| *starts) {
            let path = member_folder(folder, at).join(letter(letter_at).to_lowercase());
            let made = (path.to_str().context("Invalid worktree path")).and_then(|path| {
                let add = ["worktree", "add", "--detach", "--end-of-options"];
                runtime::git_output(repository, &[&add[..], &[path, commit]].concat())
            });
            if let Err(error) = made {
                remove_worktrees(repository, &[added.concat(), own].concat(), folder);
                return Err(error.context("Make the council's worktree"));
            }
            own.push(path);
        }
        added.push(own);
    }
    Ok(added)
}
/// On a ticket with attempts, the attempt each subject commit is from: the first whose branch
/// reaches it. Empty on a ticket with one attempt.
fn subject_attempts(ticket: &Ticket, repository: &Path, subject: &[String]) -> Vec<String> {
    if ticket.attempts.is_empty() {
        return vec![];
    }
    (subject.iter())
        .map(|commit| {
            (ticket.attempts.iter())
                .find(|a| reaches(repository, &format!("refs/heads/{}", a.branch), commit))
                .map_or_else(String::new, |a| a.letter.clone())
        })
        .collect()
}
/// Whether `tip` reaches `commit`: `commit` is `tip` or one of its ancestors.
fn reaches(repository: &Path, tip: &str, commit: &str) -> bool {
    let ancestor = ["merge-base", "--is-ancestor", "--end-of-options"];
    runtime::git_output(repository, &[&ancestor[..], &[commit, tip]].concat()).is_ok()
}
/// Refuses a council a method run does not allow: while a run is going, another council or
/// rubric, a compare council past its round cap or one not measured against its best commit;
/// after a run ended at its round cap, another round of it, the same council and rubric in
/// compare.
fn check_run(
    ticket: &Ticket,
    run: Option<&MethodRun>,
    council: &str,
    mode: Mode,
    rubric: &[council::Criterion],
    subject: &[String],
) -> Result<()> {
    let Some(run) = run else {
        let capped = (ticket.method_runs.last())
            .filter(|last| last.ended.as_deref() == Some(method::ROUNDS_USED));
        if let Some(last) = capped {
            ensure!(
                !(mode == Mode::Compare && last.council == council && last.same_rubric(rubric)),
                "Run {}'s {} rounds are used, so it ended; another round of it is refused. A council with another rubric, or start_method, starts afresh.",
                last.number,
                last.round_cap
            );
        }
        return Ok(());
    };
    ensure!(
        run.council == council && run.same_rubric(rubric),
        "Run {} of {} is going with {} and its frozen rubric; changing the council or rubric starts a new run with start_method",
        run.number,
        run.method.name(),
        run.council
    );
    if mode == Mode::Compare {
        ensure!(
            !run.rounds_used(&ticket.councils),
            "Run {}'s {} rounds are used; no more rounds are convened",
            run.number,
            run.round_cap
        );
        ensure!(
            subject[0] == run.best_commit,
            "In a run, compare measures the candidate against the run's best commit, {}: name it first",
            council::short(&run.best_commit)
        );
    }
    Ok(())
}
/// The full id of `commit` in the repository, refusing one it does not have.
fn resolve_commit(repository: &Path, commit: &str) -> Result<String> {
    ensure!(
        !commit.trim().starts_with('-'),
        "A subject commit cannot begin with a dash"
    );
    let spec = format!("{}^{{commit}}", commit.trim());
    let verify = ["rev-parse", "--verify", "--quiet", "--end-of-options"];
    let resolved = runtime::git_output(repository, &[&verify[..], &[&spec]].concat());
    Ok(resolved
        .map_err(|_| anyhow!("The ticket's repository has no commit {}", commit.trim()))?
        .trim()
        .to_owned())
}
/// Whether one of the member's worktrees is off its commit or holds uncommitted or untracked
/// files; ignored build output does not count.
fn changed_worktrees(member: &MemberRecord, subject: &[String]) -> bool {
    (member.worktrees.iter().zip(subject)).any(|(worktree, commit)| {
        let worktree = Path::new(worktree);
        let head = worktrees::head(worktree).ok();
        let clean = worktrees::is_clean(worktree).unwrap_or(false);
        head.as_deref() != Some(commit) || !clean
    })
}
/// Removes the council's worktrees and its folder; what cannot be removed is logged.
fn remove_worktrees(repository: &Path, worktrees: &[PathBuf], folder: &Path) {
    for worktree in worktrees {
        let removed = worktree
            .to_str()
            .context("Invalid worktree path")
            .and_then(|path| {
                runtime::git_output(
                    repository,
                    &["worktree", "remove", "--force", "--end-of-options", path],
                )
            });
        if let Err(error) = removed {
            eprintln!(
                "Removing council worktree {}: {error:#}",
                worktree.display()
            );
        }
    }
    let _ = runtime::git_output(repository, &["worktree", "prune"]);
    if folder.exists()
        && let Err(error) = fs::remove_dir_all(folder)
    {
        eprintln!("Removing council folder {}: {error:#}", folder.display());
    }
}
/// What a member reads after its council's instructions: its duty, the rubric and the subject.
fn briefing(result: &CouncilResult, member: &MemberRecord, ticket: &Ticket) -> String {
    let rubric: Vec<String> = (result.rubric.iter())
        .map(|c| format!("- {}: {}", c.id, c.text))
        .collect();
    let subject: Vec<String> = (result.subject.iter().enumerate())
        .map(|(at, commit)| {
            let role = match (result.mode, at) {
                (Mode::Compare, 0) => " (the best so far)",
                (Mode::Compare, _) => " (the candidate)",
                (Mode::Rank, _) => "",
            };
            let worktree = member.worktrees.get(at).map_or("", String::as_str);
            format!(
                "- {}{role}: commit {commit}, worktree {worktree}",
                letter(at)
            )
        })
        .collect();
    let asked = match result.mode {
        Mode::Compare => {
            "Compare the candidate, B, with the best so far, A: for each criterion, is B better, the same or worse? Then give B's overall verdict."
        }
        Mode::Rank => {
            "Rank the commits: for each criterion, order every commit's letter, best first."
        }
    };
    let rounds = match result.working {
        council::Working::Independent => "",
        council::Working::Rounds => {
            "\nThis council works in rounds: after every member's first reply, Wiffletree sends you the others', and you reply a second time."
        }
    };
    format!(
        "# Your part in {council}\nTicket: {title}\n{brief}\n\nYour duty: {duty}\n\nRubric, written by the coordinator for this council:\n{rubric}\n\nSubject ({mode}), each in a worktree of your own:\n{subject}\nThe ticket's base, where its branch left it: {base}. Read each commit's diff from there.\n\n{asked}{rounds}",
        base = result.base,
        council = result.council,
        title = ticket.title,
        brief = ticket.brief,
        duty = member.duty,
        rubric = rubric.join("\n"),
        mode = result.mode.name(),
        subject = subject.join("\n"),
    )
}
/// The first message each member gets.
fn first_message(result: &CouncilResult, ticket: &Ticket) -> String {
    format!(
        "Wiffletree: {} is convened on ticket \"{}\". Judge the subject in your instructions against the rubric, then reply once with reply_to_council.",
        result.council, ticket.title
    )
}
/// A reply as another member reads it in the second pass of `rounds`.
fn reply_text(reply: &Reply) -> String {
    let criteria: Vec<String> = (reply.criteria.iter())
        .map(|c| {
            let said = match (&c.verdict, &c.order) {
                (Some(verdict), _) => verdict.word().to_owned(),
                (None, Some(order)) => order.join(" > "),
                (None, None) => String::new(),
            };
            format!("{} {said} ({})", c.id, c.why)
        })
        .collect();
    let overall = reply
        .overall
        .map_or(String::new(), |o| format!("; overall {}", o.word()));
    format!("{}{overall}; next: {}", criteria.join("; "), reply.next)
}
