//! Files dropped or pasted into a draft, for every composer that takes them: a project chat's
//! and the Assistant's. Each file is staged as a copy, checked by This Mac's host, shown as a
//! chip until the draft is sent, and uploaded first when the host is another Mac.
use super::*;
use gpui_component::button::ButtonVariants;
use staging::{Hold, Staging};
use ui::icon;

/// The files dropped on each draft that the host is still checking, and the send pressed on
/// each meanwhile, with the text it was pressed on.
#[derive(Default)]
struct DropChecks {
    checking: BTreeMap<String, usize>,
    waiting: BTreeMap<String, String>,
}
impl DropChecks {
    fn started(&mut self, draft: &str) {
        *self.checking.entry(draft.to_owned()).or_default() += 1;
    }
    /// Whether a send of `body` must wait for `draft`'s dropped files; it waits with that text.
    fn hold(&mut self, draft: &str, body: &str) -> bool {
        let holds = self.checking.contains_key(draft);
        if holds {
            self.waiting.insert(draft.to_owned(), body.to_owned());
        }
        holds
    }
    /// One of `draft`'s checks came back. Returns the text of the send to make now: one that
    /// waited for this, the last check. A failed check drops the waiting send for good.
    fn finished(&mut self, draft: &str, succeeded: bool) -> Option<String> {
        if let Some(count) = self.checking.get_mut(draft) {
            *count -= 1;
            if *count == 0 {
                self.checking.remove(draft);
            }
        }
        if !succeeded {
            self.waiting.remove(draft);
            return None;
        }
        (!self.checking.contains_key(draft))
            .then(|| self.waiting.remove(draft))
            .flatten()
    }
}

/// A composer's drafts' files, by draft: a project chat keeps one draft per session, the
/// Assistant one in all.
#[derive(Default)]
pub(super) struct DraftFiles {
    /// Files dropped on each draft, waiting to go with it.
    attached: BTreeMap<String, Vec<Attachment>>,
    /// The drafts' holds on their staged copies, by path. Dropped with the view, so no copy
    /// outlives its draft.
    staged: BTreeMap<PathBuf, Hold>,
    /// The names of each draft's pasted images still being saved or checked.
    pasting: BTreeMap<String, BTreeSet<String>>,
    checks: DropChecks,
}
impl DraftFiles {
    pub(super) fn attached(&self, draft: &str) -> &[Attachment] {
        self.attached.get(draft).map_or(&[], Vec::as_slice)
    }
    pub(super) fn paths(&self, draft: &str) -> Vec<PathBuf> {
        (self.attached(draft).iter())
            .map(|f| f.path.clone())
            .collect()
    }
    /// Holds on the copies of `paths`, which keep them until the host has read them, even if
    /// they are taken out of the draft meanwhile.
    pub(super) fn holds(&self, paths: &[PathBuf]) -> Vec<Hold> {
        (paths.iter())
            .filter_map(|path| self.staged.get(path).cloned())
            .collect()
    }
    /// Whether a send of `body` must wait for `draft`'s dropped files; it waits with that text.
    pub(super) fn hold(&mut self, draft: &str, body: &str) -> bool {
        self.checks.hold(draft, body)
    }
    pub(super) fn remove(&mut self, draft: &str, path: &std::path::Path) {
        if let Some(files) = self.attached.get_mut(draft) {
            files.retain(|a| a.path != path);
        }
        self.staged.remove(path);
    }
    /// Takes every file out of `draft`, as its send stored them.
    pub(super) fn clear(&mut self, draft: &str) {
        for file in self.attached.remove(draft).unwrap_or_default() {
            self.staged.remove(&file.path);
        }
    }
    /// A name for an image pasted into `draft`, free among its files and its pastes still
    /// being saved, which it joins.
    fn pasted_image_name(&mut self, draft: &str) -> String {
        let attached = self.attached.get(draft).map(Vec::as_slice);
        let pasting = self.pasting.entry(draft.to_owned()).or_default();
        let taken = |name: &str| {
            (attached.unwrap_or_default().iter()).any(|a| same_file_name(&a.name(), name))
                || pasting.iter().any(|pasted| same_file_name(pasted, name))
        };
        let name = staging::pasted_image_name(chrono::Local::now(), taken);
        pasting.insert(name.clone());
        name
    }
    /// Attaches the staged files the check accepted. Returns why any were refused and the text
    /// of a send held for this check, to make now; or why the check failed, which drops that
    /// send and keeps its draft to send again.
    fn checked(
        &mut self,
        draft: &str,
        staged: Vec<attachment_chips::Staged>,
        inspected: Result<Vec<Result<Attachment, String>>, String>,
    ) -> Result<(Vec<String>, Option<String>), String> {
        if let Some(pasting) = self.pasting.get_mut(draft) {
            for (path, _) in &staged {
                pasting.remove(path.to_string_lossy().as_ref());
            }
        }
        let inspected = inspected.inspect_err(|_| {
            self.checks.finished(draft, false);
        })?;
        let attached = self.attached.entry(draft.to_owned()).or_default();
        let (refused, holds) = attachment_chips::add_staged(attached, staged, inspected);
        (self.staged).extend(
            holds
                .into_iter()
                .map(|hold| (hold.path().to_path_buf(), hold)),
        );
        Ok((refused, self.checks.finished(draft, true)))
    }
}

/// A composer view that takes dropped and pasted files into its drafts.
pub(super) trait AttachesFiles: Requests {
    fn draft_files(&mut self) -> &mut DraftFiles;
    /// `draft`'s dropped files were checked: `refused` says why any were not attached, and
    /// `send` is the text of a send held for the check, to make now.
    fn files_checked(
        &mut self,
        draft: String,
        refused: Vec<String>,
        send: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
}

/// Adds dropped files to `draft` as copies made now, while macOS still lets this app read
/// them. Each refused file is named with its reason; the rest are still attached.
pub(super) fn attach_files<V: AttachesFiles>(
    view: &mut V,
    draft: String,
    paths: Vec<PathBuf>,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let staging = cx.global::<Staging>().clone();
    let staged = cx.background_spawn(async move {
        (paths.into_iter())
            .map(|path| {
                let copy = staging.stage(&path);
                (path, copy)
            })
            .collect()
    });
    attach_staged(view, draft, staged, window, cx);
}

/// Adds a pasted image to `draft` as a PNG, as a dropped file is.
fn attach_image<V: AttachesFiles>(
    view: &mut V,
    draft: String,
    image: Image,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let name = view.draft_files().pasted_image_name(&draft);
    let staging = cx.global::<Staging>().clone();
    let staged = cx.background_spawn(async move {
        let copy = staging.stage_image(&name, &image);
        vec![(PathBuf::from(name), copy)]
    });
    attach_staged(view, draft, staged, window, cx);
}

/// Takes a paste of copied files or an image into `draft`; text is left for the input.
pub(super) fn paste<V: AttachesFiles>(
    view: &mut V,
    draft: String,
    clipboard: &ClipboardItem,
    window: &mut Window,
    cx: &mut Context<V>,
) -> bool {
    match clipboard.entries().first() {
        Some(ClipboardEntry::ExternalPaths(paths)) => {
            attach_files(view, draft, paths.paths().to_vec(), window, cx)
        }
        Some(ClipboardEntry::Image(image)) => attach_image(view, draft, image.clone(), window, cx),
        _ => return false,
    }
    true
}

/// Has This Mac's host check the staged copies, whichever host shows, since the files are this
/// Mac's.
fn attach_staged<V: AttachesFiles>(
    view: &mut V,
    draft: String,
    staged: Task<Vec<attachment_chips::Staged>>,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    view.draft_files().checks.started(&draft);
    let inspector = match view.bridge().remote() {
        Some(_) => cx.global::<Hosts>().this_mac.clone(),
        None => view.bridge().clone(),
    };
    cx.spawn_in(window, async move |this, cx| {
        let staged = staged.await;
        let copies = (staged.iter())
            .filter_map(|(_, copy)| Some(copy.as_ref().ok()?.path().to_path_buf()))
            .collect();
        let inspected = match inspector.ask(ask::inspect_attachments(copies)) {
            Ok(reply) => reply.await,
            Err(error) => Err(error),
        };
        let _ = this.update_in(cx, |view, window, cx| {
            match view.draft_files().checked(&draft, staged, inspected) {
                Ok((refused, send)) => {
                    view.files_checked(draft, refused, send, window, cx);
                    cx.notify();
                }
                Err(error) => toast_error(error, window, cx),
            }
        });
    })
    .detach();
}

/// `draft`'s files waiting in the composer, each with a button to take it back out.
pub(super) fn pending<V: AttachesFiles>(
    attached: &[Attachment],
    draft: &str,
    p: Palette,
    cx: &mut Context<V>,
) -> Div {
    div()
        .pt_1()
        .pb_2()
        .flex()
        .flex_wrap()
        .gap_2()
        .children(attached.iter().enumerate().map(|(index, attachment)| {
            let (draft, path) = (draft.to_owned(), attachment.path.clone());
            attachment_chips::chip(
                ("pending-attachment", index),
                attachment,
                attachment_chips::Stored::Draft,
                p,
            )
            // Keeps a file's name clear of the remove button.
            .when(attachment.image.is_none(), |chip| chip.pr_7())
            .child(
                div().absolute().top(px(2.)).right(px(2.)).child(
                    button(("remove-attachment", index))
                        .ghost()
                        .xsmall()
                        .icon(icon("close"))
                        .tooltip(format!("Remove {}", attachment.name()))
                        .on_click(cx.listener(move |v, _, _, c| {
                            v.draft_files().remove(&draft, &path);
                            c.notify();
                        })),
                ),
            )
        }))
}

/// What a send to a remote host ended with: the command sent, or why the files could not be
/// uploaded, and the host's answer.
pub(super) type UploadedSend = (Result<Command, String>, Result<Value, String>);

/// Sends a message with this Mac's `files` to a remote host, which stores them from uploads:
/// uploads each, then sends the command `message` makes of the upload ids. A worker does both
/// from now on, so the message goes even if the view closes meanwhile, as when the app goes to
/// the background; the view only shows the answer. `holds` keep the copies until then.
pub(super) fn send_uploaded(
    bridge: Bridge,
    files: Vec<PathBuf>,
    holds: Vec<Hold>,
    message: impl FnOnce(Vec<String>) -> Command + Send + 'static,
) -> impl Future<Output = Option<UploadedSend>> + 'static {
    let (sender, answered) = async_channel::bounded(1);
    std::thread::spawn(move || {
        let _holds = holds;
        let uploads: Result<Vec<_>, _> = (files.iter())
            .map(|path| uploads::upload(&bridge, path))
            .collect();
        let send = uploads.map(message);
        let reply = (send.clone()).and_then(|send| bridge.request(send));
        let _ = sender.send_blocking((send, reply));
    });
    async move {
        let (send, reply) = answered.recv().await.ok()?;
        let answer = match reply {
            Ok(reply) => (reply.recv().await).unwrap_or_else(|_| Err("Host disconnected".into())),
            Err(error) => Err(error),
        };
        Some((send, answer))
    }
}

#[cfg(test)]
mod tests {
    use super::DropChecks;

    #[test]
    fn a_send_pressed_while_files_are_checked_goes_with_its_own_text_after_the_last_check() {
        let mut checks = DropChecks::default();
        assert!(!checks.hold("s", "Now"), "nothing is being checked");
        checks.started("s");
        checks.started("s");
        assert!(checks.hold("s", "Look at these"));
        assert!(
            !checks.hold("t", "Elsewhere"),
            "another session's send goes at once"
        );
        assert_eq!(
            checks.finished("s", true),
            None,
            "a check is still on its way"
        );
        assert_eq!(checks.finished("s", true).as_deref(), Some("Look at these"));
        assert_eq!(checks.finished("s", true), None, "it went once");
    }

    #[test]
    fn a_failed_check_drops_the_waiting_send_and_no_later_drop_makes_it() {
        let mut checks = DropChecks::default();
        checks.started("s");
        checks.started("s");
        assert!(checks.hold("s", "Look at these"));
        assert_eq!(checks.finished("s", false), None);
        assert_eq!(
            checks.finished("s", true),
            None,
            "the other check sends nothing"
        );
        checks.started("s");
        assert_eq!(checks.finished("s", true), None, "nor does a later drop");
    }
}
