//! A paired app that does not list `councils`, as v0.27.0's doesn't, reading a host with a
//! council on a ticket, the Council row and a method skill's rules: every answer decodes with
//! v0.27.0's types and names no member, the Inbox keeps a member's note, and its saves keep the
//! Council row. One that lists `councils` gets everything.
mod common;
mod remote_support;
#[path = "older_clients/v0_27_0.rs"]
mod v0_27_0;

use common::git;
use remote_support::{Connection, Studio};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::Path;
use workspace_core::pairing::KeyPair;
use workspace_core::*;
use workspace_host::Host;

/// A host whose ticket has a council of three members, one of which left a process running,
/// with the Council row on this Mac and in the Space, and rules on the Standard method.
struct Council {
    studio: Studio,
    device: KeyPair,
    members: Vec<String>,
    coordinator: String,
    implementer: String,
    project: String,
    ticket: String,
    space: SpaceId,
}
impl Council {
    fn new() -> Self {
        remote_support::no_providers();
        let data = tempfile::tempdir().unwrap();
        let repository = data.path().join("web");
        std::fs::create_dir_all(&repository).unwrap();
        git(&repository, &["init", "-q", "-b", "main"]);
        git(
            &repository,
            &["commit", "-q", "--allow-empty", "-m", "Base"],
        );
        let mut host = Host::open_set_up(data.path()).unwrap();
        host.set_workspaces_dir(data.path().join("workspaces").to_str().unwrap())
            .unwrap();
        let project = host.create_project("Calls").unwrap();
        let coordinator = host.sessions().unwrap().remove(0);
        let repository =
            (host.attach_repository(&project.id, repository.to_str().unwrap(), "main")).unwrap();
        let ticket =
            (host.create_ticket(&coordinator.id, &repository.id, "Page", "Build it")).unwrap();
        let implementer = (host.assign_ticket(
            &ticket.id,
            Role::Implementer,
            Provider::Claude,
            "Build",
            None,
        ))
        .unwrap();
        let worktree = Path::new(&ticket.worktree);
        let mut commits = vec![];
        for file in ["page.txt", "chips.txt"] {
            std::fs::write(worktree.join(file), file).unwrap();
            git(worktree, &["add", file]);
            git(worktree, &["commit", "-q", "-m", file]);
            commits.push(git(worktree, &["rev-parse", "HEAD"]));
        }
        let args = json!({"ticket_id": ticket.id, "council": "Code council", "mode": "compare",
            "subject": {"commits": commits}, "rubric": ["R one"]});
        host.agent_tool(&coordinator.id, "convene_council", args)
            .unwrap();
        let members: Vec<String> = (host.ticket(&ticket.id).unwrap().councils[0].members.iter())
            .filter_map(|member| member.session_id.clone())
            .collect();
        assert!(!members.is_empty());
        let note = format!("leftover-process:n-{}", members[0]);
        (host.request_attention(&members[0], "local", &note, "Process 1 still runs", &[])).unwrap();
        let council_row = (host.model_selection().unwrap().jobs.into_iter())
            .find(|row| row.job == Job::Council)
            .expect("a set-up Mac has the Council row");
        let space = project.space.clone();
        let settings = cascade::SpaceModelSettings {
            rows: vec![council_row],
            ..host.space_model_settings(&space).unwrap()
        };
        host.execute(Command::SetSpaceModels {
            space_id: space.clone(),
            settings,
            keep_council_row: false,
        })
        .unwrap();
        host.execute(Command::SaveSkillRules {
            skill: Skill::Standard,
            rules: "Say which method.".into(),
        })
        .unwrap();
        drop(host);
        let studio = Studio::from(data, 0, coordinator.id.clone());
        studio.on();
        let device = KeyPair::generate().unwrap();
        studio.pair(&device, "Older Mac");
        Self {
            studio,
            device,
            members,
            coordinator: coordinator.id,
            implementer: implementer.id,
            project: project.id,
            ticket: ticket.id,
            space,
        }
    }
    fn connect(&self, capabilities: &[&str]) -> Connection {
        (self.studio.connect_listing(&self.device, capabilities)).unwrap()
    }
    /// Every read an older app makes here that could name a member, the Council row or a
    /// method skill, by name.
    fn reads(&self) -> Vec<(&'static str, Value)> {
        vec![
            ("snapshot", json!({"type": "snapshot"})),
            ("archive", json!({"type": "archive"})),
            (
                "dismiss_model_notes",
                json!({"type": "dismiss_model_notes"}),
            ),
            (
                "space_models",
                json!({"type": "space_models", "space_id": self.space}),
            ),
            (
                "effective_settings",
                json!({"type": "effective_settings", "project_id": self.project}),
            ),
            (
                "effective_settings",
                json!({"type": "effective_settings", "project_id": self.project, "ticket_id": self.ticket}),
            ),
            ("behavior_catalog", json!({"type": "behavior_catalog"})),
            (
                "files",
                json!({"type": "files", "session_id": self.implementer}),
            ),
            ("progress", json!({"type": "progress", "after": 0})),
            (
                "activity",
                json!({"type": "activity", "project_id": self.project, "before": null, "limit": 100}),
            ),
            (
                "messages",
                json!({"type": "messages", "session_id": self.coordinator, "before": null, "limit": 100}),
            ),
            (
                "processes",
                json!({"type": "processes", "session_id": self.coordinator}),
            ),
        ]
    }
    fn names_a_member(&self, text: &str) -> bool {
        self.members
            .iter()
            .any(|member| text.contains(member.as_str()))
    }
}

fn ask(line: &mut Connection, command: Value) -> Value {
    let command: Command = serde_json::from_value(command).unwrap();
    line.call(command).unwrap()
}
/// What v0.27.0 makes of `answer` as `T`.
fn decode<T: DeserializeOwned>(name: &str, answer: &Value) {
    if let Err(error) = serde_json::from_value::<T>(answer.clone()) {
        panic!("v0.27.0 can't read {name}: {error}\n{answer:#}");
    }
}
fn decodes(name: &str, answer: &Value) {
    use v0_27_0::*;
    match name {
        "snapshot" => decode::<Snapshot>(name, answer),
        "archive" => decode::<Archive>(name, answer),
        "dismiss_model_notes" | "set_model_selection" => decode::<ModelSelection>(name, answer),
        "space_models" | "set_space_models" => decode::<SpaceModelSettings>(name, answer),
        "effective_settings" => decode::<EffectiveSettings>(name, answer),
        "behavior_catalog" => decode::<Vec<Behavior>>(name, answer),
        "files" => decode::<Vec<TicketFiles>>(name, answer),
        "set_archived" => decode::<Vec<Session>>(name, answer),
        "set_archived_discarding" => decode::<ArchiveOutcome>(name, answer),
        _ => {}
    }
}
fn has_council_row(rows: &Value) -> bool {
    (rows.as_array().unwrap().iter()).any(|row| row["job"]["kind"] == "council")
}

#[test]
fn an_app_that_does_not_read_councils_reads_every_answer_and_none_names_a_member() {
    let council = Council::new();
    let mut older = council.connect(&["terminal", "control-check"]);
    for (name, command) in council.reads() {
        let mut answer = ask(&mut older, command);
        decodes(name, &answer);
        if name == "snapshot" {
            // The Inbox keeps the note in the member's name, which v0.27.0 heads "Agent".
            let attention = answer["attention"].take();
            assert!(
                council.names_a_member(&attention.to_string()),
                "{attention:#}"
            );
            // A Space's own rows are read as plain JSON and saved back whole by `UpdateSpace`.
            let spaces = answer["spaces"].take();
            assert!(has_council_row(&spaces[0]["models"]["rows"]), "{spaces:#}");
            // Nor the list of council skills.
            assert!(answer.get("councils").is_none());
        }
        let text = answer.to_string();
        assert!(
            !council.names_a_member(&text),
            "{name} names a member: {answer:#}"
        );
        let unreadable = [
            "council_member",
            "council",
            "standard",
            "bake-off",
            "hill-climb",
        ];
        for unreadable in unreadable.map(|value| format!("\"{value}\"")) {
            assert!(
                !text.contains(&unreadable),
                "{name} has {unreadable}: {answer:#}"
            );
        }
    }
    // Archiving and restoring the project's tree, which holds the members.
    let coordinator = council.coordinator.clone();
    for (name, command) in [
        (
            "set_archived",
            json!({"type": "set_archived", "session_id": coordinator, "archived": true}),
        ),
        (
            "set_archived",
            json!({"type": "set_archived", "session_id": coordinator, "archived": false}),
        ),
        (
            "set_archived_discarding",
            json!({"type": "set_archived", "session_id": coordinator, "archived": true, "discard_uncommitted": true}),
        ),
    ] {
        let answer = ask(&mut older, command);
        decodes(name, &answer);
        assert!(
            !council.names_a_member(&answer.to_string()),
            "{name}: {answer:#}"
        );
    }
    // The archived count leaves the archived members out, as the archive does.
    let archived = |line: &mut Connection| {
        ask(line, json!({"type": "snapshot"}))["archived_sessions"]
            .as_u64()
            .unwrap()
    };
    let mut newer = council.connect(&["councils"]);
    let members = council.members.len() as u64;
    assert_eq!(archived(&mut older), archived(&mut newer) - members);
}

#[test]
fn an_app_that_does_not_read_councils_pages_back_through_the_whole_activity() {
    let council = Council::new();
    let project = council.project.clone();
    let activity = |before: Option<i64>, limit| json!({"type": "activity", "project_id": project, "before": before, "limit": limit});
    let mut newer = council.connect(&["councils"]);
    let all = ask(&mut newer, activity(None, 100));
    let expected: Vec<&Value> = (all.as_array().unwrap().iter())
        .filter(|entry| !council.names_a_member(&entry.to_string()))
        .collect();
    assert!(expected.len() < all.as_array().unwrap().len());
    // As v0.27.0 does: "Older" while a page is full, from the oldest entry it was sent.
    let mut older = council.connect(&[]);
    let (mut read, mut before) = (vec![], None);
    loop {
        let page = ask(&mut older, activity(before, 3));
        let page = page.as_array().unwrap().clone();
        before = page.last().map(|entry| entry["sequence"].as_i64().unwrap());
        let full = page.len() == 3;
        read.extend(page);
        if !full {
            break;
        }
    }
    assert_eq!(read.iter().collect::<Vec<_>>(), expected);
}

#[test]
fn an_apps_saves_keep_the_council_row_it_was_not_sent() {
    let council = Council::new();
    let mut older = council.connect(&[]);
    let selection = ask(&mut older, json!({"type": "dismiss_model_notes"}));
    assert!(!has_council_row(&selection["jobs"]));
    let saved = ask(
        &mut older,
        json!({"type": "set_model_selection", "selection": selection}),
    );
    decodes("set_model_selection", &saved);
    let space = json!({"type": "space_models", "space_id": council.space});
    let rows = ask(&mut older, space.clone());
    assert!(!has_council_row(&rows["rows"]));
    let saved = ask(
        &mut older,
        json!({"type": "set_space_models", "space_id": council.space, "settings": rows}),
    );
    decodes("set_space_models", &saved);
    // Both rows are still here, for an app that reads them.
    let mut newer = council.connect(&["councils"]);
    let selection = ask(&mut newer, json!({"type": "dismiss_model_notes"}));
    assert!(has_council_row(&selection["jobs"]));
    let rows = ask(&mut newer, space.clone());
    assert!(has_council_row(&rows["rows"]));
    // Its own save without the row removes it.
    let mut without = selection.clone();
    (without["jobs"].as_array_mut().unwrap()).retain(|row| row["job"]["kind"] != "council");
    let saved = ask(
        &mut newer,
        json!({"type": "set_model_selection", "selection": without}),
    );
    assert!(!has_council_row(&saved["jobs"]));
}

#[test]
fn an_app_that_reads_councils_gets_everything() {
    let council = Council::new();
    let mut newer = council.connect(&["terminal", "control-check", "councils"]);
    let snapshot = ask(&mut newer, json!({"type": "snapshot"}));
    let sessions = snapshot["sessions"].to_string();
    assert!(
        council
            .members
            .iter()
            .all(|member| sessions.contains(member.as_str()))
    );
    assert!(has_council_row(&snapshot["model_selection"]["jobs"]));
    let skills = snapshot["skills"].to_string();
    for method in ["standard", "bake-off", "hill-climb"] {
        assert!(skills.contains(&format!("\"{method}\"")), "{method}");
    }
    assert!(!snapshot["councils"].as_array().unwrap().is_empty());
    assert!(
        !snapshot["tickets"][0]["councils"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let settings = json!({"type": "effective_settings", "project_id": council.project});
    let settings = ask(&mut newer, settings);
    assert!(has_council_row(&settings["models"]));
    assert!(settings["additions"].to_string().contains("standard"));
}
