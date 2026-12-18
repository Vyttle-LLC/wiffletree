//! A working agent's live activity: the steps of its current run, fetched as they change, the
//! pieces that draw them, and the status line under the transcript.
use super::*;
use file_links::Linked;
use gpui_component::{button::ButtonVariants, text::TextView};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use ui::{Spinner, icon, mono};
use wording::{clock, counted, duration};

/// Step fetches start no closer together than this, about 30 a second.
pub(super) const STEP_PACE: Duration = Duration::from_millis(33);
/// Snapshot and progress fetches, which redraw the sidebar and the conversation, start no closer
/// together than this, 20 a second: with many agents working the host announces changes many times
/// a second, and the PRD batches display updates at about 20 to 30 a second and shows an agent's
/// event within 100 ms.
pub(super) const REFRESH_PACE: Duration = Duration::from_millis(50);
/// The status line keeps a fixed height, so streaming never moves the transcript.
const STATUS_HEIGHT: f32 = 36.;
const STEP_ROW: f32 = 22.;

/// One session's latest run, as this client has seen it.
#[derive(Clone, Debug, Default)]
pub(super) struct RunActivity {
    pub session_id: String,
    pub run_id: Option<String>,
    pub running: bool,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub revision: u64,
    pub steps: Vec<Step>,
}
impl RunActivity {
    pub(crate) fn new(session_id: &str) -> Self {
        Self {
            session_id: session_id.into(),
            ..Default::default()
        }
    }
    /// Applies a page of changes; a different run replaces the steps shown. Returns whether
    /// anything shown changed, which a page with nothing new leaves alone.
    pub(crate) fn merge(&mut self, page: StepPage) -> bool {
        let mut changed = page.run_id != self.run_id;
        if changed {
            self.steps.clear();
            self.run_id = page.run_id;
        }
        let times = (page.running, page.started_at, page.finished_at);
        changed |= times != (self.running, self.started_at, self.finished_at);
        (self.running, self.started_at, self.finished_at) = times;
        self.revision = self.revision.max(page.revision);
        for step in page.steps {
            match self.steps.iter_mut().find(|s| s.id == step.id) {
                Some(shown) if *shown == step => continue,
                Some(shown) => *shown = step,
                None => self.steps.push(step),
            }
            changed = true;
        }
        self.steps.sort_by_key(|s| s.seq);
        changed
    }
    /// What the status line shows; nothing from a previous run while the next one starts.
    pub(crate) fn status(&self) -> LiveStatus {
        if !self.running {
            return LiveStatus::default();
        }
        let files: BTreeSet<&str> = (self.steps.iter())
            .filter(|s| s.kind == StepKind::FileEdit)
            .flat_map(|s| match s.diffs.as_slice() {
                [] => s.paths.iter().map(String::as_str).collect::<Vec<_>>(),
                diffs => diffs.iter().map(|d| d.path.as_str()).collect(),
            })
            .collect();
        LiveStatus {
            run_id: self.run_id.clone(),
            started_at: self.started_at,
            actions: self.steps.iter().filter(|s| s.kind.is_action()).count(),
            files: files.len(),
            headline: self
                .steps
                .iter()
                .rev()
                .find(|s| s.kind == StepKind::Narration)
                .map(|s| s.title.clone()),
            current: self.steps.last().cloned(),
        }
    }
}

/// The few values the status line draws, copied out once per frame.
#[derive(Clone, Debug, Default)]
pub(super) struct LiveStatus {
    run_id: Option<String>,
    started_at: Option<i64>,
    actions: usize,
    /// Files the run's edits changed, each counted once.
    files: usize,
    headline: Option<String>,
    current: Option<Step>,
}

/// Each narration step's text with its file references linked, made as the step arrives or
/// changes, so drawing it asks the host nothing.
#[derive(Default)]
pub(super) struct LinkedNarration {
    run_id: Option<String>,
    /// By step id, with the revision it was linked at.
    linked: HashMap<String, (u64, Linked)>,
}
impl LinkedNarration {
    pub(crate) fn update<V: 'static>(
        &mut self,
        steps: &[Step],
        bases: &Arc<[PathBuf]>,
        bridge: &Bridge,
        cx: &mut Context<V>,
    ) {
        let run_id = steps.first().map(|s| s.run_id.clone());
        if run_id != self.run_id {
            self.linked.clear();
            self.run_id = run_id;
        }
        for step in steps.iter().filter(|s| s.kind == StepKind::Narration) {
            if self
                .linked
                .get(&step.id)
                .is_some_and(|(at, _)| *at == step.revision)
            {
                continue;
            }
            let id = format!("{}-{}", step.run_id, step.id);
            let text = step.detail.as_deref().unwrap_or(&step.title);
            let linked = Linked::new(&id, text, bases.clone(), bridge);
            self.linked.insert(step.id.clone(), (step.revision, linked));
        }
        file_links::link_when_resolved(self.linked.values().map(|(_, l)| l), bridge, cx);
    }

    pub(crate) fn view(&self, step_id: &str) -> Option<TextView> {
        self.linked.get(step_id).map(|(_, linked)| linked.view())
    }
}

/// At most one step request is in flight; changes during it trigger one more.
#[derive(Default)]
pub(super) struct StepFetch {
    in_flight: bool,
    dirty: bool,
    started: Option<Instant>,
}
impl StepFetch {
    /// Claims the next request and says how long to wait to keep `pace`, or records that
    /// one more is owed when a request is already out.
    pub(crate) fn begin(&mut self, pace: Duration) -> Option<Duration> {
        if self.in_flight {
            self.dirty = true;
            return None;
        }
        let wait = self.started.map_or(Duration::ZERO, |started| {
            pace.saturating_sub(started.elapsed())
        });
        self.in_flight = true;
        self.started = Some(Instant::now() + wait);
        Some(wait)
    }
    /// Ends the request; true when changes arrived meanwhile and another is owed.
    pub(crate) fn finish(&mut self) -> bool {
        self.in_flight = false;
        std::mem::take(&mut self.dirty)
    }
}

/// Waits out the pace, then asks the host and decodes its reply.
pub(super) async fn paced_reply<T: serde::de::DeserializeOwned>(
    bridge: Bridge,
    ask: Ask<T>,
    wait: Duration,
    executor: BackgroundExecutor,
) -> Result<T, String> {
    if !wait.is_zero() {
        executor.timer(wait).await;
    }
    bridge.ask(ask)?.await
}

pub(super) fn kind_icon(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Command => "terminal",
        StepKind::FileEdit => "pencil",
        StepKind::Read => "file-text",
        StepKind::Search => "search",
        StepKind::Plan => "list-checks",
        StepKind::Tool => "wrench",
        StepKind::Narration | StepKind::Thinking => "ellipsis",
    }
}

pub(super) fn state_glyph(state: StepState, p: Palette) -> AnyElement {
    let glyph = |name: &'static str, color: Hsla| icon(name).size(px(13.)).text_color(color);
    match state {
        StepState::Running => Spinner::new().xsmall().color(p.accent).into_any_element(),
        StepState::Succeeded => glyph("check", p.green).into_any_element(),
        StepState::Failed => glyph("close", p.red).into_any_element(),
        StepState::Interrupted => glyph("stop", p.subtle).into_any_element(),
    }
}

/// An edit's lines added and removed over all its files; `None` until its diff is known.
fn edit_counts(step: &Step) -> Option<(u32, u32)> {
    (!step.diffs.is_empty()).then(|| {
        step.diffs
            .iter()
            .fold((0, 0), |(a, r), d| (a + d.added, r + d.removed))
    })
}

/// "+4 −2" in green and red; a side with nothing to count is left out.
pub(super) fn line_counts((added, removed): (u32, u32), p: Palette) -> Div {
    div()
        .flex_none()
        .flex()
        .gap_1()
        .text_size(px(font::META))
        .when(added > 0, |d| {
            d.child(div().text_color(p.green).child(format!("+{added}")))
        })
        .when(removed > 0, |d| {
            d.child(div().text_color(p.red).child(format!("−{removed}")))
        })
}

/// A one-line step: state, kind, title and its note, or "running". An edit shows its counts.
pub(super) fn step_row(step: &Step, p: Palette) -> Div {
    step_line(step, "running".into(), false, p)
}

/// A step as the live conversation shows it: a running one with how long it has run, a failed
/// one in red.
pub(super) fn live_step_row(step: &Step, p: Palette) -> Div {
    let running = format!("running · {}", clock(Some(step.started_at)));
    step_line(step, running, step.state == StepState::Failed, p)
}

/// `red` draws the title and note in the failure color.
fn step_line(step: &Step, running: String, red: bool, p: Palette) -> Div {
    let counts = edit_counts(step).filter(|_| step.state != StepState::Running);
    let note = if step.state == StepState::Running {
        Some(running)
    } else {
        step.note.clone().filter(|_| counts.is_none())
    };
    div()
        .h(px(STEP_ROW))
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_none()
                .w(px(14.))
                .flex()
                .justify_center()
                .child(state_glyph(step.state, p)),
        )
        .child(
            icon(kind_icon(step.kind))
                .size(px(13.))
                .text_color(p.subtle)
                .flex_none(),
        )
        .child(
            mono(step.title.clone(), p)
                .flex_1()
                .text_color(if red { p.red } else { p.text })
                .whitespace_nowrap(),
        )
        .when_some(note, |d, note| {
            d.child(
                div()
                    .flex_none()
                    .text_size(px(font::META))
                    .text_color(if red { p.red } else { p.subtle })
                    .child(note),
            )
        })
        .when_some(counts, |d, counts| d.child(line_counts(counts, p)))
}

/// What the status line says is happening: collapsed, the latest narration, since nothing above
/// shows it; otherwise the current step. An edit names its file with a pencil and its counts,
/// anything else shows its title.
fn happening_now(status: &LiveStatus, collapsed: bool, p: Palette) -> Div {
    let line = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(font::SMALL))
        .text_color(p.subtle)
        .whitespace_nowrap()
        .child("·");
    let step = status.current.as_ref();
    match (status.headline.as_ref().filter(|_| collapsed), step) {
        (Some(headline), _) => line.child(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .child(headline.clone()),
        ),
        (None, Some(step)) if step.kind == StepKind::FileEdit => line
            .child(
                icon(kind_icon(step.kind))
                    .size(px(13.))
                    .text_color(p.subtle)
                    .flex_none(),
            )
            .child(
                mono(step.title.clone(), p)
                    .text_size(px(font::SMALL))
                    .text_color(p.text),
            )
            .when_some(edit_counts(step), |d, counts| {
                d.child(line_counts(counts, p))
            }),
        (None, _) => line.child(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .child(step.map_or("Starting…".to_owned(), |s| s.title.clone())),
        ),
    }
}

/// "Worked 9m 12s · 23 steps", above a finished turn's reply; it opens that turn's history.
pub(super) fn turn_summary(
    summary: &RunSummary,
    p: Palette,
    view: WeakEntity<transcript::Transcript>,
) -> Stateful<Div> {
    let took = summary.finished_at.map_or(String::new(), |finished| {
        format!("Worked {} · ", duration(finished - summary.started_at))
    });
    let run_id = summary.run_id.clone();
    div()
        .id(SharedString::from(format!(
            "turn-summary-{}",
            summary.run_id
        )))
        .ml(px(38.))
        .mb_1()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(font::DETAIL))
        .text_color(p.subtle)
        .cursor_pointer()
        .hover(|style| style.text_color(p.text))
        .child(icon("chevron-right").size(px(12.)))
        .child(format!("{took}{}", counted(summary.actions, "step")))
        .when(summary.failed > 0, |d| {
            d.child(
                div()
                    .text_color(p.red)
                    .child(format!("· {} failed", summary.failed)),
            )
        })
        .on_click(move |_, window, cx| {
            let _ = view.update(cx, |view, cx| view.open_history(run_id.clone(), window, cx));
        })
}

/// The line under the transcript while the selected agent works, in place of its live work
/// when that is collapsed. It opens the turn's history; a reader scrolled up can jump back.
pub(super) fn status_line(
    status: &LiveStatus,
    collapsed: bool,
    following: bool,
    p: Palette,
    view: WeakEntity<transcript::Transcript>,
) -> Stateful<Div> {
    let mut stats = format!(
        "· {} · {}",
        clock(status.started_at),
        counted(status.actions, "step")
    );
    if status.files > 0 {
        stats += &format!(" · {} changed", counted(status.files, "file"));
    }
    let jump = (!following).then(|| {
        let view = view.clone();
        button("live-jump")
            .ghost()
            .xsmall()
            .label("Jump to latest")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = view.update(cx, |view, cx| view.jump_to_latest(cx));
            })
    });
    let toggle = {
        let view = view.clone();
        button("activity-toggle")
            .ghost()
            .xsmall()
            .icon(
                icon(if collapsed {
                    "chevron-right"
                } else {
                    "chevron-down"
                })
                .size(px(14.)),
            )
            .tooltip(if collapsed {
                "Show live work"
            } else {
                "Collapse live work"
            })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = view.update(cx, |view, cx| view.toggle_activity(cx));
            })
    };
    let run_id = status.run_id.clone();
    div()
        .id("activity-status")
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            if let Some(run_id) = run_id.clone() {
                let _ = view.update(cx, |view, cx| view.open_history(run_id, window, cx));
            }
        })
        .w_full()
        .h(px(STATUS_HEIGHT))
        .overflow_hidden()
        .px_3()
        .rounded_xl()
        .border_1()
        .border_color(p.edge.opacity(edge::SOFT))
        .bg(p.surface)
        .flex()
        .items_center()
        .gap_2()
        .child(Spinner::new().xsmall().color(p.accent))
        .child(
            div()
                .flex_none()
                .text_size(px(font::SMALL))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Working"),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(font::DETAIL))
                .text_color(p.subtle)
                .child(stats),
        )
        .child(happening_now(status, collapsed, p))
        .children(jump)
        .child(toggle)
}

#[cfg(test)]
mod tests {
    use super::{REFRESH_PACE, RunActivity, StepFetch, edit_counts};
    use std::time::Duration;
    use workspace_core::{FileDiff, Step, StepKind, StepPage, StepState};

    #[test]
    fn a_burst_of_refreshes_asks_once_now_and_once_more_after_the_pace() {
        let mut fetch = StepFetch::default();
        assert_eq!(fetch.begin(REFRESH_PACE), Some(Duration::ZERO));
        assert_eq!(fetch.begin(REFRESH_PACE), None);
        assert_eq!(fetch.begin(REFRESH_PACE), None);
        assert!(fetch.finish(), "the burst owes one more");
        let wait = fetch.begin(REFRESH_PACE).unwrap();
        assert!(wait > Duration::ZERO && wait <= REFRESH_PACE, "{wait:?}");
        assert!(!fetch.finish());
    }

    fn step(id: &str, seq: u32, kind: StepKind, revision: u64) -> Step {
        Step {
            run_id: "run".into(),
            id: id.into(),
            parent_id: None,
            kind,
            state: StepState::Succeeded,
            title: id.into(),
            note: None,
            detail: None,
            paths: vec![],
            plan: None,
            diffs: vec![],
            omitted: 0,
            seq,
            revision,
            started_at: 0,
            finished_at: None,
        }
    }

    fn page(run: &str, steps: Vec<Step>) -> StepPage {
        StepPage {
            run_id: Some(run.into()),
            running: true,
            revision: steps.iter().map(|s| s.revision).max().unwrap_or_default(),
            steps,
            ..Default::default()
        }
    }

    #[test]
    fn pages_update_steps_in_place_and_a_new_run_starts_clean() {
        let mut activity = RunActivity::new("session");
        activity.merge(page(
            "a",
            vec![
                step("say", 0, StepKind::Narration, 1),
                step("ls", 1, StepKind::Command, 2),
            ],
        ));
        let mut changed = step("say", 0, StepKind::Narration, 3);
        changed.title = "Checking tests".into();
        activity.merge(page("a", vec![changed]));
        assert_eq!(
            activity
                .steps
                .iter()
                .map(|s| s.title.as_str())
                .collect::<Vec<_>>(),
            ["Checking tests", "ls"]
        );
        assert_eq!(activity.revision, 3);
        activity.merge(page("b", vec![step("cat", 0, StepKind::Command, 4)]));
        assert_eq!(activity.steps.len(), 1);
    }

    #[test]
    fn only_a_page_that_changes_what_is_shown_counts_as_a_change() {
        let mut activity = RunActivity::new("session");
        assert!(activity.merge(page("a", vec![step("ls", 0, StepKind::Command, 1)])));
        assert!(!activity.merge(page("a", vec![])), "nothing new");
        let same = step("ls", 0, StepKind::Command, 1);
        assert!(!activity.merge(page("a", vec![same])), "the step as shown");
        assert!(activity.merge(page("a", vec![step("cat", 1, StepKind::Command, 2)])));
        let mut finished = page("a", vec![]);
        finished.running = false;
        assert!(activity.merge(finished), "the run ended");
        assert!(activity.merge(page("b", vec![])), "a new run");
    }

    #[test]
    fn an_edit_counts_the_lines_of_all_its_files_once_its_diff_is_known() {
        let mut edit = step("edit", 0, StepKind::FileEdit, 1);
        assert_eq!(edit_counts(&edit), None);
        let diff = |path: &str, added, removed| FileDiff {
            path: path.into(),
            created: false,
            added,
            removed,
            hunks: vec![],
            omitted_lines: 0,
        };
        edit.diffs = vec![diff("a.rs", 4, 2), diff("b.rs", 86, 0)];
        assert_eq!(edit_counts(&edit), Some((90, 2)));
    }

    #[test]
    fn the_status_counts_actions_and_each_changed_file_once() {
        let mut activity = RunActivity::new("session");
        let mut steps = vec![step("first", 0, StepKind::Narration, 1)];
        steps.extend((1..=3).map(|n| step(&format!("cmd{n}"), n, StepKind::Command, n as u64 + 1)));
        let edit = |id: &str, seq, path: &str| {
            let mut edit = step(id, seq, StepKind::FileEdit, seq as u64 + 1);
            edit.paths = vec![path.into()];
            edit
        };
        steps.push(edit("e1", 4, "a.rs"));
        steps.push(edit("e2", 5, "b.rs"));
        steps.push(edit("e3", 6, "a.rs"));
        steps.push(step("latest", 7, StepKind::Narration, 8));
        activity.merge(page("a", steps));
        let status = activity.status();
        assert_eq!(status.headline.as_deref(), Some("latest"));
        assert_eq!((status.actions, status.files), (6, 2));
        activity.running = false;
        assert_eq!(activity.status().actions, 0);
    }
}
