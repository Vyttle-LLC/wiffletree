//! What the shell shares with every view, and how a view talks to the host.
use super::*;
use serde::de::DeserializeOwned;

/// The host's latest workspace joined with its archive, what is selected, which page and panel
/// show, and the figures several views draw. The shell owns it and hands each view a copy when
/// it changes; the copy is cheap, its large parts are shared.
#[derive(Clone)]
pub(super) struct Shared {
    pub(super) index: Option<Rc<WorkspaceIndex>>,
    pub(super) selected: Option<String>,
    /// Counts selections, so selecting the selected session again still reads as one.
    pub(super) selections: u64,
    pub(super) page: Page,
    pub(super) panel: Option<Panel>,
    pub(super) show_archived: bool,
    /// How far along every agent, ticket and project is, as the host last derived it.
    pub(super) progress: Rc<progress::ProgressBoard>,
    pub(super) quotas: Rc<Vec<QuotaReading>>,
    /// A fresh reading of the account limits is on its way.
    pub(super) quota_pending: bool,
    /// The models each provider offers, as the Models page last listed them.
    pub(super) catalog: Rc<Vec<ModelOption>>,
    /// Whether each provider's CLI is installed and signed in, as the Models page last found.
    pub(super) detection: Rc<Detection>,
    /// The host this window shows, for labels and what it allows.
    pub(super) host: HostView,
}
impl Default for Shared {
    fn default() -> Self {
        Self {
            index: None,
            selected: None,
            selections: 0,
            page: Page::Conversation,
            panel: None,
            show_archived: false,
            progress: Rc::default(),
            quotas: Rc::default(),
            quota_pending: false,
            catalog: Rc::new(fallback_catalog()),
            detection: Rc::default(),
            host: HostView::default(),
        }
    }
}
impl Shared {
    /// The latest snapshot of the live workspace; `index` also has the archive.
    pub(super) fn snapshot(&self) -> Option<&Snapshot> {
        self.index.as_deref().map(WorkspaceIndex::snapshot)
    }
    /// The archive last read; empty until the first is.
    pub(super) fn archive(&self) -> Rc<Archive> {
        self.index
            .as_ref()
            .map_or_else(Rc::default, |index| index.archive().clone())
    }
    pub(super) fn selected_session(&self) -> Option<&Session> {
        self.session(self.selected.as_deref()?)
    }
    pub(super) fn session(&self, id: &str) -> Option<&Session> {
        self.index.as_ref()?.session(id)
    }
    /// The revision of a session's messages in the latest snapshot; `None` when it has none,
    /// as for a session only the archive holds, or from an older host.
    pub(super) fn message_revision(&self, session_id: &str) -> Option<u64> {
        self.snapshot()?.message_revisions.get(session_id).copied()
    }
    pub(super) fn runtime(&self, session_id: &str) -> Option<&SessionRuntime> {
        self.index.as_ref()?.runtime(session_id)
    }
    /// What archiving a project's coordinator asks first, naming the open children archived
    /// with it; none for any other session or a project without open children.
    pub(super) fn archive_confirmation(&self, session_id: &str) -> Option<(String, String)> {
        let session = self.session(session_id)?;
        if session.role != Role::ProjectOrchestrator {
            return None;
        }
        let snapshot = self.snapshot()?;
        let project = (snapshot.projects.iter()).find(|p| p.id == session.project_id)?;
        filing::archive_confirmation(snapshot, project)
    }
    pub(super) fn selected_role(&self) -> Role {
        self.selected_session()
            .map_or(Role::ProjectOrchestrator, |s| s.role)
    }
    pub(super) fn project_id(&self) -> Option<String> {
        self.selected_session().map(|s| s.project_id.clone())
    }
    pub(super) fn live_enabled(&self) -> bool {
        self.index.as_ref().is_some_and(|index| {
            self.project_id()
                .is_some_and(|id| index.snapshot().live_projects.contains(&id))
        })
    }
    /// Where a session's relative file references resolve: its ticket worktree or directory,
    /// then its project's home.
    pub(super) fn link_bases(&self, session_id: &str) -> Vec<PathBuf> {
        let runtime = self.runtime(session_id);
        let directory = runtime.and_then(|r| r.workdir.as_ref().or(r.directory.as_ref()));
        let home = self.session(session_id).and_then(|session| {
            let project = self.index.as_ref()?.project(&session.project_id)?;
            project.home.as_ref()
        });
        directory
            .into_iter()
            .chain(home)
            .map(PathBuf::from)
            .collect()
    }
    pub(super) fn project_attention(&self) -> Vec<&Attention> {
        let project = self.project_id();
        self.index
            .iter()
            .flat_map(|index| &index.snapshot().attention)
            .filter(|a| Some(&a.project_id) == project.as_ref())
            .collect()
    }
    /// The sub-projects' questions the selected project's coordinator sent on to the human.
    pub(super) fn escalated_attention(&self) -> Vec<&Attention> {
        let Some(project) = self.project_id() else {
            return Vec::new();
        };
        self.index
            .iter()
            .flat_map(|index| &index.snapshot().attention)
            .filter(|a| inbox::escalated_via(a, &project))
            .collect()
    }
    /// Every project's UI evaluator runs the snapshot lists, newest first.
    pub(super) fn evaluations(&self) -> &[Evaluation] {
        self.snapshot().map_or(&[], |s| &s.evaluations)
    }
    pub(super) fn evaluation(&self, id: &str) -> Option<&Evaluation> {
        self.evaluations().iter().find(|run| run.id == id)
    }
    /// The notes about the whole workspace, which every project's Inbox lists first.
    pub(super) fn workspace_notes(&self) -> &[WorkspaceNote] {
        self.index
            .as_ref()
            .map_or(&[], |index| &index.snapshot().workspace_notes)
    }
    pub(super) fn selected_profile(&self) -> Option<ModelProfile> {
        let session = self.selected_session()?;
        self.runtime(&session.id)
            .and_then(|runtime| runtime.profile.clone())
            .or_else(|| {
                // Only an unpinned main coordinator runs on its row's choice on its own
                // provider; any other unpinned agent is held until it is given one.
                if session.parent_id.is_some() {
                    return None;
                }
                let selection = &self.snapshot()?.model_selection;
                let row = selection.row(&Job::Coordinator)?;
                row.main
                    .choices()
                    .find(|profile| profile.provider == session.provider)
                    .cloned()
            })
    }
    pub(super) fn owner_name(&self) -> String {
        self.selected_session()
            .map(|s| s.name.clone())
            .unwrap_or_default()
    }
    /// Whether the project view open is one of the Assistant's work items, opened from it.
    pub(super) fn assistant_work_open(&self) -> bool {
        self.page == Page::Conversation
            && (self.project_id())
                .and_then(|id| self.index.as_ref()?.project(&id))
                .is_some_and(|project| project.assistant_work.is_some())
    }
    pub(super) fn project_name(&self) -> String {
        let project = self.project_id().unwrap_or_default();
        (self.index.as_ref())
            .and_then(|index| index.project(&project))
            .map(|p| p.name.clone())
            .unwrap_or_default()
    }
    pub(super) fn repository(&self) -> Option<&Repository> {
        let id = self.selected_session()?.repository_id.as_ref()?;
        self.snapshot()?.repositories.iter().find(|r| &r.id == id)
    }
    /// The ticket a worker session belongs to.
    pub(super) fn ticket_of(&self, session_id: &str) -> Option<&Ticket> {
        self.index.as_ref()?.ticket_of(session_id)
    }
    /// The selected project's board entry.
    pub(super) fn project_progress(&self) -> Option<&ProjectProgress> {
        self.progress.project(&self.selected_session()?.project_id)
    }
    /// Everyone the Agents panel lists for the selected project, archived or not.
    pub(super) fn roster(&self) -> Option<agents_panel::Roster<'_>> {
        let index = self.index.as_deref()?;
        let coordinator = self.coordinator()?;
        let (project, id) = (&coordinator.project_id, &coordinator.id);
        let roster = agents_panel::Roster::new(&self.progress, index, project, id);
        Some(roster.with_children(index, project))
    }
    /// The selected project's coordinator, the first of its sessions without a parent.
    pub(super) fn coordinator(&self) -> Option<&Session> {
        let project = &self.selected_session()?.project_id;
        self.index.as_ref()?.roots(project).next()
    }
    /// A running compaction reads as work in a session's badge.
    pub(super) fn compacting(&self, session_id: &str) -> bool {
        context_view::compacting(self.runtime(session_id))
    }
    /// New project is offered once a setup is saved; see `welcome::offers_new_project`.
    pub(super) fn offers_new_project(&self) -> bool {
        let saved = self.snapshot().map(|s| &s.model_selection);
        welcome::offers_new_project(saved.is_some(), saved.unwrap_or(&ModelSelection::default()))
    }
    /// Archived sessions are listed only while the sidebar shows them.
    pub(super) fn listed(&self, session: &Session) -> bool {
        self.show_archived || !session.archived
    }
    pub(super) fn shown_status(&self, session: &Session) -> Status {
        match &self.index {
            Some(index) => sidebar::shown_status(session, index),
            None => session.status,
        }
    }
    /// Whether a change selected a session, even the same one again, or replaced the
    /// workspace it reads.
    pub(super) fn moved_from(&self, old: &Shared) -> (bool, bool) {
        let selection = self.selected != old.selected || self.selections != old.selections;
        let workspace = !match (&self.index, &old.index) {
            (Some(new), Some(old)) => Rc::ptr_eq(new, old),
            (None, None) => true,
            _ => false,
        };
        (selection, workspace)
    }
}

/// A card of the Models page that Settings opens, as its place among the page's anchors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModelsCard {
    Subscriptions,
    WhoRunsWhat,
    Reviews,
}
impl ModelsCard {
    pub(super) const COUNT: usize = 3;
}

/// A card of the Repositories page that Settings opens, as its place among the page's anchors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RepositoriesCard {
    Keeper,
    AllowedOwners,
}
impl RepositoriesCard {
    pub(super) const COUNT: usize = 2;
}

/// What a view asks the shell to change in `Shared`, or to do on its behalf.
#[derive(Clone)]
pub(super) enum Intent {
    Select(String),
    OpenPage(Page),
    /// Opens one UI evaluator run's page.
    OpenEvaluation(String),
    /// Opens the Issues page filtered to a Space, or to every Space.
    OpenIssues(Option<SpaceId>),
    /// Opens one issue on the Issues page, which marks it read and settles its Inbox news.
    OpenIssue(IssueId),
    ShowPanel(Panel),
    TogglePanel(Panel),
    ClosePanel,
    ShowArchived(bool),
    /// Shows a sidebar lens with one Space's bucket expanded and in view, as a header chip does.
    OpenLensBucket {
        lens: Lens,
        space: SpaceId,
        bucket: lenses::Bucket,
    },
    /// The transcript shows a new page of messages.
    MessagesShown,
    /// The coordinator's ticket table opened its "N done" list.
    DoneTicketsShown,
    RefreshQuotas,
    /// The host archived or restored these sessions, discarding uncommitted work in
    /// `discarded` tickets.
    Archived {
        archived: bool,
        affected: Vec<Session>,
        discarded: usize,
    },
    /// Opens the Behaviors page on one skill.
    OpenSkill(Skill),
    /// Opens the Behaviors page at a scope, such as a Space's page does for its own.
    OpenBehaviors(skills_view::Scope),
    /// Opens the Spaces page on one Space.
    OpenSpace(SpaceId),
    /// Opens the Models page at a Space's scope, or at this Mac's with `None`.
    OpenModels(Option<SpaceId>),
    /// Opens the Models page at this Mac's scope, at one of its cards.
    OpenModelsCard(ModelsCard),
    /// Opens the Repositories page at one of its cards, or at its top with `None`.
    OpenRepositories(Option<RepositoriesCard>),
    /// Opens the brain browser on a brain, a scope and a view, note or entry.
    OpenBrain(brain_browser_view::BrainOpening),
    /// Opens the search overlay over a brain, in a project's scope when given.
    SearchBrain {
        repository: String,
        project: Option<String>,
    },
    Catalog(Rc<Vec<ModelOption>>),
    Detected(Rc<Detection>),
    /// Shows a change the host confirmed before the snapshot that has it arrives.
    Amend(Amendment),
    /// Opens a creation dialog; `ticket` preselects the ticket when assigning an agent.
    Create {
        kind: Creation,
        ticket: Option<String>,
    },
    /// Opens Start project from issue on what the host offers for the issue.
    StartProjectFromIssue {
        id: IssueId,
        title: String,
        defaults: IssueProjectDefaults,
    },
    /// Opens a new Space's form filled in as a thread suggested; nothing is saved yet.
    SuggestSpace {
        name: String,
        description: String,
    },
    /// Ask the assistant on an issue or the Issues page: opens the issue thread beside it, in
    /// the Space the page is filtered to, as `OpenIssueThread` resolves it.
    AskAssistant {
        attached: workspace_core::assistant::proposal::Attached,
        space: Option<SpaceId>,
    },
    /// The human applied a proposal, so the Issues page reads its list and issue again.
    IssuesChanged,
    /// Opens the assistant's Jobs list, or one job's page.
    OpenJob(Option<workspace_core::job::JobKey>),
    /// Stop on a job's long run, by its id.
    StopJobRun(String),
    /// Stop on the Assistant's long turn, from its sidebar row.
    StopAssistantTurn,
}

/// A change to the snapshot the host has confirmed.
#[derive(Clone)]
pub(super) enum Amendment {
    Project(Box<Project>),
    Projects(Vec<Project>),
    Skill(Box<SkillState>),
}

/// A view that asks the host for things and handles the replies itself.
pub(super) trait Requests: Sized + 'static {
    fn bridge(&self) -> &Bridge;
    /// Handles the host's reply to a command this view sent with `request`; the view redraws
    /// after it. A view that only sends asks handles each reply where it asks, and needs none.
    fn accept(
        &mut self,
        _command: Command,
        _reply: Result<Value, String>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
    /// Archives or restores a session like `set_archived`, first asking with `confirmation`,
    /// from `Shared::archive_confirmation`, when archiving takes child projects with it.
    fn archive_or_restore(
        &mut self,
        session_id: String,
        archived: bool,
        confirmation: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        Self: EventEmitter<Intent>,
    {
        let Some((title, line)) = confirmation.filter(|_| archived) else {
            return self.set_archived(session_id, archived, window, cx);
        };
        let weak = cx.weak_entity();
        window.show_alert_dialog(cx, move |dialog, _, _| {
            let (weak, session_id) = (weak.clone(), session_id.clone());
            dialog
                .title(title.clone())
                .confirm()
                .ok_text("Archive")
                .child(line.clone())
                .on_ok(move |_, window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        view.set_archived(session_id.clone(), true, window, cx)
                    });
                    true
                })
        });
    }
    /// Archives or restores a session, and says which were.
    fn set_archived(
        &mut self,
        session_id: String,
        archived: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        Self: EventEmitter<Intent>,
    {
        // A project's terminals end with it, and its open children's with them, so it asks
        // about them first.
        let projects = match archived {
            true => crate::terminal::projects_of(&session_id, cx),
            false => vec![],
        };
        if projects.is_empty() {
            return self.set_archived_now(session_id, archived, window, cx);
        }
        let (weak, window) = (cx.weak_entity(), window.window_handle());
        let archive = move |cx: &mut App| {
            let _ = window.update(cx, |_, window, cx| {
                weak.update(cx, |view, cx| {
                    view.set_archived_now(session_id, archived, window, cx);
                })
            });
        };
        let ending = crate::terminal::Ending::Archive(projects);
        crate::terminal::ask_before(ending, cx, |_| {}, archive);
    }
    fn set_archived_now(
        &mut self,
        session_id: String,
        archived: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        Self: EventEmitter<Intent>,
    {
        if archived && self.bridge().offers(capability::DISCARD_UNCOMMITTED) {
            return self.archive(session_id, false, window, cx);
        }
        let ask = ask::set_archived(session_id, archived);
        self.ask(
            ask,
            window,
            cx,
            move |_, affected, window, cx| match affected {
                Ok(affected) => cx.emit(Intent::Archived {
                    archived,
                    affected,
                    discarded: 0,
                }),
                Err(error) => toast_error(error, window, cx),
            },
        );
    }
    /// Archives a session. When its tickets' worktrees hold uncommitted work, the host archives
    /// nothing and the human is asked first, listing those tickets; only their answer discards.
    fn archive(
        &mut self,
        session_id: String,
        discard_uncommitted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        Self: EventEmitter<Intent>,
    {
        let ask = ask::archive_session(session_id.clone(), discard_uncommitted);
        self.ask(
            ask,
            window,
            cx,
            move |_, outcome, window, cx| match outcome {
                Ok(ArchiveOutcome::Archived {
                    affected,
                    discarded,
                }) => cx.emit(Intent::Archived {
                    archived: true,
                    affected,
                    discarded: discarded.len(),
                }),
                Ok(ArchiveOutcome::UncommittedWork { tickets }) => {
                    let weak = cx.weak_entity();
                    window.show_alert_dialog(cx, move |dialog, _, cx| {
                        let (weak, session_id) = (weak.clone(), session_id.clone());
                        dialog
                            .title("Discard uncommitted work?")
                            .confirm()
                            .ok_text("Discard and archive")
                            .ok_variant(gpui_component::button::ButtonVariant::Danger)
                            .child(discard_question(&tickets, palette(is_dark(cx))))
                            .on_ok(move |_, window, cx| {
                                let _ = weak.update(cx, |view, cx| {
                                    view.archive(session_id.clone(), true, window, cx)
                                });
                                true
                            })
                    });
                }
                Err(error) => toast_error(error, window, cx),
            },
        );
    }
    /// Starts or stops a project's agents.
    fn set_live(
        &mut self,
        project_id: String,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = Command::SetLive {
            project_id,
            enabled,
        };
        self.request(command, window, cx);
    }
    /// Sends `command` to the host; its reply comes back to `accept`.
    fn request(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let sent = command.clone();
        send(self, sent, window, cx, move |view, reply, window, cx| {
            view.accept(command, reply, window, cx)
        });
    }
    /// `request`, keeping `kept` until the host replies, even if the view is gone by then.
    fn request_keeping(
        &mut self,
        command: Command,
        kept: impl Sized + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sent = command.clone();
        send(self, sent, window, cx, move |view, reply, window, cx| {
            drop(kept);
            view.accept(command, reply, window, cx)
        });
    }
    /// Sends `ask`; its reply, decoded as what the host answers it with, comes back to `then`.
    fn ask<R: DeserializeOwned + 'static>(
        &mut self,
        ask: Ask<R>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<R, String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let command = ask.command().clone();
        let stage = match command {
            Command::Snapshot => "decode snapshot",
            _ => "decode other",
        };
        send(self, command, window, cx, move |view, reply, window, cx| {
            let reply = render_counts::timed(stage, || reply.and_then(|reply| ask.decode(reply)));
            then(view, reply, window, cx)
        });
    }
}

/// The body of the dialog that asks before archiving discards uncommitted work: what is lost,
/// what is kept, and each ticket, after its child project's name when it has one, with its
/// repository and changed files.
fn discard_question(tickets: &[UncommittedWork], p: Palette) -> Div {
    let mut list = div()
        .flex()
        .flex_col()
        .py_1()
        .rounded_lg()
        .border_1()
        .border_color(p.edge)
        .bg(p.base);
    for (at, ticket) in tickets.iter().enumerate() {
        let files = match ticket.changed_files {
            1 => "1 file".to_owned(),
            n => format!("{n} files"),
        };
        list = list.child(
            div()
                .px_3()
                .py(px(7.))
                .flex()
                .justify_between()
                .gap_3()
                .when(at > 0, |row| row.border_t_1().border_color(p.edge))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(match &ticket.child_project {
                            Some(project) => format!("{project}: {}", ticket.title),
                            None => ticket.title.clone(),
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(p.subtle)
                        .child(format!("{} · {files}", ticket.repository)),
                ),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div().text_color(p.subtle).child(
                "Archiving deletes these tickets' worktrees. Their uncommitted and untracked changes will be lost. Committed work stays on each branch and comes back if you restore the project.",
            ),
        )
        .child(list)
}

/// Sends `command` to the host and hands its reply to `then`; the view redraws after it.
fn send<V: Requests>(
    view: &mut V,
    command: Command,
    window: &mut Window,
    cx: &mut Context<V>,
    then: impl FnOnce(&mut V, Result<Value, String>, &mut Window, &mut Context<V>) + 'static,
) {
    let sent = command.clone();
    let reply = match view.bridge().send(command) {
        Ok(reply) => reply,
        Err(error) => return then(view, Err(error), window, cx),
    };
    cx.spawn_in(window, async move |this, cx| {
        let reply = reply.await;
        let wrote = reply.is_ok();
        let _ = cx.update(|window, cx| {
            let _ = this.update(cx, |view, cx| {
                then(view, reply, window, cx);
                cx.notify();
            });
            replied(&sent, wrote, cx);
        });
    })
    .detach();
}

/// Set after each change the human made, so its observers hear of every one. A reader of an
/// older transcript page goes back to the newest after any of them.
pub(super) struct HumanWrote;
impl Global for HumanWrote {}

/// After a reply to `command`, tells the transcript of a write the human asked for that
/// `succeeded`. Views that send outside `Requests` call it too.
pub(super) fn replied(command: &Command, succeeded: bool, cx: &mut App) {
    if succeeded && human_write(command) {
        cx.set_global(HumanWrote);
    }
}

/// A write the human asked for, unlike the refreshes the app makes by itself.
fn human_write(command: &Command) -> bool {
    !command.is_read()
        && !matches!(
            command,
            Command::RefreshCodexQuota | Command::RefreshRepositories
        )
}

pub(super) fn toast(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    window.push_notification(Notification::success(message), cx);
}

pub(super) fn toast_error(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
    struct RequestFailed;
    window.push_notification(
        Notification::error(message)
            .title("That didn’t work")
            .id::<RequestFailed>(),
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::human_write;
    use workspace_core::*;

    #[test]
    fn only_the_writes_the_human_asks_for_send_a_reader_back_to_the_newest_page() {
        let session_id = || "s".to_owned();
        let human = [
            Command::Send {
                id: "m".into(),
                sender: None,
                recipient: session_id(),
                body: "Go".into(),
                attachments: vec![],
                uploads: vec![],
            },
            Command::SetArchived {
                session_id: session_id(),
                archived: true,
                discard_uncommitted: None,
            },
            Command::StopProcesses {
                session_id: session_id(),
                groups: vec![],
            },
            Command::SetCheckIns {
                child_turns: 25,
                human_turns: 100,
            },
            Command::CancelCompaction {
                session_id: session_id(),
            },
        ];
        for command in &human {
            assert!(human_write(command), "{command:?}");
        }
        let not = [
            // The app refreshes these by itself.
            Command::RefreshCodexQuota,
            Command::RefreshRepositories,
            // Reads change nothing.
            Command::Snapshot,
            Command::Quotas,
            Command::Messages {
                session_id: session_id(),
                before: None,
                limit: 100,
            },
            Command::InspectAttachments { paths: vec![] },
        ];
        for command in &not {
            assert!(!human_write(command), "{command:?}");
        }
    }
}
