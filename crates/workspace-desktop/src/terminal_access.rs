//! Who may use a terminal on This Mac and which are open, kept current while the app runs,
//! whichever host a window shows. Settings › Remote access and the title bar's mark draw from it,
//! and each terminal opened gives one notice with Stop. Only This Mac's own host is ever asked.
use super::*;
use crate::terminal_words::{self, Opened};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

/// How soon the host is asked again after it could not answer.
const AGAIN: Duration = Duration::from_secs(15);
/// How many times it is, after each sign from it.
const TRIES: u32 = 8;
/// A notice's button.
const STOP: &str = "stop-terminal";
/// A notice's tag is this and the terminal's id.
const TAG: &str = "terminal:";

pub(crate) struct Terminals {
    bridge: Bridge,
    /// Whether this build has terminals. It guards against a mistake, not against a program
    /// running as the user.
    on: bool,
    access: Option<TerminalAccess>,
    history: Option<TerminalHistory>,
    access_asks: Asks,
    history_asks: Asks,
    /// Every terminal an answer has held, so each is noticed once.
    noticed: HashSet<String>,
    /// Whether access and history have answered. A first answer's terminals may have opened
    /// before the app could notice.
    answered: [bool; 2],
    /// When the app began to notice, in Unix milliseconds.
    since: i64,
    /// When `access` came, by this Mac's clock and by one that setting it does not move.
    received: (i64, Instant),
    asking_again: bool,
    /// How many more times the host is asked again by itself.
    tries: u32,
}
impl Global for Terminals {}

/// Which of a request's answers is the newest.
#[derive(Default)]
pub(crate) struct Asks {
    asked: u64,
    taken: u64,
}
impl Asks {
    pub(crate) fn next(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }
    /// Whether the answer to ask `number` is newer than what is held.
    pub(crate) fn take(&mut self, number: u64) -> bool {
        let newer = number > self.taken;
        if newer {
            self.taken = number;
        }
        newer
    }
    /// Refuses the answers on their way.
    pub(crate) fn void(&mut self) {
        self.taken = self.asked;
    }
}

/// What each answer tells the app.
impl Terminals {
    fn new(bridge: Bridge, on: bool) -> Self {
        Self {
            bridge,
            on,
            access: None,
            history: None,
            access_asks: Asks::default(),
            history_asks: Asks::default(),
            noticed: HashSet::new(),
            answered: [false; 2],
            since: ui::now(),
            received: (0, Instant::now()),
            asking_again: false,
            tries: TRIES,
        }
    }
    /// The host is out of reach, or may be another one than before: nothing held still holds.
    fn forget(&mut self) {
        self.access_asks.void();
        self.history_asks.void();
        self.access = None;
        self.history = None;
    }
    /// The terminals of an answer of `source` that no answer held before.
    fn newly_opened(&mut self, source: Source, held: Vec<Opening>) -> Vec<Opening> {
        let first = !std::mem::replace(&mut self.answered[source as usize], true);
        let since = self.since;
        let new = |opening: &Opening| self.noticed.insert(opening.id.clone());
        (held.into_iter().filter(new))
            .filter(|opening| !first || opening.opened_at >= since)
            .collect()
    }
}

/// Where a terminal was heard of. One that is open may wait to be written, and one that was
/// brief is only in the history.
#[derive(Clone, Copy)]
enum Source {
    Access,
    History,
}

/// A terminal that opened, as its notice tells of it.
struct Opening {
    id: String,
    opened_at: i64,
    device: ShownName,
    open: bool,
}
impl Opening {
    /// The terminals open, and those of the history, the oldest first.
    fn of_access(access: &TerminalAccess) -> Vec<Self> {
        let open = terminal_words::open_terminals(access).into_iter();
        let opening = |opened: Opened| Self {
            id: opened.id().to_owned(),
            opened_at: opened.terminal.summary.opened_at,
            device: opened.device,
            open: true,
        };
        open.map(opening).collect()
    }
    fn of_history(history: &TerminalHistory) -> Vec<Self> {
        let sessions = history.sessions.iter().rev();
        let opening = |session: &TerminalRecord| Self {
            id: session.terminal_id.clone(),
            opened_at: session.opened_at,
            device: ShownName::of(&session.device_name, &session.device_id),
            open: session.closed_at.is_none(),
        };
        sessions.map(opening).collect()
    }
}

/// Keeps `Terminals` current for `bridge`'s host while the app runs.
pub(crate) fn install(bridge: Bridge, cx: &mut App) {
    install_as(TERMINALS_ON, bridge, cx);
}

fn install_as(on: bool, bridge: Bridge, cx: &mut App) {
    cx.set_global(Terminals::new(bridge.clone(), on));
    cx.on_system_notification_response(|response, cx| {
        let Some(terminal) = response.tag.strip_prefix(TAG) else {
            return;
        };
        match response.action_id.as_deref() {
            Some(STOP) => stop(terminal.to_owned(), cx),
            Some(_) => {}
            None => background::reopened(cx),
        }
    });
    // With the focus nowhere, GPUI gives Tab to no one, and Stop would be out of reach.
    cx.intercept_keystrokes(|event, window, cx| {
        let key = &event.keystroke;
        let tab = key.key == "tab" && !key.modifiers.modified();
        if tab && window.focused(cx).is_none() {
            cx.stop_propagation();
            window.focus_next(cx);
        }
    })
    .detach();
    if let Some(changes) = bridge.terminal_changes() {
        cx.spawn(async move |cx| {
            while changes.recv().await.is_ok() {
                cx.update(changed);
            }
        })
        .detach();
    }
    if let Some(changes) = bridge.link_changes() {
        cx.spawn(async move |cx| {
            while changes.recv().await.is_ok() {
                cx.update(link_changed);
            }
        })
        .detach();
    }
    refresh(cx);
}

fn link_changed(cx: &mut App) {
    cx.global_mut::<Terminals>().forget();
    changed(cx);
}

/// The host said something changed, or is another one: it is asked, and again if it must be.
fn changed(cx: &mut App) {
    cx.global_mut::<Terminals>().tries = TRIES;
    refresh(cx);
}

/// Asks the host again. An answer given before something changed may come after one given
/// later, so only a newer one is taken. Out of reach, there is nothing to ask until the
/// connection is back.
pub(crate) fn refresh(cx: &mut App) {
    let connected = cx
        .try_global::<Terminals>()
        .map(|held| held.bridge.connected());
    if connected != Some(true) {
        return;
    }
    ask_access(ask::terminal_access(), cx, |result, cx| {
        if let Err(error) = result {
            eprintln!("Terminal access: {error}");
            cx.global_mut::<Terminals>().access = None;
            ask_again(cx);
        }
    });
    let terminals = cx.global_mut::<Terminals>();
    let number = terminals.history_asks.next();
    let Ok(answer) = terminals.bridge.ask(ask::terminal_history()) else {
        return;
    };
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(history) => take_history(number, history, cx),
            Err(error) => {
                eprintln!("Terminal history: {error}");
                ask_again(cx);
            }
        });
    })
    .detach();
}

/// Asks again later, up to `TRIES` times: a host from before terminals never answers.
fn ask_again(cx: &mut App) {
    let terminals = cx.global_mut::<Terminals>();
    if terminals.asking_again || terminals.tries == 0 {
        return;
    }
    terminals.asking_again = true;
    terminals.tries -= 1;
    cx.spawn(async move |cx| {
        cx.background_executor().timer(AGAIN).await;
        cx.update(|cx| {
            cx.global_mut::<Terminals>().asking_again = false;
            refresh(cx);
        });
    })
    .detach();
}

/// Sends `ask` to This Mac's host, keeps the access it answers with and says how it went.
pub(crate) fn ask_access(
    ask: Ask<TerminalAccess>,
    cx: &mut App,
    then: impl FnOnce(Result<(), String>, &mut App) + 'static,
) {
    let terminals = cx.global_mut::<Terminals>();
    let number = terminals.access_asks.next();
    let answer = match terminals.bridge.ask(ask) {
        Ok(answer) => answer,
        // Deferred, as a click's view is mid-update.
        Err(error) => return cx.defer(move |cx| then(Err(error), cx)),
    };
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| {
            let result = answer.map(|access| {
                let terminals = cx.global_mut::<Terminals>();
                if terminals.access_asks.take(number) {
                    let held = Opening::of_access(&access);
                    let opened = terminals.newly_opened(Source::Access, held);
                    terminals.access = Some(access);
                    terminals.received = (ui::now(), Instant::now());
                    show_notices(&opened, cx);
                }
            });
            then(result, cx);
        });
    })
    .detach();
}

fn take_history(number: u64, history: TerminalHistory, cx: &mut App) {
    let terminals = cx.global_mut::<Terminals>();
    if !terminals.history_asks.take(number) {
        return;
    }
    let opened = terminals.newly_opened(Source::History, Opening::of_history(&history));
    terminals.history = Some(history);
    show_notices(&opened, cx);
}

fn show_notices(opened: &[Opening], cx: &App) {
    for opening in opened {
        cx.show_system_notification(notice(opening));
    }
}

/// Asks macOS to allow notices, once, while the human is there to answer: the first notice itself
/// would be lost while macOS asks. Only an app bundle has notices.
pub(crate) fn ask_to_notify() {
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    // `UNAuthorizationOptionSound` and `UNAuthorizationOptionAlert`.
    const SOUND_AND_ALERT: usize = 1 << 1 | 1 << 2;
    let bundle = objc2_foundation::NSBundle::mainBundle();
    let center = AnyClass::get(c"UNUserNotificationCenter");
    let (Some(_), Some(center)) = (bundle.bundleIdentifier(), center) else {
        return;
    };
    let answered = block2::RcBlock::new(|_: Bool, _: *mut AnyObject| {});
    // SAFETY: the class has these methods since macOS 10.14, with these argument types, and the
    // block is copied by the call.
    unsafe {
        let center: *mut AnyObject = objc2::msg_send![center, currentNotificationCenter];
        let _: () = objc2::msg_send![center,
            requestAuthorizationWithOptions: SOUND_AND_ALERT,
            completionHandler: &*answered];
    }
}

fn notice(opening: &Opening) -> SystemNotification {
    let stop = SystemNotificationAction {
        id: STOP.into(),
        label: "Stop".into(),
    };
    SystemNotification {
        tag: format!("{TAG}{}", opening.id).into(),
        title: format!("Terminal opened from {}", opening.device.text()).into(),
        body: "A shell in your home folder".into(),
        // One that has ended already has nothing to stop.
        actions: opening.open.then_some(stop).into_iter().collect(),
    }
}

/// Ends an open terminal on This Mac.
pub(crate) fn stop(terminal_id: String, cx: &mut App) {
    ask_access(ask::terminal_stop(terminal_id), cx, |result, cx| {
        if let Err(error) = result {
            // It may have ended meanwhile, so what is shown is read again.
            refresh(cx);
            report(error, cx);
        }
    });
}

fn report(error: String, cx: &mut App) {
    let main = cx.default_global::<MainWindow>().0.clone();
    let Some((window, _)) = main else {
        return eprintln!("Stop a terminal: {error}");
    };
    let _ = window.update(cx, |_, window, cx| toast_error(error, window, cx));
}

/// Who may use a terminal on This Mac, while its host answers.
pub(crate) fn access(cx: &App) -> Option<&TerminalAccess> {
    cx.try_global::<Terminals>()?.access.as_ref()
}
/// Whether anyone can be given a terminal here. Without, what was given can only be taken away.
pub(crate) fn on(cx: &App) -> bool {
    cx.try_global::<Terminals>().is_some_and(|held| held.on)
}
/// Whether Settings shows Terminal: this build has it, or there is something of it to clear.
pub(crate) fn shown(cx: &App) -> bool {
    on(cx) || access(cx).is_some_and(terminal_words::something_to_clear)
}
/// What the card of `request`, which the host's last answer holds, asks of the human.
pub(crate) fn asks(request: &TerminalRequest, cx: &App) -> terminal_words::Asks {
    let (at, then) = cx.global::<Terminals>().received;
    terminal_words::Asks::of(request, at, then.elapsed())
}
pub(crate) fn history(cx: &App) -> Option<&TerminalHistory> {
    cx.try_global::<Terminals>()?.history.as_ref()
}
/// The terminals open on This Mac.
pub(crate) fn open(cx: &App) -> Vec<Opened> {
    access(cx).map_or(vec![], terminal_words::open_terminals)
}
/// A command to This Mac's host, beside those `ask_access` sends.
pub(crate) fn send<R: serde::de::DeserializeOwned>(
    ask: Ask<R>,
    cx: &App,
) -> Result<impl Future<Output = Result<R, String>> + use<R>, String> {
    cx.global::<Terminals>().bridge.ask(ask)
}
/// How many connections to This Mac's host have dropped.
pub(crate) fn drops(cx: &App) -> u64 {
    cx.global::<Terminals>().bridge.drops()
}

#[cfg(test)]
pub(crate) mod tests;
