//! The selected session's conversation: its header, the transcript, and the composer with its
//! notices and decision card.
use super::*;
use composer_focus::{ComposerFocus, ComposerInput};
use conversation_header::ConversationHeader;
use draft_files::{AttachesFiles, DraftFiles};
use gpui_base::TextSelection;
use gpui_component::{
    Disableable,
    button::ButtonVariants,
    menu::{DropdownMenu, PopupMenuItem},
};
use transcript::Transcript;
use ui::{banner, hint, icon};
use wording::{effort_label, plural};

/// Wide enough for tables to keep readable columns, narrow enough that message lines stay
/// readable.
pub(super) const COLUMN: f32 = 900.;

/// Forgets the minimized card of every project that has no open decision, so the next one it
/// brings starts expanded. A decision that merely arrives or changes leaves the card as it is.
pub(super) fn forget_settled(minimized: &mut BTreeSet<String>, open: &[Attention]) {
    minimized.retain(|project| open.iter().any(|item| &item.project_id == project));
}

/// The selected session's conversation. The transcript is its own view, cached, so a keystroke in
/// the composer draws only this one.
pub(super) struct Conversation {
    bridge: Bridge,
    pub(super) shared: Shared,
    inbox: Entity<inbox::Inbox>,
    header: Entity<ConversationHeader>,
    pub(super) transcript: Entity<Transcript>,
    input: Entity<TextareaState>,
    drafts: BTreeMap<String, String>,
    /// Files dropped on each session's conversation, waiting to go with its draft.
    files: DraftFiles,
    /// Why files in the selected conversation's last drop were not attached.
    refused_files: Vec<String>,
    /// Sessions with a message on its way whose files are still attached to their draft.
    sending: BTreeSet<String>,
    /// Projects whose decision card is folded to one row. Kept in memory only.
    minimized_decisions: BTreeSet<String>,
    /// The ticket table's "N done" line is open. Kept in memory only.
    pub(super) done_tickets_open: bool,
    /// The chat's model menu, rebuilt when the catalog or the snapshot changes.
    chat_models: Rc<BTreeMap<(Provider, String), String>>,
    /// Pressing transcript text focuses it; this hands focus back to the composer.
    composer_focus: ComposerFocus,
    /// The text view that kept focus for its selection, which takes the composer's text input.
    holds_selection: Option<FocusHandle>,
}
impl EventEmitter<Intent> for Conversation {}
impl Conversation {
    pub(super) fn new(
        bridge: Bridge,
        inbox: Entity<inbox::Inbox>,
        contexts: Entity<context_view::Contexts>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 9));
        // The send button follows the draft, so redraw as it changes.
        cx.subscribe(&input, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        // The decision card draws the inbox's answer box.
        cx.observe(&inbox, |_, _, cx| cx.notify()).detach();
        let transcript = cx.new(|cx| Transcript::new(bridge.clone(), input.clone(), window, cx));
        let header = cx.new(|cx| ConversationHeader::new(bridge.clone(), contexts, cx));
        cx.subscribe(&header, |_, _, intent: &Intent, cx| cx.emit(intent.clone()))
            .detach();
        cx.subscribe(&transcript, |_, _, intent: &Intent, cx| {
            cx.emit(intent.clone())
        })
        .detach();
        Self {
            bridge,
            shared: Shared::default(),
            inbox,
            header,
            transcript,
            input,
            drafts: BTreeMap::new(),
            files: DraftFiles::default(),
            refused_files: vec![],
            sending: BTreeSet::new(),
            minimized_decisions: BTreeSet::new(),
            done_tickets_open: false,
            chat_models: Rc::default(),
            composer_focus: ComposerFocus::default(),
            holds_selection: None,
        }
    }
    fn composer_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }
    /// A left press in the transcript: its text takes focus, so remember whether the composer had it.
    fn transcript_pressed(&mut self, window: &Window, cx: &App) {
        let focused = self.composer_focused(window, cx);
        self.composer_focus.pressed(focused);
    }
    /// A left release anywhere, once the selection layer has ended its drag.
    fn transcript_released(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selecting = TextSelection::has_selection(window, cx);
        if self.composer_focus.released(selecting) {
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
        let holds = window.focused(cx).filter(|_| self.composer_focus.is_owed());
        if holds != self.holds_selection {
            self.holds_selection = holds;
            cx.notify();
        }
    }
    /// A dead key or an input method wrote into the composer through the selection's text view.
    fn composed_in_transcript(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer_focus.composed();
        self.holds_selection = None;
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }
    /// Lends the composer's text input to the text view holding a selection, while the composer
    /// is owed focus.
    fn lend_text_input(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let held = self
            .holds_selection
            .clone()
            .filter(|_| self.composer_focus.is_owed())?;
        let (composer, view) = (self.input.clone(), cx.entity().downgrade());
        Some(
            canvas(
                |_, _, _| {},
                move |_, _, window, cx| {
                    let bounds = composer.read(cx).input_bounds();
                    let took_text = move |window: &mut Window, cx: &mut App| {
                        let _ = view.update(cx, |view, cx| view.composed_in_transcript(window, cx));
                    };
                    let composer = ElementInputHandler::new(bounds, composer);
                    let input = ComposerInput {
                        composer,
                        took_text,
                    };
                    window.handle_input(&held, input, cx);
                },
            )
            .absolute(),
        )
    }
    /// Typing while the text holds focus after a selection goes to the composer.
    fn typed_in_transcript(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self.composer_focused(window, cx);
        let Some(text) = self.composer_focus.typed(focused, keystroke) else {
            return;
        };
        self.input.update(cx, |input, cx| {
            input.focus(window, cx);
            // Replaces the composer's selected text, as typing there does.
            input.replace(text.to_owned(), window, cx);
        });
        cx.stop_propagation();
    }
    /// A new selection brings its draft back; each snapshot can change the model menu, the
    /// placeholder and which decision cards are left.
    pub(super) fn share(&mut self, shared: Shared, window: &mut Window, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.shared, shared);
        let (selection, moved) = self.shared.moved_from(&old);
        let catalog = !Rc::ptr_eq(&old.catalog, &self.shared.catalog);
        if selection {
            if let Some(old) = &old.selected {
                (self.drafts).insert(old.clone(), self.input.read(cx).value().to_string());
            }
            let draft = (self.shared.selected.as_ref())
                .and_then(|id| self.drafts.get(id).cloned())
                .unwrap_or_default();
            self.refused_files.clear();
            self.input
                .update(cx, |input, cx| input.set_value(draft, window, cx));
        }
        if moved && let Some(snapshot) = self.shared.snapshot() {
            forget_settled(&mut self.minimized_decisions, &snapshot.attention);
        }
        if moved || catalog {
            self.list_chat_models();
        }
        if selection || moved {
            self.sync_composer(window, cx);
        }
        let shared = self.shared.clone();
        self.header
            .update(cx, |header, cx| header.share(shared.clone(), cx));
        self.transcript
            .update(cx, |transcript, cx| transcript.share(shared, window, cx));
        // The agents card counts from the progress board.
        let progress = !Rc::ptr_eq(&old.progress, &self.shared.progress);
        if selection || moved || catalog || progress || old.panel != self.shared.panel {
            cx.notify();
        }
    }
    fn sync_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = match self.shared.selected_session().map(|s| s.role) {
            Some(Role::ProjectOrchestrator) => "Describe the goal, or reply to your coordinator…",
            Some(Role::TaskOrchestrator) => "This retired repository coordinator is read-only",
            Some(_) => "Give this agent a direct instruction…",
            None => "Create a project to start…",
        };
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
    }
    /// Adds dropped files to the selected session's draft.
    fn attach_files(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session) = self.shared.selected.clone() {
            draft_files::attach_files(self, session, paths, window, cx);
        }
    }
    /// Takes a paste of copied files or an image, attaching them; text is left for the input.
    fn paste(
        &mut self,
        clipboard: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.shared.selected.clone() else {
            return false;
        };
        draft_files::paste(self, session, clipboard, window, cx)
    }
    /// Sends the selected session's draft as it reads now, or once its dropped files are checked.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let body = self.input.read(cx).value().to_string();
        let Some(recipient) = self.shared.selected.clone() else {
            return;
        };
        if !self.files.hold(&recipient, &body) {
            self.send_draft(recipient, body, window, cx);
        }
    }
    /// Sends `body` with the files attached to `recipient`'s draft, whichever session is
    /// selected by then.
    fn send_draft(
        &mut self,
        recipient: String,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attachments = self.files.paths(&recipient);
        if (body.trim().is_empty() && attachments.is_empty()) || self.sending.contains(&recipient) {
            return;
        }
        // The message has its id from now on, so however often it is sent, it is stored once.
        let id = new_id();
        let selected = self.shared.selected.as_ref() == Some(&recipient);
        if selected {
            self.refused_files.clear();
        }
        // Words alone show in the transcript at once and leave the composer free for the next
        // message, however long the host takes to answer.
        // A send held for its files' check leaves what was typed since, here or in the
        // recipient's saved draft if the human moved to another conversation meanwhile.
        if attachments.is_empty() {
            if selected && self.input.read(cx).value().as_str() == body {
                self.drafts.remove(&recipient);
                self.input
                    .update(cx, |input, cx| input.set_value("", window, cx));
            } else if !selected && self.drafts.get(&recipient) == Some(&body) {
                self.drafts.remove(&recipient);
            }
            if let Some(session) = self.shared.session(&recipient) {
                let message = Message {
                    sequence: 0,
                    id: id.clone(),
                    project_id: session.project_id.clone(),
                    sender: None,
                    recipient: recipient.clone(),
                    body: body.clone(),
                    receipt: Receipt::Queued,
                    created_at: ui::now(),
                    attachments: vec![],
                    update: None,
                };
                self.transcript
                    .update(cx, |transcript, cx| transcript.sending(message, window, cx));
            }
            let send = Command::Send {
                id,
                sender: None,
                recipient,
                body,
                attachments,
                uploads: vec![],
            };
            return self.request_keeping(send, (), window, cx);
        }
        // Files stay attached to the draft until the host has them, so one send at a time.
        // Another session's saved draft is what was typed after; the reply leaves it.
        if selected {
            self.drafts.insert(recipient.clone(), body.clone());
        }
        self.sending.insert(recipient.clone());
        let holds = self.files.holds(&attachments);
        if self.bridge.remote().is_none() {
            let send = Command::Send {
                id,
                sender: None,
                recipient,
                body,
                attachments,
                uploads: vec![],
            };
            return self.request_keeping(send, holds, window, cx);
        }
        // A remote host stores this Mac's files from uploads, which the message names.
        let message = {
            let recipient = recipient.clone();
            move |uploads| Command::Send {
                id,
                sender: None,
                recipient,
                body,
                attachments: vec![],
                uploads,
            }
        };
        let sent = draft_files::send_uploaded(self.bridge.clone(), attachments, holds, message);
        cx.spawn_in(window, async move |this, cx| {
            let Some((send, answer)) = sent.await else {
                return;
            };
            let _ = this.update_in(cx, |view, window, cx| match send {
                Ok(send) => view.accept(send, answer, window, cx),
                Err(_) => {
                    view.sending.remove(&recipient);
                    if let Err(error) = answer {
                        toast_error(error, window, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// Puts the words of a message the host refused back where the human types to its
    /// recipient, unless something else has been typed there since.
    fn restore_draft(
        &mut self,
        recipient: &str,
        body: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shared.selected.as_deref() == Some(recipient) {
            if self.input.read(cx).value().is_empty() {
                self.input
                    .update(cx, |input, cx| input.set_value(body.to_owned(), window, cx));
            }
        } else if self.drafts.get(recipient).is_none_or(String::is_empty) {
            self.drafts.insert(recipient.to_owned(), body.to_owned());
        }
    }
    /// Types `words` in place of the draft and sends it, as the Send button does.
    #[cfg(test)]
    pub(super) fn send_for_test(
        &mut self,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let words = words.to_owned();
        self.input
            .update(cx, |input, cx| input.set_value(words, window, cx));
        self.send(window, cx);
    }
    #[cfg(test)]
    pub(super) fn typed(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }
    fn reconcile(&mut self, retry: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(session_id) = self.shared.selected.clone() {
            self.request(Command::ReconcileSession { session_id, retry }, window, cx);
        }
    }
    /// Conditions that explain why nothing is happening, most urgent first.
    fn notices(&self, session: &Session, p: Palette, cx: &mut Context<Self>) -> Vec<Div> {
        if session.archived {
            return vec![
                banner(p.subtle)
                    .child(icon("archive").text_color(p.subtle))
                    .child(div().flex_1().min_w_0().child(
                        "Archived. Its conversation and work are kept, and it receives nothing until restored.",
                    )),
            ];
        }
        let mut notices = vec![];
        if !self.refused_files.is_empty() {
            notices.push(
                banner(p.yellow)
                    .items_start()
                    .child(icon("triangle-alert").text_color(p.yellow).mt(px(2.)))
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().children(
                            self.refused_files
                                .iter()
                                .map(|reason| div().child(reason.clone())),
                        ),
                    )
                    .child(
                        button("dismiss-refused")
                            .ghost()
                            .icon(icon("close"))
                            .tooltip("Dismiss")
                            .on_click(cx.listener(|v, _, _, c| {
                                v.refused_files.clear();
                                c.notify();
                            })),
                    ),
            );
        }
        let runtime = self.shared.runtime(&session.id);
        if let Some(error) = runtime.and_then(|r| r.last_error.as_deref()) {
            // Only an interrupted session retries by itself; a paused one waits for a resume.
            let limit_retry = (runtime.and_then(|r| r.limit_retry.as_ref()))
                .filter(|_| session.status == Status::Disconnected);
            // Pausing is the user's own action, and a usage limit retries by itself, so
            // neither reads as a failure.
            let tone = if session.status == Status::Paused || limit_retry.is_some() {
                p.yellow
            } else {
                p.red
            };
            notices.push(
                banner(tone)
                    .items_start()
                    .child(icon("triangle-alert").text_color(tone).mt(px(2.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(first_line(error, 180))
                            .children(
                                (runtime.and_then(|r| r.start_failed_at.zip(Some(r.failed_starts))))
                                    .map(|(at, n)| hint(wording::start_failed(at, n), p)),
                            )
                            .children(limit_retry.map(|retry| {
                                hint(
                                    wording::limit_retry(
                                        session.provider.label(),
                                        retry.resets_at,
                                    ),
                                    p,
                                )
                            }))
                            .child(hint(
                                "The last input is held. Inspect the worktree before retrying: interrupted tools may already have run.",
                                p,
                            )),
                    )
                    .child(
                        button("skip-held")
                            .ghost()
                            .label("Skip")
                            .tooltip("Skip the held input")
                            .on_click(cx.listener(|v, _, w, c| v.reconcile(false, w, c))),
                    )
                    .child(
                        button("retry-held")
                            .label("Retry")
                            .tooltip("Retry the held input now")
                            .on_click(cx.listener(|v, _, w, c| v.reconcile(true, w, c))),
                    ),
            );
        }
        let waiting = self.transcript.read(cx).waiting_messages();
        if !self.shared.live_enabled() && waiting > 0 {
            notices.push(
                banner(p.focus)
                    .child(icon("pause").text_color(p.focus))
                    .child(div().flex_1().min_w_0().child(format!(
                        "This project is stopped. {waiting} {} waiting.",
                        plural(waiting, "message is", "messages are")
                    )))
                    .child(button("notice-resume").primary().label("Resume").on_click(
                        cx.listener(|v, _, w, c| {
                            if let Some(project_id) = v.shared.project_id() {
                                v.set_live(project_id, true, w, c)
                            }
                        }),
                    )),
            );
        }
        notices
    }
    /// Pinned above the coordinator's composer while any of its agents works or is stuck: how
    /// many, on how many tickets, and a way to open the Agents panel.
    fn agents_card(&self, session: &Session, p: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let coordinator = self.shared.coordinator()?;
        let (roster, index) = (self.shared.roster()?, self.shared.index.as_ref()?);
        let (working, stuck) = (roster.working(), roster.stuck(index));
        if coordinator.id != session.id || session.archived || working + stuck == 0 {
            return None;
        }
        let summary = wording::agents_summary(working, roster.busy_tickets(), stuck);
        Some(
            banner(if stuck > 0 { p.yellow } else { p.subtle })
                .max_w(px(COLUMN))
                .child(icon("team").text_color(p.subtle))
                .child(div().flex_1().min_w_0().text_ellipsis().child(summary))
                .child(
                    button("open-agents").ghost().label("Open Agents").on_click(
                        cx.listener(|_, _, _, c| c.emit(Intent::ShowPanel(Panel::Agents))),
                    ),
                ),
        )
    }
    /// The project's open decisions, one at a time, so the human can settle them in place.
    /// Hidden while the inbox is open, which already lists them all. The card takes at most
    /// half the window's height, so a long one keeps its buttons and the composer in view.
    fn decisions(
        &self,
        session: &Session,
        window: &Window,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if session.role != Role::ProjectOrchestrator || self.shared.panel == Some(Panel::Attention)
        {
            return None;
        }
        let items = self.shared.project_attention();
        let answering = self.inbox.read(cx).answering.clone();
        let position = answering
            .as_ref()
            .and_then(|id| items.iter().position(|item| &item.id == id))
            .unwrap_or(0);
        let item = items.get(position)?;
        let project = item.project_id.clone();
        if self.minimized_decisions.contains(&project) {
            return Some(self.minimized_decision(item, position, items.len(), p, cx));
        }
        let step = |offset: usize| {
            let id = items[(position + offset) % items.len()].id.clone();
            cx.listener(move |v, _, w, c| {
                v.inbox.update(c, |inbox, c| inbox.start_answer(&id, w, c))
            })
        };
        let navigation = div()
            .flex()
            .items_center()
            .gap_1()
            .child(hint(
                if items.len() == 1 {
                    "Your coordinator is waiting on a decision".to_owned()
                } else {
                    format!(
                        "Your coordinator is waiting on {} decisions · {} of {}",
                        items.len(),
                        position + 1,
                        items.len()
                    )
                },
                p,
            ))
            .child(div().flex_1())
            .when(items.len() > 1, |d| {
                d.child(
                    button("previous-decision")
                        .ghost()
                        .small()
                        .icon(icon("chevron-left"))
                        .tooltip("Previous decision")
                        .on_click(step(items.len() - 1)),
                )
                .child(
                    button("next-decision")
                        .ghost()
                        .small()
                        .icon(icon("chevron-right"))
                        .tooltip("Next decision")
                        .on_click(step(1)),
                )
            })
            .child(
                button("open-inbox")
                    .ghost()
                    .small()
                    .label("Open inbox")
                    .on_click(
                        cx.listener(|_, _, _, c| c.emit(Intent::ShowPanel(Panel::Attention))),
                    ),
            )
            .child(
                button("minimize-decision")
                    .ghost()
                    .small()
                    .icon(icon("chevron-down"))
                    .tooltip("Minimize")
                    .on_click(cx.listener(move |v, _, _, c| {
                        v.minimized_decisions.insert(project.clone());
                        c.notify();
                    })),
            );
        Some(
            div()
                .w_full()
                .max_w(px(COLUMN))
                .flex()
                .flex_col()
                .gap_1()
                .child(navigation)
                .child(
                    (self.inbox)
                        .update(cx, |inbox, cx| {
                            let max_height = window.viewport_size().height / 2.;
                            inbox.attention_card(item, true, Some(max_height), None, p, cx)
                        })
                        .border_color(p.yellow.opacity(0.45)),
                ),
        )
    }
    fn minimized_decision(
        &self,
        item: &Attention,
        position: usize,
        total: usize,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let project = item.project_id.clone();
        let expand = move |v: &mut Self, _: &ClickEvent, _: &mut Window, c: &mut Context<Self>| {
            v.minimized_decisions.remove(&project);
            c.notify();
        };
        div().w_full().max_w(px(COLUMN)).child(
            div()
                .id("minimized-decision")
                .flex()
                .items_center()
                .gap_2()
                .pl_3()
                .pr_2()
                .py_1p5()
                .rounded_lg()
                .border_1()
                .border_color(p.yellow.opacity(0.45))
                .bg(p.surface)
                .cursor_pointer()
                .child(div().size(px(7.)).flex_none().rounded_full().bg(p.yellow))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_size(px(font::MESSAGE))
                        .child(first_line(&item.first_line(), 200)),
                )
                .when(total > 1, |d| {
                    d.child(hint(format!("{} of {total}", position + 1), p).flex_none())
                })
                .child(
                    button("expand-decision")
                        .ghost()
                        .small()
                        .icon(icon("chevron-up"))
                        .tooltip("Expand"),
                )
                .on_click(cx.listener(expand)),
        )
    }
    /// The chat's model menu: every catalog model and every one the table names, by provider
    /// and model.
    pub(super) fn list_chat_models(&mut self) {
        let mut models: BTreeMap<(Provider, String), String> = self
            .shared
            .catalog
            .iter()
            .map(|model| ((model.provider, model.model.clone()), model.label.clone()))
            .collect();
        if let Some(snapshot) = self.shared.snapshot() {
            for profile in models::table_profiles(&snapshot.model_selection) {
                models
                    .entry((profile.provider, profile.model.clone()))
                    .or_insert_with(|| profile.model.clone());
            }
        }
        self.chat_models = Rc::new(models);
    }
    fn model_controls(&self, session: &Session, cx: &mut Context<Self>) -> Div {
        // An agent without a model is held; its menu asks for one instead of naming a model.
        let pinned = self.shared.selected_profile();
        let unchosen = pinned.is_none();
        let Some(profile) = pinned.or_else(|| {
            session.parent_id.is_some().then(|| ModelProfile {
                provider: session.provider,
                model: String::new(),
                effort: "high".into(),
            })
        }) else {
            return div();
        };
        let started = self
            .shared
            .runtime(&session.id)
            .is_some_and(|runtime| runtime.provider_session_id.is_some());
        let busy = session.status == Status::Working;
        let refused = self.shared.host.changes_refused();
        // A PR keeper agent keeps the model chosen in Models when it was created.
        let fixed = busy || session.role == Role::Keeper || refused.is_some();
        let models = self.chat_models.clone();
        // A model pinned before it left the catalog and the allowed list is still listed.
        let pinned = (!unchosen)
            .then(|| (profile.provider, profile.model.clone()))
            .filter(|key| !models.contains_key(key));
        let label = if unchosen {
            "Choose a model".to_owned()
        } else {
            let model = models
                .get(&(profile.provider, profile.model.clone()))
                .unwrap_or(&profile.model);
            format!("{} · {model}", profile.provider.label())
        };
        let session_id = session.id.clone();
        let current = profile.clone();
        let weak = cx.weak_entity();
        let model = button("chat-model")
            .ghost()
            .disabled(fixed)
            .label(label)
            .dropdown_caret(true)
            .tooltip(if let Some(refused) = &refused {
                refused.clone()
            } else if session.role == Role::Keeper {
                "The PR keeper's model comes from its row in Models → Who runs what".into()
            } else if busy {
                "Pause the active turn to change the model".into()
            } else {
                "Model for this agent only".into()
            })
            .dropdown_menu(move |mut menu, _, _| {
                let mut entries: Vec<_> = (models.iter())
                    .chain(pinned.iter().map(|key| (key, &key.1)))
                    .collect();
                entries.sort_by(|a, b| a.0.cmp(b.0));
                for ((provider, model), label) in entries {
                    let next = ModelProfile {
                        provider: *provider,
                        model: model.clone(),
                        effort: if *provider == current.provider {
                            current.effort.clone()
                        } else {
                            "high".into()
                        },
                    };
                    let session_id = session_id.clone();
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{} · {label}", provider.label()))
                            .checked(*provider == current.provider && *model == current.model)
                            .disabled(started && *provider != current.provider)
                            .on_click(move |_, w, c| {
                                let _ = weak.update(c, |v, c| {
                                    v.request(
                                        Command::ConfigureSession {
                                            session_id: session_id.clone(),
                                            profile: next.clone(),
                                        },
                                        w,
                                        c,
                                    )
                                });
                            }),
                    );
                }
                menu.scrollable(true).max_h(px(320.))
            });
        let efforts = models::effort_choices(
            &self.shared.catalog,
            profile.provider,
            &profile.model,
            &[&profile.effort],
        );
        let session_id = session.id.clone();
        let weak = cx.weak_entity();
        let effort = button("chat-effort")
            .ghost()
            .disabled(fixed)
            .label(effort_label(&profile.effort))
            .dropdown_caret(true)
            .tooltip("Reasoning effort for this agent only")
            .dropdown_menu(move |mut menu, _, _| {
                for effort in &efforts {
                    let next = ModelProfile {
                        effort: effort.clone(),
                        ..profile.clone()
                    };
                    let session_id = session_id.clone();
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(effort_label(effort))
                            .checked(*effort == profile.effort)
                            .on_click(move |_, w, c| {
                                let _ = weak.update(c, |v, c| {
                                    v.request(
                                        Command::ConfigureSession {
                                            session_id: session_id.clone(),
                                            profile: next.clone(),
                                        },
                                        w,
                                        c,
                                    )
                                });
                            }),
                    );
                }
                menu
            });
        let p = palette(is_dark(cx));
        div()
            .flex()
            .items_center()
            .child(model)
            .when(!unchosen, |d| d.child(effort))
            .children(self.shared.host.on_host().map(|on| {
                div()
                    .px_1()
                    .text_size(px(font::META))
                    .text_color(p.subtle)
                    .child(on)
            }))
    }
    /// While the host does not answer: the composer still works, and says when it sends.
    fn waiting_line(&self, session: &Session, p: Palette, cx: &App) -> Option<Div> {
        let frozen = self.shared.host.frozen(ui::now())?;
        // A message sent meanwhile waits with its id, and goes once the host answers.
        let sending = self.sending.contains(&session.id)
            || (self.transcript.read(cx)).sending_to(&session.id);
        let kept = match sending {
            true => "Waiting to send",
            false => "Draft kept",
        };
        Some(
            div()
                .w_full()
                .max_w(px(COLUMN))
                .px_1()
                .flex()
                .justify_between()
                .gap_2()
                .text_size(px(font::SMALL))
                .text_color(p.subtle)
                .child(div().text_ellipsis().child(frozen.composer))
                .child(div().flex_none().child(kept)),
        )
    }
    /// Who chose this agent's model and why, above the composer's model pills.
    fn chosen_by_line(&self, session: &Session, p: Palette) -> Option<Div> {
        let selection = self.shared.runtime(&session.id)?.selection.as_ref()?;
        let index = self.shared.index.as_ref()?;
        Some(
            div()
                .w_full()
                .max_w(px(COLUMN))
                .px_1()
                .text_size(px(font::SMALL))
                .text_color(p.subtle)
                .text_ellipsis()
                .child(models::chosen_by(selection, index)),
        )
    }
    fn composer(
        &self,
        session: &Session,
        window: &Window,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let sending = self.sending.contains(&session.id);
        let attached = self.files.attached(&session.id).to_vec();
        let empty = self.input.read(cx).value().trim().is_empty() && attached.is_empty();
        let unsendable = empty || sending || session.archived;
        div()
            .key_context("ChatComposer")
            .on_action(cx.listener(|v, _: &SendMessage, w, c| {
                if w.has_active_dialog(c)
                    || v.input
                        .update(c, |input, c| input.marked_text_range(w, c).is_some())
                {
                    c.propagate();
                    return;
                }
                v.send(w, c);
            }))
            .flex_none()
            .px_6()
            .pb_4()
            .pt_1()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .children(self.decisions(session, window, p, cx))
            .children(
                self.notices(session, p, cx)
                    .into_iter()
                    .map(|notice| notice.max_w(px(COLUMN))),
            )
            .children(self.agents_card(session, p, cx))
            .children(self.chosen_by_line(session, p))
            .children(self.waiting_line(session, p, cx))
            .child(
                div()
                    .w_full()
                    .max_w(px(COLUMN))
                    .flex()
                    .flex_col()
                    .rounded_xl()
                    .border_1()
                    .border_color(p.edge.opacity(edge::FIRM))
                    .bg(p.surface)
                    .px_3()
                    .pt_2()
                    .pb_2()
                    .when(!attached.is_empty(), |composer| {
                        composer.child(draft_files::pending(&attached, &session.id, p, cx))
                    })
                    .child(
                        Textarea::new(&self.input)
                            .on_paste({
                                let view = cx.weak_entity();
                                move |clipboard, window, cx| {
                                    (view.update(cx, |v, cx| v.paste(clipboard, window, cx)))
                                        .unwrap_or(false)
                                }
                            })
                            .w_full()
                            .appearance(false)
                            .bordered(false),
                    )
                    .child(
                        div()
                            .mt_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(self.model_controls(session, cx))
                            .child(
                                div()
                                    .flex()
                                    .gap_3()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(font::META))
                                            .text_color(p.subtle)
                                            .child("⏎ send · ⇧⏎ newline"),
                                    )
                                    .child(
                                        ui::icon_or_spinner(
                                            button("send").primary(),
                                            icon("arrow-up"),
                                            None,
                                            sending,
                                            gpui_component::Size::Small,
                                        )
                                        .disabled(unsendable)
                                        // The stock disabled arrow is too faint on its tint.
                                        .when(unsendable, |b| b.text_color(p.subtle))
                                        .tooltip("Send")
                                        .on_click(cx.listener(|v, _, w, c| v.send(w, c))),
                                    ),
                            ),
                    ),
            )
    }
}
impl AttachesFiles for Conversation {
    fn draft_files(&mut self) -> &mut DraftFiles {
        &mut self.files
    }
    fn files_checked(
        &mut self,
        session: String,
        refused: Vec<String>,
        send: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Why files were refused shows only with the conversation they were dropped on.
        if self.shared.selected.as_ref() == Some(&session) {
            self.refused_files = refused;
        }
        if let Some(body) = send {
            self.send_draft(session, body, window, cx);
        }
    }
}
impl Requests for Conversation {
    fn bridge(&self) -> &Bridge {
        &self.bridge
    }
    fn accept(
        &mut self,
        command: Command,
        reply: Result<Value, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Command::Send {
            id,
            recipient,
            body,
            attachments,
            uploads,
            ..
        } = &command
        {
            let stored = reply.is_ok();
            self.transcript
                .update(cx, |transcript, cx| transcript.sent(id, stored, window, cx));
            let words_alone = attachments.is_empty() && uploads.is_empty();
            if !words_alone {
                self.sending.remove(recipient);
            } else if !stored {
                self.restore_draft(recipient, body, window, cx);
            }
        }
        if let Err(error) = reply {
            return toast_error(error, window, cx);
        }
        let Command::Send {
            recipient,
            body,
            attachments,
            uploads,
            ..
        } = command
        else {
            return;
        };
        let selected = self.shared.selected.as_deref() == Some(&recipient);
        // Words alone left the composer as they were sent, so what is there now was typed after.
        if !attachments.is_empty() || !uploads.is_empty() {
            // A remote host's message carries uploads of the files attached, in their place.
            if !uploads.is_empty() || self.files.paths(&recipient) == attachments {
                self.files.clear(&recipient);
            }
            if selected && self.input.read(cx).value().as_str() == body {
                self.input
                    .update(cx, |input, cx| input.set_value("", window, cx));
            }
            if self.drafts.get(&recipient) == Some(&body) {
                self.drafts.remove(&recipient);
            }
        }
        if selected {
            self.transcript
                .update(cx, |transcript, cx| transcript.show_latest(window, cx));
        }
    }
}
impl Render for Conversation {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render_counts::count("Conversation");
        let p = palette(is_dark(cx));
        let Some(session) = self.shared.selected_session() else {
            return div();
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.base)
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(p.overlay))
            .on_drop(cx.listener(|v, paths: &ExternalPaths, w, c| {
                v.attach_files(paths.paths().to_vec(), w, c)
            }))
            .capture_key_down(cx.listener(|v, event: &KeyDownEvent, w, c| {
                v.typed_in_transcript(&event.keystroke, w, c)
            }))
            // A drag may end outside the transcript, and the selection layer ends it after us.
            .capture_any_mouse_up(cx.listener(|_, event: &MouseUpEvent, w, c| {
                if event.button == MouseButton::Left {
                    let view = c.entity();
                    w.defer(c, move |w, c| {
                        view.update(c, |v, c| v.transcript_released(w, c))
                    });
                }
            }))
            .children(self.lend_text_input(cx))
            .child(self.header.clone().cached(conversation_header::style()))
            .children(self.ticket_table(session, p, cx))
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .capture_any_mouse_down(cx.listener(|v, event: &MouseDownEvent, w, c| {
                        if event.button == MouseButton::Left {
                            v.transcript_pressed(w, c);
                        }
                    }))
                    .child(
                        (self.transcript.clone()).cached(StyleRefinement::default().size_full()),
                    ),
            )
            .child(self.composer(session, window, p, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::forget_settled;
    use std::collections::BTreeSet;
    use workspace_core::Attention;

    fn decision(id: &str, project: &str) -> Attention {
        Attention {
            id: id.to_owned(),
            project_id: project.to_owned(),
            session_id: "s".to_owned(),
            host: String::new(),
            operation_id: String::new(),
            prompt: "Which way?".to_owned(),
            options: Vec::new(),
            answer: None,
            repository_request: None,
            hand_check: None,
            route: Default::default(),
            card: None,
        }
    }

    #[test]
    fn a_minimized_card_survives_another_decision_arriving() {
        let mut minimized = BTreeSet::from(["p1".to_owned()]);
        forget_settled(&mut minimized, &[decision("a", "p1")]);
        forget_settled(&mut minimized, &[decision("a", "p1"), decision("b", "p1")]);
        assert!(minimized.contains("p1"));
    }

    #[test]
    fn the_last_decision_settling_expands_the_next() {
        let mut minimized = BTreeSet::from(["p1".to_owned(), "p2".to_owned()]);
        forget_settled(&mut minimized, &[decision("b", "p2")]);
        assert_eq!(minimized, BTreeSet::from(["p2".to_owned()]));
    }

    /// A window showing `selected`'s conversation through `bridge`, its composer focused.
    fn conversation_window<'a>(
        cx: &'a mut gpui::TestAppContext,
        bridge: crate::bridge::Bridge,
        index: std::rc::Rc<crate::WorkspaceIndex>,
        selected: &str,
    ) -> (
        gpui::Entity<super::Conversation>,
        &'a mut gpui::VisualTestContext,
    ) {
        use gpui::{AppContext as _, Focusable as _};
        // The host's replies wake the app from its client's thread.
        cx.executor().allow_parking();
        let home = tempfile::tempdir().unwrap();
        cx.update(|cx| {
            gpui_component::init(cx);
            cx.set_global(crate::Preferences::load(home.path()));
            cx.bind_keys([gpui::KeyBinding::new(
                "enter",
                crate::SendMessage,
                Some("ChatComposer > Input"),
            )]);
        });
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let inbox = cx.new(|cx| crate::inbox::Inbox::new(bridge.clone(), window, cx));
            let contexts = cx.new(|_| crate::context_view::Contexts::new(bridge.clone()));
            let conversation = cx.new(|cx| {
                let mut conversation =
                    super::Conversation::new(bridge, inbox, contexts, window, cx);
                let shared = crate::Shared {
                    index: Some(index),
                    selected: Some(selected.to_owned()),
                    ..Default::default()
                };
                conversation.share(shared, window, cx);
                conversation
            });
            made = Some(conversation.clone());
            gpui_component::Root::new(conversation, window, cx)
        });
        let conversation = made.unwrap();
        cx.update(|window, cx| {
            let composer = conversation.read(cx).input.focus_handle(cx);
            window.focus(&composer, cx);
            window.draw(cx).clear(cx);
        });
        (conversation, cx)
    }

    /// Two paused projects' coordinators, the first selected, on a host that holds every reply.
    /// Paused, a coordinator keeps a message without starting a turn.
    struct TwoHeld<'a> {
        _served: crate::bridge::tests::Served,
        conversation: gpui::Entity<super::Conversation>,
        cx: &'a mut gpui::VisualTestContext,
        index: std::rc::Rc<crate::WorkspaceIndex>,
        first: String,
        second: String,
    }
    impl<'a> TwoHeld<'a> {
        fn open(cx: &'a mut gpui::TestAppContext) -> Self {
            let served = crate::bridge::tests::serve(|host| {
                for name in ["First project", "Second project"] {
                    let project = host.create_project(name).unwrap();
                    let coordinator = (host.sessions().unwrap().into_iter())
                        .find(|s| s.project_id == project.id)
                        .unwrap();
                    (host.set_status(&coordinator.id, workspace_core::Status::Paused)).unwrap();
                }
            });
            let snapshot = (served.bridge)
                .ask_now(workspace_core::ask::snapshot())
                .unwrap();
            let (first, second) = (
                snapshot.sessions[0].id.clone(),
                snapshot.sessions[1].id.clone(),
            );
            let (bridge, held) = served.busy();
            held.store(true, std::sync::atomic::Ordering::Relaxed);
            let index = std::rc::Rc::new(crate::WorkspaceIndex::new(snapshot, Default::default()));
            let (conversation, cx) = conversation_window(cx, bridge, index.clone(), &first);
            TwoHeld {
                _served: served,
                conversation,
                cx,
                index,
                first,
                second,
            }
        }
        fn select(&mut self, session: &str) {
            let shared = crate::Shared {
                index: Some(self.index.clone()),
                selected: Some(session.to_owned()),
                ..Default::default()
            };
            let conversation = &self.conversation;
            self.cx.update(|window, cx| {
                conversation.update(cx, |conversation, cx| {
                    conversation.share(shared, window, cx)
                })
            });
        }
    }

    /// A message the host refuses while its conversation is out of view does not come back with
    /// that conversation's cached page when the human returns, however slow the host is.
    #[gpui::test]
    fn a_message_refused_out_of_view_stays_gone_on_return(cx: &mut gpui::TestAppContext) {
        let mut held = TwoHeld::open(cx);
        let transcript = held
            .cx
            .update(|_, cx| held.conversation.read(cx).transcript.clone());
        let shown = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|_, cx| transcript.read(cx).shown_receipts())
        };
        let message = workspace_core::Message {
            sequence: 0,
            id: "refused-out-of-view".into(),
            project_id: String::new(),
            sender: None,
            recipient: held.first.clone(),
            body: "Refused out of view.".into(),
            receipt: workspace_core::Receipt::Queued,
            created_at: 0,
            attachments: vec![],
            update: None,
        };
        held.cx.update(|window, cx| {
            transcript.update(cx, |transcript, cx| transcript.sending(message, window, cx))
        });
        let sending = [("Refused out of view.".to_owned(), "Sending".to_owned())];
        assert_eq!(shown(held.cx), sending);

        let (first, second) = (held.first.clone(), held.second.clone());
        held.select(&second);
        held.cx.update(|window, cx| {
            transcript.update(cx, |transcript, cx| {
                transcript.sent("refused-out-of-view", false, window, cx)
            })
        });
        held.select(&first);
        assert_eq!(shown(held.cx), Vec::<(String, String)>::new());
    }

    /// A send that waited for its dropped files' check goes as words alone once every file is
    /// refused. Words typed while the files were checked stay in the composer, and if the human
    /// moved to another conversation meanwhile, the send takes its own words out of the saved
    /// draft, so Enter there does not send them again.
    #[gpui::test]
    fn a_send_held_for_its_files_takes_only_its_own_words(cx: &mut gpui::TestAppContext) {
        use super::AttachesFiles as _;
        let mut held = TwoHeld::open(cx);
        let (first, second) = (held.first.clone(), held.second.clone());
        let conversation = held.conversation.clone();
        let typed = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| conversation.read(cx).input.read(cx).value().to_string())
        };
        let every_file_refused = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                conversation.update(cx, |conversation, cx| {
                    let refused = vec!["logs.txt could not be read".to_owned()];
                    let send = Some("Here are the logs.".to_owned());
                    conversation.files_checked(first.clone(), refused, send, window, cx);
                })
            })
        };

        held.cx
            .simulate_input("Here are the logs. And one more line.");
        every_file_refused(held.cx);
        assert_eq!(typed(held.cx), "Here are the logs. And one more line.");

        held.cx.update(|window, cx| {
            let input = conversation.read(cx).input.clone();
            input.update(cx, |input, cx| {
                input.set_value("Here are the logs.", window, cx)
            });
        });
        held.select(&second);
        every_file_refused(held.cx);
        let draft = held
            .cx
            .update(|_, cx| conversation.read(cx).drafts.get(&first).cloned());
        assert_eq!(
            draft, None,
            "the first conversation's draft was the send's own words"
        );
    }

    /// While a busy host holds every request, Enter in the composer shows the message sending
    /// and empties the composer in the frame of the key, before any reply, and a second
    /// message goes as well; once the host answers, both show as it stored them, and words
    /// typed since stay. A send from an older page shows on the newest. A message the host
    /// refuses goes back to the composer and leaves no row, however soon the refusal lands.
    #[gpui::test]
    fn a_sent_message_shows_at_once_while_a_busy_host_holds_it_and_comes_back_if_refused(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::atomic::Ordering;
        // Paused, the coordinator keeps the message without starting a turn, so the test never
        // runs a real provider.
        let served = crate::bridge::tests::serve(|host| {
            let project = host.create_project("Busy project").unwrap();
            let coordinator = (host.sessions().unwrap().into_iter())
                .find(|s| s.project_id == project.id)
                .unwrap();
            (host.set_status(&coordinator.id, workspace_core::Status::Paused)).unwrap();
        });
        let snapshot = (served.bridge)
            .ask_now(workspace_core::ask::snapshot())
            .unwrap();
        let coordinator = snapshot.sessions[0].id.clone();
        let (bridge, held) = served.busy();
        held.store(true, Ordering::Relaxed);
        let index = std::rc::Rc::new(crate::WorkspaceIndex::new(snapshot, Default::default()));
        let (conversation, cx) = conversation_window(cx, bridge, index, &coordinator);
        let typed = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| conversation.read(cx).input.read(cx).value().to_string())
        };
        let shown = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            cx.update(|_, cx| conversation.read(cx).transcript.read(cx).shown_receipts())
        };
        let row = |body: &str, receipt: &str| (body.to_owned(), receipt.to_owned());

        cx.simulate_input("Carry on with the next part.");
        cx.simulate_keystrokes("enter");
        assert_eq!(
            typed(cx),
            "",
            "the composer is free in the frame of the key"
        );
        assert_eq!(shown(cx), [row("Carry on with the next part.", "Sending")]);
        // The next message goes too, while the host still holds the first.
        cx.simulate_input("Then the tests.");
        cx.simulate_keystrokes("enter");
        assert_eq!(
            shown(cx),
            [
                row("Carry on with the next part.", "Sending"),
                row("Then the tests.", "Sending")
            ]
        );
        // The same words typed again stay when the host answers the first send.
        cx.simulate_input("Carry on with the next part.");

        held.store(false, Ordering::Relaxed);
        let answered = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut stored = vec![
            row("Carry on with the next part.", "Queued"),
            row("Then the tests.", "Queued"),
        ];
        while shown(cx) != stored {
            assert!(
                std::time::Instant::now() < answered,
                "the host never answered"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
        assert_eq!(typed(cx), "Carry on with the next part.");
        cx.update(|window, cx| {
            let input = conversation.read(cx).input.clone();
            input.update(cx, |input, cx| input.set_value("", window, cx));
        });

        // A message sent from an older page shows at once on the newest.
        held.store(true, Ordering::Relaxed);
        cx.update(|_, cx| {
            let transcript = conversation.read(cx).transcript.clone();
            transcript.update(cx, |transcript, _| transcript.read_older_page());
        });
        cx.simulate_input("From an older page.");
        cx.simulate_keystrokes("enter");
        let mut sending = stored.clone();
        sending.push(row("From an older page.", "Sending"));
        assert_eq!(shown(cx), sending);
        held.store(false, Ordering::Relaxed);
        stored.push(row("From an older page.", "Queued"));
        while shown(cx) != stored {
            assert!(
                std::time::Instant::now() < answered,
                "the host never answered"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
        let snapshot = (served.bridge)
            .ask_now(workspace_core::ask::snapshot())
            .unwrap();
        let runtime = (snapshot.runtimes.iter()).find(|r| r.session_id == coordinator);
        assert!(
            runtime.is_none_or(|r| r.last_started_at.is_none()),
            "no turn started"
        );

        // A message the host refuses leaves the transcript and is back in the composer.
        (served.bridge)
            .ask_now(workspace_core::ask::set_archived(coordinator.clone(), true))
            .unwrap();
        cx.simulate_input("One more thing.");
        cx.simulate_keystrokes("enter");
        let refused = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while typed(cx) != "One more thing." {
            assert!(
                std::time::Instant::now() < refused,
                "the host never refused"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
            cx.run_until_parked();
        }
        assert_eq!(shown(cx), stored);

        // A refusal that lands before the message's row is prepared leaves no row behind.
        let message = workspace_core::Message {
            sequence: 0,
            id: "refused-at-once".into(),
            project_id: snapshot.sessions[0].project_id.clone(),
            sender: None,
            recipient: coordinator.clone(),
            body: "Refused at once.".into(),
            receipt: workspace_core::Receipt::Queued,
            created_at: 0,
            attachments: vec![],
            update: None,
        };
        cx.update(|window, cx| {
            let transcript = conversation.read(cx).transcript.clone();
            transcript.update(cx, |transcript, cx| {
                transcript.sending(message, window, cx);
                transcript.sent("refused-at-once", false, window, cx);
            });
        });
        assert_eq!(shown(cx), stored);
    }
}
