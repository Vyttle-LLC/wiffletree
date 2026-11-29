//! The terminal pane: shells of the human's own, drawn on Ghostty's engine. The app starts them
//! itself; nothing about them reaches the host, the automation socket or a log.
pub(crate) mod engine;
mod folders;
mod pane;
mod screen;
pub(crate) mod session;

use crate::hosts::{HostChoice, Hosts};
use gpui::{prelude::*, *};
pub(crate) use pane::{Pane, Summoned, Terminals, Toggled};
use std::time::Duration;

/// Every number that bounds the terminal, in one place.
pub(crate) mod limits {
    use std::time::Duration;

    /// Shells in the whole app, with the engine threads of restarted tabs that have not returned.
    pub(crate) const SHELLS: usize = 8;
    /// The largest grid. A larger pane leaves a margin.
    pub(crate) const COLUMNS: u16 = 400;
    pub(crate) const ROWS: u16 = 120;

    /// Output the engine is given in one call, which nothing can interrupt.
    pub(crate) const PIECE: usize = 64;
    /// What the engine thread aims to spend on output before it looks at input again.
    pub(crate) const BUDGET: Duration = Duration::from_millis(8);
    /// How often the engine thread publishes while output keeps coming.
    pub(crate) const FRAME: Duration = Duration::from_millis(16);
    /// What one draw may spend on shaping rows. The rest wait for the next draw.
    pub(crate) const SHAPING: Duration = Duration::from_millis(4);
    /// How many characters a row may draw on top of others, for each of its cells.
    pub(crate) const STACKED: usize = 1;
    /// How many characters of the cell under the cursor are drawn again in its color.
    pub(crate) const UNDER_CURSOR: usize = 16;
    /// How many times a draw's cost the window's thread rests before the next one.
    pub(crate) const REST: u32 = 3;
    /// An engine call that takes longer means the tab is not responding.
    pub(crate) const UNRESPONSIVE: Duration = Duration::from_secs(2);

    /// Output read and not yet parsed. The shell waits once it is full.
    pub(crate) const OUTPUT: usize = 256 << 10;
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
}

/// How long a quit that cannot ask or wait, such as a logout's, gives the shells.
const LAST_WAIT: Duration = Duration::from_millis(500);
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
    cx.on_action(|_: &SummonTerminal, cx| with_pane(cx, Pane::summon));
    cx.on_action(|_: &ToggleTerminal, cx| with_pane(cx, Pane::toggle));
}

/// The app's pane, where one was set up.
pub(crate) fn pane(cx: &App) -> Option<Entity<Pane>> {
    cx.try_global::<Terminals>().map(|pane| pane.0.clone())
}

/// Whether the window shows This Mac, the only one whose folders are here.
pub(crate) fn is_here(cx: &App) -> bool {
    (cx.try_global::<Hosts>()).is_some_and(|hosts| hosts.selected == HostChoice::ThisMac)
}

/// Acts on the pane in the main window, once the key or click that asked is dealt with.
fn with_pane(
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
            pane.update(cx, |pane, cx| with(pane, window, cx));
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
        .on_focus_in(&focus, cx, move |_, cx| {
            told.update(cx, |pane, cx| pane.focus_changed(true, cx));
        })
        .detach();
    window
        .on_focus_out(&focus, cx, move |_, _, cx| {
            pane.update(cx, |pane, cx| pane.focus_changed(false, cx));
        })
        .detach();
}

/// The one question before quitting while programs run in any tab, or none to ask.
pub(crate) fn quit_question(programs: &[(String, String)]) -> Option<String> {
    let (program, place) = programs.first()?;
    Some(match programs.len() {
        1 => format!("{program} is still running in {place}. Quitting ends it."),
        count => {
            let each = programs
                .iter()
                .map(|(program, place)| format!("{program} in {place}"));
            let each: Vec<_> = each.collect();
            format!(
                "{count} programs are still running in terminals: {}. Quitting ends them.",
                each.join(", ")
            )
        }
    })
}

/// What the tabs run now, as the question needs it.
fn running(cx: &App) -> Option<String> {
    quit_question(&pane(cx)?.read(cx).programs())
}

/// Asks before a quit ends the programs in the tabs, and goes on with `then` unless the human
/// cancels. Deferred, because ⌘Q arrives while its window is mid-update and cannot ask.
pub(crate) fn ask_before_quit(
    cx: &mut App,
    cancelled: impl FnOnce(&mut App) + 'static,
    then: impl FnOnce(&mut App) + 'static,
) {
    cx.defer(|cx| ask(cx, cancelled, then));
}

fn ask(
    cx: &mut App,
    cancelled: impl FnOnce(&mut App) + 'static,
    then: impl FnOnce(&mut App) + 'static,
) {
    let window = cx.active_window().or_else(|| crate::main_window(cx));
    let (Some(question), Some(window)) = (running(cx), window) else {
        return then(cx);
    };
    let answer = window.update(cx, |_, window, cx| {
        window.prompt(
            PromptLevel::Warning,
            "Quit and end what runs in your terminals?",
            Some(&question),
            &["Quit", "Cancel"],
            cx,
        )
    });
    let Ok(answer) = answer else {
        return then(cx);
    };
    cx.spawn(async move |cx| {
        let quits = answer.await == Ok(0);
        cx.update(|cx| if quits { then(cx) } else { cancelled(cx) });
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
    let hang_ups = end_all(cx);
    let ended = cx.background_spawn(async move { hang_ups.wait(limits::QUIT_WAIT) });
    cx.spawn(async move |cx| {
        ended.await;
        cx.update(then);
    })
    .detach();
}

/// Ends every shell where nothing may ask or wait long, as at a logout.
pub(crate) fn end_all_now(cx: &mut App) {
    end_all(cx).wait(LAST_WAIT);
}

/// Whether the main window may close now. While programs run it asks first, and closes it then.
pub(crate) fn window_may_close(window: &mut Window, cx: &mut App) -> bool {
    let Some(question) = running(cx) else {
        end_all(cx);
        return true;
    };
    let answer = window.prompt(
        PromptLevel::Warning,
        "Close the window and end what runs in your terminals?",
        Some(&question),
        &["Close", "Cancel"],
        cx,
    );
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) {
            cx.update(|cx| {
                end_all(cx);
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    })
    .detach();
    false
}
