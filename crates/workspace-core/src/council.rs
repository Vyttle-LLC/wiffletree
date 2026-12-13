//! Councils: a council skill's header, the reply format Wiffletree fixes for every member, how
//! members' replies combine, and the result kept on the ticket. A council's result never gates a
//! ticket; review does.
use crate::{IfSpent, ModelProfile, Provider, breaks_or_hides};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_MEMBERS: usize = 5;
pub const MAX_CRITERIA: usize = 8;
/// A council text's limit, in characters, as for any skill.
pub const MAX_COUNCIL_TEXT: usize = 32_000;
/// A one-line field's limit, in characters: a name, "Use it", a duty, a criterion, a why.
const MAX_LINE: usize = 300;

/// The provider a member names: one of the two, or `other`, the one the subject's author did
/// not use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Seat {
    Claude,
    Codex,
    Other,
}
impl Seat {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Other];
    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Other => "other",
        }
    }
    /// The provider the seat names; `None` for `other`, which depends on the subject.
    pub fn provider(self) -> Option<Provider> {
        match self {
            Self::Claude => Some(Provider::Claude),
            Self::Codex => Some(Provider::Codex),
            Self::Other => None,
        }
    }
}

/// How a council's members work: each alone, or in two passes, the second seeing every
/// member's first reply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Working {
    #[default]
    Independent,
    Rounds,
}
impl Working {
    /// How many replies each member gives.
    pub fn passes(self) -> usize {
        match self {
            Self::Independent => 1,
            Self::Rounds => 2,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Member {
    pub provider: Seat,
    /// One line: what this member does.
    pub duty: String,
}

/// A council skill's header, the YAML front matter before the members' instructions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub name: String,
    /// When the coordinator should convene it, one line.
    pub use_it: String,
    pub members: Vec<Member>,
    #[serde(default)]
    pub mode: Working,
    #[serde(default)]
    pub if_spent: IfSpent,
}

/// A council skill read: its header and the instructions every member gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CouncilText {
    pub header: Header,
    pub body: String,
}

impl CouncilText {
    /// Reads a council skill: front matter between `---` lines, then the body. Refuses a header
    /// that cannot be read, a missing name or "Use it" line, no members or more than five, an
    /// empty duty, and an unknown provider, mode or if-spent value.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim_start_matches('\u{feff}');
        let front = text
            .strip_prefix("---\n")
            .or_else(|| text.strip_prefix("---\r\n"))
            .context("A council starts with its header between two --- lines")?;
        let (yaml, body) = match front.split_once("\n---\n") {
            Some(parts) => parts,
            None => front
                .strip_suffix("\n---")
                .map(|yaml| (yaml, ""))
                .context("The council's header has no closing --- line")?,
        };
        let header: Header = serde_yaml::from_str(yaml)
            .map_err(|error| anyhow::anyhow!("The council's header can't be read: {error}"))?;
        header.check()?;
        Ok(Self {
            header,
            body: body.to_owned(),
        })
    }
    /// The text `parse` reads back as this council.
    pub fn render(&self) -> String {
        let yaml = serde_yaml::to_string(&self.header).expect("a header serializes");
        format!("---\n{yaml}---\n{}", self.body)
    }
}

impl Header {
    fn check(&self) -> Result<()> {
        one_line("The council's name", &self.name)?;
        one_line("The \"Use it\" line", &self.use_it)?;
        ensure!(
            !self.members.is_empty(),
            "A council needs at least one member"
        );
        ensure!(
            self.members.len() <= MAX_MEMBERS,
            "A council has at most five members"
        );
        for (at, member) in self.members.iter().enumerate() {
            one_line(&format!("Member {}'s duty", at + 1), &member.duty)?;
        }
        Ok(())
    }
}

/// Refuses an empty `text`, one with a line break, or one over the limit; `what` names it.
fn one_line(what: &str, text: &str) -> Result<()> {
    let text = text.trim();
    ensure!(!text.is_empty(), "{what} is empty");
    ensure!(
        !text.contains(['\n', '\r']) && text.chars().count() <= MAX_LINE,
        "{what} must be one line of at most {MAX_LINE} characters"
    );
    Ok(())
}

/// An agent's line as it comes in, returned as it is kept: `one_line`, and nothing that
/// `breaks_or_hides` names. A council's header is the human's, read from its file, so it keeps
/// `one_line` alone.
fn agents_line(what: &str, text: &str) -> Result<String> {
    one_line(what, text)?;
    let text = text.trim();
    ensure!(
        !text.chars().any(breaks_or_hides),
        "{what} must be one line, with no invisible or direction characters"
    );
    Ok(text.to_owned())
}

/// A council skill as the Skills page and the coordinator see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CouncilSkill {
    /// Its folder's name, as "code-council"; the page shows it as `code-council.md`.
    pub slug: String,
    /// Wiffletree's text, for a stock council.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<String>,
    /// For a stock council, the human's rewrite of it; for one of their own, all its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewrite: Option<String>,
    /// The human's rules for a stock council, which every member gets after its text.
    #[serde(default)]
    pub rules: String,
    /// What a council's result records as its version: the stock version, or the time of the
    /// change in effect.
    pub version: String,
    /// Which file could not be read, or that a link is in its folder. Such a council is left out of the coordinator's context
    /// and cannot be convened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreadable: Option<String>,
    /// Each member's text that names an installed skill its provider does not have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}
impl CouncilSkill {
    pub fn is_stock(&self) -> bool {
        self.stock.is_some()
    }
    /// The text in effect: the rewrite, or the stock text.
    pub fn text(&self) -> &str {
        (self.rewrite.as_deref())
            .or(self.stock.as_deref())
            .unwrap_or_default()
    }
    pub fn parsed(&self) -> Result<CouncilText> {
        CouncilText::parse(self.text())
    }
    /// Its name, or its file's when the text cannot be read.
    pub fn name(&self) -> String {
        self.parsed()
            .map_or_else(|_| format!("{}.md", self.slug), |c| c.header.name)
    }
}

/// Compare a candidate with the best so far, or rank two or three commits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Compare,
    Rank,
}
impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Compare => "compare",
            Self::Rank => "rank",
        }
    }
}

/// One rubric criterion, as `R1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Criterion {
    pub id: String,
    pub text: String,
}

/// The coordinator's rubric, numbered R1 to R8: one to eight criteria of one line each.
pub fn rubric(criteria: &[String]) -> Result<Vec<Criterion>> {
    ensure!(
        !criteria.is_empty(),
        "Give a rubric of at least one criterion"
    );
    ensure!(
        criteria.len() <= MAX_CRITERIA,
        "A rubric has at most {MAX_CRITERIA} criteria"
    );
    (criteria.iter().enumerate())
        .map(|(at, text)| {
            Ok(Criterion {
                id: format!("R{}", at + 1),
                text: agents_line(&format!("Criterion {}", at + 1), text)?,
            })
        })
        .collect()
}

/// The letter of the subject commit at `index`: A, B or C.
pub fn letter(index: usize) -> String {
    char::from(b'A' + index as u8).to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Better,
    Same,
    Worse,
}
impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Self::Better => "better",
            Self::Same => "same",
            Self::Worse => "worse",
        }
    }
    /// ▲, ＝ or ▼, as the Tickets panel shows a criterion.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Better => "▲",
            Self::Same => "＝",
            Self::Worse => "▼",
        }
    }
}

/// A member's reply, in the format Wiffletree fixes whatever the council's text says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    /// One per rubric criterion, in the rubric's order once checked.
    pub criteria: Vec<CriterionReply>,
    /// Compare only: the candidate against the best so far, overall.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overall: Option<Verdict>,
    /// One line: the change that would help most.
    pub next: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CriterionReply {
    pub id: String,
    /// Compare only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// Rank only: every subject commit once, by its letter, best first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
    /// One line.
    pub why: String,
}

impl Reply {
    /// The reply with its criteria in the rubric's order, or what is wrong with it: a criterion
    /// missed, repeated or unknown, a verdict or order missing or of the other mode, a commit
    /// named twice or left out, an empty why or next.
    pub fn checked(mut self, mode: Mode, rubric: &[Criterion], commits: usize) -> Result<Self> {
        let mut seen = BTreeMap::new();
        for criterion in &self.criteria {
            ensure!(
                rubric.iter().any(|c| c.id == criterion.id),
                "The rubric has no criterion {}",
                criterion.id
            );
            ensure!(
                seen.insert(criterion.id.clone(), ()).is_none(),
                "{} is answered twice",
                criterion.id
            );
        }
        let missing: Vec<&str> = (rubric.iter())
            .filter(|c| !seen.contains_key(&c.id))
            .map(|c| c.id.as_str())
            .collect();
        ensure!(
            missing.is_empty(),
            "The reply misses {}: answer every criterion of the rubric",
            missing.join(", ")
        );
        let letters: Vec<String> = (0..commits).map(letter).collect();
        for criterion in &mut self.criteria {
            let id = &criterion.id;
            criterion.why = agents_line(&format!("{id}'s why"), &criterion.why)?;
            match mode {
                Mode::Compare => {
                    ensure!(
                        criterion.verdict.is_some(),
                        "{id} has no verdict: better, same or worse"
                    );
                    ensure!(
                        criterion.order.is_none(),
                        "{id} has an order; a compare council gives a verdict"
                    );
                }
                Mode::Rank => {
                    ensure!(
                        criterion.verdict.is_none(),
                        "{id} has a verdict; a rank council gives an order"
                    );
                    let order =
                        (criterion.order.as_ref()).with_context(|| format!("{id} has no order"))?;
                    for name in order {
                        ensure!(
                            letters.contains(name),
                            "{id}'s order names {name}, which is not one of {}",
                            letters.join(", ")
                        );
                        ensure!(
                            order.iter().filter(|other| *other == name).count() == 1,
                            "{id}'s order names {name} twice"
                        );
                    }
                    let left_out: Vec<&str> = (letters.iter())
                        .filter(|letter| !order.contains(letter))
                        .map(String::as_str)
                        .collect();
                    ensure!(
                        left_out.is_empty(),
                        "{id}'s order leaves out {}: name every commit once",
                        left_out.join(", ")
                    );
                }
            }
        }
        match mode {
            Mode::Compare => ensure!(
                self.overall.is_some(),
                "The reply has no overall verdict: better, same or worse"
            ),
            Mode::Rank => ensure!(
                self.overall.is_none(),
                "A rank council gives no overall verdict"
            ),
        }
        self.next = agents_line("next", &self.next)?;
        let at = |id: &str| rubric.iter().position(|c| c.id == id);
        self.criteria.sort_by_key(|c| at(&c.id));
        Ok(self)
    }
    fn first(&self, criterion: usize) -> Option<&str> {
        let order = self.criteria.get(criterion)?.order.as_ref()?;
        order.first().map(String::as_str)
    }
}

/// Where a member stands in its council.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberState {
    /// Started; its reply is due.
    Working,
    /// Pinned to its spent provider until the reset.
    Waiting,
    Replied,
    /// Left out when convened: its provider is spent and the council skips, or not signed in.
    Skipped,
    /// It changed a worktree, so its reply was not used.
    Discarded,
    /// It ended two turns without a valid reply.
    NoReply,
}
impl MemberState {
    /// Whether the member is done, one way or another.
    pub fn is_settled(self) -> bool {
        !matches!(self, Self::Working | Self::Waiting)
    }
    pub fn word(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Replied => "done",
            Self::Skipped => "skipped",
            Self::Discarded => "discarded",
            Self::NoReply => "no reply",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRecord {
    /// What the council skill names.
    pub seat: Seat,
    /// The provider it runs on, `other` resolved; `None` when it could not be.
    pub provider: Option<Provider>,
    pub duty: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ModelProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Its own detached worktree of each subject commit, in the subject's order, removed when
    /// the council ends; none for a member left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worktrees: Vec<String>,
    pub state: MemberState,
    /// Why it was skipped, discarded or gave no reply, or why its model was chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Its replies, one a pass; the last is the one combined.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<Reply>,
    /// Turns it ended in the current pass without a valid reply.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turns_without_reply: u8,
    /// Its turn under way gave an accepted reply, so its end is not counted as one without.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replied_this_turn: bool,
}
fn is_zero(n: &u8) -> bool {
    *n == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CouncilState {
    Running,
    /// Combined.
    Done,
    /// Ended with no reply to combine.
    NoResult,
}

/// A council convened on a ticket, kept on the ticket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CouncilResult {
    /// `<ticket id>:<number>`.
    pub id: String,
    /// The ticket's first council is 1.
    pub number: u32,
    /// The method run it belongs to; none outside a run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u32>,
    pub council: String,
    /// The council skill's version as convened.
    pub council_version: String,
    pub mode: Mode,
    pub working: Working,
    pub rubric: Vec<Criterion>,
    /// Full commit ids, lettered A, B and C in order; in compare, the best so far then the
    /// candidate.
    pub subject: Vec<String>,
    /// On a ticket with attempts, the attempt each subject commit is from, by letter, in the
    /// subject's order; empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<String>,
    /// Where the ticket's branch left its base, as "<commit> (<base>)", which members measure
    /// the subject against.
    #[serde(default)]
    pub base: String,
    /// The council's instructions, with the human's rules for it, as convened: every member
    /// gets them, whatever is saved later.
    #[serde(default)]
    pub instructions: String,
    pub started_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    pub state: CouncilState,
    /// Why a council ended with no result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// In `rounds`, the pass under way: 1, then 2.
    #[serde(default = "first_pass")]
    pub pass: usize,
    pub members: Vec<MemberRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub combined: Option<Combined>,
}
fn first_pass() -> usize {
    1
}

/// Each member's name in a result: its provider, numbered when several share it, as "Claude 1".
pub fn member_names(members: &[MemberRecord]) -> Vec<String> {
    let name = |m: &MemberRecord| match m.provider {
        Some(provider) => provider.label().to_owned(),
        None => "Other".to_owned(),
    };
    (members.iter().enumerate())
        .map(|(at, member)| {
            let shared: Vec<usize> = (members.iter().enumerate())
                .filter(|(_, m)| name(m) == name(member))
                .map(|(at, _)| at)
                .collect();
            match shared.len() {
                1 => name(member),
                _ => {
                    let number = shared.iter().position(|&i| i == at).unwrap_or(0) + 1;
                    format!("{} {number}", name(member))
                }
            }
        })
        .collect()
}

/// The combined result of a council's replies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Combined {
    /// How many replies were combined.
    pub replies: usize,
    pub criteria: Vec<CriterionResult>,
    /// Compare: the majority of members' overall verdicts, a tie being same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overall: Option<Verdict>,
    /// Compare: how many members gave the overall verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreeing: Option<usize>,
    /// Rank: the letters, best first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
    pub dissent: Vec<Dissent>,
    pub next: Vec<Next>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CriterionResult {
    pub id: String,
    /// Compare.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// Rank: the letters, best first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub order: Vec<String>,
}
/// A member whose verdict or first place differs from the combined one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dissent {
    /// As `member_names` names it.
    pub member: String,
    /// `None` for the overall verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criterion: Option<String>,
    /// What it said: "worse", or "B first".
    pub said: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}
/// What members would change next, with how many said it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Next {
    pub text: String,
    pub members: usize,
}

/// Combines the replies of members named `names`: in compare by majority per criterion and
/// overall, a tie being same; in rank by first places, ties broken by first places across all
/// criteria, then by letter. Dissent keeps every member who differs, with its why, and next
/// keeps every member's, those most share first. `None` with no reply.
pub fn combine(
    mode: Mode,
    rubric: &[Criterion],
    commits: usize,
    replies: &[(String, &Reply)],
) -> Option<Combined> {
    if replies.is_empty() {
        return None;
    }
    let mut dissent = vec![];
    let (criteria, overall, agreeing, order) = match mode {
        Mode::Compare => {
            let criteria: Vec<CriterionResult> = (rubric.iter().enumerate())
                .map(|(at, criterion)| {
                    let verdicts = replies.iter().filter_map(|(_, r)| r.criteria[at].verdict);
                    let verdict = majority(verdicts);
                    for (member, reply) in replies {
                        let said = &reply.criteria[at];
                        if said.verdict != Some(verdict) {
                            dissent.push(Dissent {
                                member: member.clone(),
                                criterion: Some(criterion.id.clone()),
                                said: said.verdict.map_or("", Verdict::word).to_owned(),
                                why: Some(said.why.clone()),
                            });
                        }
                    }
                    CriterionResult {
                        id: criterion.id.clone(),
                        verdict: Some(verdict),
                        order: vec![],
                    }
                })
                .collect();
            let overall = majority(replies.iter().filter_map(|(_, r)| r.overall));
            let agreeing = (replies.iter())
                .filter(|(_, r)| r.overall == Some(overall))
                .count();
            for (member, reply) in replies {
                if let Some(said) = reply.overall.filter(|said| *said != overall) {
                    dissent.push(Dissent {
                        member: member.clone(),
                        criterion: None,
                        said: format!("{} overall", said.word()),
                        why: None,
                    });
                }
            }
            (criteria, Some(overall), Some(agreeing), vec![])
        }
        Mode::Rank => {
            let letters: Vec<String> = (0..commits).map(letter).collect();
            let firsts_on = |at: usize, letter: &str| {
                (replies.iter())
                    .filter(|(_, r)| r.first(at) == Some(letter))
                    .count()
            };
            let firsts: BTreeMap<&str, usize> = (letters.iter())
                .map(|l| {
                    (
                        l.as_str(),
                        (0..rubric.len()).map(|at| firsts_on(at, l)).sum(),
                    )
                })
                .collect();
            let ranked = |score: &dyn Fn(&str) -> usize| {
                let mut order = letters.clone();
                order.sort_by_key(|l| (usize::MAX - score(l), usize::MAX - firsts[l.as_str()]));
                order
            };
            let criteria: Vec<CriterionResult> = (rubric.iter().enumerate())
                .map(|(at, criterion)| {
                    let order = ranked(&|l| firsts_on(at, l));
                    for (member, reply) in replies {
                        let first = reply.first(at).unwrap_or_default();
                        if first != order[0] {
                            dissent.push(Dissent {
                                member: member.clone(),
                                criterion: Some(criterion.id.clone()),
                                said: format!("{first} first"),
                                why: Some(reply.criteria[at].why.clone()),
                            });
                        }
                    }
                    CriterionResult {
                        id: criterion.id.clone(),
                        verdict: None,
                        order,
                    }
                })
                .collect();
            let won = |l: &str| criteria.iter().filter(|c| c.order[0] == l).count();
            let order = ranked(&won);
            (criteria, None, None, order)
        }
    };
    Some(Combined {
        replies: replies.len(),
        criteria,
        overall,
        agreeing,
        order,
        dissent,
        next: shared_next(replies),
    })
}

/// The verdict most gave; a tie, or none, is same.
fn majority(verdicts: impl Iterator<Item = Verdict>) -> Verdict {
    let mut counts: BTreeMap<Verdict, usize> = BTreeMap::new();
    for verdict in verdicts {
        *counts.entry(verdict).or_default() += 1;
    }
    let most = counts.values().copied().max().unwrap_or_default();
    let top: Vec<Verdict> = (counts.iter())
        .filter(|(_, n)| **n == most)
        .map(|(v, _)| *v)
        .collect();
    match top.as_slice() {
        [verdict] => *verdict,
        _ => Verdict::Same,
    }
}

/// Every member's next, the same text said by several counted once, those most share first.
fn shared_next(replies: &[(String, &Reply)]) -> Vec<Next> {
    let mut next: Vec<Next> = vec![];
    for (_, reply) in replies {
        let text = reply.next.trim();
        match (next.iter_mut()).find(|n| n.text.eq_ignore_ascii_case(text)) {
            Some(shared) => shared.members += 1,
            None => next.push(Next {
                text: text.to_owned(),
                members: 1,
            }),
        }
    }
    // Stable, so equally shared ones keep the members' order.
    next.sort_by_key(|n| usize::MAX - n.members);
    next
}

impl Combined {
    /// For rank: how many criteria `letter` ranks first on.
    pub fn won(&self, letter: &str) -> usize {
        (self.criteria.iter())
            .filter(|c| c.order.first().map(String::as_str) == Some(letter))
            .count()
    }
}

impl CouncilResult {
    /// What the coordinator is told once the council ends: the overall verdict or order, the
    /// dissent and what to improve next, or why there is no result.
    pub fn message(&self, ticket_title: &str) -> String {
        let head = format!(
            "Wiffletree: {} ({}) on ticket \"{ticket_title}\"",
            self.council,
            self.mode.name()
        );
        // A paragraph, then a Markdown list of dissent, next steps and members left out.
        let mut lines = vec![];
        let mut items = vec![];
        let names = member_names(&self.members);
        let left_out: Vec<String> = (self.members.iter().zip(&names))
            .filter(|(m, _)| m.state != MemberState::Replied)
            .map(|(m, name)| {
                let why = m.reason.as_deref().unwrap_or(m.state.word());
                format!("- {name} {}: {why}", m.state.word())
            })
            .collect();
        let Some(combined) = &self.combined else {
            lines.push(format!(
                "{head} ended with no result: {}.",
                self.why.as_deref().unwrap_or("no member replied")
            ));
            return [lines.join(" "), left_out.join("\n")]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
        };
        let of = format!("of {}", combined.replies);
        match self.mode {
            Mode::Compare => {
                let overall = combined.overall.unwrap_or(Verdict::Same);
                lines.push(format!(
                    "{head}: the candidate {} is {} overall ({} {of} members).",
                    short(&self.subject[1]),
                    overall.word(),
                    combined.agreeing.unwrap_or_default()
                ));
                let per: Vec<String> = (combined.criteria.iter())
                    .map(|c| format!("{} {}", c.id, c.verdict.map_or("", Verdict::word)))
                    .collect();
                lines.push(format!("By criterion: {}.", per.join(", ")));
            }
            Mode::Rank => {
                let first = &combined.order[0];
                lines.push(format!(
                    "{head}: {first} ranks first on {} of {} criteria. Order: {}.",
                    combined.won(first),
                    combined.criteria.len(),
                    (combined.order.iter())
                        .map(|l| format!("{l} ({})", short(&self.subject[letter_index(l)])))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
        for dissent in &combined.dissent {
            let on = dissent
                .criterion
                .as_deref()
                .map_or(String::new(), |c| format!(" on {c}"));
            let why = dissent
                .why
                .as_deref()
                .map_or(String::new(), |w| format!(": “{w}”"));
            items.push(format!(
                "- Dissent: {}{on}, {}{why}",
                dissent.member, dissent.said
            ));
        }
        for next in &combined.next {
            items.push(format!(
                "- Next: “{}” ({} {of} members)",
                next.text, next.members
            ));
        }
        items.extend(left_out);
        let note = "A council's result never accepts or gates a ticket; review does.";
        [lines.join(" "), items.join("\n"), note.into()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
    pub fn is_running(&self) -> bool {
        self.state == CouncilState::Running
    }
}

/// A commit's short form.
pub fn short(commit: &str) -> &str {
    &commit[..commit.len().min(7)]
}
/// The subject index of letter A, B or C.
fn letter_index(letter: &str) -> usize {
    letter.bytes().next().map_or(0, |b| usize::from(b - b'A'))
}

/// Refuses subject commits that do not fit `mode`: compare takes two, rank two or three, each
/// named once.
pub fn check_subject(mode: Mode, commits: &[String]) -> Result<()> {
    match mode {
        Mode::Compare => ensure!(
            commits.len() == 2,
            "compare takes two commits, the best so far and the candidate"
        ),
        Mode::Rank => ensure!(
            (2..=3).contains(&commits.len()),
            "rank takes two or three commits"
        ),
    }
    for (at, commit) in commits.iter().enumerate() {
        if commits[..at].contains(commit) {
            bail!("The subject names {commit} twice");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
