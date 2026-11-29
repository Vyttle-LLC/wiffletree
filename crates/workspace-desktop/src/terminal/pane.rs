//! The pane docked under the conversation: its tabs, and what the human does in them. It is the
//! app's, not a window's or a host's, so switching projects or hosts leaves its shells running.
use super::{
    CloseTab, LargerText, NewTab, OriginalText, SmallerText,
    engine::{Engine, Event, Frame, Link, Request},
    folders::{self, Kind, Place},
    glyphs::{Glyphs, Shapes},
    limits,
    screen::{self, Layout, Screen},
    session::{HangUps, Refused, Session, Shell, Slots, process_name},
};
use crate::{
    palette::{palette, ui_font},
    shared::{Shared, toast_error},
    ui::{font, icon},
};
use ghostty_vt::{Error, Size as Grid, Theme};
use gpui::{prelude::*, *};
use gpui_component::{
    Disableable, Sizable, WindowExt as _,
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
                let shell = LoginShell::of_current_user()?.start(folder, size)?;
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
    /// The link on show, which may not be the newest frame's.
    shown_link: Option<Link>,
}

impl Tab {
    fn session(&self) -> Option<&Session> {
        match &self.state {
            State::Running(session) => Some(session),
            _ => None,
        }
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
    /// The tab the human sees, which keys go to even if the selection changes before it is drawn.
    seen: Option<u64>,
    glyphs: Glyphs,
    /// No shell starts any more.
    quitting: Arc<AtomicBool>,
    /// The projects that were in sight when last told.
    in_sight: HashSet<String>,
    was_full: bool,
    #[cfg(test)]
    draws: usize,
    scroll_rest: f32,
    resizing: Rc<Cell<Option<(Pixels, f32)>>>,
    epoch: Instant,
    /// When the next frame may be drawn, and whether one waits for that.
    next_draw: Instant,
    draw_waits: bool,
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
            seen: None,
            glyphs: Glyphs::default(),
            quitting: Arc::default(),
            in_sight: HashSet::new(),
            was_full: false,
            #[cfg(test)]
            draws: 0,
            scroll_rest: 0.,
            resizing: Rc::default(),
            epoch: Instant::now(),
            next_draw: Instant::now(),
            draw_waits: false,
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
            self.marked = None;
            cx.notify();
        }
        self.end_out_of_sight(cx);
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

    /// The project of a session that leads one with tabs.
    pub(super) fn project_of(&self, session: &str) -> Option<String> {
        let session = self.shown.index.as_ref()?.session(session)?;
        let leads = session.role == Role::ProjectOrchestrator;
        let has_tabs = self
            .tabs
            .iter()
            .any(|tab| tab.project == session.project_id);
        (leads && has_tabs).then(|| session.project_id.clone())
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
        if self.open && self.shown.conversation && self.focus.is_focused(window) {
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
        if !self.shown.conversation {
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

    fn hide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        if self.focus.is_focused(window) {
            window.blur(cx);
        }
        cx.emit(Toggled);
        cx.notify();
    }

    fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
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
        let id = self.next_id;
        self.next_id += 1;
        let tab = Tab {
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
            shown_link: None,
        };
        // Full, it is not added at all; `+` and ⌘T say why.
        if self.full().is_some() {
            toast_error(FULL, window, cx);
            return;
        }
        self.tabs.push(tab);
        // Opened from a menu that another project has come under since, it is not the one seen.
        if self.shown.project.as_ref() == Some(&project) {
            self.seen = Some(id);
        }
        self.active.insert(project, id);
        self.start(id, cx);
        self.take_focus(window, cx);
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
        self.shells()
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
                    window.open_alert_dialog(cx, move |dialog, _, _| {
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

    /// The shells of a project's tabs, or of all of them, with the names of their tabs.
    pub(super) fn shells_of(&self, project: Option<&str>) -> Vec<(Arc<dyn Shell>, String)> {
        let shell = |tab: &Tab| Some((tab.session()?.shell(), tab.place.name.clone()));
        (self.tabs.iter())
            .filter(|tab| project.is_none_or(|project| tab.project == project))
            .filter_map(shell)
            .collect()
    }

    /// No shell starts from now on.
    pub(super) fn stop_starting(&self) {
        self.quitting.store(true, Ordering::SeqCst);
    }

    /// The tab that keys go to: the one the human sees.
    fn keyed_index(&self) -> Option<usize> {
        let seen = self.tabs.iter().position(|tab| Some(tab.id) == self.seen);
        seen.or_else(|| self.active_index())
    }

    /// Ends every shell.
    pub(super) fn end_all(&mut self, cx: &mut Context<Self>) -> HangUps {
        self.tabs.clear();
        self.active.clear();
        self.open = false;
        cx.emit(Toggled);
        cx.notify();
        self.hang_ups.clone()
    }

    fn ask(&mut self, request: Request, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.keyed_index() else {
            return false;
        };
        let tab = &mut self.tabs[index];
        let Some(session) = tab.session() else {
            return false;
        };
        let refused = session.request(request).err();
        let notice = refused.map(|refused| match refused {
            Refused::Busy => BUSY,
            Refused::TooLong => TOO_LONG,
        });
        if tab.notice != notice {
            tab.notice = notice;
            cx.notify();
        }
        refused.is_none()
    }

    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked.is_some() {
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
            let Some(id) = self.keyed_index().map(|index| self.tabs[index].id) else {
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
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let (weak, text) = (weak.clone(), text.clone());
            dialog
                .title("Paste this?")
                .confirm()
                .ok_text("Paste")
                .child(question.clone())
                .on_ok(move |_, _, cx| {
                    let text = text.clone();
                    let _ = weak.update(cx, |pane, cx| {
                        // It is for the tab it was pasted in, whichever is on show by now.
                        let session = pane.tab(id).and_then(|tab| tab.session());
                        let confirmed = true;
                        let refused =
                            session.map(|s| s.request(Request::Paste { text, confirmed }));
                        if let (Some(Err(_)), Some(tab)) = (refused, pane.tab(id)) {
                            tab.notice = Some(BUSY);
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
        self.seen = Some(id);
        let glyphs = std::mem::take(&mut self.glyphs);
        let Some(tab) = self.tab(id) else {
            return (Shapes::default(), glyphs);
        };
        if tab.sent_size != Some(layout.grid())
            && let State::Running(session) = &tab.state
        {
            session.resize(layout.grid());
            tab.sent_size = Some(layout.grid());
        }
        (std::mem::take(&mut tab.shapes), glyphs)
    }

    /// The screen was drawn: takes its shaped rows back, and paces the next draw by its cost.
    pub(super) fn drawn(
        &mut self,
        id: u64,
        shapes: Shapes,
        glyphs: Glyphs,
        link: Option<Link>,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        {
            self.draws += 1;
        }
        let behind = shapes.behind;
        self.glyphs = glyphs;
        if let Some(tab) = self.tab(id) {
            (tab.shapes, tab.shown_link) = (shapes, link);
        }
        self.next_draw = Instant::now() + took * limits::REST;
        if behind {
            self.draw_soon(cx);
        }
    }

    /// Draws a new frame, once the window's thread has rested from the last. However large the
    /// screen and however fast its output, drawing takes no more than a share of that thread.
    fn draw_soon(&mut self, cx: &mut Context<Self>) {
        let wait = self.next_draw.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            return cx.notify();
        }
        if !std::mem::replace(&mut self.draw_waits, true) {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |pane, cx| {
                    pane.draw_waits = false;
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Whether the pointer's clicks go to the program: it asked for them, and Shift is not held.
    fn sends_mouse(&self, modifiers: Modifiers) -> bool {
        let frame = self.active_tab().and_then(|tab| tab.frame.as_ref());
        frame.is_some_and(|frame| frame.wants_mouse) && !modifiers.shift && !modifiers.platform
    }

    pub(super) fn mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.take_focus(window, cx);
        let Some(layout) = self.layout else {
            return;
        };
        let pointed = layout.pointed(event.position);
        self.link_pressed = None;
        if event.modifiers.platform && event.button == MouseButton::Left {
            let shown = self.active_tab().and_then(|tab| tab.shown_link.clone());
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
        if let Some(session) = self.active_tab().and_then(Tab::session) {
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
        _: &mut Context<Self>,
    ) {
        let Some(session) = self.active_tab().and_then(Tab::session) else {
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
            if let Some(session) = self.active_tab().and_then(Tab::session) {
                let _ = session.request(request);
            }
        } else {
            self.ask(request, cx);
        }
    }

    pub(super) fn scrolled(&mut self, event: &ScrollWheelEvent) {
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
            && let Some(session) = self.active_tab().and_then(Tab::session)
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
                    pane.seen = Some(id);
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
        let tab = self.active_tab();
        let screen = tab.map(|tab| Screen {
            pane: cx.entity(),
            tab: tab.id,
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
            .on_key_down(cx.listener(Self::key_down))
            .on_modifiers_changed(cx.listener(Self::modifiers_changed))
            .on_action(cx.listener(|pane, _: &NewTab, window, cx| pane.new_tab_here(window, cx)))
            .on_action(cx.listener(|pane, _: &CloseTab, window, cx| {
                if let Some(id) = pane.active_tab().map(|tab| tab.id) {
                    pane.close(id, window, cx);
                }
            }))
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
        self.marked = None;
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
        self.marked = (!text.is_empty()).then(|| text.into());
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
    pub(super) fn focus_changed(&mut self, gained: bool, cx: &mut Context<Self>) {
        if let Some(session) = self.active_tab().and_then(Tab::session) {
            let _ = session.request(Request::Focus(gained));
        }
        if !gained {
            self.marked = None;
        }
        cx.notify();
    }

    /// The focus handle, for a window to watch.
    pub(super) fn focus(&self) -> FocusHandle {
        self.focus.clone()
    }
}
