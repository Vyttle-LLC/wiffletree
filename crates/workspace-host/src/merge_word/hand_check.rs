//! A hold that waits for nothing but a hand check asks the human in the Inbox. Any answer asks the
//! coordinator for another look; it approves nothing, and the host never reads what it says.
use super::*;

/// A coordinator's open hand checks whose ids are in a range.
pub(super) const OPEN: &str = "SELECT data FROM attention WHERE session_id=?1 AND operation_id>=?2
    AND operation_id<?3 AND json_extract(data,'$.answer') IS NULL
    AND json_extract(data,'$.hand_check') IS NOT NULL";
const OPTIONS: [&str; 2] = ["It works", "A problem"];

/// The id of the question the ticket's word asks now, if it does.
pub(super) fn asked(ticket: &Ticket) -> Option<String> {
    let word = ticket.merge_word.as_ref()?;
    word.asks()?;
    Some(operation(ticket, word))
}
fn operation(ticket: &Ticket, word: &MergeWord) -> String {
    format!("{HAND_CHECK_PREFIX}{}:{}", ticket.id, word.id)
}

/// What to try, as it may be shown to the human.
pub(super) fn shown_text(text: &str) -> Result<&str> {
    shown_reason(text).ok().context(
        "hand_check is what the human is to try: one line of 1 to 200 characters without invisible or direction characters. Nothing was marked",
    )
}

/// `text` with every character escaped that could make Markdown of it, or a link.
fn escaped(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\`*_[]<>|~&:/@.$".contains(c) {
            plain.push('\\');
        }
        plain.push(c);
    }
    plain
}

fn prompt(check: &HandCheck, repository: Option<String>) -> String {
    let named = repository.map_or(String::new(), |name| format!("{name} "));
    format!(
        "Try #{} by hand: {}\n\nHeld for this: {named}#{} at {}, into {}.\n\nAny answer makes its coordinator look again. It merges and approves nothing. Until you answer, it stays held.",
        check.number,
        escaped(&check.text),
        check.number,
        short_sha(&check.head),
        escaped(&check.base),
    )
}

/// Withdraws the coordinator's open questions, all or one ticket's, except `keep`.
pub(crate) fn withdraw(
    db: &Connection,
    coordinator: &str,
    ticket: &str,
    keep: Option<&str>,
) -> Result<()> {
    let from = match ticket.is_empty() {
        true => HAND_CHECK_PREFIX.to_owned(),
        false => format!("{HAND_CHECK_PREFIX}{ticket}:"),
    };
    // The character after the colon both end with.
    let to = format!("{};", from.trim_end_matches(':'));
    let open: Vec<Attention> = db
        .prepare(OPEN)?
        .query_map([coordinator, &from, &to], |r| decode(r, 0))?
        .collect::<rusqlite::Result<_>>()?;
    for item in open {
        if keep != Some(&item.operation_id) {
            settle_withdrawn(db, item)?;
        }
    }
    Ok(())
}
fn settle_withdrawn(db: &Connection, mut item: Attention) -> Result<()> {
    item.answer = Some("Withdrawn: its mark no longer waits for this hand check".into());
    if let Some(check) = &mut item.hand_check {
        check.unanswered = Some(Unanswered::Withdrawn);
    }
    db.execute(
        "UPDATE attention SET data=?2 WHERE id=?1",
        params![item.id, encode(&item)?],
    )?;
    let by = Some(item.session_id.as_str());
    let kind = "attention_resolved";
    Host::event(db, &item.project_id, by, kind, &item.operation_id)
}

impl Host {
    /// Puts the word's hand check in the human's Inbox, past any parent project.
    ///
    /// Refused for an archived coordinator, whose turn may still run: the answer would start its
    /// closed project. Here, where the item is raised and the mark is rolled back with it.
    pub(super) fn ask_hand_check(&mut self, ticket: &Ticket, word: &MergeWord) -> Result<()> {
        ensure!(
            !self.session(&ticket.coordinator_id)?.archived,
            "Your project is archived, so the human is asked nothing. Nothing was marked"
        );
        let check = HandCheck {
            ticket_id: ticket.id.clone(),
            number: word.number,
            head: word.head.clone(),
            base: word.base.clone(),
            text: word.asks().unwrap_or_default().to_owned(),
            unanswered: None,
        };
        let prompt = prompt(&check, github_name(&self.ticket_repository(ticket)?));
        let options = OPTIONS.map(str::to_owned);
        let operation = operation(ticket, word);
        let coordinator = &ticket.coordinator_id;
        let mut item =
            self.request_attention(coordinator, "local", &operation, &prompt, &options)?;
        item.hand_check = Some(check);
        self.save_attention(&item)
    }

    pub(crate) fn dismiss_hand_check(&mut self, mut item: Attention) -> Result<Attention> {
        self.atomically(|host| {
            if let Some(check) = item.hand_check.as_mut().filter(|_| item.answer.is_none()) {
                check.unanswered = Some(Unanswered::Dismissed);
                host.save_attention(&item)?;
            }
            host.resolve_attention(&item.id, DISMISSED)
        })
    }

    fn hand_check_item(&self, ticket: &Ticket, word: &MergeWord) -> Result<Option<Attention>> {
        Ok(self
            .db
            .query_row(
                "SELECT data FROM attention WHERE session_id=?1 AND operation_id=?2",
                params![ticket.coordinator_id, operation(ticket, word)],
                |r| decode(r, 0),
            )
            .optional()?)
    }

    /// What became of the hand check the word waits by, if that isn't recorded yet.
    pub(super) fn hand_check_ended(
        &self,
        ticket: &Ticket,
        word: &MergeWord,
    ) -> Result<Option<HandCheckEnd>> {
        if !word.waits_by_hand() || word.hand_check_ended.is_some() {
            return Ok(None);
        }
        let ended = match self.hand_check_item(ticket, word)? {
            None => HandCheckEnd::Withdrawn,
            // An older version that saved the ticket dropped the word's own text.
            Some(item) if item.answer.is_none() => match word.hand_check {
                Some(_) if item.is_hand_check() => return Ok(None),
                _ => HandCheckEnd::Withdrawn,
            },
            Some(item) => self.settled(&item)?,
        };
        // With another cause that withdrew it, there is nothing more to tell.
        let told = ended == HandCheckEnd::Withdrawn && !word.look_again.is_empty();
        Ok((!told).then_some(ended))
    }

    /// How an item was settled. An older version drops `hand_check` as it does so, and lets an
    /// agent close it: only a message of the human's shows that the answer is the human's.
    fn settled(&self, item: &Attention) -> Result<HandCheckEnd> {
        if let Some(check) = &item.hand_check {
            return Ok(match check.unanswered {
                None => HandCheckEnd::Answered,
                Some(Unanswered::Dismissed) => HandCheckEnd::Dismissed,
                Some(Unanswered::Withdrawn) => HandCheckEnd::Withdrawn,
            });
        }
        let humans: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1 AND sender IS NULL)",
            [format!("answer:{}", item.id)],
            |r| r.get(0),
        )?;
        Ok(match (humans, item.answer.as_deref()) {
            (true, _) => HandCheckEnd::Answered,
            (false, Some(DISMISSED)) => HandCheckEnd::Dismissed,
            (false, _) => HandCheckEnd::Withdrawn,
        })
    }

    /// Withdraws the questions no mark asks any more, as after an older version changed the mark
    /// or archived its coordinator, so none is left that nobody can settle.
    pub(crate) fn withdraw_orphaned_hand_checks(&self) -> Result<()> {
        let open: Vec<Attention> = self.list_data(
            "SELECT data FROM attention WHERE json_extract(data,'$.answer') IS NULL
               AND json_extract(data,'$.hand_check') IS NOT NULL",
            [],
        )?;
        for item in open {
            let archived = self.session(&item.session_id)?.archived;
            let ticket = (item.hand_check.as_ref())
                .and_then(|check| self.ticket(&check.ticket_id).ok())
                .filter(|ticket| !archived && ticket.coordinator_id == item.session_id);
            if ticket.and_then(|ticket| asked(&ticket)).as_ref() != Some(&item.operation_id) {
                settle_withdrawn(&self.db, item)?;
            }
        }
        Ok(())
    }

    /// The human's answer, quoted so that its lines can't read as the host's.
    pub(super) fn hand_check_answer(
        &self,
        ticket: &Ticket,
        word: &MergeWord,
    ) -> Result<Option<String>> {
        let item = match word.hand_check_ended {
            Some(HandCheckEnd::Answered) => self.hand_check_item(ticket, word)?,
            _ => None,
        };
        Ok(item
            .and_then(|item| item.answer)
            .map(|answer| serde_json::to_string(&answer))
            .transpose()?)
    }
}
