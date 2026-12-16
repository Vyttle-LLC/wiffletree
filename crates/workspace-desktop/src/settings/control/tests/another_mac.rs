//! This Mac's app showing another Mac that requires Face ID, as a paired device with no key: what
//! it asks by itself is refused quietly and once, and a click's refusal is shown once.
use super::*;
use crate::{HostChoice, Hosts, Intent, Page, Workspace, bridge::Bridge};
use gpui_component::WindowExt as _;

/// What a host that requires Face ID answers a device that has no key.
const REFUSED: &str = "Studio Mac needs Face ID for this, and this device isn't set up for it. Set it up on Studio Mac";

/// The main window over another Mac, which is this Mac's host reached as a paired device.
struct Away<'a> {
    mac: Mac,
    bridge: Bridge,
    workspace: Entity<Workspace>,
    cx: &'a mut VisualTestContext,
    _laptop: Phone,
    _home: tempfile::TempDir,
}
impl<'a> Away<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let mut mac = Mac::start_with(|host| {
            let project = host.create_project("Tide alerts").unwrap();
            host.set_live(&project.id, false).unwrap();
        });
        let laptop = mac.paired("MacBook Air");
        ready(&mac, "iPhone");
        require(&mac, true);
        // A coordinator that a context could be measured for.
        mac.restart(|mac| {
            mac.sql("UPDATE sessions SET data = json_set(data, '$.status', 'paused')");
            mac.sql(
                "INSERT OR REPLACE INTO runtimes (session_id, data)
                 SELECT id, json_object('session_id', id) FROM sessions
                 WHERE id NOT IN (SELECT session_id FROM runtimes)",
            );
            mac.sql("UPDATE runtimes SET data = json_set(data, '$.provider_session_id', 'made-up', '$.directory', '/tmp')");
        });
        let home = tempfile::tempdir().unwrap();
        let bridge = mac.bridge_of(&laptop);
        // Selected before there is a window: shown as this Mac's own, that host would be asked to
        // measure the made-up session, and would.
        set_up(&mac, home.path(), cx);
        cx.update(|cx| {
            let hosts = cx.global_mut::<Hosts>();
            hosts.remotes[0].bridge = bridge.clone();
            hosts.select(HostChoice::Remote("away".into()));
        });
        let (shell, cx) = crate::terminal_access::tests::host_window(cx);
        until("the other Mac's workspace", cx, |cx| {
            cx.update(|_, cx| {
                let workspace = shell.read(cx).workspace.read(cx);
                workspace.bridge.remote().is_some() && workspace.shared.selected_session().is_some()
            })
        });
        let workspace = cx.update(|_, cx| shell.read(cx).workspace.clone());
        Self {
            mac,
            bridge,
            workspace,
            cx,
            _laptop: laptop,
            _home: home,
        }
    }
    /// Lets what was asked be answered, and what follows from that.
    fn settle(&mut self) {
        for _ in 0..12 {
            self.cx.run_until_parked();
            draw(self.cx);
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    fn toasts(&mut self) -> usize {
        self.cx.update(|window, cx| window.notifications(cx).len())
    }
    fn do_in(
        &mut self,
        act: impl FnOnce(&mut Workspace, &mut gpui::Window, &mut gpui::Context<Workspace>),
    ) {
        let workspace = self.workspace.clone();
        self.cx
            .update(|window, cx| workspace.update(cx, |view, cx| act(view, window, cx)));
        self.settle();
    }
    /// What the app sent of a kind: it is refused there, no toast says so, and it is not sent
    /// again and again.
    fn assert_quiet(&mut self, what: &str, is: impl Fn(&Command) -> bool) {
        let sent = self.bridge.sent(&is);
        assert!(sent > 0, "{what} was not sent");
        assert_eq!(self.toasts(), 0, "{what}");
        self.settle();
        for _ in 0..3 {
            self.cx.executor().advance_clock(Duration::from_secs(5));
            self.settle();
        }
        let after = self.bridge.sent(&is);
        assert!(
            after <= sent + 1,
            "{what} was sent {sent} times, and then {after}"
        );
        assert_eq!(self.toasts(), 0, "{what}");
    }
}

#[gpui::test]
fn what_the_app_sends_by_itself_is_refused_quietly_and_not_tried_for_ever(cx: &mut TestAppContext) {
    let mut away = Away::new(cx);
    away.settle();
    assert_eq!(away.toasts(), 0, "what opening the window sends");
    assert_eq!(
        away.bridge.ask_now(ask::refresh_codex_quota()),
        Err(REFUSED.into())
    );
    away.do_in(|view, window, cx| view.refresh_quota(false, window, cx));
    assert!(
        !away
            .cx
            .update(|_, cx| away.workspace.read(cx).shared.quota_pending)
    );
    away.assert_quiet("quota", |c| matches!(c, Command::RefreshCodexQuota));

    assert!(away.bridge.ask_now(ask::refresh_repositories()).is_err());
    away.do_in(|view, window, cx| view.refresh_repositories(true, window, cx));
    away.assert_quiet("repositories", |c| {
        matches!(c, Command::RefreshRepositories)
    });

    let id = IssueId::parse("TIDE-1").unwrap();
    assert_eq!(
        away.bridge.ask_now(ask::mark_issue_read(id.clone())),
        Err(REFUSED.into())
    );
    away.do_in(|view, window, cx| view.handle(&Intent::OpenIssue(id), window, cx));
    away.assert_quiet("issue read", |c| matches!(c, Command::MarkIssueRead { .. }));

    let job = workspace_core::job::JobKey::built_in("made-up");
    assert_eq!(
        away.bridge.ask_now(ask::see_job_runs(job.clone())),
        Err(REFUSED.into())
    );
    away.do_in(|view, window, cx| {
        (view.assistant).update(cx, |assistant, cx| {
            assistant.open_job(Some(job), window, cx)
        })
    });
    away.assert_quiet("job runs", |c| matches!(c, Command::SeeJobRuns { .. }));

    away.do_in(|view, window, cx| {
        (view.models).update(cx, |models, cx| models.refresh_models(window, cx))
    });
    away.assert_quiet("providers", |c| {
        matches!(c, Command::InspectProvider { .. })
    });

    away.do_in(|view, window, cx| {
        (view.contexts).update(cx, |contexts, cx| contexts.refresh(window, cx))
    });
    away.assert_quiet("context", |c| matches!(c, Command::MeasureContext { .. }));

    let space = away.mac.ask(ask::snapshot()).spaces[0].id.clone();
    assert_eq!(
        away.bridge.ask_now(ask::space_storage(space.clone())),
        Err(REFUSED.into())
    );
    assert_eq!(
        away.bridge.ask_now(ask::issue_people(space.clone())),
        Err(REFUSED.into())
    );
    let open = space.clone();
    away.do_in(|view, window, cx| view.handle(&Intent::OpenSpace(open), window, cx));
    away.assert_quiet("storage", |c| matches!(c, Command::SpaceStorage { .. }));

    away.do_in(|view, window, cx| view.open_page(Page::Boards, window, cx));
    away.assert_quiet("boards", |c| matches!(c, Command::Boards));
    let board: workspace_core::board::BoardOutput = serde_json::from_value(serde_json::json!({
        "id": "b", "title": "Tides", "space_id": space, "file": "tides.md", "folder": "/tmp/none",
        "updated_at": 1, "keeping": "private",
    }))
    .unwrap();
    away.do_in(|view, window, cx| {
        (view.boards).update(cx, |boards, cx| boards.open_output(board, window, cx))
    });
    away.assert_quiet("versions", |c| matches!(c, Command::BoardVersions { .. }));
}

/// The people an issue's page asks for, which only an issue with a tracker here has.
#[gpui::test]
fn an_issue_s_people_are_refused_quietly(cx: &mut TestAppContext) {
    let mut away = Away::new(cx);
    away.settle();
    let space = away.mac.ask(ask::snapshot()).spaces[0].id.clone();
    let tracker: IssueTracker = serde_json::from_value(serde_json::json!({
        "space_id": space, "tracker": "made-up", "prefix": "TIDE", "local": true, "login": null,
        "issues": 1, "open": 1, "waiting": 0, "paused": 0, "synced_at": null, "error": null,
    }))
    .unwrap();
    let id = IssueId::parse("TIDE-1").unwrap();
    away.do_in(|view, window, cx| {
        view.amend_snapshot(|snapshot| snapshot.issue_trackers.push(tracker));
        view.share(window, cx);
        view.handle(&Intent::OpenIssue(id), window, cx);
    });
    away.assert_quiet("people", |c| matches!(c, Command::IssuePeople { .. }));
}

#[gpui::test]
fn a_click_that_is_refused_shows_one_message_and_keeps_the_words(cx: &mut TestAppContext) {
    let mut away = Away::new(cx);
    away.settle();
    assert_eq!(away.toasts(), 0);
    // What a person asks for again, in place of what the app asks by itself.
    away.do_in(|view, window, cx| view.handle(&Intent::RefreshQuotas, window, cx));
    assert_eq!(away.toasts(), 1);
    away.cx.update(|window, cx| window.clear_notifications(cx));
    away.settle();

    let before = away.bridge.sent(|c| matches!(c, Command::Send { .. }));
    away.do_in(|view, window, cx| {
        view.conversation.update(cx, |conversation, cx| {
            conversation.send_for_test("Both, under the tide table.", window, cx)
        })
    });
    assert_eq!(away.toasts(), 1, "one message");
    let sent = |away: &Away| away.bridge.sent(|c| matches!(c, Command::Send { .. }));
    assert_eq!(sent(&away), before + 1);
    let kept = away
        .cx
        .update(|_, cx| away.workspace.read(cx).conversation.read(cx).typed(cx));
    assert_eq!(kept, "Both, under the tide table.");
    away.settle();
    assert_eq!(
        (away.toasts(), sent(&away)),
        (1, before + 1),
        "nothing tries again"
    );
}

#[gpui::test]
fn settings_shows_nothing_of_another_mac_s_face_id(cx: &mut TestAppContext) {
    let mut away = Away::new(cx);
    away.cx
        .simulate_resize(gpui::size(gpui::px(1200.), gpui::px(6000.)));
    away.cx.update(|_, cx| Settings::open_at_face_id(cx));
    away.settle();
    for part in [
        "control-required-card",
        "control-column",
        "control-not-allowed",
    ] {
        assert!(!shows(part, away.cx), "{part}");
    }
    let view = away.cx.update(|_, cx| Settings::shown(cx)).unwrap();
    view.update(away.cx, |view, cx| {
        view.refresh_control(cx);
        view.control.sheet = Some(Sheet::StillOff(Default::default()));
        cx.notify();
    });
    away.settle();
    assert!(!shows("control-sheet", away.cx));
    let of_control = |c: &Command| c.is_control_access();
    assert_eq!(away.bridge.sent(of_control), 0, "it is not even asked");
}
