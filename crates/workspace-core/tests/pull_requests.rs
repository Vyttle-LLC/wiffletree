use serde_json::json;
use workspace_core::*;

fn pull_request() -> PullRequest {
    PullRequest {
        number: 142,
        url: "https://github.com/o/r/pull/142".into(),
        state: PrState::Open,
        draft: false,
        base: "main".into(),
        head: "9e03c1b7".into(),
        merge_state: MergeState::HasHooks,
        checks: CheckState::Failure,
        unresolved_threads: 1,
        comments: CommentCursors {
            issue: Some(7),
            review: None,
            inline: Some(3),
        },
        merge_commit: None,
        merged_by_host: None,
        in_merge_queue: false,
        queue_removal: None,
    }
}

#[test]
fn a_pull_request_round_trips_in_snake_case() {
    let pr = pull_request();
    let value = serde_json::to_value(&pr).unwrap();
    assert_eq!(value["state"], "open");
    assert_eq!(value["merge_state"], "has_hooks");
    assert_eq!(value["checks"], "failure");
    assert_eq!(serde_json::from_value::<PullRequest>(value).unwrap(), pr);
}

#[test]
fn an_unknown_merge_state_decodes_as_unknown() {
    let mut value = serde_json::to_value(pull_request()).unwrap();
    value["merge_state"] = json!("queued_for_something_new");
    let pr: PullRequest = serde_json::from_value(value).unwrap();
    assert_eq!(pr.merge_state, MergeState::Unknown);
}

#[test]
fn changes_name_what_moved() {
    let old = pull_request();
    let mut new = old.clone();
    new.head = "3daf610aa".into();
    new.checks = CheckState::Success;
    assert_eq!(
        PullRequest::changes(Some(&old), &new),
        "new head 3daf610, checks success"
    );
    assert_eq!(PullRequest::changes(None, &old), "found, open");
    let mut queued = old.clone();
    queued.in_merge_queue = true;
    assert_eq!(
        PullRequest::changes(Some(&old), &queued),
        "in the merge queue"
    );
    assert_eq!(
        PullRequest::changes(Some(&queued), &old),
        "out of the merge queue"
    );
}

#[test]
fn a_snapshot_stored_before_pull_request_checks_decodes() {
    let snapshot: Snapshot = serde_json::from_value(json!({
        "projects":[],"repositories":[],"sessions":[],"attention":[]
    }))
    .unwrap();
    assert!(snapshot.pull_request_checks.is_empty());
    // An older host says nothing of reads, which is not that nothing is watched.
    assert_eq!(snapshot.pull_requests_watched, None);
    assert_eq!(snapshot.pull_request_reads, None);
    assert_eq!(snapshot.pull_requests_another_open, None);
    assert_eq!(snapshot.pull_requests_unwatched, None);
    assert_eq!(snapshot.pull_request_answers, None);
    let read = PullRequestRead {
        found: None,
        read_at: 5,
        merge_state_known: false,
    };
    assert_eq!(
        serde_json::to_value(read).unwrap(),
        json!({"found": null, "read_at": 5, "merge_state_known": false})
    );
}

#[test]
fn only_the_hosts_own_ids_are_host_notices() {
    assert_eq!(
        host_notice("pr:t:merged:141"),
        Some("Wiffletree PR watcher")
    );
    for id in [
        "verification:t:1:outcome",
        "verification:t:1:2",
        "worktree-kept:t:1",
        "migration:s",
    ] {
        assert_eq!(host_notice(id), Some("Wiffletree"), "{id}");
    }
    for id in ["timer:s:1", "answer:a", "output:r", "xpr:t", "m1"] {
        assert_eq!(host_notice(id), None, "{id}");
    }
}

#[test]
fn a_mark_is_stored_with_names_that_stay_and_a_ticket_without_one_has_none() {
    let mut word: MergeWord = serde_json::from_value(json!({"id": "w", "kind": "held",
        "number": 4, "head": "h", "base": "main", "reason": "It waits", "at": 1}))
    .unwrap();
    word.lifts = vec![
        Lift::Merged("o/r#3".into()),
        Lift::Recheck {
            ticket: "t".into(),
            after_cycle: 2,
            contains: Some("c".into()),
        },
    ];
    assert!(word.look(Cause::Head("i".into()), 5));
    assert!(!word.look(Cause::Head("i".into()), 6));
    assert!(word.look(Cause::Lifted(0), 7));
    assert_eq!(
        serde_json::to_value(&word).unwrap(),
        json!({"id": "w", "kind": "held", "number": 4, "head": "h", "base": "main",
            "reason": "It waits", "at": 1,
            "lifts": [{"merged": "o/r#3"},
                {"recheck": {"ticket": "t", "after_cycle": 2, "contains": "c"}}],
            "look_again": [{"n": 1, "cause": {"head": "i"}, "at": 5},
                {"n": 2, "cause": {"lifted": 0}, "at": 7}]})
    );
    assert_eq!(word.changes(), "o/r#3 merged; its head moved from h to i");
    let ticket: Ticket = serde_json::from_value(json!({"id": "t", "project_id": "p",
        "coordinator_id": "c", "repository_id": "r", "title": "T", "brief": "", "worktree": "",
        "branch": "", "state": "planned"}))
    .unwrap();
    let stored = serde_json::to_value(&ticket).unwrap();
    for field in ["merge_word", "word_head", "pushed_cycle"] {
        assert!(stored.get(field).is_none(), "{field}");
    }
}
