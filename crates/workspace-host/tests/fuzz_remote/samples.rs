//! A valid value of every `Command`, found from what serde says is missing, so a new command is
//! fuzzed as soon as it exists.
use crate::fuzz_support::sandbox;
use serde_json::{Value, json};
use workspace_core::*;

/// Every command's `type`, as serde lists them.
pub fn tags() -> Vec<String> {
    let error = serde_json::from_value::<Command>(json!({"type": "\u{1}"}))
        .unwrap_err()
        .to_string();
    let listed = error.split("expected one of ").nth(1).expect("a list");
    listed
        .split('`')
        .skip(1)
        .step_by(2)
        .map(String::from)
        .collect()
}

/// A value for a field by its name, where a generic one would not do.
fn named(field: &str, ids: &Ids) -> Vec<Value> {
    let folder = sandbox().home.to_string_lossy().into_owned();
    let issue = json!({"id": "TID-1", "title": "T", "state": "todo", "author": "a", "created": "2026-11-28T00:00:00Z"});
    let space = json!({"id": ids.space, "name": "S", "storage": {"repository": {"kind": "local", "id": "l"}, "folder": "s"}});
    match field {
        "session_id" | "recipient" | "coordinator_id" | "parent_id" => vec![json!(ids.session)],
        "project_id" => vec![json!(ids.project)],
        "space_id" => vec![json!(ids.space)],
        "project_ids" => vec![json!([ids.project])],
        "thread_id" => vec![json!(ids.session)],
        "path" | "from" | "folder" => vec![json!(folder)],
        "paths" | "folders" | "roots" | "bases" => vec![json!([folder])],
        "references" => vec![json!(["~/.ssh/id_ed25519", "a.txt"])],
        "timezone" => vec![json!("Europe/Berlin")],
        "bytes" => vec![json!("YWJj")],
        "profile" => vec![json!({"provider": "claude", "model": "opus", "effort": "medium"})],
        "provider" => vec![json!("claude")],
        "role" => vec![json!("implementer")],
        "status" => vec![json!("ready")],
        "skill" => vec![json!("implementing")],
        "repository" => vec![json!("owner/name")],
        "input" => vec![
            json!({"session_id": ids.session, "kind": "decision", "title": "t", "changed": "c", "why": "w", "state": "s"}),
        ],
        "selection" => vec![json!({"revision": 1})],
        "attached" => vec![json!({"kind": "issues"})],
        "scope" => vec![json!({"layer": "workspace"})],
        "values" => vec![json!({"behaviors": {}, "additions": ""})],
        "ruling" => vec![json!({"ruling": "uphold_existing"})],
        "issue" => vec![json!({"title": "t"}), issue],
        "space" => vec![space],
        // Room for a whole file, so a reply that should not carry one can.
        "max_bytes" => vec![json!(1 << 20)],
        "key" => vec![json!("k")],
        "kind" => vec![json!("cli"), json!("mcp")],
        "permission" => vec![json!("off")],
        "with" => vec![json!("repository")],
        "settle" => vec![json!("keep_this_machines")],
        "when" => vec![json!("idle")],
        "level" => vec![json!("view_only")],
        "state" => vec![json!("todo")],
        "id" => vec![json!("TID-1"), json!("x")],
        "verification" => vec![serde_json::to_value(VerificationSettings::default()).unwrap()],
        "disk" => vec![serde_json::to_value(DiskSettings::default()).unwrap()],
        "keeper" => vec![serde_json::to_value(KeeperSettings::default()).unwrap()],
        "fix" => vec![
            json!({"kind": "decision", "title": "t", "repository": "r", "reference": "f", "changed": "c", "why": "w", "state": "s"}),
        ],
        "recipe" => vec![
            json!({"id": "j", "name": "J", "space_id": ids.space, "prompt": "p", "schedule": {"cron": "0 9 * * *", "timezone": "Europe/Berlin"}, "enabled": false}),
        ],
        "settings" => vec![json!({"rows": [], "reviews": {}})],
        _ => vec![],
    }
}

/// The ids of what the fuzzed host holds.
#[derive(Clone, Debug, Default)]
pub struct Ids {
    pub project: String,
    pub session: String,
    pub space: String,
}

/// A value of the command tagged `tag` that the host parses, or what stopped the search.
pub fn sample(tag: &str, ids: &Ids) -> Result<Value, String> {
    let generic = || {
        vec![
            json!("x"),
            json!(1),
            json!(true),
            json!([]),
            json!({}),
            json!(["x"]),
            json!(null),
        ]
    };
    let mut command = json!({ "type": tag });
    // A proof may be left out, so it is never missing. This one is wrong, as every other is.
    if tag.ends_with("_enroll") {
        command["proof"] = json!(crate::remote_support::base64(&[7; 32]));
    }
    let mut error = match serde_json::from_value::<Command>(command.clone()) {
        Ok(_) => return Ok(command),
        Err(error) => error.to_string(),
    };
    for _ in 0..16 {
        let missing = missing_field(&error)
            .ok_or_else(|| format!("{tag}: {error}"))?
            .to_owned();
        let mut tried = vec![];
        let found = named(&missing, ids)
            .into_iter()
            .chain(generic())
            .find_map(|value| {
                let mut next = command.clone();
                next[&missing] = value.clone();
                match serde_json::from_value::<Command>(next.clone()) {
                    Ok(_) => Some((next, None)),
                    Err(error) => {
                        let error = error.to_string();
                        // Another of the command's own fields is missing, so this one was taken.
                        let other = missing_field(&error).is_some()
                            && (!value.is_object() || is_whole(&command, &missing, &value));
                        tried.push(format!("{value}: {error}"));
                        other.then_some((next, Some(error)))
                    }
                }
            });
        match found {
            Some((next, None)) => return Ok(next),
            Some((next, Some(next_error))) => (command, error) = (next, next_error),
            None => return Err(format!("{tag}.{missing}: {tried:#?}")),
        }
    }
    Err(format!("{tag}: {error}"))
}
fn missing_field(error: &str) -> Option<&str> {
    error.strip_prefix("missing field `")?.split('`').next()
}
/// Whether `value` lacks no field of its own: the field still missing once `command` has it is
/// missing all the same when `value` is given a field of that name.
fn is_whole(command: &Value, field: &str, value: &Value) -> bool {
    let error = |value: &Value| {
        let mut with = command.clone();
        with[field] = value.clone();
        serde_json::from_value::<Command>(with)
            .err()
            .map(|e| e.to_string())
    };
    let before = error(value);
    let mut padded = value.clone();
    if let Some(missing) = before.as_deref().and_then(missing_field) {
        padded[missing] = json!("x");
    }
    before == error(&padded)
}

#[test]
fn every_command_has_a_sample() {
    let ids = Ids {
        project: "p".into(),
        session: "s".into(),
        space: "s".into(),
    };
    let tags = tags();
    assert!(tags.len() > 150, "{}", tags.len());
    let unknown: Vec<String> = tags
        .iter()
        .filter_map(|tag| sample(tag, &ids).err())
        .collect();
    assert!(
        unknown.is_empty(),
        "Add a value for these fields to `named`:\n{}",
        unknown.join("\n")
    );
}
