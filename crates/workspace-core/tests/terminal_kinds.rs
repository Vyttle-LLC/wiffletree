//! What a client from before a kind of terminal note or event makes of it.
use serde_json::json;
use workspace_core::*;

#[test]
fn a_kind_of_a_later_version_is_read_and_nothing_is_shown() {
    let later = |kind: &str| -> WorkspaceNote {
        let note = json!({"note": "terminal", "id": "n", "device_name": "iPhone",
            "short_id": "01234567", "at": 1, "kind": kind, "network": null,
            "turned_off_by": null, "by_short_id": null});
        serde_json::from_value(note).unwrap()
    };
    let unknown = later("kind_of_a_later_version");
    assert!(!unknown.is_for("any project") && !unknown.needs_you());
    let opened = later("opened");
    assert!(opened.is_for("any project") && opened.needs_you());

    let event = json!({"kind": "terminal", "noted": ["opened", "kind_of_a_later_version"]});
    assert_eq!(
        serde_json::from_value::<EventKind>(event).unwrap(),
        EventKind::Terminal {
            noted: vec![TerminalChangeKind::Opened, TerminalChangeKind::Unknown]
        }
    );
}
