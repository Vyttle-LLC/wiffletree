//! Settings › Remote access, Face ID for Control: the switch, each device's key and recovery code,
//! setting one up, and what was taken away and not saved, as the approved screens draw them. The
//! host decides everything; this says what it answered. The QR code and the recovery code are held
//! here only, while they are shown.
mod cards;
mod rows;
mod sheets;
#[cfg(test)]
mod tests;

use super::remote_access::PhoneQr;
use super::*;
use crate::control_words::{self as words, Mac, Named, Take, Unsaved};
use crate::terminal_access::Asks;
use crate::terminal_words::{AllowFailed, Asks as RequestAsks};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

/// How far the host's two readings of one code's end may be apart, in milliseconds.
const SAME_CODE_MS: i64 = 1000;

#[derive(Default)]
pub(super) struct ControlForm {
    access: Option<ControlAccess>,
    /// When `access` came, by this Mac's clock and by one that setting it does not move.
    received: Option<(i64, Instant)>,
    asks: Asks,
    /// The code shown and the device it is for. Never logged, copied or kept.
    qr: Option<(String, PhoneQr)>,
    /// The device whose code is on its way.
    opening: Option<String>,
    /// A change is on its way to the host.
    busy: bool,
    sheet: Option<Sheet>,
    /// The device whose key was allowed here, until it has a recovery code.
    allowed: Option<String>,
    refused: Option<Refused>,
    unsaved: Vec<NotSaved>,
    /// The devices that have nothing in force of which the Inbox says that something was not
    /// saved, and this app does not know what.
    noted: Vec<Named>,
    /// When the change under way was sent.
    sent_at: i64,
    /// The devices for which Not required was chosen and not saved.
    exempt_unsaved: HashSet<String>,
    /// "Choose a device…" was clicked.
    choosing: bool,
    error: Option<String>,
    /// How many connections to the host had dropped when it last answered.
    drops: u64,
}

/// A question, or the recovery code, over the page.
enum Sheet {
    /// With the devices chosen to need no Face ID.
    TurnOn(HashSet<String>),
    StillOff(HashSet<String>),
    /// Why turning it on was refused.
    Refused(&'static str),
    TurnOff,
    Take(Take, Named),
    NewCode(Named),
    CodeNotMade(Named),
    /// The code itself, in no other place.
    Code(Named, ControlCode),
}

/// What was refused, and why.
struct Refused {
    title: words::Heading,
    words: String,
    /// The device to show a new code for, where that would not be refused too.
    new_code: Option<String>,
}

/// What was taken from a device and holds only until the host restarts.
struct NotSaved {
    device: Named,
    what: Unsaved,
    /// The Inbox has said so, so that it is saved once the Inbox no longer does.
    noted: bool,
    /// When it was asked for.
    since: i64,
}

/// What was not saved, kept while Settings is closed, with how many connections to This Mac's
/// host had dropped: another host knows nothing of it.
#[derive(Default)]
struct Kept {
    unsaved: Vec<NotSaved>,
    drops: u64,
}
impl Global for Kept {}

/// The devices of which the main window's snapshot notes that something was not saved, by the
/// start of their ids: of Face ID for Control, and of it or Terminal. `None` while the snapshot
/// is not there to say.
fn noted(cx: &App) -> Option<[HashSet<String>; 2]> {
    let workspace = (cx.try_global::<MainWindow>())
        .and_then(|main| main.0.clone())
        .and_then(|(_, workspace)| workspace.upgrade());
    let shared = &workspace.as_ref()?.read(cx).shared;
    shared.snapshot()?;
    Some(noted_in(shared.workspace_notes()))
}
fn noted_in(notes: &[WorkspaceNote]) -> [HashSet<String>; 2] {
    let (mut of_control, mut of_either) = (HashSet::new(), HashSet::new());
    for note in notes {
        match note {
            WorkspaceNote::Control(note) if note.kind == ControlChangeKind::NotSaved => {
                of_control.insert(note.short_id.clone());
                of_either.insert(note.short_id.clone());
            }
            WorkspaceNote::Terminal(note) if note.kind == TerminalChangeKind::NotSaved => {
                of_either.insert(note.short_id.clone());
            }
            _ => {}
        }
    }
    [of_control, of_either]
}

impl ControlForm {
    pub(super) fn new(bridge: &Bridge) -> Self {
        Self {
            drops: bridge.drops(),
            ..Default::default()
        }
    }
    fn device(&self, id: &str) -> Option<&ControlDevice> {
        let devices = &self.access.as_ref()?.devices;
        devices.iter().find(|device| device.device_id == id)
    }
    fn named(&self, id: &str) -> Named {
        self.device(id).map_or_else(
            || Named {
                id: id.into(),
                name: ShownName::of("", id),
            },
            Named::of,
        )
    }
    /// The devices whose access was taken away and not saved, which are refused what gives.
    fn denied(&self) -> HashSet<String> {
        let unsaved = self.unsaved.iter().map(|unsaved| &unsaved.device);
        let denied = unsaved.chain(&self.noted);
        denied.map(|device| device.id.clone()).collect()
    }
    /// What the card of `request`, which the last answer holds, asks of the human.
    fn asks(&self, request: &TerminalRequest) -> RequestAsks {
        let (at, since) = match self.received {
            Some((at, then)) => (at, then.elapsed()),
            None => (0, Duration::ZERO),
        };
        RequestAsks::of(request, at, since)
    }
    /// The milliseconds left of the device's check.
    fn left(&self, device: &ControlDevice) -> Option<u64> {
        let (_, then) = self.received?;
        let passed = then.elapsed().as_millis() as u64;
        device.ends_in_ms.map(|left| left.saturating_sub(passed))
    }
    /// The code shown for the device, while the host's answer has it too and it is in time.
    fn code_for(&self, device: &ControlDevice, now: i64) -> Option<&PhoneQr> {
        let (_, qr) = (self.qr.as_ref()).filter(|(id, _)| *id == device.device_id)?;
        let setup = device.setup.as_ref()?;
        let same = (qr.expires_at - setup.expires_at).abs() <= SAME_CODE_MS;
        let in_force = setup.request.is_none() && now < setup.expires_at && now < qr.expires_at;
        (same && in_force).then_some(qr)
    }
    fn take(&mut self, access: ControlAccess) {
        self.access = Some(access);
        self.received = Some((ui::now(), Instant::now()));
        let shown = (self.qr.as_ref())
            .and_then(|(id, _)| self.device(id))
            .is_some_and(|device| self.code_for(device, ui::now()).is_some());
        if !shown {
            self.qr = None;
        }
        let next = |id: &String| {
            let device = self.device(id);
            device.is_some_and(|device| device.key_id.is_some() && !device.code_made)
        };
        self.allowed = self.allowed.clone().filter(next);
        let access = self.access.as_ref();
        let devices = access.map_or(&[][..], |access| &access.devices);
        self.exempt_unsaved.retain(|id| {
            let device = devices.iter().find(|device| device.device_id == *id);
            device.is_some_and(|device| device.standing == ControlStanding::NoKey)
        });
    }
    /// The change of the device's was saved.
    fn saved(&mut self, device: &str, what: Unsaved) {
        // These two take all the others with them.
        let all = matches!(what, Unsaved::ViewOnly | Unsaved::KeyKept | Unsaved::Remove);
        self.unsaved
            .retain(|unsaved| unsaved.device.id != device || (!all && unsaved.what != what));
    }
    fn not_saved(&mut self, device: Named, what: Unsaved) {
        self.unsaved
            .retain(|unsaved| unsaved.device.id != device.id);
        self.unsaved.push(NotSaved {
            device,
            what,
            noted: false,
            since: self.sent_at,
        });
    }
    /// What the Inbox notes, beside what this app knows of. A device with a key or an exemption
    /// is denied nothing of it: its note is from before the host restarted.
    fn follow_notes(&mut self, notes: Option<[HashSet<String>; 2]>) {
        let Some([of_control, of_either]) = notes else {
            return;
        };
        self.unsaved.retain_mut(|unsaved| {
            let noted = of_either.contains(&unsaved.device.name.id);
            let was_noted = std::mem::replace(&mut unsaved.noted, noted);
            noted || !was_noted
        });
        let devices = self.access.as_ref().map_or(&[][..], |a| &a.devices);
        let denied = devices.iter().filter(|device| {
            device.key_id.is_none()
                && device.standing == ControlStanding::NoKey
                && of_control.contains(&device.short_id)
                && !(self.unsaved.iter()).any(|unsaved| unsaved.device.id == device.device_id)
        });
        self.noted = denied.map(Named::of).collect();
    }
}

impl Settings {
    /// Whether the host has its own key, without which each ask has it read again, if it keeps
    /// anything the key is for.
    fn host_key_known(&self) -> bool {
        (self.remote.as_ref()).is_some_and(|remote| !remote.host_id.is_empty())
    }
    fn mac(&self) -> Mac {
        let remote_on = self.remote.as_ref().is_some_and(|remote| remote.enabled);
        Mac {
            remote_on,
            key_unread: remote_on && !self.host_key_known(),
            has_devices: (self.remote.as_ref()).is_some_and(|remote| !remote.devices.is_empty()),
        }
    }
    fn host_shown(&self) -> String {
        let remote = self.remote.as_ref();
        plain_name(remote.map_or("", |remote| remote.host_name.as_str()))
    }

    /// Asks the host who has what. Called once when the page opens and after what the human does,
    /// and otherwise only while the host has its key.
    pub(super) fn refresh_control(&mut self, cx: &mut Context<Self>) {
        self.ask_control(ask::control_access(), cx, |view, result, cx| {
            // A host from before Face ID for Control has none of it.
            if result.is_err() {
                view.control.access = None;
            }
            cx.notify();
        });
    }

    /// Sends `ask`, keeps the access it answers with and says how it went.
    fn ask_control(
        &mut self,
        ask: Ask<ControlAccess>,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static,
    ) {
        if self.driving.remote.is_some() {
            return;
        }
        let answer = self.bridge.ask(ask);
        let number = self.control.asks.next();
        cx.spawn(async move |this, cx| {
            let answer = match answer {
                Ok(answer) => answer.await,
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |view, cx| {
                let result = view.take_control(number, answer);
                view.look_again_at_remote(cx);
                then(view, result, cx);
                view.control.follow_notes(noted(cx));
            });
        })
        .detach();
    }

    fn take_control(
        &mut self,
        number: u64,
        answer: Result<ControlAccess, String>,
    ) -> Result<(), String> {
        let access = answer?;
        if self.driving.remote.is_none() && self.control.asks.take(number) {
            self.control.take(access);
        }
        Ok(())
    }

    /// An ask may have had the host read its key, which its remote access then says.
    fn look_again_at_remote(&mut self, cx: &mut Context<Self>) {
        if self.remote.is_none() || self.host_key_known() {
            return;
        }
        let Ok(answer) = self.bridge.ask(ask::remote_access()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |view, cx| {
                if let (Ok(remote), None) = (answer, &view.driving.remote) {
                    view.remote = Some(remote);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Sends a change. If it failed, what is so now is read before `then` says so.
    fn change_control(
        &mut self,
        ask: Ask<ControlAccess>,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static,
    ) {
        if std::mem::replace(&mut self.control.busy, true) {
            return;
        }
        self.control.error = None;
        self.control.sent_at = ui::now();
        cx.notify();
        self.ask_control(ask, cx, |view, result, cx| {
            let done = |view: &mut Self, result, cx: &mut Context<Self>| {
                view.control.busy = false;
                then(view, result, cx);
                cx.notify();
            };
            match result {
                Ok(()) => done(view, Ok(()), cx),
                Err(error) => view.ask_control(ask::control_access(), cx, move |view, _, cx| {
                    done(view, Err(error), cx);
                }),
            }
        });
    }

    /// Counts what is shown down, and asks again where the host said that something changed.
    /// Called once a second.
    pub(super) fn tick_control(&mut self, cx: &mut Context<Self>) {
        let changed = self.bridge.take_state_changed();
        if self.driving.remote.is_some() {
            return;
        }
        let now = ui::now();
        if (self.control.qr.as_ref()).is_some_and(|(_, qr)| qr.expires_at <= now) {
            self.control.qr = None;
        }
        if !self.bridge.connected() {
            self.control.access = None;
            return cx.notify();
        }
        // The host may have restarted, and what was not saved is what is stored again.
        let drops = self.bridge.drops();
        if std::mem::replace(&mut self.control.drops, drops) != drops {
            self.control.unsaved.clear();
            self.control.exempt_unsaved.clear();
            self.control.access = None;
            self.ask_remote(ask::remote_access(), cx);
        }
        self.control.follow_notes(noted(cx));
        self.look_for_saved(changed, cx);
        let devices = (self.control.access.as_ref()).map_or(&[][..], |access| &access.devices);
        let counting =
            (devices.iter()).any(|device| device.setup.is_some() || device.ends_in_ms.is_some());
        let waiting = (devices.iter())
            .filter_map(|device| device.setup.as_ref()?.request.as_ref())
            .any(|request| matches!(self.control.asks(request), RequestAsks::Waiting(_)));
        if (changed || waiting) && self.host_key_known() {
            self.refresh_control(cx);
        }
        if counting || !self.control.unsaved.is_empty() || !self.control.noted.is_empty() {
            cx.notify();
        }
    }

    /// A store that takes nothing takes no note either, and once it takes both the note goes as
    /// soon as it came. The history keeps that it was not saved: with it and no note, it is now.
    fn look_for_saved(&mut self, changed: bool, cx: &mut Context<Self>) {
        let unseen = self.control.unsaved.iter().any(|unsaved| !unsaved.noted);
        if !changed || !unseen || !self.host_key_known() {
            return;
        }
        let bridge = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            // The notes after the history, and not the window's: one that was just written is
            // there before the window has heard of it.
            let Ok(history) = send(&bridge, ask::control_history()).await else {
                return;
            };
            let Ok(snapshot) = send(&bridge, ask::snapshot()).await else {
                return;
            };
            let [_, notes] = noted_in(&snapshot.workspace_notes);
            let _ = this.update(cx, |view, cx| {
                let of_terminal = terminal_access::history(cx).map_or(&[][..], |h| &h.changes);
                let recorded = |unsaved: &NotSaved| {
                    let device = Some(&unsaved.device.id);
                    let in_control = history.changes.iter().any(|change| {
                        change.kind == ControlChangeKind::NotSaved
                            && change.device_id.as_ref() == device
                            && change.at >= unsaved.since
                    });
                    let in_terminal = of_terminal.iter().any(|change| {
                        change.kind == TerminalChangeKind::NotSaved
                            && change.device_id.as_ref() == device
                            && change.at >= unsaved.since
                    });
                    match unsaved.what {
                        // The level and the row are Terminal's to record.
                        Unsaved::ViewOnly | Unsaved::Remove => in_terminal,
                        _ => in_control,
                    }
                };
                view.control.unsaved.retain(|unsaved| {
                    !recorded(unsaved) || notes.contains(&unsaved.device.name.id)
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// What this app knows was not saved, from when Settings was last open.
    pub(super) fn recall_control(&mut self, cx: &mut Context<Self>) {
        if self.driving.remote.is_some() {
            return;
        }
        let drops = self.bridge.drops();
        let kept = std::mem::take(cx.default_global::<Kept>());
        if kept.drops == drops {
            self.control.unsaved = kept.unsaved;
        }
    }

    /// Settings turns to another host, or closes: nothing of this one's is kept.
    /// But what was not saved, which is so whether or not the page shows it.
    pub(super) fn leave_control(&mut self, cx: &mut App) {
        self.close_unseen_control_code();
        if self.driving.remote.is_none() {
            let unsaved = std::mem::take(&mut self.control.unsaved);
            let drops = self.control.drops;
            cx.set_global(Kept { unsaved, drops });
        }
        let mut asks = std::mem::take(&mut self.control.asks);
        asks.void();
        self.control = ControlForm {
            asks,
            ..ControlForm::new(&self.bridge)
        };
    }

    /// A code nobody can see stops working, one still opening included: the host takes commands
    /// in the order they were sent. A request scanned from one goes on waiting.
    fn close_unseen_control_code(&mut self) {
        let shown = self.control.qr.take().map(|(device, _)| device);
        for device in shown.into_iter().chain(self.control.opening.take()) {
            let asked = (self.control.device(&device))
                .and_then(|device| device.setup.as_ref()?.request.as_ref());
            if asked.is_none() {
                let _ = self.bridge.ask(ask::control_enroll_close(device));
            }
        }
    }

    fn open_control_code(&mut self, device: String, cx: &mut Context<Self>) {
        self.close_unseen_control_code();
        let form = &mut self.control;
        form.error = None;
        form.refused = None;
        form.choosing = false;
        form.opening = Some(device.clone());
        cx.notify();
        let opened = self.bridge.ask(ask::control_enroll_open(device.clone()));
        cx.spawn(async move |this, cx| {
            let opened = match opened {
                Ok(opened) => opened.await,
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |view, cx| {
                // Settings may have turned to another host or device meanwhile, and the code was
                // closed.
                if view.control.opening.as_ref() != Some(&device) {
                    return;
                }
                let qr = opened.and_then(|qr| PhoneQr::new(&qr.payload, qr.expires_at));
                match qr {
                    Ok(qr) => view.show_control_code(device, qr, cx),
                    Err(error) => {
                        view.control.opening = None;
                        view.control.error = Some(words::sentence(&error));
                        view.refresh_control(cx);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Shows the code once the host's answer holds it too, so it is never drawn without its state.
    fn show_control_code(&mut self, device: String, qr: PhoneQr, cx: &mut Context<Self>) {
        self.ask_control(ask::control_access(), cx, move |view, result, cx| {
            if view.control.opening.as_ref() != Some(&device) {
                return;
            }
            view.control.opening = None;
            match result {
                Ok(()) => view.control.qr = Some((device, qr)),
                Err(error) => view.control.error = Some(words::sentence(&error)),
            }
            cx.notify();
        });
    }

    /// Allows the key the card shows, by its full id. What is said of a failure is what the host
    /// says of that key when it is asked again.
    fn allow_control(&mut self, device: String, key: String, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.control.busy, true) {
            return;
        }
        self.control.error = None;
        self.control.refused = None;
        let name = self.control.named(&device);
        let drops = self.bridge.drops();
        cx.notify();
        let allow = ask::control_allow(device.clone(), key.clone());
        self.ask_control(allow, cx, move |view, result, cx| {
            let Err(error) = result else {
                view.control.busy = false;
                view.control.allowed = Some(device);
                return cx.notify();
            };
            let lost = view.bridge.drops() != drops;
            view.ask_control(ask::control_access(), cx, move |view, read, cx| {
                view.control.busy = false;
                let has_key = (view.control.device(&device))
                    .is_some_and(|device| device.key_id.as_ref() == Some(&key));
                match (has_key, lost, read) {
                    (true, ..) => view.control.allowed = Some(device),
                    (false, _, Err(_)) => view.nothing_allowed(
                        words::Heading::of("Face ID for ", &name, ""),
                        AllowFailed::Unknown.text(&error),
                        None,
                    ),
                    (false, true, Ok(())) => view.nothing_allowed(
                        words::Heading::of("Face ID for ", &name, ""),
                        AllowFailed::NotListed.text(&error),
                        Some(device),
                    ),
                    (false, false, Ok(())) => {
                        let stored = !words::was_not_stored(&error);
                        let said = match stored {
                            true => words::sentence(&error),
                            false => words::NOT_ALLOWED_UNSAVED.into(),
                        };
                        let helps = !stored || words::a_new_code_helps(&error);
                        view.nothing_allowed(
                            words::Heading::of("Nothing was allowed for ", &name, ""),
                            said,
                            helps.then_some(device),
                        );
                    }
                }
                cx.notify();
            });
        });
    }

    fn nothing_allowed(&mut self, title: words::Heading, words: String, new_code: Option<String>) {
        self.control.refused = Some(Refused {
            title,
            words,
            new_code,
        });
    }

    fn decline_control(&mut self, device: String, key: String, cx: &mut Context<Self>) {
        let decline = ask::control_decline(device, key);
        self.change_control(decline, cx, |view, result, _| {
            view.control.error = result.err().map(|error| words::sentence(&error));
        });
    }

    /// Makes a recovery code, which the host stores before it answers with it. Only this answer
    /// has it.
    fn make_control_code(&mut self, device: Named, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.control.busy, true) {
            return;
        }
        self.control.error = None;
        self.control.refused = None;
        self.control.sheet = None;
        cx.notify();
        let drops = self.bridge.drops();
        let made = self.bridge.ask(ask::control_make_code(device.id.clone()));
        cx.spawn(async move |this, cx| {
            let made = match made {
                Ok(made) => made.await,
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |view, cx| {
                view.control.busy = false;
                let lost = view.bridge.drops() != drops;
                match made {
                    _ if view.driving.remote.is_some() => {}
                    Ok(code) => view.control.sheet = Some(Sheet::Code(device, code)),
                    Err(error) if lost => {
                        view.control.error =
                            Some(format!("{} {}", words::sentence(&error), words::CODE_LOST));
                    }
                    Err(error) if words::was_not_stored(&error) => {
                        view.control.sheet = Some(Sheet::CodeNotMade(device));
                    }
                    Err(error) => {
                        view.control.refused = Some(Refused {
                            title: words::Heading::of(
                                "No recovery code was made for ",
                                &device,
                                "",
                            ),
                            words: words::sentence(&error),
                            new_code: None,
                        });
                    }
                }
                view.refresh_control(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Turns the switch on, and only once that was saved sets each device of `chosen` to Not
    /// required. They are sent whatever becomes of the page.
    fn require_control(&mut self, chosen: HashSet<String>, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.control.busy, true) {
            return;
        }
        self.control.error = None;
        cx.notify();
        let bridge = self.bridge.clone();
        let number = self.control.asks.next();
        cx.spawn(async move |this, cx| {
            let (mut answer, refusal) = match send(&bridge, ask::control_set_required(true)).await {
                Ok(access) => (Ok(access), String::new()),
                // What is so now decides, not an answer that may have been lost.
                Err(error) => (send(&bridge, ask::control_access()).await, error),
            };
            let on = answer.as_ref().is_ok_and(|access| access.required);
            let mut failed = HashSet::new();
            if on {
                for device in &chosen {
                    let exempt = ask::control_exempt(device.clone(), true);
                    if send(&bridge, exempt).await.is_err() {
                        failed.insert(device.clone());
                    }
                }
                answer = send(&bridge, ask::control_access()).await;
            }
            let _ = this.update(cx, |view, cx| {
                let form = &mut view.control;
                form.busy = false;
                form.sheet = None;
                form.exempt_unsaved.extend(failed);
                let _ = view.take_control(number, answer);
                if !on {
                    view.still_off(refusal, chosen);
                }
                // One asked for meanwhile may have been answered before the last of these.
                view.refresh_control(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn still_off(&mut self, refusal: String, chosen: HashSet<String>) {
        match refusal.as_str() {
            SWITCH_STILL_OFF => self.control.sheet = Some(Sheet::StillOff(chosen)),
            FACE_ID_FIRST => self.control.sheet = Some(Sheet::Refused(FACE_ID_FIRST)),
            RECOVERY_CODE_FIRST => self.control.sheet = Some(Sheet::Refused(RECOVERY_CODE_FIRST)),
            refusal => self.control.error = Some(words::sentence(refusal)),
        }
    }

    /// Turns the switch off. An off that was not saved is an off, and drawn as one.
    fn no_longer_require_control(&mut self, cx: &mut Context<Self>) {
        self.control.sheet = None;
        let off = ask::control_set_required(false);
        self.change_control(off, cx, |view, result, _| {
            let unsaved = view.control.access.as_ref().is_some_and(|access| {
                !access.required && access.switch_problem == Some(ControlSwitchProblem::NotSaved)
            });
            view.control.error = (result.err())
                .filter(|_| !unsaved)
                .map(|error| words::sentence(&error));
        });
    }

    fn forget_control(&mut self, device: Named, cx: &mut Context<Self>) {
        let forget = ask::control_disable(device.id.clone());
        self.take_away(device, Unsaved::Forget, forget, cx);
    }

    /// Ends Not required.
    fn require_again(&mut self, device: Named, cx: &mut Context<Self>) {
        // A second try is told of as the first was.
        let before = (self.control.unsaved.iter())
            .find(|unsaved| unsaved.device.id == device.id)
            .map(|unsaved| unsaved.what);
        let what = match before {
            Some(what @ Unsaved::Exemption { .. }) => what,
            _ => Unsaved::Exemption {
                had_key: (self.control.device(&device.id))
                    .is_some_and(|device| device.key_id.is_some()),
            },
        };
        let require = ask::control_exempt(device.id.clone(), false);
        self.take_away(device, what, require, cx);
    }

    fn take_away(
        &mut self,
        device: Named,
        what: Unsaved,
        ask: Ask<ControlAccess>,
        cx: &mut Context<Self>,
    ) {
        self.control.sheet = None;
        self.change_control(ask, cx, move |view, result, _| match result {
            Ok(()) => view.control.saved(&device.id, what),
            Err(error) if words::is_not_saved(&error) => view.control.not_saved(device, what),
            Err(error) => view.control.error = Some(words::sentence(&error)),
        });
    }

    fn exempt_control(&mut self, device: Named, cx: &mut Context<Self>) {
        self.control.sheet = None;
        let exempt = ask::control_exempt(device.id.clone(), true);
        self.change_control(exempt, cx, move |view, result, _| {
            let chosen_before = view.control.exempt_unsaved.contains(&device.id);
            view.control.error = match result {
                Ok(()) => None,
                // Its row says so already.
                Err(error) if chosen_before && words::was_not_stored(&error) => None,
                Err(error) if words::was_not_stored(&error) => Some(words::NOTHING_CHANGED.into()),
                Err(error) => Some(words::sentence(&error)),
            };
        });
    }

    fn remove_control_not_allowed(&mut self, id: String, cx: &mut Context<Self>) {
        let remove = ask::control_remove_not_allowed(id);
        self.change_control(remove, cx, |view, result, _| {
            view.control.error = result.err().map(|error| words::sentence(&error));
        });
    }

    /// Whether the device has a Face ID key, so that View only and Remove ask first.
    fn has_control_key(&self, device: &str) -> bool {
        let device = self.control.device(device);
        device.is_some_and(|device| device.key_id.is_some())
    }

    /// Sets the device's level as its row's button says.
    pub(super) fn set_level(&mut self, device: &str, level: AccessLevel, cx: &mut Context<Self>) {
        let lowers = level == AccessLevel::ViewOnly
            && (self.control.device(device)).is_some_and(|d| d.level == AccessLevel::Control);
        if lowers && self.has_control_key(device) {
            let named = self.control.named(device);
            return self.ask_first(Take::ViewOnly, named, cx);
        }
        self.ask_remote(ask::set_device_level(device.into(), level), cx);
    }

    /// Removes the device as its row's button says.
    pub(super) fn remove(&mut self, device: &str, cx: &mut Context<Self>) {
        if self.has_control_key(device) {
            let named = self.control.named(device);
            return self.ask_first(Take::Remove, named, cx);
        }
        self.ask_remote(ask::remove_device(device.into()), cx);
    }

    /// Removes it from a card that says what it has, which asks first as its row does.
    fn remove_named(&mut self, device: Named, cx: &mut Context<Self>) {
        match self.has_control_key(&device.id) {
            true => self.ask_first(Take::Remove, device, cx),
            false => self.take_device(device, Unsaved::Remove, cx),
        }
    }

    fn ask_first(&mut self, take: Take, device: Named, cx: &mut Context<Self>) {
        self.control.sheet = Some(Sheet::Take(take, device));
        cx.notify();
    }

    fn answer_take(&mut self, take: Take, device: Named, cx: &mut Context<Self>) {
        match take {
            Take::Forget => self.forget_control(device, cx),
            Take::ViewOnly => self.take_device(device, Unsaved::ViewOnly, cx),
            Take::Remove => self.take_device(device, Unsaved::Remove, cx),
            Take::Exempt => self.exempt_control(device, cx),
        }
    }

    /// Sends View only or Remove of a device that has Face ID, and says what was not saved of it
    /// by the list read afterwards.
    fn take_device(&mut self, device: Named, what: Unsaved, cx: &mut Context<Self>) {
        self.control.sheet = None;
        if std::mem::replace(&mut self.control.busy, true) {
            return;
        }
        self.control.error = None;
        self.control.sent_at = ui::now();
        cx.notify();
        let ask = match what {
            Unsaved::Remove => ask::remove_device(device.id.clone()),
            _ => ask::set_device_level(device.id.clone(), AccessLevel::ViewOnly),
        };
        let bridge = self.bridge.clone();
        let number = self.control.asks.next();
        cx.spawn(async move |this, cx| {
            let taken = send(&bridge, ask).await;
            let remote = send(&bridge, ask::remote_access()).await;
            let access = send(&bridge, ask::control_access()).await;
            let _ = this.update(cx, |view, cx| {
                view.control.busy = false;
                if view.driving.remote.is_some() {
                    return;
                }
                if let Ok(remote) = remote {
                    view.remote = Some(remote);
                }
                let listed = access.as_ref().map_or(&[][..], |access| &access.devices);
                let level = (listed.iter())
                    .find(|listed| listed.device_id == device.id)
                    .map(|listed| listed.level);
                let _ = view.take_control(number, access);
                let what = match (what, level) {
                    (Unsaved::ViewOnly, Some(AccessLevel::ViewOnly)) => Unsaved::KeyKept,
                    (what, _) => what,
                };
                match taken {
                    Ok(_) => view.control.saved(&device.id, what),
                    Err(error) if words::is_not_saved(&error) => {
                        view.control.not_saved(device, what)
                    }
                    Err(error) => view.remote_error = Some(error),
                }
                terminal_access::refresh(cx);
                view.refresh_control(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn control_sheet_is_open(&self) -> bool {
        self.control.sheet.is_some()
    }
    pub(super) fn recovery_code_is_shown(&self) -> bool {
        matches!(self.control.sheet, Some(Sheet::Code(..)))
    }

    /// Closes an open question, and says whether one was open. The recovery code stays: it can't
    /// be shown again.
    pub(super) fn dismiss_control_sheet(&mut self) -> bool {
        match self.control.sheet {
            None => false,
            Some(Sheet::Code(..)) => true,
            Some(_) => {
                self.control.sheet = None;
                true
            }
        }
    }
}

/// Sends `ask` and waits for its answer, whatever becomes of the page.
async fn send<R: serde::de::DeserializeOwned>(bridge: &Bridge, ask: Ask<R>) -> Result<R, String> {
    bridge.ask(ask)?.await
}
