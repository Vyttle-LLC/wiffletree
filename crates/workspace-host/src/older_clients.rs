//! What a client whose `Hello` does not list `councils` is sent. v0.27.0's types read no council
//! member's role, no Council row and no method skill, and one of them anywhere in an answer makes
//! the whole answer unreadable. So each answer and event leaves them out, with everything that
//! names a member, and the client's saves keep the Council row it was never sent.
//!
//! Two things stay as they are. An Inbox item, even in a member's name, such as the host's note
//! of a process one left running: a person must be able to answer it, and v0.27.0 heads it
//! "Agent". And a Space's own record of its rows, which v0.27.0 reads and saves back whole.
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, RwLock, RwLockReadGuard};
use workspace_core::{Command, Job, JobRow, Skill};

/// Fields whose whole value is a session's id.
const SESSION_FIELDS: [&str; 4] = ["id", "session_id", "sender", "recipient"];
/// What separates the parts of an activity's detail, which the host writes naming a session
/// among them, such as `Instruction council:…:<session> queued for …`.
const DETAIL_PARTS: [char; 4] = [':', ' ', ';', ','];
/// Fields that are only about councils and methods.
const COUNCIL_FIELDS: [&str; 2] = ["councils", "method_runs"];
/// A snapshot's count of archived sessions, and of the members among them.
const ARCHIVED_SESSIONS: &str = "archived_sessions";
const ARCHIVED_MEMBERS: &str = "archived_council_members";
/// Left whole: the Inbox.
const INBOX: &str = "attention";
/// A Space's record keeps its `models` as written: v0.27.0 reads their rows as plain JSON and
/// sends them back whole with `UpdateSpace`, so leaving the Council row out would delete it.
const SPACE_MODELS: &str = "models";
/// The answer when the whole of it is what the client cannot read.
const NOT_SENT: &str = "This app can't show councils; update it to see them";

/// The ids of every council member's session, archived or not. The host adds each as it seats
/// it, before any answer can name it, and every connection reads them.
#[derive(Clone, Debug, Default)]
pub struct CouncilMembers(Arc<RwLock<HashSet<String>>>);
impl CouncilMembers {
    pub(crate) fn new(ids: HashSet<String>) -> Self {
        Self(Arc::new(RwLock::new(ids)))
    }
    pub(crate) fn add(&self, id: &str) {
        let mut ids = self.0.write().unwrap_or_else(|e| e.into_inner());
        ids.insert(id.to_owned());
    }
    pub fn ids(&self) -> RwLockReadGuard<'_, HashSet<String>> {
        self.0.read().unwrap_or_else(|e| e.into_inner())
    }
}

/// Takes out of an answer what a client that does not list `councils` cannot read, and what
/// names a member. An answer that is itself such a thing is refused.
pub fn leave_out_councils(answer: &mut Value, members: &HashSet<String>) -> Result<(), String> {
    if unreadable(answer) {
        return Err(NOT_SENT.into());
    }
    leave_out_within(answer, members);
    leave_members_out_of_the_archived_count(answer);
    Ok(())
}

/// A snapshot's count of archived sessions, less the members among them.
fn leave_members_out_of_the_archived_count(answer: &mut Value) {
    let Some(fields) = answer.as_object_mut() else {
        return;
    };
    let members = fields.remove(ARCHIVED_MEMBERS).and_then(|n| n.as_u64());
    if let (Some(members), Some(archived)) = (members, fields.get_mut(ARCHIVED_SESSIONS))
        && let Some(count) = archived.as_u64()
    {
        *archived = count.saturating_sub(members).into();
    }
}

/// A `messages` or `activity` read, whose page a client takes as the end of the history when it
/// is shorter than its limit.
pub(crate) struct Paged {
    read: Command,
    limit: usize,
    /// Messages come oldest first, activity newest first.
    oldest_first: bool,
}
impl Paged {
    pub(crate) fn of(command: &Command) -> Option<Self> {
        let (limit, oldest_first) = match command {
            Command::Messages { limit, .. } => (*limit, true),
            Command::Activity { limit, .. } => (*limit, false),
            _ => return None,
        };
        let read = command.clone();
        Some(Self {
            read,
            limit,
            oldest_first,
        })
    }
    /// The same read, of the entries before `sequence`.
    fn before(&self, sequence: i64) -> Command {
        let mut read = self.read.clone();
        if let Command::Messages { before, .. } | Command::Activity { before, .. } = &mut read {
            *before = Some(sequence);
        }
        read
    }
    /// `page` with what names a member left out, filled to the limit from further back with
    /// `ask`, so that a short page still means the history ended there.
    pub(crate) fn fill(
        &self,
        page: Value,
        members: &HashSet<String>,
        mut ask: impl FnMut(Command) -> Result<Value, String>,
    ) -> Result<Value, String> {
        if !page.is_array() {
            let mut answer = page;
            return leave_out_councils(&mut answer, members).map(|()| answer);
        }
        let mut read = page;
        let mut kept = vec![];
        loop {
            let entries = read.as_array().map_or(0, Vec::len);
            let oldest = (read.as_array().into_iter().flatten())
                .filter_map(|entry| entry["sequence"].as_i64())
                .min();
            leave_out_councils(&mut read, members)?;
            if let Value::Array(entries) = read {
                // Messages come oldest first; activity is the other read.
                let activity = !self.oldest_first;
                kept.extend(
                    (entries.into_iter())
                        .filter(|entry| !(activity && activity_names_member(entry, members))),
                );
            }
            match oldest {
                Some(oldest) if entries >= self.limit && kept.len() < self.limit => {
                    read = ask(self.before(oldest))?;
                }
                _ => break,
            }
        }
        kept.sort_by_key(|entry| std::cmp::Reverse(entry["sequence"].as_i64()));
        kept.truncate(self.limit);
        if self.oldest_first {
            kept.reverse();
        }
        Ok(Value::Array(kept))
    }
}

/// The sessions of a `steps` event the client may be told of; none leaves the event out.
pub fn steps_to_tell(sessions: &[String], members: &HashSet<String>) -> Vec<String> {
    (sessions.iter())
        .filter(|id| !members.contains(*id))
        .cloned()
        .collect()
}

/// Puts `saved`'s Council row into `rows`, which a client that was not sent it saves without it.
pub(crate) fn keep_council_row(rows: &mut Vec<JobRow>, saved: &[JobRow]) {
    rows.retain(|row| row.job != Job::Council);
    rows.extend(saved.iter().filter(|row| row.job == Job::Council).cloned());
}

fn leave_out_within(value: &mut Value, members: &HashSet<String>) {
    match value {
        Value::Array(items) => {
            items.retain(|item| !unreadable(item) && !names_member(item, members));
            for item in items {
                leave_out_within(item, members);
            }
        }
        Value::Object(fields) => {
            fields
                .retain(|key, _| !members.contains(key) && !COUNCIL_FIELDS.contains(&key.as_str()));
            for (key, field) in fields.iter_mut() {
                let space_models = key == SPACE_MODELS && field.is_object();
                if key != INBOX && !space_models {
                    leave_out_within(field, members);
                }
            }
        }
        _ => {}
    }
}

/// A member's session, the Council row or a method skill, in any answer's shape.
fn unreadable(item: &Value) -> bool {
    item["role"] == "council_member"
        || item["job"]["kind"] == "council"
        || Skill::deserialize(&item["skill"]).is_ok_and(Skill::is_method)
}

/// A member's id, or an entry that names one where an entry names a session: a member's session,
/// runtime or files, or a message to or from one. Free text, such as a brief, a message's body
/// or a note's detail, never counts.
fn names_member(item: &Value, members: &HashSet<String>) -> bool {
    match item {
        Value::String(id) => members.contains(id),
        _ => (SESSION_FIELDS.iter())
            .any(|field| (item[*field].as_str()).is_some_and(|id| members.contains(id))),
    }
}

/// An activity entry whose detail names a member among its parts, such as the coordinator's
/// instruction to one.
fn activity_names_member(entry: &Value, members: &HashSet<String>) -> bool {
    (entry["detail"].as_str()).is_some_and(|detail| {
        detail
            .split(DETAIL_PARTS)
            .any(|part| members.contains(part))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn members() -> HashSet<String> {
        HashSet::from(["member-1".to_owned()])
    }

    #[test]
    fn what_names_a_member_is_left_out_and_the_inbox_is_kept() {
        let mut answer = json!({
            "sessions": [{"id": "c", "role": "project_orchestrator"}, {"id": "member-1", "role": "council_member"}],
            "runtimes": [{"session_id": "c"}, {"session_id": "member-1"}],
            "message_revisions": {"c": 1, "member-1": 2},
            "session_order": ["c", "member-1"],
            "messages": [{"sender": "member-1", "recipient": "c"}, {"sender": null, "recipient": "member-1"}, {"sender": "c", "recipient": "i"}],
            "tickets": [{"id": "t", "agents": ["i", "member-1"], "councils": [{"members": [{"session_id": "member-1"}]}], "method_runs": [], "attempts": []},
                // Free text that quotes a member's id names no session.
                {"id": "u", "brief": "Ask member-1 again", "agents": []}],
            "attention": [{"session_id": "member-1", "operation_id": "leftover-process:member-1"}],
            "councils": [],
            "archived_sessions": 3,
            "archived_council_members": 2,
            // A note's detail is free text: quoting a member's id keeps it, and its count.
            "workspace_notes": [{"note": "alert", "detail": "Check member-1"}],
        });
        leave_out_councils(&mut answer, &members()).unwrap();
        assert_eq!(
            answer,
            json!({
                "sessions": [{"id": "c", "role": "project_orchestrator"}],
                "runtimes": [{"session_id": "c"}],
                "message_revisions": {"c": 1},
                "session_order": ["c"],
                "messages": [{"sender": "c", "recipient": "i"}],
                "tickets": [{"id": "t", "agents": ["i"], "attempts": []},
                    {"id": "u", "brief": "Ask member-1 again", "agents": []}],
                "attention": [{"session_id": "member-1", "operation_id": "leftover-process:member-1"}],
                "workspace_notes": [{"note": "alert", "detail": "Check member-1"}],
                "archived_sessions": 1,
            })
        );
    }

    #[test]
    fn the_council_row_and_method_skills_are_left_out() {
        let mut answer = json!({
            "jobs": [{"job": {"kind": "coordinator"}}, {"job": {"kind": "council"}}],
            "models": [{"job": {"kind": "council"}, "value": {"job": {"kind": "council"}}}],
            "skills": [{"skill": "coordinating"}, {"skill": "standard"}, {"skill": "bake-off"}, {"skill": "hill-climb"}],
            "additions": [{"skill": "hill-climb", "text": "x"}, {"text": "y"}],
            "workspace_notes": [{"note": "skill_question", "skill": "bake-off"}, {"note": "skill_question", "skill": "reviewing"}],
            "spaces": [{"id": "s", "models": {"rows": [{"job": {"kind": "council"}}]}}],
        });
        leave_out_councils(&mut answer, &members()).unwrap();
        assert_eq!(
            answer,
            json!({
                "jobs": [{"job": {"kind": "coordinator"}}],
                "models": [],
                "skills": [{"skill": "coordinating"}],
                "additions": [{"text": "y"}],
                // Its count leaves it out as well; see the socket's tests.
                "workspace_notes": [{"note": "skill_question", "skill": "reviewing"}],
                // Read as plain JSON and saved back whole.
                "spaces": [{"id": "s", "models": {"rows": [{"job": {"kind": "council"}}]}}],
            })
        );
    }

    #[test]
    fn a_member_as_the_whole_answer_is_refused() {
        let mut member = json!({"id": "member-1", "role": "council_member"});
        assert_eq!(
            leave_out_councils(&mut member, &members()),
            Err(NOT_SENT.into())
        );
        // An Inbox item in a member's name is answered.
        let mut item = json!({"id": "a", "session_id": "member-1"});
        assert!(leave_out_councils(&mut item, &members()).is_ok());
    }

    /// A page of `history` read as the host reads it: the `limit` entries before `before`,
    /// oldest first for messages and newest first for activity.
    fn page(history: &[Value], read: &Command) -> Value {
        let (Command::Messages { before, limit, .. } | Command::Activity { before, limit, .. }) =
            read
        else {
            unreachable!()
        };
        let before = before.unwrap_or(i64::MAX);
        let mut entries: Vec<Value> = (history.iter().rev())
            .filter(|entry| entry["sequence"].as_i64().unwrap() < before)
            .take(*limit)
            .cloned()
            .collect();
        if matches!(read, Command::Messages { .. }) {
            entries.reverse();
        }
        Value::Array(entries)
    }

    #[test]
    fn a_page_without_members_is_filled_to_its_limit_until_the_history_ends() {
        // Sequences 1 to 10, of which 7 to 10 are from a member, and 5 an instruction to one,
        // which only activity's detail names.
        let history: Vec<Value> = (1..=10)
            .map(|sequence| match sequence {
                5 => json!({"sequence": 5, "session_id": "c",
                    "detail": "Instruction council:t:1:1:member-1 queued"}),
                7.. => {
                    json!({"sequence": sequence, "sender": "member-1", "session_id": "member-1"})
                }
                _ => json!({"sequence": sequence, "sender": "c", "session_id": "c"}),
            })
            .collect();
        let sequences = |page: &Value| -> Vec<i64> {
            (page.as_array().unwrap().iter())
                .map(|entry| entry["sequence"].as_i64().unwrap())
                .collect()
        };
        let messages = |before| Command::Messages {
            session_id: "c".into(),
            before,
            limit: 4,
        };
        let activity = |before| Command::Activity {
            project_id: "p".into(),
            before,
            limit: 4,
        };
        let read = |command: Command| {
            let paged = Paged::of(&command).unwrap();
            let first = page(&history, &command);
            (paged.fill(first, &members(), |more| Ok(page(&history, &more)))).unwrap()
        };
        // A full page while there is more, then a short one where the history ends.
        assert_eq!(sequences(&read(messages(None))), [3, 4, 5, 6]);
        assert_eq!(sequences(&read(messages(Some(3)))), [1, 2]);
        assert_eq!(sequences(&read(activity(None))), [6, 4, 3, 2]);
        assert_eq!(sequences(&read(activity(Some(2)))), [1]);
    }

    #[test]
    fn a_save_without_the_council_row_keeps_the_saved_one() {
        let row = |job| JobRow {
            job,
            main: workspace_core::Line {
                first: workspace_core::ModelProfile {
                    provider: workspace_core::Provider::Claude,
                    model: "opus".into(),
                    effort: "high".into(),
                },
                then: Default::default(),
            },
            small: None,
        };
        let (council, coordinator) = (row(Job::Council), row(Job::Coordinator));
        let mut sent = vec![coordinator.clone()];
        keep_council_row(&mut sent, &[coordinator.clone(), council.clone()]);
        assert_eq!(sent, [coordinator.clone(), council]);
        // Nothing saved, nothing kept.
        let mut sent = vec![coordinator.clone()];
        keep_council_row(&mut sent, &[]);
        assert_eq!(sent, [coordinator]);
    }
}
