//! The pane docked under the conversation: its tabs, and what the human does in them. It is the
//! app's, not a window's or a host's, so switching projects or hosts leaves its shells running.
use super::{
    CloseTab, LargerText, NewTab, OriginalText, SmallerText,
    engine::{Engine, Event, Frame, Link, Request},
    folders::{self, Kind, Place},
    glyphs::{Glyphs, Shapes},
    limits,
    screen::{self, Layout, Screen},
    session::{HangUps, Login, Refused, Session, Shell, Slots, process_name},
};
use crate::{
    dialogs::Dialogs as _,
    palette::{palette, ui_font},
    shared::{Shared, toast_error},
    ui::{font, icon},
};
use ghostty_vt::{Error, Size as Grid, Theme};
use gpui::{prelude::*, *};
use gpui_component::{
    Disableable, Sizable,
    button::{Button, ButtonVariants as _},
    input,
    menu::{DropdownMenu as _, PopupMenuItem},
    tooltip::Tooltip,
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use workspace_core::{
    Role, WorkspaceIndex,
    login_shell::{LoginShell, TerminalSize},
};

#[cfg(test)]
pub(super) mod tests;

const TEXT_SIZE: f32 = 12.5;
const TEXT_SIZES: Range<f32> = 8.0..32.0;
const HEIGHT: f32 = 300.;
const LOWEST: f32 = 120.;
const CONVERSATION: f32 = 480.;
const TABS_HEIGHT: f32 = 32.;
/// How often the tabs are asked whether they respond and what they run.
const LOOK: Duration = Duration::from_millis(500);

pub(super) const FULL: &str = "8 terminals are open, the most Wiffletree runs. Close one first.";
pub(super) const ENDED: &str = "This shell has ended.";
const STUCK: &str = "This terminal is not responding.";
const FAILED: &str = "The terminal failed, so its shell was ended.";
const NOT_READING: &str = "The program is not reading what you type";
const TOO_LONG: &str = "That is too long to paste. The most is 1 MB.";
const BUSY: &str = "The terminal is busy, so that was not sent.";

const ARCHIVED: &str = "This project is archived. Restore it to open a terminal in it.";
const NOT_PASTED: &str = "Another terminal was on show, so that was not pasted.";

/// The pane is always Tidal's dark terminal, whatever theme the window shows.
pub(super) mod colors {
    use gpui::{Hsla, rgb, rgba};
    pub(in crate::terminal) fn screen() -> Hsla {
        rgb(0x1A262D).into()
    }
    pub(in crate::terminal) fn tabs() -> Hsla {
        rgb(0x22373E).into()
    }
    pub(in crate::terminal) fn text() -> Hsla {
        rgb(0xF3F2ED).into()
    }
    pub(in crate::terminal) fn tab_text() -> Hsla {
        rgb(0xAFBFBC).into()
    }
    pub(in crate::terminal) fn muted() -> Hsla {
        rgb(0x829B99).into()
    }
    pub(in crate::terminal) fn plus() -> Hsla {
        rgb(0xE6977E).into()
    }
    pub(in crate::terminal) fn running() -> Hsla {
        rgb(0xA0CBB0).into()
    }
    pub(in crate::terminal) fn link() -> Hsla {
        rgb(0x9AC4D8).into()
    }
    pub(in crate::terminal) fn selection() -> Hsla {
        rgba(0x86C1BC52).into()
    }
}

fn theme() -> Theme {
    let color = |hex: u32| ghostty_vt::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
    let plain = [
        0x22373E, 0xFFA6B8, 0xA0CBB0, 0xE4C17A, 0x9AC4D8, 0xD9B8DE, 0x86C1BC, 0xD5DAD6,
    ];
    let bright = [
        0x829B99, 0xFFC2CE, 0xBFE0CB, 0xF0D6A3, 0xBCDCEB, 0xE8D0EC, 0xAADAD5, 0xF3F2ED,
    ];
    let mut ansi = [color(0); 16];
    for (slot, hex) in ansi.iter_mut().zip(plain.into_iter().chain(bright)) {
        *slot = color(hex);
    }
    Theme {
        foreground: color(0xF3F2ED),
        background: color(0x1A262D),
        cursor: color(0xF3F2ED),
        ansi,
    }
}

type StartShell = Arc<dyn Fn(&Path, TerminalSize) -> anyhow::Result<Arc<dyn Shell>> + Send + Sync>;
type MakeEngine = Arc<dyn Fn(Grid) -> Result<Box<dyn Engine>, Error> + Send + Sync>;

/// What the pane starts in a tab. Tests give their own.
#[derive(Clone)]
pub(super) struct Starts {
    pub(super) shell: StartShell,
    pub(super) engine: MakeEngine,
}

impl Default for Starts {
    fn default() -> Self {
        Self {
            shell: Arc::new(|folder, size| {
                // A project's folder is made when its coordinator first runs.
                anyhow::ensure!(folder.is_dir(), "{} is not there yet", folder.display());
                let shell = Login::start(&LoginShell::of_current_user()?, folder, size)?;
                Ok(Arc::new(shell))
            }),
            engine: Arc::new(|size| {
                let engine = super::engine::Ghostty::new(size, &theme())?;
                Ok(Box::new(engine))
            }),
        }
    }
}

enum State {
    Starting,
    Running(Session),
    /// What to say in the shell's place.
    Ended(String),
}

struct Tab {
    id: u64,
    project: String,
    place: Place,
    state: State,
    /// The program in the foreground, when it is not the shell.
    program: Option<String>,
    unresponsive: bool,
    notice: Option<&'static str>,
    shapes: Shapes,
    sent_size: Option<Grid>,
    frame: Option<Arc<Frame>>,
    /// The frame that was last drawn, which may not be the newest.
    shown_frame: Option<Arc<Frame>>,
}

impl Tab {
    fn session(&self) -> Option<&Session> {
        match &self.state {
            State::Running(session) => Some(session),
            _ => None,
        }
    }
}

/// A frame that waits this long to be drawn is worth a line in a development build's log.
const OVERDUE: Duration = Duration::from_secs(2);

/// How long the newest frame has waited to be drawn while the window was visible.
#[derive(Default)]
struct Overdue {
    since: Option<Instant>,
    said: bool,
}

impl Overdue {
    /// Whether to say so now: once for each wait.
    fn is_due(&mut self, visible: bool, now: Instant) -> bool {
        if !visible {
            *self = Self::default();
            return false;
        }
        let since = *self.since.get_or_insert(now);
        let due = now - since >= OVERDUE;
        due && !std::mem::replace(&mut self.said, due)
    }
}

/// The pane was shown, hidden or resized: the header and the window draw again.
pub(crate) struct Toggled;
impl EventEmitter<Toggled> for Pane {}

/// Asks the window for the conversation, which the pane shows below.
pub(crate) struct Summoned;
impl EventEmitter<Summoned> for Pane {}

/// What the pane needs of the window that shows This Mac.
#[derive(Clone, Default)]
struct Shown {
    index: Option<Rc<WorkspaceIndex>>,
    session: Option<String>,
    project: Option<String>,
    /// The window shows the conversation, not another page.
    conversation: bool,
}

pub(crate) struct Pane {
    starts: Starts,
    slots: Slots,
    hang_ups: HangUps,
    tabs: Vec<Tab>,
    next_id: u64,
    /// The tab on show in each project.
    active: HashMap<String, u64>,
    shown: Shown,
    open: bool,
    height: f32,
    text_size: f32,
    focus: FocusHandle,
    layout: Option<Layout>,
    marked: Option<String>,
    pressed: bool,
    selecting: bool,
    /// The link on show where ⌘ was pressed, which a release at the same place opens.
    link_pressed: Option<Link>,
    /// The tab in the last drawn frame.
    drawn: Option<u64>,
    /// The tab the human gave the keyboard to. Another on show in its place takes none.
    held: Option<u64>,
    /// While an input method composes: the tab it does so for, or none that takes keys. What it
    /// settles on goes to no other.
    composing: Option<Option<u64>>,
    /// The tab whose program was last told it has the focus.
    told_focus: Option<u64>,
    /// The window that gave the pane its focus, which it is given up in.
    focused_in: Option<AnyWindowHandle>,
    overdue: Overdue,
    glyphs: Glyphs,
    /// No shell starts any more.
    quitting: Arc<AtomicBool>,
    /// The projects that were in sight when last told.
    in_sight: HashSet<String>,
    was_full: bool,
    /// The human asked for the pane on another page, and the window is on its way to this one.
    arriving: bool,
    #[cfg(test)]
    draws: usize,
    /// Whether the cursor was last drawn as that of a tab that takes the keys.
    #[cfg(test)]
    pub(super) drew_active_cursor: bool,
    scroll_rest: f32,
    resizing: Rc<Cell<Option<(Pixels, f32)>>>,
    epoch: Instant,
    /// When the next frame may be drawn.
    next_draw: Instant,
    /// The draw that waits, and until when. Dropped, it is no longer asked for.
    draw_waits: Option<(Instant, Task<()>)>,
    /// The next frame is drawn without a rest.
    hurried: bool,
    home: PathBuf,
    _looking: Task<()>,
}

/// The app's pane.
pub(crate) struct Terminals(pub(crate) Entity<Pane>);
impl Global for Terminals {}

impl Pane {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        Self::with(Starts::default(), home, cx)
    }

    pub(super) fn with(starts: Starts, home: PathBuf, cx: &mut Context<Self>) -> Self {
        let looking = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                let Ok(shells) = this.update(cx, |pane, cx| pane.look(cx)) else {
                    return;
                };
                // Asking about a shell makes system calls, which the window does not wait for.
                let found = cx.background_spawn(async move { running_programs(shells) });
                let found = found.await;
                if this.update(cx, |pane, cx| pane.found(found, cx)).is_err() {
                    return;
                }
            }
        });
        Self {
            starts,
            slots: Slots::default(),
            hang_ups: HangUps::default(),
            tabs: Vec::new(),
            next_id: 1,
            active: HashMap::new(),
            shown: Shown::default(),
            open: false,
            height: HEIGHT,
            text_size: TEXT_SIZE,
            focus: cx.focus_handle(),
            layout: None,
            marked: None,
            pressed: false,
            selecting: false,
            link_pressed: None,
            drawn: None,
            held: None,
            composing: None,
            told_focus: None,
            focused_in: None,
            overdue: Overdue::default(),
            glyphs: Glyphs::default(),
            quitting: Arc::default(),
            in_sight: HashSet::new(),
            was_full: false,
            arriving: false,
            #[cfg(test)]
            draws: 0,
            #[cfg(test)]
            drew_active_cursor: false,
            scroll_rest: 0.,
            resizing: Rc::default(),
            epoch: Instant::now(),
            next_draw: Instant::now(),
            draw_waits: None,
            hurried: false,
            home,
            _looking: looking,
        }
    }

    /// What the window that shows This Mac shows now.
    pub(crate) fn share(&mut self, shared: &Shared, cx: &mut Context<Self>) {
        let session = shared.selected.clone();
        let project = shared.project_id();
        let moved = session != self.shown.session || project != self.shown.project;
        self.shown = Shown {
            index: shared.index.clone(),
            session,
            project,
            conversation: shared.page == crate::Page::Conversation,
        };
        if moved {
            cx.notify();
        }
        self.end_out_of_sight(cx);
        self.check_held(cx);
    }

    /// Ends the tabs of a project that was archived: no shell runs where it cannot be seen.
    fn end_out_of_sight(&mut self, cx: &mut Context<Self>) {
        let Some(index) = &self.shown.index else {
            return;
        };
        let root = |role| role == Role::ProjectOrchestrator;
        let in_sight: HashSet<String> = (index.snapshot().sessions.iter())
            .filter(|session| root(session.role) && !session.archived)
            .map(|session| session.project_id.clone())
            .collect();
        let before = std::mem::replace(&mut self.in_sight, in_sight);
        let gone =
            |tab: &&Tab| before.contains(&tab.project) && !self.in_sight.contains(&tab.project);
        let gone: Vec<u64> = self.tabs.iter().filter(gone).map(|tab| tab.id).collect();
        for id in gone {
            self.remove(id, cx);
        }
    }

    /// The projects with tabs that archiving a session takes out of sight: the project it leads
    /// and, for a parent, its open children, which are archived with it.
    pub(super) fn projects_of(&self, session: &str) -> Vec<String> {
        let Some(index) = self.shown.index.as_ref() else {
            return vec![];
        };
        let Some(session) = index.session(session) else {
            return vec![];
        };
        if session.role != Role::ProjectOrchestrator {
            return vec![];
        }
        let snapshot = index.snapshot();
        let open = |project: &str| {
            (snapshot.sessions.iter()).any(|s| {
                s.project_id == project && s.role == Role::ProjectOrchestrator && !s.archived
            })
        };
        let children = (snapshot.child_projects(&session.project_id))
            .filter(|child| open(&child.id))
            .map(|child| child.id.clone());
        std::iter::once(session.project_id.clone())
            .chain(children)
            .filter(|project| self.tabs.iter().any(|tab| tab.project == *project))
            .collect()
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Its height in a window, which may have shrunk since it was set.
    pub(crate) fn height(&self, window: &Window) -> Pixels {
        px(self.height.min(highest(window)))
    }

    /// The Terminal button.
    pub(crate) fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.hide(window, cx);
        } else {
            self.show(window, cx);
        }
    }

    /// ⌃`: shows and focuses the pane, or hides it when it has the focus.
    pub(crate) fn summon(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_keyboard = self.focus.is_focused(window) && self.held == self.shown_id(cx);
        if self.open && self.shown.conversation && has_keyboard {
            self.hide(window, cx);
        } else {
            self.show(window, cx);
        }
    }

    /// With no conversation selected there is nothing to show it below.
    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown.session.is_none() {
            return;
        }
        // Asked for on another page, it takes the keyboard once the window shows this one.
        self.arriving = !self.shown.conversation;
        if self.arriving {
            cx.emit(Summoned);
        }
        self.open = true;
        if self.active_tab().is_none() {
            self.new_tab_here(window, cx);
        }
        self.take_focus(window, cx);
        cx.emit(Toggled);
        cx.notify();
    }

    /// The window shows the conversation that the human's asking for the pane led to.
    pub(super) fn arrive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.arriving) {
            self.take_focus(window, cx);
        }
    }

    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        self.check_held(cx);
        if self.focus.is_focused(window) {
            window.blur(cx);
        }
        cx.emit(Toggled);
        cx.notify();
    }

    /// The human's own click in the pane, or their asking for it: the tab on show gets the keys.
    fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shown.conversation {
            return;
        }
        self.held = self.shown_id(cx);
        self.focused_in = Some(window.window_handle());
        if self.composing != Some(self.held) {
            self.marked = None;
        }
        let had_focus = self.focus.is_focused(window);
        window.focus(&self.focus, cx);
        if had_focus {
            self.tell_focus(self.held);
        }
        // Its cursor is drawn as that of the tab that takes the keys.
        cx.notify();
    }

    /// The tab on show: the project's active one, while the window shows the pane.
    fn shown_id(&self, cx: &App) -> Option<u64> {
        let visible = self.open && self.shown.conversation && super::is_here(cx);
        self.active_tab().map(|tab| tab.id).filter(|_| visible)
    }

    /// Gives the keyboard up once another tab, or none, is on show than the one it was given to.
    /// What is typed then reaches no shell until the human clicks the pane or asks for it.
    pub(super) fn check_held(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown_id(cx);
        if shown.is_none() && self.drawn.take().is_some() {
            cx.notify();
        }
        if self.held != shown {
            self.give_up(cx);
        }
    }

    /// The human gave the keyboard to something else in the window, by a press outside the pane or
    /// a key while the pane has no focus. Not through a dialog, which gives it back as it closes:
    /// what comes between that and the dialog is the human's too.
    pub(super) fn used_elsewhere(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !super::has_dialog(window, cx) {
            self.give_up(cx);
        }
    }

    /// A key is about to be pressed in the window.
    pub(super) fn key_in_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window) {
            return;
        }
        // What was being composed goes on where the focus is now, not here.
        if window.focused(cx).is_some() {
            self.composing = None;
        }
        self.used_elsewhere(window, cx);
    }

    fn give_up(&mut self, cx: &mut Context<Self>) {
        if self.held.is_none() {
            return;
        }
        (self.held, self.marked, self.link_pressed) = (None, None, None);
        (self.pressed, self.selecting) = (false, false);
        self.tell_focus(None);
        self.blur_later(cx);
        cx.notify();
    }

    /// Deferred, because most of what changes the tab on show has no window to blur.
    fn blur_later(&self, cx: &mut Context<Self>) {
        let (Some(window), focus) = (self.focused_in, self.focus.clone()) else {
            return;
        };
        let pane = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let held = pane.read_with(cx, |pane, _| pane.held.is_some());
                if focus.is_focused(window) && !held.unwrap_or(false) {
                    window.blur(cx);
                }
            });
        });
    }

    fn tell_focus(&mut self, id: Option<u64>) {
        if self.told_focus == id {
            return;
        }
        for (id, gained) in [(self.told_focus, false), (id, true)] {
            let tab = id.and_then(|id| self.tab(id));
            if let Some(session) = tab.as_deref().and_then(Tab::session) {
                let _ = session.request(Request::Focus(gained));
            }
        }
        self.told_focus = id;
    }

    fn active_index(&self) -> Option<usize> {
        let project = self.shown.project.as_ref()?;
        let id = self.active.get(project)?;
        self.tabs.iter().position(|tab| tab.id == *id)
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.active_index().map(|index| &self.tabs[index])
    }

    fn tab(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    /// Why no more tabs may open, if none may.
    pub(super) fn full(&self) -> Option<&'static str> {
        (self.slots.used() >= limits::SHELLS).then_some(FULL)
    }

    /// Opens a tab in the folder of the conversation the window shows.
    pub(super) fn new_tab_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let place = match (&self.shown.index, &self.shown.session) {
            (Some(index), Some(session)) => {
                folders::of_session(index.snapshot(), session, &self.home)
            }
            _ => return,
        };
        if let Some(project) = self.shown.project.clone() {
            self.new_tab(project, place, window, cx);
        }
    }

    fn new_tab(
        &mut self,
        project: String,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let archived = (!self.in_sight.contains(&project)).then_some(ARCHIVED);
        if let Some(why) = self.full().or(archived) {
            return toast_error(why, window, cx);
        }
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab {
            id,
            project: project.clone(),
            place,
            state: State::Starting,
            program: None,
            unresponsive: false,
            notice: None,
            shapes: Shapes::default(),
            sent_size: None,
            frame: None,
            shown_frame: None,
        });
        // Opened from a menu that another project has come under since, it is not the one on show.
        let shows = self.shown.project.as_ref() == Some(&project);
        self.active.insert(project, id);
        self.start(id, cx);
        if shows {
            self.take_focus(window, cx);
        }
        cx.notify();
    }

    /// Starts a tab's shell and its engine thread, away from the window's thread.
    fn start(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.quitting.load(Ordering::SeqCst) {
            return;
        }
        let Some(slot) = self.slots.take() else {
            if let Some(tab) = self.tab(id) {
                tab.state = State::Ended(FULL.into());
            }
            return;
        };
        let grid = self.layout.map_or(
            Grid {
                columns: 80,
                rows: 24,
                cell_width: 8,
                cell_height: 18,
            },
            |layout| layout.grid(),
        );
        let Starts { shell, engine } = self.starts.clone();
        let Some(tab) = self.tab(id) else {
            return;
        };
        tab.state = State::Starting;
        tab.sent_size = Some(grid);
        tab.frame = None;
        tab.shapes = Shapes::default();
        tab.unresponsive = false;
        let folder = tab.place.path.clone();
        let size = TerminalSize {
            rows: grid.rows,
            columns: grid.columns,
        };
        let quitting = self.quitting.clone();
        let hold = self.hang_ups.hold();
        let started = cx.background_spawn(async move {
            let shell = shell(&folder, size)?;
            // A quit that began meanwhile waits for this, and the window may not run again.
            if quitting.load(Ordering::SeqCst) {
                shell.hang_up();
                anyhow::bail!("Wiffletree is quitting");
            }
            Ok((shell, hold))
        });
        let hang_ups = self.hang_ups.clone();
        cx.spawn(async move |this, cx| {
            let started = started.await;
            let woken = this.update(cx, |pane, cx| {
                let (shell, _hold) = match started {
                    Ok(started) => started,
                    Err(error) => {
                        if let Some(tab) = pane.tab(id) {
                            tab.state = State::Ended(format!("No shell started: {error:#}."));
                        }
                        cx.notify();
                        return None;
                    }
                };
                // A tab closed meanwhile drops the session, which ends the shell.
                let (session, woken) = Session::start(shell, move || engine(grid), slot, hang_ups);
                let tab = pane.tab(id)?;
                tab.state = State::Running(session);
                tab.sent_size = None;
                if pane.told_focus == Some(id) {
                    pane.told_focus = None;
                    pane.tell_focus(Some(id));
                }
                cx.notify();
                Some(woken)
            });
            let Ok(Some(woken)) = woken else {
                return;
            };
            while woken.recv().await.is_ok() {
                if this.update(cx, |pane, cx| pane.heard(id, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// A tab has a new frame or events.
    fn heard(&mut self, id: u64, cx: &mut Context<Self>) {
        let shows = self.active_tab().is_some_and(|tab| tab.id == id) && self.open;
        let Some(tab) = self.tab(id) else {
            return;
        };
        let Some(session) = tab.session() else {
            return;
        };
        let (frame, events) = (session.frame(), session.events());
        tab.frame = frame;
        let mut closed = false;
        for event in events {
            match event {
                Event::Copied(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Event::ConfirmPaste(text) => self.confirm_paste(id, text, cx),
                Event::InputRefused => {
                    if let Some(tab) = self.tab(id) {
                        tab.notice = Some(NOT_READING);
                    }
                }
                Event::Exited => closed = true,
                Event::Failed => self.end_tab(id, FAILED.into(), cx),
            }
        }
        if closed {
            self.remove(id, cx);
        }
        if closed {
            cx.notify();
        } else if shows {
            self.draw_soon(cx);
        }
    }

    /// Ends a tab's shell and leaves words in its place.
    fn end_tab(&mut self, id: u64, why: String, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab(id) {
            // Dropping the session hangs the shell up, from outside the engine thread.
            tab.state = State::Ended(why);
            tab.frame = None;
            tab.program = None;
            tab.unresponsive = false;
            cx.notify();
        }
    }

    fn remove(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let tab = self.tabs.remove(index);
        if self.active.get(&tab.project) == Some(&id) {
            let mut others = self
                .tabs
                .iter()
                .filter(|other| other.project == tab.project);
            match others.next_back() {
                Some(other) => self.active.insert(tab.project.clone(), other.id),
                None => self.active.remove(&tab.project),
            };
        }
        if self.active_tab().is_none() && self.open {
            self.open = false;
            cx.emit(Toggled);
        }
        self.check_held(cx);
        cx.notify();
    }

    /// Ends the shell of a tab that does not respond, or that ended, and starts another in it.
    pub(super) fn restart(&mut self, id: u64, cx: &mut Context<Self>) {
        self.end_tab(id, ENDED.into(), cx);
        self.start(id, cx);
        cx.notify();
    }

    fn look(&mut self, cx: &mut Context<Self>) -> Vec<(u64, Arc<dyn Shell>)> {
        if self.has_changed() {
            cx.notify();
        }
        if super::IS_DEVELOPMENT {
            self.log_overdue(cx);
        }
        self.shells()
    }

    /// Says when the newest frame has waited long to be drawn in a window that is visible. What
    /// the terminal shows is not said.
    fn log_overdue(&mut self, cx: &mut Context<Self>) {
        let waits = self.shown_id(cx).is_some() && self.has_undrawn();
        let Some(window) = self.focused_in.filter(|_| waits) else {
            self.overdue = Overdue::default();
            return;
        };
        let pane = cx.weak_entity();
        cx.defer(move |cx| {
            let state = window.update(cx, |_, window, _| {
                (window.is_visible(), window.is_window_active())
            });
            let Ok((visible, active)) = state else {
                return;
            };
            let _ = pane.update(cx, |pane, _| {
                if pane.overdue.is_due(visible, Instant::now()) {
                    let rest = pane.next_draw.saturating_duration_since(Instant::now());
                    eprintln!(
                        "Terminal: a frame was not drawn for over {OVERDUE:?}: window active \
                         {active}, a draw waits {}, for {rest:?}",
                        pane.draw_waits.is_some()
                    );
                }
            });
        });
    }

    /// Whether what nothing tells of has changed: what does not respond, and whether there is room.
    fn has_changed(&mut self) -> bool {
        let mut changed = false;
        for tab in &mut self.tabs {
            let unresponsive = tab.session().is_some_and(Session::is_unresponsive);
            changed |= std::mem::replace(&mut tab.unresponsive, unresponsive) != unresponsive;
        }
        // A thread left behind that returned makes room again.
        let full = self.full().is_some();
        changed |= std::mem::replace(&mut self.was_full, full) != full;
        changed
    }

    fn shells(&self) -> Vec<(u64, Arc<dyn Shell>)> {
        let shell = |tab: &Tab| Some((tab.id, tab.session()?.shell()));
        self.tabs.iter().filter_map(shell).collect()
    }

    fn found(&mut self, found: Vec<(u64, Option<String>)>, cx: &mut Context<Self>) {
        for (id, program) in found {
            if let Some(tab) = self.tab(id)
                && tab.program != program
            {
                tab.program = program;
                cx.notify();
            }
        }
    }

    fn close_keyed(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.keyed_id(cx) {
            self.close(id, window, cx);
        }
    }

    /// The ✕ of a tab, and ⌘W: asks first while a program runs in it.
    fn close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        let Some(session) = tab.session() else {
            return self.remove(id, cx);
        };
        let (shell, place) = (session.shell(), tab.place.name.clone());
        let found = cx.background_spawn(async move { running_programs(vec![(id, shell)]) });
        cx.spawn_in(window, async move |this, cx| {
            let program = found.await.pop().and_then(|(_, program)| program);
            let _ = this.update_in(cx, |pane, window, cx| match program {
                None => pane.remove(id, cx),
                Some(program) => {
                    let weak = cx.weak_entity();
                    let question = format!("{program} is still running in {place}. Close it?");
                    window.show_alert_dialog(cx, move |dialog, _, _| {
                        let weak = weak.clone();
                        dialog
                            .title("Close this terminal?")
                            .confirm()
                            .ok_text("Close")
                            .child(question.clone())
                            .on_ok(move |_, _, cx| {
                                let _ = weak.update(cx, |pane, cx| pane.remove(id, cx));
                                true
                            })
                    });
                }
            });
        })
        .detach();
    }

    /// The shells of these projects' tabs, or of all of them, with the names of their tabs.
    pub(super) fn shells_of(&self, projects: Option<&[String]>) -> Vec<(Arc<dyn Shell>, String)> {
        let shell = |tab: &Tab| Some((tab.session()?.shell(), tab.place.name.clone()));
        (self.tabs.iter())
            .filter(|tab| projects.is_none_or(|projects| projects.contains(&tab.project)))
            .filter_map(shell)
            .collect()
    }

    /// No shell starts from now on.
    pub(super) fn stop_starting(&self) {
        self.quitting.store(true, Ordering::SeqCst);
    }

    /// The tab that keys, pastes and an input method's text go to: the one the human gave the
    /// keyboard to, while it is both on show and what the last frame drew. With none, they go
    /// nowhere.
    fn keyed_id(&self, cx: &App) -> Option<u64> {
        let shown = self.shown_id(cx)?;
        (self.held == Some(shown) && self.drawn == Some(shown)).then_some(shown)
    }

    /// The tab the pointer acts on, which needs no keyboard: the one that is on show and drawn.
    fn pointed_session(&self, cx: &App) -> Option<&Session> {
        let shown = self.shown_id(cx).filter(|id| self.drawn == Some(*id))?;
        (self.tabs.iter().find(|tab| tab.id == shown)).and_then(Tab::session)
    }

    /// Ends every shell.
    pub(super) fn end_all(&mut self, cx: &mut Context<Self>) -> HangUps {
        self.tabs.clear();
        self.active.clear();
        self.open = false;
        self.check_held(cx);
        cx.emit(Toggled);
        cx.notify();
        self.hang_ups.clone()
    }

    fn ask(&mut self, request: Request, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.keyed_id(cx).and_then(|id| self.tab(id)) else {
            return false;
        };
        let Some(session) = tab.session() else {
            return false;
        };
        let types = matches!(
            request,
            Request::Key(_) | Request::Text(_) | Request::Paste { .. }
        );
        let refused = session.request(request).err();
        let notice = refused.map(|refused| match refused {
            Refused::Busy => BUSY,
            Refused::TooLong => TOO_LONG,
        });
        if tab.notice != notice {
            tab.notice = notice;
            cx.notify();
        }
        if types {
            self.hurry(cx);
        }
        refused.is_none()
    }

    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keyed = self.keyed_id(cx);
        // Nor what settles something that an input method composes for another tab.
        let for_another = self.composing.is_some_and(|tab| tab != keyed);
        if self.marked.is_some() || keyed.is_none() || for_another {
            return;
        }
        if let Some(request) = screen::key_request(event) {
            self.ask(request, cx);
            cx.stop_propagation();
        }
    }

    fn paste(&mut self, _: &input::Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if text.len() > limits::PASTE_ASKS && text.len() <= limits::PASTE_MOST {
            let Some(id) = self.keyed_id(cx) else {
                return;
            };
            let question = format!("It is {} KB long.", text.len() >> 10);
            return self.ask_to_paste(id, text, question, window, cx);
        }
        let confirmed = false;
        self.ask(Request::Paste { text, confirmed }, cx);
    }

    /// The engine asks before a paste that could run a command.
    fn confirm_paste(&mut self, id: u64, text: String, cx: &mut Context<Self>) {
        let Some(window) = crate::main_window(cx) else {
            return;
        };
        let weak = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |pane, cx| {
                    let lines = text.lines().count();
                    let question = format!(
                        "It has {lines} lines, and the program may run each as it arrives."
                    );
                    pane.ask_to_paste(id, text, question, window, cx);
                });
            });
        });
    }

    fn ask_to_paste(
        &mut self,
        id: u64,
        text: String,
        question: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.weak_entity();
        window.show_alert_dialog(cx, move |dialog, _, _| {
            let (weak, text) = (weak.clone(), text.clone());
            dialog
                .title("Paste this?")
                .confirm()
                .ok_text("Paste")
                .child(question.clone())
                .on_ok(move |_, _, cx| {
                    let text = text.clone();
                    let _ = weak.update(cx, |pane, cx| {
                        // Only into the tab it was pasted in, and only while that is on show.
                        if pane.keyed_id(cx) == Some(id) {
                            let confirmed = true;
                            pane.ask(Request::Paste { text, confirmed }, cx);
                        } else if let Some(tab) = pane.tab(id) {
                            tab.notice = Some(NOT_PASTED);
                        }
                        cx.notify();
                    });
                    true
                })
        });
    }

    fn resize_text(&mut self, size: f32, cx: &mut Context<Self>) {
        self.text_size = size.clamp(TEXT_SIZES.start, TEXT_SIZES.end);
        cx.notify();
    }

    /// The screen was laid out: leaves its size for the engine, and lends it the shaped rows.
    pub(super) fn laid_out(&mut self, id: u64, layout: Layout) -> (Shapes, Glyphs) {
        self.layout = Some(layout);
        let glyphs = std::mem::take(&mut self.glyphs);
        let Some(tab) = self.tab(id) else {
            return (Shapes::default(), glyphs);
        };
        if tab.sent_size != Some(layout.grid())
            && let State::Running(session) = &tab.state
        {
            session.resize(layout.grid());
            tab.sent_size = Some(layout.grid());
            let shapes = std::mem::take(&mut tab.shapes);
            // The frame of the new size is not waited for. It comes by itself.
            self.hurried = true;
            return (shapes, glyphs);
        }
        (std::mem::take(&mut tab.shapes), glyphs)
    }

    /// The screen was drawn: takes its shaped rows back, and paces the next draw by its cost.
    pub(super) fn drawn(
        &mut self,
        id: u64,
        shapes: Shapes,
        glyphs: Glyphs,
        frame: Option<Arc<Frame>>,
        cost: Duration,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        {
            self.draws += 1;
        }
        let behind = shapes.behind;
        self.glyphs = glyphs;
        if let Some(tab) = self.tab(id) {
            (tab.shapes, tab.shown_frame) = (shapes, frame);
        }
        self.overdue = Overdue::default();
        let rest = (cost * limits::REST).min(limits::MOST_REST);
        self.next_draw = Instant::now() + rest;
        // What waited for a draw has had one, so it waits for nothing longer than this draw's rest.
        self.draw_waits = None;
        if behind || self.has_undrawn() {
            // Never at once: a view that asks to be drawn while it is being drawn is not heard.
            self.draw_in(rest, cx);
        }
    }

    /// Whether the tab on show has a newer frame than the one that was last drawn.
    fn has_undrawn(&self) -> bool {
        self.active_tab().is_some_and(|tab| {
            let newest = tab.frame.as_ref().map(Arc::as_ptr);
            newest.is_some() && newest != tab.shown_frame.as_ref().map(Arc::as_ptr)
        })
    }

    /// Cuts the rest short, for what the human did: what waits is drawn now, and what comes of it
    /// as soon as it is there.
    fn hurry(&mut self, cx: &mut Context<Self>) {
        self.hurried = true;
        if self.draw_waits.take().is_some() {
            cx.notify();
        }
    }

    /// Draws a new frame, once the window's thread has rested from the last. However large the
    /// screen and however fast its output, drawing takes no more than a share of that thread.
    fn draw_soon(&mut self, cx: &mut Context<Self>) {
        let wait = self.next_draw.saturating_duration_since(Instant::now());
        if wait.is_zero() || std::mem::take(&mut self.hurried) {
            return cx.notify();
        }
        self.draw_in(wait, cx);
    }

    /// Draws after a wait, unless a draw waits already for no longer than that.
    fn draw_in(&mut self, wait: Duration, cx: &mut Context<Self>) {
        let due = Instant::now() + wait;
        if self.draw_waits.as_ref().is_some_and(|(at, _)| *at <= due) {
            return;
        }
        let waits = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |pane, cx| {
                // Let go of, not dropped: this is the task itself.
                if let Some((_, task)) = pane.draw_waits.take() {
                    task.detach();
                }
                cx.notify();
            });
        });
        self.draw_waits = Some((due, waits));
    }

    /// Whether the pointer's clicks go to the program: it asked for them, and Shift is not held.
    fn sends_mouse(&self, modifiers: Modifiers) -> bool {
        let frame = self.active_tab().and_then(|tab| tab.frame.as_ref());
        frame.is_some_and(|frame| frame.wants_mouse) && !modifiers.shift && !modifiers.platform
    }

    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.layout else {
            return;
        };
        let pointed = layout.pointed(event.position);
        self.link_pressed = None;
        if event.modifiers.platform && event.button == MouseButton::Left {
            let drawn = self.pointed_session(cx).and(self.active_tab());
            let shown = drawn
                .and_then(|tab| tab.shown_frame.as_ref())
                .and_then(|frame| frame.link.clone());
            self.link_pressed = shown.filter(|link| Some(link.at) == pointed.cell);
            return;
        }
        if self.sends_mouse(event.modifiers) {
            self.pressed = true;
            self.send_mouse(
                ghostty_vt::MouseAction::Press,
                Some(event.button),
                event.modifiers,
                event.position,
                cx,
            );
        } else if event.button == MouseButton::Left {
            self.selecting = true;
            let (at, time) = (pointed.at, self.epoch.elapsed());
            self.ask(Request::Select { at, time }, cx);
        }
    }

    pub(super) fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if let Some(pressed) = self.link_pressed.take() {
            self.open_link(&pressed, event.position, cx);
        }
        if std::mem::take(&mut self.pressed) {
            self.send_mouse(
                ghostty_vt::MouseAction::Release,
                Some(event.button),
                event.modifiers,
                event.position,
                cx,
            );
        }
        if std::mem::take(&mut self.selecting) {
            self.ask(Request::EndSelection, cx);
        }
    }

    /// Opens the link whose destination was on show when ⌘ was pressed on it, if it was let go
    /// there, whatever the program has made of that cell since.
    fn open_link(&self, link: &Link, position: Point<Pixels>, cx: &mut Context<Self>) {
        let released = self.layout.and_then(|layout| layout.pointed(position).cell);
        if released == Some(link.at)
            // What the engine gives is checked already; nothing else is ever opened.
            && let Some(destination) = ghostty_vt::web_link(&link.destination)
        {
            cx.open_url(&destination);
        }
    }

    pub(super) fn mouse_moved(
        &mut self,
        event: &MouseMoveEvent,
        over: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.layout else {
            return;
        };
        let pointed = layout.pointed(event.position);
        if let Some(session) = self.pointed_session(cx) {
            let cell = pointed.cell.filter(|_| over && event.modifiers.platform);
            let shown = self.active_tab().and_then(|tab| tab.frame.as_ref());
            let has_link = shown.is_some_and(|frame| frame.link.is_some());
            if cell.is_some() || has_link {
                session.point(cell);
            }
            if self.selecting {
                session.drag(pointed.at);
            }
        }
        if !self.selecting && over && self.sends_mouse(event.modifiers) {
            let button = event.pressed_button.filter(|_| self.pressed);
            self.send_mouse(
                ghostty_vt::MouseAction::Move,
                button,
                event.modifiers,
                event.position,
                cx,
            );
        }
    }

    /// ⌘ pressed or let go without the pointer moving.
    fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.pointed_session(cx) else {
            return;
        };
        let position = window.mouse_position();
        let cell = self
            .layout
            .filter(|layout| layout.bounds.contains(&position))
            .and_then(|layout| layout.pointed(position).cell);
        session.point(cell.filter(|_| event.modifiers.platform));
    }

    fn send_mouse(
        &mut self,
        action: ghostty_vt::MouseAction,
        button: Option<MouseButton>,
        modifiers: Modifiers,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(layout) = self.layout else {
            return;
        };
        let (x, y) = layout.pointed(position).at;
        let button = button.and_then(|button| match button {
            MouseButton::Left => Some(ghostty_vt::MouseButton::Left),
            MouseButton::Right => Some(ghostty_vt::MouseButton::Right),
            MouseButton::Middle => Some(ghostty_vt::MouseButton::Middle),
            MouseButton::Navigate(_) => None,
        });
        let request = Request::Mouse {
            action,
            button,
            held: self.pressed,
            modifiers: screen::modifiers(modifiers),
            at: (x as f32, y as f32),
        };
        // A lost move is not worth words: the next one says where the pointer is.
        if action == ghostty_vt::MouseAction::Move {
            if let Some(session) = self.pointed_session(cx) {
                let _ = session.request(request);
            }
        } else {
            self.ask(request, cx);
        }
    }

    pub(super) fn scrolled(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let Some(layout) = self.layout else {
            return;
        };
        self.scroll_rest -= layout.rows(event.delta);
        let rows = self.scroll_rest.trunc();
        self.scroll_rest -= rows;
        let (x, y) = layout.pointed(event.position).at;
        let request = Request::Wheel {
            rows: rows as i32,
            modifiers: screen::modifiers(event.modifiers),
            at: (x as f32, y as f32),
        };
        if rows != 0.
            && let Some(session) = self.pointed_session(cx)
        {
            let _ = session.request(request);
        }
    }

    fn project_tabs(&self) -> impl Iterator<Item = &Tab> {
        let project = self.shown.project.as_ref();
        (self.tabs.iter()).filter(move |tab| Some(&tab.project) == project)
    }

    fn tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let active = self.active_tab().map(|tab| tab.id);
        let tabs: Vec<_> = (self.project_tabs())
            .map(|tab| self.tab_label(tab, active == Some(tab.id), cx))
            .collect();
        let size = self.active_tab().and_then(|tab| tab.frame.as_ref());
        let detail = size.map(|frame| format!("{}×{}", frame.size.columns, frame.size.rows));
        let notice = self.active_tab().and_then(|tab| tab.notice);
        div()
            .flex_none()
            .h(px(TABS_HEIGHT))
            .px_2()
            .flex()
            .items_stretch()
            .gap(px(2.))
            .bg(colors::tabs())
            .text_color(colors::tab_text())
            .font_family(ui_font())
            .text_size(px(font::SMALL))
            .children(tabs)
            .child(div().flex_none().flex().items_center().child(self.plus(cx)))
            .child(div().flex_1())
            .children(notice.map(|notice| {
                let notice = div().flex_none().flex().items_center().pr_3().child(notice);
                notice.text_color(colors::plus())
            }))
            .children(detail.map(|detail| {
                let detail = div().flex_none().flex().items_center().pr_1().child(detail);
                detail.text_color(colors::muted())
            }))
    }

    fn tab_label(
        &self,
        tab: &Tab,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = tab.id;
        let glyph = match tab.place.kind {
            Kind::Folder => "folder",
            Kind::Worktree => "branch",
        };
        let mark = if tab.program.is_some() {
            div()
                .flex_none()
                .size(px(6.))
                .rounded_full()
                .bg(colors::running())
                .into_any_element()
        } else {
            icon(glyph)
                .text_color(colors::tab_text())
                .xsmall()
                .into_any_element()
        };
        div()
            .id(("terminal-tab", id))
            .mt_1()
            .px_3()
            .min_w_0()
            .max_w(px(260.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded_t(px(6.))
            .cursor_pointer()
            .when(active, |tab| {
                tab.bg(colors::screen())
                    .text_color(colors::text())
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .on_click(cx.listener(move |pane, _, window, cx| {
                if let Some(project) = pane.shown.project.clone() {
                    pane.active.insert(project, id);
                }
                pane.take_focus(window, cx);
                cx.notify();
            }))
            .child(mark)
            .child(div().min_w_0().truncate().child(tab.place.name.clone()))
            .child(
                div()
                    .id(("close-terminal", id))
                    .flex_none()
                    .text_color(colors::muted())
                    .text_size(px(font::CAPTION))
                    .hover(|close| close.text_color(colors::text()))
                    .tooltip(|window, cx| Tooltip::new("Close · ⌘W").build(window, cx))
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        cx.stop_propagation();
                        pane.close(id, window, cx);
                    }))
                    .child("✕"),
            )
    }

    /// Where the + menu can open a tab, and the project it is for.
    fn places(&self) -> Option<(String, Vec<folders::Group>)> {
        let (index, project) = (self.shown.index.as_ref()?, self.shown.project.clone()?);
        let groups = folders::menu(index.snapshot(), &project, &self.home);
        Some((project, groups))
    }

    fn plus(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let full = self.full();
        let weak = cx.weak_entity();
        let button = Button::new("new-terminal")
            .ghost()
            .small()
            .disabled(full.is_some())
            .tooltip(full.unwrap_or("New terminal · ⌘T opens one in this conversation’s folder"))
            .child(
                div()
                    .text_size(px(font::HEADING))
                    .text_color(colors::plus())
                    .when(full.is_some(), |plus| plus.opacity(0.4))
                    .child("+"),
            );
        if full.is_some() {
            return button.into_any_element();
        }
        button
            .dropdown_menu(move |mut menu, _, cx| {
                let Some((project, groups)) =
                    weak.read_with(cx, |pane, _| pane.places()).ok().flatten()
                else {
                    return menu;
                };
                for (index, group) in groups.iter().enumerate() {
                    if index > 0 {
                        menu = menu.separator();
                    }
                    if let Some(title) = group.title {
                        menu = menu.label(title);
                    }
                    for place in &group.places {
                        let item = place_item(project.clone(), place.clone(), weak.clone());
                        menu = menu.item(item);
                    }
                }
                menu
            })
            .into_any_element()
    }

    /// What is said in place of, or over, a tab's screen.
    fn message(&self, tab: &Tab, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (text, over) = match &tab.state {
            State::Running(_) if tab.unresponsive => {
                let text = "Restart ends its shell, and whatever runs in it, and starts another.";
                (format!("{STUCK} {text}"), true)
            }
            State::Ended(why) => (why.clone(), false),
            State::Starting | State::Running(_) => return None,
        };
        let id = tab.id;
        // A restart needs a place of its own: a stuck engine keeps its until it returns.
        let full = self.full();
        let restart = Button::new("restart-terminal")
            .small()
            .label("Restart")
            .disabled(full.is_some())
            .when_some(full, |button, why| button.tooltip(why))
            .on_click(cx.listener(move |pane, _, _, cx| pane.restart(id, cx)));
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(colors::text())
                .font_family(ui_font())
                .text_size(px(font::TEXT))
                .bg(colors::screen().opacity(if over { 0.85 } else { 1. }))
                .child(div().max_w(px(460.)).text_center().child(text))
                .child(restart)
                .children(full.filter(|_| over).map(|why| {
                    let why = div().max_w(px(460.)).text_center().child(why);
                    why.text_color(colors::muted())
                })),
        )
    }

    /// The whole destination of the link under the pointer, while ⌘ is held.
    fn destination(&self, tab: &Tab) -> Option<impl IntoElement + use<>> {
        let link = tab.frame.as_ref()?.link.clone()?;
        Some(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .max_w_full()
                .px_2()
                .py_1()
                .rounded_tr(px(6.))
                .bg(colors::tabs())
                .text_color(colors::link())
                .text_size(px(font::SMALL))
                .font_family(crate::palette::mono_font())
                .whitespace_normal()
                .child(link.destination),
        )
    }

    /// The pane's top edge, which a drag moves.
    fn grip(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let resizing = self.resizing.clone();
        let height = self.height(window).as_f32();
        div()
            .id("terminal-grip")
            .absolute()
            .top(px(-3.))
            .left_0()
            .right_0()
            .h(px(7.))
            .cursor(CursorStyle::ResizeUpDown)
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                resizing.set(Some((event.position.y, height)));
                cx.stop_propagation();
            })
            .child(
                canvas(|_, _, _| (), {
                    let (resizing, pane) = (self.resizing.clone(), cx.entity());
                    move |_, _, window, _| {
                        let (moving, moved) = (resizing.clone(), pane.clone());
                        window.on_mouse_event(move |event: &MouseMoveEvent, _, window, cx| {
                            let Some((from, height)) = moving.get() else {
                                return;
                            };
                            let up = (from - event.position.y).as_f32();
                            let most = highest(window);
                            moved.update(cx, |pane, cx| {
                                pane.height = (height + up).clamp(LOWEST, most);
                                cx.emit(Toggled);
                                cx.notify();
                            });
                        });
                        let done = resizing.clone();
                        window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| done.set(None));
                    }
                })
                .size_full(),
            )
    }
}

/// How high the pane may be, leaving the conversation its header, composer and some messages.
fn highest(window: &Window) -> f32 {
    (window.viewport_size().height.as_f32() - CONVERSATION).max(LOWEST)
}

fn place_item(project: String, place: Place, pane: WeakEntity<Pane>) -> PopupMenuItem {
    let glyph = match place.kind {
        Kind::Folder => "folder",
        Kind::Worktree => "branch",
    };
    let (label, detail) = (place.label.clone(), place.detail.clone());
    PopupMenuItem::element(move |_, cx| {
        let p = palette(crate::is_dark(cx));
        div()
            .min_w(px(300.))
            .flex()
            .items_center()
            .gap_3()
            .child(label.clone())
            .child(div().flex_1())
            .child(
                div()
                    .font_family(crate::palette::mono_font())
                    .text_size(px(font::CAPTION))
                    .text_color(p.subtle)
                    .child(detail.clone()),
            )
    })
    .icon(icon(glyph))
    .on_click(move |_, window, cx| {
        let _ = pane.update(cx, |pane, cx| {
            pane.new_tab(project.clone(), place.clone(), window, cx);
        });
    })
}

/// What runs in the foreground of each shell. Makes system calls.
fn running_programs(shells: Vec<(u64, Arc<dyn Shell>)>) -> Vec<(u64, Option<String>)> {
    let each = shells.into_iter();
    each.map(|(id, shell)| (id, program_of(&*shell))).collect()
}

fn program_of(shell: &dyn Shell) -> Option<String> {
    let process = shell.foreground_program().ok().flatten()?;
    Some(process_name(process).unwrap_or_else(|| "A program".into()))
}

/// The programs running in the shells, with the names of their tabs. Makes system calls.
pub(super) fn programs_of(shells: Vec<(Arc<dyn Shell>, String)>) -> Vec<(String, String)> {
    let each = shells.into_iter();
    each.filter_map(|(shell, place)| Some((program_of(&*shell)?, place)))
        .collect()
}

impl Focusable for Pane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::render_counts::count("Terminal");
        self.drawn = self.shown_id(cx);
        let tab = self.active_tab();
        let screen = tab.map(|tab| Screen {
            pane: cx.entity(),
            tab: tab.id,
            held: self.held == Some(tab.id),
            frame: tab.frame.clone(),
            font_size: px(self.text_size),
            focus: self.focus.clone(),
            marked: self.marked.clone(),
        });
        let message = self.active_tab().and_then(|tab| self.message(tab, cx));
        let destination = self.active_tab().and_then(|tab| self.destination(tab));
        div()
            .key_context("Terminal")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(colors::screen())
            // Any click in the pane gives its tab the keyboard, as it gives the pane the focus.
            .capture_any_mouse_down(cx.listener(|pane, _, window, cx| {
                // Not if what they clicked is no longer what is on show.
                if pane.drawn == pane.shown_id(cx) {
                    pane.take_focus(window, cx);
                }
            }))
            .on_mouse_down_out(cx.listener(|pane, _, window, cx| pane.used_elsewhere(window, cx)))
            .on_key_down(cx.listener(Self::key_down))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_action(cx.listener(|pane, _: &NewTab, window, cx| pane.new_tab_here(window, cx)))
            .on_action(cx.listener(Self::close_keyed))
            .on_action(cx.listener(|pane, _: &input::Copy, _, cx| {
                pane.ask(Request::Copy, cx);
            }))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|pane, _: &input::SelectAll, _, cx| {
                pane.ask(Request::SelectAll, cx);
            }))
            .on_action(cx.listener(|pane, _: &LargerText, _, cx| {
                pane.resize_text(pane.text_size + 1., cx);
            }))
            .on_action(cx.listener(|pane, _: &SmallerText, _, cx| {
                pane.resize_text(pane.text_size - 1., cx);
            }))
            .on_action(cx.listener(|pane, _: &OriginalText, _, cx| {
                pane.resize_text(TEXT_SIZE, cx);
            }))
            .child(self.tab_bar(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .children(screen)
                    .children(destination)
                    .children(message),
            )
            .child(self.grip(window, cx))
    }
}

/// Text input, which composes what input methods and dead keys make.
impl EntityInputHandler for Pane {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // Text is always typed at the cursor, so the selection is the empty one there.
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let marked = self.marked.as_ref()?;
        Some(0..marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        (self.marked, self.composing) = (None, None);
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        let keyed = self.keyed_id(cx);
        if self.composing.take().is_some_and(|tab| tab != keyed) {
            return cx.notify();
        }
        // Dictation and services insert lines too, which go in as a paste does, asked about and
        // unable to run anything by themselves.
        let request = if text.contains(char::is_control) {
            Request::Paste {
                text: text.into(),
                confirmed: false,
            }
        } else {
            Request::Text(text.into())
        };
        if !text.is_empty() {
            self.ask(request, cx);
        }
        cx.notify();
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keyed = self.keyed_id(cx);
        let tab = *self.composing.get_or_insert(keyed);
        let shows = !text.is_empty() && tab.is_some() && tab == keyed;
        self.marked = shows.then(|| text.into());
        if text.is_empty() {
            self.composing = None;
        }
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let frame = self.active_tab()?.frame.clone()?;
        Some(self.layout?.cursor(&frame))
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Pane {
    /// Tells the program its terminal gained or lost the focus.
    pub(super) fn focus_changed(
        &mut self,
        gained: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tell_focus(self.held.filter(|_| gained));
        if !gained {
            self.marked = None;
            if window.focused(cx).is_some() {
                self.composing = None;
            }
            // A window that is no longer the active one keeps its focus, and the pane its tab's.
            if window.is_window_active() {
                self.used_elsewhere(window, cx);
            }
        }
        // The focus came back by itself, as after a dialog, to a tab it was not given to.
        if gained && self.held.is_none() && self.shown_id(cx).is_some() {
            self.blur_later(cx);
        }
        // Deferred: windows tell of the focus while they draw, when a view is not heard.
        let pane = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = pane.update(cx, |pane, cx| {
                pane.hurry(cx);
                cx.notify();
            });
        });
    }

    /// The focus handle, for a window to watch.
    pub(super) fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }
}
