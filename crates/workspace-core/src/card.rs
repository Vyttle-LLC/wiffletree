//! An approval's card: the question, the reason, the risks and what each button does, as fixed
//! sentences chosen by stored facts. An agent's words are only ever in `CardEntry::Words` or
//! where `from` points, so an agent cannot write the reason or a consequence. The card is
//! presentation only: what an answer does is decided by the stored request. The sentences are
//! those of the approved design, apart from the ones in `unlisted`.
use crate::{
    EntryStatus, ProtectedBranches, PublishAsk, Repository, Serialize, Ticket, VerificationOutcome,
    is_allowed, origin_branch, owner_entry, pairing::is_hidden, short_sha,
};
use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

mod ended;
mod merge;
mod publish;
mod retarget;
mod signoff;
pub use ended::{EndedStep, HowItEnded, ended_card};
pub use merge::{MergeFacts, merge_approval};
pub use publish::{PublishFacts, publish_approval};
pub use retarget::{RetargetFacts, retarget_approval};

/// The most a card takes as JSON, without the texts `from` points to.
pub const MAX_CARD_BYTES: usize = 4096;
/// A finding shown in fewer bytes than this is counted instead.
const LEAST_WORDS: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// A hash of everything drawn, with the texts `from` points to. An answer names the one
    /// that was on the screen.
    pub revision: String,
    #[serde(deserialize_with = "or_unknown")]
    pub kind: CardKind,
    pub ask: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    #[serde(default, deserialize_with = "known_entries")]
    pub body: Vec<CardEntry>,
    /// In the buttons' order.
    #[serde(default)]
    pub choices: Vec<CardChoice>,
    /// A free answer is allowed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_words: bool,
    /// The title and description can be opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<CardRead>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<CardRow>,
}
/// The app has its glyph and header; an unknown kind is an "Approval".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardKind {
    Publish,
    Merge,
    Retarget,
    Note,
    #[default]
    Unknown,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Good,
    Info,
    #[default]
    Unknown,
    Caution,
    Danger,
}
/// Whose words a marked block holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// An agent whose role is not stored.
    #[default]
    Agent,
    Coordinator,
    Implementer,
    /// Git's, GitHub's or the host's own text, which can quote anything.
    Tools,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CardEntry {
    Fact {
        #[serde(deserialize_with = "or_unknown")]
        tone: Tone,
        text: String,
    },
    /// A marked block: `text`, or the text `from` points to.
    Words {
        #[serde(deserialize_with = "or_unknown")]
        by: By,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        /// The text was cut to fit; the whole is in the ticket's ledger.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cut: bool,
    },
}
/// A button. It has exactly one of `answer`, `dismiss` and `url`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardChoice {
    pub label: String,
    /// What the button does, with its label as the sentence's subject.
    pub does: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dismiss: bool,
    /// Opened only on github.com. It answers nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub primary: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardRead {
    #[serde(deserialize_with = "or_unknown")]
    pub by: By,
    pub label: String,
    pub from: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardRow {
    pub label: String,
    pub value: String,
}

/// The answer a card's acting button sends.
pub const APPROVED: &str = "approved";
const DENIED: &str = "denied";
const FROM_PUBLISHING: &str = "publishing";
const FROM_TITLE: &str = "publishing.title";

/// Every sentence and label a card can show that the approved table of fixed sentences does not
/// list. Nothing draws a card yet; the human sees each of these before an app does.
mod unlisted {
    use crate::PublishRequest;

    /// A blocked review asked first at the pull request, as its push is done.
    pub fn opens_a_pull_request(base: &str) -> String {
        format!("opens a pull request into {base}.")
    }
    /// What one approval after a blocked review does, where the numbers are not stored.
    pub fn pushes_and_opens(base: &str) -> String {
        format!("pushes this commit and opens a pull request into {base}, without asking again.")
    }
    pub fn updates_and_changes(number: u64, fields: &str) -> String {
        format!("updates #{number} to this commit and changes its {fields}, without asking again.")
    }
    /// A push that an edit follows, where the edit asks too.
    pub fn asked_again_before_an_edit(request: &PublishRequest) -> String {
        match request.edited_fields() {
            fields if fields.contains(" and ") => {
                format!("You’re asked again before its {fields} change.")
            }
            field => format!("You’re asked again before its {field} changes."),
        }
    }
    /// The row that opens the words an edit brings.
    pub fn new_words(title: bool, body: bool, to_come: bool) -> String {
        let words = match (title, body) {
            (true, true) => "New title and description",
            (true, false) => "New title",
            (false, _) => "New description",
        };
        match to_come {
            true => format!("{words} to come"),
            false => words.to_owned(),
        }
    }
    /// An edit that only moves a base nobody stored.
    pub fn change_the_base(number: u64, repository: &str) -> String {
        format!("Change the base of #{number} in {repository}?")
    }
    /// An ask that names what a blocked review lacks: the design's frame and the review cards'
    /// phrase.
    pub fn ask_without(ask: &str, missing: &str) -> String {
        format!("{} {missing}?", ask.trim_end_matches('?'))
    }
    /// The verifiers the ask has no room for, such as "2 more".
    pub fn more(count: usize) -> String {
        format!("{count} more")
    }
    pub fn more_verifiers(count: usize) -> String {
        match count {
            1 => "1 more verifier didn’t sign off.".to_owned(),
            count => format!("{count} more verifiers didn’t sign off."),
        }
    }
    /// The review cards' "Held back", "Didn't run" and "Why you" rows, each as one line.
    pub fn held_back(focus: &str) -> String {
        format!("Held back · {focus}, in its own words")
    }
    pub fn did_not_run(focus: &str, cause: Option<&str>) -> String {
        match cause {
            Some(cause) => format!("Didn’t run: {focus} never reported · {cause}."),
            None => format!("Didn’t run: {focus} never reported."),
        }
    }
    pub fn why_you(who: &str) -> String {
        format!("Why you · {who}, in its own words")
    }
    /// The cause of a verifier that didn't run, where it is not the host's own sentence.
    pub fn cause(focus: &str) -> String {
        format!("Why {focus} didn’t run, as its provider, Git or the host said")
    }
    /// The ask of the note about a step that was stopped before it said how it ended.
    pub fn not_known_whether(done: &str, repository: &str) -> String {
        format!("It isn’t known whether anything was {done} in {repository}")
    }
    /// The findings there is no room for.
    pub fn more_findings(count: usize) -> String {
        match count {
            1 => "1 more is in the ticket’s ledger.".to_owned(),
            count => format!("{count} more are in the ticket’s ledger."),
        }
    }
    /// The children a merge moves, once there are too many to name.
    pub fn moves_children(count: usize, base: &str) -> String {
        format!("Then moves {count} pull requests stacked on it to {base}.")
    }
}

/// A stored reason, where one a newer release stored stays a reason: it is not the same as none.
pub(crate) fn some_or_unknown<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.map(|value| serde_json::from_value(value).unwrap_or_default()))
}
/// A card's entries, without any whose shape only a newer release knows.
fn known_entries<'de, D>(deserializer: D) -> Result<Vec<CardEntry>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let entries = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok((entries.into_iter())
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect())
}
/// A value an unknown word of a newer host decodes as.
fn or_unknown<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

impl Card {
    fn new(kind: CardKind, ask: String) -> Self {
        Self {
            revision: String::new(),
            kind,
            ask,
            why: None,
            body: vec![],
            choices: vec![],
            own_words: false,
            read: None,
            details: vec![],
        }
    }
    /// Whether the card has a button that approves.
    pub fn can_approve(&self) -> bool {
        (self.choices.iter()).any(|choice| choice.answer.as_deref() == Some(APPROVED))
    }
    fn words(&mut self, by: By, label: &str, text: &str) {
        self.body.push(CardEntry::Words {
            by,
            label: one_line(label),
            text: Some(cleaned(text)),
            from: None,
            cut: false,
        });
    }
    /// A fact of the sentences that are true, if any is.
    fn fact(&mut self, tone: Tone, sentences: &[Option<String>]) {
        let sentences: Vec<&str> = sentences.iter().flatten().map(String::as_str).collect();
        if !sentences.is_empty() {
            self.body.push(CardEntry::Fact {
                tone,
                text: sentences.join(" "),
            });
        }
    }
    fn detail(&mut self, label: &str, value: String) {
        self.details.push(CardRow {
            label: label.into(),
            value: one_line(&value),
        });
    }
    /// The card with its revision and within its bound: each marked text gets an equal share of
    /// the room, findings with no share are counted, then details go. `None` when even the
    /// host's own sentences do not fit. `texts` are the ones `from` points to.
    fn finish(mut self, texts: &[&str]) -> Option<Self> {
        self.revision = self.hash(texts);
        // No text has more room than the whole card, so nothing longer is measured again.
        self.body = (self.body.into_iter())
            .map(|entry| cut_words(entry, MAX_CARD_BYTES))
            .collect();
        let found = self.body.iter().filter(|entry| entry.is_finding()).count();
        // Any finding's entry has more bytes than this besides its text.
        let most = found.min(MAX_CARD_BYTES / LEAST_WORDS);
        loop {
            let mut kept = 0..most + 1;
            let mut fitted = None;
            while !kept.is_empty() {
                let middle = kept.start + kept.len() / 2;
                match self.with_findings(middle).cut_to_fit() {
                    Some(card) => (fitted, kept) = (Some(card), middle + 1..kept.end),
                    None => kept = kept.start..middle,
                }
            }
            if fitted.is_some() {
                return fitted;
            }
            self.details.pop()?;
        }
    }
    /// The card with its first `kept` findings, and the count of the others after them.
    fn with_findings(&self, kept: usize) -> Self {
        let mut card = self.clone();
        let (mut seen, mut after) = (0, None);
        card.body = (self.body.iter().enumerate())
            .filter(|(index, entry)| {
                if !entry.is_finding() {
                    return true;
                }
                seen += 1;
                if seen > kept {
                    after.get_or_insert(*index);
                }
                seen <= kept
            })
            .map(|(_, entry)| entry.clone())
            .collect();
        if let Some(after) = after {
            card.body.insert(
                after,
                CardEntry::Fact {
                    tone: Tone::Info,
                    text: unlisted::more_findings(seen - kept),
                },
            );
        }
        card
    }
    /// The card with each marked text cut to its share, when every share is enough.
    fn cut_to_fit(&self) -> Option<Self> {
        if self.bytes() <= MAX_CARD_BYTES {
            return Some(self.clone());
        }
        let mut card = self.clone();
        let mut lengths = vec![];
        for entry in &mut card.body {
            if let CardEntry::Words {
                text: Some(text),
                cut,
                ..
            } = entry
            {
                lengths.push(escaped(text));
                text.clear();
                *cut = true;
            }
        }
        let room = MAX_CARD_BYTES.checked_sub(card.bytes())?;
        let share = equal_share(&lengths, room);
        if share < LEAST_WORDS && lengths.iter().any(|&length| length > share) {
            return None;
        }
        card.body = (self.body.iter().cloned())
            .map(|entry| cut_words(entry, share))
            .collect();
        Some(card)
    }
    fn bytes(&self) -> usize {
        serde_json::to_vec(self).map_or(usize::MAX, |json| json.len())
    }
    /// 128 bits, as an agent could look for another text with the same shorter hash.
    fn hash(&self, texts: &[&str]) -> String {
        let drawn = serde_json::to_vec(&(self, texts)).unwrap_or_default();
        let hash = Sha256::digest(&drawn);
        hex(&hash[..16])
    }
}

impl CardEntry {
    fn is_finding(&self) -> bool {
        matches!(self, Self::Words { label, text: Some(_), .. } if is_finding_label(label))
    }
}

/// The room each text gets, where a shorter text leaves what it does not need to the others.
fn equal_share(lengths: &[usize], room: usize) -> usize {
    let (mut left, mut sorted) = (room, lengths.to_vec());
    sorted.sort_unstable();
    for (index, length) in sorted.iter().enumerate() {
        let share = left / (sorted.len() - index);
        if *length > share {
            return share;
        }
        left -= length;
    }
    usize::MAX
}
/// The text's length inside a JSON string.
fn escaped(text: &str) -> usize {
    serde_json::to_string(text).map_or(usize::MAX, |json| json.len() - 2)
}
const CUT: char = '…';
fn cut_words(mut entry: CardEntry, share: usize) -> CardEntry {
    if let CardEntry::Words {
        text: Some(text),
        cut,
        ..
    } = &mut entry
        && escaped(text) > share
    {
        *text = cut_text(text, share);
        *cut = true;
    }
    entry
}
/// The text, cut at a character to at most `room` bytes inside a JSON string.
fn cut_text(text: &str, room: usize) -> String {
    if escaped(text) <= room {
        return text.to_owned();
    }
    let mut room = room.saturating_sub(CUT.len_utf8());
    let mut kept = String::new();
    for c in text.chars() {
        let Some(left) = room.checked_sub(escaped(c.encode_utf8(&mut [0; 4]))) else {
            break;
        };
        room = left;
        kept.push(c);
    }
    kept.push(CUT);
    kept
}

/// The most a name takes in a host sentence, inside a JSON string: the sentences that repeat a
/// name must fit the card whatever name an agent chooses.
const MOST_NAME: usize = 160;
const NAME_START: usize = 80;
const NAME_END: usize = 40;

/// A name an agent can choose, as it stands in the host's own sentences: Git lets a branch hold
/// spaces that are not ASCII, quotes and direction marks, with which it could read as one of
/// those sentences, so anything else than visible ASCII is drawn as its code. A long name is its
/// start and end around a hash of all of it, so that two names are never drawn alike.
pub fn shown(name: &str) -> String {
    let drawn: Vec<String> = name.chars().map(escaped_char).collect();
    let lengths: Vec<usize> = drawn.iter().map(|c| escaped(c)).collect();
    if lengths.iter().sum::<usize>() <= MOST_NAME {
        return drawn.concat();
    }
    // How many characters fit, so that none is cut inside its code.
    let fit = |lengths: &mut dyn Iterator<Item = &usize>, room: usize| {
        let mut used = 0;
        lengths
            .take_while(|length| {
                used += **length;
                used <= room
            })
            .count()
    };
    let start = fit(&mut lengths.iter(), NAME_START);
    let end = fit(&mut lengths.iter().rev(), NAME_END);
    let (start, end) = (&drawn[..start], &drawn[drawn.len() - end..]);
    let hash = hex(&Sha256::digest(name)[..16]);
    format!("{}{CUT}{hash}{CUT}{}", start.concat(), end.concat())
}
fn escaped_char(c: char) -> String {
    match c {
        '\\' | '"' | '\'' => format!("\\u{{{:x}}}", c as u32),
        c if c.is_ascii_graphic() => c.to_string(),
        c => format!("\\u{{{:x}}}", c as u32),
    }
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
/// An agent's text without control and direction characters, as for device names. It keeps its
/// lines and tabs.
fn cleaned(text: &str) -> String {
    (text.chars())
        .filter(|&c| matches!(c, '\n' | '\t') || !is_hidden(c))
        .collect()
}
fn one_line(text: &str) -> String {
    (text.chars())
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|&c| !is_hidden(c))
        .collect()
}

fn counted(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {many}"),
    }
}

fn ticket_title(card: &mut Card, ticket: &Ticket) {
    card.words(By::Agent, "Ticket", &ticket.title);
}
fn visibility(card: &mut Card, repository: &Repository, name: &str) {
    let name = shown(name);
    let facts = repository.github.as_ref().and_then(|g| g.facts.as_ref());
    let (tone, text) = match facts {
        Some(facts) if facts.public => (Tone::Caution, format!("Anyone can read {name}.")),
        Some(_) => (Tone::Info, format!("{name} is private.")),
        None => (
            Tone::Unknown,
            format!("Whether {name} is public isn’t known."),
        ),
    };
    card.fact(tone, &[Some(text)]);
}
/// Why the repository does not publish without asking, while it does not.
fn not_allowed(repository: &Repository, allowed: &[String]) -> Option<String> {
    if is_allowed(repository, allowed) {
        return None;
    }
    Some(match owner_entry(repository) {
        None => "GitHub hasn’t answered for this repository.".into(),
        Some(_) if origin_branch(&repository.base).is_none() => {
            format!("Its base {} isn’t on origin.", shown(&repository.base))
        }
        Some(fork) if fork.contains('/') => {
            format!("{} is a fork you haven’t allowed.", shown(&fork))
        }
        Some(owner) => format!(
            "{} isn’t an owner you let Wiffletree publish to without asking.",
            shown(&owner)
        ),
    })
}
const ALWAYS_ASK_FIRST: &str = "Publishing is set to “Always ask first” here.";
fn protects(repository: &Repository, base: &str, number: u64) -> Option<String> {
    ProtectedBranches::of(repository).protects(base).then(|| {
        format!(
            "{} is protected, so afterwards only you can merge #{number}.",
            shown(base)
        )
    })
}
/// How many findings the review left open.
fn open_problems(ticket: &Ticket) -> String {
    match ticket.open_findings().len() {
        0 => "No problem is listed.".to_owned(),
        count => format!("{} still open.", counted(count, "problem", "problems")),
    }
}
const FINDING: &str = "’s finding, ";
fn is_finding_label(label: &str) -> bool {
    label.contains(FINDING)
}
fn findings(card: &mut Card, ticket: &Ticket) {
    for entry in ticket.open_findings() {
        let state = match entry.status {
            EntryStatus::Untriaged => "not triaged",
            _ => entry.finding.severity.label(),
        };
        let label = format!("{}{FINDING}{state}", entry.focus);
        card.words(By::Agent, &label, &entry.finding.summary);
    }
}
fn unreviewed(commits: &[String]) -> Option<String> {
    (!commits.is_empty()).then(|| {
        format!(
            "It has {} no review checked.",
            counted(commits.len(), "commit", "commits")
        )
    })
}
fn is_blocked(ticket: &Ticket) -> bool {
    (ticket.verification.as_ref()).is_some_and(|v| v.outcome == VerificationOutcome::Blocked)
}
/// The review's rows, for the commit the card is about.
fn review_details(card: &mut Card, ticket: &Ticket, commit: &str, unreviewed: &[String]) {
    let Some(review) = &ticket.verification else {
        return;
    };
    // A commit past the reviewed one does not have its changes, as the review's line would say.
    let passed = review.outcome == VerificationOutcome::Passed;
    card.detail(
        "Review",
        match passed && !unreviewed.is_empty() {
            true => review.passed_line(),
            false => review.review_line(commit),
        },
    );
    if !review.is_full_review()
        && let Some(full_review) = ticket.last_full_review()
    {
        card.detail("Last full review", full_review.passed_line());
    }
}
fn commit_details(card: &mut Card, branches: (&str, &str), repository: &str, commit: &str) {
    let (from, to) = (shown(branches.0), shown(branches.1));
    card.detail("Branches", format!("{from} → {to}"));
    card.detail("Repository", shown(repository));
    card.detail("Commit", short_sha(commit).to_owned());
}
fn unreviewed_details(card: &mut Card, commits: &[String]) {
    if !commits.is_empty() {
        let commits: Vec<&str> = commits.iter().map(|c| short_sha(c)).collect();
        card.detail("Unreviewed commits", commits.join(", "));
    }
}
fn deny(label: &str, does: &[&str]) -> CardChoice {
    CardChoice {
        label: label.into(),
        does: does.join(" "),
        answer: Some(DENIED.into()),
        ..Default::default()
    }
}
fn approve(label: &str, does: &[String]) -> CardChoice {
    CardChoice {
        label: label.into(),
        does: does.join(" "),
        answer: Some(APPROVED.into()),
        primary: true,
        ..Default::default()
    }
}
const ASKED_AGAIN: &str = "It can be asked again.";
const NOTHING_MERGED: &str = "Nothing is merged.";

/// The sentence for a reason that came since the item was raised.
fn since(ask: PublishAsk, repository: &Repository, allowed: &[String]) -> Option<String> {
    match ask {
        PublishAsk::NotAllowed => not_allowed(repository, allowed),
        PublishAsk::AlwaysAsk => Some(ALWAYS_ASK_FIRST.into()),
        PublishAsk::BlockedReview | PublishAsk::EndedPullRequest | PublishAsk::Unknown => None,
    }
}

#[cfg(test)]
mod tests;
