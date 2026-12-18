//! The terminal pane: shells of the human's own, drawn on Ghostty's engine. The app starts them
//! itself; nothing typed or shown reaches the host or a log.
pub(crate) mod engine;
mod folders;
mod glyphs;
mod pane;
mod screen;
pub(crate) mod session;

use crate::hosts::{HostChoice, Hosts};
use gpui::{prelude::*, *};
use gpui_component::WindowExt as _;
#[cfg(test)]
pub(crate) use pane::tests::{install_with_fake_shells, open_running_shell as open_running};
pub(crate) use pane::{Pane, Summoned, Terminals, Toggled};

/// What bounds the terminal's shells, output, input, memory and time.
pub(crate) mod limits {
    use std::time::Duration;

    /// Shells in the whole app, with the engine threads of restarted tabs that have not returned.
    pub(crate) const SHELLS: usize = 8;
    /// The largest grid. A larger pane leaves a margin.
    pub(crate) const COLUMNS: u16 = 300;
    pub(crate) const ROWS: u16 = 80;

    /// Output the engine is given in one call, which nothing can interrupt.
    pub(crate) const PIECE: usize = 64;
    /// What the engine thread aims to spend on output before it looks at input again.
    pub(crate) const BUDGET: Duration = Duration::from_millis(8);
    /// How often the engine thread publishes while output keeps coming.
    pub(crate) const FRAME: Duration = Duration::from_millis(33);
    /// The same after something the human did, such as a key or scrolling.
    pub(crate) const ASKED_FRAME: Duration = Duration::from_millis(16);
    /// What one draw may spend on planning rows, shaping text and making rasters. What is left
    /// waits for the next draw.
    pub(crate) const SHAPING: Duration = Duration::from_millis(4);
    /// How much a screen may draw besides each cell's background and first character: characters
    /// on top of others, and lines.
    pub(crate) const EXTRAS: usize = 8_000;
    /// Shaped texts kept. More than the largest screen has cells.
    pub(crate) const TEXTS: usize = 64 << 10;
    /// How many times a draw's cost the window's thread rests before the next one.
    pub(crate) const REST: u32 = 9;
    /// The longest it rests, whatever a draw cost.
    pub(crate) const MOST_REST: Duration = Duration::from_millis(300);
    /// An engine call that takes longer means the tab is not responding.
    pub(crate) const UNRESPONSIVE: Duration = Duration::from_secs(2);

    /// Output read and not yet parsed. The shell waits once it is full, or over by one read.
    pub(crate) const OUTPUT: usize = 256 << 10;
    /// Output read at once.
    pub(crate) const READ: usize = 16 << 10;
    /// Input written at once.
    pub(crate) const WRITE: usize = 4 << 10;
    /// Input the shell has not read. What does not fit is refused, and the tab says so.
    pub(crate) const INPUT: usize = 2 << 20;
    /// Requests the engine thread has not taken.
    pub(crate) const REQUESTS: usize = 512;
    /// A longer paste asks first.
    pub(crate) const PASTE_ASKS: usize = 64 << 10;
    /// A longer paste is refused.
    pub(crate) const PASTE_MOST: usize = 1 << 20;

    /// How long quitting waits for the shells to end: the hang-up's own grace, and a little more.
    pub(crate) const QUIT_WAIT: Duration = Duration::from_millis(6500);
    /// How long a quit that cannot ask or wait, such as a logout's, gives the shells.
    pub(crate) const LAST_WAIT: Duration = Duration::from_millis(500);
}

const CONTEXT: &str = "Terminal";
/// Why the Terminal button is disabled while the window shows another Mac.
pub(crate) const ELSEWHERE: &str = "Terminal works on This Mac";

actions!(
    terminal,
    [
        SummonTerminal,
        ToggleTerminal,
        NewTab,
        CloseTab,
        LargerText,
        SmallerText,
        OriginalText
    ]
);

/// The pane's keys. A key bound to `NoAction` is the shell's while the terminal has the focus,
/// whatever the rest of the app does with it.
fn bindings() -> Vec<KeyBinding> {
    use gpui_component::input;
    let terminal = Some(CONTEXT);
    let mut bindings = vec![
        KeyBinding::new("ctrl-`", SummonTerminal, None),
        KeyBinding::new("cmd-t", NewTab, terminal),
        KeyBinding::new("cmd-w", CloseTab, terminal),
        KeyBinding::new("cmd-c", input::Copy, terminal),
        KeyBinding::new("cmd-v", input::Paste, terminal),
        KeyBinding::new("cmd-a", input::SelectAll, terminal),
        KeyBinding::new("cmd-=", LargerText, terminal),
        KeyBinding::new("cmd-+", LargerText, terminal),
        KeyBinding::new("cmd--", SmallerText, terminal),
        KeyBinding::new("cmd-0", OriginalText, terminal),
    ];
    for key in ["ctrl-k", "/", "tab", "shift-tab"] {
        bindings.push(KeyBinding::new(key, NoAction {}, terminal));
    }
    bindings
}

/// Sets up the app's pane. Call once, after the app's own keys are bound: these go before them.
pub(crate) fn install(cx: &mut App) {
    cx.bind_keys(bindings());
    let pane = cx.new(Pane::new);
    cx.set_global(Terminals(pane));
    listen(crate::is_searching, cx);
}

/// Acts on the pane when asked to. `is_covered` is whether something of the app's own, besides
/// dialogs, is open over the main window.
fn listen(is_covered: fn(&App) -> bool, cx: &mut App) {
    cx.on_action(move |_: &SummonTerminal, cx| with_pane(is_covered, cx, Pane::summon));
    cx.on_action(move |_: &ToggleTerminal, cx| with_pane(is_covered, cx, Pane::toggle));
}

/// The app's pane, where one was set up.
pub(crate) fn pane(cx: &App) -> Option<Entity<Pane>> {
    cx.try_global::<Terminals>().map(|pane| pane.0.clone())
}

/// Whether this is a local or test build, not a release.
const IS_DEVELOPMENT: bool = crate::update::VERSION.is_none();

/// The window shows another host now, or This Mac again.
pub(crate) fn host_changed(cx: &mut App) {
    if let Some(pane) = pane(cx) {
        pane.update(cx, |pane, cx| pane.check_held(cx));
    }
}

/// The pane, where a window shows it: open, and for This Mac only.
pub(crate) fn shown(remote: bool, cx: &App) -> Option<Entity<Pane>> {
    pane(cx).filter(|pane| !remote && pane.read(cx).is_open())
}

/// The pane in a window, cached, so that what else redraws does not paint the terminal again.
pub(crate) fn view(pane: Entity<Pane>) -> impl IntoElement {
    pane.cached(crate::ui::full())
}

/// The projects that archiving a session takes out of sight and that have terminals open.
pub(crate) fn projects_of(session: &str, cx: &App) -> Vec<String> {
    pane(cx).map_or_else(Vec::new, |pane| pane.read(cx).projects_of(session))
}

/// Whether the window shows This Mac, the only one whose folders are here.
fn is_here(cx: &App) -> bool {
    (cx.try_global::<Hosts>()).is_none_or(|hosts| hosts.selected == HostChoice::ThisMac)
}

/// Whether a dialog or a sheet is open in the window, which gives the focus back as it closes.
fn has_dialog(window: &mut Window, cx: &mut App) -> bool {
    window.has_active_dialog(cx) || window.has_active_sheet(cx)
}

/// Shows the conversation when the pane is asked for on another page, and then gives the pane the
/// keyboard: one act of the human's.
pub(crate) fn follow_summons<V: 'static>(
    pane: &Entity<Pane>,
    window: &mut Window,
    cx: &mut Context<V>,
    show_conversation: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) {
    cx.subscribe_in(pane, window, move |view, pane, _: &Summoned, window, cx| {
        show_conversation(view, window, cx);
        pane.update(cx, |pane, cx| pane.arrive(window, cx));
    })
    .detach();
}

/// Acts on the pane in the main window, once the key or click that asked is dealt with. Not under
/// what is open over the window, which has the keyboard.
fn with_pane(
    is_covered: fn(&App) -> bool,
    cx: &mut App,
    with: impl FnOnce(&mut Pane, &mut Window, &mut Context<Pane>) + 'static,
) {
    let (Some(pane), Some(window)) = (pane(cx), crate::main_window(cx)) else {
        return;
    };
    if !is_here(cx) {
        return;
    }
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            if !has_dialog(window, cx) && !window.has_active_prompt() && !is_covered(cx) {
                pane.update(cx, |pane, cx| with(pane, window, cx));
            }
        });
    });
}

/// Watches the pane's focus in a window, for programs that ask to be told.
pub(crate) fn watch_focus(window: &mut Window, cx: &mut App) {
    let Some(pane) = pane(cx) else {
        return;
    };
    let focus = pane.read(cx).focus();
    let told = pane.clone();
    window
        .on_focus_in(&focus, cx, move |window, cx| {
            told.update(cx, |pane, cx| pane.focus_changed(true, window, cx));
        })
        .detach();
    let told = pane.clone();
    window
        .on_focus_out(&focus, cx, move |_, window, cx| {
            told.update(cx, |pane, cx| pane.focus_changed(false, window, cx));
        })
        .detach();
    // Before the key is dealt with: one that closes a dialog is pressed while that is open.
    let watched = window.window_handle();
    cx.intercept_keystrokes(move |_, window, cx| {
        if window.window_handle() == watched {
            pane.update(cx, |pane, cx| pane.key_in_window(window, cx));
        }
    })
    .detach();
}

/// What is about to end the shells, for the question before it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    Quit,
    Update,
    CloseWindow,
    /// Archiving these projects, a parent with the open children archived with it, which ends
    /// their shells alone.
    Archive(Vec<String>),
}

impl Ending {
    fn title(&self) -> &'static str {
        match self {
            Self::Quit => "Quit and end your terminals?",
            Self::Update => "Restart to update and end your terminals?",
            Self::CloseWindow => "Close the window and end your terminals?",
            Self::Archive(_) => "Archive the project and end its terminals?",
        }
    }

    fn button(&self) -> &'static str {
        match self {
            Self::Quit => "Quit",
            Self::Update => "Restart",
            Self::CloseWindow => "Close",
            Self::Archive(_) => "Archive",
        }
    }

    fn doing(&self) -> &'static str {
        match self {
            Self::Quit => "Quitting",
            Self::Update => "Restarting",
            Self::CloseWindow => "Closing the window",
            Self::Archive(_) => "Archiving",
        }
    }

    /// The one question while programs run in the tabs, or none to ask.
    pub(crate) fn question(&self, programs: &[(String, String)]) -> Option<String> {
        let (program, place) = programs.first()?;
        let doing = self.doing();
        let shells = match self {
            Self::Archive(_) => "the shells of its terminals",
            _ => "every terminal's shell",
        };
        Some(match programs.len() {
            1 => format!("{program} is still running in {place}. {doing} ends it and {shells}."),
            count => {
                let each = programs.iter();
                let each: Vec<_> = each
                    .map(|(program, place)| format!("{program} in {place}"))
                    .collect();
                let each = each.join(", ");
                format!(
                    "{count} programs are still running in terminals: {each}. {doing} ends them \
                     and {shells}."
                )
            }
        })
    }
}

/// Asks what the tabs run right now, and the human when that is anything, before it ends. Goes on
/// with `then` unless they cancel. Deferred, because a key or a click arrives while its window is
/// mid-update and cannot ask.
pub(crate) fn ask_before(
    ending: Ending,
    cx: &mut App,
    cancelled: impl FnOnce(&mut App) + 'static,
    then: impl FnOnce(&mut App) + 'static,
) {
    let projects = match &ending {
        Ending::Archive(projects) => Some(projects.clone()),
        _ => None,
    };
    let shells = pane(cx).map(|pane| pane.read(cx).shells_of(projects.as_deref()));
    let shells = shells.unwrap_or_default();
    if shells.is_empty() {
        return cx.defer(then);
    }
    // Asking a shell makes system calls, which the window does not wait for.
    let found = cx.background_spawn(async move { pane::programs_of(shells) });
    cx.spawn(async move |cx| {
        let Some(question) = ending.question(&found.await) else {
            return cx.update(then);
        };
        let answer = cx.update(|cx| {
            let window = cx.active_window().or_else(|| crate::main_window(cx))?;
            let ask = |_: AnyView, window: &mut Window, cx: &mut App| {
                let buttons = [ending.button(), "Cancel"];
                let level = PromptLevel::Warning;
                window.prompt(level, ending.title(), Some(&question), &buttons, cx)
            };
            window.update(cx, ask).ok()
        });
        // With no window left there is nobody to ask.
        let goes_on = match answer {
            Some(answer) => answer.await == Ok(0),
            None => true,
        };
        cx.update(|cx| if goes_on { then(cx) } else { cancelled(cx) });
    })
    .detach();
}

/// Ends every shell, as quitting and going to the background do: none runs unseen.
pub(crate) fn end_all(cx: &mut App) -> session::HangUps {
    pane(cx).map_or_else(session::HangUps::default, |pane| {
        pane.update(cx, |pane, cx| pane.end_all(cx))
    })
}

/// Ends every shell and goes on once they have ended, or after `QUIT_WAIT`. The wait is on a
/// thread of its own, and no engine thread is waited for.
pub(crate) fn end_all_then(cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    let hang_ups = quit(cx);
    let ended = cx.background_spawn(async move { hang_ups.wait(limits::QUIT_WAIT) });
    cx.spawn(async move |cx| {
        ended.await;
        cx.update(then);
    })
    .detach();
}

/// Ends every shell where nothing may ask or wait long, as at a logout.
pub(crate) fn end_all_now(cx: &mut App) {
    quit(cx).wait(limits::LAST_WAIT);
}

/// Ends every shell for good: none starts after it.
fn quit(cx: &mut App) -> session::HangUps {
    if let Some(pane) = pane(cx) {
        pane.read(cx).stop_starting();
    }
    end_all(cx)
}

/// Whether the main window may close now. With shells open it looks at what they run, asks if
/// that is anything, and closes the window then.
pub(crate) fn window_may_close(window: &mut Window, cx: &mut App) -> bool {
    if pane(cx).is_none_or(|pane| pane.read(cx).shells_of(None).is_empty()) {
        end_all(cx);
        return true;
    }
    let window = window.window_handle();
    let close = move |cx: &mut App| {
        end_all(cx);
        let _ = window.update(cx, |_, window, _| window.remove_window());
    };
    ask_before(Ending::CloseWindow, cx, |_| {}, close);
    false
}
