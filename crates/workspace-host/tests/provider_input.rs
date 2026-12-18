//! A provider finds its whole input on stdin the moment it starts, so a host macOS runs late
//! cannot leave Claude waiting past its 3 s and resuming without a prompt. Kept in its own test
//! binary because it sets the provider environment for the process.
mod common;
use common::until;
use std::time::Duration;
use workspace_core::*;
use workspace_host::Host;

#[test]
fn a_provider_finds_its_whole_input_already_on_stdin_when_it_starts() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    // Together larger than a pipe holds, so only input written before the start can all be
    // waiting. Messages waiting together are delivered in one turn.
    let body = format!("JUST_REPLY WHOLE_INPUT_AT_START {}", "x".repeat(60 * 1024));
    let coordinator = {
        let mut host = Host::open_set_up(home.path()).unwrap();
        let project = host.create_project("Input").unwrap();
        let coordinator = host.sessions().unwrap().remove(0);
        let profile = ModelProfile {
            provider: Provider::Claude,
            model: "opus".into(),
            effort: "medium".into(),
        };
        host.configure_session(&coordinator.id, profile).unwrap();
        for id in ["m1", "m2", "m3"] {
            host.send(id, None, &coordinator.id, &body).unwrap();
        }
        host.set_live(&project.id, true).unwrap();
        coordinator.id
    };
    // SAFETY: this binary has one test and owns its provider environment.
    let _service = unsafe {
        common::ServiceFixture::new(home.path())
            .fake_provider(scratch.path())
            .start()
    };
    let db = rusqlite::Connection::open(home.path().join("workspace.sqlite3")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let finished = || -> Option<(String, Option<String>)> {
        db.query_row(
            "SELECT outcome, json_extract(detail,'$.result.error') FROM provider_runs WHERE session_id=?1 AND finished_at IS NOT NULL",
            [&coordinator],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()
    };
    until("the turn to finish", || finished().is_some());
    let (outcome, error) = finished().unwrap();
    assert_eq!(outcome, "completed", "{error:?}");
}
